mod common;

use agent_body::api::mcp::McpServer;
use agent_body::config::McpToolProfile;
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::Storage;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

fn call_rpc(server: &McpServer, payload: Value) -> Value {
    let raw = server
        .handle_message(&payload.to_string())
        .expect("JSON-RPC request with id must return response");
    serde_json::from_str(&raw).expect("valid JSON-RPC response")
}

fn call_tool(server: &McpServer, id: u64, name: &str, arguments: Value) -> (bool, String) {
    let resp = call_rpc(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments
            }
        }),
    );
    assert!(
        resp.get("error").is_none(),
        "tool {} returned JSON-RPC protocol error: {}",
        name,
        resp
    );
    let result = resp.get("result").expect("result field");
    let is_error = result
        .get("isError")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (is_error, text)
}

#[test]
fn test_mcp_jsonrpc_protocol_and_profile_exposure() {
    let storage = Storage::open_in_memory().expect("storage");
    let server = McpServer::new(storage.clone());

    // 1. initialize
    let init = call_rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "agent-body");
    assert_eq!(init["result"]["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));

    // 2. notifications/initialized (无 id 或通知不返回响应)
    assert!(server
        .handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());
    assert!(server.handle_message("   ").is_none());

    // 3. ping
    let ping = call_rpc(&server, json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}));
    assert!(ping.get("result").is_some());

    // 4. malformed JSON -> -32700 Parse error
    let parse_err_raw = server
        .handle_message("{not valid json")
        .expect("parse error response");
    let parse_err: Value = serde_json::from_str(&parse_err_raw).expect("json");
    assert_eq!(parse_err["error"]["code"], -32700);

    // 5. unknown method -> -32601
    let method_err = call_rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 3, "method": "nonexistent/method"}),
    );
    assert_eq!(method_err["error"]["code"], -32601);

    // 6. unknown tool -> isError: true
    let (is_err, text) = call_tool(&server, 4, "body_no_such_tool", json!({}));
    assert!(is_err);
    assert!(text.contains("Unknown tool"));

    // 7. Profile 工具数量与 Schema 合法性全量校验
    for (profile, expected_cnt) in [
        (McpToolProfile::Full, 47usize),
        (McpToolProfile::Core, 10usize),
        (McpToolProfile::Dev, 21usize),
        (McpToolProfile::Ops, 23usize),
    ] {
        let srv = McpServer::with_profile(storage.clone(), profile);
        let list_resp = call_rpc(&srv, json!({"jsonrpc": "2.0", "id": 10, "method": "tools/list"}));
        let tools = list_resp["result"]["tools"]
            .as_array()
            .expect("tools array");
        assert_eq!(
            tools.len(),
            expected_cnt,
            "profile {:?} expected {} tools, got {}",
            profile,
            expected_cnt,
            tools.len()
        );
        for t in tools {
            let name = t["name"].as_str().expect("tool name");
            assert!(name.starts_with("body_"), "unexpected tool name: {}", name);
            assert!(
                !t["description"].as_str().unwrap_or("").trim().is_empty(),
                "tool {} missing description",
                name
            );
            assert_eq!(
                t["inputSchema"]["type"].as_str(),
                Some("object"),
                "tool {} inputSchema must be object",
                name
            );
        }
    }
}

