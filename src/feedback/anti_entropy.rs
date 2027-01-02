//! 活的元数据：抗熵增引擎与自纠错闭环（6 维健康分量化 + 确定性安全自愈）
//!
//! 0 新 DB 表、0 新 SPI 方法；所有修复绝不物理删除任何磁盘文件。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::scanner::asset_search::{
    compute_bounded_file_sha256, is_virtual_or_non_local_path, mark_asset_missing_and_clean,
    refresh_asset_from_disk, DEFAULT_STAT_REFRESH_MAX_BYTES,
};
use crate::scanner::redactor::SecretRedactor;
#[cfg(test)]
use crate::storage::models::AssetRecord;
use crate::storage::models::{LinkRecord, McpCatalogRecord, SkillCatalogRecord};
use super::anti_entropy_ops::build_report;
use super::probes::is_ephemeral_db_sidecar_path;
use crate::storage::Storage;

pub(super) const MAX_SAMPLE_ITEMS: usize = 8;
const MAX_MISSING_SEG_REPAIR_BATCH: usize = 200;
pub(super) const STALE_VERIFY_DAYS: i64 = 90;
const MIN_CONTENT_LEN_FOR_SEGMENT_CHECK: usize = 64;

const FTS_TABLE_PAIRS: &[(&str, &str)] = &[
    ("memories", "memories_fts"),
    ("assets", "assets_fts"),
    ("assets", "assets_trigram_fts"),
    ("skills_catalog", "skills_catalog_fts"),
    ("external_services", "external_services_fts"),
    ("asset_segments", "asset_segments_fts"),
];

/// 单维度熵增评估明细
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntropyDimensionReport {
    pub key: String,
    pub label: String,
    pub max_penalty: f64,
    pub defect_count: usize,
    pub penalty: f64,
    pub skipped: bool,
    pub detail: String,
    pub sample_items: Vec<String>,
    pub recommendation: String,
}

/// FTS5 虚表与基表一致性明细（SQLite）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FtsConsistencyDetail {
    pub base_table: String,
    pub fts_table: String,
    pub base_count: i64,
    pub fts_count: i64,
    pub consistent: bool,
}

/// 抗熵增 6 维综合健康报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntiEntropyReport {
    pub timestamp: String,
    pub storage_provider: String,
    pub health_score: f64,
    pub status: String,
    pub total_defects: usize,
    pub dimensions: Vec<EntropyDimensionReport>,
    pub fts_details: Vec<FtsConsistencyDetail>,
    pub elapsed_us: u128,
}

/// 确定性修复报告（支持 dry_run 零写入预览）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntiEntropyRepairReport {
    pub dry_run: bool,
    pub before_health_score: f64,
    pub after_health_score: f64,
    pub delta_score: f64,
    pub missing_assets_marked: usize,
    pub drifted_assets_refreshed: usize,
    pub missing_segment_assets_refreshed: usize,
    pub orphan_segments_deleted: usize,
    pub dangling_links_deleted: usize,
    pub zombie_skills_marked: usize,
    pub zombie_mcps_marked: usize,
    pub zombie_artifacts_marked: usize,
    pub expired_memories_archived: usize,
    pub fts_tables_rebuilt: Vec<String>,
    pub planned_actions: Vec<String>,
    pub warnings: Vec<String>,
    pub elapsed_us: u128,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_repair_branch_id: Option<String>,
}

#[derive(Default)]
pub(super) struct AuditFindings {
    pub(super) missing_assets: Vec<String>,
    pub(super) drifted_assets: Vec<String>,
    pub(super) orphan_segment_paths: Vec<String>,
    pub(super) orphan_segment_count: usize,
    pub(super) missing_segment_assets: Vec<String>,
    pub(super) dangling_links: Vec<LinkRecord>,
    pub(super) zombie_skills: Vec<SkillCatalogRecord>,
    pub(super) zombie_mcps: Vec<McpCatalogRecord>,
    pub(super) zombie_artifact_ids: Vec<(String, String, serde_json::Value)>,
    pub(super) expired_memory_ids: Vec<String>,
    pub(super) stale_unverified_memory_ids: Vec<String>,
    pub(super) demoted_memory_ids: Vec<String>,
    pub(super) fts_details: Vec<FtsConsistencyDetail>,
    pub(super) mismatched_fts: Vec<String>,
    pub(super) sqlite_skipped: bool,
}

pub struct AntiEntropyEngine;

impl AntiEntropyEngine {
    /// 执行 6 维抗熵增只读体检，返回 0..=100 综合健康分与各维度明细。
    pub fn audit(storage: &Storage) -> Result<AntiEntropyReport> {
        Self::audit_with_options(storage, false)
    }

    /// 紧随 `FreshnessReconciler::reconcile` 后执行抗熵增审计，跳过重复的磁盘文件 stat 遍历。
    pub fn audit_after_reconcile(storage: &Storage) -> Result<AntiEntropyReport> {
        Self::audit_with_options(storage, true)
    }

