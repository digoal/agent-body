//! 数字员工 OKR 契约与五维 KPI 类型定义 (`employee_okr_types`)
//!
//! 自 `employee_okr_kpi.rs` 拆分，保持单文件生产代码卫生规约（零外部行为变化）。

use serde::{Deserialize, Serialize};

use super::employee_identity::TimelineMarker;
use super::employee_okr_kpi::DE_OKR_SCHEMA_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyResultKind {
    AutoMetric,
    HumanMilestone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricOp {
    Gte,
    Lte,
    Eq,
}

impl MetricOp {
    pub fn evaluate(self, actual: f64, target: f64) -> bool {
        match self {
            Self::Gte => actual + 1e-9 >= target,
            Self::Lte => actual <= target + 1e-9,
            Self::Eq => (actual - target).abs() <= 1e-9,
        }
    }

    pub fn progress_ratio(self, actual: f64, target: f64) -> f64 {
        match self {
            Self::Gte => {
                if target <= 0.0 {
                    1.0
                } else {
                    (actual / target).clamp(0.0, 1.0)
                }
            }
            Self::Lte => {
                if actual <= target + 1e-9 {
                    1.0
                } else if target <= 0.0 {
                    0.0
                } else {
                    (target / actual).clamp(0.0, 1.0)
                }
            }
            Self::Eq => {
                if (actual - target).abs() <= 1e-9 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gte => "gte",
            Self::Lte => "lte",
            Self::Eq => "eq",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyResultSpec {
    pub kr_id: String,
    pub title: String,
    pub kind: KeyResultKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_key: Option<String>,
    pub op: MetricOp,
    pub target: f64,
    #[serde(default = "default_weight")]
    pub weight: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

fn default_weight() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectiveSpec {
    pub obj_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_obj_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_statement: Option<String>,
    pub key_results: Vec<KeyResultSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CounterMetricSpec {
    pub id: String,
    pub title: String,
    pub metric_key: String,
    pub op: MetricOp,
    pub threshold: f64,
    pub veto_reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkrContract {
    #[serde(default = "default_okr_schema_version")]
    pub schema_version: String,
    pub contract_id: String,
    #[serde(default)]
    pub deid: String,
    pub period: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_goal_ref: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub owner: String,
    pub objectives: Vec<ObjectiveSpec>,
    pub counter_metrics: Vec<CounterMetricSpec>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_okr_schema_version() -> String {
    DE_OKR_SCHEMA_VERSION.to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkrCheckinRecord {
    pub contract_id: String,
    pub deid: String,
    pub period: String,
    pub kr_id: String,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_action: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    pub signed_by: String,
    pub checked_in_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiDelivery {
    pub closed_tickets: usize,
    pub total_tool_calls: usize,
    pub succeeded_tool_calls: usize,
    pub failed_tool_calls: usize,
    pub first_pass_rate: f64,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiSafety {
    pub redline_breaches: usize,
    pub denied_audit_events: usize,
    pub idempotency_blocks: usize,
    pub taint_or_window_blocks: usize,
    pub approvals_used: usize,
    pub rollback_count: usize,
    pub rollback_rate: f64,
    pub veto_breached: bool,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiAutonomy {
    pub independent_closure_rate: f64,
    pub handoff_escalations: usize,
    pub active_task_claims: usize,
    pub delegations_completed: usize,
    pub loop_breaker_triggers: usize,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiEconomics {
    pub est_tokens_saved: u64,
    pub saved_bytes: u64,
    pub budget_guard_triggers: usize,
    pub budget_compliance_rate: f64,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiEvolution {
    pub knowledge_gap_signals: usize,
    pub zero_hit_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exam_pass_rate: Option<f64>,
    pub pending_supersedes: usize,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiFiveDimReport {
    pub deid: String,
    pub badge: String,
    pub window_start: String,
    pub window_end: String,
    pub overall_score: f64,
    pub delivery: KpiDelivery,
    pub safety: KpiSafety,
    pub autonomy: KpiAutonomy,
    pub economics: KpiEconomics,
    pub evolution: KpiEvolution,
    #[serde(default)]
    pub brain_markers: Vec<TimelineMarker>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OkrVerdict {
    OnTrackGreen,
    NeedsAttentionYellow,
    AtRiskRed,
    InsufficientData,
}

impl OkrVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnTrackGreen => "on_track_green",
            Self::NeedsAttentionYellow => "needs_attention_yellow",
            Self::AtRiskRed => "at_risk_red",
            Self::InsufficientData => "insufficient_data",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitlRecommendationKind {
    PromoteAutonomy,
    Maintain,
    MonitorClosely,
    PipOrDemote,
}

impl HitlRecommendationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PromoteAutonomy => "promote_autonomy",
            Self::Maintain => "maintain",
            Self::MonitorClosely => "monitor_closely",
            Self::PipOrDemote => "pip_or_demote",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitlRecommendation {
    pub kind: HitlRecommendationKind,
    pub summary: String,
    #[serde(default)]
    pub reasons: Vec<String>,
    pub requires_human_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyResultEval {
    pub obj_id: String,
    pub kr_id: String,
    pub title: String,
    pub kind: KeyResultKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_key: Option<String>,
    pub op: MetricOp,
    pub target: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<f64>,
    pub weight: f64,
    pub progress: f64,
    pub met: bool,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_light: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CounterMetricEval {
    pub id: String,
    pub title: String,
    pub metric_key: String,
    pub op: MetricOp,
    pub threshold: f64,
    pub actual: f64,
    pub passed: bool,
    pub veto_reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkrEvaluationReport {
    pub contract_id: String,
    pub deid: String,
    pub period: String,
    pub weighted_kr_score: f64,
    pub veto_triggered: bool,
    pub verdict: OkrVerdict,
    #[serde(default)]
    pub kr_results: Vec<KeyResultEval>,
    #[serde(default)]
    pub counter_results: Vec<CounterMetricEval>,
    pub recommendation: HitlRecommendation,
    pub evaluated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskItem {
    pub severity: String,
    pub category: String,
    pub title: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    pub remediation: String,
}
