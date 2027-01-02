use std::fs;
use std::path::PathBuf;
use std::process::Command;

use agent_body::ecosystem::role_pack::{init_role_pack_scaffold, RolePackBundle};
use agent_body::ecosystem::role_pack_m3::{
    aggregate_role_gaps, audit_sanitized_export_dir, export_sanitized_role_pack,
    load_alias_map_file, record_fde_gap_signal, RoleExportOptions,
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
            ..Default::default()
        },
    );
    assert!(err_no_flag.is_err());

    // 2. 重叠目录必须阻断（含尚不存在的嵌套子目录及 Unix 符号链接别名路径，复现 macOS /var -> /private/var）
    let err_overlap = export_sanitized_role_pack(
        &src_dir,
        &src_dir.join("nested"),
        &RoleExportOptions {
            sanitize: true,
            force: true,
            ..Default::default()
        },
    );
    assert!(err_overlap.is_err());

    #[cfg(unix)]
    {
        let symlink_root = tmp.join("symlink-alias");
        std::os::unix::fs::symlink(&tmp, &symlink_root).expect("create symlink alias");
        let symlink_src = symlink_root.join("customer-pack");
        assert!(export_sanitized_role_pack(
            &symlink_src,
            &symlink_src.join("nested").join("deep"),
            &RoleExportOptions {
                sanitize: true,
                force: true,
                ..Default::default()
            },
        )
        .is_err());
        assert!(export_sanitized_role_pack(
            &src_dir,
            &symlink_src.join("a").join("..").join("nested"),
            &RoleExportOptions {
                sanitize: true,
                force: true,
                ..Default::default()
            },
        )
        .is_err());
    }

    // 3. 合法去敏导出
    let rep = export_sanitized_role_pack(
        &src_dir,
        &out_dir,
        &RoleExportOptions {
            sanitize: true,
            force: false,
            ..Default::default()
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
    assert_eq!(FEATURE_CATALOG.len(), 27);
    assert!(FEATURE_CATALOG.iter().any(|c| c.id == "fde_role_pack"));

    let tmp = temp_dir("fde-m3-scorecard");
    let storage = open_temp_storage(&tmp);
    // 初始空数据 -> Uninstrumented
    let r0 = ProductEvolutionEngine::evaluate(&storage, "7d", 10);
    assert_eq!(r0.feature_scorecards.len(), 27);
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

#[test]
fn m3_export_sanitized_succeeds_on_flagship_example_packs_and_remains_loadable() {
    let tmp = temp_dir("fde-m3-flagship-export");
    let packs = [
        (
            "pg-dba-fde",
            &["orders", "refund_ledger", "prod-billing", "dba-oncall"][..],
        ),
        (
            "finops-refund-auditor",
            &[
                "payout_ledger",
                "bank_settlement_log",
                "prod-finops",
                "finops-approval-desk",
            ][..],
        ),
    ];

    for (pack_name, forbidden) in packs {
        let src_dir = PathBuf::from("examples/role_packs").join(pack_name);
        let out_dir = tmp.join(format!("exported-{pack_name}"));
        let rep = export_sanitized_role_pack(
            &src_dir,
            &out_dir,
            &RoleExportOptions {
                sanitize: true,
                force: false,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("sanitized export failed for {pack_name}: {e}"));
        assert!(rep.sanitized_ok);
        assert!(rep.audit_findings.is_empty());
        assert!(rep.redacted_table_names >= 2);

        RolePackBundle::load_from_dir(&out_dir)
            .unwrap_or_else(|e| panic!("exported pack {pack_name} not loadable: {e}"));

        let exam_out = fs::read_to_string(out_dir.join("exam.toml")).expect("read exam.toml");
        let corpus_out =
            fs::read_to_string(out_dir.join("corpus.toml")).expect("read corpus.toml");
        for lit in forbidden {
            assert!(
                !exam_out.contains(lit),
                "{pack_name} exported exam.toml leaked '{lit}'"
            );
            assert!(
                !corpus_out.contains(lit),
                "{pack_name} exported corpus.toml leaked '{lit}'"
            );
        }

        if pack_name == "finops-refund-auditor" {
            assert!(
                out_dir.join("schema/primary_entity.sql").is_file(),
                "expected sanitized DDL placeholder schema/primary_entity.sql"
            );
        }
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_export_sanitized_alias_map_supports_toml_json_and_fails_closed_on_invalid_rules() {
    let tmp = temp_dir("fde-m3-alias-map");

    // 1. TOML [aliases] -> pg-dba-fde
    let toml_map_path = tmp.join("pg_aliases.toml");
    fs::write(
        &toml_map_path,
        r#"[aliases]
billing = "<DOMAIN_NAME>"
refund_ledger = "<LEDGER_TABLE>"
"退款" = "<ACTION_TYPE>"
"#,
    )
    .expect("write toml alias map");
    let toml_map = load_alias_map_file(&toml_map_path).expect("load toml alias map");
    assert_eq!(toml_map.len(), 3);

    let pg_out = tmp.join("exported-pg-alias");
    let pg_rep = export_sanitized_role_pack(
        &PathBuf::from("examples/role_packs/pg-dba-fde"),
        &pg_out,
        &RoleExportOptions {
            sanitize: true,
            force: false,
            alias_map: toml_map,
        },
    )
    .expect("export pg-dba-fde with toml alias map");
    assert!(pg_rep.sanitized_ok);
    assert_eq!(pg_rep.applied_alias_rules, 3);
    assert!(pg_rep.audit_findings.is_empty());
    RolePackBundle::load_from_dir(&pg_out).expect("pg exported pack loadable");
    assert!(pg_out.join("docs/domain_name_domain.md").is_file());
    assert!(pg_out.join("schema/domain_name_core.sql").is_file());

    let pg_role = fs::read_to_string(pg_out.join("role.toml")).expect("read pg role.toml");
    assert!(pg_role.contains("<DOMAIN_NAME>"));
    assert!(pg_role.contains("<LEDGER_TABLE>"));
    assert!(pg_role.contains("<ACTION_TYPE>"));
    for leaked in ["billing", "refund_ledger", "退款"] {
        for rel in ["role.toml", "corpus.toml", "connectors.toml", "guards.toml", "exam.toml"] {
            let txt = fs::read_to_string(pg_out.join(rel)).expect("read exported manifest");
            assert!(!txt.contains(leaked), "{rel} leaked alias key '{leaked}'");
        }
    }

    // 2. JSON flat object -> finops-refund-auditor
    let json_map_path = tmp.join("finops_aliases.json");
    fs::write(
        &json_map_path,
        r#"{"payout": "<DISBURSEMENT>", "财务总监": "<APPROVER_ROLE>"}"#,
    )
    .expect("write json alias map");
    let json_map = load_alias_map_file(&json_map_path).expect("load json alias map");
    assert_eq!(json_map.len(), 2);

    let fin_out = tmp.join("exported-finops-alias");
    let fin_rep = export_sanitized_role_pack(
        &PathBuf::from("examples/role_packs/finops-refund-auditor"),
        &fin_out,
        &RoleExportOptions {
            sanitize: true,
            force: false,
            alias_map: json_map,
        },
    )
    .expect("export finops with json alias map");
    assert!(fin_rep.sanitized_ok);
    assert_eq!(fin_rep.applied_alias_rules, 2);
    RolePackBundle::load_from_dir(&fin_out).expect("finops exported pack loadable");
    let fin_role = fs::read_to_string(fin_out.join("role.toml")).expect("read finops role.toml");
    assert!(fin_role.contains("<DISBURSEMENT>"));
    assert!(fin_role.contains("<APPROVER_ROLE>"));
    for leaked in ["payout", "财务总监"] {
        for rel in ["role.toml", "corpus.toml", "connectors.toml", "guards.toml", "exam.toml"] {
            let txt = fs::read_to_string(fin_out.join(rel)).expect("read exported manifest");
            assert!(!txt.contains(leaked), "{rel} leaked alias key '{leaked}'");
        }
    }

    // 3. Fail-Closed 拒收非法规则：1 字符键、目标含源键、目标含私有 IP / 邮箱
    let bad_cases = [
        ("short_key.toml", "a = \"<X>\""),
        ("self_ref.toml", "orders = \"tpl_orders\""),
        ("ip_leak.toml", "billing = \"10.0.0.1\""),
        ("email_leak.toml", "billing = \"a@corp.internal\""),
    ];
    for (name, body) in bad_cases {
        let p = tmp.join(name);
        fs::write(&p, body).expect("write bad alias map");
        assert!(
            load_alias_map_file(&p).is_err(),
            "expected invalid alias map '{name}' to fail closed"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn m3_cli_export_with_alias_map_and_ingest_roundtrip() {
    let tmp = temp_dir("fde-m3-cli-alias");
    let home = tmp.join("home");
    fs::create_dir_all(&home).expect("mkdir home");
    let cfg_path = home.join("config.toml");
    let db_path = home.join("body.db");
    let _storage = open_temp_storage(&home);
    fs::write(
        &cfg_path,
        format!(
            "data_dir = \"{}\"\ndb_path = \"{}\"\n",
            home.display(),
            db_path.display()
        ),
    )
    .expect("write config");
    let alias_file = tmp.join("aliases.toml");
    fs::write(
        &alias_file,
        "billing = \"<DOMAIN_NAME>\"\nrefund_ledger = \"<LEDGER_TABLE>\"\n\"退款\" = \"<ACTION_TYPE>\"\n",
    )
    .expect("write aliases");
    let out_dir = tmp.join("exported-cli-alias");
    let bin = agent_body_bin();

    let out_export = Command::new(&bin)
        .env("HOME", &home)
        .args([
            "--config",
            cfg_path.to_str().unwrap(),
            "body",
            "role",
            "export",
            "examples/role_packs/pg-dba-fde",
            "--out",
            out_dir.to_str().unwrap(),
            "--sanitize",
            "--alias-map",
            alias_file.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("run cli export with alias-map");
    assert!(
        out_export.status.success(),
        "cli export failed: {}",
        String::from_utf8_lossy(&out_export.stderr)
    );
    let export_json: Value = serde_json::from_slice(&out_export.stdout).expect("parse export json");
    assert_eq!(export_json["sanitized_ok"], true);
    assert_eq!(export_json["applied_alias_rules"], 3);

    let out_ingest = Command::new(&bin)
        .env("HOME", &home)
        .args([
            "--config",
            cfg_path.to_str().unwrap(),
            "body",
            "role",
            "ingest",
            out_dir.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("run cli ingest on alias-exported pack");
    assert!(
        out_ingest.status.success(),
        "cli ingest failed: {}",
        String::from_utf8_lossy(&out_ingest.stderr)
    );
    let ingest_json: Value = serde_json::from_slice(&out_ingest.stdout).expect("parse ingest json");
    assert_eq!(ingest_json["ingested_assets"], 7);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn r3_export_sanitized_is_atomic_on_secret_leak_no_output_residue() {
    let tmp = temp_dir("fde-r3-atomic-export");
    let pack_dir = tmp.join("pack-leak");
    let out_dir = tmp.join("exported-atomic");
    seed_custom_customer_pack(&pack_dir, "atomic-leak-role");

    // Inject a raw secret into guards.toml `pattern` (kept verbatim by Step 4)
    // so Step 6 fail-closed self-audit (`has_secret_leak`) rejects the export.
    let guards_toml_path = pack_dir.join("guards.toml");
    let mut guards_raw = fs::read_to_string(&guards_toml_path).expect("read guards.toml");
    guards_raw.push_str(
        r#"
[[domain_guards]]
id = "deny_leaked_key"
upstream = "postgres"
tools = ["execute_sql"]
arg_field = "sql"
pattern = "sk-1234567890abcdefghijklmnop"
tier = "r3_bound_irreversible"
verdict = "deny"
reason = "test atomic export rejection"
prescription = "never embed raw secrets"
"#,
    );
    fs::write(&guards_toml_path, guards_raw).expect("write leaked guards.toml");

    let res = export_sanitized_role_pack(
        &pack_dir,
        &out_dir,
        &RoleExportOptions {
            sanitize: true,
            force: false,
            alias_map: Default::default(),
        },
    );
    assert!(res.is_err(), "expected export with raw secret to fail");
    assert!(
        !out_dir.exists(),
        "out_dir MUST NOT exist after failed atomic export: {}",
        out_dir.display()
    );

    // Ensure no sibling .staging-* residue remains
    let staging_leftovers: Vec<_> = fs::read_dir(&tmp)
        .expect("read tmp")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.contains(".staging-"))
        .collect();
    assert!(
        staging_leftovers.is_empty(),
        "staging dir leftovers found: {staging_leftovers:?}"
    );

    let _ = fs::remove_dir_all(&tmp);
}
