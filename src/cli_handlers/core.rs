use anyhow::Result;
use agent_body::brief::{BriefAssembler, BriefRequest};
use agent_body::config::Config;
use agent_body::env::EnvCollector;
use agent_body::memory::MemoryManager;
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
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async {
                let arc_storage = std::sync::Arc::new(storage);
                let dashboard = agent_body::tui::TuiDashboard::new(arc_storage);
                dashboard.run_loop(interval, None).await
            })?;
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
            match action {
                MemoryCommands::Add(crate::cli_memory_args::MemoryAddArgs {
                    r#type,
                    content,
                    summary,
                    fact_key,
                    evidence_tier,
                    expected_epoch,
                    tenant_scope,
                    supersedes,
                    expected_version,
                    evidence,
                    expires_at,
                }) => {
                    if content.trim().is_empty() {
                        anyhow::bail!("EMPTY_MEMORY_CONTENT: 记忆正文不能为空或纯空白 (--content)");
                    }
                    let fk_opt = fact_key.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    let has_local_cas_opts = supersedes.is_some()
                        || expected_version.is_some()
                        || expires_at.is_some()
                        || !evidence.is_empty();
                    if cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx")
                        || fk_opt.is_some()
                        || expected_epoch.is_some()
                    {
                        if has_local_cas_opts && (fk_opt.is_some() || expected_epoch.is_some()) {
                            anyhow::bail!(
                                "CONFLICTING_MEMORY_OPTIONS: --fact-key/--expected-epoch (PG MVCC) 与 --supersedes/--expected-version/--expires-at/--evidence (本地版本 CAS) 不可同时混用，请按目标后端二选一"
                            );
                        }
                        if !has_local_cas_opts {
                            if let Ok(tx_prov) = cfg.build_tx_memory_provider(storage.clone()) {
                                if tx_prov.tx_health().map(|h| h.connected).unwrap_or(false) {
                                    let fk = fk_opt
                                        .map(|s| s.to_string())
                                        .unwrap_or_else(|| format!("cli:{}", uuid::Uuid::new_v4()));
                                    let scope = tenant_scope
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or(&cfg.memory.pg_tenant_scope)
                                        .to_string();
                                    let out = tx_prov.append_tx_event(&agent_body::memory::TxMemoryWriteInput {
                                        body_id: agent_body::body::manifest::compute_body_id(),
                                        tenant_scope: scope,
                                        fact_key: fk.clone(),
                                        memory_type: r#type.clone(),
                                        content: content.clone(),
                                        summary: summary.clone(),
                                        tags: vec![],
                                        evidence_tier: agent_body::memory::TxEvidenceTier::parse_str(&evidence_tier),
                                        salience_score: 0.75,
                                        expected_epoch,
                                        source_agent: Some("cli".to_string()),
                                        source_session: None,
                                        embedding_ref: None,
                                    })?;
                                    println!(
                                        "✅ 事务级记忆已保存 (PG MVCC): event_id={}, fact_key={}, tx_epoch={}, retries={}",
                                        out.event_id, fk, out.tx_epoch, out.retries
                                    );
                                    return Ok(());
                                }
                            }
                        }
                    }
                    let mm = MemoryManager::new(storage);
                    let outcome = mm.add_with_options(
                        &r#type,
                        &content,
                        summary.as_deref(),
                        Some("cli"),
                        vec![],
                        agent_body::memory::MemoryAddOptions {
                            expires_at,
                            supersedes_id: supersedes,
                            expected_version,
                            evidence_refs: evidence,
                        },
                    )?;
                    println!(
                        "✅ 记忆已保存, ID: {}, 版本: v{}{}",
                        outcome.id,
                        outcome.version,
                        outcome
                            .superseded_id
                            .as_deref()
                            .map(|s| format!(" (supersedes={})", s))
                            .unwrap_or_default()
                    );
                    if !outcome.evidence_refs.is_empty() {
                        println!("  📎 evidence_refs: {}", outcome.evidence_refs.join(", "));
                    }
                    if !outcome.contradiction_ids.is_empty() {
                        println!(
                            "  ⚠️ 触发写时矛盾隔离 (quarantined): [{}] | {}",
                            outcome.contradiction_ids.join(", "),
                            outcome.reasons.join("; ")
                        );
                    }
                }
                MemoryCommands::Search {
                    query,
                    limit,
                    hybrid,
                    as_of_epoch,
                    include_history,
                    tenant_scope,
                    receipt,
                } => {
                    let t0 = std::time::Instant::now();
                    let provider_ref = storage.provider().clone();
                    let mut out = String::new();
                    if as_of_epoch.is_some()
                        || include_history
                        || cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx")
                    {
                        if let Ok(tx_prov) = cfg.build_tx_memory_provider(storage.clone()) {
                            let scope = tenant_scope
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&cfg.memory.pg_tenant_scope)
                                .to_string();
                            let snap = tx_prov.search_tx(
                                &query,
                                &agent_body::memory::TxSearchOptions {
                                    tenant_scope: scope,
                                    as_of_epoch,
                                    include_history,
                                    limit,
                                },
                            )?;
                            if !snap.fallback_active || as_of_epoch.is_some() || include_history {
                                let hit_count = snap.hits.len();
                                out.push_str(&format!(
                                    "记忆搜索结果 (事务快照 {}, snapshot_epoch={}, 共 {} 条):\n",
                                    snap.backend,
                                    snap.snapshot_epoch,
                                    hit_count
                                ));
                                let mut delivered = Vec::with_capacity(hit_count);
                                for ev in snap.hits {
                                    let line = format!(
                                        "  - [{}|epoch:{}|{}] {} (fact_key: {}, status: {})\n",
                                        ev.memory_type,
                                        ev.tx_epoch,
                                        ev.evidence_tier,
                                        ev.content,
                                        ev.fact_key,
                                        ev.embedding_status
                                    );
                                    delivered.push(agent_body::memory::RecallDeliveredItem {
                                        id: ev.fact_key,
                                        kind: ev.memory_type,
                                        detail_level: "full".to_string(),
                                        tokens_estimated: agent_body::brief::estimate_tokens(&line),
                                        fts_rank: None,
                                        vec_rank: None,
                                        rrf_score: None,
                                    });
                                    out.push_str(&line);
                                }
                                if receipt {
                                    let mut rec = agent_body::memory::RecallReceipt::empty(
                                        &query,
                                        "",
                                        1200,
                                        &snap.backend,
                                        "pg_tx",
                                    );
                                    rec.tokens_used = agent_body::brief::estimate_tokens(&out);
                                    rec.search.raw_hit_count = hit_count;
                                    rec.search.candidate_count = hit_count;
                                    rec.delivered = delivered;
                                    out.push_str(&rec.render_markdown_block());
                                }
                                print!("{}", out);
                                agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                                    provider_ref.as_ref(),
                                    "cli",
                                    "body_memory_search",
                                    &out,
                                    t0.elapsed().as_micros() as i64,
                                );
                                return Ok(());
                            }
                        }
                    }
                    if hybrid {
                        let arc_storage = std::sync::Arc::new(storage);
                        let (results, trace) = tokio::runtime::Runtime::new()?.block_on(async {
                            let engine = agent_body::memory::hybrid::HybridSearchEngine::new(arc_storage);
                            engine.search_hybrid_traced(&query, limit).await
                        })?;
                        let mode_label = agent_body::memory::hybrid::HybridSearchEngine::format_search_mode_label(
                            &trace.search_mode,
                        );
                        out.push_str(&format!("记忆搜索结果 ({}, 共 {} 条):\n", mode_label, results.len()));
                        let mut delivered = Vec::with_capacity(results.len());
                        for r in results {
                            let sim_str = r.cosine_similarity.map(|s| format!(" (语义相似度: {:.2})", s)).unwrap_or_default();
                            let line = format!("  - [{}] {} [RRF: {:.4}]{} (ID: {})\n",
                                r.memory.memory_type, r.memory.content, r.rrf_score, sim_str, r.memory.id);
                            delivered.push(agent_body::memory::RecallDeliveredItem {
                                id: r.memory.id,
                                kind: r.memory.memory_type,
                                detail_level: "full".to_string(),
                                tokens_estimated: agent_body::brief::estimate_tokens(&line),
                                fts_rank: r.fts_rank,
                                vec_rank: r.vec_rank,
                                rrf_score: Some(r.rrf_score),
                            });
                            out.push_str(&line);
                        }
                        if receipt {
                            let mut rec = agent_body::memory::RecallReceipt::empty(
                                &query,
                                "",
                                1200,
                                "sqlite",
                                &trace.search_mode,
                            );
                            rec.tokens_used = agent_body::brief::estimate_tokens(&out);
                            rec.search.fallback_reason = trace.fallback_reason;
                            rec.search.raw_hit_count = trace.raw_hit_count;
                            rec.search.candidate_count = trace.candidate_count;
                            rec.delivered = delivered;
                            out.push_str(&rec.render_markdown_block());
                        }
                    } else {
                        let mm = MemoryManager::new(storage);
                        let results = mm.search(&query, limit)?;
                        let hit_count = results.len();
                        out.push_str(&format!("记忆搜索结果 (FTS 纯文本, 共 {} 条):\n", hit_count));
                        let mut delivered = Vec::with_capacity(hit_count);
                        for m in results {
                            let line = format!("  - [{}] {} (ID: {})\n", m.memory_type, m.content, m.id);
                            delivered.push(agent_body::memory::RecallDeliveredItem {
                                id: m.id,
                                kind: m.memory_type,
                                detail_level: "full".to_string(),
                                tokens_estimated: agent_body::brief::estimate_tokens(&line),
                                fts_rank: None,
                                vec_rank: None,
                                rrf_score: None,
                            });
                            out.push_str(&line);
                        }
                        if receipt {
                            let mut rec = agent_body::memory::RecallReceipt::empty(
                                &query,
                                "",
                                1200,
                                "sqlite",
                                "fts_only",
                            );
                            rec.tokens_used = agent_body::brief::estimate_tokens(&out);
                            rec.search.raw_hit_count = hit_count;
                            rec.search.candidate_count = hit_count;
                            rec.delivered = delivered;
                            out.push_str(&rec.render_markdown_block());
                        }
                    }
                    print!("{}", out);
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        provider_ref.as_ref(),
                        "cli",
                        "body_memory_search",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                }
                MemoryCommands::Audit(crate::cli_memory_args::MemoryAuditArgs {
                    archive_id,
                    tx_status,
                    tombstone_fact,
                    sleep_action,
                    force,
                    fast_weight_action,
                    target_epoch,
                    snapshot_id,
                    base_model_id,
                    adapter_kind,
                    retire_id,
                    expected_version,
                    retire_reason,
                    history_id,
                }) => {
                    if let Some(fw_act) = fast_weight_action.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let out = agent_body::memory::FastWeightOrchestrator::execute_action(
                            &storage,
                            cfg,
                            fw_act,
                            snapshot_id.as_deref(),
                            target_epoch,
                            base_model_id.as_deref(),
                            adapter_kind.as_deref(),
                            None,
                        )?;
                        println!("{}", serde_json::to_string_pretty(&out)?);
                        return Ok(());
                    }
                    if let Some(s_act) = sleep_action.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        match s_act.to_ascii_lowercase().as_str() {
                            "status" => {
                                let st = agent_body::memory::SleepCompactionOrchestrator::status(&storage, cfg);
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            }
                            "dry_run" => {
                                let rep = agent_body::memory::SleepCompactionOrchestrator::execute(&storage, cfg, true, true)?;
                                println!("{}", serde_json::to_string_pretty(&rep)?);
                            }
                            "run" => {
                                let rep = agent_body::memory::SleepCompactionOrchestrator::execute(&storage, cfg, false, force)?;
                                println!("{}", serde_json::to_string_pretty(&rep)?);
                            }
                            "pause" => {
                                agent_body::memory::SleepCompactionOrchestrator::set_paused(&cfg.data_dir, true)?;
                                let st = agent_body::memory::SleepCompactionOrchestrator::status(&storage, cfg);
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            }
                            "resume" => {
                                agent_body::memory::SleepCompactionOrchestrator::set_paused(&cfg.data_dir, false)?;
                                let st = agent_body::memory::SleepCompactionOrchestrator::status(&storage, cfg);
                                println!("{}", serde_json::to_string_pretty(&st)?);
                            }
                            other => anyhow::bail!(
                                "未知 --sleep-action '{}'，支持: status | run | dry_run | pause | resume",
                                other
                            ),
                        }
                        return Ok(());
                    }
                    if let Some(fk) = tombstone_fact.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let tx_prov = cfg.build_tx_memory_provider(storage.clone())?;
                        let n = tx_prov.tombstone_fact(
                            &agent_body::body::manifest::compute_body_id(),
                            &cfg.memory.pg_tenant_scope,
                            fk,
                            "cli_memory_audit_tombstone",
                        )?;
                        println!("✅ 已将 fact_key='{}' 墓碑化（清理 {} 条事件，0% 僵尸召回）。", fk, n);
                    }
                    if tx_status {
                        let tx_prov = cfg.build_tx_memory_provider(storage.clone())?;
                        let health = tx_prov.tx_health()?;
                        println!("{}", serde_json::to_string_pretty(&health)?);
                    }
                    if retire_id.as_deref().is_some_and(|s| s.trim().is_empty()) {
                        anyhow::bail!("INVALID_ARGUMENT: --retire-id 不能为空或纯空白");
                    }
                    if history_id.as_deref().is_some_and(|s| s.trim().is_empty()) {
                        anyhow::bail!("INVALID_ARGUMENT: --history-id 不能为空或纯空白");
                    }
                    if archive_id.as_deref().is_some_and(|s| s.trim().is_empty()) {
                        anyhow::bail!("INVALID_ARGUMENT: --archive-id 不能为空或纯空白");
                    }
                    let mgr = agent_body::memory::lifecycle::MemoryLifecycleManager::new(&storage);
                    if let Some(rid) = retire_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let out = agent_body::memory::retire_memory(
                            &storage,
                            rid,
                            expected_version,
                            retire_reason.as_deref(),
                            Some("cli"),
                        )?;
                        println!(
                            "✅ 已淘汰记忆 '{}' (v{}, {} -> outdated){}",
                            out.id,
                            out.version,
                            out.previous_status,
                            out.reason
                                .as_deref()
                                .map(|r| format!(" | reason={r}"))
                                .unwrap_or_default()
                        );
                    }
                    if let Some(hid) = history_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let hist = agent_body::memory::get_memory_history(&storage, hid)?;
                        println!(
                            "📜 记忆修订链 ({}, 共 {} 个版本, 最新: {} v{}):",
                            hist.requested_id, hist.total_revisions, hist.latest_id, hist.latest_version
                        );
                        for entry in &hist.chain {
                            println!(
                                "  - [v{}] {} ({}) | {}{}",
                                entry.version,
                                entry.id,
                                entry.status,
                                entry.summary.as_deref().unwrap_or(&entry.content_preview),
                                if entry.evidence_refs.is_empty() {
                                    String::new()
                                } else {
                                    format!(" | evidence=[{}]", entry.evidence_refs.join(", "))
                                }
                            );
                        }
                    }
                    if let Some(aid) = archive_id.as_deref() {
                        mgr.archive_memory(aid)?;
                        println!("✅ 已将记忆条目 '{}' 状态归档为 'outdated'。", aid);
                    }
                    let only_history_lookup = history_id
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                        && retire_id
                            .as_deref()
                            .map(str::trim)
                            .is_none_or(str::is_empty)
                        && archive_id
                            .as_deref()
                            .map(str::trim)
                            .is_none_or(str::is_empty);
                    if !only_history_lookup {
                        let rep = mgr.audit_memories()?;
                        println!("长期记忆体检报告 (总记录: {}, 活跃: {}):", rep.total_memories, rep.active_memories);
                        println!("  - 发现对立认知矛盾: {} 处", rep.conflict_count);
                        println!("  - 发现低热度衰减候选: {} 处", rep.decayed_count);
                        if !rep.conflicts.is_empty() {
                            println!("\n⚠️ 冲突矛盾对详情:");
                            for c in &rep.conflicts {
                                println!("\n  冲突原因: {}", c.conflict_reason);
                                println!("  [条目 A ({})]: {}", c.memory_id_a, c.content_a);
                                println!("  [条目 B ({})]: {}", c.memory_id_b, c.content_b);
                                println!("  仲裁建议: {}", c.suggested_resolution);
                            }
                            println!("\n💡 提示: 可通过 'agent-body memory override --keep <ID>' 或 '--supersede <ID> --content \"...\"' 权威覆盖，或 'agent-body memory audit --archive-id <ID>' 归档旧记录。");
                        }
                    }
                }
                MemoryCommands::Digest { out, limit, json } => {
                    let db_path = (!cfg.db_path.as_os_str().is_empty()).then_some(cfg.db_path.as_path());
                    let report = agent_body::memory::digest::build_memory_digest(
                        &storage,
                        db_path,
                        limit,
                    )?;
                    let md = agent_body::memory::digest::render_memory_digest_markdown(&report);
                    let to_stdout_only = out
                        .as_deref()
                        .and_then(|p| p.to_str())
                        == Some("-");
                    let written_path = if to_stdout_only {
                        None
                    } else {
                        let target = out.unwrap_or_else(|| {
                            std::path::PathBuf::from(".agent-body/memory-digest.md")
                        });
                        agent_body::memory::digest::write_memory_digest_atomic(&target, &md)?;
                        Some(target)
                    };
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "written_path": written_path.as_ref().map(|p| p.display().to_string()),
                                "report": report,
                                "markdown": if to_stdout_only { Some(&md) } else { None },
                            }))?
                        );
                    } else if let Some(path) = written_path {
                        println!(
                            "📝 已生成只读记忆摘要投影: {} (活跃 {} / 隔离 {} / 近7天审计 {})",
                            path.display(),
                            report.active_count,
                            report.quarantined_count,
                            report.audit_total_7d
                        );
                    } else {
                        print!("{md}");
                    }
                }
                MemoryCommands::Demote { id, reason, hard } => {
                    let res = agent_body::memory::MemoryDemoteEngine::demote_memory(
                        &storage,
                        &id,
                        &reason,
                        hard,
                        "cli",
                    )?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "demoted": true,
                            "circuit_broken": res.circuit_broken,
                            "memory_id": res.memory.id,
                            "status": res.memory.status,
                            "demote_count": res.memory.demote_count,
                            "weight": res.memory.weight,
                            "confidence": res.memory.confidence,
                            "trust_level": res.memory.trust_level,
                            "demote_reason": res.memory.demote_reason,
                            "demoted_at": res.memory.demoted_at,
                            "tags": res.memory.tags,
                        }))?
                    );
                }
                MemoryCommands::Restore { id, trust_level } => {
                    let mem = agent_body::memory::MemoryDemoteEngine::restore_memory(
                        &storage,
                        &id,
                        trust_level.as_deref(),
                        "cli",
                    )?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "restored": true,
                            "memory_id": mem.id,
                            "status": mem.status,
                            "demote_count": mem.demote_count,
                            "trust_level": mem.trust_level,
                            "tags": mem.tags,
                        }))?
                    );
                }
                MemoryCommands::Demoted { limit } => {
                    let items = agent_body::memory::MemoryDemoteEngine::list_demoted(&storage, limit)?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "count": items.len(),
                            "items": items,
                        }))?
                    );
                }
                MemoryCommands::Conflicts(args) => {
                    crate::cli_handlers::memory_override::handle_memory_conflicts(args, &storage)?;
                }
                MemoryCommands::Override(args) => {
                    crate::cli_handlers::memory_override::handle_memory_override(args, &storage)?;
                }
                MemoryCommands::Detail(args) => {
                    crate::cli_handlers::memory_governance::handle_memory_detail(args, &storage)?;
                }
                MemoryCommands::Quality(args) => {
                    crate::cli_handlers::memory_governance::handle_memory_quality(args, &storage)?;
                }
                MemoryCommands::Boost(args) => {
                    crate::cli_handlers::memory_governance::handle_memory_boost(args, &storage)?;
                }
                MemoryCommands::Downweight(args) => {
                    crate::cli_handlers::memory_governance::handle_memory_downweight(args, &storage)?;
                }
                MemoryCommands::Govern(args) => {
                    crate::cli_handlers::memory_governance::handle_memory_govern(args, &storage)?;
                }
                MemoryCommands::Recompile { workspace, json } => {
                    let receipt = agent_body::memory::MemoryRecompiler::recompile(
                        &storage,
                        workspace.as_deref(),
                    )?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&receipt)?);
                    } else {
                        println!(
                            "🔁 记忆重编译完成: epoch={} | active={} | fts_rebuilt={} | sha256={}",
                            receipt.recompile_epoch,
                            receipt.active_memories,
                            receipt.fts_rebuilt,
                            receipt.capsule_digest_sha256,
                        );
                    }
                }
            }
        }

        Commands::Mcp { profile } => {
            let resolved_profile = match profile.as_deref() {
                Some(p) => agent_body::config::McpToolProfile::parse_str(p)
                    .ok_or_else(|| anyhow::anyhow!("未知 --profile '{}'，支持: core | dev | ops | full", p))?,
                None => cfg.effective_mcp_profile(),
            };
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async {
                let server = agent_body::api::mcp::McpServer::with_profile(storage, resolved_profile);
                server.run_stdio().await
            })?;
        }

        Commands::Daemon => {
            let rt = tokio::runtime::Runtime::new()?;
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
            let report = agent_body::fact::FactFacade::query_facts(&fact_type, &q)?;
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
