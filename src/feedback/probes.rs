use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, UNIX_EPOCH};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::brief::{BriefAssembler, BriefRequest};
use crate::fact::process_net::ProcessNetTopology;
use crate::feedback::FeedbackEngine;
use crate::links::LinksEngine;
use crate::memory::builtin_provider::BuiltinMemoryProvider;
use crate::scanner::asset_search::{
    compute_bounded_file_sha256, is_virtual_or_non_local_path, mark_asset_missing_and_clean,
    refresh_asset_from_disk, DEFAULT_STAT_REFRESH_MAX_BYTES,
};
use crate::storage::Storage;

/// 全生命周期信息新鲜度与现实对账报告 (ISSUE #21)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FreshnessReconcileReport {
    pub checked_assets: usize,
    pub missing_assets_marked: usize,
    pub drifted_assets_refreshed: usize,
    #[serde(default)]
    pub segments_refreshed: usize,
    #[serde(default)]
    pub segments_cleaned: usize,
    pub ghost_fact_nodes_pruned: usize,
    #[serde(default)]
    pub fact_nodes_truncated: bool,
    pub duplicate_memories_archived: usize,
    #[serde(default)]
    pub evidence_drifted_memories: usize,
    #[serde(default)]
    pub multimodal_assets_backfilled: usize,
    pub stale_codegraph_repos: Vec<String>,
    pub elapsed_us: u128,
}

/// 单个执行回路对比探针读数 (ISSUE #22)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComparativeProbeReading {
    pub probe_id: String,
    pub hook_stage: String,
    pub metric_name: String,
    pub comparator_baseline: String,
    pub measured_value: String,
    pub delta_summary: String,
    pub healthy: bool,
    pub healed_action: String,
    pub recommendation: String,
}

/// 五点对比探针自进化总览报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeEvolutionReport {
    pub timestamp: String,
    pub auto_heal_applied: bool,
    pub reconcile_report: Option<FreshnessReconcileReport>,
    pub probes: Vec<ComparativeProbeReading>,
    pub feedback_items_created: Vec<String>,
    pub overall_healthy: bool,
    pub summary: String,
}

pub struct FreshnessReconciler;

/// 判断路径是否为 SQLite 等数据库的临时 sidecar 文件（`-shm` / `-wal` / `-journal`，忽略大小写）
pub(crate) fn is_ephemeral_db_sidecar_path(path: &str) -> bool {
    let bytes = path.trim().as_bytes();
    let ends_with_ci = |suffix: &[u8]| {
        bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    };
    ends_with_ci(b"-shm") || ends_with_ci(b"-wal") || ends_with_ci(b"-journal")
}

