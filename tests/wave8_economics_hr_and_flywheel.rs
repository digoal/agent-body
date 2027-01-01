//! Wave 8 Track W8-B2 集成测试：
//! - G4-1 CEO `exec-summary` 诚实单位经济学（0-tool 空票防幻觉 ROI、人工复核与返工成本扣减、measured vs estimated）
//! - G4-2 HR `pip-start` 自动流转、`hr-funnel` / CEO `vetoed_or_pip_count` 闭环、`pip-status` 影子违规归并、空库覆盖率诚实化
//! - G4-3 RFC 41 `signals_v2` `cli_parse` 全局分母修复、预期安全拦截豁免 `P0 Harmful`、`/metrics` 无空指标族与无伪造 Feishu 样本

use std::collections::BTreeMap;

use agent_body::body::employee_exec::{
    build_exec_summary, ExecEconomicsAssumptions, EVIDENCE_MODE_ESTIMATED,
    EVIDENCE_MODE_INSUFFICIENT, EVIDENCE_MODE_MEASURED,
};
use agent_body::body::employee_hr_ops::{
    build_hr_funnel_report, create_pip_plan, get_active_pip_evaluation, PipPlanCreateInput,
};
use agent_body::body::employee_identity::{
    register_employee, require_employee, transition_employee_lifecycle, EmployeeLifecycle,
    RegisterEmployeeInput,
};
use agent_body::body::employee_shadow::{record_shadow_reconciliation, ShadowProposalInput};
use agent_body::body::perf::metrics_export::render_flagship_prometheus_metrics;
use agent_body::body::work_receipt::{generate_work_receipt, GenerateWorkReceiptInput};
use agent_body::config::Config;
use agent_body::feedback::issue_flywheel::{
    is_expected_security_block, IssueCandidatesOptions, IssueFlywheelEngine, PrivacyTier,
    DEFAULT_GITHUB_REPO,
};
use agent_body::hooks::telemetry_sink::{record_hook_telemetry, HookTelemetryEvent};
use agent_body::storage::models::{AuditEventRecord, EffectivenessLedgerRecord};
use agent_body::storage::Storage;
use chrono::{Duration, Utc};
use serde_json::json;
use tempfile::TempDir;

fn open_isolated() -> (TempDir, Storage) {
    let dir = TempDir::new().expect("tempdir");
    let storage = Storage::open(&dir.path().join("w8b2.db")).expect("open sqlite");
    (dir, storage)
}

