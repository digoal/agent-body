use std::collections::HashSet;
use anyhow::{Context, Result};
use rusqlite::{params, Connection};

/// 判断指定 SQLite 表是否存在
fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        params![table],
        |_| Ok(()),
    )
    .is_ok()
}

/// 当前二进制支持的最高 SQLite `migrations.version`
pub const CURRENT_MAX_MIGRATION_VERSION: i64 = 10;

/// 只读校验数据库 `migrations.version` 不高于当前二进制支持版本（fail-closed 防止降级破坏 Schema）
pub fn ensure_compatible_migration_version(conn: &Connection, db_label: &str) -> Result<()> {
    if !table_exists(conn, "migrations") {
        return Ok(());
    }
    let max_ver: i64 = conn
        .query_row("SELECT COALESCE(MAX(version), 0) FROM migrations", [], |r| {
            r.get(0)
        })
        .with_context(|| format!("读取 SQLite migrations 版本失败 ({})", db_label))?;
    if max_ver > CURRENT_MAX_MIGRATION_VERSION {
        anyhow::bail!(
            "拒绝降级打开高版本数据库 ({}): migrations 版本为 v{}，高于当前二进制支持的最高版本 v{} (fail-closed)",
            db_label,
            max_ver,
            CURRENT_MAX_MIGRATION_VERSION
        );
    }
    Ok(())
}

/// 列出指定 SQLite 表当前所有列名（保持原始顺序）
fn list_table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let sql = format!("PRAGMA table_info(\"{}\")", table.replace('"', "\"\""));
    let mut stmt = conn
        .prepare(&sql)
        .with_context(|| format!("读取 SQLite 表 {} 列信息失败", table))?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .with_context(|| format!("解析 SQLite 表 {} 列信息失败", table))?;
    Ok(cols)
}

/// 校验 SQLite 标识符仅含安全 ASCII 字符，防止 DDL 注入
fn is_safe_ident(ident: &str) -> bool {
    !ident.is_empty()
        && ident
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 当目标规范列缺失且存在满足匹配条件的旧版命名列时，无损重命名列（100% 保留历史行）
fn rename_legacy_column_if_needed<F>(
    conn: &Connection,
    table: &str,
    canonical_col: &str,
    legacy_matcher: F,
) -> Result<bool>
where
    F: Fn(&str) -> bool,
{
    let cols = list_table_columns(conn, table)?;
    if cols.is_empty() || cols.iter().any(|c| c == canonical_col) {
        return Ok(false);
    }

    let Some(legacy_col) = cols.iter().find(|c| legacy_matcher(c.as_str())) else {
        return Ok(false);
    };

    if !is_safe_ident(table) || !is_safe_ident(legacy_col) || !is_safe_ident(canonical_col) {
        anyhow::bail!(
            "拒绝执行不安全列重命名: {}.{} -> {}",
            table,
            legacy_col,
            canonical_col
        );
    }

    let ddl = format!(
        "ALTER TABLE {} RENAME COLUMN {} TO {}",
        table, legacy_col, canonical_col
    );
    conn.execute(&ddl, []).with_context(|| {
        format!(
            "SQLite 无损重命名历史列失败 ({}.{} -> {})",
            table, legacy_col, canonical_col
        )
    })?;
    eprintln!(
        "[SQLite][MIGRATE] 已无损将历史列 {}.{} 重命名为 {}",
        table, legacy_col, canonical_col
    );
    Ok(true)
}

/// 检查并在必要时补充指定表缺失的非主键列（幂等）
fn ensure_columns_present(
    conn: &Connection,
    table: &str,
    required_cols: &[(&str, &str)],
) -> Result<usize> {
    let existing: HashSet<String> = list_table_columns(conn, table)?.into_iter().collect();
    if existing.is_empty() {
        return Ok(0);
    }
    let mut added = 0usize;
    for &(col_name, col_def) in required_cols {
        if existing.contains(col_name) {
            continue;
        }
        let ddl = format!("ALTER TABLE {} ADD COLUMN {} {}", table, col_name, col_def);
        conn.execute(&ddl, []).with_context(|| {
            format!("SQLite 增量补列失败 ({}.{})", table, col_name)
        })?;
        eprintln!(
            "[SQLite][MIGRATE] 已自动补齐历史库缺失列 {}.{}",
            table, col_name
        );
        added += 1;
    }
    Ok(added)
}

fn ensure_exclusive_lock_unique_index(conn: &Connection) -> Result<bool> {
    if list_table_columns(conn, "coordination_locks")?.is_empty() {
        return Ok(false);
    }
    let index_exists: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_locks_exclusive_resource'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        > 0;
    let removed = conn.execute(
        "DELETE FROM coordination_locks
         WHERE scope = 'exclusive'
           AND rowid NOT IN (
               SELECT rowid FROM (
                   SELECT rowid, ROW_NUMBER() OVER (
                       PARTITION BY resource_type, resource_id
                       ORDER BY julianday(expires_at) DESC, julianday(acquired_at) DESC, rowid DESC
                   ) AS rn
                   FROM coordination_locks
                   WHERE scope = 'exclusive'
               ) WHERE rn = 1
           )",
        [],
    )?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_locks_exclusive_resource
         ON coordination_locks(resource_type, resource_id) WHERE scope = 'exclusive';",
    )?;
    Ok(removed > 0 || !index_exists)
}

