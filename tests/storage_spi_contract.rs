use std::sync::Mutex;

use agent_body::storage::{
    ActiveProcessRecord, AssetRecord, AuditEventRecord, AuditQueryFilter, AuditStore,
    BenchmarkRunRecord, BenchmarkStore, BodyCheckpointRecord, ChangeRecord, ContinuityStore,
    CoordinationLock, CoordinationStore, DuckDbStorageProvider, EffectivenessLedgerRecord,
    EventLogStore, EventQueryFilter, ExternalServiceRecord, FactEdgeRecord, FactNodeRecord,
    KernelEventRecord, LinkRecord, LockSessionScope, LockWaitEntry, McpCatalogRecord, MemoryRecord,
    MeshDialogueRecord, MeshStore, MeshTransferRecord, PgStorageProvider, PlacementRule,
    ScanJobRecord, ScanPolicy, SkillCatalogRecord, SqliteStorageProvider, StorageProvider,
};

#[path = "common/pg.rs"]
mod pg;

fn run_shared_spi_contract(p: &dyn StorageProvider, expected_name: &str) {
    p.init().expect("spi init");
    assert_eq!(p.provider_name(), expected_name);

    let now_iso = chrono::Utc::now().to_rfc3339();
    let future_iso = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let expired_iso = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();

    // 1. Placement rules & scan policies
    let rules = p.get_placement_rules().expect("get_placement_rules");
    assert!(!rules.is_empty(), "init 应预置默认放置规则");
    p.insert_placement_rule(&PlacementRule {
        id: "rule-contract-1".into(),
        rule_name: "contract_tmp".into(),
        pattern_type: "tmp".into(),
        target_base_dir: "/tmp/contract".into(),
        naming_pattern: Some("{name}".into()),
        description: Some("contract test rule".into()),
        guideline: Some("keep isolated".into()),
        priority: 99,
    })
    .expect("insert_placement_rule");
    assert!(p
        .get_placement_rules()
        .expect("re-read placement rules")
        .iter()
        .any(|r| r.id == "rule-contract-1"));

    p.upsert_scan_policy(&ScanPolicy {
        id: "pol-contract-1".into(),
        path_pattern: "**/contract_ignore/**".into(),
        tier: "shallow".into(),
        max_depth: 1,
        enable_fts: false,
        enable_vec: false,
        enable_graph: false,
        notes: Some("contract ignore".into()),
    })
    .expect("upsert_scan_policy");
    assert!(p
        .get_scan_policies()
        .expect("get_scan_policies")
        .iter()
        .any(|sp| sp.id == "pol-contract-1"));

    // 2. Assets + FTS + Embeddings
    let asset = AssetRecord {
        id: "asset-contract-1".into(),
        path: "/workspace/contract_demo/app.rs".into(),
        asset_type: "script".into(),
        owner: "agent-body".into(),
        security_level: "internal".into(),
        scan_tier: "deep".into(),
        description: Some("SQLite DuckDB shared contract probe".into()),
        desc_kv: serde_json::json!({"schema_version": "2.0", "modality": "code"}),
        usage: Some("verify SPI parity".into()),
        size_bytes: Some(512),
        file_count: Some(1),
        tags: vec!["contract".into(), "spi".into()],
        status: "active".into(),
    };
    p.upsert_asset(&asset).expect("upsert_asset");
    let got_asset = p
        .get_asset_by_path(&asset.path)
        .expect("get_asset_by_path")
        .expect("asset exists");
    assert_eq!(got_asset.id, asset.id);
    assert!(p
        .list_assets(20)
        .expect("list_assets")
        .iter()
        .any(|a| a.id == asset.id));
    assert!(p
        .search_assets_fts("shared contract", 10)
        .expect("search_assets_fts")
        .iter()
        .any(|a| a.id == asset.id));
    p.update_asset_embedding(&asset.path, &[0.25, 0.5, 0.75])
        .expect("update_asset_embedding");
    let a_emb = p.get_asset_embedding(&asset.path).expect("get_asset_embedding");
    assert_eq!(a_emb.len(), 3);

    // ISSUE #56: DB content_text + DB Fuzzy (index + scan fallback) + DB Scalar + DB Vector + Memory Fuzzy
    p.update_asset_content(&asset.path, "fn bounded_levenshtein_contract_helper() { /* 帮倒忙测试 */ }")
        .expect("update_asset_content");
    assert!(p
        .get_asset_content(&asset.path)
        .expect("get_asset_content")
        .unwrap_or_default()
        .contains("bounded_levenshtein_contract_helper"));
    let fz_idx = p
        .search_assets_fuzzy_db("bounded_levenshtein_contract", 10, true, Some("/workspace/contract_demo"))
        .expect("search_assets_fuzzy_db indexed");
    assert!(fz_idx.iter().any(|h| h.asset.path == asset.path));
    let fz_scan = p
        .search_assets_fuzzy_db("bounded_levenshtein_contract", 10, false, Some("/workspace/contract_demo"))
        .expect("search_assets_fuzzy_db scan");
    assert!(fz_scan.iter().any(|h| h.asset.path == asset.path));
    let sc_hits = p
        .search_assets_scalar_db(
            &agent_body::storage::AssetScalarFilter {
                asset_type: Some("script".into()),
                scope_path: Some("/workspace/contract_demo".into()),
                ..Default::default()
            },
            10,
        )
        .expect("search_assets_scalar_db");
    assert!(sc_hits.iter().any(|a| a.path == asset.path));
    let vec_hits = p
        .search_assets_vector_db(&[0.25, 0.5, 0.75], 0.90, 10, Some("/workspace/contract_demo"))
        .expect("search_assets_vector_db");
    assert!(vec_hits.iter().any(|(a, sim)| a.path == asset.path && *sim > 0.95));

    // 3. Active processes & Changes
    p.replace_active_processes(&[ActiveProcessRecord {
        id: "proc-contract-1".into(),
        pid: 43210,
        name: "contract-worker".into(),
        command: "contract-worker --port 9876".into(),
        owner: "tester".into(),
        associated_path: Some(asset.path.clone()),
        listening_ports: vec![9876],
        status: "running".into(),
        cpu_pct: 0.5,
        mem_bytes: 1024 * 1024,
        gpu_allocated_mb: 0,
        started_at: Some(now_iso.clone()),
    }])
    .expect("replace_active_processes");
    assert_eq!(p.list_active_processes().expect("list_active_processes").len(), 1);

    p.record_change(&ChangeRecord {
        id: None,
        change_type: "file_created".into(),
        target: asset.path.clone(),
        description: Some("created in contract".into()),
        details: serde_json::json!({"bytes": 512}),
        source: "contract_test".into(),
        source_session: None,
        created_at: Some(now_iso.clone()),
    })
    .expect("record_change");
    assert!(!p.list_changes(10).expect("list_changes").is_empty());

    // 4. Memories + FTS + Status transition
    let mem = MemoryRecord {
        provenance: "contract:test".to_string(),
        confidence: 0.88,
        trust_level: "high".to_string(),
        expires_at: None,
        last_verified_at: Some(now_iso.clone()),
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
        id: "mem-contract-1".into(),
        memory_type: "decision".into(),
        content: "SQLite and DuckDB share identical SPI contract invariants".into(),
        summary: Some("SPI parity invariant".into()),
        source_agent: Some("tester".into()),
        source_session: Some("sess-contract".into()),
        tags: vec!["contract".into()],
        weight: 0.9,
        pinned: true,
        status: "active".into(),
        embedding: vec![0.1, 0.2, 0.3],
    };
    p.insert_memory(&mem).expect("insert_memory");
    let recalled = p
        .search_memories_fts("contract invariants", 10)
        .expect("search_memories_fts")
        .into_iter()
        .find(|m| m.id == mem.id)
        .expect("recall contract memory");
    assert_eq!(recalled.provenance, "contract:test");
    assert_eq!(recalled.confidence, 0.88);
    assert_eq!(recalled.trust_level, "high");
    assert_eq!(recalled.last_verified_at, Some(now_iso.clone()));
    assert!(recalled.contradiction_refs.is_empty());

    let mut expired = mem.clone();
    expired.id = "mem-contract-expired".into();
    expired.content = "expired contract memory must not be recalled".into();
    expired.expires_at = Some("2000-01-01T00:00:00Z".to_string());
    p.insert_memory(&expired).expect("insert expired memory");
    assert!(!p
        .search_memories_fts("expired contract memory", 10)
        .expect("search expired memory")
        .iter()
        .any(|m| m.id == expired.id));
    assert!(!p
        .list_all_active_memories(50)
        .expect("list active memories")
        .iter()
        .any(|m| m.id == expired.id));
    assert!(p
        .list_all_memories(50)
        .expect("list all memories")
        .iter()
        .any(|m| m.id == expired.id));

    let mut lowercase_expired = mem.clone();
    lowercase_expired.id = "mem-contract-lowercase-expired".into();
    lowercase_expired.content = "lowercase expired contract memory".into();
    lowercase_expired.expires_at = Some("2000-01-01t00:00:00z".to_string());
    p.insert_memory(&lowercase_expired).expect("insert lowercase expired memory");
    assert!(!p
        .search_memories_fts("lowercase expired contract", 10)
        .expect("search lowercase expired memory")
        .iter()
        .any(|m| m.id == lowercase_expired.id));

    let mut lowercase_future = mem.clone();
    lowercase_future.id = "mem-contract-lowercase-future".into();
    lowercase_future.content = "lowercase future contract memory".into();
    lowercase_future.expires_at = Some(future_iso.to_lowercase());
    p.insert_memory(&lowercase_future).expect("insert lowercase future memory");
    assert!(p
        .search_memories_fts("lowercase future contract", 10)
        .expect("search lowercase future memory")
        .iter()
        .any(|m| m.id == lowercase_future.id));

    assert_eq!(p.archive_expired_memories().expect("archive expired memories"), 2);
    assert!(p
        .list_all_memories(50)
        .expect("list all memories after retention")
        .iter()
        .any(|m| m.id == expired.id && m.status == "archived"));
    assert!(p
        .list_all_memories(50)
        .expect("list all memories after retention")
        .iter()
        .any(|m| m.id == lowercase_expired.id && m.status == "archived"));
    assert!(p
        .list_all_memories(50)
        .expect("list all memories after retention")
        .iter()
        .any(|m| m.id == lowercase_future.id && m.status == "active"));
    assert_eq!(p.archive_expired_memories().expect("idempotent retention"), 0);

    let mut low_trust = mem.clone();
    low_trust.id = "mem-contract-low".to_string();
    low_trust.content = "low trust contract memory must stay quarantined".to_string();
    low_trust.trust_level = "low".to_string();
    p.insert_memory(&low_trust).expect("insert low trust memory");
    assert!(!p
        .search_memories_fts("low trust contract memory", 10)
        .expect("search low trust memory")
        .iter()
        .any(|m| m.id == low_trust.id));
    assert!(p
        .list_all_active_memories(50)
        .expect("list active memories")
        .iter()
        .any(|m| m.id == low_trust.id));

    let mut contradicted = mem.clone();
    contradicted.id = "mem-contract-contradicted".to_string();
    contradicted.content = "contradicted contract memory high trust visible".to_string();
    contradicted.contradiction_refs = vec!["contra-1".to_string()];
    p.insert_memory(&contradicted).expect("insert contradicted memory");
    let high_contra_hits = p
        .search_memories_fts("contradicted contract memory high trust", 10)
        .expect("search contradicted high trust memory");
    assert!(
        high_contra_hits
            .iter()
            .any(|m| m.id == contradicted.id && m.contradiction_refs == vec!["contra-1".to_string()]),
        "high-trust contradicted memory must remain visible for conflict badge surfacing"
    );

    let mut contradicted_med = mem.clone();
    contradicted_med.id = "mem-contract-contradicted-med".to_string();
    contradicted_med.content = "contradicted medium contract memory quarantined".to_string();
    contradicted_med.trust_level = "medium".to_string();
    contradicted_med.contradiction_refs = vec!["contra-1".to_string()];
    p.insert_memory(&contradicted_med).expect("insert contradicted medium memory");
    assert!(!p
        .search_memories_fts("contradicted medium contract memory", 10)
        .expect("search contradicted medium memory")
        .iter()
        .any(|m| m.id == contradicted_med.id));

    // R6-2 T6-1 / T6-2: 底层 FTS 纯读，MemoryTouchStore 带 1s 冷却，archive_expired_memories & update_memory_status('archived') 清空向量
    let mut emb_mem = mem.clone();
    emb_mem.id = "mem-contract-emb-archive".to_string();
    emb_mem.content = "contract embedding archive clearing token".to_string();
    emb_mem.embedding = vec![0.25, -0.5, 0.75];
    p.insert_memory(&emb_mem).expect("insert emb mem");
    assert_eq!(
        p.search_memories_fts("contract embedding archive clearing", 5)
            .expect("pure read fts")
            .iter()
            .find(|m| m.id == emb_mem.id)
            .expect("fts found")
            .access_count,
        0,
        "底层 search_memories_fts 必须保持纯读"
    );
    assert_eq!(p.touch_memories_accessed(&[&emb_mem.id]).expect("touch once"), 1);
    assert_eq!(p.touch_memories_accessed(&[&emb_mem.id]).expect("cooldown skips"), 0);
    assert_eq!(p.update_memory_status(&emb_mem.id, "archived").expect("archive mem"), 1);
    let archived_emb_mem = p
        .list_all_memories(100)
        .expect("list after archive")
        .into_iter()
        .find(|m| m.id == emb_mem.id)
        .expect("archived exists");
    assert!(archived_emb_mem.embedding.is_empty(), "update_memory_status('archived') 必须清空向量");
    assert_eq!(archived_emb_mem.access_count, 1);
    assert!(p
        .list_all_active_memories(50)
        .expect("list active memories")
        .iter()
        .any(|m| m.id == contradicted.id));
    assert!(p
        .list_all_memories(50)
        .expect("list all memories")
        .iter()
        .any(|m| m.id == contradicted.id && m.contradiction_refs == vec!["contra-1".to_string()]));

    // R6-3 Slice 1: MemoryGovernanceStore SQL pushdown & get_memory_by_id contract
    let got_contra = p
        .get_memory_by_id(&contradicted.id)
        .expect("get_memory_by_id hit")
        .expect("contradicted memory present");
    assert_eq!(got_contra.contradiction_refs, vec!["contra-1".to_string()]);
    assert!(p.get_memory_by_id("nonexistent-memory-id").expect("miss").is_none());
    assert!(p.get_memory_by_id("   ").expect("blank miss").is_none());

    let quarantined_all = p
        .list_quarantined_memories(20, None)
        .expect("list quarantined all");
    assert!(quarantined_all.iter().any(|m| m.id == contradicted.id));
    assert!(!quarantined_all.iter().any(|m| m.id == mem.id));
    let quarantined_filtered = p
        .list_quarantined_memories(20, Some("contradicted contract"))
        .expect("list quarantined filtered");
    assert!(quarantined_filtered.iter().any(|m| m.id == contradicted.id));
    assert!(p
        .list_quarantined_memories(20, Some("100%_literal_no_match"))
        .expect("like wildcard escaped")
        .is_empty());
    assert!(p.list_quarantined_memories(0, None).expect("limit zero").is_empty());

    let mut invalid = mem.clone();
    invalid.id = "mem-contract-invalid".to_string();
    invalid.provenance = String::new();
    assert!(p.insert_memory(&invalid).is_err());

    assert_eq!(p.update_memory_status(&mem.id, "archived").expect("archive mem"), 1);
    assert!(!p
        .list_all_active_memories(50)
        .expect("list_all_active_memories")
        .iter()
        .any(|m| m.id == mem.id));
    assert!(p
        .list_all_memories(50)
        .expect("list_all_memories")
        .iter()
        .any(|m| m.id == mem.id));

    // 5. Links & Scan jobs
    p.add_link(&LinkRecord {
        id: None,
        source_type: "asset".into(),
        source_id: "src-node".into(),
        target_type: "asset".into(),
        target_id: "old-target".into(),
        relation: "references".into(),
        confidence: 0.95,
        auto_discovered: true,
        line_number: Some(12),
        snippet: Some("use old_target".into()),
        provenance: Some("static".into()),
        created_at: Some(now_iso.clone()),
    })
    .expect("add_link");
    assert_eq!(
        p.update_link_target("src-node", "old-target", "new-target")
            .expect("update_link_target"),
        1
    );
    let links = p.query_links_for_node("asset", "src-node").expect("query_links_for_node");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target_id, "new-target");
    if let Some(lid) = links[0].id {
        p.delete_link(lid).expect("delete_link");
    }

    let mut job = ScanJobRecord {
        id: "job-contract-1".into(),
        root_path: "/workspace/contract_demo".into(),
        status: "running".into(),
        last_path: None,
        scanned_dirs: 2,
        scanned_files: 10,
        total_assets: 10,
        shallow_blocked: 1,
        error_message: None,
        started_at: Some(now_iso.clone()),
        paused_at: None,
        completed_at: None,
        created_at: Some(now_iso.clone()),
        updated_at: Some(now_iso.clone()),
    };
    p.create_scan_job(&job).expect("create_scan_job");
    assert!(p.get_active_scan_job().expect("get_active_scan_job").is_some());
    job.status = "completed".into();
    job.completed_at = Some(now_iso.clone());
    p.update_scan_job(&job).expect("update_scan_job");
    assert_eq!(
        p.get_scan_job(&job.id).expect("get_scan_job").expect("job").status,
        "completed"
    );
    assert!(!p.list_scan_jobs(10).expect("list_scan_jobs").is_empty());

    // 6. Fact graph + embeddings + filtered traversal + deletion
    p.upsert_fact_node(&FactNodeRecord {
        id: "fn:root".into(),
        node_type: "project".into(),
        name: "contract_root".into(),
        label: "Contract Root".into(),
        properties: serde_json::json!({}),
        updated_at: Some(now_iso.clone()),
    })
    .expect("upsert root node");
    p.upsert_fact_node(&FactNodeRecord {
        id: "fn:child".into(),
        node_type: "service".into(),
        name: "contract_child".into(),
        label: "Contract Child".into(),
        properties: serde_json::json!({}),
        updated_at: Some(now_iso.clone()),
    })
    .expect("upsert child node");
    p.upsert_fact_edge(&FactEdgeRecord::new_explicit(
        "fn:root",
        "fn:child",
        "depends_on",
        serde_json::json!({}),
        0.9,
    ))
    .expect("upsert edge");
    assert!(!p.find_fact_nodes_by_name("contract_root").expect("find_fact_nodes_by_name").is_empty());
    let sub = p.traverse_fact_graph("fn:root", 2).expect("traverse_fact_graph");
    assert_eq!(sub.edges.len(), 1);
    let sub_filtered = p
        .traverse_fact_graph_filtered("fn:root", 2, 0.8, Some(&["L1_EXPLICIT"]))
        .expect("traverse_fact_graph_filtered");
    assert_eq!(sub_filtered.edges.len(), 1);
    p.update_fact_node_embedding("fn:root", &[0.5, 0.5])
        .expect("update_fact_node_embedding");
    assert_eq!(p.get_fact_node_embedding("fn:root").expect("get_fact_node_embedding").len(), 2);
    assert_eq!(p.delete_fact_edges_by_tier("L1_EXPLICIT").expect("delete_fact_edges_by_tier"), 1);
    assert_eq!(p.delete_fact_node("fn:child").expect("delete_fact_node"), 1);

    // 7. Coordination locks & wait queue
    let active_lock = CoordinationLock {
        lock_id: "lock-active-1".into(),
        resource_type: "port".into(),
        resource_id: "18080".into(),
        scope: "exclusive".into(),
        holder_agent: "agent-a".into(),
        holder_pid: Some(1111),
        acquired_at: now_iso.clone(),
        expires_at: future_iso.clone(),
        metadata: None,
    };
    let expired_lock = CoordinationLock {
        lock_id: "lock-exp-1".into(),
        resource_type: "port".into(),
        resource_id: "18081".into(),
        scope: "exclusive".into(),
        holder_agent: "agent-b".into(),
        holder_pid: Some(2222),
        acquired_at: expired_iso.clone(),
        expires_at: expired_iso.clone(),
        metadata: None,
    };
    assert!(p.insert_coordination_lock(&active_lock).expect("insert active lock"));
    assert!(p.insert_coordination_lock(&expired_lock).expect("insert expired lock"));
    assert!(p.count_expired_coordination_locks().expect("count expired") >= 1);
    assert!(p.gc_expired_coordination_locks().expect("gc expired") >= 1);
    assert!(p.get_coordination_lock("port", "18080").expect("get lock").is_some());
    assert_eq!(p.list_coordination_locks(Some("port")).expect("list locks").len(), 1);
    assert!(p.delete_coordination_lock("lock-active-1").expect("delete lock"));

    p.enqueue_lock_wait(&LockWaitEntry {
        wait_id: "wait-1".into(),
        resource_type: "port".into(),
        resource_id: "18080".into(),
        scope: "exclusive".into(),
        waiting_agent: "agent-c".into(),
        priority: 10,
        enqueued_at: now_iso.clone(),
        timeout_at: future_iso,
        status: "waiting".into(),
    })
    .expect("enqueue_lock_wait");
    assert_eq!(p.list_lock_wait_queue(Some("port"), Some("18080")).expect("list wait").len(), 1);
    assert!(p.pop_next_lock_waiter("port", "18080").expect("pop waiter").is_some());
    assert!(p.update_lock_wait_status("wait-1", "acquired").expect("update wait status"));

    // 8. Ecosystem catalogs
    p.upsert_mcp_catalog(&McpCatalogRecord {
        id: "mcp-1".into(),
        server_name: "codegraph".into(),
        client_source: "codex".into(),
        transport: "stdio".into(),
        command_or_url: "codegraph mcp".into(),
        tools_json: serde_json::json!(["codegraph_explore"]),
        tool_count: 1,
        est_total_tokens: 120,
        status: "active".into(),
        last_scanned_at: Some(now_iso.clone()),
    })
    .expect("upsert_mcp_catalog");
    assert!(!p.list_mcp_catalog().expect("list_mcp_catalog").is_empty());

    p.upsert_skill_catalog(&SkillCatalogRecord {
        id: "sk-1".into(),
        skill_name: "agent-body-guide".into(),
        root_source: "/skills".into(),
        skill_path: "/skills/agent-body-guide/SKILL.md".into(),
        description: "guide".into(),
        triggers: vec!["body".into()],
        est_tokens: 200,
        has_scripts: true,
        has_references: false,
        status: "active".into(),
        last_scanned_at: Some(now_iso.clone()),
    })
    .expect("upsert_skill_catalog");
    assert!(!p.list_skills_catalog().expect("list_skills_catalog").is_empty());

    p.upsert_external_service(&ExternalServiceRecord {
        id: "svc-1".into(),
        service_name: "ollama".into(),
        category: "llm".into(),
        endpoint: "http://127.0.0.1:11434".into(),
        protocol: "http".into(),
        capabilities: "embeddings".into(),
        auth_type: "none".into(),
        auth_env_var: None,
        health_endpoint: Some("http://127.0.0.1:11434/api/tags".into()),
        usage_example: None,
        status: "active".into(),
        last_checked_at: Some(now_iso.clone()),
    })
    .expect("upsert_external_service");
    assert!(!p.list_external_services(Some("llm")).expect("list_external_services").is_empty());

    // 9. Benchmark & Effectiveness Ledger
    p.insert_benchmark_run(&BenchmarkRunRecord {
        run_id: "bench-contract-1".into(),
        suite_name: "contract".into(),
        git_commit: "deadbeef".into(),
        app_version: "1.1.0".into(),
        host_fingerprint: serde_json::json!({"os": "test"}),
        workload_count: 1,
        total_baseline_tokens: 1000,
        total_body_tokens: 100,
        overall_token_savings_pct: 90.0,
        overall_speedup_factor: 10.0,
        total_hazards_intercepted: 1,
        total_noise_blocked: 5,
        sla_passed: true,
        results_json: serde_json::json!({"ok": true}),
        report_sha256: "a".repeat(64),
        duration_ms: 12,
        created_at: now_iso.clone(),
    })
    .expect("insert_benchmark_run");
    assert!(p.get_benchmark_run("bench-contract-1").expect("get_benchmark_run").is_some());
    assert!(!p.list_benchmark_runs(10, false).expect("list_benchmark_runs").is_empty());
    assert!(p.delete_benchmark_run("bench-contract-1").expect("delete_benchmark_run"));

    p.insert_effectiveness_event(&EffectivenessLedgerRecord {
        event_id: "eff-contract-1".into(),
        session_id: "sess-contract".into(),
        source_channel: "mcp".into(),
        tool_or_action: "body_brief".into(),
        provenance_rule: "PR-01".into(),
        baseline_tokens: 500,
        body_tokens: 50,
        tokens_saved: 450,
        baseline_rounds: 3,
        body_rounds: 1,
        rounds_saved: 2,
        hazard_intercepted: 0,
        noise_blocked: 0,
        elapsed_us: 800,
        evidence_summary: "contract event".into(),
        created_at: now_iso.clone(),
    })
    .expect("insert_effectiveness_event");
    let eff = p
        .query_effectiveness_ledger("7d", Some("body_brief"), 10)
        .expect("query_effectiveness_ledger");
    assert_eq!(eff.total_events, 1);
    assert_eq!(eff.total_body_tokens, 50);

    // 10. Mesh dialogues & transfers
    p.insert_mesh_dialogue(&MeshDialogueRecord {
        dialogue_id: "dlg-1".into(),
        thread_id: "th-1".into(),
        from_node: "node-a".into(),
        from_agent: "agent-a".into(),
        to_node: "node-b".into(),
        to_agent: "agent-b".into(),
        intent: "ASK_CONTEXT".into(),
        content: "status?".into(),
        redaction_hits: 0,
        injection_flagged: false,
        verified_signature: true,
        status: "received".into(),
        created_at: now_iso.clone(),
    })
    .expect("insert_mesh_dialogue");
    assert_eq!(p.list_mesh_dialogues(10).expect("list_mesh_dialogues").len(), 1);
    assert!(p.update_mesh_dialogue_status("dlg-1", "acked").expect("update dialogue"));

    p.insert_mesh_transfer(&MeshTransferRecord {
        transfer_id: "tx-1".into(),
        from_node: "node-a".into(),
        from_agent: "agent-a".into(),
        to_node: "node-b".into(),
        file_name: "patch.diff".into(),
        size_bytes: 128,
        sha256: "b".repeat(64),
        inbox_path: "/tmp/inbox/patch.diff".into(),
        secret_warnings: 0,
        verified_signature: true,
        status: "quarantined".into(),
        accepted_path: None,
        created_at: now_iso.clone(),
        updated_at: now_iso.clone(),
    })
    .expect("insert_mesh_transfer");
    assert_eq!(p.list_mesh_transfers(10).expect("list_mesh_transfers").len(), 1);
    assert!(p
        .update_mesh_transfer_status("tx-1", "accepted", Some("/tmp/accepted/patch.diff"))
        .expect("update transfer"));

    // 11. Audit events & summary
    p.insert_audit_event(&AuditEventRecord {
        event_id: "aud-contract-1".into(),
        trace_id: "tr-1".into(),
        session_id: "sess-1".into(),
        domain: "IN_AGENT".into(),
        actor_kind: "mcp_client".into(),
        actor_id: "agent-body".into(),
        source_channel: "mcp".into(),
        category: "tool_call".into(),
        action: "body_brief".into(),
        target_type: "host".into(),
        target_id: "localhost".into(),
        concurrency_mode: None,
        outcome: "success".into(),
        before_after_delta: serde_json::json!({}),
        elapsed_us: 250,
        evidence_sha256: "d".repeat(64),
        created_at: now_iso.clone(),
    })
    .expect("insert_audit_event");
    assert_eq!(
        p.query_audit_events(&AuditQueryFilter {
            domain: Some("IN_AGENT".into()),
            limit: 10,
            ..Default::default()
        })
        .expect("query_audit_events")
        .len(),
        1
    );
    assert_eq!(p.audit_domain_summary("7d").expect("audit_domain_summary").total_events, 1);
    p.prune_old_audit_events(&expired_iso).expect("prune_old_audit_events");

    // 12. Body checkpoints
    p.insert_body_checkpoint(&BodyCheckpointRecord {
        checkpoint_id: "cp-contract-1".into(),
        body_id: "body-contract".into(),
        from_brain: "codex".into(),
        session_id: "sess-cp".into(),
        goal_summary: "verify SPI".into(),
        active_files: vec!["src/lib.rs".into()],
        active_locks: vec![],
        verified_facts: vec!["303 unit tests pass".into()],
        open_blockers: vec![],
        next_step_hint: "commit".into(),
        token_budget: 250,
        status: "active".into(),
        evidence_sha256: "e".repeat(64),
        created_at: now_iso.clone(),
        resumed_by_brain: None,
        resumed_at: None,
        tx_epoch: 7,
        fast_weight_snapshot_id: None,
        fast_weight_base_model: None,
        workspace_root: None,
    })
    .expect("insert_body_checkpoint");
    assert!(p
        .get_latest_body_checkpoint("body-contract", None, "active")
        .expect("get_latest_body_checkpoint")
        .is_some());
    assert_eq!(
        p.list_body_checkpoints(Some("active"), 10)
            .expect("list_body_checkpoints")
            .len(),
        1
    );
    assert!(p
        .mark_body_checkpoint_resumed("cp-contract-1", "claude-code", &now_iso)
        .expect("mark_body_checkpoint_resumed"));

}

