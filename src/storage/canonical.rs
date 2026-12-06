use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use agent_body_sdk::{ActionEnvelope, EventQueryFilter, KernelEventRecord};

use crate::storage::capabilities::{AuditStore, EventLogStore};
use crate::storage::models::{AuditEventRecord, AuditQueryFilter};
use crate::storage::StorageProvider;

pub const CANONICAL_AUDIT_SOURCE: &str = "agent_body";
pub const CANONICAL_AUDIT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalAuditOrigin {
    Live,
    LegacyBackfill,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalAuditPayload {
    pub schema_version: u32,
    pub origin: CanonicalAuditOrigin,
    pub audit_record: AuditEventRecord,
    pub action_envelope: Option<ActionEnvelope>,
}

impl CanonicalAuditPayload {
    pub fn new(
        audit_record: AuditEventRecord,
        action_envelope: Option<ActionEnvelope>,
        origin: CanonicalAuditOrigin,
    ) -> Self {
        Self {
            schema_version: CANONICAL_AUDIT_SCHEMA_VERSION,
            origin,
            audit_record,
            action_envelope,
        }
    }
}

pub fn audit_event_to_kernel_event(
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
    origin: CanonicalAuditOrigin,
) -> Result<KernelEventRecord> {
    if let Some(action) = action {
        action.validate().map_err(anyhow::Error::msg)?;
        if action.trace_id != rec.trace_id {
            bail!("action trace_id 与审计记录 trace_id 不一致");
        }
    }
    let payload = CanonicalAuditPayload::new(rec.clone(), action.cloned(), origin);
    Ok(KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: rec.event_id.clone(),
        stream: "audit".to_string(),
        event_type: format!("audit.{}", rec.domain.to_ascii_lowercase()),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(rec.event_id.clone()),
        occurred_at: rec.created_at.clone(),
        payload: serde_json::to_value(payload)?,
        evidence_sha256: rec.evidence_sha256.clone(),
        action: action.cloned(),
    })
}

pub fn record_audit_event(
    provider: &dyn StorageProvider,
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
) -> Result<()> {
    let event = audit_event_to_kernel_event(rec, action, CanonicalAuditOrigin::Live)?;
    provider.event_append("audit", &event)
}

pub fn decode_audit_event(event: &KernelEventRecord) -> Result<Option<CanonicalAuditPayload>> {
    if event.source_ext != CANONICAL_AUDIT_SOURCE {
        return Ok(None);
    }
    event.validate().map_err(anyhow::Error::msg)?;
    let payload: CanonicalAuditPayload = serde_json::from_value(event.payload.clone())
        .context("解析旗舰规范审计事件载荷失败")?;
    if payload.schema_version != CANONICAL_AUDIT_SCHEMA_VERSION {
        bail!(
            "不支持的旗舰规范审计载荷版本: {}",
            payload.schema_version
        );
    }
    Ok(Some(payload))
}

