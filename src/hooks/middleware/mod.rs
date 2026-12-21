//! 传输无关反射中间件层（Middleware · RFC 24 / v1.4 B1）

pub mod capability_audit;
pub mod ifc_guard;
pub mod pdp_guard;
pub mod trajectory_distill;

pub use capability_audit::{AuditObservation, CapabilityAuditMiddleware};
pub use ifc_guard::{IfcGuardMiddleware, IfcOutputScrubMiddleware};
pub use pdp_guard::PdpGuardMiddleware;
pub use trajectory_distill::{
    DistillPostMiddleware, DualAuditMiddleware, TrajectoryGuardMiddleware,
};

use crate::body::pdp_engine::PolicyMode;
use crate::hooks::bus::ReflexPipeline;

/// 构造默认最小守护管线（`PdpGuard` -> `CapabilityAudit`）
pub fn default_guard_pipeline(mode: PolicyMode) -> ReflexPipeline {
    let mut pipeline = ReflexPipeline::new();
    pipeline
        .register(PdpGuardMiddleware::baseline(mode))
        .register(CapabilityAuditMiddleware::new());
    pipeline
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::body::pdp_engine::{DeclarativePdpEngine, PolicyEffect, PolicyRule};
    use crate::body::AgentIdentity;
    use crate::hooks::bridge_clients::BridgeClient;
    use crate::hooks::bus::{
        BusContext, BusInvocation, BusPrimitive, BusVerdict, ClientCapabilityProfile,
    };

    fn permit_run_command_rule() -> PolicyRule {
        PolicyRule {
            id: "permit-run-command".to_string(),
            effect: PolicyEffect::Permit,
            principal_pattern: "*".to_string(),
            action_pattern: "run_command".to_string(),
            resource_pattern: "*".to_string(),
            namespace: "agent-body".to_string(),
            conditions: Vec::new(),
        }
    }

    fn deny_rm_rule() -> PolicyRule {
        PolicyRule {
            id: "deny-rm-rf".to_string(),
            effect: PolicyEffect::Forbid,
            principal_pattern: "*".to_string(),
            action_pattern: "run_command".to_string(),
            resource_pattern: "*rm -rf /*".to_string(),
            namespace: "agent-body".to_string(),
            conditions: Vec::new(),
        }
    }

    fn make_inv(cmd: &str) -> BusInvocation {
        BusInvocation::new(
            "trace-mw-1",
            "hook.claude.run_command",
            AgentIdentity {
                agent_id: "agt-mw-test".to_string(),
                principal: "user:dev".to_string(),
                client: "claude".to_string(),
                session_id: "s-mw".to_string(),
            },
            ClientCapabilityProfile::for_bridge_client(BridgeClient::Claude),
            BusPrimitive::Guard,
            "run_command",
            json!({
                "cwd": "/tmp/ws",
                "toolCall": { "name": "run_command", "args": { "command": cmd } }
            }),
        )
    }

    #[test]
    fn test_pdp_and_audit_middleware_enforce_and_shadow() {
        let sink = Arc::new(Mutex::new(Vec::<AuditObservation>::new()));
        let enforce_engine = Arc::new(
            DeclarativePdpEngine::new(
                vec![permit_run_command_rule(), deny_rm_rule()],
                PolicyMode::Enforce,
            )
            .expect("valid policy rule"),
        );

        let mut enforce_pipe = ReflexPipeline::new();
        enforce_pipe
            .register(PdpGuardMiddleware::new(enforce_engine))
            .register(CapabilityAuditMiddleware::with_sink(Arc::clone(&sink)));

        // 1. 安全调用 -> Allow + 记录观测
        let safe_inv = make_inv("cargo check");
        let mut ctx_safe = BusContext::new("pre_tool");
        let res_safe = enforce_pipe.execute(&mut ctx_safe, &safe_inv);
        assert!(!res_safe.verdict.is_deny());
        assert_eq!(res_safe.executed_middlewares, vec!["pdp_guard", "capability_audit"]);
        assert_eq!(sink.lock().unwrap().len(), 1);
        assert_eq!(sink.lock().unwrap()[0].enforcement_tier, "active_enforced");
        assert_eq!(sink.lock().unwrap()[0].action_id, safe_inv.envelope.action_id);

        // 2. 命中禁止规则 (Enforce) -> Deny + 仍记录观测
        let danger_inv = make_inv("rm -rf /");
        let mut ctx_deny = BusContext::new("pre_tool");
        let res_deny = enforce_pipe.execute(&mut ctx_deny, &danger_inv);
        match res_deny.verdict {
            BusVerdict::Deny { recovery_hint, .. } => {
                assert!(!recovery_hint.is_empty());
            }
            other => panic!("expected Deny verdict, got {other:?}"),
        }
        assert_eq!(res_deny.short_circuited_by, Some("pdp_guard"));
        assert_eq!(sink.lock().unwrap().len(), 2);

        // 3. 同一危险调用 (LogOnly) -> Allow + [PDP shadow] 注释
        let shadow_engine = Arc::new(
            DeclarativePdpEngine::new(
                vec![permit_run_command_rule(), deny_rm_rule()],
                PolicyMode::LogOnly,
            )
            .expect("valid policy rule"),
        );
        let mut shadow_pipe = ReflexPipeline::new();
        shadow_pipe
            .register(PdpGuardMiddleware::new(shadow_engine))
            .register(CapabilityAuditMiddleware::with_sink(Arc::clone(&sink)));

        let mut ctx_shadow = BusContext::new("pre_tool");
        let res_shadow = shadow_pipe.execute(&mut ctx_shadow, &danger_inv);
        assert!(!res_shadow.verdict.is_deny());
        assert!(res_shadow
            .annotations
            .iter()
            .any(|a| a.contains("[PDP shadow]")));
        assert_eq!(sink.lock().unwrap().len(), 3);
    }
}
