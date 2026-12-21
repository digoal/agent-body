//! 脑体总线接入适配层（Connectors · RFC 24 / v1.4 B1）

pub mod mcp_gateway;
pub mod native;
pub mod native_render;

pub use mcp_gateway::{
    compute_upstream_digest, evaluate_upstream_supply_chain, gateway_default_pdp_engine,
    namespace_tool_name, split_namespaced_tool, McpGatewayConnector, UpstreamSupplyChainOutcome,
    GATEWAY_PDP_NAMESPACE, NAMESPACE_SEP,
};
pub use native::NativeHookConnector;
pub use native_render::render_outgoing_response;
