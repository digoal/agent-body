use std::fs;
use std::process::Command;

use agent_body::body::employee_identity::{
    bind_employee_brain, bind_legacy_agent_id, get_employee, register_employee,
    switch_employee_role, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use agent_body::body::employee_okr_kpi::{
    compute_employee_kpi, evaluate_employee_okr, parse_okr_contract_str, record_okr_checkin,
    save_okr_contract, HitlRecommendationKind, OkrVerdict,
};
use agent_body::body::employee_report::{
    generate_employee_report, list_employee_reports, render_employee_report, ReportCadence,
    ReportExportFormat,
};
use agent_body::storage::{AuditEventRecord, KernelEventRecord, Storage};
use agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION;
use chrono::Utc;
use serde_json::json;
use tempfile::tempdir;

fn make_storage(dir: &tempfile::TempDir) -> Storage {
    let db_path = dir.path().join("agent-body.db");
    Storage::open(&db_path).expect("open storage")
}

#[test]
fn deid_registration_lifecycle_fsm_and_brain_decoupling() {
    let tmp = tempdir().expect("tempdir");
    let storage = make_storage(&tmp);

    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "pg-dba".to_string(),
            seq: None,
            badge: Some("EMP-PG-001".to_string()),
            display_name: "老王 DBA 值班员".to_string(),
            owner: Some("digoal".to_string()),
            role_id: Some("pg-dba-prod".to_string()),
            brain_ref: Some("claude:sonnet-4".to_string()),
            autonomy_tier: Some("L2_SUPERVISED".to_string()),
            legacy_agent_ids: vec!["legacy-dba-v1".to_string()],
        },
    )
    .expect("register employee");

    assert_eq!(emp.deid, "deid:acme:pg-dba:001");
    assert_eq!(emp.badge, "EMP-PG-001");
    assert_eq!(emp.lifecycle, EmployeeLifecycle::Probation);
    assert_eq!(emp.ed25519_pubkey_hex.len(), 64);

    // 换脑不断账：deid / uid / pubkey 保持恒定
    let swapped = bind_employee_brain(
        &storage,
        &emp.deid,
        "gemini:pro-2.5",
        Some("成本优化切换"),
        Some("digoal"),
    )
    .expect("bind brain");
    assert_eq!(swapped.deid, emp.deid);
    assert_eq!(swapped.uid, emp.uid);
    assert_eq!(swapped.ed25519_pubkey_hex, emp.ed25519_pubkey_hex);
    assert_eq!(swapped.brain_history.len(), 2);
    assert_eq!(
        swapped.current_brain.as_ref().map(|b| b.brain_ref.as_str()),
        Some("gemini:pro-2.5")
    );

    // 生命周期 FSM：probation -> active -> pip_restricted -> active -> retired
    let active = transition_employee_lifecycle(
        &storage,
        &emp.uid,
        EmployeeLifecycle::Active,
        Some("试用期转正"),
        Some("digoal"),
        Some("HR-001"),
    )
    .expect("probation -> active");
    assert_eq!(active.lifecycle, EmployeeLifecycle::Active);

    // 非法回退 active -> probation 必须拒绝
    assert!(transition_employee_lifecycle(
        &storage,
        &emp.deid,
        EmployeeLifecycle::Probation,
        None,
        None,
        None
    )
    .is_err());

    let pip = transition_employee_lifecycle(
        &storage,
        &emp.badge,
        EmployeeLifecycle::PipRestricted,
        Some("反指标触发"),
        Some("digoal"),
        Some("PIP-001"),
    )
    .expect("active -> pip");
    assert_eq!(pip.lifecycle, EmployeeLifecycle::PipRestricted);

    let retired = transition_employee_lifecycle(
        &storage,
        "legacy-dba-v1",
        EmployeeLifecycle::Retired,
        Some("岗位下线"),
        Some("digoal"),
        Some("OFF-001"),
    )
    .expect("pip -> retired");
    assert_eq!(retired.lifecycle, EmployeeLifecycle::Retired);

    // 终态不可逆 & 禁止换脑
    assert!(transition_employee_lifecycle(
        &storage,
        &emp.deid,
        EmployeeLifecycle::Active,
        None,
        None,
        None
    )
    .is_err());
    assert!(bind_employee_brain(&storage, &emp.deid, "openai:gpt-5", None, None).is_err());
}