#[test]
fn test_sqlite_storage_spi_contract() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite in-memory");
    run_shared_spi_contract(&provider, "sqlite");
    assert_auxiliary_narrow_stores_roundtrip(&provider, &provider, &provider, "sqlite");
}

#[test]
fn test_duckdb_storage_spi_contract() {
    let provider = DuckDbStorageProvider::open_in_memory().expect("duckdb in-memory");
    run_shared_spi_contract(&provider, "duckdb");
    assert_auxiliary_narrow_stores_roundtrip(&provider, &provider, &provider, "duckdb");
}

fn assert_auxiliary_narrow_stores_roundtrip(
    bench: &dyn BenchmarkStore,
    mesh: &dyn MeshStore,
    cont: &dyn ContinuityStore,
    tag: &str,
) {
    let now = chrono::Utc::now().to_rfc3339();
    let run_id = format!("bench-aux-{tag}");
    bench
        .insert_benchmark_run(&BenchmarkRunRecord {
            run_id: run_id.clone(), suite_name: "narrow".into(), git_commit: "deadbeef".into(),
            app_version: "1.2.0".into(), host_fingerprint: serde_json::json!({"os": "test"}),
            workload_count: 1, total_baseline_tokens: 100, total_body_tokens: 20,
            overall_token_savings_pct: 80.0, overall_speedup_factor: 5.0,
            total_hazards_intercepted: 0, total_noise_blocked: 1, sla_passed: true,
            results_json: serde_json::json!({"ok": true}), report_sha256: "c".repeat(64),
            duration_ms: 4, created_at: now.clone(),
        })
        .expect("narrow insert_benchmark_run");
    assert!(bench.get_benchmark_run(&run_id).expect("narrow get_benchmark_run").is_some());
    assert!(!bench.list_benchmark_runs(10, true).expect("narrow list_benchmark_runs").is_empty());
    assert!(bench.delete_benchmark_run(&run_id).expect("narrow delete_benchmark_run"));

    let dlg_id = format!("dlg-aux-{tag}");
    mesh.insert_mesh_dialogue(&MeshDialogueRecord {
        dialogue_id: dlg_id.clone(), thread_id: "th-aux".into(), from_node: "n1".into(),
        from_agent: "a1".into(), to_node: "n2".into(), to_agent: "a2".into(),
        intent: "ASK_CONTEXT".into(), content: "ping".into(), redaction_hits: 0,
        injection_flagged: false, verified_signature: true, status: "received".into(),
        created_at: now.clone(),
    }).expect("narrow insert_mesh_dialogue");
    assert!(mesh.update_mesh_dialogue_status(&dlg_id, "acked").expect("narrow update_mesh_dialogue_status"));

    let tx_id = format!("tx-aux-{tag}");
    mesh.insert_mesh_transfer(&MeshTransferRecord {
        transfer_id: tx_id.clone(), from_node: "n1".into(), from_agent: "a1".into(),
        to_node: "n2".into(), file_name: "note.md".into(), size_bytes: 16,
        sha256: "d".repeat(64), inbox_path: "/tmp/note.md".into(), secret_warnings: 0,
        verified_signature: true, status: "quarantined".into(), accepted_path: None,
        created_at: now.clone(), updated_at: now.clone(),
    }).expect("narrow insert_mesh_transfer");
    assert!(mesh.update_mesh_transfer_status(&tx_id, "accepted", Some("/tmp/accepted/note.md")).expect("narrow update_mesh_transfer_status"));

    let cp_id = format!("cp-aux-{tag}");
    let body_id = format!("body-aux-{tag}");
    cont.insert_body_checkpoint(&BodyCheckpointRecord {
        checkpoint_id: cp_id.clone(), body_id: body_id.clone(), from_brain: "codex".into(),
        session_id: "sess-aux".into(), goal_summary: "narrow continuity".into(),
        active_files: vec![], active_locks: vec![], verified_facts: vec![],
        open_blockers: vec![], next_step_hint: "done".into(), token_budget: 100,
        status: "active".into(), evidence_sha256: "e".repeat(64), created_at: now.clone(),
        resumed_by_brain: None, resumed_at: None, tx_epoch: 1,
        fast_weight_snapshot_id: None, fast_weight_base_model: None,
        workspace_root: None,
    }).expect("narrow insert_body_checkpoint");
    assert!(cont.get_latest_body_checkpoint(&body_id, None, "active").expect("narrow get_latest_body_checkpoint").is_some());
    assert!(cont.mark_body_checkpoint_resumed(&cp_id, "agy", &now).expect("narrow mark_body_checkpoint_resumed"));
}

