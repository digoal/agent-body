//! Central policy decision point for Agent Body actions.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::envelope::{AutonomyEnvelope, AutonomyLevel, EnvelopeDecision};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityScope {
    pub allowed_actions: Vec<String>,
    pub max_autonomy: AutonomyLevel,
}

impl CapabilityScope {
    pub fn allows(&self, action: &str) -> bool {
        self.allowed_actions.iter().any(|allowed| allowed == action)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyConfig {
    #[serde(default)]
    pub allowed_actions: Vec<String>,
    #[serde(default = "default_policy_max_autonomy")]
    pub max_autonomy: String,
    #[serde(default = "default_policy_mode")]
    pub mode: String,
    #[serde(default)]
    pub admin_frozen: bool,
    #[serde(default = "default_trajectory_window")]
    pub trajectory_window: usize,
}

fn default_policy_max_autonomy() -> String {
    "L2_SUPERVISED".to_string()
}

fn default_policy_mode() -> String {
    super::pdp_engine::PolicyMode::Enforce.as_str().to_string()
}

fn default_trajectory_window() -> usize {
    super::trajectory_guard::DEFAULT_TRAJECTORY_WINDOW
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            allowed_actions: Vec::new(),
            max_autonomy: default_policy_max_autonomy(),
            mode: default_policy_mode(),
            admin_frozen: false,
            trajectory_window: default_trajectory_window(),
        }
    }
}

impl PolicyConfig {
    pub fn to_scope(&self) -> Result<CapabilityScope> {
        let max_autonomy = AutonomyLevel::parse_str(&self.max_autonomy)
            .ok_or_else(|| anyhow::anyhow!("unknown policy.max_autonomy: '{}'", self.max_autonomy))?;
        let mut allowed_actions = Vec::with_capacity(self.allowed_actions.len());
        for action in &self.allowed_actions {
            let action = action.trim();
            if action.is_empty() {
                anyhow::bail!("policy.allowed_actions must not contain empty actions");
            }
            if !allowed_actions.iter().any(|existing| existing == action) {
                allowed_actions.push(action.to_string());
            }
        }
        Ok(CapabilityScope {
            allowed_actions,
            max_autonomy,
        })
    }

    pub fn policy_mode(&self) -> Result<super::pdp_engine::PolicyMode> {
        super::pdp_engine::PolicyMode::parse_str(&self.mode)
            .ok_or_else(|| anyhow::anyhow!("unknown policy.mode: '{}' (expected ENFORCE or LOG_ONLY)", self.mode))
    }

