use super::DuckDbStorageProvider;
use anyhow::Result;
use duckdb::params;
use crate::storage::embedding_codec::{decode_embedding_compact_str, encode_embedding_compact_str};
use crate::storage::models::*;

fn map_memory_row(row: &duckdb::Row<'_>) -> duckdb::Result<MemoryRecord> {
    let tags_str: String = row.get(6)?;
    let emb_str: String = row.get(10)?;
    let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
    let embedding = decode_embedding_compact_str(&emb_str);
    let weight_f: f64 = row.get(7)?;
    let refs_str: String = row.get(16)?;
    let contradiction_refs: Vec<String> = serde_json::from_str(&refs_str).unwrap_or_default();
    Ok(MemoryRecord {
        id: row.get(0)?,
        memory_type: row.get(1)?,
        content: row.get(2)?,
        summary: row.get(3)?,
        source_agent: row.get(4)?,
        source_session: row.get(5)?,
        tags,
        weight: weight_f as f32,
        pinned: row.get(8)?,
        status: row.get(9)?,
        embedding,
        provenance: row.get(11)?,
        confidence: row.get(12)?,
        trust_level: row.get(13)?,
        expires_at: row.get(14)?,
        last_verified_at: row.get(15)?,
        contradiction_refs,
        access_count: row.get(17)?,
        last_accessed_at: row.get(18)?,
        demote_count: row.get(19)?,
        demote_reason: row.get(20)?,
        demoted_at: row.get(21)?,
    })
}

impl DuckDbStorageProvider {
    pub(super) fn impl_insert_memory(&self, mem: &MemoryRecord) -> Result<()> {
        mem.validate_trust()?;
        let conn = self.lock_conn()?;
        let tags_str = serde_json::to_string(&mem.tags)?;
        let embedding_str = if mem.status == "archived" {
            "[]".to_string()
        } else {
            encode_embedding_compact_str(&mem.embedding)
        };
        let refs_str = serde_json::to_string(&mem.contradiction_refs)?;
        let expires_at = mem.expires_at.as_deref().map(normalize_rfc3339).transpose()?;
        let last_verified_at = mem.last_verified_at.as_deref().map(normalize_rfc3339).transpose()?;
        let last_accessed_at = mem
            .last_accessed_at
            .as_deref()
            .map(|s| normalize_rfc3339(s).unwrap_or_else(|_| s.to_string()));
        let demoted_at = mem
            .demoted_at
            .as_deref()
            .map(normalize_rfc3339)
            .transpose()?;
        let now = chrono::Utc::now().to_rfc3339();

        conn.execute(
            "INSERT INTO memories (id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, access_count, last_accessed_at, demote_count, demote_reason, demoted_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?23)
             ON CONFLICT(id) DO UPDATE SET
                type = excluded.type,
                content = excluded.content,
                summary = excluded.summary,
                source_agent = COALESCE(excluded.source_agent, memories.source_agent),
                source_session = COALESCE(excluded.source_session, memories.source_session),
                tags = excluded.tags,
                weight = excluded.weight,
                pinned = excluded.pinned,
                status = excluded.status,
                embedding = CASE
                    WHEN excluded.status = 'archived' THEN '[]'
                    WHEN excluded.embedding != '[]' AND excluded.embedding != '' THEN excluded.embedding
                    ELSE memories.embedding
                END,
                provenance = excluded.provenance,
                confidence = excluded.confidence,
                trust_level = excluded.trust_level,
                expires_at = excluded.expires_at,
                last_verified_at = excluded.last_verified_at,
                contradiction_refs = excluded.contradiction_refs,
                access_count = GREATEST(COALESCE(memories.access_count, 0), excluded.access_count),
                last_accessed_at = COALESCE(excluded.last_accessed_at, memories.last_accessed_at),
                demote_count = excluded.demote_count,
                demote_reason = excluded.demote_reason,
                demoted_at = excluded.demoted_at,
                updated_at = excluded.updated_at",
            params![
                mem.id,
                mem.memory_type,
                mem.content,
                mem.summary,
                mem.source_agent,
                mem.source_session,
                tags_str,
                mem.weight as f64,
                mem.pinned,
                mem.status,
                embedding_str,
                mem.provenance,
                mem.confidence as f64,
                mem.trust_level,
                expires_at.as_deref(),
                last_verified_at.as_deref(),
                refs_str,
                mem.access_count,
                last_accessed_at.as_deref(),
                mem.demote_count,
                mem.demote_reason.as_deref(),
                demoted_at.as_deref(),
                now,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_search_memories_fts(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let conn = self.lock_conn()?;
        let query_pattern = format!("%{}%", query);
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
             FROM memories
             WHERE (content ILIKE ?1 OR summary ILIKE ?1 OR tags ILIKE ?1) AND status = 'active' AND (expires_at IS NULL OR TRY_CAST(expires_at AS TIMESTAMPTZ) > now())
               AND trust_level IN ('medium', 'high')
               AND (contradiction_refs = '[]' OR trust_level = 'high')
               AND COALESCE(demote_count, 0) = 0
             ORDER BY updated_at DESC
             LIMIT ?2"
        )?;

        let rows = stmt.query_map(params![query_pattern, limit as i64], map_memory_row)?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }


    pub(super) fn impl_list_all_active_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
               AND (expires_at IS NULL OR TRY_CAST(expires_at AS TIMESTAMPTZ) > now())
             ORDER BY updated_at DESC
             LIMIT ?1"
        )?;

        let rows = stmt.query_map(params![limit as i64], map_memory_row)?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_list_all_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
             FROM memories
             ORDER BY updated_at DESC
             LIMIT ?1",
        )?;

