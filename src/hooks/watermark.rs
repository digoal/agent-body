//! 动态上下文水位感知与紧凑档位引擎 (`WatermarkStore`)
//!
//! 在零 SQLite 打开的前提下，通过 `O(1) stat(transcriptPath)` + 增量尾部游标读取
//! AGY / 通用会话 `transcript.jsonl`，精准感知当前上下文占用比例：
//! - `< 50%`: `Normal`（标准预算）
//! - `50% ~ 74%`: `Compact`（大文件切片/命令蒸馏/骨架导览缩减至 65%~70%，防重读窗口扩至 1.5x）
//! - `>= 75%`: `Emergency`（紧急紧凑缩减至 40%~45%，防重读窗口扩至 2.0x）
//!   内置 5% 滞回防抖、`CHECKPOINT` 立即归位、一次性升档提示，以及环境变量热覆盖。

use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::hooks::read_ledger_helpers::{meta_version, sanitize_conv_id};
use crate::hooks::token_guard::TokenGuardPolicy;

const MAX_WATERMARK_FILES: usize = 100;
const INCREMENTAL_TAIL_WINDOW_BYTES: u64 = 256 * 1024;
const HYSTERESIS_PCT: f64 = 5.0;

/// 上下文水位紧凑档位
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContextWatermarkTier {
    #[default]
    Normal,
    Compact,
    Emergency,
}

impl ContextWatermarkTier {
    /// 返回规范化英文档位标识
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
            Self::Emergency => "emergency",
        }
    }

    /// 返回中文展示标签
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Normal => "正常(Normal)",
            Self::Compact => "紧凑(Compact)",
            Self::Emergency => "紧急紧凑(Emergency)",
        }
    }
}

