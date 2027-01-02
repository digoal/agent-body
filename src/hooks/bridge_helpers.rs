//! 生命周期 Hook 桥接辅助函数（失败文本提取与签名匹配）

use serde_json::Value;

const FAILURE_SIGNATURES: &[&str] = &[
    "Connection refused",
    "ECONNREFUSED",
    "could not connect to server",
    "password authentication failed",
    "command not found",
    "Address already in use",
    "EADDRINUSE",
];

const MAX_FAILURE_TEXT_CHARS: usize = 1000;

const ERROR_HIGHLIGHT_KEYWORDS: &[&str] = &[
    "error",
    "exception",
    "traceback",
    "failed",
    "parse error",
    "no such",
    "usage:",
    "denied",
];

const SEARCH_REAL_ERROR_MARKERS: &[&str] = &[
    "no such file",
    "permission denied",
    "error:",
    "fatal:",
    "os error",
    "regex parse error",
    "unrecognized",
    "invalid option",
    "unknown flag",
    "unknown option",
    "command not found",
];

const SESSION_COMMON_CLI_PROBES: &[(&str, &str)] = &[
    ("rg", "grep -rn"),
    ("fd", "find"),
    ("jq", "python3 -m json.tool"),
];

const CURATED_CLI_ALTERNATIVES: &[(&str, &str)] = &[
    ("rg", "grep -rn"),
    ("fd", "find"),
    ("ag", "grep -rn"),
    ("ack", "grep -rn"),
    ("jq", "python3 -m json.tool"),
    ("yq", "python3"),
    ("bat", "cat"),
    ("eza", "ls -la"),
    ("exa", "ls -la"),
    ("tree", "find . -maxdepth 3"),
];

fn parse_leading_i64(s: &str) -> Option<i64> {
    let trimmed = s.trim_start();
    let end = trimmed
        .char_indices()
        .take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && *c == '-'))
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    trimmed[..end].parse::<i64>().ok()
}

/// 从字符串形式的工具输出首部或 `agent-body distill` 尾注中提取显式退出码。
pub(crate) fn parse_explicit_text_exit_code(s: &str) -> Option<i64> {
    let lines: Vec<&str> = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    for line in lines.iter().take(6) {
        let lower = line.to_ascii_lowercase();
        for prefix in [
            "command exited with code ",
            "exited with code ",
            "exit status: ",
            "exit status ",
            "exit code: ",
            "exit code ",
        ] {
            if let Some(rest) = lower.strip_prefix(prefix) {
                if let Some(code) = parse_leading_i64(rest) {
                    return Some(code);
                }
            }
        }
    }
    for line in lines.iter().rev().take(3) {
        let lower = line.to_ascii_lowercase();
        if lower.contains("distill") && lower.contains("exit=") {
            if let Some(pos) = lower.rfind("exit=") {
                if let Some(code) = parse_leading_i64(&lower[pos + 5..]) {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn is_truncated_tool_wrapper(s: &str) -> bool {
    s.trim_start()
        .starts_with("The tool's output was truncated due to being too long.")
}

fn matches_failure_signature_line(s: &str) -> bool {
    s.lines().any(|raw| {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('|')
            || line.starts_with("//")
            || line.starts_with('#')
            || line.starts_with('"')
            || line.contains("audit_events")
            || line.contains("FAILURE_SIGNATURES")
        {
            return false;
        }
        FAILURE_SIGNATURES.iter().any(|sig| line.contains(sig))
    })
}

fn take_head_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => &s[..byte_idx],
        None => s,
    }
}

fn take_tail_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    let total = s.chars().count();
    if total <= max_chars {
        return s;
    }
    let skip = total - max_chars;
    match s.char_indices().nth(skip) {
        Some((byte_idx, _)) => &s[byte_idx..],
        None => s,
    }
}

/// 当失败输出超长时，同时保留头部摘要、中间关键报错行与尾部报错区（UTF-8 字符边界安全，总长度 <= max_chars）。
pub(crate) fn extract_head_tail_error_snippet(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return String::new();
    }
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }

    const SEP: &str = "\n...\n";
    let sep_len = SEP.chars().count();
    if max_chars <= sep_len + 4 {
        return take_tail_chars(trimmed, max_chars).to_string();
    }

    // 优先预留尾部 ~500 字符（受 max_chars 约束），防止超长日志吞没末尾真正报错区
    let tail_target = (max_chars.saturating_mul(55) / 100).min(500);
    let head_target = (max_chars.saturating_mul(22) / 100).min(200);
    let tail_slice = take_tail_chars(trimmed, tail_target);
    let tail_start_byte = trimmed.len().saturating_sub(tail_slice.len());
    let head_slice = take_head_chars(trimmed, head_target);
    let head_end_byte = head_slice.len();

    let mut mid_budget = max_chars
        .saturating_sub(head_slice.chars().count())
        .saturating_sub(tail_slice.chars().count())
        .saturating_sub(sep_len * 2);
    let mut key_lines: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if head_end_byte < tail_start_byte && mid_budget > 12 {
        let mid_raw = &trimmed[head_end_byte..tail_start_byte];
        // 自底向上扫描，优先保留靠近尾部的真实致命报错行（防止前置标题行吃光预算）
        for line in mid_raw.lines().rev() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            let lower = l.to_ascii_lowercase();
            if !ERROR_HIGHLIGHT_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
                continue;
            }
            if !seen.insert(l) {
                continue;
            }
            let needed = l.chars().count() + usize::from(!key_lines.is_empty());
            if needed <= mid_budget {
                mid_budget -= needed;
                key_lines.push(l.to_string());
            } else if mid_budget >= 20 {
                let take_n = mid_budget.saturating_sub(usize::from(!key_lines.is_empty()));
                key_lines.push(take_head_chars(l, take_n).to_string());
                break;
            } else {
                break;
            }
            if key_lines.len() >= 6 {
                break;
            }
        }
        key_lines.reverse();
    }

    let out = if key_lines.is_empty() {
        let avail = max_chars.saturating_sub(sep_len);
        let expanded_tail = avail.saturating_sub(head_target).max(tail_target.min(avail));
        let final_tail = take_tail_chars(trimmed, expanded_tail.min(avail));
        let final_head_budget = avail.saturating_sub(final_tail.chars().count());
        let final_head = take_head_chars(trimmed, final_head_budget);
        format!("{final_head}{SEP}{final_tail}")
    } else {
        let mid_joined = key_lines.join("\n");
        format!("{head_slice}{SEP}{mid_joined}{SEP}{tail_slice}")
    };

    if out.chars().count() <= max_chars {
        out
    } else {
        take_tail_chars(&out, max_chars).to_string()
    }
}

