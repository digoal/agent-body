use clap::Parser;
use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;

mod cli_args;
mod cli_awaken_args;
mod cli_emp_args;
mod cli_fact_subcommands;
mod cli_memory_args;
mod cli_ops_args;
mod cli_role_args;
mod cli_subcommands;
mod cli_wave4_args;
mod cli_wave5_args;
use cli_args::*;

mod cli_handlers;

fn extract_explicit_config_arg(raw_args: &[String]) -> Option<std::path::PathBuf> {
    let mut iter = raw_args.iter();
    while let Some(tok) = iter.next() {
        if tok == "--" {
            break;
        }
        if tok == "--config" || tok == "-c" {
            if let Some(val) = iter.next() {
                if !val.trim().is_empty() {
                    return Some(std::path::PathBuf::from(val));
                }
            }
        } else if let Some(val) = tok
            .strip_prefix("--config=")
            .or_else(|| tok.strip_prefix("-c="))
        {
            if !val.trim().is_empty() {
                return Some(std::path::PathBuf::from(val));
            }
        }
    }
    None
}

fn cli_misroute_hint(raw_args: &[String]) -> Option<&'static str> {
    let first = raw_args.first().map(String::as_str)?;
    let second = raw_args.get(1).map(String::as_str).unwrap_or("");
    match (first, second) {
        ("feedback", "evolution" | "scorecard" | "evolution-report") | ("evolution", _) => {
            Some("请改用 `agent-body body evolution --window 14d --features`（或别名 `agent-body body scorecard`）")
        }
        ("feedback", "issue-signals" | "issue-candidates") | ("issue-candidates", _) => {
            Some("请改用 `agent-body body issue-candidates --window 14d --json`")
        }
        ("setup", _) => {
            Some("请改用 `agent-body init --help`（或 `agent-body init --profile core --dry-run` 预览初始化）")
        }
        ("client", _) => {
            Some("请改用 `agent-body init --client <claude|cursor|codex|antigravity> --dry-run` 或 `agent-body body status`")
        }
        ("body", "role") => Some("`role` 为顶层命令，请改用 `agent-body role --help`"),
        ("body", "anti-entropy") | ("anti-entropy", _) => {
            Some("请改用 `agent-body feedback anti-entropy --help`（支持 `--dry-run` / `--repair` / `--json`）")
        }
        ("body", "probes") => {
            Some("请改用 `agent-body feedback probes --help`（或 `agent-body body vitals --json` 查看运行态体征）")
        }
        ("body", "evolution" | "scorecard" | "feature-scorecard")
            if raw_args.iter().any(|a| a == "--format" || a.starts_with("--format=")) =>
        {
            Some("`body evolution` 不支持 `--format`，请改用 `--json`（如 `agent-body body evolution --window 14d --json`）")
        }
        ("body", "issue-candidates" | "issue-draft")
            if raw_args.iter().any(|a| a == "--format" || a.starts_with("--format=")) =>
        {
            Some("请改用 `--json` 替代 `--format`（如 `agent-body body issue-candidates --window 14d --json`）")
        }
        ("body", "evolution-export" | "ab-report")
            if raw_args.iter().any(|a| a == "--days" || a.starts_with("--days=")) =>
        {
            Some("请改用 `--window <N>d` 替代 `--days`（如 `--window 14d`）")
        }
        ("body", "session")
            if raw_args.get(2).map(String::as_str).is_some_and(|s| s.starts_with('-') && s != "--help" && s != "-h") =>
        {
            Some("`body session` 需要子命令，请运行 `agent-body body session --help` 或顶层 `agent-body sessions --help`")
        }
        ("env", "gc") => Some("请改用 `agent-body gc --help`"),
        ("cluster", _) => Some("请改用 `agent-body mesh --help`"),
        ("storage", "cold-export") => Some("请改用 `agent-body storage export --cold --help`"),
        _ => None,
    }
}

