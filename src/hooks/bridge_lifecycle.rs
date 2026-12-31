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
    let cwd = payload.get("cwd").and_then(|v| v.as_str());
    let mapped_tname = crate::hooks::bridge_clients::map_tool_name(tname);
    let lower = mapped_tname.trim().to_ascii_lowercase();
    if !args.is_object() {
        if matches!(
            lower.as_str(),
            "write_file"
                | "edit_file"
                | "write"
                | "edit"
                | "multiedit"
                | "notebookedit"
                | "run_command"
                | "bash"
                | "exec"
        ) {
            return json!({
                "decision": "deny",
                "reason": format!("[agent-body 阻断] 工具 `{}` 的 args 非对象格式（{}；存储降级模式下按 fail-closed 拦截）", mapped_tname, err_note)
            });
        }
        return json!({"decision": "allow"});
    }

    if matches!(
        lower.as_str(),
        "write_file" | "edit_file" | "write" | "edit" | "multiedit" | "notebookedit"
    ) {
        let path = super::bridge_helpers::extract_tool_file_path(&args);
        if let Some(desc) = super::bridge_helpers::check_resolved_path_policy(path, cwd, false) {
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

    if matches!(lower.as_str(), "read_file" | "view_file" | "read") {
        let read_path = super::bridge_helpers::extract_tool_file_path(&args);
        if !read_path.is_empty() {
            if let Some(desc) =
                super::bridge_helpers::check_resolved_path_policy(read_path, cwd, true)
            {
                return json!({
                    "decision": "deny",
                    "reason": format!(
                        "[agent-body 阻断] 检测到敏感凭据读取目标 `{}`（{}；存储降级模式下仍执行强安全守卫）",
                        read_path, desc
                    )
                });
            }
        }
        return json!({"decision": "allow"});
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
        if crate::hooks::shell_guard::is_egress_command_with_plaintext_secret(cmd) {
            return json!({
                "decision": "deny",
                "reason": "[agent-body 阻断] 检测到外发命令携带疑似明文密钥或凭证（存储降级模式下仍执行强安全守卫）"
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
    let wake_dir = crate::ecosystem::skill_vault::default_wake_dir();
    handle_pre_invocation_with_wake_dir(payload, &wake_dir)
}

pub(crate) fn handle_pre_invocation_with_wake_dir(
    payload: &Value,
    wake_dir: &std::path::Path,
) -> Value {
    let rx_hint = crate::hooks::prescription::pop_rx_cache(payload);
    let conv_id = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .or_else(|| payload.get("sessionId"))
        .and_then(|v| v.as_str())
        .unwrap_or("default");
    let wake_hint = crate::ecosystem::skill_vault::consume_wake_queue(conv_id, wake_dir);
    let combined = match (rx_hint, wake_hint) {
        (Some(rx), Some(wake)) => format!("{}\n\n{}", rx, wake),
        (Some(rx), None) => rx,
        (None, Some(wake)) => wake,
        (None, None) => return json!({}),
    };
    json!({
        "injectSteps": [{
            "systemMessage": {
                "systemMessage": combined
            }
        }]
    })
}

fn run_close_from_args(args: Vec<String>) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("agent-body"));
    let mut child = match Command::new(exe)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[HooksBridge][WARN] 派生 close 失败: {}", e);
            return;
        }
    };

    // 同步等待落盘完成（最多 3s），彻底消除 Stop -> SessionStart 竞态条件
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    eprintln!("[HooksBridge][WARN] 等待 close 落盘超时 (3s)，转为后台完成");
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => {
                eprintln!("[HooksBridge][WARN] 等待 close 退出失败: {}", e);
                return;
            }
        }
    }
}

