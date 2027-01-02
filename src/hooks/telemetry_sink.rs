//! Hook 层轻量遥测沉降器（复用既有 `kernel_event_log` 表，`stream = "hook_telemetry"`）
//!
//! 零新增表、零新增 SPI 方法、零新增 MCP 工具。

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::benchmark::provenance::sha256_hex;
use crate::config::Config;
use crate::hooks::prescription::{is_test_binary, truncate_utf8_bytes};
use crate::hooks::token_audit_helpers::estimate_tokens;
use crate::scanner::redactor::SecretRedactor;
use crate::storage::sqlite_provider::SqliteStorageProvider;
use crate::storage::{EventLogStore, Storage};

pub const HOOK_TELEMETRY_STREAM: &str = "hook_telemetry";
pub const HOOK_TELEMETRY_SOURCE: &str = "agent-body:hooks";
const HOOK_TELEMETRY_BUSY_TIMEOUT_MS: u64 = 250;
const MAX_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HookTelemetryEvent {
    pub kind: String,
    pub brain_client: String,
    pub tool_name: String,
    pub action_kind: String,
    pub raw_bytes: u64,
    pub out_bytes: u64,
    pub saved_bytes: u64,
    pub est_tokens_saved: u64,
    pub exit_code: Option<i32>,
    pub outcome: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredHookTelemetryEvent {
    pub event_id: String,
    pub occurred_at: String,
    pub event: HookTelemetryEvent,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HookTelemetrySummary {
    pub total_events: usize,
    pub by_kind: BTreeMap<String, usize>,
    pub by_brain_client: BTreeMap<String, usize>,
    pub total_raw_bytes: u64,
    pub total_out_bytes: u64,
    pub total_saved_bytes: u64,
    pub total_est_tokens_saved: u64,
    pub distill_events: usize,
    pub read_ledger_events: usize,
    pub token_guard_events: usize,
    pub prescription_events: usize,
}

/// 递归清洗 JSON 载荷中所有字符串值，确保落库 `kernel_event_log` 与摘要计算前无明文凭据残留。
pub(crate) fn redact_json_value(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::String(s) => {
            *s = SecretRedactor::redact_preserving_newlines(s);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_value(item);
            }
        }
        serde_json::Value::Object(map) => {
            for val in map.values_mut() {
                redact_json_value(val);
            }
        }
        _ => {}
    }
}

pub(crate) fn build_record(ev: &HookTelemetryEvent) -> Result<KernelEventRecord> {
    let mut payload = serde_json::to_value(ev).context("序列化 Hook 遥测事件失败")?;
    redact_json_value(&mut payload);
    let payload_str = serde_json::to_string(&payload).context("编码 Hook 遥测载荷失败")?;
    let entity_id = (!ev.tool_name.trim().is_empty())
        .then(|| SecretRedactor::redact_preserving_newlines(&ev.tool_name));
    Ok(KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ht-{}-{}", ev.kind, uuid::Uuid::new_v4().simple()),
        stream: HOOK_TELEMETRY_STREAM.to_string(),
        event_type: format!("hook.telemetry.{}", ev.kind),
        source_ext: HOOK_TELEMETRY_SOURCE.to_string(),
        entity_id,
        occurred_at: chrono::Utc::now().to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    })
}

/// 将单条 Hook 遥测事件追加写入 `kernel_event_log`（`stream = "hook_telemetry"`）。
pub fn record_hook_telemetry(storage: &Storage, ev: &HookTelemetryEvent) -> Result<()> {
    let record = build_record(ev)?;
    storage.provider().event_append(HOOK_TELEMETRY_STREAM, &record)
}

/// 在已持有 `Storage` 的慢路径中以尽力而为方式记录遥测事件。
pub fn record_hook_telemetry_with_storage_best_effort(storage: &Storage, ev: &HookTelemetryEvent) {
    if let Err(err) = record_hook_telemetry(storage, ev) {
        eprintln!("[HookTelemetry][WARN] 写入遥测事件失败 ({}): {}", ev.kind, err);
    }
}

