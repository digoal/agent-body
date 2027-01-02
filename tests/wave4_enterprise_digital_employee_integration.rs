//! Wave 4 企业级数字员工集成测试：
//! 1. `FEATURE_CATALOG` 契约完整性与 #15~#18 确定性评估
//! 2. Wave 3 校准回归（`undo_checkpoint` dry_run 剔除/`deleted_new_file`、`read_ledger`、`handoff_verify`、`preflight_edit`、`session_taint`、`budget_guard`）
//! 3. `idempotency_guard`（写操作去重阻断、失败重试放行、只读豁免、`list_recent_records`）
//! 4. `approval_binding`（载荷/代理绑定校验 fail-closed、未绑定兼容）
//! 5. `work_receipt`（生成、哈希链、离线验真、篡改检测、列表）
//! 6. `failure_taxonomy`（9 类确定性归类 + `failure_taxonomy_summary` 进入记分卡报告）
//! 7. `core` MCP profile 100% 冻结（10 工具 / 7 `body_state` actions / schema < 4 KiB）
//! 8. 1:1:1 多面一致性（MCP DEV/ALL 新动作 + Web 只读路由 + CLI 帮助面）

use std::time::Instant;

use agent_body::api::mcp::McpServer;
use agent_body::api::mcp_schemas::{
    body_state_action_allowed_in_profile, tool_schemas_for_profile, ALL_BODY_STATE_ACTIONS,
    CORE_BODY_STATE_ACTIONS, CORE_TOOL_NAMES, DEV_BODY_STATE_ACTIONS,
};
use agent_body::body::approval::{
    canonical_payload_sha256, consume_approval_token, consume_approval_token_bound,
    issue_approval_token, issue_approval_token_bound, ApprovalBindOptions, APPROVAL_AGENT_MISMATCH,
    APPROVAL_PAYLOAD_MISMATCH,
};
use agent_body::body::work_receipt::{
    generate_work_receipt, list_work_receipts, verify_work_receipt, GenerateWorkReceiptInput,
    WORK_RECEIPT_STREAM,
};
use agent_body::config::McpToolProfile;
use agent_body::feedback::feature_scorecard::{FeatureVerdict, FEATURE_CATALOG};
use agent_body::feedback::product_evolution::ProductEvolutionEngine;
use agent_body::hooks::failure_taxonomy::{
    classify_failure, record_classified_failure_with_storage, FailureClass,
};
use agent_body::hooks::idempotency_guard::{
    check_or_block_at, list_recent_records, record_execution_outcome_at, IdempotencyCheckInput,
    IdempotencyDecision,
};
use agent_body::hooks::telemetry_sink::{
    record_hook_telemetry, HookTelemetryEvent, HOOK_TELEMETRY_STREAM,
};
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::server::WebServer;
use serde_json::{json, Value};

fn emit_ht(
    storage: &Storage,
    kind: &str,
    action_kind: &str,
    outcome: &str,
    saved_bytes: u64,
    detail: &str,
) {
    record_hook_telemetry(
        storage,
        &HookTelemetryEvent {
            kind: kind.to_string(),
            brain_client: "wave4_test".to_string(),
            tool_name: kind.to_string(),
            action_kind: action_kind.to_string(),
            raw_bytes: saved_bytes,
            out_bytes: 0,
            saved_bytes,
            est_tokens_saved: saved_bytes / 4,
            exit_code: None,
            outcome: outcome.to_string(),
            detail: detail.to_string(),
        },
    )
    .expect("emit hook telemetry");
}

