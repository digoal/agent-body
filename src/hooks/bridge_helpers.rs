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
    for key in ["toolResult", "response", "result", "output"] {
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
