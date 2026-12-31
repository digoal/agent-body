//! Wave 2 R2 HTTP E2E tests:
//! - `GET /api/v1/body/employees/:id/card` fail-closed Bearer auth note (vs peer loopback-exempt `GET /api/v1/body/employees/:id/leases`)
//! - `POST /api/v1/body/employees/:id/shift/dispatch` and `/shift/complete` through `WebServer` / `policy_guard` + `envelope` (200 OK, not 403)
//! - `GET /api/v1/body/feature-scorecard` returns `total_features == 26`, `active_features`, and `activation_rate`
//! - `GET /metrics` exposes `agent_body_feature_activation_rate`, `agent_body_reflex_bus_events_total`, and `agent_body_employee_shifts_total`

use std::collections::HashMap;
use std::fs;
use std::time::Instant;

use agent_body::body::employee_identity::{
    register_employee, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use agent_body::body::employee_lease::{grant_autonomy_lease, GrantLeaseInput};
use agent_body::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM;
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::WebServer;
use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use serde_json::{json, Value};
use tempfile::TempDir;

fn open_isolated_storage() -> (TempDir, Storage) {
    let dir = TempDir::new().unwrap_or_else(|e| panic!("tempdir failed: {e}"));
    let db_path = dir.path().join("body.db");
    let storage = Storage::open(&db_path).unwrap_or_else(|e| panic!("open db failed: {e}"));
    (dir, storage)
}

fn make_get(path: &str, query_params: HashMap<String, String>) -> HttpRequest {
    let raw_query = query_params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    HttpRequest {
        method: Method::Get,
        path: path.to_string(),
        raw_query,
        query_params,
        headers: HashMap::new(),
        body: Vec::new(),
    }
}

fn make_json_post(path: &str, token: Option<&str>, payload: Value) -> HttpRequest {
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
        body: serde_json::to_vec(&payload).unwrap_or_default(),
    }
}

fn append_telemetry(storage: &Storage, kind: &str, action_kind: &str, outcome: &str) {
    let ts = chrono::Utc::now().to_rfc3339();
    let ev = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ev-{}", uuid::Uuid::new_v4().simple()),
        stream: HOOK_TELEMETRY_STREAM.to_string(),
        event_type: format!("telemetry.{kind}"),
        source_ext: "test".to_string(),
        entity_id: None,
        occurred_at: ts,
        payload: json!({
            "kind": kind,
            "action_kind": action_kind,
            "outcome": outcome,
            "detail": "inj_bytes=0",
        }),
        evidence_sha256: String::new(),
        action: None,
    };
    storage
        .provider()
        .event_append(HOOK_TELEMETRY_STREAM, &ev)
        .unwrap_or_else(|e| panic!("append telemetry failed: {e}"));
}

#[test]
fn web_shift_dispatch_complete_pass_envelope_with_200_and_card_auth_contract() {
    let (dir, storage) = open_isolated_storage();
    let profile = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "dba".to_string(),
            seq: Some("002".to_string()),
            display_name: "Wave2 Shift Bot".to_string(),
            autonomy_tier: Some("L1_AUTONOMIC".to_string()),
            ..Default::default()
        },
    )
    .unwrap_or_else(|e| panic!("register employee failed: {e}"));
    let deid = profile.deid;
    transition_employee_lifecycle(
        &storage,
        &deid,
        EmployeeLifecycle::Active,
        Some("wave2 active"),
        Some("admin"),
        None,
    )
    .unwrap_or_else(|e| panic!("transition_employee_lifecycle failed: {e}"));
    grant_autonomy_lease(
        &storage,
        &deid,
        GrantLeaseInput {
            tier: "L2_SUPERVISED".to_string(),
            ttl_secs: 3600,
            scope_note: Some("wave2 r2 e2e test".to_string()),
            granted_by: Some("admin".to_string()),
            ticket: Some("CHG-W2R2".to_string()),
        },
    )
    .unwrap_or_else(|e| panic!("grant_autonomy_lease failed: {e}"));
    let work_file = dir.path().join("artifact.txt");
    fs::write(&work_file, b"ok").unwrap_or_else(|e| panic!("write artifact failed: {e}"));

    let auth_token = Some("wave2-secret-token".to_string());
    let start = Instant::now();
    let provider = storage.provider().clone();

    // 1) GET /employees/:id/card keeps fail-closed Bearer auth (verified by rfc37_wave6_reflex_and_shift_closure)
    //    while peer GET /employees/:id/leases is loopback-exempt in server.rs
    let leases_resp = WebServer::route_request_arc(
        &make_get(&format!("/api/v1/body/employees/{deid}/leases"), HashMap::new()),
        provider.clone(),
        &start,
        &auth_token,
    );
    assert_eq!(leases_resp.status, StatusCode::OK, "peer GET /leases should be 200 OK");

    let card_unauth = WebServer::route_request_arc(
        &make_get(&format!("/api/v1/body/employees/{deid}/card"), HashMap::new()),
        provider.clone(),
        &start,
        &auth_token,
    );
    assert_eq!(card_unauth.status, StatusCode::UNAUTHORIZED);

    let mut card_req = make_get(&format!("/api/v1/body/employees/{deid}/card"), HashMap::new());
    card_req
        .headers
        .insert("authorization".to_string(), "Bearer wave2-secret-token".to_string());
    let card_resp = WebServer::route_request_arc(&card_req, provider.clone(), &start, &auth_token);
    assert_eq!(
        card_resp.status,
        StatusCode::OK,
        "GET /card with valid Bearer token must return 200 OK, got {}: {}",
        card_resp.status.0,
        String::from_utf8_lossy(&card_resp.body)
    );

    // 2) POST /shift/dispatch passes policy_guard + envelope L1 allowlist (200 OK, NOT 403)
    let dispatch_resp = WebServer::route_request_arc(
        &make_json_post(
            &format!("/api/v1/body/employees/{deid}/shift/dispatch"),
            Some("wave2-secret-token"),
            json!({
                "task_id": "task-w2r2-1",
                "ticket_ref": "INC-W2R2",
                "summary": "Web HTTP shift dispatch",
                "ttl_secs": 300
            }),
        ),
        provider.clone(),
        &start,
        &auth_token,
    );
    assert_eq!(
        dispatch_resp.status,
        StatusCode::OK,
        "POST /shift/dispatch must return 200 OK (not 403), got {}: {}",
        dispatch_resp.status.0,
        String::from_utf8_lossy(&dispatch_resp.body)
    );
    let dispatch_json: Value = serde_json::from_slice(&dispatch_resp.body)
        .unwrap_or_else(|e| panic!("invalid dispatch json: {e}"));
    let fencing_token = dispatch_json["data"]["fencing_token"]
        .as_u64()
        .unwrap_or_else(|| panic!("missing fencing_token in {dispatch_json}"));

    // 3) POST /shift/complete passes policy_guard + envelope L1 allowlist (200 OK, NOT 403)
    let complete_resp = WebServer::route_request_arc(
        &make_json_post(
            &format!("/api/v1/body/employees/{deid}/shift/complete"),
            Some("wave2-secret-token"),
            json!({
                "task_id": "task-w2r2-1",
                "fencing_token": fencing_token,
                "ticket_ref": "INC-W2R2",
                "modified_files": [work_file.to_string_lossy()],
                "summary": "Completed via Web HTTP"
            }),
        ),
        provider,
        &start,
        &auth_token,
    );
    assert_eq!(
        complete_resp.status,
        StatusCode::OK,
        "POST /shift/complete must return 200 OK (not 403), got {}: {}",
        complete_resp.status.0,
        String::from_utf8_lossy(&complete_resp.body)
    );
}

