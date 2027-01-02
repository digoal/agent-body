use serde_json::Value;
use crate::config::McpToolProfile;
pub use crate::api::mcp_schemas_domains::{
    domain_tool_actions, domain_tool_for_body_state_action, is_body_state_domain_tool,
    BODY_FACT_WRITE_ACTIONS, BODY_GOVERNANCE_ACTIONS, BODY_HANDOFF_ACTIONS,
    BODY_OPS_STATE_ACTIONS, DOMAIN_BODY_STATE_TOOL_NAMES,
};
pub use crate::api::mcp_schemas_ops::tool_input_examples;

/// Core 档位（10 个高频核心工具）：将 tools/list Schema 体积压减 92.8%（tools 数组 3,589 B vs full 49,865 B），大幅降低每轮上下文工具税
pub const CORE_TOOL_NAMES: &[&str] = &[
    "body_brief",
    "body_fact_query",
    "body_asset_search",
    "body_placement_suggest",
    "body_port_check",
    "body_links_impact",
    "body_memory_search",
    "body_memory_add",
    "body_hook_pre",
    "body_state",
];

/// Dev 档位追加工具（+8 研发工具，共 18 个）
pub const DEV_EXTRA_TOOL_NAMES: &[&str] = &[
    "body_asset_register",
    "body_asset_scan",
    "body_links_query",
    "body_links_audit",
    "body_links_repair",
    "body_codegraph_bridge",
    "body_hook_post",
    "body_session_close",
];

/// Ops 档位追加工具（+10 运维治理工具，共 20 个）
pub const OPS_EXTRA_TOOL_NAMES: &[&str] = &[
    "body_env_processes",
    "body_env_show",
    "body_env_gc",
    "body_lock_acquire",
    "body_lock_release",
    "body_lock_list",
    "body_changes_since",
    "body_audit_query",
    "body_feedback",
    "body_benchmark",
];

/// Core 档位允许的 body_state 操作子集（7 个核心动作，拆解高动作数 God Tool 膨胀）
pub const CORE_BODY_STATE_ACTIONS: &[&str] = &[
    "manifest",
    "vitals",
    "envelope",
    "handoff_save",
    "handoff_resume",
    "heal",
    "locks",
];

/// Dev 档位允许的 body_state 操作子集（开发调试相关只读与稳态操作，排除运维模式切换与性能写操作）
pub const DEV_BODY_STATE_ACTIONS: &[&str] = &[
    "manifest",
    "vitals",
    "envelope",
    "handoff_save",
    "handoff_resume",
    "heal",
    "locks",
    "memory_quarantine",
    "memory_demoted",
    "memory_conflicts",
    "memory_override",
    "memory_detail",
    "memory_quality",
    "memory_boost",
    "memory_downweight",
    "memory_govern",
    "sessions",
    "tool_stats",
    "dashboard",
    "asset_segments",
    "skill_audit",
    "skill_vault_park",
    "skill_vault_restore",
    "skill_wake",
    "skill_unstage",
    "artifacts_sync",
    "artifacts_collisions",
    "artifact_check_create",
    "artifact_promote_canonical",
    "session_resources",
    "session_register_resource",
    "session_reclaim",
    "anti_entropy_report",
    "anti_entropy_repair",
    "evolution_obs",
    "evolution_snapshot",
    "fact_asset_upsert",
    "fact_segment_upsert",
    "fact_segment_delete",
    "fact_node_upsert",
    "fact_node_delete",
    "fact_nodes_list",
    "fact_edge_upsert",
    "fact_edge_delete",
    "fact_edge_feedback",
    "fact_edges_list",
    "sovereign_ledger",
    "undo_list",
    "undo_rollback",
    "preflight_edit",
    "taint_status",
    "taint_clear",
    "task_claim",
    "task_release",
    "task_list",
    "feature_scorecard",
    "work_receipt_generate",
    "work_receipt_verify",
    "work_receipt_list",
    "idempotency_list",
    "task_renew",
    "task_delegate",
    "approval_request",
    "approval_pending",
    "approval_decide",
    "saga_list",
    "saga_compensate",
    "change_window_status",
    "emp_card",
    "role_list",
    "role_recall",
    "issue_candidates", "issue_draft", "issue_mark",
    "awaken_status", "awaken_pulse", "awaken_run", "awaken_settle",
];

