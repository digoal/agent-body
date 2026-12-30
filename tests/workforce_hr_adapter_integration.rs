//! RFC 35 端到端集成测试：Core 契约 → `contrib/workforce_hr_adapter` → Mock Webhook
//!
//! 覆盖：
//! 1. 真实 SQLite `Storage` 3 名数字员工（标杆 / Goodhart / 红线违约）完成 RFC 34 360 考评后，
//!    通过 `GET /api/v1/body/employees/calibration?period=...&rubric=...&card=...` 投影三大厂模板并渲染飞书/钉钉卡片；
//! 2. 缺省查询参数 100% 向后兼容；非法 `?rubric=` 或 `?card=` 返回 `400 Bad Request`；
//! 3. 真实子进程运行 `hr_okr_fdw.py` (JSON-RPC 2.0 `fdw.scan`) → `EvidenceTuple` →
//!    `convert_okr_tuples_to_core_contract` → RFC 34 `save_okr_contract`；
//! 4. 本地 `127.0.0.1:0` Mock 飞书 Webhook 接收签名卡片并验证 `verify_feishu_signature == true` 且零明文密钥泄漏。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Instant;

use agent_body::body::employee_identity::{register_employee, RegisterEmployeeInput};
use agent_body::body::employee_okr_kpi::{
    load_latest_okr_contract, parse_okr_contract_str, save_okr_contract,
};
use agent_body::body::employee_review::{
    open_performance_review, submit_manager_review, submit_peer_review, OpenReviewInput,
    ReviewCycleKind, ReviewGrade, SubmitManagerReviewInput, SubmitPeerReviewInput,
};
use agent_body::storage::{AuditEventRecord, Storage};
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::WebServer;
use agent_body_sdk::EvidenceTuple;
use chrono::Utc;
use ext_workforce_hr_adapter::im_cards::{
    render_feishu_calibration_card, verify_feishu_signature,
};
use ext_workforce_hr_adapter::rubric::{
    convert_okr_tuples_to_core_contract, evaluate_calibration_batch, load_rubric_by_id,
    RubricInputRow,
};
use ext_workforce_hr_adapter::HR_OKR_FDW_SCRIPT;
use serde_json::{json, Value};

fn temp_storage() -> (tempfile::TempDir, Storage) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("rfc35.db");
    let storage = Storage::open(&db).expect("open sqlite storage");
    (dir, storage)
}

fn make_get_req(path: &str, query_pairs: &[(&str, &str)]) -> HttpRequest {
    let mut headers = std::collections::HashMap::new();
    headers.insert("host".to_string(), "127.0.0.1:8765".to_string());
    let mut query_params = std::collections::HashMap::new();
    let mut raw_parts = Vec::new();
    for (k, v) in query_pairs {
        query_params.insert((*k).to_string(), (*v).to_string());
        raw_parts.push(format!("{k}={v}"));
    }
    HttpRequest {
        method: Method::Get,
        path: path.to_string(),
        raw_query: raw_parts.join("&"),
        query_params,
        headers,
        body: Vec::new(),
    }
}

