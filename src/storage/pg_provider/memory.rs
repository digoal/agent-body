use super::PgStorageProvider;
use anyhow::Result;
use crate::storage::embedding_codec::{decode_embedding_compact_str, encode_embedding_compact_str};
use crate::storage::models::*;

fn map_memory_row(row: &postgres::Row) -> Result<MemoryRecord> {
    let tags_val: serde_json::Value = row.get(6);
    let tags: Vec<String> = serde_json::from_value(tags_val).unwrap_or_default();
    let emb_str: String = row.get(10);
    let embedding = decode_embedding_compact_str(&emb_str);
    let refs_val: serde_json::Value = row.get(16);
    let contradiction_refs: Vec<String> = serde_json::from_value(refs_val).unwrap_or_default();
    let expires_at: Option<chrono::DateTime<chrono::Utc>> = row.get(14);
    let last_verified_at: Option<chrono::DateTime<chrono::Utc>> = row.get(15);
    let access_count: i64 = row.get(17);
    let last_accessed_at: Option<chrono::DateTime<chrono::Utc>> = row.get(18);
    let demote_count: i64 = row.get(19);
    let demote_reason: Option<String> = row.get(20);
    let demoted_at: Option<chrono::DateTime<chrono::Utc>> = row.get(21);
    Ok(MemoryRecord {
        id: row.get(0),
        memory_type: row.get(1),
        content: row.get(2),
        summary: row.get(3),
        source_agent: row.get(4),
        source_session: row.get(5),
        tags,
        weight: row.get(7),
        pinned: row.get(8),
        status: row.get(9),
        embedding,
        provenance: row.get(11),
        confidence: row.get(12),
        trust_level: row.get(13),
        expires_at: expires_at.map(|dt| dt.to_rfc3339()),
        last_verified_at: last_verified_at.map(|dt| dt.to_rfc3339()),
        contradiction_refs,
        access_count,
        last_accessed_at: last_accessed_at.map(|dt| dt.to_rfc3339()),
        demote_count,
        demote_reason,
        demoted_at: demoted_at.map(|dt| dt.to_rfc3339()),
    })
}

fn parse_pg_timestamp(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::TimeZone;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&chrono::Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%#z",
        "%Y-%m-%dT%H:%M:%S%.f%#z",
        "%Y-%m-%dT%H:%M:%S%#z",
    ] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(trimmed, fmt) {
            return Some(dt.with_timezone(&chrono::Utc));
        }
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, fmt) {
            return chrono::Local
                .from_local_datetime(&naive)
                .single()
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .or_else(|| {
                    Some(chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(
                        naive,
                        chrono::Utc,
                    ))
                });
        }
    }
    None
}

fn parse_optional_pg_timestamp(
    field: &str,
    raw: Option<&str>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => parse_pg_timestamp(s)
            .ok_or_else(|| anyhow::anyhow!("invalid PG timestamp for {}: '{}'", field, s))
            .map(Some),
    }
}

pub(crate) fn escape_pg_like_pattern(query: &str) -> String {
    let mut escaped = String::with_capacity(query.len() + 2);
    escaped.push('%');
    for ch in query.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped.push('%');
    escaped
}

