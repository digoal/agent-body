use std::path::Path;
use std::sync::{Arc, Mutex};
use anyhow::{Context, Result};
use rusqlite::Connection;
use crate::storage::models::*;
use crate::storage::spi::StorageProvider;

pub const SCHEMA_SQL: &str = include_str!("../schema.sql");

#[derive(Clone)]
pub struct SqliteStorageProvider {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteStorageProvider {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_busy_timeout(path, 5000)
    }

    pub fn open_with_busy_timeout(path: &Path, busy_timeout_ms: u64) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建数据库目录失败: {:?}", parent))?;
            crate::config::restrict_private_permissions(parent, true);
        }
        let conn = Connection::open(path)
            .with_context(|| format!("打开 SQLite 数据库失败: {:?}", path))?;
        let effective_timeout_ms = std::env::var("AGENT_BODY_SQLITE_BUSY_TIMEOUT_MS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(busy_timeout_ms.max(100));
        if let Err(e) = conn.busy_timeout(std::time::Duration::from_millis(effective_timeout_ms)) {
            eprintln!("[SQLite][WARN] 设置 busy_timeout 失败: {}", e);
        }
        // 在任何写入 PRAGMA、权限修改或 Schema DDL 前先只读校验迁移版本，防止降级误写高版本库
        schema_reconcile::ensure_compatible_migration_version(&conn, &path.display().to_string())?;
        // 在 init 前先设置只读会话 PRAGMA 与页缓存收敛参数，防止跳过 SCHEMA_SQL 快路径时丢失外键与内存约束
        if let Err(e) = conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA cache_size = -8000;
             PRAGMA temp_store = FILE;
             PRAGMA wal_autocheckpoint = 1000;
             PRAGMA journal_size_limit = 67108864;",
        ) {
            eprintln!("[SQLite][WARN] 设置内存与 WAL 收敛 PRAGMA 失败: {}", e);
        }
        crate::config::restrict_private_permissions(path, false);
        let provider = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        provider.init()?;
        if let Ok(c) = provider.lock_conn() {
            if let Err(e) = c.busy_timeout(std::time::Duration::from_millis(effective_timeout_ms)) {
                eprintln!("[SQLite][WARN] 重设 busy_timeout 失败: {}", e);
            }
        }
        Ok(provider)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .context("打开 SQLite 内存数据库失败")?;
        conn.execute_batch(
            "PRAGMA temp_store = MEMORY;
             PRAGMA synchronous = OFF;",
        )
        .context("配置 SQLite 内存库 PRAGMA 失败")?;
        let provider = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        provider.init()?;
        Ok(provider)
    }

    pub fn conn(&self) -> Arc<Mutex<Connection>> {
        self.conn.clone()
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        let t0 = std::time::Instant::now();
        let guard = self
            .conn
            .lock()
            .map_err(|e| anyhow::anyhow!("SQLite 连接锁异常 (mutex poisoned): {}", e))?;
        let us = t0.elapsed().as_micros() as u64;
        crate::body::WaitEventRegistry::record_us(crate::body::WaitEventId::LockSqliteMutex, us);
        Ok(guard)
    }

    /// 轻量级 SQLite 存活探针：通过连接互斥锁执行 `SELECT 1`，透传任何底层 DB 或锁错误。
    pub fn health_probe(&self) -> Result<()> {
        let conn = self.lock_conn()?;
        let val: i64 = conn.query_row("SELECT 1", [], |row| row.get(0))?;
        if val != 1 {
            anyhow::bail!("unexpected SQLite health probe result: {val}");
        }
        Ok(())
    }

    /// 将历史遗留的 TEXT JSON 向量与已归档记忆向量就地压缩为紧凑小端 `f32` BLOB 并执行 `VACUUM` 回收空间。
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

        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        Ok(report)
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