/// 全部已知的 body_state action（含兼容别名），用于区分“未知动作”与“高档位受限动作”
pub const ALL_BODY_STATE_ACTIONS: &[&str] = &[
    "manifest",
    "vitals",
    "envelope",
    "handoff_save",
    "handoff_resume",
    "heal",
    "locks",
    "peers",
    "memory_trust_update",
    "memory_quarantine",
    "memory_demote",
    "memory_restore",
    "memory_demoted",
    "memory_conflicts",
    "memory_override",
    "memory_detail",
    "memory_quality",
    "memory_boost",
    "memory_downweight",
    "memory_govern",
    "audit_pending_intents",
    "runtime_mode",
    "runtime_status",
    "ab_report",
    "ab_compare",
    "perf_snapshot",
    "perf_report",
    "perf_awr",
    "perf_snapshots",
    "perf_reports",
    "perf_delete",
    "delete_snapshot",
    "delete_perf_report",
    "delete_awr_report",
    "perf_tune",
    "metrics",
    "sessions",
    "tool_stats",
    "statements",
    "dashboard",
    "asset_segments",
    "skill_audit",
    "skill_vault_park",
    "skill_vault_restore",
    "skill_wake",
    "skill_unstage",
    "artifacts_sync",
    "artifacts_collisions",
    "artifact_check_create",
    "artifact_promote_canonical",
    "session_resources",
    "session_register_resource",
    "session_reclaim",
    "anti_entropy_report",
    "anti_entropy_repair",
    "evolution_obs",
    "evolution_snapshot",
    "fact_asset_upsert",
    "fact_segment_upsert",
    "fact_segment_delete",
    "fact_node_upsert",
    "fact_node_delete",
    "fact_nodes_list",
    "fact_edge_upsert",
    "fact_edge_delete",
    "fact_edge_feedback",
    "fact_edges_list",
    "sovereign_ledger",
    "undo_list",
    "undo_rollback",
    "preflight_edit",
    "taint_status",
    "taint_clear",
    "task_claim",
    "task_release",
    "task_list",
    "feature_scorecard",
    "work_receipt_generate",
    "work_receipt_verify",
    "work_receipt_list",
    "idempotency_list",
    "task_renew",
    "task_delegate",
    "approval_request",
    "approval_pending",
    "approval_decide",
    "saga_list",
    "saga_compensate",
    "change_window_status",
    "emp_card",
    "shift_dispatch",
    "shift_complete",
    "emp_self_retro", "emp_retro_commit", "emp_exec_summary", "emp_hr_funnel",
    "role_list",
    "role_recall",
    "issue_candidates", "issue_draft", "issue_mark",
    "awaken_status", "awaken_pulse", "awaken_run", "awaken_settle",
];

pub fn is_known_body_state_action(action: &str) -> bool {
    ALL_BODY_STATE_ACTIONS.contains(&action)
}

pub fn body_state_action_allowed_in_profile(profile: McpToolProfile, action: &str) -> bool {
    let canonical = match action {
        "statements" => "tool_stats",
        other => other,
    };
    match profile {
        McpToolProfile::Core => CORE_BODY_STATE_ACTIONS.contains(&canonical),
        McpToolProfile::Dev => DEV_BODY_STATE_ACTIONS.contains(&canonical),
        McpToolProfile::Ops | McpToolProfile::Full => true,
    }
}

pub fn tool_allowed_in_profile(profile: McpToolProfile, name: &str) -> bool {
    match profile {
        McpToolProfile::Full => true,
        McpToolProfile::Core => CORE_TOOL_NAMES.contains(&name),
        McpToolProfile::Dev => {
            CORE_TOOL_NAMES.contains(&name)
                || DEV_EXTRA_TOOL_NAMES.contains(&name)
                || DOMAIN_BODY_STATE_TOOL_NAMES.contains(&name)
        }
        McpToolProfile::Ops => {
            CORE_TOOL_NAMES.contains(&name)
                || OPS_EXTRA_TOOL_NAMES.contains(&name)
                || DOMAIN_BODY_STATE_TOOL_NAMES.contains(&name)
        }
    }
}

