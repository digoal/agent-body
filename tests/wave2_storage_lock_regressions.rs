//! Wave 2 回归测试套件 (`F-013` ~ `F-019`)
//!
//! 覆盖分布式锁、三后端存储、审计账本不可变性、审计哈希链轮转连续性以及 PG→SQLite 防复活与 ID 无碰撞。

use std::fs;
use std::sync::Arc;
use std::thread;

use agent_body::audit::chain::{
    append_record, append_record_signed, verify, verify_with_archives, VerifyOpts,
};
use agent_body::audit::{AuditEventInput, AuditLogger};
use agent_body::coordination::{CoordinationEngine, LockRequest, LockResult, LockScope, ResourceType};
use agent_body::memory::adapters::pg_tx::{pgtx_mirror_memory_id, PgTxAdapterConfig, PgTxMemoryAdapter};
use agent_body::memory::spi::{TxEvidenceTier, TxMemoryProvider, TxMemoryWriteInput};
use agent_body::storage::models::{AuditEventRecord, AuditQueryFilter, CoordinationLock, MemoryRecord};
use agent_body::storage::spi::StorageProvider;
use agent_body::storage::{
    AuditStore, DuckDbStorageProvider, MemoryGovernanceStore, PgStorageProvider,
    SqliteStorageProvider, Storage,
};
use chrono::{Duration, Utc};

#[path = "common/pg.rs"]
mod pg;
use pg::TempPgDatabase;

fn make_lock(
    lock_id: &str,
    rt: &str,
    rid: &str,
    scope: &str,
    holder: &str,
    session_id: Option<&str>,
    ttl_secs: i64,
) -> CoordinationLock {
    let now = Utc::now();
    let metadata = session_id.map(|s| serde_json::json!({ "session_id": s }));
    CoordinationLock {
        lock_id: lock_id.to_string(),
        resource_type: rt.to_string(),
        resource_id: rid.to_string(),
        scope: scope.to_string(),
        holder_agent: holder.to_string(),
        holder_pid: Some(42),
        acquired_at: now.to_rfc3339(),
        expires_at: (now + Duration::seconds(ttl_secs)).to_rfc3339(),
        metadata,
    }
}

fn make_audit_rec(event_id: &str, action: &str, outcome: &str) -> AuditEventRecord {
    AuditEventRecord {
        event_id: event_id.to_string(),
        trace_id: "trace-w2".to_string(),
        session_id: "sess-w2".to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "agent".to_string(),
        actor_id: "agt-w2".to_string(),
        source_channel: "test".to_string(),
        category: "cat".to_string(),
        action: action.to_string(),
        target_type: "file".to_string(),
        target_id: "/tmp/w2.rs".to_string(),
        concurrency_mode: None,
        outcome: outcome.to_string(),
        before_after_delta: serde_json::json!({ "k": action }),
        elapsed_us: 10,
        evidence_sha256: "deadbeef".to_string(),
        created_at: Utc::now().to_rfc3339(),
    }
}

fn make_chain_record(event_id: &str, action: &str) -> AuditEventRecord {
    let mut r = AuditLogger::build_sanitized_record(
        AuditEventInput::in_agent("hook", "cat", action).with_actor("agt-chain"),
    );
    r.event_id = event_id.to_string();
    r
}

fn make_mem(id: &str) -> MemoryRecord {
    MemoryRecord {
        id: id.to_string(),
        memory_type: "fact".to_string(),
        content: "wave2 memory content".to_string(),
        summary: Some("wave2 summary".to_string()),
        source_agent: Some("agt-w2".to_string()),
        source_session: Some("sess-w2".to_string()),
        tags: vec!["w2".to_string()],
        weight: 0.8,
        pinned: false,
        status: "active".to_string(),
        embedding: vec![],
        provenance: "test".to_string(),
        confidence: 0.9,
        trust_level: "medium".to_string(),
        expires_at: None,
        last_verified_at: None,
        contradiction_refs: vec![],
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
    }
}

