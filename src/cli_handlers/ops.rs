use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_ops(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    match cmd {
        Commands::Storage { action } => {
            super::ops_storage::handle_storage(action, cfg, storage)?;
        }

        Commands::Coordination { action } => {
            super::ops_storage::handle_coordination(action, cfg, storage)?;
        }

        Commands::Uninstall { .. } => {
            anyhow::bail!("uninstall 应由 main 入口在初始化配置前直接执行");
        }

        Commands::Shim { .. } => {
            anyhow::bail!("shim 应由 main 入口在初始化配置前零 DB 直接执行");
        }

        Commands::Init {
            profile,
            client,
            out_dir,
            dry_run,
            force,
            json,
        } => {
            handle_init(
                cfg,
                None,
                InitOptions {
                    profile: &profile,
                    client: client.as_deref(),
                    out_dir: out_dir.as_deref(),
                    dry_run,
                    force,
                    json,
                },
            )?;
        }

        Commands::Preflight { json } => {
            let report = agent_body::preflight::PreflightChecker::run_all(&cfg.data_dir, Some(cfg));
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("{}", report.format_table());
            }
            if !report.passed_required {
                std::process::exit(1);
            }
        }

        Commands::Web { host, port, auth_token } => {
            let web_host = host.unwrap_or_else(|| cfg.web.host.clone());
            let web_port = port.unwrap_or(cfg.web.port);
            let token = auth_token.or_else(|| cfg.web.auth_token.clone());

            let web_config = agent_body::web::WebConfig {
                host: web_host,
                port: web_port,
                auth_token: token,
            };

            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async {
                let web_server = agent_body::web::WebServer::from_storage(web_config, storage.clone());
                web_server.run().await
            })?;
        }

        Commands::Hooks { action } => {
            match action {
                HooksCommands::Generate { client, out_dir, dry_run, force } => {
                    use agent_body::hooks::{ClientHookGenerator, ClientType};
                    let client_type = client.parse::<ClientType>()?;
                    let res = ClientHookGenerator::generate_with_force(client_type, out_dir.as_deref(), dry_run, force)?;

                    let banner_title = if res.write_action == "skipped_conflict" {
                        "Agent 客户端 Hook 跳过冲突（未覆盖）"
                    } else if res.is_dry_run {
                        "Agent 客户端 Hook 预览完成 (Dry-Run)"
                    } else {
                        "Agent 客户端 Hook 自动化生成成功"
                    };
                    println!("╔══════════════════════════════════════════════════════════════════════════════════════════╗");
                    println!("║                   {:<68} ║", banner_title);
                    println!("╠══════════════════════════════════════════════════════════════════════════════════════════╣");
                    println!("║ 客户端类型:   {:<75} ║", res.client);
                    println!("║ 推荐相对路径: {:<75} ║", res.relative_path);
                    println!("║ 是否可执行:   {:<75} ║", if res.executable { "是 (0o755)" } else { "否 (普通文本规则)" });
                    println!("║ 执行模式:     {:<75} ║", if res.is_dry_run { "Dry-Run 预览 (未写盘)" } else { "非破坏式安全写入" });
                    if let Some(ref path) = res.written_path {
                        println!("║ 落地物理路径: {} ({:<12}) ║", path, res.write_action);
                    } else if !res.write_action.is_empty() {
                        println!("║ 主文件状态:   {:<75} ║", res.write_action);
                    }
                    for comp in &res.companion_files {
                        let comp_display = comp.written_path.as_deref().unwrap_or(&comp.relative_path);
                        println!("║ 配套脚本路径: {} ({}) ║", comp_display, comp.write_action);
                    }
                    println!("╚══════════════════════════════════════════════════════════════════════════════════════════╝");
                    if !res.conflicts.is_empty() {
                        println!("\n[Hooks][冲突提示]");
                        for c in &res.conflicts {
                            println!("  - {}", c);
                        }
                    }
                    if !res.backups.is_empty() {
                        println!("\n[Hooks][已备份]");
                        for b in &res.backups {
                            println!("  - {}", b);
                        }
                    }
                    println!("\n--- 生成内容预览 ---\n{}", res.content);
                }
                HooksCommands::Pre { tool_name, args } => {
                    let parsed_args: serde_json::Value = serde_json::from_str(&args)
                        .map_err(|e| anyhow::anyhow!("hooks pre --args 非法 JSON: {}", e))?;
                    let engine = agent_body::api::hooks::AgentHookEngine::new(storage);
                    let res = engine.pre_tool_call(&tool_name, &parsed_args);
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                HooksCommands::Post { tool_name, args, success, error_output } => {
                    let parsed_args: serde_json::Value = serde_json::from_str(&args)
                        .map_err(|e| anyhow::anyhow!("hooks post --args 非法 JSON: {}", e))?;
                    let engine = agent_body::api::hooks::AgentHookEngine::new(storage);
                    let res = engine.post_tool_call_with_error(&tool_name, &parsed_args, success, error_output.as_deref());
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                HooksCommands::Bridge { event, client } => {
                    use std::io::Read;
                    let mut raw_stdin = String::new();
                    if let Err(e) = std::io::stdin().read_to_string(&mut raw_stdin) {
                        eprintln!("[HooksBridge][WARN] 读取 stdin 失败: {}", e);
                    }
                    let bridge_client = client.parse::<agent_body::hooks::BridgeClient>()?;
                    let out = agent_body::hooks::bridge::handle_bridge_with_storage_for_client(
                        &event,
                        bridge_client,
                        &raw_stdin,
                        cfg,
                        &storage,
                    )?;
                    println!("{}", serde_json::to_string(&out)?);
                }
                HooksCommands::Outline {
                    path,
                    max_items,
                    after_line,
                    max_bytes,
                    json,
                } => {
                    agent_body::hooks::bridge::handle_cli_outline(
                        &path,
                        max_items,
                        after_line,
                        max_bytes,
                        json,
                    )?;
                }
                HooksCommands::ReadLedger {
                    conversation_id,
                    cross_session,
                    clear,
                    prune_stale,
                    stale_reason,
                    json,
                } => {
                    agent_body::hooks::bridge::handle_cli_read_ledger_with_reason(
                        conversation_id.as_deref(),
                        cross_session,
                        clear,
                        prune_stale,
                        stale_reason.as_deref(),
                        json,
                    )?;
                }
                HooksCommands::TokenAudit {
                    path,
                    session,
                    latest,
                    compact_only,
                    no_cache,
                    json,
                    client,
                    sovereign,
                } => {
                    let opts = agent_body::hooks::TokenAuditOptions {
                        path,
                        session,
                        latest,
                        compact_only,
                        no_cache,
                        json,
                        client,
                        sovereign,
                    };
                    agent_body::hooks::bridge::handle_cli_token_audit(&opts, cfg)?;
                }
                HooksCommands::ReplayBench {
                    path,
                    session,
                    latest,
                    compact_only,
                    context_window,
                    client,
                    json,
                } => {
                    let opts = agent_body::hooks::ReplayBenchOptions {
                        path,
                        session,
                        latest,
                        compact_only,
                        context_window,
                        client,
                        json,
                    };
                    agent_body::hooks::bridge::handle_cli_replay_bench(&opts, cfg)?;
                }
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
                } => {
                    let opts = agent_body::hooks::HarvestOptions {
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
                    };
                    agent_body::hooks::bridge::handle_cli_harvest(&opts, cfg, true)?;
                }
            }
        }

        Commands::Distill {
            kind,
            max_lines,
            max_bytes,
            shell,
            cmd,
        } => {
            let code = agent_body::hooks::run_distill_cli(
                &kind,
                max_lines,
                max_bytes,
                shell.as_deref(),
                &cmd,
            )?;
            if code != 0 {
                std::process::exit(code);
            }
        }

        Commands::Analytics { action } => {
            use agent_body::storage::{AnalyticsProvider, DuckDbAnalyticsEngine};
            let engine = DuckDbAnalyticsEngine::from_synced_storage(storage.provider().clone())?;
            match action {
                AnalyticsCommands::Heatmap { days } => {
                    let heatmap = engine.changes_heatmap(days)?;
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "time_span_days": days,
                        "heatmap": heatmap,
                    }))?);
                }
                AnalyticsCommands::Trend { metric, days } => {
                    let trend = engine.asset_growth_trend(days)?;
                    let decay = engine.memory_decay_curve()?;
                    let stats = engine.fact_graph_stats()?;
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "metric": metric,
                        "time_span_days": days,
                        "asset_growth_trend": trend,
                        "memory_decay": decay,
                        "graph_stats": stats,
                    }))?);
                }
                AnalyticsCommands::Export { table, output_path } => {
                    let summary = engine.export_to_parquet(&table, &output_path)?;
                    println!("{}", serde_json::to_string_pretty(&summary)?);
                }
            }
        }

        Commands::McpCatalog { action } => {
            let scanner = agent_body::ecosystem::McpConfigScanner::new(storage.clone());
            match action {
                McpCatalogCommands::Scan => {
                    let (cnt, sanitized) = scanner.scan_default_clients()?;
                    println!("✅ MCP 目录扫描完成：发现 {} 个 Server（已脱敏 {} 个环境变量密钥）", cnt, sanitized);
                }
                McpCatalogCommands::List => {
                    let list = storage.list_mcp_catalog()?;
                    println!("{}", serde_json::to_string_pretty(&list)?);
                }
                McpCatalogCommands::Route { query, limit } => {
                    let list = storage.search_mcp_catalog(&query, limit)?;
                    println!("{}", serde_json::to_string_pretty(&list)?);
                }
            }
        }

        Commands::Skill { action } => {
            match action {
                SkillCommands::Scan { json } => {
                    let scanner = agent_body::ecosystem::SkillCatalogScanner::new(storage.clone());
                    let (cnt, tokens) = scanner.scan_default_roots()?;
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "indexed_count": cnt,
                                "full_tokens": tokens
                            }))?
                        );
                    } else {
                        println!("✅ SKILL 目录扫描完成：已编目 {} 个 SKILL（若全量注入约消耗 {} tokens）", cnt, tokens);
                    }
                }
                SkillCommands::List { json } => {
                    let list = storage.list_skills_catalog()?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&list)?);
                    } else {
                        println!("已编目 SKILL 共 {} 个：", list.len());
                        for s in list {
                            println!("  - {} (~{} tok) -> {}", s.skill_name, s.est_tokens, s.skill_path);
                        }
                    }
                }
                SkillCommands::Route { intent, budget_tokens, max_skills } => {
                    let router = agent_body::ecosystem::ContextBudgetRouter::new(storage.clone());
                    let plan = router.route(&agent_body::ecosystem::ContextRouteRequest {
                        intent,
                        budget_tokens,
                        max_skills,
                        max_mcps: 4,
                        max_services: 3,
                    })?;
                    println!("{}", plan.markdown);
                    println!(
                        "📊 Context 防爆统计：全量 {} 个 SKILL (~{} tok) -> 本次按需路由 {} tok（节省 {:.1}%）",
                        plan.total_skills_catalog_count, plan.total_skills_full_tokens, plan.route_tokens_used, plan.saved_pct
                    );
                }
                SkillCommands::Audit { vault_root, json } => {
                    let vr = vault_root.unwrap_or_else(agent_body::ecosystem::skill_vault::default_vault_root);
                    let dirs = agent_body::ecosystem::skill_vault::default_native_skill_dirs();
                    let rep = agent_body::ecosystem::skill_vault::audit_context_leak(&dirs, &vr)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!("⚠️  {}", rep.honest_notice);
                        println!(
                            "📊 SKILL 常驻泄漏审计：原生常驻 {} 个（泄漏 description 约 {} tok）| 临时软链 {} 个 | 冷库停泊 {} 个（省约 {} tok）",
                            rep.resident_native_count,
                            rep.leaked_description_tokens,
                            rep.staged_temporary_count,
                            rep.cold_vault_count,
                            rep.cold_vault_saved_description_tokens
                        );
                        for item in &rep.resident_native {
                            println!("  [resident_native] {} (~{} desc tok) -> {}", item.skill_name, item.description_tokens, item.path);
                        }
                        for item in &rep.staged_temporary {
                            println!("  [staged_temporary] {} (expires {}) -> {}", item.skill_name, item.expires_at.as_deref().unwrap_or("-"), item.path);
                        }
                        for item in &rep.cold_vault {
                            println!("  [cold_vault] {} (~{} desc tok saved) -> {}", item.skill_name, item.description_tokens, item.path);
                        }
                    }
                }
                SkillCommands::VaultPark { skill, vault_root } => {
                    let vr = vault_root.unwrap_or_else(agent_body::ecosystem::skill_vault::default_vault_root);
                    let dirs = agent_body::ecosystem::skill_vault::default_native_skill_dirs();
                    let entry = agent_body::ecosystem::skill_vault::park_skill(&skill, &dirs, &vr)?;
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                }
                SkillCommands::VaultRestore { skill, vault_root } => {
                    let vr = vault_root.unwrap_or_else(agent_body::ecosystem::skill_vault::default_vault_root);
                    let entry = agent_body::ecosystem::skill_vault::restore_skill(&skill, &vr)?;
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                }
                SkillCommands::Wake { skill, mode, conv_id, session_id, ttl_secs, vault_root } => {
                    let vr = vault_root.unwrap_or_else(agent_body::ecosystem::skill_vault::default_vault_root);
                    let wd = agent_body::ecosystem::skill_vault::default_wake_dir();
                    let wake_mode = agent_body::ecosystem::skill_vault::WakeMode::parse_str(&mode)?;
                    let res = agent_body::ecosystem::skill_vault::wake_skill(
                        &skill,
                        wake_mode,
                        conv_id.as_deref(),
                        session_id.as_deref(),
                        None,
                        ttl_secs,
                        &vr,
                        &wd,
                    )?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                SkillCommands::Unstage { skill, vault_root } => {
                    let vr = vault_root.unwrap_or_else(agent_body::ecosystem::skill_vault::default_vault_root);
                    let res = agent_body::ecosystem::skill_vault::unstage_skill(&skill, &vr)?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                SkillCommands::Artifacts { kind, status, sync, limit, json } => {
                    if sync {
                        let sync_rep = agent_body::ecosystem::governance::sync_all_artifacts(&storage)?;
                        if !json {
                            println!(
                                "🔄 已同步多 Agent 资产：skill={} mcp={} script={} verify_env={} (missing={}, 活跃碰撞={})",
                                sync_rep.skills_synced,
                                sync_rep.mcps_synced,
                                sync_rep.scripts_synced,
                                sync_rep.verify_envs_synced,
                                sync_rep.missing_marked,
                                sync_rep.active_collisions
                            );
                        }
                    }
                    let kind_norm = match kind.as_deref() {
                        Some(k) if !k.trim().is_empty() => Some(agent_body::ecosystem::governance::normalize_artifact_kind(k)?),
                        _ => None,
                    };
                    let list = storage.list_agent_artifacts(
                        kind_norm.as_deref(),
                        status.as_deref(),
                        limit,
                    )?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&list)?);
                    } else {
                        println!("多 Agent 沉淀资产共 {} 条：", list.len());
                        for a in list {
                            let mark = if a.is_canonical { "★" } else { " " };
                            println!(
                                "  {} [{}] {}/{} ({}, {}) -> {}",
                                mark, a.artifact_kind, a.source_agent, a.canonical_name, a.id, a.status, a.location
                            );
                        }
                    }
                }
                SkillCommands::Collisions { kind, include_superseded, json } => {
                    let rep = agent_body::ecosystem::governance::detect_collisions_in_storage(
                        &storage,
                        kind.as_deref(),
                        include_superseded,
                    )?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!(
                            "📊 4 维碰撞检测：扫描资产 {} 条，检出碰撞 {} 项 ({:?})",
                            rep.total_artifacts, rep.total_collisions, rep.by_dimension
                        );
                        for c in &rep.collisions {
                            println!("  [{}|{}] {} — {}", c.dimension, c.severity, c.summary, c.recommendation);
                        }
                    }
                }
                SkillCommands::CheckCreate { kind, name, description, sha256, port, location, json } => {
                    let req = agent_body::ecosystem::governance::CreateCheckRequest {
                        artifact_kind: kind,
                        name,
                        description,
                        content_sha256: sha256,
                        listen_port: port,
                        location,
                    };
                    let rep = agent_body::ecosystem::governance::check_before_create(&storage, &req)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!("{}", rep.recommendation);
                        for c in &rep.collisions {
                            println!("  ! [{}|{}] {}", c.dimension, c.severity, c.summary);
                        }
                    }
                }
                SkillCommands::PromoteCanonical { artifact_id, json } => {
                    let rep = agent_body::ecosystem::governance::promote_canonical(&storage, &artifact_id)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!(
                            "✅ 已晋升 {} ({}/{}) 为权威版本；降标 {} 个冲突条目（未删物理文件）",
                            rep.canonical.id,
                            rep.canonical.source_agent,
                            rep.canonical.canonical_name,
                            rep.superseded.len()
                        );
                    }
                }
                SkillCommands::GeneValidate { path, json } => {
                    let manifest_path = agent_body::ecosystem::gene_pack::GenePackManifest::resolve_manifest_path(&path)?;
                    let pack = agent_body::ecosystem::gene_pack::GenePackManifest::from_path(&manifest_path)?;
                    let digest = pack.manifest_sha256()?;
                    if json {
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
                }
                SkillCommands::GeneScorecard { path, since, json } => {
                    let manifest_path = agent_body::ecosystem::gene_pack::GenePackManifest::resolve_manifest_path(&path)?;
                    let pack = agent_body::ecosystem::gene_pack::GenePackManifest::from_path(&manifest_path)?;
                    let rep = agent_body::feedback::gene_pack_scorecard::GenePackScorecardEngine::evaluate_pack(
                        &storage,
                        &pack,
                        since.as_deref(),
                    );
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        let p_str = rep
                            .primary_value
                            .map(|v| format!("{:.1}%", v * 100.0))
                            .unwrap_or_else(|| "-".to_string());
                        let c_str = rep
                            .counter_value
                            .map(|v| format!("{:.1}%", v * 100.0))
                            .unwrap_or_else(|| "-".to_string());
                        println!(
                            "🧬 基因包达尔文记分卡 `{}` (v{}) -> 裁决: `{}`\n   样本: {}/{} (观测事件={}) | 主指标 `{}`: {} (目标>={:.1}%, 基线={:.1}%) | 反指标 `{}`: {} (红线<={:.1}%)\n   建议: {}",
                            rep.pack_id,
                            rep.pack_version,
                            rep.verdict.as_str(),
                            rep.sample_size,
                            rep.min_sample_size,
                            rep.observational_events,
                            rep.primary_kpi_name,
                            p_str,
                            rep.target * 100.0,
                            rep.baseline * 100.0,
                            rep.counter_metric_name,
                            c_str,
                            rep.counter_redline * 100.0,
                            rep.recommendation
                        );
                    }
                }
                SkillCommands::GeneCrystallize {
                    path,
                    out,
                    source,
                    allow_unproven,
                } => {
                    let manifest_path = agent_body::ecosystem::gene_pack::GenePackManifest::resolve_manifest_path(&path)?;
                    let pack = agent_body::ecosystem::gene_pack::GenePackManifest::from_path(&manifest_path)?;
                    let rep = agent_body::feedback::gene_pack_scorecard::GenePackScorecardEngine::evaluate_pack(
                        &storage,
                        &pack,
                        None,
                    );
                    if !rep.eligible_for_crystallize && !allow_unproven {
                        anyhow::bail!(
                            "基因包 `{}` 当前达尔文记分卡裁决为 `{}`（样本 {}/{}），未达 `proven` 禁止结晶分发；若需本地调试导出请显式加 `--allow-unproven`",
                            rep.pack_id,
                            rep.verdict.as_str(),
                            rep.sample_size,
                            rep.min_sample_size
                        );
                    }
                    let eff_src = if !rep.eligible_for_crystallize && allow_unproven && (source.trim().is_empty() || source.trim() == "local-proven") { "local-unproven" } else { source.as_str() };
                    let rendered = pack.to_crystallized_toml(eff_src)?;
                    if let Some(out_path) = out {
                        if let Some(parent) = out_path.parent() {
                            if !parent.as_os_str().is_empty() {
                                std::fs::create_dir_all(parent)?;
                            }
                        }
                        std::fs::write(&out_path, rendered)?;
                        println!(
                            "✅ 已结晶导出领域基因包 `{}` -> {} (verdict={})",
                            pack.pack.id,
                            out_path.display(),
                            rep.verdict.as_str()
                        );
                    } else {
                        print!("{}", rendered);
                    }
                }
                SkillCommands::GeneInstall {
                    path,
                    enable_gateway,
                    json,
                } => {
                    let manifest_path = agent_body::ecosystem::gene_pack::GenePackManifest::resolve_manifest_path(&path)?;
                    let pack = agent_body::ecosystem::gene_pack::GenePackManifest::from_path(&manifest_path)?;
                    let canon_path = std::fs::canonicalize(&manifest_path)?;
                    let canon_str = canon_path.to_string_lossy().to_string();
                    let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
                    let config_path = agent_body::config::resolve_config_path_with(
                        agent_body::config::process_config_path().as_deref(),
                        ab_env.as_deref(),
                    );
                    let raw = if config_path.exists() {
                        std::fs::read_to_string(&config_path)?
                    } else {
                        toml::to_string_pretty(cfg)?
                    };
                    let (updated, added, enabled_changed, gateway_enabled) =
                        upsert_gateway_gene_pack_toml(&raw, &canon_str, enable_gateway)?;
                    if added || enabled_changed || !config_path.exists() {
                        if let Some(parent) = config_path.parent() {
                            if !parent.as_os_str().is_empty() {
                                std::fs::create_dir_all(parent)?;
                            }
                        }
                        std::fs::write(&config_path, &updated)?;
                        agent_body::config::restrict_private_permissions(&config_path, false);
                    }
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "pack_id": pack.pack.id,
                                "pack_version": pack.pack.version,
                                "pack_path": canon_str,
                                "config_path": config_path.to_string_lossy(),
                                "added": added,
                                "enabled_changed": enabled_changed,
                                "gateway_enabled": gateway_enabled,
                                "already_installed": !added
                            }))?
                        );
                    } else if added || enabled_changed {
                        println!(
                            "✅ 基因包 `{}` ({}) 已挂载 -> {} (config={}, gateway.enabled={})",
                            pack.pack.id,
                            if added { "新增" } else { "已存在，仅更新网关开关" },
                            canon_str,
                            config_path.display(),
                            gateway_enabled
                        );
                    } else {
                        println!(
                            "ℹ️ 基因包 `{}` 已存在于 {} (gateway.enabled={})，无需重复修改",
                            pack.pack.id,
                            config_path.display(),
                            gateway_enabled
                        );
                    }
                }
            }
        }

        Commands::Service { action } => {
            let mgr = agent_body::ecosystem::ExternalContactsManager::new(storage.clone());
            match action {
                ServiceCommands::Register {
                    name, category, endpoint, protocol, capabilities,
                    auth_type, auth_env_var, health_endpoint, usage_example
                } => {
                    let rec = agent_body::storage::models::ExternalServiceRecord {
                        id: format!("svc:{}", name),
                        service_name: name.clone(),
                        category,
                        endpoint,
                        protocol,
                        capabilities,
                        auth_type,
                        auth_env_var,
                        health_endpoint,
                        usage_example,
                        status: "unknown".to_string(),
                        last_checked_at: None,
                    };
                    mgr.register_service(&rec)?;
                    println!("✅ 外部服务联系人 '{}' 已安全登记", name);
                }
                ServiceCommands::List { category } => {
                    let list = storage.list_external_services(category.as_deref())?;
                    println!("{}", serde_json::to_string_pretty(&list)?);
                }
                ServiceCommands::Query { query } => {
                    let list = storage.search_external_services(&query, 10)?;
                    println!("{}", serde_json::to_string_pretty(&list)?);
                }
                ServiceCommands::Check { name } => {
                    let rep = mgr.check_health(&name)?;
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                }
                ServiceCommands::Bootstrap => {
                    let cnt = mgr.bootstrap_from_config(cfg)?;
                    println!("✅ 已从配置自动推导 {} 条外部服务联系人", cnt);
                }
            }
        }

        Commands::Mesh { action } => {
            use agent_body::mesh::{build_local_facts, MeshClient};
            let client = MeshClient::new(&cfg.mesh, cfg.web.auth_token.clone());
            match action {
                MeshCommands::Peers => {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "enabled": cfg.mesh.enabled,
                        "peers": client.peers(),
                        "timeout_ms": cfg.mesh.timeout_ms,
                    }))?);
                }
                MeshCommands::Local => println!("{}", serde_json::to_string_pretty(&build_local_facts())?),
                MeshCommands::Ping => println!("{}", serde_json::to_string_pretty(&client.ping_all())?),
                MeshCommands::Facts => println!("{}", serde_json::to_string_pretty(&client.facts_all())?),
                MeshCommands::Locks => println!("{}", serde_json::to_string_pretty(&client.locks_all())?),
                MeshCommands::Port { port } => {
                    println!("{}", serde_json::to_string_pretty(&client.federated_port_check(port))?);
                }
                MeshCommands::Acquire { peer, resource_type, resource_id, scope, holder_agent, ttl_seconds } => {
                    let req = agent_body::coordination::LockRequest {
                        resource_type: agent_body::coordination::ResourceType::from_str_loose(&resource_type),
                        resource_id,
                        scope: agent_body::coordination::LockScope::from_str_loose(&scope),
                        holder_agent,
                        holder_pid: None,
                        ttl_seconds,
                        metadata: None,
                    };
                    println!("{}", serde_json::to_string_pretty(&client.acquire_on_peer(&peer, &req)?)?);
                }
                MeshCommands::Graph { query, hops } => {
                    println!("{}", serde_json::to_string_pretty(&client.federated_graph_query(&query, hops))?);
                }
                MeshCommands::DialogueSend { peer, thread_id, intent, content, from_agent, to_agent } => {
                    println!("{}", serde_json::to_string_pretty(&client.send_dialogue(&peer, &thread_id, &intent, &content, &from_agent, &to_agent)?)?);
                }
                MeshCommands::DialogueInbox { limit } => {
                    println!("{}", serde_json::to_string_pretty(&storage.list_mesh_dialogues(limit)?)?);
                }
                MeshCommands::DialogueAck { dialogue_id } => {
                    let ok = storage.update_mesh_dialogue_status(&dialogue_id, "acked")?;
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({"dialogue_id": dialogue_id, "acked": ok}))?);
                }
                MeshCommands::TransferSend { peer, file, from_agent } => {
                    println!("{}", serde_json::to_string_pretty(&client.send_transfer(&peer, std::path::Path::new(&file), &from_agent)?)?);
                }
                MeshCommands::TransferInbox { limit } => {
                    println!("{}", serde_json::to_string_pretty(&storage.list_mesh_transfers(limit)?)?);
                }
                MeshCommands::TransferAccept { transfer_id, dest_dir } => {
                    let rec = agent_body::mesh::transfer::accept_transfer_to_dir(
                        storage.provider().as_ref(),
                        &transfer_id,
                        std::path::Path::new(&dest_dir),
                    )?;
                    println!("{}", serde_json::to_string_pretty(&rec)?);
                }
                MeshCommands::TransferReject { transfer_id } => {
                    let ok = agent_body::mesh::transfer::reject_transfer(storage.provider().as_ref(), &transfer_id)?;
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({"transfer_id": transfer_id, "rejected": ok}))?);
                }
            }
        }

        Commands::Platform { action } => {
            let probe = agent_body::platform::current_probe();
            match action {
                PlatformCommands::Info => {
                    println!("OS: {}  |  平台探针: {}", std::env::consts::OS, probe.name());
                }
                PlatformCommands::Ports => {
                    let ports = probe.listening_ports()?;
                    let user_ports: Vec<_> = ports.iter().filter(|p| !p.is_system_daemon).collect();
                    let filtered_sys = ports.len().saturating_sub(user_ports.len());
                    println!(
                        "平台探针 `{}` 识别监听端口 {} 个（非系统服务 {} 个，已过滤系统底噪 {} 个）：",
                        probe.name(),
                        ports.len(),
                        user_ports.len(),
                        filtered_sys
                    );
                    for p in user_ports {
                        let pid_str = p.pid.map(|id| id.to_string()).unwrap_or_else(|| "-".to_string());
                        println!("  - {}/{} {} pid={} {}", p.port, p.protocol, p.bind_ip, pid_str, p.process_name.as_deref().unwrap_or("-"));
                    }
                }
                PlatformCommands::Services => {
                    let svcs = probe.services()?;
                    println!("平台探针 `{}` 识别自动化服务/任务 {} 个：", probe.name(), svcs.len());
                    for s in svcs.iter().take(50) {
                        println!("  - [{}] {} -> {}", s.kind, s.name, s.command);
                    }
                }
            }
        }

        Commands::Demo { action } => {
            use agent_body::api::mcp_tools::McpToolRegistry;
            use agent_body::demo::DemoEngine;
            match action {
                DemoCommands::List => {
                    println!("{}", serde_json::to_string_pretty(&DemoEngine::list_scenarios())?);
                }
                DemoCommands::Run { scenario_id } => {
                    let res = DemoEngine::run_scenario(storage.provider().clone(), &scenario_id)?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                DemoCommands::Roi => {
                    let roi = DemoEngine::compute_roi(storage.provider().as_ref())?;
                    println!("{}", serde_json::to_string_pretty(&roi)?);
                }
                DemoCommands::Parity => {
                    let tools = McpToolRegistry::new(storage.clone()).list_tools();
                    let names: Vec<_> = tools.iter().filter_map(|t| t.get("name").and_then(|v| v.as_str())).collect();
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "total_mcp_tools": names.len(),
                        "tools": names,
                    }))?);
                }
                DemoCommands::Reset => {
                    let cleaned = DemoEngine::reset_sandbox(storage.provider().as_ref())?;
                    println!("✅ 已清理 {} 条 demo:* 沙盒状态", cleaned);
                }
            }
        }

        _ => unreachable!(),
    }
    Ok(())
}