#[derive(Default)]
struct MemoryEventLogStore {
    events: Mutex<Vec<KernelEventRecord>>,
}

impl EventLogStore for MemoryEventLogStore {
    fn event_append(&self, stream: &str, event: &KernelEventRecord) -> anyhow::Result<()> {
        let mut stored = event.clone();
        if stored.stream.is_empty() {
            stored.stream = stream.to_string();
        }
        self.events.lock().expect("lock events").push(stored);
        Ok(())
    }

    fn event_query(&self, filter: &EventQueryFilter) -> anyhow::Result<Vec<KernelEventRecord>> {
        let events = self.events.lock().expect("lock events");
        let limit = if filter.limit == 0 { events.len() } else { filter.limit };
        Ok(events
            .iter()
            .filter(|event| {
                filter
                    .stream
                    .as_ref()
                    .is_none_or(|stream| &event.stream == stream)
            })
            .take(limit)
            .cloned()
            .collect())
    }
}

struct AuditOnlyStore;

impl AuditStore for AuditOnlyStore {
    fn insert_audit_event(&self, _rec: &AuditEventRecord) -> anyhow::Result<()> {
        Ok(())
    }
}

fn sample_event(event_id: &str) -> KernelEventRecord {
    KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: event_id.to_string(),
        stream: "audit".to_string(),
        event_type: "audit.test".to_string(),
        source_ext: "test".to_string(),
        entity_id: None,
        occurred_at: chrono::Utc::now().to_rfc3339(),
        payload: serde_json::json!({ "ok": true }),
        evidence_sha256: String::new(),
        action: None,
    }
}

