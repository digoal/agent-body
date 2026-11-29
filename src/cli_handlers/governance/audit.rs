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
                            r.created_at,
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
            AuditCommands::Verify { path, require_signed, pubkey, json } => {
                let p = path
                    .map(std::path::PathBuf::from)
                    .or_else(agent_body::audit::chain::default_path)
                    .ok_or_else(|| anyhow::anyhow!("审计链已通过 AGENT_BODY_AUDIT_CHAIN=off 关闭，请用 --path 指定账本"))?;
                let rep = agent_body::audit::chain::verify_with(
                    &p,
                    &agent_body::audit::chain::VerifyOpts { require_signed, trusted_pubkey: pubkey },
                )?;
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
            }
            AuditCommands::Agent { agent_id, path, limit, export, json } => {
                let p = path
                    .map(std::path::PathBuf::from)
                    .or_else(agent_body::audit::chain::default_path)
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
            AuditCommands::Eagle { subcommand } => {
                use agent_body::audit::eagle::{
                    aggregate_agent, aggregate_session, collect_events, diagnose_events,
                    EagleThresholds,
                };
                match subcommand {
                    EagleCommands::Session { path, client, agent_id, json } => {
                        let pbuf = path.as_deref().map(std::path::PathBuf::from);
                        let (events, metas) = collect_events(
                            None,
                            pbuf.as_deref(),
                            client.as_deref(),
                            agent_id.as_deref(),
                            1,
                            None,
                        )?;
                        let th = EagleThresholds::default();
                        let rep = aggregate_session(&events, th.context_window_tokens);
                        if json {
                            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "meta": metas, "session": rep }))?);
                        } else {
                            println!(
                                "🦅 Eagle Session: {} | agent={} | client={} | turns={} | tools={} | peak_ctx={} | out={}B | unknown={}",
                                rep.session_id, rep.agent_id, rep.client, rep.llm_turns, rep.tool_calls, rep.peak_context_tokens, rep.total_out_bytes, rep.unknown_events
                            );
                            for t in rep.top_tools.iter().take(6) {
                                println!("  - {:<22} calls={:<4} fail={:<3} out={}B", t.name, t.calls, t.failures, t.out_bytes);
                            }
                        }
                    }
                    EagleCommands::Agent { agent_id, client, latest, window, json } => {
                        let (events, _) = collect_events(
                            Some(&storage),
                            None,
                            client.as_deref(),
                            agent_id.as_deref(),
                            latest,
                            Some(&window),
                        )?;
                        let rep = aggregate_agent(&events, agent_id.as_deref());
                        if json {
                            println!("{}", serde_json::to_string_pretty(&rep)?);
                        } else {
                            println!(
                                "🦅 Eagle Agent: {} | sessions={} | events={} | fail_rate={:.1}% | est_tok={}",
                                rep.agent_id, rep.sessions, rep.total_events, rep.failure_rate_pct, rep.total_est_tokens
                            );
                            for ed in &rep.edges {
                                println!(
                                    "  - edge={:<5} calls={:<5} fail={:<3} ({:.1}%) p50={}us p95={}us bytes={}",
                                    ed.edge.as_str(), ed.calls, ed.failures, ed.fail_rate_pct, ed.p50_us, ed.p95_us, ed.total_bytes
                                );
                            }
                        }
                    }
                    EagleCommands::Trend { agent_id, latest, window, json } => {
                        let (events, _) = collect_events(
                            Some(&storage),
                            None,
                            None,
                            agent_id.as_deref(),
                            latest,
                            Some(&window),
                        )?;
                        let rep = aggregate_agent(&events, agent_id.as_deref());
                        if json {
                            println!("{}", serde_json::to_string_pretty(&rep.daily_trend)?);
                        } else {
                            println!("📈 Eagle Trend (agent={}):", rep.agent_id);
                            for b in &rep.daily_trend {
                                println!("  {} | calls={} | fail={} | out={}B | est_tok={}", b.date, b.calls, b.failures, b.out_bytes, b.est_tokens);
                            }
                        }
                    }
                    EagleCommands::Diagnose { path, client, agent_id, latest, window, json } => {
                        let pbuf = path.as_deref().map(std::path::PathBuf::from);
                        let (events, _) = collect_events(
                            if pbuf.is_some() { None } else { Some(&storage) },
                            pbuf.as_deref(),
                            client.as_deref(),
                            agent_id.as_deref(),
                            latest,
                            Some(&window),
                        )?;
                        let th = EagleThresholds::default();
                        let rep = diagnose_events(&events, &th);
                        if json {
                            println!("{}", serde_json::to_string_pretty(&rep)?);
                        } else {
                            println!(
                                "🩺 Eagle Diagnose ({} events) | efficiency={} | stability={} | context_quality={} | recall_used_signal={}",
                                rep.total_events,
                                rep.scores.efficiency.score,
                                rep.scores.stability.score,
                                rep.scores.context_quality.score,
                                rep.recall_used_weak_signal
                            );
                            if rep.findings.is_empty() {
                                println!("  ✅ 未命中 R1~R7 异常规则");
                            } else {
                                for f in &rep.findings {
                                    println!("  [{}][{}] {} — {} | 处方: {}", f.rule_id, f.severity, f.title, f.evidence, f.prescription);
                                }
                            }
                        }
                    }
                    EagleCommands::Export { output, path, client, agent_id, latest, window } => {
                        let pbuf = path.as_deref().map(std::path::PathBuf::from);
                        let (events, metas) = collect_events(
                            if pbuf.is_some() { None } else { Some(&storage) },
                            pbuf.as_deref(),
                            client.as_deref(),
                            agent_id.as_deref(),
                            latest,
                            Some(&window),
                        )?;
                        let payload = serde_json::json!({
                            "generated_at": chrono::Utc::now().to_rfc3339(),
                            "count": events.len(),
                            "metas": metas,
                            "events": events,
                        });
                        let out_path = std::path::Path::new(&output);
                        if let Some(parent) = out_path.parent() {
                            if !parent.as_os_str().is_empty() {
                                std::fs::create_dir_all(parent)?;
                            }
                        }
                        std::fs::write(out_path, serde_json::to_string_pretty(&payload)?)?;
                        println!("📦 Eagle 事件已导出 {} ({} 条)", output, payload["count"]);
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
                let fb_path = agent_body::feedback::FeedbackEngine::default_feedback_path();
                let rep = AuditEvolutionAnalyzer::run_evolution_cycle(
                    &storage,
                    Some(&fb_path),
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
        }

    Ok(())
}
