use anyhow::Result;
use rusqlite::{params, ToSql};

use super::SqliteStorageProvider;
use crate::storage::models::AgentArtifactRecord;
use crate::storage::ArtifactRegistryStore;

fn map_artifact_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AgentArtifactRecord> {
    let meta_raw: String = row.get(12)?;
    let metadata_json: serde_json::Value =
        serde_json::from_str(&meta_raw).unwrap_or_else(|_| serde_json::json!({}));
    Ok(AgentArtifactRecord {
        id: row.get(0)?,
        artifact_kind: row.get(1)?,
        canonical_name: row.get(2)?,
        source_agent: row.get(3)?,
        location: row.get(4)?,
        description: row.get(5)?,
        content_sha256: row.get(6)?,
        listen_port: row.get(7)?,
        is_canonical: row.get::<_, i64>(8)? != 0,
        status: row.get(9)?,
        discovered_at: row.get(10)?,
        updated_at: row.get(11)?,
        metadata_json,
    })
}

impl ArtifactRegistryStore for SqliteStorageProvider {
    fn upsert_agent_artifact(&self, rec: &AgentArtifactRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let discovered_at = if rec.discovered_at.trim().is_empty() {
            now.as_str()
        } else {
            rec.discovered_at.as_str()
        };
        let updated_at = if rec.updated_at.trim().is_empty() {
            now.as_str()
        } else {
            rec.updated_at.as_str()
        };
        let status = if rec.status.trim().is_empty() {
            "active"
        } else {
            rec.status.as_str()
        };
        let meta_str = serde_json::to_string(&rec.metadata_json)?;
        conn.execute(
            "INSERT INTO agent_artifacts (
                 id, artifact_kind, canonical_name, source_agent, location,
                 description, content_sha256, listen_port, is_canonical,
                 status, discovered_at, updated_at, metadata_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(artifact_kind, canonical_name, source_agent, location) DO UPDATE SET
                 description = excluded.description,
                 content_sha256 = excluded.content_sha256,
                 listen_port = excluded.listen_port,
                 is_canonical = excluded.is_canonical,
                 status = excluded.status,
                 updated_at = excluded.updated_at,
                 metadata_json = excluded.metadata_json",
            params![
                rec.id,
                rec.artifact_kind,
                rec.canonical_name,
                rec.source_agent,
                rec.location,
                rec.description,
                rec.content_sha256,
                rec.listen_port,
                if rec.is_canonical { 1i64 } else { 0i64 },
                status,
                discovered_at,
                updated_at,
                meta_str,
            ],
        )?;
        Ok(())
    }

    fn list_agent_artifacts(
        &self,
        artifact_kind: Option<&str>,
        status: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AgentArtifactRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut clauses: Vec<&str> = Vec::new();
        let mut param_vals: Vec<Box<dyn ToSql>> = Vec::new();

        if let Some(kind) = artifact_kind.map(str::trim).filter(|s| !s.is_empty()) {
            clauses.push("artifact_kind = ?");
            param_vals.push(Box::new(kind.to_string()));
        }
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            clauses.push("status = ?");
            param_vals.push(Box::new(st.to_string()));
        }
        param_vals.push(Box::new(limit as i64));

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT id, artifact_kind, canonical_name, source_agent, location,
                    description, content_sha256, listen_port, is_canonical,
                    status, discovered_at, updated_at, metadata_json
             FROM agent_artifacts
             {}
             ORDER BY is_canonical DESC, artifact_kind ASC, canonical_name ASC, source_agent ASC, location ASC
             LIMIT ?",
            where_sql
        );
        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn ToSql> = param_vals.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), map_artifact_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    fn get_agent_artifact(&self, id: &str) -> Result<Option<AgentArtifactRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, artifact_kind, canonical_name, source_agent, location,
                    description, content_sha256, listen_port, is_canonical,
                    status, discovered_at, updated_at, metadata_json
             FROM agent_artifacts
             WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(map_artifact_row(row)?))
        } else {
            Ok(None)
        }
    }

    fn set_agent_artifact_canonical_state(
        &self,
        id: &str,
        is_canonical: bool,
        status: &str,
        metadata_json: &serde_json::Value,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let meta_str = serde_json::to_string(metadata_json)?;
        let updated = conn.execute(
            "UPDATE agent_artifacts
             SET is_canonical = ?2,
                 status = ?3,
                 metadata_json = ?4,
                 updated_at = ?5
             WHERE id = ?1",
            params![
                id,
                if is_canonical { 1i64 } else { 0i64 },
                status,
                meta_str,
                now,
            ],
        )?;
        Ok(updated > 0)
    }

    fn mark_missing_agent_artifacts_not_in(
        &self,
        source_agent: &str,
        active_ids: &[String],
    ) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        if active_ids.is_empty() {
            let changed = conn.execute(
                "UPDATE agent_artifacts
                 SET status = 'missing', updated_at = ?2
                 WHERE source_agent = ?1 AND status != 'missing'",
                params![source_agent, now],
            )?;
            return Ok(changed);
        }
        let placeholders = std::iter::repeat_n("?", active_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "UPDATE agent_artifacts
             SET status = 'missing', updated_at = ?
             WHERE source_agent = ? AND status != 'missing' AND id NOT IN ({})",
            placeholders
        );
        let mut param_vals: Vec<Box<dyn ToSql>> = Vec::with_capacity(active_ids.len() + 2);
        param_vals.push(Box::new(now));
        param_vals.push(Box::new(source_agent.to_string()));
        for id in active_ids {
            param_vals.push(Box::new(id.clone()));
        }
        let refs: Vec<&dyn ToSql> = param_vals.iter().map(|b| b.as_ref()).collect();
        let changed = conn.execute(&sql, refs.as_slice())?;
        Ok(changed)
    }
}
