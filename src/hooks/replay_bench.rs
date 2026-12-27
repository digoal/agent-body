//! 离线 `transcriptPath` 回放 A/B Benchmark 引擎 (`ReplayBenchEngine`)
//!
//! 严守零 SQLite 打开、零宿主 `~/.agent-body/` 磁盘写入副作用与零重复计账原则：
//! 基于真实 `transcript_full.jsonl`（兼容 `transcript.jsonl` 与 Claude JSONL）重演工具调用序列，
//! 横向对比 **Baseline (无守卫裸跑)** / **Static Normal (Phase 81+82)** / **Dynamic Watermark (Phase 81+82+83)**
//! 三组真实字节数、估算 Token 节省、Outline/水位提示开销与失败堆栈 100% 保真度。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::hooks::distill::{distill_output, DistillKind};
use crate::hooks::read_ledger_cross::SimCrossSessionCache;
use crate::hooks::read_ledger_helpers::{
    base_name, compute_overlap_trim, extract_read_path, has_byte_offset, is_binary_ext,
    is_fully_covered, merge_intervals,
};
use crate::hooks::write_through::extract_shell_write_targets;
pub use crate::hooks::replay_bench_helpers::{
    format_replay_batch_table, CrossSessionContinuityStats, ReplayClientSummary,
};
use crate::hooks::replay_bench_helpers::{
    aggregate_by_client, compute_cross_session_continuity, estimate_tokens, has_failure_anchor,
    is_command_tool_name, is_edit_tool_name, parse_read_output_layout, parse_transcript_events,
    simulate_awk_cap, split_agy_command_output, summarize_target, ReplayEvent,
};
use crate::hooks::token_audit::{TokenAuditAnalyzer, TokenAuditOptions};
use crate::hooks::token_audit_clients::infer_brain_client_from_path;
use crate::hooks::token_audit_helpers::{
    extract_distill_savings_from_output, round1, select_file_from_path,
};
use crate::hooks::token_guard::{
    has_any_slice_args, is_bounded_slice_args, is_noise_or_minified_path, TokenGuardDecision,
    TokenGuardEngine, TokenGuardPolicy,
};
use crate::hooks::token_guard_cmd::normalize_command_args_for_eval;
use crate::hooks::watermark::{
    apply_watermark_to_policy, compute_tier_with_hysteresis, resolve_effective_window,
    ContextWatermarkTier,
};

const REPEAT_CONFIRM_STEP_WINDOW: u64 = 3;
const DISTILL_FOOTER_OVERHEAD_BYTES: u64 = 96;
const GUARD_DENY_OVERHEAD_BYTES: u64 = 180;
const READ_LEDGER_DENY_OVERHEAD_BYTES: u64 = 220;
const WATERMARK_HINT_OVERHEAD_BYTES: u64 = 180;
const EST_OUTLINE_BYTES_PER_FILE: usize = 900;

/// 离线回放 Benchmark 参数
#[derive(Debug, Clone)]
pub struct ReplayBenchOptions {
    pub path: Option<PathBuf>,
    pub session: Option<String>,
    pub latest: usize,
    pub compact_only: bool,
    pub context_window: Option<usize>,
    pub client: Option<String>,
    pub json: bool,
}

impl Default for ReplayBenchOptions {
    fn default() -> Self {
        Self {
            path: None,
            session: None,
            latest: 3,
            compact_only: false,
            context_window: None,
            client: None,
            json: false,
        }
    }
}

/// 单套策略在回放下的详细统计
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayPolicyStats {
    pub baseline_bytes: u64,
    pub raw_treatment_bytes: u64,
    pub injected_overhead_bytes: u64,
    pub outline_overhead_bytes: u64,
    pub watermark_hint_bytes: u64,
    pub net_treatment_bytes: u64,
    pub net_saved_bytes: u64,
    pub net_saved_pct: f64,
    pub est_saved_tokens: u64,
    pub distill_hits: usize,
    pub distill_saved_bytes: u64,
    pub guard_denies: usize,
    pub guard_deny_saved_bytes: u64,
    pub read_slice_hits: usize,
    pub read_slice_saved_bytes: u64,
    pub read_ledger_denies: usize,
    pub read_ledger_trims: usize,
    pub read_ledger_saved_bytes: u64,
    #[serde(default)]
    pub cross_session_reuse_hits: usize,
    #[serde(default)]
    pub cross_session_saved_bytes: u64,
    #[serde(default)]
    pub cross_session_digest_overhead_bytes: u64,
    pub search_caps: usize,
    pub search_cap_saved_bytes: u64,
    pub watermark_switches: usize,
    pub already_distilled_calls: usize,
    pub already_guarded_denies: usize,
    pub failure_anchor_total: usize,
    pub failure_anchor_preserved: usize,
    pub failure_stack_preservation_pct: f64,
}

/// 单次最显著省流明细
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaySavingHighlight {
    pub step_index: u64,
    pub tool_name: String,
    pub mechanism: String,
    pub target: String,
    pub baseline_bytes: u64,
    pub treatment_bytes: u64,
    pub saved_bytes: u64,
}

/// 单会话离线回放结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplaySessionReport {
    pub conversation_id: String,
    #[serde(default)]
    pub brain_client: String,
    pub transcript_path: String,
    pub used_full_transcript: bool,
    pub total_events: usize,
    pub tool_executions: usize,
    pub checkpoint_count: u64,
    pub peak_context_tokens: u64,
    pub peak_watermark_tier: String,
    pub baseline_bytes: u64,
    pub prefix_cache_preserved: bool,
    pub static_normal: ReplayPolicyStats,
    pub dynamic_watermark: ReplayPolicyStats,
    pub watermark_extra_saved_bytes: i64,
    pub top_savings: Vec<ReplaySavingHighlight>,
}

