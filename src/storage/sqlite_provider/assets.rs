use super::{SqliteStorageProvider, SCHEMA_SQL};
use anyhow::{Context, Result};
use rusqlite::params;
use crate::storage::models::*;

fn sqlite_schema_fast_ready(conn: &rusqlite::Connection) -> bool {
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap_or_default();
    if !journal_mode.eq_ignore_ascii_case("wal") {
        return false;
    }
    let body_version: Option<String> = conn
        .query_row(
            "SELECT value FROM config WHERE key = 'body_version'",
            [],
            |row| row.get(0),
        )
        .ok();
    if body_version.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
        return false;
    }
    let max_migration: i64 = conn
        .query_row("SELECT COALESCE(MAX(version), 0) FROM migrations", [], |row| row.get(0))
        .unwrap_or(0);
    if max_migration < 9 {
        return false;
    }
    let critical_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'table' AND name IN (
                 'memories', 'assets', 'asset_segments', 'agent_artifacts', 'coordination_locks', 'body_checkpoints',
                 'fact_nodes', 'fact_edges', 'scan_jobs', 'placement_rules',
                 'scan_policies', 'kernel_event_log', 'audit_events', 'semantic_dictionary'
             )",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    if critical_count != 14 {
        return false;
    }
    let has_workspace_root: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('body_checkpoints') WHERE name = 'workspace_root'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    has_workspace_root == 1
}

fn is_sqlite_busy_error(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(rusqlite::Error::SqliteFailure(sqlite_err, _)) =
            cause.downcast_ref::<rusqlite::Error>()
        {
            if matches!(
                sqlite_err.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) {
                return true;
            }
        }
    }
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("database is locked") || msg.contains("database table is locked")
}

impl SqliteStorageProvider {
    pub(super) fn impl_init(&self) -> Result<()> {
        let fast_ready = {
            let conn = self.lock_conn()?;
            sqlite_schema_fast_ready(&conn)
        };
        if fast_ready {
            if let Err(err) = crate::storage::canonical::backfill_legacy_audit(self) {
                if is_sqlite_busy_error(&err) {
                    eprintln!(
                        "[SQLite][WARN] WAL 快路径跳过忙锁期审计回填（待下次可写打开自动补齐）: {}",
                        err
                    );
                } else {
                    return Err(err).context("回填 SQLite 旗舰规范审计日志失败");
                }
            }
            return Ok(());
        }
        let conn = self.lock_conn()?;
        conn.execute_batch(SCHEMA_SQL)
            .context("执行内置 SQLite Schema 批处理失败")?;
        // 幂等无损迁移兼容已存在历史数据库（自动识别重命名列并补齐缺失列）
        super::schema_reconcile::reconcile_sqlite_schema(&conn)
            .context("执行 SQLite Schema 历史库自愈迁移失败")?;
        conn.execute("CREATE TABLE IF NOT EXISTS scan_jobs (
            id              TEXT PRIMARY KEY,
            root_path       TEXT NOT NULL,
            status          TEXT NOT NULL CHECK (status IN ('pending','running','paused','completed','failed')),
            last_path       TEXT,
            scanned_dirs    INTEGER DEFAULT 0,
            scanned_files   INTEGER DEFAULT 0,
            total_assets    INTEGER DEFAULT 0,
            shallow_blocked INTEGER DEFAULT 0,
            error_message   TEXT,
            started_at      TEXT,
            paused_at       TEXT,
            completed_at    TEXT,
            created_at      TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            updated_at      TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        )", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_scan_jobs_status ON scan_jobs(status)", [])?;

        conn.execute("CREATE TABLE IF NOT EXISTS fact_nodes (
            id          TEXT PRIMARY KEY,
            node_type   TEXT NOT NULL CHECK (node_type IN ('project','tool','port','service','cron','file','authoritative_site','section','domain_term','knowhow')),
            name        TEXT NOT NULL,
            label       TEXT NOT NULL,
            properties  TEXT DEFAULT '{}',
            embedding   TEXT DEFAULT '[]',
            updated_at  TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        )", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_fact_nodes_type ON fact_nodes(node_type)", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_fact_nodes_name ON fact_nodes(name)", [])?;

