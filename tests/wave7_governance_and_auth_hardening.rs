//! Wave 7 A2 回归套件：企业治理与鉴权加固
//! - P0-1: `saga_compensate` 真实执行与 Fail-Closed
//! - P0-5: 审批 SoD 与带外令牌反 Agent 冒充 / CLI & REST 强校验
//! - G1-P1a: PostgreSQL 连接串脱敏与默认 5s 连接超时
//! - G1-P1b: IM 网关白名单先于防重放缓存（防投毒）
//! - G1-P1c: REST API 严格要求 `Bearer ` 前缀

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_body::body::approval::{
    decide_approval, issue_approval_token_bound, request_approval,
    validate_human_approver_identity, ApprovalBindOptions, ApprovalQueueInput,
    ApprovalRequestStatus,
};
use agent_body::config::ImGatewayConfig;
use agent_body::ecosystem::saga_lifecycle::{
    begin_saga, execute_registered_saga_compensation, get_saga, record_savepoint, SagaState,
    SagaStepStatus, TELEMETRY_KIND_SAGA_LIFECYCLE,
};
use agent_body::hooks::telemetry_sink::load_recent_hook_telemetry_events;
use agent_body::storage::pg_provider::{redact_postgres_dsn, PgStorageProvider};
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, StatusCode};
use agent_body::web::im_gateway::handle_im_callback;
use agent_body::web::server::{WebConfig, WebServer};
use chrono::Utc;
use ext_workforce_hr_adapter::im_gateway::{sign_feishu_callback, GatewayChannel};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn isolated_cli_env() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let data_dir = home.join(".agent-body");
    let runtime_tmp = tmp.path().join("runtime_tmp");
    std::fs::create_dir_all(&data_dir).expect("mkdir data_dir");
    std::fs::create_dir_all(&runtime_tmp).expect("mkdir runtime_tmp");
    let db = data_dir.join("agent_body.db");
    let cfg = data_dir.join("config.toml");
    let cfg_text = format!(
        "db_path = \"{}\"\n\n[workspace]\ntemp_dir = \"{}\"\n",
        db.display(),
        runtime_tmp.display()
    );
    std::fs::write(&cfg, &cfg_text).expect("write config.toml");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    let init = std::process::Command::new(bin)
        .env("HOME", &home)
        .env("AGENT_BODY_CONFIG", &cfg)
        .env("AGENT_BODY_DB_PATH", &db)
        .env("TMPDIR", &runtime_tmp)
        .args(["--config", &cfg.to_string_lossy(), "init", "--profile", "core"])
        .output()
        .expect("init cli");
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    std::fs::write(&cfg, &cfg_text).expect("restore config.toml");
    (tmp, home, cfg, db)
}

fn run_cli(
    home: &std::path::Path,
    cfg: &std::path::Path,
    db: &std::path::Path,
    extra_env: &[(&str, &str)],
    args: &[&str],
) -> std::process::Output {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_agent-body"));
    cmd.env("HOME", home)
        .env("AGENT_BODY_CONFIG", cfg)
        .env("AGENT_BODY_DB_PATH", db)
        .env_remove("AGENT_BODY_SESSION_ID")
        .env_remove("AGENT_BODY_CALLER_KIND")
        .args(args);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.output().expect("run agent-body")
}

async fn send_raw_http(port: u16, raw: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect web");
    stream.write_all(raw.as_bytes()).await.expect("write req");
    stream.shutdown().await.expect("shutdown write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read resp");
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, text)
}

async fn spawn_test_web(storage: Storage, token: &str) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("local_addr").port();
    let cfg = WebConfig {
        host: "127.0.0.1".to_string(),
        port,
        auth_token: Some(token.to_string()),
    };
    let server = WebServer::from_storage(cfg, storage);
    let handle = tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    (port, handle)
}