#[test]
fn core_profile_strictly_frozen_and_new_actions_parity() {
    let core_schemas = tool_schemas_for_profile(McpToolProfile::Core);
    assert_eq!(core_schemas.len(), 10);
    assert_eq!(CORE_TOOL_NAMES.len(), 10);
    assert_eq!(CORE_BODY_STATE_ACTIONS.len(), 7);
    let core_bytes = serde_json::to_vec(&core_schemas).expect("serialize core schemas").len();
    assert!(core_bytes < 4096, "core schema must stay < 4 KiB, got {core_bytes}");

    let wave4_actions = [
        "work_receipt_generate",
        "work_receipt_verify",
        "work_receipt_list",
        "idempotency_list",
    ];
    for act in wave4_actions {
        assert!(!CORE_BODY_STATE_ACTIONS.contains(&act), "{act} must NOT be in core");
        assert!(!body_state_action_allowed_in_profile(McpToolProfile::Core, act));
        assert!(DEV_BODY_STATE_ACTIONS.contains(&act), "{act} must be in DEV");
        assert!(ALL_BODY_STATE_ACTIONS.contains(&act), "{act} must be in ALL");
        assert!(body_state_action_allowed_in_profile(McpToolProfile::Dev, act));
        assert!(body_state_action_allowed_in_profile(McpToolProfile::Full, act));
    }
}

#[test]
fn feature_catalog_18_and_wave3_calibration_regressions() {
    assert_eq!(FEATURE_CATALOG.len(), 27);
    let storage = Storage::open_in_memory().expect("open_in_memory");

    // Wave 3 calibration: undo_checkpoint dry_run excluded & deleted_new_file counted ok
    for _ in 0..6 {
        emit_ht(&storage, "undo_checkpoint", "rollback_restore", "dry_run", 0, "preview");
    }
    for _ in 0..6 {
        emit_ht(&storage, "undo_checkpoint", "rollback_restore", "restored", 0, "real");
    }
    for _ in 0..4 {
        emit_ht(&storage, "undo_checkpoint", "rollback_new_file", "deleted_new_file", 0, "new");
    }

    // read_ledger: injected / denied / truncated
    emit_ht(&storage, "read_ledger", "outline_hint", "injected", 0, "outline");
    emit_ht(&storage, "read_ledger", "deny_duplicate", "denied", 400, "dup");
    emit_ht(&storage, "read_ledger", "cross_session_reuse", "truncated", 800, "cross");

    // handoff_verify: active / likely_completed
    emit_ht(&storage, "handoff_verify", "git_verify", "active", 0, "ok");
    emit_ht(&storage, "handoff_verify", "git_verify", "likely_completed", 0, "ok");

    // preflight_edit: hint_injected
    emit_ht(&storage, "preflight_edit", "pre_edit_hint", "hint_injected", 0, "hint");

    // session_taint: mark & clear excluded from primary denominator
    emit_ht(&storage, "session_taint", "mark_failed_output", "tainted", 0, "m");
    emit_ht(&storage, "session_taint", "clear", "cleared", 0, "c");
    emit_ht(&storage, "session_taint", "pre_write_escalate", "ask", 0, "e");

    // budget_guard: warn vs exceeded
    emit_ht(&storage, "budget_guard", "budget_warn", "warn", 0, "w");
    emit_ht(&storage, "budget_guard", "budget_ask", "exceeded", 0, "a");

    let report = ProductEvolutionEngine::evaluate(&storage, "all", 10);
    assert_eq!(report.feature_scorecards.len(), FEATURE_CATALOG.len());
    let card = |id: &str| {
        report
            .feature_scorecards
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing feature scorecard {id}"))
    };

    let undo = card("undo_checkpoint");
    assert_eq!(undo.sample_size, 10);
    assert_eq!(undo.primary_value, Some(1.0));
    assert_eq!(undo.verdict, FeatureVerdict::Proven);
    assert!(undo.rationale.contains("dry_run_excluded=6"));

    let rl = card("read_ledger");
    assert_eq!(rl.primary_value, Some(1.0));
    assert!(rl.rationale.contains("saving_hits=2"));
    assert!(rl.rationale.contains("info_outline_hints=1"));

    assert_eq!(card("handoff_verify").primary_value, Some(1.0));
    assert_eq!(card("preflight_edit").primary_value, Some(1.0));
    assert_eq!(card("session_taint").primary_value, Some(1.0));
    assert_eq!(card("session_taint").sample_size, 1);
    assert!(card("budget_guard").rationale.contains("warns=1, asks=1"));
}

