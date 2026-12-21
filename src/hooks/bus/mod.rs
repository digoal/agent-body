//! 脑体神经总线（Brain-Body Bus）抽象模块（RFC 24 / v1.4 B1）

pub mod pipeline;
pub mod types;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub use pipeline::{CapabilityNegotiator, NegotiatedSurface, PipelineResult, ReflexPipeline};
pub use types::{
    BrainConnector, BusContext, BusInvocation, BusPrimitive, BusVerdict, ClientCapabilityProfile,
    EnforcementTier, MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};
