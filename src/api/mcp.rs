use serde::{Deserialize, Serialize};
use serde_json::Value;
use anyhow::Result;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use crate::storage::Storage;
use crate::api::mcp_tools::McpToolRegistry;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

type ParamFailureCache = std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, Vec<String>)>>,
>;

#[derive(Clone)]
pub struct McpServer {
    tools: McpToolRegistry,
    /// Phase 85：身份配置与 `initialize.clientInfo.name`（用于派生 `agent_id`）
    identity_cfg: crate::body::IdentityConfig,
    client_name: std::sync::Arc<std::sync::Mutex<String>>,
    /// 进程级 MCP 会话标识：用于同一工作区多会话并发时的协作锁隔离
    session_id: String,
    /// RFC 41: 最近 60s 参数错误工具的键名快照（仅键名、<=64 条），用于检测 fail-then-succeed 契约歧义
    recent_param_failures: ParamFailureCache,
}

impl McpServer {
    pub fn new(storage: Storage) -> Self {
        Self::with_profile(storage, crate::config::McpToolProfile::Full)
    }

    pub fn with_profile(storage: Storage, profile: crate::config::McpToolProfile) -> Self {
        let tools = McpToolRegistry::with_profile(storage, profile);
        let session_id = [
            "AGENT_BODY_SESSION_ID",
            "CLAUDE_CODE_SESSION_ID",
            "CODEX_THREAD_ID",
            "CURSOR_SESSION_ID",
        ]
        .iter()
        .find_map(|k| {
            std::env::var(k)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| {
            let rand_part = uuid::Uuid::new_v4().simple().to_string();
            let short = rand_part.get(..8).unwrap_or(&rand_part);
            format!("mcp-{}-{}", std::process::id(), short)
        });
        Self {
            tools,
            identity_cfg: crate::config::Config::load_effective_or_default().identity,
            client_name: std::sync::Arc::new(std::sync::Mutex::new(String::new())),
            session_id,
            recent_param_failures: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        }
    }

    /// 处理单行 JSON-RPC 消息
    pub fn handle_message(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err_resp = JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: None,
                    result: None,
                    error: Some(JsonRpcError {
                        code: -32700,
                        message: format!("Parse error: {}", e),
                        data: None,
                    }),
                };
                return serde_json::to_string(&err_resp).ok();
            }
        };

        // 如果没有 id，则是通知 (Notification)，无需响应
        let id = req.id.clone()?;
        if !id.is_string() && !id.is_number() && !id.is_null() {
            let err_resp = JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(Value::Null),
                result: None,
                error: Some(JsonRpcError {
                    code: -32600,
                    message: "Invalid Request: 'id' must be a string, number, or null".to_string(),
                    data: None,
                }),
            };
            return serde_json::to_string(&err_resp).ok();
        }
        if req.jsonrpc != "2.0" {
            let err_resp = JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: None,
                error: Some(JsonRpcError {
                    code: -32600,
                    message: format!("Invalid Request: unsupported jsonrpc version '{}'", req.jsonrpc),
                    data: None,
                }),
            };
            return serde_json::to_string(&err_resp).ok();
        }

        let resp = match req.method.as_str() {
            "initialize" => {
                if let Some(name) = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("clientInfo"))
                    .and_then(|c| c.get("name"))
                    .and_then(|n| n.as_str())
                {
                    *self.client_name.lock().unwrap_or_else(|e| e.into_inner()) = name.to_string();
                }
                let result = serde_json::json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": "agent-body",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                });
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: Some(result),
                    error: None,
                }
            }

            "notifications/initialized" => {
                req.id.as_ref()?;
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: Some(serde_json::json!({})),
                    error: None,
                }
            }

            "ping" => {
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: Some(serde_json::json!({})),
                    error: None,
                }
            }

            "tools/list" => {
                let defer_loading = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("defer_loading"))
                    .and_then(|v| v.as_bool());
                let list = self.tools.list_tools_with_options(defer_loading);
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: Some(serde_json::json!({ "tools": list })),
                    error: None,
                }
            }

            "resources/list" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: Some(serde_json::json!({ "resources": [] })),
                error: None,
            },

            "prompts/list" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: Some(serde_json::json!({ "prompts": [] })),
                error: None,
            },

            "tools/call" => {
                let params = req.params.unwrap_or(Value::Null);
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(serde_json::json!({}));

                let client = self.client_name.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let normalized_client = if client.trim().is_empty() {
                    "mcp"
                } else {
                    client
                        .parse::<crate::hooks::BridgeClient>()
                        .map(|c| c.as_str())
                        .unwrap_or(client.as_str())
                };
                let cwd = std::env::current_dir()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let _identity_scope = crate::body::enter_identity_scope(
                    crate::body::agent_identity::resolve_local(
                        &self.identity_cfg,
                        normalized_client,
                        &cwd,
                        &self.session_id,
                    ),
                );
                let deprecated_action = (tool_name == "body_state"
                    && self.tools.profile() != crate::config::McpToolProfile::Core)
                    .then(|| crate::api::mcp_tools::resolve_body_state_action(&args).to_string());
                let arg_keys =
                    crate::feedback::issue_flywheel::extract_json_keys_skeleton(&args);
                match self.tools.call_tool(tool_name, args) {
                    Ok(text) => {
                        if let Ok(mut guard) = self.recent_param_failures.lock() {
                            if let Some((failed_at, prev_keys)) = guard.remove(tool_name) {
                                if failed_at.elapsed() <= std::time::Duration::from_secs(60) {
                                    let added: Vec<&str> = arg_keys
                                        .iter()
                                        .filter(|k| !prev_keys.contains(*k))
                                        .map(String::as_str)
                                        .collect();
                                    let removed: Vec<&str> = prev_keys
                                        .iter()
                                        .filter(|k| !arg_keys.contains(*k))
                                        .map(String::as_str)
                                        .collect();
                                    let diff = format!(
                                        "added_keys=[{}] removed_keys=[{}]",
                                        added.join(","),
                                        removed.join(",")
                                    );
                                    crate::feedback::issue_flywheel::record_friction_signal_with_storage_best_effort(
                                        self.tools.storage(),
                                        "dx_contract_ambiguity",
                                        "mcp",
                                        tool_name,
                                        "mcp_fail_then_succeed_60s",
                                        &diff,
                                    );
                                }
                            }
                        }
                        let mut result = serde_json::json!({
                            "content": [
                                {
                                    "type": "text",
                                    "text": text
                                }
                            ],
                            "isError": false
                        });
                        if let Some(action) = deprecated_action {
                            let replacement =
                                crate::api::mcp_schemas::domain_tool_for_body_state_action(&action);
                            if let Some(obj) = result.as_object_mut() {
                                obj.insert(
                                    "_meta".to_string(),
                                    serde_json::json!({
                                        "deprecated": true,
                                        "replacement_tool": replacement,
                                        "removal_target": "v1.7.0",
                                        "core_profile_retained": true,
                                        "message": format!(
                                            "Tool 'body_state' is deprecated in dev/ops/full profiles (core profile retains the frozen 7-action compact surface). For action '{}', use '{}' instead.",
                                            action, replacement
                                        )
                                    }),
                                );
                            }
                        }
                        JsonRpcResponse {
                            jsonrpc: "2.0".to_string(),
                            id: Some(id),
                            result: Some(result),
                            error: None,
                        }
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        let lower = msg.to_ascii_lowercase();
                        let is_dx = msg.contains("缺少")
                            || msg.contains("不支持")
                            || msg.contains("必填")
                            || lower.contains("missing")
                            || lower.contains("invalid")
                            || lower.contains("unknown");
                        let (kind, action) = if is_dx {
                            if let Ok(mut guard) = self.recent_param_failures.lock() {
                                let now = std::time::Instant::now();
                                guard.retain(|_, (ts, _)| {
                                    now.duration_since(*ts) <= std::time::Duration::from_secs(60)
                                });
                                if guard.len() >= 64 && !guard.contains_key(tool_name) {
                                    if let Some(oldest_key) = guard
                                        .iter()
                                        .min_by_key(|(_, (ts, _))| *ts)
                                        .map(|(k, _)| k.clone())
                                    {
                                        guard.remove(&oldest_key);
                                    }
                                }
                                guard.insert(tool_name.to_string(), (now, arg_keys.clone()));
                            }
                            ("dx_contract_ambiguity", "mcp_param_error")
                        } else {
                            ("self_fault", "mcp_internal_error")
                        };
                        let keys_detail = format!("keys=[{}] {msg}", arg_keys.join(","));
                        crate::feedback::issue_flywheel::record_friction_signal_with_storage_best_effort(
                            self.tools.storage(),
                            kind,
                            "mcp",
                            tool_name,
                            action,
                            &keys_detail,
                        );
                        let result = serde_json::json!({
                            "content": [
                                {
                                    "type": "text",
                                    "text": format!("Tool execution error: {}", msg)
                                }
                            ],
                            "isError": true
                        });
                        JsonRpcResponse {
                            jsonrpc: "2.0".to_string(),
                            id: Some(id),
                            result: Some(result),
                            error: None,
                        }
                    }
                }
            }

            _ => {
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: None,
                    error: Some(JsonRpcError {
                        code: -32601,
                        message: format!("Method not found: {}", req.method),
                        data: None,
                    }),
                }
            }
        };

        serde_json::to_string(&resp).ok()
    }
}

