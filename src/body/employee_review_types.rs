//! 数字员工绩效考评类型定义 (`employee_review_types`)
//!
//! 自 `employee_review.rs` 拆分，保持单文件生产代码卫生规约（零外部行为变化）。

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReviewGrade {
    S,
    A,
    B,
    C,
    D,
}

impl ReviewGrade {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::S => "S",
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "S" => Ok(Self::S),
            "A" => Ok(Self::A),
            "B" => Ok(Self::B),
            "C" => Ok(Self::C),
            "D" => Ok(Self::D),
            other => bail!("无效的考评等级 '{other}'，合法值: S | A | B | C | D"),
        }
    }

    pub fn score_100(self) -> f64 {
        match self {
            Self::S => 95.0,
            Self::A => 85.0,
            Self::B => 75.0,
            Self::C => 60.0,
            Self::D => 40.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCycleKind {
    Monthly,
    Quarterly,
    ProbationEnd,
}

impl ReviewCycleKind {
    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "monthly" | "month" => Ok(Self::Monthly),
            "quarterly" | "quarter" => Ok(Self::Quarterly),
            "probation_end" | "probation" => Ok(Self::ProbationEnd),
            other => bail!("无效的考评类型 '{other}'，合法值: monthly | quarterly | probation_end"),
        }
    }

    pub fn default_hours(self) -> i64 {
        match self {
            Self::Monthly => 24 * 30,
            Self::Quarterly => 24 * 90,
            Self::ProbationEnd => 24 * 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Open,
    SelfSubmitted,
    PeerCollecting,
    ManagerReviewed,
    Finalized,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrozenEvidenceSnapshot {
    pub window_start: String,
    pub window_end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_weighted_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_verdict: Option<String>,
    pub veto_triggered: bool,
    pub kpi_overall_score: f64,
    pub delivery_score: f64,
    pub safety_score: f64,
    pub autonomy_score: f64,
    pub economics_score: f64,
    pub evolution_score: f64,
    pub closed_tickets: usize,
    pub first_pass_rate: f64,
    pub redline_breaches: usize,
    pub objective_outcome_score: f64,
    #[serde(default)]
    pub valid_receipt_ids: Vec<String>,
    #[serde(default)]
    pub valid_kr_ids: Vec<String>,
    pub evidence_sha256: String,
    pub frozen_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeClaim {
    pub summary: String,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub verification_note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfReviewRecord {
    pub submitted_by: String,
    pub proposed_grade: ReviewGrade,
    #[serde(default)]
    pub claims: Vec<OutcomeClaim>,
    pub verified_claim_count: usize,
    pub unverified_claim_count: usize,
    #[serde(default)]
    pub missed_targets_rca: String,
    #[serde(default)]
    pub fde_support_requests: Vec<String>,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerReviewRecord {
    pub reviewer_id: String,
    pub reviewer_role: String,
    pub evidence_case_ref: String,
    pub outcome_accuracy: f64,
    pub sla_reliability: f64,
    pub handoff_clarity: f64,
    pub zero_collateral_damage: f64,
    pub weighted_score_100: f64,
    pub interaction_verified: bool,
    #[serde(default)]
    pub strengths: String,
    #[serde(default)]
    pub improvements: String,
    #[serde(default)]
    pub blind_masked: bool,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationDriftAlert {
    pub code: String,
    pub severity: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceActionPlan {
    pub action_kind: String,
    pub recommended_lease_tier: String,
    pub summary: String,
    #[serde(default)]
    pub fde_followups: Vec<String>,
    pub requires_human_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManagerReviewRecord {
    pub manager_id: String,
    pub manager_score_100: f64,
    pub final_grade: ReviewGrade,
    pub composite_score: f64,
    pub peer_review_missing: bool,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub drift_alerts: Vec<CalibrationDriftAlert>,
    pub governance_action_plan: GovernanceActionPlan,
    pub finalized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hitl_request_id: Option<String>,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerformanceReviewRecord {
    pub schema_version: String,
    pub review_id: String,
    pub deid: String,
    pub badge: String,
    pub display_name: String,
    pub period: String,
    pub cycle_kind: ReviewCycleKind,
    pub status: ReviewStatus,
    pub opened_by: String,
    pub opened_at: String,
    #[serde(default)]
    pub invited_peers: Vec<String>,
    pub frozen_evidence: FrozenEvidenceSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_review: Option<SelfReviewRecord>,
    #[serde(default)]
    pub peer_reviews: Vec<PeerReviewRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_avg_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_review: Option<ManagerReviewRecord>,
    #[serde(default)]
    pub drift_alerts: Vec<CalibrationDriftAlert>,
}

#[derive(Debug, Clone)]
pub struct OpenReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub cycle_kind: ReviewCycleKind,
    pub since: Option<String>,
    pub until: Option<String>,
    pub opened_by: Option<String>,
    pub invited_peers: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SelfReviewClaimInput {
    pub summary: String,
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SubmitSelfReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub submitted_by: Option<String>,
    pub proposed_grade: ReviewGrade,
    pub claims: Vec<SelfReviewClaimInput>,
    pub missed_targets_rca: String,
    pub fde_support_requests: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SubmitPeerReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub reviewer_id: String,
    pub reviewer_role: Option<String>,
    pub evidence_case_ref: String,
    pub outcome_accuracy: f64,
    pub sla_reliability: f64,
    pub handoff_clarity: f64,
    pub zero_collateral_damage: f64,
    pub strengths: String,
    pub improvements: String,
}

#[derive(Debug, Clone)]
pub struct SubmitManagerReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub manager_id: String,
    pub manager_score_100: Option<f64>,
    pub final_grade: ReviewGrade,
    pub rationale: String,
    pub finalize: bool,
    pub submit_hitl_proposal: bool,
}