/// 历史库向量压缩与归档清理报告
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageCompactReport {
    pub assets_converted: usize,
    pub memories_converted: usize,
    pub facts_converted: usize,
    pub archived_memories_cleared: usize,
    pub missing_assets_purged: usize,
    pub asset_segments_purged: usize,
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

/// 将 `f32` 向量编码为紧凑小端字节序 BLOB（空向量返回 0 字节）。
pub(super) fn encode_embedding_blob(embedding: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(embedding.len() * 4);
    for &val in embedding {
        bytes.extend_from_slice(&val.to_le_bytes());
    }
    bytes
}

/// 双模读取 SQLite 向量列：优先解码小端 `f32` BLOB，同时兼容历史 TEXT JSON。
pub(super) fn decode_embedding_value(val: rusqlite::types::ValueRef<'_>) -> Vec<f32> {
    match val {
        rusqlite::types::ValueRef::Blob(bytes) => {
            if bytes.is_empty() || bytes.len() % 4 != 0 {
                return Vec::new();
            }
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect()
        }
        rusqlite::types::ValueRef::Text(bytes) => {
            let Ok(s) = std::str::from_utf8(bytes) else {
                return Vec::new();
            };
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "[]" {
                return Vec::new();
            }
            serde_json::from_str(trimmed).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// 将驼峰/蛇形/连字符技术标识拆分为干净词元，生成多组 FTS5 安全查询候选（精确 AND 优先，宽松 OR 兜底）
pub(super) fn build_fts_query_candidates(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut primary_clauses: Vec<String> = Vec::new();

    for word in trimmed.split_whitespace() {
        let mut sub_parts: Vec<String> = Vec::new();
        for seg in word.split(|c: char| !c.is_alphanumeric() && c as u32 <= 0x7F) {
            if seg.is_empty() {
                continue;
            }
            // 识别驼峰切分，例如 ShadowAbEngine -> Shadow, Ab, Engine
            let chars: Vec<char> = seg.chars().collect();
            let mut cur = String::new();
            for i in 0..chars.len() {
                let ch = chars[i];
                let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
                let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
                let is_upper_boundary = ch.is_ascii_uppercase() && (prev_lower || (i > 0 && chars[i - 1].is_ascii_uppercase() && next_lower));
                let is_digit_boundary = i > 0 && ch.is_ascii_digit() != chars[i - 1].is_ascii_digit();
                if (is_upper_boundary || is_digit_boundary) && !cur.is_empty() {
                    sub_parts.push(cur.clone());
                    cur.clear();
                }
                cur.push(ch);
            }
            if !cur.is_empty() {
                sub_parts.push(cur);
            }
        }

        let clean_word: String = word
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let has_stripped_punct = word
            .chars()
            .any(|c| !c.is_alphanumeric() && c != '_' && c as u32 <= 0x7F);
        if sub_parts.len() > 1 && !clean_word.is_empty() {
            let clean_parts: Vec<String> = sub_parts
                .into_iter()
                .filter(|p| p.chars().count() >= 2)
                .map(|p| format!("\"{}\"", p.replace('"', "")))
                .collect();
            let exact = format!("\"{}\"", clean_word.replace('"', ""));
            if clean_parts.len() >= 2 {
                if has_stripped_punct {
                    // 含 `.`/`/`/`-` 等分词符号时，无分隔粘连词（如 run_evalpy）不会命中索引，直接用子词显式 AND
                    primary_clauses.push(format!("({})", clean_parts.join(" AND ")));
                } else {
                    primary_clauses.push(format!("({} OR ({}))", exact, clean_parts.join(" AND ")));
                }
            } else {
                primary_clauses.push(exact);
            }
        } else if !clean_word.is_empty() {
            let quoted = format!("\"{}\"", clean_word.replace('"', ""));
            primary_clauses.push(quoted);
        }
    }

    let mut candidates = Vec::new();
    if !primary_clauses.is_empty() {
        // 显式 AND 连接：SQLite FTS5 不允许括号子句后接隐式 AND（如 `(...) "term"`）
        candidates.push(primary_clauses.join(" AND "));
    }
    // 仅当查询包含多个空格分隔词时启用词级 OR 兜底，避免单个 snake_case 标识符（如 ghost_dead_script）退化为单词素误召回
    if primary_clauses.len() > 1 {
        candidates.push(primary_clauses.join(" OR "));
    } else if candidates.is_empty() && !trimmed.is_empty() {
        let quoted = format!("\"{}\"", trimmed.replace('"', ""));
        if quoted != "\"\"" {
            candidates.push(quoted);
        }
    }
    candidates
}

mod artifacts;
mod assets;
pub(crate) mod assets_search;
mod audit;
mod audit_projection;
mod catalog_bench;
pub mod cold_export;
mod dictionary;
mod enrichment;
mod events;
mod facts;
mod init;
mod locks;
mod memory;
mod schema_reconcile;
mod segments;

impl StorageProvider for SqliteStorageProvider {
    fn init(&self) -> Result<()> {
        self.impl_init()
    }
    fn provider_name(&self) -> &'static str {
        self.impl_provider_name()
    }
    fn list_created_at_map(&self, table: &str) -> Result<std::collections::HashMap<String, String>> {
        self.impl_list_created_at_map(table)
    }
    fn get_placement_rules(&self) -> Result<Vec<PlacementRule>> {
        self.impl_get_placement_rules()
    }
    fn insert_placement_rule(&self, rule: &PlacementRule) -> Result<()> {
        self.impl_insert_placement_rule(rule)
    }
    fn get_scan_policies(&self) -> Result<Vec<ScanPolicy>> {
        self.impl_get_scan_policies()
    }
    fn upsert_scan_policy(&self, policy: &ScanPolicy) -> Result<()> {
        self.impl_upsert_scan_policy(policy)
    }
    fn delete_scan_policy(&self, id: &str, path_pattern: &str) -> Result<()> {
        self.impl_delete_scan_policy(id, path_pattern)
    }
    fn upsert_asset(&self, asset: &AssetRecord) -> Result<()> {
        self.impl_upsert_asset(asset)
    }
    fn get_asset_by_path(&self, path: &str) -> Result<Option<AssetRecord>> {
        self.impl_get_asset_by_path(path)
    }
    fn search_assets_fts(&self, query: &str, limit: usize) -> Result<Vec<AssetRecord>> {
        self.impl_search_assets_fts(query, limit)
    }
    fn list_assets(&self, limit: usize) -> Result<Vec<AssetRecord>> {
        self.impl_list_assets(limit)
    }
    fn update_asset_content(&self, path: &str, content_text: &str) -> Result<()> {
        self.impl_update_asset_content(path, content_text)
    }
    fn get_asset_content(&self, path: &str) -> Result<Option<String>> {
        self.impl_get_asset_content(path)
    }
    fn search_assets_fuzzy_db(
        &self,
        query: &str,
        limit: usize,
        use_index: bool,
        scope_path: Option<&str>,
    ) -> Result<Vec<DbFuzzyAssetHit>> {
        self.impl_search_assets_fuzzy_db(query, limit, use_index, scope_path)
    }
    fn search_assets_scalar_db(
        &self,
        filter: &AssetScalarFilter,
        limit: usize,
    ) -> Result<Vec<AssetRecord>> {
        self.impl_search_assets_scalar_db(filter, limit)
    }
    fn search_assets_vector_db(
        &self,
        query_vec: &[f32],
        min_sim: f32,
        limit: usize,
        scope_path: Option<&str>,
    ) -> Result<Vec<(AssetRecord, f32)>> {
        self.impl_search_assets_vector_db(query_vec, min_sim, limit, scope_path)
    }
    fn set_fuzzy_index_enabled(&self, enabled: bool) -> Result<bool> {
        self.impl_set_fuzzy_index_enabled(enabled)
    }
    fn replace_active_processes(&self, procs: &[ActiveProcessRecord]) -> Result<()> {
        self.impl_replace_active_processes(procs)
    }
    fn list_active_processes(&self) -> Result<Vec<ActiveProcessRecord>> {
        self.impl_list_active_processes()
    }
    fn insert_memory(&self, mem: &MemoryRecord) -> Result<()> {
        self.impl_insert_memory(mem)
    }
    fn search_memories_fts(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.impl_search_memories_fts(query, limit)
    }
    fn search_memories_fuzzy_db(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.impl_search_memories_fuzzy_db(query, limit)
    }
    fn list_all_active_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.impl_list_all_active_memories(limit)
    }
    fn list_all_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.impl_list_all_memories(limit)
    }
    fn update_memory_status(&self, memory_id: &str, status: &str) -> Result<usize> {
        self.impl_update_memory_status(memory_id, status)
    }
    fn archive_expired_memories(&self) -> Result<usize> {
        self.impl_archive_expired_memories()
    }
    fn record_change(&self, change: &ChangeRecord) -> Result<()> {
        self.impl_record_change(change)
    }
    fn list_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>> {
        self.impl_list_changes(limit)
    }
    fn add_link(&self, link: &LinkRecord) -> Result<()> {
        self.impl_add_link(link)
    }
    fn delete_link(&self, id: i64) -> Result<()> {
        self.impl_delete_link(id)
    }
    fn delete_links_for_target(&self, target_id: &str) -> Result<usize> {
        self.impl_delete_links_for_target(target_id)
    }
    fn delete_auto_links_for_source(&self, source_id: &str) -> Result<usize> {
        self.impl_delete_auto_links_for_source(source_id)
    }
    fn update_link_target(&self, source_id: &str, old_target: &str, new_target: &str) -> Result<usize> {
        self.impl_update_link_target(source_id, old_target, new_target)
    }
    fn query_links_for_node(&self, node_type: &str, node_id: &str) -> Result<Vec<LinkRecord>> {
        self.impl_query_links_for_node(node_type, node_id)
    }
    fn query_links_for_prefix(&self, node_type: &str, prefix: &str) -> Result<Vec<LinkRecord>> {
        self.impl_query_links_for_prefix(node_type, prefix)
    }
    fn list_all_links(&self, limit: usize) -> Result<Vec<LinkRecord>> {
        self.impl_list_all_links(limit)
    }
    fn create_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        self.impl_create_scan_job(job)
    }
    fn update_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        self.impl_update_scan_job(job)
    }
    fn get_scan_job(&self, id: &str) -> Result<Option<ScanJobRecord>> {
        self.impl_get_scan_job(id)
    }
    fn list_scan_jobs(&self, limit: usize) -> Result<Vec<ScanJobRecord>> {
        self.impl_list_scan_jobs(limit)
    }
    fn get_active_scan_job(&self) -> Result<Option<ScanJobRecord>> {
        self.impl_get_active_scan_job()
    }
    fn upsert_fact_node(&self, node: &FactNodeRecord) -> Result<()> {
        self.impl_upsert_fact_node(node)
    }
    fn upsert_fact_edge(&self, edge: &FactEdgeRecord) -> Result<()> {
        self.impl_upsert_fact_edge(edge)
    }
    fn get_fact_node(&self, id: &str) -> Result<Option<FactNodeRecord>> {
        self.impl_get_fact_node(id)
    }
    fn find_fact_nodes_by_name(&self, name: &str) -> Result<Vec<FactNodeRecord>> {
        self.impl_find_fact_nodes_by_name(name)
    }
    fn traverse_fact_graph(&self, root_id: &str, max_hops: usize) -> Result<SubGraph> {
        self.impl_traverse_fact_graph(root_id, max_hops)
    }
    fn list_all_fact_nodes(&self, limit: usize) -> Result<Vec<FactNodeRecord>> {
        self.impl_list_all_fact_nodes(limit)
    }
    fn list_fact_nodes_by_type(&self, node_type: &str, limit: usize) -> Result<Vec<FactNodeRecord>> {
        self.impl_list_fact_nodes_by_type(node_type, limit)
    }
    fn list_all_fact_edges(&self, limit: usize) -> Result<Vec<FactEdgeRecord>> {
        self.impl_list_all_fact_edges(limit)
    }
    fn delete_fact_node(&self, id: &str) -> Result<usize> {
        self.impl_delete_fact_node(id)
    }
    fn delete_fact_edges_by_tier(&self, tier: &str) -> Result<usize> {
        self.impl_delete_fact_edges_by_tier(tier)
    }
    fn update_asset_embedding(&self, path: &str, embedding: &[f32]) -> Result<()> {
        self.impl_update_asset_embedding(path, embedding)
    }
    fn get_asset_embedding(&self, path: &str) -> Result<Vec<f32>> {
        self.impl_get_asset_embedding(path)
    }
    fn update_fact_node_embedding(&self, id: &str, embedding: &[f32]) -> Result<()> {
        self.impl_update_fact_node_embedding(id, embedding)
    }
    fn get_fact_node_embedding(&self, id: &str) -> Result<Vec<f32>> {
        self.impl_get_fact_node_embedding(id)
    }
    fn upsert_mcp_catalog(&self, rec: &McpCatalogRecord) -> Result<()> {
        self.impl_upsert_mcp_catalog(rec)
    }
    fn list_mcp_catalog(&self) -> Result<Vec<McpCatalogRecord>> {
        self.impl_list_mcp_catalog()
    }
    fn search_mcp_catalog(&self, query: &str, limit: usize) -> Result<Vec<McpCatalogRecord>> {
        self.impl_search_mcp_catalog(query, limit)
    }
    fn upsert_skill_catalog(&self, rec: &SkillCatalogRecord) -> Result<()> {
        self.impl_upsert_skill_catalog(rec)
    }
    fn list_skills_catalog(&self) -> Result<Vec<SkillCatalogRecord>> {
        self.impl_list_skills_catalog()
    }
    fn search_skills_catalog(&self, query: &str, limit: usize) -> Result<Vec<SkillCatalogRecord>> {
        self.impl_search_skills_catalog(query, limit)
    }
    fn upsert_external_service(&self, rec: &ExternalServiceRecord) -> Result<()> {
        self.impl_upsert_external_service(rec)
    }
    fn list_external_services(&self, category: Option<&str>) -> Result<Vec<ExternalServiceRecord>> {
        self.impl_list_external_services(category)
    }
    fn search_external_services(&self, query: &str, limit: usize) -> Result<Vec<ExternalServiceRecord>> {
        self.impl_search_external_services(query, limit)
    }
}

