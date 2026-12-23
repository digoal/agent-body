use std::sync::Arc;
use tempfile::tempdir;
use agent_body::storage::{
    AssetRecord, AuditEventRecord, AuditStore, BenchmarkStore, ChangeRecord, DuckDbAnalyticsEngine,
    DuckDbStorageProvider, FactNodeRecord, MemoryRecord, PlacementRule, Storage, StorageMigrator,
    SyncPipeline, AnalyticsProvider, StorageProvider,
};

fn record_canonical_audit(storage: &Storage, rec: &AuditEventRecord) {
    agent_body::storage::canonical::record_audit_event(
        storage.provider().as_ref(),
        rec,
        None,
    )
    .expect("record canonical audit");
    storage.insert_audit_event(rec).expect("project audit event");
}

#[test]
fn test_duckdb_provider_full_lifecycle_on_disk() {
    let tmp = tempdir().expect("tempdir");
    let db_path = tmp.path().join("test_lifecycle.duckdb");

    let provider = DuckDbStorageProvider::open(&db_path).expect("open duckdb on disk");
    assert_eq!(provider.provider_name(), "duckdb");

    // 1. Placement Rules
    let rules = provider.get_placement_rules().expect("get placement rules");
    assert!(rules.len() >= 8);

    // 2. Asset CRUD
    let asset = AssetRecord {
        id: "asset-duck-disk".to_string(),
        path: "/root/new/work/duck-disk-proj".to_string(),
        asset_type: "project".to_string(),
        owner: "user:digoal".to_string(),
        security_level: "internal".to_string(),
        scan_tier: "deep".to_string(),
        description: Some("持久化 DuckDB 测试资产".to_string()),
        desc_kv: serde_json::json!({"persistent": true}),
        usage: Some("验证磁盘文件落盘与读取".to_string()),
        size_bytes: Some(2048),
        file_count: Some(12),
        tags: vec!["disk".to_string(), "duckdb".to_string()],
        status: "active".to_string(),
    };
    provider.upsert_asset(&asset).expect("upsert asset");

    let fetched = provider.get_asset_by_path(&asset.path).expect("get").expect("found");
    assert_eq!(fetched.id, asset.id);
    assert_eq!(fetched.size_bytes, Some(2048));

    // 3. 全文匹配
    let fts_res = provider.search_assets_fts("持久化", 5).expect("fts");
    assert_eq!(fts_res.len(), 1);
    assert_eq!(fts_res[0].id, asset.id);
}

#[test]
fn test_duckdb_analytics_features() {
    let provider = DuckDbStorageProvider::open_in_memory().expect("open in memory");
    let recent_ts = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
    let old_ts = (chrono::Utc::now() - chrono::Duration::days(45)).to_rfc3339();

    // 插入测试变更记录（3 条近 1 天 + 1 条 45 天前历史记录）
    let changes = vec![
        ChangeRecord {
            id: None,
            change_type: "file_created".to_string(),
            target: "/root/new/work/proj_a/src/main.rs".to_string(),
            description: Some("create main".to_string()),
            details: serde_json::json!({}),
            source: "agent".to_string(),
            source_session: None,
            created_at: Some(recent_ts.clone()),
        },
        ChangeRecord {
            id: None,
            change_type: "file_modified".to_string(),
            target: "/root/new/work/proj_a/src/main.rs".to_string(),
            description: Some("edit main".to_string()),
            details: serde_json::json!({}),
            source: "agent".to_string(),
            source_session: None,
            created_at: Some(recent_ts.clone()),
        },
        ChangeRecord {
            id: None,
            change_type: "file_modified".to_string(),
            target: "/root/new/shared_proj/sec_scan/run.py".to_string(),
            description: Some("update scan".to_string()),
            details: serde_json::json!({}),
            source: "user".to_string(),
            source_session: None,
            created_at: Some(recent_ts),
        },
        ChangeRecord {
            id: None,
            change_type: "file_modified".to_string(),
            target: "/root/new/work/old_proj/legacy.rs".to_string(),
            description: Some("old edit beyond 30d window".to_string()),
            details: serde_json::json!({}),
            source: "agent".to_string(),
            source_session: None,
            created_at: Some(old_ts),
        },
    ];

    for c in &changes {
        provider.record_change(c).expect("record change");
    }

    let engine = DuckDbAnalyticsEngine::new(provider.conn());

    // 1. 变更热力图（30 天时间窗应过滤掉 45 天前记录）
    let heatmap = engine.changes_heatmap(30).expect("heatmap");
    assert!(!heatmap.is_empty(), "热力图应包含统计单元");
    let total_hits: usize = heatmap.iter().map(|h| h.change_count).sum();
    assert_eq!(total_hits, 3, "45 天前的变更记录不应进入 30 天热力图");

    // 2. 变更 Top-N（应过滤掉 45 天前记录）
    let top = engine.most_changed_assets(30, 5).expect("most changed");
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].target, "/root/new/work/proj_a/src/main.rs");
    assert_eq!(top[0].change_count, 2);
    assert!(top.iter().all(|t| t.target != "/root/new/work/old_proj/legacy.rs"));

    // 3. 事实图谱全景统计
    let node = FactNodeRecord {
        id: "node:proj_a".to_string(),
        node_type: "project".to_string(),
        name: "proj_a".to_string(),
        label: "项目A".to_string(),
        properties: serde_json::json!({}),
        updated_at: Some("2026-11-18T12:00:00Z".to_string()),
    };
    provider.upsert_fact_node(&node).expect("upsert node");

    let stats = engine.fact_graph_stats().expect("graph stats");
    assert_eq!(stats.total_nodes, 1);
    assert_eq!(stats.node_counts_by_type.get("project"), Some(&1));
}

#[test]
fn test_duckdb_parquet_export() {
    let tmp = tempdir().expect("tempdir");
    let parquet_path = tmp.path().join("assets.parquet");

    let provider = DuckDbStorageProvider::open_in_memory().expect("open in memory");
    let asset = AssetRecord {
        id: "asset-parquet-1".to_string(),
        path: "/root/new/skills/duck-skill".to_string(),
        asset_type: "skill".to_string(),
        owner: "user:digoal".to_string(),
        security_level: "internal".to_string(),
        scan_tier: "deep".to_string(),
        description: Some("测试导出 Parquet 文件".to_string()),
        desc_kv: serde_json::json!({"format": "parquet"}),
        usage: None,
        size_bytes: Some(512),
        file_count: Some(2),
        tags: vec!["parquet".to_string()],
        status: "active".to_string(),
    };
    provider.upsert_asset(&asset).expect("upsert asset");

    let engine = DuckDbAnalyticsEngine::new(provider.conn());
    let summary = engine.export_to_parquet("assets", parquet_path.to_str().unwrap())
        .expect("export to parquet");

    assert_eq!(summary.table, "assets");
    assert_eq!(summary.row_count, 1);
    assert!(summary.file_size_bytes > 0, "导出文件大小必须大于 0");
    assert!(
        std::path::Path::new(&summary.output_path).exists(),
        "实际导出文件必须在磁盘真实存在: {}",
        summary.output_path
    );
    match summary.format.as_str() {
        "parquet" => {
            assert!(parquet_path.exists(), "parquet 模式下目标 .parquet 文件必须存在");
            assert!(
                summary.fallback_warning.is_none(),
                "parquet 模式下不应包含降级告警"
            );
        }
        "csv" => {
            assert!(
                summary.output_path.ends_with(".csv"),
                "csv 降级模式下输出路径必须为 .csv: {}",
                summary.output_path
            );
            assert!(
                !parquet_path.exists(),
                "csv 降级模式下不得残留伪造的 .parquet 文件"
            );
            assert!(
                summary.fallback_warning.is_some(),
                "csv 降级模式下必须返回 fallback_warning"
            );
        }
        other => panic!("unexpected export format: {other}"),
    }
}