    pub fn validate(&self) -> Result<()> {
        self.to_scope()?;
        self.policy_mode()?;
        if !(1..=500).contains(&self.trajectory_window) {
            anyhow::bail!(
                "policy.trajectory_window must be within 1..=500, got {}",
                self.trajectory_window
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct PolicyRequest {
    pub action: String,
    pub target: Option<String>,
    pub dry_run: bool,
    pub confirmed: bool,
}

pub struct PolicyDecisionPoint {
    scope: CapabilityScope,
    admin_frozen: bool,
}

impl PolicyDecisionPoint {
    pub fn new(scope: CapabilityScope) -> Self {
        Self {
            scope,
            admin_frozen: false,
        }
    }

    pub fn with_admin_frozen(mut self, frozen: bool) -> Self {
        self.admin_frozen = frozen;
        self
    }

    pub fn evaluate_action(
        action: &str,
        target: Option<&str>,
        dry_run: bool,
    ) -> EnvelopeDecision {
        AutonomyEnvelope::evaluate(action, target, dry_run)
    }

    pub fn evaluate_action_with_confirmation(
        action: &str,
        target: Option<&str>,
        dry_run: bool,
        confirmed: bool,
    ) -> EnvelopeDecision {
        AutonomyEnvelope::evaluate_with_confirmation(action, target, dry_run, confirmed)
    }

    pub fn from_config(config: &PolicyConfig) -> Result<Self> {
        Ok(Self::new(config.to_scope()?).with_admin_frozen(config.admin_frozen))
    }

    pub fn evaluate(&self, request: &PolicyRequest) -> EnvelopeDecision {
        if self.admin_frozen {
            return EnvelopeDecision {
                action: request.action.clone(),
                target: request.target.clone().unwrap_or_default(),
                level: AutonomyLevel::L3Forbidden,
                level_code: AutonomyLevel::L3Forbidden.as_str().to_string(),
                allowed: false,
                requires_confirmation: false,
                reason: format!(
                    "action '{}' denied: policy.admin_frozen=true unconditionally overrides Enabled and all Permit rules",
                    request.action
                ),
            };
        }
        let mut decision = Self::evaluate_action_with_confirmation(
            &request.action,
            request.target.as_deref(),
            request.dry_run,
            request.confirmed,
        );
        if decision.level == AutonomyLevel::L3Forbidden {
            return decision;
        }
        let requires_allowlist = decision.level == AutonomyLevel::L2Supervised
            || !self.scope.allowed_actions.is_empty();
        if requires_allowlist && !self.scope.allows(&request.action) {
            return EnvelopeDecision {
                action: request.action.clone(),
                target: request.target.clone().unwrap_or_default(),
                level: AutonomyLevel::L3Forbidden,
                level_code: AutonomyLevel::L3Forbidden.as_str().to_string(),
                allowed: false,
                requires_confirmation: false,
                reason: format!(
                    "action '{}' is outside the capability scope (hint: add \"{}\" to [policy].allowed_actions in ~/.agent-body/config.toml or pass a custom -c config)",
                    request.action, request.action
                ),
            };
        }
        if decision.level.rank() > self.scope.max_autonomy.rank() {
            decision.allowed = false;
            decision.requires_confirmation = false;
            decision.reason = format!(
                "action '{}' exceeds capability scope autonomy ceiling {}",
                request.action,
                self.scope.max_autonomy.as_str()
            );
        }
        decision
    }

    pub fn evaluate_mcp(&self, name: &str, args: &serde_json::Value) -> EnvelopeDecision {
        self.evaluate_mcp_with_store(name, args, None).0
    }

    pub fn evaluate_with_approval_token(
        &self,
        action: &str,
        target: Option<&str>,
        dry_run: bool,
        approval_token: Option<&str>,
        provider: Option<&dyn crate::storage::capabilities::EventLogStore>,
    ) -> (EnvelopeDecision, Option<String>) {
        let mut decision = self.evaluate(&PolicyRequest {
            action: action.to_string(),
            target: target.map(str::to_string),
            dry_run,
            confirmed: false,
        });
        let requires_allowlist = decision.level == AutonomyLevel::L2Supervised
            || !self.scope.allowed_actions.is_empty();
        if decision.allowed
            || dry_run
            || !decision.requires_confirmation
            || decision.level == AutonomyLevel::L3Forbidden
            || decision.level.rank() > self.scope.max_autonomy.rank()
            || (requires_allowlist && !self.scope.allows(action))
        {
            return (decision, None);
        }

        let Some(raw_token) = approval_token.map(str::trim).filter(|s| !s.is_empty()) else {
            return (decision, None);
        };
        let Some(store) = provider else {
            decision.reason = format!(
                "{} (缺少审计存储实例，无法核验 approval_token)",
                decision.reason
            );
            return (decision, None);
        };
        let consumer = super::agent_identity::current()
            .map(|id| id.agent_id)
            .unwrap_or_else(|| "agent".to_string());
        match super::approval::consume_approval_token(store, raw_token, action, target, &consumer) {
            Ok(ticket) => {
                let allowed_decision = self.evaluate(&PolicyRequest {
                    action: action.to_string(),
                    target: target.map(str::to_string),
                    dry_run: false,
                    confirmed: true,
                });
                (allowed_decision, Some(ticket.issued_by))
            }
            Err(err) => {
                decision.reason = format!(
                    "{} (approval_token 校验失败: {})",
                    decision.reason, err
                );
                (decision, None)
            }
        }
    }

    pub fn evaluate_mcp_with_store(
        &self,
        name: &str,
        args: &serde_json::Value,
        provider: Option<&dyn crate::storage::capabilities::EventLogStore>,
    ) -> (EnvelopeDecision, Option<String>) {
        let Some((action, target, dry_run)) = classify_mcp_action(name, args) else {
            return (
                EnvelopeDecision {
                    action: name.to_string(),
                    target: String::new(),
                    level: AutonomyLevel::L0Observe,
                    level_code: AutonomyLevel::L0Observe.as_str().to_string(),
                    allowed: true,
                    requires_confirmation: false,
                    reason: "MCP handler policy applies".to_string(),
                },
                None,
            );
        };
        let approval_token = args.get("approval_token").and_then(|v| v.as_str());
        let (mut decision, approved_by) = self.evaluate_with_approval_token(
            &action,
            target.as_deref(),
            dry_run,
            approval_token,
            provider,
        );
        if !decision.allowed
            && approval_token.is_none()
            && args.get("confirm").and_then(|v| v.as_bool()) == Some(true)
        {
            decision.reason
                .push_str("（已废除 confirm=true 自确认，请提供带外签发的一次性 approval_token）");
        }
        (decision, approved_by)
    }
}

pub(crate) fn pick_non_empty_str(args: &serde_json::Value, keys: &[&str]) -> Option<String> {
    // 优先检查所有候选键中是否藏匿了 L3 禁区目标，防止多字段影子覆盖绕过
    for key in keys {
        if let Some(s) = args
            .get(*key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if AutonomyEnvelope::is_forbidden_target(s).is_some() {
                return Some(s.to_string());
            }
        }
    }
    for key in keys {
        if let Some(s) = args
            .get(*key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

pub fn classify_mcp_action(
    name: &str,
    args: &serde_json::Value,
) -> Option<(String, Option<String>, bool)> {
    let default_keys = [
        "path",
        "file_path",
        "source_file",
        "target",
        "memory_id",
        "resource_id",
        "dest_dir",
        "out_dir",
        "candidate_id",
        "peer",
    ];
    let default_target = || pick_non_empty_str(args, &default_keys);

    match name {
        "body_lock_release" => {
            let tgt = pick_non_empty_str(args, &["resource_id", "lock_id", "path", "target"]);
            if args.get("force").and_then(|v| v.as_bool()).unwrap_or(false) {
                Some(("lock_force_release".to_string(), tgt, false))
            } else {
                Some(("lock_release".to_string(), tgt, false))
            }
        }
        "body_lock_acquire" | "body_lock_wait" => Some((
            "lock_acquire".to_string(),
            pick_non_empty_str(args, &["resource_id", "path", "target"]),
            false,
        )),
        "body_asset_register" => Some((
            "asset_register".to_string(),
            pick_non_empty_str(args, &["path", "file_path", "target"]),
            false,
        )),
        "body_asset_scan" => Some((
            "asset_scan".to_string(),
            pick_non_empty_str(args, &["path", "file_path", "target"]),
            false,
        )),
        "body_hook_generate" if !args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some((
                "hook_generate".to_string(),
                pick_non_empty_str(args, &["out_dir", "dest_dir", "path", "target", "client"]),
                false,
            ))
        }
        "body_mesh_query" => {
            match args.get("action").and_then(|v| v.as_str()).map(str::trim) {
                Some("transfer_send") => Some((
                    "mesh_transfer_send".to_string(),
                    pick_non_empty_str(args, &["file_path", "path", "source_file", "target", "peer"]),
                    false,
                )),
                Some("transfer_accept") => Some((
                    "mesh_transfer_accept".to_string(),
                    pick_non_empty_str(args, &["dest_dir", "out_dir", "path", "target", "transfer_id", "id"]),
                    false,
                )),
                Some("transfer_reject") => Some((
                    "mesh_transfer_reject".to_string(),
                    pick_non_empty_str(args, &["transfer_id", "id", "target", "peer"]),
                    false,
                )),
                Some("dialogue_send") => Some((
                    "mesh_dialogue_send".to_string(),
                    pick_non_empty_str(args, &["peer", "target", "dialogue_id"]),
                    false,
                )),
                Some("dialogue_ack") => Some((
                    "mesh_dialogue_ack".to_string(),
                    pick_non_empty_str(args, &["dialogue_id", "id", "peer", "target"]),
                    false,
                )),
                Some("acquire") => Some((
                    "mesh_lock_acquire".to_string(),
                    pick_non_empty_str(args, &["resource_id", "path", "target", "peer"]),
                    false,
                )),
                _ => None,
            }
        }
        "body_state" | "body_handoff" | "body_governance" | "body_fact_write"
        | "body_ops_state" => {
            let state_action = args
                .get("action")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if args.get("lock_action").or_else(|| args.get("op")).is_some() {
                        "locks"
                    } else {
                        "manifest"
                    }
                });
            match state_action {
                "memory_trust_update" => Some((
                    "memory_trust_update".to_string(),
                    pick_non_empty_str(args, &["memory_id", "id", "target"]),
                    false,
                )),
                "runtime_mode" | "runtime_status"
                    if ["mode", "shadow_primary", "mcp_profile"]
                        .iter()
                        .any(|key| args.get(*key).is_some()) =>
                {
                    Some((
                        "runtime_mode_update".to_string(),
                        pick_non_empty_str(args, &["mode", "mcp_profile", "target"]),
                        false,
                    ))
                }
                "locks" => {
                    let lock_action = args
                        .get("lock_action")
                        .or_else(|| args.get("op"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("list");
                    let lock_tgt =
                        pick_non_empty_str(args, &["resource_id", "lock_id", "path", "target"]);
                    match lock_action {
                        "acquire" | "renew" => Some(("lock_acquire".to_string(), lock_tgt, false)),
                        "release" => {
                            if args.get("force").and_then(|v| v.as_bool()).unwrap_or(false) {
                                Some(("lock_force_release".to_string(), lock_tgt, false))
                            } else {
                                Some(("lock_release".to_string(), lock_tgt, false))
                            }
                        }
                        _ => None,
                    }
                }
                "handoff_save" => Some(("handoff_save".to_string(), default_target(), false)),
                "handoff_resume" => Some((
                    "handoff_resume".to_string(),
                    pick_non_empty_str(args, &["capsule_id", "handoff_id", "checkpoint_id", "id", "target"]),
                    false,
                )),
                "heal" => Some(("homeostasis_heal".to_string(), default_target(), false)),
                "memory_quarantine" => Some((
                    "memory_quarantine".to_string(),
                    pick_non_empty_str(args, &["memory_id", "id", "target"]),
                    false,
                )),
                "memory_demote" => Some((
                    "memory_demote".to_string(),
                    pick_non_empty_str(args, &["memory_id", "id", "target"]),
                    false,
                )),
                "memory_restore" => Some((
                    "memory_restore".to_string(),
                    pick_non_empty_str(args, &["memory_id", "id", "target"]),
                    false,
                )),
                "memory_override" => Some((
                    "memory_override".to_string(),
                    pick_non_empty_str(
                        args,
                        &["winner_id", "memory_id", "existing_id", "new_id", "target"],
                    ),
                    false,
                )),
                "memory_boost" => Some((
                    "memory_boost".to_string(),
                    pick_non_empty_str(args, &["memory_id", "id", "target"]),
                    false,
                )),
                "memory_downweight" => Some((
                    "memory_downweight".to_string(),
                    pick_non_empty_str(args, &["memory_id", "id", "target"]),
                    false,
                )),
                "memory_govern" => {
                    let apply = args
                        .get("apply")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if apply {
                        Some((
                            "memory_govern".to_string(),
                            pick_non_empty_str(args, &["target", "memory_id", "id"]),
                            false,
                        ))
                    } else {
                        None
                    }
                }
                "perf_delete" | "delete_snapshot" | "delete_perf_report" | "delete_awr_report" => {
                    Some((
                        "perf_delete".to_string(),
                        pick_non_empty_str(
                            args,
                            &["target_id", "id", "report_id", "snapshot_id", "target"],
                        ),
                        false,
                    ))
                }
                "perf_tune" => Some(("perf_tune".to_string(), default_target(), false)),
                "perf_snapshot" => Some(("perf_snapshot".to_string(), default_target(), false)),
                "perf_report" => Some(("perf_report".to_string(), default_target(), false)),
                "perf_awr" => Some(("perf_awr".to_string(), default_target(), false)),
                "ab_compare" => Some(("ab_compare".to_string(), default_target(), false)),
                "undo_rollback" => Some((
                    "undo_rollback".to_string(),
                    pick_non_empty_str(
                        args,
                        &["snapshot_id", "group_id", "target_id", "checkpoint_id", "target"],
                    ),
                    args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(true),
                )),
                "taint_clear" => Some((
                    "taint_clear".to_string(),
                    pick_non_empty_str(args, &["session_id", "target"]),
                    args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false),
                )),
                act @ ("task_claim" | "task_release") => Some((
                    act.to_string(),
                    pick_non_empty_str(args, &["task_id", "target"]),
                    false,
                )),
                "shift_dispatch" => Some((
                    "emp_shift_dispatch".to_string(),
                    pick_non_empty_str(args, &["employee_id", "task_id", "target"]),
                    false,
                )),
                "shift_complete" => Some((
                    "emp_shift_complete".to_string(),
                    pick_non_empty_str(args, &["employee_id", "task_id", "target"]),
                    false,
                )),
                "emp_retro_commit" => Some((
                    "emp_retro_commit".to_string(),
                    pick_non_empty_str(args, &["employee_id", "deid", "target"]),
                    false,
                )),
                "issue_mark" => Some((
                    "issue_mark".to_string(),
                    pick_non_empty_str(args, &["fingerprint", "target"]),
                    false,
                )),
                "undo_list"
                | "preflight_edit"
                | "taint_status"
                | "task_list"
                | "feature_scorecard"
                | "emp_card"
                | "emp_self_retro"
                | "emp_exec_summary"
                | "emp_hr_funnel"
                | "role_list"
                | "role_recall"
                | "issue_candidates"
                | "issue_draft" => None,
                other => crate::ecosystem::skill_vault::classify_body_state_skill_action(other, args)
                    .or_else(|| crate::ecosystem::governance::classify_body_state_artifact_action(other, args))
                    .or_else(|| crate::session::ephemeral_ledger::classify_body_state_ephemeral_action(other, args))
                    .or_else(|| crate::feedback::anti_entropy_ops::classify_body_state_anti_entropy_action(other, args))
                    .or_else(|| crate::feedback::product_evolution_ops::classify_body_state_evolution_policy_action(other, args))
                    .or_else(|| crate::fact::manual_entry::classify_body_state_fact_manual_action(other, args)),
            }
        }
        "body_env_gc" if args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false) => Some((
            "env_gc".to_string(),
            pick_non_empty_str(args, &["tmp_dir", "path", "dest_dir", "target"]),
            false,
        )),
        "body_placement_learn" if args.get("accept").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some((
                "placement_rule_apply".to_string(),
                pick_non_empty_str(args, &["candidate_id", "path", "target"]),
                false,
            ))
        }
        "body_links_repair" if args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some((
                "link_repair_apply".to_string(),
                pick_non_empty_str(args, &["path", "file_path", "target", "root"]),
                false,
            ))
        }
        "body_links_audit" if args.get("fix_dangling").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some(("links_audit_fix".to_string(), default_target(), false))
        }
        "body_memory_audit" => {
            let non_empty = |k: &str| {
                args.get(k)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            };
            if let Some(fw) = non_empty("fast_weight_action") {
                match fw.to_ascii_lowercase().as_str() {
                    "compact" => return Some(("fast_weight_compaction".to_string(), default_target(), false)),
                    "unlearn" => return Some(("selective_unlearn".to_string(), default_target(), false)),
                    "rollback" => return Some(("fast_weight_rollback".to_string(), default_target(), false)),
                    _ => {}
                }
            }
            if let Some(sa) = non_empty("sleep_action") {
                match sa.to_ascii_lowercase().as_str() {
                    "run" | "pause" | "resume" => {
                        return Some(("sleep_compaction".to_string(), default_target(), false));
                    }
                    _ => {}
                }
            }
            if let Some(aid) = non_empty("archive_id") {
                return Some(("duplicate_memory_archive".to_string(), Some(aid.to_string()), false));
            }
            if let Some(rid) = non_empty("retire_id") {
                return Some(("memory_retire".to_string(), Some(rid.to_string()), false));
            }
            non_empty("tombstone_fact_key")
                .map(|tk| ("memory_tombstone".to_string(), Some(tk.to_string()), false))
        }
        "body_session_close" => {
            let clean_temp = args.get("clean_temp").and_then(|v| v.as_bool()).unwrap_or(true);
            let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
            if clean_temp && !dry_run {
                Some(("session_close_clean".to_string(), default_target(), false))
            } else {
                None
            }
        }
        "body_memory_add" => Some((
            "memory_add".to_string(),
            pick_non_empty_str(args, &["source_file", "path", "file_path", "target"]),
            false,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_scope_denies_unknown_and_above_ceiling_actions() {
        let pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: vec!["brief".to_string(), "env_gc".to_string()],
            max_autonomy: AutonomyLevel::L1Autonomic,
        });
        let unknown = pdp.evaluate(&PolicyRequest {
            action: "mesh_transfer_send".to_string(),
            target: None,
            dry_run: false,
            confirmed: false,
        });
        assert!(!unknown.allowed);
        assert_eq!(unknown.level, AutonomyLevel::L3Forbidden);

        let above_ceiling = pdp.evaluate(&PolicyRequest {
            action: "env_gc".to_string(),
            target: None,
            dry_run: false,
            confirmed: false,
        });
        assert!(!above_ceiling.allowed);
        assert_eq!(above_ceiling.level, AutonomyLevel::L2Supervised);
    }

    #[test]
    fn explicit_confirmation_allows_scoped_l2_actions() {
        let pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: vec!["env_gc".to_string()],
            max_autonomy: AutonomyLevel::L2Supervised,
        });
        let mut request = PolicyRequest {
            action: "env_gc".to_string(),
            target: None,
            dry_run: false,
            confirmed: false,
        };
        assert!(!pdp.evaluate(&request).allowed);
        request.confirmed = true;
        assert!(pdp.evaluate(&request).allowed);
    }

