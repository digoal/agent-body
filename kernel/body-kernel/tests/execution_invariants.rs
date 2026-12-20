use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agent_body_kernel::{
    execution_invariants::{
        sha256_canonical_json, validate_namespace, ActionOutcomeClass, CompactReplayLog,
        DurabilityReceipt, IdempotencyLedger, IdempotencyReserve, NamespaceError,
        SideChannelInbox, SideChannelMessage, TurnExecutionGuard, TurnInvariantError,
        WriteBarrierConfig, WriteBarrierError, WriteBarrierGuard,
    },
    HookChain, KernelDispatcher, KernelWaitRegistry, LoopbackOrTokenAuthHook, MemoryTableAm,
    PipelineInvariantContext,
};
use agent_body_sdk::{
    ActionEnvelope, AopccMode, AutonomyLevel, ClientAuthContext, FunctionCallInfo,
    HookRegistration, KernelServices, ProcRoutine, ProcSpec, ProcVolatility, TableAmRoutine,
    TransportKind,
};

fn loopback_auth() -> ClientAuthContext {
    ClientAuthContext {
        transport: TransportKind::Internal,
        cert: None,
        bearer_token: None,
        method: "POST".to_string(),
        path: "/api/v1/test".to_string(),
        is_loopback: true,
        is_read_only: false,
    }
}

fn default_hooks() -> HookChain {
    let mut hooks = HookChain::new();
    hooks.register(HookRegistration::ClientAuth(Arc::new(
        LoopbackOrTokenAuthHook::new(false, None),
    )));
    hooks
}

struct CountingWriteProc {
    invocations: Arc<AtomicUsize>,
}

impl ProcRoutine for CountingWriteProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "inv_write",
            cli_path: &["inv", "write"],
            rest_route: ("POST", "/api/v1/inv/write"),
            profiles: &["full"],
            volatility: ProcVolatility::Volatile,
            autonomy_level: AutonomyLevel::L1Autonomic,
            input_schema: serde_json::json!({"type": "object"}),
            provenance_rule: None,
        }
    }

    fn invoke(
        &self,
        fcinfo: FunctionCallInfo,
        _ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        let count = self.invocations.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(serde_json::json!({
            "count": count,
            "echo": fcinfo.args.get("value").cloned().unwrap_or(serde_json::Value::Null),
        }))
    }
}

struct ReadOnlyObserveProc;

impl ProcRoutine for ReadOnlyObserveProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "inv_read",
            cli_path: &["inv", "read"],
            rest_route: ("GET", "/api/v1/inv/read"),
            profiles: &["full"],
            volatility: ProcVolatility::Immutable,
            autonomy_level: AutonomyLevel::L0Observe,
            input_schema: serde_json::json!({"type": "object"}),
            provenance_rule: None,
        }
    }

    fn invoke(
        &self,
        _fcinfo: FunctionCallInfo,
        _ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        Ok(serde_json::json!({ "ok": true }))
    }
}

#[test]
fn write_barrier_enforces_durability_receipt_for_side_effects() {
    let default_cfg = WriteBarrierConfig::default();
    assert!(!default_cfg.allow_unconfirmed);

    let side_effect = ActionEnvelope::new("trace-1", "proc:mutate")
        .with_autonomy(AutonomyLevel::L1Autonomic, AopccMode::Optimistic);
    let read_only = ActionEnvelope::new("trace-2", "proc:observe")
        .with_autonomy(AutonomyLevel::L0Observe, AopccMode::Optimistic);

    let missing = WriteBarrierGuard::assert_confirmed(&side_effect, None, &default_cfg);
    assert!(matches!(missing, Err(WriteBarrierError::MissingReceipt { .. })));

    let unconfirmed_receipt = DurabilityReceipt {
        event_id: "evt-1".to_string(),
        wal_lsn_or_seq: 42,
        confirmed: false,
    };
    let unconfirmed = WriteBarrierGuard::assert_confirmed(
        &side_effect,
        Some(&unconfirmed_receipt),
        &default_cfg,
    );
    assert!(matches!(
        unconfirmed,
        Err(WriteBarrierError::UnconfirmedReceipt { .. })
    ));

    let confirmed_receipt = DurabilityReceipt {
        event_id: "evt-1".to_string(),
        wal_lsn_or_seq: 42,
        confirmed: true,
    };
    assert!(WriteBarrierGuard::assert_confirmed(
        &side_effect,
        Some(&confirmed_receipt),
        &default_cfg
    )
    .is_ok());

    assert!(WriteBarrierGuard::assert_confirmed(&read_only, None, &default_cfg).is_ok());

    let override_cfg = WriteBarrierConfig {
        allow_unconfirmed: true,
    };
    assert!(WriteBarrierGuard::assert_confirmed(&side_effect, None, &override_cfg).is_ok());
}

