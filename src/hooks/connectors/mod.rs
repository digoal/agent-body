//! 脑体总线接入适配层（Connectors · RFC 24 / v1.4 B1–B3）

pub mod mcp_gateway;
pub mod native;
pub mod native_render;
pub mod shell_shim;
mod shell_shim_net_sql;
mod shell_shim_rules;
pub mod shim_lifecycle;

pub use mcp_gateway::{
    compute_upstream_digest, evaluate_upstream_supply_chain, gateway_default_pdp_engine,
    namespace_tool_name, split_namespaced_tool, McpGatewayConnector, UpstreamSupplyChainOutcome,
    GATEWAY_PDP_NAMESPACE, NAMESPACE_SEP,
};
pub use native::NativeHookConnector;
pub use native_render::render_outgoing_response;
pub use shell_shim::{
    evaluate_shim_command, format_shim_deny_stderr, is_readonly_fast_path,
    shell_shim_default_pdp_engine, try_dispatch_argv0_shim, ShellShimConnector, ShimEvalOutcome,
    SHIM_DENY_EXIT_CODE, SHIM_NOT_FOUND_EXIT_CODE, SHIM_PDP_NAMESPACE,
};
pub use shim_lifecycle::{
    default_shim_dir, format_activation_snippet, format_install_report, format_status_report,
    format_uninstall_report, has_active_shims, install_shims, is_shim_dir_on_path,
    is_supported_shim_command, parse_shim_commands, read_shim_manifest, resolve_real_binary,
    shim_status, uninstall_shims, ShimCommandStatus, ShimInstallOptions, ShimInstallReport,
    ShimManifest, ShimStatusReport, ShimUninstallReport, ENV_SHIM_BYPASS, ENV_SHIM_DIR,
    SHIM_COMMANDS, SHIM_MANIFEST_FILE, SHIM_MANIFEST_SCHEMA,
};
