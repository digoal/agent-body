//! 五维本体生命体征 (`HomeostasisVitals`) 与 `L1_AUTONOMIC` 反射稳态自愈

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Local;
use serde::{Deserialize, Serialize};
use sysinfo::Disks;

const BUILD_CACHE_SCAN_TTL: Duration = Duration::from_secs(60);
const DISK_USAGE_SCAN_TTL: Duration = Duration::from_secs(15);

type BuildCacheEntry = (Instant, Vec<crate::env::gc::BuildCacheCandidate>);
type BuildCacheMap = HashMap<Vec<PathBuf>, BuildCacheEntry>;

/// Scan host build-cache directories with a short process-local TTL cache so
/// repeated `/metrics` and snapshot calls avoid redundant full-tree `WalkDir` IO.
fn scan_build_caches_with_ttl(
    cache_roots: &[PathBuf],
    ttl: Duration,
) -> Vec<crate::env::gc::BuildCacheCandidate> {
    if cache_roots.is_empty() {
        return Vec::new();
    }

    let mut key: Vec<PathBuf> = cache_roots.to_vec();
    key.sort();
    key.dedup();

    static CACHE: OnceLock<Mutex<BuildCacheMap>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    if !ttl.is_zero() {
        if let Ok(guard) = cache.lock() {
            if let Some((captured_at, cached)) = guard.get(&key) {
                if captured_at.elapsed() < ttl {
                    return cached.clone();
                }
            }
        }
    }

    let cache_refs: Vec<&std::path::Path> = key.iter().map(|p| p.as_path()).collect();
    let fresh = crate::env::gc::HostGarbageCollector::scan_redundant_build_caches(&cache_refs);

    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 32 {
            guard.clear();
        }
        guard.insert(key, (Instant::now(), fresh.clone()));
    }

    fresh
}

/// Read max mounted non-virtual disk usage percentage with a short process-local
/// TTL cache to avoid repeated macOS `diskarbitrationd` IPC stalls under IO load.
fn max_disk_used_pct_with_ttl(ttl: Duration) -> f64 {
    static CACHE: OnceLock<Mutex<Option<(Instant, f64)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));

    if !ttl.is_zero() {
        if let Ok(guard) = cache.lock() {
            if let Some((captured_at, cached_pct)) = *guard {
                if captured_at.elapsed() < ttl {
                    return cached_pct;
                }
            }
        }
    }

    let disks = Disks::new_with_refreshed_list();
    let max_used_pct = disks
        .list()
        .iter()
        .filter(|d| {
            if d.total_space() == 0 {
                return false;
            }
            let fs = d.file_system().to_string_lossy().to_ascii_lowercase();
            let mp = d.mount_point().to_string_lossy();
            if mp.starts_with("/snap/") || mp.starts_with("/System/Volumes/VM") {
                return false;
            }
            !matches!(
                fs.as_str(),
                "squashfs"
                    | "overlay"
                    | "tmpfs"
                    | "devtmpfs"
                    | "devfs"
                    | "autofs"
                    | "iso9660"
                    | "cramfs"
                    | "erofs"
                    | "fuse.squashfuse"
            )
        })
        .map(|d| {
            let used = d.total_space().saturating_sub(d.available_space());
            (used as f64 / d.total_space() as f64) * 100.0
        })
        .fold(0.0_f64, f64::max);

    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), max_used_pct));
    }

    max_used_pct
}

use crate::audit::{AuditEventInput, AuditEvolutionAnalyzer, AuditLogger};
use crate::body::envelope::AutonomyEnvelope;
use crate::body::manifest::compute_body_id;
use crate::coordination::CoordinationEngine;
use crate::feedback::probes::FreshnessReconciler;
use crate::scanner::metadata::SecretRedactor;
use crate::storage::models::AuditQueryFilter;
use crate::storage::{Storage, StorageProvider};

/// 单维度生命体征
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VitalDimension {
    pub key: String,
    pub label: String,
    pub weight_pct: u8,
    pub score: f64,
    pub status: String,
    pub detail: String,
}

/// 五维综合生命体征评估结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeostasisVitals {
    pub body_id: String,
    pub overall_score: f64,
    pub status: String,
    pub dimensions: Vec<VitalDimension>,
    pub recommended_l1_actions: Vec<String>,
    pub assessed_at: String,
}

