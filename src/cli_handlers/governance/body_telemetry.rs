use anyhow::Result;
use agent_body::storage::Storage;
use crate::cli_args::{BodyCommands, SessionCommands};

pub(super) fn handle_body_telemetry(
    action: BodyCommands,
    storage: &Storage,
    t0: std::time::Instant,
) -> Result<()> {
    match action {
        BodyCommands::PerfSnapshot { label, set_baseline, json } => {
            let snap = agent_body::body::BodyPerfEngine::capture_snapshot(
                storage,
                Some(&label),
                set_baseline,
            )?;
            let out = serde_json::to_string_pretty(&snap)?;
            super::body::record_cli_body_state(storage, &out, t0);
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
                    storage,
                    snap_a.as_deref(),
                    snap_b.as_deref(),
                    vs_baseline,
                )?
            };
            let out = serde_json::to_string_pretty(&rep)?;
            super::body::record_cli_body_state(storage, &out, t0);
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
            super::body::record_cli_body_state(storage, &out, t0);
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
            super::body::record_cli_body_state(storage, &out, t0);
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
                storage,
                &kind,
                &id,
            )?;
            let out = serde_json::to_string_pretty(&res)?;
            super::body::record_cli_body_state(storage, &out, t0);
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
            let rep = agent_body::body::BodyPerfEngine::run_l1_auto_tune(storage)?;
            let out = serde_json::to_string_pretty(&rep)?;
            super::body::record_cli_body_state(storage, &out, t0);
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
        BodyCommands::Evolution { window, days, snapshot, history, features, json } => {
            let window = days.map(|d| format!("{d}d")).unwrap_or(window);
            let history_limit = history.clamp(1, 100);
            let mut report = agent_body::feedback::product_evolution::ProductEvolutionEngine::evaluate(
                storage,
                &window,
                history_limit,
            );
            let snapshot_id = if snapshot {
                let id = agent_body::feedback::product_evolution::ProductEvolutionEngine::save_snapshot(
                    storage,
                    &report,
                )?;
                report.recent_snapshots =
                    agent_body::feedback::product_evolution::ProductEvolutionEngine::list_snapshots(
                        storage,
                        history_limit,
                    );
                Some(id)
            } else {
                None
            };
            let out = if let Some(ref sid) = snapshot_id {
                serde_json::to_string_pretty(&serde_json::json!({
                    "snapshot_id": sid,
                    "report": report,
                }))?
            } else {
                serde_json::to_string_pretty(&report)?
            };
            super::body::record_cli_body_state(storage, &out, t0);
            if json {
                println!("{}", out);
            } else {
                if let Some(ref sid) = snapshot_id {
                    println!("📸 已落盘进化快照: `{}`", sid);
                }
                if features {
                    println!(
                        "{}",
                        agent_body::feedback::feature_scorecard::render_feature_scorecards_markdown(
                            &report.feature_scorecards,
                            &report.slow_drift_alerts,
                        )
                    );
                    if !report.failure_taxonomy_summary.is_empty() {
                        println!("\n### 故障分类汇总 (Failure Taxonomy)");
                        for (cls, cnt) in &report.failure_taxonomy_summary {
                            println!("- `{}`: {}", cls, cnt);
                        }
                    }
                } else {
                    println!(
                        "{}",
                        agent_body::feedback::product_evolution_ops::render_evolution_markdown(&report)
                    );
                }
            }
        }
        BodyCommands::EvolutionCollect {
            mode,
            snapshot_interval_secs,
            shadow_sample_rate,
            harvest,
            json,
        } => {
            use agent_body::config::{Config, EvolutionCollectionMode};
            use agent_body::feedback::evolution_collector::EvolutionCollector;
            let cfg = Config::load_effective_or_default();
            let has_mutation = mode.is_some()
                || snapshot_interval_secs.is_some()
                || shadow_sample_rate.is_some()
                || harvest.is_some();
            let status = if has_mutation {
                let next_mode = match mode.as_deref() {
                    Some(m) => EvolutionCollectionMode::parse_str(m).ok_or_else(|| {
                        anyhow::anyhow!("未知 mode '{}'，仅支持: off | standard | deep", m)
                    })?,
                    None => cfg.effective_evolution_mode(),
                };
                let (_, updated) = Config::update_evolution_config(
                    None,
                    next_mode,
                    snapshot_interval_secs,
                    shadow_sample_rate,
                    harvest,
                )?;
                EvolutionCollector::status(storage, &updated)
            } else {
                EvolutionCollector::status(storage, &cfg)
            };
            let out = serde_json::to_string_pretty(&status)?;
            super::body::record_cli_body_state(storage, &out, t0);
            if json {
                println!("{}", out);
            } else {
                println!("🧬 日常演进数据采集状态（零额外 Token 保证 (+0 tok) · 100% 本地脱敏）");
                println!(
                    "  - 档位: {} | harvest_enabled={} | snapshot_interval={}s | shadow_sample_rate={:.2}",
                    status.mode,
                    status.harvest_enabled,
                    status.snapshot_interval_secs,
                    status.shadow_sample_rate
                );
                println!(
                    "  - 快照数: {} (最新: {}) | 摩擦样本: {} 条 / {} B",
                    status.snapshot_count,
                    status.latest_snapshot_at.as_deref().unwrap_or("-"),
                    status.harvest_case_count,
                    status.harvest_bytes
                );
                println!(
                    "  - 近 30d 审计事件: {} | Shadow A/B 样本: {}",
                    status.audit_events_30d, status.shadow_ab_samples_30d
                );
                println!("  - 样本文件: {}", status.harvest_file_path);
                println!("  - 导出目录: {}", status.packs_dir);
            }
        }
        BodyCommands::EvolutionExport { window, out, json } => {
            use agent_body::config::Config;
            use agent_body::feedback::evolution_collector::{
                EvolutionCollector, EvolutionExportOptions,
            };
            let cfg = Config::load_effective_or_default();
            let res = EvolutionCollector::export_pack(
                storage,
                &cfg,
                &EvolutionExportOptions { window, out_dir: out },
            )?;
            let out_json = serde_json::to_string_pretty(&res)?;
            super::body::record_cli_body_state(storage, &out_json, t0);
            if json {
                println!("{}", out_json);
            } else {
                println!("📦 已导出 100% 本地脱敏离线演进分析包: {}", res.output_dir);
                println!("  - digest:    {}", res.digest_path);
                println!("  - jsonl:     {}", res.harvest_jsonl_path);
                println!("  - manifest:  {}", res.manifest_path);
                println!(
                    "  - 隐私复检: raw_secrets_verified_zero={} | raw_home_verified_zero={} (redactions={}, path_masks={})",
                    res.privacy_audit.raw_secrets_verified_zero,
                    res.privacy_audit.raw_home_verified_zero,
                    res.privacy_audit.secret_redactions,
                    res.privacy_audit.path_masks
                );
                println!("  - 复现命令: {}", res.replay_bench_command);
            }
        }
        BodyCommands::IssueCandidates(args) => {
            use agent_body::config::Config;
            use agent_body::feedback::issue_flywheel::{
                IssueCandidatesOptions, IssueFlywheelEngine, PrivacyTier,
            };
            let parsed_tier = PrivacyTier::parse_str(&args.tier).ok_or_else(|| {
                anyhow::anyhow!("无效的隐私分级 '{}': 仅支持 l0 | l1 | l2", args.tier)
            })?;
            let cfg = Config::load_effective_or_default();
            let window = args.days.map(|d| format!("{d}d")).unwrap_or(args.window);
            let rep = IssueFlywheelEngine::collect_candidates(
                storage,
                &cfg,
                &IssueCandidatesOptions {
                    window,
                    min_count: args.min_count,
                    tier: parsed_tier,
                    category_filter: args.category,
                    repo: args.repo,
                    include_reported: args.include_reported,
                },
            )?;
            let out_json = serde_json::to_string_pretty(&rep)?;
            super::body::record_cli_body_state(storage, &out_json, t0);
            if args.json {
                println!("{}", out_json);
            } else {
                println!(
                    "🛰️  0-Token Issue 候选扫描 v{} (window={} | min_count={} | tier={} | 晋级={} | 低频抑制={} | 冷却/静默抑制={})",
                    rep.flywheel_version,
                    rep.window,
                    rep.min_count,
                    rep.privacy_tier,
                    rep.candidates.len(),
                    rep.suppressed_below_threshold,
                    rep.suppressed_cooldown_or_muted
                );
                for c in &rep.candidates {
                    println!(
                        "  - [{}][{}][{}] {} ({}/{} {:.2}%) | {} | {}",
                        c.severity,
                        c.category,
                        c.report_state,
                        c.fingerprint,
                        c.occurrences,
                        c.denominator_calls,
                        c.friction_rate_bps as f64 / 100.0,
                        c.component,
                        c.title_hint
                    );
                }
                println!(
                    "  - 隐私复检: verified_clean={} (secrets={}, paths={}, ips={}, emails={}, urls={}) | 升级衰减={}/{} ({:.1}%)",
                    rep.privacy_audit.verified_clean,
                    rep.privacy_audit.secret_redactions,
                    rep.privacy_audit.path_masks,
                    rep.privacy_audit.private_ip_masks,
                    rep.privacy_audit.email_masks,
                    rep.privacy_audit.url_masks,
                    rep.self_observability.post_upgrade_decayed_count,
                    rep.self_observability.post_upgrade_prior_reported,
                    rep.self_observability.post_upgrade_decay_rate * 100.0
                );
            }
        }
        BodyCommands::IssueDraft(args) => {
            use agent_body::config::Config;
            use agent_body::feedback::issue_flywheel::{IssueDraftOptions, IssueFlywheelEngine};
            let cfg = Config::load_effective_or_default();
            let draft = IssueFlywheelEngine::build_draft(
                storage,
                &cfg,
                &IssueDraftOptions {
                    window: args.window,
                    min_count: args.min_count,
                    fingerprint: args.fingerprint,
                    repo: args.repo,
                    out_path: args.out,
                    include_llm_bundle: args.llm_bundle,
                    include_reported: args.include_reported,
                },
            )?;
            let out_json = serde_json::to_string_pretty(&draft)?;
            super::body::record_cli_body_state(storage, &out_json, t0);
            if args.json {
                println!("{}", out_json);
            } else {
                println!("{}", draft.issue_markdown);
                println!("--- 查重命令 ---\n{}", draft.gh_dedup_command);
                println!("--- 命中已有 Issue 时的 +1 评论 ---\n{}", draft.dedup_comment_markdown);
                println!("--- 确认无重复后建单命令 ---\n{}", draft.gh_create_command);
                if let Some(p) = draft.written_path {
                    println!("已落盘草案: {}", p);
                }
                if let Some(bundle) = draft.llm_enrichment_bundle {
                    println!("--- 隔离式 LLM 润色输入包 ({} B) ---\n{}", serde_json::to_string(&bundle)?.len(), serde_json::to_string_pretty(&bundle)?);
                }
            }
        }
        BodyCommands::IssueMark(args) => {
            use agent_body::feedback::issue_flywheel::{
                record_issue_mark, IssueLedgerEntry, IssueMarkStatus,
            };
            let status = IssueMarkStatus::parse_str(&args.status).ok_or_else(|| {
                anyhow::anyhow!(
                    "无效状态 '{}': 仅支持 reported | commented_plus_one | muted | reset",
                    args.status
                )
            })?;
            let entry = IssueLedgerEntry::new(
                args.fingerprint,
                status,
                env!("CARGO_PKG_VERSION"),
                args.issue_number,
                args.issue_url,
                &args.note,
                args.cooldown_days,
            );
            let saved = record_issue_mark(storage, entry)?;
            let out_json = serde_json::to_string_pretty(&saved)?;
            super::body::record_cli_body_state(storage, &out_json, t0);
            if args.json {
                println!("{}", out_json);
            } else {
                println!(
                    "已记录指纹账本: {} -> {} (ver={}, cooldown={}d)",
                    saved.fingerprint, saved.status, saved.reported_version, saved.cooldown_days
                );
            }
        }
        BodyCommands::IssueSubmit(args) => {
            use agent_body::config::Config;
            use agent_body::feedback::issue_flywheel::{submit_or_preview_issue, IssueSubmitOptions};
            let cfg = Config::load_effective_or_default();
            let res = submit_or_preview_issue(
                storage,
                &cfg,
                &IssueSubmitOptions {
                    fingerprint: args.fingerprint,
                    window: args.window,
                    repo: args.repo,
                    title: args.title,
                    body_file: args.body_file,
                    inline_markdown: None,
                    confirm: args.confirm && !args.dry_run,
                },
            )?;
            let out_json = serde_json::to_string_pretty(&res)?;
            super::body::record_cli_body_state(storage, &out_json, t0);
            if args.json {
                println!("{}", out_json);
            } else {
                println!("{} [dedup_action={}]", res.message, res.dedup_action);
                if !res.planned_gh_args.is_empty() {
                    println!("计划命令: gh {}", res.planned_gh_args.join(" "));
                }
                if let Some(url) = res.submitted_url {
                    println!("已提交: {}", url);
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
                    json: _json,
                } => {
                    let rep = reclaim_session(&session_id, !apply, note_dir.as_deref(), None)?;
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                }
            }
        }
        _ => unreachable!("non-telemetry BodyCommands routed to handle_body_telemetry"),
    }
    Ok(())
}
