//! `ext-mem-pg-tx` 集成回归测试：微内核安装、私有表前缀校验、四端 Parity 派生与离线降级

use agent_body_kernel::{HttpRequest, KernelRuntime};
use agent_body_sdk::{
    evaluate_fast_weight_gates, validate_artifact_uri, AdapterKind, FastWeightCompactRequest,
    FastWeightGateMetrics, FastWeightGatePolicy, FastWeightRuntimeClient,
};
use ext_mem_pg_tx::{
    body_module_magic, compact_episodic_texts, estimate_tokens_deterministic, MemPgTxExtension,
    MockFastWeightRuntime, MockRuntimeFault, PgTxEngine, QueryPredictabilityGate, SalienceInput,
    SalienceScorer, SalienceTier, VectorBackendKind, PG_TX_SCHEMA_SQL,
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

struct TempPgDatabase {
    db_name: String,
    pg_url: String,
}

impl TempPgDatabase {
    fn try_create() -> Option<Self> {
        let admin_url = std::env::var("AGENT_BODY_TEST_PG_ADMIN_URL")
            .unwrap_or_else(|_| ADMIN_PG_CONN.to_string());
        let mut admin = match postgres::Client::connect(&admin_url, postgres::NoTls) {
            Ok(c) => c,
            Err(err) => {
                if std::env::var("AGENT_BODY_REQUIRE_PG").as_deref() == Ok("1") {
                    panic!("AGENT_BODY_REQUIRE_PG=1 但 PostgreSQL 不可达: {}", err);
                }
                eprintln!(
                    "[SKIP][PG] PostgreSQL unreachable: {} (set AGENT_BODY_REQUIRE_PG=1 to fail closed)",
                    err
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
        let admin_url = std::env::var("AGENT_BODY_TEST_PG_ADMIN_URL")
            .unwrap_or_else(|_| ADMIN_PG_CONN.to_string());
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
    let Some(temp_db) = TempPgDatabase::try_create() else {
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
    let Some(temp_db) = TempPgDatabase::try_create() else {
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