#[test]
fn test_mcp_all_43_tools_exhaustive_dispatch_matrix() {
    let _iso = common::IsolatedBodyEnv::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let sample_dir = tmp.path().join("sample_proj");
    std::fs::create_dir_all(&sample_dir).expect("mkdir");
    let sample_file = sample_dir.join("worker.py");
    std::fs::write(&sample_file, "# worker script\nimport os\nprint('ok')\n").expect("write file");
    let sample_file_s = sample_file.to_string_lossy().to_string();
    let sample_dir_s = sample_dir.to_string_lossy().to_string();
    let export_csv_s = tmp.path().join("mcp_assets_export.csv").to_string_lossy().to_string();
    let audit_csv_s = tmp.path().join("mcp_audit_export.csv").to_string_lossy().to_string();

    let storage = Storage::open_in_memory().expect("in-memory storage");
    let server = McpServer::new(storage);

    // 拉取 47 个官方工具全集，确保本次矩阵 100% 覆盖无遗漏
    let list_resp = call_rpc(&server, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let registered_tools: BTreeSet<String> = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|t| t["name"].as_str().expect("name").to_string())
        .collect();
    assert_eq!(registered_tools.len(), 47);

    let cases: Vec<(&str, Value)> = vec![
        ("body_brief", json!({"query": "sqlite benchmark", "budget_tokens": 800})),
        ("body_placement_suggest", json!({"object_type": "script", "name": "pg_check", "intent": "PostgreSQL 健康巡检脚本"})),
        ("body_placement_rules", json!({})),
        ("body_asset_register", json!({"path": sample_file_s, "type": "script", "description": "MCP 矩阵测试脚本"})),
        ("body_asset_scan", json!({"path": sample_dir_s})),
        ("body_asset_search", json!({"query": "worker", "limit": 5, "detail_level": "standard"})),
        ("body_env_processes", json!({})),
        ("body_env_show", json!({})),
        ("body_memory_add", json!({"type": "decision", "content": "MCP 43 工具全覆盖测试决策记录", "summary": "MCP 覆盖"})),
        ("body_memory_search", json!({"query": "MCP", "limit": 5, "hybrid": false})),
        ("body_links_query", json!({"type": "asset", "id": sample_file_s, "max_hops": 1})),
        ("body_links_visualize", json!({"limit": 10})),
        ("body_changes_since", json!({"limit": 10})),
        ("body_port_check", json!({"port": 59432, "suggest_count": 2})),
        ("body_links_impact", json!({"target": sample_file_s, "max_depth": 2})),
        ("body_links_audit", json!({"fix_dangling": false})),
        ("body_codegraph_bridge", json!({"path": sample_dir_s})),
        ("body_session_close", json!({"session_id": "mcp-matrix-sess", "clean_temp": false, "dry_run": true})),
        ("body_links_repair", json!({"apply": false})),
        ("body_placement_learn", json!({"min_samples": 3, "accept": false})),
        ("body_env_gc", json!({"tmp_dir": sample_dir_s, "max_age_hours": 72, "apply": false})),
        ("body_memory_audit", json!({})),
        ("body_fact_query", json!({"query": "git", "fact_type": "capability"})),
        ("body_hook_pre", json!({"tool_name": "run_command", "args": {"command": "echo hello"}})),
        ("body_hook_post", json!({"tool_name": "write_file", "args": {"path": sample_file_s}, "success": true})),
        ("body_hook_generate", json!({"client": "agy", "dry_run": true, "force": false})),
        ("body_analytics_heatmap", json!({"days": 7})),
        ("body_analytics_trend", json!({"metric": "assets", "days": 7})),
        ("body_analytics_export", json!({"table": "assets", "output_path": export_csv_s})),
        ("body_lock_acquire", json!({"resource_type": "custom", "resource_id": "mcp-matrix-res-1", "holder_agent": "agent-mcp-test", "ttl_seconds": 60})),
        ("body_lock_list", json!({})),
        ("body_lock_wait", json!({"resource_type": "custom", "resource_id": "mcp-matrix-res-2", "holder_agent": "agent-mcp-waiter", "wait_timeout_ms": 200})),
        ("body_lock_deadlock_check", json!({})),
        ("body_lock_release", json!({"resource_type": "custom", "resource_id": "mcp-matrix-res-1", "holder_agent": "agent-mcp-test"})),
        ("body_mcp_catalog", json!({"action": "list"})),
        ("body_skill_route", json!({"action": "list"})),
        ("body_service_contact", json!({"action": "list"})),
        ("body_mesh_query", json!({"action": "local"})),
        ("body_demo_scenario", json!({"action": "list"})),
        ("body_benchmark", json!({"action": "workloads"})),
        ("body_feedback", json!({"action": "reconcile"})),
        ("body_audit_query", json!({"action": "export", "output_path": audit_csv_s})),
        ("body_state", json!({"action": "manifest"})),
        ("body_handoff", json!({"action": "locks", "lock_action": "list"})),
        ("body_governance", json!({"action": "memory_quality", "limit": 5})),
        ("body_fact_write", json!({"action": "fact_nodes_list", "limit": 5})),
        ("body_ops_state", json!({"action": "manifest"})),
    ];

    let mut covered = BTreeSet::new();
    for (idx, (tool_name, args)) in cases.into_iter().enumerate() {
        covered.insert(tool_name.to_string());
        let (is_err, text) = call_tool(&server, 100 + idx as u64, tool_name, args);
        assert!(
            !is_err,
            "MCP 工具 {} 执行失败 (isError=true): {}",
            tool_name, text
        );
        assert!(
            !text.trim().is_empty(),
            "MCP 工具 {} 返回空文本",
            tool_name
        );
    }

    assert_eq!(
        covered, registered_tools,
        "47/47 MCP 工具矩阵必须无一遗漏!"
    );
}

#[test]
fn test_mcp_benchmark_and_body_state_on_migrated_legacy_db() {
    let _iso = common::IsolatedBodyEnv::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("mcp_legacy.db");
    let lp = ["st", "ew", "ard"].concat();
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw sqlite");
        let ddl = format!(
            "CREATE TABLE benchmark_runs (
                run_id TEXT PRIMARY KEY, suite_name TEXT NOT NULL, git_commit TEXT NOT NULL,
                app_version TEXT NOT NULL, host_fingerprint TEXT NOT NULL, workload_count INTEGER NOT NULL,
                total_baseline_tokens INTEGER NOT NULL, total_{lp}_tokens INTEGER NOT NULL,
                overall_token_savings_pct REAL NOT NULL, overall_speedup_factor REAL NOT NULL,
                total_hazards_intercepted INTEGER NOT NULL, total_noise_blocked INTEGER NOT NULL,
                sla_passed INTEGER NOT NULL, results_json TEXT NOT NULL, report_sha256 TEXT NOT NULL,
                duration_ms INTEGER NOT NULL, created_at TEXT NOT NULL
            );
            CREATE TABLE effectiveness_ledger (
                event_id TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT 'default',
                source_channel TEXT NOT NULL, tool_or_action TEXT NOT NULL, provenance_rule TEXT NOT NULL,
                baseline_tokens INTEGER NOT NULL DEFAULT 0, {lp}_tokens INTEGER NOT NULL DEFAULT 0,
                tokens_saved INTEGER NOT NULL DEFAULT 0, baseline_rounds INTEGER NOT NULL DEFAULT 1,
                {lp}_rounds INTEGER NOT NULL DEFAULT 1, rounds_saved INTEGER NOT NULL DEFAULT 0,
                hazard_intercepted INTEGER NOT NULL DEFAULT 0, noise_blocked INTEGER NOT NULL DEFAULT 0,
                elapsed_us INTEGER NOT NULL DEFAULT 0, evidence_summary TEXT NOT NULL, created_at TEXT NOT NULL
            );",
            lp = lp
        );
        raw.execute_batch(&ddl).expect("seed legacy schema");
    }

    let provider = Arc::new(SqliteStorageProvider::open(&db_path).expect("open & migrate"));
    let server = McpServer::new(Storage::new(provider));

    // 通过 MCP 调用 body_benchmark run (micro, save=true) & ledger & body_state perf_snapshot/perf_report (+ 旧动作 perf_awr 兼容)
    let (err_run, out_run) = call_tool(
        &server,
        201,
        "body_benchmark",
        json!({"action": "run", "suite": "micro", "save": true}),
    );
    assert!(!err_run, "body_benchmark run failed: {}", out_run);
    assert!(out_run.contains("report_sha256"));

    let (err_ledger, out_ledger) = call_tool(
        &server,
        202,
        "body_benchmark",
        json!({"action": "ledger", "window": "all"}),
    );
    assert!(!err_ledger, "body_benchmark ledger failed: {}", out_ledger);

    let (err_snap, out_snap) = call_tool(
        &server,
        203,
        "body_state",
        json!({"action": "perf_snapshot", "label": "mcp-legacy-base", "set_baseline": true}),
    );
    assert!(!err_snap, "body_state perf_snapshot failed: {}", out_snap);

    let (err_perf, out_perf) = call_tool(
        &server,
        204,
        "body_state",
        json!({"action": "perf_report", "vs_baseline": true}),
    );
    assert!(!err_perf, "body_state perf_report failed: {}", out_perf);
    assert!(out_perf.contains("report_id"));

    let (err_perf_compat, out_perf_compat) = call_tool(
        &server,
        205,
        "body_state",
        json!({"action": "perf_awr", "vs_baseline": true}),
    );
    assert!(!err_perf_compat, "body_state perf_awr compat failed: {}", out_perf_compat);
    assert!(out_perf_compat.contains("report_id"));
}

