// #[cfg(test)]
use super::*;
use crate::memory::hybrid::HybridSearchEngine;
use crate::memory::MemoryManager;
use crate::storage::duckdb_provider::DuckDbStorageProvider;
use crate::storage::migration::StorageMigrator;
use crate::storage::models::{
    FactFrameRecord, FactFrameRoleRecord, FactNodeRecord, FrameQueryFilter,
    GraphMergeLineageRecord, GraphNegCacheRecord, MemoryRecord,
};
use crate::storage::spi::StorageProvider;
use crate::storage::sqlite_provider::SqliteStorageProvider;
use crate::storage::{FactFrameStore, MemoryGovernanceStore, Storage};
use std::sync::Arc;

fn make_mem(id: &str, mtype: &str, content: &str, tags: Vec<&str>) -> MemoryRecord {
    MemoryRecord {
        id: id.to_string(),
        memory_type: mtype.to_string(),
        content: content.to_string(),
        summary: Some(content.chars().take(64).collect()),
        source_agent: Some("test-agent".to_string()),
        source_session: None,
        tags: tags.into_iter().map(str::to_string).collect(),
        weight: 1.0,
        pinned: false,
        status: "active".to_string(),
        embedding: Vec::new(),
        provenance: "self_verified".to_string(),
        confidence: 0.9,
        trust_level: "high".to_string(),
        expires_at: None,
        last_verified_at: None,
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
    }
}

fn sample_frame(
    frame_id: &str,
    kind: &str,
    predicate: &str,
    roles: Vec<(&str, &str)>,
    mem_id: &str,
    literals: serde_json::Value,
) -> FactFrameRecord {
    FactFrameRecord {
        frame_id: frame_id.to_string(),
        frame_kind: kind.to_string(),
        predicate: predicate.to_string(),
        identity_key: String::new(),
        roles: roles
            .into_iter()
            .enumerate()
            .map(|(i, (rn, eid))| FactFrameRoleRecord {
                role_name: rn.to_string(),
                entity_id: eid.to_string(),
                role_seq: i as i32,
            })
            .collect(),
        literals,
        source_memory_id: mem_id.to_string(),
        source_memory_ids: vec![mem_id.to_string()],
        source_span: None,
        evidence_count: 1,
        status: "active".to_string(),
        valid_from: None,
        valid_until: None,
        superseded_by: None,
        confidence: 0.85,
        salience_weight: 1.0,
        hit_count: 0,
        miss_count: 0,
        indexable: true,
        created_at: None,
        updated_at: None,
    }
}

#[test]
fn test_1_episodic_undated_non_collapse_vs_dated_merge() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite mem");

    // 无 event_date 的两起同名情景事件，不得塌缩合并
    let f1 = sample_frame(
        "ep-u1",
        "episodic",
        "jogged_in_park",
        vec![("actor", "user:mia"), ("place", "park:century")],
        "mem-ep-1",
        serde_json::json!({ "duration_min": 30 }),
    );
    let f2 = sample_frame(
        "ep-u2",
        "episodic",
        "jogged_in_park",
        vec![("actor", "user:mia"), ("place", "park:century")],
        "mem-ep-2",
        serde_json::json!({ "duration_min": 35 }),
    );
    let out1 = ingest_fact_frame(&provider, f1).expect("ingest ep1");
    let out2 = ingest_fact_frame(&provider, f2).expect("ingest ep2");
    assert_eq!(out1, IngestFrameOutcome::Inserted("ep-u1".to_string()));
    assert_eq!(out2, IngestFrameOutcome::Inserted("ep-u2".to_string()));

    // 同一 event_date 的重复叙述自动按发生身份键归并
    let d1 = sample_frame(
        "ep-d1",
        "episodic",
        "took_flight",
        vec![("actor", "user:mia"), ("dest", "city:tokyo")],
        "mem-ep-d1",
        serde_json::json!({ "event_date": "2026-05-02", "price_usd": 420 }),
    );
    let d2 = sample_frame(
        "ep-d2",
        "episodic",
        "took_flight",
        vec![("actor", "user:mia"), ("dest", "city:tokyo")],
        "mem-ep-d2",
        serde_json::json!({ "event_date": "2026-05-02", "price_usd": 420 }),
    );
    let dout1 = ingest_fact_frame(&provider, d1).expect("ingest d1");
    let dout2 = ingest_fact_frame(&provider, d2).expect("ingest d2");
    assert_eq!(dout1, IngestFrameOutcome::Inserted("ep-d1".to_string()));
    assert_eq!(
        dout2,
        IngestFrameOutcome::Merged {
            frame_id: "ep-d1".to_string(),
            evidence_count: 2
        }
    );
    let merged = provider
        .get_fact_frame("ep-d1")
        .expect("get")
        .expect("exists");
    assert_eq!(merged.source_memory_ids, vec!["mem-ep-d1", "mem-ep-d2"]);
}

