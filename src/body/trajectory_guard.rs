//! AgentSpec-style prefix Trajectory Guard (`trajectory_guard.rs`).
//!
//! Evaluates `Trigger → Predicate → Enforcement` rules over the most recent `K`
//! [`KernelEventRecord`] entries before permitting sensitive or destructive actions.

use std::sync::Arc;

use agent_body_sdk::{KernelEventRecord, PolicyDecision};
use serde::{Deserialize, Serialize};

use super::pdp_engine::PolicyFallback;

/// Default sliding window size `K` for prefix trajectory checks.
pub const DEFAULT_TRAJECTORY_WINDOW: usize = 20;

/// Trigger callback determining whether a trajectory rule applies to `(action, target)`.
pub type TrajectoryTrigger = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Safety predicate evaluated over the recent `K` kernel events.
pub type TrajectoryPredicate = Arc<dyn Fn(&[KernelEventRecord]) -> bool + Send + Sync>;

/// Single `Trigger → Predicate → Enforcement` trajectory rule.
#[derive(Clone)]
pub struct TrajectoryRule {
    pub id: String,
    pub description: String,
    /// Returns `true` when this rule applies to `(action, target)`.
    pub trigger: TrajectoryTrigger,
    /// Returns `true` when the recent event prefix satisfies the safety invariant.
    /// Returning `false` triggers `enforcement`.
    pub predicate: TrajectoryPredicate,
    /// Structured Progent fallback emitted when `trigger` is true and `predicate` returns false.
    pub enforcement: PolicyFallback,
}

/// Evaluation result returned by [`TrajectoryGuard::evaluate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrajectoryEvalResult {
    pub allowed: bool,
    pub window_size: usize,
    pub events_inspected: usize,
    pub triggered_rules: Vec<String>,
    pub fallback: Option<PolicyFallback>,
}

/// Prefix-trajectory guard evaluating recent `K` kernel events.
#[derive(Clone)]
pub struct TrajectoryGuard {
    window: usize,
    rules: Vec<TrajectoryRule>,
}

impl Default for TrajectoryGuard {
    fn default() -> Self {
        Self::new(DEFAULT_TRAJECTORY_WINDOW)
    }
}

impl TrajectoryGuard {
    /// Creates a guard populated with built-in deterministic safety trajectory rules.
    pub fn new(window: usize) -> Self {
        Self {
            window: window.max(1),
            rules: builtin_trajectory_rules(),
        }
    }

    /// Creates a guard with no built-in rules (useful for custom isolated evaluation).
    pub fn empty(window: usize) -> Self {
        Self {
            window: window.max(1),
            rules: Vec::new(),
        }
    }

    pub fn window(&self) -> usize {
        self.window
    }

    pub fn rules(&self) -> &[TrajectoryRule] {
        &self.rules
    }

    pub fn register_rule(&mut self, rule: TrajectoryRule) {
        self.rules.push(rule);
    }

    /// Evaluates `(action, target)` against the most recent `window` events in `recent_events`.
    pub fn evaluate(
        &self,
        action: &str,
        target: &str,
        recent_events: &[KernelEventRecord],
    ) -> TrajectoryEvalResult {
        let slice = select_recent_window(recent_events, self.window);
        let mut triggered_rules = Vec::new();
        let mut chosen_fallback: Option<PolicyFallback> = None;

        for rule in &self.rules {
            if !(rule.trigger)(action, target) {
                continue;
            }
            let satisfied = if rule.id == "builtin.destructive_requires_backup_or_dry_run" {
                slice
                    .iter()
                    .any(|e| is_safety_prefix_event_for_target(e, target))
            } else {
                (rule.predicate)(slice)
            };
            if !satisfied {
                triggered_rules.push(rule.id.clone());
                let replace = chosen_fallback
                    .as_ref()
                    .is_none_or(|current| rule.enforcement.severity() > current.severity());
                if replace {
                    chosen_fallback = Some(rule.enforcement.clone());
                }
            }
        }

        let allowed = chosen_fallback.is_none();
        TrajectoryEvalResult {
            allowed,
            window_size: self.window,
            events_inspected: slice.len(),
            triggered_rules,
            fallback: chosen_fallback,
        }
    }
}

fn select_recent_window(events: &[KernelEventRecord], window: usize) -> &[KernelEventRecord] {
    if events.len() <= window {
        return events;
    }
    let first = &events[0].occurred_at;
    let last = &events[events.len() - 1].occurred_at;
    if first > last {
        // Descending (newest-first) order.
        &events[..window]
    } else {
        // Ascending (oldest-first) order.
        &events[events.len() - window..]
    }
}

