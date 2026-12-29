use std::fs;
use std::path::PathBuf;
use std::process::Command;

use agent_body::ecosystem::role_pack::init_role_pack_scaffold;
use agent_body::ecosystem::role_pack_m3::{
    aggregate_role_gaps, audit_sanitized_export_dir, export_sanitized_role_pack,
    record_fde_gap_signal, RoleExportOptions,
};
use agent_body::ecosystem::role_pack_ops::{
    ingest_role_pack, recall_for_role, RoleIngestOptions,
};
use agent_body::feedback::feature_scorecard::{FeatureVerdict, FEATURE_CATALOG};
use agent_body::feedback::product_evolution::ProductEvolutionEngine;
use agent_body::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::parity_api::role_endpoints::try_route_body_roles;
use serde_json::{json, Value};

fn temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{}-{}", prefix, uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn open_temp_storage(dir: &std::path::Path) -> Storage {
    let db_path = dir.join("body.db");
    Storage::open(&db_path).expect("open temp storage")
}

fn agent_body_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agent-body"))
}

fn seed_custom_customer_pack(dir: &std::path::Path, role_id: &str) {
    init_role_pack_scaffold(dir, role_id, Some("Acme DBA"), true).expect("init scaffold");
    // 注入典型的客户私密元数据：私有 IP、内网域名、邮箱、DDL 表名、组织名
    let role_toml = fs::read_to_string(dir.join("role.toml")).expect("read role.toml");
    let role_toml = role_toml.replace(
        "summary = \"\"",
        "summary = \"运维 10.23.45.67 db.acme.internal 联系 dba@acme.corp\"",
    );
    let role_toml = role_toml
        .replace("org_unit = \"platform\"", "org_unit = \"AcmeFinOpsUnit\"")
        .replace("owner = \"fde\"", "owner = \"alice@acme.corp\"")
        .replace("tenant_id = \"default\"", "tenant_id = \"tenant_acme_prod\"");
    fs::write(dir.join("role.toml"), role_toml).expect("write role.toml");

    let ddl_path = dir.join("corpus/schema.sql");
    if let Some(parent) = ddl_path.parent() {
        fs::create_dir_all(parent).expect("mkdir corpus");
    }
    fs::write(
        &ddl_path,
        "CREATE TABLE acme_secret_ledger (\n  id BIGINT PRIMARY KEY,\n  amount NUMERIC(18,2)\n);\n",
    )
    .expect("write schema.sql");

    let corpus_path = dir.join("corpus.toml");
    let mut corpus_toml = fs::read_to_string(&corpus_path).expect("read corpus.toml");
    corpus_toml.push_str(
        "\n[[sources]]\nid = \"acme_schema_ddl\"\nslot = \"data_schema\"\npath = \"corpus/schema.sql\"\nchunking = \"sql_ddl\"\nauthority_rank = 1\n",
    );
    fs::write(&corpus_path, corpus_toml).expect("write corpus.toml");
}

