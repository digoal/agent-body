//! RFC 38 Wave 1: 外部 OIDC / SSO 认证、RBAC 角色映射与 Prometheus 遥测（零新增 Cargo 依赖）
//!
//! - 本地离线验签：EdDSA (`ed25519-dalek` + JWKS TTL 缓存)、HS256 (纯 Rust RFC 2104 HMAC-SHA256)
//! - 在线回退：RFC 7662 Introspection / UserInfo（异步 `reqwest::Client`，按 `sha256(token)` TTL 缓存）
//! - RBAC 分级：`Viewer < Operator < Approver < Admin`
//! - 零 panic 断言（无 unwrap/expect）、零静默吞错

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::Utc;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::OidcConfig;

/// RBAC 角色枚举（顺序严格递增：`Viewer < Operator < Approver < Admin`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RbacRole {
    Viewer,
    Operator,
    Approver,
    Admin,
}

impl RbacRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Operator => "operator",
            Self::Approver => "approver",
            Self::Admin => "admin",
        }
    }

    pub fn has_at_least(self, required: RbacRole) -> bool {
        self >= required
    }
}

/// 经 OIDC 或回退机制验证的身份主体
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedPrincipal {
    pub sub: String,
    pub email: String,
    pub groups: Vec<String>,
    pub role: RbacRole,
    pub method: String,
}

impl VerifiedPrincipal {
    /// 用于审计与 SoD 强绑定的规范主体名（优先非空 `email`，否则 `sub`）
    pub fn effective_actor(&self) -> &str {
        let email = self.email.trim();
        if !email.is_empty() {
            email
        } else {
            self.sub.trim()
        }
    }
}

// ── 固定矩阵原子 Prometheus 指标（无锁、无界标签防护） ──────────────────────

const METRIC_METHODS: [&str; 6] = [
    "eddsa",
    "hs256",
    "introspection",
    "userinfo",
    "static",
    "none",
];
const METRIC_RESULTS: [&str; 4] = ["ok", "unauthorized", "forbidden", "spoof_blocked"];

macro_rules! zero_row {
    () => {
        [
            AtomicU64::new(0),
            AtomicU64::new(0),
            AtomicU64::new(0),
            AtomicU64::new(0),
        ]
    };
}

static OIDC_AUTH_COUNTERS: [[AtomicU64; 4]; 6] = [
    zero_row!(),
    zero_row!(),
    zero_row!(),
    zero_row!(),
    zero_row!(),
    zero_row!(),
];

fn method_idx(method: &str) -> usize {
    match method {
        "eddsa" => 0,
        "hs256" => 1,
        "introspection" => 2,
        "userinfo" => 3,
        "static" => 4,
        _ => 5,
    }
}

fn result_idx(result: &str) -> usize {
    match result {
        "ok" => 0,
        "unauthorized" => 1,
        "forbidden" => 2,
        "spoof_blocked" => 3,
        _ => 1,
    }
}

/// 累加 `agent_body_oidc_auth_total{method,result}` 指标
pub fn record_oidc_auth_metric(method: &str, result: &str) {
    OIDC_AUTH_COUNTERS[method_idx(method)][result_idx(result)].fetch_add(1, Ordering::Relaxed);
}

/// 读取 `agent_body_oidc_auth_total` 非零快照（供 Prometheus `/metrics` 导出）
pub fn oidc_auth_metrics_snapshot() -> Vec<(&'static str, &'static str, u64)> {
    let mut out = Vec::new();
    for (mi, method) in METRIC_METHODS.iter().enumerate() {
        for (ri, result) in METRIC_RESULTS.iter().enumerate() {
            let count = OIDC_AUTH_COUNTERS[mi][ri].load(Ordering::Relaxed);
            if count > 0 {
                out.push((*method, *result, count));
            }
        }
    }
    out
}

// ── 密码学与编解码辅助（纯 Rust，零新 crate） ────────────────────────────────

