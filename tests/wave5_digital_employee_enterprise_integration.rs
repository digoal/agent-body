//! Wave 5 (RFC 30) 企业级数字员工执行内核端到端集成测试：
//! 1. Temporal Policy 单调收窄与窗口评估
//! 2. Change-Freeze Window 决策与遥测
//! 3. HITL Approval Queue (`request` / `pending` / `decide`)
//! 4. Saga Lifecycle (`begin` / `record_savepoint` / LIFO `execute_saga_compensation` / `list`)
//! 5. Task Claim TTL / `renew_with_ttl` / `reap_expired`
//! 6. Cross-Agent Delegation (`issue` / `check` / `revoke` / `list`)
//! 7. In-flight idempotency (`idempotency_guard`)
//! 8. `FEATURE_CATALOG` == 24 与 #19~#24 确定性评估

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use tempfile::TempDir;

use agent_body::body::approval::{
    decide_approval, list_pending_approvals, request_approval, ApprovalQueueInput,
    ApprovalRequestStatus,
};
use agent_body::coordination::delegation::{
    check_delegation_access_at, issue_delegation_at, list_delegations, revoke_delegation_at,
    DelegationCheckDecision, DelegationIssueRequest, DelegationStatus,
};
use agent_body::coordination::task_claim::AtomicTaskClaimRegistry;
use agent_body::ecosystem::saga_lifecycle::{
    begin_saga, execute_saga_compensation, list_sagas, record_savepoint, SagaState,
};
use agent_body::feedback::feature_scorecard::FEATURE_CATALOG;
use agent_body::feedback::product_evolution::ProductEvolutionEngine;
use agent_body::hooks::change_window::{
    evaluate_change_window_and_record, evaluate_change_window_at, parse_freeze_windows,
    ChangeWindowAction,
};
use agent_body::hooks::idempotency_guard::{
    acquire_in_flight_lock_at, record_execution_outcome_with_summary_at, IdempotencyCheckInput,
    IdempotencyDecision,
};
use agent_body::hooks::temporal_policy::{
    attenuate_scope, evaluate_and_record_temporal_policy, CapabilityScope, TemporalPolicyDecision,
    TemporalPolicyState,
};
use agent_body::storage::Storage;

fn open_temp_storage() -> (TempDir, Storage) {
    let td = TempDir::new().expect("tempdir");
    let db_path = td.path().join("wave5.db");
    let storage = Storage::open(&db_path).expect("open sqlite");
    (td, storage)
}

#[test]
fn wave5_temporal_policy_and_change_window() {
    let (_td, storage) = open_temp_storage();
    let now = Utc.with_ymd_and_hms(2026, 12, 29, 10, 0, 0).single().expect("ts");

    let root = CapabilityScope {
        phase: "implement".to_string(),
        allowed_capabilities: Some(BTreeSet::from(["read_file".to_string(), "edit_file".to_string()])),
        denied_capabilities: BTreeSet::new(),
    };
    let narrowed = CapabilityScope {
        phase: "verify".to_string(),
        allowed_capabilities: Some(BTreeSet::from(["read_file".to_string()])),
        denied_capabilities: BTreeSet::from(["edit_file".to_string()]),
    };
    let state = TemporalPolicyState::new("s-w5", root, now);
    let attenuated = attenuate_scope(&state.scope, &narrowed).expect("attenuate");
    let allowed = attenuated.allowed_capabilities.as_ref().expect("allowed set");
    assert_eq!(allowed.len(), 1);
    assert!(allowed.contains("read_file"));

    let mut next_state = state.clone();
    next_state.scope = attenuated;
    let eval = evaluate_and_record_temporal_policy(&storage, &next_state, "edit_file", "test", now);
    assert_eq!(eval.decision, TemporalPolicyDecision::Denied);

    let specs = vec!["Tue 09:00-17:00 UTC:block".to_string()];
    let parsed = parse_freeze_windows(&specs);
    let dec = evaluate_change_window_at(&parsed, now);
    assert_eq!(dec.action, ChangeWindowAction::Block);
    assert!(dec.frozen);

    let dec2 = evaluate_change_window_and_record(&storage, &specs, "git push", "test", now);
    assert_eq!(dec2.action, ChangeWindowAction::Block);
}

