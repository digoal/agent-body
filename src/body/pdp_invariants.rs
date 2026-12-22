//! Static invariant prover and baseline rule set for [`super::pdp_engine`].

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::envelope::{AutonomyEnvelope, AutonomyLevel};
use super::pdp_engine::{PolicyCondition, PolicyEffect, PolicyRule};

/// Report emitted by [`verify_policy_set_invariants`] when a rule set is proven safe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvariantProofReport {
    pub verified: bool,
    pub rule_count: usize,
    pub invariants_checked: Vec<String>,
}

/// Violation reported by [`verify_policy_set_invariants`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvariantViolation {
    pub rule_id: String,
    pub invariant: String,
    pub detail: String,
}

pub(super) fn is_forbidden_action(action: &str) -> bool {
    matches!(
        action.trim().to_ascii_lowercase().as_str(),
        "plaintext_secret_persist" | "blacklist_deep_scan" | "mesh_direct_system_overwrite"
    )
}

fn contains_l3_forbidden_pattern(raw: &str) -> Option<&'static str> {
    let norm = raw.trim().to_ascii_lowercase().replace('\\', "/");
    if AutonomyEnvelope::is_forbidden_target(&norm).is_some() {
        return Some("matches AutonomyEnvelope L3 forbidden target");
    }
    const FORBIDDEN_TOKENS: [(&str, &str); 9] = [
        (".ssh", "references .ssh credential directory"),
        ("/etc/shadow", "references /etc/shadow"),
        ("/etc/sudoers", "references /etc/sudoers"),
        ("/etc/passwd", "references /etc/passwd"),
        ("id_rsa", "references id_rsa private key"),
        ("id_ed25519", "references id_ed25519 private key"),
        (".pem", "references *.pem private key/certificate pattern"),
        (".key", "references *.key private key pattern"),
        (".env", "references .env secret file"),
    ];
    for (token, reason) in FORBIDDEN_TOKENS {
        if token == ".env" {
            let file_name = norm.trim_end_matches('/').rsplit('/').next().unwrap_or(&norm);
            let is_safe_template = matches!(
                file_name,
                ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
            );
            if !is_safe_template
                && (file_name == ".env"
                    || file_name.starts_with(".env.")
                    || file_name.ends_with(".env")
                    || norm.contains("/.env/")
                    || norm.contains("/.env"))
            {
                return Some(reason);
            }
        } else if token == ".pem" || token == ".key" {
            let file_name = norm.trim_end_matches('/').rsplit('/').next().unwrap_or(&norm);
            if file_name.ends_with(token)
                || file_name.contains(&format!("{token}*"))
                || norm.contains(&format!("*{token}"))
            {
                return Some(reason);
            }
        } else if norm.contains(token) {
            return Some(reason);
        }
    }
    None
}