fn assert_backend_lock_invariants(provider: &dyn StorageProvider, backend: &str) {
    // 1. Cross-owner / cross-resource lock_id overwrite must fail closed and leave original intact
    let orig = make_lock(
        &format!("lock-orig-{}", backend),
        "file",
        "/tmp/w2/orig.rs",
        "exclusive",
        "agent-a",
        Some("sess-a"),
        120,
    );
    assert!(
        provider
            .insert_coordination_lock(&orig)
            .expect("insert orig lock"),
        "{backend}: orig lock must succeed"
    );

    let hijack_diff_res = make_lock(
        &orig.lock_id,
        "file",
        "/tmp/w2/other.rs",
        "exclusive",
        "agent-b",
        Some("sess-b"),
        300,
    );
    assert!(
        !provider
            .insert_coordination_lock(&hijack_diff_res)
            .expect("hijack diff resource"),
        "{backend}: reusing active lock_id for different resource/owner must return false"
    );
    let kept = provider
        .get_coordination_lock("file", "/tmp/w2/orig.rs")
        .expect("get orig lock")
        .expect("orig lock must remain");
    assert_eq!(kept.holder_agent, "agent-a", "{backend}: holder unchanged");
    assert_eq!(kept.resource_id, "/tmp/w2/orig.rs", "{backend}: resource unchanged");

    // 2. Sessionless lock cannot be renewed or deleted by a caller presenting a session_id
    let sessionless = make_lock(
        &format!("lock-nosess-{}", backend),
        "file",
        "/tmp/w2/nosess.rs",
        "exclusive",
        "agent-a",
        None,
        120,
    );
    assert!(provider
        .insert_coordination_lock(&sessionless)
        .expect("insert sessionless"));
    let new_exp = (Utc::now() + Duration::seconds(600)).to_rfc3339();
    assert!(
        !provider
            .renew_coordination_lock_for_session(
                &sessionless.lock_id,
                "agent-a",
                Some("sess-b"),
                &new_exp,
                None,
            )
            .expect("renew sessionless with sess-b"),
        "{backend}: sess-b must not renew sessionless lock"
    );
    assert!(
        !provider
            .delete_coordination_lock_scoped(
                &sessionless.lock_id,
                "agent-a",
                agent_body::storage::LockSessionScope::Require(Some("sess-b")),
            )
            .expect("delete sessionless with sess-b"),
        "{backend}: sess-b must not delete sessionless lock"
    );

    // 3. Session-bound lock cannot be renewed or deleted by a caller with None session_id
    assert!(
        !provider
            .renew_coordination_lock_for_session(&orig.lock_id, "agent-a", None, &new_exp, None)
            .expect("renew session lock with None"),
        "{backend}: None session must not renew session-bound lock"
    );
    assert!(
        !provider
            .delete_coordination_lock_scoped(
                &orig.lock_id,
                "agent-a",
                agent_body::storage::LockSessionScope::Require(None),
            )
            .expect("delete session lock with None"),
        "{backend}: None session must not delete session-bound lock"
    );

    // 4. Matching session / matching sessionless succeeds
    assert!(
        provider
            .renew_coordination_lock_for_session(
                &orig.lock_id,
                "agent-a",
                Some("sess-a"),
                &new_exp,
                None,
            )
            .expect("renew matching session"),
        "{backend}: matching session must renew"
    );
    assert!(
        provider
            .delete_coordination_lock_scoped(
                &orig.lock_id,
                "agent-a",
                agent_body::storage::LockSessionScope::Require(Some("sess-a")),
            )
            .expect("delete matching session"),
        "{backend}: matching session must delete"
    );
    assert!(
        provider
            .renew_coordination_lock_for_session(
                &sessionless.lock_id,
                "agent-a",
                None,
                &new_exp,
                None,
            )
            .expect("renew matching sessionless"),
        "{backend}: None session must renew sessionless lock"
    );
    assert!(
        provider
            .delete_coordination_lock_scoped(
                &sessionless.lock_id,
                "agent-a",
                agent_body::storage::LockSessionScope::Require(None),
            )
            .expect("delete matching sessionless"),
        "{backend}: None session must delete sessionless lock"
    );
}