#[test]
fn test_2_semantic_commutative_merge_and_immutable_raw_memories() {
    let p_ab = SqliteStorageProvider::open_in_memory().expect("p_ab");
    let p_ba = SqliteStorageProvider::open_in_memory().expect("p_ba");

    let raw_a = make_mem("mem-a", "fact", "agent-body 引擎使用 Rust 编写", vec!["rust"]);
    let raw_b = make_mem("mem-b", "fact", "agent-body 支持三存储引擎", vec!["rust"]);
    p_ab.insert_memory(&raw_a).expect("ins a");
    p_ab.insert_memory(&raw_b).expect("ins b");
    p_ba.insert_memory(&raw_a).expect("ins a2");
    p_ba.insert_memory(&raw_b).expect("ins b2");

    let mut fa = sample_frame(
        "sem-1",
        "semantic",
        "written_in",
        vec![("subject", "proj:agent-body"), ("object", "lang:rust")],
        "mem-a",
        serde_json::json!({ "edition": "2021" }),
    );
    fa.confidence = 0.72;
    let mut fb = sample_frame(
        "sem-2",
        "semantic",
        "written_in",
        vec![("object", "lang:rust"), ("subject", "proj:agent-body")],
        "mem-b",
        serde_json::json!({ "toolchain": "cargo" }),
    );
    fb.confidence = 0.94;
    fb.salience_weight = 1.25;

    ingest_fact_frame(&p_ab, fa.clone()).expect("ab 1");
    ingest_fact_frame(&p_ab, fb.clone()).expect("ab 2");

    ingest_fact_frame(&p_ba, fb).expect("ba 1");
    ingest_fact_frame(&p_ba, fa).expect("ba 2");

    let ik = compute_frame_identity_key(&sample_frame(
        "x",
        "semantic",
        "written_in",
        vec![("subject", "proj:agent-body"), ("object", "lang:rust")],
        "mem-a",
        serde_json::Value::Null,
    ));

    let res_ab = p_ab
        .find_active_frame_by_identity(&ik)
        .expect("find ab")
        .expect("some ab");
    let res_ba = p_ba
        .find_active_frame_by_identity(&ik)
        .expect("find ba")
        .expect("some ba");

    assert_eq!(res_ab.identity_key, res_ba.identity_key);
    assert_eq!(res_ab.evidence_count, 2);
    assert_eq!(res_ba.evidence_count, 2);
    assert_eq!(res_ab.source_memory_ids, vec!["mem-a", "mem-b"]);
    assert_eq!(res_ba.source_memory_ids, vec!["mem-a", "mem-b"]);
    assert!((res_ab.confidence - 0.94).abs() < 1e-5);
    assert!((res_ba.confidence - 0.94).abs() < 1e-5);
    assert_eq!(res_ab.literals, res_ba.literals);

    // 验证底表 memories 原文与置信度毫发未损
    let got_a = p_ab
        .get_memory_by_id("mem-a")
        .expect("get mem-a")
        .expect("some mem-a");
    assert_eq!(got_a.content, raw_a.content);
    assert!((got_a.confidence - raw_a.confidence).abs() < 1e-6);
}

