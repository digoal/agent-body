//! 跨宿主机协作锁租约续期与释放 HTTP 端点 (`src/mesh/http_leases.rs`)
//!
//! - `POST /api/v1/mesh/locks/renew`：校验 `fencing_token` 与持有者/会话后延长租约，并返回新分配的 `fencing_token`；
//! - `POST /api/v1/mesh/locks/release`：严禁跨节点 `force=true` 绕过，强制按 `holder_agent` / `session_id` / `fencing_token` 校验释放。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::config::MeshConfig;
use crate::coordination::{CoordinationEngine, LockRegistry, ResourceType};
use crate::mesh::federation::{global_replay_cache, NonceReplayCache};
use crate::mesh::{authorize_mesh_request_with_cfg, MeshClient, PeerResult};
use crate::storage::StorageProvider;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

fn default_additional_seconds() -> u64 {
    60
}

/// 跨宿主机锁续期请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshLockRenewRequest {
    #[serde(default)]
    pub lock_id: Option<String>,
    #[serde(default)]
    pub resource_type: Option<String>,
    #[serde(default)]
    pub resource_id: Option<String>,
    pub holder_agent: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_additional_seconds")]
    pub additional_seconds: u64,
    #[serde(default)]
    pub fencing_token: Option<u64>,
}

/// 跨宿主机锁释放请求（刻意不包含 `force` 字段，跨节点严禁绕过持有者/围栏令牌校验）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshLockReleaseRequest {
    #[serde(default)]
    pub lock_id: Option<String>,
    #[serde(default)]
    pub resource_type: Option<String>,
    #[serde(default)]
    pub resource_id: Option<String>,
    pub holder_agent: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub fencing_token: Option<u64>,
}

fn has_lock_target(
    lock_id: Option<&str>,
    resource_type: Option<&str>,
    resource_id: Option<&str>,
) -> bool {
    let has_id = lock_id.map(str::trim).filter(|s| !s.is_empty()).is_some();
    let has_res = resource_type.map(str::trim).filter(|s| !s.is_empty()).is_some()
        && resource_id.map(str::trim).filter(|s| !s.is_empty()).is_some();
    has_id || has_res
}

fn is_conflict_error_msg(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("fencing_token")
        || lower.contains("stale")
        || lower.contains("expired")
        || lower.contains("mismatch")
        || lower.contains("no active lock")
        || lower.contains("holder")
        || lower.contains("session")
        || lower.contains("conflict")
}

fn resolve_target_lock_id(
    storage: &dyn StorageProvider,
    lock_id: Option<&str>,
    resource_type: Option<&str>,
    resource_id: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(id) = lock_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(Some(id.to_string()));
    }
    if let (Some(rt), Some(rid)) = (
        resource_type.map(str::trim).filter(|s| !s.is_empty()),
        resource_id.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        let rt_enum = ResourceType::from_str_loose(rt);
        let norm_id = LockRegistry::normalize_resource_id(&rt_enum, rid);
        return storage
            .get_coordination_lock(rt_enum.as_str(), &norm_id)
            .map(|opt| opt.map(|l| l.lock_id))
            .map_err(|e| e.to_string());
    }
    Ok(None)
}

