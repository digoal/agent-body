use anyhow::Result;
use serde_json::Value;
use uuid::Uuid;

use agent_body_sdk::KernelEventRecord;

use crate::benchmark::provenance::sha256_hex;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::StorageProvider;

pub(super) fn append_best_effort(
    storage: &dyn StorageProvider,
    event_type: &str,
    entity_id: Option<&str>,
    payload: Value,
) {
    if let Err(e) = append(storage, event_type, entity_id, payload) {
        eprintln!("[Coordination] 规范事件写入失败(已降级忽略): {}", e);
    }
}

fn append(
    storage: &dyn StorageProvider,
    event_type: &str,
    entity_id: Option<&str>,
    payload: Value,
) -> Result<()> {
    let event = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("coordination:{}", Uuid::new_v4()),
        stream: "coordination".to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: entity_id.map(str::to_string),
        occurred_at: chrono::Utc::now().to_rfc3339(),
        evidence_sha256: sha256_hex(&serde_json::to_string(&payload)?),
        payload,
        action: None,
    };
    storage.event_append("coordination", &event)
}
