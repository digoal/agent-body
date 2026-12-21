//! Dual-label Information-Flow Control (CaMeL / FIDES) and opaque `secret_ref://`
//! boundary vault (Microsandbox / Claude Vaults) (`ifc_vault.rs`).
//!
//! Guarantees:
//! - Confidentiality violations are unconditionally denied (confirmation cannot override).
//! - Integrity violations require confirmation when the sink allows it, otherwise deny.
//! - Plaintext secrets never appear in `Debug`, serialization, LLM context, or audit logs.
//! - Domain matching uses strict exact-or-subdomain allowlists with zero DNS resolution.
//! - PID identity verification guards against signaling recycled PIDs (`#2291`).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Required URI scheme prefix for opaque secret handles.
pub const SECRET_REF_PREFIX: &str = "secret_ref://";

/// Placeholder substituted when scrubbing plaintext secrets from context or logs.
pub const REDACTED_SECRET_PLACEHOLDER: &str = "secret_ref://REDACTED";

/// Confidentiality lattice level (`Public < Internal < Secret`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidentiality {
    Public = 0,
    Internal = 1,
    Secret = 2,
}

/// Integrity lattice level (`UntrustedExternal < TrustedUser < TrustedSystem`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Integrity {
    UntrustedExternal = 0,
    TrustedUser = 1,
    TrustedSystem = 2,
}

/// Dual taint label attached to values flowing through the agent runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaintLabel {
    pub confidentiality: Confidentiality,
    pub integrity: Integrity,
    pub origin: String,
}

impl TaintLabel {
    fn new(confidentiality: Confidentiality, integrity: Integrity, origin: impl Into<String>) -> Self {
        Self { confidentiality, integrity, origin: origin.into() }
    }

    pub fn public_user() -> Self { Self::new(Confidentiality::Public, Integrity::TrustedUser, "user") }
    pub fn trusted_system() -> Self { Self::new(Confidentiality::Public, Integrity::TrustedSystem, "system") }
    pub fn internal(origin: impl Into<String>) -> Self { Self::new(Confidentiality::Internal, Integrity::TrustedSystem, origin) }
    pub fn untrusted_external(origin: impl Into<String>) -> Self { Self::new(Confidentiality::Public, Integrity::UntrustedExternal, origin) }
    pub fn secret(origin: impl Into<String>) -> Self { Self::new(Confidentiality::Secret, Integrity::TrustedSystem, origin) }

    /// Lattice join: `max(confidentiality)`, `min(integrity)`, deduplicated combined origin.
    pub fn join(&self, other: &Self) -> Self {
        Self {
            confidentiality: self.confidentiality.max(other.confidentiality),
            integrity: self.integrity.min(other.integrity),
            origin: combine_origins(&self.origin, &other.origin),
        }
    }
}

fn combine_origins(left: &str, right: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for raw in left.split('+').chain(right.split('+')) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !parts.contains(&trimmed) {
            parts.push(trimmed);
        }
    }
    if parts.is_empty() { "unknown".to_string() } else { parts.join("+") }
}

/// Flow policy for a destination sink.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinkPolicy {
    pub name: String,
    pub max_confidentiality: Confidentiality,
    pub min_integrity: Integrity,
    pub requires_sanitization_or_confirm: bool,
}

impl SinkPolicy {
    fn new(name: &str, max_confidentiality: Confidentiality, min_integrity: Integrity, requires_confirm: bool) -> Self {
        Self { name: name.to_string(), max_confidentiality, min_integrity, requires_sanitization_or_confirm: requires_confirm }
    }

    pub fn public_egress() -> Self { Self::new("public_egress", Confidentiality::Public, Integrity::TrustedUser, false) }
    pub fn l2_execution() -> Self { Self::new("l2_execution", Confidentiality::Internal, Integrity::TrustedUser, true) }
    pub fn l3_execution() -> Self { Self::new("l3_execution", Confidentiality::Internal, Integrity::TrustedSystem, false) }
    pub fn internal_log() -> Self { Self::new("internal_log", Confidentiality::Internal, Integrity::UntrustedExternal, false) }
}

/// Decision emitted by [`evaluate_information_flow`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowDecision {
    Allow,
    RequireConfirm { reason: String },
    Deny { code: String, reason: String },
}