        let rows = stmt
            .query_map(params![limit as i64], map_memory_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_update_memory_status(&self, memory_id: &str, status: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let rows = conn.execute(
            "UPDATE memories
             SET status = ?1,
                 embedding = CASE WHEN ?1 = 'archived' THEN '[]' ELSE embedding END,
                 updated_at = ?3
             WHERE id = ?2 AND status = 'active'",
            params![status, memory_id, now],
        )?;
        Ok(rows)
    }

    pub fn archive_active_memories_containing(&self, needle: &str) -> Result<usize> {
        let needle = needle.trim();
        if needle.is_empty() {
            return Ok(0);
        }
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let rows = conn.execute(
            "UPDATE memories
             SET status = 'archived',
                 embedding = '[]',
                 updated_at = ?2
             WHERE status = 'active' AND strpos(content, ?1) > 0",
            params![needle, now],
        )?;
        Ok(rows)
    }

    pub(super) fn impl_archive_expired_memories(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let rows = conn.execute(
            "UPDATE memories
             SET status = 'archived',
                 embedding = '[]',
                 updated_at = ?1
             WHERE status = 'active'
               AND expires_at IS NOT NULL
               AND TRY_CAST(expires_at AS TIMESTAMPTZ) <= TRY_CAST(?1 AS TIMESTAMPTZ)",
            params![now],
        )?;
        Ok(rows)
    }


    pub(super) fn impl_record_change(&self, change: &ChangeRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let details_str = serde_json::to_string(&change.details)?;
        let created_at = change
            .created_at
            .clone()
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
        conn.execute(
            "INSERT INTO changes (type, target, description, details, source, source_session, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                change.change_type,
                change.target,
                change.description,
                details_str,
                change.source,
                change.source_session,
                created_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             ORDER BY created_at DESC
             LIMIT ?1"
        )?;

        let rows = stmt.query_map(params![limit as i64], |row| {
            let details_str: String = row.get(4)?;
            let details: serde_json::Value = serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));

            Ok(ChangeRecord {
                id: row.get(0)?,
                change_type: row.get(1)?,
                target: row.get(2)?,
                description: row.get(3)?,
                details,
                source: row.get(5)?,
                source_session: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    pub(super) fn impl_list_changes_by_session(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE source_session = ?1
             ORDER BY created_at DESC
             LIMIT ?2"
        )?;

        let rows = stmt.query_map(params![session_id, limit as i64], |row| {
            let details_str: String = row.get(4)?;
            let details: serde_json::Value = serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));

            Ok(ChangeRecord {
                id: row.get(0)?,
                change_type: row.get(1)?,
                target: row.get(2)?,
                description: row.get(3)?,
                details,
                source: row.get(5)?,
                source_session: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    pub(super) fn impl_list_changes_before(
        &self,
        before_iso: &str,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE COALESCE(try_cast(created_at AS TIMESTAMPTZ) < try_cast(?1 AS TIMESTAMPTZ), created_at < ?1)
             ORDER BY created_at ASC, id ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![before_iso, limit as i64], |row| {
                let details_str: String = row.get(4)?;
                let details: serde_json::Value =
                    serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));
                Ok(ChangeRecord {
                    id: row.get(0)?,
                    change_type: row.get(1)?,
                    target: row.get(2)?,
                    description: row.get(3)?,
                    details,
                    source: row.get(5)?,
                    source_session: row.get(6)?,
                    created_at: row.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub(super) fn impl_list_changes_since(
        &self,
        since_iso: &str,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let since_trimmed = since_iso.trim();
        let since_norm = crate::storage::capabilities::parse_flexible_iso_utc(since_trimmed)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| since_trimmed.to_string());
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE COALESCE(try_cast(created_at AS TIMESTAMPTZ) >= try_cast(?1 AS TIMESTAMPTZ), created_at >= ?1)
             ORDER BY COALESCE(try_cast(created_at AS TIMESTAMPTZ), TIMESTAMPTZ '1970-01-01 00:00:00+00') DESC, created_at DESC, id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![since_norm, limit as i64], |row| {
                let details_str: String = row.get(4)?;
                let details: serde_json::Value =
                    serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));
                Ok(ChangeRecord {
                    id: row.get(0)?,
                    change_type: row.get(1)?,
                    target: row.get(2)?,
                    description: row.get(3)?,
                    details,
                    source: row.get(5)?,
                    source_session: row.get(6)?,
                    created_at: row.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub(super) fn impl_prune_old_changes(&self, before_iso: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM changes
             WHERE COALESCE(try_cast(created_at AS TIMESTAMPTZ) < try_cast(?1 AS TIMESTAMPTZ), created_at < ?1)",
            params![before_iso],
        )?;
        Ok(affected)
    }


    pub(super) fn impl_search_memories_fuzzy_db(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let q_trim = query.trim();
        if q_trim.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let pat = format!("%{}%", crate::storage::sqlite_provider::assets_search::escape_sql_like(q_trim));
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
               AND (expires_at IS NULL OR TRY_CAST(expires_at AS TIMESTAMPTZ) > now())
               AND trust_level IN ('medium', 'high')
               AND (contradiction_refs = '[]' OR trust_level = 'high')
               AND COALESCE(demote_count, 0) = 0
               AND (content ILIKE ?1 ESCAPE '\\' OR COALESCE(summary, '') ILIKE ?1 ESCAPE '\\' OR tags ILIKE ?1 ESCAPE '\\')
             ORDER BY pinned DESC, weight DESC, updated_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pat, limit as i64], map_memory_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub(super) fn impl_touch_memories_accessed(&self, ids: &[&str]) -> Result<usize> {
        let mut seen = std::collections::HashSet::with_capacity(ids.len());
        let unique_ids: Vec<&str> = ids
            .iter()
            .copied()
            .map(str::trim)
            .filter(|id| !id.is_empty() && seen.insert(*id))
            .collect();
        if unique_ids.is_empty() {
            return Ok(0);
        }
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now();
        let now_iso = now.to_rfc3339();
        let cutoff_iso = (now - chrono::Duration::seconds(1)).to_rfc3339();
        let mut total_updated = 0usize;
        for chunk in unique_ids.chunks(500) {
            let placeholders = (0..chunk.len())
                .map(|idx| format!("?{}", idx + 3))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "UPDATE memories
                 SET access_count = COALESCE(access_count, 0) + 1,
                     last_accessed_at = ?1
                 WHERE id IN ({placeholders})
                   AND (last_accessed_at IS NULL OR TRY_CAST(last_accessed_at AS TIMESTAMPTZ) <= TRY_CAST(?2 AS TIMESTAMPTZ))"
            );
            let mut sql_params: Vec<&dyn duckdb::ToSql> = Vec::with_capacity(chunk.len() + 2);
            sql_params.push(&now_iso);
            sql_params.push(&cutoff_iso);
            for id in chunk {
                sql_params.push(id);
            }
            total_updated += conn.execute(&sql, sql_params.as_slice())?;
        }
        Ok(total_updated)
    }
}

impl crate::storage::MemoryTouchStore for DuckDbStorageProvider {
    fn touch_memories_accessed(&self, ids: &[&str]) -> Result<usize> {
        self.impl_touch_memories_accessed(ids)
    }
}

impl DuckDbStorageProvider {
    pub(super) fn impl_get_memory_by_id(&self, id: &str) -> Result<Option<MemoryRecord>> {
        let id_trim = id.trim();
        if id_trim.is_empty() {
            return Ok(None);
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
             FROM memories
             WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(params![id_trim], map_memory_row)?;
        let row = rows.next().transpose()?;
        Ok(row)
    }

    pub(super) fn impl_list_quarantined_memories(
        &self,
        limit: usize,
        query: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let q_trim = query.unwrap_or("").trim();
        let conn = self.lock_conn()?;
        if q_trim.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
                 FROM memories
                 WHERE status = 'active'
                   AND (COALESCE(trust_level, 'low') NOT IN ('medium', 'high')
                        OR COALESCE(NULLIF(TRIM(contradiction_refs), ''), '[]') <> '[]')
                 ORDER BY updated_at DESC
                 LIMIT ?1",
            )?;
            let rows = stmt
                .query_map(params![limit as i64], map_memory_row)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            return Ok(rows);
        }
        let pat = format!(
            "%{}%",
            crate::storage::sqlite_provider::assets_search::escape_sql_like(q_trim)
        );
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, CAST(COALESCE(access_count, 0) AS BIGINT), last_accessed_at, CAST(COALESCE(demote_count, 0) AS BIGINT), demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
               AND (COALESCE(trust_level, 'low') NOT IN ('medium', 'high')
                    OR COALESCE(NULLIF(TRIM(contradiction_refs), ''), '[]') <> '[]')
               AND (id ILIKE ?1 ESCAPE '\\'
                    OR content ILIKE ?1 ESCAPE '\\'
                    OR COALESCE(summary, '') ILIKE ?1 ESCAPE '\\'
                    OR COALESCE(tags, '[]') ILIKE ?1 ESCAPE '\\')
             ORDER BY updated_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pat, limit as i64], map_memory_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

impl DuckDbStorageProvider {
    pub(crate) fn list_memory_sensitive_map(&self) -> Result<std::collections::HashMap<String, bool>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT id, COALESCE(sensitive, FALSE) FROM memories")?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let sens: bool = row.get(1)?;
            Ok((id, sens))
        })?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (id, sens) = row?;
            map.insert(id, sens);
        }
        Ok(map)
    }
}

impl crate::storage::MemoryGovernanceStore for DuckDbStorageProvider {
    fn get_memory_by_id(&self, id: &str) -> Result<Option<MemoryRecord>> {
        self.impl_get_memory_by_id(id)
    }

    fn list_quarantined_memories(
        &self,
        limit: usize,
        query: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        self.impl_list_quarantined_memories(limit, query)
    }
}