/// 从 Hook 载荷的结构化结果对象中提取显式退出码（若存在）。
pub(crate) fn extract_payload_exit_code(payload: &Value) -> Option<i64> {
    for key in [
        "toolResult",
        "toolResponse",
        "tool_response",
        "response",
        "result",
        "output",
    ] {
        let Some(obj) = payload.get(key).and_then(|v| v.as_object()) else {
            continue;
        };
        if let Some(code) = obj
            .get("exitCode")
            .or_else(|| obj.get("returncode"))
            .or_else(|| obj.get("exit_code"))
            .and_then(|v| v.as_i64())
        {
            return Some(code);
        }
    }
    None
}

fn split_unquoted(input: &str, multi_seps: &[&str]) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut idx = 0;
    let bytes = input.as_bytes();
    while idx < bytes.len() {
        let ch = match input[idx..].chars().next() {
            Some(c) => c,
            None => break,
        };
        if escaped {
            cur.push(ch);
            escaped = false;
            idx += ch.len_utf8();
            continue;
        }
        if ch == '\\' && !in_single {
            cur.push(ch);
            escaped = true;
            idx += ch.len_utf8();
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            cur.push(ch);
            idx += ch.len_utf8();
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            cur.push(ch);
            idx += ch.len_utf8();
            continue;
        }
        if !in_single && !in_double {
            if let Some(sep) = multi_seps
                .iter()
                .find(|sep| input[idx..].starts_with(**sep))
            {
                let t = cur.trim();
                if !t.is_empty() {
                    parts.push(t.to_string());
                }
                cur.clear();
                idx += sep.len();
                continue;
            }
        }
        cur.push(ch);
        idx += ch.len_utf8();
    }
    let t = cur.trim();
    if !t.is_empty() {
        parts.push(t.to_string());
    }
    parts
}

