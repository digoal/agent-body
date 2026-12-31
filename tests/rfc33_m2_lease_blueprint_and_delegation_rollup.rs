//! RFC 33 M2 集成测试：
//! 1. 可撤销自治租约（grant / L3 reject / Probation L1 reject / TTL clamp / revoke / pack drift Fail-Closed / risk surfacing）
//! 2. 蓝图→实例批量熔断（dry_run / tenant filter / exclude retired / revoke active leases + optional demote_to_pip）
//! 3. 递归委托子树 KPI 与风险上卷（多级子链聚合 / 环检测 / DELEGATION_CHILD_RISK 上卷）
//! 4. Web REST 端点与 PDP L3 `/etc/shadow` 拦截（含 `/leases/revoke` 先于 `/leases`）

use agent_body::body::employee_delegation_rollup::rollup_delegation_tree;
use agent_body::body::employee_identity::{
    register_employee, switch_employee_role, transition_employee_lifecycle, EmployeeLifecycle,
    RegisterEmployeeInput,
};
use agent_body::body::employee_lease::{
    evaluate_effective_autonomy, evaluate_effective_autonomy_at, grant_autonomy_lease,
    revoke_autonomy_lease, revoke_role_blueprint_instances, BlueprintRevokeInput,
    GrantLeaseInput, LeaseStatus, MAX_LEASE_TTL_SECS, MIN_LEASE_TTL_SECS,
};
use agent_body::body::employee_okr_kpi::collect_employee_risks;
use agent_body::body::employee_shadow::{record_shadow_reconciliation, ShadowProposalInput};
use agent_body::coordination::delegation::{
    issue_delegation_at, DelegationIssueRequest,
};
use agent_body::storage::Storage;
use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::parity_api::try_route_prefixed;
use agent_body::web::WebServer;
use chrono::{Duration, Utc};
use serde_json::json;

fn temp_storage() -> (tempfile::TempDir, Storage) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("rfc33_m2.db");
    let storage = Storage::open(&db).expect("open sqlite storage");
    (dir, storage)
}

fn promote_role_for_test(storage: &Storage, role_id: &str, pack_sha256: &str) {
    let ev = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("rp-{}", uuid::Uuid::new_v4().simple()),
        stream: "fde_role_lifecycle".to_string(),
        event_type: "role_promoted".to_string(),
        source_ext: "test".to_string(),
        entity_id: Some(role_id.to_string()),
        occurred_at: Utc::now().to_rfc3339(),
        payload: json!({
            "role_id": role_id,
            "pack_sha256": pack_sha256,
        }),
        evidence_sha256: String::new(),
        action: None,
    };
    storage
        .provider()
        .event_append("fde_role_lifecycle", &ev)
        .expect("append role_promoted event");
}

fn make_req(method: Method, path: &str, body: serde_json::Value) -> HttpRequest {
    HttpRequest {
        method,
        path: path.to_string(),
        raw_query: String::new(),
        query_params: Default::default(),
        headers: Default::default(),
        body: serde_json::to_vec(&body).expect("json body"),
    }
}

