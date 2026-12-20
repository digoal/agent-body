use std::sync::Arc;

use agent_body_sdk::{
    AuditEnvelope, AutonomyLevel, EmitAuditHook, FailPolicy, KernelEventRecord, TableAmRoutine,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const AUDIT_OUTBOX_NAMESPACE: &str = "audit_outbox";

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
        let mut envelope = envelope.clone();
        if envelope.evidence_sha256.is_empty() {
            let digest = Sha256::digest(serde_json::to_vec(&envelope)?);
            envelope.evidence_sha256 = digest.iter().map(|byte| format!("{:02x}", byte)).collect();
        }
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
            schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
            event_id,
            stream: "audit".to_string(),
            event_type: format!("audit.{}", envelope.domain.to_ascii_lowercase()),
            source_ext: "body_kernel".to_string(),
            entity_id: None,
            occurred_at: envelope.recorded_at.clone(),
            payload: serde_json::to_value(&envelope)?,
            evidence_sha256: envelope.evidence_sha256.clone(),
            action: envelope.action.clone(),
        };
        let durable = matches!(
            envelope.action.as_ref().and_then(|action| action.autonomy_level),
            Some(AutonomyLevel::L2Supervised | AutonomyLevel::L3Forbidden)
        );
        let use_outbox = durable && envelope.outcome != "intent";
        if use_outbox {
            self.table_am.kv_put(
                AUDIT_OUTBOX_NAMESPACE,
                &event.event_id,
                &serde_json::to_value(&event)?,
            )?;
        }
        match self.append_event(&event) {
            Ok(()) => {
                if use_outbox {
                    crate::fault_injection::maybe_inject_fault(
                        crate::fault_injection::FAULT_PROJECTION_UPDATE_MIDWAY,
                    )?;
                    Self::delete_outbox_record(&self.table_am, &event.event_id);
                }
                Ok(())
            }
            Err(err) if use_outbox => {
                eprintln!(
                    "[Audit][WARN] canonical append deferred to durable outbox for {}: {err}",
                    event.event_id
                );
                Ok(())
            }
            Err(err) => Err(err),
        }
    }
}

impl CanonicalAuditJournal {
    fn append_event(&self, event: &KernelEventRecord) -> anyhow::Result<()> {
        let mut last_error = None;
        for attempt in 0..3 {
            if let Err(err) = crate::fault_injection::maybe_inject_fault(
                crate::fault_injection::FAULT_AUDIT_JOURNAL_BEFORE_FSYNC,
            ) {
                last_error = Some(err);
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                continue;
            }
            match self.table_am.event_append("audit", event) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last_error = Some(err);
                    if attempt < 2 {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("audit event append failed")))
    }

    pub(crate) fn retry_pending(&self, limit: usize) -> anyhow::Result<usize> {
        let pending = self.table_am.kv_scan(AUDIT_OUTBOX_NAMESPACE, limit)?;
        let mut recovered = 0usize;
        for (key, value) in pending {
            let raw_value = value.clone();
            let event: KernelEventRecord = match serde_json::from_value(value) {
                Ok(event) => event,
                Err(err) => {
                    eprintln!("[Audit][WARN] invalid outbox record {key}: {err}");
                    Self::refresh_outbox_record(&self.table_am, &key, raw_value);
                    continue;
                }
            };
            if key != event.event_id {
                eprintln!("[Audit][WARN] outbox key mismatch: {key}");
                Self::refresh_outbox_record(&self.table_am, &key, raw_value);
                continue;
            }
            match self.table_am.event_get(&event.event_id) {
                Ok(Some(existing)) if existing == event => {
                    Self::delete_outbox_record(&self.table_am, &key);
                    recovered += 1;
                }
                Ok(Some(_)) => {
                    eprintln!("[Audit][WARN] conflicting audit event for outbox record {key}");
                    Self::refresh_outbox_record(
                        &self.table_am,
                        &key,
                        serde_json::to_value(&event)?,
                    );
                }
                Ok(None) => match self.append_event(&event) {
                    Ok(()) => {
                        Self::delete_outbox_record(&self.table_am, &key);
                        recovered += 1;
                    }
                    Err(err) => {
                        eprintln!("[Audit][WARN] outbox retry failed for {}: {err}", event.event_id);
                        Self::refresh_outbox_record(
                            &self.table_am,
                            &key,
                            serde_json::to_value(&event)?,
                        );
                    }
                },
                Err(err) => {
                    eprintln!("[Audit][WARN] outbox event lookup failed for {key}: {err}");
                    Self::refresh_outbox_record(
                        &self.table_am,
                        &key,
                        serde_json::to_value(&event)?,
                    );
                }
            }
        }
        Ok(recovered)
    }

    fn delete_outbox_record(table_am: &Arc<dyn TableAmRoutine>, key: &str) {
        if let Err(err) = table_am.kv_delete(AUDIT_OUTBOX_NAMESPACE, key) {
            eprintln!("[Audit][WARN] failed to delete outbox record {key}: {err}");
        }
    }