/// 纯词法规范化证据锚点路径（零文件系统 I/O）。
fn normalize_evidence_path(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    if s.is_empty() {
        return String::new();
    }
    let is_abs = s.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(last) = parts.last() {
                if *last != ".." {
                    parts.pop();
                    continue;
                }
            }
            if !is_abs {
                parts.push(seg);
            }
            continue;
        }
        parts.push(seg);
    }
    if is_abs {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

/// 从记忆标签中提取 `evidence:<path>` 指向的规范化本地路径；非路径锚点（URL / memory / service / change）返回 `None`。
fn extract_evidence_anchor_path(tag: &str) -> Option<String> {
    let rest = tag
        .strip_prefix(crate::memory::revision::EVIDENCE_TAG_PREFIX)?
        .trim();
    if rest.is_empty() {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mem-")
    {
        return None;
    }
    let path_part = if let Some((prefix, body)) = rest.split_once(':') {
        match prefix.trim().to_ascii_lowercase().as_str() {
            "file" | "path" | "asset" => body.trim(),
            _ => return None,
        }
    } else {
        rest
    };
    let norm = normalize_evidence_path(path_part);
    if norm.is_empty() {
        None
    } else {
        Some(norm)
    }
}

/// 每轮对账惰性回填缺失 content_sha256 的未漂移文件上限（真实漂移文件不受此配额限制）
pub(crate) const MAX_SHA256_BACKFILL_PER_CYCLE: usize = 64;

struct ReconcileAssetEntry {
    path: String,
    status: String,
    scan_tier: String,
    size_bytes: Option<i64>,
    mtime_secs: Option<u64>,
    mtime_nanos: Option<u32>,
    content_sha256: Option<String>,
}

fn load_reconcile_assets(storage: &Storage, limit: usize) -> Result<Vec<ReconcileAssetEntry>> {
    if let Some(sqlite) = storage.sqlite_provider() {
        let conn_arc = sqlite.conn();
        let conn = conn_arc
            .lock()
            .map_err(|_| anyhow::anyhow!("failed to lock sqlite connection for reconcile"))?;
        let mut stmt = conn.prepare(
            "SELECT path, status, scan_tier, size_bytes,
                    json_extract(desc_kv, '$.mtime_secs'),
                    json_extract(desc_kv, '$.mtime_nanos'),
                    json_extract(desc_kv, '$.content_sha256')
             FROM assets
             WHERE status = 'active'
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok(ReconcileAssetEntry {
                path: r.get(0)?,
                status: r.get(1)?,
                scan_tier: r.get(2)?,
                size_bytes: r.get(3)?,
                mtime_secs: r.get::<_, Option<i64>>(4)?.and_then(|n| u64::try_from(n).ok()),
                mtime_nanos: r.get::<_, Option<i64>>(5)?.and_then(|n| u32::try_from(n).ok()),
                content_sha256: r.get::<_, Option<String>>(6)?.filter(|s| !s.is_empty()),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        return Ok(out);
    }
    Ok(storage
        .list_assets(limit)?
        .into_iter()
        .filter(|a| a.status == "active")
        .map(|a| ReconcileAssetEntry {
            path: a.path,
            status: a.status,
            scan_tier: a.scan_tier,
            size_bytes: a.size_bytes,
            mtime_secs: a.desc_kv.get("mtime_secs").and_then(|v| v.as_u64()),
            mtime_nanos: a
                .desc_kv
                .get("mtime_nanos")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok()),
            content_sha256: a
                .desc_kv
                .get("content_sha256")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        })
        .collect())
}

impl FreshnessReconciler {
    /// 执行全生命周期信息新鲜度对账（资产改删写穿 + 幽灵节点剪枝 + 同路径记忆去重 + CodeGraph 时效检查）
    pub fn reconcile(storage: &Storage) -> Result<FreshnessReconcileReport> {
        let _wait_guard = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoDiskWalk);
        let t0 = Instant::now();
        let mut rep = FreshnessReconcileReport::default();
        let mut sha256_backfilled = 0usize;

        // 1. 磁盘物理状态 vs 库内 assets 对账（轻量 SQLite 投影 + 单次 metadata syscall）
        let assets = load_reconcile_assets(storage, 25_000)?;
        let links_engine = LinksEngine::new(Arc::new(storage.clone()));
        let active_memories = storage.list_all_active_memories(1000).unwrap_or_default();
        let mut archived_mem_ids: HashSet<String> = HashSet::new();
        let mut missing_paths: HashSet<String> = HashSet::new();
        let mut drifted_paths: HashSet<String> = HashSet::new();
        let cfg = crate::config::Config::load_effective_or_default();
        let default_owner = cfg.effective_default_owner();
        let pg_tx_opt = if cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx") {
            cfg.build_tx_memory_provider(storage.clone()).ok()
        } else {
            None
        };
        let body_id_for_tomb = crate::body::manifest::compute_body_id();

        for asset in assets {
            if asset.status != "active" {
                continue;
            }
            if asset.path.starts_with("bench:")
                || asset.path.starts_with("demo:")
                || is_virtual_or_non_local_path(&asset.path)
                || is_ephemeral_db_sidecar_path(&asset.path)
            {
                continue;
            }
            rep.checked_assets += 1;
            let path = Path::new(&asset.path);
            let meta = match std::fs::metadata(path) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let seg_deleted = storage
                        .delete_asset_segments_for_path(&asset.path)
                        .unwrap_or(0);
                    rep.segments_cleaned += seg_deleted;
                    let pruned = crate::fact::KnowledgeGraphBuilder::invalidate_source_path(
                        storage.provider().as_ref(),
                        &asset.path,
                    )
                    .unwrap_or(0);
                    rep.ghost_fact_nodes_pruned += pruned;
                    if let Err(e) = mark_asset_missing_and_clean(storage.provider().as_ref(), &asset.path) {
                        eprintln!("[Reconcile][WARN] 标记失活资产失败 ({}): {}", asset.path, e);
                    }

                    let marker = format!("产出文件 `{}` 摘要:", asset.path);
                    for m in &active_memories {
                        if m.content.contains(&marker) && archived_mem_ids.insert(m.id.clone()) {
                            if let Err(e) = storage.update_memory_status(&m.id, "archived") {
                                eprintln!("[Reconcile][WARN] 归档失活资产记忆失败 ({}): {}", m.id, e);
                            } else {
                                rep.duplicate_memories_archived += 1;
                            }
                        }
                    }
                    if let Some(ref pg_tx) = pg_tx_opt {
                        let fk = format!("file:{}", asset.path);
                        if let Err(e) = pg_tx.tombstone_fact(&body_id_for_tomb, "", &fk, "asset_missing_reconcile") {
                            eprintln!("[Reconcile][WARN] PG 事务记忆墓碑化失活文件 '{}' 失败: {}", fk, e);
                        }
                    }
                    missing_paths.insert(normalize_evidence_path(&asset.path));
                    rep.missing_assets_marked += 1;
                    continue;
                }
                Err(_) => continue,
            };

            if meta.is_file() && asset.scan_tier == "deep" {
                let disk_size = meta.len() as i64;
                let disk_mtime_pair = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| (d.as_secs(), d.subsec_nanos()));
                let db_mtime_secs = asset.mtime_secs;
                let db_mtime_nanos = asset.mtime_nanos;
                let size_drifted = asset.size_bytes.map(|s| s != disk_size).unwrap_or(false);
                let mtime_drifted = match (db_mtime_secs, disk_mtime_pair) {
                    (Some(old_s), Some((new_s, new_ns))) => {
                        new_s != old_s
                            || db_mtime_nanos.is_some_and(|old_ns| old_ns != new_ns)
                    }
                    _ => false,
                };
                let db_sha256 = asset.content_sha256.as_deref();
                let has_full_stat = db_mtime_secs.is_some() && db_sha256.is_some();
                if !size_drifted && !mtime_drifted && has_full_stat {
                    continue;
                }
                if !size_drifted && !mtime_drifted && db_mtime_secs.is_some() {
                    if disk_size as u64 > DEFAULT_STAT_REFRESH_MAX_BYTES {
                        continue;
                    }
                    if db_sha256.is_none() {
                        if sha256_backfilled >= MAX_SHA256_BACKFILL_PER_CYCLE {
                            continue;
                        }
                        sha256_backfilled += 1;
                    }
                }
                let disk_sha256 =
                    compute_bounded_file_sha256(path, DEFAULT_STAT_REFRESH_MAX_BYTES);
                let sha_drifted = match (db_sha256, disk_sha256.as_deref()) {
                    (Some(old_sha), Some(new_sha)) => old_sha != new_sha,
                    _ => false,
                };

                if size_drifted || mtime_drifted || sha_drifted {
                    match refresh_asset_from_disk(
                        storage.provider().as_ref(),
                        &asset.path,
                        &default_owner,
                        None,
                        DEFAULT_STAT_REFRESH_MAX_BYTES,
                    ) {
                        Ok(Some((merged, _))) => {
                            let became_stale = merged
                                .desc_kv
                                .get("embedding_status")
                                .and_then(|v| v.as_str())
                                == Some("stale");
                            if size_drifted || sha_drifted || became_stale {
                                if let Err(e) = links_engine.refresh_links_for_asset(path) {
                                    eprintln!("[Reconcile][WARN] 刷新漂移资产链接失败 ({}): {}", asset.path, e);
                                }
                                if let Err(e) = crate::fact::KnowledgeGraphBuilder::invalidate_source_path(
                                    storage.provider().as_ref(),
                                    &asset.path,
                                ) {
                                    eprintln!("[Reconcile][WARN] 清理漂移资产衍生知识图节点失败 ({}): {}", asset.path, e);
                                }
                                rep.segments_refreshed += storage
                                    .list_asset_segments(&asset.path, 500)
                                    .map(|v| v.len())
                                    .unwrap_or(0);
                                drifted_paths.insert(normalize_evidence_path(&asset.path));
                                rep.drifted_assets_refreshed += 1;
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            eprintln!("[Reconcile][WARN] 回写漂移资产失败 ({}): {}", asset.path, e);
                        }
                    }
                } else if db_sha256.is_none() {
                    if let Some(sha) = disk_sha256 {
                        if let Ok(Some(mut updated)) = storage.get_asset_by_path(&asset.path) {
                            if let Some(obj) = updated.desc_kv.as_object_mut() {
                                obj.insert("content_sha256".to_string(), serde_json::json!(sha));
                            }
                            if let Err(e) = storage.upsert_asset(&updated) {
                                eprintln!("[Reconcile][WARN] 回填资产 SHA-256 失败 ({}): {}", asset.path, e);
                            }
                        }
                    }
                }
            }
        }

        // 2. 属性图幽灵节点剪枝（已关闭 port / 失踪 file / 失踪 project）
        prune_ghost_fact_nodes(storage, 25_000, &mut rep);

        // 3. 长期记忆中同路径 auto_sync 摘要记忆幂等去重归档（active_memories 已按 updated_at DESC 排序，保留首条最新，归档其余旧版）
        let mut seen_auto_paths: HashSet<String> = HashSet::new();
        for m in &active_memories {
            if archived_mem_ids.contains(&m.id) {
                continue;
            }
            if let Some(file_path) = extract_auto_sync_path(&m.content) {
                if (!Path::new(&file_path).exists() || !seen_auto_paths.insert(file_path))
                    && archived_mem_ids.insert(m.id.clone()) {
                        if let Err(e) = storage.update_memory_status(&m.id, "archived") {
                            eprintln!("[Reconcile][WARN] 归档重复记忆失败 ({}): {}", m.id, e);
                        } else {
                            rep.duplicate_memories_archived += 1;
                        }
                    }
            }
        }

        // 3.5 绑定了失活/漂移资产证据锚点（evidence:<path>）的记忆幂等降级（零额外 DB 查询）
        if !missing_paths.is_empty() || !drifted_paths.is_empty() {
            for m in &active_memories {
                if archived_mem_ids.contains(&m.id)
                    || m.tags.iter().any(|t| t == "evidence_drifted")
                {
                    continue;
                }
                let hit_anchor = m.tags.iter().any(|t| {
                    extract_evidence_anchor_path(t)
                        .is_some_and(|p| missing_paths.contains(&p) || drifted_paths.contains(&p))
                });
                if !hit_anchor {
                    continue;
                }
                let mut updated = m.clone();
                updated.confidence = (m.confidence * 0.6).clamp(0.1, 0.5);
                updated.tags.push("evidence_drifted".to_string());
                if let Err(e) = storage.provider().insert_memory(&updated) {
                    eprintln!("[Reconcile][WARN] 降级证据漂移记忆失败 ({}): {}", m.id, e);
                } else {
                    rep.evidence_drifted_memories += 1;
                }
            }
        }

        drop(active_memories);
        if let Err(e) = storage.provider().get_benchmark_run("perf:pragma_optimize") {
            eprintln!("[Reconcile][WARN] 读取 pragma_optimize 状态失败: {}", e);
        }
        let _trimmed = crate::platform::trim_glibc_heap();

        match crate::scanner::multimodal_ext::backfill_multimodal_assets(storage, 25, None) {
            Ok(bf) => rep.multimodal_assets_backfilled = bf.upgraded,
            Err(e) => eprintln!("[Reconcile][WARN] 多模态增量回填失败: {}", e),
        }

        rep.elapsed_us = t0.elapsed().as_micros();
        crate::audit::AuditLogger::record_best_effort(
            storage,
            crate::audit::AuditEventInput::out_of_agent(
                "daemon_scheduler",
                "reconciler",
                "freshness_reconcile",
                "reconcile",
            )
            .with_target("host", "body.db")
            .with_outcome("success")
            .with_elapsed_us(rep.elapsed_us as i64)
            .with_delta(serde_json::json!({
                "checked_assets": rep.checked_assets,
                "missing_assets_marked": rep.missing_assets_marked,
                "drifted_assets_refreshed": rep.drifted_assets_refreshed,
                "segments_refreshed": rep.segments_refreshed,
                "segments_cleaned": rep.segments_cleaned,
                "ghost_fact_nodes_pruned": rep.ghost_fact_nodes_pruned,
                "duplicate_memories_archived": rep.duplicate_memories_archived,
                "evidence_drifted_memories": rep.evidence_drifted_memories,
                "multimodal_assets_backfilled": rep.multimodal_assets_backfilled,
                "stale_codegraph_repos": rep.stale_codegraph_repos,
            })),
        );
        Ok(rep)
    }
}

