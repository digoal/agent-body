use anyhow::Result;

use super::PgStorageProvider;
use crate::storage::embedding_codec::{decode_embedding_compact_str, encode_embedding_compact_str};
use crate::storage::models::{AssetSegmentHit, AssetSegmentRecord};
use crate::storage::AssetSegmentStore;

fn map_pg_segment_row(row: &postgres::Row) -> AssetSegmentRecord {
    let emb_str: String = row.get(12);
    AssetSegmentRecord {
        id: row.get(0),
        asset_path: row.get(1),
        segment_index: row.get(2),
        segment_kind: row.get(3),
        locator: row.get(4),
        title: row.get(5),
        content_text: row.get(6),
        semantic_summary: row.get(7),
        entities_json: row.get(8),
        modality: row.get(9),
        extraction_tier: row.get(10),
        content_sha256: row.get(11),
        embedding: decode_embedding_compact_str(&emb_str),
        updated_at: row.get(13),
    }
}

fn escape_pg_like(input: &str) -> String {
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

impl AssetSegmentStore for PgStorageProvider {
    fn replace_asset_segments(
        &self,
        asset_path: &str,
        segments: &[AssetSegmentRecord],
    ) -> Result<usize> {
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        tx.execute(
            "DELETE FROM asset_segments WHERE asset_path = $1",
            &[&asset_path],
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
                "INSERT INTO asset_segments (
                     id, asset_path, segment_index, segment_kind, locator, title,
                     content_text, semantic_summary, entities_json, modality,
                     extraction_tier, content_sha256, embedding, updated_at
                 ) VALUES (
                     $1, $2, $3, $4, $5, $6,
                     $7, $8, $9, $10,
                     $11, $12, $13,
                     COALESCE($14, to_char(NOW() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"+00:00\"'))
                 )
                 ON CONFLICT(id) DO UPDATE SET
                     asset_path = excluded.asset_path,
                     segment_index = excluded.segment_index,
                     segment_kind = excluded.segment_kind,
                     locator = excluded.locator,
                     title = excluded.title,
                     content_text = excluded.content_text,
                     semantic_summary = excluded.semantic_summary,
                     entities_json = excluded.entities_json,
                     modality = excluded.modality,
                     extraction_tier = excluded.extraction_tier,
                     content_sha256 = excluded.content_sha256,
                     embedding = excluded.embedding,
                     updated_at = excluded.updated_at",
                &[
                    &seg.id,
                    &asset_path,
                    &seg.segment_index,
                    &seg.segment_kind,
                    &seg.locator,
                    &seg.title,
                    &seg.content_text,
                    &seg.semantic_summary,
                    &entities,
                    &modality,
                    &tier,
                    &seg.content_sha256,
                    &emb,
                    &seg.updated_at,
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
        let mut client = self.lock_client()?;
        let rows = client.query(
            "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                    content_text, semantic_summary, entities_json, modality,
                    extraction_tier, content_sha256, embedding, updated_at
             FROM asset_segments
             WHERE asset_path = $1
             ORDER BY segment_index ASC
             LIMIT $2",
            &[&asset_path, &(limit as i64)],
        )?;
        Ok(rows.iter().map(map_pg_segment_row).collect())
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
        let like_pat = format!("%{}%", escape_pg_like(q_trim));
        let mut client = self.lock_client()?;
        let lim = limit as i64;

        let rows = if let Some(sc) = scope_clean {
            let scope_pat = format!("{}%", escape_pg_like(sc));
            client.query(
                "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                        content_text, semantic_summary, entities_json, modality,
                        extraction_tier, content_sha256, embedding, updated_at,
                        ts_rank_cd(fts_doc, plainto_tsquery('simple', $1))::double precision AS rank_score,
                        CASE WHEN fts_doc @@ plainto_tsquery('simple', $1) THEN 'tsvector' ELSE 'ilike' END AS match_mode
                 FROM asset_segments
                 WHERE asset_path LIKE $2 ESCAPE '\\'
                   AND (
                       fts_doc @@ plainto_tsquery('simple', $1)
                       OR coalesce(title, '') ILIKE $3 ESCAPE '\\'
                       OR content_text ILIKE $3 ESCAPE '\\'
                       OR semantic_summary ILIKE $3 ESCAPE '\\'
                       OR entities_json ILIKE $3 ESCAPE '\\'
                       OR locator ILIKE $3 ESCAPE '\\'
                   )
                 ORDER BY rank_score DESC, segment_index ASC
                 LIMIT $4",
                &[&q_trim, &scope_pat, &like_pat, &lim],
            )?
        } else {
            client.query(
                "SELECT id, asset_path, segment_index, segment_kind, locator, title,
                        content_text, semantic_summary, entities_json, modality,
                        extraction_tier, content_sha256, embedding, updated_at,
                        ts_rank_cd(fts_doc, plainto_tsquery('simple', $1))::double precision AS rank_score,
                        CASE WHEN fts_doc @@ plainto_tsquery('simple', $1) THEN 'tsvector' ELSE 'ilike' END AS match_mode
                 FROM asset_segments
                 WHERE (
                     fts_doc @@ plainto_tsquery('simple', $1)
                     OR coalesce(title, '') ILIKE $2 ESCAPE '\\'
                     OR content_text ILIKE $2 ESCAPE '\\'
                     OR semantic_summary ILIKE $2 ESCAPE '\\'
                     OR entities_json ILIKE $2 ESCAPE '\\'
                     OR locator ILIKE $2 ESCAPE '\\'
                 )
                 ORDER BY rank_score DESC, segment_index ASC
                 LIMIT $3",
                &[&q_trim, &like_pat, &lim],
            )?
        };

        Ok(rows
            .iter()
            .enumerate()
            .map(|(idx, r)| {
                let raw_score: f64 = r.get(14);
                let mode: String = r.get(15);
                AssetSegmentHit {
                    segment: map_pg_segment_row(r),
                    rank_score: if raw_score > 0.0 {
                        raw_score
                    } else {
                        0.7 / (1.0 + idx as f64 * 0.1)
                    },
                    match_mode: mode,
                }
            })
            .collect())
    }

    fn delete_asset_segments_for_path(&self, asset_path: &str) -> Result<usize> {
        let mut client = self.lock_client()?;
        let deleted = client.execute(
            "DELETE FROM asset_segments WHERE asset_path = $1",
            &[&asset_path],
        )?;
        Ok(deleted as usize)
    }
}
