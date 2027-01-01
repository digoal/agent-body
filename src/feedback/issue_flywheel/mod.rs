//! RFC 36：零 Token 硬摩擦采集与 GitHub Issue 自进化飞轮引擎 (`IssueFlywheelEngine`)
//!
//! 微内核红线：
//! - 0 新 SQLite 表（复用 `audit_events`、`kernel_event_log/hook_telemetry`、`feedback_items`）；
//! - 0 新 Storage SPI / 0 新 MCP 工具 / 0 新顶层 CLI 组；
//! - 0 日常 LLM Token（采集、骨架化、跨机指纹归并、单题草案生成 100% 确定性）；
//! - 外发前强制执行白名单脱敏 + `SecretRedactor` + 路径/私有 IP/邮箱/URL 掩码 + fail-closed 复检。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::body::runtime_ab::ShadowAbEngine;
use crate::config::{home_dir, Config};
use crate::feedback::feature_scorecard::{EvolutionAction, FeatureVerdict};
use crate::feedback::product_evolution::ProductEvolutionEngine;
use crate::feedback::FeedbackEngine;
use crate::hooks::telemetry_sink::{
    load_recent_hook_telemetry_events,
};
use crate::storage::models::{AuditEventRecord, AuditQueryFilter};
use crate::storage::Storage;

pub const ISSUE_CANDIDATES_SCHEMA_VERSION: &str = "agent-body.issue-candidates.v1";
pub const ISSUE_FLYWHEEL_VERSION: &str = "2.0";
pub const DEFAULT_GITHUB_REPO: &str = "digoal/agent-body";

fn default_report_state() -> String {
    "new".to_string()
}

fn default_flywheel_version() -> String {
    ISSUE_FLYWHEEL_VERSION.to_string()
}
const MAX_EVIDENCE_PER_CANDIDATE: usize = 3;
const MAX_AUDIT_SCAN: usize = 5000;
const MAX_TELEMETRY_SCAN: usize = 3000;
const PERF_REGRESSION_ELAPSED_US: i64 = 100_000;
const CORRELATION_WINDOW_SECS: i64 = 60;

/// 外发隐私分级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivacyTier {
    /// 仅指纹/分类/严重度/计数/环境矩阵，零证据文本
    L0,
    /// 默认：L0 + 最多 3 条骨架化脱敏证据（<= 180B）
    L1,
    /// 本地排障审阅级，仍强制脱敏与 fail-closed 复检
    L2,
}

impl PrivacyTier {
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "l0" => Some(Self::L0),
            "l1" => Some(Self::L1),
            "l2" => Some(Self::L2),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::L0 => "l0",
            Self::L1 => "l1",
            Self::L2 => "l2",
        }
    }
}

/// 跨机环境矩阵
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EnvironmentMatrix {
    pub agent_body_version: String,
    pub minor_version: String,
    pub os: String,
    pub arch: String,
    pub storage_provider: String,
    pub mcp_profile: String,
    pub brain_clients: Vec<String>,
}

/// 隐私掩码统计与复检结论
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrivacyCounts {
    pub secret_redactions: usize,
    pub path_masks: usize,
    pub private_ip_masks: usize,
    pub email_masks: usize,
    pub url_masks: usize,
    #[serde(default)]
    pub phone_masks: usize,
    #[serde(default)]
    pub ticket_masks: usize,
}