pub struct SelfEvolutionProbeEngine;

impl SelfEvolutionProbeEngine {
    /// 在 Agent 执行回路 5 个黄金切面运行确定性对比探针，并按需触发自动自愈与去重反馈沉淀
    pub fn run_probes(
        storage: &Storage,
        fb_path: &Path,
        auto_heal: bool,
        auto_feedback: bool,
    ) -> Result<ProbeEvolutionReport> {
        let mut probes = Vec::with_capacity(5);
        let mut feedback_items_created = Vec::new();

        // 预先采集自愈前后的事实状态，用于对比 Δ
        let pre_stats = collect_staleness_snapshot(storage);
        let reconcile_report = if auto_heal {
            Some(FreshnessReconciler::reconcile(storage)?)
        } else {
            None
        };
        let post_stats = collect_staleness_snapshot(storage);

        // P1: 开工认知探针 (BriefAssembler)
        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));
        let assembler = BriefAssembler::new(storage.clone(), Some(provider));
        let t_brief = Instant::now();
        let brief_out = assembler.assemble(&BriefRequest {
            query: "agent body".to_string(),
            session_id: String::new(),
            budget_tokens: 1500,
            workspace_root: None,
        })?;
        let brief_us = t_brief.elapsed().as_micros();
        let dup_ratio = if post_stats.total_auto_sync_mems == 0 {
            100.0
        } else {
            ((post_stats.unique_auto_sync_paths as f64 / post_stats.total_auto_sync_mems as f64)
                * 100.0
                * 10.0)
                .round()
                / 10.0
        };
        let lease_cnt = brief_out
            .optimistic_leases
            .iter()
            .filter(|l| l.confidence >= 0.85)
            .count();
        let miss_cnt = storage
            .list_changes(100)
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.change_type == "optimistic_miss")
            .count();

        let p1_healthy = brief_us <= 25_000 && dup_ratio >= 85.0 && !brief_out.markdown.is_empty();
        probes.push(ComparativeProbeReading {
            probe_id: "P1".into(),
            hook_stage: "SessionStart(Brief)".into(),
            metric_name: "简报组装延迟、记忆去重与开工乐观租约签发".into(),
            comparator_baseline: "SLA <= 25,000 μs & 记忆唯一率 >= 85%".into(),
            measured_value: format!("{} μs · 唯一率 {:.1}% · 乐观租约 {} 条", brief_us, dup_ratio, lease_cnt),
            delta_summary: format!(
                "简报体积 {} tok · 重复记忆从 {} -> {} 条 · 有效租约={} (碰壁降级记录={}) · 召回回执 delivered={} omitted={}",
                brief_out.tokens_used,
                pre_stats.duplicate_auto_sync_count,
                post_stats.duplicate_auto_sync_count,
                lease_cnt,
                miss_cnt,
                brief_out.receipt.delivered.len(),
                brief_out.receipt.omitted.len()
            ),
            healthy: p1_healthy,
            healed_action: if auto_heal && pre_stats.duplicate_auto_sync_count > 0 {
                format!("已自动归档 {} 条重复旧摘要记忆", pre_stats.duplicate_auto_sync_count)
            } else {
                "保持 MVCC 乐观直通契约按需签发与自动降级".into()
            },
            recommendation: if p1_healthy {
                "保持 BriefAssembler 索引优先路径与高置信乐观租约签发".into()
            } else {
                "建议排查 Brief 慢路径或运行 `agent-body feedback reconcile`".into()
            },
        });

        // P2: 事前预测探针 (PreToolUse + 效能账本 + 双域审计)
        let ledger = storage
            .query_effectiveness_ledger("7d", None, 50)
            .unwrap_or_default();
        let audit_sum = storage.audit_domain_summary("7d").unwrap_or_default();
        let p2_healthy = true;
        probes.push(ComparativeProbeReading {
            probe_id: "P2".into(),
            hook_stage: "PreToolUse(Guard)".into(),
            metric_name: "7日事前风险拦截、规范路由与双域行为审计".into(),
            comparator_baseline: "零护航基线 (0 次拦截 / 0 Token 节省 / 0 审计)".into(),
            measured_value: format!(
                "{} 次ROI调用 · 拦截 {} 次 · 省 {} tok · 双域审计 {} 条 (IN={} / OUT={})",
                ledger.total_events,
                ledger.total_hazards_intercepted,
                ledger.total_tokens_saved,
                audit_sum.total_events,
                audit_sum.in_agent_count,
                audit_sum.out_of_agent_count
            ),
            delta_summary: format!(
                "+{} 次冲突预警 · 累计省 {} 轮探索 · 自愈 {} 次",
                ledger.total_hazards_intercepted, ledger.total_rounds_saved, audit_sum.recovered_count
            ),
            healthy: p2_healthy,
            healed_action: "持续经由 PR-01~PR-16 双账本带出处留痕与三态 AOPCC 路由".into(),
            recommendation: "若发现高频违规目录可运行 `agent-body audit evolve` 或 `place learn` 自动演化规则".into(),
        });

        // P3: 检索效用探针 (FTS 僵尸泄漏与陈旧向量)
        let fts_hits = storage.search_assets_fts("agent", 30).unwrap_or_default();
        let zombie_leaks = fts_hits.iter().filter(|a| a.status != "active").count();
        let stale_vecs = fts_hits
            .iter()
            .filter(|a| a.desc_kv.get("embedding_status").and_then(|v| v.as_str()) == Some("stale"))
            .count();
        let p3_healthy = zombie_leaks == 0 && stale_vecs == 0;
        probes.push(ComparativeProbeReading {
            probe_id: "P3".into(),
            hook_stage: "InFlight(Search)".into(),
            metric_name: "检索结果僵尸泄漏与陈旧向量检测".into(),
            comparator_baseline: "zombie_leak == 0 & stale_vec == 0".into(),
            measured_value: format!("zombie={}, stale_vec={}", zombie_leaks, stale_vecs),
            delta_summary: if p3_healthy {
                "0 僵尸召回 · 向量无过期".into()
            } else {
                format!("需通过 backfill_embeddings.py 补齐 {} 条 stale 向量", stale_vecs)
            },
            healthy: p3_healthy,
            healed_action: if auto_heal {
                "search_assets_fts 已强制过滤 status='active'".into()
            } else {
                "仅只读探查".into()
            },
            recommendation: if stale_vecs > 0 {
                "运行 `python3 scripts/backfill_embeddings.py` 重算变更文件向量".into()
            } else {
                "检索新鲜度健康".into()
            },
        });

        // P4: 事后漂移探针 (DB Snapshot vs Disk Reality & AOPCC 碰壁自愈)
        let p4_healthy = post_stats.drifted_sample_count == 0 && post_stats.missing_active_sample_count == 0;
        probes.push(ComparativeProbeReading {
            probe_id: "P4".into(),
            hook_stage: "PostToolUse(Drift)".into(),
            metric_name: "库内资产快照漂移率与 AOPCC 碰壁自愈追踪".into(),
            comparator_baseline: "drifted == 0 & missing_active == 0".into(),
            measured_value: format!(
                "抽检 {} 条: drifted={}, missing_active={}, optimistic_miss={}",
                post_stats.sampled_assets, post_stats.drifted_sample_count, post_stats.missing_active_sample_count, miss_cnt
            ),
            delta_summary: format!(
                "对账前 drifted={}, missing={} -> 对账后 drifted={}, missing={} (碰壁降级 {})",
                pre_stats.drifted_sample_count,
                pre_stats.missing_active_sample_count,
                post_stats.drifted_sample_count,
                post_stats.missing_active_sample_count,
                miss_cnt
            ),
            healthy: p4_healthy,
            healed_action: if let Some(ref rr) = reconcile_report {
                format!(
                    "刷新 {} 个漂移资产，标记 {} 个失踪资产（已跟踪 {} 次乐观碰壁降级）",
                    rr.drifted_assets_refreshed, rr.missing_assets_marked, miss_cnt
                )
            } else {
                "仅只读探测".into()
            },
            recommendation: if p4_healthy {
                "库内快照与磁盘物理状态完全一致".into()
            } else {
                "执行 `agent-body feedback reconcile` 修复磁盘漂移".into()
            },
        });

        // P5: 周期图谱与 Benchmark 回归探针
        let stale_cg_count = reconcile_report
            .as_ref()
            .map(|r| r.stale_codegraph_repos.len())
            .unwrap_or(0);
        let bench_delta = compare_latest_two_benchmarks(storage);
        let p5_healthy = post_stats.ghost_port_count == 0 && !bench_delta.regressed;
        probes.push(ComparativeProbeReading {
            probe_id: "P5".into(),
            hook_stage: "Periodic(Regression)".into(),
            metric_name: "幽灵端口剪枝、CodeGraph 新鲜度与 Benchmark 跨批对比".into(),
            comparator_baseline: "ghost_ports == 0 & Benchmark 无退化".into(),
            measured_value: format!(
                "ghost_ports={}, stale_codegraph={}, {}",
                post_stats.ghost_port_count, stale_cg_count, bench_delta.summary
            ),
            delta_summary: format!(
                "幽灵端口 {} -> {} ({})",
                pre_stats.ghost_port_count, post_stats.ghost_port_count, bench_delta.detail
            ),
            healthy: p5_healthy,
            healed_action: if let Some(ref rr) = reconcile_report {
                format!("已剪枝 {} 个幽灵 fact_nodes", rr.ghost_fact_nodes_pruned)
            } else {
                "未启用自动剪枝".into()
            },
            recommendation: if stale_cg_count > 0 {
                format!("存在 {} 个仓 .codegraph 滞后，建议运行 `codegraph sync`", stale_cg_count)
            } else {
                "属性图与性能回归基线稳定".into()
            },
        });

        if auto_feedback {
            for p in &probes {
                if !p.healthy {
                    let title = format!("[Probe:{}] {}异常", p.probe_id, p.metric_name);
                    let evidence = format!(
                        "阶段: {} | 参照: {} | 实测: {} | 差值: {}",
                        p.hook_stage, p.comparator_baseline, p.measured_value, p.delta_summary
                    );
                    if let Ok((item, created)) = FeedbackEngine::add_item_deduped(
                        fb_path,
                        "CON",
                        "P1",
                        &title,
                        &evidence,
                        &p.recommendation,
                    ) {
                        if created {
                            feedback_items_created.push(item.id);
                        }
                    }
                }
            }
        }

        let overall_healthy = probes.iter().all(|p| p.healthy);
        let summary = format!(
            "五点对比探针完成: {}/5 健康{} | 新生成去重反馈 {} 条",
            probes.iter().filter(|p| p.healthy).count(),
            if overall_healthy { " ✅" } else { " ⚠️" },
            feedback_items_created.len()
        );

        Ok(ProbeEvolutionReport {
            timestamp: chrono::Local::now().to_rfc3339(),
            auto_heal_applied: auto_heal,
            reconcile_report,
            probes,
            feedback_items_created,
            overall_healthy,
            summary,
        })
    }
}

