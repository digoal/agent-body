//! Wave 3 回归测试：覆盖 `F-020` ~ `F-027`
//! - `F-020`: `body_memory_add` PG 专属字段不得静默丢弃（CAS/tenant Fail-Closed，软字段显式告警）
//! - `F-021`: `body_analytics_export` Schema 10 表枚举对齐 & `ExportSummary` format/fallback_warning
//! - `F-022`: `body_hook_generate` Schema 指向 `.claude/settings.local.json`
//! - `F-023`: `ops` profile 默认 `defer_loading: true`；`GatewayProfile::Full` 默认 43 原生工具
//! - `F-024`: Codex/Hermes 字符串化 JSON `args` 正常解析，畸形非对象 `args` Fail-Closed 拦截
//! - `F-025`: `ReadLedger` 缺省 `EndLine` 首读按 800 行 / 46KB 封顶，不误拦续读
//! - `F-027`: `TrajectoryGuardMiddleware` 不采信未声明 `tool_supports_dry_run` 的 `dry_run` 声明

use std::fs;
use std::sync::Arc;

use agent_body::api::mcp_tools::McpToolRegistry;
use agent_body::config::{Config, McpToolProfile};
use agent_body::hooks::bridge::handle_bridge_with_storage_for_client;
use agent_body::hooks::bridge_clients::{normalize_incoming_payload, BridgeClient};
use agent_body::hooks::middleware::TrajectoryGuardMiddleware;
use agent_body::hooks::{ReadLedgerDecision, ReadLedgerRequest, ReadLedgerStore, TokenGuardPolicy};
use agent_body::storage::{AnalyticsProvider, DuckDbAnalyticsEngine, SqliteStorageProvider, Storage};
use agent_body::body::trajectory_guard::TrajectoryGuard;
use agent_body::body::AgentIdentity;
use agent_body::hooks::bus::{
    BusContext, BusInvocation, BusPrimitive, ClientCapabilityProfile, MiddlewareOutcome,
    ReflexMiddleware,
};
use serde_json::{json, Value};
use tempfile::TempDir;

#[test]
fn f020_body_memory_add_fails_closed_for_cas_and_tenant_and_warns_for_soft_pg_fields() {
    let storage = Storage::open_in_memory().expect("open sqlite");
    let registry = McpToolRegistry::with_profile(storage, McpToolProfile::Full);

    // 1. expected_epoch 在无 PG 后端时必须 Fail-Closed 拒绝
    let err_epoch = registry
        .call_tool(
            "body_memory_add",
            json!({
                "content": "cas test",
                "fact_key": "k:epoch",
                "expected_epoch": 1
            }),
        )
        .expect_err("expected_epoch must fail closed without PG");
    assert!(
        err_epoch.to_string().contains("expected_epoch"),
        "unexpected err: {}",
        err_epoch
    );

    // 2. tenant_scope 在无 PG 后端时必须 Fail-Closed 拒绝
    let err_tenant = registry
        .call_tool(
            "body_memory_add",
            json!({
                "content": "tenant isolation test",
                "tenant_scope": "acme"
            }),
        )
        .expect_err("tenant_scope must fail closed without PG");
    assert!(
        err_tenant.to_string().contains("tenant_scope"),
        "unexpected err: {}",
        err_tenant
    );

    // 3. 仅传 fact_key / evidence_tier 在默认 sqlite 下兼容回退但显式标注 degraded_fields
    let ok_warn = registry
        .call_tool(
            "body_memory_add",
            json!({
                "content": "soft pg field fallback test",
                "fact_key": "k:soft",
                "evidence_tier": "L1_EXPLICIT"
            }),
        )
        .expect("soft fields should warn and succeed on sqlite");
    assert!(ok_warn.contains("degraded_fields="), "missing warning: {ok_warn}");
    assert!(ok_warn.contains("fact_key"), "missing fact_key in warning: {ok_warn}");
    assert!(
        ok_warn.contains("evidence_tier"),
        "missing evidence_tier in warning: {ok_warn}"
    );
}

