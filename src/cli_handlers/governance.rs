use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_governance(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    match cmd {
        Commands::Bench { action } => {
            use agent_body::benchmark::ledger::EffectivenessLedger;
            use agent_body::benchmark::provenance::ProvenanceRule;
            use agent_body::benchmark::report::{
                render_csv_report, render_markdown_report, BenchmarkReportPayload,
            };
            use agent_body::benchmark::workloads::list_workload_specs;
            use agent_body::benchmark::BenchmarkEngine;

            match action {
                BenchCommands::Workloads => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "workloads": list_workload_specs(),
                            "provenance_rules": ProvenanceRule::list_all(),
                        }))?
                    );
                }
                BenchCommands::Run { suite, save } => {
                    let report = BenchmarkEngine::run_suite(
                        storage.provider().clone(),
                        &suite,
                        save,
                        None,
                    )?;
                    println!("{}", render_markdown_report(&report)?);
                }
                BenchCommands::Report { run_id, format } => {
                    let rec_opt = if let Some(id) = run_id {
                        storage.get_benchmark_run(&id)?
                    } else {
                        storage.list_benchmark_runs(1)?.into_iter().next()
                    };
                    let Some(rec) = rec_opt else {
                        println!("尚无基准评测记录，请先运行 `agent-body bench run`");
                        return Ok(());
                    };
                    let payload = BenchmarkReportPayload::from_record(&rec);
                    match format.as_str() {
                        "json" => println!("{}", serde_json::to_string_pretty(&payload)?),
                        "csv" => println!("{}", render_csv_report(&payload)?),
                        _ => println!("{}", render_markdown_report(&payload)?),
                    }
                }
                BenchCommands::Ledger { window, tool, limit } => {
                    let summary = storage.query_effectiveness_ledger(&window, tool.as_deref(), limit)?;
                    println!("{}", serde_json::to_string_pretty(&summary)?);
                }
                BenchCommands::Compare { run_a, run_b } => {
                    let a = storage.get_benchmark_run(&run_a)?
                        .ok_or_else(|| anyhow::anyhow!("未找到基准批次: {}", run_a))?;
                    let b = storage.get_benchmark_run(&run_b)?
                        .ok_or_else(|| anyhow::anyhow!("未找到基准批次: {}", run_b))?;
                    let diff = EffectivenessLedger::compare_runs(&a, &b);
                    println!("{}", serde_json::to_string_pretty(&diff)?);
                }
                BenchCommands::Export { format, out } => {
                    let rec = storage.list_benchmark_runs(1)?
                        .into_iter()
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("尚无基准评测记录可导出"))?;
                    let payload = BenchmarkReportPayload::from_record(&rec);
                    let content = match format.as_str() {
                        "json" => serde_json::to_string_pretty(&payload)?,
                        "csv" => render_csv_report(&payload)?,
                        _ => render_markdown_report(&payload)?,
                    };
                    if let Some(path) = out {
                        if let Some(parent) = std::path::Path::new(&path).parent() {
                            if !parent.as_os_str().is_empty() {
                                std::fs::create_dir_all(parent)?;
                            }
                        }
                        std::fs::write(&path, &content)?;
                        println!("✅ 已导出实证基准报告至: {} (SHA-256: {})", path, payload.report_sha256);
                    } else {
                        println!("{}", content);
                    }
                }
                BenchCommands::Reset => {
                    let cleaned = BenchmarkEngine::reset_sandbox(storage.provider().as_ref())?;
                    println!("✅ 已清理 {} 条 bench:* 沙盒状态", cleaned);
                }
                BenchCommands::Competitors { track, format } => {
                    let suite = if track.eq_ignore_ascii_case("all") {
                        "competitors".to_string()
                    } else if track.to_ascii_uppercase().starts_with("COMP-") {
                        track
                    } else {
                        format!("COMP-{}", track.to_ascii_uppercase())
                    };
                    let report = BenchmarkEngine::run_suite(
                        storage.provider().clone(),
                        &suite,
                        false,
                        Some("bench:comp"),
                    )?;
                    match format.as_str() {
                        "json" => println!("{}", serde_json::to_string_pretty(&report)?),
                        "csv" => println!("{}", render_csv_report(&report)?),
                        _ => println!("{}", render_markdown_report(&report)?),
                    }
                }
            }
        }

        Commands::Feedback { action } => {
            let t0 = std::time::Instant::now();
            let fb_path = agent_body::feedback::FeedbackEngine::default_feedback_path();
            match action {
                FeedbackCommands::List => {
                    let items = agent_body::feedback::FeedbackEngine::list_items(&fb_path)?;
                    println!("📋 反馈总账 ({}, 共 {} 条):", fb_path.display(), items.len());
                    for it in &items {
                        println!("  - [{}][{}] {} ({})", it.id, it.priority, it.title, it.status);
                    }
                }
                FeedbackCommands::Add { category, priority, title, evidence, target } => {
                    let item = agent_body::feedback::FeedbackEngine::add_item(
                        &fb_path, &category, &priority, &title, &evidence, &target,
                    )?;
                    println!("✅ 已写入反馈 {}: [{}] {}", item.id, item.priority, item.title);
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_feedback",
                        &item.title,
                        t0.elapsed().as_micros() as i64,
                    );
                }
                FeedbackCommands::Sync => {
                    let provider_ref = storage.provider().clone();
                    let added = agent_body::feedback::FeedbackEngine::sync_verified_to_memories(
                        &fb_path, &storage,
                    )?;
                    println!("✅ 已将 {} 条已验证反馈沉淀至长期记忆库 (memories)", added);
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        provider_ref.as_ref(),
                        "cli",
                        "body_feedback",
                        &format!("synced {} items", added),
                        t0.elapsed().as_micros() as i64,
                    );
                }
                FeedbackCommands::Reconcile { json } => {
                    let rep = agent_body::feedback::probes::FreshnessReconciler::reconcile(&storage)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!(
                            "🧹 全生命周期新鲜度对账完成 ({} μs): 检查资产 {} | 标记失活 {} | 内容漂移失效写穿 {} | 剪枝幽灵节点 {} | 归档重复记忆 {} | 过期 CodeGraph 仓库 {:?}",
                            rep.elapsed_us,
                            rep.checked_assets,
                            rep.missing_assets_marked,
                            rep.drifted_assets_refreshed,
                            rep.ghost_fact_nodes_pruned,
                            rep.duplicate_memories_archived,
                            rep.stale_codegraph_repos
                        );
                    }
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_feedback",
                        &format!(
                            "reconcile missing={} drifted={} ghost={} dup_mem={}",
                            rep.missing_assets_marked,
                            rep.drifted_assets_refreshed,
                            rep.ghost_fact_nodes_pruned,
                            rep.duplicate_memories_archived
                        ),
                        t0.elapsed().as_micros() as i64,
                    );
                }
                FeedbackCommands::Probes { auto_heal, auto_feedback, json } => {
                    let rep = agent_body::feedback::probes::SelfEvolutionProbeEngine::run_probes(
                        &storage,
                        &fb_path,
                        auto_heal,
                        auto_feedback,
                    )?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!("🔬 {}", rep.summary);
                        for p in &rep.probes {
                            println!(
                                "  {} [{}] {}: {} (基线: {}) | Δ: {} | 自愈: {} | {}",
                                if p.healthy { "✅" } else { "⚠️" },
                                p.probe_id,
                                p.hook_stage,
                                p.measured_value,
                                p.comparator_baseline,
                                p.delta_summary,
                                p.healed_action,
                                p.recommendation
                            );
                        }
                        if !rep.feedback_items_created.is_empty() {
                            println!("📝 本次自动去重写入反馈: {:?}", rep.feedback_items_created);
                        }
                    }
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_feedback",
                        &format!("probes healthy={} auto_heal={}", rep.overall_healthy, auto_heal),
                        t0.elapsed().as_micros() as i64,
                    );
                }
            }
        }

        Commands::Audit { action } => {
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
        }

        Commands::Body { action } => {
            use agent_body::body::{
                AutonomyEnvelope, BodyManifestEngine, ContinuityInput, ContinuityManager,
                HomeostasisVitalsEngine,
            };
            let t0 = std::time::Instant::now();
            match action {
                BodyCommands::Manifest { json } => {
                    let m = BodyManifestEngine::build(&storage);
                    let out = serde_json::to_string_pretty(&m)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!("🧬 Agent 本体身份证: {} ({}, {} / {})", m.body_id, m.hostname, m.os, m.arch);
                        println!("📦 活跃接力胶囊: {} | 六大器官状态:", m.active_checkpoints);
                        for o in &m.organs {
                            println!("  - {:12} [{}] {}", o.name, o.status, o.label);
                        }
                    }
                }
                BodyCommands::Vitals { json } => {
                    let v = HomeostasisVitalsEngine::assess(&storage);
                    let out = serde_json::to_string_pretty(&v)?;
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "🩺 五维本体生命体征 [{}]: 综合稳态分 {:.1}/100 ({})",
                            v.body_id, v.overall_score, v.status
                        );
                        for d in &v.dimensions {
                            println!(
                                "  - {:10} ({:>2}%): {:>5.1} [{}] {}",
                                d.label, d.weight_pct, d.score, d.status, d.detail
                            );
                        }
                        if !v.recommended_l1_actions.is_empty() {
                            println!("💡 建议 L1 自愈动作: {}", v.recommended_l1_actions.join("；"));
                        }
                    }
                }
                BodyCommands::Envelope { action: chk_act, target, dry_run, json } => {
                    if let Some(act) = chk_act {
                        let dec = AutonomyEnvelope::evaluate(&act, target.as_deref(), dry_run);
                        if json {
                            println!("{}", serde_json::to_string_pretty(&dec)?);
                        } else {
                            println!(
                                "🛡️ [{}] allowed={} confirm={} — {}",
                                dec.level_code, dec.allowed, dec.requires_confirmation, dec.reason
                            );
                        }
                    } else {
                        let mat = AutonomyEnvelope::policy_matrix();
                        if json {
                            println!("{}", serde_json::to_string_pretty(&mat)?);
                        } else {
                            for rule in &mat {
                                println!("• {} ({}) — {}", rule.level, rule.label, rule.authorization);
                            }
                        }
                    }
                }
                BodyCommands::Handoff {
                    goal,
                    from_brain,
                    session_id,
                    files,
                    facts,
                    blockers,
                    next_step,
                    base_model_id,
                    fast_weight_snapshot_id,
                    json,
                } => {
                    let split_csv = |opt: Option<String>| -> Vec<String> {
                        opt.unwrap_or_default()
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    };
                    let tx_ep = cfg
                        .build_tx_memory_provider(storage.clone())
                        .ok()
                        .and_then(|p| p.current_tx_epoch().ok())
                        .unwrap_or(0);
                    let cp = ContinuityManager::save_capsule_with_fast_weight(
                        &storage,
                        ContinuityInput {
                            from_brain,
                            session_id,
                            goal_summary: goal,
                            active_files: split_csv(files),
                            active_locks: Vec::new(),
                            verified_facts: split_csv(facts),
                            open_blockers: split_csv(blockers),
                            next_step_hint: next_step,
                            token_budget: Some(300),
                        },
                        tx_ep,
                        base_model_id.as_deref(),
                        fast_weight_snapshot_id.as_deref(),
                    )?;
                    let out = serde_json::to_string_pretty(&cp)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "🧬 已保存跨大脑接力胶囊 `{}` (来自 `{}` · SHA256={}...)",
                            cp.checkpoint_id,
                            cp.from_brain,
                            cp.evidence_sha256.chars().take(12).collect::<String>()
                        );
                    }
                }
                BodyCommands::Resume { by_brain, checkpoint_id, base_model_id, json } => {
                    let outcome = ContinuityManager::resume_for_brain(
                        &storage,
                        &by_brain,
                        checkpoint_id.as_deref(),
                        base_model_id.as_deref(),
                    )?;
                    let out = serde_json::to_string_pretty(&outcome)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else if let Some(res) = outcome {
                        println!("{}", res.brief_snippet);
                    } else {
                        println!("ℹ️ 当前暂无待接力的活跃跨大脑胶囊。");
                    }
                }
                BodyCommands::Heal { json } => {
                    let rep = HomeostasisVitalsEngine::run_l1_autonomic_heal(&storage)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!(
                            "🩺 L1 稳态反射自愈完成: {:.1} → {:.1} (Δ={:+.2}) | 清理过期锁={} 剪枝幽灵={}",
                            rep.before_score,
                            rep.after_score,
                            rep.delta_score,
                            rep.expired_locks_cleaned,
                            rep.pruned_ghost_nodes
                        );
                    }
                }
                BodyCommands::Peers { json } => {
                    let cfg = Config::load_or_default(None).unwrap_or_default();
                    let client = agent_body::mesh::MeshClient::new(&cfg.mesh, cfg.web.auth_token.clone());
                    let peers = client.query_peer_body_manifests();
                    if json {
                        println!("{}", serde_json::to_string_pretty(&peers)?);
                    } else if peers.is_empty() {
                        println!("ℹ️ 未配置 [mesh].peers 多本体对等节点。");
                    } else {
                        for p in &peers {
                            println!("🌐 {} -> ok={} ({}ms)", p.peer, p.ok, p.latency_ms);
                        }
                    }
                }
                BodyCommands::PerfSnapshot { label, set_baseline, json } => {
                    let snap = agent_body::body::BodyPerfEngine::capture_snapshot(
                        &storage,
                        Some(&label),
                        set_baseline,
                    )?;
                    let out = serde_json::to_string_pretty(&snap)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "📸 已抓取本体 AWR 性能快照 `{}` (label={}, baseline={}) | RSS={} KB | HWM={} KB | FDs={} | 稳态分={:.1}",
                            snap.snapshot_id,
                            snap.label,
                            snap.is_baseline,
                            snap.kernel_telemetry.rss_kb,
                            snap.kernel_telemetry.hwm_kb,
                            snap.kernel_telemetry.open_fds,
                            snap.homeostasis_score
                        );
                    }
                }
                BodyCommands::PerfAwr { snap_a, snap_b, report_id, vs_baseline, json } => {
                    let rep = if let Some(rid) = report_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        agent_body::body::BodyPerfEngine::load_awr_report(
                            storage.provider().as_ref(),
                            rid,
                        )
                        .ok_or_else(|| anyhow::anyhow!("未找到历史 AWR 报告: {}", rid))?
                    } else {
                        agent_body::body::BodyPerfEngine::generate_awr_report(
                            &storage,
                            snap_a.as_deref(),
                            snap_b.as_deref(),
                            vs_baseline,
                        )?
                    };
                    let out = serde_json::to_string_pretty(&rep)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        print!("{}", rep.markdown_summary);
                    }
                }
                BodyCommands::PerfSnapshots { json } => {
                    let (snapshots, baseline) =
                        agent_body::body::BodyPerfEngine::list_snapshots_meta(storage.provider().as_ref());
                    let payload = serde_json::json!({
                        "baseline": baseline,
                        "snapshots": snapshots,
                        "count": snapshots.len(),
                    });
                    let out = serde_json::to_string_pretty(&payload)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else if snapshots.is_empty() {
                        println!("ℹ️ 快照库暂无已保存的 AWR 性能快照。");
                    } else {
                        println!("📸 已保存 {} 份本体 AWR 性能快照：", snapshots.len());
                        for s in &snapshots {
                            println!(
                                "  - `{}` [{}] {} | RSS={} KB | FDs={} | BodyTime={} μs | 稳态={:.1}",
                                s.snapshot_id,
                                if s.is_baseline { "BASELINE" } else { &s.label },
                                s.captured_at,
                                s.rss_kb,
                                s.open_fds,
                                s.total_body_time_us,
                                s.homeostasis_score
                            );
                        }
                    }
                }
                BodyCommands::PerfReports { json } => {
                    let reports =
                        agent_body::body::BodyPerfEngine::list_awr_reports_meta(storage.provider().as_ref());
                    let payload = serde_json::json!({
                        "reports": reports,
                        "count": reports.len(),
                    });
                    let out = serde_json::to_string_pretty(&payload)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else if reports.is_empty() {
                        println!("ℹ️ 报告库暂无已保存的 AWR 差分诊断报告。");
                    } else {
                        println!("📈 已保存 {} 份 AWR 历史诊断报告：", reports.len());
                        for r in &reports {
                            println!(
                                "  - `{}` [{} → {}] {} | RSS漂移={:+.1}% | 退化={}",
                                r.report_id,
                                r.base_snapshot_id,
                                r.target_snapshot_id,
                                r.generated_at,
                                r.rss_drift_pct,
                                r.regression_detected
                            );
                        }
                    }
                }
                BodyCommands::PerfDelete { kind, id, json } => {
                    let res = agent_body::body::BodyPerfEngine::delete_perf_artifact(
                        &storage,
                        &kind,
                        &id,
                    )?;
                    let out = serde_json::to_string_pretty(&res)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "🗑️ 已处理 AWR 清理请求: kind={}, target_id={}, deleted={}",
                            res.get("kind").and_then(|v| v.as_str()).unwrap_or(&kind),
                            id,
                            res.get("deleted").and_then(|v| v.as_bool()).unwrap_or(false)
                        );
                    }
                }
                BodyCommands::PerfTune { json } => {
                    let rep = agent_body::body::BodyPerfEngine::run_l1_auto_tune(&storage)?;
                    let out = serde_json::to_string_pretty(&rep)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "⚡ L1 内生性能自调优完成 ({} μs): RSS {} KB → {} KB (释放 {:+} KB) | WAL {} KB → {} KB",
                            rep.elapsed_us,
                            rep.before_rss_kb,
                            rep.after_rss_kb,
                            rep.rss_freed_kb,
                            rep.before_wal_bytes / 1024,
                            rep.after_wal_bytes / 1024
                        );
                        for act in &rep.actions_executed {
                            println!("  - {}", act);
                        }
                    }
                }
                BodyCommands::Metrics { format, json } => {
                    let is_json = json || format.eq_ignore_ascii_case("json");
                    let out = if is_json {
                        let val = agent_body::body::flagship_metrics_json_value(
                            storage.provider().as_ref(),
                            0.0,
                        );
                        serde_json::to_string_pretty(&val)?
                    } else {
                        agent_body::body::render_flagship_prometheus_metrics(
                            storage.provider().as_ref(),
                            0.0,
                        )
                    };
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if is_json {
                        println!("{}", out);
                    } else {
                        print!("{}", out);
                    }
                }
                BodyCommands::RuntimeMode { set, shadow_primary, mcp_profile, json } => {
                    let payload = if set.is_some() || shadow_primary.is_some() || mcp_profile.is_some() {
                        let next_mode = match set.as_deref() {
                            Some(m) => agent_body::config::RuntimeMode::parse_str(m)
                                .ok_or_else(|| anyhow::anyhow!("未知 mode '{}'，支持: body_only | bypass | shadow_ab", m))?,
                            None => agent_body::config::RuntimeMode::parse_str(&cfg.runtime.mode)
                                .unwrap_or(agent_body::config::RuntimeMode::BodyOnly),
                        };
                        let next_prof = match mcp_profile.as_deref() {
                            Some(p) => Some(
                                agent_body::config::McpToolProfile::parse_str(p)
                                    .ok_or_else(|| anyhow::anyhow!("未知 mcp_profile '{}'，支持: core | dev | ops | full", p))?,
                            ),
                            None => None,
                        };
                        let (cfg_path, updated) = Config::update_runtime_mode(
                            None,
                            next_mode,
                            shadow_primary.as_deref(),
                            next_prof,
                        )?;
                        let mut v = agent_body::body::ShadowAbEngine::build_runtime_status(&updated);
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("config_path".to_string(), serde_json::json!(cfg_path.to_string_lossy()));
                        }
                        v
                    } else {
                        agent_body::body::ShadowAbEngine::build_runtime_status(cfg)
                    };
                    let out = serde_json::to_string_pretty(&payload)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "🎛️ Agent Body 运行模式: mode={} | shadow_primary={} | mcp_profile={} ({}/{} 工具, Schema {} B, 减税 {:.1}%)",
                            payload["mode"].as_str().unwrap_or("body_only"),
                            payload["shadow_primary"].as_str().unwrap_or("live"),
                            payload["mcp_profile"].as_str().unwrap_or("full"),
                            payload["mcp_tools_active_count"].as_u64().unwrap_or(43),
                            payload["mcp_tools_full_count"].as_u64().unwrap_or(43),
                            payload["schema_bytes_active"].as_u64().unwrap_or(0),
                            payload["schema_reduction_pct"].as_f64().unwrap_or(0.0),
                        );
                    }
                }
                BodyCommands::AbReport { window, limit, json } => {
                    let rep = agent_body::body::ShadowAbEngine::build_ab_report(
                        &storage,
                        cfg,
                        &window,
                        limit,
                    )?;
                    let out = serde_json::to_string_pretty(&rep)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "🧪 真实世界 Shadow A/B 对照报告 [window={}, mode={}]: {}",
                            rep.window, rep.current_mode, rep.verdict
                        );
                        println!("  摘要: {}", rep.verdict_summary);
                        println!(
                            "  样本: 对照={} (胜={}, 平={}, 回退={}, 陈旧={}) | bypass={}",
                            rep.shadow_comparisons,
                            rep.body_wins,
                            rep.ties,
                            rep.body_regressions,
                            rep.body_stale_incidents,
                            rep.bypass_events
                        );
                        for r in &rep.recommendations {
                            println!("  💡 {}", r);
                        }
                    }
                }
                BodyCommands::AbCompare {
                    query,
                    limit,
                    scope,
                    no_hybrid,
                    no_fuzzy,
                    no_fuzzy_index,
                    graph_hops,
                    json,
                } => {
                    let opts = agent_body::body::AbCompareOptions {
                        scope_path: scope,
                        hybrid: !no_hybrid,
                        fuzzy: !no_fuzzy,
                        use_fuzzy_index: if no_fuzzy_index {
                            false
                        } else {
                            cfg.knowledge_graph.db_fuzzy_index
                        },
                        graph_hops: graph_hops.min(2),
                        include_links: true,
                        ..Default::default()
                    };
                    let rep = agent_body::body::ShadowAbEngine::compare_asset_search_detailed(
                        &storage,
                        cfg,
                        &query,
                        limit,
                        &opts,
                        "cli-ab",
                    )?;
                    let cmp = &rep.comparison;
                    let out = serde_json::to_string_pretty(&rep)?;
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_state",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                    if json {
                        println!("{}", out);
                    } else {
                        println!(
                            "⚖️ Shadow A/B 单次实测 (`{}` | baseline={} | superset={}): verdict={} | live={}μs/{}hits/{}tok vs body={}μs/{}hits/{}tok | recall={:.1}% | missed={} | extra={}",
                            cmp.query,
                            rep.baseline_engine,
                            if rep.superset_satisfied { "PASS(100%)" } else { "MISS" },
                            cmp.verdict,
                            cmp.live_elapsed_us,
                            cmp.live_hit_count,
                            cmp.live_tokens,
                            cmp.body_elapsed_us,
                            cmp.body_hit_count,
                            cmp.body_tokens,
                            cmp.recall_vs_live_pct,
                            rep.missed_by_body.len(),
                            rep.extra_by_body.len()
                        );
                        println!("  结论: {}", cmp.reason);
                        if !rep.missed_by_body.is_empty() {
                            println!("  ❌ 原生命中但 Body 缺失:");
                            for m in &rep.missed_by_body {
                                println!("     - {} ({})", m.path, m.snippet);
                            }
                        }
                        if !rep.extra_by_body.is_empty() {
                            println!("  ➕ Body 独有扩展 ({}):", rep.extra_by_body.len());
                            for ex in rep.extra_by_body.iter().take(10) {
                                println!("     - {} [{} | {}]", ex.path, ex.match_tier, ex.matched_channels.join("+"));
                            }
                        }
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
