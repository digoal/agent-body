//! Deterministic fault injection regression tests for `agent-body-kernel`.

#[cfg(feature = "fault-injection")]
mod enabled {
    use std::sync::{Mutex, OnceLock};

    use agent_body_kernel::fault_injection::{
        arm_fault, arm_fault_times, clear_faults, FAULT_AUDIT_JOURNAL_BEFORE_FSYNC,
        FAULT_LOCK_ACQUIRE_AFTER_CHECK, FAULT_PROJECTION_UPDATE_MIDWAY,
        FAULT_TX_WRITE_BEFORE_COMMIT,
    };
    use agent_body_kernel::{KernelRuntime, SqliteCoreTableAm};
    use agent_body_sdk::{
        ActionEnvelope, AopccMode, AuditEnvelope, AutonomyLevel, CallerIdentity,
        CancellationToken, EventQueryFilter, KernelEventRecord, LeaseAcquireReq, LeaseMode,
        LeaseOutcome, PolicyDecision, TableAmRoutine,
    };

    fn test_serial_lock() -> std::sync::MutexGuard<'static, ()> {
        static GUARD: OnceLock<Mutex<()>> = OnceLock::new();
        GUARD
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct FaultResetGuard;

    impl Drop for FaultResetGuard {
        fn drop(&mut self) {
            clear_faults();
        }
    }

