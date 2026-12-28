//! 会话验证门禁 (`verify_gate` · Runtime Guardrails Stage 2A)
//!
//! 零新 SQLite 表 / 零新 SPI / 零新顶层 MCP 工具：
//! 状态原子落盘于 `cfg.effective_temp_dir()/verify_gate/`（与 `src/env/gc.rs` 对齐）。
//! - 跟踪会话内代码文件编辑（dirty set）
//! - 验证/测试/构建命令成功执行时清零 dirty set
//! - Stop 阶段若存在未验证的脏文件：`Off` 放行无输出 / `Warn` 放行并提示 / `Strict` 拦截（前缀 `[agent-body 验证门禁]`）

use std::collections::BTreeSet;
use std::path::Path;
use std::str::FromStr;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::Config;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::session_taint::{current_client_label, load_json_live, remove_session_json, save_json_atomic};
use crate::hooks::telemetry_sink::record_feature_event_best_effort;
use crate::scanner::metadata::SecretRedactor;

pub const VERIFY_GATE_TTL_SECS: i64 = 7200;
pub const VERIFY_GATE_PREFIX: &str = "[agent-body 验证门禁]";
const SUBDIR: &str = "verify_gate";
const MAX_DIRTY_FILES: usize = 128;
const MAX_DISPLAY_FILES: usize = 8;
const MAX_CMD_BYTES: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VerifyGateMode {
    Off,
    #[default]
    Warn,
    Strict,
}

impl VerifyGateMode {
    /// 大小写不敏感宽松解析；未知值回落至默认 `Warn`。
    pub fn parse_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "disabled" | "none" | "false" | "0" => Self::Off,
            "strict" | "block" | "deny" | "enforce" => Self::Strict,
            _ => Self::Warn,
        }
    }

    /// 大小写不敏感严格解析。
    pub fn parse_strict(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "warn" => Some(Self::Warn),
            "strict" => Some(Self::Strict),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self { Self::Off => "off", Self::Warn => "warn", Self::Strict => "strict" }
    }
}

