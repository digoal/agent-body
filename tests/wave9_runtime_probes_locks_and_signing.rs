use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use agent_body::config::HaConfig;
use agent_body::coordination::{CoordinationEngine, LockRequest, LockResult, LockScope, ResourceType};
use agent_body::mesh::ha::HaCoordinator;
use agent_body::storage::{CoordinationLock, Storage};
use agent_body::web::server::WebServer;
use agent_body::web::WebConfig;
use chrono::Utc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn spawn_web(
    storage: Storage,
    ha: Option<Arc<HaCoordinator>>,
) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    let cfg = WebConfig {
        host: "127.0.0.1".to_string(),
        port,
        ..Default::default()
    };
    let mut server = WebServer::from_storage(cfg, storage);
    if let Some(coord) = ha {
        server = server.with_ha(coord);
    }
    let handle = tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    (port, handle)
}

async fn http_get(port: u16, path: &str) -> (u16, String, serde_json::Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read");
    let raw = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = raw.split_once("\r\n\r\n").expect("http split");
    let status_line = head.lines().next().expect("status line");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("parse status code");
    let json: serde_json::Value = serde_json::from_str(body.trim()).expect("json body");
    (status_code, head.to_string(), json)
}

fn spawn_and_reap_dead_pid() -> u32 {
    let true_cmd = if std::path::Path::new("/usr/bin/true").exists() {
        "/usr/bin/true"
    } else if std::path::Path::new("/bin/true").exists() {
        "/bin/true"
    } else {
        "true"
    };
    let mut child = Command::new(true_cmd).spawn().expect("spawn true");
    let pid = child.id();
    let status = child.wait().expect("wait true");
    assert!(status.success());
    pid
}

fn poison_sqlite_mutex(storage: &Storage) {
    let conn = storage.sqlite_provider().expect("sqlite provider").conn();
    let handle = std::thread::spawn(move || {
        let _guard = conn.lock().expect("lock before panic");
        panic!("intentional mutex poison for health probe test");
    });
    assert!(handle.join().is_err(), "thread must panic to poison mutex");
}

#[tokio::test]
async fn healthz_and_readyz_return_200_ok_on_healthy_sqlite() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open(&tmp.path().join("healthy.db")).expect("open db");
    let (port, server) = spawn_web(storage, None).await;

    let (code_h, _, json_h) = http_get(port, "/healthz").await;
    assert_eq!(code_h, 200);
    assert_eq!(json_h["status"], "ok");
    assert_eq!(json_h["ready"], true);
    assert_eq!(json_h["storage"], "ok");

    let (code_r, _, json_r) = http_get(port, "/readyz").await;
    assert_eq!(code_r, 200);
    assert_eq!(json_r["status"], "ok");
    assert_eq!(json_r["ready"], true);
    assert_eq!(json_r["storage"], "ok");

    server.abort();
}

#[tokio::test]
async fn healthz_and_readyz_return_503_on_broken_sqlite_handle() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open(&tmp.path().join("broken.db")).expect("open db");
    poison_sqlite_mutex(&storage);
    let (port, server) = spawn_web(storage, None).await;

    for path in ["/healthz", "/readyz"] {
        let (code, _, json) = http_get(port, path).await;
        assert_eq!(code, 503, "{path} must return 503 on DB error");
        assert_eq!(json["status"], "unhealthy");
        assert_eq!(json["ready"], false);
        assert_eq!(json["storage"], "error");
        assert!(json["error"].as_str().map(|s| !s.is_empty()).unwrap_or(false));
        assert_eq!(json["role"], "standalone");
        assert_eq!(json["fencing_epoch"], 0);
    }

    server.abort();
}

#[tokio::test]
async fn healthz_and_readyz_include_ha_headers_and_storage_state() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open(&tmp.path().join("ha.db")).expect("open db");
    let ha_cfg = HaConfig {
        enabled: true,
        lease_ttl_secs: 15,
        heartbeat_interval_secs: 5,
        advertise_url: "http://127.0.0.1:1".to_string(),
        ..Default::default()
    };
    let ha = Arc::new(HaCoordinator::new(ha_cfg, "node-a".to_string(), storage.provider().clone()));
    let (port, server) = spawn_web(storage.clone(), Some(ha)).await;

    let (code_ok, headers_ok, json_ok) = http_get(port, "/healthz").await;
    assert_eq!(code_ok, 200);
    assert_eq!(json_ok["storage"], "ok");
    assert!(headers_ok.to_ascii_lowercase().contains("x-body-cluster-role:"));
    assert!(headers_ok.to_ascii_lowercase().contains("x-body-fencing-epoch:"));

    let (code_rok, _, json_rok) = http_get(port, "/readyz").await;
    assert_eq!(code_rok, 200);
    assert_eq!(json_rok["storage"], "ok");

    poison_sqlite_mutex(&storage);
    let (code_err, headers_err, json_err) = http_get(port, "/healthz").await;
    assert_eq!(code_err, 503);
    assert_eq!(json_err["status"], "unhealthy");
    assert_eq!(json_err["ready"], false);
    assert_eq!(json_err["storage"], "error");
    assert!(headers_err.to_ascii_lowercase().contains("x-body-cluster-role:"));
    assert!(headers_err.to_ascii_lowercase().contains("x-body-fencing-epoch:"));

    server.abort();
}

