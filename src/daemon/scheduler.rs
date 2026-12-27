use std::sync::{Arc, OnceLock};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use crate::coordination::vqueue::{QuotaScope, TrafficTrack, VirtualQueueScheduler};
use crate::storage::Storage;
use crate::env::EnvCollector;
use crate::fact::property_graph::PropertyGraphOrganizer;
use crate::memory::lifecycle::MemoryLifecycleManager;
use crate::scanner::state_machine::ScanStateMachine;

const MAX_DAEMON_SYNC_ENRICH_BATCH: usize = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerCycleReport {
    pub synced_processes: usize,
    pub graph_nodes_updated: usize,
    pub graph_edges_updated: usize,
    pub memory_conflicts_found: usize,
    pub scan_job_resumed: bool,
    pub expired_locks_cleaned: usize,
    #[serde(default)]
    pub expired_branches_cleaned: usize,
    pub assets_enriched: usize,
    #[serde(default)]
    pub homeostasis_score: f64,
    #[serde(default)]
    pub homeostasis_healed: bool,
    #[serde(default, alias = "awr_snapshot_captured")]
    pub perf_snapshot_captured: bool,
    #[serde(default)]
    pub sleep_events_compacted: usize,
    #[serde(default)]
    pub expired_memories_archived: usize,
    #[serde(default)]
    pub events_archived_pruned: usize,
    #[serde(default)]
    pub audit_outbox_flushed: usize,
    #[serde(default)]
    pub stale_session_ledgers: usize,
    #[serde(default)]
    pub anti_entropy_health_score: f64,
    #[serde(default)]
    pub anti_entropy_repairs_applied: usize,
    #[serde(default)]
    pub core_elapsed_ms: u64,
    #[serde(default)]
    pub enrichment_elapsed_ms: u64,
    #[serde(default)]
    pub audit_evolution_ran: bool,
    #[serde(default)]
    pub audit_evolution_hotspots: usize,
    #[serde(default)]
    pub canonical_projection_checked: bool,
    #[serde(default)]
    pub canonical_projection_drifts: usize,
}

fn check_canonical_projection_drift(storage: &Storage, limit: usize) -> (bool, usize) {
    match crate::storage::canonical::reconcile_audit_projection_digest(
        storage.provider().as_ref(),
        limit,
    ) {
        Ok(rep) => {
            let drifts = if rep.in_sync {
                0
            } else {
                (rep.missing_in_projection + rep.missing_in_canonical).max(1)
            };
            if drifts > 0 {
                eprintln!(
                    "[Scheduler][Canonical][WARN] 规范流与 audit_events 投影存在摘要漂移: canonical={}, projection={}, missing_in_projection={}, missing_in_canonical={}",
                    rep.canonical_count,
                    rep.projection_count,
                    rep.missing_in_projection,
                    rep.missing_in_canonical
                );
            }
            (true, drifts)
        }
        Err(e) => {
            eprintln!("[Scheduler][Canonical][WARN] 规范流投影摘要对账失败: {}", e);
            (false, 0)
        }
    }
}

fn should_run_periodic_audit_evolution(storage: &Storage, min_interval_mins: i64) -> bool {
    let rows = match storage.query_audit_events(&crate::storage::models::AuditQueryFilter {
        category: Some("audit_evolution".to_string()),
        limit: 1,
        ..Default::default()
    }) {
        Ok(rows) => rows,
        Err(_) => return false,
    };
    let Some(latest) = rows.first() else {
        return true;
    };
    let raw = latest.created_at.trim();
    let parsed_utc = chrono::DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S")
                .map(|ndt| ndt.and_utc())
        });
    match parsed_utc {
        Ok(ts) => chrono::Utc::now().signed_duration_since(ts).num_minutes() >= min_interval_mins,
        Err(_) => false,
    }
}

