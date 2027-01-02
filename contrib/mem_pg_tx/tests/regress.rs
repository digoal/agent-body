//! `ext-mem-pg-tx` 集成回归测试：微内核安装、私有表前缀校验、四端 Parity 派生与离线降级

use agent_body_kernel::{HttpRequest, KernelRuntime};
use agent_body_sdk::{
    evaluate_fast_weight_gates, validate_artifact_uri, AdapterKind, FastWeightCompactRequest,
    FastWeightGateMetrics, FastWeightGatePolicy, FastWeightRuntimeClient,
};
use ext_mem_pg_tx::{
    body_module_magic, compact_episodic_texts, estimate_tokens_deterministic, MemPgTxExtension,
    MockFastWeightRuntime, MockRuntimeFault, PgTxEngine, QueryPredictabilityGate, SalienceInput,
    SalienceScorer, SalienceTier, VectorBackendKind, PG_TX_RLS_HARDENING_SQL, PG_TX_SCHEMA_SQL,
};

#[test]
fn mem_pg_tx_installs_in_microkernel_and_derives_parity_and_offline_status() {
    let magic = body_module_magic();
    assert_eq!(magic.crate_name, "ext-mem-pg-tx");
    assert_eq!(magic.sdk_api_version, agent_body_sdk::SDK_API_VERSION);

    let mut rt = KernelRuntime::open_sqlite_in_memory(None).expect("kernel init");
    let order = rt
        .install_extensions(&[Box::new(MemPgTxExtension::default())])
        .expect("install mem_pg_tx");
    assert_eq!(order, vec!["mem_pg_tx"]);

    // 验证私有表前缀迁移已成功写入
    rt.table_am()
        .exec_scoped_migration(
            "mem_pg_tx",
            "ext_mem_pg_tx__",
            "0.1.1",
            "INSERT INTO ext_mem_pg_tx__catalog_meta (meta_key, meta_json) VALUES ('schema_ver', '\"0.1.0\"');",
        )
        .expect("scoped private table write");

    // 验证 Parity Matrix 自动包含两个算子
    let parity_resp = rt.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/parity/matrix".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::Value::Null,
    });
    assert_eq!(parity_resp.status_code, 200);
    assert_eq!(parity_resp.body["total"], 2);

    // 验证未配置 PG 时 GET /api/v1/mem/pg-tx/status 优雅降级返回 fallback_active=true
    let st_resp = rt.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/mem/pg-tx/status".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::Value::Null,
    });
    assert_eq!(st_resp.status_code, 200);
    assert_eq!(st_resp.body["data"]["connected"], serde_json::json!(false));
    assert_eq!(st_resp.body["data"]["fallback_active"], serde_json::json!(true));
}

#[test]
fn pg_tx_schema_ddl_and_vector_backend_validation() {
    assert!(PG_TX_SCHEMA_SQL.contains("ext_mem_pg_tx__events"));
    assert!(PG_TX_SCHEMA_SQL.contains("ext_mem_pg_tx__segments"));
    assert!(PG_TX_SCHEMA_SQL.contains("ext_mem_pg_tx__fast_weight_snapshots"));
    assert!(PG_TX_SCHEMA_SQL.contains("ext_mem_pg_tx__compaction_jobs"));
    assert!(PG_TX_SCHEMA_SQL.contains("idx_ext_mem_pg_tx_active_fact_unique"));
    assert!(PG_TX_SCHEMA_SQL.contains("agent_memory_events"));

    assert!(PG_TX_RLS_HARDENING_SQL.contains("ext_mem_pg_tx__events"));
    assert!(PG_TX_RLS_HARDENING_SQL.contains("ext_mem_pg_tx__segments"));
    assert!(PG_TX_RLS_HARDENING_SQL.contains("ext_mem_pg_tx__fast_weight_snapshots"));
    assert!(PG_TX_RLS_HARDENING_SQL.contains("ext_mem_pg_tx__compaction_jobs"));
    assert!(PG_TX_RLS_HARDENING_SQL.contains("FORCE ROW LEVEL SECURITY"));
    assert!(PG_TX_RLS_HARDENING_SQL.contains("security_invoker = true"));
    assert!(PG_TX_RLS_HARDENING_SQL.contains("NULLIF(current_setting('app.tenant_scope', true), '')"));

    assert_eq!(
        VectorBackendKind::parse_str("pgvector").expect("pgvector"),
        VectorBackendKind::Pgvector
    );
    assert_eq!(
        VectorBackendKind::parse_str("pg_vectorsearch").expect("pg_vectorsearch"),
        VectorBackendKind::PgVectorsearch
    );
    assert_eq!(
        VectorBackendKind::parse_str("external_lsm").expect("external_lsm"),
        VectorBackendKind::ExternalLsm
    );
    assert!(VectorBackendKind::parse_str("invalid_vec").is_err());

    let h1 = PgTxEngine::compute_evidence_hash("b1", "t1", "k1", "fact", "hello");
    let h2 = PgTxEngine::compute_evidence_hash("b1", "t1", "k1", "fact", "hello");
    let h3 = PgTxEngine::compute_evidence_hash("b1", "t1", "k1", "fact", "world");
    assert_eq!(h1.len(), 32);
    assert_eq!(h1, h2);
    assert_ne!(h1, h3);
}

