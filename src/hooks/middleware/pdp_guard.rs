//! 中央 PDP 反射中间件（`PdpGuardMiddleware` · RFC 24 / v1.4 B1）
//!
//! 传输无关地封装 [`crate::body::pdp_engine::PolicyEngine`]，按 `Fail-Closed`
//! 原则在 `Pre` 阶段拦截越权或高危调用，并返回带 `recovery_hint` 的结构化拒止。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::body::envelope::AutonomyLevel;
use serde_json::json;

use crate::body::pdp_engine::{
    DeclarativePdpEngine, PolicyContext, PolicyEngine, PolicyFallback, PolicyMode,
};
use crate::hooks::bus::{
    BusContext, BusInvocation, BusVerdict, MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};

/// 挂接在脑体总线 `Pre` 阶段的中央 PDP 策略裁决中间件
pub struct PdpGuardMiddleware {
    engine: Arc<dyn PolicyEngine>,
    namespace: String,
    default_autonomy: AutonomyLevel,
}

impl PdpGuardMiddleware {
    pub fn new(engine: Arc<dyn PolicyEngine>) -> Self {
        Self {
            engine,
            namespace: "agent-body".to_string(),
            default_autonomy: AutonomyLevel::L1Autonomic,
        }
    }

    pub fn baseline(mode: PolicyMode) -> Self {
        Self::new(Arc::new(DeclarativePdpEngine::baseline(mode)))
    }

    pub fn with_namespace(mut self, ns: impl Into<String>) -> Self {
        self.namespace = ns.into();
        self
    }

    pub fn with_default_autonomy(mut self, level: AutonomyLevel) -> Self {
        self.default_autonomy = level;
        self
    }

    fn extract_resource(inv: &BusInvocation) -> String {
        let args = inv
            .payload
            .get("toolCall")
            .and_then(|tc| tc.get("args"))
            .or_else(|| inv.payload.get("arguments"));
        for key in ["path", "file_path", "target", "command", "CommandLine", "cmd", "url"] {
            if let Some(s) = args.and_then(|a| a.get(key)).and_then(|v| v.as_str()) {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        for key in ["path", "command"] {
            if let Some(s) = inv.payload.get(key).and_then(|v| v.as_str()) {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        inv.target.clone()
    }
}

impl ReflexMiddleware for PdpGuardMiddleware {
    fn name(&self) -> &'static str {
        "pdp_guard"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Pre
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let principal = if inv.identity.principal.trim().is_empty() {
            inv.identity.agent_id.clone()
        } else {
            inv.identity.principal.clone()
        };
        let mut attributes = BTreeMap::new();
        attributes.insert(
            "client_id".to_string(),
            inv.capabilities.client_id.clone(),
        );
        attributes.insert(
            "enforcement_tier".to_string(),
            inv.capabilities.enforcement_tier().as_str().to_string(),
        );
        attributes.insert(
            "primitive".to_string(),
            inv.primitive.as_str().to_string(),
        );
        attributes.insert(
            "action_id".to_string(),
            inv.envelope.action_id.clone(),
        );

        let pctx = PolicyContext {
            principal,
            action: inv.target.clone(),
            resource: Self::extract_resource(inv),
            namespace: self.namespace.clone(),
            autonomy: inv
                .envelope
                .autonomy_level
                .map(map_sdk_autonomy)
                .unwrap_or(self.default_autonomy),
            dry_run: false,
            confirmed: false,
            admin_state: Default::default(),
            owner_state: Default::default(),
            attributes,
        };

        let eval = self.engine.evaluate(&pctx);
        ctx.metadata
            .insert("pdp_allowed".to_string(), json!(eval.allowed));
        ctx.metadata
            .insert("pdp_latency_us".to_string(), json!(eval.latency_us));
        ctx.metadata
            .insert("pdp_matched_rules".to_string(), json!(eval.matched_rules));

        if !eval.allowed {
            let (code, reason, recovery_hint) = match eval.fallback {
                Some(PolicyFallback::DenyTerminate { code, reason }) => (
                    code,
                    reason,
                    "This action is strictly forbidden by central PDP policy.".to_string(),
                ),
                Some(PolicyFallback::EscalateConfirm {
                    code,
                    reason,
                    approval_scope,
                }) => (
                    code,
                    reason,
                    format!("Requires explicit confirmation for scope `{approval_scope}`."),
                ),
                Some(PolicyFallback::DenyWithPrescription {
                    code,
                    reason,
                    prescription,
                    safe_alternative,
                }) => (
                    code,
                    reason,
                    format!("{prescription} Safe alternative: {safe_alternative}"),
                ),
                None => (
                    "PDP_DENY".to_string(),
                    format!("Central PDP denied action `{}`", inv.target),
                    "Review policy rules or request a narrower action.".to_string(),
                ),
            };
            return MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
                code,
                reason,
                recovery_hint,
            });
        }

        if eval.shadow_would_deny {
            return MiddlewareOutcome::Annotate(format!(
                "[PDP shadow] would deny `{}` (rules: {})",
                inv.target,
                eval.matched_rules.join(", ")
            ));
        }

        MiddlewareOutcome::Continue
    }
}

fn map_sdk_autonomy(level: agent_body_sdk::AutonomyLevel) -> AutonomyLevel {
    match level {
        agent_body_sdk::AutonomyLevel::L0Observe => AutonomyLevel::L0Observe,
        agent_body_sdk::AutonomyLevel::L1Autonomic => AutonomyLevel::L1Autonomic,
        agent_body_sdk::AutonomyLevel::L2Supervised => AutonomyLevel::L2Supervised,
        agent_body_sdk::AutonomyLevel::L3Forbidden => AutonomyLevel::L3Forbidden,
    }
}