#[test]
fn zombie_local_lock_is_reclaimed_and_recorded() {
    let storage = Storage::open_in_memory().expect("open in-memory");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let dead_pid = spawn_and_reap_dead_pid();
    assert_eq!(agent_body::platform::is_pid_alive(dead_pid), Some(false));

    let res1 = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/wave9_zombie_local.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-dead".to_string(),
            holder_pid: Some(dead_pid),
            ttl_seconds: 300,
            metadata: None,
        })
        .expect("acquire 1");
    assert!(matches!(res1, LockResult::Granted { .. }));

    let active = engine.list_active_locks(None).expect("list active");
    assert_eq!(active.len(), 1);
    assert_eq!(
        active[0]
            .metadata
            .as_ref()
            .and_then(|m| m.get("holder_host"))
            .and_then(|v| v.as_str()),
        Some(agent_body::platform::local_hostname())
    );

    let res2 = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/wave9_zombie_local.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-live".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 300,
            metadata: None,
        })
        .expect("acquire 2");
    assert!(
        matches!(res2, LockResult::Granted { .. }),
        "zombie local lock must be reclaimed, got: {res2:?}"
    );

    let events = storage
        .provider()
        .event_query(&agent_body_sdk::EventQueryFilter {
            stream: Some("coordination".to_string()),
            event_type: Some("coordination.lock.zombie_reclaimed".to_string()),
            limit: 50,
            ..Default::default()
        })
        .expect("query events");
    assert_eq!(events.len(), 1, "must record zombie_reclaimed event");
    assert_eq!(events[0].payload["holder_pid"], dead_pid);
    assert_eq!(events[0].payload["reclaimed_by"], "agent-live");
}

#[test]
fn alive_pid_lock_is_denied() {
    let storage = Storage::open_in_memory().expect("open in-memory");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let live_pid = std::process::id();
    assert_eq!(agent_body::platform::is_pid_alive(live_pid), Some(true));

    let res1 = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/wave9_alive.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-holder".to_string(),
            holder_pid: Some(live_pid),
            ttl_seconds: 300,
            metadata: None,
        })
        .expect("acquire 1");
    assert!(matches!(res1, LockResult::Granted { .. }));

    let res2 = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/wave9_alive.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-intruder".to_string(),
            holder_pid: Some(live_pid),
            ttl_seconds: 300,
            metadata: None,
        })
        .expect("acquire 2");
    assert!(matches!(res2, LockResult::Denied { .. }));
}

#[test]
fn remote_host_dead_pid_lock_is_never_reclaimed() {
    let storage = Storage::open_in_memory().expect("open in-memory");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let dead_pid = spawn_and_reap_dead_pid();
    let now = Utc::now();
    let expires_at = (now + chrono::Duration::seconds(300)).to_rfc3339();
    let inserted = storage
        .insert_coordination_lock(&CoordinationLock {
            lock_id: "lock-remote-dead".to_string(),
            resource_type: "file".to_string(),
            resource_id: "/tmp/wave9_remote.rs".to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "agent-remote".to_string(),
            holder_pid: Some(dead_pid),
            acquired_at: now.to_rfc3339(),
            expires_at,
            metadata: Some(serde_json::json!({
                "holder_host": "remote-node-xyz",
                "fencing_token": 7
            })),
        })
        .expect("insert remote lock");
    assert!(inserted);

    let res = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/wave9_remote.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-local".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 300,
            metadata: None,
        })
        .expect("acquire remote resource");
    assert!(
        matches!(res, LockResult::Denied { .. }),
        "remote host lock must NEVER be reclaimed, got: {res:?}"
    );
    assert_eq!(engine.reap_zombie_locks().expect("reap"), 0);
}

