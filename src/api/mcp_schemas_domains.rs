//! RFC 28 Phase 2: `body_state` 4-domain cohesive MCP tool split schemas.
//!
//! Property definitions are projected directly from `body_state`'s canonical
//! `inputSchema.properties` map in `mcp_schemas_ops.rs` so there is a single
//! source of truth and zero schema drift.

use serde_json::{json, Map, Value};

pub const DOMAIN_BODY_STATE_TOOL_NAMES: &[&str] = &[
    "body_handoff",
    "body_governance",
    "body_fact_write",
    "body_ops_state",
];

/// Domain 1 (9 actions): continuity handoff, locks, task claims, ephemeral session resources.
pub const BODY_HANDOFF_ACTIONS: &[&str] = &[
    "handoff_save",
    "handoff_resume",
    "locks",
    "task_claim",
    "task_release",
    "task_list",
    "session_resources",
    "session_register_resource",
    "session_reclaim",
];

/// Domain 2 (22 actions): memory governance, undo/preflight, taint guard, receipts, idempotency.
pub const BODY_GOVERNANCE_ACTIONS: &[&str] = &[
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
    "undo_list",
    "undo_rollback",
    "preflight_edit",
    "taint_status",
    "taint_clear",
    "work_receipt_generate",
    "work_receipt_verify",
    "work_receipt_list",
    "idempotency_list",
];

/// Domain 3 (11 actions): manual fact graph nodes/edges, assets, and semantic segments.
pub const BODY_FACT_WRITE_ACTIONS: &[&str] = &[
    "asset_segments",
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
];

/// Domain 4 (39 actions): body vitals/manifest, runtime/perf/AB, skills vault, artifacts, evolution.
pub const BODY_OPS_STATE_ACTIONS: &[&str] = &[
    "manifest",
    "vitals",
    "envelope",
    "heal",
    "peers",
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
    "skill_audit",
    "skill_vault_park",
    "skill_vault_restore",
    "skill_wake",
    "skill_unstage",
    "artifacts_sync",
    "artifacts_collisions",
    "artifact_check_create",
    "artifact_promote_canonical",
    "anti_entropy_report",
    "anti_entropy_repair",
    "evolution_obs",
    "evolution_snapshot",
    "sovereign_ledger",
    "feature_scorecard",
];

const BODY_HANDOFF_PROPS: &[&str] = &[
    "from_brain",
    "session_id",
    "goal_summary",
    "active_files",
    "verified_facts",
    "open_blockers",
    "next_step_hint",
    "checkpoint_id",
    "workspace_root",
    "lock_action",
    "resource_type",
    "resource_id",
    "holder_agent",
    "scope",
    "holder_pid",
    "ttl_seconds",
    "lock_id",
    "metadata",
    "fencing_token",
    "force",
    "approval_token",
    "task_id",
    "agent_id",
    "resource_kind",
    "disposition",
    "pid",
    "port",
    "command",
    "container_id",
    "purpose",
    "apply",
    "note_dir",
    "limit",
];

const BODY_GOVERNANCE_PROPS: &[&str] = &[
    "memory_id",
    "reason",
    "hard",
    "trust_level",
    "contradiction_refs",
    "approval_token",
    "dry_run",
    "snapshot_id",
    "group_id",
    "target",
    "session_id",
    "window",
    "limit",
    "receipt_id",
    "ticket_ref",
    "modified_files",
    "override_mode",
    "winner_id",
    "retire_ids",
    "supersedes_ids",
    "content",
    "memory_type",
    "evidence_refs",
    "expected_version",
    "expires_at",
    "delta",
    "factor",
    "pin",
    "tier",
    "include_revisions",
    "evict_threshold",
    "decay_days",
    "max_evict",
];

