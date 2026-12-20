//! 跨三大脑（Antigravity / Claude Code / Codex）会话发现与 Codex JSONL 解析助手
//!
//! 自 `token_audit_helpers.rs` 拆分以维持单文件 <= 1,000 生产行卫生门禁。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::hooks::token_audit::AuditCacheState;
use crate::hooks::token_audit_helpers::{
    extract_target_hint, record_planner_tokens, record_tool_output, truncate_str,
};

pub(crate) fn normalize_brain_client(raw: &str) -> Option<String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "all" | "*" => None,
        "antigravity" | "agy" | "gemini" => Some("antigravity".to_string()),
        "claude" | "claude-code" | "claudecode" | "claude_code" => Some("claude".to_string()),
        "codex" | "openai-codex" | "openai" => Some("codex".to_string()),
        other => Some(other.to_string()),
    }
}

pub(crate) fn infer_brain_client_from_path(path: &Path) -> String {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("/.claude/") || lower.contains("\\.claude\\") || lower.contains("claude") {
        "claude".to_string()
    } else if lower.contains("/.codex/")
        || lower.contains("\\.codex\\")
        || lower.contains("rollout-")
    {
        "codex".to_string()
    } else if lower.contains(".system_generated") || lower.contains("antigravity") {
        "antigravity".to_string()
    } else {
        "generic".to_string()
    }
}

pub(crate) fn collect_claude_targets(roots: &[PathBuf]) -> Vec<(SystemTime, String, PathBuf, bool)> {
    let mut out = Vec::new();
    collect_jsonl_recursive(roots, &mut out, 4);
    out
}

pub(crate) fn collect_codex_targets(roots: &[PathBuf]) -> Vec<(SystemTime, String, PathBuf, bool)> {
    let mut out = Vec::new();
    collect_jsonl_recursive(roots, &mut out, 6);
    out
}

fn collect_jsonl_recursive(
    roots: &[PathBuf],
    out: &mut Vec<(SystemTime, String, PathBuf, bool)>,
    max_depth: usize,
) {
    fn walk(
        dir: &Path,
        depth: usize,
        max_depth: usize,
        out: &mut Vec<(SystemTime, String, PathBuf, bool)>,
    ) {
        if depth > max_depth {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for ent in entries.filter_map(|r| r.ok()) {
            let p = ent.path();
            if p.is_dir() {
                walk(&p, depth + 1, max_depth, out);
                continue;
            }
            let is_jsonl = p.extension().and_then(|e| e.to_str()) == Some("jsonl");
            if !is_jsonl {
                continue;
            }
            let mtime = p
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            let conv_id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown")
                .to_string();
            out.push((mtime, conv_id, p, true));
        }
    }
    for root in roots {
        if root.is_dir() {
            walk(root, 0, max_depth, out);
        }
    }
}

pub(crate) fn extract_text_or_blocks(val: Option<&Value>) -> String {
    let Some(v) = val else {
        return String::new();
    };
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(arr) = v.as_array() {
        let mut buf = String::new();
        for item in arr {
            if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(t);
            } else if let Some(s) = item.as_str() {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(s);
            }
        }
        return buf;
    }
    v.to_string()
}

