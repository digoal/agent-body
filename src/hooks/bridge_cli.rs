//! CLI 零 DB 子命令入口辅助（自 `bridge.rs` 拆分以维持单文件 <=1000 生产行卫生门禁）

use anyhow::Result;
use serde_json::json;

use crate::config::Config;
use crate::hooks::{ReadLedgerStore, TokenGuardPolicy};

/// CLI 零 DB 文件骨架提取 (`agent-body hooks outline <path>`)
pub fn handle_cli_outline(
    path: &std::path::Path,
    max_items: usize,
    after_line: Option<usize>,
    max_bytes: usize,
    json_out: bool,
) -> Result<()> {
    let outline = crate::hooks::extract_file_outline(path, max_items)?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&outline)?);
        return Ok(());
    }
    if let Some(compact) = crate::hooks::format_outline_compact(&outline, after_line, max_bytes) {
        println!("{}", compact);
    } else {
        println!(
            "[agent-body 文件骨架导览] {} ({}, {}L) 未检测到结构化符号。",
            outline.path, outline.language, outline.total_lines
        );
    }
    Ok(())
}

/// CLI 零 DB Transcript Token 归因审计 (`agent-body hooks token-audit`)
/// 当传入 `--sovereign` 时升级为跨大脑主权效能与护城河账本（若存在 DB 则只读附着象限 C 稳态）
pub fn handle_cli_token_audit(
    opts: &crate::hooks::TokenAuditOptions,
    cfg: &Config,
) -> Result<()> {
    let policy = TokenGuardPolicy::from_config(cfg);
    if opts.sovereign {
        let storage = if cfg.db_path.is_file() {
            crate::storage::Storage::open(&cfg.db_path).ok()
        } else {
            None
        };
        let report = crate::hooks::SovereignLedgerEngine::build_default_host(
            opts,
            &policy,
            storage.as_ref(),
        )?;
        if opts.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!("{}", crate::hooks::format_sovereign_ledger_table(&report));
        }
        return Ok(());
    }
    crate::hooks::run_token_audit_cli(opts, &policy)
}

/// CLI 零 DB 离线 Transcript 回放 A/B Benchmark (`agent-body hooks replay-bench`)
pub fn handle_cli_replay_bench(
    opts: &crate::hooks::ReplayBenchOptions,
    cfg: &Config,
) -> Result<()> {
    let policy = TokenGuardPolicy::from_config(cfg);
    crate::hooks::run_replay_bench_cli(opts, &policy)
}

/// CLI 生产摩擦与失败事件同构回归样本收割 (`agent-body hooks harvest`)
/// 当 `open_db && opts.include_audit && cfg.db_path.is_file()` 时只读附着 `audit_events`；否则零 DB 运行。
pub fn handle_cli_harvest(
    opts: &crate::hooks::HarvestOptions,
    cfg: &Config,
    open_db: bool,
) -> Result<()> {
    let policy = TokenGuardPolicy::from_config(cfg);
    let storage = if open_db && opts.include_audit && cfg.db_path.is_file() {
        crate::storage::Storage::open(&cfg.db_path).ok()
    } else {
        None
    };
    crate::hooks::run_harvest_cli(opts, storage.as_ref(), &policy)
}

/// CLI 零 DB 会话读账本排查/清理 (`agent-body hooks read-ledger <conv_id>`)
pub fn handle_cli_read_ledger(conversation_id: &str, clear: bool, json_out: bool) -> Result<()> {
    handle_cli_read_ledger_with_cross(Some(conversation_id), false, clear, json_out)
}

/// CLI 零 DB 会话读账本与跨会话摘要缓存排查/清理 (`agent-body hooks read-ledger [conv_id] [--cross-session]`)
pub fn handle_cli_read_ledger_with_cross(
    conversation_id: Option<&str>,
    cross_session: bool,
    clear: bool,
    json_out: bool,
) -> Result<()> {
    handle_cli_read_ledger_full(conversation_id, cross_session, clear, false, json_out)
}

/// CLI 零 DB 会话读账本与跨会话摘要缓存排查/失效裁剪/清理入口
pub fn handle_cli_read_ledger_full(
    conversation_id: Option<&str>,
    cross_session: bool,
    clear: bool,
    prune_stale: bool,
    json_out: bool,
) -> Result<()> {
    handle_cli_read_ledger_with_reason(
        conversation_id,
        cross_session,
        clear,
        prune_stale,
        None,
        json_out,
    )
}