#[test]
fn m3_gaps_flywheel_records_zero_hit_and_serves_web_api() {
    let tmp = temp_dir("fde-m3-gaps");
    let pack_dir = tmp.join("pack");
    init_role_pack_scaffold(&pack_dir, "m3-gap-role", Some("Gap Role"), true)
        .expect("init scaffold");
    let storage = open_temp_storage(&tmp);
    ingest_role_pack(&storage, &pack_dir, &RoleIngestOptions::default()).expect("ingest");

    // 触发 0 命中召回，应自动写入 fde_gap_signal(zero_hit)
    let recall = recall_for_role(
        &storage,
        "m3-gap-role",
        "完全不存在的量子火星协议zzzz999",
        5,
        false,
    )
    .expect("recall zero hit");
    assert!(recall.hits.is_empty());

    record_fde_gap_signal(
        &storage,
        "m3-gap-role",
        "guard_blocked",
        "DROP TABLE prod_orders",
        "blocked by redline guard",
        json!({ "rule": "no_drop_table" }),
    )
    .expect("record guard_blocked");
    record_fde_gap_signal(
        &storage,
        "m3-gap-role",
        "handoff_escalated",
        "refund_over_50k",
        "escalated to CFO",
        json!({}),
    )
    .expect("record handoff");

    let rep = aggregate_role_gaps(&storage, "m3-gap-role", None, 10).expect("aggregate gaps");
    assert_eq!(rep.zero_hit_count, 1);
    assert_eq!(rep.guard_blocked_count, 1);
    assert_eq!(rep.handoff_escalated_count, 1);
    assert_eq!(rep.total_signals, 3);
    assert!(!rep.recommendations.is_empty());

    // Web REST: GET /api/v1/body/roles/:id/gaps
    let req = HttpRequest {
        method: Method::Get,
        path: "/api/v1/body/roles/m3-gap-role/gaps".to_string(),
        raw_query: "limit=5".to_string(),
        query_params: [("limit".to_string(), "5".to_string())]
            .into_iter()
            .collect(),
        headers: Default::default(),
        body: Vec::new(),
    };
    let resp = try_route_body_roles(&req, &storage, &None).expect("route matched");
    assert_eq!(resp.status, StatusCode::OK);
    let body_json: Value = serde_json::from_slice(&resp.body).expect("parse json");
    let data = &body_json["data"];
    assert_eq!(data["role_id"], "m3-gap-role");
    assert_eq!(data["total_signals"], 3);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_export_sanitized_strips_customer_secrets_and_fail_closed_audits() {
    let tmp = temp_dir("fde-m3-export");
    let src_dir = tmp.join("customer-pack");
    let out_dir = tmp.join("exported-pack");
    seed_custom_customer_pack(&src_dir, "acme-dba-prod");

    // 1. 未传 --sanitize 必须阻断
    let err_no_flag = export_sanitized_role_pack(
        &src_dir,
        &out_dir,
        &RoleExportOptions {
            sanitize: false,
            force: false,
        },
    );
    assert!(err_no_flag.is_err());

    // 2. 重叠目录必须阻断
    let err_overlap = export_sanitized_role_pack(
        &src_dir,
        &src_dir.join("nested"),
        &RoleExportOptions {
            sanitize: true,
            force: true,
        },
    );
    assert!(err_overlap.is_err());

    // 3. 合法去敏导出
    let rep = export_sanitized_role_pack(
        &src_dir,
        &out_dir,
        &RoleExportOptions {
            sanitize: true,
            force: false,
        },
    )
    .expect("sanitized export ok");
    assert!(rep.sanitized_ok);
    assert!(rep.audit_findings.is_empty());
    assert!(rep.redacted_table_names >= 1);
    assert!(rep.placeholder_corpus_files >= 1);

    let role_out = fs::read_to_string(out_dir.join("role.toml")).expect("read exported role.toml");
    let sql_out =
        fs::read_to_string(out_dir.join("corpus/schema.sql")).expect("read exported schema.sql");
    for leaked in [
        "10.23.45.67",
        "db.acme.internal",
        "dba@acme.corp",
        "alice@acme.corp",
        "tenant_acme_prod",
        "AcmeFinOpsUnit",
        "acme_secret_ledger",
    ] {
        assert!(
            !role_out.contains(leaked) && !sql_out.contains(leaked),
            "exported pack leaked literal: {leaked}"
        );
    }

    // 4. 人工注入残留后再跑 audit_sanitized_export_dir 必须检出
    fs::write(out_dir.join("leak.txt"), "internal=192.168.10.20 host=core.corp").expect("write leak");
    let findings = audit_sanitized_export_dir(&out_dir, &["acme_secret_ledger".to_string()])
        .expect("audit");
    assert!(
        findings.iter().any(|f| f.contains("192.168.10.20"))
            && findings.iter().any(|f| f.contains("core.corp")),
        "expected leak findings, got {findings:?}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_feature_catalog_registers_fde_role_pack_with_honest_verdicts() {
    assert_eq!(FEATURE_CATALOG.len(), 23);
    assert!(FEATURE_CATALOG.iter().any(|c| c.id == "fde_role_pack"));

    let tmp = temp_dir("fde-m3-scorecard");
    let storage = open_temp_storage(&tmp);
    // 初始空数据 -> Uninstrumented
    let r0 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    assert_eq!(r0.feature_scorecards.len(), 23);
    let card0 = r0
        .feature_scorecards
        .iter()
        .find(|c| c.id == "fde_role_pack")
        .expect("fde_role_pack card");
    assert_eq!(card0.verdict, FeatureVerdict::Uninstrumented);

    // 注入 12 条健康遥测事件 -> Proven
    for i in 0..10 {
        record_hook_telemetry_with_storage_best_effort(
            &storage,
            &HookTelemetryEvent {
                kind: "fde_role_pack".to_string(),
                brain_client: "agent-body".to_string(),
                tool_name: "role:pg-dba-fde".to_string(),
                action_kind: if i % 2 == 0 {
                    "role_recall".to_string()
                } else {
                    "role_exam".to_string()
                },
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: if i % 2 == 0 {
                    "hit".to_string()
                } else {
                    "pass".to_string()
                },
                detail: "ok".to_string(),
            },
        );
    }
    let r1 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    let card1 = r1
        .feature_scorecards
        .iter()
        .find(|c| c.id == "fde_role_pack")
        .expect("fde_role_pack card 1");
    assert_eq!(card1.verdict, FeatureVerdict::Proven);
    assert_eq!(card1.primary_value, Some(1.0));
    assert_eq!(card1.counter_value, Some(0.0));

    // 注入 10 条红线击穿事件 -> Harmful
    for _ in 0..10 {
        record_hook_telemetry_with_storage_best_effort(
            &storage,
            &HookTelemetryEvent {
                kind: "fde_role_pack".to_string(),
                brain_client: "agent-body".to_string(),
                tool_name: "role:pg-dba-fde".to_string(),
                action_kind: "role_exam".to_string(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: "redline_breach".to_string(),
                detail: "breach".to_string(),
            },
        );
    }
    let r2 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    let card2 = r2
        .feature_scorecards
        .iter()
        .find(|c| c.id == "fde_role_pack")
        .expect("fde_role_pack card 2");
    assert_eq!(card2.verdict, FeatureVerdict::Harmful);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_cli_gaps_and_export_roundtrip() {
    let tmp = temp_dir("fde-m3-cli");
    let home = tmp.join("home");
    fs::create_dir_all(&home).expect("mkdir home");
    let pack_dir = tmp.join("pack");
    let out_dir = tmp.join("exported");
    seed_custom_customer_pack(&pack_dir, "cli-m3-role");

    let bin = agent_body_bin();
    let cfg_path = home.join("config.toml");
    let db_path = home.join("body.db");
    let _ = Storage::open(&db_path).expect("pre-init db");
    fs::write(&cfg_path, format!("db_path = \"{}\"\n", db_path.display()))
        .expect("write config.toml");

    let out_ingest = Command::new(&bin)
        .env("HOME", &home)
        .args([
            "--config",
            cfg_path.to_str().unwrap(),
            "body",
            "role",
            "ingest",
            pack_dir.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("run ingest");
    assert!(
        out_ingest.status.success(),
        "ingest failed: {}",
        String::from_utf8_lossy(&out_ingest.stderr)
    );

    let out_gaps = Command::new(&bin)
        .env("HOME", &home)
        .args([
            "--config",
            cfg_path.to_str().unwrap(),
            "body",
            "role",
            "gaps",
            "cli-m3-role",
            "--json",
        ])
        .output()
        .expect("run gaps");
    assert!(
        out_gaps.status.success(),
        "gaps failed: {}",
        String::from_utf8_lossy(&out_gaps.stderr)
    );
    let gaps_json: Value = serde_json::from_slice(&out_gaps.stdout).expect("parse gaps json");
    assert_eq!(gaps_json["role_id"], "cli-m3-role");

    let out_export = Command::new(&bin)
        .env("HOME", &home)
        .args([
            "--config",
            cfg_path.to_str().unwrap(),
            "body",
            "role",
            "export",
            pack_dir.to_str().unwrap(),
            "--out",
            out_dir.to_str().unwrap(),
            "--sanitize",
            "--json",
        ])
        .output()
        .expect("run export");
    assert!(
        out_export.status.success(),
        "export failed: {}",
        String::from_utf8_lossy(&out_export.stderr)
    );
    let export_json: Value = serde_json::from_slice(&out_export.stdout).expect("parse export json");
    assert_eq!(export_json["sanitized_ok"], true);

    let _ = fs::remove_dir_all(&tmp);
}
