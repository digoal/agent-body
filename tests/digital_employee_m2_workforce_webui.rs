use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use agent_body::feedback::feature_scorecard::{FeatureVerdict, FEATURE_CATALOG};
use agent_body::feedback::product_evolution::ProductEvolutionEngine;
use agent_body::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::parity_api::employee_endpoints::try_route_body_employees;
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

#[test]
fn m2_rest_api_full_lifecycle_kpi_okr_report_and_risks() {
    let tmp = temp_dir("de-m2-rest");
    let storage = open_temp_storage(&tmp);
    let auth = Some("m2-secret".to_string());
    let bearer = [("Authorization", "Bearer m2-secret")];

    // 1. Register employee via POST /api/v1/body/employees
    let reg_resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees",
            &[],
            &bearer,
            Some(json!({
                "tenant": "acme",
                "role_family": "pg-dba",
                "seq": "001",
                "display_name": "小德 PG 值班员",
                "brain_ref": "claude:sonnet-4"
            })),
        ),
        &storage,
        &auth,
    )
    .expect("matched POST /employees");
    assert_eq!(reg_resp.status, StatusCode::OK);
    let reg_json = parse_json(&reg_resp);
    let deid = reg_json["data"]["deid"].as_str().expect("deid").to_string();
    assert_eq!(deid, "deid:acme:pg-dba:001");
    let encoded_deid = urlencoding::encode(&deid).into_owned();

    // 2. List & detail (raw + percent-encoded DEID)
    let list_resp = try_route_body_employees(
        &mk_req(Method::Get, "/api/v1/body/employees", &[], &[], None),
        &storage,
        &auth,
    )
    .expect("matched GET /employees");
    assert_eq!(list_resp.status, StatusCode::OK);
    let list_json = parse_json(&list_resp);
    assert_eq!(list_json["data"]["total_employees"], 1);
    assert_eq!(list_json["data"]["by_lifecycle"]["probation"], 1);

    let det_resp = try_route_body_employees(
        &mk_req(
            Method::Get,
            &format!("/api/v1/body/employees/{encoded_deid}"),
            &[],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("matched GET /employees/:id");
    assert_eq!(det_resp.status, StatusCode::OK);
    assert_eq!(parse_json(&det_resp)["data"]["deid"], deid);

    // 3. Bind brain & bind alias
    let brain_resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/bind-brain"),
            &[],
            &bearer,
            Some(json!({ "brain_ref": "codex:gpt-5", "reason": "upgrade" })),
        ),
        &storage,
        &auth,
    )
    .expect("bind-brain");
    assert_eq!(brain_resp.status, StatusCode::OK);
    assert_eq!(
        parse_json(&brain_resp)["data"]["current_brain"]["brain_ref"],
        "codex:gpt-5"
    );

    let alias_resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/bind-alias"),
            &[],
            &bearer,
            Some(json!({ "legacy_agent_id": "legacy-dba-01" })),
        ),
        &storage,
        &auth,
    )
    .expect("bind-alias");
    assert_eq!(alias_resp.status, StatusCode::OK);

    // 4. Switch role: unpromoted fails closed (400), allow_unpromoted succeeds (200)
    let deny_role = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/switch-role"),
            &[],
            &bearer,
            Some(json!({ "role_id": "pg-sre-draft" })),
        ),
        &storage,
        &auth,
    )
    .expect("switch-role unpromoted");
    assert_eq!(deny_role.status, StatusCode::BAD_REQUEST);

    let ok_role = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/switch-role"),
            &[],
            &bearer,
            Some(json!({ "role_id": "pg-sre-draft", "allow_unpromoted": true })),
        ),
        &storage,
        &auth,
    )
    .expect("switch-role allow_unpromoted");
    assert_eq!(ok_role.status, StatusCode::OK);

    // 5. Lifecycle transition probation -> active
    let lc_resp = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/lifecycle"),
            &[],
            &bearer,
            Some(json!({ "target": "active", "reason": "passed probation" })),
        ),
        &storage,
        &auth,
    )
    .expect("lifecycle");
    assert_eq!(lc_resp.status, StatusCode::OK);
    assert_eq!(parse_json(&lc_resp)["data"]["lifecycle"], "active");

    // 6. OKR fail-closed without counter_metrics -> 400
    let bad_okr = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/okr"),
            &[],
            &bearer,
            Some(json!({
                "content": "contract_id = \"okr-bad\"\nperiod = \"2026-Q4\"\n[[objectives]]\nobj_id = \"O1\"\ntitle = \"Only speed\"\n[[objectives.key_results]]\nkr_id = \"KR1\"\ntitle = \"Milestone\"\nkind = \"human_milestone\"\nop = \"gte\"\ntarget = 1.0\nweight = 1.0\n",
                "format": "toml"
            })),
        ),
        &storage,
        &auth,
    )
    .expect("bad okr");
    assert_eq!(bad_okr.status, StatusCode::BAD_REQUEST);

    // 7. Valid OKR + check-in
    let good_toml = r#"
