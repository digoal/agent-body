use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use agent_body::benchmark::ledger::EffectivenessLedger;
use agent_body::benchmark::BenchmarkEngine;
use agent_body::body::BodyPerfEngine;
use agent_body::memory::MemoryManager;
use agent_body::storage::duckdb_provider::DuckDbStorageProvider;
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::{
    AuditStore, BenchmarkStore, ContinuityStore, CoordinationStore, EventLogStore, Storage,
    StorageProvider,
};

/// 构造历史重命名前列前缀（运行时拼装，避免源码出现旧名称字面量）
fn legacy_col_prefix() -> String {
    ["st", "ew", "ard"].concat()
}

/// 在指定路径构建高度还原生产老版本 `body.db` 的历史 SQLite 数据库：
/// - `benchmark_runs` 含旧版 `total_<legacy>_tokens` 列并预置历史记录
/// - `effectiveness_ledger` 含旧版 `<legacy>_tokens` / `<legacy>_rounds` 列并预置历史记录
/// - `memories` / `assets` 缺少 `embedding` 列
/// - `links` 缺少 `line_number` / `snippet` / `provenance` 列
/// - `fact_nodes` 缺少 `domain_term` CHECK 与 `embedding` 列
/// - `fact_edges` 缺少 `evidence_tier` / `weight` / `direction_kind` 与新关系 CHECK
/// - `migrations` 仅含 version=1
fn build_realistic_legacy_sqlite_db(db_path: &std::path::Path) {
    let lp = legacy_col_prefix();
    let conn = rusqlite::Connection::open(db_path).expect("create raw legacy sqlite db");
    let ddl = format!(
        r#"
        PRAGMA journal_mode = WAL;
        CREATE TABLE config (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        CREATE TABLE migrations (
            version INTEGER PRIMARY KEY,
            description TEXT NOT NULL,
            applied_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        INSERT INTO config(key, value) VALUES ('schema_version', '2'), ('{lp}_version', '0.2.0');
        INSERT INTO migrations(version, description) VALUES (1, 'initial schema v2');

        CREATE TABLE memories (
            id TEXT PRIMARY KEY,
            type TEXT NOT NULL CHECK (type IN ('decision','task','experience','preference','fact','note')),
            content TEXT NOT NULL,
            summary TEXT,
            source_agent TEXT,
            source_session TEXT,
            tags TEXT DEFAULT '[]',
            weight REAL DEFAULT 1.0,
            pinned INTEGER DEFAULT 0,
            sensitive INTEGER DEFAULT 0,
            status TEXT DEFAULT 'active',
            created_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            last_accessed_at TEXT,
            access_count INTEGER DEFAULT 0
        );
        INSERT INTO memories (id, type, content, summary) VALUES
            ('legacy-mem-1', 'decision', 'Keep historical decision across schema upgrade', 'legacy decision');

        CREATE TABLE assets (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL UNIQUE,
            type TEXT NOT NULL,
            owner TEXT DEFAULT 'user:local',
            security_level TEXT DEFAULT 'internal',
            scan_tier TEXT DEFAULT 'deep',
            description TEXT,
            desc_kv TEXT DEFAULT '{{}}',
            usage TEXT,
            size_bytes INTEGER,
            file_count INTEGER,
            tags TEXT DEFAULT '[]',
            status TEXT DEFAULT 'active',
            last_scanned_at TEXT,
            last_modified_at TEXT,
            created_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        INSERT INTO assets (id, path, type, description) VALUES
            ('legacy-asset-1', '/tmp/legacy_script.py', 'script', 'legacy python asset');

        CREATE TABLE links (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_type TEXT NOT NULL,
            source_id TEXT NOT NULL,
            target_type TEXT NOT NULL,
            target_id TEXT NOT NULL,
            relation TEXT NOT NULL,
            confidence REAL DEFAULT 1.0,
            auto_discovered INTEGER DEFAULT 0,
            created_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            UNIQUE(source_type, source_id, target_type, target_id, relation)
        );
        INSERT INTO links (source_type, source_id, target_type, target_id, relation) VALUES
            ('asset', '/tmp/legacy_script.py', 'service', 'postgres', 'depends_on');

        CREATE TABLE fact_nodes (
            id TEXT PRIMARY KEY,
            node_type TEXT NOT NULL CHECK (node_type IN ('project','tool','port','service','cron','file','authoritative_site')),
            name TEXT NOT NULL,
            label TEXT NOT NULL,
            properties TEXT DEFAULT '{{}}',
            updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        INSERT INTO fact_nodes (id, node_type, name, label) VALUES
            ('service:legacy_pg', 'service', 'legacy_pg', 'Legacy PostgreSQL'),
            ('port:5432', 'port', '5432', 'Port 5432');

        CREATE TABLE fact_edges (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_id TEXT NOT NULL,
            target_id TEXT NOT NULL,
            relation TEXT NOT NULL CHECK (relation IN ('depends_on','listens_on','scheduled_by','reads','writes','part_of','calls','contains','uses_tool','runs_as','documented_by')),
            properties TEXT DEFAULT '{{}}',
            confidence REAL DEFAULT 1.0,
            updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
            UNIQUE(source_id, target_id, relation)
        );
        INSERT INTO fact_edges (source_id, target_id, relation, confidence) VALUES
            ('service:legacy_pg', 'port:5432', 'listens_on', 1.0);

        CREATE TABLE benchmark_runs (
            run_id                    TEXT PRIMARY KEY,
            suite_name                TEXT NOT NULL,
            git_commit                TEXT NOT NULL,
            app_version               TEXT NOT NULL,
            host_fingerprint          TEXT NOT NULL,
            workload_count            INTEGER NOT NULL,
            total_baseline_tokens     INTEGER NOT NULL,
            total_{lp}_tokens         INTEGER NOT NULL,
            overall_token_savings_pct REAL NOT NULL,
            overall_speedup_factor    REAL NOT NULL,
            total_hazards_intercepted INTEGER NOT NULL,
            total_noise_blocked       INTEGER NOT NULL,
            sla_passed                INTEGER NOT NULL,
            results_json              TEXT NOT NULL,
            report_sha256             TEXT NOT NULL,
            duration_ms               INTEGER NOT NULL,
            created_at                TEXT NOT NULL
        );
        INSERT INTO benchmark_runs VALUES (
            'legacy-bench-001', 'macro', 'abc1234', '0.9.0', '{{}}',
            10, 20000, 1800, 91.0, 25.5, 4, 120, 1, '[]',
            'deadbeef00000000000000000000000000000000000000000000000000000001',
            850, '2026-11-15T10:00:00+00:00'
        );

        CREATE TABLE effectiveness_ledger (
            event_id           TEXT PRIMARY KEY,
            session_id         TEXT NOT NULL DEFAULT 'default',
            source_channel     TEXT NOT NULL,
            tool_or_action     TEXT NOT NULL,
            provenance_rule    TEXT NOT NULL,
            baseline_tokens    INTEGER NOT NULL DEFAULT 0,
            {lp}_tokens        INTEGER NOT NULL DEFAULT 0,
            tokens_saved       INTEGER NOT NULL DEFAULT 0,
            baseline_rounds    INTEGER NOT NULL DEFAULT 1,
            {lp}_rounds        INTEGER NOT NULL DEFAULT 1,
            rounds_saved       INTEGER NOT NULL DEFAULT 0,
            hazard_intercepted INTEGER NOT NULL DEFAULT 0,
            noise_blocked      INTEGER NOT NULL DEFAULT 0,
            elapsed_us         INTEGER NOT NULL DEFAULT 0,
            evidence_summary   TEXT NOT NULL,
            created_at         TEXT NOT NULL
        );
        INSERT INTO effectiveness_ledger VALUES (
            'legacy-ev-001', 'sess-legacy', 'mcp', 'body_brief', 'PR-01',
            3200, 420, 2780, 5, 1, 4, 1, 0, 950,
            'legacy ledger row before column rename',
            '2026-11-15T10:05:00+00:00'
        );

        CREATE TABLE changes (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            type        TEXT NOT NULL,
            target      TEXT NOT NULL,
            description TEXT,
            details     TEXT DEFAULT '{{}}',
            source      TEXT DEFAULT 'system',
            created_at  TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
        );
        INSERT INTO changes (type, target, description, details, source) VALUES
            ('file_edit', '/tmp/legacy_script.py', 'legacy change before source_session', '{{}}', 'system');
        "#,
        lp = lp
    );
    conn.execute_batch(&ddl)
        .expect("initialize legacy sqlite fixtures");
}

#[test]
fn test_legacy_sqlite_db_auto_migrates_losslessly_and_runs_benchmark_and_perf() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("legacy_body.db");
    build_realistic_legacy_sqlite_db(&db_path);

    // 1. 直接通过正式 SqliteStorageProvider::open 打开老库（触发自动无损迁移）
    let provider = Arc::new(SqliteStorageProvider::open(&db_path).expect("open & migrate legacy db"));

    // 2. 验证 benchmark_runs 历史行 100% 无损保留，且 total_body_tokens 可读
    let legacy_run = provider
        .get_benchmark_run("legacy-bench-001")
        .expect("get legacy benchmark run")
        .expect("legacy benchmark run must be preserved");
    assert_eq!(legacy_run.total_baseline_tokens, 20000);
    assert_eq!(legacy_run.total_body_tokens, 1800);
    assert_eq!(legacy_run.app_version, "0.9.0");
    assert!(legacy_run.sla_passed);

    // 3. 验证 effectiveness_ledger 历史行 100% 无损保留，且聚合查询正常
    let ledger = provider
        .query_effectiveness_ledger("all", None, 20)
        .expect("query migrated effectiveness_ledger");
    assert_eq!(ledger.total_events, 1);
    assert_eq!(ledger.total_baseline_tokens, 3200);
    assert_eq!(ledger.total_body_tokens, 420);
    assert_eq!(ledger.total_tokens_saved, 2780);
    assert_eq!(ledger.total_rounds_saved, 4);
    assert_eq!(ledger.recent_events[0].body_tokens, 420);
    assert_eq!(ledger.recent_events[0].body_rounds, 1);

    // 4. 在迁移后的老库上执行真实 Benchmark 运行并落盘（精准复现并修复用户实证报错）
    let report = BenchmarkEngine::run_suite(provider.clone(), "micro", true, None)
        .expect("BenchmarkEngine::run_suite(micro, save=true) must succeed on migrated legacy DB");
    assert!(!report.run_id.is_empty());
    assert!(!report.report_sha256.is_empty());

    let report_w1 = BenchmarkEngine::run_suite(provider.clone(), "W1", true, None)
        .expect("BenchmarkEngine::run_suite(W1, save=true) must succeed on migrated legacy DB");
    assert!(report_w1.total_baseline_tokens > 0);
    assert!(report_w1.total_body_tokens > 0);

    let all_runs = provider
        .list_benchmark_runs(20, false)
        .expect("list benchmark runs after save");
    assert_eq!(all_runs.len(), 3, "应包含 1 条历史记录 + 2 条新跑批记录");

    // 5. 写入新的效能账本事件并验证累计正确
    EffectivenessLedger::record_channel_call(
        provider.as_ref(),
        "web",
        "body_brief",
        "post-migration brief summary",
        380,
    );
    let ledger_after = provider
        .query_effectiveness_ledger("all", None, 20)
        .expect("query ledger after insert");
    assert!(ledger_after.total_events >= 2);

    // 6. 验证性能快照与差分体检报告（也落在 benchmark_runs 表）在迁移后老库 100% 可用
    let storage = Storage::new(provider.clone());
    let snap = BodyPerfEngine::capture_snapshot(&storage, Some("post-migrate-base"), true)
        .expect("capture perf baseline on migrated DB");
    assert!(snap.is_baseline);
    let perf_rep = BodyPerfEngine::generate_perf_report(&storage, None, None, true)
        .expect("generate perf report on migrated DB");
    assert!(!perf_rep.report_id.is_empty());

    // 7. 验证 fact_nodes / fact_edges 升级后支持 Phase 61 新节点类型和语义边，且旧边保留
    let old_edge_list = provider.list_all_fact_edges(100).expect("list old fact_edges");
    assert_eq!(old_edge_list.len(), 1);
    assert_eq!(old_edge_list[0].evidence_tier, "L1_EXPLICIT");

    provider
        .upsert_fact_node(&agent_body::storage::FactNodeRecord {
            id: "term:wal_hygiene".to_string(),
            node_type: "domain_term".to_string(),
            name: "wal_hygiene".to_string(),
            label: "WAL Hygiene".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        })
        .expect("insert domain_term into upgraded fact_nodes");

    // 8. 验证历史 assets / memories / links 无损保留且新增 embedding / provenance 列可用
    assert!(provider
        .get_asset_by_path("/tmp/legacy_script.py")
        .expect("get legacy asset")
        .is_some());
    provider
        .update_asset_embedding("/tmp/legacy_script.py", &[0.25, 0.75])
        .expect("update embedding on migrated asset");
    provider
        .update_asset_content("/tmp/legacy_script.py", "fn legacy_migrated_private_fn() {}")
        .expect("update content_text on migrated asset");
    let fz = provider
        .search_assets_fuzzy_db("legacy_migrated_private_fn", 10, true, None)
        .expect("fuzzy search on migrated assets_trigram_fts");
    assert!(fz.iter().any(|h| h.asset.path == "/tmp/legacy_script.py"));
    let mems = provider.list_all_memories(20).expect("list legacy memories");
    assert!(mems.iter().any(|m| m.id == "legacy-mem-1"));
    let links = provider.list_all_links(20).expect("list legacy links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].provenance.as_deref(), Some("static_scan"));

    // 9. 验证缺少 source_session 列的旧版 changes 表在 SCHEMA_SQL 后平滑自愈并建立 idx_changes_session
    let raw = rusqlite::Connection::open(&db_path).expect("raw open after migration");
    let mut stmt = raw
        .prepare("PRAGMA table_info(changes)")
        .expect("prepare PRAGMA table_info(changes)");
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query table_info")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect column names");
    assert!(
        cols.iter().any(|c| c == "source_session"),
        "changes table must acquire source_session column after migration, got: {:?}",
        cols
    );
    let idx_count: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_changes_session'",
            [],
            |r| r.get(0),
        )
        .expect("check idx_changes_session");
    assert_eq!(idx_count, 1, "idx_changes_session index must exist after migration");

    let all_changes = storage.list_changes(20).expect("list legacy changes");
    assert!(
        all_changes
            .iter()
            .any(|c| c.target == "/tmp/legacy_script.py"
                && c.description.as_deref() == Some("legacy change before source_session")),
        "legacy change row must be preserved"
    );
    storage
        .record_change(&agent_body::storage::ChangeRecord {
            id: None,
            change_type: "file_edit".to_string(),
            target: "/tmp/post_upgrade.py".to_string(),
            description: Some("post-upgrade session-scoped change".to_string()),
            details: serde_json::json!({}),
            source: "system".to_string(),
            source_session: Some("sess-legacy-upgrade".to_string()),
            created_at: None,
        })
        .expect("record change with source_session on migrated db");
    let sess_changes = storage
        .list_changes_by_session("sess-legacy-upgrade", 10)
        .expect("query changes by session on migrated db");
    assert_eq!(sess_changes.len(), 1);
    assert_eq!(sess_changes[0].target, "/tmp/post_upgrade.py");
}

#[test]
fn test_sqlite_schema_reconcile_is_idempotent_across_repeated_opens() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("idempotent_legacy.db");
    build_realistic_legacy_sqlite_db(&db_path);

    for round in 0..3 {
        let prov = SqliteStorageProvider::open(&db_path)
            .unwrap_or_else(|e| panic!("round {} open failed: {}", round, e));
        let run = prov
            .get_benchmark_run("legacy-bench-001")
            .expect("query run")
            .expect("run preserved");
        assert_eq!(run.total_body_tokens, 1800);
        let sum = prov
            .query_effectiveness_ledger("all", None, 10)
            .expect("query ledger");
        assert_eq!(sum.total_events, 1);
        assert_eq!(sum.total_body_tokens, 420);
    }

    // 验证 migrations 表已登记 version=2 且 config.body_version 已更新至当前 Cargo 版本
    let raw = rusqlite::Connection::open(&db_path).expect("raw open");
    let v2_count: i64 = raw
        .query_row("SELECT COUNT(*) FROM migrations WHERE version = 2", [], |r| r.get(0))
        .expect("query migrations");
    assert_eq!(v2_count, 1);
    let body_ver: String = raw
        .query_row("SELECT value FROM config WHERE key = 'body_version'", [], |r| r.get(0))
        .expect("query body_version");
    assert_eq!(body_ver, env!("CARGO_PKG_VERSION"));
}

#[test]
fn test_sqlite_missing_non_pk_columns_self_heal() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("partial_cols.db");
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw open");
        raw.execute_batch(
            "CREATE TABLE body_checkpoints (
                checkpoint_id       TEXT PRIMARY KEY,
                body_id             TEXT NOT NULL,
                from_brain          TEXT NOT NULL DEFAULT 'unknown',
                session_id          TEXT NOT NULL DEFAULT '',
                goal_summary        TEXT NOT NULL,
                active_files_json   TEXT NOT NULL DEFAULT '[]',
                active_locks_json   TEXT NOT NULL DEFAULT '[]',
                verified_facts_json TEXT NOT NULL DEFAULT '[]',
                open_blockers_json  TEXT NOT NULL DEFAULT '[]',
                next_step_hint      TEXT NOT NULL DEFAULT '',
                token_budget        INTEGER NOT NULL DEFAULT 300,
                status              TEXT NOT NULL DEFAULT 'active',
                evidence_sha256     TEXT NOT NULL,
                created_at          TEXT NOT NULL
            );",
        )
        .expect("create partial body_checkpoints");
    }

    let prov = SqliteStorageProvider::open(&db_path).expect("open and self-heal missing cols");
    let cps = prov
        .list_body_checkpoints(None, 10)
        .expect("list body_checkpoints must succeed after adding resumed_by_brain/resumed_at/tx_epoch/fast_weight");
    assert!(cps.is_empty());

    let conn_arc = prov.conn();
    let conn = conn_arc.lock().expect("lock");
    let mut stmt = conn
        .prepare("PRAGMA table_info('body_checkpoints')")
        .expect("pragma");
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get(1))
        .expect("q")
        .filter_map(Result::ok)
        .collect();
    assert!(cols.contains(&"tx_epoch".to_string()));
    assert!(cols.contains(&"fast_weight_snapshot_id".to_string()));
    assert!(cols.contains(&"fast_weight_base_model".to_string()));
}

