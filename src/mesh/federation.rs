//! 宿主侧联邦身份与短周期 Ed25519 签名令牌适配器 (`src/mesh/federation.rs`)
//!
//! - 统一复用微内核协议层 `agent_body_protocol::federation` 单一事实源；
//! - 基于已有 `ed25519-dalek` v3 实现无新增依赖的签发、验签与防重放。

use std::sync::OnceLock;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

use crate::config::MeshConfig;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

pub use agent_body_protocol::federation::{
    FederatedToken, FederatedTokenClaims, FederationError, NonceReplayCache, PrincipalId,
    ScopePolicy, DEFAULT_REPLAY_CACHE_CAPACITY, MAX_SCOPE_LIST_LEN,
};

/// 跨宿主机 Ed25519 联邦短周期令牌 HTTP 请求头（小写键名）
pub const FEDERATED_TOKEN_HEADER: &str = "x-body-federated-token";

static GLOBAL_REPLAY_CACHE: OnceLock<NonceReplayCache> = OnceLock::new();

/// 获取进程级全局 Nonce 防重放缓存
pub fn global_replay_cache() -> &'static NonceReplayCache {
    GLOBAL_REPLAY_CACHE.get_or_init(NonceReplayCache::new)
}

/// 判断请求是否携带联邦令牌头（兼容直接构造 `HttpRequest` 时的大/小写键名）
pub fn has_federated_token_header(req: &HttpRequest) -> bool {
    get_header_ci(req, FEDERATED_TOKEN_HEADER).is_some()
}

fn get_header_ci<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
    if let Some(v) = req.headers.get(name) {
        return Some(v.as_str());
    }
    req.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], FederationError> {
    if hex.len() != 64 {
        return Err(FederationError::MalformedHex {
            reason: format!(
                "expected 64 hex chars for Ed25519 verifying key, got {}",
                hex.len()
            ),
        });
    }
    let mut out = [0u8; 32];
    let raw = hex.as_bytes();
    for i in 0..32 {
        let pair = std::str::from_utf8(&raw[i * 2..i * 2 + 2]).map_err(|_| {
            FederationError::MalformedHex {
                reason: "verifying key hex contains non-UTF-8 bytes".to_string(),
            }
        })?;
        out[i] = u8::from_str_radix(pair, 16).map_err(|_| FederationError::MalformedHex {
            reason: format!("invalid hex byte '{}'", pair),
        })?;
    }
    Ok(out)
}

/// 将 `FederatedToken` 编码为适合放入 `X-Body-Federated-Token` 请求头的 Base64 JSON 字符串
pub fn encode_federated_token_header(token: &FederatedToken) -> Result<String, FederationError> {
    let json = serde_json::to_vec(token).map_err(|e| FederationError::InvalidClaims {
        reason: format!("failed to serialize federated token: {}", e),
    })?;
    Ok(crate::mesh::transfer::base64_encode(&json))
}

fn decode_federated_token_header(raw: &str) -> Result<FederatedToken, FederationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FederationError::InvalidClaims {
            reason: "empty federated token header".to_string(),
        });
    }
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).map_err(|e| FederationError::InvalidClaims {
            reason: format!("malformed federated token JSON: {}", e),
        });
    }
    let decoded =
        crate::mesh::transfer::base64_decode(trimmed).map_err(|e| FederationError::InvalidClaims {
            reason: format!("malformed federated token base64: {}", e),
        })?;
    serde_json::from_slice(&decoded).map_err(|e| FederationError::InvalidClaims {
        reason: format!("malformed federated token JSON payload: {}", e),
    })
}

fn principal_last_segment(uri: &str) -> Option<&str> {
    uri.rsplit('/').next().filter(|s| !s.is_empty())
}