fn resolve_best_effort_db_path() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("AGENT_BODY_DB_PATH") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            return p.is_file().then_some(p);
        }
    }
    let cfg = Config::load_effective_or_default();
    let provider = cfg.storage.provider.trim();
    if !provider.is_empty() && !provider.eq_ignore_ascii_case("sqlite") {
        return None;
    }
    cfg.db_path.is_file().then_some(cfg.db_path)
}

/// 尽力而为写入 Hook 遥测事件；测试二进制默认跳过，缺失 DB 文件时不创建新库。
pub fn record_hook_telemetry_best_effort(ev: &HookTelemetryEvent) {
    if is_test_binary() && std::env::var_os("AGENT_BODY_ENABLE_HOOK_TELEMETRY_IN_TEST").is_none() {
        return;
    }
    let Some(db_path) = resolve_best_effort_db_path() else {
        return;
    };
    let record = match build_record(ev) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("[HookTelemetry][WARN] 构造遥测记录失败 ({}): {}", ev.kind, err);
            return;
        }
    };
    let provider = match SqliteStorageProvider::open_with_busy_timeout(&db_path, HOOK_TELEMETRY_BUSY_TIMEOUT_MS) {
        Ok(p) => p,
        Err(err) => return eprintln!("[HookTelemetry][WARN] 打开遥测库失败 ({:?}): {}", db_path, err),
    };
    if let Err(err) = provider.event_append(HOOK_TELEMETRY_STREAM, &record) {
        eprintln!("[HookTelemetry][WARN] 追加遥测记录失败 ({}): {}", ev.kind, err);
    }
}

fn safe_detail(detail: &str) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(detail.trim());
    truncate_utf8_bytes(&redacted, MAX_DETAIL_BYTES)
}

fn record_saving_best_effort(kind: &str, brain_client: &str, tool_name: &str, action_kind: &str, saved_bytes: u64, outcome: &str, detail: &str) {
    record_hook_telemetry_best_effort(&HookTelemetryEvent {
        kind: kind.to_string(),
        brain_client: brain_client.to_string(),
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: saved_bytes,
        out_bytes: 0,
        saved_bytes,
        est_tokens_saved: estimate_tokens(saved_bytes),
        exit_code: None,
        outcome: outcome.to_string(),
        detail: safe_detail(detail),
    });
}

/// 记录 `distill` 压缩结果（尽力而为，不阻断命令输出与退出码）。
pub fn record_distill_best_effort(action_kind: &str, raw_bytes: u64, out_bytes: u64, exit_code: Option<i32>, outcome: &str, detail: &str) {
    let client = std::env::var("AGENT_BODY_CLIENT").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "cli".to_string());
    let saved_bytes = raw_bytes.saturating_sub(out_bytes);
    record_hook_telemetry_best_effort(&HookTelemetryEvent {
        kind: "distill".to_string(),
        brain_client: client,
        tool_name: "distill".to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes,
        out_bytes,
        saved_bytes,
        est_tokens_saved: estimate_tokens(saved_bytes),
        exit_code,
        outcome: outcome.to_string(),
        detail: safe_detail(detail),
    });
}

/// 记录 `read_ledger` 命中/裁剪/阻断/骨架导览事件（尽力而为）。
pub fn record_read_ledger_best_effort(brain_client: &str, tool_name: &str, action_kind: &str, saved_bytes: u64, outcome: &str, detail: &str) {
    record_saving_best_effort("read_ledger", brain_client, tool_name, action_kind, saved_bytes, outcome, detail);
}

/// 记录 `token_guard` 改写/拦截事件（尽力而为）。
pub fn record_token_guard_best_effort(brain_client: &str, tool_name: &str, action_kind: &str, saved_bytes: u64, outcome: &str, detail: &str) {
    record_saving_best_effort("token_guard", brain_client, tool_name, action_kind, saved_bytes, outcome, detail);
}