    fn sample_event(id: &str) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
            event_id: id.to_string(),
            stream: "audit".to_string(),
            event_type: "audit.in_agent".to_string(),
            source_ext: "fi_test".to_string(),
            entity_id: None,
            occurred_at: chrono::Utc::now().to_rfc3339(),
            payload: serde_json::json!({"ok": true}),
            evidence_sha256: "a".repeat(64),
            action: None,
        }
    }

    fn supervised_audit_envelope(trace_id: &str) -> AuditEnvelope {
        let action = ActionEnvelope::new(trace_id, "proc:fi-supervised")
            .with_caller(CallerIdentity {
                caller_id: "fi-agent".to_string(),
                ..Default::default()
            })
            .with_policy(PolicyDecision::Allow)
            .with_autonomy(AutonomyLevel::L2Supervised, AopccMode::PessimisticLock);
        AuditEnvelope {
            trace_id: action.trace_id.clone(),
            caller: action.caller.clone(),
            domain: "IN_AGENT".to_string(),
            operation: "fi_op".to_string(),
            target: "proc:fi-supervised".to_string(),
            outcome: "ok".to_string(),
            before_after_delta: None,
            evidence_sha256: String::new(),
            recorded_at: chrono::Utc::now().to_rfc3339(),
            action: Some(action),
        }
    }

    #[test]
    fn tx_write_before_commit_rolls_back_and_retry_is_consistent() {
        let _serial = test_serial_lock();
        let _reset = FaultResetGuard;

        let am = SqliteCoreTableAm::open_in_memory().expect("open in-memory am");
        am.init_catalog_and_base_tables().expect("init tables");

        let ev = sample_event("fi-ev-1");
        arm_fault(FAULT_TX_WRITE_BEFORE_COMMIT);
        let err = am
            .event_append("audit", &ev)
            .expect_err("fault must abort before commit");
        assert!(err.to_string().contains(FAULT_TX_WRITE_BEFORE_COMMIT));
        assert!(am.event_get("fi-ev-1").expect("query after rollback").is_none());

        am.event_append("audit", &ev).expect("retry must succeed");
        let persisted = am.event_get("fi-ev-1").expect("query after retry");
        assert_eq!(persisted, Some(ev));
    }

    #[test]
    fn lock_acquire_after_check_aborts_without_leaking_fence_or_lease() {
        let _serial = test_serial_lock();
        let _reset = FaultResetGuard;

        let am = SqliteCoreTableAm::open_in_memory().expect("open in-memory am");
        am.init_catalog_and_base_tables().expect("init tables");

        let req = LeaseAcquireReq {
            resource_type: "file".to_string(),
            resource_id: "fi-resource".to_string(),
            holder_id: "agent-a".to_string(),
            mode: LeaseMode::Exclusive,
            ttl_sec: 30,
        };
        arm_fault(FAULT_LOCK_ACQUIRE_AFTER_CHECK);
        let err = am
            .lease_try_acquire(&req)
            .expect_err("fault must abort after conflict check");
        assert!(err.to_string().contains(FAULT_LOCK_ACQUIRE_AFTER_CHECK));
        assert!(am.lease_list(Some("file")).expect("list leases").is_empty());

        let outcome = am.lease_try_acquire(&req).expect("retry lease acquire");
        match outcome {
            LeaseOutcome::Acquired(lease) => assert_eq!(lease.fence_token, 1),
            other => panic!("expected Acquired(fence=1), got {other:?}"),
        }
    }

    #[test]
    fn audit_journal_before_fsync_defers_to_outbox_and_recovers_idempotently() {
        let _serial = test_serial_lock();
        let _reset = FaultResetGuard;

        let runtime = KernelRuntime::open_sqlite_in_memory(None).expect("init kernel runtime");
        let table_am = runtime.table_am();
        let env = supervised_audit_envelope("trace-fi-fsync");

        arm_fault_times(FAULT_AUDIT_JOURNAL_BEFORE_FSYNC, 3);
        let _ = runtime.hooks().run_emit_audit(&env);

        let pending_before = table_am
            .kv_scan("audit_outbox", 10)
            .expect("scan outbox after crash");
        assert_eq!(pending_before.len(), 1);
        let events_before = table_am
            .event_query(
                &EventQueryFilter {
                    stream: Some("audit".to_string()),
                    limit: 0,
                    ..Default::default()
                },
                None,
            )
            .expect("query events before recovery");
        assert!(events_before.is_empty());

        let _outcomes = runtime
            .run_bgworkers_once(&CancellationToken::new())
            .expect("retry pending via bgworker");
        assert!(table_am
            .kv_scan("audit_outbox", 10)
            .expect("scan outbox after recovery")
            .is_empty());
        let events_after = table_am
            .event_query(
                &EventQueryFilter {
                    stream: Some("audit".to_string()),
                    limit: 0,
                    ..Default::default()
                },
                None,
            )
            .expect("query events after recovery");
        let matching_after: Vec<_> = events_after
            .iter()
            .filter(|ev| {
                ev.payload.get("operation").and_then(|v| v.as_str()) == Some("fi_op")
                    && ev.payload.get("trace_id").and_then(|v| v.as_str())
                        == Some("trace-fi-fsync")
            })
            .collect();
        assert_eq!(matching_after.len(), 1);
    }

    #[test]
    fn projection_update_midway_recovers_without_duplicate_audit_events() {
        let _serial = test_serial_lock();
        let _reset = FaultResetGuard;

        let runtime = KernelRuntime::open_sqlite_in_memory(None).expect("init kernel runtime");
        let table_am = runtime.table_am();
        let env = supervised_audit_envelope("trace-fi-midway");

        arm_fault(FAULT_PROJECTION_UPDATE_MIDWAY);
        let _ = runtime.hooks().run_emit_audit(&env);

        assert_eq!(
            table_am
                .kv_scan("audit_outbox", 10)
                .expect("outbox left pending")
                .len(),
            1
        );
        assert_eq!(
            table_am
                .event_query(
                    &EventQueryFilter {
                        stream: Some("audit".to_string()),
                        limit: 0,
                        ..Default::default()
                    },
                    None,
                )
                .expect("canonical event already written")
                .len(),
            1
        );

        let _outcomes = runtime
            .run_bgworkers_once(&CancellationToken::new())
            .expect("idempotent replay via bgworker");
        assert!(table_am
            .kv_scan("audit_outbox", 10)
            .expect("outbox cleared")
            .is_empty());
        let events_after = table_am
            .event_query(
                &EventQueryFilter {
                    stream: Some("audit".to_string()),
                    limit: 0,
                    ..Default::default()
                },
                None,
            )
            .expect("query events after idempotent replay");
        let matching_after: Vec<_> = events_after
            .iter()
            .filter(|ev| {
                ev.payload.get("operation").and_then(|v| v.as_str()) == Some("fi_op")
                    && ev.payload.get("trace_id").and_then(|v| v.as_str())
                        == Some("trace-fi-midway")
            })
            .collect();
        assert_eq!(matching_after.len(), 1);
    }

    #[test]
    fn scoped_migration_midway_fault_retries_cleanly() {
        let _serial = test_serial_lock();
        let _reset = FaultResetGuard;

        let am = SqliteCoreTableAm::open_in_memory().expect("open am");
        am.init_catalog_and_base_tables().expect("init tables");

        arm_fault(FAULT_PROJECTION_UPDATE_MIDWAY);
        let err = am
            .exec_scoped_migration(
                "fi_ext",
                "ext_fi_ext__",
                "1.0.0",
                "CREATE TABLE IF NOT EXISTS ext_fi_ext__items (id TEXT PRIMARY KEY);",
            )
            .expect_err("midway fault must fail migration marker write");
        assert!(err.to_string().contains(FAULT_PROJECTION_UPDATE_MIDWAY));
        assert!(am
            .kv_get("ext_migrations", "fi_ext:1.0.0")
            .expect("read migration marker")
            .is_none());

        am.exec_scoped_migration(
            "fi_ext",
            "ext_fi_ext__",
            "1.0.0",
            "CREATE TABLE IF NOT EXISTS ext_fi_ext__items (id TEXT PRIMARY KEY);",
        )
        .expect("idempotent migration retry");
        assert!(am
            .kv_get("ext_migrations", "fi_ext:1.0.0")
            .expect("read migration marker after retry")
            .is_some());
    }
}

#[cfg(not(feature = "fault-injection"))]
#[test]
fn fault_injection_is_noop_when_feature_disabled() {
    use agent_body_kernel::fault_injection::{
        arm_fault, armed_fault_count, clear_faults, maybe_inject_fault,
        FAULT_TX_WRITE_BEFORE_COMMIT,
    };

    arm_fault(FAULT_TX_WRITE_BEFORE_COMMIT);
    assert_eq!(armed_fault_count(FAULT_TX_WRITE_BEFORE_COMMIT), 0);
    assert!(maybe_inject_fault(FAULT_TX_WRITE_BEFORE_COMMIT).is_ok());
    clear_faults();
}