/// 多会话离线回放汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayBenchBatchReport {
    pub scanned_sessions: usize,
    pub context_window_tokens: u64,
    pub prefix_cache_preserved: bool,
    pub total_baseline_bytes: u64,
    pub total_static_bytes: u64,
    pub total_static_saved_bytes: u64,
    pub total_static_saved_pct: f64,
    pub total_dynamic_bytes: u64,
    pub total_dynamic_saved_bytes: u64,
    pub total_dynamic_saved_pct: f64,
    pub total_watermark_extra_saved_bytes: i64,
    pub overall_failure_stack_preservation_pct: f64,
    #[serde(default)]
    pub by_client: Vec<ReplayClientSummary>,
    #[serde(default)]
    pub cross_session: CrossSessionContinuityStats,
    pub sessions: Vec<ReplaySessionReport>,
    #[serde(default)] pub auto_yield_recommendation: crate::hooks::auto_yield::AutoYieldRecommendation,
}

#[derive(Debug, Default)]
struct InMemoryFileLedger {
    intervals: Vec<(usize, usize)>,
    last_step: u64,
    last_deny: Option<(usize, usize, u64)>,
}

#[derive(Debug, Default)]
struct InMemoryReadLedger {
    epoch: u64,
    files: BTreeMap<String, InMemoryFileLedger>,
    outlines_sent: HashSet<String>,
    cross_reused: HashSet<String>,
}

enum LedgerSimOutcome {
    DenyDuplicate,
    TrimOverlap {
        trim_start: usize,
        trim_end: usize,
    },
    AllowNew {
        need_outline_hint: bool,
    },
}

impl InMemoryReadLedger {
    fn reset_epoch(&mut self) {
        self.epoch = self.epoch.saturating_add(1);
        self.files.clear();
        self.outlines_sent.clear();
        self.cross_reused.clear();
    }

    fn invalidate(&mut self, path: &str) {
        self.files.remove(path);
        self.outlines_sent.remove(path);
        self.cross_reused.remove(path);
    }

    fn has_active_reads(&self, path: &str, step_idx: u64, window_steps: usize) -> bool {
        self.files.get(path).is_some_and(|e| {
            !e.intervals.is_empty() && step_idx.saturating_sub(e.last_step) <= window_steps as u64
        })
    }

    fn record_cross_reuse(&mut self, path: &str, head_end: usize, step_idx: u64) {
        let entry = self.files.entry(path.to_string()).or_default();
        entry.intervals.push((1, head_end));
        entry.last_step = step_idx;
        entry.last_deny = None;
        self.outlines_sent.insert(path.to_string());
        self.cross_reused.insert(path.to_string());
    }

    fn evaluate_and_record(
        &mut self,
        path: &str,
        req_start: usize,
        req_end: usize,
        step_idx: u64,
        sliced_big_file: bool,
        window_steps: usize,
    ) -> LedgerSimOutcome {
        let entry = self.files.entry(path.to_string()).or_default();
        let active_covered = if step_idx.saturating_sub(entry.last_step) <= window_steps as u64 {
            merge_intervals(&entry.intervals)
        } else {
            Vec::new()
        };

        let repeat_confirmed = entry
            .last_deny
            .map(|(ds, de, dstep)| {
                ds == req_start
                    && de == req_end
                    && step_idx.saturating_sub(dstep) <= REPEAT_CONFIRM_STEP_WINDOW
            })
            .unwrap_or(false);

        if !repeat_confirmed && is_fully_covered(&active_covered, req_start, req_end) {
            entry.last_deny = Some((req_start, req_end, step_idx));
            return LedgerSimOutcome::DenyDuplicate;
        }

        if !repeat_confirmed {
            if let Some((ts, te, _saved)) = compute_overlap_trim(&active_covered, req_start, req_end)
            {
                entry.intervals.push((ts, te));
                entry.last_step = step_idx;
                entry.last_deny = None;
                return LedgerSimOutcome::TrimOverlap {
                    trim_start: ts,
                    trim_end: te,
                };
            }
        }

        entry.intervals.push((req_start, req_end));
        entry.last_step = step_idx;
        entry.last_deny = None;
        let need_outline = sliced_big_file && self.outlines_sent.insert(path.to_string());
        LedgerSimOutcome::AllowNew {
            need_outline_hint: need_outline,
        }
    }
}

struct ReplayRunner {
    session_id: String,
    base_policy: TokenGuardPolicy,
    dynamic_watermark: bool,
    window_tokens: u64,
    current_tier: ContextWatermarkTier,
    hinted_tiers: HashSet<(u64, ContextWatermarkTier)>,
    ledger: InMemoryReadLedger,
    stats: ReplayPolicyStats,
    highlights: Vec<ReplaySavingHighlight>,
}

impl ReplayRunner {
    fn new(
        session_id: &str,
        base_policy: TokenGuardPolicy,
        dynamic_watermark: bool,
        window_tokens: u64,
    ) -> Self {
        Self {
            session_id: session_id.to_string(),
            base_policy,
            dynamic_watermark,
            window_tokens,
            current_tier: ContextWatermarkTier::Normal,
            hinted_tiers: HashSet::new(),
            ledger: InMemoryReadLedger::default(),
            stats: ReplayPolicyStats::default(),
            highlights: Vec::new(),
        }
    }

    fn effective_policy(&self) -> TokenGuardPolicy {
        if self.dynamic_watermark {
            apply_watermark_to_policy(&self.base_policy, self.current_tier)
        } else {
            self.base_policy.clone()
        }
    }

    fn on_checkpoint(&mut self) {
        self.ledger.reset_epoch();
        self.current_tier = ContextWatermarkTier::Normal;
    }

