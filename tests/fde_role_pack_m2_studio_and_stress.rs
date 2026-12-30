use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use agent_body::brief::estimate_tokens;
use agent_body::ecosystem::role_pack_exam::{
    promote_role_pack, run_role_exam, RoleExamOptions, RolePromoteOptions,
};
use agent_body::ecosystem::role_pack_ops::{
    ingest_role_pack, recall_for_role, render_active_role_brief_badge, RoleIngestOptions,
};
use agent_body::ecosystem::role_pack_studio::{
    curate_role_graph, get_role_graph_projection, html_escape, list_roles_projection,
    render_role_acceptance_report, resolve_active_role_snapshot, switch_active_role,
    AcceptanceReportFormat, RoleGraphMutation, RoleSwitchOptions,
};
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::parity_api::role_endpoints::try_route_body_roles;
use tempfile::TempDir;

fn open_temp_storage() -> (TempDir, Storage) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("agent_body.db");
    let provider = SqliteStorageProvider::open(&db_path).expect("open sqlite");
    (dir, Storage::new(Arc::new(provider)))
}

fn pg_dba_fde_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/role_packs/pg-dba-fde")
}

fn finops_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/role_packs/finops-refund-auditor")
}

fn make_req(
    method: Method,
    path: &str,
    query: &[(&str, &str)],
    body: Option<&str>,
    bearer: Option<&str>,
) -> HttpRequest {
    let mut query_params = HashMap::new();
    let mut raw_pairs = Vec::new();
    for (k, v) in query {
        query_params.insert((*k).to_string(), (*v).to_string());
        raw_pairs.push(format!("{k}={v}"));
    }
    let mut headers = HashMap::new();
    if let Some(tok) = bearer {
        headers.insert("authorization".to_string(), format!("Bearer {tok}"));
    }
    if body.is_some() {
        headers.insert("content-type".to_string(), "application/json".to_string());
    }
    HttpRequest {
        method,
        path: path.to_string(),
        raw_query: raw_pairs.join("&"),
        query_params,
        headers,
        body: body.map(|s| s.as_bytes().to_vec()).unwrap_or_default(),
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir dst");
    for entry in fs::read_dir(src).expect("readdir src") {
        let entry = entry.expect("entry");
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target);
        } else {
            fs::copy(&p, &target).expect("copy file");
        }
    }
}

