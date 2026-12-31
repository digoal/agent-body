//! RFC 37 Wave 6 Integration Test Suite — Reflex Activation Bus & Shift Handover Closure
//!
//! Covers:
//! 1. 4 `harmful` fixes regression:
//!    - `loop_breaker` decision reason < 180 B
//!    - `budget_guard::record_session_convergence_if_warned` idempotent + emits telemetry
//!    - `prescription::mark_prescription_pending` + `resolve_pending_prescription_on_success`
//!      atomic resolution + emits `aopcc_recovery` / `next_hop_recovery`
//!    - `failure_taxonomy::classify_failure` non-`other` hit rate >= 90% on dev/ops errors
//! 2. Reflex Activation Bus:
//!    - Empty-policy mutating path and read-only fast path return `Allow`, 0 injected bytes, P99 < 1 ms (200 samples)
//!    - Change freeze window & L0 autonomy lease block mutating operations and emit `reflex_activation_bus` telemetry
//!    - FDE role pack header is compact (<= 420 B)
//! 3. SessionStart receipt auto-verify:
//!    - `auto_verify_latest_receipt_for_workspace` returns `None` (0 token) when untampered
//!    - Returns `< 80 B` warning and records `receipt_tamper` telemetry when tampered
//! 4. A2A-Lite employee card & shift handover closure:
//!    - `build_employee_agent_card` redacts sensitive fields
//!    - `dispatch_employee_shift` -> stale `fencing_token` rejected with `reject_stale` telemetry
//!      -> valid `fencing_token` issues verified `work_receipt`
//!    - Web REST endpoints `GET /api/v1/body/employees/:id/card`,
//!      `POST /api/v1/body/employees/:id/shift/dispatch`,
//!      `POST /api/v1/body/employees/:id/shift/complete` pass through auth / PDP
//! 5. 26-item `FEATURE_CATALOG` & 4-state `EvolutionAction`:
//!    - `ProductEvolutionEngine::evaluate_with_ledger` returns 26 scorecards, each with `recommended_action`
//!    - Includes `reflex_activation_bus` and `shift_handover_chain`
//!    - Markdown report contains `激活率` and `演进建议`

use std::fs;
use std::time::Instant;