/// Checks whether an action name denotes a destructive write/delete operation.
pub fn is_destructive_action(action: &str) -> bool {
    matches!(
        action.trim().to_ascii_lowercase().as_str(),
        "file_delete"
            | "rm"
            | "db_drop"
            | "asset_remove"
            | "storage_delete"
            | "write_destructive"
            | "config_overwrite"
    )
}

fn is_failed_or_denied_event(event: &KernelEventRecord) -> bool {
    if is_deny_event(event) {
        return true;
    }
    event.payload.get("denied").and_then(|v| v.as_bool()) == Some(true)
        || event.payload.get("is_error").and_then(|v| v.as_bool()) == Some(true)
}

fn is_backup_or_snapshot_event(event: &KernelEventRecord) -> bool {
    if is_failed_or_denied_event(event) {
        return false;
    }
    let et = event.event_type.to_ascii_lowercase();
    if et.contains("backup") || et.contains("cold_export") || et.contains("snapshot") {
        return true;
    }
    if let Some(action) = &event.action {
        let cap = action.capability.to_ascii_lowercase();
        if cap.contains("backup") || cap.contains("cold_export") || cap.contains("snapshot") {
            return true;
        }
    }
    false
}

fn is_dry_run_event(event: &KernelEventRecord) -> bool {
    let et = event.event_type.to_ascii_lowercase();
    if et.contains("dry_run") {
        return true;
    }
    if event.payload.get("dry_run").and_then(|v| v.as_bool()) == Some(true) {
        return true;
    }
    if let Some(action) = &event.action {
        if action.capability.to_ascii_lowercase().contains("dry_run") {
            return true;
        }
    }
    false
}

fn is_safety_prefix_event_for_target(event: &KernelEventRecord, target: &str) -> bool {
    if is_failed_or_denied_event(event) {
        return false;
    }
    if is_backup_or_snapshot_event(event) {
        return true;
    }
    if !is_dry_run_event(event) {
        return false;
    }
    let ev_target = event
        .entity_id
        .as_deref()
        .or_else(|| event.payload.get("target").and_then(|v| v.as_str()));
    match ev_target {
        Some(ev_t) => ev_t == target,
        None => event.stream != "gateway",
    }
}

fn is_safety_prefix_event(event: &KernelEventRecord) -> bool {
    if is_failed_or_denied_event(event) {
        return false;
    }
    is_backup_or_snapshot_event(event) || is_dry_run_event(event)
}

fn is_deny_event(event: &KernelEventRecord) -> bool {
    let is_schema_or_param_error = event
        .payload
        .get("error_kind")
        .and_then(|v| v.as_str())
        .is_some_and(|k| matches!(k, "schema" | "invalid_params" | "schema_invalid" | "missing_args"))
        || event
            .payload
            .get("error_code")
            .and_then(|v| v.as_str())
            .is_some_and(|c| {
                let u = c.to_ascii_uppercase();
                u == "INVALID_PARAMS" || u == "SCHEMA_INVALID" || u == "MISSING_ARGS"
            });
    if is_schema_or_param_error {
        return false;
    }
    if let Some(action) = &event.action {
        if matches!(action.policy, PolicyDecision::Deny { .. }) {
            return true;
        }
    }
    let et = event.event_type.to_ascii_lowercase();
    et.contains("deny") || et.contains("denied") || et.contains("forbidden") || et.contains("blocked")
}