#[test]
fn role_employment_binding_and_legacy_agent_id_attribution() {
    let tmp = tempdir().expect("tempdir");
    let storage = make_storage(&tmp);

    let emp1 = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "sre".to_string(),
            seq: Some("001".to_string()),
            badge: None,
            display_name: "SRE 值班一号".to_string(),
            owner: Some("ops-lead".to_string()),
            role_id: None,
            brain_ref: None,
            autonomy_tier: None,
            legacy_agent_ids: vec![],
        },
    )
    .expect("register emp1");
    let emp2 = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "sre".to_string(),
            seq: Some("002".to_string()),
            badge: None,
            display_name: "SRE 值班二号".to_string(),
            owner: Some("ops-lead".to_string()),
            role_id: None,
            brain_ref: None,
            autonomy_tier: None,
            legacy_agent_ids: vec![],
        },
    )
    .expect("register emp2");

    // 绑定历史别名后可通过别名反查，且其他员工不能抢占同一别名
    let bound = bind_legacy_agent_id(&storage, &emp1.deid, "old-sre-bot", Some("ops-lead"))
        .expect("bind legacy alias");
    assert!(bound.legacy_agent_ids.contains(&"old-sre-bot".to_string()));
    assert_eq!(
        get_employee(&storage, "old-sre-bot")
            .expect("get by alias")
            .map(|p| p.deid),
        Some(emp1.deid.clone())
    );
    assert!(bind_legacy_agent_id(&storage, &emp2.deid, "old-sre-bot", Some("ops-lead")).is_err());

    // 未晋升岗位默认 fail-closed 拦截
    assert!(switch_employee_role(
        &storage,
        &emp1.deid,
        "unpromoted-role",
        Some("未考先上"),
        Some("ops-lead"),
        true
    )
    .is_err());

    // 写入 role_promoted 记录后允许正式轮岗
    let now = Utc::now().to_rfc3339();
    storage
        .provider()
        .event_append(
            "fde_role_lifecycle",
            &KernelEventRecord {
                schema_version: KERNEL_EVENT_SCHEMA_VERSION,
                event_id: "ev-role-promo-1".to_string(),
                stream: "fde_role_lifecycle".to_string(),
                event_type: "role_promoted".to_string(),
                source_ext: "fde".to_string(),
                entity_id: Some("pg-sre-prod".to_string()),
                occurred_at: now,
                payload: json!({
                    "role_id": "pg-sre-prod",
                    "pack_sha256": "deadbeef0123456789"
                }),
                evidence_sha256: "deadbeef0123456789".to_string(),
                action: None,
            },
        )
        .expect("append role_promoted");

    let rotated = switch_employee_role(
        &storage,
        &emp1.deid,
        "pg-sre-prod",
        Some("正式晋升轮岗"),
        Some("ops-lead"),
        true,
    )
    .expect("switch promoted role");
    assert_eq!(
        rotated.current_role.as_ref().map(|r| r.role_id.as_str()),
        Some("pg-sre-prod")
    );
    assert_eq!(
        rotated
            .current_role
            .as_ref()
            .and_then(|r| r.pack_sha256.as_deref()),
        Some("deadbeef0123456789")
    );
}

#[test]
fn okr_mandatory_counter_metric_and_veto_pip_recommendation() {
    let tmp = tempdir().expect("tempdir");
    let storage = make_storage(&tmp);

    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "dba".to_string(),
            seq: Some("001".to_string()),
            badge: None,
            display_name: "反指标测试员工".to_string(),
            owner: Some("manager".to_string()),
            role_id: Some("pg-dba".to_string()),
            brain_ref: Some("claude:sonnet-4".to_string()),
            autonomy_tier: None,
            legacy_agent_ids: vec![],
        },
    )
    .expect("register");

    // 缺少 counter_metrics 必须拒绝
    let bad_toml = r#"
