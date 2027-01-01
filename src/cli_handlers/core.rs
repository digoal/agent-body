use anyhow::Result;
use agent_body::brief::{BriefAssembler, BriefRequest};
use agent_body::config::Config;
use agent_body::env::EnvCollector;
use agent_body::placement::{PlacementEngine, PlacementRequest};
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_core(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    match cmd {
        Commands::Status => {
            println!("╔═══════════════════════════════════════════════════════╗");
            println!("║      Agent Body (Rust 版) — 系统状态          ║");
            println!("╚═══════════════════════════════════════════════════════╝");
            println!("版本:           {}", agent_body::version_info());
            println!("数据目录:       {:?}", cfg.data_dir);
            println!("数据库文件:     {:?}", cfg.db_path);
            let assets = storage.list_assets(100_000)?;
            let links = storage.list_all_links(100_000)?;
            let rules = storage.get_placement_rules()?;
            let policies = storage.get_scan_policies()?;
            let procs = storage.list_active_processes()?;
            println!("已纳管资产数:   {}", assets.len());
            println!("依赖关系边数:   {} 条", links.len());
            println!("放置规范规则:   {} 条", rules.len());
            println!("分级扫描策略:   {} 条", policies.len());
            println!("当前动态进程:   {} 个", procs.len());
        }

        Commands::Tui { interval } => {
            #[cfg(feature = "tui")]
            {
                let rt = tokio::runtime::Runtime::new()?;
                rt.block_on(async {
                    let arc_storage = std::sync::Arc::new(storage);
                    let dashboard = agent_body::tui::TuiDashboard::new(arc_storage);
                    dashboard.run_loop(interval, None).await
                })?;
            }
            #[cfg(not(feature = "tui"))]
            {
                let _ = (interval, storage);
                println!("[agent-body] tui 已降级为可选特性（需 --features tui 编译）；请改用 'agent-body web' 或 'agent-body body vitals'。");
            }
        }

        Commands::Brief { query, session_id, budget_tokens, legacy, receipt } => {
            let t0 = std::time::Instant::now();
            if cfg.effective_runtime_mode() == agent_body::config::RuntimeMode::Bypass {
                agent_body::body::ShadowAbEngine::record_bypass_event(
                    &storage,
                    "cli",
                    "body_brief",
                    &session_id,
                    &query,
                );
                println!("[agent-body runtime.mode=bypass] 已旁路开工上下文注入，请按原生方式直接探索宿主机。");
                return Ok(());
            }
            let out = if legacy {
                let env_collector = EnvCollector::new(storage.clone());
                let summary = env_collector.collect_system_summary();
                let procs = env_collector.collect_and_sync_processes()?;
                let assets = storage.list_assets(5)?;

                let mut buf = String::new();
                buf.push_str("=== Agent Body Brief 上下文简报 ===\n");
                buf.push_str(&format!("系统: {} | 内核: {} | 内存使用率: {:.1}%\n", summary.os_name, summary.kernel_version, summary.memory_used_pct));
                buf.push_str("活跃动态任务进程 (前 5):\n");
                for p in procs.iter().take(5) {
                    let mem_mb = p.mem_bytes as f64 / (1024.0 * 1024.0);
                    buf.push_str(&format!("  - [PID {}] {} (CPU {:.1}%, 内存 {:.1}MB) -> {}\n", p.pid, p.name, p.cpu_pct, mem_mb, p.command));
                }
                buf.push_str("最近活跃资产:\n");
                for a in assets {
                    buf.push_str(&format!("  - [{}] {} ({})\n", a.asset_type, a.path, a.scan_tier));
                }
                buf
            } else {
                let provider = cfg.build_memory_provider(storage.clone());
                let assembler = BriefAssembler::new(storage.clone(), Some(provider));
                let output = assembler.assemble(&BriefRequest {
                    query,
                    session_id,
                    budget_tokens,
                    workspace_root: None,
                })?;
                let mut md = output.markdown;
                if receipt {
                    md.push_str(&output.receipt.render_markdown_block());
                }
                md
            };
            print!("{}", out);
            agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage.provider().as_ref(),
                "cli",
                "body_brief",
                &out,
                t0.elapsed().as_micros() as i64,
            );
        }

        Commands::Place { action } => {
            let engine = PlacementEngine::new(storage.clone());
            match action {
                PlaceCommands::Suggest { r#type, name, intent, security } => {
                    let req = PlacementRequest {
                        object_type: r#type,
                        name,
                        intent,
                        tags: vec![],
                        security_level: security,
                    };
                    let suggestion = engine.suggest(&req)?;
                    println!("╔═══════════════════════════════════════════════════════╗");
                    println!("║             Agent 本体对象放置与路径建议                ║");
                    println!("╚═══════════════════════════════════════════════════════╝");
                    println!("推荐目标路径:   {:?}", suggestion.suggested_path);
                    println!("命中规范规则:   {}", suggestion.rule_matched);
                    println!("规则理由:       {}", suggestion.reason);
                    println!("命名建议:       {}", suggestion.naming_convention);
                    println!("冲突状态:       {}", if suggestion.conflict_detected { "⚠️ 路径已存在冲突！" } else { "✅ 路径空闲可用" });
                    println!("伴随开发指引:");
                    for g in suggestion.guidelines {
                        println!("  * {}", g);
                    }
                }
                PlaceCommands::Rules => {
                    let rules = storage.get_placement_rules()?;
                    println!("当前生效的宿主机目录放置规范 (共 {} 条):", rules.len());
                    for r in rules {
                        println!("  - [{}] {} -> {} (优先级 {})", r.rule_name, r.pattern_type, r.target_base_dir, r.priority);
                        if let Some(desc) = r.description {
                            println!("    说明: {}", desc);
                        }
                    }
                }
                PlaceCommands::Learn {
                    min_samples,
                    accept,
                    candidate_id,
                    expected_rule_count,
                } => {
                    let learner = agent_body::placement::learner::PlacementLearner::new(&storage);
                    let rep = learner.learn_rules(min_samples)?;
                    if rep.candidates.is_empty() {
                        println!("未发现新的聚类放置模式（样本数低于 {} 或已被既有规则完全覆盖）。", min_samples);
                    } else {
                        println!("🔍 分析了 {} 个资产，发现 {} 个潜在的放置规则候选:", rep.total_analyzed_assets, rep.candidate_count);
                        for c in &rep.candidates {
                            println!("\n候选规则: {} ({})", c.rule_name, c.candidate_id);
                            println!("建议基准目录: {}", c.target_base_dir);
                            println!("推荐命名模式: {}", c.naming_pattern);
                            println!("样本数: {}, 置信度: {:.2}", c.sample_count, c.confidence);
                            println!("说明: {}", c.description);
                            println!("样本示例:");
                            for s in &c.sample_paths {
                                println!("  - {}", s);
                            }
                        }
                        if accept {
                            let accepted = learner.apply_candidates_checked(
                                &rep.candidates,
                                candidate_id.as_deref(),
                                expected_rule_count,
                            )?;
                            for rule in &accepted {
                                println!("  ✅ 已安全采纳并持久化新规则: {}", rule.rule_name);
                            }
                        } else {
                            println!("\n💡 提示: 添加 --accept 参数可一键将上述候选规则持久化到 placement_rules 表中。");
                        }
                    }
                }
            }
        }

        Commands::Env { action } => {
            let collector = EnvCollector::new(storage);
            match action {
                EnvCommands::Show => {
                    let summary = collector.collect_system_summary();
                    println!("=== 系统与硬件规格 ===");
                    println!("OS:       {}", summary.os_name);
                    println!("Kernel:   {}", summary.kernel_version);
                    println!("Host:     {}", summary.host_name);
                    println!("CPU:      {} 核心 ({})", summary.cpu_cores, summary.cpu_brand);
                    println!("Memory:   {} MB 总量 (已用: {} MB, {:.1}%)", summary.total_memory_mb, summary.used_memory_mb, summary.memory_used_pct);
                    println!("Disks:");
                    for d in summary.disks {
                        println!("  - {:<10} 总计 {:.1} GB / 可用 {:.1} GB", d.mount_point, d.total_space_gb, d.available_space_gb);
                    }
                }
                EnvCommands::Processes => {
                    let procs = collector.collect_and_sync_processes()?;
                    println!("活跃动态任务进程 (共 {} 个):", procs.len());
                    println!("{:<8} {:<10} {:<6} {:<10} {:<18} COMMAND", "PID", "NAME", "CPU%", "MEM(MB)", "OWNER");
                    for p in procs {
                        let mem_mb = p.mem_bytes as f64 / (1024.0 * 1024.0);
                        let cmd_trunc = if p.command.chars().count() > 60 {
                    let t: String = p.command.chars().take(57).collect();
                    format!("{}...", t)
                } else {
                    p.command
                };
                        println!("{:<8} {:<10} {:<6.1} {:<10.1} {:<18} {}", p.pid, p.name, p.cpu_pct, mem_mb, p.owner, cmd_trunc);
                    }
                }
                EnvCommands::Port { port, suggest_count } => {
                    let res = agent_body::env::port::PortChecker::check_port(port, suggest_count)?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
            }
        }

        Commands::Memory { action } => {
            super::memory_core::handle_memory(action, cfg, storage)?;
        }

        Commands::Mcp {
            profile,
            gateway,
            gateway_profile,
        } => {
            let resolved_profile = match profile.as_deref() {
                Some(p) => agent_body::config::McpToolProfile::parse_str(p)
                    .ok_or_else(|| anyhow::anyhow!("未知 --profile '{}'，支持: core | dev | ops | full", p))?,
                None => cfg.effective_mcp_profile(),
            };
            let rt = tokio::runtime::Runtime::new()?;
            if gateway || cfg.gateway.enabled {
                let raw_gw_profile = gateway_profile
                    .as_deref()
                    .unwrap_or(cfg.gateway.profile.as_str());
                let resolved_gw_profile =
                    agent_body::api::mcp_gateway::GatewayProfile::parse_str(raw_gw_profile)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "未知 --gateway-profile '{}'，支持: minimal | full",
                                raw_gw_profile
                            )
                        })?;
                let effective_native_profile = match profile.as_deref() {
                    Some(_) => resolved_profile,
                    None => match resolved_gw_profile {
                        agent_body::api::mcp_gateway::GatewayProfile::Minimal => {
                            agent_body::config::McpToolProfile::Core
                        }
                        agent_body::api::mcp_gateway::GatewayProfile::Full => {
                            agent_body::config::McpToolProfile::Full
                        }
                    },
                };
                rt.block_on(async {
                    let gw = agent_body::api::mcp_gateway::McpGatewayServer::from_config(
                        storage,
                        cfg.clone(),
                        effective_native_profile,
                        resolved_gw_profile,
                    )?;
                    gw.run_stdio().await
                })?;
            } else {
                rt.block_on(async {
                    let server =
                        agent_body::api::mcp::McpServer::with_profile(storage, resolved_profile);
                    server.run_stdio().await
                })?;
            }
        }

        Commands::Daemon => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .max_blocking_threads(4)
                .enable_all()
                .build()?;
            rt.block_on(async {
                let daemon = agent_body::daemon::BodyDaemon::new(cfg.clone(), storage);
                daemon.run().await
            })?;
        }

        Commands::Changes { since, limit } => {
            let arc_storage = std::sync::Arc::new(storage);
            let engine = agent_body::changes::ChangesEngine::new(arc_storage);
            let summary = engine.generate_summary_markdown(since.as_deref(), limit)?;
            println!("{}", summary);
        }

        Commands::Close {
            session_id,
            clean_temp,
            dry_run,
            handoff_goal,
            from_brain,
            next_steps,
            active_files,
            workspace_root,
        } => {
            let arc_storage = std::sync::Arc::new(storage);
            let sm = agent_body::session::SessionManager::new(arc_storage);
            let next_joined = if next_steps.is_empty() {
                None
            } else {
                Some(next_steps.join(" ; "))
            };
            let res = sm.close_session_with_handoff_details_in_workspace(
                &session_id,
                clean_temp,
                dry_run,
                handoff_goal.as_deref(),
                from_brain.as_deref(),
                next_joined.as_deref(),
                &active_files,
                workspace_root.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&res)?);
        }

        Commands::Gc { tmp_dir, max_age_hours, apply } => {
            let dry_run = !apply;
            let resolved_tmp_dir = tmp_dir.unwrap_or_else(|| cfg.effective_temp_dir());
            println!("正在扫描宿主垃圾资源 (目录: {:?}, 超期阈值: {} 小时, 模式: {})...",
                resolved_tmp_dir, max_age_hours, if dry_run { "预览模式 (dry-run)" } else { "执行清理 (apply)" });
            let rep = agent_body::env::gc::HostGarbageCollector::run_gc_audited(&storage, &resolved_tmp_dir, max_age_hours, dry_run)?;
            println!("\n🧹 临时文件清理结果:");
            println!("  - 扫描临时目录:   {}", rep.tmp_dir_scanned);
            println!("  - 发现超期候选:   {} 个文件 ({:.2} MB)", rep.candidate_files_count, rep.candidate_bytes_reclaimed as f64 / (1024.0 * 1024.0));
            println!("  - 实际删除释放:   {} 个文件 ({:.2} MB)", rep.deleted_files_count, rep.deleted_bytes_reclaimed as f64 / (1024.0 * 1024.0));
            if dry_run && rep.candidate_files_count > 0 {
                println!("  💡 提示: 添加 --apply 参数可真正物理删除上述超期文件。");
            }

            println!("\n👻 孤儿/失控 Agent Worker 进程诊断 (共 {} 个):", rep.orphan_processes.len());
            if rep.orphan_processes.is_empty() {
                println!("  ✅ 未发现孤儿僵尸进程，系统进程状态健康。");
            } else {
                for proc_ in &rep.orphan_processes {
                    println!("  - [PID {}] {} (内存: {} MB, 运行: {} 秒)", proc_.pid, proc_.name, proc_.memory_mb, proc_.running_secs);
                    println!("    命令: {}", proc_.command);
                    println!("    诊断: {}", proc_.reason);
                }
            }

            let cache_total_mb: u64 = rep.build_caches.iter().map(|c| c.size_mb).sum();
            println!(
                "\n📦 工作区构建缓存只读巡检 (共 {} 处, 合计 {} MB, 绝不自动删除):",
                rep.build_caches.len(),
                cache_total_mb
            );
            if rep.build_caches.is_empty() {
                println!("  ✅ 未检出工作区冗余构建缓存 (target/、node_modules/)。");
            } else {
                for cache in rep.build_caches.iter().take(10) {
                    println!("  - {} ({}, {} MB)", cache.path, cache.kind, cache.size_mb);
                }
                if rep.build_caches.len() > 10 {
                    println!("  ... 共 {} 处（仅展示 Top-10）", rep.build_caches.len());
                }
            }

            if !dry_run && storage.provider_name() == "sqlite" && cfg.db_path.exists() {
                drop(storage);
                let before_bytes = std::fs::metadata(&cfg.db_path).map(|m| m.len()).unwrap_or(0);
                let provider = agent_body::storage::SqliteStorageProvider::open(&cfg.db_path)?;
                let compact = provider.compact_legacy_storage()?;
                drop(provider);
                let after_bytes = std::fs::metadata(&cfg.db_path).map(|m| m.len()).unwrap_or(0);
                println!("\n🗜️ SQLite 存储压缩与 VACUUM 完成:");
                println!(
                    "  - 转换向量记录:   assets={} | memories={} | facts={}",
                    compact.assets_converted, compact.memories_converted, compact.facts_converted
                );
                println!("  - 清理归档记忆向量: {} 条", compact.archived_memories_cleared);
                println!(
                    "  - 数据库文件体积:   {:.2} MiB -> {:.2} MiB",
                    before_bytes as f64 / (1024.0 * 1024.0),
                    after_bytes as f64 / (1024.0 * 1024.0)
                );
            } else if dry_run && storage.provider_name() == "sqlite" {
                println!("  💡 提示: 添加 --apply 时还将就地压缩历史 TEXT 向量并执行 SQLite VACUUM。");
            }
        }

        Commands::Fact {
            action: Some(act), ..
        } => {
            crate::cli_handlers::fact_manual::handle_fact_command(act, &storage)?;
        }

        Commands::Fact {
            action: None,
            query,
            fact_type,
        } => {
            let t0 = std::time::Instant::now();
            let q = query.unwrap_or_else(|| "all".to_string());
            let report = crate::cli_handlers::fact_manual::run_fact_query_with_manual(
                &fact_type, &q, &storage,
            )?;
            println!("{}", report);
            agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage.provider().as_ref(),
                "cli",
                "body_fact_query",
                &report,
                t0.elapsed().as_micros() as i64,
            );
        }

        _ => unreachable!(),
    }
    Ok(())
}
