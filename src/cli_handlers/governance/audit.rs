use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

#[allow(unused_variables)]
pub(super) fn handle_audit(action: AuditCommands, cfg: &Config, storage: Storage) -> Result<()> {
        use agent_body::audit::AuditEvolutionAnalyzer;
        use agent_body::storage::duckdb_analytics::{AnalyticsProvider, DuckDbAnalyticsEngine};
        use agent_body::storage::models::AuditQueryFilter;

        match action {
            AuditCommands::Query {
                domain,
                actor_kind,
                category,
                outcome,
                trace_id,
                target,
                window,
                limit,
                json,
            } => {
                let rows = storage.query_audit_events(&AuditQueryFilter {
                    domain,
                    actor_kind,
                    category,
                    action: None,
                    outcome,
                    trace_id,
                    session_id: None,
                    target_contains: target,
                    window: Some(window),
                    limit,
                })?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&rows)?);
                } else {
                    println!("📜 双域行为审计明细 (共 {} 条):", rows.len());
                    for r in &rows {
                        println!(
                            "  [{}] {} | {} | {}.{} | outcome={} | target={} | trace={}",
                            agent_body::coordination::format_local_rfc3339(&r.created_at),
                            r.domain,
                            r.actor_kind,
                            r.category,
                            r.action,
                            r.outcome,
                            r.target_id,
                            r.trace_id
                        );
                    }
                }
            }
            AuditCommands::Verify {
                path,
                require_signed,
                pubkey,
                reconcile_projection,
                projection_limit,
                json,
            } => {
                let p = path
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        if let Ok(env_p) = std::env::var("AGENT_BODY_AUDIT_CHAIN") {
                            let trimmed = env_p.trim();
                            if trimmed.eq_ignore_ascii_case("off") || trimmed.is_empty() {
                                None
                            } else {
                                Some(std::path::PathBuf::from(trimmed))
                            }
                        } else {
                            Some(cfg.data_dir.join("audit_chain.jsonl"))
                        }
                    })
                    .ok_or_else(|| anyhow::anyhow!("审计链已通过 AGENT_BODY_AUDIT_CHAIN=off 关闭，请用 --path 指定账本"))?;
                let rep = agent_body::audit::chain::verify_with(
                    &p,
                    &agent_body::audit::chain::VerifyOpts { require_signed, trusted_pubkey: pubkey },
                )?;
                if !reconcile_projection {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else if rep.ok {
                        println!("✅ 审计链完整: {} 条, 签名有效 {} 条 ({}) — {}", rep.total, rep.signed, rep.path, rep.reason);
                    } else {
                        println!(
                            "❌ 审计链断裂于第 {} 行: {} ({})",
                            rep.broken_at.unwrap_or(0),
                            rep.reason,
                            rep.path
                        );
                    }
                    if !rep.ok {
                        std::process::exit(2);
                    }
                } else {
                    let digest = agent_body::storage::canonical::reconcile_audit_projection_digest(
                        storage.provider().as_ref(),
                        projection_limit,
                    )?;
                    let canonical_records: Vec<_> =
                        agent_body::storage::canonical::load_canonical_audit_events(
                            storage.provider().as_ref(),
                        )?
                        .into_iter()
                        .map(|payload| payload.audit_record)
                        .collect();
                    let expected_chain_events = canonical_records
                        .iter()
                        .filter(|rec| agent_body::audit::chain::should_record_in_chain(rec))
                        .count();
                    let (actual_chain_events, chain_first_diff) =
                        agent_body::audit::chain_projection::check(&p, &canonical_records)?;
                    let chain_in_sync = chain_first_diff.is_none();
                    let chain_coverage = serde_json::json!({
                        "expected_chain_events": expected_chain_events,
                        "actual_chain_events": actual_chain_events,
                        "in_sync": chain_in_sync,
                        "first_difference": chain_first_diff,
                    });
                    let pending_kernel_intents: Option<usize> = {
                        #[cfg(feature = "kernel-runtime")]
                        {
                            let resolved_db_path =
                                agent_body::body::capsule_lease::resolve_storage_data_dir(&storage)
                                    .and_then(|data_dir| {
                                        if let Some(sp) = storage.sqlite_provider() {
                                            let conn = sp.conn();
                                            let guard = conn.lock().ok()?;
                                            let path = guard.path()?;
                                            if !path.is_empty() {
                                                let p = std::path::PathBuf::from(path);
                                                if p.exists() {
                                                    return Some(p);
                                                }
                                            }
                                        }
                                        let fallback = data_dir.join("body.db");
                                        fallback.exists().then_some(fallback)
                                    });
                            match resolved_db_path {
                                Some(db_path) => match agent_body::body::kernel_runtime::KernelRuntimeBridge::pending_audit_intents(&db_path, 50) {
                                    Ok(intents) => Some(intents.len()),
                                    Err(e) => {
                                        eprintln!(
                                            "⚠️ 读取 KernelRuntimeBridge pending_audit_intents 失败 ({}): {}",
                                            db_path.display(),
                                            e
                                        );
                                        None
                                    }
                                },
                                None => None,
                            }
                        }
                        #[cfg(not(feature = "kernel-runtime"))]
                        {
                            None
                        }
                    };
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "chain": rep,
                                "canonical_projection": digest,
                                "chain_coverage": chain_coverage,
                                "pending_kernel_intents": pending_kernel_intents,
                                "ok": rep.ok && digest.in_sync && chain_in_sync,
                            }))?
                        );
                    } else {
                        if rep.ok {
                            println!("✅ 审计链完整: {} 条, 签名有效 {} 条 ({}) — {}", rep.total, rep.signed, rep.path, rep.reason);
                        } else {
                            println!(
                                "❌ 审计链断裂于第 {} 行: {} ({})",
                                rep.broken_at.unwrap_or(0),
                                rep.reason,
                                rep.path
                            );
                        }
                        if digest.in_sync {
                            let prefix = &digest.canonical_sha256[..12.min(digest.canonical_sha256.len())];
                            println!(
                                "✅ 规范流↔投影摘要一致: canonical={} / projection={} (sha256={}...)",
                                digest.canonical_count, digest.projection_count, prefix
                            );
                        } else {
                            println!(
                                "⚠️ 规范流↔投影存在漂移: canonical={} / projection={} | 缺投影={} | 缺规范={} (建议运行 agent-body storage projections rebuild 检查修复)",
                                digest.canonical_count,
                                digest.projection_count,
                                digest.missing_in_projection,
                                digest.missing_in_canonical
                            );
                        }
                        if chain_in_sync {
                            println!(
                                "✅ JSONL 链覆盖率一致: expected={} / actual={}",
                                expected_chain_events, actual_chain_events
                            );
                        } else {
                            println!(
                                "⚠️ JSONL 链覆盖率漂移: expected={} / actual={} ({})",
                                expected_chain_events,
                                actual_chain_events,
                                chain_first_diff.as_deref().unwrap_or("unknown")
                            );
                        }
                        match pending_kernel_intents {
                            Some(0) => println!("✅ 内核待决审计 intent: 0"),
                            Some(n) => println!(
                                "⚠️ 内核待决审计 intent: {} 条（建议核查未完成 completion 的 L2/L3 动作）",
                                n
                            ),
                            None => {
                                #[cfg(feature = "kernel-runtime")]
                                println!("ℹ️ 内核待决审计 intent: 不可用（未命中真实文件 DB 或读取失败）");
                                #[cfg(not(feature = "kernel-runtime"))]
                                println!("ℹ️ 内核待决审计 intent: n/a（当前构建未启用 kernel-runtime feature）");
                            }
                        }
                    }
                    if !rep.ok {
                        std::process::exit(2);
                    } else if !digest.in_sync || !chain_in_sync {
                        std::process::exit(3);
                    }
                }
            }
            AuditCommands::Agent { agent_id, path, limit, export, json } => {
                let p = path
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        if let Ok(env_p) = std::env::var("AGENT_BODY_AUDIT_CHAIN") {
                            let trimmed = env_p.trim();
                            if trimmed.eq_ignore_ascii_case("off") || trimmed.is_empty() {
                                None
                            } else {
                                Some(std::path::PathBuf::from(trimmed))
                            }
                        } else {
                            Some(cfg.data_dir.join("audit_chain.jsonl"))
                        }
                    })
                    .ok_or_else(|| anyhow::anyhow!("审计链已通过 AGENT_BODY_AUDIT_CHAIN=off 关闭，请用 --path 指定账本"))?;
                if let Some(out) = export {
                    let pack = agent_body::audit::chain::export_pack(
                        &p,
                        agent_id.as_deref(),
                        std::path::Path::new(&out),
                    )?;
                    println!(
                        "📦 证据包已导出 {} ({} 条, 条目哈希自检={}, 整链完整={})",
                        out,
                        pack.entries.len(),
                        pack.entries_hash_ok,
                        pack.chain_verify.ok
                    );
                } else {
                    let mut rows = agent_body::audit::chain::read_entries(&p, agent_id.as_deref())?;
                    let skip = rows.len().saturating_sub(limit.max(1));
                    let rows: Vec<_> = rows.drain(skip..).collect();
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rows)?);
                    } else {
                        println!("🧾 Agent 行为链 (共 {} 条):", rows.len());
                        for r in &rows {
                            println!(
                                "  #{} [{}] {} | session={} | {} | target={} | {}",
                                r.seq, r.ts, r.agent_id, r.session_id, r.action, r.target, r.outcome
                            );
                        }
                    }
                }
            }
            AuditCommands::Summary { window, days, json } => {
                let summary = storage.audit_domain_summary(&window)?;
                let olap = DuckDbAnalyticsEngine::from_synced_audit_events(storage.provider().clone())
                    .and_then(|eng| eng.audit_analytics_summary(days))
                    .ok();
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "summary": summary,
                            "olap": olap,
                        }))?
                    );
                } else {
                    println!(
                        "📊 双域行为审计汇总 ({}): 总计 {} 条 | IN_AGENT={} | OUT_OF_AGENT={} | 异常拦截={} | 自愈={}",
                        summary.window,
                        summary.total_events,
                        summary.in_agent_count,
                        summary.out_of_agent_count,
                        summary.failed_or_blocked_count,
                        summary.recovered_count
                    );
                    if let Some(o) = olap {
                        for top in o.top_actions.iter().take(10) {
                            println!(
                                "  - [{}] {}.{} ({}) -> {} 次 (avg {:.0} μs)",
                                top.domain, top.category, top.action, top.outcome, top.hit_count, top.avg_elapsed_us
                            );
                        }
                    }
                }
            }
            AuditCommands::Trace { trace_id, json } => {
                let rows = storage.query_audit_events(&AuditQueryFilter {
                    trace_id: Some(trace_id.clone()),
                    limit: 100,
                    ..Default::default()
                })?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&rows)?);
                } else {
                    println!("🔗 Trace `{}` 因果链路 ({} 条):", trace_id, rows.len());
                    for r in &rows {
                        println!(
                            "  [{}] {} | {}.{} | outcome={} | delta={}",
                            r.created_at, r.domain, r.category, r.action, r.outcome, r.before_after_delta
                        );
                    }
                }
            }
            AuditCommands::Evolve {
                auto_feedback,
                min_hits,
                json,
            } => {
                let fb_path = agent_body::feedback::FeedbackEngine::find_existing_feedback_path();
                let rep = AuditEvolutionAnalyzer::run_evolution_cycle(
                    &storage,
                    fb_path.as_deref(),
                    auto_feedback,
                    min_hits,
                )?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "🧬 审计驱动自进化完成: 评估 {} 条 | 租约降级 {:?} | 租约康复 {:?} | 摩擦热点 {} | 新增反馈 {:?} | 目录规则候选 {}",
                        rep.evaluated_events,
                        rep.downgraded_targets,
                        rep.rehabilitated_targets,
                        rep.friction_hotspots.len(),
                        rep.feedback_items_created,
                        rep.placement_candidates.len()
                    );
                }
            }
            AuditCommands::Export { output_path, json } => {
                let resolved_out = output_path.unwrap_or_else(|| {
                    cfg.effective_temp_dir()
                        .join("audit_events_export.csv")
                        .to_string_lossy()
                        .to_string()
                });
                let eng = DuckDbAnalyticsEngine::from_synced_audit_events(storage.provider().clone())?;
                let exp = eng.export_to_parquet("audit_events", &resolved_out)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&exp)?);
                } else {
                    println!(
                        "📦 已导出 audit_events ({} 行, {} 字节) 至 {}",
                        exp.row_count, exp.file_size_bytes, exp.output_path
                    );
                }
            }
            AuditCommands::FlushOutbox { path, json } => {
                let outbox_path = path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| cfg.data_dir.join("audit-outbox.jsonl"));
                let flushed = agent_body::storage::canonical::flush_audit_outbox(
                    storage.provider().as_ref(),
                    &outbox_path,
                )?;
                let remaining_pending = agent_body::storage::canonical::pending_audit_intents(
                    storage.provider().as_ref(),
                    200,
                )
                .map(|v| v.len())
                .unwrap_or(0);
                let out = serde_json::json!({
                    "flushed": flushed,
                    "path": outbox_path.display().to_string(),
                    "remaining_pending_intents": remaining_pending,
                });
                if json {
                    println!("{}", serde_json::to_string_pretty(&out)?);
                } else {
                    println!(
                        "🔁 规范审计 outbox 回放完成: flushed={} | 剩余挂起 intent={} | path={}",
                        flushed,
                        remaining_pending,
                        outbox_path.display()
                    );
                }
            }
            AuditCommands::SiemExport {
                format,
                output,
                webhook_url,
                limit,
                timeout_secs,
            } => {
                let payload = agent_body::audit::siem::export_outbox_records(
                    storage.provider().as_ref(),
                    &format,
                    limit,
                )?;
                let mut delivered = false;
                if let Some(out_path) = output {
                    let target = std::path::PathBuf::from(&out_path);
                    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&target, &payload)?;
                    println!(
                        "📦 SIEM 审计导出已写入 {} ({} 字节, format={})",
                        target.display(),
                        payload.len(),
                        format
                    );
                    delivered = true;
                }
                if let Some(url) = webhook_url {
                    let content_type = match format.trim().to_ascii_lowercase().as_str() {
                        "otlp_json" | "otlp-json" => "application/json",
                        _ => "application/x-ndjson",
                    };
                    let status = agent_body::audit::siem::push_webhook(
                        &url,
                        content_type,
                        &payload,
                        timeout_secs,
                    )?;
                    println!(
                        "🚀 SIEM webhook 推送成功: HTTP {} ({}, format={})",
                        status, url, format
                    );
                    delivered = true;
                }
                if !delivered && !payload.is_empty() {
                    println!("{}", payload);
                }
            }
        }

    Ok(())
}