contract_id = "okr-bad"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "多干活"
[[objectives.key_results]]
kr_id = "KR1"
title = "工单数"
kind = "auto_metric"
metric_key = "closed_tickets"
op = "gte"
target = 10.0
"#;
    assert!(parse_okr_contract_str(bad_toml, Some("toml")).is_err());

    let good_toml = r#"
contract_id = "okr-2026q4"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "稳定高质量交付"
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
    let contract = parse_okr_contract_str(good_toml, Some("toml")).expect("parse valid okr");
    save_okr_contract(&storage, &emp.deid, contract, Some("manager")).expect("save okr");
    record_okr_checkin(
        &storage,
        &emp.deid,
        "KR1",
        1.0,
        Some("2026-Q4"),
        Some("通过演练"),
        Some("ticket:DRILL-1"),
        Some("manager"),
    )
    .expect("checkin KR1");

    // 注入一条红线拦截审计事件，验证一票否决
    let now = Utc::now().to_rfc3339();
    storage
        .insert_audit_event(&AuditEventRecord {
            event_id: "aud-redline-1".to_string(),
            trace_id: "tr-redline-1".to_string(),
            session_id: "sess-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: emp.deid.clone(),
            source_channel: "mcp".to_string(),
            category: "tool".to_string(),
            action: "tool_blocked".to_string(),
            target_type: "db".to_string(),
            target_id: "prod-db-drop".to_string(),
            concurrency_mode: None,
            outcome: "blocked".to_string(),
            before_after_delta: json!({"blocked": true}),
            elapsed_us: 100,
            evidence_sha256: "abc123".to_string(),
            created_at: now,
        })
        .expect("append audit event");

    let kpi = compute_employee_kpi(&storage, &emp.deid, None, None).expect("compute kpi");
    assert!(kpi.safety.redline_breaches >= 1);

    let eval = evaluate_employee_okr(&storage, &emp.deid, Some("2026-Q4"), &kpi)
        .expect("eval okr")
        .expect("okr present");
    assert!(eval.veto_triggered);
    assert_eq!(eval.verdict, OkrVerdict::AtRiskRed);
    assert_eq!(eval.recommendation.kind, HitlRecommendationKind::PipOrDemote);
    assert!(eval.recommendation.requires_human_approval);
}

#[test]
fn evidence_first_daily_and_weekly_reports_snapshot_delta_narrative_and_xss() {
    let tmp = tempdir().expect("tempdir");
    let storage = make_storage(&tmp);

    let emp = register_employee(
        &storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "ops".to_string(),
            seq: Some("001".to_string()),
            badge: Some("OPS-<script>alert(1)</script>".to_string()),
            display_name: "安全\"测试'<b>员工</b>".to_string(),
            owner: Some("lead".to_string()),
            role_id: Some("ops-role".to_string()),
            brain_ref: Some("claude:sonnet-4".to_string()),
            autonomy_tier: None,
            legacy_agent_ids: vec![],
        },
    )
    .expect("register");

    let r1 = generate_employee_report(
        &storage,
        &emp.deid,
        ReportCadence::Weekly,
        None,
        None,
        true,
        true,
    )
    .expect("generate first weekly report");
    assert!(r1.narrative_prompt.is_some());
    assert!(!r1.body_sha256.is_empty());

    let r2 = generate_employee_report(
        &storage,
        &emp.deid,
        ReportCadence::Weekly,
        None,
        None,
        false,
        true,
    )
    .expect("generate second weekly report");
    assert!(r2.weekly_delta.is_some());
    assert_eq!(
        r2.weekly_delta.as_ref().map(|d| d.prev_report_id.as_str()),
        Some(r1.report_id.as_str())
    );

    let snapshots = list_employee_reports(&storage, &emp.deid, Some(ReportCadence::Weekly), 10)
        .expect("list snapshots");
    assert_eq!(snapshots.len(), 2);

    let html = render_employee_report(&r1, ReportExportFormat::Html).expect("render html");
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!html.contains("<b>员工</b>"));
    assert!(html.contains("&lt;b&gt;员工&lt;/b&gt;"));
}