impl crate::storage::BenchmarkStore for SqliteStorageProvider {
    fn insert_benchmark_run(&self, run: &BenchmarkRunRecord) -> Result<()> {
        self.impl_insert_benchmark_run(run)
    }
    fn get_benchmark_run(&self, run_id: &str) -> Result<Option<BenchmarkRunRecord>> {
        self.impl_get_benchmark_run(run_id)
    }
    fn list_benchmark_runs(&self, limit: usize, include_internal: bool) -> Result<Vec<BenchmarkRunRecord>> {
        self.impl_list_benchmark_runs(limit, include_internal)
    }
    fn delete_benchmark_run(&self, run_id: &str) -> Result<bool> {
        self.impl_delete_benchmark_run(run_id)
    }
    fn insert_effectiveness_event(&self, event: &EffectivenessLedgerRecord) -> Result<()> {
        self.impl_insert_effectiveness_event(event)
    }
    fn query_effectiveness_ledger( &self, window: &str, tool_filter: Option<&str>, limit: usize, ) -> Result<EffectivenessSummary> {
        self.impl_query_effectiveness_ledger(window, tool_filter, limit)
    }
    fn delete_bench_sandbox_records(&self) -> Result<usize> {
        self.impl_delete_bench_sandbox_records()
    }
}

