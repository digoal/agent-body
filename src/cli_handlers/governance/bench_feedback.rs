use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

#[allow(unused_variables)]
pub(super) fn handle_bench(action: BenchCommands, cfg: &Config, storage: Storage) -> Result<()> {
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
                if !report.sla_passed || !report.quality_non_degraded {
                    std::process::exit(1);
                }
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

    Ok(())
}

#[allow(unused_variables)]
pub(super) fn handle_feedback(action: FeedbackCommands, cfg: &Config, storage: Storage) -> Result<()> {
        let t0 = std::time::Instant::now();
        let fb_opt = agent_body::feedback::FeedbackEngine::find_existing_feedback_path();
        match action {
            FeedbackCommands::List => {
                let (label, items) = match fb_opt.as_deref() {
                    Some(fb_path) => (
                        fb_path.display().to_string(),
                        agent_body::feedback::FeedbackEngine::list_items(fb_path)?,
                    ),
                    None => (
                        "storage:audit_events".to_string(),
                        agent_body::feedback::FeedbackEngine::list_items_from_storage(&storage, 200)?,
                    ),
                };
                println!("📋 反馈总账 ({}, 共 {} 条):", label, items.len());
                for it in &items {
                    println!("  - [{}][{}] {} ({})", it.id, it.priority, it.title, it.status);
                }
            }
            FeedbackCommands::Add { category, priority, title, evidence, target } => {
                let item = match fb_opt.as_deref() {
                    Some(fb_path) => agent_body::feedback::FeedbackEngine::add_item(
                        fb_path, &category, &priority, &title, &evidence, &target,
                    )?,
                    None => agent_body::feedback::FeedbackEngine::record_item_to_storage(
                        &storage, &category, &priority, &title, &evidence, &target,
                    )?,
                };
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
                let added = match fb_opt.as_deref() {
                    Some(fb_path) => agent_body::feedback::FeedbackEngine::sync_verified_to_memories(
                        fb_path, &storage,
                    )?,
                    None => 0,
                };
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
                let probe_fb_path = fb_opt
                    .unwrap_or_else(agent_body::feedback::FeedbackEngine::default_feedback_path);
                let rep = agent_body::feedback::probes::SelfEvolutionProbeEngine::run_probes(
                    &storage,
                    &probe_fb_path,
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
            FeedbackCommands::AntiEntropy { repair, dry_run, json } => {
                if repair || dry_run {
                    let effective_dry_run = dry_run || !repair;
                    let rep = agent_body::feedback::anti_entropy::AntiEntropyEngine::repair(
                        &storage,
                        effective_dry_run,
                    )?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!(
                            "{}",
                            agent_body::feedback::anti_entropy_ops::format_anti_entropy_repair_report(&rep)
                        );
                    }
                } else {
                    let rep = agent_body::feedback::anti_entropy::AntiEntropyEngine::audit(&storage)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rep)?);
                    } else {
                        println!(
                            "{}",
                            agent_body::feedback::anti_entropy_ops::format_anti_entropy_report(&rep)
                        );
                    }
                }
                agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                    storage.provider().as_ref(),
                    "cli",
                    "body_state",
                    &format!("anti-entropy repair={} dry_run={}", repair, dry_run),
                    t0.elapsed().as_micros() as i64,
                );
            }
        }

    Ok(())
}
