//! RFC 38 Wave 2 E2E 集成测试：飞书 / 钉钉 / Slack 双向审批网关。
//!
//! 覆盖全部 9 条可证伪断言：
//! 1. 三渠道出站派发（验证卡片送达且不含明文密钥）
//! 2. Feishu `url_verification` 挑战回显
//! 3. 三渠道合法回调（含 Slack `application/x-www-form-urlencoded` `payload=`）真实裁决 Core DB 审批单
//! 4. 无效签名 -> 401
//! 5. 过期时间戳 -> 401
//! 6. 重放 nonce/event_id -> 409
//! 7. 非白名单审批人 -> 403
//! 8. 自审自批 SoD 拦截 -> 403
//! 9. `/metrics` 导出 `agent_body_im_gateway_dispatch_total` 与 `agent_body_im_callback_total`

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_body::body::approval::{list_pending_approvals, request_approval, ApprovalQueueInput};
use agent_body::config::ImGatewayConfig;
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::{Storage, StorageProvider};
use agent_body::web::{WebConfig, WebServer};
use chrono::Utc;
use ext_workforce_hr_adapter::im_cards::sign_dingtalk_webhook;
use ext_workforce_hr_adapter::im_gateway::{sign_feishu_callback, sign_slack_request};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const FEISHU_SECRET: &str = "feishu-e2e-raw-secret-never-leak";
const DINGTALK_SECRET: &str = "dingtalk-e2e-raw-secret-never-leak";
const SLACK_SECRET: &str = "slack-e2e-raw-secret-never-leak";
const STATIC_TOKEN: &str = "im-e2e-admin-token";

async fn spawn_mock_webhook() -> (String, Arc<Mutex<Vec<(String, String)>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock webhook");
    let addr = listener.local_addr().expect("mock webhook addr");
    let received: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let store = received.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let store = store.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(4096);
                let mut chunk = [0u8; 2048];
                let mut header_end = None;
                loop {
                    match tokio::time::timeout(Duration::from_millis(500), stream.read(&mut chunk)).await {
                        Ok(Ok(0)) | Err(_) => break,
                        Ok(Ok(n)) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = Some(pos);
                                break;
                            }
                        }
                        Ok(Err(_)) => break,
                    }
                }
                let Some(hend) = header_end else { return };
                let head = String::from_utf8_lossy(&buf[..hend]).to_string();
                let first_line = head.lines().next().unwrap_or("").to_string();
                let content_len = head
                    .to_ascii_lowercase()
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
                    .unwrap_or(0);
                while buf.len() < hend + 4 + content_len {
                    match tokio::time::timeout(Duration::from_millis(500), stream.read(&mut chunk)).await {
                        Ok(Ok(0)) | Err(_) => break,
                        Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
                        Ok(Err(_)) => break,
                    }
                }
                let body = String::from_utf8_lossy(&buf[hend + 4..]).to_string();
                if let Ok(mut guard) = store.lock() {
                    guard.push((first_line, body));
                }
                let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"code\":0}\n";
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    (format!("http://127.0.0.1:{}/hook", addr.port()), received)
}

