use anyhow::{Context, Result};
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub(super) fn record_cli_body_state(storage: &Storage, out: &str, t0: std::time::Instant) {
    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
        storage.provider().as_ref(),
        "cli",
        "body_state",
        out,
        t0.elapsed().as_micros() as i64,
    );
}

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
                record_cli_body_state(&storage, &out, t0);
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
                record_cli_body_state(&storage, &out, t0);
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
                record_cli_body_state(&storage, &out, t0);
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
                record_cli_body_state(&storage, &out, t0);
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
                record_cli_body_state(&storage, &out, t0);
                if json {
                    println!("{}", out);
                } else {
                    println!(
                        "🎛️ Agent Body 运行模式: mode={} | shadow_primary={} | mcp_profile={} ({}/{} 工具, Schema {} B, 减税 {:.1}%)",
                        payload["mode"].as_str().unwrap_or("body_only"),
                        payload["shadow_primary"].as_str().unwrap_or("live"),
                        payload["mcp_profile"].as_str().unwrap_or("full"),
                        payload["mcp_tools_active_count"].as_u64().unwrap_or(47),
                        payload["mcp_tools_full_count"].as_u64().unwrap_or(47),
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
                record_cli_body_state(&storage, &out, t0);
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
                record_cli_body_state(&storage, &out, t0);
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
        BodyCommands::Approve {
            action,
            target,
            issued_by,
            ttl_secs,
            payload_sha256,
            ticket_ref,
            bound_agent,
            risk_summary,
            json,
        } => {
            let env_session = std::env::var("AGENT_BODY_SESSION_ID")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
            let env_agent_caller = std::env::var("AGENT_BODY_CALLER_KIND")
                .map(|v| v.trim().eq_ignore_ascii_case("agent"))
                .unwrap_or(false);
            if env_session || env_agent_caller {
                anyhow::bail!(
                    "安全红线拦截：检测到活跃 Agent 会话环境变量 (AGENT_BODY_SESSION_ID / AGENT_BODY_CALLER_KIND=agent)，禁止在 Agent 进程内自签发带外 L2 审批令牌；请在人工终端执行 `agent-body body approve`"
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
            let bind_opts = agent_body::body::ApprovalBindOptions {
                payload_sha256,
                ticket_ref,
                risk_summary,
                bound_agent,
            };
            let issued = agent_body::body::issue_approval_token_bound(
                storage.provider().as_ref(),
                &action,
                target.as_deref(),
                &issuer,
                ttl_secs,
                &bind_opts,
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
                    "payload_sha256": issued.ticket.payload_sha256,
                    "ticket_ref": issued.ticket.ticket_ref,
                    "bound_agent": issued.ticket.bound_agent,
                    "risk_summary": issued.ticket.risk_summary,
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
                if let Some(ref h) = issued.ticket.payload_sha256 {
                    println!("  - payload:    {}", h);
                }
                if let Some(ref r) = issued.ticket.ticket_ref {
                    println!("  - ticket_ref: {}", r);
                }
                if let Some(ref a) = issued.ticket.bound_agent {
                    println!("  - agent:      {}", a);
                }
                if let Some(ref s) = issued.ticket.risk_summary {
                    println!("  - risk:       {}", s);
                }
                println!("  - issued_by:  {}", issued.ticket.issued_by);
                println!("  - expires_at: {}", issued.ticket.expires_at);
                println!("  - token:      {}", payload["approval_token"].as_str().unwrap_or(""));
            }
        }
        BodyCommands::Branches {
            restore,
            confirm,
            gc,
            branch_dir,
            json,
        } => {
            use agent_body::storage::state_branch::{default_branch_dir, StateBranchManager};
            if restore.is_some() && gc {
                anyhow::bail!("--restore 与 --gc 不可同时指定");
            }
            let dir = if let Some(d) = branch_dir {
                d
            } else if let Some(data_dir) =
                agent_body::body::capsule_lease::resolve_storage_data_dir(&storage)
            {
                default_branch_dir(&data_dir)
            } else {
                anyhow::bail!(
                    "当前存储后端非文件型 SQLite，请通过 --branch-dir 指定状态分支目录"
                );
            };
            let now = chrono::Utc::now().timestamp();
            if gc {
                let deleted = StateBranchManager::gc_expired_branches(&dir, now)?;
                let deleted_count = deleted.len();
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "branch_dir": dir,
                            "gc_deleted": deleted,
                            "deleted_count": deleted_count,
                        }))?
                    );
                } else if deleted.is_empty() {
                    println!("🧹 无过期状态分支需要回收 ({})", dir.display());
                } else {
                    println!("🧹 已回收 {} 个过期状态分支 ({}):", deleted_count, dir.display());
                    for id in &deleted {
                        println!("  - {}", id);
                    }
                }
            } else if let Some(branch_id) = restore {
                let meta = StateBranchManager::load_branch_metadata(&dir, &branch_id)?;
                if !confirm {
                    let status = StateBranchManager::inspect_branch(&meta, now)?;
                    let hint = format!(
                        "agent-body body branches --restore {} --confirm",
                        meta.branch_id
                    );
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "mode": "dry_run",
                                "branch_dir": dir,
                                "metadata": meta,
                                "expired": status.expired,
                                "branch_db_exists": status.branch_db_exists,
                                "sha256_valid": status.sha256_valid,
                                "ready_to_restore": status.ready_to_restore,
                                "confirm_command": hint,
                            }))?
                        );
                    } else {
                        println!("🔍 状态分支只读预检 (dry-run): {}", meta.branch_id);
                        println!("  - label:            {}", meta.label);
                        println!("  - source_db:        {}", meta.source_db.display());
                        println!("  - branch_db:        {}", meta.branch_db.display());
                        println!("  - created_at:       {}", meta.created_at);
                        println!("  - expires_at:       {}", meta.expires_at);
                        println!("  - expired:          {}", status.expired);
                        println!("  - branch_db_exists: {}", status.branch_db_exists);
                        println!("  - sha256_valid:     {}", status.sha256_valid);
                        println!("  - ready_to_restore: {}", status.ready_to_restore);
                        if status.ready_to_restore {
                            println!("💡 确认执行原子回滚（自动生成 pre-merge 备份）:\n   {}", hint);
                        } else {
                            println!("⚠️ 当前分支不满足回滚前提，禁止执行恢复。");
                        }
                    }
                } else {
                    // 必须先释放 CLI 自身 SQLite 连接，防止自阻塞 PRAGMA wal_checkpoint(TRUNCATE)
                    drop(storage);
                    let pre_merge_backup = StateBranchManager::merge_branch(&meta, now)
                        .with_context(|| {
                            "状态分支回滚失败（若 agent-body daemon 正在运行，请先停止服务再重试）"
                        })?;
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "mode": "restored",
                                "branch_id": meta.branch_id,
                                "source_db": meta.source_db,
                                "pre_merge_backup": pre_merge_backup,
                            }))?
                        );
                    } else {
                        println!("✅ 已完成状态分支原子回滚: {}", meta.branch_id);
                        println!("  - source_db:        {}", meta.source_db.display());
                        println!("  - pre_merge_backup: {}", pre_merge_backup.display());
                    }
                }
            } else {
                let entries = StateBranchManager::list_branches(&dir, now)?;
                let total = entries.len();
                let expired = entries.iter().filter(|e| e.expired).count();
                let active = total.saturating_sub(expired);
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "branch_dir": dir,
                            "total": total,
                            "active": active,
                            "expired": expired,
                            "branches": entries,
                        }))?
                    );
                } else {
                    println!(
                        "🌿 状态分支列表 ({}): total={} active={} expired={}",
                        dir.display(),
                        total,
                        active,
                        expired
                    );
                    if entries.is_empty() {
                        println!("  (暂无分支快照)");
                    } else {
                        for e in &entries {
                            let state = if !e.branch_db_exists {
                                "missing"
                            } else if e.expired {
                                "expired"
                            } else {
                                "active"
                            };
                            println!(
                                "  - {:<28} [{:<7}] label={} size={}B created={} expires={}",
                                e.metadata.branch_id,
                                state,
                                e.metadata.label,
                                e.branch_db_bytes,
                                e.metadata.created_at,
                                e.metadata.expires_at
                            );
                        }
                    }
                }
            }
        }
        BodyCommands::Role { action } => {
            super::body_role::handle_body_role(action, cfg, &storage)?;
        }
        BodyCommands::Awaken { action } => {
            super::body_awaken::handle_body_awaken(action, cfg, &storage)?;
        }
        BodyCommands::Emp { action } => {
            super::body_emp::handle_body_emp(*action, cfg, &storage)?;
        }
        other => {
            if let Some(rem) = super::body_guardrails::try_handle_body_guardrails(other, cfg, &storage)? {
                if let Some(rem2) = super::body_enterprise::try_handle_body_enterprise(rem, cfg, &storage)? {
                    super::body_telemetry::handle_body_telemetry(rem2, &storage, t0)?;
                }
            }
        }
    }

    Ok(())
}