fn extract_effective_binary(segment: &str) -> Option<String> {
    let mut tokens = segment.split_whitespace().peekable();
    while let Some(tok) = tokens.peek().copied() {
        if tok.contains('=') && !tok.starts_with('-') && !tok.starts_with('/') {
            tokens.next();
            continue;
        }
        if matches!(tok, "env" | "command") {
            tokens.next();
            continue;
        }
        if tok == "timeout" {
            tokens.next();
            // 跳过可选 flags 与时长参数
            while let Some(nt) = tokens.peek().copied() {
                if nt.starts_with('-') {
                    tokens.next();
                } else {
                    tokens.next();
                    break;
                }
            }
            continue;
        }
        break;
    }
    let raw_bin = tokens.next()?;
    let base = raw_bin.rsplit('/').next().unwrap_or(raw_bin);
    Some(base.to_ascii_lowercase())
}

fn unwrap_distill_shell_cmd(segment: &str) -> Option<String> {
    let bin = extract_effective_binary(segment)?;
    if !matches!(bin.as_str(), "agent-body" | "agent_body") || !segment.contains("distill") {
        return None;
    }
    let rest = if let Some(idx) = segment.find("--shell=") {
        segment[idx + 8..].trim_start()
    } else {
        let idx = segment.find("--shell ")?;
        segment[idx + 8..].trim_start()
    };
    let (quote, inner) = if let Some(s) = rest.strip_prefix('\'') {
        (Some('\''), s)
    } else if let Some(s) = rest.strip_prefix('"') {
        (Some('"'), s)
    } else {
        (None, rest)
    };
    let extracted = match quote {
        Some(q) => {
            let end = inner.find(q)?;
            &inner[..end]
        }
        None => inner.split_whitespace().next()?,
    };
    let trimmed = extracted.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn is_readonly_search_command(cmd: &str) -> bool {
    let chain = split_unquoted(cmd, &["&&", "||", ";", "\n"]);
    let Some(last_chain) = chain.last() else {
        return false;
    };
    let pipes = split_unquoted(last_chain, &["|"]);
    if pipes.is_empty() {
        return false;
    }
    let mut idx = pipes.len();
    while idx > 1 {
        let bin = extract_effective_binary(&pipes[idx - 1]).unwrap_or_default();
        if matches!(bin.as_str(), "head" | "tail" | "cat" | "wc" | "sort" | "uniq") {
            idx -= 1;
        } else {
            break;
        }
    }
    let target = pipes[idx - 1].as_str();
    if split_unquoted(target, &[">"]).len() > 1 {
        return false;
    }
    if let Some(inner) = unwrap_distill_shell_cmd(target) {
        return is_readonly_search_command(&inner);
    }
    if matches!(
        extract_effective_binary(target).as_deref(),
        Some("agent-body" | "agent_body" | "distill")
    ) && target.contains("distill")
        && (target.contains("--kind search_list") || target.contains("--kind=search_list"))
    {
        return true;
    }
    matches!(
        extract_effective_binary(target).as_deref(),
        Some("rg" | "grep" | "egrep" | "fgrep")
    )
}

/// 判断是否为只读搜索命令（`rg`/`grep`）0 命中正常退出（exit=1 且无真实 stderr 报错关键字）。
pub(crate) fn is_benign_search_no_match(
    cmd: &str,
    exit_code: Option<i64>,
    error_output: &str,
) -> bool {
    if exit_code != Some(1) {
        return false;
    }
    if !is_readonly_search_command(cmd) {
        return false;
    }
    let lower = error_output.to_ascii_lowercase();
    !SEARCH_REAL_ERROR_MARKERS.iter().any(|m| lower.contains(m))
}

fn evaluate_text_failure(s: &str) -> Option<String> {
    match parse_explicit_text_exit_code(s) {
        Some(0) => None,
        Some(_) => Some(extract_head_tail_error_snippet(s, MAX_FAILURE_TEXT_CHARS)),
        None => {
            if is_truncated_tool_wrapper(s) {
                None
            } else if matches_failure_signature_line(s) {
                Some(extract_head_tail_error_snippet(s, MAX_FAILURE_TEXT_CHARS))
            } else {
                None
            }
        }
    }
}

/// 从 Hook `post_tool` / 工具响应载荷中提取失败摘要（头尾+关键行摘录，最多 1000 字符）。
pub(crate) fn extract_failure_text(payload: &Value) -> Option<String> {
    if let Some(err_obj) = payload.get("error") {
        if !err_obj.is_null() {
            let txt = err_obj
                .as_str()
                .map(|s| s.to_string())
                .or_else(|| err_obj.get("message").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .or_else(|| err_obj.get("error").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .unwrap_or_else(|| err_obj.to_string());
            if !txt.trim().is_empty() {
                return Some(extract_head_tail_error_snippet(&txt, MAX_FAILURE_TEXT_CHARS));
            }
        }
    }
    for key in [
        "toolResult",
        "toolResponse",
        "tool_response",
        "response",
        "result",
        "output",
    ] {
        let Some(val) = payload.get(key) else {
            continue;
        };
        if let Some(obj) = val.as_object() {
            let code_val = obj
                .get("exitCode")
                .or_else(|| obj.get("returncode"))
                .or_else(|| obj.get("exit_code"));
            let exit_code = code_val.and_then(|v| v.as_i64());
            let is_error = obj.get("is_error").and_then(|v| v.as_bool()) == Some(true);
            if exit_code == Some(0) && !is_error {
                continue;
            }
            let nonzero = exit_code.map(|n| n != 0).unwrap_or(false);
            let txt = obj
                .get("stderr")
                .or_else(|| obj.get("output"))
                .or_else(|| obj.get("error"))
                .or_else(|| obj.get("content"))
                .or_else(|| obj.get("stdout"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if is_error || nonzero {
                let out = if txt.is_empty() {
                    format!(
                        "exitCode={}",
                        code_val.map(|v| v.to_string()).unwrap_or_default()
                    )
                } else {
                    extract_head_tail_error_snippet(txt, MAX_FAILURE_TEXT_CHARS)
                };
                return Some(out);
            }
            if exit_code.is_none() {
                if let Some(found) = evaluate_text_failure(txt) {
                    return Some(found);
                }
            }
        } else if let Some(s) = val.as_str() {
            if let Some(found) = evaluate_text_failure(s) {
                return Some(found);
            }
        }
    }
    None
}

/// 快速检查二进制是否存在于当前 `PATH`（零子进程开销）。
pub(crate) fn is_binary_in_path(bin: &str) -> bool {
    if bin.is_empty() || bin.contains('/') {
        return false;
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&candidate) {
                    if meta.permissions().mode() & 0o111 != 0 {
                        return true;
                    }
                }
            }
            #[cfg(not(unix))]
            {
                return true;
            }
        }
    }
    false
}

/// 生成 `SessionStart` 极简宿主缺失常用 CLI 提示（<= 80 字符；全部已安装则返回 `None`）。
pub(crate) fn format_missing_common_tools_hint() -> Option<String> {
    format_missing_common_tools_hint_with(is_binary_in_path)
}

pub(crate) fn format_missing_common_tools_hint_with<F>(probe_fn: F) -> Option<String>
where
    F: Fn(&str) -> bool,
{
    let missing: Vec<String> = SESSION_COMMON_CLI_PROBES
        .iter()
        .filter(|(bin, _)| !probe_fn(bin))
        .map(|(bin, alt)| format!("{}(用 {})", bin, alt))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let hint = format!("[宿主机缺失工具] {} — 请直接用替代命令", missing.join(", "));
    if hint.chars().count() > 80 {
        let compact = format!("[宿主机缺失工具] {}", missing.join(", "));
        Some(compact.chars().take(80).collect())
    } else {
        Some(hint)
    }
}

fn split_shell_segments_simple(cmd: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let bytes = cmd.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' && !in_single {
            escaped = true;
            i += 1;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            if b == b';' || b == b'|' {
                segments.push(&cmd[start..i]);
                start = i + 1;
                i += 1;
                continue;
            }
            if b == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                segments.push(&cmd[start..i]);
                i += 2;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    if start < cmd.len() {
        segments.push(&cmd[start..]);
    }
    segments
}

/// 在 `PreToolUse` 快路径中检测即将执行的已知缺失常用 CLI，并给出零失败替代命令。
pub(crate) fn detect_missing_curated_cli_in_command(
    cmd: &str,
) -> Option<(&'static str, &'static str)> {
    detect_missing_curated_cli_in_command_with(cmd, is_binary_in_path)
}

pub(crate) fn detect_missing_curated_cli_in_command_with<F>(
    cmd: &str,
    probe_fn: F,
) -> Option<(&'static str, &'static str)>
where
    F: Fn(&str) -> bool,
{
    if cmd.contains("||")
        || cmd.contains("command -v")
        || cmd.contains("which ")
        || cmd.contains("type ")
    {
        return None;
    }
    for seg in split_shell_segments_simple(cmd) {
        let Some(first) = seg
            .split_whitespace()
            .find(|tok| !(tok.contains('=') && !tok.starts_with('=')))
        else {
            continue;
        };
        if first.contains('/') || first.contains('\'') || first.contains('"') {
            continue;
        }
        if let Some((bin, alt)) = CURATED_CLI_ALTERNATIVES
            .iter()
            .find(|(name, _)| *name == first)
        {
            if !probe_fn(bin) {
                return Some((*bin, *alt));
            }
        }
    }
    None
}

/// 当 CLI stdin JSON 对象缺少 `cwd` 与 `workspace_roots` 时，回退注入当前进程工作目录
///
/// 安全契约：仅改写已成功解析为 JSON 对象的输入；空输入、非法 JSON 或非对象 JSON 原样透传，
/// 确保 `pre_tool` 等 Fail-Closed 校验不被伪造的 `{"cwd": ...}` 绕过。
pub(crate) fn inject_cli_cwd_if_missing(raw_stdin: &str) -> std::borrow::Cow<'_, str> {
    let trimmed = raw_stdin.trim();
    if trimmed.is_empty() {
        return std::borrow::Cow::Borrowed(raw_stdin);
    }
    let parsed: Option<Value> = serde_json::from_str(trimmed).ok();
    let Some(mut obj) = parsed else {
        return std::borrow::Cow::Borrowed(raw_stdin);
    };
    let Some(map) = obj.as_object_mut() else {
        return std::borrow::Cow::Borrowed(raw_stdin);
    };
    let has_cwd = map
        .get("cwd")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let has_roots = map
        .get("workspace_roots")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| !arr.is_empty());
    if !has_cwd && !has_roots {
        if let Ok(cwd) = std::env::current_dir() {
            map.insert(
                "cwd".to_string(),
                Value::String(cwd.to_string_lossy().into_owned()),
            );
            if let Ok(serialized) = serde_json::to_string(&obj) {
                return std::borrow::Cow::Owned(serialized);
            }
        }
    }
    std::borrow::Cow::Borrowed(raw_stdin)
}