/// POST /api/v1/mesh/locks/renew（生产入口，自动加载 `Config::mesh`）
pub fn handle_mesh_lock_renew(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> HttpResponse {
    let cfg = crate::config::Config::load_or_default(None).unwrap_or_default();
    handle_mesh_lock_renew_with_cfg(req, storage, auth_token, &cfg.mesh, global_replay_cache())
}

/// 可注入 `MeshConfig` 与 `NonceReplayCache` 的续期处理函数（便于单测隔离）
pub fn handle_mesh_lock_renew_with_cfg(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
    mesh_cfg: &MeshConfig,
    replay_cache: &NonceReplayCache,
) -> HttpResponse {
    if let Some(deny) = authorize_mesh_request_with_cfg(
        req,
        auth_token,
        true,
        "write:locks",
        false,
        mesh_cfg,
        replay_cache,
    ) {
        return deny;
    }

    let payload: MeshLockRenewRequest = match req.json() {
        Ok(p) => p,
        Err(e) => {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!("Invalid MeshLockRenewRequest JSON: {}", e),
            );
        }
    };
    let holder = payload.holder_agent.trim();
    if holder.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "holder_agent must not be empty");
    }
    if payload.additional_seconds == 0 {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "additional_seconds must be greater than 0",
        );
    }
    if !has_lock_target(
        payload.lock_id.as_deref(),
        payload.resource_type.as_deref(),
        payload.resource_id.as_deref(),
    ) {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Must provide lock_id or (resource_type + resource_id)",
        );
    }

    if let Some(expected_tok) = payload.fencing_token {
        let resolved_id = match resolve_target_lock_id(
            storage.as_ref(),
            payload.lock_id.as_deref(),
            payload.resource_type.as_deref(),
            payload.resource_id.as_deref(),
        ) {
            Ok(Some(id)) => id,
            Ok(None) => {
                return WebResponse::error(
                    StatusCode::CONFLICT,
                    &format!(
                        "Conflict: stale or invalid fencing_token {}: no active lock found",
                        expected_tok
                    ),
                );
            }
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Lock lookup failed: {}", e),
                );
            }
        };
        if let Err(e) = CoordinationEngine::verify_lock_id_fencing_token_store(
            storage.as_ref(),
            &resolved_id,
            expected_tok,
        ) {
            return WebResponse::error(StatusCode::CONFLICT, &format!("Conflict: {}", e));
        }
    }

    let engine = CoordinationEngine::new(storage);
    match engine.renew_flexible_with_session(
        payload.lock_id.as_deref(),
        payload.resource_type.as_deref(),
        payload.resource_id.as_deref(),
        Some(holder),
        payload.session_id.as_deref(),
        payload.additional_seconds,
    ) {
        Ok(outcome) if outcome.renewed => WebResponse::success(serde_json::json!({
            "renewed": true,
            "lock_id": outcome.lock_id,
            "resource_type": outcome.resource_type,
            "resource_id": outcome.resource_id,
            "expires_at": outcome.expires_at,
            "fencing_token": outcome.fencing_token,
        })),
        Ok(outcome) if outcome.expires_at.is_some() => WebResponse::error(
            StatusCode::CONFLICT,
            "Conflict: lock expired or holder/session mismatch",
        ),
        Ok(_) => WebResponse::error(StatusCode::NOT_FOUND, "Lock not found"),
        Err(e) => {
            let msg = e.to_string();
            let status = if is_conflict_error_msg(&msg) {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            WebResponse::error(status, &format!("Renew failed: {}", msg))
        }
    }
}