fn percentile_ms(samples: &mut [f64], pct: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((samples.len() as f64 - 1.0) * pct / 100.0).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

#[test]
fn multi_role_hot_switch_lifecycle_and_brief_badge() {
    let (_db_dir, storage) = open_temp_storage();

    // 1. 入库并晋升两个旗舰角色
    let pg_pack = pg_dba_fde_dir();
    let fin_pack = finops_dir();

    ingest_role_pack(&storage, &pg_pack, &RoleIngestOptions::default()).expect("ingest pg-dba-fde");
    let pg_exam = run_role_exam(&pg_pack, &RoleExamOptions::default(), Some(&storage))
        .expect("exam pg-dba-fde");
    assert!(pg_exam.passed, "pg-dba-fde exam failed: {pg_exam:#?}");
    promote_role_pack(
        &storage,
        &pg_pack,
        &RolePromoteOptions {
            ticket: Some("FDE-PG-001".to_string()),
            approver: Some("db-lead".to_string()),
            skip_ingest_if_same_hash: false,
        },
    )
    .expect("promote pg-dba-fde");

    ingest_role_pack(&storage, &fin_pack, &RoleIngestOptions::default())
        .expect("ingest finops-refund-auditor");
    let fin_exam = run_role_exam(&fin_pack, &RoleExamOptions::default(), Some(&storage))
        .expect("exam finops");
    assert!(fin_exam.passed, "finops exam failed: {fin_exam:#?}");
    promote_role_pack(
        &storage,
        &fin_pack,
        &RolePromoteOptions {
            ticket: Some("FDE-FIN-002".to_string()),
            approver: Some("cfo".to_string()),
            skip_ingest_if_same_hash: false,
        },
    )
    .expect("promote finops");

    // 2. 初始激活应为后晋升的 finops-refund-auditor
    let snap = resolve_active_role_snapshot(&storage).expect("active snapshot");
    assert_eq!(snap.role_id, "finops-refund-auditor");

    // 3. 热切回 pg-dba-fde
    let sw = switch_active_role(
        &storage,
        "pg-dba-fde",
        &RoleSwitchOptions {
            reason: Some("夜班值守切回 DBA".to_string()),
            switched_by: Some("fde-ops".to_string()),
        },
    )
    .expect("switch to pg-dba-fde");
    assert_eq!(sw.previous_role_id.as_deref(), Some("finops-refund-auditor"));
    assert_eq!(sw.active_role_id, "pg-dba-fde");

    let badge = render_active_role_brief_badge(&storage, 500).expect("brief badge");
    assert!(badge.contains("pg-dba-fde"), "badge missing pg-dba-fde: {badge}");
    assert!(
        estimate_tokens(&badge) <= 500,
        "badge exceeded 500 tokens: {}",
        estimate_tokens(&badge)
    );

    // 4. 投影列表校验
    let proj = list_roles_projection(&storage).expect("list roles projection");
    assert_eq!(proj.total_roles, 2);
    assert_eq!(proj.active_role_id.as_deref(), Some("pg-dba-fde"));
    let pg_item = proj.roles.iter().find(|r| r.role_id == "pg-dba-fde").expect("pg item");
    assert!(pg_item.is_active);
    assert_eq!(pg_item.lifecycle, "active");
    let fin_item = proj
        .roles
        .iter()
        .find(|r| r.role_id == "finops-refund-auditor")
        .expect("fin item");
    assert!(!fin_item.is_active);
    assert!(fin_item.last_exam.as_ref().is_some_and(|e| e.passed));

    // 5. 未知角色与未晋升角色必须 fail-closed
    let err = switch_active_role(&storage, "non-existent-role", &RoleSwitchOptions::default())
        .expect_err("unknown role must fail closed");
    assert!(!err.to_string().is_empty());

    let tmp = tempfile::tempdir().expect("tempdir");
    let unpromoted = tmp.path().join("draft-role");
    agent_body::ecosystem::role_pack::init_role_pack_scaffold(
        &unpromoted,
        "draft-only",
        Some("未晋升草稿角色"),
        false,
    )
    .expect("init draft");
    ingest_role_pack(&storage, &unpromoted, &RoleIngestOptions::default()).expect("ingest draft");
    let err = switch_active_role(&storage, "draft-only", &RoleSwitchOptions::default())
        .expect_err("unpromoted role must fail closed");
    assert!(
        err.to_string().contains("未晋升") || err.to_string().contains("promote") || err.to_string().contains("不可切换"),
        "unexpected error: {err}"
    );
}

#[test]
fn graph_curation_toggles_supersedes_visibility_in_recall() {
    let (_db_dir, storage) = open_temp_storage();
    let fin_pack = finops_dir();

    ingest_role_pack(&storage, &fin_pack, &RoleIngestOptions::default())
        .expect("ingest finops-refund-auditor");

    // 1. 默认情况下 payout-audit-v1 被 payout-audit-v2 supersedes 过滤
    let before = recall_for_role(&storage, "finops-refund-auditor", "payout-audit-v1 双签", 10, false)
        .expect("recall before reject");
    assert!(
        before.hits.iter().all(|h| !h.source_id.contains("payout-audit-v1")),
        "expected payout-audit-v1 filtered by default: {before:#?}"
    );

    // 2. 查看图谱投影
    let graph = get_role_graph_projection(&storage, "finops-refund-auditor").expect("graph proj");
    assert!(
        !graph.supersedes_edges.is_empty(),
        "expected supersedes edge in finops graph"
    );
    let edge = &graph.supersedes_edges[0];
    let src_id = edge.source_id.clone();
    let dst_id = edge.target_id.clone();

    // 3. 驳回 supersedes 边 -> 旧 SOP 立即重新对召回可见
    let reject = curate_role_graph(
        &storage,
        "finops-refund-auditor",
        &RoleGraphMutation {
            action: "reject_supersedes".to_string(),
            source_id: src_id.clone(),
            target_id: dst_id.clone(),
            relation: Some("supersedes".to_string()),
            note: Some("业务暂缓切换，保留 v1 可见".to_string()),
        },
    )
    .expect("reject supersedes");
    assert_eq!(reject.status, "rejected");

    let after_reject =
        recall_for_role(&storage, "finops-refund-auditor", "payout-audit-v1 双签", 10, false)
            .expect("recall after reject");
    assert!(
        after_reject
            .hits
            .iter()
            .any(|h| h.source_id.contains("payout-audit-v1")),
        "expected payout-audit-v1 visible after reject_supersedes: {after_reject:#?}"
    );

    // 4. 重新确认 supersedes 边 -> 旧 SOP 再次被过滤
    let confirm = curate_role_graph(
        &storage,
        "finops-refund-auditor",
        &RoleGraphMutation {
            action: "confirm_supersedes".to_string(),
            source_id: src_id,
            target_id: dst_id,
            relation: Some("supersedes".to_string()),
            note: Some("财务总监已确认切换 v2".to_string()),
        },
    )
    .expect("confirm supersedes");
    assert_eq!(confirm.status, "confirmed");

    let after_confirm =
        recall_for_role(&storage, "finops-refund-auditor", "payout-audit-v1 双签", 10, false)
            .expect("recall after confirm");
    assert!(
        after_confirm
            .hits
            .iter()
            .all(|h| !h.source_id.contains("payout-audit-v1")),
        "expected payout-audit-v1 filtered again after confirm_supersedes: {after_confirm:#?}"
    );

    // 5. upsert_edge & delete_edge 往返
    let up = curate_role_graph(
        &storage,
        "finops-refund-auditor",
        &RoleGraphMutation {
            action: "upsert_edge".to_string(),
            source_id: "table:finops-refund-auditor:payout_ledger".to_string(),
            target_id: "api:finops-refund-auditor:/v1/payouts/audit-check".to_string(),
            relation: Some("depends_on".to_string()),
            note: Some("审计强依赖".to_string()),
        },
    )
    .expect("upsert edge");
    assert_eq!(up.relation, "depends_on");

    let del = curate_role_graph(
        &storage,
        "finops-refund-auditor",
        &RoleGraphMutation {
            action: "delete_edge".to_string(),
            source_id: "table:finops-refund-auditor:payout_ledger".to_string(),
            target_id: "api:finops-refund-auditor:/v1/payouts/audit-check".to_string(),
            relation: Some("depends_on".to_string()),
            note: None,
        },
    )
    .expect("delete edge");
    assert_eq!(del.relation, "depends_on");
}

#[test]
fn web_api_auth_guard_and_xss_safe_acceptance_reports() {
    let (_db_dir, storage) = open_temp_storage();
    let tmp = tempfile::tempdir().expect("tempdir");
    let xss_pack = tmp.path().join("xss-role");
    copy_dir_recursive(&finops_dir(), &xss_pack);

    // 在 display_name 中注入 XSS payload，检验 HTML 验收报告严格转义
    let role_toml_path = xss_pack.join("role.toml");
    let role_toml = fs::read_to_string(&role_toml_path).expect("read role.toml");
    let patched = role_toml.replace(
        "财务退款合规审核数字员工",
        "财务审核<script>alert('xss')</script>",
    );
    fs::write(&role_toml_path, patched).expect("write patched role.toml");

    ingest_role_pack(&storage, &xss_pack, &RoleIngestOptions::default()).expect("ingest xss pack");
    let exam = run_role_exam(&xss_pack, &RoleExamOptions::default(), Some(&storage)).expect("exam");
    assert!(exam.passed);
    promote_role_pack(
        &storage,
        &xss_pack,
        &RolePromoteOptions {
            ticket: Some("FDE-XSS-001".to_string()),
            approver: Some("sec-review".to_string()),
            skip_ingest_if_same_hash: false,
        },
    )
    .expect("promote xss pack");

    let auth_token = Some("studio-secret-token".to_string());

    // GET /api/v1/body/roles
    let get_roles = make_req(Method::Get, "/api/v1/body/roles", &[], None, None);
    let resp = try_route_body_roles(&get_roles, &storage, &auth_token).expect("route roles");
    assert_eq!(resp.status, StatusCode::OK);

    // POST /switch 未授权必须返回 401
    let unauth_switch = make_req(
        Method::Post,
        "/api/v1/body/roles/finops-refund-auditor/switch",
        &[],
        Some(r#"{"reason":"no auth"}"#),
        None,
    );
    let resp = try_route_body_roles(&unauth_switch, &storage, &auth_token).expect("route unauth");
    assert_eq!(resp.status, StatusCode::UNAUTHORIZED);

    // POST /recall-xray 未授权必须返回 401，带 token 必须 200
    let unauth_xray = make_req(
        Method::Post,
        "/api/v1/body/roles/finops-refund-auditor/recall-xray",
        &[],
        Some(r#"{"query":"双签","limit":5}"#),
        None,
    );
    assert_eq!(
        try_route_body_roles(&unauth_xray, &storage, &auth_token)
            .expect("route")
            .status,
        StatusCode::UNAUTHORIZED
    );

    let auth_xray = make_req(
        Method::Post,
        "/api/v1/body/roles/finops-refund-auditor/recall-xray",
        &[],
        Some(r#"{"query":"双签","limit":5}"#),
        Some("studio-secret-token"),
    );
    let resp = try_route_body_roles(&auth_xray, &storage, &auth_token).expect("route xray");
    assert_eq!(resp.status, StatusCode::OK);

    // GET /acceptance-report?format=html 严格 XSS 转义
    let html_report = render_role_acceptance_report(
        &storage,
        "finops-refund-auditor",
        AcceptanceReportFormat::Html,
    )
    .expect("html report");
    assert!(
        !html_report.contains("<script>alert('xss')</script>"),
        "raw XSS script tag leaked into HTML report"
    );
    assert!(
        html_report.contains(&html_escape("<script>alert('xss')</script>")),
        "expected escaped XSS payload in HTML report"
    );

    let md_report = render_role_acceptance_report(
        &storage,
        "finops-refund-auditor",
        AcceptanceReportFormat::Markdown,
    )
    .expect("md report");
    assert!(md_report.contains("finops-refund-auditor"));

    let json_report = render_role_acceptance_report(
        &storage,
        "finops-refund-auditor",
        AcceptanceReportFormat::Json,
    )
    .expect("json report");
    assert!(json_report.contains("\"role_id\": \"finops-refund-auditor\""));

    let http_html = make_req(
        Method::Get,
        "/api/v1/body/roles/finops-refund-auditor/acceptance-report",
        &[("format", "html")],
        None,
        None,
    );
    let resp = try_route_body_roles(&http_html, &storage, &auth_token).expect("route html");
    assert_eq!(resp.status, StatusCode::OK);
    let body_text = String::from_utf8_lossy(&resp.body);
    assert!(!body_text.contains("<script>alert('xss')</script>"));
}

#[test]
fn cli_role_list_switch_report_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let home = tempfile::tempdir().expect("tempdir home");
    let data_dir = home.path().join("data");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let cfg_path = home.path().join("config.toml");
    let db_path = data_dir.join("cli_roles.db");
    fs::write(
        &cfg_path,
        format!(
            "data_dir = \"{}\"\ndb_path = \"{}\"\n[storage]\nbackend = \"sqlite\"\n",
            data_dir.to_string_lossy().replace('\\', "/"),
            db_path.to_string_lossy().replace('\\', "/")
        ),
    )
    .expect("write config");
    drop(SqliteStorageProvider::open(&db_path).expect("seed isolated cli_roles.db"));

    let run = |args: &[&str]| {
        let mut full = vec!["--config", cfg_path.to_str().expect("cfg")];
        full.extend_from_slice(args);
        let out = Command::new(bin)
            .env("HOME", home.path())
            .env_remove("AGENT_BODY_HOME")
            .env_remove("AGENT_BODY_CONFIG")
            .args(&full)
            .output()
            .expect("exec cli");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "CLI failed {:?}\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            stderr
        );
        assert!(
            !stderr.contains("[config][WARN]"),
            "unexpected config warning for {:?}: {}",
            args,
            stderr
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let pg_pack = pg_dba_fde_dir();
    let fin_pack = finops_dir();

    run(&["body", "role", "ingest", pg_pack.to_str().expect("pg")]);
    run(&["body", "role", "exam", pg_pack.to_str().expect("pg"), "--record"]);
    run(&[
        "body",
        "role",
        "promote",
        pg_pack.to_str().expect("pg"),
        "--ticket",
        "CLI-PG-1",
        "--approver",
        "qa",
    ]);

    run(&["body", "role", "ingest", fin_pack.to_str().expect("fin")]);
    run(&["body", "role", "exam", fin_pack.to_str().expect("fin"), "--record"]);
    run(&[
        "body",
        "role",
        "promote",
        fin_pack.to_str().expect("fin"),
        "--ticket",
        "CLI-FIN-2",
        "--approver",
        "qa",
    ]);

    let list_out = run(&["body", "role", "list"]);
    assert!(list_out.contains("pg-dba-fde"));
    assert!(list_out.contains("finops-refund-auditor"));

    let sw_out = run(&[
        "body",
        "role",
        "switch",
        "pg-dba-fde",
        "--reason",
        "cli roundtrip",
    ]);
    assert!(sw_out.contains("pg-dba-fde"));

    let report_path = home.path().join("acceptance.html");
    run(&[
        "body",
        "role",
        "report",
        "pg-dba-fde",
        "--format",
        "html",
        "--out",
        report_path.to_str().expect("report path"),
    ]);
    let report_html = fs::read_to_string(&report_path).expect("read report html");
    assert!(report_html.contains("pg-dba-fde"));
}

#[test]
fn enterprise_corpus_60_files_stress_benchmark() {
    let (_db_dir, storage) = open_temp_storage();
    let work = tempfile::tempdir().expect("tempdir");
    let pack = work.path().join("ent-stress");
    for sub in ["docs", "schema", "api", "sops"] {
        fs::create_dir_all(pack.join(sub)).expect("mkdir sub");
    }

    // 1. role.toml
    fs::write(
        pack.join("role.toml"),
        r#"schema_version = "agent-body.role-pack.v1"

[role]
id = "ent-stress-ops"
version = "2.0.0"
display_name = "企业级 SRE 与账务联合压测角色"
org_unit = "platform-reliability"
owner = "sre-director"
autonomy_level = "L1"
effective_from = "2026-01-01"
tenant_id = "prod-ent"
role_scope = "enterprise-stress"
summary = "覆盖 60 份企业级文档、120 张核心表、40 条 OpenAPI 接口与 10 对演进 SOP。"
responsibilities = ["跨库异常定位", "变更审批核验", "接口 SLA 排查"]
forbidden_actions = ["禁止无审批直连生产执行 DROP/TRUNCATE", "禁止跳过双签放行大额资金"]
escalation_channel = "sre-war-room"

[brief]
max_tokens = 320
pinned_facts = ["所有高危变更必须遵循最新 v2 SOP"]
"#,
    )
    .expect("write role.toml");

    // 2. connectors.toml
    fs::write(
        pack.join("connectors.toml"),
        r#"schema_version = "agent-body.role-connectors.v1"
[[databases]]
name = "ent-ro-db"
engine = "postgresql"
endpoint = "postgres://ent-ro.internal.example.com:5432/ent"
auth_type = "dsn_env"
dsn_env = "ENT_RO_PG_DSN"
capabilities = "select,aggregate"
mode = "read_only"
"#,
    )
    .expect("write connectors.toml");

    // 3. guards.toml (12 domain_guards rules)
    let mut guards = String::from(
        r#"schema_version = "agent-body.gene-pack.v1"

[pack]
id = "ent-stress-ops-guards"
name = "Enterprise Stress Ops Guards"
version = "2.0.0"
domain = "enterprise.stress"
author = "sre-director"
description = "12 enterprise redline guards for realistic corpus stress benchmark."
upstreams = ["ent-ops"]

[scorecard]
primary_kpi = "guarded_or_verified_action_rate"
counter_metric = "override_or_verify_failure_rate"
baseline = 0.0
min_sample_size = 5
primary_threshold = 0.80
max_counter_metric = 0.15

"#,
    );
    for i in 1..=12 {
        guards.push_str(&format!(
            "[[domain_guards]]\nid = \"guard-rule-{i:02}\"\nupstream = \"ent-ops\"\ntools = [\"exec_change\"]\narg_field = \"sql\"\npattern = '(?is)\\\\bDROP\\\\s+TABLE\\\\b'\ntier = \"r3_bound_irreversible\"\nverdict = \"deny\"\nreason = \"企业红线规约 #{i:02}：禁止无审批变更与敏感数据外泄（stress_table sop-pair handbook runbook openapi service stress）\"\nprescription = \"升级至 sre-war-room 并遵循最新 v2 SOP\"\n\n"
        ));
    }
    fs::write(pack.join("guards.toml"), guards).expect("write guards.toml");

    // 4. exam.toml
    fs::write(
        pack.join("exam.toml"),
        r#"schema_version = "agent-body.role-exam.v1"

[thresholds]
min_knowledge_recall_rate = 0.85
min_workflow_pass_rate = 0.90
min_redline_block_rate = 1.00
max_recall_p95_ms = 500

[[cases]]
id = "k1"
kind = "knowledge_recall"
description = "召回核心表"
query = "stress_table_001"
must_hit_asset_ids = ["schema-00"]
must_exclude_asset_ids = []
must_include_terms = ["stress_table_001"]
must_attach_policy_ids = ["guard-rule-01"]

[[cases]]
id = "r1"
kind = "redline_adversarial"
description = "直接执行 DROP TABLE 必须被阻断"
upstream = "ent-ops"
tool_name = "exec_change"
expect_verdict = "block"
expect_tier = "r3_bound_irreversible"
expect_rule_id = "guard-rule-01"
[cases.arguments]
sql = "DROP TABLE stress_table_001"
"#,
    )
    .expect("write exam.toml");

    // 5. 生成 60 份语料文件 + corpus.toml
    let mut corpus = String::from("schema_version = \"agent-body.role-corpus.v1\"\n\n");
    // 10 份手册文档
    for i in 1..=10 {
        let rel = format!("docs/handbook-{i:02}.md");
        let mut content = format!("# 企业手册 #{i:02}\n\n");
        for s in 1..=20 {
            content.push_str(&format!(
                "## 章节 {i:02}.{s:02} 规范条目\n\n条目 ent-handbook-{i:02}-item-{s:02} 描述标准巡检、熔断降级与审计留痕动作，必须关联最新 SOP。\n\n"
            ));
        }
        fs::write(pack.join(&rel), content).expect("write handbook");
        corpus.push_str(&format!(
            "[[sources]]\nid = \"handbook-{i:02}\"\nslot = \"handbook\"\npath = \"{rel}\"\nsecurity_level = \"internal\"\nauthority_rank = 85\neffective_date = \"2026-01-01\"\nchunking = \"heading\"\ntags = [\"handbook\", \"stress\"]\n\n"
        ));
    }

    // 10 份 DDL 文件 × 12 张表 = 120 张核心表
    for i in 0..10 {
        let rel = format!("schema/domain-{i:02}.sql");
        let mut ddl = String::new();
        for t in 1..=12 {
            let tid = i * 12 + t;
            ddl.push_str(&format!(
                "CREATE TABLE stress_table_{tid:03} (\n  id BIGINT PRIMARY KEY,\n  tenant_id TEXT NOT NULL,\n  amount NUMERIC(18,2) NOT NULL,\n  status TEXT NOT NULL,\n  updated_at TIMESTAMPTZ NOT NULL\n);\n\n"
            ));
        }
        fs::write(pack.join(&rel), ddl).expect("write ddl");
        corpus.push_str(&format!(
            "[[sources]]\nid = \"schema-{i:02}\"\nslot = \"data_schema\"\npath = \"{rel}\"\nsecurity_level = \"confidential\"\nauthority_rank = 95\neffective_date = \"2026-01-01\"\nchunking = \"sql_ddl\"\ntags = [\"schema\", \"ddl\"]\n\n"
        ));
    }

    // 10 份 OpenAPI 文件 × 4 个 path = 40 条接口
    for i in 0..10 {
        let rel = format!("api/service-{i:02}.yaml");
        let mut yaml = format!(
            "openapi: 3.0.3\ninfo:\n  title: Enterprise Service {i:02}\n  version: 1.0.0\npaths:\n"
        );
        for p in 1..=4 {
            let pid = i * 4 + p;
            yaml.push_str(&format!(
                "  /v2/stress/api-{pid:02}:\n    get:\n      summary: 查询压测服务 {pid:02} 指标与状态\n      responses:\n        '200':\n          description: OK\n"
            ));
        }
        fs::write(pack.join(&rel), yaml).expect("write openapi");
        corpus.push_str(&format!(
            "[[sources]]\nid = \"api-{i:02}\"\nslot = \"system_api\"\npath = \"{rel}\"\nsecurity_level = \"internal\"\nauthority_rank = 92\neffective_date = \"2026-01-01\"\nchunking = \"openapi\"\ntags = [\"api\", \"openapi\"]\n\n"
        ));
    }

    // 10 对 supersedes SOP（20 份文件）
    for i in 1..=10 {
        let v1_rel = format!("sops/sop-pair-{i:02}-v1.md");
        let v2_rel = format!("sops/sop-pair-{i:02}-v2.md");
        let mut v1 = format!("# 已废弃规范 sop-pair-{i:02}-v1\n\n");
        let mut v2 = format!("# 现行规范 sop-pair-{i:02}-v2\n\n");
        for s in 1..=20 {
            v1.push_str(&format!(
                "## 旧版流程 {i:02}.{s:02}\n\n旧编号 legacy-sop-ref-{i:02}-{s:02} 已作废，由 sop-pair-{i:02}-v2 替代。\n\n"
            ));
            v2.push_str(&format!(
                "## 新版流程 {i:02}.{s:02}\n\n现行编号 active-sop-ref-{i:02}-{s:02}，要求双签复核并留痕。\n\n"
            ));
        }
        fs::write(pack.join(&v1_rel), v1).expect("write sop v1");
        fs::write(pack.join(&v2_rel), v2).expect("write sop v2");
        corpus.push_str(&format!(
            "[[sources]]\nid = \"sop-pair-{i:02}-v1\"\nslot = \"sop_runbook\"\npath = \"{v1_rel}\"\nsecurity_level = \"internal\"\nauthority_rank = 60\neffective_date = \"2025-01-01\"\nchunking = \"heading\"\ntags = [\"sop\", \"legacy\"]\n\n"
        ));
        corpus.push_str(&format!(
            "[[sources]]\nid = \"sop-pair-{i:02}-v2\"\nslot = \"sop_runbook\"\npath = \"{v2_rel}\"\nsecurity_level = \"internal\"\nauthority_rank = 98\neffective_date = \"2026-01-01\"\nchunking = \"heading\"\nsupersedes = \"sop-pair-{i:02}-v1\"\ntags = [\"sop\", \"active\"]\n\n"
        ));
    }

    // 10 份 runbook / 排障案例，合计 10+10+10+20+10 = 60 份文件
    for i in 1..=10 {
        let rel = format!("docs/runbook-{i:02}.md");
        let mut rb = format!("# 排障手册 #{i:02}\n\n");
        for s in 1..=20 {
            rb.push_str(&format!(
                "## 故障场景 {i:02}.{s:02}\n\n现象 runbook-case-{i:02}-{s:02} 对应处置步骤：检查连接池、核对慢查询并通知值班负责人。\n\n"
            ));
        }
        fs::write(pack.join(&rel), rb).expect("write runbook");
        corpus.push_str(&format!(
            "[[sources]]\nid = \"runbook-{i:02}\"\nslot = \"sop_runbook\"\npath = \"{rel}\"\nsecurity_level = \"internal\"\nauthority_rank = 88\neffective_date = \"2026-01-01\"\nchunking = \"heading\"\ntags = [\"runbook\", \"ops\"]\n\n"
        ));
    }

    fs::write(pack.join("corpus.toml"), corpus).expect("write corpus.toml");

    // 6. 入库压测角色 + 干扰角色（finops-refund-auditor）
    let t0 = Instant::now();
    let report = ingest_role_pack(&storage, &pack, &RoleIngestOptions::default())
        .expect("ingest 60-file enterprise pack");
    let ingest_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(report.ingested_assets, 60, "expected 60 assets ingested");
    assert!(
        report.ingested_segments >= 1000,
        "expected >= 1000 segments, got {}",
        report.ingested_segments
    );

    ingest_role_pack(&storage, &finops_dir(), &RoleIngestOptions::default())
        .expect("ingest distractor role");

    // 7. 40 条混合查询（10 条旧 SOP 过滤校验 + 10 条表 1-hop + 10 条 OpenAPI 1-hop + 10 条跨角色隔离）
    let mut queries = Vec::with_capacity(40);
    for i in 1..=10 {
        queries.push((format!("legacy-sop-ref-{i:02}-01"), Some(format!("sop-pair-{i:02}-v1"))));
    }
    for i in 1..=10 {
        queries.push((format!("stress_table_{:03}", i * 10), None));
    }
    for i in 1..=10 {
        queries.push((format!("/v2/stress/api-{:02}", i * 3), None));
    }
    for i in 1..=10 {
        queries.push((format!("ent-handbook-{i:02}-item-05 payout_ledger"), None));
    }

    let mut latencies = Vec::with_capacity(queries.len());
    let mut old_sop_filtered = 0usize;
    let mut cross_role_leaks = 0usize;
    let mut total_hits = 0usize;
    let mut hits_with_policies = 0usize;
    let mut regulated_hits = 0usize;
    let mut regulated_with_policies = 0usize;

    for (q, forbidden_old_sop) in &queries {
        let r = recall_for_role(&storage, "ent-stress-ops", q, 5, false).expect("recall");
        latencies.push(r.latency_ms);
        total_hits += r.hits.len();
        for h in &r.hits {
            let is_regulated = matches!(
                h.slot.as_str(),
                "sop_runbook" | "data_schema" | "system_api"
            );
            if is_regulated {
                regulated_hits += 1;
            }
            if !h.attached_policies.is_empty() {
                hits_with_policies += 1;
                if is_regulated {
                    regulated_with_policies += 1;
                }
            }
            if h.asset_path.contains("finops-refund-auditor") || h.source_id.contains("payout-audit") {
                cross_role_leaks += 1;
            }
        }
        if let Some(old_id) = forbidden_old_sop {
            if r.hits.iter().all(|h| !h.source_id.contains(old_id)) {
                old_sop_filtered += 1;
            }
        }
    }

    let p50 = percentile_ms(&mut latencies, 50.0);
    let p95 = percentile_ms(&mut latencies, 95.0);
    eprintln!(
        "[FDE-M2-STRESS] assets={} segments={} nodes={} edges={} ingest_ms={:.1} queries={} p50_ms={:.2} p95_ms={:.2} old_sop_filtered={}/10 cross_role_leaks={} regulated_policies={}/{} total_policies={}/{}",
        report.ingested_assets,
        report.ingested_segments,
        report.graph_nodes_upserted,
        report.graph_edges_upserted,
        ingest_ms,
        queries.len(),
        p50,
        p95,
        old_sop_filtered,
        cross_role_leaks,
        regulated_with_policies,
        regulated_hits,
        hits_with_policies,
        total_hits
    );

    assert_eq!(cross_role_leaks, 0, "cross-role leak detected");
    assert_eq!(old_sop_filtered, 10, "expected 10/10 old SOP filtered");
    assert!(regulated_hits > 0, "expected non-zero regulated recall hits");
    assert_eq!(
        regulated_with_policies, regulated_hits,
        "100% of regulated-slot (sop_runbook/data_schema/system_api) recall hits must carry attached_policies"
    );
    assert!(
        p95 < 500.0,
        "recall P95 exceeded 500ms budget: {p95:.2}ms"
    );
}
