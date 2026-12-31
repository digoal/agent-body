//! 会话预算护栏 (`budget_guard` · Runtime Guardrails Stage 2A)
//!
//! 零新 SQLite 表 / 零新 SPI / 零新顶层 MCP 工具：
//! 状态原子落盘于 `cfg.effective_temp_dir()/budget_guard/`（与 `src/env/gc.rs` 对齐）。
//! - 跟踪会话工具调用总数（默认上限 200）和连续失败次数（默认上限 8）
//! - 达 80% → `Warn` / 达 100% → `Ask`（前缀 `[agent-body 预算护栏]`）
//! - 工具成功时清零 `consecutive_failures`

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::hooks::session_taint::{current_client_label, load_json_live, remove_session_json, save_json_atomic};
use crate::hooks::telemetry_sink::record_feature_event_best_effort;

pub const DEFAULT_MAX_TOOL_CALLS: u32 = 200;
pub const DEFAULT_MAX_CONSECUTIVE_FAILURES: u32 = 8;
pub const BUDGET_WARN_PERCENT: u32 = 80;
pub const BUDGET_GUARD_TTL_SECS: i64 = 7200;
pub const BUDGET_GUARD_PREFIX: &str = "[agent-body 预算护栏]";
/// 每个预算纪元超 100% 阈值后 `budget_ask` 遥测的最大发射次数（防止无限刷屏）
pub const MAX_ASK_EMITS_PER_EPOCH: u32 = 3;
const SUBDIR: &str = "budget_guard";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetGuardConfig {
    pub enabled: bool,
    pub max_tool_calls: u32,
    pub max_consecutive_failures: u32,
}