fn resolve_ed25519_verifying_key(
    claims: &FederatedTokenClaims,
    header_node: Option<&str>,
    mesh_cfg: &MeshConfig,
) -> Result<(VerifyingKey, String), FederationError> {
    let uri = claims.principal.as_uri();
    let last_seg = principal_last_segment(&uri);
    let mut candidates: Vec<&str> = Vec::with_capacity(3);
    candidates.push(uri.as_str());
    if let Some(seg) = last_seg {
        if !candidates.contains(&seg) {
            candidates.push(seg);
        }
    }
    if let Some(node) = header_node {
        if !candidates.contains(&node) {
            candidates.push(node);
        }
    }

    let mut matched: Option<(&str, &str)> = None;
    for key in candidates {
        if let Some(val) = mesh_cfg.peer_keys.get(key) {
            matched = Some((key, val.as_str()));
            break;
        }
    }
    let Some((matched_peer, raw_key)) = matched else {
        return Err(FederationError::InvalidClaims {
            reason: format!(
                "unknown federated peer key for principal '{}' (x-body-node={})",
                uri,
                header_node.unwrap_or("<none>")
            ),
        });
    };
    let Some(hex_key) = raw_key.trim().strip_prefix("ed25519:") else {
        return Err(FederationError::InvalidClaims {
            reason: format!(
                "peer_keys['{}'] is not an ed25519:<64-hex> public key",
                matched_peer
            ),
        });
    };
    let key_bytes = decode_hex_32(hex_key)?;
    let vk = VerifyingKey::from_bytes(&key_bytes).map_err(|e| FederationError::InvalidClaims {
        reason: format!("invalid Ed25519 verifying key for '{}': {}", matched_peer, e),
    })?;
    Ok((vk, matched_peer.to_string()))
}

fn resolve_scope_policy(
    claims: &FederatedTokenClaims,
    matched_peer: &str,
    required_scope: &str,
    mesh_cfg: &MeshConfig,
) -> Result<ScopePolicy, HttpResponse> {
    if mesh_cfg.peer_scopes.is_empty() {
        return Ok(ScopePolicy::AllowList(vec![required_scope.to_string()]));
    }
    let uri = claims.principal.as_uri();
    let last_seg = principal_last_segment(&uri);
    let mut allowed: Option<&Vec<String>> = mesh_cfg
        .peer_scopes
        .get(&uri)
        .or_else(|| mesh_cfg.peer_scopes.get(matched_peer));
    if allowed.is_none() {
        if let Some(seg) = last_seg {
            allowed = mesh_cfg.peer_scopes.get(seg);
        }
    }
    let Some(scopes) = allowed else {
        return Err(WebResponse::error(
            StatusCode::FORBIDDEN,
            &format!(
                "Forbidden: federated peer `{}` is not registered in peer_scopes",
                matched_peer
            ),
        ));
    };
    if scopes.iter().any(|s| s == "*") {
        Ok(ScopePolicy::AllowAny)
    } else {
        Ok(ScopePolicy::AllowList(scopes.clone()))
    }
}

fn federation_err_to_response(err: FederationError) -> HttpResponse {
    match err {
        FederationError::ScopeDenied { .. } => {
            WebResponse::error(StatusCode::FORBIDDEN, &format!("Forbidden: {}", err))
        }
        other => WebResponse::error(StatusCode::UNAUTHORIZED, &format!("Unauthorized: {}", other)),
    }
}

