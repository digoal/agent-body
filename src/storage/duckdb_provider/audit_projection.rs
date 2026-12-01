use anyhow::Result;
use duckdb::{params, types::Type};

use super::DuckDbStorageProvider;
use crate::storage::models::*;
use crate::storage::AuditStore;

fn map_audit_row(row: &duckdb::Row<'_>) -> duckdb::Result<AuditEventRecord> {
    let delta_raw: String = row.get(13)?;
    let before_after_delta = serde_json::from_str(&delta_raw).map_err(|e| {
        duckdb::Error::FromSqlConversionFailure(13, Type::Text, Box::new(e))
    })?;
    Ok(AuditEventRecord {
        event_id: row.get(0)?,
        trace_id: row.get(1)?,
        session_id: row.get(2)?,
        domain: row.get(3)?,
        actor_kind: row.get(4)?,
        actor_id: row.get(5)?,
        source_channel: row.get(6)?,
        category: row.get(7)?,
        action: row.get(8)?,
        target_type: row.get(9)?,
        target_id: row.get(10)?,
        concurrency_mode: row.get(11)?,
        outcome: row.get(12)?,
        before_after_delta,
        elapsed_us: row.get(14)?,
        evidence_sha256: row.get(15)?,
        created_at: row.get(16)?,
    })
}

impl AuditStore for DuckDbStorageProvider {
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
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT event_id, trace_id, session_id, domain, actor_kind, actor_id,
                    source_channel, category, action, target_type, target_id,
                    concurrency_mode, outcome, before_after_delta, elapsed_us,
                    evidence_sha256, created_at
             FROM audit_events
             ORDER BY created_at ASC, event_id ASC",
        )?;
        let rows = stmt.query_map([], map_audit_row)?;
        rows.collect::<duckdb::Result<Vec<_>>>()
            .map_err(anyhow::Error::from)
    }

    fn replace_audit_projection(&self, events: &[AuditEventRecord]) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN TRANSACTION; DELETE FROM audit_events;")?;
        let result = (|| {
            let mut app = conn.appender("audit_events")?;
            for rec in events {
                let delta = serde_json::to_string(&rec.before_after_delta)?;
                app.append_row(params![
                    rec.event_id,
                    rec.trace_id,
                    rec.session_id,
                    rec.domain,
                    rec.actor_kind,
                    rec.actor_id,
                    rec.source_channel,
                    rec.category,
                    rec.action,
                    rec.target_type,
                    rec.target_id,
                    rec.concurrency_mode,
                    rec.outcome,
                    delta,
                    rec.elapsed_us,
                    rec.evidence_sha256,
                    rec.created_at
                ])?;
            }
            app.flush()?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] 审计投影替换回滚失败: {}", rb_err);
                }
                Err(e)
            }
        }
    }
}