        let existing_node_ddl: String = conn
            .query_row(
                "SELECT COALESCE(sql, '') FROM sqlite_master WHERE type='table' AND name='fact_nodes'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_default();
        if !existing_node_ddl.is_empty() && !existing_node_ddl.contains("domain_term") {
            run_fk_off_table_migration(
                &conn,
                "fact_nodes",
                "CREATE TABLE fact_nodes_v61 (
                     id          TEXT PRIMARY KEY,
                     node_type   TEXT NOT NULL CHECK (node_type IN ('project','tool','port','service','cron','file','authoritative_site','section','domain_term','knowhow')),
                     name        TEXT NOT NULL,
                     label       TEXT NOT NULL,
                     properties  TEXT DEFAULT '{}',
                     embedding   TEXT DEFAULT '[]',
                     updated_at  TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
                 );
                 INSERT OR IGNORE INTO fact_nodes_v61 (id, node_type, name, label, properties, embedding, updated_at)
                 SELECT id, node_type, name, label, properties, COALESCE(embedding, '[]'), updated_at FROM fact_nodes;
                 DROP TABLE fact_nodes;
                 ALTER TABLE fact_nodes_v61 RENAME TO fact_nodes;
                 CREATE INDEX IF NOT EXISTS idx_fact_nodes_type ON fact_nodes(node_type);
                 CREATE INDEX IF NOT EXISTS idx_fact_nodes_name ON fact_nodes(name);",
            );
        }

        conn.execute("CREATE TABLE IF NOT EXISTS fact_edges (
            id             INTEGER PRIMARY KEY AUTOINCREMENT,
            source_id      TEXT NOT NULL,
            target_id      TEXT NOT NULL,
            relation       TEXT NOT NULL CHECK (relation IN ('depends_on','listens_on','scheduled_by','reads','writes','part_of','calls','contains','uses_tool','runs_as','documented_by','semantically_related','mentions','co_occurs_with','causes','mitigates','contrasts_with','applies_when','supersedes')),
            properties     TEXT DEFAULT '{}',
            confidence     REAL DEFAULT 1.0,
            evidence_tier  TEXT NOT NULL DEFAULT 'L1_EXPLICIT',
            weight         REAL NOT NULL DEFAULT 1.0,
            direction_kind TEXT NOT NULL DEFAULT 'forward_dependency',
            updated_at     TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            UNIQUE(source_id, target_id, relation),
            FOREIGN KEY(source_id) REFERENCES fact_nodes(id) ON DELETE CASCADE,
            FOREIGN KEY(target_id) REFERENCES fact_nodes(id) ON DELETE CASCADE
        )", [])?;

        // 幂等热迁移老库 fact_edges（补充 evidence_tier/weight/direction_kind 并放开 Phase 61 知识网络关系 CHECK 约束）
        let existing_ddl: String = conn
            .query_row(
                "SELECT COALESCE(sql, '') FROM sqlite_master WHERE type='table' AND name='fact_edges'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_default();
        if !existing_ddl.is_empty()
            && (!existing_ddl.contains("evidence_tier")
                || !existing_ddl.contains("semantically_related")
                || !existing_ddl.contains("co_occurs_with"))
        {
            let has_tier_col = existing_ddl.contains("evidence_tier");
            let copy_sql = if has_tier_col {
                "SELECT id, source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at FROM fact_edges"
            } else {
                "SELECT id, source_id, target_id, relation, properties, confidence, 'L1_EXPLICIT', confidence,
                        CASE relation WHEN 'scheduled_by' THEN 'reverse_schedule' WHEN 'part_of' THEN 'derivation_flow' WHEN 'contains' THEN 'derivation_flow' ELSE 'forward_dependency' END,
                        updated_at
                 FROM fact_edges"
            };
            let migration_sql = format!(
                "CREATE TABLE fact_edges_v61 (
                     id             INTEGER PRIMARY KEY AUTOINCREMENT,
                     source_id      TEXT NOT NULL,
                     target_id      TEXT NOT NULL,
                     relation       TEXT NOT NULL CHECK (relation IN ('depends_on','listens_on','scheduled_by','reads','writes','part_of','calls','contains','uses_tool','runs_as','documented_by','semantically_related','mentions','co_occurs_with','causes','mitigates','contrasts_with','applies_when','supersedes')),
                     properties     TEXT DEFAULT '{{}}',
                     confidence     REAL DEFAULT 1.0,
                     evidence_tier  TEXT NOT NULL DEFAULT 'L1_EXPLICIT',
                     weight         REAL NOT NULL DEFAULT 1.0,
                     direction_kind TEXT NOT NULL DEFAULT 'forward_dependency',
                     updated_at     TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                     UNIQUE(source_id, target_id, relation),
                     FOREIGN KEY(source_id) REFERENCES fact_nodes(id) ON DELETE CASCADE,
                     FOREIGN KEY(target_id) REFERENCES fact_nodes(id) ON DELETE CASCADE
                 );
                 INSERT OR IGNORE INTO fact_edges_v61 (id, source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at)
                 {};
                 DROP TABLE fact_edges;
                 ALTER TABLE fact_edges_v61 RENAME TO fact_edges;",
                copy_sql
            );
            run_fk_off_table_migration(&conn, "fact_edges", &migration_sql);
        }

