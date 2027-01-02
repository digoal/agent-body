//! 基于 `transcriptPath` 的增量 Token 归因与降本成效审计引擎 (`TokenAuditAnalyzer`)
//!
//! 自动优先读取未截断 `transcript_full.jsonl`（兼容 `transcript.jsonl` 与 Claude/通用 JSONL），
//! 支持按会话字节游标增量断点续算，精确归因：
//! 1. 当前活跃窗口 (`active_epoch`) 与全会话 (`all_epochs`) 各工具字节/估算 Token 占比；
//! 2. Prefix Cache 命中率、上下文峰值与动态水位余量；
//! 3. `agent-body distill` 实测省流、`ReadLedger` 拦截与估算省流、`Outline` 导览注入；
//! 4. Top-5 最重单次工具载荷与可操作优化建议。

use std::collections::{BTreeMap, VecDeque};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::hooks::read_ledger::ReadLedgerStore;
use crate::hooks::read_ledger_helpers::{meta_version, sanitize_conv_id};
pub use crate::hooks::token_audit_helpers::format_batch_report_table;
use crate::hooks::token_audit_clients::{
    collect_claude_targets, collect_codex_targets, infer_brain_client_from_path,
    normalize_brain_client,
};
use crate::hooks::token_audit_helpers::{
    build_recommendations, estimate_tokens, infer_conv_id_from_path, load_audit_cache,
    process_transcript_from_offset, round1, save_audit_cache, select_file_from_path,
    summarize_epoch,
};
use crate::hooks::token_guard::TokenGuardPolicy;
use crate::hooks::watermark::{
    compute_tier_with_hysteresis, resolve_effective_window, ContextWatermarkTier,
};

pub(crate) const ESTIMATED_BYTES_PER_LINE: u64 = 48;

/// CLI / API 审计查询参数
#[derive(Debug, Clone)]
pub struct TokenAuditOptions {
    pub path: Option<PathBuf>,
    pub session: Option<String>,
    pub latest: usize,
    pub compact_only: bool,
    pub no_cache: bool,
    pub json: bool,
    pub client: Option<String>,
    pub sovereign: bool,
}

impl Default for TokenAuditOptions {
    fn default() -> Self {
        Self {
            path: None,
            session: None,
            latest: 1,
            compact_only: false,
            no_cache: false,
            json: false,
            client: None,
            sovereign: false,
        }
    }
}

/// 单个工具统计汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolAttributionItem {
    pub tool_name: String,
    pub calls: usize,
    pub output_bytes: u64,
    pub est_tokens: u64,
    pub share_pct: f64,
    pub max_single_bytes: u64,
    pub truncated_count: usize,
    pub top_target: String,
}

/// 单纪元（活跃窗口或全会话）汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpochSummary {
    pub planner_turns: usize,
    pub total_input_tokens: u64,
    #[serde(default)]
    pub total_cache_creation_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_output_tokens: u64,
    pub tool_calls_dispatched: usize,
    pub tool_outputs_recorded: usize,
    pub total_tool_output_bytes: u64,
    pub total_tool_est_tokens: u64,
    pub truncated_tool_outputs: usize,
    pub tools: Vec<ToolAttributionItem>,
}

/// Agent Body 降本成效面板
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenSavingsSummary {
    pub distill_hits: usize,
    pub distill_raw_bytes: u64,
    pub distill_out_bytes: u64,
    pub distill_saved_bytes: u64,
    pub distill_saved_pct: f64,
    pub read_ledger_hook_denies: usize,
    pub token_guard_denies: usize,
    pub read_ledger_recorded_reads: usize,
    pub read_ledger_recorded_denies: usize,
    pub read_ledger_est_saved_lines: usize,
    pub read_ledger_est_saved_bytes: u64,
    pub read_ledger_bytes_per_line_assumption: u64,
    pub outline_injections: usize,
    pub outline_bytes: u64,
    pub watermark_switches: usize,
}