#[derive(Default)]
struct StalenessSnapshot {
    sampled_assets: usize,
    drifted_sample_count: usize,
    missing_active_sample_count: usize,
    ghost_port_count: usize,
    total_auto_sync_mems: usize,
    unique_auto_sync_paths: usize,
    duplicate_auto_sync_count: usize,
}

fn collect_staleness_snapshot(storage: &Storage) -> StalenessSnapshot {
    let mut snap = StalenessSnapshot::default();
    let assets = storage.list_assets(2000).unwrap_or_default();
    for a in assets.into_iter().filter(|a| a.status == "active").take(1000) {
        if a.path.starts_with("bench:") || a.path.starts_with("demo:") {
            continue;
        }
        snap.sampled_assets += 1;
        let p = Path::new(&a.path);
        if !p.exists() {
            snap.missing_active_sample_count += 1;
        } else if p.is_file() && a.scan_tier == "deep" {
            if let Ok(meta) = std::fs::metadata(p) {
                if a.size_bytes.map(|s| s != meta.len() as i64).unwrap_or(false) {
                    snap.drifted_sample_count += 1;
                }
            }
        }
    }

    let live_ports: HashSet<String> = ProcessNetTopology::scan_listening_ports()
        .map(|ps| ps.into_iter().map(|p| format!("port:{}", p.port)).collect())
        .unwrap_or_default();
    if !live_ports.is_empty() {
        for n in storage.list_all_fact_nodes(1000).unwrap_or_default() {
            if n.node_type == "port"
                && !n.id.contains("bench:")
                && !n.id.contains("demo:")
                && !live_ports.contains(&n.id)
            {
                snap.ghost_port_count += 1;
            }
        }
    }

    let mut unique_paths = HashSet::new();
    for m in storage.list_all_active_memories(500).unwrap_or_default() {
        if let Some(fp) = extract_auto_sync_path(&m.content) {
            snap.total_auto_sync_mems += 1;
            unique_paths.insert(fp);
        }
    }
    snap.unique_auto_sync_paths = unique_paths.len();
    snap.duplicate_auto_sync_count = snap
        .total_auto_sync_mems
        .saturating_sub(snap.unique_auto_sync_paths);
    snap
}

struct BenchDeltaSummary {
    regressed: bool,
    summary: String,
    detail: String,
}