    fn audit_with_options(storage: &Storage, skip_asset_fs_walk: bool) -> Result<AntiEntropyReport> {
        let t0 = Instant::now();
        let findings = collect_findings_with_options(storage, skip_asset_fs_walk)?;
        let report = build_report(storage.provider_name(), &findings, t0.elapsed().as_micros());
        Ok(report)
    }

    /// 执行确定性自纠错闭环（`dry_run=true` 零写入；`dry_run=false` 绝不删除任何磁盘文件）。
    pub fn repair(storage: &Storage, dry_run: bool) -> Result<AntiEntropyRepairReport> {
        let t0 = Instant::now();
        let findings = collect_findings_with_options(storage, false)?;
        let before = build_report(storage.provider_name(), &findings, 0);

        let mut rep = AntiEntropyRepairReport {
            dry_run,
            before_health_score: before.health_score,
            after_health_score: before.health_score,
            delta_score: 0.0,
            missing_assets_marked: 0,
            drifted_assets_refreshed: 0,
            missing_segment_assets_refreshed: 0,
            orphan_segments_deleted: 0,
            dangling_links_deleted: 0,
            zombie_skills_marked: 0,
            zombie_mcps_marked: 0,
            zombie_artifacts_marked: 0,
            expired_memories_archived: 0,
            fts_tables_rebuilt: Vec::new(),
            planned_actions: Vec::new(),
            warnings: Vec::new(),
            elapsed_us: 0,
            pre_repair_branch_id: None,
        };

        if !findings.missing_assets.is_empty() {
            rep.planned_actions.push(format!(
                "标记 {} 个缺失资产为 missing 并级联清理关联切片/自动边/事实节点",
                findings.missing_assets.len()
            ));
        }
        if !findings.drifted_assets.is_empty() {
            rep.planned_actions.push(format!(
                "刷新 {} 个漂移资产的 content_text、content_sha256 与 asset_segments",
                findings.drifted_assets.len()
            ));
        }
        if findings.orphan_segment_count > 0 {
            rep.planned_actions.push(format!(
                "删除 {} 条孤儿 asset_segments 记录",
                findings.orphan_segment_count
            ));
        }
        if !findings.missing_segment_assets.is_empty() {
            let batch = findings
                .missing_segment_assets
                .len()
                .min(MAX_MISSING_SEG_REPAIR_BATCH);
            rep.planned_actions.push(format!(
                "回填 {} 个活跃资产缺失的语义切片（总数 {}）",
                batch,
                findings.missing_segment_assets.len()
            ));
        }
        if !findings.dangling_links.is_empty() {
            rep.planned_actions.push(format!(
                "清理 {} 条指向缺失资产的悬空 asset_links",
                findings.dangling_links.len()
            ));
        }
        if !findings.zombie_skills.is_empty() {
            rep.planned_actions.push(format!(
                "标记 {} 个僵尸 skills_catalog 条目为 missing（不删除磁盘文件）",
                findings.zombie_skills.len()
            ));
        }
        if !findings.zombie_mcps.is_empty() {
            rep.planned_actions.push(format!(
                "标记 {} 个僵尸 mcp_catalog 条目为 missing（不删除磁盘文件）",
                findings.zombie_mcps.len()
            ));
        }
        if !findings.zombie_artifact_ids.is_empty() {
            rep.planned_actions.push(format!(
                "标记 {} 个僵尸 agent_artifacts 条目为 missing（不删除磁盘文件）",
                findings.zombie_artifact_ids.len()
            ));
        }
        if !findings.expired_memory_ids.is_empty() {
            rep.planned_actions.push(format!(
                "归档 {} 条 TTL 已过期的活跃记忆",
                findings.expired_memory_ids.len()
            ));
        }
        if !findings.mismatched_fts.is_empty() {
            rep.planned_actions.push(format!(
                "重建 {} 张不一致的 SQLite FTS5 虚表: {}",
                findings.mismatched_fts.len(),
                findings.mismatched_fts.join(", ")
            ));
        }

        if dry_run {
            rep.elapsed_us = t0.elapsed().as_micros();
            return Ok(rep);
        }

        // 0. 正式写入前自动生成 CoW 状态分支快照（仅当存在可执行 L1 动作且为文件型 SQLite；fail-safe 不阻断零破坏修复）
        if !rep.planned_actions.is_empty() {
            match crate::storage::state_branch::StateBranchManager::create_pre_mutation_branch(
                storage,
                "anti-entropy-repair",
                24 * 3600,
            ) {
                Ok(Some(meta)) => {
                    rep.pre_repair_branch_id = Some(meta.branch_id.clone());
                    rep.planned_actions.push(format!(
                        "已创建修复前 CoW 状态分支快照: {} (TTL 24h)",
                        meta.branch_id
                    ));
                }
                Ok(None) => {}
                Err(e) => {
                    rep.warnings.push(redact_msg(&format!(
                        "创建修复前 CoW 状态分支失败（继续执行零破坏修复）: {}",
                        e
                    )));
                }
            }
        }

        let default_owner = crate::config::Config::load_effective_or_default().effective_default_owner();

        // 1. 缺失资产标记 missing 并级联清理切片/边/节点
        for path in &findings.missing_assets {
            match mark_asset_missing_and_clean(storage.provider().as_ref(), path) {
                Ok(true) => rep.missing_assets_marked += 1,
                Ok(false) => {}
                Err(e) => rep.warnings.push(redact_msg(&format!(
                    "标记缺失资产失败 ({}): {}",
                    path, e
                ))),
            }
        }

        // 2. 漂移资产刷新正文、SHA-256 与语义切片
        for path in &findings.drifted_assets {
            match refresh_asset_from_disk(
                storage.provider().as_ref(),
                path,
                &default_owner,
                None,
                DEFAULT_STAT_REFRESH_MAX_BYTES,
            ) {
                Ok(Some(_)) => rep.drifted_assets_refreshed += 1,
                Ok(None) => {
                    match super::anti_entropy_ops::sync_oversized_drifted_asset_stat(
                        storage,
                        path,
                        DEFAULT_STAT_REFRESH_MAX_BYTES,
                    ) {
                        Ok(true) => rep.drifted_assets_refreshed += 1,
                        Ok(false) => {}
                        Err(e) => rep.warnings.push(redact_msg(&format!(
                            "同步超大漂移资产元数据失败 ({}): {}",
                            path, e
                        ))),
                    }
                }
                Err(e) => rep.warnings.push(redact_msg(&format!(
                    "刷新漂移资产失败 ({}): {}",
                    path, e
                ))),
            }
        }

        // 3. 删除孤儿 asset_segments
        rep.orphan_segments_deleted = delete_orphan_segments(storage, &findings.orphan_segment_paths, &mut rep.warnings);

        // 4. 补抽缺失切片的活跃深扫文件（有界批处理）
        for path in findings
            .missing_segment_assets
            .iter()
            .take(MAX_MISSING_SEG_REPAIR_BATCH)
        {
            match refresh_asset_from_disk(
                storage.provider().as_ref(),
                path,
                &default_owner,
                None,
                DEFAULT_STAT_REFRESH_MAX_BYTES,
            ) {
                Ok(Some(_)) => rep.missing_segment_assets_refreshed += 1,
                Ok(None) => {}
                Err(e) => rep.warnings.push(redact_msg(&format!(
                    "补抽资产切片失败 ({}): {}",
                    path, e
                ))),
            }
        }

        // 5. 清理悬空 asset_links
        for link in &findings.dangling_links {
            if let Some(link_id) = link.id {
                match storage.delete_link(link_id) {
                    Ok(()) => rep.dangling_links_deleted += 1,
                    Err(e) => rep.warnings.push(redact_msg(&format!(
                        "清理悬空链接失败 (id={}): {}",
                        link_id, e
                    ))),
                }
            }
        }

        // 6. 标记僵尸 skills_catalog（绝不删除磁盘文件）
        for skill in &findings.zombie_skills {
            let mut updated = skill.clone();
            updated.status = "missing".to_string();
            match storage.upsert_skill_catalog(&updated) {
                Ok(()) => rep.zombie_skills_marked += 1,
                Err(e) => rep.warnings.push(redact_msg(&format!(
                    "标记僵尸 Skill 失败 ({}): {}",
                    skill.skill_name, e
                ))),
            }
        }

        // 7. 标记僵尸 mcp_catalog（绝不删除磁盘文件）
        for mcp in &findings.zombie_mcps {
            let mut updated = mcp.clone();
            updated.status = "missing".to_string();
            match storage.upsert_mcp_catalog(&updated) {
                Ok(()) => rep.zombie_mcps_marked += 1,
                Err(e) => rep.warnings.push(redact_msg(&format!(
                    "标记僵尸 MCP 失败 ({}): {}",
                    mcp.server_name, e
                ))),
            }
        }

        // 8. 标记僵尸 agent_artifacts（绝不删除磁盘文件）
        for (id, location, meta) in &findings.zombie_artifact_ids {
            match storage.set_agent_artifact_canonical_state(id, false, "missing", meta) {
                Ok(true) => rep.zombie_artifacts_marked += 1,
                Ok(false) => {}
                Err(e) => rep.warnings.push(redact_msg(&format!(
                    "标记僵尸 Artifact 失败 ({}): {}",
                    location, e
                ))),
            }
        }

        // 9. 归档 TTL 过期记忆
        match storage.archive_expired_memories() {
            Ok(cnt) => rep.expired_memories_archived = cnt,
            Err(e) => rep
                .warnings
                .push(redact_msg(&format!("批量归档过期记忆失败: {}", e))),
        }
        // 兜底：逐条处理已被识别但仍未被 SQL 函数命中的 RFC3339 过期记忆
        for mem_id in &findings.expired_memory_ids {
            if let Ok(Some(m)) = storage.get_memory_by_id(mem_id) {
                if m.status == "active" {
                    if let Ok(n) = storage.update_memory_status(mem_id, "archived") {
                        rep.expired_memories_archived += n;
                    }
                }
            }
        }

        // 10. 重建 SQLite FTS5 虚表
        if !findings.mismatched_fts.is_empty() {
            rebuild_sqlite_fts(storage, &findings.mismatched_fts, &mut rep.fts_tables_rebuilt, &mut rep.warnings);
        }

        let after_findings = collect_findings_with_options(storage, false)?;
        let after = build_report(storage.provider_name(), &after_findings, 0);
        rep.after_health_score = after.health_score;
        rep.delta_score = ((rep.after_health_score - rep.before_health_score) * 100.0).round() / 100.0;
        rep.elapsed_us = t0.elapsed().as_micros();

        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::out_of_agent(
                "anti_entropy",
                "feedback",
                "anti_entropy_repair",
                "repair",
            )
            .with_target("host", "body.db")
            .with_outcome("success")
            .with_elapsed_us(rep.elapsed_us as i64)
            .with_delta(serde_json::json!({
                "before_health_score": rep.before_health_score,
                "after_health_score": rep.after_health_score,
                "delta_score": rep.delta_score,
                "missing_assets_marked": rep.missing_assets_marked,
                "drifted_assets_refreshed": rep.drifted_assets_refreshed,
                "missing_segment_assets_refreshed": rep.missing_segment_assets_refreshed,
                "orphan_segments_deleted": rep.orphan_segments_deleted,
                "dangling_links_deleted": rep.dangling_links_deleted,
                "zombie_skills_marked": rep.zombie_skills_marked,
                "zombie_mcps_marked": rep.zombie_mcps_marked,
                "zombie_artifacts_marked": rep.zombie_artifacts_marked,
                "expired_memories_archived": rep.expired_memories_archived,
                "fts_tables_rebuilt": rep.fts_tables_rebuilt,
            })),
        );

