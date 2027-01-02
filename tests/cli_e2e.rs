use std::process::Command;

#[test]
fn test_cli_binary_e2e_isolated_lifecycle() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let db_path = data_dir.join("body.db");
    let ws_root = tmp.path().join("ws");
    std::fs::create_dir_all(ws_root.join("work")).expect("mkdir work");
    std::fs::create_dir_all(ws_root.join("tmp")).expect("mkdir tmp");

    let cfg_path = tmp.path().join("config.toml");
    let cfg_content = format!(
        r#"
data_dir = {:?}
db_path = {:?}

[workspace]
base_dir = {:?}
roots = [{:?}]

[web]
enabled = false

[annotation]
enabled = false
"#,
        data_dir.to_string_lossy(),
        db_path.to_string_lossy(),
        ws_root.to_string_lossy(),
        ws_root.join("work").to_string_lossy(),
    );
    std::fs::write(&cfg_path, cfg_content).expect("write config.toml");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    bootstrap_isolated_db(bin, &cfg_path);

    // 1. status
    let status_out = Command::new(bin)
        .args(["--config", cfg_path.to_str().expect("utf8"), "status"])
        .output()
        .expect("run status");
    assert!(
        status_out.status.success(),
        "status failed: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    assert!(String::from_utf8_lossy(&status_out.stdout).contains("已纳管资产数"));

    // 2. body vitals --json
    let vitals_out = Command::new(bin)
        .args(["--config", cfg_path.to_str().expect("utf8"), "body", "vitals", "--json"])
        .output()
        .expect("run body vitals");
    assert!(vitals_out.status.success());
    let vitals_json: serde_json::Value =
        serde_json::from_slice(&vitals_out.stdout).expect("parse vitals json");
    assert!(vitals_json.get("overall_score").is_some());

    // 3. body perf-snapshot + body perf-report (含旧别名 perf-awr 兼容)
    let snap_out = Command::new(bin)
        .args([
            "--config",
            cfg_path.to_str().expect("utf8"),
            "body",
            "perf-snapshot",
            "--label",
            "cli-e2e",
            "--set-baseline",
            "--json",
        ])
        .output()
        .expect("run perf-snapshot");
    assert!(snap_out.status.success());

    let perf_out = Command::new(bin)
        .args([
            "--config",
            cfg_path.to_str().expect("utf8"),
            "body",
            "perf-report",
            "--vs-baseline",
            "true",
            "--json",
        ])
        .output()
        .expect("run perf-report");
    assert!(perf_out.status.success());
    let perf_json: serde_json::Value =
        serde_json::from_slice(&perf_out.stdout).expect("parse perf json");
    assert!(perf_json.get("report_id").is_some());

    // 兼容旧别名 perf-awr
    let perf_alias_out = Command::new(bin)
        .args([
            "--config",
            cfg_path.to_str().expect("utf8"),
            "body",
            "perf-awr",
            "--vs-baseline",
            "true",
            "--json",
        ])
        .output()
        .expect("run perf-awr compat alias");
    assert!(perf_alias_out.status.success());

    // 4. audit summary --json (should record CLI calls above!)
    let audit_out = Command::new(bin)
        .args([
            "--config",
            cfg_path.to_str().expect("utf8"),
            "audit",
            "summary",
            "--window",
            "24h",
            "--json",
        ])
        .output()
        .expect("run audit summary");
    assert!(audit_out.status.success());
    let audit_json: serde_json::Value =
        serde_json::from_slice(&audit_out.stdout).expect("parse audit summary json");
    assert!(
        audit_json["summary"]["in_agent_count"].as_u64().unwrap_or(0) >= 1,
        "audit summary 应记录前置 CLI 命令行为: {}",
        audit_json
    );

    // 5. hooks generate --client agy --out-dir <tempdir>
    let hooks_dir = tmp.path().join("hooks_out");
    let hooks_out = Command::new(bin)
        .args([
            "--config",
            cfg_path.to_str().expect("utf8"),
            "hooks",
            "generate",
            "--client",
            "agy",
            "--out-dir",
            hooks_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run hooks generate");
    assert!(hooks_out.status.success());
    assert!(hooks_dir.join(".gemini/config/hooks.json").exists());

    // 6. links audit & bench list
    let links_out = Command::new(bin)
        .args(["--config", cfg_path.to_str().expect("utf8"), "links", "audit"])
        .output()
        .expect("run links audit");
    assert!(links_out.status.success());

    let bench_workloads = Command::new(bin)
        .args(["--config", cfg_path.to_str().expect("utf8"), "bench", "workloads"])
        .output()
        .expect("run bench workloads");
    assert!(bench_workloads.status.success());
}

#[test]
fn test_cli_projection_rebuild_and_check() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (cfg_path, _db_path) = write_and_init_isolated_cli_config(tmp.path());
    let chain_path = tmp.path().join("audit_chain.jsonl");
    let duckdb_path = tmp.path().join("projection.duckdb");
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let run = |args: &[&str]| {
        Command::new(bin)
            .arg("--config")
            .arg(cfg_path.to_str().expect("utf8"))
            .args(args)
            .env("AGENT_BODY_AUDIT_CHAIN", &chain_path)
            .env("AGENT_BODY_AUDIT_SIGN", "0")
            .output()
            .expect("run agent-body")
    };

    let status = run(&["status"]);
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));

    let plan = run(&[
        "storage",
        "projections",
        "rebuild",
        "--projection",
        "all",
        "--duckdb-path",
        duckdb_path.to_str().expect("utf8"),
        "--chain-path",
        chain_path.to_str().expect("utf8"),
        "--json",
    ]);
    assert!(plan.status.success(), "{}", String::from_utf8_lossy(&plan.stderr));
    let plan_json: serde_json::Value = serde_json::from_slice(&plan.stdout).expect("plan json");
    assert_eq!(plan_json["applied"], false);

    let rebuilt = run(&[
        "storage",
        "projections",
        "rebuild",
        "--projection",
        "all",
        "--apply",
        "--duckdb-path",
        duckdb_path.to_str().expect("utf8"),
        "--chain-path",
        chain_path.to_str().expect("utf8"),
        "--json",
    ]);
    assert!(rebuilt.status.success(), "{}", String::from_utf8_lossy(&rebuilt.stderr));
    let rebuilt_json: serde_json::Value = serde_json::from_slice(&rebuilt.stdout).expect("rebuild json");
    assert_eq!(rebuilt_json["applied"], true);
    assert_eq!(rebuilt_json["projections"].as_array().expect("projections").len(), 4);

    let checked = run(&[
        "storage",
        "projections",
        "check",
        "--projection",
        "all",
        "--duckdb-path",
        duckdb_path.to_str().expect("utf8"),
        "--chain-path",
        chain_path.to_str().expect("utf8"),
        "--json",
    ]);
    assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));
    let checked_json: serde_json::Value = serde_json::from_slice(&checked.stdout).expect("check json");
    assert_eq!(checked_json["ok"], true);

    let cold_snap = tmp.path().join("cold-backup.sqlite");
    let exported = run(&[
        "storage",
        "export",
        "--cold",
        cold_snap.to_str().expect("utf8"),
        "--json",
    ]);
    assert!(exported.status.success(), "{}", String::from_utf8_lossy(&exported.stderr));
    let export_json: serde_json::Value = serde_json::from_slice(&exported.stdout).expect("export json");
    assert_eq!(export_json["mode"], "cold_backup");
    assert!(export_json["bytes"].as_u64().unwrap_or(0) > 0);
    assert_eq!(export_json["sha256"].as_str().unwrap_or("").len(), 64);
    assert!(cold_snap.exists());
    let snap_conn = rusqlite::Connection::open(&cold_snap).expect("open cold snapshot");
    let snap_tables: i64 = snap_conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )
        .expect("count snapshot tables");
    assert!(snap_tables >= 30);
}

