//! `TokenAuditAnalyzer` 确定性纯函数与增量解析/缓存助手
//!
//! 负责 transcript 路径选择、字节游标增量解析、`distill` 实测省流提取、
//! `ReadLedger` 拦截识别、纪元汇总与人类可读表格渲染。

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Result};
use serde_json::Value;

use crate::hooks::token_audit::{
    AuditCacheState, EpochAccumulator, EpochSummary, HeavyToolCall, TokenAuditBatchReport,
    TokenAuditReport, ToolAttributionItem,
};
use crate::hooks::token_audit_clients::{
    apply_codex_event_msg, apply_codex_response_item, extract_text_or_blocks,
    infer_brain_client_from_path,
};
use crate::hooks::watermark::{extract_context_tokens, ContextWatermarkTier};

const MAX_AUDIT_CACHE_FILES: usize = 100;
const BYTES_PER_TOKEN_EST: f64 = 3.5;

/// 格式化人类可读归因报表
pub fn format_batch_report_table(batch: &TokenAuditBatchReport) -> String {
    let mut out = String::new();
    for (idx, rep) in batch.sessions.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n------------------------------------------------------------------------------------------\n");
        }
        out.push_str(&format_single_report_table(rep));
    }
    if batch.sessions.len() > 1 {
        out.push_str(&format!(
            "\n[多会话汇总] 会话数={} | 总工具输出={} ({:.1} KB) | distill 精确实测省流={} B | ReadLedger 估算省流={} B (48B/行)\n",
            batch.scanned_sessions,
            batch.total_tool_output_bytes,
            batch.total_tool_output_bytes as f64 / 1024.0,
            batch.total_distill_saved_bytes,
            batch.total_read_ledger_est_saved_bytes
        ));
    }
    out
}

fn format_single_report_table(rep: &TokenAuditReport) -> String {
    let mut out = String::new();
    let src_tag = if rep.used_full_transcript {
        "transcript_full.jsonl"
    } else {
        "transcript.jsonl (truncated)"
    };
    let brain_label = if rep.brain_client.is_empty() {
        "unknown"
    } else {
        rep.brain_client.as_str()
    };
    out.push_str(&format!(
        "[agent-body TokenAudit] 大脑: {} | 会话: {} | 数据源: {} ({:.1} KB) | Cache命中: {}\n",
        brain_label,
        rep.conversation_id,
        src_tag,
        rep.file_size_bytes as f64 / 1024.0,
        if rep.cache_hit { "HIT(O(1))" } else { "UPDATED" }
    ));
    out.push_str(&format!(
        "  上下文水位: {} | 当前={} / {} tok ({:.1}%) | 峰值={} tok | Compact次数={} | PrefixCache命中率={:.1}% | 模型={}\n",
        rep.watermark_tier_zh,
        rep.latest_context_tokens,
        rep.context_window_tokens,
        rep.usage_pct,
        rep.peak_context_tokens,
        rep.checkpoint_count,
        rep.cache_hit_pct,
        rep.latest_model
    ));
    out.push_str(&format!(
        "  距下一档位余量: -> Compact 剩 {} tok | -> Emergency 剩 {} tok\n",
        rep.remaining_to_compact_tokens, rep.remaining_to_emergency_tokens
    ));

    out.push_str(&format!(
        "\n[当前活跃窗口 active_epoch] Planner轮次={} | 工具输出={} B (~{} tok)\n",
        rep.active_epoch.planner_turns,
        rep.active_epoch.total_tool_output_bytes,
        rep.active_epoch.total_tool_est_tokens
    ));
    append_tools_table(&mut out, &rep.active_epoch.tools);

    if rep.checkpoint_count > 0 {
        out.push_str(&format!(
            "\n[全会话累计 all_epochs] Planner轮次={} | 工具输出={} B (~{} tok)\n",
            rep.all_epochs.planner_turns,
            rep.all_epochs.total_tool_output_bytes,
            rep.all_epochs.total_tool_est_tokens
        ));
        append_tools_table(&mut out, &rep.all_epochs.tools);
    }

    let s = &rep.savings;
    out.push_str("\n[Agent Body 降本成效面板]\n");
    out.push_str(&format!(
        "  - distill 命令蒸馏 (精确实测): 命中 {} 次 | {} B -> {} B | 实测节省 {} B ({:.1}%)\n",
        s.distill_hits,
        s.distill_raw_bytes,
        s.distill_out_bytes,
        s.distill_saved_bytes,
        s.distill_saved_pct
    ));
    out.push_str(&format!(
        "  - ReadLedger 防重读 (估算口径 {}B/行): Transcript拦截={} / 账本记录读={} / 账本拦截={} | 省 {} 行 (~{} B)\n",
        s.read_ledger_bytes_per_line_assumption,
        s.read_ledger_hook_denies,
        s.read_ledger_recorded_reads,
        s.read_ledger_recorded_denies,
        s.read_ledger_est_saved_lines,
        s.read_ledger_est_saved_bytes
    ));
    out.push_str(&format!(
        "  - 结构骨架导览 (Outline): 注入 {} 次 ({} B) | TokenGuard阻断={} | 水位升档触发={}\n",
        s.outline_injections, s.outline_bytes, s.token_guard_denies, s.watermark_switches
    ));

    if !rep.heaviest_calls.is_empty() {
        out.push_str("\n[Top-5 最重单次工具载荷]\n");
        for item in &rep.heaviest_calls {
            out.push_str(&format!(
                "  - step={:<4} {:<16} {:>7} B (~{:>5} tok)  {}{}\n",
                item.step_index,
                item.tool_name,
                item.output_bytes,
                item.est_tokens,
                item.target,
                if item.truncated { " [TRUNCATED]" } else { "" }
            ));
        }
    }

    if !rep.recommendations.is_empty() {
        out.push_str("\n[确定性优化建议]\n");
        for rec in &rep.recommendations {
            out.push_str(&format!("  * {}\n", rec));
        }
    }
    out
}