impl crate::storage::MeshStore for SqliteStorageProvider {
    fn insert_mesh_dialogue(&self, rec: &MeshDialogueRecord) -> Result<()> {
        self.impl_insert_mesh_dialogue(rec)
    }
    fn list_mesh_dialogues(&self, limit: usize) -> Result<Vec<MeshDialogueRecord>> {
        self.impl_list_mesh_dialogues(limit)
    }
    fn update_mesh_dialogue_status(&self, dialogue_id: &str, status: &str) -> Result<bool> {
        self.impl_update_mesh_dialogue_status(dialogue_id, status)
    }
    fn insert_mesh_transfer(&self, rec: &MeshTransferRecord) -> Result<()> {
        self.impl_insert_mesh_transfer(rec)
    }
    fn list_mesh_transfers(&self, limit: usize) -> Result<Vec<MeshTransferRecord>> {
        self.impl_list_mesh_transfers(limit)
    }
    fn update_mesh_transfer_status( &self, transfer_id: &str, status: &str, accepted_path: Option<&str>, ) -> Result<bool> {
        self.impl_update_mesh_transfer_status(transfer_id, status, accepted_path)
    }
}

impl crate::storage::ContinuityStore for SqliteStorageProvider {
    fn insert_body_checkpoint(&self, rec: &BodyCheckpointRecord) -> Result<()> {
        self.impl_insert_body_checkpoint(rec)
    }
    fn get_latest_body_checkpoint(
        &self,
        body_id: &str,
        workspace_root: Option<&str>,
        status: &str,
    ) -> Result<Option<BodyCheckpointRecord>> {
        self.impl_get_latest_body_checkpoint(body_id, workspace_root, status)
    }
    fn list_body_checkpoints(&self, status_filter: Option<&str>, limit: usize) -> Result<Vec<BodyCheckpointRecord>> {
        self.impl_list_body_checkpoints(status_filter, limit)
    }
    fn mark_body_checkpoint_resumed(&self, checkpoint_id: &str, by_brain: &str, resumed_at: &str) -> Result<bool> {
        self.impl_mark_body_checkpoint_resumed(checkpoint_id, by_brain, resumed_at)
    }
}