pub(crate) fn spawn_async_post_sync(tool_name: &str, path: &str, conv_id: &str) {
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("agent-body"));
    let mut args_obj = serde_json::Map::new();
    args_obj.insert("path".to_string(), serde_json::json!(path));
    let clean_conv = conv_id.trim();
    if !clean_conv.is_empty() {
        args_obj.insert("session_id".to_string(), serde_json::json!(clean_conv));
    }
    let args_json = Value::Object(args_obj).to_string();
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["hooks", "post", "-t", tool_name, "-a", &args_json, "--success"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if !clean_conv.is_empty() {
        cmd.env("AGENT_BODY_SESSION_ID", clean_conv);
    }
    if let Err(e) = cmd.spawn() {
        eprintln!("[HooksBridge][WARN] 后台派生 post_sync 失败: {}", e);
    }
}

pub(crate) fn append_rx_cache(payload: &Value, hint: &str) {
    let conv_id = payload
        .get("conversationId")
        .and_then(|v| v.as_str())
        .unwrap_or("default");
    crate::hooks::prescription::push_rx_hint(conv_id, hint);
}

pub(crate) fn canonicalize_with_existing_ancestor(path: &str) -> String {
    let norm = crate::hooks::shell_guard::normalize_shell_path(path, None);
    let p = std::path::Path::new(&norm);
    if let Ok(canon) = std::fs::canonicalize(p) {
        return canon.to_string_lossy().to_string();
    }
    let mut missing = Vec::new();
    let mut cur = p;
    while !cur.as_os_str().is_empty() {
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut full = canon;
            for seg in missing.into_iter().rev() {
                full.push(seg);
            }
            return full.to_string_lossy().to_string();
        }
        if let Some(name) = cur.file_name() {
            missing.push(name.to_os_string());
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent,
            _ => break,
        }
    }
    norm
}