fn append_tools_table(out: &mut String, tools: &[ToolAttributionItem]) {
    if tools.is_empty() {
        out.push_str("  (暂无工具输出记录)\n");
        return;
    }
    out.push_str(&format!(
        "  {:<22} {:>6} {:>11} {:>9} {:>7} {:>10}  {}\n",
        "TOOL", "CALLS", "BYTES", "EST_TOK", "SHARE%", "MAX_CALL", "TOP_TARGET"
    ));
    for t in tools {
        out.push_str(&format!(
            "  {:<22} {:>6} {:>11} {:>9} {:>6.1}% {:>10}  {}\n",
            truncate_str(&t.tool_name, 22),
            t.calls,
            t.output_bytes,
            t.est_tokens,
            t.share_pct,
            t.max_single_bytes,
            truncate_str(&t.top_target, 36)
        ));
    }
}

pub(crate) fn select_file_from_path(raw: &Path, compact_only: bool) -> Result<(PathBuf, bool)> {
    if raw.is_dir() {
        let candidates = [
            (raw.join("transcript_full.jsonl"), true),
            (raw.join("transcript.jsonl"), false),
            (
                raw.join(".system_generated")
                    .join("logs")
                    .join("transcript_full.jsonl"),
                true,
            ),
            (
                raw.join(".system_generated")
                    .join("logs")
                    .join("transcript.jsonl"),
                false,
            ),
        ];
        for (cand, is_full) in candidates {
            if is_full && compact_only {
                continue;
            }
            if cand.is_file() {
                return Ok((cand, is_full));
            }
        }
        bail!("目录下未发现 transcript_full.jsonl 或 transcript.jsonl: {:?}", raw);
    }
    if !raw.is_file() {
        bail!("指定路径不存在或非文件: {:?}", raw);
    }
    let name = raw.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == "transcript.jsonl" && !compact_only {
        let full = raw.with_file_name("transcript_full.jsonl");
        if full.is_file() {
            return Ok((full, true));
        }
    }
    Ok((raw.to_path_buf(), name == "transcript_full.jsonl"))
}