#[test]
fn cli_body_emp_end_to_end_roundtrip() {
    let tmp = tempdir().expect("tempdir");
    let home = tmp.path();
    let cfg_path = home.join("config.toml");
    let db_path = home.join("agent-body.db");
    fs::write(
        &cfg_path,
        format!(
            "data_dir = \"{}\"\ndb_path = \"{}\"\n",
            home.to_string_lossy().replace('\\', "/"),
            db_path.to_string_lossy().replace('\\', "/")
        ),
    )
    .expect("write config");
    let _seed_storage = Storage::open(&db_path).expect("seed storage");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    let run = |args: &[&str]| -> String {
        let out = Command::new(bin)
            .env("HOME", home)
            .arg("--config")
            .arg(&cfg_path)
            .args(args)
            .output()
            .expect("spawn agent-body");
        assert!(
            out.status.success(),
            "command {:?} failed:\nstdout={}\nstderr={}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    let init_out = run(&[
        "body",
        "emp",
        "init",
        "--tenant",
        "acme",
        "--role-family",
        "pg-dba",
        "--name",
        "CLI 实测数字员工",
        "--brain-ref",
        "claude:sonnet-4",
        "--json",
    ]);
    let emp: serde_json::Value = serde_json::from_str(&init_out).expect("parse init json");
    let deid = emp["deid"].as_str().expect("deid string");
    assert_eq!(deid, "deid:acme:pg-dba:001");

    let okr_path = home.join("okr.toml");
    fs::write(
        &okr_path,
        r#"
contract_id = "okr-cli-1"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "保障线上稳定"
[[objectives.key_results]]
kr_id = "KR1"
title = "完成巡检"
kind = "human_milestone"
op = "gte"
target = 1.0
[[counter_metrics]]
id = "CM1"
title = "零红线"
metric_key = "redline_breaches"
op = "eq"
threshold = 0.0
veto_reason = "红线否决"
"#,
    )
    .expect("write okr");

    run(&[
        "body",
        "emp",
        "okr-set",
        deid,
        "--file",
        okr_path.to_str().expect("okr path"),
        "--json",
    ]);
    run(&[
        "body",
        "emp",
        "okr-checkin",
        deid,
        "--kr",
        "KR1",
        "--value",
        "1",
        "--signed-by",
        "digoal",
        "--json",
    ]);
    let kpi_out = run(&["body", "emp", "kpi", deid, "--period", "2026-Q4", "--json"]);
    let kpi_json: serde_json::Value = serde_json::from_str(&kpi_out).expect("parse kpi json");
    assert_eq!(kpi_json["okr_eval"]["weighted_kr_score"].as_f64(), Some(1.0));
    assert_eq!(kpi_json["okr_eval"]["veto_triggered"].as_bool(), Some(false));
    // 无真实工单交付样本时 overall_score < 80，引擎诚实降级为 needs_attention_yellow 而非虚高 green
    assert_eq!(
        kpi_json["okr_eval"]["verdict"].as_str(),
        Some("needs_attention_yellow")
    );
    assert_eq!(
        kpi_json["okr_eval"]["recommendation"]["requires_human_approval"].as_bool(),
        Some(true)
    );

    let report_path = home.join("weekly.html");
    run(&[
        "body",
        "emp",
        "report",
        deid,
        "--cadence",
        "weekly",
        "--format",
        "html",
        "--narrative",
        "--out",
        report_path.to_str().expect("report path"),
    ]);
    let html = fs::read_to_string(&report_path).expect("read report html");
    assert!(html.contains("CLI 实测数字员工"));
    assert!(html.contains("deid:acme:pg-dba:001"));
}