/// 执行 SQLite 历史库全量 Schema 幂等自愈与无损迁移：
/// 1. 在 `BEGIN IMMEDIATE` 写锁事务内执行检查与迁移，避免 Daemon/MCP/Web 多进程并发首次打开老库竞态；
/// 2. 自动识别并无损重命名旧版重命名前的历史列（如 benchmark_runs / effectiveness_ledger）；
/// 3. 自动补齐老库缺失的增量列并自动修复失步的外部内容型 FTS5 虚表；
/// 4. 写入迁移版本记录与当前版本号，保证可重入与可观测。
pub(super) fn reconcile_sqlite_schema(conn: &Connection) -> Result<()> {
    ensure_compatible_migration_version(conn, "sqlite")?;
    conn.execute_batch("BEGIN IMMEDIATE;")
        .context("获取 SQLite Schema 迁移写事务锁失败")?;
    let res = reconcile_sqlite_schema_in_tx(conn);
    match res {
        Ok(()) => {
            conn.execute_batch("COMMIT;")
                .context("提交 SQLite Schema 迁移事务失败")?;
            Ok(())
        }
        Err(e) => {
            if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                eprintln!("[SQLite][WARN] Schema 迁移事务回滚失败: {}", rb_err);
            }
            Err(e)
        }
    }
}

