//! 生命周期降级守卫与 Stop 会话自动接力逻辑（从 `hooks/bridge.rs` 拆分以控制单文件体量）。

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::hooks::bridge_clients::BridgeClient;

fn compact_storage_error(err: &anyhow::Error) -> String {
    let raw = err.to_string();
    let trimmed = raw.trim();
    let mut short: String = trimmed.chars().take(120).collect();
    if trimmed.chars().count() > 120 {
        short.push_str("...");
    }
    short
}

pub(crate) fn handle_pre_tool_storage_unavailable(payload: &Value, err: &anyhow::Error) -> Value {
    let err_note = compact_storage_error(err);
    eprintln!(
        "[HooksBridge][WARN] pre_tool 存储不可用，进入安全降级守卫: {}",
        err_note
    );
    let tc = payload.get("toolCall").cloned().unwrap_or_else(|| json!({}));
    let tname = tc.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = tc.get("args").cloned().unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return json!({"decision": "allow"});
    }
    let cwd = payload.get("cwd").and_then(|v| v.as_str());
    let lower = tname.trim().to_ascii_lowercase();

    if matches!(
        lower.as_str(),
        "write_file" | "edit_file" | "write" | "edit" | "multiedit"
    ) {
        let path = args
            .get("Path")
            .or_else(|| args.get("path"))
            .or_else(|| args.get("file_path"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let resolved_opt = cwd.and_then(|base| {
            let p = std::path::Path::new(path);
            if path.is_empty() || p.is_absolute() {
                None
            } else {
                Some(std::path::Path::new(base).join(p).to_string_lossy().to_string())
            }
        });
        if let Some(desc) = crate::hooks::shell_guard::check_critical_path(path).or_else(|| {
            resolved_opt
                .as_deref()
                .and_then(crate::hooks::shell_guard::check_critical_path)
        }) {
            return json!({
                "decision": "deny",
                "reason": format!(
                    "[agent-body 阻断] 系统关键路径 `{}`（{}；存储降级模式下仍执行强安全守卫）",
                    path, desc
                )
            });
        }
        if super::bridge::is_pre_tool_noise_path(path) {
            return json!({"decision": "allow"});
        }
        let target_label = if path.trim().is_empty() { "目标路径" } else { path };
        return json!({
            "decision": "ask",
            "reason": format!(
                "[agent-body 降级确认] 存储与协作锁引擎暂不可用（{}），无法校验 `{}` 是否被其他会话锁定；请人工确认安全后再继续修改。",
                err_note, target_label
            )
        });
    }

    if matches!(lower.as_str(), "run_command" | "bash" | "exec") {
        let cmd = args
            .get("CommandLine")
            .or_else(|| args.get("command"))
            .or_else(|| args.get("cmd"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if cmd.trim().is_empty() {
            return json!({"decision": "allow"});
        }
        let analysis = crate::hooks::shell_guard::analyze_shell_command(cmd, cwd);
        if let Some(reason) = analysis.destructive_reason {
            return json!({
                "decision": "deny",
                "reason": format!(
                    "[agent-body 阻断] 检测到高危破坏性命令（{}；存储降级模式下仍执行强安全守卫）",
                    reason
                )
            });
        }
        if let Some((hit, desc)) = analysis.critical_path_hits.first() {
            return json!({
                "decision": "deny",
                "reason": format!(
                    "[agent-body 阻断] Shell 命令触及高危路径 `{}`（{}；存储降级模式下仍执行强安全守卫）",
                    hit, desc
                )
            });
        }
        if analysis.requires_guard() {
            return json!({
                "decision": "ask",
                "reason": format!(
                    "[agent-body 降级确认] 存储与协作锁引擎暂不可用（{}），无法校验命令写入目标或端口协作锁；请人工确认后再执行。",
                    err_note
                )
            });
        }
    }

    json!({"decision": "allow"})
}

pub(crate) fn handle_session_start_storage_unavailable(err: &anyhow::Error) -> Value {
    let err_note = compact_storage_error(err);
    eprintln!(
        "[HooksBridge][WARN] session_start 存储暂不可用，输出降级提醒: {}",
        err_note
    );
    json!({
        "injectSteps": [{
            "systemMessage": {
                "systemMessage": format!(
                    "[agent-body 降级告警] 本体存储/协作锁引擎暂不可用（{}）；文件写入与危险命令将进入人工确认或安全阻断，请先检查 `~/.agent-body/body.db` 状态或执行 `agent-body init`。",
                    err_note
                )
            }
        }]
    })
}

pub(crate) fn handle_pre_invocation(payload: &Value) -> Value {
    let Some(trimmed) = crate::hooks::prescription::pop_rx_cache(payload) else {
        return json!({});
    };
    json!({
        "injectSteps": [{
            "systemMessage": {
                "systemMessage": trimmed
            }
        }]
    })
}

pub(crate) fn handle_stop(client: BridgeClient, payload: &Value) -> Value {
    if let Some(args) = extract_stop_handoff_args(client, payload) {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("agent-body"));
        if let Err(e) = Command::new(exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            eprintln!("[HooksBridge][WARN] 后台派生 close 失败: {}", e);
        }
    }
    json!({})
}

fn truncate_chars_safe(s: &str, max_chars: usize) -> String {
    let trimmed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

fn collect_text_segments(val: &Value, out: &mut String) {
    match val {
        Value::String(s) => {
            if !s.trim().is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(s.trim());
            }
        }
        Value::Array(items) => {
            for item in items {
                let kind = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if kind == "text" || kind.is_empty() {
                    if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                        if !t.trim().is_empty() {
                            if !out.is_empty() {
                                out.push(' ');
                            }
                            out.push_str(t.trim());
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_edited_file_from_tool(tool_name: &str, input: Option<&Value>, edited: &mut Vec<String>) {
    let lower = tool_name.trim().to_ascii_lowercase();
    if !matches!(
        lower.as_str(),
        "edit" | "write" | "multiedit" | "edit_file" | "write_file"
    ) {
        return;
    }
    let Some(obj) = input else {
        return;
    };
    let path = obj
        .get("file_path")
        .or_else(|| obj.get("path"))
        .or_else(|| obj.get("Path"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if !path.is_empty()
        && !super::bridge::is_pre_tool_noise_path(path)
        && !edited.iter().any(|existing| existing == path)
        && edited.len() < 5
    {
        edited.push(path.to_string());
    }
}

fn parse_transcript_for_handoff(path: &str) -> (Option<String>, Option<String>, Vec<String>) {
    let Ok(mut file) = std::fs::File::open(path) else {
        return (None, None, Vec::new());
    };
    const MAX_TAIL_BYTES: u64 = 256 * 1024;
    let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let skipped_head = if file_len > MAX_TAIL_BYTES {
        if let Err(e) = file.seek(SeekFrom::End(-(MAX_TAIL_BYTES as i64))) {
            eprintln!("[Hooks][WARN] transcript seek 失败: {}", e);
            return (None, None, Vec::new());
        }
        true
    } else {
        false
    };
    let mut raw = Vec::new();
    if file.read_to_end(&mut raw).is_err() {
        return (None, None, Vec::new());
    }
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.lines();
    if skipped_head && lines.next().is_none() {
        return (None, None, Vec::new());
    }

    let mut last_user: Option<String> = None;
    let mut last_assistant: Option<String> = None;
    let mut edited_files: Vec<String> = Vec::new();

    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let role = entry
            .get("type")
            .or_else(|| entry.get("role"))
            .or_else(|| entry.get("message").and_then(|m| m.get("role")))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();

        let content_val = entry
            .get("message")
            .and_then(|m| m.get("content"))
            .or_else(|| entry.get("content"));

        if role == "user" {
            let mut buf = String::new();
            if let Some(cv) = content_val {
                collect_text_segments(cv, &mut buf);
            }
            if !buf.trim().is_empty() {
                last_user = Some(truncate_chars_safe(&buf, 180));
            }
        } else if role == "assistant" {
            let mut buf = String::new();
            if let Some(cv) = content_val {
                collect_text_segments(cv, &mut buf);
                if let Some(arr) = cv.as_array() {
                    for item in arr {
                        let kind = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        if kind == "tool_use" || kind == "toolCall" {
                            let tname = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            let tinput = item.get("input").or_else(|| item.get("args"));
                            collect_edited_file_from_tool(tname, tinput, &mut edited_files);
                        }
                    }
                }
            }
            if !buf.trim().is_empty() {
                last_assistant = Some(truncate_chars_safe(&buf, 160));
            }
        }
    }

    (last_user, last_assistant, edited_files)
}

pub(crate) fn extract_stop_handoff_args(client: BridgeClient, payload: &Value) -> Option<Vec<String>> {
    let reason = payload
        .get("terminationReason")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let stop_hook_active = payload
        .get("stop_hook_active")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if stop_hook_active || reason == "STOP_HOOK_ACTIVE" {
        return None;
    }
    if !reason.is_empty() && reason != "NO_TOOL_CALL" {
        return None;
    }

    let conv_id = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if conv_id.is_empty() {
        return None;
    }

    let transcript_path = payload
        .get("transcriptPath")
        .or_else(|| payload.get("transcript_path"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (user_goal, assistant_snippet, edited_files) = transcript_path
        .map(parse_transcript_for_handoff)
        .unwrap_or((None, None, Vec::new()));

    let cwd = payload
        .get("cwd")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("-");

    let goal = user_goal.unwrap_or_else(|| {
        if !edited_files.is_empty() {
            format!("变更 {}（会话 {} 自动接力）", edited_files.join(", "), conv_id)
        } else {
            format!("会话 {} 结束自动接力（cwd: {}）", conv_id, cwd)
        }
    });
    let next_step = assistant_snippet.unwrap_or_else(|| {
        "在下一会话执行 body_state(action=handoff_resume) 恢复上下文与未竟修改".to_string()
    });
    let from_brain = format!("hook:{}:stop", client.as_str());

    let mut args = vec![
        "close".to_string(),
        conv_id.to_string(),
        "--clean-temp=false".to_string(),
        "--handoff-goal".to_string(),
        goal,
        "--from-brain".to_string(),
        from_brain,
        "--next-step".to_string(),
        next_step,
    ];
    for f in edited_files {
        args.push("--active-file".to_string());
        args.push(f);
    }
    Some(args)
}