fn is_ephemeral_under_root(candidate: &str, prefix: &str, allowed_subprefixes: &[&str]) -> bool {
    if let Some(rel) = candidate.strip_prefix(prefix) {
        return allowed_subprefixes.iter().any(|sub| rel.starts_with(sub));
    }
    false
}

pub(crate) fn is_pre_tool_noise_path(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let home_trimmed = home.trim_end_matches('/');
    let mut gemini_prefixes = vec!["/root/.gemini/".to_string()];
    let mut body_prefixes = vec!["/root/.agent-body/".to_string()];
    if !home_trimmed.is_empty() {
        gemini_prefixes.push(format!("{home_trimmed}/.gemini/"));
        body_prefixes.push(format!("{home_trimmed}/.agent-body/"));
    }
    let norm = canonicalize_with_existing_ancestor(path);
    const BODY_EPHEMERAL: &[&str] = &["rx_cache", "tmp/", "cache/", "logs/"];
    const GEMINI_EPHEMERAL: &[&str] = &["antigravity/brain/", "antigravity-cli/brain/", "tmp/"];

    for p in &body_prefixes {
        if is_ephemeral_under_root(&norm, p, BODY_EPHEMERAL) {
            return true;
        }
    }
    for p in &gemini_prefixes {
        if is_ephemeral_under_root(&norm, p, GEMINI_EPHEMERAL) {
            return true;
        }
    }
    false
}