/// Evaluates whether data carrying `source` taint may flow into `sink`.
///
/// Confidentiality violations always return [`FlowDecision::Deny`] and can never be
/// overridden by `human_confirmed`.
pub fn evaluate_information_flow(
    source: &TaintLabel,
    sink: &SinkPolicy,
    human_confirmed: bool,
) -> FlowDecision {
    if source.confidentiality > sink.max_confidentiality {
        return FlowDecision::Deny {
            code: "IFC_CONFIDENTIALITY_VIOLATION".to_string(),
            reason: format!(
                "source confidentiality {:?} (origin='{}') exceeds sink '{}' limit {:?}",
                source.confidentiality, source.origin, sink.name, sink.max_confidentiality
            ),
        };
    }
    if source.integrity < sink.min_integrity {
        if sink.requires_sanitization_or_confirm {
            if !human_confirmed {
                return FlowDecision::RequireConfirm {
                    reason: format!(
                        "source integrity {:?} (origin='{}') is below sink '{}' requirement {:?}; explicit human confirmation required",
                        source.integrity, source.origin, sink.name, sink.min_integrity
                    ),
                };
            }
            return FlowDecision::Allow;
        }
        return FlowDecision::Deny {
            code: "IFC_INTEGRITY_VIOLATION".to_string(),
            reason: format!(
                "source integrity {:?} (origin='{}') violates sink '{}' minimum {:?}",
                source.integrity, source.origin, sink.name, sink.min_integrity
            ),
        };
    }
    FlowDecision::Allow
}

/// Source backing an opaque vault secret.
/// Deliberately never derives `Serialize`/`Deserialize` and always redacts in `Debug`.
#[derive(Clone)]
pub enum SecretValueSource {
    Inline(String),
    EnvVar(String),
}

impl fmt::Debug for SecretValueSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inline(_) => f.write_str("SecretValueSource::Inline(<REDACTED>)"),
            Self::EnvVar(_) => f.write_str("SecretValueSource::EnvVar(<REDACTED>)"),
        }
    }
}

/// Binding linking an opaque `secret_ref://<key>` handle to strict domain/header allowlists.
/// Deliberately never derives `Serialize`/`Deserialize` and always redacts in `Debug`.
#[derive(Clone)]
pub struct SecretBinding {
    pub key: String,
    pub allowed_domains: Vec<String>,
    pub allowed_headers: Vec<String>,
    value_source: SecretValueSource,
}

impl SecretBinding {
    pub fn inline(
        key: impl Into<String>,
        allowed_domains: Vec<String>,
        allowed_headers: Vec<String>,
        value: impl Into<String>,
    ) -> Self {
        Self { key: key.into(), allowed_domains, allowed_headers, value_source: SecretValueSource::Inline(value.into()) }
    }

    pub fn from_env(
        key: impl Into<String>,
        allowed_domains: Vec<String>,
        allowed_headers: Vec<String>,
        env_var: impl Into<String>,
    ) -> Self {
        Self { key: key.into(), allowed_domains, allowed_headers, value_source: SecretValueSource::EnvVar(env_var.into()) }
    }
}

impl fmt::Debug for SecretBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretBinding")
            .field("key", &self.key)
            .field("allowed_domains", &self.allowed_domains)
            .field("allowed_headers", &self.allowed_headers)
            .field("value_source", &"<REDACTED>")
            .finish()
    }
}

/// Errors produced by [`BoundarySecretVault`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    InvalidHandle(String),
    NotFound(String),
    DomainNotAllowed { key: String, domain: String },
    HeaderNotAllowed { key: String, header: String },
    EnvMissing(String),
    EmptySecret(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHandle(msg) => write!(f, "invalid secret handle or binding: {msg}"),
            Self::NotFound(key) => write!(f, "secret handle '{key}' not found in vault"),
            Self::DomainNotAllowed { key, domain } => write!(f, "secret '{key}' is not allowed for domain '{domain}'"),
            Self::HeaderNotAllowed { key, header } => write!(f, "secret '{key}' is not allowed for header '{header}'"),
            Self::EnvMissing(var) => write!(f, "environment variable '{var}' is missing"),
            Self::EmptySecret(key) => write!(f, "resolved secret for '{key}' is empty"),
        }
    }
}

impl std::error::Error for VaultError {}

/// Resolved secret scoped exclusively to boundary header injection.
#[derive(Clone)]
pub struct ResolvedHeaderSecret {
    key: String,
    domain: String,
    header: String,
    value: String,
}

