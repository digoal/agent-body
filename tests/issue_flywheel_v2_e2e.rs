//! RFC 41: Full-Stack Zero-Token Self-Evolving Issue Flywheel 2.0 E2E Tests

use std::sync::{Mutex, OnceLock};

use agent_body::api::mcp::McpServer;
use agent_body::config::Config;
use agent_body::feedback::issue_flywheel::{
    extract_cli_arg_skeleton, extract_json_keys_skeleton, outbound_privacy_block_count,
    record_issue_mark, submit_or_preview_issue, validate_outbound_markdown,
    IssueCandidatesOptions, IssueDraftOptions, IssueFlywheelEngine, IssueLedgerEntry,
    IssueMarkStatus, IssueSubmitOptions, PrivacyTier, DEFAULT_GITHUB_REPO,
    MAX_LLM_BUNDLE_BYTES,
};
use agent_body::hooks::telemetry_sink::{record_hook_telemetry, HookTelemetryEvent};
use agent_body::storage::models::AuditEventRecord;
use agent_body::storage::Storage;
use chrono::{Duration, Utc};
use serde_json::json;

fn env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

#[allow(clippy::too_many_arguments)]
fn mk_audit(
    id: &str,
    cat: &str,
    action: &str,
    target: &str,
    outcome: &str,
    elapsed_us: i64,
    delta: serde_json::Value,
    secs_ago: i64,
) -> AuditEventRecord {
    AuditEventRecord {
        event_id: id.into(),
        trace_id: format!("tr-{id}"),
        session_id: "s-v2".into(),
        domain: "IN_AGENT".into(),
        actor_kind: "agent".into(),
        actor_id: "emp-v2".into(),
        source_channel: "mcp".into(),
        category: cat.into(),
        action: action.into(),
        target_type: "tool".into(),
        target_id: target.into(),
        concurrency_mode: None,
        outcome: outcome.into(),
        before_after_delta: delta,
        elapsed_us,
        evidence_sha256: "0".repeat(64),
        created_at: (Utc::now() - Duration::seconds(secs_ago)).to_rfc3339(),
    }
}

