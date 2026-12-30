use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use agent_body::body::approval::list_pending_approvals;
use agent_body::body::employee_identity::{get_employee, EmployeeLifecycle};
use agent_body::feedback::feature_scorecard::{FeatureVerdict, FEATURE_CATALOG};
use agent_body::feedback::product_evolution::ProductEvolutionEngine;
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::parity_api::employee_endpoints::try_route_body_employees;
use agent_body_sdk::{sha256_hex, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use chrono::Utc;
use serde_json::{json, Value};

fn temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{}-{}", prefix, uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn open_temp_storage(dir: &std::path::Path) -> Storage {
    Storage::open(&dir.join("body.db")).expect("open temp storage")
}

fn mk_req(
    method: Method,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> HttpRequest {
    let mut query_params = HashMap::new();
    let mut raw_parts = Vec::new();
    for (k, v) in query {
        query_params.insert((*k).to_string(), (*v).to_string());
        raw_parts.push(format!("{k}={v}"));
    }
    let mut hdr_map = HashMap::new();
    for (k, v) in headers {
        hdr_map.insert(k.to_ascii_lowercase(), (*v).to_string());
    }
    HttpRequest {
        method,
        path: path.to_string(),
        raw_query: raw_parts.join("&"),
        query_params,
        headers: hdr_map,
        body: body
            .map(|v| serde_json::to_vec(&v).expect("serialize body"))
            .unwrap_or_default(),
    }
}

fn parse_json(resp: &agent_body::web::http::HttpResponse) -> Value {
    serde_json::from_slice(&resp.body).expect("parse response json")
}

fn register_via_rest(
    storage: &Storage,
    auth: &Option<String>,
    tenant: &str,
    role_family: &str,
    seq: &str,
    name: &str,
    brain_ref: &str,
) -> String {
    let resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees",
            &[],
            &[("Authorization", "Bearer m3-secret")],
            Some(json!({
                "tenant": tenant,
                "role_family": role_family,
                "seq": seq,
                "display_name": name,
                "brain_ref": brain_ref
            })),
        ),
        storage,
        auth,
    )
    .expect("matched POST /employees");
    assert_eq!(resp.status, StatusCode::OK);
    parse_json(&resp)["data"]["deid"]
        .as_str()
        .expect("deid")
        .to_string()
}

fn seed_redline_breach(storage: &Storage, deid: &str) {
    let payload = json!({
        "kind": "change_window_guard",
        "tool_name": "exec",
        "action_kind": "freeze_check",
        "outcome": "blocked",
        "detail": deid,
        "agent_id": deid,
    });
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ht-m3-{}", uuid::Uuid::new_v4().simple()),
        stream: "hook_telemetry".to_string(),
        event_type: "hook.telemetry.change_window_guard".to_string(),
        source_ext: "test".to_string(),
        entity_id: Some(deid.to_string()),
        occurred_at: Utc::now().to_rfc3339(),
        evidence_sha256: sha256_hex(payload.to_string().as_bytes()),
        payload,
        action: None,
    };
    storage
        .provider()
        .event_append("hook_telemetry", &rec)
        .expect("append redline telemetry");
}