impl SqliteStorageProvider {
    pub(super) fn map_body_checkpoint_row(row: &rusqlite::Row) -> rusqlite::Result<BodyCheckpointRecord> {
        let files_s: String = row.get(5)?;
        let locks_s: String = row.get(6)?;
        let facts_s: String = row.get(7)?;
        let blockers_s: String = row.get(8)?;
        Ok(BodyCheckpointRecord {
            checkpoint_id: row.get(0)?,
            body_id: row.get(1)?,
            from_brain: row.get(2)?,
            session_id: row.get(3)?,
            goal_summary: row.get(4)?,
            active_files: serde_json::from_str(&files_s).unwrap_or_default(),
            active_locks: serde_json::from_str(&locks_s).unwrap_or_default(),
            verified_facts: serde_json::from_str(&facts_s).unwrap_or_default(),
            open_blockers: serde_json::from_str(&blockers_s).unwrap_or_default(),
            next_step_hint: row.get(9)?,
            token_budget: row.get::<_, i64>(10).unwrap_or(300).max(0) as usize,
            status: row.get(11)?,
            evidence_sha256: row.get(12)?,
            created_at: row.get(13)?,
            resumed_by_brain: row.get(14)?,
            resumed_at: row.get(15)?,
            tx_epoch: row.get::<_, i64>(16).unwrap_or(0),
            fast_weight_snapshot_id: row.get(17).unwrap_or(None),
            fast_weight_base_model: row.get(18).unwrap_or(None),
            workspace_root: row.get(19).unwrap_or(None),
        })
    }