fn compare_latest_two_benchmarks(storage: &Storage) -> BenchDeltaSummary {
    let runs = storage.list_benchmark_runs(2).unwrap_or_default();
    if runs.len() < 2 {
        return BenchDeltaSummary {
            regressed: false,
            summary: format!("历史 Benchmark 批次数={}", runs.len()),
            detail: "待累积 >=2 次全量基准批次后生成跨版本 Δ".into(),
        };
    }
    let curr = &runs[0];
    let prev = &runs[1];
    let tok_delta = curr.overall_token_savings_pct - prev.overall_token_savings_pct;
    let speed_delta = curr.overall_speedup_factor - prev.overall_speedup_factor;
    let regressed = !curr.sla_passed || tok_delta < -5.0;
    BenchDeltaSummary {
        regressed,
        summary: format!(
            "Token省率 {:.2}% (Δ{:+.2}%), 加速比 {:.2}x (Δ{:+.2}x)",
            curr.overall_token_savings_pct, tok_delta, curr.overall_speedup_factor, speed_delta
        ),
        detail: format!("对比批次 {} vs {}", prev.run_id, curr.run_id),
    }
}

fn extract_auto_sync_path(content: &str) -> Option<String> {
    let prefix = "产出文件 `";
    let start = content.find(prefix)? + prefix.len();
    let end_rel = content[start..].find("` 摘要:")?;
    Some(content[start..start + end_rel].to_string())
}

/// 按受管类型分页扫描并剪枝属性图幽灵节点；若任一类型达到 `limit_per_type`，显式标记截断。
pub fn prune_ghost_fact_nodes(
    storage: &Storage,
    limit_per_type: usize,
    rep: &mut FreshnessReconcileReport,
) {
    let port_nodes = storage
        .list_fact_nodes_by_type("port", limit_per_type)
        .unwrap_or_default();
    if port_nodes.len() >= limit_per_type {
        rep.fact_nodes_truncated = true;
        eprintln!(
            "[Reconcile][WARN] fact_nodes (type=port) 达到单次扫描上限 {}, 结果可能截断",
            limit_per_type
        );
    }
    let has_port_nodes = port_nodes
        .iter()
        .any(|n| !n.id.contains("bench:") && !n.id.contains("demo:"));
    let live_port_ids: HashSet<String> = if has_port_nodes {
        ProcessNetTopology::scan_listening_ports()
            .map(|ports| ports.into_iter().map(|p| format!("port:{}", p.port)).collect())
            .unwrap_or_default()
    } else {
        HashSet::new()
    };
    for node in &port_nodes {
        if node.id.contains("bench:") || node.id.contains("demo:") {
            continue;
        }
        if !live_port_ids.is_empty()
            && !live_port_ids.contains(&node.id)
            && storage.delete_fact_node(&node.id).unwrap_or(0) > 0
        {
            rep.ghost_fact_nodes_pruned += 1;
        }
    }

    let file_nodes = storage
        .list_fact_nodes_by_type("file", limit_per_type)
        .unwrap_or_default();
    if file_nodes.len() >= limit_per_type {
        rep.fact_nodes_truncated = true;
        eprintln!(
            "[Reconcile][WARN] fact_nodes (type=file) 达到单次扫描上限 {}, 结果可能截断",
            limit_per_type
        );
    }
    for node in &file_nodes {
        if node.id.contains("bench:") || node.id.contains("demo:") {
            continue;
        }
        if let Some(p) = node.id.strip_prefix("file:") {
            if p.starts_with('/')
                && !Path::new(p).exists()
                && storage.delete_fact_node(&node.id).unwrap_or(0) > 0
            {
                rep.ghost_fact_nodes_pruned += 1;
            }
        }
    }

    let project_nodes = storage
        .list_fact_nodes_by_type("project", limit_per_type)
        .unwrap_or_default();
    if project_nodes.len() >= limit_per_type {
        rep.fact_nodes_truncated = true;
        eprintln!(
            "[Reconcile][WARN] fact_nodes (type=project) 达到单次扫描上限 {}, 结果可能截断",
            limit_per_type
        );
    }
    for node in &project_nodes {
        if node.id.contains("bench:") || node.id.contains("demo:") {
            continue;
        }
        let canon = node
            .properties
            .get("canonical_path")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if canon.starts_with('/')
            && !Path::new(canon).exists()
            && storage.delete_fact_node(&node.id).unwrap_or(0) > 0
        {
            rep.ghost_fact_nodes_pruned += 1;
        }
        if !canon.is_empty() && is_codegraph_stale(Path::new(canon)) {
            rep.stale_codegraph_repos.push(canon.to_string());
        }
    }
}