#[test]
fn f013_fencing_token_requires_exclusive_and_matching_owner() {
    let storage = Storage::open_in_memory().expect("storage");
    let engine = CoordinationEngine::new(storage.provider().clone());

    // Shared lock fencing token must be rejected for exclusive write guard
    let shared_tok = match engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/f013/shared.rs".to_string(),
            scope: LockScope::Shared,
            holder_agent: "agent-alpha".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: Some(serde_json::json!({ "session_id": "sess-1" })),
        })
        .expect("acquire shared")
    {
        LockResult::Granted { fencing_token, .. } => fencing_token,
        other => panic!("expected Granted, got {other:?}"),
    };
    assert!(CoordinationEngine::guard_resource_write_store_for_session(
        storage.provider().as_ref(),
        "file",
        "/tmp/f013/shared.rs",
        Some("agent-alpha"),
        Some("sess-1"),
        Some(shared_tok),
    )
    .is_err());

    // Exclusive lock fencing token with missing holder_agent must be rejected
    let excl_tok = match engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/f013/excl.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-alpha".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: Some(serde_json::json!({ "session_id": "sess-1" })),
        })
        .expect("acquire exclusive")
    {
        LockResult::Granted { fencing_token, .. } => fencing_token,
        other => panic!("expected Granted, got {other:?}"),
    };
    assert!(CoordinationEngine::guard_resource_write_store_for_session(
        storage.provider().as_ref(),
        "file",
        "/tmp/f013/excl.rs",
        None,
        Some("sess-1"),
        Some(excl_tok),
    )
    .is_err());
    assert!(CoordinationEngine::guard_resource_write_store_for_session(
        storage.provider().as_ref(),
        "file",
        "/tmp/f013/excl.rs",
        Some("agent-alpha"),
        Some("sess-1"),
        Some(excl_tok),
    )
    .is_ok());
}

#[test]
fn f014_locks_sqlite_duckdb_and_mcp_synthetic_hardened() {
    let sqlite = SqliteStorageProvider::open_in_memory().expect("sqlite");
    sqlite.init().expect("sqlite init");
    assert_backend_lock_invariants(&sqlite, "sqlite");

    let duckdb = DuckDbStorageProvider::open_in_memory().expect("duckdb");
    assert_backend_lock_invariants(&duckdb, "duckdb");

    let meta = serde_json::json!({ "mcp_synthetic": true });
    assert!(!CoordinationEngine::same_lock_holder(
        "agt-mcp-1",
        Some(&meta),
        "agt-hook-2",
        None,
    ));
    assert!(CoordinationEngine::same_lock_holder(
        "agt-mcp-1",
        Some(&meta),
        "agt-mcp-1",
        None,
    ));
}

#[test]
fn f016_audit_events_are_append_only_on_duckdb_and_sqlite() {
    let first = make_audit_rec("evt-immutable-1", "initial", "success");
    let tamper = make_audit_rec("evt-immutable-1", "tampered", "failed");

    let sqlite = SqliteStorageProvider::open_in_memory().expect("sqlite");
    sqlite.init().expect("sqlite init");
    sqlite.insert_audit_event(&first).expect("sqlite insert 1");
    sqlite.insert_audit_event(&tamper).expect("sqlite insert 2");
    let rows = sqlite
        .query_audit_events(&AuditQueryFilter {
            limit: 10,
            ..Default::default()
        })
        .expect("sqlite query");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, "initial");
    assert_eq!(rows[0].outcome, "success");

    let duckdb = DuckDbStorageProvider::open_in_memory().expect("duckdb");
    duckdb.insert_audit_event(&first).expect("duckdb insert 1");
    duckdb.insert_audit_event(&tamper).expect("duckdb insert 2");
    let drows = duckdb
        .query_audit_events(&AuditQueryFilter {
            limit: 10,
            ..Default::default()
        })
        .expect("duckdb query");
    assert_eq!(drows.len(), 1);
    assert_eq!(drows[0].action, "initial");
    assert_eq!(drows[0].outcome, "success");
}

