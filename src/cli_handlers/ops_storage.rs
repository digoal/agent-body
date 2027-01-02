use std::path::PathBuf;
use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_storage_restore(
    input: &std::path::Path,
    target_dir: Option<&std::path::Path>,
    cfg: &Config,
    json: bool,
) -> Result<()> {
    let dest = target_dir.unwrap_or(&cfg.data_dir);
    let report = agent_body::storage::restore_cold_snapshot(input, dest)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "♻️ 冷快照恢复完成: {} -> {} ({} B, integrity_ok={}, manifest_verified={}, audit_chain_ok={}, entries={}, config_relocated={})",
            input.display(),
            report.db_path.display(),
            report.db_bytes,
            report.integrity_ok,
            report.manifest_verified,
            report.audit_chain_ok,
            report.audit_chain_entries,
            report.config_relocated
        );
    }
    Ok(())
}

pub fn handle_storage(action: StorageCommands, cfg: &Config, storage: Storage) -> Result<()> {
    match action {
        StorageCommands::Info => {
            println!("当前活跃存储提供者: {}", storage.provider_name());
            println!("配置数据库文件路径: {:?}", cfg.db_path);
            if let Some(ref pg) = cfg.storage.pg_url {
                println!(
                    "配置 PostgreSQL URL: {}",
                    agent_body::ecosystem::contacts::sanitize_pg_endpoint(pg)
                );
            }
        }
        StorageCommands::Compact => {
            let archive_report = agent_body::storage::archive_and_prune_events_for_storage(
                &storage,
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
            let (pruned_local_assets, pruned_segments, pruned_siem_outbox) = provider
                .prune_deleted_local_assets_and_outbox(
                    agent_body::storage::event_archive::SIEM_OUTBOX_MAX_ROWS,
                    agent_body::storage::event_archive::SIEM_OUTBOX_RETENTION_DAYS,
                )?;
            let (pruned_noise_assets, pruned_noise_segments, pruned_noise_links) =
                provider.prune_noise_local_assets(&cfg.assets.ignore_patterns)?;
            let compact = provider.compact_legacy_storage()?;
            drop(provider);
            let after_bytes = std::fs::metadata(&cfg.db_path).map(|m| m.len()).unwrap_or(0);
            let reclaimed_bytes = before_bytes.saturating_sub(after_bytes);
            println!("🗜️ SQLite 存储压缩与 VACUUM 完成:");
            println!(
                "  - 转换向量记录:   assets={} | memories={} | facts={}",
                compact.assets_converted, compact.memories_converted, compact.facts_converted
            );
            println!("  - 清理归档记忆向量: {} 条", compact.archived_memories_cleared);
            println!(
                "  - 清理失效资产记录: {} 条 (已删本地文件 {} 条, 关联/孤立切片 {} 条)",
                compact.missing_assets_purged,
                pruned_local_assets,
                pruned_segments + compact.asset_segments_purged
            );
            println!(
                "  - 清理历史噪声资产: {} 条 (噪声切片 {} 条, 悬空边 {} 条)",
                pruned_noise_assets, pruned_noise_segments, pruned_noise_links
            );
            println!("  - FTS5 optimize 优化: {} 张虚表", compact.fts_tables_optimized);
            println!("  - 裁剪 siem_outbox: {} 条", pruned_siem_outbox);
            println!(
                "  - 数据库文件体积:   {:.2} MiB -> {:.2} MiB (回收 {} B)",
                before_bytes as f64 / (1024.0 * 1024.0),
                after_bytes as f64 / (1024.0 * 1024.0),
                reclaimed_bytes
            );
        }
        StorageCommands::Projections { action } => {
            crate::cli_handlers::projections::handle_projections(action, cfg, storage)?;
        }
        StorageCommands::Export { cold, output, json } => {
            if !cold {
                anyhow::bail!("目前仅支持 --cold 零停机冷快照导出模式");
            }
            let sqlite = storage.sqlite_provider().ok_or_else(|| {
                anyhow::anyhow!("当前存储后端为 {}，仅 SQLite 后端支持冷快照导出", storage.provider_name())
            })?;
            let report = sqlite.export_cold_snapshot(&output, Some(&cfg.db_path))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("🧊 SQLite 冷快照导出完成: {} ({} B, tables={}, sha256={})", report.output_path.display(), report.bytes, report.table_count, report.sha256);
            }
        }
        StorageCommands::Restore { input, target_dir, json } => {
            drop(storage);
            handle_storage_restore(&input, target_dir.as_deref(), cfg, json)?;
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
    Ok(())
}

pub fn handle_coordination(action: CoordinationCommands, _cfg: &Config, storage: Storage) -> Result<()> {
    let engine = agent_body::coordination::CoordinationEngine::new(storage.provider().clone());
    match action {
        CoordinationCommands::Acquire { resource_type, resource_id, scope, holder_agent, holder_pid, ttl_seconds } => {
            let ambient_sid = agent_body::body::agent_identity::current()
                .map(|i| i.session_id)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    std::env::var("AGENT_BODY_SESSION_ID")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                });
            let mut meta_map = serde_json::Map::new();
            if let Some(pid) = holder_pid {
                meta_map.insert("holder_pid".to_string(), serde_json::json!(pid));
            }
            if let Some(sid) = ambient_sid {
                meta_map.insert("session_id".to_string(), serde_json::json!(sid));
            }
            let metadata = (!meta_map.is_empty()).then_some(serde_json::Value::Object(meta_map));
            let req = agent_body::coordination::LockRequest {
                resource_type: agent_body::coordination::ResourceType::from_str_loose(&resource_type),
                resource_id,
                scope: agent_body::coordination::LockScope::from_str_loose(&scope),
                holder_agent,
                holder_pid,
                ttl_seconds,
                metadata,
            };
            let res = engine.try_acquire(&req)?.into_local_timestamps();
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
            lock_id_pos,
            resource_type,
            resource_id,
            holder_agent,
            force,
        } => {
            let effective_lock_id = lock_id.as_deref().or(lock_id_pos.as_deref());
            let caller_sid = agent_body::body::agent_identity::current()
                .map(|i| i.session_id)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    std::env::var("AGENT_BODY_SESSION_ID")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                });
            let (resolved_id, ok) = engine.release_flexible_with_session(
                effective_lock_id,
                resource_type.as_deref(),
                resource_id.as_deref(),
                holder_agent.as_deref(),
                caller_sid.as_deref(),
                force,
                None,
            )?;
            let display_id = resolved_id.as_deref().unwrap_or("(未匹配)");
            if ok {
                println!("✅ 锁 `{}` 已成功解除！(force={})", display_id, force);
            } else if resolved_id.is_some() && !force {
                anyhow::bail!(
                    "锁 `{}` 释放被拒绝：当前非持有者 (请指定正确的 --holder-agent 或使用 --force=true)",
                    display_id
                );
            } else {
                anyhow::bail!(
                    "未找到指定锁（lock_id/资源标识均未命中活跃锁）或该锁已自动过期: {}",
                    display_id
                );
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
            if !outcome.renewed {
                anyhow::bail!("协作锁续期失败 (renewed=false，请检查锁是否存在或持有者归属)");
            }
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
            let res = engine.wait_and_acquire(&req, wait_timeout_ms, priority)?.into_local_timestamps();
            println!("{}", serde_json::to_string_pretty(&res)?);
            match &res {
                agent_body::coordination::LockResult::Granted { .. } => {}
                agent_body::coordination::LockResult::Denied { holder_agent, .. } => {
                    anyhow::bail!("协调锁等待被拒绝: 资源已被 {} 持有 (详见上方 JSON)", holder_agent);
                }
                agent_body::coordination::LockResult::Deadlock { cycle_agents, .. } => {
                    anyhow::bail!("协调锁等待检测到死锁环: {}", cycle_agents.join(" -> "));
                }
                agent_body::coordination::LockResult::Timeout { wait_id, .. } => {
                    anyhow::bail!("协调锁等待超时 (wait_id={})", wait_id);
                }
                agent_body::coordination::LockResult::Error { message } => {
                    anyhow::bail!("协调锁等待失败: {}", message);
                }
            }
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
    Ok(())
}