#[test]
fn p0_1_saga_compensate_fail_closed_and_real_command_exec() {
    let storage = Storage::open_in_memory().expect("open db");

    // 1. Empty undo_command & unregistered compensator MUST fail closed
    let saga_unbound = begin_saga(&storage, "s-unbound", "tx-unbound", "test").expect("begin");
    let sp = record_savepoint(
        &storage,
        &saga_unbound.saga_id,
        "s-unbound",
        "no-op-step",
        "unregistered-handler",
        vec![],
        "test",
    )
    .expect("savepoint");
    let err = execute_registered_saga_compensation(&storage, &saga_unbound.saga_id, "cli")
        .expect_err("unbound saga step must fail closed");
    assert!(
        err.to_string().contains("aborted") || err.to_string().contains("失败"),
        "unexpected err: {err}"
    );
    let reloaded = get_saga(&storage, &saga_unbound.saga_id).expect("reloaded");
    assert_eq!(reloaded.state, SagaState::Aborted);
    assert_eq!(reloaded.steps[0].step_id, sp.step_id);
    assert_eq!(reloaded.steps[0].status, SagaStepStatus::Failed);
    let tel = load_recent_hook_telemetry_events(
        &storage,
        Some(TELEMETRY_KIND_SAGA_LIFECYCLE),
        None,
        50,
    );
    assert!(tel.iter().any(|e| e.event.action_kind == "compensate_step" && e.event.outcome == "failed"));
    assert!(tel.iter().any(|e| e.event.action_kind == "saga_close" && e.event.outcome == "aborted"));
    assert!(!tel.iter().any(|e| e.event.action_kind == "saga_close" && e.event.outcome == "compensated"));

    // 2. Command rejected by shell_guard (destructive & write_targets) MUST fail closed
    let saga_guard = begin_saga(&storage, "s-guard", "tx-guard", "test").expect("begin");
    record_savepoint(
        &storage,
        &saga_guard.saga_id,
        "s-guard",
        "rm-root",
        "cmd",
        vec!["rm".to_string(), "-rf".to_string(), "/".to_string()],
        "test",
    )
    .expect("savepoint");
    assert!(execute_registered_saga_compensation(&storage, &saga_guard.saga_id, "cli").is_err());
    assert_eq!(get_saga(&storage, &saga_guard.saga_id).expect("reloaded").state, SagaState::Aborted);

    // 3. Real command with non-zero exit code fails closed (portable across Linux / macOS)
    let false_cmd = if std::path::Path::new("/usr/bin/false").exists() {
        "/usr/bin/false"
    } else if std::path::Path::new("/bin/false").exists() {
        "/bin/false"
    } else {
        "false"
    };
    let saga_nz = begin_saga(&storage, "s-nz", "tx-nz", "test").expect("begin");
    record_savepoint(
        &storage,
        &saga_nz.saga_id,
        "s-nz",
        "failing-cmd",
        "cmd",
        vec![false_cmd.to_string()],
        "test",
    )
    .expect("savepoint");
    assert!(execute_registered_saga_compensation(&storage, &saga_nz.saga_id, "cli").is_err());
    assert_eq!(get_saga(&storage, &saga_nz.saga_id).expect("reloaded").state, SagaState::Aborted);

    // 4. Real non-guarded command exiting 0 marks Compensated (macOS has /usr/bin/true, not /bin/true)
    let true_cmd = if std::path::Path::new("/usr/bin/true").exists() {
        "/usr/bin/true"
    } else if std::path::Path::new("/bin/true").exists() {
        "/bin/true"
    } else {
        "true"
    };
    let saga_ok = begin_saga(&storage, "s-ok", "tx-ok", "test").expect("begin");
    record_savepoint(
        &storage,
        &saga_ok.saga_id,
        "s-ok",
        "ok-cmd",
        "cmd",
        vec![true_cmd.to_string()],
        "test",
    )
    .expect("savepoint");
    let done = execute_registered_saga_compensation(&storage, &saga_ok.saga_id, "cli")
        .expect("real true command succeeds");
    assert_eq!(done.state, SagaState::Compensated);
    assert_eq!(done.steps[0].status, SagaStepStatus::Compensated);
}