/// 校验 HTTP 请求上的 `X-Body-Federated-Token`（可注入时钟与防重放缓存）：
/// - 未携带请求头返回 `None`（交由调用方回退至 Bearer Token 双轨鉴权）；
/// - 一旦携带请求头，严格 **fail-closed**，任何错误均返回 `Some(Err(401/403))`，绝不回退 Bearer。
pub fn verify_mesh_federated_header_at(
    req: &HttpRequest,
    mesh_cfg: &MeshConfig,
    required_scope: &str,
    replay_cache: &NonceReplayCache,
    now_epoch_secs: i64,
) -> Option<Result<FederatedTokenClaims, HttpResponse>> {
    let raw_header = get_header_ci(req, FEDERATED_TOKEN_HEADER)?;
    let token = match decode_federated_token_header(raw_header) {
        Ok(t) => t,
        Err(e) => return Some(Err(federation_err_to_response(e))),
    };
    let header_node = get_header_ci(req, "x-body-node")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (verifying_key, matched_peer) =
        match resolve_ed25519_verifying_key(&token.claims, header_node, mesh_cfg) {
            Ok(pair) => pair,
            Err(e) => return Some(Err(federation_err_to_response(e))),
        };
    let scope_policy = match resolve_scope_policy(&token.claims, &matched_peer, required_scope, mesh_cfg) {
        Ok(p) => p,
        Err(resp) => return Some(Err(resp)),
    };
    let expected_audience = mesh_cfg
        .node_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| sysinfo::System::host_name().unwrap_or_else(|| "unknown-node".to_string()));

    match verify_federated_token(
        &token,
        &verifying_key,
        &expected_audience,
        required_scope,
        &scope_policy,
        now_epoch_secs,
        replay_cache,
    ) {
        Ok(claims) => Some(Ok(claims)),
        Err(e) => Some(Err(federation_err_to_response(e))),
    }
}

/// 校验 HTTP 请求上的 `X-Body-Federated-Token`（使用指定防重放缓存与当前 UTC 时钟）
pub fn verify_mesh_federated_header_with_replay(
    req: &HttpRequest,
    mesh_cfg: &MeshConfig,
    required_scope: &str,
    replay_cache: &NonceReplayCache,
) -> Option<Result<FederatedTokenClaims, HttpResponse>> {
    verify_mesh_federated_header_at(
        req,
        mesh_cfg,
        required_scope,
        replay_cache,
        chrono::Utc::now().timestamp(),
    )
}

/// 校验 HTTP 请求上的 `X-Body-Federated-Token`（使用进程级全局防重放缓存）
pub fn verify_mesh_federated_header(
    req: &HttpRequest,
    mesh_cfg: &MeshConfig,
    required_scope: &str,
) -> Option<Result<FederatedTokenClaims, HttpResponse>> {
    verify_mesh_federated_header_with_replay(req, mesh_cfg, required_scope, global_replay_cache())
}

fn decode_hex_64(hex: &str) -> Result<[u8; 64], FederationError> {
    if hex.len() != 128 {
        return Err(FederationError::MalformedHex {
            reason: format!("expected 128 hex chars for Ed25519 signature, got {}", hex.len()),
        });
    }
    let mut out = [0u8; 64];
    let raw = hex.as_bytes();
    for i in 0..64 {
        let pair = std::str::from_utf8(&raw[i * 2..i * 2 + 2]).map_err(|_| {
            FederationError::MalformedHex {
                reason: "signature hex contains non-UTF-8 bytes".to_string(),
            }
        })?;
        out[i] = u8::from_str_radix(pair, 16).map_err(|_| FederationError::MalformedHex {
            reason: format!("invalid hex byte '{}'", pair),
        })?;
    }
    Ok(out)
}

/// 使用 Ed25519 私钥对联邦令牌声明执行确定性签名
pub fn sign_federated_token(
    claims: FederatedTokenClaims,
    signing_key: &SigningKey,
) -> FederatedToken {
    let payload = claims.canonical_signing_bytes();
    let signature = signing_key.sign(&payload);
    FederatedToken {
        claims,
        signature_hex: encode_hex(&signature.to_bytes()),
    }
}

