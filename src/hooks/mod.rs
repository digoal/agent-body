use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod auto_sync;
pub mod auto_yield;
pub mod bridge;
pub(crate) mod bridge_cli;
pub mod bridge_clients;
pub mod budget_guard;
pub(crate) mod bridge_helpers;
pub(crate) mod bridge_lifecycle;
mod bridge_lifecycle_handoff;
pub(crate) mod bridge_tool;
pub(crate) mod bridge_tool_helpers;
pub(crate) mod cognitive_loop;
pub mod bus;
pub mod change_window;
pub mod client_gen;
pub mod cmd_escape_norm;
pub(crate) mod client_merge;
pub(crate) mod client_templates;
pub(crate) mod client_templates_ext;
pub mod client_uninstall;
pub mod connectors;
pub mod diagnoser;
mod diagnoser_helpers;
mod diagnoser_rules;
pub(crate) mod destructive_sql_script;
pub mod dispatcher;
pub mod distill;
pub(crate) mod distill_profiles;
mod distill_strategies;
pub mod event_bus;
pub mod failure_harvest;
pub mod failure_taxonomy;
pub(crate) mod handoff_verify;
pub mod idempotency_guard;
pub mod loop_breaker;
pub mod middleware;
pub mod outline;
pub mod pipeline;
pub mod preflight_edit;
pub mod prescription;
pub(crate) mod procedural_playbook;
pub mod push;
pub mod read_ledger;
pub(crate) mod read_ledger_io;
pub(crate) mod read_ledger_cross;
pub(crate) mod read_ledger_cross_inspect;
pub(crate) mod read_ledger_helpers;
pub mod reflex_bus;
pub mod session_taint;
mod session_taint_classify;
pub mod shell_guard;
pub(crate) mod shell_guard_extract;
pub(crate) mod shell_guard_ports;
pub(crate) mod shell_guard_script;
pub mod replay_bench;
pub(crate) mod replay_bench_helpers;
pub(crate) mod replay_bench_sim;
pub(crate) mod session_context;
pub mod sovereign_ledger;
pub mod telemetry_sink;
pub mod temporal_policy;
pub mod token_audit;
pub(crate) mod token_audit_clients;
pub(crate) mod token_audit_helpers;
pub mod token_guard;
pub(crate) mod token_guard_cmd;
pub(crate) mod token_guard_templates;
pub mod undo_checkpoint;
pub mod verify_gate;
pub mod watermark;
pub mod write_through;
pub(crate) mod write_through_shell;

pub use auto_sync::{AutoSyncEngine, AutoSyncResult};
pub use bridge_clients::BridgeClient;
pub use bus::{
    BrainConnector, BusContext, BusInvocation, BusPrimitive, BusVerdict, CapabilityNegotiator,
    ClientCapabilityProfile, EnforcementTier, MiddlewareOutcome, MiddlewarePhase,
    NegotiatedSurface, PipelineResult, ReflexMiddleware, ReflexPipeline,
};
pub use client_gen::{
    ClientHookGenerator, ClientType, GeneratedCompanionFile, GeneratedHookConfig,
};
pub use connectors::{
    compute_upstream_digest, default_shim_dir, evaluate_shim_command,
    evaluate_upstream_supply_chain, format_install_report, format_shim_deny_stderr,
    format_status_report, format_uninstall_report, gateway_default_pdp_engine, has_active_shims,
    install_shims, is_readonly_fast_path, is_shim_dir_on_path, is_supported_shim_command,
    namespace_tool_name, resolve_real_binary, shell_shim_default_pdp_engine, shim_status,
    split_namespaced_tool, try_dispatch_argv0_shim, uninstall_shims, McpGatewayConnector,
    NativeHookConnector, ShellShimConnector, ShimCommandStatus, ShimEvalOutcome,
    ShimInstallOptions, ShimInstallReport, ShimManifest, ShimStatusReport, ShimUninstallReport,
    UpstreamSupplyChainOutcome, SHIM_COMMANDS, SHIM_DENY_EXIT_CODE,
};
pub use middleware::{
    AuditObservation, CapabilityAuditMiddleware, DistillPostMiddleware, DualAuditMiddleware,
    IfcGuardMiddleware, IfcOutputScrubMiddleware, PdpGuardMiddleware, TrajectoryGuardMiddleware,
};
pub use diagnoser::{
    ActionConcurrencyMode, ConcurrencyClassification, ConcurrencyPolicyClassifier,
    FailureRecoveryPrescription, OptimisticFailureDiagnoser,
};
pub use dispatcher::{HookAction, HookDispatcher, HookFilter, HookRule};
pub use distill::{distill_output, run_distill_cli, DistillKind, DistillOutput};
pub use event_bus::{EventBus, EventBusHandle};
pub use failure_harvest::{
    format_harvest_report_table, run_harvest_cli, FailureHarvester, HarvestOptions,
    HarvestReplayVerification, HarvestReport, HarvestedCase,
};
pub use outline::{extract_file_outline, format_outline_compact, FileOutline, OutlineItem};
pub use pipeline::{
    HookAuditRecord, HookPipeline, HookPipelineEngine, HookStep, OnFailureStrategy,
    PipelineExecutionStatus,
};
pub use read_ledger::{
    CrossSessionClientStats, CrossSessionDigestEntry, CrossSessionLedgerSummary,
    CrossSessionPruneResult, CrossSessionStaleBreakdown, CrossSessionWorkspaceStats,
    FileReadCoverageSummary, LedgerEvent, ReadLedgerDecision, ReadLedgerRequest, ReadLedgerStore,
    SessionLedgerSummary, SubagentLedgerSummary,
};
pub use replay_bench::{
    format_replay_batch_table, run_replay_bench_cli, CrossSessionContinuityStats,
    ReplayBenchBatchReport, ReplayBenchEngine, ReplayBenchOptions, ReplayClientSummary,
    ReplayPolicyStats, ReplaySavingHighlight, ReplaySessionReport,
};
pub use sovereign_ledger::{
    dispatch_body_state_sovereign_ledger, format_sovereign_ledger_table, BrainComparisonRow,
    HardLimitMoatSummary, SovereignLedgerEngine, SovereignLedgerReport, VendorConflictMoatSummary,
};
pub use token_audit::{
    format_batch_report_table, run_token_audit_cli, TokenAuditAnalyzer, TokenAuditBatchReport,
    TokenAuditOptions, TokenAuditReport,
};
#[cfg(unix)]
pub use push::UdsBroadcaster;
pub use push::{bridge_event_bus_to_sse, WebhookDeliveryReport, WebhookPusher};
pub use token_guard::{TokenGuardDecision, TokenGuardEngine, TokenGuardPolicy};
pub use watermark::{
    apply_watermark_to_policy, ContextWatermarkTier, WatermarkSnapshot, WatermarkStore,
};
pub use write_through::{
    configured_sync_max_bytes, extract_shell_write_targets, invalidate_and_sync_file,
    invalidate_and_sync_file_with_limit, is_async_post_sync_forced, WriteThroughAction,
    WriteThroughReport, DEFAULT_SYNC_MAX_BYTES, ENV_ASYNC_POST_SYNC,
};