const BODY_FACT_WRITE_PROPS: &[&str] = &[
    "path",
    "query",
    "asset_path",
    "asset_type",
    "owner",
    "security_level",
    "scan_tier",
    "status",
    "usage",
    "tags",
    "desc_kv",
    "merge",
    "segment_id",
    "segment_index",
    "segment_kind",
    "modality",
    "title",
    "locator",
    "summary",
    "content_text",
    "ensure_asset",
    "delete_all",
    "manual_only",
    "node_id",
    "node_type",
    "label",
    "name",
    "description",
    "fencing_token",
    "properties",
    "source_id",
    "target_id",
    "relation",
    "weight",
    "confidence",
    "evidence_tier",
    "direction_kind",
    "outcome",
    "evidence_weight",
    "pre_state",
    "intervention",
    "post_state",
    "note",
    "limit",
];

const BODY_OPS_STATE_PROPS: &[&str] = &[
    "format",
    "mode",
    "shadow_primary",
    "mcp_profile",
    "query",
    "scope_path",
    "hybrid",
    "use_fuzzy_index",
    "fuzzy",
    "auto_heal",
    "window",
    "limit",
    "label",
    "set_baseline",
    "snap_a",
    "snap_b",
    "report_id",
    "vs_baseline",
    "target_kind",
    "target_id",
    "snapshot_id",
    "ttl_secs",
    "window_secs",
    "top_n",
    "buckets",
    "sort_by",
    "skill_name",
    "wake_mode",
    "conv_id",
    "target_dir",
    "vault_root",
    "artifact_kind",
    "artifact_id",
    "name",
    "description",
    "content_sha256",
    "listen_port",
    "location",
    "include_superseded",
    "client",
    "latest",
    "history",
    "dry_run",
    "approval_token",
    "target",
    "base_model_id",
    "fast_weight_snapshot_id",
];

pub fn is_body_state_domain_tool(name: &str) -> bool {
    DOMAIN_BODY_STATE_TOOL_NAMES.contains(&name)
}

pub fn domain_tool_actions(tool_name: &str) -> Option<&'static [&'static str]> {
    match tool_name {
        "body_handoff" => Some(BODY_HANDOFF_ACTIONS),
        "body_governance" => Some(BODY_GOVERNANCE_ACTIONS),
        "body_fact_write" => Some(BODY_FACT_WRITE_ACTIONS),
        "body_ops_state" => Some(BODY_OPS_STATE_ACTIONS),
        _ => None,
    }
}

pub fn domain_tool_for_body_state_action(action: &str) -> &'static str {
    if BODY_HANDOFF_ACTIONS.contains(&action) {
        "body_handoff"
    } else if BODY_GOVERNANCE_ACTIONS.contains(&action) {
        "body_governance"
    } else if BODY_FACT_WRITE_ACTIONS.contains(&action) {
        "body_fact_write"
    } else {
        "body_ops_state"
    }
}

fn domain_prop_short_desc(key: &str) -> Option<&'static str> {
    match key {
        "agent_id" => Some("执行主体 ID"),
        "task_id" => Some("任务 ID"),
        "snapshot_id" => Some("快照 ID"),
        "modified_files" => Some("修改文件列表"),
        "direction_kind" => Some("反馈方向"),
        "delta" => Some("权重步长"),
        "factor" => Some("降权因子"),
        "limit" => Some("条数上限"),
        "segment_kind" => Some("切片类型"),
        "locator" => Some("定位符"),
        "scope" => Some("锁作用域"),
        "client" => Some("大脑客户端"),
        "evidence_weight" => Some("证据权重"),
        "label" => Some("节点标签"),
        "description" => Some("说明文本"),
        "name" => Some("名称"),
        "fencing_token" => Some("围栏令牌"),
        "conv_id" => Some("会话 ID"),
        "target_dir" => Some("目标目录"),
        "pre_state" => Some("干预前状态"),
        "intervention" => Some("干预动作"),
        "post_state" => Some("干预后状态"),
        "note" => Some("备注"),
        "ensure_asset" => Some("自动注册资产"),
        "delete_all" => Some("清空切片"),
        "manual_only" => Some("仅删手工记录"),
        "evidence_tier" => Some("证据等级"),
        "desc_kv" => Some("描述键值"),
        "scan_tier" => Some("扫描层级"),
        _ => None,
    }
}

