//! RFC 41: 隔离式 LLM 润色包 (`<= 2 KiB`)、外发二次隐私门禁与 `gh` 去重提单器（默认 `--dry-run`）

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::signals_v2::crate_module_hints_for_component;
use super::state_ledger::{
    classify_candidate_report_state, load_latest_issue_states, record_issue_mark,
    DEFAULT_ISSUE_COOLDOWN_DAYS, IssueLedgerEntry, IssueMarkStatus,
};
use super::{
    record_submission_metric, skeletonize_text_unbounded, verify_clean_for_outbound,
    EnvironmentMatrix, IssueCandidate, IssueDraftOptions, IssueFlywheelEngine, DEFAULT_GITHUB_REPO,
};
use crate::config::{home_dir, Config};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::storage::Storage;

pub const LLM_ENRICHMENT_BUNDLE_SCHEMA_VERSION: &str = "agent-body.issue-llm-bundle.v2";
pub const MAX_LLM_BUNDLE_BYTES: usize = 2048;
pub const MAX_OUTBOUND_MARKDOWN_BYTES: usize = 16_384;

/// 严格隔离的模型润色输入包（`<= 2 KiB`，仅静态仓内相对路径提示与 L1 脱敏骨架）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmEnrichmentBundle {
    pub schema_version: String,
    pub fingerprint: String,
    pub category: String,
    pub severity: String,
    pub component: String,
    pub report_state: String,
    pub occurrences: usize,
    pub denominator_calls: usize,
    pub friction_rate_bps: u32,
    pub crate_module_hints: Vec<String>,
    pub skeleton_evidence: Vec<String>,
    pub env_matrix: EnvironmentMatrix,
    pub isolation_rules: Vec<String>,
}

impl LlmEnrichmentBundle {
    pub fn from_candidate(c: &IssueCandidate) -> Self {
        let mut bundle = Self {
            schema_version: LLM_ENRICHMENT_BUNDLE_SCHEMA_VERSION.to_string(),
            fingerprint: c.fingerprint.clone(),
            category: c.category.clone(),
            severity: c.severity.clone(),
            component: c.component.clone(),
            report_state: c.report_state.clone(),
            occurrences: c.occurrences,
            denominator_calls: c.denominator_calls,
            friction_rate_bps: c.friction_rate_bps,
            crate_module_hints: crate_module_hints_for_component(&c.component, &c.category),
            skeleton_evidence: c
                .skeleton_evidence
                .iter()
                .take(3)
                .map(|s| truncate_utf8_bytes(s, 140).to_string())
                .collect(),
            env_matrix: c.env_matrix.clone(),
            isolation_rules: vec![
                "Only read this bundle and draft markdown; never read raw DB, logs, or workspace files.".to_string(),
                format!("Preserve hidden marker <!-- {} --> verbatim.", c.fingerprint),
                "Do not add IPs, emails, tokens, DSNs, or absolute local paths.".to_string(),
            ],
        };
        // 确保序列化体积严格 <= 2 KiB
        while serde_json::to_string(&bundle).map(|s| s.len()).unwrap_or(0) > MAX_LLM_BUNDLE_BYTES {
            if !bundle.skeleton_evidence.is_empty() {
                bundle.skeleton_evidence.pop();
            } else if bundle.env_matrix.brain_clients.len() > 1 {
                bundle.env_matrix.brain_clients.pop();
            } else if bundle.crate_module_hints.len() > 1 {
                bundle.crate_module_hints.pop();
            } else {
                break;
            }
        }
        bundle
    }
}

/// 二次外发隐私门禁结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboundValidationReport {
    pub verified_clean: bool,
    pub marker_present: bool,
    pub byte_len: usize,
}

