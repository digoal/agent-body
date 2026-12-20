//! M2 `MemoryRecord v2` LongMemEval-inspired regression suite.
//!
//! Covers:
//! (a) Multi-session fact extraction with `MemoryLayer` + `MemoryTopic`
//! (b) Knowledge update with append-only `supersedes` chain & `ReadOnlyKnowledgeBank` guard
//! (c) Temporal reasoning across `FourTimestamps` (non-empty `valid_from` fallback)
//! (d) Abstention on absent facts
//! (e) `memory recompile` zero-stale-echo proof (epoch + SHA-256 digest + FTS5 rebuild)
//! (f) Surprise-gated promotion + `IngestByteBudget` enforcement
//! (g) `ToolOutputEnvelope` + UTF-8 safe Chinese truncation + `MemoryBudgetSplit`
//! (h) Pure-Rust sparse PPR multi-hop associative recall uplift over lexical-only lookup
//! (i) Online P95 latency SLA `< 15 ms` for local recall + PPR + recompile digest check

use std::time::Instant;

use agent_body::api::response::{
    truncate_utf8_with_hint, MemoryBudgetSplit, ToolOutputEnvelope,
};
use agent_body::memory::{
    append_supersedes_tag, bank_tag, compute_ppr_scores, compute_surprise_score,
    expand_undirected_edges, layer_tag, parse_memory_envelope_tags, timestamp_tags, topic_tag,
    traced_from_tag, validate_append_only_update, FourTimestamps, IngestByteBudget, MemoryBankKind,
    MemoryLayer, MemoryRecompiler, MemoryTopic, PprConfig, PprEdge, RetrievalProfile,
    SleepCompactionOrchestrator,
};
use agent_body::storage::models::MemoryRecord;
use agent_body::storage::Storage;
use ext_mem_pg_tx::SleepCompactionConfig;

fn mk_record(id: &str, memory_type: &str, content: &str, tags: Vec<String>) -> MemoryRecord {
    MemoryRecord {
        id: id.to_string(),
        memory_type: memory_type.to_string(),
        content: content.to_string(),
        summary: Some(content.chars().take(60).collect()),
        source_agent: Some("m2-eval".to_string()),
        source_session: Some("session-eval".to_string()),
        tags,
        weight: 0.9,
        pinned: false,
        status: "active".to_string(),
        embedding: vec![],
        provenance: "m2_eval".to_string(),
        confidence: 0.9,
        trust_level: "high".to_string(),
        expires_at: None,
        last_verified_at: Some("2026-12-20T12:00:00Z".to_string()),
        contradiction_refs: vec![],
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
    }
}

