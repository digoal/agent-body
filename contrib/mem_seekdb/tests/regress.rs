//! `ext-mem-seekdb` 离线契约回归与真实 OceanBase SeekDB 端到端回归测试。

use agent_body_kernel::{HttpRequest, KernelRuntime};
use agent_body_sdk::SDK_API_VERSION;
use ext_mem_seekdb::{
    body_module_magic, deterministic_feature_vector, format_vector_literal, redact_seekdb_url,
    validate_seekdb_url, MemSeekDbExtension, SeekDbConfig, SeekDbTxEngine, SeekDbWriteInput,
    SEEKDB_SCHEMA_CONTRACT_SQL,
};

#[test]
fn test_microkernel_registration_and_security_guards() {
    let magic = body_module_magic();
    assert_eq!(magic.crate_name, "ext-mem-seekdb");
    assert_eq!(magic.sdk_api_version, SDK_API_VERSION);

    let mut rt = KernelRuntime::open_sqlite_in_memory(None).expect("open kernel");
    let mut ext = MemSeekDbExtension::default();
    ext.pool_size = 4;
    ext.tenant_scope = "tenant_alpha".to_string();
    let order = rt
        .install_extensions(&[Box::new(ext)])
        .expect("register ext-mem-seekdb");
    assert_eq!(order, vec!["mem_seekdb"]);

    // 验证私有表前缀迁移隔离
    rt.table_am()
        .exec_scoped_migration(
            "mem_seekdb",
            "ext_mem_seekdb__",
            "0.1.1",
            "INSERT INTO ext_mem_seekdb__catalog_meta (meta_key, meta_json) VALUES ('schema_ver', '\"0.1.0\"');",
        )
        .expect("scoped private table write");

    // 验证 Parity Matrix 自动派生两个算子
    let parity_resp = rt.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/parity/matrix".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::Value::Null,
    });
    assert_eq!(parity_resp.status_code, 200);
    assert_eq!(parity_resp.body["total"], 2);

    assert!(SEEKDB_SCHEMA_CONTRACT_SQL.contains("ext_mem_seekdb__epoch_seq"));
    assert!(SEEKDB_SCHEMA_CONTRACT_SQL.contains("ext_mem_seekdb__events"));
    assert!(SEEKDB_SCHEMA_CONTRACT_SQL.contains("ext_mem_seekdb__segments"));

    // URL 脱敏与云元数据拦截
    assert_eq!(
        redact_seekdb_url("mysql://root:s3cr3t@127.0.0.1:2881/agent_body"),
        "mysql://root:<redacted>@127.0.0.1:2881/agent_body"
    );
    assert!(validate_seekdb_url("mysql://root@127.0.0.1:2881/ab").is_ok());
    assert!(validate_seekdb_url("http://127.0.0.1:2881/ab").is_err());
    assert!(validate_seekdb_url("mysql://root@169.254.169.254:2881/ab").is_err());

    // 未配置 SeekDB 时 status 优雅降级返回 fallback_active=true
    let st_resp = rt.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/mem/seekdb/status".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::Value::Null,
    });
    assert_eq!(st_resp.status_code, 200);
    assert_eq!(st_resp.body["data"]["connected"], serde_json::json!(false));
    assert_eq!(st_resp.body["data"]["fallback_active"], serde_json::json!(true));

    // 禁止通过 proc 参数覆盖 seekdb_url
    let override_resp = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/seekdb/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({ "seekdb_url": "mysql://evil@10.0.0.1:2881/db" }),
    });
    assert_ne!(override_resp.status_code, 200);

    // 禁止跨租户 proc 查询
    let tenant_resp = rt.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/mem/seekdb/query".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({ "query": "secret", "tenant_scope": "tenant_beta" }),
    });
    assert_ne!(tenant_resp.status_code, 200);

    // 确定性向量维度与 L2 归一化校验
    let v = deterministic_feature_vector("OceanBase SeekDB hybrid search 混合检索", 64);
    assert_eq!(v.len(), 64);
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-4, "norm={}", norm);
    assert!(format_vector_literal(&v).starts_with('['));
}

