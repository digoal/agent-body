//! SQLite 存储瘦身、FTS5 optimize、历史噪声资产回收与低内存辅助原语（Wave 10）。
//!
//! 约束：
//! - 所有删除均走常规行 `DELETE`，确保 FTS5 外部内容触发器 100% 一致；
//! - 绝不删除磁盘上的任何物理文件；
//! - 0 新 SQLite 表、0 新核心 SPI 方法。

use std::path::Path;

use anyhow::Result;

use super::encode_embedding_blob;
use super::SqliteStorageProvider;
use crate::scanner::importance::NoiseFilter;

/// 历史库向量压缩、FTS5 优化与归档清理报告
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageCompactReport {
    pub assets_converted: usize,
    pub memories_converted: usize,
    pub facts_converted: usize,
    pub archived_memories_cleared: usize,
    pub missing_assets_purged: usize,
    pub asset_segments_purged: usize,
    pub fts_tables_optimized: usize,
}

const FTS5_TABLES_TO_OPTIMIZE: &[&str] = &[
    "assets_fts",
    "asset_segments_fts",
    "assets_trigram_fts",
    "memories_fts",
    "skills_catalog_fts",
    "external_services_fts",
];

impl SqliteStorageProvider {
    /// 主动收缩 SQLite 连接关联的堆页缓存（`PRAGMA shrink_memory`）。
    pub fn shrink_memory(&self) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("PRAGMA shrink_memory;")?;
        Ok(())
    }

    /// 零反序列化统计指定 `kernel_event_log` 流的行数（供归档快路径跳过全量扫描）。
    pub fn count_events_in_stream(&self, stream: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM kernel_event_log WHERE stream = ?1",
            rusqlite::params![stream],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    /// 零全量加载获取最早一条未闭环 `audit` intent 的 `occurred_at`。
    /// 语义与 `canonical::pending_audit_intents_store` 完全一致：
    /// 任意同 `action_id` 存在 `coalesce(outcome, audit_record.outcome, '') != 'intent'` 行即视为已闭环。
    pub fn pending_audit_intent_min_occurred_at(&self) -> Result<Option<String>> {
        let conn = self.lock_conn()?;
        let min_ts: Option<String> = conn.query_row(
            "SELECT MIN(e.occurred_at)
             FROM kernel_event_log e
             WHERE e.stream = 'audit'
               AND e.action_id IS NOT NULL
               AND e.action_id != ''
               AND coalesce(
                   json_extract(e.payload_json, '$.outcome'),
                   json_extract(e.payload_json, '$.audit_record.outcome'),
                   ''
               ) = 'intent'
               AND NOT EXISTS (
                   SELECT 1 FROM kernel_event_log c
                   WHERE c.stream = 'audit'
                     AND c.action_id = e.action_id
                     AND coalesce(
                         json_extract(c.payload_json, '$.outcome'),
                         json_extract(c.payload_json, '$.audit_record.outcome'),
                         ''
                     ) != 'intent'
               )",
            [],
            |r| r.get(0),
        )?;
        Ok(min_ts)
    }

    /// 将历史遗留的 TEXT JSON 向量与已归档记忆向量就地压缩为紧凑小端 `f32` BLOB，
    /// 对现存 FTS5 虚表执行 `optimize` 合并 b-tree 段，最后执行 `VACUUM` 回收空间。
    pub fn compact_legacy_storage(&self) -> Result<StorageCompactReport> {
        let mut conn = self.lock_conn()?;
        let mut report = StorageCompactReport::default();

        {
            let tx = conn.transaction()?;

            let cleared = tx.execute(
                "UPDATE memories SET embedding = X''
                 WHERE status = 'archived'
                   AND (embedding IS NULL OR length(embedding) > 0 OR typeof(embedding) = 'text')",
                [],
            )?;
            report.archived_memories_cleared = cleared;

            report.missing_assets_purged =
                tx.execute("DELETE FROM assets WHERE status = 'missing'", [])?;

            // 清理孤立 asset_segments（走常规行 DELETE 以保持 asset_segments_fts 触发器一致）
            report.asset_segments_purged = tx.execute(
                "DELETE FROM asset_segments WHERE asset_path NOT IN (SELECT path FROM assets)",
                [],
            )?;

            report.assets_converted = compact_table_text_embeddings(
                &tx,
                "SELECT path, embedding FROM assets WHERE typeof(embedding) = 'text'",
                "UPDATE assets SET embedding = ?1 WHERE path = ?2",
            )?;

            report.memories_converted = compact_table_text_embeddings(
                &tx,
                "SELECT id, embedding FROM memories WHERE status != 'archived' AND typeof(embedding) = 'text'",
                "UPDATE memories SET embedding = ?1 WHERE id = ?2",
            )?;

            report.facts_converted = compact_table_text_embeddings(
                &tx,
                "SELECT id, embedding FROM fact_nodes WHERE typeof(embedding) = 'text'",
                "UPDATE fact_nodes SET embedding = ?1 WHERE id = ?2",
            )?;

            tx.commit()?;
        }

        // 在 VACUUM 前合并全部现存 FTS5 虚表的倒排段，回收碎片页
        for &fts in FTS5_TABLES_TO_OPTIMIZE {
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                rusqlite::params![fts],
                |r| r.get(0),
            )?;
            if exists > 0 {
                let sql = format!("INSERT INTO \"{fts}\"(\"{fts}\") VALUES('optimize');");
                conn.execute_batch(&sql)?;
                report.fts_tables_optimized += 1;
            }
        }

        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        Ok(report)
    }

    /// 供 `storage compact` CLI 调用：清理磁盘仍存在但已落入当前 `NoiseFilter` / `ignore_patterns` 规则的历史噪声本地文件资产
    /// 及其关联 `asset_segments` 与 `links`（常规行 DELETE 保持 FTS5 触发器 100% 一致；绝不删除任何磁盘文件）。
    /// 返回 `(noise_assets_deleted, noise_segments_deleted, dangling_links_deleted)`。
    pub fn prune_noise_local_assets(
        &self,
        ignore_patterns: &[String],
    ) -> Result<(usize, usize, usize)> {
        let mut conn = self.lock_conn()?;
        let filter = NoiseFilter::with_ignore_patterns(ignore_patterns.to_vec());

        let mut noise_paths: Vec<String> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT path, type, size_bytes FROM assets WHERE status = 'active'",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })?;
            for row in rows {
                let (p, asset_type, size_bytes) = row?;
                if asset_type == "directory"
                    || !p.starts_with('/')
                    || p.contains("://")
                    || p.starts_with("/virtual/")
                {
                    continue;
                }
                if !filter
                    .should_record(Path::new(&p), &asset_type, size_bytes, None)
                    .0
                {
                    noise_paths.push(p);
                }
            }
        }

        if noise_paths.is_empty() {
            return Ok((0, 0, 0));
        }

        let tx = conn.transaction()?;
        let mut noise_segments_deleted = 0usize;
        let mut dangling_links_deleted = 0usize;
        let mut noise_assets_deleted = 0usize;
        {
            let mut del_seg = tx.prepare("DELETE FROM asset_segments WHERE asset_path = ?1")?;
            let mut del_links = tx.prepare(
                "DELETE FROM links
                 WHERE (source_type = 'asset' AND source_id = ?1)
                    OR (target_type = 'asset' AND target_id = ?1)",
            )?;
            let mut del_asset = tx.prepare("DELETE FROM assets WHERE path = ?1")?;
            for p in &noise_paths {
                noise_segments_deleted += del_seg.execute(rusqlite::params![p])?;
                dangling_links_deleted += del_links.execute(rusqlite::params![p])?;
                noise_assets_deleted += del_asset.execute(rusqlite::params![p])?;
            }
        }
        tx.commit()?;
        Ok((
            noise_assets_deleted,
            noise_segments_deleted,
            dangling_links_deleted,
        ))
    }

    /// 供 `storage compact` CLI 调用：清理磁盘已删除的真实本地文件 `assets` 与关联 `asset_segments`
    /// （常规 DELETE 保持 FTS5 外部内容触发器一致），并按保留天数/行数上限裁剪 `siem_outbox`。
    /// 保留虚拟/非本地路径资产（含 URI 或 `/virtual/` 前缀）。
    pub fn prune_deleted_local_assets_and_outbox(
        &self,
        max_siem_rows: usize,
        siem_retention_days: u32,
    ) -> Result<(usize, usize, usize)> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let mut stale_paths: Vec<String> = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT path FROM assets")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                let p = row?;
                if p.starts_with('/')
                    && !p.contains("://")
                    && !p.starts_with("/virtual/")
                    && !Path::new(&p).exists()
                {
                    stale_paths.push(p);
                }
            }
        }

        let mut segments_deleted = 0usize;
        let mut assets_deleted = 0usize;
        if !stale_paths.is_empty() {
            let mut del_seg = tx.prepare("DELETE FROM asset_segments WHERE asset_path = ?1")?;
            let mut del_asset = tx.prepare("DELETE FROM assets WHERE path = ?1")?;
            for p in &stale_paths {
                segments_deleted += del_seg.execute(rusqlite::params![p])?;
                assets_deleted += del_asset.execute(rusqlite::params![p])?;
            }
        }

        let mut siem_pruned = 0usize;
        let cutoff = (chrono::Utc::now()
            - chrono::Duration::days(i64::from(siem_retention_days)))
        .to_rfc3339();
        let old_ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT epoch_seq, occurred_at FROM kernel_event_log WHERE stream = 'siem_outbox'",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut ids = Vec::new();
            for row in rows {
                let (seq, ts) = row?;
                if crate::storage::event_archive::compare_rfc3339_or_str(&ts, &cutoff).is_lt() {
                    ids.push(seq);
                }
            }
            ids
        };
        if !old_ids.is_empty() {
            let mut del_ev =
                tx.prepare("DELETE FROM kernel_event_log WHERE stream = 'siem_outbox' AND epoch_seq = ?1")?;
            for seq in old_ids {
                siem_pruned += del_ev.execute(rusqlite::params![seq])?;
            }
        }

        let total_siem: usize = tx
            .query_row(
                "SELECT COUNT(*) FROM kernel_event_log WHERE stream = 'siem_outbox'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            .max(0) as usize;
        if total_siem > max_siem_rows {
            let excess = total_siem - max_siem_rows;
            siem_pruned += tx.execute(
                "DELETE FROM kernel_event_log
                 WHERE stream = 'siem_outbox'
                   AND epoch_seq IN (
                       SELECT epoch_seq FROM kernel_event_log
                       WHERE stream = 'siem_outbox'
                       ORDER BY occurred_at ASC, epoch_seq ASC
                       LIMIT ?1
                   )",
                rusqlite::params![excess as i64],
            )?;
        }

        tx.commit()?;
        Ok((assets_deleted, segments_deleted, siem_pruned))
    }

    /// 轻量级周期元数据回收：清理超期 (`min_age_hours` 小时前已标记为 `missing`；`0` 表示立即全清) 的幽灵资产墓碑，
    /// 并清空已归档记忆的冗余向量载荷（不触发全库 `VACUUM` 阻塞）。
    pub fn purge_stale_metadata(&self, min_age_hours: u32) -> Result<(usize, usize)> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let age_param = i64::from(min_age_hours);
        let missing_assets_purged = tx.execute(
            "DELETE FROM assets
             WHERE status = 'missing'
               AND (?1 <= 0
                    OR updated_at IS NULL
                    OR trim(updated_at) = ''
                    OR datetime(updated_at) IS NULL
                    OR datetime(updated_at) <= datetime('now', printf('-%d hours', ?1)))",
            rusqlite::params![age_param],
        )?;
        let archived_memories_cleared = tx.execute(
            "UPDATE memories SET embedding = X''
             WHERE status = 'archived'
               AND (embedding IS NULL OR length(embedding) > 0 OR typeof(embedding) = 'text')",
            [],
        )?;
        tx.commit()?;
        Ok((missing_assets_purged, archived_memories_cleared))
    }
}