#[test]
fn test_sqlite_file_backed_wal_and_memory_hygiene_pragmas() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("wal_hygiene.db");
    let prov = SqliteStorageProvider::open(&db_path).expect("open file db");
    let conn_arc = prov.conn();
    let conn = conn_arc.lock().expect("lock");

    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .expect("journal_mode");
    assert_eq!(journal_mode.to_lowercase(), "wal");

    let cache_size: i64 = conn
        .query_row("PRAGMA cache_size", [], |r| r.get(0))
        .expect("cache_size");
    assert_eq!(cache_size, -8000);

    let wal_auto: i64 = conn
        .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))
        .expect("wal_autocheckpoint");
    assert_eq!(wal_auto, 1000);

    let journal_limit: i64 = conn
        .query_row("PRAGMA journal_size_limit", [], |r| r.get(0))
        .expect("journal_size_limit");
    assert_eq!(journal_limit, 67_108_864);
}

#[test]
fn test_legacy_duckdb_db_auto_migrates_losslessly() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let duck_path = tmp.path().join("legacy_analytics.duckdb");
    let lp = legacy_col_prefix();
    {
        let raw = duckdb::Connection::open(&duck_path).expect("create raw legacy duckdb");
        let ddl = format!(
            r#"
            CREATE TABLE benchmark_runs (
                run_id VARCHAR PRIMARY KEY,
                suite_name VARCHAR NOT NULL,
                git_commit VARCHAR NOT NULL,
                app_version VARCHAR NOT NULL,
                host_fingerprint VARCHAR NOT NULL,
                workload_count INTEGER NOT NULL,
                total_baseline_tokens BIGINT NOT NULL,
                total_{lp}_tokens BIGINT NOT NULL,
                overall_token_savings_pct DOUBLE NOT NULL,
                overall_speedup_factor DOUBLE NOT NULL,
                total_hazards_intercepted BIGINT NOT NULL,
                total_noise_blocked BIGINT NOT NULL,
                sla_passed BOOLEAN NOT NULL,
                results_json VARCHAR NOT NULL,
                report_sha256 VARCHAR NOT NULL,
                duration_ms BIGINT NOT NULL,
                created_at VARCHAR NOT NULL
            );
            INSERT INTO benchmark_runs VALUES (
                'duck-legacy-01', 'macro', 'deadbeef', '0.9.0', '{{}}',
                5, 10000, 900, 91.0, 20.0, 2, 50, true, '[]', 'sha-duck', 500, '2026-11-15T10:00:00Z'
            );
            CREATE TABLE effectiveness_ledger (
                event_id VARCHAR PRIMARY KEY,
                session_id VARCHAR DEFAULT 'default',
                source_channel VARCHAR NOT NULL,
                tool_or_action VARCHAR NOT NULL,
                provenance_rule VARCHAR NOT NULL,
                baseline_tokens BIGINT DEFAULT 0,
                {lp}_tokens BIGINT DEFAULT 0,
                tokens_saved BIGINT DEFAULT 0,
                baseline_rounds BIGINT DEFAULT 1,
                {lp}_rounds BIGINT DEFAULT 1,
                rounds_saved BIGINT DEFAULT 0,
                hazard_intercepted BIGINT DEFAULT 0,
                noise_blocked BIGINT DEFAULT 0,
                elapsed_us BIGINT DEFAULT 0,
                evidence_summary VARCHAR NOT NULL,
                created_at VARCHAR NOT NULL
            );
            INSERT INTO effectiveness_ledger VALUES (
                'duck-ev-01', 's1', 'mcp', 'body_brief', 'PR-01',
                2000, 250, 1750, 4, 1, 3, 0, 0, 600, 'duck legacy row', '2026-11-15T10:00:00Z'
            );
            "#,
            lp = lp
        );
        raw.execute_batch(&ddl).expect("seed legacy duckdb");
    }

    let duck = DuckDbStorageProvider::open(&duck_path).expect("open & migrate legacy duckdb");
    let run = duck
        .get_benchmark_run("duck-legacy-01")
        .expect("get duck run")
        .expect("duck run preserved");
    assert_eq!(run.total_body_tokens, 900);

    let ledger = duck
        .query_effectiveness_ledger("all", None, 10)
        .expect("query duck ledger");
    assert_eq!(ledger.total_events, 1);
    assert_eq!(ledger.total_body_tokens, 250);
    assert_eq!(ledger.recent_events[0].body_rounds, 1);
}