#[test]
fn web_feature_scorecard_summary_and_prometheus_wave6_metrics() {
    let (_dir, storage) = open_isolated_storage();
    append_telemetry(&storage, "reflex_activation_bus", "fast_path", "fast_path");
    append_telemetry(&storage, "reflex_activation_bus", "block", "block");
    append_telemetry(&storage, "shift_handover_chain", "dispatch", "ok");
    append_telemetry(&storage, "shift_handover_chain", "complete", "ok");

    let provider = storage.provider().clone();
    let start = Instant::now();
    let auth_token = None;

    // 1) GET /api/v1/body/feature-scorecard returns 26 items + summary fields
    let mut query = HashMap::new();
    query.insert("window".to_string(), "7d".to_string());
    let sc_resp = WebServer::route_request_arc(
        &make_get("/api/v1/body/feature-scorecard", query),
        provider.clone(),
        &start,
        &auth_token,
    );
    assert_eq!(sc_resp.status, StatusCode::OK);
    let sc_json: Value = serde_json::from_slice(&sc_resp.body)
        .unwrap_or_else(|e| panic!("invalid scorecard json: {e}"));
    assert_eq!(sc_json["data"]["total_features"].as_u64(), Some(26));
    let active = sc_json["data"]["active_features"]
        .as_u64()
        .unwrap_or_else(|| panic!("missing active_features in {sc_json}"));
    assert!(
        active >= 2,
        "expected at least reflex_activation_bus & shift_handover_chain active, got {active}"
    );
    let rate = sc_json["data"]["activation_rate"]
        .as_f64()
        .unwrap_or_else(|| panic!("missing activation_rate in {sc_json}"));
    assert!((0.0..=1.0).contains(&rate), "activation_rate out of range: {rate}");
    let cards = sc_json["data"]["feature_scorecards"]
        .as_array()
        .unwrap_or_else(|| panic!("missing feature_scorecards in {sc_json}"));
    assert_eq!(cards.len(), 26);
    assert!(cards.iter().any(|c| c["id"] == "reflex_activation_bus"));
    assert!(cards.iter().any(|c| c["id"] == "shift_handover_chain"));

    // 2) GET /metrics exports all 3 new Prometheus metrics with live counts
    let metrics_resp = WebServer::route_request_arc(
        &make_get("/metrics", HashMap::new()),
        provider,
        &start,
        &auth_token,
    );
    assert_eq!(metrics_resp.status, StatusCode::OK);
    let body = String::from_utf8_lossy(&metrics_resp.body);
    assert!(
        body.contains("agent_body_feature_activation_rate "),
        "missing activation rate metric"
    );
    assert!(
        body.contains("agent_body_reflex_bus_events_total{decision=\"fast_path\"} 1"),
        "missing reflex fast_path metric in:\n{body}"
    );
    assert!(
        body.contains("agent_body_reflex_bus_events_total{decision=\"block\"} 1"),
        "missing reflex block metric"
    );
    assert!(
        body.contains("agent_body_employee_shifts_total{status=\"dispatch\"} 1"),
        "missing shift dispatch metric"
    );
    assert!(
        body.contains("agent_body_employee_shifts_total{status=\"complete\"} 1"),
        "missing shift complete metric"
    );
}