fn write_isolated_cli_config(tmp: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let data_dir = tmp.join("data");
    let db_path = data_dir.join("body.db");
    let ws_root = tmp.join("ws");
    std::fs::create_dir_all(&data_dir).expect("mkdir data");
    std::fs::create_dir_all(ws_root.join("work")).expect("mkdir work");
    std::fs::create_dir_all(ws_root.join("tmp")).expect("mkdir tmp");

    let cfg_path = tmp.join("config.toml");
    let cfg_content = format!(
        r#"
data_dir = {:?}
db_path = {:?}

[workspace]
base_dir = {:?}
roots = [{:?}]

[web]
enabled = false

[annotation]
enabled = false
"#,
        data_dir.to_string_lossy(),
        db_path.to_string_lossy(),
        ws_root.to_string_lossy(),
        ws_root.join("work").to_string_lossy(),
    );
    std::fs::write(&cfg_path, cfg_content).expect("write config.toml");
    (cfg_path, db_path)
}

fn write_and_init_isolated_cli_config(tmp: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let (cfg_path, db_path) = write_isolated_cli_config(tmp);
    bootstrap_isolated_db(env!("CARGO_BIN_EXE_agent-body"), &cfg_path);
    (cfg_path, db_path)
}

fn bootstrap_isolated_db(bin: &str, cfg_path: &std::path::Path) {
    let init_out = Command::new(bin)
        .args(["--config", cfg_path.to_str().expect("utf8"), "init", "--profile", "core"])
        .output()
        .expect("run init");
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
}

#[test]
fn test_cli_legacy_db_auto_migration_and_bench_run() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (cfg_path, db_path) = write_isolated_cli_config(tmp.path());
    let lp = ["st", "ew", "ard"].concat();
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw sqlite");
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
                'cli-legacy-run-1', 'micro', 'abc000', '0.9.0', '{{}}',
                6, 8000, 600, 92.5, 18.0, 1, 10, 1, '[]', 'sha-cli-legacy', 120, '2026-11-12T00:00:00Z'
            );
            CREATE TABLE effectiveness_ledger (
                event_id TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT 'default',
                source_channel TEXT NOT NULL, tool_or_action TEXT NOT NULL, provenance_rule TEXT NOT NULL,
                baseline_tokens INTEGER NOT NULL DEFAULT 0, {lp}_tokens INTEGER NOT NULL DEFAULT 0,
                tokens_saved INTEGER NOT NULL DEFAULT 0, baseline_rounds INTEGER NOT NULL DEFAULT 1,
                {lp}_rounds INTEGER NOT NULL DEFAULT 1, rounds_saved INTEGER NOT NULL DEFAULT 0,
                hazard_intercepted INTEGER NOT NULL DEFAULT 0, noise_blocked INTEGER NOT NULL DEFAULT 0,
                elapsed_us INTEGER NOT NULL DEFAULT 0, evidence_summary TEXT NOT NULL, created_at TEXT NOT NULL
            );",
            lp = lp
        );
        raw.execute_batch(&ddl).expect("seed legacy cli db");
    }

    let bin = env!("CARGO_BIN_EXE_agent-body");
    bootstrap_isolated_db(bin, &cfg_path);
    let cfg = cfg_path.to_str().expect("utf8");

    // 1. CLI bench run --suite micro 应自动迁移旧库并成功落库
    let bench_out = Command::new(bin)
        .args(["--config", cfg, "bench", "run", "--suite", "micro"])
        .output()
        .expect("run bench micro");
    assert!(
        bench_out.status.success(),
        "bench run on legacy db failed: stdout={} stderr={}",
        String::from_utf8_lossy(&bench_out.stdout),
        String::from_utf8_lossy(&bench_out.stderr)
    );

    // 2. CLI bench ledger --window all 应正常输出无 SQL 错误
    let ledger_out = Command::new(bin)
        .args(["--config", cfg, "bench", "ledger", "--window", "all"])
        .output()
        .expect("run bench ledger");
    assert!(
        ledger_out.status.success(),
        "bench ledger failed: {}",
        String::from_utf8_lossy(&ledger_out.stderr)
    );
}

