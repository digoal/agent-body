use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

#[allow(unused_variables)]
pub(super) fn handle_body(action: BodyCommands, cfg: &Config, storage: Storage) -> Result<()> {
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
                    if m.organs.iter().any(|o| o.name == "sensory" && o.status == "cold") {
                        println!("💡 提示: 感官器官处于冷启动态，可按需运行 `agent-body asset scan .` 扫描纳管当前仓库资产");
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
                let custom_base = cfg.workspace.base_dir
                    != agent_body::config::Config::default().workspace.base_dir;
                let cwd_path = std::env::current_dir().ok();
                let workspace_root = match cwd_path {
                    Some(ref p) if !(custom_base && !p.starts_with(&cfg.workspace.base_dir)) => {
                        Some(p.to_string_lossy().to_string())
                    }
                    _ => Some(cfg.effective_workspace_base().to_string_lossy().to_string()),
                };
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
                        workspace_root,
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
            BodyCommands::Resume {
                by_brain,
                session_id,
                checkpoint_id,
                workspace_root,
                base_model_id,
                json,
            } => {
                let effective_brain = if by_brain == "cli-brain" {
                    session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| format!("cli-brain:{}", s))
                        .unwrap_or_else(|| by_brain.clone())
                } else {
                    by_brain.clone()
                };
                let effective_ws = if checkpoint_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty())
                {
                    workspace_root
                        .as_deref()
                        .and_then(ContinuityManager::resolve_workspace_root)
                } else {
                    workspace_root
                        .as_deref()
                        .and_then(ContinuityManager::resolve_workspace_root)
                        .or_else(ContinuityManager::default_workspace_root)
                };
                let outcome = ContinuityManager::resume_for_brain_in_workspace(
                    &storage,
                    &effective_brain,
                    checkpoint_id.as_deref(),
                    base_model_id.as_deref(),
                    effective_ws.as_deref(),
                )?;
                let miss_val = if outcome.is_none() {
                    Some(ContinuityManager::build_resume_miss_payload(
                        &storage,
                        checkpoint_id.as_deref(),
                        effective_ws.as_deref(),
                    )?)
                } else {
                    None
                };
                let out = if let Some(ref res) = outcome {
                    serde_json::to_string_pretty(res)?
                } else {
                    serde_json::to_string_pretty(
                        miss_val.as_ref().unwrap_or(&serde_json::json!({ "resumed": false })),
                    )?
                };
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
                } else if let Some(reason) = miss_val
                    .as_ref()
                    .and_then(|v| v.get("reason"))
                    .and_then(|v| v.as_str())
                {
                    println!("ℹ️ {}", reason);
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
                        "📸 已抓取本体性能快照 `{}` (label={}, baseline={}) | RSS={} KB | HWM={} KB | FDs={} | 稳态分={:.1}",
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
            BodyCommands::PerfReport { snap_a, snap_b, report_id, vs_baseline, json } => {
                let rep = if let Some(rid) = report_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    agent_body::body::BodyPerfEngine::load_perf_report(
                        storage.provider().as_ref(),
                        rid,
                    )
                    .ok_or_else(|| anyhow::anyhow!("未找到历史性能体检报告: {}", rid))?
                } else {
                    agent_body::body::BodyPerfEngine::generate_perf_report(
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
                    println!("ℹ️ 快照库暂无已保存的性能快照。");
                } else {
                    println!("📸 已保存 {} 份本体性能快照：", snapshots.len());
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
                    agent_body::body::BodyPerfEngine::list_perf_reports_meta(storage.provider().as_ref());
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
                    println!("ℹ️ 报告库暂无已保存的性能体检差分报告。");
                } else {
                    println!("📈 已保存 {} 份性能体检历史报告：", reports.len());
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
                        "🗑️ 已处理性能资产清理请求: kind={}, target_id={}, deleted={}",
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
                    if rep.simpson_reversal_detected {
                        println!("  ⚠️ Simpson 混杂反转告警 (共 {} 处):", rep.simpson_alerts.len());
                        for a in &rep.simpson_alerts {
                            println!("     - [{}] {}", a.severity, a.message);
                        }
                    }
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
                auto_heal,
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
                    auto_heal,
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
        BodyCommands::Sessions { ttl_secs, limit, json } => {
            let rows = agent_body::web::sessions::build_active_sessions(
                storage.provider().as_ref(),
                ttl_secs,
                limit,
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "active_sessions": rows,
                    "count": rows.len(),
                    "ttl_secs": ttl_secs,
                }))?);
            } else {
                println!("╔═ Active Sessions ({} in last {}s) ═╗", rows.len(), ttl_secs);
                for r in &rows {
                    let status_icon = match r.status.as_str() {
                        "active" => "🟢",
                        "idle"   => "⚪",
                        "error"  => "🔴",
                        _        => "❓",
                    };
                    let local_ts = chrono::DateTime::parse_from_rfc3339(&r.last_event_at)
                        .map(|dt| dt.with_timezone(&chrono::Local).to_rfc3339())
                        .unwrap_or_else(|_| r.last_event_at.clone());
                    println!(
                        "{} [{}] agent={} session={} client={} events={} mcp={} hook={} errors={} elapsed={}s p95={:.1}ms wm={}",
                        status_icon,
                        local_ts,
                        r.agent_id,
                        r.session_id.chars().take(12).collect::<String>(),
                        r.client,
                        r.event_count,
                        r.mcp_calls,
                        r.hook_calls,
                        r.error_count,
                        r.elapsed_secs,
                        r.p95_elapsed_ms,
                        r.watermark.as_str(),
                    );
                    if let Some(ref tool) = r.slowest_tool {
                        println!("   ↳ slowest: {} ({:.1}ms)", tool, r.slowest_tool_ms);
                    }
                    if let Some(ref parent) = r.parent_session_id {
                        println!("   ↳ subagent of {}", parent);
                    }
                }
                if rows.is_empty() {
                    println!("  (no active sessions in last {}s)", ttl_secs);
                }
            }
        }
        BodyCommands::ToolStats {
            window_secs,
            top_n,
            buckets,
            sort_by,
            json,
        } => {
            let report = agent_body::web::sessions::build_statements_report(
                storage.provider().as_ref(),
                window_secs,
                top_n,
                buckets,
                &sort_by,
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "╔═ 工具耗时画像 (window={}s, events={}, sort={}) ═╗",
                    report.window_secs, report.total_events, report.sort_by
                );
                println!("-- Top-{} 工具耗时排行 --", report.top_slow_tools.len());
                for (i, t) in report.top_slow_tools.iter().enumerate() {
                    println!(
                        "  #{:<2} {:<26} [{}] calls={} err={}({:.0}%) mean={:.1}ms p95={:.1}ms max={:.1}ms stddev={:.1}ms total={:.1}ms",
                        i + 1,
                        t.tool_name,
                        t.category,
                        t.calls,
                        t.error_count,
                        t.error_rate_pct,
                        t.mean_time_ms,
                        t.p95_time_ms,
                        t.max_time_ms,
                        t.stddev_time_ms,
                        t.total_time_ms,
                    );
                }
                if report.top_slow_tools.is_empty() {
                    println!("  (no tool calls in last {}s)", report.window_secs);
                }
                println!("-- Cross-Agent P95 Trends ({} agents) --", report.agent_p95_trends.len());
                for a in &report.agent_p95_trends {
                    println!(
                        "  {:<18} client={:<10} calls={} err={} p50={:.1}ms p95={:.1}ms max={:.1}ms trend={} ({:+.1}%)",
                        a.agent_id,
                        a.client,
                        a.total_calls,
                        a.error_count,
                        a.p50_time_ms,
                        a.p95_time_ms,
                        a.max_time_ms,
                        a.trend_direction,
                        a.delta_pct,
                    );
                }
            }
        }
        BodyCommands::Dashboard {
            ttl_secs,
            top_n,
            json,
        } => {
            let report = agent_body::web::session_insights::build_session_dashboard(
                storage.provider().as_ref(),
                ttl_secs,
                50,
                top_n,
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "╔═ Session Dashboard (window={}s, sessions={}, events={}, errors={}) ═╗",
                    report.window_secs,
                    report.total_sessions,
                    report.total_events,
                    report.total_errors
                );
                println!(
                    "-- Health Score: {}/100 --",
                    report.health.score
                );
                for d in &report.health.deductions {
                    println!("  · {}", d);
                }
                if report.health.deductions.is_empty() {
                    println!("  · 无扣分项");
                }
                for board in &report.rankings {
                    println!("-- {} --", board.label);
                    for e in &board.entries {
                        // 毫秒保留 1 位小数，计数类指标取整
                        let metric = if board.metric_unit == "ms" {
                            format!("{:.1}", e.metric_value)
                        } else {
                            format!("{}", e.metric_value.round() as i64)
                        };
                        println!(
                            "  #{:<2} {:<14} agent={:<18} client={:<10} {}={}{} events={} err={} p95={:.1}ms idle={}s wm={}",
                            e.rank,
                            e.session_id.chars().take(12).collect::<String>(),
                            e.agent_id,
                            e.client,
                            e.metric_label,
                            metric,
                            board.metric_unit,
                            e.event_count,
                            e.error_count,
                            e.p95_elapsed_ms,
                            e.idle_secs,
                            e.watermark,
                        );
                    }
                    if board.entries.is_empty() {
                        println!("  (无数据)");
                    }
                }
                println!("-- Insights ({} 条) --", report.insights.len());
                for ins in &report.insights {
                    let icon = match ins.severity.as_str() {
                        "critical" => "🔴",
                        "warn" => "🟠",
                        _ => "🔵",
                    };
                    println!("  {} [{}] {}", icon, ins.rule_id, ins.title);
                    println!("      证据: {}", ins.evidence);
                    println!("      处方: {}", ins.prescription);
                }
            }
        }
        BodyCommands::Approve {
            action,
            target,
            issued_by,
            ttl_secs,
            json,
        } => {
            if std::env::var("AGENT_BODY_SESSION_ID")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
            {
                anyhow::bail!(
                    "安全红线拦截：检测到活跃 Agent 会话环境变量 (AGENT_BODY_SESSION_ID)，禁止在 Agent 进程内自签发带外 L2 审批令牌；请在人工终端执行 `agent-body body approve`"
                );
            }
            let env_user = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let issuer = issued_by
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or(env_user)
                .unwrap_or_else(|| "cli-operator".to_string());
            let issued = agent_body::body::issue_approval_token(
                storage.provider().as_ref(),
                &action,
                target.as_deref(),
                &issuer,
                ttl_secs,
            )?;
            agent_body::audit::AuditLogger::record_best_effort(
                &storage,
                agent_body::audit::AuditEventInput::in_agent(
                    "cli",
                    "policy",
                    "issue_approval_token",
                )
                .with_target(
                    "action",
                    format!(
                        "{}{}",
                        issued.ticket.action,
                        issued
                            .ticket
                            .target
                            .as_deref()
                            .map(|t| format!(":{}", t))
                            .unwrap_or_default()
                    ),
                )
                .with_outcome("success")
                .with_elapsed_us(t0.elapsed().as_micros() as i64)
                .with_delta(serde_json::json!({
                    "token_hash": issued.ticket.token_hash,
                    "action": issued.ticket.action,
                    "target": issued.ticket.target,
                    "issued_by": issued.ticket.issued_by,
                    "expires_at": issued.ticket.expires_at,
                })),
            );
            let payload = serde_json::json!({
                "approval_token": issued.token,
                "ticket": issued.ticket,
            });
            if json {
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("🔐 已签发带外一次性 L2 审批令牌 (SHA-256={}...)", &issued.ticket.token_hash[..12.min(issued.ticket.token_hash.len())]);
                println!("  - action:     {}", issued.ticket.action);
                if let Some(ref t) = issued.ticket.target {
                    println!("  - target:     {}", t);
                }
                println!("  - issued_by:  {}", issued.ticket.issued_by);
                println!("  - expires_at: {}", issued.ticket.expires_at);
                println!("  - token:      {}", payload["approval_token"].as_str().unwrap_or(""));
            }
        }
        BodyCommands::Session { action } => {
            use agent_body::session::ephemeral_ledger::{
                audit_session_residue, default_ledger_dir, load_session_resources,
                reclaim_session, register_resource, RegisterResourceInput, ResourceDisposition,
                ResourceKind,
            };
            match action {
                SessionCommands::Resources { session_id } => {
                    let resources = load_session_resources(&default_ledger_dir(), &session_id)?;
                    let audit = audit_session_residue(&session_id)?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "session_id": audit.session_id,
                            "resources": resources,
                            "audit": audit,
                        }))?
                    );
                }
                SessionCommands::RegisterResource {
                    session_id,
                    kind,
                    disposition,
                    path,
                    pid,
                    port,
                    command,
                    container_id,
                    purpose,
                } => {
                    let entry = register_resource(RegisterResourceInput {
                        session_id,
                        kind: ResourceKind::parse(&kind)?,
                        disposition: disposition
                            .as_deref()
                            .map(ResourceDisposition::parse)
                            .transpose()?,
                        id: None,
                        path,
                        pid,
                        port,
                        command,
                        container_id,
                        purpose,
                    })?;
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                }
                SessionCommands::Reclaim {
                    session_id,
                    apply,
                    note_dir,
                } => {
                    let rep = reclaim_session(&session_id, !apply, note_dir.as_deref(), None)?;
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                }
            }
        }
    }

    Ok(())
}
