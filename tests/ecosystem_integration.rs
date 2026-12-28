use agent_body::api::mcp_tools::McpToolRegistry;
use agent_body::config::Config;
use agent_body::ecosystem::{
    ContextBudgetRouter, ContextRouteRequest, ExternalContactsManager, McpConfigScanner,
    SkillCatalogScanner,
};
use agent_body::storage::models::ExternalServiceRecord;
use agent_body::storage::Storage;
use serde_json::json;

#[test]
fn test_ecosystem_end_to_end_and_35_mcp_tools() {
    let storage = Storage::open_in_memory().expect("open_in_memory");

    // 1. 验证 MCP 工具注册总数已达 47 个（43 legacy + 4 领域拆分工具）
    let registry = McpToolRegistry::new(storage.clone());
    let tools = registry.list_tools();
    assert_eq!(tools.len(), 47, "RFC 28 Phase 2 后原生 MCP 工具应为 47 个");

    // 2. 构造临时目录测试 SKILL 与 MCP 扫描
    let tmp = std::env::temp_dir().join(format!("agent_body_eco_e2e_{}", uuid::Uuid::new_v4()));
    let skill_a = tmp.join("skills/postgres-tuning");
    let skill_b = tmp.join("skills/video-editor");
    std::fs::create_dir_all(&skill_a).expect("mkdir a");
    std::fs::create_dir_all(&skill_b).expect("mkdir b");

    std::fs::write(
        skill_a.join("SKILL.md"),
        "---\nname: postgres-tuning\ndescription: PostgreSQL vacuum checkpoint WAL tuning\n---\n# Detail\n...",
    )
    .expect("write skill a");
    std::fs::write(
        skill_b.join("SKILL.md"),
        "---\nname: video-editor\ndescription: ffmpeg clip subtitle transcode\n---\n# Detail\n...",
    )
    .expect("write skill b");

    let mcp_cfg = tmp.join("mcp.json");
    std::fs::write(
        &mcp_cfg,
        r#"{
  "mcpServers": {
    "demo-search": {
      "command": "npx",
      "args": ["-y", "demo-search"],
      "env": { "SEARCH_TOKEN": "sk-must-not-be-persisted" }
    }
  }
}"#,
    )
    .expect("write mcp");

    let mcp_scanner = McpConfigScanner::new(storage.clone());
    let (mcp_cnt, sanitized) = mcp_scanner.scan_config_file("cursor", &mcp_cfg).expect("scan mcp");
    assert_eq!(mcp_cnt, 1);
    assert_eq!(sanitized, 1);

    let mcps = storage.list_mcp_catalog().expect("list mcp");
    assert_eq!(mcps.len(), 1);
    let dumped = serde_json::to_string(&mcps).expect("json");
    assert!(!dumped.contains("sk-must-not-be-persisted"), "MCP 扫描必须脱敏明文密钥");

    let skill_scanner = SkillCatalogScanner::new(storage.clone());
    let (sk_cnt, _) = skill_scanner.scan_roots(&[tmp.join("skills")]).expect("scan skills");
    assert_eq!(sk_cnt, 2);

    // 3. 外部服务通讯录：防明文密钥拦截 + Config 冷启动
    let contacts = ExternalContactsManager::new(storage.clone());
    let bad_svc = ExternalServiceRecord {
        id: "svc:bad".to_string(),
        service_name: "bad".to_string(),
        category: "llm".to_string(),
        endpoint: "https://api.example.com".to_string(),
        protocol: "https".to_string(),
        capabilities: "llm".to_string(),
        auth_type: "bearer_env".to_string(),
        auth_env_var: Some("API_KEY".to_string()),
        health_endpoint: None,
        usage_example: Some("Bearer sk-leak-secret".to_string()),
        status: "unknown".to_string(),
        last_checked_at: None,
    };
    assert!(contacts.register_service(&bad_svc).is_err());

    let cfg = Config::default();
    assert!(contacts.bootstrap_from_config(&cfg).expect("bootstrap") >= 1);

    // 4. Context 防爆路由器与 MCP 端点联动
    let router = ContextBudgetRouter::new(storage.clone());
    let plan = router
        .route(&ContextRouteRequest {
            intent: "PostgreSQL WAL tuning".to_string(),
            budget_tokens: 500,
            max_skills: 1,
            max_mcps: 1,
            max_services: 1,
        })
        .expect("route");
    assert_eq!(plan.skills.len(), 1);
    assert_eq!(plan.skills[0].skill_name, "postgres-tuning");
    assert!(plan.route_tokens_used <= 550);

    let mcp_out = registry
        .call_tool("body_skill_route", json!({ "action": "route", "intent": "PostgreSQL", "budget_tokens": 500 }))
        .expect("call body_skill_route");
    assert!(mcp_out.contains("postgres-tuning"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_skill_vault_end_to_end_scan_route_and_policy() {
    use agent_body::body::{AutonomyLevel, PolicyDecisionPoint};
    use agent_body::config::McpToolProfile;
    use agent_body::ecosystem::skill_vault::{audit_context_leak, park_skill, restore_skill};

    let tmp = tempfile::tempdir().expect("tempdir");
    let native_dir = tmp.path().join("native_skills");
    let vault_root = tmp.path().join("skill_vault");
    let sdir = native_dir.join("pg-vacuum-lab");
    std::fs::create_dir_all(&sdir).expect("mkdir");
    std::fs::write(
        sdir.join("SKILL.md"),
        "---\nname: pg-vacuum-lab\ndescription: PostgreSQL autovacuum bloat diagnosis helper\n---\n# Vacuum\n",
    )
    .expect("write");

    let entry = park_skill("pg-vacuum-lab", std::slice::from_ref(&native_dir), &vault_root)
        .expect("park");
    assert_eq!(entry.skill_name, "pg-vacuum-lab");

    let rep = audit_context_leak(std::slice::from_ref(&native_dir), &vault_root).expect("audit");
    assert_eq!(rep.resident_native_count, 0);
    assert_eq!(rep.cold_vault_count, 1);

    let storage = Storage::open_in_memory().expect("open");
    let scanner = SkillCatalogScanner::new(storage.clone());
    let (vcnt, _) = scanner.scan_vault(&vault_root).expect("scan_vault");
    assert_eq!(vcnt, 1);

    let router = ContextBudgetRouter::new(storage.clone());
    let plan = router
        .route(&ContextRouteRequest {
            intent: "autovacuum bloat".to_string(),
            budget_tokens: 500,
            max_skills: 2,
            max_mcps: 1,
            max_services: 1,
        })
        .expect("route");
    assert_eq!(plan.skills.len(), 1);
    assert_eq!(plan.skills[0].residency, "cold_vault");
    assert!(plan.markdown.contains("[cold_vault"));

    // Verify policy classification: audit is L0, park/restore are L2 fail-closed, wake/unstage are L1
    let d_audit = PolicyDecisionPoint::evaluate_action("skill_audit", None, false);
    assert_eq!(d_audit.level, AutonomyLevel::L0Observe);
    assert!(d_audit.allowed);
    let d_park = PolicyDecisionPoint::evaluate_action("skill_vault_park", Some("pg-vacuum-lab"), false);
    assert_eq!(d_park.level, AutonomyLevel::L2Supervised);
    assert!(!d_park.allowed);
    let d_wake = PolicyDecisionPoint::evaluate_action("skill_wake", Some("pg-vacuum-lab"), false);
    assert_eq!(d_wake.level, AutonomyLevel::L1Autonomic);
    assert!(d_wake.allowed);

    // Verify MCP tool count is 47 and dev/full profile exposes skill_audit via body_ops_state
    let dev_reg = McpToolRegistry::with_profile(storage.clone(), McpToolProfile::Dev);
    let full_reg = McpToolRegistry::with_profile(storage, McpToolProfile::Full);
    assert_eq!(full_reg.list_tools().len(), 47);
    let dev_state = dev_reg
        .list_tools()
        .into_iter()
        .find(|t| t["name"] == "body_ops_state")
        .expect("dev body_ops_state");
    let dev_actions = dev_state["inputSchema"]["properties"]["action"]["enum"]
        .as_array()
        .expect("dev actions");
    assert!(dev_actions.iter().any(|v| v == "skill_audit"));
    assert!(dev_actions.iter().any(|v| v == "skill_vault_park"));
    assert!(dev_actions.iter().any(|v| v == "skill_wake"));
    assert!(dev_actions.iter().any(|v| v == "skill_unstage"));

    let restored = restore_skill("pg-vacuum-lab", &vault_root).expect("restore");
    assert_eq!(restored.skill_name, "pg-vacuum-lab");
    assert!(sdir.join("SKILL.md").is_file());
}
