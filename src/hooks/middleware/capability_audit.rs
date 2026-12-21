//! 能力分级观测中间件（`CapabilityAuditMiddleware` · RFC 24 / v1.4 B1）
//!
//! 挂接在 `Observe` 阶段，零 DB、零阻断地记录调用身份、强制力分级与原语类型，
//! 为后续双域规范审计与 `SovereignLedgerEngine` 诚实分级提供统一观测入口。

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::hooks::bus::{
    BusContext, BusInvocation, MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};

/// 单次总线调用的轻量观测记录
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditObservation {
    pub action_id: String,
    pub trace_id: String,
    pub client_id: String,
    pub agent_id: String,
    pub enforcement_tier: String,
    pub primitive: String,
    pub target: String,
}

/// 零阻断 `Observe` 阶段审计记录中间件
#[derive(Debug, Clone, Default)]
pub struct CapabilityAuditMiddleware {
    sink: Option<Arc<Mutex<Vec<AuditObservation>>>>,
}

impl CapabilityAuditMiddleware {
    pub fn new() -> Self {
        Self { sink: None }
    }

    pub fn with_sink(sink: Arc<Mutex<Vec<AuditObservation>>>) -> Self {
        Self { sink: Some(sink) }
    }
}

impl ReflexMiddleware for CapabilityAuditMiddleware {
    fn name(&self) -> &'static str {
        "capability_audit"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Observe
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let tier = inv.capabilities.enforcement_tier().as_str().to_string();
        ctx.metadata
            .insert("enforcement_tier".to_string(), json!(tier));
        ctx.metadata.insert(
            "client_id".to_string(),
            json!(inv.capabilities.client_id.clone()),
        );
        ctx.metadata.insert(
            "agent_id".to_string(),
            json!(inv.identity.agent_id.clone()),
        );
        ctx.metadata.insert(
            "action_id".to_string(),
            json!(inv.envelope.action_id.clone()),
        );
        ctx.metadata.insert(
            "primitive".to_string(),
            json!(inv.primitive.as_str()),
        );

        if let Some(ref sink) = self.sink {
            if let Ok(mut guard) = sink.lock() {
                guard.push(AuditObservation {
                    action_id: inv.envelope.action_id.clone(),
                    trace_id: inv.envelope.trace_id.clone(),
                    client_id: inv.capabilities.client_id.clone(),
                    agent_id: inv.identity.agent_id.clone(),
                    enforcement_tier: tier,
                    primitive: inv.primitive.as_str().to_string(),
                    target: inv.target.clone(),
                });
            }
        }

        MiddlewareOutcome::Continue
    }
}