fn assert_unsupported(err: anyhow::Error, capability_operation: &str) {
    assert!(
        err.to_string()
            .contains(&format!("Unsupported storage capability `{}`", capability_operation)),
        "unexpected error: {}",
        err
    );
}

fn assert_event_log_roundtrip(store: &dyn EventLogStore, prefix: &str) {
    let mut event = sample_event(&format!("{}-event-1", prefix));
    event.stream = "contract".to_string();
    event.source_ext = "contract_test".to_string();
    store.event_append("contract", &event).expect("append event");
    store.event_append("contract", &event).expect("idempotent append");
    assert_eq!(store.event_get(&event.event_id).expect("get event"), Some(event.clone()));

    let mut conflict = event.clone();
    conflict.payload = serde_json::json!({ "changed": true });
    assert!(store.event_append("contract", &conflict).is_err());

    let mut future = event.clone();
    future.schema_version = 2;
    assert!(store.event_append("contract", &future).is_err());

    let rows = store
        .event_query(&EventQueryFilter {
            stream: Some("contract".to_string()),
            source_ext: Some("contract_test".to_string()),
            limit: 10,
            ..Default::default()
        })
        .expect("query events");
    assert_eq!(rows.len(), 1);

    let mut replaced = sample_event(&format!("{}-event-2", prefix));
    replaced.stream = "contract".to_string();
    replaced.source_ext = "contract_test".to_string();
    assert_eq!(
        store
            .event_replace_stream("contract", "contract_test", &[replaced.clone()])
            .expect("replace stream"),
        1
    );
    assert!(store.event_get(&event.event_id).expect("get replaced").is_none());
    assert_eq!(
        store.event_get(&replaced.event_id).expect("get replacement"),
        Some(replaced.clone())
    );
    let mut future_replacement = replaced.clone();
    future_replacement.schema_version = 2;
    assert!(store
        .event_replace_stream("contract", "contract_test", &[future_replacement])
        .is_err());
    assert_eq!(
        store.event_get(&replaced.event_id).expect("get preserved replacement"),
        Some(replaced)
    );
    assert_eq!(
        store
            .event_prune_before("contract", "2099-01-01T00:00:00+00:00")
            .expect("prune events"),
        1
    );
}