    pub(super) fn map_benchmark_run_row(row: &rusqlite::Row) -> rusqlite::Result<BenchmarkRunRecord> {
        let host_str: String = row.get(4)?;
        let res_str: String = row.get(13)?;
        Ok(BenchmarkRunRecord {
            run_id: row.get(0)?,
            suite_name: row.get(1)?,
            git_commit: row.get(2)?,
            app_version: row.get(3)?,
            host_fingerprint: serde_json::from_str(&host_str).unwrap_or_else(|_| serde_json::json!({})),
            workload_count: row.get::<_, i64>(5)? as usize,
            total_baseline_tokens: row.get(6)?,
            total_body_tokens: row.get(7)?,
            overall_token_savings_pct: row.get(8)?,
            overall_speedup_factor: row.get(9)?,
            total_hazards_intercepted: row.get(10)?,
            total_noise_blocked: row.get(11)?,
            sla_passed: row.get::<_, i32>(12)? != 0,
            results_json: serde_json::from_str(&res_str).unwrap_or_else(|_| serde_json::json!([])),
            report_sha256: row.get(14)?,
            duration_ms: row.get(15)?,
            created_at: row.get(16)?,
        })
    }
    pub(super) fn map_wait_row(row: &rusqlite::Row) -> rusqlite::Result<LockWaitEntry> {
        Ok(LockWaitEntry {
            wait_id: row.get(0)?,
            resource_type: row.get(1)?,
            resource_id: row.get(2)?,
            scope: row.get(3)?,
            waiting_agent: row.get(4)?,
            priority: row.get(5)?,
            enqueued_at: row.get(6)?,
            timeout_at: row.get(7)?,
            status: row.get(8)?,
        })
    }
    pub(super) fn map_mcp_row(row: &rusqlite::Row) -> rusqlite::Result<McpCatalogRecord> {
        let tools_str: String = row.get(5)?;
        let tools_json = serde_json::from_str(&tools_str).unwrap_or_else(|_| serde_json::json!([]));
        Ok(McpCatalogRecord {
            id: row.get(0)?,
            server_name: row.get(1)?,
            client_source: row.get(2)?,
            transport: row.get(3)?,
            command_or_url: row.get(4)?,
            tools_json,
            tool_count: row.get::<_, i64>(6)? as usize,
            est_total_tokens: row.get::<_, i64>(7)? as usize,
            status: row.get(8)?,
            last_scanned_at: row.get(9)?,
        })
    }

    pub(super) fn map_skill_row(row: &rusqlite::Row) -> rusqlite::Result<SkillCatalogRecord> {
        let triggers_str: String = row.get(5)?;
        let triggers: Vec<String> = serde_json::from_str(&triggers_str).unwrap_or_default();
        Ok(SkillCatalogRecord {
            id: row.get(0)?,
            skill_name: row.get(1)?,
            root_source: row.get(2)?,
            skill_path: row.get(3)?,
            description: row.get(4)?,
            triggers,
            est_tokens: row.get::<_, i64>(6)? as usize,
            has_scripts: row.get::<_, i32>(7)? != 0,
            has_references: row.get::<_, i32>(8)? != 0,
            status: row.get(9)?,
            last_scanned_at: row.get(10)?,
        })
    }