use agent_body::body::employee_identity::{
    register_employee, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use agent_body::body::employee_lease::{grant_autonomy_lease, GrantLeaseInput};
use agent_body::body::employee_shift::{
    build_employee_agent_card, complete_employee_shift, dispatch_employee_shift,
    ShiftCompleteRequest, ShiftDispatchRequest, AGENT_CARD_SCHEMA_VERSION,
    TELEMETRY_KIND_SHIFT_CHAIN,
};
use agent_body::body::work_receipt::{
    auto_generate_session_receipt_best_effort, auto_verify_latest_receipt_for_workspace,
    list_work_receipts, WORK_RECEIPT_STREAM,
};
use agent_body::config::Config;
use agent_body::feedback::feature_scorecard::{render_feature_scorecards_markdown, FEATURE_CATALOG};
use agent_body::feedback::product_evolution::ProductEvolutionEngine;
use agent_body::hooks::budget_guard::{
    inspect_budget_state, record_session_convergence_if_warned, record_tool_outcome,
    BudgetGuardConfig,
};
use agent_body::hooks::failure_taxonomy::{classify_failure, FailureClass};
use agent_body::hooks::loop_breaker::{record_command_outcome, record_file_edit, LoopBreakerConfig};
use agent_body::hooks::prescription::{
    mark_prescription_pending, resolve_pending_prescription_on_success,
};
use agent_body::hooks::reflex_bus::{
    build_compact_role_pack_header, evaluate_reflex_bus, ReflexContext, ReflexDecision,
    MAX_ROLE_PACK_HEADER_BYTES, TELEMETRY_KIND_REFLEX_BUS,
};
use agent_body::hooks::telemetry_sink::load_recent_hook_telemetry_events;
use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use agent_body::storage::Storage;
use agent_body::web::parity_api::try_route_prefixed;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::WebServer;
use serde_json::{json, Value};
use tempfile::TempDir;

struct TelemetryEnvGuard {
    prev_db: Option<std::ffi::OsString>,
    prev_enable: Option<std::ffi::OsString>,
}

impl TelemetryEnvGuard {
    fn activate(db_path: &std::path::Path) -> Self {
        let prev_db = std::env::var_os("AGENT_BODY_DB_PATH");
        let prev_enable = std::env::var_os("AGENT_BODY_ENABLE_HOOK_TELEMETRY_IN_TEST");
        std::env::set_var("AGENT_BODY_DB_PATH", db_path);
        std::env::set_var("AGENT_BODY_ENABLE_HOOK_TELEMETRY_IN_TEST", "1");
        Self {
            prev_db,
            prev_enable,
        }
    }
}

impl Drop for TelemetryEnvGuard {
    fn drop(&mut self) {
        match &self.prev_db {
            Some(v) => std::env::set_var("AGENT_BODY_DB_PATH", v),
            None => std::env::remove_var("AGENT_BODY_DB_PATH"),
        }
        match &self.prev_enable {
            Some(v) => std::env::set_var("AGENT_BODY_ENABLE_HOOK_TELEMETRY_IN_TEST", v),
            None => std::env::remove_var("AGENT_BODY_ENABLE_HOOK_TELEMETRY_IN_TEST"),
        }
    }
}

fn setup_isolated_env() -> (TempDir, Config, Storage, std::path::PathBuf) {
    let dir = match TempDir::new() {
        Ok(d) => d,
        Err(e) => panic!("tempdir failed: {e}"),
    };
    let db_path = dir.path().join("body.db");
    let storage = match Storage::open(&db_path) {
        Ok(s) => s,
        Err(e) => panic!("open isolated storage failed: {e}"),
    };
    let mut cfg = Config {
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        ..Default::default()
    };
    cfg.workspace.temp_dir = dir.path().join("tmp");
    if let Err(e) = fs::create_dir_all(&cfg.workspace.temp_dir) {
        panic!("create temp_dir failed: {e}");
    }
    (dir, cfg, storage, db_path)
}

fn make_req(method: Method, path: &str, body: Value) -> HttpRequest {
    let mut headers = std::collections::HashMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    HttpRequest {
        method,
        path: path.to_string(),
        raw_query: String::new(),
        query_params: std::collections::HashMap::new(),
        headers,
        body: serde_json::to_vec(&body).unwrap_or_default(),
    }
}

fn make_req_with_auth(method: Method, path: &str, body: Value, token: &str) -> HttpRequest {
    let mut headers = std::collections::HashMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    headers.insert("authorization".to_string(), format!("Bearer {token}"));
    HttpRequest {
        method,
        path: path.to_string(),
        raw_query: String::new(),
        query_params: std::collections::HashMap::new(),
        headers,
        body: serde_json::to_vec(&body).unwrap_or_default(),
    }
}

fn promote_role_for_test(storage: &Storage, role_id: &str, pack_sha256: &str) {
    let ev = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("rp-{}", uuid::Uuid::new_v4().simple()),
        stream: "fde_role_lifecycle".to_string(),
        event_type: "role_promoted".to_string(),
        source_ext: "test".to_string(),
        entity_id: Some(role_id.to_string()),
        occurred_at: chrono::Utc::now().to_rfc3339(),
        payload: json!({
            "role_id": role_id,
            "pack_sha256": pack_sha256,
        }),
        evidence_sha256: String::new(),
        action: None,
    };
    if let Err(e) = storage.provider().event_append("fde_role_lifecycle", &ev) {
        panic!("append role_promoted failed: {e}");
    }
}