/// 对任意待外发（含 LLM 润色后）Markdown 执行二次 Fail-Closed 验毒与指纹标记校验
pub fn validate_outbound_markdown(
    markdown: &str,
    expected_fp: &str,
    home: Option<&Path>,
) -> Result<OutboundValidationReport> {
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        record_submission_metric("validate_outbound", "privacy_blocked");
        bail!("二次外发校验拦截：Markdown 正文为空");
    }
    if markdown.len() > MAX_OUTBOUND_MARKDOWN_BYTES {
        record_submission_metric("validate_outbound", "privacy_blocked");
        bail!(
            "二次外发校验拦截：正文体积 {} B 超过上限 {} B",
            markdown.len(),
            MAX_OUTBOUND_MARKDOWN_BYTES
        );
    }
    let marker = format!("<!-- {} -->", expected_fp.trim());
    if !markdown.contains(&marker) {
        record_submission_metric("validate_outbound", "privacy_blocked");
        bail!("二次外发校验拦截：缺少必需的隐藏指纹标记 '{marker}'");
    }
    let (_, counts) = skeletonize_text_unbounded(markdown, home, &[]);
    let clean = verify_clean_for_outbound(markdown, home)
        && counts.secret_redactions == 0
        && counts.path_masks == 0
        && counts.private_ip_masks == 0
        && counts.email_masks == 0
        && counts.phone_masks == 0
        && counts.ticket_masks == 0;
    if !clean {
        record_submission_metric("validate_outbound", "privacy_blocked");
        bail!(
            "二次外发隐私门禁 fail-closed 拦截：检测到未脱敏残留 (secrets={}, paths={}, ips={}, emails={}, phones={}, tickets={})",
            counts.secret_redactions,
            counts.path_masks,
            counts.private_ip_masks,
            counts.email_masks,
            counts.phone_masks,
            counts.ticket_masks
        );
    }
    Ok(OutboundValidationReport {
        verified_clean: true,
        marker_present: true,
        byte_len: markdown.len(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GhIssueMatch {
    pub number: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub url: String,
}

/// 查询远端 GitHub 同指纹 Issue（支持 `AGENT_BODY_GH_MOCK_SEARCH_JSON` 离线 E2E 注入）
pub fn lookup_existing_gh_issues(repo: &str, fingerprint: &str) -> Result<(Vec<GhIssueMatch>, bool)> {
    if let Ok(mock_json) = std::env::var("AGENT_BODY_GH_MOCK_SEARCH_JSON") {
        if !mock_json.trim().is_empty() {
            let matches: Vec<GhIssueMatch> = serde_json::from_str(&mock_json)
                .context("解析 AGENT_BODY_GH_MOCK_SEARCH_JSON 失败")?;
            return Ok((matches, true));
        }
    }
    let output = Command::new("gh")
        .args([
            "issue",
            "list",
            "-R",
            repo,
            "--state",
            "all",
            "--search",
            fingerprint,
            "--json",
            "number,title,state,url",
        ])
        .output();
    let Ok(out) = output else {
        return Ok((Vec::new(), false));
    };
    if !out.status.success() {
        return Ok((Vec::new(), false));
    }
    let matches: Vec<GhIssueMatch> = serde_json::from_slice(&out.stdout).unwrap_or_default();
    Ok((matches, true))
}

#[derive(Debug, Clone)]
pub struct IssueSubmitOptions {
    pub fingerprint: String,
    pub window: String,
    pub repo: String,
    pub title: Option<String>,
    pub body_file: Option<PathBuf>,
    pub inline_markdown: Option<String>,
    pub confirm: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueSubmitResult {
    pub fingerprint: String,
    pub repo: String,
    pub dry_run: bool,
    pub executed: bool,
    pub gh_available: bool,
    pub dedup_action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_issue_number: Option<u64>,
    pub title: String,
    pub labels: Vec<String>,
    pub planned_gh_args: Vec<String>,
    pub preview_markdown: String,
    pub existing_matches: Vec<GhIssueMatch>,
    pub outbound_validation: OutboundValidationReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_url: Option<String>,
    pub message: String,
}

fn pick_dedup_action(
    matches: &[GhIssueMatch],
    local_state: &str,
) -> (&'static str, Option<u64>) {
    if let Some(open_match) = matches
        .iter()
        .find(|m| m.state.eq_ignore_ascii_case("OPEN"))
    {
        if local_state == "reported_cooldown" {
            return ("cooldown_skip", Some(open_match.number));
        }
        return ("comment_plus_one", Some(open_match.number));
    }
    if let Some(closed_match) = matches
        .iter()
        .find(|m| m.state.eq_ignore_ascii_case("CLOSED"))
    {
        return ("create_regression", Some(closed_match.number));
    }
    ("create_new", None)
}

/// 受控提单器：默认 `dry_run`（`confirm=false`），强制二次隐私验毒与 `gh` 去重路由
pub fn submit_or_preview_issue(
    storage: &Storage,
    cfg: &Config,
    opts: &IssueSubmitOptions,
) -> Result<IssueSubmitResult> {
    let fp = opts.fingerprint.trim();
    if !fp.starts_with("ab-fp:") || fp.len() < 12 {
        bail!("非法指纹 '{fp}': 必须以 'ab-fp:' 开头");
    }
    let repo = if opts.repo.trim().is_empty() {
        DEFAULT_GITHUB_REPO
    } else {
        opts.repo.trim()
    };
    let home = Some(home_dir());

    let draft_opt = IssueFlywheelEngine::build_draft(
        storage,
        cfg,
        &IssueDraftOptions {
            window: opts.window.clone(),
            min_count: 1,
            fingerprint: Some(fp.to_string()),
            repo: repo.to_string(),
            out_path: None,
            include_llm_bundle: false,
            include_reported: true,
        },
    )
    .ok();

    let raw_markdown = if let Some(ref md) = opts.inline_markdown {
        md.clone()
    } else if let Some(ref path) = opts.body_file {
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            bail!("拒绝非法 --body-file 路径 '{}': 不允许包含 '..'", path.display());
        }
        fs::read_to_string(path)
            .with_context(|| format!("读取 --body-file 失败: {}", path.display()))?
    } else if let Some(ref d) = draft_opt {
        d.issue_markdown.clone()
    } else {
        bail!("未找到指纹 {fp} 对应的候选且未提供 --body-file/markdown");
    };

    let mut base_title = opts
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| draft_opt.as_ref().map(|d| d.title.clone()))
        .unwrap_or_else(|| format!("[P2][auto-friction] {fp}"));
    let labels = draft_opt
        .as_ref()
        .map(|d| d.labels.clone())
        .unwrap_or_else(|| vec!["auto-friction".to_string()]);
    let comment_markdown = draft_opt
        .as_ref()
        .map(|d| d.dedup_comment_markdown.clone())
        .unwrap_or_else(|| format!("+1 复现\n\n- 指纹: `{fp}`\n\n<!-- {fp} -->\n"));

    // 二次 Fail-Closed 外发验毒（同时检查主体与 +1 评论）
    let outbound_validation = validate_outbound_markdown(&raw_markdown, fp, home.as_deref())?;
    let _comment_ok = validate_outbound_markdown(&comment_markdown, fp, home.as_deref())?;

    let states = load_latest_issue_states(storage);
    let version = env!("CARGO_PKG_VERSION");
    let minor = super::extract_minor_version(version);
    let local_state =
        classify_candidate_report_state(states.get(fp), version, &minor, Utc::now());

    let (matches, gh_available) = lookup_existing_gh_issues(repo, fp)?;
    let (dedup_action, target_issue_number) = pick_dedup_action(&matches, local_state);

    let mut preview_markdown = raw_markdown.clone();
    let mut planned_gh_args: Vec<String> = Vec::new();
    match dedup_action {
        "comment_plus_one" => {
            let num = target_issue_number.unwrap_or(0);
            preview_markdown = comment_markdown.clone();
            planned_gh_args = vec![
                "issue".into(),
                "comment".into(),
                num.to_string(),
                "-R".into(),
                repo.into(),
                "--body-file".into(),
                "<validated.md>".into(),
            ];
        }
        "create_regression" => {
            if !base_title.starts_with("[Regression]") {
                base_title = format!("[Regression] {base_title}");
            }
            if let Some(num) = target_issue_number {
                let marker = format!("<!-- {fp} -->");
                let note = format!("Prior closed issue: #{num}\n\n{marker}");
                preview_markdown = preview_markdown.replace(&marker, &note);
            }
            planned_gh_args = vec![
                "issue".into(),
                "create".into(),
                "-R".into(),
                repo.into(),
                "--title".into(),
                base_title.clone(),
            ];
            for l in &labels {
                planned_gh_args.push("--label".into());
                planned_gh_args.push(l.clone());
            }
            planned_gh_args.push("--body-file".into());
            planned_gh_args.push("<validated.md>".into());
        }
        "create_new" => {
            planned_gh_args = vec![
                "issue".into(),
                "create".into(),
                "-R".into(),
                repo.into(),
                "--title".into(),
                base_title.clone(),
            ];
            for l in &labels {
                planned_gh_args.push("--label".into());
                planned_gh_args.push(l.clone());
            }
            planned_gh_args.push("--body-file".into());
            planned_gh_args.push("<validated.md>".into());
        }
        _ => {}
    }

    if !opts.confirm {
        record_submission_metric(dedup_action, "dry_run_clean");
        return Ok(IssueSubmitResult {
            fingerprint: fp.to_string(),
            repo: repo.to_string(),
            dry_run: true,
            executed: false,
            gh_available,
            dedup_action: dedup_action.to_string(),
            target_issue_number,
            title: base_title,
            labels,
            planned_gh_args,
            preview_markdown,
            existing_matches: matches,
            outbound_validation,
            submitted_url: None,
            message: if dedup_action == "cooldown_skip" {
                "Dry-run 预览：命中同版本冷却期内 OPEN Issue，已自动抑制防刷屏。".to_string()
            } else {
                format!("Dry-run 预览通过二次验毒，建议动作={dedup_action}；追加 --confirm 方可执行外发。")
            },
        });
    }

    if dedup_action == "cooldown_skip" {
        record_submission_metric(dedup_action, "cooldown_skipped");
        return Ok(IssueSubmitResult {
            fingerprint: fp.to_string(),
            repo: repo.to_string(),
            dry_run: false,
            executed: false,
            gh_available,
            dedup_action: dedup_action.to_string(),
            target_issue_number,
            title: base_title,
            labels,
            planned_gh_args,
            preview_markdown,
            existing_matches: matches,
            outbound_validation,
            submitted_url: None,
            message: "已跳过提交：同版本冷却期内已提报过该 OPEN Issue。".to_string(),
        });
    }

    // 执行前再次校验拼接后的最终正文
    let _final_check = validate_outbound_markdown(&preview_markdown, fp, home.as_deref())?;

    let submitted_url = if let Ok(mock_url) = std::env::var("AGENT_BODY_GH_MOCK_SUBMIT_URL") {
        if !mock_url.trim().is_empty() {
            mock_url.trim().to_string()
        } else {
            execute_gh_submit(&planned_gh_args, &preview_markdown, gh_available)?
        }
    } else {
        execute_gh_submit(&planned_gh_args, &preview_markdown, gh_available)?
    };

    let mark_status = if dedup_action == "comment_plus_one" {
        IssueMarkStatus::CommentedPlusOne
    } else {
        IssueMarkStatus::Reported
    };
    let ledger = IssueLedgerEntry::new(
        fp,
        mark_status,
        version,
        target_issue_number,
        Some(submitted_url.clone()),
        &format!("submitted via issue-submit ({dedup_action})"),
        DEFAULT_ISSUE_COOLDOWN_DAYS,
    );
    let _logged = record_issue_mark(storage, ledger)?;
    record_submission_metric(dedup_action, "submitted");

    Ok(IssueSubmitResult {
        fingerprint: fp.to_string(),
        repo: repo.to_string(),
        dry_run: false,
        executed: true,
        gh_available,
        dedup_action: dedup_action.to_string(),
        target_issue_number,
        title: base_title,
        labels,
        planned_gh_args,
        preview_markdown,
        existing_matches: matches,
        outbound_validation,
        submitted_url: Some(submitted_url.clone()),
        message: format!("已执行 {dedup_action} 并记录本地冷却账本：{submitted_url}"),
    })
}

fn execute_gh_submit(args: &[String], body: &str, gh_available: bool) -> Result<String> {
    if !gh_available {
        bail!("gh CLI 不可用或未登录，无法执行外发提交（可先去掉 --confirm 进行离线 dry-run 预览）");
    }
    let tmp_path = std::env::temp_dir().join(format!("ab-issue-submit-{}.md", uuid::Uuid::new_v4()));
    fs::write(&tmp_path, body).with_context(|| format!("写入临时提交文件失败: {}", tmp_path.display()))?;
    let real_args: Vec<String> = args
        .iter()
        .map(|a| {
            if a == "<validated.md>" {
                tmp_path.display().to_string()
            } else {
                a.clone()
            }
        })
        .collect();
    let out = Command::new("gh").args(&real_args).output();
    let _rm = fs::remove_file(&tmp_path);
    let out = out.context("执行 gh CLI 失败")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("gh 提交失败: {}", stderr.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