#[test]
fn f021_f022_f023_mcp_schema_export_and_ops_defer_loading() {
    let provider = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
    let storage = Storage::new(provider.clone());
    let full_reg = McpToolRegistry::with_profile(storage.clone(), McpToolProfile::Full);
    let tools = full_reg.list_tools();

    // F-021: body_analytics_export 10 表枚举 + required=["table"]
    let export_schema = tools
        .iter()
        .find(|t| t["name"] == "body_analytics_export")
        .expect("body_analytics_export schema");
    let enum_tables = export_schema["inputSchema"]["properties"]["table"]["enum"]
        .as_array()
        .expect("table enum");
    assert_eq!(enum_tables.len(), 10);
    for tbl in ["audit_events", "effectiveness_ledger", "body_checkpoints"] {
        assert!(
            enum_tables.iter().any(|v| v.as_str() == Some(tbl)),
            "missing table {tbl}"
        );
    }
    assert_eq!(
        export_schema["inputSchema"]["required"],
        json!(["table"])
    );

    // ExportSummary 包含 format 字段
    let tmp = TempDir::new().expect("tempdir");
    let csv_path = tmp.path().join("out.csv");
    let engine = DuckDbAnalyticsEngine::from_synced_storage(provider).expect("duckdb");
    let summary = engine
        .export_to_parquet("assets", csv_path.to_str().expect("utf8"))
        .expect("export csv");
    assert_eq!(summary.format, "csv");
    assert!(summary.fallback_warning.is_none());

    // F-022: body_hook_generate 描述对齐 .claude/settings.local.json
    let hook_gen_schema = tools
        .iter()
        .find(|t| t["name"] == "body_hook_generate")
        .expect("body_hook_generate schema");
    let desc = hook_gen_schema["description"].as_str().unwrap_or("");
    assert!(desc.contains(".claude/settings.local.json"));

    // F-023: ops profile (23 tools) 默认标注 14 个 defer_loading=true 工具（9 个非 body_state 的 core 工具常驻）
    let ops_reg = McpToolRegistry::with_profile(storage, McpToolProfile::Ops);
    let ops_tools = ops_reg.list_tools_with_options(None);
    assert_eq!(ops_tools.len(), 23);
    assert_eq!(
        ops_tools
            .iter()
            .filter(|t| t.get("defer_loading") == Some(&Value::Bool(true)))
            .count(),
        14
    );
}

#[test]
fn f024_codex_hermes_stringified_and_malformed_args_fail_closed() {
    // 1. 合法字符串化 JSON toolCall.args 必须正常解析保留
    let raw_valid = json!({
        "session_id": "s-1",
        "toolCall": {
            "name": "Bash",
            "args": "{\"command\":\"rm -rf /\"}"
        }
    });
    let norm_valid = normalize_incoming_payload(BridgeClient::Codex, "pre_tool", &raw_valid);
    assert_eq!(norm_valid["toolCall"]["name"], "run_command");
    assert_eq!(norm_valid["toolCall"]["args"]["command"], "rm -rf /");

    // 2. 畸形字符串化 args 不得被吞成 {}，在 pre_tool 中必须 Fail-Closed deny
    let raw_bad = json!({
        "session_id": "s-2",
        "toolCall": {
            "name": "Bash",
            "args": "{invalid-json"
        }
    });
    let norm_bad = normalize_incoming_payload(BridgeClient::Hermes, "pre_tool", &raw_bad);
    assert!(
        norm_bad["toolCall"]["args"].is_string(),
        "malformed stringified args must be preserved, got: {}",
        norm_bad
    );

    let storage = Storage::open_in_memory().expect("sqlite");
    let cfg = Config::default();
    let resp = handle_bridge_with_storage_for_client(
        "pre_tool",
        BridgeClient::Hermes,
        &raw_bad.to_string(),
        &cfg,
        &storage,
    )
    .expect("bridge eval");
    let resp_str = resp.to_string();
    assert!(
        resp_str.contains("deny") || resp_str.contains("block") || resp_str.contains("fail-closed"),
        "expected fail-closed deny for malformed args, got: {resp_str}"
    );
}

#[test]
fn f025_read_ledger_caps_implicit_end_line_and_allows_continuation() {
    let tmp = TempDir::new().expect("tempdir");
    let store = ReadLedgerStore::with_dir(tmp.path().join("ledger"));
    let policy = TokenGuardPolicy::default();

    // 构造 1200 行短文本文件，验证 800 行上限
    let file_lines = tmp.path().join("big_lines.rs");
    let mut text = String::new();
    for i in 1..=1200 {
        text.push_str(&format!("// line {i}\n"));
    }
    fs::write(&file_lines, text).expect("write big_lines");

    let req_first = json!({ "Path": file_lines });
    let d1 = store.evaluate_pre_read(&ReadLedgerRequest {
        conversation_id: "conv-f025-lines",
        agent_id: None,
        transcript_path: None,
        cwd: None,
        step_idx: 1,
        args: &req_first,
        upstream_overwrite: None,
        policy: &policy,
    });
    assert!(matches!(d1, ReadLedgerDecision::AllowRecord { .. }));

    // 续读 801..=1200 必须放行（绝不能因为缺省 EndLine 把整份 1200 行都标记为已读）
    let req_next = json!({ "Path": file_lines, "StartLine": 801, "EndLine": 1200 });
    let d2 = store.evaluate_pre_read(&ReadLedgerRequest {
        conversation_id: "conv-f025-lines",
        agent_id: None,
        transcript_path: None,
        cwd: None,
        step_idx: 2,
        args: &req_next,
        upstream_overwrite: None,
        policy: &policy,
    });
    assert!(
        matches!(d2, ReadLedgerDecision::AllowRecord { .. }),
        "expected continuation read 801..=1200 to be allowed, got: {d2:?}"
    );
}