impl Default for BudgetGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_tool_calls: DEFAULT_MAX_TOOL_CALLS,
            max_consecutive_failures: DEFAULT_MAX_CONSECUTIVE_FAILURES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetLevel {
    Ok,
    Warn,
    Ask,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BudgetGuardDecision {
    pub level: BudgetLevel,
    pub tool_calls: u32,
    pub max_tool_calls: u32,
    pub consecutive_failures: u32,
    pub max_consecutive_failures: u32,
    pub message: Option<String>,
    #[serde(default)]
    pub should_notify: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionBudgetState {
    pub session_id: String,
    pub updated_at_epoch: i64,
    pub tool_calls: u32,
    pub consecutive_failures: u32,
    pub total_failures: u32,
    pub warned_tool_calls: bool,
    pub warned_failures: bool,
    #[serde(default)]
    pub last_warned_call: u32,
    #[serde(default)]
    pub last_asked_call: u32,
    #[serde(default)]
    pub ask_emits: u32,
    #[serde(default)]
    pub had_alert_in_epoch: bool,
}

fn short_sid(session_id: &str) -> String {
    let clean: String = session_id
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',' && *c != ';')
        .take(12)
        .collect();
    if clean.is_empty() {
        "default".to_string()
    } else {
        clean
    }
}

fn load_state(cfg: &Config, sid: &str, now: i64) -> Option<SessionBudgetState> {
    load_json_live(cfg, SUBDIR, sid, BUDGET_GUARD_TTL_SECS, now, |s: &SessionBudgetState| s.updated_at_epoch)
}

fn save_state(cfg: &Config, state: &SessionBudgetState) {
    save_json_atomic(cfg, SUBDIR, &state.session_id, state, "BudgetGuard");
}

fn reached_ratio(value: u32, limit: u32, pct: u32) -> bool {
    limit > 0 && (value as u64) * 100 >= (limit as u64) * (pct as u64)
}

fn ok_decision(bg_cfg: &BudgetGuardConfig) -> BudgetGuardDecision {
    BudgetGuardDecision {
        level: BudgetLevel::Ok,
        tool_calls: 0,
        max_tool_calls: bg_cfg.max_tool_calls,
        consecutive_failures: 0,
        max_consecutive_failures: bg_cfg.max_consecutive_failures,
        message: None,
        should_notify: false,
    }
}

fn evaluate_state(state: &SessionBudgetState, bg_cfg: &BudgetGuardConfig) -> BudgetGuardDecision {
    let (calls, max_calls) = (state.tool_calls, bg_cfg.max_tool_calls);
    let (fails, max_fails) = (state.consecutive_failures, bg_cfg.max_consecutive_failures);
    let calls_100 = max_calls > 0 && calls >= max_calls;
    let fails_100 = max_fails > 0 && fails >= max_fails;
    let calls_80 = reached_ratio(calls, max_calls, BUDGET_WARN_PERCENT);
    let fails_80 = reached_ratio(fails, max_fails, BUDGET_WARN_PERCENT);

    let (level, message) = if calls_100 || fails_100 {
        let mut r = Vec::new();
        if calls_100 { r.push(format!("工具调用已达上限 {calls}/{max_calls}")); }
        if fails_100 { r.push(format!("连续失败已达上限 {fails}/{max_fails}")); }
        (BudgetLevel::Ask, Some(format!("{BUDGET_GUARD_PREFIX} {}，已触发熔断确认；请先总结进度并由人工确认是否继续。", r.join("、"))))
    } else if calls_80 || fails_80 {
        let mut r = Vec::new();
        if calls_80 { r.push(format!("工具调用已达 {calls}/{max_calls} (>=80%)")); }
        if fails_80 { r.push(format!("连续失败已达 {fails}/{max_fails} (>=80%)")); }
        (BudgetLevel::Warn, Some(format!("{BUDGET_GUARD_PREFIX} {}，建议收敛步骤、及时验证或拆分任务。", r.join("、"))))
    } else {
        (BudgetLevel::Ok, None)
    };
    let should_notify = level == BudgetLevel::Ask;
    BudgetGuardDecision {
        level, tool_calls: calls, max_tool_calls: max_calls,
        consecutive_failures: fails, max_consecutive_failures: max_fails, message, should_notify,
    }
}

fn warn_failure_threshold(max_consecutive_failures: u32) -> u32 {
    if max_consecutive_failures == 0 {
        return 0;
    }
    ((max_consecutive_failures as u64) * (BUDGET_WARN_PERCENT as u64)).div_ceil(100) as u32
}

/// 记录一次工具调用结果并返回当前预算等级；成功时清零 `consecutive_failures`。
pub fn record_tool_outcome(
    cfg: &Config, bg_cfg: &BudgetGuardConfig, session_id: &str, tool_name: &str, succeeded: bool,
) -> BudgetGuardDecision {
    if !bg_cfg.enabled || session_id.trim().is_empty() { return ok_decision(bg_cfg); }
    let now = Utc::now().timestamp();
    let mut state = load_state(cfg, session_id, now).unwrap_or_else(|| SessionBudgetState {
        session_id: session_id.trim().to_string(), updated_at_epoch: now, ..Default::default()
    });
    state.tool_calls = state.tool_calls.saturating_add(1);
    if succeeded {
        state.consecutive_failures = 0;
        state.warned_failures = false;
    } else {
        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
        state.total_failures = state.total_failures.saturating_add(1);
    }
    state.updated_at_epoch = now;
    let mut decision = evaluate_state(&state, bg_cfg);
    let cadence = (bg_cfg.max_tool_calls / 10).max(5);
    let sid_tag = short_sid(&state.session_id);
    let detail = format!("sid={} calls={}/{} fails={}/{}", sid_tag, state.tool_calls, bg_cfg.max_tool_calls, state.consecutive_failures, bg_cfg.max_consecutive_failures);
    match decision.level {
        BudgetLevel::Ask => {
            let under_cap = state.ask_emits < MAX_ASK_EMITS_PER_EPOCH;
            let first_cross = state.last_asked_call == 0;
            let fail_exact = bg_cfg.max_consecutive_failures > 0
                && state.consecutive_failures == bg_cfg.max_consecutive_failures;
            let cadence_hit = state.tool_calls.saturating_sub(state.last_asked_call) >= cadence;
            let emit = under_cap && (first_cross || fail_exact || cadence_hit);
            if emit {
                state.last_asked_call = state.tool_calls;
                state.ask_emits = state.ask_emits.saturating_add(1);
                state.had_alert_in_epoch = true;
            }
            decision.should_notify = emit;
            save_state(cfg, &state);
            if emit {
                record_feature_event_best_effort("budget_guard", &current_client_label(), tool_name, "budget_ask", "exceeded", &detail);
            }
        }
        BudgetLevel::Warn => {
            let c80 = reached_ratio(state.tool_calls, bg_cfg.max_tool_calls, BUDGET_WARN_PERCENT);
            let f80 = reached_ratio(state.consecutive_failures, bg_cfg.max_consecutive_failures, BUDGET_WARN_PERCENT);
            let fail_exact = f80
                && state.consecutive_failures == warn_failure_threshold(bg_cfg.max_consecutive_failures);
            let first_cross = state.last_warned_call == 0
                || (c80 && !state.warned_tool_calls)
                || (f80 && !state.warned_failures);
            let cadence_hit = state.tool_calls.saturating_sub(state.last_warned_call) >= cadence;
            let emit = first_cross || fail_exact || cadence_hit;
            if c80 { state.warned_tool_calls = true; }
            if f80 { state.warned_failures = true; }
            if emit {
                state.last_warned_call = state.tool_calls;
                state.had_alert_in_epoch = true;
            }
            decision.should_notify = emit;
            save_state(cfg, &state);
            if emit {
                record_feature_event_best_effort("budget_guard", &current_client_label(), tool_name, "budget_warn", "warn", &detail);
            }
        }
        BudgetLevel::Ok => {
            decision.should_notify = false;
            save_state(cfg, &state);
        }
    }
    decision
}

/// 只读检查当前会话预算状态（供 `PreToolUse` 调用，不累加计数）。
pub fn check_budget(cfg: &Config, bg_cfg: &BudgetGuardConfig, session_id: &str) -> BudgetGuardDecision {
    if !bg_cfg.enabled || session_id.trim().is_empty() { return ok_decision(bg_cfg); }
    let state = load_state(cfg, session_id, Utc::now().timestamp()).unwrap_or_default();
    evaluate_state(&state, bg_cfg)
}

/// 只读查看会话当前预算状态。
pub fn inspect_budget_state(cfg: &Config, session_id: &str) -> Option<SessionBudgetState> {
    load_state(cfg, session_id, Utc::now().timestamp())
}

/// 当会话预算纪元曾触发 `Warn`/`Ask` 且正常重置/收尾时，发射收敛遥测事件。
pub fn record_budget_converged(cfg: &Config, session_id: &str, reason: &str) -> bool {
    if session_id.trim().is_empty() {
        return false;
    }
    let Some(state) = load_state(cfg, session_id, Utc::now().timestamp()) else {
        return false;
    };
    let had_alert = state.had_alert_in_epoch
        || state.warned_tool_calls
        || state.warned_failures
        || state.last_warned_call > 0
        || state.last_asked_call > 0
        || state.ask_emits > 0;
    if !had_alert {
        return false;
    }
    let detail = format!(
        "sid={} calls={} reason={}",
        short_sid(session_id),
        state.tool_calls,
        reason.trim()
    );
    record_feature_event_best_effort(
        "budget_guard",
        &current_client_label(),
        "budget_guard",
        "budget_converged",
        "converged",
        &detail,
    );
    true
}

/// 当会话预算纪元曾触发 `Warn`/`Ask` 且正常收敛/收尾时，幂等发射一次零 Token `converged` 遥测并清理告警标记。
pub fn record_session_convergence_if_warned(cfg: &Config, sid: &str) {
    if sid.trim().is_empty() {
        return;
    }
    let now = Utc::now().timestamp();
    let Some(mut state) = load_state(cfg, sid, now) else {
        return;
    };
    let had_alert = state.had_alert_in_epoch
        || state.warned_tool_calls
        || state.warned_failures
        || state.last_warned_call > 0
        || state.last_asked_call > 0
        || state.ask_emits > 0;
    if !had_alert {
        return;
    }
    let detail = format!(
        "sid={} calls={} reason=session_converged",
        short_sid(sid),
        state.tool_calls
    );
    state.had_alert_in_epoch = false;
    state.warned_tool_calls = false;
    state.warned_failures = false;
    state.last_warned_call = 0;
    state.last_asked_call = 0;
    state.ask_emits = 0;
    state.updated_at_epoch = now;
    save_state(cfg, &state);
    record_feature_event_best_effort(
        "budget_guard",
        &current_client_label(),
        "budget_guard",
        "budget_converged",
        "converged",
        &detail,
    );
}

/// 清理指定会话的预算状态文件（若本纪元曾触发预警/熔断，则先行记录收敛遥测）。
pub fn reset_budget_state(cfg: &Config, session_id: &str) -> bool {
    record_budget_converged(cfg, session_id, "reset");
    remove_session_json(cfg, SUBDIR, session_id, "BudgetGuard")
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
    fn tool_call_budget_warn_and_ask_thresholds() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let bg = BudgetGuardConfig { enabled: true, max_tool_calls: 10, max_consecutive_failures: 8 };
        for _ in 0..7 {
            assert_eq!(record_tool_outcome(&cfg, &bg, "b1", "read_file", true).level, BudgetLevel::Ok);
        }
        let warn = record_tool_outcome(&cfg, &bg, "b1", "read_file", true);
        assert_eq!(warn.level, BudgetLevel::Warn);
        assert!(warn.message.as_deref().unwrap_or("").starts_with(BUDGET_GUARD_PREFIX));
        assert_eq!(record_tool_outcome(&cfg, &bg, "b1", "read_file", true).level, BudgetLevel::Warn);
        let ask = record_tool_outcome(&cfg, &bg, "b1", "read_file", true);
        assert_eq!(ask.level, BudgetLevel::Ask);
        assert!(ask.message.as_deref().unwrap_or("").starts_with(BUDGET_GUARD_PREFIX));
        assert_eq!(check_budget(&cfg, &bg, "b1").level, BudgetLevel::Ask);
    }

    #[test]
    fn consecutive_failures_warn_ask_and_reset_on_success() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let bg = BudgetGuardConfig { enabled: true, max_tool_calls: 200, max_consecutive_failures: 5 };
        for _ in 0..3 {
            assert_eq!(record_tool_outcome(&cfg, &bg, "b2", "run_command", false).level, BudgetLevel::Ok);
        }
        let warn = record_tool_outcome(&cfg, &bg, "b2", "run_command", false);
        assert_eq!(warn.level, BudgetLevel::Warn);
        assert!(warn.message.as_deref().unwrap_or("").starts_with(BUDGET_GUARD_PREFIX));
        let ok = record_tool_outcome(&cfg, &bg, "b2", "run_command", true);
        assert_eq!(ok.level, BudgetLevel::Ok);
        assert_eq!(ok.consecutive_failures, 0);
        for _ in 0..4 { record_tool_outcome(&cfg, &bg, "b2", "run_command", false); }
        let ask = record_tool_outcome(&cfg, &bg, "b2", "run_command", false);
        assert_eq!(ask.level, BudgetLevel::Ask);
        assert_eq!(ask.consecutive_failures, 5);
        assert!(ask.message.as_deref().unwrap_or("").starts_with(BUDGET_GUARD_PREFIX));
    }

    #[test]
    fn disabled_guard_always_allows() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let bg = BudgetGuardConfig { enabled: false, max_tool_calls: 1, max_consecutive_failures: 1 };
        let d = record_tool_outcome(&cfg, &bg, "b3", "run_command", false);
        assert_eq!(d.level, BudgetLevel::Ok);
        assert!(d.message.is_none());
        assert!(!d.should_notify);
    }

    #[test]
    fn warn_and_ask_notifications_are_throttled_by_cadence() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let bg = BudgetGuardConfig { enabled: true, max_tool_calls: 10, max_consecutive_failures: 8 };
        for _ in 0..7 {
            let d = record_tool_outcome(&cfg, &bg, "b-throttle", "read_file", true);
            assert!(!d.should_notify);
        }
        let w1 = record_tool_outcome(&cfg, &bg, "b-throttle", "read_file", true);
        assert_eq!(w1.level, BudgetLevel::Warn);
        assert!(w1.should_notify);

        let w2 = record_tool_outcome(&cfg, &bg, "b-throttle", "read_file", true);
        assert_eq!(w2.level, BudgetLevel::Warn);
        assert!(!w2.should_notify, "consecutive warn must be throttled");

        let a1 = record_tool_outcome(&cfg, &bg, "b-throttle", "read_file", true);
        assert_eq!(a1.level, BudgetLevel::Ask);
        assert!(a1.should_notify);

        let a2 = record_tool_outcome(&cfg, &bg, "b-throttle", "read_file", true);
        assert_eq!(a2.level, BudgetLevel::Ask);
        assert!(!a2.should_notify, "consecutive ask must be throttled");
    }

    #[test]
    fn wave5_ask_emits_capped_at_max_and_converged_on_reset() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let bg = BudgetGuardConfig { enabled: true, max_tool_calls: 10, max_consecutive_failures: 8 };
        let mut ask_notifications = 0u32;
        for _ in 0..80 {
            let d = record_tool_outcome(&cfg, &bg, "b-cap-epoch-123456", "run_command", true);
            if d.level == BudgetLevel::Ask && d.should_notify {
                ask_notifications += 1;
            }
        }
        assert_eq!(ask_notifications, MAX_ASK_EMITS_PER_EPOCH);
        let st = inspect_budget_state(&cfg, "b-cap-epoch-123456").expect("state");
        assert_eq!(st.ask_emits, MAX_ASK_EMITS_PER_EPOCH);
        assert!(st.had_alert_in_epoch);
        assert!(reset_budget_state(&cfg, "b-cap-epoch-123456"));
        assert!(inspect_budget_state(&cfg, "b-cap-epoch-123456").is_none());
    }

    #[test]
    fn record_session_convergence_if_warned_is_idempotent() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let bg = BudgetGuardConfig { enabled: true, max_tool_calls: 10, max_consecutive_failures: 8 };
        for _ in 0..8 {
            record_tool_outcome(&cfg, &bg, "b-conv-1", "read_file", true);
        }
        let before = inspect_budget_state(&cfg, "b-conv-1").expect("state before");
        assert!(before.had_alert_in_epoch);
        record_session_convergence_if_warned(&cfg, "b-conv-1");
        let after = inspect_budget_state(&cfg, "b-conv-1").expect("state after");
        assert!(!after.had_alert_in_epoch);
        assert!(!after.warned_tool_calls);
        assert_eq!(after.last_warned_call, 0);
        assert_eq!(after.ask_emits, 0);
        // Second call is a safe no-op
        record_session_convergence_if_warned(&cfg, "b-conv-1");
    }
}
