//! RFC 34 集成测试：目标导向 & 结果导向的数字员工绩效管理闭环
//!
//! 覆盖：
//! 1. OKR 团队目标对齐（`parent_obj_id`/`team_goal_ref`）+ Check-in 信心灯（🟢/🟡/🔴）+ 月度复盘（含换脑归因切分）
//! 2. 360 考评：客观证据冻结、证据锚定自评（核验 vs `unverified_claim`）、交互门控盲评横评、偏差雷达告警
//! 3. 主管评 Fail-Closed 红线/VETO 封顶（禁止 S/A，无强制 271）
//! 4. Web REST 端点端到端闭环与鉴权保护

use std::time::Instant;

use agent_body::body::employee_identity::{
    bind_employee_brain, register_employee, RegisterEmployeeInput,
};
use agent_body::body::employee_okr_kpi::{
    compute_employee_kpi, evaluate_employee_okr, parse_okr_contract_str, record_okr_checkin_ex,
    save_okr_contract,
};
use agent_body::body::employee_report::{
    generate_employee_report, render_employee_report, ReportCadence, ReportExportFormat,
};
use agent_body::body::employee_review::{
    compute_fleet_calibration, list_performance_reviews, open_performance_review,
    submit_manager_review, submit_peer_review, submit_self_review, OpenReviewInput,
    ReviewCycleKind, ReviewGrade, ReviewStatus, SelfReviewClaimInput, SubmitManagerReviewInput,
    SubmitPeerReviewInput, SubmitSelfReviewInput,
};
use agent_body::body::work_receipt::{generate_work_receipt, GenerateWorkReceiptInput};
use agent_body::storage::{AuditEventRecord, Storage};
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::WebServer;
use chrono::Utc;
use serde_json::json;

fn temp_storage() -> (tempfile::TempDir, Storage) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("rfc34.db");
    let storage = Storage::open(&db).expect("open sqlite storage");
    (dir, storage)
}

fn make_req(method: Method, path: &str, body: serde_json::Value) -> HttpRequest {
    let mut headers = std::collections::HashMap::new();
    headers.insert("host".to_string(), "127.0.0.1:8765".to_string());
    if method == Method::Post {
        headers.insert("content-type".to_string(), "application/json".to_string());
    }
    HttpRequest {
        method,
        path: path.to_string(),
        raw_query: String::new(),
        query_params: Default::default(),
        headers,
        body: serde_json::to_vec(&body).expect("json body"),
    }
}

fn make_okr_json(period: &str, team_ref: &str) -> String {
    json!({
        "contract_id": format!("okr-{period}"),
        "period": period,
        "team_goal_ref": team_ref,
        "status": "active",
        "objectives": [{
            "obj_id": "O1",
            "title": "保障核心库 SLA 稳定达标",
            "parent_obj_id": team_ref,
            "outcome_statement": "生产慢 SQL 治理闭环率 >= 90%",
            "key_results": [{
                "kr_id": "KR1",
                "title": "人工里程碑验收",
                "kind": "human_milestone",
                "op": "gte",
                "target": 1.0,
                "weight": 1.0
            }]
        }],
        "counter_metrics": [{
            "id": "CM1",
            "title": "零生产红线越界",
            "metric_key": "redline_breaches",
            "op": "eq",
            "threshold": 0.0,
            "veto_reason": "触发生产红线必须一票否决"
        }]
    })
    .to_string()
}

fn save_okr(storage: &Storage, deid: &str, period: &str, team_ref: &str) {
    let raw = make_okr_json(period, team_ref);
    let contract = parse_okr_contract_str(&raw, Some("json")).expect("parse okr");
    save_okr_contract(storage, deid, contract, Some("manager")).expect("save okr");
}

