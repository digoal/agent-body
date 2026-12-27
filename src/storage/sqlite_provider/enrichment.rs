use anyhow::Result;
use rusqlite::types::Value;

use super::assets_search::{escape_sql_like, map_asset_row};
use super::SqliteStorageProvider;
use crate::storage::models::AssetRecord;

const ASSET_SELECT_COLS: &str =
    "id, path, type, owner, security_level, scan_tier, description, desc_kv, usage, size_bytes, file_count, tags, status";

const PENDING_ENRICH_PREDICATE: &str =
    "COALESCE(json_extract(desc_kv, '$.annotation_status'), 'pending') \
     NOT IN ('ollama_enriched', 'ollama_vision_enriched', 'manual', 'skipped_sensitive')";

const PENDING_EMBED_PREDICATE: &str =
    "COALESCE(json_extract(desc_kv, '$.embedding_status'), '') != 'ready'";

impl SqliteStorageProvider {
    /// O(1) fast-path probe: whether any active deep non-secret asset still needs L2 enrichment or embedding.
    pub fn has_pending_enrichment_work(&self) -> Result<bool> {
        let conn = self.lock_conn()?;
        let sql = format!(
            "SELECT 1 FROM assets \
             WHERE status = 'active' AND scan_tier = 'deep' AND security_level != 'secret' \
               AND ({} OR {}) \
             LIMIT 1",
            PENDING_ENRICH_PREDICATE, PENDING_EMBED_PREDICATE
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut rows = stmt.query([])?;
        Ok(rows.next()?.is_some())
    }

    /// Return `(total_candidate_count, top_candidates)` for L2 semantic enrichment without loading 50k assets.
    pub fn list_pending_enrich_assets(
        &self,
        limit: usize,
        path_prefix: Option<&str>,
    ) -> Result<(usize, Vec<AssetRecord>)> {
        if limit == 0 {
            return Ok((0, Vec::new()));
        }
        let conn = self.lock_conn()?;
        let fetch_limit = limit.saturating_mul(4).max(16) as i64;
        let prefix = path_prefix.filter(|p| !p.is_empty());

        let mut base_where = format!(
            "status = 'active' AND scan_tier = 'deep' AND security_level != 'secret' AND {}",
            PENDING_ENRICH_PREDICATE
        );
        let mut count_params: Vec<Value> = Vec::new();
        if let Some(p) = prefix {
            count_params.push(Value::Text(format!("{}%", escape_sql_like(p))));
            base_where.push_str(&format!(" AND path LIKE ?{} ESCAPE '\\'", count_params.len()));
        }

        let count_sql = format!("SELECT COUNT(*) FROM assets WHERE {}", base_where);
        let total: i64 =
            conn.query_row(&count_sql, rusqlite::params_from_iter(count_params.iter()), |r| {
                r.get(0)
            })?;
        if total <= 0 {
            return Ok((0, Vec::new()));
        }

        let mut list_params = count_params;
        list_params.push(Value::Integer(fetch_limit));
        let list_sql = format!(
            "SELECT {} FROM assets WHERE {} \
             ORDER BY CAST(COALESCE(json_extract(desc_kv, '$.importance_score'), 0.5) AS REAL) DESC \
             LIMIT ?{}",
            ASSET_SELECT_COLS,
            base_where,
            list_params.len()
        );
        let mut stmt = conn.prepare(&list_sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(list_params.iter()), |row| {
                map_asset_row(row, 0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((total as usize, rows))
    }

    /// Return `(asset, has_embedding_blob)` candidates needing embedding status `'ready'`.
    pub fn list_pending_embed_assets(
        &self,
        limit: usize,
        path_prefix: Option<&str>,
    ) -> Result<Vec<(AssetRecord, bool)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let fetch_limit = limit.saturating_mul(4).max(16) as i64;
        let prefix = path_prefix.filter(|p| !p.is_empty());

        let mut base_where = format!(
            "status = 'active' AND scan_tier = 'deep' AND security_level != 'secret' AND {}",
            PENDING_EMBED_PREDICATE
        );
        let mut params: Vec<Value> = Vec::new();
        if let Some(p) = prefix {
            params.push(Value::Text(format!("{}%", escape_sql_like(p))));
            base_where.push_str(&format!(" AND path LIKE ?{} ESCAPE '\\'", params.len()));
        }
        params.push(Value::Integer(fetch_limit));

        let sql = format!(
            "SELECT {}, (embedding IS NOT NULL AND length(embedding) > 0) \
             FROM assets WHERE {} \
             ORDER BY CAST(COALESCE(json_extract(desc_kv, '$.importance_score'), 0.5) AS REAL) DESC \
             LIMIT ?{}",
            ASSET_SELECT_COLS,
            base_where,
            params.len()
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                let asset = map_asset_row(row, 0)?;
                let has_blob = row.get::<_, i64>(13)? != 0;
                Ok((asset, has_blob))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
