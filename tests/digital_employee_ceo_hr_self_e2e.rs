//! RFC 40 端到端集成测试：CEO 经营经济账 / HR 人才漏斗与 PIP 整改闭环 / 数字员工证据化自省 & `body_brief` 承诺闭环。

use std::collections::HashMap;

use agent_body::api::mcp::McpServer;
use agent_body::body::employee_exec::{build_exec_summary, ExecEconomicsAssumptions};
use agent_body::body::employee_hr_ops::{
    build_hr_funnel_report, close_pip_plan, create_pip_plan, get_active_pip_evaluation,
    PipPlanCreateInput,
};
use agent_body::body::employee_identity::{
    register_employee, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use agent_body::body::employee_lease::{grant_autonomy_lease, GrantLeaseInput};
use agent_body::body::employee_okr_kpi::{
    save_okr_contract, CounterMetricSpec, KeyResultKind, KeyResultSpec, MetricOp, ObjectiveSpec,
    OkrContract,
};
use agent_body::body::employee_self_retro::{
    build_brief_commitment_block, build_self_retro_packet, commit_self_retro, CommitmentDraft,
    SelfRetroCommitInput, BRIEF_COMMITMENT_MAX_BYTES,
};
use agent_body::body::perf::metrics_export::render_flagship_prometheus_metrics;
use agent_body::config::McpToolProfile;
use agent_body::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::WebServer;
use serde_json::{json, Value};
use tempfile::TempDir;

fn open_isolated_storage() -> (TempDir, Storage) {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("body.db");
    let storage = Storage::open(&db_path).expect("open storage");
    (dir, storage)
}

fn seed_emp(storage: &Storage, seq: &str, name: &str, brain: &str) -> String {
    let profile = register_employee(
        storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "pg-dba".to_string(),
            seq: Some(seq.to_string()),
            badge: None,
            display_name: name.to_string(),
            owner: Some("ceo@acme.local".to_string()),
            role_id: None,
            brain_ref: Some(brain.to_string()),
            autonomy_tier: Some("L2_SUPERVISED".to_string()),
            legacy_agent_ids: Vec::new(),
        },
    )
    .expect("register employee");
    profile.deid
}

fn make_get(path: &str) -> HttpRequest {
    HttpRequest {
        method: Method::Get,
        path: path.to_string(),
        raw_query: String::new(),
        query_params: HashMap::new(),
        headers: HashMap::new(),
        body: Vec::new(),
    }
}

fn make_post(path: &str, token: Option<&str>, payload: Value) -> HttpRequest {
    let mut headers = HashMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    if let Some(t) = token {
        headers.insert("authorization".to_string(), format!("Bearer {t}"));
    }
    HttpRequest {
        method: Method::Post,
        path: path.to_string(),
        raw_query: String::new(),
        query_params: HashMap::new(),
        headers,
        body: serde_json::to_vec(&payload).expect("serialize body"),
    }
}