/// 单次 PreToolUse 评估返回的水位快照
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatermarkSnapshot {
    pub conversation_id: String,
    pub tier: ContextWatermarkTier,
    pub context_tokens: u64,
    pub context_window_tokens: u64,
    pub usage_pct: f64,
    pub checkpoint_count: u64,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct WatermarkCursorState {
    transcript_path: String,
    last_offset: u64,
    last_file_len: u64,
    last_mtime_secs: u64,
    last_mtime_nanos: u32,
    context_tokens: u64,
    checkpoint_count: u64,
    active_epoch_bytes: u64,
    source: String,
    tier: ContextWatermarkTier,
    notified_epoch: Option<u64>,
    notified_tier: ContextWatermarkTier,
}

/// 基于 `~/.agent-body/tmp/token_audit/` 的轻量 O(1) 水位存储引擎
#[derive(Debug, Clone)]
pub struct WatermarkStore {
    base_dir: PathBuf,
}

impl WatermarkStore {
    /// 构造宿主机默认目录 (`~/.agent-body/tmp/token_audit`)
    pub fn default_host() -> Self {
        let home = env::var("HOME")
            .or_else(|_| env::var("USERPROFILE"))
            .unwrap_or_else(|_| "/tmp".to_string());
        Self {
            base_dir: PathBuf::from(home)
                .join(".agent-body")
                .join("tmp")
                .join("token_audit"),
        }
    }

    /// 指定自定义目录（测试隔离用）
    pub fn with_dir<P: Into<PathBuf>>(dir: P) -> Self {
        Self {
            base_dir: dir.into(),
        }
    }

    /// 对应会话的水位状态文件路径
    pub fn state_path(&self, conversation_id: &str) -> PathBuf {
        self.base_dir
            .join(format!("{}.watermark.json", sanitize_conv_id(conversation_id)))
    }

    /// O(1) stat + 增量尾部扫描评估当前上下文水位
    pub fn evaluate(
        &self,
        conversation_id: &str,
        transcript_path: Option<&str>,
        policy: &TokenGuardPolicy,
    ) -> WatermarkSnapshot {
        let window_tokens = resolve_effective_window(policy) as u64;
        if !policy.enabled || !policy.watermark_enabled || is_watermark_env_disabled() {
            return WatermarkSnapshot {
                conversation_id: conversation_id.to_string(),
                tier: ContextWatermarkTier::Normal,
                context_tokens: 0,
                context_window_tokens: window_tokens,
                usage_pct: 0.0,
                checkpoint_count: 0,
                source: "disabled".to_string(),
                transition_hint: None,
            };
        }

        let Some(tp_raw) = transcript_path.map(str::trim).filter(|s| !s.is_empty()) else {
            return WatermarkSnapshot {
                conversation_id: conversation_id.to_string(),
                tier: ContextWatermarkTier::Normal,
                context_tokens: 0,
                context_window_tokens: window_tokens,
                usage_pct: 0.0,
                checkpoint_count: 0,
                source: "unavailable".to_string(),
                transition_hint: None,
            };
        };

        let tp = Path::new(tp_raw);
        let Ok(meta) = fs::metadata(tp) else {
            return WatermarkSnapshot {
                conversation_id: conversation_id.to_string(),
                tier: ContextWatermarkTier::Normal,
                context_tokens: 0,
                context_window_tokens: window_tokens,
                usage_pct: 0.0,
                checkpoint_count: 0,
                source: "unavailable".to_string(),
                transition_hint: None,
            };
        };

        let (mtime_secs, mtime_nanos, file_len) = meta_version(&meta);
        let conv_key = if conversation_id.trim().is_empty() {
            "default"
        } else {
            conversation_id.trim()
        };
        let state_file = self.state_path(conv_key);
        let mut state = load_cursor_state(&state_file);
        let mut state_dirty = false;
        let mut reset_by_checkpoint = false;

        let same_file = state.transcript_path == tp_raw;
        let unchanged = same_file
            && state.last_file_len == file_len
            && state.last_mtime_secs == mtime_secs
            && state.last_mtime_nanos == mtime_nanos;

        if !unchanged {
            if !same_file || file_len < state.last_offset {
                state = WatermarkCursorState {
                    transcript_path: tp_raw.to_string(),
                    ..WatermarkCursorState::default()
                };
            }
            let scan_res = scan_transcript_incremental(
                tp,
                state.last_offset,
                file_len,
                state.checkpoint_count,
                state.context_tokens,
                state.active_epoch_bytes,
                &state.source,
            );
            state.last_offset = scan_res.new_offset;
            state.last_file_len = file_len;
            state.last_mtime_secs = mtime_secs;
            state.last_mtime_nanos = mtime_nanos;
            state.checkpoint_count = scan_res.checkpoint_count;
            state.context_tokens = scan_res.context_tokens;
            state.active_epoch_bytes = scan_res.active_epoch_bytes;
            state.source = scan_res.source;
            if scan_res.saw_checkpoint {
                state.tier = ContextWatermarkTier::Normal;
                state.notified_epoch = None;
                state.notified_tier = ContextWatermarkTier::Normal;
                reset_by_checkpoint = true;
            }
            state_dirty = true;
        }

        let effective_tokens = if state.context_tokens > 0 {
            state.context_tokens
        } else if state.active_epoch_bytes > 0 {
            if state.source.is_empty() {
                state.source = "bytes_fallback".to_string();
            }
            ((state.active_epoch_bytes as f64) / 3.5).round() as u64
        } else {
            0
        };

        let source_label = if state.source.is_empty() {
            "unavailable".to_string()
        } else {
            state.source.clone()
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

        let new_tier = compute_tier_with_hysteresis(
            state.tier,
            usage_pct,
            compact_pct,
            emergency_pct,
            reset_by_checkpoint,
        );
        if new_tier != state.tier {
            state.tier = new_tier;
            state_dirty = true;
        }

        let mut transition_hint = None;
        if new_tier > ContextWatermarkTier::Normal
            && (state.notified_epoch != Some(state.checkpoint_count)
                || state.notified_tier < new_tier)
        {
            state.notified_epoch = Some(state.checkpoint_count);
            state.notified_tier = new_tier;
            state_dirty = true;

            let scaled = apply_watermark_to_policy(policy, new_tier);
            transition_hint = Some(format!(
                "[agent-body 水位档位切换: {} ({:.1}% · {}k/{}k tok)] 已自动收紧大文件切片({}L)/命令蒸馏({}L,{}B)/骨架({}B)/防重读窗({}步)；建议精简工具输出或适时 /compact。",
                new_tier.label_zh(),
                usage_pct,
                effective_tokens / 1000,
                window_tokens / 1000,
                scaled.auto_slice_lines,
                scaled.distill_max_lines,
                scaled.distill_max_bytes,
                scaled.outline_max_bytes,
                scaled.read_ledger_window_steps,
            ));
        }

        if state_dirty {
            save_cursor_state(&self.base_dir, &state_file, &state);
        }

        WatermarkSnapshot {
            conversation_id: conv_key.to_string(),
            tier: new_tier,
            context_tokens: effective_tokens,
            context_window_tokens: window_tokens,
            usage_pct: (usage_pct * 10.0).round() / 10.0,
            checkpoint_count: state.checkpoint_count,
            source: source_label,
            transition_hint,
        }
    }
}

/// 按动态水位档位纯函数缩放 `TokenGuardPolicy`
pub fn apply_watermark_to_policy(
    base: &TokenGuardPolicy,
    tier: ContextWatermarkTier,
) -> TokenGuardPolicy {
    match tier {
        ContextWatermarkTier::Normal => base.clone(),
        ContextWatermarkTier::Compact => {
            let mut out = base.clone();
            out.max_full_read_bytes = (base.max_full_read_bytes * 65 / 100).max(16_384);
            out.max_full_read_lines = (base.max_full_read_lines * 65 / 100).max(200);
            out.auto_slice_lines = (base.auto_slice_lines * 65 / 100).max(100);
            out.search_max_lines = (base.search_max_lines * 65 / 100).max(60);
            out.distill_max_lines = (base.distill_max_lines * 65 / 100).max(50);
            out.distill_max_bytes = (base.distill_max_bytes * 65 / 100).max(2560);
            out.outline_max_bytes = (base.outline_max_bytes * 70 / 100).max(600);
            out.read_ledger_window_steps = (base.read_ledger_window_steps * 150 / 100).min(200);
            out
        }
        ContextWatermarkTier::Emergency => {
            let mut out = base.clone();
            out.max_full_read_bytes = (base.max_full_read_bytes * 40 / 100).max(10_240);
            out.max_full_read_lines = (base.max_full_read_lines * 40 / 100).max(120);
            out.auto_slice_lines = (base.auto_slice_lines * 40 / 100).max(60);
            out.search_max_lines = (base.search_max_lines * 40 / 100).max(40);
            out.distill_max_lines = (base.distill_max_lines * 40 / 100).max(35);
            out.distill_max_bytes = (base.distill_max_bytes * 40 / 100).max(1536);
            out.outline_max_bytes = (base.outline_max_bytes * 45 / 100).max(400);
            out.read_ledger_window_steps = (base.read_ledger_window_steps * 200 / 100).min(300);
            out
        }
    }
}

pub(crate) fn resolve_effective_window(policy: &TokenGuardPolicy) -> usize {
    for key in ["AGENT_BODY_CONTEXT_WINDOW", "AGY_CONTEXT_WINDOW"] {
        if let Ok(raw) = env::var(key) {
            if let Ok(parsed) = raw.trim().parse::<usize>() {
                if (32_000..=10_000_000).contains(&parsed) {
                    return parsed;
                }
            }
        }
    }
    policy.context_window_tokens.clamp(32_000, 10_000_000)
}

pub(crate) fn compute_tier_with_hysteresis(
    prev_tier: ContextWatermarkTier,
    usage_pct: f64,
    compact_pct: f64,
    emergency_pct: f64,
    reset_by_checkpoint: bool,
) -> ContextWatermarkTier {
    if usage_pct >= emergency_pct {
        return ContextWatermarkTier::Emergency;
    }
    if !reset_by_checkpoint
        && prev_tier == ContextWatermarkTier::Emergency
        && usage_pct >= (emergency_pct - HYSTERESIS_PCT).max(compact_pct)
    {
        return ContextWatermarkTier::Emergency;
    }
    if usage_pct >= compact_pct {
        return ContextWatermarkTier::Compact;
    }
    if !reset_by_checkpoint
        && prev_tier >= ContextWatermarkTier::Compact
        && usage_pct >= (compact_pct - HYSTERESIS_PCT).max(0.0)
    {
        return ContextWatermarkTier::Compact;
    }
    ContextWatermarkTier::Normal
}

struct IncrementalScanOutcome {
    new_offset: u64,
    checkpoint_count: u64,
    context_tokens: u64,
    active_epoch_bytes: u64,
    source: String,
    saw_checkpoint: bool,
}

fn scan_transcript_incremental(
    tp: &Path,
    old_offset: u64,
    file_len: u64,
    mut checkpoint_count: u64,
    mut context_tokens: u64,
    mut active_epoch_bytes: u64,
    prev_source: &str,
) -> IncrementalScanOutcome {
    let mut source = if prev_source.is_empty() {
        "bytes_fallback".to_string()
    } else {
        prev_source.to_string()
    };
    let Ok(mut f) = File::open(tp) else {
        return IncrementalScanOutcome {
            new_offset: old_offset,
            checkpoint_count,
            context_tokens,
            active_epoch_bytes,
            source,
            saw_checkpoint: false,
        };
    };

    let delta = file_len.saturating_sub(old_offset);
    let (scan_start, skip_first_partial) = if delta > INCREMENTAL_TAIL_WINDOW_BYTES {
        (file_len - INCREMENTAL_TAIL_WINDOW_BYTES, true)
    } else {
        (old_offset, false)
    };
    if f.seek(SeekFrom::Start(scan_start)).is_err() {
        return IncrementalScanOutcome {
            new_offset: old_offset,
            checkpoint_count,
            context_tokens,
            active_epoch_bytes,
            source,
            saw_checkpoint: false,
        };
    }

    let mut reader = BufReader::new(f);
    let mut consumed = scan_start;
    let mut first = true;
    let mut saw_checkpoint = false;
    let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);

    loop {
        raw_buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut raw_buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        consumed += n as u64;
        if first && skip_first_partial {
            first = false;
            continue;
        }
        first = false;

        let line = String::from_utf8_lossy(&raw_buf);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        active_epoch_bytes = active_epoch_bytes.saturating_add(n as u64);

        let maybe_checkpoint = trimmed.contains("\"CHECKPOINT\"");
        let maybe_tokens =
            trimmed.contains("\"input_tokens\"") || trimmed.contains("\"usage\"");
        if !maybe_checkpoint && !maybe_tokens {
            continue;
        }

        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let event_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if event_type == "CHECKPOINT" {
            checkpoint_count = checkpoint_count.saturating_add(1);
            context_tokens = 0;
            active_epoch_bytes = 0;
            saw_checkpoint = true;
            continue;
        }
        if let Some(tok) = extract_context_tokens(&v) {
            context_tokens = tok;
            source = "exact_usage".to_string();
        }
    }

    IncrementalScanOutcome {
        new_offset: consumed.min(file_len),
        checkpoint_count,
        context_tokens,
        active_epoch_bytes,
        source,
        saw_checkpoint,
    }
}

pub(crate) fn extract_context_tokens(v: &Value) -> Option<u64> {
    if let Some(inp) = v.get("input_tokens").and_then(|x| x.as_u64()) {
        let cache = v
            .get("cache_read_tokens")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let total = inp.saturating_add(cache);
        if total > 0 {
            return Some(total);
        }
    }
    let usage = v
        .get("message")
        .and_then(|m| m.get("usage"))
        .or_else(|| v.get("usage"));
    if let Some(u) = usage {
        let inp = u.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        let cr = u
            .get("cache_read_input_tokens")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let cc = u
            .get("cache_creation_input_tokens")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let total = inp.saturating_add(cr).saturating_add(cc);
        if total > 0 {
            return Some(total);
        }
    }
    None
}

fn is_watermark_env_disabled() -> bool {
    for key in [
        "AGENT_BODY_WATERMARK",
        "AGENT_BODY_TOKEN_GUARD",
        "AGY_TOKEN_OPTIMIZER",
    ] {
        if let Ok(val) = env::var(key) {
            let norm = val.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "0" | "off" | "false" | "no") {
                return true;
            }
        }
    }
    false
}

