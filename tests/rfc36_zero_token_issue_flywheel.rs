use std::fs;
use std::process::Command;

use agent_body::hooks::telemetry_sink::{record_hook_telemetry, HookTelemetryEvent};
use agent_body::storage::models::AuditEventRecord;
use agent_body::storage::Storage;
use chrono::{Duration, Utc};
use serde_json::Value;

#[test]
fn rfc36_cli_issue_candidates_and_draft_are_zero_token_and_fail_closed_clean() {
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let ws = tempfile::tempdir().expect("tempdir");
    let data_dir = ws.path().join("data");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let db_path = data_dir.join("body.db");
    let cfg_path = ws.path().join("config.toml");

    fs::write(
        &cfg_path,
        format!(
            "data_dir = \"{}\"\ndb_path = \"{}\"\n[storage]\nbackend = \"sqlite\"\n",
            data_dir.to_string_lossy().replace('\\', "/"),
            db_path.to_string_lossy().replace('\\', "/")
        ),
    )
    .expect("write config.toml");

    // 预建隔离库并写入含敏感数据的多类硬摩擦样本
    let storage = Storage::open(&db_path).expect("open isolated db");
    let leaked_home = ws.path().display().to_string();
    let fake_key = "sk-ABCDEFGHIJKLMNOPQRSTUVWXYZ123456";
    let fake_ip = "10.99.88.77";
    let fake_email = "oncall-secret@acme-internal.example";
    let fake_dsn = "postgres://admin:supersecret@db.internal:5432/prod_billing";

    for i in 0..2 {
        storage
            .insert_audit_event(&AuditEventRecord {
                event_id: format!("rfc36-sf-{i}"),
                trace_id: format!("tr-sf-{i}"),
                session_id: "s-rfc36".into(),
                domain: "IN_AGENT".into(),
                actor_kind: "agent".into(),
                actor_id: "emp-01".into(),
                source_channel: "mcp".into(),
                category: "mcp_call".into(),
                action: "body_memory_search".into(),
                target_type: "tool".into(),
                target_id: "mem".into(),
                concurrency_mode: None,
                outcome: "failed".into(),
                before_after_delta: serde_json::json!({
                    "error": format!("connect {fake_dsn} ip={fake_ip} owner={fake_email} key={fake_key} file={leaked_home}/secret.rs")
                }),
                elapsed_us: 1200,
                evidence_sha256: "0".repeat(64),
                created_at: (Utc::now() - Duration::seconds(60 + i * 10)).to_rfc3339(),
            })
            .expect("insert self_fault");
    }

    for _ in 0..2 {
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
                detail: format!("reread {leaked_home}/tmp/distill/out.log"),
            },
        )
        .expect("insert distill_reread");
    }
    drop(storage);

    let run = |args: &[&str]| -> String {
        let out = Command::new(bin)
            .env("HOME", ws.path())
            .env_remove("AGENT_BODY_HOME")
            .env_remove("AGENT_BODY_CONFIG")
            .arg("--config")
            .arg(&cfg_path)
            .args(args)
            .output()
            .expect("run cli");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "CLI failed {:?}\nstdout={}\nstderr={}",
            args,
            String::from_utf8_lossy(&out.stdout),
            stderr
        );
        assert!(!stderr.contains("[config][WARN]"), "unexpected config warn: {stderr}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let cand_raw = run(&["body", "issue-candidates", "--window", "7d", "--min-count", "2", "--json"]);
    let cand_json: Value = serde_json::from_str(&cand_raw).expect("parse candidates json");
    assert_eq!(cand_json["schema_version"], "agent-body.issue-candidates.v1");
    assert_eq!(cand_json["zero_token_guarantee"], true);
    assert_eq!(cand_json["privacy_audit"]["verified_clean"], true);
    for forbidden in [fake_key, fake_ip, fake_email, "supersecret", &leaked_home] {
        assert!(!cand_raw.contains(forbidden), "candidates leaked sensitive string: {forbidden}");
    }
    let candidates = cand_json["candidates"].as_array().expect("candidates array");
    assert!(candidates.len() >= 2, "expected self_fault + distill_reread candidates");
    let top_fp = candidates[0]["fingerprint"].as_str().expect("top fingerprint");
    assert!(top_fp.starts_with("ab-fp:"));

    let draft_path = ws.path().join("draft.md");
    let draft_raw = run(&[
        "body",
        "issue-draft",
        "--window",
        "7d",
        "--fingerprint",
        top_fp,
        "--out",
        draft_path.to_str().expect("utf8 path"),
        "--json",
    ]);
    let draft_json: Value = serde_json::from_str(&draft_raw).expect("parse draft json");
    assert_eq!(draft_json["fingerprint"], top_fp);
    assert_eq!(draft_json["privacy_audit"]["verified_clean"], true);

    let draft_md = fs::read_to_string(&draft_path).expect("read draft.md");
    assert!(draft_md.contains(&format!("<!-- {top_fp} -->")));
    let mut outbound_json = draft_json.clone();
    if let Some(obj) = outbound_json.as_object_mut() {
        // written_path 与 gh_create_command 的 --body-file 为本地调用方传入的 --out 路径，不属于外发正文
        obj.remove("written_path");
        obj.remove("gh_create_command");
    }
    let outbound_raw = serde_json::to_string(&outbound_json).expect("serialize outbound draft");
    for forbidden in [fake_key, fake_ip, fake_email, "supersecret", &leaked_home] {
        assert!(!outbound_raw.contains(forbidden), "draft outbound json leaked sensitive string: {forbidden}");
        assert!(!draft_md.contains(forbidden), "draft md leaked sensitive string: {forbidden}");
    }
    let gh_create_cmd = draft_json["gh_create_command"].as_str().expect("gh_create_command");
    for secret in [fake_key, fake_ip, fake_email, "supersecret"] {
        assert!(!gh_create_cmd.contains(secret), "gh_create_command leaked secret: {secret}");
    }
}