#[test]
fn flywheel_v2_eight_categories_denominator_bundle_and_ledger() -> anyhow::Result<()> {
    let storage = Storage::open_in_memory()?;
    let cfg = Config::default();

    // 1. self_fault (P0)
    storage.insert_audit_event(&mk_audit(
        "v2-sf-1",
        "mcp_call",
        "body_brief",
        "t1",
        "failed",
        500,
        json!({"err": "boom 10.2.3.4 ops@corp.local"}),
        120,
    ))?;
    // Additional successful calls for denominator math
    for i in 0..3 {
        storage.insert_audit_event(&mk_audit(
            &format!("v2-ok-{i}"),
            "mcp_call",
            "body_brief",
            "t1",
            "success",
            500,
            json!({}),
            60 + i,
        ))?;
    }

    // 2. guard_fp
    storage.insert_audit_event(&mk_audit(
        "v2-gf-b",
        "hook_pre_guard",
        "shell_guard",
        "cmd-z",
        "blocked",
        400,
        json!({}),
        200,
    ))?;
    storage.insert_audit_event(&mk_audit(
        "v2-gf-s",
        "hook_post_exec",
        "shell_guard",
        "cmd-z",
        "success",
        400,
        json!({}),
        180,
    ))?;

    // 3. prescription_miss (failure_taxonomy:other)
    record_hook_telemetry(
        &storage,
        &HookTelemetryEvent {
            kind: "failure_taxonomy".into(),
            brain_client: "claude".into(),
            tool_name: "run_command".into(),
            action_kind: "other".into(),
            raw_bytes: 0,
            out_bytes: 0,
            saved_bytes: 0,
            est_tokens_saved: 0,
            exit_code: Some(1),
            outcome: "observed".into(),
            detail: "unclassified".into(),
        },
    )?;

    // 4. waste_signal
    record_hook_telemetry(
        &storage,
        &HookTelemetryEvent {
            kind: "distill_reread".into(),
            brain_client: "claude".into(),
            tool_name: "read_file".into(),
            action_kind: "distill_fallback_read".into(),
            raw_bytes: 0,
            out_bytes: 0,
            saved_bytes: 0,
            est_tokens_saved: 0,
            exit_code: None,
            outcome: "observed".into(),
            detail: "reread".into(),
        },
    )?;

    // 5. dx_contract_ambiguity (CLI usage error)
    storage.insert_audit_event(&mk_audit(
        "v2-dx-1",
        "cli",
        "cli_parse",
        "cli",
        "failed",
        100,
        json!({"code": "CLI_USAGE_ERROR"}),
        90,
    ))?;

    // 6. perf_regression
    storage.insert_audit_event(&mk_audit(
        "v2-pf-1",
        "mcp_call",
        "body_asset_search",
        "a1",
        "success",
        150_000,
        json!({}),
        50,
    ))?;

    // 7. retro_recurring_friction (via fde_gap_signal)
    storage.provider().event_append(
        "fde_gap_signal",
        &agent_body_sdk::KernelEventRecord {
            schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
            event_id: "ev-gap-1".into(),
            stream: "fde_gap_signal".into(),
            event_type: "zero_hit".into(),
            source_ext: "test".into(),
            entity_id: Some("secret-customer-role".into()),
            occurred_at: Utc::now().to_rfc3339(),
            payload: json!({"query": "SUPER_SECRET_CUSTOMER_QUERY"}),
            evidence_sha256: "0".repeat(64),
            action: None,
        },
    )?;

    let rep = IssueFlywheelEngine::collect_candidates(
        &storage,
        &cfg,
        &IssueCandidatesOptions {
            window: "14d".into(),
            min_count: 1,
            tier: PrivacyTier::L1,
            category_filter: None,
            repo: DEFAULT_GITHUB_REPO.into(),
            include_reported: false,
        },
    )?;
    assert_eq!(rep.flywheel_version, "2.0");
    assert!(rep.zero_token_guarantee);
    assert!(rep.privacy_audit.verified_clean);

    let rep_json = serde_json::to_string(&rep)?;
    assert!(!rep_json.contains("SUPER_SECRET_CUSTOMER_QUERY"));
    assert!(!rep_json.contains("secret-customer-role"));
    assert!(!rep_json.contains("10.2.3.4"));
    assert!(!rep_json.contains("ops@corp.local"));

    let sf = rep
        .candidates
        .iter()
        .find(|c| c.category == "self_fault")
        .expect("self_fault candidate");
    assert!(sf.denominator_calls >= 4);
    assert!(sf.friction_rate_bps > 0 && sf.friction_rate_bps <= 10_000);

    let cats: Vec<&str> = rep.candidates.iter().map(|c| c.category.as_str()).collect();
    for expected in [
        "self_fault",
        "guard_fp",
        "prescription_miss",
        "waste_signal",
        "dx_contract_ambiguity",
        "perf_regression",
        "retro_recurring_friction",
    ] {
        assert!(cats.contains(&expected), "missing category {expected}, got {cats:?}");
    }

    // Legacy category alias dx_friction still matches dx_contract_ambiguity
    let dx_alias = IssueFlywheelEngine::collect_candidates(
        &storage,
        &cfg,
        &IssueCandidatesOptions {
            window: "14d".into(),
            min_count: 1,
            tier: PrivacyTier::L1,
            category_filter: Some("dx_friction".into()),
            repo: DEFAULT_GITHUB_REPO.into(),
            include_reported: false,
        },
    )?;
    assert!(!dx_alias.candidates.is_empty());
    assert!(dx_alias
        .candidates
        .iter()
        .all(|c| c.category == "dx_contract_ambiguity"));

    // Isolated LLM enrichment bundle <= 2 KiB and clean
    let draft = IssueFlywheelEngine::build_draft(
        &storage,
        &cfg,
        &IssueDraftOptions {
            window: "14d".into(),
            min_count: 1,
            fingerprint: Some(sf.fingerprint.clone()),
            repo: DEFAULT_GITHUB_REPO.into(),
            out_path: None,
            include_llm_bundle: true,
            include_reported: true,
        },
    )?;
    let bundle = draft.llm_enrichment_bundle.expect("llm bundle");
    let bundle_json = serde_json::to_string(&bundle)?;
    assert!(
        bundle_json.len() <= MAX_LLM_BUNDLE_BYTES,
        "bundle too large: {} B",
        bundle_json.len()
    );
    assert!(!bundle.crate_module_hints.is_empty());

    // Cooldown suppresses reported fingerprint; upgrade version triggers regression
    record_issue_mark(
        &storage,
        IssueLedgerEntry::new(
            &sf.fingerprint,
            IssueMarkStatus::Reported,
            env!("CARGO_PKG_VERSION"),
            Some(101),
            Some("https://github.com/digoal/agent-body/issues/101".into()),
            "filed for test",
            14,
        ),
    )?;
    let rep_after_mark = IssueFlywheelEngine::collect_candidates(
        &storage,
        &cfg,
        &IssueCandidatesOptions {
            window: "14d".into(),
            min_count: 1,
            tier: PrivacyTier::L1,
            category_filter: None,
            repo: DEFAULT_GITHUB_REPO.into(),
            include_reported: false,
        },
    )?;
    assert!(rep_after_mark.suppressed_cooldown_or_muted >= 1);
    assert!(rep_after_mark
        .candidates
        .iter()
        .all(|c| c.fingerprint != sf.fingerprint));

    // Prior-version mark triggers regression + decay tracking
    let target_fp = rep_after_mark.candidates[0].fingerprint.clone();
    record_issue_mark(
        &storage,
        IssueLedgerEntry::new(
            &target_fp,
            IssueMarkStatus::Reported,
            "0.1.0",
            Some(12),
            None,
            "old version",
            14,
        ),
    )?;
    let rep_reg = IssueFlywheelEngine::collect_candidates(
        &storage,
        &cfg,
        &IssueCandidatesOptions {
            window: "14d".into(),
            min_count: 1,
            tier: PrivacyTier::L1,
            category_filter: None,
            repo: DEFAULT_GITHUB_REPO.into(),
            include_reported: true,
        },
    )?;
    let reg_c = rep_reg
        .candidates
        .iter()
        .find(|c| c.fingerprint == target_fp)
        .expect("regression candidate");
    assert_eq!(reg_c.report_state, "regression");
    assert!(rep_reg.self_observability.post_upgrade_prior_reported >= 1);

    Ok(())
}