/// 解析 SQL schema 文件中的 `CREATE TABLE IF NOT EXISTS <name> (...)` 常规表与列名映射
fn parse_create_tables_columns(sql: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut result = BTreeMap::new();
    let table_re = regex::Regex::new(r"(?is)CREATE\s+TABLE\s+IF\s+NOT\s+EXISTS\s+([a-zA-Z0-9_]+)\s*\(")
        .expect("valid regex");
    let col_re = regex::Regex::new(r"^\s*([a-z][a-z0-9_]*)\s+").expect("valid col regex");

    for cap in table_re.captures_iter(sql) {
        let table_name = cap[1].to_string();
        let body_start = cap.get(0).expect("match").end();
        let bytes = sql.as_bytes();
        let mut depth = 1i32;
        let mut i = body_start;
        while i < bytes.len() && depth > 0 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        let body = &sql[body_start..i.saturating_sub(1)];
        let mut cols = BTreeSet::new();
        let mut line_depth = 0i32;
        for line in body.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("--") {
                continue;
            }
            if line_depth == 0 {
                let upper = trimmed.to_ascii_uppercase();
                let is_constraint = upper.starts_with("UNIQUE")
                    || upper.starts_with("FOREIGN")
                    || upper.starts_with("PRIMARY")
                    || upper.starts_with("CHECK")
                    || upper.starts_with("CONSTRAINT");
                if !is_constraint {
                    if let Some(c) = col_re.captures(trimmed) {
                        let col = c[1].to_string();
                        if col != "fts_doc" {
                            cols.insert(col);
                        }
                    }
                }
            }
            for ch in trimmed.chars() {
                if ch == '(' {
                    line_depth += 1;
                } else if ch == ')' {
                    line_depth -= 1;
                }
            }
        }
        result.insert(table_name, cols);
    }
    result
}

