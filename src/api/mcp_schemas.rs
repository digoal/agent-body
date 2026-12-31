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
    match profile {
        McpToolProfile::Full => all,
        McpToolProfile::Core => all
            .into_iter()
            .filter(|v| {
                v.get("name")
                    .and_then(|n| n.as_str())
                    .map(|name| CORE_TOOL_NAMES.contains(&name))
                    .unwrap_or(false)
            })
            .map(compact_core_schema)
            .collect(),
        McpToolProfile::Dev => all
            .into_iter()
            .filter(|v| {
                v.get("name")
                    .and_then(|n| n.as_str())
                    .map(|name| {
                        (CORE_TOOL_NAMES.contains(&name) && name != "body_state")
                            || DEV_EXTRA_TOOL_NAMES.contains(&name)
                            || DOMAIN_BODY_STATE_TOOL_NAMES.contains(&name)
                    })
                    .unwrap_or(false)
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
                v.get("name")
                    .and_then(|n| n.as_str())
                    .map(|name| {
                        (CORE_TOOL_NAMES.contains(&name) && name != "body_state")
                            || OPS_EXTRA_TOOL_NAMES.contains(&name)
                            || DOMAIN_BODY_STATE_TOOL_NAMES.contains(&name)
                    })
                    .unwrap_or(false)
            })
            .collect(),
    }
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
    let mut schemas = vec![
        serde_json::json!({
                "name": "body_brief",
                "description": "一键获取 Agent 本体自适应开工简报（宿主机事实感官、规约脊柱、历史记忆海马体与跨大脑接力胶囊一体组装）。瞬态大脑（LLM）在新会话开始或切换任务时必调。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "本次任务意图或关键词（用于语义召回匹配的宿主机工具能力、相关仓库与历史决策经验，留空则返回全局概览）"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "当前 Agent 会话 ID（用于拉取该会话的关键决策与任务上下文）"
                        },
                        "budget_tokens": {
                            "type": "integer",
                            "description": "情境预算上限 tokens（默认 1500，严格防爆上下文）",
                            "default": 1500
                        },
                        "include_receipt": {
                            "type": "boolean",
                            "default": false,
                            "description": "是否附加脱敏召回因果收据 (RecallReceipt)"
                        }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_placement_suggest",
                "description": "新对象放置建议。在准备新建项目、脚本、笔记、临时文件前必须调用，获取规范存放路径、命名约定与安全脱敏指引，严禁随手乱放。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "object_type": {
                            "type": "string",
                            "enum": ["project", "script", "skill", "note", "tmp", "src", "other"],
                            "description": "准备生成的对象类别"
                        },
                        "name": {
                            "type": "string",
                            "description": "对象名称或建议文件名 (例如 'sec_scanner', 'pg_tuning_notes')"
                        },
                        "intent": {
                            "type": "string",
                            "description": "对象的用途与生命周期预期 (例如 '长期复用的美股数据抓取工具', '临时调试运行日志')"
                        },
                        "security_level": {
                            "type": "string",
                            "enum": ["public", "internal", "confidential", "secret"],
                            "default": "internal",
                            "description": "保密级别"
                        }
                    },
                    "required": ["object_type"]
                }
            }),
            serde_json::json!({
                "name": "body_placement_rules",
                "description": "查看当前生效的宿主机目录放置规范规则库（shared_proj, work, skills, src, note, tmp 等）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            serde_json::json!({
                "name": "body_asset_search",
                "description": "全文检索与语义搜索宿主机已纳管资产（支持 micro/standard/full 三级渐进披露）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "搜索关键词或自然语言"
                        },
                        "limit": {
                            "type": "integer",
                            "default": 10,
                            "description": "最多返回条数"
                        },
                        "detail_level": {
                            "type": "string",
                            "enum": ["micro", "standard", "full"],
                            "default": "standard",
                            "description": "披露粒度: micro(~25t)|standard(~85t)|full(~180t)"
                        },
                        "modality": {
                            "type": "string",
                            "enum": ["image", "audio", "video", "pdf", "office", "dataset", "code", "document", "config", "media", "other"],
                            "description": "多模态类别过滤"
                        },
                        "asset_type": {
                            "type": "string",
                            "description": "资产类型 (script/document/dataset/config/media/other)"
                        },
                        "domain": {
                            "type": "string",
                            "description": "业务领域过滤"
                        },
                        "kv_key": {
                            "type": "string",
                            "description": "要求 desc_kv 含指定键"
                        },
                        "kv_value": {
                            "type": "string",
                            "description": "要求 desc_kv 含指定子串"
                        },
                        "kv_filter": {
                            "type": "string",
                            "description": "多谓词过滤 (如 importance_score>=0.7,modality=document)"
                        },
                        "graph_hops": {
                            "type": "integer",
                            "default": 1,
                            "description": "知识网络扩散跳数 (0|1|2)"
                        },
                        "fuzzy": {
                            "type": "boolean",
                            "default": true,
                            "description": "DB 模糊容错匹配"
                        },
                        "use_fuzzy_index": {
                            "type": "boolean",
                            "default": true,
                            "description": "DB Trigram 索引加速 (false 退化 LIKE)"
                        },
                        "hybrid": {
                            "type": "boolean",
                            "default": true,
                            "description": "语义向量 RRF 融合"
                        },
                        "scope_path": {
                            "type": "string",
                            "description": "可选：限定检索路径前缀目录 (对标 rg <query> <dir>)"
                        },
                        "include_links": {
                            "type": "boolean",
                            "default": true,
                            "description": "是否包含 links 文档互链扩展通道"
                        },
                        "include_segments": {
                            "type": "boolean",
                            "default": true,
                            "description": "是否融合内容级语义切片 FTS 召回并透出 locator 定位"
                        },
                        "budget_tokens": {
                            "type": "integer",
                            "default": 1200,
                            "description": "返回文本 Token 预算上限，超出时自动渐进降档并截断"
                        }
                    },
                    "required": ["query"]
                }
            }),
            serde_json::json!({
                "name": "body_asset_register",
                "description": "手动向 Agent 本体登记一个文件或目录资产，附带结构化意图描述（desc_kv）、所有者与保密级别。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "文件或目录的绝对路径" },
                        "type": {
                            "type": "string",
                            "enum": ["directory", "project", "script", "document", "dataset", "config", "media", "other"],
                            "description": "资产类型"
                        },
                        "owner": { "type": "string", "description": "归属主体（默认使用 [placement].default_owner 配置）" },
                        "security_level": {
                            "type": "string",
                            "enum": ["public", "internal", "confidential", "secret"],
                            "default": "internal"
                        },
                        "description": { "type": "string", "description": "文字描述" },
                        "usage": { "type": "string", "description": "用途/使用方式说明" },
                        "tags": { "type": "array", "items": { "type": "string" }, "description": "标签列表（支持与既有标签合并去重）" },
                        "scan_tier": { "type": "string", "enum": ["deep", "shallow", "restricted"], "description": "扫描分层级别" },
                        "status": { "type": "string", "enum": ["active", "archived", "missing"], "description": "资产状态" },
                        "merge": { "type": "boolean", "default": true, "description": "若资产已存在，是否合并保留既有字段" },
                        "desc_kv": { "type": "object", "description": "结构化键值 (如 {'purpose': '抓取', 'status': 'ready'})" },
                        "fencing_token": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "可选协作锁 fencing_token；提供时强校验仍匹配活动锁，否则阻断过期/stale 写入"
                        },
                        "holder_agent": {
                            "type": "string",
                            "description": "可选操作主体 Agent ID，用于校验目标路径排他锁归属"
                        }
                    },
                    "required": ["path", "type"]
                }
            }),
            serde_json::json!({
                "name": "body_asset_scan",
                "description": "对指定目录触发分级颗粒度扫描（同步完成 L1 确定性元数据提取；可选开启本地 Ollama 小模型 L2 异步语义精炼）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "要扫描的目标目录绝对路径" },
                        "enrich_with_ollama": {
                            "type": "boolean",
                            "default": false,
                            "description": "是否顺便调用本地 Ollama 小模型对高价值资产做 L2 语义精炼"
                        },
                        "enrich_limit": {
                            "type": "integer",
                            "default": 10,
                            "description": "当 enrich_with_ollama=true 时本次最多精炼的资产数"
                        },
                        "mine_knowledge": {
                            "type": "boolean",
                            "default": false,
                            "description": "扫描后是否同步构建 L1 Know-How 章节/术语/PMI 知识网络"
                        },
                        "extract_knowhow": {
                            "type": "boolean",
                            "default": false,
                            "description": "扫描后是否调用本地小模型 (think=false + 原文锚定) 抽取章节级 L2 Know-How 因果与边界边"
                        },
                        "backfill_multimodal": {
                            "type": "boolean",
                            "default": false,
                            "description": "扫描后是否幂等回填升级存量 other 或旧版 schema 多模态资产"
                        }
                    },
                    "required": ["path"]
                }
            }),
            serde_json::json!({
                "name": "body_env_processes",
                "description": "查询宿主机上除系统守护服务外活跃的动态任务与进程（过滤底噪，识别 Python 脚本、构建 Worker、CPU/内存/GPU 占用与命令）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            serde_json::json!({
                "name": "body_env_show",
                "description": "查看宿主机硬件规格（OS 版本、CPU 核心数、内存总量/使用率、磁盘挂载）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            serde_json::json!({
                "name": "body_memory_add",
                "description": "向Agent 本体写入一条长期记忆（决策依据、排障经验、技术偏好或事实），跨会话持久化；启用 pg_tx 时支持双时态 fact_key 写穿与 expected_epoch 乐观并发校验。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "type": {
                            "type": "string",
                            "enum": ["decision", "task", "experience", "preference", "fact", "note"],
                            "default": "decision"
                        },
                        "content": { "type": "string", "description": "记忆正文" },
                        "summary": { "type": "string", "description": "一句话摘要" },
                        "expires_at": { "type": "string", "description": "可选 RFC3339 过期时间；到期后停止召回并由后台归档" },
                        "fact_key": { "type": "string", "description": "可选逻辑主键（用于双时态版本链与写穿更新，如 file:/path 或 rule:port_policy）" },
                        "evidence_tier": {
                            "type": "string",
                            "enum": ["L1_EXPLICIT", "L2_STRUCTURAL", "L3_SEMANTIC"],
                            "default": "L3_SEMANTIC",
                            "description": "证据分级"
                        },
                        "expected_epoch": { "type": "integer", "description": "可选 CAS 期望逻辑纪元 (tx_epoch)，不匹配时返回 MVCC 冲突" },
                        "tenant_scope": { "type": "string", "description": "可选项目/租户隔离域 (默认读取配置)" },
                        "supersedes_id": { "type": "string", "description": "可选：声明修订并替代某条既有活跃记忆 ID（建立 supersedes 关系边，旧记忆状态变为 outdated，版本号 +1）" },
                        "expected_version": { "type": "integer", "minimum": 1, "description": "可选 CAS 乐观并发期望版本号（配合 supersedes_id 校验当前版本是否一致）" },
                        "evidence_refs": { "type": "array", "items": { "type": "string" }, "description": "可选：证据引用列表（如 memory:<id> / asset:<id> / file:<path> / service:<id> / change:<id> / URL），将写入 references 边" }
                    },
                    "required": ["content"]
                }
            }),
            serde_json::json!({
                "name": "body_memory_search",
                "description": "语义与全文混合检索历史记忆与决策记录（支持 RRF 混合融合排序，以及 pg_tx 双时态 as_of_epoch 快照与历史版本回溯）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "搜索关键词或语义描述" },
                        "limit": { "type": "integer", "default": 10 },
                        "budget_tokens": { "type": "integer", "default": 1200, "description": "召回文本 Token 预算，超出时按关键优先级自适应压缩" },
                        "detail_level": {
                            "type": "string",
                            "enum": ["micro", "standard", "full"],
                            "default": "standard",
                            "description": "披露粒度: micro(单行摘要+ID)|standard(JIT自适应压缩)|full(全文)"
                        },
                        "hybrid": { "type": "boolean", "default": true, "description": "是否启用 Ollama 向量+FTS5 混合重排" },
                        "as_of_epoch": { "type": "integer", "description": "可选逻辑纪元快照时间旅行 (tx_epoch <= as_of_epoch)" },
                        "include_history": { "type": "boolean", "default": false, "description": "是否包含已关闭/覆盖的历史双时态版本" },
                        "tenant_scope": { "type": "string", "description": "可选项目/租户隔离域" },
                        "include_receipt": {
                            "type": "boolean",
                            "default": false,
                            "description": "是否附加脱敏召回因果收据 (RecallReceipt)"
                        },
                        "include_details": {
                            "type": "boolean",
                            "default": false,
                            "description": "命中压缩摘要时是否自动下钻附加关联原始明细"
                        }
                    },
                    "required": ["query"]
                }
            }),
            serde_json::json!({
                "name": "body_links_query",
                "description": "查询指定实体（资产路径、服务名、项目或记忆 ID）的双向关联依赖与分层属性图谱关系（L1 物理/L2 结构/L3 语义）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string", "description": "实体类型: asset, service, project, tool, memory", "default": "asset" },
                        "id": { "type": "string", "description": "实体标识 (如绝对路径、project:<name> 或 service:<name>)" },
                        "max_hops": { "type": "integer", "default": 2, "description": "属性图谱遍历最大跳数" },
                        "min_weight": { "type": "number", "default": 0.0, "description": "最低边权重过滤 (0.0~1.0)" },
                        "include_semantic": { "type": "boolean", "default": true, "description": "是否包含 L3_SEMANTIC 隐式语义边" }
                    },
                    "required": ["id"]
                }
            }),
            serde_json::json!({
                "name": "body_links_visualize",
                "description": "导出宿主机实体关系图拓扑结构为 Mermaid 格式，支持按需触发 L2/L3 关系挖掘。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "default": 20 },
                        "discover_semantic": { "type": "boolean", "default": false, "description": "导出前是否运行 L2 结构上卷与 L3 隐式语义关系挖掘" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_changes_since",
                "description": "查询自某个时间点以来宿主机的变更历史（新增/修改文件、环境扰动等），Agent 开工前感知上下文变动。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "since": { "type": "string", "description": "起始时间戳 (ISO 8601 格式，如 2026-11-15T00:00:00，缺省则返回最近记录)" },
                        "limit": { "type": "integer", "default": 20 }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_port_check",
                "description": "端口防撞预警与空闲推荐：启动服务或绑定端口前检测是否冲突，若冲突返回占用进程详情与推荐可用端口。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "port": { "type": "integer", "description": "拟占用的网络端口号 (1-65535)" },
                        "suggest_count": { "type": "integer", "default": 3, "description": "若冲突返回推荐空闲端口个数" }
                    },
                    "required": ["port"]
                }
            }),
            serde_json::json!({
                "name": "body_links_impact",
                "description": "变更爆炸半径推演：融合文件 links 与属性图 fact_edges，按跳数衰减与权重计算影响范围，支持按证据层级与阈值过滤。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "target": { "type": "string", "description": "被评估对象的绝对路径、project:<name> 或服务标识" },
                        "max_depth": { "type": "integer", "default": 3, "description": "依赖推演最大跳数" },
                        "min_weight": { "type": "number", "default": 0.5, "description": "最低边权重阈值 (0.0~1.0)" },
                        "include_semantic": { "type": "boolean", "default": false, "description": "是否包含 L3_SEMANTIC 隐式语义边" }
                    },
                    "required": ["target"]
                }
            }),
            serde_json::json!({
                "name": "body_links_audit",
                "description": "全局依赖拓扑审计：主动扫描全局依赖图中的断链与悬空引用（目标文件不存在、依赖服务离线），输出健康评分与修复建议。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "fix_dangling": { "type": "boolean", "default": false, "description": "是否自动清理已确认失效的文件依赖死链" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_codegraph_bridge",
                "description": "CodeGraph 宏微联邦桥接：跨层联动局部工程内的 CodeGraph 代码图，查看代码级函数/类调用方或项目代码图统计。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "项目工程目录或文件路径" },
                        "symbol": { "type": "string", "description": "待查询的函数、类或符号名称（可选）" }
                    },
                    "required": ["path"]
                }
            }),
            serde_json::json!({
                "name": "body_session_close",
                "description": "会话完工结算与环境治理：在任务结束时清理临时测试文件、汇总环境变更、并将工单成果归档沉淀到长期记忆。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": { "type": "string", "description": "当前会话的唯一标识" },
                        "clean_temp": { "type": "boolean", "default": true, "description": "是否清理配置临时目录 ([workspace].temp_dir) 下属于本会话的临时文件" },
                        "dry_run": { "type": "boolean", "default": false, "description": "仅预览待清理临时文件与归档摘要，不物理删除" }
                    },
                    "required": ["session_id"]
                }
            }),
            serde_json::json!({
                "name": "body_links_repair",
                "description": "断链智能修复与重定向推演：基于文件名相似度、代码指纹与 Git 历史寻找已迁移/重命名文件，生成 diff 补丁并可自动修正依赖关系。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "apply": { "type": "boolean", "default": false, "description": "是否直接应用修复修改源文件与关联表" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_placement_learn",
                "description": "放置规范动态自演化：聚类分析历史资产分布与创建事件，自动推演发现潜在的新放置规则候选，并支持一键采纳持久化。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "min_samples": { "type": "integer", "default": 3, "description": "聚类最小样本数" },
                        "accept": { "type": "boolean", "default": false, "description": "是否自动采纳并入库发现的规则候选（L2_SUPERVISED，需提供已签发的 OOB approval_token）" },
                        "candidate_id": { "type": "string", "description": "可选：配合 accept=true 仅定向采纳指定 candidate_id 或 rule_name" },
                        "expected_rule_count": { "type": "integer", "minimum": 0, "description": "可选 CAS 乐观并发校验：期望当前 placement_rules 表规则总数，防止并发覆写" },
                        "approval_token": { "type": "string", "description": "accept=true 时必填的 L2 一次性人工/OOB 审批令牌" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_env_gc",
                "description": "宿主资源垃圾回收与孤儿进程诊断：安全扫描受管临时目录超期孤儿临时文件与后台僵尸测试进程，支持预览与清理。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tmp_dir": { "type": "string", "description": "待清理的临时目录路径 (默认使用 [workspace].temp_dir，强制安全白名单)" },
                        "max_age_hours": { "type": "integer", "default": 72, "description": "文件超期阈值 (小时)" },
                        "apply": { "type": "boolean", "default": false, "description": "是否直接执行清理删除 (默认仅 dry-run 预览)" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_memory_audit",
                "description": "长期记忆健康体检与矛盾仲裁：检测对立冲突的认知记忆对，计算温和时间衰减淘汰候选，支持指定归档旧条目，查询 PG 事务记忆健康状态 (tx_status)、按 fact_key 执行原子墓碑失效 (tombstone_fact_key)、L1_AUTONOMIC 空闲睡眠整理控制 (sleep_action)，以及方案 B 旁路快权重血缘/遗忘/回滚控制 (fast_weight_action)。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "archive_id": { "type": "string", "description": "若存在冲突，指定归档淘汰的旧记忆 ID" },
                        "tx_status": { "type": "boolean", "default": false, "description": "是否返回 PG 事务记忆引擎的健康态、当前 tx_epoch、活跃事件与逻辑分段计数" },
                        "tombstone_fact_key": { "type": "string", "description": "可选：按逻辑事实键 (fact_key) 对 PG 事务记忆执行写穿墓碑逻辑失效，清除向量/索引召回" },
                        "sleep_action": { "type": "string", "enum": ["status", "run", "dry_run", "pause", "resume"], "description": "可选：睡眠整理观测与控制 (status 查询状态 | run 执行压缩 | dry_run 预览 | pause 暂停周期触发 | resume 恢复)" },
                        "force": { "type": "boolean", "default": false, "description": "当 sleep_action=run 时，是否忽略空闲窗口门禁强制执行单轮整理" },
                        "fast_weight_action": { "type": "string", "enum": ["status", "lineage", "compact", "unlearn", "rollback"], "description": "可选（Phase 78 方案 B）：旁路快权重血缘、神经 Compaction、定向遗忘与按 epoch 回滚控制" },
                        "target_epoch": { "type": "integer", "description": "当 fast_weight_action=rollback 时指定回滚目标 tx_epoch" },
                        "snapshot_id": { "type": "string", "description": "当 fast_weight_action=lineage 时指定追溯起点快照 UUID（留空追当前活跃快照）" },
                        "base_model_id": { "type": "string", "description": "当 compact / unlearn 时指定目标基座模型 ID" },
                        "adapter_kind": { "type": "string", "enum": ["inplace_ttt", "atlas_state", "larimar_mem", "scol_lora"], "description": "可选：快权重适配器形态" },
                        "retire_id": { "type": "string", "description": "可选：按轻量修订语义显式淘汰旧记忆 ID（status=outdated，区别于冷存储 archived）" },
                        "expected_version": { "type": "integer", "minimum": 1, "description": "可选：配合 retire_id 进行 CAS 版本校验，防止并发误淘汰" },
                        "retire_reason": { "type": "string", "description": "可选：配合 retire_id 记录淘汰原因" },
                        "history_id": { "type": "string", "description": "可选：按 supersedes 边双向追溯指定记忆 ID 的完整版本演进链" }
                    }
                }
            }),
    ];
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
        assert_eq!(BODY_OPS_STATE_ACTIONS.len(), 39);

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
            serialized.len() < 3_600,
            "Core schemas should stay < 3600 B, got {} B",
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
        assert_eq!(full_actions.len(), 101);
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
        assert_eq!(dev_actions_count, 74);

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
            core_bytes < 3_600,
            "core tools array must stay < 3600 B, got {core_bytes} B"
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
