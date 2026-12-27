use super::{DuckDbStorageProvider, DUCKDB_SCHEMA_SQL};
use anyhow::{Context, Result};
use duckdb::params;
use crate::storage::embedding_codec::{decode_embedding_compact_str, encode_embedding_compact_str};
use crate::storage::models::*;

impl DuckDbStorageProvider {
    pub(super) fn impl_init(&self) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch(DUCKDB_SCHEMA_SQL)
            .context("执行 DuckDB Schema 批处理失败")?;
        conn.execute_batch(
            "ALTER TABLE assets ADD COLUMN IF NOT EXISTS embedding VARCHAR DEFAULT '[]';
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS sensitive BOOLEAN DEFAULT FALSE;
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS provenance VARCHAR DEFAULT 'unknown';
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS confidence FLOAT DEFAULT 0;
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS trust_level VARCHAR DEFAULT 'low';
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS expires_at VARCHAR;
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS last_verified_at VARCHAR;
             ALTER TABLE memories ADD COLUMN IF NOT EXISTS contradiction_refs VARCHAR DEFAULT '[]';
             ALTER TABLE fact_nodes ADD COLUMN IF NOT EXISTS embedding VARCHAR DEFAULT '[]';
             ALTER TABLE fact_edges ADD COLUMN IF NOT EXISTS evidence_tier VARCHAR DEFAULT 'L1_EXPLICIT';
             ALTER TABLE fact_edges ADD COLUMN IF NOT EXISTS weight FLOAT DEFAULT 1.0;
             ALTER TABLE fact_edges ADD COLUMN IF NOT EXISTS direction_kind VARCHAR DEFAULT 'forward_dependency';
             ALTER TABLE changes ADD COLUMN IF NOT EXISTS source_session VARCHAR;
             ALTER TABLE kernel_event_log ADD COLUMN IF NOT EXISTS action_id VARCHAR;
             ALTER TABLE kernel_event_log ADD COLUMN IF NOT EXISTS action_json VARCHAR;
             ALTER TABLE kernel_event_log ADD COLUMN IF NOT EXISTS schema_version INTEGER DEFAULT 1;
             UPDATE kernel_event_log SET schema_version = 1 WHERE schema_version IS NULL;
             CREATE INDEX IF NOT EXISTS idx_duck_kernel_event_log_action ON kernel_event_log(action_id);
             CREATE TABLE IF NOT EXISTS asset_segments (
                 id               VARCHAR PRIMARY KEY,
                 asset_path       VARCHAR NOT NULL,
                 segment_index    INTEGER NOT NULL,
                 segment_kind     VARCHAR NOT NULL,
                 locator          VARCHAR NOT NULL,
                 title            VARCHAR,
                 content_text     VARCHAR NOT NULL DEFAULT '',
                 semantic_summary VARCHAR NOT NULL DEFAULT '',
                 entities_json    VARCHAR NOT NULL DEFAULT '[]',
                 modality         VARCHAR NOT NULL DEFAULT 'text',
                 extraction_tier  VARCHAR NOT NULL DEFAULT 'L1',
                 content_sha256   VARCHAR NOT NULL DEFAULT '',
                 embedding        VARCHAR NOT NULL DEFAULT '[]',
                 updated_at       VARCHAR,
                 UNIQUE(asset_path, segment_index)
             );
             CREATE INDEX IF NOT EXISTS idx_duck_asset_segments_path ON asset_segments(asset_path, segment_index);
             CREATE TABLE IF NOT EXISTS agent_artifacts (
                 id             VARCHAR PRIMARY KEY,
                 artifact_kind  VARCHAR NOT NULL CHECK (artifact_kind IN ('skill', 'mcp', 'script', 'verify_env')),
                 canonical_name VARCHAR NOT NULL,
                 source_agent   VARCHAR NOT NULL,
                 location       VARCHAR NOT NULL,
                 description    VARCHAR NOT NULL DEFAULT '',
                 content_sha256 VARCHAR NOT NULL DEFAULT '',
                 listen_port    INTEGER,
                 is_canonical   BOOLEAN NOT NULL DEFAULT FALSE,
                 status         VARCHAR NOT NULL DEFAULT 'active',
                 discovered_at  VARCHAR NOT NULL,
                 updated_at     VARCHAR NOT NULL,
                 metadata_json  VARCHAR NOT NULL DEFAULT '{}',
                 UNIQUE(artifact_kind, canonical_name, source_agent, location)
             );
             CREATE INDEX IF NOT EXISTS idx_duck_agent_artifacts_kind_name ON agent_artifacts(artifact_kind, canonical_name);
             CREATE INDEX IF NOT EXISTS idx_duck_agent_artifacts_sha256 ON agent_artifacts(content_sha256);
             CREATE INDEX IF NOT EXISTS idx_duck_agent_artifacts_port ON agent_artifacts(listen_port);",
        )
        .context("执行 DuckDB 增量列迁移失败")?;

