//! 原生 Hook 响应渲染器（从 `bridge_clients.rs` 拆分 · RFC 24 / v1.4 B1）
//!
//! 将内部 canonical 判定结果精准转换回 AGY / Claude Code / Cursor / Codex / Hermes 原生协议。

use serde_json::{json, Map, Value};

use crate::hooks::bridge_clients::{extract_str, BridgeClient};
use crate::hooks::prescription::pop_rx_cache;

/// 将内部 canonical 响应渲染为各客户端原生协议格式
pub fn render_outgoing_response(
    client: BridgeClient,
    event: &str,
    canonical: &Value,
    normalized_payload: &Value,
    raw_payload: &Value,
) -> Value {
    // AGY 协议约束（见 docs/manual/09-hooks-integration.md 与 src/hooks/client_templates.rs:424）：
    // AGY `PreToolUse` / `PostToolUse` 仅支持 `decision`/`overwrite`/`reason` 或 `{}`，
    // 不消费 `additionalContext`；`rx_cache` 统一保留为 `deferred_inject`，
    // 由紧随其后的 `PreInvocation`（src/hooks/bridge_lifecycle.rs:169）弹出并通过 `injectSteps` 注入。
    // 若此处提前 `pop_rx_cache`，会导致 AGY 提示被静默吞噬。
    if client == BridgeClient::Agy {
        return canonical.clone();
    }

    let ev = event.trim().to_ascii_lowercase();
    let popped_hint = if matches!(ev.as_str(), "pre_tool" | "post_tool") {
        pop_rx_cache(normalized_payload)
    } else {
        None
    };

    match client {
        BridgeClient::Agy => canonical.clone(),
        BridgeClient::Claude => render_claude_response(&ev, canonical, raw_payload, popped_hint),
        BridgeClient::Cursor => render_cursor_response(&ev, canonical, popped_hint),
        BridgeClient::Codex | BridgeClient::Hermes => {
            render_codex_hermes_response(&ev, canonical, popped_hint)
        }
    }
}

fn adapt_claude_tool_hint(text: &str) -> String {
    text.replace("read_file(StartLine, EndLine)", "Read(file_path, offset, limit)")
        .replace("StartLine/EndLine (<=200 行)", "offset/limit (<=200 行)")
        .replace("StartLine/EndLine", "offset/limit")
        .replace("`read_file`", "`Read`")
        .replace("read_file(", "Read(")
}

fn adapt_cursor_tool_hint(text: &str) -> String {
    text.replace("read_file(StartLine, EndLine)", "read_file(指定起止行范围)")
        .replace("StartLine/EndLine (<=200 行)", "指定起止行范围 (<=200 行)")
        .replace("StartLine/EndLine", "指定起止行范围")
}

fn render_claude_response(
    ev: &str,
    canonical: &Value,
    raw_payload: &Value,
    popped_hint: Option<String>,
) -> Value {
    match ev {
        "session_start" => {
            let Some(msg) = extract_inject_text(canonical) else {
                return json!({});
            };
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "SessionStart",
                    "additionalContext": msg,
                }
            })
        }
        "pre_invocation" | "user_prompt" | "user_prompt_submit" => {
            let Some(msg) = extract_inject_text(canonical) else {
                return json!({});
            };
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "UserPromptSubmit",
                    "additionalContext": msg,
                }
            })
        }
        "pre_tool" => {
            let decision = canonical
                .get("decision")
                .and_then(|v| v.as_str())
                .unwrap_or("allow");
            if matches!(decision, "deny" | "ask") {
                let reason = adapt_claude_tool_hint(
                    canonical
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Blocked by Agent Body pre-hook"),
                );
                return json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": decision,
                        "permissionDecisionReason": reason,
                    }
                });
            }

            let updated_input = canonical
                .get("overwrite")
                .filter(|v| v.is_object())
                .map(|ow| build_claude_updated_input(raw_payload, ow));

            if updated_input.is_none() && popped_hint.is_none() {
                return json!({});
            }

            let mut hook_out = Map::new();
            hook_out.insert("hookEventName".to_string(), json!("PreToolUse"));
            hook_out.insert("permissionDecision".to_string(), json!("allow"));
            if let Some(ui) = updated_input {
                hook_out.insert("updatedInput".to_string(), ui);
            }
            if let Some(hint) = popped_hint {
                hook_out.insert(
                    "additionalContext".to_string(),
                    json!(adapt_claude_tool_hint(&hint)),
                );
            }
            json!({ "hookSpecificOutput": Value::Object(hook_out) })
        }
        "post_tool" => {
            let Some(hint) = popped_hint else {
                return json!({});
            };
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PostToolUse",
                    "additionalContext": adapt_claude_tool_hint(&hint),
                }
            })
        }
        "stop" => {
            let (is_block, reason, combined_note) = extract_stop_messages(canonical);
            if is_block {
                json!({
                    "decision": "block",
                    "reason": reason.unwrap_or_else(|| "VerifyGate blocked stop".to_string()),
                })
            } else if let Some(note) = combined_note {
                json!({ "systemMessage": note })
            } else {
                json!({})
            }
        }
        "session_end" => {
            if let Some(msg) = extract_inject_text(canonical) {
                json!({ "systemMessage": msg })
            } else {
                json!({})
            }
        }
        _ => json!({}),
    }
}