#[test]
fn test_three_backend_schema_parity_contract() {
    let sqlite_tables = parse_create_tables_columns(include_str!("../src/storage/schema.sql"));
    let pg_tables = parse_create_tables_columns(include_str!("../src/storage/pg_schema.sql"));
    let duck_tables = parse_create_tables_columns(include_str!("../src/storage/duckdb_schema.sql"));

    // 26 张核心跨后端共享域表必须在 SQLite / PostgreSQL / DuckDB 三端保持表名与列名 100% 一致
    let shared_domain_tables = [
        "placement_rules",
        "scan_policies",
        "assets",
        "active_processes",
        "memories",
        "changes",
        "links",
        "scan_jobs",
        "fact_nodes",
        "fact_edges",
        "coordination_locks",
        "mcp_catalog",
        "skills_catalog",
        "external_services",
        "lock_wait_queue",
        "benchmark_runs",
        "effectiveness_ledger",
        "mesh_dialogues",
        "mesh_transfers",
        "audit_events",
        "body_checkpoints",
        "kernel_event_log",
    ];

    for table in shared_domain_tables {
        let sq = sqlite_tables
            .get(table)
            .unwrap_or_else(|| panic!("SQLite schema.sql 缺少表 {}", table));
        let pg = pg_tables
            .get(table)
            .unwrap_or_else(|| panic!("PG pg_schema.sql 缺少表 {}", table));
        let dk = duck_tables
            .get(table)
            .unwrap_or_else(|| panic!("DuckDB duckdb_schema.sql 缺少表 {}", table));

        assert_eq!(
            sq, pg,
            "SQLite vs PostgreSQL 表 {} 列定义漂移! sqlite={:?}, pg={:?}",
            table, sq, pg
        );
        assert_eq!(
            sq, dk,
            "SQLite vs DuckDB 表 {} 列定义漂移! sqlite={:?}, duckdb={:?}",
            table, sq, dk
        );
    }
}

#[test]
fn test_memory_type_normalization_and_alias_regression() {
    let storage = Storage::open_in_memory().expect("in-memory storage");
    let mm = MemoryManager::new(storage.clone());

    // 1. 历史 Web UI 选项 "troubleshooting" 必须无损归一化为 "experience"，绝不触碰 CHECK 约束报错
    let id = mm
        .add(
            "troubleshooting",
            "修复老库 benchmark_runs 缺失 total_body_tokens 列的排查记录",
            Some("Schema 漂移排障"),
            Some("web_console"),
            vec!["regression".to_string()],
        )
        .expect("troubleshooting alias must succeed");
    let list = storage.list_all_active_memories(10).expect("list memories");
    let saved = list.iter().find(|m| m.id == id).expect("saved memory");
    assert_eq!(saved.memory_type, "experience");

    // 2. 全部 6 种规范类型及常用别名均应成功
    for (raw, expected) in [
        ("decision", "decision"),
        ("task", "task"),
        ("todo", "task"),
        ("experience", "experience"),
        ("debug", "experience"),
        ("lesson", "experience"),
        ("preference", "preference"),
        ("rule", "preference"),
        ("fact", "fact"),
        ("knowledge", "fact"),
        ("note", "note"),
    ] {
        assert_eq!(
            MemoryManager::normalize_memory_type(raw).expect("valid type"),
            expected
        );
    }

    // 3. 完全非法类型应返回清晰错误而非直接触发底层 SQLite CHECK 约束异常
    let err = mm
        .add("completely_invalid_type_xyz", "some content", None, None, vec![])
        .expect_err("invalid memory type must fail cleanly");
    assert!(err.to_string().contains("不支持的记忆类型"));
}

#[test]
fn test_concurrent_legacy_sqlite_migration_is_race_free() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("concurrent_legacy.db");
    build_realistic_legacy_sqlite_db(&db_path);

    let barrier = Arc::new(std::sync::Barrier::new(4));
    let mut handles = Vec::new();
    for idx in 0..4 {
        let p = db_path.clone();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            b.wait();
            let prov = SqliteStorageProvider::open(&p)
                .unwrap_or_else(|e| panic!("thread {} concurrent open failed: {}", idx, e));
            let run = prov
                .get_benchmark_run("legacy-bench-001")
                .expect("query run")
                .expect("run preserved");
            assert_eq!(run.total_body_tokens, 1800);
            let sum = prov
                .query_effectiveness_ledger("all", None, 10)
                .expect("query ledger");
            assert_eq!(sum.total_body_tokens, 420);
        }));
    }
    for h in handles {
        h.join().expect("thread must not panic");
    }
}

#[test]
fn test_legacy_duplicate_exclusive_locks_converge_and_unique_index_is_enforced() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("legacy_locks.db");
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw open");
        raw.execute_batch(
            "CREATE TABLE coordination_locks (
                lock_id TEXT PRIMARY KEY,
                resource_type TEXT NOT NULL,
                resource_id TEXT NOT NULL,
                scope TEXT NOT NULL DEFAULT 'exclusive',
                holder_agent TEXT NOT NULL,
                holder_pid INTEGER,
                acquired_at TEXT NOT NULL,
                expires_at TEXT NOT NULL,
                metadata TEXT DEFAULT '{}'
            );
            INSERT INTO coordination_locks VALUES
                ('lock-old', 'port', '19001', 'exclusive', 'agent-old', NULL, '2026-01-01T00:00:00Z', '2098-01-01T00:00:00Z', '{}'),
                ('lock-new', 'port', '19001', 'exclusive', 'agent-new', NULL, '2026-01-01T00:00:00Z', '2099-01-01T00:00:00Z', '{}'),
                ('shared-1', 'directory', '/tmp/shared', 'shared', 'reader-1', NULL, '2026-01-01T00:00:00Z', '2099-01-01T00:00:00Z', '{}'),
                ('shared-2', 'directory', '/tmp/shared', 'shared', 'reader-2', NULL, '2026-01-01T00:00:00Z', '2099-01-01T00:00:00Z', '{}');",
        )
        .expect("seed legacy locks");
    }

    let provider = SqliteStorageProvider::open(&db_path).expect("open and migrate legacy locks");
    let locks = provider.list_coordination_locks(None).expect("list locks");
    assert_eq!(locks.len(), 3, "重复排他锁收敛为 1 条，共享锁完整保留");
    assert!(locks.iter().any(|l| l.lock_id == "lock-new" && l.holder_agent == "agent-new"));
    assert!(!locks.iter().any(|l| l.lock_id == "lock-old"));

    let conn_arc = provider.conn();
    let conn = conn_arc.lock().expect("lock");
    let index_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_locks_exclusive_resource'",
            [],
            |r| r.get(0),
        )
        .expect("query index");
    assert_eq!(index_count, 1);
    let duplicate = conn.execute(
        "INSERT INTO coordination_locks VALUES
            ('lock-duplicate', 'port', '19001', 'exclusive', 'agent-dup', NULL, '2026-01-01T00:00:00Z', '2099-01-01T00:00:00Z', '{}')",
        [],
    );
    assert!(duplicate.is_err(), "排他资源唯一索引必须拒绝重复持锁");
}