#[test]
fn test_live_seekdb_mvcc_bitemporal_tombstone_and_hybrid() {
    let url = match std::env::var("AGENT_BODY_SEEKDB_TEST_DSN")
        .or_else(|_| std::env::var("AGENT_BODY_TEST_SEEKDB_URL"))
    {
        Ok(u) if !u.trim().is_empty() => u,
        _ => {
            if std::env::var("AGENT_BODY_REQUIRE_SEEKDB").as_deref() == Ok("1") {
                panic!("AGENT_BODY_REQUIRE_SEEKDB=1 但未设置 AGENT_BODY_SEEKDB_TEST_DSN");
            }
            eprintln!(
                "[SKIPPED] test_live_seekdb_mvcc_bitemporal_tombstone_and_hybrid: set AGENT_BODY_SEEKDB_TEST_DSN (or AGENT_BODY_REQUIRE_SEEKDB=1 in strict CI)"
            );
            return;
        }
    };

    let mut cfg = SeekDbConfig::new(url);
    cfg.vector_dim = 64;
    cfg.tenant_scope = "ci_alpha".to_string();
    let engine = SeekDbTxEngine::connect(cfg).expect("connect SeekDB");
    let st = engine.status().expect("status");
    assert!(st.connected);
    eprintln!(
        "SeekDB connected: version={:?}, fts={}, vec={}",
        st.server_version, st.fts_backend, st.vector_backend
    );

    let run_tag = uuid::Uuid::new_v4().simple().to_string();
    let fk_alpha = format!("db_choice:{}", run_tag);
    let fk_beta = format!("beta_secret:{}", run_tag);

    // 1. 首写 v1
    let w1 = engine
        .append_event(&SeekDbWriteInput {
            body_id: "body-ci".to_string(),
            tenant_scope: "ci_alpha".to_string(),
            fact_key: fk_alpha.clone(),
            memory_type: "decision".to_string(),
            evidence_tier: "L1_EXPLICIT".to_string(),
            content: format!("项目选型 OceanBase SeekDB 单引擎混合检索 {}", run_tag),
            summary: Some("选型 v1".to_string()),
            tags: vec!["seekdb".to_string(), "v1".to_string()],
            salience_score: 0.9,
            expected_epoch: Some(0),
            source_agent: Some("ci".to_string()),
            source_session: None,
            embedding_ref: None,
        })
        .expect("write v1");

    // 2. 并发过期 expected_epoch 触发 MVCC_EPOCH_CONFLICT
    let conflict = engine.append_event(&SeekDbWriteInput {
        body_id: "body-ci".to_string(),
        tenant_scope: "ci_alpha".to_string(),
        fact_key: fk_alpha.clone(),
        memory_type: "decision".to_string(),
        evidence_tier: "L1_EXPLICIT".to_string(),
        content: "stale write".to_string(),
        summary: None,
        tags: vec![],
        salience_score: 0.5,
        expected_epoch: Some(0),
        source_agent: Some("ci".to_string()),
        source_session: None,
        embedding_ref: None,
    });
    assert!(conflict
        .expect_err("expected MVCC_EPOCH_CONFLICT")
        .to_string()
        .contains("MVCC_EPOCH_CONFLICT"));

    // 3. 正确 expected_epoch 写穿 v2
    let w2 = engine
        .append_event(&SeekDbWriteInput {
            body_id: "body-ci".to_string(),
            tenant_scope: "ci_alpha".to_string(),
            fact_key: fk_alpha.clone(),
            memory_type: "decision".to_string(),
            evidence_tier: "L1_EXPLICIT".to_string(),
            content: format!("项目升级 SeekDB HNSW 与 IK 全文融合 {}", run_tag),
            summary: Some("选型 v2".to_string()),
            tags: vec!["seekdb".to_string(), "hnsw".to_string()],
            salience_score: 0.95,
            expected_epoch: Some(w1.tx_epoch),
            source_agent: Some("ci".to_string()),
            source_session: None,
            embedding_ref: None,
        })
        .expect("write v2");
    assert_eq!(w2.superseded_event_id, Some(w1.event_id));

    // 4. 租户 Beta 写入隔离数据
    engine
        .append_event(&SeekDbWriteInput {
            body_id: "body-ci".to_string(),
            tenant_scope: "ci_beta".to_string(),
            fact_key: fk_beta.clone(),
            memory_type: "fact".to_string(),
            evidence_tier: "L2_STRUCTURAL".to_string(),
            content: format!("机密租金参数 {}", run_tag),
            summary: None,
            tags: vec!["secret".to_string()],
            salience_score: 0.8,
            expected_epoch: Some(0),
            source_agent: Some("ci".to_string()),
            source_session: None,
            embedding_ref: None,
        })
        .expect("write beta");

    // 5. 当前态混合检索（仅命中 alpha v2，绝不泄露 beta）
    let snap_now = engine
        .search(&run_tag, "ci_alpha", 10, None, false, None)
        .expect("search now");
    eprintln!("search_mode={}", snap_now.search_mode);
    assert!(snap_now.hits.iter().any(|h| h.event_id == w2.event_id));
    assert!(!snap_now.hits.iter().any(|h| h.event_id == w1.event_id));
    assert!(!snap_now.hits.iter().any(|h| h.tenant_scope == "ci_beta"));

    // 6. 双时态时间旅行回到 w1.tx_epoch
    let snap_old = engine
        .search(&run_tag, "ci_alpha", 10, Some(w1.tx_epoch), false, None)
        .expect("search as_of_epoch");
    assert!(snap_old.hits.iter().any(|h| h.event_id == w1.event_id));
    assert!(!snap_old.hits.iter().any(|h| h.event_id == w2.event_id));

    // 7. 历史演进链
    let hist = engine
        .fact_history("body-ci", "ci_alpha", &fk_alpha, 10)
        .expect("fact_history");
    assert_eq!(hist.len(), 2);

    // 8. 墓碑化确保 0% 僵尸召回
    let tomb = engine
        .tombstone_fact("body-ci", "ci_alpha", &fk_alpha, "ci_cleanup")
        .expect("tombstone alpha");
    assert_eq!(tomb, 1);
    let snap_after = engine
        .search(&run_tag, "ci_alpha", 10, None, false, None)
        .expect("search after tombstone");
    assert!(!snap_after.hits.iter().any(|h| h.fact_key == fk_alpha));

    // 清理 beta
    let _ = engine.tombstone_fact("body-ci", "ci_beta", &fk_beta, "ci_cleanup");
}