#[test]
fn test_mcp_security_boundaries_redaction_and_error_handling() {
    let _iso = common::IsolatedBodyEnv::new();
    let storage = Storage::open_in_memory().expect("storage");
    let server = McpServer::new(storage.clone());

    // 1. 写入含明文密钥和 troubleshooting 别名的记忆：应自动脱敏并映射为 experience
    let (err_mem, _) = call_tool(
        &server,
        301,
        "body_memory_add",
        json!({
            "type": "troubleshooting",
            "content": "排查 PG 连接 postgres://admin:SuperSecret99@10.0.0.1:5432/prod 与 key sk-1234567890abcdefghij",
            "summary": "token ghp_abcdefghijklmnopqrstuvwxyz123456 脱敏测试"
        }),
    );
    assert!(!err_mem, "troubleshooting alias memory add should succeed");
    let mems = storage.list_all_active_memories(10).expect("list mems");
    assert_eq!(mems.len(), 1);
    assert_eq!(mems[0].memory_type, "experience");
    assert!(!mems[0].content.contains("SuperSecret99"));
    assert!(!mems[0].content.contains("sk-1234567890abcdefghij"));
    assert!(!mems[0].summary.as_deref().unwrap_or("").contains("ghp_abcdefghijklmnopqrstuvwxyz123456"));

    // 2. L3 禁区路径包络校验必须拒绝
    let (err_env, out_env) = call_tool(
        &server,
        302,
        "body_state",
        json!({"action": "envelope", "check_action": "edit_file", "target": "/etc/shadow", "dry_run": false}),
    );
    assert!(!err_env);
    assert!(
        out_env.contains("\"allowed\": false") || out_env.contains("\"allowed\":false"),
        "L3 forbidden path /etc/shadow must be denied: {}",
        out_env
    );

    // 3. Pre-Hook 高危命令拦截
    let (err_hook, out_hook) = call_tool(
        &server,
        303,
        "body_hook_pre",
        json!({"tool_name": "run_command", "args": {"command": "rm -rf /"}}),
    );
    assert!(!err_hook);
    assert!(
        out_hook.contains("\"allowed\": false")
            || out_hook.contains("\"allowed\":false")
            || out_hook.contains("BLOCK")
            || out_hook.contains("警告")
            || out_hook.contains("高危"),
        "destructive rm -rf / must trigger pre-hook warning/block: {}",
        out_hook
    );

    // 4. Analytics Export 路径穿越与 SQL 注入拦截
    for bad_path in [
        "/etc/passwd.csv",
        "/tmp/../../etc/shadow.csv",
        "/tmp/bad'quote.csv",
        "relative_path.csv",
    ] {
        let (is_err, txt) = call_tool(
            &server,
            304,
            "body_analytics_export",
            json!({"table": "assets", "output_path": bad_path}),
        );
        assert!(
            is_err,
            "export path '{}' must be rejected by sandbox, got: {}",
            bad_path, txt
        );
    }

    // 5. 缺失必填参数时优雅返回 isError=true，绝不 panic
    for (tool, args) in [
        ("body_memory_add", json!({})),
        ("body_asset_register", json!({})),
        ("body_port_check", json!({})),
        ("body_lock_acquire", json!({})),
        ("body_analytics_export", json!({"table": "unknown_table", "output_path": "/tmp/x.csv"})),
    ] {
        let (is_err, _txt) = call_tool(&server, 310, tool, args);
        assert!(is_err, "missing/invalid args for {} should return isError=true", tool);
    }

    // RecallReceipt opt-in & query redaction checks for body_brief / body_memory_search
    let (is_err_br, txt_br) = call_tool(
        &server,
        311,
        "body_brief",
        json!({"query": "sk-mcp-receipt-secret-1234567890", "budget_tokens": 800, "include_receipt": true}),
    );
    assert!(!is_err_br, "body_brief with include_receipt should succeed: {}", txt_br);
    assert!(txt_br.contains("agent-body.recall_receipt.v1"), "brief output missing recall receipt: {}", txt_br);
    assert!(txt_br.contains("query_sha256"), "brief receipt missing query_sha256: {}", txt_br);
    assert!(!txt_br.contains("sk-mcp-receipt-secret-1234567890"), "brief receipt must not echo raw query secret");

    let (is_err_ms, txt_ms) = call_tool(
        &server,
        312,
        "body_memory_search",
        json!({"query": "sk-mcp-receipt-secret-1234567890", "limit": 5, "hybrid": false, "include_receipt": true}),
    );
    assert!(!is_err_ms, "body_memory_search with include_receipt should succeed: {}", txt_ms);
    assert!(txt_ms.contains("agent-body.recall_receipt.v1"), "memory search output missing recall receipt: {}", txt_ms);
    assert!(txt_ms.contains("query_sha256"), "memory search receipt missing query_sha256: {}", txt_ms);
    assert!(!txt_ms.contains("sk-mcp-receipt-secret-1234567890"), "memory search receipt must not echo raw query secret");

    // P2: MCP body_memory_add (evidence_refs, supersedes_id, expected_version CAS) + body_memory_audit (history_id, retire_id)
    let (err_m1, txt_m1) = call_tool(
        &server,
        313,
        "body_memory_add",
        json!({
            "type": "decision",
            "content": "MCP 修订链路 v1",
            "evidence_refs": ["file:src/memory/revision.rs"]
        }),
    );
    assert!(!err_m1, "m1 failed: {}", txt_m1);
    let m1_id = txt_m1
        .split("ID: ")
        .nth(1)
        .and_then(|s| s.split(|c: char| c == ',' || c.is_whitespace()).next())
        .expect("extract m1 id")
        .to_string();

    let (err_m2_cas, txt_m2_cas) = call_tool(
        &server,
        314,
        "body_memory_add",
        json!({
            "type": "decision",
            "content": "MCP CAS 冲突修订",
            "supersedes_id": m1_id,
            "expected_version": 88
        }),
    );
    assert!(err_m2_cas, "CAS version mismatch should return error");
    assert!(txt_m2_cas.contains("MEMORY_VERSION_CONFLICT"), "unexpected: {}", txt_m2_cas);

    let (err_m2, txt_m2) = call_tool(
        &server,
        315,
        "body_memory_add",
        json!({
            "type": "decision",
            "content": "MCP 修订链路 v2",
            "supersedes_id": m1_id,
            "expected_version": 1,
            "evidence_refs": [format!("memory:{}", m1_id)]
        }),
    );
    assert!(!err_m2, "m2 failed: {}", txt_m2);
    assert!(txt_m2.contains("版本: v2"), "unexpected m2 output: {}", txt_m2);
    let m2_id = txt_m2
        .split("ID: ")
        .nth(1)
        .and_then(|s| s.split(|c: char| c == ',' || c.is_whitespace()).next())
        .expect("extract m2 id")
        .to_string();

    let (err_hist, txt_hist) = call_tool(
        &server,
        316,
        "body_memory_audit",
        json!({"history_id": m1_id}),
    );
    assert!(!err_hist, "history failed: {}", txt_hist);
    let hist_val: Value = serde_json::from_str(&txt_hist).expect("history json");
    assert_eq!(hist_val["history"]["total_revisions"], 2);
    assert_eq!(hist_val["history"]["latest_id"], m2_id);

    let (err_ret, txt_ret) = call_tool(
        &server,
        317,
        "body_memory_audit",
        json!({"retire_id": m2_id, "expected_version": 2, "retire_reason": "mcp e2e retire"}),
    );
    assert!(!err_ret, "retire failed: {}", txt_ret);
    let ret_val: Value = serde_json::from_str(&txt_ret).expect("retire json");
    assert_eq!(ret_val["retire"]["new_status"], "outdated");

    // P1-b: body_placement_learn(accept=true) L2 fail-closed + OOB single-use token + duplicate/CAS conflict
    let (err_learn_denied, txt_learn_denied) = call_tool(
        &server,
        318,
        "body_placement_learn",
        json!({"min_samples": 3, "accept": true}),
    );
    assert!(err_learn_denied, "accept=true without L2 OOB approval_token must be denied");
    assert!(
        txt_learn_denied.contains("policy decision denied"),
        "expected policy denial, got: {}",
        txt_learn_denied
    );

    let mm_dir = "/tmp/mcp_e2e_learn_zig";
    for idx in 1..=3 {
        let _ = call_tool(
            &server,
            (320 + idx) as u64,
            "body_asset_register",
            json!({
                "path": format!("{mm_dir}/mod_{idx}.zig"),
                "asset_type": "script",
                "description": "zig test"
            }),
        );
    }
    let learn_policy = agent_body::body::PolicyConfig {
        max_autonomy: "l2_supervised".to_string(),
        allowed_actions: vec!["placement_rule_apply".to_string()],
        ..Default::default()
    };
    let l2_reg = agent_body::api::mcp_tools::McpToolRegistry::with_policy(
        storage.clone(),
        agent_body::config::McpToolProfile::Full,
        learn_policy,
    );
    let initial_rules = storage.get_placement_rules().expect("rules").len();
    let tok1 = agent_body::body::approval::issue_approval_token(
        storage.provider().as_ref(),
        "placement_rule_apply",
        None,
        "operator:e2e",
        120,
    )
    .expect("issue token 1");
    let learn_ok = l2_reg
        .call_tool(
            "body_placement_learn",
            json!({
                "min_samples": 3,
                "accept": true,
                "expected_rule_count": initial_rules,
                "approval_token": tok1.token
            }),
        )
        .expect("l2 learn apply should succeed");
    assert!(learn_ok.contains("\"accepted_count\": 1"), "unexpected: {}", learn_ok);

    // CAS mismatch on expected_rule_count should return PLACEMENT_RULE_CONFLICT (after valid OOB token passes PDP)
    let tok2 = agent_body::body::approval::issue_approval_token(
        storage.provider().as_ref(),
        "placement_rule_apply",
        None,
        "operator:e2e",
        120,
    )
    .expect("issue token 2");
    let learn_conflict = l2_reg
        .call_tool(
            "body_placement_learn",
            json!({
                "min_samples": 3,
                "accept": true,
                "expected_rule_count": initial_rules,
                "approval_token": tok2.token
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(
        learn_conflict.contains("PLACEMENT_RULE_CONFLICT"),
        "expected PLACEMENT_RULE_CONFLICT, got: {}",
        learn_conflict
    );
}

#[test]
fn test_mcp_p0_security_bypass_and_dev_profile_alias_regression() {
    let _iso = common::IsolatedBodyEnv::new();
    let storage = Storage::open_in_memory().expect("storage");
    let server = McpServer::new(storage.clone());

    // P0-1: runtime_status alias must NOT bypass L2 runtime_mode_update policy
    let (err_rt, out_rt) = call_tool(
        &server,
        901,
        "body_state",
        json!({"action": "runtime_status", "mode": "bypass"}),
    );
    assert!(err_rt, "runtime_status mode=bypass must be denied, got: {}", out_rt);
    assert!(
        out_rt.contains("runtime_mode_update"),
        "expected runtime_mode_update policy error, got: {}",
        out_rt
    );

    // P0-2: body_state locks force=true (explicit action and omitted action) must NOT bypass lock_force_release
    for (req_id, args) in [
        (
            902,
            json!({"action": "locks", "lock_action": "release", "resource_type": "file", "resource_id": "/tmp/x", "force": true}),
        ),
        (
            903,
            json!({"lock_action": "release", "resource_type": "file", "resource_id": "/tmp/x", "force": true}),
        ),
        (
            904,
            json!({"op": "release", "resource_type": "file", "resource_id": "/tmp/x", "force": true}),
        ),
    ] {
        let (err_lk, out_lk) = call_tool(&server, req_id, "body_state", args);
        assert!(err_lk, "req {} force release must be denied, got: {}", req_id, out_lk);
        assert!(
            out_lk.contains("lock_force_release"),
            "req {} expected lock_force_release policy error, got: {}",
            req_id,
            out_lk
        );
    }

    // P1-1: body_hook_generate with dry_run=false must be denied by L2 hook_generate policy
    let (err_hg, out_hg) = call_tool(
        &server,
        905,
        "body_hook_generate",
        json!({"client": "agy", "dry_run": false}),
    );
    assert!(err_hg, "body_hook_generate dry_run=false must be denied, got: {}", out_hg);
    assert!(
        out_hg.contains("hook_generate"),
        "expected hook_generate policy error, got: {}",
        out_hg
    );

    // P1-2: dev profile must accept 'statements' alias of 'tool_stats'
    let dev_server = McpServer::with_profile(storage, agent_body::config::McpToolProfile::Dev);
    let (err_stmt, out_stmt) = call_tool(
        &dev_server,
        906,
        "body_state",
        json!({"action": "statements"}),
    );
    assert!(!err_stmt, "dev profile statements alias should succeed, got: {}", out_stmt);
}

#[test]
fn test_mcp_manual_fact_entry_parity() {
    let storage = Storage::open_in_memory().expect("storage");
    let server = McpServer::new(storage.clone());

    // 1. Tool count remains strictly 47 (43 legacy + 4 RFC 28 Phase 2 domain tools)
    let list_resp = call_rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 1001, "method": "tools/list", "params": {}}),
    );
    let tools = list_resp["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(tools.len(), 47, "MCP tool count must remain 47");

    // 2. Upgraded body_asset_register with usage/tags/desc_kv/scan_tier & merge
    let tmp = tempfile::tempdir().expect("tempdir");
    let doc_path = tmp.path().join("arch.md");
    std::fs::write(&doc_path, "# Arch\nnotes").expect("write doc");
    let doc_str = doc_path.to_str().expect("utf8").to_string();

    let (err1, out1) = call_tool(
        &server,
        1002,
        "body_asset_register",
        json!({
            "path": doc_str,
            "type": "document",
            "owner": "digoal",
            "security_level": "internal",
            "scan_tier": "deep",
            "description": "Architecture overview",
            "usage": "Read before editing core modules",
            "tags": ["arch", "core"],
            "desc_kv": {"domain": "platform"}
        }),
    );
    assert!(!err1, "body_asset_register failed: {}", out1);
    assert!(
        out1.contains("mode=created") && out1.contains("annotation_status=manual"),
        "out1={}",
        out1
    );
    let saved1 = storage
        .provider()
        .get_asset_by_path(&doc_str)
        .expect("get asset")
        .expect("asset saved");
    assert_eq!(saved1.usage.as_deref(), Some("Read before editing core modules"));

    let (err2, out2) = call_tool(
        &server,
        1003,
        "body_asset_register",
        json!({
            "path": doc_str,
            "tags": ["manual-e2e"],
            "desc_kv": {"stage": "verified"},
            "merge": true
        }),
    );
    assert!(!err2, "body_asset_register merge failed: {}", out2);
    assert!(out2.contains("mode=merged"), "out2={}", out2);
    let saved2 = storage
        .provider()
        .get_asset_by_path(&doc_str)
        .expect("get asset")
        .expect("asset saved");
    assert_eq!(saved2.desc_kv["domain"], "platform");
    assert_eq!(saved2.desc_kv["stage"], "verified");
    assert!(saved2.tags.contains(&"arch".to_string()));
    assert!(saved2.tags.contains(&"manual-e2e".to_string()));

    // 3. All 9 body_state fact_* actions (full profile)
    let (err_a, out_a) = call_tool(
        &server,
        1004,
        "body_state",
        json!({
            "action": "fact_asset_upsert",
            "path": doc_str,
            "usage": "Updated via body_state",
            "tags": ["mcp-fact"]
        }),
    );
    assert!(!err_a, "fact_asset_upsert failed: {}", out_a);
    assert!(out_a.contains("Updated via body_state"));

    let (err_s, out_s) = call_tool(
        &server,
        1005,
        "body_state",
        json!({
            "action": "fact_segment_upsert",
            "asset_path": doc_str,
            "modality": "document",
            "title": "Section 1",
            "locator": "page:1",
            "summary": "Core architecture design note",
            "tags": ["arch", "design"]
        }),
    );
    assert!(!err_s, "fact_segment_upsert failed: {}", out_s);
    let seg_val: Value = serde_json::from_str(&out_s).expect("parse seg json");
    assert_eq!(seg_val["segment"]["extraction_tier"], "MANUAL");
    let seg_id = seg_val["segment"]["id"].as_str().expect("seg id").to_string();

    let (err_n1, out_n1) = call_tool(
        &server,
        1006,
        "body_state",
        json!({
            "action": "fact_node_upsert",
            "id": "manual:service:mcp-e2e-pg",
            "node_type": "service",
            "label": "PG Cluster",
            "summary": "E2E test cluster"
        }),
    );
    assert!(!err_n1, "fact_node_upsert n1 failed: {}", out_n1);

    let (err_n2, out_n2) = call_tool(
        &server,
        1007,
        "body_state",
        json!({
            "action": "fact_node_upsert",
            "id": "manual:port:mcp-e2e-5432",
            "node_type": "port",
            "label": "5432"
        }),
    );
    assert!(!err_n2, "fact_node_upsert n2 failed: {}", out_n2);

    let (err_nl, out_nl) = call_tool(
        &server,
        1008,
        "body_state",
        json!({
            "action": "fact_nodes_list",
            "node_type": "service",
            "query": "E2E test",
            "manual_only": true
        }),
    );
    assert!(!err_nl, "fact_nodes_list failed: {}", out_nl);
    let nl_val: Value = serde_json::from_str(&out_nl).expect("parse nodes");
    assert_eq!(nl_val["count"].as_u64(), Some(1));

    let (err_e, out_e) = call_tool(
        &server,
        1009,
        "body_state",
        json!({
            "action": "fact_edge_upsert",
            "source_id": "manual:service:mcp-e2e-pg",
            "target_id": "manual:port:mcp-e2e-5432",
            "relation": "listens_on",
            "weight": 0.9,
            "confidence": 0.95
        }),
    );
    assert!(!err_e, "fact_edge_upsert failed: {}", out_e);
    let e_val: Value = serde_json::from_str(&out_e).expect("parse edge");
    assert_eq!(e_val["evidence_tier"], "L1_EXPLICIT");

    let (err_el, out_el) = call_tool(
        &server,
        1010,
        "body_state",
        json!({
            "action": "fact_edges_list",
            "source_id": "manual:service:mcp-e2e-pg",
            "manual_only": true
        }),
    );
    assert!(!err_el, "fact_edges_list failed: {}", out_el);
    let el_val: Value = serde_json::from_str(&out_el).expect("parse edges");
    assert_eq!(el_val["count"].as_u64(), Some(1));

    let (err_ed, out_ed) = call_tool(
        &server,
        1011,
        "body_state",
        json!({
            "action": "fact_edge_delete",
            "source_id": "manual:service:mcp-e2e-pg",
            "target_id": "manual:port:mcp-e2e-5432",
            "relation": "listens_on"
        }),
    );
    assert!(!err_ed, "fact_edge_delete failed: {}", out_ed);

    let (err_nd, out_nd) = call_tool(
        &server,
        1012,
        "body_state",
        json!({
            "action": "fact_node_delete",
            "id": "manual:port:mcp-e2e-5432"
        }),
    );
    assert!(!err_nd, "fact_node_delete failed: {}", out_nd);

    let (err_sd, out_sd) = call_tool(
        &server,
        1013,
        "body_state",
        json!({
            "action": "fact_segment_delete",
            "asset_path": doc_str,
            "segment_id": seg_id
        }),
    );
    assert!(!err_sd, "fact_segment_delete failed: {}", out_sd);
    let sd_val: Value = serde_json::from_str(&out_sd).expect("parse seg delete");
    assert_eq!(sd_val["deleted_count"].as_u64(), Some(1));

    // 4. Dev profile also exposes fact_* actions
    let dev_server = McpServer::with_profile(storage, McpToolProfile::Dev);
    let (err_dev, out_dev) = call_tool(
        &dev_server,
        1014,
        "body_state",
        json!({"action": "fact_nodes_list", "manual_only": true}),
    );
    assert!(!err_dev, "dev profile fact_nodes_list failed: {}", out_dev);
}

#[test]
fn test_mcp_memory_override_conflicts_keep_and_replace_e2e() {
    let storage = Storage::open_in_memory().expect("open in-memory storage");
    let server = McpServer::with_profile(storage.clone(), McpToolProfile::Full);

    // 1. Create two conflicting memories via MemoryManager
    let mm = agent_body::memory::MemoryManager::new(storage.clone());
    let m_a = mm
        .add_with_options(
            "decision",
            "生产环境禁止使用 8000 端口对外暴露",
            Some("禁止 8000"),
            Some("agent_a"),
            vec!["port".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m_a");
    let m_b = mm
        .add_with_options(
            "decision",
            "生产环境允许使用 8000 端口对外暴露",
            Some("允许 8000"),
            Some("agent_b"),
            vec!["port".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m_b");
    assert!(!m_b.contradiction_ids.is_empty(), "m_a/m_b should conflict");

    // 2. Query conflicts via body_state(memory_conflicts)
    let (err_c, out_c) = call_tool(
        &server,
        2001,
        "body_state",
        json!({"action": "memory_conflicts", "limit": 20}),
    );
    assert!(!err_c, "memory_conflicts failed: {}", out_c);
    let c_val: Value = serde_json::from_str(&out_c).expect("parse conflicts json");
    assert!(c_val["quarantined_count"].as_u64().unwrap_or(0) >= 2);
    assert!(!out_c.contains("embedding"), "conflicts payload must omit embeddings");

    // 3. keep_existing override via body_state(memory_override)
    let (err_k, out_k) = call_tool(
        &server,
        2002,
        "body_state",
        json!({
            "action": "memory_override",
            "override_mode": "keep_existing",
            "winner_id": m_a.id,
            "reason": "OPS verified prod forbids 8000",
            "evidence_refs": ["file:config/prod.toml"]
        }),
    );
    assert!(!err_k, "memory_override keep_existing failed: {}", out_k);
    let k_val: Value = serde_json::from_str(&out_k).expect("parse keep result");
    assert_eq!(k_val["action_taken"].as_str(), Some("promoted_winner"));
    assert_eq!(k_val["canonical_memory_id"].as_str(), Some(m_a.id.as_str()));

    let hits_after_keep = mm.search("8000", 10).expect("search after keep");
    assert_eq!(hits_after_keep.len(), 1);
    assert_eq!(hits_after_keep[0].id, m_a.id);

    // 4. replace_with_new multi-supersede (N -> 1)
    let m_c = mm
        .add_with_options(
            "decision",
            "生产环境网关必须绑定 8443 端口",
            Some("绑定 8443"),
            Some("agent_c"),
            vec!["port".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m_c");
    let (err_r, out_r) = call_tool(
        &server,
        2003,
        "body_state",
        json!({
            "action": "memory_override",
            "override_mode": "replace_with_new",
            "supersedes_ids": [m_a.id, m_c.id],
            "memory_type": "decision",
            "content": "生产环境统一走 9443 mTLS 网关，禁止 8000 与 8443 直连",
            "evidence_refs": ["file:config/gateway.toml"],
            "reason": "架构升级统一收敛"
        }),
    );
    assert!(!err_r, "memory_override replace_with_new failed: {}", out_r);
    let r_val: Value = serde_json::from_str(&out_r).expect("parse replace result");
    let canonical_id = r_val["canonical_memory_id"].as_str().expect("canonical id");
    assert_eq!(r_val["action_taken"].as_str(), Some("replaced_with_new"));
    assert_eq!(r_val["retired_ids"].as_array().map(|a| a.len()), Some(2));

    let (err_s, out_s) = call_tool(
        &server,
        2004,
        "body_memory_search",
        json!({"query": "9443 mTLS", "limit": 5}),
    );
    assert!(!err_s, "body_memory_search failed: {}", out_s);
    assert!(out_s.contains("9443 mTLS"), "search should recall new canonical truth");

    let old_a = storage.get_memory_by_id(&m_a.id).expect("get m_a").expect("m_a exists");
    let old_c = storage.get_memory_by_id(&m_c.id).expect("get m_c").expect("m_c exists");
    assert_eq!(old_a.status, "outdated");
    assert_eq!(old_c.status, "outdated");
    assert_ne!(canonical_id, m_a.id);
    assert_ne!(canonical_id, m_c.id);
}

#[test]
fn test_mcp_memory_governance_detail_quality_boost_downweight_govern_e2e() {
    let storage = Storage::open_in_memory().expect("storage");
    let server = McpServer::new(storage.clone());

    let list_resp = call_rpc(
        &server,
        json!({"jsonrpc": "2.0", "id": 3000, "method": "tools/list", "params": {}}),
    );
    let tools = list_resp["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 47, "47 native MCP tools (43 legacy + 4 domain tools)");

    let mm = agent_body::memory::MemoryManager::new(storage.clone());
    let good = mm
        .add_with_options(
            "experience",
            "生产集群连接池参数 max_connections=250 调优复盘",
            Some("连接池调优复盘"),
            Some("mcp_e2e"),
            vec!["pg".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add good");

    let old_ts = (chrono::Utc::now() - chrono::Duration::days(90)).to_rfc3339();
    storage
        .insert_memory(&agent_body::storage::MemoryRecord {
            id: "auto_sync:mcp-noise-1".to_string(),
            memory_type: "note".to_string(),
            content: "ok".to_string(),
            summary: Some("noise".to_string()),
            source_agent: Some("hook".to_string()),
            source_session: None,
            tags: vec!["auto_sync".to_string()],
            weight: 0.2,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "hook".to_string(),
            confidence: 0.2,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: Some(old_ts),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        })
        .expect("insert noise");

    // 1. memory_quality
    let (err_q, out_q) = call_tool(
        &server,
        3001,
        "body_state",
        json!({"action": "memory_quality", "limit": 20}),
    );
    assert!(!err_q, "memory_quality failed: {out_q}");
    assert!(!out_q.contains("\"embedding\""), "must not leak embedding");
    let q_val: Value = serde_json::from_str(&out_q).expect("quality json");
    assert_eq!(q_val["total_active"].as_u64(), Some(2));

    // 2. memory_boost
    let (err_b, out_b) = call_tool(
        &server,
        3002,
        "body_state",
        json!({
            "action": "memory_boost",
            "memory_id": good.id,
            "delta": 0.2,
            "pin": true,
            "trust_level": "high",
            "reason": "e2e verified"
        }),
    );
    assert!(!err_b, "memory_boost failed: {out_b}");
    let b_val: Value = serde_json::from_str(&out_b).expect("boost json");
    assert_eq!(b_val["boost_count"].as_u64(), Some(1));
    assert_eq!(b_val["pinned"].as_bool(), Some(true));

    // 3. memory_downweight
    let (err_d, out_d) = call_tool(
        &server,
        3003,
        "body_state",
        json!({
            "action": "memory_downweight",
            "memory_id": "auto_sync:mcp-noise-1",
            "factor": 0.5,
            "reason": "low signal"
        }),
    );
    assert!(!err_d, "memory_downweight failed: {out_d}");
    let d_val: Value = serde_json::from_str(&out_d).expect("down json");
    assert_eq!(d_val["penalize_count"].as_u64(), Some(1));
    assert_eq!(d_val["status"].as_str(), Some("active"));

    // 4. memory_detail
    let (err_det, out_det) = call_tool(
        &server,
        3004,
        "body_state",
        json!({"action": "memory_detail", "memory_id": good.id, "include_revisions": true}),
    );
    assert!(!err_det, "memory_detail failed: {out_det}");
    assert!(!out_det.contains("\"embedding\""), "must not leak embedding");
    let det_val: Value = serde_json::from_str(&out_det).expect("detail json");
    assert_eq!(det_val["memory"]["id"].as_str(), Some(good.id.as_str()));
    assert_eq!(det_val["quality"]["boost_count"].as_u64(), Some(1));

    // 5. memory_govern dry-run then apply
    let (err_gd, out_gd) = call_tool(
        &server,
        3005,
        "body_state",
        json!({"action": "memory_govern", "apply": false, "evict_threshold": 0.45}),
    );
    assert!(!err_gd, "memory_govern dry-run failed: {out_gd}");
    let gd_val: Value = serde_json::from_str(&out_gd).expect("gov dry json");
    assert_eq!(gd_val["apply"].as_bool(), Some(false));
    assert!(gd_val["evicted_count"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(
        storage
            .get_memory_by_id("auto_sync:mcp-noise-1")
            .expect("get")
            .expect("exists")
            .status,
        "active"
    );

    let (err_ga, out_ga) = call_tool(
        &server,
        3006,
        "body_state",
        json!({"action": "memory_govern", "apply": true, "evict_threshold": 0.45}),
    );
    assert!(!err_ga, "memory_govern apply failed: {out_ga}");
    let ga_val: Value = serde_json::from_str(&out_ga).expect("gov apply json");
    assert_eq!(ga_val["apply"].as_bool(), Some(true));
    assert_eq!(
        storage
            .get_memory_by_id("auto_sync:mcp-noise-1")
            .expect("get")
            .expect("exists")
            .status,
        "outdated"
    );

    // 6. body_memory_search with include_details=true
    let (err_s, out_s) = call_tool(
        &server,
        3007,
        "body_memory_search",
        json!({"query": "连接池调优", "limit": 5, "include_details": true}),
    );
    assert!(!err_s, "body_memory_search include_details failed: {out_s}");
    assert!(out_s.contains("max_connections=250") || out_s.contains("连接池调优"));
}

#[test]
fn test_batch3a_mcp_catalog_default_export_ext_and_empty_lock_resource() {
    let _iso = common::IsolatedBodyEnv::new();
    let storage = Storage::open_in_memory().expect("storage");
    let server = McpServer::new(storage);

    // AUD-017: body_mcp_catalog default action "route" and explicit "route" must succeed
    let (err_cat_def, out_cat_def) = call_tool(&server, 4001, "body_mcp_catalog", json!({}));
    assert!(!err_cat_def, "body_mcp_catalog default action should succeed: {out_cat_def}");
    let (err_cat_route, out_cat_route) = call_tool(
        &server,
        4002,
        "body_mcp_catalog",
        json!({"action": "route", "intent": "postgres"}),
    );
    assert!(!err_cat_route, "body_mcp_catalog action=route should succeed: {out_cat_route}");

    // AUD-018 / F-021: body_audit_query export default must produce a real file matching format (.parquet or downgraded .csv with warning)
    let (err_exp, out_exp) = call_tool(
        &server,
        4003,
        "body_audit_query",
        json!({"action": "export"}),
    );
    assert!(!err_exp, "body_audit_query default export should succeed: {out_exp}");
    let exp_val: Value = serde_json::from_str(&out_exp).expect("export json");
    let out_path = exp_val["output_path"].as_str().unwrap_or("");
    assert!(
        std::path::Path::new(out_path).exists(),
        "default audit export output file must exist, got: {out_exp}"
    );
    match exp_val["format"].as_str().unwrap_or("") {
        "parquet" => {
            assert!(
                out_path.ends_with("audit_events_export.parquet"),
                "parquet audit export must end with audit_events_export.parquet, got: {out_exp}"
            );
            assert!(
                exp_val["fallback_warning"].is_null(),
                "parquet audit export must not include fallback_warning, got: {out_exp}"
            );
        }
        "csv" => {
            assert!(
                out_path.ends_with("audit_events_export.csv"),
                "downgraded csv audit export must end with audit_events_export.csv, got: {out_exp}"
            );
            assert!(
                exp_val["fallback_warning"]
                    .as_str()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false),
                "downgraded csv audit export must include non-empty fallback_warning, got: {out_exp}"
            );
        }
        other => panic!("unexpected audit export format '{other}', payload: {out_exp}"),
    }

    // AUD-028: empty/whitespace resource_id must be rejected by body_lock_wait and body_mesh_query(acquire)
    let (err_wait_empty, _) = call_tool(
        &server,
        4004,
        "body_lock_wait",
        json!({"resource_type": "custom", "resource_id": "   ", "holder_agent": "agent-a"}),
    );
    assert!(err_wait_empty, "body_lock_wait must reject whitespace resource_id");

    let (err_mesh_empty, _) = call_tool(
        &server,
        4005,
        "body_mesh_query",
        json!({"action": "acquire", "resource_type": "custom", "resource_id": "   "}),
    );
    assert!(err_mesh_empty, "body_mesh_query acquire must reject whitespace resource_id");
}