fn reconcile_sqlite_schema_in_tx(conn: &Connection) -> Result<()> {
    let max_migration_ver: i64 = conn
        .query_row("SELECT COALESCE(MAX(version), 0) FROM migrations", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    let memories_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .unwrap_or(0);
    let assets_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0))
        .unwrap_or(0);
    let is_fresh_db = max_migration_ver <= 1 && memories_count == 0 && assets_count == 0;

    let mut migrated_any = false;

    // 0. 历史 assets 表先补 content_text 列：否则 schema.sql 已建的触发器引用 NEW.content_text，
    //    会令后续 RENAME COLUMN 校验触发器失败。
    let asset_cols = list_table_columns(conn, "assets")?;
    if !asset_cols.is_empty() && !asset_cols.iter().any(|c| c == "content_text") {
        conn.execute(
            "ALTER TABLE assets ADD COLUMN content_text TEXT NOT NULL DEFAULT ''",
            [],
        )
        .context("历史 assets 表补齐 content_text 列失败")?;
        migrated_any = true;
    }

    // 1. benchmark_runs: 无损将旧版 total_*_tokens（排除 baseline）重命名为 total_body_tokens
    if rename_legacy_column_if_needed(conn, "benchmark_runs", "total_body_tokens", |col| {
        col.starts_with("total_")
            && col.ends_with("_tokens")
            && col != "total_baseline_tokens"
            && col != "total_body_tokens"
    })? {
        migrated_any = true;
    }

    // 2. effectiveness_ledger: 无损将旧版 *_tokens / *_rounds 重命名为 body_tokens / body_rounds
    if rename_legacy_column_if_needed(conn, "effectiveness_ledger", "body_tokens", |col| {
        col.ends_with("_tokens") && col != "baseline_tokens" && col != "body_tokens"
    })? {
        migrated_any = true;
    }
    if rename_legacy_column_if_needed(conn, "effectiveness_ledger", "body_rounds", |col| {
        col.ends_with("_rounds") && col != "baseline_rounds" && col != "body_rounds"
    })? {
        migrated_any = true;
    }

    // 3. 对历史库执行关键表的全列完整性自检与缺列自动补齐
    let column_specs: &[(&str, &[(&str, &str)])] = &[
        (
            "memories",
            &[
                ("sensitive", "INTEGER DEFAULT 0"),
                ("embedding", "TEXT DEFAULT '[]'"),
                ("last_accessed_at", "TEXT"),
                ("access_count", "INTEGER DEFAULT 0"),
                ("provenance", "TEXT NOT NULL DEFAULT 'unknown'"),
                ("confidence", "REAL NOT NULL DEFAULT 0"),
                ("trust_level", "TEXT NOT NULL DEFAULT 'low'"),
                ("expires_at", "TEXT"),
                ("last_verified_at", "TEXT"),
                ("contradiction_refs", "TEXT DEFAULT '[]'"),
                ("demote_count", "INTEGER NOT NULL DEFAULT 0"),
                ("demote_reason", "TEXT"),
                ("demoted_at", "TEXT"),
            ],
        ),
        (
            "assets",
            &[
                ("embedding", "TEXT DEFAULT '[]'"),
                ("content_text", "TEXT NOT NULL DEFAULT ''"),
                ("last_scanned_at", "TEXT"),
                ("last_modified_at", "TEXT"),
            ],
        ),
        ("fact_nodes", &[("embedding", "TEXT DEFAULT '[]'")]),
        (
            "links",
            &[
                ("line_number", "INTEGER DEFAULT NULL"),
                ("snippet", "TEXT DEFAULT NULL"),
                ("provenance", "TEXT DEFAULT 'static_scan'"),
            ],
        ),
        (
            "benchmark_runs",
            &[
                ("total_body_tokens", "INTEGER NOT NULL DEFAULT 0"),
                ("total_hazards_intercepted", "INTEGER NOT NULL DEFAULT 0"),
                ("total_noise_blocked", "INTEGER NOT NULL DEFAULT 0"),
                ("sla_passed", "INTEGER NOT NULL DEFAULT 0"),
                ("results_json", "TEXT NOT NULL DEFAULT '[]'"),
                ("report_sha256", "TEXT NOT NULL DEFAULT ''"),
                ("duration_ms", "INTEGER NOT NULL DEFAULT 0"),
            ],
        ),
        (
            "effectiveness_ledger",
            &[
                ("session_id", "TEXT NOT NULL DEFAULT 'default'"),
                ("body_tokens", "INTEGER NOT NULL DEFAULT 0"),
                ("body_rounds", "INTEGER NOT NULL DEFAULT 1"),
                ("hazard_intercepted", "INTEGER NOT NULL DEFAULT 0"),
                ("noise_blocked", "INTEGER NOT NULL DEFAULT 0"),
                ("elapsed_us", "INTEGER NOT NULL DEFAULT 0"),
            ],
        ),
        (
            "audit_events",
            &[
                ("concurrency_mode", "TEXT DEFAULT NULL"),
                ("before_after_delta", "TEXT NOT NULL DEFAULT '{}'"),
                ("elapsed_us", "INTEGER NOT NULL DEFAULT 0"),
            ],
        ),
        ("changes", &[("source_session", "TEXT")]),
        (
            "body_checkpoints",
            &[
                ("resumed_by_brain", "TEXT DEFAULT NULL"),
                ("resumed_at", "TEXT DEFAULT NULL"),
                ("tx_epoch", "INTEGER NOT NULL DEFAULT 0"),
                ("fast_weight_snapshot_id", "TEXT DEFAULT NULL"),
                ("fast_weight_base_model", "TEXT DEFAULT NULL"),
                ("workspace_root", "TEXT DEFAULT NULL"),
            ],
        ),
        (
            "kernel_event_log",
            &[
                ("action_id", "TEXT"),
                ("action_json", "TEXT"),
                ("schema_version", "INTEGER NOT NULL DEFAULT 1"),
            ],
        ),
    ];

    for &(table, cols) in column_specs {
        if ensure_columns_present(conn, table, cols)? > 0 {
            migrated_any = true;
        }
    }

    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_kernel_event_log_action
         ON kernel_event_log(action_id);
         CREATE INDEX IF NOT EXISTS idx_audit_created_at
         ON audit_events(created_at DESC);
         CREATE INDEX IF NOT EXISTS idx_body_checkpoints_workspace_time
         ON body_checkpoints(status, workspace_root, created_at DESC);",
    )?;

    if ensure_exclusive_lock_unique_index(conn)? && !is_fresh_db {
        migrated_any = true;
    }

    // 3.5. 升级旧版 5 列 assets_fts 至 6 列（含 content_text），并确保 assets_trigram_fts 存在
    let assets_fts_cols = list_table_columns(conn, "assets_fts")?;
    if !assets_fts_cols.is_empty() && !assets_fts_cols.iter().any(|c| c == "content_text") {
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS assets_fts_insert;
             DROP TRIGGER IF EXISTS assets_fts_delete;
             DROP TRIGGER IF EXISTS assets_fts_update;
             DROP TABLE IF EXISTS assets_fts;
             CREATE VIRTUAL TABLE assets_fts USING fts5(
                 path,
                 description,
                 desc_kv,
                 usage,
                 tags,
                 content_text,
                 content=assets,
                 content_rowid=rowid,
                 tokenize='unicode61 remove_diacritics 2'
             );
             CREATE TRIGGER assets_fts_insert AFTER INSERT ON assets BEGIN
                 INSERT INTO assets_fts(rowid, path, description, desc_kv, usage, tags, content_text)
                 VALUES (NEW.rowid, NEW.path, NEW.description, NEW.desc_kv, NEW.usage, NEW.tags, NEW.content_text);
             END;
             CREATE TRIGGER assets_fts_delete AFTER DELETE ON assets BEGIN
                 INSERT INTO assets_fts(assets_fts, rowid, path, description, desc_kv, usage, tags, content_text)
                 VALUES ('delete', OLD.rowid, OLD.path, OLD.description, OLD.desc_kv, OLD.usage, OLD.tags, OLD.content_text);
             END;
             CREATE TRIGGER assets_fts_update AFTER UPDATE ON assets BEGIN
                 INSERT INTO assets_fts(assets_fts, rowid, path, description, desc_kv, usage, tags, content_text)
                 VALUES ('delete', OLD.rowid, OLD.path, OLD.description, OLD.desc_kv, OLD.usage, OLD.tags, OLD.content_text);
                 INSERT INTO assets_fts(rowid, path, description, desc_kv, usage, tags, content_text)
                 VALUES (NEW.rowid, NEW.path, NEW.description, NEW.desc_kv, NEW.usage, NEW.tags, NEW.content_text);
             END;
             INSERT INTO assets_fts(assets_fts) VALUES ('rebuild');",
        )
        .context("升级历史 assets_fts 虚表至 6 列（含 content_text）失败")?;
        eprintln!("[SQLite][MIGRATE] 已无损升级 assets_fts 至 6 列全文索引 (含 content_text)");
        migrated_any = true;
    }

    let fuzzy_disabled = conn
        .query_row(
            "SELECT value FROM config WHERE key = 'fuzzy_index_enabled'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .map(|v| v.trim().eq_ignore_ascii_case("false"))
        .unwrap_or(false);
    let trigram_cols = list_table_columns(conn, "assets_trigram_fts")?;
    let trigram_has_bloat_cols = !trigram_cols.is_empty()
        && trigram_cols
            .iter()
            .any(|c| c == "content_text" || c == "desc_kv");
    if (!fuzzy_disabled && trigram_cols.is_empty()) || trigram_has_bloat_cols {
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS assets_trigram_fts_insert;
             DROP TRIGGER IF EXISTS assets_trigram_fts_delete;
             DROP TRIGGER IF EXISTS assets_trigram_fts_update;
             DROP TABLE IF EXISTS assets_trigram_fts;
             CREATE VIRTUAL TABLE IF NOT EXISTS assets_trigram_fts USING fts5(
                 path,
                 description,
                 tags,
                 content=assets,
                 content_rowid=rowid,
                 tokenize='trigram'
             );
             CREATE TRIGGER IF NOT EXISTS assets_trigram_fts_insert AFTER INSERT ON assets BEGIN
                 INSERT INTO assets_trigram_fts(rowid, path, description, tags)
                 VALUES (NEW.rowid, NEW.path, NEW.description, NEW.tags);
             END;
             CREATE TRIGGER IF NOT EXISTS assets_trigram_fts_delete AFTER DELETE ON assets BEGIN
                 INSERT INTO assets_trigram_fts(assets_trigram_fts, rowid, path, description, tags)
                 VALUES ('delete', OLD.rowid, OLD.path, OLD.description, OLD.tags);
             END;
             CREATE TRIGGER IF NOT EXISTS assets_trigram_fts_update AFTER UPDATE ON assets BEGIN
                 INSERT INTO assets_trigram_fts(assets_trigram_fts, rowid, path, description, tags)
                 VALUES ('delete', OLD.rowid, OLD.path, OLD.description, OLD.tags);
                 INSERT INTO assets_trigram_fts(rowid, path, description, tags)
                 VALUES (NEW.rowid, NEW.path, NEW.description, NEW.tags);
             END;
             INSERT INTO assets_trigram_fts(assets_trigram_fts) VALUES ('rebuild');",
        )
        .context("创建并重建瘦身版 3 列 assets_trigram_fts 虚表失败")?;
        if trigram_has_bloat_cols {
            eprintln!("[SQLite][MIGRATE] 已将 assets_trigram_fts 从 5 列瘦身为 3 列 (path, description, tags)");
        }
        if !is_fresh_db || trigram_has_bloat_cols {
            migrated_any = true;
        }
    }

    // 4. 校验并自动修复外部内容型 FTS5 虚表与基表行计数失步（防历史库新建 FTS5 后 UPDATE 触发 SQLITE_CORRUPT_VTAB 267）
    let mut fts_pairs: Vec<(&str, &str)> = vec![
        ("memories", "memories_fts"),
        ("assets", "assets_fts"),
        ("skills_catalog", "skills_catalog_fts"),
        ("external_services", "external_services_fts"),
    ];
    let has_trigram_now: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='assets_trigram_fts'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        > 0;
    if has_trigram_now {
        fts_pairs.push(("assets", "assets_trigram_fts"));
    }

    // 3.6. 需求 2：补齐老库缺失的 asset_segments 表与 asset_segments_fts 虚表及触发器
    let seg_cols = list_table_columns(conn, "asset_segments")?;
    let seg_fts_cols = list_table_columns(conn, "asset_segments_fts")?;
    if seg_cols.is_empty() || seg_fts_cols.is_empty() {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS asset_segments (
                 id               TEXT PRIMARY KEY,
                 asset_path       TEXT NOT NULL,
                 segment_index    INTEGER NOT NULL,
                 segment_kind     TEXT NOT NULL,
                 locator          TEXT NOT NULL,
                 title            TEXT,
                 content_text     TEXT NOT NULL DEFAULT '',
                 semantic_summary TEXT NOT NULL DEFAULT '',
                 entities_json    TEXT NOT NULL DEFAULT '[]',
                 modality         TEXT NOT NULL DEFAULT 'text',
                 extraction_tier  TEXT NOT NULL DEFAULT 'L1',
                 content_sha256   TEXT NOT NULL DEFAULT '',
                 embedding        TEXT NOT NULL DEFAULT '[]',
                 updated_at       TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                 UNIQUE(asset_path, segment_index)
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS asset_segments_fts USING fts5(
                 title,
                 content_text,
                 semantic_summary,
                 entities_json,
                 locator,
                 content=asset_segments,
                 content_rowid=rowid,
                 tokenize='unicode61 remove_diacritics 2'
             );
             CREATE TRIGGER IF NOT EXISTS asset_segments_fts_insert AFTER INSERT ON asset_segments BEGIN
                 INSERT INTO asset_segments_fts(rowid, title, content_text, semantic_summary, entities_json, locator)
                 VALUES (NEW.rowid, NEW.title, NEW.content_text, NEW.semantic_summary, NEW.entities_json, NEW.locator);
             END;
             CREATE TRIGGER IF NOT EXISTS asset_segments_fts_delete AFTER DELETE ON asset_segments BEGIN
                 INSERT INTO asset_segments_fts(asset_segments_fts, rowid, title, content_text, semantic_summary, entities_json, locator)
                 VALUES ('delete', OLD.rowid, OLD.title, OLD.content_text, OLD.semantic_summary, OLD.entities_json, OLD.locator);
             END;
             CREATE TRIGGER IF NOT EXISTS asset_segments_fts_update AFTER UPDATE ON asset_segments BEGIN
                 INSERT INTO asset_segments_fts(asset_segments_fts, rowid, title, content_text, semantic_summary, entities_json, locator)
                 VALUES ('delete', OLD.rowid, OLD.title, OLD.content_text, OLD.semantic_summary, OLD.entities_json, OLD.locator);
                 INSERT INTO asset_segments_fts(rowid, title, content_text, semantic_summary, entities_json, locator)
                 VALUES (NEW.rowid, NEW.title, NEW.content_text, NEW.semantic_summary, NEW.entities_json, NEW.locator);
             END;",
        )
        .context("补齐历史库缺失的 asset_segments 与 asset_segments_fts 失败")?;
        if !is_fresh_db {
            eprintln!("[SQLite][MIGRATE] 已自动补齐历史库缺失的 asset_segments 与 asset_segments_fts");
            migrated_any = true;
        }
    }
    fts_pairs.push(("asset_segments", "asset_segments_fts"));

    // 3.7. 需求 5：补齐老库缺失的 agent_artifacts 统一注册表与索引
    let artifact_cols = list_table_columns(conn, "agent_artifacts")?;
    if artifact_cols.is_empty() {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS agent_artifacts (
                 id             TEXT PRIMARY KEY,
                 artifact_kind  TEXT NOT NULL CHECK (artifact_kind IN ('skill', 'mcp', 'script', 'verify_env')),
                 canonical_name TEXT NOT NULL,
                 source_agent   TEXT NOT NULL,
                 location       TEXT NOT NULL,
                 description    TEXT NOT NULL DEFAULT '',
                 content_sha256 TEXT NOT NULL DEFAULT '',
                 listen_port    INTEGER,
                 is_canonical   INTEGER NOT NULL DEFAULT 0,
                 status         TEXT NOT NULL DEFAULT 'active',
                 discovered_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                 updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                 metadata_json  TEXT NOT NULL DEFAULT '{}',
                 UNIQUE(artifact_kind, canonical_name, source_agent, location)
             );
             CREATE INDEX IF NOT EXISTS idx_agent_artifacts_kind_name ON agent_artifacts(artifact_kind, canonical_name);
             CREATE INDEX IF NOT EXISTS idx_agent_artifacts_sha256 ON agent_artifacts(content_sha256);
             CREATE INDEX IF NOT EXISTS idx_agent_artifacts_port ON agent_artifacts(listen_port);",
        )
        .context("补齐历史库缺失的 agent_artifacts 表与索引失败")?;
        if !is_fresh_db {
            eprintln!("[SQLite][MIGRATE] 已自动补齐历史库缺失的 agent_artifacts 统一资产注册表");
            migrated_any = true;
        }
    } else {
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_agent_artifacts_kind_name ON agent_artifacts(artifact_kind, canonical_name);
             CREATE INDEX IF NOT EXISTS idx_agent_artifacts_sha256 ON agent_artifacts(content_sha256);
             CREATE INDEX IF NOT EXISTS idx_agent_artifacts_port ON agent_artifacts(listen_port);",
        )?;
    }
    for (base_table, fts_table) in fts_pairs {
        let base_cnt: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {}", base_table), [], |r| r.get(0))
            .unwrap_or(0);
        let docsize_table = format!("{}_docsize", fts_table);
        let fts_cnt: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {}", docsize_table), [], |r| r.get(0))
            .unwrap_or(-1);
        if base_cnt != fts_cnt && fts_cnt >= 0 {
            let rebuild_sql = format!("INSERT INTO {}({}) VALUES ('rebuild')", fts_table, fts_table);
            conn.execute(&rebuild_sql, []).with_context(|| {
                format!(
                    "重建失步的 FTS5 虚表 {} 失败 (base={}, fts={})",
                    fts_table, base_cnt, fts_cnt
                )
            })?;
            eprintln!(
                "[SQLite][MIGRATE] 已自动重建失步 FTS5 索引 {} (base_rows={}, old_fts_rows={})",
                fts_table, base_cnt, fts_cnt
            );
            migrated_any = true;
        }
    }

    // 5. 登记迁移版本并刷新当前运行版本元数据
    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            2i64,
            "schema reconciler v2: canonical body column rename and missing-column self-heal"
        ],
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            3i64,
            "schema reconciler v3: assets.content_text + 6-col assets_fts + optional assets_trigram_fts"
        ],
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            4i64,
            "schema reconciler v4: atomic coordination locks + exclusive resource unique index"
        ],
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            5i64,
            "schema reconciler v5: canonical kernel event log + action envelope columns"
        ],
    )?;

    let v6_done: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM migrations WHERE version = 6",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if v6_done == 0 {
        // R4 升级即失忆止血：一次性将老库活跃的高价值/人工记忆从 DEFAULT 'low' 升阶至 'medium'，保留 hook:* 在 low 隔离池
        let promoted = conn.execute(
            "UPDATE memories
             SET trust_level = 'medium',
                 confidence = CASE WHEN COALESCE(confidence, 0) < 0.6 THEN 0.6 ELSE confidence END,
                 provenance = CASE
                     WHEN COALESCE(provenance, 'unknown') = 'unknown' THEN 'legacy:backfill_v6'
                     ELSE provenance
                 END
             WHERE status = 'active'
               AND trust_level = 'low'
               AND COALESCE(provenance, 'unknown') NOT LIKE 'hook:%'
               AND (
                   type IN ('decision', 'rule', 'preference', 'architecture', 'fact')
                   OR pinned = 1
                   OR source_agent IN ('user_feedback.md', 'cli', 'session_close', 'sleep_time_compactor')
               )",
            [],
        )?;
        if promoted > 0 {
            eprintln!(
                "[SQLite][MIGRATE] 已将 {} 条历史高价值/人工活跃记忆从 trust_level='low' 升阶至 'medium'",
                promoted
            );
            migrated_any = true;
        }
        conn.execute(
            "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
            params![
                6i64,
                "schema reconciler v6: promote legacy curated memories to medium trust and 3-col trigram FTS"
            ],
        )?;
    }

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_changes_session ON changes(source_session, created_at DESC)",
        [],
    )?;

    // v10: 安全清理 4 张零消费者的退役超图表（仅当表为空时删除，非空历史数据原样保留并告警）
    for retired_tbl in [
        "fact_frames",
        "fact_frame_roles",
        "graph_merge_lineage",
        "graph_neg_cache",
    ] {
        if table_exists(conn, retired_tbl) {
            let row_count: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM \"{}\"", retired_tbl),
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(-1);
            if row_count == 0 {
                conn.execute_batch(&format!("DROP TABLE IF EXISTS \"{}\";", retired_tbl))
                    .with_context(|| format!("清理空退役超图表 {} 失败", retired_tbl))?;
                eprintln!("[SQLite][MIGRATE] v10 已安全移除空退役超图表 {}", retired_tbl);
                migrated_any = true;
            } else if row_count > 0 {
                eprintln!(
                    "[SQLite][MIGRATE][WARN] 保留非空历史超图表 {} ({} 行)",
                    retired_tbl, row_count
                );
            }
        }
    }

    // 升级旧库 audit_events 表的 outcome CHECK 约束以合法支持 write-ahead 'intent' 记录
    let audit_ddl: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'audit_events'",
            [],
            |r| r.get(0),
        )
        .ok();
    if let Some(ddl) = audit_ddl {
        if !ddl.contains("'intent'") {
            // 注意：当前已在 reconcile_sqlite_schema 的外层 BEGIN IMMEDIATE 事务内执行，
            // 禁止嵌套 BEGIN/COMMIT，否则 SQLite 会报错 cannot start a transaction within a transaction。
            conn.execute_batch(
                "ALTER TABLE audit_events RENAME TO audit_events_legacy_p015;
                 CREATE TABLE audit_events (
                     event_id           TEXT PRIMARY KEY,
                     trace_id           TEXT NOT NULL,
                     session_id         TEXT NOT NULL DEFAULT 'system',
                     domain             TEXT NOT NULL CHECK (domain IN ('IN_AGENT', 'OUT_OF_AGENT')),
                     actor_kind         TEXT NOT NULL,
                     actor_id           TEXT NOT NULL DEFAULT 'agent-body',
                     source_channel     TEXT NOT NULL,
                     category           TEXT NOT NULL,
                     action             TEXT NOT NULL,
                     target_type        TEXT NOT NULL DEFAULT 'none',
                     target_id          TEXT NOT NULL DEFAULT '',
                     concurrency_mode   TEXT DEFAULT NULL,
                     outcome            TEXT NOT NULL CHECK (outcome IN ('success', 'warn', 'blocked', 'failed', 'recovered', 'dry_run', 'intent')),
                     before_after_delta TEXT NOT NULL DEFAULT '{}',
                     elapsed_us         INTEGER NOT NULL DEFAULT 0,
                     evidence_sha256    TEXT NOT NULL,
                     created_at         TEXT NOT NULL
                 );
                 INSERT INTO audit_events (
                     event_id, trace_id, session_id, domain, actor_kind, actor_id,
                     source_channel, category, action, target_type, target_id,
                     concurrency_mode, outcome, before_after_delta, elapsed_us,
                     evidence_sha256, created_at
                 )
                 SELECT
                     event_id, trace_id, session_id, domain, actor_kind, actor_id,
                     source_channel, category, action, target_type, target_id,
                     concurrency_mode, outcome, before_after_delta, elapsed_us,
                     evidence_sha256, created_at
                 FROM audit_events_legacy_p015;
                 DROP TABLE audit_events_legacy_p015;
                 CREATE INDEX IF NOT EXISTS idx_audit_domain_time ON audit_events(domain, created_at DESC);
                 CREATE INDEX IF NOT EXISTS idx_audit_trace ON audit_events(trace_id);
                 CREATE INDEX IF NOT EXISTS idx_audit_actor_cat ON audit_events(actor_kind, category, created_at DESC);
                 CREATE INDEX IF NOT EXISTS idx_audit_target ON audit_events(target_id, created_at DESC);
                 CREATE INDEX IF NOT EXISTS idx_audit_created_at ON audit_events(created_at DESC);",
            )
            .context("无损升级 audit_events outcome CHECK 约束以支持 intent 失败")?;
            eprintln!("[SQLite][MIGRATE] 已无损升级 audit_events 表 outcome CHECK 约束以支持 intent");
            migrated_any = true;
        }
    }

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            7i64,
            "schema reconciler v7: bitemporal N-ary fact_frames, roles, merge lineage & neg cache"
        ],
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            8i64,
            "schema reconciler v8: asset_segments + asset_segments_fts content-level semantic slices"
        ],
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            9i64,
            "schema reconciler v9: agent_artifacts multi-agent artifact registry and collision governance"
        ],
    )?;

    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_assets_path;
         DROP INDEX IF EXISTS idx_asset_segments_path;",
    )
    .context("清理与 UNIQUE 约束重复的冗余索引失败")?;

    conn.execute(
        "INSERT OR IGNORE INTO migrations(version, description) VALUES (?1, ?2)",
        params![
            10i64,
            "schema reconciler v10: safely drop empty retired hypergraph tables (fact_frames/roles/merge_lineage/neg_cache)"
        ],
    )?;

    conn.execute(
        "INSERT INTO config(key, value, updated_at)
         VALUES ('body_version', ?1, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at",
        params![env!("CARGO_PKG_VERSION")],
    )?;

    if !is_fresh_db && migrated_any {
        eprintln!("[SQLite][MIGRATE] 历史数据库 Schema 自动自愈完成，所有历史记录已无损保留");
    }
    Ok(())
}