#[test]
fn test_narrow_event_log_store_can_be_implemented_alone() {
    let store = MemoryEventLogStore::default();
    store
        .event_append("audit", &sample_event("narrow-event-1"))
        .expect("append narrow event");

    let events = store
        .event_query(&EventQueryFilter {
            stream: Some("audit".to_string()),
            limit: 10,
            ..Default::default()
        })
        .expect("query narrow event");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_id, "narrow-event-1");
}

#[test]
fn test_narrow_audit_store_defaults_are_explicitly_unsupported() {
    let store: &dyn AuditStore = &AuditOnlyStore;
    store
        .insert_audit_event(&AuditEventRecord {
            event_id: "audit-only-1".into(),
            trace_id: "trace-audit-only".into(),
            session_id: "session-audit-only".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "test".into(),
            actor_id: "test".into(),
            source_channel: "test".into(),
            category: "test".into(),
            action: "insert".into(),
            target_type: "test".into(),
            target_id: "test".into(),
            concurrency_mode: None,
            outcome: "success".into(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 1,
            evidence_sha256: String::new(),
            created_at: chrono::Utc::now().to_rfc3339(),
        })
        .expect("implemented audit capability");

    assert_unsupported(
        store
            .query_audit_events(&AuditQueryFilter::default())
            .expect_err("query must be unsupported"),
        "AuditStore::query_audit_events",
    );
    assert_unsupported(
        store
            .audit_domain_summary("7d")
            .expect_err("summary must be unsupported"),
        "AuditStore::audit_domain_summary",
    );
    assert_unsupported(
        store
            .prune_old_audit_events("2099-01-01T00:00:00+00:00")
            .expect_err("prune must be unsupported"),
        "AuditStore::prune_old_audit_events",
    );
    assert_unsupported(
        store
            .list_all_audit_events()
            .expect_err("list all must be unsupported"),
        "AuditStore::list_all_audit_events",
    );
    assert_unsupported(
        store
            .replace_audit_projection(&[])
            .expect_err("replace must be unsupported"),
        "AuditStore::replace_audit_projection",
    );
}

#[test]
fn test_flagship_event_log_store_roundtrip_and_prune() {
    let sqlite = SqliteStorageProvider::open_in_memory().expect("sqlite in-memory");
    let duckdb = DuckDbStorageProvider::open_in_memory().expect("duckdb in-memory");
    assert_event_log_roundtrip(&sqlite, "sqlite");
    assert_event_log_roundtrip(&duckdb, "duckdb");
}

#[test]
fn test_sqlite_legacy_event_rows_default_to_schema_v1() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy-events.db");
    {
        let conn = rusqlite::Connection::open(&path).expect("open legacy sqlite");
        conn.execute_batch(
            "CREATE TABLE kernel_event_log (
                epoch_seq INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id TEXT NOT NULL UNIQUE,
                stream TEXT NOT NULL,
                event_type TEXT NOT NULL,
                source_ext TEXT NOT NULL,
                entity_id TEXT,
                occurred_at TEXT NOT NULL,
                payload_json TEXT NOT NULL DEFAULT '{}',
                evidence_sha256 TEXT NOT NULL,
                action_id TEXT,
                action_json TEXT
            );",
        )
        .expect("create legacy event table");
        conn.execute(
            "INSERT INTO kernel_event_log
                (event_id, stream, event_type, source_ext, entity_id, occurred_at, payload_json, evidence_sha256, action_id, action_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                "legacy-event-1",
                "audit",
                "audit.test",
                "test",
                None::<String>,
                "2026-12-01T00:00:00Z",
                "{}",
                "",
                None::<String>,
                None::<String>
            ],
        )
        .expect("insert legacy event");
    }

    let provider = SqliteStorageProvider::open(&path).expect("migrate legacy sqlite");
    let event = provider
        .event_get("legacy-event-1")
        .expect("read migrated event")
        .expect("legacy event");
    assert_eq!(event.schema_version, agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION);

    {
        let conn = provider.conn();
        let conn = conn.lock().expect("lock sqlite");
        conn.execute(
            "UPDATE kernel_event_log SET schema_version = 2 WHERE event_id = ?1",
            ["legacy-event-1"],
        )
        .expect("set future version");
    }
    assert!(provider.event_get("legacy-event-1").is_err());
}