fn core_compact_description(name: &str) -> Option<&'static str> {
    match name {
        "body_brief" => Some("开工简报"),
        "body_fact_query" => Some("宿主事实查询"),
        "body_asset_search" => Some("检索资产"),
        "body_placement_suggest" => Some("放置路径建议"),
        "body_port_check" => Some("端口检测推荐"),
        "body_links_impact" => Some("变更影响推演"),
        "body_memory_search" => Some("检索长期记忆"),
        "body_memory_add" => Some("写入长期记忆"),
        "body_hook_pre" => Some("调用前置检查"),
        "body_state" => Some("State(envelope/locks/handoff)"),
        _ => None,
    }
}

fn core_allowed_properties(tool_name: &str) -> Option<&'static [&'static str]> {
    match tool_name {
        "body_brief" => Some(&["query", "session_id", "budget_tokens", "include_receipt"]),
        "body_asset_search" => Some(&[
            "query",
            "limit",
            "detail_level",
            "scope_path",
            "asset_type",
            "budget_tokens",
        ]),
        "body_memory_search" => Some(&[
            "query",
            "limit",
            "budget_tokens",
            "detail_level",
            "hybrid",
            "include_receipt",
        ]),
        "body_memory_add" => Some(&[
            "type",
            "content",
            "summary",
            "expires_at",
            "supersedes_id",
            "expected_version",
        ]),
        "body_fact_query" => Some(&["query", "fact_type", "budget_tokens"]),
        "body_links_impact" => Some(&["target", "max_depth"]),
        "body_hook_pre" => Some(&["tool_name", "args"]),
        _ => None,
    }
}

fn compact_core_schema(mut schema: Value) -> Value {
    let tool_name = schema
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if let (Some(desc), Some(obj)) = (core_compact_description(&tool_name), schema.as_object_mut()) {
        obj.insert("description".to_string(), Value::String(desc.to_string()));
    }

    if tool_name == "body_state" {
        if let Some(obj) = schema.as_object_mut() {
            obj.insert(
                "inputSchema".to_string(),
                serde_json::json!({
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": CORE_BODY_STATE_ACTIONS
                        },
                        "check_action": { "type": "string" },
                        "target": { "type": "string" },
                        "dry_run": { "type": "boolean" },
                        "from_brain": { "type": "string" },
                        "session_id": { "type": "string" },
                        "goal_summary": { "type": "string" },
                        "active_files": { "type": "array", "items": { "type": "string" } },
                        "verified_facts": { "type": "array", "items": { "type": "string" } },
                        "open_blockers": { "type": "array", "items": { "type": "string" } },
                        "next_step_hint": { "type": "string" },
                        "checkpoint_id": { "type": "string" },
                        "workspace_root": { "type": "string" },
                        "lock_action": { "type": "string" },
                        "resource_type": { "type": "string" },
                        "resource_id": { "type": "string" },
                        "scope": { "type": "string" },
                        "holder_agent": { "type": "string" },
                        "ttl_seconds": { "type": "integer" },
                        "lock_id": { "type": "string" },
                        "fencing_token": { "type": "integer" },
                        "force": { "type": "boolean" },
                        "approval_token": { "type": "string" }
                    }
                }),
            );
        }
        return schema;
    }

    let allowed_props = core_allowed_properties(&tool_name);
    if let Some(props) = schema
        .get_mut("inputSchema")
        .and_then(|s| s.get_mut("properties"))
        .and_then(|p| p.as_object_mut())
    {
        if let Some(allow) = allowed_props {
            props.retain(|k, _| allow.contains(&k.as_str()));
        }
        for prop_schema in props.values_mut() {
            if let Some(prop_obj) = prop_schema.as_object_mut() {
                prop_obj.remove("description");
                prop_obj.remove("default");
            }
        }
    }
    if let (Some(allow), Some(req)) = (
        allowed_props,
        schema
            .get_mut("inputSchema")
            .and_then(|s| s.get_mut("required"))
            .and_then(|r| r.as_array_mut()),
    ) {
        req.retain(|v| v.as_str().map(|s| allow.contains(&s)).unwrap_or(false));
    }
    schema
}

const DEV_EXCLUDED_BODY_STATE_PROPERTIES: &[&str] = &[
    "format",
    "mode",
    "shadow_primary",
    "mcp_profile",
    "hybrid",
    "use_fuzzy_index",
    "fuzzy",
    "auto_heal",
    "hard",
    "trust_level",
    "contradiction_refs",
    "label",
    "set_baseline",
    "snap_a",
    "snap_b",
    "report_id",
    "vs_baseline",
    "target_kind",
    "target_id",
];