    fn on_planner_turn(&mut self, context_tokens: u64) {
        if !self.dynamic_watermark || self.window_tokens == 0 {
            return;
        }
        let usage_pct = (context_tokens as f64 / self.window_tokens as f64) * 100.0;
        let compact_pct = self.base_policy.watermark_compact_pct.clamp(20, 85) as f64;
        let emergency_pct = self
            .base_policy
            .watermark_emergency_pct
            .clamp(30, 95)
            .max(self.base_policy.watermark_compact_pct.saturating_add(1))
            as f64;
        let next = compute_tier_with_hysteresis(
            self.current_tier,
            usage_pct,
            compact_pct,
            emergency_pct,
            false,
        );
        if next > self.current_tier
            && self.hinted_tiers.insert((self.ledger.epoch, next))
        {
            self.stats.watermark_switches = self.stats.watermark_switches.saturating_add(1);
            self.stats.watermark_hint_bytes = self
                .stats
                .watermark_hint_bytes
                .saturating_add(WATERMARK_HINT_OVERHEAD_BYTES);
        }
        self.current_tier = next;
    }

    fn record_highlight(
        &mut self,
        step_index: u64,
        tool_name: &str,
        mechanism: &str,
        target: String,
        baseline: u64,
        treatment: u64,
    ) {
        let saved = baseline.saturating_sub(treatment);
        if saved == 0 {
            return;
        }
        self.highlights.push(ReplaySavingHighlight {
            step_index,
            tool_name: tool_name.to_string(),
            mechanism: mechanism.to_string(),
            target,
            baseline_bytes: baseline,
            treatment_bytes: treatment,
            saved_bytes: saved,
        });
        self.highlights
            .sort_by_key(|a| std::cmp::Reverse(a.saved_bytes));
        self.highlights.truncate(12);
    }

    fn process_tool(&mut self, step_index: u64, tool_name: &str, args: &Value, output: &str, cross_cache: Option<&mut SimCrossSessionCache>) {
        let lower = tool_name.trim().to_ascii_lowercase();
        let policy = self.effective_policy();

        if is_edit_tool_name(&lower) {
            if let Some(p) = extract_read_path(args) {
                let np = p.replace('\\', "/");
                self.ledger.invalidate(&np);
                if let Some(c) = cross_cache { c.invalidate(&np); }
            }
            let len = output.len() as u64;
            self.stats.baseline_bytes = self.stats.baseline_bytes.saturating_add(len);
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            return;
        }

        if is_command_tool_name(&lower) {
            self.process_command_tool(step_index, tool_name, args, output, &policy, cross_cache);
            return;
        }

        if matches!(lower.as_str(), "read_file" | "view_file" | "read") {
            self.process_read_tool(step_index, tool_name, args, output, &policy, cross_cache);
            return;
        }

        if matches!(
            lower.as_str(),
            "grep_search" | "find_by_name" | "grep" | "glob"
        ) {
            let len = output.len() as u64;
            self.stats.baseline_bytes = self.stats.baseline_bytes.saturating_add(len);
            if matches!(
                TokenGuardEngine::evaluate(tool_name, args, &policy),
                TokenGuardDecision::Deny { .. }
            ) {
                let tr = GUARD_DENY_OVERHEAD_BYTES.min(len);
                let saved = len.saturating_sub(tr);
                self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(tr);
                self.stats.guard_denies = self.stats.guard_denies.saturating_add(1);
                self.stats.guard_deny_saved_bytes =
                    self.stats.guard_deny_saved_bytes.saturating_add(saved);
                self.record_highlight(
                    step_index,
                    tool_name,
                    "TokenGuard搜索拦截",
                    summarize_target(tool_name, args),
                    len,
                    tr,
                );
                return;
            }
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            return;
        }

        let len = output.len() as u64;
        self.stats.baseline_bytes = self.stats.baseline_bytes.saturating_add(len);
        self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
    }

