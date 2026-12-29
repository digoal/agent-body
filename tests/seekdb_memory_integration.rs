//! OceanBase SeekDB 数据库层扩展集成测试（离线降级/安全契约 + 可选真实 SeekDB 全链路回归）。

use agent_body::config::MemoryConfig;
use agent_body::memory::adapters::seekdb::{
    seekdb_mirror_memory_id, SeekDbAdapterConfig, SeekDbMemoryAdapter,
};
use agent_body::memory::adapters::{AdapterConfig, MemoryFactory};
use agent_body::memory::{MemoryProvider, TxEvidenceTier, TxMemoryProvider, TxMemoryWriteInput, TxSearchOptions};
use agent_body::storage::Storage;

#[test]
fn test_seekdb_config_validation_and_offline_fallback() {
    let mut cfg = MemoryConfig {
        provider: "seekdb".to_string(),
        fallback_to_sqlite: true,
        ..Default::default()
    };
    assert!(cfg.is_tx_provider());
    assert!(cfg.validate(None).is_ok());

    cfg.seekdb_pool_size = 0;
    assert!(cfg.validate(None).is_err());
    cfg.seekdb_pool_size = 8;

    cfg.seekdb_vector_dim = 5000;
    assert!(cfg.validate(None).is_err());
    cfg.seekdb_vector_dim = 64;

    cfg.seekdb_hybrid_alpha = 1.5;
    assert!(cfg.validate(None).is_err());
    cfg.seekdb_hybrid_alpha = 0.5;

    // 关闭降级且未配置 URL 必须 fail-closed
    cfg.fallback_to_sqlite = false;
    cfg.seekdb_url = None;
    if std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .is_none()
    {
        assert!(cfg.validate(None).is_err());
    }

    // 确定性镜像 ID 防碰撞
    assert_ne!(
        seekdb_mirror_memory_id("a:b_c"),
        seekdb_mirror_memory_id("a_b:c")
    );

    // 不可达端口允许降级时无缝切回 SQLite
    let storage = Storage::open_in_memory().expect("in-memory sqlite");
    let adapter = SeekDbMemoryAdapter::connect_or_fallback(
        SeekDbAdapterConfig {
            seekdb_url: "mysql://root@127.0.0.1:19997/nonexistent".to_string(),
            pool_size: 4,
            tenant_scope: "host_alpha".to_string(),
            vector_dim: 0,
            hybrid_alpha: 0.5,
            fallback_to_sqlite: true,
            mirror_writes_to_sqlite: true,
        },
        storage.clone(),
    )
    .expect("fallback should succeed");
    assert!(!adapter.is_seekdb_active());
    assert_eq!(adapter.provider_name(), "seekdb_fallback_sqlite");
    assert!(adapter.fallback_reason().is_some());

    // 严格模式必须报错且 Debug 输出脱敏 URL
    let strict_cfg = SeekDbAdapterConfig {
        seekdb_url: "mysql://root:topsecret@127.0.0.1:19997/nonexistent".to_string(),
        pool_size: 4,
        tenant_scope: "host_alpha".to_string(),
        vector_dim: 0,
        hybrid_alpha: 0.5,
        fallback_to_sqlite: false,
        mirror_writes_to_sqlite: true,
    };
    let dbg_str = format!("{:?}", strict_cfg);
    assert!(!dbg_str.contains("topsecret"));
    assert!(dbg_str.contains("<redacted>"));
    assert!(SeekDbMemoryAdapter::connect_or_fallback(strict_cfg, storage.clone()).is_err());

    // MemoryFactory::create / create_tx_for 均可识别 "seekdb"
    let factory_cfg = AdapterConfig {
        seekdb_url: "mysql://root@127.0.0.1:19997/nonexistent".to_string(),
        fallback_to_sqlite: true,
        ..AdapterConfig::default()
    };
    let mp = MemoryFactory::create("seekdb", &factory_cfg, storage.clone()).expect("factory create");
    assert_eq!(mp.provider_name(), "seekdb_fallback_sqlite");
    let txp = MemoryFactory::create_tx_for("seekdb", &factory_cfg, storage).expect("factory create_tx_for");
    assert!(!txp.tx_health().expect("tx_health").connected);
}