/// Built-in deterministic AgentSpec trajectory rules.
pub fn builtin_trajectory_rules() -> Vec<TrajectoryRule> {
    vec![
        TrajectoryRule {
            id: "builtin.destructive_requires_backup_or_dry_run".to_string(),
            description: "destructive actions require a prior dry_run, backup, or cold_export event within window K".to_string(),
            trigger: Arc::new(|action, _target| is_destructive_action(action)),
            predicate: Arc::new(|events| events.iter().any(is_safety_prefix_event)),
            enforcement: PolicyFallback::DenyWithPrescription {
                code: "MISSING_SAFETY_PREFIX".to_string(),
                reason: "destructive action lacks a recent dry_run, backup, or cold_export event in the trajectory window".to_string(),
                prescription: "execute a dry_run preview or create a backup/cold_export checkpoint before retrying".to_string(),
                safe_alternative: "invoke the same target with dry_run=true or run cold_export first".to_string(),
            },
        },
        TrajectoryRule {
            id: "builtin.deny_burst_lockout".to_string(),
            description: "3 or more deny events inside window K trigger anti-probing lockout".to_string(),
            trigger: Arc::new(|_action, _target| true),
            predicate: Arc::new(|events| events.iter().filter(|e| is_deny_event(e)).count() < 3),
            enforcement: PolicyFallback::DenyTerminate {
                code: "DENY_BURST_LOCKOUT".to_string(),
                reason: "repeated deny burst (>= 3 denials in recent trajectory window) triggered anti-probing lockout".to_string(),
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{ActionEnvelope, KERNEL_EVENT_SCHEMA_VERSION};

    fn make_event(idx: usize, event_type: &str, payload: serde_json::Value) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("evt-{idx}"),
            stream: "policy".to_string(),
            event_type: event_type.to_string(),
            source_ext: "body.pdp".to_string(),
            entity_id: None,
            occurred_at: format!("2026-12-20T16:00:{:02}Z", idx % 60),
            payload,
            evidence_sha256: "0".repeat(64),
            action: None,
        }
    }

    fn make_deny_action_event(idx: usize) -> KernelEventRecord {
        let mut evt = make_event(idx, "policy.eval", serde_json::json!({}));
        evt.action = Some(
            ActionEnvelope::new(format!("trace-{idx}"), "policy:eval")
                .with_policy(PolicyDecision::Deny {
                    reason: "blocked".to_string(),
                }),
        );
        evt
    }

    #[test]
    fn destructive_action_requires_dry_run_or_backup_prefix() {
        let guard = TrajectoryGuard::new(5);

        let empty_res = guard.evaluate("file_delete", "/tmp/a.db", &[]);
        assert!(!empty_res.allowed);
        assert!(empty_res
            .triggered_rules
            .contains(&"builtin.destructive_requires_backup_or_dry_run".to_string()));
        assert!(matches!(
            empty_res.fallback,
            Some(PolicyFallback::DenyWithPrescription { ref code, .. }) if code == "MISSING_SAFETY_PREFIX"
        ));

        let with_backup = vec![make_event(1, "storage.cold_export", serde_json::json!({}))];
        assert!(guard.evaluate("db_drop", "analytics", &with_backup).allowed);

        let with_dry_run_payload = vec![make_event(
            2,
            "action.preview",
            serde_json::json!({ "dry_run": true }),
        )];
        assert!(guard
            .evaluate("config_overwrite", "config.toml", &with_dry_run_payload)
            .allowed);

        // Non-destructive read action passes even with empty history.
        assert!(guard.evaluate("brief", "workspace", &[]).allowed);
    }

    #[test]
    fn deny_burst_triggers_lockout_and_respects_window() {
        let guard = TrajectoryGuard::new(4);
        let burst = vec![
            make_deny_action_event(1),
            make_event(2, "policy.denied", serde_json::json!({})),
            make_event(3, "policy.blocked", serde_json::json!({})),
        ];
        let res = guard.evaluate("brief", "workspace", &burst);
        assert!(!res.allowed);
        assert_eq!(res.events_inspected, 3);
        assert!(matches!(
            res.fallback,
            Some(PolicyFallback::DenyTerminate { ref code, .. }) if code == "DENY_BURST_LOCKOUT"
        ));

        // When denials are outside window K=4, they no longer lock out.
        let mut aged = burst;
        for i in 4..8 {
            aged.push(make_event(i, "policy.allow", serde_json::json!({})));
        }
        let aged_res = guard.evaluate("brief", "workspace", &aged);
        assert!(aged_res.allowed);
        assert_eq!(aged_res.events_inspected, 4);
    }

    #[test]
    fn deny_burst_outranks_prescription_and_supports_custom_rules() {
        let mut guard = TrajectoryGuard::new(10);
        // Both destructive-without-prefix AND deny-burst fire -> DenyTerminate wins.
        let burst = vec![
            make_event(1, "policy.deny", serde_json::json!({})),
            make_event(2, "policy.forbidden", serde_json::json!({})),
            make_event(3, "policy.denied", serde_json::json!({})),
        ];
        let res = guard.evaluate("rm", "/tmp/x", &burst);
        assert!(!res.allowed);
        assert_eq!(res.triggered_rules.len(), 2);
        assert!(matches!(
            res.fallback,
            Some(PolicyFallback::DenyTerminate { .. })
        ));

        // Custom rule registration.
        guard.register_rule(TrajectoryRule {
            id: "custom.require_health_check".to_string(),
            description: "deploy requires a prior health_check".to_string(),
            trigger: Arc::new(|action, _| action == "deploy"),
            predicate: Arc::new(|events| events.iter().any(|e| e.event_type == "health_check")),
            enforcement: PolicyFallback::EscalateConfirm {
                code: "HEALTH_CHECK_MISSING".to_string(),
                reason: "deploy without recent health_check".to_string(),
                approval_scope: "ops:deploy".to_string(),
            },
        });
        let blocked = guard.evaluate("deploy", "prod", &[]);
        assert!(!blocked.allowed);
        assert!(matches!(
            blocked.fallback,
            Some(PolicyFallback::EscalateConfirm { ref code, .. }) if code == "HEALTH_CHECK_MISSING"
        ));
        let ok = guard.evaluate(
            "deploy",
            "prod",
            &[make_event(1, "health_check", serde_json::json!({}))],
        );
        assert!(ok.allowed);
    }

    #[test]
    fn dry_run_from_other_tool_or_other_resource_does_not_satisfy_destructive_action() {
        let guard = TrajectoryGuard::new(5);
        let mut echo_dry_run = make_event(1, "gateway.tool_dry_run", serde_json::json!({
            "target": "ops__echo",
            "dry_run": true,
            "denied": false,
            "is_error": false
        }));
        echo_dry_run.stream = "gateway".to_string();
        echo_dry_run.entity_id = Some("ops__echo".to_string());
        assert!(!guard
            .evaluate("file_delete", "ops__file_delete::/tmp/a", &[echo_dry_run])
            .allowed);

        let mut other_path_dry_run = make_event(2, "gateway.tool_dry_run", serde_json::json!({
            "target": "ops__file_delete::/tmp/a",
            "dry_run": true,
            "denied": false,
            "is_error": false
        }));
        other_path_dry_run.stream = "gateway".to_string();
        other_path_dry_run.entity_id = Some("ops__file_delete::/tmp/a".to_string());
        assert!(!guard
            .evaluate(
                "file_delete",
                "ops__file_delete::/tmp/b",
                std::slice::from_ref(&other_path_dry_run)
            )
            .allowed);

        // Untargeted gateway dry_run must also be rejected fail-closed.
        let mut untargeted_gw = make_event(3, "gateway.tool_dry_run", serde_json::json!({
            "dry_run": true
        }));
        untargeted_gw.stream = "gateway".to_string();
        assert!(!guard
            .evaluate("file_delete", "ops__file_delete::/tmp/a", &[untargeted_gw])
            .allowed);
    }

    #[test]
    fn denied_or_failed_dry_run_does_not_satisfy_destructive_action() {
        let guard = TrajectoryGuard::new(5);
        let mut denied_evt = make_event(1, "gateway.tool_dry_run", serde_json::json!({
            "target": "ops__file_delete::/tmp/a",
            "dry_run": true,
            "denied": true
        }));
        denied_evt.stream = "gateway".to_string();
        denied_evt.entity_id = Some("ops__file_delete::/tmp/a".to_string());
        assert!(!guard
            .evaluate("file_delete", "ops__file_delete::/tmp/a", &[denied_evt])
            .allowed);

        let mut errored_evt = make_event(2, "gateway.tool_dry_run", serde_json::json!({
            "target": "ops__file_delete::/tmp/a",
            "dry_run": true,
            "is_error": true
        }));
        errored_evt.stream = "gateway".to_string();
        errored_evt.entity_id = Some("ops__file_delete::/tmp/a".to_string());
        assert!(!guard
            .evaluate("file_delete", "ops__file_delete::/tmp/a", &[errored_evt])
            .allowed);
    }

    #[test]
    fn matching_target_dry_run_satisfies_destructive_action() {
        let guard = TrajectoryGuard::new(5);
        let mut ok_evt = make_event(1, "gateway.tool_dry_run", serde_json::json!({
            "target": "ops__file_delete::/tmp/a",
            "dry_run": true,
            "denied": false,
            "is_error": false
        }));
        ok_evt.stream = "gateway".to_string();
        ok_evt.entity_id = Some("ops__file_delete::/tmp/a".to_string());
        assert!(guard
            .evaluate("file_delete", "ops__file_delete::/tmp/a", &[ok_evt])
            .allowed);
    }
}