#[test]
fn salience_scorer_and_predictability_gate_and_deterministic_compactor() {
    let high = SalienceScorer::score(&SalienceInput {
        content: "Keep PG MVCC pool_size=8 and reject long 2PL inference locks".to_string(),
        memory_type: "decision".to_string(),
        evidence_tier: "L1_EXPLICIT".to_string(),
        cross_session_reuses: 4,
        conflict_corrections: 2,
        novelty_ratio: 0.9,
        age_hours: 6.0,
        is_auto_sync: false,
        pinned: true,
    });
    assert_eq!(high.tier, SalienceTier::High);
    assert!(high.score >= 0.85);

    let low = SalienceScorer::score(&SalienceInput {
        content: "auto_sync: routine check ok".to_string(),
        memory_type: "note".to_string(),
        evidence_tier: "L3_SEMANTIC".to_string(),
        cross_session_reuses: 0,
        conflict_corrections: 0,
        novelty_ratio: 0.1,
        age_hours: 120.0,
        is_auto_sync: true,
        pinned: false,
    });
    assert_eq!(low.tier, SalienceTier::Low);
    assert!(low.score < 0.35);

    let items = vec![
        (
            "auto_sync:1".to_string(),
            "auto_sync: Checked host status and everything looks fine. PG primary port=5432.".to_string(),
        ),
        (
            "auto_sync:2".to_string(),
            "routine log: Checked host status and everything looks good. PG primary port=5432. max_wal_size=2GB.".to_string(),
        ),
        (
            "auto_sync:3".to_string(),
            "session check: No anomaly detected during routine check. Fallback SQLite must stay transparent.".to_string(),
        ),
    ];
    let raw_tok: i64 = items
        .iter()
        .map(|(_, c)| estimate_tokens_deterministic(c))
        .sum();
    let (compacted, facts_cnt) = compact_episodic_texts("pg_pool", &items);
    let comp_tok = estimate_tokens_deterministic(&compacted);
    assert!(compacted.contains("port=5432"));
    assert!(compacted.contains("max_wal_size=2GB"));
    assert!(compacted.contains("Fallback SQLite"));
    assert!(facts_cnt >= 3);
    assert!(comp_tok < raw_tok);

    let summary_ref = [compacted.as_str()];
    let predictable = QueryPredictabilityGate::evaluate("pg port=5432 max_wal_size", &summary_ref, None, false);
    assert!(!predictable.bypass_compacted, "routine query should hit compacted summary: {}", predictable.reason);

    let unpredictable = QueryPredictabilityGate::evaluate(
        "PgTxEngine::search_raw_bypass SQLSTATE 40001 /src/memory/spi.rs",
        &summary_ref,
        None,
        false,
    );
    assert!(unpredictable.bypass_compacted, "exploratory diagnostic query must bypass: {}", unpredictable.reason);
}

#[test]
fn fast_weight_mock_runtime_gates_and_fault_injection() {
    let rt = MockFastWeightRuntime::default();
    let policy = FastWeightGatePolicy::default();
    let ok_resp = rt
        .submit_compaction(&FastWeightCompactRequest {
            body_id: "body-1".into(),
            tenant_scope: "default".into(),
            base_model_id: "qwen3-coder-next".into(),
            adapter_kind: AdapterKind::ScolLora,
            parent_snapshot_id: None,
            from_epoch: 1,
            to_epoch: 10,
            episode_payloads: vec!["fact a".into(), "fact b".into()],
            tombstone_ids: vec![7],
            audit_trace_id: "trace-ok".into(),
        })
        .expect("mock compact ok");
    assert!(validate_artifact_uri(&ok_resp.artifact_uri).is_ok());
    let ok_v = evaluate_fast_weight_gates(
        &FastWeightGateMetrics {
            norm_ratio: ok_resp.norm_ratio,
            eval_glue_delta: ok_resp.eval_glue_delta,
            unlearn_leak_rate: ok_resp.unlearn_leak_rate,
        },
        &policy,
    );
    assert!(ok_v.passed);
    assert_eq!(rt.purged_event_ids().expect("purged"), vec![7]);

    rt.set_fault(MockRuntimeFault {
        norm_ratio: Some(2.4),
        eval_glue_delta: Some(-0.08),
        unlearn_leak_rate: Some(0.02),
        rpc_error: None,
    })
    .expect("set fault");
    let bad_resp = rt
        .submit_compaction(&FastWeightCompactRequest {
            body_id: "body-1".into(),
            tenant_scope: "default".into(),
            base_model_id: "qwen3-coder-next".into(),
            adapter_kind: AdapterKind::InplaceTtt,
            parent_snapshot_id: Some(ok_resp.snapshot_id),
            from_epoch: 11,
            to_epoch: 20,
            episode_payloads: vec!["fact c".into()],
            tombstone_ids: vec![],
            audit_trace_id: "trace-bad".into(),
        })
        .expect("mock fault response");
    let bad_v = evaluate_fast_weight_gates(
        &FastWeightGateMetrics {
            norm_ratio: bad_resp.norm_ratio,
            eval_glue_delta: bad_resp.eval_glue_delta,
            unlearn_leak_rate: bad_resp.unlearn_leak_rate,
        },
        &policy,
    );
    assert!(!bad_v.passed);
    assert!(!bad_v.norm_ok && !bad_v.glue_ok && !bad_v.unlearn_ok);
}