/// CLI 零 DB 会话读账本与跨会话摘要缓存排查/按失效原因过滤与定向裁剪入口
pub fn handle_cli_read_ledger_with_reason(
    conversation_id: Option<&str>,
    cross_session: bool,
    clear: bool,
    prune_stale: bool,
    stale_reason: Option<&str>,
    json_out: bool,
) -> Result<()> {
    if prune_stale && !cross_session {
        anyhow::bail!("--prune-stale 仅适用于跨会话摘要缓存，请同时传入 --cross-session");
    }
    if stale_reason.is_some_and(|s| !s.trim().is_empty()) && !cross_session {
        anyhow::bail!("--stale-reason 仅适用于跨会话摘要缓存，请同时传入 --cross-session");
    }
    let store = ReadLedgerStore::default_host();
    if cross_session {
        if clear {
            let removed = store.clear_cross_session()?;
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "cross_session": true,
                        "cleared": removed,
                    }))?
                );
            } else {
                println!(
                    "[ReadLedger] 跨会话摘要缓存{}",
                    if removed { "已清理" } else { "不存在或已为空" }
                );
            }
            return Ok(());
        }
        if prune_stale {
            let res = store.prune_stale_cross_session_by_reason(false, stale_reason)?;
            if json_out {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                let r = &res.removed_by_reason;
                println!(
                    "[ReadLedger] 跨会话失效摘要已清理: 扫描={} | 移除失效={} (变更={} / 缺失={} / 过期={}) | 保留={}",
                    res.scanned_entries,
                    res.removed_entries,
                    r.modified_on_disk,
                    r.missing_on_disk,
                    r.ttl_expired,
                    res.remaining_entries
                );
            }
            return Ok(());
        }
        let target_reason =
            crate::hooks::CrossSessionStaleBreakdown::parse_reason_filter(stale_reason)?;
        let mut summary = store.inspect_cross_session();
        if let Some(reason) = target_reason {
            summary.entries.retain(|e| e.freshness_status == reason);
        }
        if json_out {
            println!("{}", serde_json::to_string_pretty(&summary)?);
        } else {
            let sb = &summary.stale_by_reason;
            println!(
                "[ReadLedger] 跨会话摘要缓存: {} | 条目={}/{} (新鲜={} / 失效={} [变更={}, 缺失={}, 过期={}]) | 多客户端共享={} | 复用命中={} (跨客户端={}) | 累计净省={} B",
                summary.index_path,
                summary.total_entries,
                summary.max_entries,
                summary.fresh_entries,
                summary.stale_entries,
                sb.modified_on_disk,
                sb.missing_on_disk,
                sb.ttl_expired,
                summary.multi_client_shared_entries,
                summary.total_reuse_hits,
                summary.cross_client_reuse_hits,
                summary.total_net_saved_bytes
            );
            for ws in &summary.by_workspace {
                println!(
                    "  [Workspace] {} | 条目={}(新鲜={}/失效={}) | 多客户端共享={} | 复用={}(跨客户端={}) | 净省={} B | 客户端={}",
                    ws.workspace_root,
                    ws.total_entries,
                    ws.fresh_entries,
                    ws.stale_entries,
                    ws.multi_client_shared_entries,
                    ws.reuse_hits,
                    ws.cross_client_reuse_hits,
                    ws.net_saved_bytes,
                    if ws.observed_clients.is_empty() {
                        "-".to_string()
                    } else {
                        ws.observed_clients.join(",")
                    }
                );
            }
            for e in &summary.entries {
                let clients_tag = if e.observed_clients.is_empty() {
                    "-".to_string()
                } else {
                    e.observed_clients.join(",")
                };
                println!(
                    "  - [{} | {}] {} ({}, {}L, {}B, head=L1~{}, hits={}, net={}B)",
                    e.freshness_status,
                    clients_tag,
                    e.path,
                    e.language,
                    e.total_lines,
                    e.size,
                    e.head_end_line,
                    e.reuse_hits,
                    e.cumulative_net_saved_bytes
                );
            }
        }
        return Ok(());
    }
    let conversation_id = conversation_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("请指定 conversation_id，或传入 --cross-session"))?;
    if clear {
        let removed = store.clear_session(conversation_id)?;
        if json_out {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "conversation_id": conversation_id,
                    "cleared": removed,
                }))?
            );
        } else {
            println!(
                "[ReadLedger] 会话 `{}` 账本{}",
                conversation_id,
                if removed { "已清理" } else { "不存在或已为空" }
            );
        }
        return Ok(());
    }
    let summary = store.inspect_session(conversation_id);
    if json_out {
        println!("{}", serde_json::to_string_pretty(&summary)?);
        return Ok(());
    }
    println!(
        "[ReadLedger] 会话: {} | Epoch: {} | Reads: {} | Denies: {} | EstSavedLines: {} | Files: {}",
        summary.conversation_id,
        summary.epoch,
        summary.total_reads,
        summary.total_denies,
        summary.estimated_saved_lines,
        summary.files.len()
    );
    for f in &summary.files {
        let ranges = f
            .covered_ranges
            .iter()
            .map(|(s, e)| format!("L{}~{}", s, e))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "  - {} ({}L, step={}): [{}]",
            f.path, f.total_lines, f.last_step, ranges
        );
    }
    for sub in &summary.subagents {
        println!(
            "  [Subagent {}] Epoch: {} | Reads: {} | Denies: {} | EstSavedLines: {} | Files: {}",
            sub.agent_id,
            sub.epoch,
            sub.total_reads,
            sub.total_denies,
            sub.estimated_saved_lines,
            sub.files.len()
        );
    }
    Ok(())
}