    #[test]
    fn mcp_high_risk_actions_fail_closed_and_dry_run_repair_is_allowed() {
        let pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: Vec::new(),
            max_autonomy: AutonomyLevel::L2Supervised,
        });
        for (name, args) in [
            (
                "body_lock_release",
                serde_json::json!({"force": true}),
            ),
            (
                "body_mesh_query",
                serde_json::json!({"action": "transfer_send"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "runtime_mode", "mode": "bypass"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "runtime_status", "mode": "bypass"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "locks", "lock_action": "release", "resource_id": "/tmp/x", "force": true}),
            ),
            (
                "body_state",
                serde_json::json!({"lock_action": "release", "resource_id": "/tmp/x", "force": true}),
            ),
            (
                "body_state",
                serde_json::json!({"op": "release", "resource_id": "/tmp/x", "force": true}),
            ),
            (
                "body_hook_generate",
                serde_json::json!({"client": "claude", "dry_run": false}),
            ),
            (
                "body_hook_generate",
                serde_json::json!({"client": "claude", "out_dir": "~/.ssh/hooks"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "locks", "lock_action": "acquire", "resource_id": "~/.ssh/id_rsa"}),
            ),
            (
                "body_lock_wait",
                serde_json::json!({"resource_id": "~/.ssh/id_rsa"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "delete_snapshot", "target": "~/.ssh/id_rsa"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "delete_perf_report", "target": "~/.ssh/id_rsa"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "delete_awr_report", "target": "~/.ssh/id_rsa"}),
            ),
            ("body_env_gc", serde_json::json!({"apply": true})),
            (
                "body_mesh_query",
                serde_json::json!({"action": "dialogue_send", "peer": "http://127.0.0.1:8765"}),
            ),
            (
                "body_session_close",
                serde_json::json!({"session_id": "s-1", "clean_temp": true, "dry_run": false}),
            ),
            (
                "body_memory_add",
                serde_json::json!({"type": "decision", "content": "test", "source_file": "~/.ssh/id_rsa"}),
            ),
            (
                "body_links_repair",
                serde_json::json!({"apply": true}),
            ),
        ] {
            assert!(!pdp.evaluate_mcp(name, &args).allowed, "{} should be denied", name);
        }
        assert!(pdp
            .evaluate_mcp(
                "body_links_repair",
                &serde_json::json!({"apply": false})
            )
            .allowed);
        assert!(pdp
            .evaluate_mcp(
                "body_session_close",
                &serde_json::json!({"session_id": "s-1", "clean_temp": false})
            )
            .allowed);
        assert!(pdp
            .evaluate_mcp(
                "body_hook_generate",
                &serde_json::json!({"client": "agy", "dry_run": true})
            )
            .allowed);
    }

    #[test]
    fn mcp_confirm_true_is_abolished_and_oob_approval_token_is_single_use() {
        let storage = crate::storage::Storage::open_in_memory().expect("open_in_memory");
        let pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: vec!["memory_trust_update".to_string()],
            max_autonomy: AutonomyLevel::L2Supervised,
        });

        let self_confirm = pdp.evaluate_mcp_with_store(
            "body_state",
            &serde_json::json!({
                "action": "memory_trust_update",
                "memory_id": "mem-1",
                "trust_level": "high",
                "confirm": true,
            }),
            Some(storage.provider().as_ref()),
        );
        assert!(!self_confirm.0.allowed, "confirm=true must never unlock L2");
        assert!(self_confirm.0.reason.contains("approval_token"));

        let issued = super::super::approval::issue_approval_token(
            storage.provider().as_ref(),
            "memory_trust_update",
            Some("mem-1"),
            "operator:digoal",
            120,
        )
        .expect("issue token");

        let (first_dec, first_approver) = pdp.evaluate_mcp_with_store(
            "body_state",
            &serde_json::json!({
                "action": "memory_trust_update",
                "memory_id": "mem-1",
                "trust_level": "high",
                "approval_token": issued.token,
            }),
            Some(storage.provider().as_ref()),
        );
        assert!(first_dec.allowed);
        assert_eq!(first_approver.as_deref(), Some("operator:digoal"));

        let (replay_dec, _) = pdp.evaluate_mcp_with_store(
            "body_state",
            &serde_json::json!({
                "action": "memory_trust_update",
                "memory_id": "mem-1",
                "trust_level": "high",
                "approval_token": issued.token,
            }),
            Some(storage.provider().as_ref()),
        );
        assert!(!replay_dec.allowed, "replayed approval_token must be denied");
    }

    #[test]
    fn policy_config_parses_scope_and_rejects_invalid_values() {
        let config = PolicyConfig {
            allowed_actions: vec![" env_gc ".to_string(), "env_gc".to_string()],
            max_autonomy: "l1_autonomic".to_string(),
            ..Default::default()
        };
        let scope = config.to_scope().expect("valid policy config");
        assert_eq!(scope.allowed_actions, vec!["env_gc".to_string()]);
        assert_eq!(scope.max_autonomy, AutonomyLevel::L1Autonomic);

        let invalid_level = PolicyConfig {
            max_autonomy: "L9".to_string(),
            ..Default::default()
        };
        assert!(invalid_level.validate().is_err());
        let empty_action = PolicyConfig {
            allowed_actions: vec![String::new()],
            ..Default::default()
        };
        assert!(empty_action.validate().is_err());
        let invalid_mode = PolicyConfig {
            mode: "SHADOW".to_string(),
            ..Default::default()
        };
        assert!(invalid_mode.validate().is_err());
        let log_only_mode = PolicyConfig {
            mode: "LOG_ONLY".to_string(),
            ..Default::default()
        };
        assert!(log_only_mode.validate().is_ok());
        let bad_window_zero = PolicyConfig {
            trajectory_window: 0,
            ..Default::default()
        };
        assert!(bad_window_zero.validate().is_err());
        let bad_window_high = PolicyConfig {
            trajectory_window: 501,
            ..Default::default()
        };
        assert!(bad_window_high.validate().is_err());
    }

    #[test]
    fn mcp_l1_writes_respect_default_scope_ceiling_allowlist_and_forbidden_targets() {
        let default_pdp = PolicyDecisionPoint::from_config(&PolicyConfig::default()).expect("default pdp");
        for (name, args) in [
            (
                "body_asset_register",
                serde_json::json!({"path": "/tmp/safe-script.sh", "asset_type": "script"}),
            ),
            (
                "body_memory_add",
                serde_json::json!({"type": "decision", "content": "ok", "source_file": "/tmp/notes.md"}),
            ),
            (
                "body_lock_acquire",
                serde_json::json!({"resource_id": "/tmp/safe-lock.rs"}),
            ),
            (
                "body_lock_release",
                serde_json::json!({"resource_id": "/tmp/safe-lock.rs", "force": false}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "handoff_save", "goal_summary": "x"}),
            ),
            (
                "body_state",
                serde_json::json!({"action": "memory_quarantine"}),
            ),
        ] {
            let dec = default_pdp.evaluate_mcp(name, &args);
            assert!(dec.allowed, "{} should be allowed under default scope: {:?}", name, dec);
            assert_eq!(dec.level, AutonomyLevel::L1Autonomic);
        }

        for (name, args) in [
            (
                "body_asset_register",
                serde_json::json!({"path": "~/.ssh/id_rsa", "asset_type": "config"}),
            ),
            (
                "body_lock_acquire",
                serde_json::json!({"resource_id": "/workspace/.env"}),
            ),
            (
                "body_memory_add",
                serde_json::json!({"type": "decision", "content": "bad", "source_file": "~/.ssh/id_rsa"}),
            ),
        ] {
            let dec = default_pdp.evaluate_mcp(name, &args);
            assert!(!dec.allowed, "{} on forbidden target must fail closed", name);
            assert_eq!(dec.level, AutonomyLevel::L3Forbidden);
        }

        let mesh_acquire = default_pdp.evaluate_mcp(
            "body_mesh_query",
            &serde_json::json!({"action": "acquire", "resource_type": "port", "resource_id": "8080"}),
        );
        assert!(!mesh_acquire.allowed);
        assert_eq!(mesh_acquire.level, AutonomyLevel::L3Forbidden);

        let observe_only = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: Vec::new(),
            max_autonomy: AutonomyLevel::L0Observe,
        });
        assert!(!observe_only
            .evaluate_mcp(
                "body_asset_register",
                &serde_json::json!({"path": "/tmp/safe.sh"})
            )
            .allowed);

        let restricted_scope = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: vec!["memory_add".to_string()],
            max_autonomy: AutonomyLevel::L1Autonomic,
        });
        assert!(restricted_scope
            .evaluate_mcp(
                "body_memory_add",
                &serde_json::json!({"type": "decision", "content": "listed"})
            )
            .allowed);
        assert!(!restricted_scope
            .evaluate_mcp(
                "body_asset_register",
                &serde_json::json!({"path": "/tmp/unlisted.sh"})
            )
            .allowed);
    }

    #[test]
    fn test_placement_learn_accept_l2_governance_classification() {
        let observe_pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: Vec::new(),
            max_autonomy: AutonomyLevel::L0Observe,
        });
        let readonly = observe_pdp.evaluate_mcp("body_placement_learn", &serde_json::json!({"accept": false}));
        assert!(readonly.allowed);
        assert_eq!(readonly.level, AutonomyLevel::L0Observe);

        let l1_pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: vec!["placement_rule_apply".to_string()],
            max_autonomy: AutonomyLevel::L1Autonomic,
        });
        let blocked = l1_pdp.evaluate_mcp("body_placement_learn", &serde_json::json!({"accept": true}));
        assert!(!blocked.allowed);
        assert_eq!(blocked.action, "placement_rule_apply");
        assert_eq!(blocked.level, AutonomyLevel::L2Supervised);

        let l2_pdp = PolicyDecisionPoint::new(CapabilityScope {
            allowed_actions: vec!["placement_rule_apply".to_string()],
            max_autonomy: AutonomyLevel::L2Supervised,
        });
        let storage = crate::storage::Storage::open_in_memory().expect("open_in_memory");
        let denied_no_token = l2_pdp.evaluate_mcp_with_store(
            "body_placement_learn",
            &serde_json::json!({"accept": true}),
            Some(storage.provider().as_ref()),
        );
        assert!(!denied_no_token.0.allowed, "L2 without approval_token must fail closed");
        assert_eq!(denied_no_token.0.level, AutonomyLevel::L2Supervised);

        let issued = super::super::approval::issue_approval_token(
            storage.provider().as_ref(),
            "placement_rule_apply",
            Some("learned_rs"),
            "operator:digoal",
            120,
        )
        .expect("issue token");
        let (approved_dec, approver) = l2_pdp.evaluate_mcp_with_store(
            "body_placement_learn",
            &serde_json::json!({
                "accept": true,
                "candidate_id": "learned_rs",
                "approval_token": issued.token
            }),
            Some(storage.provider().as_ref()),
        );
        assert!(approved_dec.allowed);
        assert_eq!(approved_dec.level, AutonomyLevel::L2Supervised);
        assert_eq!(approver.as_deref(), Some("operator:digoal"));
    }

    #[test]
    fn test_classify_mcp_action_covers_memory_audit_and_links_audit_writes() {
        assert_eq!(
            classify_mcp_action("body_memory_audit", &serde_json::json!({"sleep_action": "status"})),
            None
        );
        assert_eq!(
            classify_mcp_action("body_memory_audit", &serde_json::json!({"sleep_action": "run"}))
                .map(|(a, _, _)| a),
            Some("sleep_compaction".to_string())
        );
        assert_eq!(
            classify_mcp_action("body_memory_audit", &serde_json::json!({"fast_weight_action": "rollback"}))
                .map(|(a, _, _)| a),
            Some("fast_weight_rollback".to_string())
        );
        assert_eq!(
            classify_mcp_action("body_memory_audit", &serde_json::json!({"retire_id": "mem-1"}))
                .map(|(a, t, _)| (a, t)),
            Some(("memory_retire".to_string(), Some("mem-1".to_string())))
        );
        assert_eq!(
            classify_mcp_action("body_links_audit", &serde_json::json!({"fix_dangling": false})),
            None
        );
        assert_eq!(
            classify_mcp_action("body_links_audit", &serde_json::json!({"fix_dangling": true}))
                .map(|(a, _, _)| a),
            Some("links_audit_fix".to_string())
        );
    }

    #[test]
    fn test_p0_06_07_policy_target_shadowing_null_and_l3_normalization() {
        // P0-07: lexical normalization blocks //, /./, /../, and /. tricks
        for tricky in [
            "/etc//shadow",
            "/etc/./passwd",
            "/etc/foo/../shadow",
            "/tmp/.env/.",
            "/tmp/cert.pem/.",
            "/.ssh/.",
        ] {
            assert!(
                AutonomyEnvelope::is_forbidden_target(tricky).is_some(),
                "L3 must reject normalized target: {}",
                tricky
            );
        }

        // P0-06: null path must not swallow dest_dir, and benign path must not shadow forbidden dest_dir
        let res_null = classify_mcp_action(
            "body_mesh_query",
            &serde_json::json!({"action": "transfer_accept", "path": null, "dest_dir": "/etc//passwd"}),
        )
        .expect("classified");
        assert_eq!(res_null.0, "mesh_transfer_accept");
        assert_eq!(res_null.1.as_deref(), Some("/etc//passwd"));

        let res_shadow = classify_mcp_action(
            "body_mesh_query",
            &serde_json::json!({"action": "transfer_accept", "path": "/tmp/ok", "dest_dir": "/etc/shadow"}),
        )
        .expect("classified");
        assert_eq!(res_shadow.1.as_deref(), Some("/etc/shadow"));

        // P0-06: body_env_gc reads tmp_dir
        let res_gc = classify_mcp_action(
            "body_env_gc",
            &serde_json::json!({"apply": true, "tmp_dir": "/etc/passwd"}),
        )
        .expect("classified");
        assert_eq!(res_gc.0, "env_gc");
        assert_eq!(res_gc.1.as_deref(), Some("/etc/passwd"));

        // P1-16: fast_weight_action=status must not shadow mutating retire_id
        let res_audit = classify_mcp_action(
            "body_memory_audit",
            &serde_json::json!({"fast_weight_action": "status", "retire_id": "mem-99"}),
        )
        .expect("classified");
        assert_eq!(res_audit.0, "memory_retire");
        assert_eq!(res_audit.1.as_deref(), Some("mem-99"));

        // P1-17: perf_delete extracts target_id / report_id / snapshot_id
        let res_perf = classify_mcp_action(
            "body_state",
            &serde_json::json!({"action": "perf_delete", "report_id": "rep-42"}),
        )
        .expect("classified");
        assert_eq!(res_perf.0, "perf_delete");
        assert_eq!(res_perf.1.as_deref(), Some("rep-42"));

        // P0-06: newly classified mutating actions
        assert_eq!(
            classify_mcp_action("body_mesh_query", &serde_json::json!({"action": "transfer_reject", "id": "t-1"}))
                .map(|(a, _, _)| a),
            Some("mesh_transfer_reject".to_string())
        );
        assert_eq!(
            classify_mcp_action("body_state", &serde_json::json!({"action": "handoff_resume", "id": "h-1"}))
                .map(|(a, _, _)| a),
            Some("handoff_resume".to_string())
        );
        assert_eq!(
            classify_mcp_action("body_state", &serde_json::json!({"action": "perf_snapshot"}))
                .map(|(a, _, _)| a),
            Some("perf_snapshot".to_string())
        );
    }

    #[test]
    fn r2_mcp_pdp_and_shadow_field_l3_bypass_regressions() {
        let pdp = PolicyDecisionPoint::from_config(&PolicyConfig::default()).expect("pdp");

        // body_asset_scan + memory_override + 7 mutating fact_* actions must classify & block L3
        let asset_scan = classify_mcp_action(
            "body_asset_scan",
            &serde_json::json!({"path": "/home/u/.ssh"}),
        )
        .expect("body_asset_scan classified");
        assert_eq!(asset_scan.0, "asset_scan");
        assert!(!pdp
            .evaluate(&PolicyRequest {
                action: asset_scan.0,
                target: asset_scan.1,
                dry_run: false,
                confirmed: false,
            })
            .allowed);

        let override_act = classify_mcp_action(
            "body_state",
            &serde_json::json!({"action": "memory_override", "winner_id": "/etc/shadow"}),
        )
        .expect("memory_override classified");
        assert_eq!(override_act.0, "memory_override");
        assert_eq!(override_act.1.as_deref(), Some("/etc/shadow"));

        for fact_action in [
            "fact_asset_upsert",
            "fact_segment_upsert",
            "fact_segment_delete",
            "fact_node_upsert",
            "fact_node_delete",
            "fact_edge_upsert",
            "fact_edge_delete",
            "fact_edge_feedback",
        ] {
            let res = classify_mcp_action(
                "body_state",
                &serde_json::json!({"action": fact_action, "target": "/root/.ssh/id_rsa"}),
            )
            .expect("fact mutating action must be classified");
            assert_eq!(res.0, fact_action);
            assert_eq!(res.1.as_deref(), Some("/root/.ssh/id_rsa"));
            assert!(!pdp
                .evaluate(&PolicyRequest {
                    action: res.0,
                    target: res.1,
                    dry_run: false,
                    confirmed: false,
                })
                .allowed);
        }

        // Read-only fact list & Wave 2 read-only actions remain unclassified
        for ro in [
            "fact_nodes_list",
            "fact_edges_list",
            "undo_list",
            "preflight_edit",
            "taint_status",
        ] {
            assert!(
                classify_mcp_action("body_state", &serde_json::json!({"action": ro})).is_none()
            );
        }

        // undo_rollback classifies as L2_SUPERVISED (dry_run defaults true)
        let undo_preview = classify_mcp_action(
            "body_state",
            &serde_json::json!({"action": "undo_rollback", "snapshot_id": "undo-1"}),
        )
        .expect("undo_rollback preview classified");
        assert_eq!(undo_preview.0, "undo_rollback");
        assert_eq!(undo_preview.1.as_deref(), Some("undo-1"));
        assert!(undo_preview.2);
        let undo_apply = classify_mcp_action(
            "body_state",
            &serde_json::json!({"action": "undo_rollback", "snapshot_id": "undo-1", "dry_run": false}),
        )
        .expect("undo_rollback apply classified");
        assert!(!undo_apply.2);
        let env_preview = AutonomyEnvelope::evaluate_with_confirmation(
            &undo_preview.0,
            undo_preview.1.as_deref(),
            true,
            false,
        );
        assert_eq!(env_preview.level_code, "L2_SUPERVISED");
        assert!(env_preview.allowed);
        let env_apply = AutonomyEnvelope::evaluate_with_confirmation(
            &undo_apply.0,
            undo_apply.1.as_deref(),
            false,
            false,
        );
        assert_eq!(env_apply.level_code, "L2_SUPERVISED");
        assert!(!env_apply.allowed);
        assert!(env_apply.requires_confirmation);

        // Shadow-field L3 bypasses in 3 delegate classifiers
        for (payload, expected_action, expected_target) in [
            (
                serde_json::json!({
                    "action": "skill_vault_park",
                    "skill_name": "benign-skill",
                    "vault_root": "/Users/dev/.ssh"
                }),
                "skill_vault_park",
                "/Users/dev/.ssh",
            ),
            (
                serde_json::json!({
                    "action": "skill_wake",
                    "skill_name": "benign-skill",
                    "target_dir": "/etc/sudoers"
                }),
                "skill_wake",
                "/etc/sudoers",
            ),
            (
                serde_json::json!({
                    "action": "session_register_resource",
                    "path": "/tmp/safe.txt",
                    "target": "/Users/dev/.ssh/id_rsa"
                }),
                "session_register_resource",
                "/Users/dev/.ssh/id_rsa",
            ),
            (
                serde_json::json!({
                    "action": "session_reclaim",
                    "path": "/tmp/safe-dir",
                    "note_dir": "/app/.env"
                }),
                "session_reclaim",
                "/app/.env",
            ),
            (
                serde_json::json!({
                    "action": "artifact_promote_canonical",
                    "location": "/tmp/safe.md",
                    "path": "/etc/shadow"
                }),
                "artifact_promote_canonical",
                "/etc/shadow",
            ),
            (
                serde_json::json!({
                    "action": "fact_edge_feedback",
                    "source_id": "term:a",
                    "target_id": "term:b",
                    "relation": "causes",
                    "pre_state": "/etc/shadow"
                }),
                "fact_edge_feedback",
                "/etc/shadow",
            ),
        ] {
            let res = classify_mcp_action("body_state", &payload).expect("delegate classified");
            assert_eq!(res.0, expected_action);
            assert_eq!(res.1.as_deref(), Some(expected_target));
            assert!(!pdp
                .evaluate(&PolicyRequest {
                    action: res.0,
                    target: res.1,
                    dry_run: false,
                    confirmed: false,
                })
                .allowed);
        }
    }

    #[test]
    fn test_domain_tools_share_identical_policy_classification_with_body_state() {
        for (domain_tool, payload) in [
            (
                "body_handoff",
                serde_json::json!({
                    "action": "locks",
                    "lock_action": "release",
                    "resource_id": "res-1",
                    "force": true
                }),
            ),
            (
                "body_governance",
                serde_json::json!({
                    "action": "memory_override",
                    "winner_id": "m1",
                    "retire_ids": ["m2"]
                }),
            ),
            (
                "body_fact_write",
                serde_json::json!({
                    "action": "fact_node_upsert",
                    "node_type": "project",
                    "label": "demo"
                }),
            ),
            (
                "body_ops_state",
                serde_json::json!({
                    "action": "runtime_mode",
                    "mode": "bypass"
                }),
            ),
        ] {
            let legacy = classify_mcp_action("body_state", &payload);
            let domain = classify_mcp_action(domain_tool, &payload);
            assert_eq!(
                domain, legacy,
                "Policy classification mismatch for {domain_tool}: {domain:?} vs {legacy:?}"
            );
        }
    }
}
