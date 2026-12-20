//! 宿主侧联邦身份与短周期 Ed25519 签名令牌适配器 (`src/mesh/federation.rs`)
//!
//! - 启用 `--features kernel-runtime` 时直接复用微内核协议层 `agent_body_protocol::federation`；
//! - 默认构建下提供语义完全一致的薄适配器；
//! - 基于已有 `ed25519-dalek` v3 实现无新增依赖的签发、验签与防重放。

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

#[cfg(feature = "kernel-runtime")]
pub use agent_body_protocol::federation::{
    FederatedToken, FederatedTokenClaims, FederationError, NonceReplayCache, PrincipalId,
    ScopePolicy, DEFAULT_REPLAY_CACHE_CAPACITY, MAX_SCOPE_LIST_LEN,
};

#[cfg(not(feature = "kernel-runtime"))]
mod adapter {
    use std::collections::HashMap;
    use std::fmt;
    use std::sync::Mutex;

    use agent_body_sdk::canonical_json_string;
    use serde::{Deserialize, Serialize};

    pub const MAX_SCOPE_LIST_LEN: usize = 100;
    pub const DEFAULT_REPLAY_CACHE_CAPACITY: usize = 8192;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub enum FederationError {
        InvalidUri { uri: String, reason: String },
        InvalidScopePolicy { reason: String },
        InvalidClaims { reason: String },
        Expired { expires_at: i64, now: i64 },
        NotYetValid { issued_at: i64, now: i64 },
        BadAudience { expected: String, actual: String },
        ScopeDenied { scope: String, reason: String },
        BadSignature { reason: String },
        ReplayedNonce { nonce: String },
        MalformedHex { reason: String },
    }

