use anyhow::Result;
use rusqlite::{params, ToSql};

use super::assets_search::escape_sql_like;
use super::SqliteStorageProvider;
use crate::storage::embedding_codec::{decode_embedding_compact_str, encode_embedding_compact_str};
use crate::storage::models::{AssetSegmentHit, AssetSegmentRecord};
use crate::storage::AssetSegmentStore;

fn map_segment_row(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<AssetSegmentRecord> {
    let emb_str: String = row.get(offset + 12)?;
    Ok(AssetSegmentRecord {
        id: row.get(offset)?,
        asset_path: row.get(offset + 1)?,
        segment_index: row.get(offset + 2)?,
        segment_kind: row.get(offset + 3)?,
        locator: row.get(offset + 4)?,
        title: row.get(offset + 5)?,
        content_text: row.get(offset + 6)?,
        semantic_summary: row.get(offset + 7)?,
        entities_json: row.get(offset + 8)?,
        modality: row.get(offset + 9)?,
        extraction_tier: row.get(offset + 10)?,
        content_sha256: row.get(offset + 11)?,
        embedding: decode_embedding_compact_str(&emb_str),
        updated_at: row.get(offset + 13)?,
    })
}

impl AssetSegmentStore for SqliteStorageProvider {
    fn replace_asset_segments(
        &self,
        asset_path: &str,
        segments: &[AssetSegmentRecord],
    ) -> Result<usize> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM asset_segments WHERE asset_path = ?1",
            params![asset_path],
        )?;
        let mut inserted = 0usize;
        for seg in segments {
            let emb = encode_embedding_compact_str(&seg.embedding);
            let entities = if seg.entities_json.trim().is_empty() {
                "[]"
            } else {
                seg.entities_json.as_str()
            };
            let tier = if seg.extraction_tier.trim().is_empty() {
                "L1"
            } else {
                seg.extraction_tier.as_str()
            };
            let modality = if seg.modality.trim().is_empty() {
                "text"
            } else {
                seg.modality.as_str()
            };
            tx.execute(
                "INSERT OR REPLACE INTO asset_segments (
                     id, asset_path, segment_index, segment_kind, locator, title,
                     content_text, semantic_summary, entities_json, modality,
                     extraction_tier, content_sha256, embedding, updated_at
                 ) VALUES (
                     ?1, ?2, ?3, ?4, ?5, ?6,
                     ?7, ?8, ?9, ?10,
                     ?11, ?12, ?13, COALESCE(?14, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
                 )",
                params![
                    seg.id,
                    asset_path,
                    seg.segment_index,
                    seg.segment_kind,
                    seg.locator,
                    seg.title,
                    seg.content_text,
                    seg.semantic_summary,
                    entities,
                    modality,
                    tier,
                    seg.content_sha256,
                    emb,
                    seg.updated_at,
                ],
            )?;
            inserted += 1;
        }
        tx.commit()?;
        Ok(inserted)
    }

    fn list_asset_segments(
        &self,
        asset_path: &str,
        limit: usize,
    ) -> Result<Vec<AssetSegmentRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                    content_text, semantic_summary, entities_json, modality,
                    extraction_tier, content_sha256, embedding, updated_at
             FROM asset_segments
             WHERE asset_path = ?1
             ORDER BY segment_index ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![asset_path, limit as i64], |r| map_segment_row(r, 0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    fn search_asset_segments_fts(
        &self,
        query: &str,
        limit: usize,
        scope_path: Option<&str>,
    ) -> Result<Vec<AssetSegmentHit>> {
        let q_trim = query.trim();
        if q_trim.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let scope_clean = scope_path.map(str::trim).filter(|s| !s.is_empty());
        let candidates = super::build_fts_query_candidates(q_trim);
        let conn = self.lock_conn()?;

        let mut results: Vec<AssetSegmentHit> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        // 1. 优先走 FTS5 BM25 索引
        if !candidates.is_empty() {
            let sql = if scope_clean.is_some() {
                "SELECT s.id, s.asset_path, s.segment_index, s.segment_kind, s.locator, s.title,
                        s.content_text, s.semantic_summary, s.entities_json, s.modality,
                        s.extraction_tier, s.content_sha256, s.embedding, s.updated_at,
                        bm25(asset_segments_fts, 4.0, 2.0, 3.0, 2.5, 1.5) AS score
                 FROM asset_segments_fts f
                 JOIN asset_segments s ON f.rowid = s.rowid
                 WHERE asset_segments_fts MATCH ?1 AND s.asset_path LIKE ?2 ESCAPE '\\'
                 ORDER BY CASE WHEN s.extraction_tier = 'MANUAL' THEN 0 ELSE 1 END, score ASC
                 LIMIT ?3"
            } else {
                "SELECT s.id, s.asset_path, s.segment_index, s.segment_kind, s.locator, s.title,
                        s.content_text, s.semantic_summary, s.entities_json, s.modality,
                        s.extraction_tier, s.content_sha256, s.embedding, s.updated_at,
                        bm25(asset_segments_fts, 4.0, 2.0, 3.0, 2.5, 1.5) AS score
                 FROM asset_segments_fts f
                 JOIN asset_segments s ON f.rowid = s.rowid
                 WHERE asset_segments_fts MATCH ?1
                 ORDER BY CASE WHEN s.extraction_tier = 'MANUAL' THEN 0 ELSE 1 END, score ASC
                 LIMIT ?2"
            };
            if let Ok(mut stmt) = conn.prepare(sql) {
                let map_hit = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(AssetSegmentRecord, f64)> {
                    let seg = map_segment_row(r, 0)?;
                    let bm25: f64 = r.get(14)?;
                    Ok((seg, bm25))
                };
                for fts_q in &candidates {
                    let mapped_res = if let Some(sc) = scope_clean {
                        let pat = format!("{}%", escape_sql_like(sc));
                        stmt.query_map(params![fts_q, pat, limit as i64], map_hit)
                    } else {
                        stmt.query_map(params![fts_q, limit as i64], map_hit)
                    };
                    if let Ok(rows) = mapped_res {
                        for (seg, bm25) in rows.flatten() {
                            if seen_ids.insert(seg.id.clone()) {
                                let score = 1.0 / (1.0 + bm25.abs());
                                results.push(AssetSegmentHit {
                                    segment: seg,
                                    rank_score: score,
                                    match_mode: "fts5".to_string(),
                                });
                                if results.len() >= limit {
                                    return Ok(results);
                                }
                            }
                        }
                    }
                    if !results.is_empty() {
                        return Ok(results);
                    }
                }
            }
        }

        // 2. LIKE 回退（兼容中文无空格短语、符号/时间码片段、子串检索）
        let like_pat = format!("%{}%", escape_sql_like(q_trim));
        let scope_pat = scope_clean.map(|s| format!("{}%", escape_sql_like(s)));
        let (sql, param_vals): (&str, Vec<Box<dyn ToSql>>) = if let Some(sp) = scope_pat {
            (
                "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                        content_text, semantic_summary, entities_json, modality,
                        extraction_tier, content_sha256, embedding, updated_at
                 FROM asset_segments
                 WHERE asset_path LIKE ?1 ESCAPE '\\'
                   AND (
                       COALESCE(title, '') LIKE ?2 ESCAPE '\\'
                       OR content_text LIKE ?2 ESCAPE '\\'
                       OR semantic_summary LIKE ?2 ESCAPE '\\'
                       OR entities_json LIKE ?2 ESCAPE '\\'
                       OR locator LIKE ?2 ESCAPE '\\'
                   )
                 ORDER BY CASE WHEN extraction_tier = 'MANUAL' THEN 0 WHEN extraction_tier = 'L2' THEN 1 ELSE 2 END, segment_index ASC
                 LIMIT ?3",
                vec![Box::new(sp), Box::new(like_pat), Box::new(limit as i64)],
            )
        } else {
            (
                "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                        content_text, semantic_summary, entities_json, modality,
                        extraction_tier, content_sha256, embedding, updated_at
                 FROM asset_segments
                 WHERE (
                     COALESCE(title, '') LIKE ?1 ESCAPE '\\'
                     OR content_text LIKE ?1 ESCAPE '\\'
                     OR semantic_summary LIKE ?1 ESCAPE '\\'
                     OR entities_json LIKE ?1 ESCAPE '\\'
                     OR locator LIKE ?1 ESCAPE '\\'
                 )
                 ORDER BY CASE WHEN extraction_tier = 'MANUAL' THEN 0 WHEN extraction_tier = 'L2' THEN 1 ELSE 2 END, segment_index ASC
                 LIMIT ?2",
                vec![Box::new(like_pat), Box::new(limit as i64)],
            )
        };
        let mut stmt = conn.prepare(sql)?;
        let refs: Vec<&dyn ToSql> = param_vals.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), |r| map_segment_row(r, 0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (idx, seg) in rows.into_iter().enumerate() {
            if seen_ids.insert(seg.id.clone()) {
                results.push(AssetSegmentHit {
                    segment: seg,
                    rank_score: 0.7 / (1.0 + idx as f64 * 0.1),
                    match_mode: "like".to_string(),
                });
                if results.len() >= limit {
                    break;
                }
            }
        }
        Ok(results)
    }

    fn delete_asset_segments_for_path(&self, asset_path: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let deleted = conn.execute(
            "DELETE FROM asset_segments WHERE asset_path = ?1",
            params![asset_path],
        )?;
        Ok(deleted)
    }
}