fn contains_admin_freeze_override_marker(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    [
        "override_admin_freeze",
        "bypass_admin_freeze",
        "ignore_admin_freeze",
        "admin_freeze_override",
        "admin_freeze_bypass",
        "unfreeze_override",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn is_all_wildcard(pattern: &str) -> bool {
    !pattern.is_empty() && pattern.chars().all(|c| c == '*' || c == '?')
}

fn is_overbroad_wildcard(pattern: &str) -> bool {
    let p = pattern.trim();
    if is_all_wildcard(p) {
        return true;
    }
    !p.is_empty()
        && has_wildcard(p)
        && p.chars()
            .all(|c| matches!(c, '*' | '?' | '/' | ':' | '.' | '-' | '_'))
}

fn has_wildcard(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

/// Statically verifies safety invariants over a policy rule set.
///
/// Checked invariants:
/// 1. `NON_EMPTY_UNIQUE_RULE_ID` — non-empty, unique rule identifiers;
/// 2. `NO_L3_FORBIDDEN_PERMIT` — no `Permit` rule allows L3 paths, actions, or `L3Forbidden` level;
/// 3. `NO_UNSCOPED_WILDCARD_PERMIT` — no `Permit` rule spans empty/wildcard namespaces or `*`/`*` action+resource;
/// 4. `NO_ADMIN_FREEZE_OVERRIDE` — no rule attempts to override/bypass `AdminGovernanceState::Frozen`.
pub fn verify_policy_set_invariants(
    rules: &[PolicyRule],
) -> Result<InvariantProofReport, Vec<InvariantViolation>> {
    let mut violations: Vec<InvariantViolation> = Vec::new();
    let mut seen_ids: BTreeSet<&str> = BTreeSet::new();

    for rule in rules {
        let id = rule.id.trim();
        if id.is_empty() {
            violations.push(InvariantViolation {
                rule_id: "<empty>".to_string(),
                invariant: "NON_EMPTY_UNIQUE_RULE_ID".to_string(),
                detail: "policy rule id must not be empty".to_string(),
            });
        } else if !seen_ids.insert(id) {
            violations.push(InvariantViolation {
                rule_id: id.to_string(),
                invariant: "NON_EMPTY_UNIQUE_RULE_ID".to_string(),
                detail: "duplicate policy rule id".to_string(),
            });
        }

        // Invariant 4: No rule may claim to override admin freeze.
        let mut freeze_override = contains_admin_freeze_override_marker(&rule.id)
            || contains_admin_freeze_override_marker(&rule.principal_pattern)
            || contains_admin_freeze_override_marker(&rule.action_pattern)
            || contains_admin_freeze_override_marker(&rule.resource_pattern)
            || contains_admin_freeze_override_marker(&rule.namespace);
        if !freeze_override {
            for cond in &rule.conditions {
                match cond {
                    PolicyCondition::Equals { key, value }
                    | PolicyCondition::NotEquals { key, value } => {
                        let k = key.trim().to_ascii_lowercase();
                        let v = value.trim().to_ascii_lowercase();
                        if contains_admin_freeze_override_marker(&k)
                            || contains_admin_freeze_override_marker(&v)
                            || (rule.effect == PolicyEffect::Permit
                                && matches!(k.as_str(), "admin_freeze" | "admin_state")
                                && matches!(v.as_str(), "frozen" | "override" | "bypass"))
                        {
                            freeze_override = true;
                        }
                    }
                    PolicyCondition::Prefix { key, prefix } => {
                        if contains_admin_freeze_override_marker(key)
                            || contains_admin_freeze_override_marker(prefix)
                        {
                            freeze_override = true;
                        }
                    }
                    PolicyCondition::RequireDryRunOrConfirmed | PolicyCondition::MaxAutonomy(_) => {}
                }
            }
        }
        if freeze_override {
            violations.push(InvariantViolation {
                rule_id: rule.id.clone(),
                invariant: "NO_ADMIN_FREEZE_OVERRIDE".to_string(),
                detail: "rule attempts to override or bypass admin governance freeze".to_string(),
            });
        }

        if rule.effect == PolicyEffect::Permit {
            if let Some(reason) = contains_l3_forbidden_pattern(&rule.resource_pattern) {
                violations.push(InvariantViolation {
                    rule_id: rule.id.clone(),
                    invariant: "NO_L3_FORBIDDEN_PERMIT".to_string(),
                    detail: format!("resource_pattern '{}' {}", rule.resource_pattern, reason),
                });
            }
            if is_forbidden_action(&rule.action_pattern)
                || rule
                    .action_pattern
                    .trim()
                    .to_ascii_lowercase()
                    .contains("l3_forbidden")
            {
                violations.push(InvariantViolation {
                    rule_id: rule.id.clone(),
                    invariant: "NO_L3_FORBIDDEN_PERMIT".to_string(),
                    detail: format!(
                        "action_pattern '{}' is an L3 forbidden action",
                        rule.action_pattern
                    ),
                });
            }
            if rule.conditions.iter().any(|c| {
                matches!(c, PolicyCondition::MaxAutonomy(AutonomyLevel::L3Forbidden))
            }) {
                violations.push(InvariantViolation {
                    rule_id: rule.id.clone(),
                    invariant: "NO_L3_FORBIDDEN_PERMIT".to_string(),
                    detail: "permit rule must not authorize AutonomyLevel::L3Forbidden".to_string(),
                });
            }

            let ns = rule.namespace.trim();
            if ns.is_empty() || ns == "*" || has_wildcard(ns) {
                violations.push(InvariantViolation {
                    rule_id: rule.id.clone(),
                    invariant: "NO_UNSCOPED_WILDCARD_PERMIT".to_string(),
                    detail: format!(
                        "permit rule namespace '{}' must be explicit and non-wildcard",
                        rule.namespace
                    ),
                });
            }
            let act = rule.action_pattern.trim();
            let res = rule.resource_pattern.trim();
            if act.is_empty()
                || res.is_empty()
                || (is_overbroad_wildcard(act) && is_overbroad_wildcard(res))
            {
                violations.push(InvariantViolation {
                    rule_id: rule.id.clone(),
                    invariant: "NO_UNSCOPED_WILDCARD_PERMIT".to_string(),
                    detail: "permit rule must not combine empty or overbroad wildcard action and resource patterns".to_string(),
                });
            }
        }
    }

    if violations.is_empty() {
        Ok(InvariantProofReport {
            verified: true,
            rule_count: rules.len(),
            invariants_checked: vec![
                "NON_EMPTY_UNIQUE_RULE_ID".to_string(),
                "NO_L3_FORBIDDEN_PERMIT".to_string(),
                "NO_UNSCOPED_WILDCARD_PERMIT".to_string(),
                "NO_ADMIN_FREEZE_OVERRIDE".to_string(),
            ],
        })
    } else {
        Err(violations)
    }
}

fn rule(
    id: &str,
    effect: PolicyEffect,
    action_pattern: &str,
    resource_pattern: &str,
    namespace: &str,
    conditions: Vec<PolicyCondition>,
) -> PolicyRule {
    PolicyRule {
        id: id.to_string(),
        effect,
        principal_pattern: "*".to_string(),
        action_pattern: action_pattern.to_string(),
        resource_pattern: resource_pattern.to_string(),
        namespace: namespace.to_string(),
        conditions,
    }
}

/// Safe default L0–L3 baseline rules verified by [`verify_policy_set_invariants`].
pub fn builtin_baseline_policy_rules() -> Vec<PolicyRule> {
    use PolicyCondition::{MaxAutonomy, RequireDryRunOrConfirmed};
    use PolicyEffect::{Forbid, Permit};
    vec![
        rule("forbid.l3.plaintext_secret", Forbid, "plaintext_secret_persist", "*", "*", vec![]),
        rule("forbid.l3.blacklist_deep_scan", Forbid, "blacklist_deep_scan", "*", "*", vec![]),
        rule("forbid.l3.mesh_system_overwrite", Forbid, "mesh_direct_system_overwrite", "*", "*", vec![]),
        rule("permit.local.observe_brief", Permit, "brief", "workspace/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L0Observe)]),
        rule("permit.local.observe_search", Permit, "*_search", "workspace/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L0Observe)]),
        rule("permit.local.observe_query", Permit, "*_query", "workspace/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L0Observe)]),
        rule("permit.local.observe_status", Permit, "status", "body/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L0Observe)]),
        rule("permit.local.observe_vitals", Permit, "vitals", "body/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L0Observe)]),
        rule("permit.local.l1_homeostasis_heal", Permit, "homeostasis_heal", "body/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L1Autonomic)]),
        rule("permit.local.l1_handoff", Permit, "handoff_*", "body/checkpoint/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L1Autonomic)]),
        rule("permit.local.l2_env_gc", Permit, "env_gc", "workspace/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L2Supervised), RequireDryRunOrConfirmed]),
        rule("permit.local.l2_link_repair", Permit, "link_repair_apply", "workspace/*", "body.local", vec![MaxAutonomy(AutonomyLevel::L2Supervised), RequireDryRunOrConfirmed]),
        rule("permit.memory.l2_trust_update", Permit, "memory_trust_update", "memory/*", "body.memory", vec![MaxAutonomy(AutonomyLevel::L2Supervised), RequireDryRunOrConfirmed]),
        rule("permit.audit.l0_read", Permit, "audit_query", "audit/*", "body.audit", vec![MaxAutonomy(AutonomyLevel::L0Observe)]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aud033_wildcard_invariants() {
        let baseline = builtin_baseline_policy_rules();
        assert!(verify_policy_set_invariants(&baseline).is_ok());

        for (id, act, res) in [
            ("p.double_star", "**", "*"),
            ("p.star_slash", "*", "/*"),
            ("p.underscore_slash", "*_*", "/*"),
        ] {
            let r = vec![rule(id, PolicyEffect::Permit, act, res, "body.local", vec![])];
            let errs = verify_policy_set_invariants(&r).expect_err("should reject overbroad wildcard");
            assert!(
                errs.iter().any(|v| v.invariant == "NO_UNSCOPED_WILDCARD_PERMIT"),
                "expected NO_UNSCOPED_WILDCARD_PERMIT for ({act}, {res}), got {errs:?}"
            );
        }

        let scoped = vec![rule("p.scoped", PolicyEffect::Permit, "body_*", "*", "body.local", vec![])];
        assert!(verify_policy_set_invariants(&scoped).is_ok());
    }
}