#[allow(clippy::too_many_arguments)]
fn build_feature_event(kind: &str, brain_client: &str, tool_name: &str, action_kind: &str, raw_bytes: u64, out_bytes: u64, outcome: &str, detail: &str) -> HookTelemetryEvent {
    let saved_bytes = raw_bytes.saturating_sub(out_bytes);
    HookTelemetryEvent {
        kind: kind.to_string(),
        brain_client: brain_client.to_string(),
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes,
        out_bytes,
        saved_bytes,
        est_tokens_saved: estimate_tokens(saved_bytes),
        exit_code: None,
        outcome: outcome.to_string(),
        detail: safe_detail(detail),
    }
}

/// 尽力而为记录通用特征遥测事件（零新表、零额外 Token，测试二进制默认跳过）。
pub fn record_feature_event_best_effort(kind: &str, brain_client: &str, tool_name: &str, action_kind: &str, outcome: &str, detail: &str) {
    let ev = build_feature_event(kind, brain_client, tool_name, action_kind, 0, 0, outcome, detail);
    record_hook_telemetry_best_effort(&ev);
}

/// 在已持有 `Storage` 的路径中尽力而为记录通用特征遥测事件。
pub fn record_feature_event_with_storage_best_effort(storage: &Storage, kind: &str, brain_client: &str, tool_name: &str, action_kind: &str, outcome: &str, detail: &str) {
    let ev = build_feature_event(kind, brain_client, tool_name, action_kind, 0, 0, outcome, detail);
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

/// 在已持有 `Storage` 的路径中记录携带字节统计的特征遥测事件。
#[allow(clippy::too_many_arguments)]
pub fn record_feature_event_bytes_with_storage_best_effort(storage: &Storage, kind: &str, brain_client: &str, tool_name: &str, action_kind: &str, raw_bytes: u64, out_bytes: u64, outcome: &str, detail: &str) {
    let ev = build_feature_event(kind, brain_client, tool_name, action_kind, raw_bytes, out_bytes, outcome, detail);
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

/// 读取最近 `hook_telemetry` 原始事件列表（可选按 `kind` 与 `since_iso` 过滤，供记分卡/测试复用）。
pub fn load_recent_hook_telemetry_events(storage: &Storage, kind: Option<&str>, since_iso: Option<&str>, limit: usize) -> Vec<StoredHookTelemetryEvent> {
    let filter = EventQueryFilter {
        stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
        since_iso: since_iso.map(str::to_string),
        limit: 0,
        ..Default::default()
    };
    let records = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[HookTelemetry][WARN] 加载遥测事件失败: {}", err);
            return Vec::new();
        }
    };
    let kind_filter = kind.map(str::trim).filter(|s| !s.is_empty());
    let mut matched: Vec<StoredHookTelemetryEvent> = records
        .into_iter()
        .filter(|rec| since_iso.is_none_or(|since| matches_since(&rec.occurred_at, since)))
        .filter_map(|rec| {
            let ev = serde_json::from_value::<HookTelemetryEvent>(rec.payload).ok()?;
            if let Some(k) = kind_filter {
                if ev.kind != k {
                    return None;
                }
            }
            Some(StoredHookTelemetryEvent {
                event_id: rec.event_id,
                occurred_at: rec.occurred_at,
                event: ev,
            })
        })
        .collect();
    if limit > 0 && matched.len() > limit {
        let start = matched.len().saturating_sub(limit);
        matched = matched.split_off(start);
    }
    matched
}

fn matches_since(occurred_at: &str, since_iso: &str) -> bool {
    match (
        chrono::DateTime::parse_from_rfc3339(occurred_at),
        chrono::DateTime::parse_from_rfc3339(since_iso),
    ) {
        (Ok(ev_ts), Ok(since_ts)) => ev_ts >= since_ts,
        _ => occurred_at >= since_iso,
    }
}

