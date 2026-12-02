use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use agent_body_kernel::{KernelRuntime, SqliteCoreTableAm};
use agent_body_sdk::{
    ActionEnvelope, AuditEnvelope, AutonomyLevel, BodyExtension, ClientAuthContext, EmitAuditHook,
    EventQueryFilter, EvidenceTuple, ExtensionKind, ExtensionMeta, ExtensionRegistrar, FdwRoutine,
    FdwScanState, FdwSourceHealth, FunctionCallInfo, HookRegistration, KernelEventRecord,
    KernelServices, PolicyDecision, ProbeContext, ProcRoutine, ProcSpec, ProcVolatility,
    TableAmRoutine, TransportKind, SDK_API_VERSION,
};
use rusqlite::Connection;
use tempfile::NamedTempFile;

struct EchoProc;

impl ProcRoutine for EchoProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "action_echo",
            cli_path: &["action", "echo"],
            rest_route: ("POST", "/api/v1/action/echo"),
            profiles: &["full"],
            volatility: ProcVolatility::Stable,
            autonomy_level: AutonomyLevel::L1Autonomic,
            input_schema: serde_json::json!({"type": "object"}),
            provenance_rule: None,
        }
    }

    fn invoke(
        &self,
        fcinfo: FunctionCallInfo,
        ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        let action = fcinfo.action.expect("proc action envelope");
        assert_eq!(ctx.action, Some(action.clone()));
        assert_eq!(action.policy, PolicyDecision::Allow);
        Ok(serde_json::json!({
            "action_id": action.action_id,
            "trace_id": action.trace_id,
            "capability": action.capability,
        }))
    }
}

struct ForbiddenProc;

impl ProcRoutine for ForbiddenProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "action_forbidden",
            cli_path: &["action", "forbidden"],
            rest_route: ("POST", "/api/v1/action/forbidden"),
            profiles: &["full"],
            volatility: ProcVolatility::Volatile,
            autonomy_level: AutonomyLevel::L3Forbidden,
            input_schema: serde_json::json!({"type": "object"}),
            provenance_rule: None,
        }
    }

    fn invoke(
        &self,
        _fcinfo: FunctionCallInfo,
        _ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        panic!("L3 proc must not execute");
    }
}

static SUPERVISED_INVOKED: AtomicBool = AtomicBool::new(false);

struct SupervisedProc;

impl ProcRoutine for SupervisedProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "action_supervised",
            cli_path: &["action", "supervised"],
            rest_route: ("POST", "/api/v1/action/supervised"),
            profiles: &["full"],
            volatility: ProcVolatility::Volatile,
            autonomy_level: AutonomyLevel::L2Supervised,
            input_schema: serde_json::json!({"type": "object"}),
            provenance_rule: None,
        }
    }

    fn invoke(
        &self,
        _fcinfo: FunctionCallInfo,
        _ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        SUPERVISED_INVOKED.store(true, Ordering::SeqCst);
        Ok(serde_json::json!({"ok": true}))
    }
}

struct FailingAuditHook;

impl EmitAuditHook for FailingAuditHook {
    fn hook_id(&self) -> &'static str {
        "test:failing-audit"
    }

    fn emit(&self, _envelope: &AuditEnvelope) -> anyhow::Result<()> {
        anyhow::bail!("audit sink unavailable")
    }
}

struct ActionFdw;

impl FdwRoutine for ActionFdw {
    fn fdw_id(&self) -> &'static str {
        "fdw:action_fdw"
    }

    fn supported_types(&self) -> &'static [&'static str] {
        &["entity:action_test"]
    }

    fn explain_source(&self, _ctx: &ProbeContext) -> FdwSourceHealth {
        FdwSourceHealth {
            healthy: true,
            degraded_reason: None,
            missing_deps: vec![],
        }
    }

    fn begin_scan(
        &self,
        _target: Option<&str>,
        ctx: &ProbeContext,
    ) -> anyhow::Result<Box<dyn FdwScanState>> {
        let action = ctx.action.clone().expect("fdw action envelope");
        assert_eq!(action.capability, "fdw:action_fdw");
        assert_eq!(action.policy, PolicyDecision::Allow);
        Ok(Box::new(ActionFdwScan))
    }

    fn poll_drift(
        &self,
        _cursor: Option<&str>,
        _ctx: &ProbeContext,
    ) -> anyhow::Result<(Vec<EvidenceTuple>, Option<String>)> {
        Ok((vec![], None))
    }
}