impl PrivacyCounts {
    fn merge(&mut self, other: &PrivacyCounts) {
        self.secret_redactions = self.secret_redactions.saturating_add(other.secret_redactions);
        self.path_masks = self.path_masks.saturating_add(other.path_masks);
        self.private_ip_masks = self.private_ip_masks.saturating_add(other.private_ip_masks);
        self.email_masks = self.email_masks.saturating_add(other.email_masks);
        self.url_masks = self.url_masks.saturating_add(other.url_masks);
        self.phone_masks = self.phone_masks.saturating_add(other.phone_masks);
        self.ticket_masks = self.ticket_masks.saturating_add(other.ticket_masks);
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssuePrivacyAudit {
    pub secret_redactions: usize,
    pub path_masks: usize,
    pub private_ip_masks: usize,
    pub email_masks: usize,
    pub url_masks: usize,
    #[serde(default)]
    pub phone_masks: usize,
    #[serde(default)]
    pub ticket_masks: usize,
    pub verified_clean: bool,
}

impl IssuePrivacyAudit {
    fn from_counts(c: PrivacyCounts, verified_clean: bool) -> Self {
        Self {
            secret_redactions: c.secret_redactions,
            path_masks: c.path_masks,
            private_ip_masks: c.private_ip_masks,
            email_masks: c.email_masks,
            url_masks: c.url_masks,
            phone_masks: c.phone_masks,
            ticket_masks: c.ticket_masks,
            verified_clean,
        }
    }
}

/// 单个可去重的 Issue 候选
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueCandidate {
    pub fingerprint: String,
    pub category: String,
    pub severity: String,
    pub component: String,
    pub normalized_key: String,
    pub title_hint: String,
    pub occurrences: usize,
    #[serde(default)]
    pub denominator_calls: usize,
    #[serde(default)]
    pub friction_rate_bps: u32,
    #[serde(default = "default_report_state")]
    pub report_state: String,
    pub first_seen: String,
    pub last_seen: String,
    pub env_matrix: EnvironmentMatrix,
    pub skeleton_evidence: Vec<String>,
    pub suggested_labels: Vec<String>,
    pub gh_dedup_command: String,
    pub replay_hint: Option<String>,
}

/// 候选扫描选项
#[derive(Debug, Clone)]
pub struct IssueCandidatesOptions {
    pub window: String,
    pub min_count: usize,
    pub tier: PrivacyTier,
    pub category_filter: Option<String>,
    pub repo: String,
    pub include_reported: bool,
}

impl Default for IssueCandidatesOptions {
    fn default() -> Self {
        Self {
            window: "14d".to_string(),
            min_count: 3,
            tier: PrivacyTier::L1,
            category_filter: None,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            include_reported: false,
        }
    }
}

/// 飞轮反“纸上谈兵”自观测摘要
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IssueFlywheelSelfObservability {
    pub zero_token_guarantee: bool,
    pub total_events_scanned: usize,
    pub suppressed_cooldown_or_muted: usize,
    pub outbound_privacy_blocks_total: u64,
    pub post_upgrade_decayed_count: usize,
    pub post_upgrade_prior_reported: usize,
    pub post_upgrade_decay_rate: f64,
    pub category_counts: BTreeMap<String, usize>,
    pub candidates_with_replay_hint: usize,
}

/// 候选扫描报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueCandidatesReport {
    pub schema_version: String,
    #[serde(default = "default_flywheel_version")]
    pub flywheel_version: String,
    pub generated_at: String,
    pub window: String,
    pub min_count: usize,
    pub privacy_tier: String,
    pub zero_token_guarantee: bool,
    pub privacy_audit: IssuePrivacyAudit,
    pub candidates: Vec<IssueCandidate>,
    pub suppressed_below_threshold: usize,
    #[serde(default)]
    pub suppressed_cooldown_or_muted: usize,
    #[serde(default)]
    pub self_observability: IssueFlywheelSelfObservability,
}

/// 单题 Issue 草案选项
#[derive(Debug, Clone)]
pub struct IssueDraftOptions {
    pub window: String,
    pub min_count: usize,
    pub fingerprint: Option<String>,
    pub repo: String,
    pub out_path: Option<PathBuf>,
    pub include_llm_bundle: bool,
    pub include_reported: bool,
}

impl Default for IssueDraftOptions {
    fn default() -> Self {
        Self {
            window: "14d".to_string(),
            min_count: 1,
            fingerprint: None,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            out_path: None,
            include_llm_bundle: false,
            include_reported: true,
        }
    }
}

/// 单题 Issue 草案产出
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueDraftResult {
    pub fingerprint: String,
    pub title: String,
    pub labels: Vec<String>,
    pub issue_markdown: String,
    pub dedup_comment_markdown: String,
    pub gh_dedup_command: String,
    pub gh_create_command: String,
    pub written_path: Option<String>,
    pub privacy_audit: IssuePrivacyAudit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_enrichment_bundle: Option<LlmEnrichmentBundle>,
}

mod privacy;
pub mod signals_v2;
pub mod state_ledger;
pub mod submitter;

pub use privacy::*;
pub use signals_v2::{
    collect_fde_gap_category_counts, collect_self_retro_regressed_categories,
    crate_module_hints_for_component, is_expected_security_block, matches_category_filter,
    parse_issue_friction_kind, ComponentDenominators, CANONICAL_ISSUE_CATEGORIES,
};
pub use state_ledger::{
    classify_candidate_report_state, compute_post_upgrade_decay, load_latest_issue_states,
    parse_semver_tuple, record_issue_mark, DEFAULT_ISSUE_COOLDOWN_DAYS,
    ISSUE_FLYWHEEL_STATE_STREAM, IssueLedgerEntry, IssueMarkStatus,
};
pub use submitter::{
    lookup_existing_gh_issues, submit_or_preview_issue, validate_outbound_markdown,
    GhIssueMatch, IssueSubmitOptions, IssueSubmitResult, LlmEnrichmentBundle,
    OutboundValidationReport, LLM_ENRICHMENT_BUNDLE_SCHEMA_VERSION, MAX_LLM_BUNDLE_BYTES,
};

fn parse_window_since_iso(window: &str) -> String {
    let w = window.trim().to_ascii_lowercase();
    let secs = if let Some(h) = w.strip_suffix('h').and_then(|s| s.parse::<i64>().ok()) {
        h.max(1) * 3600
    } else if let Some(d) = w.strip_suffix('d').and_then(|s| s.parse::<i64>().ok()) {
        d.max(1) * 86_400
    } else {
        14 * 86_400
    };
    (Utc::now() - Duration::seconds(secs)).to_rfc3339()
}

fn severity_rank(sev: &str) -> u8 {
    match sev {
        "P0" => 0,
        "P1" => 1,
        _ => 2,
    }
}

fn labels_for_category(category: &str, severity: &str) -> Vec<String> {
    let mut labels = vec!["auto-friction".to_string()];
    match category {
        "self_fault" => labels.push("bug".to_string()),
        "guard_fp" => labels.push("guard-calibration".to_string()),
        "prescription_miss" => labels.push("prescription".to_string()),
        "waste_signal" => labels.push("efficiency".to_string()),
        "dx_contract_ambiguity" | "dx_friction" => labels.push("dx".to_string()),
        "perf_regression" => labels.push("performance".to_string()),
        "feature_harmful_or_dead" => labels.push("deprecation".to_string()),
        "retro_recurring_friction" => labels.push("retrospective".to_string()),
        _ => labels.push("enhancement".to_string()),
    }
    labels.push(format!("priority:{}", severity.to_ascii_lowercase()));
    labels
}

#[derive(Default)]
struct AggBucket {
    category: String,
    severity: String,
    component: String,
    normalized_key: String,
    title_hint: String,
    occurrences: usize,
    first_seen: String,
    last_seen: String,
    clients: Vec<String>,
    evidence: Vec<String>,
    replay_hint: Option<String>,
}

fn push_unique(vec: &mut Vec<String>, item: String, max_len: usize) {
    if !item.is_empty() && !vec.iter().any(|x| x == &item) && vec.len() < max_len {
        vec.push(item);
    }
}

fn parse_rfc3339_secs(ts: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(ts).ok().map(|dt| dt.timestamp())
}

pub struct IssueFlywheelEngine;

impl IssueFlywheelEngine {
    #[allow(clippy::too_many_arguments)]
    fn record_signal(
        buckets: &mut BTreeMap<String, AggBucket>,
        counts: &mut PrivacyCounts,
        home: Option<&Path>,
        workspaces: &[PathBuf],
        version: &str,
        tier: PrivacyTier,
        category: &str,
        severity: &str,
        component: &str,
        raw_key: &str,
        title_hint: &str,
        ts: &str,
        client: &str,
        raw_evidence: &str,
        replay_hint: Option<&str>,
    ) {
        let norm_key = skeletonize_error_code(raw_key);
        let fp = compute_cross_host_fingerprint(category, component, &norm_key, version);
        let (safe_title, tc) = skeletonize_text(title_hint, home, workspaces);
        counts.merge(&tc);
        let safe_ev = if tier == PrivacyTier::L0 {
            String::new()
        } else {
            let (ev, ec) = skeletonize_text(raw_evidence, home, workspaces);
            counts.merge(&ec);
            ev
        };
        let entry = buckets.entry(fp).or_insert_with(|| AggBucket {
            category: category.to_string(),
            severity: severity.to_string(),
            component: component.to_string(),
            normalized_key: norm_key,
            title_hint: safe_title,
            occurrences: 0,
            first_seen: ts.to_string(),
            last_seen: ts.to_string(),
            clients: Vec::new(),
            evidence: Vec::new(),
            replay_hint: replay_hint.map(str::to_string),
        });
        entry.occurrences += 1;
        if severity_rank(severity) < severity_rank(&entry.severity) {
            entry.severity = severity.to_string();
        }
        if !ts.is_empty() && (entry.first_seen.is_empty() || ts < entry.first_seen.as_str()) {
            entry.first_seen = ts.to_string();
        }
        if !ts.is_empty() && ts > entry.last_seen.as_str() {
            entry.last_seen = ts.to_string();
        }
        push_unique(&mut entry.clients, client.to_string(), 8);
        if !safe_ev.is_empty() {
            push_unique(&mut entry.evidence, safe_ev, MAX_EVIDENCE_PER_CANDIDATE);
        }
    }