impl PgStorageProvider {
    pub(super) fn impl_insert_memory(&self, mem: &MemoryRecord) -> Result<()> {
        mem.validate_trust()?;
        let mut client = self.lock_client()?;
        let expires_at = parse_optional_pg_timestamp("expires_at", mem.expires_at.as_deref())?;
        let last_verified_at =
            parse_optional_pg_timestamp("last_verified_at", mem.last_verified_at.as_deref())?;
        let last_accessed_at =
            parse_optional_pg_timestamp("last_accessed_at", mem.last_accessed_at.as_deref())?;
        let access_count_i32 = mem.access_count.clamp(0, i32::MAX as i64) as i32;
        let demote_count_i32 = mem.demote_count.clamp(0, i32::MAX as i64) as i32;
        let demoted_at = parse_optional_pg_timestamp("demoted_at", mem.demoted_at.as_deref())?;
        let emb_str = if mem.status == "archived" {
            "[]".to_string()
        } else {
            encode_embedding_compact_str(&mem.embedding)
        };
        client.execute(
            "INSERT INTO memories (id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, access_count, last_accessed_at, demote_count, demote_reason, demoted_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22)
             ON CONFLICT (id) DO UPDATE SET
                type = EXCLUDED.type,
                content = EXCLUDED.content,
                summary = EXCLUDED.summary,
                source_agent = COALESCE(EXCLUDED.source_agent, memories.source_agent),
                source_session = COALESCE(EXCLUDED.source_session, memories.source_session),
                tags = EXCLUDED.tags,
                weight = EXCLUDED.weight,
                pinned = EXCLUDED.pinned,
                status = EXCLUDED.status,
                embedding = CASE
                    WHEN EXCLUDED.status = 'archived' THEN '[]'
                    WHEN EXCLUDED.embedding != '[]' AND EXCLUDED.embedding != '' THEN EXCLUDED.embedding
                    ELSE memories.embedding
                END,
                provenance = EXCLUDED.provenance,
                confidence = EXCLUDED.confidence,
                trust_level = EXCLUDED.trust_level,
                expires_at = EXCLUDED.expires_at,
                last_verified_at = EXCLUDED.last_verified_at,
                contradiction_refs = EXCLUDED.contradiction_refs,
                access_count = GREATEST(COALESCE(memories.access_count, 0), EXCLUDED.access_count),
                last_accessed_at = COALESCE(EXCLUDED.last_accessed_at, memories.last_accessed_at),
                demote_count = EXCLUDED.demote_count,
                demote_reason = EXCLUDED.demote_reason,
                demoted_at = EXCLUDED.demoted_at,
                updated_at = NOW()",
            &[
                &mem.id,
                &mem.memory_type,
                &mem.content,
                &mem.summary,
                &mem.source_agent,
                &mem.source_session,
                &serde_json::to_value(&mem.tags)?,
                &mem.weight,
                &mem.pinned,
                &mem.status,
                &emb_str,
                &mem.provenance,
                &mem.confidence,
                &mem.trust_level,
                &expires_at,
                &last_verified_at,
                &serde_json::to_value(&mem.contradiction_refs)?,
                &access_count_i32,
                &last_accessed_at,
                &demote_count_i32,
                &mem.demote_reason,
                &demoted_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_search_memories_fts(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let mut client = self.lock_client()?;
        let like_pattern = escape_pg_like_pattern(query);
        let rows = client.query(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
             FROM memories
             WHERE (fts_doc @@ plainto_tsquery('simple', $1)
                OR content ILIKE $3 ESCAPE '\\'
                OR summary ILIKE $3 ESCAPE '\\'
                OR tags::text ILIKE $3 ESCAPE '\\')
               AND status = 'active'
               AND (expires_at IS NULL OR expires_at > NOW())
               AND trust_level IN ('medium', 'high')
               AND (contradiction_refs = '[]'::jsonb OR trust_level = 'high')
               AND COALESCE(demote_count, 0) = 0
             ORDER BY 
                CASE WHEN fts_doc @@ plainto_tsquery('simple', $1)
                     THEN ts_rank(fts_doc, plainto_tsquery('simple', $1)) + 1.0
                     ELSE 0.5
                END DESC,
                weight DESC
             LIMIT $2",
            &[&query, &(limit as i64), &like_pattern],
        )?;

        let mut results = Vec::new();
        for row in rows {
            results.push(map_memory_row(&row)?);
        }
        Ok(results)
    }


    pub(super) fn impl_list_all_active_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
               AND (expires_at IS NULL OR expires_at > NOW())
             ORDER BY updated_at DESC
             LIMIT $1",
            &[&(limit as i64)],
        )?;

        let mut results = Vec::new();
        for row in rows {
            results.push(map_memory_row(&row)?);
        }
        Ok(results)
    }


    pub(super) fn impl_list_all_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
             FROM memories
             ORDER BY updated_at DESC
             LIMIT $1",
            &[&(limit as i64)],
        )?;