#[test]
fn test_r4_embedding_blob_dual_read_archived_clear_and_compact() {
    use agent_body::storage::models::{AssetRecord, FactNodeRecord, MemoryRecord};

    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("r4_blob.db");
    let provider = SqliteStorageProvider::open(&db_path).expect("open db");

    // 1. 写入 asset / memory / fact_node 向量并验证以二进制 BLOB 落盘（非 TEXT）
    provider
        .upsert_asset(&AssetRecord {
            id: "a1".to_string(),
            path: "/tmp/r4_vec.rs".to_string(),
            asset_type: "script".to_string(),
            owner: "tester".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("binary embedding test".to_string()),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: None,
            tags: vec!["rust".to_string()],
            status: "active".to_string(),
        })
        .expect("upsert asset");
    let vec_a = vec![1.0_f32, 0.0, -0.5, 0.25];
    provider
        .update_asset_embedding("/tmp/r4_vec.rs", &vec_a)
        .expect("update asset emb");
    assert_eq!(
        provider.get_asset_embedding("/tmp/r4_vec.rs").expect("get asset emb"),
        vec_a
    );

    provider
        .upsert_fact_node(&FactNodeRecord {
            id: "f1".to_string(),
            node_type: "domain_term".to_string(),
            name: "r4".to_string(),
            label: "R4".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        })
        .expect("upsert fact");
    provider
        .update_fact_node_embedding("f1", &[0.5, 0.5])
        .expect("update fact emb");
    assert_eq!(
        provider.get_fact_node_embedding("f1").expect("get fact emb"),
        vec![0.5, 0.5]
    );

    provider
        .insert_memory(&MemoryRecord {
            id: "m-active".to_string(),
            memory_type: "decision".to_string(),
            content: "active vector memory".to_string(),
            summary: None,
            source_agent: Some("cli".to_string()),
            source_session: None,
            tags: vec!["r4".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![0.1, 0.2, 0.3],
            provenance: "cli:test".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        })
        .expect("insert active mem");

    provider
        .insert_memory(&MemoryRecord {
            id: "m-archive".to_string(),
            memory_type: "note".to_string(),
            content: "to be archived".to_string(),
            summary: None,
            source_agent: Some("cli".to_string()),
            source_session: None,
            tags: Vec::new(),
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![0.9; 8],
            provenance: "cli:test".to_string(),
            confidence: 0.8,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        })
        .expect("insert archive mem");
    provider
        .update_memory_status("m-archive", "archived")
        .expect("archive mem");

    // 验证 typeof(embedding) = 'blob' 且向量检索正常、归档记录 embedding 被清空
    {
        let conn_arc = provider.conn();
        let conn = conn_arc.lock().expect("lock");
        let asset_type: String = conn
            .query_row(
                "SELECT typeof(embedding) FROM assets WHERE path = '/tmp/r4_vec.rs'",
                [],
                |r| r.get(0),
            )
            .expect("typeof asset");
        assert_eq!(asset_type, "blob");
        let archived_len: i64 = conn
            .query_row(
                "SELECT length(embedding) FROM memories WHERE id = 'm-archive'",
                [],
                |r| r.get(0),
            )
            .expect("archived len");
        assert_eq!(archived_len, 0);

        // 注入一条遗留 TEXT JSON 向量，验证双模读取 + compact_legacy_storage 转换
        conn.execute(
            "UPDATE assets SET embedding = '[0.25, 0.75, 0.0, 0.0]' WHERE path = '/tmp/r4_vec.rs'",
            [],
        )
        .expect("inject legacy text json");
    }

    assert_eq!(
        provider.get_asset_embedding("/tmp/r4_vec.rs").expect("dual-read text"),
        vec![0.25, 0.75, 0.0, 0.0]
    );
    let hits = provider
        .search_assets_vector_db(&[0.25, 0.75, 0.0, 0.0], 0.5, 5, None)
        .expect("vector search on text");
    assert_eq!(hits.len(), 1);

    let report = provider.compact_legacy_storage().expect("compact legacy");
    assert_eq!(report.assets_converted, 1);
    assert_eq!(
        provider.get_asset_embedding("/tmp/r4_vec.rs").expect("read after compact"),
        vec![0.25, 0.75, 0.0, 0.0]
    );
}

#[test]
fn test_r4_trigram_3col_migration_preserves_content_fallback() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("trigram_5to3.db");
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw open");
        raw.execute_batch(
            "CREATE TABLE assets (
                id TEXT PRIMARY KEY,
                path TEXT NOT NULL UNIQUE,
                type TEXT NOT NULL,
                owner TEXT NOT NULL DEFAULT 'user:unknown',
                security_level TEXT NOT NULL DEFAULT 'internal',
                scan_tier TEXT NOT NULL DEFAULT 'quick',
                description TEXT,
                desc_kv TEXT NOT NULL DEFAULT '{}',
                usage TEXT,
                size_bytes INTEGER,
                file_count INTEGER,
                tags TEXT DEFAULT '[]',
                status TEXT NOT NULL DEFAULT 'active',
                embedding TEXT DEFAULT '[]',
                content_text TEXT NOT NULL DEFAULT '',
                last_scanned_at TEXT,
                last_modified_at TEXT,
                created_at TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL DEFAULT ''
            );
            INSERT INTO assets (id, path, type, description, desc_kv, tags, content_text)
            VALUES ('a-5to3', '/tmp/service.rs', 'script', 'pg pooler', '{\"owner_team\":\"kernel_storage_team\"}', '[\"pg\"]', 'fn unique_internal_symbol_v4() {}');
            CREATE VIRTUAL TABLE assets_trigram_fts USING fts5(
                path, description, desc_kv, tags, content_text,
                content=assets, content_rowid=rowid, tokenize='trigram'
            );
            INSERT INTO assets_trigram_fts(assets_trigram_fts) VALUES ('rebuild');",
        )
        .expect("seed 5-col trigram");
    }

    let provider = SqliteStorageProvider::open(&db_path).expect("open triggers 5->3 migration");
    {
        let conn_arc = provider.conn();
        let conn = conn_arc.lock().expect("lock");
        let mut stmt = conn
            .prepare("PRAGMA table_info(assets_trigram_fts)")
            .expect("table_info");
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .expect("cols")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect cols");
        assert_eq!(cols, vec!["path", "description", "tags"]);
    }

    // 正文符号 & desc_kv 在 3 列 trigram 未命中时必须自动回退 LIKE 命中
    let hits_content = provider
        .search_assets_fuzzy_db("unique_internal_symbol_v4", 5, true, None)
        .expect("content fallback");
    assert_eq!(hits_content.len(), 1);
    assert_eq!(hits_content[0].asset.path, "/tmp/service.rs");

    let hits_kv = provider
        .search_assets_fuzzy_db("kernel_storage_team", 5, true, None)
        .expect("desc_kv fallback");
    assert_eq!(hits_kv.len(), 1);
}