#[test]
fn f018_audit_chain_rotation_continuity_tamper_and_flock_concurrency() {
    let dir = tempfile::tempdir().expect("tempdir");
    let active = dir.path().join("audit_chain.jsonl");

    // 1. Force rotation via env var (small threshold) and verify cross-file continuity
    //    Use an isolated single-thread section so env var change is clean.
    let prev_max = std::env::var_os("AGENT_BODY_AUDIT_CHAIN_MAX_BYTES");
    std::env::set_var("AGENT_BODY_AUDIT_CHAIN_MAX_BYTES", "280");
    let total_entries = 4u64; // <= MAX_CHAIN_ARCHIVES (5) + 1 active, so zero archives are pruned
    for i in 0..total_entries {
        let rec = make_chain_record(&format!("rot-ev-{}", i), &format!("act-{}", i));
        append_record_signed(&active, &rec, None).expect("append rotated");
    }
    match prev_max {
        Some(v) => std::env::set_var("AGENT_BODY_AUDIT_CHAIN_MAX_BYTES", v),
        None => std::env::remove_var("AGENT_BODY_AUDIT_CHAIN_MAX_BYTES"),
    }

    let rep_active = verify(&active).expect("verify active");
    assert!(rep_active.ok, "active segment must verify: {rep_active:?}");

    let rep_all = verify_with_archives(&active, &VerifyOpts::default()).expect("verify all");
    assert!(rep_all.ok, "full rotated chain must verify: {rep_all:?}");
    assert_eq!(rep_all.total, total_entries);

    // 2. Tamper the newest archive file's last line -> both active verify and full verify fail
    let mut archives: Vec<_> = fs::read_dir(dir.path())
        .expect("read_dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            n.starts_with("audit_chain.") && n != "audit_chain.jsonl" && n.ends_with(".jsonl")
        })
        .collect();
    archives.sort();
    let newest_arc = archives.last().expect("at least one archive");
    let arc_text = fs::read_to_string(newest_arc).expect("read archive");
    let tampered = arc_text.replace("\"outcome\":\"success\"", "\"outcome\":\"tampered\"");
    assert_ne!(tampered, arc_text, "archive tamper replacement must modify file");
    fs::write(newest_arc, tampered).expect("write tampered archive");

    assert!(
        !verify(&active).expect("verify after archive tamper").ok,
        "tampering predecessor archive must break active verify"
    );
    assert!(
        !verify_with_archives(&active, &VerifyOpts::default())
            .expect("verify_with_archives after tamper")
            .ok,
        "tampering predecessor archive must break verify_with_archives"
    );

    // 3. Unrotated file with line 1 deleted must still fail verify
    let unrot = dir.path().join("unrotated.jsonl");
    for i in 0..3 {
        append_record(&unrot, &make_chain_record(&format!("u-{i}"), "op")).expect("append unrot");
    }
    let lines: Vec<String> = fs::read_to_string(&unrot)
        .expect("read unrot")
        .lines()
        .skip(1)
        .map(str::to_string)
        .collect();
    fs::write(&unrot, lines.join("\n") + "\n").expect("write truncated unrot");
    assert!(!verify(&unrot).expect("verify truncated unrot").ok);

    // 4. Concurrent multi-thread appends under File::try_lock()
    let conc = dir.path().join("concurrent.jsonl");
    let handles: Vec<_> = (0..6)
        .map(|t| {
            let p = conc.clone();
            thread::spawn(move || {
                for i in 0..5 {
                    append_record(&p, &make_chain_record(&format!("c-{t}-{i}"), "op"))
                        .expect("concurrent append");
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("join");
    }
    let crep = verify(&conc).expect("verify concurrent");
    assert!(crep.ok && crep.total == 30, "concurrent chain: {crep:?}");
}

#[test]
fn f019_pgtx_mirror_id_collision_free() {
    let a = pgtx_mirror_memory_id("a:b_c");
    let b = pgtx_mirror_memory_id("a_b:c");
    assert!(a.starts_with("pgtx-"));
    assert!(b.starts_with("pgtx-"));
    assert_ne!(a, b);
}

#[test]
fn wave2_live_pg_locks_timestamps_and_sync_anti_resurrection() {
    let Some(temp_db) = TempPgDatabase::try_create() else {
        return;
    };

    // F-014 on live PostgreSQL
    let pg = PgStorageProvider::connect(&temp_db.pg_url).expect("pg connect");
    assert_backend_lock_invariants(&pg, "pg");

    // F-015: invalid timestamps must error instead of silently turning into NULL
    for (field, setter) in [
        ("expires_at", 0),
        ("last_verified_at", 1),
        ("last_accessed_at", 2),
        ("demoted_at", 3),
    ] {
        let mut m = make_mem(&format!("mem-bad-ts-{setter}"));
        match setter {
            0 => m.expires_at = Some("not-a-date".to_string()),
            1 => m.last_verified_at = Some("not-a-date".to_string()),
            2 => m.last_accessed_at = Some("not-a-date".to_string()),
            _ => m.demoted_at = Some("not-a-date".to_string()),
        }
        let err = pg
            .insert_memory(&m)
            .expect_err(&format!("invalid {field} must return Err"));
        assert!(err.to_string().contains(field), "err={err}");
    }
    let mut valid_mem = make_mem("mem-good-ts");
    valid_mem.expires_at = Some("2027-01-01T00:00:00+00:00".to_string());
    pg.insert_memory(&valid_mem).expect("valid ts insert");
    let fetched = pg
        .get_memory_by_id("mem-good-ts")
        .expect("get valid mem")
        .expect("valid mem exists");
    assert!(fetched.expires_at.is_some());

    // F-019: live PG collision-free sync + anti-resurrection for archived/outdated/deleted
    let sqlite = Storage::open_in_memory().expect("sqlite");
    let cfg = PgTxAdapterConfig {
        pg_url: temp_db.pg_url.clone(),
        pool_size: 4,
        tenant_scope: "w2_sync".to_string(),
        vector_backend: "none".to_string(),
        fallback_to_sqlite: false,
        mirror_writes_to_sqlite: false,
    };
    let adapter = Arc::new(PgTxMemoryAdapter::connect_or_fallback(cfg, sqlite.clone()).expect("pgtx"));
    let keys = ["a:b_c", "a_b:c", "k:archived", "k:outdated", "k:deleted"];
    for k in keys {
        adapter
            .append_tx_event(&TxMemoryWriteInput {
                body_id: "body-w2".to_string(),
                tenant_scope: "w2_sync".to_string(),
                fact_key: k.to_string(),
                memory_type: "fact".to_string(),
                content: format!("value for {k}"),
                summary: None,
                tags: vec!["w2".to_string()],
                evidence_tier: TxEvidenceTier::L1Explicit,
                salience_score: 0.9,
                expected_epoch: None,
                source_agent: Some("agt-w2".to_string()),
                source_session: None,
                embedding_ref: None,
            })
            .expect("append fact");
    }

    let n = adapter.sync_pg_to_sqlite(50).expect("initial sync");
    assert_eq!(n, 5);
    assert!(sqlite
        .get_memory_by_id(&pgtx_mirror_memory_id("a:b_c"))
        .expect("get a:b_c")
        .is_some());
    assert!(sqlite
        .get_memory_by_id(&pgtx_mirror_memory_id("a_b:c"))
        .expect("get a_b:c")
        .is_some());

    sqlite
        .update_memory_status(&pgtx_mirror_memory_id("k:archived"), "archived")
        .expect("mark archived");
    sqlite
        .update_memory_status(&pgtx_mirror_memory_id("k:outdated"), "outdated")
        .expect("mark outdated");
    // SQLite memories.status CHECK allows ('active','archived','outdated'); tombstone_fact archives the mirror.
    adapter
        .tombstone_fact("body-w2", "w2_sync", "k:deleted", "wave2 tombstone test")
        .expect("tombstone fact");

    let n2 = adapter.sync_pg_to_sqlite(50).expect("second sync");
    assert_eq!(n2, 2, "archived/outdated/tombstoned must not be resurrected");
    assert_eq!(
        sqlite
            .get_memory_by_id(&pgtx_mirror_memory_id("k:archived"))
            .expect("check archived")
            .expect("exists")
            .status,
        "archived"
    );
    assert_eq!(
        sqlite
            .get_memory_by_id(&pgtx_mirror_memory_id("k:outdated"))
            .expect("check outdated")
            .expect("exists")
            .status,
        "outdated"
    );
    assert_eq!(
        sqlite
            .get_memory_by_id(&pgtx_mirror_memory_id("k:deleted"))
            .expect("check tombstoned")
            .expect("exists")
            .status,
        "archived"
    );
}