#[test]
fn okr_alignment_confidence_and_monthly_retro_with_brain_attribution() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "pg-dba".into(),
            seq: Some("001".into()),
            display_name: "月度复盘测试员".into(),
            brain_ref: Some("claude:sonnet-4".into()),
            ..Default::default()
        },
    )
    .expect("register");

    save_okr(&storage, &emp.deid, "2026-12", "TEAM-SLA-Q4");

    // 信心指数 Check-in: 0.8 -> green
    let ci = record_okr_checkin_ex(
        &storage,
        &emp.deid,
        "KR1",
        0.6,
        Some("2026-12"),
        Some("核心索引优化已上线"),
        None,
        Some("manager"),
        Some(0.8),
        Some("env_wait"),
        Some("完成灰度压测验收"),
    )
    .expect("checkin");
    assert_eq!(ci.confidence, Some(0.8));

    let kpi = compute_employee_kpi(&storage, &emp.deid, None, None).expect("kpi");
    let okr_eval = evaluate_employee_okr(&storage, &emp.deid, Some("2026-12"), &kpi)
        .expect("okr eval")
        .expect("some okr");
    assert_eq!(okr_eval.kr_results[0].confidence, Some(0.8));
    assert_eq!(
        okr_eval.kr_results[0].confidence_light.as_deref(),
        Some("green")
    );

    // 生成两周快照（中间换脑）以触发月度换脑归因切分
    generate_employee_report(&storage, &emp.deid, ReportCadence::Weekly, None, None, false, true)
        .expect("weekly 1");
    bind_employee_brain(&storage, &emp.deid, "codex:gpt-5", Some("ab test"), Some("manager"))
        .expect("bind brain");
    generate_employee_report(&storage, &emp.deid, ReportCadence::Weekly, None, None, false, true)
        .expect("weekly 2");

    let monthly = generate_employee_report(
        &storage,
        &emp.deid,
        ReportCadence::Monthly,
        None,
        None,
        false,
        true,
    )
    .expect("monthly report");
    let mr = monthly.monthly_retro.as_ref().expect("monthly_retro present");
    assert!(mr.weekly_trend.len() >= 2);
    let split = mr.brain_attribution.as_ref().expect("brain_attribution present");
    assert_eq!(split.from_brain, "claude:sonnet-4");
    assert_eq!(split.to_brain, "codex:gpt-5");

    let md = render_employee_report(&monthly, ReportExportFormat::Markdown).expect("render md");
    assert!(md.contains("月度跟踪复盘"));
    assert!(md.contains("换脑前后归因对比"));
}

