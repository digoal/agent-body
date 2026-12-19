use anyhow::Result;

use super::PgStorageProvider;
use crate::storage::models::AgentArtifactRecord;
use crate::storage::ArtifactRegistryStore;

fn map_pg_artifact_row(row: &postgres::Row) -> AgentArtifactRecord {
    let meta_raw: String = row.get(12);
    let metadata_json: serde_json::Value =
        serde_json::from_str(&meta_raw).unwrap_or_else(|_| serde_json::json!({}));
    AgentArtifactRecord {
        id: row.get(0),
        artifact_kind: row.get(1),
        canonical_name: row.get(2),
        source_agent: row.get(3),
        location: row.get(4),
        description: row.get(5),
        content_sha256: row.get(6),
        listen_port: row.get(7),
        is_canonical: row.get(8),
        status: row.get(9),
        discovered_at: row.get(10),
        updated_at: row.get(11),
        metadata_json,
    }
}

impl ArtifactRegistryStore for PgStorageProvider {
    fn upsert_agent_artifact(&self, rec: &AgentArtifactRecord) -> Result<()> {
        let mut client = self.lock_client()?;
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
        client.execute(
            "INSERT INTO agent_artifacts (
                 id, artifact_kind, canonical_name, source_agent, location,
                 description, content_sha256, listen_port, is_canonical,
                 status, discovered_at, updated_at, metadata_json
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (artifact_kind, canonical_name, source_agent, location) DO UPDATE SET
                 description = excluded.description,
                 content_sha256 = excluded.content_sha256,
                 listen_port = excluded.listen_port,
                 is_canonical = excluded.is_canonical,
                 status = excluded.status,
                 updated_at = excluded.updated_at,
                 metadata_json = excluded.metadata_json",
            &[
                &rec.id,
                &rec.artifact_kind,
                &rec.canonical_name,
                &rec.source_agent,
                &rec.location,
                &rec.description,
                &rec.content_sha256,
                &rec.listen_port,
                &rec.is_canonical,
                &status,
                &discovered_at,
                &updated_at,
                &meta_str,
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
        let mut client = self.lock_client()?;
        let kind_opt = artifact_kind.map(str::trim).filter(|s| !s.is_empty());
        let status_opt = status.map(str::trim).filter(|s| !s.is_empty());
        let lim = limit as i64;
        let rows = client.query(
            "SELECT id, artifact_kind, canonical_name, source_agent, location,
                    description, content_sha256, listen_port, is_canonical,
                    status, discovered_at, updated_at, metadata_json
             FROM agent_artifacts
             WHERE ($1::TEXT IS NULL OR artifact_kind = $1)
               AND ($2::TEXT IS NULL OR status = $2)
             ORDER BY is_canonical DESC, artifact_kind ASC, canonical_name ASC, source_agent ASC, location ASC
             LIMIT $3",
            &[&kind_opt, &status_opt, &lim],
        )?;
        Ok(rows.iter().map(map_pg_artifact_row).collect())
    }

    fn get_agent_artifact(&self, id: &str) -> Result<Option<AgentArtifactRecord>> {
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, artifact_kind, canonical_name, source_agent, location,
                    description, content_sha256, listen_port, is_canonical,
                    status, discovered_at, updated_at, metadata_json
             FROM agent_artifacts
             WHERE id = $1",
            &[&id],
        )?;
        Ok(rows.first().map(map_pg_artifact_row))
    }

    fn set_agent_artifact_canonical_state(
        &self,
        id: &str,
        is_canonical: bool,
        status: &str,
        metadata_json: &serde_json::Value,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now().to_rfc3339();
        let meta_str = serde_json::to_string(metadata_json)?;
        let updated = client.execute(
            "UPDATE agent_artifacts
             SET is_canonical = $2,
                 status = $3,
                 metadata_json = $4,
                 updated_at = $5
             WHERE id = $1",
            &[&id, &is_canonical, &status, &meta_str, &now],
        )?;
        Ok(updated > 0)
    }

    fn mark_missing_agent_artifacts_not_in(
        &self,
        source_agent: &str,
        active_ids: &[String],
    ) -> Result<usize> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now().to_rfc3339();
        if active_ids.is_empty() {
            let changed = client.execute(
                "UPDATE agent_artifacts
                 SET status = 'missing', updated_at = $2
                 WHERE source_agent = $1 AND status <> 'missing'",
                &[&source_agent, &now],
            )?;
            return Ok(changed as usize);
        }
        let changed = client.execute(
            "UPDATE agent_artifacts
             SET status = 'missing', updated_at = $2
             WHERE source_agent = $1 AND status <> 'missing' AND NOT (id = ANY($3))",
            &[&source_agent, &now, &active_ids],
        )?;
        Ok(changed as usize)
    }
}