struct ActionFdwScan;

impl FdwScanState for ActionFdwScan {
    fn iterate_scan(&mut self, _batch_limit: usize) -> anyhow::Result<Vec<EvidenceTuple>> {
        Ok(vec![])
    }

    fn end_scan(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
}

struct ActionExtension;

impl BodyExtension for ActionExtension {
    fn meta(&self) -> ExtensionMeta {
        ExtensionMeta {
            ext_id: "action_envelope_test".to_string(),
            version: "0.1.0".to_string(),
            kind: ExtensionKind::CompiledCrate,
            min_sdk_version: SDK_API_VERSION.to_string(),
            table_prefix: "ext_action_envelope_test__".to_string(),
            requires: vec![],
        }
    }

    fn register(&self, reg: &mut ExtensionRegistrar) -> anyhow::Result<()> {
        reg.register_proc(Arc::new(EchoProc));
        reg.register_proc(Arc::new(ForbiddenProc));
        reg.register_proc(Arc::new(SupervisedProc));
        reg.register_fdw(Arc::new(ActionFdw));
        Ok(())
    }
}

fn auth_ctx() -> ClientAuthContext {
    ClientAuthContext {
        transport: TransportKind::Internal,
        cert: None,
        bearer_token: None,
        method: "POST".to_string(),
        path: "/api/v1/action/echo".to_string(),
        is_loopback: true,
        is_read_only: false,
    }
}

#[test]
fn proc_dispatch_writes_canonical_audit_event_with_action_envelope() {
    let mut runtime = KernelRuntime::open_sqlite_in_memory(None).unwrap();
    runtime
        .install_extensions(&[Box::new(ActionExtension)])
        .unwrap();

    let ok = runtime
        .handle_cli(
            &["action".to_string(), "echo".to_string()],
            None,
            &auth_ctx(),
        )
        .unwrap();
    assert_eq!(ok.proc_name, "action_echo");

    let events = runtime
        .table_am()
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(events.len(), 1);
    let action = events[0].action.clone().expect("audit action envelope");
    assert_eq!(action.capability, "action_echo");
    assert_eq!(action.trace_id, ok.trace_id);
    assert_eq!(action.policy, PolicyDecision::Allow);
    assert_eq!(action.caller.caller_id, "loopback-local");
    assert_eq!(events[0].payload["action"]["action_id"], action.action_id);

    let by_action = runtime
        .table_am()
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                action_id: Some(action.action_id.clone()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(by_action.len(), 1);

    let denied = runtime.handle_cli(
        &["action".to_string(), "forbidden".to_string()],
        None,
        &auth_ctx(),
    );
    assert!(denied.is_err());
    let events = runtime
        .table_am()
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(events.len(), 2);
    let denied_action = events[1].action.clone().expect("denied action envelope");
    assert_eq!(denied_action.capability, "action_forbidden");
    assert!(matches!(denied_action.policy, PolicyDecision::Deny { .. }));
    assert_eq!(denied_action.aopcc_mode, Some(agent_body_sdk::AopccMode::Denied));
}

#[test]
fn supervised_proc_requires_durable_audit_intent() {
    SUPERVISED_INVOKED.store(false, Ordering::SeqCst);
    let mut runtime = KernelRuntime::open_sqlite_in_memory(None).unwrap();
    runtime
        .install_extensions(&[Box::new(ActionExtension)])
        .unwrap();
    runtime.register_hook(HookRegistration::EmitAudit(Arc::new(FailingAuditHook)));

    let result = runtime.handle_cli(
        &["action".to_string(), "supervised".to_string()],
        None,
        &auth_ctx(),
    );
    assert!(result.is_err());
    assert!(!SUPERVISED_INVOKED.load(Ordering::SeqCst));

    let events = runtime
        .table_am()
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload["outcome"], "intent");
    assert_eq!(events[0].evidence_sha256.len(), 64);
    let pending = runtime.pending_audit_intents(10).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].capability, "action_supervised");
    let watchdog = runtime
        .run_bgworker_once(
            "kernel.audit_intent_watchdog",
            &agent_body_sdk::CancellationToken::default(),
        )
        .unwrap();
    assert_eq!(watchdog.processed_count, 1);
    assert!(watchdog.note.unwrap().contains("1 pending audit intent"));
}