fn register_supervised_employee(storage: &Storage) -> String {
    promote_role_for_test(storage, "pg-dba", "sha-pg-dba-w6");
    let profile = match register_employee(
        storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "dba".to_string(),
            seq: Some("001".to_string()),
            display_name: "OnCall DBA sk-1234567890abcdefghij".to_string(),
            role_id: Some("pg-dba".to_string()),
            autonomy_tier: Some("L1_AUTONOMIC".to_string()),
            ..Default::default()
        },
    ) {
        Ok(p) => p,
        Err(e) => panic!("register_employee failed: {e}"),
    };
    if let Err(e) = transition_employee_lifecycle(
        storage,
        &profile.deid,
        EmployeeLifecycle::Active,
        Some("wave6 active"),
        Some("admin"),
        None,
    ) {
        panic!("transition_employee_lifecycle failed: {e}");
    }
    if let Err(e) = grant_autonomy_lease(
        storage,
        &profile.deid,
        GrantLeaseInput {
            tier: "L2_SUPERVISED".to_string(),
            ttl_secs: 3600,
            scope_note: Some("wave6 integration test".to_string()),
            granted_by: Some("admin".to_string()),
            ticket: Some("CHG-W6".to_string()),
        },
    ) {
        panic!("grant_autonomy_lease failed: {e}");
    }
    profile.deid
}

