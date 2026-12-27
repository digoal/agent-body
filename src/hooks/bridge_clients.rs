//! 多客户端原生 Hook 协议双向适配层 (`BridgeClient`)
//!
//! 将 Claude Code / Cursor / Codex / Hermes / Antigravity 的异构 Hook stdin JSON
//! 归一化为统一内部 AGY canonical 负载，并将判定结果、参数覆写（如 Claude `Read`
//! 的 `offset`/`limit`、`Bash` `distill` 改写）以及即时提示（骨架导览、水位升档、
//! AOPCC 自愈处方）精准转换回各客户端原生协议。

use std::str::FromStr;

use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

/// 支持原生 Hook 协议适配的 Agent 客户端类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeClient {
    Agy,
    Claude,
    Cursor,
    Codex,
    Hermes,
}

impl FromStr for BridgeClient {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "agy" | "antigravity" => Ok(Self::Agy),
            "claude" | "claude-code" | "claudecode" => Ok(Self::Claude),
            "cursor" => Ok(Self::Cursor),
            "codex" | "openai-codex" => Ok(Self::Codex),
            "hermes" | "hermes-agent" => Ok(Self::Hermes),
            other => bail!(
                "不支持的 Hook bridge 客户端 `{}`。支持: agy, claude, cursor, codex, hermes",
                other
            ),
        }
    }
}

impl BridgeClient {
    /// 返回规范化客户端短名称
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Codex => "codex",
            Self::Hermes => "hermes",
        }
    }

    /// 返回该客户端对应的声明式物理拦截能力画像
    pub fn capability_profile(&self) -> crate::hooks::bus::ClientCapabilityProfile {
        crate::hooks::bus::ClientCapabilityProfile::for_bridge_client(*self)
    }
}

/// Phase 85：解析调用方 `AgentIdentity` 并以 `agentIdentity` 键注入 canonical payload（仅内部传递，不改变对外协议）。
/// 工作区取 payload `cwd`，会话取 `conversationId`；零 DB、零 IO（`body_id` 进程内缓存）。
pub fn attach_agent_identity(
    cfg: &crate::config::Config,
    client: BridgeClient,
    mut payload: Value,
) -> Value {
    let cwd = payload.get("cwd").and_then(|v| v.as_str()).unwrap_or("");
    let sid = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let id = crate::body::agent_identity::resolve_local(&cfg.identity, client.as_str(), cwd, sid);
    if let (Some(obj), Ok(v)) = (payload.as_object_mut(), serde_json::to_value(&id)) {
        obj.insert("agentIdentity".to_string(), v);
    }
    payload
}

/// 从 canonical payload 取回身份；缺失视为匿名
pub fn payload_agent_identity(payload: &Value) -> crate::body::AgentIdentity {
    payload
        .get("agentIdentity")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_else(crate::body::AgentIdentity::anonymous)
}

/// 将任意支持客户端的 Hook stdin JSON 归一化为内部 canonical 结构
pub fn normalize_incoming_payload(client: BridgeClient, event: &str, raw: &Value) -> Value {
    if client == BridgeClient::Agy
        && (raw.get("toolCall").is_some()
            || (raw.get("tool_name").is_none()
                && raw.get("toolName").is_none()
                && raw.get("tool_response").is_none()
                && raw.get("toolResponse").is_none()
                && raw.get("toolResult").is_none()))
    {
        let mut out = raw.clone();
        if let Some(tc) = out.get_mut("toolCall").and_then(|v| v.as_object_mut()) {
            let existing_name = tc
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let resolved_tool = existing_name
                .or_else(|| {
                    ["toolName", "tool_name", "name"].iter().find_map(|k| {
                        tc.get(*k)
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                    })
                })
                .or_else(|| extract_str(raw, &["tool_name", "toolName", "name"]));
            if let Some(raw_tool) = resolved_tool {
                tc.insert("name".to_string(), Value::String(map_tool_name(&raw_tool)));
            }
            if tc.get("args").is_none() {
                if let Some(arguments) = tc.get("arguments").cloned() {
                    let parsed = match arguments {
                        Value::String(ref s) => serde_json::from_str::<Value>(s).unwrap_or(arguments),
                        other => other,
                    };
                    tc.insert("args".to_string(), parsed);
                }
            }
        }
        return out;
    }

    let ev = event.trim().to_ascii_lowercase();
    let mut out = Map::new();

    if let Some(conv_id) = extract_str(
        raw,
        &["conversationId", "conversation_id", "session_id", "thread_id", "thread-id"],
    ) {
        out.insert("conversationId".to_string(), Value::String(conv_id));
    }
    if let Some(tp) = extract_str(raw, &["transcriptPath", "transcript_path"]) {
        out.insert("transcriptPath".to_string(), Value::String(tp));
    }
    if let Some(cwd) = extract_cwd(raw) {
        out.insert("cwd".to_string(), Value::String(cwd));
    }
    if let Some(agent_id) = extract_str(raw, &["agentId", "agent_id", "subagentId", "subagent_id"]) {
        out.insert("agentId".to_string(), Value::String(agent_id));
    }
    if let Some(agent_type) = extract_str(raw, &["agentType", "agent_type", "subagentType", "subagent_type"]) {
        out.insert("agentType".to_string(), Value::String(agent_type));
    }
    if let Some(session_source) = extract_str(raw, &["sessionSource", "session_source", "source"]) {
        out.insert("sessionSource".to_string(), Value::String(session_source));
    }
    if let Some(step) = raw
        .get("stepIdx")
        .or_else(|| raw.get("step_idx"))
        .and_then(|v| v.as_u64())
    {
        out.insert("stepIdx".to_string(), json!(step));
    }

    match client {
        BridgeClient::Agy | BridgeClient::Claude => {
            normalize_claude_fields(&ev, raw, &mut out);
        }
        BridgeClient::Cursor => normalize_cursor_fields(&ev, raw, &mut out),
        BridgeClient::Codex | BridgeClient::Hermes => {
            normalize_codex_or_hermes_fields(raw, &mut out);
        }
    }

    Value::Object(out)
}