#[test]
fn autonomy_lease_enforces_lifecycle_ttl_revoke_expiry_and_pack_drift_fail_closed() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "pg-dba".into(),
            seq: Some("001".into()),
            display_name: "租约测试员".into(),
            role_id: Some("role-alpha".into()),
            autonomy_tier: Some("L1_AUTONOMIC".into()),
            ..Default::default()
        },
    )
    .expect("register");

    // 1. 默认无租约 -> Fail-Closed 至 L0_OBSERVE
    let initial = evaluate_effective_autonomy(&storage, &emp.deid).expect("initial eval");
    assert_eq!(initial.effective_tier, "L0_OBSERVE");

    // 2. 禁止签发 L3_FORBIDDEN
    let err_l3 = grant_autonomy_lease(
        &storage,
        &emp.deid,
        GrantLeaseInput {
            tier: "L3_FORBIDDEN".into(),
            ttl_secs: 3600,
            ..Default::default()
        },
    );
    assert!(err_l3.is_err(), "L3_FORBIDDEN lease must be rejected");

    // 3. Probation 状态禁止签发 L1_AUTONOMIC
    let err_prob_l1 = grant_autonomy_lease(
        &storage,
        &emp.deid,
        GrantLeaseInput {
            tier: "L1_AUTONOMIC".into(),
            ttl_secs: 3600,
            ..Default::default()
        },
    );
    assert!(err_prob_l1.is_err(), "Probation L1 lease must be rejected");

    // 4. 转正为 Active 后，未 promote 岗位包禁止签发非 L0 租约
    transition_employee_lifecycle(
        &storage,
        &emp.deid,
        EmployeeLifecycle::Active,
        Some("test active"),
        Some("lead"),
        None,
    )
    .expect("activate");

    let err_unpromoted = grant_autonomy_lease(
        &storage,
        &emp.deid,
        GrantLeaseInput {
            tier: "L2_SUPERVISED".into(),
            ttl_secs: 3600,
            ..Default::default()
        },
    );
    assert!(
        err_unpromoted.is_err(),
        "unpromoted role must reject L2_SUPERVISED lease"
    );
    assert!(
        err_unpromoted
            .unwrap_err()
            .to_string()
            .contains("尚未通过 role promote 上岗验收"),
        "expected role promote error message"
    );

    // 岗位包通过 promote 后签发 L1_AUTONOMIC，验证 TTL 下限钳制与脱敏
    promote_role_for_test(&storage, "role-alpha", "sha-role-alpha-v1");

    let short = grant_autonomy_lease(
        &storage,
        &emp.deid,
        GrantLeaseInput {
            tier: "L1_AUTONOMIC".into(),
            ttl_secs: 5,
            scope_note: Some("token=sk-1234567890abcdefghijklmnop".into()),
            granted_by: Some("lead".into()),
            ticket: Some("SEC-101".into()),
        },
    )
    .expect("grant short");
    assert_eq!(short.status, LeaseStatus::Active);
    assert_eq!(short.lease.ttl_secs, MIN_LEASE_TTL_SECS);
    assert!(!short.lease.scope_note.contains("sk-1234567890"));

    // 验证 TTL 上限钳制
    let long = grant_autonomy_lease(
        &storage,
        &emp.deid,
        GrantLeaseInput {
            tier: "L2_SUPERVISED".into(),
            ttl_secs: 99_999_999,
            ..Default::default()
        },
    )
    .expect("grant long");
    assert_eq!(long.lease.ttl_secs, MAX_LEASE_TTL_SECS);

    // 验证时间过期 -> Fail-Closed 至 L0_OBSERVE
    let future = Utc::now() + Duration::seconds(MAX_LEASE_TTL_SECS + 10);
    let expired_eval =
        evaluate_effective_autonomy_at(&storage, &emp.deid, future).expect("expired eval");
    assert_eq!(expired_eval.effective_tier, "L0_OBSERVE");
    assert_eq!(
        expired_eval.latest_lease.as_ref().map(|v| v.status),
        Some(LeaseStatus::Expired)
    );

    // 5. 撤销最新有效租约后回落（前一条 short 仍有效 -> 再撤销 short -> 回落 L0_OBSERVE）
    let rev_long = revoke_autonomy_lease(
        &storage,
        &emp.deid,
        Some(&long.lease.lease_id),
        Some("manual test"),
        Some("sec"),
    )
    .expect("revoke long");
    assert_eq!(rev_long.status, LeaseStatus::Revoked);

    // 6. 岗位切换造成 pack_drift -> Fail-Closed 至 L0_OBSERVE 且触发 LEASE_PACK_DRIFT 风险
    switch_employee_role(
        &storage,
        &emp.deid,
        "role-beta",
        Some("rotate"),
        Some("ops"),
        false,
    )
    .expect("switch role");
    let drifted = evaluate_effective_autonomy(&storage, &emp.deid).expect("drifted eval");
    assert_eq!(drifted.effective_tier, "L0_OBSERVE");
    assert!(drifted
        .leases
        .iter()
        .any(|v| v.status == LeaseStatus::PackDrift));

    let risks = collect_employee_risks(&storage, &emp.deid, None, None).expect("risks");
    assert!(
        risks.iter().any(|r| r.category == "LEASE_PACK_DRIFT"),
        "expected LEASE_PACK_DRIFT in {risks:?}"
    );
}