        Ok(rep)
    }
}

pub(super) fn redact_msg(raw: &str) -> String {
    SecretRedactor::redact(raw)
}

fn is_skipped_virtual_path(path: &str) -> bool {
    let p = path.trim();
    p.is_empty()
        || p.starts_with("bench:")
        || p.starts_with("demo:")
        || is_virtual_or_non_local_path(p)
}

pub(super) fn is_optionally_segmentable_media_ext(path: &str) -> bool {
    const EXTS: &[&str] = &[
        "svg", "png", "jpg", "jpeg", "gif", "webp", "ico",
        "mp3", "mp4", "wav", "flac", "ogg", "m4a", "mov", "mkv", "avi", "webm",
    ];
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    EXTS.iter().any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

#[cfg(test)]
pub(super) fn asset_needs_refresh(asset: &AssetRecord, path: &Path) -> bool {
    if is_ephemeral_db_sidecar_path(&asset.path) {
        return false;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let db_mtime_secs = asset.desc_kv.get("mtime_secs").and_then(|v| v.as_u64());
    let db_mtime_nanos = asset
        .desc_kv
        .get("mtime_nanos")
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let db_sha256 = asset
        .desc_kv
        .get("content_sha256")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    entry_needs_refresh_with_meta(
        asset.size_bytes,
        db_mtime_secs,
        db_mtime_nanos,
        db_sha256,
        path,
        &meta,
    )
}

fn entry_needs_refresh_with_meta(
    size_bytes: Option<i64>,
    db_mtime_secs: Option<u64>,
    db_mtime_nanos: Option<u32>,
    db_sha256: Option<&str>,
    path: &Path,
    meta: &std::fs::Metadata,
) -> bool {
    let disk_size = meta.len() as i64;
    let size_drifted = size_bytes.is_some_and(|s| s != disk_size);
    let disk_mtime_pair = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()));
    let mtime_drifted = match (db_mtime_secs, disk_mtime_pair) {
        (Some(old_s), Some((new_s, new_ns))) => {
            new_s != old_s || db_mtime_nanos.is_some_and(|old_ns| old_ns != new_ns)
        }
        _ => false,
    };
    if size_drifted || mtime_drifted {
        return true;
    }
    if db_mtime_secs.is_some() && db_sha256.is_some() {
        return false;
    }
    if let Some(old_sha) = db_sha256 {
        if let Some(disk_sha) = compute_bounded_file_sha256(path, DEFAULT_STAT_REFRESH_MAX_BYTES) {
            if disk_sha != old_sha {
                return true;
            }
        }
    }
    false
}