fn compact_table_text_embeddings(
    tx: &rusqlite::Transaction<'_>,
    select_sql: &str,
    update_sql: &str,
) -> Result<usize> {
    let mut pairs: Vec<(String, Vec<u8>)> = Vec::new();
    {
        let mut stmt = tx.prepare(select_sql)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let raw: String = row.get(1)?;
            let parsed = serde_json::from_str::<Vec<f32>>(raw.trim()).unwrap_or_default();
            pairs.push((key, encode_embedding_blob(&parsed)));
        }
    }
    let mut upd = tx.prepare(update_sql)?;
    for (key, blob) in &pairs {
        upd.execute(rusqlite::params![blob.as_slice(), key])?;
    }
    Ok(pairs.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::anti_entropy::AntiEntropyEngine;
    use crate::storage::capabilities::{AssetSegmentStore, EventLogStore};
    use crate::storage::models::{AssetRecord, AssetSegmentRecord, LinkRecord};
    use crate::storage::spi::StorageProvider;
    use crate::storage::Storage;
    use agent_body_sdk::{ActionEnvelope, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};

    fn make_asset(path: &str, asset_type: &str, content: &str) -> AssetRecord {
        AssetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            path: path.to_string(),
            asset_type: asset_type.to_string(),
            owner: "tester".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some(format!("desc for {path}")),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(content.len() as i64),
            file_count: None,
            tags: vec![],
            status: "active".to_string(),
        }
    }

    fn make_segment(path: &str, text: &str) -> AssetSegmentRecord {
        AssetSegmentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            asset_path: path.to_string(),
            segment_index: 0,
            segment_kind: "section".to_string(),
            locator: "L1-L5".to_string(),
            title: Some("seg".to_string()),
            content_text: text.to_string(),
            semantic_summary: "summary".to_string(),
            entities_json: "[]".to_string(),
            modality: "text".to_string(),
            extraction_tier: "rule".to_string(),
            content_sha256: "abc".to_string(),
            embedding: Vec::new(),
            updated_at: None,
        }
    }

    #[test]
    fn test_prune_noise_local_assets_and_fts_optimize_preserve_consistency() {
        let storage = Storage::open_in_memory().expect("open storage");
        let provider = storage.sqlite_provider().expect("sqlite provider").clone();
        let tmp = tempfile::tempdir().expect("tempdir");

        let real_md = tmp.path().join("work/notes.md");
        let real_rs = tmp.path().join("work/main.rs");
        let noise_sp = tmp.path().join("proj/lib/python3.13/site-packages/pkg/mod.py");
        let noise_whl = tmp.path().join("_octop_wheel_extract/pkg/vendor.js");
        let noise_pg = tmp.path().join("pgdata/data/base/16384/1259");

        for p in [&real_md, &real_rs, &noise_sp, &noise_whl, &noise_pg] {
            std::fs::create_dir_all(p.parent().unwrap()).expect("mkdir");
            std::fs::write(p, "hello world content text for testing consistency\n").expect("write");
        }

        let sp_s = noise_sp.to_string_lossy().to_string();
        let whl_s = noise_whl.to_string_lossy().to_string();
        let pg_s = noise_pg.to_string_lossy().to_string();
        let md_s = real_md.to_string_lossy().to_string();
        let rs_s = real_rs.to_string_lossy().to_string();

        for (p, ty) in [
            (&md_s, "document"),
            (&rs_s, "script"),
            (&sp_s, "script"),
            (&whl_s, "script"),
            (&pg_s, "other"),
        ] {
            provider
                .upsert_asset(&make_asset(p, ty, "hello world content text for testing consistency"))
                .expect("upsert asset");
            provider
                .replace_asset_segments(p, &[make_segment(p, "segment body text")])
                .expect("upsert seg");
        }

        // Link from real_md -> noise_sp must be removed; real_md -> real_rs must remain.
        provider
            .add_link(&LinkRecord {
                id: None,
                source_type: "asset".to_string(),
                source_id: md_s.clone(),
                target_type: "asset".to_string(),
                target_id: sp_s.clone(),
                relation: "references".to_string(),
                confidence: 1.0,
                auto_discovered: true,
                line_number: None,
                snippet: None,
                provenance: Some("auto".to_string()),
                created_at: None,
            })
            .expect("add noise link");
        provider
            .add_link(&LinkRecord {
                id: None,
                source_type: "asset".to_string(),
                source_id: md_s.clone(),
                target_type: "asset".to_string(),
                target_id: rs_s.clone(),
                relation: "references".to_string(),
                confidence: 1.0,
                auto_discovered: true,
                line_number: None,
                snippet: None,
                provenance: Some("auto".to_string()),
                created_at: None,
            })
            .expect("add real link");

        let (assets_del, segs_del, links_del) = provider
            .prune_noise_local_assets(&["site-packages".to_string()])
            .expect("prune noise");
        assert_eq!(assets_del, 3, "site-packages, _wheel_extract, pgdata/base must be pruned");
        assert_eq!(segs_del, 3);
        assert_eq!(links_del, 1);

        let report = provider.compact_legacy_storage().expect("compact");
        assert!(
            report.fts_tables_optimized >= 6,
            "expected all 6 FTS5 tables optimized, got {}",
            report.fts_tables_optimized
        );

        assert!(provider.get_asset_by_path(&md_s).unwrap().is_some());
        assert!(provider.get_asset_by_path(&rs_s).unwrap().is_some());
        assert!(provider.get_asset_by_path(&sp_s).unwrap().is_none());
        assert!(provider.get_asset_by_path(&whl_s).unwrap().is_none());
        assert!(provider.get_asset_by_path(&pg_s).unwrap().is_none());

        let remaining_links = provider.list_all_links(50).expect("list links");
        assert_eq!(remaining_links.len(), 1);
        assert_eq!(remaining_links[0].target_id, rs_s);

        let ae = AntiEntropyEngine::audit(&storage).expect("anti-entropy audit");
        assert!(
            ae.fts_details.iter().all(|d| d.consistent),
            "all FTS5 tables must stay consistent after noise prune + optimize: {:?}",
            ae.fts_details
        );
    }

    #[test]
    fn test_count_events_shrink_memory_and_pending_intent_min_ts() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        provider.shrink_memory().expect("shrink_memory");
        assert_eq!(provider.count_events_in_stream("siem_outbox").unwrap(), 0);
        assert_eq!(provider.pending_audit_intent_min_occurred_at().unwrap(), None);

        let mk = |id: &str, action_id: &str, outcome: &str, ts: &str| KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: id.to_string(),
            stream: "audit".to_string(),
            event_type: "tool".to_string(),
            source_ext: "core".to_string(),
            entity_id: None,
            occurred_at: ts.to_string(),
            payload: serde_json::json!({ "outcome": outcome }),
            evidence_sha256: String::new(),
            action: Some(ActionEnvelope {
                action_id: action_id.to_string(),
                trace_id: "tr".to_string(),
                ..ActionEnvelope::new("tr", "op")
            }),
        };

        // Closed intent (should be ignored)
        provider
            .event_append("audit", &mk("e1", "act-closed", "intent", "2026-01-01T00:00:00+00:00"))
            .unwrap();
        provider
            .event_append("audit", &mk("e2", "act-closed", "success", "2026-01-01T00:01:00+00:00"))
            .unwrap();
        // Open intent
        provider
            .event_append("audit", &mk("e3", "act-open", "intent", "2026-03-01T00:00:00+00:00"))
            .unwrap();
        // Closed intent via missing outcome (null -> "")
        let mut missing_outcome = mk("e4", "act-null", "intent", "2026-02-01T00:00:00+00:00");
        provider.event_append("audit", &missing_outcome).unwrap();
        missing_outcome.event_id = "e5".to_string();
        missing_outcome.payload = serde_json::json!({});
        missing_outcome.occurred_at = "2026-02-02T00:00:00+00:00".to_string();
        provider.event_append("audit", &missing_outcome).unwrap();

        assert_eq!(provider.count_events_in_stream("audit").unwrap(), 5);
        assert_eq!(
            provider.pending_audit_intent_min_occurred_at().unwrap().as_deref(),
            Some("2026-03-01T00:00:00+00:00")
        );
    }
}