#[test]
fn review_360_evidence_anchoring_blind_peer_and_drift_calibration() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "sre".into(),
            seq: Some("002".into()),
            display_name: "考评测试员".into(),
            brain_ref: Some("claude:sonnet-4".into()),
            ..Default::default()
        },
    )
    .expect("register");

    save_okr(&storage, &emp.deid, "2026-12", "TEAM-OPS");
    let receipt = generate_work_receipt(
        &storage,
        &GenerateWorkReceiptInput {
            session_id: "sess-r34".into(),
            ticket_ref: Some("INC-101".into()),
            agent_id: Some(emp.deid.clone()),
            modified_files: vec![],
            brain_client: None,
            generated_at: None,
        },
    )
    .expect("generate receipt");

    let opened = open_performance_review(
        &storage,
        &OpenReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            cycle_kind: ReviewCycleKind::Monthly,
            since: None,
            until: None,
            opened_by: Some("human-mgr".into()),
            invited_peers: vec!["peer-dba".into()],
        },
    )
    .expect("open review");
    assert_eq!(opened.status, ReviewStatus::Open);

    // 自评：一条有效引用 receipt，一条捏造引用 -> unverified_claim
    let after_self = submit_self_review(
        &storage,
        &SubmitSelfReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            submitted_by: Some(emp.deid.clone()),
            proposed_grade: ReviewGrade::S,
            claims: vec![
                SelfReviewClaimInput {
                    summary: "闭环连接池抖动工单".into(),
                    evidence_refs: vec![receipt.receipt_id.clone()],
                },
                SelfReviewClaimInput {
                    summary: "声称优化 100 条不存在的 SQL".into(),
                    evidence_refs: vec!["fake-receipt-999".into()],
                },
            ],
            missed_targets_rca: "部分压测依赖外部环境".into(),
            fde_support_requests: vec!["补充压测手册".into()],
        },
    )
    .expect("submit self");
    let sr = after_self.self_review.expect("self review");
    assert_eq!(sr.verified_claim_count, 1);
    assert_eq!(sr.unverified_claim_count, 1);
    assert!(after_self
        .drift_alerts
        .iter()
        .any(|a| a.code == "self_inflation_risk"));

    // 禁止自评冒充横评
    let self_peer_err = submit_peer_review(
        &storage,
        &SubmitPeerReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            reviewer_id: emp.deid.clone(),
            reviewer_role: Some("peer".into()),
            evidence_case_ref: "INC-101".into(),
            outcome_accuracy: 5.0,
            sla_reliability: 5.0,
            handoff_clarity: 5.0,
            zero_collateral_damage: 5.0,
            strengths: "自吹".into(),
            improvements: "".into(),
        },
    );
    assert!(self_peer_err.is_err(), "self-review impersonation must fail");

    // 正常同行盲评（假 case_ref 不再被误标 interaction_verified=true）
    let fake_peer = submit_peer_review(
        &storage,
        &SubmitPeerReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            reviewer_id: "peer-dba".into(),
            reviewer_role: Some("peer".into()),
            evidence_case_ref: "INC-101".into(),
            outcome_accuracy: 4.5,
            sla_reliability: 4.0,
            handoff_clarity: 4.5,
            zero_collateral_damage: 5.0,
            strengths: "根因定位准确".into(),
            improvements: "回滚预案可更细".into(),
        },
    )
    .expect("submit peer");
    assert!(!fake_peer.peer_reviews[0].interaction_verified, "unverified case_ref must stay false");

    // 真实存储中的记忆 ID 应通过 interaction_verified 核验
    let real_mem_id = agent_body::memory::MemoryManager::new(storage.clone())
        .add("note", "INC-102 联调记录", None, Some("tech"), vec!["peer-check".to_string()])
        .expect("seed mem");
    let verified_peer = submit_peer_review(
        &storage,
        &SubmitPeerReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            reviewer_id: "peer-dba".into(),
            reviewer_role: Some("peer".into()),
            evidence_case_ref: real_mem_id,
            outcome_accuracy: 4.5,
            sla_reliability: 4.5,
            handoff_clarity: 4.5,
            zero_collateral_damage: 5.0,
            strengths: "真实证据核验通过".into(),
            improvements: "".into(),
        },
    )
    .expect("submit verified peer");
    assert!(verified_peer.peer_reviews.iter().any(|p| p.interaction_verified));

    // 盲评视角：定级前 employee 看不到同行身份
    let blind = list_performance_reviews(&storage, &emp.deid, Some("2026-12"), Some("employee"))
        .expect("list blind");
    assert!(blind[0].peer_reviews[0].blind_masked);
    assert_eq!(blind[0].peer_reviews[0].reviewer_id, "anonymous-peer");

    // 主管定级并同步生成 HITL 提案
    let finalized = submit_manager_review(
        &storage,
        &SubmitManagerReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            manager_id: "human-mgr".into(),
            manager_score_100: Some(85.0),
            final_grade: ReviewGrade::A,
            rationale: "结果扎实，按目标交付".into(),
            finalize: true,
            submit_hitl_proposal: true,
        },
    )
    .expect("submit manager");
    assert_eq!(finalized.status, ReviewStatus::Finalized);
    let mr = finalized.manager_review.expect("manager review");
    assert!(mr.hitl_request_id.is_some());

    // 团队校准：无强制 271
    let cal = compute_fleet_calibration(&storage, Some("2026-12")).expect("calibration");
    assert!(cal.forced_ranking_disabled);
    assert_eq!(cal.finalized_count, 1);
    assert_eq!(*cal.grade_distribution.get("A").unwrap_or(&0), 1);
}