pub(crate) fn apply_codex_event_msg(state: &mut AuditCacheState, payload: Option<&Value>) {
    let Some(p) = payload else {
        return;
    };
    match p.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "task_started" => {
            if let Some(w) = p.get("model_context_window").and_then(|x| x.as_u64()) {
                if w > 0 {
                    state.codex_context_window = w;
                }
            }
        }
        "user_message" => {
            let msg = p.get("message").and_then(|x| x.as_str()).unwrap_or("");
            state.user_turns = state.user_turns.saturating_add(1);
            state.user_input_bytes = state.user_input_bytes.saturating_add(msg.len() as u64);
        }
        "token_count" => {
            let Some(info) = p.get("info") else {
                return;
            };
            if let Some(w) = info.get("model_context_window").and_then(|x| x.as_u64()) {
                if w > 0 {
                    state.codex_context_window = w;
                }
            }
            if let Some(tot) = info.get("total_token_usage") {
                let tot_in = tot.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                let tot_cached = tot
                    .get("cached_input_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let tot_out = tot.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                let d_in = tot_in.saturating_sub(state.last_codex_total_input);
                let d_cached = tot_cached.saturating_sub(state.last_codex_total_cached);
                let d_out = tot_out.saturating_sub(state.last_codex_total_output);
                state.last_codex_total_input = state.last_codex_total_input.max(tot_in);
                state.last_codex_total_cached = state.last_codex_total_cached.max(tot_cached);
                state.last_codex_total_output = state.last_codex_total_output.max(tot_out);
                if d_in > 0 || d_cached > 0 || d_out > 0 {
                    // Codex input_tokens 已包含 cached_input_tokens，需扣减防止重复计费
                    let uncached = d_in.saturating_sub(d_cached);
                    record_planner_tokens(state, uncached, 0, d_cached, d_out);
                }
            } else if let Some(last) = info.get("last_token_usage") {
                let last_in = last.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                let last_cached = last
                    .get("cached_input_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let last_out = last.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                if last_in > 0 || last_cached > 0 || last_out > 0 {
                    let uncached = last_in.saturating_sub(last_cached);
                    record_planner_tokens(state, uncached, 0, last_cached, last_out);
                }
            }
            if let Some(last_in) = info
                .get("last_token_usage")
                .and_then(|x| x.get("input_tokens"))
                .and_then(|x| x.as_u64())
            {
                if last_in > 0 {
                    state.latest_context_tokens = last_in;
                    state.peak_context_tokens = state.peak_context_tokens.max(last_in);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn apply_codex_response_item(
    state: &mut AuditCacheState,
    step_idx: u64,
    payload: Option<&Value>,
) {
    let Some(p) = payload else {
        return;
    };
    match p.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "function_call" | "custom_tool_call" => {
            let name = p
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("codex_tool")
                .to_string();
            let raw_args = p.get("arguments").or_else(|| p.get("input"));
            let target = raw_args
                .and_then(|a| {
                    if let Some(s) = a.as_str() {
                        serde_json::from_str::<Value>(s)
                            .ok()
                            .map(|parsed| extract_target_hint(&name, &parsed))
                            .or_else(|| Some(truncate_str(s, 48)))
                    } else {
                        Some(extract_target_hint(&name, a))
                    }
                })
                .unwrap_or_default();
            state.pending_tool_queue.push_back((name, target));
            state.all_epochs.tool_calls_dispatched =
                state.all_epochs.tool_calls_dispatched.saturating_add(1);
            state.active_epoch.tool_calls_dispatched =
                state.active_epoch.tool_calls_dispatched.saturating_add(1);
        }
        "function_call_output" | "custom_tool_call_output" => {
            let (tool_name, target) = state
                .pending_tool_queue
                .pop_front()
                .unwrap_or_else(|| ("codex_tool".to_string(), String::new()));
            let content = extract_text_or_blocks(p.get("output"));
            record_tool_output(state, step_idx, &tool_name, &target, &content, false);
        }
        "web_search_call" => {
            let target = p
                .get("action")
                .and_then(|a| a.get("query"))
                .and_then(|q| q.as_str())
                .map(|s| truncate_str(s, 48))
                .unwrap_or_else(|| "web_search".to_string());
            state.all_epochs.tool_calls_dispatched =
                state.all_epochs.tool_calls_dispatched.saturating_add(1);
            state.active_epoch.tool_calls_dispatched =
                state.active_epoch.tool_calls_dispatched.saturating_add(1);
            record_tool_output(state, step_idx, "web_search_call", &target, "", false);
        }
        "reasoning" => {
            if let Some(arr) = p.get("summary").and_then(|x| x.as_array()) {
                for item in arr {
                    if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                        state.total_thinking_bytes =
                            state.total_thinking_bytes.saturating_add(t.len() as u64);
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::hooks::token_audit::{TokenAuditAnalyzer, TokenAuditOptions};
    use crate::hooks::token_guard::TokenGuardPolicy;

    #[test]
    fn test_token_audit_codex_jsonl_cumulative_diff() {
        let tmp = TempDir::new().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        let ledger_dir = tmp.path().join("ledger");
        let brain_dir = tmp.path().join("brain");
        let codex_dir = tmp.path().join("codex");
        fs::create_dir_all(&codex_dir).expect("mkdir codex");
        let rollout = codex_dir.join("rollout-2026-12-20-test.jsonl");
        let lines = [
            serde_json::json!({
                "type": "turn_context",
                "payload": { "model": "gpt-5.4" }
            }),
            serde_json::json!({
                "type": "event_msg",
                "payload": { "type": "task_started", "model_context_window": 272000 }
            }),
            serde_json::json!({
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "total_token_usage": {
                            "input_tokens": 10000,
                            "cached_input_tokens": 6000,
                            "output_tokens": 200
                        }
                    }
                }
            }),
            // Duplicate cumulative snapshot must NOT double-count
            serde_json::json!({
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "total_token_usage": {
                            "input_tokens": 10000,
                            "cached_input_tokens": 6000,
                            "output_tokens": 200
                        }
                    }
                }
            }),
            serde_json::json!({
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "total_token_usage": {
                            "input_tokens": 25000,
                            "cached_input_tokens": 18000,
                            "output_tokens": 500
                        }
                    }
                }
            }),
            serde_json::json!({
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "name": "exec_command",
                    "arguments": "{\"cmd\":\"cargo test\"}"
                }
            }),
            serde_json::json!({
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "output": "test result: ok.\n"
                }
            }),
        ];
        let mut raw = String::new();
        for v in &lines {
            raw.push_str(&v.to_string());
            raw.push('\n');
        }
        fs::write(&rollout, raw).expect("write codex jsonl");

        let analyzer = TokenAuditAnalyzer::with_dirs(&cache_dir, &ledger_dir, &brain_dir);
        let batch = analyzer
            .audit(
                &TokenAuditOptions {
                    path: Some(rollout),
                    ..TokenAuditOptions::default()
                },
                &TokenGuardPolicy::default(),
            )
            .expect("audit codex");
        let rep = &batch.sessions[0];
        assert_eq!(rep.brain_client, "codex");
        assert_eq!(rep.latest_model, "gpt-5.4");
        assert_eq!(rep.context_window_tokens, 272_000);
        assert_eq!(rep.latest_context_tokens, 15_000);
        assert_eq!(rep.all_epochs.planner_turns, 2);
        assert_eq!(rep.all_epochs.total_input_tokens, 7_000);
        assert_eq!(rep.all_epochs.total_cache_read_tokens, 18_000);
        assert_eq!(rep.all_epochs.total_output_tokens, 500);
        assert_eq!(rep.active_epoch.tools.len(), 1);
        assert_eq!(rep.active_epoch.tools[0].tool_name, "exec_command");
    }

    #[test]
    fn test_token_audit_claude_enhanced_fields() {
        let tmp = TempDir::new().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        let ledger_dir = tmp.path().join("ledger");
        let brain_dir = tmp.path().join("brain");
        let claude_dir = tmp.path().join(".claude").join("projects");
        fs::create_dir_all(&claude_dir).expect("mkdir claude");
        let jsonl = claude_dir.join("claude_enhanced.jsonl");
        let lines = [
            serde_json::json!({
                "type": "user",
                "message": { "content": "check architecture" }
            }),
            serde_json::json!({
                "type": "assistant",
                "message": {
                    "model": "claude-sonnet-4-5",
                    "usage": {
                        "input_tokens": 1000,
                        "cache_creation_input_tokens": 2500,
                        "cache_read_input_tokens": 4000,
                        "output_tokens": 120
                    },
                    "content": [
                        { "type": "thinking", "thinking": "inspect files" },
                        { "type": "tool_use", "name": "Read", "input": { "file_path": "/repo/src/lib.rs" } }
                    ]
                }
            }),
            serde_json::json!({
                "type": "user",
                "message": {
                    "content": [
                        {
                            "type": "tool_result",
                            "content": [
                                { "type": "text", "text": "pub fn ok() {}" },
                                { "type": "text", "text": "pub fn fine() {}" }
                            ]
                        }
                    ]
                }
            }),
        ];
        let mut raw = String::new();
        for v in &lines {
            raw.push_str(&v.to_string());
            raw.push('\n');
        }
        fs::write(&jsonl, raw).expect("write claude jsonl");

        let analyzer = TokenAuditAnalyzer::with_dirs(&cache_dir, &ledger_dir, &brain_dir);
        let batch = analyzer
            .audit(
                &TokenAuditOptions {
                    path: Some(jsonl),
                    ..TokenAuditOptions::default()
                },
                &TokenGuardPolicy::default(),
            )
            .expect("audit claude");
        let rep = &batch.sessions[0];
        assert_eq!(rep.brain_client, "claude");
        assert_eq!(rep.latest_model, "claude-sonnet-4-5");
        assert_eq!(rep.all_epochs.total_input_tokens, 1_000);
        assert_eq!(rep.all_epochs.total_cache_creation_tokens, 2_500);
        assert_eq!(rep.all_epochs.total_cache_read_tokens, 4_000);
        assert_eq!(rep.all_epochs.tool_calls_dispatched, 1);
        assert_eq!(rep.user_turns, 1);
        assert_eq!(rep.user_input_bytes, "check architecture".len() as u64);
        assert_eq!(rep.total_thinking_bytes, "inspect files".len() as u64);
        assert!(rep.active_epoch.total_tool_output_bytes > 0);
        assert_eq!(rep.active_epoch.tools[0].tool_name, "Read");
    }
}