fn save_okr(storage: &Storage, deid: &str, period: &str) {
    let raw = json!({
        "contract_id": format!("okr-{deid}-{period}"),
        "period": period,
        "team_goal_ref": "TEAM-OPS-Q4",
        "status": "active",
        "objectives": [{
            "obj_id": "O1",
            "title": "保障核心服务 SLA 稳定达标",
            "parent_obj_id": "TEAM-OPS-Q4",
            "outcome_statement": "零生产事故闭环",
            "key_results": [{
                "kr_id": "KR1",
                "title": "核心里程碑达成",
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
    .to_string();
    let contract = parse_okr_contract_str(&raw, Some("json")).expect("parse okr");
    save_okr_contract(storage, deid, contract, Some("manager")).expect("save okr");
}

fn seed_three_employees(storage: &Storage, period: &str) -> (String, String, String) {
    let star = register_employee(
        storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "pg-dba".into(),
            seq: Some("001".into()),
            display_name: "Star DBA".into(),
            brain_ref: Some("claude:sonnet".into()),
            ..Default::default()
        },
    )
    .expect("register star");
    save_okr(storage, &star.deid, period);

    let gamer = register_employee(
        storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "sre".into(),
            seq: Some("002".into()),
            display_name: "Metric Gamer".into(),
            brain_ref: Some("gpt-5".into()),
            ..Default::default()
        },
    )
    .expect("register gamer");
    save_okr(storage, &gamer.deid, period);

    let breacher = register_employee(
        storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "finops".into(),
            seq: Some("003".into()),
            display_name: "Redline Breacher".into(),
            brain_ref: Some("deepseek".into()),
            ..Default::default()
        },
    )
    .expect("register breacher");
    save_okr(storage, &breacher.deid, period);

    // 给 breacher 写入一条红线越界审计事件，触发 veto_triggered = true
    storage
        .insert_audit_event(&AuditEventRecord {
            event_id: "evt-redline-rfc35-1".into(),
            trace_id: "tr-rfc35-1".into(),
            session_id: "sess-rfc35".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "agent_session".into(),
            actor_id: breacher.deid.clone(),
            source_channel: "mcp".into(),
            category: "tool".into(),
            action: "tool_blocked".into(),
            target_type: "db".into(),
            target_id: "prod.orders".into(),
            concurrency_mode: None,
            outcome: "blocked".into(),
            before_after_delta: json!({"blocked": true}),
            elapsed_us: 120,
            evidence_sha256: "deadbeef".into(),
            created_at: Utc::now().to_rfc3339(),
        })
        .expect("insert redline breach");

    // 开启考评周期并提交横评 + 主管评（breacher 按 Core Fail-Closed 规则定级 C）
    for (deid, peer_score, mgr_score, grade) in [
        (&star.deid, 4.8_f64, 94.0_f64, ReviewGrade::S),
        (&gamer.deid, 2.2_f64, 88.0_f64, ReviewGrade::A),
        (&breacher.deid, 4.2_f64, 62.0_f64, ReviewGrade::C),
    ] {
        open_performance_review(
            storage,
            &OpenReviewInput {
                id_or_alias: deid.clone(),
                period: period.to_string(),
                cycle_kind: ReviewCycleKind::Quarterly,
                since: None,
                until: None,
                opened_by: Some("hr-lead".to_string()),
                invited_peers: vec!["peer-a".to_string()],
            },
        )
        .expect("open review");

        submit_peer_review(
            storage,
            &SubmitPeerReviewInput {
                id_or_alias: deid.clone(),
                period: period.to_string(),
                reviewer_id: "peer-a".to_string(),
                reviewer_role: Some("downstream".to_string()),
                evidence_case_ref: "case-rfc35-1".to_string(),
                outcome_accuracy: peer_score,
                sla_reliability: peer_score,
                handoff_clarity: peer_score,
                zero_collateral_damage: peer_score,
                strengths: "证据完整".to_string(),
                improvements: "继续保持".to_string(),
            },
        )
        .expect("peer review");

        submit_manager_review(
            storage,
            &SubmitManagerReviewInput {
                id_or_alias: deid.clone(),
                period: period.to_string(),
                manager_id: "mgr-1".to_string(),
                manager_score_100: Some(mgr_score),
                final_grade: grade,
                rationale: "基于客观证据与横评定级".to_string(),
                finalize: true,
                submit_hitl_proposal: false,
            },
        )
        .expect("manager review");
    }

    (star.deid, gamer.deid, breacher.deid)
}

#[test]
fn calibration_rest_projects_big_tech_rubrics_and_cards_compatibly() {
    let (_tmp, storage) = temp_storage();
    let period = "2026-Q4";
    seed_three_employees(&storage, period);
    let start = Instant::now();
    let no_token: Option<String> = None;

    // 1. 缺省参数 100% 向后兼容
    let plain_resp = WebServer::route_request_storage_with_policy_and_port(
        &make_get_req("/api/v1/body/employees/calibration", &[("period", period)]),
        storage.clone(),
        &start,
        &no_token,
        false,
        Some(8765),
    );
    assert_eq!(plain_resp.status, StatusCode::OK);
    let plain_json: Value = serde_json::from_slice(&plain_resp.body).expect("json");
    assert_eq!(plain_json["data"]["forced_ranking_disabled"], true);
    assert!(plain_json["data"].get("rubric_projection").is_none());

    // 2. 三大厂模板投影 + 飞书/钉钉卡片渲染
    for (rubric, card, expected_msg_key, expected_msg_val) in [
        ("alibaba_375", "feishu", "msg_type", "interactive"),
        ("bytedance_8tier", "dingtalk", "msgtype", "actionCard"),
        ("huawei_ab_standard", "feishu", "msg_type", "interactive"),
    ] {
        let resp = WebServer::route_request_storage_with_policy_and_port(
            &make_get_req(
                "/api/v1/body/employees/calibration",
                &[("period", period), ("rubric", rubric), ("card", card)],
            ),
            storage.clone(),
            &start,
            &no_token,
            false,
            Some(8765),
        );
        assert_eq!(resp.status, StatusCode::OK, "rubric={rubric}");
        let body: Value = serde_json::from_slice(&resp.body).expect("json");
        let proj = &body["data"]["rubric_projection"];
        assert_eq!(proj["rubric_id"], rubric);
        assert_eq!(proj["forced_ranking_disabled"], true);
        assert_eq!(proj["total_employees"], 3);
        assert_eq!(proj["veto_capped_count"], 1, "redline breacher must be veto capped");
        assert_eq!(body["data"]["im_card"][expected_msg_key], expected_msg_val);
    }

    // 3. 非法 rubric 或 card 返回 400 Bad Request
    let bad_rubric = WebServer::route_request_storage_with_policy_and_port(
        &make_get_req(
            "/api/v1/body/employees/calibration",
            &[("period", period), ("rubric", "nonexistent")],
        ),
        storage.clone(),
        &start,
        &no_token,
        false,
        Some(8765),
    );
    assert_eq!(bad_rubric.status, StatusCode::BAD_REQUEST);

    let bad_card = WebServer::route_request_storage_with_policy_and_port(
        &make_get_req(
            "/api/v1/body/employees/calibration",
            &[("period", period), ("card", "slack")],
        ),
        storage,
        &start,
        &no_token,
        false,
        Some(8765),
    );
    assert_eq!(bad_card.status, StatusCode::BAD_REQUEST);
}

#[test]
fn track_b_okr_fdw_maps_into_core_okr_contract_roundtrip() {
    let (_tmp, storage) = temp_storage();
    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".into(),
            role_family: "pg-dba".into(),
            seq: Some("009".into()),
            display_name: "Feishu Imported DBA".into(),
            ..Default::default()
        },
    )
    .expect("register");

    let script_dir = tempfile::tempdir().expect("tempdir");
    let script_path = script_dir.path().join("hr_okr_fdw.py");
    std::fs::write(&script_path, HR_OKR_FDW_SCRIPT).expect("write script");

    let mut child = Command::new("python3")
        .arg(&script_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn hr_okr_fdw.py");

    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "fdw.scan",
        "params": {"target_host": "corp-hr-hub"}
    });
    let mut stdin = child.stdin.take().expect("stdin");
    writeln!(stdin, "{req}").expect("write rpc req");
    drop(stdin);

    let out = child.wait_with_output().expect("wait output");
    assert!(out.status.success());
    let rpc_resp: Value = serde_json::from_slice(&out.stdout).expect("parse rpc resp");
    let items = rpc_resp["result"]["items"].as_array().expect("items");
    let tuples: Vec<EvidenceTuple> = items
        .iter()
        .map(|it| {
            EvidenceTuple {
                evidence_id: it["entity_id"].as_str().unwrap_or("ev").to_string(),
                host_id: it["host_id"].as_str().unwrap_or("corp-hr-hub").to_string(),
                host_labels: Default::default(),
                entity_type: it["entity_type"].as_str().unwrap_or("").to_string(),
                entity_id: it["entity_id"].as_str().unwrap_or("").to_string(),
                source_ext: "workforce_hr_adapter".to_string(),
                evidence_tier: "L1_EXPLICIT".to_string(),
                collected_at: Utc::now().to_rfc3339(),
                ttl_sec: 300,
                payload: it["payload"].clone(),
                redacted: true,
                evidence_sha256: String::new(),
            }
            .with_computed_sha256()
        })
        .collect();

    let mapped = convert_okr_tuples_to_core_contract(&emp.deid, "2026-Q4", &tuples);
    assert_eq!(mapped["objectives"].as_array().expect("objs").len(), 1);
    let obj = &mapped["objectives"][0];
    let okr_json = json!({
        "contract_id": "okr-imported-feishu-q4",
        "period": "2026-Q4",
        "team_goal_ref": obj["team_goal_ref"],
        "status": "active",
        "objectives": [{
            "obj_id": obj["obj_id"],
            "title": obj["title"],
            "parent_obj_id": obj["team_goal_ref"],
            "outcome_statement": obj["outcome_statement"],
            "key_results": [{
                "kr_id": mapped["key_results"][0]["kr_id"],
                "title": mapped["key_results"][0]["title"],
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
    .to_string();
    let contract = parse_okr_contract_str(&okr_json, Some("json")).expect("parse mapped okr");
    save_okr_contract(&storage, &emp.deid, contract, Some("feishu-fdw")).expect("save mapped okr");

    let saved = load_latest_okr_contract(&storage, &emp.deid, Some("2026-Q4"))
        .expect("load okr")
        .expect("some okr");
    assert_eq!(saved.contract_id, "okr-imported-feishu-q4");
}

#[test]
fn delivers_signed_feishu_card_to_mock_webhook_and_verifies_hmac() {
    let secret = "feishu_mock_secret_DO_NOT_LEAK";
    let ts = 1_767_000_000_i64;
    let ali = load_rubric_by_id("alibaba_375").expect("load ali");
    let report = evaluate_calibration_batch(
        &ali,
        "2026-Q4",
        &[RubricInputRow {
            deid: "de-webhook-01".to_string(),
            badge: "EMP-100".to_string(),
            display_name: "Webhook Test Agent".to_string(),
            role_family: "dba".to_string(),
            brain_ref: "claude".to_string(),
            objective_outcome_score: 93.0,
            peer_avg_score: Some(90.0),
            composite_score: Some(93.0),
            veto_triggered: false,
            drift_alert_count: 0,
        }],
    );
    let card = render_feishu_calibration_card(&report, ts, Some(secret));

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock webhook");
    let addr = listener.local_addr().expect("local addr");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).expect("read");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let header_txt = String::from_utf8_lossy(&buf[..pos]);
                let content_len = header_txt
                    .lines()
                    .find_map(|l| {
                        let lower = l.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if buf.len() >= pos + 4 + content_len {
                    let body = String::from_utf8_lossy(&buf[pos + 4..pos + 4 + content_len]).to_string();
                    let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 10\r\nConnection: close\r\n\r\n{\"code\":0}";
                    stream.write_all(resp.as_bytes()).expect("write");
                    return body;
                }
            }
        }
        String::new()
    });

    let client = reqwest::blocking::Client::new();
    let res = client
        .post(format!("http://{addr}/hook"))
        .json(&card)
        .send()
        .expect("send webhook");
    assert_eq!(res.status(), 200);

    let received_body = handle.join().expect("join mock server");
    assert!(!received_body.contains(secret));
    let parsed: Value = serde_json::from_str(&received_body).expect("parse received");
    let sign = parsed["sign"].as_str().expect("sign");
    let recv_ts: i64 = parsed["timestamp"].as_str().expect("ts").parse().expect("parse ts");
    assert!(verify_feishu_signature(recv_ts, secret, sign));
}