#[test]
fn test_m2_a_multisession_fact_extraction_with_layer_and_topic() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    let ts1 = FourTimestamps::new_deterministic("2026-12-18T08:00:00Z", None, None);
    let ts2 = FourTimestamps::new_deterministic("2026-12-19T09:00:00Z", None, None);

    let mut ep1_tags = vec![
        layer_tag(MemoryLayer::RawEpisode),
        bank_tag(MemoryBankKind::MutableMemory),
        topic_tag(MemoryTopic::UserPreferences),
    ];
    ep1_tags.extend(timestamp_tags(&ts1));

    let mut fact1_tags = vec![
        layer_tag(MemoryLayer::FactEdge),
        bank_tag(MemoryBankKind::MutableMemory),
        topic_tag(MemoryTopic::ExplicitInstructions),
        traced_from_tag("ep-s1"),
    ];
    fact1_tags.extend(timestamp_tags(&ts2));

    let mut obs_tags = vec![
        layer_tag(MemoryLayer::Observation),
        topic_tag(MemoryTopic::KeyConversationDetails),
        traced_from_tag("fact-s2"),
    ];
    obs_tags.extend(timestamp_tags(&ts2));

    let model_tags = vec![
        layer_tag(MemoryLayer::MentalModel),
        topic_tag(MemoryTopic::UserPersonalInfo),
        traced_from_tag("obs-s2"),
    ];

    storage
        .insert_memory(&mk_record("ep-s1", "note", "Session 1: user prefers Chinese replies in Beijing time", ep1_tags))
        .expect("insert ep1");
    storage
        .insert_memory(&mk_record("fact-s2", "preference", "Session 2: always run cargo test --locked offline", fact1_tags))
        .expect("insert fact1");
    storage
        .insert_memory(&mk_record("obs-s2", "experience", "Observation: repo enforces zero unwrap in prod code", obs_tags))
        .expect("insert obs");
    storage
        .insert_memory(&mk_record("mm-s2", "fact", "MentalModel: digoal focuses on PostgreSQL and DuckDB systems", model_tags))
        .expect("insert model");

    let ep = storage.get_memory_by_id("ep-s1").expect("get ep").expect("present");
    let ep_env = parse_memory_envelope_tags(&ep.tags);
    assert_eq!(ep_env.layer, Some(MemoryLayer::RawEpisode));
    assert_eq!(ep_env.topic, Some(MemoryTopic::UserPreferences));
    assert_eq!(ep_env.bank, MemoryBankKind::MutableMemory);

    let fact = storage.get_memory_by_id("fact-s2").expect("get fact").expect("present");
    let fact_env = parse_memory_envelope_tags(&fact.tags);
    assert_eq!(fact_env.layer, Some(MemoryLayer::FactEdge));
    assert_eq!(fact_env.topic, Some(MemoryTopic::ExplicitInstructions));
    assert_eq!(fact_env.traced_from, vec!["ep-s1"]);

    let obs = storage.get_memory_by_id("obs-s2").expect("get obs").expect("present");
    assert_eq!(parse_memory_envelope_tags(&obs.tags).layer, Some(MemoryLayer::Observation));

    let mm = storage.get_memory_by_id("mm-s2").expect("get mm").expect("present");
    assert_eq!(parse_memory_envelope_tags(&mm.tags).layer, Some(MemoryLayer::MentalModel));
    assert_eq!(parse_memory_envelope_tags(&mm.tags).topic, Some(MemoryTopic::UserPersonalInfo));
}

#[test]
fn test_m2_b_append_only_supersedes_and_readonly_bank_guard() {
    let storage = Storage::open_in_memory().expect("open_in_memory");

    // Read-only knowledge bank refuses mutation/eviction.
    let ro_tags = vec![
        layer_tag(MemoryLayer::FactEdge),
        bank_tag(MemoryBankKind::ReadOnlyKnowledgeBank),
        topic_tag(MemoryTopic::ExplicitInstructions),
    ];
    let ro_env = parse_memory_envelope_tags(&ro_tags);
    assert_eq!(ro_env.bank, MemoryBankKind::ReadOnlyKnowledgeBank);
    assert!(ro_env.bank.assert_mutable().is_err());
    assert!(validate_append_only_update(&ro_tags, "kb-1", "kb-2", Some("kb-1")).is_err());

    // Mutable fact updated via append-only supersedes chain (no silent overwrite).
    let v1_tags = vec![
        layer_tag(MemoryLayer::FactEdge),
        bank_tag(MemoryBankKind::MutableMemory),
    ];
    storage
        .insert_memory(&mk_record("cfg-v1", "fact", "staging postgres port is 5432", v1_tags.clone()))
        .expect("insert v1");

    // Silent overwrite or missing supersedes rejected.
    assert!(validate_append_only_update(&v1_tags, "cfg-v1", "cfg-v1", None).is_err());
    assert!(validate_append_only_update(&v1_tags, "cfg-v1", "cfg-v2", None).is_err());
    assert!(validate_append_only_update(&v1_tags, "cfg-v1", "cfg-v2", Some("cfg-v1")).is_ok());

    let mut v2_tags = v1_tags;
    append_supersedes_tag(&mut v2_tags, "cfg-v1");
    storage
        .insert_memory(&mk_record("cfg-v2", "fact", "staging postgres port is 5433", v2_tags))
        .expect("insert v2");
    storage.update_memory_status("cfg-v1", "outdated").expect("retire v1");

    let v1_after = storage.get_memory_by_id("cfg-v1").expect("get v1").expect("still preserved");
    assert_eq!(v1_after.status, "outdated");
    assert!(v1_after.content.contains("5432"));

    let v2_after = storage.get_memory_by_id("cfg-v2").expect("get v2").expect("present");
    assert_eq!(v2_after.status, "active");
    assert_eq!(parse_memory_envelope_tags(&v2_after.tags).supersedes, vec!["cfg-v1"]);
}