#[test]
fn action_outcome_stratification_handles_retry_budget_correctly() {
    let retryable = ActionOutcomeClass::Retryable {
        retry_after_ms: 250,
        reason: "transient busy".to_string(),
    };
    assert!(retryable.consumes_retry_budget());
    assert!(retryable.should_retry());
    assert!(!retryable.is_terminal());

    let paused = ActionOutcomeClass::PauseForHuman {
        reason: "approval required".to_string(),
        resume_token: "tok-human-1".to_string(),
    };
    assert!(!paused.consumes_retry_budget());
    assert!(!paused.should_retry());
    assert!(paused.is_paused_for_human());
    assert!(!paused.is_terminal());

    let terminal = ActionOutcomeClass::TerminalFail {
        code: "INVALID_STATE".to_string(),
        message: "precondition violated".to_string(),
    };
    assert!(!terminal.consumes_retry_budget());
    assert!(!terminal.should_retry());
    assert!(terminal.is_terminal());

    // Simulate a retry loop with budget=2 where PauseForHuman must not burn budget
    let mut remaining_budget = 2u32;
    let outcomes = [
        retryable.clone(),
        paused.clone(),
        paused.clone(),
        terminal.clone(),
    ];
    let mut stopped_terminal = false;
    for outcome in outcomes {
        if outcome.consumes_retry_budget() {
            remaining_budget = remaining_budget.saturating_sub(1);
        }
        if outcome.is_terminal() {
            stopped_terminal = true;
            break;
        }
    }
    assert_eq!(remaining_budget, 1);
    assert!(stopped_terminal);
}

#[test]
fn compact_replay_log_records_deterministic_ack_and_skips_replay() {
    let log = CompactReplayLog::new();
    let payload_a = serde_json::json!({ "b": 2, "a": 1 });
    let payload_b = serde_json::json!({ "a": 1, "b": 2 });

    let digest_a = sha256_canonical_json(&payload_a);
    let digest_b = sha256_canonical_json(&payload_b);
    assert_eq!(digest_a, digest_b);
    assert_eq!(digest_a.len(), 64);

    let frame = log.record_ack("action-100", "idem-100", &payload_a);
    assert_eq!(frame.seq, 1);
    assert_eq!(frame.outcome_sha256, digest_a);
    assert_eq!(log.len(), 1);
    assert!(log.compact_byte_size() > 0);

    // Duplicate ack preserves original sequence and digest
    let dup = log.record_ack("action-101", "idem-100", &serde_json::json!({ "other": 9 }));
    assert_eq!(dup.seq, 1);
    assert_eq!(dup.action_id, "action-100");
    assert_eq!(dup.outcome_sha256, digest_a);
    assert_eq!(log.len(), 1);

    let hit_by_key = log.lookup_by_idempotency_key("idem-100").unwrap();
    assert_eq!(hit_by_key.action_id, "action-100");

    assert!(log.should_skip_on_replay(None, Some("idem-100")).is_some());
    assert!(log.should_skip_on_replay(Some("action-100"), None).is_some());
    assert!(log.should_skip_on_replay(Some("missing"), Some("missing")).is_none());
}

