//! RFC 41: 本地冷却、静默与跨版本回归状态账本 (`issue_flywheel_state`)
//!
//! - 0 新 SQLite 表：复用 `kernel_event_log(stream = "issue_flywheel_state")`；
//! - 防止同一 `ab-fp:<12hex>` 指纹反复刷屏，并在版本升级后自动识别 `[Regression]` 与衰减率。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{extract_minor_version, skeletonize_text};
use crate::benchmark::provenance::sha256_hex;
use crate::config::home_dir;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const ISSUE_FLYWHEEL_STATE_STREAM: &str = "issue_flywheel_state";
pub const DEFAULT_ISSUE_COOLDOWN_DAYS: i64 = 14;
const EVENT_ISSUE_STATE_MARKED: &str = "issue_state.marked";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueMarkStatus {
    Reported,
    CommentedPlusOne,
    Muted,
    Reset,
}

impl IssueMarkStatus {
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "reported" => Some(Self::Reported),
            "commented_plus_one" | "commented" | "plus_one" => Some(Self::CommentedPlusOne),
            "muted" | "mute" | "ignored" => Some(Self::Muted),
            "reset" | "clear" | "unmute" => Some(Self::Reset),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reported => "reported",
            Self::CommentedPlusOne => "commented_plus_one",
            Self::Muted => "muted",
            Self::Reset => "reset",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssueLedgerEntry {
    pub fingerprint: String,
    pub status: String,
    pub reported_version: String,
    pub reported_minor_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_url: Option<String>,
    #[serde(default)]
    pub note: String,
    pub cooldown_days: i64,
    pub updated_at: String,
}

impl IssueLedgerEntry {
    pub fn new(
        fingerprint: impl Into<String>,
        status: IssueMarkStatus,
        version: &str,
        issue_number: Option<u64>,
        issue_url: Option<String>,
        note: &str,
        cooldown_days: i64,
    ) -> Self {
        let home = Some(home_dir());
        let (safe_note, _) = skeletonize_text(note, home.as_deref(), &[]);
        let safe_url = issue_url
            .map(|u| u.trim().to_string())
            .filter(|u| u.starts_with("https://github.com/") || u.starts_with("https://"));
        Self {
            fingerprint: fingerprint.into().trim().to_string(),
            status: status.as_str().to_string(),
            reported_version: version.trim().to_string(),
            reported_minor_version: extract_minor_version(version),
            issue_number,
            issue_url: safe_url,
            note: safe_note,
            cooldown_days: cooldown_days.clamp(1, 365),
            updated_at: Utc::now().to_rfc3339(),
        }
    }
}

/// 解析语义化版本 `(major, minor, patch)` 供回归比较
pub fn parse_semver_tuple(version: &str) -> (u32, u32, u32) {
    let clean = version.trim().trim_start_matches('v');
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// 将指纹状态变更追加写入 `kernel_event_log(stream = "issue_flywheel_state")`
pub fn record_issue_mark(storage: &Storage, mut entry: IssueLedgerEntry) -> Result<IssueLedgerEntry> {
    if !entry.fingerprint.starts_with("ab-fp:") || entry.fingerprint.len() < 12 {
        bail!(
            "非法指纹 '{}': 必须以 'ab-fp:' 开头（如 ab-fp:1234567890ab）",
            entry.fingerprint
        );
    }
    let Some(parsed_status) = IssueMarkStatus::parse_str(&entry.status) else {
        bail!(
            "非法状态 '{}': 仅支持 reported | commented_plus_one | muted | reset",
            entry.status
        );
    };
    entry.status = parsed_status.as_str().to_string();
    let home = Some(home_dir());
    entry.note = skeletonize_text(&entry.note, home.as_deref(), &[]).0;
    entry.cooldown_days = entry.cooldown_days.clamp(1, 365);
    if entry.reported_version.trim().is_empty() {
        entry.reported_version = env!("CARGO_PKG_VERSION").to_string();
    }
    entry.reported_minor_version = extract_minor_version(&entry.reported_version);
    if entry.updated_at.trim().is_empty() {
        entry.updated_at = Utc::now().to_rfc3339();
    }

    let payload = serde_json::to_value(&entry).context("序列化 IssueLedgerEntry 失败")?;
    let payload_str = serde_json::to_string(&payload).unwrap_or_default();
    let ev = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ev_{}", Uuid::new_v4().simple()),
        stream: ISSUE_FLYWHEEL_STATE_STREAM.to_string(),
        event_type: EVENT_ISSUE_STATE_MARKED.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(entry.fingerprint.clone()),
        occurred_at: entry.updated_at.clone(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(ISSUE_FLYWHEEL_STATE_STREAM, &ev)
        .context("写入 issue_flywheel_state 事件流失败")?;
    Ok(entry)
}

/// 载入各指纹的最新账本状态（`reset` 会清除抑制态）
pub fn load_latest_issue_states(storage: &Storage) -> BTreeMap<String, IssueLedgerEntry> {
    let Ok(events) = storage.provider().event_query(&EventQueryFilter {
        stream: Some(ISSUE_FLYWHEEL_STATE_STREAM.to_string()),
        limit: 1000,
        ..Default::default()
    }) else {
        return BTreeMap::new();
    };
    let mut map: BTreeMap<String, IssueLedgerEntry> = BTreeMap::new();
    for ev in events {
        if ev.event_type != EVENT_ISSUE_STATE_MARKED {
            continue;
        }
        let Ok(entry) = serde_json::from_value::<IssueLedgerEntry>(ev.payload) else {
            continue;
        };
        if entry.fingerprint.is_empty() {
            continue;
        }
        let should_replace = map
            .get(&entry.fingerprint)
            .map(|prev| entry.updated_at >= prev.updated_at)
            .unwrap_or(true);
        if should_replace {
            map.insert(entry.fingerprint.clone(), entry);
        }
    }
    map.retain(|_, v| v.status != "reset");
    map
}

/// 判定候选在当前版本与时刻的报告状态：`new` | `reported_cooldown` | `muted` | `regression`
pub fn classify_candidate_report_state(
    latest: Option<&IssueLedgerEntry>,
    current_version: &str,
    _current_minor: &str,
    now: DateTime<Utc>,
) -> &'static str {
    let Some(entry) = latest else {
        return "new";
    };
    match entry.status.as_str() {
        "reset" => "new",
        "muted" => "muted",
        "reported" | "commented_plus_one" => {
            if parse_semver_tuple(current_version) > parse_semver_tuple(&entry.reported_version) {
                return "regression";
            }
            if let Ok(ts) = DateTime::parse_from_rfc3339(&entry.updated_at) {
                let elapsed = now.signed_duration_since(ts.with_timezone(&Utc));
                if elapsed < Duration::days(entry.cooldown_days.max(1)) {
                    return "reported_cooldown";
                }
            }
            "new"
        }
        _ => "new",
    }
}

/// 统计旧版本已提报指纹在当前版本窗口内的衰减率 `(decayed, prior_reported, rate)`
pub fn compute_post_upgrade_decay(
    states: &BTreeMap<String, IssueLedgerEntry>,
    active_fingerprints: &BTreeSet<String>,
    current_version: &str,
) -> (usize, usize, f64) {
    let cur = parse_semver_tuple(current_version);
    let mut prior_reported = 0usize;
    let mut decayed = 0usize;
    for (fp, entry) in states {
        if !matches!(entry.status.as_str(), "reported" | "commented_plus_one") {
            continue;
        }
        if parse_semver_tuple(&entry.reported_version) < cur {
            prior_reported += 1;
            if !active_fingerprints.contains(fp) {
                decayed += 1;
            }
        }
    }
    let rate = if prior_reported == 0 {
        0.0
    } else {
        decayed as f64 / prior_reported as f64
    };
    (decayed, prior_reported, rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine_handles_cooldown_mute_and_upgrade_regression() {
        let now = Utc::now();
        let entry = IssueLedgerEntry {
            fingerprint: "ab-fp:abcdef012345".into(),
            status: "reported".into(),
            reported_version: "1.5.0".into(),
            reported_minor_version: "1.5".into(),
            issue_number: Some(42),
            issue_url: Some("https://github.com/digoal/agent-body/issues/42".into()),
            note: "tracked".into(),
            cooldown_days: 14,
            updated_at: (now - Duration::days(2)).to_rfc3339(),
        };
        assert_eq!(
            classify_candidate_report_state(Some(&entry), "1.5.0", "1.5", now),
            "reported_cooldown"
        );
        assert_eq!(
            classify_candidate_report_state(Some(&entry), "1.6.0", "1.6", now),
            "regression"
        );
        let expired = IssueLedgerEntry {
            updated_at: (now - Duration::days(15)).to_rfc3339(),
            ..entry.clone()
        };
        assert_eq!(
            classify_candidate_report_state(Some(&expired), "1.5.0", "1.5", now),
            "new"
        );
        let muted = IssueLedgerEntry {
            status: "muted".into(),
            ..entry
        };
        assert_eq!(
            classify_candidate_report_state(Some(&muted), "1.6.0", "1.6", now),
            "muted"
        );
    }

    #[test]
    fn post_upgrade_decay_counts_resolved_prior_fingerprints() {
        let mut states = BTreeMap::new();
        states.insert(
            "ab-fp:111111111111".into(),
            IssueLedgerEntry {
                fingerprint: "ab-fp:111111111111".into(),
                status: "reported".into(),
                reported_version: "1.5.0".into(),
                reported_minor_version: "1.5".into(),
                issue_number: None,
                issue_url: None,
                note: String::new(),
                cooldown_days: 14,
                updated_at: Utc::now().to_rfc3339(),
            },
        );
        states.insert(
            "ab-fp:222222222222".into(),
            IssueLedgerEntry {
                fingerprint: "ab-fp:222222222222".into(),
                status: "commented_plus_one".into(),
                reported_version: "1.5.1".into(),
                reported_minor_version: "1.5".into(),
                issue_number: None,
                issue_url: None,
                note: String::new(),
                cooldown_days: 14,
                updated_at: Utc::now().to_rfc3339(),
            },
        );
        let mut active = BTreeSet::new();
        active.insert("ab-fp:222222222222".into());
        let (decayed, prior, rate) = compute_post_upgrade_decay(&states, &active, "1.6.0");
        assert_eq!((decayed, prior), (1, 2));
        assert!((rate - 0.5).abs() < 1e-9);
    }
}