fn truncate_without_mid_ascii_word(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_string();
    }
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut end = max_chars;
    if end < chars.len() && is_word(chars[end - 1]) && is_word(chars[end]) {
        if let Some(pos) = chars[..end].iter().rposition(|c| !is_word(*c)) {
            if pos > 0 {
                end = pos;
            }
        }
    }
    chars[..end].iter().collect::<String>().trim_end().to_string()
}

fn compact_domain_description(desc: &str) -> String {
    if desc.chars().count() <= 24 {
        return desc.to_string();
    }
    let prefix = desc
        .split(['（', '(', '；', ';', '：', '，', ','])
        .next()
        .unwrap_or(desc)
        .trim();
    if prefix.is_empty() {
        truncate_without_mid_ascii_word(desc, 32)
    } else if prefix.chars().count() > 32 {
        truncate_without_mid_ascii_word(prefix, 32)
    } else {
        prefix.to_string()
    }
}

fn compact_domain_prop_schema(key: &str, val: &Value) -> Value {
    let mut out = val.clone();
    if let Some(obj) = out.as_object_mut() {
        if let Some(short) = domain_prop_short_desc(key) {
            obj.insert("description".to_string(), Value::String(short.to_string()));
        } else if let Some(desc) = obj.get("description").and_then(|v| v.as_str()) {
            let compacted = compact_domain_description(desc);
            if compacted != desc {
                obj.insert("description".to_string(), Value::String(compacted));
            }
        }
    }
    out
}

fn project_props(
    base_props: &Map<String, Value>,
    actions: &[&str],
    default_action: &str,
    keys: &[&str],
) -> Value {
    let mut props = Map::new();
    props.insert(
        "action".to_string(),
        json!({
            "type": "string",
            "enum": actions,
            "default": default_action,
            "description": "操作类型"
        }),
    );
    for key in keys {
        if let Some(val) = base_props.get(*key) {
            props.insert((*key).to_string(), compact_domain_prop_schema(key, val));
        }
    }
    Value::Object(props)
}

/// Build the 4 cohesive domain tool schemas from `body_state`'s canonical properties map.
pub fn domain_tool_schemas(base_body_state_props: &Map<String, Value>) -> Vec<Value> {
    vec![
        json!({
            "name": "body_handoff",
            "description": "跨脑连续性交接、协作锁、任务认领与会话临时资源治理。",
            "inputSchema": {
                "type": "object",
                "properties": project_props(
                    base_body_state_props,
                    BODY_HANDOFF_ACTIONS,
                    "handoff_resume",
                    BODY_HANDOFF_PROPS,
                )
            }
        }),
        json!({
            "name": "body_governance",
            "description": "记忆品质与冲突治理、撤销回滚、编辑预检、污点护栏、防篡改回执与幂等账本。",
            "inputSchema": {
                "type": "object",
                "properties": project_props(
                    base_body_state_props,
                    BODY_GOVERNANCE_ACTIONS,
                    "memory_quality",
                    BODY_GOVERNANCE_PROPS,
                )
            }
        }),
        json!({
            "name": "body_fact_write",
            "description": "宿主机事实图谱手工录入与维护（资产、语义切片、节点、边与干预反馈）。",
            "inputSchema": {
                "type": "object",
                "properties": project_props(
                    base_body_state_props,
                    BODY_FACT_WRITE_ACTIONS,
                    "fact_nodes_list",
                    BODY_FACT_WRITE_PROPS,
                )
            }
        }),
        json!({
            "name": "body_ops_state",
            "description": "本体状态与运维中枢：manifest/vitals/envelope/heal/运行模式/A-B/性能体检/技能冷库/资产治理/进化观测。",
            "inputSchema": {
                "type": "object",
                "properties": project_props(
                    base_body_state_props,
                    BODY_OPS_STATE_ACTIONS,
                    "manifest",
                    BODY_OPS_STATE_PROPS,
                )
            }
        }),
    ]
}