/// L1 稳态自愈执行报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeostasisHealReport {
    pub body_id: String,
    pub before_score: f64,
    pub after_score: f64,
    pub delta_score: f64,
    pub expired_locks_cleaned: usize,
    pub downgraded_leases: usize,
    pub reconciled_missing_assets: usize,
    pub pruned_ghost_nodes: usize,
    pub actions_executed: Vec<String>,
    pub envelope_level: String,
}

pub struct HomeostasisVitalsEngine;

impl HomeostasisVitalsEngine {
    fn status_from_score(score: f64) -> String {
        if score >= 85.0 {
            "healthy".to_string()
        } else if score >= 65.0 {
            "degraded".to_string()
        } else {
            "critical".to_string()
        }
    }

    /// 评估宿主机本体的五维稳态生命体征 (0..=100)
    pub fn assess(storage: &Storage) -> HomeostasisVitals {
        Self::assess_provider(storage.provider().as_ref())
    }

    /// 基于 `&dyn StorageProvider` 直接评估五维稳态生命体征 (供 DQ8 等借用路径免包装调用)
    pub fn assess_provider(storage: &dyn StorageProvider) -> HomeostasisVitals {
        let scan_dirs = if cfg!(test)
            && std::env::var_os("AGENT_BODY_CONFIG").is_none()
            && std::env::var_os("AGENT_BODY_WORKSPACE_BASE").is_none()
        {
            Vec::new()
        } else {
            crate::config::Config::load_effective_or_default().effective_build_cache_scan_dirs()
        };
        Self::assess_provider_with_cache_dirs(storage, &scan_dirs)
    }

    pub fn metabolic_cache_penalty(total_cache_mb: u64) -> f64 {
        if total_cache_mb >= 10240 {
            20.0
        } else if total_cache_mb >= 2048 {
            12.0
        } else if total_cache_mb > 512 {
            5.0
        } else {
            0.0
        }
    }