#[test]
fn test_3_functional_state_predicate_supersedes_old_frame() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite");
    let old_f = sample_frame(
        "port-18080",
        "semantic",
        "listens_on_port",
        vec![("subject", "svc:agent-body-daemon"), ("port", "port:18080")],
        "mem-p1",
        serde_json::json!({ "port": 18080 }),
    );
    let new_f = sample_frame(
        "port-19090",
        "semantic",
        "listens_on_port",
        vec![("subject", "svc:agent-body-daemon"), ("port", "port:19090")],
        "mem-p2",
        serde_json::json!({ "port": 19090 }),
    );

    ingest_fact_frame(&provider, old_f).expect("ingest old");
    ingest_fact_frame(&provider, new_f).expect("ingest new");

    let old_after = provider
        .get_fact_frame("port-18080")
        .expect("get old")
        .expect("exists");
    assert_eq!(old_after.status, "superseded");
    assert_eq!(old_after.superseded_by.as_deref(), Some("port-19090"));
    assert!(old_after.valid_until.is_some());

    let new_after = provider
        .get_fact_frame("port-19090")
        .expect("get new")
        .expect("exists");
    assert_eq!(new_after.status, "active");
}

#[test]
fn test_4_reversible_entity_merge_split_and_dream_neg_cache() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite");
    provider
        .upsert_fact_node(&FactNodeRecord {
            id: "proj:agent_body".to_string(),
            node_type: "project".to_string(),
            name: "agent_body".to_string(),
            label: "agent_body".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        })
        .expect("node 1");
    provider
        .upsert_fact_node(&FactNodeRecord {
            id: "proj:agent-body".to_string(),
            node_type: "project".to_string(),
            name: "agent-body".to_string(),
            label: "agent-body".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        })
        .expect("node 2");

    let f1 = sample_frame(
        "frm-node1",
        "semantic",
        "uses_storage",
        vec![("subject", "proj:agent_body"), ("object", "sqlite")],
        "mem-n1",
        serde_json::json!({}),
    );
    let f2 = sample_frame(
        "frm-node2",
        "semantic",
        "uses_storage",
        vec![("subject", "proj:agent-body"), ("object", "postgres")],
        "mem-n2",
        serde_json::json!({}),
    );
    ingest_fact_frame(&provider, f1).expect("f1");
    ingest_fact_frame(&provider, f2).expect("f2");

    let dream1 = run_incremental_dream_cycle(&provider, 80).expect("dream 1");
    assert_eq!(dream1.merged_count, 1);
    let merge_id = dream1.merge_ids.first().expect("merge id").clone();

    // 回滚拆分恢复角色槽位并拉黑 pair_hash
    let restored = split_entity_merge(&provider, &merge_id, "误合并校准").expect("split");
    assert!(restored >= 1);

    let f1_restored = provider
        .get_fact_frame("frm-node1")
        .expect("get f1")
        .expect("some");
    let f2_restored = provider
        .get_fact_frame("frm-node2")
        .expect("get f2")
        .expect("some");
    let has_orig_entities = f1_restored
        .roles
        .iter()
        .chain(f2_restored.roles.iter())
        .any(|r| r.entity_id == "proj:agent-body")
        && f1_restored
            .roles
            .iter()
            .chain(f2_restored.roles.iter())
            .any(|r| r.entity_id == "proj:agent_body");
    assert!(has_orig_entities, "回滚后两原始实体必须各自恢复");

    // 下一轮 AutoDream 必须因 graph_neg_cache 跳过同一实体对，不再误合并
    let dream2 = run_incremental_dream_cycle(&provider, 80).expect("dream 2");
    assert_eq!(dream2.merged_count, 0);
    assert!(dream2.skipped_neg_cache >= 1);
}

#[test]
fn test_5_procedural_grounding_gate_quarantines_ungrounded_spans() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite");
    let raw = make_mem(
        "mem-proc-1",
        "experience",
        "执行 cargo test --locked --workspace 前先设置 PGHOST=127.0.0.1",
        vec!["pg"],
    );
    provider.insert_memory(&raw).expect("insert mem");

    let mut bad = sample_frame(
        "proc-bad",
        "procedural",
        "skill:run_pg_test",
        vec![("subject", "tool:cargo")],
        "mem-proc-1",
        serde_json::json!({}),
    );
    bad.source_span = Some("捏造的不存在命令 rm -rf".to_string());
    let out_bad = ingest_fact_frame(&provider, bad).expect("ingest bad");
    match out_bad {
        IngestFrameOutcome::Quarantined { frame_id, .. } => assert_eq!(frame_id, "proc-bad"),
        other => panic!("预期 Quarantined, 实际: {:?}", other),
    }

    let mut good = sample_frame(
        "proc-good",
        "procedural",
        "skill:run_pg_test",
        vec![("subject", "tool:cargo")],
        "mem-proc-1",
        serde_json::json!({}),
    );
    good.source_span = Some("cargo test --locked --workspace".to_string());
    let out_good = ingest_fact_frame(&provider, good).expect("ingest good");
    assert_eq!(out_good, IngestFrameOutcome::Inserted("proc-good".to_string()));
}