#[test]
fn test_p0_20_proc_rejects_caller_pg_url_and_cross_tenant_scope() {
    let mut rt = KernelRuntime::open_sqlite_in_memory(None).expect("kernel init");
    let mut ext = MemPgTxExtension::with_pg_url("postgres://localhost:5432/agent_body");
    ext.tenant_scope = "tenant_a".to_string();
    rt.install_extensions(&[Box::new(ext)])
        .expect("install mem_pg_tx");

    // 1. 禁止通过 pg_url 参数覆盖宿主机连接串（防 SSRF / 凭据外泄）
    let ssrf_status = rt.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/mem/pg-tx/status".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"pg_url": "postgres://attacker.invalid:5432/evil"}),
    });
    assert_ne!(ssrf_status.status_code, 200, "status proc must reject caller pg_url");

    let ssrf_query = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/pg-tx/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"query": "hi", "pg_url": "postgres://attacker.invalid:5432/evil"}),
    });
    assert_ne!(ssrf_query.status_code, 200, "query proc must reject caller pg_url");

    // 2. 禁止通过 tenant_scope 参数越权跨租户查询
    let cross_tenant = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/pg-tx/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"query": "hi", "tenant_scope": "tenant_b"}),
    });
    assert_ne!(cross_tenant.status_code, 200, "query proc must reject cross-tenant scope");
}

const ADMIN_PG_CONN: &str = "host=127.0.0.1 port=5432 user=postgres dbname=postgres connect_timeout=2";

fn admin_pg_url() -> String {
    std::env::var("AGENT_BODY_PG_TEST_DSN")
        .or_else(|_| std::env::var("AGENT_BODY_TEST_PG_ADMIN_URL"))
        .unwrap_or_else(|_| ADMIN_PG_CONN.to_string())
}

struct TempPgDatabase {
    db_name: String,
    pg_url: String,
}

impl TempPgDatabase {
    fn try_create(test_name: &str) -> Option<Self> {
        let admin_url = admin_pg_url();
        let mut admin = match postgres::Client::connect(&admin_url, postgres::NoTls) {
            Ok(c) => c,
            Err(err) => {
                if std::env::var("AGENT_BODY_REQUIRE_PG").as_deref() == Ok("1") {
                    panic!(
                        "AGENT_BODY_REQUIRE_PG=1 但 {} 无法连接 PostgreSQL: {}",
                        test_name, err
                    );
                }
                eprintln!(
                    "[SKIPPED] {}: set AGENT_BODY_PG_TEST_DSN (or AGENT_BODY_REQUIRE_PG=1 in strict CI) [{}]",
                    test_name, err
                );
                return None;
            }
        };
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let db_name = format!("ab_ext_pg_tx_mt_{}_{}", std::process::id(), &suffix[..8]);
        admin
            .batch_execute(&format!("CREATE DATABASE {}", db_name))
            .expect("create isolated temporary pg test database");
        let pg_cfg: postgres::Config = admin_url
            .parse()
            .expect("parse AGENT_BODY_TEST_PG_ADMIN_URL");
        let host = match pg_cfg.get_hosts().first() {
            Some(postgres::config::Host::Tcp(h)) => h.as_str(),
            #[cfg(unix)]
            Some(postgres::config::Host::Unix(p)) => p.to_str().unwrap_or("127.0.0.1"),
            None => "127.0.0.1",
        };
        let port = pg_cfg.get_ports().first().copied().unwrap_or(5432);
        let user = pg_cfg.get_user().unwrap_or("postgres");
        let mut pg_url = format!(
            "host={} port={} user={} dbname={} connect_timeout=5",
            host, port, user, db_name
        );
        if let Some(pw) = pg_cfg.get_password().and_then(|b| std::str::from_utf8(b).ok()) {
            let escaped = pw.replace('\\', "\\\\").replace('\'', "\\'");
            pg_url.push_str(&format!(" password='{}'", escaped));
        }
        Some(Self { db_name, pg_url })
    }
}

impl Drop for TempPgDatabase {
    fn drop(&mut self) {
        let admin_url = admin_pg_url();
        if let Ok(mut admin) = postgres::Client::connect(&admin_url, postgres::NoTls) {
            let drop_sql = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.db_name);
            let _ = admin.batch_execute(&drop_sql);
        }
    }
}

fn make_write_input(
    body_id: &str,
    tenant_scope: &str,
    fact_key: &str,
    content: &str,
    expected_epoch: Option<i64>,
) -> ext_mem_pg_tx::PgTxWriteInput {
    ext_mem_pg_tx::PgTxWriteInput {
        body_id: body_id.to_string(),
        tenant_scope: tenant_scope.to_string(),
        fact_key: fact_key.to_string(),
        memory_type: "fact".to_string(),
        evidence_tier: "L1_EXPLICIT".to_string(),
        content: content.to_string(),
        summary: Some(content.to_string()),
        tags: vec!["multi-tenant".to_string()],
        salience_score: 0.9,
        expected_epoch,
        source_agent: Some("mt-regress".to_string()),
        source_session: Some("mt-session".to_string()),
        embedding_ref: None,
    }
}

