use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use agent_body_sdk::{ActionEnvelope, EventQueryFilter, KernelEventRecord};

use crate::storage::models::AuditEventRecord;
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

pub fn backfill_legacy_audit(provider: &dyn StorageProvider) -> Result<usize> {
    const MARKER_EVENT_ID: &str = "canonical:audit:backfill:v1";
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
    let marker_missing = provider.event_get(MARKER_EVENT_ID)?.is_none();
    if appended > 0 || marker_missing {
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
                "legacy_events": audits.len(),
                "last_appended": appended,
            }),
            evidence_sha256: String::new(),
            action: None,
        };
        provider.event_replace_stream("system", CANONICAL_AUDIT_SOURCE, &[marker])?;
    }
    Ok(appended)
}