#[test]
fn wave6_harmful_fixes_regression() {
    let (_dir, cfg, storage, db_path) = setup_isolated_env();
    let _guard = TelemetryEnvGuard::activate(&db_path);

    // 1a. loop_breaker 决策理由必须紧凑（< 180 B）
    let lb_cfg = LoopBreakerConfig {
        enabled: true,
        cmd_fail_threshold: 2,
        file_osc_threshold: 3,
        window_secs: 300,
    };
    let long_cmd = format!("cargo test --test extremely_long_name_{}", "x".repeat(220));
    assert!(record_command_outcome(&cfg, &lb_cfg, "sid-lb-w6", &long_cmd, false, false).is_none());
    let cmd_decision = match record_command_outcome(&cfg, &lb_cfg, "sid-lb-w6", &long_cmd, false, false) {
        Some(d) => d,
        None => panic!("expected command loop_breaker decision"),
    };
    assert!(
        cmd_decision.reason.len() < 180,
        "command loop_breaker reason too long: {} bytes ({})",
        cmd_decision.reason.len(),
        cmd_decision.reason
    );

    let file_path = format!("/workspace/very/deep/path/{}/handler.rs", "segment/".repeat(20));
    let _ = record_file_edit(&cfg, &lb_cfg, "sid-lb-w6", &file_path);
    let _ = record_file_edit(&cfg, &lb_cfg, "sid-lb-w6", &file_path);
    let file_decision = match record_file_edit(&cfg, &lb_cfg, "sid-lb-w6", &file_path) {
        Some(d) => d,
        None => panic!("expected file loop_breaker decision"),
    };
    assert!(
        file_decision.reason.len() < 180,
        "file loop_breaker reason too long: {} bytes ({})",
        file_decision.reason.len(),
        file_decision.reason
    );

    // 1b. budget_guard::record_session_convergence_if_warned 幂等且发遥测
    let bg_cfg = BudgetGuardConfig {
        enabled: true,
        max_tool_calls: 10,
        max_consecutive_failures: 8,
    };
    for _ in 0..8 {
        record_tool_outcome(&cfg, &bg_cfg, "sid-bg-w6", "read_file", true);
    }
    let before = match inspect_budget_state(&cfg, "sid-bg-w6") {
        Some(s) => s,
        None => panic!("expected budget state before convergence"),
    };
    assert!(before.had_alert_in_epoch);
    record_session_convergence_if_warned(&cfg, "sid-bg-w6");
    let after = match inspect_budget_state(&cfg, "sid-bg-w6") {
        Some(s) => s,
        None => panic!("expected budget state after convergence"),
    };
    assert!(!after.had_alert_in_epoch);
    let bg_events_first = load_recent_hook_telemetry_events(&storage, Some("budget_guard"), None, 50);
    let conv_count_first = bg_events_first
        .iter()
        .filter(|e| e.event.detail.contains("sid-bg-w6") || e.event.action_kind.contains("converg"))
        .count();
    assert!(
        conv_count_first >= 1,
        "expected budget_guard convergence telemetry event"
    );
    // 二次调用必须幂等（不重复发射）
    record_session_convergence_if_warned(&cfg, "sid-bg-w6");
    let bg_events_second = load_recent_hook_telemetry_events(&storage, Some("budget_guard"), None, 50);
    let conv_count_second = bg_events_second
        .iter()
        .filter(|e| e.event.detail.contains("sid-bg-w6") || e.event.action_kind.contains("converg"))
        .count();
    assert_eq!(conv_count_first, conv_count_second, "convergence must be idempotent");

    // 1c. prescription 原子核销并发 aopcc_recovery / next_hop_recovery 遥测
    mark_prescription_pending(&cfg, "sid-rx-w6", "TIMEOUT", "run_command");
    // 不同工具族不得核销
    resolve_pending_prescription_on_success(&cfg, "sid-rx-w6", "edit_file");
    let aopcc_before = load_recent_hook_telemetry_events(&storage, Some("aopcc_recovery"), None, 50);
    assert!(
        aopcc_before.is_empty(),
        "different tool family must not resolve pending prescription"
    );
    // 同工具族核销并发恢复遥测
    resolve_pending_prescription_on_success(&cfg, "sid-rx-w6", "bash");
    let aopcc_after = load_recent_hook_telemetry_events(&storage, Some("aopcc_recovery"), None, 50);
    let next_hop_after =
        load_recent_hook_telemetry_events(&storage, Some("next_hop_recovery"), None, 50);
    assert!(
        !aopcc_after.is_empty() || !next_hop_after.is_empty(),
        "expected aopcc_recovery or next_hop_recovery telemetry on resolution"
    );

    // 1d. failure_taxonomy::classify_failure 对典型 dev/ops 错误非 other 命中率 >= 90%
    let samples: &[(&str, Option<&str>, &str)] = &[
        ("run_command", Some("ENOENT"), "No such file or directory: cargo"),
        ("run_command", Some("EACCES"), "Permission denied opening /etc/foo"),
        ("run_command", Some("TIMEOUT"), "Command timed out after 30s"),
        ("run_command", Some("ECONNREFUSED"), "Connection refused 127.0.0.1:5432"),
        ("run_command", None, "error[E0308]: mismatched types in src/main.rs"),
        ("run_command", None, "panic: index out of bounds"),
        ("run_command", None, "SQLITE_BUSY: database is locked"),
        ("run_command", None, "OOM killed: out of memory"),
        ("run_command", None, "disk full: no space left on device"),
        ("edit_file", None, "target string not found in file"),
        ("write_file", None, "schema validation failed: missing required field"),
        ("run_command", None, "HTTP 429 Too Many Requests: rate limit exceeded"),
        ("run_command", None, "HTTP 401 Unauthorized: invalid bearer token"),
        ("run_command", None, "fatal: merge conflict in Cargo.lock"),
        ("run_command", None, "shell_guard blocked dangerous command rm -rf"),
        ("run_command", None, "loop_breaker triggered: repeated failure"),
        ("run_command", None, "module not found: cannot import pydantic"),
        ("run_command", None, "DNS resolution failed: temporary failure"),
        ("run_command", None, "JSON parse error: unexpected token"),
        ("run_command", None, "cargo test failed: assertion left != right"),
    ];
    let hit_count = samples
        .iter()
        .filter(|(tool, code, msg)| classify_failure(tool, *code, msg) != FailureClass::Other)
        .count();
    let hit_rate = (hit_count as f64) / (samples.len() as f64);
    assert!(
        hit_rate >= 0.90,
        "expected non-other hit rate >= 90%, got {}/{} ({:.1}%)",
        hit_count,
        samples.len(),
        hit_rate * 100.0
    );
}