/// Issue #35：未初始化（已 `--purge-data` 或从未 `init`）时的零写盘 MCP 消息处理。
/// 仅响应握手与空工具清单，对 `tools/call` 返回明确引导提示，绝不创建 `config.toml` 或 SQLite。
pub fn handle_uninitialized_message(raw: &str, config_path: &std::path::Path) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
        Ok(r) => r,
        Err(e) => {
            let err_resp = JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: None,
                result: None,
                error: Some(JsonRpcError {
                    code: -32700,
                    message: format!("Parse error: {}", e),
                    data: None,
                }),
            };
            return serde_json::to_string(&err_resp).ok();
        }
    };

    let id = req.id.clone()?;
    if req.jsonrpc != "2.0" {
        let err_resp = JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: None,
            error: Some(JsonRpcError {
                code: -32600,
                message: format!("Invalid Request: unsupported jsonrpc version '{}'", req.jsonrpc),
                data: None,
            }),
        };
        return serde_json::to_string(&err_resp).ok();
    }
    let resp = match req.method.as_str() {
        "initialize" => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "agent-body",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": format!(
                    "Agent Body is not initialized (missing {}). Run `agent-body init` to enable tools, or remove this MCP registration if already uninstalled.",
                    config_path.display()
                )
            })),
            error: None,
        },
        "notifications/initialized" => return None,
        "ping" => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(serde_json::json!({})),
            error: None,
        },
        "tools/list" => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(serde_json::json!({ "tools": [] })),
            error: None,
        },
        "resources/list" => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(serde_json::json!({ "resources": [] })),
            error: None,
        },
        "prompts/list" => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(serde_json::json!({ "prompts": [] })),
            error: None,
        },
        "tools/call" => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: Some(serde_json::json!({
                "content": [{
                    "type": "text",
                    "text": format!(
                        "Agent Body 尚未初始化（未找到 {}），本次调用未创建任何状态目录。如需启用请先运行 `agent-body init`；如已卸载，请在客户端配置中移除 `agent-body` MCP 注册项。",
                        config_path.display()
                    )
                }],
                "isError": true
            })),
            error: None,
        },
        _ => JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: Some(id),
            result: None,
            error: Some(JsonRpcError {
                code: -32601,
                message: format!("Method not found: {}", req.method),
                data: None,
            }),
        },
    };
    serde_json::to_string(&resp).ok()
}