fn main() -> Result<()> {
    #[cfg(unix)]
    // SAFETY: Resetting SIGPIPE (13) to SIG_DFL (0) at single-threaded process startup
    // is POSIX-defined and prevents broken-pipe panics when stdout is piped (e.g. `| head`).
    unsafe {
        extern "C" {
            fn signal(sig: i32, handler: usize) -> usize;
        }
        signal(13, 0);
    }

    // 单二进制多调用 Shell Shim 极速入口（argv[0] 为 git/docker/psql/cargo/curl 时接管，正常 agent-body 零开销跳过）
    if let Some(exit_code) = agent_body::hooks::try_dispatch_argv0_shim() {
        std::process::exit(exit_code);
    }

    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            if !matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp
                    | clap::error::ErrorKind::DisplayVersion
                    | clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) {
                let raw_args: Vec<String> = std::env::args().skip(1).collect();
                if let Some(cfg_path) = extract_explicit_config_arg(&raw_args) {
                    agent_body::config::set_process_config_path(Some(&cfg_path));
                }
                let skel = agent_body::feedback::issue_flywheel::extract_cli_arg_skeleton(&raw_args);
                agent_body::feedback::issue_flywheel::record_friction_signal_best_effort(
                    "dx_contract_ambiguity",
                    "cli",
                    "cli_parse",
                    "cli_arg_error",
                    &skel,
                );
                if let Some(hint) = cli_misroute_hint(&raw_args) {
                    eprintln!("💡 提示: {hint}");
                }
            }
            e.exit();
        }
    };
    if matches!(cli.command, Commands::Daemon) {
        let _configured = agent_body::platform::configure_glibc_allocator_for_daemon();
    }
    if let Some(cfg_path) = cli.config.as_deref() {
        agent_body::config::set_process_config_path(Some(cfg_path));
    }
    if let Commands::Init {
        profile,
        client,
        out_dir,
        dry_run,
        force,
        json,
    } = &cli.command
    {
        let env_cfg = std::env::var("AGENT_BODY_CONFIG").ok();
        let resolved_init_cfg = agent_body::config::resolve_config_path_with(
            cli.config.as_deref(),
            env_cfg.as_deref(),
        );
        let init_cfg = match std::fs::metadata(&resolved_init_cfg) {
            Ok(_) => Config::load_readonly_or_default(Some(&resolved_init_cfg))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => {
                return Err(anyhow::Error::new(e).context(format!(
                    "访问配置文件失败 (可能是权限不足): {}",
                    resolved_init_cfg.display()
                )));
            }
        };
        return cli_handlers::ops::handle_init(
            &init_cfg,
            cli.config.as_deref(),
            cli_handlers::ops::InitOptions {
                profile,
                client: client.as_deref(),
                out_dir: out_dir.as_deref(),
                dry_run: *dry_run,
                force: *force,
                json: *json,
            },
        );
    }
    if let Commands::Uninstall {
        client,
        out_dir,
        purge_data,
        dry_run,
        json,
    } = &cli.command
    {
        let clients = agent_body::hooks::client_uninstall::parse_uninstall_clients(client)?;
        let (config_path, data_dir) =
            agent_body::hooks::client_uninstall::resolve_uninstall_paths(cli.config.as_deref());
        let report = agent_body::hooks::client_uninstall::run_uninstall(
            &agent_body::hooks::client_uninstall::UninstallOptions {
                clients,
                out_dir: out_dir.clone(),
                purge_data: *purge_data,
                dry_run: *dry_run,
                data_dir,
                config_path,
            },
        )?;
        if *json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!(
                "{}",
                agent_body::hooks::client_uninstall::format_uninstall_report(&report)
            );
        }
        return Ok(());
    }
    if let Commands::Shim { action } = &cli.command {
        match action {
            ShimCommands::Install {
                dir,
                commands,
                dry_run,
                force,
                json,
            } => {
                let shim_dir = dir
                    .clone()
                    .unwrap_or_else(|| agent_body::hooks::default_shim_dir(cli.config.as_deref()));
                let report = agent_body::hooks::install_shims(
                    &agent_body::hooks::ShimInstallOptions {
                        shim_dir: Some(shim_dir),
                        commands: commands.clone(),
                        binary_path: None,
                        dry_run: *dry_run,
                        force: *force,
                    },
                )?;
                if *json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    print!("{}", agent_body::hooks::format_install_report(&report));
                }
            }
            ShimCommands::Status { dir, json } => {
                let shim_dir = dir
                    .clone()
                    .unwrap_or_else(|| agent_body::hooks::default_shim_dir(cli.config.as_deref()));
                let path_env = std::env::var("PATH").unwrap_or_default();
                let report = agent_body::hooks::shim_status(&shim_dir, &path_env);
                if *json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    print!("{}", agent_body::hooks::format_status_report(&report));
                }
            }
            ShimCommands::Uninstall { dir, dry_run, json } => {
                let shim_dir = dir
                    .clone()
                    .unwrap_or_else(|| agent_body::hooks::default_shim_dir(cli.config.as_deref()));
                let report = agent_body::hooks::uninstall_shims(&shim_dir, *dry_run)?;
                if *json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    print!("{}", agent_body::hooks::format_uninstall_report(&report));
                }
            }
        }
        return Ok(());
    }
    if let Commands::Hooks {
        action:
            HooksCommands::Outline {
                path,
                max_items,
                after_line,
                max_bytes,
                json,
            },
    } = &cli.command
    {
        return agent_body::hooks::bridge::handle_cli_outline(
            path,
            *max_items,
            *after_line,
            *max_bytes,
            *json,
        );
    }
    if let Commands::Skill {
        action: SkillCommands::GeneValidate { path, json },
    } = &cli.command
    {
        let manifest_path =
            agent_body::ecosystem::gene_pack::GenePackManifest::resolve_manifest_path(path)?;
        let pack = agent_body::ecosystem::gene_pack::GenePackManifest::from_path(&manifest_path)?;
        let digest = pack.manifest_sha256()?;
        if *json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "valid": true,
                    "pack_id": pack.pack.id,
                    "name": pack.pack.name,
                    "version": pack.pack.version,
                    "domain": pack.pack.domain,
                    "manifest_sha256": digest,
                    "sense_projectors": pack.sense_projectors.len(),
                    "domain_guards": pack.domain_guards.len(),
                    "compensators": pack.compensators.len(),
                    "outcome_verifiers": pack.outcome_verifiers.len(),
                }))?
            );
        } else {
            println!(
                "✅ 基因包 `{}` (v{}, domain={}) 契约校验通过 | sha256={}\n   槽位统计: projectors={} | guards={} | compensators={} | verifiers={}",
                pack.pack.id,
                pack.pack.version,
                pack.pack.domain,
                digest,
                pack.sense_projectors.len(),
                pack.domain_guards.len(),
                pack.compensators.len(),
                pack.outcome_verifiers.len()
            );
        }
        return Ok(());
    }

    // Issue #35：全局未初始化（或已 `uninstall --purge-data`）零写盘守卫。
    // 在 `Storage::from_config` 之前拦截，杜绝任何入口隐式重建 `~/.agent-body/`（含自定义 `AGENT_BODY_CONFIG` 但尚未 `init` 建库的场景）。
    let (guard_config_path, guard_data_dir) =
        agent_body::hooks::client_uninstall::resolve_uninstall_paths(cli.config.as_deref());
    let (loaded_cfg_opt, guard_missing_path) = match std::fs::metadata(&guard_config_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            (None, Some(guard_config_path.clone()))
        }
        Err(e) => {
            return Err(anyhow::Error::new(e).context(format!(
                "访问配置文件失败 (可能是权限不足): {}",
                guard_config_path.display()
            )));
        }
        Ok(_) => {
            let cfg = Config::load_readonly_or_default(cli.config.as_deref())?;
            let storage_ready = if cfg.storage.provider.eq_ignore_ascii_case("sqlite") {
                cfg.db_path.exists()
            } else {
                cfg.data_dir.exists()
            };
            if storage_ready {
                (Some(cfg), None)
            } else {
                let missing = if cfg.storage.provider.eq_ignore_ascii_case("sqlite") {
                    cfg.db_path.clone()
                } else {
                    cfg.data_dir.clone()
                };
                (Some(cfg), Some(missing))
            }
        }
    };
    if let Some(missing_path) = guard_missing_path {
        let preflight_dir = loaded_cfg_opt
            .as_ref()
            .map(|c| c.data_dir.as_path())
            .unwrap_or(guard_data_dir.as_path());
        match &cli.command {
            Commands::Hooks {
                action: HooksCommands::Bridge { event, client },
            } => {
                let bridge_client = client.parse::<agent_body::hooks::BridgeClient>()?;
                return agent_body::hooks::client_uninstall::emit_uninitialized_bridge_passthrough(
                    event,
                    bridge_client,
                );
            }
            Commands::Mcp { .. } => {
                return agent_body::api::mcp::run_uninitialized_stdio_server(&missing_path);
            }
            Commands::Preflight { json } => {
                let report = agent_body::preflight::PreflightChecker::run_all(
                    preflight_dir,
                    loaded_cfg_opt.as_ref(),
                );
                if *json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!("{}", report.format_table());
                }
                if !report.passed_required {
                    std::process::exit(1);
                }
                return Ok(());
            }
            Commands::Hooks {
                action:
                    HooksCommands::Harvest {
                        path,
                        session,
                        latest,
                        compact_only,
                        window,
                        min_raw_bytes,
                        client,
                        out,
                        json,
                        ..
                    },
            } if path.is_some() => {
                let cfg_fallback = loaded_cfg_opt.unwrap_or_default();
                let opts = agent_body::hooks::HarvestOptions {
                    path: path.clone(),
                    session: session.clone(),
                    latest: *latest,
                    compact_only: *compact_only,
                    window: window.clone(),
                    min_raw_bytes: *min_raw_bytes,
                    include_audit: false,
                    client: client.clone(),
                    out: out.clone(),
                    json: *json,
                };
                return agent_body::hooks::bridge::handle_cli_harvest(&opts, &cfg_fallback, false);
            }
            _ => {
                if loaded_cfg_opt.is_some() {
                    eprintln!(
                        "Agent Body 尚未完成目标存储初始化（已检测到配置 {}，但未找到 {}），未创建任何状态目录。若刚修改了 data_dir/db_path，请重新运行 `agent-body init` 完成新目录建库（如需保留旧数据请先迁移原 body.db）。",
                        guard_config_path.display(),
                        missing_path.display()
                    );
                } else {
                    eprintln!(
                        "Agent Body 尚未初始化（未找到 {}），未创建任何状态目录。请先运行 `agent-body init` 完成初始化；如已卸载，请同时移除客户端配置中的残留引用。",
                        missing_path.display()
                    );
                }
                std::process::exit(1);
            }
        }
    }
    let cfg = match loaded_cfg_opt {
        Some(c) => c,
        None => Config::load_readonly_or_default(cli.config.as_deref())?,
    };
    agent_body::config::set_process_effective_config(&cfg);

    // 极速零 DB 快路径：distill 包装器与 hooks bridge 无 DB 事件不打开 SQLite
    match &cli.command {
        Commands::Distill {
            kind,
            max_lines,
            max_bytes,
            shell,
            cmd,
        } => {
            let code = agent_body::hooks::run_distill_cli(
                kind,
                *max_lines,
                *max_bytes,
                shell.as_deref(),
                cmd,
            )?;
            if code != 0 {
                std::process::exit(code);
            }
            return Ok(());
        }
        Commands::Hooks {
            action: HooksCommands::Bridge { event, client },
        } => {
            let bridge_client = client.parse::<agent_body::hooks::BridgeClient>()?;
            return agent_body::hooks::bridge::handle_cli_bridge_for_client(
                event,
                bridge_client,
                &cfg,
            );
        }
        Commands::Hooks {
            action:
                HooksCommands::Outline {
                    path,
                    max_items,
                    after_line,
                    max_bytes,
                    json,
                },
        } => {
            return agent_body::hooks::bridge::handle_cli_outline(
                path,
                *max_items,
                *after_line,
                *max_bytes,
                *json,
            );
        }
        Commands::Hooks {
            action:
                HooksCommands::ReadLedger {
                    conversation_id,
                    cross_session,
                    clear,
                    prune_stale,
                    stale_reason,
                    json,
                },
        } => {
            return agent_body::hooks::bridge::handle_cli_read_ledger_with_reason(
                conversation_id.as_deref(),
                *cross_session,
                *clear,
                *prune_stale,
                stale_reason.as_deref(),
                *json,
            );
        }
        Commands::Hooks {
            action:
                HooksCommands::TokenAudit {
                    path,
                    session,
                    latest,
                    compact_only,
                    no_cache,
                    json,
                    client,
                    sovereign,
                },
        } => {
            let opts = agent_body::hooks::TokenAuditOptions {
                path: path.clone(),
                session: session.clone(),
                latest: *latest,
                compact_only: *compact_only,
                no_cache: *no_cache,
                json: *json,
                client: client.clone(),
                sovereign: *sovereign,
            };
            return agent_body::hooks::bridge::handle_cli_token_audit(&opts, &cfg);
        }
        Commands::Hooks {
            action:
                HooksCommands::ReplayBench {
                    path,
                    session,
                    latest,
                    compact_only,
                    context_window,
                    client,
                    json,
                },
        } => {
            let opts = agent_body::hooks::ReplayBenchOptions {
                path: path.clone(),
                session: session.clone(),
                latest: *latest,
                compact_only: *compact_only,
                context_window: *context_window,
                client: client.clone(),
                json: *json,
            };
            return agent_body::hooks::bridge::handle_cli_replay_bench(&opts, &cfg);
        }
        Commands::Hooks {
            action:
                HooksCommands::Harvest {
                    path,
                    session,
                    latest,
                    compact_only,
                    window,
                    min_raw_bytes,
                    include_audit,
                    client,
                    out,
                    json,
                },
        } => {
            let opts = agent_body::hooks::HarvestOptions {
                path: path.clone(),
                session: session.clone(),
                latest: *latest,
                compact_only: *compact_only,
                window: window.clone(),
                min_raw_bytes: *min_raw_bytes,
                include_audit: *include_audit,
                client: client.clone(),
                out: out.clone(),
                json: *json,
            };
            return agent_body::hooks::bridge::handle_cli_harvest(&opts, &cfg, true);
        }
        Commands::Storage {
            action:
                StorageCommands::Restore {
                    input,
                    target_dir,
                    json,
                },
        } => {
            return cli_handlers::ops_storage::handle_storage_restore(
                input,
                target_dir.as_deref(),
                &cfg,
                *json,
            );
        }
        _ => {}
    }

    let _identity_scope = agent_body::body::enter_identity_scope(
        agent_body::body::agent_identity::resolve_for_client(&cfg.identity, "cli"),
    );
    let storage = Storage::from_config(&cfg)?;
    let audit_storage = storage.clone();
    let cli_t0 = std::time::Instant::now();
    let cli_cmd_name = cli_command_label(&cli.command);
    let skip_cli_audit = matches!(
        cli.command,
        Commands::Mcp { .. }
            | Commands::Daemon
            | Commands::Web { .. }
            | Commands::Tui { .. }
            | Commands::Bench { .. }
            | Commands::Demo { .. }
            | Commands::Storage {
                action: StorageCommands::Projections { .. },
            }
    );

    let exec_res: Result<()> = (|| -> Result<()> {
        cli_handlers::dispatch(cli.command, &cfg, storage)?;
        Ok(())
    })();

    if !skip_cli_audit {
        let outcome = if exec_res.is_ok() { "success" } else { "failed" };
        agent_body::audit::AuditLogger::record_best_effort(
            &audit_storage,
            agent_body::audit::AuditEventInput::in_agent("cli", "cli_command", cli_cmd_name)
                .with_target("command", cli_cmd_name)
                .with_outcome(outcome)
                .with_elapsed_us(cli_t0.elapsed().as_micros() as i64)
                .with_delta(serde_json::json!({
                    "ok": exec_res.is_ok(),
                    "error": exec_res.as_ref().err().map(|e| e.to_string()),
                })),
        );
    }

    exec_res
}

