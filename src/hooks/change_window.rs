//! 企业级变更冻结窗口评估器（RFC 30 REQ-2 / `#20 change_window_guard`）
//!
//! - 纯确定性解析与求值，零额外 LLM Token，零新增 SQLite 表；
//! - 支持规则格式：
//!   - `"Mon-Fri 09:00-17:00 UTC:block"`（默认 `:block`，可选 `:warn`）
//!   - `"Sat,Sun 00:00-23:59"`
//!   - `"daily 02:00-04:00:warn"`
//!   - `"2026-12-29T00:00:00Z/2026-12-30T00:00:00Z:block"`（ISO-8601 绝对区间）
//! - 遥测复用 `kernel_event_log(stream="hook_telemetry", kind="change_window_guard")`。

use chrono::{DateTime, Datelike, NaiveTime, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};

use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::storage::Storage;

pub const TELEMETRY_KIND_CHANGE_WINDOW: &str = "change_window_guard";
const MAX_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeWindowAction {
    Allow,
    Warn,
    Block,
}

impl ChangeWindowAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Warn => "warn",
            Self::Block => "block",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeFreezeWindow {
    pub raw: String,
    pub mode: ChangeWindowAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_start: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_end: Option<DateTime<Utc>>,
    #[serde(default)]
    pub weekdays_utc: Vec<WeekdayDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_minute: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_minute: Option<u16>,
}

/// 可序列化的星期表示（避免依赖 `chrono::Weekday` 的 serde feature）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeekdayDef {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl WeekdayDef {
    fn from_chrono(wd: Weekday) -> Self {
        match wd {
            Weekday::Mon => Self::Mon,
            Weekday::Tue => Self::Tue,
            Weekday::Wed => Self::Wed,
            Weekday::Thu => Self::Thu,
            Weekday::Fri => Self::Fri,
            Weekday::Sat => Self::Sat,
            Weekday::Sun => Self::Sun,
        }
    }

    fn index(self) -> u8 {
        match self {
            Self::Mon => 0,
            Self::Tue => 1,
            Self::Wed => 2,
            Self::Thu => 3,
            Self::Fri => 4,
            Self::Sat => 5,
            Self::Sun => 6,
        }
    }

    fn from_index(i: u8) -> Self {
        match i % 7 {
            0 => Self::Mon,
            1 => Self::Tue,
            2 => Self::Wed,
            3 => Self::Thu,
            4 => Self::Fri,
            5 => Self::Sat,
            _ => Self::Sun,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeWindowDecision {
    pub action: ChangeWindowAction,
    pub frozen: bool,
    pub matched_window: Option<String>,
    pub reason: String,
}

fn parse_weekday(raw: &str) -> Option<WeekdayDef> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Some(WeekdayDef::Mon),
        "tue" | "tues" | "tuesday" => Some(WeekdayDef::Tue),
        "wed" | "wednesday" => Some(WeekdayDef::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Some(WeekdayDef::Thu),
        "fri" | "friday" => Some(WeekdayDef::Fri),
        "sat" | "saturday" => Some(WeekdayDef::Sat),
        "sun" | "sunday" => Some(WeekdayDef::Sun),
        _ => None,
    }
}

fn parse_weekdays(token: &str) -> Vec<WeekdayDef> {
    let low = token.trim().to_ascii_lowercase();
    if low == "daily" || low == "all" || low == "*" {
        return (0..7).map(WeekdayDef::from_index).collect();
    }
    let mut out = Vec::new();
    for part in low.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once('-') {
            if let (Some(wa), Some(wb)) = (parse_weekday(a), parse_weekday(b)) {
                let mut i = wa.index();
                for _ in 0..7 {
                    out.push(WeekdayDef::from_index(i));
                    if i == wb.index() {
                        break;
                    }
                    i = (i + 1) % 7;
                }
            }
        } else if let Some(w) = parse_weekday(p) {
            out.push(w);
        }
    }
    out
}

fn parse_hhmm(raw: &str) -> Option<u16> {
    let t = NaiveTime::parse_from_str(raw.trim(), "%H:%M").ok()?;
    Some((t.hour() * 60 + t.minute()) as u16)
}

fn split_mode_suffix(raw: &str) -> (&str, ChangeWindowAction) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_suffix(":warn") {
        (rest.trim(), ChangeWindowAction::Warn)
    } else if let Some(rest) = trimmed.strip_suffix(":block") {
        (rest.trim(), ChangeWindowAction::Block)
    } else {
        (trimmed, ChangeWindowAction::Block)
    }
}