#[test]
fn test_storage_migration_sqlite_to_duckdb() {
    // 1. 创建源 SQLite
    let src = Storage::open_in_memory().expect("open sqlite in memory");
    let rule = PlacementRule {
        id: "rule-custom-1".to_string(),
        rule_name: "custom_rule".to_string(),
        pattern_type: "script".to_string(),
        target_base_dir: "/root/new/shared_proj/".to_string(),
        naming_pattern: Some("{name}/".to_string()),
        description: Some("自定义规则".to_string()),
        guideline: Some("无".to_string()),
        priority: 99,
    };
    src.insert_placement_rule(&rule).expect("insert rule to sqlite");

    let asset = AssetRecord {
        id: "asset-mig-1".to_string(),
        path: "/root/new/work/mig-test".to_string(),
        asset_type: "project".to_string(),
        owner: "user:digoal".to_string(),
        security_level: "internal".to_string(),
        scan_tier: "deep".to_string(),
        description: Some("迁移测试资产".to_string()),
        desc_kv: serde_json::json!({}),
        usage: None,
        size_bytes: Some(1024),
        file_count: Some(3),
        tags: vec!["mig".to_string()],
        status: "active".to_string(),
    };
    src.upsert_asset(&asset).expect("upsert asset to sqlite");

    // 2. 创建目标 DuckDB
    let dst_provider = DuckDbStorageProvider::open_in_memory().expect("open duckdb in memory");
    let dst = Storage::new(Arc::new(dst_provider.clone()));

    // 3. 执行热迁移
    let report = StorageMigrator::migrate(&src, &dst).expect("migrate sqlite -> duckdb");
    assert!(report.placement_rules_migrated >= 1);
    assert_eq!(report.assets_migrated, 1);

    // 4. 验证 DuckDB 中的数据
    let migrated_asset = dst.get_asset_by_path(&asset.path).expect("get").expect("found");
    assert_eq!(migrated_asset.id, asset.id);
    assert_eq!(migrated_asset.asset_type, "project");
}

#[test]
fn test_sync_pipeline_incremental() {
    let src = Storage::open_in_memory().expect("open sqlite");
    let dst_provider = DuckDbStorageProvider::open_in_memory().expect("open duckdb");

    let mem = MemoryRecord {
        provenance: "test:sync".to_string(),
        confidence: 0.9,
        trust_level: "medium".to_string(),
        expires_at: None,
        last_verified_at: None,
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
        id: "mem-sync-1".to_string(),
        memory_type: "experience".to_string(),
        content: "DuckDB 列存分析同步验证成功".to_string(),
        summary: Some("同步验证".to_string()),
        source_agent: Some("agent-antigravity".to_string()),
        source_session: Some("sess-1".to_string()),
        tags: vec!["sync".to_string()],
        weight: 1.0,
        pinned: false,
        status: "active".to_string(),
        embedding: vec![0.1, 0.2, 0.3],
    };
    src.insert_memory(&mem).expect("insert memory");

    let pipeline = SyncPipeline::new(src.provider().clone(), Arc::new(dst_provider.clone()));
    let rep = pipeline.sync_all().expect("sync all");
    assert_eq!(rep.memories_synced, 1);

    let search_res = dst_provider.search_memories_fts("列存分析", 5).expect("fts in duckdb");
    assert_eq!(search_res.len(), 1);
    assert_eq!(search_res[0].id, mem.id);
    assert_eq!(search_res[0].embedding, vec![0.1, 0.2, 0.3]);
}