#[test]
fn test_duckdb_silent_storage_defaults_are_explicitly_unsupported() {
    let provider = DuckDbStorageProvider::open_in_memory().expect("duckdb in-memory");
    let custom = ScanPolicy {
        id: "duck-policy-temp".into(),
        path_pattern: "**/duck_temp/**".into(),
        tier: "shallow".into(),
        max_depth: 2,
        enable_fts: false,
        enable_vec: false,
        enable_graph: false,
        notes: Some("temp policy for delete_scan_policy contract".into()),
    };
    provider
        .upsert_scan_policy(&custom)
        .expect("upsert_scan_policy");
    assert!(
        provider
            .get_scan_policies()
            .expect("get_scan_policies after upsert")
            .iter()
            .any(|p| p.id == custom.id),
        "inserted scan policy must be present"
    );
    provider
        .delete_scan_policy(&custom.id, &custom.path_pattern)
        .expect("delete_scan_policy");
    assert!(
        provider
            .get_scan_policies()
            .expect("get_scan_policies after delete")
            .iter()
            .all(|p| p.id != custom.id),
        "deleted scan policy must be removed"
    );
    assert_unsupported(
        provider
            .set_fuzzy_index_enabled(true)
            .expect_err("set_fuzzy_index_enabled must be unsupported"),
        "StorageProvider::set_fuzzy_index_enabled",
    );
}