#[test]
fn turn_guard_blocks_nested_turns_and_allows_cross_session_concurrency() {
    let guard = TurnExecutionGuard::new();
    let permit_a1 = guard.enter_turn("session-a", "turn-1").unwrap();
    assert!(guard.is_turn_active("session-a"));
    assert_eq!(guard.active_turn("session-a").as_deref(), Some("turn-1"));

    let nested = guard.enter_turn("session-a", "turn-2");
    assert_eq!(
        nested.unwrap_err(),
        TurnInvariantError::NestedTurnBlocked {
            session_id: "session-a".to_string(),
            active_turn_id: "turn-1".to_string(),
            attempted_turn_id: "turn-2".to_string(),
        }
    );

    // Different session can execute concurrently
    let permit_b1 = guard.enter_turn("session-b", "turn-1").unwrap();
    assert!(guard.is_turn_active("session-b"));

    drop(permit_a1);
    assert!(!guard.is_turn_active("session-a"));
    assert!(guard.is_turn_active("session-b"));

    // After drop, session-a accepts the next turn cleanly
    let permit_a2 = guard.enter_turn("session-a", "turn-2").unwrap();
    assert_eq!(permit_a2.turn_id(), "turn-2");
    drop(permit_a2);
    drop(permit_b1);
    assert!(!guard.is_turn_active("session-b"));
}

#[test]
fn side_channel_inbox_enqueues_non_blockingly_during_active_turn() {
    let guard = TurnExecutionGuard::new();
    let inbox = SideChannelInbox::new();
    let _active = guard.enter_turn("session-x", "turn-1").unwrap();

    inbox.add_message("session-x", SideChannelMessage::new("user", "first"));
    inbox.add_message("session-x", SideChannelMessage::new("system", "second"));
    assert_eq!(inbox.pending_count("session-x"), 2);

    let drained = inbox.drain_messages("session-x");
    assert_eq!(drained.len(), 2);
    assert_eq!(drained[0].from, "user");
    assert_eq!(drained[0].content, "first");
    assert_eq!(drained[1].from, "system");
    assert_eq!(drained[1].content, "second");
    assert_eq!(inbox.pending_count("session-x"), 0);
}

#[test]
fn idempotency_ledger_returns_cached_result_without_re_execution() {
    let ledger = IdempotencyLedger::new();
    assert_eq!(ledger.check_or_insert_pending("k-1"), IdempotencyReserve::Acquired);
    assert_eq!(ledger.check_or_insert_pending("k-1"), IdempotencyReserve::Pending);

    let first = ledger.record_result("k-1", serde_json::json!({ "tx": 99, "ok": true }));
    assert!(first.accepted);

    let second = ledger.check_or_insert_pending("k-1");
    match second {
        IdempotencyReserve::Duplicate(cached) => {
            assert!(!cached.accepted);
            assert_eq!(cached.result_json, first.result_json);
            assert_eq!(cached.outcome_sha256, first.outcome_sha256);
        }
        other => panic!("expected Duplicate, got {other:?}"),
    }

    let resolved = ledger.resolve("k-1").unwrap();
    assert!(!resolved.accepted);
    assert_eq!(resolved.outcome_sha256, first.outcome_sha256);
}

#[test]
fn namespace_validation_normalizes_default_and_rejects_unsafe_patterns() {
    assert_eq!(validate_namespace(None).unwrap(), "default");
    assert_eq!(validate_namespace(Some("default")).unwrap(), "default");
    assert_eq!(
        validate_namespace(Some("team-alpha_01")).unwrap(),
        "team-alpha_01"
    );

    assert_eq!(validate_namespace(Some("")), Err(NamespaceError::Empty));
    assert_eq!(validate_namespace(Some("   ")), Err(NamespaceError::Empty));

    for bad in ["*", "tenant-*", "../other", "a/b", "a\\b", "foo?", "bad ns", "a\0b"] {
        assert!(
            matches!(
                validate_namespace(Some(bad)),
                Err(NamespaceError::InvalidPattern { .. })
            ),
            "expected '{bad}' to be rejected"
        );
    }
}