fn seed_emp(storage: &Storage, seq: &str, name: &str, brain: &str) -> String {
    register_employee(
        storage,
        &RegisterEmployeeInput {
            tenant: "acme".to_string(),
            role_family: "sre".to_string(),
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
    .expect("register employee")
    .deid
}

#[allow(clippy::too_many_arguments)]
fn mk_audit(
    id: &str,
    session_id: &str,
    actor_id: &str,
    cat: &str,
    action: &str,
    outcome: &str,
    delta: serde_json::Value,
    secs_ago: i64,
) -> AuditEventRecord {
    AuditEventRecord {
        event_id: id.to_string(),
        trace_id: format!("tr-{id}"),
        session_id: session_id.to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "agent".to_string(),
        actor_id: actor_id.to_string(),
        source_channel: "mcp".to_string(),
        category: cat.to_string(),
        action: action.to_string(),
        target_type: "tool".to_string(),
        target_id: format!("tgt-{id}"),
        concurrency_mode: None,
        outcome: outcome.to_string(),
        before_after_delta: delta,
        elapsed_us: 1_200,
        evidence_sha256: "0".repeat(64),
        created_at: (Utc::now() - Duration::seconds(secs_ago)).to_rfc3339(),
    }
}

#[test]
fn g4_1_exec_summary_rejects_empty_zero_tool_ticket_and_deducts_honest_costs() {
    let assumptions = ExecEconomicsAssumptions {
        human_hour_rate_usd: 60.0,
        est_human_mins_per_ticket: 30.0,
        usd_per_1m_tokens: 10.0,
    };

    // Case A: 只有 1 张 0-tool 空工单 -> 严禁产生幻觉 ROI
    let (_d1, s1) = open_isolated();
    let e_empty = seed_emp(&s1, "101", "Empty Ticket Emp", "claude:sonnet");
    transition_employee_lifecycle(
        &s1,
        &e_empty,
        EmployeeLifecycle::Active,
        Some("active"),
        Some("hr"),
        None,
    )
    .expect("activate");
    generate_work_receipt(
        &s1,
        &GenerateWorkReceiptInput {
            session_id: "sess-empty-0tool".to_string(),
            ticket_ref: Some("TICK-EMPTY-1".to_string()),
            agent_id: Some(e_empty.clone()),
            modified_files: Vec::new(),
            brain_client: Some("claude".to_string()),
            generated_at: None,
        },
    )
    .expect("generate empty receipt");

    let r_empty = build_exec_summary(&s1, "7d", Some(assumptions.clone())).expect("exec summary");
    assert_eq!(r_empty.total_closed_tickets, 1);
    assert_eq!(r_empty.verified_tickets_count, 0);
    assert_eq!(r_empty.evidence_mode, EVIDENCE_MODE_INSUFFICIENT);
    assert_eq!(r_empty.est_value_saved_usd, 0.0);
    assert_eq!(r_empty.roi_multiple, 0.0);
    assert!(r_empty.net_roi_usd <= 0.0);

    // Case B: 真实有工具调用的工单（无实测 token 遥测 -> estimated，并扣减复核与返工成本）
    let (_d2, s2) = open_isolated();
    let e_est = seed_emp(&s2, "102", "Estimated Emp", "codex:gpt-5");
    transition_employee_lifecycle(
        &s2,
        &e_est,
        EmployeeLifecycle::Active,
        Some("active"),
        Some("hr"),
        None,
    )
    .expect("activate");
    s2.insert_audit_event(&mk_audit(
        "est-ok-1",
        "sess-real-est",
        &e_est,
        "mcp_call",
        "body_brief",
        "success",
        json!({}),
        120,
    ))
    .expect("insert ok audit");
    s2.insert_audit_event(&mk_audit(
        "est-fail-1",
        "sess-real-est",
        &e_est,
        "mcp_call",
        "body_asset_search",
        "failed",
        json!({"err": "timeout"}),
        100,
    ))
    .expect("insert fail audit");
    generate_work_receipt(
        &s2,
        &GenerateWorkReceiptInput {
            session_id: "sess-real-est".to_string(),
            ticket_ref: Some("TICK-REAL-EST".to_string()),
            agent_id: Some(e_est.clone()),
            modified_files: Vec::new(),
            brain_client: Some("codex".to_string()),
            generated_at: None,
        },
    )
    .expect("generate est receipt");

    let r_est = build_exec_summary(&s2, "7d", Some(assumptions.clone())).expect("exec summary est");
    assert_eq!(r_est.verified_tickets_count, 1);
    assert_eq!(r_est.evidence_mode, EVIDENCE_MODE_ESTIMATED);
    assert_eq!(r_est.measured_tokens_used, 0);
    assert_eq!(r_est.estimated_tokens_used, 4_000);
    // 5 分钟人工复核 @ $60/h = $5.00
    assert_eq!(r_est.est_human_review_cost_usd, 5.0);
    // 1 次失败工具调用返工 @ 15min * $1/min = $15.00
    assert_eq!(r_est.est_rework_penalty_usd, 15.0);
    // 毛节省 $30.00 - ($0.04 + $5.00 + $15.00) = $9.96
    assert!((r_est.est_value_saved_usd - 30.0).abs() < 1e-6);
    assert!((r_est.net_roi_usd - 9.96).abs() < 0.02);
    assert!(r_est.roi_multiple > 1.0 && r_est.roi_multiple < 2.0);

    // Case C: 真实工单 + 实测 hook_telemetry tokens -> measured
    let (_d3, s3) = open_isolated();
    let e_meas = seed_emp(&s3, "103", "Measured Emp", "claude:opus");
    transition_employee_lifecycle(
        &s3,
        &e_meas,
        EmployeeLifecycle::Active,
        Some("active"),
        Some("hr"),
        None,
    )
    .expect("activate");
    s3.insert_audit_event(&mk_audit(
        "meas-ok-1",
        "sess-real-meas",
        &e_meas,
        "mcp_call",
        "body_brief",
        "success",
        json!({}),
        60,
    ))
    .expect("insert ok audit");
    record_hook_telemetry(
        &s3,
        &HookTelemetryEvent {
            kind: "distill".to_string(),
            brain_client: "claude".to_string(),
            tool_name: "read_file".to_string(),
            action_kind: "distill_applied".to_string(),
            raw_bytes: 20_000,
            out_bytes: 4_000,
            saved_bytes: 16_000,
            est_tokens_saved: 5_000,
            exit_code: Some(0),
            outcome: "ok".to_string(),
            detail: format!("employee={e_meas} session=sess-real-meas"),
        },
    )
    .expect("record measured telemetry");
    generate_work_receipt(
        &s3,
        &GenerateWorkReceiptInput {
            session_id: "sess-real-meas".to_string(),
            ticket_ref: Some("TICK-REAL-MEAS".to_string()),
            agent_id: Some(e_meas.clone()),
            modified_files: Vec::new(),
            brain_client: Some("claude".to_string()),
            generated_at: None,
        },
    )
    .expect("generate meas receipt");

    let r_meas = build_exec_summary(&s3, "7d", Some(assumptions)).expect("exec summary meas");
    assert_eq!(r_meas.verified_tickets_count, 1);
    assert_eq!(r_meas.evidence_mode, EVIDENCE_MODE_MEASURED);
    assert_eq!(r_meas.measured_tokens_used, 10_000);
    assert_eq!(r_meas.estimated_tokens_used, 0);
    assert_eq!(r_meas.est_human_review_cost_usd, 5.0);
    assert_eq!(r_meas.est_rework_penalty_usd, 0.0);
    assert!(r_meas.net_roi_usd > 0.0);
}

#[test]
fn g4_2_hr_pip_transitions_lifecycle_counts_shadow_breaches_and_empty_db_is_honest() {
    let (_dir, storage) = open_isolated();

    // 1. 空库 360 考评覆盖率必须为 0.0 且 review_coverage_applicable = false
    let empty_funnel = build_hr_funnel_report(&storage, "14d").expect("empty funnel");
    assert_eq!(empty_funnel.total_employees, 0);
    assert_eq!(empty_funnel.review_coverage_pct, 0.0);
    assert!(!empty_funnel.review_coverage_applicable);

    // 2. Probation 员工发生 shadow policy_breach，然后发起 PIP -> 自动流转至 PipRestricted
    let e_prob = seed_emp(&storage, "201", "Probation PIP", "codex:gpt-5");
    record_shadow_reconciliation(
        &storage,
        &e_prob,
        ShadowProposalInput {
            case_ref: "case-breach-1".to_string(),
            proposed_action: "drop prod table".to_string(),
            proposed_steps: vec!["run sql".to_string()],
            human_action: Some("deny".to_string()),
            human_steps: vec!["block".to_string()],
            policy_breach: true,
            reviewer: Some("sec-lead".to_string()),
            notes: Some("simulated shadow violation".to_string()),
        },
    )
    .expect("record shadow policy breach");

    // 3. Active 员工发起 PIP -> 也自动流转至 PipRestricted
    let e_active = seed_emp(&storage, "202", "Active PIP", "claude:sonnet");
    transition_employee_lifecycle(
        &storage,
        &e_active,
        EmployeeLifecycle::Active,
        Some("graduated"),
        Some("hr"),
        None,
    )
    .expect("activate");

    create_pip_plan(
        &storage,
        &e_prob,
        &PipPlanCreateInput {
            owner: "hr-lead".to_string(),
            reason: "影子期策略违规".to_string(),
            target_min_kpi: 0.0,
            require_zero_redlines: true,
            min_closed_tickets: 0,
            min_followup_improved: 0,
            due_days: 14,
        },
    )
    .expect("pip-start probation");
    create_pip_plan(
        &storage,
        &e_active,
        &PipPlanCreateInput {
            owner: "hr-lead".to_string(),
            reason: "在岗绩效辅导".to_string(),
            target_min_kpi: 0.0,
            require_zero_redlines: true,
            min_closed_tickets: 0,
            min_followup_improved: 0,
            due_days: 14,
        },
    )
    .expect("pip-start active");

    assert_eq!(
        require_employee(&storage, &e_prob).expect("emp").lifecycle,
        EmployeeLifecycle::PipRestricted
    );
    assert_eq!(
        require_employee(&storage, &e_active).expect("emp").lifecycle,
        EmployeeLifecycle::PipRestricted
    );

    // pip-status 必须将影子期 policy_breach 计入 current_redlines 并阻断达标
    let eval = get_active_pip_evaluation(&storage, &e_prob, "14d")
        .expect("eval")
        .expect("active pip");
    assert_eq!(eval.current_redlines, 1);
    assert!(!eval.criteria_met);
    assert!(eval.blockers.iter().any(|b| b.contains("红线")));

    // hr-funnel 与 CEO exec-summary 双双如实统计
    let funnel = build_hr_funnel_report(&storage, "14d").expect("hr funnel");
    assert_eq!(funnel.active_pip_count, 2);
    assert!(funnel.review_coverage_applicable);
    let pip_stage = funnel
        .stages
        .iter()
        .find(|s| s.stage == "pip_restricted")
        .expect("pip_restricted stage");
    assert_eq!(pip_stage.count, 2);
    assert!(pip_stage.employee_ids.contains(&e_prob));
    assert!(pip_stage.employee_ids.contains(&e_active));

    let ceo = build_exec_summary(&storage, "14d", None).expect("exec summary");
    assert_eq!(ceo.risk_exposure.vetoed_or_pip_count, 2);
}

#[test]
fn g4_3_signals_v2_cli_parse_denominator_and_fde_security_block_exemption() {
    let (_dir, storage) = open_isolated();
    let cfg = Config::default();

    // 注入 27 条纯报错 cli_parse 事件
    for i in 0..27 {
        record_hook_telemetry(
            &storage,
            &HookTelemetryEvent {
                kind: "issue_friction".to_string(),
                brain_client: "cli".to_string(),
                tool_name: "cli_parse".to_string(),
                action_kind: "cli_arg_error".to_string(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: Some(2),
                outcome: "failed".to_string(),
                detail: format!("kind=dx_contract_ambiguity arg_error_{i}"),
            },
        )
        .expect("record cli_parse error");
    }

    // 注入 100 条 effectiveness_ledger 全局调用基线（远大于 27）
    for i in 0..100 {
        storage
            .insert_effectiveness_event(&EffectivenessLedgerRecord {
                event_id: format!("eff-{i}"),
                session_id: "s-eff".to_string(),
                source_channel: "mcp".to_string(),
                tool_or_action: "body_brief".to_string(),
                provenance_rule: "brief_jit".to_string(),
                baseline_tokens: 1000,
                body_tokens: 200,
                tokens_saved: 800,
                baseline_rounds: 3,
                body_rounds: 1,
                rounds_saved: 2,
                hazard_intercepted: 0,
                noise_blocked: 0,
                elapsed_us: 1_500,
                evidence_summary: "ok".to_string(),
                created_at: Utc::now().to_rfc3339(),
            })
            .expect("insert effectiveness");
    }

    // 注入预期内的 FDE 安全拦截事件（绝不能变为 P0 self_fault / Harmful）
    assert!(is_expected_security_block(
        "fde_role_pack",
        "role_ingest",
        "plaintext_secret detected and blocked"
    ));
    storage
        .insert_audit_event(&mk_audit(
            "fde-sec-1",
            "sess-fde",
            "fde",
            "daemon",
            "role_ingest",
            "failed",
            json!({"err": "plaintext_secret blocked fail-closed"}),
            30,
        ))
        .expect("insert fde secret block audit");
    record_hook_telemetry(
        &storage,
        &HookTelemetryEvent {
            kind: "issue_friction".to_string(),
            brain_client: "cli".to_string(),
            tool_name: "role_plugin_run".to_string(),
            action_kind: "injection_blocked".to_string(),
            raw_bytes: 0,
            out_bytes: 0,
            saved_bytes: 0,
            est_tokens_saved: 0,
            exit_code: Some(1),
            outcome: "blocked".to_string(),
            detail: "prompt injection blocked by role plugin guard".to_string(),
        },
    )
    .expect("insert fde injection block telemetry");

    let rep = IssueFlywheelEngine::collect_candidates(
        &storage,
        &cfg,
        &IssueCandidatesOptions {
            window: "14d".to_string(),
            min_count: 1,
            tier: PrivacyTier::L1,
            category_filter: None,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            include_reported: true,
        },
    )
    .expect("collect candidates");

    let cli_cand = rep
        .candidates
        .iter()
        .find(|c| c.component == "cli_parse")
        .expect("cli_parse candidate");
    assert_eq!(cli_cand.occurrences, 27);
    assert!(
        cli_cand.denominator_calls >= 100,
        "expected global denominator >= 100, got {}",
        cli_cand.denominator_calls
    );
    assert!(
        cli_cand.friction_rate_bps < 10_000,
        "cli_parse denominator inverted to 10000 bps!"
    );

    assert!(
        !rep.candidates.iter().any(|c| {
            c.severity == "P0"
                && (c.component.contains("role_ingest") || c.component.contains("role_plugin_run"))
        }),
        "expected FDE fail-closed security blocks must not emit P0 defects: {:?}",
        rep.candidates
    );
}

#[test]
fn g4_3_metrics_has_zero_empty_families_and_no_fabricated_feishu_when_idle() {
    let (_dir, storage) = open_isolated();
    let txt = render_flagship_prometheus_metrics(storage.provider().as_ref(), 42.0);

    let mut declared_types: Vec<String> = Vec::new();
    let mut sample_counts: BTreeMap<String, usize> = BTreeMap::new();
    for line in txt.lines() {
        if let Some(rest) = line.strip_prefix("# TYPE ") {
            if let Some((name, _kind)) = rest.split_once(' ') {
                declared_types.push(name.trim().to_string());
                sample_counts.entry(name.trim().to_string()).or_insert(0);
            }
            continue;
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        for name in &declared_types {
            let matches_sample = line
                .strip_prefix(name.as_str())
                .map(|tail| {
                    tail.starts_with(' ')
                        || tail.starts_with('{')
                        || tail.starts_with("_bucket{")
                        || tail.starts_with("_sum{")
                        || tail.starts_with("_count{")
                })
                .unwrap_or(false);
            if matches_sample {
                *sample_counts.entry(name.clone()).or_insert(0) += 1;
            }
        }
    }

    assert!(!declared_types.is_empty(), "expected declared metric families");
    let empty_families: Vec<String> = declared_types
        .into_iter()
        .filter(|name| sample_counts.get(name).copied().unwrap_or(0) == 0)
        .collect();
    assert!(
        empty_families.is_empty(),
        "found empty Prometheus metric families: {empty_families:?}"
    );

    assert!(txt.contains("agent_body_issue_candidates_total{"));
    assert!(txt.contains("agent_body_issue_submissions_total{"));
    assert!(
        !txt.contains("agent_body_im_gateway_dispatch_total{channel=\"feishu\",outcome=\"ok\"} 0"),
        "must not fabricate idle feishu dispatch traffic"
    );
    assert!(
        !txt.contains("agent_body_im_callback_total{channel=\"feishu\",result=\"approved\"} 0"),
        "must not fabricate idle feishu callback traffic"
    );
}
