use anyhow::Result;
use serde_json::Value;
use uuid::Uuid;

use agent_body_sdk::KernelEventRecord;

use crate::benchmark::provenance::sha256_hex;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub fn append_best_effort(
    storage: &Storage,
    event_id: String,
    event_type: &str,
    session_id: &str,
    payload: Value,
) {
    if let Err(e) = append(storage, event_id, event_type, session_id, payload) {
        eprintln!("[Session] 规范事件写入失败(已降级忽略): {}", e);
    }
}

fn append(
    storage: &Storage,
    event_id: String,
    event_type: &str,
    session_id: &str,
    payload: Value,
) -> Result<()> {
    let now = chrono::Utc::now().to_rfc3339();
    let evidence_sha256 = sha256_hex(&serde_json::to_string(&payload)?);
    let event = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id,
        stream: "session".to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(session_id.to_string()),
        occurred_at: now,
        payload,
        evidence_sha256,
        action: None,
    };
    match storage.provider().event_append("session", &event) {
        Ok(()) => Ok(()),
        Err(original_error) => {
            if let Ok(Some(existing)) = storage.provider().event_get(&event.event_id) {
                if existing.event_type == event.event_type
                    && existing.entity_id == event.entity_id
                    && existing.payload == event.payload
                {
                    return Ok(());
                }
            }
            Err(original_error)
        }
    }
}

pub fn started_event_id(session_id: &str) -> String {
    format!("session:started:{}", session_id)
}

pub fn closed_event_id(session_id: &str) -> String {
    format!("session:closed:{}:{}", session_id, Uuid::new_v4())
}