/// 严格校验短周期联邦签名令牌（策略校验 → 声明校验 → 时间窗 → 受众 → 作用域 → 验签 → 防重放）
pub fn verify_federated_token(
    token: &FederatedToken,
    verifying_key: &VerifyingKey,
    expected_audience: &str,
    required_scope: &str,
    scope_policy: &ScopePolicy,
    now_epoch_secs: i64,
    replay_cache: &NonceReplayCache,
) -> Result<FederatedTokenClaims, FederationError> {
    scope_policy.validate()?;

    let claims = &token.claims;
    let _validated_principal = PrincipalId::parse(&claims.principal.as_uri())?;

    if claims.audience.trim().is_empty() {
        return Err(FederationError::InvalidClaims {
            reason: "audience must not be empty".to_string(),
        });
    }
    if claims.nonce.trim().is_empty() {
        return Err(FederationError::InvalidClaims {
            reason: "nonce must not be empty".to_string(),
        });
    }
    if claims.scopes.len() > MAX_SCOPE_LIST_LEN {
        return Err(FederationError::InvalidClaims {
            reason: format!(
                "token scopes length {} exceeds max {}",
                claims.scopes.len(),
                MAX_SCOPE_LIST_LEN
            ),
        });
    }
    if claims.expires_at <= claims.issued_at {
        return Err(FederationError::InvalidClaims {
            reason: "expires_at must be strictly greater than issued_at".to_string(),
        });
    }

    if now_epoch_secs < claims.issued_at {
        return Err(FederationError::NotYetValid {
            issued_at: claims.issued_at,
            now: now_epoch_secs,
        });
    }
    if now_epoch_secs >= claims.expires_at {
        return Err(FederationError::Expired {
            expires_at: claims.expires_at,
            now: now_epoch_secs,
        });
    }

    if claims.audience != expected_audience {
        return Err(FederationError::BadAudience {
            expected: expected_audience.to_string(),
            actual: claims.audience.clone(),
        });
    }

    if !scope_policy.is_scope_allowed(required_scope) {
        return Err(FederationError::ScopeDenied {
            scope: required_scope.to_string(),
            reason: "denied by ScopePolicy".to_string(),
        });
    }
    if !claims.scopes.iter().any(|s| s == required_scope) {
        return Err(FederationError::ScopeDenied {
            scope: required_scope.to_string(),
            reason: "missing from token claims".to_string(),
        });
    }

    let sig_bytes = decode_hex_64(&token.signature_hex)?;
    let signature = Signature::from_bytes(&sig_bytes);
    let payload = claims.canonical_signing_bytes();
    verifying_key
        .verify(&payload, &signature)
        .map_err(|err| FederationError::BadSignature {
            reason: err.to_string(),
        })?;

    replay_cache.check_and_record(&claims.nonce, claims.expires_at, now_epoch_secs)?;
    Ok(claims.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    #[test]
    fn sign_verify_and_reject_tamper_replay_expiry() {
        let sk = test_key(7);
        let vk = sk.verifying_key();
        let cache = NonceReplayCache::new();
        let policy = ScopePolicy::AllowList(vec!["mesh:read".to_string()]);
        let claims = FederatedTokenClaims {
            principal: PrincipalId::parse("spiffe://lab.local/agent/alpha").unwrap(),
            audience: "host-b".to_string(),
            scopes: vec!["mesh:read".to_string()],
            issued_at: 1000,
            expires_at: 1060,
            nonce: "nonce-1".to_string(),
        };
        let token = sign_federated_token(claims, &sk);

        assert!(verify_federated_token(&token, &vk, "host-b", "mesh:read", &policy, 1010, &cache).is_ok());
        assert!(matches!(
            verify_federated_token(&token, &vk, "host-b", "mesh:read", &policy, 1015, &cache),
            Err(FederationError::ReplayedNonce { .. })
        ));
        assert!(matches!(
            verify_federated_token(&token, &vk, "host-b", "mesh:read", &policy, 1060, &cache),
            Err(FederationError::Expired { .. })
        ));

        let mut tampered = token.clone();
        tampered.claims.nonce = "nonce-2".to_string();
        assert!(matches!(
            verify_federated_token(&tampered, &vk, "host-b", "mesh:read", &policy, 1010, &cache),
            Err(FederationError::BadSignature { .. })
        ));
    }
}
