use super::SqliteStorageProvider;
use anyhow::{Result};
use rusqlite::params;
use crate::storage::models::*;

pub(super) fn escape_like_literal(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

const AUDIT_EVENT_SELECT_COLS: &str =
    "event_id, trace_id, session_id, domain, actor_kind, actor_id, \
     source_channel, category, action, target_type, target_id, \
     concurrency_mode, outcome, before_after_delta, elapsed_us, \
     evidence_sha256, created_at";

const BODY_CHECKPOINT_SELECT_COLS: &str =
    "checkpoint_id, body_id, from_brain, session_id, goal_summary, \
     active_files_json, active_locks_json, verified_facts_json, open_blockers_json, \
     next_step_hint, token_budget, status, evidence_sha256, created_at, \
     resumed_by_brain, resumed_at, tx_epoch, \
     fast_weight_snapshot_id, fast_weight_base_model, workspace_root";

impl SqliteStorageProvider {
    pub(super) fn impl_insert_mesh_dialogue(&self, rec: &MeshDialogueRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO mesh_dialogues
             (dialogue_id, thread_id, from_node, from_agent, to_node, to_agent, intent, content, redaction_hits, injection_flagged, verified_signature, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                rec.dialogue_id,
                rec.thread_id,
                rec.from_node,
                rec.from_agent,
                rec.to_node,
                rec.to_agent,
                rec.intent,
                rec.content,
                rec.redaction_hits as i64,
                if rec.injection_flagged { 1i32 } else { 0i32 },
                if rec.verified_signature { 1i32 } else { 0i32 },
                rec.status,
                rec.created_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_mesh_dialogues(&self, limit: usize) -> Result<Vec<MeshDialogueRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT dialogue_id, thread_id, from_node, from_agent, to_node, to_agent, intent, content, redaction_hits, injection_flagged, verified_signature, status, created_at
             FROM mesh_dialogues ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(MeshDialogueRecord {
                    dialogue_id: r.get(0)?,
                    thread_id: r.get(1)?,
                    from_node: r.get(2)?,
                    from_agent: r.get(3)?,
                    to_node: r.get(4)?,
                    to_agent: r.get(5)?,
                    intent: r.get(6)?,
                    content: r.get(7)?,
                    redaction_hits: r.get::<_, i64>(8)? as usize,
                    injection_flagged: r.get::<_, i32>(9)? != 0,
                    verified_signature: r.get::<_, i32>(10)? != 0,
                    status: r.get(11)?,
                    created_at: r.get(12)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }


    pub(super) fn impl_update_mesh_dialogue_status(&self, dialogue_id: &str, status: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let n = conn.execute(
            "UPDATE mesh_dialogues SET status = ?1 WHERE dialogue_id = ?2",
            params![status, dialogue_id],
        )?;
        Ok(n > 0)
    }


    pub(super) fn impl_insert_mesh_transfer(&self, rec: &MeshTransferRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO mesh_transfers
             (transfer_id, from_node, from_agent, to_node, file_name, size_bytes, sha256, inbox_path, secret_warnings, verified_signature, status, accepted_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                rec.transfer_id,
                rec.from_node,
                rec.from_agent,
                rec.to_node,
                rec.file_name,
                rec.size_bytes as i64,
                rec.sha256,
                rec.inbox_path,
                rec.secret_warnings as i64,
                if rec.verified_signature { 1i32 } else { 0i32 },
                rec.status,
                rec.accepted_path,
                rec.created_at,
                rec.updated_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_mesh_transfers(&self, limit: usize) -> Result<Vec<MeshTransferRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT transfer_id, from_node, from_agent, to_node, file_name, size_bytes, sha256, inbox_path, secret_warnings, verified_signature, status, accepted_path, created_at, updated_at
             FROM mesh_transfers ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(MeshTransferRecord {
                    transfer_id: r.get(0)?,
                    from_node: r.get(1)?,
                    from_agent: r.get(2)?,
                    to_node: r.get(3)?,
                    file_name: r.get(4)?,
                    size_bytes: r.get::<_, i64>(5)? as u64,
                    sha256: r.get(6)?,
                    inbox_path: r.get(7)?,
                    secret_warnings: r.get::<_, i64>(8)? as usize,
                    verified_signature: r.get::<_, i32>(9)? != 0,
                    status: r.get(10)?,
                    accepted_path: r.get(11)?,
                    created_at: r.get(12)?,
                    updated_at: r.get(13)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }


    pub(super) fn impl_update_mesh_transfer_status(
        &self,
        transfer_id: &str,
        status: &str,
        accepted_path: Option<&str>,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let n = conn.execute(
            "UPDATE mesh_transfers SET status = ?1, accepted_path = COALESCE(?2, accepted_path), updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now') WHERE transfer_id = ?3",
            params![status, accepted_path, transfer_id],
        )?;
        Ok(n > 0)
    }


    pub(super) fn impl_insert_audit_event(&self, rec: &AuditEventRecord) -> Result<()> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteWrite);
        let conn = self.lock_conn()?;
        let delta_str = serde_json::to_string(&rec.before_after_delta)?;
        conn.execute(
            "INSERT OR IGNORE INTO audit_events (
                event_id, trace_id, session_id, domain, actor_kind, actor_id,
                source_channel, category, action, target_type, target_id,
                concurrency_mode, outcome, before_after_delta, elapsed_us,
                evidence_sha256, created_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![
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
                delta_str,
                rec.elapsed_us,
                rec.evidence_sha256,
                rec.created_at,
            ],
        )?;
        Ok(())
    }


    /// Lightweight index-only cursor returning `(event_id, created_at)` of the newest audit event.
    pub fn latest_audit_event_cursor(&self) -> Result<Option<(String, String)>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT event_id, created_at FROM audit_events ORDER BY created_at DESC LIMIT 1",
        )?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            Ok(Some((row.get(0)?, row.get(1)?)))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_query_audit_events(&self, filter: &AuditQueryFilter) -> Result<Vec<AuditEventRecord>> {
        fn map_audit_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AuditEventRecord> {
            let delta_str: String = r.get(13)?;
            Ok(AuditEventRecord {
                event_id: r.get(0)?,
                trace_id: r.get(1)?,
                session_id: r.get(2)?,
                domain: r.get(3)?,
                actor_kind: r.get(4)?,
                actor_id: r.get(5)?,
                source_channel: r.get(6)?,
                category: r.get(7)?,
                action: r.get(8)?,
                target_type: r.get(9)?,
                target_id: r.get(10)?,
                concurrency_mode: r.get(11)?,
                outcome: r.get(12)?,
                before_after_delta: serde_json::from_str(&delta_str)
                    .unwrap_or_else(|_| serde_json::json!({})),
                elapsed_us: r.get(14)?,
                evidence_sha256: r.get(15)?,
                created_at: r.get(16)?,
            })
        }

        let conn = self.lock_conn()?;
        let domain = filter.domain.as_deref().unwrap_or("");
        let actor_kind = filter.actor_kind.as_deref().unwrap_or("");
        let category = filter.category.as_deref().unwrap_or("");
        let action = filter.action.as_deref().unwrap_or("");
        let outcome = filter.outcome.as_deref().unwrap_or("");
        let trace_id = filter.trace_id.as_deref().unwrap_or("");
        let session_id = filter.session_id.as_deref().unwrap_or("");
        let target_kw = escape_like_literal(filter.target_contains.as_deref().unwrap_or(""));
        let cutoff = filter
            .window
            .as_deref()
            .and_then(crate::storage::window_to_cutoff_iso)
            .unwrap_or_default();
        let lim = if filter.limit == 0 { 50 } else { filter.limit.min(100_000) } as i64;

        let mut clauses: Vec<String> = Vec::new();
        let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();
        let mut push_eq = |col: &str, val: &str| {
            if !val.is_empty() {
                bind_vals.push(rusqlite::types::Value::Text(val.to_string()));
                clauses.push(format!("{} = ?{}", col, bind_vals.len()));
            }
        };
        push_eq("domain", domain);
        push_eq("actor_kind", actor_kind);
        push_eq("category", category);
        push_eq("action", action);
        push_eq("outcome", outcome);
        push_eq("trace_id", trace_id);
        push_eq("session_id", session_id);
        if !target_kw.is_empty() {
            bind_vals.push(rusqlite::types::Value::Text(target_kw));
            clauses.push(format!("target_id LIKE '%' || ?{} || '%' ESCAPE '\\'", bind_vals.len()));
        }
        if !cutoff.is_empty() {
            bind_vals.push(rusqlite::types::Value::Text(cutoff));
            clauses.push(format!("created_at >= ?{}", bind_vals.len()));
        }
        bind_vals.push(rusqlite::types::Value::Integer(lim));
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {} FROM audit_events{} ORDER BY created_at DESC LIMIT ?{}",
            AUDIT_EVENT_SELECT_COLS,
            where_sql,
            bind_vals.len()
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bind_vals.iter()), map_audit_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }


    pub(super) fn impl_audit_domain_summary(&self, window: &str) -> Result<AuditDomainSummary> {
        let conn = self.lock_conn()?;
        let cutoff = crate::storage::window_to_cutoff_iso(window).unwrap_or_default();
        let (sql, bind_vals): (&str, Vec<rusqlite::types::Value>) = if cutoff.is_empty() {
            (
                "SELECT domain, actor_kind, outcome,
                        COUNT(*),
                        COALESCE(AVG(elapsed_us), 0.0)
                 FROM audit_events
                 GROUP BY domain, actor_kind, outcome
                 ORDER BY COUNT(*) DESC",
                Vec::new(),
            )
        } else {
            (
                "SELECT domain, actor_kind, outcome,
                        COUNT(*),
                        COALESCE(AVG(elapsed_us), 0.0)
                 FROM audit_events
                 WHERE created_at >= ?1
                 GROUP BY domain, actor_kind, outcome
                 ORDER BY COUNT(*) DESC",
                vec![rusqlite::types::Value::Text(cutoff)],
            )
        };
        let mut stmt = conn.prepare(sql)?;
        let breakdown = stmt
            .query_map(rusqlite::params_from_iter(bind_vals.iter()), |r| {
                Ok(AuditDomainBreakdown {
                    domain: r.get(0)?,
                    actor_kind: r.get(1)?,
                    outcome: r.get(2)?,
                    event_count: r.get::<_, i64>(3)? as usize,
                    avg_elapsed_us: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut summary = AuditDomainSummary {
            window: window.to_string(),
            breakdown,
            ..Default::default()
        };
        for b in &summary.breakdown {
            summary.total_events += b.event_count;
            if b.domain == "IN_AGENT" {
                summary.in_agent_count += b.event_count;
            } else {
                summary.out_of_agent_count += b.event_count;
            }
            if b.outcome == "failed" || b.outcome == "blocked" {
                summary.failed_or_blocked_count += b.event_count;
            }
            if b.outcome == "recovered" {
                summary.recovered_count += b.event_count;
            }
        }
        Ok(summary)
    }


    pub(super) fn impl_prune_old_audit_events(&self, before_iso: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM audit_events WHERE created_at < ?1", params![before_iso])?;
        Ok(affected)
    }


    pub(super) fn impl_insert_body_checkpoint(&self, rec: &BodyCheckpointRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let active_files = serde_json::to_string(&rec.active_files)?;
        let active_locks = serde_json::to_string(&rec.active_locks)?;
        let verified_facts = serde_json::to_string(&rec.verified_facts)?;
        let open_blockers = serde_json::to_string(&rec.open_blockers)?;
        conn.execute(
            "INSERT OR REPLACE INTO body_checkpoints (
                checkpoint_id, body_id, from_brain, session_id, goal_summary,
                active_files_json, active_locks_json, verified_facts_json, open_blockers_json,
                next_step_hint, token_budget, status, evidence_sha256, created_at,
                resumed_by_brain, resumed_at, tx_epoch,
                fast_weight_snapshot_id, fast_weight_base_model, workspace_root
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                rec.checkpoint_id,
                rec.body_id,
                rec.from_brain,
                rec.session_id,
                rec.goal_summary,
                active_files,
                active_locks,
                verified_facts,
                open_blockers,
                rec.next_step_hint,
                rec.token_budget as i64,
                rec.status,
                rec.evidence_sha256,
                rec.created_at,
                rec.resumed_by_brain,
                rec.resumed_at,
                rec.tx_epoch,
                rec.fast_weight_snapshot_id,
                rec.fast_weight_base_model,
                rec.workspace_root,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_latest_body_checkpoint(
        &self,
        body_id: &str,
        workspace_root: Option<&str>,
        status: &str,
    ) -> Result<Option<BodyCheckpointRecord>> {
        let conn = self.lock_conn()?;
        let mut clauses: Vec<String> = vec!["status = ?1".to_string()];
        let mut bind_vals: Vec<rusqlite::types::Value> =
            vec![rusqlite::types::Value::Text(status.to_string())];
        if let Some(ws) = workspace_root {
            bind_vals.push(rusqlite::types::Value::Text(ws.to_string()));
            clauses.push(format!("workspace_root = ?{}", bind_vals.len()));
        }
        if !body_id.is_empty() {
            bind_vals.push(rusqlite::types::Value::Text(body_id.to_string()));
            clauses.push(format!("body_id = ?{}", bind_vals.len()));
        }
        let sql = format!(
            "SELECT {} FROM body_checkpoints WHERE {} ORDER BY created_at DESC LIMIT 1",
            BODY_CHECKPOINT_SELECT_COLS,
            clauses.join(" AND ")
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query_map(
            rusqlite::params_from_iter(bind_vals.iter()),
            Self::map_body_checkpoint_row,
        )?;
        Ok(rows.next().transpose()?)
    }


    pub(super) fn impl_list_body_checkpoints(&self, status_filter: Option<&str>, limit: usize) -> Result<Vec<BodyCheckpointRecord>> {
        let conn = self.lock_conn()?;
        let st = status_filter.unwrap_or("");
        let lim = if limit == 0 { 20 } else { limit.min(1000) } as i64;
        let (sql, bind_vals) = if st.is_empty() {
            (
                format!(
                    "SELECT {} FROM body_checkpoints ORDER BY created_at DESC LIMIT ?1",
                    BODY_CHECKPOINT_SELECT_COLS
                ),
                vec![rusqlite::types::Value::Integer(lim)],
            )
        } else {
            (
                format!(
                    "SELECT {} FROM body_checkpoints WHERE status = ?1 ORDER BY created_at DESC LIMIT ?2",
                    BODY_CHECKPOINT_SELECT_COLS
                ),
                vec![
                    rusqlite::types::Value::Text(st.to_string()),
                    rusqlite::types::Value::Integer(lim),
                ],
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let out = stmt
            .query_map(
                rusqlite::params_from_iter(bind_vals.iter()),
                Self::map_body_checkpoint_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(out)
    }


    pub(super) fn impl_mark_body_checkpoint_resumed(&self, checkpoint_id: &str, by_brain: &str, resumed_at: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE body_checkpoints
             SET status = 'resumed', resumed_by_brain = ?2, resumed_at = ?3
             WHERE checkpoint_id = ?1 AND status = 'active'",
            params![checkpoint_id, by_brain, resumed_at],
        )?;
        Ok(affected > 0)
    }

}

#[cfg(test)]
mod tests {
    use super::super::SqliteStorageProvider;
    use crate::storage::models::*;
    use chrono::{Duration, Utc};

    fn make_audit(id: &str, domain: &str, target: &str, created_at: String) -> AuditEventRecord {
        AuditEventRecord {
            event_id: id.to_string(),
            trace_id: format!("trace-{}", id),
            session_id: "sess-audit-test".to_string(),
            domain: domain.to_string(),
            actor_kind: "cli_user".to_string(),
            actor_id: "tester".to_string(),
            source_channel: "cli".to_string(),
            category: "asset_op".to_string(),
            action: "read".to_string(),
            target_type: "file".to_string(),
            target_id: target.to_string(),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 100,
            evidence_sha256: "0".repeat(64),
            created_at,
        }
    }

    #[test]
    fn test_query_audit_events_dynamic_where_and_explain_plan() {
        let sq = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        let now = Utc::now();
        let recent_ts = now.to_rfc3339();
        let recent_ts_2 = (now - Duration::seconds(5)).to_rfc3339();
        let old_ts = (now - Duration::hours(2)).to_rfc3339();

        sq.impl_insert_audit_event(&make_audit("e1", "IN_AGENT", "dir/a%b_c.rs", recent_ts))
            .unwrap();
        sq.impl_insert_audit_event(&make_audit("e2", "OUT_OF_AGENT", "dir/aXXXbZc.rs", recent_ts_2))
            .unwrap();
        sq.impl_insert_audit_event(&make_audit("e3", "IN_AGENT", "dir/old.rs", old_ts))
            .unwrap();

        // Empty filter returns all 3
        let all = sq.impl_query_audit_events(&AuditQueryFilter::default()).unwrap();
        assert_eq!(all.len(), 3);

        // Window-only filter excludes old event
        let win = sq
            .impl_query_audit_events(&AuditQueryFilter {
                window: Some("60s".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(win.len(), 2);
        assert!(win.iter().all(|e| e.event_id != "e3"));

        // Domain + window filter intersects cleanly
        let dom_win = sq
            .impl_query_audit_events(&AuditQueryFilter {
                domain: Some("IN_AGENT".to_string()),
                window: Some("60s".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(dom_win.len(), 1);
        assert_eq!(dom_win[0].event_id, "e1");

        // target_contains escapes SQL LIKE wildcards '%' and '_'
        let escaped = sq
            .impl_query_audit_events(&AuditQueryFilter {
                target_contains: Some("a%b_c".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(escaped.len(), 1);
        assert_eq!(escaped[0].event_id, "e1");

        // Summary with empty vs non-empty window
        let sum_all = sq.impl_audit_domain_summary("all").unwrap();
        assert_eq!(sum_all.total_events, 3);
        let sum_60s = sq.impl_audit_domain_summary("60s").unwrap();
        assert_eq!(sum_60s.total_events, 2);

        // Verify EXPLAIN QUERY PLAN uses SEARCH on idx_audit_created_at, not SCAN
        let conn = sq.lock_conn().unwrap();
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT event_id FROM audit_events \
                 WHERE created_at >= ?1 ORDER BY created_at DESC LIMIT ?2",
            )
            .unwrap();
        let details: Vec<String> = stmt
            .query_map(rusqlite::params!["2026-01-01T00:00:00Z", 50i64], |r| r.get(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let joined = details.join(" | ");
        assert!(
            joined.contains("SEARCH") && !joined.contains("SCAN"),
            "expected SEARCH without SCAN in query plan, got: {}",
            joined
        );
    }

    #[test]
    fn test_latest_audit_event_cursor_tracks_newest() {
        let sq = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        assert_eq!(sq.latest_audit_event_cursor().unwrap(), None);

        let t1 = "2026-12-27T10:00:00+00:00".to_string();
        let t2 = "2026-12-27T10:05:00+00:00".to_string();
        sq.impl_insert_audit_event(&make_audit("cur-1", "IN_AGENT", "f1", t1.clone()))
            .unwrap();
        assert_eq!(
            sq.latest_audit_event_cursor().unwrap(),
            Some(("cur-1".to_string(), t1))
        );

        sq.impl_insert_audit_event(&make_audit("cur-2", "IN_AGENT", "f2", t2.clone()))
            .unwrap();
        assert_eq!(
            sq.latest_audit_event_cursor().unwrap(),
            Some(("cur-2".to_string(), t2))
        );
    }

    #[test]
    fn test_body_checkpoint_dynamic_where_filters() {
        let sq = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        let make_cp = |id: &str, body_id: &str, ws: Option<&str>, status: &str, ts: &str| {
            BodyCheckpointRecord {
                checkpoint_id: id.to_string(),
                body_id: body_id.to_string(),
                from_brain: "codex".to_string(),
                session_id: "sess".to_string(),
                goal_summary: "goal".to_string(),
                active_files: vec![],
                active_locks: vec![],
                verified_facts: vec![],
                open_blockers: vec![],
                next_step_hint: "next".to_string(),
                token_budget: 256,
                status: status.to_string(),
                evidence_sha256: "0".repeat(64),
                created_at: ts.to_string(),
                resumed_by_brain: None,
                resumed_at: None,
                tx_epoch: 0,
                fast_weight_snapshot_id: None,
                fast_weight_base_model: None,
                workspace_root: ws.map(|s| s.to_string()),
            }
        };
        sq.impl_insert_body_checkpoint(&make_cp("cp1", "b1", Some("/ws1"), "active", "2026-12-27T01:00:00Z"))
            .unwrap();
        sq.impl_insert_body_checkpoint(&make_cp("cp2", "b2", Some("/ws2"), "resumed", "2026-12-27T02:00:00Z"))
            .unwrap();

        assert_eq!(
            sq.impl_get_latest_body_checkpoint("", Some("/ws1"), "active")
                .unwrap()
                .map(|c| c.checkpoint_id),
            Some("cp1".to_string())
        );
        assert_eq!(
            sq.impl_get_latest_body_checkpoint("b2", None, "resumed")
                .unwrap()
                .map(|c| c.checkpoint_id),
            Some("cp2".to_string())
        );
        assert_eq!(sq.impl_list_body_checkpoints(None, 10).unwrap().len(), 2);
        assert_eq!(sq.impl_list_body_checkpoints(Some("active"), 10).unwrap().len(), 1);
    }
}