fn render_cursor_response(
    ev: &str,
    canonical: &Value,
    popped_hint: Option<String>,
) -> Value {
    match ev {
        "pre_tool" => {
            let decision = canonical
                .get("decision")
                .and_then(|v| v.as_str())
                .unwrap_or("allow");
            if matches!(decision, "deny" | "ask") {
                let reason = adapt_cursor_tool_hint(
                    canonical
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Blocked by Agent Body pre-hook"),
                );
                return json!({
                    "permission": decision,
                    "userMessage": reason,
                    "agentMessage": reason,
                });
            }

            let mut notes = Vec::new();
            if let Some(ow) = canonical.get("overwrite").and_then(|v| v.as_object()) {
                if let (Some(s), Some(e)) = (
                    ow.get("StartLine").and_then(|v| v.as_u64()),
                    ow.get("EndLine").and_then(|v| v.as_u64()),
                ) {
                    notes.push(format!(
                        "[agent-body 切片建议] 大文件建议先读取 L{}~{} 避免上下文膨胀。",
                        s, e
                    ));
                } else if let Some(cmd) = ow
                    .get("CommandLine")
                    .or_else(|| ow.get("command"))
                    .or_else(|| ow.get("cmd"))
                    .and_then(|v| v.as_str())
                {
                    notes.push(format!("[agent-body 命令蒸馏建议] 建议执行: {}", cmd));
                }
            }
            if let Some(hint) = popped_hint {
                notes.push(adapt_cursor_tool_hint(&hint));
            }
            if notes.is_empty() {
                json!({ "permission": "allow" })
            } else {
                json!({
                    "permission": "allow",
                    "agentMessage": notes.join("\n\n"),
                })
            }
        }
        "post_tool" => {
            if let Some(hint) = popped_hint {
                json!({ "agentMessage": hint })
            } else {
                json!({})
            }
        }
        "session_start" | "pre_invocation" | "user_prompt" | "user_prompt_submit" => {
            if let Some(msg) = extract_inject_text(canonical) {
                json!({ "agentMessage": msg })
            } else {
                json!({})
            }
        }
        "stop" => {
            let (is_block, reason, combined_note) = extract_stop_messages(canonical);
            if is_block {
                let msg = reason.unwrap_or_else(|| "VerifyGate blocked stop".to_string());
                json!({
                    "decision": "block",
                    "reason": msg,
                    "followup_message": msg,
                    "agent_message": msg,
                })
            } else if let Some(note) = combined_note {
                json!({ "agent_message": note })
            } else {
                json!({})
            }
        }
        "session_end" => {
            if let Some(msg) = extract_inject_text(canonical) {
                json!({ "agent_message": msg })
            } else {
                json!({})
            }
        }
        _ => json!({}),
    }
}