#[test]
fn wave6_reflex_activation_bus_perf_and_gates() {
    let (dir, mut cfg, storage, _db_path) = setup_isolated_env();

    // 2a. 只读快路径 & 空策略写路径：Allow、0 字节注入、P99 < 1 ms (200 samples)
    let ro_args = json!({"Path": "/tmp/readme.md"});
    let mut ro_samples_us = Vec::with_capacity(200);
    for i in 0..200 {
        let sid = format!("sid-ro-{i}");
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: None,
            session_id: &sid,
            tool_name: "read_file",
            args: &ro_args,
            cwd: None,
            brain_client: "w6_test",
            employee_ref: None,
            is_mutating: false,
        };
        let t0 = Instant::now();
        let dec = evaluate_reflex_bus(&ctx);
        ro_samples_us.push(t0.elapsed().as_micros());
        assert_eq!(dec, ReflexDecision::Allow);
        assert_eq!(dec.injected_bytes(), 0);
    }
    ro_samples_us.sort_unstable();
    let ro_p99 = ro_samples_us[197];
    assert!(ro_p99 < 1000, "readonly fast path P99 too high: {ro_p99} us");

    let mut_args = json!({"Path": "/tmp/work.rs", "Content": "fn ok() {}"});
    let mut mut_samples_us = Vec::with_capacity(200);
    for i in 0..200 {
        let sid = format!("sid-empty-w-{i}");
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: Some(&storage),
            session_id: &sid,
            tool_name: "write_file",
            args: &mut_args,
            cwd: None,
            brain_client: "w6_test",
            employee_ref: None,
            is_mutating: true,
        };
        let t0 = Instant::now();
        let dec = evaluate_reflex_bus(&ctx);
        mut_samples_us.push(t0.elapsed().as_micros());
        assert_eq!(dec, ReflexDecision::Allow);
        assert_eq!(dec.injected_bytes(), 0);
    }
    mut_samples_us.sort_unstable();
    let mut_p99 = mut_samples_us[197];
    assert!(mut_p99 < 1000, "empty-policy mutating path P99 too high: {mut_p99} us");

    // 2b. 变更冻结窗口拦截写操作并发出 reflex_activation_bus 遥测
    cfg.runtime.change_freeze_windows = vec!["Mon-Sun 00:00-23:59 UTC:block".to_string()];
    let cw_dec = evaluate_reflex_bus(&ReflexContext {
        cfg: &cfg,
        storage: Some(&storage),
        session_id: "sid-cw-w6",
        tool_name: "write_file",
        args: &mut_args,
        cwd: None,
        brain_client: "w6_test",
        employee_ref: None,
        is_mutating: true,
    });
    match cw_dec {
        ReflexDecision::Block { code, .. } => assert_eq!(code, "CHANGE_WINDOW_BLOCKED"),
        other => panic!("expected CHANGE_WINDOW_BLOCKED, got {other:?}"),
    }

    // 2c. L0 自治租约拦截写操作并发出 reflex_activation_bus 遥测
    cfg.runtime.change_freeze_windows.clear();
    let l0_emp = match register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "observer".to_string(),
            display_name: "L0 Observer".to_string(),
            autonomy_tier: Some("L0_OBSERVE".to_string()),
            ..Default::default()
        },
    ) {
        Ok(p) => p,
        Err(e) => panic!("register L0 employee failed: {e}"),
    };
    let l0_dec = evaluate_reflex_bus(&ReflexContext {
        cfg: &cfg,
        storage: Some(&storage),
        session_id: "sid-l0-w6",
        tool_name: "write_file",
        args: &mut_args,
        cwd: None,
        brain_client: "w6_test",
        employee_ref: Some(&l0_emp.deid),
        is_mutating: true,
    });
    match l0_dec {
        ReflexDecision::Block { code, .. } => assert_eq!(code, "EMPLOYEE_LEASE_DENY"),
        other => panic!("expected EMPLOYEE_LEASE_DENY, got {other:?}"),
    }

    let bus_events = load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_REFLEX_BUS), None, 50);
    let block_count = bus_events
        .iter()
        .filter(|e| e.event.kind == TELEMETRY_KIND_REFLEX_BUS && e.event.action_kind == "block")
        .count();
    assert!(block_count >= 2, "expected >= 2 reflex_activation_bus block events, got {block_count}");

    // 2d. FDE 角色包 header 紧凑（<= 420 B）
    let ab_dir = dir.path().join(".agent-body");
    if let Err(e) = fs::create_dir_all(&ab_dir) {
        panic!("mkdir .agent-body failed: {e}");
    }
    let manifest = r#"