/// 单次最重工具载荷记录
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeavyToolCall {
    pub step_index: u64,
    pub tool_name: String,
    pub target: String,
    pub output_bytes: u64,
    pub est_tokens: u64,
    pub truncated: bool,
}

/// 单会话 Token 归因审计报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenAuditReport {
    #[serde(default)]
    pub brain_client: String,
    pub conversation_id: String,
    pub transcript_path: String,
    pub used_full_transcript: bool,
    pub file_size_bytes: u64,
    pub cache_hit: bool,
    pub checkpoint_count: u64,
    pub context_window_tokens: u64,
    pub latest_context_tokens: u64,
    pub peak_context_tokens: u64,
    pub usage_pct: f64,
    pub remaining_to_compact_tokens: u64,
    pub remaining_to_emergency_tokens: u64,
    pub watermark_tier: String,
    pub watermark_tier_zh: String,
    pub cache_hit_pct: f64,
    pub latest_model: String,
    pub user_turns: usize,
    pub user_input_bytes: u64,
    pub system_messages: usize,
    pub system_message_bytes: u64,
    pub total_thinking_bytes: u64,
    pub active_epoch: EpochSummary,
    pub all_epochs: EpochSummary,
    pub savings: TokenSavingsSummary,
    pub heaviest_calls: Vec<HeavyToolCall>,
    pub recommendations: Vec<String>,
}