pub(crate) fn extract_tool_file_path(args: &Value) -> &str {
    for key in ["Path", "path", "file_path", "TargetFile", "AbsolutePath"] {
        if let Some(s) = args.get(key).and_then(|v| v.as_str()).map(str::trim) {
            if !s.is_empty() {
                return s;
            }
        }
    }
    ""
}

pub(crate) fn check_resolved_path_policy(
    raw_path: &str,
    cwd: Option<&str>,
    read_only: bool,
) -> Option<&'static str> {
    if raw_path.trim().is_empty() {
        return None;
    }
    let checker: fn(&str) -> Option<&'static str> = if read_only {
        crate::hooks::shell_guard::check_credential_read_path
    } else {
        crate::hooks::shell_guard::check_critical_path
    };
    if let Some(desc) = checker(raw_path) {
        return Some(desc);
    }
    let norm = crate::hooks::shell_guard::normalize_shell_path(raw_path, cwd);
    if let Some(desc) = checker(&norm) {
        return Some(desc);
    }
    let norm_path = std::path::Path::new(&norm);
    if let Ok(canon) = std::fs::canonicalize(norm_path) {
        if let Some(desc) = checker(&canon.to_string_lossy()) {
            return Some(desc);
        }
    } else if let Some(parent) = norm_path.parent() {
        if let (Ok(canon_parent), Some(fname)) =
            (std::fs::canonicalize(parent), norm_path.file_name())
        {
            let resolved = canon_parent.join(fname);
            if let Some(desc) = checker(&resolved.to_string_lossy()) {
                return Some(desc);
            }
        }
    }
    None
}

pub(crate) fn is_noise_path(path: &str) -> bool {
    let norm = canonicalize_with_existing_ancestor(path);
    path.starts_with("/tmp/")
        || path.starts_with("/var/tmp/")
        || path.starts_with("/private/tmp/")
        || path.starts_with("/private/var/tmp/")
        || norm.starts_with("/tmp/")
        || norm.starts_with("/var/tmp/")
        || norm.starts_with("/private/tmp/")
        || norm.starts_with("/private/var/tmp/")
        || is_pre_tool_noise_path(path)
}

#[cfg(test)]
mod tests {
    use super::{
        detect_missing_curated_cli_in_command_with, extract_failure_text,
        format_missing_common_tools_hint_with,
    };
    use serde_json::json;

    #[test]
    fn test_extract_failure_text_skips_zero_exit_stdout_keywords() {
        let ok_grep = json!({
            "toolResult": {
                "exitCode": 0,
                "output": "src/hooks/diagnoser.rs: EADDRINUSE command not found"
            }
        });
        assert_eq!(extract_failure_text(&ok_grep), None);

        let nonzero_err = json!({
            "toolResult": {
                "exitCode": 127,
                "stderr": "zsh:1: command not found: gh"
            }
        });
        assert!(extract_failure_text(&nonzero_err)
            .unwrap_or_default()
            .contains("command not found: gh"));

        let missing_code_sig = json!({
            "toolResult": {
                "stderr": "Connection refused"
            }
        });
        assert_eq!(
            extract_failure_text(&missing_code_sig).as_deref(),
            Some("Connection refused")
        );
    }