fn load_cursor_state(path: &Path) -> WatermarkCursorState {
    let Ok(raw) = fs::read_to_string(path) else {
        return WatermarkCursorState::default();
    };
    serde_json::from_str::<WatermarkCursorState>(&raw).unwrap_or_default()
}

fn save_cursor_state(base_dir: &Path, state_file: &Path, state: &WatermarkCursorState) {
    if let Err(e) = fs::create_dir_all(base_dir) {
        eprintln!("[Watermark][WARN] 创建水位缓存目录失败 ({:?}): {}", base_dir, e);
        return;
    }
    if !state_file.exists() {
        prune_old_watermark_files(base_dir, MAX_WATERMARK_FILES);
    }
    let Ok(json_text) = serde_json::to_string(state) else {
        return;
    };
    let tmp_path = state_file.with_extension(format!("json.{}.tmp", std::process::id()));
    if let Err(e) = fs::write(&tmp_path, json_text) {
        eprintln!("[Watermark][WARN] 写入水位临时文件失败 ({:?}): {}", tmp_path, e);
        return;
    }
    if let Err(e) = fs::rename(&tmp_path, state_file) {
        eprintln!(
            "[Watermark][WARN] 原子替换水位状态失败 ({:?} -> {:?}): {}",
            tmp_path, state_file, e
        );
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!("[Watermark][WARN] 清理临时文件失败 ({:?}): {}", tmp_path, rm_err);
        }
    }
}

