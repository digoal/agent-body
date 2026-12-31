//! RFC 38 Wave 1 E2E: External OIDC/SSO (EdDSA JWKS, HS256, Introspection/UserInfo + TTL cache,
//! RBAC, cryptographic SoD `decided_by` binding, self-approval rejection, claim validation & `/metrics`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_body::config::OidcConfig;
use agent_body::storage::{SqliteStorageProvider, Storage, StorageProvider};
use agent_body::web::oidc::{base64url_encode, hmac_sha256_bytes};
use agent_body::web::{WebConfig, WebServer};
use chrono::Utc;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const HS256_ENV_KEY: &str = "AGENT_BODY_TEST_OIDC_HS256_SECRET";
const HS256_SECRET: &str = "rfc38-wave1-hs256-test-secret-0123456789";
const TEST_ISSUER: &str = "https://idp.rfc38.local";
const TEST_AUDIENCE: &str = "agent-body-api";

struct MockIdpState {
    jwks_json: String,
    jwks_hits: AtomicUsize,
    introspect_hits: AtomicUsize,
    userinfo_hits: AtomicUsize,
}

async fn spawn_mock_idp(state: Arc<MockIdpState>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind idp");
    let addr = listener.local_addr().expect("idp addr");
    let base_url = format!("http://{addr}");

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let st = state.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let parts: Vec<&str> = first_line.split_whitespace().collect();
                let method = parts.first().copied().unwrap_or("");
                let path = parts.get(1).copied().unwrap_or("");

                let body_str = req.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");

                let (status, resp_body) = if method == "GET" && path == "/jwks.json" {
                    st.jwks_hits.fetch_add(1, Ordering::Relaxed);
                    ("200 OK", st.jwks_json.clone())
                } else if method == "POST" && path == "/introspect" {
                    st.introspect_hits.fetch_add(1, Ordering::Relaxed);
                    if body_str.contains("opaque-active-approver") {
                        let exp = Utc::now().timestamp() + 300;
                        (
                            "200 OK",
                            json!({
                                "active": true,
                                "sub": "u-introspect-1",
                                "email": "introspect-approver@example.com",
                                "iss": TEST_ISSUER,
                                "aud": TEST_AUDIENCE,
                                "exp": exp,
                                "groups": ["sec-approvers"]
                            })
                            .to_string(),
                        )
                    } else {
                        ("200 OK", json!({ "active": false }).to_string())
                    }
                } else if method == "GET" && path == "/userinfo" {
                    st.userinfo_hits.fetch_add(1, Ordering::Relaxed);
                    if req.contains("Bearer opaque-userinfo-viewer") {
                        (
                            "200 OK",
                            json!({
                                "sub": "u-userinfo-1",
                                "email": "userinfo-viewer@example.com",
                                "groups": ["readonly"]
                            })
                            .to_string(),
                        )
                    } else {
                        ("401 Unauthorized", json!({ "error": "invalid_token" }).to_string())
                    }
                } else {
                    ("404 Not Found", json!({ "error": "not_found" }).to_string())
                };

                let http_resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(http_resp.as_bytes()).await;
            });
        }
    });

    base_url
}

fn sign_eddsa_jwt(key: &SigningKey, kid: &str, claims: &Value) -> String {
    let header = json!({ "alg": "EdDSA", "typ": "JWT", "kid": kid });
    let h = base64url_encode(header.to_string().as_bytes());
    let p = base64url_encode(claims.to_string().as_bytes());
    let signing_input = format!("{h}.{p}");
    let sig = key.sign(signing_input.as_bytes());
    let s = base64url_encode(&sig.to_bytes());
    format!("{signing_input}.{s}")
}

fn sign_hs256_jwt(secret: &str, claims: &Value) -> String {
    let header = json!({ "alg": "HS256", "typ": "JWT" });
    let h = base64url_encode(header.to_string().as_bytes());
    let p = base64url_encode(claims.to_string().as_bytes());
    let signing_input = format!("{h}.{p}");
    let mac = hmac_sha256_bytes(secret.as_bytes(), signing_input.as_bytes());
    let s = base64url_encode(&mac);
    format!("{signing_input}.{s}")
}