        let mut results = Vec::new();
        for row in rows {
            results.push(map_memory_row(&row)?);
        }
        Ok(results)
    }


    pub(super) fn impl_update_memory_status(&self, memory_id: &str, status: &str) -> Result<usize> {
        let mut client = self.lock_client()?;
        let count = client.execute(
            "UPDATE memories
             SET status = $2,
                 embedding = CASE WHEN $2 = 'archived' THEN '[]' ELSE embedding END,
                 updated_at = NOW()
             WHERE id = $1 AND status = 'active'",
            &[&memory_id, &status],
        )?;
        Ok(count as usize)
    }

    pub fn archive_active_memories_containing(&self, needle: &str) -> Result<usize> {
        let needle = needle.trim();
        if needle.is_empty() {
            return Ok(0);
        }
        let mut client = self.lock_client()?;
        let count = client.execute(
            "UPDATE memories
             SET status = 'archived',
                 embedding = '[]',
                 updated_at = NOW()
             WHERE status = 'active' AND strpos(content, $1) > 0",
            &[&needle],
        )?;
        Ok(count as usize)
    }

    pub(super) fn impl_archive_expired_memories(&self) -> Result<usize> {
        let mut client = self.lock_client()?;
        let count = client.execute(
            "UPDATE memories
             SET status = 'archived',
                 embedding = '[]',
                 updated_at = NOW()
             WHERE status = 'active'
               AND expires_at IS NOT NULL
               AND expires_at <= NOW()",
            &[],
        )?;
        Ok(count as usize)
    }


    pub(super) fn impl_record_change(&self, change: &ChangeRecord) -> Result<()> {
        let mut client = self.lock_client()?;
        let created_ts = change
            .created_at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&chrono::Utc))
            .unwrap_or_else(chrono::Utc::now);
        client.execute(
            "INSERT INTO changes (type, target, description, details, source, source_session, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[
                &change.change_type,
                &change.target,
                &change.description,
                &change.details,
                &change.source,
                &change.source_session,
                &created_ts,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>> {
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes ORDER BY created_at DESC LIMIT $1",
            &[&(limit as i64)],
        )?;

        let mut results = Vec::new();
        for row in rows {
            let id_i64: i64 = row.get(0);
            let created: Option<chrono::DateTime<chrono::Utc>> = row.get(7);
            results.push(ChangeRecord {
                id: Some(id_i64),
                change_type: row.get(1),
                target: row.get(2),
                description: row.get(3),
                details: row.get(4),
                source: row.get(5),
                source_session: row.get(6),
                created_at: created.map(|c| c.to_rfc3339()),
            });
        }
        Ok(results)
    }

    pub(super) fn impl_list_changes_by_session(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE source_session = $1
             ORDER BY created_at DESC
             LIMIT $2",
            &[&session_id, &(limit as i64)],
        )?;

        let mut results = Vec::new();
        for row in rows {
            let id_i64: i64 = row.get(0);
            let created: Option<chrono::DateTime<chrono::Utc>> = row.get(7);
            results.push(ChangeRecord {
                id: Some(id_i64),
                change_type: row.get(1),
                target: row.get(2),
                description: row.get(3),
                details: row.get(4),
                source: row.get(5),
                source_session: row.get(6),
                created_at: created.map(|c| c.to_rfc3339()),
            });
        }
        Ok(results)
    }

    pub(super) fn impl_list_changes_before(
        &self,
        before_iso: &str,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let cutoff_dt = chrono::DateTime::parse_from_rfc3339(before_iso)?.with_timezone(&chrono::Utc);
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE created_at < $1
             ORDER BY created_at ASC, id ASC
             LIMIT $2",
            &[&cutoff_dt, &(limit as i64)],
        )?;
        let mut results = Vec::new();
        for row in rows {
            let id_i64: i64 = row.get(0);
            let created: Option<chrono::DateTime<chrono::Utc>> = row.get(7);
            results.push(ChangeRecord {
                id: Some(id_i64),
                change_type: row.get(1),
                target: row.get(2),
                description: row.get(3),
                details: row.get(4),
                source: row.get(5),
                source_session: row.get(6),
                created_at: created.map(|c| c.to_rfc3339()),
            });
        }
        Ok(results)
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
        let since_dt = crate::storage::capabilities::parse_flexible_iso_utc(since_trimmed)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "invalid ISO timestamp for list_changes_since: {}",
                    since_trimmed
                )
            })?;
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE created_at >= $1
             ORDER BY created_at DESC, id DESC
             LIMIT $2",
            &[&since_dt, &(limit as i64)],
        )?;
        let mut results = Vec::new();
        for row in rows {
            let id_i64: i64 = row.get(0);
            let created: Option<chrono::DateTime<chrono::Utc>> = row.get(7);
            results.push(ChangeRecord {
                id: Some(id_i64),
                change_type: row.get(1),
                target: row.get(2),
                description: row.get(3),
                details: row.get(4),
                source: row.get(5),
                source_session: row.get(6),
                created_at: created.map(|c| c.to_rfc3339()),
            });
        }
        Ok(results)
    }

    pub(super) fn impl_prune_old_changes(&self, before_iso: &str) -> Result<usize> {
        let cutoff_dt = chrono::DateTime::parse_from_rfc3339(before_iso)?.with_timezone(&chrono::Utc);
        let mut client = self.lock_client()?;
        let affected = client.execute("DELETE FROM changes WHERE created_at < $1", &[&cutoff_dt])?;
        Ok(affected as usize)
    }


    pub(super) fn impl_search_memories_fuzzy_db(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let q_trim = query.trim();
        if q_trim.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let mut client = self.lock_client()?;
        let pat = format!("%{}%", crate::storage::sqlite_provider::assets_search::escape_sql_like(q_trim));
        let rows = client.query(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
               AND (expires_at IS NULL OR expires_at > NOW())
               AND trust_level IN ('medium', 'high')
               AND (contradiction_refs = '[]'::jsonb OR trust_level = 'high')
               AND COALESCE(demote_count, 0) = 0
               AND (content ILIKE $1 ESCAPE '\\' OR coalesce(summary, '') ILIKE $1 ESCAPE '\\' OR tags::text ILIKE $1 ESCAPE '\\')
             ORDER BY pinned DESC, weight DESC, updated_at DESC
             LIMIT $2",
            &[&pat, &(limit as i64)],
        )?;
        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            results.push(map_memory_row(&row)?);
        }
        Ok(results)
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
        let mut client = self.lock_client()?;
        let mut total_updated = 0usize;
        for chunk in unique_ids.chunks(500) {
            let chunk_vec: Vec<&str> = chunk.to_vec();
            let affected = client.execute(
                "UPDATE memories
                 SET access_count = COALESCE(access_count, 0) + 1,
                     last_accessed_at = NOW()
                 WHERE id = ANY($1)
                   AND (last_accessed_at IS NULL OR last_accessed_at <= NOW() - INTERVAL '1 second')",
                &[&chunk_vec],
            )?;
            total_updated += affected as usize;
        }
        Ok(total_updated)
    }
}

