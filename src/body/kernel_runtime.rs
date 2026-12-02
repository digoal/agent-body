//! Feature-gated flagship bridge to the kernel runtime.

use std::path::Path;

use agent_body_sdk::ActionEnvelope;
use anyhow::Result;

pub struct KernelRuntimeBridge;

impl KernelRuntimeBridge {
    pub fn pending_audit_intents(db_path: &Path, limit: usize) -> Result<Vec<ActionEnvelope>> {
        let runtime = agent_body_kernel::KernelRuntime::open_sqlite(db_path, None)?;
        runtime.pending_audit_intents(limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{
        AutonomyLevel, EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION,
    };

    #[test]
    fn flagship_bridge_reads_kernel_pending_audit_intents() {
        let file = tempfile::NamedTempFile::new().expect("temp db");
        let runtime = agent_body_kernel::KernelRuntime::open_sqlite(file.path(), None).expect("kernel");
        let action = agent_body_sdk::ActionEnvelope::new("trace-bridge", "proc:bridge")
            .with_autonomy(AutonomyLevel::L2Supervised, agent_body_sdk::AopccMode::PessimisticLock);
        runtime
            .table_am()
            .event_append(
                "audit",
                &KernelEventRecord {
                    schema_version: KERNEL_EVENT_SCHEMA_VERSION,
                    event_id: "audit:bridge:intent".to_string(),
                    stream: "audit".to_string(),
                    event_type: "audit.in_agent".to_string(),
                    source_ext: "body_kernel".to_string(),
                    entity_id: None,
                    occurred_at: chrono::Utc::now().to_rfc3339(),
                    payload: serde_json::json!({ "outcome": "intent" }),
                    evidence_sha256: "0".repeat(64),
                    action: Some(action.clone()),
                },
            )
            .expect("append intent");
        let events = runtime
            .table_am()
            .event_query(
                &EventQueryFilter {
                    stream: Some("audit".to_string()),
                    ..Default::default()
                },
                None,
            )
            .expect("query");
        assert_eq!(events.len(), 1);

        let pending = KernelRuntimeBridge::pending_audit_intents(file.path(), 10).expect("bridge");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].action_id, action.action_id);
    }
}