#[test]
fn audit_watchdog_dead_letters_stale_intents() {
    let file = NamedTempFile::new().unwrap();
    let mut runtime = KernelRuntime::open_sqlite(file.path(), None).unwrap();
    runtime
        .install_extensions(&[Box::new(ActionExtension)])
        .unwrap();
    runtime.register_hook(HookRegistration::EmitAudit(Arc::new(FailingAuditHook)));
    assert!(runtime
        .handle_cli(
            &["action".to_string(), "supervised".to_string()],
            None,
            &auth_ctx(),
        )
        .is_err());

    {
        let conn = Connection::open(file.path()).unwrap();
        conn.execute(
            "UPDATE kernel_event_log SET occurred_at = ?1 WHERE stream = 'audit'",
            ["2020-01-01T00:00:00Z"],
        )
        .unwrap();
    }
    let watchdog = runtime
        .run_bgworker_once(
            "kernel.audit_intent_watchdog",
            &agent_body_sdk::CancellationToken::default(),
        )
        .unwrap();
    assert_eq!(watchdog.emitted_events, 1);
    assert!(runtime.pending_audit_intents(10).unwrap().is_empty());
    let events = runtime
        .table_am()
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert!(events.iter().any(|event| event.event_type == "audit.dead_letter"));
}

#[test]
fn fdw_scan_receives_action_envelope_and_writes_canonical_audit() {
    let mut runtime = KernelRuntime::open_sqlite_in_memory(None).unwrap();
    runtime
        .install_extensions(&[Box::new(ActionExtension)])
        .unwrap();

    let mut ctx = ProbeContext::default();
    let tuples = runtime
        .scan_fdw("fdw:action_fdw", None, &mut ctx, &auth_ctx())
        .unwrap();
    assert!(tuples.is_empty());
    assert!(ctx.action.is_some());

    let events = runtime
        .table_am()
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(events.len(), 1);
    let action = events[0].action.clone().expect("fdw audit action");
    assert_eq!(action.capability, "fdw:action_fdw");
    assert_eq!(action.policy, PolicyDecision::Allow);
}

#[test]
fn sqlite_event_log_migrates_legacy_rows_and_roundtrips_action() {
    let file = NamedTempFile::new().unwrap();
    {
        let conn = Connection::open(file.path()).unwrap();
        conn.execute_batch(
            "CREATE TABLE kernel_event_log (
                epoch_seq INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id TEXT NOT NULL UNIQUE,
                stream TEXT NOT NULL,
                event_type TEXT NOT NULL,
                source_ext TEXT NOT NULL,
                entity_id TEXT,
                occurred_at TEXT NOT NULL,
                payload_json TEXT NOT NULL DEFAULT '{}',
                evidence_sha256 TEXT NOT NULL
            );
            INSERT INTO kernel_event_log
                (event_id, stream, event_type, source_ext, occurred_at, payload_json, evidence_sha256)
            VALUES
                ('legacy-1', 'audit', 'audit.legacy', 'old', '2026-01-01T00:00:00+00:00', '{}', '');
            ",
        )
        .unwrap();
    }

    let am = SqliteCoreTableAm::open(file.path()).unwrap();
    am.init_catalog_and_base_tables().unwrap();
    let action = ActionEnvelope::new("trace-migrate", "proc:migrate")
        .with_policy(PolicyDecision::Allow)
        .with_fence_token(7);
    am.event_append(
        "audit",
        &KernelEventRecord {
            schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
            event_id: "new-1".to_string(),
            stream: "audit".to_string(),
            event_type: "audit.in_agent".to_string(),
            source_ext: "body_kernel".to_string(),
            entity_id: None,
            occurred_at: "2026-12-01T00:00:00+00:00".to_string(),
            payload: serde_json::json!({"ok": true}),
            evidence_sha256: String::new(),
            action: Some(action.clone()),
        },
    )
    .unwrap();

    let events = am
        .event_query(
            &EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].event_id, "legacy-1");
    assert_eq!(events[0].schema_version, agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION);
    assert!(events[0].action.is_none());
    assert_eq!(events[1].schema_version, agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION);
    assert_eq!(events[1].action, Some(action));
}