fn render_codex_hermes_response(
    ev: &str,
    canonical: &Value,
    popped_hint: Option<String>,
) -> Value {
    match ev {
        "pre_tool" => {
            let mut out = canonical.clone();
            if let Some(hint) = popped_hint {
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("additional_context".to_string(), json!(hint));
                }
            }
            out
        }
        "post_tool" => {
            if let Some(hint) = popped_hint {
                json!({
                    "status": "ok",
                    "additional_context": hint,
                })
            } else {
                json!({ "status": "ok" })
            }
        }
        "session_start" | "pre_invocation" | "user_prompt" | "user_prompt_submit" => {
            if let Some(msg) = extract_inject_text(canonical) {
                json!({ "additional_context": msg })
            } else {
                json!({})
            }
        }
        "stop" => {
            let (is_block, reason, combined_note) = extract_stop_messages(canonical);
            if is_block {
                json!({
                    "decision": "block",
                    "reason": reason.unwrap_or_else(|| "VerifyGate blocked stop".to_string()),
                })
            } else if let Some(note) = combined_note {
                json!({ "systemMessage": note })
            } else {
                json!({})
            }
        }
        "session_end" => {
            if let Some(msg) = extract_inject_text(canonical) {
                json!({ "systemMessage": msg })
            } else {
                json!({})
            }
        }
        _ => json!({}),
    }
}

fn build_claude_updated_input(raw_payload: &Value, overwrite: &Value) -> Value {
    let mut updated = raw_payload
        .get("tool_input")
        .or_else(|| raw_payload.get("toolInput"))
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();

    let raw_tool = extract_str(raw_payload, &["tool_name", "toolName"]).unwrap_or_default();
    let is_claude_read = raw_tool.eq_ignore_ascii_case("read")
        || updated.contains_key("file_path");

    if let Some(ow_obj) = overwrite.as_object() {
        if is_claude_read {
            if let (Some(start), Some(end)) = (
                ow_obj.get("StartLine").and_then(|v| v.as_u64()),
                ow_obj.get("EndLine").and_then(|v| v.as_u64()),
            ) {
                let limit = end.saturating_sub(start).saturating_add(1).max(1);
                updated.insert("offset".to_string(), json!(start));
                updated.insert("limit".to_string(), json!(limit));
            }
        }
        if let Some(cmd) = ow_obj
            .get("CommandLine")
            .or_else(|| ow_obj.get("command"))
            .or_else(|| ow_obj.get("cmd"))
            .and_then(|v| v.as_str())
        {
            updated.insert("command".to_string(), json!(cmd));
        }
        for (k, v) in ow_obj {
            if is_claude_read && matches!(k.as_str(), "StartLine" | "EndLine") {
                continue;
            }
            if matches!(k.as_str(), "CommandLine" | "cmd") {
                continue;
            }
            updated.insert(k.clone(), v.clone());
        }
    }

    Value::Object(updated)
}