/// POST /api/v1/mesh/locks/release（生产入口，自动加载 `Config::mesh`）
pub fn handle_mesh_lock_release(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> HttpResponse {
    let cfg = crate::config::Config::load_or_default(None).unwrap_or_default();
    handle_mesh_lock_release_with_cfg(req, storage, auth_token, &cfg.mesh, global_replay_cache())
}

/// 可注入 `MeshConfig` 与 `NonceReplayCache` 的释放处理函数（严禁 `force=true` 绕过）
pub fn handle_mesh_lock_release_with_cfg(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
    mesh_cfg: &MeshConfig,
    replay_cache: &NonceReplayCache,
) -> HttpResponse {
    if let Some(deny) = authorize_mesh_request_with_cfg(
        req,
        auth_token,
        true,
        "write:locks",
        false,
        mesh_cfg,
        replay_cache,
    ) {
        return deny;
    }

    let payload: MeshLockReleaseRequest = match req.json() {
        Ok(p) => p,
        Err(e) => {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!("Invalid MeshLockReleaseRequest JSON: {}", e),
            );
        }
    };
    let holder = payload.holder_agent.trim();
    if holder.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "holder_agent must not be empty");
    }
    if !has_lock_target(
        payload.lock_id.as_deref(),
        payload.resource_type.as_deref(),
        payload.resource_id.as_deref(),
    ) {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Must provide lock_id or (resource_type + resource_id)",
        );
    }

    let engine = CoordinationEngine::new(storage.clone());
    match engine.release_flexible_with_session(
        payload.lock_id.as_deref(),
        payload.resource_type.as_deref(),
        payload.resource_id.as_deref(),
        Some(holder),
        payload.session_id.as_deref(),
        false,
        payload.fencing_token,
    ) {
        Ok((resolved_id, true)) => WebResponse::success(serde_json::json!({
            "released": true,
            "lock_id": resolved_id,
            "fencing_token": payload.fencing_token,
        })),
        Ok((resolved_id, false)) => {
            if let Some(ref lid) = resolved_id {
                let still_exists = storage
                    .list_coordination_locks(None)
                    .map(|locks| locks.iter().any(|l| &l.lock_id == lid))
                    .unwrap_or(false);
                if still_exists {
                    return WebResponse::error(
                        StatusCode::CONFLICT,
                        "Conflict: holder or session mismatch for active lock",
                    );
                }
            }
            WebResponse::success(serde_json::json!({
                "released": false,
                "lock_id": resolved_id,
                "fencing_token": payload.fencing_token,
            }))
        }
        Err(e) => {
            let msg = e.to_string();
            let status = if is_conflict_error_msg(&msg) {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            WebResponse::error(status, &format!("Release failed: {}", msg))
        }
    }
}

impl MeshClient {
    /// 在指定对等节点上续期跨宿主机协作锁
    pub fn renew_remote_lock(
        &self,
        peer: &str,
        req: &MeshLockRenewRequest,
    ) -> anyhow::Result<PeerResult> {
        let body = serde_json::to_value(req)?;
        Ok(self.request(
            peer.trim_end_matches('/'),
            "POST",
            "/api/v1/mesh/locks/renew",
            Some(body),
        ))
    }