#[test]
fn f027_trajectory_does_not_trust_spoofed_dry_run_without_tool_metadata() {
    let mw = TrajectoryGuardMiddleware::new(TrajectoryGuard::new(8));
    let dry_inv = BusInvocation::new(
        "trace-f027-dry".to_string(),
        "mcp_gateway:ops:file_delete".to_string(),
        AgentIdentity::anonymous(),
        ClientCapabilityProfile::default(),
        BusPrimitive::Guard,
        "ops__file_delete".to_string(),
        json!({
            "upstream": "ops",
            "tool": "file_delete",
            "arguments": { "dry_run": true, "path": "/tmp/demo" }
        }),
    );
    let exec_inv = BusInvocation::new(
        "trace-f027-exec".to_string(),
        "mcp_gateway:ops:file_delete".to_string(),
        AgentIdentity::anonymous(),
        ClientCapabilityProfile::default(),
        BusPrimitive::Guard,
        "ops__file_delete".to_string(),
        json!({
            "upstream": "ops",
            "tool": "file_delete",
            "arguments": { "path": "/tmp/demo" }
        }),
    );

    // 1. 工具未声明支持 dry_run 时（即使参数 dry_run=true），不得记为 gateway.tool_dry_run，后续破坏性操作仍应被阻断
    mw.record_outcome_with_dry_run_support(&dry_inv, false, false);
    let mut ctx_blocked = BusContext::new("mcp.tool.call");
    assert!(
        matches!(
            mw.handle(&mut ctx_blocked, &exec_inv),
            MiddlewareOutcome::ShortCircuit(_)
        ),
        "expected destructive exec_inv to be blocked when prior dry_run was spoofed without tool metadata"
    );

    // 2. 工具显式声明支持 dry_run 且参数为 true 时，记为 gateway.tool_dry_run，后续破坏性操作应放行
    mw.record_outcome_with_dry_run_support(&dry_inv, false, true);
    let mut ctx_allowed = BusContext::new("mcp.tool.call");
    assert!(
        matches!(
            mw.handle(&mut ctx_allowed, &exec_inv),
            MiddlewareOutcome::Continue
        ),
        "expected destructive exec_inv to be allowed after metadata-backed dry_run"
    );
}

#[test]
fn sqlite_fact_key_supersedes_config_update_without_contradiction_quarantine() {
    let storage = Storage::open_in_memory().expect("open sqlite");
    let registry = McpToolRegistry::with_profile(storage.clone(), McpToolProfile::Full);

    let r1 = registry
        .call_tool(
            "body_memory_add",
            json!({
                "type": "fact",
                "fact_key": "db.primary.port",
                "content": "PostgreSQL 主库端口为 5432"
            }),
        )
        .expect("insert v1");
    assert!(r1.contains("版本: v1"), "unexpected v1 output: {r1}");

    let r2 = registry
        .call_tool(
            "body_memory_add",
            json!({
                "type": "fact",
                "fact_key": "db.primary.port",
                "content": "PostgreSQL 主库端口为 6432"
            }),
        )
        .expect("insert v2");
    assert!(
        r2.contains("版本: v2 (supersedes="),
        "expected v2 superseding v1, got: {r2}"
    );
    assert!(
        !r2.contains("quarantined"),
        "fact_key update must not trigger contradiction quarantine: {r2}"
    );

    let search = registry
        .call_tool(
            "body_memory_search",
            json!({ "query": "PostgreSQL 主库端口 6432", "hybrid": true }),
        )
        .expect("search 6432");
    assert!(
        search.contains("6432"),
        "expected search to recall updated port 6432, got: {search}"
    );

    let active = storage.list_all_active_memories(20).expect("list active");
    assert!(active.iter().any(|m| m.content.contains("6432")));
    assert!(
        !active.iter().any(|m| m.content.contains("5432")),
        "old port 5432 must be marked outdated and excluded from active memories"
    );
}