#[test]
fn test_6_privacy_non_indexable_gate_excludes_vault_from_recall() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite");
    let secret_mem = make_mem(
        "mem-secret",
        "fact",
        "生产 API secret_token_xyz 只存放在 Knowledge Vault",
        vec!["vault", "secret"],
    );
    provider.insert_memory(&secret_mem).expect("insert secret");
    let emitted = project_memory_to_frames(&provider, &secret_mem, None).expect("project secret");
    assert_eq!(emitted.len(), 1);
    let stored = provider
        .get_fact_frame(&emitted[0])
        .expect("get")
        .expect("some");
    assert!(!stored.indexable);

    let aliases = AliasCanonicalizer::default();
    let recalled = recall_frames_for_query(&provider, "Knowledge Vault secret_token_xyz", &aliases);
    assert!(
        recalled.frames.is_empty(),
        "indexable=false 的敏感帧绝不可进入超图召回"
    );
}

#[test]
fn test_7_operator_budget_cap_hub_penalty_and_count_planned_guard() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite");

    // 注入 25 条命中同实体的帧，检验 Single(10) 与 Count(20) 硬封顶
    for i in 0..25 {
        let mut f = sample_frame(
            &format!("frm-b-{}", i),
            "episodic",
            "deployed_service",
            vec![("subject", "svc:gateway"), ("node", &format!("n{}", i))],
            &format!("mem-b-{}", i),
            serde_json::json!({
                "event_date": format!("2026-10-{:02}", (i % 28) + 1),
                "planned": i == 0
            }),
        );
        f.salience_weight = if i == 0 { 1.4 } else { 1.0 };
        ingest_fact_frame(&provider, f).expect("ingest batch");
    }

    let aliases = AliasCanonicalizer::default();
    let single_res = recall_frames_for_query(&provider, "gateway 部署在哪个 node?", &aliases);
    assert_eq!(single_res.operator, QueryOperator::Single);
    assert!(single_res.frames.len() <= QueryOperator::Single.total_budget());

    let count_res = recall_frames_for_query(&provider, "gateway 一共部署了多少次?", &aliases);
    assert_eq!(count_res.operator, QueryOperator::Count);
    assert!(count_res.frames.len() <= QueryOperator::Count.total_budget());

    let planned_score = count_res
        .frames
        .iter()
        .find(|sf| sf.frame.frame_id == "frm-b-0")
        .map(|sf| sf.score);
    let normal_score = count_res
        .frames
        .iter()
        .find(|sf| sf.frame.frame_id != "frm-b-0")
        .map(|sf| sf.score)
        .expect("normal frame present");
    if let Some(ps) = planned_score {
        assert!(ps < normal_score, "Count 算子必须显著降权 planned=true 帧");
    }
}