#[test]
fn reap_zombie_locks_only_reclaims_local_dead_pids() {
    let storage = Storage::open_in_memory().expect("open in-memory");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let dead_pid = spawn_and_reap_dead_pid();
    let now = Utc::now();
    let exp = (now + chrono::Duration::seconds(300)).to_rfc3339();

    assert!(storage
        .insert_coordination_lock(&CoordinationLock {
            lock_id: "z-local".to_string(),
            resource_type: "file".to_string(),
            resource_id: "/tmp/wave9_batch_local_dead.rs".to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "a1".to_string(),
            holder_pid: Some(dead_pid),
            acquired_at: now.to_rfc3339(),
            expires_at: exp.clone(),
            metadata: Some(serde_json::json!({ "holder_host": agent_body::platform::local_hostname() })),
        })
        .expect("insert z-local"));
    assert!(storage
        .insert_coordination_lock(&CoordinationLock {
            lock_id: "z-remote".to_string(),
            resource_type: "file".to_string(),
            resource_id: "/tmp/wave9_batch_remote_dead.rs".to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "a2".to_string(),
            holder_pid: Some(dead_pid),
            acquired_at: now.to_rfc3339(),
            expires_at: exp.clone(),
            metadata: Some(serde_json::json!({ "holder_host": "other-host-999" })),
        })
        .expect("insert z-remote"));
    assert!(storage
        .insert_coordination_lock(&CoordinationLock {
            lock_id: "alive-local".to_string(),
            resource_type: "file".to_string(),
            resource_id: "/tmp/wave9_batch_alive.rs".to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "a3".to_string(),
            holder_pid: Some(std::process::id()),
            acquired_at: now.to_rfc3339(),
            expires_at: exp,
            metadata: None,
        })
        .expect("insert alive-local"));

    assert_eq!(engine.reap_zombie_locks().expect("reap batch"), 1);
    let remaining: Vec<String> = engine
        .list_active_locks(None)
        .expect("list")
        .into_iter()
        .map(|l| l.lock_id)
        .collect();
    assert!(remaining.contains(&"z-remote".to_string()));
    assert!(remaining.contains(&"alive-local".to_string()));
    assert!(!remaining.contains(&"z-local".to_string()));
}

#[test]
fn fresh_init_enables_ed25519_audit_signing_and_passes_verify() {
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let tmp_home = tempfile::tempdir().expect("tempdir");
    let body_dir = tmp_home.path().join(".agent-body");

    let init_out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .env_remove("AGENT_BODY_AUDIT_KEY")
        .env_remove("AGENT_BODY_AUDIT_SIGN")
        .env_remove("AGENT_BODY_AUDIT_CHAIN")
        .args(["init", "--profile", "core", "--json"])
        .output()
        .expect("run init");
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_json: serde_json::Value = serde_json::from_slice(&init_out.stdout).expect("init json");
    assert_eq!(init_json["audit_signing_enabled"], true);

    let cfg_text = std::fs::read_to_string(body_dir.join("config.toml")).expect("read config.toml");
    let cfg_val: toml::Value = toml::from_str(&cfg_text).expect("parse config.toml");
    assert_eq!(
        cfg_val
            .get("identity")
            .and_then(|t| t.get("sign"))
            .and_then(|v| v.as_bool()),
        Some(true),
        "fresh init must write [identity] sign = true:\n{cfg_text}"
    );
    let key_path = body_dir.join("audit_signing.key");
    assert!(key_path.exists(), "audit_signing.key must be created by init");

    // 触发一条真实审计记录（body handoff）
    let handoff_out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .env_remove("AGENT_BODY_AUDIT_KEY")
        .env_remove("AGENT_BODY_AUDIT_SIGN")
        .env_remove("AGENT_BODY_AUDIT_CHAIN")
        .args([
            "body",
            "handoff",
            "--goal",
            "verify wave9 default ed25519 signing",
            "--next-step",
            "run audit verify",
            "--json",
        ])
        .output()
        .expect("run handoff");
    assert!(
        handoff_out.status.success(),
        "handoff failed: {}",
        String::from_utf8_lossy(&handoff_out.stderr)
    );

    let verify_out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .env_remove("AGENT_BODY_AUDIT_KEY")
        .env_remove("AGENT_BODY_AUDIT_SIGN")
        .env_remove("AGENT_BODY_AUDIT_CHAIN")
        .args(["audit", "verify", "--require-signed", "--json"])
        .output()
        .expect("run audit verify");
    assert!(
        verify_out.status.success(),
        "audit verify failed: stdout={} stderr={}",
        String::from_utf8_lossy(&verify_out.stdout),
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_json: serde_json::Value =
        serde_json::from_slice(&verify_out.stdout).expect("verify json");
    assert_eq!(verify_json["ok"], true);
    let total = verify_json["total"].as_u64().expect("total");
    let signed = verify_json["signed"].as_u64().expect("signed");
    assert!(total >= 1, "expected at least 1 audit chain entry");
    assert_eq!(signed, total, "all audit chain entries must be ed25519-signed");
}