impl crate::storage::MemoryTouchStore for PgStorageProvider {
    fn touch_memories_accessed(&self, ids: &[&str]) -> Result<usize> {
        self.impl_touch_memories_accessed(ids)
    }
}

impl PgStorageProvider {
    pub(super) fn impl_get_memory_by_id(&self, id: &str) -> Result<Option<MemoryRecord>> {
        let id_trim = id.trim();
        if id_trim.is_empty() {
            return Ok(None);
        }
        let mut client = self.lock_client()?;
        let row = client.query_opt(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
             FROM memories
             WHERE id = $1",
            &[&id_trim],
        )?;
        row.as_ref().map(map_memory_row).transpose()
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
        let mut client = self.lock_client()?;
        let rows = if q_trim.is_empty() {
            client.query(
                "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
                 FROM memories
                 WHERE status = 'active'
                   AND (COALESCE(trust_level, 'low') NOT IN ('medium', 'high')
                        OR COALESCE(contradiction_refs, '[]'::jsonb) <> '[]'::jsonb)
                 ORDER BY updated_at DESC
                 LIMIT $1",
                &[&(limit as i64)],
            )?
        } else {
            let pat = format!(
                "%{}%",
                crate::storage::sqlite_provider::assets_search::escape_sql_like(q_trim)
            );
            client.query(
                "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0)::BIGINT, last_accessed_at, COALESCE(demote_count, 0)::BIGINT, demote_reason, demoted_at
                 FROM memories
                 WHERE status = 'active'
                   AND (COALESCE(trust_level, 'low') NOT IN ('medium', 'high')
                        OR COALESCE(contradiction_refs, '[]'::jsonb) <> '[]'::jsonb)
                   AND (id ILIKE $1 ESCAPE '\\'
                        OR content ILIKE $1 ESCAPE '\\'
                        OR COALESCE(summary, '') ILIKE $1 ESCAPE '\\'
                        OR COALESCE(tags::text, '[]') ILIKE $1 ESCAPE '\\')
                 ORDER BY updated_at DESC
                 LIMIT $2",
                &[&pat, &(limit as i64)],
            )?
        };
        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            results.push(map_memory_row(&row)?);
        }
        Ok(results)
    }
}