#[test]
fn pg_tx_live_multi_tenant_engine_isolation() {
    let Some(temp_db) = TempPgDatabase::try_create("pg_tx_live_multi_tenant_engine_isolation") else {
        return;
    };

    let cfg = ext_mem_pg_tx::PgTxConfig {
        pg_url: temp_db.pg_url.clone(),
        pool_size: 8,
        tenant_scope: "tenant_alpha".to_string(),
        vector_backend: VectorBackendKind::None,
        max_occ_retries: 16,
    };
    let engine = std::sync::Arc::new(PgTxEngine::connect(cfg).expect("connect live PG"));

    let shared_body = "body-mt-shared";
    let shared_key = "secret:shared_key";
    let needle = "SharedMultiTenantNeedle";

    // 1. 共享 body_id / fact_key / 搜索词下独立演进版本链
    let alpha_v1 = engine
        .append_event(&make_write_input(
            shared_body,
            "tenant_alpha",
            shared_key,
            &format!("{} ALPHA_V1_ONLY", needle),
            None,
        ))
        .expect("alpha v1");
    let beta_v1 = engine
        .append_event(&make_write_input(
            shared_body,
            "tenant_beta",
            shared_key,
            &format!("{} BETA_V1_ONLY", needle),
            None,
        ))
        .expect("beta v1");
    assert!(
        beta_v1.superseded_event_id.is_none(),
        "tenant_beta 首次写入不得覆盖 tenant_alpha 事件"
    );

    let alpha_v2 = engine
        .append_event(&make_write_input(
            shared_body,
            "tenant_alpha",
            shared_key,
            &format!("{} ALPHA_V2_ONLY", needle),
            Some(alpha_v1.tx_epoch),
        ))
        .expect("alpha v2 CAS");
    assert_eq!(alpha_v2.superseded_event_id, Some(alpha_v1.event_id));

    let beta_v2 = engine
        .append_event(&make_write_input(
            shared_body,
            "tenant_beta",
            shared_key,
            &format!("{} BETA_V2_ONLY", needle),
            Some(beta_v1.tx_epoch),
        ))
        .expect("beta v2 CAS");
    assert_eq!(beta_v2.superseded_event_id, Some(beta_v1.event_id));

    // 2. 跨租户/过时 CAS 失败不得污染对端租户
    let stale_err = engine
        .append_event(&make_write_input(
            shared_body,
            "tenant_alpha",
            shared_key,
            &format!("{} ALPHA_STALE_CONFLICT", needle),
            Some(alpha_v1.tx_epoch),
        ))
        .expect_err("stale alpha CAS must fail");
    assert!(format!("{:#}", stale_err).contains("MVCC_EPOCH_CONFLICT"));

    // 3. search (活跃 / as_of_epoch / include_history)、search_raw_bypass、fact_history 严格隔离
    let alpha_cur = engine
        .search(needle, "tenant_alpha", 20, None, false)
        .expect("alpha cur search");
    assert_eq!(alpha_cur.hits.len(), 1);
    assert!(alpha_cur.hits[0].content.contains("ALPHA_V2_ONLY"));
    assert!(!alpha_cur.hits[0].content.contains("BETA_"));

    let beta_cur = engine
        .search(needle, "tenant_beta", 20, None, false)
        .expect("beta cur search");
    assert_eq!(beta_cur.hits.len(), 1);
    assert!(beta_cur.hits[0].content.contains("BETA_V2_ONLY"));
    assert!(!beta_cur.hits[0].content.contains("ALPHA_"));

    let gamma_cur = engine
        .search(needle, "tenant_gamma", 20, None, false)
        .expect("gamma cur search");
    assert!(gamma_cur.hits.is_empty(), "未知租户 tenant_gamma 必须返回 0 条");

    let alpha_as_of = engine
        .search(needle, "tenant_alpha", 20, Some(alpha_v1.tx_epoch), false)
        .expect("alpha as_of search");
    assert_eq!(alpha_as_of.hits.len(), 1);
    assert!(alpha_as_of.hits[0].content.contains("ALPHA_V1_ONLY"));

    let alpha_hist_search = engine
        .search(needle, "tenant_alpha", 20, None, true)
        .expect("alpha history search");
    assert_eq!(alpha_hist_search.hits.len(), 2);
    assert!(alpha_hist_search
        .hits
        .iter()
        .all(|h| h.tenant_scope == "tenant_alpha" && !h.content.contains("BETA_")));

    let beta_bypass = engine
        .search_raw_bypass(needle, "tenant_beta", 20)
        .expect("beta raw bypass search");
    assert_eq!(beta_bypass.hits.len(), 1);
    assert!(beta_bypass.hits[0].content.contains("BETA_V2_ONLY"));

    let alpha_hist = engine
        .fact_history(shared_body, "tenant_alpha", shared_key, 20)
        .expect("alpha fact_history");
    assert_eq!(alpha_hist.len(), 2);
    assert!(alpha_hist.iter().all(|e| e.tenant_scope == "tenant_alpha"));

    let beta_hist = engine
        .fact_history(shared_body, "tenant_beta", shared_key, 20)
        .expect("beta fact_history");
    assert_eq!(beta_hist.len(), 2);
    assert!(beta_hist.iter().all(|e| e.tenant_scope == "tenant_beta"));

    // 4. tombstone_fact 只影响本租户，不影响对端租户
    let tomb_n = engine
        .tombstone_fact(shared_body, "tenant_alpha", shared_key, "alpha retired")
        .expect("tombstone alpha");
    assert_eq!(tomb_n, 2);

    assert!(engine
        .search(needle, "tenant_alpha", 20, None, false)
        .expect("alpha post tombstone")
        .hits
        .is_empty());
    let beta_after_alpha_tomb = engine
        .search(needle, "tenant_beta", 20, None, false)
        .expect("beta post alpha tombstone");
    assert_eq!(beta_after_alpha_tomb.hits.len(), 1);
    assert!(beta_after_alpha_tomb.hits[0].content.contains("BETA_V2_ONLY"));
    assert_eq!(
        engine
            .search_raw_bypass(needle, "tenant_beta", 20)
            .expect("beta bypass post alpha tombstone")
            .hits
            .len(),
        1
    );
    assert_eq!(
        engine
            .fact_history(shared_body, "tenant_beta", shared_key, 20)
            .expect("beta history post alpha tombstone")
            .len(),
        2
    );

    // 5. 8 线程跨租户并发压测（4 alpha + 4 beta，每线程 4 次写入同一共享 fact_key）
    let hot_key = "mt:concurrent_hot";
    let mut handles = Vec::new();
    for tid in 0..8usize {
        let eng = std::sync::Arc::clone(&engine);
        let scope = if tid < 4 {
            "tenant_alpha"
        } else {
            "tenant_beta"
        };
        handles.push(std::thread::spawn(move || {
            let mut epochs = Vec::with_capacity(4);
            for step in 0..4usize {
                let res = eng
                    .append_event(&make_write_input(
                        shared_body,
                        scope,
                        hot_key,
                        &format!("hot scope={} tid={} step={}", scope, tid, step),
                        None,
                    ))
                    .expect("concurrent cross-tenant append");
                epochs.push(res.tx_epoch);
            }
            (scope, epochs)
        }));
    }

    let mut alpha_epochs = Vec::new();
    let mut beta_epochs = Vec::new();
    for h in handles {
        let (scope, eps) = h.join().expect("join thread");
        if scope == "tenant_alpha" {
            alpha_epochs.extend(eps);
        } else {
            beta_epochs.extend(eps);
        }
    }
    alpha_epochs.sort_unstable();
    alpha_epochs.dedup();
    beta_epochs.sort_unstable();
    beta_epochs.dedup();
    assert_eq!(alpha_epochs.len(), 16, "tenant_alpha 应有 16 个不重复 tx_epoch");
    assert_eq!(beta_epochs.len(), 16, "tenant_beta 应有 16 个不重复 tx_epoch");

    let alpha_hot_hist = engine
        .fact_history(shared_body, "tenant_alpha", hot_key, 50)
        .expect("alpha hot hist");
    let beta_hot_hist = engine
        .fact_history(shared_body, "tenant_beta", hot_key, 50)
        .expect("beta hot hist");
    assert_eq!(alpha_hot_hist.len(), 16);
    assert_eq!(beta_hot_hist.len(), 16);
    assert!(alpha_hot_hist
        .iter()
        .all(|e| e.tenant_scope == "tenant_alpha" && e.content.contains("scope=tenant_alpha")));
    assert!(beta_hot_hist
        .iter()
        .all(|e| e.tenant_scope == "tenant_beta" && e.content.contains("scope=tenant_beta")));
    assert_eq!(
        alpha_hot_hist.iter().filter(|e| e.valid_to.is_none()).count(),
        1
    );
    assert_eq!(
        beta_hot_hist.iter().filter(|e| e.valid_to.is_none()).count(),
        1
    );

    let mut raw_pg = postgres::Client::connect(&temp_db.pg_url, postgres::NoTls)
        .expect("raw pg inspect");
    let overlap_cnt: i64 = raw_pg
        .query_one(
            "SELECT COUNT(*) FROM ext_mem_pg_tx__events a
             JOIN ext_mem_pg_tx__events b
               ON a.body_id = b.body_id
              AND a.tenant_scope = b.tenant_scope
              AND a.fact_key = b.fact_key
              AND a.event_id < b.event_id
             WHERE a.fact_key = $1
               AND a.valid_range && b.valid_range",
            &[&hot_key],
        )
        .expect("check non-overlapping valid_range")
        .get(0);
    assert_eq!(overlap_cnt, 0, "同租户并发写 valid_range 不得重叠");
}

