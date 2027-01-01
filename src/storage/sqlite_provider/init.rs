use super::{SqliteStorageProvider, SCHEMA_SQL};
use anyhow::{Context, Result};
use rusqlite::params;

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
    if max_migration < 10 {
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
    if has_workspace_root != 1 {
        return false;
    }
    let dup_indexes: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN ('idx_assets_path', 'idx_asset_segments_path')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    dup_indexes == 0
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