fn prune_old_watermark_files(dir: &Path, keep_max: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|res| res.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".watermark.json"))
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
            eprintln!("[Watermark][WARN] 淘汰旧水位缓存失败 ({:?}): {}", path, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_apply_watermark_to_policy_scales_all_budgets() {
        let base = TokenGuardPolicy::default();

        let normal = apply_watermark_to_policy(&base, ContextWatermarkTier::Normal);
        assert_eq!(normal.auto_slice_lines, 250);
        assert_eq!(normal.distill_max_lines, 160);
        assert_eq!(normal.distill_max_bytes, 12_288);
        assert_eq!(normal.outline_max_bytes, 1400);
        assert_eq!(normal.read_ledger_window_steps, 40);

        let compact = apply_watermark_to_policy(&base, ContextWatermarkTier::Compact);
        assert_eq!(compact.auto_slice_lines, 162);
        assert_eq!(compact.distill_max_lines, 104);
        assert_eq!(compact.distill_max_bytes, 7987);
        assert_eq!(compact.outline_max_bytes, 980);
        assert_eq!(compact.read_ledger_window_steps, 60);

        let emergency = apply_watermark_to_policy(&base, ContextWatermarkTier::Emergency);
        assert_eq!(emergency.auto_slice_lines, 100);
        assert_eq!(emergency.distill_max_lines, 64);
        assert_eq!(emergency.distill_max_bytes, 4915);
        assert_eq!(emergency.outline_max_bytes, 630);
        assert_eq!(emergency.read_ledger_window_steps, 80);
    }

    #[test]
    fn test_watermark_transitions_hysteresis_checkpoint_reset_and_single_hint() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let store = WatermarkStore::with_dir(tmp.path().join("wm"));
        let tp = tmp.path().join("transcript.jsonl");
        let policy = TokenGuardPolicy::default(); // 1_000_000 window, 50% / 75%

        // 1. 20% -> Normal，无提示
        fs::write(
            &tp,
            "{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":50000,\"cache_read_tokens\":150000}\n",
        )
        .expect("write 20%");
        let s1 = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s1.tier, ContextWatermarkTier::Normal);
        assert_eq!(s1.context_tokens, 200_000);
        assert_eq!(s1.source, "exact_usage");
        assert!(s1.transition_hint.is_none());

        // 2. 文件未变更，命中 O(1) 缓存保持 Normal
        let s1_cached = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s1_cached.tier, ContextWatermarkTier::Normal);
        assert_eq!(s1_cached.context_tokens, 200_000);

        // 3. 追加到 55% -> 升至 Compact，产生 1 条升档提示
        let mut f = fs::OpenOptions::new().append(true).open(&tp).expect("open");
        writeln!(
            f,
            "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":100000,\"cache_read_tokens\":450000}}"
        )
        .expect("append 55%");
        let s2 = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s2.tier, ContextWatermarkTier::Compact);
        assert!(s2.transition_hint.as_deref().unwrap_or("").contains("Compact"));

        // 4. 同 epoch 降到 47%（位于 50%-5% 滞回区间内）-> 保持 Compact，不重复提示
        writeln!(
            f,
            "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":20000,\"cache_read_tokens\":450000}}"
        )
        .expect("append 47%");
        let s3 = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s3.tier, ContextWatermarkTier::Compact);
        assert!(s3.transition_hint.is_none(), "同一 epoch 不应重复发送升档提示");

        // 5. 追加到 80% -> 升至 Emergency，再发 1 条升档提示
        writeln!(
            f,
            "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":50000,\"cache_read_tokens\":750000}}"
        )
        .expect("append 80%");
        let s4 = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s4.tier, ContextWatermarkTier::Emergency);
        assert!(s4.transition_hint.as_deref().unwrap_or("").contains("Emergency"));

        // 6. CHECKPOINT 即使附带压缩前 input_tokens=321335，也必须清零并立即归位 Normal
        writeln!(
            f,
            "{{\"type\":\"CHECKPOINT\",\"input_tokens\":321335,\"cache_read_tokens\":0}}"
        )
        .expect("append checkpoint");
        let s5 = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s5.tier, ContextWatermarkTier::Normal);
        assert_eq!(s5.checkpoint_count, 1);
        assert_eq!(s5.context_tokens, 0);
        assert!(s5.transition_hint.is_none());

        // 7. 新 epoch 再次升至 55% -> 可再次发送 1 次升档提示
        writeln!(
            f,
            "{{\"type\":\"PLANNER_RESPONSE\",\"input_tokens\":50000,\"cache_read_tokens\":500000}}"
        )
        .expect("append epoch1 55%");
        let s6 = store.evaluate("conv-wm-1", tp.to_str(), &policy);
        assert_eq!(s6.tier, ContextWatermarkTier::Compact);
        assert_eq!(s6.checkpoint_count, 1);
        assert!(s6.transition_hint.is_some());
    }

    #[test]
    fn test_watermark_bytes_fallback_when_no_usage_fields() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let store = WatermarkStore::with_dir(tmp.path().join("wm"));
        let tp = tmp.path().join("generic.jsonl");
        let policy = TokenGuardPolicy {
            context_window_tokens: 40_000,
            ..TokenGuardPolicy::default()
        };

        // 写入 ~80KB 裸文本 JSONL（无 input_tokens），~80KB / 3.5 ≈ 23.4k tokens (>50% of 40k)
        let big_line = format!("{{\"type\":\"GENERIC\",\"content\":\"{}\"}}\n", "x".repeat(82_000));
        fs::write(&tp, big_line).expect("write generic");

        let snap = store.evaluate("conv-fallback", tp.to_str(), &policy);
        assert_eq!(snap.source, "bytes_fallback");
        assert_eq!(snap.tier, ContextWatermarkTier::Compact);
        assert!(snap.context_tokens > 20_000);
    }
}