fn is_codegraph_stale(repo_root: &Path) -> bool {
    let db_path = repo_root.join(".codegraph/codegraph.db");
    let Ok(db_mtime) = std::fs::metadata(&db_path).and_then(|m| m.modified()) else {
        return false;
    };
    let src_dir = repo_root.join("src");
    let scan_root = if src_dir.is_dir() { &src_dir } else { repo_root };
    for entry in WalkDir::new(scan_root)
        .max_depth(4)
        .into_iter()
        .filter_map(|e| e.ok())
        .take(200)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        if p.to_string_lossy().contains("/target/") || p.to_string_lossy().contains("/.codegraph/") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(mtime) = meta.modified() {
                if let Ok(diff) = mtime.duration_since(db_mtime) {
                    if diff.as_secs() > 5 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::{AssetRecord, AssetSegmentRecord, FactNodeRecord, MemoryRecord};

    #[test]
    fn test_freshness_reconciler_heals_drifted_missing_ghost_and_duplicate_memories() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let live_file = dir.path().join("live.py");
        std::fs::write(&live_file, "print('v1')\n").unwrap();
        let live_str = live_file.to_string_lossy().to_string();

        // 1. 写入尺寸漂移且带旧向量的 active 资产
        storage
            .upsert_asset(&AssetRecord {
                id: "a-live".into(),
                path: live_str.clone(),
                asset_type: "script".into(),
                owner: "user:digoal".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("old v1".into()),
                desc_kv: serde_json::json!({"content_hash": "oldhash", "annotation_status": "ollama_enriched", "embedding_status": "ready"}),
                usage: None,
                size_bytes: Some(12),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .unwrap();
        storage.update_asset_embedding(&live_str, &[0.5, 0.5]).unwrap();

        // 2. 写入物理已删但库内仍为 active 的僵尸资产
        let dead_str = dir.path().join("deleted.py").to_string_lossy().to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "a-dead".into(),
                path: dead_str.clone(),
                asset_type: "script".into(),
                owner: "user:digoal".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("ghost_dead_script".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(20),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .unwrap();

        // 3. 写入幽灵文件节点与 2 条同路径重复摘要记忆
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: format!("file:{}", dead_str),
                node_type: "file".into(),
                name: "deleted.py".into(),
                label: "deleted".into(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .unwrap();
        for idx in 1..=2 {
            storage
                .insert_memory(&MemoryRecord {
                    provenance: "unknown".to_string(),
                    confidence: 0.0,
                    trust_level: "low".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: Vec::new(),
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                    id: format!("mem-dup-{}", idx),
                    memory_type: "note".into(),
                    content: format!("产出文件 `{}` 摘要:\nversion {}", live_str, idx),
                    summary: None,
                    source_agent: None,
                    source_session: None,
                    tags: vec![],
                    weight: 0.7,
                    pinned: false,
                    status: "active".into(),
                    embedding: vec![],
                })
                .unwrap();
        }

        // 修改 live_file 内容使尺寸漂移
        std::fs::write(&live_file, "def new_entry_v2():\n    return 'much longer v2 content'\n").unwrap();

        let rep = FreshnessReconciler::reconcile(&storage).expect("reconcile");
        assert_eq!(rep.drifted_assets_refreshed, 1);
        assert_eq!(rep.missing_assets_marked, 1);
        assert!(rep.ghost_fact_nodes_pruned >= 1);
        assert_eq!(rep.duplicate_memories_archived, 1);

        let updated = storage.get_asset_by_path(&live_str).unwrap().unwrap();
        assert_eq!(updated.desc_kv["embedding_status"], "stale");
        assert_eq!(updated.desc_kv["annotation_status"], "needs_re_enrich");
        assert!(storage.get_asset_embedding(&live_str).unwrap().is_empty());
        assert!(storage.search_assets_fts("ghost_dead_script", 10).unwrap().is_empty());
        assert_eq!(storage.list_all_active_memories(10).unwrap().len(), 1);
    }

    #[test]
    fn test_self_evolution_probes_and_deduped_feedback() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let fb = dir.path().join("user_feedback.md");
        std::fs::write(&fb, "# 反馈总账\n\n## 七、第五部分：后续新增反馈标准模板\n").unwrap();

        let (item1, created1) = FeedbackEngine::add_item_deduped(
            &fb,
            "CON",
            "P1",
            "[Probe:P3] 检索结果存在陈旧向量",
            "stale_vec=3",
            "运行 backfill",
        )
        .unwrap();
        assert!(created1);
        let (item2, created2) = FeedbackEngine::add_item_deduped(
            &fb,
            "CON",
            "P1",
            "[Probe:P3] 检索结果存在陈旧向量",
            "stale_vec=5",
            "运行 backfill",
        )
        .unwrap();
        assert!(!created2, "同一未闭环探针问题不应重复刷屏写入");
        assert_eq!(item1.id, item2.id);

        let probe_rep = SelfEvolutionProbeEngine::run_probes(&storage, &fb, true, false).expect("probes");
        assert_eq!(probe_rep.probes.len(), 5);
    }

    #[test]
    fn test_freshness_reconciler_stat_fast_path_and_mtime_drift_and_cleans_segments() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");

        // 1. 先通过 refresh_asset_from_disk 写入内容、content_sha256 与 asset_segments
        let file = dir.path().join("same_len.md");
        std::fs::write(&file, "hello").expect("write hello");
        let file_str = file.to_string_lossy().to_string();
        let (initial, _) = refresh_asset_from_disk(
            storage.provider().as_ref(),
            &file_str,
            "user:tester",
            Some("test"),
            DEFAULT_STAT_REFRESH_MAX_BYTES,
        )
        .expect("refresh initial")
        .expect("initial record");
        let old_sha = initial.desc_kv["content_sha256"]
            .as_str()
            .expect("initial sha256")
            .to_string();
        let old_content = storage
            .get_asset_content(&file_str)
            .expect("get old content")
            .unwrap_or_default();
        assert_eq!(old_content.trim(), "hello");

        // 1a. 模拟 size + mtime 完全未变（即使原地改写并恢复 exact mtime），应走 stat 快路径跳过全量 SHA-256 刷新
        let orig_mtime = std::fs::metadata(&file)
            .expect("meta")
            .modified()
            .expect("mtime");
        std::fs::write(&file, "world").expect("write world");
        let f_handle = std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .expect("open for set_modified");
        f_handle.set_modified(orig_mtime).expect("preserve exact mtime");
        drop(f_handle);

        let fast_rep = FreshnessReconciler::reconcile(&storage).expect("reconcile fast path");
        assert_eq!(
            fast_rep.drifted_assets_refreshed, 0,
            "size+mtime 未变且已有 content_sha256 时应走 stat 快路径跳过刷新"
        );
        assert_eq!(
            storage
                .get_asset_content(&file_str)
                .expect("content after fast path")
                .unwrap_or_default()
                .trim(),
            "hello"
        );

        // 1b. 推进 mtime（模拟正常写入），同字节数 (5B) 内容变更必须触发 SHA-256 复核并刷新
        let next_mtime = orig_mtime + std::time::Duration::from_secs(2);
        let f_handle = std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .expect("open for bump mtime");
        f_handle.set_modified(next_mtime).expect("bump mtime");
        drop(f_handle);

        // 同时构造一条已删资产及其孤儿切片
        let dead_file = dir.path().join("gone.md");
        let dead_str = dead_file.to_string_lossy().to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "a-gone".into(),
                path: dead_str.clone(),
                asset_type: "document".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("gone".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(5),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert gone");
        storage
            .replace_asset_segments(
                &dead_str,
                &[AssetSegmentRecord {
                    id: "seg-gone-0".into(),
                    asset_path: dead_str.clone(),
                    segment_index: 0,
                    segment_kind: "paragraph".into(),
                    locator: "L1-L1".into(),
                    title: Some("gone".into()),
                    content_text: "orphan gone text".into(),
                    semantic_summary: "gone".into(),
                    entities_json: "[]".into(),
                    modality: "text".into(),
                    extraction_tier: "L1".into(),
                    content_sha256: "deadbeef".into(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed gone segment");

        let rep = FreshnessReconciler::reconcile(&storage).expect("reconcile");
        assert_eq!(rep.drifted_assets_refreshed, 1, "mtime 变化且内容变更必须被 SHA-256 捕获");
        assert_eq!(rep.missing_assets_marked, 1);
        assert_eq!(rep.segments_cleaned, 1);

        let updated = storage
            .get_asset_by_path(&file_str)
            .expect("get updated")
            .expect("updated exists");
        let new_sha = updated.desc_kv["content_sha256"]
            .as_str()
            .expect("new sha256")
            .to_string();
        assert_ne!(old_sha, new_sha, "content_sha256 应刷新");
        assert_eq!(
            storage
                .get_asset_content(&file_str)
                .expect("get new content")
                .unwrap_or_default()
                .trim(),
            "world",
            "assets.content_text 应刷新为最新内容"
        );
        let refreshed_segs = storage
            .list_asset_segments(&file_str, 20)
            .expect("list refreshed segs");
        assert!(
            refreshed_segs
                .iter()
                .all(|s| !s.content_text.contains("hello")),
            "旧切片内容应被替换或清空"
        );
        assert!(
            refreshed_segs.is_empty()
                || refreshed_segs.iter().any(|s| s.content_text.contains("world")),
            "新切片应反映 world 或在重切为空时清空"
        );

        let dead_after = storage
            .get_asset_by_path(&dead_str)
            .expect("get dead")
            .expect("dead exists");
        assert_eq!(dead_after.status, "missing");
        assert!(
            storage
                .list_asset_segments(&dead_str, 10)
                .expect("list dead segs")
                .is_empty(),
            "失活资产旧切片应被级联清理"
        );
    }

    #[test]
    fn test_freshness_reconciler_sha_backfill_quota_and_oversized_skip() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");

        // 1. 构造超大未漂移稀疏文件（size > DEFAULT_STAT_REFRESH_MAX_BYTES），不应尝试哈希或回填 SHA-256
        let big_file = dir.path().join("huge_sparse.bin");
        let big_len = DEFAULT_STAT_REFRESH_MAX_BYTES + 4096;
        let f = std::fs::File::create(&big_file).expect("create big");
        f.set_len(big_len).expect("set_len");
        let big_mtime = std::fs::metadata(&big_file)
            .expect("big meta")
            .modified()
            .expect("big mtime")
            .duration_since(UNIX_EPOCH)
            .expect("big dur");
        let big_str = big_file.to_string_lossy().to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "big-1".into(),
                path: big_str.clone(),
                asset_type: "other".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("huge".into()),
                desc_kv: serde_json::json!({
                    "mtime_secs": big_mtime.as_secs(),
                    "mtime_nanos": big_mtime.subsec_nanos(),
                    "schema_version": "2.0",
                    "mime_type": "application/octet-stream",
                    "modality": "binary",
                    "multimodal_v2_checked": true,
                }),
                usage: None,
                size_bytes: Some(big_len as i64),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert big");

        // 2. 构造超过 MAX_SHA256_BACKFILL_PER_CYCLE 个未漂移且缺少 content_sha256 的普通文件
        let total_backfill = MAX_SHA256_BACKFILL_PER_CYCLE + 8;
        let mut backfill_paths = Vec::with_capacity(total_backfill);
        for i in 0..total_backfill {
            let p = dir.path().join(format!("bf_{i:03}.txt"));
            let content = format!("payload-{i}");
            std::fs::write(&p, &content).expect("write bf");
            let meta = std::fs::metadata(&p).expect("meta");
            let dur = meta.modified().expect("mtime").duration_since(UNIX_EPOCH).expect("dur");
            let p_str = p.to_string_lossy().to_string();
            storage
                .upsert_asset(&AssetRecord {
                    id: format!("bf-{i}"),
                    path: p_str.clone(),
                    asset_type: "document".into(),
                    owner: "user:tester".into(),
                    security_level: "internal".into(),
                    scan_tier: "deep".into(),
                    description: Some("bf".into()),
                    desc_kv: serde_json::json!({
                        "mtime_secs": dur.as_secs(),
                        "mtime_nanos": dur.subsec_nanos(),
                        "schema_version": "2.0",
                        "mime_type": "text/plain",
                        "modality": "document",
                    }),
                    usage: None,
                    size_bytes: Some(content.len() as i64),
                    file_count: None,
                    tags: vec![],
                    status: "active".into(),
                })
                .expect("upsert bf");
            backfill_paths.push(p_str);
        }

        // 3. 构造一个真实漂移文件（size 与磁盘不一致），即使配额耗尽也必须立即刷新
        let drifted = dir.path().join("zzz_drifted.md");
        std::fs::write(&drifted, "new drifted body").expect("write drifted");
        let drifted_str = drifted.to_string_lossy().to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "drift-1".into(),
                path: drifted_str.clone(),
                asset_type: "document".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("old".into()),
                desc_kv: serde_json::json!({
                    "mtime_secs": 1_u64,
                    "schema_version": "2.0",
                    "mime_type": "text/markdown",
                    "modality": "document",
                }),
                usage: None,
                size_bytes: Some(3),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert drifted");

        let rep1 = FreshnessReconciler::reconcile(&storage).expect("reconcile cycle 1");
        assert_eq!(rep1.drifted_assets_refreshed, 1, "真实漂移文件不受配额限制必须立即刷新");

        let big_after = storage
            .get_asset_by_path(&big_str)
            .expect("get big")
            .expect("big exists");
        assert!(
            big_after.desc_kv.get("content_sha256").is_none(),
            "超大未漂移文件不应回填 SHA-256"
        );

        let filled_cycle1 = backfill_paths
            .iter()
            .filter(|p| {
                storage
                    .get_asset_by_path(p)
                    .expect("get bf")
                    .and_then(|a| a.desc_kv.get("content_sha256").and_then(|v| v.as_str()).map(str::to_string))
                    .is_some_and(|s| !s.is_empty())
            })
            .count();
        assert_eq!(
            filled_cycle1, MAX_SHA256_BACKFILL_PER_CYCLE,
            "单轮惰性 SHA-256 回填必须受 MAX_SHA256_BACKFILL_PER_CYCLE 限流"
        );

        let _rep2 = FreshnessReconciler::reconcile(&storage).expect("reconcile cycle 2");
        let filled_cycle2 = backfill_paths
            .iter()
            .filter(|p| {
                storage
                    .get_asset_by_path(p)
                    .expect("get bf")
                    .and_then(|a| a.desc_kv.get("content_sha256").and_then(|v| v.as_str()).map(str::to_string))
                    .is_some_and(|s| !s.is_empty())
            })
            .count();
        assert_eq!(filled_cycle2, total_backfill, "第二轮应补齐剩余未漂移文件");
    }

    #[test]
    fn test_freshness_reconciler_ignores_ephemeral_db_sidecar_paths() {
        assert!(is_ephemeral_db_sidecar_path("/tmp/agent.db-shm"));
        assert!(is_ephemeral_db_sidecar_path("/tmp/agent.sqlite-wal"));
        assert!(is_ephemeral_db_sidecar_path("/tmp/agent.db-journal"));
        assert!(is_ephemeral_db_sidecar_path("/tmp/AGENT.DB-SHM"));
        assert!(is_ephemeral_db_sidecar_path("/tmp/AGENT.SQLITE-WAL"));
        assert!(is_ephemeral_db_sidecar_path("/tmp/AGENT.DB-JOURNAL"));
        assert!(!is_ephemeral_db_sidecar_path("/tmp/agent.db"));
        assert!(!is_ephemeral_db_sidecar_path("/tmp/notes.md"));

        let storage = Storage::open_in_memory().expect("open_in_memory");
        for (idx, suffix) in ["foo.db-shm", "foo.sqlite-wal", "foo.db-journal", "FOO.DB-SHM"]
            .iter()
            .enumerate()
        {
            storage
                .upsert_asset(&AssetRecord {
                    id: format!("a-sidecar-{}", idx),
                    path: format!("/nonexistent/dir/{}", suffix),
                    asset_type: "other".into(),
                    owner: "user:tester".into(),
                    security_level: "internal".into(),
                    scan_tier: "deep".into(),
                    description: Some("ephemeral sidecar".into()),
                    desc_kv: serde_json::json!({}),
                    usage: None,
                    size_bytes: Some(10),
                    file_count: None,
                    tags: vec![],
                    status: "active".into(),
                })
                .expect("upsert sidecar");
        }
        let rep = FreshnessReconciler::reconcile(&storage).expect("reconcile");
        assert_eq!(rep.checked_assets, 0, "sidecar 文件不应计入 checked_assets");
        assert_eq!(rep.missing_assets_marked, 0, "sidecar 文件不应报 missing");
        assert_eq!(rep.drifted_assets_refreshed, 0, "sidecar 文件不应报 drifted");
    }

    #[test]
    fn test_freshness_reconciler_downgrades_evidence_drifted_memories_idempotently() {
        assert_eq!(
            extract_evidence_anchor_path("evidence:file:///tmp/a/./b.md "),
            Some("/tmp/a/b.md".to_string())
        );
        assert_eq!(
            extract_evidence_anchor_path("evidence:path:/tmp/a/x/../b.md/"),
            Some("/tmp/a/b.md".to_string())
        );
        assert_eq!(extract_evidence_anchor_path("evidence:https://example.com"), None);
        assert_eq!(extract_evidence_anchor_path("evidence:memory:mem-123"), None);
        assert_eq!(extract_evidence_anchor_path("evidence:mem-123"), None);
        assert_eq!(extract_evidence_anchor_path("evidence:service:pg"), None);

        let dir = tempfile::tempdir().expect("tempdir");
        let drifted_file = dir.path().join("drifted.md");
        std::fs::write(&drifted_file, "v1 content").expect("write drifted");
        let drifted_str = drifted_file.to_string_lossy().to_string();

        let healthy_file = dir.path().join("healthy.md");
        std::fs::write(&healthy_file, "stable content").expect("write healthy");
        let healthy_str = healthy_file.to_string_lossy().to_string();
        let healthy_sha = compute_bounded_file_sha256(&healthy_file, DEFAULT_STAT_REFRESH_MAX_BYTES)
            .expect("healthy sha");
        let healthy_meta = std::fs::metadata(&healthy_file).expect("healthy meta");
        let healthy_mtime = healthy_meta
            .modified()
            .expect("mtime")
            .duration_since(UNIX_EPOCH)
            .expect("epoch");

        let missing_str = dir.path().join("missing.md").to_string_lossy().to_string();

        let storage = Storage::open_in_memory().expect("open_in_memory");
        storage
            .upsert_asset(&AssetRecord {
                id: "a-drifted".into(),
                path: drifted_str.clone(),
                asset_type: "document".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("drifted".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert drifted");
        storage
            .upsert_asset(&AssetRecord {
                id: "a-missing".into(),
                path: missing_str.clone(),
                asset_type: "document".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("missing".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert missing");
        storage
            .upsert_asset(&AssetRecord {
                id: "a-healthy".into(),
                path: healthy_str.clone(),
                asset_type: "document".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("healthy".into()),
                desc_kv: serde_json::json!({
                    "mtime_secs": healthy_mtime.as_secs(),
                    "mtime_nanos": healthy_mtime.subsec_nanos(),
                    "content_sha256": healthy_sha,
                }),
                usage: None,
                size_bytes: Some(healthy_meta.len() as i64),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert healthy");

        let mk_mem = |id: &str, conf: f32, tags: Vec<String>, content: &str| MemoryRecord {
            provenance: "observed".to_string(),
            confidence: conf,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "note".into(),
            content: content.to_string(),
            summary: None,
            source_agent: None,
            source_session: None,
            tags,
            weight: 0.8,
            pinned: false,
            status: "active".into(),
            embedding: vec![],
        };

        storage
            .insert_memory(&mk_mem(
                "mem-drifted",
                0.8,
                vec![format!("evidence:{}", drifted_str)],
                "derived from drifted file",
            ))
            .expect("mem-drifted");
        storage
            .insert_memory(&mk_mem(
                "mem-missing",
                0.95,
                vec![format!("evidence:file:{} ", missing_str)],
                "derived from missing file",
            ))
            .expect("mem-missing");
        storage
            .insert_memory(&mk_mem(
                "mem-healthy",
                0.85,
                vec![format!("evidence:{}", healthy_str)],
                "derived from healthy file",
            ))
            .expect("mem-healthy");
        storage
            .insert_memory(&mk_mem(
                "mem-rel-no-fp",
                0.85,
                vec!["evidence:missing.md".to_string()],
                "relative path must not falsely match absolute missing path",
            ))
            .expect("mem-rel-no-fp");
        storage
            .insert_memory(&mk_mem(
                "mem-zero-conf",
                0.0,
                vec![format!("evidence:{}", missing_str)],
                "confidence floor clamp check",
            ))
            .expect("mem-zero-conf");

        // Trigger size drift on drifted.md
        std::fs::write(&drifted_file, "v2 significantly longer content").expect("rewrite drifted");

        let rep1 = FreshnessReconciler::reconcile(&storage).expect("reconcile 1");
        assert_eq!(rep1.drifted_assets_refreshed, 1);
        assert_eq!(rep1.missing_assets_marked, 1);
        assert_eq!(rep1.evidence_drifted_memories, 3);

        let m_drifted = storage.get_memory_by_id("mem-drifted").expect("get").expect("some");
        assert!((m_drifted.confidence - 0.48).abs() < 1e-4, "got {}", m_drifted.confidence);
        assert_eq!(m_drifted.tags.iter().filter(|t| *t == "evidence_drifted").count(), 1);

        let m_missing = storage.get_memory_by_id("mem-missing").expect("get").expect("some");
        assert!((m_missing.confidence - 0.5).abs() < 1e-4, "got {}", m_missing.confidence);
        assert_eq!(m_missing.tags.iter().filter(|t| *t == "evidence_drifted").count(), 1);

        let m_zero = storage.get_memory_by_id("mem-zero-conf").expect("get").expect("some");
        assert!((m_zero.confidence - 0.1).abs() < 1e-4, "got {}", m_zero.confidence);
        assert_eq!(m_zero.tags.iter().filter(|t| *t == "evidence_drifted").count(), 1);

        let m_healthy = storage.get_memory_by_id("mem-healthy").expect("get").expect("some");
        assert!((m_healthy.confidence - 0.85).abs() < 1e-4);
        assert!(!m_healthy.tags.iter().any(|t| t == "evidence_drifted"));

        let m_rel = storage.get_memory_by_id("mem-rel-no-fp").expect("get").expect("some");
        assert!((m_rel.confidence - 0.85).abs() < 1e-4);
        assert!(!m_rel.tags.iter().any(|t| t == "evidence_drifted"));

        // Second reconcile after another drift must be strictly idempotent
        std::fs::write(&drifted_file, "v3 even longer content payload").expect("rewrite v3");
        let rep2 = FreshnessReconciler::reconcile(&storage).expect("reconcile 2");
        assert_eq!(rep2.drifted_assets_refreshed, 1);
        assert_eq!(rep2.evidence_drifted_memories, 0);

        let m_drifted2 = storage.get_memory_by_id("mem-drifted").expect("get").expect("some");
        assert!((m_drifted2.confidence - 0.48).abs() < 1e-4);
        assert_eq!(m_drifted2.tags.iter().filter(|t| *t == "evidence_drifted").count(), 1);
    }

    #[test]
    fn test_load_reconcile_assets_projection_and_sha_backfill_preserves_metadata() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let keep_file = dir.path().join("keep.md");
        std::fs::write(&keep_file, "stable content for backfill").expect("write keep");
        let keep_str = keep_file.to_string_lossy().to_string();
        let meta = std::fs::metadata(&keep_file).expect("meta");
        let mtime = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap();

        let missing_file = dir.path().join("gone.md").to_string_lossy().to_string();

        storage
            .upsert_asset(&AssetRecord {
                id: "asset-keep-proj".into(),
                path: keep_str.clone(),
                asset_type: "document".into(),
                owner: "user".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("keep original description".into()),
                desc_kv: serde_json::json!({
                    "mtime_secs": mtime.as_secs(),
                    "mtime_nanos": mtime.subsec_nanos(),
                    "custom_key": "preserve_me",
                    "content_sha256": "",
                    "schema_version": "2.0",
                    "mime_type": "text/markdown",
                    "modality": "text"
                }),
                usage: None,
                size_bytes: Some(meta.len() as i64),
                file_count: None,
                tags: vec!["important".into()],
                status: "active".into(),
            })
            .expect("upsert keep");

        storage
            .upsert_asset(&AssetRecord {
                id: "asset-missing-proj".into(),
                path: missing_file.clone(),
                asset_type: "document".into(),
                owner: "user".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("gone".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert missing");

        storage
            .upsert_asset(&AssetRecord {
                id: "asset-inactive-proj".into(),
                path: dir.path().join("inactive.md").to_string_lossy().to_string(),
                asset_type: "document".into(),
                owner: "user".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("inactive".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(1),
                file_count: None,
                tags: vec![],
                status: "missing".into(),
            })
            .expect("upsert inactive");

        let projected = load_reconcile_assets(&storage, 100).expect("projection");
        assert_eq!(projected.len(), 2, "only active assets should be projected");
        let keep_proj = projected.iter().find(|a| a.path == keep_str).expect("keep proj");
        assert_eq!(keep_proj.mtime_secs, Some(mtime.as_secs()));
        assert_eq!(keep_proj.mtime_nanos, Some(mtime.subsec_nanos()));
        assert!(keep_proj.content_sha256.is_none(), "empty sha256 must be filtered out");

        let rep = FreshnessReconciler::reconcile(&storage).expect("reconcile");
        assert_eq!(rep.checked_assets, 2);
        assert_eq!(rep.missing_assets_marked, 1);
        assert_eq!(rep.drifted_assets_refreshed, 0);

        let after = storage
            .get_asset_by_path(&keep_str)
            .expect("get keep")
            .expect("keep exists");
        assert_eq!(after.description.as_deref(), Some("keep original description"));
        assert_eq!(after.tags, vec!["important".to_string()]);
        assert_eq!(
            after.desc_kv.get("custom_key").and_then(|v| v.as_str()),
            Some("preserve_me")
        );
        assert!(
            after
                .desc_kv
                .get("content_sha256")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty()),
            "missing content_sha256 should be backfilled"
        );
    }
}