    #[test]
    fn test_extract_failure_text_handles_string_exit_codes_and_truncation() {
        let ok_str = json!({
            "toolResponse": "Command exited with code 0.\nConnection refused\nzsh:1: command not found: rg"
        });
        assert_eq!(extract_failure_text(&ok_str), None);

        let truncated = json!({
            "toolResponse": "The tool's output was truncated due to being too long.\n... command not found ..."
        });
        assert_eq!(extract_failure_text(&truncated), None);

        let distill_ok = json!({
            "output": "some test stdout Connection refused\n[agent-body distill | exit=0 | lines=42]"
        });
        assert_eq!(extract_failure_text(&distill_ok), None);

        let err_127 = json!({
            "toolResponse": "Command exited with code 127.\nzsh:1: command not found: rg"
        });
        assert!(extract_failure_text(&err_127)
            .unwrap_or_default()
            .contains("command not found: rg"));

        let obj_stdout_ok = json!({
            "toolResponse": {
                "stdout": "Command exited with code 0.\nConnection refused"
            }
        });
        assert_eq!(extract_failure_text(&obj_stdout_ok), None);

        let raw_pg_err = json!({
            "toolResponse": "psql: error: connection to server at \"127.0.0.1\", port 5432 failed: Connection refused"
        });
        assert!(extract_failure_text(&raw_pg_err)
            .unwrap_or_default()
            .contains("Connection refused"));

        let quoted_data = json!({
            "toolResponse": "| 12 | command not found |\n\"Connection refused\"\n// ECONNREFUSED"
        });
        assert_eq!(extract_failure_text(&quoted_data), None);
    }

    #[test]
    fn test_missing_curated_cli_detection_and_session_hint() {
        let missing_rg_fd = |bin: &str| !matches!(bin, "rg" | "fd" | "jq");
        assert_eq!(
            detect_missing_curated_cli_in_command_with("rg -n foo src/", missing_rg_fd),
            Some(("rg", "grep -rn"))
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("FOO=1 rg foo", missing_rg_fd),
            Some(("rg", "grep -rn"))
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("cd /tmp && jq . a.json", missing_rg_fd),
            Some(("jq", "python3 -m json.tool"))
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("rg foo || grep -rn foo", missing_rg_fd),
            None
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("which rg", missing_rg_fd),
            None
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("echo rg", missing_rg_fd),
            None
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("grep -rn foo src/", missing_rg_fd),
            None
        );
        assert_eq!(
            detect_missing_curated_cli_in_command_with("rg -n foo src/", |_| true),
            None
        );

        assert_eq!(format_missing_common_tools_hint_with(|_| true), None);
        let hint = format_missing_common_tools_hint_with(|bin| bin == "jq")
            .expect("missing rg/fd hint");
        assert!(hint.contains("rg(用 grep -rn)"), "{}", hint);
        assert!(hint.contains("fd(用 find)"), "{}", hint);
        assert!(hint.chars().count() <= 80, "chars={}", hint.chars().count());
    }

    #[test]
    fn test_extract_head_tail_error_snippet_preserves_tail_keywords_and_utf8() {
        use super::extract_head_tail_error_snippet;

        let head = "Command exited with code 1.\n中文前置日志头说明";
        let noise_a = "常规输出行-没有错误。".repeat(80);
        let mid_key = "KeyError: 'missing_field'";
        let noise_b = "更多正常执行记录-中文边界测试。".repeat(80);
        let tail = "Parse error: near unexpected token\nFAILED tests/demo_case.py::test_x";
        let long_out = format!("{head}\n{noise_a}\n{mid_key}\n{noise_b}\n{tail}");

        let max_chars = 900;
        let snippet = extract_head_tail_error_snippet(&long_out, max_chars);
        assert!(
            snippet.chars().count() <= max_chars,
            "snippet len={} exceeded {}",
            snippet.chars().count(),
            max_chars
        );
        assert!(snippet.contains("Command exited with code 1."), "head missing: {snippet}");
        assert!(snippet.contains("中文前置日志头说明"), "utf8 head missing: {snippet}");
        assert!(snippet.contains("KeyError: 'missing_field'"), "mid KeyError missing: {snippet}");
        assert!(snippet.contains("Parse error:"), "tail Parse error missing: {snippet}");
        assert!(snippet.contains("FAILED tests/demo_case.py"), "tail FAILED missing: {snippet}");

        // 载荷超长时 extract_failure_text 也必须保留尾部报错
        let payload = json!({
            "toolResponse": long_out,
        });
        let extracted = extract_failure_text(&payload).expect("failure text");
        assert!(extracted.contains("FAILED tests/demo_case.py"), "tail lost in extract_failure_text: {extracted}");
        assert!(extracted.contains("KeyError: 'missing_field'"), "mid lost in extract_failure_text: {extracted}");
        assert!(extracted.chars().count() <= 1000);
    }