#[test]
fn dispatcher_pipeline_enforces_invariants_end_to_end() {
    let invocations = Arc::new(AtomicUsize::new(0));
    let mut dispatcher = KernelDispatcher::new();
    dispatcher
        .register_proc(Arc::new(CountingWriteProc {
            invocations: Arc::clone(&invocations),
        }))
        .unwrap();
    dispatcher
        .register_proc(Arc::new(ReadOnlyObserveProc))
        .unwrap();

    let hooks = default_hooks();
    let table_am: Arc<dyn TableAmRoutine> = Arc::new(MemoryTableAm::new());
    let waits = KernelWaitRegistry::new();
    let auth = loopback_auth();
    let turn_guard = TurnExecutionGuard::new();
    let ledger = IdempotencyLedger::new();
    let replay_log = CompactReplayLog::new();

    // 1. Invalid namespace is rejected before invoking proc
    let bad_ns = dispatcher.dispatch_proc_with_invariants(
        "inv_write",
        serde_json::json!({ "namespace": "tenant-*" }),
        &auth,
        &hooks,
        &table_am,
        &waits,
        None,
        &PipelineInvariantContext::strict(),
    );
    assert!(bad_ns.is_err());
    assert_eq!(invocations.load(Ordering::SeqCst), 0);

    // 2. Write barrier blocks unconfirmed side-effect proc when strict
    let blocked_wb = dispatcher.dispatch_proc_with_invariants(
        "inv_write",
        serde_json::json!({ "value": "x" }),
        &auth,
        &hooks,
        &table_am,
        &waits,
        None,
        &PipelineInvariantContext::strict(),
    );
    assert!(blocked_wb.is_err());
    assert_eq!(invocations.load(Ordering::SeqCst), 0);

    // 3. Read-only L0Observe proc passes strict write barrier without receipt
    let ro_ok = dispatcher.dispatch_proc_with_invariants(
        "inv_read",
        serde_json::json!({}),
        &auth,
        &hooks,
        &table_am,
        &waits,
        None,
        &PipelineInvariantContext::strict(),
    );
    assert!(ro_ok.is_ok());

    // 4. Nested turn is blocked while session holds active permit
    let _active = turn_guard.enter_turn("sess-1", "turn-a").unwrap();
    let nested = dispatcher.dispatch_proc_with_invariants(
        "inv_read",
        serde_json::json!({}),
        &auth,
        &hooks,
        &table_am,
        &waits,
        None,
        &PipelineInvariantContext {
            session_id: Some("sess-1"),
            turn_id: Some("turn-b"),
            turn_guard: Some(&turn_guard),
            ..PipelineInvariantContext::strict()
        },
    );
    assert!(nested.is_err());
    drop(_active);

    // 5. Confirmed receipt + idempotency key executes once, duplicate replays cached result
    let receipt = DurabilityReceipt {
        event_id: "wal-evt-1".to_string(),
        wal_lsn_or_seq: 1,
        confirmed: true,
    };
    let ctx = PipelineInvariantContext {
        namespace: Some("team-alpha_01"),
        session_id: Some("sess-1"),
        turn_id: Some("turn-b"),
        idempotency_key: Some("idem-pipe-1"),
        durability_receipt: Some(&receipt),
        enforce_write_barrier: true,
        write_barrier: WriteBarrierConfig::default(),
        turn_guard: Some(&turn_guard),
        idempotency_ledger: Some(&ledger),
        replay_log: Some(&replay_log),
    };
    let first = dispatcher
        .dispatch_proc_with_invariants(
            "inv_write",
            serde_json::json!({ "value": "hello" }),
            &auth,
            &hooks,
            &table_am,
            &waits,
            None,
            &ctx,
        )
        .unwrap();
    assert_eq!(first.data["count"], 1);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);

    let second = dispatcher
        .dispatch_proc_with_invariants(
            "inv_write",
            serde_json::json!({ "value": "hello" }),
            &auth,
            &hooks,
            &table_am,
            &waits,
            None,
            &ctx,
        )
        .unwrap();
    assert_eq!(second.data, first.data);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
    assert!(replay_log
        .should_skip_on_replay(None, Some("idem-pipe-1"))
        .is_some());

    // 6. Replay log alone skips re-execution even without idempotency ledger
    let replay_only = dispatcher
        .dispatch_proc_with_invariants(
            "inv_write",
            serde_json::json!({ "value": "hello" }),
            &auth,
            &hooks,
            &table_am,
            &waits,
            None,
            &PipelineInvariantContext {
                idempotency_key: Some("idem-pipe-1"),
                durability_receipt: Some(&receipt),
                enforce_write_barrier: true,
                replay_log: Some(&replay_log),
                ..PipelineInvariantContext::default()
            },
        )
        .unwrap();
    assert_eq!(replay_only.data["skipped"], true);
    assert_eq!(invocations.load(Ordering::SeqCst), 1);
}