pub fn load_canonical_audit_events(
    provider: &dyn StorageProvider,
) -> Result<Vec<CanonicalAuditPayload>> {
    let events = provider.event_query(&EventQueryFilter {
        stream: Some("audit".to_string()),
        source_ext: Some(CANONICAL_AUDIT_SOURCE.to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        if let Some(payload) = decode_audit_event(&event)? {
            out.push(payload);
        }
    }
    Ok(out)
}

/// 从规范审计流恢复尚未完成 completion 的 L2/L3 intent（默认构建可用，无需 kernel-runtime feature）
pub fn pending_audit_intents(
    provider: &dyn StorageProvider,
    limit: usize,
) -> Result<Vec<ActionEnvelope>> {
    let events = provider.event_query(&EventQueryFilter {
        stream: Some("audit".to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut pending = std::collections::BTreeMap::new();
    let mut completed = std::collections::HashSet::new();
    for event in events {
        let Some(action) = event.action else {
            continue;
        };
        let outcome = event
            .payload
            .get("outcome")
            .and_then(|v| v.as_str())
            .or_else(|| {
                event
                    .payload
                    .get("audit_record")
                    .and_then(|r| r.get("outcome"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("");
        if outcome == "intent" {
            pending.insert(action.action_id.clone(), action);
        } else {
            completed.insert(action.action_id.clone());
        }
    }
    let mut out = pending
        .into_iter()
        .filter_map(|(action_id, action)| (!completed.contains(&action_id)).then_some(action))
        .collect::<Vec<_>>();
    if limit > 0 {
        out.truncate(limit);
    }
    Ok(out)
}

const MARKER_EVENT_ID: &str = "canonical:audit:backfill:v1";
const BACKFILL_PROBE_LIMIT: usize = 8;

fn write_backfill_marker<P: EventLogStore + ?Sized>(
    provider: &P,
    legacy_events: usize,
    last_appended: usize,
) -> Result<()> {
    let marker = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: MARKER_EVENT_ID.to_string(),
        stream: "system".to_string(),
        event_type: "canonical.audit.backfill".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: None,
        occurred_at: chrono::Utc::now().to_rfc3339(),
        payload: serde_json::json!({
            "schema_version": CANONICAL_AUDIT_SCHEMA_VERSION,
            "legacy_events": legacy_events,
            "last_appended": last_appended,
        }),
        evidence_sha256: String::new(),
        action: None,
    };
    provider.event_replace_stream("system", CANONICAL_AUDIT_SOURCE, &[marker])?;
    Ok(())
}

pub fn backfill_legacy_audit(provider: &dyn StorageProvider) -> Result<usize> {
    backfill_legacy_audit_impl(provider)
}

pub(crate) fn backfill_legacy_audit_impl<P: AuditStore + EventLogStore + ?Sized>(
    provider: &P,
) -> Result<usize> {
    if let Some(marker) = provider.event_get(MARKER_EVENT_ID)? {
        let tail = provider.query_audit_events(&AuditQueryFilter {
            limit: BACKFILL_PROBE_LIMIT,
            ..Default::default()
        })?;
        if tail.is_empty() {
            return Ok(0);
        }

        let mut missing_rev = Vec::new();
        for rec in &tail {
            if provider.event_get(&rec.event_id)?.is_none() {
                missing_rev.push(rec);
            }
        }
        if missing_rev.is_empty() {
            return Ok(0);
        }

        // Fast-path incremental catchup when newer events appeared after marker
        // without scanning the entire audit_events / kernel_event_log tables.
        // Fall back to full scan if all probe rows are unprojected and more rows may exist.
        let need_full_scan =
            missing_rev.len() == tail.len() && tail.len() >= BACKFILL_PROBE_LIMIT;
        if !need_full_scan {
            let mut appended = 0usize;
            for rec in missing_rev.into_iter().rev() {
                let event =
                    audit_event_to_kernel_event(rec, None, CanonicalAuditOrigin::LegacyBackfill)?;
                provider.event_append("audit", &event)?;
                appended += 1;
            }
            let prev_total = marker
                .payload
                .get("legacy_events")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            write_backfill_marker(provider, prev_total.saturating_add(appended), appended)?;
            return Ok(appended);
        }
    }

    let audits = provider.list_all_audit_events()?;
    let existing = provider.event_query(&EventQueryFilter {
        stream: Some("audit".to_string()),
        source_ext: Some(CANONICAL_AUDIT_SOURCE.to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut seen = existing
        .into_iter()
        .map(|event| event.event_id)
        .collect::<std::collections::HashSet<_>>();
    let mut appended = 0usize;
    for rec in &audits {
        if !seen.insert(rec.event_id.clone()) {
            continue;
        }
        let event = audit_event_to_kernel_event(rec, None, CanonicalAuditOrigin::LegacyBackfill)?;
        provider.event_append("audit", &event)?;
        appended += 1;
    }
    if appended > 0 || provider.event_get(MARKER_EVENT_ID)?.is_none() {
        write_backfill_marker(provider, audits.len(), appended)?;
    }
    Ok(appended)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;

    struct CountingAuditEventSpy {
        audits: Vec<AuditEventRecord>,
        events: Mutex<HashMap<String, KernelEventRecord>>,
        list_all_calls: AtomicUsize,
        event_query_calls: AtomicUsize,
        query_audit_calls: AtomicUsize,
        event_get_calls: AtomicUsize,
    }

    impl CountingAuditEventSpy {
        fn new(audits: Vec<AuditEventRecord>) -> Self {
            Self {
                audits,
                events: Mutex::new(HashMap::new()),
                list_all_calls: AtomicUsize::new(0),
                event_query_calls: AtomicUsize::new(0),
                query_audit_calls: AtomicUsize::new(0),
                event_get_calls: AtomicUsize::new(0),
            }
        }

        fn reset_counts(&self) {
            self.list_all_calls.store(0, Ordering::SeqCst);
            self.event_query_calls.store(0, Ordering::SeqCst);
            self.query_audit_calls.store(0, Ordering::SeqCst);
            self.event_get_calls.store(0, Ordering::SeqCst);
        }
    }

    impl AuditStore for CountingAuditEventSpy {
        fn query_audit_events(&self, filter: &AuditQueryFilter) -> Result<Vec<AuditEventRecord>> {
            self.query_audit_calls.fetch_add(1, Ordering::SeqCst);
            let mut rows = self.audits.clone();
            rows.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            let lim = if filter.limit == 0 { 50 } else { filter.limit };
            rows.truncate(lim);
            Ok(rows)
        }

        fn list_all_audit_events(&self) -> Result<Vec<AuditEventRecord>> {
            self.list_all_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.audits.clone())
        }
    }

    impl EventLogStore for CountingAuditEventSpy {
        fn event_append(&self, _stream: &str, event: &KernelEventRecord) -> Result<()> {
            self.events
                .lock()
                .expect("lock")
                .insert(event.event_id.clone(), event.clone());
            Ok(())
        }

        fn event_get(&self, event_id: &str) -> Result<Option<KernelEventRecord>> {
            self.event_get_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.events.lock().expect("lock").get(event_id).cloned())
        }

        fn event_query(&self, _filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
            self.event_query_calls.fetch_add(1, Ordering::SeqCst);
            let events = self.events.lock().expect("lock");
            Ok(events
                .values()
                .filter(|e| e.stream == "audit" && e.source_ext == CANONICAL_AUDIT_SOURCE)
                .cloned()
                .collect())
        }

        fn event_replace_stream(
            &self,
            _stream: &str,
            _source_ext: &str,
            events: &[KernelEventRecord],
        ) -> Result<usize> {
            let mut map = self.events.lock().expect("lock");
            for ev in events {
                map.insert(ev.event_id.clone(), ev.clone());
            }
            Ok(events.len())
        }
    }

    fn sample_audit(id: &str, ts: &str) -> AuditEventRecord {
        AuditEventRecord {
            event_id: id.to_string(),
            trace_id: format!("trace-{id}"),
            session_id: "sess-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "cli_user".to_string(),
            actor_id: "tester".to_string(),
            source_channel: "cli".to_string(),
            category: "asset_op".to_string(),
            action: "scan".to_string(),
            target_type: "file".to_string(),
            target_id: format!("/tmp/{id}"),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 10,
            evidence_sha256: "0".repeat(64),
            created_at: ts.to_string(),
        }
    }

    #[test]
    fn test_backfill_legacy_audit_o1_steady_state_and_gap_recovery() {
        let mut spy = CountingAuditEventSpy::new(vec![
            sample_audit("a1", "2026-12-04T00:00:01+00:00"),
            sample_audit("a2", "2026-12-04T00:00:02+00:00"),
            sample_audit("a3", "2026-12-04T00:00:03+00:00"),
        ]);

        // Initial cold run (no marker): falls back to full scan and seeds marker.
        assert_eq!(backfill_legacy_audit_impl(&spy).expect("cold backfill"), 3);
        assert_eq!(spy.list_all_calls.load(Ordering::SeqCst), 1);
        assert_eq!(spy.event_query_calls.load(Ordering::SeqCst), 1);

        // Steady-state rerun: must stay O(1) with 0 full-table scans.
        spy.reset_counts();
        assert_eq!(backfill_legacy_audit_impl(&spy).expect("steady backfill"), 0);
        assert_eq!(spy.list_all_calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.event_query_calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.query_audit_calls.load(Ordering::SeqCst), 1);
        assert_eq!(spy.event_get_calls.load(Ordering::SeqCst), 4); // 1 marker + 3 tail rows

        // Gap recovery: insert a new legacy row without canonical event while marker exists.
        spy.audits.push(sample_audit("a4", "2026-12-04T00:00:04+00:00"));
        spy.reset_counts();
        assert_eq!(backfill_legacy_audit_impl(&spy).expect("gap backfill"), 1);
        assert_eq!(spy.list_all_calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.event_query_calls.load(Ordering::SeqCst), 0);
        assert!(spy
            .event_get("a4")
            .expect("get")
            .is_some());
    }
}