#[test]
fn test_duckdb_provider_parity_rules_links_stale_emb_perf_sandbox() {
    use agent_body::storage::{
        AuditEventRecord, BenchmarkRunRecord, LinkRecord, ScanPolicy,
    };

    let tmp = tempdir().expect("tempdir");
    let db_path = tmp.path().join("parity.duckdb");

    {
        let provider = DuckDbStorageProvider::open(&db_path).expect("open 1");
        // 自定义覆写 rule-1 与 policy-1
        provider
            .insert_placement_rule(&PlacementRule {
                id: "rule-1".to_string(),
                rule_name: "shared_tools".to_string(),
                pattern_type: "script".to_string(),
                target_base_dir: "/custom/shared_proj/".to_string(),
                naming_pattern: Some("{name}/".to_string()),
                description: Some("custom desc".to_string()),
                guideline: None,
                priority: 5,
            })
            .expect("custom rule");
        provider
            .upsert_scan_policy(&ScanPolicy {
                id: "policy-1".to_string(),
                path_pattern: "/root/new/shared_proj/**".to_string(),
                tier: "restricted".to_string(),
                max_depth: 3,
                enable_fts: true,
                enable_vec: false,
                enable_graph: true,
                notes: Some("user tuned".to_string()),
            })
            .expect("custom policy");
    }

    // 再次打开同一磁盘 DuckDB（重跑 init），用户自定义的 rule-1 和 policy-1 绝不能被覆写
    let provider = DuckDbStorageProvider::open(&db_path).expect("reopen");
    let rules = provider.get_placement_rules().expect("rules");
    let r1 = rules.iter().find(|r| r.rule_name == "shared_tools").expect("rule-1");
    assert_eq!(r1.target_base_dir, "/custom/shared_proj/");
    let policies = provider.get_scan_policies().expect("policies");
    let p1 = policies
        .iter()
        .find(|p| p.path_pattern == "/root/new/shared_proj/**")
        .expect("policy-1");
    assert_eq!(p1.tier, "restricted");
    assert_eq!(p1.max_depth, 3);

    // add_link 去重（同一五元组两次写入合并为 1 条）
    let link = LinkRecord {
        id: None,
        source_type: "asset".to_string(),
        source_id: "/a.rs".to_string(),
        target_type: "asset".to_string(),
        target_id: "/b.rs".to_string(),
        relation: "depends_on".to_string(),
        confidence: 0.7,
        auto_discovered: true,
        line_number: Some(10),
        snippet: Some("use b;".to_string()),
        provenance: Some("static_scan".to_string()),
        created_at: None,
    };
    provider.add_link(&link).expect("link 1");
    let mut link2 = link.clone();
    link2.confidence = 0.99;
    provider.add_link(&link2).expect("link 2");
    let all_links = provider.list_all_links(20).expect("all links");
    assert_eq!(all_links.len(), 1);
    assert!((all_links[0].confidence - 0.99).abs() < 1e-4);

    // upsert_asset stale 清空向量
    let asset = AssetRecord {
        id: "duck-stale-1".to_string(),
        path: "/root/new/work/duck_stale".to_string(),
        asset_type: "project".to_string(),
        owner: "user:digoal".to_string(),
        security_level: "internal".to_string(),
        scan_tier: "deep".to_string(),
        description: Some("desc".to_string()),
        desc_kv: serde_json::json!({}),
        usage: None,
        size_bytes: None,
        file_count: None,
        tags: vec![],
        status: "active".to_string(),
    };
    provider.upsert_asset(&asset).expect("upsert");
    provider
        .update_asset_embedding(&asset.path, &[0.3, 0.7])
        .expect("update emb");
    let mut asset_stale = asset.clone();
    asset_stale.desc_kv = serde_json::json!({"embedding_status": "stale"});
    provider.upsert_asset(&asset_stale).expect("upsert stale");
    assert!(provider.get_asset_embedding(&asset.path).expect("emb").is_empty());

    // benchmark_runs perf:% 与 awr:% 过滤与 delete_bench_sandbox_records 清理 audit_events
    let perf_rec = BenchmarkRunRecord {
        run_id: "perf:snap:duck-1".to_string(),
        suite_name: "perf_internal".to_string(),
        git_commit: "c".to_string(),
        app_version: "0.4.0".to_string(),
        host_fingerprint: serde_json::json!({}),
        workload_count: 0,
        total_baseline_tokens: 0,
        total_body_tokens: 0,
        overall_token_savings_pct: 0.0,
        overall_speedup_factor: 1.0,
        total_hazards_intercepted: 0,
        total_noise_blocked: 0,
        sla_passed: true,
        results_json: serde_json::json!({}),
        report_sha256: "perf".to_string(),
        duration_ms: 0,
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    provider.insert_benchmark_run(&perf_rec).expect("insert perf");
    let legacy_awr = BenchmarkRunRecord {
        run_id: "awr:snap:duck-legacy".to_string(),
        suite_name: "awr_internal".to_string(),
        ..perf_rec.clone()
    };
    provider.insert_benchmark_run(&legacy_awr).expect("insert legacy awr");
    assert!(provider.list_benchmark_runs(10, false).expect("list").is_empty());
    assert_eq!(provider.list_benchmark_runs(10, true).expect("list all").len(), 2);
    assert!(provider.delete_benchmark_run("perf:snap:duck-1").expect("del perf"));
    assert!(provider.delete_benchmark_run("awr:snap:duck-legacy").expect("del legacy awr"));

    provider
        .insert_audit_event(&AuditEventRecord {
            event_id: "aud-bench-1".to_string(),
            trace_id: "tr-b".to_string(),
            session_id: "bench:sandbox-session".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "mcp_client".to_string(),
            actor_id: "bench".to_string(),
            source_channel: "bench".to_string(),
            category: "tool_call".to_string(),
            action: "bench_act".to_string(),
            target_type: "asset".to_string(),
            target_id: "bench:t1".to_string(),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 100,
            evidence_sha256: "a".repeat(64),
            created_at: chrono::Utc::now().to_rfc3339(),
        })
        .expect("insert bench audit");
    assert_eq!(provider.delete_bench_sandbox_records().expect("del sandbox"), 1);
    assert!(
        provider
            .query_audit_events(&Default::default())
            .expect("query")
            .is_empty()
    );
}

#[test]
fn test_sync_pipeline_timestamps_all_tables_olap_and_export() {
    use agent_body::storage::{
        ActiveProcessRecord, AuditEventRecord, BodyCheckpointRecord, LinkRecord,
        SqliteStorageProvider,
    };

    let sqlite_prov = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite mem"));
    let src = Storage::new(sqlite_prov.clone());

    let asset_recent = AssetRecord {
        id: "a-recent".to_string(),
        path: "/root/new/work/recent_proj".to_string(),
        asset_type: "project".to_string(),
        owner: "user:digoal".to_string(),
        security_level: "internal".to_string(),
        scan_tier: "deep".to_string(),
        description: Some("recent".to_string()),
        desc_kv: serde_json::json!({}),
        usage: None,
        size_bytes: Some(10),
        file_count: Some(1),
        tags: vec![],
        status: "active".to_string(),
    };
    let asset_old = AssetRecord {
        id: "a-old".to_string(),
        path: "/root/new/work/old_proj_40d".to_string(),
        ..asset_recent.clone()
    };
    src.upsert_asset(&asset_recent).expect("upsert recent");
    src.upsert_asset(&asset_old).expect("upsert old");

    let mem_archived_old = MemoryRecord {
        provenance: "unknown".to_string(),
        confidence: 0.0,
        trust_level: "low".to_string(),
        expires_at: None,
        last_verified_at: None,
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
        id: "m-old-arch".to_string(),
        memory_type: "fact".to_string(),
        content: "40 天前已归档的历史记忆".to_string(),
        summary: None,
        source_agent: None,
        source_session: None,
        tags: vec![],
        weight: 0.5,
        pinned: false,
        status: "archived".to_string(),
        embedding: vec![0.4, 0.6],
    };
    src.insert_memory(&mem_archived_old).expect("insert mem");

    let old_iso = (chrono::Utc::now() - chrono::Duration::days(40)).to_rfc3339();
    {
        let conn_arc = sqlite_prov.conn();
        let conn = conn_arc.lock().expect("lock sqlite");
        conn.execute(
            "UPDATE assets SET created_at = ?1 WHERE id = 'a-old'",
            rusqlite::params![old_iso],
        )
        .expect("backdate asset");
        conn.execute(
            "UPDATE memories SET created_at = ?1 WHERE id = 'm-old-arch'",
            rusqlite::params![old_iso],
        )
        .expect("backdate memory");
    }

    src.add_link(&LinkRecord {
        id: None,
        source_type: "asset".to_string(),
        source_id: asset_recent.path.clone(),
        target_type: "asset".to_string(),
        target_id: asset_old.path.clone(),
        relation: "references".to_string(),
        confidence: 0.9,
        auto_discovered: true,
        line_number: Some(12),
        snippet: None,
        provenance: Some("static_scan".to_string()),
        created_at: None,
    })
    .expect("add link");
    src.replace_active_processes(&[ActiveProcessRecord {
        id: "proc-1".to_string(),
        pid: 4242,
        name: "worker".to_string(),
        command: "worker --port 8080".to_string(),
        owner: "digoal".to_string(),
        associated_path: Some("/root/new/work/recent_proj".to_string()),
        listening_ports: vec![8080],
        status: "running".to_string(),
        cpu_pct: 1.5,
        mem_bytes: 1024 * 1024,
        gpu_allocated_mb: 0,
        started_at: None,
    }])
    .expect("replace procs");
    src.insert_body_checkpoint(&BodyCheckpointRecord {
        checkpoint_id: "cp-sync-1".to_string(),
        body_id: "body-1".to_string(),
        from_brain: "codex".to_string(),
        session_id: "sess-cp".to_string(),
        goal_summary: "verify sync".to_string(),
        active_files: vec!["src/main.rs".to_string()],
        active_locks: vec![],
        verified_facts: vec![],
        open_blockers: vec![],
        next_step_hint: "next".to_string(),
        token_budget: 200,
        status: "active".to_string(),
        evidence_sha256: "c".repeat(64),
        created_at: chrono::Utc::now().to_rfc3339(),
        resumed_by_brain: None,
        resumed_at: None,
        tx_epoch: 0,
        fast_weight_snapshot_id: None,
        fast_weight_base_model: None,
        workspace_root: None,
    })
    .expect("insert cp");

    for us in [100i64, 200, 300, 900] {
        record_canonical_audit(
            &src,
            &AuditEventRecord {
                event_id: format!("aud-{}", us),
                trace_id: "tr-sync".to_string(),
                session_id: "sess-1".to_string(),
                domain: "IN_AGENT".to_string(),
                actor_kind: "mcp_client".to_string(),
                actor_id: "agent".to_string(),
                source_channel: "mcp".to_string(),
                category: "tool_call".to_string(),
                action: "body_brief".to_string(),
                target_type: "host".to_string(),
                target_id: "local".to_string(),
                concurrency_mode: None,
                outcome: "success".to_string(),
                before_after_delta: serde_json::json!({}),
                elapsed_us: us,
                evidence_sha256: "d".repeat(64),
                created_at: chrono::Utc::now().to_rfc3339(),
            },
        );
    }

    let duck_prov = DuckDbStorageProvider::open_in_memory().expect("duckdb");
    let pipeline = SyncPipeline::new(src.provider().clone(), Arc::new(duck_prov.clone()));
    let rep = pipeline.sync_all().expect("sync all");
    assert_eq!(rep.assets_synced, 2);
    assert_eq!(rep.memories_synced, 1);
    assert_eq!(rep.links_synced, 1);
    assert_eq!(rep.active_processes_synced, 1);
    assert_eq!(rep.body_checkpoints_synced, 1);
    assert_eq!(rep.audit_events_synced, 4);

    // 验证 sync_watermarks 已更新
    {
        let conn_arc = duck_prov.conn();
        let conn = conn_arc.lock().expect("lock duck");
        let wm_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM sync_watermarks", [], |r| r.get(0))
            .expect("watermarks");
        assert_eq!(wm_cnt, 10);
    }

    let analytics = DuckDbAnalyticsEngine::new(duck_prov.conn());
    // 7 天增长趋势仅包含 recent_proj
    let trend = analytics.asset_growth_trend(7).expect("trend 7d");
    let trend_total: usize = trend.iter().map(|t| t.daily_count).sum();
    assert_eq!(trend_total, 1, "40 天前资产应被 7 天趋势窗排除");

    // 记忆衰减曲线必须反映真实账龄 (>= 10 天) 与 archived 状态
    let decay = analytics.memory_decay_curve().expect("decay curve");
    assert_eq!(decay.len(), 1);
    assert!(decay[0].age_days >= 10, "实测 age_days={}", decay[0].age_days);
    assert_eq!(decay[0].archived_count, 1);

    // 审计 OLAP 包含真实 P50 / P95 分位
    let audit_rep = analytics.audit_analytics_summary(7).expect("audit summary");
    assert_eq!(audit_rep.top_actions.len(), 1);
    assert!(audit_rep.top_actions[0].p50_elapsed_us > 0.0);
    assert!(audit_rep.top_actions[0].p95_elapsed_us >= audit_rep.top_actions[0].p50_elapsed_us);

    // links / active_processes / body_checkpoints 原生导出不再 0 行
    let tmp = tempdir().expect("tempdir");
    for tbl in ["links", "active_processes", "body_checkpoints"] {
        let out = tmp.path().join(format!("{}.csv", tbl));
        let exp = analytics
            .export_to_parquet(tbl, &out.to_string_lossy())
            .expect("export");
        assert_eq!(exp.row_count, 1, "table {} should export 1 row", tbl);
        assert!(out.exists());
    }
}

#[test]
fn test_storage_migration_full_20_entities_and_idempotent() {
    use agent_body::storage::{
        AuditEventRecord, BenchmarkRunRecord, BodyCheckpointRecord, CoordinationLock,
        EffectivenessLedgerRecord, FactEdgeRecord, LinkRecord, LockWaitEntry, McpCatalogRecord,
        MeshDialogueRecord, MeshTransferRecord, ScanJobRecord, ScanPolicy, SkillCatalogRecord,
        ExternalServiceRecord,
    };

    let src = Storage::open_in_memory().expect("src sqlite");
    let now = chrono::Utc::now().to_rfc3339();
    let future = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();

    src.insert_placement_rule(&PlacementRule {
        id: "rule-mig-custom".to_string(),
        rule_name: "mig_custom_rule".to_string(),
        pattern_type: "script".to_string(),
        target_base_dir: "/root/new/shared_proj/".to_string(),
        naming_pattern: Some("{name}".to_string()),
        description: Some("custom".to_string()),
        guideline: None,
        priority: 15,
    })
    .expect("rule");
    src.upsert_scan_policy(&ScanPolicy {
        id: "policy-mig-custom".to_string(),
        path_pattern: "/root/new/custom_zone/**".to_string(),
        tier: "deep".to_string(),
        max_depth: 5,
        enable_fts: true,
        enable_vec: true,
        enable_graph: false,
        notes: Some("mig note".to_string()),
    })
    .expect("policy");

    let asset = AssetRecord {
        id: "mig-a-1".to_string(),
        path: "/root/new/work/mig_full_asset".to_string(),
        asset_type: "project".to_string(),
        owner: "user:digoal".to_string(),
        security_level: "internal".to_string(),
        scan_tier: "deep".to_string(),
        description: Some("full asset".to_string()),
        desc_kv: serde_json::json!({"k": "v"}),
        usage: None,
        size_bytes: Some(512),
        file_count: Some(2),
        tags: vec!["m".to_string()],
        status: "active".to_string(),
    };
    src.upsert_asset(&asset).expect("asset");
    src.update_asset_embedding(&asset.path, &[0.11, 0.22, 0.33])
        .expect("asset emb");

    src.replace_active_processes(&[agent_body::storage::ActiveProcessRecord {
        id: "mig-p-1".to_string(),
        pid: 7777,
        name: "daemon".to_string(),
        command: "daemon".to_string(),
        owner: "digoal".to_string(),
        associated_path: None,
        listening_ports: vec![8765],
        status: "running".to_string(),
        cpu_pct: 0.5,
        mem_bytes: 1024,
        gpu_allocated_mb: 0,
        started_at: Some(now.clone()),
    }])
    .expect("proc");

    src.insert_memory(&MemoryRecord {
        provenance: "unknown".to_string(),
        confidence: 0.0,
        trust_level: "low".to_string(),
        expires_at: None,
        last_verified_at: None,
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
        id: "mig-mem-arch".to_string(),
        memory_type: "note".to_string(),
        content: "archived mig memory".to_string(),
        summary: None,
        source_agent: Some("agent".to_string()),
        source_session: Some("sess".to_string()),
        tags: vec!["arch".to_string()],
        weight: 0.4,
        pinned: false,
        status: "archived".to_string(),
        embedding: vec![0.44, 0.55],
    })
    .expect("mem");

    src.record_change(&ChangeRecord {
        id: None,
        change_type: "file_created".to_string(),
        target: asset.path.clone(),
        description: Some("created".to_string()),
        details: serde_json::json!({}),
        source: "test".to_string(),
        source_session: None,
        created_at: Some(now.clone()),
    })
    .expect("change");

    src.add_link(&LinkRecord {
        id: None,
        source_type: "asset".to_string(),
        source_id: asset.path.clone(),
        target_type: "service".to_string(),
        target_id: "pg:5432".to_string(),
        relation: "depends_on".to_string(),
        confidence: 1.0,
        auto_discovered: false,
        line_number: Some(1),
        snippet: None,
        provenance: Some("manual".to_string()),
        created_at: Some(now.clone()),
    })
    .expect("link");

    src.create_scan_job(&ScanJobRecord {
        id: "job-mig-1".to_string(),
        root_path: "/root/new/work".to_string(),
        status: "completed".to_string(),
        last_path: Some(asset.path.clone()),
        scanned_dirs: 1,
        scanned_files: 2,
        total_assets: 1,
        shallow_blocked: 0,
        error_message: None,
        started_at: Some(now.clone()),
        paused_at: None,
        completed_at: Some(now.clone()),
        created_at: Some(now.clone()),
        updated_at: Some(now.clone()),
    })
    .expect("job");

    src.upsert_fact_node(&FactNodeRecord {
        id: "proj:mig_1".to_string(),
        node_type: "project".to_string(),
        name: "mig_1".to_string(),
        label: "Mig1".to_string(),
        properties: serde_json::json!({}),
        updated_at: Some(now.clone()),
    })
    .expect("node1");
    src.update_fact_node_embedding("proj:mig_1", &[0.7, 0.8])
        .expect("node emb");
    src.upsert_fact_node(&FactNodeRecord {
        id: "port:8765".to_string(),
        node_type: "port".to_string(),
        name: "8765".to_string(),
        label: "8765".to_string(),
        properties: serde_json::json!({}),
        updated_at: Some(now.clone()),
    })
    .expect("node2");
    src.upsert_fact_edge(&FactEdgeRecord::new_explicit(
        "proj:mig_1",
        "port:8765",
        "listens_on",
        serde_json::json!({}),
        1.0,
    ))
    .expect("edge");

    assert!(src
        .insert_coordination_lock(&CoordinationLock {
            lock_id: "lock-mig-1".to_string(),
            resource_type: "directory".to_string(),
            resource_id: asset.path.clone(),
            scope: "exclusive".to_string(),
            holder_agent: "agent-1".to_string(),
            holder_pid: Some(111),
            acquired_at: now.clone(),
            expires_at: future.clone(),
            metadata: None,
        })
        .expect("lock"));
    src.enqueue_lock_wait(&LockWaitEntry {
        wait_id: "wait-mig-1".to_string(),
        resource_type: "directory".to_string(),
        resource_id: asset.path.clone(),
        scope: "exclusive".to_string(),
        waiting_agent: "agent-2".to_string(),
        priority: 10,
        enqueued_at: now.clone(),
        timeout_at: future,
        status: "waiting".to_string(),
    })
    .expect("wait");

    src.upsert_mcp_catalog(&McpCatalogRecord {
        id: "mcp-mig-1".to_string(),
        server_name: "mig-mcp".to_string(),
        client_source: "agy".to_string(),
        transport: "stdio".to_string(),
        command_or_url: "agent-body mcp".to_string(),
        tools_json: serde_json::json!([]),
        tool_count: 1,
        est_total_tokens: 50,
        status: "active".to_string(),
        last_scanned_at: Some(now.clone()),
    })
    .expect("mcp");
    src.upsert_skill_catalog(&SkillCatalogRecord {
        id: "skill-mig-1".to_string(),
        skill_name: "mig-skill".to_string(),
        root_source: "local".to_string(),
        skill_path: "/root/new/skills/mig-skill".to_string(),
        description: "mig".to_string(),
        triggers: vec!["mig".to_string()],
        est_tokens: 30,
        has_scripts: false,
        has_references: false,
        status: "active".to_string(),
        last_scanned_at: Some(now.clone()),
    })
    .expect("skill");
    src.upsert_external_service(&ExternalServiceRecord {
        id: "svc-mig-1".to_string(),
        service_name: "mig-svc".to_string(),
        category: "llm".to_string(),
        endpoint: "http://127.0.0.1:11434".to_string(),
        protocol: "http".to_string(),
        capabilities: "embed".to_string(),
        auth_type: "none".to_string(),
        auth_env_var: None,
        health_endpoint: None,
        usage_example: None,
        status: "up".to_string(),
        last_checked_at: Some(now.clone()),
    })
    .expect("svc");

    src.insert_benchmark_run(&BenchmarkRunRecord {
        run_id: "perf:snap:mig-1".to_string(),
        suite_name: "perf_internal".to_string(),
        git_commit: "g".to_string(),
        app_version: "0.4.0".to_string(),
        host_fingerprint: serde_json::json!({}),
        workload_count: 0,
        total_baseline_tokens: 0,
        total_body_tokens: 0,
        overall_token_savings_pct: 0.0,
        overall_speedup_factor: 1.0,
        total_hazards_intercepted: 0,
        total_noise_blocked: 0,
        sla_passed: true,
        results_json: serde_json::json!({}),
        report_sha256: "perf".to_string(),
        duration_ms: 0,
        created_at: now.clone(),
    })
    .expect("perf run");
    src.insert_effectiveness_event(&EffectivenessLedgerRecord {
        event_id: "eff-mig-1".to_string(),
        session_id: "s".to_string(),
        source_channel: "mcp".to_string(),
        tool_or_action: "body_brief".to_string(),
        provenance_rule: "PR-01".to_string(),
        baseline_tokens: 100,
        body_tokens: 20,
        tokens_saved: 80,
        baseline_rounds: 2,
        body_rounds: 1,
        rounds_saved: 1,
        hazard_intercepted: 0,
        noise_blocked: 0,
        elapsed_us: 10,
        evidence_summary: "ok".to_string(),
        created_at: now.clone(),
    })
    .expect("eff");
    src.insert_mesh_dialogue(&MeshDialogueRecord {
        dialogue_id: "dlg-mig-1".to_string(),
        thread_id: "th-1".to_string(),
        from_node: "n1".to_string(),
        from_agent: "a1".to_string(),
        to_node: "n2".to_string(),
        to_agent: "a2".to_string(),
        intent: "ASK_CONTEXT".to_string(),
        content: "hi".to_string(),
        redaction_hits: 0,
        injection_flagged: false,
        verified_signature: true,
        status: "received".to_string(),
        created_at: now.clone(),
    })
    .expect("dlg");
    src.insert_mesh_transfer(&MeshTransferRecord {
        transfer_id: "tr-mig-1".to_string(),
        from_node: "n1".to_string(),
        from_agent: "a1".to_string(),
        to_node: "n2".to_string(),
        file_name: "notes.md".to_string(),
        size_bytes: 12,
        sha256: "e".repeat(64),
        inbox_path: "/tmp/notes.md".to_string(),
        secret_warnings: 0,
        verified_signature: true,
        status: "quarantined".to_string(),
        accepted_path: None,
        created_at: now.clone(),
        updated_at: now.clone(),
    })
    .expect("transfer");
    record_canonical_audit(
        &src,
        &AuditEventRecord {
            event_id: "aud-mig-1".to_string(),
            trace_id: "tr-mig".to_string(),
            session_id: "s".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "mcp_client".to_string(),
            actor_id: "a".to_string(),
            source_channel: "mcp".to_string(),
            category: "tool_call".to_string(),
            action: "body_brief".to_string(),
            target_type: "host".to_string(),
            target_id: "local".to_string(),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 15,
            evidence_sha256: "f".repeat(64),
            created_at: now.clone(),
        },
    );
    src.insert_body_checkpoint(&BodyCheckpointRecord {
        checkpoint_id: "cp-mig-1".to_string(),
        body_id: "b1".to_string(),
        from_brain: "agy".to_string(),
        session_id: "s".to_string(),
        goal_summary: "g".to_string(),
        active_files: vec![],
        active_locks: vec![],
        verified_facts: vec![],
        open_blockers: vec![],
        next_step_hint: "".to_string(),
        token_budget: 200,
        status: "active".to_string(),
        evidence_sha256: "a".repeat(64),
        created_at: now,
        resumed_by_brain: None,
        resumed_at: None,
        tx_epoch: 0,
        fast_weight_snapshot_id: None,
        fast_weight_base_model: None,
        workspace_root: None,
    })
    .expect("cp");

    let dst_prov = DuckDbStorageProvider::open_in_memory().expect("duckdb dst");
    let dst = Storage::new(Arc::new(dst_prov));

    // 执行两次迁移，验证全 20 类实体与规范事件流无损迁移及幂等可重入
    let rep1 = StorageMigrator::migrate(&src, &dst).expect("migrate 1");
    let rep2 = StorageMigrator::migrate(&src, &dst).expect("migrate 2 (idempotent)");
    assert_eq!(rep1.asset_embeddings_migrated, 1);
    assert_eq!(rep1.fact_node_embeddings_migrated, 1);
    assert_eq!(rep1.coordination_locks_migrated, 1);
    assert_eq!(rep1.lock_wait_queue_migrated, 1);
    assert_eq!(rep1.mcp_catalog_migrated, 1);
    assert_eq!(rep1.skills_catalog_migrated, 1);
    assert_eq!(rep1.external_services_migrated, 1);
    assert_eq!(rep1.benchmark_runs_migrated, 1);
    assert_eq!(rep1.effectiveness_ledger_migrated, 1);
    assert_eq!(rep1.mesh_dialogues_migrated, 1);
    assert_eq!(rep1.mesh_transfers_migrated, 1);
    assert_eq!(rep1.kernel_events_migrated, 1);
    assert_eq!(rep2.kernel_events_migrated, 0);
    assert_eq!(rep2.assets_migrated, rep1.assets_migrated);

    // 校验目标端全部实体的真实还原度
    assert!(dst
        .get_scan_policies()
        .expect("policies")
        .iter()
        .any(|p| p.path_pattern == "/root/new/custom_zone/**"));
    assert_eq!(
        dst.get_asset_embedding(&asset.path).expect("asset emb"),
        vec![0.11, 0.22, 0.33]
    );
    assert_eq!(
        dst.get_fact_node_embedding("proj:mig_1").expect("node emb"),
        vec![0.7, 0.8]
    );
    assert_eq!(dst.list_all_memories(10).expect("arch mem").len(), 1);
    assert_eq!(dst.list_all_links(10).expect("links").len(), 1);
    assert_eq!(dst.list_coordination_locks(None).expect("locks").len(), 1);
    assert_eq!(dst.list_lock_wait_queue(None, None).expect("waits").len(), 1);
    assert_eq!(dst.list_mcp_catalog().expect("mcps").len(), 1);
    assert_eq!(dst.list_skills_catalog().expect("skills").len(), 1);
    assert_eq!(dst.list_external_services(None).expect("svcs").len(), 1);
    assert_eq!(dst.list_all_benchmark_runs(10).expect("perf migrated").len(), 1);
    assert_eq!(dst.list_mesh_dialogues(10).expect("dlgs").len(), 1);
    assert_eq!(dst.list_mesh_transfers(10).expect("trs").len(), 1);
    assert_eq!(dst.list_body_checkpoints(None, 10).expect("cps").len(), 1);
    assert_eq!(
        dst.provider()
            .event_query(&agent_body_sdk::EventQueryFilter {
                stream: Some("audit".to_string()),
                source_ext: Some("agent_body".to_string()),
                ..Default::default()
            })
            .expect("canonical events")
            .len(),
        1
    );
}

#[test]
fn test_duckdb_touch_memories_accessed_and_cooldown() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("duckdb_touch.duckdb");
    let duck = DuckDbStorageProvider::open(&db_path).expect("open duckdb");

    let mem = MemoryRecord {
        provenance: "test:duckdb".to_string(),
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
        id: "duck-touch-1".to_string(),
        memory_type: "decision".to_string(),
        content: "duckdb_cooldown_token single update check".to_string(),
        summary: Some("duckdb cooldown summary".to_string()),
        source_agent: Some("tester".to_string()),
        source_session: None,
        tags: vec!["duckdb".to_string()],
        weight: 0.8,
        pinned: false,
        status: "active".to_string(),
        embedding: Vec::new(),
    };
    duck.insert_memory(&mem).expect("insert mem");

    let fts_hits = duck
        .search_memories_fts("duckdb_cooldown_token", 5)
        .expect("fts search");
    assert_eq!(fts_hits.len(), 1);
    let fuzzy_hits = duck
        .search_memories_fuzzy_db("duckdb_cooldown_token", 5)
        .expect("fuzzy search");
    assert_eq!(fuzzy_hits.len(), 1);

    // 底层 FTS / Fuzzy DB 检索保持纯读
    let before_touch = duck.list_all_memories(10).expect("list before touch");
    assert_eq!(
        before_touch
            .iter()
            .find(|m| m.id == "duck-touch-1")
            .expect("row")
            .access_count,
        0
    );

    // 显式通过 MemoryTouchStore 批量回写，带 1s 冷却防重计数
    use agent_body::storage::MemoryTouchStore;
    assert_eq!(
        duck.touch_memories_accessed(&["duck-touch-1", "duck-touch-1"])
            .expect("first touch"),
        1
    );
    assert_eq!(
        duck.touch_memories_accessed(&["duck-touch-1"])
            .expect("immediate repeat touch within 1s cooldown"),
        0
    );

    let all = duck.list_all_memories(10).expect("list all");
    let row = all.iter().find(|m| m.id == "duck-touch-1").expect("row");
    assert_eq!(row.access_count, 1);
    assert!(row.last_accessed_at.is_some());
}

