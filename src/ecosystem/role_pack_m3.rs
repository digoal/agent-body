//! FDE 岗位包 M3：盲区飞轮 (`gaps`)、去敏结晶导出 (`export --sanitize`) 与零 Token 遥测。
//!
//! 严守零新增表与零顶层膨胀原则：
//! - 盲区信号复用 `kernel_event_log(stream="fde_gap_signal")`；
//! - 零 Token 遥测复用 `hook_telemetry(kind="fde_role_pack")`（供 `FEATURE_CATALOG` #23 评估）。

use std::collections::BTreeMap;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::ecosystem::role_pack_studio::get_role_graph_projection;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub use crate::ecosystem::role_pack_export::{
    audit_sanitized_export_dir, export_sanitized_role_pack, load_alias_map_file, RoleExportOptions,
    RoleExportReport,
};

pub const FDE_GAP_SIGNAL_STREAM: &str = "fde_gap_signal";
pub const TELEMETRY_KIND_FDE_ROLE_PACK: &str = "fde_role_pack";
const MAX_TELEMETRY_DETAIL_BYTES: usize = 240;
const MAX_GAP_TEXT_BYTES: usize = 360;

// ── Public Types ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GapBucket {
    pub key: String,
    pub count: usize,
    pub last_seen_at: String,
    #[serde(default)]
    pub sample_detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingSupersedesGap {
    pub source_id: String,
    pub target_id: String,
    pub evidence_tier: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleGapsReport {
    pub role_id: String,
    #[serde(default)]
    pub since: Option<String>,
    pub total_signals: usize,
    pub zero_hit_count: usize,
    pub guard_blocked_count: usize,
    pub handoff_escalated_count: usize,
    pub top_zero_hit_queries: Vec<GapBucket>,
    pub top_guard_blocks: Vec<GapBucket>,
    pub top_handoff_escalations: Vec<GapBucket>,
    pub pending_supersedes: Vec<PendingSupersedesGap>,
    pub recommendations: Vec<String>,
}

// ── Zero-Token Telemetry & Gap Signals ────────────────────────────────────────

pub fn emit_fde_role_telemetry(
    storage: &Storage,
    action_kind: &str,
    outcome: &str,
    role_id: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_FDE_ROLE_PACK.to_string(),
        brain_client: "agent-body".to_string(),
        tool_name: format!("role:{role_id}"),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_TELEMETRY_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

pub fn record_fde_gap_signal(
    storage: &Storage,
    role_id: &str,
    kind: &str,
    query_or_target: &str,
    detail: &str,
    meta: Value,
) -> Result<String> {
    let event_type = match kind {
        "zero_hit" | "guard_blocked" | "supersedes_conflict" | "handoff_escalated" => kind,
        other => bail!("不支持的 fde_gap_signal 类型: {other}"),
    };
    let clean_target = truncate_utf8_bytes(
        SecretRedactor::redact_preserving_newlines(query_or_target.trim()).trim(),
        MAX_GAP_TEXT_BYTES,
    );
    let clean_detail = truncate_utf8_bytes(
        SecretRedactor::redact_preserving_newlines(detail.trim()).trim(),
        MAX_GAP_TEXT_BYTES,
    );
    let now = Utc::now().to_rfc3339();
    let event_id = format!("fde-gap-{}", Uuid::new_v4());
    let payload = json!({
        "role_id": role_id,
        "kind": event_type,
        "target": clean_target,
        "detail": clean_detail,
        "meta": meta,
    });
    let payload_str = payload.to_string();
    let checksum = sha256_hex(&format!("{event_id}|{event_type}|{payload_str}"));
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: event_id.clone(),
        stream: FDE_GAP_SIGNAL_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(role_id.to_string()),
        occurred_at: now,
        payload,
        evidence_sha256: checksum,
        action: None,
    };
    storage
        .provider()
        .event_append(FDE_GAP_SIGNAL_STREAM, &rec)
        .context("写入 fde_gap_signal 失败")?;
    Ok(event_id)
}

// ── Gap Flywheel Aggregation ──────────────────────────────────────────────────

pub fn aggregate_role_gaps(
    storage: &Storage,
    role_id: &str,
    since: Option<&str>,
    limit: usize,
) -> Result<RoleGapsReport> {
    let since_dt = match since.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(
            DateTime::parse_from_rfc3339(raw)
                .map(|d| d.with_timezone(&Utc))
                .with_context(|| format!("--since 不是合法 RFC3339 时间戳: {raw}"))?,
        ),
        None => None,
    };
    let cap = limit.clamp(1, 100);
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(FDE_GAP_SIGNAL_STREAM.to_string()),
            event_type: None,
            source_ext: None,
            action_id: None,
            since_iso: since.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            until_iso: None,
            limit: 5000,
        })
        .context("读取 fde_gap_signal 失败")?;

    let mut zero_hit_map: BTreeMap<String, GapBucket> = BTreeMap::new();
    let mut blocked_map: BTreeMap<String, GapBucket> = BTreeMap::new();
    let mut handoff_map: BTreeMap<String, GapBucket> = BTreeMap::new();
    let mut total_signals = 0usize;
    let mut zero_hit_count = 0usize;
    let mut guard_blocked_count = 0usize;
    let mut handoff_escalated_count = 0usize;

    for ev in events {
        if let Some(min_dt) = since_dt {
            if let Ok(ev_dt) = DateTime::parse_from_rfc3339(&ev.occurred_at) {
                if ev_dt.with_timezone(&Utc) < min_dt {
                    continue;
                }
            }
        }
        let payload = &ev.payload;
        let ev_role = payload
            .get("role_id")
            .and_then(Value::as_str)
            .unwrap_or(ev.entity_id.as_deref().unwrap_or(""));
        if ev_role != role_id {
            continue;
        }
        let kind = payload
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or(ev.event_type.as_str());
        let target = payload
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("(empty)")
            .to_string();
        let detail = payload
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        total_signals += 1;

        let bucket_map = match kind {
            "zero_hit" => {
                zero_hit_count += 1;
                &mut zero_hit_map
            }
            "guard_blocked" => {
                guard_blocked_count += 1;
                &mut blocked_map
            }
            "handoff_escalated" => {
                handoff_escalated_count += 1;
                &mut handoff_map
            }
            _ => continue,
        };
        let entry = bucket_map.entry(target.clone()).or_insert_with(|| GapBucket {
            key: target,
            count: 0,
            last_seen_at: ev.occurred_at.clone(),
            sample_detail: detail.clone(),
        });
        entry.count += 1;
        if ev.occurred_at >= entry.last_seen_at {
            entry.last_seen_at = ev.occurred_at;
            if !detail.is_empty() {
                entry.sample_detail = detail;
            }
        }
    }

    let pending_supersedes = match get_role_graph_projection(storage, role_id) {
        Ok(proj) => proj
            .supersedes_edges
            .into_iter()
            .filter(|e| e.status == "pending_review")
            .map(|e| PendingSupersedesGap {
                source_id: e.source_id,
                target_id: e.target_id,
                evidence_tier: e.evidence_tier,
            })
            .collect(),
        Err(_) => Vec::new(),
    };

    let top_zero_hit_queries = sort_top_buckets(zero_hit_map, cap);
    let top_guard_blocks = sort_top_buckets(blocked_map, cap);
    let top_handoff_escalations = sort_top_buckets(handoff_map, cap);

    let mut recommendations = Vec::new();
    if let Some(first) = top_zero_hit_queries.first() {
        recommendations.push(format!(
            "优先补齐 '{}' 相关手册/SOP（0 命中 {} 次）",
            first.key, first.count
        ));
    }
    if let Some(first) = top_guard_blocks.first() {
        recommendations.push(format!(
            "核查高频拦截点 '{}'（触发 {} 次），完善操作前检查或替代只读流程",
            first.key, first.count
        ));
    }
    if !pending_supersedes.is_empty() {
        recommendations.push(format!(
            "存在 {} 条待确认 supersedes 冲突边，请在 Onboarding Studio 审核确认",
            pending_supersedes.len()
        ));
    }
    if let Some(first) = top_handoff_escalations.first() {
        recommendations.push(format!(
            "沉淀高频人工接管场景 '{}'（{} 次）为标准 SOP 与考题",
            first.key, first.count
        ));
    }

    Ok(RoleGapsReport {
        role_id: role_id.to_string(),
        since: since.map(|s| s.to_string()),
        total_signals,
        zero_hit_count,
        guard_blocked_count,
        handoff_escalated_count,
        top_zero_hit_queries,
        top_guard_blocks,
        top_handoff_escalations,
        pending_supersedes,
        recommendations,
    })
}

fn sort_top_buckets(map: BTreeMap<String, GapBucket>, limit: usize) -> Vec<GapBucket> {
    let mut items: Vec<GapBucket> = map.into_values().collect();
    items.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
    });
    items.truncate(limit);
    items
}
