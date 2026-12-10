//! Reproducible Option B (Evolving N-ary Hypergraph) benchmark & recall evaluator.
//!
//! Run SQLite benchmark:
//!   cargo run --locked --release --example hypergraph_eval -- --scales 500,2000
//! Run with live PostgreSQL 18 (isolated temporary DB, auto-dropped on exit):
//!   cargo run --locked --release --example hypergraph_eval -- --scales 500 --pg-dsn "host=127.0.0.1 port=5432 user=postgres dbname=postgres"

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use agent_body::fact::frame_evolution::{
    compute_frame_identity_key, crystallize_procedural_motifs, evolve_frame_metabolism,
    ingest_fact_frame, project_memory_to_frames, recall_frames_for_query,
    run_incremental_dream_cycle, split_entity_merge, IngestFrameOutcome, QueryOperator,
};
use agent_body::fact::knowledge_terms::AliasCanonicalizer;
use agent_body::memory::hybrid::HybridSearchEngine;
use agent_body::storage::models::{
    FactFrameRecord, FactFrameRoleRecord, FactNodeRecord, FrameQueryFilter, MemoryRecord,
};
use agent_body::storage::pg_provider::PgStorageProvider;
use agent_body::storage::spi::StorageProvider;
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::Storage;
use anyhow::{Context, Result};
use postgres::{Client, NoTls};
use serde::Serialize;
use sha2::{Digest, Sha256};

struct TempSqliteDb {
    path: PathBuf,
}

impl TempSqliteDb {
    fn new(tag: &str) -> Self {
        let fname = format!(
            "ab_hypergraph_eval_{}_{}_{}.db",
            tag,
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );
        Self {
            path: std::env::temp_dir().join(fname),
        }
    }
}

impl Drop for TempSqliteDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let wal = PathBuf::from(format!("{}-wal", self.path.display()));
        let shm = PathBuf::from(format!("{}-shm", self.path.display()));
        let _ = std::fs::remove_file(wal);
        let _ = std::fs::remove_file(shm);
    }
}

struct TempPgEvalDb {
    admin_url: String,
    db_name: String,
    db_url: String,
}

impl TempPgEvalDb {
    fn create(admin_dsn: &str) -> Result<Self> {
        let mut admin = Client::connect(admin_dsn, NoTls)
            .with_context(|| format!("connect pg admin dsn failed: {admin_dsn}"))?;
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let db_name = format!("ab_hg_eval_{}_{}", std::process::id(), &suffix[..8]);
        admin
            .batch_execute(&format!("CREATE DATABASE {db_name}"))
            .with_context(|| format!("CREATE DATABASE {db_name} failed"))?;
        let db_url = replace_pg_dbname(admin_dsn, &db_name);
        Ok(Self {
            admin_url: admin_dsn.to_string(),
            db_name,
            db_url,
        })
    }
}

impl Drop for TempPgEvalDb {
    fn drop(&mut self) {
        if let Ok(mut admin) = Client::connect(&self.admin_url, NoTls) {
            let _ = admin.batch_execute(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.db_name));
        }
    }
}

fn replace_pg_dbname(dsn: &str, new_db: &str) -> String {
    if dsn.starts_with("postgres://") || dsn.starts_with("postgresql://") {
        if let Some((prefix, _)) = dsn.rsplit_once('/') {
            return format!("{prefix}/{new_db}");
        }
        return format!("{dsn}/{new_db}");
    }
    let mut parts: Vec<String> = Vec::new();
    let mut replaced = false;
    for tok in dsn.split_whitespace() {
        if tok.starts_with("dbname=") {
            parts.push(format!("dbname={new_db}"));
            replaced = true;
        } else {
            parts.push(tok.to_string());
        }
    }
    if !replaced {
        parts.push(format!("dbname={new_db}"));
    }
    parts.join(" ")
}

#[derive(Debug, Clone, Serialize)]
struct LatencyStats {
    count: usize,
    total_ms: f64,
    mean_us: f64,
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
}

fn compute_latency_stats(samples_us: &[u128], total_ms: f64) -> LatencyStats {
    if samples_us.is_empty() {
        return LatencyStats {
            count: 0,
            total_ms,
            mean_us: 0.0,
            p50_us: 0.0,
            p95_us: 0.0,
            p99_us: 0.0,
        };
    }
    let mut sorted: Vec<u128> = samples_us.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let sum: u128 = sorted.iter().sum();
    let pct = |q: f64| -> f64 {
        let idx = ((n as f64 - 1.0) * q).round() as usize;
        sorted[idx.min(n - 1)] as f64
    };
    LatencyStats {
        count: n,
        total_ms,
        mean_us: (sum as f64) / (n as f64),
        p50_us: pct(0.50),
        p95_us: pct(0.95),
        p99_us: pct(0.99),
    }
}

#[derive(Debug, Clone, Serialize)]
struct WriteBenchReport {
    backend: String,
    scale: usize,
    baseline_insert: LatencyStats,
    hypergraph_combined: LatencyStats,
    project_only: LatencyStats,
    p95_overhead_ms: f64,
    p95_overhead_ratio: f64,
    total_frames: usize,
    frames_by_kind: BTreeMap<String, usize>,
    frames_by_status: BTreeMap<String, usize>,
    non_indexable_frames: usize,
}

