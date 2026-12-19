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
            let matched_sig =
                exit_code.is_none() && FAILURE_SIGNATURES.iter().any(|sig| txt.contains(sig));
            if is_error || nonzero || matched_sig {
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
        } else if let Some(s) = val.as_str() {
            if FAILURE_SIGNATURES.iter().any(|sig| s.contains(sig)) {
                return Some(s.chars().take(800).collect());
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

pub(crate) fn is_pre_tool_noise_path(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let home_gemini = if home.is_empty() {
        String::new()
    } else {
        format!("{}/.gemini/", home.trim_end_matches('/'))
    };
    let home_body = if home.is_empty() {
        String::new()
    } else {
        format!("{}/.agent-body/", home.trim_end_matches('/'))
    };
    path.starts_with("/root/.gemini/")
        || path.starts_with("/root/.agent-body/")
        || (!home_gemini.is_empty() && path.starts_with(&home_gemini))
        || (!home_body.is_empty() && path.starts_with(&home_body))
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
    path.starts_with("/tmp/")
        || path.starts_with("/var/tmp/")
        || is_pre_tool_noise_path(path)
}

#[cfg(test)]
mod tests {
    use super::extract_failure_text;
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
}
