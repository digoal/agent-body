use std::sync::Arc;
use std::time::Instant;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use crate::storage::duckdb_provider::DuckDbStorageProvider;
use crate::storage::models::AuditEventRecord;
use crate::storage::spi::StorageProvider;

const SYNC_FETCH_CAP: usize = 500_000;
const SYNC_CHECKPOINT_CAP: usize = 10_000;
const SYNC_LEDGER_CAP: usize = 100_000;

fn warn_if_truncated(warnings: &mut Vec<String>, label: &str, count: usize, cap: usize) {
    if count >= cap {
        let msg = format!("{label}: fetched {count} rows (reached cap {cap}; results may be truncated)");
        eprintln!("[SyncPipeline][WARN] {msg}");
        warnings.push(msg);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub assets_synced: usize,
    pub changes_synced: usize,
    pub memories_synced: usize,
    pub fact_nodes_synced: usize,
    pub fact_edges_synced: usize,
    #[serde(default)]
    pub links_synced: usize,
    #[serde(default)]
    pub active_processes_synced: usize,
    #[serde(default)]
    pub body_checkpoints_synced: usize,
    #[serde(default)]
    pub audit_events_synced: usize,
    #[serde(default)]
    pub effectiveness_ledger_synced: usize,
    #[serde(default)]
    pub truncation_warnings: Vec<String>,
    pub duration_ms: u128,
}

/// 主存储 (SQLite / PG) → DuckDB 分析副本的同步管道
pub struct SyncPipeline {
    source: Arc<dyn StorageProvider>,
    target: Arc<DuckDbStorageProvider>,
}

impl SyncPipeline {
    pub fn new(source: Arc<dyn StorageProvider>, target: Arc<DuckDbStorageProvider>) -> Self {
        Self { source, target }
    }

    /// 执行全量同步（使用 DuckDB 原生 Appender + 单事务批量装载，保留真实历史 created_at 并更新水位线）
    pub fn sync_all(&self) -> Result<SyncReport> {
        use std::collections::HashSet;
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::LockDuckDbSync);
        let start = Instant::now();
        let now_str = chrono::Utc::now().to_rfc3339();

        let mut truncation_warnings = Vec::new();
        let assets = self.source.list_assets(SYNC_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "assets", assets.len(), SYNC_FETCH_CAP);
        let asset_ts = self.source.list_created_at_map("assets").unwrap_or_default();
        let asset_embeddings: std::collections::HashMap<String, String> = assets
            .iter()
            .filter_map(|a| {
                let emb = self.source.get_asset_embedding(&a.path).ok()?;
                if emb.is_empty() {
                    return None;
                }
                Some((
                    a.path.clone(),
                    crate::storage::embedding_codec::encode_embedding_compact_str(&emb),
                ))
            })
            .collect();
        let changes = self.source.list_changes(SYNC_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "changes", changes.len(), SYNC_FETCH_CAP);
        let memories = self.source.list_all_memories(SYNC_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "memories", memories.len(), SYNC_FETCH_CAP);
        let mem_ts = self.source.list_created_at_map("memories").unwrap_or_default();
        let mem_sensitive: std::collections::HashMap<String, bool> = {
            let any_src: &dyn std::any::Any = self.source.as_ref();
            if let Some(sp) = any_src.downcast_ref::<crate::storage::sqlite_provider::SqliteStorageProvider>() {
                sp.list_memory_sensitive_map().unwrap_or_default()
            } else if let Some(dp) = any_src.downcast_ref::<DuckDbStorageProvider>() {
                dp.list_memory_sensitive_map().unwrap_or_default()
            } else if let Some(pp) = any_src.downcast_ref::<crate::storage::pg_provider::PgStorageProvider>() {
                pp.list_memory_sensitive_map().unwrap_or_default()
            } else {
                std::collections::HashMap::new()
            }
        };
        let nodes = self.source.list_all_fact_nodes(SYNC_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "fact_nodes", nodes.len(), SYNC_FETCH_CAP);
        let node_embeddings: std::collections::HashMap<String, String> = nodes
            .iter()
            .filter_map(|n| {
                let emb = self.source.get_fact_node_embedding(&n.id).ok()?;
                if emb.is_empty() {
                    return None;
                }
                Some((
                    n.id.clone(),
                    crate::storage::embedding_codec::encode_embedding_compact_str(&emb),
                ))
            })
            .collect();
        let edges = self.source.list_all_fact_edges(SYNC_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "fact_edges", edges.len(), SYNC_FETCH_CAP);
        let links = self.source.list_all_links(SYNC_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "links", links.len(), SYNC_FETCH_CAP);
        let procs = self.source.list_active_processes()?;
        let checkpoints = self.source.list_body_checkpoints(None, SYNC_CHECKPOINT_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "body_checkpoints", checkpoints.len(), SYNC_CHECKPOINT_CAP);
        let audits = crate::storage::canonical::load_canonical_audit_events(
            self.source.as_ref(),
        )?
        .into_iter()
        .map(|payload| payload.audit_record)
        .collect::<Vec<_>>();
        let ledger_events = self
            .source
            .query_effectiveness_ledger("all", None, SYNC_LEDGER_CAP)?
            .recent_events;
        warn_if_truncated(&mut truncation_warnings, "effectiveness_ledger", ledger_events.len(), SYNC_LEDGER_CAP);

        let conn_arc = self.target.conn();
        let conn = conn_arc
            .lock()
            .map_err(|e| anyhow::anyhow!("DuckDB 连接锁异常: {}", e))?;

        conn.execute_batch("BEGIN TRANSACTION;")?;

        struct SyncCounts {
            assets: usize,
            changes: usize,
            memories: usize,
            nodes: usize,
            edges: usize,
            links: usize,
            procs: usize,
            checkpoints: usize,
            audits: usize,
            ledger: usize,
        }

        let write_res: Result<SyncCounts> = (|| {
            conn.execute_batch(
                "DELETE FROM assets;
                 DELETE FROM changes;
                 DELETE FROM memories;
                 DELETE FROM fact_nodes;
                 DELETE FROM fact_edges;
                 DELETE FROM links;
                 DELETE FROM active_processes;
                 DELETE FROM body_checkpoints;
                 DELETE FROM audit_events;
                 DELETE FROM effectiveness_ledger;",
            )?;
            // 1. assets (19 cols, content_text 分析镜像不落正文)
            let mut assets_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(assets.len());
                let mut seen_paths = HashSet::with_capacity(assets.len());
                let mut app = conn.appender("assets")?;
                for a in &assets {
                    if !seen_ids.insert(a.id.as_str()) || !seen_paths.insert(a.path.as_str()) {
                        continue;
                    }
                    let desc_kv = serde_json::to_string(&a.desc_kv).unwrap_or_else(|_| "{}".into());
                    let tags = serde_json::to_string(&a.tags).unwrap_or_else(|_| "[]".into());
                    let created_ts = asset_ts.get(&a.id).map(String::as_str).unwrap_or(&now_str);
                    app.append_row(duckdb::params![
                        a.id,
                        a.path,
                        a.asset_type,
                        a.owner,
                        a.security_level,
                        a.scan_tier,
                        a.description,
                        desc_kv,
                        a.usage,
                        a.size_bytes,
                        a.file_count,
                        tags,
                        a.status,
                        asset_embeddings.get(&a.path).map(String::as_str).unwrap_or("[]"),
                        "",
                        now_str,
                        now_str,
                        created_ts,
                        now_str
                    ])?;
                    assets_synced += 1;
                }
                app.flush()?;
            }

            // 2. changes (8 cols)
            let mut changes_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(changes.len());
                let mut next_id: i64 = 1;
                let mut app = conn.appender("changes")?;
                for c in &changes {
                    let cid = match c.id {
                        Some(id) if seen_ids.insert(id) => {
                            if id >= next_id {
                                next_id = id + 1;
                            }
                            id
                        }
                        _ => {
                            while !seen_ids.insert(next_id) {
                                next_id += 1;
                            }
                            let id = next_id;
                            next_id += 1;
                            id
                        }
                    };
                    let details = serde_json::to_string(&c.details).unwrap_or_else(|_| "{}".into());
                    let created_at = c.created_at.as_deref().unwrap_or(&now_str);
                    app.append_row(duckdb::params![
                        cid,
                        c.change_type,
                        c.target,
                        c.description,
                        details,
                        c.source,
                        created_at,
                        c.source_session
                    ])?;
                    changes_synced += 1;
                }
                app.flush()?;
            }

            // 3. memories (25 cols: 保留 embedding、时间戳、sensitive、可信度与降级熔断契约)
            let mut memories_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(memories.len());
                let mut app = conn.appender("memories")?;
                for m in &memories {
                    if !seen_ids.insert(m.id.as_str()) {
                        continue;
                    }
                    let tags = serde_json::to_string(&m.tags).unwrap_or_else(|_| "[]".into());
                    let emb = serde_json::to_string(&m.embedding).unwrap_or_else(|_| "[]".into());
                    let refs = serde_json::to_string(&m.contradiction_refs).unwrap_or_else(|_| "[]".into());
                    let created_ts = mem_ts.get(&m.id).map(String::as_str).unwrap_or(&now_str);
                    let demote_count_i32 = m.demote_count.clamp(0, i32::MAX as i64) as i32;
                    app.append_row(duckdb::params![
                        m.id,
                        m.memory_type,
                        m.content,
                        m.summary,
                        m.source_agent,
                        m.source_session,
                        tags,
                        m.weight,
                        m.pinned,
                        m.status,
                        emb,
                        created_ts,
                        now_str,
                        m.last_accessed_at.as_deref(),
                        m.access_count.clamp(0, i32::MAX as i64) as i32,
                        mem_sensitive.get(&m.id).copied().unwrap_or(false),
                        m.provenance,
                        m.confidence as f64,
                        m.trust_level,
                        m.expires_at,
                        m.last_verified_at,
                        refs,
                        demote_count_i32,
                        m.demote_reason,
                        m.demoted_at
                    ])?;
                    memories_synced += 1;
                }
                app.flush()?;
            }

            // 4. fact_nodes (7 cols)
            let mut nodes_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(nodes.len());
                let mut app = conn.appender("fact_nodes")?;
                for n in &nodes {
                    if !seen_ids.insert(n.id.as_str()) {
                        continue;
                    }
                    let props = serde_json::to_string(&n.properties).unwrap_or_else(|_| "{}".into());
                    let updated = n.updated_at.as_deref().unwrap_or(&now_str);
                    app.append_row(duckdb::params![
                        n.id,
                        n.node_type,
                        n.name,
                        n.label,
                        props,
                        node_embeddings.get(&n.id).map(String::as_str).unwrap_or("[]"),
                        updated
                    ])?;
                    nodes_synced += 1;
                }
                app.flush()?;
            }

            // 5. fact_edges (10 cols)
            let mut edges_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(edges.len());
                let mut seen_tuples = HashSet::with_capacity(edges.len());
                let mut next_id: i64 = 1;
                let mut app = conn.appender("fact_edges")?;
                for e in &edges {
                    if !seen_tuples.insert((e.source_id.as_str(), e.target_id.as_str(), e.relation.as_str())) {
                        continue;
                    }
                    let eid = match e.id {
                        Some(id) if seen_ids.insert(id) => {
                            if id >= next_id {
                                next_id = id + 1;
                            }
                            id
                        }
                        _ => {
                            while !seen_ids.insert(next_id) {
                                next_id += 1;
                            }
                            let id = next_id;
                            next_id += 1;
                            id
                        }
                    };
                    let props = serde_json::to_string(&e.properties).unwrap_or_else(|_| "{}".into());
                    let updated = e.updated_at.as_deref().unwrap_or(&now_str);
                    app.append_row(duckdb::params![
                        eid,
                        e.source_id,
                        e.target_id,
                        e.relation,
                        props,
                        e.confidence,
                        e.evidence_tier,
                        e.weight,
                        e.direction_kind,
                        updated
                    ])?;
                    edges_synced += 1;
                }
                app.flush()?;
            }

            // 6. links (12 cols)
            let mut links_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(links.len());
                let mut seen_tuples = HashSet::with_capacity(links.len());
                let mut next_id: i64 = 1;
                let mut app = conn.appender("links")?;
                for l in &links {
                    if !seen_tuples.insert((
                        l.source_type.as_str(),
                        l.source_id.as_str(),
                        l.target_type.as_str(),
                        l.target_id.as_str(),
                        l.relation.as_str(),
                    )) {
                        continue;
                    }
                    let lid = match l.id {
                        Some(id) if seen_ids.insert(id) => {
                            if id >= next_id {
                                next_id = id + 1;
                            }
                            id
                        }
                        _ => {
                            while !seen_ids.insert(next_id) {
                                next_id += 1;
                            }
                            let id = next_id;
                            next_id += 1;
                            id
                        }
                    };
                    let prov = l.provenance.as_deref().unwrap_or("static_scan");
                    let created_at = l.created_at.as_deref().unwrap_or(&now_str);
                    app.append_row(duckdb::params![
                        lid,
                        l.source_type,
                        l.source_id,
                        l.target_type,
                        l.target_id,
                        l.relation,
                        l.confidence,
                        l.auto_discovered,
                        l.line_number,
                        l.snippet,
                        prov,
                        created_at
                    ])?;
                    links_synced += 1;
                }
                app.flush()?;
            }

            // 7. active_processes (13 cols)
            let mut active_processes_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(procs.len());
                let mut seen_pids = HashSet::with_capacity(procs.len());
                let mut app = conn.appender("active_processes")?;
                for p in &procs {
                    if !seen_ids.insert(p.id.as_str()) || !seen_pids.insert(p.pid) {
                        continue;
                    }
                    let ports = serde_json::to_string(&p.listening_ports).unwrap_or_else(|_| "[]".into());
                    app.append_row(duckdb::params![
                        p.id,
                        p.pid as i32,
                        p.name,
                        p.command,
                        p.owner,
                        p.associated_path,
                        ports,
                        p.status,
                        p.cpu_pct,
                        p.mem_bytes as i64,
                        p.gpu_allocated_mb as i32,
                        p.started_at,
                        now_str
                    ])?;
                    active_processes_synced += 1;
                }
                app.flush()?;
            }

            // 8. body_checkpoints (20 cols)
            let mut body_checkpoints_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(checkpoints.len());
                let mut app = conn.appender("body_checkpoints")?;
                for cp in &checkpoints {
                    if !seen_ids.insert(cp.checkpoint_id.as_str()) {
                        continue;
                    }
                    let active_files = serde_json::to_string(&cp.active_files).unwrap_or_else(|_| "[]".into());
                    let active_locks = serde_json::to_string(&cp.active_locks).unwrap_or_else(|_| "[]".into());
                    let verified_facts = serde_json::to_string(&cp.verified_facts).unwrap_or_else(|_| "[]".into());
                    let open_blockers = serde_json::to_string(&cp.open_blockers).unwrap_or_else(|_| "[]".into());
                    app.append_row(duckdb::params![
                        cp.checkpoint_id,
                        cp.body_id,
                        cp.from_brain,
                        cp.session_id,
                        cp.goal_summary,
                        active_files,
                        active_locks,
                        verified_facts,
                        open_blockers,
                        cp.next_step_hint,
                        cp.token_budget as i32,
                        cp.status,
                        cp.evidence_sha256,
                        cp.created_at,
                        cp.resumed_by_brain,
                        cp.resumed_at,
                        cp.tx_epoch,
                        cp.fast_weight_snapshot_id,
                        cp.fast_weight_base_model,
                        cp.workspace_root
                    ])?;
                    body_checkpoints_synced += 1;
                }
                app.flush()?;
            }

            // 9. audit_events (17 cols)
            let mut audit_events_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(audits.len());
                let mut app = conn.appender("audit_events")?;
                for aud in &audits {
                    if !seen_ids.insert(aud.event_id.as_str()) {
                        continue;
                    }
                    let delta = serde_json::to_string(&aud.before_after_delta).unwrap_or_else(|_| "{}".into());
                    app.append_row(duckdb::params![
                        aud.event_id,
                        aud.trace_id,
                        aud.session_id,
                        aud.domain,
                        aud.actor_kind,
                        aud.actor_id,
                        aud.source_channel,
                        aud.category,
                        aud.action,
                        aud.target_type,
                        aud.target_id,
                        aud.concurrency_mode,
                        aud.outcome,
                        delta,
                        aud.elapsed_us,
                        aud.evidence_sha256,
                        aud.created_at
                    ])?;
                    audit_events_synced += 1;
                }
                app.flush()?;
            }

            // 10. effectiveness_ledger (16 cols)
            let mut effectiveness_ledger_synced = 0usize;
            {
                let mut seen_ids = HashSet::with_capacity(ledger_events.len());
                let mut app = conn.appender("effectiveness_ledger")?;
                for ev in &ledger_events {
                    if !seen_ids.insert(ev.event_id.as_str()) {
                        continue;
                    }
                    app.append_row(duckdb::params![
                        ev.event_id,
                        ev.session_id,
                        ev.source_channel,
                        ev.tool_or_action,
                        ev.provenance_rule,
                        ev.baseline_tokens,
                        ev.body_tokens,
                        ev.tokens_saved,
                        ev.baseline_rounds,
                        ev.body_rounds,
                        ev.rounds_saved,
                        ev.hazard_intercepted,
                        ev.noise_blocked,
                        ev.elapsed_us,
                        ev.evidence_summary,
                        ev.created_at
                    ])?;
                    effectiveness_ledger_synced += 1;
                }
                app.flush()?;
            }

            // 11. 写入 sync_watermarks 水位线追踪记录
            let watermarks = [
                ("assets", assets_synced),
                ("changes", changes_synced),
                ("memories", memories_synced),
                ("fact_nodes", nodes_synced),
                ("fact_edges", edges_synced),
                ("links", links_synced),
                ("active_processes", active_processes_synced),
                ("body_checkpoints", body_checkpoints_synced),
                ("audit_events", audit_events_synced),
                ("effectiveness_ledger", effectiveness_ledger_synced),
            ];
            for (table_name, rows) in watermarks {
                conn.execute(
                    "INSERT INTO sync_watermarks (table_name, last_sync_ts, synced_rows, updated_at)
                     VALUES (?1, ?2, ?3, ?2)
                     ON CONFLICT(table_name) DO UPDATE SET
                        last_sync_ts = excluded.last_sync_ts,
                        synced_rows = excluded.synced_rows,
                        updated_at = excluded.updated_at",
                    duckdb::params![table_name, now_str, rows as i64],
                )?;
            }

            Ok(SyncCounts {
                assets: assets_synced,
                changes: changes_synced,
                memories: memories_synced,
                nodes: nodes_synced,
                edges: edges_synced,
                links: links_synced,
                procs: active_processes_synced,
                checkpoints: body_checkpoints_synced,
                audits: audit_events_synced,
                ledger: effectiveness_ledger_synced,
            })
        })();

        let counts = match write_res {
            Ok(counts) => {
                conn.execute_batch("COMMIT;")?;
                counts
            }
            Err(e) => {
                if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[SyncPipeline][WARN] sync_all ROLLBACK 失败: {}", rb_err);
                }
                return Err(e);
            }
        };

        let duration_ms = start.elapsed().as_millis();
        Ok(SyncReport {
            assets_synced: counts.assets,
            changes_synced: counts.changes,
            memories_synced: counts.memories,
            fact_nodes_synced: counts.nodes,
            fact_edges_synced: counts.edges,
            links_synced: counts.links,
            active_processes_synced: counts.procs,
            body_checkpoints_synced: counts.checkpoints,
            audit_events_synced: counts.audits,
            effectiveness_ledger_synced: counts.ledger,
            truncation_warnings,
            duration_ms,
        })
    }

    /// 轻量单表同步：仅通过 DuckDB Appender 装载双域审计表（< 20ms）
    pub fn sync_audit_events_only(&self) -> Result<usize> {
        let audits = crate::storage::canonical::load_canonical_audit_events(
            self.source.as_ref(),
        )?
        .into_iter()
        .map(|payload| payload.audit_record)
        .collect::<Vec<_>>();
        self.sync_audit_records_only(&audits)
    }

    pub fn sync_audit_records_only(&self, audits: &[AuditEventRecord]) -> Result<usize> {
        use std::collections::HashSet;
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::LockDuckDbSync);
        let conn_arc = self.target.conn();
        let conn = conn_arc
            .lock()
            .map_err(|e| anyhow::anyhow!("DuckDB 连接锁异常: {}", e))?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let mut synced = 0usize;
        let res: Result<()> = (|| {
            conn.execute_batch("DELETE FROM audit_events;")?;
            let mut seen_ids = HashSet::with_capacity(audits.len());
            let mut app = conn.appender("audit_events")?;
            for aud in audits {
                if !seen_ids.insert(aud.event_id.as_str()) {
                    continue;
                }
                let delta = serde_json::to_string(&aud.before_after_delta).unwrap_or_else(|_| "{}".into());
                app.append_row(duckdb::params![
                    aud.event_id,
                    aud.trace_id,
                    aud.session_id,
                    aud.domain,
                    aud.actor_kind,
                    aud.actor_id,
                    aud.source_channel,
                    aud.category,
                    aud.action,
                    aud.target_type,
                    aud.target_id,
                    aud.concurrency_mode,
                    aud.outcome,
                    delta,
                    aud.elapsed_us,
                    aud.evidence_sha256,
                    aud.created_at
                ])?;
                synced += 1;
            }
            app.flush()?;
            let now_str = chrono::Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO sync_watermarks (table_name, last_sync_ts, synced_rows, updated_at)
                 VALUES ('audit_events', ?1, ?2, ?1)
                 ON CONFLICT(table_name) DO UPDATE SET
                    last_sync_ts = excluded.last_sync_ts,
                    synced_rows = excluded.synced_rows,
                    updated_at = excluded.updated_at",
                duckdb::params![now_str, synced as i64],
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(synced)
            }
            Err(e) => {
                if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[SyncPipeline][WARN] sync_audit_events_only ROLLBACK 失败: {}", rb_err);
                }
                Err(e)
            }
        }
    }
}