    pub(super) fn map_ext_svc_row(row: &rusqlite::Row) -> rusqlite::Result<ExternalServiceRecord> {
        Ok(ExternalServiceRecord {
            id: row.get(0)?,
            service_name: row.get(1)?,
            category: row.get(2)?,
            endpoint: row.get(3)?,
            protocol: row.get(4)?,
            capabilities: row.get(5)?,
            auth_type: row.get(6)?,
            auth_env_var: row.get(7)?,
            health_endpoint: row.get(8)?,
            usage_example: row.get(9)?,
            status: row.get(10)?,
            last_checked_at: row.get(11)?,
        })
    }
    pub(super) fn map_lock_row(row: &rusqlite::Row) -> rusqlite::Result<CoordinationLock> {
        let meta_str: String = row.get(8)?;
        let metadata = serde_json::from_str(&meta_str).ok();
        Ok(CoordinationLock {
            lock_id: row.get(0)?,
            resource_type: row.get(1)?,
            resource_id: row.get(2)?,
            scope: row.get(3)?,
            holder_agent: row.get(4)?,
            holder_pid: row.get(5)?,
            acquired_at: row.get(6)?,
            expires_at: row.get(7)?,
            metadata,
        })
    }
}

#[cfg(test)]
mod fts_candidate_tests {
    use super::*;
    use crate::storage::{MemoryRecord, StorageProvider};

    #[test]
    fn test_build_fts_query_candidates_uses_explicit_and_after_groups() {
        let cands = build_fts_query_candidates("run_eval.py 输出");
        assert!(!cands.is_empty());
        assert!(
            cands[0].contains(") AND \"输出\""),
            "expected explicit AND after parenthesized group, got: {}",
            cands[0]
        );
        assert!(
            !cands[0].contains("run_evalpy"),
            "dotted filename should not emit dead unpunctuated concat token: {}",
            cands[0]
        );

        let slash_cands = build_fts_query_candidates("src/main.rs 入口");
        assert!(slash_cands[0].contains(") AND \"入口\""), "{}", slash_cands[0]);
    }

    #[test]
    fn test_build_fts_query_candidates_quotes_punctuation_only_queries() {
        assert_eq!(build_fts_query_candidates("()"), vec!["\"()\""]);
        assert!(build_fts_query_candidates("\"\"").is_empty());

        let provider = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        provider.init().expect("init");
        let hits = provider.search_memories_fts("()", 5).expect("punctuation query should not fail");
        assert!(hits.is_empty());
    }