#[test]
fn secondary_privacy_gate_and_mock_gh_dedup_submitter() -> anyhow::Result<()> {
    let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
    let storage = Storage::open_in_memory()?;
    let cfg = Config::default();

    let fp = "ab-fp:deadbeef1234";
    let before_blocks = outbound_privacy_block_count();
    let tainted = format!("leak 192.168.1.99 ops@secret.corp\n<!-- {fp} -->\n");
    assert!(validate_outbound_markdown(&tainted, fp, None).is_err());
    let missing_marker = "clean body without marker";
    assert!(validate_outbound_markdown(missing_marker, fp, None).is_err());
    assert!(outbound_privacy_block_count() >= before_blocks + 2);

    let clean_md = format!("## Summary\n\nReproducible friction.\n\n<!-- {fp} -->\n");

    // 1. Mock OPEN issue -> comment_plus_one (default dry-run)
    std::env::set_var(
        "AGENT_BODY_GH_MOCK_SEARCH_JSON",
        r#"[{"number":88,"title":"existing","state":"OPEN","url":"https://github.com/digoal/agent-body/issues/88"}]"#,
    );
    let r_open = submit_or_preview_issue(
        &storage,
        &cfg,
        &IssueSubmitOptions {
            fingerprint: fp.into(),
            window: "14d".into(),
            repo: DEFAULT_GITHUB_REPO.into(),
            title: None,
            body_file: None,
            inline_markdown: Some(clean_md.clone()),
            confirm: false,
        },
    )?;
    assert!(r_open.dry_run && !r_open.executed);
    assert_eq!(r_open.dedup_action, "comment_plus_one");
    assert_eq!(r_open.target_issue_number, Some(88));

    // 2. Mock CLOSED issue -> create_regression
    std::env::set_var(
        "AGENT_BODY_GH_MOCK_SEARCH_JSON",
        r#"[{"number":77,"title":"fixed","state":"CLOSED","url":"https://github.com/digoal/agent-body/issues/77"}]"#,
    );
    let r_closed = submit_or_preview_issue(
        &storage,
        &cfg,
        &IssueSubmitOptions {
            fingerprint: fp.into(),
            window: "14d".into(),
            repo: DEFAULT_GITHUB_REPO.into(),
            title: Some("[P1][self_fault] boom".into()),
            body_file: None,
            inline_markdown: Some(clean_md.clone()),
            confirm: false,
        },
    )?;
    assert_eq!(r_closed.dedup_action, "create_regression");
    assert!(r_closed.title.starts_with("[Regression] "));

    // 3. Mock empty search + confirm with mock submit URL -> create_new & records ledger
    std::env::set_var("AGENT_BODY_GH_MOCK_SEARCH_JSON", "[]");
    std::env::set_var(
        "AGENT_BODY_GH_MOCK_SUBMIT_URL",
        "https://github.com/digoal/agent-body/issues/999",
    );
    let r_new = submit_or_preview_issue(
        &storage,
        &cfg,
        &IssueSubmitOptions {
            fingerprint: fp.into(),
            window: "14d".into(),
            repo: DEFAULT_GITHUB_REPO.into(),
            title: Some("[P2][dx_contract_ambiguity] flag".into()),
            body_file: None,
            inline_markdown: Some(clean_md),
            confirm: true,
        },
    )?;
    std::env::remove_var("AGENT_BODY_GH_MOCK_SEARCH_JSON");
    std::env::remove_var("AGENT_BODY_GH_MOCK_SUBMIT_URL");

    assert!(!r_new.dry_run && r_new.executed);
    assert_eq!(r_new.dedup_action, "create_new");
    assert_eq!(
        r_new.submitted_url.as_deref(),
        Some("https://github.com/digoal/agent-body/issues/999")
    );
    Ok(())
}

