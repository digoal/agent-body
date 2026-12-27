use std::time::Instant;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use crate::storage::Storage;

const MIGRATION_FETCH_CAP: usize = 1_000_000;
const MIGRATION_SUB_CAP: usize = 100_000;

fn warn_if_truncated(warnings: &mut Vec<String>, label: &str, count: usize, cap: usize) {
    if count >= cap {
        let msg = format!("{label}: fetched {count} rows (reached cap {cap}; results may be truncated)");
        eprintln!("[StorageMigrator][WARN] {msg}");
        warnings.push(msg);
    }
}

/// 跨存储后端数据迁移报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationReport {
    pub source_provider: String,
    pub target_provider: String,
    pub placement_rules_migrated: usize,
    pub scan_policies_migrated: usize,
    pub assets_migrated: usize,
    #[serde(default)]
    pub asset_embeddings_migrated: usize,
    #[serde(default)]
    pub asset_segments_migrated: usize,
    pub active_processes_migrated: usize,
    pub memories_migrated: usize,
    pub changes_migrated: usize,
    pub links_migrated: usize,
    pub scan_jobs_migrated: usize,
    pub fact_nodes_migrated: usize,
    #[serde(default)]
    pub fact_node_embeddings_migrated: usize,
    pub fact_edges_migrated: usize,
    #[serde(default)]
    pub audit_events_migrated: usize,
    #[serde(default)]
    pub kernel_events_migrated: usize,
    #[serde(default)]
    pub body_checkpoints_migrated: usize,
    #[serde(default)]
    pub coordination_locks_migrated: usize,
    #[serde(default)]
    pub lock_wait_queue_migrated: usize,
    #[serde(default)]
    pub mcp_catalog_migrated: usize,
    #[serde(default)]
    pub skills_catalog_migrated: usize,
    #[serde(default)]
    pub external_services_migrated: usize,
    #[serde(default)]
    pub benchmark_runs_migrated: usize,
    #[serde(default)]
    pub effectiveness_ledger_migrated: usize,
    #[serde(default)]
    pub mesh_dialogues_migrated: usize,
    #[serde(default)]
    pub mesh_transfers_migrated: usize,
    #[serde(default)]
    pub agent_artifacts_migrated: usize,
    #[serde(default)]
    pub truncation_warnings: Vec<String>,
    pub duration_ms: u128,
}

/// 跨存储引擎热迁移器 (Storage Migrator)
/// 支撑在 SQLite、PostgreSQL 及 DuckDB 间无损双向迁移全量实体、向量、切片、图谱、注册表与规范事件数据。
///
/// 刻意跳过的表及策略说明：
/// - `semantic_dictionary`（词典派生索引，按目标库重建）、`config`（本机配置表）及 `*_fts`（派生全文虚表）：按目标库本地重建或运行态生成，刻意不迁移；
/// - 4 张历史退役超图表（`fact_frames`、`fact_frame_roles`、`graph_merge_lineage`、`graph_neg_cache`）已于 schema reconciler v10 中移除。
pub struct StorageMigrator;

