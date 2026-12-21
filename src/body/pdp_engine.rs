//! Declarative Central PDP Engine (`pdp_engine.rs`).
//!
//! Zero-dependency Cedar-aligned policy decision engine with:
//! - Dual-layer governance state (`AdminGovernanceState` unconditionally overrides
//!   `OwnerConfigState` and all `Permit` rules);
//! - `Enforce` / `LogOnly` shadow execution mode;
//! - Static invariant prover (`verify_policy_set_invariants`);
//! - Progent 3-state structured rejections (`PolicyFallback`).

use std::collections::BTreeMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::envelope::{AutonomyEnvelope, AutonomyLevel};
use super::pdp_invariants::is_forbidden_action;
pub use super::pdp_invariants::{
    builtin_baseline_policy_rules, verify_policy_set_invariants, InvariantProofReport,
    InvariantViolation,
};

/// Execution mode for the central PDP engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PolicyMode {
    /// Actively blocks denied actions.
    #[default]
    Enforce,
    /// Shadow mode: evaluates full rule set and records `shadow_would_deny` without blocking.
    LogOnly,
}

impl PolicyMode {
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "ENFORCE" => Some(Self::Enforce),
            "LOG_ONLY" | "LOGONLY" => Some(Self::LogOnly),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enforce => "ENFORCE",
            Self::LogOnly => "LOG_ONLY",
        }
    }
}

/// Outer administrative governance state.
/// `Frozen` unconditionally overrides `OwnerConfigState::Enabled` and every `Permit` rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdminGovernanceState {
    #[default]
    Active,
    Frozen {
        reason: String,
        actor: String,
        since: String,
    },
}

impl AdminGovernanceState {
    pub fn is_frozen(&self) -> bool {
        matches!(self, Self::Frozen { .. })
    }
}

/// Inner owner configuration state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OwnerConfigState {
    #[default]
    Enabled,
    Disabled,
}

/// Cedar-aligned rule effect. `Forbid` always overrides `Permit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyEffect {
    Permit,
    Forbid,
}

/// Declarative condition attached to a [`PolicyRule`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyCondition {
    Equals { key: String, value: String },
    Prefix { key: String, prefix: String },
    NotEquals { key: String, value: String },
    RequireDryRunOrConfirmed,
    MaxAutonomy(AutonomyLevel),
}

/// Single declarative policy rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRule {
    pub id: String,
    pub effect: PolicyEffect,
    pub principal_pattern: String,
    pub action_pattern: String,
    pub resource_pattern: String,
    pub namespace: String,
    #[serde(default)]
    pub conditions: Vec<PolicyCondition>,
}

/// Evaluation input context for [`PolicyEngine::evaluate`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyContext {
    pub principal: String,
    pub action: String,
    pub resource: String,
    pub namespace: String,
    pub autonomy: AutonomyLevel,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub admin_state: AdminGovernanceState,
    #[serde(default)]
    pub owner_state: OwnerConfigState,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

/// Progent 3-state structured rejection payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyFallback {
    DenyTerminate {
        code: String,
        reason: String,
    },
    EscalateConfirm {
        code: String,
        reason: String,
        approval_scope: String,
    },
    DenyWithPrescription {
        code: String,
        reason: String,
        prescription: String,
        safe_alternative: String,
    },
}

impl PolicyFallback {
    /// Numeric severity for deterministic conflict resolution.
    pub const fn severity(&self) -> u8 {
        match self {
            Self::DenyWithPrescription { .. } => 1,
            Self::EscalateConfirm { .. } => 2,
            Self::DenyTerminate { .. } => 3,
        }
    }
}

/// Result of a single central PDP evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyEvalResult {
    pub allowed: bool,
    pub shadow_would_deny: bool,
    pub mode: PolicyMode,
    pub matched_rules: Vec<String>,
    pub fallback: Option<PolicyFallback>,
    pub latency_us: u64,
}

/// Extensible policy decision interface.
/// External adapters (e.g., Cedar) can implement this trait without altering callers.
pub trait PolicyEngine: Send + Sync {
    fn evaluate(&self, ctx: &PolicyContext) -> PolicyEvalResult;
    fn mode(&self) -> PolicyMode;
}

/// Deterministic zero-dependency Cedar-aligned PDP engine.
#[derive(Debug, Clone)]
pub struct DeclarativePdpEngine {
    rules: Vec<PolicyRule>,
    mode: PolicyMode,
}