#[test]
fn test_pg_narrow_store_contracts() {
    let Some(temp_db) = pg::TempPgDatabase::try_create() else {
        return;
    };
    let provider = PgStorageProvider::connect(&temp_db.pg_url).expect("connect pg provider");
    let store: &dyn StorageProvider = &provider;
    let now = chrono::Utc::now();
    let now_iso = now.to_rfc3339();
    let future_iso = (now + chrono::Duration::hours(1)).to_rfc3339();

    store
        .insert_audit_event(&AuditEventRecord {
            event_id: "audit-pg-narrow-1".into(),
            trace_id: "trace-pg-narrow".into(),
            session_id: "session-pg-narrow".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "test".into(),
            actor_id: "test".into(),
            source_channel: "test".into(),
            category: "test".into(),
            action: "insert".into(),
            target_type: "test".into(),
            target_id: "test".into(),
            concurrency_mode: None,
            outcome: "success".into(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 1,
            evidence_sha256: String::new(),
            created_at: now_iso.clone(),
        })
        .expect("insert pg audit event");
    assert_eq!(
        store
            .query_audit_events(&AuditQueryFilter {
                domain: Some("IN_AGENT".into()),
                limit: 10,
                ..Default::default()
            })
            .expect("query pg audit events")
            .len(),
        1
    );
    assert_eq!(
        store
            .audit_domain_summary("7d")
            .expect("pg audit summary")
            .total_events,
        1
    );
    store
        .prune_old_audit_events(&future_iso)
        .expect("prune pg audit events");

    let lock = CoordinationLock {
        lock_id: "lock-pg-narrow-1".into(),
        resource_type: "port".into(),
        resource_id: "19081".into(),
        scope: "exclusive".into(),
        holder_agent: "agent-pg".into(),
        holder_pid: None,
        acquired_at: now_iso.clone(),
        expires_at: future_iso.clone(),
        metadata: None,
    };
    assert!(store
        .insert_coordination_lock(&lock)
        .expect("insert pg lock"));
    assert!(store
        .get_coordination_lock("port", "19081")
        .expect("get pg lock")
        .is_some());
    assert_eq!(
        store
            .list_coordination_locks(Some("port"))
            .expect("list pg locks")
            .len(),
        1
    );
    assert!(store
        .delete_coordination_lock("lock-pg-narrow-1")
        .expect("delete pg lock"));

    store
        .enqueue_lock_wait(&LockWaitEntry {
            wait_id: "wait-pg-narrow-1".into(),
            resource_type: "port".into(),
            resource_id: "19081".into(),
            scope: "exclusive".into(),
            waiting_agent: "agent-pg-wait".into(),
            priority: 10,
            enqueued_at: now_iso,
            timeout_at: future_iso,
            status: "waiting".into(),
        })
        .expect("enqueue pg waiter");
    assert_eq!(
        store
            .list_lock_wait_queue(Some("port"), Some("19081"))
            .expect("list pg waiters")
            .len(),
        1
    );
    assert!(store
        .pop_next_lock_waiter("port", "19081")
        .expect("pop pg waiter")
        .is_some());
    assert!(store
        .update_lock_wait_status("wait-pg-narrow-1", "acquired")
        .expect("update pg waiter"));

    assert_event_log_roundtrip(store, "pg");
    assert_auxiliary_narrow_stores_roundtrip(&provider, &provider, &provider, "pg");
}

#[test]
fn test_pg_memory_trust_contract() {
    let Some(temp_db) = pg::TempPgDatabase::try_create() else {
        return;
    };
    let provider = PgStorageProvider::connect(&temp_db.pg_url).expect("connect pg provider");
    let store: &dyn StorageProvider = &provider;
    let mut memory = MemoryRecord {
        id: "pg-memory-trust-1".to_string(),
        memory_type: "fact".to_string(),
        content: "PostgreSQL memory trust contract preserves provenance".to_string(),
        summary: Some("memory trust".to_string()),
        source_agent: Some("agent-pg".to_string()),
        source_session: Some("session-pg".to_string()),
        tags: vec!["trust".to_string()],
        weight: 0.9,
        pinned: false,
        status: "active".to_string(),
        embedding: vec![],
        provenance: "pg:contract".to_string(),
        confidence: 0.91,
        trust_level: "high".to_string(),
        expires_at: None,
        last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
    };
    store.insert_memory(&memory).expect("insert pg memory");
    let recalled = store
        .search_memories_fts("memory trust contract", 10)
        .expect("search pg memory")
        .into_iter()
        .find(|item| item.id == memory.id)
        .expect("recall pg memory");
    assert_eq!(recalled.provenance, "pg:contract");
    assert_eq!(recalled.confidence, 0.91);
    assert_eq!(recalled.trust_level, "high");
    assert!(recalled.contradiction_refs.is_empty());

    let mut low_trust = memory.clone();
    low_trust.id = "pg-memory-low".to_string();
    low_trust.content = "low trust PostgreSQL memory must stay quarantined".to_string();
    low_trust.trust_level = "low".to_string();
    store.insert_memory(&low_trust).expect("insert low trust pg memory");
    assert!(!store
        .search_memories_fts("low trust PostgreSQL memory", 10)
        .expect("search low trust pg memory")
        .iter()
        .any(|item| item.id == low_trust.id));

    let mut contradicted = memory.clone();
    contradicted.id = "pg-memory-contradicted".to_string();
    contradicted.content = "contradicted PostgreSQL memory high trust visible".to_string();
    contradicted.contradiction_refs = vec!["contra-pg".to_string()];
    store.insert_memory(&contradicted).expect("insert contradicted pg memory");
    let pg_high_contra = store
        .search_memories_fts("contradicted PostgreSQL memory high trust", 10)
        .expect("search contradicted high trust pg memory");
    assert!(
        pg_high_contra
            .iter()
            .any(|item| item.id == contradicted.id && item.contradiction_refs == vec!["contra-pg".to_string()]),
        "high-trust contradicted PG memory must remain visible for conflict badge surfacing"
    );

    let mut contradicted_med = memory.clone();
    contradicted_med.id = "pg-memory-contradicted-med".to_string();
    contradicted_med.content = "contradicted medium PostgreSQL memory quarantined".to_string();
    contradicted_med.trust_level = "medium".to_string();
    contradicted_med.contradiction_refs = vec!["contra-pg".to_string()];
    store.insert_memory(&contradicted_med).expect("insert contradicted medium pg memory");
    assert!(!store
        .search_memories_fts("contradicted medium PostgreSQL memory", 10)
        .expect("search contradicted medium pg memory")
        .iter()
        .any(|item| item.id == contradicted_med.id));
    assert!(store
        .list_all_memories(50)
        .expect("list all pg memories")
        .iter()
        .any(|item| item.id == contradicted.id && item.contradiction_refs == vec!["contra-pg".to_string()]));

    // R6-3 Slice 1: PG MemoryGovernanceStore contract
    let pg_got = store
        .get_memory_by_id(&contradicted.id)
        .expect("pg get_memory_by_id hit")
        .expect("pg contradicted present");
    assert_eq!(pg_got.contradiction_refs, vec!["contra-pg".to_string()]);
    assert!(store.get_memory_by_id("pg-nonexistent-id").expect("pg miss").is_none());
    let pg_q = store
        .list_quarantined_memories(20, Some("PostgreSQL"))
        .expect("pg quarantined filtered");
    assert!(pg_q.iter().any(|m| m.id == contradicted.id));
    assert!(pg_q.iter().all(|m| m.is_quarantined()));
    assert!(store
        .list_quarantined_memories(20, Some("100%_literal_no_match"))
        .expect("pg like wildcard escaped")
        .is_empty());
    assert!(store.list_quarantined_memories(0, None).expect("pg limit zero").is_empty());

    memory.id = "pg-memory-expired".to_string();
    memory.content = "expired PostgreSQL memory trust contract".to_string();
    memory.expires_at = Some("2000-01-01T00:00:00Z".to_string());
    store.insert_memory(&memory).expect("insert expired pg memory");
    assert!(!store
        .search_memories_fts("expired PostgreSQL memory", 10)
        .expect("search expired pg memory")
        .iter()
        .any(|item| item.id == memory.id));

    // R6-2 T6-1 / T6-2 PG 契约校验：纯读 FTS + MemoryTouchStore + archive 清向量 + f32le 向量往返
    let mut pg_emb = memory.clone();
    pg_emb.id = "pg-memory-emb-contract".to_string();
    pg_emb.expires_at = None;
    pg_emb.content = "pg compact vector archive clearing contract".to_string();
    pg_emb.embedding = vec![0.125, -0.75, 1.5];
    store.insert_memory(&pg_emb).expect("insert pg emb mem");
    let pg_fts = store
        .search_memories_fts("pg compact vector archive clearing", 10)
        .expect("fts pg emb");
    let pg_hit = pg_fts.iter().find(|item| item.id == pg_emb.id).expect("pg fts hit");
    assert_eq!(pg_hit.access_count, 0, "PG FTS 必须保持纯读");
    assert_eq!(pg_hit.embedding, vec![0.125, -0.75, 1.5]);
    assert_eq!(store.touch_memories_accessed(&[&pg_emb.id]).expect("pg touch"), 1);
    assert_eq!(store.touch_memories_accessed(&[&pg_emb.id]).expect("pg cooldown"), 0);
    assert_eq!(store.update_memory_status(&pg_emb.id, "archived").expect("pg archive"), 1);
    let pg_archived = store
        .list_all_memories(100)
        .expect("pg list archived")
        .into_iter()
        .find(|item| item.id == pg_emb.id)
        .expect("pg archived exists");
    assert!(pg_archived.embedding.is_empty(), "PG 归档必须清空向量");
}

#[test]
fn test_batch1_lock_timezone_session_and_duckdb_fencing() {
    let now = chrono::Utc::now();
    let now_iso = now.to_rfc3339();
    // Use +08:00 timezone offset so naive lexical comparison against UTC RFC3339 fails if not normalized
    let tz_plus8 = chrono::FixedOffset::east_opt(8 * 3600).expect("offset");
    let exp_plus8 = (now + chrono::Duration::seconds(30))
        .with_timezone(&tz_plus8)
        .to_rfc3339();
    let future_iso = (now + chrono::Duration::hours(2)).to_rfc3339();

    // 1. SQLite mixed-timezone renewal & cross-session fencing
    let sqlite = SqliteStorageProvider::open_in_memory().expect("sqlite");
    let lock = CoordinationLock {
        lock_id: "lock-sess-sqlite-1".into(),
        resource_type: "file".into(),
        resource_id: "/tmp/sess_guard_sqlite.rs".into(),
        scope: "exclusive".into(),
        holder_agent: "agent-a".into(),
        holder_pid: Some(1234),
        acquired_at: now_iso.clone(),
        expires_at: exp_plus8.clone(),
        metadata: Some(serde_json::json!({"session_id": "sess-A"})),
    };
    assert!(sqlite.insert_coordination_lock(&lock).expect("insert sqlite lock"));
    assert!(
        !sqlite
            .renew_coordination_lock_for_session(&lock.lock_id, "agent-a", Some("sess-B"), &future_iso, None)
            .expect("sqlite cross-session renew"),
        "cross-session renew must be rejected by SQLite"
    );
    assert!(
        sqlite
            .renew_coordination_lock_for_session(&lock.lock_id, "agent-a", Some("sess-A"), &future_iso, None)
            .expect("sqlite same-session mixed-tz renew"),
        "same-session +08:00 lock must renew in SQLite"
    );
    assert!(
        !sqlite
            .delete_coordination_lock_scoped(&lock.lock_id, "agent-a", LockSessionScope::Require(Some("sess-B")))
            .expect("sqlite cross-session delete"),
        "cross-session delete must be rejected by SQLite"
    );
    assert!(
        sqlite
            .delete_coordination_lock_scoped(&lock.lock_id, "agent-a", LockSessionScope::Require(Some("sess-A")))
            .expect("sqlite same-session delete"),
        "same-session delete must succeed in SQLite"
    );

    // 2. DuckDB cross-session fencing & monotonic fencing token seeded from kernel_event_log after GC
    let duck = DuckDbStorageProvider::open_in_memory().expect("duckdb");
    let dlock = CoordinationLock {
        lock_id: "lock-sess-duck-1".into(),
        resource_type: "file".into(),
        resource_id: "/tmp/sess_guard_duck.rs".into(),
        scope: "exclusive".into(),
        holder_agent: "agent-a".into(),
        holder_pid: Some(1234),
        acquired_at: now_iso.clone(),
        expires_at: exp_plus8,
        metadata: Some(serde_json::json!({"session_id": "sess-A"})),
    };
    assert!(duck.insert_coordination_lock(&dlock).expect("insert duck lock"));
    assert!(
        !duck
            .renew_coordination_lock_for_session(&dlock.lock_id, "agent-a", Some("sess-B"), &future_iso, None)
            .expect("duck cross-session renew"),
        "cross-session renew must be rejected by DuckDB"
    );
    assert!(
        !duck
            .delete_coordination_lock_scoped(&dlock.lock_id, "agent-a", LockSessionScope::Require(Some("sess-B")))
            .expect("duck cross-session delete"),
        "cross-session delete must be rejected by DuckDB"
    );
    assert!(
        duck
            .delete_coordination_lock_scoped(&dlock.lock_id, "agent-a", LockSessionScope::Require(Some("sess-A")))
            .expect("duck same-session delete"),
        "same-session delete must succeed in DuckDB"
    );
    // Insert a fencing_token event into kernel_event_log with NO remaining locks (simulating lock GC)
    let mut ev = sample_event("ev-lock-old-gc");
    ev.stream = "coordination".to_string();
    ev.event_type = "coordination.lock.acquired".to_string();
    ev.source_ext = "core".to_string();
    ev.entity_id = Some("lock-old-gc".to_string());
    ev.payload = serde_json::json!({"fencing_token": 42});
    duck.event_append("coordination", &ev).expect("append duck event");
    let t1 = duck.next_fencing_token().expect("duck next fencing 1");
    let t2 = duck.next_fencing_token().expect("duck next fencing 2");
    assert!(t1 > 42, "DuckDB fencing token must advance past kernel_event_log max (got {t1})");
    assert_eq!(t2, t1 + 1, "DuckDB fencing token must stay strictly monotonic");

    // 3. PG cross-session negative check when local PG test instance is available
    if let Some(temp_db) = pg::TempPgDatabase::try_create() {
        let pg_provider = PgStorageProvider::connect(&temp_db.pg_url).expect("connect pg");
        let plock = CoordinationLock {
            lock_id: "lock-sess-pg-1".into(),
            resource_type: "file".into(),
            resource_id: "/tmp/sess_guard_pg.rs".into(),
            scope: "exclusive".into(),
            holder_agent: "agent-a".into(),
            holder_pid: Some(1234),
            acquired_at: now_iso,
            expires_at: future_iso.clone(),
            metadata: Some(serde_json::json!({"session_id": "sess-A"})),
        };
        assert!(pg_provider.insert_coordination_lock(&plock).expect("insert pg lock"));
        assert!(
            !pg_provider
                .renew_coordination_lock_for_session(&plock.lock_id, "agent-a", Some("sess-B"), &future_iso, None)
                .expect("pg cross-session renew"),
            "cross-session renew must be rejected by PG"
        );
        assert!(
            !pg_provider
                .delete_coordination_lock_scoped(&plock.lock_id, "agent-a", LockSessionScope::Require(Some("sess-B")))
                .expect("pg cross-session delete"),
            "cross-session delete must be rejected by PG"
        );
        assert!(
            pg_provider
                .delete_coordination_lock_scoped(&plock.lock_id, "agent-a", LockSessionScope::Require(Some("sess-A")))
                .expect("pg same-session delete"),
            "same-session delete must succeed in PG"
        );
    }
}