/// 解析单条变更冻结窗口规则字符串；无法解析时返回 `None`。
pub fn parse_freeze_window(raw: &str) -> Option<ChangeFreezeWindow> {
    let (body, mode) = split_mode_suffix(raw);
    if body.is_empty() {
        return None;
    }

    // 绝对 RFC3339 区间: "<start>/<end>"
    if let Some((s, e)) = body.split_once('/') {
        let start = DateTime::parse_from_rfc3339(s.trim()).ok()?.with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339(e.trim()).ok()?.with_timezone(&Utc);
        return Some(ChangeFreezeWindow {
            raw: raw.trim().to_string(),
            mode,
            absolute_start: Some(start),
            absolute_end: Some(end),
            weekdays_utc: Vec::new(),
            start_minute: None,
            end_minute: None,
        });
    }

    // 周期规则: "<days> <HH:MM>-<HH:MM> [UTC]" 或简写 "<HH:MM>-<HH:MM> [UTC]"（默认 daily）
    let parts: Vec<&str> = body.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let (weekdays_utc, range_token) = if parts[0].contains('-') && parse_weekdays(parts[0]).is_empty() {
        (parse_weekdays("daily"), parts[0])
    } else if parts.len() >= 2 {
        (parse_weekdays(parts[0]), parts[1])
    } else {
        return None;
    };
    if weekdays_utc.is_empty() {
        return None;
    }
    let (start_s, end_s) = range_token.split_once('-')?;
    let start_minute = parse_hhmm(start_s)?;
    let end_minute = if end_s.trim() == "24:00" {
        1440
    } else {
        parse_hhmm(end_s)?
    };
    Some(ChangeFreezeWindow {
        raw: raw.trim().to_string(),
        mode,
        absolute_start: None,
        absolute_end: None,
        weekdays_utc,
        start_minute: Some(start_minute),
        end_minute: Some(end_minute),
    })
}

/// 批量解析变更冻结窗口规则（返回合法窗口列表与非法规则列表）。
pub fn parse_freeze_windows_checked(specs: &[String]) -> (Vec<ChangeFreezeWindow>, Vec<String>) {
    let mut valid = Vec::new();
    let mut invalid = Vec::new();
    for s in specs {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            continue;
        }
        match parse_freeze_window(trimmed) {
            Some(w) => valid.push(w),
            None => invalid.push(trimmed.to_string()),
        }
    }
    (valid, invalid)
}

/// 批量解析变更冻结窗口规则（忽略空行和非法项）。
pub fn parse_freeze_windows(specs: &[String]) -> Vec<ChangeFreezeWindow> {
    parse_freeze_windows_checked(specs).0
}

impl ChangeFreezeWindow {
    pub fn matches(&self, now: DateTime<Utc>) -> bool {
        if let (Some(start), Some(end)) = (self.absolute_start, self.absolute_end) {
            return now >= start && now < end;
        }
        let today = WeekdayDef::from_chrono(now.weekday());
        if !self.weekdays_utc.is_empty() && !self.weekdays_utc.contains(&today) {
            return false;
        }
        if let (Some(start), Some(end)) = (self.start_minute, self.end_minute) {
            let cur = (now.hour() * 60 + now.minute()) as u16;
            if start == end {
                return true;
            }
            if start < end {
                return cur >= start && cur < end;
            }
            return cur >= start || cur < end;
        }
        false
    }
}

/// 纯函数：评估给定 UTC 时间是否命中任意冻结窗口（`Block` 优先于 `Warn`）。
pub fn evaluate_change_window_at(
    windows: &[ChangeFreezeWindow],
    now: DateTime<Utc>,
) -> ChangeWindowDecision {
    let mut warn_hit: Option<&ChangeFreezeWindow> = None;
    for win in windows {
        if win.matches(now) {
            if win.mode == ChangeWindowAction::Block {
                return ChangeWindowDecision {
                    action: ChangeWindowAction::Block,
                    frozen: true,
                    matched_window: Some(win.raw.clone()),
                    reason: format!("blocked by active change freeze window `{}`", win.raw),
                };
            }
            if warn_hit.is_none() {
                warn_hit = Some(win);
            }
        }
    }
    if let Some(win) = warn_hit {
        return ChangeWindowDecision {
            action: ChangeWindowAction::Warn,
            frozen: true,
            matched_window: Some(win.raw.clone()),
            reason: format!("warning: active change freeze window `{}`", win.raw),
        };
    }
    ChangeWindowDecision {
        action: ChangeWindowAction::Allow,
        frozen: false,
        matched_window: None,
        reason: "outside change freeze windows".to_string(),
    }
}