#[test]
fn test_duckdb_v6_curated_memory_promotion_and_idempotency() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("duckdb_v6_legacy.duckdb");

    // 预构造缺少 v6 迁移记录的历史 DuckDB 库
    {
        let conn = duckdb::Connection::open(&db_path).expect("open raw duckdb");
        conn.execute_batch(agent_body::storage::DUCKDB_SCHEMA_SQL)
            .expect("init raw duckdb schema");
        let now = "2025-01-01T00:00:00Z";
        conn.execute(
            "INSERT INTO memories (id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, contradiction_refs, access_count, created_at, updated_at)
             VALUES ('duck-leg-decision', 'decision', 'Prefer DuckDB for OLAP queries', NULL, NULL, NULL, '[]', 0.8, FALSE, 'active', '[]', 'unknown', 0.0, 'low', '[]', 0, ?1, ?1)",
            duckdb::params![now],
        )
        .expect("insert legacy curated decision");
        conn.execute(
            "INSERT INTO memories (id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, contradiction_refs, access_count, created_at, updated_at)
             VALUES ('duck-leg-pinned', 'note', 'pinned architectural checkpoint', NULL, NULL, NULL, '[]', 0.7, TRUE, 'active', '[]', '', 0.3, 'low', '[]', 0, ?1, ?1)",
            duckdb::params![now],
        )
        .expect("insert legacy pinned note");
        conn.execute(
            "INSERT INTO memories (id, type, content, summary, source_agent, source_session, tags, weight, pinned, status, embedding, provenance, confidence, trust_level, contradiction_refs, access_count, created_at, updated_at)
             VALUES ('duck-leg-hook', 'experience', 'unverified hook capture', NULL, 'hook:post', NULL, '[]', 0.4, FALSE, 'active', '[]', 'hook:post', 0.2, 'low', '[]', 0, ?1, ?1)",
            duckdb::params![now],
        )
        .expect("insert legacy hook capture");
    }

    let duck = DuckDbStorageProvider::open(&db_path).expect("open migrated duckdb");
    let all = duck.list_all_memories(20).expect("list after migration");
    let leg_dec = all.iter().find(|m| m.id == "duck-leg-decision").expect("decision");
    assert_eq!(leg_dec.trust_level, "medium");
    assert!(leg_dec.confidence >= 0.6);
    assert_eq!(leg_dec.provenance, "legacy:backfill_v6");

    let leg_pin = all.iter().find(|m| m.id == "duck-leg-pinned").expect("pinned");
    assert_eq!(leg_pin.trust_level, "medium");
    assert!(leg_pin.confidence >= 0.6);
    assert_eq!(leg_pin.provenance, "legacy:backfill_v6");

    let leg_hook = all.iter().find(|m| m.id == "duck-leg-hook").expect("hook");
    assert_eq!(leg_hook.trust_level, "low", "hook:* records must stay low");

    // 写入一条新的显式 low-trust 决策，再次打开不得被二次提升（幂等）
    duck.insert_memory(&MemoryRecord {
        id: "duck-new-explicit-low".to_string(),
        memory_type: "decision".to_string(),
        content: "explicitly unverified decision after v6".to_string(),
        summary: None,
        source_agent: Some("tester".to_string()),
        source_session: None,
        tags: Vec::new(),
        weight: 0.5,
        pinned: false,
        status: "active".to_string(),
        embedding: Vec::new(),
        provenance: "cli:test".to_string(),
        confidence: 0.4,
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
    .expect("insert explicit low");
    drop(duck);

    let reopened = DuckDbStorageProvider::open(&db_path).expect("reopen duckdb");
    let reopened_all = reopened.list_all_memories(20).expect("list reopened");
    let explicit_low = reopened_all
        .iter()
        .find(|m| m.id == "duck-new-explicit-low")
        .expect("explicit low exists");
    assert_eq!(
        explicit_low.trust_level, "low",
        "v6 migration must be recorded idempotently and never re-run"
    );
}

#[test]
fn test_duckdb_archived_memory_clears_embedding_and_compact_codec_dual_read() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("duckdb_emb_archive.duckdb");
    let duck = DuckDbStorageProvider::open(&db_path).expect("open duckdb");

    let vec = vec![0.25_f32, -0.5, 1.0, 0.125];
    let mut active_mem = MemoryRecord {
        id: "duck-emb-active".to_string(),
        memory_type: "decision".to_string(),
        content: "active memory with compact embedding".to_string(),
        summary: None,
        source_agent: Some("tester".to_string()),
        source_session: None,
        tags: Vec::new(),
        weight: 0.8,
        pinned: false,
        status: "active".to_string(),
        embedding: vec.clone(),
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
    };
    duck.insert_memory(&active_mem).expect("insert active with vec");

    let loaded_active = duck
        .list_all_memories(20)
        .expect("list")
        .into_iter()
        .find(|m| m.id == "duck-emb-active")
        .expect("active exists");
    assert_eq!(loaded_active.embedding, vec);

    // update_memory_status(..., "archived") 必须同步清空 embedding
    assert_eq!(duck.update_memory_status("duck-emb-active", "archived").expect("archive"), 1);
    let archived_row = duck
        .list_all_memories(20)
        .expect("list")
        .into_iter()
        .find(|m| m.id == "duck-emb-active")
        .expect("archived exists");
    assert!(archived_row.embedding.is_empty(), "update_memory_status('archived') must clear embedding");

    // insert_memory(status="archived") 与 archive_expired_memories() 都必须清空 embedding
    active_mem.id = "duck-emb-direct-archived".to_string();
    active_mem.status = "archived".to_string();
    duck.insert_memory(&active_mem).expect("insert direct archived");
    let direct_archived = duck
        .list_all_memories(20)
        .expect("list")
        .into_iter()
        .find(|m| m.id == "duck-emb-direct-archived")
        .expect("direct archived exists");
    assert!(direct_archived.embedding.is_empty());

    let mut expired_mem = active_mem.clone();
    expired_mem.id = "duck-emb-expired".to_string();
    expired_mem.status = "active".to_string();
    expired_mem.expires_at = Some("2000-01-01T00:00:00Z".to_string());
    duck.insert_memory(&expired_mem).expect("insert expired active");
    assert_eq!(duck.archive_expired_memories().expect("archive expired"), 1);
    let expired_after = duck
        .list_all_memories(20)
        .expect("list")
        .into_iter()
        .find(|m| m.id == "duck-emb-expired")
        .expect("expired exists");
    assert!(expired_after.embedding.is_empty(), "archive_expired_memories() must clear embedding");
    drop(duck);

    // 验证表内确实存储了紧凑 f32le: 格式，同时历史 JSON "[...]" 字符串也能双模读取
    {
        let conn = duckdb::Connection::open(&db_path).expect("reopen raw duckdb");
        conn.execute(
            "INSERT INTO memories (id, type, content, status, embedding, trust_level, provenance, confidence, contradiction_refs, access_count)
             VALUES ('duck-emb-legacy-json', 'fact', 'legacy json emb', 'active', '[0.5, -1.25]', 'high', 'cli:test', 0.9, '[]', 0)",
            [],
        )
        .expect("insert legacy json row");
    }
    let duck2 = DuckDbStorageProvider::open(&db_path).expect("reopen duckdb");
    duck2
        .insert_memory(&MemoryRecord {
            id: "duck-emb-compact-check".to_string(),
            status: "active".to_string(),
            embedding: vec.clone(),
            ..expired_mem
        })
        .expect("insert compact check");
    let legacy_row = duck2
        .list_all_memories(20)
        .expect("list")
        .into_iter()
        .find(|m| m.id == "duck-emb-legacy-json")
        .expect("legacy json row");
    assert_eq!(legacy_row.embedding, vec![0.5_f32, -1.25]);
    drop(duck2);

    let conn = duckdb::Connection::open(&db_path).expect("inspect compact format");
    let stored_raw: String = conn
        .query_row(
            "SELECT embedding FROM memories WHERE id = 'duck-emb-compact-check'",
            [],
            |r| r.get(0),
        )
        .expect("select raw embedding");
    assert!(stored_raw.starts_with("f32le:"), "DuckDB must persist compact f32le encoding, got: {stored_raw}");
}