fn audit_session_residue_hint(payload: &Value) -> Option<String> {
    let conv_id = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .or_else(|| payload.get("sessionId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let report = crate::session::ephemeral_ledger::audit_session_residue(conv_id).ok()?;
    let msg = crate::session::ephemeral_ledger::format_residue_warning(&report)?;
    eprintln!("[HooksBridge][RESIDUE] {}", msg);
    Some(msg)
}

pub(crate) fn build_session_start_guard_prefix(
    storage: &crate::storage::Storage,
    payload: &Value,
) -> Option<String> {
    let cwd = payload.get("cwd").and_then(|v| v.as_str());
    let mut parts: Vec<String> = Vec::new();
    if let Some(warn) =
        crate::body::work_receipt::auto_verify_latest_receipt_for_workspace(storage, cwd)
    {
        parts.push(warn);
    }
    if let Some(rp_header) = crate::hooks::reflex_bus::build_compact_role_pack_header(cwd) {
        parts.push(rp_header);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

pub(crate) fn handle_stop_with_config(
    client: BridgeClient,
    cfg: &crate::config::Config,
    payload: &Value,
) -> Value {
    if let Some(args) = extract_stop_handoff_args(client, payload) {
        run_close_from_args(args);
    }
    let session_id = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .or_else(|| payload.get("sessionId"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !session_id.is_empty() {
        crate::hooks::budget_guard::record_session_convergence_if_warned(cfg, session_id);
    }
    let vg_mode = cfg.runtime.verify_gate_mode_parsed();
    let vg_decision = crate::hooks::verify_gate::evaluate_stop(cfg, vg_mode, session_id);
    if let Some(mut decision_val) = vg_decision.to_hook_decision() {
        if vg_decision.action == crate::hooks::verify_gate::VerifyGateAction::Warn {
            if let Some(hint) = audit_session_residue_hint(payload) {
                if let Some(obj) = decision_val.as_object_mut() {
                    obj.insert(
                        "injectSteps".to_string(),
                        json!([{ "systemMessage": { "systemMessage": hint } }]),
                    );
                }
            }
        }
        return decision_val;
    }
    if let Some(hint) = audit_session_residue_hint(payload) {
        return json!({
            "injectSteps": [{
                "systemMessage": {
                    "systemMessage": hint
                }
            }]
        });
    }
    json!({})
}

pub(crate) fn handle_session_end_with_config(
    client: BridgeClient,
    cfg: &crate::config::Config,
    payload: &Value,
) -> Value {
    let session_id = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .or_else(|| payload.get("sessionId"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !session_id.is_empty() {
        crate::hooks::budget_guard::record_session_convergence_if_warned(cfg, session_id);
    }
    handle_session_end(client, payload)
}

pub(crate) fn handle_session_end(client: BridgeClient, payload: &Value) -> Value {
    let vault_root = crate::ecosystem::skill_vault::default_vault_root();
    cleanup_stages_for_session_in_vault(payload, &vault_root);
    if let Some(args) = extract_session_end_handoff_args(client, payload) {
        run_close_from_args(args);
    }
    if let Some(hint) = audit_session_residue_hint(payload) {
        return json!({
            "injectSteps": [{
                "systemMessage": {
                    "systemMessage": hint
                }
            }]
        });
    }
    json!({})
}

pub(crate) fn cleanup_stages_for_session_in_vault(payload: &Value, vault_root: &std::path::Path) {
    let session_id = payload
        .get("conversationId")
        .or_else(|| payload.get("session_id"))
        .or_else(|| payload.get("sessionId"))
        .and_then(|v| v.as_str());
    if let Err(err) = crate::ecosystem::skill_vault::cleanup_expired_stages(session_id, vault_root)
    {
        eprintln!(
            "[HooksBridge][WARN] SessionEnd 清理临时 Skill 软链失败: {}",
            err
        );
    }
}

fn truncate_sentence_safe(s: &str, max_chars: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() <= max_chars {
        return collapsed;
    }

    let min_boundary = max_chars / 2;
    let mut sentence_cut: Option<usize> = None;
    for (idx, &ch) in chars[..max_chars].iter().enumerate() {
        let is_sentence_end = match ch {
            '。' | '！' | '？' | '；' | '\n' => true,
            '.' | '!' | '?' | ';' => {
                idx + 1 == max_chars || chars.get(idx + 1).is_some_and(|n| n.is_whitespace())
            }
            _ => false,
        };
        if is_sentence_end && idx >= min_boundary {
            sentence_cut = Some(idx);
        }
    }
    if let Some(idx) = sentence_cut {
        return chars[..=idx].iter().collect::<String>().trim_end().to_string();
    }

    let limit = max_chars.saturating_sub(1);
    let mut word_cut = limit;
    if limit > min_boundary {
        for idx in (min_boundary..limit).rev() {
            if chars[idx].is_whitespace() && chars.get(idx + 1).is_some_and(|c| c.is_ascii()) {
                word_cut = idx;
                break;
            }
        }
    }
    let prefix: String = chars[..word_cut].iter().collect();
    let trimmed = prefix.trim_end_matches(|c: char| {
        c.is_whitespace() || c == ',' || c == '，' || c == ':' || c == '：'
    });
    if trimmed.is_empty() {
        format!("{}…", chars[..limit].iter().collect::<String>())
    } else {
        format!("{}…", trimmed)
    }
}

fn is_conversational_ack_or_status(raw: &str) -> bool {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let core = collapsed
        .trim_matches(|c: char| {
            matches!(
                c,
                '.' | '!' | '?' | '。' | '！' | '？' | '～' | '~' | ',' | '，' | ';' | '；'
            )
        })
        .trim();
    let char_len = core.chars().count();
    if char_len <= 3 {
        return true;
    }
    if char_len > 36 {
        return false;
    }

    let lower = core.to_ascii_lowercase();
    const TASK_VERBS: &[&str] = &[
        "修复", "实现", "重构", "新增", "排查", "审计", "检查", "优化", "设计", "编写", "添加",
        "支持", "分析", "迁移", "升级", "清理", "补齐", "接线", "验证", "测试", "解决", "调研",
        "为什么", "如何", "怎么", "方案", "fix", "implement", "refactor", "add", "audit",
        "optimize", "design", "migrate", "debug", "investigate", "verify",
    ];
    if TASK_VERBS.iter().any(|v| lower.contains(v)) {
        return false;
    }

    // 模式 A：编号选项或执行回执短句（如 "1,3. 2已执行，结果正常"）
    let mut chars = core.chars();
    if chars.next().is_some_and(|c| c.is_ascii_digit())
        && core
            .chars()
            .skip(1)
            .take(3)
            .any(|c| matches!(c, ',' | '.' | '、' | ':' | '：' | ' '))
    {
        return true;
    }

    // 模式 B：起手确认 / 开干 / 寒暄前缀（<= 24 字符）
    const ACK_PREFIXES: &[&str] = &[
        "好的", "好，", "好 ", "收到", "明白", "可以", "没问题", "行，", "行 ", "开干", "开始干",
        "直接干", "继续", "按这个", "照这个", "同意", "确认", "辛苦", "多谢", "谢谢", "ok ",
        "ok,", "okay", "lgtm", "sounds good", "go ahead", "ship it",
    ];
    if char_len <= 24 && ACK_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }

    // 模式 C：纯状态播报 / 队列询问短句
    const STATUS_MARKERS: &[&str] = &[
        "已 push", "已push", "已经 push", "已提交", "已执行", "以执行", "结果正常", "还在排队",
        "排队吗", "跑完了吗", "完成了吗", "pushed", "committed",
    ];
    STATUS_MARKERS.iter().any(|m| lower.contains(m))
}

/// 识别错误日志、HTTP 4xx/5xx 状态行或编译/堆栈片段，避免将其误捕获为交接任务目标。
fn looks_like_error_or_status_dump(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    // HTTP 4xx/5xx 状态行开头（如 "404 未找到演说文件..."、"502 Bad Gateway"）
    let http_err_prefixes = [
        "400 ", "401 ", "403 ", "404 ", "408 ", "409 ", "422 ", "429 ", "500 ", "502 ", "503 ",
        "504 ", "http/1.", "http/2 ",
    ];
    if http_err_prefixes.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    // 典型异常/编译错误/命令失败首行特征
    let error_markers = [
        "traceback (most recent call last)",
        "error[e",
        "fatal:",
        "error:",
        "exception:",
        "command exited with code",
        "failed to compile",
        "syntaxerror:",
        "typeerror:",
    ];
    if error_markers.iter().any(|m| lower.starts_with(m))
        || (lower.starts_with("thread '") && lower.contains("panicked"))
    {
        return true;
    }
    // 多行日志粘贴片段（>3 行且含路径:行号报错特征）
    let line_count = trimmed.lines().count();
    line_count > 3
        && (lower.contains("error:") || lower.contains("failed") || lower.contains("exception"))
        && trimmed
            .lines()
            .any(|l| l.contains(".rs:") || l.contains(".py:") || l.contains(".ts:"))
}

fn is_meaningful_user_intent(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let noise_prefixes = [
        "<local-command-",
        "<command-",
        "<task-notification",
        "<system-reminder",
        "[Request interrupted",
        "## Context Usage",
    ];
    if noise_prefixes.iter().any(|p| trimmed.starts_with(p))
        || looks_like_error_or_status_dump(trimmed)
    {
        return false;
    }
    if trimmed.starts_with('/')
        && !trimmed[1..].contains('/')
        && trimmed.split_whitespace().count() <= 2
    {
        return false;
    }

    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    let core = collapsed
        .trim_end_matches(|c: char| {
            matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '～' | '~' | ',' | '，')
        })
        .trim();
    if core.is_empty() || core.chars().count() <= 3 || is_conversational_ack_or_status(core) {
        return false;
    }

    let lower = core.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "continue"
            | "okay"
            | "go on"
            | "clear"
            | "exit"
            | "quit"
            | "proceed"
            | "done"
            | "thanks"
            | "thank you"
            | "hello"
            | "hey"
            | "ping"
            | "你好"
            | "在吗"
            | "继续吧"
            | "开始吧"
            | "收到"
            | "明白了"
            | "没问题"
            | "好的呢"
    )
}

fn extract_xml_tag_inner<'a>(raw: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = raw.find(&open)? + open.len();
    let end = start + raw[start..].find(&close)?;
    Some(&raw[start..end])
}

fn normalize_user_intent_candidate(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("<command-message>") || trimmed.starts_with("<command-name>") {
        let args = extract_xml_tag_inner(trimmed, "command-args")?.trim();
        if args.is_empty() {
            return None;
        }
        let raw_name = extract_xml_tag_inner(trimmed, "command-name")
            .or_else(|| extract_xml_tag_inner(trimmed, "command-message"))
            .map(|s| s.trim().trim_start_matches('/'))
            .unwrap_or("");
        if matches!(
            raw_name.to_ascii_lowercase().as_str(),
            "model"
                | "effort"
                | "context"
                | "clear"
                | "compact"
                | "cost"
                | "help"
                | "status"
                | "login"
                | "logout"
                | "exit"
                | "quit"
                | "config"
                | "permissions"
                | "mcp"
                | "memory"
                | "doctor"
                | "vim"
                | "theme"
                | "rename"
                | "resume"
                | "export"
                | "copy"
                | "ide"
                | "init"
                | "terminal-setup"
        ) {
            return None;
        }
        let clean_args = args.trim_start_matches(|c: char| c == '#' || c.is_whitespace());
        if !is_meaningful_user_intent(clean_args) {
            return None;
        }
        return Some(if raw_name.is_empty() {
            clean_args.to_string()
        } else {
            format!("[{}] {}", raw_name, clean_args)
        });
    }

    if is_meaningful_user_intent(trimmed) {
        Some(trimmed.to_string())
    } else {
        None
    }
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
        && !crate::session::SessionManager::is_agent_body_managed_path(path)
        && !edited.iter().any(|existing| existing == path)
        && edited.len() < 8
    {
        edited.push(path.to_string());
    }
}

fn scan_transcript_slice(
    file: &mut std::fs::File,
    offset: u64,
    max_bytes: u64,
    skip_first_partial: bool,
) -> (Option<String>, Option<String>, Vec<String>) {
    if let Err(e) = file.seek(SeekFrom::Start(offset)) {
        eprintln!("[Hooks][WARN] transcript seek 失败: {}", e);
        return (None, None, Vec::new());
    }
    let mut raw = Vec::new();
    if file.take(max_bytes).read_to_end(&mut raw).is_err() {
        return (None, None, Vec::new());
    }
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.lines();
    if skip_first_partial && lines.next().is_none() {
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
        if entry.get("isMeta").and_then(|v| v.as_bool()).unwrap_or(false)
            || entry
                .get("isCompactSummary")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        {
            continue;
        }

        let role = entry
            .get("type")
            .or_else(|| entry.get("role"))
            .or_else(|| entry.get("message").and_then(|m| m.get("role")))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if role == "system" {
            continue;
        }

        let content_val = entry
            .get("message")
            .and_then(|m| m.get("content"))
            .or_else(|| entry.get("content"));

        if role == "user" {
            let mut buf = String::new();
            if let Some(cv) = content_val {
                collect_text_segments(cv, &mut buf);
            }
            if let Some(intent) = normalize_user_intent_candidate(&buf) {
                last_user = Some(truncate_sentence_safe(&intent, 155));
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
                last_assistant = Some(truncate_sentence_safe(&buf, 155));
            }
        }
    }

    (last_user, last_assistant, edited_files)
}

fn parse_transcript_for_handoff(path: &str) -> (Option<String>, Option<String>, Vec<String>) {
    let Ok(mut file) = std::fs::File::open(path) else {
        return (None, None, Vec::new());
    };
    const TAIL_SMALL: u64 = 256 * 1024;
    const TAIL_MEDIUM: u64 = 4 * 1024 * 1024;
    let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);

    let (tail_user, tail_assistant, tail_files) = scan_transcript_slice(
        &mut file,
        file_len.saturating_sub(TAIL_SMALL),
        TAIL_SMALL,
        file_len > TAIL_SMALL,
    );
    if tail_user.is_some() || file_len <= TAIL_SMALL {
        return (tail_user, tail_assistant, tail_files);
    }

    let (med_user, med_assistant, med_files) = scan_transcript_slice(
        &mut file,
        file_len.saturating_sub(TAIL_MEDIUM),
        TAIL_MEDIUM,
        file_len > TAIL_MEDIUM,
    );
    let merged_assistant = tail_assistant.or(med_assistant);
    let merged_files = if tail_files.is_empty() {
        med_files
    } else {
        tail_files
    };
    if med_user.is_some() || file_len <= TAIL_MEDIUM {
        return (med_user, merged_assistant, merged_files);
    }

    let (head_user, _, _) = scan_transcript_slice(&mut file, 0, TAIL_SMALL, false);
    (head_user, merged_assistant, merged_files)
}

fn is_trivial_goal_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "ok" | "yes" | "no" | "y" | "n" | "hi" | "hello" | "thanks" | "thank you" | "commit"
            | "push" | "continue" | "go" | "done" | "1" | "2" | "3" | "继续" | "好的"
            | "收到" | "谢谢" | "确认" | "开始" | "跑" | "是" | "好" | "要"
    ) {
        return true;
    }
    if is_conversational_ack_or_status(trimmed) {
        return true;
    }
    trimmed.chars().count() < 4
}

fn extract_payload_user_goal(payload: &Value) -> Option<String> {
    for key in ["lastUserInput", "prompt", "userPrompt", "user_prompt"] {
        if let Some(raw) = payload.get(key).and_then(|v| v.as_str()) {
            let cleaned = raw
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !is_trivial_goal_text(&cleaned) {
                return Some(truncate_sentence_safe(&cleaned, 120));
            }
        }
    }
    None
}

fn extract_handoff_args_inner(
    client: BridgeClient,
    payload: &Value,
    event_suffix: &str,
) -> Option<Vec<String>> {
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
    if event_suffix == "stop" && !reason.is_empty() && reason != "NO_TOOL_CALL" {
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
    let (user_goal, assistant_snippet, raw_edited_files) = transcript_path
        .map(parse_transcript_for_handoff)
        .unwrap_or((None, None, Vec::new()));
    let cwd_opt = payload
        .get("cwd")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let edited_files: Vec<String> = raw_edited_files
        .into_iter()
        .filter(|f| {
            !crate::session::SessionManager::is_unmodified_agent_body_instruction_file(cwd_opt, f)
        })
        .collect();

    let payload_user_goal = extract_payload_user_goal(payload);
    let payload_assistant = payload
        .get("lastAssistantMessage")
        .or_else(|| payload.get("last_assistant_message"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_sentence_safe(s, 155));

    // Issue #37：零轮空会话退出（SessionEnd 无用户目标、无修改文件、无助手回复）禁止落盘占位垃圾胶囊，防止顶掉上一轮真目标
    if event_suffix == "session_end"
        && user_goal.is_none()
        && payload_user_goal.is_none()
        && edited_files.is_empty()
        && assistant_snippet.is_none()
        && payload_assistant.is_none()
    {
        return None;
    }

    let cwd = cwd_opt.unwrap_or("-");

    let goal = user_goal.or(payload_user_goal).unwrap_or_else(|| {
        if !edited_files.is_empty() {
            format!("变更 {}（会话 {} 自动接力）", edited_files.join(", "), conv_id)
        } else {
            format!("会话 {} 结束自动接力（cwd: {}）", conv_id, cwd)
        }
    });
    let next_step = payload_assistant.or(assistant_snippet).unwrap_or_else(|| {
        "新会话启动时会自动注入该接力胶囊；如需手动接管可调用 body_state(action=handoff_resume)".to_string()
    });
    let from_brain = format!("hook:{}:{}", client.as_str(), event_suffix);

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
    if let Some(ws) = cwd_opt {
        args.push("--workspace-root".to_string());
        args.push(ws.to_string());
    }
    for f in edited_files {
        args.push("--active-file".to_string());
        args.push(f);
    }
    Some(args)
}

pub(crate) fn extract_stop_handoff_args(client: BridgeClient, payload: &Value) -> Option<Vec<String>> {
    extract_handoff_args_inner(client, payload, "stop")
}

pub(crate) fn extract_session_end_handoff_args(
    client: BridgeClient,
    payload: &Value,
) -> Option<Vec<String>> {
    extract_handoff_args_inner(client, payload, "session_end")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_collect_edited_file_skips_managed_paths() {
        let mut edited = Vec::new();
        for p in [
            "/tmp/repo/.agent-body/memory-digest.md",
            "/tmp/repo/.claude/settings.local.json",
            "/tmp/repo/.claude/hooks/body_claude_bridge.py",
            "/tmp/repo/src/main.rs",
        ] {
            collect_edited_file_from_tool("Edit", Some(&serde_json::json!({ "file_path": p })), &mut edited);
        }
        assert_eq!(edited, vec!["/tmp/repo/src/main.rs".to_string()]);
    }

    #[test]
    fn test_pre_invocation_consumes_skill_wake_once_and_session_end_cleans_stage() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let native_dir = tmp.path().join("native");
        let vault_root = tmp.path().join("vault");
        let wake_dir = tmp.path().join("wake");
        let skill_dir = native_dir.join("demo-wake");
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: demo-wake\ndescription: demo desc\n---\n# Body\nFollow step A\n",
        )
        .expect("write");

        crate::ecosystem::skill_vault::park_skill(
            "demo-wake",
            std::slice::from_ref(&native_dir),
            &vault_root,
        )
        .expect("park");
        crate::ecosystem::skill_vault::wake_skill(
            "demo-wake",
            crate::ecosystem::skill_vault::WakeMode::Inject,
            Some("conv-hook-test"),
            None,
            None,
            0,
            &vault_root,
            &wake_dir,
        )
        .expect("wake inject");

        let payload = json!({ "conversationId": "conv-hook-test" });
        let first = handle_pre_invocation_with_wake_dir(&payload, &wake_dir);
        let msg = first["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .expect("injected message");
        assert!(msg.contains("demo-wake"));
        assert!(msg.contains("Follow step A"));

        let second = handle_pre_invocation_with_wake_dir(&payload, &wake_dir);
        assert!(second.get("injectSteps").is_none());

        let staged = crate::ecosystem::skill_vault::wake_skill(
            "demo-wake",
            crate::ecosystem::skill_vault::WakeMode::Stage,
            Some("sess-hook-end"),
            Some("sess-hook-end"),
            Some(&native_dir),
            3600,
            &vault_root,
            &wake_dir,
        )
        .expect("wake stage");
        let sym = PathBuf::from(staged.symlink_path.expect("symlink path"));
        assert!(std::fs::symlink_metadata(&sym)
            .expect("meta")
            .file_type()
            .is_symlink());

        cleanup_stages_for_session_in_vault(&json!({ "session_id": "sess-hook-end" }), &vault_root);
        assert!(!sym.exists());
    }

    #[test]
    fn test_extract_stop_handoff_args_prefers_payload_user_intent_and_skips_trivial() {
        let with_intent = json!({
            "conversationId": "conv-intent-1",
            "cwd": "/tmp/repo",
            "lastUserInput": "修复 PreInvocation 同模板事实库漏召回问题",
            "lastAssistantMessage": "已修复并补齐单测"
        });
        let args = extract_stop_handoff_args(BridgeClient::Agy, &with_intent).expect("args");
        let goal_idx = args.iter().position(|a| a == "--handoff-goal").expect("goal flag");
        assert_eq!(args[goal_idx + 1], "修复 PreInvocation 同模板事实库漏召回问题");

        let with_trivial = json!({
            "conversationId": "conv-intent-2",
            "cwd": "/tmp/repo",
            "lastUserInput": "继续",
            "lastAssistantMessage": "已完成下一步"
        });
        let args2 = extract_stop_handoff_args(BridgeClient::Agy, &with_trivial).expect("args2");
        let goal_idx2 = args2.iter().position(|a| a == "--handoff-goal").expect("goal flag");
        assert!(args2[goal_idx2 + 1].starts_with("会话 conv-intent-2 结束自动接力"));
    }

    #[test]
    fn test_conversational_ack_or_status_does_not_overwrite_handoff_goal() {
        for noise in [
            "好的已 push",
            "好的，开干",
            "还在排队吗",
            "以执行 git push origin main",
            "1,3. 2已执行，结果正常。",
        ] {
            assert!(
                !is_meaningful_user_intent(noise),
                "noise should be rejected by is_meaningful_user_intent: {noise}"
            );
            assert!(
                is_trivial_goal_text(noise),
                "noise should be rejected by is_trivial_goal_text: {noise}"
            );
        }

        for real_goal in [
            "好的，请全面重构 PostgreSQL 事务记忆层",
            "修复 ContinuityCapsule 目标覆盖缺陷",
        ] {
            assert!(
                is_meaningful_user_intent(real_goal),
                "real goal should be preserved: {real_goal}"
            );
            assert!(
                !is_trivial_goal_text(real_goal),
                "real goal should not be trivial: {real_goal}"
            );
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let transcript = dir.path().join("session.jsonl");
        let lines = [
            json!({
                "type": "user",
                "message": { "role": "user", "content": "全面重构 PostgreSQL 事务记忆与边界保险库" }
            })
            .to_string(),
            json!({
                "type": "assistant",
                "message": { "role": "assistant", "content": "已完成核心重构并通过测试。" }
            })
            .to_string(),
            json!({
                "type": "user",
                "message": { "role": "user", "content": "好的已 push" }
            })
            .to_string(),
        ];
        std::fs::write(&transcript, lines.join("\n")).expect("write transcript");

        let (goal, _summary, _files) =
            parse_transcript_for_handoff(&transcript.display().to_string());
        assert_eq!(
            goal.as_deref(),
            Some("全面重构 PostgreSQL 事务记忆与边界保险库")
        );
    }

    #[test]
    fn test_error_or_http_status_dump_not_captured_as_handoff_goal() {
        for dump in [
            "404 未找到演说文件，请先运行 make install",
            "404 Not Found: /deck",
            "502 Bad Gateway from upstream",
            "error[E0308]: mismatched types",
            "Traceback (most recent call last):\n  File \"a.py\", line 1",
            "thread 'main' panicked at src/main.rs:12:5",
            "Command exited with code 101",
            "failed to compile `agent-body` (bin \"agent-body\")",
        ] {
            assert!(
                !is_meaningful_user_intent(dump),
                "error dump should be rejected as handoff goal: {dump}"
            );
        }
        assert!(is_meaningful_user_intent("修复 /deck 404 未找到演说文件问题"));
    }
}
