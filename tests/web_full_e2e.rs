use agent_body::storage::models::{MeshDialogueRecord, MeshTransferRecord};
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::{MeshStore, StorageProvider};
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::{WebConfig, WebServer};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn spawn_test_server(
    storage: Arc<dyn StorageProvider>,
    auth_token: Option<&str>,
) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();

    let server = WebServer::new(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token: auth_token.map(String::from),
        },
        storage,
    );
    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::task::yield_now().await;
    port
}

async fn http_call(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .expect("connect server");
    let payload = body.unwrap_or("");
    let auth_hdr = match token {
        Some(t) => format!("Authorization: Bearer {}\r\n", t),
        None => String::new(),
    };
    let ct_hdr = if body.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1\r\n{}{}Connection: close\r\n\r\n{}",
        method, path, auth_hdr, ct_hdr, payload
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    stream.flush().await.expect("flush");

    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match tokio::time::timeout(Duration::from_secs(20), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            Ok(Err(_)) => break,
        }
    }
    let full = String::from_utf8_lossy(&buf).to_string();
    let (hdrs, body_str) = full.split_once("\r\n\r\n").unwrap_or((&full, ""));
    let status = hdrs
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, hdrs.to_string(), body_str.to_string())
}

#[tokio::test]
async fn test_web_benchmark_and_perf_on_migrated_legacy_db() {
    // 精准复现用户实证场景：打开含旧版列名的历史 body.db -> 启动 WebServer -> 运行 Benchmark & 查询报告/账本/性能体检
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("web_legacy.db");
    let lp = ["st", "ew", "ard"].concat();
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw open");
        let ddl = format!(
            "CREATE TABLE benchmark_runs (
                run_id TEXT PRIMARY KEY, suite_name TEXT NOT NULL, git_commit TEXT NOT NULL,
                app_version TEXT NOT NULL, host_fingerprint TEXT NOT NULL, workload_count INTEGER NOT NULL,
                total_baseline_tokens INTEGER NOT NULL, total_{lp}_tokens INTEGER NOT NULL,
                overall_token_savings_pct REAL NOT NULL, overall_speedup_factor REAL NOT NULL,
                total_hazards_intercepted INTEGER NOT NULL, total_noise_blocked INTEGER NOT NULL,
                sla_passed INTEGER NOT NULL, results_json TEXT NOT NULL, report_sha256 TEXT NOT NULL,
                duration_ms INTEGER NOT NULL, created_at TEXT NOT NULL
            );
            INSERT INTO benchmark_runs VALUES (
                'legacy-web-run-1', 'macro', '111aaaa', '0.9.0', '{{}}',
                8, 15000, 1200, 92.0, 22.0, 3, 80, 1, '[]',
                '0000000000000000000000000000000000000000000000000000000000000001',
                640, '2026-11-10T08:00:00+00:00'
            );
            CREATE TABLE effectiveness_ledger (
                event_id TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT 'default',
                source_channel TEXT NOT NULL, tool_or_action TEXT NOT NULL, provenance_rule TEXT NOT NULL,
                baseline_tokens INTEGER NOT NULL DEFAULT 0, {lp}_tokens INTEGER NOT NULL DEFAULT 0,
                tokens_saved INTEGER NOT NULL DEFAULT 0, baseline_rounds INTEGER NOT NULL DEFAULT 1,
                {lp}_rounds INTEGER NOT NULL DEFAULT 1, rounds_saved INTEGER NOT NULL DEFAULT 0,
                hazard_intercepted INTEGER NOT NULL DEFAULT 0, noise_blocked INTEGER NOT NULL DEFAULT 0,
                elapsed_us INTEGER NOT NULL DEFAULT 0, evidence_summary TEXT NOT NULL, created_at TEXT NOT NULL
            );
            INSERT INTO effectiveness_ledger VALUES (
                'legacy-web-ev-1', 's0', 'mcp', 'body_brief', 'PR-01',
                2500, 300, 2200, 4, 1, 3, 1, 0, 520, 'legacy event', '2026-11-10T08:05:00+00:00'
            );",
            lp = lp
        );
        raw.execute_batch(&ddl).expect("seed legacy web db");
    }

    let storage = Arc::new(SqliteStorageProvider::open(&db_path).expect("migrate legacy db"));
    let port = spawn_test_server(storage, Some("tok-web-e2e")).await;

    // 1. GET /api/v1/benchmark/report 必须返回历史保留的 legacy-web-run-1
    let (st_rep, _, body_rep) = http_call(port, "GET", "/api/v1/benchmark/report", None, None).await;
    assert_eq!(st_rep, 200, "report failed: {}", body_rep);
    let rep_json: Value = serde_json::from_str(&body_rep).expect("json");
    assert_eq!(rep_json["data"]["history"].as_array().expect("arr").len(), 1);
    assert_eq!(rep_json["data"]["history"][0]["run_id"], "legacy-web-run-1");

    // 2. POST /api/v1/benchmark/run (micro + W1) 必须 200 OK 且落库无报错
    let (st_run, _, body_run) = http_call(
        port,
        "POST",
        "/api/v1/benchmark/run",
        Some("tok-web-e2e"),
        Some(r#"{"suite":"W1","save":true}"#),
    )
    .await;
    assert_eq!(st_run, 200, "benchmark run failed: {}", body_run);
    let run_json: Value = serde_json::from_str(&body_run).expect("json");
    let new_run_id = run_json["data"]["run_id"]
        .as_str()
        .expect("new run_id")
        .to_string();
    assert!(run_json["data"]["total_body_tokens"].as_i64().unwrap_or(0) > 0);
    assert!(!run_json["data"]["report_sha256"].as_str().unwrap_or("").is_empty());

    // 3. GET /api/v1/benchmark/compare 对比历史老批次与新批次
    let cmp_path = format!(
        "/api/v1/benchmark/compare?a=legacy-web-run-1&b={}",
        new_run_id
    );
    let (st_cmp, _, body_cmp) = http_call(port, "GET", &cmp_path, None, None).await;
    assert_eq!(st_cmp, 200, "compare failed: {}", body_cmp);
    assert!(body_cmp.contains("\"has_regression\""));

    // 4. GET /api/v1/benchmark/ledger 必须返回老账本记录
    let (st_led, _, body_led) =
        http_call(port, "GET", "/api/v1/benchmark/ledger?window=all&limit=20", None, None).await;
    assert_eq!(st_led, 200, "ledger failed: {}", body_led);
    let led_json: Value = serde_json::from_str(&body_led).expect("json");
    assert!(led_json["data"]["total_events"].as_u64().unwrap_or(0) >= 1);
    assert!(led_json["data"]["total_body_tokens"].as_i64().unwrap_or(0) >= 300);

    // 5. 性能快照 + 生成差分体检报告 (+ 兼容 /awr 路由) + L1 自调优在迁移后老库全部 200 OK
    let (st_snap, _, body_snap) = http_call(
        port,
        "POST",
        "/api/v1/body/perf/snapshot",
        Some("tok-web-e2e"),
        Some(r#"{"label":"legacy-perf","set_baseline":true}"#),
    )
    .await;
    assert_eq!(st_snap, 200, "perf snapshot failed: {}", body_snap);

    let (st_perf, _, body_perf) = http_call(
        port,
        "POST",
        "/api/v1/body/perf/report",
        Some("tok-web-e2e"),
        Some(r#"{"vs_baseline":true}"#),
    )
    .await;
    assert_eq!(st_perf, 200, "perf report failed: {}", body_perf);
    assert!(body_perf.contains("\"report_id\""));

    let (st_compat, _, body_compat) = http_call(
        port,
        "GET",
        "/api/v1/body/perf/awr?view_only=true",
        Some("tok-web-e2e"),
        None,
    )
    .await;
    assert_eq!(st_compat, 200, "perf awr compat failed: {}", body_compat);
}

#[tokio::test]
async fn test_web_all_demo_scenarios_and_parity_workflows_e2e() {
    let storage = Arc::new(SqliteStorageProvider::open_in_memory().expect("mem db"));

    // 预先向注入的 storage 写入 mesh 对话与文件投递记录，校验 /api/v1/mesh/query 读取注入 storage 而非宿主机 db
    storage
        .insert_mesh_dialogue(&MeshDialogueRecord {
            dialogue_id: "dlg-injected-1".to_string(),
            thread_id: "th-1".to_string(),
            from_node: "node-alpha".to_string(),
            from_agent: "claude".to_string(),
            to_node: "node-local".to_string(),
            to_agent: "agy".to_string(),
            intent: "ASK_CONTEXT".to_string(),
            content: "injected storage dialogue verification".to_string(),
            redaction_hits: 0,
            injection_flagged: false,
            verified_signature: true,
            status: "received".to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
        })
        .expect("insert mesh dialogue");
    storage
        .insert_mesh_transfer(&MeshTransferRecord {
            transfer_id: "tr-injected-1".to_string(),
            from_node: "node-alpha".to_string(),
            from_agent: "claude".to_string(),
            to_node: "node-local".to_string(),
            file_name: "patch.diff".to_string(),
            size_bytes: 128,
            sha256: "abc123".to_string(),
            inbox_path: "/tmp/patch.diff".to_string(),
            secret_warnings: 0,
            verified_signature: true,
            status: "quarantined".to_string(),
            accepted_path: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            updated_at: chrono::Utc::now().to_rfc3339(),
        })
        .expect("insert mesh transfer");

    let port = spawn_test_server(storage, Some("parity-tok")).await;

    // 1. 列出全部路演剧目并逐一实跑验证 HTTP 200
    let (st_sc, _, body_sc) = http_call(port, "GET", "/api/v1/demo/scenarios", None, None).await;
    assert_eq!(st_sc, 200);
    let sc_json: Value = serde_json::from_str(&body_sc).expect("scenarios json");
    let scenarios = sc_json["data"].as_array().expect("scenarios array");
    assert!(scenarios.len() >= 6, "应至少包含 6 幕路演剧目");
    for sc in scenarios {
        let sid = sc["id"].as_str().expect("scenario id");
        let payload = json!({ "scenario_id": sid }).to_string();
        let (st, _, b) = http_call(
            port,
            "POST",
            "/api/v1/demo/run",
            Some("parity-tok"),
            Some(&payload),
        )
        .await;
        assert_eq!(st, 200, "demo scenario {} failed: {}", sid, b);
        assert!(b.contains("\"hero_metrics\""), "scenario {} missing hero_metrics", sid);
        assert!(b.contains("\"without_body\""), "scenario {} missing without_body", sid);
    }
    let (st_rst, _, _) =
        http_call(port, "POST", "/api/v1/demo/reset", Some("parity-tok"), Some("{}")).await;
    assert_eq!(st_rst, 200);

    // 2. 记忆写入（含 troubleshooting 别名 + 密钥脱敏 + 非法类型 400）& 检索 & 审计
    let (st_m1, _, b_m1) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("parity-tok"),
        Some(r#"{"memory_type":"troubleshooting","content":"修复端口冲突与 OPENAI_API_KEY=sk-abcdef1234567890abcd"}"#),
    )
    .await;
    assert_eq!(st_m1, 200, "troubleshooting memory add failed: {}", b_m1);
    assert!(b_m1.contains("\"memory_type\":\"experience\""));

    let (st_m_bad, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("parity-tok"),
        Some(r#"{"memory_type":"bogus_type","content":"should reject"}"#),
    )
    .await;
    assert_eq!(st_m_bad, 400, "invalid memory_type must return 400");

    let (st_ms, _, b_ms) = http_call(
        port,
        "GET",
        "/api/v1/memories/search?q=%E7%AB%AF%E5%8F%A3&hybrid=false",
        None,
        None,
    )
    .await;
    assert_eq!(st_ms, 200);
    assert!(!b_ms.contains("sk-abcdef1234567890abcd"), "secret must be redacted");
    assert!(!b_ms.contains("\"agent-body.recall_receipt.v1\""));

    let (st_ms_rc, _, b_ms_rc) = http_call(
        port,
        "GET",
        "/api/v1/memories/search?q=sk-receipt-probe-secret-99999&hybrid=false&include_receipt=true",
        None,
        None,
    )
    .await;
    assert_eq!(st_ms_rc, 200);
    assert!(b_ms_rc.contains("\"receipt\""));
    assert!(b_ms_rc.contains("\"agent-body.recall_receipt.v1\""));
    assert!(b_ms_rc.contains("\"query_sha256\""));
    assert!(!b_ms_rc.contains("sk-receipt-probe-secret-99999"), "receipt must not echo raw query secret");

    let (st_ma, _, _) = http_call(port, "GET", "/api/v1/memories/audit", None, None).await;
    assert_eq!(st_ma, 200);

    // P2: 记忆修订链 (supersedes_id + expected_version + evidence_refs), GET history, POST retire + CAS 409
    let (st_r1, _, b_r1) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("parity-tok"),
        Some(r#"{"memory_type":"decision","content":"web e2e revision v1","evidence_refs":["file:src/main.rs"]}"#),
    )
    .await;
    assert_eq!(st_r1, 200, "revision v1 add failed: {}", b_r1);
    let r1_json: serde_json::Value = serde_json::from_str(&b_r1).expect("r1 json");
    let r1_id = r1_json["data"]["id"].as_str().expect("r1 id").to_string();
    assert_eq!(r1_json["data"]["version"], 1);

    let (st_r_conflict, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("parity-tok"),
        Some(&format!(
            r#"{{"memory_type":"decision","content":"stale cas","supersedes_id":"{}","expected_version":5}}"#,
            r1_id
        )),
    )
    .await;
    assert_eq!(st_r_conflict, 409, "CAS version mismatch should return 409");

    let (st_r2, _, b_r2) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("parity-tok"),
        Some(&format!(
            r#"{{"memory_type":"decision","content":"web e2e revision v2","supersedes_id":"{}","expected_version":1,"evidence_refs":["https://example.com/spec"]}}"#,
            r1_id
        )),
    )
    .await;
    assert_eq!(st_r2, 200, "revision v2 supersede failed: {}", b_r2);
    let r2_json: serde_json::Value = serde_json::from_str(&b_r2).expect("r2 json");
    let r2_id = r2_json["data"]["id"].as_str().expect("r2 id").to_string();
    assert_eq!(r2_json["data"]["version"], 2);
    assert_eq!(r2_json["data"]["superseded_id"], r1_id);

    let (st_hist, _, b_hist) = http_call(
        port,
        "GET",
        &format!("/api/v1/memories/audit?history_id={}", r1_id),
        None,
        None,
    )
    .await;
    assert_eq!(st_hist, 200, "history query failed: {}", b_hist);
    let hist_json: serde_json::Value = serde_json::from_str(&b_hist).expect("hist json");
    assert_eq!(hist_json["data"]["history"]["total_revisions"], 2);
    assert_eq!(hist_json["data"]["history"]["latest_id"], r2_id);

    let (st_ret_bad, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/audit",
        Some("parity-tok"),
        Some(&format!(r#"{{"retire_id":"{}","expected_version":1}}"#, r2_id)),
    )
    .await;
    assert_eq!(st_ret_bad, 409, "retire CAS mismatch should return 409");

    let (st_ret_ok, _, b_ret_ok) = http_call(
        port,
        "POST",
        "/api/v1/memories/audit",
        Some("parity-tok"),
        Some(&format!(
            r#"{{"retire_id":"{}","expected_version":2,"retire_reason":"web e2e retire"}}"#,
            r2_id
        )),
    )
    .await;
    assert_eq!(st_ret_ok, 200, "retire failed: {}", b_ret_ok);
    let ret_ok_json: serde_json::Value = serde_json::from_str(&b_ret_ok).expect("retire json");
    assert_eq!(ret_ok_json["data"]["retire"]["new_status"], "outdated");

    // 3. Placement suggest / learn + Asset register / search + Brief
    let (st_ps, _, b_ps) = http_call(
        port,
        "POST",
        "/api/v1/placement/suggest",
        Some("parity-tok"),
        Some(r#"{"object_type":"script","name":"health_probe","intent":"定期巡检脚本"}"#),
    )
    .await;
    assert_eq!(st_ps, 200, "placement suggest failed: {}", b_ps);
    assert!(b_ps.contains("\"suggested_path\""));

    let (st_pl, _, _) = http_call(port, "GET", "/api/v1/placement/learn?min_samples=3", None, None).await;
    assert_eq!(st_pl, 200);

    let (st_ar, _, _) = http_call(
        port,
        "POST",
        "/api/v1/assets/register",
        Some("parity-tok"),
        Some(r#"{"path":"/tmp/web_e2e_asset.rs","asset_type":"script","description":"Web E2E 测试资产"}"#),
    )
    .await;
    assert_eq!(st_ar, 200);

    let (st_as, _, b_as) =
        http_call(port, "GET", "/api/v1/assets/search?q=web_e2e_asset&detail=micro", None, None)
            .await;
    assert_eq!(st_as, 200);
    assert!(b_as.contains("web_e2e_asset.rs"));
    assert!(b_as.contains("\"match_tier\""));

    let (st_ab_cmp, _, b_ab_cmp) = http_call(
        port,
        "POST",
        "/api/v1/body/ab-compare",
        Some("parity-tok"),
        Some(r#"{"query":"Cargo","limit":5,"hybrid":true,"use_fuzzy_index":true}"#),
    )
    .await;
    assert_eq!(st_ab_cmp, 200, "ab-compare failed: {}", b_ab_cmp);
    assert!(b_ab_cmp.contains("\"superset_satisfied\""));
    assert!(b_ab_cmp.contains("\"baseline_engine\""));
    assert!(b_ab_cmp.contains("\"common_paths\""));
    assert!(b_ab_cmp.contains("\"missed_by_body\""));

    let (st_br, _, b_br) =
        http_call(port, "GET", "/api/v1/brief?intent=sqlite&budget=800", None, None).await;
    assert_eq!(st_br, 200);
    assert!(b_br.contains("\"markdown\""));

    let (st_br_rc, _, b_br_rc) = http_call(
        port,
        "GET",
        "/api/v1/brief?intent=sk-brief-secret-12345678&budget=800&include_receipt=true",
        None,
        None,
    )
    .await;
    assert_eq!(st_br_rc, 200);
    assert!(b_br_rc.contains("\"receipt\""));
    assert!(b_br_rc.contains("\"agent-body.recall_receipt.v1\""));
    assert!(b_br_rc.contains("\"query_sha256\""));
    assert!(!b_br_rc.contains("sk-brief-secret-12345678"), "brief receipt must redact raw query");

    // 4. Hooks pre / post (含碰壁自愈处方) / generate
    let (st_hp, _, _) = http_call(
        port,
        "POST",
        "/api/v1/hooks/pre",
        Some("parity-tok"),
        Some(r#"{"tool_name":"run_command","args":{"command":"psql -p 5432"}}"#),
    )
    .await;
    assert_eq!(st_hp, 200);

    let (st_hpost, _, b_hpost) = http_call(
        port,
        "POST",
        "/api/v1/hooks/post",
        Some("parity-tok"),
        Some(r#"{"tool_name":"run_command","args":{"command":"curl http://127.0.0.1:59999"},"success":false,"error_output":"Connection refused on port 59999"}"#),
    )
    .await;
    assert_eq!(st_hpost, 200, "hooks post failed: {}", b_hpost);
    assert!(b_hpost.contains("\"recovery_prescription\""));

    for client in ["agy", "cursor", "claude", "git"] {
        let (st_hg, _, _) = http_call(
            port,
            "GET",
            &format!("/api/v1/hooks/generate?client={}", client),
            None,
            None,
        )
        .await;
        assert_eq!(st_hg, 200, "hooks generate {} failed", client);
    }
    let (st_hg_bad, _, _) =
        http_call(port, "GET", "/api/v1/hooks/generate?client=invalid_client", None, None).await;
    assert_eq!(st_hg_bad, 400);

    // 4b. Sovereign Ledger 只读 REST 端点、WebUI 面板与 arbitrary path 防护
    let (st_sl, _, b_sl) =
        http_call(port, "GET", "/api/v1/body/sovereign-ledger?latest=3", None, None).await;
    assert_eq!(st_sl, 200, "sovereign-ledger failed: {}", b_sl);
    let sl_json: Value = serde_json::from_str(&b_sl).expect("valid sovereign ledger json");
    assert_eq!(
        sl_json.get("schema_version").and_then(|v| v.as_str()),
        Some("agent-body.sovereign_ledger.v1")
    );
    let qb = sl_json
        .get("quadrant_b_vendor_conflict")
        .expect("quadrant_b_vendor_conflict");
    assert!(qb.get("brains_enforced").and_then(|v| v.as_array()).is_some());
    assert!(qb.get("brains_read_only").and_then(|v| v.as_array()).is_some());
    let qc = sl_json
        .get("quadrant_c_hard_limits")
        .expect("quadrant_c_hard_limits");
    assert!(qc.get("cross_brain_handoff_count").and_then(|v| v.as_u64()).is_some());
    if let Some(rows) = sl_json.get("per_brain").and_then(|v| v.as_array()) {
        for row in rows {
            assert!(
                row.get("effective_input_cost_units").is_some(),
                "missing effective_input_cost_units in row: {}",
                row
            );
        }
    }
    let (st_idx, _, b_idx) = http_call(port, "GET", "/", None, None).await;
    assert_eq!(st_idx, 200);
    assert!(b_idx.contains("btn-hooks-sovereign-ledger"));
    assert!(b_idx.contains("btn-hooks-cross-digests"));
    assert!(b_idx.contains("btn-hooks-prune-stale"));
    assert!(b_idx.contains("hooks-rb-client"));
    assert!(b_idx.contains("hooks-rb-context-window"));
    assert!(b_idx.contains("modified_on_disk"));
    assert!(b_idx.contains("missing_on_disk"));
    assert!(b_idx.contains("ttl_expired"));
    let (st_js, _, b_js) = http_call(port, "GET", "/app.js", None, None).await;
    assert_eq!(st_js, 200);
    assert!(b_js.contains("runSovereignLedger"));
    assert!(b_js.contains("loadCrossSessionDigests"));
    assert!(b_js.contains("pruneStaleCrossSessionDigests"));
    assert!(b_js.contains("syncPruneStaleButton"));
    assert!(b_js.contains("filterCrossSessionByStatus"));
    assert!(b_js.contains("stale_by_reason"));
    assert!(b_js.contains("removed_by_reason"));
    assert!(b_js.contains("cross_session_net_saved_bytes"));

    // 自包含回放样本，避免 CI 干净 $HOME 下因无宿主机 transcript 而返回 400
    let replay_tmp = tempfile::tempdir().expect("replay tempdir");
    let replay_brain = replay_tmp.path().join("replay_brain");
    let replay_logs = replay_brain
        .join("e2e-replay-sess")
        .join(".system_generated")
        .join("logs");
    std::fs::create_dir_all(&replay_logs).expect("create replay log dir");
    let replay_tp = replay_logs.join("transcript_full.jsonl");
    let replay_jsonl = format!(
        "{}\n{}\n",
        json!({
            "step_index": 1,
            "type": "PLANNER_RESPONSE",
            "input_tokens": 2000,
            "tool_calls": [{ "name": "Read", "args": { "file_path": "/repo/src/lib.rs" } }]
        }),
        json!({
            "step_index": 2,
            "type": "GENERIC",
            "content": "pub fn e2e_replay_sample() -> u32 { 42 }\n"
        })
    );
    std::fs::write(&replay_tp, replay_jsonl).expect("write replay fixture");

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }
    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            if let Some(v) = &self.prev {
                std::env::set_var(self.key, v);
            } else {
                std::env::remove_var(self.key);
            }
        }
    }
    let _brain_guard = EnvVarGuard {
        key: "AGENT_BODY_TOKEN_AUDIT_BRAIN_DIR",
        prev: std::env::var_os("AGENT_BODY_TOKEN_AUDIT_BRAIN_DIR"),
    };
    std::env::set_var("AGENT_BODY_TOKEN_AUDIT_BRAIN_DIR", &replay_brain);

    let (st_rb_cw, _, b_rb_cw) = http_call(
        port,
        "GET",
        "/api/v1/hooks/replay-bench?latest=1&context_window=128000",
        None,
        None,
    )
    .await;
    drop(_brain_guard);
    assert_eq!(st_rb_cw, 200, "replay-bench context_window body: {}", b_rb_cw);
    let rb_cw_json: Value = serde_json::from_str(&b_rb_cw).expect("replay-bench json");
    assert_eq!(
        rb_cw_json.get("context_window_tokens").and_then(|v| v.as_u64()),
        Some(128000)
    );

    let (st_csd, _, b_csd) = http_call(
        port,
        "GET",
        "/api/v1/hooks/read-ledger/cross-session",
        None,
        None,
    )
    .await;
    assert_eq!(st_csd, 200, "cross-session digests body: {}", b_csd);
    let csd_json: Value = serde_json::from_str(&b_csd).expect("cross-session digests json");
    assert_eq!(csd_json.get("max_entries").and_then(|v| v.as_u64()), Some(256));
    assert!(csd_json["stale_by_reason"]["modified_on_disk"].is_u64());
    assert!(csd_json["stale_by_reason"]["missing_on_disk"].is_u64());
    assert!(csd_json["stale_by_reason"]["ttl_expired"].is_u64());
    assert!(csd_json.get("by_workspace").and_then(|v| v.as_array()).is_some());
    assert!(csd_json.get("by_client").and_then(|v| v.as_array()).is_some());
    assert!(csd_json.get("entries").and_then(|v| v.as_array()).is_some());

    let (st_csd_mod, _, _) = http_call(
        port,
        "GET",
        "/api/v1/hooks/read-ledger/cross-session?status=modified_on_disk",
        None,
        None,
    )
    .await;
    assert_eq!(st_csd_mod, 200, "status=modified_on_disk query must succeed");

    let (st_csd_bad, _, _) = http_call(
        port,
        "GET",
        "/api/v1/hooks/read-ledger/cross-session?path=/etc/passwd",
        None,
        None,
    )
    .await;
    assert_eq!(
        st_csd_bad, 400,
        "cross-session digests must reject arbitrary path query"
    );

    // Prune endpoint: unauth 401, arbitrary path 400, dry_run 200 with envelope data
    let (st_pr_401, _, _) = http_call(
        port,
        "POST",
        "/api/v1/hooks/read-ledger/cross-session/prune",
        None,
        Some(r#"{"dry_run":true}"#),
    )
    .await;
    assert_eq!(st_pr_401, 401, "prune without token must return 401");

    let (st_pr_403, _, _) = http_call(
        port,
        "POST",
        "/api/v1/hooks/read-ledger/cross-session/prune",
        Some("parity-tok"),
        Some(r#"{"path":"/etc/passwd","dry_run":true}"#),
    )
    .await;
    assert_eq!(st_pr_403, 403, "PDP must block protected path /etc/passwd");

    let (st_pr_400, _, _) = http_call(
        port,
        "POST",
        "/api/v1/hooks/read-ledger/cross-session/prune",
        Some("parity-tok"),
        Some(r#"{"path":"/tmp/arbitrary-cross-ledger","dry_run":true}"#),
    )
    .await;
    assert_eq!(st_pr_400, 400, "prune handler must reject arbitrary path");

    let (st_pr_bad_r, _, _) = http_call(
        port,
        "POST",
        "/api/v1/hooks/read-ledger/cross-session/prune",
        Some("parity-tok"),
        Some(r#"{"dry_run":true,"reason":"invalid"}"#),
    )
    .await;
    assert_eq!(st_pr_bad_r, 400, "prune handler must reject invalid reason");

    let (st_pr_ok, _, b_pr_ok) = http_call(
        port,
        "POST",
        "/api/v1/hooks/read-ledger/cross-session/prune",
        Some("parity-tok"),
        Some(r#"{"dry_run":true}"#),
    )
    .await;
    assert_eq!(st_pr_ok, 200, "prune dry_run body: {}", b_pr_ok);
    let pr_json: Value = serde_json::from_str(&b_pr_ok).expect("prune json");
    assert_eq!(pr_json["code"], 200);
    assert_eq!(pr_json["data"]["dry_run"], true);
    assert!(pr_json["data"]["remaining_entries"].is_u64());
    assert!(pr_json["data"]["removed_by_reason"]["modified_on_disk"].is_u64());
    assert!(pr_json["data"]["removed_by_reason"]["missing_on_disk"].is_u64());
    assert!(pr_json["data"]["removed_by_reason"]["ttl_expired"].is_u64());

    let (st_ta_bad, _, _) = http_call(
        port,
        "GET",
        "/api/v1/hooks/token-audit?sovereign=1&path=/etc/passwd",
        None,
        None,
    )
    .await;
    assert_eq!(st_ta_bad, 400, "token-audit must reject arbitrary path query");

    // 5. Mesh query dialogue_inbox / transfer_inbox 必须命中注入 storage（Bug #4 回归锁死）
    let (st_md, _, b_md) =
        http_call(port, "GET", "/api/v1/mesh/query?action=dialogue_inbox", None, None).await;
    assert_eq!(st_md, 200);
    assert!(
        b_md.contains("dlg-injected-1"),
        "mesh dialogue_inbox must query injected storage, got: {}",
        b_md
    );
    let (st_mt, _, b_mt) =
        http_call(port, "GET", "/api/v1/mesh/query?action=transfer_inbox", None, None).await;
    assert_eq!(st_mt, 200);
    assert!(
        b_mt.contains("tr-injected-1"),
        "mesh transfer_inbox must query injected storage, got: {}",
        b_mt
    );

    // 6. Analytics heatmap / trend / export (安全路径成功 + 非法路径 403) + Prometheus /metrics
    let (st_hm, _, b_hm) = http_call(port, "GET", "/api/v1/analytics/heatmap?days=7", None, None).await;
    assert_eq!(st_hm, 200, "heatmap body: {}", b_hm);
    let (st_tr, _, _) = http_call(port, "GET", "/api/v1/analytics/trend?days=7", None, None).await;
    assert_eq!(st_tr, 200);

    let (st_exp_bad, _, _) = http_call(
        port,
        "POST",
        "/api/v1/analytics/export",
        Some("parity-tok"),
        Some(r#"{"table":"assets","output_path":"/etc/forbidden.csv"}"#),
    )
    .await;
    assert_eq!(st_exp_bad, 403, "non-temp export path must return 403");

    let tmp_out = tempfile::tempdir().expect("tempdir");
    let safe_csv = tmp_out.path().join("web_export.csv");
    let exp_payload = json!({"table": "assets", "output_path": safe_csv.to_string_lossy()}).to_string();
    let (st_exp_ok, _, _) = http_call(
        port,
        "POST",
        "/api/v1/analytics/export",
        Some("parity-tok"),
        Some(&exp_payload),
    )
    .await;
    assert_eq!(st_exp_ok, 200);
    assert!(safe_csv.exists());

    let (st_met, hdr_met, b_met) = http_call(port, "GET", "/metrics", None, None).await;
    assert_eq!(st_met, 200);
    assert!(hdr_met.contains("X-Trace-Id:"));
    assert!(hdr_met.contains("traceparent:"));
    assert!(b_met.contains("# HELP"));

    // 7. 404 & 400 & 401 边界检查
    let (st_404, _, _) = http_call(port, "GET", "/api/v1/does-not-exist", None, None).await;
    assert_eq!(st_404, 404);
    let (st_401, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("wrong-token"),
        Some(r#"{"content":"x"}"#),
    )
    .await;
    assert_eq!(st_401, 401);
    let (st_400, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/add",
        Some("parity-tok"),
        Some("{broken json"),
    )
    .await;
    assert_eq!(st_400, 400);
}

#[test]
fn test_web_non_loopback_without_auth_token_forbids_writes_and_gc() {
    let storage: Arc<dyn StorageProvider> =
        Arc::new(SqliteStorageProvider::open_in_memory().expect("mem db"));
    let start = Instant::now();

    // 非回环绑定 + 未配置 auth_token 时，写操作与敏感端点必须强制返回 403 Forbidden
    for (method, path) in [
        (Method::Post, "/api/v1/benchmark/run"),
        (Method::Post, "/api/v1/memories/add"),
        (Method::Post, "/api/v1/locks/acquire"),
        (Method::Post, "/api/v1/body/handoff"),
        (Method::Get, "/api/v1/env/gc"),
        (Method::Get, "/api/v1/memories/search?q=secret"),
        (Method::Get, "/api/v1/audit/events"),
        (Method::Get, "/api/v1/body/checkpoints"),
        (Method::Get, "/api/v1/sessions/stream"),
    ] {
        let raw = format!(
            "{} {} HTTP/1.1\r\nHost: 0.0.0.0\r\nContent-Length: 2\r\n\r\n{{}}",
            method.as_str(),
            path
        );
        let req = HttpRequest::parse(raw.as_bytes()).expect("parse req");
        let resp = WebServer::route_request_arc_with_policy(
            &req,
            storage.clone(),
            &start,
            &None,
            true,
        );
        assert_eq!(
            resp.status,
            StatusCode::FORBIDDEN,
            "non-loopback unauthenticated {} {} must return 403",
            method.as_str(),
            path
        );
    }

    // 只读健康检查仍应放行 200 OK
    let req_ok = HttpRequest::parse(b"GET /api/v1/health HTTP/1.1\r\nHost: 0.0.0.0\r\n\r\n")
        .expect("parse health");
    let resp_ok = WebServer::route_request_arc_with_policy(&req_ok, storage, &start, &None, true);
    assert_eq!(resp_ok.status, StatusCode::OK);
}

#[test]
fn test_web_non_loopback_sensitive_reads_require_configured_token() {
    let storage: Arc<dyn StorageProvider> =
        Arc::new(SqliteStorageProvider::open_in_memory().expect("mem db"));
    let start = Instant::now();
    let token = Some("non-loopback-read-token".to_string());

    for path in [
        "/api/v1/memories/search?q=secret",
        "/api/v1/audit/events",
        "/api/v1/body/checkpoints",
        "/api/v1/sessions/stream",
    ] {
        let raw = format!("GET {} HTTP/1.1\r\nHost: 0.0.0.0\r\n\r\n", path);
        let req = HttpRequest::parse(raw.as_bytes()).expect("parse req");
        let resp = WebServer::route_request_arc_with_policy(
            &req,
            storage.clone(),
            &start,
            &token,
            true,
        );
        assert_eq!(resp.status, StatusCode::UNAUTHORIZED, "missing token for {}", path);
    }

    let raw = "GET /api/v1/body/manifest HTTP/1.1\r\nHost: 0.0.0.0\r\nAuthorization: Bearer non-loopback-read-token\r\n\r\n";
    let req = HttpRequest::parse(raw.as_bytes()).expect("parse authorized req");
    let resp = WebServer::route_request_arc_with_policy(&req, storage, &start, &token, true);
    assert_eq!(resp.status, StatusCode::OK);
}

async fn spawn_test_server_on_host(
    host: &str,
    storage: Arc<dyn StorageProvider>,
    auth_token: Option<&str>,
) -> u16 {
    let listener = tokio::net::TcpListener::bind(format!("{}:0", host))
        .await
        .expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();

    let server = WebServer::new(
        WebConfig {
            host: host.to_string(),
            port,
            auth_token: auth_token.map(String::from),
        },
        storage,
    );
    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::task::yield_now().await;
    port
}

async fn http_call_with_headers(
    port: u16,
    method: &str,
    path: &str,
    host_hdr: &str,
    origin: Option<&str>,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .expect("connect server");
    let payload = body.unwrap_or("");
    let origin_hdr = match origin {
        Some(o) => format!("Origin: {}\r\n", o),
        None => String::new(),
    };
    let auth_hdr = match token {
        Some(t) => format!("Authorization: Bearer {}\r\n", t),
        None => String::new(),
    };
    let ct_hdr = if body.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\n{}{}{}Connection: close\r\n\r\n{}",
        method, path, host_hdr, origin_hdr, auth_hdr, ct_hdr, payload
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    stream.flush().await.expect("flush");

    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match tokio::time::timeout(Duration::from_secs(20), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            Ok(Err(_)) => break,
        }
    }
    let full = String::from_utf8_lossy(&buf).to_string();
    let (hdrs, body_str) = full.split_once("\r\n\r\n").unwrap_or((&full, ""));
    let status = hdrs
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, hdrs.to_string(), body_str.to_string())
}

async fn http_call_sse_head(
    port: u16,
    path: &str,
    host_hdr: &str,
    origin: Option<&str>,
    token: Option<&str>,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port))
        .await
        .expect("connect sse server");
    let origin_hdr = match origin {
        Some(o) => format!("Origin: {}\r\n", o),
        None => String::new(),
    };
    let auth_hdr = match token {
        Some(t) => format!("Authorization: Bearer {}\r\n", t),
        None => String::new(),
    };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\n{}{}Accept: text/event-stream\r\nConnection: close\r\n\r\n",
        path, host_hdr, origin_hdr, auth_hdr
    );
    stream.write_all(req.as_bytes()).await.expect("write sse req");
    stream.flush().await.expect("flush sse req");

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf);
                if let Some((hdrs, body_str)) = text.split_once("\r\n\r\n") {
                    let status = hdrs
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|s| s.parse::<u16>().ok())
                        .unwrap_or(0);
                    if status != 200 || (body_str.contains("data:") && body_str.contains("\n\n")) {
                        break;
                    }
                }
            }
            Ok(Err(_)) => break,
        }
    }
    let full = String::from_utf8_lossy(&buf).to_string();
    let (hdrs, body_str) = full.split_once("\r\n\r\n").unwrap_or((&full, ""));
    let status = hdrs
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, hdrs.to_string(), body_str.to_string())
}

#[tokio::test]
async fn test_web_non_loopback_browser_protocol_matrix() {
    // 2x2 部署拓扑 × 浏览器真实协议头矩阵:
    //   1. 0.0.0.0 + auth_token: 无 Token -> 401; 同源 + Bearer (GET/POST/SSE//metrics) -> 200; 恶意 Origin -> 403
    //   2. 0.0.0.0 + auth_token=None: /health -> 200; 其余 API/SSE/POST -> 403
    //   3. 127.0.0.1 + auth_token: 读 GET/SSE -> 200; 无 Token POST -> 401; 有 Token 同源 POST -> 200; 恶意 Origin -> 403
    //   4. 127.0.0.1 + auth_token=None: GET/SSE -> 200; 无 Token POST -> 403; 恶意 Origin POST -> 403

    // --- Quadrant 1: 0.0.0.0 + auth_token ---
    {
        let storage: Arc<dyn StorageProvider> =
            Arc::new(SqliteStorageProvider::open_in_memory().expect("q1 mem db"));
        let port = spawn_test_server_on_host("0.0.0.0", storage, Some("lan-matrix-tok")).await;
        let host_hdr = format!("192.0.2.10:{}", port);
        let same_origin = format!("http://192.0.2.10:{}", port);

        let (st_health, _, _) =
            http_call_with_headers(port, "GET", "/api/v1/health", &host_hdr, None, None, None)
                .await;
        assert_eq!(st_health, 200, "Q1 health must be public");

        for (method, path, body) in [
            ("GET", "/api/v1/overview", None),
            ("GET", "/metrics", None),
            ("POST", "/api/v1/links/repair", Some("{}")),
            ("POST", "/api/v1/benchmark/run", Some(r#"{"suite":"W1","save":false}"#)),
        ] {
            let (st, _, b) = http_call_with_headers(
                port,
                method,
                path,
                &host_hdr,
                Some(&same_origin),
                None,
                body,
            )
            .await;
            assert_eq!(st, 401, "Q1 missing token {} {} -> {}, body={}", method, path, st, b);
        }
        for sse_path in ["/api/v1/stream", "/api/v1/sessions/stream"] {
            let (st, _, b) =
                http_call_sse_head(port, sse_path, &host_hdr, Some(&same_origin), None).await;
            assert_eq!(st, 401, "Q1 missing token SSE {} -> {}, body={}", sse_path, st, b);
        }

        // Same-origin + valid Bearer Token positive checks
        for path in [
            "/api/v1/overview",
            "/api/v1/sessions/active",
            "/api/v1/sessions/tool-stats",
            "/api/v1/sessions/statements",
            "/api/v1/sessions/dashboard",
        ] {
            let (st, _, b) = http_call_with_headers(
                port,
                "GET",
                path,
                &host_hdr,
                Some(&same_origin),
                Some("lan-matrix-tok"),
                None,
            )
            .await;
            assert_eq!(st, 200, "Q1 auth GET {} -> {}, body={}", path, st, b);
        }

        let (st_metrics, _, body_metrics) = http_call_with_headers(
            port,
            "GET",
            "/metrics",
            &host_hdr,
            Some(&same_origin),
            Some("lan-matrix-tok"),
            None,
        )
        .await;
        assert_eq!(st_metrics, 200, "Q1 /metrics -> {}", st_metrics);
        assert!(body_metrics.contains("agent_body_homeostasis_score"));

        for (path, payload) in [
            ("/api/v1/links/repair", "{}"),
            ("/api/v1/benchmark/run", r#"{"suite":"W1","save":false}"#),
            ("/api/v1/memories/add", r#"{"memory_type":"fact","content":"non-loopback matrix test"}"#),
        ] {
            let (st, _, b) = http_call_with_headers(
                port,
                "POST",
                path,
                &host_hdr,
                Some(&same_origin),
                Some("lan-matrix-tok"),
                Some(payload),
            )
            .await;
            assert_eq!(st, 200, "Q1 same-origin POST {} -> {}, body={}", path, st, b);
        }

        let (st_sse1, hdr_sse1, body_sse1) = http_call_sse_head(
            port,
            "/api/v1/stream",
            &host_hdr,
            Some(&same_origin),
            Some("lan-matrix-tok"),
        )
        .await;
        assert_eq!(st_sse1, 200, "Q1 /api/v1/stream -> {}", st_sse1);
        assert!(hdr_sse1.to_ascii_lowercase().contains("x-accel-buffering: no"));
        assert!(body_sse1.contains("welcome"), "unexpected sse1 body: {}", body_sse1);

        let (st_sse2, hdr_sse2, body_sse2) = http_call_sse_head(
            port,
            "/api/v1/sessions/stream",
            &host_hdr,
            Some(&same_origin),
            Some("lan-matrix-tok"),
        )
        .await;
        assert_eq!(st_sse2, 200, "Q1 /api/v1/sessions/stream -> {}", st_sse2);
        assert!(hdr_sse2.to_ascii_lowercase().contains("x-accel-buffering: no"));
        assert!(body_sse2.contains("snapshot"), "unexpected sse2 body: {}", body_sse2);

        // Hostile Origins even with valid Bearer Token -> 403 Untrusted Origin
        for bad_origin in [
            "https://evil.example".to_string(),
            "http://192.0.2.10:9999".to_string(),
            format!("http://evil.example@192.0.2.10:{}", port),
        ] {
            let (st_bad, _, body_bad) = http_call_with_headers(
                port,
                "POST",
                "/api/v1/links/repair",
                &host_hdr,
                Some(&bad_origin),
                Some("lan-matrix-tok"),
                Some("{}"),
            )
            .await;
            assert_eq!(st_bad, 403, "Q1 hostile origin {} must be 403", bad_origin);
            assert!(body_bad.contains("Untrusted Origin"), "unexpected body: {}", body_bad);
        }
    }

    // --- Quadrant 2: 0.0.0.0 + auth_token=None ---
    {
        let storage: Arc<dyn StorageProvider> =
            Arc::new(SqliteStorageProvider::open_in_memory().expect("q2 mem db"));
        let port = spawn_test_server_on_host("0.0.0.0", storage, None).await;
        let host_hdr = format!("192.0.2.10:{}", port);
        let same_origin = format!("http://192.0.2.10:{}", port);

        let (st_health, _, _) =
            http_call_with_headers(port, "GET", "/api/v1/health", &host_hdr, None, None, None)
                .await;
        assert_eq!(st_health, 200);

        for (method, path, body) in [
            ("GET", "/api/v1/overview", None),
            ("GET", "/metrics", None),
            ("POST", "/api/v1/links/repair", Some("{}")),
        ] {
            let (st, _, _) = http_call_with_headers(
                port,
                method,
                path,
                &host_hdr,
                Some(&same_origin),
                None,
                body,
            )
            .await;
            assert_eq!(st, 403, "Q2 no-token 0.0.0.0 {} {} must be 403", method, path);
        }
        for sse_path in ["/api/v1/stream", "/api/v1/sessions/stream"] {
            let (st, _, _) =
                http_call_sse_head(port, sse_path, &host_hdr, Some(&same_origin), None).await;
            assert_eq!(st, 403, "Q2 no-token 0.0.0.0 SSE {} must be 403", sse_path);
        }
    }

    // --- Quadrant 3: 127.0.0.1 + auth_token ---
    {
        let storage: Arc<dyn StorageProvider> =
            Arc::new(SqliteStorageProvider::open_in_memory().expect("q3 mem db"));
        let port = spawn_test_server_on_host("127.0.0.1", storage, Some("loop-matrix-tok")).await;
        let host_hdr = format!("127.0.0.1:{}", port);
        let same_origin = format!("http://127.0.0.1:{}", port);

        for path in ["/api/v1/overview", "/metrics"] {
            let (st, _, _) =
                http_call_with_headers(port, "GET", path, &host_hdr, None, None, None).await;
            assert_eq!(st, 200, "Q3 loopback GET {} without token should be 200", path);
        }
        let (st_sse, _, body_sse) =
            http_call_sse_head(port, "/api/v1/stream", &host_hdr, None, None).await;
        assert_eq!(st_sse, 200);
        assert!(body_sse.contains("welcome"));

        let (st_unauth_post, _, _) = http_call_with_headers(
            port,
            "POST",
            "/api/v1/links/repair",
            &host_hdr,
            Some(&same_origin),
            None,
            Some("{}"),
        )
        .await;
        assert_eq!(st_unauth_post, 401);

        let (st_auth_post, _, _) = http_call_with_headers(
            port,
            "POST",
            "/api/v1/links/repair",
            &host_hdr,
            Some(&same_origin),
            Some("loop-matrix-tok"),
            Some("{}"),
        )
        .await;
        assert_eq!(st_auth_post, 200);

        let (st_evil, _, _) = http_call_with_headers(
            port,
            "POST",
            "/api/v1/links/repair",
            &host_hdr,
            Some("https://evil.example"),
            Some("loop-matrix-tok"),
            Some("{}"),
        )
        .await;
        assert_eq!(st_evil, 403);
    }

    // --- Quadrant 4: 127.0.0.1 + auth_token=None ---
    {
        let storage: Arc<dyn StorageProvider> =
            Arc::new(SqliteStorageProvider::open_in_memory().expect("q4 mem db"));
        let port = spawn_test_server_on_host("127.0.0.1", storage, None).await;
        let host_hdr = format!("127.0.0.1:{}", port);
        let same_origin = format!("http://127.0.0.1:{}", port);

        for path in ["/api/v1/overview", "/metrics"] {
            let (st, _, _) =
                http_call_with_headers(port, "GET", path, &host_hdr, None, None, None).await;
            assert_eq!(st, 200);
        }
        let (st_sse, _, _) =
            http_call_sse_head(port, "/api/v1/stream", &host_hdr, None, None).await;
        assert_eq!(st_sse, 200);

        let (st_post, _, _) = http_call_with_headers(
            port,
            "POST",
            "/api/v1/links/repair",
            &host_hdr,
            Some(&same_origin),
            None,
            Some("{}"),
        )
        .await;
        assert_eq!(st_post, 403);

        let (st_evil, _, _) = http_call_with_headers(
            port,
            "POST",
            "/api/v1/links/repair",
            &host_hdr,
            Some("https://evil.example"),
            None,
            Some("{}"),
        )
        .await;
        assert_eq!(st_evil, 403);
    }
}

#[tokio::test]
async fn test_web_anti_entropy_full_6d_sqlite_parity() {
    use agent_body::storage::models::AssetSegmentRecord;
    use agent_body::storage::Storage;

    let storage = Storage::open_in_memory().expect("open in-memory storage");
    assert!(
        storage.sqlite_provider().is_some(),
        "Storage::open_in_memory must retain sqlite_provider"
    );

    // Seed an orphan segment pointing to a non-existent asset path.
    let orphan_path = "/tmp/nonexistent-anti-entropy-orphan-doc.md";
    storage
        .replace_asset_segments(
            orphan_path,
            &[AssetSegmentRecord {
                id: "seg-orphan-web-e2e-1".to_string(),
                asset_path: orphan_path.to_string(),
                segment_index: 0,
                segment_kind: "paragraph".to_string(),
                locator: "L1-L3".to_string(),
                title: Some("Orphan".to_string()),
                content_text: "orphan segment content for anti-entropy web parity test".to_string(),
                semantic_summary: "orphan summary".to_string(),
                entities_json: "[]".to_string(),
                modality: "text".to_string(),
                extraction_tier: "L1".to_string(),
                content_sha256: "deadbeef".to_string(),
                embedding: Vec::new(),
                updated_at: None,
            }],
        )
        .expect("seed orphan segment");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    let server = WebServer::from_storage(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token: Some("ae-secret".to_string()),
        },
        storage.clone(),
    );
    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::task::yield_now().await;

    // 1. Audit via Web REST: all 6 dimensions active (neither SQLite dimension skipped).
    let (status, _, body) =
        http_call(port, "GET", "/api/v1/feedback/anti-entropy", None, None).await;
    assert_eq!(status, 200, "GET anti-entropy failed: {}", body);
    let audit: Value = serde_json::from_str(&body).expect("parse audit json");
    let data = &audit["data"];
    let dims = data["dimensions"].as_array().expect("dimensions array");
    assert_eq!(dims.len(), 6, "expected 6 anti-entropy dimensions");

    let seg_dim = dims
        .iter()
        .find(|d| d["key"] == "segment_integrity")
        .expect("segment_integrity dimension");
    assert_eq!(
        seg_dim["skipped"].as_bool(),
        Some(false),
        "segment_integrity must not be skipped on WebServer::from_storage"
    );
    assert!(
        seg_dim["defect_count"].as_u64().unwrap_or(0) >= 1,
        "segment_integrity must detect seeded orphan segment: {}",
        seg_dim
    );

    let fts_dim = dims
        .iter()
        .find(|d| d["key"] == "fts_consistency")
        .expect("fts_consistency dimension");
    assert_eq!(
        fts_dim["skipped"].as_bool(),
        Some(false),
        "fts_consistency must not be skipped on WebServer::from_storage"
    );

    let before_score = data["health_score"].as_f64().expect("health_score");

    // 2. Repair via Web REST with auth token and dry_run=false.
    let (r_status, _, r_body) = http_call(
        port,
        "POST",
        "/api/v1/feedback/anti-entropy/repair",
        Some("ae-secret"),
        Some(r#"{"dry_run":false}"#),
    )
    .await;
    assert_eq!(r_status, 200, "POST repair failed: {}", r_body);
    let repair: Value = serde_json::from_str(&r_body).expect("parse repair json");
    let r_data = &repair["data"];
    let after_score = r_data["after_health_score"]
        .as_f64()
        .expect("after_health_score");
    assert!(
        after_score > before_score,
        "repair should improve score: before={} after={}",
        before_score,
        after_score
    );
    assert!(
        r_data["orphan_segments_deleted"].as_u64().unwrap_or(0) >= 1,
        "repair should delete orphan segment: {}",
        r_data
    );

    // 3. Re-audit via Web REST confirms orphan segment defect is resolved.
    let (status2, _, body2) =
        http_call(port, "GET", "/api/v1/feedback/anti-entropy", None, None).await;
    assert_eq!(status2, 200, "follow-up GET anti-entropy failed: {}", body2);
    let audit2: Value = serde_json::from_str(&body2).expect("parse follow-up audit json");
    let seg_dim2 = audit2["data"]["dimensions"]
        .as_array()
        .expect("dimensions array")
        .iter()
        .find(|d| d["key"] == "segment_integrity")
        .expect("segment_integrity dimension");
    assert_eq!(seg_dim2["skipped"].as_bool(), Some(false));
    assert_eq!(seg_dim2["defect_count"].as_u64(), Some(0));
}

#[tokio::test]
async fn test_web_manual_fact_entry_rest_and_ui_e2e() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("web_manual.db");
    let storage = agent_body::storage::Storage::open(&db_path).expect("open storage");

    let doc_path = dir.path().join("manual_doc.md");
    std::fs::write(&doc_path, "# Manual Doc\ncontent").expect("write doc");
    let doc_str = doc_path.to_str().expect("utf8").to_string();

    // Seed an exclusive coordination lock to verify 409 Conflict fencing check
    let locked_path = dir.path().join("locked.md");
    std::fs::write(&locked_path, "locked").expect("write locked");
    let locked_str = locked_path.to_str().expect("utf8").to_string();
    let coord = agent_body::coordination::CoordinationEngine::new(storage.provider().clone());
    let lock_res = coord
        .try_acquire(&agent_body::coordination::LockRequest {
            resource_type: agent_body::coordination::ResourceType::File,
            resource_id: locked_str.clone(),
            scope: agent_body::coordination::LockScope::Exclusive,
            holder_agent: "owner-agent".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("acquire lock");
    let token = match lock_res {
        agent_body::coordination::LockResult::Granted { fencing_token, .. } => fencing_token,
        other => panic!("expected Granted lock, got {:?}", other),
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    let auth = "manual-secret";
    let server = WebServer::from_storage(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token: Some(auth.to_string()),
        },
        storage.clone(),
    );
    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::task::yield_now().await;

    // 1. Static UI checks: manual-entry subtab + renderFactManualPanel + fixed "document" option
    let (s_html, _, html) = http_call(port, "GET", "/", None, None).await;
    assert_eq!(s_html, 200);
    assert!(
        html.contains("data-sub=\"manual-entry\""),
        "index.html missing manual-entry subtab"
    );
    let (s_js, _, js) = http_call(port, "GET", "/app.js", None, None).await;
    assert_eq!(s_js, 200);
    assert!(
        js.contains("renderFactManualPanel"),
        "app.js missing renderFactManualPanel"
    );
    assert!(
        js.contains("value=\"document\""),
        "app.js missing fixed value=\"document\" asset type option"
    );

    // 2. Upgraded POST /api/v1/assets/register + POST /api/v1/facts/manual/asset
    let reg_body = json!({
        "path": doc_str,
        "type": "document",
        "owner": "digoal",
        "usage": "Web E2E guide",
        "tags": ["web", "manual"],
        "desc_kv": {"k1": "v1"}
    })
    .to_string();
    let (s_reg, _, b_reg) = http_call(
        port,
        "POST",
        "/api/v1/assets/register",
        Some(auth),
        Some(&reg_body),
    )
    .await;
    assert_eq!(s_reg, 200, "assets/register failed: {}", b_reg);
    assert!(b_reg.contains("Web E2E guide"), "b_reg={}", b_reg);

    let man_body = json!({
        "path": doc_str,
        "description": "Updated via manual endpoint",
        "tags": ["e2e"],
        "merge": true
    })
    .to_string();
    let (s_man, _, b_man) = http_call(
        port,
        "POST",
        "/api/v1/facts/manual/asset",
        Some(auth),
        Some(&man_body),
    )
    .await;
    assert_eq!(s_man, 200, "facts/manual/asset failed: {}", b_man);

    // 3. Error mapping: 400 invalid enum, 409 lock conflict
    let (s_bad_asset, _, _) = http_call(
        port,
        "POST",
        "/api/v1/facts/manual/asset",
        Some(auth),
        Some(r#"{"path":"/tmp/x","asset_type":"invalid_kind"}"#),
    )
    .await;
    assert_eq!(s_bad_asset, 400);

    let conflict_body = json!({
        "path": locked_str,
        "holder_agent": "intruder",
        "fencing_token": token + 10
    })
    .to_string();
    let (s_conflict, _, _) = http_call(
        port,
        "POST",
        "/api/v1/facts/manual/asset",
        Some(auth),
        Some(&conflict_body),
    )
    .await;
    assert_eq!(s_conflict, 409);

    // 4. Segments POST / GET / DELETE
    let seg_body = json!({
        "asset_path": doc_str,
        "segment_index": 0,
        "modality": "document",
        "title": "Intro",
        "summary": "Manual web segment summary"
    })
    .to_string();
    let (s_seg_p, _, b_seg_p) = http_call(
        port,
        "POST",
        "/api/v1/assets/segments",
        Some(auth),
        Some(&seg_body),
    )
    .await;
    assert_eq!(s_seg_p, 200, "POST segments failed: {}", b_seg_p);

    let seg_get_url = format!("/api/v1/assets/segments?path={}", doc_str);
    let (s_seg_g, _, b_seg_g) = http_call(port, "GET", &seg_get_url, None, None).await;
    assert_eq!(s_seg_g, 200, "GET segments failed: {}", b_seg_g);
    assert!(b_seg_g.contains("MANUAL"), "b_seg_g={}", b_seg_g);

    let seg_del_url = format!("/api/v1/assets/segments?path={}&segment_index=0", doc_str);
    let (s_seg_d, _, b_seg_d) = http_call(port, "DELETE", &seg_del_url, Some(auth), None).await;
    assert_eq!(s_seg_d, 200, "DELETE segments failed: {}", b_seg_d);

    // 5. Fact Nodes & Edges CRUD + 400/404 checks
    let (s_bad_node, _, _) = http_call(
        port,
        "POST",
        "/api/v1/facts/nodes",
        Some(auth),
        Some(r#"{"node_type":"bogus","label":"x"}"#),
    )
    .await;
    assert_eq!(s_bad_node, 400);

    let (s_n1, _, b_n1) = http_call(
        port,
        "POST",
        "/api/v1/facts/nodes",
        Some(auth),
        Some(r#"{"id":"manual:service:web-pg","node_type":"service","label":"Web PG"}"#),
    )
    .await;
    assert_eq!(s_n1, 200, "POST node 1 failed: {}", b_n1);

    let (s_n2, _, b_n2) = http_call(
        port,
        "POST",
        "/api/v1/facts/nodes",
        Some(auth),
        Some(r#"{"id":"manual:port:web-5432","node_type":"port","label":"5432"}"#),
    )
    .await;
    assert_eq!(s_n2, 200, "POST node 2 failed: {}", b_n2);

    let (s_nl, _, b_nl) =
        http_call(port, "GET", "/api/v1/facts/nodes?manual_only=true", None, None).await;
    assert_eq!(s_nl, 200, "GET nodes failed: {}", b_nl);
    let nl_val: Value = serde_json::from_str(&b_nl).expect("parse nodes");
    assert_eq!(nl_val["data"]["count"].as_u64(), Some(2));

    // Missing FK endpoint -> 404
    let (s_fk, _, _) = http_call(
        port,
        "POST",
        "/api/v1/facts/edges",
        Some(auth),
        Some(r#"{"source_id":"manual:service:web-pg","target_id":"manual:port:missing","relation":"listens_on"}"#),
    )
    .await;
    assert_eq!(s_fk, 404);

    // Invalid relation -> 400
    let (s_bad_rel, _, _) = http_call(
        port,
        "POST",
        "/api/v1/facts/edges",
        Some(auth),
        Some(r#"{"source_id":"manual:service:web-pg","target_id":"manual:port:web-5432","relation":"bad_rel"}"#),
    )
    .await;
    assert_eq!(s_bad_rel, 400);

    // Valid edge POST / GET / DELETE
    let (s_ep, _, b_ep) = http_call(
        port,
        "POST",
        "/api/v1/facts/edges",
        Some(auth),
        Some(r#"{"source_id":"manual:service:web-pg","target_id":"manual:port:web-5432","relation":"listens_on","weight":0.8}"#),
    )
    .await;
    assert_eq!(s_ep, 200, "POST edge failed: {}", b_ep);

    let (s_el, _, b_el) = http_call(
        port,
        "GET",
        "/api/v1/facts/edges?source_id=manual:service:web-pg",
        None,
        None,
    )
    .await;
    assert_eq!(s_el, 200, "GET edges failed: {}", b_el);
    let el_val: Value = serde_json::from_str(&b_el).expect("parse edges");
    assert_eq!(el_val["data"]["count"].as_u64(), Some(1));

    let (s_ed, _, b_ed) = http_call(
        port,
        "DELETE",
        "/api/v1/facts/edges?source_id=manual:service:web-pg&target_id=manual:port:web-5432&relation=listens_on",
        Some(auth),
        None,
    )
    .await;
    assert_eq!(s_ed, 200, "DELETE edge failed: {}", b_ed);

    // Deleting non-existent node -> 404
    let (s_nd404, _, _) = http_call(
        port,
        "DELETE",
        "/api/v1/facts/nodes?id=manual:service:does-not-exist",
        Some(auth),
        None,
    )
    .await;
    assert_eq!(s_nd404, 404);

    let (s_nd, _, b_nd) = http_call(
        port,
        "DELETE",
        "/api/v1/facts/nodes?id=manual:port:web-5432",
        Some(auth),
        None,
    )
    .await;
    assert_eq!(s_nd, 200, "DELETE node failed: {}", b_nd);
}

#[tokio::test]
async fn test_web_memory_override_and_conflicts_e2e() {
    let storage = agent_body::storage::Storage::open_in_memory().expect("open storage");
    let mm = agent_body::memory::MemoryManager::new(storage.clone());
    let m1 = mm
        .add_with_options(
            "decision",
            "核心服务禁止使用 7000 端口监听",
            Some("禁止 7000"),
            Some("web_a"),
            vec!["port".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m1");
    let m2 = mm
        .add_with_options(
            "decision",
            "核心服务允许使用 7000 端口监听",
            Some("允许 7000"),
            Some("web_b"),
            vec!["port".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m2");
    assert!(!m2.contradiction_ids.is_empty());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind port");
    let port = listener.local_addr().expect("local addr").port();
    let auth = "override-secret";
    let server = WebServer::from_storage(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token: Some(auth.to_string()),
        },
        storage.clone(),
    );
    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::task::yield_now().await;

    // 1. Static UI sanity
    let (s_html, _, html) = http_call(port, "GET", "/", None, None).await;
    assert_eq!(s_html, 200);
    assert!(html.contains("btn-mem-conflicts"), "missing btn-mem-conflicts");
    let (s_js, _, js) = http_call(port, "GET", "/app.js", None, None).await;
    assert_eq!(s_js, 200);
    assert!(
        js.contains("runMemoryOverrideSubmit"),
        "missing runMemoryOverrideSubmit"
    );

    // 2. GET /api/v1/memories/conflicts
    let (s_c, _, b_c) =
        http_call(port, "GET", "/api/v1/memories/conflicts?limit=50", None, None).await;
    assert_eq!(s_c, 200, "GET conflicts failed: {}", b_c);
    let c_val: Value = serde_json::from_str(&b_c).expect("parse conflicts");
    assert!(c_val["data"]["quarantined_count"].as_u64().unwrap_or(0) >= 2);

    // 3. Error mapping: 404 unknown winner, 409 CAS mismatch
    let (s_404, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/override",
        Some(auth),
        Some(r#"{"mode":"keep_existing","winner_id":"mem-does-not-exist"}"#),
    )
    .await;
    assert_eq!(s_404, 404);

    let cas_body = json!({
        "mode": "keep_existing",
        "winner_id": m1.id,
        "expected_version": 99
    })
    .to_string();
    let (s_409, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/override",
        Some(auth),
        Some(&cas_body),
    )
    .await;
    assert_eq!(s_409, 409);

    // 4. keep_existing override succeeds
    let keep_body = json!({
        "mode": "keep_existing",
        "winner_id": m1.id,
        "reason": "verified via web"
    })
    .to_string();
    let (s_k, _, b_k) = http_call(
        port,
        "POST",
        "/api/v1/memories/override",
        Some(auth),
        Some(&keep_body),
    )
    .await;
    assert_eq!(s_k, 200, "keep override failed: {}", b_k);
    let k_val: Value = serde_json::from_str(&b_k).expect("parse keep");
    assert_eq!(k_val["data"]["canonical_memory_id"].as_str(), Some(m1.id.as_str()));

    // 5. replace_with_new override succeeds
    let rep_body = json!({
        "mode": "replace_with_new",
        "supersedes_ids": [m1.id],
        "memory_type": "decision",
        "content": "核心服务统一改用 7443 TLS 端口监听",
        "evidence_refs": ["file:config/tls.toml"]
    })
    .to_string();
    let (s_r, _, b_r) = http_call(
        port,
        "POST",
        "/api/v1/memories/override",
        Some(auth),
        Some(&rep_body),
    )
    .await;
    assert_eq!(s_r, 200, "replace override failed: {}", b_r);
    let r_val: Value = serde_json::from_str(&b_r).expect("parse replace");
    assert_eq!(r_val["data"]["action_taken"].as_str(), Some("replaced_with_new"));

    let hits = mm.search("7443", 5).expect("search 7443");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].content.contains("7443 TLS"));
}

#[tokio::test]
async fn test_web_memory_governance_e2e() {
    let storage = agent_body::storage::Storage::open_in_memory().expect("open mem");
    let mm = agent_body::memory::MemoryManager::new(storage.clone());
    let m1 = mm
        .add_with_options(
            "experience",
            "Web 治理测试：数据库归档策略与保留周期 port=5432",
            Some("归档策略"),
            Some("web_gov"),
            vec!["pg".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m1");
    let m2 = mm
        .add_with_options(
            "note",
            "临时日志噪音条目",
            Some("噪音"),
            Some("web_gov"),
            vec!["tmp".to_string()],
            agent_body::memory::MemoryAddOptions::default(),
        )
        .expect("add m2");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind port");
    let port = listener.local_addr().expect("local addr").port();
    let auth = "gov-secret";
    let server = WebServer::from_storage(
        WebConfig {
            host: "127.0.0.1".to_string(),
            port,
            auth_token: Some(auth.to_string()),
        },
        storage.clone(),
    );
    tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });
    tokio::task::yield_now().await;

    // 1. UI sanity
    let (s_html, _, html) = http_call(port, "GET", "/", None, None).await;
    assert_eq!(s_html, 200);
    for id in ["btn-mem-quality", "btn-mem-govern-dry", "btn-mem-detail"] {
        assert!(html.contains(id), "missing html element {id}");
    }

    // 2. GET quality & detail
    let (s_q, _, b_q) = http_call(port, "GET", "/api/v1/memories/quality", None, None).await;
    assert_eq!(s_q, 200, "quality failed: {b_q}");
    let q_val: Value = serde_json::from_str(&b_q).expect("quality json");
    assert_eq!(q_val["data"]["total_active"].as_u64(), Some(2));

    let det_path = format!("/api/v1/memories/detail?id={}", m1.id);
    let (s_det, _, b_det) = http_call(port, "GET", &det_path, None, None).await;
    assert_eq!(s_det, 200, "detail failed: {b_det}");
    let det_val: Value = serde_json::from_str(&b_det).expect("detail json");
    assert_eq!(det_val["data"]["memory"]["id"].as_str(), Some(m1.id.as_str()));

    // 3. Unauthenticated POST must return 401
    let boost_body = json!({"memory_id": m1.id, "delta": 0.2, "pin": true}).to_string();
    let (s_401, _, _) = http_call(
        port,
        "POST",
        "/api/v1/memories/boost",
        None,
        Some(&boost_body),
    )
    .await;
    assert_eq!(s_401, 401);

    // 4. Authenticated boost / downweight / govern dry-run & apply
    let (s_b, _, b_b) = http_call(
        port,
        "POST",
        "/api/v1/memories/boost",
        Some(auth),
        Some(&boost_body),
    )
    .await;
    assert_eq!(s_b, 200, "boost failed: {b_b}");
    let b_val: Value = serde_json::from_str(&b_b).expect("boost json");
    assert_eq!(b_val["data"]["boost_count"].as_u64(), Some(1));

    let down_body = json!({"memory_id": m2.id, "factor": 0.6, "reason": "web test"}).to_string();
    let (s_d, _, b_d) = http_call(
        port,
        "POST",
        "/api/v1/memories/downweight",
        Some(auth),
        Some(&down_body),
    )
    .await;
    assert_eq!(s_d, 200, "downweight failed: {b_d}");
    let d_val: Value = serde_json::from_str(&b_d).expect("down json");
    assert_eq!(d_val["data"]["penalize_count"].as_u64(), Some(1));

    let gov_dry_body = json!({"apply": false}).to_string();
    let (s_gd, _, b_gd) = http_call(
        port,
        "POST",
        "/api/v1/memories/govern",
        Some(auth),
        Some(&gov_dry_body),
    )
    .await;
    assert_eq!(s_gd, 200, "govern dry failed: {b_gd}");
    let gd_val: Value = serde_json::from_str(&b_gd).expect("gov dry json");
    assert_eq!(gd_val["data"]["apply"].as_bool(), Some(false));

    let gov_apply_body = json!({"apply": true}).to_string();
    let (s_ga, _, b_ga) = http_call(
        port,
        "POST",
        "/api/v1/memories/govern",
        Some(auth),
        Some(&gov_apply_body),
    )
    .await;
    assert_eq!(s_ga, 200, "govern apply failed: {b_ga}");
    let ga_val: Value = serde_json::from_str(&b_ga).expect("gov apply json");
    assert_eq!(ga_val["data"]["apply"].as_bool(), Some(true));
}

#[tokio::test]
async fn test_body_branches_endpoint_memory_and_file_backed() {
    use agent_body::storage::Storage;

    async fn spawn_facade_server(storage: Storage) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let port = listener.local_addr().expect("local addr").port();
        let server = WebServer::from_storage(
            WebConfig {
                host: "127.0.0.1".to_string(),
                port,
                auth_token: None,
            },
            storage,
        );
        tokio::spawn(async move {
            let _ = server.run_with_listener(listener).await;
        });
        tokio::task::yield_now().await;
        port
    }

    // 1. In-memory SQLite -> supported: false
    let mem_storage = Storage::open_in_memory().expect("open mem");
    let mem_port = spawn_facade_server(mem_storage).await;
    let (s_mem, _, b_mem) = http_call(mem_port, "GET", "/api/v1/body/branches", None, None).await;
    assert_eq!(s_mem, 200, "mem branches failed: {b_mem}");
    let mem_val: Value = serde_json::from_str(&b_mem).expect("mem json");
    assert_eq!(mem_val["code"], 200);
    assert_eq!(mem_val["data"]["supported"], false);
    assert!(mem_val["data"]["branch_dir"].is_null());
    assert_eq!(mem_val["data"]["total"], 0);
    assert_eq!(mem_val["data"]["active"], 0);
    assert_eq!(mem_val["data"]["expired"], 0);
    assert_eq!(mem_val["data"]["branches"].as_array().expect("arr").len(), 0);
    assert_eq!(mem_val["data"]["cli_hint"], "agent-body body branches");

    // 2. File-backed SQLite with one active branch -> supported: true, total: 1, active: 1
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("agent_body.sqlite");
    let file_storage = Storage::open(&db_path).expect("open file db");
    let branch_dir = agent_body::storage::state_branch::default_branch_dir(tmp.path());
    let now = chrono::Utc::now().timestamp();
    let meta = agent_body::storage::state_branch::StateBranchManager::create_branch(
        &db_path,
        &branch_dir,
        "web-e2e",
        3600,
        now,
    )
    .expect("create branch");

    let file_port = spawn_facade_server(file_storage).await;
    let (s_file, _, b_file) =
        http_call(file_port, "GET", "/api/v1/body/branches", None, None).await;
    assert_eq!(s_file, 200, "file branches failed: {b_file}");
    let file_val: Value = serde_json::from_str(&b_file).expect("file json");
    assert_eq!(file_val["code"], 200);
    assert_eq!(file_val["data"]["supported"], true);
    let actual_branch_dir = file_val["data"]["branch_dir"]
        .as_str()
        .expect("branch_dir str");
    assert_eq!(
        std::fs::canonicalize(actual_branch_dir).expect("canonicalize actual branch_dir"),
        std::fs::canonicalize(&branch_dir).expect("canonicalize expected branch_dir")
    );
    assert_eq!(file_val["data"]["total"], 1);
    assert_eq!(file_val["data"]["active"], 1);
    assert_eq!(file_val["data"]["expired"], 0);
    assert_eq!(
        file_val["data"]["branches"][0]["metadata"]["branch_id"].as_str(),
        Some(meta.branch_id.as_str())
    );
    assert_eq!(
        file_val["data"]["cli_hint"],
        "agent-body body branches --restore <branch_id> --confirm"
    );
}
