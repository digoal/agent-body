use anyhow::Result;
use postgres::{GenericClient, Row};

use super::PgStorageProvider;
use crate::storage::models::*;
use crate::storage::AuditStore;

fn map_audit_row(row: &Row) -> Result<AuditEventRecord> {
    let delta_raw: String = row.get(13);
    let before_after_delta = serde_json::from_str(&delta_raw)
        .map_err(|e| anyhow::anyhow!("解析 PostgreSQL 审计 delta 失败: {}", e))?;
    Ok(AuditEventRecord {
        event_id: row.get::<_, String>(0),
        trace_id: row.get::<_, String>(1),
        session_id: row.get::<_, String>(2),
        domain: row.get::<_, String>(3),
        actor_kind: row.get::<_, String>(4),
        actor_id: row.get::<_, String>(5),
        source_channel: row.get::<_, String>(6),
        category: row.get::<_, String>(7),
        action: row.get::<_, String>(8),
        target_type: row.get::<_, String>(9),
        target_id: row.get::<_, String>(10),
        concurrency_mode: row.get::<_, Option<String>>(11),
        outcome: row.get::<_, String>(12),
        before_after_delta,
        elapsed_us: row.get::<_, i64>(14),
        evidence_sha256: row.get::<_, String>(15),
        created_at: row.get::<_, String>(16),
    })
}

fn insert_audit<T: GenericClient>(client: &mut T, rec: &AuditEventRecord) -> Result<()> {
    let delta = serde_json::to_string(&rec.before_after_delta)?;
    client.execute(
        "INSERT INTO audit_events (
            event_id, trace_id, session_id, domain, actor_kind, actor_id,
            source_channel, category, action, target_type, target_id,
            concurrency_mode, outcome, before_after_delta, elapsed_us,
            evidence_sha256, created_at
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
        &[
            &rec.event_id,
            &rec.trace_id,
            &rec.session_id,
            &rec.domain,
            &rec.actor_kind,
            &rec.actor_id,
            &rec.source_channel,
            &rec.category,
            &rec.action,
            &rec.target_type,
            &rec.target_id,
            &rec.concurrency_mode,
            &rec.outcome,
            &delta,
            &rec.elapsed_us,
            &rec.evidence_sha256,
            &rec.created_at,
        ],
    )?;
    Ok(())
}

impl AuditStore for PgStorageProvider {
    fn insert_audit_event(&self, rec: &AuditEventRecord) -> Result<()> {
        self.impl_insert_audit_event(rec)
    }

    fn query_audit_events(&self, filter: &AuditQueryFilter) -> Result<Vec<AuditEventRecord>> {
        self.impl_query_audit_events(filter)
    }

    fn audit_domain_summary(&self, window: &str) -> Result<AuditDomainSummary> {
        self.impl_audit_domain_summary(window)
    }

    fn prune_old_audit_events(&self, before_iso: &str) -> Result<usize> {
        self.impl_prune_old_audit_events(before_iso)
    }

    fn list_all_audit_events(&self) -> Result<Vec<AuditEventRecord>> {
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT event_id, trace_id, session_id, domain, actor_kind, actor_id,
                    source_channel, category, action, target_type, target_id,
                    concurrency_mode, outcome, before_after_delta, elapsed_us,
                    evidence_sha256, created_at
             FROM audit_events
             ORDER BY created_at ASC, event_id ASC",
            &[],
        )?;
        rows.iter().map(map_audit_row).collect()
    }

    fn replace_audit_projection(&self, events: &[AuditEventRecord]) -> Result<()> {
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        tx.execute("DELETE FROM audit_events", &[])?;
        for rec in events {
            insert_audit(&mut tx, rec)?;
        }
        tx.commit()?;
        Ok(())
    }
}