/// 从 `mcp_catalog.command_or_url` 提取需要校验存在性的本地绝对路径（跳过 URL 与裸命令名）。
pub(super) fn extract_missing_mcp_local_path(transport: &str, command_or_url: &str) -> Option<String> {
    let raw = command_or_url.trim();
    if raw.is_empty()
        || raw.starts_with("bench:")
        || raw.starts_with("demo:")
        || transport.eq_ignore_ascii_case("http")
        || transport.eq_ignore_ascii_case("sse")
        || transport.eq_ignore_ascii_case("streamable_http")
        || raw.contains("://")
    {
        return None;
    }
    for (idx, tok) in raw.split_whitespace().enumerate() {
        let cleaned = tok.trim_matches(|c| matches!(c, '"' | '\''));
        if !cleaned.starts_with('/') || cleaned.len() <= 1 || cleaned.starts_with("//") {
            continue;
        }
        let looks_like_script_or_bin = idx == 0
            || cleaned.matches('/').count() >= 2
            || cleaned.contains('.');
        if looks_like_script_or_bin && !Path::new(cleaned).exists() {
            return Some(cleaned.to_string());
        }
    }
    None
}

struct AntiEntropyAssetEntry {
    path: String,
    status: String,
    scan_tier: String,
    size_bytes: Option<i64>,
    mtime_secs: Option<u64>,
    mtime_nanos: Option<u32>,
    content_sha256: Option<String>,
}