fn normalize_claude_fields(ev: &str, raw: &Value, out: &mut Map<String, Value>) {
    let raw_tool = extract_str(raw, &["tool_name", "toolName"]).unwrap_or_default();
    let mapped_tool = map_tool_name(&raw_tool);
    let args = extract_args_value(raw, &["tool_input", "toolInput"]);

    if !mapped_tool.is_empty() {
        out.insert(
            "toolCall".to_string(),
            json!({
                "name": mapped_tool,
                "args": args,
            }),
        );
    }

    if let Some(resp) = raw
        .get("tool_response")
        .or_else(|| raw.get("toolResponse"))
        .or_else(|| raw.get("toolResult"))
    {
        if let Some(obj) = resp.as_object() {
            let is_err = obj.get("is_error").and_then(|v| v.as_bool()) == Some(true);
            let interrupted = obj.get("interrupted").and_then(|v| v.as_bool()) == Some(true);
            let explicit_err_exit = obj
                .get("exitCode")
                .or_else(|| obj.get("exit_code"))
                .and_then(|v| v.as_i64())
                .is_some_and(|code| code != 0);
            let err_field = obj
                .get("error")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let stderr = obj
                .get("stderr")
                .or_else(|| obj.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let content = obj
                .get("content")
                .or_else(|| obj.get("output"))
                .or_else(|| obj.get("stdout"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if is_err || interrupted || explicit_err_exit || !err_field.is_empty() {
                let code = obj
                    .get("exitCode")
                    .or_else(|| obj.get("exit_code"))
                    .and_then(|v| v.as_i64())
                    .filter(|c| *c != 0)
                    .unwrap_or(1);
                out.insert(
                    "toolResult".to_string(),
                    json!({
                        "exitCode": code,
                        "stderr": if stderr.is_empty() { content } else { stderr },
                        "content": content,
                    }),
                );
            } else {
                out.insert("toolResult".to_string(), resp.clone());
            }
        } else {
            out.insert("toolResult".to_string(), resp.clone());
        }
    }
    copy_if_present(raw, out, "error");
    if let Some(last_msg) = extract_str(raw, &["last_assistant_message", "lastAssistantMessage"]) {
        out.insert("lastAssistantMessage".to_string(), Value::String(last_msg));
    }
    if ev == "session_end" {
        if let Some(reason) = extract_str(raw, &["reason", "terminationReason", "termination_reason"]) {
            out.insert("terminationReason".to_string(), json!(reason));
        }
    }

    if ev == "stop" {
        let stop_active = raw
            .get("stop_hook_active")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let reason = if stop_active {
            "STOP_HOOK_ACTIVE"
        } else {
            "NO_TOOL_CALL"
        };
        out.insert("terminationReason".to_string(), json!(reason));
    }
}

fn normalize_cursor_fields(ev: &str, raw: &Value, out: &mut Map<String, Value>) {
    let raw_tool = extract_str(raw, &["tool_name", "toolName"]).unwrap_or_else(|| {
        if raw.get("command").is_some() {
            "run_command".to_string()
        } else if (raw.get("file_path").is_some() || raw.get("path").is_some())
            && ev == "post_tool"
        {
            "edit_file".to_string()
        } else if raw.get("file_path").is_some() || raw.get("path").is_some() {
            "read_file".to_string()
        } else {
            String::new()
        }
    });
    let mapped_tool = map_tool_name(&raw_tool);

    let mut args = extract_args_value(raw, &["tool_input", "toolInput"]);
    if let Value::Object(ref mut args_map) = args {
        if args_map.is_empty() {
            for key in [
                "command",
                "CommandLine",
                "cmd",
                "file_path",
                "path",
                "Path",
                "StartLine",
                "EndLine",
                "offset",
                "limit",
                "SearchPath",
            ] {
                if let Some(val) = raw.get(key) {
                    args_map.insert(key.to_string(), val.clone());
                }
            }
        }
        ensure_path_from_file_path(args_map);
    }

    if !mapped_tool.is_empty() {
        out.insert(
            "toolCall".to_string(),
            json!({
                "name": mapped_tool,
                "args": args,
            }),
        );
    }

    copy_if_present(raw, out, "error");
    copy_if_present(raw, out, "toolResult");
    copy_if_present(raw, out, "result");

    if ev == "stop" {
        let has_conv = out
            .get("conversationId")
            .and_then(|v| v.as_str())
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if has_conv {
            out.insert("terminationReason".to_string(), json!("NO_TOOL_CALL"));
        }
    }
}

fn normalize_codex_or_hermes_fields(raw: &Value, out: &mut Map<String, Value>) {
    if let Some(tc) = raw.get("toolCall").and_then(|v| v.as_object()) {
        let raw_tool = tc.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let mapped = map_tool_name(raw_tool);
        let args = extract_args_value(&Value::Object(tc.clone()), &["args", "arguments"]);
        out.insert(
            "toolCall".to_string(),
            json!({
                "name": mapped,
                "args": args,
            }),
        );
    } else {
        let raw_tool = extract_str(raw, &["tool_name", "toolName", "name"]).unwrap_or_default();
        if !raw_tool.is_empty() {
            let mapped = map_tool_name(&raw_tool);
            let args = extract_args_value(raw, &["tool_input", "toolInput", "arguments", "args"]);
            out.insert(
                "toolCall".to_string(),
                json!({
                    "name": mapped,
                    "args": args,
                }),
            );
        }
    }

    if let Some(resp) = raw.get("tool_response") {
        out.insert("toolResult".to_string(), resp.clone());
    }
    copy_if_present(raw, out, "error");
    copy_if_present(raw, out, "toolResult");
    copy_if_present(raw, out, "result");
    copy_if_present(raw, out, "terminationReason");
}

pub use crate::hooks::connectors::native_render::render_outgoing_response;

pub(crate) fn map_tool_name(raw: &str) -> String {
    match raw.trim() {
        "Read" | "read" | "view_file" | "read_file" => "read_file".to_string(),
        "Write" | "write" | "write_file" | "write_to_file" => "write_file".to_string(),
        "Edit"
        | "MultiEdit"
        | "NotebookEdit"
        | "edit"
        | "edit_file"
        | "apply_patch"
        | "ApplyPatch"
        | "applyPatch"
        | "apply-patch"
        | "replace_file_content"
        | "multi_replace_file_content" => "edit_file".to_string(),
        "Bash" | "bash" | "exec" | "shell" | "run_command" => "run_command".to_string(),
        "Grep" | "grep" | "grep_search" => "grep_search".to_string(),
        "Glob" | "glob" | "find_by_name" => "find_by_name".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn extract_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_cwd(v: &Value) -> Option<String> {
    if let Some(s) = extract_str(v, &["cwd"]) {
        return Some(s);
    }
    v.get("workspace_roots")
        .and_then(|arr| arr.as_array())
        .and_then(|arr| arr.first())
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_args_value(raw: &Value, keys: &[&str]) -> Value {
    for k in keys {
        if let Some(val) = raw.get(*k) {
            if let Some(obj) = val.as_object() {
                let mut cloned = obj.clone();
                ensure_path_from_file_path(&mut cloned);
                return Value::Object(cloned);
            }
            if let Some(s) = val.as_str() {
                if s.trim().is_empty() {
                    return Value::Object(Map::new());
                }
                if let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(s) {
                    ensure_path_from_file_path(&mut obj);
                    return Value::Object(obj);
                }
                return Value::String(s.to_string());
            }
            if val.is_null() {
                return Value::Object(Map::new());
            }
            return val.clone();
        }
    }
    Value::Object(Map::new())
}

fn ensure_path_from_file_path(args: &mut Map<String, Value>) {
    if !args.contains_key("path") && !args.contains_key("Path") {
        for alias in ["file_path", "AbsolutePath", "TargetFile", "target_file"] {
            if let Some(fp) = args
                .get(alias)
                .and_then(|v| v.as_str())
                .map(str::to_string)
            {
                args.insert("path".to_string(), Value::String(fp));
                break;
            }
        }
    }
}

fn copy_if_present(raw: &Value, out: &mut Map<String, Value>, key: &str) {
    if let Some(val) = raw.get(key) {
        out.insert(key.to_string(), val.clone());
    }
}


#[cfg(test)]
#[path = "bridge_clients_tests.rs"]
mod tests;

#[cfg(test)]
mod apply_patch_mapping_tests {
    use super::map_tool_name;

    #[test]
    fn maps_apply_patch_variants_to_edit_file() {
        for raw in ["apply_patch", "ApplyPatch", "applyPatch", "apply-patch", " apply_patch "] {
            assert_eq!(map_tool_name(raw), "edit_file", "raw={raw}");
        }
        // Unknown tool casing remains untouched
        assert_eq!(map_tool_name("CustomTool"), "CustomTool");
    }
}