#[test]
fn wave5_hitl_approval_queue_and_saga_lifo() {
    let (_td, storage) = open_temp_storage();

    // HITL Approval Queue
    let req = request_approval(
        storage.provider().as_ref(),
        &ApprovalQueueInput {
            action: "deploy_prod".to_string(),
            target: Some("svc-api".to_string()),
            requested_by: "agent-a".to_string(),
            reason: "release v1".to_string(),
            payload_sha256: None,
            ttl_secs: 300,
        },
    )
    .expect("request approval");
    assert_eq!(req.status, ApprovalRequestStatus::Pending);

    let pending = list_pending_approvals(storage.provider().as_ref());
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request_id, req.request_id);

    let decided = decide_approval(
        storage.provider().as_ref(),
        &req.request_id,
        ApprovalRequestStatus::Approved,
        "human-lead",
        Some("lgtm"),
    )
    .expect("decide approval");
    assert_eq!(decided.status, ApprovalRequestStatus::Approved);
    assert!(list_pending_approvals(storage.provider().as_ref()).is_empty());

    // Saga LIFO compensation
    let saga = begin_saga(&storage, "s-saga", "deploy", "test").expect("begin saga");
    record_savepoint(&storage, &saga.saga_id, "s-saga", "step1", "undo1", vec!["rm".to_string()], "test")
        .expect("sp1");
    record_savepoint(&storage, &saga.saga_id, "s-saga", "step2", "undo2", vec!["rm".to_string()], "test")
        .expect("sp2");

    let mut order = Vec::new();
    let comp = execute_saga_compensation(&storage, &saga.saga_id, "test", |step| {
        order.push(step.name.clone());
        Ok(())
    })
    .expect("compensate");
    assert_eq!(order, vec!["step2", "step1"]);
    assert_eq!(comp.final_state, SagaState::Compensated);

    let sagas = list_sagas(&storage, Some("s-saga"));
    assert_eq!(sagas.len(), 1);
    assert_eq!(sagas[0].state, SagaState::Compensated);
}

#[test]
fn wave5_task_ttl_delegation_and_idempotency() {
    let (_td, storage) = open_temp_storage();
    let t0 = 1_700_000_000_i64;

    // Task claim TTL / renew / reap
    let reg = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone())).expect("reg");
    let c1 = reg.claim_with_ttl_at("t-ttl", "agent-a", 1, 60, t0).expect("claim ttl");
    assert_eq!(c1.expires_at, Some(t0 + 60));
    let c2 = reg.renew_with_ttl_at("t-ttl", "agent-a", 1, 120, t0 + 30).expect("renew ttl");
    assert_eq!(c2.expires_at, Some(t0 + 150));
    assert!(reg.reap_expired_at(t0 + 100).is_empty());
    let reaped = reg.reap_expired_at(t0 + 151);
    assert_eq!(reaped.len(), 1);
    assert_eq!(reaped[0].task_id, "t-ttl");

    // Cross-agent delegation
    let parent = issue_delegation_at(
        &storage,
        &DelegationIssueRequest {
            parent_contract_id: None,
            parent_agent: "lead".to_string(),
            child_agent: "worker".to_string(),
            allowed_tools: vec!["read_file".to_string(), "edit_file".to_string()],
            allowed_paths: vec!["/repo/src/".to_string()],
            acceptance_criteria: "unit tests green".to_string(),
            ttl_secs: 300,
        },
        "test",
        t0,
    )
    .expect("issue delegation");
    assert_eq!(
        check_delegation_access_at(
            &storage,
            &parent.contract_id,
            parent.fencing_token,
            "read_file",
            Some("/repo/src/lib.rs"),
            "test",
            t0 + 10,
        ),
        DelegationCheckDecision::Ok
    );
    assert_eq!(
        check_delegation_access_at(
            &storage,
            &parent.contract_id,
            parent.fencing_token,
            "bash",
            Some("/repo/src/lib.rs"),
            "test",
            t0 + 10,
        ),
        DelegationCheckDecision::ScopeDenied
    );
    let revoked = revoke_delegation_at(&storage, &parent.contract_id, "done", "test", t0 + 20)
        .expect("revoke");
    assert_eq!(revoked.status, DelegationStatus::Revoked);
    assert_eq!(list_delegations(&storage).len(), 1);

    // In-flight idempotency guard
    let args = serde_json::json!({ "idempotency_key": "idem-w5", "k": "v" });
    let input = IdempotencyCheckInput {
        server: "agent-body",
        tool: "body_asset_register",
        args: &args,
        caller_scope: "s-w5",
        header_key: None,
        ttl_secs: 60,
        brain_client: "test",
    };
    match acquire_in_flight_lock_at(&storage, &input, t0) {
        IdempotencyDecision::Allow { .. } => {}
        other => panic!("expected Allow, got {other:?}"),
    }
    match acquire_in_flight_lock_at(&storage, &input, t0 + 1) {
        IdempotencyDecision::Block { .. } => {}
        other => panic!("expected Block while in-flight, got {other:?}"),
    }
    record_execution_outcome_with_summary_at(&storage, &input, true, Some("ok"), t0 + 2)
        .expect("complete idem");
}

#[test]
fn wave5_feature_catalog_22_and_evaluators() {
    let (_td, storage) = open_temp_storage();
    assert_eq!(FEATURE_CATALOG.len(), 24);
    let ids: Vec<&str> = FEATURE_CATALOG.iter().map(|c| c.id).collect();
    for expected in [
        "temporal_policy_guard",
        "change_window_guard",
        "saga_lifecycle",
        "delegation_contract",
    ] {
        assert!(ids.contains(&expected), "missing feature id: {expected}");
    }
    let report = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    assert_eq!(report.feature_scorecards.len(), 24);
}