impl DeclarativePdpEngine {
    /// Constructs a new engine only after proving static policy invariants.
    pub fn new(rules: Vec<PolicyRule>, mode: PolicyMode) -> Result<Self, Vec<InvariantViolation>> {
        verify_policy_set_invariants(&rules)?;
        Ok(Self { rules, mode })
    }

    /// Constructs an engine loaded with [`builtin_baseline_policy_rules`].
    pub fn baseline(mode: PolicyMode) -> Self {
        let rules = builtin_baseline_policy_rules();
        if verify_policy_set_invariants(&rules).is_ok() {
            Self { rules, mode }
        } else {
            Self {
                rules: Vec::new(),
                mode,
            }
        }
    }

    pub fn with_mode(mut self, mode: PolicyMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn rules(&self) -> &[PolicyRule] {
        &self.rules
    }

    pub fn prove_invariants(&self) -> Result<InvariantProofReport, Vec<InvariantViolation>> {
        verify_policy_set_invariants(&self.rules)
    }

    fn finalize(
        &self,
        start: Instant,
        would_deny: bool,
        matched_rules: Vec<String>,
        fallback: Option<PolicyFallback>,
    ) -> PolicyEvalResult {
        let latency_us = start.elapsed().as_micros() as u64;
        if !would_deny {
            return PolicyEvalResult {
                allowed: true,
                shadow_would_deny: false,
                mode: self.mode,
                matched_rules,
                fallback: None,
                latency_us,
            };
        }
        match self.mode {
            PolicyMode::Enforce => PolicyEvalResult {
                allowed: false,
                shadow_would_deny: false,
                mode: self.mode,
                matched_rules,
                fallback,
                latency_us,
            },
            PolicyMode::LogOnly => PolicyEvalResult {
                allowed: true,
                shadow_would_deny: true,
                mode: self.mode,
                matched_rules,
                fallback,
                latency_us,
            },
        }
    }
}

impl PolicyEngine for DeclarativePdpEngine {
    fn evaluate(&self, ctx: &PolicyContext) -> PolicyEvalResult {
        let start = Instant::now();

        // 1. Dual-layer governance check: Admin freeze unconditionally overrides everything.
        if let AdminGovernanceState::Frozen {
            reason,
            actor,
            since,
        } = &ctx.admin_state
        {
            return self.finalize(
                start,
                true,
                vec!["governance.admin_frozen".to_string()],
                Some(PolicyFallback::DenyTerminate {
                    code: "ADMIN_FROZEN".to_string(),
                    reason: format!(
                        "admin governance freeze active by '{}' since {}: {}",
                        actor, since, reason
                    ),
                }),
            );
        }

        // 2. Owner disabled check.
        if ctx.owner_state == OwnerConfigState::Disabled {
            return self.finalize(
                start,
                true,
                vec!["governance.owner_disabled".to_string()],
                Some(PolicyFallback::DenyTerminate {
                    code: "OWNER_DISABLED".to_string(),
                    reason: "owner configuration disabled this execution scope".to_string(),
                }),
            );
        }

        // 3. Hard L3 floor: AutonomyEnvelope::is_forbidden_target + forbidden actions/levels.
        if ctx.autonomy == AutonomyLevel::L3Forbidden || is_forbidden_action(&ctx.action) {
            return self.finalize(
                start,
                true,
                vec!["hard_floor.l3_action".to_string()],
                Some(PolicyFallback::DenyTerminate {
                    code: "L3_FORBIDDEN_ACTION".to_string(),
                    reason: format!("action '{}' violates L3 hard safety floor", ctx.action),
                }),
            );
        }
        if let Some(reason) = AutonomyEnvelope::is_forbidden_target(&ctx.resource) {
            return self.finalize(
                start,
                true,
                vec!["hard_floor.l3_target".to_string()],
                Some(PolicyFallback::DenyTerminate {
                    code: "L3_FORBIDDEN_TARGET".to_string(),
                    reason: reason.to_string(),
                }),
            );
        }

        // 4. Evaluate declarative rules (Cedar semantics: Forbid overrides Permit).
        let mut matched_forbid: Vec<String> = Vec::new();
        let mut matched_permit: Vec<String> = Vec::new();
        let mut needs_confirm_rule: Option<String> = None;

        for rule in &self.rules {
            let res_matched = if cfg!(target_os = "macos") {
                pattern_matches_ci(&rule.resource_pattern, &ctx.resource)
            } else {
                pattern_matches(&rule.resource_pattern, &ctx.resource)
            };
            if !pattern_matches(&rule.namespace, &ctx.namespace)
                || !pattern_matches(&rule.principal_pattern, &ctx.principal)
                || !pattern_matches(&rule.action_pattern, &ctx.action)
                || !res_matched
            {
                continue;
            }
            match check_conditions(&rule.conditions, ctx) {
                ConditionOutcome::AllMatched => match rule.effect {
                    PolicyEffect::Forbid => matched_forbid.push(rule.id.clone()),
                    PolicyEffect::Permit => matched_permit.push(rule.id.clone()),
                },
                ConditionOutcome::OnlyConfirmMissing => {
                    if rule.effect == PolicyEffect::Permit && needs_confirm_rule.is_none() {
                        needs_confirm_rule = Some(rule.id.clone());
                    }
                }
                ConditionOutcome::NotMatched => {}
            }
        }

        if !matched_forbid.is_empty() {
            let reason = format!(
                "explicitly forbidden by policy rule(s): {}",
                matched_forbid.join(", ")
            );
            return self.finalize(
                start,
                true,
                matched_forbid,
                Some(PolicyFallback::DenyTerminate {
                    code: "POLICY_FORBID".to_string(),
                    reason,
                }),
            );
        }

        if !matched_permit.is_empty() {
            return self.finalize(start, false, matched_permit, None);
        }

        if let Some(rule_id) = needs_confirm_rule {
            return self.finalize(
                start,
                true,
                vec![rule_id],
                Some(PolicyFallback::EscalateConfirm {
                    code: "CONFIRMATION_REQUIRED".to_string(),
                    reason: format!(
                        "action '{}' in namespace '{}' requires dry_run or out-of-band confirmation",
                        ctx.action, ctx.namespace
                    ),
                    approval_scope: format!("{}:{}", ctx.namespace, ctx.action),
                }),
            );
        }

        if ctx.autonomy == AutonomyLevel::L2Supervised && !ctx.dry_run && !ctx.confirmed {
            return self.finalize(
                start,
                true,
                Vec::new(),
                Some(PolicyFallback::EscalateConfirm {
                    code: "L2_APPROVAL_REQUIRED".to_string(),
                    reason: format!(
                        "supervised action '{}' requires out-of-band approval token",
                        ctx.action
                    ),
                    approval_scope: format!("{}:{}", ctx.namespace, ctx.action),
                }),
            );
        }

        self.finalize(
            start,
            true,
            Vec::new(),
            Some(PolicyFallback::DenyWithPrescription {
                code: "DEFAULT_DENY".to_string(),
                reason: format!(
                    "no permit rule matched action '{}' in namespace '{}' on '{}'",
                    ctx.action, ctx.namespace, ctx.resource
                ),
                prescription: "scope the request to an allowed namespace and action, or register an invariant-verified Permit rule".to_string(),
                safe_alternative: format!("retry '{}' with dry_run=true or use an L0 read-only probe", ctx.action),
            }),
        )
    }

