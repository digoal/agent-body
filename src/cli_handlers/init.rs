use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;

/// `agent-body init` 命令选项（避免长参数列表）
pub(crate) struct InitOptions<'a> {
    pub(crate) profile: &'a str,
    pub(crate) client: Option<&'a str>,
    pub(crate) out_dir: Option<&'a std::path::Path>,
    pub(crate) dry_run: bool,
    pub(crate) force: bool,
    pub(crate) json: bool,
}

/// 一键冷启动初始化：持久化 MCP 档位 + 建库 + 环境预检 + 可选客户端 Hook 生成
pub(crate) fn handle_init(
    cfg: &Config,
    custom_config_path: Option<&std::path::Path>,
    opts: InitOptions<'_>,
) -> Result<()> {
    let InitOptions {
        profile,
        client,
        out_dir,
        dry_run,
        force,
        json,
    } = opts;
    let parsed_profile = agent_body::config::McpToolProfile::parse_str(profile)
        .ok_or_else(|| anyhow::anyhow!("未知 --profile '{}'，支持: core | dev | ops | full", profile))?;
    let client_type = match client.map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")) {
        Some(raw) => Some(raw.parse::<agent_body::hooks::ClientType>()?),
        None => None,
    };
    let current_mode = agent_body::config::RuntimeMode::parse_str(&cfg.runtime.mode)
        .unwrap_or(agent_body::config::RuntimeMode::BodyOnly);
    let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
    let existing_cfg_path =
        agent_body::config::resolve_config_path_with(custom_config_path, ab_env.as_deref());
    let had_existing_config = existing_cfg_path.exists();
    let prev_profile = cfg.runtime.mcp_profile.clone();
    let profile_changed_on_existing = had_existing_config && prev_profile != parsed_profile.as_str();

    let (config_path_display, data_dir, active_cfg, storage_opt) = if dry_run {
        (existing_cfg_path.clone(), cfg.data_dir.clone(), cfg.clone(), None)
    } else {
        let (cfg_path, mut updated_cfg) =
            Config::update_runtime_mode(custom_config_path, current_mode, None, Some(parsed_profile))?;
        updated_cfg.runtime.mcp_profile = parsed_profile.as_str().to_string();
        if !had_existing_config {
            updated_cfg.identity.sign = true;
            updated_cfg.validate()?;
            let toml_str = toml::to_string_pretty(&updated_cfg)?;
            std::fs::write(&cfg_path, toml_str)?;
            agent_body::config::restrict_private_permissions(&cfg_path, false);
            let audit_key_path = std::env::var("AGENT_BODY_AUDIT_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| updated_cfg.data_dir.join("audit_signing.key"));
            agent_body::audit::chain::load_signing_key(&audit_key_path, true)?;
        }
        let storage = Storage::from_config(&updated_cfg)?;
        let ddir = updated_cfg.data_dir.clone();
        let duckdb_path = ddir.join("body.duckdb");
        agent_body::audit::projections::rebuild(
            &storage,
            agent_body::audit::projections::ProjectionSelection {
                duckdb: true,
                ..Default::default()
            },
            true,
            Some(&duckdb_path),
            None,
        )?;
        (cfg_path, ddir, updated_cfg, Some(storage))
    };

    let mut preview_cfg = active_cfg.clone();
    preview_cfg.runtime.mcp_profile = parsed_profile.as_str().to_string();
    let rt_status = agent_body::body::ShadowAbEngine::build_runtime_status(&preview_cfg);
    let preflight = if dry_run && !data_dir.exists() {
        let mut r = agent_body::preflight::PreflightReport::new();
        agent_body::preflight::PreflightChecker::check_procfs(&mut r);
        agent_body::preflight::PreflightChecker::check_inotify(&mut r);
        agent_body::preflight::PreflightChecker::check_sqlite(&mut r);
        r
    } else {
        agent_body::preflight::PreflightChecker::run_all(&data_dir, Some(&preview_cfg))
    };
    if client_type.is_none() && out_dir.is_some() {
        eprintln!("  - [init][WARN] 指定了 --out-dir 但未指定 --client，未生成任何客户端 Hook；请追加 --client <agy|cursor|claude|codex|hermes|git>");
    }
    let hook_res = match client_type {
        Some(ct) => Some(agent_body::hooks::ClientHookGenerator::generate_with_force(ct, out_dir, dry_run, force)?),
        None => None,
    };
    let mcp_snippet = match client_type {
        Some(ct) => agent_body::hooks::client_gen::client_mcp_snippet(ct),
        None => agent_body::hooks::client_gen::default_mcp_snippet(),
    };
    let abs_cfg_flag = custom_config_path.map(|p| {
        let abs = std::fs::canonicalize(p).unwrap_or_else(|_| {
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                std::env::current_dir().map(|c| c.join(p)).unwrap_or_else(|_| p.to_path_buf())
            }
        });
        format!("-c '{}'", abs.to_string_lossy().replace('\'', "'\\''"))
    });
    let cli_prefix = match abs_cfg_flag.as_deref() {
        Some(flag) => format!("agent-body {flag}"),
        None => "agent-body".to_string(),
    };
    let hook_written_path = hook_res
        .as_ref()
        .filter(|_| !dry_run)
        .and_then(|r| r.written_path.clone());
    let hook_template_path = hook_res.as_ref().map(|r| r.relative_path.clone());
    let manifest = storage_opt.as_ref().map(agent_body::body::BodyManifestEngine::build);

    if json {
        let out = serde_json::json!({
            "dry_run": dry_run,
            "mcp_profile": parsed_profile.as_str(),
            "previous_mcp_profile": if profile_changed_on_existing { Some(prev_profile.as_str()) } else { None },
            "mcp_tools_active_count": rt_status["mcp_tools_active_count"],
            "schema_bytes_active": rt_status["schema_bytes_active"],
            "config_path": config_path_display.to_string_lossy(),
            "data_dir": data_dir.to_string_lossy(),
            "db_path": preview_cfg.db_path.to_string_lossy(),
            "audit_signing_enabled": preview_cfg.identity.sign,
            "preflight_passed_required": preflight.passed_required,
            "body_id": manifest.as_ref().map(|m| m.body_id.as_str()),
            "organs_count": manifest.as_ref().map(|m| m.organs.len()).unwrap_or(0),
            "hook_written": hook_written_path.is_some(),
            "hook_path": hook_written_path,
            "hook_template_path": hook_template_path,
            "hook_write_action": hook_res.as_ref().map(|r| r.write_action.as_str()),
            "hook_conflicts": hook_res.as_ref().map(|r| &r.conflicts),
            "hook_backups": hook_res.as_ref().map(|r| &r.backups),
            "mcp_config_hint": mcp_snippet.as_ref().map(|(h, _)| *h),
            "mcp_config_snippet": mcp_snippet.as_ref().map(|(_, s)| s.as_str()),
            "next_steps": [
                format!("{cli_prefix} body manifest"),
                format!("{cli_prefix} preflight"),
                format!("{cli_prefix} mcp")
            ]
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        let mode_label = if dry_run { "Dry-Run 预览 (未落盘)" } else { "已完成冷启动初始化" };
        println!("🚀 Agent Body {}: profile={} ({} 工具, tools_schema {} B)",
            mode_label,
            parsed_profile.as_str(),
            rt_status["mcp_tools_active_count"].as_u64().unwrap_or(10),
            rt_status["schema_bytes_active"].as_u64().unwrap_or(0)
        );
        println!("  - 配置文件: {}", config_path_display.display());
        if profile_changed_on_existing {
            println!(
                "  - [init][WARN] 检测到已有配置，全局 mcp_profile {} '{}' -> '{}'（若仅需为新仓库补装 Hook，可直接运行 `agent-body hooks generate --client <client> --out-dir .`）",
                if dry_run { "将从" } else { "已从" },
                prev_profile,
                parsed_profile.as_str()
            );
        }
        println!("  - 数据目录: {} (DB: {})", data_dir.display(), preview_cfg.db_path.display());
        println!("  - 环境预检: {}", if preflight.passed_required { "PASS (必选依赖全部就绪)" } else { "FAIL (请执行 `agent-body preflight`)" });
        if let Some(m) = &manifest {
            println!("  - 本体身份: {} ({} 大器官在线)", m.body_id, m.organs.len());
        }
        if let Some(res) = &hook_res {
            if let Some(wp) = hook_written_path.as_deref() {
                println!(
                    "  - 客户端 Hook: {} ({}；若在 Git 仓库中按需加入 .gitignore)",
                    wp, res.write_action
                );
                for comp in &res.companion_files {
                    let note = if comp.relative_path.ends_with("body_claude_bridge.py") {
                        "；原生 Rust bridge 不可用时的 fallback 脚本"
                    } else {
                        ""
                    };
                    if let Some(cp) = &comp.written_path {
                        println!("      + 配套文件: {} ({}{})", cp, comp.write_action, note);
                    } else if !comp.write_action.is_empty() && out_dir.is_some() {
                        println!("      + 配套文件: {} ({}{})", comp.relative_path, comp.write_action, note);
                    }
                }
            } else if out_dir.is_some() {
                println!(
                    "  - 客户端 Hook: {} ({})",
                    res.relative_path, res.write_action
                );
                for comp in &res.companion_files {
                    if !comp.write_action.is_empty() {
                        println!("      + 配套文件: {} ({})", comp.relative_path, comp.write_action);
                    }
                }
            } else {
                println!(
                    "  - 客户端 Hook: 未落盘 (默认不侵入工作区；如需在当前项目写入 {} 及配套护栏脚本，请追加 --out-dir .)",
                    res.relative_path
                );
            }
            for c in &res.conflicts {
                println!("  - ⚠️ 冲突提示: {}", c);
            }
            for b in &res.backups {
                println!("  - 💾 已备份原文件: {}", b);
            }
            if !dry_run {
                let mut written_files: Vec<String> = Vec::new();
                if let Some(wp) = hook_written_path.as_deref() {
                    written_files.push(wp.to_string());
                }
                for comp in &res.companion_files {
                    if let Some(cp) = &comp.written_path {
                        written_files.push(cp.clone());
                    }
                }
                let tracked = agent_body::hooks::client_gen::detect_git_tracked_files(out_dir, &written_files);
                if !tracked.is_empty() {
                    println!(
                        "  - ⚠️ 以下已被 Git 跟踪的文件已写入托管区块，提交前请确认是否保留: {}",
                        tracked.join(", ")
                    );
                }
                if written_files.iter().any(|p| p.ends_with(".claude/settings.local.json")) {
                    println!("  - 💡 `.claude/settings.local.json` 与 `.claude/hooks/` 含本机绝对路径及桥接脚本，建议加入 `.gitignore`（切勿提交至团队仓库）；`agent-body memory digest` 生成的 `.agent-body/` 亦建议忽略");
                }
                if let Some(rc_path) = written_files.iter().find(|p| p.ends_with(".ripgreprc")) {
                    let abs_rc = std::fs::canonicalize(rc_path)
                        .unwrap_or_else(|_| std::path::PathBuf::from(rc_path));
                    println!(
                        "  - 💡 启用仓库 `.ripgreprc` 请设置环境变量: export RIPGREP_CONFIG_PATH=\"{}\"（`rg` 默认不自动读取当前目录 `.ripgreprc`）",
                        abs_rc.display()
                    );
                }
                if let Some(wp) = hook_written_path.as_deref() {
                    if wp.ends_with(".gemini/config/hooks.json") {
                        let home_hooks = std::env::var_os("HOME")
                            .map(|h| std::path::PathBuf::from(h).join(".gemini/config/hooks.json"));
                        if home_hooks.as_deref() != Some(std::path::Path::new(wp)) {
                            println!("  - 💡 注意: AGY CLI 全局 Hook 从 ~/.gemini/config/hooks.json 加载；若需全局生效请使用 `--out-dir ~`");
                        }
                    } else if wp.ends_with("AGENTS.md") || wp.ends_with(".hermes/agent-body-rules.md") {
                        println!("  - 💡 注意: 当前客户端仅生成了规则与桥接脚本，不会自动修改客户端全局 Hook 配置；如需启用 Hook 请按客户端版本手工注册（详见 docs/manual/09-hooks-integration.md）");
                    }
                }
            }
        }
        if let Some((hint, snippet)) = mcp_snippet {
            println!("  - MCP 接入片段 ({}):", hint);
            for line in snippet.lines() {
                println!("      {}", line);
            }
        }
        println!("  - 下一步: `{cli_prefix} body manifest` / 在客户端挂载 `{cli_prefix} mcp` / 运行 `{cli_prefix} memory digest` 查看只读记忆账本");
    }

    if !preflight.passed_required {
        anyhow::bail!("preflight required checks failed; run `agent-body preflight` for details");
    }
    Ok(())
}