#[tokio::test]
async fn im_approval_gateway_full_e2e() {
    std::env::set_var("AGENT_BODY_E2E_FEISHU_SEC", FEISHU_SECRET);
    std::env::set_var("AGENT_BODY_E2E_DINGTALK_SEC", DINGTALK_SECRET);
    std::env::set_var("AGENT_BODY_E2E_SLACK_SEC", SLACK_SECRET);

    let (feishu_url, feishu_rx) = spawn_mock_webhook().await;
    let (dingtalk_url, dingtalk_rx) = spawn_mock_webhook().await;
    let (slack_url, slack_rx) = spawn_mock_webhook().await;

    let tmp = TempDir::new().expect("tempdir");
    let db_path = tmp.path().join("im_e2e.db");
    let provider = Arc::new(SqliteStorageProvider::open(&db_path).expect("sqlite open"));
    provider.init().expect("sqlite init");
    let storage = Storage::new(provider.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind web server");
    let port = listener.local_addr().expect("web addr").port();
    let base_url = format!("http://127.0.0.1:{port}");

    let im_cfg = ImGatewayConfig {
        enabled: true,
        feishu_webhook_url: feishu_url,
        feishu_secret_env: "AGENT_BODY_E2E_FEISHU_SEC".to_string(),
        dingtalk_webhook_url: dingtalk_url,
        dingtalk_secret_env: "AGENT_BODY_E2E_DINGTALK_SEC".to_string(),
        slack_webhook_url: slack_url,
        slack_signing_secret_env: "AGENT_BODY_E2E_SLACK_SEC".to_string(),
        callback_base_url: base_url.clone(),
        max_skew_secs: 300,
        dispatch_timeout_ms: 5000,
        approver_allowlist: vec!["alice-approver".to_string(), "bob-approver".to_string()],
    };

    let server = WebServer::from_storage(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token: Some(STATIC_TOKEN.to_string()),
        },
        storage.clone(),
    )
    .with_im_gateway(im_cfg);

    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::time::sleep(Duration::from_millis(80)).await;

    // 准备 4 个审批单：3 个用于三渠道正常回调，1 个用于 SoD 自审拦截
    let make_req = |action: &str, requested_by: &str| {
        request_approval(
            provider.as_ref(),
            &ApprovalQueueInput {
                action: action.to_string(),
                target: Some("prod-db".to_string()),
                requested_by: requested_by.to_string(),
                reason: format!("E2E approval for {action}"),
                payload_sha256: None,
                ttl_secs: 600,
            },
        )
        .expect("create approval")
    };
    let apr_feishu = make_req("ddl_feishu", "agent-req");
    let apr_dingtalk = make_req("ddl_dingtalk", "agent-req");
    let apr_slack = make_req("ddl_slack", "agent-req");
    let apr_sod = make_req("ddl_sod", "alice-approver");

    let client = reqwest::Client::new();

    // 1. 三渠道出站派发 + 无明文密钥泄漏校验
    for (ch, apr_id, secret, rx) in [
        ("feishu", &apr_feishu.request_id, FEISHU_SECRET, &feishu_rx),
        ("dingtalk", &apr_dingtalk.request_id, DINGTALK_SECRET, &dingtalk_rx),
        ("slack", &apr_slack.request_id, SLACK_SECRET, &slack_rx),
    ] {
        let resp = client
            .post(format!("{base_url}/api/v1/connectors/im/dispatch"))
            .bearer_auth(STATIC_TOKEN)
            .json(&json!({ "approval_id": apr_id, "channel": ch }))
            .send()
            .await
            .expect("dispatch send");
        assert_eq!(resp.status().as_u16(), 200, "dispatch {ch} status");
        let body: Value = resp.json().await.expect("dispatch json");
        let body_str = serde_json::to_string(&body).expect("serialize");
        assert!(!body_str.contains(secret), "{ch} response leaked raw secret");
        assert_eq!(body["data"]["card_sent"], json!(true));

        let received = rx.lock().expect("lock").clone();
        assert_eq!(received.len(), 1, "{ch} webhook should receive 1 request");
        assert!(!received[0].1.contains(secret), "{ch} card payload leaked raw secret");
        if ch == "dingtalk" {
            assert!(received[0].0.contains("sign="), "dingtalk URL should carry sign query");
            assert!(!received[0].0.contains(secret), "dingtalk URL leaked raw secret");
        }
    }

    // 2. Feishu url_verification 挑战回显
    let ch_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .json(&json!({ "type": "url_verification", "challenge": "feishu-challenge-99" }))
        .send()
        .await
        .expect("challenge send");
    assert_eq!(ch_resp.status().as_u16(), 200);
    let ch_json: Value = ch_resp.json().await.expect("challenge json");
    assert_eq!(ch_json["challenge"], json!("feishu-challenge-99"));

    let now_secs = Utc::now().timestamp();
    let now_ms = Utc::now().timestamp_millis();

    // 3a. Feishu 合法回调（approve）
    let feishu_cb_body = serde_json::to_vec(&json!({
        "event_id": "evt-feishu-001",
        "approval_id": apr_feishu.request_id,
        "decision": "approve",
        "actor_id": "alice-approver",
        "reason": "LGTM from Feishu"
    }))
    .expect("feishu body");
    let feishu_sig = sign_feishu_callback(now_secs, "nonce-f1", FEISHU_SECRET, &feishu_cb_body);
    let resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .header("Content-Type", "application/json")
        .header("X-Lark-Request-Timestamp", now_secs.to_string())
        .header("X-Lark-Request-Nonce", "nonce-f1")
        .header("X-Lark-Signature", &feishu_sig)
        .body(feishu_cb_body.clone())
        .send()
        .await
        .expect("feishu cb");
    assert_eq!(resp.status().as_u16(), 200, "feishu valid callback");

    // 6. 重放 nonce/event_id -> 409 Conflict
    let replay_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .header("Content-Type", "application/json")
        .header("X-Lark-Request-Timestamp", now_secs.to_string())
        .header("X-Lark-Request-Nonce", "nonce-f1")
        .header("X-Lark-Signature", &feishu_sig)
        .body(feishu_cb_body.clone())
        .send()
        .await
        .expect("feishu replay");
    assert_eq!(replay_resp.status().as_u16(), 409, "replayed event must return 409");

    // 4. 无效签名 -> 401 Unauthorized
    let bad_sig_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .header("Content-Type", "application/json")
        .header("X-Lark-Request-Timestamp", now_secs.to_string())
        .header("X-Lark-Request-Nonce", "nonce-bad")
        .header("X-Lark-Signature", "deadbeef")
        .body(feishu_cb_body)
        .send()
        .await
        .expect("bad sig");
    assert_eq!(bad_sig_resp.status().as_u16(), 401, "invalid sig must return 401");

    // 5. 过期时间戳 -> 401 Unauthorized
    let stale_ts = now_secs - 900;
    let stale_body = serde_json::to_vec(&json!({
        "event_id": "evt-feishu-stale",
        "approval_id": apr_dingtalk.request_id,
        "decision": "approve",
        "actor_id": "alice-approver"
    }))
    .expect("stale body");
    let stale_sig = sign_feishu_callback(stale_ts, "nonce-stale", FEISHU_SECRET, &stale_body);
    let stale_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .header("Content-Type", "application/json")
        .header("X-Lark-Request-Timestamp", stale_ts.to_string())
        .header("X-Lark-Request-Nonce", "nonce-stale")
        .header("X-Lark-Signature", stale_sig)
        .body(stale_body)
        .send()
        .await
        .expect("stale ts");
    assert_eq!(stale_resp.status().as_u16(), 401, "stale timestamp must return 401");

    // 3b. DingTalk 合法回调（reject）
    let ding_sign = sign_dingtalk_webhook(now_ms, DINGTALK_SECRET);
    let ding_body = serde_json::to_vec(&json!({
        "event_id": "evt-ding-001",
        "approval_id": apr_dingtalk.request_id,
        "decision": "reject",
        "actor_id": "bob-approver",
        "reason": "Need maintenance window"
    }))
    .expect("ding body");
    let ding_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/dingtalk"))
        .header("Content-Type", "application/json")
        .header("timestamp", now_ms.to_string())
        .header("sign", ding_sign)
        .body(ding_body)
        .send()
        .await
        .expect("ding cb");
    assert_eq!(ding_resp.status().as_u16(), 200, "dingtalk valid callback");

    // 3c. Slack form-urlencoded 合法回调（approve）
    let slack_payload = json!({
        "trigger_id": "trg-slack-001",
        "user": { "username": "alice-approver" },
        "actions": [{ "action_id": "approve_approval", "value": apr_slack.request_id }]
    });
    let slack_form = format!("payload={}", urlencoding::encode(&slack_payload.to_string()));
    let slack_sig = sign_slack_request(now_secs, slack_form.as_bytes(), SLACK_SECRET);
    let slack_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/slack"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("X-Slack-Request-Timestamp", now_secs.to_string())
        .header("X-Slack-Signature", slack_sig)
        .body(slack_form)
        .send()
        .await
        .expect("slack cb");
    assert_eq!(slack_resp.status().as_u16(), 200, "slack form-encoded callback");

    // 7. 非白名单审批人 -> 403 Forbidden
    let unallow_body = serde_json::to_vec(&json!({
        "event_id": "evt-unallow-001",
        "approval_id": apr_sod.request_id,
        "decision": "approve",
        "actor_id": "mallory-not-allowed"
    }))
    .expect("unallow body");
    let unallow_sig = sign_feishu_callback(now_secs, "nonce-u1", FEISHU_SECRET, &unallow_body);
    let unallow_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .header("Content-Type", "application/json")
        .header("X-Lark-Request-Timestamp", now_secs.to_string())
        .header("X-Lark-Request-Nonce", "nonce-u1")
        .header("X-Lark-Signature", unallow_sig)
        .body(unallow_body)
        .send()
        .await
        .expect("unallow cb");
    assert_eq!(unallow_resp.status().as_u16(), 403, "unallowlisted actor must return 403");

    // 8. 自审自批 SoD 拦截 -> 403 Forbidden
    let sod_body = serde_json::to_vec(&json!({
        "event_id": "evt-sod-001",
        "approval_id": apr_sod.request_id,
        "decision": "approve",
        "actor_id": "alice-approver"
    }))
    .expect("sod body");
    let sod_sig = sign_feishu_callback(now_secs, "nonce-s1", FEISHU_SECRET, &sod_body);
    let sod_resp = client
        .post(format!("{base_url}/api/v1/connectors/im/callback/feishu"))
        .header("Content-Type", "application/json")
        .header("X-Lark-Request-Timestamp", now_secs.to_string())
        .header("X-Lark-Request-Nonce", "nonce-s1")
        .header("X-Lark-Signature", sod_sig)
        .body(sod_body)
        .send()
        .await
        .expect("sod cb");
    assert_eq!(sod_resp.status().as_u16(), 403, "self-approval SoD must return 403");

    // 校验 Core DB 状态：3 条已裁决，仅 apr_sod 仍为 pending
    let pending = list_pending_approvals(provider.as_ref());
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request_id, apr_sod.request_id);

    // 9. /metrics 导出校验
    let metrics_text = client
        .get(format!("{base_url}/metrics"))
        .send()
        .await
        .expect("metrics")
        .text()
        .await
        .expect("metrics text");
    assert!(
        metrics_text.contains("agent_body_im_gateway_dispatch_total"),
        "missing agent_body_im_gateway_dispatch_total"
    );
    assert!(
        metrics_text.contains("agent_body_im_callback_total"),
        "missing agent_body_im_callback_total"
    );
}