#[test]
fn test_delete_fact_edge_parity_sqlite_and_duckdb_via_storage_new() {
    use agent_body::fact::{
        FactManualEntryService, ManualFactEdgeUpsertRequest, ManualFactNodeUpsertRequest,
    };
    use agent_body::storage::SqliteStorageProvider;

    let tmp = tempdir().expect("tempdir");
    let duck_prov = DuckDbStorageProvider::open(&tmp.path().join("edge_parity.duckdb"))
        .expect("duck open");
    let sqlite_prov = SqliteStorageProvider::open_in_memory().expect("sqlite open");
    sqlite_prov.init().expect("sqlite init");

    let cases: Vec<(&str, Storage)> = vec![
        ("sqlite", Storage::new(Arc::new(sqlite_prov))),
        ("duckdb", Storage::new(Arc::new(duck_prov))),
    ];

    for (label, st) in cases {
        let p = st.provider().as_ref();
        let n1 = FactManualEntryService::upsert_fact_node(
            p,
            ManualFactNodeUpsertRequest {
                id: Some("proj:parity_src".to_string()),
                node_type: "project".to_string(),
                name: Some("parity_src".to_string()),
                label: "Parity Src".to_string(),
                summary: None,
                properties: None,
                merge: Some(true),
                channel: Some("cli".to_string()),
            },
        )
        .expect("node 1");
        let n2 = FactManualEntryService::upsert_fact_node(
            p,
            ManualFactNodeUpsertRequest {
                id: Some("port:parity_dst".to_string()),
                node_type: "port".to_string(),
                name: Some("parity_dst".to_string()),
                label: "Parity Dst".to_string(),
                summary: None,
                properties: None,
                merge: Some(true),
                channel: Some("cli".to_string()),
            },
        )
        .expect("node 2");
        FactManualEntryService::upsert_fact_edge(
            p,
            ManualFactEdgeUpsertRequest {
                source_id: n1.node.id.clone(),
                target_id: n2.node.id.clone(),
                relation: "listens_on".to_string(),
                weight: Some(1.0),
                confidence: Some(1.0),
                evidence_tier: Some("L1_EXPLICIT".to_string()),
                direction_kind: None,
                properties: None,
                channel: Some("cli".to_string()),
            },
        )
        .expect("edge upsert");
        let del = FactManualEntryService::delete_fact_edge(
            &st,
            &n1.node.id,
            &n2.node.id,
            "listens_on",
            Some("cli"),
        )
        .unwrap_or_else(|e| panic!("{label} delete_fact_edge failed: {e}"));
        assert_eq!(del.deleted_edges, 1, "{label} should delete 1 edge");
    }
}