#[test]
fn wave4_primitives_end_to_end_and_scorecard_evaluation() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    let t0 = 1_700_000_000;

    // 1. idempotency_guard
    let write_args = json!({ "path": "/tmp/w4.txt", "body": "secret-payload" });
    let idem_in = IdempotencyCheckInput::new("ops", "write_item", &write_args, "agent-w4")
        .with_ttl_secs(120);
    assert!(matches!(
        check_or_block_at(&storage, &idem_in, t0),
        IdempotencyDecision::Allow { mutating: true, .. }
    ));
    assert!(record_execution_outcome_at(&storage, &idem_in, false, t0)
        .expect("record fail")
        .is_none());
    assert!(matches!(
        check_or_block_at(&storage, &idem_in, t0 + 5),
        IdempotencyDecision::Allow { mutating: true, .. }
    ));
    assert!(record_execution_outcome_at(&storage, &idem_in, true, t0 + 5)
        .expect("record ok")
        .is_some());
    assert!(matches!(
        check_or_block_at(&storage, &idem_in, t0 + 10),
        IdempotencyDecision::Block { .. }
    ));
    let empty_args = json!({});
    let ro_in = IdempotencyCheckInput::new("ops", "list_items", &empty_args, "agent-w4");
    assert!(matches!(
        check_or_block_at(&storage, &ro_in, t0 + 10),
        IdempotencyDecision::Exempt { .. }
    ));
    assert_eq!(list_recent_records(&storage, 10).len(), 2);

    // 2. approval_binding
    let params = json!({ "target": "prod-db", "mode": "truncate" });
    let digest = canonical_payload_sha256("db_reset", "prod-db", Some(&params));
    let issued = issue_approval_token_bound(
        storage.provider().as_ref(),
        "db_reset",
        Some("prod-db"),
        "human",
        60,
        &ApprovalBindOptions::default()
            .with_payload_sha256(digest.clone())
            .with_bound_agent("agent-w4")
            .with_ticket_ref("CHG-42"),
    )
    .expect("issue bound");

    // payload mismatch -> fail-closed
    let bad_digest = canonical_payload_sha256("db_reset", "other-db", Some(&params));
    let err_payload = consume_approval_token_bound(
        storage.provider().as_ref(),
        &issued.token,
        "db_reset",
        Some("prod-db"),
        "agent-w4",
        Some(&bad_digest),
    )
    .expect_err("payload mismatch must fail");
    assert!(err_payload.to_string().contains(APPROVAL_PAYLOAD_MISMATCH));

    // agent mismatch -> fail-closed
    let err_agent = consume_approval_token_bound(
        storage.provider().as_ref(),
        &issued.token,
        "db_reset",
        Some("prod-db"),
        "agent-evil",
        Some(&digest),
    )
    .expect_err("agent mismatch must fail");
    assert!(err_agent.to_string().contains(APPROVAL_AGENT_MISMATCH));

    // exact bound match -> ok
    consume_approval_token_bound(
        storage.provider().as_ref(),
        &issued.token,
        "db_reset",
        Some("prod-db"),
        "agent-w4",
        Some(&digest),
    )
    .expect("bound match ok");

    // legacy unbound compat
    let legacy = issue_approval_token(
        storage.provider().as_ref(),
        "legacy_op",
        None,
        "human",
        60,
    )
    .expect("issue legacy");
    consume_approval_token(
        storage.provider().as_ref(),
        &legacy.token,
        "legacy_op",
        None,
        "agent-w4",
    )
    .expect("consume legacy");

    // 3. failure_taxonomy (all 9 classes)
    let samples = [
        ("sh", None, "bash: foo: command not found", FailureClass::EnvContract),
        ("fs", None, "permission denied", FailureClass::PermissionPolicy),
        ("rpc", None, "invalid argument: missing required field", FailureClass::SchemaArgMismatch),
        ("db", None, "duplicate conflict lock held", FailureClass::ResourceConflict),
        ("net", None, "connection reset timed out", FailureClass::TransientIoNet),
        ("sh", None, "loop_breaker repeated failure", FailureClass::LoopDegeneration),
        ("io", None, "taint escalation exfiltration", FailureClass::TaintSecurity),
        ("test", None, "assertion failed verification failed", FailureClass::VerificationFail),
        ("misc", None, "mystery", FailureClass::Other),
    ];
    for (tool, code, msg, expected) in samples {
        assert_eq!(classify_failure(tool, code, msg), expected);
        assert_eq!(
            record_classified_failure_with_storage(&storage, "wave4_test", tool, code, msg),
            expected
        );
    }

    // 4. work_receipt (generate, chain, verify valid, detect tamper, list)
    // Bracket the test's execution window with sess-w4 audit events so session-scoped
    // receipt aggregation captures the untagged idempotency/approval events created above.
    let start_ts = chrono::DateTime::from_timestamp(t0 - 10, 0).expect("t0 timestamp");
    let end_ts = chrono::Utc::now() + chrono::Duration::seconds(2);
    for (suffix, ts) in [("start", start_ts), ("end", end_ts)] {
        storage
            .insert_audit_event(&agent_body::storage::models::AuditEventRecord {
                event_id: format!("audit-w4-{suffix}"),
                trace_id: "trace-w4".into(),
                session_id: "sess-w4".into(),
                domain: "IN_AGENT".into(),
                actor_kind: "agent_session".into(),
                actor_id: "agent-w4".into(),
                source_channel: "wave4_test".into(),
                category: "tool_call".into(),
                action: suffix.into(),
                target_type: "session".into(),
                target_id: "sess-w4".into(),
                concurrency_mode: None,
                outcome: "success".into(),
                before_after_delta: json!({}),
                elapsed_us: 1,
                evidence_sha256: "0".repeat(64),
                created_at: ts.to_rfc3339(),
            })
            .expect("record sess-w4 bracket audit");
    }
    let tmp = tempfile::NamedTempFile::new().expect("tmp");
    std::fs::write(tmp.path(), b"receipt-body-secret").expect("write");
    let r1 = generate_work_receipt(
        &storage,
        &GenerateWorkReceiptInput {
            session_id: "sess-w4".into(),
            ticket_ref: Some("CHG-42".into()),
            agent_id: Some("agent-w4".into()),
            modified_files: vec![tmp.path().to_string_lossy().to_string()],
            brain_client: Some("wave4_test".into()),
            generated_at: Some("2026-12-27T12:00:00Z".into()),
        },
    )
    .expect("generate r1");
    assert_eq!(r1.idempotency_blocks, 1);
    assert_eq!(r1.approvals_used.len(), 2);
    assert!(verify_work_receipt(&storage, &r1.receipt_id).expect("verify r1").valid);
    assert_eq!(list_work_receipts(&storage, 10).len(), 1);

    // 5. Evaluate scorecard and check Wave 4 features + failure_taxonomy_summary
    let report = ProductEvolutionEngine::evaluate(&storage, "all", 10);
    let card = |id: &str| {
        report
            .feature_scorecards
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    assert_eq!(card("idempotency_guard").telemetry_events, 3);
    assert_eq!(card("idempotency_guard").primary_value, Some(1.0));
    assert!(card("approval_binding").telemetry_events >= 6);
    assert_eq!(card("work_receipt").telemetry_events, 2);
    assert_eq!(card("work_receipt").primary_value, Some(1.0));
    assert_eq!(card("failure_taxonomy").telemetry_events, 9);
    assert_eq!(report.failure_taxonomy_summary.values().sum::<usize>(), 9);
    for cls in FailureClass::ALL {
        assert_eq!(
            report.failure_taxonomy_summary.get(cls.as_str()).copied(),
            Some(1),
            "missing class {} in summary",
            cls.as_str()
        );
    }

    // 6. Verify 1:1:1 parity on MCP (DEV/ALL) and Web (read-only)
    let mcp = McpServer::with_profile(storage.clone(), McpToolProfile::Dev);
    let call_mcp = |args: Value| -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "body_state", "arguments": args }
        })
        .to_string();
        let raw = mcp.handle_message(&req).expect("mcp response");
        let parsed: Value = serde_json::from_str(&raw).expect("parse mcp jsonrpc");
        let text = parsed["result"]["content"][0]["text"]
            .as_str()
            .expect("mcp text");
        serde_json::from_str(text).expect("parse mcp body_state json")
    };
    let mcp_gen = call_mcp(json!({
        "action": "work_receipt_generate",
        "session_id": "sess-mcp",
        "ticket_ref": "MCP-1"
    }));
    let mcp_rid = mcp_gen["receipt_id"].as_str().expect("receipt_id").to_string();
    let mcp_ver = call_mcp(json!({
        "action": "work_receipt_verify",
        "receipt_id": mcp_rid
    }));
    assert_eq!(mcp_ver["valid"], json!(true));
    let mcp_list = call_mcp(json!({ "action": "work_receipt_list", "limit": 10 }));
    assert_eq!(mcp_list["count"], json!(2));
    let mcp_idem = call_mcp(json!({ "action": "idempotency_list", "limit": 10 }));
    assert_eq!(mcp_idem["count"], json!(2));

    let web_req = |path: &str| {
        let (p, qs) = path.split_once('?').unwrap_or((path, ""));
        let mut query_params = std::collections::HashMap::new();
        for pair in qs.split('&').filter(|s| !s.is_empty()) {
            if let Some((k, v)) = pair.split_once('=') {
                query_params.insert(k.to_string(), v.to_string());
            }
        }
        let req = HttpRequest {
            method: Method::Get,
            path: p.to_string(),
            raw_query: qs.to_string(),
            query_params,
            headers: std::collections::HashMap::new(),
            body: Vec::new(),
        };
        let started = Instant::now();
        WebServer::route_request_arc(&req, storage.provider().clone(), &started, &None)
    };
    let r_list = web_req("/api/v1/body/receipts?limit=10");
    assert_eq!(r_list.status, StatusCode::OK);
    let r_list_json: Value = serde_json::from_slice(&r_list.body).expect("receipts json");
    assert_eq!(r_list_json["data"]["count"], json!(2));

    let r_ver = web_req(&format!("/api/v1/body/receipts?verify={}", mcp_rid));
    assert_eq!(r_ver.status, StatusCode::OK);
    let r_ver_json: Value = serde_json::from_slice(&r_ver.body).expect("verify json");
    assert_eq!(r_ver_json["data"]["valid"], json!(true));

    let r_idem = web_req("/api/v1/body/idempotency?limit=10");
    assert_eq!(r_idem.status, StatusCode::OK);
    let r_idem_json: Value = serde_json::from_slice(&r_idem.body).expect("idem json");
    assert_eq!(r_idem_json["data"]["count"], json!(2));

    let r_sc = web_req("/api/v1/body/feature-scorecard?window=all");
    assert_eq!(r_sc.status, StatusCode::OK);
    let r_sc_json: Value = serde_json::from_slice(&r_sc.body).expect("scorecard json");
    assert_eq!(r_sc_json["data"]["feature_scorecards"].as_array().map(Vec::len), Some(FEATURE_CATALOG.len()));
    assert!(r_sc_json["data"]["failure_taxonomy_summary"].is_object());

    // Tamper r1 in SQLite and verify failure detected via stream query
    let sq = storage.sqlite_provider().expect("sqlite");
    let mut tampered = r1.clone();
    tampered.idempotency_blocks = 777;
    sq.conn()
        .lock()
        .expect("lock")
        .execute(
            "UPDATE kernel_event_log SET payload_json = ?1 WHERE stream = ?2 AND entity_id = ?3",
            rusqlite::params![
                serde_json::to_string(&tampered).expect("json"),
                WORK_RECEIPT_STREAM,
                r1.receipt_id
            ],
        )
        .expect("tamper");
    let tv = verify_work_receipt(&storage, &r1.receipt_id).expect("verify tampered");
    assert!(!tv.valid);

    let _stream_check = HOOK_TELEMETRY_STREAM;
}
