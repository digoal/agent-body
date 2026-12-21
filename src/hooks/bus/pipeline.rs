//! 脑体总线确定性反射管线与能力协商器（RFC 24 / v1.4 B1）

use std::sync::Arc;

use serde::Serialize;

use super::types::{
    BusContext, BusInvocation, BusVerdict, ClientCapabilityProfile, EnforcementTier,
    MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};

/// 单次反射管线执行结果
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineResult {
    pub verdict: BusVerdict,
    pub annotations: Vec<String>,
    pub executed_middlewares: Vec<&'static str>,
    pub short_circuited_by: Option<&'static str>,
}

/// 确定性偏序管线：`Pre` -> `Post` -> `Observe`
///
/// - `Pre` / `Post` 阶段遇到 `ShortCircuit` 立即截断后续拦截阶段；
/// - `Observe` 阶段始终执行，且绝不能覆盖或降级既定裁决。
#[derive(Default)]
pub struct ReflexPipeline {
    middlewares: Vec<Arc<dyn ReflexMiddleware>>,
}

impl ReflexPipeline {
    pub fn new() -> Self {
        Self {
            middlewares: Vec::new(),
        }
    }

    pub fn register<M: ReflexMiddleware + 'static>(&mut self, mw: M) -> &mut Self {
        self.middlewares.push(Arc::new(mw));
        self
    }

    pub fn register_arc(&mut self, mw: Arc<dyn ReflexMiddleware>) -> &mut Self {
        self.middlewares.push(mw);
        self
    }

    pub fn execute(&self, ctx: &mut BusContext, inv: &BusInvocation) -> PipelineResult {
        let mut verdict: Option<BusVerdict> = None;
        let mut short_circuited_by: Option<&'static str> = None;
        let mut executed_middlewares: Vec<&'static str> = Vec::with_capacity(self.middlewares.len());

        // 1. Pre 阶段（阻断优先）
        for mw in self.middlewares.iter().filter(|m| m.phase() == MiddlewarePhase::Pre) {
            executed_middlewares.push(mw.name());
            match mw.handle(ctx, inv) {
                MiddlewareOutcome::Continue => {}
                MiddlewareOutcome::Annotate(note) => {
                    if !note.trim().is_empty() {
                        ctx.annotations.push(note);
                    }
                }
                MiddlewareOutcome::ShortCircuit(v) => {
                    verdict = Some(v);
                    short_circuited_by = Some(mw.name());
                    ctx.trace.push(format!("short_circuit:pre:{}", mw.name()));
                    break;
                }
            }
        }

        // 2. Post 阶段（若 Pre 已截断则跳过）
        if short_circuited_by.is_none() {
            for mw in self.middlewares.iter().filter(|m| m.phase() == MiddlewarePhase::Post) {
                executed_middlewares.push(mw.name());
                match mw.handle(ctx, inv) {
                    MiddlewareOutcome::Continue => {}
                    MiddlewareOutcome::Annotate(note) => {
                        if !note.trim().is_empty() {
                            ctx.annotations.push(note);
                        }
                    }
                    MiddlewareOutcome::ShortCircuit(v) => {
                        verdict = Some(v);
                        short_circuited_by = Some(mw.name());
                        ctx.trace.push(format!("short_circuit:post:{}", mw.name()));
                        break;
                    }
                }
            }
        }

        // 3. Observe 阶段（零阻断记账：始终执行，绝不可覆盖裁决）
        for mw in self.middlewares.iter().filter(|m| m.phase() == MiddlewarePhase::Observe) {
            executed_middlewares.push(mw.name());
            match mw.handle(ctx, inv) {
                MiddlewareOutcome::Continue => {}
                MiddlewareOutcome::Annotate(note) => {
                    if !note.trim().is_empty() {
                        ctx.annotations.push(note);
                    }
                }
                MiddlewareOutcome::ShortCircuit(_) => {
                    ctx.trace.push(format!(
                        "observe_short_circuit_ignored:{}",
                        mw.name()
                    ));
                }
            }
        }

        let final_verdict = match verdict {
            Some(BusVerdict::Allow { mut annotations }) => {
                for note in &ctx.annotations {
                    if !annotations.contains(note) {
                        annotations.push(note.clone());
                    }
                }
                BusVerdict::Allow { annotations }
            }
            Some(other) => other,
            None => BusVerdict::Allow {
                annotations: ctx.annotations.clone(),
            },
        };

        PipelineResult {
            verdict: final_verdict,
            annotations: ctx.annotations.clone(),
            executed_middlewares,
            short_circuited_by,
        }
    }
}

/// 能力协商输出：如实汇报当前强制力、生效拦截层与升级建议
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NegotiatedSurface {
    pub enforcement_tier: EnforcementTier,
    pub active_layers: Vec<&'static str>,
    pub recommended_upgrades: Vec<&'static str>,
}

/// 客户端能力协商器
pub struct CapabilityNegotiator;

impl CapabilityNegotiator {
    pub fn negotiate(profile: &ClientCapabilityProfile) -> NegotiatedSurface {
        let mut active_layers = Vec::new();
        if profile.native_hook {
            active_layers.push("native_hook");
        }
        if profile.mcp_gateway {
            active_layers.push("mcp_gateway");
        }
        if profile.shell_shim {
            active_layers.push("shell_shim");
        }
        if profile.git_hook {
            active_layers.push("git_hook");
        }
        if profile.lsp_bridge {
            active_layers.push("lsp_bridge");
        }
        if profile.llm_proxy {
            active_layers.push("llm_proxy");
        }

        let mut recommended_upgrades = Vec::new();
        if !profile.mcp_gateway {
            recommended_upgrades.push("mcp_gateway");
        }
        if !profile.native_hook && !profile.shell_shim {
            recommended_upgrades.push("shell_shim");
        }

        NegotiatedSurface {
            enforcement_tier: profile.enforcement_tier(),
            active_layers,
            recommended_upgrades,
        }
    }
}