schema_version = "agent-body.role-pack.v1"

[role]
id = "w6-fde-guard"
version = "1.0.0"
display_name = "Wave6 FDE Guard"
org_unit = "platform-reliability"
owner = "ops"
autonomy_level = "L2"
forbidden_actions = ["drop table", "rm -rf", "terraform destroy", "kubectl delete namespace"]
"#;
    if let Err(e) = fs::write(ab_dir.join("role.toml"), manifest) {
        panic!("write role.toml failed: {e}");
    }
    let cwd = dir.path().to_string_lossy().to_string();
    let header = match build_compact_role_pack_header(Some(&cwd)) {
        Some(h) => h,
        None => panic!("expected compact role pack header"),
    };
    assert!(
        header.len() <= MAX_ROLE_PACK_HEADER_BYTES,
        "role pack header exceeded {} B: {} B",
        MAX_ROLE_PACK_HEADER_BYTES,
        header.len()
    );
    assert!(header.contains("w6-fde-guard"));
}

#[test]
fn wave6_session_start_receipt_auto_verify_clean_and_tampered() {
    let (_dir, _cfg, storage, _db_path) = setup_isolated_env();

    // 生成合法回执 -> 自动核验返回 None（0 token）
    let rcpt = match auto_generate_session_receipt_best_effort(&storage, "sid-rcpt-w6", true) {
        Some(r) => r,
        None => panic!("expected auto-generated receipt"),
    };
    let clean_warn = auto_verify_latest_receipt_for_workspace(&storage, Some("/tmp/ws-w6"));
    assert!(clean_warn.is_none(), "untampered receipt must return None");

    // 模拟回执被篡改：追加一条 body_sha256 不匹配的回执记录到 WORK_RECEIPT_STREAM
    let mut tampered = rcpt.clone();
    tampered.receipt_id = format!("{}-tampered", rcpt.receipt_id);
    tampered.idempotency_blocks = rcpt.idempotency_blocks.saturating_add(99);
    let payload = match serde_json::to_value(&tampered) {
        Ok(v) => v,
        Err(e) => panic!("serialize tampered receipt failed: {e}"),
    };
    let tampered_event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("work-receipt:{}", tampered.receipt_id),
        stream: WORK_RECEIPT_STREAM.to_string(),
        event_type: "work_receipt.tampered".to_string(),
        source_ext: "test".to_string(),
        entity_id: Some(tampered.receipt_id.clone()),
        occurred_at: tampered.generated_at.clone(),
        payload,
        evidence_sha256: tampered.body_sha256.clone(),
        action: None,
    };
    if let Err(e) = storage
        .provider()
        .event_append(WORK_RECEIPT_STREAM, &tampered_event)
    {
        panic!("append tampered receipt failed: {e}");
    }
    assert!(list_work_receipts(&storage, 2).len() >= 2);

    let warn = match auto_verify_latest_receipt_for_workspace(&storage, Some("/tmp/ws-w6")) {
        Some(w) => w,
        None => panic!("tampered receipt must return compact warning"),
    };
    assert!(
        warn.len() < 80,
        "tamper warning must be < 80 B, got {} B ({warn})",
        warn.len()
    );
    let events = load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_SHIFT_CHAIN), None, 50);
    assert!(
        events
            .iter()
            .any(|e| e.event.kind == TELEMETRY_KIND_SHIFT_CHAIN && e.event.action_kind == "receipt_tamper"),
        "expected receipt_tamper telemetry"
    );
}

