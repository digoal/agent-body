use super::SqliteStorageProvider;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use crate::storage::models::*;

fn map_memory_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRecord> {
    let tags_str: String = row.get(6)?;
    let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();
    let embedding = super::decode_embedding_value(row.get_ref(10)?);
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
        weight: row.get(7)?,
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

impl SqliteStorageProvider {
    pub(super) fn impl_insert_memory(&self, mem: &MemoryRecord) -> Result<()> {
        mem.validate_trust()?;
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteWrite);
        let conn = self.lock_conn()?;
        let tags_str = serde_json::to_string(&mem.tags)?;
        let emb_blob: Vec<u8> = if mem.status == "archived" {
            Vec::new()
        } else {
            super::encode_embedding_blob(&mem.embedding)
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
        let is_sensitive: i64 = if mem.content.contains("<REDACTED")
            || mem
                .summary
                .as_deref()
                .is_some_and(|s| s.contains("<REDACTED"))
            || mem.tags.iter().any(|t| t.contains("<REDACTED"))
        {
            1
        } else {
            0
        };

        conn.execute(
            "INSERT INTO memories (id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, access_count, last_accessed_at, demote_count, demote_reason, demoted_at, sensitive)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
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
                    WHEN excluded.status = 'archived' THEN X''
                    WHEN length(excluded.embedding) > 0 AND excluded.embedding != '[]' THEN excluded.embedding
                    ELSE memories.embedding
                END,
                provenance = excluded.provenance,
                confidence = excluded.confidence,
                trust_level = excluded.trust_level,
                expires_at = excluded.expires_at,
                last_verified_at = excluded.last_verified_at,
                contradiction_refs = excluded.contradiction_refs,
                access_count = MAX(COALESCE(memories.access_count, 0), excluded.access_count),
                last_accessed_at = COALESCE(excluded.last_accessed_at, memories.last_accessed_at),
                demote_count = excluded.demote_count,
                demote_reason = excluded.demote_reason,
                demoted_at = excluded.demoted_at,
                sensitive = MAX(COALESCE(memories.sensitive, 0), excluded.sensitive),
                updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')",
            params![
                mem.id,
                mem.memory_type,
                mem.content,
                mem.summary,
                mem.source_agent,
                mem.source_session,
                tags_str,
                mem.weight,
                mem.pinned,
                mem.status,
                emb_blob,
                mem.provenance,
                mem.confidence,
                mem.trust_level,
                expires_at.as_deref(),
                last_verified_at.as_deref(),
                refs_str,
                mem.access_count,
                last_accessed_at.as_deref(),
                mem.demote_count,
                mem.demote_reason.as_deref(),
                demoted_at.as_deref(),
                is_sensitive,
            ],
        )?;
        Ok(())
    }


fn matches_short_ascii_word_boundary(rec: &MemoryRecord, q_lower: &str) -> bool {
    let check = |s: &str| {
        s.to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .any(|w| w == q_lower)
    };
    check(&rec.content)
        || rec.summary.as_deref().is_some_and(check)
        || rec.tags.iter().any(|t| check(t))
}

    pub(super) fn impl_search_memories_fts(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let candidates = super::build_fts_query_candidates(query);
        if candidates.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT m.id, m.type, m.content, m.summary, m.source_agent, m.source_session, m.tags, m.weight, m.pinned, m.status, m.embedding, m.provenance, m.confidence, m.trust_level, m.expires_at, m.last_verified_at, m.contradiction_refs, COALESCE(m.access_count, 0), m.last_accessed_at, COALESCE(m.demote_count, 0), m.demote_reason, m.demoted_at
             FROM memories_fts f
             JOIN memories m ON f.rowid = m.rowid
             WHERE memories_fts MATCH ?1 AND m.status = 'active'
               AND (m.expires_at IS NULL OR julianday(m.expires_at) > julianday('now'))
              AND m.trust_level IN ('medium', 'high')
              AND (m.contradiction_refs = '[]' OR m.trust_level = 'high')
              AND COALESCE(m.demote_count, 0) = 0
             ORDER BY bm25(memories_fts, 1.5, 3.0, 2.5), m.updated_at DESC, m.rowid DESC
             LIMIT ?2"
        )?;

        let mut merged: Vec<MemoryRecord> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();
        let mut last_fts_err: Option<anyhow::Error> = None;
        'fts_loop: for fts_q in &candidates {
            let mapped = match stmt.query_map(params![fts_q, limit as i64], map_memory_row) {
                Ok(m) => m,
                Err(e) => {
                    last_fts_err = Some(e.into());
                    continue;
                }
            };
            for row in mapped {
                let row = match row {
                    Ok(r) => r,
                    Err(e) => {
                        last_fts_err = Some(e.into());
                        continue 'fts_loop;
                    }
                };
                if seen_ids.insert(row.id.clone()) {
                    merged.push(row);
                    if merged.len() >= limit {
                        break 'fts_loop;
                    }
                }
            }
            if !merged.is_empty() {
                break;
            }
        }

        if merged.is_empty() {
            if let Some(err) = last_fts_err {
                eprintln!("[SQLite][FTS] 查询候选回退 LIKE ({}): {}", query, err);
            }
            let kw = format!("%{}%", super::audit::escape_like_literal(&query.trim().to_lowercase()));
            let mut like_stmt = conn.prepare(
                "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
                 FROM memories
                 WHERE status = 'active'
                   AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))
                   AND trust_level IN ('medium', 'high')
                   AND (contradiction_refs = '[]' OR trust_level = 'high')
                   AND COALESCE(demote_count, 0) = 0
                   AND (lower(content) LIKE ?1 ESCAPE '\\' OR lower(COALESCE(summary, '')) LIKE ?1 ESCAPE '\\' OR lower(tags) LIKE ?1 ESCAPE '\\')
                 ORDER BY updated_at DESC
                 LIMIT ?2",
            )?;
            let q_lower = query.trim().to_ascii_lowercase();
            let is_short_ascii = q_lower.is_ascii() && q_lower.len() <= 3;
            let rows = like_stmt.query_map(params![kw, limit as i64], map_memory_row)?;
            for r in rows {
                let rec = r?;
                if is_short_ascii && !Self::matches_short_ascii_word_boundary(&rec, &q_lower) {
                    continue;
                }
                if seen_ids.insert(rec.id.clone()) {
                    merged.push(rec);
                    if merged.len() >= limit {
                        break;
                    }
                }
            }
        }

        Ok(merged)
    }


    pub(super) fn impl_search_memories_fuzzy_db(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let q_trim = query.trim();
        if q_trim.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let pat = format!("%{}%", super::assets_search::escape_sql_like(&q_trim.to_lowercase()));
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
                   AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))
                   AND trust_level IN ('medium', 'high')
                   AND (contradiction_refs = '[]' OR trust_level = 'high')
                   AND COALESCE(demote_count, 0) = 0
               AND (LOWER(content) LIKE ?1 ESCAPE '\\'
                    OR LOWER(COALESCE(summary, '')) LIKE ?1 ESCAPE '\\'
                    OR LOWER(tags) LIKE ?1 ESCAPE '\\')
             ORDER BY pinned DESC, weight DESC, updated_at DESC
             LIMIT ?2",
        )?;
        let q_lower = q_trim.to_ascii_lowercase();
        let is_short_ascii = q_lower.is_ascii() && q_lower.len() <= 3;
        let rows = stmt
            .query_map(params![pat, limit as i64], map_memory_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|rec| !is_short_ascii || Self::matches_short_ascii_word_boundary(rec, &q_lower))
            .collect();
        Ok(rows)
    }


    pub(super) fn impl_list_all_active_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
                   AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))
             ORDER BY updated_at DESC
             LIMIT ?1"
        )?;

        let rows = stmt.query_map(params![limit as i64], map_memory_row)?.collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_list_all_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
             FROM memories
             ORDER BY updated_at DESC
             LIMIT ?1",
        )?;

        let rows = stmt
            .query_map(params![limit as i64], map_memory_row)?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_update_memory_status(&self, memory_id: &str, status: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let rows = conn.execute(
            "UPDATE memories
             SET status = ?2,
                 embedding = CASE WHEN ?2 = 'archived' THEN X'' ELSE embedding END,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')
             WHERE id = ?1 AND status = 'active'",
            params![memory_id, status],
        )?;
        Ok(rows)
    }

    pub fn archive_active_memories_containing(&self, needle: &str) -> Result<usize> {
        let needle = needle.trim();
        if needle.is_empty() {
            return Ok(0);
        }
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteWrite);
        let conn = self.lock_conn()?;
        let rows = conn.execute(
            "UPDATE memories
             SET status = 'archived',
                 embedding = X'',
                 updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')
             WHERE status = 'active' AND instr(content, ?1) > 0",
            params![needle],
        )?;
        Ok(rows)
    }

    pub(super) fn impl_archive_expired_memories(&self) -> Result<usize> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteWrite);
        let conn = self.lock_conn()?;
        let rows = conn.execute(
            "UPDATE memories
             SET status = 'archived',
                 embedding = X'',
                 updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')
             WHERE status = 'active'
               AND expires_at IS NOT NULL
               AND julianday(expires_at) <= julianday('now')",
            [],
        )?;
        Ok(rows)
    }


    pub(super) fn impl_record_change(&self, change: &ChangeRecord) -> Result<()> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteWrite);
        let conn = self.lock_conn()?;
        let details_str = serde_json::to_string(&change.details)?;
        conn.execute(
            "INSERT INTO changes (type, target, description, details, source, source_session, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, COALESCE(?7, strftime('%Y-%m-%dT%H:%M:%f+00:00','now')))",
            params![
                change.change_type,
                change.target,
                change.description,
                details_str,
                change.source,
                change.source_session,
                change.created_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes ORDER BY created_at DESC LIMIT ?1"
        )?;

        let rows = stmt.query_map(params![limit as i64], |row| {
            let details_str: String = row.get(4)?;
            let details: serde_json::Value = serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));
            Ok(ChangeRecord {
                id: Some(row.get(0)?),
                change_type: row.get(1)?,
                target: row.get(2)?,
                description: row.get(3)?,
                details,
                source: row.get(5)?,
                source_session: row.get(6)?,
                created_at: Some(row.get(7)?),
            })
        })?.collect::<Result<Vec<_>, _>>()?;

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
                id: Some(row.get(0)?),
                change_type: row.get(1)?,
                target: row.get(2)?,
                description: row.get(3)?,
                details,
                source: row.get(5)?,
                source_session: row.get(6)?,
                created_at: Some(row.get(7)?),
            })
        })?.collect::<Result<Vec<_>, _>>()?;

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
             WHERE COALESCE(julianday(created_at) < julianday(?1), created_at < ?1)
             ORDER BY COALESCE(julianday(created_at), 0.0) ASC, created_at ASC, id ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![before_iso, limit as i64], |row| {
                let details_str: String = row.get(4)?;
                let details: serde_json::Value =
                    serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));
                Ok(ChangeRecord {
                    id: Some(row.get(0)?),
                    change_type: row.get(1)?,
                    target: row.get(2)?,
                    description: row.get(3)?,
                    details,
                    source: row.get(5)?,
                    source_session: row.get(6)?,
                    created_at: Some(row.get(7)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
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
        let since_wide = crate::storage::capabilities::parse_flexible_iso_utc(since_trimmed)
            .map(|dt| (dt - chrono::Duration::hours(36)).format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| since_trimmed.to_string());
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, target, description, details, source, source_session, created_at
             FROM changes
             WHERE created_at >= ?1
             ORDER BY created_at DESC, id DESC",
        )?;
        let mut rows: Vec<ChangeRecord> = stmt
            .query_map(params![since_wide], |row| {
                let details_str: String = row.get(4)?;
                let details: serde_json::Value =
                    serde_json::from_str(&details_str).unwrap_or(serde_json::json!({}));
                Ok(ChangeRecord {
                    id: Some(row.get(0)?),
                    change_type: row.get(1)?,
                    target: row.get(2)?,
                    description: row.get(3)?,
                    details,
                    source: row.get(5)?,
                    source_session: row.get(6)?,
                    created_at: Some(row.get(7)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.retain(|rec| {
            rec.created_at.as_deref().is_some_and(|ts| {
                crate::storage::capabilities::compare_flexible_iso_or_str(ts, since_trimmed)
                    != std::cmp::Ordering::Less
            })
        });
        rows.sort_by(|a, b| {
            crate::storage::capabilities::compare_flexible_iso_or_str(
                b.created_at.as_deref().unwrap_or(""),
                a.created_at.as_deref().unwrap_or(""),
            )
            .then_with(|| b.id.cmp(&a.id))
        });
        rows.truncate(limit);
        Ok(rows)
    }

    pub(super) fn impl_prune_old_changes(&self, before_iso: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM changes
             WHERE COALESCE(julianday(created_at) < julianday(?1), created_at < ?1)",
            params![before_iso],
        )?;
        Ok(affected)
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
                   AND (last_accessed_at IS NULL OR julianday(last_accessed_at) <= julianday(?2))"
            );
            let mut sql_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(chunk.len() + 2);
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

impl crate::storage::MemoryTouchStore for SqliteStorageProvider {
    fn touch_memories_accessed(&self, ids: &[&str]) -> Result<usize> {
        self.impl_touch_memories_accessed(ids)
    }
}

impl SqliteStorageProvider {
    pub(super) fn impl_get_memory_by_id(&self, id: &str) -> Result<Option<MemoryRecord>> {
        let id_trim = id.trim();
        if id_trim.is_empty() {
            return Ok(None);
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
             FROM memories
             WHERE id = ?1",
        )?;
        let row = stmt.query_row(params![id_trim], map_memory_row).optional()?;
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
        let q_trim = query.unwrap_or("").trim().to_lowercase();
        let conn = self.lock_conn()?;
        if q_trim.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
                 FROM memories
                 WHERE status = 'active'
                   AND (COALESCE(trust_level, 'low') NOT IN ('medium', 'high')
                        OR COALESCE(NULLIF(TRIM(contradiction_refs), ''), '[]') <> '[]')
                 ORDER BY updated_at DESC
                 LIMIT ?1",
            )?;
            let rows = stmt
                .query_map(params![limit as i64], map_memory_row)?
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(rows);
        }
        let pat = format!(
            "%{}%",
            crate::storage::sqlite_provider::assets_search::escape_sql_like(&q_trim)
        );
        let mut stmt = conn.prepare(
            "SELECT id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, expires_at, last_verified_at, contradiction_refs, COALESCE(access_count, 0), last_accessed_at, COALESCE(demote_count, 0), demote_reason, demoted_at
             FROM memories
             WHERE status = 'active'
               AND (COALESCE(trust_level, 'low') NOT IN ('medium', 'high')
                    OR COALESCE(NULLIF(TRIM(contradiction_refs), ''), '[]') <> '[]')
               AND (LOWER(COALESCE(id, '')) LIKE ?1 ESCAPE '\\'
                    OR LOWER(COALESCE(content, '')) LIKE ?1 ESCAPE '\\'
                    OR LOWER(COALESCE(summary, '')) LIKE ?1 ESCAPE '\\'
                    OR LOWER(COALESCE(tags, '[]')) LIKE ?1 ESCAPE '\\')
             ORDER BY updated_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pat, limit as i64], map_memory_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

impl SqliteStorageProvider {
    pub(crate) fn list_memory_sensitive_map(&self) -> Result<std::collections::HashMap<String, bool>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT id, COALESCE(sensitive, 0) FROM memories")?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let sens: i64 = row.get(1)?;
            Ok((id, sens != 0))
        })?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (id, sens) = row?;
            map.insert(id, sens);
        }
        Ok(map)
    }
}

impl crate::storage::MemoryGovernanceStore for SqliteStorageProvider {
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
    use crate::storage::models::{AuditEventRecord, AuditQueryFilter, McpCatalogRecord};

    #[test]
    fn test_aud035_sqlite_like_escapes_percent_and_underscore() {
        let p = SqliteStorageProvider::open_in_memory().expect("open");
        p.impl_upsert_mcp_catalog(&McpCatalogRecord {
            id: "mcp-1".to_string(),
            server_name: "srv_100%".to_string(),
            client_source: "local".to_string(),
            transport: "stdio".to_string(),
            command_or_url: "cmd".to_string(),
            tools_json: serde_json::json!([]),
            tool_count: 1,
            est_total_tokens: 10,
            status: "active".to_string(),
            last_scanned_at: Some(String::new()),
        })
        .expect("upsert 1");
        p.impl_upsert_mcp_catalog(&McpCatalogRecord {
            id: "mcp-2".to_string(),
            server_name: "srvX1000".to_string(),
            client_source: "local".to_string(),
            transport: "stdio".to_string(),
            command_or_url: "cmd".to_string(),
            tools_json: serde_json::json!([]),
            tool_count: 1,
            est_total_tokens: 10,
            status: "active".to_string(),
            last_scanned_at: Some(String::new()),
        })
        .expect("upsert 2");

        let hits = p.impl_search_mcp_catalog("srv_100%", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].server_name, "srv_100%");

        p.impl_insert_audit_event(&AuditEventRecord {
            event_id: "ev-1".to_string(),
            trace_id: "tr-1".to_string(),
            session_id: "s-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent".to_string(),
            actor_id: "a-1".to_string(),
            source_channel: "cli".to_string(),
            category: "test".to_string(),
            action: "act".to_string(),
            target_type: "file".to_string(),
            target_id: "path_100%".to_string(),
            concurrency_mode: Some("none".to_string()),
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 1,
            evidence_sha256: "abc".to_string(),
            created_at: "2026-12-22T00:00:00Z".to_string(),
        })
        .expect("insert ev1");
        p.impl_insert_audit_event(&AuditEventRecord {
            event_id: "ev-2".to_string(),
            trace_id: "tr-2".to_string(),
            session_id: "s-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent".to_string(),
            actor_id: "a-1".to_string(),
            source_channel: "cli".to_string(),
            category: "test".to_string(),
            action: "act".to_string(),
            target_type: "file".to_string(),
            target_id: "pathX1000".to_string(),
            concurrency_mode: Some("none".to_string()),
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 1,
            evidence_sha256: "def".to_string(),
            created_at: "2026-12-22T00:00:01Z".to_string(),
        })
        .expect("insert ev2");

        let evs = p
            .impl_query_audit_events(&AuditQueryFilter {
                target_contains: Some("path_100%".to_string()),
                ..Default::default()
            })
            .expect("query evs");
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event_id, "ev-1");
    }

    #[test]
    fn high_trust_contradicted_memory_is_recalled_while_medium_stays_quarantined() {
        let storage = crate::storage::Storage::open_in_memory().expect("open_in_memory");
        let p = storage.sqlite_provider().expect("sqlite");
        let base = |id: &str, trust_level: &str, content: &str| MemoryRecord {
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: Some("s1".to_string()),
            tags: vec!["port".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
            provenance: "user".to_string(),
            confidence: 0.9,
            trust_level: trust_level.to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec!["c-1".to_string()],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        p.impl_insert_memory(&base("mem-high", "high", "authoritative gateway port 9443"))
            .expect("add high");
        p.impl_insert_memory(&base("mem-med", "medium", "medium gateway port 9443"))
            .expect("add med");

        let fts_hits = p.impl_search_memories_fts("gateway port 9443", 10).expect("fts");
        assert_eq!(fts_hits.len(), 1);
        assert_eq!(fts_hits[0].id, "mem-high");
        assert_eq!(fts_hits[0].contradiction_refs, vec!["c-1".to_string()]);

        let fuzzy_hits = p.impl_search_memories_fuzzy_db("gateway port 9443", 10).expect("fuzzy");
        assert_eq!(fuzzy_hits.len(), 1);
        assert_eq!(fuzzy_hits[0].id, "mem-high");
    }
}