#[test]
fn test_live_seekdb_adapter_full_flow_and_tenant_isolation() {
    let url = match std::env::var("AGENT_BODY_TEST_SEEKDB_URL") {
        Ok(u) if !u.trim().is_empty() => u,
        _ => {
            if std::env::var("AGENT_BODY_REQUIRE_SEEKDB").as_deref() == Ok("1") {
                panic!("AGENT_BODY_REQUIRE_SEEKDB=1 但未设置 AGENT_BODY_TEST_SEEKDB_URL");
            }
            eprintln!("跳过真实 SeekDB 集成回归（未设置 AGENT_BODY_TEST_SEEKDB_URL）");
            return;
        }
    };

    let storage = Storage::open_in_memory().expect("in-memory sqlite");
    let adapter = SeekDbMemoryAdapter::connect_or_fallback(
        SeekDbAdapterConfig {
            seekdb_url: url,
            pool_size: 4,
            tenant_scope: "host_alpha".to_string(),
            vector_dim: 64,
            hybrid_alpha: 0.5,
            fallback_to_sqlite: false,
            mirror_writes_to_sqlite: true,
        },
        storage.clone(),
    )
    .expect("connect live SeekDB");
    assert!(adapter.is_seekdb_active());

    let tag = uuid::Uuid::new_v4().simple().to_string();
    let fk_host = format!("arch:seekdb:{}", tag);
    let fk_other = format!("arch:other:{}", tag);

    // 宿主租户写入应脱敏并同步至本地 SQLite 镜像
    let out1 = adapter
        .append_tx_event(&TxMemoryWriteInput {
            body_id: "body-e2e".to_string(),
            tenant_scope: "host_alpha".to_string(),
            fact_key: fk_host.clone(),
            memory_type: "decision".to_string(),
            content: format!("SeekDB 集成实测 {} token=sk-testsecretkey1234567890", tag),
            summary: Some("E2E 脱敏镜像测试".to_string()),
            tags: vec!["seekdb".to_string(), "e2e".to_string()],
            evidence_tier: TxEvidenceTier::L1Explicit,
            salience_score: 0.9,
            expected_epoch: Some(0),
            source_agent: Some("e2e".to_string()),
            source_session: None,
            embedding_ref: None,
        })
        .expect("append host_alpha");
    assert!(out1.tx_epoch > 0);
    let mirror = storage
        .get_memory_by_id(&seekdb_mirror_memory_id(&fk_host))
        .expect("query mirror")
        .expect("host_alpha mirror must exist");
    assert!(!mirror.content.contains("sk-testsecretkey1234567890"));

    // 跨租户写入不得污染宿主本地 SQLite 镜像
    adapter
        .append_tx_event(&TxMemoryWriteInput {
            body_id: "body-e2e".to_string(),
            tenant_scope: "tenant_beta".to_string(),
            fact_key: fk_other.clone(),
            memory_type: "fact".to_string(),
            content: format!("Beta 隔离数据 {}", tag),
            summary: None,
            tags: vec!["beta".to_string()],
            evidence_tier: TxEvidenceTier::L2Structural,
            salience_score: 0.8,
            expected_epoch: Some(0),
            source_agent: Some("e2e".to_string()),
            source_session: None,
            embedding_ref: None,
        })
        .expect("append tenant_beta");
    assert!(storage
        .get_memory_by_id(&seekdb_mirror_memory_id(&fk_other))
        .expect("query beta mirror")
        .is_none());

    // 按宿主租户检索绝不返回 tenant_beta
    let snap = adapter
        .search_tx(
            &tag,
            &TxSearchOptions {
                tenant_scope: "host_alpha".to_string(),
                as_of_epoch: None,
                include_history: false,
                limit: 10,
            },
        )
        .expect("search host_alpha");
    assert!(!snap.fallback_active);
    assert!(snap.hits.iter().any(|h| h.fact_key == fk_host));
    assert!(!snap.hits.iter().any(|h| h.tenant_scope == "tenant_beta"));

    // 墓碑清理
    assert_eq!(
        adapter
            .tombstone_fact("body-e2e", "host_alpha", &fk_host, "e2e_cleanup")
            .expect("tombstone host_alpha"),
        1
    );
    let _ = adapter.tombstone_fact("body-e2e", "tenant_beta", &fk_other, "e2e_cleanup");
}