#[test]
fn skeleton_extractors_and_mcp_parity_work_with_zero_value_leaks() -> anyhow::Result<()> {
    let args = vec![
        "body".to_string(),
        "issue-candidates".to_string(),
        "--bad-flag".to_string(),
        "sk-secret-value-12345".to_string(),
    ];
    let skel = extract_cli_arg_skeleton(&args);
    assert!(skel.contains("--bad-flag"));
    assert!(!skel.contains("sk-secret-value-12345"));

    let keys = extract_json_keys_skeleton(&json!({"secret": "top-secret-token", "action": "issue_mark"}));
    assert_eq!(keys, vec!["action".to_string(), "secret".to_string()]);

    let storage = Storage::open_in_memory()?;
    storage.insert_audit_event(&mk_audit(
        "mp-1",
        "mcp_call",
        "body_brief",
        "t1",
        "failed",
        500,
        json!({"err": "boom"}),
        30,
    ))?;
    let server = McpServer::new(storage);

    // 1. Fail-then-succeed 60s captures key diff only
    let bad_req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "body_governance", "arguments": {"action": "issue_mark", "bad_param": "SUPER_SECRET_VAL"}}
    });
    let _ = server.handle_message(&bad_req.to_string());

    let ic_req = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "body_governance", "arguments": {"action": "issue_candidates", "window": "14d", "min_count": 1}}
    });
    let ic_raw = server.handle_message(&ic_req.to_string()).expect("resp");
    let ic_resp: serde_json::Value = serde_json::from_str(&ic_raw)?;
    let ic_text = ic_resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    let ic_json: serde_json::Value = serde_json::from_str(ic_text)?;
    assert_eq!(ic_json["flywheel_version"].as_str(), Some("2.0"));
    assert!(ic_json.get("action_counts").is_some());
    assert!(ic_json.get("candidates").is_some());
    assert!(ic_json.get("self_observability").is_some());
    assert!(!ic_text.contains("SUPER_SECRET_VAL"));

    let fp = ic_json["candidates"][0]["fingerprint"].as_str().expect("fp").to_string();

    // 2. issue_draft via MCP
    let dr_req = json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "body_governance", "arguments": {"action": "issue_draft", "target": fp, "window": "14d"}}
    });
    let dr_raw = server.handle_message(&dr_req.to_string()).expect("resp");
    let dr_resp: serde_json::Value = serde_json::from_str(&dr_raw)?;
    let dr_json: serde_json::Value =
        serde_json::from_str(dr_resp["result"]["content"][0]["text"].as_str().unwrap_or(""))?;
    assert!(dr_json.get("llm_enrichment_bundle").is_some());

    // 3. issue_mark via MCP
    let mk_req = json!({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": {"name": "body_governance", "arguments": {"action": "issue_mark", "target": fp, "decision": "muted", "note": "mcp-test"}}
    });
    let mk_raw = server.handle_message(&mk_req.to_string()).expect("resp");
    let mk_resp: serde_json::Value = serde_json::from_str(&mk_raw)?;
    let mk_json: serde_json::Value =
        serde_json::from_str(mk_resp["result"]["content"][0]["text"].as_str().unwrap_or(""))?;
    assert_eq!(mk_json["status"].as_str(), Some("muted"));
    Ok(())
}