#[tokio::test]
async fn test_8_e2e_memory_to_hybrid_recall_and_duckdb_migration() {
    let src_sqlite = SqliteStorageProvider::open_in_memory().expect("src sqlite");
    let src_storage = Arc::new(Storage::new(Arc::new(src_sqlite)));
    let mm = MemoryManager::new((*src_storage).clone()).with_hypergraph_projection(true);

    let mem_id = mm
        .add(
            "fact",
            "agent-body daemon gateway listens on port 18888 using rust hypergraph index",
            Some("gateway 监听端口 18888"),
            Some("e2e-test"),
            vec!["gateway".to_string(), "hypergraph".to_string()],
        )
        .expect("add memory");

    let frames = src_storage
        .provider()
        .query_fact_frames(&FrameQueryFilter {
            source_memory_id: Some(mem_id.clone()),
            limit: 16,
            ..Default::default()
        })
        .expect("query frames after add");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].predicate, "listens_on_port");
    let frame_id = frames[0].frame_id.clone();

    // HybridSearchEngine 自动触发 recall_frames_for_query 并回写 hit_count
    let retriever = HybridSearchEngine::with_endpoint(
        src_storage.clone(),
        "http://127.0.0.1:9",
        "nomic-embed-text",
    )
    .with_hypergraph_projection(true);
    let hits = retriever
        .search_hybrid("gateway hypergraph listens port 18888", 5)
        .await
        .expect("hybrid search");
    assert!(
        hits.iter().any(|h| h.memory.id == mem_id),
        "HybridRetriever 应召回新写入记忆"
    );

    let touched_frame = src_storage
        .provider()
        .get_fact_frame(&frame_id)
        .expect("get touched frame")
        .expect("some frame");
    assert!(
        touched_frame.hit_count >= 1,
        "最终交付记忆关联的事实帧必须自动累加 hit_count"
    );

    // 额外写入 lineage 与 neg_cache 并验证 SQLite -> DuckDB 无损迁移
    src_storage
        .provider()
        .insert_graph_merge_lineage(&GraphMergeLineageRecord {
            merge_id: "mrg-e2e-1".to_string(),
            canonical_entity_id: "gateway".to_string(),
            absorbed_entity_id: "gw".to_string(),
            affected_frames: vec![frame_id.clone()],
            evidence_score: 0.95,
            merged_at: chrono::Utc::now().to_rfc3339(),
            reverted_at: None,
            revert_reason: None,
        })
        .expect("insert lineage");
    src_storage
        .provider()
        .upsert_graph_neg_cache(&GraphNegCacheRecord {
            pair_hash: canonical_pair_hash("alpha", "beta"),
            rule_kind: "entity_merge_rejected".to_string(),
            decided_at: chrono::Utc::now().to_rfc3339(),
            expires_at: None,
        })
        .expect("insert neg cache");

    let dst_duck = DuckDbStorageProvider::open_in_memory().expect("dst duck");
    let dst_storage = Storage::new(Arc::new(dst_duck));
    let report = StorageMigrator::migrate(src_storage.as_ref(), &dst_storage).expect("migrate");
    assert!(report.fact_frames_migrated >= 1);
    assert_eq!(report.graph_merge_lineage_migrated, 1);
    assert_eq!(report.graph_neg_cache_migrated, 1);

    let migrated_frame = dst_storage
        .provider()
        .get_fact_frame(&frame_id)
        .expect("duck get frame")
        .expect("migrated frame exists");
    assert_eq!(migrated_frame.roles.len(), touched_frame.roles.len());
    assert_eq!(migrated_frame.predicate, "listens_on_port");
}

#[test]
fn test_9_port_word_boundary_ignores_reported() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite mem");
    let noise_mem = make_mem(
        "mem-noise-reported-1",
        "note",
        "host telemetry reported disk latency 12ms on node-01",
        vec!["telemetry"],
    );
    provider.insert_memory(&noise_mem).expect("insert noise");
    let _noise_fids =
        project_memory_to_frames(&provider, &noise_mem, None).expect("project noise");
    let noise_frames = provider
        .query_fact_frames(&FrameQueryFilter {
            source_memory_id: Some(noise_mem.id.clone()),
            limit: 16,
            ..Default::default()
        })
        .expect("query noise frames");
    assert!(
        !noise_frames.iter().any(|f| f.predicate == "listens_on_port"),
        "contains(\"reported\") must not persist listens_on_port: {noise_frames:?}"
    );

    let real_mem = make_mem(
        "mem-port-real-1",
        "fact",
        "service gateway listens on port 8443",
        vec!["gateway"],
    );
    provider.insert_memory(&real_mem).expect("insert real");
    let real_fids = project_memory_to_frames(&provider, &real_mem, None).expect("project real");
    assert!(!real_fids.is_empty());
    let real_frames = provider
        .query_fact_frames(&FrameQueryFilter {
            source_memory_id: Some(real_mem.id.clone()),
            limit: 16,
            ..Default::default()
        })
        .expect("query real frames");
    assert!(
        real_frames
            .iter()
            .any(|f| f.predicate == "listens_on_port" && f.literals["port"].as_u64() == Some(8443)),
        "explicit port mention must still project listens_on_port=8443"
    );
}