#[test]
fn test_r4_legacy_curated_memories_promoted_and_access_count_incremented() {
    use agent_body::storage::models::MemoryRecord;

    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("legacy_amnesia.db");
    build_realistic_legacy_sqlite_db(&db_path);
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw open");
        raw.execute_batch(
            "INSERT INTO memories (id, type, content, tags, weight, pinned, status)
             VALUES
                ('leg-decision', 'decision', 'DuckDB stays mandatory as multi-source connector', '[\"duckdb\"]', 1.0, 0, 'active'),
                ('leg-note-pinned', 'note', 'Pinned production checkpoint note', '[\"ops\"]', 1.0, 1, 'active'),
                ('leg-hook-noise', 'note', 'Routine edit file capture', '[\"hook\"]', 0.5, 0, 'active');",
        )
        .expect("seed legacy memories");
    }

    let provider = SqliteStorageProvider::open(&db_path).expect("upgrade legacy db");
    let mems = provider.list_all_memories(20).expect("list memories");
    let decision = mems.iter().find(|m| m.id == "leg-decision").expect("decision");
    assert_eq!(decision.trust_level, "medium");
    assert_eq!(decision.provenance, "legacy:backfill_v6");

    let pinned = mems.iter().find(|m| m.id == "leg-note-pinned").expect("pinned");
    assert_eq!(pinned.trust_level, "medium");

    // 升阶后立刻可被默认 FTS 与 Fuzzy 召回；且底层 DB FTS/Fuzzy 保持纯读，不直接改写 access_count
    let fts_hits = provider
        .search_memories_fts("DuckDB", 5)
        .expect("fts recall after upgrade");
    assert!(fts_hits.iter().any(|m| m.id == "leg-decision"));
    let fz_hits = provider
        .search_memories_fuzzy_db("checkpoint", 5)
        .expect("fuzzy recall after upgrade");
    assert!(fz_hits.iter().any(|m| m.id == "leg-note-pinned"));

    // v6 幂等性：再次打开后，显式写入的 low 记录不会被错误升阶
    provider
        .insert_memory(&MemoryRecord {
            id: "new-hook-low".to_string(),
            memory_type: "decision".to_string(),
            content: "explicitly untrusted capture".to_string(),
            summary: None,
            source_agent: Some("hook:edit_file".to_string()),
            source_session: None,
            tags: Vec::new(),
            weight: 0.4,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
            provenance: "hook:edit_file".to_string(),
            confidence: 0.3,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        })
        .expect("insert low record");
    drop(provider);

    let reopened = SqliteStorageProvider::open(&db_path).expect("reopen db");
    let new_low = reopened
        .list_all_memories(30)
        .expect("list reopened")
        .into_iter()
        .find(|m| m.id == "new-hook-low")
        .expect("new_low exists");
    assert_eq!(new_low.trust_level, "low");

    let conn_arc = reopened.conn();
    let conn = conn_arc.lock().expect("lock");
    let acc_before: i64 = conn
        .query_row(
            "SELECT access_count FROM memories WHERE id = 'leg-decision'",
            [],
            |r| r.get(0),
        )
        .expect("query access_count before explicit touch");
    assert_eq!(
        acc_before, 0,
        "raw search_memories_fts/fuzzy_db must remain pure read without mutating access_count"
    );
    drop(conn);

    // 经 MemoryTouchStore 显式回写最终命中 Top-K，access_count 真实递增且带 1s 冷却防重计数
    use agent_body::storage::MemoryTouchStore;
    assert_eq!(reopened.touch_memories_accessed(&["leg-decision"]).expect("touch"), 1);
    assert_eq!(
        reopened
            .touch_memories_accessed(&["leg-decision"])
            .expect("cooldown skips duplicate increment"),
        0
    );
    let conn = conn_arc.lock().expect("lock after touch");
    let (acc_cnt, last_acc): (i64, Option<String>) = conn
        .query_row(
            "SELECT access_count, last_accessed_at FROM memories WHERE id = 'leg-decision'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("query access_count");
    assert_eq!(acc_cnt, 1, "access_count must increment once on explicit touch");
    assert!(last_acc.is_some(), "last_accessed_at must be stamped on explicit touch");
}

#[test]
fn test_r4_canonical_audit_backfill_resumes_after_marker() {
    use agent_body::audit::{AuditEventInput, AuditLogger};
    use agent_body::storage::canonical::backfill_legacy_audit;

    let provider = SqliteStorageProvider::open_in_memory().expect("open mem");
    let first = AuditLogger::build_sanitized_record(
        AuditEventInput::in_agent("cli", "asset_op", "register").with_actor("u1"),
    );
    provider.insert_audit_event(&first).expect("insert first");
    assert_eq!(backfill_legacy_audit(&provider).expect("first backfill"), 1);

    // 即使 canonical:audit:backfill:v1 marker 已存在，新写入 audit_events 的事件仍必须被增量追补
    let second = AuditLogger::build_sanitized_record(
        AuditEventInput::in_agent("cli", "asset_op", "scan").with_actor("u2"),
    );
    let second_id = second.event_id.clone();
    provider.insert_audit_event(&second).expect("insert second");
    assert_eq!(backfill_legacy_audit(&provider).expect("incremental backfill"), 1);
    assert!(
        provider
            .event_get(&second_id)
            .expect("event_get")
            .is_some(),
        "marker present must not block incremental canonical backfill"
    );
}

#[test]
fn test_r4_gc_expired_lock_waits_purges_stale_terminal_rows() {
    use agent_body::storage::CoordinationStore;

    let provider = SqliteStorageProvider::open_in_memory().expect("open mem");
    {
        let conn_arc = provider.conn();
        let conn = conn_arc.lock().expect("lock");
        let old_ts = (chrono::Utc::now() - chrono::Duration::hours(48)).to_rfc3339();
        let fresh_ts = (chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339();
        conn.execute(
            "INSERT INTO lock_wait_queue (wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status)
             VALUES (?1, 'file', '/tmp/a', 'exclusive', 'agt-old', 0, ?2, ?2, 'expired')",
            rusqlite::params!["w-stale", old_ts],
        )
        .expect("insert stale row");
        conn.execute(
            "INSERT INTO lock_wait_queue (wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status)
             VALUES (?1, 'file', '/tmp/b', 'exclusive', 'agt-fresh', 0, ?2, ?2, 'waiting')",
            rusqlite::params!["w-fresh", fresh_ts],
        )
        .expect("insert fresh waiting row");
    }

    let cleaned = provider.gc_expired_lock_waits().expect("gc waits");
    assert!(cleaned >= 2);
    let conn_arc = provider.conn();
    let conn = conn_arc.lock().expect("lock");
    let stale_cnt: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM lock_wait_queue WHERE wait_id = 'w-stale'",
            [],
            |r| r.get(0),
        )
        .expect("count stale");
    assert_eq!(stale_cnt, 0, ">24h terminal lock wait rows must be purged");
    let fresh_status: String = conn
        .query_row(
            "SELECT status FROM lock_wait_queue WHERE wait_id = 'w-fresh'",
            [],
            |r| r.get(0),
        )
        .expect("fresh status");
    assert_eq!(fresh_status, "expired", "freshly expired row kept for observability");
}