#[test]
fn test_m2_c_temporal_reasoning_and_nonempty_valid_from() {
    let fallback = FourTimestamps::new_deterministic("2026-12-20T10:00:00Z", None, None);
    assert!(!fallback.valid_from.is_empty());
    assert_eq!(fallback.valid_from, "2026-12-20T10:00:00Z");

    let mut window = FourTimestamps::new_deterministic(
        "2026-12-10T00:00:00Z",
        Some("2026-12-01T00:00:00Z"),
        Some("2026-12-31T00:00:00Z"),
    );
    assert!(!window.is_valid_at("2026-11-30T23:59:59Z"));
    assert!(window.is_valid_at("2026-12-15T12:00:00Z"));
    assert!(!window.is_valid_at("2027-01-01T00:00:00Z"));

    window.invalidate("2026-12-20T00:00:00Z");
    assert!(window.is_valid_at("2026-12-19T23:59:59Z"));
    assert!(!window.is_valid_at("2026-12-20T00:00:00Z"));
}

#[test]
fn test_m2_d_abstention_on_absent_facts() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    storage
        .insert_memory(&mk_record(
            "fact-known",
            "fact",
            "production cluster uses PostgreSQL 18 with streaming replication",
            vec![layer_tag(MemoryLayer::FactEdge)],
        ))
        .expect("insert known");

    let hits = storage
        .search_memories_fts("zephyria_nonexistent_token_9941", 10)
        .expect("fts query");
    assert!(hits.is_empty(), "absent fact must yield empty recall (abstention)");
}

#[test]
fn test_m2_e_recompile_zero_stale_echo() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    storage
        .insert_memory(&mk_record(
            "deploy-1",
            "decision",
            "deployment canary token alpha_old_901 enabled",
            vec![layer_tag(MemoryLayer::FactEdge)],
        ))
        .expect("insert deploy-1");

    let r1 = MemoryRecompiler::recompile(&storage, Some("m2-eval-ws")).expect("recompile r1");
    assert!(r1.fts_rebuilt);
    assert_eq!(r1.active_memories, 1);
    assert_eq!(r1.capsule_digest_sha256.len(), 64);
    assert_eq!(
        storage.search_memories_fts("alpha_old_901", 5).expect("fts old").len(),
        1
    );

    // Append-only update + retire old record.
    let mut new_tags = vec![layer_tag(MemoryLayer::FactEdge)];
    append_supersedes_tag(&mut new_tags, "deploy-1");
    storage
        .insert_memory(&mk_record(
            "deploy-2",
            "decision",
            "deployment canary token beta_new_902 enabled",
            new_tags,
        ))
        .expect("insert deploy-2");
    storage.update_memory_status("deploy-1", "outdated").expect("retire deploy-1");

    let r2 = MemoryRecompiler::recompile(&storage, Some("m2-eval-ws")).expect("recompile r2");
    assert!(r2.recompile_epoch > r1.recompile_epoch);
    assert_ne!(r2.capsule_digest_sha256, r1.capsule_digest_sha256);
    assert_eq!(r2.active_memories, 1);
    assert!(MemoryRecompiler::verify_digest_matches(&storage, &r2).expect("verify r2"));

    // Immediate post-recompile recall has zero stale echo.
    assert!(
        storage.search_memories_fts("alpha_old_901", 5).expect("fts old gone").is_empty(),
        "stale retired fact must not echo after recompile"
    );
    let fresh = storage.search_memories_fts("beta_new_902", 5).expect("fts new");
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].id, "deploy-2");
}

