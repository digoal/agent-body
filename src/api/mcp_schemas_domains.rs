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

/// Domain 1 (16 actions): continuity handoff, locks, task claims/delegation, ephemeral session resources, digital employee card/shifts & self-retrospective.
pub const BODY_HANDOFF_ACTIONS: &[&str] = &[
    "handoff_save",
    "handoff_resume",
    "locks",
    "task_claim",
    "task_release",
    "task_renew",
    "task_delegate",
    "task_list",
    "session_resources",
    "session_register_resource",
    "session_reclaim",
    "emp_card",
    "shift_dispatch",
    "shift_complete",
    "emp_self_retro",
    "emp_retro_commit",
];

/// Domain 2 (35 actions): memory governance, undo/preflight, taint guard, HITL approvals, sagas, change window, receipts, idempotency, roles, evolution candidates & CEO/HR summaries.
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
    "approval_request",
    "approval_pending",
    "approval_decide",
    "saga_list",
    "saga_compensate",
    "change_window_status",
    "work_receipt_generate",
    "work_receipt_verify",
    "work_receipt_list",
    "idempotency_list",
    "role_list",
    "role_recall",
    "issue_candidates",
    "issue_draft",
    "issue_mark",
    "emp_exec_summary",
    "emp_hr_funnel",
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