async fn spawn_web_server(oidc: OidcConfig, auth_token: Option<String>) -> (String, tempfile::TempDir) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("oidc_test.db");
    let provider = Arc::new(SqliteStorageProvider::open(&db_path).expect("open sqlite"));
    provider.init().expect("init sqlite");
    let storage = Storage::new(provider);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind web");
    let port = listener.local_addr().expect("web addr").port();
    let base_url = format!("http://127.0.0.1:{port}");

    let server = WebServer::from_storage(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token,
        },
        storage,
    )
    .with_oidc(oidc);

    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });

    tokio::time::sleep(Duration::from_millis(80)).await;
    (base_url, tmp)
}

async fn create_approval(client: &reqwest::Client, base_url: &str, token: &str, requested_by: &str) -> String {
    let resp = client
        .post(format!("{base_url}/api/v1/body/approvals/request"))
        .bearer_auth(token)
        .json(&json!({
            "action": "deploy_prod",
            "target": "svc-payment",
            "requested_by": requested_by,
            "reason": "rfc38 e2e test",
            "ttl_secs": 300
        }))
        .send()
        .await
        .expect("create approval");
    assert_eq!(resp.status(), 200, "create approval should succeed");
    let body: Value = resp.json().await.expect("json");
    body["data"]["request_id"]
        .as_str()
        .expect("request_id")
        .to_string()
}

