//! RFC 36 Issue 飞轮数据模型与常量（从 `feedback/issue_flywheel/mod.rs` 拆分）。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::submitter::LlmEnrichmentBundle;

pub const ISSUE_CANDIDATES_SCHEMA_VERSION: &str = "agent-body.issue-candidates.v1";
pub const ISSUE_FLYWHEEL_VERSION: &str = "2.0";
pub const DEFAULT_GITHUB_REPO: &str = "digoal/agent-body";

pub(super) fn default_report_state() -> String {
    "new".to_string()
}

pub(super) fn default_flywheel_version() -> String {
    ISSUE_FLYWHEEL_VERSION.to_string()
}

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
    pub(super) fn merge(&mut self, other: &PrivacyCounts) {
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
    pub(super) fn from_counts(c: PrivacyCounts, verified_clean: bool) -> Self {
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