    /// 在指定对等节点上释放跨宿主机协作锁（不提供 `force` 选项）
    pub fn release_remote_lock(
        &self,
        peer: &str,
        req: &MeshLockReleaseRequest,
    ) -> anyhow::Result<PeerResult> {
        let body = serde_json::to_value(req)?;
        Ok(self.request(
            peer.trim_end_matches('/'),
            "POST",
            "/api/v1/mesh/locks/release",
            Some(body),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::{LockRequest, LockResult, LockScope, ResourceType};
    use crate::mesh::federation::{
        encode_federated_token_header, sign_federated_token, verify_mesh_federated_header_at,
        FederatedTokenClaims, PrincipalId, FEDERATED_TOKEN_HEADER,
    };
    use crate::mesh::handle_mesh_lock_acquire;
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::web::http::Method;
    use ed25519_dalek::SigningKey;
    use std::collections::HashMap;

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{:02x}", b)).collect()
    }

    fn make_req(
        method: Method,
        path: &str,
        bearer: Option<&str>,
        fed_header: Option<&str>,
        node_id: Option<&str>,
        body: Vec<u8>,
    ) -> HttpRequest {
        let mut headers = HashMap::new();
        if let Some(t) = bearer {
            headers.insert("authorization".to_string(), format!("Bearer {}", t));
        }
        if let Some(f) = fed_header {
            headers.insert(FEDERATED_TOKEN_HEADER.to_string(), f.to_string());
        }
        if let Some(n) = node_id {
            headers.insert("x-body-node".to_string(), n.to_string());
        }
        HttpRequest {
            method,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers,
            body,
        }
    }

    fn build_mesh_cfg(vk_bytes: &[u8; 32], scopes: Vec<&str>) -> MeshConfig {
        let mut peer_keys = HashMap::new();
        peer_keys.insert(
            "node-a".to_string(),
            format!("ed25519:{}", hex_encode(vk_bytes)),
        );
        let mut peer_scopes = HashMap::new();
        peer_scopes.insert(
            "node-a".to_string(),
            scopes.into_iter().map(str::to_string).collect(),
        );
        MeshConfig {
            node_id: Some("node-b".to_string()),
            peer_keys,
            peer_scopes,
            ..Default::default()
        }
    }

    fn signed_header(
        sk: &SigningKey,
        principal: &str,
        audience: &str,
        scopes: Vec<&str>,
        issued_at: i64,
        expires_at: i64,
        nonce: &str,
    ) -> String {
        let claims = FederatedTokenClaims {
            principal: PrincipalId::parse(principal).expect("valid principal"),
            audience: audience.to_string(),
            scopes: scopes.into_iter().map(str::to_string).collect(),
            issued_at,
            expires_at,
            nonce: nonce.to_string(),
        };
        let token = sign_federated_token(claims, sk);
        encode_federated_token_header(&token).expect("encode header")
    }

    #[test]
    fn federated_header_auth_strict_fail_closed_matrix() {
        let sk = SigningKey::from_bytes(&[9u8; 32]);
        let vk = sk.verifying_key();
        let cfg = build_mesh_cfg(vk.as_bytes(), vec!["write:locks", "read:facts"]);
        let cache = NonceReplayCache::new();
        let now = 2_000_i64;
        let bearer = Some("valid-bearer-secret".to_string());

        // 1. Valid Ed25519 token succeeds even WITHOUT Bearer token
        let good = signed_header(
            &sk,
            "spiffe://mesh.local/node/node-a",
            "node-b",
            vec!["write:locks"],
            now - 10,
            now + 60,
            "n-ok-1",
        );
        let req_ok = make_req(Method::Post, "/api/v1/mesh/locks/renew", None, Some(&good), None, vec![]);
        let res = verify_mesh_federated_header_at(&req_ok, &cfg, "write:locks", &cache, now)
            .expect("must handle header");
        assert!(res.is_ok(), "valid Ed25519 token should pass without Bearer");

        // 2. Replayed nonce -> 401 (must NOT fall back to valid Bearer)
        let req_replay = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            bearer.as_deref(),
            Some(&good),
            None,
            vec![],
        );
        let replay_err = verify_mesh_federated_header_at(&req_replay, &cfg, "write:locks", &cache, now)
            .expect("must handle header")
            .expect_err("replayed nonce must fail");
        assert_eq!(replay_err.status, StatusCode::UNAUTHORIZED);

        // 3. Tampered signature -> 401
        let mut tampered_claims = FederatedTokenClaims {
            principal: PrincipalId::parse("spiffe://mesh.local/node/node-a").expect("principal"),
            audience: "node-b".to_string(),
            scopes: vec!["write:locks".to_string()],
            issued_at: now - 10,
            expires_at: now + 60,
            nonce: "n-tamper-1".to_string(),
        };
        let mut tampered_tok = sign_federated_token(tampered_claims.clone(), &sk);
        tampered_claims.nonce = "n-tamper-2".to_string();
        tampered_tok.claims = tampered_claims;
        let tampered_hdr = serde_json::to_string(&tampered_tok).expect("json");
        let req_tampered = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            bearer.as_deref(),
            Some(&tampered_hdr),
            None,
            vec![],
        );
        let tamper_err =
            verify_mesh_federated_header_at(&req_tampered, &cfg, "write:locks", &cache, now)
                .expect("must handle header")
                .expect_err("tampered token must fail");
        assert_eq!(tamper_err.status, StatusCode::UNAUTHORIZED);

        // 4. Expired token -> 401
        let expired = signed_header(
            &sk,
            "spiffe://mesh.local/node/node-a",
            "node-b",
            vec!["write:locks"],
            now - 120,
            now - 1,
            "n-exp-1",
        );
        let req_exp = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            bearer.as_deref(),
            Some(&expired),
            None,
            vec![],
        );
        let exp_err = verify_mesh_federated_header_at(&req_exp, &cfg, "write:locks", &cache, now)
            .expect("must handle header")
            .expect_err("expired token must fail");
        assert_eq!(exp_err.status, StatusCode::UNAUTHORIZED);

