use anyhow::Result;
use agent_body::config::Config;
use agent_body::memory::MemoryManager;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_memory(action: MemoryCommands, cfg: &Config, storage: Storage) -> Result<()> {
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
            let scope_opt = tenant_scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let is_tx_provider = cfg.memory.is_tx_provider();
            let tx_label = if cfg.memory.provider.trim().eq_ignore_ascii_case("seekdb") {
                "SeekDB MVCC"
            } else {
                "PG MVCC"
            };
            let has_local_cas_opts = supersedes.is_some()
                || expected_version.is_some()
                || expires_at.is_some()
                || !evidence.is_empty();
            if is_tx_provider
                || fk_opt.is_some()
                || expected_epoch.is_some()
                || scope_opt.is_some()
            {
                if has_local_cas_opts && (fk_opt.is_some() || expected_epoch.is_some()) {
                    anyhow::bail!(
                        "CONFLICTING_MEMORY_OPTIONS: --fact-key/--expected-epoch (PG/SeekDB MVCC) 与 --supersedes/--expected-version/--expires-at/--evidence (本地版本 CAS) 不可同时混用，请按目标后端二选一"
                    );
                }
                let mut pg_err: Option<String> = None;
                if !has_local_cas_opts {
                    match cfg.build_tx_memory_provider(storage.clone()) {
                        Ok(tx_prov) => match tx_prov.tx_health() {
                            Ok(health) if health.connected => {
                                let fk = fk_opt
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("cli:{}", uuid::Uuid::new_v4()));
                                let scope = scope_opt
                                    .unwrap_or_else(|| cfg.memory.effective_tx_tenant_scope())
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
                                    "✅ 事务级记忆已保存 ({}): event_id={}, fact_key={}, tx_epoch={}, retries={}",
                                    tx_label, out.event_id, fk, out.tx_epoch, out.retries
                                );
                                return Ok(());
                            }
                            Ok(health) => {
                                pg_err = Some(if health.detail.trim().is_empty() {
                                    "事务记忆后端未连通".to_string()
                                } else {
                                    health.detail
                                });
                            }
                            Err(e) => pg_err = Some(e.to_string()),
                        },
                        Err(e) => pg_err = Some(e.to_string()),
                    }
                }
                let suffix = pg_err.as_deref().map(|e| format!(": {e}")).unwrap_or_default();
                if expected_epoch.is_some() {
                    anyhow::bail!(
                        "expected_epoch (MVCC CAS) 要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite{suffix}"
                    );
                }
                if scope_opt.is_some() {
                    anyhow::bail!(
                        "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite{suffix}"
                    );
                }
                if is_tx_provider && !cfg.memory.fallback_to_sqlite {
                    anyhow::bail!(
                        "已配置 memory.provider=\"{}\" 且关闭 fallback_to_sqlite，事务记忆后端不可用{suffix}",
                        cfg.memory.provider.trim()
                    );
                }
            }
            let canonical_type = MemoryManager::normalize_memory_type(&r#type)?;
            let mm = MemoryManager::new(storage);
            let mut local_tags = Vec::new();
            if let Some(fk) = fk_opt {
                local_tags.push(format!("fact_key:{fk}"));
            }
            let resolved_supersedes = supersedes
                .or_else(|| mm.resolve_local_fact_supersedes(canonical_type, &content, fk_opt));
            let outcome = mm.add_with_options(
                canonical_type,
                &content,
                summary.as_deref(),
                Some("cli"),
                local_tags,
                agent_body::memory::MemoryAddOptions {
                    expires_at,
                    supersedes_id: resolved_supersedes,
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
            for warning in &outcome.risk_warnings {
                println!("  ⚠️ {warning}");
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
            let explicit_scope = tenant_scope
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let is_tx_provider = cfg.memory.is_tx_provider();
            let require_external_tx =
                explicit_scope.is_some() || (is_tx_provider && !cfg.memory.fallback_to_sqlite);
            let tx_mode = if cfg.memory.provider.trim().eq_ignore_ascii_case("seekdb") {
                "seekdb"
            } else {
                "pg_tx"
            };
            if explicit_scope.is_some() && !is_tx_provider {
                anyhow::bail!(
                    "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite（请配置 [memory] provider 与连接串，或移除 --tenant-scope）"
                );
            }
            if as_of_epoch.is_some() || include_history || is_tx_provider {
                let tx_prov_res = cfg.build_tx_memory_provider(storage.clone());
                if require_external_tx && tx_prov_res.is_err() {
                    let detail = tx_prov_res
                        .as_ref()
                        .err()
                        .map(|e| {
                            format!(
                                " ({})",
                                agent_body::scanner::SecretRedactor::redact_single_line(
                                    &e.to_string()
                                )
                            )
                        })
                        .unwrap_or_default();
                    let reason = if explicit_scope.is_some() {
                        "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")"
                    } else {
                        "事务记忆后端不可用且 fallback_to_sqlite=false"
                    };
                    anyhow::bail!("{reason}，拒绝静默降级至 SQLite{detail}");
                }
                if let Ok(tx_prov) = tx_prov_res {
                    let scope = explicit_scope
                        .unwrap_or_else(|| cfg.memory.effective_tx_tenant_scope())
                        .to_string();
                    let snap = tx_prov
                        .search_tx(
                            &query,
                            &agent_body::memory::TxSearchOptions {
                                tenant_scope: scope,
                                as_of_epoch,
                                include_history,
                                limit,
                            },
                        )
                        .map_err(|e| {
                            anyhow::anyhow!(
                                "事务记忆后端 ({tx_mode}) 查询失败: {}",
                                agent_body::scanner::SecretRedactor::redact_single_line(
                                    &e.to_string()
                                )
                            )
                        })?;
                    if require_external_tx && snap.fallback_active {
                        let reason = if explicit_scope.is_some() {
                            "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")"
                        } else {
                            "事务记忆后端不可用且 fallback_to_sqlite=false"
                        };
                        anyhow::bail!("{reason}，当前检测到后端回退，拒绝静默降级至 SQLite");
                    }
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
                                tx_mode,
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
                    let conflict_badge = if !r.memory.contradiction_refs.is_empty() {
                        format!(" ⚠️ [CONFLICT: {} 条待核查]", r.memory.contradiction_refs.len())
                    } else {
                        String::new()
                    };
                    let stale = agent_body::memory::revision::find_stale_file_evidences(&r.memory.tags);
                    let stale_badge = if stale.is_empty() {
                        String::new()
                    } else {
                        format!(" [STALE_EVIDENCE: {}]", stale.join(", "))
                    };
                    let risk_badge = if r
                        .memory
                        .tags
                        .iter()
                        .any(|t| t == agent_body::memory::UNVERIFIED_DESTRUCTIVE_TAG)
                    {
                        "[⚠️ UNVERIFIED_DESTRUCTIVE] "
                    } else {
                        ""
                    };
                    let line = format!("  - {}[{}] {} [RRF: {:.4}]{}{}{} (ID: {})\n",
                        risk_badge, r.memory.memory_type, r.memory.content, r.rrf_score, sim_str, conflict_badge, stale_badge, r.memory.id);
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
                    let stale = agent_body::memory::revision::find_stale_file_evidences(&m.tags);
                    let stale_badge = if stale.is_empty() {
                        String::new()
                    } else {
                        format!(" [STALE_EVIDENCE: {}]", stale.join(", "))
                    };
                    let risk_badge = if m
                        .tags
                        .iter()
                        .any(|t| t == agent_body::memory::UNVERIFIED_DESTRUCTIVE_TAG)
                    {
                        "[⚠️ UNVERIFIED_DESTRUCTIVE] "
                    } else {
                        ""
                    };
                    let line = format!("  - {}[{}] {}{} (ID: {})\n", risk_badge, m.memory_type, m.content, stale_badge, m.id);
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
                let tx_count = match cfg.build_tx_memory_provider(storage.clone()) {
                    Ok(tx_prov) => tx_prov.tombstone_fact(
                        &agent_body::body::manifest::compute_body_id(),
                        &cfg.memory.pg_tenant_scope,
                        fk,
                        "cli_memory_audit_tombstone",
                    )?,
                    Err(e) => {
                        eprintln!("[MemoryAudit][WARN] 事务记忆后端不可用，仅清理本地 SQLite: {e}");
                        0
                    }
                };
                let fk_tag = format!("fact_key:{fk}");
                let mut sqlite_count = 0usize;
                for m in storage.list_all_active_memories(10_000)? {
                    if m.tags.iter().any(|t| t == &fk_tag || t == fk) {
                        match agent_body::memory::retire_memory(
                            &storage,
                            &m.id,
                            None,
                            Some("cli_memory_audit_tombstone"),
                            Some("cli"),
                        ) {
                            Ok(_) => sqlite_count += 1,
                            Err(e) => eprintln!(
                                "[MemoryAudit][WARN] 淘汰 SQLite 记忆 '{}' 失败: {e}",
                                m.id
                            ),
                        }
                    }
                }
                let total = tx_count + (sqlite_count as u64);
                if total == 0 {
                    println!("ℹ️ 未匹配到 fact_key='{}' 的活跃条目（事务后端 0 条，本地 SQLite 0 条）。", fk);
                } else {
                    println!(
                        "✅ 已将 fact_key='{}' 墓碑化（总计 {} 条：事务后端 {} 条，本地 SQLite {} 条，0% 僵尸召回）。",
                        fk, total, tx_count, sqlite_count
                    );
                }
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
    Ok(())
}