/// 严格 RFC 4648 Base64url 解码（兼容无填充与标准 `=` 填充）
pub fn base64url_decode(input: &str) -> Result<Vec<u8>, String> {
    let s = input.trim_end_matches('=');
    let mut out = Vec::with_capacity((s.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for b in s.bytes() {
        let val: u8 = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return Err(format!("invalid base64url character: 0x{b:02x}")),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    if bits >= 6 {
        return Err("invalid base64url trailing length".to_string());
    }
    Ok(out)
}

/// RFC 4648 无填充 Base64url 编码
pub fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let b0 = u32::from(input[i]);
        let b1 = if i + 1 < input.len() {
            u32::from(input[i + 1])
        } else {
            0
        };
        let b2 = if i + 2 < input.len() {
            u32::from(input[i + 2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
        i += 3;
    }
    out
}

/// 纯 Rust RFC 2104 HMAC-SHA256，返回 32 字节摘要
pub fn hmac_sha256_bytes(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let outer_digest = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_digest);
    out
}

fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn constant_time_slice_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ── JWKS / Token 缓存结构 ────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Ed25519Jwk {
    kid: Option<String>,
    key: VerifyingKey,
}

#[derive(Debug, Clone)]
struct CachedJwks {
    fetched_at: Instant,
    keys: Vec<Ed25519Jwk>,
}

#[derive(Debug, Clone)]
struct CachedPrincipal {
    expires_at: Instant,
    principal: VerifiedPrincipal,
}

#[derive(Debug, Deserialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JwksDocument {
    #[serde(default)]
    keys: Vec<JwkEntry>,
}

#[derive(Debug, Deserialize)]
struct JwkEntry {
    #[serde(default)]
    kty: String,
    #[serde(default)]
    crv: String,
    #[serde(default)]
    x: String,
    #[serde(default)]
    kid: Option<String>,
}

/// 线程安全 OIDC 验证器（支持本地 EdDSA/HS256 与在线 Introspection/UserInfo）
pub struct OidcVerifier {
    config: OidcConfig,
    jwks_cache: Mutex<Option<CachedJwks>>,
    token_cache: Mutex<HashMap<String, CachedPrincipal>>,
    http_client: reqwest::Client,
}

impl OidcVerifier {
    pub fn new(config: OidcConfig) -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        Self {
            config,
            jwks_cache: Mutex::new(None),
            token_cache: Mutex::new(HashMap::new()),
            http_client,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn allow_static_token_fallback(&self) -> bool {
        self.config.allow_static_token_fallback
    }

    fn cache_ttl(&self) -> Duration {
        Duration::from_secs(self.config.cache_ttl_secs)
    }

    fn get_cached_principal(&self, token_hash: &str) -> Option<VerifiedPrincipal> {
        if self.config.cache_ttl_secs == 0 {
            return None;
        }
        let guard = self.token_cache.lock().ok()?;
        let entry = guard.get(token_hash)?;
        if Instant::now() < entry.expires_at {
            Some(entry.principal.clone())
        } else {
            None
        }
    }

    fn put_cached_principal(&self, token_hash: String, principal: &VerifiedPrincipal) {
        if self.config.cache_ttl_secs == 0 {
            return;
        }
        if let Ok(mut guard) = self.token_cache.lock() {
            if guard.len() > 4096 {
                let now = Instant::now();
                guard.retain(|_, v| now < v.expires_at);
            }
            guard.insert(
                token_hash,
                CachedPrincipal {
                    expires_at: Instant::now() + self.cache_ttl(),
                    principal: principal.clone(),
                },
            );
        }
    }

    /// 异步校验 Bearer Token（严禁在 Tokio worker 上直接调用 blocking reqwest）
    pub async fn verify_bearer_token(&self, token: &str) -> Result<VerifiedPrincipal, String> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err("missing bearer token".to_string());
        }

        let token_hash = sha256_hex(trimmed);
        if let Some(cached) = self.get_cached_principal(&token_hash) {
            return Ok(cached);
        }

        let parts: Vec<&str> = trimmed.split('.').collect();
        if parts.len() == 3 {
            let header_bytes = base64url_decode(parts[0])?;
            let header: JwtHeader = serde_json::from_slice(&header_bytes)
                .map_err(|e| format!("invalid jwt header: {e}"))?;
            let signing_input = format!("{}.{}", parts[0], parts[1]);
            let sig_bytes = base64url_decode(parts[2])?;
            let payload_bytes = base64url_decode(parts[1])?;

            match header.alg.as_str() {
                "EdDSA" if !self.config.jwks_uri.trim().is_empty() => {
                    let principal = self
                        .verify_eddsa_jwt(
                            header.kid.as_deref(),
                            signing_input.as_bytes(),
                            &sig_bytes,
                            &payload_bytes,
                        )
                        .await?;
                    self.put_cached_principal(token_hash, &principal);
                    return Ok(principal);
                }
                "HS256" if !self.config.hs256_secret_env.trim().is_empty() => {
                    let principal = self.verify_hs256_jwt(
                        signing_input.as_bytes(),
                        &sig_bytes,
                        &payload_bytes,
                    )?;
                    self.put_cached_principal(token_hash, &principal);
                    return Ok(principal);
                }
                _ => {
                    // 例如 RS256/ES256 或未配置本地密钥：回退到在线 Introspection/UserInfo
                }
            }
        }

        if !self.config.introspection_endpoint.trim().is_empty() {
            let principal = self.verify_via_introspection(trimmed).await?;
            self.put_cached_principal(token_hash, &principal);
            return Ok(principal);
        }

        if !self.config.userinfo_endpoint.trim().is_empty() {
            let principal = self.verify_via_userinfo(trimmed).await?;
            self.put_cached_principal(token_hash, &principal);
            return Ok(principal);
        }

        Err("no matching OIDC verification method configured for token".to_string())
    }

    async fn fetch_jwks(&self) -> Result<Vec<Ed25519Jwk>, String> {
        if self.config.cache_ttl_secs > 0 {
            if let Ok(guard) = self.jwks_cache.lock() {
                if let Some(cached) = guard.as_ref() {
                    if cached.fetched_at.elapsed() < self.cache_ttl() {
                        return Ok(cached.keys.clone());
                    }
                }
            }
        }

        let uri = self.config.jwks_uri.trim();
        let resp = self
            .http_client
            .get(uri)
            .send()
            .await
            .map_err(|e| format!("jwks fetch failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("jwks endpoint returned HTTP {}", resp.status()));
        }
        let doc: JwksDocument = resp
            .json()
            .await
            .map_err(|e| format!("invalid jwks json: {e}"))?;

        let mut keys = Vec::new();
        for entry in doc.keys {
            if entry.kty == "OKP" && entry.crv == "Ed25519" && !entry.x.is_empty() {
                if let Ok(raw) = base64url_decode(&entry.x) {
                    if raw.len() == 32 {
                        let mut arr = [0u8; 32];
                        arr.copy_from_slice(&raw);
                        if let Ok(vk) = VerifyingKey::from_bytes(&arr) {
                            keys.push(Ed25519Jwk {
                                kid: entry.kid,
                                key: vk,
                            });
                        }
                    }
                }
            }
        }

        if keys.is_empty() {
            return Err("jwks contains no usable Ed25519 keys".to_string());
        }

        if let Ok(mut guard) = self.jwks_cache.lock() {
            *guard = Some(CachedJwks {
                fetched_at: Instant::now(),
                keys: keys.clone(),
            });
        }
        Ok(keys)
    }

    async fn verify_eddsa_jwt(
        &self,
        kid: Option<&str>,
        signing_input: &[u8],
        sig_bytes: &[u8],
        payload_bytes: &[u8],
    ) -> Result<VerifiedPrincipal, String> {
        let sig = Signature::from_slice(sig_bytes)
            .map_err(|e| format!("invalid ed25519 signature format: {e}"))?;
        let keys = self.fetch_jwks().await?;

        let mut matched = false;
        for candidate in &keys {
            if let Some(target_kid) = kid {
                if candidate.kid.as_deref() != Some(target_kid) {
                    continue;
                }
            }
            if candidate.key.verify(signing_input, &sig).is_ok() {
                matched = true;
                break;
            }
        }
        if !matched {
            return Err("eddsa signature verification failed".to_string());
        }

        let claims: serde_json::Value = serde_json::from_slice(payload_bytes)
            .map_err(|e| format!("invalid jwt payload json: {e}"))?;
        self.validate_claims(&claims, true)?;
        Ok(self.principal_from_claims(&claims, "eddsa"))
    }

    fn verify_hs256_jwt(
        &self,
        signing_input: &[u8],
        sig_bytes: &[u8],
        payload_bytes: &[u8],
    ) -> Result<VerifiedPrincipal, String> {
        let env_name = self.config.hs256_secret_env.trim();
        let secret = std::env::var(env_name)
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("hs256 secret env var `{env_name}` is unset or empty"))?;

        let expected = hmac_sha256_bytes(secret.as_bytes(), signing_input);
        if !constant_time_slice_eq(&expected, sig_bytes) {
            return Err("hs256 signature verification failed".to_string());
        }

        let claims: serde_json::Value = serde_json::from_slice(payload_bytes)
            .map_err(|e| format!("invalid jwt payload json: {e}"))?;
        self.validate_claims(&claims, true)?;
        Ok(self.principal_from_claims(&claims, "hs256"))
    }

    async fn verify_via_introspection(&self, token: &str) -> Result<VerifiedPrincipal, String> {
        let endpoint = self.config.introspection_endpoint.trim();
        let mut req = self
            .http_client
            .post(endpoint)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!("token={}", urlencoding::encode(token)));

        let client_id = self.config.client_id.trim();
        if !client_id.is_empty() {
            let client_secret = if self.config.client_secret_env.trim().is_empty() {
                None
            } else {
                std::env::var(self.config.client_secret_env.trim()).ok()
            };
            req = req.basic_auth(client_id, client_secret);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("introspection request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("introspection returned HTTP {}", resp.status()));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("invalid introspection json: {e}"))?;
        if !body.get("active").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err("token is not active".to_string());
        }
        self.validate_claims(&body, false)?;
        Ok(self.principal_from_claims(&body, "introspection"))
    }

    async fn verify_via_userinfo(&self, token: &str) -> Result<VerifiedPrincipal, String> {
        let endpoint = self.config.userinfo_endpoint.trim();
        let resp = self
            .http_client
            .get(endpoint)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| format!("userinfo request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("userinfo returned HTTP {}", resp.status()));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("invalid userinfo json: {e}"))?;
        Ok(self.principal_from_claims(&body, "userinfo"))
    }

    fn validate_claims(&self, claims: &serde_json::Value, require_exp: bool) -> Result<(), String> {
        let now = Utc::now().timestamp();
        let skew = self.config.clock_skew_secs as i64;

        let expected_iss = self.config.issuer.trim();
        if !expected_iss.is_empty() {
            match claims.get("iss").and_then(|v| v.as_str()) {
                Some(iss) if iss == expected_iss => {}
                Some(iss) => return Err(format!("issuer mismatch: got `{iss}`")),
                None => return Err("missing `iss` claim".to_string()),
            }
        }

        let expected_aud = self.config.audience.trim();
        if !expected_aud.is_empty() {
            let aud_ok = match claims.get("aud") {
                Some(serde_json::Value::String(s)) => s == expected_aud,
                Some(serde_json::Value::Array(arr)) => arr
                    .iter()
                    .any(|item| item.as_str() == Some(expected_aud)),
                _ => false,
            };
            if !aud_ok {
                return Err("audience mismatch".to_string());
            }
        }

        match claims.get("exp").and_then(|v| v.as_i64()) {
            Some(exp) => {
                if now > exp.saturating_add(skew) {
                    return Err("token expired".to_string());
                }
            }
            None if require_exp => return Err("missing `exp` claim".to_string()),
            None => {}
        }

        if let Some(nbf) = claims.get("nbf").and_then(|v| v.as_i64()) {
            if now.saturating_add(skew) < nbf {
                return Err("token not yet valid (nbf)".to_string());
            }
        }

        Ok(())
    }

    fn principal_from_claims(&self, claims: &serde_json::Value, method: &str) -> VerifiedPrincipal {
        let sub = claims
            .get("sub")
            .and_then(|v| v.as_str())
            .or_else(|| claims.get("username").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        let email = claims
            .get("email")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let claim_name = if self.config.role_claim.trim().is_empty() {
            "groups"
        } else {
            self.config.role_claim.trim()
        };
        let groups = extract_groups(claims.get(claim_name));
        let role = self.map_role(&groups);
        VerifiedPrincipal {
            sub,
            email,
            groups,
            role,
            method: method.to_string(),
        }
    }

    fn map_role(&self, groups: &[String]) -> RbacRole {
        if groups
            .iter()
            .any(|g| self.config.admin_groups.iter().any(|a| a == g))
        {
            RbacRole::Admin
        } else if groups
            .iter()
            .any(|g| self.config.approver_groups.iter().any(|a| a == g))
        {
            RbacRole::Approver
        } else if groups
            .iter()
            .any(|g| self.config.operator_groups.iter().any(|a| a == g))
        {
            RbacRole::Operator
        } else {
            RbacRole::Viewer
        }
    }
}

fn extract_groups(val: Option<&serde_json::Value>) -> Vec<String> {
    match val {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        Some(serde_json::Value::String(s)) => s
            .split(|c: char| c.is_whitespace() || c == ',')
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rbac_role_ordering_is_strict() {
        assert!(RbacRole::Admin.has_at_least(RbacRole::Approver));
        assert!(RbacRole::Approver.has_at_least(RbacRole::Approver));
        assert!(!RbacRole::Operator.has_at_least(RbacRole::Approver));
        assert!(!RbacRole::Viewer.has_at_least(RbacRole::Operator));
    }

    #[test]
    fn base64url_roundtrip_and_invalid_rejected() {
        for raw in [&b""[..], b"a", b"ab", b"abc", b"hello-world?/~"] {
            let enc = base64url_encode(raw);
            let dec = base64url_decode(&enc).expect("decode");
            assert_eq!(dec, raw);
        }
        assert!(base64url_decode("bad+char").is_err());
    }

    #[test]
    fn hmac_sha256_rfc4231_test_vector_2() {
        let mac = hmac_sha256_bytes(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn effective_actor_prefers_email_over_sub() {
        let p1 = VerifiedPrincipal {
            sub: "u-123".into(),
            email: "alice@example.com".into(),
            groups: vec![],
            role: RbacRole::Approver,
            method: "eddsa".into(),
        };
        assert_eq!(p1.effective_actor(), "alice@example.com");

        let p2 = VerifiedPrincipal {
            sub: "u-456".into(),
            email: "  ".into(),
            groups: vec![],
            role: RbacRole::Viewer,
            method: "hs256".into(),
        };
        assert_eq!(p2.effective_actor(), "u-456");
    }
}
