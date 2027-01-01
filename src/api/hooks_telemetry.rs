//! Hooks 遥测脱敏与目标指纹辅助函数（从 `api::hooks` 拆分，保持生产文件 <= 1000L）。

use serde_json::Value;
use sha2::{Digest, Sha256};

/// 目标元数据：(前 120 字符截断 target_id, 归一化 SHA-256 前 16 hex 指纹, 是否被截断)。
pub(super) fn build_target_meta(full_target: &str) -> (String, String, bool) {
    let truncated = full_target.chars().count() > 120;
    let hash = compute_target_hash(full_target);
    let target_id: String = full_target.chars().take(120).collect();
    (target_id, hash, truncated)
}

/// 对空白归一化后的完整目标串计算 SHA-256 前 8 字节（16 位小写 hex）。
pub(super) fn compute_target_hash(raw: &str) -> String {
    let norm = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if norm.is_empty() {
        return String::new();
    }
    let digest = Sha256::digest(norm.as_bytes());
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(super) fn mask_home_and_redact(raw: &str) -> String {
    let redacted = crate::scanner::metadata::SecretRedactor::redact_preserving_newlines(raw);
    let home = crate::config::home_dir().to_string_lossy().to_string();
    if home.len() > 1 {
        redacted.replace(&home, "<HOME>")
    } else {
        redacted
    }
}

pub(super) fn parse_exit_code(err_str: &str) -> Option<i64> {
    let lower = err_str.to_ascii_lowercase();
    for pat in ["exited with code ", "exit code ", "exitcode="] {
        if let Some(pos) = lower.find(pat) {
            let rest = lower[pos + pat.len()..].trim_start();
            let digits: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '-')
                .collect();
            if let Ok(code) = digits.parse::<i64>() {
                return Some(code);
            }
        }
    }
    None
}

fn build_error_snippet(err_str: &str) -> String {
    const MAX_AUDIT_ERROR_SNIPPET_CHARS: usize = 800;
    if err_str.trim().is_empty() {
        return String::new();
    }
    let prepared = if err_str.len() <= 64 * 1024 {
        mask_home_and_redact(err_str)
    } else {
        let pre = crate::hooks::bridge_helpers::extract_head_tail_error_snippet(
            err_str,
            MAX_AUDIT_ERROR_SNIPPET_CHARS * 2,
        );
        mask_home_and_redact(&pre)
    };
    crate::hooks::bridge_helpers::extract_head_tail_error_snippet(
        &prepared,
        MAX_AUDIT_ERROR_SNIPPET_CHARS,
    )
}

fn build_command_skeleton(args: &Value) -> Option<String> {
    let raw = args
        .get("command")
        .or_else(|| args.get("CommandLine"))
        .and_then(|v| v.as_str())?;
    let mut parts = Vec::new();
    for tok in raw.split_whitespace().take(10) {
        if let Some((k, _)) = tok.split_once('=') {
            let ku = k.to_ascii_uppercase();
            if ["TOKEN", "KEY", "SECRET", "PASS", "PWD", "AUTH", "CREDENTIAL"]
                .iter()
                .any(|s| ku.contains(s))
            {
                parts.push(format!("{k}=<REDACTED>"));
                continue;
            }
        }
        let cleaned = if (tok.starts_with('"') && tok.ends_with('"'))
            || (tok.starts_with('\'') && tok.ends_with('\''))
        {
            "<STR>".to_string()
        } else {
            tok.to_string()
        };
        parts.push(cleaned);
    }
    if parts.is_empty() {
        return None;
    }
    let skel = mask_home_and_redact(&parts.join(" "));
    Some(skel.chars().take(160).collect())
}

pub(super) fn build_failure_telemetry_delta(args: &Value, err_str: &str) -> Value {
    let mut delta = serde_json::Map::new();
    delta.insert(
        "error_snippet".to_string(),
        Value::String(build_error_snippet(err_str)),
    );
    if let Some(skel) = build_command_skeleton(args) {
        delta.insert("command_skeleton".to_string(), Value::String(skel));
    }
    if let Some(code) = parse_exit_code(err_str) {
        delta.insert("exit_code".to_string(), Value::from(code));
    }
    if let Some(target) = args
        .get("path")
        .or_else(|| args.get("file_path"))
        .or_else(|| args.get("target"))
        .and_then(|v| v.as_str())
    {
        delta.insert(
            "target_hint".to_string(),
            Value::String(mask_home_and_redact(target)),
        );
    }
    Value::Object(delta)
}