/// Issue #35：未初始化态下的纯内存 stdio MCP 循环（零磁盘创建/写入，EOF 正常退出）。
pub fn run_uninitialized_stdio_server(config_path: &std::path::Path) -> Result<()> {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line_res in stdin.lock().lines() {
        let line = line_res?;
        if let Some(resp) = handle_uninitialized_message(&line, config_path) {
            out.write_all(resp.as_bytes())?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}

impl McpServer {
    pub async fn run_stdio(&self) -> Result<()> {
        let stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let reader = BufReader::new(stdin);
        let mut lines = reader.lines();

        while let Some(line) = lines.next_line().await? {
            let srv = self.clone();
            let resp_opt = tokio::task::spawn_blocking(move || srv.handle_message(&line))
                .await
                .map_err(|e| anyhow::anyhow!("MCP worker task failed: {}", e))?;
            if let Some(resp_str) = resp_opt {
                stdout.write_all(resp_str.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
            }
        }

        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mcp_initialize() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");

        assert_eq!(v["id"], 1);
        assert_eq!(v["result"]["serverInfo"]["name"], "agent-body");
    }

    #[test]
    fn test_mcp_tools_list() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{"jsonrpc":"2.0","id":"req-2","method":"tools/list"}"#;
        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");

        assert_eq!(v["id"], "req-2");
        let tools = v["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 47, "必须注册全部 47 个原生 MCP 工具（43 legacy + 4 领域工具）");
        assert!(tools.iter().any(|t| t["name"] == "body_state"));
        assert!(tools.iter().any(|t| t["name"] == "body_audit_query"));
        assert!(tools.iter().any(|t| t["name"] == "body_feedback"));
        assert!(tools.iter().any(|t| t["name"] == "body_benchmark"));
        assert!(tools.iter().any(|t| t["name"] == "body_demo_scenario"));
        assert!(tools.iter().any(|t| t["name"] == "body_mesh_query"));
        assert!(tools.iter().any(|t| t["name"] == "body_lock_wait"));
        assert!(tools.iter().any(|t| t["name"] == "body_lock_deadlock_check"));
        assert!(tools.iter().any(|t| t["name"] == "body_mcp_catalog"));
        assert!(tools.iter().any(|t| t["name"] == "body_skill_route"));
        assert!(tools.iter().any(|t| t["name"] == "body_service_contact"));
        assert!(tools.iter().any(|t| t["name"] == "body_brief"));
        assert!(tools.iter().any(|t| t["name"] == "body_placement_suggest"));
        assert!(tools.iter().any(|t| t["name"] == "body_asset_search"));
        assert!(tools.iter().any(|t| t["name"] == "body_links_repair"));
        assert!(tools.iter().any(|t| t["name"] == "body_placement_learn"));
        assert!(tools.iter().any(|t| t["name"] == "body_env_gc"));
        assert!(tools.iter().any(|t| t["name"] == "body_memory_audit"));
        assert!(tools.iter().any(|t| t["name"] == "body_fact_query"));
        assert!(tools.iter().any(|t| t["name"] == "body_hook_pre"));
        assert!(tools.iter().any(|t| t["name"] == "body_hook_post"));
        assert!(tools.iter().any(|t| t["name"] == "body_analytics_heatmap"));
        assert!(tools.iter().any(|t| t["name"] == "body_analytics_trend"));
        assert!(tools.iter().any(|t| t["name"] == "body_analytics_export"));
        assert!(tools.iter().any(|t| t["name"] == "body_lock_acquire"));
        assert!(tools.iter().any(|t| t["name"] == "body_lock_release"));
        assert!(tools.iter().any(|t| t["name"] == "body_lock_list"));
        assert!(tools.iter().any(|t| t["name"] == "body_hook_generate"));
    }

    #[test]
    fn test_mcp_tools_call_fact_query() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{
            "jsonrpc": "2.0",
            "id": 105,
            "method": "tools/call",
            "params": {
                "name": "body_fact_query",
                "arguments": {
                    "query": "这台机器上有没有能处理 PDF 的东西？",
                    "fact_type": "capability"
                }
            }
        }"#;
        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");
        assert_eq!(v["id"], 105);
        let content_text = v["result"]["content"][0]["text"].as_str().expect("text");
        assert!(content_text.contains("pdftotext"));
    }

    #[test]
    fn test_mcp_tools_call_analytics_trend_metric() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req_changes = r#"{
            "jsonrpc": "2.0",
            "id": 106,
            "method": "tools/call",
            "params": {
                "name": "body_analytics_trend",
                "arguments": {
                    "metric": "changes",
                    "days": 7
                }
            }
        }"#;
        let resp = server.handle_message(req_changes).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");
        assert_eq!(v["id"], 106);
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().expect("text");
        let payload: Value = serde_json::from_str(text).expect("parse payload");
        assert_eq!(payload["metric"], "changes");
        assert!(payload["changes_heatmap"].is_array());

        let req_invalid = r#"{
            "jsonrpc": "2.0",
            "id": 107,
            "method": "tools/call",
            "params": {
                "name": "body_analytics_trend",
                "arguments": {
                    "metric": "unknown_metric"
                }
            }
        }"#;
        let resp_err = server.handle_message(req_invalid).expect("handle_message");
        let v_err: Value = serde_json::from_str(&resp_err).expect("parse err response");
        assert_eq!(v_err["id"], 107);
        assert_eq!(v_err["result"]["isError"], true);
        let err_text = v_err["result"]["content"][0]["text"].as_str().expect("err text");
        assert!(err_text.contains("unknown_metric"));
    }

    #[test]
    fn test_mcp_tools_call_placement() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{
            "jsonrpc": "2.0",
            "id": 100,
            "method": "tools/call",
            "params": {
                "name": "body_placement_suggest",
                "arguments": {
                    "object_type": "script",
                    "name": "sec_crawler",
                    "intent": "美股抓取"
                }
            }
        }"#;

        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");

        assert_eq!(v["id"], 100);
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().expect("content text");
        assert!(text.contains("推荐目标路径"));
        assert!(text.contains("shared_proj/sec_crawler"));
    }

    #[test]
    fn test_mcp_tools_call_links_audit() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": {
                "name": "body_links_audit",
                "arguments": {
                    "fix_dangling": false
                }
            }
        }"#;

        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");
        assert_eq!(v["id"], 101);
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().expect("content text");
        assert!(text.contains("health_score"));
    }

    #[test]
    fn test_mcp_tools_call_codegraph_bridge() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{
            "jsonrpc": "2.0",
            "id": 102,
            "method": "tools/call",
            "params": {
                "name": "body_codegraph_bridge",
                "arguments": {
                    "path": "/root/new/src/hk2"
                }
            }
        }"#;

        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");
        assert_eq!(v["id"], 102);
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().expect("content text");
        assert!(text.contains("has_codegraph"));
    }

    #[test]
    fn test_mcp_memory_quarantine_lists_only_isolated_records() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let make_memory = |id: &str, trust_level: &str, contradiction_refs: Vec<String>| {
            crate::storage::models::MemoryRecord {
                provenance: "test:mcp_quarantine".to_string(),
                confidence: 0.5,
                trust_level: trust_level.to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs,
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: id.to_string(),
                memory_type: "decision".to_string(),
                content: format!("{id} PostgreSQL decision"),
                summary: None,
                source_agent: Some("test".to_string()),
                source_session: None,
                tags: vec!["postgresql".to_string()],
                weight: 0.8,
                pinned: false,
                status: "active".to_string(),
                embedding: vec![],
            }
        };
        storage.insert_memory(&make_memory("trusted", "high", Vec::new())).expect("insert trusted");
        storage.insert_memory(&make_memory("low", "low", Vec::new())).expect("insert low");
        storage.insert_memory(&make_memory("contradicted", "high", vec!["contra-1".to_string()])).expect("insert contradicted");
        let server = McpServer::new(storage);
        let response = server.handle_message(
            r#"{"jsonrpc":"2.0","id":901,"method":"tools/call","params":{"name":"body_state","arguments":{"action":"memory_quarantine","limit":10}}}"#,
        ).expect("response");
        let value: Value = serde_json::from_str(&response).expect("json");
        assert_eq!(value["result"]["isError"], false);
        let text = value["result"]["content"][0]["text"].as_str().expect("text");
        let report: Value = serde_json::from_str(text).expect("report json");
        assert_eq!(report["count"], 2);
        let ids = report["items"].as_array().expect("items").iter()
            .map(|item| item["id"].as_str().unwrap_or_default())
            .collect::<Vec<_>>();
        assert!(ids.contains(&"low"));
        assert!(ids.contains(&"contradicted"));
        assert!(!ids.contains(&"trusted"));
    }

    #[test]
    fn test_mcp_memory_search_respects_token_budget() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        storage.insert_memory(&crate::storage::models::MemoryRecord {
            provenance: "test:token_budget".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: "mem-token-budget".to_string(),
            memory_type: "decision".to_string(),
            content: format!("token-budget decision {}", "long memory content ".repeat(200)),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["budget".to_string()],
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        }).expect("insert memory");
        let server = McpServer::new(storage);
        let response = server.handle_message(
            r#"{"jsonrpc":"2.0","id":902,"method":"tools/call","params":{"name":"body_memory_search","arguments":{"query":"token-budget","limit":5,"hybrid":false,"budget_tokens":20}}}"#,
        ).expect("response");
        let value: Value = serde_json::from_str(&response).expect("json");
        assert_eq!(value["result"]["isError"], false);
        let text = value["result"]["content"][0]["text"].as_str().expect("text");
        assert!(text.contains("已截断"));
        assert!(crate::benchmark::provenance::estimate_tokens(text) <= 30);
    }

    #[test]
    fn test_mcp_notification_no_response() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let notification = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let resp = server.handle_message(notification);
        assert!(resp.is_none(), "Notification 无需返回 response");
    }

    #[test]
    fn test_mcp_tools_call_phase7_autonomy() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        // 测试调用 body_memory_audit
        let req = r#"{
            "jsonrpc": "2.0",
            "id": 103,
            "method": "tools/call",
            "params": {
                "name": "body_memory_audit",
                "arguments": {}
            }
        }"#;

        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");
        assert_eq!(v["id"], 103);
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().expect("content text");
        assert!(text.contains("conflict_count"));

        // 测试调用 body_links_repair
        let req_repair = r#"{
            "jsonrpc": "2.0",
            "id": 104,
            "method": "tools/call",
            "params": {
                "name": "body_links_repair",
                "arguments": { "apply": false }
            }
        }"#;
        let resp_repair = server.handle_message(req_repair).expect("handle_message");
        let v_rep: Value = serde_json::from_str(&resp_repair).expect("parse response");
        assert_eq!(v_rep["id"], 104);
        assert_eq!(v_rep["result"]["isError"], false);
    }

    #[test]
    fn test_mcp_tools_call_brief_dynamic() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let req = r#"{
            "jsonrpc": "2.0",
            "id": 105,
            "method": "tools/call",
            "params": {
                "name": "body_brief",
                "arguments": {
                    "query": "rust 守护进程",
                    "session_id": "sess-mcp-test",
                    "budget_tokens": 1200
                }
            }
        }"#;

        let resp = server.handle_message(req).expect("handle_message");
        let v: Value = serde_json::from_str(&resp).expect("parse response");
        assert_eq!(v["id"], 105);
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().expect("content text");
        assert!(text.contains("Agent 本体开工简报"), "输出应含简报标题");
        assert!(text.contains("宿主机事实"), "输出应含事实模块");
        assert!(text.contains("工程偏好"), "输出应含偏好模块");
        assert!(text.contains("质量分"), "输出应含质量评分");
    }

    #[test]
    fn test_mcp_tools_call_agent_hooks() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        // 1. 调用 body_hook_pre
        let req_pre = r#"{
            "jsonrpc": "2.0",
            "id": 106,
            "method": "tools/call",
            "params": {
                "name": "body_hook_pre",
                "arguments": {
                    "tool_name": "write_file",
                    "args": {
                        "path": "/root/new/work/test_agent.rs"
                    }
                }
            }
        }"#;

        let resp_pre = server.handle_message(req_pre).expect("handle_message");
        let v_pre: Value = serde_json::from_str(&resp_pre).expect("parse response");
        assert_eq!(v_pre["id"], 106);
        assert_eq!(v_pre["result"]["isError"], false);
        let text_pre = v_pre["result"]["content"][0]["text"].as_str().expect("text");
        assert!(text_pre.contains("allowed"));

        // 2. 调用 body_hook_post
        let req_post = r#"{
            "jsonrpc": "2.0",
            "id": 107,
            "method": "tools/call",
            "params": {
                "name": "body_hook_post",
                "arguments": {
                    "tool_name": "write_file",
                    "args": {
                        "path": "/root/new/work/test_agent.rs"
                    },
                    "success": true
                }
            }
        }"#;

        let resp_post = server.handle_message(req_post).expect("handle_message");
        let v_post: Value = serde_json::from_str(&resp_post).expect("parse response");
        assert_eq!(v_post["id"], 107);
        assert_eq!(v_post["result"]["isError"], false);

        // 3. 调用 body_hook_generate
        let req_gen = r#"{
            "jsonrpc": "2.0",
            "id": 108,
            "method": "tools/call",
            "params": {
                "name": "body_hook_generate",
                "arguments": {
                    "client": "agy",
                    "dry_run": true
                }
            }
        }"#;

        let resp_gen = server.handle_message(req_gen).expect("handle_message");
        let v_gen: Value = serde_json::from_str(&resp_gen).expect("parse response");
        assert_eq!(v_gen["id"], 108);
        assert_eq!(v_gen["result"]["isError"], false);
        let text_gen = v_gen["result"]["content"][0]["text"].as_str().expect("text");
        assert!(text_gen.contains(".gemini/config/hooks.json"));
        assert!(text_gen.contains("body_bridge.py"));
    }

    #[test]
    fn test_mcp_tools_call_coordination() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        // 1. 获取锁
        let req_acquire = r#"{
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": {
                "name": "body_lock_acquire",
                "arguments": {
                    "resource_type": "port",
                    "resource_id": "8080",
                    "scope": "exclusive",
                    "holder_agent": "test-agent-mcp",
                    "ttl_seconds": 60
                }
            }
        }"#;

        let resp_acquire = server.handle_message(req_acquire).expect("handle_message");
        let v_acq: Value = serde_json::from_str(&resp_acquire).expect("parse response");
        assert_eq!(v_acq["id"], 201);
        let text_content = v_acq["result"]["content"][0]["text"].as_str().expect("text");
        let acq_res: Value = serde_json::from_str(text_content).expect("parse inner");
        assert_eq!(acq_res["status"], "granted");
        let lock_id = acq_res["lock_id"].as_str().expect("lock_id");

        // 2. 列出锁
        let req_list = r#"{
            "jsonrpc": "2.0",
            "id": 202,
            "method": "tools/call",
            "params": {
                "name": "body_lock_list",
                "arguments": {
                    "resource_type": "port"
                }
            }
        }"#;
        let resp_list = server.handle_message(req_list).expect("handle_message");
        let v_list: Value = serde_json::from_str(&resp_list).expect("parse response");
        assert_eq!(v_list["id"], 202);
        let list_text = v_list["result"]["content"][0]["text"].as_str().expect("text");
        let list_arr: Value = serde_json::from_str(list_text).expect("parse inner");
        assert_eq!(list_arr.as_array().unwrap().len(), 1);

        // 3. 释放锁
        let req_release = format!(r#"{{
            "jsonrpc": "2.0",
            "id": 203,
            "method": "tools/call",
            "params": {{
                "name": "body_lock_release",
                "arguments": {{
                    "lock_id": "{}",
                    "holder_agent": "test-agent-mcp"
                }}
            }}
        }}"#, lock_id);
        let resp_release = server.handle_message(&req_release).expect("handle_message");
        let v_rel: Value = serde_json::from_str(&resp_release).expect("parse response");
        assert_eq!(v_rel["id"], 203);
    }

    #[tokio::test]
    async fn test_mcp_spawn_blocking_isolation_for_blocking_tools() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        // 验证在 Tokio async 上下文内通过 spawn_blocking 执行会触发阻塞 HTTP 探活的工具不 Panic
        let reg_req = r#"{
            "jsonrpc": "2.0",
            "id": 301,
            "method": "tools/call",
            "params": {
                "name": "body_service_contact",
                "arguments": {
                    "action": "register",
                    "service_name": "mock-http-svc",
                    "endpoint": "http://127.0.0.1:59997/health",
                    "protocol": "http",
                    "capabilities": "health check"
                }
            }
        }"#;
        let srv1 = server.clone();
        let r1 = tokio::task::spawn_blocking(move || srv1.handle_message(reg_req))
            .await
            .expect("spawn_blocking register");
        assert!(r1.is_some());

        let chk_req = r#"{
            "jsonrpc": "2.0",
            "id": 302,
            "method": "tools/call",
            "params": {
                "name": "body_service_contact",
                "arguments": {
                    "action": "check",
                    "service_name": "mock-http-svc"
                }
            }
        }"#;
        let srv2 = server.clone();
        let r2 = tokio::task::spawn_blocking(move || srv2.handle_message(chk_req))
            .await
            .expect("spawn_blocking check");
        let v2: Value = serde_json::from_str(&r2.expect("resp")).expect("json");
        assert_eq!(v2["result"]["isError"], false);

        // 也验证直接调用 memory_add 不 Panic
        let mem_req = r#"{
            "jsonrpc": "2.0",
            "id": 303,
            "method": "tools/call",
            "params": {
                "name": "body_memory_add",
                "arguments": {
                    "type": "experience",
                    "content": "spawn_blocking isolation test memory"
                }
            }
        }"#;
        let srv3 = server.clone();
        let r3 = tokio::task::spawn_blocking(move || srv3.handle_message(mem_req))
            .await
            .expect("spawn_blocking memory_add");
        let v3: Value = serde_json::from_str(&r3.expect("resp")).expect("json");
        assert_eq!(v3["result"]["isError"], false);
    }

    #[test]
    fn test_mcp_memory_expiry_is_enforced() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Core);
        let response = server.handle_message(r#"{
            "jsonrpc": "2.0",
            "id": 304,
            "method": "tools/call",
            "params": {
                "name": "body_memory_add",
                "arguments": {
                    "type": "note",
                    "content": "expired retention memory",
                    "expires_at": "2000-01-01T00:00:00Z"
                }
            }
        }"#).expect("memory add");
        let value: Value = serde_json::from_str(&response).expect("json");
        assert_eq!(value["result"]["isError"], false);
        assert!(storage.search_memories_fts("expired retention", 5).expect("search").is_empty());

        let invalid = server.handle_message(r#"{
            "jsonrpc": "2.0",
            "id": 305,
            "method": "tools/call",
            "params": {
                "name": "body_memory_add",
                "arguments": {
                    "type": "note",
                    "content": "invalid expiry memory",
                    "expires_at": "not-a-timestamp"
                }
            }
        }"#).expect("invalid memory add");
        let invalid_value: Value = serde_json::from_str(&invalid).expect("json");
        assert_eq!(invalid_value["result"]["isError"], true);
    }

    #[test]
    fn test_mcp_memory_write_time_contradiction_quarantine() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Core);
        let first = server.handle_message(r#"{
            "jsonrpc": "2.0",
            "id": 306,
            "method": "tools/call",
            "params": {
                "name": "body_memory_add",
                "arguments": {
                    "type": "decision",
                    "content": "禁止在网关端口 8123 开启明文调试"
                }
            }
        }"#).expect("first add");
        let v1: Value = serde_json::from_str(&first).expect("json1");
        assert_eq!(v1["result"]["isError"], false);
        assert!(v1["result"]["content"][0]["text"].as_str().unwrap_or("").contains("长期记忆已录入"));

        let second = server.handle_message(r#"{
            "jsonrpc": "2.0",
            "id": 307,
            "method": "tools/call",
            "params": {
                "name": "body_memory_add",
                "arguments": {
                    "type": "decision",
                    "content": "允许在网关端口 8123 开启明文调试"
                }
            }
        }"#).expect("second add");
        let v2: Value = serde_json::from_str(&second).expect("json2");
        assert_eq!(v2["result"]["isError"], false);
        let txt2 = v2["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(txt2.contains("隔离区"), "expected quarantine notice, got: {}", txt2);
        assert!(storage.search_memories_fts("8123", 5).expect("fts").is_empty());
        assert_eq!(storage.list_quarantined_memories(10, Some("8123")).expect("q").len(), 2);
    }

    #[test]
    fn test_mcp_core_profile_reduces_tools_and_supports_runtime_ab_actions() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let full_server = McpServer::new(storage.clone());
        let core_server = McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Core);
        let ops_server = McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Ops);

        let full_resp = full_server
            .handle_message(r#"{"jsonrpc":"2.0","id":401,"method":"tools/list"}"#)
            .expect("full list");
        let core_resp = core_server
            .handle_message(r#"{"jsonrpc":"2.0","id":402,"method":"tools/list"}"#)
            .expect("core list");

        let full_v: Value = serde_json::from_str(&full_resp).expect("parse full");
        let core_v: Value = serde_json::from_str(&core_resp).expect("parse core");
        let full_tools = full_v["result"]["tools"].as_array().expect("full array");
        let core_tools = core_v["result"]["tools"].as_array().expect("core array");

        assert_eq!(full_tools.len(), 47);
        assert_eq!(core_tools.len(), 10);
        assert!(core_resp.len() < 5 * 1024, "Core tools/list payload 应小于 5KB, 实测 {}", core_resp.len());
        assert!(core_tools.iter().any(|t| t["name"] == "body_state"));
        let body_state = core_tools.iter().find(|t| t["name"] == "body_state").expect("body_state schema");
        let core_actions = body_state["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .expect("action enum");
        assert_eq!(core_actions.len(), 7);
        assert!(core_actions.iter().any(|action| action == "locks"));
        assert!(!core_actions.iter().any(|action| action == "audit_pending_intents"));
        assert!(!core_actions.iter().any(|action| action == "runtime_mode"));

        let denied_req = r#"{
            "jsonrpc": "2.0",
            "id": 4021,
            "method": "tools/call",
            "params": { "name": "body_links_audit", "arguments": {} }
        }"#;
        let denied_resp = core_server.handle_message(denied_req).expect("denied call");
        let denied_v: Value = serde_json::from_str(&denied_resp).expect("parse denied");
        assert_eq!(denied_v["result"]["isError"], true);
        assert!(denied_v["result"]["content"][0]["text"]
            .as_str()
            .expect("denied text")
            .contains("not available in MCP profile 'core'"));

        // Core profile rejects non-core body_state actions
        for blocked_action in ["runtime_mode", "audit_pending_intents"] {
            let blocked_req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 4022,
                "method": "tools/call",
                "params": { "name": "body_state", "arguments": { "action": blocked_action } }
            })
            .to_string();
            let blocked_resp = core_server.handle_message(&blocked_req).expect("blocked core action");
            let blocked_v: Value = serde_json::from_str(&blocked_resp).expect("parse blocked");
            assert_eq!(blocked_v["result"]["isError"], true);
            assert!(blocked_v["result"]["content"][0]["text"]
                .as_str()
                .expect("blocked text")
                .contains("not available in MCP profile 'core'"));
        }

        // Core profile allows manifest
        let manifest_resp = core_server
            .handle_message(r#"{"jsonrpc":"2.0","id":4023,"method":"tools/call","params":{"name":"body_state","arguments":{"action":"manifest"}}}"#)
            .expect("core manifest");
        let manifest_v: Value = serde_json::from_str(&manifest_resp).expect("parse manifest");
        assert_eq!(manifest_v["result"]["isError"], false);

        // Ops profile retains runtime_mode, ab_report, and default-build audit_pending_intents
        let rt_req = r#"{
            "jsonrpc": "2.0",
            "id": 403,
            "method": "tools/call",
            "params": {
                "name": "body_state",
                "arguments": { "action": "runtime_mode" }
            }
        }"#;
        let rt_resp = ops_server.handle_message(rt_req).expect("runtime_mode");
        let rt_v: Value = serde_json::from_str(&rt_resp).expect("parse rt");
        assert_eq!(rt_v["result"]["isError"], false);
        assert!(rt_v["result"]["content"][0]["text"].as_str().expect("txt").contains("schema_reduction_pct"));

        let ab_req = r#"{
            "jsonrpc": "2.0",
            "id": 404,
            "method": "tools/call",
            "params": {
                "name": "body_state",
                "arguments": { "action": "ab_report", "window": "7d" }
            }
        }"#;
        let ab_resp = ops_server.handle_message(ab_req).expect("ab_report");
        let ab_v: Value = serde_json::from_str(&ab_resp).expect("parse ab");
        assert_eq!(ab_v["result"]["isError"], false);
        assert!(ab_v["result"]["content"][0]["text"].as_str().expect("txt").contains("shadow_comparisons"));

        let pending_action = agent_body_sdk::ActionEnvelope::new("trace-pending", "proc:test");
        let done_action = agent_body_sdk::ActionEnvelope::new("trace-done", "proc:test");
        storage
            .provider()
            .event_append(
                "audit",
                &agent_body_sdk::KernelEventRecord {
                    schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
                    event_id: "audit:pending:1".to_string(),
                    stream: "audit".to_string(),
                    event_type: "audit.in_agent".to_string(),
                    source_ext: "test".to_string(),
                    entity_id: None,
                    occurred_at: chrono::Utc::now().to_rfc3339(),
                    payload: serde_json::json!({ "outcome": "intent" }),
                    evidence_sha256: "0".repeat(64),
                    action: Some(pending_action.clone()),
                },
            )
            .expect("append pending intent");
        storage
            .provider()
            .event_append(
                "audit",
                &agent_body_sdk::KernelEventRecord {
                    schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
                    event_id: "audit:done:1".to_string(),
                    stream: "audit".to_string(),
                    event_type: "audit.in_agent".to_string(),
                    source_ext: "test".to_string(),
                    entity_id: None,
                    occurred_at: chrono::Utc::now().to_rfc3339(),
                    payload: serde_json::json!({ "outcome": "intent" }),
                    evidence_sha256: "0".repeat(64),
                    action: Some(done_action.clone()),
                },
            )
            .expect("append done intent");
        storage
            .provider()
            .event_append(
                "audit",
                &agent_body_sdk::KernelEventRecord {
                    schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
                    event_id: "audit:done:2".to_string(),
                    stream: "audit".to_string(),
                    event_type: "audit.in_agent".to_string(),
                    source_ext: "test".to_string(),
                    entity_id: None,
                    occurred_at: chrono::Utc::now().to_rfc3339(),
                    payload: serde_json::json!({ "outcome": "success" }),
                    evidence_sha256: "0".repeat(64),
                    action: Some(done_action),
                },
            )
            .expect("append done completion");

        let pending_resp = ops_server
            .handle_message(r#"{"jsonrpc":"2.0","id":405,"method":"tools/call","params":{"name":"body_state","arguments":{"action":"audit_pending_intents"}}}"#)
            .expect("audit_pending_intents");
        let pending_v: Value = serde_json::from_str(&pending_resp).expect("parse pending");
        assert_eq!(pending_v["result"]["isError"], false);
        let pending_json: Value = serde_json::from_str(
            pending_v["result"]["content"][0]["text"]
                .as_str()
                .expect("pending text"),
        )
        .expect("parse pending payload");
        assert_eq!(pending_json["count"], 1);
        assert_eq!(pending_json["intents"][0]["action_id"], pending_action.action_id);
    }

    #[test]
    fn test_mcp_m0_high_risk_actions_are_denied() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);
        let requests = [
            r#"{"jsonrpc":"2.0","id":501,"method":"tools/call","params":{"name":"body_lock_release","arguments":{"lock_id":"any","force":true}}}"#,
            r#"{"jsonrpc":"2.0","id":502,"method":"tools/call","params":{"name":"body_mesh_query","arguments":{"action":"transfer_send","peer":"peer","file_path":"/tmp/secret"}}}"#,
            r#"{"jsonrpc":"2.0","id":503,"method":"tools/call","params":{"name":"body_state","arguments":{"action":"runtime_mode","mode":"bypass"}}}"#,
            r#"{"jsonrpc":"2.0","id":504,"method":"tools/call","params":{"name":"body_state","arguments":{"action":"memory_trust_update","memory_id":"mem-any","trust_level":"high","confirm":true}}}"#,
        ];
        for raw in requests {
            let resp = server.handle_message(raw).expect("safety response");
            let value: Value = serde_json::from_str(&resp).expect("safety json");
            assert_eq!(value["result"]["isError"], true);
            assert!(value["result"]["content"][0]["text"]
                .as_str()
                .expect("safety text")
                .contains("policy decision denied"));
        }
    }

    #[test]
    fn test_mcp_body_asset_search_multimodal_and_kv_filters() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        storage
            .upsert_asset(&crate::storage::AssetRecord {
                id: uuid::Uuid::new_v4().to_string(),
                path: "/tmp/mm_mcp/orders.db".to_string(),
                asset_type: "dataset".to_string(),
                owner: "user:tester".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "deep".to_string(),
                description: Some("[storage_engine] SQLite database".to_string()),
                desc_kv: serde_json::json!({
                    "modality": "dataset",
                    "domain": "storage_engine",
                    "table_names": ["orders", "line_items"]
                }),
                usage: None,
                size_bytes: Some(4096),
                file_count: None,
                tags: vec!["dataset".to_string(), "db".to_string()],
                status: "active".to_string(),
            })
            .expect("upsert db");
        storage
            .upsert_asset(&crate::storage::AssetRecord {
                id: uuid::Uuid::new_v4().to_string(),
                path: "/tmp/mm_mcp/arch.png".to_string(),
                asset_type: "media".to_string(),
                owner: "user:tester".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "deep".to_string(),
                description: Some("[web_dashboard] PNG architecture diagram".to_string()),
                desc_kv: serde_json::json!({
                    "modality": "image",
                    "domain": "web_dashboard",
                    "dimensions": "1280x720"
                }),
                usage: None,
                size_bytes: Some(2048),
                file_count: None,
                tags: vec!["media".to_string(), "image".to_string()],
                status: "active".to_string(),
            })
            .expect("upsert png");

        let server = McpServer::new(storage);
        let req = r#"{
            "jsonrpc": "2.0",
            "id": 501,
            "method": "tools/call",
            "params": {
                "name": "body_asset_search",
                "arguments": {
                    "query": "",
                    "modality": "dataset",
                    "kv_key": "table_names",
                    "kv_value": "orders",
                    "detail_level": "standard"
                }
            }
        }"#;
        let resp = server.handle_message(req).expect("mcp search");
        let v: Value = serde_json::from_str(&resp).expect("parse resp");
        assert_eq!(v["result"]["isError"], false);
        let txt = v["result"]["content"][0]["text"].as_str().expect("txt");
        assert!(txt.contains("orders.db"));
        assert!(!txt.contains("arch.png"));
    }

    #[test]
    fn test_body_state_metrics_action_prometheus_and_json() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let prom_req = r#"{
            "jsonrpc": "2.0",
            "id": 502,
            "method": "tools/call",
            "params": {
                "name": "body_state",
                "arguments": { "action": "metrics", "format": "prometheus" }
            }
        }"#;
        let prom_resp = server.handle_message(prom_req).expect("mcp metrics prom");
        let pv: Value = serde_json::from_str(&prom_resp).expect("parse prom");
        assert_eq!(pv["result"]["isError"], false);
        let ptxt = pv["result"]["content"][0]["text"].as_str().expect("ptxt");
        assert!(ptxt.contains("agent_body_wait_event_duration_seconds_bucket"));

        let json_req = r#"{
            "jsonrpc": "2.0",
            "id": 503,
            "method": "tools/call",
            "params": {
                "name": "body_state",
                "arguments": { "action": "metrics", "format": "json" }
            }
        }"#;
        let json_resp = server.handle_message(json_req).expect("mcp metrics json");
        let jv: Value = serde_json::from_str(&json_resp).expect("parse json");
        assert_eq!(jv["result"]["isError"], false);
        let jtxt = jv["result"]["content"][0]["text"].as_str().expect("jtxt");
        let parsed: Value = serde_json::from_str(jtxt).expect("inner metrics json");
        assert_eq!(parsed["format"], "json");
        assert!(parsed["wait_events"].as_array().map(|a| a.len()).unwrap_or(0) == 18);
    }

    #[test]
    fn test_mcp_l2_write_ahead_audit_and_single_use_approval() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mem = crate::storage::models::MemoryRecord {
            id: "mem-l2-test-1".to_string(),
            memory_type: "decision".to_string(),
            content: "trusted architecture note".to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["t1".to_string()],
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "test:l2_audit".to_string(),
            confidence: 0.5,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage.insert_memory(&mem).expect("insert memory");

        let policy = crate::body::PolicyConfig {
            allowed_actions: vec!["memory_trust_update".to_string()],
            max_autonomy: "L2_SUPERVISED".to_string(),
            ..Default::default()
        };
        let reg = crate::api::mcp_tools::McpToolRegistry::with_policy(
            storage.clone(),
            crate::config::McpToolProfile::Ops,
            policy,
        );

        // AI self-confirmation must fail even when action is in allowed_actions
        let self_confirm = reg.call_tool(
            "body_state",
            serde_json::json!({
                "action": "memory_trust_update",
                "memory_id": mem.id,
                "trust_level": "high",
                "confirm": true,
            }),
        );
        assert!(self_confirm.is_err());

        // Out-of-band token allows one execution + writes canonical intent + completion
        let issued = crate::body::issue_approval_token(
            storage.provider().as_ref(),
            "memory_trust_update",
            Some(&mem.id),
            "operator:digoal",
            120,
        )
        .expect("issue approval");

        let ok = reg
            .call_tool(
                "body_state",
                serde_json::json!({
                    "action": "memory_trust_update",
                    "memory_id": mem.id,
                    "trust_level": "high",
                    "approval_token": issued.token,
                }),
            )
            .expect("approved L2 execution succeeds");
        assert!(ok.contains("\"updated\": true"));

        let pending = crate::storage::canonical::pending_audit_intents(
            storage.provider().as_ref(),
            20,
        )
        .expect("pending intents");
        assert_eq!(pending.len(), 0);

        let events = storage
            .provider()
            .event_query(&agent_body_sdk::EventQueryFilter {
                stream: Some("audit".to_string()),
                limit: 50,
                ..Default::default()
            })
            .expect("query audit stream");
        let l2_events: Vec<_> = events
            .into_iter()
            .filter(|ev| ev.action.as_ref().is_some_and(|a| a.capability.contains("memory_trust_update")))
            .collect();
        assert_eq!(l2_events.len(), 2, "must emit both write-ahead intent and completion");
        assert_eq!(
            l2_events[0].action.as_ref().map(|a| &a.action_id),
            l2_events[1].action.as_ref().map(|a| &a.action_id),
        );

        // Replay must fail even with another call
        let replay = reg.call_tool(
            "body_state",
            serde_json::json!({
                "action": "memory_trust_update",
                "memory_id": mem.id,
                "trust_level": "medium",
                "approval_token": issued.token,
            }),
        );
        assert!(replay.is_err());
    }

    #[test]
    fn test_mcp_l2_fail_closed_blocks_execution_on_audit_intent_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("failclosed.db");
        let storage = Storage::open(&db_path).expect("open sqlite");
        let mem = crate::storage::models::MemoryRecord {
            id: "mem-l2-test-2".to_string(),
            memory_type: "decision".to_string(),
            content: "must remain low on intent failure".to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["t2".to_string()],
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "test:l2_failclosed".to_string(),
            confidence: 0.5,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage.insert_memory(&mem).expect("insert memory");
        assert_ne!(mem.trust_level, "high");

        let issued = crate::body::issue_approval_token(
            storage.provider().as_ref(),
            "memory_trust_update",
            Some(&mem.id),
            "operator:digoal",
            120,
        )
        .expect("issue approval");

        {
            let raw_conn = rusqlite::Connection::open(&db_path).expect("raw sqlite");
            raw_conn
                .execute_batch(
                    "CREATE TRIGGER block_intent_insert
                     BEFORE INSERT ON kernel_event_log
                     WHEN NEW.stream = 'audit' AND NEW.payload_json LIKE '%\"outcome\":\"intent\"%'
                     BEGIN
                         SELECT RAISE(ABORT, 'simulated audit intent failure');
                     END;",
                )
                .expect("create trigger");
        }

        let policy = crate::body::PolicyConfig {
            allowed_actions: vec!["memory_trust_update".to_string()],
            max_autonomy: "L2_SUPERVISED".to_string(),
            ..Default::default()
        };
        let reg = crate::api::mcp_tools::McpToolRegistry::with_policy(
            storage.clone(),
            crate::config::McpToolProfile::Ops,
            policy,
        );
        let res = reg.call_tool(
            "body_state",
            serde_json::json!({
                "action": "memory_trust_update",
                "memory_id": mem.id,
                "trust_level": "high",
                "approval_token": issued.token,
            }),
        );
        assert!(res.is_err(), "intent write failure must abort L2 execution");

        let after = storage
            .list_all_active_memories(10)
            .expect("list memories")
            .into_iter()
            .find(|m| m.id == mem.id)
            .expect("memory still present");
        assert_ne!(
            after.trust_level, "high",
            "physical side effect must not occur when audit intent write fails"
        );
    }

    #[test]
    fn test_mcp_jit_recall_gate_and_asset_fact_token_budgets() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        storage
            .insert_memory(&crate::storage::models::MemoryRecord {
                id: "mem-jit-crit".to_string(),
                memory_type: "decision".to_string(),
                content: "jitgate critical architecture invariant postgresql wal archive"
                    .to_string(),
                summary: Some("jitgate critical invariant".to_string()),
                source_agent: Some("test".to_string()),
                source_session: None,
                tags: vec!["jitgate".to_string()],
                weight: 1.0,
                pinned: true,
                status: "active".to_string(),
                embedding: vec![],
                provenance: "test:jit_gate".to_string(),
                confidence: 0.99,
                trust_level: "high".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })
            .expect("insert critical memory");

        for i in 0..3 {
            storage
                .insert_memory(&crate::storage::models::MemoryRecord {
                    id: format!("mem-jit-noise-{}", i),
                    memory_type: "note".to_string(),
                    content: format!("jitgate noise {} {}", i, "verbose filler log ".repeat(60)),
                    summary: None,
                    source_agent: Some("test".to_string()),
                    source_session: None,
                    tags: vec!["jitgate".to_string()],
                    weight: 0.3,
                    pinned: false,
                    status: "active".to_string(),
                    embedding: vec![],
                    provenance: "test:jit_gate".to_string(),
                    confidence: 0.5,
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: Vec::new(),
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                })
                .expect("insert noise memory");
        }

        for i in 0..3 {
            storage
                .upsert_asset(&crate::storage::AssetRecord {
                    id: format!("asset-jit-{}", i),
                    path: format!("/tmp/jitbudget/service_{}.rs", i),
                    asset_type: "script".to_string(),
                    owner: "user:tester".to_string(),
                    security_level: "internal".to_string(),
                    scan_tier: "deep".to_string(),
                    description: Some(format!(
                        "jitbudget verbose asset {} {}",
                        i,
                        "long architectural module metadata ".repeat(30)
                    )),
                    desc_kv: serde_json::json!({ "service": format!("svc-{}", i) }),
                    usage: None,
                    size_bytes: Some(1024),
                    file_count: None,
                    tags: vec!["jitbudget".to_string()],
                    status: "active".to_string(),
                })
                .expect("upsert asset");
        }

        struct ModeTestGuard(Option<crate::config::RuntimeMode>);
        impl Drop for ModeTestGuard {
            fn drop(&mut self) {
                crate::config::Config::set_test_runtime_mode_override(self.0);
            }
        }
        let _mode_guard = ModeTestGuard(crate::config::Config::set_test_runtime_mode_override(
            Some(crate::config::RuntimeMode::BodyOnly),
        ));

        let server = McpServer::new(storage);

        // 1. body_memory_search (hybrid=true, standard, budget_tokens=90): 触发 Recall Gate 并优先保关键记忆
        let mem_std_resp = server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":910,"method":"tools/call","params":{"name":"body_memory_search","arguments":{"query":"jitgate","limit":10,"hybrid":true,"detail_level":"standard","budget_tokens":90}}}"#,
            )
            .expect("mem std resp");
        let mem_std_v: Value = serde_json::from_str(&mem_std_resp).expect("mem std json");
        assert_eq!(mem_std_v["result"]["isError"], false);
        let mem_std_text = mem_std_v["result"]["content"][0]["text"]
            .as_str()
            .expect("mem std text");
        assert!(
            mem_std_text.contains("记忆检索结果 (") && mem_std_text.contains(", gate="),
            "unexpected search header: {}",
            mem_std_text
        );
        assert!(mem_std_text.contains("mem-jit-crit"));
        assert!(crate::benchmark::provenance::estimate_tokens(mem_std_text) <= 90);

        // 2. body_memory_search (hybrid=true, micro, budget_tokens=60)
        let mem_micro_resp = server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":911,"method":"tools/call","params":{"name":"body_memory_search","arguments":{"query":"jitgate","limit":10,"hybrid":true,"detail_level":"micro","budget_tokens":60}}}"#,
            )
            .expect("mem micro resp");
        let mem_micro_v: Value = serde_json::from_str(&mem_micro_resp).expect("mem micro json");
        assert_eq!(mem_micro_v["result"]["isError"], false);
        let mem_micro_text = mem_micro_v["result"]["content"][0]["text"]
            .as_str()
            .expect("mem micro text");
        assert!(mem_micro_text.contains("mem-jit-crit"));
        assert!(crate::benchmark::provenance::estimate_tokens(mem_micro_text) <= 60);

        // 3. body_asset_search (tight budget_tokens=60): 未显式指定 detail_level 时自动降档至 Micro 并严控预算
        let asset_resp = server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":912,"method":"tools/call","params":{"name":"body_asset_search","arguments":{"query":"jitbudget","limit":10,"budget_tokens":60}}}"#,
            )
            .expect("asset resp");
        let asset_v: Value = serde_json::from_str(&asset_resp).expect("asset json");
        assert_eq!(asset_v["result"]["isError"], false);
        let asset_text = asset_v["result"]["content"][0]["text"]
            .as_str()
            .expect("asset text");
        assert!(asset_text.contains("detail=Micro"));
        assert!(crate::benchmark::provenance::estimate_tokens(asset_text) <= 60);

        // 4. body_fact_query (tight budget_tokens=25): 输出严格 <= 25 tokens
        let fact_resp = server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":913,"method":"tools/call","params":{"name":"body_fact_query","arguments":{"query":"","fact_type":"capability","budget_tokens":25}}}"#,
            )
            .expect("fact resp");
        let fact_v: Value = serde_json::from_str(&fact_resp).expect("fact json");
        assert_eq!(fact_v["result"]["isError"], false);
        let fact_text = fact_v["result"]["content"][0]["text"]
            .as_str()
            .expect("fact text");
        assert!(crate::benchmark::provenance::estimate_tokens(fact_text) <= 25);
    }

    #[test]
    fn test_mcp_body_lock_release_and_asset_register_enforce_fencing_token() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);

        let acq_resp = server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":950,"method":"tools/call","params":{"name":"body_lock_acquire","arguments":{"resource_type":"file","resource_id":"/tmp/mcp-fenced-asset.rs","holder_agent":"agent-fence","ttl_seconds":120}}}"#,
            )
            .expect("acquire");
        let acq_v: Value = serde_json::from_str(&acq_resp).expect("acq json");
        assert_eq!(acq_v["result"]["isError"], false);
        let granted: Value = serde_json::from_str(
            acq_v["result"]["content"][0]["text"]
                .as_str()
                .expect("acq text"),
        )
        .expect("granted json");
        let lock_id = granted["lock_id"].as_str().expect("lock_id").to_string();
        let active_tok = granted["fencing_token"].as_u64().expect("fencing_token");

        // 1. body_asset_register 传入过期/错误 fencing_token 必须失败
        let stale_asset_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 951,
            "method": "tools/call",
            "params": {
                "name": "body_asset_register",
                "arguments": {
                    "path": "/tmp/mcp-fenced-asset.rs",
                    "type": "script",
                    "holder_agent": "agent-fence",
                    "fencing_token": active_tok + 7
                }
            }
        });
        let stale_asset_v: Value = serde_json::from_str(
            &server
                .handle_message(&stale_asset_req.to_string())
                .expect("stale asset"),
        )
        .expect("stale asset json");
        assert_eq!(stale_asset_v["result"]["isError"], true);

        // 2. 传入合法 fencing_token 注册资产成功
        let ok_asset_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 952,
            "method": "tools/call",
            "params": {
                "name": "body_asset_register",
                "arguments": {
                    "path": "/tmp/mcp-fenced-asset.rs",
                    "type": "script",
                    "holder_agent": "agent-fence",
                    "fencing_token": active_tok
                }
            }
        });
        let ok_asset_v: Value = serde_json::from_str(
            &server
                .handle_message(&ok_asset_req.to_string())
                .expect("ok asset"),
        )
        .expect("ok asset json");
        assert_eq!(ok_asset_v["result"]["isError"], false);

        // 3. body_lock_release 传入错误 fencing_token 必须被拒绝
        let stale_rel_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 953,
            "method": "tools/call",
            "params": {
                "name": "body_lock_release",
                "arguments": {
                    "lock_id": lock_id,
                    "holder_agent": "agent-fence",
                    "fencing_token": active_tok + 7
                }
            }
        });
        let stale_rel_v: Value = serde_json::from_str(
            &server
                .handle_message(&stale_rel_req.to_string())
                .expect("stale rel"),
        )
        .expect("stale rel json");
        assert_eq!(stale_rel_v["result"]["isError"], true);

        // 4. 传入匹配 fencing_token 释放锁成功
        let ok_rel_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 954,
            "method": "tools/call",
            "params": {
                "name": "body_lock_release",
                "arguments": {
                    "lock_id": lock_id,
                    "holder_agent": "agent-fence",
                    "fencing_token": active_tok
                }
            }
        });
        let ok_rel_v: Value = serde_json::from_str(
            &server
                .handle_message(&ok_rel_req.to_string())
                .expect("ok rel"),
        )
        .expect("ok rel json");
        assert_eq!(ok_rel_v["result"]["isError"], false);
    }

    #[test]
    fn test_mcp_client_normalization_and_session_id_init() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::new(storage);
        assert!(
            !server.session_id.is_empty(),
            "McpServer must initialize a non-empty session_id"
        );

        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 990,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "claude-code", "version": "1.0" }
            }
        });
        let init_resp = server
            .handle_message(&init_req.to_string())
            .expect("init resp");
        let init_v: Value = serde_json::from_str(&init_resp).expect("init json");
        assert_eq!(init_v["result"]["serverInfo"]["name"], "agent-body");

        // Call body_lock_acquire omitting holder_agent; tools/call must normalize claude-code -> claude
        let acq_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 991,
            "method": "tools/call",
            "params": {
                "name": "body_lock_acquire",
                "arguments": {
                    "resource_type": "file",
                    "resource_id": "/tmp/mcp-norm-test.rs",
                    "ttl_seconds": 30
                }
            }
        });
        let acq_resp = server.handle_message(&acq_req.to_string()).expect("acq");
        let acq_v: Value = serde_json::from_str(&acq_resp).expect("acq json");
        assert_eq!(acq_v["result"]["isError"], false);
        let text = acq_v["result"]["content"][0]["text"].as_str().unwrap_or("");
        let parsed: Value = serde_json::from_str(text).expect("lock json");
        assert_eq!(parsed["status"], "granted");
        let list_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 992,
            "method": "tools/call",
            "params": {
                "name": "body_lock_list",
                "arguments": {}
            }
        });
        let list_resp = server.handle_message(&list_req.to_string()).expect("list");
        let list_v: Value = serde_json::from_str(&list_resp).expect("list json");
        let list_text = list_v["result"]["content"][0]["text"].as_str().unwrap_or("");
        let locks: Vec<Value> = serde_json::from_str(list_text).unwrap_or_default();
        let expected_resource_id = crate::coordination::LockRegistry::normalize_resource_id(
            &crate::coordination::ResourceType::File,
            "/tmp/mcp-norm-test.rs",
        );
        let lock = locks
            .iter()
            .find(|l| l["resource_id"] == expected_resource_id.as_str())
            .expect("acquired lock present");
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let expected_id = crate::body::agent_identity::resolve_local(
            &server.identity_cfg,
            "claude",
            &cwd,
            &server.session_id,
        )
        .agent_id;
        assert_eq!(lock["holder_agent"].as_str(), Some(expected_id.as_str()));
        assert_eq!(
            lock["metadata"]["session_id"].as_str(),
            Some(server.session_id.as_str())
        );
    }

    #[test]
    fn test_issue_35_uninitialized_mcp_handshake_and_zero_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let absent_root = dir.path().join(".agent-body");
        let cfg_path = absent_root.join("config.toml");

        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        });
        let init_resp = handle_uninitialized_message(&init_req.to_string(), &cfg_path)
            .expect("initialize returns response");
        let init_v: Value = serde_json::from_str(&init_resp).expect("json");
        assert_eq!(init_v["result"]["serverInfo"]["name"], "agent-body");

        let notif = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        assert!(handle_uninitialized_message(&notif.to_string(), &cfg_path).is_none());

        let ping_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "ping"
        });
        let ping_resp =
            handle_uninitialized_message(&ping_req.to_string(), &cfg_path).expect("ping resp");
        let ping_v: Value = serde_json::from_str(&ping_resp).expect("json");
        assert!(ping_v["result"].is_object());

        let list_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/list"
        });
        let list_resp = handle_uninitialized_message(&list_req.to_string(), &cfg_path)
            .expect("tools/list resp");
        let list_v: Value = serde_json::from_str(&list_resp).expect("json");
        assert_eq!(list_v["result"]["tools"], serde_json::json!([]));

        let call_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "body_state", "arguments": {} }
        });
        let call_resp = handle_uninitialized_message(&call_req.to_string(), &cfg_path)
            .expect("tools/call resp");
        let call_v: Value = serde_json::from_str(&call_resp).expect("json");
        assert_eq!(call_v["result"]["isError"], true);
        let msg = call_v["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("");
        assert!(msg.contains("agent-body init"), "{}", msg);

        assert!(
            !absent_root.exists(),
            "uninitialized MCP server must not create ~/.agent-body"
        );
    }

    #[test]
    fn test_mcp_body_hook_pre_allows_own_session_lock() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::with_profile(storage, crate::config::McpToolProfile::Core);
        let _guard = crate::body::agent_identity::enter(crate::body::agent_identity::AgentIdentity {
            agent_id: "agt-1111222233334444".to_string(),
            principal: String::new(),
            client: "mcp".to_string(),
            session_id: "mcp-1111222233334444".to_string(),
        });

        let acq_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": {
                "name": "body_state",
                "arguments": {
                    "action": "locks",
                    "lock_action": "acquire",
                    "resource_type": "directory",
                    "resource_id": "/tmp/ab-own-lock-test"
                }
            }
        });
        let acq_resp = server.handle_message(&acq_req.to_string()).expect("acquire");
        let acq_v: Value = serde_json::from_str(&acq_resp).expect("json");
        assert_eq!(acq_v["result"]["isError"], false, "{}", acq_resp);

        let pre_own_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 202,
            "method": "tools/call",
            "params": {
                "name": "body_hook_pre",
                "arguments": {
                    "tool_name": "Write",
                    "args": { "file_path": "/tmp/ab-own-lock-test/main.rs" }
                }
            }
        });
        let pre_own_resp = server.handle_message(&pre_own_req.to_string()).expect("pre own");
        let pre_own_v: Value = serde_json::from_str(&pre_own_resp).expect("json");
        assert_eq!(pre_own_v["result"]["isError"], false, "{}", pre_own_resp);
        let pre_own_body: Value = serde_json::from_str(
            pre_own_v["result"]["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("pre body");
        assert_eq!(pre_own_body["allowed"], true, "own session lock must not self-block: {}", pre_own_body);

        // Foreign holder lock must still block
        let pre_foreign_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 203,
            "method": "tools/call",
            "params": {
                "name": "body_hook_pre",
                "arguments": {
                    "tool_name": "Write",
                    "holder_agent": "other-external-agent",
                    "session_id": "other-session",
                    "args": { "file_path": "/tmp/ab-own-lock-test/main.rs" }
                }
            }
        });
        let pre_foreign_resp = server.handle_message(&pre_foreign_req.to_string()).expect("pre foreign");
        let pre_foreign_v: Value = serde_json::from_str(&pre_foreign_resp).expect("json");
        let pre_foreign_body: Value = serde_json::from_str(
            pre_foreign_v["result"]["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("pre foreign body");
        assert_eq!(pre_foreign_body["allowed"], false, "foreign agent must be blocked: {}", pre_foreign_body);
    }

    #[test]
    fn test_mcp_body_hook_pre_rejects_missing_or_invalid_required_args() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let registry = McpToolRegistry::with_profile(storage, crate::config::McpToolProfile::Full);

        for (label, payload) in [
            ("missing_both", serde_json::json!({})),
            ("empty_tool_name", serde_json::json!({"tool_name": "   ", "args": {}})),
            ("missing_args", serde_json::json!({"tool_name": "run_command"})),
            ("non_object_args", serde_json::json!({"tool_name": "run_command", "args": "ls"})),
        ] {
            let err = registry
                .call_tool("body_hook_pre", payload)
                .expect_err(&format!("{} must be rejected", label));
            assert!(
                err.to_string().contains("body_hook_pre 缺少必填参数或参数非法"),
                "unexpected error for {}: {}",
                label,
                err
            );
        }
    }

    #[test]
    fn test_body_memory_audit_rejects_fast_weight_and_sleep_together() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let registry = McpToolRegistry::with_profile(storage, crate::config::McpToolProfile::Full);
        let err = registry
            .call_tool(
                "body_memory_audit",
                serde_json::json!({
                    "fast_weight_action": "status",
                    "sleep_action": "status"
                }),
            )
            .expect_err("must reject fast_weight_action + sleep_action together");
        assert!(
            err.to_string().contains("互斥"),
            "unexpected conflict error: {}",
            err
        );
    }

    #[test]
    fn test_mcp_rejects_invalid_jsonrpc_version() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::with_profile(storage, crate::config::McpToolProfile::Full);
        let resp_str = server
            .handle_message(r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#)
            .expect("response");
        let resp: Value = serde_json::from_str(&resp_str).expect("valid json");
        assert_eq!(resp["error"]["code"], -32600);
    }

    #[test]
    fn test_mcp_notifications_initialized_respects_id() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let server = McpServer::with_profile(storage, crate::config::McpToolProfile::Full);
        // Notification without id -> no response
        assert!(server
            .handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        // Request carrying an id -> empty {} result response
        let resp_str = server
            .handle_message(r#"{"jsonrpc":"2.0","id":42,"method":"notifications/initialized"}"#)
            .expect("must reply when id is present");
        let resp: Value = serde_json::from_str(&resp_str).expect("valid json");
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["result"], serde_json::json!({}));
    }

    #[test]
    fn test_mcp_tools_list_defer_loading_param() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let core_server = McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Core);
        let ops_server = McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Ops);
        let full_server = McpServer::with_profile(storage, crate::config::McpToolProfile::Full);

        let core_raw = core_server
            .handle_message(r#"{"jsonrpc":"2.0","id":100,"method":"tools/list"}"#)
            .expect("core tools/list");
        let core_val: Value = serde_json::from_str(&core_raw).expect("parse core");
        let core_tools = core_val["result"]["tools"].as_array().expect("core tools");
        assert_eq!(core_tools.len(), 10);
        assert!(core_tools.iter().all(|t| t.get("defer_loading").is_none()));

        let full_raw = full_server
            .handle_message(r#"{"jsonrpc":"2.0","id":101,"method":"tools/list"}"#)
            .expect("full tools/list");
        let full_val: Value = serde_json::from_str(&full_raw).expect("parse full");
        let full_tools = full_val["result"]["tools"].as_array().expect("full tools");
        assert_eq!(full_tools.len(), 47);
        assert_eq!(
            full_tools
                .iter()
                .filter(|t| t.get("defer_loading") == Some(&Value::Bool(true)))
                .count(),
            38
        );
        let body_state = full_tools
            .iter()
            .find(|t| t.get("name").and_then(|n| n.as_str()) == Some("body_state"))
            .expect("body_state present in full");
        assert_eq!(body_state.get("defer_loading"), Some(&Value::Bool(true)));

        let full_plain_raw = full_server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":102,"method":"tools/list","params":{"defer_loading":false}}"#,
            )
            .expect("full plain tools/list");
        let full_plain_val: Value = serde_json::from_str(&full_plain_raw).expect("parse full plain");
        let full_plain_tools = full_plain_val["result"]["tools"].as_array().expect("tools");
        assert_eq!(full_plain_tools.len(), 47);
        assert!(full_plain_tools.iter().all(|t| t.get("defer_loading").is_none()));

        let ops_defer_raw = ops_server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":103,"method":"tools/list","params":{"defer_loading":true}}"#,
            )
            .expect("ops defer tools/list");
        let ops_defer_val: Value = serde_json::from_str(&ops_defer_raw).expect("parse ops");
        let ops_tools = ops_defer_val["result"]["tools"].as_array().expect("ops tools");
        assert_eq!(ops_tools.len(), 23);
        assert_eq!(
            ops_tools
                .iter()
                .filter(|t| t.get("defer_loading") == Some(&Value::Bool(true)))
                .count(),
            14
        );

        let ops_default_raw = ops_server
            .handle_message(r#"{"jsonrpc":"2.0","id":104,"method":"tools/list"}"#)
            .expect("ops default tools/list");
        let ops_default_val: Value = serde_json::from_str(&ops_default_raw).expect("parse ops default");
        let ops_default_tools = ops_default_val["result"]["tools"].as_array().expect("ops default tools");
        assert_eq!(ops_default_tools.len(), 23);
        assert_eq!(
            ops_default_tools
                .iter()
                .filter(|t| t.get("defer_loading") == Some(&Value::Bool(true)))
                .count(),
            14
        );
    }

    #[test]
    fn test_domain_tools_dispatch_and_body_state_deprecation_meta() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let core_server =
            McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Core);
        let dev_server =
            McpServer::with_profile(storage.clone(), crate::config::McpToolProfile::Dev);
        let full_server = McpServer::with_profile(storage, crate::config::McpToolProfile::Full);

        // 1. Direct calls to all 4 domain tools succeed
        for (idx, (tool, args)) in [
            ("body_handoff", serde_json::json!({"action": "locks", "lock_action": "list"})),
            ("body_governance", serde_json::json!({"action": "memory_quality", "limit": 5})),
            ("body_fact_write", serde_json::json!({"action": "fact_nodes_list", "limit": 5})),
            ("body_ops_state", serde_json::json!({"action": "manifest"})),
        ]
        .into_iter()
        .enumerate()
        {
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 500 + idx,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            let raw = full_server.handle_message(&req.to_string()).expect("resp");
            let val: Value = serde_json::from_str(&raw).expect("json");
            assert_eq!(val["result"]["isError"], false, "{tool} failed: {val}");
            assert!(val["result"].get("_meta").is_none(), "{tool} must not emit deprecation _meta");
        }

        // 2. Wrong-domain action fails cleanly with owner hint
        let wrong_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 510,
            "method": "tools/call",
            "params": { "name": "body_handoff", "arguments": { "action": "manifest" } }
        });
        let wrong_raw = dev_server.handle_message(&wrong_req.to_string()).expect("wrong resp");
        let wrong_val: Value = serde_json::from_str(&wrong_raw).expect("wrong json");
        assert_eq!(wrong_val["result"]["isError"], true);
        let wrong_txt = wrong_val["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            wrong_txt.contains("body_ops_state"),
            "expected owner hint 'body_ops_state', got: {wrong_txt}"
        );

        // 3. Legacy body_state under Dev/Full succeeds with _meta deprecation hint
        let dep_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 511,
            "method": "tools/call",
            "params": { "name": "body_state", "arguments": { "action": "manifest" } }
        });
        for srv in [&dev_server, &full_server] {
            let dep_raw = srv.handle_message(&dep_req.to_string()).expect("dep resp");
            let dep_val: Value = serde_json::from_str(&dep_raw).expect("dep json");
            assert_eq!(dep_val["result"]["isError"], false);
            assert_eq!(dep_val["result"]["_meta"]["deprecated"], true);
            assert_eq!(dep_val["result"]["_meta"]["replacement_tool"], "body_ops_state");
            assert_eq!(dep_val["result"]["_meta"]["removal_target"], "v1.7.0");
        }

        // 4. Core body_state stays frozen with no deprecation _meta
        let core_raw = core_server.handle_message(&dep_req.to_string()).expect("core resp");
        let core_val: Value = serde_json::from_str(&core_raw).expect("core json");
        assert_eq!(core_val["result"]["isError"], false);
        assert!(core_val["result"].get("_meta").is_none());
    }

    #[test]
    fn test_domain_tools_require_string_action_and_jsonrpc_id_validation() {
        let storage = Storage::open_in_memory().expect("in-memory");
        let srv = McpServer::with_profile(storage, crate::config::McpToolProfile::Dev);

        // Missing or non-string action on domain tools must fail closed
        for args in [
            serde_json::json!({}),
            serde_json::json!({"action": 12345}),
            serde_json::json!({"action": ""}),
        ] {
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 601,
                "method": "tools/call",
                "params": { "name": "body_handoff", "arguments": args }
            });
            let raw = srv.handle_message(&req.to_string()).expect("resp");
            let val: Value = serde_json::from_str(&raw).expect("json");
            assert_eq!(val["result"]["isError"], true, "expected error for {args}: {val}");
        }

        // Non-string/non-number/non-null JSON-RPC id must return -32600 with id: null
        for bad_id in [serde_json::json!({}), serde_json::json!([1]), serde_json::json!(true)] {
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": bad_id,
                "method": "tools/list",
                "params": {}
            });
            let raw = srv.handle_message(&req.to_string()).expect("resp");
            let val: Value = serde_json::from_str(&raw).expect("json");
            assert_eq!(val["error"]["code"], -32600, "expected -32600 for id={bad_id}: {val}");
            assert!(val["id"].is_null(), "expected id: null for bad id={bad_id}: {val}");
        }

        // memory_search with explicit tenant_scope on SQLite must fail closed
        let ms_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 602,
            "method": "tools/call",
            "params": { "name": "body_memory_search", "arguments": { "query": "test", "tenant_scope": "tenant_a" } }
        });
        let ms_raw = srv.handle_message(&ms_req.to_string()).expect("ms resp");
        let ms_val: Value = serde_json::from_str(&ms_raw).expect("ms json");
        assert_eq!(ms_val["result"]["isError"], true, "expected fail-closed error: {ms_val}");
        let ms_txt = ms_val["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(ms_txt.contains("pg_tx"), "expected pg_tx message, got: {ms_txt}");
    }
}