/// 多会话批量审计汇总报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenAuditBatchReport {
    pub scanned_sessions: usize,
    pub total_tool_output_bytes: u64,
    pub total_distill_saved_bytes: u64,
    pub total_read_ledger_est_saved_bytes: u64,
    pub sessions: Vec<TokenAuditReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct ToolAccumulator {
    pub(crate) calls: usize,
    pub(crate) output_bytes: u64,
    pub(crate) max_single_bytes: u64,
    pub(crate) truncated_count: usize,
    pub(crate) targets: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct EpochAccumulator {
    pub(crate) planner_turns: usize,
    pub(crate) total_input_tokens: u64,
    #[serde(default)]
    pub(crate) total_cache_creation_tokens: u64,
    pub(crate) total_cache_read_tokens: u64,
    pub(crate) total_output_tokens: u64,
    pub(crate) tool_calls_dispatched: usize,
    pub(crate) tool_outputs_recorded: usize,
    pub(crate) total_tool_output_bytes: u64,
    pub(crate) truncated_tool_outputs: usize,
    pub(crate) tools: BTreeMap<String, ToolAccumulator>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct AuditCacheState {
    pub(crate) source_path: String,
    pub(crate) file_len: u64,
    pub(crate) mtime_secs: u64,
    pub(crate) mtime_nanos: u32,
    pub(crate) offset: u64,
    pub(crate) all_epochs: EpochAccumulator,
    pub(crate) active_epoch: EpochAccumulator,
    pub(crate) pending_tool_queue: VecDeque<(String, String)>,
    pub(crate) checkpoint_count: u64,
    pub(crate) latest_context_tokens: u64,
    pub(crate) peak_context_tokens: u64,
    pub(crate) latest_model: String,
    pub(crate) total_thinking_bytes: u64,
    pub(crate) user_turns: usize,
    pub(crate) user_input_bytes: u64,
    pub(crate) system_messages: usize,
    pub(crate) system_message_bytes: u64,
    pub(crate) distill_hits: usize,
    pub(crate) distill_raw_bytes: u64,
    pub(crate) distill_out_bytes: u64,
    pub(crate) read_ledger_hook_denies: usize,
    pub(crate) token_guard_denies: usize,
    pub(crate) outline_injections: usize,
    pub(crate) outline_bytes: u64,
    pub(crate) watermark_switches: usize,
    pub(crate) heaviest_calls: Vec<HeavyToolCall>,
    #[serde(default)]
    pub(crate) brain_client: String,
    #[serde(default)]
    pub(crate) last_codex_total_input: u64,
    #[serde(default)]
    pub(crate) last_codex_total_cached: u64,
    #[serde(default)]
    pub(crate) last_codex_total_output: u64,
    #[serde(default)]
    pub(crate) codex_context_window: u64,
}

/// 增量 Token 归因分析器（支持自定义目录以便测试隔离）
#[derive(Debug, Clone)]
pub struct TokenAuditAnalyzer {
    cache_dir: PathBuf,
    ledger_dir: PathBuf,
    brain_dirs: Vec<PathBuf>,
    claude_dirs: Vec<PathBuf>,
    codex_dirs: Vec<PathBuf>,
}

impl TokenAuditAnalyzer {
    /// 使用宿主机默认路径构造分析器（原生发现 Antigravity / Claude Code / Codex 三大脑）
    ///
    /// 可通过 `AGENT_BODY_TOKEN_AUDIT_BRAIN_DIR` 覆盖为隔离测试目录（不触碰宿主机 `~/.agent-body`）。
    pub fn default_host() -> Self {
        if let Ok(raw) = env::var("AGENT_BODY_TOKEN_AUDIT_BRAIN_DIR") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let base = PathBuf::from(trimmed);
                return Self {
                    cache_dir: base.join(".cache"),
                    ledger_dir: base.join(".ledger"),
                    brain_dirs: vec![base],
                    claude_dirs: Vec::new(),
                    codex_dirs: Vec::new(),
                };
            }
        }
        let home = env::var("HOME")
            .or_else(|_| env::var("USERPROFILE"))
            .unwrap_or_else(|_| "/tmp".to_string());
        let home_p = PathBuf::from(home);
        let data_dir = crate::config::effective_data_dir();
        Self {
            cache_dir: data_dir.join("tmp").join("token_audit"),
            ledger_dir: data_dir.join("tmp").join("read_ledger"),
            brain_dirs: vec![home_p.join(".gemini").join("antigravity-cli").join("brain")],
            claude_dirs: vec![home_p.join(".claude").join("projects")],
            codex_dirs: vec![home_p.join(".codex").join("sessions")],
        }
    }

    /// 使用隔离目录构造分析器（单测与集成测试用，默认仅 Antigravity 目录）
    pub fn with_dirs<P1: Into<PathBuf>, P2: Into<PathBuf>, P3: Into<PathBuf>>(
        cache_dir: P1,
        ledger_dir: P2,
        brain_dir: P3,
    ) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            ledger_dir: ledger_dir.into(),
            brain_dirs: vec![brain_dir.into()],
            claude_dirs: Vec::new(),
            codex_dirs: Vec::new(),
        }
    }

    /// 使用隔离三大脑目录构造分析器（跨大脑单测与回归验证用）
    pub fn with_multi_brain_dirs<
        P1: Into<PathBuf>,
        P2: Into<PathBuf>,
        P3: Into<PathBuf>,
        P4: Into<PathBuf>,
        P5: Into<PathBuf>,
    >(
        cache_dir: P1,
        ledger_dir: P2,
        brain_dir: P3,
        claude_dir: P4,
        codex_dir: P5,
    ) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            ledger_dir: ledger_dir.into(),
            brain_dirs: vec![brain_dir.into()],
            claude_dirs: vec![claude_dir.into()],
            codex_dirs: vec![codex_dir.into()],
        }
    }

    /// 执行一次归因审计（支持单会话或多会话聚合）
    pub fn audit(
        &self,
        opts: &TokenAuditOptions,
        policy: &TokenGuardPolicy,
    ) -> Result<TokenAuditBatchReport> {
        let targets = self.resolve_targets(opts)?;
        if targets.is_empty() {
            bail!("未找到可审计的会话 transcript 日志（可通过 --path 或 --session 显式指定）");
        }

        let mut sessions = Vec::with_capacity(targets.len());
        let mut total_tool_output_bytes = 0u64;
        let mut total_distill_saved_bytes = 0u64;
        let mut total_read_ledger_est_saved_bytes = 0u64;

        for (conv_id, path, used_full, client) in targets {
            let report =
                self.audit_single(&conv_id, &path, used_full, opts.no_cache, policy, &client)?;
            total_tool_output_bytes = total_tool_output_bytes
                .saturating_add(report.all_epochs.total_tool_output_bytes);
            total_distill_saved_bytes =
                total_distill_saved_bytes.saturating_add(report.savings.distill_saved_bytes);
            total_read_ledger_est_saved_bytes = total_read_ledger_est_saved_bytes
                .saturating_add(report.savings.read_ledger_est_saved_bytes);
            sessions.push(report);
        }

        Ok(TokenAuditBatchReport {
            scanned_sessions: sessions.len(),
            total_tool_output_bytes,
            total_distill_saved_bytes,
            total_read_ledger_est_saved_bytes,
            sessions,
        })
    }

    /// 解析单个 transcript 文件（零 DB + 字节游标增量断点续算）
    pub fn audit_single(
        &self,
        conversation_id: &str,
        transcript_path: &Path,
        used_full_transcript: bool,
        no_cache: bool,
        policy: &TokenGuardPolicy,
        brain_client: &str,
    ) -> Result<TokenAuditReport> {
        let meta = fs::metadata(transcript_path)?;
        let (mtime_secs, mtime_nanos, file_len) = meta_version(&meta);
        let tp_str = transcript_path.to_string_lossy().to_string();
        let cache_file = self
            .cache_dir
            .join(format!("{}.audit_cache.json", sanitize_conv_id(conversation_id)));

        let mut state = if no_cache {
            AuditCacheState::default()
        } else {
            load_audit_cache(&cache_file)
        };

        let same_source = state.source_path == tp_str && file_len >= state.offset;
        let exact_hit = !no_cache
            && same_source
            && state.file_len == file_len
            && state.mtime_secs == mtime_secs
            && state.mtime_nanos == mtime_nanos;

        if !exact_hit {
            if !same_source {
                state = AuditCacheState {
                    source_path: tp_str.clone(),
                    brain_client: brain_client.to_string(),
                    ..AuditCacheState::default()
                };
            }
            if state.brain_client.is_empty() {
                state.brain_client = brain_client.to_string();
            }
            process_transcript_from_offset(transcript_path, &mut state, file_len)?;
            state.source_path = tp_str.clone();
            state.file_len = file_len;
            state.mtime_secs = mtime_secs;
            state.mtime_nanos = mtime_nanos;
            save_audit_cache(&self.cache_dir, &cache_file, &state);
        }

        let ledger_store = ReadLedgerStore::with_dir(&self.ledger_dir);
        let ledger_summary = ledger_store.inspect_session(conversation_id);

        let window_tokens = if state.codex_context_window > 0 {
            state.codex_context_window
        } else {
            resolve_effective_window(policy) as u64
        };
        let effective_tokens = if state.latest_context_tokens > 0 {
            state.latest_context_tokens
        } else {
            estimate_tokens(state.active_epoch.total_tool_output_bytes)
        };
        let usage_pct = if window_tokens > 0 {
            ((effective_tokens as f64 / window_tokens as f64) * 100.0).min(999.9)
        } else {
            0.0
        };
        let compact_pct = policy.watermark_compact_pct.clamp(20, 85) as f64;
        let emergency_pct = policy
            .watermark_emergency_pct
            .clamp(30, 95)
            .max(policy.watermark_compact_pct.saturating_add(1)) as f64;
        let tier = compute_tier_with_hysteresis(
            ContextWatermarkTier::Normal,
            usage_pct,
            compact_pct,
            emergency_pct,
            false,
        );

        let compact_threshold_tok = ((window_tokens as f64) * (compact_pct / 100.0)).round() as u64;
        let emergency_threshold_tok =
            ((window_tokens as f64) * (emergency_pct / 100.0)).round() as u64;

        let all_denom = state
            .all_epochs
            .total_input_tokens
            .saturating_add(state.all_epochs.total_cache_creation_tokens)
            .saturating_add(state.all_epochs.total_cache_read_tokens);
        let cache_hit_pct = if all_denom > 0 {
            round1((state.all_epochs.total_cache_read_tokens as f64 / all_denom as f64) * 100.0)
        } else {
            0.0
        };

        let distill_saved_bytes = state.distill_raw_bytes.saturating_sub(state.distill_out_bytes);
        let distill_saved_pct = if state.distill_raw_bytes > 0 {
            round1((distill_saved_bytes as f64 / state.distill_raw_bytes as f64) * 100.0)
        } else {
            0.0
        };
        let rl_est_bytes =
            (ledger_summary.estimated_saved_lines as u64).saturating_mul(ESTIMATED_BYTES_PER_LINE);

        let active_epoch = summarize_epoch(&state.active_epoch);
        let all_epochs = summarize_epoch(&state.all_epochs);
        let heaviest_calls: Vec<HeavyToolCall> =
            state.heaviest_calls.iter().take(5).cloned().collect();

        let savings = TokenSavingsSummary {
            distill_hits: state.distill_hits,
            distill_raw_bytes: state.distill_raw_bytes,
            distill_out_bytes: state.distill_out_bytes,
            distill_saved_bytes,
            distill_saved_pct,
            read_ledger_hook_denies: state.read_ledger_hook_denies,
            token_guard_denies: state.token_guard_denies,
            read_ledger_recorded_reads: ledger_summary.total_reads,
            read_ledger_recorded_denies: ledger_summary.total_denies,
            read_ledger_est_saved_lines: ledger_summary.estimated_saved_lines,
            read_ledger_est_saved_bytes: rl_est_bytes,
            read_ledger_bytes_per_line_assumption: ESTIMATED_BYTES_PER_LINE,
            outline_injections: state.outline_injections,
            outline_bytes: state.outline_bytes,
            watermark_switches: state.watermark_switches,
        };

        let recommendations = build_recommendations(
            &active_epoch,
            tier,
            usage_pct,
            used_full_transcript,
            &heaviest_calls,
        );

        let resolved_client = if !brain_client.is_empty() {
            brain_client.to_string()
        } else if !state.brain_client.is_empty() {
            state.brain_client.clone()
        } else {
            infer_brain_client_from_path(transcript_path)
        };

        Ok(TokenAuditReport {
            brain_client: resolved_client,
            conversation_id: conversation_id.to_string(),
            transcript_path: tp_str,
            used_full_transcript,
            file_size_bytes: file_len,
            cache_hit: exact_hit,
            checkpoint_count: state.checkpoint_count,
            context_window_tokens: window_tokens,
            latest_context_tokens: effective_tokens,
            peak_context_tokens: state.peak_context_tokens.max(effective_tokens),
            usage_pct: round1(usage_pct),
            remaining_to_compact_tokens: compact_threshold_tok.saturating_sub(effective_tokens),
            remaining_to_emergency_tokens: emergency_threshold_tok.saturating_sub(effective_tokens),
            watermark_tier: tier.as_str().to_string(),
            watermark_tier_zh: tier.label_zh().to_string(),
            cache_hit_pct,
            latest_model: if state.latest_model.is_empty() {
                "unknown".to_string()
            } else {
                state.latest_model
            },
            user_turns: state.user_turns,
            user_input_bytes: state.user_input_bytes,
            system_messages: state.system_messages,
            system_message_bytes: state.system_message_bytes,
            total_thinking_bytes: state.total_thinking_bytes,
            active_epoch,
            all_epochs,
            savings,
            heaviest_calls,
            recommendations,
        })
    }

    pub(crate) fn resolve_targets(
        &self,
        opts: &TokenAuditOptions,
    ) -> Result<Vec<(String, PathBuf, bool, String)>> {
        if let Some(ref raw_path) = opts.path {
            let (chosen, used_full) = select_file_from_path(raw_path, opts.compact_only)?;
            let conv_id = infer_conv_id_from_path(&chosen);
            let client = opts
                .client
                .as_deref()
                .and_then(normalize_brain_client)
                .unwrap_or_else(|| infer_brain_client_from_path(&chosen));
            return Ok(vec![(conv_id, chosen, used_full, client)]);
        }

        let client_filter = opts.client.as_deref().and_then(normalize_brain_client);

        if let Some(ref sid) = opts.session {
            let trimmed = sid.trim();
            if trimmed.is_empty() {
                bail!("--session 不能为空");
            }
            if client_filter.as_deref().is_none_or(|c| c == "antigravity") {
                for root in &self.brain_dirs {
                    let logs = root.join(trimmed).join(".system_generated").join("logs");
                    if logs.is_dir() {
                        if let Ok((chosen, used_full)) =
                            select_file_from_path(&logs, opts.compact_only)
                        {
                            return Ok(vec![(
                                trimmed.to_string(),
                                chosen,
                                used_full,
                                "antigravity".to_string(),
                            )]);
                        }
                    }
                }
            }
            if client_filter.as_deref().is_none_or(|c| c == "claude") {
                for (_, id, p, full) in collect_claude_targets(&self.claude_dirs) {
                    if id == trimmed || id.contains(trimmed) {
                        return Ok(vec![(id, p, full, "claude".to_string())]);
                    }
                }
            }
            if client_filter.as_deref().is_none_or(|c| c == "codex") {
                for (_, id, p, full) in collect_codex_targets(&self.codex_dirs) {
                    if id == trimmed || id.contains(trimmed) {
                        return Ok(vec![(id, p, full, "codex".to_string())]);
                    }
                }
            }
            bail!("未在宿主机三大脑目录找到会话 `{}` 的 transcript 日志", trimmed);
        }

        let want = opts.latest.max(1);
        let mut found = self.scan_all_client_targets(opts.compact_only, client_filter.as_deref());
        found.sort_by_key(|a| std::cmp::Reverse(a.0));
        Ok(found
            .into_iter()
            .take(want)
            .map(|(_, id, p, full, client)| (id, p, full, client))
            .collect())
    }

    /// 跨三大脑均衡采样目标（防止单一高频客户端挤占全部名额）
    pub(crate) fn resolve_targets_balanced(
        &self,
        opts: &TokenAuditOptions,
        max_per_client: usize,
    ) -> Result<Vec<(String, PathBuf, bool, String)>> {
        if opts.path.is_some() || opts.session.is_some() {
            return self.resolve_targets(opts);
        }
        let client_filter = opts.client.as_deref().and_then(normalize_brain_client);
        let cap = max_per_client.max(1);
        let mut out: Vec<(SystemTime, String, PathBuf, bool, String)> = Vec::new();
        for target_client in ["antigravity", "claude", "codex"] {
            if client_filter
                .as_deref()
                .is_some_and(|c| c != target_client)
            {
                continue;
            }
            let mut bucket = self.scan_all_client_targets(opts.compact_only, Some(target_client));
            bucket.sort_by_key(|a| std::cmp::Reverse(a.0));
            out.extend(bucket.into_iter().take(cap));
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.0));
        Ok(out
            .into_iter()
            .map(|(_, id, p, full, client)| (id, p, full, client))
            .collect())
    }

    fn scan_all_client_targets(
        &self,
        compact_only: bool,
        client_filter: Option<&str>,
    ) -> Vec<(SystemTime, String, PathBuf, bool, String)> {
        let mut found: Vec<(SystemTime, String, PathBuf, bool, String)> = Vec::new();
        if client_filter.is_none_or(|c| c == "antigravity") {
            for root in &self.brain_dirs {
                let Ok(entries) = fs::read_dir(root) else {
                    continue;
                };
                for ent in entries.filter_map(|r| r.ok()) {
                    let dir = ent.path();
                    if !dir.is_dir() {
                        continue;
                    }
                    let conv_id = dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let logs = dir.join(".system_generated").join("logs");
                    if !logs.is_dir() {
                        continue;
                    }
                    if let Ok((chosen, used_full)) = select_file_from_path(&logs, compact_only) {
                        let mtime = chosen
                            .metadata()
                            .and_then(|m| m.modified())
                            .unwrap_or(UNIX_EPOCH);
                        found.push((mtime, conv_id, chosen, used_full, "antigravity".to_string()));
                    }
                }
            }
        }
        if client_filter.is_none_or(|c| c == "claude") {
            for (mtime, id, p, full) in collect_claude_targets(&self.claude_dirs) {
                found.push((mtime, id, p, full, "claude".to_string()));
            }
        }
        if client_filter.is_none_or(|c| c == "codex") {
            for (mtime, id, p, full) in collect_codex_targets(&self.codex_dirs) {
                found.push((mtime, id, p, full, "codex".to_string()));
            }
        }
        found
    }
}