fn collect_findings_with_options(
    storage: &Storage,
    skip_asset_fs_walk: bool,
) -> Result<AuditFindings> {
    let mut f = AuditFindings::default();
    let mut asset_status: HashMap<String, String> = HashMap::new();

    // 1. 文件与内容哈希新鲜度（SQLite 轻量投影 + 单次 metadata syscall；reconcile 后可跳过重复磁盘 stat）
    if let Some(sqlite) = storage.sqlite_provider() {
        if skip_asset_fs_walk {
            if let Ok(conn) = sqlite.conn().lock() {
                if let Ok(mut stmt) = conn.prepare("SELECT path, status FROM assets LIMIT 25000") {
                    if let Ok(rows) = stmt.query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    }) {
                        for (path, status) in rows.flatten() {
                            asset_status.insert(path, status);
                        }
                    }
                }
            }
        } else {
            let entries: Vec<AntiEntropyAssetEntry> = sqlite
                .conn()
                .lock()
                .ok()
                .and_then(|conn| {
                    let mut stmt = conn
                        .prepare(
                            "SELECT path, status, scan_tier, size_bytes,
                                    json_extract(desc_kv, '$.mtime_secs'),
                                    json_extract(desc_kv, '$.mtime_nanos'),
                                    json_extract(desc_kv, '$.content_sha256')
                             FROM assets
                             LIMIT 25000",
                        )
                        .ok()?;
                    let rows = stmt
                        .query_map([], |r| {
                            Ok(AntiEntropyAssetEntry {
                                path: r.get(0)?,
                                status: r.get(1)?,
                                scan_tier: r.get(2)?,
                                size_bytes: r.get(3)?,
                                mtime_secs: r
                                    .get::<_, Option<i64>>(4)?
                                    .and_then(|n| u64::try_from(n).ok()),
                                mtime_nanos: r
                                    .get::<_, Option<i64>>(5)?
                                    .and_then(|n| u32::try_from(n).ok()),
                                content_sha256: r
                                    .get::<_, Option<String>>(6)?
                                    .filter(|s| !s.is_empty()),
                            })
                        })
                        .ok()?;
                    Some(rows.flatten().collect())
                })
                .unwrap_or_default();
            asset_status.reserve(entries.len());
            for entry in entries {
                asset_status.insert(entry.path.clone(), entry.status.clone());
                if entry.status != "active"
                    || is_skipped_virtual_path(&entry.path)
                    || is_ephemeral_db_sidecar_path(&entry.path)
                {
                    continue;
                }
                let path = Path::new(&entry.path);
                match std::fs::metadata(path) {
                    Ok(meta) => {
                        if entry.scan_tier == "deep"
                            && meta.is_file()
                            && entry_needs_refresh_with_meta(
                                entry.size_bytes,
                                entry.mtime_secs,
                                entry.mtime_nanos,
                                entry.content_sha256.as_deref(),
                                path,
                                &meta,
                            )
                        {
                            f.drifted_assets.push(entry.path);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        f.missing_assets.push(entry.path);
                    }
                    Err(_) => continue,
                }
            }
        }
    } else {
        let assets = storage.list_assets(25_000).unwrap_or_default();
        asset_status.reserve(assets.len());
        for asset in &assets {
            asset_status.insert(asset.path.clone(), asset.status.clone());
            if skip_asset_fs_walk
                || asset.status != "active"
                || is_skipped_virtual_path(&asset.path)
                || is_ephemeral_db_sidecar_path(&asset.path)
            {
                continue;
            }
            let path = Path::new(&asset.path);
            match std::fs::metadata(path) {
                Ok(meta) => {
                    if asset.scan_tier == "deep" && meta.is_file() {
                        let db_mtime_secs =
                            asset.desc_kv.get("mtime_secs").and_then(|v| v.as_u64());
                        let db_mtime_nanos = asset
                            .desc_kv
                            .get("mtime_nanos")
                            .and_then(|v| v.as_u64())
                            .and_then(|n| u32::try_from(n).ok());
                        let db_sha256 = asset
                            .desc_kv
                            .get("content_sha256")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty());
                        if entry_needs_refresh_with_meta(
                            asset.size_bytes,
                            db_mtime_secs,
                            db_mtime_nanos,
                            db_sha256,
                            path,
                            &meta,
                        ) {
                            f.drifted_assets.push(asset.path.clone());
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    f.missing_assets.push(asset.path.clone());
                }
                Err(_) => continue,
            }
        }
    }

    // 2. 切片完整性 + 6. FTS5 一致性（SQLite 专有）
    if let Some(sqlite) = storage.sqlite_provider() {
        if let Ok(conn) = sqlite.conn().lock() {
            // 孤儿切片
            if let Ok(mut stmt) = conn.prepare(
                "SELECT s.asset_path, COUNT(*) FROM asset_segments s
                 LEFT JOIN assets a ON a.path = s.asset_path
                 WHERE s.asset_path NOT LIKE 'bench:%'
                   AND s.asset_path NOT LIKE 'demo:%'
                   AND (a.path IS NULL OR a.status != 'active')
                 GROUP BY s.asset_path",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                }) {
                    for row in rows.flatten() {
                        f.orphan_segment_count += row.1.max(0) as usize;
                        f.orphan_segment_paths.push(row.0);
                    }
                }
            }

            // 活跃深扫文件缺失切片（仅对正文 >= 64B 的本地非目录资产检查，防止极短文件与纯矢量/媒体文件误报）
            if let Ok(mut stmt) = conn.prepare(
                "SELECT path FROM assets
                 WHERE status = 'active'
                   AND scan_tier = 'deep'
                   AND type != 'directory'
                   AND path NOT LIKE 'bench:%'
                   AND path NOT LIKE 'demo:%'
                   AND length(trim(COALESCE(content_text, ''))) >= ?1
                   AND NOT EXISTS (
                       SELECT 1 FROM asset_segments s WHERE s.asset_path = assets.path
                   )
                 LIMIT 25000",
            ) {
                if let Ok(rows) = stmt.query_map([MIN_CONTENT_LEN_FOR_SEGMENT_CHECK as i64], |r| {
                    r.get::<_, String>(0)
                }) {
                    for path in rows.flatten() {
                        if is_skipped_virtual_path(&path)
                            || is_ephemeral_db_sidecar_path(&path)
                            || is_optionally_segmentable_media_ext(&path)
                            || !Path::new(&path).is_file()
                        {
                            continue;
                        }
                        f.missing_segment_assets.push(path);
                        if f.missing_segment_assets.len() >= MAX_MISSING_SEG_REPAIR_BATCH {
                            break;
                        }
                    }
                }
            }

            // FTS5 一致性检查
            for &(base_table, fts_table) in FTS_TABLE_PAIRS {
                let fts_exists: bool = conn
                    .query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                        [fts_table],
                        |r| r.get::<_, i64>(0),
                    )
                    .unwrap_or(0)
                    > 0;
                if !fts_exists {
                    continue;
                }
                let base_cnt: i64 = conn
                    .query_row(&format!("SELECT COUNT(*) FROM {}", base_table), [], |r| r.get(0))
                    .unwrap_or(-1);
                let docsize_table = format!("{}_docsize", fts_table);
                let fts_cnt: i64 = conn
                    .query_row(&format!("SELECT COUNT(*) FROM {}", docsize_table), [], |r| r.get(0))
                    .unwrap_or(-1);
                let consistent = base_cnt >= 0 && fts_cnt >= 0 && base_cnt == fts_cnt;
                if !consistent {
                    f.mismatched_fts.push(fts_table.to_string());
                }
                f.fts_details.push(FtsConsistencyDetail {
                    base_table: base_table.to_string(),
                    fts_table: fts_table.to_string(),
                    base_count: base_cnt,
                    fts_count: fts_cnt,
                    consistent,
                });
            }
        } else {
            f.sqlite_skipped = true;
        }
    } else {
        f.sqlite_skipped = true;
    }

    // 3. 图谱/链接完整性（悬空 asset_links）
    let links = storage.list_all_links(10_000).unwrap_or_default();
    for link in links {
        let src_dangling = is_dangling_asset_endpoint(&link.source_type, &link.source_id, &asset_status);
        let tgt_dangling = is_dangling_asset_endpoint(&link.target_type, &link.target_id, &asset_status);
        if src_dangling || tgt_dangling {
            f.dangling_links.push(link);
        }
    }

    // 4. 生态目录鲜活性（skills_catalog / mcp_catalog / agent_artifacts）
    for skill in storage.list_skills_catalog().unwrap_or_default() {
        if skill.status != "active" || is_skipped_virtual_path(&skill.skill_path) {
            continue;
        }
        if !Path::new(&skill.skill_path).exists() {
            f.zombie_skills.push(skill);
        }
    }
    for mcp in storage.list_mcp_catalog().unwrap_or_default() {
        if mcp.status != "active" {
            continue;
        }
        if extract_missing_mcp_local_path(&mcp.transport, &mcp.command_or_url).is_some() {
            f.zombie_mcps.push(mcp);
        }
    }
    for art in storage
        .list_agent_artifacts(None, Some("active"), 5_000)
        .unwrap_or_default()
    {
        if is_skipped_virtual_path(&art.location) {
            continue;
        }
        if !Path::new(&art.location).exists() {
            f.zombie_artifact_ids
                .push((art.id, art.location, art.metadata_json));
        }
    }

    // 5. 记忆健康度（须用 list_all_memories 避免 SQL 提前过滤掉已过期但未归档的 active 记忆）
    let now = Utc::now();
    let stale_cutoff = now - Duration::days(STALE_VERIFY_DAYS);
    let memories = storage.list_all_memories(5_000).unwrap_or_default();
    for m in &memories {
        if m.status != "active" {
            continue;
        }
        if let Some(exp_str) = m.expires_at.as_deref().filter(|s| !s.trim().is_empty()) {
            if let Ok(exp_dt) = DateTime::parse_from_rfc3339(exp_str) {
                if exp_dt.with_timezone(&Utc) <= now {
                    f.expired_memory_ids.push(m.id.clone());
                }
            }
        }
        if let Some(ver_str) = m.last_verified_at.as_deref().filter(|s| !s.trim().is_empty()) {
            if let Ok(ver_dt) = DateTime::parse_from_rfc3339(ver_str) {
                if ver_dt.with_timezone(&Utc) < stale_cutoff {
                    f.stale_unverified_memory_ids.push(m.id.clone());
                }
            }
        }
        if m.demote_count > 0 {
            f.demoted_memory_ids.push(m.id.clone());
        }
    }

    Ok(f)
}