fn call_mcp(server: &McpServer, id: u64, name: &str, args: Value) -> (bool, String) {
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    let raw = server.handle_message(&req.to_string()).expect("mcp response");
    let val: Value = serde_json::from_str(&raw).expect("parse mcp json");
    let is_err = val["result"]["isError"].as_bool().unwrap_or(true);
    let text = val["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (is_err, text)
}

#[test]
fn ceo_exec_summary_economics_goals_and_concentration() {
    let (_dir, storage) = open_isolated_storage();
    let e1 = seed_emp(&storage, "001", "Alice DBA", "claude-code:sonnet-4");
    let e2 = seed_emp(&storage, "002", "Bob DBA", "claude-code:sonnet-4");
    transition_employee_lifecycle(
        &storage,
        &e1,
        EmployeeLifecycle::Active,
        Some("active"),
        Some("hr"),
        None,
    )
    .expect("activate e1");
    transition_employee_lifecycle(
        &storage,
        &e2,
        EmployeeLifecycle::Active,
        Some("active"),
        Some("hr"),
        None,
    )
    .expect("activate e2");
    grant_autonomy_lease(
        &storage,
        &e1,
        GrantLeaseInput {
            tier: "L2_SUPERVISED".to_string(),
            ttl_secs: 3600,
            scope_note: Some("exec test".to_string()),
            granted_by: Some("ciso".to_string()),
            ticket: None,
        },
    )
    .expect("lease e1");

    let contract = OkrContract {
        schema_version: "employee_okr.v1".to_string(),
        contract_id: "okr-rfc40-exec".to_string(),
        deid: e1.clone(),
        period: "2027-Q1".to_string(),
        team_goal_ref: Some("GOAL-RELIABILITY-2027".to_string()),
        status: "active".to_string(),
        owner: "ceo".to_string(),
        objectives: vec![ObjectiveSpec {
            obj_id: "OBJ-1".to_string(),
            title: "稳定核心库可用性".to_string(),
            parent_obj_id: None,
            outcome_statement: Some("核心库稳定性提升".to_string()),
            key_results: vec![KeyResultSpec {
                kr_id: "KR-1".to_string(),
                title: "完成工单".to_string(),
                kind: KeyResultKind::AutoMetric,
                metric_key: Some("closed_tickets".to_string()),
                op: MetricOp::Gte,
                target: 5.0,
                weight: 1.0,
                unit: Some("tickets".to_string()),
            }],
        }],
        counter_metrics: vec![CounterMetricSpec {
            id: "CM-1".to_string(),
            title: "零红线".to_string(),
            metric_key: "redline_breaches".to_string(),
            op: MetricOp::Lte,
            threshold: 0.0,
            veto_reason: "红线违约一票否决".to_string(),
        }],
        created_at: String::new(),
        updated_at: String::new(),
    };
    save_okr_contract(&storage, &e1, contract, Some("ceo")).expect("save okr");

    let report = build_exec_summary(
        &storage,
        "7d",
        Some(ExecEconomicsAssumptions {
            human_hour_rate_usd: 80.0,
            est_human_mins_per_ticket: 30.0,
            usd_per_1m_tokens: 5.0,
        }),
    )
    .expect("exec summary");

    assert_eq!(report.total_employees, 2);
    assert_eq!(report.active_employees, 2);
    assert!(!report.net_roi_usd.is_nan());
    assert!(!report.roi_multiple.is_nan());
    assert!(!report.cost_per_ticket_usd.is_nan());
    assert!(report.risk_exposure.concentration_warning);
    assert_eq!(report.risk_exposure.expiring_leases_24h, 1);
    assert!(
        report
            .goal_rollups
            .iter()
            .any(|g| g.team_goal_ref == "GOAL-RELIABILITY-2027")
    );
}

#[test]
fn hr_funnel_and_pip_lifecycle_respects_sod() {
    let (_dir, storage) = open_isolated_storage();
    let e_pip = seed_emp(&storage, "010", "Charlie PIP", "codex:gpt-5");
    transition_employee_lifecycle(
        &storage,
        &e_pip,
        EmployeeLifecycle::PipRestricted,
        Some("redline"),
        Some("hr-lead"),
        None,
    )
    .expect("move to pip");

    let plan = create_pip_plan(
        &storage,
        &e_pip,
        &PipPlanCreateInput {
            owner: "hr-lead".to_string(),
            reason: "需要恢复稳定交付".to_string(),
            target_min_kpi: 0.0,
            require_zero_redlines: true,
            min_closed_tickets: 0,
            min_followup_improved: 0,
            due_days: 14,
        },
    )
    .expect("create pip");

    let eval = get_active_pip_evaluation(&storage, &e_pip, "14d")
        .expect("eval pip")
        .expect("active pip exists");
    assert!(eval.criteria_met);
    assert_eq!(eval.recommended_action, "propose_hitl_restore_active");

    // 硬红线：达标后绝不能自动绕过 SoD 改回 active
    let still_pip = agent_body::body::employee_identity::require_employee(&storage, &e_pip)
        .expect("require emp");
    assert_eq!(still_pip.lifecycle, EmployeeLifecycle::PipRestricted);

    let funnel = build_hr_funnel_report(&storage, "14d").expect("hr funnel");
    assert_eq!(funnel.stages.len(), 5);
    assert_eq!(funnel.active_pip_count, 1);
    assert_eq!(funnel.pip_ready_count, 1);

    let closed = close_pip_plan(&storage, &e_pip, &plan.pip_id, "passed", "HR 确认达标")
        .expect("close pip");
    assert_eq!(closed.status, "closed_passed");
}

#[test]
fn self_retro_evidence_verification_and_brief_commitment_loop() {
    let (_dir, storage) = open_isolated_storage();
    let deid = seed_emp(&storage, "020", "Dana Self", "claude-code:sonnet-4");
    transition_employee_lifecycle(
        &storage,
        &deid,
        EmployeeLifecycle::Active,
        Some("active"),
        Some("hr"),
        None,
    )
    .expect("active");

    // 注入一条真实关联阻断遥测事件作为合法 evidence
    record_hook_telemetry_with_storage_best_effort(
        &storage,
        &HookTelemetryEvent {
            kind: "shell_guard_block".to_string(),
            brain_client: "claude-code".to_string(),
            tool_name: "bash".to_string(),
            action_kind: "blocked".to_string(),
            raw_bytes: 64,
            out_bytes: 32,
            saved_bytes: 32,
            est_tokens_saved: 8,
            exit_code: Some(1),
            outcome: "block".to_string(),
            detail: format!("employee={deid} blocked dangerous command"),
        },
    );

    let packet_before = build_self_retro_packet(&storage, &deid, "7d").expect("packet before");
    let real_ref = packet_before
        .evidence_ledger
        .first()
        .map(|e| e.evidence_id.clone())
        .unwrap_or_else(|| "missing".to_string());
    assert_ne!(real_ref, "missing", "expected real evidence item");

    let rec = commit_self_retro(
        &storage,
        &deid,
        &SelfRetroCommitInput {
            window: "7d".to_string(),
            what_went_well: vec!["及时止损".to_string()],
            what_went_wrong: vec!["触发高危拦截".to_string()],
            evidence_refs: vec![real_ref.clone(), "fake-nonexistent-ref-999".to_string()],
            root_causes: vec!["缺少预检".to_string()],
            next_shift_commitments: vec![CommitmentDraft {
                target_category: packet_before
                    .evidence_ledger
                    .first()
                    .map(|e| e.category.clone())
                    .unwrap_or_else(|| "guard_block".to_string()),
                rule_text: "高危命令前必须先跑 dry-run 预检".to_string(),
            }],
        },
    )
    .expect("commit self retro");

    assert_eq!(rec.verified_evidence_refs, vec![real_ref]);
    assert_eq!(
        rec.unverified_evidence_refs,
        vec!["fake-nonexistent-ref-999".to_string()]
    );
    assert!(rec.unverified_claims_count >= 1);

    let block = build_brief_commitment_block(&storage, &deid).expect("brief block");
    assert!(block.len() <= BRIEF_COMMITMENT_MAX_BYTES);
    assert!(block.contains("dry-run"));

    // 通过 MCP body_brief 验证紧凑承诺块注入
    let server = McpServer::with_profile(storage.clone(), McpToolProfile::Core);
    let (is_err, brief_text) = call_mcp(
        &server,
        1,
        "body_brief",
        json!({"query": "值班自检", "employee_id": deid, "budget_tokens": 600}),
    );
    assert!(!is_err, "body_brief failed: {brief_text}");
    assert!(brief_text.contains("dry-run"));

    // 下期拉取 packet 自动产出 commitment_followups
    let packet_after = build_self_retro_packet(&storage, &deid, "7d").expect("packet after");
    assert_eq!(packet_after.commitment_followups.len(), 1);
}

#[test]
fn mcp_rest_and_prometheus_metrics_roundtrip() {
    let (_dir, storage) = open_isolated_storage();
    let deid = seed_emp(&storage, "030", "Eve Ops", "codex:gpt-5");
    let token = Some("secret-rfc40-token".to_string());

    // MCP 4 个新动作（body_handoff + body_governance）
    let mcp = McpServer::with_profile(storage.clone(), McpToolProfile::Ops);
    for (id, tool, args) in [
        (1, "body_handoff", json!({"action": "emp_self_retro", "employee_id": deid, "window": "7d"})),
        (
            2,
            "body_handoff",
            json!({
                "action": "emp_retro_commit",
                "employee_id": deid,
                "window": "7d",
                "what_went_well": ["稳定值班"],
                "next_shift_commitments": [{"target_category": "guard_block", "rule_text": "先检查影响面"}]
            }),
        ),
        (3, "body_governance", json!({"action": "emp_exec_summary", "window": "7d"})),
        (4, "body_governance", json!({"action": "emp_hr_funnel", "window": "7d"})),
    ] {
        let (is_err, text) = call_mcp(&mcp, id, tool, args);
        assert!(!is_err, "{tool} failed: {text}");
        let parsed: Value = serde_json::from_str(&text).expect("valid json output");
        assert!(parsed.is_object());
    }

    // REST 8 个端点验证
    let start = std::time::Instant::now();
    let provider = storage.provider().clone();
    for path in [
        "/api/v1/body/employees/exec-summary",
        "/api/v1/body/employees/hr-funnel",
        "/api/v1/body/employees/self-retro-fleet",
        &format!("/api/v1/body/employees/{deid}/self-retro"),
        &format!("/api/v1/body/employees/{deid}/pip"),
    ] {
        let mut req = make_get(path);
        if let Some(t) = token.as_deref() {
            req.headers
                .insert("authorization".to_string(), format!("Bearer {t}"));
        }
        let resp = WebServer::route_request_arc(&req, provider.clone(), &start, &token);
        assert_eq!(resp.status, StatusCode::OK, "GET {path} failed");
    }

    let post_retro = WebServer::route_request_arc(
        &make_post(
            &format!("/api/v1/body/employees/{deid}/self-retro"),
            token.as_deref(),
            json!({"window": "7d", "what_went_well": ["REST自省"], "next_shift_commitments": []}),
        ),
        provider.clone(),
        &start,
        &token,
    );
    assert_eq!(post_retro.status, StatusCode::OK, "POST self-retro failed");

    let post_pip = WebServer::route_request_arc(
        &make_post(
            &format!("/api/v1/body/employees/{deid}/pip"),
            token.as_deref(),
            json!({"owner": "hr", "reason": "rest pip test", "target_min_kpi": 70.0, "due_days": 14}),
        ),
        provider.clone(),
        &start,
        &token,
    );
    assert_eq!(post_pip.status, StatusCode::OK, "POST pip failed");
    let pip_val: Value = serde_json::from_slice(&post_pip.body).expect("pip json");
    let pip_id = pip_val["data"]["pip_id"].as_str().expect("pip_id");

    let close_pip = WebServer::route_request_arc(
        &make_post(
            &format!("/api/v1/body/employees/{deid}/pip/close"),
            token.as_deref(),
            json!({"pip_id": pip_id, "outcome": "passed", "note": "ok"}),
        ),
        provider.clone(),
        &start,
        &token,
    );
    assert_eq!(close_pip.status, StatusCode::OK, "POST pip/close failed");

    // Prometheus /metrics 导出 4 个新指标
    let metrics = render_flagship_prometheus_metrics(storage.provider().as_ref(), 1.0);
    for metric in [
        "agent_body_emp_self_retro_total",
        "agent_body_emp_commitment_followup_total",
        "agent_body_emp_pip_plan_total",
        "agent_body_emp_exec_brief_total",
    ] {
        assert!(metrics.contains(metric), "missing metric {metric}");
    }
}