/// 聚合 `hook_telemetry` 事件流摘要（按时间下界精确过滤，并保留最近 `limit` 条）。
pub fn summarize_hook_telemetry(
    storage: &Storage,
    since_iso: Option<&str>,
    limit: usize,
) -> HookTelemetrySummary {
    let filter = EventQueryFilter {
        stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
        since_iso: since_iso.map(str::to_string),
        limit: 0,
        ..Default::default()
    };
    let records = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[HookTelemetry][WARN] 查询遥测事件失败: {}", err);
            return HookTelemetrySummary::default();
        }
    };
    let filtered: Vec<_> = records
        .into_iter()
        .filter(|rec| since_iso.is_none_or(|since| matches_since(&rec.occurred_at, since)))
        .collect();
    let start = if limit > 0 { filtered.len().saturating_sub(limit) } else { 0 };
    let mut summary = HookTelemetrySummary::default();
    for rec in filtered.into_iter().skip(start) {
        let Ok(ev) = serde_json::from_value::<HookTelemetryEvent>(rec.payload) else {
            continue;
        };
        summary.total_events += 1;
        *summary.by_kind.entry(ev.kind.clone()).or_insert(0) += 1;
        *summary.by_brain_client.entry(ev.brain_client.clone()).or_insert(0) += 1;
        summary.total_raw_bytes = summary.total_raw_bytes.saturating_add(ev.raw_bytes);
        summary.total_out_bytes = summary.total_out_bytes.saturating_add(ev.out_bytes);
        summary.total_saved_bytes = summary.total_saved_bytes.saturating_add(ev.saved_bytes);
        summary.total_est_tokens_saved = summary.total_est_tokens_saved.saturating_add(ev.est_tokens_saved);
        match ev.kind.as_str() {
            "distill" => summary.distill_events += 1,
            "read_ledger" => summary.read_ledger_events += 1,
            "token_guard" => summary.token_guard_events += 1,
            "prescription" => summary.prescription_events += 1,
            _ => {}
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event(kind: &str, client: &str, raw: u64, out: u64, saved: u64) -> HookTelemetryEvent {
        HookTelemetryEvent {
            kind: kind.to_string(),
            brain_client: client.to_string(),
            tool_name: if kind == "distill" { "distill" } else { "read_file" }.to_string(),
            action_kind: "unit_test".to_string(),
            raw_bytes: raw,
            out_bytes: out,
            saved_bytes: saved,
            est_tokens_saved: estimate_tokens(saved),
            exit_code: (kind == "distill").then_some(0),
            outcome: "hit".to_string(),
            detail: "test event".to_string(),
        }
    }

    #[test]
    fn test_record_and_summarize_hook_telemetry() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        record_hook_telemetry(&storage, &sample_event("distill", "cli", 10_000, 2_000, 8_000))?;
        record_hook_telemetry(&storage, &sample_event("read_ledger", "claude", 2_400, 0, 2_400))?;
        record_hook_telemetry(&storage, &sample_event("token_guard", "agy", 1_600, 0, 1_600))?;
        record_hook_telemetry(&storage, &sample_event("prescription", "codex", 400, 400, 0))?;

        let summary = summarize_hook_telemetry(&storage, None, 0);
        assert_eq!(summary.total_events, 4);
        assert_eq!(summary.distill_events, 1);
        assert_eq!(summary.read_ledger_events, 1);
        assert_eq!(summary.token_guard_events, 1);
        assert_eq!(summary.prescription_events, 1);
        assert_eq!(summary.by_kind.get("distill"), Some(&1));
        assert_eq!(summary.by_brain_client.get("claude"), Some(&1));
        assert_eq!(summary.by_brain_client.get("agy"), Some(&1));
        assert_eq!(summary.total_raw_bytes, 14_400);
        assert_eq!(summary.total_out_bytes, 2_400);
        assert_eq!(summary.total_saved_bytes, 12_000);
        assert_eq!(
            summary.total_est_tokens_saved,
            estimate_tokens(8_000) + estimate_tokens(2_400) + estimate_tokens(1_600)
        );

        let raw_events = storage.provider().event_query(&EventQueryFilter {
            stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
            limit: 10,
            ..Default::default()
        })?;
        assert_eq!(raw_events.len(), 4);
        assert!(raw_events[0].event_id.starts_with("ht-distill-"));
        assert_eq!(raw_events[0].source_ext, HOOK_TELEMETRY_SOURCE);
        assert_eq!(raw_events[0].event_type, "hook.telemetry.distill");
        assert!(!raw_events[0].evidence_sha256.is_empty());

        let limited = summarize_hook_telemetry(&storage, None, 2);
        assert_eq!(limited.total_events, 2);
        assert_eq!(limited.token_guard_events, 1);
        assert_eq!(limited.prescription_events, 1);

        let future_since = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        assert_eq!(summarize_hook_telemetry(&storage, Some(&future_since), 0).total_events, 0);

        let past_since = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        assert_eq!(summarize_hook_telemetry(&storage, Some(&past_since), 0).total_events, 4);
        Ok(())
    }

    #[test]
    fn test_feature_event_with_storage_and_loader() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        record_feature_event_with_storage_best_effort(
            &storage,
            "preflight_edit",
            "agy",
            "edit_file",
            "pre_edit_hint",
            "hint_injected",
            "blast=4",
        );
        record_feature_event_bytes_with_storage_best_effort(
            &storage,
            "undo_checkpoint",
            "claude",
            "write_file",
            "capture",
            1024,
            0,
            "captured",
            "existed_before=true",
        );
        record_feature_event_with_storage_best_effort(
            &storage,
            "handoff_verify",
            "agy",
            "session_start",
            "git_verify",
            "likely_completed",
            "cp-auto-1",
        );

        let all = load_recent_hook_telemetry_events(&storage, None, None, 0);
        assert_eq!(all.len(), 3);
        let only_undo = load_recent_hook_telemetry_events(&storage, Some("undo_checkpoint"), None, 10);
        assert_eq!(only_undo.len(), 1);
        assert_eq!(only_undo[0].event.raw_bytes, 1024);
        assert_eq!(only_undo[0].event.outcome, "captured");
        assert!(only_undo[0].event_id.starts_with("ht-undo_checkpoint-"));

        let limited = load_recent_hook_telemetry_events(&storage, None, None, 2);
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].event.kind, "undo_checkpoint");
        assert_eq!(limited[1].event.kind, "handoff_verify");

        let future_since = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        assert!(load_recent_hook_telemetry_events(&storage, None, Some(&future_since), 0).is_empty());
        Ok(())
    }

    #[test]
    fn test_best_effort_skips_in_test_binary_by_default() {
        assert!(is_test_binary());
        if std::env::var_os("AGENT_BODY_ENABLE_HOOK_TELEMETRY_IN_TEST").is_some() {
            return;
        }
        if let Some(db_path) = resolve_best_effort_db_path() {
            let before = std::fs::metadata(&db_path).map(|m| (m.len(), m.modified().ok())).ok();
            record_hook_telemetry_best_effort(&sample_event("distill", "cli", 500, 100, 400));
            let after = std::fs::metadata(&db_path).map(|m| (m.len(), m.modified().ok())).ok();
            assert_eq!(before, after, "cargo test must not mutate live DB");
        } else {
            record_hook_telemetry_best_effort(&sample_event("distill", "cli", 500, 100, 400));
        }
    }

    #[test]
    fn test_telemetry_redacts_before_hashing_and_truncating() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ0ZWxlbTEyMzQ1Njc4OSJ9.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let mut ev = sample_event("token_guard", "claude", 100, 50, 50);
        ev.tool_name = format!("cmd:{jwt}");
        ev.detail = format!("{} {jwt}", "x".repeat(220));
        record_hook_telemetry(&storage, &ev)?;
        let records = storage.provider().event_query(&EventQueryFilter {
            stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
            limit: 5,
            ..Default::default()
        })?;
        assert_eq!(records.len(), 1);
        let rec = &records[0];
        let payload_str = serde_json::to_string(&rec.payload)?;
        assert!(!payload_str.contains("eyJzdWIi"));
        assert!(!rec.entity_id.as_deref().unwrap_or("").contains("eyJzdWIi"));
        assert_eq!(rec.evidence_sha256, sha256_hex(&payload_str));

        // Verify safe_detail redacts BEFORE truncating long payloads
        let long_detail = format!("{} postgresql://u:LongPwd99@db.local/app", "p".repeat(220));
        let truncated = safe_detail(&long_detail);
        assert!(!truncated.contains("LongPwd99"));
        Ok(())
    }
}