impl ResolvedHeaderSecret {
    pub fn key(&self) -> &str { &self.key }
    pub fn domain(&self) -> &str { &self.domain }
    pub fn header(&self) -> &str { &self.header }
    /// Exposes plaintext strictly for outbound HTTP header injection at the boundary.
    pub fn expose_for_boundary_header(&self) -> &str { &self.value }
}

impl fmt::Debug for ResolvedHeaderSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedHeaderSecret")
            .field("key", &self.key)
            .field("domain", &self.domain)
            .field("header", &self.header)
            .field("value", &"<REDACTED>")
            .finish()
    }
}

/// Boundary vault resolving `secret_ref://<key>` handles with zero DNS lookups.
#[derive(Clone, Default)]
pub struct BoundarySecretVault {
    bindings: BTreeMap<String, SecretBinding>,
}

impl fmt::Debug for BoundarySecretVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoundarySecretVault")
            .field("keys", &self.bindings.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl BoundarySecretVault {
    pub fn new() -> Self { Self::default() }
    pub fn binding_count(&self) -> usize { self.bindings.len() }
    pub fn list_keys(&self) -> Vec<&str> { self.bindings.keys().map(String::as_str).collect() }

    /// Registers a secret binding after validating key, domain allowlist, and header allowlist.
    pub fn register(&mut self, binding: SecretBinding) -> Result<(), VaultError> {
        let key = binding.key.trim();
        if key.is_empty() || key.contains("://") || key.contains("..") || key.chars().any(char::is_whitespace) {
            return Err(VaultError::InvalidHandle(format!("invalid vault key '{key}'")));
        }
        if binding.allowed_domains.is_empty() {
            return Err(VaultError::InvalidHandle(format!("vault key '{key}' must specify at least one allowed domain")));
        }
        let mut normalized_domains = Vec::with_capacity(binding.allowed_domains.len());
        for raw_domain in &binding.allowed_domains {
            let domain = normalize_domain(raw_domain).ok_or_else(|| {
                VaultError::InvalidHandle(format!("invalid or wildcard allowed domain '{raw_domain}' for key '{key}'"))
            })?;
            normalized_domains.push(domain);
        }
        if binding.allowed_headers.is_empty() {
            return Err(VaultError::InvalidHandle(format!("vault key '{key}' must specify at least one allowed header")));
        }
        let mut normalized_headers = Vec::with_capacity(binding.allowed_headers.len());
        for raw_header in &binding.allowed_headers {
            let header = raw_header.trim().to_ascii_lowercase();
            if header.is_empty() || header.contains('*') || header.contains(':') || header.chars().any(char::is_whitespace) {
                return Err(VaultError::InvalidHandle(format!("invalid allowed header '{raw_header}' for key '{key}'")));
            }
            normalized_headers.push(header);
        }
        if let SecretValueSource::Inline(ref val) = binding.value_source {
            if val.is_empty() {
                return Err(VaultError::EmptySecret(key.to_string()));
            }
        }
        self.bindings.insert(key.to_string(), SecretBinding {
            key: key.to_string(),
            allowed_domains: normalized_domains,
            allowed_headers: normalized_headers,
            value_source: binding.value_source,
        });
        Ok(())
    }

    /// Resolves `secret_ref://<key>` only when `target_domain` and `target_header` match
    /// the binding's strict allowlists. Performs zero DNS resolution.
    pub fn resolve_for_egress(
        &self,
        secret_ref: &str,
        target_domain: &str,
        target_header: &str,
    ) -> Result<ResolvedHeaderSecret, VaultError> {
        let Some(rest) = secret_ref.trim().strip_prefix(SECRET_REF_PREFIX) else {
            return Err(VaultError::InvalidHandle(format!("expected '{SECRET_REF_PREFIX}<key>' handle")));
        };
        let key = rest.trim();
        if key.is_empty() || key.chars().any(char::is_whitespace) || key.contains("..") {
            return Err(VaultError::InvalidHandle(format!("malformed vault key in '{secret_ref}'")));
        }
        let binding = self.bindings.get(key).ok_or_else(|| VaultError::NotFound(key.to_string()))?;
        let norm_domain = normalize_domain(target_domain).ok_or_else(|| VaultError::DomainNotAllowed {
            key: key.to_string(),
            domain: target_domain.to_string(),
        })?;
        if !binding.allowed_domains.iter().any(|allowed| domain_matches_allowlist(&norm_domain, allowed)) {
            return Err(VaultError::DomainNotAllowed {
                key: key.to_string(),
                domain: target_domain.to_string(),
            });
        }
        let norm_header = target_header.trim().to_ascii_lowercase();
        if !binding.allowed_headers.iter().any(|h| h == &norm_header) {
            return Err(VaultError::HeaderNotAllowed {
                key: key.to_string(),
                header: target_header.to_string(),
            });
        }
        let value = resolve_source_value(key, &binding.value_source)?;
        Ok(ResolvedHeaderSecret { key: key.to_string(), domain: norm_domain, header: norm_header, value })
    }

    /// Replaces any registered plaintext secret (length >= 4) in `input` with [`REDACTED_SECRET_PLACEHOLDER`].
    pub fn scrub_context_payload(&self, input: &str) -> String {
        let mut secrets: Vec<String> = self
            .bindings
            .iter()
            .filter_map(|(key, b)| resolve_source_value(key, &b.value_source).ok().filter(|s| s.len() >= 4))
            .collect();
        if secrets.is_empty() {
            return input.to_string();
        }
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        secrets.dedup();
        let mut out = input.to_string();
        for secret in &secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTED_SECRET_PLACEHOLDER);
            }
        }
        out
    }
}