fn is_dangling_asset_endpoint(
    node_type: &str,
    node_id: &str,
    asset_status: &HashMap<String, String>,
) -> bool {
    if !matches!(node_type, "asset" | "file" | "script" | "document" | "project" | "dataset" | "config") {
        return false;
    }
    if is_skipped_virtual_path(node_id) {
        return false;
    }
    match asset_status.get(node_id).map(String::as_str) {
        Some("missing") => true,
        Some("active") => !Path::new(node_id).exists(),
        Some(_) => true,
        None => !Path::new(node_id).exists(),
    }
}

fn delete_orphan_segments(
    storage: &Storage,
    orphan_paths: &[String],
    warnings: &mut Vec<String>,
) -> usize {
    if orphan_paths.is_empty() {
        return 0;
    }
    if let Some(sqlite) = storage.sqlite_provider() {
        if let Ok(conn) = sqlite.conn().lock() {
            match conn.execute(
                "DELETE FROM asset_segments
                 WHERE asset_path NOT LIKE 'bench:%'
                   AND asset_path NOT LIKE 'demo:%'
                   AND NOT EXISTS (
                       SELECT 1 FROM assets a
                       WHERE a.path = asset_segments.asset_path AND a.status = 'active'
                   )",
                [],
            ) {
                Ok(n) => return n,
                Err(e) => {
                    warnings.push(redact_msg(&format!("批量清理孤儿切片失败: {}", e)));
                }
            }
        }
    }
    let mut deleted = 0usize;
    let unique: HashSet<&String> = orphan_paths.iter().collect();
    for path in unique {
        match storage.delete_asset_segments_for_path(path) {
            Ok(n) => deleted += n,
            Err(e) => warnings.push(redact_msg(&format!(
                "清理孤儿切片失败 ({}): {}",
                path, e
            ))),
        }
    }
    deleted
}

