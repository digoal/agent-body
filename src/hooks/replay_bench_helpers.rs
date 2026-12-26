//! 离线 Transcript 回放 A/B Benchmark 纯函数与多格式解析助手
//!
//! 从未截断 `transcript_full.jsonl`（兼容 `transcript.jsonl` 与 Claude JSONL）解析完整调用链，
//! 提取真实命令输出正文、退化退出码、`read_file` 行区间布局与失败堆栈锚点，并渲染中文对比报表。

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::Result;
use serde_json::{json, Value};

use crate::hooks::replay_bench::{ReplayBenchBatchReport, ReplayPolicyStats, ReplaySessionReport};
use crate::hooks::token_audit_helpers::{extract_target_hint, round1};
use crate::hooks::watermark::extract_context_tokens;

const BYTES_PER_TOKEN_EST: f64 = 3.5;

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
    let mut pending: VecDeque<(String, Value)> = VecDeque::new();
    let mut raw_buf = Vec::with_capacity(8192);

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
        let step_idx = v.get("step_index").and_then(|s| s.as_u64()).unwrap_or(0);

        match ev_type {
            "CHECKPOINT" => {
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
                        let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
                        pending.push_back((name, args));
                    }
                }
            }
            "GENERIC" => {
                let (tool_name, args) = pending
                    .pop_front()
                    .unwrap_or_else(|| ("unknown_tool".to_string(), json!({})));
                let output = v
                    .get("content")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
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
                            let name = item
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("unknown_tool")
                                .to_string();
                            let args = item.get("input").cloned().unwrap_or_else(|| json!({}));
                            pending.push_back((name, args));
                        }
                    }
                }
            }
            "tool_result" | "user" => {
                if ev_type == "tool_result" {
                    let (tool_name, args) = pending
                        .pop_front()
                        .unwrap_or_else(|| ("unknown_tool".to_string(), json!({})));
                    let output = v
                        .get("content")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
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
                            let (tool_name, args) = pending
                                .pop_front()
                                .unwrap_or_else(|| ("unknown_tool".to_string(), json!({})));
                            let output = item
                                .get("content")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string();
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
            _ => {}
        }
    }

    Ok(events)
}

/// 剥离 AGY `run_command` 外壳头并提取真实退出码与命令正文
pub(crate) fn split_agy_command_output(raw: &str) -> (usize, i32, &str) {
    let mut exit_code = 0i32;
    let mut pos = 0usize;
    let mut found_marker = false;

    for segment in raw.split_inclusive('\n') {
        let trimmed = segment.trim();
        if let Some(rest) = trimmed.strip_prefix("Command exited with code ") {
            if let Ok(code) = rest.trim_end_matches('.').trim().parse::<i32>() {
                exit_code = code;
            }
        }
        pos = pos.saturating_add(segment.len());
        if trimmed == "Command output:" {
            found_marker = true;
            break;
        }
    }

    if found_marker {
        (pos, exit_code, &raw[pos..])
    } else {
        (0, exit_code, raw)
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

    for rep in &batch.sessions {
        out.push_str("\n------------------------------------------------------------------------------------------\n");
        out.push_str(&format_session_block(rep));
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
    out.push_str(&format!(
        "会话: {} | 数据源: {} | CHECKPOINT={} | 峰值={} tok | 最高水位={}\n",
        rep.conversation_id,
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
        "  [{:<14}] distill={}次(省{}B) | guard拦截={}次(省{}B) | 切片={}次(省{}B) | ReadLedger阻断={}次/裁剪={}次(省{}B) | 开销={}B(outline {}B + 水位提示 {}B) | 净省~{} tok | 堆栈保真={:.1}%\n",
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
        s.injected_overhead_bytes,
        s.outline_overhead_bytes,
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
}
