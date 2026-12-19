use anyhow::Result;
use duckdb::params;

use super::DuckDbStorageProvider;
use crate::storage::models::AgentArtifactRecord;
use crate::storage::ArtifactRegistryStore;

fn map_duck_artifact_row(row: &duckdb::Row<'_>) -> duckdb::Result<AgentArtifactRecord> {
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
        is_canonical: row.get(8)?,
        status: row.get(9)?,
        discovered_at: row.get(10)?,
        updated_at: row.get(11)?,
        metadata_json,
    })
}

impl ArtifactRegistryStore for DuckDbStorageProvider {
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

        let existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM agent_artifacts
                 WHERE artifact_kind = ?1 AND canonical_name = ?2
                   AND source_agent = ?3 AND location = ?4",
                params![
                    rec.artifact_kind,
                    rec.canonical_name,
                    rec.source_agent,
                    rec.location
                ],
                |r| r.get(0),
            )
            .ok();

        if let Some(eid) = existing_id {
            conn.execute(
                "UPDATE agent_artifacts
                 SET description = ?2,
                     content_sha256 = ?3,
                     listen_port = ?4,
                     is_canonical = ?5,
                     status = ?6,
                     updated_at = ?7,
                     metadata_json = ?8
                 WHERE id = ?1",
                params![
                    eid,
                    rec.description,
                    rec.content_sha256,
                    rec.listen_port,
                    rec.is_canonical,
                    status,
                    updated_at,
                    meta_str,
                ],
            )?;
        } else {
            conn.execute(
                "INSERT INTO agent_artifacts (
                     id, artifact_kind, canonical_name, source_agent, location,
                     description, content_sha256, listen_port, is_canonical,
                     status, discovered_at, updated_at, metadata_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    rec.id,
                    rec.artifact_kind,
                    rec.canonical_name,
                    rec.source_agent,
                    rec.location,
                    rec.description,
                    rec.content_sha256,
                    rec.listen_port,
                    rec.is_canonical,
                    status,
                    discovered_at,
                    updated_at,
                    meta_str,
                ],
            )?;
        }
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
        let kind_opt = artifact_kind.map(str::trim).filter(|s| !s.is_empty());
        let status_opt = status.map(str::trim).filter(|s| !s.is_empty());
        let lim = limit as i64;
        let rows = match (kind_opt, status_opt) {
            (Some(k), Some(st)) => {
                let mut stmt = conn.prepare(
                    "SELECT id, artifact_kind, canonical_name, source_agent, location,
                            description, content_sha256, listen_port, is_canonical,
                            status, discovered_at, updated_at, metadata_json
                     FROM agent_artifacts
                     WHERE artifact_kind = ?1 AND status = ?2
                     ORDER BY is_canonical DESC, artifact_kind ASC, canonical_name ASC, source_agent ASC, location ASC
                     LIMIT ?3",
                )?;
                stmt.query_map(params![k, st, lim], map_duck_artifact_row)?
                    .collect::<duckdb::Result<Vec<_>>>()?
            }
            (Some(k), None) => {
                let mut stmt = conn.prepare(
                    "SELECT id, artifact_kind, canonical_name, source_agent, location,
                            description, content_sha256, listen_port, is_canonical,
                            status, discovered_at, updated_at, metadata_json
                     FROM agent_artifacts
                     WHERE artifact_kind = ?1
                     ORDER BY is_canonical DESC, artifact_kind ASC, canonical_name ASC, source_agent ASC, location ASC
                     LIMIT ?2",
                )?;
                stmt.query_map(params![k, lim], map_duck_artifact_row)?
                    .collect::<duckdb::Result<Vec<_>>>()?
            }
            (None, Some(st)) => {
                let mut stmt = conn.prepare(
                    "SELECT id, artifact_kind, canonical_name, source_agent, location,
                            description, content_sha256, listen_port, is_canonical,
                            status, discovered_at, updated_at, metadata_json
                     FROM agent_artifacts
                     WHERE status = ?1
                     ORDER BY is_canonical DESC, artifact_kind ASC, canonical_name ASC, source_agent ASC, location ASC
                     LIMIT ?2",
                )?;
                stmt.query_map(params![st, lim], map_duck_artifact_row)?
                    .collect::<duckdb::Result<Vec<_>>>()?
            }
            (None, None) => {
                let mut stmt = conn.prepare(
                    "SELECT id, artifact_kind, canonical_name, source_agent, location,
                            description, content_sha256, listen_port, is_canonical,
                            status, discovered_at, updated_at, metadata_json
                     FROM agent_artifacts
                     ORDER BY is_canonical DESC, artifact_kind ASC, canonical_name ASC, source_agent ASC, location ASC
                     LIMIT ?1",
                )?;
                stmt.query_map(params![lim], map_duck_artifact_row)?
                    .collect::<duckdb::Result<Vec<_>>>()?
            }
        };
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
        let mut rows = stmt.query_map(params![id], map_duck_artifact_row)?;
        if let Some(row) = rows.next() {
            Ok(Some(row?))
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
            params![id, is_canonical, status, meta_str, now],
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
        let mut stmt = conn.prepare(
            "SELECT id FROM agent_artifacts WHERE source_agent = ?1 AND status != 'missing'",
        )?;
        let existing_ids: Vec<String> = stmt
            .query_map(params![source_agent], |r| r.get(0))?
            .collect::<duckdb::Result<Vec<_>>>()?;
        drop(stmt);

        let keep: std::collections::HashSet<&str> =
            active_ids.iter().map(String::as_str).collect();
        let mut changed = 0usize;
        for id in existing_ids {
            if !keep.contains(id.as_str()) {
                changed += conn.execute(
                    "UPDATE agent_artifacts SET status = 'missing', updated_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
            }
        }
        Ok(changed)
    }
}
