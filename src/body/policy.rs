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
}

fn default_policy_max_autonomy() -> String {
    "L2_SUPERVISED".to_string()
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            allowed_actions: Vec::new(),
            max_autonomy: default_policy_max_autonomy(),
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

    pub fn validate(&self) -> Result<()> {
        self.to_scope().map(|_| ())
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
}

impl PolicyDecisionPoint {
    pub fn new(scope: CapabilityScope) -> Self {
        Self { scope }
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
        Ok(Self::new(config.to_scope()?))
    }

    pub fn evaluate(&self, request: &PolicyRequest) -> EnvelopeDecision {
        if !self.scope.allows(&request.action) {
            return EnvelopeDecision {
                action: request.action.clone(),
                target: request.target.clone().unwrap_or_default(),
                level: AutonomyLevel::L3Forbidden,
                level_code: AutonomyLevel::L3Forbidden.as_str().to_string(),
                allowed: false,
                requires_confirmation: false,
                reason: format!("action '{}' is outside the capability scope", request.action),
            };
        }
        let mut decision = Self::evaluate_action_with_confirmation(
            &request.action,
            request.target.as_deref(),
            request.dry_run,
            request.confirmed,
        );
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
        let Some((action, target, dry_run)) = classify_mcp_high_risk(name, args) else {
            return EnvelopeDecision {
                action: name.to_string(),
                target: String::new(),
                level: AutonomyLevel::L0Observe,
                level_code: AutonomyLevel::L0Observe.as_str().to_string(),
                allowed: true,
                requires_confirmation: false,
                reason: "MCP handler policy applies".to_string(),
            };
        };
        self.evaluate(&PolicyRequest {
            action,
            target,
            dry_run,
            confirmed: args.get("confirm").and_then(|v| v.as_bool()).unwrap_or(false),
        })
    }
}

fn classify_mcp_high_risk(
    name: &str,
    args: &serde_json::Value,
) -> Option<(String, Option<String>, bool)> {
    let target = args
        .get("path")
        .or_else(|| args.get("file_path"))
        .or_else(|| args.get("target"))
        .or_else(|| args.get("memory_id"))
        .or_else(|| args.get("resource_id"))
        .or_else(|| args.get("dest_dir"))
        .and_then(|value| value.as_str())
        .map(str::to_string);
    match name {
        "body_lock_release" if args.get("force").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some(("lock_force_release".to_string(), target, false))
        }
        "body_mesh_query" if args.get("action").and_then(|v| v.as_str()) == Some("transfer_send") => {
            Some(("mesh_transfer_send".to_string(), target, false))
        }
        "body_mesh_query" if args.get("action").and_then(|v| v.as_str()) == Some("transfer_accept") => {
            Some(("mesh_transfer_accept".to_string(), target, false))
        }
        "body_state" if args.get("action").and_then(|v| v.as_str()) == Some("memory_trust_update") => {
            Some(("memory_trust_update".to_string(), target, false))
        }
        "body_state"
            if args.get("action").and_then(|v| v.as_str()) == Some("runtime_mode")
                && ["mode", "shadow_primary", "mcp_profile"]
                    .iter()
                    .any(|key| args.get(*key).is_some()) =>
        {
            Some(("runtime_mode_update".to_string(), target, false))
        }
        "body_env_gc" if args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some(("env_gc".to_string(), target, false))
        }
        "body_links_repair" if args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false) => {
            Some(("link_repair_apply".to_string(), target, false))
        }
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
            ("body_env_gc", serde_json::json!({"apply": true})),
            (
                "body_links_repair",
                serde_json::json!({"apply": true}),
            ),
        ] {
            assert!(!pdp.evaluate_mcp(name, &args).allowed);
        }
        assert!(pdp
            .evaluate_mcp(
                "body_links_repair",
                &serde_json::json!({"apply": false})
            )
            .allowed);
    }

    #[test]
    fn policy_config_parses_scope_and_rejects_invalid_values() {
        let config = PolicyConfig {
            allowed_actions: vec![" env_gc ".to_string(), "env_gc".to_string()],
            max_autonomy: "l1_autonomic".to_string(),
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
    }
}
