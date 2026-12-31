//! 会话循环熔断器 (`loop_breaker` · Runtime Guardrails Stage 2A)
//!
//! 零新 SQLite 表 / 零新 SPI / 零新顶层 MCP 工具：
//! 状态原子落盘于 `cfg.effective_temp_dir()/loop_breaker/`（与 `src/env/gc.rs` 对齐）。
//! - 同一规范化命令指纹连续失败达阈值（默认 3）→ 返回 `ask`（前缀 `[agent-body 循环熔断]`）
//! - 同一文件短窗重复编辑或 A→B→A→B 震荡达阈值（默认 4）→ 返回 `ask`（前缀 `[agent-body 循环熔断]`）
//! - 命令成功重置对应命令失败计数；验证命令成功同时重置文件震荡计数。

use std::collections::BTreeMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::benchmark::provenance::sha256_hex;
use crate::config::Config;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::session_taint::{current_client_label, load_json_live, remove_session_json, save_json_atomic};
use crate::hooks::telemetry_sink::record_feature_event_best_effort;
use crate::scanner::metadata::SecretRedactor;

pub const DEFAULT_CMD_FAIL_THRESHOLD: u32 = 3;
pub const DEFAULT_FILE_OSC_THRESHOLD: u32 = 4;
pub const DEFAULT_WINDOW_SECS: i64 = 600;
pub const LOOP_BREAKER_TTL_SECS: i64 = 7200;
pub const LOOP_BREAKER_PREFIX: &str = "[agent-body 循环熔断]";
const SUBDIR: &str = "loop_breaker";
const MAX_PREVIEW_BYTES: usize = 120;
const MAX_FILE_EDITS_HISTORY: usize = 64;
const MAX_CMD_ENTRIES: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoopBreakerConfig {
    pub enabled: bool,
    pub cmd_fail_threshold: u32,
    pub file_osc_threshold: u32,
    pub window_secs: i64,
}