#[test]
fn test_aud015_sync_pipeline_preserves_embeddings_and_sensitive_flag() {
    use agent_body::storage::duckdb_provider::DuckDbStorageProvider;
    use agent_body::storage::models::{AssetRecord, FactNodeRecord, MemoryRecord};
    use agent_body::storage::sqlite_provider::SqliteStorageProvider;
    use agent_body::storage::spi::StorageProvider;
    use agent_body::storage::sync_pipeline::SyncPipeline;
    use std::sync::Arc;

    let sqlite = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
    sqlite
        .upsert_asset(&AssetRecord {
            id: "a-emb".to_string(),
            path: "/tmp/emb_doc.md".to_string(),
            asset_type: "document".to_string(),
            owner: "user".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("emb test".to_string()),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: None,
            tags: vec![],
            status: "active".to_string(),
        })
        .expect("asset");
    sqlite
        .update_asset_embedding("/tmp/emb_doc.md", &[0.25, 0.5, 0.75])
        .expect("asset emb");
    sqlite
        .upsert_fact_node(&FactNodeRecord {
            id: "n-emb".to_string(),
            node_type: "service".to_string(),
            name: "pg-main".to_string(),
            label: "PG Main".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        })
        .expect("node");
    sqlite
        .update_fact_node_embedding("n-emb", &[0.1, 0.9])
        .expect("node emb");
    sqlite
        .insert_memory(&MemoryRecord {
            id: "m-sens".to_string(),
            memory_type: "note".to_string(),
            content: "sensitive memory".to_string(),
            summary: None,
            source_agent: None,
            source_session: None,
            tags: vec![],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "observed".to_string(),
            confidence: 0.9,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        })
        .expect("mem");
    sqlite
        .conn()
        .lock()
        .expect("lock")
        .execute("UPDATE memories SET sensitive = 1 WHERE id = 'm-sens'", [])
        .expect("mark sensitive");

    let duckdb = Arc::new(DuckDbStorageProvider::open_in_memory().expect("duckdb"));
    SyncPipeline::new(sqlite, duckdb.clone())
        .sync_all()
        .expect("sync_all");

    let a_emb = duckdb.get_asset_embedding("/tmp/emb_doc.md").expect("get asset emb");
    assert_eq!(a_emb.len(), 3);
    assert!((a_emb[1] - 0.5).abs() < 1e-3);

    let n_emb = duckdb.get_fact_node_embedding("n-emb").expect("get node emb");
    assert_eq!(n_emb.len(), 2);
    assert!((n_emb[1] - 0.9).abs() < 1e-3);

    let sens: bool = duckdb
        .conn()
        .lock()
        .expect("duckdb conn lock")
        .query_row(
            "SELECT COALESCE(sensitive, FALSE) FROM memories WHERE id = 'm-sens'",
            [],
            |row| row.get(0),
        )
        .expect("query sensitive flag");
    assert!(sens, "sensitive flag must be preserved across sync_all");
}
