use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use agent_body_sdk::{ActionEnvelope, AuditEnvelope, CallerIdentity, EventQueryFilter, KernelEventRecord};

use crate::storage::canonical::{CanonicalAuditPayload, CANONICAL_AUDIT_SOURCE};
use crate::storage::models::AuditEventRecord;
use crate::storage::StorageProvider;

const SIEM_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiemOutboxPayload {
    pub schema_version: u32,
    pub audit_record: AuditEventRecord,
    pub envelope: AuditEnvelope,
    pub action_envelope: Option<ActionEnvelope>,
}

fn build_payload(rec: &AuditEventRecord, action: Option<&ActionEnvelope>) -> SiemOutboxPayload {
    let caller = action
        .map(|action| action.caller.clone())
        .unwrap_or_else(|| CallerIdentity {
            caller_id: rec.actor_id.clone(),
            auth_method: rec.source_channel.clone(),
            ..CallerIdentity::default()
        });
    SiemOutboxPayload {
        schema_version: SIEM_SCHEMA_VERSION,
        audit_record: rec.clone(),
        envelope: AuditEnvelope {
            trace_id: rec.trace_id.clone(),
            caller,
            domain: rec.domain.clone(),
            operation: format!("{}:{}", rec.category, rec.action),
            target: rec.target_id.clone(),
            outcome: rec.outcome.clone(),
            before_after_delta: Some(rec.before_after_delta.clone()),
            evidence_sha256: rec.evidence_sha256.clone(),
            recorded_at: rec.created_at.clone(),
            action: action.cloned(),
        },
        action_envelope: action.cloned(),
    }
}

fn build_event(payload: SiemOutboxPayload) -> Result<KernelEventRecord> {
    Ok(KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("siem:{}", payload.audit_record.event_id),
        stream: "siem_outbox".to_string(),
        event_type: "siem.audit.export".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(payload.audit_record.event_id.clone()),
        occurred_at: payload.audit_record.created_at.clone(),
        payload: serde_json::to_value(&payload)?,
        evidence_sha256: payload.audit_record.evidence_sha256.clone(),
        action: payload.action_envelope.clone(),
    })
}

pub fn append_best_effort(
    provider: &dyn StorageProvider,
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
) {
    let payload = build_payload(rec, action);
    let event = match build_event(payload) {
        Ok(event) => event,
        Err(e) => {
            eprintln!("[AuditSIEM] 构造投影事件失败(已降级忽略): {}", e);
            return;
        }
    };
    if let Err(e) = provider.event_append("siem_outbox", &event) {
        eprintln!("[AuditSIEM] 写入 outbox 失败(已降级忽略): {}", e);
    }
}

pub fn rebuild(
    provider: &dyn StorageProvider,
    audits: &[CanonicalAuditPayload],
) -> Result<usize> {
    let events = audits
        .iter()
        .map(|payload| {
            build_payload(&payload.audit_record, payload.action_envelope.as_ref())
        })
        .map(build_event)
        .collect::<Result<Vec<_>>>()?;
    provider.event_replace_stream("siem_outbox", CANONICAL_AUDIT_SOURCE, &events)
}

fn load(provider: &dyn StorageProvider) -> Result<Vec<SiemOutboxPayload>> {
    let events = provider.event_query(&EventQueryFilter {
        stream: Some("siem_outbox".to_string()),
        source_ext: Some(CANONICAL_AUDIT_SOURCE.to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        event.validate().map_err(anyhow::Error::msg)?;
        let payload: SiemOutboxPayload = serde_json::from_value(event.payload)
            .map_err(|e| anyhow::anyhow!("解析旗舰 SIEM outbox 载荷失败: {}", e))?;
        if payload.schema_version != SIEM_SCHEMA_VERSION {
            bail!("不支持的旗舰 SIEM outbox 载荷版本: {}", payload.schema_version);
        }
        out.push(payload);
    }
    Ok(out)
}

fn serialized(payload: &SiemOutboxPayload) -> Result<String> {
    Ok(serde_json::to_string(payload)?)
}

pub fn check(
    provider: &dyn StorageProvider,
    expected: &[CanonicalAuditPayload],
) -> Result<(usize, Option<String>)> {
    let actual = load(provider)?;
    let expected_map = expected
        .iter()
        .map(|payload| {
            let projected = build_payload(
                &payload.audit_record,
                payload.action_envelope.as_ref(),
            );
            Ok((projected.audit_record.event_id.clone(), serialized(&projected)?))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let actual_map = actual
        .iter()
        .map(|payload| Ok((payload.audit_record.event_id.clone(), serialized(payload)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    if expected_map.len() != actual_map.len() {
        return Ok((
            actual.len(),
            Some(format!(
                "SIEM 事件数量不一致: expected={}, actual={}",
                expected_map.len(),
                actual_map.len()
            )),
        ));
    }
    for (event_id, expected_value) in expected_map {
        match actual_map.get(&event_id) {
            None => return Ok((actual.len(), Some(format!("SIEM 缺少事件: {}", event_id)))),
            Some(actual_value) if actual_value != &expected_value => {
                return Ok((
                    actual.len(),
                    Some(format!("SIEM 事件内容不一致: {}", event_id)),
                ))
            }
            _ => {}
        }
    }
    Ok((actual.len(), None))
}