#[test]
fn test_10_recall_memory_fanout_bounded_by_operator_budget() {
    let provider = SqliteStorageProvider::open_in_memory().expect("sqlite mem");
    let mut big_frame = sample_frame(
        "frm-fanout-1",
        "semantic",
        "config_value",
        vec![("subject", "gateway"), ("target", "cfg")],
        "mem-anchor-00",
        serde_json::json!({"port": 8080}),
    );
    big_frame.source_memory_ids = (0..50).map(|i| format!("mem-anchor-{i:02}")).collect();
    big_frame.salience_weight = 1.5;
    ingest_fact_frame(&provider, big_frame).expect("ingest big frame");

    for extra in 0..15 {
        let f = sample_frame(
            &format!("frm-extra-{extra:02}"),
            "semantic",
            "config_value",
            vec![("subject", "gateway"), ("target", &format!("k{extra}"))],
            &format!("mem-extra-{extra:02}"),
            serde_json::json!({}),
        );
        ingest_fact_frame(&provider, f).expect("ingest extra");
    }

    let aliases = AliasCanonicalizer::default();
    let recalled = recall_frames_for_query(&provider, "gateway port", &aliases);
    let budget = recalled.operator.total_budget();
    assert!(
        recalled.memory_scores.len() <= budget,
        "memory_scores fan-out {} exceeded operator budget {}",
        recalled.memory_scores.len(),
        budget
    );
    assert!(recalled.memory_scores.contains_key("mem-anchor-00"));
    assert!(recalled.memory_scores.contains_key("mem-anchor-49"));
    assert!(!recalled.memory_scores.contains_key("mem-anchor-25"));
}

#[tokio::test]
async fn test_11_default_off_opt_in_skips_hypergraph_hot_path() {
    assert!(
        !crate::config::MemoryConfig::default().hypergraph_projection_enabled,
        "MemoryConfig 默认必须关闭 hypergraph_projection_enabled"
    );

    let sqlite = SqliteStorageProvider::open_in_memory().expect("sqlite mem");
    let storage = Arc::new(Storage::new(Arc::new(sqlite)));
    let mm = MemoryManager::new((*storage).clone());
    assert!(
        !mm.hypergraph_projection_enabled(),
        "默认构造的 MemoryManager 必须关闭超图写入投影"
    );

    let mem_id = mm
        .add(
            "fact",
            "agent-body daemon optout gateway listens on port 19999",
            Some("默认关闭超图写入回归测试"),
            Some("opt-in-test"),
            vec!["gateway".to_string()],
        )
        .expect("add memory without hypergraph");

    let frames_after_default_add = storage
        .provider()
        .query_fact_frames(&FrameQueryFilter {
            source_memory_id: Some(mem_id.clone()),
            limit: 16,
            ..Default::default()
        })
        .expect("query frames after default add");
    assert!(
        frames_after_default_add.is_empty(),
        "默认关闭超图时，MemoryManager::add 不得写入 fact_frames: {frames_after_default_add:?}"
    );

    let mem = storage
        .get_memory_by_id(&mem_id)
        .expect("get memory")
        .expect("memory persisted");
    let explicit_fids =
        project_memory_to_frames(storage.provider().as_ref(), &mem, None).expect("explicit project");
    assert_eq!(explicit_fids.len(), 1);
    let fid = explicit_fids[0].clone();

    let retriever = HybridSearchEngine::with_endpoint(
        storage.clone(),
        "http://127.0.0.1:9",
        "nomic-embed-text",
    );
    assert!(
        !retriever.hypergraph_projection_enabled(),
        "默认构造的 HybridSearchEngine 必须关闭超图召回通道"
    );
    let hits = retriever
        .search_hybrid("optout gateway listens port 19999", 5)
        .await
        .expect("hybrid search with default-off hypergraph");
    assert!(
        hits.iter().any(|h| h.memory.id == mem_id),
        "关闭超图通道后，常规 FTS/Hybrid 检索仍须正常命中原始记忆"
    );

    let frame = storage
        .provider()
        .get_fact_frame(&fid)
        .expect("get explicit frame")
        .expect("frame exists");
    assert_eq!(
        frame.hit_count, 0,
        "关闭超图通道时，HybridSearchEngine 不得触碰 fact_frames 或累加 hit_count"
    );
}