fn narrow_dev_body_state_schema(mut schema: Value) -> Value {
    if schema.get("name").and_then(|v| v.as_str()) == Some("body_state") {
        if let Some(props) = schema
            .get_mut("inputSchema")
            .and_then(|s| s.get_mut("properties"))
            .and_then(|p| p.as_object_mut())
        {
            if let Some(action_obj) = props.get_mut("action").and_then(|a| a.as_object_mut()) {
                action_obj.insert("enum".to_string(), serde_json::json!(DEV_BODY_STATE_ACTIONS));
            }
            for key in DEV_EXCLUDED_BODY_STATE_PROPERTIES {
                props.remove(*key);
            }
        }
    }
    schema
}

/// 按 MCP Profile 过滤暴露给客户端的工具 Schema
pub fn tool_schemas_for_profile(profile: McpToolProfile) -> Vec<Value> {
    let all = all_tool_schemas();
    let is_name_in = |v: &Value, list: &[&str]| {
        v.get("name").and_then(|n| n.as_str()).is_some_and(|n| list.contains(&n))
    };
    let schemas = match profile {
        McpToolProfile::Full => all,
        McpToolProfile::Core => all
            .into_iter()
            .filter(|v| is_name_in(v, CORE_TOOL_NAMES))
            .map(compact_core_schema)
            .collect(),
        McpToolProfile::Dev => all
            .into_iter()
            .filter(|v| {
                let n = v.get("name").and_then(|x| x.as_str()).unwrap_or("");
                (CORE_TOOL_NAMES.contains(&n) && n != "body_state")
                    || DEV_EXTRA_TOOL_NAMES.contains(&n)
                    || DOMAIN_BODY_STATE_TOOL_NAMES.contains(&n)
            })
            .map(|schema| {
                crate::api::mcp_schemas_domains::narrow_dev_domain_tool_schema(
                    narrow_dev_body_state_schema(schema),
                    DEV_BODY_STATE_ACTIONS,
                    DEV_EXCLUDED_BODY_STATE_PROPERTIES,
                )
            })
            .collect(),
        McpToolProfile::Ops => all
            .into_iter()
            .filter(|v| {
                let n = v.get("name").and_then(|x| x.as_str()).unwrap_or("");
                (CORE_TOOL_NAMES.contains(&n) && n != "body_state")
                    || OPS_EXTRA_TOOL_NAMES.contains(&n)
                    || DOMAIN_BODY_STATE_TOOL_NAMES.contains(&n)
            })
            .collect(),
    };
    crate::api::mcp_annotations::attach_annotations(profile, schemas)
}

/// 按 MCP Profile 生成工具 Schema，并按需为非 `core10` 工具附加 `"defer_loading": true` 渐进披露标记。
pub fn tool_schemas_with_defer_loading(profile: McpToolProfile, defer_loading: bool) -> Vec<Value> {
    let mut schemas = tool_schemas_for_profile(profile);
    if !defer_loading {
        return schemas;
    }
    for schema in &mut schemas {
        let is_core = schema
            .get("name")
            .and_then(|n| n.as_str())
            .map(|name| {
                // full 档位下将已弃用的 body_state 大一统入口标为 defer_loading: true，core 档位保持全热加载
                if profile != McpToolProfile::Core && name == "body_state" {
                    false
                } else {
                    CORE_TOOL_NAMES.contains(&name)
                }
            })
            .unwrap_or(false);
        if !is_core {
            if let Some(obj) = schema.as_object_mut() {
                obj.insert("defer_loading".to_string(), Value::Bool(true));
            }
        }
    }
    schemas
}

