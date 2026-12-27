use std::sync::Arc;

use agent_body::audit::projections::{self, ProjectionKind, ProjectionSelection};
use agent_body::audit::{AuditEventInput, AuditLogger};
use agent_body::coordination::{CoordinationEngine, LockRequest, LockScope, ResourceType};
use agent_body::session::{SessionLifecycleManager, SessionManager};
use agent_body::storage::canonical::{
    load_canonical_audit_events, CanonicalAuditOrigin, CANONICAL_AUDIT_SOURCE,
};
use agent_body::storage::{
    AuditStore, DuckDbStorageProvider, EventLogStore, PgStorageProvider, SqliteStorageProvider, Storage,
};

mod common;
#[path = "common/pg.rs"]
mod pg;

fn record_audit(storage: &Storage, event_id: &str, domain: &str, outcome: &str) {
    let input = if domain == "IN_AGENT" {
        AuditEventInput::in_agent("mcp", "test", event_id)
            .with_session("session-projection")
            .with_target("test", event_id)
            .with_outcome(outcome)
    } else {
        AuditEventInput::out_of_agent("daemon_scheduler", "test", "test", event_id)
            .with_target("test", event_id)
            .with_outcome(outcome)
    };
    AuditLogger::record(storage, input)
        .expect("record audit")
        .expect("audit not folded");
}

