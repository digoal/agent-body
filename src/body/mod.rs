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
pub mod awaken_driver;
pub mod capsule_lease;
pub mod consciousness;
pub mod consciousness_context;
pub mod consciousness_hypothesis;
pub mod consciousness_verify;
pub mod continuity;
mod continuity_helpers;
mod continuity_scope;
pub mod employee_delegation_rollup;
pub mod employee_exec;
pub mod employee_fleet;
pub mod employee_hr_ops;
pub mod employee_identity;
pub mod employee_kpi_calc;
pub mod employee_lease;
pub mod employee_monthly;
pub mod employee_okr_kpi;
mod employee_okr_types;
pub mod employee_report;
pub mod employee_review;
mod employee_review_types;
pub mod employee_review_calibration;
pub mod employee_self_retro;
pub mod employee_shadow;
pub mod employee_shift;
pub mod envelope;
pub mod ifc_vault;
#[cfg(feature = "kernel-runtime")]
pub mod kernel_runtime;
pub mod live_search;
pub mod manifest;
pub mod obs_log;
pub mod pdp_engine;
mod pdp_invariants;
pub mod perf;
pub mod policy;
pub mod runtime_ab;
pub mod runtime_ab_report;
pub mod trajectory_guard;
pub mod vitals;
pub mod work_receipt;

pub use agent_identity::{derive_agent_id, enter as enter_identity_scope, IdentityScope, AgentIdentity, IdentityConfig, ANONYMOUS_AGENT_ID};
pub use approval::{
    canonical_payload_sha256, consume_approval_token, consume_approval_token_bound,
    consume_approval_token_bound_at, issue_approval_token, issue_approval_token_bound,
    ApprovalBindOptions, ApprovalTicket, IssuedApproval, APPROVAL_AGENT_MISMATCH,
    APPROVAL_PAYLOAD_MISMATCH, APPROVAL_STREAM, DEFAULT_APPROVAL_TTL_SECS,
    TELEMETRY_KIND_APPROVAL_BINDING,
};
pub use awaken_driver::{
    awaken_driver_metrics_snapshot, list_awaken_drivers, resolve_awaken_drivers_dir,
    run_awaken_driver, AwakenDriverDescriptor, AwakenDriverManifest, AwakenDriverRunReport,
    AWAKEN_DRIVER_PROTOCOL,
};
pub use consciousness::{
    compute_thermodynamics_ledger, consciousness_metrics_snapshot, consciousness_status_report,
    consume_morning_epiphany_for_brief, evaluate_free_energy, find_impulse_by_id,
    latest_staged_impulse, list_consciousness_stream, pulse_consciousness, AwakeningImpulse,
    ConsciousnessMode, ConsciousnessStatusReport, ConsciousnessStreamEvent, FreeEnergySnapshot,
    InspirationBreakdown, PulseOutcome, TokenThermodynamicsLedger, CONSCIOUSNESS_STREAM,
    MAX_EPIPHANY_BRIEF_BYTES, TELEMETRY_KIND_CONSCIOUSNESS,
};
pub use consciousness_context::{
    build_free_energy_trajectory, classify_triple_network_salience,
    compute_allostasis_calibration, count_open_impulses_and_deliveries,
    hydrate_somatic_context_cards, reconcile_conflict_entries, settle_resolved_open_impulses,
    AllostasisCalibration, FreeEnergyPoint, InteroceptiveSettleSummary, SomaticContextCard,
    TripleNetworkSalience, MAX_CONTEXT_CARDS, MAX_CONTEXT_PACK_BYTES,
};
pub use consciousness_hypothesis::{
    build_introspection_thread, derive_hypothesis_predicate, detect_serendipity_sparks_detailed,
    find_hypothesis_by_id, list_hypotheses, normalize_hypothesis_predicate, register_hypothesis,
    verify_open_hypotheses, ConsciousnessHypothesis, HypothesisVerificationSummary,
    IntrospectionThreadSummary, PriorCrystalDigest, SerendipitySpark, DEFAULT_VERIFY_AFTER_HOURS,
    MAX_HYPOTHESIS_CLAIM_BYTES, MAX_THREAD_SUMMARY_BYTES,
};
pub use consciousness_verify::{
    settle_awakening, SettleAwakeningInput, SettleAwakeningOutcome,
};
pub use continuity::{ContinuityInput, ContinuityManager};
pub use envelope::{AutonomyEnvelope, AutonomyLevel, EnvelopeDecision, EnvelopeRuleSpec};
pub use ifc_vault::{
    evaluate_information_flow, verify_pid_identity, BoundarySecretVault, Confidentiality,
    FlowDecision, Integrity, PidIdentity, ResolvedHeaderSecret, SecretBinding, SecretValueSource,
    SinkPolicy, TaintLabel, VaultError, REDACTED_SECRET_PLACEHOLDER, SECRET_REF_PREFIX,
};
pub use live_search::{LiveSearchHit, LiveSearchRun};
pub use manifest::{compute_body_id, BodyManifest, BodyManifestEngine, OrganStatus};
pub use pdp_engine::{
    builtin_baseline_policy_rules, verify_policy_set_invariants, AdminGovernanceState,
    DeclarativePdpEngine, InvariantProofReport, InvariantViolation, OwnerConfigState,
    PolicyCondition, PolicyContext, PolicyEffect, PolicyEngine, PolicyEvalResult, PolicyFallback,
    PolicyMode, PolicyRule,
};
pub use perf::{
    flagship_metrics_json_value, render_flagship_prometheus_metrics, BodyPerfEngine,
    BodyTimeModel, KernelSelfTelemetry, OperationStatRow, PerfDiffReport, PerfFinding,
    PerfReportMeta, PerfSnapshot, PerfSnapshotMeta, PerfTuneReport, WaitEventGuard, WaitEventId,
    WaitEventRegistry, WaitEventSnapshotRow,
};
pub use policy::{classify_mcp_action, CapabilityScope, PolicyConfig, PolicyDecisionPoint, PolicyRequest};
pub use trajectory_guard::{
    builtin_trajectory_rules, is_destructive_action, TrajectoryEvalResult, TrajectoryGuard,
    TrajectoryRule, DEFAULT_TRAJECTORY_WINDOW,
};
pub use runtime_ab::{
    AbAnalysisReport, AbBodyHitView, AbCompareOptions, AbDetailedCompareReport, AbKindStats,
    LiveAssetHit, ShadowAbComparison, ShadowAbEngine,
};
pub use vitals::{HomeostasisHealReport, HomeostasisVitals, HomeostasisVitalsEngine, VitalDimension};
pub use work_receipt::{
    compute_receipt_body_sha256, generate_work_receipt, list_work_receipts, verify_work_receipt,
    GenerateWorkReceiptInput, ToolCallsSummary, WorkOrderReceipt, WorkReceiptVerification,
    TELEMETRY_KIND_WORK_RECEIPT, WORK_RECEIPT_SCHEMA_VERSION, WORK_RECEIPT_STREAM,
};