impl FromStr for VerifyGateMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_strict(s).ok_or_else(|| format!("invalid VerifyGateMode: {s}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerifyGateAction {
    Allow,
    Warn,
    Block,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifyGateDecision {
    pub action: VerifyGateAction,
    pub mode: VerifyGateMode,
    pub dirty_files: Vec<String>,
    pub message: Option<String>,
}

impl VerifyGateDecision {
    /// 转换为 Hook Stop 阶段标准 JSON 决策；放行无提示时返回 `None`。
    pub fn to_hook_decision(&self) -> Option<Value> {
        let msg = self.message.as_deref()?;
        match self.action {
            VerifyGateAction::Allow => None,
            VerifyGateAction::Warn => Some(json!({ "decision": "allow", "reason": msg, "systemMessage": msg })),
            VerifyGateAction::Block => Some(json!({ "decision": "block", "reason": msg })),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionVerifyState {
    pub session_id: String,
    pub updated_at_epoch: i64,
    pub dirty_files: BTreeSet<String>,
    pub last_verified_command: Option<String>,
    pub last_verified_at_epoch: Option<i64>,
}

fn load_state(cfg: &Config, sid: &str, now: i64) -> Option<SessionVerifyState> {
    load_json_live(cfg, SUBDIR, sid, VERIFY_GATE_TTL_SECS, now, |s: &SessionVerifyState| s.updated_at_epoch)
}

fn save_state(cfg: &Config, state: &SessionVerifyState) {
    save_json_atomic(cfg, SUBDIR, &state.session_id, state, "VerifyGate");
}

fn normalize_path(path: &str) -> String {
    let trimmed = path.trim().replace('\\', "/");
    trimmed.strip_prefix("./").unwrap_or(&trimmed).to_string()
}

/// 判断路径是否属于需要验证的代码文件（排除文档、图片、临时目录等）。
pub fn is_code_file_path(path: &str) -> bool {
    let norm = normalize_path(path).to_ascii_lowercase();
    if norm.is_empty() || norm.starts_with("/tmp/") || norm.starts_with("/var/tmp/") {
        return false;
    }
    let ext = Path::new(&norm).extension().and_then(|s| s.to_str()).unwrap_or("");
    matches!(
        ext,
        "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "go" | "java" | "kt"
            | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "rb" | "php" | "swift" | "scala"
            | "sql" | "sh" | "bash" | "zsh" | "toml" | "yaml" | "yml" | "json"
            | "vue" | "svelte" | "css" | "scss" | "html"
    )
}

fn strip_leading_prefixes<'a, 'b>(tokens: &'a [&'b str]) -> &'a [&'b str] {
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        let is_env = tok.contains('=') && !tok.starts_with('-')
            && tok.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        if is_env || matches!(tok, "env" | "command" | "sudo") { i += 1; continue; }
        if tok == "timeout" { i += 2; continue; }
        break;
    }
    &tokens[i.min(tokens.len())..]
}

fn is_verify_segment(seg: &str) -> bool {
    let raw: Vec<&str> = seg.split_whitespace().collect();
    let toks = strip_leading_prefixes(&raw);
    if toks.is_empty() { return false; }
    let bin = toks[0].rsplit('/').next().unwrap_or(toks[0]).to_ascii_lowercase();
    let arg1 = toks.get(1).map(|s| s.to_ascii_lowercase());
    let arg2 = toks.get(2).map(|s| s.to_ascii_lowercase());
    match bin.as_str() {
        "cargo" => matches!(arg1.as_deref(), Some("test" | "check" | "clippy" | "build" | "nextest")),
        "pytest" | "vitest" | "jest" | "ctest" | "mypy" | "tsc" | "eslint" => true,
        "ruff" => arg1.as_deref() == Some("check"),
        "python" | "python3" => arg1.as_deref() == Some("-m") && matches!(arg2.as_deref(), Some("pytest" | "unittest" | "mypy")),
        "npm" | "pnpm" | "yarn" | "bun" => match arg1.as_deref() {
            Some("test" | "build" | "check" | "typecheck") => true,
            Some("run") => matches!(arg2.as_deref(), Some("test" | "build" | "check" | "typecheck" | "lint")),
            _ => false,
        },
        "go" => matches!(arg1.as_deref(), Some("test" | "vet" | "build")),
        "make" => matches!(arg1.as_deref(), Some("test" | "check" | "quality-gate" | "build")),
        "rustc" => toks[1..].contains(&"--test"),
        _ => false,
    }
}

/// 判断命令是否包含验证/测试/构建步骤（支持 `&&`、`;`、`||` 复合命令）。
pub fn is_verification_command(cmd: &str) -> bool {
    cmd.split([';', '\n'])
        .flat_map(|s| s.split("&&"))
        .flat_map(|s| s.split("||"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(is_verify_segment)
}

/// 记录一次代码文件编辑到会话 dirty set；非代码文件或 `Off` 模式忽略。
pub fn record_code_edit(cfg: &Config, mode: VerifyGateMode, session_id: &str, file_path: &str) -> bool {
    if mode == VerifyGateMode::Off || session_id.trim().is_empty() || !is_code_file_path(file_path) {
        return false;
    }
    let now = Utc::now().timestamp();
    let norm = normalize_path(file_path);
    let mut state = load_state(cfg, session_id, now).unwrap_or_else(|| SessionVerifyState {
        session_id: session_id.trim().to_string(), updated_at_epoch: now, ..Default::default()
    });
    if state.dirty_files.len() >= MAX_DIRTY_FILES && !state.dirty_files.contains(&norm) { return false; }
    let inserted = state.dirty_files.insert(norm);
    state.updated_at_epoch = now;
    if inserted { save_state(cfg, &state); }
    inserted
}

/// 记录命令执行结果；若为验证命令且执行成功，清零 dirty set 并返回清除的文件数。
pub fn record_command_result(
    cfg: &Config, mode: VerifyGateMode, session_id: &str, cmd: &str, succeeded: bool,
) -> usize {
    if mode == VerifyGateMode::Off || !succeeded || session_id.trim().is_empty() || !is_verification_command(cmd) {
        return 0;
    }
    let now = Utc::now().timestamp();
    let mut state = load_state(cfg, session_id, now).unwrap_or_else(|| SessionVerifyState {
        session_id: session_id.trim().to_string(), updated_at_epoch: now, ..Default::default()
    });
    let cleared = state.dirty_files.len();
    state.dirty_files.clear();
    let clean_cmd = truncate_utf8_bytes(&SecretRedactor::redact(cmd.trim()), MAX_CMD_BYTES);
    state.last_verified_command = Some(clean_cmd.clone());
    state.last_verified_at_epoch = Some(now);
    state.updated_at_epoch = now;
    save_state(cfg, &state);
    record_feature_event_best_effort(
        "verify_gate", &current_client_label(), "run_command", "verified_clear", "verified",
        &format!("cleared={cleared} cmd={clean_cmd}"),
    );
    cleared
}

fn format_dirty_message(files: &[String], mode: VerifyGateMode) -> String {
    let preview: Vec<&str> = files.iter().take(MAX_DISPLAY_FILES).map(String::as_str).collect();
    let suffix = if files.len() > MAX_DISPLAY_FILES { format!(" 等 {} 个文件", files.len()) } else { String::new() };
    let tail = match mode {
        VerifyGateMode::Strict => "已拦截结束，请先运行测试/构建命令验证后再收口。",
        VerifyGateMode::Warn => "建议在结束前运行相关测试或构建命令确认无回归。",
        VerifyGateMode::Off => "",
    };
    format!("{VERIFY_GATE_PREFIX} 检测到未验证的代码改动（{}{suffix}）；{tail}", preview.join(", "))
}

/// 判断命令是否为 `git commit` 或 `git push`（用于 pre-tool 阶段触发验证门禁）。
pub fn is_commit_or_push_command(cmd: &str) -> bool {
    for seg in cmd.split([';', '\n', '|', '&']) {
        let mut tokens = seg.split_whitespace().peekable();
        while let Some(tok) = tokens.peek() {
            if tok.contains('=') && !tok.starts_with('-') {
                tokens.next();
            } else {
                break;
            }
        }
        let Some(bin) = tokens.next() else {
            continue;
        };
        let bin_name = bin.rsplit('/').next().unwrap_or(bin);
        if bin_name != "git" {
            continue;
        }
        while let Some(arg) = tokens.next() {
            if arg == "-C" || arg == "-c" || arg == "--git-dir" || arg == "--work-tree" {
                tokens.next();
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
            if matches!(arg, "commit" | "push") {
                return true;
            }
            break;
        }
    }
    false
}

/// 在 `git commit` / `git push` 的 `PreToolUse` 阶段评估是否允许继续。
pub fn evaluate_pre_commit_or_push(
    cfg: &Config,
    mode: VerifyGateMode,
    session_id: &str,
    cmd: &str,
) -> VerifyGateDecision {
    let allow = || VerifyGateDecision {
        action: VerifyGateAction::Allow,
        mode,
        dirty_files: Vec::new(),
        message: None,
    };
    if mode == VerifyGateMode::Off
        || session_id.trim().is_empty()
        || !is_commit_or_push_command(cmd)
    {
        return allow();
    }
    let Some(state) = load_state(cfg, session_id, Utc::now().timestamp()) else {
        return allow();
    };
    if state.dirty_files.is_empty() {
        return allow();
    }
    let files: Vec<String> = state.dirty_files.into_iter().collect();
    let msg = format_dirty_message(&files, mode);
    let (action, action_kind, outcome) = match mode {
        VerifyGateMode::Strict => (VerifyGateAction::Block, "commit_block", "blocked"),
        VerifyGateMode::Warn => (VerifyGateAction::Warn, "commit_warn", "warn"),
        VerifyGateMode::Off => (VerifyGateAction::Allow, "commit_allow", "ok"),
    };
    record_feature_event_best_effort(
        "verify_gate",
        &current_client_label(),
        "run_command",
        action_kind,
        outcome,
        &format!("dirty_count={} mode={}", files.len(), mode.as_str()),
    );
    VerifyGateDecision {
        action,
        mode,
        dirty_files: files,
        message: Some(msg),
    }
}

/// 在 Stop 阶段评估是否允许结束会话。
pub fn evaluate_stop(cfg: &Config, mode: VerifyGateMode, session_id: &str) -> VerifyGateDecision {
    let allow = || VerifyGateDecision { action: VerifyGateAction::Allow, mode, dirty_files: Vec::new(), message: None };
    if mode == VerifyGateMode::Off || session_id.trim().is_empty() { return allow(); }
    let Some(state) = load_state(cfg, session_id, Utc::now().timestamp()) else { return allow(); };
    if state.dirty_files.is_empty() { return allow(); }
    let files: Vec<String> = state.dirty_files.into_iter().collect();
    let msg = format_dirty_message(&files, mode);
    let (action, action_kind, outcome) = match mode {
        VerifyGateMode::Strict => (VerifyGateAction::Block, "stop_block", "blocked"),
        VerifyGateMode::Warn => (VerifyGateAction::Warn, "stop_warn", "warn"),
        VerifyGateMode::Off => (VerifyGateAction::Allow, "stop_allow", "ok"),
    };
    record_feature_event_best_effort(
        "verify_gate", &current_client_label(), "stop", action_kind, outcome,
        &format!("dirty_count={} mode={}", files.len(), mode.as_str()),
    );
    VerifyGateDecision { action, mode, dirty_files: files, message: Some(msg) }
}

/// 只读查看会话当前验证门禁状态。
pub fn inspect_verify_state(cfg: &Config, session_id: &str) -> Option<SessionVerifyState> {
    load_state(cfg, session_id, Utc::now().timestamp())
}

/// 清理指定会话的验证门禁状态文件。
pub fn clear_verify_state(cfg: &Config, session_id: &str) -> bool {
    remove_session_json(cfg, SUBDIR, session_id, "VerifyGate")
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
    fn mode_parsing_is_case_insensitive() {
        assert_eq!(VerifyGateMode::parse_lossy("OFF"), VerifyGateMode::Off);
        assert_eq!(VerifyGateMode::parse_lossy("Strict"), VerifyGateMode::Strict);
        assert_eq!(VerifyGateMode::parse_lossy("WARN"), VerifyGateMode::Warn);
        assert_eq!(VerifyGateMode::parse_lossy("unknown"), VerifyGateMode::Warn);
        assert_eq!("STRICT".parse::<VerifyGateMode>(), Ok(VerifyGateMode::Strict));
        assert!("invalid".parse::<VerifyGateMode>().is_err());
    }

    #[test]
    fn dirty_tracking_and_stop_modes() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        assert!(!record_code_edit(&cfg, VerifyGateMode::Warn, "v1", "docs/README.md"));
        assert_eq!(evaluate_stop(&cfg, VerifyGateMode::Strict, "v1").action, VerifyGateAction::Allow);
        assert!(record_code_edit(&cfg, VerifyGateMode::Warn, "v1", "./src/main.rs"));
        assert!(!record_code_edit(&cfg, VerifyGateMode::Warn, "v1", "src/main.rs"));
        let off = evaluate_stop(&cfg, VerifyGateMode::Off, "v1");
        assert_eq!(off.action, VerifyGateAction::Allow);
        assert!(off.message.is_none());
        let warn = evaluate_stop(&cfg, VerifyGateMode::Warn, "v1");
        assert_eq!(warn.action, VerifyGateAction::Warn);
        assert!(warn.message.as_deref().unwrap_or("").starts_with(VERIFY_GATE_PREFIX));
        assert_eq!(warn.to_hook_decision().expect("warn json")["decision"], "allow");
        let strict = evaluate_stop(&cfg, VerifyGateMode::Strict, "v1");
        assert_eq!(strict.action, VerifyGateAction::Block);
        assert!(strict.message.as_deref().unwrap_or("").starts_with(VERIFY_GATE_PREFIX));
        assert_eq!(strict.to_hook_decision().expect("block json")["decision"], "block");
        assert_eq!(record_command_result(&cfg, VerifyGateMode::Strict, "v1", "cargo test", false), 0);
        assert_eq!(evaluate_stop(&cfg, VerifyGateMode::Strict, "v1").action, VerifyGateAction::Block);
        let cleared = record_command_result(&cfg, VerifyGateMode::Strict, "v1", "RUST_TEST_THREADS=1 cargo test --locked --lib", true);
        assert_eq!(cleared, 1);
        assert_eq!(evaluate_stop(&cfg, VerifyGateMode::Strict, "v1").action, VerifyGateAction::Allow);
    }

    #[test]
    fn verification_command_recognition() {
        assert!(is_verification_command("cargo check --quiet"));
        assert!(is_verification_command("cd app && npm test"));
        assert!(is_verification_command("python3 -m pytest tests/"));
        assert!(is_verification_command("go test ./..."));
        assert!(is_verification_command("make quality-gate"));
        assert!(!is_verification_command("ls -la src/"));
        assert!(!is_verification_command("git status"));
    }

    #[test]
    fn pre_commit_and_push_gate_modes() {
        assert!(is_commit_or_push_command("git commit -m 'msg'"));
        assert!(is_commit_or_push_command("cd repo && git -C . push origin main"));
        assert!(is_commit_or_push_command("FOO=bar /usr/bin/git commit --amend"));
        assert!(!is_commit_or_push_command("git status"));
        assert!(!is_commit_or_push_command("git log -n 5"));

        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        assert!(record_code_edit(&cfg, VerifyGateMode::Warn, "v2", "src/lib.rs"));

        assert_eq!(
            evaluate_pre_commit_or_push(&cfg, VerifyGateMode::Off, "v2", "git commit -m x").action,
            VerifyGateAction::Allow
        );
        assert_eq!(
            evaluate_pre_commit_or_push(&cfg, VerifyGateMode::Strict, "v2", "git status").action,
            VerifyGateAction::Allow
        );
        let warn = evaluate_pre_commit_or_push(&cfg, VerifyGateMode::Warn, "v2", "git commit -m x");
        assert_eq!(warn.action, VerifyGateAction::Warn);
        assert!(warn.message.as_deref().unwrap_or("").starts_with(VERIFY_GATE_PREFIX));

        let strict = evaluate_pre_commit_or_push(&cfg, VerifyGateMode::Strict, "v2", "git push origin main");
        assert_eq!(strict.action, VerifyGateAction::Block);
        assert!(strict.message.as_deref().unwrap_or("").starts_with(VERIFY_GATE_PREFIX));
    }
}