pub(crate) fn infer_conv_id_from_path(path: &Path) -> String {
    let comps: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    for (i, seg) in comps.iter().enumerate() {
        if seg == ".system_generated" && i >= 1 {
            return comps[i - 1].clone();
        }
    }
    let client = infer_brain_client_from_path(path);
    if client == "claude" || client == "codex" {
        if let Some(stem) = path
            .file_stem()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
        {
            return stem.to_string();
        }
    }
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("custom-transcript")
        .to_string()
}

pub(crate) fn process_transcript_from_offset(
    tp: &Path,
    state: &mut AuditCacheState,
    file_len: u64,
) -> Result<()> {
    let mut f = File::open(tp)?;
    f.seek(SeekFrom::Start(state.offset))?;
    let mut reader = BufReader::new(f);
    let mut consumed = state.offset;
    let mut buf: Vec<u8> = Vec::with_capacity(8192);

    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        consumed = consumed.saturating_add(n as u64);
        let text = String::from_utf8_lossy(&buf);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        apply_transcript_record(state, &v);
    }
    state.offset = consumed.min(file_len);
    Ok(())
}

fn apply_transcript_record(state: &mut AuditCacheState, v: &Value) {
    let ev_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let step_idx = v.get("step_index").and_then(|s| s.as_u64()).unwrap_or(0);

    match ev_type {
        "CHECKPOINT" => {
            state.checkpoint_count = state.checkpoint_count.saturating_add(1);
            state.active_epoch = EpochAccumulator::default();
            state.latest_context_tokens = 0;
            state.pending_tool_queue.clear();
        }
        "PLANNER_RESPONSE" => {
            let inp = v.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let cache = v
                .get("cache_read_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let out_tok = v.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            record_planner_tokens(state, inp, 0, cache, out_tok);

            if let Some(m) = v.get("model").and_then(|x| x.as_str()) {
                if !m.trim().is_empty() {
                    state.latest_model = m.to_string();
                }
            }
            if let Some(thinking) = v.get("thinking").and_then(|x| x.as_str()) {
                state.total_thinking_bytes = state
                    .total_thinking_bytes
                    .saturating_add(thinking.len() as u64);
            }

            state.pending_tool_queue.clear();
            if let Some(calls) = v.get("tool_calls").and_then(|x| x.as_array()) {
                for call in calls {
                    let name = call
                        .get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("unknown_tool")
                        .to_string();
                    let target = call
                        .get("args")
                        .map(|a| extract_target_hint(&name, a))
                        .unwrap_or_default();
                    state.pending_tool_queue.push_back((name, target));
                    state.all_epochs.tool_calls_dispatched =
                        state.all_epochs.tool_calls_dispatched.saturating_add(1);
                    state.active_epoch.tool_calls_dispatched =
                        state.active_epoch.tool_calls_dispatched.saturating_add(1);
                }
            }
        }
        "GENERIC" => {
            let (tool_name, target) = state
                .pending_tool_queue
                .pop_front()
                .unwrap_or_else(|| ("unknown_tool".to_string(), String::new()));
            let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
            let truncated = v
                .get("truncated_fields")
                .and_then(|x| x.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            record_tool_output(state, step_idx, &tool_name, &target, content, truncated);
        }
        "SYSTEM_MESSAGE" => {
            let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
            state.system_messages = state.system_messages.saturating_add(1);
            state.system_message_bytes = state
                .system_message_bytes
                .saturating_add(content.len() as u64);
            let trimmed = content.trim_start();
            if trimmed.starts_with("[agent-body 文件骨架导览]")
                || content
                    .lines()
                    .any(|l| l.trim_start().starts_with("[agent-body 文件骨架导览]"))
            {
                state.outline_injections = state.outline_injections.saturating_add(1);
                state.outline_bytes = state.outline_bytes.saturating_add(content.len() as u64);
            }
            if trimmed.starts_with("[agent-body 水位档位切换:")
                || content
                    .lines()
                    .any(|l| l.trim_start().starts_with("[agent-body 水位档位切换:"))
            {
                state.watermark_switches = state.watermark_switches.saturating_add(1);
            }
        }
        "USER_INPUT" => {
            let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
            state.user_turns = state.user_turns.saturating_add(1);
            state.user_input_bytes = state.user_input_bytes.saturating_add(content.len() as u64);
        }
        "assistant" => {
            if let Some(m) = v
                .get("message")
                .and_then(|m| m.get("model"))
                .and_then(|x| x.as_str())
            {
                if !m.trim().is_empty() {
                    state.latest_model = m.to_string();
                }
            }
            if let Some(ctx_tok) = extract_context_tokens(v) {
                let u = v
                    .get("message")
                    .and_then(|m| m.get("usage"))
                    .or_else(|| v.get("usage"));
                let cache_create = u
                    .and_then(|x| x.get("cache_creation_input_tokens"))
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let cache_read = u
                    .and_then(|x| x.get("cache_read_input_tokens"))
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                let base_inp = u
                    .and_then(|x| x.get("input_tokens"))
                    .and_then(|x| x.as_u64())
                    .unwrap_or(if cache_create == 0 && cache_read == 0 {
                        ctx_tok
                    } else {
                        0
                    });
                let out_tok = u
                    .and_then(|x| x.get("output_tokens"))
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                record_planner_tokens(state, base_inp, cache_create, cache_read, out_tok);
            }
            if let Some(arr) = v
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
            {
                for item in arr {
                    match item.get("type").and_then(|t| t.as_str()) {
                        Some("tool_use") => {
                            let name = item
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("unknown_tool")
                                .to_string();
                            let target = item
                                .get("input")
                                .map(|a| extract_target_hint(&name, a))
                                .unwrap_or_default();
                            state.pending_tool_queue.push_back((name, target));
                            state.all_epochs.tool_calls_dispatched =
                                state.all_epochs.tool_calls_dispatched.saturating_add(1);
                            state.active_epoch.tool_calls_dispatched =
                                state.active_epoch.tool_calls_dispatched.saturating_add(1);
                        }
                        Some("thinking") => {
                            if let Some(t) = item.get("thinking").and_then(|x| x.as_str()) {
                                state.total_thinking_bytes = state
                                    .total_thinking_bytes
                                    .saturating_add(t.len() as u64);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "tool_result" | "user" => {
            if ev_type == "tool_result" {
                let (tool_name, target) = state
                    .pending_tool_queue
                    .pop_front()
                    .unwrap_or_else(|| ("unknown_tool".to_string(), String::new()));
                let content = extract_text_or_blocks(v.get("content"));
                record_tool_output(state, step_idx, &tool_name, &target, &content, false);
            } else if let Some(msg_content) = v.get("message").and_then(|m| m.get("content")) {
                if let Some(s) = msg_content.as_str() {
                    if !s.is_empty() {
                        state.user_turns = state.user_turns.saturating_add(1);
                        state.user_input_bytes =
                            state.user_input_bytes.saturating_add(s.len() as u64);
                    }
                } else if let Some(arr) = msg_content.as_array() {
                    let mut saw_tool_result = false;
                    let mut user_text_bytes = 0u64;
                    for item in arr {
                        match item.get("type").and_then(|t| t.as_str()) {
                            Some("tool_result") => {
                                saw_tool_result = true;
                                let (tool_name, target) = state
                                    .pending_tool_queue
                                    .pop_front()
                                    .unwrap_or_else(|| ("unknown_tool".to_string(), String::new()));
                                let content = extract_text_or_blocks(item.get("content"));
                                record_tool_output(
                                    state, step_idx, &tool_name, &target, &content, false,
                                );
                            }
                            Some("text") => {
                                if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                                    user_text_bytes = user_text_bytes.saturating_add(t.len() as u64);
                                }
                            }
                            _ => {}
                        }
                    }
                    if !saw_tool_result && user_text_bytes > 0 {
                        state.user_turns = state.user_turns.saturating_add(1);
                        state.user_input_bytes =
                            state.user_input_bytes.saturating_add(user_text_bytes);
                    }
                }
            }
        }
        "turn_context" => {
            if let Some(m) = v
                .get("payload")
                .and_then(|p| p.get("model"))
                .and_then(|x| x.as_str())
            {
                if !m.trim().is_empty() {
                    state.latest_model = m.to_string();
                }
            }
        }
        "event_msg" => {
            apply_codex_event_msg(state, v.get("payload"));
        }
        "response_item" => {
            apply_codex_response_item(state, step_idx, v.get("payload"));
        }
        _ => {}
    }
}

pub(crate) fn record_planner_tokens(
    state: &mut AuditCacheState,
    inp: u64,
    cache_creation: u64,
    cache_read: u64,
    out_tok: u64,
) {
    let ctx = inp.saturating_add(cache_creation).saturating_add(cache_read);
    if ctx > 0 {
        state.latest_context_tokens = ctx;
        state.peak_context_tokens = state.peak_context_tokens.max(ctx);
    }
    for ep in [&mut state.all_epochs, &mut state.active_epoch] {
        ep.planner_turns = ep.planner_turns.saturating_add(1);
        ep.total_input_tokens = ep.total_input_tokens.saturating_add(inp);
        ep.total_cache_creation_tokens =
            ep.total_cache_creation_tokens.saturating_add(cache_creation);
        ep.total_cache_read_tokens = ep.total_cache_read_tokens.saturating_add(cache_read);
        ep.total_output_tokens = ep.total_output_tokens.saturating_add(out_tok);
    }
}

pub(crate) fn record_tool_output(
    state: &mut AuditCacheState,
    step_idx: u64,
    tool_name: &str,
    target: &str,
    content: &str,
    truncated: bool,
) {
    let bytes = content.len() as u64;
    for ep in [&mut state.all_epochs, &mut state.active_epoch] {
        ep.tool_outputs_recorded = ep.tool_outputs_recorded.saturating_add(1);
        ep.total_tool_output_bytes = ep.total_tool_output_bytes.saturating_add(bytes);
        if truncated {
            ep.truncated_tool_outputs = ep.truncated_tool_outputs.saturating_add(1);
        }
        let acc = ep.tools.entry(tool_name.to_string()).or_default();
        acc.calls = acc.calls.saturating_add(1);
        acc.output_bytes = acc.output_bytes.saturating_add(bytes);
        acc.max_single_bytes = acc.max_single_bytes.max(bytes);
        if truncated {
            acc.truncated_count = acc.truncated_count.saturating_add(1);
        }
        if !target.is_empty() && (acc.targets.contains_key(target) || acc.targets.len() < 24) {
            let entry = acc.targets.entry(target.to_string()).or_insert(0);
            *entry = entry.saturating_add(bytes);
        }
    }

    let is_read_or_edit = matches!(
        tool_name,
        "read_file" | "view_file" | "read" | "write_file" | "edit_file"
    );
    if !is_read_or_edit {
        for (raw_b, out_b) in extract_distill_savings_from_output(content) {
            state.distill_hits = state.distill_hits.saturating_add(1);
            state.distill_raw_bytes = state.distill_raw_bytes.saturating_add(raw_b);
            state.distill_out_bytes = state.distill_out_bytes.saturating_add(out_b);
        }
    }

    if is_hook_deny_output(content, "[agent-body ReadLedger]") {
        state.read_ledger_hook_denies = state.read_ledger_hook_denies.saturating_add(1);
    } else if is_hook_deny_output(content, "[agent-body 阻断]")
        || is_hook_deny_output(content, "[agent-body TokenGuard]")
    {
        state.token_guard_denies = state.token_guard_denies.saturating_add(1);
    }

    if bytes > 0 {
        state.heaviest_calls.push(HeavyToolCall {
            step_index: step_idx,
            tool_name: tool_name.to_string(),
            target: if target.is_empty() {
                "-".to_string()
            } else {
                target.to_string()
            },
            output_bytes: bytes,
            est_tokens: estimate_tokens(bytes),
            truncated,
        });
        state
            .heaviest_calls
            .sort_by_key(|a| std::cmp::Reverse(a.output_bytes));
        state.heaviest_calls.truncate(12);
    }
}

fn is_hook_deny_output(content: &str, marker: &str) -> bool {
    content.len() <= 1200
        && content.contains("tool call denied by pre-tool hook:")
        && content.contains(marker)
}

pub(crate) fn extract_distill_savings_from_output(content: &str) -> Vec<(u64, u64)> {
    let mut hits = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("[agent-body distill: ") else {
            continue;
        };
        let Some(raw_bytes) = parse_leading_u64(rest) else {
            continue;
        };
        let Some(arrow_pos) = rest.find(" -> ") else {
            continue;
        };
        let after_arrow = &rest[arrow_pos + 4..];
        let Some(out_bytes) = parse_leading_u64(after_arrow) else {
            continue;
        };
        if raw_bytes > 0 && out_bytes > 0 {
            hits.push((raw_bytes, out_bytes));
        }
    }
    hits
}

fn parse_leading_u64(s: &str) -> Option<u64> {
    let end = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if end == 0 {
        return None;
    }
    if !s[end..].starts_with('B') {
        return None;
    }
    s[..end].parse::<u64>().ok()
}

pub(crate) fn extract_target_hint(tool_name: &str, args: &Value) -> String {
    if let Some(p) = args
        .get("Path")
        .or_else(|| args.get("AbsolutePath"))
        .or_else(|| args.get("path"))
        .or_else(|| args.get("file_path"))
        .and_then(|v| v.as_str())
    {
        return short_path_tail(p);
    }
    if let Some(cmd) = args
        .get("CommandLine")
        .or_else(|| args.get("command"))
        .and_then(|v| v.as_str())
    {
        let single: String = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
        return truncate_str(&single, 48);
    }
    if let Some(q) = args
        .get("Query")
        .or_else(|| args.get("query"))
        .or_else(|| args.get("url"))
        .and_then(|v| v.as_str())
    {
        return truncate_str(q, 48);
    }
    if let Some(arr) = args.get("steps").and_then(|v| v.as_array()) {
        return format!("{} steps", arr.len());
    }
    tool_name.to_string()
}

fn short_path_tail(raw: &str) -> String {
    let clean = raw.replace('\\', "/");
    let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        format!("{}/{}", parts[parts.len() - 2], parts[parts.len() - 1])
    } else if let Some(last) = parts.last() {
        (*last).to_string()
    } else {
        raw.to_string()
    }
}

pub(crate) fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let prefix: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{}...", prefix)
}

pub(crate) fn summarize_epoch(acc: &EpochAccumulator) -> EpochSummary {
    let total_bytes = acc.total_tool_output_bytes;
    let mut items: Vec<ToolAttributionItem> = acc
        .tools
        .iter()
        .map(|(name, t)| {
            let share = if total_bytes > 0 {
                round1((t.output_bytes as f64 / total_bytes as f64) * 100.0)
            } else {
                0.0
            };
            let top_target = t
                .targets
                .iter()
                .max_by_key(|(_, bytes)| *bytes)
                .map(|(k, _)| k.clone())
                .unwrap_or_else(|| "-".to_string());
            ToolAttributionItem {
                tool_name: name.clone(),
                calls: t.calls,
                output_bytes: t.output_bytes,
                est_tokens: estimate_tokens(t.output_bytes),
                share_pct: share,
                max_single_bytes: t.max_single_bytes,
                truncated_count: t.truncated_count,
                top_target,
            }
        })
        .collect();
    items.sort_by_key(|a| std::cmp::Reverse(a.output_bytes));

    EpochSummary {
        planner_turns: acc.planner_turns,
        total_input_tokens: acc.total_input_tokens,
        total_cache_creation_tokens: acc.total_cache_creation_tokens,
        total_cache_read_tokens: acc.total_cache_read_tokens,
        total_output_tokens: acc.total_output_tokens,
        tool_calls_dispatched: acc.tool_calls_dispatched,
        tool_outputs_recorded: acc.tool_outputs_recorded,
        total_tool_output_bytes: total_bytes,
        total_tool_est_tokens: estimate_tokens(total_bytes),
        truncated_tool_outputs: acc.truncated_tool_outputs,
        tools: items,
    }
}

pub(crate) fn build_recommendations(
    active: &EpochSummary,
    tier: ContextWatermarkTier,
    usage_pct: f64,
    used_full: bool,
    heaviest: &[HeavyToolCall],
) -> Vec<String> {
    let mut recs = Vec::new();
    if !used_full && active.truncated_tool_outputs > 0 {
        recs.push(format!(
            "当前读取为截断版 transcript.jsonl（{} 条被截断），建议用同目录 transcript_full.jsonl 获取完整字节口径。",
            active.truncated_tool_outputs
        ));
    }
    if let Some(top) = active.tools.first() {
        if top.share_pct >= 50.0 {
            recs.push(format!(
                "活跃窗口大头工具为 `{}`（占比 {:.1}%，{} B，最大目标 `{}`），建议优先切片/蒸馏或以 `codegraph` 替代泛读。",
                top.tool_name, top.share_pct, top.output_bytes, top.top_target
            ));
        }
    }
    if tier >= ContextWatermarkTier::Compact {
        recs.push(format!(
            "当前上下文已达 {:.1}%（{}），Hook 守卫已自动开启紧凑降本档位；必要时可执行 `/compact` 清理窗口。",
            usage_pct,
            tier.label_zh()
        ));
    }
    if let Some(h) = heaviest.first() {
        if h.output_bytes >= 20 * 1024 {
            recs.push(format!(
                "单次最重载荷 step={} `{}` ({}) 达 {} B，建议检查是否可用精准行范围或过滤参数缩小返回。",
                h.step_index, h.tool_name, h.target, h.output_bytes
            ));
        }
    }
    recs
}

pub(crate) fn estimate_tokens(bytes: u64) -> u64 {
    ((bytes as f64) / BYTES_PER_TOKEN_EST).round() as u64
}

pub(crate) fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub(crate) fn load_audit_cache(path: &Path) -> AuditCacheState {
    let Ok(raw) = fs::read_to_string(path) else {
        return AuditCacheState::default();
    };
    serde_json::from_str::<AuditCacheState>(&raw).unwrap_or_default()
}

pub(crate) fn save_audit_cache(base_dir: &Path, path: &Path, state: &AuditCacheState) {
    if let Err(e) = fs::create_dir_all(base_dir) {
        eprintln!("[TokenAudit][WARN] 创建审计缓存目录失败 ({:?}): {}", base_dir, e);
        return;
    }
    if !path.exists() {
        prune_old_audit_caches(base_dir, MAX_AUDIT_CACHE_FILES);
    }
    let Ok(json_text) = serde_json::to_string(state) else {
        return;
    };
    let tmp_path = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(e) = fs::write(&tmp_path, json_text) {
        eprintln!("[TokenAudit][WARN] 写入审计临时缓存失败 ({:?}): {}", tmp_path, e);
        return;
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        eprintln!("[TokenAudit][WARN] 原子替换审计缓存失败 ({:?}): {}", path, e);
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!("[TokenAudit][WARN] 清理临时缓存失败 ({:?}): {}", tmp_path, rm_err);
        }
    }
}

fn prune_old_audit_caches(dir: &Path, keep_max: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|res| res.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".audit_cache.json"))
                .unwrap_or(false)
        })
        .map(|p| {
            let mtime = p
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            (mtime, p)
        })
        .collect();
    if files.len() < keep_max {
        return;
    }
    files.sort_by_key(|(t, _)| *t);
    let remove_count = files.len().saturating_sub(keep_max.saturating_sub(1));
    for (_, path) in files.into_iter().take(remove_count) {
        if let Err(e) = fs::remove_file(&path) {
            eprintln!("[TokenAudit][WARN] 淘汰旧审计缓存失败 ({:?}): {}", path, e);
        }
    }
}
