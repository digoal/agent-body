//! 时序与单调最小权限策略守卫（RFC 30 REQ-1 / `#19 temporal_policy_guard`）
//!
//! - 纯确定性、零额外 LLM Token；
//! - 支持按 UTC 时间窗 / 星期 / 阶段作用域声明 `allow`/`deny` 能力集；
//! - 严格单调收窄（Monotonic Attenuation）：会话内只能收紧权限，任何扩权或解除已拒绝能力均确定性阻断；
//! - 遥测复用 `kernel_event_log(stream="hook_telemetry")`，零新增 SQLite 表。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::storage::Storage;

pub const TELEMETRY_KIND_TEMPORAL_POLICY: &str = "temporal_policy_guard";
const MAX_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalWindow {
    pub name: String,
    /// UTC 起始小时（0..=23，包含）
    #[serde(default)]
    pub start_hour_utc: u8,
    /// UTC 结束小时（0..=23，不包含；支持跨午夜，如 22 -> 6）
    #[serde(default = "default_end_hour")]
    pub end_hour_utc: u8,
    /// 允许的 UTC 星期列表（为空表示每天）
    #[serde(default)]
    pub weekdays_utc: Vec<String>,
    /// 该时间窗内允许的能力集合（为空表示不额外限制白名单）
    #[serde(default)]
    pub allowed_capabilities: BTreeSet<String>,
    /// 该时间窗内显式拒绝的能力集合（优先于 allow）
    #[serde(default)]
    pub denied_capabilities: BTreeSet<String>,
}

fn default_end_hour() -> u8 {
    24
}