fn extract_stop_messages(canonical: &Value) -> (bool, Option<String>, Option<String>) {
    let is_block = canonical.get("decision").and_then(Value::as_str) == Some("block");
    let reason = canonical
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut notes: Vec<String> = Vec::new();
    let direct_note = canonical
        .get("systemMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| if !is_block { reason.clone() } else { None });
    if let Some(n) = direct_note {
        notes.push(n);
    }
    if let Some(injected) = extract_inject_text(canonical) {
        if !notes.iter().any(|existing| existing == &injected) {
            notes.push(injected);
        }
    }
    let combined_note = if notes.is_empty() {
        None
    } else {
        Some(notes.join("\n\n"))
    };
    (is_block, reason, combined_note)
}

fn extract_inject_text(canonical: &Value) -> Option<String> {
    canonical
        .get("injectSteps")
        .and_then(|s| s.as_array())
        .and_then(|arr| arr.first())
        .and_then(|step| step.get("systemMessage"))
        .and_then(|sm| sm.get("systemMessage"))
        .and_then(|txt| txt.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::prescription::push_rx_hint;

    #[test]
    fn agy_pre_and_post_tool_preserve_rx_cache_for_deferred_pre_invocation() {
        let conv = format!("agy-deferred-{}", uuid::Uuid::new_v4().simple());
        assert!(push_rx_hint(&conv, "[agent-body 预算护栏] 已使用 82% 预算"));

        let canonical_allow = json!({ "decision": "allow" });
        let norm = json!({ "conversationId": conv });
        let pre_out = render_outgoing_response(
            BridgeClient::Agy,
            "pre_tool",
            &canonical_allow,
            &norm,
            &json!({}),
        );
        assert_eq!(pre_out, canonical_allow);

        let post_out = render_outgoing_response(
            BridgeClient::Agy,
            "post_tool",
            &json!({}),
            &norm,
            &json!({}),
        );
        assert_eq!(post_out, json!({}));

        // Hint must still be present for PreInvocation to consume via injectSteps
        let popped = pop_rx_cache(&norm);
        assert!(popped.as_deref().is_some_and(|s| s.contains("预算护栏")));
    }

    #[test]
    fn stop_hook_renders_native_schemas_for_all_clients() {
        let strict_block = json!({
            "decision": "block",
            "reason": "[agent-body 验证门禁] 存在未验证改动 src/lib.rs",
        });
        let warn_and_residue = json!({
            "decision": "allow",
            "reason": "[agent-body 验证门禁] 建议运行 cargo test",
            "systemMessage": "[agent-body 验证门禁] 建议运行 cargo test",
            "injectSteps": [{
                "systemMessage": { "systemMessage": "[agent-body 临时残留] 检测到未清理目录" }
            }]
        });
        let residue_only = json!({
            "injectSteps": [{
                "systemMessage": { "systemMessage": "[agent-body 临时残留] 检测到未清理目录" }
            }]
        });
        let clean = json!({});

        for client in [
            BridgeClient::Agy,
            BridgeClient::Claude,
            BridgeClient::Cursor,
            BridgeClient::Codex,
            BridgeClient::Hermes,
        ] {
            let blocked = render_outgoing_response(client, "stop", &strict_block, &json!({}), &json!({}));
            assert_eq!(blocked["decision"], "block", "client={client:?}");
            assert!(
                blocked["reason"].as_str().is_some_and(|s| s.contains("验证门禁")),
                "client={client:?}"
            );
            if client == BridgeClient::Cursor {
                assert!(blocked["followup_message"].as_str().is_some_and(|s| s.contains("验证门禁")));
                assert!(blocked["agent_message"].as_str().is_some_and(|s| s.contains("验证门禁")));
            }

            let warned = render_outgoing_response(client, "stop", &warn_and_residue, &json!({}), &json!({}));
            match client {
                BridgeClient::Agy => {
                    assert_eq!(warned, warn_and_residue);
                }
                BridgeClient::Cursor => {
                    let msg = warned["agent_message"].as_str().expect("cursor agent_message");
                    assert!(msg.contains("验证门禁"));
                    assert!(msg.contains("临时残留"));
                }
                BridgeClient::Claude | BridgeClient::Codex | BridgeClient::Hermes => {
                    let msg = warned["systemMessage"].as_str().expect("systemMessage");
                    assert!(msg.contains("验证门禁"));
                    assert!(msg.contains("临时残留"));
                }
            }

            let res_out = render_outgoing_response(client, "stop", &residue_only, &json!({}), &json!({}));
            match client {
                BridgeClient::Agy => assert_eq!(res_out, residue_only),
                BridgeClient::Cursor => {
                    assert!(res_out["agent_message"].as_str().is_some_and(|s| s.contains("临时残留")));
                }
                BridgeClient::Claude | BridgeClient::Codex | BridgeClient::Hermes => {
                    assert!(res_out["systemMessage"].as_str().is_some_and(|s| s.contains("临时残留")));
                }
            }

            let empty = render_outgoing_response(client, "stop", &clean, &json!({}), &json!({}));
            assert_eq!(empty, json!({}), "client={client:?}");
        }
    }
}