fn exercise_projection_rebuild(storage: &Storage, root: &std::path::Path) {
    let chain_path = root.join("audit_chain.jsonl");
    let duckdb_path = root.join("body.duckdb");
    let selection = ProjectionSelection::parse("all").expect("selection");

    record_audit(storage, "audit-success", "IN_AGENT", "success");
    let action = agent_body_sdk::ActionEnvelope::new("trace-action", "proc:test")
        .with_policy(agent_body_sdk::PolicyDecision::Allow);
    AuditLogger::record(
        storage,
        AuditEventInput::in_agent("cli", "test", "audit-action")
            .with_trace("trace-action")
            .with_session("session-projection")
            .with_action(action.clone()),
    )
    .expect("record action audit")
    .expect("audit not folded");
    record_audit(storage, "audit-out", "OUT_OF_AGENT", "failed");

    let lifecycle = SessionLifecycleManager::new(Arc::new(storage.clone()));
    lifecycle.touch_session("session-projection", Some("test"), None);
    SessionManager::new(Arc::new(storage.clone()))
        .close_session("session-projection", false)
        .expect("close session");

    let coordination = CoordinationEngine::new(storage.provider().clone());
    let granted = coordination
        .try_acquire(&LockRequest {
            resource_type: ResourceType::Port,
            resource_id: "19099".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-projection".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("acquire lock");
    let lock_id = match granted {
        agent_body::coordination::LockResult::Granted { lock_id, .. } => lock_id,
        other => panic!("lock not granted: {:?}", other),
    };
    assert!(coordination
        .release(&lock_id, "agent-projection")
        .expect("release lock"));

    let canonical = load_canonical_audit_events(storage.provider().as_ref()).expect("load canonical");
    assert!(canonical
        .iter()
        .any(|payload| payload.action_envelope.as_ref() == Some(&action)));
    assert!(canonical.iter().all(|payload| payload.origin == CanonicalAuditOrigin::Live));

    let session_events = storage
        .provider()
        .event_query(&agent_body_sdk::EventQueryFilter {
            stream: Some("session".to_string()),
            limit: 0,
            ..Default::default()
        })
        .expect("query session events");
    assert!(session_events.iter().any(|event| event.event_type == "session.started"));
    assert!(session_events.iter().any(|event| event.event_type == "session.closed"));

    let coordination_events = storage
        .provider()
        .event_query(&agent_body_sdk::EventQueryFilter {
            stream: Some("coordination".to_string()),
            limit: 0,
            ..Default::default()
        })
        .expect("query coordination events");
    assert!(coordination_events
        .iter()
        .any(|event| event.event_type == "coordination.lock.acquired"));
    assert!(coordination_events
        .iter()
        .any(|event| event.event_type == "coordination.lock.released"));

    projections::rebuild(
        storage,
        selection,
        true,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("initial rebuild");
    let baseline = projections::check(storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("initial check");
    assert!(baseline.ok, "{:?}", baseline);

    storage
        .provider()
        .replace_audit_projection(&[])
        .expect("clear audit projection");
    storage
        .provider()
        .event_replace_stream("siem_outbox", CANONICAL_AUDIT_SOURCE, &[])
        .expect("clear siem projection");
    std::fs::remove_file(&chain_path).expect("remove chain projection");
    std::fs::remove_file(&duckdb_path).expect("remove duckdb projection");

    let drifted = projections::check(storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("check deleted projections");
    assert!(!drifted.ok);
    assert_eq!(drifted.projections.len(), 4);

    projections::rebuild(
        storage,
        selection,
        true,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("rebuild deleted projections");
    let restored = projections::check(storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("check restored projections");
    assert!(restored.ok, "{:?}", restored);
    assert_eq!(restored.source_sha256, baseline.source_sha256);

    projections::rebuild(
        storage,
        selection,
        true,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("idempotent rebuild");
    let idempotent = projections::check(storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("check idempotent rebuild");
    assert!(idempotent.ok);
    assert_eq!(idempotent.source_sha256, baseline.source_sha256);

    let mut audits = storage.provider().list_all_audit_events().expect("list audits");
    let removed = audits.remove(0);
    storage
        .provider()
        .replace_audit_projection(&audits)
        .expect("tamper audit projection");
    let tampered = projections::check(storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("check tampered projection");
    assert!(!tampered.ok);
    let audit_status = tampered
        .projections
        .iter()
        .find(|item| item.kind == ProjectionKind::Audit)
        .expect("audit status");
    assert!(audit_status
        .first_difference
        .as_deref()
        .unwrap_or_default()
        .contains(&removed.event_id));

    projections::rebuild(
        storage,
        selection,
        true,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("repair tampered projection");
    assert!(projections::check(
        storage,
        selection,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("final check")
    .ok);
}

#[test]
fn canonical_projection_integration_sqlite_rebuild_check_and_tamper() {
    let env = common::IsolatedBodyEnv::new();
    let storage = Storage::open_in_memory().expect("sqlite storage");
    exercise_projection_rebuild(&storage, env.root());
}

#[test]
fn canonical_projection_integration_pg_rebuild_check_and_tamper() {
    let env = common::IsolatedBodyEnv::new();
    let Some(temp_db) = pg::TempPgDatabase::try_create() else {
        return;
    };
    let provider = PgStorageProvider::connect(&temp_db.pg_url).expect("connect pg");
    let storage = Storage::new(Arc::new(provider));
    exercise_projection_rebuild(&storage, env.root());
}

#[test]
fn canonical_audit_survives_projection_failure() {
    let env = common::IsolatedBodyEnv::new();
    let db_path = env.root().join("failure.db");
    let storage = Storage::open(&db_path).expect("open sqlite");
    let provider = SqliteStorageProvider::open(&db_path).expect("open sqlite provider");
    provider
        .conn()
        .lock()
        .expect("lock sqlite")
        .execute_batch(
            "CREATE TRIGGER fail_audit_projection
             BEFORE INSERT ON audit_events
             BEGIN
                 SELECT RAISE(ABORT, 'injected audit projection failure');
             END;",
        )
        .expect("create failure trigger");

    let result = AuditLogger::record(
        &storage,
        AuditEventInput::in_agent("test", "test", "projection-failure"),
    );
    assert!(result.is_err());
    assert_eq!(
        load_canonical_audit_events(storage.provider().as_ref())
            .expect("load canonical")
            .len(),
        1
    );
    assert!(storage
        .provider()
        .list_all_audit_events()
        .expect("list audit projection")
        .is_empty());

    provider
        .conn()
        .lock()
        .expect("lock sqlite")
        .execute_batch("DROP TRIGGER fail_audit_projection;")
        .expect("drop failure trigger");
    let selection = ProjectionSelection::parse("audit").expect("selection");
    projections::rebuild(
        &storage,
        selection,
        true,
        Some(&env.root().join("unused.duckdb")),
        Some(&env.root().join("audit_chain.jsonl")),
    )
    .expect("rebuild audit projection");
    assert!(projections::check(
        &storage,
        selection,
        Some(&env.root().join("unused.duckdb")),
        Some(&env.root().join("audit_chain.jsonl")),
    )
    .expect("check audit projection")
    .ok);
}

#[test]
fn legacy_audit_events_are_backfilled_once() {
    let env = common::IsolatedBodyEnv::new();
    let db_path = env.root().join("legacy.db");
    let provider = SqliteStorageProvider::open(&db_path).expect("open legacy provider");
    let rec = AuditLogger::build_sanitized_record(AuditEventInput::in_agent(
        "test",
        "test",
        "legacy-event",
    ));
    provider.insert_audit_event(&rec).expect("insert legacy audit");
    provider
        .conn()
        .lock()
        .expect("lock sqlite")
        .execute("DELETE FROM kernel_event_log", [])
        .expect("clear canonical events");
    drop(provider);

    let storage = Storage::open(&db_path).expect("reopen legacy storage");
    let canonical = load_canonical_audit_events(storage.provider().as_ref()).expect("load canonical");
    assert_eq!(canonical.len(), 1);
    assert_eq!(canonical[0].origin, CanonicalAuditOrigin::LegacyBackfill);
    assert_eq!(canonical[0].audit_record.event_id, rec.event_id);
    drop(storage);

    let storage = Storage::open(&db_path).expect("reopen legacy storage again");
    let canonical = load_canonical_audit_events(storage.provider().as_ref()).expect("load canonical again");
    assert_eq!(canonical.len(), 1);

    let duckdb = DuckDbStorageProvider::open_in_memory().expect("duckdb event store");
    assert!(duckdb
        .event_query(&agent_body_sdk::EventQueryFilter {
            stream: Some("audit".to_string()),
            source_ext: Some("agent_body".to_string()),
            ..Default::default()
        })
        .expect("query empty duckdb audit events")
        .is_empty());
}

#[test]
fn test_aud016_outbox_flush_locks_and_quarantines_corrupt_lines() {
    use agent_body::storage::canonical::flush_audit_outbox_store;
    use agent_body::storage::sqlite_provider::SqliteStorageProvider;

    let tmp = tempfile::tempdir().expect("tempdir");
    let outbox = tmp.path().join("audit_outbox.jsonl");
    std::fs::write(&outbox, "{not-json\n\n").expect("write corrupt outbox");

    let sqlite = SqliteStorageProvider::open_in_memory().expect("sqlite");
    let replayed = flush_audit_outbox_store(&sqlite, &outbox).expect("flush");
    assert_eq!(replayed, 0);
    assert!(!outbox.exists(), "processed outbox should be removed");
    let quarantine = outbox.with_extension("quarantine.jsonl");
    assert!(quarantine.exists(), "corrupt line must be persisted to quarantine");
    let q_content = std::fs::read_to_string(&quarantine).expect("read quarantine");
    assert!(q_content.contains("{not-json"));
}

#[test]
fn canonical_projection_chain_filters_noisy_events_in_dry_run_rebuild_and_check() {
    let env = common::IsolatedBodyEnv::new();
    let storage = Storage::open_in_memory().expect("sqlite storage");
    let chain_path = env.root().join("audit_chain.jsonl");
    let duckdb_path = env.root().join("body.duckdb");
    let selection = ProjectionSelection::parse("chain").expect("selection");

    // 3 filtered noisy IN_AGENT success events
    for (category, action) in [
        ("hook_pre_guard", "read_file"),
        ("perf", "perf_snapshot"),
        ("memory_op", "pg_tx_append"),
    ] {
        AuditLogger::record(
            &storage,
            AuditEventInput::in_agent("hook", category, action)
                .with_session("session-noise")
                .with_outcome("success"),
        )
        .expect("record noisy event");
    }

    // 1 non-filtered IN_AGENT blocked event + 1 normal IN_AGENT success + 1 OUT_OF_AGENT
    let blocked_read = AuditLogger::record(
        &storage,
        AuditEventInput::in_agent("hook", "hook_pre_guard", "read_file")
            .with_session("session-noise")
            .with_outcome("blocked"),
    )
    .expect("record blocked read")
    .expect("not folded");
    let normal_edit = AuditLogger::record(
        &storage,
        AuditEventInput::in_agent("cli", "tool", "edit_file")
            .with_session("session-noise")
            .with_outcome("success"),
    )
    .expect("record normal edit")
    .expect("not folded");
    AuditLogger::record(
        &storage,
        AuditEventInput::out_of_agent("daemon_scheduler", "test", "test", "out_event")
            .with_outcome("failed"),
    )
    .expect("record out_of_agent event");

    // Simulate live runtime chain writes directly (same filter as AuditLogger::record)
    agent_body::audit::chain::append_record(&chain_path, &blocked_read).expect("append blocked");
    agent_body::audit::chain::append_record(&chain_path, &normal_edit).expect("append edit");

    // Live chain matches canonical projection check BEFORE any rebuild
    let live_check = projections::check(&storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("live check");
    assert!(live_check.ok, "{:?}", live_check);

    // Dry-run planned_count must equal should_record_in_chain count (2), not total IN_AGENT (5)
    let dry_run = projections::rebuild(
        &storage,
        selection,
        false,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("dry-run rebuild");
    assert_eq!(dry_run.projections[0].count, 2);

    let applied = projections::rebuild(
        &storage,
        selection,
        true,
        Some(&duckdb_path),
        Some(&chain_path),
    )
    .expect("apply rebuild");
    assert_eq!(applied.projections[0].count, 2);

    let after = projections::check(&storage, selection, Some(&duckdb_path), Some(&chain_path))
        .expect("post-rebuild check");
    assert!(after.ok, "{:?}", after);
}