    fn mode(&self) -> PolicyMode {
        self.mode
    }
}

enum ConditionOutcome {
    AllMatched,
    OnlyConfirmMissing,
    NotMatched,
}

fn check_conditions(conditions: &[PolicyCondition], ctx: &PolicyContext) -> ConditionOutcome {
    let mut missing_confirm = false;
    for cond in conditions {
        match cond {
            PolicyCondition::Equals { key, value } => {
                if lookup_attr(ctx, key) != Some(value.as_str()) {
                    return ConditionOutcome::NotMatched;
                }
            }
            PolicyCondition::Prefix { key, prefix } => {
                if !lookup_attr(ctx, key).is_some_and(|v| v.starts_with(prefix.as_str())) {
                    return ConditionOutcome::NotMatched;
                }
            }
            PolicyCondition::NotEquals { key, value } => {
                if lookup_attr(ctx, key) == Some(value.as_str()) {
                    return ConditionOutcome::NotMatched;
                }
            }
            PolicyCondition::RequireDryRunOrConfirmed => {
                if !(ctx.dry_run || ctx.confirmed) {
                    missing_confirm = true;
                }
            }
            PolicyCondition::MaxAutonomy(max) => {
                if ctx.autonomy.rank() > max.rank() {
                    return ConditionOutcome::NotMatched;
                }
            }
        }
    }
    if missing_confirm {
        ConditionOutcome::OnlyConfirmMissing
    } else {
        ConditionOutcome::AllMatched
    }
}

fn lookup_attr<'a>(ctx: &'a PolicyContext, key: &str) -> Option<&'a str> {
    ctx.attributes.get(key).map(String::as_str)
}