    #[test]
    fn test_sqlite_fts_search_handles_filename_plus_terms_without_syntax_error() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        provider.init().expect("init");
        let rec = MemoryRecord {
            id: "mem-fts-file-1".to_string(),
            memory_type: "decision".to_string(),
            content: "scripts/run_eval.py 输出 JSONL 格式报告与 src/main.rs 入口 README.md 内容".to_string(),
            summary: Some("run_eval.py 输出规范".to_string()),
            source_agent: Some("tester".to_string()),
            source_session: None,
            tags: vec!["eval".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
            provenance: "manual".to_string(),
            confidence: 1.0,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        provider.insert_memory(&rec).expect("insert_memory");

        for q in [
            "run_eval.py 输出",
            "README.md 内容",
            "src/main.rs 入口",
            "run_eval.py 输出 JSONL",
        ] {
            let hits = provider
                .search_memories_fts(q, 5)
                .unwrap_or_else(|e| panic!("FTS search `{}` failed: {}", q, e));
            assert!(
                hits.iter().any(|h| h.id == "mem-fts-file-1"),
                "expected hit for query `{}`, got {:?}",
                q,
                hits.iter().map(|h| &h.id).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_issue_19_wal_fast_init_succeeds_under_begin_immediate_write_lock() {
        use crate::storage::capabilities::CoordinationStore;
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("body.db");
        let seeded = SqliteStorageProvider::open(&db_path).expect("seed init");
        seeded
            .insert_coordination_lock(&CoordinationLock {
                lock_id: "lock-wal-fast-1".to_string(),
                resource_type: "file".to_string(),
                resource_id: "/tmp/protected.rs".to_string(),
                scope: "session".to_string(),
                holder_agent: "agent-A".to_string(),
                holder_pid: Some(1234),
                acquired_at: "2026-12-11T00:00:00+00:00".to_string(),
                expires_at: "2099-01-01T00:00:00+00:00".to_string(),
                metadata: None,
            })
            .expect("insert lock");
        drop(seeded);

        let writer = rusqlite::Connection::open(&db_path).expect("open writer");
        writer
            .execute_batch("BEGIN IMMEDIATE;")
            .expect("writer begin immediate");

        let reader = SqliteStorageProvider::open_with_busy_timeout(&db_path, 500)
            .expect("WAL fast-path open_with_busy_timeout must succeed under writer BEGIN IMMEDIATE");
        let lock = reader
            .get_coordination_lock("file", "/tmp/protected.rs")
            .expect("check lock under WAL")
            .expect("lock must remain visible");
        assert_eq!(lock.holder_agent, "agent-A");

        let _ = writer.execute_batch("ROLLBACK;");
    }

    #[test]
    fn test_wal_fast_init_runs_backfill_and_defers_when_write_locked() {
        use crate::storage::capabilities::AuditStore;
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("body.db");
        let seeded = SqliteStorageProvider::open(&db_path).expect("seed init");
        let rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("test", "test", "legacy-fast-path-event"),
        );
        seeded
            .insert_audit_event(&rec)
            .expect("insert legacy audit");
        seeded
            .conn()
            .lock()
            .expect("lock sqlite")
            .execute("DELETE FROM kernel_event_log", [])
            .expect("clear canonical events");
        drop(seeded);

        let writer = rusqlite::Connection::open(&db_path).expect("open writer");
        writer
            .execute_batch("BEGIN IMMEDIATE;")
            .expect("writer begin immediate");

        let locked_open = SqliteStorageProvider::open_with_busy_timeout(&db_path, 200).expect(
            "WAL fast-path open_with_busy_timeout must succeed even when backfill hits write lock",
        );
        drop(locked_open);

        writer.execute_batch("ROLLBACK;").expect("writer rollback");
        drop(writer);

        let reopened =
            SqliteStorageProvider::open(&db_path).expect("reopen after write lock released");
        let canonical = crate::storage::canonical::load_canonical_audit_events(&reopened)
            .expect("load canonical");
        assert_eq!(canonical.len(), 1);
        assert_eq!(
            canonical[0].origin,
            crate::storage::canonical::CanonicalAuditOrigin::LegacyBackfill
        );
        assert_eq!(canonical[0].audit_record.event_id, rec.event_id);
    }

    #[test]
    fn test_wal_fast_path_sets_synchronous_normal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("wal_sync.db");
        let first = SqliteStorageProvider::open_with_busy_timeout(&db_path, 5000).expect("first open");
        drop(first);

        let second =
            SqliteStorageProvider::open_with_busy_timeout(&db_path, 5000).expect("second open");
        let conn_arc = second.conn();
        let conn = conn_arc.lock().expect("lock");
        let sync_mode: i64 = conn
            .query_row("PRAGMA synchronous;", [], |r| r.get(0))
            .expect("query PRAGMA synchronous");
        assert_eq!(sync_mode, 1, "WAL fast-path must enforce PRAGMA synchronous = NORMAL (1)");
    }

    #[test]
    fn test_purge_stale_metadata_respects_age_and_preserves_active_assets() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        provider.init().expect("init");
        let make_asset = |path: &str, status: &str| AssetRecord {
            id: format!("a-{path}"),
            path: path.to_string(),
            asset_type: "script".to_string(),
            owner: "tester".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: None,
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: Some(1),
            tags: Vec::new(),
            status: status.to_string(),
        };
        provider
            .upsert_asset(&make_asset("/tmp/old_missing.py", "missing"))
            .expect("old missing");
        provider
            .upsert_asset(&make_asset("/tmp/fresh_missing.py", "missing"))
            .expect("fresh missing");
        provider
            .upsert_asset(&make_asset("/tmp/active.py", "active"))
            .expect("active");

        {
            let conn_arc = provider.conn();
            let conn = conn_arc.lock().expect("lock");
            conn.execute(
                "UPDATE assets SET updated_at = datetime('now', '-48 hours') WHERE path = '/tmp/old_missing.py'",
                [],
            )
            .expect("age old missing");
            conn.execute(
                "UPDATE assets SET updated_at = datetime('now') WHERE path = '/tmp/fresh_missing.py'",
                [],
            )
            .expect("timestamp fresh missing");
        }

        let (purged_24h, _cleared) = provider.purge_stale_metadata(24).expect("purge 24h");
        assert_eq!(purged_24h, 1);
        assert!(provider.get_asset_by_path("/tmp/old_missing.py").expect("q").is_none());
        assert!(provider.get_asset_by_path("/tmp/fresh_missing.py").expect("q").is_some());
        assert!(provider.get_asset_by_path("/tmp/active.py").expect("q").is_some());

        let (purged_all, _cleared2) = provider.purge_stale_metadata(0).expect("purge 0h");
        assert_eq!(purged_all, 1);
        assert!(provider.get_asset_by_path("/tmp/fresh_missing.py").expect("q").is_none());
        assert!(provider.get_asset_by_path("/tmp/active.py").expect("q").is_some());
    }
}