pub(crate) use super::init::{InitOptions, handle_init};

fn format_toml_string_array(items: &[String]) -> String {
    let encoded: Vec<String> = items
        .iter()
        .map(|s| toml::Value::String(s.clone()).to_string())
        .collect();
    format!("[{}]", encoded.join(", "))
}

/// 幂等更新 TOML 文本中 `[gateway]` 表的 `gene_pack_paths`（与可选 `enabled = true`），保留原有注释与格式
pub(crate) fn upsert_gateway_gene_pack_toml(
    raw: &str,
    pack_path: &str,
    enable_gateway: bool,
) -> Result<(String, bool, bool, bool)> {
    let parsed: toml::Value = toml::from_str(raw)
        .map_err(|e| anyhow::anyhow!("解析配置文件 TOML 失败: {}", e))?;
    let gateway_tbl = parsed.get("gateway").and_then(toml::Value::as_table);
    let current_enabled = gateway_tbl
        .and_then(|t| t.get("enabled"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    let mut paths: Vec<String> = gateway_tbl
        .and_then(|t| t.get("gene_pack_paths"))
        .and_then(toml::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let already = paths.iter().any(|p| p.trim() == pack_path.trim());
    let added = !already;
    if added {
        paths.push(pack_path.to_string());
    }
    let enabled_changed = enable_gateway && !current_enabled;
    let final_enabled = current_enabled || enable_gateway;

    if !added && !enabled_changed {
        return Ok((raw.to_string(), false, false, final_enabled));
    }

    let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
    let had_trailing_newline = raw.ends_with('\n');
    let gw_header = lines.iter().position(|l| l.trim() == "[gateway]");

    if let Some(start) = gw_header {
        let mut end = lines.len();
        for (idx, line) in lines.iter().enumerate().skip(start + 1) {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                end = idx;
                break;
            }
        }

        if enabled_changed {
            let mut found_enabled = false;
            for line in &mut lines[start + 1..end] {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix("enabled") {
                    if rest.trim_start().starts_with('=') {
                        *line = "enabled = true".to_string();
                        found_enabled = true;
                        break;
                    }
                }
            }
            if !found_enabled {
                lines.insert(start + 1, "enabled = true".to_string());
                end += 1;
            }
        }

        if added {
            let formatted_arr = format_toml_string_array(&paths);
            let mut key_start = None;
            let mut key_end = None;
            for idx in start + 1..end {
                let trimmed = lines[idx].trim_start();
                if let Some(rest) = trimmed.strip_prefix("gene_pack_paths") {
                    if rest.trim_start().starts_with('=') {
                        key_start = Some(idx);
                        let rhs = rest.trim_start().strip_prefix('=').unwrap_or("").trim();
                        if rhs.contains(']') || !rhs.starts_with('[') {
                            key_end = Some(idx);
                        } else {
                            let mut j = idx + 1;
                            while j < end {
                                if lines[j].contains(']') {
                                    key_end = Some(j);
                                    break;
                                }
                                j += 1;
                            }
                        }
                        break;
                    }
                }
            }
            if let (Some(ks), Some(ke)) = (key_start, key_end) {
                lines.splice(ks..=ke, std::iter::once(format!("gene_pack_paths = {}", formatted_arr)));
            } else {
                lines.insert(end, format!("gene_pack_paths = {}", formatted_arr));
            }
        }
    } else {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("[gateway]".to_string());
        if final_enabled {
            lines.push("enabled = true".to_string());
        }
        lines.push(format!(
            "gene_pack_paths = {}",
            format_toml_string_array(&paths)
        ));
    }

    let mut out = lines.join("\n");
    if had_trailing_newline || !out.is_empty() {
        out.push('\n');
    }

    let validated: Config = toml::from_str(&out)
        .map_err(|e| anyhow::anyhow!("更新后的配置 TOML 校验失败: {}", e))?;
    validated.gateway.validate()?;
    Ok((out, added, enabled_changed, final_enabled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body::coordination::format_local_rfc3339;

    #[test]
    fn test_format_local_rfc3339_preserves_instant_and_invalid_input() {
        let utc = "2026-12-14T08:00:00+00:00";
        let converted = format_local_rfc3339(utc);
        let parsed_in = chrono::DateTime::parse_from_rfc3339(utc).expect("valid utc");
        let parsed_out = chrono::DateTime::parse_from_rfc3339(&converted).expect("valid local");
        assert_eq!(parsed_in.timestamp(), parsed_out.timestamp());
        assert_eq!(format_local_rfc3339("not-a-timestamp"), "not-a-timestamp");
    }

    #[test]
    fn test_upsert_gateway_gene_pack_toml_preserves_comments_and_is_idempotent() {
        let base = "# keep comment\n[gateway]\nenabled = false\npin_policy = \"fail_closed\"\ngene_pack_paths = []\n\n[[gateway.upstreams]]\nname = \"pg\"\ncommand = \"pg-mcp\"\n";
        let (out1, added1, en1, gw1) =
            upsert_gateway_gene_pack_toml(base, "/opt/packs/pg-dba.toml", true).expect("first install");
        assert!(added1 && en1 && gw1);
        assert!(out1.contains("# keep comment"));
        assert_eq!(out1.matches("[gateway]").count(), 1);
        assert!(out1.contains("enabled = true"));
        assert!(out1.contains("\"/opt/packs/pg-dba.toml\""));

        // Repeat install must be a strict no-op
        let (out2, added2, en2, gw2) =
            upsert_gateway_gene_pack_toml(&out1, "/opt/packs/pg-dba.toml", true).expect("second install");
        assert!(!added2 && !en2 && gw2);
        assert_eq!(out1, out2);
    }

    #[test]
    fn test_upsert_gateway_gene_pack_toml_appends_when_missing_and_handles_multiline() {
        let no_gw = "# minimal config\n[runtime]\nmcp_profile = \"core\"\n";
        let (out, added, en, gw) =
            upsert_gateway_gene_pack_toml(no_gw, "/opt/a.toml", true).expect("append gw");
        assert!(added && en && gw);
        assert_eq!(out.matches("[gateway]").count(), 1);
        assert!(out.contains("# minimal config"));

        let multi = "[gateway]\nenabled = true\ngene_pack_paths = [\n  \"/opt/a.toml\",\n]\n";
        let (out2, added2, en2, gw2) =
            upsert_gateway_gene_pack_toml(multi, "/opt/b.toml", false).expect("multiline merge");
        assert!(added2 && !en2 && gw2);
        assert!(out2.contains("\"/opt/a.toml\""));
        assert!(out2.contains("\"/opt/b.toml\""));
    }
}