impl Default for LoopBreakerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cmd_fail_threshold: DEFAULT_CMD_FAIL_THRESHOLD,
            file_osc_threshold: DEFAULT_FILE_OSC_THRESHOLD,
            window_secs: DEFAULT_WINDOW_SECS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopBreakerKind {
    CommandFailureLoop,
    FileEditOscillation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoopBreakerDecision {
    pub decision: String,
    pub kind: LoopBreakerKind,
    pub count: u32,
    pub threshold: u32,
    pub fingerprint: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandFailureEntry {
    pub preview: String,
    pub count: u32,
    pub first_failed_epoch: i64,
    pub last_failed_epoch: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEditEntry {
    pub path: String,
    pub edited_at_epoch: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionLoopState {
    pub session_id: String,
    pub updated_at_epoch: i64,
    pub command_failures: BTreeMap<String, CommandFailureEntry>,
    pub file_edits: Vec<FileEditEntry>,
    pub active_file_oscillations: BTreeMap<String, u32>,
}

fn load_state(cfg: &Config, sid: &str, now: i64) -> Option<SessionLoopState> {
    load_json_live(cfg, SUBDIR, sid, LOOP_BREAKER_TTL_SECS, now, |s: &SessionLoopState| s.updated_at_epoch)
}

fn save_state(cfg: &Config, state: &SessionLoopState) {
    save_json_atomic(cfg, SUBDIR, &state.session_id, state, "LoopBreaker");
}

/// 生成规范化命令指纹（折叠空白并取 SHA-256 前 16 位十六进制）。
pub fn normalize_command_fingerprint(cmd: &str) -> String {
    let normalized = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
    sha256_hex(&normalized).chars().take(16).collect()
}

fn normalize_file_path(path: &str) -> String {
    let trimmed = path.trim().replace('\\', "/");
    trimmed.strip_prefix("./").unwrap_or(&trimmed).to_string()
}

fn safe_cmd_preview(cmd: &str) -> String {
    let collapsed = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8_bytes(&SecretRedactor::redact(&collapsed), MAX_PREVIEW_BYTES)
}

fn is_shell_tool(tool_name: &str) -> bool {
    matches!(tool_name.trim().to_ascii_lowercase().as_str(), "run_command" | "bash" | "shell" | "exec" | "execute_command")
}

fn is_write_tool(tool_name: &str) -> bool {
    matches!(
        tool_name.trim().to_ascii_lowercase().as_str(),
        "write_file" | "edit_file" | "replace_file_content" | "multi_replace_file_content" | "apply_patch" | "edit" | "write"
    )
}

const MAX_DECISION_REASON_BYTES: usize = 179;

fn build_cmd_decision(fp: &str, preview: &str, count: u32, threshold: u32) -> LoopBreakerDecision {
    let preview = truncate_utf8_bytes(preview.trim(), 40);
    let reason = truncate_utf8_bytes(
        &format!(
            "{LOOP_BREAKER_PREFIX} `{preview}` 连败 {count}/{threshold}，停止重复，先换策略/参数。"
        ),
        MAX_DECISION_REASON_BYTES,
    );
    LoopBreakerDecision {
        decision: "ask".to_string(),
        kind: LoopBreakerKind::CommandFailureLoop,
        count,
        threshold,
        fingerprint: fp.to_string(),
        reason,
    }
}

fn build_file_decision(norm_path: &str, count: u32, threshold: u32, osc_label: Option<&str>) -> LoopBreakerDecision {
    let path_short = truncate_utf8_bytes(norm_path.trim(), 48);
    let detail = match osc_label {
        Some(pair) => {
            let pair_short = truncate_utf8_bytes(pair.trim(), 48);
            format!("往返震荡 {pair_short} ({count}/{threshold})")
        }
        None => format!("重复编辑 ({count}/{threshold})"),
    };
    let reason = truncate_utf8_bytes(
        &format!("{LOOP_BREAKER_PREFIX} `{path_short}` {detail}，停止重复，切换策略或先验证。"),
        MAX_DECISION_REASON_BYTES,
    );
    LoopBreakerDecision {
        decision: "ask".to_string(),
        kind: LoopBreakerKind::FileEditOscillation,
        count,
        threshold,
        fingerprint: sha256_hex(norm_path).chars().take(16).collect(),
        reason,
    }
}

/// 检测末尾是否出现 A→B→A→B 双文件往返震荡，返回 (长度, 标签)。
fn detect_aba_alternation(edits: &[FileEditEntry]) -> Option<(u32, String)> {
    let n = edits.len();
    if n < 3 { return None; }
    let (a, b) = (&edits[n - 1].path, &edits[n - 2].path);
    if a == b { return None; }
    let (mut len, mut idx) = (2u32, n - 2);
    while idx > 0 {
        let expected = if (n - idx).is_multiple_of(2) { a } else { b };
        if &edits[idx - 1].path == expected { len += 1; idx -= 1; } else { break; }
    }
    (len >= 3).then(|| (len, format!("`{b}` ↔ `{a}`")))
}

fn prune_cmd_map(map: &mut BTreeMap<String, CommandFailureEntry>, now: i64, window_secs: i64) {
    map.retain(|_, v| now.saturating_sub(v.last_failed_epoch) <= window_secs);
    while map.len() > MAX_CMD_ENTRIES {
        let Some(k) = map.iter().min_by_key(|(_, v)| v.last_failed_epoch).map(|(k, _)| k.clone()) else { break; };
        map.remove(&k);
    }
}

/// 记录命令执行结果；连续失败达阈值时返回 `ask` 决策，成功或验证通过时重置对应计数。
pub fn record_command_outcome(
    cfg: &Config, lb_cfg: &LoopBreakerConfig, session_id: &str,
    cmd: &str, succeeded: bool, is_verify_command: bool,
) -> Option<LoopBreakerDecision> {
    if !lb_cfg.enabled || session_id.trim().is_empty() || cmd.trim().is_empty() { return None; }
    let (now, window, threshold) = (Utc::now().timestamp(), lb_cfg.window_secs.max(1), lb_cfg.cmd_fail_threshold.max(1));
    let fp = normalize_command_fingerprint(cmd);
    let mut state = load_state(cfg, session_id, now).unwrap_or_else(|| SessionLoopState {
        session_id: session_id.trim().to_string(), updated_at_epoch: now, ..Default::default()
    });
    prune_cmd_map(&mut state.command_failures, now, window);
    if succeeded {
        let cleared_cmd = state.command_failures.remove(&fp).is_some();
        let cleared_files = is_verify_command && (!state.file_edits.is_empty() || !state.active_file_oscillations.is_empty());
        if cleared_files {
            state.file_edits.clear();
            state.active_file_oscillations.clear();
        }
        if cleared_cmd || cleared_files {
            state.updated_at_epoch = now;
            save_state(cfg, &state);
            record_feature_event_best_effort(
                "loop_breaker", &current_client_label(), "run_command", "command_reset", "ok",
                &format!("fp={fp} verify_reset={cleared_files}"),
            );
        }
        return None;
    }
    let preview = safe_cmd_preview(cmd);
    let entry = state.command_failures.entry(fp.clone()).or_insert_with(|| CommandFailureEntry {
        preview: preview.clone(), count: 0, first_failed_epoch: now, last_failed_epoch: now,
    });
    entry.preview = preview.clone();
    entry.count = entry.count.saturating_add(1);
    entry.last_failed_epoch = now;
    let count = entry.count;
    state.updated_at_epoch = now;
    save_state(cfg, &state);
    if count >= threshold {
        record_feature_event_best_effort(
            "loop_breaker", &current_client_label(), "run_command", "command_loop_ask", "ask",
            &format!("fp={fp} count={count}/{threshold}"),
        );
        return Some(build_cmd_decision(&fp, &preview, count, threshold));
    }
    None
}

/// 记录一次文件编辑；当短窗重复编辑或 A→B→A→B 震荡达阈值时返回 `ask` 决策。
pub fn record_file_edit(
    cfg: &Config, lb_cfg: &LoopBreakerConfig, session_id: &str, file_path: &str,
) -> Option<LoopBreakerDecision> {
    if !lb_cfg.enabled || session_id.trim().is_empty() || file_path.trim().is_empty() { return None; }
    let base = std::path::Path::new(file_path.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        base.as_str(),
        "checkpoint.md"
            | "progress.md"
            | "status.md"
            | "todo.md"
            | "tasks.md"
            | "task.md"
            | "changelog.md"
            | "scratchpad.md"
            | "journal.md"
    ) {
        return None;
    }
    let (now, window, threshold) = (Utc::now().timestamp(), lb_cfg.window_secs.max(1), lb_cfg.file_osc_threshold.max(1));
    let norm = normalize_file_path(file_path);
    let mut state = load_state(cfg, session_id, now).unwrap_or_else(|| SessionLoopState {
        session_id: session_id.trim().to_string(), updated_at_epoch: now, ..Default::default()
    });
    state.file_edits.retain(|e| now.saturating_sub(e.edited_at_epoch) <= window);
    state.file_edits.push(FileEditEntry { path: norm.clone(), edited_at_epoch: now });
    if state.file_edits.len() > MAX_FILE_EDITS_HISTORY {
        let drop_n = state.file_edits.len() - MAX_FILE_EDITS_HISTORY;
        state.file_edits.drain(0..drop_n);
    }
    let same_count = state.file_edits.iter().filter(|e| e.path == norm).count() as u32;
    let aba = detect_aba_alternation(&state.file_edits);
    let (hit, eff_count, osc_label) = match aba {
        Some((len, ref label)) if len >= threshold => (true, len, Some(label.as_str())),
        _ if same_count >= threshold => (true, same_count, None),
        _ => (false, same_count, None),
    };
    if hit { state.active_file_oscillations.insert(norm.clone(), eff_count); }
    state.updated_at_epoch = now;
    save_state(cfg, &state);
    if hit {
        record_feature_event_best_effort(
            "loop_breaker", &current_client_label(), "edit_file", "file_oscillation_ask", "ask",
            &format!("path={} count={eff_count}/{threshold}", truncate_utf8_bytes(&norm, 80)),
        );
        return Some(build_file_decision(&norm, eff_count, threshold, osc_label));
    }
    None
}

/// 在 `PreToolUse` 阶段只读检查是否已命中循环熔断阈值。
pub fn check_pre_tool(
    cfg: &Config, lb_cfg: &LoopBreakerConfig, session_id: &str,
    tool_name: &str, command: Option<&str>, file_path: Option<&str>,
) -> Option<LoopBreakerDecision> {
    if !lb_cfg.enabled || session_id.trim().is_empty() { return None; }
    let (now, window) = (Utc::now().timestamp(), lb_cfg.window_secs.max(1));
    let state = load_state(cfg, session_id, now)?;
    if let Some(cmd) = command.map(str::trim).filter(|s| !s.is_empty()) {
        if is_shell_tool(tool_name) {
            let fp = normalize_command_fingerprint(cmd);
            let threshold = lb_cfg.cmd_fail_threshold.max(1);
            if let Some(entry) = state.command_failures.get(&fp) {
                if now.saturating_sub(entry.last_failed_epoch) <= window && entry.count >= threshold {
                    record_feature_event_best_effort(
                        "loop_breaker", &current_client_label(), tool_name, "pre_tool_command_ask", "ask",
                        &format!("fp={fp} count={}/{threshold}", entry.count),
                    );
                    return Some(build_cmd_decision(&fp, &entry.preview, entry.count, threshold));
                }
            }
        }
    }
    if let Some(path) = file_path.map(str::trim).filter(|s| !s.is_empty()) {
        if is_write_tool(tool_name) {
            let norm = normalize_file_path(path);
            let threshold = lb_cfg.file_osc_threshold.max(1);
            if let Some(&count) = state.active_file_oscillations.get(&norm) {
                if count >= threshold {
                    record_feature_event_best_effort(
                        "loop_breaker", &current_client_label(), tool_name, "pre_tool_file_ask", "ask",
                        &format!("path={} count={count}/{threshold}", truncate_utf8_bytes(&norm, 80)),
                    );
                    return Some(build_file_decision(&norm, count, threshold, None));
                }
            }
        }
    }
    None
}

/// 只读查看会话当前循环熔断状态。
pub fn inspect_loop_state(cfg: &Config, session_id: &str) -> Option<SessionLoopState> {
    load_state(cfg, session_id, Utc::now().timestamp())
}

/// 清理指定会话的循环熔断状态文件，返回是否删除了既有文件。
pub fn reset_session_loop_state(cfg: &Config, session_id: &str) -> bool {
    remove_session_json(cfg, SUBDIR, session_id, "LoopBreaker")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn test_cfg(tmp: &TempDir) -> Config {
        let mut cfg = Config::default();
        cfg.workspace.temp_dir = tmp.path().join("tmp");
        cfg
    }

    #[test]
    fn command_failure_loop_triggers_and_resets_on_success() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let lb = LoopBreakerConfig::default();
        assert!(record_command_outcome(&cfg, &lb, "s1", "cargo   test --lib", false, true).is_none());
        assert!(record_command_outcome(&cfg, &lb, "s1", "cargo test --lib", false, true).is_none());
        let d = record_command_outcome(&cfg, &lb, "s1", "cargo test   --lib", false, true)
            .expect("3rd failure must trip breaker");
        assert_eq!(d.decision, "ask");
        assert_eq!(d.kind, LoopBreakerKind::CommandFailureLoop);
        assert!(d.reason.starts_with(LOOP_BREAKER_PREFIX));
        let pre = check_pre_tool(&cfg, &lb, "s1", "run_command", Some("cargo test --lib"), None)
            .expect("pre_tool should surface active breaker");
        assert!(pre.reason.starts_with(LOOP_BREAKER_PREFIX));
        assert!(record_command_outcome(&cfg, &lb, "s1", "cargo test --lib", true, true).is_none());
        assert!(check_pre_tool(&cfg, &lb, "s1", "run_command", Some("cargo test --lib"), None).is_none());
    }

    #[test]
    fn file_edit_repeat_and_aba_oscillation_trigger_and_verify_resets() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let lb = LoopBreakerConfig::default();
        for _ in 0..3 { assert!(record_file_edit(&cfg, &lb, "s2", "./src/lib.rs").is_none()); }
        let d = record_file_edit(&cfg, &lb, "s2", "src/lib.rs").expect("4th edit trips");
        assert_eq!(d.kind, LoopBreakerKind::FileEditOscillation);
        assert!(d.reason.starts_with(LOOP_BREAKER_PREFIX));
        assert!(check_pre_tool(&cfg, &lb, "s2", "edit_file", None, Some("src/lib.rs")).is_some());
        assert!(record_command_outcome(&cfg, &lb, "s2", "cargo check", true, true).is_none());
        assert!(check_pre_tool(&cfg, &lb, "s2", "edit_file", None, Some("src/lib.rs")).is_none());
        assert!(record_file_edit(&cfg, &lb, "s3", "src/a.rs").is_none());
        assert!(record_file_edit(&cfg, &lb, "s3", "src/b.rs").is_none());
        assert!(record_file_edit(&cfg, &lb, "s3", "src/a.rs").is_none());
        let aba = record_file_edit(&cfg, &lb, "s3", "src/b.rs").expect("ABAB oscillation trips");
        assert!(aba.reason.starts_with(LOOP_BREAKER_PREFIX));
        assert!(aba.reason.contains("往返震荡"));
    }

    #[test]
    fn distinct_files_and_disabled_mode_do_not_trigger() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let lb = LoopBreakerConfig::default();
        for f in ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"] {
            assert!(record_file_edit(&cfg, &lb, "s4", f).is_none());
        }
        let off = LoopBreakerConfig { enabled: false, ..Default::default() };
        for _ in 0..5 {
            assert!(record_command_outcome(&cfg, &off, "s5", "false", false, false).is_none());
        }
    }

    #[test]
    fn checkpoint_markdown_is_exempt_from_edit_oscillation() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let lb = LoopBreakerConfig::default();
        for _ in 0..6 {
            assert!(
                record_file_edit(&cfg, &lb, "s6", "docs/checkpoint.md").is_none(),
                "checkpoint.md should be exempt from edit oscillation breaker"
            );
        }
        for _ in 0..3 {
            assert!(record_file_edit(&cfg, &lb, "s7", "src/lib.rs").is_none());
        }
        assert!(
            record_file_edit(&cfg, &lb, "s7", "src/lib.rs").is_some(),
            "4th edit to src/lib.rs must still trip loop breaker"
        );
    }

    #[test]
    fn decision_reasons_stay_under_180_bytes() {
        let long_cmd = "cargo test --workspace --all-targets --nocapture ".repeat(6);
        let cmd_d = build_cmd_decision("fp1234", &long_cmd, 3, 3);
        assert!(cmd_d.reason.len() < 180, "cmd reason too long: {} B", cmd_d.reason.len());
        assert!(cmd_d.reason.starts_with(LOOP_BREAKER_PREFIX));

        let long_path = format!("src/{}/very_long_file_name.rs", "nested_dir/".repeat(12));
        let file_d = build_file_decision(&long_path, 4, 4, Some("`a.rs` ↔ `b.rs`"));
        assert!(file_d.reason.len() < 180, "file reason too long: {} B", file_d.reason.len());
        assert!(file_d.reason.starts_with(LOOP_BREAKER_PREFIX));
        assert!(file_d.reason.contains("往返震荡"));
    }
}
