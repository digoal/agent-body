//! 离线 Transcript 回放 A/B Benchmark 纯函数与多格式解析助手
//!
//! 从未截断 `transcript_full.jsonl`（兼容 `transcript.jsonl` 与 Claude JSONL）解析完整调用链，
//! 提取真实命令输出正文、退化退出码、`read_file` 行区间布局与失败堆栈锚点，并渲染中文对比报表。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hooks::read_ledger_helpers::extract_read_path;
use crate::hooks::replay_bench::{ReplayBenchBatchReport, ReplayPolicyStats, ReplaySessionReport};
use crate::hooks::token_audit_clients::extract_text_or_blocks;
use crate::hooks::token_audit_helpers::{extract_target_hint, round1};
use crate::hooks::watermark::extract_context_tokens;

const BYTES_PER_TOKEN_EST: f64 = 3.5;

/// 多客户端聚合回放汇总
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayClientSummary {
    pub brain_client: String,
    pub sessions: usize,
    pub tool_executions: usize,
    pub baseline_bytes: u64,
    pub static_net_bytes: u64,
    pub dynamic_net_bytes: u64,
    pub dynamic_saved_bytes: u64,
    pub dynamic_saved_pct: f64,
    pub failure_stack_preservation_pct: f64,
    #[serde(default)]
    pub cross_session_reuse_hits: usize,
    #[serde(default)]
    pub cross_session_net_saved_bytes: u64,
}

/// 跨会话连续性诊断（量化多会话之间未发生编辑却重复读取同一文件的字节开销）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CrossSessionContinuityStats {
    pub unique_files_read: usize,
    pub cross_session_reread_files: usize,
    pub cross_session_repeat_reads: usize,
    pub cross_session_repeat_read_bytes: u64,
    #[serde(default)]
    pub cross_session_reused_hits: usize,
    #[serde(default)]
    pub cross_session_reused_saved_bytes: u64,
    #[serde(default)]
    pub cross_session_digest_overhead_bytes: u64,
    #[serde(default)]
    pub cross_session_net_saved_bytes: u64,
}

#[derive(Debug, Clone)]
struct PendingToolCall {
    id: Option<String>,
    name: String,
    args: Value,
}

fn pop_matching_pending(
    pending: &mut VecDeque<PendingToolCall>,
    call_id: Option<&str>,
) -> (String, Value) {
    if let Some(id) = call_id.filter(|s| !s.is_empty()) {
        if let Some(pos) = pending
            .iter()
            .position(|entry| entry.id.as_deref() == Some(id))
        {
            if let Some(entry) = pending.remove(pos) {
                return (entry.name, entry.args);
            }
        }
    }
    pending
        .pop_front()
        .map(|entry| (entry.name, entry.args))
        .unwrap_or_else(|| ("unknown_tool".to_string(), json!({})))
}

fn parse_tool_args_value(raw: Option<&Value>) -> Value {
    let Some(v) = raw else {
        return json!({});
    };
    if let Some(s) = v.as_str() {
        serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({ "cmd": s }))
    } else if v.is_object() {
        v.clone()
    } else {
        json!({})
    }
}

pub(crate) fn is_command_tool_name(lower: &str) -> bool {
    matches!(
        lower,
        "run_command"
            | "bash"
            | "exec"
            | "shell"
            | "exec_command"
            | "shell_command"
            | "container.exec"
            | "local_shell_call"
    )
}

pub(crate) fn is_edit_tool_name(lower: &str) -> bool {
    matches!(
        lower,
        "write_file" | "edit_file" | "write" | "edit" | "apply_patch"
    )
}

/// 回放事件流条目
#[derive(Debug, Clone)]
pub(crate) enum ReplayEvent {
    Checkpoint,
    PlannerTurn {
        context_tokens: u64,
    },
    ToolExecution {
        step_index: u64,
        tool_name: String,
        args: Value,
        output: String,
    },
}

/// 从 `read_file` 记录正文与参数解析出的行区间布局
#[derive(Debug, Clone)]
pub(crate) struct ReadOutputLayout {
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    header_bytes: usize,
    line_byte_lens: Vec<usize>,
}

impl ReadOutputLayout {
    /// 精确计算截取 `[slice_start..=slice_end]` 的真实输出字节数（含头部元数据字节）
    pub(crate) fn slice_lines_bytes(&self, slice_start: usize, slice_end: usize) -> usize {
        if self.line_byte_lens.is_empty() {
            return self.header_bytes;
        }
        let s = slice_start.max(self.start_line);
        let e = slice_end.min(self.end_line);
        if e < s {
            return self.header_bytes;
        }
        let max_idx = self.line_byte_lens.len() - 1;
        let from_idx = s.saturating_sub(self.start_line);
        if from_idx > max_idx {
            return self.header_bytes;
        }
        let to_idx = e.saturating_sub(self.start_line).min(max_idx);
        let body_bytes: usize = self.line_byte_lens[from_idx..=to_idx].iter().sum();
        self.header_bytes.saturating_add(body_bytes)
    }