/// Agent Body 系统生命周期与宿主物理事实事件枚举 (零捏造，规约 #5)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "payload")]
pub enum BodyEvent {
    /// 物理文件创建 (inotify / agent 产出)
    FileCreated {
        path: String,
        source: String,
        timestamp: String,
    },
    /// 物理文件修改
    FileModified {
        path: String,
        source: String,
        timestamp: String,
    },
    /// 物理文件删除
    FileDeleted {
        path: String,
        source: String,
        timestamp: String,
    },
    /// 资产正式入库登记
    AssetRegistered {
        path: String,
        object_type: String,
        owner: String,
        security_level: String,
        timestamp: String,
    },
    /// 长期记忆写入
    MemoryAdded {
        memory_id: String,
        memory_type: String,
        summary: Option<String>,
        tags: Vec<String>,
        timestamp: String,
    },
    /// 长期记忆更新
    MemoryUpdated {
        memory_id: String,
        memory_type: String,
        tags: Vec<String>,
        timestamp: String,
    },
    /// 宿主应用服务状态变更 (systemd 等)
    ServiceStatusChanged {
        service_name: String,
        old_status: String,
        new_status: String,
        timestamp: String,
    },
    /// 宿主端口状态变更
    PortChanged {
        port: u16,
        status: String,
        process_name: Option<String>,
        pid: Option<u32>,
        timestamp: String,
    },
    /// 多 Agent 协作锁成功持有
    LockAcquired {
        resource_type: String,
        resource_id: String,
        holder_agent: String,
        ttl_seconds: u64,
        timestamp: String,
    },
    /// 多 Agent 协作锁释放或失效
    LockReleased {
        resource_type: String,
        resource_id: String,
        holder_agent: String,
        timestamp: String,
    },
    /// 协作锁等待队列中的 Agent 被主动唤醒 (Phase 17)
    LockWaiterNotified {
        wait_id: String,
        resource_type: String,
        resource_id: String,
        notified_agent: String,
        timestamp: String,
    },
    /// Agent 会话开工
    SessionStarted {
        session_id: String,
        agent_id: Option<String>,
        timestamp: String,
    },
    /// Agent 会话结清归档
    SessionClosed {
        session_id: String,
        cleaned_files_count: usize,
        saved_memory_id: Option<String>,
        timestamp: String,
    },
}

impl BodyEvent {
    /// 获取事件类型字符串标识
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::FileCreated { .. } => "on_file_created",
            Self::FileModified { .. } => "on_file_modified",
            Self::FileDeleted { .. } => "on_file_deleted",
            Self::AssetRegistered { .. } => "on_asset_registered",
            Self::MemoryAdded { .. } => "on_memory_added",
            Self::MemoryUpdated { .. } => "on_memory_updated",
            Self::ServiceStatusChanged { .. } => "on_service_status_changed",
            Self::PortChanged { .. } => "on_port_changed",
            Self::LockAcquired { .. } => "on_lock_acquired",
            Self::LockReleased { .. } => "on_lock_released",
            Self::LockWaiterNotified { .. } => "on_lock_waiter_notified",
            Self::SessionStarted { .. } => "on_session_started",
            Self::SessionClosed { .. } => "on_session_closed",
        }
    }

    /// 提取事件涉及的主要路径 (若有)
    pub fn target_path(&self) -> Option<&str> {
        match self {
            Self::FileCreated { path, .. }
            | Self::FileModified { path, .. }
            | Self::FileDeleted { path, .. }
            | Self::AssetRegistered { path, .. } => Some(path.as_str()),
            _ => None,
        }
    }

    /// 转换为 JSON Value 用于通知或序列化
    pub fn to_json_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}
