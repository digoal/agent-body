//! 传输无关的联邦身份模型、作用域策略与短周期签名令牌声明
//!
//! - 支持 `spiffe://<trust-domain>/<workload-path>` 与 `oidc://<issuer>/<subject>`；
//! - 内置有界 `ScopePolicy`（上限 100 项）与确定性规范签名序列化；
//! - 提供线程安全、有界的 `NonceReplayCache` 防重放缓存。

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use agent_body_sdk::canonical_json_string;
use serde::{Deserialize, Serialize};

/// 作用域策略列表最大条目数（防策略膨胀 DoS）
pub const MAX_SCOPE_LIST_LEN: usize = 100;

/// 防重放缓存默认最大条目数
pub const DEFAULT_REPLAY_CACHE_CAPACITY: usize = 8192;

/// 联邦身份与令牌校验错误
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

/// 传输无关联邦主体标识（SPIFFE / OIDC）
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
    /// 严格解析 `spiffe://<trust-domain>/<workload-path>` 或 `oidc://<issuer>/<subject>`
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

    /// 序列化为规范 URI 字符串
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

/// XAA 作用域访问控制策略（有界条目数 `<= MAX_SCOPE_LIST_LEN`）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "scopes", rename_all = "snake_case")]
pub enum ScopePolicy {
    AllowAny,
    AllowList(Vec<String>),
    DenyList(Vec<String>),
}

impl ScopePolicy {
    /// 校验策略合法性（条目数上限与非空检查）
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

    /// 判断目标作用域是否被策略放行（越界策略默认 fail-closed）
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

/// 短周期联邦签名令牌声明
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
    /// 生成跨语言、跨顺序确定性的规范待签名字节序列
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

/// 已签名的联邦短周期令牌
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FederatedToken {
    pub claims: FederatedTokenClaims,
    pub signature_hex: String,
}

/// 线程安全、容量有界的 Nonce 防重放缓存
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

    /// 清理过期条目后校验并登记 nonce；若已存在且未过期则返回 `ReplayedNonce`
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

    /// 当前未过期的跟踪条目数
    pub fn len(&self, now_epoch_secs: i64) -> usize {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|_, exp| *exp > now_epoch_secs);
        guard.len()
    }

    /// 是否为空（已清理过期条目）
    pub fn is_empty(&self, now_epoch_secs: i64) -> bool {
        self.len(now_epoch_secs) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn principal_uri_parse_and_reject_invalid() {
        let spiffe = PrincipalId::parse("spiffe://corp.internal/ns/prod/worker-1").unwrap();
        assert_eq!(spiffe.as_uri(), "spiffe://corp.internal/ns/prod/worker-1");

        let oidc = PrincipalId::parse("oidc://idp.example.com/user-42").unwrap();
        assert_eq!(oidc.to_string(), "oidc://idp.example.com/user-42");

        for bad in [
            "",
            "http://example.com/a",
            "spiffe://corp.internal",
            "spiffe://corp.internal/",
            "spiffe://corp.internal/a//b",
            "spiffe://corp.internal/../etc",
            "spiffe://corp.internal/ns/*",
            "oidc://idp.example.com/user 42",
            "oidc:///subject",
        ] {
            assert!(PrincipalId::parse(bad).is_err(), "expected reject for {bad}");
        }
    }

    #[test]
    fn scope_policy_bounds_and_enforcement() {
        let allow = ScopePolicy::AllowList(vec!["mesh:read".to_string(), "lock:claim".to_string()]);
        assert!(allow.validate().is_ok());
        assert!(allow.is_scope_allowed("mesh:read"));
        assert!(!allow.is_scope_allowed("mesh:admin"));

        let deny = ScopePolicy::DenyList(vec!["secret:export".to_string()]);
        assert!(deny.is_scope_allowed("mesh:read"));
        assert!(!deny.is_scope_allowed("secret:export"));

        let oversized = ScopePolicy::AllowList((0..=MAX_SCOPE_LIST_LEN).map(|i| format!("s{i}")).collect());
        assert!(oversized.validate().is_err());
        assert!(!oversized.is_scope_allowed("s0"));
    }

    #[test]
    fn nonce_replay_cache_prunes_and_rejects_replay() {
        let cache = NonceReplayCache::with_capacity(4);
        assert!(cache.check_and_record("n1", 200, 100).is_ok());
        assert!(matches!(
            cache.check_and_record("n1", 200, 150),
            Err(FederationError::ReplayedNonce { .. })
        ));
        assert!(cache.check_and_record("n1", 300, 200).is_ok());
        assert_eq!(cache.len(200), 1);
    }
}