#[test]
fn pg_tx_live_extension_http_proc_multi_tenant_isolation() {
    let Some(temp_db) = TempPgDatabase::try_create("pg_tx_live_extension_http_proc_multi_tenant_isolation") else {
        return;
    };

    let seed_engine = PgTxEngine::connect(ext_mem_pg_tx::PgTxConfig {
        pg_url: temp_db.pg_url.clone(),
        pool_size: 4,
        tenant_scope: "tenant_a".to_string(),
        vector_backend: VectorBackendKind::None,
        max_occ_retries: 8,
    })
    .expect("connect seed engine");

    seed_engine
        .append_event(&make_write_input(
            "body-http",
            "tenant_a",
            "http:shared",
            "LiveProcNeedle TenantALiveOnlyToken",
            None,
        ))
        .expect("seed tenant_a");
    seed_engine
        .append_event(&make_write_input(
            "body-http",
            "tenant_b",
            "http:shared",
            "LiveProcNeedle TenantBLiveOnlyToken",
            None,
        ))
        .expect("seed tenant_b");

    let mut rt = KernelRuntime::open_sqlite_in_memory(None).expect("kernel init");
    let mut ext = MemPgTxExtension::with_pg_url(&temp_db.pg_url);
    ext.tenant_scope = "tenant_a".to_string();
    rt.install_extensions(&[Box::new(ext)])
        .expect("install mem_pg_tx");

    let status_resp = rt.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/mem/pg-tx/status".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::Value::Null,
    });
    assert_eq!(status_resp.status_code, 200);
    assert_eq!(status_resp.body["data"]["connected"], serde_json::json!(true));

    let own_resp = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/pg-tx/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"query": "LiveProcNeedle", "limit": 10}),
    });
    assert_eq!(own_resp.status_code, 200);
    let own_text = own_resp.body.to_string();
    assert!(own_text.contains("TenantALiveOnlyToken"));
    assert!(!own_text.contains("TenantBLiveOnlyToken"));

    let explicit_own_resp = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/pg-tx/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"query": "LiveProcNeedle", "tenant_scope": "tenant_a", "limit": 10}),
    });
    assert_eq!(explicit_own_resp.status_code, 200);
    let explicit_own_text = explicit_own_resp.body.to_string();
    assert!(explicit_own_text.contains("TenantALiveOnlyToken"));
    assert!(!explicit_own_text.contains("TenantBLiveOnlyToken"));

    let cross_tenant_resp = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/pg-tx/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"query": "LiveProcNeedle", "tenant_scope": "tenant_b", "limit": 10}),
    });
    assert_ne!(cross_tenant_resp.status_code, 200, "must reject cross-tenant scope");

    let caller_url_resp = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/pg-tx/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"query": "LiveProcNeedle", "pg_url": "postgres://attacker.invalid:5432/evil"}),
    });
    assert_ne!(caller_url_resp.status_code, 200, "must reject caller pg_url");
}