    /// 0-Token 采集、跨机指纹归并与外发隐私复检
    pub fn collect_candidates(
        storage: &Storage,
        cfg: &Config,
        opts: &IssueCandidatesOptions,
    ) -> Result<IssueCandidatesReport> {
        let window = if opts.window.trim().is_empty() { "14d" } else { opts.window.trim() };
        let min_count = opts.min_count.max(1);
        let since_iso = parse_window_since_iso(window);
        let version = env!("CARGO_PKG_VERSION");
        let minor = extract_minor_version(version);
        let home = Some(home_dir());
        let workspaces = cfg.effective_workspace_roots();
        let repo = if opts.repo.trim().is_empty() { DEFAULT_GITHUB_REPO } else { opts.repo.trim() };

        let mut buckets: BTreeMap<String, AggBucket> = BTreeMap::new();
        let mut counts = PrivacyCounts::default();

        let audits: Vec<AuditEventRecord> = storage
            .query_audit_events(&AuditQueryFilter {
                window: Some(window.to_string()),
                limit: MAX_AUDIT_SCAN,
                ..Default::default()
            })
            .unwrap_or_default();

        // 1~5. 扫描审计事件（self_fault / guard_fp / waste_signal / dx_friction / perf_regression）
        for ev in &audits {
            let cat = ev.category.as_str();
            let outcome = ev.outcome.as_str();
            let delta_str = ev.before_after_delta.to_string();
            let client = if ev.source_channel.is_empty() { "cli" } else { ev.source_channel.as_str() };
            let comp = if ev.action.is_empty() { cat } else { ev.action.as_str() };

            if matches!(cat, "mcp_call" | "web_api" | "daemon" | "storage" | "config_warn")
                && matches!(outcome, "failed" | "error")
                && !is_expected_security_block(comp, outcome, &delta_str)
            {
                let key = format!("{cat}:{comp}:{outcome}");
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "self_fault", "P0", comp, &key,
                    &format!("本体内部故障: {comp} ({outcome})"),
                    &ev.created_at, client, &delta_str, None,
                );
            }
            if delta_str.contains("CLI_USAGE_ERROR")
                || delta_str.contains("-32602")
                || delta_str.to_ascii_lowercase().contains("invalid_params")
            {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "dx_contract_ambiguity", "P2", comp, &format!("dx:{comp}"),
                    &format!("CLI/MCP 参数或契约摩擦: {comp}"),
                    &ev.created_at, client, &delta_str, None,
                );
            }
            if cat == "hook_post_recovery"
                && outcome == "failed"
                && !crate::feedback::product_evolution_moats::is_tdd_compile_or_test(ev)
            {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "prescription_miss", "P1", comp, &format!("aopcc_miss:{comp}"),
                    &format!("AOPCC 自愈处方未转绿: {comp}"),
                    &ev.created_at, client, &delta_str,
                    Some("agent-body hooks replay-bench --path <harvest_jsonl>"),
                );
            }
            if matches!(cat, "hook_pre_guard" | "hook_post_exec" | "mcp_call")
                && ev.elapsed_us >= PERF_REGRESSION_ELAPSED_US
            {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "perf_regression", "P1", comp, &format!("slow:{cat}:{comp}"),
                    &format!("慢路径耗时越线 (>=100ms): {comp}"),
                    &ev.created_at, client, &format!("elapsed_us={} category={cat}", ev.elapsed_us), None,
                );
            }
        }

        // 关联检测：guard_fp (blocked 后 60s 同 target 成功) 与 recall_waste (搜索后 60s 原生 rg/grep/read_file)
        for blocked in audits.iter().filter(|e| e.category == "hook_pre_guard" && e.outcome == "blocked") {
            let Some(bt) = parse_rfc3339_secs(&blocked.created_at) else { continue; };
            if blocked.target_id.trim().is_empty() {
                continue;
            }
            let overridden = audits.iter().any(|e| {
                e.category == "hook_post_exec"
                    && e.outcome == "success"
                    && e.target_id == blocked.target_id
                    && parse_rfc3339_secs(&e.created_at)
                        .is_some_and(|st| st >= bt && st - bt <= CORRELATION_WINDOW_SECS)
            });
            if overridden {
                let comp = if blocked.action.is_empty() { "shell_guard" } else { blocked.action.as_str() };
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "guard_fp", "P1", comp, &format!("override:{comp}"),
                    &format!("护栏疑似误拦后被绕过: {comp}"),
                    &blocked.created_at, &blocked.source_channel,
                    "blocked_then_succeeded_within_60s",
                    Some("agent-body hooks replay-bench --path <harvest_jsonl>"),
                );
            }
        }

        for call in audits.iter().filter(|e| {
            e.category == "mcp_call"
                && matches!(e.action.as_str(), "body_brief" | "body_memory_search" | "body_asset_search")
        }) {
            let Some(ct) = parse_rfc3339_secs(&call.created_at) else { continue; };
            let retried = audits.iter().any(|e| {
                matches!(e.action.as_str(), "rg" | "grep" | "read_file")
                    && !call.target_id.trim().is_empty()
                    && e.target_id == call.target_id
                    && parse_rfc3339_secs(&e.created_at)
                        .is_some_and(|rt| rt >= ct && rt - ct <= CORRELATION_WINDOW_SECS)
            });
            if retried {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "waste_signal", "P2", &call.action, &format!("recall_retry:{}", call.action),
                    &format!("检索后 60s 内回退原生查找: {}", call.action),
                    &call.created_at, &call.source_channel, "search_followed_by_native_fallback_within_60s", None,
                );
            }
        }

        // 扫描 hook_telemetry 实时发射的摩擦事件（同步计算分母基线，并叠加 effectiveness_ledger 全局调用数）
        let telemetry_events =
            load_recent_hook_telemetry_events(storage, None, Some(&since_iso), MAX_TELEMETRY_SCAN);
        let mut denoms = ComponentDenominators::from_window(&audits, &telemetry_events);
        if let Ok(eff) = storage.provider().query_effectiveness_ledger(window, None, 1) {
            denoms.with_extra_total_calls(eff.total_events);
        }
        let total_events_scanned = audits.len() + telemetry_events.len();
        for st in &telemetry_events {
            let ev = &st.event;
            let comp = if ev.tool_name.is_empty() { ev.action_kind.as_str() } else { ev.tool_name.as_str() };
            if is_expected_security_block(comp, &ev.action_kind, &ev.detail)
                || is_expected_security_block(&ev.kind, &ev.outcome, &ev.detail)
            {
                continue;
            }
            let (cat, sev) = match ev.kind.as_str() {
                "self_fault" => ("self_fault", "P0"),
                "guard_fp" => ("guard_fp", "P1"),
                "distill_reread" | "recall_waste" => ("waste_signal", "P1"),
                "dx_friction" | "dx_contract_ambiguity" => ("dx_contract_ambiguity", "P2"),
                "failure_taxonomy" if ev.action_kind == "other" => ("prescription_miss", "P2"),
                "issue_friction" => parse_issue_friction_kind(&ev.detail, &ev.action_kind),
                _ => continue,
            };
            Self::record_signal(
                &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                cat, sev, comp, &format!("{}:{}:{}", ev.kind, comp, ev.action_kind),
                &format!("{} ({}): {}", ev.kind, comp, ev.action_kind),
                &st.occurred_at, &ev.brain_client, &ev.detail, None,
            );
        }

        // 纳入 ProductEvolution 护栏 / 慢漂移 / Harmful|Vaporware|DemoteOrRetire 特性 / 能力空白
        let evo = ProductEvolutionEngine::evaluate(storage, window, 10);
        let now = Utc::now();
        let now_iso = now.to_rfc3339();
        for g in &evo.guardrails {
            if g.tripped && (g.id.starts_with("G1") || g.id.starts_with("G2")) {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "self_fault", "P0", &g.id, &format!("guardrail:{}", g.id),
                    &format!("Layer 0 护栏触发: {}", g.title),
                    &now_iso, "evolution", &g.value_summary, None,
                );
            }
        }
        for alert in &evo.slow_drift_alerts {
            Self::record_signal(
                &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                "perf_regression", "P1", &alert.target_id, &format!("drift:{}", alert.target_id),
                &format!("指标慢漂移告警: {}", alert.target_id),
                &now_iso, "evolution", &alert.message, None,
            );
        }
        for sc in &evo.feature_scorecards {
            if sc.verdict == FeatureVerdict::Harmful {
                if is_expected_security_block(&sc.id, "", &sc.rationale) {
                    continue;
                }
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "feature_harmful_or_dead", "P0", &sc.id, &format!("harmful:{}", sc.id),
                    &format!("特性记分卡判定 Harmful: {}", sc.id),
                    &now_iso, "evolution", &sc.rationale, None,
                );
            } else if sc.verdict == FeatureVerdict::Vaporware
                || sc.recommended_action == Some(EvolutionAction::DemoteOrRetire)
            {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "feature_harmful_or_dead", "P1", &sc.id, &format!("dead_or_vapor:{}", sc.id),
                    &format!("特性记分卡判定待淘汰/疑似空转: {}", sc.id),
                    &now_iso, "evolution", &sc.rationale, None,
                );
            }
        }
        for cl in &evo.missing_capability_clusters {
            for _ in 0..cl.count.max(1) {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "retro_recurring_friction", "P2", &cl.action, &format!("gap:{}:{}", cl.action, cl.signature),
                    &format!("高频缺失能力聚类: {}", cl.suggested_capability),
                    &now_iso, "evolution", &format!("action={} sig={}", cl.action, cl.signature), None,
                );
            }
        }
        // RFC 39: 仅聚合跨角色 FDE 缺口类别计数（零 query 文本、零客户 role_id）
        for (gap_kind, gap_cnt) in collect_fde_gap_category_counts(storage, &since_iso) {
            for _ in 0..gap_cnt {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "retro_recurring_friction", "P2", "fde_gap", &format!("fde_gap:{gap_kind}"),
                    &format!("FDE 角色缺口重复命中: {gap_kind}"),
                    &now_iso, "fde", &format!("kind={gap_kind}"), None,
                );
            }
        }
        // RFC 40: 仅聚合数字员工复盘未闭环/退化类别计数（零业务规则正文）
        for (retro_cat, retro_cnt) in collect_self_retro_regressed_categories(storage, &since_iso) {
            for _ in 0..retro_cnt {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "retro_recurring_friction", "P2", "self_retro", &format!("self_retro:{retro_cat}"),
                    &format!("数字员工复盘重复/退化摩擦: {retro_cat}"),
                    &now_iso, "self_retro", &format!("category={retro_cat}"), None,
                );
            }
        }
        if let Ok(ab) = ShadowAbEngine::build_ab_report(storage, cfg, window, 200) {
            for _ in 0..ab.body_regressions {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "perf_regression", "P1", "shadow_ab", "shadow_ab:regression",
                    "Shadow A/B 对照出现 body 回归",
                    &now_iso, "shadow_ab", &format!("verdict={} regression_rate={:.1}%", ab.verdict, ab.regression_rate_pct), None,
                );
            }
            for _ in 0..ab.body_stale_incidents {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "perf_regression", "P1", "shadow_ab", "shadow_ab:stale_hit",
                    "Shadow A/B 对照检出陈旧命中",
                    &now_iso, "shadow_ab", &format!("stale_hits={}", ab.body_stale_incidents), None,
                );
            }
        }
        if let Ok(items) = FeedbackEngine::list_items_from_storage(storage, 50) {
            for item in items.into_iter().filter(|i| !i.status.eq_ignore_ascii_case("closed") && !i.status.eq_ignore_ascii_case("resolved")) {
                Self::record_signal(
                    &mut buckets, &mut counts, home.as_deref(), &workspaces, version, opts.tier,
                    "retro_recurring_friction", "P2", "feedback", &format!("feedback:{}", item.id),
                    &item.title,
                    &now_iso, "feedback", &item.summary, None,
                );
            }
        }

        let ledger_states = load_latest_issue_states(storage);
        let cat_filter = opts.category_filter.as_deref().map(|s| s.trim().to_ascii_lowercase());
        let mut candidates = Vec::new();
        let mut active_fingerprints: BTreeSet<String> = BTreeSet::new();
        let mut category_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut suppressed = 0usize;
        let mut suppressed_cooldown_or_muted = 0usize;
        let mut candidates_with_replay_hint = 0usize;
        for (fp, b) in buckets {
            if let Some(ref f) = cat_filter {
                if !matches_category_filter(f, &b.category) {
                    continue;
                }
            }
            let threshold = if b.severity == "P0" { 1 } else { min_count };
            if b.occurrences < threshold {
                suppressed += 1;
                continue;
            }
            active_fingerprints.insert(fp.clone());
            let report_state =
                classify_candidate_report_state(ledger_states.get(&fp), version, &minor, now);
            if !opts.include_reported && matches!(report_state, "reported_cooldown" | "muted") {
                suppressed_cooldown_or_muted += 1;
                continue;
            }
            let (denominator_calls, friction_rate_bps) =
                denoms.denominator_for(&b.component, &b.category, b.occurrences);
            let env_matrix = EnvironmentMatrix {
                agent_body_version: version.to_string(),
                minor_version: minor.clone(),
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                storage_provider: cfg.storage.provider.clone(),
                mcp_profile: cfg.runtime.mcp_profile.clone(),
                brain_clients: b.clients,
            };
            let labels = labels_for_category(&b.category, &b.severity);
            let gh_dedup_command = format!(
                "gh issue list -R {repo} --state all --search \"{fp}\" --json number,title,state,url"
            );
            if b.replay_hint.is_some() {
                candidates_with_replay_hint += 1;
            }
            *category_counts.entry(b.category.clone()).or_insert(0) += 1;
            record_candidate_metric(&b.category, &b.severity, 1);
            candidates.push(IssueCandidate {
                fingerprint: fp,
                category: b.category,
                severity: b.severity,
                component: b.component,
                normalized_key: b.normalized_key,
                title_hint: b.title_hint,
                occurrences: b.occurrences,
                denominator_calls,
                friction_rate_bps,
                report_state: report_state.to_string(),
                first_seen: b.first_seen,
                last_seen: b.last_seen,
                env_matrix,
                skeleton_evidence: b.evidence,
                suggested_labels: labels,
                gh_dedup_command,
                replay_hint: b.replay_hint,
            });
        }
        candidates.sort_by(|a, b| {
            severity_rank(&a.severity)
                .cmp(&severity_rank(&b.severity))
                .then_with(|| b.occurrences.cmp(&a.occurrences))
                .then_with(|| a.fingerprint.cmp(&b.fingerprint))
        });

        let report_json = serde_json::to_string(&candidates).unwrap_or_default();
        let verified_clean = verify_clean_for_outbound(&report_json, home.as_deref());
        if !verified_clean {
            record_submission_metric("collect_candidates", "privacy_blocked");
            bail!("隐私 fail-closed 复检未通过：issue-candidates 存在疑似敏感残留，已阻断输出");
        }

        let (decayed, prior_reported, decay_rate) =
            compute_post_upgrade_decay(&ledger_states, &active_fingerprints, version);
        let self_observability = IssueFlywheelSelfObservability {
            zero_token_guarantee: true,
            total_events_scanned,
            suppressed_cooldown_or_muted,
            outbound_privacy_blocks_total: outbound_privacy_block_count(),
            post_upgrade_decayed_count: decayed,
            post_upgrade_prior_reported: prior_reported,
            post_upgrade_decay_rate: decay_rate,
            category_counts,
            candidates_with_replay_hint,
        };

        Ok(IssueCandidatesReport {
            schema_version: ISSUE_CANDIDATES_SCHEMA_VERSION.to_string(),
            flywheel_version: ISSUE_FLYWHEEL_VERSION.to_string(),
            generated_at: now_iso,
            window: window.to_string(),
            min_count,
            privacy_tier: opts.tier.as_str().to_string(),
            zero_token_guarantee: true,
            privacy_audit: IssuePrivacyAudit::from_counts(counts, true),
            candidates,
            suppressed_below_threshold: suppressed,
            suppressed_cooldown_or_muted,
            self_observability,
        })
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::{record_hook_telemetry, HookTelemetryEvent};
    use crate::storage::models::AuditEventRecord;

    #[allow(clippy::too_many_arguments)]
    fn mk_audit(
        id: &str,
        cat: &str,
        action: &str,
        target: &str,
        outcome: &str,
        elapsed_us: i64,
        delta: serde_json::Value,
        secs_ago: i64,
    ) -> AuditEventRecord {
        AuditEventRecord {
            event_id: id.into(),
            trace_id: format!("tr-{id}"),
            session_id: "s-1".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "agent".into(),
            actor_id: "emp-1".into(),
            source_channel: "mcp".into(),
            category: cat.into(),
            action: action.into(),
            target_type: "tool".into(),
            target_id: target.into(),
            concurrency_mode: None,
            outcome: outcome.into(),
            before_after_delta: delta,
            elapsed_us,
            evidence_sha256: "0".repeat(64),
            created_at: (Utc::now() - Duration::seconds(secs_ago)).to_rfc3339(),
        }
    }

    #[test]
    fn fingerprint_stable_across_patch_versions_and_host_paths() {
        let k1 = skeletonize_error_code("failed reading /home/alice/proj/a.db from 10.20.30.40 after 123ms");
        let k2 = skeletonize_error_code("failed reading /Users/bob/work/b.db from 192.168.1.9 after 987ms");
        assert_eq!(k1, k2);
        let fp1 = compute_cross_host_fingerprint("self_fault", "mcp_call", &k1, "1.5.1");
        let fp2 = compute_cross_host_fingerprint("self_fault", "mcp_call", &k2, "1.5.9");
        let fp3 = compute_cross_host_fingerprint("self_fault", "mcp_call", &k1, "1.6.0");
        assert!(fp1.starts_with("ab-fp:") && fp1.len() == 18);
        assert_eq!(fp1, fp2);
        assert_ne!(fp1, fp3);
    }

    #[test]
    fn skeletonize_masks_secrets_paths_ips_emails_urls_and_fail_closes() {
        let fake_home = Path::new("/home/secretuser");
        let raw = "key=sk-1234567890abcdefghijklmnop Bearer abcdefghijklmnop postgres://u:p@db.internal/app 10.1.2.3 alice@acme.corp /home/secretuser/work/secret.rs";
        let (clean, counts) = skeletonize_text(raw, Some(fake_home), &[]);
        assert!(!clean.contains("sk-1234567890"));
        assert!(!clean.contains("postgres://"));
        assert!(!clean.contains("10.1.2.3"));
        assert!(!clean.contains("alice@acme.corp"));
        assert!(!clean.contains("/home/secretuser"));
        assert!(counts.url_masks >= 1 && counts.private_ip_masks >= 1 && counts.email_masks >= 1);
        assert!(verify_clean_for_outbound(&clean, Some(fake_home)));
        assert!(!verify_clean_for_outbound("leaked 192.168.10.2", None));
        assert!(!verify_clean_for_outbound("contact ops@example.com", None));
        assert!(!verify_clean_for_outbound("path /home/secretuser/a", Some(fake_home)));
    }

    #[test]
    fn collect_all_six_categories_and_build_draft() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let cfg = Config::default();

        // 1. self_fault (P0, >=1 晋级)
        storage.insert_audit_event(&mk_audit(
            "sf-1", "mcp_call", "body_brief", "t1", "failed", 1000,
            serde_json::json!({"err": "boom 10.0.0.1 alice@acme.com"}), 120,
        ))?;
        // 2. guard_fp (blocked 后 60s 内同 target 成功)
        for i in 0..2 {
            storage.insert_audit_event(&mk_audit(
                &format!("gf-b-{i}"), "hook_pre_guard", "shell_guard", "cmd-x", "blocked", 500,
                serde_json::json!({}), 200 + i * 100,
            ))?;
            storage.insert_audit_event(&mk_audit(
                &format!("gf-s-{i}"), "hook_post_exec", "shell_guard", "cmd-x", "success", 500,
                serde_json::json!({}), 180 + i * 100,
            ))?;
        }
        // 3. waste_signal (distill_reread)
        for i in 0..2 {
            record_hook_telemetry(&storage, &HookTelemetryEvent {
                kind: "distill_reread".into(), brain_client: "claude".into(),
                tool_name: "read_file".into(), action_kind: "distill_fallback_read".into(),
                raw_bytes: 0, out_bytes: 0, saved_bytes: 0, est_tokens_saved: 0,
                exit_code: None, outcome: "observed".into(), detail: "distill_log_reread".into(),
            })?;
            let _ = i;
        }
        // 4. dx_friction (仅 1 条，min_count=2 时应被抑制)
        storage.insert_audit_event(&mk_audit(
            "dx-1", "hook_post_recovery", "run_command", "cli", "failed", 500,
            serde_json::json!({"code": "CLI_USAGE_ERROR"}), 90,
        ))?;
        // 5. perf_regression (elapsed_us >= 100_000)
        for i in 0..2 {
            storage.insert_audit_event(&mk_audit(
                &format!("pf-{i}"), "mcp_call", "body_asset_search", "a1", "success", 150_000,
                serde_json::json!({}), 60 + i,
            ))?;
        }
        // 6. L0 隐私分级：零证据文本
        let rep_l0 = IssueFlywheelEngine::collect_candidates(&storage, &cfg, &IssueCandidatesOptions {
            window: "7d".into(), min_count: 2, tier: PrivacyTier::L0,
            category_filter: None, repo: DEFAULT_GITHUB_REPO.into(), include_reported: false,
        })?;
        assert!(rep_l0.zero_token_guarantee);
        assert!(rep_l0.privacy_audit.verified_clean);
        assert!(rep_l0.candidates.iter().all(|c| c.skeleton_evidence.is_empty()));

        let rep = IssueFlywheelEngine::collect_candidates(&storage, &cfg, &IssueCandidatesOptions {
            window: "7d".into(), min_count: 2, tier: PrivacyTier::L1,
            category_filter: None, repo: DEFAULT_GITHUB_REPO.into(), include_reported: false,
        })?;
        assert!(rep.suppressed_below_threshold >= 1);
        let cats: Vec<&str> = rep.candidates.iter().map(|c| c.category.as_str()).collect();
        assert!(cats.contains(&"self_fault"));
        assert!(cats.contains(&"guard_fp"));
        assert!(cats.contains(&"waste_signal"));
        assert!(cats.contains(&"perf_regression"));
        assert_eq!(rep.candidates[0].severity, "P0");

        let draft = IssueFlywheelEngine::build_draft(&storage, &cfg, &IssueDraftOptions {
            window: "7d".into(), min_count: 2, fingerprint: Some(rep.candidates[0].fingerprint.clone()),
            repo: DEFAULT_GITHUB_REPO.into(), out_path: None, include_llm_bundle: true, include_reported: true,
        })?;
        assert!(draft.issue_markdown.contains(&format!("<!-- {} -->", draft.fingerprint)));
        assert!(draft.dedup_comment_markdown.contains("+1 复现"));
        assert!(!draft.issue_markdown.contains("10.0.0.1"));
        assert!(!draft.issue_markdown.contains("alice@acme.com"));
        assert!(draft.llm_enrichment_bundle.is_some());

        let err = IssueFlywheelEngine::build_draft(&storage, &cfg, &IssueDraftOptions {
            out_path: Some(PathBuf::from("/tmp/safe/../escape.md")), ..Default::default()
        });
        assert!(err.is_err());
        Ok(())
    }

    #[test]
    fn test_wave11_flywheel_skips_tdd_compile_exit_101_prescription_miss() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let cfg = Config::default();
        for i in 0..2 {
            storage.insert_audit_event(&mk_audit(
                &format!("tdd-{i}"),
                "hook_post_recovery",
                "run_command",
                "cargo test",
                "failed",
                1200,
                serde_json::json!({"error_snippet": "Command exited with code 101. error[E0308]: mismatched types"}),
                60 + i,
            ))?;
        }
        let rep = IssueFlywheelEngine::collect_candidates(&storage, &cfg, &IssueCandidatesOptions {
            window: "7d".into(), min_count: 2, tier: PrivacyTier::L1,
            category_filter: Some("prescription_miss".into()), repo: DEFAULT_GITHUB_REPO.into(), include_reported: false,
        })?;
        assert!(rep.candidates.is_empty(), "TDD compile/test exit 101 must not trigger prescription_miss: {:?}", rep.candidates);
        Ok(())
    }
}