contract_id = "okr-2026q4"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "稳定交付"
[[objectives.key_results]]
kr_id = "KR1"
title = "人工里程碑验收"
kind = "human_milestone"
op = "gte"
target = 1.0
weight = 1.0
[[counter_metrics]]
id = "CM1"
title = "零生产红线越界"
metric_key = "redline_breaches"
op = "eq"
threshold = 0.0
veto_reason = "触发生产红线必须一票否决"
"#;
    let ok_okr = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/okr"),
            &[],
            &bearer,
            Some(json!({ "content": good_toml, "format": "toml" })),
        ),
        &storage,
        &auth,
    )
    .expect("valid okr");
    assert_eq!(ok_okr.status, StatusCode::OK);

    let checkin = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/okr/checkin"),
            &[],
            &bearer,
            Some(json!({ "kr_id": "KR1", "value": 1.0, "note": "done" })),
        ),
        &storage,
        &auth,
    )
    .expect("checkin");
    assert_eq!(checkin.status, StatusCode::OK);

    // 8. Save weekly report snapshot, then verify GET reports / GET report-export / GET kpi / GET risks
    let post_rep = try_route_body_employees(
        &mk_req(
            Method::Post,
            &format!("/api/v1/body/employees/{encoded_deid}/reports"),
            &[],
            &bearer,
            Some(json!({ "cadence": "weekly", "narrative": true, "save": true })),
        ),
        &storage,
        &auth,
    )
    .expect("POST reports");
    assert_eq!(post_rep.status, StatusCode::OK);
    let post_rep_json = parse_json(&post_rep);
    assert!(post_rep_json["data"]["report"]["narrative_prompt"].is_string());
    assert!(post_rep_json["data"]["markdown"].as_str().unwrap_or("").contains("deid:acme:pg-dba:001"));

    let hist = try_route_body_employees(
        &mk_req(
            Method::Get,
            &format!("/api/v1/body/employees/{encoded_deid}/reports"),
            &[("limit", "10")],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("GET reports");
    assert_eq!(hist.status, StatusCode::OK);
    assert_eq!(parse_json(&hist)["data"]["total"], 1);

    // GET report-export is read-only (must NOT increase snapshot count)
    for fmt in ["json", "markdown", "html"] {
        let exp = try_route_body_employees(
            &mk_req(
                Method::Get,
                &format!("/api/v1/body/employees/{encoded_deid}/report-export"),
                &[("cadence", "weekly"), ("format", fmt)],
                &[],
                None,
            ),
            &storage,
            &auth,
        )
        .expect("GET report-export");
        assert_eq!(exp.status, StatusCode::OK);
    }
    let hist_after = try_route_body_employees(
        &mk_req(
            Method::Get,
            &format!("/api/v1/body/employees/{encoded_deid}/reports"),
            &[("limit", "10")],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("GET reports after export");
    assert_eq!(parse_json(&hist_after)["data"]["total"], 1);

    let kpi_resp = try_route_body_employees(
        &mk_req(
            Method::Get,
            &format!("/api/v1/body/employees/{encoded_deid}/kpi"),
            &[],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("GET kpi");
    assert_eq!(kpi_resp.status, StatusCode::OK);
    let kpi_json = parse_json(&kpi_resp);
    assert_eq!(kpi_json["data"]["trend_points"].as_array().map(Vec::len), Some(1));
    assert!(kpi_json["data"]["okr_eval"].is_object());
    assert!(kpi_json["data"]["timeline_markers"].as_array().map(Vec::len).unwrap_or(0) >= 3);

    let risks_resp = try_route_body_employees(
        &mk_req(
            Method::Get,
            &format!("/api/v1/body/employees/{encoded_deid}/risks"),
            &[],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("GET risks");
    assert_eq!(risks_resp.status, StatusCode::OK);
    assert!(parse_json(&risks_resp)["data"]["risks"].is_array());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m2_rest_auth_pdp_fail_closed_and_html_xss_escape() {
    let tmp = temp_dir("de-m2-sec");
    let storage = open_temp_storage(&tmp);
    let auth = Some("top-secret".to_string());
    let bearer = [("Authorization", "Bearer top-secret")];

    // 1. Missing/wrong token on POST returns 401
    let unauth_reg = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees",
            &[],
            &[],
            Some(json!({ "tenant": "acme", "role_family": "sec", "display_name": "Sec" })),
        ),
        &storage,
        &auth,
    )
    .expect("unauth POST /employees");
    assert_eq!(unauth_reg.status, StatusCode::UNAUTHORIZED);

    let wrong_tok = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees/deid:acme:sec:001/bind-brain",
            &[],
            &[("Authorization", "Bearer wrong")],
            Some(json!({ "brain_ref": "codex:gpt-5" })),
        ),
        &storage,
        &auth,
    )
    .expect("wrong token");
    assert_eq!(wrong_tok.status, StatusCode::UNAUTHORIZED);

    // 2. HTML report strictly escapes XSS payloads
    let xss_reg = try_route_body_employees(
        &mk_req(
            Method::Post,
            "/api/v1/body/employees",
            &[],
            &bearer,
            Some(json!({
                "tenant": "acme",
                "role_family": "xss",
                "seq": "001",
                "display_name": "<script>alert(1)</script>"
            })),
        ),
        &storage,
        &auth,
    )
    .expect("xss reg");
    assert_eq!(xss_reg.status, StatusCode::OK);
    let html_resp = try_route_body_employees(
        &mk_req(
            Method::Get,
            "/api/v1/body/employees/deid:acme:xss:001/report-export",
            &[("cadence", "daily"), ("format", "html")],
            &[],
            None,
        ),
        &storage,
        &auth,
    )
    .expect("html export");
    assert_eq!(html_resp.status, StatusCode::OK);
    let html_body = String::from_utf8_lossy(&html_resp.body);
    assert!(!html_body.contains("<script>alert(1)</script>"));
    assert!(html_body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m2_feature_catalog_registers_digital_employee_ops_verdicts() {
    let tmp = temp_dir("de-m2-score");
    let storage = open_temp_storage(&tmp);

    assert_eq!(FEATURE_CATALOG.len(), 27);
    assert!(FEATURE_CATALOG.iter().any(|c| c.id == "digital_employee_ops"));

    // 0 telemetry -> Uninstrumented
    let rep0 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    let card0 = rep0
        .feature_scorecards
        .iter()
        .find(|c| c.id == "digital_employee_ops")
        .expect("card 0");
    assert_eq!(card0.verdict, FeatureVerdict::Uninstrumented);

    // 10 good events -> Proven
    for _ in 0..10 {
        record_hook_telemetry_with_storage_best_effort(
            &storage,
            &HookTelemetryEvent {
                kind: "digital_employee_ops".to_string(),
                brain_client: "agent-body".to_string(),
                tool_name: "emp:test".to_string(),
                action_kind: "report_save".to_string(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: "weekly".to_string(),
                detail: "ok".to_string(),
            },
        );
    }
    let rep1 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    let card1 = rep1
        .feature_scorecards
        .iter()
        .find(|c| c.id == "digital_employee_ops")
        .expect("card 1");
    assert_eq!(card1.verdict, FeatureVerdict::Proven);

    // Add 3 veto events (>10% counter redline) -> Harmful
    for _ in 0..3 {
        record_hook_telemetry_with_storage_best_effort(
            &storage,
            &HookTelemetryEvent {
                kind: "digital_employee_ops".to_string(),
                brain_client: "agent-body".to_string(),
                tool_name: "emp:test".to_string(),
                action_kind: "okr_veto".to_string(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: "triggered".to_string(),
                detail: "redline".to_string(),
            },
        );
    }
    let rep2 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    let card2 = rep2
        .feature_scorecards
        .iter()
        .find(|c| c.id == "digital_employee_ops")
        .expect("card 2");
    assert_eq!(card2.verdict, FeatureVerdict::Harmful);

    let _ = fs::remove_dir_all(&tmp);
}
