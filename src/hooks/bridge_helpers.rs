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

fn evaluate_text_failure(s: &str) -> Option<String> {
    match parse_explicit_text_exit_code(s) {
        Some(0) => None,
        Some(_) => Some(s.chars().take(800).collect()),
        None => {
            if is_truncated_tool_wrapper(s) {
                None
            } else if matches_failure_signature_line(s) {
                Some(s.chars().take(800).collect())
            } else {
                None
            }
        }
    }
}

/// 从 Hook `post_tool` / 工具响应载荷中提取失败摘要（截断至 800 字符）。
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
                return Some(txt.chars().take(800).collect());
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
                    txt.chars().take(800).collect()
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
}