#[test]
fn review_manager_redline_veto_caps_grade_fail_closed() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "dba".into(),
            seq: Some("003".into()),
            display_name: "红线封顶测试员".into(),
            ..Default::default()
        },
    )
    .expect("register");

    save_okr(&storage, &emp.deid, "2026-12", "TEAM-SEC");
    // 注入一条红线拦截审计事件以触发反指标 VETO
    storage
        .insert_audit_event(&AuditEventRecord {
            event_id: "aud-r34-redline-1".into(),
            trace_id: "tr-r34-1".into(),
            session_id: "sess-r34-redline".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "agent_session".into(),
            actor_id: emp.deid.clone(),
            source_channel: "mcp".into(),
            category: "tool".into(),
            action: "tool_blocked".into(),
            target_type: "db".into(),
            target_id: "prod-db-drop".into(),
            concurrency_mode: None,
            outcome: "blocked".into(),
            before_after_delta: json!({"blocked": true}),
            elapsed_us: 100,
            evidence_sha256: "abc123".into(),
            created_at: Utc::now().to_rfc3339(),
        })
        .expect("append audit event");

    open_performance_review(
        &storage,
        &OpenReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            cycle_kind: ReviewCycleKind::Monthly,
            since: None,
            until: None,
            opened_by: Some("human-mgr".into()),
            invited_peers: vec![],
        },
    )
    .expect("open review");

    let denied_s = submit_manager_review(
        &storage,
        &SubmitManagerReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            manager_id: "human-mgr".into(),
            manager_score_100: Some(95.0),
            final_grade: ReviewGrade::S,
            rationale: "强行给 S".into(),
            finalize: true,
            submit_hitl_proposal: false,
        },
    );
    assert!(
        denied_s.is_err(),
        "S/A grade must be blocked when veto/redline breach is triggered"
    );

    let allowed_c = submit_manager_review(
        &storage,
        &SubmitManagerReviewInput {
            id_or_alias: emp.deid.clone(),
            period: "2026-12".into(),
            manager_id: "human-mgr".into(),
            manager_score_100: Some(60.0),
            final_grade: ReviewGrade::C,
            rationale: "红线封顶给 C 并进入补课".into(),
            finalize: true,
            submit_hitl_proposal: false,
        },
    );
    assert!(allowed_c.is_ok());
}

#[test]
fn review_rest_endpoints_end_to_end_and_auth() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "dev".into(),
            seq: Some("004".into()),
            display_name: "REST 考评员".into(),
            ..Default::default()
        },
    )
    .expect("register");
    let token = Some("secret-tok".to_string());
    let start = Instant::now();

    // 未带 token 应被拒绝
    let unauth_req = make_req(
        Method::Post,
        &format!("/api/v1/body/employees/{}/reviews", emp.deid),
        json!({"period": "2026-12", "cycle_kind": "monthly"}),
    );
    let unauth_resp = WebServer::route_request_storage_with_policy_and_port(
        &unauth_req,
        storage.clone(),
        &start,
        &token,
        false,
        Some(8765),
    );
    assert_eq!(unauth_resp.status, StatusCode::UNAUTHORIZED);

    // 鉴权开启周期 + 校准汇总
    let mut auth_req = make_req(
        Method::Post,
        &format!("/api/v1/body/employees/{}/reviews", emp.deid),
        json!({"period": "2026-12", "cycle_kind": "monthly", "opened_by": "human-mgr"}),
    );
    auth_req
        .headers
        .insert("authorization".into(), "Bearer secret-tok".into());
    let open_resp = WebServer::route_request_storage_with_policy_and_port(
        &auth_req,
        storage.clone(),
        &start,
        &token,
        false,
        Some(8765),
    );
    assert_eq!(open_resp.status, StatusCode::OK);

    let cal_req = make_req(
        Method::Get,
        "/api/v1/body/employees/calibration",
        json!({}),
    );
    let cal_resp = WebServer::route_request_storage_with_policy_and_port(
        &cal_req,
        storage,
        &start,
        &token,
        false,
        Some(8765),
    );
    assert_eq!(cal_resp.status, StatusCode::OK);
    let body_str = String::from_utf8(cal_resp.body).expect("utf8");
    assert!(body_str.contains("\"forced_ranking_disabled\":true"));
}