/// 返回 43 个原生 MCP 工具的完整 JSON Schema 定义（从 mcp_tools.rs 拆分以遵守规约 #28 复杂度红线）
pub fn all_tool_schemas() -> Vec<Value> {
    let mut schemas = super::mcp_schemas_core::core_tool_schemas();
    schemas.extend(super::mcp_schemas_ops::ops_tool_schemas());
    if let Some(base_props) = schemas
        .iter()
        .find(|s| s.get("name").and_then(|v| v.as_str()) == Some("body_state"))
        .and_then(|s| s.get("inputSchema"))
        .and_then(|s| s.get("properties"))
        .and_then(|p| p.as_object())
        .cloned()
    {
        schemas.extend(super::mcp_schemas_domains::domain_tool_schemas(&base_props));
    }
    schemas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_tools_form_disjoint_exact_partition_of_all_body_state_actions() {
        assert_eq!(BODY_HANDOFF_ACTIONS.len(), 16);
        assert_eq!(BODY_GOVERNANCE_ACTIONS.len(), 35);
        assert_eq!(BODY_FACT_WRITE_ACTIONS.len(), 11);
        assert_eq!(BODY_OPS_STATE_ACTIONS.len(), 43);

        let mut seen = std::collections::HashSet::new();
        for group in [
            BODY_HANDOFF_ACTIONS,
            BODY_GOVERNANCE_ACTIONS,
            BODY_FACT_WRITE_ACTIONS,
            BODY_OPS_STATE_ACTIONS,
        ] {
            for act in group {
                assert!(
                    seen.insert(*act),
                    "Duplicate action '{}' across domain tools",
                    act
                );
            }
        }
        let all_set: std::collections::HashSet<&str> =
            ALL_BODY_STATE_ACTIONS.iter().copied().collect();
        assert_eq!(seen, all_set, "4 domain tools must exactly partition ALL_BODY_STATE_ACTIONS");
    }

    #[test]
    fn profile_allowlist_matches_schema_exposure() {
        for profile in [
            McpToolProfile::Core,
            McpToolProfile::Dev,
            McpToolProfile::Ops,
            McpToolProfile::Full,
        ] {
            for schema in tool_schemas_for_profile(profile) {
                let name = schema["name"].as_str().expect("tool name");
                assert!(tool_allowed_in_profile(profile, name), "{profile:?} missing {name}");
            }
        }
        assert!(!tool_allowed_in_profile(McpToolProfile::Core, "body_links_audit"));
        assert!(tool_allowed_in_profile(McpToolProfile::Dev, "body_links_audit"));
        assert!(tool_allowed_in_profile(McpToolProfile::Ops, "body_lock_acquire"));
        assert!(tool_allowed_in_profile(McpToolProfile::Full, "body_memory_audit"));
    }

    #[test]
    fn core_profile_slims_body_state_and_compacts_payload() {
        let core = tool_schemas_for_profile(McpToolProfile::Core);
        assert_eq!(core.len(), 10);
        let serialized = serde_json::to_string(&core).expect("serialize core schemas");
        assert!(
            serialized.len() < 4_096,
            "Core schemas should stay < 4096 B, got {} B",
            serialized.len()
        );

        let core_brief = core
            .iter()
            .find(|s| s["name"] == "body_brief")
            .expect("core body_brief");
        let brief_props = core_brief["inputSchema"]["properties"]
            .as_object()
            .expect("brief props");
        assert_eq!(brief_props.len(), 4);
        assert!(brief_props.contains_key("include_receipt"));

        let core_asset = core
            .iter()
            .find(|s| s["name"] == "body_asset_search")
            .expect("core body_asset_search");
        assert_eq!(
            core_asset["inputSchema"]["properties"].as_object().expect("props").len(),
            6
        );
        let core_mem_search = core
            .iter()
            .find(|s| s["name"] == "body_memory_search")
            .expect("core body_memory_search");
        let mem_search_props = core_mem_search["inputSchema"]["properties"]
            .as_object()
            .expect("mem search props");
        assert_eq!(mem_search_props.len(), 6);
        assert!(mem_search_props.contains_key("include_receipt"));
        let core_mem_add = core
            .iter()
            .find(|s| s["name"] == "body_memory_add")
            .expect("core body_memory_add");
        let mem_add_props = core_mem_add["inputSchema"]["properties"]
            .as_object()
            .expect("mem add props");
        assert_eq!(mem_add_props.len(), 6);
        assert!(mem_add_props.contains_key("supersedes_id"));
        assert!(mem_add_props.contains_key("expected_version"));

        let core_body_state = core
            .iter()
            .find(|s| s["name"] == "body_state")
            .expect("core body_state");
        let core_actions = core_body_state["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .expect("core action enum");
        assert_eq!(core_actions.len(), CORE_BODY_STATE_ACTIONS.len());
        assert_eq!(core_actions.len(), 7);
        let core_props = core_body_state["inputSchema"]["properties"]
            .as_object()
            .expect("core body_state props");
        assert_eq!(core_props.len(), 23);
        assert!(core_props.contains_key("scope"));
        assert!(core_props.contains_key("holder_agent"));
        assert!(core_props.contains_key("workspace_root"));
        assert!(core_props.contains_key("fencing_token"));
        assert!(core_props.contains_key("approval_token"));

        let full = tool_schemas_for_profile(McpToolProfile::Full);
        assert_eq!(full.len(), 47);
        let full_body_state = full
            .iter()
            .find(|s| s["name"] == "body_state")
            .expect("full body_state");
        let full_actions = full_body_state["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .expect("full action enum");
        assert_eq!(full_actions.len(), 105);
        assert_eq!(full_actions.len(), ALL_BODY_STATE_ACTIONS.len());
        let full_set: std::collections::HashSet<&str> = full_actions
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let all_set: std::collections::HashSet<&str> =
            ALL_BODY_STATE_ACTIONS.iter().copied().collect();
        assert_eq!(full_set, all_set, "full body_state enum must equal ALL_BODY_STATE_ACTIONS");
        assert!(full_body_state["inputSchema"]["properties"].is_object());
        let full_asset = full.iter().find(|s| s["name"] == "body_asset_search").expect("full asset");
        assert!(full_asset["inputSchema"]["properties"]["kv_filter"].is_object());
        let full_mem_search = full.iter().find(|s| s["name"] == "body_memory_search").expect("full mem_search");
        assert!(full_mem_search["inputSchema"]["properties"]["as_of_epoch"].is_object());
        let full_mem_add = full.iter().find(|s| s["name"] == "body_memory_add").expect("full mem_add");
        assert!(full_mem_add["inputSchema"]["properties"]["fact_key"].is_object());
        let full_fact = full.iter().find(|s| s["name"] == "body_fact_query").expect("full fact_query");
        assert!(full_fact["inputSchema"]["properties"]["cypher"].is_object());

        for a in CORE_BODY_STATE_ACTIONS {
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Core, a));
        }
        for disallowed in ["runtime_mode", "audit_pending_intents", "perf_snapshot", "evolution_obs", "evolution_snapshot"] {
            assert!(!body_state_action_allowed_in_profile(
                McpToolProfile::Core,
                disallowed
            ));
            assert!(body_state_action_allowed_in_profile(
                McpToolProfile::Ops,
                disallowed
            ));
            assert!(body_state_action_allowed_in_profile(
                McpToolProfile::Full,
                disallowed
            ));
        }
        for evo in ["evolution_obs", "evolution_snapshot"] {
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Dev, evo));
        }

        for a in DEV_BODY_STATE_ACTIONS {
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Dev, a));
        }
        for dev_blocked in [
            "runtime_mode",
            "memory_trust_update",
            "peers",
            "audit_pending_intents",
            "perf_delete",
            "perf_tune",
        ] {
            assert!(
                !body_state_action_allowed_in_profile(McpToolProfile::Dev, dev_blocked),
                "Dev profile must block body_state action {}",
                dev_blocked
            );
        }
        let dev = tool_schemas_for_profile(McpToolProfile::Dev);
        assert_eq!(dev.len(), 21);
        assert!(dev.iter().all(|s| s["name"] != "body_state"));
        assert!(tool_allowed_in_profile(McpToolProfile::Dev, "body_state"));
        for domain_tool in DOMAIN_BODY_STATE_TOOL_NAMES {
            assert!(
                dev.iter().any(|s| s["name"] == *domain_tool),
                "Dev profile tools/list must include {domain_tool}"
            );
        }
        let dev_actions_count: usize = DOMAIN_BODY_STATE_TOOL_NAMES
            .iter()
            .map(|dt| {
                dev.iter()
                    .find(|s| s["name"] == *dt)
                    .expect("domain tool schema")["inputSchema"]["properties"]["action"]["enum"]
                    .as_array()
                    .expect("domain action enum")
                    .len()
            })
            .sum();
        assert_eq!(dev_actions_count, DEV_BODY_STATE_ACTIONS.len());
        assert_eq!(dev_actions_count, 78);

        let ops = tool_schemas_for_profile(McpToolProfile::Ops);
        assert_eq!(ops.len(), 23);
        assert!(ops.iter().all(|s| s["name"] != "body_state"));
        assert!(tool_allowed_in_profile(McpToolProfile::Ops, "body_state"));
        for domain_tool in DOMAIN_BODY_STATE_TOOL_NAMES {
            assert!(
                ops.iter().any(|s| s["name"] == *domain_tool),
                "Ops profile tools/list must include {domain_tool}"
            );
        }
        for w2 in [
            "undo_list",
            "undo_rollback",
            "preflight_edit",
            "taint_status",
            "taint_clear",
            "task_claim",
            "task_release",
            "task_list",
            "feature_scorecard",
        ] {
            assert!(!body_state_action_allowed_in_profile(McpToolProfile::Core, w2));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Dev, w2));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Ops, w2));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Full, w2));
        }
        for w4 in [
            "work_receipt_generate",
            "work_receipt_verify",
            "work_receipt_list",
            "idempotency_list",
        ] {
            assert!(!body_state_action_allowed_in_profile(McpToolProfile::Core, w4));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Dev, w4));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Ops, w4));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Full, w4));
        }
        for w5 in [
            "task_renew",
            "task_delegate",
            "approval_request",
            "approval_pending",
            "approval_decide",
            "saga_list",
            "saga_compensate",
            "change_window_status",
        ] {
            assert!(!body_state_action_allowed_in_profile(McpToolProfile::Core, w5));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Dev, w5));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Ops, w5));
            assert!(body_state_action_allowed_in_profile(McpToolProfile::Full, w5));
        }

        let full = tool_schemas_for_profile(McpToolProfile::Full);
        let full_body_state = full
            .iter()
            .find(|s| s["name"] == "body_state")
            .expect("full body_state");
        assert!(full_body_state["inputSchema"]["properties"]
            .get("direction_kind")
            .is_some());
        for param in [
            "outcome",
            "evidence_weight",
            "pre_state",
            "intervention",
            "post_state",
            "note",
        ] {
            assert!(
                full_body_state["inputSchema"]["properties"]
                    .get(param)
                    .is_some(),
                "full body_state missing param {}",
                param
            );
        }

        let core = tool_schemas_for_profile(McpToolProfile::Core);
        assert_eq!(core.len(), 10);
        let core_body_state = core
            .iter()
            .find(|s| s["name"] == "body_state")
            .expect("core body_state");
        assert_eq!(
            core_body_state["inputSchema"]["properties"]["action"]["enum"]
                .as_array()
                .expect("core action enum")
                .len(),
            7
        );
        assert_eq!(
            core_body_state["inputSchema"]["properties"]
                .as_object()
                .expect("core properties")
                .len(),
            23
        );
    }

    #[test]
    fn core_profile_saves_over_90_percent_vs_full() {
        let core_bytes = serde_json::to_string(&tool_schemas_for_profile(McpToolProfile::Core))
            .expect("serialize core")
            .len();
        let dev_bytes = serde_json::to_string(&tool_schemas_for_profile(McpToolProfile::Dev))
            .expect("serialize dev")
            .len();
        let ops_bytes = serde_json::to_string(&tool_schemas_for_profile(McpToolProfile::Ops))
            .expect("serialize ops")
            .len();
        let full_bytes = serde_json::to_string(&tool_schemas_for_profile(McpToolProfile::Full))
            .expect("serialize full")
            .len();

        let core_saving = 1.0 - (core_bytes as f64 / full_bytes as f64);
        let dev_saving = 1.0 - (dev_bytes as f64 / full_bytes as f64);
        let ops_saving = 1.0 - (ops_bytes as f64 / full_bytes as f64);
        eprintln!(
            "SCHEMA_BYTES core={core_bytes} dev={dev_bytes} ops={ops_bytes} full={full_bytes} core_saving={:.2}% dev_saving={:.2}% ops_saving={:.2}%",
            core_saving * 100.0,
            dev_saving * 100.0,
            ops_saving * 100.0
        );
        assert!(
            core_bytes < 4_096,
            "core tools array must stay < 4096 B, got {core_bytes} B"
        );
        assert!(
            core_saving >= 0.90,
            "core profile should save >= 90% vs full, got {:.2}% (core={core_bytes}, full={full_bytes})",
            core_saving * 100.0
        );
    }

    #[test]
    fn defer_loading_marks_only_non_core_tools_and_keeps_core_unchanged() {
        let core_plain = tool_schemas_for_profile(McpToolProfile::Core);
        let core_defer = tool_schemas_with_defer_loading(McpToolProfile::Core, true);
        assert_eq!(core_plain, core_defer);
        assert!(core_defer.iter().all(|s| s.get("defer_loading").is_none()));
        assert!(
            serde_json::to_string(&core_defer).expect("serialize core").len() < 12_000,
            "core10 schema must stay < 12KB"
        );

        let full = tool_schemas_with_defer_loading(McpToolProfile::Full, true);
        assert_eq!(full.len(), 47);
        let core_count = full
            .iter()
            .filter(|s| s.get("defer_loading").is_none())
            .count();
        let deferred_count = full
            .iter()
            .filter(|s| s.get("defer_loading") == Some(&Value::Bool(true)))
            .count();
        assert_eq!(core_count, CORE_TOOL_NAMES.len() - 1);
        assert_eq!(deferred_count, 47 - (CORE_TOOL_NAMES.len() - 1));
        let body_state = full
            .iter()
            .find(|s| s.get("name").and_then(|n| n.as_str()) == Some("body_state"))
            .expect("body_state in full");
        assert_eq!(body_state.get("defer_loading"), Some(&Value::Bool(true)));

        let dev = tool_schemas_with_defer_loading(McpToolProfile::Dev, true);
        assert_eq!(
            dev.len(),
            CORE_TOOL_NAMES.len() - 1 + DEV_EXTRA_TOOL_NAMES.len() + DOMAIN_BODY_STATE_TOOL_NAMES.len()
        );
        assert_eq!(
            dev.iter()
                .filter(|s| s.get("defer_loading") == Some(&Value::Bool(true)))
                .count(),
            DEV_EXTRA_TOOL_NAMES.len() + DOMAIN_BODY_STATE_TOOL_NAMES.len()
        );
    }

    #[test]
    fn dev_body_state_strips_ops_only_properties_and_syncs_include_revisions_default() {
        let dev = tool_schemas_for_profile(McpToolProfile::Dev);
        let ops = tool_schemas_for_profile(McpToolProfile::Ops);
        let full = tool_schemas_for_profile(McpToolProfile::Full);

        let dev_ops = dev
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some("body_ops_state"))
            .expect("dev body_ops_state");
        let ops_ops = ops
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some("body_ops_state"))
            .expect("ops body_ops_state");
        let dev_gov = dev
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some("body_governance"))
            .expect("dev body_governance");
        let full_bs = full
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some("body_state"))
            .expect("full body_state");

        let dev_props: std::collections::HashSet<&str> = DOMAIN_BODY_STATE_TOOL_NAMES
            .iter()
            .flat_map(|dt| {
                dev.iter()
                    .find(|s| s.get("name").and_then(Value::as_str) == Some(*dt))
                    .expect("dev domain tool")["inputSchema"]["properties"]
                    .as_object()
                    .expect("dev props")
                    .keys()
                    .map(String::as_str)
            })
            .collect();
        let ops_props: std::collections::HashSet<&str> = DOMAIN_BODY_STATE_TOOL_NAMES
            .iter()
            .flat_map(|dt| {
                ops.iter()
                    .find(|s| s.get("name").and_then(Value::as_str) == Some(*dt))
                    .expect("ops domain tool")["inputSchema"]["properties"]
                    .as_object()
                    .expect("ops props")
                    .keys()
                    .map(String::as_str)
            })
            .collect();
        let full_props = full_bs["inputSchema"]["properties"].as_object().expect("full props");

        for key in DEV_EXCLUDED_BODY_STATE_PROPERTIES {
            assert!(!dev_props.contains(*key), "dev domain tools should omit {key}");
            assert!(ops_props.contains(*key), "ops domain tools must keep {key}");
            assert!(full_props.contains_key(*key), "full body_state must keep {key}");
        }
        for keep in ["window", "snapshot_id", "receipt_id", "wake_mode", "include_revisions"] {
            assert!(dev_props.contains(keep), "dev domain tools must keep {keep}");
        }
        assert_eq!(
            dev_gov["inputSchema"]["properties"]["include_revisions"].get("default"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            full_props["include_revisions"].get("default"),
            Some(&Value::Bool(true))
        );

        let dev_bytes = serde_json::to_string(dev_ops).expect("ser dev").len();
        let ops_bytes = serde_json::to_string(ops_ops).expect("ser ops").len();
        assert!(
            dev_bytes < ops_bytes,
            "dev body_ops_state ({dev_bytes}B) must be smaller than ops ({ops_bytes}B)"
        );
    }
}