    impl fmt::Display for FederationError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                FederationError::InvalidUri { uri, reason } => {
                    write!(f, "invalid principal URI '{}': {}", uri, reason)
                }
                FederationError::InvalidScopePolicy { reason } => {
                    write!(f, "invalid scope policy: {}", reason)
                }
                FederationError::InvalidClaims { reason } => {
                    write!(f, "invalid token claims: {}", reason)
                }
                FederationError::Expired { expires_at, now } => {
                    write!(f, "federated token expired (expires_at={}, now={})", expires_at, now)
                }
                FederationError::NotYetValid { issued_at, now } => {
                    write!(f, "federated token not yet valid (issued_at={}, now={})", issued_at, now)
                }
                FederationError::BadAudience { expected, actual } => {
                    write!(f, "bad token audience: expected '{}', got '{}'", expected, actual)
                }
                FederationError::ScopeDenied { scope, reason } => {
                    write!(f, "scope '{}' denied: {}", scope, reason)
                }
                FederationError::BadSignature { reason } => {
                    write!(f, "invalid token signature: {}", reason)
                }
                FederationError::ReplayedNonce { nonce } => {
                    write!(f, "replayed token nonce '{}'", nonce)
                }
                FederationError::MalformedHex { reason } => {
                    write!(f, "malformed signature hex: {}", reason)
                }
            }
        }
    }

    impl std::error::Error for FederationError {}

    #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(tag = "scheme", rename_all = "snake_case")]
    pub enum PrincipalId {
        Spiffe {
            trust_domain: String,
            path: String,
        },
        Oidc {
            issuer: String,
            subject: String,
        },
    }

    fn validate_segment_rules(raw: &str, uri: &str, label: &str) -> Result<(), FederationError> {
        if raw.is_empty() {
            return Err(FederationError::InvalidUri {
                uri: uri.to_string(),
                reason: format!("{} must not be empty", label),
            });
        }
        if raw.chars().any(|c| c.is_whitespace()) {
            return Err(FederationError::InvalidUri {
                uri: uri.to_string(),
                reason: format!("{} must not contain whitespace", label),
            });
        }
        if raw.contains('*') {
            return Err(FederationError::InvalidUri {
                uri: uri.to_string(),
                reason: format!("{} must not contain wildcard '*'", label),
            });
        }
        for seg in raw.split('/') {
            if seg.is_empty() {
                return Err(FederationError::InvalidUri {
                    uri: uri.to_string(),
                    reason: format!("{} contains empty path segment", label),
                });
            }
            if seg == ".." || seg == "." {
                return Err(FederationError::InvalidUri {
                    uri: uri.to_string(),
                    reason: format!("{} must not contain dot traversal segment '{}'", label, seg),
                });
            }
        }
        Ok(())
    }

    impl PrincipalId {
        pub fn parse(raw: &str) -> Result<Self, FederationError> {
            if raw.is_empty() || raw.chars().any(|c| c.is_whitespace()) {
                return Err(FederationError::InvalidUri {
                    uri: raw.to_string(),
                    reason: "URI must be non-empty and contain no whitespace".to_string(),
                });
            }

            if let Some(rest) = raw.strip_prefix("spiffe://") {
                let Some((domain, path)) = rest.split_once('/') else {
                    return Err(FederationError::InvalidUri {
                        uri: raw.to_string(),
                        reason: "SPIFFE URI must include both trust domain and workload path"
                            .to_string(),
                    });
                };
                validate_segment_rules(domain, raw, "trust_domain")?;
                if domain.contains('/') {
                    return Err(FederationError::InvalidUri {
                        uri: raw.to_string(),
                        reason: "trust_domain must be a single authority segment".to_string(),
                    });
                }
                validate_segment_rules(path, raw, "workload path")?;
                return Ok(PrincipalId::Spiffe {
                    trust_domain: domain.to_string(),
                    path: path.to_string(),
                });
            }

            if let Some(rest) = raw.strip_prefix("oidc://") {
                let Some((issuer, subject)) = rest.split_once('/') else {
                    return Err(FederationError::InvalidUri {
                        uri: raw.to_string(),
                        reason: "OIDC URI must include both issuer and subject".to_string(),
                    });
                };
                validate_segment_rules(issuer, raw, "issuer")?;
                validate_segment_rules(subject, raw, "subject")?;
                return Ok(PrincipalId::Oidc {
                    issuer: issuer.to_string(),
                    subject: subject.to_string(),
                });
            }

            Err(FederationError::InvalidUri {
                uri: raw.to_string(),
                reason: "unsupported scheme; expected 'spiffe://' or 'oidc://'".to_string(),
            })
        }

        pub fn as_uri(&self) -> String {
            match self {
                PrincipalId::Spiffe { trust_domain, path } => {
                    format!("spiffe://{}/{}", trust_domain, path)
                }
                PrincipalId::Oidc { issuer, subject } => {
                    format!("oidc://{}/{}", issuer, subject)
                }
            }
        }
    }

    impl fmt::Display for PrincipalId {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.as_uri())
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "mode", content = "scopes", rename_all = "snake_case")]
    pub enum ScopePolicy {
        AllowAny,
        AllowList(Vec<String>),
        DenyList(Vec<String>),
    }

    impl ScopePolicy {
        pub fn validate(&self) -> Result<(), FederationError> {
            let items = match self {
                ScopePolicy::AllowAny => return Ok(()),
                ScopePolicy::AllowList(list) | ScopePolicy::DenyList(list) => list,
            };
            if items.len() > MAX_SCOPE_LIST_LEN {
                return Err(FederationError::InvalidScopePolicy {
                    reason: format!(
                        "scope list length {} exceeds max {}",
                        items.len(),
                        MAX_SCOPE_LIST_LEN
                    ),
                });
            }
            for item in items {
                if item.trim().is_empty() {
                    return Err(FederationError::InvalidScopePolicy {
                        reason: "scope list must not contain empty entries".to_string(),
                    });
                }
            }
            Ok(())
        }

        pub fn is_scope_allowed(&self, scope: &str) -> bool {
            if scope.trim().is_empty() || self.validate().is_err() {
                return false;
            }
            match self {
                ScopePolicy::AllowAny => true,
                ScopePolicy::AllowList(list) => list.iter().any(|s| s == scope),
                ScopePolicy::DenyList(list) => !list.iter().any(|s| s == scope),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct FederatedTokenClaims {
        pub principal: PrincipalId,
        pub audience: String,
        pub scopes: Vec<String>,
        pub issued_at: i64,
        pub expires_at: i64,
        pub nonce: String,
    }

    impl FederatedTokenClaims {
        pub fn canonical_signing_bytes(&self) -> Vec<u8> {
            let mut sorted_scopes = self.scopes.clone();
            sorted_scopes.sort();
            let value = serde_json::json!({
                "principal": self.principal.as_uri(),
                "audience": self.audience,
                "scopes": sorted_scopes,
                "issued_at": self.issued_at,
                "expires_at": self.expires_at,
                "nonce": self.nonce,
            });
            canonical_json_string(&value).into_bytes()
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct FederatedToken {
        pub claims: FederatedTokenClaims,
        pub signature_hex: String,
    }

    #[derive(Debug)]
    pub struct NonceReplayCache {
        max_entries: usize,
        entries: Mutex<HashMap<String, i64>>,
    }

    impl Default for NonceReplayCache {
        fn default() -> Self {
            Self::with_capacity(DEFAULT_REPLAY_CACHE_CAPACITY)
        }
    }

    impl NonceReplayCache {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn with_capacity(max_entries: usize) -> Self {
            Self {
                max_entries: max_entries.max(1),
                entries: Mutex::new(HashMap::new()),
            }
        }

        pub fn check_and_record(
            &self,
            nonce: &str,
            expires_at: i64,
            now_epoch_secs: i64,
        ) -> Result<(), FederationError> {
            if nonce.trim().is_empty() {
                return Err(FederationError::InvalidClaims {
                    reason: "nonce must not be empty".to_string(),
                });
            }
            let mut guard = self
                .entries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.retain(|_, exp| *exp > now_epoch_secs);

            if let Some(&exp) = guard.get(nonce) {
                if exp > now_epoch_secs {
                    return Err(FederationError::ReplayedNonce {
                        nonce: nonce.to_string(),
                    });
                }
            }

            if guard.len() >= self.max_entries {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, exp)| *exp)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(nonce.to_string(), expires_at);
            Ok(())
        }

        pub fn len(&self, now_epoch_secs: i64) -> usize {
            let mut guard = self
                .entries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.retain(|_, exp| *exp > now_epoch_secs);
            guard.len()
        }

        pub fn is_empty(&self, now_epoch_secs: i64) -> bool {
            self.len(now_epoch_secs) == 0
        }
    }
}

#[cfg(not(feature = "kernel-runtime"))]
pub use adapter::{
    FederatedToken, FederatedTokenClaims, FederationError, NonceReplayCache, PrincipalId,
    ScopePolicy, DEFAULT_REPLAY_CACHE_CAPACITY, MAX_SCOPE_LIST_LEN,
};

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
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