    fn refresh_outbox_record(
        table_am: &Arc<dyn TableAmRoutine>,
        key: &str,
        value: serde_json::Value,
    ) {
        if let Err(err) = table_am.kv_put(AUDIT_OUTBOX_NAMESPACE, key, &value) {
            eprintln!("[Audit][WARN] failed to refresh outbox record {key}: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{
        ActionEnvelope, AopccMode, AutonomyLevel, CallerIdentity, EventQueryFilter, PolicyDecision,
    };
    use crate::sqlite_am::SqliteCoreTableAm;

    fn supervised_envelope() -> AuditEnvelope {
        let action = ActionEnvelope::new("trace-audit-outbox", "proc:supervised")
            .with_caller(CallerIdentity {
                caller_id: "test-agent".to_string(),
                ..Default::default()
            })
            .with_policy(PolicyDecision::Allow)
            .with_autonomy(AutonomyLevel::L2Supervised, AopccMode::PessimisticLock);
        AuditEnvelope {
            trace_id: action.trace_id.clone(),
            caller: action.caller.clone(),
            domain: "IN_AGENT".to_string(),
            operation: "proc_exec".to_string(),
            target: "proc:supervised".to_string(),
            outcome: "ok".to_string(),
            before_after_delta: None,
            evidence_sha256: String::new(),
            recorded_at: chrono::Utc::now().to_rfc3339(),
            action: Some(action),
        }
    }

    #[test]
    fn audit_outbox_replays_completion_without_duplicate_events() {
        let table_am = Arc::new(SqliteCoreTableAm::open_in_memory().unwrap());
        table_am.init_catalog_and_base_tables().unwrap();
        let journal = CanonicalAuditJournal::new(table_am.clone());
        let mut envelope = supervised_envelope();

        table_am.set_fail_event_append(true);
        envelope.outcome = "intent".to_string();
        assert!(journal.emit(&envelope).is_err());
        assert!(table_am.kv_scan(AUDIT_OUTBOX_NAMESPACE, 10).unwrap().is_empty());

        envelope.outcome = "ok".to_string();
        assert!(journal.emit(&envelope).is_ok());
        assert_eq!(table_am.kv_scan(AUDIT_OUTBOX_NAMESPACE, 10).unwrap().len(), 1);

        table_am.set_fail_event_append(false);
        assert_eq!(journal.retry_pending(10).unwrap(), 1);
        assert!(table_am.kv_scan(AUDIT_OUTBOX_NAMESPACE, 10).unwrap().is_empty());
        let events = table_am
            .event_query(
                &EventQueryFilter {
                    stream: Some("audit".to_string()),
                    limit: 0,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].payload["outcome"], "ok");
        table_am.event_append("audit", &events[0]).unwrap();
        let mut empty_stream = events[0].clone();
        empty_stream.stream.clear();
        table_am.event_append("audit", &empty_stream).unwrap();
        let mut conflicting = events[0].clone();
        conflicting.payload = serde_json::json!({"different": true});
        assert!(table_am.event_append("audit", &conflicting).is_err());

        table_am
            .kv_put(
                AUDIT_OUTBOX_NAMESPACE,
                &events[0].event_id,
                &serde_json::to_value(&events[0]).unwrap(),
            )
            .unwrap();
        assert_eq!(journal.retry_pending(10).unwrap(), 1);
        assert_eq!(
            table_am
                .event_query(
                    &EventQueryFilter {
                        stream: Some("audit".to_string()),
                        limit: 0,
                        ..Default::default()
                    },
                    None,
                )
                .unwrap()
                .len(),
            1
        );

        table_am
            .kv_put(AUDIT_OUTBOX_NAMESPACE, "a-poison", &serde_json::json!({"bad": true}))
            .unwrap();
        table_am
            .kv_put(
                AUDIT_OUTBOX_NAMESPACE,
                &events[0].event_id,
                &serde_json::to_value(&events[0]).unwrap(),
            )
            .unwrap();
        {
            let conn = table_am.shared_conn();
            let conn = conn.lock().unwrap();
            conn.execute(
                "UPDATE kernel_checkpoints SET updated_at = ?2 WHERE namespace = ?1 AND k = ?3",
                rusqlite::params![AUDIT_OUTBOX_NAMESPACE, "2000-01-01T00:00:00Z", "a-poison"],
            )
            .unwrap();
            conn.execute(
                "UPDATE kernel_checkpoints SET updated_at = ?2 WHERE namespace = ?1 AND k = ?3",
                rusqlite::params![AUDIT_OUTBOX_NAMESPACE, "2000-01-02T00:00:00Z", events[0].event_id],
            )
            .unwrap();
        }
        assert_eq!(journal.retry_pending(1).unwrap(), 0);
        assert_eq!(journal.retry_pending(1).unwrap(), 1);
        let remaining = table_am.kv_scan(AUDIT_OUTBOX_NAMESPACE, 10).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].0, "a-poison");

        let mut isolated = events[0].clone();
        isolated.event_id = "audit:isolated:ok".to_string();
        table_am
            .kv_put(
                AUDIT_OUTBOX_NAMESPACE,
                &isolated.event_id,
                &serde_json::to_value(&isolated).unwrap(),
            )
            .unwrap();
        {
            let conn = table_am.shared_conn();
            let conn = conn.lock().unwrap();
            conn.execute(
                "INSERT INTO kernel_event_log
                    (event_id, stream, event_type, source_ext, occurred_at, payload_json, evidence_sha256, schema_version)
                 VALUES (?1, 'audit', 'audit.in_agent', 'body_kernel', ?2, 'not-json', ?3, 1)",
                rusqlite::params!["audit:corrupt", chrono::Utc::now().to_rfc3339(), "0".repeat(64)],
            )
            .unwrap();
        }
        assert_eq!(journal.retry_pending(10).unwrap(), 1);
        assert!(table_am.event_get(&isolated.event_id).unwrap().is_some());
        let remaining = table_am.kv_scan(AUDIT_OUTBOX_NAMESPACE, 10).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].0, "a-poison");
    }
}
