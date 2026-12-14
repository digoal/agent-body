use std::path::PathBuf;
use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_ops(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    match cmd {
        Commands::Storage { action } => {
            match action {
                StorageCommands::Info => {
                    println!("当前活跃存储提供者: {}", storage.provider_name());
                    println!("配置数据库文件路径: {:?}", cfg.db_path);
                    if let Some(ref pg) = cfg.storage.pg_url {
                        println!("配置 PostgreSQL URL: {}", pg);
                    }
                }
                StorageCommands::Compact => {
                    let archive_report = agent_body::storage::archive_and_prune_events(
                        storage.provider().as_ref(),
                        cfg,
                    )?;
                    if archive_report.events_archived > 0
                        || archive_report.events_pruned > 0
                        || archive_report.audit_projections_pruned > 0
                        || archive_report.changes_archived > 0
                        || archive_report.changes_pruned > 0
                    {
                        println!(
                            "📦 事件与变更无损归档完成: 归档事件 {} 条 / 变更 {} 条 (写入 {} 个 .jsonl.gz，共 {} B，裁剪事件 {} 条，裁剪审计投影 {} 条，裁剪变更 {} 条) -> {:?}",
                            archive_report.events_archived,
                            archive_report.changes_archived,
                            archive_report.files_written,
                            archive_report.bytes_written,
                            archive_report.events_pruned,
                            archive_report.audit_projections_pruned,
                            archive_report.changes_pruned,
                            archive_report.archive_dir
                        );
                    }
                    if storage.provider_name() != "sqlite" {
                        println!("当前存储后端为 {}，仅 SQLite 后端支持历史向量压缩与 VACUUM。", storage.provider_name());
                        return Ok(());
                    }
                    if !cfg.db_path.exists() {
                        anyhow::bail!("SQLite 数据库文件不存在: {:?}", cfg.db_path);
                    }
                    drop(storage);
                    let before_bytes = std::fs::metadata(&cfg.db_path).map(|m| m.len()).unwrap_or(0);
                    let provider = agent_body::storage::SqliteStorageProvider::open(&cfg.db_path)?;
                    let compact = provider.compact_legacy_storage()?;
                    drop(provider);
                    let after_bytes = std::fs::metadata(&cfg.db_path).map(|m| m.len()).unwrap_or(0);
                    println!("🗜️ SQLite 存储压缩与 VACUUM 完成:");
                    println!(
                        "  - 转换向量记录:   assets={} | memories={} | facts={}",
                        compact.assets_converted, compact.memories_converted, compact.facts_converted
                    );
                    println!("  - 清理归档记忆向量: {} 条", compact.archived_memories_cleared);
                    println!("  - 清理失效资产记录: {} 条", compact.missing_assets_purged);
                    println!(
                        "  - 数据库文件体积:   {:.2} MiB -> {:.2} MiB",
                        before_bytes as f64 / (1024.0 * 1024.0),
                        after_bytes as f64 / (1024.0 * 1024.0)
                    );
                }
                StorageCommands::Projections { action } => {
                    crate::cli_handlers::projections::handle_projections(action, cfg, storage)?;
                }
                StorageCommands::Migrate { from, from_url, to, to_url } => {
                    println!("🚀 正在准备执行跨引擎数据迁移: {} -> {} ...", from, to);
                    let src_storage = match from.to_lowercase().as_str() {
                        "postgres" | "pg" => {
                            let url = from_url.unwrap_or_else(|| "postgresql://postgres@127.0.0.1:5432/agent_body".to_string());
                            let p = agent_body::storage::PgStorageProvider::connect(&url)?;
                            Storage::new(std::sync::Arc::new(p))
                        }
                        "duckdb" => {
                            let path = from_url.map(PathBuf::from).unwrap_or_else(|| cfg.data_dir.join("body.duckdb"));
                            let p = agent_body::storage::DuckDbStorageProvider::open(&path)?;
                            Storage::new(std::sync::Arc::new(p))
                        }
                        _ => {
                            let path = from_url.map(PathBuf::from).unwrap_or_else(|| cfg.db_path.clone());
                            Storage::open(&path)?
                        }
                    };

                    let dst_storage = match to.to_lowercase().as_str() {
                        "postgres" | "pg" => {
                            let url = to_url.unwrap_or_else(|| "postgresql://postgres@127.0.0.1:5432/agent_body".to_string());
                            let p = agent_body::storage::PgStorageProvider::connect(&url)?;
                            Storage::new(std::sync::Arc::new(p))
                        }
                        "duckdb" => {
                            let path = to_url.map(PathBuf::from).unwrap_or_else(|| cfg.data_dir.join("body.duckdb"));
                            let p = agent_body::storage::DuckDbStorageProvider::open(&path)?;
                            Storage::new(std::sync::Arc::new(p))
                        }
                        _ => {
                            let path = to_url.map(PathBuf::from).unwrap_or_else(|| cfg.db_path.clone());
                            Storage::open(&path)?
                        }
                    };

                    let report = agent_body::storage::StorageMigrator::migrate(&src_storage, &dst_storage)?;
                    println!("✅ 数据热迁移完成！耗时: {} ms", report.duration_ms);
                    println!("  - 放置规则迁移: {} 条", report.placement_rules_migrated);
                    println!("  - 扫描策略迁移: {} 条", report.scan_policies_migrated);
                    println!(
                        "  - 纳管资产迁移: {} 个 (向量 {} 条)",
                        report.assets_migrated, report.asset_embeddings_migrated
                    );
                    println!("  - 活跃进程迁移: {} 个", report.active_processes_migrated);
                    println!("  - 记忆条目迁移: {} 条", report.memories_migrated);
                    println!("  - 变更记录迁移: {} 条", report.changes_migrated);
                    println!("  - 依赖关系迁移: {} 条", report.links_migrated);
                    println!("  - 扫描作业迁移: {} 个", report.scan_jobs_migrated);
                    println!(
                        "  - 属性图迁移:   {} 节点 (向量 {} 条) / {} 边",
                        report.fact_nodes_migrated,
                        report.fact_node_embeddings_migrated,
                        report.fact_edges_migrated
                    );
                    println!(
                        "  - 协作与目录:   锁 {} / 队列 {} / MCP {} / SKILL {} / 外服 {}",
                        report.coordination_locks_migrated,
                        report.lock_wait_queue_migrated,
                        report.mcp_catalog_migrated,
                        report.skills_catalog_migrated,
                        report.external_services_migrated
                    );
                    println!(
                        "  - 存证与审计:   Bench/Perf {} / 账本 {} / 审计 {} / 规范事件 {} / 胶囊 {}",
                        report.benchmark_runs_migrated,
                        report.effectiveness_ledger_migrated,
                        report.audit_events_migrated,
                        report.kernel_events_migrated,
                        report.body_checkpoints_migrated
                    );
                    println!(
                        "  - 网格记录:     对话 {} / 文件投递 {}",
                        report.mesh_dialogues_migrated, report.mesh_transfers_migrated
                    );
                }
                StorageCommands::Sync { to, to_path } => {
                    println!("🔄 正在执行主存储 -> 分析副本 ({}) 同步 ...", to);
                    let target_path = to_path.map(PathBuf::from).unwrap_or_else(|| cfg.data_dir.join("body.duckdb"));
                    let duckdb_prov = agent_body::storage::DuckDbStorageProvider::open(&target_path)?;
                    let pipeline = agent_body::storage::SyncPipeline::new(storage.provider().clone(), std::sync::Arc::new(duckdb_prov));
                    let rep = pipeline.sync_all()?;
                    println!("✅ 分析副本同步完成！耗时: {} ms", rep.duration_ms);
                    println!("  - 纳管资产同步:   {} 个", rep.assets_synced);
                    println!("  - 变更记录同步:   {} 条", rep.changes_synced);
                    println!("  - 长期记忆同步:   {} 条", rep.memories_synced);
                    println!("  - 属性图同步:     {} 节点 / {} 边", rep.fact_nodes_synced, rep.fact_edges_synced);
                    println!(
                        "  - 拓扑与运行态:   Links {} / 活跃进程 {} / 接力胶囊 {}",
                        rep.links_synced, rep.active_processes_synced, rep.body_checkpoints_synced
                    );
                    println!(
                        "  - 审计与账本:     审计事件 {} / 效能账本 {}",
                        rep.audit_events_synced, rep.effectiveness_ledger_synced
                    );
                }
            }
        }

        Commands::Coordination { action } => {
            let engine = agent_body::coordination::CoordinationEngine::new(storage.provider().clone());
            match action {
                CoordinationCommands::Acquire { resource_type, resource_id, scope, holder_agent, holder_pid, ttl_seconds } => {
                    let req = agent_body::coordination::LockRequest {
                        resource_type: agent_body::coordination::ResourceType::from_str_loose(&resource_type),
                        resource_id,
                        scope: agent_body::coordination::LockScope::from_str_loose(&scope),
                        holder_agent,
                        holder_pid,
                        ttl_seconds,
                        metadata: None,
                    };
                    let mut res = engine.try_acquire(&req)?;
                    match &mut res {
                        agent_body::coordination::LockResult::Granted { expires_at, .. } => {
                            *expires_at = format_local_rfc3339(expires_at);
                        }
                        agent_body::coordination::LockResult::Denied {
                            holder_since,
                            expires_at,
                            ..
                        } => {
                            *holder_since = format_local_rfc3339(holder_since);
                            *expires_at = format_local_rfc3339(expires_at);
                        }
                        _ => {}
                    }
                    println!("{}", serde_json::to_string_pretty(&res)?);
                    match &res {
                        agent_body::coordination::LockResult::Granted { .. } => {}
                        agent_body::coordination::LockResult::Denied { holder_agent, .. } => {
                            anyhow::bail!(
                                "协调锁申请被拒绝: 资源已被 {} 持有 (详见上方 JSON)",
                                holder_agent
                            );
                        }
                        agent_body::coordination::LockResult::Deadlock { cycle_agents, .. } => {
                            anyhow::bail!("协调锁申请检测到死锁环: {}", cycle_agents.join(" -> "));
                        }
                        agent_body::coordination::LockResult::Timeout { wait_id, .. } => {
                            anyhow::bail!("协调锁申请超时 (wait_id={})", wait_id);
                        }
                        agent_body::coordination::LockResult::Error { message } => {
                            anyhow::bail!("协调锁申请失败: {}", message);
                        }
                    }
                }
                CoordinationCommands::List { resource_type } => {
                    let rt_opt = resource_type.as_deref().map(agent_body::coordination::ResourceType::from_str_loose);
                    let locks = engine.list_active_locks(rt_opt.as_ref())?;
                    println!("╔══════════════════════════════════════════════════════════════════════════════════════════╗");
                    println!("║                        多 Agent 协作锁全景监控看板                                       ║");
                    println!("╚══════════════════════════════════════════════════════════════════════════════════════════╝");
                    if locks.is_empty() {
                        println!("当前没有任何活跃的协作锁，所有受控资源均处于可用/空闲状态。");
                    } else {
                        println!("{:<36} {:<10} {:<24} {:<12} {:<10} {:<24}", "LOCK_ID", "TYPE", "RESOURCE_ID", "HOLDER", "SCOPE", "EXPIRES_AT");
                        println!("{:-<120}", "");
                        for l in locks {
                            let exp_local = chrono::DateTime::parse_from_rfc3339(&l.expires_at)
                                .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S %:z").to_string())
                                .unwrap_or_else(|_| l.expires_at.clone());
                            println!("{:<36} {:<10} {:<24} {:<12} {:<10} {:<26}",
                                l.lock_id,
                                l.resource_type,
                                l.resource_id,
                                l.holder_agent,
                                l.scope,
                                exp_local,
                            );
                        }
                    }
                }
                CoordinationCommands::Release {
                    lock_id,
                    resource_type,
                    resource_id,
                    holder_agent,
                    force,
                } => {
                    let (resolved_id, ok) = engine.release_flexible(
                        lock_id.as_deref(),
                        resource_type.as_deref(),
                        resource_id.as_deref(),
                        holder_agent.as_deref(),
                        force,
                    )?;
                    let display_id = resolved_id.as_deref().unwrap_or("(未匹配)");
                    if ok {
                        println!("✅ 锁 `{}` 已成功解除！(force={})", display_id, force);
                    } else if resolved_id.is_some() && !force {
                        println!(
                            "⚠️ 锁 `{}` 释放被拒绝：当前非持有者 (请指定正确的 --holder-agent 或使用 --force=true)。",
                            display_id
                        );
                        anyhow::bail!("锁 `{}` 释放被拒绝：当前非持有者", display_id);
                    } else {
                        println!("⚠️ 未找到指定锁（lock_id/资源标识均未命中活跃锁）或该锁已自动过期。");
                        anyhow::bail!("未找到活跃锁或已过期: {}", display_id);
                    }
                }
                CoordinationCommands::Renew {
                    lock_id,
                    resource_type,
                    resource_id,
                    holder_agent,
                    ttl_seconds,
                } => {
                    let outcome = engine.renew_flexible_with_session(
                        lock_id.as_deref(),
                        resource_type.as_deref(),
                        resource_id.as_deref(),
                        holder_agent.as_deref(),
                        None,
                        ttl_seconds,
                    )?;
                    println!("{}", serde_json::to_string_pretty(&outcome)?);
                }
                CoordinationCommands::Gc => {
                    let count = engine.gc_expired_locks()?;
                    println!("🧹 协作锁 GC 完成！已清理释放 {} 个过期锁。", count);
                }
                CoordinationCommands::Wait { resource_type, resource_id, scope, holder_agent, ttl_seconds, wait_timeout_ms, priority } => {
                    let req = agent_body::coordination::LockRequest {
                        resource_type: agent_body::coordination::ResourceType::from_str_loose(&resource_type),
                        resource_id,
                        scope: agent_body::coordination::LockScope::from_str_loose(&scope),
                        holder_agent,
                        holder_pid: None,
                        ttl_seconds,
                        metadata: None,
                    };
                    let res = engine.wait_and_acquire(&req, wait_timeout_ms, priority)?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                CoordinationCommands::Deadlock => {
                    let rep = engine.detect_deadlocks()?;
                    let waits = engine.list_wait_queue(None)?;
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                        "deadlock_report": rep,
                        "wait_queue_count": waits.len(),
                        "wait_queue": waits,
                    }))?);
                }
            }
        }

        Commands::Uninstall { .. } => {
            anyhow::bail!("uninstall 应由 main 入口在初始化配置前直接执行");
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
                let web_server = agent_body::web::WebServer::new(web_config, storage.provider().clone());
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
                        .unwrap_or_else(|_| serde_json::json!({}));
                    let engine = agent_body::api::hooks::AgentHookEngine::new(storage);
                    let res = engine.pre_tool_call(&tool_name, &parsed_args);
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                HooksCommands::Post { tool_name, args, success, error_output } => {
                    let parsed_args: serde_json::Value = serde_json::from_str(&args)
                        .unwrap_or_else(|_| serde_json::json!({}));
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
                    clear,
                    json,
                } => {
                    agent_body::hooks::bridge::handle_cli_read_ledger(
                        &conversation_id,
                        clear,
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
                } => {
                    let opts = agent_body::hooks::TokenAuditOptions {
                        path,
                        session,
                        latest,
                        compact_only,
                        no_cache,
                        json,
                    };
                    agent_body::hooks::bridge::handle_cli_token_audit(&opts, cfg)?;
                }
                HooksCommands::ReplayBench {
                    path,
                    session,
                    latest,
                    compact_only,
                    context_window,
                    json,
                } => {
                    let opts = agent_body::hooks::ReplayBenchOptions {
                        path,
                        session,
                        latest,
                        compact_only,
                        context_window,
                        json,
                    };
                    agent_body::hooks::bridge::handle_cli_replay_bench(&opts, cfg)?;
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
                SkillCommands::Scan => {
                    let scanner = agent_body::ecosystem::SkillCatalogScanner::new(storage.clone());
                    let (cnt, tokens) = scanner.scan_default_roots()?;
                    println!("✅ SKILL 目录扫描完成：已编目 {} 个 SKILL（若全量注入约消耗 {} tokens）", cnt, tokens);
                }
                SkillCommands::List => {
                    let list = storage.list_skills_catalog()?;
                    println!("已编目 SKILL 共 {} 个：", list.len());
                    for s in list {
                        println!("  - {} (~{} tok) -> {}", s.skill_name, s.est_tokens, s.skill_path);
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
                    println!("平台探针 `{}` 识别监听端口 {} 个：", probe.name(), ports.len());
                    for p in ports.iter().filter(|p| !p.is_system_daemon) {
                        println!("  - {}/{} {} pid={:?} {}", p.port, p.protocol, p.bind_ip, p.pid, p.process_name.as_deref().unwrap_or("-"));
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
    let existing_cfg_path = custom_config_path
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| cfg.data_dir.join("config.toml"));
    let had_existing_config = existing_cfg_path.exists();
    let prev_profile = cfg.runtime.mcp_profile.clone();
    let profile_changed_on_existing = had_existing_config && prev_profile != parsed_profile.as_str();

    let (config_path_display, data_dir, active_cfg, storage_opt) = if dry_run {
        let cfg_hint = custom_config_path
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| cfg.data_dir.join("config.toml"));
        (cfg_hint, cfg.data_dir.clone(), cfg.clone(), None)
    } else {
        let (cfg_path, mut updated_cfg) =
            Config::update_runtime_mode(custom_config_path, current_mode, None, Some(parsed_profile))?;
        updated_cfg.runtime.mcp_profile = parsed_profile.as_str().to_string();
        let storage = Storage::from_config(&updated_cfg)?;
        let ddir = updated_cfg.data_dir.clone();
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
                "agent-body body manifest",
                "agent-body preflight",
                "agent-body mcp"
            ]
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        let mode_label = if dry_run { "Dry-Run 预览 (未落盘)" } else { "已完成冷启动初始化" };
        println!("🚀 Agent Body {}: profile={} ({} 工具, tools {} B)",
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
        println!("  - 下一步: `agent-body body manifest` / 在客户端挂载 `agent-body mcp` / 运行 `agent-body memory digest` 查看只读记忆账本");
    }

    if !preflight.passed_required {
        anyhow::bail!("preflight required checks failed; run `agent-body preflight` for details");
    }
    Ok(())
}

/// 将 RFC3339 时间戳转换为宿主本地时区 RFC3339 字符串；无法解析时原样返回。
fn format_local_rfc3339(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|dt| dt.with_timezone(&chrono::Local).to_rfc3339())
        .unwrap_or_else(|_| ts.to_string())
}

#[cfg(test)]
mod tests {
    use super::format_local_rfc3339;

    #[test]
    fn test_format_local_rfc3339_preserves_instant_and_invalid_input() {
        let utc = "2026-12-14T08:00:00+00:00";
        let converted = format_local_rfc3339(utc);
        let parsed_in = chrono::DateTime::parse_from_rfc3339(utc).expect("valid utc");
        let parsed_out = chrono::DateTime::parse_from_rfc3339(&converted).expect("valid local");
        assert_eq!(parsed_in.timestamp(), parsed_out.timestamp());
        assert_eq!(format_local_rfc3339("not-a-timestamp"), "not-a-timestamp");
    }
}