fn resolve_source_value(key: &str, source: &SecretValueSource) -> Result<String, VaultError> {
    let val = match source {
        SecretValueSource::Inline(v) => v.clone(),
        SecretValueSource::EnvVar(var) => std::env::var(var).map_err(|_| VaultError::EnvMissing(var.clone()))?,
    };
    if val.is_empty() { Err(VaultError::EmptySecret(key.to_string())) } else { Ok(val) }
}

fn parse_domain_and_port(raw: &str) -> Option<(String, Option<u16>)> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| matches!(c, '*' | '@' | '/' | '\\' | '?' | '#') || c.is_whitespace())
    {
        return None;
    }
    let (host_raw, port) = match trimmed.split_once(':') {
        Some((h, port_str))
            if !h.is_empty() && !port_str.is_empty() && port_str.chars().all(|c| c.is_ascii_digit()) =>
        {
            let p = port_str.parse::<u16>().ok()?;
            if p == 0 {
                return None;
            }
            (h, Some(p))
        }
        Some(_) => return None,
        None => (trimmed.as_str(), None),
    };
    let host = host_raw.trim_end_matches('.');
    if host.is_empty() || host.starts_with('.') || host.contains("..") {
        None
    } else {
        Some((host.to_string(), port))
    }
}

fn normalize_domain(raw: &str) -> Option<String> {
    let (host, port) = parse_domain_and_port(raw)?;
    match port {
        Some(p) => Some(format!("{}:{}", host, p)),
        None => Some(host),
    }
}

fn domain_matches_allowlist(target: &str, allowed: &str) -> bool {
    let (Some((th, tp)), Some((ah, ap))) =
        (parse_domain_and_port(target), parse_domain_and_port(allowed))
    else {
        return false;
    };
    let host_ok = th == ah
        || th
            .strip_suffix(ah.as_str())
            .is_some_and(|prefix| prefix.ends_with('.') && prefix.len() > 1);
    if !host_ok {
        return false;
    }
    match (tp, ap) {
        (Some(tport), Some(aport)) => tport == aport,
        (None, Some(443)) => true,
        (None, Some(_)) => false,
        (_, None) => true,
    }
}

/// Process identity tuple guarding against PID recycling (Microsandbox `#2291`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PidIdentity {
    pub pid: u32,
    pub start_time_secs: u64,
}

