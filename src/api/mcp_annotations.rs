//! Standard MCP `annotations` metadata for all 47 tools.
//!
//! Compact shapes are intentionally used for:
//! - `core` profile (10 tools): keeps serialized `tools/list` array `< 4096 B`.
//! - 4 domain tools (`body_handoff`, `body_governance`, `body_fact_write`,
//!   `body_ops_state`): keeps each tool `<= 4075 B` in `dev`/`ops`.
//!
//! All other 33 tools in `dev`/`ops`/`full` expose full 4-field MCP annotations.

use serde_json::{json, Value};
use crate::api::mcp_schemas_domains::is_body_state_domain_tool;
use crate::config::McpToolProfile;

const CORE_READONLY_TOOLS: &[&str] = &[
    "body_brief",
    "body_fact_query",
    "body_asset_search",
    "body_placement_suggest",
    "body_port_check",
    "body_links_impact",
    "body_memory_search",
];

fn full_annotation(
    read_only: bool,
    destructive: bool,
    idempotent: bool,
    open_world: bool,
) -> Value {
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": idempotent,
        "openWorldHint": open_world
    })
}

/// Returns the standard MCP `annotations` object for a tool under the given profile.
pub fn annotations_for_tool(profile: McpToolProfile, tool_name: &str) -> Value {
    if profile == McpToolProfile::Core {
        return if CORE_READONLY_TOOLS.contains(&tool_name) {
            json!({ "readOnlyHint": true })
        } else {
            json!({ "readOnlyHint": false, "destructiveHint": false })
        };
    }

    if is_body_state_domain_tool(tool_name) {
        return json!({ "readOnlyHint": false, "destructiveHint": false });
    }

    match tool_name {
        // Read-only, idempotent, closed-world tools
        "body_brief"
        | "body_fact_query"
        | "body_asset_search"
        | "body_placement_suggest"
        | "body_placement_rules"
        | "body_port_check"
        | "body_links_impact"
        | "body_links_query"
        | "body_links_visualize"
        | "body_links_audit"
        | "body_codegraph_bridge"
        | "body_env_processes"
        | "body_env_show"
        | "body_memory_search"
        | "body_changes_since"
        | "body_analytics_heatmap"
        | "body_analytics_trend"
        | "body_lock_list"
        | "body_lock_deadlock_check"
        | "body_mcp_catalog"
        | "body_skill_route"
        | "body_audit_query" => full_annotation(true, false, true, false),

        // Read-only, idempotent, open-world probes
        "body_service_contact" | "body_mesh_query" => full_annotation(true, false, true, true),

        // Non-destructive, idempotent local writes / generators
        "body_asset_register"
        | "body_asset_scan"
        | "body_lock_release"
        | "body_hook_pre"
        | "body_hook_generate"
        | "body_analytics_export" => full_annotation(false, false, true, false),

        // Non-destructive, non-idempotent state appends / coordination
        "body_memory_add"
        | "body_hook_post"
        | "body_lock_acquire"
        | "body_lock_wait"
        | "body_placement_learn"
        | "body_demo_scenario"
        | "body_benchmark"
        | "body_feedback" => full_annotation(false, false, false, false),

        // Governed tools that can mutate/delete files or retire records when apply/dry_run=false
        "body_session_close"
        | "body_env_gc"
        | "body_links_repair"
        | "body_memory_audit" => full_annotation(false, true, false, false),

        // Unified legacy state router (exposed in full profile)
        "body_state" => full_annotation(false, false, false, false),

        // Safe conservative default
        _ => full_annotation(false, false, false, false),
    }
}

/// Attaches standard MCP `annotations` to every tool schema in the list.
pub fn attach_annotations(profile: McpToolProfile, mut schemas: Vec<Value>) -> Vec<Value> {
    for schema in &mut schemas {
        let name = schema
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(obj) = schema.as_object_mut() {
            obj.insert(
                "annotations".to_string(),
                annotations_for_tool(profile, &name),
            );
        }
    }
    schemas
}