fn cli_command_label(cmd: &Commands) -> &'static str {
    match cmd {
        Commands::Init { .. } => "init",
        Commands::Uninstall { .. } => "uninstall",
        Commands::Status => "status",
        Commands::Tui { .. } => "tui",
        Commands::Brief { .. } => "brief",
        Commands::Place { .. } => "place",
        Commands::Asset { .. } => "asset",
        Commands::Env { .. } => "env",
        Commands::Fact { .. } => "fact",
        Commands::Memory { .. } => "memory",
        Commands::Links { .. } => "links",
        Commands::Changes { .. } => "changes",
        Commands::Close { .. } => "close",
        Commands::Gc { .. } => "gc",
        Commands::Mcp { .. } => "mcp",
        Commands::Daemon => "daemon",
        Commands::Preflight { .. } => "preflight",
        Commands::Web { .. } => "web",
        Commands::Hooks { .. } => "hooks",
        Commands::Distill { .. } => "distill",
        Commands::Storage { .. } => "storage",
        Commands::Coordination { .. } => "coordination",
        Commands::Analytics { .. } => "analytics",
        Commands::McpCatalog { .. } => "mcp-catalog",
        Commands::Skill { .. } => "skill",
        Commands::Service { .. } => "service",
        Commands::Mesh { .. } => "mesh",
        Commands::Platform { .. } => "platform",
        Commands::Demo { .. } => "demo",
        Commands::Bench { .. } => "bench",
        Commands::Feedback { .. } => "feedback",
        Commands::Audit { .. } => "audit",
        Commands::Body { .. } => "body",
        Commands::Shim { .. } => "shim",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_1to1_mcp_subcommands_parse() {
        std::thread::Builder::new()
            .name("cli-parse-test".to_string())
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
        assert!(Cli::try_parse_from(["agent-body", "asset", "register", "--path", "/root/new/tmp/a.py", "--type", "script"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "pre", "--tool-name", "bind_port", "--args", "{\"port\":8080}"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "post", "--tool-name", "write_file", "--args", "{\"path\":\"/tmp/a\"}"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "bridge", "pre_invocation"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "bridge", "pre_tool", "--client", "claude"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "outline", "src/main.rs", "--after-line", "100"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "read-ledger", "conv-1", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "token-audit", "--latest", "3", "--no-cache", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "hooks", "replay-bench", "--latest", "3", "--context-window", "200000", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "distill", "--kind", "build_test", "--max-lines", "80", "--shell", "cargo test"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "coordination", "acquire", "-t", "port", "-i", "9090"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "storage", "projections", "rebuild", "--projection", "all", "--apply", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "storage", "projections", "check", "--projection", "audit", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "analytics", "heatmap", "--days", "7"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "analytics", "trend", "--metric", "assets", "--days", "14"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "analytics", "export", "--table", "assets", "--output-path", "/root/new/tmp/a.parquet"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "close", "sess-1", "--dry-run"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "mcp-catalog", "scan"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "skill", "route", "PostgreSQL调优", "--budget-tokens", "500"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "service", "bootstrap"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "coordination", "wait", "-t", "port", "-i", "8080"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "coordination", "deadlock"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "mesh", "port", "8080"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "mesh", "acquire", "--peer", "http://10.0.0.2:8756", "-t", "port", "-i", "9000"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "platform", "ports"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "demo", "run", "scene-1"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "feedback", "list"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "feedback", "sync"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "feedback", "reconcile"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "feedback", "probes", "--auto-heal"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "brief"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "brief", "--query", "postgres", "--budget-tokens", "1200"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "brief", "--legacy"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "audit", "query", "--domain", "OUT_OF_AGENT"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "audit", "summary", "--window", "7d"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "audit", "evolve", "--auto-feedback"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "audit", "verify", "--reconcile-projection", "--projection-limit", "500"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "perf-snapshot", "--label", "gold", "--set-baseline"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "perf-report", "--vs-baseline", "true"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "perf-awr", "--vs-baseline", "true"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "tool-stats", "--top-n", "5"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "statements", "--top-n", "5"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "perf-tune"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "manifest"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "vitals"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "sessions"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "sessions", "--ttl-secs", "120", "--limit", "20", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "place", "suggest", "-t", "script", "-n", "demo", "--intent", "test"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "place", "rules"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "place", "learn"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "env", "show"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "env", "port", "8080"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "memory", "audit"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "links", "audit"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "links", "graph"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "changes", "--since", "2026-11-15T00:00:00"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "gc", "--max-age-hours", "72"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "bench", "report"]).is_ok());

        // 验证 Clap 4 布尔标志支持显式 false 与隐式 true 写法
        let c1 = Cli::try_parse_from(["agent-body", "memory", "search", "pg", "--hybrid=false"]).expect("hybrid=false");
        assert!(matches!(c1.command, Commands::Memory { action: MemoryCommands::Search { hybrid: false, .. } }));
        // require_equals: 防止 `--hybrid` 吞掉后续位置参数；空格写法 `--hybrid false` 必须被拒绝，显式 false 仅支持 `--hybrid=false`
        assert!(Cli::try_parse_from(["agent-body", "memory", "search", "pg", "--hybrid", "false"]).is_err());
        let c2 = Cli::try_parse_from(["agent-body", "memory", "search", "--hybrid", "pg"]).expect("hybrid before query");
        assert!(matches!(c2.command, Commands::Memory { action: MemoryCommands::Search { hybrid: true, .. } }));
        let c3 = Cli::try_parse_from(["agent-body", "memory", "search", "pg", "--hybrid"]).expect("hybrid implicit true");
        assert!(matches!(c3.command, Commands::Memory { action: MemoryCommands::Search { hybrid: true, .. } }));
        let c4 = Cli::try_parse_from(["agent-body", "close", "s1", "--clean-temp=false"]).expect("clean-temp=false");
        assert!(matches!(c4.command, Commands::Close { clean_temp: false, .. }));
        assert!(Cli::try_parse_from(["agent-body", "memory", "digest", "--limit", "10", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "uninstall", "--client", "all", "--out-dir", ".", "--purge-data", "--dry-run", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "shim", "install", "--commands", "git,docker", "--dry-run", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "shim", "status", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "shim", "uninstall", "--dry-run", "--json"]).is_ok());

        // Wave N3c Slice 1: body branches (list / --gc / --restore / --restore --confirm)
        let b_list = Cli::try_parse_from(["agent-body", "body", "branches", "--json"]).expect("branches list");
        assert!(matches!(
            b_list.command,
            Commands::Body { action: BodyCommands::Branches { restore: None, confirm: false, gc: false, json: true, .. } }
        ));
        let b_gc = Cli::try_parse_from(["agent-body", "body", "branches", "--gc"]).expect("branches gc");
        assert!(matches!(
            b_gc.command,
            Commands::Body { action: BodyCommands::Branches { restore: None, confirm: false, gc: true, .. } }
        ));
        let b_preview = Cli::try_parse_from(["agent-body", "body", "branches", "--restore", "br-demo-1"]).expect("branches preview");
        assert!(matches!(
            b_preview.command,
            Commands::Body { action: BodyCommands::Branches { restore: Some(ref id), confirm: false, gc: false, .. } } if id == "br-demo-1"
        ));
        let b_confirm = Cli::try_parse_from(["agent-body", "body", "branches", "--restore", "br-demo-1", "--confirm", "--branch-dir", "/tmp/br"]).expect("branches confirm");
        assert!(matches!(
            b_confirm.command,
            Commands::Body { action: BodyCommands::Branches { restore: Some(ref id), confirm: true, gc: false, branch_dir: Some(_), .. } } if id == "br-demo-1"
        ));
        assert!(Cli::try_parse_from(["agent-body", "body", "emp", "init", "--tenant", "acme", "--role-family", "pg-dba", "--name", "demo"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "emp", "report", "deid:acme:pg-dba:001", "--cadence", "weekly", "--format", "html", "--narrative"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "scorecard", "--days", "14", "--features"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "feature-scorecard", "--days", "7"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "issue-candidates", "--days", "14", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["agent-body", "body", "session", "reclaim", "s1", "--json"]).is_ok());
        assert!(cli_misroute_hint(&["feedback".into(), "evolution".into()]).is_some());
        assert!(cli_misroute_hint(&["feedback".into(), "issue-candidates".into()]).is_some());
        assert!(cli_misroute_hint(&["env".into(), "gc".into()]).is_some());
        assert!(cli_misroute_hint(&["cluster".into(), "--help".into()]).is_some());
        assert!(cli_misroute_hint(&["storage".into(), "cold-export".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "role".into(), "--help".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "evolution".into(), "--format".into(), "json".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "session".into(), "--json".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "session".into(), "reclaim".into(), "s1".into(), "--json".into()]).is_none());
        assert!(cli_misroute_hint(&["body".into(), "vitals".into()]).is_none());
        assert!(cli_misroute_hint(&["setup".into(), "--help".into()]).is_some());
        assert!(cli_misroute_hint(&["client".into(), "status".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "issue-candidates".into(), "--format".into(), "json".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "ab-report".into(), "--days".into(), "14".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "anti-entropy".into()]).is_some());
        assert!(cli_misroute_hint(&["anti-entropy".into(), "--json".into()]).is_some());
        assert!(cli_misroute_hint(&["body".into(), "probes".into()]).is_some());
        assert_eq!(
            extract_explicit_config_arg(&["--config".into(), "/tmp/a.toml".into(), "bad".into()]),
            Some(std::path::PathBuf::from("/tmp/a.toml"))
        );
        assert_eq!(
            extract_explicit_config_arg(&["--config=/tmp/b.toml".into()]),
            Some(std::path::PathBuf::from("/tmp/b.toml"))
        );
        assert_eq!(
            extract_explicit_config_arg(&["-c".into(), "/tmp/c.toml".into()]),
            Some(std::path::PathBuf::from("/tmp/c.toml"))
        );
        assert_eq!(
            extract_explicit_config_arg(&["bad".into(), "--".into(), "--config".into(), "/tmp/ignored.toml".into()]),
            None
        );
        assert_eq!(extract_explicit_config_arg(&["bad".into()]), None);
        let bare_err = Cli::try_parse_from(["agent-body"]).err().expect("bare cli shows help");
        assert_eq!(
            bare_err.kind(),
            clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
            })
            .expect("spawn cli parse test thread")
            .join()
            .expect("cli parse test thread panicked");
    }
}
