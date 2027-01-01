use std::sync::Arc;

use agent_body::audit::chain::{verify_with, VerifyOpts};
use agent_body::config::{HaConfig, MeshConfig};
use agent_body::daemon::DaemonInstanceLock;
use agent_body::hooks::distill::{distill_output, DistillKind};
use agent_body::memory::extract_fact_subject;
use agent_body::mesh::ha::{build_ha_coordinator_with_endpoint, ClusterRole};
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::StorageProvider;

fn make_sqlite_storage(dir: &tempfile::TempDir, name: &str) -> Arc<dyn StorageProvider> {
    let db = dir.path().join(name);
    Arc::new(SqliteStorageProvider::open(&db).expect("open sqlite"))
}

// ── P0-2: HA same-host split-brain & duplicate node_id different advertise_url guard ──

#[test]
fn p0_2_same_host_unset_node_id_elects_single_leader_and_follower() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let lease_path = dir.path().join("cluster.lease").display().to_string();
    let st1 = make_sqlite_storage(&dir, "node1.db");
    let st2 = make_sqlite_storage(&dir, "node2.db");

    let mesh1 = MeshConfig {
        node_id: None,
        ha: HaConfig {
            enabled: true,
            cluster_id: "w7-ha".to_string(),
            lease_ttl_secs: 30,
            heartbeat_interval_secs: 5,
            standby_write_policy: "reject".to_string(),
            shared_lease_file: lease_path.clone(),
            advertise_url: String::new(),
        },
        ..MeshConfig::default()
    };

    let mut mesh2 = mesh1.clone();
    mesh2.node_id = None;

    let ha1 = build_ha_coordinator_with_endpoint(&mesh1, Some("127.0.0.1:18801"), st1);
    let ha2 = build_ha_coordinator_with_endpoint(&mesh2, Some("127.0.0.1:18802"), st2);

    assert_ne!(
        ha1.node_id(),
        ha2.node_id(),
        "two HA coordinators on the same host with distinct bind hints must derive distinct node_ids"
    );

    let s1 = ha1.tick_election().expect("tick 1");
    let s2 = ha2.tick_election().expect("tick 2");

    let leaders = [s1.role, s2.role]
        .into_iter()
        .filter(|r| *r == ClusterRole::Leader)
        .count();
    let followers = [s1.role, s2.role]
        .into_iter()
        .filter(|r| *r == ClusterRole::Follower)
        .count();
    assert_eq!(leaders, 1, "expected exactly 1 leader, got s1={s1:?}, s2={s2:?}");
    assert_eq!(followers, 1, "expected exactly 1 follower, got s1={s1:?}, s2={s2:?}");
}

#[test]
fn p0_2_same_node_id_different_advertise_url_refuses_overwrite() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let lease_path = dir.path().join("cluster.lease").display().to_string();
    let st1 = make_sqlite_storage(&dir, "dup1.db");
    let st2 = make_sqlite_storage(&dir, "dup2.db");

    let mesh1 = MeshConfig {
        node_id: Some("dup-host".to_string()),
        ha: HaConfig {
            enabled: true,
            cluster_id: "w7-dup".to_string(),
            lease_ttl_secs: 30,
            heartbeat_interval_secs: 5,
            standby_write_policy: "reject".to_string(),
            shared_lease_file: lease_path.clone(),
            advertise_url: "http://127.0.0.1:18801".to_string(),
        },
        ..MeshConfig::default()
    };

    let mut mesh2 = mesh1.clone();
    mesh2.ha.advertise_url = "http://127.0.0.1:18802".to_string();

    let ha1 = build_ha_coordinator_with_endpoint(&mesh1, Some("127.0.0.1:18801"), st1);
    let ha2 = build_ha_coordinator_with_endpoint(&mesh2, Some("127.0.0.1:18802"), st2);

    let s1 = ha1.tick_election().expect("tick 1");
    assert_eq!(s1.role, ClusterRole::Leader);
    assert_eq!(s1.leader_url, "http://127.0.0.1:18801");

    let s2 = ha2.tick_election().expect("tick 2");
    assert_eq!(
        s2.role,
        ClusterRole::Follower,
        "conflicting advertise_url with same node_id must stay Follower"
    );
    assert_eq!(s2.leader_url, "http://127.0.0.1:18801");

    // Lease file must remain untouched with ha1's advertise_url
    let raw = std::fs::read_to_string(&lease_path).expect("read lease");
    assert!(raw.contains("http://127.0.0.1:18801"), "lease overwritten: {raw}");
    assert!(!raw.contains("http://127.0.0.1:18802"), "lease corrupted: {raw}");
}

// ── G2-P1a: daemon single-instance exclusive lock ──

#[test]
fn g2_p1a_daemon_instance_lock_rejects_duplicate_and_releases_on_drop() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let guard = DaemonInstanceLock::acquire(dir.path()).expect("first lock acquire");
    assert!(guard.path().exists());

    let err = DaemonInstanceLock::acquire(dir.path())
        .err()
        .expect("second lock acquire must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("拒绝重复启动") && msg.contains(&std::process::id().to_string()),
        "expected holder PID in error message, got: {msg}"
    );

    drop(guard);

    let guard2 = DaemonInstanceLock::acquire(dir.path()).expect("re-acquire after drop");
    assert!(guard2.path().exists());
}

// ── G2-P1b: distill auto anchor-preserving byte cap ──