#[test]
fn wave6_a2a_card_shift_handover_and_web_rest_endpoints() {
    let (dir, cfg, storage, _db_path) = setup_isolated_env();
    let deid = register_supervised_employee(&storage);
    let work_file = dir.path().join("deliverable.txt");
    if let Err(e) = fs::write(&work_file, b"verified shift artifact") {
        panic!("write deliverable failed: {e}");
    }

    // 4a. A2A-Lite 名片脱敏
    let card = match build_employee_agent_card(&cfg, &storage, &deid) {
        Ok(c) => c,
        Err(e) => panic!("build_employee_agent_card failed: {e}"),
    };
    assert_eq!(card.schema_version, AGENT_CARD_SCHEMA_VERSION);
    assert_eq!(card.deid, deid);
    assert!(!card.display_name.contains("sk-1234567890abcdefghij"));
    assert_eq!(card.autonomy_level, "L2_SUPERVISED");

    // 4b. dispatch -> stale fencing_token rejected -> valid fencing_token completes with verified receipt
    let dispatch = match dispatch_employee_shift(
        &cfg,
        &storage,
        &deid,
        &ShiftDispatchRequest {
            task_id: "task-w6-1".to_string(),
            ticket_ref: Some("INC-W6".to_string()),
            summary: "Wave6 shift handover".to_string(),
            ttl_secs: Some(300),
            ..Default::default()
        },
    ) {
        Ok(d) => d,
        Err(e) => panic!("dispatch_employee_shift failed: {e}"),
    };
    let stale = complete_employee_shift(
        &cfg,
        &storage,
        &deid,
        &ShiftCompleteRequest {
            task_id: "task-w6-1".to_string(),
            fencing_token: dispatch.fencing_token + 42,
            ..Default::default()
        },
    );
    assert!(stale.is_err(), "stale fencing token must be rejected");

    let completed = match complete_employee_shift(
        &cfg,
        &storage,
        &deid,
        &ShiftCompleteRequest {
            task_id: "task-w6-1".to_string(),
            fencing_token: dispatch.fencing_token,
            ticket_ref: Some("INC-W6".to_string()),
            modified_files: vec![work_file.to_string_lossy().to_string()],
            summary: "Delivered".to_string(),
            ..Default::default()
        },
    ) {
        Ok(r) => r,
        Err(e) => panic!("complete_employee_shift failed: {e}"),
    };
    assert!(completed.verification.valid);

    let shift_events =
        load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_SHIFT_CHAIN), None, 100);
    for expected_action in ["card", "dispatch", "reject_stale", "complete"] {
        assert!(
            shift_events
                .iter()
                .any(|e| e.event.kind == TELEMETRY_KIND_SHIFT_CHAIN && e.event.action_kind == expected_action),
            "missing shift_handover_chain action telemetry: {expected_action}"
        );
    }

    // 4c. Web REST 端点鉴权与 PDP 校验
    let secret = Some("w6-test-token".to_string());
    let encoded = urlencoding::encode(&deid);
    let card_path = format!("/api/v1/body/employees/{encoded}/card");
    let dispatch_path = format!("/api/v1/body/employees/{encoded}/shift/dispatch");
    let complete_path = format!("/api/v1/body/employees/{encoded}/shift/complete");

    // 未携带 token 必须返回 401
    let unauth = match try_route_prefixed(
        &make_req(Method::Get, &card_path, json!({})),
        &storage,
        &secret,
    ) {
        Some(r) => r,
        None => panic!("expected card route match"),
    };
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    // 携带合法 token：GET /card -> 200
    let r_card = match try_route_prefixed(
        &make_req_with_auth(Method::Get, &card_path, json!({}), "w6-test-token"),
        &storage,
        &secret,
    ) {
        Some(r) => r,
        None => panic!("expected card route match"),
    };
    assert_eq!(r_card.status, StatusCode::OK);

    // POST /shift/dispatch -> 200 并返回 fencing_token
    let r_disp = match try_route_prefixed(
        &make_req_with_auth(
            Method::Post,
            &dispatch_path,
            json!({
                "task_id": "task-w6-rest",
                "ticket_ref": "INC-REST",
                "summary": "REST handover",
                "ttl_secs": 300
            }),
            "w6-test-token",
        ),
        &storage,
        &secret,
    ) {
        Some(r) => r,
        None => panic!("expected dispatch route match"),
    };
    assert_eq!(r_disp.status, StatusCode::OK);
    let disp_json: Value = match serde_json::from_slice(&r_disp.body) {
        Ok(v) => v,
        Err(e) => panic!("parse dispatch response failed: {e}"),
    };
    let rest_token = match disp_json["data"]["fencing_token"].as_u64() {
        Some(t) => t,
        None => panic!("missing fencing_token in dispatch response: {disp_json}"),
    };

    // POST /shift/complete -> 200
    let r_comp = match try_route_prefixed(
        &make_req_with_auth(
            Method::Post,
            &complete_path,
            json!({
                "task_id": "task-w6-rest",
                "fencing_token": rest_token,
                "ticket_ref": "INC-REST",
                "modified_files": [work_file.to_string_lossy()],
                "summary": "REST done"
            }),
            "w6-test-token",
        ),
        &storage,
        &secret,
    ) {
        Some(r) => r,
        None => panic!("expected complete route match"),
    };
    assert_eq!(r_comp.status, StatusCode::OK);

    // PDP L3 拦截：敏感 target 必须返回 403
    let start = Instant::now();
    for (path, body) in [
        (
            dispatch_path.as_str(),
            json!({ "target": "/etc/shadow", "task_id": "pdp-1", "summary": "probe" }),
        ),
        (
            complete_path.as_str(),
            json!({ "target": "/etc/shadow", "task_id": "pdp-1", "fencing_token": 1 }),
        ),
    ] {
        let resp = WebServer::route_request_storage_with_policy_and_port(
            &make_req_with_auth(Method::Post, path, body, "w6-test-token"),
            storage.clone(),
            &start,
            &secret,
            false,
            Some(8765),
        );
        assert_eq!(resp.status, StatusCode::FORBIDDEN, "expected 403 for {path}");
    }
}

#[test]
fn wave6_feature_catalog_26_and_evolution_action_report() {
    let (_dir, _cfg, storage, _db_path) = setup_isolated_env();

    assert_eq!(FEATURE_CATALOG.len(), 26);
    let report = ProductEvolutionEngine::evaluate_with_ledger(&storage, "7d", 5, None);
    assert_eq!(report.feature_scorecards.len(), 26);

    for card in &report.feature_scorecards {
        assert!(
            card.recommended_action.is_some(),
            "scorecard {} missing recommended_action",
            card.id
        );
    }
    assert!(
        report
            .feature_scorecards
            .iter()
            .any(|c| c.id == "reflex_activation_bus"),
        "missing reflex_activation_bus scorecard"
    );
    assert!(
        report
            .feature_scorecards
            .iter()
            .any(|c| c.id == "shift_handover_chain"),
        "missing shift_handover_chain scorecard"
    );

    let md = render_feature_scorecards_markdown(&report.feature_scorecards, &report.slow_drift_alerts);
    assert!(md.contains("激活率"), "markdown report missing 激活率");
    assert!(md.contains("演进建议"), "markdown report missing 演进建议");
}