impl StorageMigrator {
    /// 执行两个存储提供者之间的全量数据热迁移（幂等可重入）
    pub fn migrate(source: &Storage, target: &Storage) -> Result<MigrationReport> {
        let start = Instant::now();
        let mut truncation_warnings = Vec::new();

        // 确保目标库已完成 Schema 初始化
        target.init_schema().context("初始化目标库Schema失败")?;

        // 1. 迁移 Placement Rules
        let rules = source.get_placement_rules()?;
        let mut rules_count = 0;
        for rule in &rules {
            target.insert_placement_rule(rule)?;
            rules_count += 1;
        }

        // 2. 迁移扫描策略 (覆盖含用户自定义的 Scan Policies)
        let policies = source.get_scan_policies()?;
        let mut policies_count = 0;
        for policy in &policies {
            target.upsert_scan_policy(policy)?;
            policies_count += 1;
        }

        // 3. 迁移 Assets (全量资产与元数据 + 非空向量 + 内容级切片 asset_segments)
        let assets = source.list_assets(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "assets", assets.len(), MIGRATION_FETCH_CAP);
        let mut assets_count = 0;
        let mut asset_embeddings_count = 0;
        let mut asset_segments_count = 0;
        for asset in &assets {
            target.upsert_asset(asset)?;
            assets_count += 1;
            if let Ok(Some(ct)) = source.get_asset_content(&asset.path) {
                if !ct.is_empty() {
                    target.update_asset_content(&asset.path, &ct)?;
                }
            }
            let emb = source.get_asset_embedding(&asset.path)?;
            if !emb.is_empty() {
                target.update_asset_embedding(&asset.path, &emb)?;
                asset_embeddings_count += 1;
            }
            let segs = source.list_asset_segments(&asset.path, MIGRATION_SUB_CAP)?;
            warn_if_truncated(&mut truncation_warnings, "asset_segments", segs.len(), MIGRATION_SUB_CAP);
            if !segs.is_empty() {
                asset_segments_count += target.replace_asset_segments(&asset.path, &segs)?;
            }
        }

        // 4. 迁移 Active Processes
        let procs = source.list_active_processes()?;
        let procs_count = procs.len();
        if !procs.is_empty() {
            target.replace_active_processes(&procs)?;
        }

        // 5. 迁移 Memories (全状态记忆含 archived/outdated 与向量)
        let memories = source.list_all_memories(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "memories", memories.len(), MIGRATION_FETCH_CAP);
        let mut memories_count = 0;
        for mem in &memories {
            target.insert_memory(mem)?;
            memories_count += 1;
        }

        // 6. 迁移 Changes (变更审计轨迹，按内容键去重以保障重复迁移幂等)
        let changes = source.list_changes(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "changes", changes.len(), MIGRATION_FETCH_CAP);
        let existing_changes: std::collections::HashSet<(String, String, Option<String>, String)> = target
            .list_changes(MIGRATION_FETCH_CAP)?
            .into_iter()
            .map(|c| (c.change_type, c.target, c.description, c.source))
            .collect();
        let mut changes_count = 0;
        for change in &changes {
            let key = (
                change.change_type.clone(),
                change.target.clone(),
                change.description.clone(),
                change.source.clone(),
            );
            if !existing_changes.contains(&key) {
                target.record_change(change)?;
                changes_count += 1;
            }
        }

        // 7. 迁移 Links (关联网络与行号溯源)
        let links = source.list_all_links(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "links", links.len(), MIGRATION_FETCH_CAP);
        let mut links_count = 0;
        for link in &links {
            target.add_link(link)?;
            links_count += 1;
        }

        // 8. 迁移 Scan Jobs (断点断续作业)
        let jobs = source.list_scan_jobs(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "scan_jobs", jobs.len(), MIGRATION_FETCH_CAP);
        let mut jobs_count = 0;
        for job in &jobs {
            if target.get_scan_job(&job.id)?.is_some() {
                target.update_scan_job(job)?;
            } else {
                target.create_scan_job(job)?;
            }
            jobs_count += 1;
        }

        // 9. 迁移 Fact Graph Nodes & Edges (宿主机属性图 + 非空向量)
        let nodes = source.list_all_fact_nodes(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "fact_nodes", nodes.len(), MIGRATION_FETCH_CAP);
        let mut nodes_count = 0;
        let mut node_embeddings_count = 0;
        for node in &nodes {
            target.upsert_fact_node(node)?;
            nodes_count += 1;
            let emb = source.get_fact_node_embedding(&node.id)?;
            if !emb.is_empty() {
                target.update_fact_node_embedding(&node.id, &emb)?;
                node_embeddings_count += 1;
            }
        }

        let edges = source.list_all_fact_edges(MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "fact_edges", edges.len(), MIGRATION_FETCH_CAP);
        let mut edges_count = 0;
        for edge in &edges {
            target.upsert_fact_edge(edge)?;
            edges_count += 1;
        }

        // 10. 迁移 Audit Events (双域全链路行为审计事件)
        let audits = source.query_audit_events(&crate::storage::models::AuditQueryFilter {
            limit: MIGRATION_SUB_CAP,
            ..Default::default()
        })?;
        warn_if_truncated(&mut truncation_warnings, "audit_events", audits.len(), MIGRATION_SUB_CAP);
        let mut audit_count = 0;
        for aud in &audits {
            target.insert_audit_event(aud)?;
            audit_count += 1;
        }

        let canonical_events = source
            .provider()
            .event_query(&crate::storage::EventQueryFilter {
                limit: 0,
                ..Default::default()
            })?
            .into_iter()
            .filter(|event| event.event_id != "canonical:audit:backfill:v1")
            .collect::<Vec<_>>();
        let target_events = target.provider().event_query(
            &crate::storage::EventQueryFilter {
                limit: 0,
                ..Default::default()
            },
        )?;
        let mut target_event_map: std::collections::HashMap<String, _> = target_events
            .into_iter()
            .map(|event| (event.event_id.clone(), event))
            .collect();
        let mut kernel_event_count = 0usize;
        for event in canonical_events {
            match target_event_map.get(&event.event_id) {
                Some(existing) if existing != &event => {
                    anyhow::bail!("跨库迁移规范事件内容冲突: {}", event.event_id)
                }
                Some(_) => {}
                None => {
                    target.provider().event_append(&event.stream, &event)?;
                    target_event_map.insert(event.event_id.clone(), event);
                    kernel_event_count += 1;
                }
            }
        }

        // 11. 迁移 Body Checkpoints (Agent 本体跨大脑连续性接力胶囊)
        let checkpoints = source.list_body_checkpoints(None, MIGRATION_SUB_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "body_checkpoints", checkpoints.len(), MIGRATION_SUB_CAP);
        let mut checkpoints_count = 0;
        for cp in &checkpoints {
            target.insert_body_checkpoint(cp)?;
            checkpoints_count += 1;
        }

        // 12. 迁移多 Agent 协作锁与等待队列
        let locks = source.list_coordination_locks(None)?;
        let mut locks_count = 0;
        for lock in &locks {
            if target.insert_coordination_lock(lock)? {
                locks_count += 1;
            }
        }

        let wait_entries = source.list_lock_wait_queue(None, None)?;
        let mut wait_count = 0;
        for entry in &wait_entries {
            target.enqueue_lock_wait(entry)?;
            wait_count += 1;
        }

        // 13. 迁移生态认知目录 (MCP / Skills / External Services)
        let mcps = source.list_mcp_catalog()?;
        let mut mcp_count = 0;
        for rec in &mcps {
            target.upsert_mcp_catalog(rec)?;
            mcp_count += 1;
        }

        let skills = source.list_skills_catalog()?;
        let mut skills_count = 0;
        for rec in &skills {
            target.upsert_skill_catalog(rec)?;
            skills_count += 1;
        }

        let ext_svcs = source.list_external_services(None)?;
        let mut ext_svc_count = 0;
        for rec in &ext_svcs {
            target.upsert_external_service(rec)?;
            ext_svc_count += 1;
        }

        // 14. 迁移 Benchmark Runs (含性能快照/报告内部元数据) 与效能存证账本
        let runs = source.list_all_benchmark_runs(MIGRATION_SUB_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "benchmark_runs", runs.len(), MIGRATION_SUB_CAP);
        let mut runs_count = 0;
        for run in &runs {
            target.insert_benchmark_run(run)?;
            runs_count += 1;
        }

        let ledger = source.query_effectiveness_ledger("all", None, MIGRATION_SUB_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "effectiveness_ledger", ledger.recent_events.len(), MIGRATION_SUB_CAP);
        let mut ledger_count = 0;
        for ev in &ledger.recent_events {
            target.insert_effectiveness_event(ev)?;
            ledger_count += 1;
        }

        // 15. 迁移联邦网格跨机对话与沙盒文件投递记录
        let dialogues = source.list_mesh_dialogues(MIGRATION_SUB_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "mesh_dialogues", dialogues.len(), MIGRATION_SUB_CAP);
        let mut dialogues_count = 0;
        for dlg in &dialogues {
            target.insert_mesh_dialogue(dlg)?;
            dialogues_count += 1;
        }

        let transfers = source.list_mesh_transfers(MIGRATION_SUB_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "mesh_transfers", transfers.len(), MIGRATION_SUB_CAP);
        let mut transfers_count = 0;
        for tr in &transfers {
            target.insert_mesh_transfer(tr)?;
            transfers_count += 1;
        }

        // 16. 迁移多 Agent 沉淀资产统一注册表 (agent_artifacts)
        let artifacts = source.list_agent_artifacts(None, None, MIGRATION_FETCH_CAP)?;
        warn_if_truncated(&mut truncation_warnings, "agent_artifacts", artifacts.len(), MIGRATION_FETCH_CAP);
        let mut artifacts_count = 0usize;
        for art in &artifacts {
            target.upsert_agent_artifact(art)?;
            artifacts_count += 1;
        }

        let duration_ms = start.elapsed().as_millis();

        Ok(MigrationReport {
            source_provider: source.provider_name().to_string(),
            target_provider: target.provider_name().to_string(),
            placement_rules_migrated: rules_count,
            scan_policies_migrated: policies_count,
            assets_migrated: assets_count,
            asset_embeddings_migrated: asset_embeddings_count,
            asset_segments_migrated: asset_segments_count,
            active_processes_migrated: procs_count,
            memories_migrated: memories_count,
            changes_migrated: changes_count,
            links_migrated: links_count,
            scan_jobs_migrated: jobs_count,
            fact_nodes_migrated: nodes_count,
            fact_node_embeddings_migrated: node_embeddings_count,
            fact_edges_migrated: edges_count,
            audit_events_migrated: audit_count,
            kernel_events_migrated: kernel_event_count,
            body_checkpoints_migrated: checkpoints_count,
            coordination_locks_migrated: locks_count,
            lock_wait_queue_migrated: wait_count,
            mcp_catalog_migrated: mcp_count,
            skills_catalog_migrated: skills_count,
            external_services_migrated: ext_svc_count,
            benchmark_runs_migrated: runs_count,
            effectiveness_ledger_migrated: ledger_count,
            mesh_dialogues_migrated: dialogues_count,
            mesh_transfers_migrated: transfers_count,
            agent_artifacts_migrated: artifacts_count,
            truncation_warnings,
            duration_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::*;
    use std::sync::Arc;
    use crate::storage::pg_provider::PgStorageProvider;

    #[test]
    fn test_storage_migration_sqlite_to_sqlite() {
        let src = Storage::open_in_memory().expect("src in memory");
        let dst = Storage::open_in_memory().expect("dst in memory");

        // 注入源端数据
        let asset = AssetRecord {
            id: "mig-test-asset".to_string(),
            path: "/root/new/shared_proj/migration_target".to_string(),
            asset_type: "script".to_string(),
            owner: "user:digoal".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("迁移测试脚本".to_string()),
            desc_kv: serde_json::json!({"engine": "migration"}),
            usage: Some("cargo run".to_string()),
            size_bytes: Some(1024),
            file_count: Some(1),
            tags: vec!["migration".to_string()],
            status: "active".to_string(),
        };
        src.upsert_asset(&asset).expect("upsert asset");

        let node = FactNodeRecord {
            id: "service:mig_daemon".to_string(),
            node_type: "service".to_string(),
            name: "mig_daemon".to_string(),
            label: "迁移守护进程".to_string(),
            properties: serde_json::json!({"env": "test"}),
            updated_at: None,
        };
        src.upsert_fact_node(&node).expect("upsert fact node");

        let report = StorageMigrator::migrate(&src, &dst).expect("migrate");
        assert_eq!(report.source_provider, "sqlite");
        assert_eq!(report.target_provider, "sqlite");
        assert!(report.assets_migrated >= 1);
        assert!(report.fact_nodes_migrated >= 1);

        // 验证目标端
        let dst_asset = dst.get_asset_by_path("/root/new/shared_proj/migration_target")
            .expect("get dst asset")
            .expect("must exist in dst");
        assert_eq!(dst_asset.id, "mig-test-asset");

        let dst_node = dst.get_fact_node("service:mig_daemon")
            .expect("get dst node")
            .expect("must exist in dst");
        assert_eq!(dst_node.name, "mig_daemon");
    }

    #[test]
    fn test_storage_migration_preserves_target_quarantined_edge() {
        let src = Storage::open_in_memory().expect("src in memory");
        let dst = Storage::open_in_memory().expect("dst in memory");

        for db in [&src, &dst] {
            for id in ["service:a", "service:b"] {
                db.upsert_fact_node(&FactNodeRecord {
                    id: id.to_string(),
                    node_type: "service".to_string(),
                    name: id.to_string(),
                    label: id.to_string(),
                    properties: serde_json::json!({}),
                    updated_at: None,
                })
                .expect("upsert node");
            }
        }
        src.upsert_fact_edge(&FactEdgeRecord::new_explicit(
            "service:a",
            "service:b",
            "causes",
            serde_json::json!({"summary": "plain_src"}),
            0.9,
        ))
        .expect("src plain edge");
        dst.upsert_fact_edge(&FactEdgeRecord {
            id: None,
            source_id: "service:a".to_string(),
            target_id: "service:b".to_string(),
            relation: "causes".to_string(),
            properties: serde_json::json!({
                "epistemic_status": "quarantined",
                "evidence_alpha": 1.0,
                "evidence_beta": 4.0,
                "miss_count": 2,
                "evidence_history": [{"outcome": "refuted"}, {"outcome": "refuted"}]
            }),
            confidence: 0.2,
            evidence_tier: "L2_STRUCTURAL".to_string(),
            weight: 0.2,
            direction_kind: "claimed_causal_mechanism".to_string(),
            updated_at: None,
        })
        .expect("dst quarantined edge");

        StorageMigrator::migrate(&src, &dst).expect("migrate");
        let edges = dst.list_all_fact_edges(10).expect("list dst edges");
        assert_eq!(edges.len(), 1);
        assert!(edges[0].is_quarantined());
        assert_eq!(edges[0].properties.get("summary").and_then(|v| v.as_str()), Some("plain_src"));
        assert_eq!(edges[0].properties.get("miss_count").and_then(|v| v.as_u64()), Some(2));
        assert!((edges[0].confidence - 0.2).abs() < 1e-6);
    }

    #[test]
    fn test_storage_migration_sqlite_to_real_postgres() {
        let pg_url = std::env::var("AGENT_BODY_TEST_PG_URL")
            .unwrap_or_else(|_| "postgresql://postgres@127.0.0.1:5432/agent_body_test".to_string());
        let pg_provider = match PgStorageProvider::connect(&pg_url) {
            Ok(p) => p,
            Err(err) => {
                if std::env::var("AGENT_BODY_REQUIRE_PG").as_deref() == Ok("1") {
                    panic!("AGENT_BODY_REQUIRE_PG=1 但 PostgreSQL 不可达: {}", err);
                }
                eprintln!(
                    "[SKIP][PG] PostgreSQL unreachable: {} (set AGENT_BODY_REQUIRE_PG=1 to fail closed)",
                    err
                );
                return;
            }
        };
        let dst = Storage::new(Arc::new(pg_provider));
        let src = Storage::open_in_memory().expect("src in memory");

        let uid = uuid::Uuid::new_v4();
        let test_path = format!("/root/new/shared_proj/mig_pg_{}", uid);
        let asset = AssetRecord {
            id: format!("asset-{}", uid),
            path: test_path.clone(),
            asset_type: "project".to_string(),
            owner: "user:digoal".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("跨引擎热迁移测试库".to_string()),
            desc_kv: serde_json::json!({"test_id": uid.to_string()}),
            usage: Some("git status".to_string()),
            size_bytes: Some(2048),
            file_count: Some(5),
            tags: vec!["cross_engine".to_string(), "migration".to_string()],
            status: "active".to_string(),
        };
        src.upsert_asset(&asset).expect("upsert to sqlite src");

        let report = StorageMigrator::migrate(&src, &dst).expect("migrate sqlite -> pg");
        assert_eq!(report.source_provider, "sqlite");
        assert_eq!(report.target_provider, "postgres");
        assert!(report.assets_migrated >= 1);

        // 验证在真实 PostgreSQL 中检索该记录
        let fetched_pg = dst.get_asset_by_path(&test_path)
            .expect("fetch from pg")
            .expect("must exist in pg");
        assert_eq!(fetched_pg.id, format!("asset-{}", uid));
        assert_eq!(fetched_pg.owner, "user:digoal");
    }

    #[test]
    fn test_storage_migration_migrates_asset_segments_and_agent_artifacts() {
        let src = Storage::open_in_memory().expect("src sqlite");
        let asset_path = "/tmp/migration_seg_test/doc.md";
        src.upsert_asset(&AssetRecord {
            id: "mig-seg-asset".to_string(),
            path: asset_path.to_string(),
            asset_type: "document".to_string(),
            owner: "user:digoal".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("segment migration doc".to_string()),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(128),
            file_count: Some(1),
            tags: vec!["seg".to_string()],
            status: "active".to_string(),
        })
        .expect("upsert asset");

        let seg = AssetSegmentRecord {
            id: "seg-mig-1".to_string(),
            asset_path: asset_path.to_string(),
            segment_index: 0,
            segment_kind: "heading".to_string(),
            locator: "L1-L5".to_string(),
            title: Some("Intro".to_string()),
            content_text: "hello segment migration".to_string(),
            semantic_summary: "intro section".to_string(),
            entities_json: "[]".to_string(),
            modality: "text".to_string(),
            extraction_tier: "L1".to_string(),
            content_sha256: "abc123".to_string(),
            embedding: vec![0.1, 0.2, 0.3],
            updated_at: Some("2026-12-20T00:00:00Z".to_string()),
        };
        src.replace_asset_segments(asset_path, std::slice::from_ref(&seg))
            .expect("insert segment");

        let art = AgentArtifactRecord {
            id: "art-mig-1".to_string(),
            artifact_kind: "script".to_string(),
            canonical_name: "demo-migrator".to_string(),
            source_agent: "codex".to_string(),
            location: "/tmp/migration_seg_test/demo.sh".to_string(),
            description: "migration artifact".to_string(),
            content_sha256: "deadbeef".to_string(),
            listen_port: Some(8099),
            is_canonical: true,
            status: "active".to_string(),
            discovered_at: "2026-12-20T00:00:00Z".to_string(),
            updated_at: "2026-12-20T00:00:00Z".to_string(),
            metadata_json: serde_json::json!({"tier": "test"}),
        };
        src.upsert_agent_artifact(&art).expect("upsert artifact");

        // SQLite -> SQLite + idempotency
        let dst_sqlite = Storage::open_in_memory().expect("dst sqlite");
        let rep1 = StorageMigrator::migrate(&src, &dst_sqlite).expect("migrate sqlite->sqlite");
        assert!(rep1.asset_segments_migrated >= 1);
        assert!(rep1.agent_artifacts_migrated >= 1);
        let segs1 = dst_sqlite
            .list_asset_segments(asset_path, 10)
            .expect("list segs sqlite");
        assert_eq!(segs1.len(), 1);
        assert_eq!(segs1[0].id, seg.id);
        assert_eq!(segs1[0].content_text, seg.content_text);
        let arts1 = dst_sqlite
            .list_agent_artifacts(None, None, 10)
            .expect("list arts sqlite");
        assert_eq!(arts1.len(), 1);
        assert_eq!(arts1[0].id, art.id);
        assert_eq!(arts1[0].listen_port, Some(8099));

        let rep2 = StorageMigrator::migrate(&src, &dst_sqlite).expect("migrate idempotent");
        assert!(rep2.asset_segments_migrated >= 1);
        assert!(rep2.agent_artifacts_migrated >= 1);
        assert_eq!(
            dst_sqlite.list_asset_segments(asset_path, 10).expect("segs2").len(),
            1
        );
        assert_eq!(
            dst_sqlite.list_agent_artifacts(None, None, 10).expect("arts2").len(),
            1
        );

        // SQLite -> DuckDB
        let duck = crate::storage::duckdb_provider::DuckDbStorageProvider::open_in_memory()
            .expect("dst duckdb");
        let dst_duck = Storage::new(Arc::new(duck));
        let rep_duck = StorageMigrator::migrate(&src, &dst_duck).expect("migrate sqlite->duckdb");
        assert!(rep_duck.asset_segments_migrated >= 1);
        assert!(rep_duck.agent_artifacts_migrated >= 1);
        let segs_duck = dst_duck
            .list_asset_segments(asset_path, 10)
            .expect("list segs duck");
        assert_eq!(segs_duck.len(), 1);
        assert_eq!(segs_duck[0].content_text, seg.content_text);
        let arts_duck = dst_duck
            .list_agent_artifacts(None, None, 10)
            .expect("list arts duck");
        assert_eq!(arts_duck.len(), 1);
        assert_eq!(arts_duck[0].canonical_name, art.canonical_name);
    }
}