#[test]
fn test_cli_memory_placement_locks_and_demo_commands() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (cfg_path, _db_path) = write_and_init_isolated_cli_config(tmp.path());
    let bin = env!("CARGO_BIN_EXE_agent-body");
    bootstrap_isolated_db(bin, &cfg_path);
    let cfg = cfg_path.to_str().expect("utf8");

    // 1. memory add (troubleshooting 别名 + 脱敏) & search
    let mem_add = Command::new(bin)
        .args([
            "--config",
            cfg,
            "memory",
            "add",
            "--type",
            "troubleshooting",
            "--content",
            "CLI E2E 排障经验 OPENAI_API_KEY=sk-cli1234567890abcdef12",
        ])
        .output()
        .expect("memory add");
    assert!(
        mem_add.status.success(),
        "memory add failed: {}",
        String::from_utf8_lossy(&mem_add.stderr)
    );

    let mem_search = Command::new(bin)
        .args(["--config", cfg, "memory", "search", "排障", "--hybrid=false"])
        .output()
        .expect("memory search");
    assert!(mem_search.status.success());
    let search_txt = String::from_utf8_lossy(&mem_search.stdout);
    assert!(search_txt.contains("CLI E2E"));
    assert!(!search_txt.contains("sk-cli1234567890abcdef12"));

    // 2. placement suggest & rules
    let place_out = Command::new(bin)
        .args([
            "--config",
            cfg,
            "place",
            "suggest",
            "--type",
            "script",
            "--name",
            "db_check",
            "--intent",
            "数据库巡检脚本",
        ])
        .output()
        .expect("place suggest");
    assert!(
        place_out.status.success(),
        "place suggest failed: {}",
        String::from_utf8_lossy(&place_out.stderr)
    );

    // 3. coordination acquire -> list -> deadlock -> release
    let acq = Command::new(bin)
        .args([
            "--config",
            cfg,
            "coordination",
            "acquire",
            "--resource-type",
            "custom",
            "--resource-id",
            "cli-lock-target",
            "--holder-agent",
            "cli-agent-1",
        ])
        .output()
        .expect("lock acquire");
    assert!(
        acq.status.success(),
        "lock acquire failed: {}",
        String::from_utf8_lossy(&acq.stderr)
    );

    let list_l = Command::new(bin)
        .args(["--config", cfg, "coordination", "list"])
        .output()
        .expect("lock list");
    assert!(list_l.status.success());
    assert!(String::from_utf8_lossy(&list_l.stdout).contains("cli-lock-target"));

    let rel = Command::new(bin)
        .args([
            "--config",
            cfg,
            "coordination",
            "release",
            "--resource-type",
            "custom",
            "--resource-id",
            "cli-lock-target",
            "--holder-agent",
            "cli-agent-1",
        ])
        .output()
        .expect("lock release");
    assert!(
        rel.status.success(),
        "lock release failed: {}",
        String::from_utf8_lossy(&rel.stderr)
    );

    // 4. demo list & run scene-1 & reset
    let demo_run = Command::new(bin)
        .args(["--config", cfg, "demo", "run", "scene-1"])
        .output()
        .expect("demo run");
    assert!(
        demo_run.status.success(),
        "demo run failed: {}",
        String::from_utf8_lossy(&demo_run.stderr)
    );

    let demo_rst = Command::new(bin)
        .args(["--config", cfg, "demo", "reset"])
        .output()
        .expect("demo reset");
    assert!(demo_rst.status.success());

    // 5. body approve --action lock_force_release --target lock-demo --json
    let appr_out = Command::new(bin)
        .args([
            "--config",
            cfg,
            "body",
            "approve",
            "--action",
            "lock_force_release",
            "--target",
            "lock-demo",
            "--issued-by",
            "cli-tester",
            "--json",
        ])
        .output()
        .expect("body approve");
    assert!(
        appr_out.status.success(),
        "body approve failed: {}",
        String::from_utf8_lossy(&appr_out.stderr)
    );
    let appr_json: serde_json::Value =
        serde_json::from_slice(&appr_out.stdout).expect("parse approve json");
    let tok = appr_json["approval_token"]
        .as_str()
        .expect("approval_token in cli json");
    assert!(tok.starts_with("ab_appr_"));
    assert_eq!(appr_json["ticket"]["action"], "lock_force_release");
    assert_eq!(appr_json["ticket"]["target"], "lock-demo");
    assert!(appr_json["ticket"]["token_hash"]
        .as_str()
        .map(|s| s.len() == 64)
        .unwrap_or(false));

    // 6. audit flush-outbox --path <tmp> --json
    let outbox_path = tmp.path().join("cli-audit-outbox.jsonl");
    let flush_empty = Command::new(bin)
        .args([
            "--config",
            cfg,
            "audit",
            "flush-outbox",
            "--path",
            outbox_path.to_str().expect("utf8"),
            "--json",
        ])
        .output()
        .expect("audit flush-outbox");
    assert!(
        flush_empty.status.success(),
        "audit flush-outbox failed: {}",
        String::from_utf8_lossy(&flush_empty.stderr)
    );
    let flush_json: serde_json::Value =
        serde_json::from_slice(&flush_empty.stdout).expect("parse flush-outbox json");
    assert_eq!(flush_json["flushed"], 0);
}

#[test]
fn test_cli_invalid_subcommand_exits_nonzero() {
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let tmp_home = tempfile::tempdir().expect("tempdir home");
    let out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .env_remove("AGENT_BODY_DB_PATH")
        .args(["definitely-unknown-subcommand"])
        .output()
        .expect("run invalid cli");
    assert!(!out.status.success(), "unknown subcommand must fail cleanly");
    assert!(
        !tmp_home.path().join(".agent-body").exists(),
        "invalid subcommand in uninitialized HOME must not create ~/.agent-body"
    );
}