#[test]
fn blueprint_revoke_supports_dry_run_tenant_filter_retired_exclusion_and_pip_demotion() {
    let (_tmp, storage) = temp_storage();

    let e1 = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "dba".into(),
            seq: Some("001".into()),
            display_name: "ACME-1".into(),
            role_id: Some("pg-dba".into()),
            ..Default::default()
        },
    )
    .expect("e1");
    let e2 = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "beta".into(),
            role_family: "dba".into(),
            seq: Some("001".into()),
            display_name: "BETA-1".into(),
            role_id: Some("pg-dba".into()),
            ..Default::default()
        },
    )
    .expect("e2");
    let e3 = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "dba".into(),
            seq: Some("002".into()),
            display_name: "ACME-RETIRED".into(),
            role_id: Some("pg-dba".into()),
            ..Default::default()
        },
    )
    .expect("e3");

    promote_role_for_test(&storage, "pg-dba", "sha-pg-dba-v1");
    transition_employee_lifecycle(&storage, &e1.deid, EmployeeLifecycle::Active, None, None, None)
        .expect("e1 active");
    transition_employee_lifecycle(&storage, &e2.deid, EmployeeLifecycle::Active, None, None, None)
        .expect("e2 active");
    transition_employee_lifecycle(&storage, &e3.deid, EmployeeLifecycle::Retired, None, None, None)
        .expect("e3 retired");

    grant_autonomy_lease(
        &storage,
        &e1.deid,
        GrantLeaseInput {
            tier: "L1_AUTONOMIC".into(),
            ttl_secs: 3600,
            ..Default::default()
        },
    )
    .expect("lease e1");
    grant_autonomy_lease(
        &storage,
        &e2.deid,
        GrantLeaseInput {
            tier: "L1_AUTONOMIC".into(),
            ttl_secs: 3600,
            ..Default::default()
        },
    )
    .expect("lease e2");

    // dry_run 仅统计 acme 且排除 retired
    let dry = revoke_role_blueprint_instances(
        &storage,
        BlueprintRevokeInput {
            role_id: "pg-dba".into(),
            tenant_filter: Some("acme".into()),
            dry_run: true,
            demote_to_pip: true,
            ..Default::default()
        },
    )
    .expect("dry run");
    assert_eq!(dry.matched_count, 1);
    assert_eq!(dry.revoked_lease_count, 1);
    assert_eq!(dry.demoted_count, 1);
    assert!(dry.event_id.is_none());
    // 确认 dry_run 未修改状态
    assert_eq!(
        evaluate_effective_autonomy(&storage, &e1.deid)
            .expect("e1 eval")
            .effective_tier,
        "L1_AUTONOMIC"
    );

    // 实际执行熔断 + 降级 PIP
    let real = revoke_role_blueprint_instances(
        &storage,
        BlueprintRevokeInput {
            role_id: "pg-dba".into(),
            tenant_filter: Some("acme".into()),
            reason: Some("CVE emergency".into()),
            actor: Some("sec-lead".into()),
            ticket: Some("INC-999".into()),
            dry_run: false,
            demote_to_pip: true,
            ..Default::default()
        },
    )
    .expect("apply revoke");
    assert_eq!(real.matched_count, 1);
    assert_eq!(real.revoked_lease_count, 1);
    assert_eq!(real.demoted_count, 1);
    assert!(real.event_id.is_some());

    // acme 员工已回落 L0_OBSERVE，beta 不受影响；且 Revoked 租约 remaining_secs == 0
    let e1_after = evaluate_effective_autonomy(&storage, &e1.deid).expect("e1 after");
    assert_eq!(e1_after.effective_tier, "L0_OBSERVE");
    assert_eq!(e1_after.latest_lease.as_ref().expect("latest").remaining_secs, 0);
    assert!(matches!(
        agent_body::body::employee_lease::check_bound_employee_lease_gate(
            &storage,
            Some(&e1.deid),
            "write_file",
            true,
        ),
        agent_body::body::employee_lease::EmployeeLeaseGateOutcome::Deny {
            code: "EMPLOYEE_LEASE_DENY",
            ..
        }
    ));
    assert!(matches!(
        agent_body::body::employee_lease::check_bound_employee_lease_gate(
            &storage,
            Some(&e2.deid),
            "write_file",
            true,
        ),
        agent_body::body::employee_lease::EmployeeLeaseGateOutcome::Allow { .. }
    ));
    assert_eq!(
        evaluate_effective_autonomy(&storage, &e2.deid)
            .expect("e2 after")
            .effective_tier,
        "L1_AUTONOMIC"
    );
}