    pub(crate) fn observed_lines(&self) -> usize {
        self.line_byte_lens.len()
    }
}

/// 从 transcript 文件解析按时间顺序排列的回放事件流（零 SQLite、零磁盘副作用）
pub(crate) fn parse_transcript_events(tp: &Path) -> Result<Vec<ReplayEvent>> {
    let f = File::open(tp)?;
    let mut reader = BufReader::new(f);
    let mut events = Vec::new();
    let mut pending: VecDeque<PendingToolCall> = VecDeque::new();
    let mut raw_buf = Vec::with_capacity(8192);
    let mut synthetic_step = 0u64;

    let next_step = |v: &Value, syn: &mut u64| -> u64 {
        if let Some(s) = v.get("step_index").and_then(|s| s.as_u64()) {
            *syn = (*syn).max(s);
            s
        } else {
            *syn = syn.saturating_add(1);
            *syn
        }
    };

    loop {
        raw_buf.clear();
        let n = reader.read_until(b'\n', &mut raw_buf)?;
        if n == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&raw_buf);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let ev_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");

        match ev_type {
            "CHECKPOINT" | "summary" | "compacted" => {
                pending.clear();
                events.push(ReplayEvent::Checkpoint);
            }
            "system"
                if v.get("subtype").and_then(|s| s.as_str()) == Some("compact_boundary") =>
            {
                pending.clear();
                events.push(ReplayEvent::Checkpoint);
            }
            "PLANNER_RESPONSE" => {
                if let Some(ctx_tok) = extract_context_tokens(&v) {
                    events.push(ReplayEvent::PlannerTurn {
                        context_tokens: ctx_tok,
                    });
                }
                pending.clear();
                if let Some(calls) = v.get("tool_calls").and_then(|c| c.as_array()) {
                    for call in calls {
                        let name = call
                            .get("name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("unknown_tool")
                            .to_string();
                        let id = call
                            .get("id")
                            .and_then(|x| x.as_str())
                            .map(str::to_string);
                        let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
                        pending.push_back(PendingToolCall { id, name, args });
                    }
                }
            }
            "GENERIC" => {
                let step_idx = next_step(&v, &mut synthetic_step);
                let (tool_name, args) = pop_matching_pending(&mut pending, None);
                let output = extract_text_or_blocks(v.get("content"));
                events.push(ReplayEvent::ToolExecution {
                    step_index: step_idx,
                    tool_name,
                    args,
                    output,
                });
            }
            "assistant" => {
                if let Some(ctx_tok) = extract_context_tokens(&v) {
                    events.push(ReplayEvent::PlannerTurn {
                        context_tokens: ctx_tok,
                    });
                }
                if let Some(arr) = v
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_array())
                {
                    for item in arr {
                        if item.get("type").and_then(|t| t.as_str()) == Some("tool_use") {
                            let id = item
                                .get("id")
                                .and_then(|x| x.as_str())
                                .map(str::to_string);
                            let name = item
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("unknown_tool")
                                .to_string();
                            let args = item.get("input").cloned().unwrap_or_else(|| json!({}));
                            pending.push_back(PendingToolCall { id, name, args });
                        }
                    }
                }
            }
            "tool_result" | "user" => {
                if ev_type == "tool_result" {
                    let step_idx = next_step(&v, &mut synthetic_step);
                    let call_id = v.get("tool_use_id").and_then(|x| x.as_str());
                    let (tool_name, args) = pop_matching_pending(&mut pending, call_id);
                    let output = extract_text_or_blocks(v.get("content"));
                    events.push(ReplayEvent::ToolExecution {
                        step_index: step_idx,
                        tool_name,
                        args,
                        output,
                    });
                } else if let Some(arr) = v
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(|c| c.as_array())
                {
                    for item in arr {
                        if item.get("type").and_then(|t| t.as_str()) == Some("tool_result") {
                            let step_idx = next_step(&v, &mut synthetic_step);
                            let call_id = item.get("tool_use_id").and_then(|x| x.as_str());
                            let (tool_name, args) = pop_matching_pending(&mut pending, call_id);
                            let output = extract_text_or_blocks(item.get("content"));
                            events.push(ReplayEvent::ToolExecution {
                                step_index: step_idx,
                                tool_name,
                                args,
                                output,
                            });
                        }
                    }
                }
            }
            "event_msg" => {
                if let Some(p) = v.get("payload") {
                    match p.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                        "context_compacted" | "compacted" => {
                            pending.clear();
                            events.push(ReplayEvent::Checkpoint);
                        }
                        "token_count" => {
                            let ctx_tok = p
                                .pointer("/info/last_token_usage/input_tokens")
                                .and_then(|x| x.as_u64())
                                .filter(|n| *n > 0)
                                .or_else(|| {
                                    p.pointer("/info/total_token_usage/input_tokens")
                                        .and_then(|x| x.as_u64())
                                        .filter(|n| *n > 0)
                                });
                            if let Some(tokens) = ctx_tok {
                                events.push(ReplayEvent::PlannerTurn {
                                    context_tokens: tokens,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            "response_item" => {
                if let Some(p) = v.get("payload") {
                    match p.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                        "compacted" => {
                            pending.clear();
                            events.push(ReplayEvent::Checkpoint);
                        }
                        "function_call" | "custom_tool_call" => {
                            let id = p
                                .get("call_id")
                                .or_else(|| p.get("id"))
                                .and_then(|x| x.as_str())
                                .map(str::to_string);
                            let name = p
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("codex_tool")
                                .to_string();
                            let args =
                                parse_tool_args_value(p.get("arguments").or_else(|| p.get("input")));
                            pending.push_back(PendingToolCall { id, name, args });
                        }
                        "function_call_output" | "custom_tool_call_output" => {
                            let step_idx = next_step(&v, &mut synthetic_step);
                            let call_id = p
                                .get("call_id")
                                .or_else(|| p.get("id"))
                                .and_then(|x| x.as_str());
                            let (tool_name, args) = pop_matching_pending(&mut pending, call_id);
                            let output = extract_text_or_blocks(p.get("output"));
                            events.push(ReplayEvent::ToolExecution {
                                step_index: step_idx,
                                tool_name,
                                args,
                                output,
                            });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    Ok(events)
}

/// 剥离多客户端（AGY / Codex JSON & 文本 / Claude Bash）命令输出外壳并提取真实退出码与正文
pub(crate) fn split_agy_command_output(raw: &str) -> (usize, i32, Cow<'_, str>) {
    // 1. AGY 外壳：`Command exited with code N` ... `Command output:\n<body>`
    let mut exit_code = 0i32;
    let mut pos = 0usize;
    let mut found_agy_marker = false;
    for segment in raw.split_inclusive('\n') {
        let trimmed = segment.trim();
        if let Some(rest) = trimmed.strip_prefix("Command exited with code ") {
            if let Ok(code) = rest.trim_end_matches('.').trim().parse::<i32>() {
                exit_code = code;
            }
        }
        pos = pos.saturating_add(segment.len());
        if trimmed == "Command output:" {
            found_agy_marker = true;
            break;
        }
    }
    if found_agy_marker {
        return (pos, exit_code, Cow::Borrowed(&raw[pos..]));
    }

    // 2. Codex JSON 封装：`{"output": "...", "metadata": {"exit_code": N}}`
    if raw.trim_start().starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(raw) {
            if let Some(body) = v.get("output").and_then(|o| o.as_str()) {
                let code = v
                    .pointer("/metadata/exit_code")
                    .and_then(|c| c.as_i64())
                    .unwrap_or(0) as i32;
                let hdr = raw.len().saturating_sub(body.len());
                return (hdr, code, Cow::Owned(body.to_string()));
            }
        }
    }

    // 3. Codex 文本外壳：`Chunk ID:` / `Wall time:` / `Process exited with code N` ... `Output:\n`
    let mut codex_pos = 0usize;
    let mut codex_exit = 0i32;
    let mut saw_codex_hdr = false;
    let mut found_output_marker = false;
    for segment in raw.split_inclusive('\n').take(12) {
        let trimmed = segment.trim();
        if trimmed.starts_with("Chunk ID:")
            || trimmed.starts_with("Wall time:")
            || trimmed.starts_with("Original token count:")
        {
            saw_codex_hdr = true;
        } else if let Some(rest) = trimmed.strip_prefix("Process exited with code ") {
            saw_codex_hdr = true;
            if let Ok(code) = rest.trim_end_matches('.').trim().parse::<i32>() {
                codex_exit = code;
            }
        }
        codex_pos = codex_pos.saturating_add(segment.len());
        if saw_codex_hdr && trimmed == "Output:" {
            found_output_marker = true;
            break;
        }
    }
    if found_output_marker {
        return (codex_pos, codex_exit, Cow::Borrowed(&raw[codex_pos..]));
    }

    // 4. Claude Bash 退出码首行：`Exit code N` 或 `Error: Exit code N`
    if let Some(first_seg) = raw.split_inclusive('\n').next() {
        let first_trim = first_seg.trim();
        let rest = first_trim
            .strip_prefix("Error: Exit code ")
            .or_else(|| first_trim.strip_prefix("Exit code "));
        if let Some(code_part) = rest {
            let num_str = code_part.split_whitespace().next().unwrap_or("");
            if let Ok(code) = num_str.trim_end_matches('.').parse::<i32>() {
                return (
                    first_seg.len(),
                    code,
                    Cow::Borrowed(&raw[first_seg.len()..]),
                );
            }
        }
    }

    (0, exit_code, Cow::Borrowed(raw))
}

/// 聚合多客户端汇总统计（按客户端名称字典序稳定输出）
pub(crate) fn aggregate_by_client(sessions: &[ReplaySessionReport]) -> Vec<ReplayClientSummary> {
    let mut map: BTreeMap<String, (ReplayClientSummary, usize, usize)> = BTreeMap::new();
    for s in sessions {
        let key = if s.brain_client.trim().is_empty() {
            "generic".to_string()
        } else {
            s.brain_client.clone()
        };
        let (sum, fail_total, fail_preserved) = map.entry(key.clone()).or_insert_with(|| {
            (
                ReplayClientSummary {
                    brain_client: key,
                    ..ReplayClientSummary::default()
                },
                0,
                0,
            )
        });
        sum.sessions = sum.sessions.saturating_add(1);
        sum.tool_executions = sum.tool_executions.saturating_add(s.tool_executions);
        sum.baseline_bytes = sum.baseline_bytes.saturating_add(s.baseline_bytes);
        sum.static_net_bytes = sum
            .static_net_bytes
            .saturating_add(s.static_normal.net_treatment_bytes);
        sum.dynamic_net_bytes = sum
            .dynamic_net_bytes
            .saturating_add(s.dynamic_watermark.net_treatment_bytes);
        sum.cross_session_reuse_hits = sum
            .cross_session_reuse_hits
            .saturating_add(s.dynamic_watermark.cross_session_reuse_hits);
        let cs_net = s
            .dynamic_watermark
            .cross_session_saved_bytes
            .saturating_sub(s.dynamic_watermark.cross_session_digest_overhead_bytes);
        sum.cross_session_net_saved_bytes =
            sum.cross_session_net_saved_bytes.saturating_add(cs_net);
        *fail_total = fail_total.saturating_add(s.dynamic_watermark.failure_anchor_total);
        *fail_preserved =
            fail_preserved.saturating_add(s.dynamic_watermark.failure_anchor_preserved);
    }
    map.into_values()
        .map(|(mut sum, fail_total, fail_preserved)| {
            sum.dynamic_saved_bytes = sum.baseline_bytes.saturating_sub(sum.dynamic_net_bytes);
            sum.dynamic_saved_pct = if sum.baseline_bytes > 0 {
                round1((sum.dynamic_saved_bytes as f64 / sum.baseline_bytes as f64) * 100.0)
            } else {
                0.0
            };
            sum.failure_stack_preservation_pct = if fail_total > 0 {
                round1((fail_preserved as f64 / fail_total as f64) * 100.0)
            } else {
                100.0
            };
            sum
        })
        .collect()
}

/// 统计跨会话重复读取（未在会话间被写入/编辑却被其他会话重复读取的文件与字节数）
pub(crate) fn compute_cross_session_continuity(
    session_events: &[(String, Vec<ReplayEvent>)],
    sessions: &[ReplaySessionReport],
) -> CrossSessionContinuityStats {
    let mut last_read_session: HashMap<String, String> = HashMap::new();
    let mut unique_files: HashSet<String> = HashSet::new();
    let mut reread_files: HashSet<String> = HashSet::new();
    let mut repeat_reads = 0usize;
    let mut repeat_bytes = 0u64;

    for (session_id, events) in session_events {
        for ev in events {
            let ReplayEvent::ToolExecution {
                tool_name,
                args,
                output,
                ..
            } = ev
            else {
                continue;
            };
            let lower = tool_name.trim().to_ascii_lowercase();
            if is_edit_tool_name(&lower) {
                if let Some(raw_p) = extract_read_path(args) {
                    last_read_session.remove(&raw_p.replace('\\', "/"));
                }
                continue;
            }
            if is_command_tool_name(&lower) {
                if let Some(raw_cmd) = args
                    .get("CommandLine")
                    .or_else(|| args.get("command"))
                    .or_else(|| args.get("cmd"))
                    .and_then(|v| v.as_str())
                {
                    for wt in crate::hooks::write_through::extract_shell_write_targets(raw_cmd, None) {
                        last_read_session.remove(&wt.replace('\\', "/"));
                    }
                }
                continue;
            }
            if matches!(lower.as_str(), "read_file" | "view_file" | "read") {
                if let Some(raw_p) = extract_read_path(args) {
                    let norm = raw_p.replace('\\', "/");
                    unique_files.insert(norm.clone());
                    if let Some(prev_sid) = last_read_session.get(&norm) {
                        if prev_sid != session_id {
                            reread_files.insert(norm.clone());
                            repeat_reads = repeat_reads.saturating_add(1);
                            repeat_bytes = repeat_bytes.saturating_add(output.len() as u64);
                        }
                    }
                    last_read_session.insert(norm, session_id.clone());
                }
            }
        }
    }

    let mut reused_hits = 0usize;
    let mut raw_saved = 0u64;
    let mut digest_oh = 0u64;
    for s in sessions {
        reused_hits = reused_hits.saturating_add(s.dynamic_watermark.cross_session_reuse_hits);
        raw_saved = raw_saved.saturating_add(s.dynamic_watermark.cross_session_saved_bytes);
        digest_oh = digest_oh.saturating_add(s.dynamic_watermark.cross_session_digest_overhead_bytes);
    }

    CrossSessionContinuityStats {
        unique_files_read: unique_files.len(),
        cross_session_reread_files: reread_files.len(),
        cross_session_repeat_reads: repeat_reads,
        cross_session_repeat_read_bytes: repeat_bytes,
        cross_session_reused_hits: reused_hits,
        cross_session_reused_saved_bytes: raw_saved,
        cross_session_digest_overhead_bytes: digest_oh,
        cross_session_net_saved_bytes: raw_saved.saturating_sub(digest_oh),
    }
}

/// 解析 `read_file` 输出的实际行区间与每行字节长度
pub(crate) fn parse_read_output_layout(raw: &str, args: &Value) -> ReadOutputLayout {
    let mut offset = 0usize;
    let mut header_bytes = 0usize;
    let mut parsed_range: Option<(usize, usize, usize)> = None;

    for segment in raw.split_inclusive('\n') {
        let trimmed = segment.trim();
        offset = offset.saturating_add(segment.len());
        if let Some(range) = parse_showing_or_partial_header(trimmed) {
            parsed_range = Some(range);
            header_bytes = offset;
            break;
        }
        if !trimmed.starts_with("Created At:")
            && !trimmed.starts_with("Completed At:")
            && !trimmed.is_empty()
        {
            break;
        }
    }

    let body = if parsed_range.is_some() {
        &raw[header_bytes..]
    } else {
        header_bytes = 0;
        raw
    };

    let line_byte_lens: Vec<usize> = if body.is_empty() {
        Vec::new()
    } else {
        body.split_inclusive('\n').map(str::len).collect()
    };
    let observed = line_byte_lens.len().max(1);

    let (start_line, end_line) = if let Some((s, e, _t)) = parsed_range {
        (s, e.max(s))
    } else {
        let arg_start = extract_u64_arg(args, &["StartLine", "start_line", "offset"])
            .unwrap_or(1)
            .max(1) as usize;
        let arg_end = extract_u64_arg(args, &["EndLine", "end_line"])
            .map(|e| (e as usize).max(arg_start))
            .unwrap_or_else(|| arg_start.saturating_add(observed).saturating_sub(1));
        (arg_start, arg_end)
    };

    ReadOutputLayout {
        start_line,
        end_line,
        header_bytes,
        line_byte_lens,
    }
}

fn parse_showing_or_partial_header(line: &str) -> Option<(usize, usize, usize)> {
    let prefix_rest = line
        .strip_prefix("Showing lines ")
        .or_else(|| line.strip_prefix("Partial read (lines "))?;
    let mut parts = prefix_rest.split(" of ");
    let range_part = parts.next()?.trim();
    let tail_part = parts.next()?.trim();
    let (s_str, e_str) = range_part.split_once('-')?;
    let start = s_str.trim().parse::<usize>().ok()?.max(1);
    let end = e_str.trim().parse::<usize>().ok()?.max(start);
    let digits: String = tail_part
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let total = digits.parse::<usize>().ok()?.max(end);
    Some((start, end, total))
}

fn extract_u64_arg(args: &Value, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = args.get(*k).and_then(|x| x.as_u64()) {
            return Some(v);
        }
    }
    None
}

/// 模拟 `awk 'NR<=max_lines'` 对独立 search/find 命令的输出裁剪字节数
pub(crate) fn simulate_awk_cap(body: &str, max_lines: usize) -> usize {
    let cap = max_lines.max(1);
    let mut total_lines = 0usize;
    let mut kept_bytes = 0usize;
    for seg in body.split_inclusive('\n') {
        total_lines += 1;
        if total_lines <= cap {
            kept_bytes = kept_bytes.saturating_add(seg.len());
        }
    }
    if total_lines > cap {
        kept_bytes.saturating_add(64)
    } else {
        kept_bytes
    }
}

/// 检测文本中是否包含构建/测试/运行失败关键锚点
pub(crate) fn has_failure_anchor(text: &str) -> bool {
    text.lines().any(|line| {
        let t = line.trim();
        t.contains("FAILED")
            || t.contains("panicked at")
            || t.starts_with("error[")
            || t.starts_with("error:")
            || t.contains("assertion failed")
            || t.contains("assertion `")
            || t.contains("Traceback (most recent call last)")
            || t.starts_with("Error:")
    })
}

pub(crate) fn estimate_tokens(bytes: u64) -> u64 {
    if bytes == 0 {
        0
    } else {
        ((bytes as f64) / BYTES_PER_TOKEN_EST).round() as u64
    }
}

pub(crate) fn summarize_target(tool_name: &str, args: &Value) -> String {
    let hint = extract_target_hint(tool_name, args);
    if hint.is_empty() {
        "-".to_string()
    } else {
        hint
    }
}

/// 格式化离线 Transcript 回放 A/B 对照人类可读报表
pub fn format_replay_batch_table(batch: &ReplayBenchBatchReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "[agent-body ReplayBench] 离线回放 {} 个历史会话 (ContextWindow={} tok | PrefixCache 100% 保持={})\n",
        batch.scanned_sessions, batch.context_window_tokens, batch.prefix_cache_preserved
    ));
    out.push_str(&format!(
        "  Baseline(裸跑总工具载荷):   {} B (~{} tok)\n",
        batch.total_baseline_bytes,
        estimate_tokens(batch.total_baseline_bytes)
    ));
    out.push_str(&format!(
        "  Static Normal(Phase 81+82): {} B (~{} tok) | 净省 {} B ({:.1}%)\n",
        batch.total_static_bytes,
        estimate_tokens(batch.total_static_bytes),
        batch.total_static_saved_bytes,
        batch.total_static_saved_pct
    ));
    out.push_str(&format!(
        "  Dynamic Watermark(+Ph83):   {} B (~{} tok) | 净省 {} B ({:.1}% | 较静态额外净省 {} B)\n",
        batch.total_dynamic_bytes,
        estimate_tokens(batch.total_dynamic_bytes),
        batch.total_dynamic_saved_bytes,
        batch.total_dynamic_saved_pct,
        batch.total_watermark_extra_saved_bytes
    ));
    out.push_str(&format!(
        "  失败堆栈保真率: {:.1}% | 提示：严格剔除重复计账（历史已蒸馏/已拦截条目分别按实测计账）\n",
        batch.overall_failure_stack_preservation_pct
    ));
    if !batch.by_client.is_empty() {
        out.push_str("  按客户端汇总:\n");
        for cs in &batch.by_client {
            out.push_str(&format!(
                "    - {:<12} 会话={} | 工具={} | Baseline={} B -> Dynamic={} B (省 {:.1}%) | 堆栈保真={:.1}%\n",
                cs.brain_client,
                cs.sessions,
                cs.tool_executions,
                cs.baseline_bytes,
                cs.dynamic_net_bytes,
                cs.dynamic_saved_pct,
                cs.failure_stack_preservation_pct
            ));
        }
    }
    if batch.cross_session.unique_files_read > 0 {
        out.push_str(&format!(
            "  跨会话连续性诊断: 独立文件={} | 跨会话重复读取文件={} ({} 次, {} B ~{} tok) | 跨会话摘要复用={}次(毛省{}B / 净省{}B ~{} tok)\n",
            batch.cross_session.unique_files_read,
            batch.cross_session.cross_session_reread_files,
            batch.cross_session.cross_session_repeat_reads,
            batch.cross_session.cross_session_repeat_read_bytes,
            estimate_tokens(batch.cross_session.cross_session_repeat_read_bytes),
            batch.cross_session.cross_session_reused_hits,
            batch.cross_session.cross_session_reused_saved_bytes,
            batch.cross_session.cross_session_net_saved_bytes,
            estimate_tokens(batch.cross_session.cross_session_net_saved_bytes)
        ));
    }

    for rep in &batch.sessions {
        out.push_str("\n------------------------------------------------------------------------------------------\n");
        out.push_str(&format_session_block(rep));
    }
    if !batch.auto_yield_recommendation.yield_targets.is_empty() {
        out.push_str(&format!(
            "\n{}\n",
            crate::hooks::auto_yield::format_auto_yield_recommendation_lines(
                &batch.auto_yield_recommendation
            )
            .join("\n")
        ));
    }
    out
}

fn format_session_block(rep: &ReplaySessionReport) -> String {
    let mut out = String::new();
    let src_tag = if rep.used_full_transcript {
        "transcript_full.jsonl"
    } else {
        "transcript.jsonl (⚠ 截断样本，收益偏保守)"
    };
    let client_tag = if rep.brain_client.is_empty() {
        "generic"
    } else {
        rep.brain_client.as_str()
    };
    out.push_str(&format!(
        "会话: {} | 客户端={} | 数据源: {} | CHECKPOINT={} | 峰值={} tok | 最高水位={}\n",
        rep.conversation_id,
        client_tag,
        src_tag,
        rep.checkpoint_count,
        rep.peak_context_tokens,
        rep.peak_watermark_tier
    ));
    out.push_str(&format!(
        "  Baseline={} B -> Static={} B (省 {:.1}%) -> Dynamic={} B (省 {:.1}%, 额外净省 {} B)\n",
        rep.baseline_bytes,
        rep.static_normal.net_treatment_bytes,
        rep.static_normal.net_saved_pct,
        rep.dynamic_watermark.net_treatment_bytes,
        rep.dynamic_watermark.net_saved_pct,
        rep.watermark_extra_saved_bytes
    ));
    append_policy_breakdown(&mut out, "Static(Normal)", &rep.static_normal);
    append_policy_breakdown(&mut out, "Dynamic(Ph83)", &rep.dynamic_watermark);

    if !rep.top_savings.is_empty() {
        out.push_str("  Top-5 单次净省流最高调用:\n");
        for item in &rep.top_savings {
            out.push_str(&format!(
                "    * step={:<4} {:<13} [{}] {} -> {} B (省 {} B) {}\n",
                item.step_index,
                item.tool_name,
                item.mechanism,
                item.baseline_bytes,
                item.treatment_bytes,
                item.saved_bytes,
                item.target
            ));
        }
    }
    out
}

fn append_policy_breakdown(out: &mut String, label: &str, s: &ReplayPolicyStats) {
    let net_est_tok = estimate_tokens(s.baseline_bytes.saturating_sub(s.net_treatment_bytes));
    out.push_str(&format!(
        "  [{:<14}] distill={}次(省{}B) | guard拦截={}次(省{}B) | 切片={}次(省{}B) | ReadLedger阻断={}次/裁剪={}次(省{}B) | 跨会话复用={}次(省{}B) | 开销={}B(outline {}B + 跨会话摘要 {}B + 水位提示 {}B) | 净省~{} tok | 堆栈保真={:.1}%\n",
        label,
        s.distill_hits,
        s.distill_saved_bytes,
        s.guard_denies,
        s.guard_deny_saved_bytes,
        s.read_slice_hits,
        s.read_slice_saved_bytes,
        s.read_ledger_denies,
        s.read_ledger_trims,
        s.read_ledger_saved_bytes,
        s.cross_session_reuse_hits,
        s.cross_session_saved_bytes,
        s.injected_overhead_bytes,
        s.outline_overhead_bytes,
        s.cross_session_digest_overhead_bytes,
        s.watermark_hint_bytes,
        net_est_tok,
        round1(s.failure_stack_preservation_pct)
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_slice_lines_bytes_clamps_truncated_body_without_panic() {
        let header = "Showing lines 1-800 of 1200\n";
        let mut raw = String::from(header);
        let mut body_total = 0usize;
        for i in 1..=219 {
            let line = format!("line-{i:03}: sample truncated payload\n");
            body_total += line.len();
            raw.push_str(&line);
        }
        let layout = parse_read_output_layout(&raw, &json!({"StartLine": 1, "EndLine": 800}));
        assert_eq!(layout.start_line, 1);
        assert_eq!(layout.end_line, 800);
        assert_eq!(layout.observed_lines(), 219);
        assert_eq!(layout.slice_lines_bytes(1, 260), header.len() + body_total);
        assert_eq!(layout.slice_lines_bytes(300, 400), header.len());
    }

    #[test]
    fn test_parse_claude_array_tool_result_and_out_of_order_ids() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let p = tmp.path().join("claude_session.jsonl");
        let lines = [
            json!({
                "type": "assistant",
                "message": {
                    "usage": { "input_tokens": 12000, "cache_read_input_tokens": 4000 },
                    "content": [
                        { "type": "tool_use", "id": "tu_a", "name": "Read", "input": { "file_path": "/repo/src/lib.rs" } },
                        { "type": "tool_use", "id": "tu_b", "name": "Bash", "input": { "command": "cargo test" } }
                    ]
                }
            }),
            json!({
                "type": "user",
                "message": {
                    "content": [
                        {
                            "type": "tool_result",
                            "tool_use_id": "tu_b",
                            "content": [{ "type": "text", "text": "Exit code 1\nerror[E0308]: mismatched types\n" }]
                        },
                        {
                            "type": "tool_result",
                            "tool_use_id": "tu_a",
                            "content": [{ "type": "text", "text": "fn main() {}\n" }]
                        }
                    ]
                }
            }),
            json!({ "type": "system", "subtype": "compact_boundary" }),
        ];
        std::fs::write(
            &p,
            lines.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n"),
        )
        .expect("write claude jsonl");

        let events = parse_transcript_events(&p).expect("parse claude");
        assert!(matches!(events[0], ReplayEvent::PlannerTurn { context_tokens: 16000 }));
        match &events[1] {
            ReplayEvent::ToolExecution { step_index, tool_name, output, .. } => {
                assert_eq!(*step_index, 1);
                assert_eq!(tool_name, "Bash");
                let (hdr, code, body) = split_agy_command_output(output);
                assert!(hdr > 0);
                assert_eq!(code, 1);
                assert!(body.contains("error[E0308]"));
            }
            other => panic!("expected ToolExecution, got {:?}", other),
        }
        match &events[2] {
            ReplayEvent::ToolExecution { step_index, tool_name, output, .. } => {
                assert_eq!(*step_index, 2);
                assert_eq!(tool_name, "Read");
                assert_eq!(output, "fn main() {}\n");
            }
            other => panic!("expected ToolExecution, got {:?}", other),
        }
        assert!(matches!(events[3], ReplayEvent::Checkpoint));
    }

    #[test]
    fn test_parse_codex_response_items_and_command_envelopes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let p = tmp.path().join("rollout-2026-test.jsonl");
        let lines = [
            json!({
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": { "last_token_usage": { "input_tokens": 55000 } }
                }
            }),
            json!({
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "call_id": "call_1",
                    "name": "exec_command",
                    "arguments": "{\"cmd\":\"cargo test\"}"
                }
            }),
            json!({
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "call_id": "call_1",
                    "output": "{\"output\":\"test broken ... FAILED\\n\",\"metadata\":{\"exit_code\":101}}"
                }
            }),
            json!({
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call",
                    "call_id": "call_2",
                    "name": "shell_command",
                    "input": "{\"command\":[\"bash\",\"-lc\",\"cargo check\"]}"
                }
            }),
            json!({
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call_output",
                    "call_id": "call_2",
                    "output": "Chunk ID: abc\nWall time: 0.4s\nProcess exited with code 0\nOriginal token count: 12\nOutput:\nFinished dev profile\n"
                }
            }),
            json!({ "type": "event_msg", "payload": { "type": "context_compacted" } }),
        ];
        std::fs::write(
            &p,
            lines.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n"),
        )
        .expect("write codex jsonl");

        let events = parse_transcript_events(&p).expect("parse codex");
        assert!(matches!(events[0], ReplayEvent::PlannerTurn { context_tokens: 55000 }));
        match &events[1] {
            ReplayEvent::ToolExecution { tool_name, args, output, .. } => {
                assert_eq!(tool_name, "exec_command");
                assert_eq!(args["cmd"], "cargo test");
                let (_hdr, code, body) = split_agy_command_output(output);
                assert_eq!(code, 101);
                assert_eq!(body.as_ref(), "test broken ... FAILED\n");
            }
            other => panic!("expected codex ToolExecution, got {:?}", other),
        }
        match &events[2] {
            ReplayEvent::ToolExecution { tool_name, output, .. } => {
                assert_eq!(tool_name, "shell_command");
                let (_hdr, code, body) = split_agy_command_output(output);
                assert_eq!(code, 0);
                assert_eq!(body.as_ref(), "Finished dev profile\n");
            }
            other => panic!("expected codex text ToolExecution, got {:?}", other),
        }
        assert!(matches!(events[3], ReplayEvent::Checkpoint));
    }
}