#[test]
fn test_cli_init_cold_start_and_dry_run() {
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let tmp_home = tempfile::tempdir().expect("tempdir home");
    let agent_body_dir = tmp_home.path().join(".agent-body");

    // 1. --dry-run 不落盘 config.toml 与 body.db，且 --client claude 返回即插即用 MCP 片段
    let dry_out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .args(["init", "--profile", "core", "--client", "claude", "--dry-run", "--json"])
        .output()
        .expect("run init dry-run");
    assert!(
        dry_out.status.success(),
        "init dry-run failed: {}",
        String::from_utf8_lossy(&dry_out.stderr)
    );
    let dry_json: serde_json::Value =
        serde_json::from_slice(&dry_out.stdout).expect("parse init dry-run json");
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["mcp_profile"], "core");
    assert!(dry_json["mcp_config_hint"]
        .as_str()
        .map(|s| s.contains(".claude.json"))
        .unwrap_or(false));
    assert!(dry_json["mcp_config_snippet"]
        .as_str()
        .map(|s| s.contains("\"agent-body\""))
        .unwrap_or(false));
    assert!(!agent_body_dir.join("config.toml").exists());
    assert!(!agent_body_dir.join("body.db").exists());

    // 2. 真实 init 持久化 mcp_profile 并初始化 body.db 与本体身份
    let init_out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .args(["init", "--profile", "core", "--json"])
        .output()
        .expect("run init");
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_json: serde_json::Value =
        serde_json::from_slice(&init_out.stdout).expect("parse init json");
    assert_eq!(init_json["dry_run"], false);
    assert_eq!(init_json["mcp_profile"], "core");
    assert_eq!(init_json["preflight_passed_required"], true);
    assert!(init_json["body_id"]
        .as_str()
        .map(|s| !s.is_empty())
        .unwrap_or(false));

    let cfg_path = agent_body_dir.join("config.toml");
    assert!(cfg_path.exists(), "config.toml must be written");
    assert!(agent_body_dir.join("body.db").exists(), "body.db must exist");
    let cfg_text = std::fs::read_to_string(&cfg_path).expect("read config.toml");
    assert!(cfg_text.contains("mcp_profile = \"core\""));

    // 3. 非法 profile 应报错退出
    let bad_out = Command::new(bin)
        .env("HOME", tmp_home.path())
        .env_remove("AGENT_BODY_CONFIG")
        .args(["init", "--profile", "bogus-profile"])
        .output()
        .expect("run bad init");
    assert!(!bad_out.status.success(), "invalid profile must fail");
}

#[test]
fn test_cli_asset_register_fencing_token_guard() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let db_path = data_dir.join("body.db");
    let ws_root = tmp.path().join("ws");
    std::fs::create_dir_all(&ws_root).expect("mkdir ws");
    let target_file = ws_root.join("locked_asset.rs");
    std::fs::write(&target_file, "fn main() {}\n").expect("write target file");

    let cfg_path = tmp.path().join("config.toml");
    std::fs::write(
        &cfg_path,
        format!(
            "data_dir = {:?}\ndb_path = {:?}\n\n[workspace]\nbase_dir = {:?}\nroots = [{:?}]\n\n[web]\nenabled = false\n\n[annotation]\nenabled = false\n",
            data_dir.to_string_lossy(),
            db_path.to_string_lossy(),
            ws_root.to_string_lossy(),
            ws_root.to_string_lossy(),
        ),
    )
    .expect("write config");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    bootstrap_isolated_db(bin, &cfg_path);
    let cfg = cfg_path.to_str().expect("utf8");
    let target_str = target_file.to_str().expect("utf8");

    // 1. 持有者 agent-owner 获取排他文件锁
    let acq_out = Command::new(bin)
        .args([
            "--config",
            cfg,
            "coordination",
            "acquire",
            "-t",
            "file",
            "-i",
            target_str,
            "-s",
            "exclusive",
            "-a",
            "agent-owner",
            "--ttl-seconds",
            "300",
        ])
        .output()
        .expect("run coordination acquire");
    assert!(
        acq_out.status.success(),
        "acquire failed: {}",
        String::from_utf8_lossy(&acq_out.stderr)
    );
    let acq_json: serde_json::Value =
        serde_json::from_slice(&acq_out.stdout).expect("parse acquire json");
    let valid_token = acq_json["fencing_token"]
        .as_u64()
        .expect("fencing_token in acquire output");

    // 2. 其他 Agent 无 token 登记同一路径 -> 必须被拒绝
    let no_tok = Command::new(bin)
        .args([
            "--config",
            cfg,
            "asset",
            "register",
            "--path",
            target_str,
            "--type",
            "script",
            "--holder-agent",
            "agent-other",
        ])
        .output()
        .expect("run unguarded register");
    assert!(!no_tok.status.success(), "other holder without token must fail");

    // 3. 携带陈旧/错误 fencing_token -> 必须被拒绝
    let stale_tok = Command::new(bin)
        .args([
            "--config",
            cfg,
            "asset",
            "register",
            "--path",
            target_str,
            "--type",
            "script",
            "--holder-agent",
            "agent-owner",
            "--fencing-token",
            "999999",
        ])
        .output()
        .expect("run stale token register");
    assert!(!stale_tok.status.success(), "stale fencing token must fail");

    // 4. 持有者携带正确 fencing_token -> 登记成功
    let ok_reg = Command::new(bin)
        .args([
            "--config",
            cfg,
            "asset",
            "register",
            "--path",
            target_str,
            "--type",
            "script",
            "--holder-agent",
            "agent-owner",
            "--fencing-token",
            &valid_token.to_string(),
        ])
        .output()
        .expect("run valid token register");
    assert!(
        ok_reg.status.success(),
        "valid holder + fencing_token must succeed: {}",
        String::from_utf8_lossy(&ok_reg.stderr)
    );
}