        // 按 information_schema.columns 幂等补齐 memories 降级熔断三列（兼容历史 DuckDB 库）
        {
            let mut stmt = conn.prepare(
                "SELECT column_name FROM information_schema.columns WHERE table_name = 'memories'",
            )?;
            let existing_cols: std::collections::HashSet<String> = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
                .into_iter()
                .map(|s| s.to_ascii_lowercase())
                .collect();
            for (col_name, col_def) in [
                ("demote_count", "INTEGER NOT NULL DEFAULT 0"),
                ("demote_reason", "VARCHAR"),
                ("demoted_at", "VARCHAR"),
            ] {
                if !existing_cols.contains(col_name) {
                    let ddl = format!("ALTER TABLE memories ADD COLUMN {} {}", col_name, col_def);
                    conn.execute(&ddl, [])
                        .with_context(|| format!("DuckDB 增量补列 memories.{} 失败", col_name))?;
                }
            }
        }

        // 幂等无损重命名历史 DuckDB 库中的旧版列名（benchmark_runs / effectiveness_ledger）
        let rename_duckdb_legacy = |table: &str, canonical: &str, predicate: &dyn Fn(&str) -> bool| -> Result<()> {
            let mut stmt = conn.prepare(&format!("PRAGMA table_info('{}')", table))?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if cols.is_empty() || cols.iter().any(|c| c == canonical) {
                return Ok(());
            }
            if let Some(old_col) = cols.iter().find(|c| predicate(c.as_str())) {
                if old_col.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    let ddl = format!("ALTER TABLE {} RENAME COLUMN {} TO {}", table, old_col, canonical);
                    conn.execute(&ddl, [])
                        .with_context(|| format!("DuckDB 重命名历史列失败: {}.{} -> {}", table, old_col, canonical))?;
                }
            }
            Ok(())
        };
        rename_duckdb_legacy("benchmark_runs", "total_body_tokens", &|c| {
            c.starts_with("total_") && c.ends_with("_tokens") && c != "total_baseline_tokens" && c != "total_body_tokens"
        })?;
        rename_duckdb_legacy("effectiveness_ledger", "body_tokens", &|c| {
            c.ends_with("_tokens") && c != "baseline_tokens" && c != "body_tokens"
        })?;
        rename_duckdb_legacy("effectiveness_ledger", "body_rounds", &|c| {
            c.ends_with("_rounds") && c != "baseline_rounds" && c != "body_rounds"
        })?;
        for ddl in [
            "ALTER TABLE body_checkpoints ADD COLUMN IF NOT EXISTS tx_epoch BIGINT DEFAULT 0",
            "ALTER TABLE body_checkpoints ADD COLUMN IF NOT EXISTS fast_weight_snapshot_id VARCHAR",
            "ALTER TABLE body_checkpoints ADD COLUMN IF NOT EXISTS fast_weight_base_model VARCHAR",
            "ALTER TABLE body_checkpoints ADD COLUMN IF NOT EXISTS workspace_root VARCHAR",
        ] {
            if let Err(e) = conn.execute(ddl, []) {
                eprintln!("[DuckDB][WARN] 增量补列 body_checkpoints ({}) 告警: {}", ddl, e);
            }
        }

        // v6 幂等信任回填：与 SQLite schema_reconcile.rs 对齐，历史手工/沉淀高价值低信任记忆一次性升阶为 medium
        let v6_done: i64 = conn
            .query_row(
                "SELECT CAST(COUNT(*) AS BIGINT) FROM migrations WHERE version = 6",
                [],
                |row| row.get(0),
            )
            .context("检查 DuckDB v6 迁移标记失败")?;
        if v6_done == 0 {
            conn.execute(
                "UPDATE memories
                 SET trust_level = 'medium',
                     confidence = CASE WHEN COALESCE(confidence, 0.0) < 0.6 THEN 0.6 ELSE confidence END,
                     provenance = CASE
                         WHEN provenance IS NULL OR provenance = '' OR provenance = 'unknown'
                         THEN 'legacy:backfill_v6'
                         ELSE provenance
                     END
                 WHERE status = 'active'
                   AND trust_level = 'low'
                   AND COALESCE(provenance, 'unknown') NOT LIKE 'hook:%'
                   AND (
                       type IN ('decision', 'rule', 'preference', 'architecture', 'fact')
                       OR pinned = TRUE
                       OR source_agent IN ('user_feedback.md', 'cli', 'session_close', 'sleep_time_compactor')
                   )",
                [],
            )
            .context("执行 DuckDB v6 历史高价值记忆信任回填失败")?;
            conn.execute(
                "INSERT INTO migrations (version, description)
                 VALUES (6, 'promote curated legacy low-trust memories to medium')
                 ON CONFLICT DO NOTHING",
                [],
            )
            .context("记录 DuckDB v6 迁移版本失败")?;
        }

        let now = chrono::Utc::now().to_rfc3339();
        let base = crate::config::Config::load_effective_or_default().effective_workspace_base();
        let home = crate::config::home_dir();

        // 预置放置规则（使用 ON CONFLICT DO NOTHING 避免覆写用户自定义规则）
        for r in crate::storage::default_seed_placement_rules(&base) {
            conn.execute(
                "INSERT INTO placement_rules (id, rule_name, pattern_type, target_base_dir, naming_pattern, description, guideline, priority, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
                 ON CONFLICT DO NOTHING",
                params![
                    r.id,
                    r.rule_name,
                    r.pattern_type,
                    r.target_base_dir,
                    r.naming_pattern,
                    r.description,
                    r.guideline,
                    r.priority,
                    now
                ],
            )?;
        }

        // 预置扫描策略（同样仅缺失时补齐，绝不覆盖用户策略）
        for p in crate::storage::default_seed_scan_policies(&base, &home) {
            conn.execute(
                "INSERT INTO scan_policies (id, path_pattern, tier, max_depth, enable_fts, enable_vec, enable_graph, notes, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT DO NOTHING",
                params![
                    p.id,
                    p.path_pattern,
                    p.tier,
                    p.max_depth,
                    p.enable_fts,
                    p.enable_vec,
                    p.enable_graph,
                    p.notes,
                    now
                ],
            )?;
        }

        drop(conn);
        crate::storage::canonical::backfill_legacy_audit(self)
            .context("回填 DuckDB 旗舰规范审计日志失败")?;
        Ok(())
    }


    pub(super) fn impl_provider_name(&self) -> &'static str {
        "duckdb"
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

        let rows = stmt.query_map([], |row| {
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
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_insert_placement_rule(&self, rule: &PlacementRule) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO placement_rules (id, rule_name, pattern_type, target_base_dir, naming_pattern, description, guideline, priority, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, strftime(now(), '%Y-%m-%dT%H:%M:%SZ'), strftime(now(), '%Y-%m-%dT%H:%M:%SZ'))
             ON CONFLICT(rule_name) DO UPDATE SET
                pattern_type = excluded.pattern_type,
                target_base_dir = excluded.target_base_dir,
                naming_pattern = excluded.naming_pattern,
                description = excluded.description,
                guideline = excluded.guideline,
                priority = excluded.priority,
                updated_at = strftime(now(), '%Y-%m-%dT%H:%M:%SZ')",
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

        let rows = stmt.query_map([], |row| {
            Ok(ScanPolicy {
                id: row.get(0)?,
                path_pattern: row.get(1)?,
                tier: row.get(2)?,
                max_depth: row.get(3)?,
                enable_fts: row.get::<_, bool>(4)?,
                enable_vec: row.get::<_, bool>(5)?,
                enable_graph: row.get::<_, bool>(6)?,
                notes: row.get(7)?,
            })
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_upsert_scan_policy(&self, policy: &ScanPolicy) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "DELETE FROM scan_policies WHERE id = ?1 OR path_pattern = ?2",
            params![policy.id, policy.path_pattern],
        )?;
        conn.execute(
            "INSERT INTO scan_policies (id, path_pattern, tier, max_depth, enable_fts, enable_vec, enable_graph, notes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                policy.id,
                policy.path_pattern,
                policy.tier,
                policy.max_depth,
                policy.enable_fts,
                policy.enable_vec,
                policy.enable_graph,
                policy.notes,
                now,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_delete_scan_policy(&self, id: &str, path_pattern: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM scan_policies WHERE id = ?1 OR path_pattern = ?2",
            params![id, path_pattern],
        )?;
        Ok(())
    }


    pub(super) fn impl_upsert_asset(&self, asset: &AssetRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let desc_kv_str = serde_json::to_string(&asset.desc_kv)?;
        let tags_str = serde_json::to_string(&asset.tags)?;
        let invalidate_embedding = asset
            .desc_kv
            .get("embedding_status")
            .and_then(|v| v.as_str())
            == Some("stale")
            || asset.status == "missing";
        let now = chrono::Utc::now().to_rfc3339();

        conn.execute(
            "INSERT INTO assets (id, path, type, owner, security_level, scan_tier, description, desc_kv, usage, size_bytes, file_count, tags, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?15, ?15)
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
                embedding = CASE WHEN ?14 THEN '[]' ELSE assets.embedding END,
                content_text = CASE WHEN excluded.status = 'missing' THEN '' ELSE assets.content_text END,
                updated_at = excluded.updated_at",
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
                now,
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
        let conn = self.lock_conn()?;
        let query_pattern = format!("%{}%", query);
        let mut stmt = conn.prepare(
            "SELECT id, path, type, owner, security_level, scan_tier, description, desc_kv, usage, size_bytes, file_count, tags, status
             FROM assets
             WHERE status = 'active' AND (path ILIKE ?1 OR description ILIKE ?1 OR usage ILIKE ?1 OR tags ILIKE ?1)
             ORDER BY updated_at DESC
             LIMIT ?2"
        )?;

        let rows = stmt.query_map(params![query_pattern, limit as i64], |row| {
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
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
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
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_replace_active_processes(&self, procs: &[ActiveProcessRecord]) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<()> = (|| {
            conn.execute("DELETE FROM active_processes", [])?;
            for p in procs {
                let ports_str = serde_json::to_string(&p.listening_ports)?;
                conn.execute(
                    "INSERT INTO active_processes (id, pid, name, command, owner, associated_path, listening_ports, status, cpu_pct, mem_bytes, gpu_allocated_mb, started_at, last_seen_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        p.id,
                        p.pid as i32,
                        p.name,
                        p.command,
                        p.owner,
                        p.associated_path,
                        ports_str,
                        p.status,
                        p.cpu_pct as f64,
                        p.mem_bytes as i64,
                        p.gpu_allocated_mb as i32,
                        p.started_at,
                        now,
                    ],
                )?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] replace_active_processes ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }


    pub(super) fn impl_list_active_processes(&self) -> Result<Vec<ActiveProcessRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, pid, name, command, owner, associated_path, listening_ports, status, cpu_pct, mem_bytes, gpu_allocated_mb, started_at, last_seen_at
             FROM active_processes ORDER BY pid ASC"
        )?;

        let rows = stmt.query_map([], |row| {
            let ports_str: String = row.get(6)?;
            let ports: Vec<u16> = serde_json::from_str(&ports_str).unwrap_or_default();
            let pid_i: i32 = row.get(1)?;
            let cpu_f: f64 = row.get(8)?;
            let mem_i: i64 = row.get(9)?;
            let gpu_i: i32 = row.get(10)?;

            Ok(ActiveProcessRecord {
                id: row.get(0)?,
                pid: pid_i as u32,
                name: row.get(2)?,
                command: row.get(3)?,
                owner: row.get(4)?,
                associated_path: row.get(5)?,
                listening_ports: ports,
                status: row.get(7)?,
                cpu_pct: cpu_f as f32,
                mem_bytes: mem_i as u64,
                gpu_allocated_mb: gpu_i as u32,
                started_at: row.get(11)?,
            })
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_create_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO scan_jobs (id, root_path, status, last_path, scanned_dirs, scanned_files, total_assets, shallow_blocked, error_message, started_at, paused_at, completed_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
                job.created_at,
                job.updated_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_update_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE scan_jobs SET
                status = ?1,
                last_path = ?2,
                scanned_dirs = ?3,
                scanned_files = ?4,
                total_assets = ?5,
                shallow_blocked = ?6,
                error_message = ?7,
                started_at = ?8,
                paused_at = ?9,
                completed_at = ?10,
                updated_at = strftime(now(), '%Y-%m-%dT%H:%M:%SZ')
             WHERE id = ?11",
            params![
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
                job.id,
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

        let rows = stmt.query_map(params![limit as i64], |row| {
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
        })?.collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_get_active_scan_job(&self) -> Result<Option<ScanJobRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, root_path, status, last_path, scanned_dirs, scanned_files, total_assets, shallow_blocked, error_message, started_at, paused_at, completed_at, created_at, updated_at
             FROM scan_jobs WHERE status IN ('running', 'paused') ORDER BY created_at DESC LIMIT 1"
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
        let emb_str = encode_embedding_compact_str(embedding);
        conn.execute(
            "UPDATE assets SET embedding = ?1, updated_at = strftime(now(), '%Y-%m-%dT%H:%M:%SZ') WHERE path = ?2",
            params![emb_str, path],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_asset_embedding(&self, path: &str) -> Result<Vec<f32>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT COALESCE(embedding, '[]') FROM assets WHERE path = ?1")?;
        let mut rows = stmt.query(params![path])?;
        if let Some(row) = rows.next()? {
            let s: String = row.get(0)?;
            Ok(decode_embedding_compact_str(&s))
        } else {
            Ok(Vec::new())
        }
    }

    fn normalize_asset_prefix(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed == "/" {
            "/".to_string()
        } else {
            trimmed.trim_end_matches('/').to_string()
        }
    }

    fn asset_dir_prefix(norm: &str) -> String {
        if norm == "/" {
            "/".to_string()
        } else {
            format!("{}/", norm)
        }
    }

    /// 从 DuckDB 资产索引注销指定路径或目录前缀（同时清理关联 `asset_segments`）
    pub fn delete_assets_by_path_or_prefix(&self, target: &str, prefix_mode: bool) -> Result<usize> {
        let norm = Self::normalize_asset_prefix(target);
        if norm.is_empty() {
            return Ok(0);
        }
        let conn = self.lock_conn()?;
        let deleted = if prefix_mode {
            let dir_prefix = Self::asset_dir_prefix(&norm);
            conn.execute(
                "DELETE FROM asset_segments WHERE asset_path = ?1 OR starts_with(asset_path, ?2)",
                params![norm, dir_prefix],
            )?;
            conn.execute(
                "DELETE FROM assets WHERE path = ?1 OR starts_with(path, ?2)",
                params![norm, dir_prefix],
            )?
        } else {
            conn.execute(
                "DELETE FROM asset_segments WHERE asset_path = ?1",
                params![norm],
            )?;
            conn.execute("DELETE FROM assets WHERE path = ?1", params![norm])?
        };
        Ok(deleted)
    }

    /// 对指定扫描根下的库内资产做磁盘存在性差集清理（`keep_missing=false` 物理删除，否则标 `missing` 并清空向量与正文）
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
        let dir_prefix = Self::asset_dir_prefix(&norm);
        let conn = self.lock_conn()?;
        let stale_paths: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT path FROM assets WHERE path = ?1 OR starts_with(path, ?2)",
            )?;
            let mut rows = stmt.query(params![norm, dir_prefix])?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                let p: String = row.get(0)?;
                if !std::path::Path::new(&p).exists() {
                    out.push(p);
                }
            }
            out
        };
        if stale_paths.is_empty() {
            return Ok(0);
        }
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<usize> = (|| {
            let mut affected = 0usize;
            for p in &stale_paths {
                conn.execute(
                    "DELETE FROM asset_segments WHERE asset_path = ?1",
                    params![p],
                )?;
                affected += if keep_missing {
                    conn.execute(
                        "UPDATE assets SET status = 'missing', embedding = '[]', content_text = '', updated_at = strftime(now(), '%Y-%m-%dT%H:%M:%SZ') WHERE path = ?1",
                        params![p],
                    )?
                } else {
                    conn.execute("DELETE FROM assets WHERE path = ?1", params![p])?
                };
            }
            Ok(affected)
        })();
        match res {
            Ok(affected) => {
                conn.execute_batch("COMMIT;")?;
                Ok(affected)
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] prune_missing_assets ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::DuckDbStorageProvider;
    use crate::storage::{AssetRecord, AssetSegmentRecord, AssetSegmentStore};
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

    fn make_segment(asset_path: &str) -> AssetSegmentRecord {
        AssetSegmentRecord {
            id: uuid::Uuid::new_v4().to_string(),
            asset_path: asset_path.to_string(),
            segment_index: 0,
            segment_kind: "section".to_string(),
            locator: "L1".to_string(),
            title: Some("intro".to_string()),
            content_text: "hello".to_string(),
            semantic_summary: "summary".to_string(),
            entities_json: "[]".to_string(),
            modality: "text".to_string(),
            extraction_tier: "L1".to_string(),
            content_sha256: "abc".to_string(),
            embedding: vec![],
            updated_at: None,
        }
    }

    #[test]
    fn test_duckdb_delete_prefix_boundary_and_prune_missing() {
        let dir = tempdir().unwrap();
        let provider = DuckDbStorageProvider::open_in_memory().unwrap();

        let root_a = dir.path().join("a").join("b");
        let root_b = dir.path().join("a").join("b2");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();

        let keep_file = root_a.join("keep.md");
        let gone_del = root_a.join("gone_del.md");
        let gone_mark = root_a.join("gone_mark.md");
        let sibling_file = root_b.join("stay.md");
        std::fs::write(&keep_file, "keep").unwrap();
        std::fs::write(&gone_del, "gone").unwrap();
        std::fs::write(&gone_mark, "gone2").unwrap();
        std::fs::write(&sibling_file, "stay").unwrap();

        for p in [&keep_file, &gone_del, &gone_mark, &sibling_file] {
            let ps = p.to_string_lossy();
            provider.impl_upsert_asset(&make_asset(&ps, "active")).unwrap();
            provider.replace_asset_segments(&ps, &[make_segment(&ps)]).unwrap();
        }

        // keep_missing = true: 标记 missing 并清空 segment
        std::fs::remove_file(&gone_mark).unwrap();
        let marked = provider
            .prune_missing_assets_under_root(&root_a.to_string_lossy(), true)
            .unwrap();
        assert_eq!(marked, 1);
        let mark_rec = provider
            .impl_get_asset_by_path(&gone_mark.to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(mark_rec.status, "missing");
        assert!(provider
            .list_asset_segments(&gone_mark.to_string_lossy(), 10)
            .unwrap()
            .is_empty());

        // keep_missing = false: 物理删除 missing 资产及 segment
        std::fs::remove_file(&gone_del).unwrap();
        let pruned = provider
            .prune_missing_assets_under_root(&root_a.to_string_lossy(), false)
            .unwrap();
        assert_eq!(pruned, 2);
        assert!(provider
            .impl_get_asset_by_path(&gone_del.to_string_lossy())
            .unwrap()
            .is_none());
        assert!(provider
            .impl_get_asset_by_path(&keep_file.to_string_lossy())
            .unwrap()
            .is_some());
        assert!(provider
            .impl_get_asset_by_path(&sibling_file.to_string_lossy())
            .unwrap()
            .is_some());

        // 前缀注销边界安全：删除 /a/b 不误伤兄弟 /a/b2
        let removed = provider
            .delete_assets_by_path_or_prefix(&root_a.to_string_lossy(), true)
            .unwrap();
        assert_eq!(removed, 1);
        assert!(provider
            .list_asset_segments(&keep_file.to_string_lossy(), 10)
            .unwrap()
            .is_empty());
        assert!(provider
            .impl_get_asset_by_path(&sibling_file.to_string_lossy())
            .unwrap()
            .is_some());
        assert_eq!(
            provider
                .list_asset_segments(&sibling_file.to_string_lossy(), 10)
                .unwrap()
                .len(),
            1
        );
    }
}