/// CLI 入口封装 (`agent-body hooks token-audit`)
pub fn run_token_audit_cli(opts: &TokenAuditOptions, policy: &TokenGuardPolicy) -> Result<()> {
    let analyzer = TokenAuditAnalyzer::default_host();
    let batch = analyzer.audit(opts, policy)?;
    if opts.json {
        if batch.sessions.len() == 1
            && (opts.path.is_some() || opts.session.is_some() || opts.latest <= 1)
        {
            println!("{}", serde_json::to_string_pretty(&batch.sessions[0])?);
        } else {
            println!("{}", serde_json::to_string_pretty(&batch)?);
        }
    } else {
        println!("{}", format_batch_report_table(&batch));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_token_audit_agy_attribution_checkpoint_and_no_false_distill() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        let ledger_dir = tmp.path().join("ledger");
        let brain_dir = tmp.path().join("brain");
        let conv = "conv-audit-1";
        let logs = brain_dir.join(conv).join(".system_generated").join("logs");
        fs::create_dir_all(&logs).expect("mkdir logs");

        let compact_p = logs.join("transcript.jsonl");
        let full_p = logs.join("transcript_full.jsonl");
        fs::write(&compact_p, "{}\n").expect("write compact");

        let lines = vec![
            serde_json::json!({
                "step_index": 2,
                "type": "PLANNER_RESPONSE",
                "model": "gemini-4-neon-high",
                "input_tokens": 10000,
                "cache_read_tokens": 40000,
                "output_tokens": 200,
                "tool_calls": [
                    { "name": "read_file", "args": { "Path": "/repo/src/hooks/distill.rs" } },
                    { "name": "run_command", "args": { "CommandLine": "cargo test --lib" } }
                ]
            }),
            serde_json::json!({
                "step_index": 3,
                "type": "GENERIC",
                "content": "[agent-body distill: 10000B (100L) -> 500B (10L), -95% | kind=build_test | exit=0 | full: /tmp/fake.log]"
            }),
            serde_json::json!({
                "step_index": 4,
                "type": "GENERIC",
                "content": "ok\n[agent-body distill: 20000B (300L) -> 1000B (20L), -95% | kind=build_test | exit=0 | full: /tmp/real.log]\n"
            }),
            serde_json::json!({
                "step_index": 5,
                "type": "SYSTEM_MESSAGE",
                "content": "[agent-body 文件骨架导览] big.rs (rust, 900L)\n- L260 fn run()"
            }),
            serde_json::json!({
                "step_index": 6,
                "type": "CHECKPOINT",
                "input_tokens": 300000,
                "cache_read_tokens": 0
            }),
            serde_json::json!({
                "step_index": 7,
                "type": "PLANNER_RESPONSE",
                "model": "gemini-4-neon-high",
                "input_tokens": 20000,
                "cache_read_tokens": 80000,
                "output_tokens": 150,
                "tool_calls": [
                    { "name": "read_file", "args": { "Path": "/repo/src/main.rs" } }
                ]
            }),
            serde_json::json!({
                "step_index": 8,
                "type": "GENERIC",
                "content": "Encountered error in tool execution: tool call denied by pre-tool hook: [agent-body ReadLedger] 文件 main.rs L1~200 已读"
            }),
        ];
        let mut raw = String::new();
        for v in &lines {
            raw.push_str(&v.to_string());
            raw.push('\n');
        }
        fs::write(&full_p, raw).expect("write full");

        let analyzer = TokenAuditAnalyzer::with_dirs(&cache_dir, &ledger_dir, &brain_dir);
        let opts = TokenAuditOptions {
            session: Some(conv.to_string()),
            ..TokenAuditOptions::default()
        };
        let policy = TokenGuardPolicy::default();

        let batch1 = analyzer.audit(&opts, &policy).expect("audit 1");
        let rep1 = &batch1.sessions[0];
        assert!(rep1.used_full_transcript);
        assert!(!rep1.cache_hit);
        assert_eq!(rep1.checkpoint_count, 1);
        assert_eq!(rep1.latest_context_tokens, 100_000);
        assert_eq!(rep1.peak_context_tokens, 100_000);
        assert_eq!(rep1.savings.distill_hits, 1, "read_file 中的 distill 示例不得误计");
        assert_eq!(rep1.savings.distill_raw_bytes, 20_000);
        assert_eq!(rep1.savings.distill_out_bytes, 1_000);
        assert_eq!(rep1.savings.distill_saved_bytes, 19_000);
        assert_eq!(rep1.savings.read_ledger_hook_denies, 1);
        assert_eq!(rep1.savings.outline_injections, 1);
        assert_eq!(rep1.active_epoch.planner_turns, 1);
        assert_eq!(rep1.all_epochs.planner_turns, 2);
        assert_eq!(rep1.active_epoch.tools.len(), 1);
        assert_eq!(rep1.all_epochs.tools.len(), 2);

        let batch2 = analyzer.audit(&opts, &policy).expect("audit 2");
        assert!(batch2.sessions[0].cache_hit);
        assert_eq!(batch2.sessions[0].savings.distill_saved_bytes, 19_000);

        let mut f = fs::OpenOptions::new().append(true).open(&full_p).expect("open");
        writeln!(
            f,
            "{}",
            serde_json::json!({
                "step_index": 9,
                "type": "PLANNER_RESPONSE",
                "model": "gemini-4-neon-high",
                "input_tokens": 500000,
                "cache_read_tokens": 100000,
                "output_tokens": 100,
                "tool_calls": [
                    { "name": "grep_search", "args": { "Query": "WatermarkStore" } }
                ]
            })
        )
        .expect("append p");
        writeln!(
            f,
            "{}",
            serde_json::json!({
                "step_index": 10,
                "type": "GENERIC",
                "content": "match1\nmatch2\n"
            })
        )
        .expect("append g");

        let inc = analyzer.audit(&opts, &policy).expect("audit inc");
        let full_opts = TokenAuditOptions {
            no_cache: true,
            ..opts.clone()
        };
        let full = analyzer.audit(&full_opts, &policy).expect("audit full");
        assert!(!inc.sessions[0].cache_hit);
        assert_eq!(inc.sessions[0].watermark_tier, "compact");
        assert_eq!(
            inc.sessions[0].all_epochs.total_tool_output_bytes,
            full.sessions[0].all_epochs.total_tool_output_bytes
        );
        assert_eq!(
            inc.sessions[0].active_epoch.tools.len(),
            full.sessions[0].active_epoch.tools.len()
        );
    }

    #[test]
    fn test_token_audit_generic_claude_format_fallback() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        let ledger_dir = tmp.path().join("ledger");
        let brain_dir = tmp.path().join("brain");
        let jsonl = tmp.path().join("claude_session.jsonl");
        let content = format!(
            "{}\n{}\n",
            serde_json::json!({
                "type": "assistant",
                "message": {
                    "usage": { "input_tokens": 12000, "cache_read_input_tokens": 48000, "output_tokens": 300 },
                    "content": [{ "type": "tool_use", "name": "Read", "input": { "file_path": "/a/b/c.rs" } }]
                }
            }),
            serde_json::json!({
                "type": "user",
                "message": {
                    "content": [{ "type": "tool_result", "content": "fn hello() {}\n" }]
                }
            })
        );
        fs::write(&jsonl, content).expect("write claude jsonl");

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
        assert_eq!(rep.latest_context_tokens, 60_000);
        assert_eq!(rep.active_epoch.tools[0].tool_name, "Read");
        assert_eq!(rep.active_epoch.tools[0].top_target, "b/c.rs");
    }
}