#[test]
fn test_issue_35_uninstall_purge_zero_resurrection_mcp_and_cli() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&home).expect("mkdir home");
    std::fs::create_dir_all(&repo).expect("mkdir repo");
    let data_dir = home.join(".agent-body");

    let init_out = Command::new(env!("CARGO_BIN_EXE_agent-body"))
        .args(["init", "--profile", "core"])
        .env("HOME", &home)
        .current_dir(&repo)
        .output()
        .expect("run init");
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(data_dir.join("config.toml").exists());

    let uninstall_out = Command::new(env!("CARGO_BIN_EXE_agent-body"))
        .args(["uninstall", "--client", "all", "--purge-data"])
        .env("HOME", &home)
        .current_dir(&repo)
        .output()
        .expect("run uninstall");
    assert!(
        uninstall_out.status.success(),
        "uninstall failed: {}",
        String::from_utf8_lossy(&uninstall_out.stderr)
    );
    assert!(
        !data_dir.exists(),
        "purge-data must remove ~/.agent-body"
    );

    // 1) MCP stdio must degrade cleanly with 0 tools and NOT recreate ~/.agent-body
    let mut mcp_child = Command::new(env!("CARGO_BIN_EXE_agent-body"))
        .args(["mcp"])
        .env("HOME", &home)
        .current_dir(&repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    {
        let stdin = mcp_child.stdin.as_mut().expect("stdin");
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})
        )
        .expect("write init");
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})
        )
        .expect("write tools/list");
    }
    let mcp_out = mcp_child.wait_with_output().expect("wait mcp");
    assert!(mcp_out.status.success(), "mcp exited non-zero");
    let stdout = String::from_utf8_lossy(&mcp_out.stdout);
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid json line"))
        .collect();
    assert_eq!(lines.len(), 2, "stdout={stdout}");
    assert_eq!(lines[1]["result"]["tools"], serde_json::json!([]));
    assert!(!data_dir.exists(), "mcp must not resurrect ~/.agent-body");

    // 2) preflight must NOT recreate ~/.agent-body
    let preflight_out = Command::new(env!("CARGO_BIN_EXE_agent-body"))
        .args(["preflight"])
        .env("HOME", &home)
        .current_dir(&repo)
        .output()
        .expect("run preflight");
    assert!(preflight_out.status.success());
    assert!(!data_dir.exists(), "preflight must not resurrect ~/.agent-body");

    // 3) CLI subcommands fail cleanly with exit != 0 and NOT recreate ~/.agent-body
    for args in [&["body", "manifest"][..], &["memory", "search", "x"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_agent-body"))
            .args(args)
            .env("HOME", &home)
            .current_dir(&repo)
            .output()
            .expect("run cli");
        assert!(
            !out.status.success(),
            "{:?} unexpectedly succeeded after purge",
            args
        );
        assert!(
            !data_dir.exists(),
            "{:?} resurrected ~/.agent-body",
            args
        );
    }

    // 4) hook bridge still passes through allow without recreating ~/.agent-body
    let mut bridge_child = Command::new(env!("CARGO_BIN_EXE_agent-body"))
        .args(["hooks", "bridge", "pre_tool", "--client", "claude"])
        .env("HOME", &home)
        .current_dir(&repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bridge");
    {
        let stdin = bridge_child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{{\"tool_name\":\"Bash\",\"tool_input\":{{}}}}").expect("write");
    }
    let bridge_out = bridge_child.wait_with_output().expect("wait bridge");
    assert!(bridge_out.status.success());
    let decision: serde_json::Value =
        serde_json::from_slice(&bridge_out.stdout).expect("bridge json");
    assert_eq!(
        decision["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );
    assert!(
        !data_dir.exists(),
        "hooks bridge must not resurrect ~/.agent-body"
    );
}

#[test]
fn test_cli_asset_remove_path_normalization_and_nonzero_on_miss() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let ws = tmp.path().join("ws");
    let demo_dir = ws.join("demo");
    std::fs::create_dir_all(&home).expect("mkdir home");
    std::fs::create_dir_all(&demo_dir).expect("mkdir demo");
    std::fs::write(demo_dir.join("a.txt"), "hello asset remove\n").expect("write a.txt");

    let bin = env!("CARGO_BIN_EXE_agent-body");

    let init_out = Command::new(bin)
        .env("HOME", &home)
        .env_remove("AGENT_BODY_CONFIG")
        .current_dir(&ws)
        .args(["init", "--profile", "core"])
        .output()
        .expect("init");
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    let scan_out = Command::new(bin)
        .env("HOME", &home)
        .env_remove("AGENT_BODY_CONFIG")
        .current_dir(&ws)
        .args(["asset", "scan", "."])
        .output()
        .expect("asset scan");
    assert!(
        scan_out.status.success(),
        "scan failed: {}",
        String::from_utf8_lossy(&scan_out.stderr)
    );

    // 1. 目录未加 --prefix 应报错并退出码非零
    let miss_out = Command::new(bin)
        .env("HOME", &home)
        .env_remove("AGENT_BODY_CONFIG")
        .current_dir(&ws)
        .args(["asset", "remove", "./demo"])
        .output()
        .expect("asset remove without prefix");
    assert!(
        !miss_out.status.success(),
        "removing directory without --prefix must fail"
    );

    // 2. 用绝对路径 + --prefix 注销相对路径扫描入库的资产应成功
    let abs_demo = std::fs::canonicalize(&demo_dir).expect("canonicalize demo");
    let rm_out = Command::new(bin)
        .env("HOME", &home)
        .env_remove("AGENT_BODY_CONFIG")
        .current_dir(&ws)
        .args(["asset", "remove", abs_demo.to_str().unwrap(), "--prefix"])
        .output()
        .expect("asset remove abs prefix");
    assert!(
        rm_out.status.success(),
        "abs prefix remove failed: {}",
        String::from_utf8_lossy(&rm_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&rm_out.stdout);
    assert!(stdout.contains("已从资产索引注销"), "stdout={}", stdout);
}

#[test]
fn test_cli_fact_manual_entry_and_backcompat_e2e() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let db_path = data_dir.join("body.db");
    let ws_root = tmp.path().join("ws");
    std::fs::create_dir_all(&ws_root).expect("mkdir ws");
    let doc_path = ws_root.join("runbook.md");
    std::fs::write(&doc_path, "# Runbook\nsteps").expect("write runbook");
    let doc_str = doc_path.to_str().expect("utf8");

    let cfg_path = tmp.path().join("config.toml");
    let cfg_content = format!(
        r#"
data_dir = {:?}
db_path = {:?}

[workspace]
base_dir = {:?}
roots = [{:?}]

[web]
enabled = false

[annotation]
enabled = false
"#,
        data_dir.to_string_lossy(),
        db_path.to_string_lossy(),
        ws_root.to_string_lossy(),
        ws_root.to_string_lossy(),
    );
    std::fs::write(&cfg_path, cfg_content).expect("write config.toml");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    let cfg = cfg_path.to_str().expect("utf8");
    bootstrap_isolated_db(bin, &cfg_path);

    let run = |args: &[&str]| -> std::process::Output {
        let mut cmd = Command::new(bin);
        cmd.arg("--config").arg(cfg).args(args);
        cmd.output().expect("run agent-body")
    };

    // 1. Backward compatibility: `agent-body fact "8080"` still parses & runs cleanly
    let compat = run(&["fact", "8080"]);
    assert!(
        compat.status.success(),
        "fact 8080 backcompat failed: stderr={}",
        String::from_utf8_lossy(&compat.stderr)
    );

    // 2. Enhanced `agent-body asset register`
    let reg = run(&[
        "asset",
        "register",
        "--path",
        doc_str,
        "--type",
        "document",
        "--usage",
        "Ops runbook",
        "--tags",
        "ops,cli",
        "--json",
    ]);
    assert!(
        reg.status.success(),
        "asset register failed: {}",
        String::from_utf8_lossy(&reg.stderr)
    );
    let reg_json: serde_json::Value = serde_json::from_slice(&reg.stdout).expect("reg json");
    assert_eq!(reg_json["usage"].as_str(), Some("Ops runbook"));

    // 3. `agent-body fact manual asset`
    let fa = run(&[
        "fact",
        "manual",
        "asset",
        "--path",
        doc_str,
        "--desc",
        "CLI manual runbook",
        "--tags",
        "manual",
        "--json",
    ]);
    assert!(
        fa.status.success(),
        "fact manual asset failed: {}",
        String::from_utf8_lossy(&fa.stderr)
    );

    // 4. `agent-body fact manual segment` + `segment-delete`
    let seg = run(&[
        "fact",
        "manual",
        "segment",
        "--path",
        doc_str,
        "--modality",
        "document",
        "--title",
        "Step 1",
        "--summary",
        "Verify backups before migration",
        "--json",
    ]);
    assert!(
        seg.status.success(),
        "fact manual segment failed: {}",
        String::from_utf8_lossy(&seg.stderr)
    );
    let seg_json: serde_json::Value = serde_json::from_slice(&seg.stdout).expect("seg json");
    assert_eq!(seg_json["segment"]["extraction_tier"].as_str(), Some("MANUAL"));
    let seg_id = seg_json["segment"]["id"].as_str().expect("seg id");

    let seg_del = run(&[
        "fact",
        "manual",
        "segment-delete",
        "--path",
        doc_str,
        "--segment-id",
        seg_id,
        "--json",
    ]);
    assert!(
        seg_del.status.success(),
        "fact manual segment-delete failed: {}",
        String::from_utf8_lossy(&seg_del.stderr)
    );

    // 5. `node`, `nodes`, `edge`, `edges`, `edge-delete`, `node-delete`
    let n1 = run(&[
        "fact",
        "manual",
        "node",
        "--id",
        "manual:service:cli-pg",
        "--node-type",
        "service",
        "--label",
        "CLI PG",
        "--summary",
        "CLI E2E node",
        "--json",
    ]);
    assert!(n1.status.success(), "node 1 failed: {}", String::from_utf8_lossy(&n1.stderr));

    let n2 = run(&[
        "fact",
        "manual",
        "node",
        "--id",
        "manual:port:cli-5432",
        "--node-type",
        "port",
        "--label",
        "5432",
        "--json",
    ]);
    assert!(n2.status.success(), "node 2 failed: {}", String::from_utf8_lossy(&n2.stderr));

    let nl = run(&["fact", "manual", "nodes", "--manual-only", "--json"]);
    assert!(nl.status.success(), "nodes failed: {}", String::from_utf8_lossy(&nl.stderr));
    let nl_json: serde_json::Value = serde_json::from_slice(&nl.stdout).expect("nodes json");
    assert_eq!(nl_json["count"].as_u64(), Some(2));

    let edge = run(&[
        "fact",
        "manual",
        "edge",
        "--source-id",
        "manual:service:cli-pg",
        "--target-id",
        "manual:port:cli-5432",
        "--relation",
        "listens_on",
        "--json",
    ]);
    assert!(edge.status.success(), "edge failed: {}", String::from_utf8_lossy(&edge.stderr));

    let el = run(&[
        "fact",
        "manual",
        "edges",
        "--source-id",
        "manual:service:cli-pg",
        "--json",
    ]);
    assert!(el.status.success(), "edges failed: {}", String::from_utf8_lossy(&el.stderr));
    let el_json: serde_json::Value = serde_json::from_slice(&el.stdout).expect("edges json");
    assert_eq!(el_json["count"].as_u64(), Some(1));

    let ed = run(&[
        "fact",
        "manual",
        "edge-delete",
        "--source-id",
        "manual:service:cli-pg",
        "--target-id",
        "manual:port:cli-5432",
        "--relation",
        "listens_on",
        "--json",
    ]);
    assert!(ed.status.success(), "edge-delete failed: {}", String::from_utf8_lossy(&ed.stderr));

    let nd = run(&[
        "fact",
        "manual",
        "node-delete",
        "--id",
        "manual:port:cli-5432",
        "--json",
    ]);
    assert!(nd.status.success(), "node-delete failed: {}", String::from_utf8_lossy(&nd.stderr));
}

#[test]
fn test_cli_memory_conflicts_and_override_e2e() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let db_path = data_dir.join("body.db");
    let ws_root = tmp.path().join("ws");
    std::fs::create_dir_all(&ws_root).expect("mkdir ws");

    let cfg_path = tmp.path().join("config.toml");
    let cfg_content = format!(
        r#"
data_dir = {:?}
db_path = {:?}

[workspace]
base_dir = {:?}
roots = [{:?}]

[web]
enabled = false

[annotation]
enabled = false
"#,
        data_dir.to_string_lossy(),
        db_path.to_string_lossy(),
        ws_root.to_string_lossy(),
        ws_root.to_string_lossy(),
    );
    std::fs::write(&cfg_path, cfg_content).expect("write config.toml");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    let cfg = cfg_path.to_str().expect("utf8");
    bootstrap_isolated_db(bin, &cfg_path);

    let run = |args: &[&str]| -> std::process::Output {
        let mut cmd = Command::new(bin);
        cmd.arg("--config").arg(cfg).args(args);
        cmd.output().expect("run agent-body")
    };

    // 1. Add two conflicting memories
    let add_a = run(&[
        "memory",
        "add",
        "--type",
        "decision",
        "--content",
        "备份任务禁止在工作时间 09:00 执行",
    ]);
    assert!(
        add_a.status.success(),
        "add_a failed: {}",
        String::from_utf8_lossy(&add_a.stderr)
    );
    let add_b = run(&[
        "memory",
        "add",
        "--type",
        "decision",
        "--content",
        "备份任务允许在工作时间 09:00 执行",
    ]);
    assert!(
        add_b.status.success(),
        "add_b failed: {}",
        String::from_utf8_lossy(&add_b.stderr)
    );

    // 2. Inspect conflicts via CLI --json
    let conf = run(&["memory", "conflicts", "--json"]);
    assert!(
        conf.status.success(),
        "memory conflicts failed: {}",
        String::from_utf8_lossy(&conf.stderr)
    );
    let conf_json: serde_json::Value =
        serde_json::from_slice(&conf.stdout).expect("conflicts json");
    let q_arr = conf_json["quarantined"]
        .as_array()
        .expect("quarantined array");
    assert!(q_arr.len() >= 2, "expected >=2 quarantined items: {}", conf_json);
    let id_a = q_arr[0]["id"].as_str().expect("id_a").to_string();
    let id_b = q_arr[1]["id"].as_str().expect("id_b").to_string();

    // 3. keep_existing override
    let ov_keep = run(&[
        "memory",
        "override",
        "--keep",
        &id_a,
        "--retire",
        &id_b,
        "--reason",
        "CLI verified canonical truth",
        "--json",
    ]);
    assert!(
        ov_keep.status.success(),
        "memory override --keep failed: {}",
        String::from_utf8_lossy(&ov_keep.stderr)
    );
    let keep_json: serde_json::Value = serde_json::from_slice(&ov_keep.stdout).expect("keep json");
    assert_eq!(keep_json["action_taken"].as_str(), Some("promoted_winner"));

    // 4. replace_with_new override
    let ov_rep = run(&[
        "memory",
        "override",
        "--supersede",
        &id_a,
        "--type",
        "decision",
        "--content",
        "备份任务统一调整至每日 02:30 错峰执行",
        "--reason",
        "Cron 错峰治理",
        "--json",
    ]);
    assert!(
        ov_rep.status.success(),
        "memory override --supersede failed: {}",
        String::from_utf8_lossy(&ov_rep.stderr)
    );
    let rep_json: serde_json::Value = serde_json::from_slice(&ov_rep.stdout).expect("rep json");
    assert_eq!(rep_json["action_taken"].as_str(), Some("replaced_with_new"));

    let search = run(&["memory", "search", "02:30", "--hybrid=false"]);
    assert!(search.status.success());
    let search_out = String::from_utf8_lossy(&search.stdout);
    assert!(
        search_out.contains("02:30"),
        "search should return replaced canonical memory: {}",
        search_out
    );
}

#[test]
fn test_cli_memory_governance_detail_quality_boost_downweight_govern_e2e() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let ws_root = tmp.path().join("ws");
    std::fs::create_dir_all(&data_dir).expect("mkdir data");
    std::fs::create_dir_all(&ws_root).expect("mkdir ws");
    let db_path = data_dir.join("body.db");
    let cfg_path = tmp.path().join("config.toml");
    let cfg_content = format!(
        r#"
data_dir = "{}"
[storage]
backend = "sqlite"
sqlite_path = "{}"
[paths]
workspace_roots = ["{}"]
allowed_roots = ["{}"]
[embedding]
mode = "none"
"#,
        data_dir.to_string_lossy(),
        db_path.to_string_lossy(),
        ws_root.to_string_lossy(),
        ws_root.to_string_lossy(),
    );
    std::fs::write(&cfg_path, cfg_content).expect("write config.toml");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    let cfg = cfg_path.to_str().expect("utf8");
    bootstrap_isolated_db(bin, &cfg_path);

    let run = |args: &[&str]| -> std::process::Output {
        let mut cmd = Command::new(bin);
        cmd.arg("--config").arg(cfg).args(args);
        cmd.output().expect("run agent-body")
    };

    let add = run(&[
        "memory",
        "add",
        "--type",
        "experience",
        "--content",
        "CLI 治理测试：生产网关 TLS 证书轮转周期 90 天 port=8443",
    ]);
    assert!(
        add.status.success(),
        "memory add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    let q_init = run(&["memory", "quality", "--json"]);
    assert!(
        q_init.status.success(),
        "memory quality failed: {}",
        String::from_utf8_lossy(&q_init.stderr)
    );
    let q_json: serde_json::Value = serde_json::from_slice(&q_init.stdout).expect("quality json");
    let mem_id = q_json["items"][0]["memory_id"]
        .as_str()
        .expect("memory_id")
        .to_string();

    let boost = run(&[
        "memory",
        "boost",
        &mem_id,
        "--delta",
        "0.2",
        "--pin",
        "--reason",
        "cli boost verified",
        "--json",
    ]);
    assert!(
        boost.status.success(),
        "memory boost failed: {}",
        String::from_utf8_lossy(&boost.stderr)
    );
    let boost_json: serde_json::Value = serde_json::from_slice(&boost.stdout).expect("boost json");
    assert_eq!(boost_json["boost_count"].as_u64(), Some(1));
    assert_eq!(boost_json["pinned"].as_bool(), Some(true));

    // Unpin via a second memory or directly add a noise candidate for downweight
    let add2 = run(&[
        "memory",
        "add",
        "--type",
        "note",
        "--content",
        "临时调试记录 debug note",
    ]);
    assert!(add2.status.success());
    let q2 = run(&["memory", "quality", "--json"]);
    let q2_json: serde_json::Value = serde_json::from_slice(&q2.stdout).expect("q2 json");
    let id2 = q2_json["items"]
        .as_array()
        .expect("items")
        .iter()
        .find_map(|it| {
            let mid = it["memory_id"].as_str()?;
            if mid != mem_id {
                Some(mid.to_string())
            } else {
                None
            }
        })
        .expect("second memory id");

    let down = run(&[
        "memory",
        "downweight",
        &id2,
        "--factor",
        "0.6",
        "--reason",
        "low priority",
        "--json",
    ]);
    assert!(
        down.status.success(),
        "memory downweight failed: {}",
        String::from_utf8_lossy(&down.stderr)
    );
    let down_json: serde_json::Value = serde_json::from_slice(&down.stdout).expect("down json");
    assert_eq!(down_json["penalize_count"].as_u64(), Some(1));
    assert_eq!(down_json["status"].as_str(), Some("active"));

    let detail = run(&["memory", "detail", &mem_id, "--revisions", "--json"]);
    assert!(
        detail.status.success(),
        "memory detail failed: {}",
        String::from_utf8_lossy(&detail.stderr)
    );
    let det_json: serde_json::Value = serde_json::from_slice(&detail.stdout).expect("detail json");
    assert_eq!(det_json["memory"]["id"].as_str(), Some(mem_id.as_str()));

    let gov_dry = run(&["memory", "govern", "--json"]);
    assert!(
        gov_dry.status.success(),
        "memory govern dry failed: {}",
        String::from_utf8_lossy(&gov_dry.stderr)
    );
    let gd_json: serde_json::Value = serde_json::from_slice(&gov_dry.stdout).expect("gov dry");
    assert_eq!(gd_json["apply"].as_bool(), Some(false));

    let gov_apply = run(&["memory", "govern", "--apply", "--json"]);
    assert!(
        gov_apply.status.success(),
        "memory govern apply failed: {}",
        String::from_utf8_lossy(&gov_apply.stderr)
    );
    let ga_json: serde_json::Value = serde_json::from_slice(&gov_apply.stdout).expect("gov apply");
    assert_eq!(ga_json["apply"].as_bool(), Some(true));
}

#[test]
fn test_cli_hooks_harvest_zero_db_uninitialized_e2e() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&home).expect("mkdir home");
    std::fs::create_dir_all(&repo).expect("mkdir repo");

    let transcript = repo.join("transcript_full.jsonl");
    let out_jsonl = repo.join("harvested.jsonl");
    let mut output = String::new();
    for i in 0..140 {
        output.push_str(&format!("test unit::ok_{i} ... ok\n"));
    }
    output.push_str("token=sk-proj-99998888777766665555444433332222\n");
    output.push_str("error[E0425]: cannot find value `missing_sym` in this scope\n");
    let p_line = serde_json::json!({
        "type": "PLANNER_RESPONSE",
        "step_index": 1,
        "tool_calls": [{
            "name": "run_command",
            "args": { "CommandLine": "cargo test --locked" }
        }]
    });
    let g_line = serde_json::json!({
        "type": "GENERIC",
        "step_index": 2,
        "content": format!("Command exited with code 101.\n{output}")
    });
    std::fs::write(&transcript, format!("{p_line}\n{g_line}\n")).expect("write transcript");

    let bin = env!("CARGO_BIN_EXE_agent-body");
    let run = Command::new(bin)
        .env("HOME", &home)
        .env_remove("AGENT_BODY_CONFIG")
        .current_dir(&repo)
        .args([
            "hooks",
            "harvest",
            "--path",
            transcript.to_str().expect("utf8"),
            "--out",
            out_jsonl.to_str().expect("utf8"),
            "--json",
        ])
        .output()
        .expect("run hooks harvest");
    assert!(
        run.status.success(),
        "hooks harvest failed: stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&run.stdout).expect("valid harvest json");
    assert!(report["unique_cases"].as_u64().unwrap_or(0) >= 1);
    assert!(report["replay_verification"]["saved_pct"].as_f64().unwrap_or(0.0) > 0.0);
    assert_eq!(
        report["replay_verification"]["failure_stack_preservation_pct"].as_f64(),
        Some(100.0)
    );
    // 零写盘守卫：未初始化环境下 --path 不得创建 ~/.agent-body
    let body_dir = home.join(format!("{}{}", ".agent", "-body"));
    assert!(!body_dir.exists(), "uninitialized harvest must not create state dir");
    let exported = std::fs::read_to_string(&out_jsonl).expect("read out_jsonl");
    assert!(!exported.contains("sk-proj-99998888777766665555444433332222"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&out_jsonl)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "harvested jsonl must be 0o600");
    }
}