#[test]
fn p0_5_validate_human_approver_identity_and_token_kernel_guards() {
    for bad in [
        "",
        "   ",
        "agent",
        "AGENT",
        "cli-agent",
        "mcp-agent",
        "agent-2",
        "ops-agent",
        "claude-agent",
        "claude-code",
        "gemini-1",
        "codex-worker",
        "bot-1",
        "helper-bot",
        "mcp-foo",
        "subagent-x",
        "system",
        "anonymous",
        "unknown",
    ] {
        assert!(
            validate_human_approver_identity(bad, None, None).is_err(),
            "expected '{bad}' to be rejected"
        );
    }

    assert!(validate_human_approver_identity("alice@corp.com", Some("Alice@Corp.com"), None).is_err());
    assert!(validate_human_approver_identity("sec-lead", None, Some("sec-lead")).is_err());

    for good in ["sec-lead", "sec-lead-2", "alice@corp.com", "cli-operator"] {
        assert!(
            validate_human_approver_identity(good, Some("worker-1"), Some("worker-1")).is_ok(),
            "expected '{good}' to be allowed"
        );
    }

    let storage = Storage::open_in_memory().expect("open db");
    let bind = ApprovalBindOptions::default().with_bound_agent("worker-1");
    assert!(issue_approval_token_bound(storage.provider().as_ref(), "env_gc", None, "agent-2", 60, &bind).is_err());
    assert!(issue_approval_token_bound(storage.provider().as_ref(), "env_gc", None, "worker-1", 60, &bind).is_err());
    assert!(issue_approval_token_bound(storage.provider().as_ref(), "env_gc", None, "sec-lead", 60, &bind).is_ok());

    let req = request_approval(
        storage.provider().as_ref(),
        &ApprovalQueueInput {
            action: "deploy.prod".to_string(),
            target: Some("svc-a".to_string()),
            requested_by: "worker-1".to_string(),
            reason: "test".to_string(),
            payload_sha256: None,
            ttl_secs: 300,
        },
    )
    .expect("req");
    assert!(decide_approval(
        storage.provider().as_ref(),
        &req.request_id,
        ApprovalRequestStatus::Approved,
        "agent-2",
        None
    )
    .is_err());
    let ok = decide_approval(
        storage.provider().as_ref(),
        &req.request_id,
        ApprovalRequestStatus::Approved,
        "sec-lead",
        Some("lgtm"),
    )
    .expect("human approve");
    assert_eq!(ok.status, ApprovalRequestStatus::Approved);
}

#[test]
fn p0_5_cli_blocks_agent_env_and_agent_actors() {
    let (_tmp, home, cfg, db) = isolated_cli_env();
    let cfg_s = cfg.to_string_lossy().to_string();

    let req_out = run_cli(
        &home,
        &cfg,
        &db,
        &[],
        &[
            "--config",
            &cfg_s,
            "body",
            "approval-request",
            "--action",
            "deploy.prod",
            "--requested-by",
            "worker-x",
            "--reason",
            "test",
            "--json",
        ],
    );
    assert!(req_out.status.success());
    let req_id = serde_json::from_slice::<Value>(&req_out.stdout)
        .expect("json")["request_id"]
        .as_str()
        .expect("id")
        .to_string();

    // approval-decide blocked under AGENT_BODY_SESSION_ID / AGENT_BODY_CALLER_KIND=agent
    let by_sess = run_cli(
        &home,
        &cfg,
        &db,
        &[("AGENT_BODY_SESSION_ID", "sess-123")],
        &[
            "--config",
            &cfg_s,
            "body",
            "approval-decide",
            "--request-id",
            &req_id,
            "--decision",
            "approved",
            "--decided-by",
            "sec-lead",
        ],
    );
    assert!(!by_sess.status.success());

    let by_kind = run_cli(
        &home,
        &cfg,
        &db,
        &[("AGENT_BODY_CALLER_KIND", "Agent")],
        &[
            "--config",
            &cfg_s,
            "body",
            "approval-decide",
            "--request-id",
            &req_id,
            "--decision",
            "approved",
            "--decided-by",
            "sec-lead",
        ],
    );
    assert!(!by_kind.status.success());

    // body approve blocked under AGENT_BODY_CALLER_KIND=agent
    let tok_blocked = run_cli(
        &home,
        &cfg,
        &db,
        &[("AGENT_BODY_CALLER_KIND", "agent")],
        &[
            "--config",
            &cfg_s,
            "body",
            "approve",
            "--action",
            "env_gc",
            "--issued-by",
            "sec-lead",
        ],
    );
    assert!(!tok_blocked.status.success());

    // approval-decide rejects agent-2 even outside agent env
    let bad_actor = run_cli(
        &home,
        &cfg,
        &db,
        &[],
        &[
            "--config",
            &cfg_s,
            "body",
            "approval-decide",
            "--request-id",
            &req_id,
            "--decision",
            "approved",
            "--decided-by",
            "agent-2",
        ],
    );
    assert!(!bad_actor.status.success());

    // sec-lead succeeds outside agent env
    let good = run_cli(
        &home,
        &cfg,
        &db,
        &[],
        &[
            "--config",
            &cfg_s,
            "body",
            "approval-decide",
            "--request-id",
            &req_id,
            "--decision",
            "approved",
            "--decided-by",
            "sec-lead",
            "--json",
        ],
    );
    assert!(good.status.success(), "stderr={}", String::from_utf8_lossy(&good.stderr));
}