pub fn emit_change_window_telemetry(
    storage: &Storage,
    brain_client: &str,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_CHANGE_WINDOW.to_string(),
        brain_client: brain_client.to_string(),
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

/// 评估冻结窗口并向 `hook_telemetry` 写入零 Token 遥测。
pub fn evaluate_change_window_and_record(
    storage: &Storage,
    specs: &[String],
    tool_name: &str,
    brain_client: &str,
    now: DateTime<Utc>,
) -> ChangeWindowDecision {
    let (windows, invalid) = parse_freeze_windows_checked(specs);
    if !invalid.is_empty() {
        let reason = format!(
            "blocked (fail-closed): invalid change freeze window spec(s): {}",
            invalid.join(", ")
        );
        emit_change_window_telemetry(
            storage,
            brain_client,
            tool_name,
            "freeze_check",
            "blocked_invalid_spec",
            &reason,
        );
        return ChangeWindowDecision {
            action: ChangeWindowAction::Block,
            frozen: true,
            matched_window: invalid.into_iter().next(),
            reason,
        };
    }
    let decision = evaluate_change_window_at(&windows, now);
    if !windows.is_empty() {
        let outcome = match decision.action {
            ChangeWindowAction::Block => "blocked",
            ChangeWindowAction::Warn | ChangeWindowAction::Allow => "allowed",
        };
        emit_change_window_telemetry(
            storage,
            brain_client,
            tool_name,
            "freeze_check",
            outcome,
            &decision.reason,
        );
    }
    decision
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn dt(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        match Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).single() {
            Some(t) => t,
            None => panic!("invalid test timestamp"),
        }
    }

    #[test]
    fn parses_and_evaluates_weekday_and_absolute_freeze_windows() {
        let specs = vec![
            "Mon-Fri 09:00-17:00 UTC:block".to_string(),
            "daily 02:00-04:00:warn".to_string(),
            "2026-12-31T20:00:00Z/2027-01-01T08:00:00Z:block".to_string(),
        ];
        let wins = parse_freeze_windows(&specs);
        assert_eq!(wins.len(), 3);

        // Tue 10:00 UTC -> block
        let d1 = evaluate_change_window_at(&wins, dt(2026, 12, 29, 10, 0));
        assert_eq!(d1.action, ChangeWindowAction::Block);
        assert!(d1.frozen);

        // Tue 03:00 UTC -> warn
        let d2 = evaluate_change_window_at(&wins, dt(2026, 12, 29, 3, 0));
        assert_eq!(d2.action, ChangeWindowAction::Warn);
        assert!(d2.frozen);

        // Tue 18:00 UTC -> allow
        let d3 = evaluate_change_window_at(&wins, dt(2026, 12, 29, 18, 0));
        assert_eq!(d3.action, ChangeWindowAction::Allow);
        assert!(!d3.frozen);

        // New year freeze absolute range -> block
        let d4 = evaluate_change_window_at(&wins, dt(2026, 12, 31, 22, 0));
        assert_eq!(d4.action, ChangeWindowAction::Block);
    }

    #[test]
    fn record_emits_telemetry_without_error() {
        let storage = Storage::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let specs = vec!["Mon-Fri 09:00-17:00 UTC:block".to_string()];
        let d = evaluate_change_window_and_record(&storage, &specs, "deploy", "test", dt(2026, 12, 29, 11, 0));
        assert_eq!(d.action, ChangeWindowAction::Block);
    }

    #[test]
    fn parses_daily_shorthand_and_fails_closed_on_invalid_spec() {
        let wins = parse_freeze_windows(&["00:00-23:59".to_string()]);
        assert_eq!(wins.len(), 1);
        let d = evaluate_change_window_at(&wins, dt(2026, 12, 29, 12, 0));
        assert_eq!(d.action, ChangeWindowAction::Block);
        assert!(d.frozen);

        let (valid, invalid) = parse_freeze_windows_checked(&["not-a-window".to_string()]);
        assert!(valid.is_empty());
        assert_eq!(invalid, vec!["not-a-window".to_string()]);

        let storage = Storage::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let fc = evaluate_change_window_and_record(
            &storage,
            &["not-a-window".to_string()],
            "deploy",
            "test",
            dt(2026, 12, 29, 12, 0),
        );
        assert_eq!(fc.action, ChangeWindowAction::Block);
        assert!(fc.frozen);
        assert!(fc.reason.contains("fail-closed"));
    }
}