    fn process_command_tool(
        &mut self,
        step_index: u64,
        tool_name: &str,
        args: &Value,
        output: &str,
        policy: &TokenGuardPolicy,
        cross_cache: Option<&mut SimCrossSessionCache>,
    ) {
        let eval_args = normalize_command_args_for_eval(args);
        if let Some(raw_cmd) = eval_args.get("CommandLine").or_else(|| eval_args.get("command")).or_else(|| eval_args.get("cmd")).and_then(|v| v.as_str()) {
            let mut cc = cross_cache;
            for wt in extract_shell_write_targets(raw_cmd, None) {
                let np = wt.replace('\\', "/");
                self.ledger.invalidate(&np);
                if let Some(c) = cc.as_deref_mut() { c.invalidate(&np); }
            }
        }
        let len = output.len() as u64;
        let existing_distill = extract_distill_savings_from_output(output);
        if !existing_distill.is_empty() {
            let extra_raw: u64 = existing_distill
                .iter()
                .map(|(raw_b, out_b)| raw_b.saturating_sub(*out_b))
                .sum();
            let base = len.saturating_add(extra_raw);
            self.stats.baseline_bytes = self.stats.baseline_bytes.saturating_add(base);
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            self.stats.distill_hits = self.stats.distill_hits.saturating_add(existing_distill.len());
            self.stats.already_distilled_calls = self.stats.already_distilled_calls.saturating_add(1);
            self.stats.distill_saved_bytes = self.stats.distill_saved_bytes.saturating_add(extra_raw);
            self.record_highlight(
                step_index,
                tool_name,
                "distill已实测",
                summarize_target(tool_name, args),
                base,
                len,
            );
            return;
        }

        self.stats.baseline_bytes = self.stats.baseline_bytes.saturating_add(len);
        let (hdr_bytes, exit_code, body_cow) = split_agy_command_output(output);
        let body = body_cow.as_ref();
        let has_fail = exit_code != 0 && has_failure_anchor(body);
        if has_fail {
            self.stats.failure_anchor_total = self.stats.failure_anchor_total.saturating_add(1);
        }

        let decision = TokenGuardEngine::evaluate("run_command", &eval_args, policy);

        if let TokenGuardDecision::Overwrite { overwrite, .. } = decision {
            let new_cmd = overwrite
                .get("CommandLine")
                .or_else(|| overwrite.get("command"))
                .or_else(|| overwrite.get("cmd"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if new_cmd.starts_with("agent-body distill ")
                || new_cmd.contains("/agent-body distill ")
                || new_cmd.contains("agent-body' distill ")
            {
                let raw_cmd = eval_args
                    .get("CommandLine")
                    .or_else(|| eval_args.get("command"))
                    .or_else(|| eval_args.get("cmd"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let kind = DistillKind::detect_from_command(raw_cmd);
                let out = distill_output(
                    body,
                    kind,
                    exit_code,
                    policy.distill_max_lines,
                    policy.distill_max_bytes,
                );
                if has_fail && has_failure_anchor(&out.text) {
                    self.stats.failure_anchor_preserved =
                        self.stats.failure_anchor_preserved.saturating_add(1);
                }
                let tr = if out.distilled {
                    (hdr_bytes as u64)
                        .saturating_add(out.out_bytes as u64)
                        .saturating_add(DISTILL_FOOTER_OVERHEAD_BYTES)
                        .min(len)
                } else {
                    len
                };
                self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(tr);
                if out.distilled && tr < len {
                    let saved = len - tr;
                    self.stats.distill_hits = self.stats.distill_hits.saturating_add(1);
                    self.stats.distill_saved_bytes =
                        self.stats.distill_saved_bytes.saturating_add(saved);
                    self.record_highlight(
                        step_index,
                        tool_name,
                        "distill压缩",
                        summarize_target(tool_name, args),
                        len,
                        tr,
                    );
                }
                return;
            }
            if new_cmd.contains("awk 'NR<=") {
                if has_fail {
                    self.stats.failure_anchor_preserved =
                        self.stats.failure_anchor_preserved.saturating_add(1);
                }
                let capped = (hdr_bytes as u64)
                    .saturating_add(simulate_awk_cap(body, policy.search_max_lines) as u64)
                    .min(len);
                self.stats.raw_treatment_bytes =
                    self.stats.raw_treatment_bytes.saturating_add(capped);
                if capped < len {
                    let saved = len - capped;
                    self.stats.search_caps = self.stats.search_caps.saturating_add(1);
                    self.stats.search_cap_saved_bytes =
                        self.stats.search_cap_saved_bytes.saturating_add(saved);
                    self.record_highlight(
                        step_index,
                        tool_name,
                        "搜索行上限",
                        summarize_target(tool_name, args),
                        len,
                        capped,
                    );
                }
                return;
            }
        }

        if has_fail {
            self.stats.failure_anchor_preserved =
                self.stats.failure_anchor_preserved.saturating_add(1);
        }
        self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
    }

    fn process_read_tool(
        &mut self,
        step_index: u64,
        tool_name: &str,
        args: &Value,
        output: &str,
        policy: &TokenGuardPolicy,
        cross_cache: Option<&mut SimCrossSessionCache>,
    ) {
        let len = output.len() as u64;
        self.stats.baseline_bytes = self.stats.baseline_bytes.saturating_add(len);

        if output.len() <= 1200 && output.contains("tool call denied by pre-tool hook:") {
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            self.stats.already_guarded_denies = self.stats.already_guarded_denies.saturating_add(1);
            return;
        }

        if has_byte_offset(args) {
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            return;
        }

        let Some(raw_path) = extract_read_path(args) else {
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            return;
        };
        let norm_path = raw_path.replace('\\', "/");
        if is_binary_ext(Path::new(&norm_path)) {
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(len);
            return;
        }

        if is_noise_or_minified_path(&norm_path, policy).is_some() && !is_bounded_slice_args(args) {
            let tr = GUARD_DENY_OVERHEAD_BYTES.min(len);
            let saved = len.saturating_sub(tr);
            self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(tr);
            self.stats.guard_denies = self.stats.guard_denies.saturating_add(1);
            self.stats.guard_deny_saved_bytes =
                self.stats.guard_deny_saved_bytes.saturating_add(saved);
            self.record_highlight(
                step_index,
                tool_name,
                "TokenGuard噪音拦截",
                base_name(&norm_path).to_string(),
                len,
                tr,
            );
            return;
        }

        let layout = parse_read_output_layout(output, args);
        let un_sliced = !has_any_slice_args(args);
        let exceeds_full = un_sliced
            && (layout.observed_lines() > policy.max_full_read_lines
                || (len as usize) > policy.max_full_read_bytes);

        let (eff_start, eff_end, sliced_big_file) = if exceeds_full {
            let cap_end = layout
                .start_line
                .saturating_add(policy.auto_slice_lines)
                .saturating_sub(1)
                .min(layout.end_line);
            (layout.start_line, cap_end, cap_end < layout.end_line)
        } else {
            (layout.start_line, layout.end_line, false)
        };

        let mut tr = if sliced_big_file {
            (layout.slice_lines_bytes(eff_start, eff_end) as u64).min(len)
        } else {
            len
        };
        let slice_saved = len.saturating_sub(tr);

        let mut mechanism = if sliced_big_file {
            "大文件首屏切片"
        } else {
            "pass"
        };

        let scope_key = format!("{}#e{}", self.session_id, self.ledger.epoch);
        if !self.ledger.has_active_reads(&norm_path, step_index, policy.read_ledger_window_steps)
            && !self.ledger.cross_reused.contains(&norm_path)
            && policy.read_ledger_enabled && policy.outline_enabled
        {
            if let Some((head_end, head_bytes, digest_oh)) = cross_cache
                .as_deref()
                .and_then(|c| c.try_simulate_reuse(&scope_key, &norm_path, args, &layout, len))
            {
                self.ledger.record_cross_reuse(&norm_path, head_end, step_index);
                let tr_c = head_bytes.min(len);
                self.stats.cross_session_reuse_hits = self.stats.cross_session_reuse_hits.saturating_add(1);
                self.stats.cross_session_saved_bytes = self.stats.cross_session_saved_bytes.saturating_add(len.saturating_sub(tr_c));
                self.stats.cross_session_digest_overhead_bytes = self.stats.cross_session_digest_overhead_bytes.saturating_add(digest_oh);
                self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(tr_c);
                self.record_highlight(step_index, tool_name, "跨会话摘要复用", base_name(&norm_path).to_string(), len, tr_c);
                return;
            }
        }

        match self.ledger.evaluate_and_record(
            &norm_path,
            eff_start,
            eff_end,
            step_index,
            sliced_big_file,
            policy.read_ledger_window_steps,
        ) {
            LedgerSimOutcome::DenyDuplicate => {
                tr = READ_LEDGER_DENY_OVERHEAD_BYTES.min(len);
                let rl_saved = len.saturating_sub(tr);
                self.stats.read_ledger_denies = self.stats.read_ledger_denies.saturating_add(1);
                self.stats.read_ledger_saved_bytes =
                    self.stats.read_ledger_saved_bytes.saturating_add(rl_saved);
                mechanism = "ReadLedger防重读";
            }
            LedgerSimOutcome::TrimOverlap {
                trim_start,
                trim_end,
            } => {
                let trimmed_bytes = (layout.slice_lines_bytes(trim_start, trim_end) as u64).min(len);
                let rl_saved = tr.saturating_sub(trimmed_bytes);
                if slice_saved > 0 {
                    self.stats.read_slice_hits = self.stats.read_slice_hits.saturating_add(1);
                    self.stats.read_slice_saved_bytes =
                        self.stats.read_slice_saved_bytes.saturating_add(slice_saved);
                }
                if rl_saved > 0 {
                    self.stats.read_ledger_trims = self.stats.read_ledger_trims.saturating_add(1);
                    self.stats.read_ledger_saved_bytes =
                        self.stats.read_ledger_saved_bytes.saturating_add(rl_saved);
                    mechanism = "ReadLedger重叠裁剪";
                }
                tr = trimmed_bytes;
                if let Some(c) = cross_cache { c.record_sim_read(&scope_key, &norm_path, len); }
            }
            LedgerSimOutcome::AllowNew { need_outline_hint } => {
                if slice_saved > 0 {
                    self.stats.read_slice_hits = self.stats.read_slice_hits.saturating_add(1);
                    self.stats.read_slice_saved_bytes =
                        self.stats.read_slice_saved_bytes.saturating_add(slice_saved);
                }
                if need_outline_hint && policy.outline_enabled {
                    let oh = (policy.outline_max_bytes.min(EST_OUTLINE_BYTES_PER_FILE)) as u64;
                    self.stats.outline_overhead_bytes =
                        self.stats.outline_overhead_bytes.saturating_add(oh);
                }
                if let Some(c) = cross_cache { c.record_sim_read(&scope_key, &norm_path, len); }
            }
        }

        self.stats.raw_treatment_bytes = self.stats.raw_treatment_bytes.saturating_add(tr);
        if tr < len {
            self.record_highlight(
                step_index,
                tool_name,
                mechanism,
                base_name(&norm_path).to_string(),
                len,
                tr,
            );
        }
    }

    fn finalize(mut self) -> (ReplayPolicyStats, Vec<ReplaySavingHighlight>) {
        self.stats.injected_overhead_bytes = self
            .stats
            .outline_overhead_bytes
            .saturating_add(self.stats.cross_session_digest_overhead_bytes)
            .saturating_add(self.stats.watermark_hint_bytes);
        self.stats.net_treatment_bytes = self
            .stats
            .raw_treatment_bytes
            .saturating_add(self.stats.injected_overhead_bytes);
        self.stats.net_saved_bytes = self
            .stats
            .baseline_bytes
            .saturating_sub(self.stats.net_treatment_bytes);
        self.stats.net_saved_pct = if self.stats.baseline_bytes > 0 {
            round1((self.stats.net_saved_bytes as f64 / self.stats.baseline_bytes as f64) * 100.0)
        } else {
            0.0
        };
        self.stats.est_saved_tokens = estimate_tokens(self.stats.net_saved_bytes);
        self.stats.failure_stack_preservation_pct = if self.stats.failure_anchor_total > 0 {
            round1(
                (self.stats.failure_anchor_preserved as f64
                    / self.stats.failure_anchor_total as f64)
                    * 100.0,
            )
        } else {
            100.0
        };
        (self.stats, self.highlights)
    }
}

/// 离线回放 A/B Benchmark 引擎
pub struct ReplayBenchEngine;

impl ReplayBenchEngine {
    /// 执行单/多会话离线 Transcript 回放 Benchmark（零 SQLite、零磁盘副作用）
    pub fn run(
        analyzer: &TokenAuditAnalyzer,
        opts: &ReplayBenchOptions,
        policy: &TokenGuardPolicy,
    ) -> Result<ReplayBenchBatchReport> {
        let mut eff_policy = policy.clone();
        if let Some(cw) = opts.context_window {
            eff_policy.context_window_tokens = cw.clamp(32_000, 10_000_000);
        }
        let window_tokens = if opts.context_window.is_some() {
            eff_policy.context_window_tokens as u64
        } else {
            resolve_effective_window(&eff_policy) as u64
        };

        let audit_opts = TokenAuditOptions {
            path: opts.path.clone(),
            session: opts.session.clone(),
            latest: opts.latest.max(1),
            compact_only: opts.compact_only,
            no_cache: true,
            json: opts.json,
            client: opts.client.clone(),
            sovereign: false,
        };
        let targets = analyzer.resolve_targets(&audit_opts)?;
        if targets.is_empty() {
            bail!("未找到可回放的 transcript 日志（可通过 --path 或 --session 显式指定）");
        }

        let mut sessions = Vec::with_capacity(targets.len());
        let mut session_events: Vec<(String, Vec<ReplayEvent>)> = Vec::with_capacity(targets.len());
        let mut total_baseline = 0u64;
        let mut total_static = 0u64;
        let mut total_dynamic = 0u64;
        let mut fail_total = 0usize;
        let mut fail_preserved = 0usize;

        let mut static_cross = SimCrossSessionCache::default();
        let mut dynamic_cross = SimCrossSessionCache::default();

        // 按真实时间正序（旧 -> 新）回放，确保跨会话缓存预热与中间编辑失效具备因果准确性
        for (conv_id, tp, used_full, client) in targets.into_iter().rev() {
            let events = parse_transcript_events(&tp)?;
            let mut rep = Self::replay_events(
                &conv_id, &tp, used_full, &events, &eff_policy, window_tokens,
                Some(&mut static_cross), Some(&mut dynamic_cross),
            );
            if !client.trim().is_empty() { rep.brain_client = client; }
            total_baseline = total_baseline.saturating_add(rep.baseline_bytes);
            total_static = total_static.saturating_add(rep.static_normal.net_treatment_bytes);
            total_dynamic = total_dynamic.saturating_add(rep.dynamic_watermark.net_treatment_bytes);
            fail_total = fail_total.saturating_add(rep.dynamic_watermark.failure_anchor_total);
            fail_preserved = fail_preserved.saturating_add(rep.dynamic_watermark.failure_anchor_preserved);
            session_events.push((conv_id, events));
            sessions.push(rep);
        }

        let cross_session = compute_cross_session_continuity(&session_events, &sessions);
        sessions.reverse();
        let by_client = aggregate_by_client(&sessions);
        let total_static_saved = total_baseline.saturating_sub(total_static);
        let total_dynamic_saved = total_baseline.saturating_sub(total_dynamic);
        let static_pct = if total_baseline > 0 {
            round1((total_static_saved as f64 / total_baseline as f64) * 100.0)
        } else {
            0.0
        };
        let dynamic_pct = if total_baseline > 0 {
            round1((total_dynamic_saved as f64 / total_baseline as f64) * 100.0)
        } else {
            0.0
        };
        let overall_fail_pct = if fail_total > 0 {
            round1((fail_preserved as f64 / fail_total as f64) * 100.0)
        } else {
            100.0
        };
        let extra_saved = (total_static as i64).saturating_sub(total_dynamic as i64);

        let mut batch = ReplayBenchBatchReport {
            scanned_sessions: sessions.len(),
            context_window_tokens: window_tokens,
            prefix_cache_preserved: true,
            total_baseline_bytes: total_baseline,
            total_static_bytes: total_static,
            total_static_saved_bytes: total_static_saved,
            total_static_saved_pct: static_pct,
            total_dynamic_bytes: total_dynamic,
            total_dynamic_saved_bytes: total_dynamic_saved,
            total_dynamic_saved_pct: dynamic_pct,
            total_watermark_extra_saved_bytes: extra_saved,
            overall_failure_stack_preservation_pct: overall_fail_pct,
            by_client, cross_session, sessions,
            auto_yield_recommendation: Default::default(),
        };
        batch.auto_yield_recommendation = crate::hooks::auto_yield::recommend_auto_yield_from_replay(&batch);
        Ok(batch)
    }

    /// 离线回放单个指定 transcript 文件
    pub fn replay_single(
        conversation_id: &str,
        transcript_path: &Path,
        used_full_transcript: bool,
        base_policy: &TokenGuardPolicy,
        window_tokens: u64,
    ) -> Result<ReplaySessionReport> {
        let events = parse_transcript_events(transcript_path)?;
        Ok(Self::replay_events(
            conversation_id,
            transcript_path,
            used_full_transcript,
            &events,
            base_policy,
            window_tokens,
            None,
            None,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn replay_events(
        conversation_id: &str,
        transcript_path: &Path,
        used_full_transcript: bool,
        events: &[ReplayEvent],
        base_policy: &TokenGuardPolicy,
        window_tokens: u64,
        mut static_cross: Option<&mut SimCrossSessionCache>,
        mut dynamic_cross: Option<&mut SimCrossSessionCache>,
    ) -> ReplaySessionReport {
        let total_events = events.len();
        let mut checkpoint_count = 0u64;
        let mut peak_context_tokens = 0u64;
        let mut peak_tier = ContextWatermarkTier::Normal;
        let mut tool_executions = 0usize;

        let mut static_runner = ReplayRunner::new(conversation_id, base_policy.clone(), false, window_tokens);
        let mut dynamic_runner = ReplayRunner::new(conversation_id, base_policy.clone(), true, window_tokens);

        for ev in events {
            match ev {
                ReplayEvent::Checkpoint => {
                    checkpoint_count = checkpoint_count.saturating_add(1);
                    static_runner.on_checkpoint();
                    dynamic_runner.on_checkpoint();
                }
                ReplayEvent::PlannerTurn { context_tokens } => {
                    peak_context_tokens = peak_context_tokens.max(*context_tokens);
                    static_runner.on_planner_turn(*context_tokens);
                    dynamic_runner.on_planner_turn(*context_tokens);
                    if dynamic_runner.current_tier > peak_tier {
                        peak_tier = dynamic_runner.current_tier;
                    }
                }
                ReplayEvent::ToolExecution {
                    step_index,
                    tool_name,
                    args,
                    output,
                } => {
                    tool_executions = tool_executions.saturating_add(1);
                    static_runner.process_tool(*step_index, tool_name, args, output, static_cross.as_deref_mut());
                    dynamic_runner.process_tool(*step_index, tool_name, args, output, dynamic_cross.as_deref_mut());
                }
            }
        }

        let (static_normal, _) = static_runner.finalize();
        let (dynamic_watermark, top_highlights) = dynamic_runner.finalize();
        let baseline_bytes = dynamic_watermark.baseline_bytes;
        let watermark_extra_saved_bytes = (static_normal.net_treatment_bytes as i64)
            .saturating_sub(dynamic_watermark.net_treatment_bytes as i64);

        ReplaySessionReport {
            conversation_id: conversation_id.to_string(),
            brain_client: infer_brain_client_from_path(transcript_path),
            transcript_path: transcript_path.to_string_lossy().to_string(),
            used_full_transcript,
            total_events,
            tool_executions,
            checkpoint_count,
            peak_context_tokens,
            peak_watermark_tier: peak_tier.as_str().to_string(),
            baseline_bytes,
            prefix_cache_preserved: true,
            static_normal,
            dynamic_watermark,
            watermark_extra_saved_bytes,
            top_savings: top_highlights.into_iter().take(5).collect(),
        }
    }
}

/// CLI 入口封装 (`agent-body hooks replay-bench`)
pub fn run_replay_bench_cli(opts: &ReplayBenchOptions, policy: &TokenGuardPolicy) -> Result<()> {
    let analyzer = TokenAuditAnalyzer::default_host();
    if let Some(ref raw_path) = opts.path {
        select_file_from_path(raw_path, opts.compact_only)?;
    }
    let batch = ReplayBenchEngine::run(&analyzer, opts, policy)?;
    if opts.json {
        println!("{}", serde_json::to_string_pretty(&batch)?);
    } else {
        println!("{}", format_replay_batch_table(&batch));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn test_replay_bench_agy_ablation_watermark_and_failure_stack_preservation() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let tp = tmp.path().join("transcript_full.jsonl");

        let mut cargo_out = String::from(
            "Created At: 2026-11-28T10:00:00+08:00\nCompleted At: 2026-11-28T10:00:05+08:00\nCommand exited with code 101.\n\nCommand output:\n",
        );
        for i in 1..=160 {
            cargo_out.push_str(&format!("   Compiling crate_{} v0.1.0\n", i));
        }
        for i in 1..=80 {
            cargo_out.push_str(&format!("test unit::ok_test_{} ... ok\n", i));
        }
        cargo_out.push_str("thread 'unit::fail_case' panicked at src/lib.rs:42: assertion `left == right` failed\nerror[E0308]: mismatched types\ntest result: FAILED. 80 passed; 1 failed\n");

        let mut big_read = String::from(
            "Created At: 2026-11-28T10:01:00+08:00\nCompleted At: 2026-11-28T10:01:00+08:00\nShowing lines 1-720 of 720\n",
        );
        for i in 1..=720 {
            big_read.push_str(&format!("{}: let value_{} = {}; // sample payload line\n", i, i, i));
        }

        let events = vec![
            json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "input_tokens": 20_000,
                "cache_read_tokens": 140_000,
                "output_tokens": 200,
                "tool_calls": [
                    { "name": "run_command", "args": { "CommandLine": "cargo test --workspace" } },
                    { "name": "read_file", "args": { "Path": "/repo/src/engine.rs" } },
                    { "name": "read_file", "args": { "Path": "/repo/src/engine.rs" } },
                    { "name": "read_file", "args": { "Path": "/repo/node_modules/pkg/index.js" } }
                ]
            }),
            json!({ "step_index": 2, "type": "GENERIC", "content": cargo_out }),
            json!({ "step_index": 3, "type": "GENERIC", "content": big_read }),
            json!({ "step_index": 4, "type": "GENERIC", "content": big_read }),
            json!({ "step_index": 5, "type": "GENERIC", "content": "module.exports = {}\n".repeat(40) }),
        ];

        let mut raw = String::new();
        for ev in &events {
            raw.push_str(&ev.to_string());
            raw.push('\n');
        }
        fs::write(&tp, raw).expect("write tp");

        let analyzer = TokenAuditAnalyzer::with_dirs(
            tmp.path().join("cache"),
            tmp.path().join("ledger"),
            tmp.path().join("brain"),
        );
        let policy = TokenGuardPolicy::default();

        // 200k 窗口下 160k 上下文达到 80% (Emergency) -> 动态水位较 Static Normal 进一步收紧切片与蒸馏
        let batch = ReplayBenchEngine::run(
            &analyzer,
            &ReplayBenchOptions {
                path: Some(tp),
                context_window: Some(200_000),
                ..ReplayBenchOptions::default()
            },
            &policy,
        )
        .expect("replay bench");

        let rep = &batch.sessions[0];
        assert_eq!(rep.peak_watermark_tier, "emergency");
        assert!(rep.prefix_cache_preserved);
        assert!(rep.static_normal.net_saved_bytes > 0);
        assert!(rep.dynamic_watermark.net_saved_bytes > rep.static_normal.net_saved_bytes);
        assert!(rep.watermark_extra_saved_bytes > 0);
        assert_eq!(rep.dynamic_watermark.distill_hits, 1);
        assert_eq!(rep.dynamic_watermark.read_slice_hits, 1);
        assert_eq!(rep.dynamic_watermark.read_ledger_denies, 1);
        assert_eq!(rep.dynamic_watermark.guard_denies, 1);
        assert_eq!(rep.dynamic_watermark.failure_stack_preservation_pct, 100.0);
        assert_eq!(rep.dynamic_watermark.outline_overhead_bytes, 630);
        assert_eq!(rep.dynamic_watermark.watermark_hint_bytes, WATERMARK_HINT_OVERHEAD_BYTES);
    }

    #[test]
    fn test_replay_bench_no_double_count_distill_and_claude_format() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let tp = tmp.path().join("claude_replay.jsonl");
        let mut lines = String::new();
        lines.push_str(&json!({
            "type": "assistant",
            "message": {
                "usage": { "input_tokens": 5000, "cache_read_input_tokens": 15000 },
                "content": [
                    { "type": "tool_use", "name": "Bash", "input": { "command": "cargo test" } },
                    { "type": "tool_use", "name": "Read", "input": { "file_path": "/repo/src/lib.rs", "offset": 1, "limit": 100 } },
                    { "type": "tool_use", "name": "Read", "input": { "file_path": "/repo/src/lib.rs", "offset": 1, "limit": 100 } }
                ]
            }
        }).to_string());
        lines.push('\n');
        let distilled_body = "ok\n[agent-body distill: 20000B (400L) -> 1000B (20L), -95% | kind=build_test | exit=0 | full: /tmp/x.log]\n";
        let read_body = (1..=100).map(|i| format!("{}: line {}\n", i, i)).collect::<String>();
        lines.push_str(&json!({
            "type": "user",
            "message": {
                "content": [
                    { "type": "tool_result", "content": distilled_body },
                    { "type": "tool_result", "content": read_body },
                    { "type": "tool_result", "content": read_body }
                ]
            }
        }).to_string());
        lines.push('\n');
        fs::write(&tp, lines).expect("write claude replay");

        let analyzer = TokenAuditAnalyzer::with_dirs(
            tmp.path().join("cache"),
            tmp.path().join("ledger"),
            tmp.path().join("brain"),
        );
        let batch = ReplayBenchEngine::run(
            &analyzer,
            &ReplayBenchOptions {
                path: Some(tp),
                ..ReplayBenchOptions::default()
            },
            &TokenGuardPolicy::default(),
        )
        .expect("replay claude");

        let rep = &batch.sessions[0];
        assert_eq!(rep.static_normal.already_distilled_calls, 1);
        assert_eq!(rep.static_normal.distill_saved_bytes, 19_000);
        assert_eq!(rep.static_normal.read_ledger_denies, 1);
    }

    #[test]
    fn test_replay_bench_chronological_cross_session_reuse_and_edit_invalidation() {
        use std::time::{Duration, SystemTime};
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let brain_dir = tmp.path().join("brain");
        let base_t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let guide_path = "/repo/docs/guide.md";
        let doc_body = (1..=160)
            .map(|i| format!("{i}: Detailed cross-session verification paragraph number {i:03} for realistic byte size.\n"))
            .collect::<String>();
        assert!(doc_body.len() > 12_000);

        let write_sess = |id: &str, secs_offset: u64, also_edit: bool| {
            let sdir = brain_dir.join(id).join(".system_generated").join("logs");
            fs::create_dir_all(&sdir).expect("mkdir");
            let tp = sdir.join("transcript_full.jsonl");
            let mut calls = vec![json!({ "name": "Read", "args": { "file_path": guide_path } })];
            if also_edit {
                calls.push(json!({ "name": "Edit", "args": { "file_path": guide_path } }));
            }
            let mut raw = json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "input_tokens": 5_000,
                "tool_calls": calls,
            })
            .to_string();
            raw.push('\n');
            raw.push_str(&json!({ "step_index": 2, "type": "GENERIC", "content": doc_body }).to_string());
            raw.push('\n');
            if also_edit {
                raw.push_str(&json!({ "step_index": 3, "type": "GENERIC", "content": "ok edited" }).to_string());
                raw.push('\n');
            }
            fs::write(&tp, raw).expect("write tp");
            let f = fs::File::options().write(true).open(&tp).expect("open");
            f.set_modified(base_t + Duration::from_secs(secs_offset)).expect("set mtime");
        };

        write_sess("sess-1-old", 10, false);
        write_sess("sess-2-mid", 20, true);
        write_sess("sess-3-new", 30, false);

        let analyzer = TokenAuditAnalyzer::with_dirs(
            tmp.path().join("cache"),
            tmp.path().join("ledger"),
            brain_dir,
        );
        let batch = ReplayBenchEngine::run(
            &analyzer,
            &ReplayBenchOptions {
                latest: 5,
                client: Some("antigravity".to_string()),
                ..ReplayBenchOptions::default()
            },
            &TokenGuardPolicy::default(),
        )
        .expect("replay bench");

        assert_eq!(batch.sessions.len(), 3);
        // Display order stays newest-first
        assert_eq!(batch.sessions[0].conversation_id, "sess-3-new");
        assert_eq!(batch.sessions[1].conversation_id, "sess-2-mid");
        assert_eq!(batch.sessions[2].conversation_id, "sess-1-old");

        // sess-1 warms cache (0 reuse), sess-2 reuses (1 hit, net > 0) then edits, sess-3 invalidates (0 hits)
        assert_eq!(batch.sessions[2].dynamic_watermark.cross_session_reuse_hits, 0);
        assert_eq!(batch.sessions[1].dynamic_watermark.cross_session_reuse_hits, 1);
        assert!(batch.sessions[1].dynamic_watermark.cross_session_saved_bytes > 8_000);
        assert_eq!(batch.sessions[1].dynamic_watermark.cross_session_digest_overhead_bytes, 520);
        assert_eq!(batch.sessions[0].dynamic_watermark.cross_session_reuse_hits, 0);
        assert_eq!(batch.cross_session.cross_session_reused_hits, 1);
        assert!(batch.cross_session.cross_session_digest_overhead_bytes > 0);
        assert!(batch.cross_session.cross_session_net_saved_bytes > 0);
        assert_eq!(
            batch.cross_session.cross_session_net_saved_bytes,
            batch
                .cross_session
                .cross_session_reused_saved_bytes
                .saturating_sub(batch.cross_session.cross_session_digest_overhead_bytes)
        );
        assert_eq!(batch.by_client.len(), 1);
        assert_eq!(batch.by_client[0].cross_session_reuse_hits, 1);
        assert_eq!(
            batch.by_client[0].cross_session_net_saved_bytes,
            batch.cross_session.cross_session_net_saved_bytes
        );
    }
}
