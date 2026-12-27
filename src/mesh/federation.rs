//! 宿主侧联邦身份与短周期 Ed25519 签名令牌适配器 (`src/mesh/federation.rs`)
//!
//! - 统一复用微内核协议层 `agent_body_protocol::federation` 单一事实源；
//! - 基于已有 `ed25519-dalek` v3 实现无新增依赖的签发、验签与防重放。

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

pub use agent_body_protocol::federation::{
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