fn should_auto_repair_anti_entropy(raw: Option<&str>) -> bool {
    raw.map(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
    .unwrap_or(false)
}

fn count_anti_entropy_repairs(
    rep: &crate::feedback::anti_entropy::AntiEntropyRepairReport,
) -> usize {
    rep.missing_assets_marked
        + rep.drifted_assets_refreshed
        + rep.missing_segment_assets_refreshed
        + rep.orphan_segments_deleted
        + rep.dangling_links_deleted
        + rep.zombie_skills_marked
        + rep.zombie_mcps_marked
        + rep.zombie_artifacts_marked
        + rep.expired_memories_archived
        + rep.fts_tables_rebuilt.len()
}

fn maybe_auto_repair_anti_entropy(
    storage: &Storage,
    ae: &crate::feedback::anti_entropy::AntiEntropyReport,
    auto_repair_enabled: bool,
) -> (f64, usize) {
    if !auto_repair_enabled || ae.health_score >= 95.0 || ae.total_defects == 0 {
        return (ae.health_score, 0);
    }
    match crate::feedback::anti_entropy::AntiEntropyEngine::repair(storage, false) {
        Ok(rep) => {
            let applied = count_anti_entropy_repairs(&rep);
            println!(
                "[Scheduler][AntiEntropy] opt-in 零破坏自愈完成: repaired={}, score {:.1} -> {:.1} (Δ{:+.1}, warnings={}, elapsed={}μs)",
                applied,
                rep.before_health_score,
                rep.after_health_score,
                rep.delta_score,
                rep.warnings.len(),
                rep.elapsed_us
            );
            (rep.after_health_score, applied)
        }
        Err(e) => {
            eprintln!("[Scheduler][AntiEntropy][WARN] opt-in 零破坏修复失败: {}", e);
            (ae.health_score, 0)
        }
    }
}

fn default_scheduler_vqueue() -> Arc<VirtualQueueScheduler> {
    static DEFAULT_VQUEUE: OnceLock<Arc<VirtualQueueScheduler>> = OnceLock::new();
    Arc::clone(DEFAULT_VQUEUE.get_or_init(|| Arc::new(VirtualQueueScheduler::with_defaults(8, 1))))
}

/// 后台巡查与增量调度引擎
pub struct BackgroundScheduler {
    storage: Storage,
    vqueue: Arc<VirtualQueueScheduler>,
    quota_scope: QuotaScope,
}

impl BackgroundScheduler {
    pub fn new(storage: Storage) -> Self {
        Self::with_vqueue(
            storage,
            default_scheduler_vqueue(),
            QuotaScope::new("local-host", "daemon", "background_scheduler"),
        )
    }

    pub fn with_vqueue(
        storage: Storage,
        vqueue: Arc<VirtualQueueScheduler>,
        quota_scope: QuotaScope,
    ) -> Self {
        Self {
            storage,
            vqueue,
            quota_scope,
        }
    }

    /// 执行一次Agent 本体深度环境巡检与事实图谱同步循环
    pub fn run_inspection_cycle(&self) -> Result<SchedulerCycleReport> {
        let _offline_permit = self
            .vqueue
            .try_acquire(&self.quota_scope, TrafficTrack::OfflineConsolidation)
            .map_err(|e| {
                anyhow::anyhow!(
                    "后台巡检被离线双轨配额拒绝 ({}): {}",
                    self.quota_scope,
                    e
                )
            })?;
        let t0 = std::time::Instant::now();
        // 1. 动态进程与端口采集
        let env_collector = EnvCollector::new(self.storage.clone());
        let synced_processes = env_collector.collect_and_sync_processes()
            .map(|v| v.len())
            .unwrap_or(0);

        // 2. 事实属性图增量构建与刷新
        let organizer = PropertyGraphOrganizer::new(self.storage.clone());
        let (graph_nodes, graph_edges) = organizer.build_host_graph()
            .unwrap_or((0, 0));
        let _fact_embedded = organizer.embed_fact_nodes(40).unwrap_or(0);

        // 3. 记忆生命周期健康度审计 & 向量补全
        let lifecycle = MemoryLifecycleManager::new(&self.storage);
        let memory_conflicts = lifecycle.audit_memories()
            .map(|r| r.conflict_count)
            .unwrap_or(0);
        let expired_memories_archived = match lifecycle.archive_expired() {
            Ok(count) => count,
            Err(err) => {
                eprintln!("[Scheduler][WARN] 过期记忆归档失败: {}", err);
                0
            }
        };
        match crate::memory::MemoryManager::new(self.storage.clone()).backfill_missing_embeddings(20) {
            Ok(_) => {}
            Err(e) => {
                eprintln!("[Scheduler][WARN] 记忆向量补全失败: {}", e);
            }
        }

        // 4. 若有挂起或未完成的断点扫描任务，自动推进恢复执行
        let mut scan_job_resumed = false;
        if let Ok(Some(active_job)) = self.storage.get_active_scan_job() {
            if active_job.status == "paused" || active_job.status == "pending" {
                let sm = ScanStateMachine::new(self.storage.clone())?;
                // 每次后台推进 200 个条目，平滑消耗资源防高负载
                if let Err(e) = sm.run_or_resume(&active_job.id, Some(200)) {
                    eprintln!("[Scheduler][WARN] 恢复扫描任务 {} 失败: {}", active_job.id, e);
                }
                scan_job_resumed = true;
            }
        }

        // 5. 过期协作锁自动回收 (Coordination GC)
        let coord = crate::coordination::CoordinationEngine::new(self.storage.provider().clone());
        let expired_locks_cleaned = coord.gc_expired_locks().unwrap_or(0);

        // 5.5 过期 TTL 状态分支回收（仅在文件库 data_dir 解析成功且分支目录存在时执行，避免 `:memory:` 测试触碰宿主目录）
        let expired_branches_cleaned =
            match crate::body::capsule_lease::resolve_storage_data_dir(&self.storage) {
                Some(data_dir) => {
                    let branch_dir = crate::storage::state_branch::default_branch_dir(&data_dir);
                    if branch_dir.exists() {
                        match crate::storage::state_branch::StateBranchManager::gc_expired_branches(
                            &branch_dir,
                            chrono::Utc::now().timestamp(),
                        ) {
                            Ok(deleted) => deleted.len(),
                            Err(err) => {
                                eprintln!(
                                    "[Scheduler][WARN] 回收过期状态分支 {:?} 失败: {}",
                                    branch_dir, err
                                );
                                0
                            }
                        }
                    } else {
                        0
                    }
                }
                None => 0,
            };

        // 6. 自动刷新宿主机 MCP 与 SKILL 生态目录 (Phase 16)
        let mcp_scanner = crate::ecosystem::McpConfigScanner::new(self.storage.clone());
        if let Err(e) = mcp_scanner.scan_default_clients() {
            eprintln!("[Scheduler][WARN] MCP 生态目录扫描失败: {}", e);
        }
        let skill_scanner = crate::ecosystem::SkillCatalogScanner::new(self.storage.clone());
        if let Err(e) = skill_scanner.scan_default_roots() {
            eprintln!("[Scheduler][WARN] SKILL 生态目录扫描失败: {}", e);
        }

        // 7. 全生命周期信息新鲜度与现实对账 (规约 #21：清理漂移/失踪资产、幽灵端口节点与重复摘要记忆)
        match crate::feedback::probes::FreshnessReconciler::reconcile(&self.storage) {
            Ok(rep) => {
                if rep.missing_assets_marked > 0
                    || rep.drifted_assets_refreshed > 0
                    || rep.ghost_fact_nodes_pruned > 0
                    || rep.duplicate_memories_archived > 0
                {
                    println!(
                        "[Scheduler][Reconcile] 对账完成: checked={}, missing={}, drifted={}, ghost_pruned={}, dup_mem_archived={}, elapsed={}μs",
                        rep.checked_assets,
                        rep.missing_assets_marked,
                        rep.drifted_assets_refreshed,
                        rep.ghost_fact_nodes_pruned,
                        rep.duplicate_memories_archived,
                        rep.elapsed_us
                    );
                }
            }
            Err(e) => {
                eprintln!("[Scheduler][Reconcile][WARN] 新鲜度对账失败: {}", e);
            }
        }

        // 7.5 抗熵增 6 维健康审计（默认严格只读；仅在 AGENT_BODY_AUTO_REPAIR_ANTI_ENTROPY=1/true/yes 且 score<95 & defects>0 时执行零破坏自愈，绝不自动删除磁盘文件）
        let auto_repair_env = std::env::var("AGENT_BODY_AUTO_REPAIR_ANTI_ENTROPY").ok();
        let auto_repair_enabled = should_auto_repair_anti_entropy(auto_repair_env.as_deref());
        let (anti_entropy_health_score, anti_entropy_repairs_applied) =
            match crate::feedback::anti_entropy::AntiEntropyEngine::audit(&self.storage) {
                Ok(ae) => {
                    if ae.health_score < 80.0 {
                        eprintln!(
                            "[Scheduler][AntiEntropy][WARN] 健康分偏低: {:.1}/100 [{}] (缺陷={})",
                            ae.health_score, ae.status, ae.total_defects
                        );
                    }
                    maybe_auto_repair_anti_entropy(&self.storage, &ae, auto_repair_enabled)
                }
                Err(e) => {
                    eprintln!("[Scheduler][AntiEntropy][WARN] 抗熵增只读审计失败: {}", e);
                    (100.0, 0)
                }
            };

        // 读取一次配置供 Step 7.8 与 Step 8+ 复用
        let cfg = crate::config::Config::load_effective_or_default();

        // 7.8 产品自我进化可观测性周期快照与日常失败样本静默收割（零额外 LLM Token；跳过 `:memory:` 测试库）
        if crate::body::capsule_lease::resolve_storage_data_dir(&self.storage).is_some() {
            match cfg.effective_evolution_mode() {
                crate::config::EvolutionCollectionMode::Off => {}
                crate::config::EvolutionCollectionMode::Standard
                | crate::config::EvolutionCollectionMode::Deep => {
                    let min_snap_secs =
                        cfg.evolution.snapshot_interval_secs.min(i64::MAX as u64) as i64;
                    if let Err(e) =
                        crate::feedback::product_evolution::ProductEvolutionEngine::save_snapshot_if_stale(
                            &self.storage,
                            min_snap_secs,
                        )
                    {
                        eprintln!("[Scheduler][EvolutionObs][WARN] 周期快照写入失败: {}", e);
                    }
                    if let Err(e) =
                        crate::feedback::evolution_collector::EvolutionCollector::maybe_harvest_daily(
                            &self.storage,
                            &cfg,
                        )
                    {
                        eprintln!(
                            "[Scheduler][EvolutionCollect][WARN] 日常失败样本静默收割失败: {}",
                            e
                        );
                    }
                }
            }
        }

        // 8. 后台异步增量精炼待标注资产元数据 (Phase 23 Ollama 小模型)
        let mut enrichment_elapsed_us: i64 = 0;
        let assets_enriched = if cfg.annotation.enabled && cfg.annotation.auto_enrich_batch_size > 0 {
            let t_enrich = std::time::Instant::now();
            let batch_size = cfg
                .annotation
                .auto_enrich_batch_size
                .min(MAX_DAEMON_SYNC_ENRICH_BATCH);
            let annotator = crate::scanner::OllamaAnnotator::new(self.storage.clone(), cfg.annotation.clone());
            let enriched = annotator
                .enrich_pending_assets(batch_size, None)
                .map(|r| r.enriched_count)
                .unwrap_or(0);
            if let Err(e) = annotator.embed_pending_assets(batch_size * 2, None) {
                eprintln!("[Scheduler][WARN] 资产向量补全失败: {}", e);
            }
            enrichment_elapsed_us = t_enrich.elapsed().as_micros() as i64;
            enriched
        } else {
            0
        };

        // 8.5 L1_AUTONOMIC 空闲窗口期记忆睡眠整理 (Phase 77 M2)
        let sleep_events_compacted =
            crate::memory::SleepCompactionOrchestrator::maybe_run_idle_cycle(&self.storage, &cfg)
                .map(|r| r.events_compacted)
                .unwrap_or(0);

        // 8.55 记忆品质只读诊断巡检（dry-run，绝不自动破坏性淘汰）
        if let Ok(gov_preview) = crate::memory::govern_memories(
            &self.storage,
            &crate::memory::MemoryGovernOptions {
                apply: false,
                ..Default::default()
            },
        ) {
            if gov_preview.evicted_count > 0 || gov_preview.archived_count > 0 {
                eprintln!(
                    "[Scheduler][MemoryQuality] 只读巡检: 待衰减={} 待归档={} 待淘汰={} 受保护={} (运行 `agent-body memory govern --apply` 可执行治理)",
                    gov_preview.decayed_count,
                    gov_preview.archived_count,
                    gov_preview.evicted_count,
                    gov_preview.protected_count,
                );
            }
        }

        // 8.6 内核事件流无损归档（.jsonl.gz + .sha256 + manifest）与安全裁剪 (R6-3 M2)
        let events_archived_pruned =
            match crate::storage::archive_and_prune_events(self.storage.provider().as_ref(), &cfg) {
                Ok(r) => r.events_pruned,
                Err(e) => {
                    eprintln!("[Scheduler][WARN] 事件无损归档裁剪失败: {}", e);
                    0
                }
            };

        // 8.65 轻量级超期幽灵资产墓碑与归档记忆向量回收（保留 24h 内墓碑，不触发 VACUUM）
        if let Some(sq) = self.storage.sqlite_provider() {
            if let Err(e) = sq.purge_stale_metadata(24) {
                eprintln!("[Scheduler][WARN] 周期清理超期幽灵资产墓碑失败: {}", e);
            }
        }

        // 8.7 规范审计降级 outbox 自动回放清空 (R7-1 M1 闭环)
        let outbox_path = crate::storage::canonical::default_audit_outbox_path();
        let audit_outbox_flushed = match crate::storage::canonical::flush_audit_outbox(
            self.storage.provider().as_ref(),
            &outbox_path,
        ) {
            Ok(count) => count,
            Err(e) => {
                eprintln!("[Scheduler][WARN] 审计 outbox 回放失败: {}", e);
                0
            }
        };

        // 8.8 会话临时资源账本只读巡检（仅告警记录，绝不擅自破坏性删除）
        let stale_ledgers = crate::session::ephemeral_ledger::scan_stale_ledgers(
            &crate::session::ephemeral_ledger::default_ledger_dir(),
            24,
        );
        let stale_session_ledgers = stale_ledgers.len();
        if stale_session_ledgers > 0 {
            let total_live: usize = stale_ledgers.iter().map(|s| s.live_residue_count).sum();
            eprintln!(
                "[Scheduler][Residue][WARN] 发现 {} 个超期未清理会话资源账本（实测存活残留 {} 条，只读巡检未自动删除）",
                stale_session_ledgers, total_live
            );
        }

        // 9. 五维本体稳态体检与 L1 自主自愈反射 (Phase 44)
        let mut vitals = crate::body::HomeostasisVitalsEngine::assess(&self.storage);
        let mut homeostasis_healed = false;
        if vitals.overall_score < 70.0 {
            if let Ok(heal) = crate::body::HomeostasisVitalsEngine::run_l1_autonomic_heal(&self.storage) {
                vitals.overall_score = heal.after_score;
                homeostasis_healed = true;
            }
        }

        // 9.5 周期审计进化（带 60 分钟节流保护、跳过 `:memory:`、同轮 homeostasis_healed 去重；0 额外 LLM Token）
        let mut audit_evolution_ran = false;
        let mut audit_evolution_hotspots = 0usize;
        let mut canonical_projection_checked = false;
        let mut canonical_projection_drifts = 0usize;
        if !homeostasis_healed
            && crate::body::capsule_lease::resolve_storage_data_dir(&self.storage).is_some()
            && should_run_periodic_audit_evolution(&self.storage, 60)
        {
            match crate::audit::AuditEvolutionAnalyzer::run_evolution_cycle(
                &self.storage,
                None,
                false,
                3,
            ) {
                Ok(evo) => {
                    audit_evolution_ran = true;
                    audit_evolution_hotspots = evo.friction_hotspots.len();
                    if !evo.downgraded_targets.is_empty() || !evo.friction_hotspots.is_empty() {
                        println!(
                            "[Scheduler][AuditEvolution] 周期审计进化完成: evaluated={}, downgraded={}, rehabilitated={}, hotspots={}",
                            evo.evaluated_events,
                            evo.downgraded_targets.len(),
                            evo.rehabilitated_targets.len(),
                            audit_evolution_hotspots
                        );
                    }
                }
                Err(e) => {
                    eprintln!("[Scheduler][AuditEvolution][WARN] 周期审计进化失败: {}", e);
                }
            }
            let (checked, drifts) = check_canonical_projection_drift(&self.storage, 5_000);
            canonical_projection_checked = checked;
            canonical_projection_drifts = drifts;
        }

        // 10. 周期性性能快照采样 (>=60 分钟或尚无历史快照时自动留档；若尚无基线则自动设为黄金基线)
        let mut perf_snapshot_captured = false;
        let (snap_metas, baseline_meta) =
            crate::body::BodyPerfEngine::list_snapshots_meta(self.storage.provider().as_ref());
        let snapshot_due = if let Some(newest) = snap_metas.first() {
            chrono::DateTime::parse_from_rfc3339(&newest.captured_at)
                .map(|dt| {
                    chrono::Utc::now()
                        .signed_duration_since(dt.with_timezone(&chrono::Utc))
                        .num_minutes()
                        >= 60
                })
                .unwrap_or(true)
        } else {
            true
        };
        if snapshot_due {
            let set_baseline = baseline_meta.is_none();
            if let Err(e) = crate::body::BodyPerfEngine::capture_snapshot(
                &self.storage,
                Some("daemon-auto"),
                set_baseline,
            ) {
                eprintln!("[Scheduler][Perf][WARN] 周期抓取性能快照失败: {}", e);
            } else {
                perf_snapshot_captured = true;
            }
        }

        let total_elapsed_us = t0.elapsed().as_micros() as i64;
        let core_elapsed_ms =
            (total_elapsed_us.saturating_sub(enrichment_elapsed_us).max(0) / 1000) as u64;
        let enrichment_elapsed_ms = (enrichment_elapsed_us.max(0) / 1000) as u64;

        let report = SchedulerCycleReport {
            synced_processes,
            graph_nodes_updated: graph_nodes,
            graph_edges_updated: graph_edges,
            memory_conflicts_found: memory_conflicts,
            scan_job_resumed,
            expired_locks_cleaned,
            expired_branches_cleaned,
            assets_enriched,
            homeostasis_score: vitals.overall_score,
            homeostasis_healed,
            perf_snapshot_captured,
            sleep_events_compacted,
            expired_memories_archived,
            events_archived_pruned,
            audit_outbox_flushed,
            stale_session_ledgers,
            anti_entropy_health_score,
            anti_entropy_repairs_applied,
            core_elapsed_ms,
            enrichment_elapsed_ms,
            audit_evolution_ran,
            audit_evolution_hotspots,
            canonical_projection_checked,
            canonical_projection_drifts,
        };

        crate::audit::AuditLogger::record_best_effort(
            &self.storage,
            crate::audit::AuditEventInput::out_of_agent(
                "daemon_scheduler",
                "daemon",
                "daemon_cycle",
                "run_inspection_cycle",
            )
            .with_target("host", "agent-body-daemon")
            .with_outcome("success")
            .with_elapsed_us(total_elapsed_us)
            .with_delta(serde_json::to_value(&report).unwrap_or_default()),
        );

        // 巡检结束后主动归还 glibc 空闲堆页，保障常驻守护进程 RSS 稳定 < 90MB（规约 #9）
        let _trimmed = crate::platform::trim_glibc_heap();

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_background_scheduler_cycle() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let scheduler = BackgroundScheduler::with_vqueue(
            storage,
            Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
            QuotaScope::new("test-host", "test-repo", "test_background_scheduler_cycle"),
        );

        let report = scheduler.run_inspection_cycle().expect("run_cycle");
        // 验证巡检报告结构与指标
        assert!(report.graph_nodes_updated > 0 || report.synced_processes > 0);
        assert!(report.audit_outbox_flushed < usize::MAX);
    }

    #[test]
    fn test_scheduler_flushes_audit_outbox_integration() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::tempdir().expect("tempdir");
        let outbox_path = tmp.path().join("audit-outbox.jsonl");
        let trace_id = "trace-sched-outbox-1";
        let action = agent_body_sdk::ActionEnvelope::new(trace_id, "daemon:test:outbox");
        let intent_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::out_of_agent("daemon", "scheduler", "audit", "outbox_test")
                .with_trace(trace_id)
                .with_target("file", outbox_path.display().to_string())
                .with_outcome("intent")
                .with_action(action.clone()),
        );
        crate::storage::canonical::record_audit_intent(
            storage.provider().as_ref(),
            &intent_rec,
            &action,
        )
        .expect("record intent");
        let comp_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::out_of_agent("daemon", "scheduler", "audit", "outbox_test")
                .with_trace(trace_id)
                .with_target("file", outbox_path.display().to_string())
                .with_outcome("success")
                .with_action(action.clone()),
        );
        let entry = crate::storage::canonical::AuditOutboxEntry {
            record: comp_rec,
            action,
            failed_at: chrono::Utc::now().to_rfc3339(),
            last_error: "simulated spill".to_string(),
        };
        std::fs::write(
            &outbox_path,
            format!("{}\n", serde_json::to_string(&entry).expect("json")),
        )
        .expect("write outbox");

        let scheduler = BackgroundScheduler::new(storage.clone());
        let flushed = crate::storage::canonical::flush_audit_outbox(
            scheduler.storage.provider().as_ref(),
            &outbox_path,
        )
        .expect("flush outbox");
        assert_eq!(flushed, 1);
        assert!(!outbox_path.exists());
        assert_eq!(
            crate::storage::canonical::pending_audit_intents(
                scheduler.storage.provider().as_ref(),
                10,
            )
            .expect("pending after")
            .len(),
            0
        );
    }

    #[test]
    fn test_scheduler_vqueue_offline_saturation_never_blocks_online_track() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let vqueue = Arc::new(VirtualQueueScheduler::with_defaults(2, 1));
        let scope = QuotaScope::new("test-host", "test-repo", "daemon");
        let _held_offline = vqueue
            .try_acquire(&scope, TrafficTrack::OfflineConsolidation)
            .expect("acquire offline slot");

        let scheduler = BackgroundScheduler::with_vqueue(storage, Arc::clone(&vqueue), scope.clone());
        let err = scheduler
            .run_inspection_cycle()
            .expect_err("offline saturation should reject concurrent inspection");
        assert!(err.to_string().contains("离线双轨配额"));

        let online_1 = vqueue.try_acquire(&scope, TrafficTrack::OnlineInteractive);
        let online_2 = vqueue.try_acquire(&scope, TrafficTrack::OnlineInteractive);
        assert!(online_1.is_ok(), "离线轨道打满不得阻塞在线轨道请求 1");
        assert!(online_2.is_ok(), "离线轨道打满不得阻塞在线轨道请求 2");
    }

    #[test]
    fn test_scheduler_cleans_expired_state_branches_in_storage_data_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("body.db");
        let storage = Storage::open(&db_path).expect("open file storage");
        let branch_dir = crate::storage::state_branch::default_branch_dir(tmp.path());
        let past_epoch = chrono::Utc::now().timestamp() - 10;
        let meta = crate::storage::state_branch::StateBranchManager::create_branch(
            &db_path,
            &branch_dir,
            "expired-test",
            1,
            past_epoch,
        )
        .expect("create expired branch");
        assert!(meta.branch_db.exists());

        let scheduler = BackgroundScheduler::with_vqueue(
            storage,
            Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
            QuotaScope::new(
                "test-host",
                "test-repo",
                "test_scheduler_cleans_expired_state_branches_in_storage_data_dir",
            ),
        );
        let report = scheduler.run_inspection_cycle().expect("run cycle");
        assert!(
            report.expired_branches_cleaned >= 1,
            "expected expired branch cleanup >= 1, got {}",
            report.expired_branches_cleaned
        );
        assert!(
            !meta.branch_db.exists(),
            "expired branch db should be deleted by scheduler GC"
        );
    }

    #[test]
    fn test_scheduler_cycle_report_timing_and_serde_defaults() {
        assert_eq!(MAX_DAEMON_SYNC_ENRICH_BATCH, 2);

        let legacy_json = serde_json::json!({
            "synced_processes": 1,
            "graph_nodes_updated": 2,
            "graph_edges_updated": 3,
            "memory_conflicts_found": 0,
            "scan_job_resumed": false,
            "expired_locks_cleaned": 0,
            "assets_enriched": 0
        });
        let decoded: SchedulerCycleReport =
            serde_json::from_value(legacy_json).expect("deserialize legacy report");
        assert_eq!(decoded.core_elapsed_ms, 0);
        assert_eq!(decoded.enrichment_elapsed_ms, 0);

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let scheduler = BackgroundScheduler::with_vqueue(
            storage,
            Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
            QuotaScope::new(
                "test-host",
                "test-repo",
                "test_scheduler_cycle_report_timing_and_serde_defaults",
            ),
        );
        let report = scheduler.run_inspection_cycle().expect("run cycle");
        let val = serde_json::to_value(&report).expect("serialize report");
        assert_eq!(
            val.get("core_elapsed_ms").and_then(|v| v.as_u64()),
            Some(report.core_elapsed_ms)
        );
        assert_eq!(
            val.get("enrichment_elapsed_ms").and_then(|v| v.as_u64()),
            Some(report.enrichment_elapsed_ms)
        );
        assert_eq!(decoded.anti_entropy_repairs_applied, 0);
        assert!(!decoded.audit_evolution_ran);
        assert_eq!(decoded.audit_evolution_hotspots, 0);
    }

    #[test]
    fn test_scheduler_periodic_audit_evolution_throttling() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("body.db");
        let storage = Storage::open(&db_path).expect("open file storage");
        let scheduler = BackgroundScheduler::with_vqueue(
            storage.clone(),
            Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
            QuotaScope::new(
                "test-host",
                "test-repo",
                "test_scheduler_periodic_audit_evolution_throttling",
            ),
        );

        let first = scheduler.run_inspection_cycle().expect("first run cycle");
        assert!(
            !first.homeostasis_healed,
            "fresh file db should not trigger homeostasis heal before periodic audit evolution"
        );
        assert!(
            first.audit_evolution_ran,
            "first inspection cycle on file db should run periodic audit evolution"
        );

        let second = scheduler.run_inspection_cycle().expect("second run cycle");
        assert!(
            !second.audit_evolution_ran,
            "immediate second inspection cycle should be throttled by 60m window"
        );

        let evo_events = storage
            .query_audit_events(&crate::storage::models::AuditQueryFilter {
                category: Some("audit_evolution".to_string()),
                limit: 10,
                ..Default::default()
            })
            .expect("query audit_evolution events");
        assert_eq!(
            evo_events.len(),
            1,
            "throttled cycle must not append duplicate audit_evolution records"
        );
    }

    #[test]
    fn test_should_auto_repair_anti_entropy_parsing() {
        assert!(!should_auto_repair_anti_entropy(None));
        assert!(!should_auto_repair_anti_entropy(Some("")));
        assert!(!should_auto_repair_anti_entropy(Some("0")));
        assert!(!should_auto_repair_anti_entropy(Some("false")));
        assert!(!should_auto_repair_anti_entropy(Some("no")));
        assert!(!should_auto_repair_anti_entropy(Some("maybe")));

        assert!(should_auto_repair_anti_entropy(Some("1")));
        assert!(should_auto_repair_anti_entropy(Some("true")));
        assert!(should_auto_repair_anti_entropy(Some("TRUE")));
        assert!(should_auto_repair_anti_entropy(Some(" Yes ")));
    }

    #[test]
    fn test_scheduler_anti_entropy_default_readonly_and_opt_in_zero_destruction() {
        use crate::storage::models::AssetSegmentRecord;

        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("body.db");
        let storage = Storage::open(&db_path).expect("open file storage");

        let real_file = dir.path().join("keep_me.md");
        std::fs::write(&real_file, "# Keep this file on disk\n").expect("write real_file");

        // 注入 2 条孤儿 asset_segments，使健康分 <= 94.0 且 total_defects >= 2
        for idx in 1..=2 {
            let orphan_path = dir
                .path()
                .join(format!("orphan_{}.md", idx))
                .to_string_lossy()
                .to_string();
            storage
                .replace_asset_segments(
                    &orphan_path,
                    &[AssetSegmentRecord {
                        id: format!("seg-orphan-{}", idx),
                        asset_path: orphan_path.clone(),
                        segment_index: 0,
                        segment_kind: "paragraph".into(),
                        locator: "L1-L1".into(),
                        title: Some("orphan".into()),
                        content_text: "orphan segment".into(),
                        semantic_summary: "orphan".into(),
                        entities_json: "[]".into(),
                        modality: "text".into(),
                        extraction_tier: "L1".into(),
                        content_sha256: format!("sha-{}", idx),
                        embedding: Vec::new(),
                        updated_at: None,
                    }],
                )
                .expect("seed orphan segment");
        }

        let ae_before = crate::feedback::anti_entropy::AntiEntropyEngine::audit(&storage)
            .expect("audit before");
        assert!(ae_before.total_defects >= 2);
        assert!(ae_before.health_score < 95.0);

        // 默认关闭：严格只读，0 写入
        let (score_ro, applied_ro) = maybe_auto_repair_anti_entropy(&storage, &ae_before, false);
        assert_eq!(applied_ro, 0);
        assert_eq!(score_ro, ae_before.health_score);
        let orphan_1 = dir.path().join("orphan_1.md").to_string_lossy().to_string();
        assert_eq!(
            storage
                .list_asset_segments(&orphan_1, 10)
                .expect("list orphan 1")
                .len(),
            1,
            "默认只读模式下不得清理孤儿切片"
        );

        // opt-in 开启：零破坏修复清理孤儿切片，绝不删除磁盘文件
        let (score_after, applied_after) =
            maybe_auto_repair_anti_entropy(&storage, &ae_before, true);
        assert!(applied_after >= 2, "expected >= 2 repairs, got {}", applied_after);
        assert!(score_after > ae_before.health_score);
        assert!(
            real_file.exists(),
            "opt-in 零破坏自愈绝不能删除磁盘文件"
        );
        assert!(
            storage
                .list_asset_segments(&orphan_1, 10)
                .expect("list orphan 1 after")
                .is_empty(),
            "孤儿切片应被清理"
        );
    }

    #[test]
    fn test_canonical_projection_drift_helper_in_sync_and_drifted() {
        use crate::audit::{AuditEventInput, AuditLogger};
        use crate::storage::models::AuditEventRecord;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let input = AuditEventInput::in_agent("cli", "asset_op", "scan_sync")
            .with_session("sess-sched-canon")
            .with_target("file", "/tmp/sched-canon.rs")
            .with_outcome("success");
        AuditLogger::record(&storage, input)
            .expect("record audit")
            .expect("emitted");

        assert_eq!(check_canonical_projection_drift(&storage, 5_000), (true, 0));

        let extra = AuditEventRecord {
            event_id: "aud-sched-drift-1".to_string(),
            trace_id: "trace-sched-drift-1".to_string(),
            session_id: "sess-sched-canon".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "cli_user".to_string(),
            actor_id: "tester".to_string(),
            source_channel: "cli".to_string(),
            category: "asset_op".to_string(),
            action: "scan".to_string(),
            target_type: "file".to_string(),
            target_id: "/tmp/sched-drift.rs".to_string(),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 10,
            evidence_sha256: "0".repeat(64),
            created_at: "2026-12-27T09:00:00+00:00".to_string(),
        };
        storage
            .insert_audit_event(&extra)
            .expect("insert projection only");

        let (checked, drifts) = check_canonical_projection_drift(&storage, 5_000);
        assert!(checked);
        assert!(drifts >= 1);
    }

    #[test]
    fn test_scheduler_report_serde_compat_without_canonical_fields() {
        let legacy_json = serde_json::json!({
            "synced_processes": 1,
            "graph_nodes_updated": 2,
            "graph_edges_updated": 3,
            "memory_conflicts_found": 0,
            "scan_job_resumed": false,
            "expired_locks_cleaned": 0,
            "assets_enriched": 0
        });
        let decoded: SchedulerCycleReport =
            serde_json::from_value(legacy_json).expect("deserialize legacy report");
        assert!(!decoded.canonical_projection_checked);
        assert_eq!(decoded.canonical_projection_drifts, 0);
    }
}
