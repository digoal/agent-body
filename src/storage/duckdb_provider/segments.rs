use anyhow::Result;
use duckdb::params;

use super::DuckDbStorageProvider;
use crate::storage::embedding_codec::{decode_embedding_compact_str, encode_embedding_compact_str};
use crate::storage::models::{AssetSegmentHit, AssetSegmentRecord};
use crate::storage::AssetSegmentStore;

fn map_duck_segment_row(row: &duckdb::Row<'_>) -> duckdb::Result<AssetSegmentRecord> {
    let emb_str: String = row.get(12)?;
    Ok(AssetSegmentRecord {
        id: row.get(0)?,
        asset_path: row.get(1)?,
        segment_index: row.get(2)?,
        segment_kind: row.get(3)?,
        locator: row.get(4)?,
        title: row.get(5)?,
        content_text: row.get(6)?,
        semantic_summary: row.get(7)?,
        entities_json: row.get(8)?,
        modality: row.get(9)?,
        extraction_tier: row.get(10)?,
        content_sha256: row.get(11)?,
        embedding: decode_embedding_compact_str(&emb_str),
        updated_at: row.get(13)?,
    })
}

fn escape_duck_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            other => out.push(other),
        }
    }
    out
}

impl AssetSegmentStore for DuckDbStorageProvider {
    fn replace_asset_segments(
        &self,
        asset_path: &str,
        segments: &[AssetSegmentRecord],
    ) -> Result<usize> {
        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res = (|| -> Result<usize> {
            conn.execute(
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
                let updated_at = seg
                    .updated_at
                    .clone()
                    .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
                conn.execute(
                    "INSERT INTO asset_segments (
                         id, asset_path, segment_index, segment_kind, locator, title,
                         content_text, semantic_summary, entities_json, modality,
                         extraction_tier, content_sha256, embedding, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
                        updated_at,
                    ],
                )?;
                inserted += 1;
            }
            Ok(inserted)
        })();
        match res {
            Ok(n) => {
                conn.execute_batch("COMMIT;")?;
                Ok(n)
            }
            Err(e) => {
                if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] 回滚 asset_segments 事务失败: {}", rb_err);
                }
                Err(e)
            }
        }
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
            .query_map(params![asset_path, limit as i64], map_duck_segment_row)?
            .collect::<duckdb::Result<Vec<_>>>()?;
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
        let like_pat = format!("%{}%", escape_duck_like(q_trim));
        let conn = self.lock_conn()?;
        let lim = limit as i64;

        let rows: Vec<AssetSegmentRecord> = if let Some(sc) = scope_clean {
            let scope_pat = format!("{}%", escape_duck_like(sc));
            let mut stmt = conn.prepare(
                "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                        content_text, semantic_summary, entities_json, modality,
                        extraction_tier, content_sha256, embedding, updated_at
                 FROM asset_segments
                 WHERE asset_path LIKE ?1 ESCAPE '\\'
                   AND (
                       coalesce(title, '') ILIKE ?2 ESCAPE '\\'
                       OR content_text ILIKE ?2 ESCAPE '\\'
                       OR semantic_summary ILIKE ?2 ESCAPE '\\'
                       OR entities_json ILIKE ?2 ESCAPE '\\'
                       OR locator ILIKE ?2 ESCAPE '\\'
                   )
                 ORDER BY CASE WHEN extraction_tier = 'L2' THEN 0 ELSE 1 END, segment_index ASC
                 LIMIT ?3",
            )?;
            stmt.query_map(params![scope_pat, like_pat, lim], map_duck_segment_row)?
                .collect::<duckdb::Result<Vec<_>>>()?
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                        content_text, semantic_summary, entities_json, modality,
                        extraction_tier, content_sha256, embedding, updated_at
                 FROM asset_segments
                 WHERE (
                     coalesce(title, '') ILIKE ?1 ESCAPE '\\'
                     OR content_text ILIKE ?1 ESCAPE '\\'
                     OR semantic_summary ILIKE ?1 ESCAPE '\\'
                     OR entities_json ILIKE ?1 ESCAPE '\\'
                     OR locator ILIKE ?1 ESCAPE '\\'
                 )
                 ORDER BY CASE WHEN extraction_tier = 'L2' THEN 0 ELSE 1 END, segment_index ASC
                 LIMIT ?2",
            )?;
            stmt.query_map(params![like_pat, lim], map_duck_segment_row)?
                .collect::<duckdb::Result<Vec<_>>>()?
        };

        Ok(rows
            .into_iter()
            .enumerate()
            .map(|(idx, seg)| AssetSegmentHit {
                segment: seg,
                rank_score: 0.7 / (1.0 + idx as f64 * 0.1),
                match_mode: "ilike".to_string(),
            })
            .collect())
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