        conn.execute("CREATE INDEX IF NOT EXISTS idx_fact_edges_source ON fact_edges(source_id)", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_fact_edges_target ON fact_edges(target_id)", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_fact_edges_relation ON fact_edges(relation)", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_fact_edges_tier ON fact_edges(evidence_tier)", [])?;

        let base = crate::config::Config::load_effective_or_default().effective_workspace_base();
        let home = crate::config::home_dir();
        for r in crate::storage::default_seed_placement_rules(&base) {
            conn.execute(
                "INSERT OR IGNORE INTO placement_rules (id, rule_name, pattern_type, target_base_dir, naming_pattern, description, guideline, priority)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    r.id,
                    r.rule_name,
                    r.pattern_type,
                    r.target_base_dir,
                    r.naming_pattern,
                    r.description,
                    r.guideline,
                    r.priority,
                ],
            )?;
        }
        for p in crate::storage::default_seed_scan_policies(&base, &home) {
            conn.execute(
                "INSERT OR IGNORE INTO scan_policies (id, path_pattern, tier, max_depth, enable_fts, enable_vec, enable_graph, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    p.id,
                    p.path_pattern,
                    p.tier,
                    p.max_depth,
                    if p.enable_fts { 1 } else { 0 },
                    if p.enable_vec { 1 } else { 0 },
                    if p.enable_graph { 1 } else { 0 },
                    p.notes,
                ],
            )?;
        }

        drop(conn);
        crate::storage::canonical::backfill_legacy_audit(self)
            .context("回填 SQLite 旗舰规范审计日志失败")?;
        Ok(())
    }


    pub(super) fn impl_provider_name(&self) -> &'static str {
        "sqlite"
    }


    pub(super) fn impl_list_created_at_map(&self, table: &str) -> Result<std::collections::HashMap<String, String>> {
        let conn = self.lock_conn()?;
        let sql = match table {
            "assets" => "SELECT id, created_at FROM assets WHERE created_at IS NOT NULL",
            "memories" => "SELECT id, created_at FROM memories WHERE created_at IS NOT NULL",
            _ => anyhow::bail!("不支持批量提取 created_at 的表: {}", table),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for r in rows {
            let (id, ts) = r?;
            map.insert(id, ts);
        }
        Ok(map)
    }


    pub(super) fn impl_get_placement_rules(&self) -> Result<Vec<PlacementRule>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, rule_name, pattern_type, target_base_dir, naming_pattern, description, guideline, priority 
             FROM placement_rules ORDER BY priority ASC"
        )?;

        let rules = stmt.query_map([], |row| {
            Ok(PlacementRule {
                id: row.get(0)?,
                rule_name: row.get(1)?,
                pattern_type: row.get(2)?,
                target_base_dir: row.get(3)?,
                naming_pattern: row.get(4)?,
                description: row.get(5)?,
                guideline: row.get(6)?,
                priority: row.get(7)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;

        Ok(rules)
    }


    pub(super) fn impl_insert_placement_rule(&self, rule: &PlacementRule) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO placement_rules (id, rule_name, pattern_type, target_base_dir, naming_pattern, description, guideline, priority)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(rule_name) DO UPDATE SET
                pattern_type = excluded.pattern_type,
                target_base_dir = excluded.target_base_dir,
                naming_pattern = excluded.naming_pattern,
                description = excluded.description,
                guideline = excluded.guideline,
                priority = excluded.priority",
            params![
                rule.id,
                rule.rule_name,
                rule.pattern_type,
                rule.target_base_dir,
                rule.naming_pattern,
                rule.description,
                rule.guideline,
                rule.priority,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_scan_policies(&self) -> Result<Vec<ScanPolicy>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, path_pattern, tier, max_depth, enable_fts, enable_vec, enable_graph, notes 
             FROM scan_policies"
        )?;

        let policies = stmt.query_map([], |row| {
            Ok(ScanPolicy {
                id: row.get(0)?,
                path_pattern: row.get(1)?,
                tier: row.get(2)?,
                max_depth: row.get(3)?,
                enable_fts: row.get::<_, i32>(4)? != 0,
                enable_vec: row.get::<_, i32>(5)? != 0,
                enable_graph: row.get::<_, i32>(6)? != 0,
                notes: row.get(7)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;

        Ok(policies)
    }


    pub(super) fn impl_upsert_scan_policy(&self, policy: &ScanPolicy) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM scan_policies WHERE id = ?1 OR path_pattern = ?2",
            params![policy.id, policy.path_pattern],
        )?;
        conn.execute(
            "INSERT INTO scan_policies (id, path_pattern, tier, max_depth, enable_fts, enable_vec, enable_graph, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                policy.id,
                policy.path_pattern,
                policy.tier,
                policy.max_depth,
                policy.enable_fts as i32,
                policy.enable_vec as i32,
                policy.enable_graph as i32,
                policy.notes,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_delete_scan_policy(&self, id: &str, path_pattern: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM scan_policies WHERE id = ?1 OR path_pattern = ?2",
            rusqlite::params![id, path_pattern],
        )?;
        Ok(())
    }


    pub(super) fn impl_upsert_asset(&self, asset: &AssetRecord) -> Result<()> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteWrite);
        let conn = self.lock_conn()?;
        let desc_kv_str = serde_json::to_string(&asset.desc_kv)?;
        let tags_str = serde_json::to_string(&asset.tags)?;
        let invalidate_embedding: i32 = if asset
            .desc_kv
            .get("embedding_status")
            .and_then(|v| v.as_str())
            == Some("stale")
            || asset.status == "missing"
        {
            1
        } else {
            0
        };

        conn.execute(
            "INSERT INTO assets (id, path, type, owner, security_level, scan_tier, description, desc_kv, usage, size_bytes, file_count, tags, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
             ON CONFLICT(path) DO UPDATE SET
                type = excluded.type,
                owner = excluded.owner,
                security_level = excluded.security_level,
                scan_tier = excluded.scan_tier,
                description = excluded.description,
                desc_kv = excluded.desc_kv,
                usage = excluded.usage,
                size_bytes = excluded.size_bytes,
                file_count = excluded.file_count,
                tags = excluded.tags,
                status = excluded.status,
                embedding = CASE WHEN ?14 != 0 THEN X'' ELSE assets.embedding END,
                content_text = CASE WHEN excluded.status = 'missing' THEN '' ELSE assets.content_text END,
                updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')",
            params![
                asset.id,
                asset.path,
                asset.asset_type,
                asset.owner,
                asset.security_level,
                asset.scan_tier,
                asset.description,
                desc_kv_str,
                asset.usage,
                asset.size_bytes,
                asset.file_count,
                tags_str,
                asset.status,
                invalidate_embedding,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_asset_by_path(&self, path: &str) -> Result<Option<AssetRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, path, type, owner, security_level, scan_tier, description, desc_kv, usage, size_bytes, file_count, tags, status
             FROM assets WHERE path = ?1"
        )?;

        let mut rows = stmt.query(params![path])?;
        if let Some(row) = rows.next()? {
            let desc_kv_str: String = row.get(7)?;
            let tags_str: String = row.get(11)?;
            let desc_kv: serde_json::Value = serde_json::from_str(&desc_kv_str).unwrap_or(serde_json::json!({}));
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();

            Ok(Some(AssetRecord {
                id: row.get(0)?,
                path: row.get(1)?,
                asset_type: row.get(2)?,
                owner: row.get(3)?,
                security_level: row.get(4)?,
                scan_tier: row.get(5)?,
                description: row.get(6)?,
                desc_kv,
                usage: row.get(8)?,
                size_bytes: row.get(9)?,
                file_count: row.get(10)?,
                tags,
                status: row.get(12)?,
            }))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_search_assets_fts(&self, query: &str, limit: usize) -> Result<Vec<AssetRecord>> {
        let candidates = super::build_fts_query_candidates(query);
        if candidates.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT a.id, a.path, a.type, a.owner, a.security_level, a.scan_tier, a.description, a.desc_kv, a.usage, a.size_bytes, a.file_count, a.tags, a.status
             FROM assets_fts f
             JOIN assets a ON f.rowid = a.rowid
             WHERE assets_fts MATCH ?1 AND a.status = 'active'
             ORDER BY bm25(assets_fts, 10.0, 5.0, 3.0, 2.0, 4.0, 1.0)
             LIMIT ?2"
        )?;

        let mut merged: Vec<AssetRecord> = Vec::new();
        let mut seen_paths = std::collections::HashSet::new();
        for fts_q in &candidates {
            let Ok(mapped) = stmt.query_map(params![fts_q, limit as i64], |row| {
                let desc_kv_str: String = row.get(7)?;
                let tags_str: String = row.get(11)?;
                let desc_kv: serde_json::Value = serde_json::from_str(&desc_kv_str).unwrap_or(serde_json::json!({}));
                let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();

                Ok(AssetRecord {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    asset_type: row.get(2)?,
                    owner: row.get(3)?,
                    security_level: row.get(4)?,
                    scan_tier: row.get(5)?,
                    description: row.get(6)?,
                    desc_kv,
                    usage: row.get(8)?,
                    size_bytes: row.get(9)?,
                    file_count: row.get(10)?,
                    tags,
                    status: row.get(12)?,
                })
            }) else {
                continue;
            };
            for row in mapped.flatten() {
                if seen_paths.insert(row.path.clone()) {
                    merged.push(row);
                    if merged.len() >= limit {
                        return Ok(merged);
                    }
                }
            }
            if !merged.is_empty() {
                break;
            }
        }

        Ok(merged)
    }


    pub(super) fn impl_list_assets(&self, limit: usize) -> Result<Vec<AssetRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, path, type, owner, security_level, scan_tier, description, desc_kv, usage, size_bytes, file_count, tags, status
             FROM assets
             ORDER BY updated_at DESC
             LIMIT ?1"
        )?;

        let rows = stmt.query_map(params![limit as i64], |row| {
            let desc_kv_str: String = row.get(7)?;
            let tags_str: String = row.get(11)?;
            let desc_kv: serde_json::Value = serde_json::from_str(&desc_kv_str).unwrap_or(serde_json::json!({}));
            let tags: Vec<String> = serde_json::from_str(&tags_str).unwrap_or_default();

            Ok(AssetRecord {
                id: row.get(0)?,
                path: row.get(1)?,
                asset_type: row.get(2)?,
                owner: row.get(3)?,
                security_level: row.get(4)?,
                scan_tier: row.get(5)?,
                description: row.get(6)?,
                desc_kv,
                usage: row.get(8)?,
                size_bytes: row.get(9)?,
                file_count: row.get(10)?,
                tags,
                status: row.get(12)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_replace_active_processes(&self, procs: &[ActiveProcessRecord]) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        tx.execute("DELETE FROM active_processes", [])?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO active_processes (id, pid, name, command, owner, associated_path, listening_ports, status, cpu_pct, mem_bytes, gpu_allocated_mb, started_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
            )?;

            for p in procs {
                let ports_str = serde_json::to_string(&p.listening_ports)?;
                stmt.execute(params![
                    p.id,
                    p.pid,
                    p.name,
                    p.command,
                    p.owner,
                    p.associated_path,
                    ports_str,
                    p.status,
                    p.cpu_pct,
                    p.mem_bytes as i64,
                    p.gpu_allocated_mb,
                    p.started_at,
                ])?;
            }
        }

        tx.commit()?;
        Ok(())
    }


    pub(super) fn impl_list_active_processes(&self) -> Result<Vec<ActiveProcessRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, pid, name, command, owner, associated_path, listening_ports, status, cpu_pct, mem_bytes, gpu_allocated_mb, started_at
             FROM active_processes ORDER BY cpu_pct DESC"
        )?;

        let rows = stmt.query_map([], |row| {
            let ports_str: String = row.get(6)?;
            let listening_ports: Vec<u16> = serde_json::from_str(&ports_str).unwrap_or_default();
            let mem_bytes_i64: i64 = row.get(9)?;

            Ok(ActiveProcessRecord {
                id: row.get(0)?,
                pid: row.get(1)?,
                name: row.get(2)?,
                command: row.get(3)?,
                owner: row.get(4)?,
                associated_path: row.get(5)?,
                listening_ports,
                status: row.get(7)?,
                cpu_pct: row.get(8)?,
                mem_bytes: mem_bytes_i64 as u64,
                gpu_allocated_mb: row.get(10)?,
                started_at: row.get(11)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_create_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO scan_jobs (id, root_path, status, last_path, scanned_dirs, scanned_files, total_assets, shallow_blocked, error_message, started_at, paused_at, completed_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'), strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))",
            params![
                job.id,
                job.root_path,
                job.status,
                job.last_path,
                job.scanned_dirs,
                job.scanned_files,
                job.total_assets,
                job.shallow_blocked,
                job.error_message,
                job.started_at,
                job.paused_at,
                job.completed_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_update_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE scan_jobs SET
                status = ?2,
                last_path = ?3,
                scanned_dirs = ?4,
                scanned_files = ?5,
                total_assets = ?6,
                shallow_blocked = ?7,
                error_message = ?8,
                started_at = ?9,
                paused_at = ?10,
                completed_at = ?11,
                updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')
             WHERE id = ?1",
            params![
                job.id,
                job.status,
                job.last_path,
                job.scanned_dirs,
                job.scanned_files,
                job.total_assets,
                job.shallow_blocked,
                job.error_message,
                job.started_at,
                job.paused_at,
                job.completed_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_scan_job(&self, id: &str) -> Result<Option<ScanJobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, root_path, status, last_path, scanned_dirs, scanned_files, total_assets, shallow_blocked, error_message, started_at, paused_at, completed_at, created_at, updated_at
             FROM scan_jobs WHERE id = ?1"
        )?;

        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(ScanJobRecord {
                id: row.get(0)?,
                root_path: row.get(1)?,
                status: row.get(2)?,
                last_path: row.get(3)?,
                scanned_dirs: row.get(4)?,
                scanned_files: row.get(5)?,
                total_assets: row.get(6)?,
                shallow_blocked: row.get(7)?,
                error_message: row.get(8)?,
                started_at: row.get(9)?,
                paused_at: row.get(10)?,
                completed_at: row.get(11)?,
                created_at: row.get(12)?,
                updated_at: row.get(13)?,
            }))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_list_scan_jobs(&self, limit: usize) -> Result<Vec<ScanJobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, root_path, status, last_path, scanned_dirs, scanned_files, total_assets, shallow_blocked, error_message, started_at, paused_at, completed_at, created_at, updated_at
             FROM scan_jobs ORDER BY created_at DESC LIMIT ?1"
        )?;

        let jobs = stmt.query_map(params![limit as i64], |row| {
            Ok(ScanJobRecord {
                id: row.get(0)?,
                root_path: row.get(1)?,
                status: row.get(2)?,
                last_path: row.get(3)?,
                scanned_dirs: row.get(4)?,
                scanned_files: row.get(5)?,
                total_assets: row.get(6)?,
                shallow_blocked: row.get(7)?,
                error_message: row.get(8)?,
                started_at: row.get(9)?,
                paused_at: row.get(10)?,
                completed_at: row.get(11)?,
                created_at: row.get(12)?,
                updated_at: row.get(13)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;

        Ok(jobs)
    }


    pub(super) fn impl_get_active_scan_job(&self) -> Result<Option<ScanJobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, root_path, status, last_path, scanned_dirs, scanned_files, total_assets, shallow_blocked, error_message, started_at, paused_at, completed_at, created_at, updated_at
             FROM scan_jobs WHERE status IN ('pending', 'running', 'paused') ORDER BY updated_at DESC LIMIT 1"
        )?;

        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            Ok(Some(ScanJobRecord {
                id: row.get(0)?,
                root_path: row.get(1)?,
                status: row.get(2)?,
                last_path: row.get(3)?,
                scanned_dirs: row.get(4)?,
                scanned_files: row.get(5)?,
                total_assets: row.get(6)?,
                shallow_blocked: row.get(7)?,
                error_message: row.get(8)?,
                started_at: row.get(9)?,
                paused_at: row.get(10)?,
                completed_at: row.get(11)?,
                created_at: row.get(12)?,
                updated_at: row.get(13)?,
            }))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_update_asset_embedding(&self, path: &str, embedding: &[f32]) -> Result<()> {
        let conn = self.lock_conn()?;
        let emb_blob = super::encode_embedding_blob(embedding);
        conn.execute(
            "UPDATE assets SET embedding = ?1, updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now') WHERE path = ?2",
            params![emb_blob, path],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_asset_embedding(&self, path: &str) -> Result<Vec<f32>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT embedding FROM assets WHERE path = ?1")?;
        let mut rows = stmt.query(params![path])?;
        if let Some(row) = rows.next()? {
            Ok(super::decode_embedding_value(row.get_ref(0)?))
        } else {
            Ok(Vec::new())
        }
    }

    /// 规范化路径（去掉除 `/` 外的尾斜杠），用于前缀边界安全匹配。
    fn normalize_asset_prefix(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed == "/" {
            "/".to_string()
        } else {
            trimmed.trim_end_matches('/').to_string()
        }
    }

    /// 从资产索引中注销指定路径或目录前缀（同时通过 FTS5 DELETE 触发器清理双全文索引）。
    pub fn delete_assets_by_path_or_prefix(&self, target: &str, prefix_mode: bool) -> Result<usize> {
        let norm = Self::normalize_asset_prefix(target);
        if norm.is_empty() {
            return Ok(0);
        }
        let conn = self.lock_conn()?;
        let deleted = if prefix_mode {
            let like_pat = if norm == "/" {
                "/%".to_string()
            } else {
                format!("{}/%", norm)
            };
            conn.execute(
                "DELETE FROM assets WHERE path = ?1 OR path LIKE ?2",
                params![norm, like_pat],
            )?
        } else {
            conn.execute("DELETE FROM assets WHERE path = ?1", params![norm])?
        };
        Ok(deleted)
    }

    /// 对指定扫描根下的库内资产做磁盘存在性差集清理（`keep_missing=false` 物理删除，否则标 `missing` 并清空向量与正文）。
    pub fn prune_missing_assets_under_root(&self, root: &str, keep_missing: bool) -> Result<usize> {
        let root_path = std::path::Path::new(root);
        if !root_path.exists() {
            return Ok(0);
        }
        if root_path.is_dir() && std::fs::read_dir(root_path).is_err() {
            return Ok(0);
        }
        let norm = Self::normalize_asset_prefix(root);
        if norm.is_empty() {
            return Ok(0);
        }
        let like_pat = if norm == "/" {
            "/%".to_string()
        } else {
            format!("{}/%", norm)
        };

        let mut conn = self.lock_conn()?;
        let mut stale_paths: Vec<String> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT path FROM assets WHERE path = ?1 OR path LIKE ?2",
            )?;
            let mut rows = stmt.query(params![norm, like_pat])?;
            while let Some(row) = rows.next()? {
                let p: String = row.get(0)?;
                if !std::path::Path::new(&p).exists() {
                    stale_paths.push(p);
                }
            }
        }
        if stale_paths.is_empty() {
            return Ok(0);
        }

        let tx = conn.transaction()?;
        let mut affected = 0usize;
        if keep_missing {
            let mut upd = tx.prepare(
                "UPDATE assets SET status = 'missing', embedding = X'', content_text = '', updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now') WHERE path = ?1",
            )?;
            for p in &stale_paths {
                affected += upd.execute(params![p])?;
            }
        } else {
            let mut del = tx.prepare("DELETE FROM assets WHERE path = ?1")?;
            for p in &stale_paths {
                affected += del.execute(params![p])?;
            }
        }
        tx.commit()?;
        Ok(affected)
    }
}

pub(crate) fn run_fk_off_table_migration(
    conn: &rusqlite::Connection,
    label: &str,
    body_sql: &str,
) -> bool {
    if let Err(e) = conn.execute_batch("PRAGMA foreign_keys = OFF;") {
        eprintln!("[SQLite][WARN] {} 关闭 PRAGMA foreign_keys 失败: {}", label, e);
        return false;
    }
    let res: rusqlite::Result<()> = (|| {
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        conn.execute_batch(body_sql)?;
        conn.execute_batch("COMMIT;")?;
        Ok(())
    })();
    if let Err(e) = &res {
        if !conn.is_autocommit() {
            if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                eprintln!("[SQLite][WARN] {} ROLLBACK 失败: {}", label, rb);
            }
        }
        eprintln!("[SQLite][WARN] {} 表结构升级跳过: {}", label, e);
    }
    if let Err(fk_err) = conn.execute_batch("PRAGMA foreign_keys = ON;") {
        eprintln!(
            "[SQLite][WARN] {} 恢复 PRAGMA foreign_keys = ON 失败: {}",
            label, fk_err
        );
    }
    res.is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::SqliteStorageProvider;
    use crate::storage::AssetRecord;
    use tempfile::tempdir;

    fn make_asset(path: &str, status: &str) -> AssetRecord {
        AssetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            path: path.to_string(),
            asset_type: "document".to_string(),
            owner: "tester".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some(format!("doc for {}", path)),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: None,
            tags: vec![],
            status: status.to_string(),
        }
    }

    #[test]
    fn test_delete_prefix_boundary_and_prune_missing() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("body.db");
        let provider = SqliteStorageProvider::open(&db_path).unwrap();

        let root_a = dir.path().join("a").join("b");
        let root_b = dir.path().join("a").join("b2");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();

        let keep_file = root_a.join("keep.md");
        let del_file = root_a.join("gone.md");
        let sibling_file = root_b.join("stay.md");
        std::fs::write(&keep_file, "keep").unwrap();
        std::fs::write(&del_file, "gone").unwrap();
        std::fs::write(&sibling_file, "stay").unwrap();

        provider.impl_upsert_asset(&make_asset(&keep_file.to_string_lossy(), "active")).unwrap();
        provider.impl_upsert_asset(&make_asset(&del_file.to_string_lossy(), "active")).unwrap();
        provider.impl_upsert_asset(&make_asset(&sibling_file.to_string_lossy(), "active")).unwrap();

        std::fs::remove_file(&del_file).unwrap();
        let pruned = provider
            .prune_missing_assets_under_root(&root_a.to_string_lossy(), false)
            .unwrap();
        assert_eq!(pruned, 1);
        assert!(provider.impl_get_asset_by_path(&del_file.to_string_lossy()).unwrap().is_none());
        assert!(provider.impl_get_asset_by_path(&keep_file.to_string_lossy()).unwrap().is_some());
        assert!(provider.impl_get_asset_by_path(&sibling_file.to_string_lossy()).unwrap().is_some());

        let removed = provider
            .delete_assets_by_path_or_prefix(&root_a.to_string_lossy(), true)
            .unwrap();
        assert_eq!(removed, 1);
        assert!(provider.impl_get_asset_by_path(&keep_file.to_string_lossy()).unwrap().is_none());
        assert!(provider.impl_get_asset_by_path(&sibling_file.to_string_lossy()).unwrap().is_some());
    }

    #[test]
    fn test_compact_purges_missing_assets_preserves_virtual_active() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("body.db");
        let provider = SqliteStorageProvider::open(&db_path).unwrap();

        let live_file = dir.path().join("live.md");
        std::fs::write(&live_file, "ok").unwrap();
        let missing_marked = dir.path().join("marked.md");
        let virtual_active = dir.path().join("virtual.md");

        provider.impl_upsert_asset(&make_asset(&live_file.to_string_lossy(), "active")).unwrap();
        provider.impl_upsert_asset(&make_asset(&missing_marked.to_string_lossy(), "missing")).unwrap();
        provider.impl_upsert_asset(&make_asset(&virtual_active.to_string_lossy(), "active")).unwrap();

        let rep = provider.compact_legacy_storage().unwrap();
        assert_eq!(rep.missing_assets_purged, 1);
        assert!(provider.impl_get_asset_by_path(&live_file.to_string_lossy()).unwrap().is_some());
        assert!(provider.impl_get_asset_by_path(&missing_marked.to_string_lossy()).unwrap().is_none());
        assert!(provider.impl_get_asset_by_path(&virtual_active.to_string_lossy()).unwrap().is_some());
    }

    #[test]
    fn test_seed_placement_rules_honor_custom_workspace_base_dir() {
        let dir = tempdir().unwrap();
        let custom_base = dir.path().join("custom_ws");
        let cfg_path = dir.path().join("config.toml");
        std::fs::write(
            &cfg_path,
            format!("[workspace]\nbase_dir = \"{}\"\n", custom_base.to_string_lossy()),
        )
        .unwrap();

        let prev = std::env::var_os("AGENT_BODY_CONFIG");
        std::env::set_var("AGENT_BODY_CONFIG", &cfg_path);
        let db_path = dir.path().join("body.db");
        let open_res = SqliteStorageProvider::open(&db_path);
        match prev {
            Some(v) => std::env::set_var("AGENT_BODY_CONFIG", v),
            None => std::env::remove_var("AGENT_BODY_CONFIG"),
        }

        let provider = open_res.expect("open sqlite with custom config");
        let rules = provider.impl_get_placement_rules().expect("get placement rules");
        let custom_str = custom_base.to_string_lossy().to_string();
        assert!(
            rules.iter().any(|r| r.target_base_dir.starts_with(&custom_str)),
            "预置 placement_rules 应继承自定义 [workspace].base_dir={}，实际: {:?}",
            custom_str,
            rules.iter().map(|r| &r.target_base_dir).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_run_fk_off_table_migration_rolls_back_and_restores_fk() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("mig.db");
        let provider = SqliteStorageProvider::open(&db_path).unwrap();
        let conn = provider.lock_conn().unwrap();
        let ok = super::run_fk_off_table_migration(
            &conn,
            "broken_mig",
            "CREATE TABLE mig_tmp(id INTEGER PRIMARY KEY); INSERT INTO nonexistent_table VALUES (1);",
        );
        assert!(!ok, "failing migration must return false");
        assert!(conn.is_autocommit(), "failed migration must roll back open transaction");
        let fk_on: i64 = conn
            .query_row("PRAGMA foreign_keys;", [], |r| r.get(0))
            .expect("query pragma foreign_keys");
        assert_eq!(fk_on, 1, "PRAGMA foreign_keys must be restored to ON after failure");
    }
}