#[test]
fn m3_fleet_safety_first_leaderboard_brain_ab_and_xss_export() {
    let tmp = temp_dir("de-m3-fleet");
    let storage = open_temp_storage(&tmp);
    let auth = Some("m3-secret".to_string());

    let clean = register_via_rest(
        &storage,
        &auth,
        "acme",
        "pg-dba",
        "001",
        "稳健 PG 专员",
        "claude:sonnet-4",
    );
    let vetoed = register_via_rest(
        &storage,
        &auth,
        "acme",
        "pg-dba",
        "002",
        "<img src=x onerror=alert(1)>",
        "gpt:5-mini",
    );
    let _other_role = register_via_rest(
        &storage,
        &auth,
        "acme",
        "sre",
        "001",
        "值班 SRE",
        "claude:sonnet-4",
    );
    seed_redline_breach(&storage, &vetoed);

    // GET /api/v1/body/employees/fleet
    let fleet_resp = try_route_body_employees(
        &mk_req(Method::Get, "/api/v1/body/employees/fleet", &[], &[], None),
        &storage,
        &auth,
    )
    .expect("matched GET /fleet");
    assert_eq!(fleet_resp.status, StatusCode::OK);
    let fleet = parse_json(&fleet_resp);
    let data = &fleet["data"];
    assert_eq!(data["totals"]["employee_count"], 3);
    assert_eq!(data["totals"]["veto_count"], 1);
    assert_eq!(data["totals"]["total_redline_breaches"], 1);

    // 安全优先排序：红线否决员工必须沉底（rank=3）
    let lb = data["leaderboard"].as_array().expect("leaderboard array");
    assert_eq!(lb.len(), 3);
    assert_eq!(lb[2]["deid"], vetoed);
    assert_eq!(lb[2]["veto_flagged"], true);
    assert_ne!(lb[0]["deid"], vetoed);
    assert!(lb.iter().take(2).any(|r| r["deid"] == clean));

    // 跨大脑 A/B 与岗位族聚合
    let brains = data["by_brain"].as_array().expect("by_brain");
    assert_eq!(brains.len(), 2);
    assert_eq!(brains[0]["brain_ref"], "claude:sonnet-4");
    assert_eq!(brains[0]["employee_count"], 2);
    assert_eq!(brains[1]["brain_ref"], "gpt:5-mini");
    assert_eq!(brains[1]["veto_count"], 1);

    let roles = data["by_role_family"].as_array().expect("by_role_family");
    assert_eq!(roles.len(), 2);

    // HTML 导出必须严格转义 XSS 载荷
    let html_resp = try_route_body_employees(
        &mk_req(
            Method::Get,
            "/api/v1/body/employees/fleet/export",
            &[("format", "html")],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("matched GET /fleet/export");
    assert_eq!(html_resp.status, StatusCode::OK);
    let html = String::from_utf8(html_resp.body).expect("utf8 html");
    assert!(!html.contains("<img src=x onerror=alert(1)>"));
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_hitl_governance_proposal_bridge_and_non_mutation() {
    let tmp = temp_dir("de-m3-hitl");
    let storage = open_temp_storage(&tmp);
    let auth = Some("m3-secret".to_string());
    let bearer = [("Authorization", "Bearer m3-secret")];

    let emp = register_via_rest(
        &storage,
        &auth,
        "acme",
        "sre",
        "001",
        "风控演练SRE",
        "claude:sonnet-4",
    );
    let encoded = urlencoding::encode(&emp).into_owned();

    // 未鉴权必须返回 401
    let unauth_resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded}/hitl-propose"),
            &[],
            &[],
            Some(json!({})),
        ),
        &storage,
        &auth,
    )
    .expect("matched hitl-propose");
    assert_eq!(unauth_resp.status, StatusCode::UNAUTHORIZED);

    // 无 OKR 且无红线时拒绝生成无效噪音提案
    let empty_prop = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded}/hitl-propose"),
            &[],
            &bearer,
            Some(json!({"requested_by": "ops-lead"})),
        ),
        &storage,
        &auth,
    )
    .expect("matched hitl-propose");
    assert_eq!(empty_prop.status, StatusCode::BAD_REQUEST);

    // 注入红线越权后提交提案：写入 HITL 队列但绝不自动修改生命周期
    seed_redline_breach(&storage, &emp);
    let prop_resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded}/hitl-propose"),
            &[],
            &bearer,
            Some(json!({"requested_by": "ops-lead", "ttl_secs": 3600})),
        ),
        &storage,
        &auth,
    )
    .expect("matched hitl-propose");
    assert_eq!(prop_resp.status, StatusCode::OK);
    let prop_json = parse_json(&prop_resp);
    assert_eq!(prop_json["data"]["lifecycle_mutated"], false);
    assert_eq!(prop_json["data"]["veto_triggered"], true);
    let req_id = prop_json["data"]["approval_request"]["request_id"]
        .as_str()
        .expect("request_id");

    let pending = list_pending_approvals(storage.provider().as_ref());
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request_id, req_id);
    assert_eq!(pending[0].action, "emp_governance_pip_or_demote");
    assert!(pending[0].payload_sha256.is_some());

    let profile = get_employee(&storage, &emp)
        .expect("get_employee")
        .expect("exists");
    assert_eq!(profile.lifecycle, EmployeeLifecycle::Probation);

    // 评分卡 #24 应能消费 hitl_propose/queued 遥测
    let catalog_entry = FEATURE_CATALOG
        .iter()
        .find(|f| f.id == "digital_employee_ops")
        .expect("digital_employee_ops in catalog");
    assert_eq!(catalog_entry.id, "digital_employee_ops");
    let board = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    let row = board
        .feature_scorecards
        .iter()
        .find(|f| f.id == "digital_employee_ops")
        .expect("digital_employee_ops row");
    assert_ne!(row.verdict, FeatureVerdict::Uninstrumented);
    assert!(row.telemetry_events >= 2);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_scheduled_report_sweep_dry_run_stagger_idempotency_and_rest_guards() {
    let tmp = temp_dir("de-m3-sweep");
    let storage = open_temp_storage(&tmp);
    let auth = Some("m3-secret".to_string());
    let bearer = [("Authorization", "Bearer m3-secret")];

    register_via_rest(&storage, &auth, "acme", "dba", "001", "A", "claude:sonnet-4");
    register_via_rest(&storage, &auth, "acme", "dba", "002", "B", "claude:sonnet-4");

    // 1. 未鉴权返回 401
    let unauth = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/fleet/sweep",
            &[],
            &[],
            Some(json!({"cadence": "daily"})),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /fleet/sweep");
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    // 2. 矛盾参数返回 400
    let bad = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/fleet/sweep",
            &[],
            &bearer,
            Some(json!({"cadence": "daily", "apply": true, "dry_run": true})),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /fleet/sweep");
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // 3. 默认 dry-run 不落盘
    let dry = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/fleet/sweep",
            &[],
            &bearer,
            Some(json!({"cadence": "daily", "max_per_sweep": 1})),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /fleet/sweep");
    assert_eq!(dry.status, StatusCode::OK);
    let dry_j = parse_json(&dry);
    assert_eq!(dry_j["data"]["dry_run"], true);
    assert_eq!(dry_j["data"]["due"], 2);
    assert_eq!(dry_j["data"]["generated"], 0);
    assert_eq!(dry_j["data"]["deferred_batch_cap"], 1);

    // 4. 首次 apply 遵守 max_per_sweep=1 错峰限制
    let apply1 = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/fleet/sweep",
            &[],
            &bearer,
            Some(json!({"cadence": "daily", "max_per_sweep": 1, "apply": true})),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /fleet/sweep");
    assert_eq!(apply1.status, StatusCode::OK);
    let a1 = parse_json(&apply1);
    assert_eq!(a1["data"]["generated"], 1);
    assert_eq!(a1["data"]["deferred_batch_cap"], 1);

    // 5. 第二次 apply 幂等跳过第一位并生成第二位
    let apply2 = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/fleet/sweep",
            &[],
            &bearer,
            Some(json!({"cadence": "daily", "max_per_sweep": 1, "apply": true})),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /fleet/sweep");
    assert_eq!(apply2.status, StatusCode::OK);
    let a2 = parse_json(&apply2);
    assert_eq!(a2["data"]["skipped_fresh"], 1);
    assert_eq!(a2["data"]["generated"], 1);

    // 6. 第三次 apply 全部 skipped_fresh
    let apply3 = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/fleet/sweep",
            &[],
            &bearer,
            Some(json!({"cadence": "daily", "max_per_sweep": 1, "apply": true})),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /fleet/sweep");
    assert_eq!(apply3.status, StatusCode::OK);
    let a3 = parse_json(&apply3);
    assert_eq!(a3["data"]["skipped_fresh"], 2);
    assert_eq!(a3["data"]["generated"], 0);

    let _ = fs::remove_dir_all(&tmp);
}