    /// 基于 `&dyn StorageProvider` 与显式构建缓存目录列表评估五维稳态生命体征
    pub fn assess_provider_with_cache_dirs(
        storage: &dyn StorageProvider,
        cache_roots: &[std::path::PathBuf],
    ) -> HomeostasisVitals {
        let body_id = compute_body_id();
        let assessed_at = Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        let mut recommended_l1_actions = Vec::new();

        // 1. 感官清晰度 (25%): 资产描述 + 向量回填 + 事实图谱项目连通度（SQL 精确计数，消除采样截断）
        let (
            total_assets,
            assets_with_desc,
            total_nodes,
            total_edges,
            proj_nodes_cnt,
            conn_proj_cnt,
        ) = match storage.vitals_snapshot_stats() {
            Ok((astats, gcounts)) => (
                astats.total_assets,
                astats.assets_with_description,
                gcounts.total_nodes,
                gcounts.total_edges,
                gcounts.project_nodes,
                gcounts.connected_project_nodes,
            ),
            _ => {
                let assets = storage.list_assets(2000).unwrap_or_default();
                let fact_nodes = storage.list_all_fact_nodes(2000).unwrap_or_default();
                let fact_edges = storage.list_all_fact_edges(4000).unwrap_or_default();
                let with_desc = assets
                    .iter()
                    .filter(|a| {
                        a.description
                            .as_deref()
                            .map(|s| !s.trim().is_empty())
                            .unwrap_or(false)
                    })
                    .count();
                let proj_nodes: Vec<&str> = fact_nodes
                    .iter()
                    .filter(|n| n.node_type == "project")
                    .map(|n| n.id.as_str())
                    .collect();
                let connected = proj_nodes
                    .iter()
                    .filter(|pid| {
                        fact_edges
                            .iter()
                            .any(|e| e.source_id == **pid || e.target_id == **pid)
                            || storage
                                .traverse_fact_graph(pid, 1)
                                .map(|sg| !sg.edges.is_empty())
                                .unwrap_or(false)
                    })
                    .count();
                (
                    assets.len(),
                    with_desc,
                    fact_nodes.len(),
                    fact_edges.len(),
                    proj_nodes.len(),
                    connected,
                )
            }
        };
        let sensory_score = if total_assets == 0 && total_nodes == 0 {
            70.0
        } else {
            let desc_pct = if total_assets == 0 {
                100.0
            } else {
                (assets_with_desc as f64 / total_assets as f64) * 100.0
            };
            let conn_pct = if proj_nodes_cnt == 0 {
                100.0
            } else {
                (conn_proj_cnt as f64 / proj_nodes_cnt as f64) * 100.0
            };
            ((desc_pct * 0.6 + conn_pct * 0.4) * 100.0).round() / 100.0
        };
        if total_assets == 0 && total_nodes == 0 {
            recommended_l1_actions.push("感官处于冷启动态，可按需运行 `agent-body asset scan .` 纳管当前仓库资产".to_string());
        } else if sensory_score < 75.0 {
            recommended_l1_actions.push("触发增量向量回填与 L2_STRUCTURAL 图谱上卷".to_string());
        }

        // 2. 反射灵敏度 (20%): 24h AOPCC 租约健康度与碰壁降级比例
        let audits_24h = storage
            .query_audit_events(&AuditQueryFilter {
                domain: Some("IN_AGENT".to_string()),
                window: Some("24h".to_string()),
                limit: 300,
                ..Default::default()
            })
            .unwrap_or_default();
        let reflex_audits: Vec<_> = audits_24h
            .iter()
            .filter(|a| a.category != "cli_command")
            .collect();
        let lease_misses = reflex_audits
            .iter()
            .filter(|a| a.category == "hook_post_recovery" || a.outcome == "failed")
            .count();
        let lease_hits = reflex_audits
            .iter()
            .filter(|a| a.category != "hook_post_recovery" && a.outcome == "success")
            .count();
        let reflex_samples = lease_hits + lease_misses;
        let reflex_score = if reflex_samples == 0 {
            100.0
        } else {
            (((lease_hits as f64 / reflex_samples as f64) * 100.0) * 100.0).round() / 100.0
        };
        if reflex_score < 75.0 {
            recommended_l1_actions.push("执行 lease_calibrate 收紧高频碰壁乐观租约".to_string());
        }

        // 3. 海马体纯净度 (20%): 记忆无明文凭据 + 接力胶囊无泄露 + 记忆矛盾状态
        let memories = storage.list_all_active_memories(500).unwrap_or_default();
        let checkpoints = storage.list_body_checkpoints(Some("active"), 50).unwrap_or_default();
        let total_mem_items = memories.len() + checkpoints.len();
        let memory_score = if total_mem_items == 0 {
            100.0
        } else {
            let mut clean = 0usize;
            for m in &memories {
                if SecretRedactor::redact_preserving_newlines(&m.content) == m.content {
                    clean += 1;
                }
            }
            for cp in &checkpoints {
                let raw = format!("{} {}", cp.goal_summary, cp.next_step_hint);
                if SecretRedactor::redact_single_line(&raw) == raw {
                    clean += 1;
                }
            }
            (((clean as f64 / total_mem_items as f64) * 100.0) * 100.0).round() / 100.0
        };
        if memory_score < 80.0 {
            recommended_l1_actions.push("执行 freshness_reconcile 与记忆冲突归档".to_string());
        }

        // 4. 代谢健康度 (20%): 磁盘余量（忽略只读/虚拟挂载点如 squashfs/overlay/tmpfs）+ 过期协作锁清理健康度
        let max_used_pct = max_disk_used_pct_with_ttl(DISK_USAGE_SCAN_TTL);
        let disk_score = if max_used_pct >= 95.0 {
            50.0
        } else if max_used_pct >= 90.0 {
            70.0
        } else {
            100.0
        };
        let expired_locks = storage.count_expired_coordination_locks().unwrap_or(0);
        let lock_penalty = (expired_locks as f64 * 5.0).min(30.0);
        let build_caches = scan_build_caches_with_ttl(cache_roots, BUILD_CACHE_SCAN_TTL);
        let total_cache_mb: u64 = build_caches.iter().map(|c| c.size_mb).sum();
        let largest_cache = build_caches.first();
        let cache_penalty = Self::metabolic_cache_penalty(total_cache_mb).min(25.0);
        let metabolic_score =
            ((disk_score - lock_penalty - cache_penalty).clamp(0.0, 100.0) * 100.0).round() / 100.0;
        if lock_penalty > 0.0 || disk_score < 100.0 {
            recommended_l1_actions.push("执行 expired_lock_gc 回收过期锁并检查 HostGC dry-run".to_string());
        }
        if let Some(top) = largest_cache.filter(|_| cache_penalty > 0.0) {
            recommended_l1_actions.push(format!(
                "工作区构建缓存合计 {} MB (最大: {}, {} MB)，建议运行 agent-body gc 只读巡检并按需清理",
                total_cache_mb, top.path, top.size_mb
            ));
        }

        // 5. 免疫可溯度 (15%): 双域审计 SHA-256 完整率与脱敏卫生
        let audits = storage
            .query_audit_events(&AuditQueryFilter {
                limit: 200,
                ..Default::default()
            })
            .unwrap_or_default();
        let immune_score = if audits.is_empty() {
            100.0
        } else {
            let valid = audits
                .iter()
                .filter(|a| {
                    (a.domain == "IN_AGENT" || a.domain == "OUT_OF_AGENT")
                        && a.evidence_sha256.len() == 64
                        && SecretRedactor::redact_single_line(&a.target_id) == a.target_id
                })
                .count();
            (((valid as f64 / audits.len() as f64) * 100.0) * 100.0).round() / 100.0
        };
        if immune_score < 85.0 {
            recommended_l1_actions.push("审计免疫可溯度偏低，检查双域脱敏与 SHA-256 留痕".to_string());
        }

        let drift_conflict_warns = audits
            .iter()
            .filter(|a| a.category == "drift_conflict" && a.outcome == "warn")
            .count();
        if drift_conflict_warns > 0 {
            recommended_l1_actions.push(format!(
                "检测到 {} 条 OUT_OF_AGENT 物理漂移冲突，建议核查活跃协作锁与交接胶囊状态",
                drift_conflict_warns
            ));
        }

        let overall_raw = sensory_score * 0.25
            + reflex_score * 0.20
            + memory_score * 0.20
            + metabolic_score * 0.20
            + immune_score * 0.15;
        let overall_score = (overall_raw * 100.0).round() / 100.0;

        let dimensions = vec![
            VitalDimension {
                key: "sensory_clarity".to_string(),
                label: "感官清晰度".to_string(),
                weight_pct: 25,
                score: sensory_score,
                status: Self::status_from_score(sensory_score),
                detail: format!("资产 {} 条 · 事实节点 {} · 事实边 {}", total_assets, total_nodes, total_edges),
            },
            VitalDimension {
                key: "reflex_accuracy".to_string(),
                label: "反射灵敏度".to_string(),
                weight_pct: 20,
                score: reflex_score,
                status: Self::status_from_score(reflex_score),
                detail: format!("24h 反射样本 {} 条 (命中 {} / 碰壁 {})", reflex_samples, lease_hits, lease_misses),
            },
            VitalDimension {
                key: "memory_purity".to_string(),
                label: "海马体纯净度".to_string(),
                weight_pct: 20,
                score: memory_score,
                status: Self::status_from_score(memory_score),
                detail: format!("记忆 {} 条 · 活跃胶囊 {} 个", memories.len(), checkpoints.len()),
            },
            VitalDimension {
                key: "metabolic_health".to_string(),
                label: "代谢健康度".to_string(),
                weight_pct: 20,
                score: metabolic_score,
                status: Self::status_from_score(metabolic_score),
                detail: match largest_cache.filter(|_| total_cache_mb > 0) {
                    Some(top) => format!(
                        "最高磁盘使用率 {:.1}% · 过期锁 {} 个 · 构建缓存 {} MB (最大: {})",
                        max_used_pct, expired_locks, total_cache_mb, top.path
                    ),
                    None => format!(
                        "最高磁盘使用率 {:.1}% · 过期锁 {} 个",
                        max_used_pct, expired_locks
                    ),
                },
            },
            VitalDimension {
                key: "immune_traceability".to_string(),
                label: "免疫可溯度".to_string(),
                weight_pct: 15,
                score: immune_score,
                status: Self::status_from_score(immune_score),
                detail: if drift_conflict_warns > 0 {
                    format!(
                        "抽检最近 {} 条双域审计流水 · 漂移冲突 {} 条",
                        audits.len(),
                        drift_conflict_warns
                    )
                } else {
                    format!("抽检最近 {} 条双域审计流水", audits.len())
                },
            },
        ];

        let status = if total_assets == 0
            && total_nodes == 0
            && memories.is_empty()
            && reflex_samples == 0
        {
            "warming_up".to_string()
        } else {
            Self::status_from_score(overall_score)
        };

        HomeostasisVitals {
            body_id,
            overall_score,
            status,
            dimensions,
            recommended_l1_actions,
            assessed_at,
        }
    }