struct TempPgRole {
    role_name: String,
    password: String,
}

impl TempPgRole {
    fn create(db_url: &str) -> Self {
        let admin_url = admin_pg_url();
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let role_name = format!("ab_rls_user_{}_{}", std::process::id(), &suffix[..8]);
        let password = format!("pw_{}", &suffix[..16]);
        let mut admin =
            postgres::Client::connect(&admin_url, postgres::NoTls).expect("connect pg admin");
        let create_sql = format!(
            "CREATE ROLE {} LOGIN NOSUPERUSER NOBYPASSRLS PASSWORD '{}'",
            role_name, password
        );
        admin.batch_execute(&create_sql).expect("create rls role");
        let mut db_admin =
            postgres::Client::connect(db_url, postgres::NoTls).expect("connect temp db as admin");
        let grant_sql = format!(
            "GRANT USAGE ON SCHEMA public TO {r};
             GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE
                 ext_mem_pg_tx__events,
                 ext_mem_pg_tx__segments,
                 ext_mem_pg_tx__fast_weight_snapshots,
                 ext_mem_pg_tx__compaction_jobs
                 TO {r};
             GRANT SELECT ON
                 agent_memory_events,
                 agent_memory_segments,
                 fast_weight_snapshots,
                 compaction_jobs
                 TO {r};
             GRANT USAGE, SELECT ON SEQUENCE ext_mem_pg_tx__epoch_seq TO {r};
             GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO {r};",
            r = role_name
        );
        db_admin
            .batch_execute(&grant_sql)
            .expect("grant minimal privileges to rls role");
        Self {
            role_name,
            password,
        }
    }

    fn conn_url_for_db(&self, db_name: &str) -> String {
        let admin_url = admin_pg_url();
        let pg_cfg: postgres::Config = admin_url
            .parse()
            .expect("parse AGENT_BODY_TEST_PG_ADMIN_URL");
        let host = match pg_cfg.get_hosts().first() {
            Some(postgres::config::Host::Tcp(h)) => h.as_str(),
            #[cfg(unix)]
            Some(postgres::config::Host::Unix(p)) => p.to_str().unwrap_or("127.0.0.1"),
            None => "127.0.0.1",
        };
        let port = pg_cfg.get_ports().first().copied().unwrap_or(5432);
        format!(
            "host={} port={} user={} password='{}' dbname={} connect_timeout=5",
            host, port, self.role_name, self.password, db_name
        )
    }
}

impl Drop for TempPgRole {
    fn drop(&mut self) {
        let admin_url = admin_pg_url();
        if let Ok(mut admin) = postgres::Client::connect(&admin_url, postgres::NoTls) {
            let _ = admin.batch_execute(&format!("DROP ROLE IF EXISTS {}", self.role_name));
        }
    }
}