#[test]
fn test_m2_f_surprise_gate_and_ingest_byte_budget() {
    let existing = ["wal_level replica checkpoint_timeout 15min shared_buffers 4GB"];
    let duplicate = compute_surprise_score(
        "wal_level replica checkpoint_timeout 15min shared_buffers 4GB",
        &existing,
        false,
        0.30,
    );
    assert!(!duplicate.promote);

    let novel = compute_surprise_score(
        "duckdb iceberg catalog compaction schedule runs at 03:00 UTC",
        &existing,
        false,
        0.30,
    );
    assert!(novel.promote);

    let conflicting = compute_surprise_score(
        "wal_level replica checkpoint_timeout 15min shared_buffers 4GB",
        &existing,
        true,
        0.30,
    );
    assert!(conflicting.promote);

    let mut budget = IngestByteBudget::new(128);
    assert_eq!(budget.try_consume(80), Ok(48));
    assert!(budget.try_consume(64).is_err());
    assert_eq!(budget.remaining(), 48);

    // Exercise sleep compaction orchestrator byte budget rejection cleanly.
    let storage = Storage::open_in_memory().expect("open_in_memory");
    for i in 0..3 {
        let mut rec = mk_record(
            &format!("bulk-{i}"),
            "note",
            &format!(
                "PostgreSQL benchmark iteration: wal_level=replica shared_buffers=4GB checkpoint_timeout=15min reduces tail latency across replica nodes. Verbose execution trace log entry #{i} with repetitive operational telemetry padding for standby catchup monitoring."
            ),
            vec!["pgbench_budget".to_string()],
        );
        rec.trust_level = "medium".to_string();
        rec.confidence = 0.6;
        storage.insert_memory(&rec).expect("insert bulk");
    }
    let sc_cfg = SleepCompactionConfig {
        dry_run: false,
        min_events: 2,
        ..Default::default()
    };
    let rep = SleepCompactionOrchestrator::compact_sqlite_memories_with_budget(
        &storage, &sc_cfg, 16, 0.25,
    )
    .expect("compact with tight budget");
    assert_eq!(rep.events_compacted, 0);
    assert_eq!(storage.list_all_active_memories(20).expect("active").len(), 3);
}

#[test]
fn test_m2_g_tool_output_envelope_and_utf8_safe_chinese_truncation() {
    let raw = "德哥实测PostgreSQL18向量检索与记忆分层架构，确保中文边界截断绝不panic！";
    let (clipped, truncated, orig_bytes, hint) = truncate_utf8_with_hint(raw, 23);
    assert!(truncated);
    assert_eq!(orig_bytes, raw.len());
    assert!(clipped.len() <= 23);
    assert!(std::str::from_utf8(clipped.as_bytes()).is_ok());
    assert!(hint.is_some());

    let env = ToolOutputEnvelope::ok_truncated(
        clipped.clone(),
        orig_bytes,
        hint.unwrap_or_default(),
    );
    assert!(env.ok);
    assert!(env.truncated);
    assert_eq!(env.original_bytes, raw.len());
    assert_eq!(env.data.as_deref(), Some(clipped.as_str()));

    let err_env: ToolOutputEnvelope<String> = ToolOutputEnvelope::err("read-only bank");
    assert!(!err_env.ok);
    assert!(err_env.data.is_none());

    let split = MemoryBudgetSplit::default();
    assert_eq!(split.preload_max_tokens, 300);
    assert_eq!(split.load_max_tokens, 1500);
    assert_eq!(split.total_max_tokens(), 1800);
}