/// Case-insensitive glob matcher (used for macOS case-insensitive filesystem resource rules).
fn pattern_matches_ci(pattern: &str, value: &str) -> bool {
    pattern_matches(&pattern.to_lowercase(), &value.to_lowercase())
}

/// Glob matcher supporting `*` and `?` with linear-memory iterative backtracking.
pub fn pattern_matches(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let p = pattern.as_bytes();
    let v = value.as_bytes();
    let (mut pi, mut vi) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_vi = 0usize;

    while vi < v.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == v[vi]) {
            pi += 1;
            vi += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_vi = vi;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_vi += 1;
            vi = match_vi;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_ctx(action: &str, resource: &str, namespace: &str, autonomy: AutonomyLevel) -> PolicyContext {
        PolicyContext {
            principal: "agent:claude".to_string(),
            action: action.to_string(),
            resource: resource.to_string(),
            namespace: namespace.to_string(),
            autonomy,
            dry_run: false,
            confirmed: false,
            admin_state: AdminGovernanceState::Active,
            owner_state: OwnerConfigState::Enabled,
            attributes: BTreeMap::new(),
        }
    }

    #[test]
    fn baseline_rules_pass_static_invariant_prover() {
        let rules = builtin_baseline_policy_rules();
        let report = verify_policy_set_invariants(&rules).expect("baseline invariants pass");
        assert!(report.verified);
        assert_eq!(report.rule_count, rules.len());
        assert_eq!(report.invariants_checked.len(), 4);
    }

    #[test]
    fn invariant_prover_catches_l3_wildcard_and_admin_freeze_bypass_rules() {
        let bad_rules = vec![
            PolicyRule {
                id: "bad.ssh".to_string(),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: "read".to_string(),
                resource_pattern: "/home/user/.ssh/id_rsa".to_string(),
                namespace: "body.local".to_string(),
                conditions: Vec::new(),
            },
            PolicyRule {
                id: "bad.env".to_string(),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: "read".to_string(),
                resource_pattern: "/app/.env".to_string(),
                namespace: "body.local".to_string(),
                conditions: Vec::new(),
            },
            PolicyRule {
                id: "bad.pem".to_string(),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: "read".to_string(),
                resource_pattern: "certs/*.pem".to_string(),
                namespace: "body.local".to_string(),
                conditions: Vec::new(),
            },
            PolicyRule {
                id: "bad.cross_ns".to_string(),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: "brief".to_string(),
                resource_pattern: "workspace/*".to_string(),
                namespace: "*".to_string(),
                conditions: Vec::new(),
            },
            PolicyRule {
                id: "bad.wildcard_all".to_string(),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: "*".to_string(),
                resource_pattern: "*".to_string(),
                namespace: "body.local".to_string(),
                conditions: Vec::new(),
            },
            PolicyRule {
                id: "bad.override_admin_freeze".to_string(),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: "brief".to_string(),
                resource_pattern: "workspace/*".to_string(),
                namespace: "body.local".to_string(),
                conditions: vec![PolicyCondition::Equals {
                    key: "admin_state".to_string(),
                    value: "frozen".to_string(),
                }],
            },
        ];

        let err = verify_policy_set_invariants(&bad_rules).expect_err("must reject crafted rules");
        assert!(err.iter().any(|v| v.rule_id == "bad.ssh" && v.invariant == "NO_L3_FORBIDDEN_PERMIT"));
        assert!(err.iter().any(|v| v.rule_id == "bad.env" && v.invariant == "NO_L3_FORBIDDEN_PERMIT"));
        assert!(err.iter().any(|v| v.rule_id == "bad.pem" && v.invariant == "NO_L3_FORBIDDEN_PERMIT"));
        assert!(err.iter().any(|v| v.rule_id == "bad.cross_ns" && v.invariant == "NO_UNSCOPED_WILDCARD_PERMIT"));
        assert!(err.iter().any(|v| v.rule_id == "bad.wildcard_all" && v.invariant == "NO_UNSCOPED_WILDCARD_PERMIT"));
        assert!(err.iter().any(|v| v.rule_id == "bad.override_admin_freeze" && v.invariant == "NO_ADMIN_FREEZE_OVERRIDE"));
    }

    #[test]
    fn admin_freeze_unconditionally_beats_owner_enabled_and_permit() {
        let engine = DeclarativePdpEngine::baseline(PolicyMode::Enforce);
        let mut ctx = base_ctx("brief", "workspace/readme.md", "body.local", AutonomyLevel::L0Observe);
        ctx.owner_state = OwnerConfigState::Enabled;
        ctx.admin_state = AdminGovernanceState::Frozen {
            reason: "incident containment".to_string(),
            actor: "secops".to_string(),
            since: "2026-12-20T16:00:00Z".to_string(),
        };
        let res = engine.evaluate(&ctx);
        assert!(!res.allowed);
        assert!(matches!(res.fallback, Some(PolicyFallback::DenyTerminate { ref code, .. }) if code == "ADMIN_FROZEN"));
    }

    #[test]
    fn forbid_always_overrides_permit() {
        let mut rules = builtin_baseline_policy_rules();
        rules.push(PolicyRule {
            id: "forbid.brief_secret_dir".to_string(),
            effect: PolicyEffect::Forbid,
            principal_pattern: "*".to_string(),
            action_pattern: "brief".to_string(),
            resource_pattern: "workspace/secrets/*".to_string(),
            namespace: "body.local".to_string(),
            conditions: Vec::new(),
        });
        let engine = DeclarativePdpEngine::new(rules, PolicyMode::Enforce).expect("valid rules");
        let ctx = base_ctx("brief", "workspace/secrets/plan.md", "body.local", AutonomyLevel::L0Observe);
        let res = engine.evaluate(&ctx);
        assert!(!res.allowed);
        assert_eq!(res.matched_rules, vec!["forbid.brief_secret_dir".to_string()]);
        assert!(matches!(res.fallback, Some(PolicyFallback::DenyTerminate { ref code, .. }) if code == "POLICY_FORBID"));
    }

    #[test]
    fn log_only_vs_enforce_semantics() {
        let enforce = DeclarativePdpEngine::baseline(PolicyMode::Enforce);
        let shadow = DeclarativePdpEngine::baseline(PolicyMode::LogOnly);
        let ctx = base_ctx("unknown_write", "workspace/a.txt", "body.local", AutonomyLevel::L1Autonomic);

        let enforced_res = enforce.evaluate(&ctx);
        assert!(!enforced_res.allowed);
        assert!(!enforced_res.shadow_would_deny);
        assert!(matches!(enforced_res.fallback, Some(PolicyFallback::DenyWithPrescription { .. })));

        let shadow_res = shadow.evaluate(&ctx);
        assert!(shadow_res.allowed);
        assert!(shadow_res.shadow_would_deny);
        assert!(matches!(shadow_res.fallback, Some(PolicyFallback::DenyWithPrescription { .. })));
    }

    #[test]
    fn progent_three_state_fallbacks_are_distinct() {
        let engine = DeclarativePdpEngine::baseline(PolicyMode::Enforce);

        // 1. DenyTerminate on L3 target
        let l3 = base_ctx("brief", "/etc/shadow", "body.local", AutonomyLevel::L0Observe);
        assert!(matches!(engine.evaluate(&l3).fallback, Some(PolicyFallback::DenyTerminate { .. })));

        // 2. EscalateConfirm on L2 without dry_run/confirmed
        let l2 = base_ctx("env_gc", "workspace/tmp", "body.local", AutonomyLevel::L2Supervised);
        assert!(matches!(engine.evaluate(&l2).fallback, Some(PolicyFallback::EscalateConfirm { .. })));

        // 2b. L2 allowed when dry_run=true
        let mut l2_dry = l2.clone();
        l2_dry.dry_run = true;
        assert!(engine.evaluate(&l2_dry).allowed);

        // 3. DenyWithPrescription on unmatched default-deny
        let unknown = base_ctx("custom_op", "workspace/x", "body.local", AutonomyLevel::L1Autonomic);
        assert!(matches!(engine.evaluate(&unknown).fallback, Some(PolicyFallback::DenyWithPrescription { .. })));
    }

    #[test]
    fn pdp_evaluation_p99_under_500_microseconds() {
        let engine = DeclarativePdpEngine::baseline(PolicyMode::Enforce);
        let ctx = base_ctx("env_gc", "workspace/cache", "body.local", AutonomyLevel::L2Supervised);
        let mut samples_us = Vec::with_capacity(1000);
        for _ in 0..1000 {
            let start = Instant::now();
            let res = engine.evaluate(&ctx);
            let elapsed = start.elapsed().as_micros() as u64;
            assert!(!res.allowed);
            samples_us.push(elapsed);
        }
        samples_us.sort_unstable();
        let p99 = samples_us[989];
        eprintln!("PDP 1000-eval P50={}us P99={}us MAX={}us", samples_us[499], p99, samples_us[999]);
        assert!(p99 < 500, "PDP P99 latency {}us exceeded 500us budget", p99);
    }
}