#[test]
fn pg_tx_live_optional_rls_hardening_ddl_enforces_physical_isolation() {
    let Some(temp_db) = TempPgDatabase::try_create("pg_tx_live_optional_rls_hardening_ddl_enforces_physical_isolation") else {
        return;
    };

    // 先初始化四表并写入两租户真实数据
    let engine = PgTxEngine::connect(ext_mem_pg_tx::PgTxConfig {
        pg_url: temp_db.pg_url.clone(),
        pool_size: 4,
        tenant_scope: "tenant_alpha".to_string(),
        vector_backend: VectorBackendKind::None,
        max_occ_retries: 8,
    })
    .expect("connect engine");

    let alpha_ev = engine
        .append_event(&make_write_input(
            "body-rls",
            "tenant_alpha",
            "rls:shared",
            "AlphaSecretRlsToken",
            None,
        ))
        .expect("append alpha event");
    let beta_ev = engine
        .append_event(&make_write_input(
            "body-rls",
            "tenant_beta",
            "rls:shared",
            "BetaSecretRlsToken",
            None,
        ))
        .expect("append beta event");

    let mut admin =
        postgres::Client::connect(&temp_db.pg_url, postgres::NoTls).expect("connect db admin");
    let snap_alpha = uuid::Uuid::new_v4().to_string();
    let snap_beta = uuid::Uuid::new_v4().to_string();
    admin
        .execute(
            "INSERT INTO ext_mem_pg_tx__fast_weight_snapshots
             (snapshot_id, body_id, tenant_scope, base_model_id, anchored_epoch, adapter_kind, artifact_uri, norm_ratio, status)
             VALUES ($1::text::uuid, 'body-rls', 'tenant_alpha', 'qwen3-8b', $2, 'scol_lora', 's3://bucket/alpha', 1.0, 'active'),
                    ($3::text::uuid, 'body-rls', 'tenant_beta', 'qwen3-8b', $4, 'scol_lora', 's3://bucket/beta', 1.0, 'active')",
            &[&snap_alpha, &alpha_ev.tx_epoch, &snap_beta, &beta_ev.tx_epoch],
        )
        .expect("seed fast_weight_snapshots");
    admin
        .execute(
            "INSERT INTO ext_mem_pg_tx__compaction_jobs
             (job_kind, tenant_scope, from_epoch, to_epoch, state, audit_trace_id)
             VALUES ('sleep_context', 'tenant_alpha', 1, $1, 'committed', 'trace-alpha'),
                    ('sleep_context', 'tenant_beta', 1, $2, 'committed', 'trace-beta')",
            &[&alpha_ev.tx_epoch, &beta_ev.tx_epoch],
        )
        .expect("seed compaction_jobs");

    // 连续执行两次验证脚本幂等性
    admin
        .batch_execute(PG_TX_RLS_HARDENING_SQL)
        .expect("apply PG_TX_RLS_HARDENING_SQL first time");
    admin
        .batch_execute(PG_TX_RLS_HARDENING_SQL)
        .expect("apply PG_TX_RLS_HARDENING_SQL second time (idempotent)");
    drop(admin);

    // 用非超管角色验证（先释放 temp_db 再释放 temp_role，避免权限依赖冲突）
    let temp_role = TempPgRole::create(&temp_db.pg_url);
    let rls_url = temp_role.conn_url_for_db(&temp_db.db_name);
    let mut client =
        postgres::Client::connect(&rls_url, postgres::NoTls).expect("connect as rls role");

    // 1. 未设置 app.tenant_scope 时裸查全部 Fail-Closed (0 行)
    for query in [
        "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__events",
        "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__segments",
        "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__fast_weight_snapshots",
        "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__compaction_jobs",
        "SELECT count(*)::BIGINT FROM agent_memory_events",
    ] {
        let cnt: i64 = client.query_one(query, &[]).expect(query).get(0);
        assert_eq!(cnt, 0, "unset app.tenant_scope must return 0 for: {}", query);
    }

    // 2. 事务内 SET LOCAL app.tenant_scope = 'tenant_alpha'
    {
        let mut tx = client.transaction().expect("begin alpha tx");
        tx.batch_execute("SET LOCAL app.tenant_scope = 'tenant_alpha'")
            .expect("set local alpha");
        let ev_cnt: i64 = tx
            .query_one("SELECT count(*)::BIGINT FROM ext_mem_pg_tx__events", &[])
            .expect("alpha events count")
            .get(0);
        let ev_view_cnt: i64 = tx
            .query_one("SELECT count(*)::BIGINT FROM agent_memory_events", &[])
            .expect("alpha view count")
            .get(0);
        let seg_cnt: i64 = tx
            .query_one("SELECT count(*)::BIGINT FROM ext_mem_pg_tx__segments", &[])
            .expect("alpha segments count")
            .get(0);
        let fw_cnt: i64 = tx
            .query_one(
                "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__fast_weight_snapshots",
                &[],
            )
            .expect("alpha fw count")
            .get(0);
        let job_cnt: i64 = tx
            .query_one(
                "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__compaction_jobs",
                &[],
            )
            .expect("alpha jobs count")
            .get(0);
        let leaked_beta: i64 = tx
            .query_one(
                "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__events WHERE tenant_scope <> 'tenant_alpha'",
                &[],
            )
            .expect("alpha leak check")
            .get(0);
        assert_eq!(ev_cnt, 1);
        assert_eq!(ev_view_cnt, 1);
        assert_eq!(seg_cnt, 1);
        assert_eq!(fw_cnt, 1);
        assert_eq!(job_cnt, 1);
        assert_eq!(leaked_beta, 0);

        // 3. 同一事务内尝试伪造写入 tenant_beta 必须被 RLS WITH CHECK 拒绝
        let cross_insert = tx.execute(
            "INSERT INTO ext_mem_pg_tx__events (body_id, tenant_scope, fact_key, payload_redacted, evidence_sha256, tx_epoch)
             VALUES ('body-rls', 'tenant_beta', 'rls:spoof', '{}'::jsonb, '\\x00'::bytea, 999999)",
            &[],
        );
        assert!(
            cross_insert.is_err(),
            "cross-tenant INSERT must be rejected by FORCE RLS WITH CHECK"
        );
        tx.rollback().expect("rollback alpha tx");
    }

    // 4. 切换到 tenant_beta 事务仅见 tenant_beta 行
    {
        let mut tx = client.transaction().expect("begin beta tx");
        tx.batch_execute("SET LOCAL app.tenant_scope = 'tenant_beta'")
            .expect("set local beta");
        let beta_ev_cnt: i64 = tx
            .query_one("SELECT count(*)::BIGINT FROM agent_memory_events", &[])
            .expect("beta view count")
            .get(0);
        let beta_fw_cnt: i64 = tx
            .query_one(
                "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__fast_weight_snapshots",
                &[],
            )
            .expect("beta fw count")
            .get(0);
        let beta_job_cnt: i64 = tx
            .query_one(
                "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__compaction_jobs",
                &[],
            )
            .expect("beta jobs count")
            .get(0);
        let leaked_alpha: i64 = tx
            .query_one(
                "SELECT count(*)::BIGINT FROM agent_memory_events WHERE tenant_scope <> 'tenant_beta'",
                &[],
            )
            .expect("beta leak check")
            .get(0);
        assert_eq!(beta_ev_cnt, 1);
        assert_eq!(beta_fw_cnt, 1);
        assert_eq!(beta_job_cnt, 1);
        assert_eq!(leaked_alpha, 0);
        tx.rollback().expect("rollback beta tx");
    }

    drop(client);
    drop(engine);
    drop(temp_db);
    drop(temp_role);
}

