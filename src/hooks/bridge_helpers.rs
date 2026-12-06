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
            let nonzero = code_val
                .and_then(|v| v.as_i64())
                .map(|n| n != 0)
                .unwrap_or(false);
            let txt = obj
                .get("stderr")
                .or_else(|| obj.get("output"))
                .or_else(|| obj.get("error"))
                .or_else(|| obj.get("content"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if nonzero || FAILURE_SIGNATURES.iter().any(|sig| txt.contains(sig)) {
                let out = if txt.is_empty() {
                    format!("exitCode={}", code_val.map(|v| v.to_string()).unwrap_or_default())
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