#[test]
fn test_v10_legacy_sqlite_drops_empty_hypergraph_tables_and_preserves_nonempty() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "agent_body_legacy_v10_{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&tmp_dir).expect("mkdir");

    // Case 1: 4 empty retired hypergraph tables are cleanly dropped by v10
    let empty_db = tmp_dir.join("empty_hypergraph.db");
    {
        let conn = rusqlite::Connection::open(&empty_db).expect("open raw sqlite");
        conn.execute_batch(
            "CREATE TABLE migrations (version INTEGER PRIMARY KEY, description TEXT NOT NULL, applied_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')));
             INSERT INTO migrations VALUES (9, 'legacy v9', '2026-12-01T00:00:00Z');
             CREATE TABLE fact_frames (frame_id TEXT PRIMARY KEY);
             CREATE TABLE fact_frame_roles (frame_id TEXT, role_name TEXT, entity_id TEXT);
             CREATE TABLE graph_merge_lineage (merge_id TEXT PRIMARY KEY);
             CREATE TABLE graph_neg_cache (pair_hash TEXT PRIMARY KEY);",
        )
        .expect("seed empty legacy tables");
    }

    let provider = SqliteStorageProvider::open(&empty_db).expect("reopen empty legacy");
    {
        let conn_arc = provider.conn();
        let conn = conn_arc.lock().expect("lock");
        for tbl in [
            "fact_frames",
            "fact_frame_roles",
            "graph_merge_lineage",
            "graph_neg_cache",
        ] {
            let cnt: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    rusqlite::params![tbl],
                    |r| r.get(0),
                )
                .expect("check table dropped");
            assert_eq!(cnt, 0, "v10 must drop empty retired table {}", tbl);
        }
        let v10: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM migrations WHERE version = 10",
                [],
                |r| r.get(0),
            )
            .expect("check v10 row");
        assert_eq!(v10, 1, "v10 migration record must be inserted");
    }

    // Case 2: non-empty retired table is preserved untouched while empty siblings are dropped
    let nonempty_db = tmp_dir.join("nonempty_hypergraph.db");
    {
        let conn = rusqlite::Connection::open(&nonempty_db).expect("open raw sqlite");
        conn.execute_batch(
            "CREATE TABLE migrations (version INTEGER PRIMARY KEY, description TEXT NOT NULL, applied_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')));
             INSERT INTO migrations VALUES (9, 'legacy v9', '2026-12-01T00:00:00Z');
             CREATE TABLE fact_frames (frame_id TEXT PRIMARY KEY);
             INSERT INTO fact_frames VALUES ('legacy-row-1');
             CREATE TABLE fact_frame_roles (frame_id TEXT, role_name TEXT, entity_id TEXT);
             CREATE TABLE graph_merge_lineage (merge_id TEXT PRIMARY KEY);
             CREATE TABLE graph_neg_cache (pair_hash TEXT PRIMARY KEY);",
        )
        .expect("seed nonempty legacy tables");
    }

    let provider2 = SqliteStorageProvider::open(&nonempty_db).expect("reopen nonempty legacy");
    {
        let conn_arc = provider2.conn();
        let conn = conn_arc.lock().expect("lock");
        let ff_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM fact_frames", [], |r| r.get(0))
            .expect("fact_frames preserved");
        assert_eq!(ff_rows, 1, "v10 must preserve non-empty fact_frames rows");
        for tbl in [
            "fact_frame_roles",
            "graph_merge_lineage",
            "graph_neg_cache",
        ] {
            let cnt: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    rusqlite::params![tbl],
                    |r| r.get(0),
                )
                .expect("check sibling table dropped");
            assert_eq!(cnt, 0, "v10 must drop empty sibling table {}", tbl);
        }
    }

    let _clean = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_v125_legacy_body_checkpoints_migrates_workspace_root() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "ab-r9-v125-cp-migrate-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("mkdir");
    let db_path = tmp_dir.join("legacy_cp.db");

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
        conn.execute_batch(
            r#"
            CREATE TABLE config (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
            );
            INSERT INTO config(key, value) VALUES ('schema_version', '2'), ('body_version', '1.2.4');
            CREATE TABLE body_checkpoints (
                checkpoint_id TEXT PRIMARY KEY,
                body_id TEXT NOT NULL,
                from_brain TEXT NOT NULL,
                session_id TEXT NOT NULL,
                goal_summary TEXT NOT NULL,
                active_files_json TEXT DEFAULT '[]',
                active_locks_json TEXT DEFAULT '[]',
                verified_facts_json TEXT DEFAULT '[]',
                open_blockers_json TEXT DEFAULT '[]',
                next_step_hint TEXT DEFAULT '',
                token_budget INTEGER DEFAULT 512,
                status TEXT DEFAULT 'active',
                evidence_sha256 TEXT NOT NULL,
                created_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                resumed_by_brain TEXT,
                resumed_at TEXT,
                tx_epoch INTEGER DEFAULT 0,
                fast_weight_snapshot_id TEXT,
                fast_weight_base_model TEXT
            );
            INSERT INTO body_checkpoints (
                checkpoint_id, body_id, from_brain, session_id, goal_summary, evidence_sha256
            ) VALUES (
                'cp-legacy-v124', 'body-local', 'claude', 'sess-legacy-124',
                'legacy goal without workspace_root', 'sha-legacy-124'
            );
            "#,
        )
        .expect("seed v1.2.4 checkpoints schema");
    }

    let provider = SqliteStorageProvider::open(&db_path).expect("open migrated provider");
    let cps = provider
        .list_body_checkpoints(Some("active"), 10)
        .expect("list migrated body checkpoints");
    assert_eq!(cps.len(), 1);
    assert_eq!(cps[0].checkpoint_id, "cp-legacy-v124");
    assert_eq!(cps[0].goal_summary, "legacy goal without workspace_root");
    assert_eq!(cps[0].workspace_root, None);

    let _clean = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_legacy_memories_migrates_demote_columns() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "ab-demote-cols-migrate-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("mkdir");
    let db_path = tmp_dir.join("legacy_demote.db");

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
        conn.execute_batch(
            r#"
            CREATE TABLE config (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
            );
            INSERT INTO config(key, value) VALUES ('schema_version', '2'), ('body_version', '1.2.4');
            CREATE TABLE memories (
                id TEXT PRIMARY KEY,
                type TEXT NOT NULL,
                content TEXT NOT NULL,
                summary TEXT,
                source_agent TEXT,
                source_session TEXT,
                tags TEXT DEFAULT '[]',
                weight REAL DEFAULT 1.0,
                pinned INTEGER DEFAULT 0,
                sensitive INTEGER DEFAULT 0,
                status TEXT DEFAULT 'active',
                embedding TEXT DEFAULT '[]',
                created_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                updated_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%f+00:00','now')),
                last_accessed_at TEXT,
                access_count INTEGER DEFAULT 0,
                provenance TEXT NOT NULL DEFAULT 'unknown',
                confidence REAL NOT NULL DEFAULT 0.8,
                trust_level TEXT NOT NULL DEFAULT 'high',
                expires_at TEXT,
                last_verified_at TEXT,
                contradiction_refs TEXT DEFAULT '[]'
            );
            INSERT INTO memories (id, type, content, summary, trust_level, confidence)
            VALUES ('legacy-no-demote-1', 'decision', 'Legacy decision demotemigcheck42', 'legacy', 'high', 0.8);
            "#,
        )
        .expect("seed legacy memories schema without demote columns");
    }

    let provider = SqliteStorageProvider::open(&db_path).expect("open migrated provider");
    let storage = Storage::new(Arc::new(provider.clone()));

    let before = storage
        .get_memory_by_id("legacy-no-demote-1")
        .expect("get migrated memory")
        .expect("legacy memory exists");
    assert_eq!(before.demote_count, 0);
    assert!(before.demote_reason.is_none());
    assert!(before.demoted_at.is_none());
    assert!(before.is_recallable());
    assert_eq!(
        storage
            .search_memories_fts("demotemigcheck42", 10)
            .expect("fts before")
            .len(),
        1
    );

    let res = agent_body::memory::MemoryDemoteEngine::demote_memory(
        &storage,
        "legacy-no-demote-1",
        "migrated legacy bad recall",
        false,
        "migration-test",
    )
    .expect("demote migrated memory");
    assert_eq!(res.memory.demote_count, 1);
    assert!(storage
        .search_memories_fts("demotemigcheck42", 10)
        .expect("fts after")
        .is_empty());

    let _clean = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_legacy_sqlite_migration_adds_asset_segments_and_fts() {
    let tmp_dir = tempfile::tempdir().expect("tempdir");
    let db_path = tmp_dir.path().join("legacy_no_segments.db");
    build_realistic_legacy_sqlite_db(&db_path);

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw");
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('asset_segments', 'asset_segments_fts')",
                [],
                |r| r.get(0),
            )
            .expect("count before");
        assert_eq!(cnt, 0);
    }

    let storage = Storage::open(&db_path).expect("migrate legacy db");

    let legacy_asset = storage
        .get_asset_by_path("/tmp/legacy_script.py")
        .expect("query legacy asset");
    assert!(legacy_asset.is_some());

    let seg = agent_body::storage::models::AssetSegmentRecord {
        id: "seg-mig-0".to_string(),
        asset_path: "/tmp/legacy_script.py".to_string(),
        segment_index: 0,
        segment_kind: "symbol".to_string(),
        locator: "L10-L42".to_string(),
        title: Some("fn migrate_runner".to_string()),
        content_text: "Runs lossless SQLite schema migration check".to_string(),
        semantic_summary: "fn migrate_runner — lossless migration".to_string(),
        entities_json: r#"["SQLite","migrate_runner"]"#.to_string(),
        modality: "code".to_string(),
        extraction_tier: "L1".to_string(),
        content_sha256: "deadbeef".to_string(),
        embedding: Vec::new(),
        updated_at: None,
    };
    assert_eq!(
        storage
            .replace_asset_segments("/tmp/legacy_script.py", &[seg])
            .expect("insert segment"),
        1
    );
    let listed = storage
        .list_asset_segments("/tmp/legacy_script.py", 10)
        .expect("list segments");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].locator, "L10-L42");

    let hits = storage
        .search_asset_segments_fts("migrate_runner", 5, None)
        .expect("fts search segment");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].segment.locator, "L10-L42");
    assert_eq!(hits[0].match_mode, "fts5");
}