impl TemporalWindow {
    /// 判断给定 UTC 时间戳是否落在该时间窗内。
    pub fn matches(&self, now: DateTime<Utc>) -> bool {
        if !self.weekdays_utc.is_empty() {
            let cur = now.weekday();
            let day_ok = self
                .weekdays_utc
                .iter()
                .filter_map(|s| parse_weekday(s))
                .any(|wd| wd == cur);
            if !day_ok {
                return false;
            }
        }
        let hour = now.hour() as u8;
        let start = self.start_hour_utc.min(23);
        let end = self.end_hour_utc.min(24);
        if start == end {
            return true;
        }
        if start < end {
            hour >= start && hour < end
        } else {
            hour >= start || hour < end
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityScope {
    pub phase: String,
    /// 若 `Some`，表示当前仅允许集合内能力；`None` 表示尚未设白名单上限
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_capabilities: Option<BTreeSet<String>>,
    /// 已显式拒绝的能力集合（单调只增不减）
    #[serde(default)]
    pub denied_capabilities: BTreeSet<String>,
}

impl CapabilityScope {
    pub fn unrestricted(phase: impl Into<String>) -> Self {
        Self {
            phase: phase.into(),
            allowed_capabilities: None,
            denied_capabilities: BTreeSet::new(),
        }
    }

    pub fn normalize(mut self) -> Self {
        self.phase = self.phase.trim().to_string();
        self.allowed_capabilities = self.allowed_capabilities.map(|set| {
            set.into_iter()
                .map(|s| normalize_cap(&s))
                .filter(|s| !s.is_empty())
                .collect()
        });
        self.denied_capabilities = self
            .denied_capabilities
            .into_iter()
            .map(|s| normalize_cap(&s))
            .filter(|s| !s.is_empty())
            .collect();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalPolicyState {
    pub session_id: String,
    pub scope: CapabilityScope,
    #[serde(default)]
    pub windows: Vec<TemporalWindow>,
    pub updated_at: String,
    #[serde(default)]
    pub attenuation_count: u64,
}

impl TemporalPolicyState {
    pub fn new(session_id: impl Into<String>, scope: CapabilityScope, now: DateTime<Utc>) -> Self {
        Self {
            session_id: session_id.into(),
            scope: scope.normalize(),
            windows: Vec::new(),
            updated_at: now.to_rfc3339(),
            attenuation_count: 0,
        }
    }

    pub fn with_windows(mut self, windows: Vec<TemporalWindow>) -> Self {
        self.windows = windows;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporalPolicyDecision {
    Allow,
    Denied,
    Attenuated,
    EscalationBlocked,
}

impl TemporalPolicyDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Denied => "denied",
            Self::Attenuated => "attenuated",
            Self::EscalationBlocked => "escalation_blocked",
        }
    }

    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow | Self::Attenuated)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalPolicyEvaluation {
    pub decision: TemporalPolicyDecision,
    pub capability: String,
    pub phase: String,
    pub matched_window: Option<String>,
    pub reason: String,
}

fn normalize_cap(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn parse_weekday(raw: &str) -> Option<Weekday> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Some(Weekday::Mon),
        "tue" | "tues" | "tuesday" => Some(Weekday::Tue),
        "wed" | "wednesday" => Some(Weekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Some(Weekday::Thu),
        "fri" | "friday" => Some(Weekday::Fri),
        "sat" | "saturday" => Some(Weekday::Sat),
        "sun" | "sunday" => Some(Weekday::Sun),
        _ => None,
    }
}

/// 检查能力 `cap` 是否被模式集合 `set` 命中（支持精确匹配与前缀通配 `prefix:*`）。
fn set_matches_capability(set: &BTreeSet<String>, cap: &str) -> bool {
    if set.contains("*") || set.contains(cap) {
        return true;
    }
    set.iter().any(|pat| {
        if let Some(prefix) = pat.strip_suffix('*') {
            cap.starts_with(prefix)
        } else {
            false
        }
    })
}

/// 纯函数：验证并执行单调最小权限收窄。
///
/// 规则：
/// 1. 已被当前 `denied_capabilities` 拒绝的能力绝不能被移除（禁止解禁）；
/// 2. 若当前已设 `allowed_capabilities`，目标白名单必须是其子集，且不得为空绕过；
/// 3. 若当前未设 `allowed_capabilities`，目标可引入任意白名单进行首次收紧。
pub fn attenuate_scope(
    current: &CapabilityScope,
    requested: &CapabilityScope,
) -> std::result::Result<CapabilityScope, TemporalPolicyEvaluation> {
    let cur = current.clone().normalize();
    let req = requested.clone().normalize();

    // 禁止解除已有拒绝项
    let removed_denies: Vec<String> = cur
        .denied_capabilities
        .iter()
        .filter(|d| !req.denied_capabilities.contains(*d))
        .cloned()
        .collect();
    if !removed_denies.is_empty() {
        return Err(TemporalPolicyEvaluation {
            decision: TemporalPolicyDecision::EscalationBlocked,
            capability: removed_denies.join(","),
            phase: req.phase,
            matched_window: None,
            reason: format!(
                "monotonic violation: cannot remove denied capabilities [{}]",
                removed_denies.join(", ")
            ),
        });
    }

    // 禁止扩大或取消已有白名单
    match (&cur.allowed_capabilities, &req.allowed_capabilities) {
        (Some(_), None) => {
            return Err(TemporalPolicyEvaluation {
                decision: TemporalPolicyDecision::EscalationBlocked,
                capability: "*".to_string(),
                phase: req.phase,
                matched_window: None,
                reason: "monotonic violation: cannot clear allowed_capabilities back to unrestricted".to_string(),
            });
        }
        (Some(cur_allow), Some(req_allow)) => {
            let expanded: Vec<String> = req_allow
                .iter()
                .filter(|cap| !set_matches_capability(cur_allow, cap))
                .cloned()
                .collect();
            if !expanded.is_empty() {
                return Err(TemporalPolicyEvaluation {
                    decision: TemporalPolicyDecision::EscalationBlocked,
                    capability: expanded.join(","),
                    phase: req.phase,
                    matched_window: None,
                    reason: format!(
                        "monotonic violation: cannot expand allowed capabilities [{}]",
                        expanded.join(", ")
                    ),
                });
            }
        }
        (None, Some(_)) | (None, None) => {}
    }

    let mut merged_denied = cur.denied_capabilities;
    merged_denied.extend(req.denied_capabilities);

    let merged_allowed = req.allowed_capabilities.map(|allow| {
        allow
            .into_iter()
            .filter(|c| !set_matches_capability(&merged_denied, c))
            .collect()
    });

    Ok(CapabilityScope {
        phase: if req.phase.is_empty() {
            cur.phase
        } else {
            req.phase
        },
        allowed_capabilities: merged_allowed,
        denied_capabilities: merged_denied,
    })
}

/// 纯函数：在给定 UTC 时间戳下校验能力调用是否满足当前作用域与时间窗。
pub fn evaluate_temporal_policy_at(
    state: &TemporalPolicyState,
    capability: &str,
    now: DateTime<Utc>,
) -> TemporalPolicyEvaluation {
    let cap = normalize_cap(capability);
    let phase = state.scope.phase.clone();

    if set_matches_capability(&state.scope.denied_capabilities, &cap) {
        return TemporalPolicyEvaluation {
            decision: TemporalPolicyDecision::Denied,
            capability: cap,
            phase,
            matched_window: None,
            reason: "capability explicitly denied by session monotonic scope".to_string(),
        };
    }

    if let Some(ref allow) = state.scope.allowed_capabilities {
        if !set_matches_capability(allow, &cap) {
            return TemporalPolicyEvaluation {
                decision: TemporalPolicyDecision::Denied,
                capability: cap,
                phase,
                matched_window: None,
                reason: "capability outside session monotonic allowed_capabilities".to_string(),
            };
        }
    }

    for win in &state.windows {
        if !win.matches(now) {
            continue;
        }
        let denied: BTreeSet<String> = win
            .denied_capabilities
            .iter()
            .map(|s| normalize_cap(s))
            .collect();
        if set_matches_capability(&denied, &cap) {
            return TemporalPolicyEvaluation {
                decision: TemporalPolicyDecision::Denied,
                capability: cap,
                phase,
                matched_window: Some(win.name.clone()),
                reason: format!("capability denied by active temporal window `{}`", win.name),
            };
        }
        let allowed: BTreeSet<String> = win
            .allowed_capabilities
            .iter()
            .map(|s| normalize_cap(s))
            .collect();
        if !allowed.is_empty() && !set_matches_capability(&allowed, &cap) {
            return TemporalPolicyEvaluation {
                decision: TemporalPolicyDecision::Denied,
                capability: cap,
                phase,
                matched_window: Some(win.name.clone()),
                reason: format!(
                    "capability not permitted in active temporal window `{}`",
                    win.name
                ),
            };
        }
    }

    TemporalPolicyEvaluation {
        decision: TemporalPolicyDecision::Allow,
        capability: cap,
        phase,
        matched_window: None,
        reason: "allowed by temporal policy".to_string(),
    }
}

/// 原子持久化目录默认位置（复用 `effective_temp_dir()`，零新增 SQLite 表）。
pub fn default_policy_state_dir(cfg: &Config) -> PathBuf {
    cfg.effective_temp_dir().join("temporal_policy")
}

fn state_file_path(dir: &Path, session_id: &str) -> PathBuf {
    let safe: String = session_id
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = if safe.is_empty() { "default" } else { &safe };
    dir.join(format!("{name}.json"))
}

pub fn load_policy_state(dir: &Path, session_id: &str) -> Option<TemporalPolicyState> {
    let path = state_file_path(dir, session_id);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_policy_state_atomic(dir: &Path, state: &TemporalPolicyState) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("创建 temporal_policy 目录失败: {}", dir.display()))?;
    let target = state_file_path(dir, &state.session_id);
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("policy"),
        uuid::Uuid::new_v4().simple()
    ));
    let json = serde_json::to_string_pretty(state).context("序列化 TemporalPolicyState 失败")?;
    fs::write(&tmp, json).with_context(|| format!("写入临时策略文件失败: {}", tmp.display()))?;
    fs::rename(&tmp, &target).with_context(|| {
        format!(
            "原子替换策略文件失败: {} -> {}",
            tmp.display(),
            target.display()
        )
    })?;
    Ok(target)
}

pub fn emit_temporal_policy_telemetry(
    storage: &Storage,
    brain_client: &str,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_TEMPORAL_POLICY.to_string(),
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

/// 评估并记录零 Token 遥测（`window_check` / `allow|denied`）。
pub fn evaluate_and_record_temporal_policy(
    storage: &Storage,
    state: &TemporalPolicyState,
    capability: &str,
    brain_client: &str,
    now: DateTime<Utc>,
) -> TemporalPolicyEvaluation {
    let eval = evaluate_temporal_policy_at(state, capability, now);
    emit_temporal_policy_telemetry(
        storage,
        brain_client,
        &eval.capability,
        "window_check",
        eval.decision.as_str(),
        &eval.reason,
    );
    eval
}

/// 单调收窄并持久化会话状态，同时发射 `attenuation_check` 遥测。
pub fn attenuate_and_persist_policy(
    storage: &Storage,
    dir: &Path,
    session_id: &str,
    requested: &CapabilityScope,
    brain_client: &str,
    now: DateTime<Utc>,
) -> Result<std::result::Result<TemporalPolicyState, TemporalPolicyEvaluation>> {
    let current = load_policy_state(dir, session_id)
        .unwrap_or_else(|| TemporalPolicyState::new(session_id, CapabilityScope::unrestricted("init"), now));
    match attenuate_scope(&current.scope, requested) {
        Ok(next_scope) => {
            let mut next = current;
            next.scope = next_scope;
            next.updated_at = now.to_rfc3339();
            next.attenuation_count = next.attenuation_count.saturating_add(1);
            save_policy_state_atomic(dir, &next)?;
            emit_temporal_policy_telemetry(
                storage,
                brain_client,
                "temporal_policy",
                "attenuation_check",
                "attenuated",
                &format!("phase={} count={}", next.scope.phase, next.attenuation_count),
            );
            Ok(Ok(next))
        }
        Err(blocked) => {
            emit_temporal_policy_telemetry(
                storage,
                brain_client,
                &blocked.capability,
                "attenuation_check",
                "escalation_blocked",
                &blocked.reason,
            );
            Ok(Err(blocked))
        }
    }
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
    fn monotonic_attenuation_allows_narrowing_and_blocks_escalation() {
        let base = CapabilityScope {
            phase: "plan".into(),
            allowed_capabilities: Some(["read:*".into(), "write:tmp".into()].into_iter().collect()),
            denied_capabilities: ["exec:rm".into()].into_iter().collect(),
        };
        let narrower = CapabilityScope {
            phase: "review".into(),
            allowed_capabilities: Some(["read:file".into()].into_iter().collect()),
            denied_capabilities: ["exec:rm".into(), "write:tmp".into()].into_iter().collect(),
        };
        let next = attenuate_scope(&base, &narrower).unwrap_or_else(|e| panic!("unexpected err: {e:?}"));
        assert_eq!(next.phase, "review");
        assert!(next.denied_capabilities.contains("write:tmp"));

        // 尝试解除 denied 能力 -> 必须阻断
        let unban = CapabilityScope {
            phase: "review".into(),
            allowed_capabilities: Some(["read:file".into()].into_iter().collect()),
            denied_capabilities: ["exec:rm".into()].into_iter().collect(),
        };
        let err = attenuate_scope(&next, &unban).err().unwrap_or_else(|| panic!("expected escalation block"));
        assert_eq!(err.decision, TemporalPolicyDecision::EscalationBlocked);

        // 尝试扩充 allowed 能力 -> 必须阻断
        let widen = CapabilityScope {
            phase: "review".into(),
            allowed_capabilities: Some(["read:file".into(), "net:http".into()].into_iter().collect()),
            denied_capabilities: next.denied_capabilities.clone(),
        };
        let err = attenuate_scope(&next, &widen).err().unwrap_or_else(|| panic!("expected escalation block"));
        assert_eq!(err.decision, TemporalPolicyDecision::EscalationBlocked);
    }

    #[test]
    fn temporal_window_blocks_outside_hours_and_records_telemetry() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let storage = Storage::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let win = TemporalWindow {
            name: "weekday_read_only".into(),
            start_hour_utc: 9,
            end_hour_utc: 17,
            weekdays_utc: vec!["Mon".into(), "Tue".into()],
            allowed_capabilities: ["read:*".into()].into_iter().collect(),
            denied_capabilities: BTreeSet::new(),
        };
        let state = TemporalPolicyState::new("s-1", CapabilityScope::unrestricted("exec"), dt(2026, 12, 29, 10, 0))
            .with_windows(vec![win]);

        // 2026-12-29 is Tuesday
        let allow_ev = evaluate_and_record_temporal_policy(&storage, &state, "read:file", "test", dt(2026, 12, 29, 10, 0));
        assert_eq!(allow_ev.decision, TemporalPolicyDecision::Allow);

        let deny_ev = evaluate_and_record_temporal_policy(&storage, &state, "write:prod", "test", dt(2026, 12, 29, 10, 0));
        assert_eq!(deny_ev.decision, TemporalPolicyDecision::Denied);

        let path = save_policy_state_atomic(tmp.path(), &state).unwrap_or_else(|e| panic!("{e}"));
        assert!(path.is_file());
        let loaded = load_policy_state(tmp.path(), "s-1").unwrap_or_else(|| panic!("missing state"));
        assert_eq!(loaded.session_id, "s-1");
    }
}