/// Verifies both PID and start timestamp match before sending any OS signal.
pub fn verify_pid_identity(expected: &PidIdentity, observed: &PidIdentity) -> Result<(), &'static str> {
    if expected.pid == 0 || observed.pid == 0 {
        return Err("invalid zero PID identity");
    }
    if expected.start_time_secs == 0 || observed.start_time_secs == 0 {
        return Err("missing PID start timestamp");
    }
    if expected.pid != observed.pid {
        return Err("PID mismatch");
    }
    if expected.start_time_secs != observed.start_time_secs {
        return Err("PID start_time_secs mismatch (possible PID recycling)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taint_lattice_join_and_flow_decisions() {
        let joined = TaintLabel::trusted_system()
            .join(&TaintLabel::untrusted_external("web"))
            .join(&TaintLabel::secret("vault"));
        assert_eq!(joined.confidentiality, Confidentiality::Secret);
        assert_eq!(joined.integrity, Integrity::UntrustedExternal);
        assert!(joined.origin.contains("system") && joined.origin.contains("web") && joined.origin.contains("vault"));

        assert!(matches!(
            evaluate_information_flow(&joined, &SinkPolicy::public_egress(), true),
            FlowDecision::Deny { ref code, .. } if code == "IFC_CONFIDENTIALITY_VIOLATION"
        ));
        let untrusted = TaintLabel::untrusted_external("tool_output");
        assert!(matches!(
            evaluate_information_flow(&untrusted, &SinkPolicy::l2_execution(), false),
            FlowDecision::RequireConfirm { .. }
        ));
        assert_eq!(evaluate_information_flow(&untrusted, &SinkPolicy::l2_execution(), true), FlowDecision::Allow);
        assert!(matches!(
            evaluate_information_flow(&untrusted, &SinkPolicy::l3_execution(), true),
            FlowDecision::Deny { ref code, .. } if code == "IFC_INTEGRITY_VIOLATION"
        ));
    }

    #[test]
    fn vault_domain_header_scrub_and_debug_redaction() {
        let mut vault = BoundarySecretVault::new();
        let raw_secret = "sk-live-super-secret-token-9999";
        let binding = SecretBinding::inline(
            "openai_prod",
            vec!["api.example.com:443".to_string()],
            vec!["Authorization".to_string()],
            raw_secret,
        );
        assert!(!format!("{binding:?}").contains(raw_secret));
        vault.register(binding).unwrap();
        assert!(!format!("{vault:?}").contains(raw_secret));

        let ok = vault.resolve_for_egress("secret_ref://openai_prod", "SUB.API.EXAMPLE.COM:443", "authorization").unwrap();
        assert!(!format!("{ok:?}").contains(raw_secret));
        assert_eq!(ok.expose_for_boundary_header(), raw_secret);

        assert!(matches!(
            vault.resolve_for_egress("secret_ref://openai_prod", "evil-api.example.com", "Authorization"),
            Err(VaultError::DomainNotAllowed { .. })
        ));
        assert!(matches!(
            vault.resolve_for_egress("secret_ref://openai_prod", "api.example.com", "X-Leak"),
            Err(VaultError::HeaderNotAllowed { .. })
        ));
        assert!(matches!(
            vault.register(SecretBinding::inline("bad", vec!["*.example.com".to_string()], vec!["Authorization".to_string()], "abcd1234")),
            Err(VaultError::InvalidHandle(_))
        ));

        let scrubbed = vault.scrub_context_payload(&format!("hdr: Bearer {raw_secret}"));
        assert!(!scrubbed.contains(raw_secret) && scrubbed.contains(REDACTED_SECRET_PLACEHOLDER));
    }

    #[test]
    fn ifc_vault_enforces_port_downgrade_rules() {
        let mut vault = BoundarySecretVault::new();
        vault.register(SecretBinding::inline(
            "tls_only",
            vec!["api.example.com:443".to_string()],
            vec!["Authorization".to_string()],
            "secret-tls-1234",
        )).unwrap();
        vault.register(SecretBinding::inline(
            "custom_port",
            vec!["svc.internal:8443".to_string()],
            vec!["Authorization".to_string()],
            "secret-8443-1234",
        )).unwrap();
        vault.register(SecretBinding::inline(
            "any_port",
            vec!["any.example.com".to_string()],
            vec!["Authorization".to_string()],
            "secret-any-1234",
        )).unwrap();

        assert!(vault.resolve_for_egress("secret_ref://tls_only", "api.example.com", "Authorization").is_ok());
        assert!(vault.resolve_for_egress("secret_ref://tls_only", "api.example.com:80", "Authorization").is_err());
        assert!(vault.resolve_for_egress("secret_ref://custom_port", "svc.internal", "Authorization").is_err());
        assert!(vault.resolve_for_egress("secret_ref://custom_port", "svc.internal:8443", "Authorization").is_ok());
        assert!(vault.resolve_for_egress("secret_ref://any_port", "any.example.com:9000", "Authorization").is_ok());
    }

    #[test]
    fn pid_identity_rejects_recycled_process() {
        let expected = PidIdentity { pid: 4242, start_time_secs: 1_700_000_000 };
        assert!(verify_pid_identity(&expected, &expected).is_ok());
        assert!(verify_pid_identity(&expected, &PidIdentity { pid: 4242, start_time_secs: 1_700_000_005 }).is_err());
        assert!(verify_pid_identity(&expected, &PidIdentity { pid: 9999, start_time_secs: 1_700_000_000 }).is_err());
    }
}