#[test]
fn delegation_rollup_aggregates_subtree_detects_cycles_and_surfaces_risk() {
    let (_tmp, storage) = temp_storage();

    let root = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "lead".into(),
            seq: Some("001".into()),
            display_name: "Root Lead".into(),
            ..Default::default()
        },
    )
    .expect("root");
    let child = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "worker".into(),
            seq: Some("001".into()),
            display_name: "Child Worker".into(),
            ..Default::default()
        },
    )
    .expect("child");

    // 给子员工记录一条影子越权违规
    record_shadow_reconciliation(
        &storage,
        &child.deid,
        ShadowProposalInput {
            case_ref: "CASE-RISK-1".into(),
            proposed_action: "drop_table".into(),
            policy_breach: true,
            ..Default::default()
        },
    )
    .expect("shadow breach");

    let now = Utc::now().timestamp();
    // root -> child
    issue_delegation_at(
        &storage,
        &DelegationIssueRequest {
            parent_contract_id: None,
            parent_agent: root.deid.clone(),
            child_agent: child.deid.clone(),
            allowed_tools: vec!["read_file".into()],
            allowed_paths: vec!["/tmp".into()],
            acceptance_criteria: "ok".into(),
            ttl_secs: 3600,
        },
        "test-client",
        now,
    )
    .expect("d1");
    // child -> root (人工构造环)
    issue_delegation_at(
        &storage,
        &DelegationIssueRequest {
            parent_contract_id: None,
            parent_agent: child.deid.clone(),
            child_agent: root.deid.clone(),
            allowed_tools: vec!["read_file".into()],
            allowed_paths: vec!["/tmp".into()],
            acceptance_criteria: "cycle".into(),
            ttl_secs: 3600,
        },
        "test-client",
        now,
    )
    .expect("d2");

    let report = rollup_delegation_tree(&storage, &root.deid, None, None, 8).expect("rollup");
    assert!(report.cycle_detected, "expected cycle_detected=true");
    assert_eq!(report.total_contracts, 2);
    assert!(
        report
            .propagated_risks
            .iter()
            .any(|r| r.contains("策略越权")),
        "expected shadow policy breach propagated: {:?}",
        report.propagated_risks
    );

    let risks = collect_employee_risks(&storage, &root.deid, None, None).expect("root risks");
    assert!(
        risks.iter().any(|r| r.category == "DELEGATION_CHILD_RISK"),
        "expected DELEGATION_CHILD_RISK in {risks:?}"
    );
}

#[test]
fn rest_routes_and_pdp_block_l3_targets_for_leases_and_blueprint_revoke() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "dba".into(),
            seq: Some("001".into()),
            display_name: "REST Tester".into(),
            role_id: Some("pg-dba".into()),
            ..Default::default()
        },
    )
    .expect("register");

    promote_role_for_test(&storage, "pg-dba", "sha-pg-dba-v1");
    let auth: Option<String> = None;

    // POST /leases
    let r_grant = try_route_prefixed(
        &make_req(
            Method::Post,
            &format!("/api/v1/body/employees/{}/leases", emp.deid),
            json!({ "tier": "L2_SUPERVISED", "ttl_secs": 3600 }),
        ),
        &storage,
        &auth,
    )
    .expect("route grant");
    assert_eq!(r_grant.status, StatusCode::OK);

    // GET /leases
    let r_get = try_route_prefixed(
        &make_req(
            Method::Get,
            &format!("/api/v1/body/employees/{}/leases", emp.deid),
            json!({}),
        ),
        &storage,
        &auth,
    )
    .expect("route get");
    assert_eq!(r_get.status, StatusCode::OK);

    // POST /leases/revoke (must match before /leases)
    let r_rev = try_route_prefixed(
        &make_req(
            Method::Post,
            &format!("/api/v1/body/employees/{}/leases/revoke", emp.deid),
            json!({ "reason": "rest revoke" }),
        ),
        &storage,
        &auth,
    )
    .expect("route revoke");
    assert_eq!(r_rev.status, StatusCode::OK);

    // GET /delegation-rollup
    let r_rollup = try_route_prefixed(
        &make_req(
            Method::Get,
            &format!("/api/v1/body/employees/{}/delegation-rollup", emp.deid),
            json!({}),
        ),
        &storage,
        &auth,
    )
    .expect("route rollup");
    assert_eq!(r_rollup.status, StatusCode::OK);

    // POST /roles/:id/revoke-blueprint
    let r_bp = try_route_prefixed(
        &make_req(
            Method::Post,
            "/api/v1/body/roles/pg-dba/revoke-blueprint",
            json!({ "dry_run": true }),
        ),
        &storage,
        &auth,
    )
    .expect("route blueprint revoke");
    assert_eq!(r_bp.status, StatusCode::OK);

    // PDP L3 拦截校验
    let encoded = urlencoding::encode(&emp.deid);
    let start = std::time::Instant::now();
    for (path, body) in [
        (
            format!("/api/v1/body/employees/{encoded}/leases"),
            json!({ "target": "/etc/shadow", "tier": "L2_SUPERVISED", "ttl_secs": 3600 }),
        ),
        (
            format!("/api/v1/body/employees/{encoded}/leases/revoke"),
            json!({ "target": "/etc/shadow", "reason": "probe" }),
        ),
        (
            "/api/v1/body/roles/pg-dba/revoke-blueprint".to_string(),
            json!({ "pack_dir": "/etc/shadow", "dry_run": true }),
        ),
    ] {
        let req = make_req(Method::Post, &path, body);
        let resp = WebServer::route_request_storage_with_policy_and_port(
            &req,
            storage.clone(),
            &start,
            &auth,
            false,
            Some(8765),
        );
        assert_eq!(resp.status, StatusCode::FORBIDDEN, "expected 403 for {path}");
    }
}