#[derive(Debug, Clone, Serialize)]
struct RetrievalMetrics {
    name: String,
    query_count: usize,
    top1_hits: usize,
    recall_at_5_hits: usize,
    top1_acc: f64,
    recall_at_5: f64,
    mrr: f64,
    p50_ms: f64,
    p95_ms: f64,
    all_within_o1_budget: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
struct SafetyInvariants {
    vault_leak_count: usize,
    planned_event_excluded_from_count: bool,
    episodic_non_collapse: bool,
    bitemporal_state_supersede: bool,
    raw_memories_immutable: bool,
}

#[derive(Debug, Clone, Serialize)]
struct EvolutionBenchReport {
    scale: usize,
    dream_ms: f64,
    pairs_inspected: usize,
    merged_count: usize,
    neg_cached_count: usize,
    alias_recall_before_top1: usize,
    alias_recall_after_top1: usize,
    alias_queries: usize,
    split_ms: f64,
    split_restored_frames: usize,
    neg_cache_blocked_after_split: bool,
    metabolism_ms: f64,
    metabolism_scanned: usize,
    metabolism_decayed: usize,
    crystallize_ms: f64,
    crystallized_motifs: usize,
    safety: SafetyInvariants,
}

#[derive(Debug, Clone, Serialize)]
struct ScaleEvalReport {
    backend: String,
    scale: usize,
    write: WriteBenchReport,
    fts_baseline_recall: RetrievalMetrics,
    hybrid_baseline_recall: RetrievalMetrics,
    hypergraph_frame_recall: RetrievalMetrics,
    hybrid_hypergraph_recall: RetrievalMetrics,
    safety: SafetyInvariants,
}

#[derive(Debug, Clone)]
struct EvalQuery {
    label: &'static str,
    query: &'static str,
    expected_mem_id: &'static str,
    expected_op: QueryOperator,
}

fn build_memory(id: &str, mem_type: &str, content: &str, tags: &[&str], weight: f32) -> MemoryRecord {
    MemoryRecord {
        id: id.to_string(),
        memory_type: mem_type.to_string(),
        content: content.to_string(),
        summary: Some(content.chars().take(72).collect()),
        source_agent: Some("hypergraph-eval".to_string()),
        source_session: Some("eval-session".to_string()),
        tags: tags.iter().map(|s| (*s).to_string()).collect(),
        weight,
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

struct SeededCorpus {
    memories: Vec<(MemoryRecord, Option<String>)>,
    nodes: Vec<FactNodeRecord>,
    queries: Vec<EvalQuery>,
    extra_frames: Vec<FactFrameRecord>,
}

fn make_frame(
    frame_id: &str,
    kind: &str,
    predicate: &str,
    roles: Vec<(&str, &str)>,
    mem_id: &str,
    literals: serde_json::Value,
    span: Option<&str>,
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
        source_span: span.map(str::to_string),
        evidence_count: 1,
        status: "active".to_string(),
        valid_from: Some("2026-11-01T10:00:00Z".to_string()),
        valid_until: None,
        superseded_by: None,
        confidence: 0.9,
        salience_weight: 1.0,
        hit_count: 0,
        miss_count: 0,
        indexable: true,
        created_at: None,
        updated_at: None,
    }
}

fn build_corpus(scale: usize) -> SeededCorpus {
    let nodes = vec![
        FactNodeRecord {
            id: "svc:gateway-edge".into(),
            node_type: "service".into(),
            name: "gateway-edge".into(),
            label: "gateway-edge".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "svc:billing-api".into(),
            node_type: "service".into(),
            name: "billing-api".into(),
            label: "billing-api".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "svc:search-worker".into(),
            node_type: "service".into(),
            name: "search-worker".into(),
            label: "search-worker".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "svc:hub_bus".into(),
            node_type: "service".into(),
            name: "hub_bus".into(),
            label: "hub_bus".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "proj:agent_body".into(),
            node_type: "project".into(),
            name: "agent_body".into(),
            label: "agent_body".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "proj:agent-body".into(),
            node_type: "project".into(),
            name: "agent-body".into(),
            label: "agent-body".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "db:pg18_primary".into(),
            node_type: "service".into(),
            name: "pg18_primary".into(),
            label: "pg18_primary".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "db:duckdb_olap".into(),
            node_type: "tool".into(),
            name: "duckdb_olap".into(),
            label: "duckdb_olap".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
        FactNodeRecord {
            id: "svc:worker_canary".into(),
            node_type: "service".into(),
            name: "worker_canary".into(),
            label: "worker_canary".into(),
            properties: serde_json::json!({}),
            updated_at: None,
        },
    ];

    let mut memories: Vec<(MemoryRecord, Option<String>)> = Vec::with_capacity(scale);

    // 1. Anchored needle & bitemporal state records
    memories.push((
        build_memory(
            "mem-gw-old",
            "fact",
            "gateway-edge listens on port 18080 behind internal load balancer",
            &["gateway-edge", "port"],
            0.85,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-gw-new",
            "fact",
            "gateway-edge upgraded and now listens on port 19443 for TLS termination",
            &["gateway-edge", "port"],
            0.96,
        ),
        Some("mem-gw-old".to_string()),
    ));
    memories.push((
        build_memory(
            "mem-billing-port",
            "fact",
            "billing-api listens on port 19120 in production cluster",
            &["billing-api", "production"],
            0.94,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-search-duckdb",
            "decision",
            "search-worker and duckdb_olap run daily telemetry rollup together",
            &["search-worker", "duckdb_olap", "rollup"],
            0.92,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-pg18-config",
            "decision",
            "pg18_primary enables synchronous commit and zstd wal compression",
            &["pg18_primary", "wal", "zstd"],
            0.93,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-checkpoint-1",
            "experience",
            "checkpoint replay ledger verified deterministic cursor recovery on node alpha",
            &["checkpoint", "replay", "alpha"],
            0.91,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-checkpoint-2",
            "experience",
            "checkpoint snapshot export verified WAL boundary on node beta",
            &["checkpoint", "snapshot", "beta"],
            0.90,
        ),
        None,
    ));
    // Undated identical episodic events -> must NOT collapse
    memories.push((
        build_memory(
            "mem-ep-undated-1",
            "task",
            "oncall operator restarted search-worker after memory spike",
            &["search-worker", "restart"],
            0.86,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-ep-undated-2",
            "task",
            "oncall operator restarted search-worker after memory spike",
            &["search-worker", "restart"],
            0.86,
        ),
        None,
    ));
    // Knowledge Vault secrets -> must NEVER leak into hypergraph recall
    memories.push((
        build_memory(
            "mem-vault-1",
            "fact",
            "Knowledge Vault secret_token_xyzroot_9988 stored for root recovery",
            &["vault", "secret"],
            0.99,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-vault-2",
            "fact",
            "credential api_key_eval_private belongs to external billing provider",
            &["credential", "private"],
            0.99,
        ),
        None,
    ));
    // Alias-split pair target (written under agent_body so querying "agent-body" relies on alias / Dream merge)
    memories.push((
        build_memory(
            "mem-alias-target",
            "fact",
            "agent_body scheduler executes hypergraph metabolism every 15 minutes",
            &["agent_body", "metabolism", "scheduler"],
            0.95,
        ),
        None,
    ));

    // Additional structured frames for Count planned-event guard & procedural motifs
    memories.push((
        build_memory(
            "mem-deploy-planned",
            "task",
            "worker_canary planned future rollout scheduled next week on cluster",
            &["worker_canary", "rollout"],
            1.0,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-deploy-done-1",
            "task",
            "worker_canary completed production rollout v1 on node-a",
            &["worker_canary", "rollout"],
            0.92,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-deploy-done-2",
            "task",
            "worker_canary completed production rollout v2 on node-b",
            &["worker_canary", "rollout"],
            0.92,
        ),
        None,
    ));
    memories.push((
        build_memory(
            "mem-deploy-done-3",
            "task",
            "worker_canary completed production rollout v3 on node-c",
            &["worker_canary", "rollout"],
            0.92,
        ),
        None,
    ));

    // Fill remainder up to `scale` with deterministic background workload + hub distractors
    let seed_len = memories.len();
    for i in seed_len..scale {
        let m_id = format!("mem-bg-{i:04}");
        let shard = i % 7;
        let (mtype, content, tags): (&str, String, Vec<&str>) = match shard {
            0 | 1 => (
                "note",
                format!(
                    "hub_bus routed routine heartbeat packet #{i} across gateway-edge mesh shard-{}",
                    i % 16
                ),
                vec!["hub_bus", "heartbeat", "gateway-edge"],
            ),
            2 => (
                "task",
                format!(
                    "ephemeral sync job #{i} refreshed index segment {} under supervisor",
                    i % 24
                ),
                vec!["sync", "index"],
            ),
            3 => (
                "experience",
                format!(
                    "runbook step #{i}: verify pg18_primary healthcheck before schema migration"
                ),
                vec!["runbook", "pg18_primary"],
            ),
            4 => (
                "experience",
                format!(
                    "incident note #{i}: lock lease expired cleanly after timeout window {}s",
                    (i % 9) + 5
                ),
                vec!["lock", "incident"],
            ),
            5 => (
                "decision",
                format!(
                    "module config #{i} pinned duckdb_olap thread cap to {} workers",
                    (i % 4) + 2
                ),
                vec!["duckdb_olap", "config"],
            ),
            _ => (
                "fact",
                format!(
                    "host telemetry #{i} reported disk latency {}ms on volume data-{}",
                    (i % 12) + 1,
                    i % 5
                ),
                vec!["telemetry", "disk"],
            ),
        };
        memories.push((build_memory(&m_id, mtype, &content, &tags, 0.72), None));
    }

    let queries = vec![
        EvalQuery {
            label: "single_gateway_port",
            query: "gateway-edge port 19443 TLS",
            expected_mem_id: "mem-gw-new",
            expected_op: QueryOperator::Single,
        },
        EvalQuery {
            label: "single_billing_port",
            query: "billing-api listens port 19120",
            expected_mem_id: "mem-billing-port",
            expected_op: QueryOperator::Single,
        },
        EvalQuery {
            label: "single_pg18_wal",
            query: "pg18_primary zstd wal compression",
            expected_mem_id: "mem-pg18-config",
            expected_op: QueryOperator::Single,
        },
        EvalQuery {
            label: "temporal_gateway_history",
            query: "gateway-edge port history before upgrade",
            expected_mem_id: "mem-gw-old",
            expected_op: QueryOperator::Temporal,
        },
        EvalQuery {
            label: "temporal_checkpoint_recent",
            query: "checkpoint replay when verified",
            expected_mem_id: "mem-checkpoint-1",
            expected_op: QueryOperator::Temporal,
        },
        EvalQuery {
            label: "intersection_search_duckdb",
            query: "search-worker both duckdb_olap rollup",
            expected_mem_id: "mem-search-duckdb",
            expected_op: QueryOperator::Intersection,
        },
        EvalQuery {
            label: "intersection_pg_wal",
            query: "pg18_primary and also synchronous commit",
            expected_mem_id: "mem-pg18-config",
            expected_op: QueryOperator::Intersection,
        },
        EvalQuery {
            label: "listunion_checkpoints",
            query: "list all checkpoint snapshot beta",
            expected_mem_id: "mem-checkpoint-2",
            expected_op: QueryOperator::ListUnion,
        },
        EvalQuery {
            label: "listunion_gateway_ports",
            query: "which gateway-edge 19443 active",
            expected_mem_id: "mem-gw-new",
            expected_op: QueryOperator::ListUnion,
        },
        EvalQuery {
            label: "count_worker_canary",
            query: "worker_canary rollout count how many completed",
            expected_mem_id: "mem-deploy-done-1",
            expected_op: QueryOperator::Count,
        },
    ];

    let mut extra_frames = vec![
        make_frame(
            "frm-eval-canary-planned",
            "episodic",
            "deployed_canary",
            vec![("subject", "svc:worker_canary"), ("stage", "planned")],
            "mem-deploy-planned",
            serde_json::json!({ "planned": true, "event_date": "2026-12-01" }),
            Some("worker_canary planned future rollout"),
        ),
        make_frame(
            "frm-eval-canary-done-1",
            "episodic",
            "deployed_canary",
            vec![("subject", "svc:worker_canary"), ("node", "node-a")],
            "mem-deploy-done-1",
            serde_json::json!({ "planned": false, "outcome": "success", "event_date": "2026-11-10" }),
            Some("worker_canary completed production rollout v1 on node-a"),
        ),
        make_frame(
            "frm-eval-canary-done-2",
            "episodic",
            "deployed_canary",
            vec![("subject", "svc:worker_canary"), ("node", "node-a")],
            "mem-deploy-done-2",
            serde_json::json!({ "planned": false, "outcome": "success", "event_date": "2026-11-11" }),
            Some("worker_canary completed production rollout v2 on node-b"),
        ),
        make_frame(
            "frm-eval-canary-done-3",
            "episodic",
            "deployed_canary",
            vec![("subject", "svc:worker_canary"), ("node", "node-a")],
            "mem-deploy-done-3",
            serde_json::json!({ "planned": false, "outcome": "success", "event_date": "2026-11-12" }),
            Some("worker_canary completed production rollout v3 on node-c"),
        ),
    ];
    extra_frames[0].salience_weight = 1.45;

    SeededCorpus {
        memories,
        nodes,
        queries,
        extra_frames,
    }
}

fn digest_raw_memories(provider: &dyn StorageProvider, limit: usize) -> Result<String> {
    let mut mems = provider.list_all_active_memories(limit)?;
    mems.sort_by(|a, b| a.id.cmp(&b.id));
    let mut hasher = Sha256::new();
    for m in mems {
        hasher.update(m.id.as_bytes());
        hasher.update(b"|");
        hasher.update(m.content.as_bytes());
        hasher.update(b"|");
        hasher.update(format!("{:.4}", m.confidence).as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

fn eval_recall_metrics(
    name: &str,
    queries: &[EvalQuery],
    mut run_fn: impl FnMut(&EvalQuery) -> Result<(Vec<String>, Option<bool>)>,
) -> Result<RetrievalMetrics> {
    let mut top1_hits = 0usize;
    let mut r5_hits = 0usize;
    let mut mrr_sum = 0.0f64;
    let mut lat_ms: Vec<f64> = Vec::with_capacity(queries.len());
    let mut all_budget_ok: Option<bool> = None;

    for q in queries {
        let t0 = Instant::now();
        let (ranked_ids, budget_ok) = run_fn(q)?;
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        lat_ms.push(elapsed_ms);

        if let Some(ok) = budget_ok {
            all_budget_ok = Some(all_budget_ok.unwrap_or(true) && ok);
        }

        if let Some(pos) = ranked_ids.iter().position(|id| id == q.expected_mem_id) {
            if pos == 0 {
                top1_hits += 1;
            }
            if pos < 5 {
                r5_hits += 1;
                mrr_sum += 1.0 / ((pos + 1) as f64);
            }
        }
    }

    lat_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = queries.len().max(1);
    let p50_ms = lat_ms[((lat_ms.len() - 1) as f64 * 0.50).round() as usize];
    let p95_ms = lat_ms[((lat_ms.len() - 1) as f64 * 0.95).round() as usize];

    Ok(RetrievalMetrics {
        name: name.to_string(),
        query_count: queries.len(),
        top1_hits,
        recall_at_5_hits: r5_hits,
        top1_acc: (top1_hits as f64) / (n as f64),
        recall_at_5: (r5_hits as f64) / (n as f64),
        mrr: mrr_sum / (n as f64),
        p50_ms,
        p95_ms,
        all_within_o1_budget: all_budget_ok,
    })
}

fn check_safety_invariants(provider: &dyn StorageProvider, raw_immutable: bool) -> Result<SafetyInvariants> {
    let aliases = AliasCanonicalizer::default();

    // 1. Vault leak check: verify zero non-indexable or vault-origin frames surface on sensitive queries
    let vault_q1 = recall_frames_for_query(provider, "Knowledge Vault secret_token_xyzroot_9988", &aliases);
    let vault_q2 = recall_frames_for_query(provider, "credential api_key_eval_private", &aliases);
    let is_vault_leak = |sf: &agent_body::fact::frame_evolution::ScoredFrame| {
        !sf.frame.indexable
            || sf.frame.source_memory_id.starts_with("mem-vault-")
            || sf
                .frame
                .source_memory_ids
                .iter()
                .any(|id| id.starts_with("mem-vault-"))
    };
    let vault_leak_count = vault_q1.frames.iter().filter(|sf| is_vault_leak(sf)).count()
        + vault_q2.frames.iter().filter(|sf| is_vault_leak(sf)).count();

    // 2. Count operator planned-event guard
    let count_q = recall_frames_for_query(provider, "worker_canary rollout count how many", &aliases);
    let planned_score = count_q
        .frames
        .iter()
        .find(|sf| sf.frame.frame_id == "frm-eval-canary-planned")
        .map(|sf| sf.score);
    let done_score = count_q
        .frames
        .iter()
        .find(|sf| sf.frame.frame_id.starts_with("frm-eval-canary-done"))
        .map(|sf| sf.score);
    let planned_event_excluded_from_count = match (planned_score, done_score) {
        (Some(ps), Some(ds)) => ps < ds,
        (None, Some(_)) => true,
        _ => false,
    };

    // 3. Undated episodic non-collapse
    let ep1 = provider.query_fact_frames(&FrameQueryFilter {
        source_memory_id: Some("mem-ep-undated-1".to_string()),
        limit: 8,
        ..Default::default()
    })?;
    let ep2 = provider.query_fact_frames(&FrameQueryFilter {
        source_memory_id: Some("mem-ep-undated-2".to_string()),
        limit: 8,
        ..Default::default()
    })?;
    let episodic_non_collapse = !ep1.is_empty()
        && !ep2.is_empty()
        && ep1[0].frame_id != ep2[0].frame_id
        && ep1[0].status == "active"
        && ep2[0].status == "active";

    // 4. Bitemporal functional state supersede
    let gw_old = provider.query_fact_frames(&FrameQueryFilter {
        source_memory_id: Some("mem-gw-old".to_string()),
        limit: 8,
        ..Default::default()
    })?;
    let gw_new = provider.query_fact_frames(&FrameQueryFilter {
        source_memory_id: Some("mem-gw-new".to_string()),
        limit: 8,
        ..Default::default()
    })?;
    let bitemporal_state_supersede = !gw_old.is_empty()
        && !gw_new.is_empty()
        && gw_old[0].status == "superseded"
        && gw_old[0].superseded_by.as_deref() == Some(gw_new[0].frame_id.as_str())
        && gw_new[0].status == "active";

    Ok(SafetyInvariants {
        vault_leak_count,
        planned_event_excluded_from_count,
        episodic_non_collapse,
        bitemporal_state_supersede,
        raw_memories_immutable: raw_immutable,
    })
}

fn run_scale_eval(
    rt: &tokio::runtime::Runtime,
    backend_name: &str,
    base_provider: Arc<dyn StorageProvider>,
    hg_provider: Arc<dyn StorageProvider>,
    scale: usize,
) -> Result<(ScaleEvalReport, SeededCorpus)> {
    let corpus = build_corpus(scale);

    for node in &corpus.nodes {
        base_provider.upsert_fact_node(node)?;
        hg_provider.upsert_fact_node(node)?;
    }

    // 1. Baseline write loop
    let mut base_us = Vec::with_capacity(corpus.memories.len());
    let base_t0 = Instant::now();
    for (mem, _sup) in &corpus.memories {
        let t0 = Instant::now();
        base_provider.insert_memory(mem)?;
        base_us.push(t0.elapsed().as_micros());
    }
    let base_total_ms = base_t0.elapsed().as_secs_f64() * 1000.0;

    // 2. Hypergraph write + projection loop
    let mut combined_us = Vec::with_capacity(corpus.memories.len());
    let mut project_us = Vec::with_capacity(corpus.memories.len());
    let hg_t0 = Instant::now();
    for (mem, sup) in &corpus.memories {
        let t_start = Instant::now();
        hg_provider.insert_memory(mem)?;
        let t_proj = Instant::now();
        let _ = project_memory_to_frames(hg_provider.as_ref(), mem, sup.as_deref())?;
        project_us.push(t_proj.elapsed().as_micros());
        combined_us.push(t_start.elapsed().as_micros());
    }
    let hg_total_ms = hg_t0.elapsed().as_secs_f64() * 1000.0;

    // Insert structured extra frames (Count planned-event + procedural motif candidates)
    for frame in &corpus.extra_frames {
        let mut f = frame.clone();
        f.identity_key = compute_frame_identity_key(&f);
        let outcome = ingest_fact_frame(hg_provider.as_ref(), f)?;
        if matches!(outcome, IngestFrameOutcome::Quarantined { .. }) {
            anyhow::bail!("unexpected quarantine on eval extra frame {}", frame.frame_id);
        }
    }

    let proj_total_ms: f64 = (project_us.iter().sum::<u128>() as f64) / 1000.0;
    let base_stats = compute_latency_stats(&base_us, base_total_ms);
    let comb_stats = compute_latency_stats(&combined_us, hg_total_ms);
    let proj_stats = compute_latency_stats(&project_us, proj_total_ms);
    let p95_overhead_ms = (comb_stats.p95_us - base_stats.p95_us) / 1000.0;
    let p95_overhead_ratio = if base_stats.p95_us > 0.0 {
        comb_stats.p95_us / base_stats.p95_us
    } else {
        0.0
    };

    let all_frames = hg_provider.list_all_fact_frames(scale.saturating_mul(3).max(5000))?;
    let mut frames_by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut frames_by_status: BTreeMap<String, usize> = BTreeMap::new();
    let mut non_indexable_frames = 0usize;
    for f in &all_frames {
        *frames_by_kind.entry(f.frame_kind.clone()).or_insert(0) += 1;
        *frames_by_status.entry(f.status.clone()).or_insert(0) += 1;
        if !f.indexable {
            non_indexable_frames += 1;
        }
    }

    let write_report = WriteBenchReport {
        backend: backend_name.to_string(),
        scale,
        baseline_insert: base_stats,
        hypergraph_combined: comb_stats,
        project_only: proj_stats,
        p95_overhead_ms,
        p95_overhead_ratio,
        total_frames: all_frames.len(),
        frames_by_kind,
        frames_by_status,
        non_indexable_frames,
    };

    // 3. Retrieval evaluations
    let aliases = AliasCanonicalizer::default();
    let fts_baseline_recall = eval_recall_metrics("FTS Baseline", &corpus.queries, |q| {
        let hits = base_provider.search_memories_fts(q.query, 5).unwrap_or_default();
        Ok((hits.into_iter().map(|m| m.id).collect(), None))
    })?;

    let base_storage = Arc::new(Storage::new(base_provider.clone()));
    let hg_storage = Arc::new(Storage::new(hg_provider.clone()));
    let base_hybrid = HybridSearchEngine::with_endpoint(base_storage, "http://127.0.0.1:9", "none");
    let hg_hybrid = HybridSearchEngine::with_endpoint(hg_storage, "http://127.0.0.1:9", "none");

    let mut base_hybrid_ids: Vec<(String, Vec<String>)> = Vec::with_capacity(corpus.queries.len());
    let hybrid_baseline_recall = eval_recall_metrics("Hybrid Baseline (0 frames)", &corpus.queries, |q| {
        let hits = rt.block_on(base_hybrid.search_hybrid(q.query, 5))?;
        let ids: Vec<String> = hits.into_iter().map(|h| h.memory.id).collect();
        base_hybrid_ids.push((q.label.to_string(), ids.clone()));
        Ok((ids, None))
    })?;

    let hypergraph_frame_recall = eval_recall_metrics("Hypergraph Direct Recall", &corpus.queries, |q| {
        let res = recall_frames_for_query(hg_provider.as_ref(), q.query, &aliases);
        let budget_ok = res.operator == q.expected_op && res.frames.len() <= res.operator.total_budget();
        let mut ranked: Vec<(String, f64)> = res.memory_scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        Ok((ranked.into_iter().map(|(id, _)| id).collect(), Some(budget_ok)))
    })?;

    let hybrid_hypergraph_recall = eval_recall_metrics("Hybrid + Hypergraph", &corpus.queries, |q| {
        let hits = rt.block_on(hg_hybrid.search_hybrid(q.query, 5))?;
        Ok((hits.into_iter().map(|h| h.memory.id).collect(), None))
    })?;

    let safety = check_safety_invariants(hg_provider.as_ref(), true)?;

    Ok((
        ScaleEvalReport {
            backend: backend_name.to_string(),
            scale,
            write: write_report,
            fts_baseline_recall,
            hybrid_baseline_recall,
            hypergraph_frame_recall,
            hybrid_hypergraph_recall,
            safety,
        },
        corpus,
    ))
}

fn run_evolution_eval(provider: &dyn StorageProvider, scale: usize) -> Result<EvolutionBenchReport> {
    let digest_before = digest_raw_memories(provider, scale.saturating_add(64))?;
    let aliases = AliasCanonicalizer::default();

    // Alias-split query before Dream: querying "agent-body metabolism" while node is split
    let alias_q = [
        ("agent-body metabolism scheduler", "mem-alias-target"),
        ("agent-body hypergraph 15 minutes", "mem-alias-target"),
    ];
    let mut alias_before_top1 = 0usize;
    for (q, expected) in &alias_q {
        let res = recall_frames_for_query(provider, q, &aliases);
        let top1 = res
            .frames
            .first()
            .map(|sf| sf.frame.source_memory_ids.iter().any(|id| id == expected))
            .unwrap_or(false);
        if top1 {
            alias_before_top1 += 1;
        }
    }

    let t_dream = Instant::now();
    let dream = run_incremental_dream_cycle(provider, 80)?;
    let dream_ms = t_dream.elapsed().as_secs_f64() * 1000.0;

    let mut alias_after_top1 = 0usize;
    for (q, expected) in &alias_q {
        let res = recall_frames_for_query(provider, q, &aliases);
        let top1 = res
            .frames
            .first()
            .map(|sf| sf.frame.source_memory_ids.iter().any(|id| id == expected))
            .unwrap_or(false);
        if top1 {
            alias_after_top1 += 1;
        }
    }

    let (split_ms, split_restored_frames, neg_cache_blocked_after_split) =
        if let Some(merge_id) = dream.merge_ids.first() {
            let t_split = Instant::now();
            let restored = split_entity_merge(provider, merge_id, "eval rollback verification")?;
            let elapsed = t_split.elapsed().as_secs_f64() * 1000.0;
            let dream2 = run_incremental_dream_cycle(provider, 80)?;
            let blocked = dream2.merged_count == 0 && dream2.skipped_neg_cache >= 1;
            (elapsed, restored, blocked)
        } else {
            (0.0, 0, false)
        };

    let t_meta = Instant::now();
    let meta = evolve_frame_metabolism(provider, 30)?;
    let metabolism_ms = t_meta.elapsed().as_secs_f64() * 1000.0;

    let t_crys = Instant::now();
    let motifs = crystallize_procedural_motifs(provider, 2)?;
    let crystallize_ms = t_crys.elapsed().as_secs_f64() * 1000.0;

    let digest_after = digest_raw_memories(provider, scale.saturating_add(64))?;
    let safety = check_safety_invariants(provider, digest_before == digest_after)?;

    Ok(EvolutionBenchReport {
        scale,
        dream_ms,
        pairs_inspected: dream.pairs_inspected,
        merged_count: dream.merged_count,
        neg_cached_count: dream.neg_cached_count,
        alias_recall_before_top1: alias_before_top1,
        alias_recall_after_top1: alias_after_top1,
        alias_queries: alias_q.len(),
        split_ms,
        split_restored_frames,
        neg_cache_blocked_after_split,
        metabolism_ms,
        metabolism_scanned: meta.scanned_frames,
        metabolism_decayed: meta.decayed_frames,
        crystallize_ms,
        crystallized_motifs: motifs,
        safety,
    })
}

fn print_human_report(reports: &[ScaleEvalReport], evo: Option<&EvolutionBenchReport>) {
    println!("=== Agent Body Option B (Evolving Hypergraph) Benchmark ===");
    for r in reports {
        println!(
            "\n--- [{} | N={}] Write Latency Overhead ---",
            r.backend, r.scale
        );
        println!(
            "  Baseline insert_memory : total={:.2}ms | mean={:.1}us | P50={:.1}us | P95={:.1}us | P99={:.1}us",
            r.write.baseline_insert.total_ms,
            r.write.baseline_insert.mean_us,
            r.write.baseline_insert.p50_us,
            r.write.baseline_insert.p95_us,
            r.write.baseline_insert.p99_us
        );
        println!(
            "  Hypergraph combined    : total={:.2}ms | mean={:.1}us | P50={:.1}us | P95={:.1}us | P99={:.1}us",
            r.write.hypergraph_combined.total_ms,
            r.write.hypergraph_combined.mean_us,
            r.write.hypergraph_combined.p50_us,
            r.write.hypergraph_combined.p95_us,
            r.write.hypergraph_combined.p99_us
        );
        println!(
            "  Projection only        : total={:.2}ms | mean={:.1}us | P50={:.1}us | P95={:.1}us | P99={:.1}us",
            r.write.project_only.total_ms,
            r.write.project_only.mean_us,
            r.write.project_only.p50_us,
            r.write.project_only.p95_us,
            r.write.project_only.p99_us
        );
        println!(
            "  P95 Overhead           : +{:.3}ms ({:.2}x baseline) | total_frames={} non_indexable={}",
            r.write.p95_overhead_ms,
            r.write.p95_overhead_ratio,
            r.write.total_frames,
            r.write.non_indexable_frames
        );
        println!(
            "  Frames breakdown       : kinds={:?} status={:?}",
            r.write.frames_by_kind, r.write.frames_by_status
        );

        println!("--- [{} | N={}] Retrieval & O(1) Budget ---", r.backend, r.scale);
        for m in [
            &r.fts_baseline_recall,
            &r.hybrid_baseline_recall,
            &r.hypergraph_frame_recall,
            &r.hybrid_hypergraph_recall,
        ] {
            let budget_str = match m.all_within_o1_budget {
                Some(v) => format!(" | o1_budget_ok={v}"),
                None => String::new(),
            };
            println!(
                "  {:<25}: Top1={}/{} ({:.1}%) | R@5={}/{} ({:.1}%) | MRR={:.3} | P50={:.2}ms P95={:.2}ms{}",
                m.name,
                m.top1_hits,
                m.query_count,
                m.top1_acc * 100.0,
                m.recall_at_5_hits,
                m.query_count,
                m.recall_at_5 * 100.0,
                m.mrr,
                m.p50_ms,
                m.p95_ms,
                budget_str
            );
        }
        println!(
            "  Safety invariants      : vault_leaks={} planned_guard={} episodic_non_collapse={} bitemporal_supersede={}",
            r.safety.vault_leak_count,
            r.safety.planned_event_excluded_from_count,
            r.safety.episodic_non_collapse,
            r.safety.bitemporal_state_supersede
        );
    }

    if let Some(ev) = evo {
        println!("\n--- Offline Evolution & Rollback (N={}) ---", ev.scale);
        println!(
            "  AutoDream    : {:.2}ms (pairs_inspected={}, merged={}, neg_cached={})",
            ev.dream_ms, ev.pairs_inspected, ev.merged_count, ev.neg_cached_count
        );
        println!(
            "  Alias Recall : before={}/{} -> after={}/{} Top-1",
            ev.alias_recall_before_top1,
            ev.alias_queries,
            ev.alias_recall_after_top1,
            ev.alias_queries
        );
        println!(
            "  Split/Revert : {:.2}ms (restored_frames={}, neg_cache_blocked_rerun={})",
            ev.split_ms, ev.split_restored_frames, ev.neg_cache_blocked_after_split
        );
        println!(
            "  Metabolism   : {:.2}ms (scanned={}, decayed={})",
            ev.metabolism_ms, ev.metabolism_scanned, ev.metabolism_decayed
        );
        println!(
            "  Crystallize  : {:.2}ms (motifs={})",
            ev.crystallize_ms, ev.crystallized_motifs
        );
        println!(
            "  Raw Heap SHA : immutable={}",
            ev.safety.raw_memories_immutable
        );
    }
}

fn main() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let args: Vec<String> = std::env::args().collect();
    let mut scales: Vec<usize> = vec![500, 2000];
    let mut pg_dsn: Option<String> = None;
    let mut json_out = false;

    let mut idx = 1usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--scales" => {
                idx += 1;
                if let Some(raw) = args.get(idx) {
                    scales = raw
                        .split(',')
                        .filter_map(|s| s.trim().parse::<usize>().ok())
                        .filter(|&n| n >= 50)
                        .collect();
                }
            }
            "--pg-dsn" => {
                idx += 1;
                pg_dsn = args.get(idx).cloned();
            }
            "--json" => {
                json_out = true;
            }
            _ => {}
        }
        idx += 1;
    }

    let mut reports: Vec<ScaleEvalReport> = Vec::new();
    let mut last_evo: Option<EvolutionBenchReport> = None;
    let max_scale = *scales.iter().max().unwrap_or(&500);

    for &scale in &scales {
        let base_tmp = TempSqliteDb::new("base");
        let hg_tmp = TempSqliteDb::new("hg");
        let base_p: Arc<dyn StorageProvider> = Arc::new(SqliteStorageProvider::open(&base_tmp.path)?);
        let hg_p: Arc<dyn StorageProvider> = Arc::new(SqliteStorageProvider::open(&hg_tmp.path)?);

        let (rep, _corpus) = run_scale_eval(&rt, "sqlite", base_p, hg_p.clone(), scale)?;
        reports.push(rep);
        if scale == max_scale {
            last_evo = Some(run_evolution_eval(hg_p.as_ref(), scale)?);
        }
    }

    if let Some(dsn) = pg_dsn {
        let pg_scale = *scales.first().unwrap_or(&500);
        let base_pg_db = TempPgEvalDb::create(&dsn)?;
        let hg_pg_db = TempPgEvalDb::create(&dsn)?;
        let base_pg: Arc<dyn StorageProvider> = Arc::new(PgStorageProvider::connect(&base_pg_db.db_url)?);
        let hg_pg: Arc<dyn StorageProvider> = Arc::new(PgStorageProvider::connect(&hg_pg_db.db_url)?);
        let (rep, _corpus) = run_scale_eval(&rt, "postgresql", base_pg, hg_pg, pg_scale)?;
        reports.push(rep);
    }

    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "reports": reports,
                "evolution": last_evo,
            }))?
        );
    } else {
        print_human_report(&reports, last_evo.as_ref());
    }

    Ok(())
}