    #[test]
    fn test_is_benign_search_no_match_filters_only_clean_exit_1() {
        use super::is_benign_search_no_match;

        assert!(is_benign_search_no_match(
            "rg -n nonexistent src/",
            Some(1),
            "Command exited with code 1.\n"
        ));
        assert!(is_benign_search_no_match(
            "cd /repo && grep -rn foo src/ | head -n 20",
            Some(1),
            ""
        ));
        assert!(is_benign_search_no_match(
            "/usr/bin/rg pattern .",
            Some(1),
            "exitCode=1"
        ));
        // exit code 2 或包含真实 stderr 错误时不得过滤
        assert!(!is_benign_search_no_match(
            "rg -n foo missing.rs",
            Some(2),
            "rg: missing.rs: No such file or directory (os error 2)"
        ));
        assert!(!is_benign_search_no_match(
            "rg -n foo missing.rs",
            Some(1),
            "rg: missing.rs: No such file or directory (os error 2)"
        ));
        assert!(!is_benign_search_no_match(
            "grep -rn foo /root/secret",
            Some(1),
            "grep: /root/secret: Permission denied"
        ));
        // 复合命令末尾不是 rg/grep 时不得过滤
        assert!(!is_benign_search_no_match(
            "rg -n foo src/ && cargo test",
            Some(1),
            "Command exited with code 1."
        ));
    }

    #[test]
    fn test_wave5_unwraps_distill_shell_rg_as_benign_no_match() {
        use super::is_benign_search_no_match;
        assert!(is_benign_search_no_match(
            "agent-body distill --shell 'rg -n foo src/'",
            Some(1),
            "Command exited with code 1."
        ));
        assert!(is_benign_search_no_match(
            "agent-body distill --max-lines 50 --shell=\"grep -rn bar src/ | head -n 20\"",
            Some(1),
            "Command exited with code 1."
        ));
        assert!(!is_benign_search_no_match(
            "agent-body distill --shell 'cargo test --lib'",
            Some(1),
            "Command exited with code 1."
        ));
    }

    #[test]
    fn test_wave12_distill_search_list_with_nested_or_truncated_quotes() {
        use super::is_benign_search_no_match;
        assert!(is_benign_search_no_match(
            "agent-body distill --kind search_list --shell 'rg -n \"foo'bar\" src/",
            Some(1),
            "No output from the command."
        ));
        assert!(is_benign_search_no_match(
            "agent-body distill --kind=search_list --shell 'rg -n foo src/'",
            Some(1),
            "No output from the command."
        ));
        assert!(!is_benign_search_no_match(
            "agent-body distill --kind search_list --shell 'rg -n foo src/' > /tmp/out",
            Some(1),
            "Command exited with code 1."
        ));
    }

    #[test]
    fn wave20_extract_head_tail_prefers_bottom_fatal_lines_over_early_noise() {
        use super::extract_head_tail_error_snippet;
        let mut lines = vec!["Command exited with code 1.".to_string()];
        for i in 0..10 {
            lines.push(format!("== All failed summary table header #{i} with error label =="));
        }
        lines.push("filler output ".repeat(40));
        lines.push("error: unrecognized subcommand 'evolution'".to_string());
        lines.push("Traceback (most recent call last):".to_string());
        lines.push("  File \"<stdin>\", line 2, in <module>".to_string());
        lines.push("filler tail ".repeat(55));
        lines.push("json.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)".to_string());
        let raw = lines.join("\n");
        let snippet = extract_head_tail_error_snippet(&raw, 900);
        assert!(snippet.contains("Traceback (most recent call last):"), "snippet={snippet}");
        assert!(snippet.contains("error: unrecognized subcommand"), "snippet={snippet}");
    }
}
