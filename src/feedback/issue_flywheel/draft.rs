//! RFC 36 单题 GitHub Issue Markdown 草案生成（从 `feedback/issue_flywheel/mod.rs` 拆分）。

use std::fs;
use std::path::Component;

use anyhow::{bail, Context, Result};

use crate::config::{home_dir, Config};
use crate::storage::Storage;

use super::privacy::{record_submission_metric, verify_clean_for_outbound};
use super::submitter::{LlmEnrichmentBundle, MAX_LLM_BUNDLE_BYTES};
use super::types::{
    IssueCandidatesOptions, IssueDraftOptions, IssueDraftResult, PrivacyTier, DEFAULT_GITHUB_REPO,
};
use super::IssueFlywheelEngine;

impl IssueFlywheelEngine {
    /// 生成单题 GitHub Issue Markdown 草案与查重 `+1` 评论模板
    pub fn build_draft(
        storage: &Storage,
        cfg: &Config,
        opts: &IssueDraftOptions,
    ) -> Result<IssueDraftResult> {
        if let Some(ref out_path) = opts.out_path {
            if out_path.components().any(|c| matches!(c, Component::ParentDir)) {
                bail!("拒绝非法的输出路径 '{}': 不允许包含 '..' 父目录跳转", out_path.display());
            }
        }
        let repo = if opts.repo.trim().is_empty() { DEFAULT_GITHUB_REPO } else { opts.repo.trim() };
        let report = Self::collect_candidates(
            storage,
            cfg,
            &IssueCandidatesOptions {
                window: opts.window.clone(),
                min_count: opts.min_count,
                tier: PrivacyTier::L1,
                category_filter: None,
                repo: repo.to_string(),
                include_reported: opts.include_reported,
            },
        )?;
        let candidate = match opts.fingerprint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(fp) => report
                .candidates
                .iter()
                .find(|c| c.fingerprint == fp)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("未在窗口 {} 内找到指纹 {} 对应的候选", report.window, fp))?,
            None => report
                .candidates
                .first()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("窗口 {} 内暂无可起草的 Issue 候选", report.window))?,
        };

        let base_title = format!("[{}][{}] {}", candidate.severity, candidate.category, candidate.title_hint);
        let title = if candidate.report_state == "regression" {
            format!("[Regression] {base_title}")
        } else {
            base_title
        };
        let ev_lines = if candidate.skeleton_evidence.is_empty() {
            "- （L0/无额外证据行）".to_string()
        } else {
            candidate
                .skeleton_evidence
                .iter()
                .map(|e| format!("- `{}`", e.replace('`', "'")))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let clients = if candidate.env_matrix.brain_clients.is_empty() {
            "-".to_string()
        } else {
            candidate.env_matrix.brain_clients.join(", ")
        };
        let issue_markdown = format!(
            "## 概要\n\n- **指纹**: `{fp}`\n- **分类 / 严重度**: `{cat}` / `{sev}`\n- **组件**: `{comp}`\n- **状态**: `{state}`\n- **频次 / 分母**: `{occ}` / `{denom}` 次（触发率 `{rate_pct:.2}%`，`{first}` ~ `{last}`）\n\n## 环境矩阵\n\n| 字段 | 值 |\n| --- | --- |\n| agent-body 版本 | `{ver}` (`minor={minor}`) |\n| OS / Arch | `{os} / {arch}` |\n| 存储后端 | `{storage}` |\n| MCP 档位 | `{profile}` |\n| 客户端渠道 | `{clients}` |\n\n## 脱敏证据骨架（L1 白名单）\n\n{ev}\n\n## 预期与验收\n\n- 预期：消除该类硬摩擦，不增加额外日常 Token 消耗。\n- 验证：{verify}\n\n<!-- {fp} -->\n",
            fp = candidate.fingerprint,
            cat = candidate.category,
            sev = candidate.severity,
            comp = candidate.component,
            state = candidate.report_state,
            occ = candidate.occurrences,
            denom = candidate.denominator_calls,
            rate_pct = candidate.friction_rate_bps as f64 / 100.0,
            first = candidate.first_seen,
            last = candidate.last_seen,
            ver = candidate.env_matrix.agent_body_version,
            minor = candidate.env_matrix.minor_version,
            os = candidate.env_matrix.os,
            arch = candidate.env_matrix.arch,
            storage = candidate.env_matrix.storage_provider,
            profile = candidate.env_matrix.mcp_profile,
            clients = clients,
            ev = ev_lines,
            verify = candidate.replay_hint.as_deref().unwrap_or("升级后在本地复现并确认不再触发该指纹"),
        );
        let dedup_comment_markdown = format!(
            "+1 复现（自动脱敏汇总）\n\n- 指纹: `{fp}`\n- 版本: `{ver}` | OS/Arch: `{os}/{arch}` | 存储: `{storage}` | MCP: `{profile}`\n- 窗口 `{win}` 内新增命中: `{occ}` 次\n\n<!-- {fp} -->\n",
            fp = candidate.fingerprint,
            ver = candidate.env_matrix.agent_body_version,
            os = candidate.env_matrix.os,
            arch = candidate.env_matrix.arch,
            storage = candidate.env_matrix.storage_provider,
            profile = candidate.env_matrix.mcp_profile,
            win = report.window,
            occ = candidate.occurrences,
        );

        let home = Some(home_dir());
        if !verify_clean_for_outbound(&issue_markdown, home.as_deref())
            || !verify_clean_for_outbound(&dedup_comment_markdown, home.as_deref())
        {
            record_submission_metric("build_draft", "privacy_blocked");
            bail!("隐私 fail-closed 复检未通过：issue-draft 存在疑似敏感残留，已阻断输出");
        }
        let llm_enrichment_bundle = if opts.include_llm_bundle {
            let bundle = LlmEnrichmentBundle::from_candidate(&candidate);
            let bundle_json = serde_json::to_string(&bundle).unwrap_or_default();
            if bundle_json.len() > MAX_LLM_BUNDLE_BYTES
                || !verify_clean_for_outbound(&bundle_json, home.as_deref())
            {
                record_submission_metric("build_draft", "privacy_blocked");
                bail!("隐私/体积 fail-closed 复检未通过：llm_enrichment_bundle 不合规，已阻断输出");
            }
            Some(bundle)
        } else {
            None
        };

        let written_path = if let Some(ref out_path) = opts.out_path {
            if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)
                    .with_context(|| format!("创建 Issue 草案目录失败: {}", parent.display()))?;
            }
            fs::write(out_path, &issue_markdown)
                .with_context(|| format!("写入 Issue 草案失败: {}", out_path.display()))?;
            Some(out_path.display().to_string())
        } else {
            None
        };

        let label_args = candidate
            .suggested_labels
            .iter()
            .map(|l| format!("--label \"{l}\""))
            .collect::<Vec<_>>()
            .join(" ");
        let body_arg = written_path
            .as_deref()
            .map(|p| format!("--body-file \"{p}\""))
            .unwrap_or_else(|| "--body-file <draft.md>".to_string());
        let gh_create_command = format!(
            "gh issue create -R {repo} --title \"{}\" {label_args} {body_arg}",
            title.replace('"', "'")
        );

        Ok(IssueDraftResult {
            fingerprint: candidate.fingerprint,
            title,
            labels: candidate.suggested_labels,
            issue_markdown,
            dedup_comment_markdown,
            gh_dedup_command: candidate.gh_dedup_command,
            gh_create_command,
            written_path,
            privacy_audit: report.privacy_audit,
            llm_enrichment_bundle,
        })
    }
}
