use std::sync::Arc;

use agent_body_sdk::{
    AuditEnvelope, EmitAuditHook, FailPolicy, KernelEventRecord, TableAmRoutine,
};
use uuid::Uuid;

pub(crate) struct CanonicalAuditJournal {
    table_am: Arc<dyn TableAmRoutine>,
}

impl CanonicalAuditJournal {
    pub(crate) fn new(table_am: Arc<dyn TableAmRoutine>) -> Self {
        Self { table_am }
    }
}

impl EmitAuditHook for CanonicalAuditJournal {
    fn hook_id(&self) -> &'static str {
        "kernel.audit_journal"
    }

    fn priority(&self) -> i32 {
        i32::MIN
    }

    fn fail_policy(&self) -> FailPolicy {
        FailPolicy::FailOpen
    }

    fn emit(&self, envelope: &AuditEnvelope) -> anyhow::Result<()> {
        if let Some(action) = &envelope.action {
            action.validate().map_err(anyhow::Error::msg)?;
            if action.trace_id != envelope.trace_id {
                anyhow::bail!("action trace_id 与审计信封不一致");
            }
            if action.caller != envelope.caller {
                anyhow::bail!("action caller 与审计信封不一致");
            }
        }
        let event_id = match &envelope.action {
            Some(action) => format!(
                "audit:{}:{}:{}",
                action.action_id, envelope.operation, envelope.outcome
            ),
            None => format!("audit-{}", Uuid::new_v4()),
        };
        let event = KernelEventRecord {
            event_id,
            stream: "audit".to_string(),
            event_type: format!("audit.{}", envelope.domain.to_ascii_lowercase()),
            source_ext: "body_kernel".to_string(),
            entity_id: None,
            occurred_at: envelope.recorded_at.clone(),
            payload: serde_json::to_value(envelope)?,
            evidence_sha256: envelope.evidence_sha256.clone(),
            action: envelope.action.clone(),
        };
        self.table_am.event_append("audit", &event)
    }
}