fn rebuild_sqlite_fts(
    storage: &Storage,
    mismatched: &[String],
    rebuilt: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let Some(sqlite) = storage.sqlite_provider() else {
        return;
    };
    let conn_arc = sqlite.conn();
    let Ok(conn) = conn_arc.lock() else {
        warnings.push("获取 SQLite 连接锁失败，跳过 FTS5 重建".to_string());
        return;
    };
    let allowed: HashSet<&str> = FTS_TABLE_PAIRS.iter().map(|(_, fts)| *fts).collect();
    for tbl in mismatched {
        if !allowed.contains(tbl.as_str()) {
            continue;
        }
        let sql = format!("INSERT INTO {}({}) VALUES('rebuild')", tbl, tbl);
        match conn.execute(&sql, []) {
            Ok(_) => rebuilt.push(tbl.clone()),
            Err(e) => warnings.push(redact_msg(&format!("重建 FTS5 虚表 {} 失败: {}", tbl, e))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::AssetSegmentRecord;

    #[test]
    fn repair_creates_pre_mutation_cow_branch_only_on_real_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("body.db");
        let storage = Storage::open(&db_path).expect("open file storage");

        let orphan_path = dir
            .path()
            .join("orphan_doc.md")
            .to_string_lossy()
            .to_string();
        storage
            .replace_asset_segments(
                &orphan_path,
                &[AssetSegmentRecord {
                    id: "seg-ae-branch-1".into(),
                    asset_path: orphan_path.clone(),
                    segment_index: 0,
                    segment_kind: "paragraph".into(),
                    locator: "L1-L1".into(),
                    title: Some("orphan".into()),
                    content_text: "orphan segment for cow snapshot test".into(),
                    semantic_summary: "orphan".into(),
                    entities_json: "[]".into(),
                    modality: "text".into(),
                    extraction_tier: "L1".into(),
                    content_sha256: "sha-ae-1".into(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed orphan segment");

        let branch_dir = crate::storage::state_branch::default_branch_dir(dir.path());

        let preview = AntiEntropyEngine::repair(&storage, true).expect("dry-run repair");
        assert!(preview.pre_repair_branch_id.is_none());
        assert!(
            !branch_dir.exists(),
            "dry_run=true must not create branches directory"
        );

        let fixed = AntiEntropyEngine::repair(&storage, false).expect("real repair");
        let branch_id = fixed
            .pre_repair_branch_id
            .expect("real repair with defects must create pre-repair branch");
        let branch_db = branch_dir.join(format!("{}.sqlite", branch_id));
        let branch_meta = branch_dir.join(format!("{}.meta.json", branch_id));
        assert!(branch_db.exists(), "branch sqlite snapshot must exist");
        assert!(branch_meta.exists(), "branch meta json must exist");
        assert!(
            fixed
                .planned_actions
                .iter()
                .any(|a| a.contains(&branch_id) && a.contains("CoW 状态分支快照")),
            "planned_actions should record snapshot creation"
        );
    }

    #[test]
    fn audit_after_reconcile_skips_disk_walk_but_preserves_other_dimensions() {
        use crate::storage::models::MemoryRecord;

        let dir = tempfile::tempdir().expect("tempdir");
        let storage = Storage::open_in_memory().expect("open_in_memory");

        let gone_active = dir
            .path()
            .join("gone_active.md")
            .to_string_lossy()
            .to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "asset-ae-gone".into(),
                path: gone_active.clone(),
                asset_type: "document".into(),
                owner: "user".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("active but deleted on disk".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(12),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert gone_active");

        let missing_asset = dir
            .path()
            .join("marked_missing.md")
            .to_string_lossy()
            .to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "asset-ae-missing".into(),
                path: missing_asset.clone(),
                asset_type: "document".into(),
                owner: "user".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("missing".into()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(12),
                file_count: None,
                tags: vec![],
                status: "missing".into(),
            })
            .expect("upsert marked_missing");

        storage
            .add_link(&LinkRecord {
                id: None,
                source_type: "asset".into(),
                source_id: missing_asset.clone(),
                target_type: "asset".into(),
                target_id: dir.path().join("nope.md").to_string_lossy().to_string(),
                relation: "references".into(),
                confidence: 0.9,
                auto_discovered: true,
                line_number: None,
                snippet: None,
                provenance: None,
                created_at: None,
            })
            .expect("add link");

        let orphan_path = dir.path().join("orphan.md").to_string_lossy().to_string();
        storage
            .replace_asset_segments(
                &orphan_path,
                &[AssetSegmentRecord {
                    id: "seg-orphan-1".into(),
                    asset_path: orphan_path.clone(),
                    segment_index: 0,
                    segment_kind: "paragraph".into(),
                    locator: "L1-L1".into(),
                    title: None,
                    content_text: "orphan".into(),
                    semantic_summary: "orphan".into(),
                    entities_json: "[]".into(),
                    modality: "text".into(),
                    extraction_tier: "L1".into(),
                    content_sha256: "sha-o1".into(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed orphan segment");

        storage
            .upsert_skill_catalog(&SkillCatalogRecord {
                id: "skill-ae-zombie".into(),
                skill_name: "zombie-skill".into(),
                root_source: dir.path().to_string_lossy().to_string(),
                skill_path: dir.path().join("missing_skill/SKILL.md").to_string_lossy().to_string(),
                description: "gone".into(),
                triggers: vec![],
                est_tokens: 100,
                has_scripts: false,
                has_references: false,
                status: "active".into(),
                last_scanned_at: None,
            })
            .expect("upsert zombie skill");

        storage
            .insert_memory(&MemoryRecord {
                id: "mem-expired-ae".into(),
                memory_type: "note".into(),
                content: "expired memory".into(),
                summary: None,
                source_agent: Some("test".into()),
                source_session: None,
                tags: vec![],
                weight: 1.0,
                pinned: false,
                status: "active".into(),
                embedding: Vec::new(),
                provenance: "test".into(),
                confidence: 0.8,
                trust_level: "medium".into(),
                expires_at: Some((Utc::now() - Duration::days(2)).to_rfc3339()),
                last_verified_at: None,
                contradiction_refs: vec![],
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })
            .expect("insert expired memory");

        let full = AntiEntropyEngine::audit(&storage).expect("full audit");
        let after = AntiEntropyEngine::audit_after_reconcile(&storage).expect("audit_after_reconcile");

        let dim = |r: &AntiEntropyReport, key: &str| {
            r.dimensions.iter().find(|d| d.key == key).expect(key).clone()
        };

        assert!(!dim(&full, "file_hash_freshness").skipped);
        assert_eq!(dim(&full, "file_hash_freshness").defect_count, 1);

        assert!(!dim(&after, "file_hash_freshness").skipped);
        assert_eq!(dim(&after, "file_hash_freshness").defect_count, 0);

        for k in [
            "segment_integrity",
            "link_integrity",
            "catalog_liveness",
            "memory_health",
            "fts_consistency",
        ] {
            let f_dim = dim(&full, k);
            let a_dim = dim(&after, k);
            assert_eq!(a_dim.skipped, f_dim.skipped, "skipped mismatch for {k}");
            assert_eq!(
                a_dim.defect_count, f_dim.defect_count,
                "defect_count mismatch for {k}"
            );
        }
        assert!(dim(&after, "link_integrity").defect_count >= 1);
        assert!(dim(&after, "segment_integrity").defect_count >= 1);
        assert!(dim(&after, "catalog_liveness").defect_count >= 1);
        assert!(dim(&after, "memory_health").defect_count >= 1);
    }
}