#[test]
fn test_m2_h_ppr_multihop_associative_uplift_over_lexical_only() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    storage
        .insert_memory(&mk_record(
            "mem-incident",
            "experience",
            "outage_marker_772 latency spike on gateway_router_04",
            vec![layer_tag(MemoryLayer::RawEpisode)],
        ))
        .expect("insert incident");
    storage
        .insert_memory(&mk_record(
            "mem-topology",
            "fact",
            "gateway_router_04 depends on pgbouncer_pool_b",
            vec![layer_tag(MemoryLayer::FactEdge)],
        ))
        .expect("insert topology");
    storage
        .insert_memory(&mk_record(
            "mem-root-cause",
            "experience",
            "pgbouncer_pool_b hits max_client_conn saturation during nightly backup",
            vec![layer_tag(MemoryLayer::Observation)],
        ))
        .expect("insert root cause");

    // Direct lexical lookup for the incident token misses the 2-hop root-cause memory.
    assert_eq!(RetrievalProfile::Standard7Way.as_str(), "standard_7way");
    assert_eq!(RetrievalProfile::DeepWithPpr.as_str(), "deep_with_ppr");

    let lexical_hits = storage
        .search_memories_fts("outage_marker_772", 10)
        .expect("lexical lookup");
    let lexical_ids: Vec<&str> = lexical_hits.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(lexical_ids, vec!["mem-incident"]);
    assert!(!lexical_ids.contains(&"mem-root-cause"));

    // Sparse PPR propagates through the local associative link graph and surfaces the 2-hop root cause.
    let seeds: Vec<(String, f32)> = lexical_hits
        .iter()
        .map(|m| (m.id.clone(), 1.0))
        .collect();
    let edges = expand_undirected_edges(&[
        PprEdge::new("mem-incident", "mem-topology", 1.0),
        PprEdge::new("mem-topology", "mem-root-cause", 1.0),
        PprEdge::new("mem-unrelated-a", "mem-unrelated-b", 1.0),
    ]);
    let ppr_hits = compute_ppr_scores(&seeds, &edges, &PprConfig::default());
    let ppr_ids: Vec<&str> = ppr_hits.iter().map(|(id, _)| id.as_str()).collect();
    assert!(ppr_ids.contains(&"mem-topology"));
    assert!(ppr_ids.contains(&"mem-root-cause"));
    assert!(!ppr_ids.contains(&"mem-unrelated-a"));
}

#[test]
fn test_m2_i_online_p95_latency_under_15ms() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    let mut edges = Vec::new();
    for i in 0..40 {
        let id = format!("node-{i:02}");
        storage
            .insert_memory(&mk_record(
                &id,
                "fact",
                &format!("cluster_fact_tok_{i} service topology entry number {i}"),
                vec![layer_tag(MemoryLayer::FactEdge)],
            ))
            .expect("seed node");
        if i > 0 {
            edges.push(PprEdge::new(format!("node-{:02}", i - 1), id, 1.0));
        }
    }
    let receipt = MemoryRecompiler::recompile(&storage, Some("latency-ws")).expect("initial recompile");
    let edges = expand_undirected_edges(&edges);
    let ppr_cfg = PprConfig::default();

    let mut samples_us = Vec::with_capacity(60);
    for _ in 0..60 {
        let t0 = Instant::now();
        let hits = storage
            .search_memories_fts("cluster_fact_tok_0", 5)
            .expect("fts");
        let seeds: Vec<(String, f32)> = hits.iter().map(|m| (m.id.clone(), 1.0)).collect();
        let ranked = compute_ppr_scores(&seeds, &edges, &ppr_cfg);
        assert!(!ranked.is_empty());
        let ok = MemoryRecompiler::verify_digest_matches(&storage, &receipt).expect("digest check");
        assert!(ok);
        samples_us.push(t0.elapsed().as_micros());
    }
    samples_us.sort_unstable();
    let p95_idx = ((samples_us.len() as f64) * 0.95).ceil() as usize - 1;
    let p95_ms = samples_us[p95_idx] as f64 / 1000.0;
    println!("[M2 EVAL] online recall+PPR+digest P95 = {:.3} ms (SLA < 15.0 ms)", p95_ms);
    assert!(
        p95_ms < 15.0,
        "online recall + PPR + recompile digest P95 ({p95_ms:.3} ms) exceeded 15 ms SLA"
    );
}