#[tokio::test]
async fn p0_5_rest_decide_rejects_missing_actor_agent_headers_and_agent_name() {
    let storage = Storage::open_in_memory().expect("open db");
    let req = request_approval(
        storage.provider().as_ref(),
        &ApprovalQueueInput {
            action: "deploy.prod".to_string(),
            target: Some("svc-api".to_string()),
            requested_by: "worker-a".to_string(),
            reason: "rest test".to_string(),
            payload_sha256: None,
            ttl_secs: 300,
        },
    )
    .expect("req");

    let token = "rest-secret-token";
    let approver_tok = "separate-approver-token";
    let (port, handle) = spawn_test_web(storage.clone(), token).await;

    // 1. Default-deny in static --auth-token mode when AGENT_BODY_APPROVER_TOKEN is unset and OIDC disabled
    let default_deny_body = json!({
        "request_id": req.request_id,
        "decision": "approved",
        "decided_by": "sec-lead"
    })
    .to_string();
    let default_deny_raw = format!(
        "POST /api/v1/body/approvals/decide HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{default_deny_body}",
        default_deny_body.len()
    );
    let deny_req = HttpRequest::parse(default_deny_raw.as_bytes()).expect("parse");
    let deny_resp = agent_body::web::parity_api::enterprise_endpoints::handle_body_approvals_decide_with_approver_token(
        &deny_req,
        Arc::clone(storage.provider()),
        &Some(token.to_string()),
        None,
        false,
        None,
    );
    assert_eq!(deny_resp.status, StatusCode::FORBIDDEN);

    let cases = vec![
        (
            json!({ "request_id": req.request_id, "decision": "approved" }).to_string(),
            format!("X-Agent-Body-Approver-Token: {approver_tok}\r\n"),
            400u16,
            "missing decided_by",
        ),
        (
            json!({ "request_id": req.request_id, "decision": "approved", "decided_by": "agent-2" }).to_string(),
            format!("X-Agent-Body-Approver-Token: {approver_tok}\r\n"),
            400u16,
            "agent-2 actor",
        ),
        (
            json!({ "request_id": req.request_id, "decision": "approved", "decided_by": "sec-lead" }).to_string(),
            "X-Agent-Body-Session: sess-abc\r\n".to_string(),
            403u16,
            "X-Agent-Body-Session header",
        ),
        (
            json!({ "request_id": req.request_id, "decision": "approved", "decided_by": "sec-lead" }).to_string(),
            "X-Agent-Caller: agent\r\n".to_string(),
            403u16,
            "X-Agent-Caller header",
        ),
        (
            json!({ "request_id": req.request_id, "decision": "approved", "decided_by": "sec-lead" }).to_string(),
            "X-Agent-Body-Approver-Token: wrong-approver\r\n".to_string(),
            403u16,
            "wrong approver token",
        ),
    ];

    for (body, extra_hdr, expected, label) in cases {
        let raw = format!(
            "POST /api/v1/body/approvals/decide HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n{extra_hdr}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let parsed = HttpRequest::parse(raw.as_bytes()).expect("parse case");
        let resp = agent_body::web::parity_api::enterprise_endpoints::handle_body_approvals_decide_with_approver_token(
            &parsed,
            Arc::clone(storage.provider()),
            &Some(token.to_string()),
            None,
            false,
            Some(approver_tok),
        );
        assert_eq!(resp.status.0, expected, "{label}: {}", String::from_utf8_lossy(&resp.body));
    }

    // Also verify live HTTP server defaults to 403 without AGENT_BODY_APPROVER_TOKEN
    let (code, text) = send_raw_http(port, &default_deny_raw).await;
    assert_eq!(code, 403, "live server must deny static token approval without approver token: {text}");

    // Valid human actor with matching separate approver token succeeds
    let ok_body = json!({
        "request_id": req.request_id,
        "decision": "approved",
        "decided_by": "sec-lead"
    })
    .to_string();
    let ok_raw = format!(
        "POST /api/v1/body/approvals/decide HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nX-Agent-Body-Approver-Token: {approver_tok}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ok_body}",
        ok_body.len()
    );
    let ok_req = HttpRequest::parse(ok_raw.as_bytes()).expect("parse ok");
    let ok_resp = agent_body::web::parity_api::enterprise_endpoints::handle_body_approvals_decide_with_approver_token(
        &ok_req,
        Arc::clone(storage.provider()),
        &Some(token.to_string()),
        None,
        false,
        Some(approver_tok),
    );
    assert_eq!(ok_resp.status, StatusCode::OK, "valid approve failed: {}", String::from_utf8_lossy(&ok_resp.body));
    handle.abort();
}

#[test]
fn p0_5_rest_decide_rejects_static_token_when_oidc_enabled() {
    let storage = Storage::open_in_memory().expect("open db");
    let req = request_approval(
        storage.provider().as_ref(),
        &ApprovalQueueInput {
            action: "deploy.prod".to_string(),
            target: Some("svc-oidc".to_string()),
            requested_by: "worker-a".to_string(),
            reason: "oidc guard".to_string(),
            payload_sha256: None,
            ttl_secs: 300,
        },
    )
    .expect("req");
    let body = json!({
        "request_id": req.request_id,
        "decision": "approved",
        "decided_by": "sec-lead"
    })
    .to_string();
    let raw = format!(
        "POST /api/v1/body/approvals/decide HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer static-tok\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let http_req = HttpRequest::parse(raw.as_bytes()).expect("parse http");
    let resp = agent_body::web::parity_api::handle_body_approvals_decide(
        &http_req,
        Arc::clone(storage.provider()),
        &Some("static-tok".to_string()),
        None,
        true,
    );
    assert_eq!(resp.status, StatusCode::FORBIDDEN);
}

#[test]
fn g1_p1a_pg_dsn_redaction_and_fast_failure() {
    let uri = "postgres://u:SuperSecret99@127.0.0.1:5432/db?sslmode=disable&password=qssecret&passfile=/tmp/p";
    let masked = redact_postgres_dsn(uri);
    assert!(!masked.contains("SuperSecret99"), "uri pw leaked: {masked}");
    assert!(!masked.contains("qssecret"), "query pw leaked: {masked}");
    assert!(!masked.contains("/tmp/p"), "passfile leaked: {masked}");
    assert!(masked.contains("postgres://u:***@127.0.0.1:5432/db"));

    let kv = "host=127.0.0.1 user=pg password='my secret pw' dbname=app";
    let masked_kv = redact_postgres_dsn(kv);
    assert!(!masked_kv.contains("my secret pw"), "kv pw leaked: {masked_kv}");
    assert!(masked_kv.contains("password=***"));

    let kv_bare = "host=127.0.0.1 password=baresecret dbname=app";
    let masked_bare = redact_postgres_dsn(kv_bare);
    assert!(!masked_bare.contains("baresecret"), "bare kv pw leaked: {masked_bare}");

    let t0 = Instant::now();
    let err = match PgStorageProvider::connect("postgres://u:SuperSecret99@127.0.0.1:1/db") {
        Ok(_) => panic!("connect to closed port must fail"),
        Err(e) => e,
    };
    let elapsed = t0.elapsed();
    let msg = format!("{err:#}");
    assert!(!msg.contains("SuperSecret99"), "password leaked in error: {msg}");
    assert!(elapsed < Duration::from_secs(6), "connect took too long: {elapsed:?}");
}

#[test]
fn g1_p1b_im_gateway_allowlist_checked_before_replay_cache() {
    let env_key = "WAVE7_TEST_FEISHU_SECRET";
    let secret = "feishu-signing-secret-w7";
    std::env::set_var(env_key, secret);

    let storage = Storage::open_in_memory().expect("open db");
    let appr = request_approval(
        storage.provider().as_ref(),
        &ApprovalQueueInput {
            action: "deploy.prod".to_string(),
            target: Some("svc-im".to_string()),
            requested_by: "worker-im".to_string(),
            reason: "replay test".to_string(),
            payload_sha256: None,
            ttl_secs: 300,
        },
    )
    .expect("req");

    let cfg = ImGatewayConfig {
        enabled: true,
        feishu_secret_env: env_key.to_string(),
        approver_allowlist: vec!["sec-lead".to_string()],
        max_skew_secs: 300,
        ..ImGatewayConfig::default()
    };

    let now = Utc::now().timestamp();
    let event_id = format!("ev-w7-{}", uuid::Uuid::new_v4().simple());
    let nonce = "nonce-w7";

    let build_req = |actor: &str| {
        let body = json!({
            "event_id": event_id,
            "approval_id": appr.request_id,
            "decision": "approve",
            "actor_id": actor
        })
        .to_string();
        let sig = sign_feishu_callback(now, nonce, secret, body.as_bytes());
        let raw = format!(
            "POST /api/v1/connectors/im/callback/feishu HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nX-Lark-Request-Timestamp: {now}\r\nX-Lark-Request-Nonce: {nonce}\r\nX-Lark-Signature: {sig}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        HttpRequest::parse(raw.as_bytes()).expect("parse im req")
    };

    // 1. Unauthorized group member click -> 403 WITHOUT polluting replay cache
    let unauth_resp = handle_im_callback(
        &build_req("mallory"),
        storage.provider().as_ref(),
        &cfg,
        GatewayChannel::Feishu,
    );
    assert_eq!(unauth_resp.status, StatusCode::FORBIDDEN);

    // 2. Authorized approver with identical event_id -> 200 OK (NOT 409)
    let auth_resp = handle_im_callback(
        &build_req("sec-lead"),
        storage.provider().as_ref(),
        &cfg,
        GatewayChannel::Feishu,
    );
    assert_eq!(
        auth_resp.status,
        StatusCode::OK,
        "body={}",
        String::from_utf8_lossy(&auth_resp.body)
    );

    // 3. Replayed authorized callback -> 409 Conflict
    let replay_resp = handle_im_callback(
        &build_req("sec-lead"),
        storage.provider().as_ref(),
        &cfg,
        GatewayChannel::Feishu,
    );
    assert_eq!(replay_resp.status.0, 409);

    std::env::remove_var(env_key);
}

#[tokio::test]
async fn g1_p1c_rest_api_requires_strict_bearer_prefix() {
    let storage = Storage::open_in_memory().expect("open db");
    let token = "strict-bearer-secret";
    let (port, handle) = spawn_test_web(storage, token).await;
    let body = json!({
        "action": "deploy.prod",
        "requested_by": "worker-b",
        "reason": "bearer check"
    })
    .to_string();

    let bare_raw = format!(
        "POST /api/v1/body/approvals/request HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let (code, _) = send_raw_http(port, &bare_raw).await;
    assert_eq!(code, 401, "bare token must return 401");

    let wrong_scheme = format!(
        "POST /api/v1/body/approvals/request HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Token {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let (code, _) = send_raw_http(port, &wrong_scheme).await;
    assert_eq!(code, 401, "wrong scheme must return 401");

    let bearer_raw = format!(
        "POST /api/v1/body/approvals/request HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let (code, text) = send_raw_http(port, &bearer_raw).await;
    assert_eq!(code, 200, "Bearer token must succeed: {text}");

    let lower_bearer_raw = format!(
        "POST /api/v1/body/approvals/request HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let (code, text) = send_raw_http(port, &lower_bearer_raw).await;
    assert_eq!(code, 200, "case-insensitive bearer scheme must succeed: {text}");

    handle.abort();
}