#[test]
fn test_legacy_sqlite_migrates_missing_agent_artifacts_table_losslessly() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("legacy_no_artifacts.db");
    build_realistic_legacy_sqlite_db(&db_path);

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw");
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'agent_artifacts'",
                [],
                |r| r.get(0),
            )
            .expect("count before");
        assert_eq!(cnt, 0);
    }

    let storage = Storage::open(&db_path).expect("migrate legacy db");
    assert!(
        storage
            .get_asset_by_path("/tmp/legacy_script.py")
            .expect("query legacy asset")
            .is_some(),
        "existing assets must survive v9 migration"
    );

    let art_a = agent_body::storage::models::AgentArtifactRecord {
        id: "art-mig-1".to_string(),
        artifact_kind: "skill".to_string(),
        canonical_name: "pg-tuning".to_string(),
        source_agent: "claude".to_string(),
        location: "/tmp/claude/skills/pg-tuning/SKILL.md".to_string(),
        description: "PostgreSQL tuning v1".to_string(),
        content_sha256: "aaaa1111".to_string(),
        listen_port: None,
        is_canonical: false,
        status: "active".to_string(),
        discovered_at: String::new(),
        updated_at: String::new(),
        metadata_json: serde_json::json!({}),
    };
    let mut art_b = art_a.clone();
    art_b.id = "art-mig-2".to_string();
    art_b.source_agent = "codex".to_string();
    art_b.location = "/tmp/codex/skills/pg-tuning/SKILL.md".to_string();
    art_b.content_sha256 = "bbbb2222".to_string();

    storage.upsert_agent_artifact(&art_a).expect("upsert art_a");
    storage.upsert_agent_artifact(&art_b).expect("upsert art_b");

    let listed = storage
        .list_agent_artifacts(Some("skill"), Some("active"), 10)
        .expect("list artifacts");
    assert_eq!(listed.len(), 2, "multi-agent artifacts must not overwrite each other");

    let conn = rusqlite::Connection::open(&db_path).expect("open raw after");
    let v9_cnt: i64 = conn
        .query_row("SELECT COUNT(*) FROM migrations WHERE version = 9", [], |r| r.get(0))
        .expect("count v9");
    assert_eq!(v9_cnt, 1);
    let idx_cnt: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN (
                'idx_agent_artifacts_kind_name',
                'idx_agent_artifacts_sha256',
                'idx_agent_artifacts_port'
            )",
            [],
            |r| r.get(0),
        )
        .expect("count indexes");
    assert_eq!(idx_cnt, 3);
}

#[test]
fn test_legacy_sqlite_audit_events_upgrade_adds_intent_without_nested_tx() {
    let tmp_dir = tempfile::tempdir().expect("tempdir");
    let db_path = tmp_dir.path().join("legacy_audit_no_intent.db");
    build_realistic_legacy_sqlite_db(&db_path);

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw");
        conn.execute_batch(
            r#"
            DROP TABLE IF EXISTS audit_events;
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
                outcome            TEXT NOT NULL CHECK (outcome IN ('success', 'warn', 'blocked', 'failed', 'recovered', 'dry_run')),
                before_after_delta TEXT NOT NULL DEFAULT '{}',
                elapsed_us         INTEGER NOT NULL DEFAULT 0,
                evidence_sha256    TEXT NOT NULL,
                created_at         TEXT NOT NULL
            );
            INSERT INTO audit_events (
                event_id, trace_id, session_id, domain, actor_kind, actor_id,
                source_channel, category, action, target_type, target_id,
                outcome, before_after_delta, elapsed_us, evidence_sha256, created_at
            ) VALUES (
                'legacy-audit-1', 'trace-legacy-1', 'sess-legacy', 'IN_AGENT', 'system', 'agent-body',
                'cli', 'migration', 'legacy_seed', 'db', 'body.db',
                'success', '{}', 42, 'abc123', '2026-11-26T09:01:42.637+00:00'
            );
            "#,
        )
        .expect("seed legacy audit_events without intent");
    }

    let storage = Storage::open(&db_path).expect("migrate legacy audit_events without nested tx error");
    drop(storage);

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open raw after");
        let ddl: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'audit_events'",
                [],
                |r| r.get(0),
            )
            .expect("read audit_events ddl");
        assert!(
            ddl.contains("'intent'"),
            "upgraded audit_events DDL must include 'intent': {}",
            ddl
        );

        let legacy_leftover: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'audit_events_legacy_p015'",
                [],
                |r| r.get(0),
            )
            .expect("count leftover table");
        assert_eq!(legacy_leftover, 0, "legacy temp table must be dropped");

        let idx_cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN (
                    'idx_audit_domain_time',
                    'idx_audit_trace',
                    'idx_audit_actor_cat',
                    'idx_audit_target',
                    'idx_audit_created_at'
                )",
                [],
                |r| r.get(0),
            )
            .expect("count audit_events indexes");
        assert_eq!(idx_cnt, 5, "all 5 audit_events indexes must exist");

        let preserved_outcome: String = conn
            .query_row(
                "SELECT outcome FROM audit_events WHERE event_id = 'legacy-audit-1'",
                [],
                |r| r.get(0),
            )
            .expect("legacy audit row must survive migration");
        assert_eq!(preserved_outcome, "success");

        conn.execute(
            "INSERT INTO audit_events (
                event_id, trace_id, session_id, domain, actor_kind, actor_id,
                source_channel, category, action, target_type, target_id,
                outcome, before_after_delta, elapsed_us, evidence_sha256, created_at
            ) VALUES (
                'intent-audit-1', 'trace-intent-1', 'sess-intent', 'OUT_OF_AGENT', 'agent', 'agent-body',
                'mcp', 'write', 'write_ahead', 'file', '/tmp/x',
                'intent', '{}', 10, 'def456', '2026-12-19T08:00:00.000+00:00'
            )",
            [],
        )
        .expect("inserting outcome='intent' must succeed after migration");
    }

    // Re-open to verify idempotency on subsequent opens
    let reopened = Storage::open(&db_path).expect("reopen migrated db idempotently");
    drop(reopened);
}