impl PgStorageProvider {
    pub(crate) fn list_memory_sensitive_map(&self) -> Result<std::collections::HashMap<String, bool>> {
        let mut client = self.lock_client()?;
        let rows = client.query("SELECT id, COALESCE(sensitive, FALSE) FROM memories", &[])?;
        let mut map = std::collections::HashMap::with_capacity(rows.len());
        for row in rows {
            let id: String = row.get(0);
            let sens: bool = row.get(1);
            map.insert(id, sens);
        }
        Ok(map)
    }
}

impl crate::storage::MemoryGovernanceStore for PgStorageProvider {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aud035_parse_pg_timestamp_formats() {
        let rfc = parse_pg_timestamp("2026-12-22T09:00:00+08:00").expect("rfc3339");
        assert_eq!(rfc.to_rfc3339(), "2026-12-22T01:00:00+00:00");

        let pg_short = parse_pg_timestamp("2026-12-22 09:00:00+08").expect("pg short tz");
        assert_eq!(pg_short.to_rfc3339(), "2026-12-22T01:00:00+00:00");

        let pg_frac = parse_pg_timestamp("2026-12-22 09:00:00.123456+08:00").expect("pg frac tz");
        assert_eq!(pg_frac.timestamp(), rfc.timestamp());

        let naive = parse_pg_timestamp("2026-12-22 09:00:00").expect("naive");
        assert!(naive.timestamp() > 0);
        assert!(parse_pg_timestamp("   ").is_none());
    }

    #[test]
    fn test_parse_optional_pg_timestamp_rejects_malformed() {
        assert!(parse_optional_pg_timestamp("expires_at", None)
            .expect("none ok")
            .is_none());
        assert!(parse_optional_pg_timestamp("expires_at", Some("   "))
            .expect("blank ok")
            .is_none());
        assert!(
            parse_optional_pg_timestamp("expires_at", Some("2026-12-22T09:00:00+08:00"))
                .expect("valid rfc3339")
                .is_some()
        );
        let err = parse_optional_pg_timestamp("expires_at", Some("not-a-timestamp"))
            .expect_err("malformed must error");
        assert!(err.to_string().contains("expires_at"));
    }

    #[test]
    fn test_escape_pg_like_pattern_escapes_wildcards() {
        assert_eq!(escape_pg_like_pattern("hello"), "%hello%");
        assert_eq!(escape_pg_like_pattern("100%_a\\b"), "%100\\%\\_a\\\\b%");
        assert_eq!(escape_pg_like_pattern("%"), "%\\%%");
        assert_eq!(escape_pg_like_pattern("_"), "%\\_%");
    }
}