#[test]
fn g2_p1b_distill_auto_preserves_fatal_anchor_in_large_logs() {
    let marker = "[FATAL] Split-brain epoch mismatch";
    for &line_count in &[5_000usize, 30_000usize] {
        let mut buf = String::with_capacity(line_count * 80);
        for i in 1..=line_count {
            if i == 50 {
                buf.push_str(&format!("2026-11-26T10:00:50Z {marker} node=a epoch=42\n"));
            } else {
                buf.push_str(&format!(
                    "2026-11-26T10:00:00Z [INFO] worker tick={i:06} status=healthy payload=abcdefghijklmnopqrstuvwxyz\n"
                ));
            }
        }

        for &exit_code in &[0i32, 1i32] {
            let out = distill_output(&buf, DistillKind::Auto, exit_code, 80, 4096);
            assert!(out.distilled, "expected distilled=true for {line_count} lines");
            assert!(
                out.out_bytes <= 4097,
                "expected output bounded by max_bytes (+optional newline), got {}",
                out.out_bytes
            );
            assert!(
                out.text.contains(marker),
                "lost critical anchor in auto mode (lines={line_count}, exit_code={exit_code}):\n{}",
                out.text
            );
        }
    }
}

// ── G2-P1c: audit verify missing ledger fail-closed ──

#[test]
fn g2_p1c_audit_verify_missing_ledger_is_fail_closed() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let missing = dir.path().join("does_not_exist.jsonl");

    let rep = verify_with(&missing, &VerifyOpts::default()).expect("verify_with");
    assert!(!rep.ok, "missing ledger must fail-closed (ok=false), got: {rep:?}");
    assert!(
        rep.reason.contains("不存在"),
        "expected missing-ledger reason, got: {}",
        rep.reason
    );
    let rep_arch = agent_body::audit::chain::verify_with_archives(&missing, &VerifyOpts::default())
        .expect("verify_with_archives");
    assert!(!rep_arch.ok, "missing ledger with no archives must fail-closed, got: {rep_arch:?}");

    let cfg_path = dir.path().join("config.toml");
    let db_path = dir.path().join("body.db");
    let _st = SqliteStorageProvider::open(&db_path).expect("bootstrap isolated db");
    std::fs::write(
        &cfg_path,
        format!(
            "data_dir = {:?}\ndb_path = {:?}\n",
            dir.path().display().to_string(),
            db_path.display().to_string()
        ),
    )
    .expect("write config");

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_agent-body"))
        .args([
            "--config",
            &cfg_path.display().to_string(),
            "audit",
            "verify",
            "--path",
            &missing.display().to_string(),
            "--json",
        ])
        .output()
        .expect("run audit verify");

    assert_eq!(
        out.status.code(),
        Some(2),
        "expected exit code 2, got {:?}, stdout={}, stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse json output");
    assert_eq!(parsed.get("ok").and_then(|v| v.as_bool()), Some(false));
}

// ── G2-P1d: SQLite future schema version downgrade guard ──

#[test]
fn g2_p1d_sqlite_future_schema_version_rejected_without_mutating_db() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let db_path = dir.path().join("future.db");

    {
        let conn = rusqlite::Connection::open(&db_path).expect("seed db");
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE migrations (version INTEGER PRIMARY KEY, description TEXT);
             INSERT INTO migrations(version, description) VALUES (999, 'future schema');",
        )
        .expect("seed future migrations");
    }
    let before_bytes = std::fs::read(&db_path).expect("read before bytes");

    let res = SqliteStorageProvider::open(&db_path);
    let err = res.err().expect("future schema db must fail-closed");
    let msg = err.to_string();
    assert!(
        msg.contains("999") && msg.contains("拒绝降级打开"),
        "unexpected error: {msg}"
    );

    let raw = rusqlite::Connection::open(&db_path).expect("reopen raw");
    let mode: String = raw
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .expect("query journal_mode");
    assert_eq!(mode.to_ascii_lowercase(), "delete", "journal_mode must remain untouched");
    let after_bytes = std::fs::read(&db_path).expect("read after bytes");
    assert_eq!(before_bytes, after_bytes, "future db file bytes must remain untouched");
}

// ── G2-P1e: extract_fact_subject collision storm fix ──

#[test]
fn g2_p1e_extract_fact_subject_avoids_log_collision_and_keeps_real_facts() {
    for w in 0..5 {
        for i in 0..2 {
            let text = format!("stress memory payload worker={w} idx={i}");
            assert_eq!(
                extract_fact_subject(&text),
                None,
                "free-text log payload must not extract fake subject: {text}"
            );
        }
    }
    assert_eq!(extract_fact_subject("service https://example.com/api ready"), None);
    assert_eq!(extract_fact_subject("backup finished at 12:30:00 ok"), None);
    assert_eq!(extract_fact_subject("endpoint 127.0.0.1:8080 healthy"), None);

    assert_eq!(
        extract_fact_subject("primary_db=postgres").as_deref(),
        Some("primary_db")
    );
    assert_eq!(
        extract_fact_subject("pg.port = 5432").as_deref(),
        Some("pg.port")
    );
    assert_eq!(
        extract_fact_subject("生产端口: 8080").as_deref(),
        Some("生产端口")
    );
    assert_eq!(
        extract_fact_subject("本项目的发布暗号是 KX-123456").as_deref(),
        Some("本项目的发布暗号")
    );
}