        // 5. Wrong scope -> 403
        let wrong_scope = signed_header(
            &sk,
            "spiffe://mesh.local/node/node-a",
            "node-b",
            vec!["read:facts"],
            now - 10,
            now + 60,
            "n-scope-1",
        );
        let req_scope = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            bearer.as_deref(),
            Some(&wrong_scope),
            None,
            vec![],
        );
        let scope_err =
            verify_mesh_federated_header_at(&req_scope, &cfg, "write:locks", &cache, now)
                .expect("must handle header")
                .expect_err("missing scope must fail");
        assert_eq!(scope_err.status, StatusCode::FORBIDDEN);

        // 6. Malformed header & unknown peer with valid Bearer MUST fail-closed (no Bearer fallback!)
        let storage: Arc<dyn StorageProvider> =
            Arc::new(SqliteStorageProvider::open_in_memory().expect("mem"));
        let req_malformed = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            bearer.as_deref(),
            Some("!!!not-valid-token!!!"),
            Some("node-a"),
            b"{}".to_vec(),
        );
        let malformed_resp =
            handle_mesh_lock_renew_with_cfg(&req_malformed, storage.clone(), &bearer, &cfg, &cache);
        assert_eq!(malformed_resp.status, StatusCode::UNAUTHORIZED);

        let unknown_hdr = signed_header(
            &sk,
            "spiffe://mesh.local/node/node-unknown",
            "node-b",
            vec!["write:locks"],
            now - 10,
            now + 60,
            "n-unk-1",
        );
        let req_unknown = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            bearer.as_deref(),
            Some(&unknown_hdr),
            None,
            b"{}".to_vec(),
        );
        let unknown_resp =
            handle_mesh_lock_renew_with_cfg(&req_unknown, storage, &bearer, &cfg, &cache);
        assert_eq!(unknown_resp.status, StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn cross_host_lease_lifecycle_enforces_fencing_token_and_no_force() {
        let storage: Arc<dyn StorageProvider> =
            Arc::new(SqliteStorageProvider::open_in_memory().expect("mem"));
        let token = Some("mesh-secret".to_string());
        let sk = SigningKey::from_bytes(&[17u8; 32]);
        let vk = sk.verifying_key();
        let cfg = build_mesh_cfg(vk.as_bytes(), vec!["write:locks"]);
        let cache = NonceReplayCache::new();
        let now = chrono::Utc::now().timestamp();

        // 1. Acquire lock
        let acq_req = LockRequest {
            resource_type: ResourceType::Port,
            resource_id: "19444".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "node-a:worker".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: Some(serde_json::json!({ "session_id": "sess-1" })),
        };
        let acq_http = make_req(
            Method::Post,
            "/api/v1/mesh/locks/acquire",
            token.as_deref(),
            None,
            None,
            serde_json::to_vec(&acq_req).expect("serialize"),
        );
        let acq_resp = handle_mesh_lock_acquire(&acq_http, storage.clone(), &token);
        assert_eq!(acq_resp.status, StatusCode::OK);
        let acq_val: serde_json::Value = serde_json::from_slice(&acq_resp.body).expect("json");
        let acq_result: LockResult =
            serde_json::from_value(acq_val["data"].clone()).expect("lock result");
        let (lock_id, tok1) = match acq_result {
            LockResult::Granted {
                lock_id,
                fencing_token,
                ..
            } => (lock_id, fencing_token),
            other => panic!("expected Granted, got {:?}", other),
        };

        // 2. Renew with valid fencing_token via Ed25519 federated token (no Bearer!)
        let fed_renew = signed_header(
            &sk,
            "spiffe://mesh.local/node/node-a",
            "node-b",
            vec!["write:locks"],
            now - 5,
            now + 60,
            "lease-n-1",
        );
        let renew_body = serde_json::to_vec(&MeshLockRenewRequest {
            lock_id: Some(lock_id.clone()),
            resource_type: None,
            resource_id: None,
            holder_agent: "node-a:worker".to_string(),
            session_id: Some("sess-1".to_string()),
            additional_seconds: 120,
            fencing_token: Some(tok1),
        })
        .expect("serialize");
        let renew_http = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            None,
            Some(&fed_renew),
            None,
            renew_body,
        );
        let renew_resp =
            handle_mesh_lock_renew_with_cfg(&renew_http, storage.clone(), &token, &cfg, &cache);
        assert_eq!(renew_resp.status, StatusCode::OK);
        let renew_val: serde_json::Value = serde_json::from_slice(&renew_resp.body).expect("json");
        assert_eq!(renew_val["data"]["renewed"], serde_json::json!(true));
        let tok2 = renew_val["data"]["fencing_token"]
            .as_u64()
            .expect("new fencing token");
        assert!(tok2 > tok1, "renew must advance fencing_token");

        // 3. Renew with STALE fencing_token (tok1) -> 409 Conflict
        let stale_renew_body = serde_json::to_vec(&MeshLockRenewRequest {
            lock_id: Some(lock_id.clone()),
            resource_type: None,
            resource_id: None,
            holder_agent: "node-a:worker".to_string(),
            session_id: Some("sess-1".to_string()),
            additional_seconds: 60,
            fencing_token: Some(tok1),
        })
        .expect("serialize");
        let stale_renew_http = make_req(
            Method::Post,
            "/api/v1/mesh/locks/renew",
            token.as_deref(),
            None,
            None,
            stale_renew_body,
        );
        let stale_renew_resp = handle_mesh_lock_renew_with_cfg(
            &stale_renew_http,
            storage.clone(),
            &token,
            &cfg,
            &cache,
        );
        assert_eq!(stale_renew_resp.status, StatusCode::CONFLICT);

        // 4. Release with STALE fencing_token (even if caller injects force=true in raw JSON) -> 409 Conflict
        let stale_rel_body = serde_json::to_vec(&serde_json::json!({
            "lock_id": lock_id,
            "holder_agent": "node-a:worker",
            "session_id": "sess-1",
            "fencing_token": tok1,
            "force": true,
        }))
        .expect("serialize");
        let stale_rel_http = make_req(
            Method::Post,
            "/api/v1/mesh/locks/release",
            token.as_deref(),
            None,
            None,
            stale_rel_body,
        );
        let stale_rel_resp = handle_mesh_lock_release_with_cfg(
            &stale_rel_http,
            storage.clone(),
            &token,
            &cfg,
            &cache,
        );
        assert_eq!(stale_rel_resp.status, StatusCode::CONFLICT);

        // 5. Release with valid fencing_token (tok2) via Ed25519 federated token -> 200 OK
        let fed_rel = signed_header(
            &sk,
            "spiffe://mesh.local/node/node-a",
            "node-b",
            vec!["write:locks"],
            now - 5,
            now + 60,
            "lease-n-2",
        );
        let rel_body = serde_json::to_vec(&MeshLockReleaseRequest {
            lock_id: Some(lock_id),
            resource_type: None,
            resource_id: None,
            holder_agent: "node-a:worker".to_string(),
            session_id: Some("sess-1".to_string()),
            fencing_token: Some(tok2),
        })
        .expect("serialize");
        let rel_http = make_req(
            Method::Post,
            "/api/v1/mesh/locks/release",
            None,
            Some(&fed_rel),
            None,
            rel_body,
        );
        let rel_resp =
            handle_mesh_lock_release_with_cfg(&rel_http, storage, &token, &cfg, &cache);
        assert_eq!(rel_resp.status, StatusCode::OK);
        let rel_val: serde_json::Value = serde_json::from_slice(&rel_resp.body).expect("json");
        assert_eq!(rel_val["data"]["released"], serde_json::json!(true));
    }
}