#[tokio::test]
async fn oidc_sso_eddsa_hs256_introspection_userinfo_rbac_sod_and_claims() {
    std::env::set_var(HS256_ENV_KEY, HS256_SECRET);

    let signing_key = SigningKey::from_bytes(&[7u8; 32]);
    let verifying_key = signing_key.verifying_key();
    let kid = "ed-key-1";
    let jwks_json = json!({
        "keys": [{
            "kty": "OKP",
            "crv": "Ed25519",
            "kid": kid,
            "x": base64url_encode(verifying_key.as_bytes()),
        }]
    })
    .to_string();

    let idp_state = Arc::new(MockIdpState {
        jwks_json,
        jwks_hits: AtomicUsize::new(0),
        introspect_hits: AtomicUsize::new(0),
        userinfo_hits: AtomicUsize::new(0),
    });
    let idp_url = spawn_mock_idp(idp_state.clone()).await;

    let oidc_cfg = OidcConfig {
        enabled: true,
        issuer: TEST_ISSUER.to_string(),
        audience: TEST_AUDIENCE.to_string(),
        jwks_uri: format!("{idp_url}/jwks.json"),
        hs256_secret_env: HS256_ENV_KEY.to_string(),
        introspection_endpoint: format!("{idp_url}/introspect"),
        userinfo_endpoint: format!("{idp_url}/userinfo"),
        client_id: "agent-body".to_string(),
        client_secret_env: String::new(),
        role_claim: "groups".to_string(),
        admin_groups: vec!["platform-admins".to_string()],
        approver_groups: vec!["sec-approvers".to_string()],
        operator_groups: vec!["ops-team".to_string()],
        cache_ttl_secs: 60,
        clock_skew_secs: 30,
        allow_static_token_fallback: false,
    };
    let (web_url, _tmp) = spawn_web_server(oidc_cfg, Some("static-should-not-bypass".to_string())).await;
    let client = reqwest::Client::new();
    let now = Utc::now().timestamp();

    // 0. Unauthenticated & disabled static fallback -> 401
    let r0 = client
        .get(format!("{web_url}/api/v1/auth/whoami"))
        .send()
        .await
        .expect("whoami unauth");
    assert_eq!(r0.status(), 401);

    let r0b = client
        .get(format!("{web_url}/api/v1/auth/whoami"))
        .bearer_auth("static-should-not-bypass")
        .send()
        .await
        .expect("whoami static rejected");
    assert_eq!(r0b.status(), 401, "static fallback is disabled");

    // 1. EdDSA JWT verified via JWKS + GET /api/v1/auth/whoami
    let ed_approver = sign_eddsa_jwt(
        &signing_key,
        kid,
        &json!({
            "sub": "u-ed-1",
            "email": "alice@example.com",
            "iss": TEST_ISSUER,
            "aud": [TEST_AUDIENCE, "other"],
            "exp": now + 300,
            "groups": ["sec-approvers"]
        }),
    );
    let r1 = client
        .get(format!("{web_url}/api/v1/auth/whoami"))
        .bearer_auth(&ed_approver)
        .send()
        .await
        .expect("whoami eddsa");
    assert_eq!(r1.status(), 200);
    let j1: Value = r1.json().await.expect("whoami json");
    assert_eq!(j1["data"]["method"], "eddsa");
    assert_eq!(j1["data"]["role"], "approver");
    assert_eq!(j1["data"]["effective_actor"], "alice@example.com");

    // 2. HS256 JWT + RBAC enforcement (Viewer/Operator -> 403, Approver/Admin -> 200)
    let hs_viewer = sign_hs256_jwt(
        HS256_SECRET,
        &json!({
            "sub": "u-viewer",
            "email": "viewer@example.com",
            "iss": TEST_ISSUER,
            "aud": TEST_AUDIENCE,
            "exp": now + 300,
            "groups": ["random-group"]
        }),
    );
    let hs_operator = sign_hs256_jwt(
        HS256_SECRET,
        &json!({
            "sub": "u-ops",
            "email": "ops@example.com",
            "iss": TEST_ISSUER,
            "aud": TEST_AUDIENCE,
            "exp": now + 300,
            "groups": ["ops-team"]
        }),
    );
    let hs_admin = sign_hs256_jwt(
        HS256_SECRET,
        &json!({
            "sub": "u-admin",
            "email": "admin@example.com",
            "iss": TEST_ISSUER,
            "aud": TEST_AUDIENCE,
            "exp": now + 300,
            "groups": ["platform-admins"]
        }),
    );

    let req_id_1 = create_approval(&client, &web_url, &ed_approver, "dev@example.com").await;

    for tok in [&hs_viewer, &hs_operator] {
        let resp = client
            .post(format!("{web_url}/api/v1/body/approvals/decide"))
            .bearer_auth(tok)
            .json(&json!({ "request_id": req_id_1, "decision": "approve" }))
            .send()
            .await
            .expect("decide low role");
        assert_eq!(resp.status(), 403, "viewer/operator must get 403 on decide");
    }

    let ok_decide = client
        .post(format!("{web_url}/api/v1/body/approvals/decide"))
        .bearer_auth(&hs_admin)
        .json(&json!({ "request_id": req_id_1, "decision": "approve", "note": "ok" }))
        .send()
        .await
        .expect("decide admin");
    assert_eq!(ok_decide.status(), 200);
    let ok_json: Value = ok_decide.json().await.expect("decide json");
    assert_eq!(ok_json["data"]["decided_by"], "admin@example.com");

    // 3. Opaque token via RFC 7662 Introspection + TTL cache (second call hits cache -> delta == 1)
    let introspect_before = idp_state.introspect_hits.load(Ordering::Relaxed);
    let ri1 = client
        .get(format!("{web_url}/api/v1/auth/whoami"))
        .bearer_auth("opaque-active-approver")
        .send()
        .await
        .expect("introspect 1");
    assert_eq!(ri1.status(), 200);
    let ji1: Value = ri1.json().await.expect("introspect json");
    assert_eq!(ji1["data"]["method"], "introspection");
    assert_eq!(ji1["data"]["role"], "approver");

    let ri2 = client
        .get(format!("{web_url}/api/v1/auth/whoami"))
        .bearer_auth("opaque-active-approver")
        .send()
        .await
        .expect("introspect 2");
    assert_eq!(ri2.status(), 200);
    assert_eq!(
        idp_state.introspect_hits.load(Ordering::Relaxed) - introspect_before,
        1,
        "second opaque token lookup must hit TTL cache"
    );

    // 3b. UserInfo endpoint verification (separate verifier with only userinfo_endpoint configured)
    let userinfo_oidc = OidcConfig {
        enabled: true,
        userinfo_endpoint: format!("{idp_url}/userinfo"),
        cache_ttl_secs: 60,
        ..OidcConfig::default()
    };
    let (ui_url, _ui_tmp) = spawn_web_server(userinfo_oidc, None).await;
    let ru1 = client
        .get(format!("{ui_url}/api/v1/auth/whoami"))
        .bearer_auth("opaque-userinfo-viewer")
        .send()
        .await
        .expect("userinfo 1");
    assert_eq!(ru1.status(), 200);
    let ju1: Value = ru1.json().await.expect("userinfo json");
    assert_eq!(ju1["data"]["method"], "userinfo");
    assert_eq!(ju1["data"]["effective_actor"], "userinfo-viewer@example.com");

    let ru2 = client
        .get(format!("{ui_url}/api/v1/auth/whoami"))
        .bearer_auth("opaque-userinfo-viewer")
        .send()
        .await
        .expect("userinfo 2");
    assert_eq!(ru2.status(), 200);
    assert_eq!(
        idp_state.userinfo_hits.load(Ordering::Relaxed),
        1,
        "second userinfo lookup must hit TTL cache"
    );

    // 4. Spoofed decided_by -> 403 + spoof_blocked counter visible on /metrics
    let req_id_2 = create_approval(&client, &web_url, &ed_approver, "dev2@example.com").await;
    let spoof_resp = client
        .post(format!("{web_url}/api/v1/body/approvals/decide"))
        .bearer_auth(&ed_approver)
        .json(&json!({
            "request_id": req_id_2,
            "decision": "approve",
            "decided_by": "boss@example.com"
        }))
        .send()
        .await
        .expect("spoof decide");
    assert_eq!(spoof_resp.status(), 403);

    let metrics_text = client
        .get(format!("{web_url}/metrics"))
        .send()
        .await
        .expect("metrics")
        .text()
        .await
        .expect("metrics text");
    assert!(
        metrics_text.contains("# TYPE agent_body_oidc_auth_total counter"),
        "missing OIDC counter TYPE line"
    );
    assert!(
        metrics_text.contains("result=\"spoof_blocked\""),
        "missing spoof_blocked metric on /metrics:\n{metrics_text}"
    );

    // 5. Self-approval SoD rejection when verified principal == requested_by
    let self_req_id = create_approval(&client, &web_url, &ed_approver, "alice@example.com").await;
    let sod_resp = client
        .post(format!("{web_url}/api/v1/body/approvals/decide"))
        .bearer_auth(&ed_approver)
        .json(&json!({
            "request_id": self_req_id,
            "decision": "approve"
        }))
        .send()
        .await
        .expect("self approve");
    assert_eq!(sod_resp.status(), 400);
    let sod_body: Value = sod_resp.json().await.expect("sod json");
    let sod_msg = sod_body.to_string();
    assert!(
        sod_msg.contains("SoD") || sod_msg.contains("self") || sod_msg.contains("alice@example.com"),
        "expected SoD rejection message, got: {sod_msg}"
    );

    // 6. Expired token, wrong aud, wrong iss -> 401 Unauthorized
    let expired = sign_hs256_jwt(
        HS256_SECRET,
        &json!({
            "sub": "u-exp",
            "iss": TEST_ISSUER,
            "aud": TEST_AUDIENCE,
            "exp": now - 120,
            "groups": ["platform-admins"]
        }),
    );
    let wrong_aud = sign_hs256_jwt(
        HS256_SECRET,
        &json!({
            "sub": "u-aud",
            "iss": TEST_ISSUER,
            "aud": "wrong-audience",
            "exp": now + 300,
            "groups": ["platform-admins"]
        }),
    );
    let wrong_iss = sign_hs256_jwt(
        HS256_SECRET,
        &json!({
            "sub": "u-iss",
            "iss": "https://evil.idp.local",
            "aud": TEST_AUDIENCE,
            "exp": now + 300,
            "groups": ["platform-admins"]
        }),
    );
    for bad_tok in [expired, wrong_aud, wrong_iss] {
        let r = client
            .get(format!("{web_url}/api/v1/auth/whoami"))
            .bearer_auth(bad_tok)
            .send()
            .await
            .expect("bad claim");
        assert_eq!(r.status(), 401);
    }

    std::env::remove_var(HS256_ENV_KEY);
}