#[test]
fn pg_tx_live_fde_three_role_tenants_force_rls_concurrent_stress() {
    let Some(temp_db) = TempPgDatabase::try_create("pg_tx_live_fde_three_role_tenants_force_rls_concurrent_stress") else {
        eprintln!("[FDE-PG-RLS] skipped: PostgreSQL instance unavailable");
        return;
    };

    let engine = PgTxEngine::connect(ext_mem_pg_tx::PgTxConfig {
        pg_url: temp_db.pg_url.clone(),
        pool_size: 4,
        tenant_scope: "role_pg_dba_fde".to_string(),
        vector_backend: VectorBackendKind::None,
        max_occ_retries: 8,
    })
    .expect("connect engine for schema init");

    let roles = [
        "role_pg_dba_fde",
        "role_finops_refund_auditor",
        "role_sec_incident_responder",
    ];

    for r in roles {
        engine
            .append_event(&make_write_input(
                "body-fde-rls",
                r,
                "fde:seed",
                &format!("seed-secret-for-{r}"),
                None,
            ))
            .expect("seed role event");
    }

    let mut admin =
        postgres::Client::connect(&temp_db.pg_url, postgres::NoTls).expect("connect admin");
    admin
        .batch_execute(PG_TX_RLS_HARDENING_SQL)
        .expect("apply PG_TX_RLS_HARDENING_SQL");
    drop(admin);

    let temp_role = TempPgRole::create(&temp_db.pg_url);
    let rls_url = temp_role.conn_url_for_db(&temp_db.db_name);

    // 3 并发线程（模拟 3 个 FDE 角色租户），每线程 30 事务（写 1 条 + 读校验 0 跨租户泄漏 + 伪造跨租户写必拒）
    let mut handles = Vec::new();
    for (idx, role_scope) in roles.iter().enumerate() {
        let url = rls_url.clone();
        let my_scope = (*role_scope).to_string();
        let other_scope = roles[(idx + 1) % roles.len()].to_string();
        handles.push(std::thread::spawn(move || {
            let mut client =
                postgres::Client::connect(&url, postgres::NoTls).expect("connect rls thread");
            let mut cross_write_rejected = 0usize;
            let mut cross_read_leaks = 0usize;
            for step in 0..30usize {
                let mut tx = client.transaction().expect("begin tenant tx");
                tx.batch_execute(&format!("SET LOCAL app.tenant_scope = '{my_scope}'"))
                    .expect("set local scope");
                let key = format!("fde:hot:{step}");
                let epoch = 10_000_i64 + (idx as i64) * 1000 + step as i64;
                tx.execute(
                    "INSERT INTO ext_mem_pg_tx__events (body_id, tenant_scope, fact_key, payload_redacted, evidence_sha256, tx_epoch)
                     VALUES ('body-fde-rls', $1, $2, jsonb_build_object('role', $1::text, 'step', $3::int), '\\x01'::bytea, $4)",
                    &[&my_scope, &key, &(step as i32), &epoch],
                )
                .expect("own tenant insert must succeed");

                let leaks: i64 = tx
                    .query_one(
                        "SELECT count(*)::BIGINT FROM ext_mem_pg_tx__events WHERE tenant_scope <> $1",
                        &[&my_scope],
                    )
                    .expect("leak check query")
                    .get(0);
                cross_read_leaks += leaks as usize;

                // 用 SAVEPOINT 测试跨租户伪造 INSERT 被 FORCE RLS WITH CHECK 阻断而不中断事务
                tx.batch_execute("SAVEPOINT sp_spoof")
                    .expect("create savepoint");
                let spoof = tx.execute(
                    "INSERT INTO ext_mem_pg_tx__events (body_id, tenant_scope, fact_key, payload_redacted, evidence_sha256, tx_epoch)
                     VALUES ('body-fde-rls', $1, 'fde:spoof', '{}'::jsonb, '\\x02'::bytea, $2)",
                    &[&other_scope, &(epoch + 500)],
                );
                if spoof.is_err() {
                    cross_write_rejected += 1;
                    tx.batch_execute("ROLLBACK TO SAVEPOINT sp_spoof")
                        .expect("rollback savepoint");
                }
                tx.commit().expect("commit own tenant tx");
            }
            (my_scope, cross_read_leaks, cross_write_rejected)
        }));
    }

    let mut total_leaks = 0usize;
    let mut total_rejected = 0usize;
    for h in handles {
        let (scope, leaks, rejected) = h.join().expect("join rls thread");
        assert_eq!(leaks, 0, "tenant {scope} saw cross-tenant rows");
        assert_eq!(rejected, 30, "tenant {scope} must reject all 30 spoofed writes");
        total_leaks += leaks;
        total_rejected += rejected;
    }

    // 裸连接未设 app.tenant_scope 必须 fail-closed 返回 0 行
    let mut bare =
        postgres::Client::connect(&rls_url, postgres::NoTls).expect("connect bare rls role");
    let bare_cnt: i64 = bare
        .query_one("SELECT count(*)::BIGINT FROM ext_mem_pg_tx__events", &[])
        .expect("bare count")
        .get(0);
    assert_eq!(bare_cnt, 0, "unset app.tenant_scope must fail-closed to 0 rows");

    eprintln!(
        "[FDE-PG-RLS] tenants=3 total_tx=90 cross_read_leaks={} cross_write_rejected={}/90 bare_fail_closed_rows={}",
        total_leaks, total_rejected, bare_cnt
    );

    drop(bare);
    drop(engine);
    drop(temp_db);
    drop(temp_role);
}