    /// 严格在 `L1_AUTONOMIC` 包络内执行可逆稳态自愈反射（绝不物理删文件或改写代码）
    pub fn run_l1_autonomic_heal(storage: &Storage) -> Result<HomeostasisHealReport> {
        let decision = AutonomyEnvelope::evaluate("homeostasis_heal", None, false);
        if !decision.allowed {
            anyhow::bail!("自治包络拒绝稳态自愈: {}", decision.reason);
        }

        let before = Self::assess(storage);
        let mut actions_executed = Vec::new();

        // 1. 回收过期协作锁
        let coord = CoordinationEngine::new(storage.provider().clone());
        let expired_locks_cleaned = coord.gc_expired_locks().unwrap_or(0);
        if expired_locks_cleaned > 0 {
            actions_executed.push(format!("expired_lock_gc: 清理 {} 个过期锁", expired_locks_cleaned));
        }

        // 2. 审计驱动 AOPCC 租约校准
        let evo = AuditEvolutionAnalyzer::run_evolution_cycle(storage, None, false, 3)?;
        let downgraded_leases = evo.downgraded_targets.len();
        if downgraded_leases > 0 || !evo.rehabilitated_targets.is_empty() {
            actions_executed.push(format!(
                "lease_calibrate: 降级 {} / 康复 {} 个租约目标",
                downgraded_leases,
                evo.rehabilitated_targets.len()
            ));
        }

        // 3. 新鲜度现实对账（写穿失效、剪枝幽灵节点、归档重复记忆）
        let rec = FreshnessReconciler::reconcile(storage)?;
        if rec.missing_assets_marked > 0
            || rec.ghost_fact_nodes_pruned > 0
            || rec.duplicate_memories_archived > 0
        {
            actions_executed.push(format!(
                "freshness_reconcile: missing={}, ghosts={}, dup_mems={}",
                rec.missing_assets_marked,
                rec.ghost_fact_nodes_pruned,
                rec.duplicate_memories_archived
            ));
        }

        // 4. 抗熵增 6 维只读体检联动（严格只读，绝不自动调用 repair）
        if let Ok(ae) = crate::feedback::anti_entropy::AntiEntropyEngine::audit(storage) {
            if ae.total_defects > 0 {
                let zombie_count = ae
                    .dimensions
                    .iter()
                    .find(|d| d.key == "catalog_liveness")
                    .map(|d| d.defect_count)
                    .unwrap_or(0);
                let fts_mismatch = ae.fts_details.iter().filter(|d| !d.consistent).count();
                actions_executed.push(format!(
                    "anti_entropy_audit: health={:.1}/100 defects={} zombies={} fts_mismatch={} (只读体检，可按需运行 `agent-body feedback anti-entropy --repair`)",
                    ae.health_score,
                    ae.total_defects,
                    zombie_count,
                    fts_mismatch,
                ));
            }
        }

        let after = Self::assess(storage);
        let delta_score = ((after.overall_score - before.overall_score) * 100.0).round() / 100.0;

        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::out_of_agent(
                "governance_engine",
                "body",
                "homeostasis",
                "l1_autonomic_heal",
            )
            .with_target("body", &before.body_id)
            .with_concurrency_mode("L1_AUTONOMIC")
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "before_score": before.overall_score,
                "after_score": after.overall_score,
                "delta_score": delta_score,
                "expired_locks_cleaned": expired_locks_cleaned,
                "downgraded_leases": downgraded_leases,
                "ghost_fact_nodes_pruned": rec.ghost_fact_nodes_pruned,
                "actions": actions_executed,
            })),
        );

        Ok(HomeostasisHealReport {
            body_id: before.body_id,
            before_score: before.overall_score,
            after_score: after.overall_score,
            delta_score,
            expired_locks_cleaned,
            downgraded_leases,
            reconciled_missing_assets: rec.missing_assets_marked,
            pruned_ghost_nodes: rec.ghost_fact_nodes_pruned,
            actions_executed,
            envelope_level: decision.level_code,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::CoordinationLock;

    #[test]
    fn test_vitals_assess_and_l1_heal_recovers_expired_locks() {
        let storage = Storage::open_in_memory().expect("open");
        // 注入一条已过期协作锁拉低代谢分
        let expired_at = (chrono::Utc::now() - chrono::Duration::seconds(300)).to_rfc3339();
        let acquired_at = (chrono::Utc::now() - chrono::Duration::seconds(600)).to_rfc3339();
        storage
            .insert_coordination_lock(&CoordinationLock {
                lock_id: "lock-expired-body-test".to_string(),
                resource_type: "port".to_string(),
                resource_id: "9999".to_string(),
                scope: "exclusive".to_string(),
                holder_agent: "dead-brain".to_string(),
                holder_pid: None,
                acquired_at,
                expires_at: expired_at,
                metadata: None,
            })
            .expect("insert expired lock");

        let before = HomeostasisVitalsEngine::assess(&storage);
        assert_eq!(before.dimensions.len(), 5);
        assert!(before.overall_score <= 100.0);
        let meta_dim = before
            .dimensions
            .iter()
            .find(|d| d.key == "metabolic_health")
            .expect("metabolic_health");
        assert!(
            meta_dim.detail.contains("过期锁 1 个"),
            "必须精准检测出 1 把过期协作锁，实测: {}",
            meta_dim.detail
        );
        assert!(meta_dim.score <= 95.0, "过期锁必须扣减代谢健康分");

        let heal = HomeostasisVitalsEngine::run_l1_autonomic_heal(&storage).expect("heal");
        assert_eq!(heal.envelope_level, "L1_AUTONOMIC");
        assert_eq!(heal.expired_locks_cleaned, 1);
        assert!(heal.after_score >= heal.before_score);
        let after = HomeostasisVitalsEngine::assess(&storage);
        let after_meta = after
            .dimensions
            .iter()
            .find(|d| d.key == "metabolic_health")
            .expect("metabolic_health");
        assert!(after_meta.detail.contains("过期锁 0 个"));
    }

    #[test]
    fn test_vitals_sensory_clarity_checks_project_edges_without_truncation() {
        let storage = Storage::open_in_memory().expect("open");
        storage
            .upsert_fact_node(&crate::storage::models::FactNodeRecord {
                id: "project:alpha".to_string(),
                node_type: "project".to_string(),
                name: "alpha".to_string(),
                label: "alpha".to_string(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .expect("upsert proj");
        storage
            .upsert_fact_node(&crate::storage::models::FactNodeRecord {
                id: "term:sqlite".to_string(),
                node_type: "domain_term".to_string(),
                name: "sqlite".to_string(),
                label: "sqlite".to_string(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .expect("upsert term");
        storage
            .upsert_fact_edge(&crate::storage::models::FactEdgeRecord::new_explicit(
                "project:alpha".to_string(),
                "term:sqlite".to_string(),
                "depends_on".to_string(),
                serde_json::json!({}),
                0.9,
            ))
            .expect("upsert edge");

        let rep = HomeostasisVitalsEngine::assess(&storage);
        let sensory = rep
            .dimensions
            .iter()
            .find(|d| d.key == "sensory_clarity")
            .expect("sensory_clarity");
        assert!(
            sensory.score >= 85.0,
            "project:alpha 已连通时感官清晰度应 >= 85.0，实测: {} ({})",
            sensory.score,
            sensory.detail
        );

        let empty_storage = Storage::open_in_memory().expect("open empty");
        let empty_rep = HomeostasisVitalsEngine::assess(&empty_storage);
        let empty_sensory = empty_rep
            .dimensions
            .iter()
            .find(|d| d.key == "sensory_clarity")
            .expect("sensory_clarity");
        assert_eq!(empty_sensory.score, 70.0);
        assert_eq!(empty_sensory.status, "degraded");
        assert_eq!(empty_rep.status, "warming_up");
    }

    #[test]
    fn test_vitals_metabolic_health_scans_and_penalizes_oversized_build_cache() {
        let dir = tempfile::tempdir().expect("tempdir");
        let small_target = dir.path().join("alpha-proj").join("target");
        let big_target = dir.path().join("beta-proj").join("target");
        std::fs::create_dir_all(&small_target).expect("mkdir small");
        std::fs::create_dir_all(&big_target).expect("mkdir big");

        let small_file = small_target.join("small.bin");
        let big_file = big_target.join("big.bin");
        std::fs::File::create(&small_file)
            .expect("open small")
            .set_len(10 * 1024 * 1024)
            .expect("len small");
        std::fs::File::create(&big_file)
            .expect("open big")
            .set_len(600 * 1024 * 1024)
            .expect("len big");

        let caches = crate::env::gc::HostGarbageCollector::scan_redundant_build_caches(&[dir.path()]);
        assert_eq!(caches.len(), 2);
        assert_eq!(caches[0].path, big_target.to_string_lossy());
        assert!(caches[0].size_mb >= caches[1].size_mb);
        assert!(big_file.exists(), "巡检只读，绝不得删除构建产物");

        let storage = Storage::open_in_memory().expect("open");
        let vitals = HomeostasisVitalsEngine::assess_provider_with_cache_dirs(
            storage.provider().as_ref(),
            &[dir.path().to_path_buf()],
        );
        let meta = vitals
            .dimensions
            .iter()
            .find(|d| d.key == "metabolic_health")
            .expect("metabolic_health");
        assert!(meta.score < 100.0, "构建缓存 > 512MB 时必须扣分");
        assert!(
            meta.detail.contains(&*big_target.to_string_lossy()),
            "detail 应披露最大构建缓存路径: {}",
            meta.detail
        );
        assert_eq!(HomeostasisVitalsEngine::metabolic_cache_penalty(600), 5.0);
        assert_eq!(HomeostasisVitalsEngine::metabolic_cache_penalty(2500), 12.0);
        assert_eq!(HomeostasisVitalsEngine::metabolic_cache_penalty(24000), 20.0);

        // Verify 60s TTL cache hit & Duration::ZERO bypass
        std::fs::remove_file(&small_file).expect("remove small");
        let cached = scan_build_caches_with_ttl(
            &[dir.path().to_path_buf()],
            Duration::from_secs(60),
        );
        let cached_small = cached
            .iter()
            .find(|c| c.path == small_target.to_string_lossy())
            .expect("cached small target");
        assert_eq!(cached_small.size_mb, 10, "TTL window must return cached scan result");

        let refreshed = scan_build_caches_with_ttl(&[dir.path().to_path_buf()], Duration::ZERO);
        let refreshed_small = refreshed
            .iter()
            .find(|c| c.path == small_target.to_string_lossy())
            .expect("refreshed small target");
        assert_eq!(refreshed_small.size_mb, 0, "Duration::ZERO must bypass TTL cache");
    }

    #[test]
    fn test_vitals_exact_counts_beyond_2000_assets() {
        let storage = Storage::open_in_memory().expect("open");
        for i in 0..2050 {
            let rec = crate::storage::models::AssetRecord {
                id: format!("asset-bulk-{}", i),
                path: format!("/tmp/bulk_repo/file_{}.rs", i),
                asset_type: "script".to_string(),
                owner: "user:local".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "deep".to_string(),
                description: if i % 2 == 0 {
                    Some("documented".to_string())
                } else {
                    None
                },
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(128),
                file_count: Some(1),
                tags: Vec::new(),
                status: "active".to_string(),
            };
            storage.upsert_asset(&rec).expect("upsert asset");
        }

        let stats = storage.asset_vitals_stats().expect("asset_vitals_stats");
        assert_eq!(stats.total_assets, 2050);
        assert_eq!(stats.assets_with_description, 1025);

        let rep = HomeostasisVitalsEngine::assess(&storage);
        let sensory = rep
            .dimensions
            .iter()
            .find(|d| d.key == "sensory_clarity")
            .expect("sensory_clarity");
        assert!(
            sensory.detail.contains("资产 2050 条"),
            "超过 2000 条资产时不得再采样截断为 2000，实测: {}",
            sensory.detail
        );
    }

    #[test]
    fn test_vitals_ignores_cli_validation_failures_in_reflex_accuracy() {
        let storage = Storage::open_in_memory().expect("open");
        crate::audit::AuditLogger::record_best_effort(
            &storage,
            crate::audit::AuditEventInput::in_agent("cli", "cli_command", "memory")
                .with_target("command", "memory")
                .with_outcome("failed"),
        );
        let rep = HomeostasisVitalsEngine::assess(&storage);
        let reflex = rep
            .dimensions
            .iter()
            .find(|d| d.key == "reflex_accuracy")
            .expect("reflex_accuracy");
        assert_eq!(reflex.score, 100.0);
        assert!(reflex.detail.contains("24h 反射样本 0 条"));
    }

    #[test]
    fn test_disk_usage_ttl_cache_returns_valid_percentage() {
        let fresh = max_disk_used_pct_with_ttl(Duration::ZERO);
        assert!(fresh.is_finite() && (0.0..=100.0).contains(&fresh));
        let cached = max_disk_used_pct_with_ttl(Duration::from_secs(15));
        assert!(cached.is_finite() && (0.0..=100.0).contains(&cached));
    }

    #[test]
    fn test_vitals_detects_drift_conflict_warns_without_changing_immune_score() {
        let storage = Storage::open_in_memory().expect("open");
        let baseline = HomeostasisVitalsEngine::assess(&storage);
        let base_immune = baseline
            .dimensions
            .iter()
            .find(|d| d.key == "immune_traceability")
            .expect("immune_traceability");
        assert!(!base_immune.detail.contains("漂移冲突"));
        assert!(!baseline
            .recommended_l1_actions
            .iter()
            .any(|a| a.contains("物理漂移冲突")));

        // 注入 1 条 OUT_OF_AGENT drift_conflict warn 审计记录
        AuditLogger::record_best_effort(
            &storage,
            AuditEventInput::out_of_agent(
                "watcher_inotify",
                "watcher",
                "drift_conflict",
                "out_of_agent_drift_conflict",
            )
            .with_target("file", "/tmp/conflict_demo.rs")
            .with_outcome("warn"),
        );

        let after = HomeostasisVitalsEngine::assess(&storage);
        let after_immune = after
            .dimensions
            .iter()
            .find(|d| d.key == "immune_traceability")
            .expect("immune_traceability");
        assert_eq!(after_immune.score, base_immune.score);
        assert!(
            after_immune.detail.contains(" · 漂移冲突 1 条"),
            "detail 应精准包含漂移冲突 1 条，实测: {}",
            after_immune.detail
        );
        assert!(
            after
                .recommended_l1_actions
                .iter()
                .any(|a| a.contains("检测到 1 条 OUT_OF_AGENT 物理漂移冲突")),
            "recommended_l1_actions 应包含漂移冲突建议，实测: {:?}",
            after.recommended_l1_actions
        );
    }

    #[test]
    fn test_l1_heal_reports_anti_entropy_audit_read_only() {
        let storage = Storage::open_in_memory().expect("open");
        let orphan_path = "/tmp/vitals_ae_orphan_segment.md".to_string();
        storage
            .replace_asset_segments(
                &orphan_path,
                &[crate::storage::models::AssetSegmentRecord {
                    id: "seg-vitals-orphan-1".to_string(),
                    asset_path: orphan_path.clone(),
                    segment_index: 0,
                    segment_kind: "paragraph".to_string(),
                    locator: "L1-L1".to_string(),
                    title: Some("orphan".to_string()),
                    content_text: "orphan segment body for vitals read-only audit".to_string(),
                    semantic_summary: "orphan".to_string(),
                    entities_json: "[]".to_string(),
                    modality: "text".to_string(),
                    extraction_tier: "L1".to_string(),
                    content_sha256: "abc".to_string(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed orphan segment");

        let heal = HomeostasisVitalsEngine::run_l1_autonomic_heal(&storage).expect("heal");
        assert!(
            heal.actions_executed
                .iter()
                .any(|a| a.starts_with("anti_entropy_audit:") && a.contains("defects=")),
            "actions_executed 应包含只读 anti_entropy_audit 条目，实测: {:?}",
            heal.actions_executed
        );

        let remaining = storage
            .list_asset_segments(&orphan_path, 10)
            .expect("list_asset_segments");
        assert_eq!(
            remaining.len(),
            1,
            "run_l1_autonomic_heal 必须保持严格只读诊断，绝不得删除孤儿切片"
        );
    }
}
