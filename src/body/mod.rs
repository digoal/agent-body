//! Agent 本体中枢 (`src/body/` — 第 27 模块 · Phase 44)
//!
//! 对齐规约 #1, #2, #3, #8, #27：
//! - 脑体分离：LLM/客户端为瞬态大脑，本模块收敛宿主躯干的六大生理器官能力；
//! - `BodyManifest`：确定性 `body_id`、六器官自省与边界声明；
//! - `AutonomyEnvelope`：`L0_OBSERVE` / `L1_AUTONOMIC` / `L2_SUPERVISED` / `L3_FORBIDDEN` 四级自治包络；
//! - `ContinuityCapsule`：`<=300 tok` 脱敏抗投毒跨大脑接力胶囊 (`body_checkpoints`)；
//! - `HomeostasisVitals`：五维生命体征雷达与 `L1` 可逆稳态自愈反射。

pub mod agent_identity;
pub mod approval;
pub mod continuity;
mod continuity_scope;
pub mod envelope;
#[cfg(feature = "kernel-runtime")]
pub mod kernel_runtime;
pub mod live_search;
pub mod manifest;
pub mod obs_log;
pub mod perf;
pub mod policy;
pub mod runtime_ab;
pub mod runtime_ab_report;
pub mod vitals;

pub use agent_identity::{derive_agent_id, enter as enter_identity_scope, IdentityScope, AgentIdentity, IdentityConfig, ANONYMOUS_AGENT_ID};
pub use approval::{consume_approval_token, issue_approval_token, ApprovalTicket, IssuedApproval, APPROVAL_STREAM, DEFAULT_APPROVAL_TTL_SECS};
pub use continuity::{ContinuityInput, ContinuityManager};
pub use envelope::{AutonomyEnvelope, AutonomyLevel, EnvelopeDecision, EnvelopeRuleSpec};
pub use live_search::{LiveSearchHit, LiveSearchRun};
pub use manifest::{compute_body_id, BodyManifest, BodyManifestEngine, OrganStatus};
pub use perf::{
    flagship_metrics_json_value, render_flagship_prometheus_metrics, BodyPerfEngine,
    BodyTimeModel, KernelSelfTelemetry, OperationStatRow, PerfDiffReport, PerfFinding,
    PerfReportMeta, PerfSnapshot, PerfSnapshotMeta, PerfTuneReport, WaitEventGuard, WaitEventId,
    WaitEventRegistry, WaitEventSnapshotRow,
};
pub use policy::{classify_mcp_action, CapabilityScope, PolicyConfig, PolicyDecisionPoint, PolicyRequest};
pub use runtime_ab::{
    AbAnalysisReport, AbBodyHitView, AbCompareOptions, AbDetailedCompareReport, AbKindStats,
    LiveAssetHit, ShadowAbComparison, ShadowAbEngine,
};
pub use vitals::{HomeostasisHealReport, HomeostasisVitals, HomeostasisVitalsEngine, VitalDimension};