/// Domain 4 (43 actions): body vitals/manifest, runtime/perf/AB, skills vault, artifacts, evolution, DMN consciousness.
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
    "awaken_status",
    "awaken_pulse",
    "awaken_run",
    "awaken_settle",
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
    "parent_contract_id",
    "child_agent",
    "allowed_tools",
    "allowed_paths",
    "acceptance_criteria",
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
    "employee_id",
    "shift_id",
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
    "check_action",
    "target",
    "session_id",
    "window",
    "limit",
    "receipt_id",
    "ticket_ref",
    "modified_files",
    "request_id",
    "decision",
    "decided_by",
    "requested_by",
    "saga_id",
    "freeze_windows",
    "payload_sha256",
    "ttl_secs",
    "note",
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
    "driver_id",
    "impulse_id",
    "tokens_spent",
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
        "request_id" => Some("审批ID"),
        "decision" => Some("裁决"),
        "decided_by" => Some("裁决人"),
        "requested_by" => Some("申请人"),
        "saga_id" => Some("Saga ID"),
        "freeze_windows" => Some("冻结窗"),
        "payload_sha256" => Some("摘要"),
        "ttl_secs" => Some("TTL秒"),
        "parent_contract_id" => Some("父契约ID"),
        "child_agent" => Some("子Agent"),
        "allowed_tools" => Some("允许工具"),
        "allowed_paths" => Some("允许路径"),
        "acceptance_criteria" => Some("验收标准"),
        "memory_id" => Some("记忆ID"),
        "contradiction_refs" => Some("冲突引用"),
        "approval_token" => Some("审批令牌"),
        "override_mode" => Some("覆盖模式"),
        "supersedes_ids" => Some("替代ID"),
        "expected_version" => Some("期望版本"),
        "evict_threshold" => Some("淘汰阈值"),
        "decay_days" => Some("衰减天数"),
        "max_evict" => Some("最大淘汰"),
        "trust_level" => Some("可信等级"),
        "include_revisions" => Some("含历史"),
        // BODY_FACT_WRITE_PROPS 精简描述（释放 RFC 28 域工具 4KiB 预算余量）
        "query" => Some("查询词"),
        "properties" => Some("扩展属性"),
        "path" => Some("目标路径"),
        "asset_path" => Some("资产路径"),
        "asset_type" => Some("资产类型"),
        "owner" => Some("负责人"),
        "security_level" => Some("安全级"),
        "status" => Some("状态"),
        "usage" => Some("用途"),
        "tags" => Some("标签"),
        "merge" => Some("合并"),
        "segment_id" => Some("切片ID"),
        "segment_index" => Some("序号"),
        "modality" => Some("模态"),
        "title" => Some("标题"),
        "summary" => Some("摘要"),
        "content_text" => Some("正文"),
        "node_id" => Some("节点ID"),
        "node_type" => Some("节点类"),
        "source_id" => Some("起点ID"),
        "target_id" => Some("终点ID"),
        "relation" => Some("关系"),
        "weight" => Some("权重"),
        "confidence" => Some("置信度"),
        "outcome" => Some("结果"),
        // BODY_GOVERNANCE_PROPS 精简描述
        "reason" => Some("原因"),
        "hard" => Some("硬删"),
        "dry_run" => Some("演练"),
        "group_id" => Some("分组ID"),
        "session_id" => Some("会话ID"),
        "check_action" => Some("审批动作名"),
        "target" => Some("目标/资源"),
        "window" => Some("窗口"),
        "receipt_id" => Some("回执ID"),
        "ticket_ref" => Some("工单号"),
        "winner_id" => Some("胜出ID"),
        "retire_ids" => Some("退役ID"),
        "content" => Some("内容"),
        "memory_type" => Some("记忆类"),
        "evidence_refs" => Some("证据"),
        "expires_at" => Some("过期"),
        "pin" => Some("置顶"),
        "tier" => Some("层级"),
        "employee_id" => Some("员工ID"),
        "shift_id" => Some("班次ID"),
        // BODY_OPS_STATE_PROPS 精简描述（释放 RFC 28 域工具 4KiB 预算余量）
        "format" => Some("输出格式"),
        "mode" => Some("模式"),
        "shadow_primary" => Some("影子主库"),
        "mcp_profile" => Some("MCP档位"),
        "scope_path" => Some("范围路径"),
        "hybrid" => Some("混合检索"),
        "use_fuzzy_index" => Some("模糊索引"),
        "fuzzy" => Some("模糊匹配"),
        "auto_heal" => Some("自动自愈"),
        "set_baseline" => Some("设为基线"),
        "snap_a" => Some("快照A"),
        "snap_b" => Some("快照B"),
        "report_id" => Some("报告ID"),
        "vs_baseline" => Some("对比基线"),
        "target_kind" => Some("目标类型"),
        "window_secs" => Some("窗口秒"),
        "top_n" => Some("TopN"),
        "buckets" => Some("分桶数"),
        "sort_by" => Some("排序键"),
        "skill_name" => Some("技能名"),
        "wake_mode" => Some("唤醒模式"),
        "vault_root" => Some("冷库路径"),
        "artifact_kind" => Some("产物类型"),
        "artifact_id" => Some("产物ID"),
        "content_sha256" => Some("内容SHA256"),
        "listen_port" => Some("监听端口"),
        "location" => Some("位置"),
        "include_superseded" => Some("含已替代"),
        "latest" => Some("仅最新"),
        "history" => Some("历史条数"),
        "base_model_id" => Some("基座模型"),
        "fast_weight_snapshot_id" => Some("快权重ID"),
        "driver_id" => Some("驱动ID"),
        "impulse_id" => Some("冲动ID"),
        "tokens_spent" => Some("消耗Tok"),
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
    omit_prop_desc: bool,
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
            let mut prop = if omit_prop_desc {
                val.clone()
            } else {
                compact_domain_prop_schema(key, val)
            };
            if omit_prop_desc {
                if let Some(obj) = prop.as_object_mut() {
                    obj.remove("description");
                }
            }
            props.insert((*key).to_string(), prop);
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
                    false,
                )
            }
        }),
        json!({
            "name": "body_governance",
            "description": "记忆治理、撤销预检、污点护栏、HITL审批、Saga、冻结窗、回执与幂等账本。",
            "inputSchema": {
                "type": "object",
                "properties": project_props(
                    base_body_state_props,
                    BODY_GOVERNANCE_ACTIONS,
                    "memory_quality",
                    BODY_GOVERNANCE_PROPS,
                    false,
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
                    false,
                )
            }
        }),
        json!({
            "name": "body_ops_state",
            "description": "本体状态、运维、A-B、性能、技能冷库与DMN意识中枢。",
            "inputSchema": {
                "type": "object",
                "properties": project_props(
                    base_body_state_props,
                    BODY_OPS_STATE_ACTIONS,
                    "manifest",
                    BODY_OPS_STATE_PROPS,
                    true,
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