/// Narrow a domain tool schema for the `dev` profile by intersecting `action.enum`
/// with `DEV_BODY_STATE_ACTIONS` and stripping `DEV_EXCLUDED_BODY_STATE_PROPERTIES`.
pub fn narrow_dev_domain_tool_schema(
    mut schema: Value,
    dev_actions: &[&str],
    excluded_props: &[&str],
) -> Value {
    let tool_name = schema
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !is_body_state_domain_tool(&tool_name) {
        return schema;
    }
    if let Some(props) = schema
        .get_mut("inputSchema")
        .and_then(|s| s.get_mut("properties"))
        .and_then(|p| p.as_object_mut())
    {
        if let Some(actions) = domain_tool_actions(&tool_name) {
            let narrowed: Vec<&str> = actions
                .iter()
                .copied()
                .filter(|a| dev_actions.contains(a))
                .collect();
            if let Some(action_obj) = props.get_mut("action").and_then(|a| a.as_object_mut()) {
                action_obj.insert("enum".to_string(), json!(narrowed));
                if let Some(first) = narrowed.first() {
                    let keep_default = action_obj
                        .get("default")
                        .and_then(|d| d.as_str())
                        .map(|d| narrowed.contains(&d))
                        .unwrap_or(false);
                    if !keep_default {
                        action_obj.insert("default".to_string(), json!(first));
                    }
                }
            }
        }
        for key in excluded_props {
            props.remove(*key);
        }
    }
    schema
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::mcp_schemas::tool_schemas_for_profile;
    use crate::config::McpToolProfile;

    #[test]
    fn domain_tools_stay_within_4kib_in_dev_and_ops() {
        for (label, profile) in [
            ("core", McpToolProfile::Core),
            ("dev", McpToolProfile::Dev),
            ("ops", McpToolProfile::Ops),
            ("full", McpToolProfile::Full),
        ] {
            let tools = tool_schemas_for_profile(profile);
            let total_bytes: usize = serde_json::to_string(&tools).unwrap().len();
            eprintln!("profile={label} tools={} total_bytes={total_bytes}", tools.len());
            if matches!(profile, McpToolProfile::Core) {
                assert!(
                    total_bytes < 4096,
                    "core tools/list must stay < 4096 B, got {total_bytes}"
                );
            }
            for tool in &tools {
                let name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if is_body_state_domain_tool(name) {
                    let bytes = serde_json::to_string(tool).unwrap().len();
                    let props = tool
                        .get("inputSchema")
                        .and_then(|s| s.get("properties"))
                        .and_then(|p| p.as_object())
                        .unwrap();
                    let actions = props
                        .get("action")
                        .and_then(|a| a.get("enum"))
                        .and_then(|e| e.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    eprintln!(
                        "  domain={name} bytes={bytes} actions={actions} props={}",
                        props.len()
                    );
                    if matches!(profile, McpToolProfile::Dev | McpToolProfile::Ops) {
                        assert!(
                            bytes <= 4075,
                            "domain tool {name} in {label} exceeded 4075 B (reserving 21 B for defer_loading): {bytes}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn body_fact_write_schema_covers_manual_entry_fields() {
        let tools = tool_schemas_for_profile(McpToolProfile::Ops);
        let fw = tools
            .iter()
            .find(|t| t.get("name").and_then(|v| v.as_str()) == Some("body_fact_write"))
            .expect("body_fact_write must exist in ops profile");
        let props = fw
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.as_object())
            .expect("properties");
        for required in ["label", "description", "name", "fencing_token"] {
            assert!(
                props.contains_key(required),
                "body_fact_write missing `{required}`"
            );
        }
        assert_eq!(
            truncate_without_mid_ascii_word("hello fact_edge_feedback_extra", 20),
            "hello"
        );
    }
}
