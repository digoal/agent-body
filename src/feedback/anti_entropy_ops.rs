//! Anti-entropy report builder, formatting, policy classification, and MCP dispatch helpers.
//!
//! Kept separate so `anti_entropy.rs`, `body/policy.rs`, and `api/mcp_tools/body_handlers.rs` stay well under 1000L.

use anyhow::{bail, Result};
use chrono::Utc;
use serde_json::Value;

use crate::feedback::anti_entropy::{
    AntiEntropyEngine, AntiEntropyRepairReport, AntiEntropyReport, AuditFindings,
    EntropyDimensionReport, MAX_SAMPLE_ITEMS, STALE_VERIFY_DAYS, redact_msg,
};
use crate::storage::Storage;

/// Policy classifier forwarded from `src/body/policy.rs`.
pub fn classify_body_state_anti_entropy_action(
    action: &str,
    _args: &Value,
) -> Option<(String, Option<String>, bool)> {
    match action {
        "anti_entropy_report" => Some(("anti_entropy_report".to_string(), None, false)),
        "anti_entropy_repair" => Some(("anti_entropy_repair".to_string(), None, false)),
        _ => None,
    }
}

/// MCP `body_state` dispatcher for `anti_entropy_report` / `anti_entropy_repair`.
pub fn dispatch_body_state_anti_entropy_action(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Result<String> {
    match action {
        "anti_entropy_report" => {
            let rep = AntiEntropyEngine::audit(storage)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        "anti_entropy_repair" => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let rep = AntiEntropyEngine::repair(storage, dry_run)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        _ => bail!("未知抗熵增 body_state action: {}", action),
    }
}

pub fn format_anti_entropy_report(rep: &AntiEntropyReport) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "🧬 抗熵增健康分: {:.1}/100 [{}] | 后端={} | 总缺陷={} | 耗时={} μs",
        rep.health_score, rep.status, rep.storage_provider, rep.total_defects, rep.elapsed_us
    ));
    for d in &rep.dimensions {
        let marker = if d.skipped {
            "⏭️"
        } else if d.defect_count == 0 {
            "✅"
        } else {
            "⚠️"
        };
        lines.push(format!(
            "  {} {} ({}) — 缺陷={} 扣分={:.1}/{:.1} | {}",
            marker, d.label, d.key, d.defect_count, d.penalty, d.max_penalty, d.detail
        ));
    }
    lines.join("\n")
}

pub fn format_anti_entropy_repair_report(rep: &AntiEntropyRepairReport) -> String {
    let mode = if rep.dry_run { "DRY-RUN 预览" } else { "已执行自愈" };
    let mut lines = Vec::new();
    lines.push(format!(
        "🛠️ 抗熵增闭环 [{}]: 健康分 {:.1} → {:.1} (Δ={:+.1}) | 耗时={} μs",
        mode, rep.before_health_score, rep.after_health_score, rep.delta_score, rep.elapsed_us
    ));
    if rep.dry_run {
        for act in &rep.planned_actions {
            lines.push(format!("  - 计划: {}", act));
        }
    } else {
        lines.push(format!(
            "  - 缺失标记={} | 漂移刷新={} | 补抽切片={} | 清理孤儿切片={} | 清理悬空边={}",
            rep.missing_assets_marked,
            rep.drifted_assets_refreshed,
            rep.missing_segment_assets_refreshed,
            rep.orphan_segments_deleted,
            rep.dangling_links_deleted
        ));
        lines.push(format!(
            "  - 僵尸Skill={} | 僵尸MCP={} | 僵尸Artifact={} | 归档过期记忆={} | FTS重建={:?}",
            rep.zombie_skills_marked,
            rep.zombie_mcps_marked,
            rep.zombie_artifacts_marked,
            rep.expired_memories_archived,
            rep.fts_tables_rebuilt
        ));
    }
    for w in &rep.warnings {
        lines.push(format!("  ⚠️ {}", w));
    }
    lines.join("\n")
}

fn penalty_for(defect_count: usize, per_item: f64, max_penalty: f64) -> f64 {
    if defect_count == 0 {
        0.0
    } else {
        (defect_count as f64 * per_item).min(max_penalty)
    }
}

fn sample_redacted(iter: impl IntoIterator<Item = String>) -> Vec<String> {
    iter.into_iter()
        .take(MAX_SAMPLE_ITEMS)
        .map(|s| redact_msg(&s))
        .collect()
}

pub(super) fn build_report(provider_name: &str, f: &AuditFindings, elapsed_us: u128) -> AntiEntropyReport {
    let d1_count = f.missing_assets.len() + f.drifted_assets.len();
    let d1 = EntropyDimensionReport {
        key: "file_hash_freshness".to_string(),
        label: "文件与内容哈希新鲜度".to_string(),
        max_penalty: 25.0,
        defect_count: d1_count,
        penalty: penalty_for(d1_count, 5.0, 25.0),
        skipped: false,
        detail: format!(
            "缺失资产={}, 内容/stat/SHA-256 漂移资产={}",
            f.missing_assets.len(),
            f.drifted_assets.len()
        ),
        sample_items: sample_redacted(
            f.missing_assets
                .iter()
                .map(|p| format!("missing: {}", p))
                .chain(f.drifted_assets.iter().map(|p| format!("drifted: {}", p))),
        ),
        recommendation: "运行 anti_entropy repair 刷新正文/SHA-256/切片并将缺失资产标为 missing".to_string(),
    };

    let d2_count = f.orphan_segment_count + f.missing_segment_assets.len();
    let d2 = EntropyDimensionReport {
        key: "segment_integrity".to_string(),
        label: "切片完整性".to_string(),
        max_penalty: 15.0,
        defect_count: d2_count,
        penalty: if f.sqlite_skipped {
            0.0
        } else {
            penalty_for(d2_count, 3.0, 15.0)
        },
        skipped: f.sqlite_skipped,
        detail: if f.sqlite_skipped {
            "非 SQLite 后端，优雅跳过全表切片孤儿审计".to_string()
        } else {
            format!(
                "孤儿切片={}, 缺失切片活跃文件={}",
                f.orphan_segment_count,
                f.missing_segment_assets.len()
            )
        },
        sample_items: sample_redacted(
            f.orphan_segment_paths
                .iter()
                .map(|p| format!("orphan_seg: {}", p))
                .chain(f.missing_segment_assets.iter().map(|p| format!("missing_seg: {}", p))),
        ),
        recommendation: "清理孤儿 asset_segments 并为活跃深扫文件补抽语义切片".to_string(),
    };

    let d3_count = f.dangling_links.len();
    let d3 = EntropyDimensionReport {
        key: "link_integrity".to_string(),
        label: "图谱/链接完整性".to_string(),
        max_penalty: 15.0,
        defect_count: d3_count,
        penalty: penalty_for(d3_count, 3.0, 15.0),
        skipped: false,
        detail: format!("悬空 asset_links={}", d3_count),
        sample_items: sample_redacted(
            f.dangling_links
                .iter()
                .map(|l| format!("link#{:?}: {} -> {}", l.id, l.source_id, l.target_id)),
        ),
        recommendation: "运行 anti_entropy repair 清理指向缺失资产的悬空边".to_string(),
    };

    let d4_count = f.zombie_skills.len() + f.zombie_mcps.len() + f.zombie_artifact_ids.len();
    let d4 = EntropyDimensionReport {
        key: "catalog_liveness".to_string(),
        label: "生态目录鲜活性".to_string(),
        max_penalty: 20.0,
        defect_count: d4_count,
        penalty: penalty_for(d4_count, 4.0, 20.0),
        skipped: false,
        detail: format!(
            "僵尸 Skill={}, 僵尸 MCP={}, 僵尸 Artifact={}",
            f.zombie_skills.len(),
            f.zombie_mcps.len(),
            f.zombie_artifact_ids.len()
        ),
        sample_items: sample_redacted(
            f.zombie_skills
                .iter()
                .map(|s| format!("skill: {} ({})", s.skill_name, s.skill_path))
                .chain(
                    f.zombie_mcps
                        .iter()
                        .map(|m| format!("mcp: {} ({})", m.server_name, m.command_or_url)),
                )
                .chain(
                    f.zombie_artifact_ids
                        .iter()
                        .map(|(id, loc, _)| format!("artifact: {} ({})", id, loc)),
                ),
        ),
        recommendation: "将磁盘路径已删除的目录条目标记为 missing（不删除磁盘文件）".to_string(),
    };

    let d5_count =
        f.expired_memory_ids.len() + f.stale_unverified_memory_ids.len() + f.demoted_memory_ids.len();
    let d5 = EntropyDimensionReport {
        key: "memory_health".to_string(),
        label: "记忆健康度".to_string(),
        max_penalty: 15.0,
        defect_count: d5_count,
        penalty: penalty_for(d5_count, 3.0, 15.0),
        skipped: false,
        detail: format!(
            "TTL过期未归档={}, 长期未核验(>{}d)={}, 降权/误召回(demote_count>0)={}",
            f.expired_memory_ids.len(),
            STALE_VERIFY_DAYS,
            f.stale_unverified_memory_ids.len(),
            f.demoted_memory_ids.len()
        ),
        sample_items: sample_redacted(
            f.expired_memory_ids
                .iter()
                .map(|id| format!("expired: {}", id))
                .chain(
                    f.stale_unverified_memory_ids
                        .iter()
                        .map(|id| format!("stale_unverified: {}", id)),
                )
                .chain(
                    f.demoted_memory_ids
                        .iter()
                        .map(|id| format!("demoted: {}", id)),
                ),
        ),
        recommendation: "归档 TTL 过期记忆，人工复核长期未核验或高频误召回记忆".to_string(),
    };

    let d6_count = f.mismatched_fts.len();
    let d6 = EntropyDimensionReport {
        key: "fts_consistency".to_string(),
        label: "FTS 索引一致性".to_string(),
        max_penalty: 10.0,
        defect_count: d6_count,
        penalty: if f.sqlite_skipped {
            0.0
        } else {
            penalty_for(d6_count, 5.0, 10.0)
        },
        skipped: f.sqlite_skipped,
        detail: if f.sqlite_skipped {
            "非 SQLite 后端，优雅跳过 FTS5 一致性检查".to_string()
        } else {
            format!(
                "已检查 {} 张 FTS5 虚表，不一致 {} 张",
                f.fts_details.len(),
                d6_count
            )
        },
        sample_items: sample_redacted(
            f.fts_details
                .iter()
                .filter(|x| !x.consistent)
                .map(|x| format!("{}: base={} fts={}", x.fts_table, x.base_count, x.fts_count)),
        ),
        recommendation: "执行 SQLite FTS5 rebuild 修复虚表与基表行数失步".to_string(),
    };

    let dimensions = vec![d1, d2, d3, d4, d5, d6];
    let total_penalty: f64 = dimensions.iter().map(|d| d.penalty).sum();
    let health_score = ((100.0 - total_penalty).clamp(0.0, 100.0) * 100.0).round() / 100.0;
    let total_defects: usize = dimensions.iter().map(|d| d.defect_count).sum();
    let status = if health_score >= 90.0 {
        "healthy"
    } else if health_score >= 70.0 {
        "degraded"
    } else {
        "critical"
    }
    .to_string();

    AntiEntropyReport {
        timestamp: Utc::now().to_rfc3339(),
        storage_provider: provider_name.to_string(),
        health_score,
        status,
        total_defects,
        dimensions,
        fts_details: f.fts_details.clone(),
        elapsed_us,
    }
}

/// 当漂移资产超出 `max_bytes` 无法执行全量内容刷新时，仅同步磁盘 stat 元数据并清除过期哈希/挂起标记。
pub(super) fn sync_oversized_drifted_asset_stat(
    storage: &Storage,
    path_str: &str,
    max_bytes: u64,
) -> Result<bool> {
    let meta = std::fs::metadata(path_str)?;
    if !meta.is_file() || meta.len() <= max_bytes {
        return Ok(false);
    }
    let Some(mut asset) = storage.get_asset_by_path(path_str)? else {
        return Ok(false);
    };
    let size_u64 = meta.len();
    asset.size_bytes = Some(size_u64 as i64);
    if !asset.desc_kv.is_object() {
        asset.desc_kv = Value::Object(serde_json::Map::new());
    }
    if let Some(obj) = asset.desc_kv.as_object_mut() {
        obj.insert("size_bytes".to_string(), serde_json::json!(size_u64 as i64));
        if let Ok(modified) = meta.modified() {
            if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                obj.insert("mtime_secs".to_string(), serde_json::json!(dur.as_secs()));
                obj.insert(
                    "mtime_nanos".to_string(),
                    serde_json::json!(dur.subsec_nanos()),
                );
            }
            let rfc3339 = chrono::DateTime::<Utc>::from(modified).to_rfc3339();
            obj.insert("last_modified_at".to_string(), serde_json::json!(rfc3339));
        }
        obj.remove("stale_pending");
        obj.remove("stale_reason");
        obj.remove("pending_size_bytes");
        obj.remove("content_sha256");
        obj.insert("stat_synced_only".to_string(), serde_json::json!(true));
        obj.insert(
            "stat_sync_reason".to_string(),
            serde_json::json!("oversized_file"),
        );
    }
    storage.upsert_asset(&asset)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use crate::feedback::anti_entropy::{
        asset_needs_refresh, extract_missing_mcp_local_path, is_optionally_segmentable_media_ext,
    };
    use crate::scanner::asset_search::{refresh_asset_from_disk, DEFAULT_STAT_REFRESH_MAX_BYTES};
    use crate::storage::models::{AgentArtifactRecord, AssetRecord, AssetSegmentRecord, LinkRecord, McpCatalogRecord, MemoryRecord, SkillCatalogRecord};
    use serde_json::json;

    #[test]
    fn test_anti_entropy_scores_all_six_dimensions_and_repairs_safely() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");

        // Live file that stays untouched (verify repair never deletes disk files)
        let keep_file = dir.path().join("keep.md");
        std::fs::write(&keep_file, "hello keep content").expect("write keep");
        let keep_str = keep_file.to_string_lossy().to_string();
        refresh_asset_from_disk(
            storage.provider().as_ref(),
            &keep_str,
            "user:tester",
            None,
            DEFAULT_STAT_REFRESH_MAX_BYTES,
        )
        .expect("refresh keep");

        // 1. Missing asset + drifted asset (same byte length, bumped mtime)
        let drifted_file = dir.path().join("drift.md");
        std::fs::write(&drifted_file, "alpha").expect("write alpha");
        let drifted_str = drifted_file.to_string_lossy().to_string();
        refresh_asset_from_disk(
            storage.provider().as_ref(),
            &drifted_str,
            "user:tester",
            None,
            DEFAULT_STAT_REFRESH_MAX_BYTES,
        )
        .expect("refresh drift");
        let orig_mtime = std::fs::metadata(&drifted_file)
            .expect("meta")
            .modified()
            .expect("mtime");
        std::fs::write(&drifted_file, "omega").expect("write omega");
        let fh = std::fs::OpenOptions::new()
            .write(true)
            .open(&drifted_file)
            .expect("open drift");
        fh.set_modified(orig_mtime + std::time::Duration::from_secs(2))
            .expect("bump mtime");
        drop(fh);

        let missing_path = dir.path().join("missing.md").to_string_lossy().to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: "a-missing".into(),
                path: missing_path.clone(),
                asset_type: "document".into(),
                owner: "user:tester".into(),
                security_level: "internal".into(),
                scan_tier: "deep".into(),
                description: Some("missing doc".into()),
                desc_kv: json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: None,
                tags: vec![],
                status: "active".into(),
            })
            .expect("upsert missing");

        // 2. Orphan segment
        let orphan_path = dir.path().join("no_parent.md").to_string_lossy().to_string();
        storage
            .replace_asset_segments(
                &orphan_path,
                &[AssetSegmentRecord {
                    id: "seg-orphan-1".into(),
                    asset_path: orphan_path.clone(),
                    segment_index: 0,
                    segment_kind: "paragraph".into(),
                    locator: "L1-L1".into(),
                    title: Some("orphan".into()),
                    content_text: "orphan segment body".into(),
                    semantic_summary: "orphan".into(),
                    entities_json: "[]".into(),
                    modality: "text".into(),
                    extraction_tier: "L1".into(),
                    content_sha256: "abc".into(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed orphan seg");

        // 3. Dangling link pointing to missing asset
        storage
            .add_link(&LinkRecord {
                id: None,
                source_type: "asset".into(),
                source_id: keep_str.clone(),
                target_type: "asset".into(),
                target_id: missing_path.clone(),
                relation: "references".into(),
                confidence: 0.9,
                auto_discovered: true,
                line_number: None,
                snippet: None,
                provenance: None,
                created_at: None,
            })
            .expect("add dangling link");

        // 4. Zombie Skill, MCP, and agent_artifact
        let dead_skill_path = dir.path().join("dead-skill").to_string_lossy().to_string();
        storage
            .upsert_skill_catalog(&SkillCatalogRecord {
                id: "sk-dead".into(),
                skill_name: "dead-skill".into(),
                root_source: "test".into(),
                skill_path: dead_skill_path,
                description: "gone".into(),
                triggers: vec![],
                est_tokens: 100,
                has_scripts: false,
                has_references: false,
                status: "active".into(),
                last_scanned_at: None,
            })
            .expect("upsert dead skill");

        let dead_mcp_bin = dir.path().join("dead-mcp-server").to_string_lossy().to_string();
        storage
            .upsert_mcp_catalog(&McpCatalogRecord {
                id: "mcp-dead".into(),
                server_name: "dead-mcp".into(),
                client_source: "test".into(),
                transport: "stdio".into(),
                command_or_url: dead_mcp_bin,
                tools_json: json!([]),
                tool_count: 0,
                est_total_tokens: 0,
                status: "active".into(),
                last_scanned_at: None,
            })
            .expect("upsert dead mcp");

        let dead_art_path = dir.path().join("dead_script.sh").to_string_lossy().to_string();
        storage
            .upsert_agent_artifact(&AgentArtifactRecord {
                id: "art-dead".into(),
                artifact_kind: "script".into(),
                canonical_name: "dead_script".into(),
                source_agent: "test".into(),
                location: dead_art_path,
                description: "gone script".into(),
                content_sha256: String::new(),
                listen_port: None,
                is_canonical: true,
                status: "active".into(),
                discovered_at: String::new(),
                updated_at: String::new(),
                metadata_json: json!({}),
            })
            .expect("upsert dead artifact");

        // 5. Expired memory + demoted memory
        let past_iso = (Utc::now() - Duration::days(5)).to_rfc3339();
        let old_verified = (Utc::now() - Duration::days(120)).to_rfc3339();
        storage
            .insert_memory(&MemoryRecord {
                id: "mem-expired".into(),
                memory_type: "note".into(),
                content: "expired note".into(),
                summary: None,
                source_agent: None,
                source_session: None,
                tags: vec![],
                weight: 0.5,
                pinned: false,
                status: "active".into(),
                embedding: vec![],
                provenance: "unknown".into(),
                confidence: 0.5,
                trust_level: "low".into(),
                expires_at: Some(past_iso),
                last_verified_at: Some(old_verified),
                contradiction_refs: vec![],
                access_count: 0,
                last_accessed_at: None,
                demote_count: 2,
                demote_reason: Some("false recall".into()),
                demoted_at: None,
            })
            .expect("insert expired memory");

        // 6. Verify audit detects defects across dimensions
        let before = AntiEntropyEngine::audit(&storage).expect("audit before");
        assert_eq!(before.dimensions.len(), 6);
        assert!(
            before.health_score < 70.0,
            "期望多维缺陷显著扣分 (预计 63.0)，实际: {}",
            before.health_score
        );
        let dim = |k: &str| {
            before
                .dimensions
                .iter()
                .find(|d| d.key == k)
                .expect("dimension exists")
        };
        assert_eq!(dim("file_hash_freshness").defect_count, 2);
        assert!(dim("segment_integrity").defect_count >= 1);
        assert_eq!(dim("link_integrity").defect_count, 1);
        assert_eq!(dim("catalog_liveness").defect_count, 3);
        assert!(dim("memory_health").defect_count >= 2);
        assert!(!dim("fts_consistency").skipped);

        // dry_run=true must be zero-write
        let dry = AntiEntropyEngine::repair(&storage, true).expect("repair dry_run");
        assert!(dry.dry_run);
        assert!(!dry.planned_actions.is_empty());
        assert_eq!(dry.missing_assets_marked, 0);
        assert_eq!(dry.orphan_segments_deleted, 0);
        assert_eq!(
            storage.get_asset_by_path(&missing_path).expect("get").expect("exists").status,
            "active"
        );
        assert_eq!(
            storage.list_asset_segments(&orphan_path, 10).expect("segs").len(),
            1
        );

        // dry_run=false repairs everything without touching disk files
        let fixed = AntiEntropyEngine::repair(&storage, false).expect("repair apply");
        assert!(!fixed.dry_run);
        assert_eq!(fixed.missing_assets_marked, 1);
        assert_eq!(fixed.drifted_assets_refreshed, 1);
        assert!(fixed.orphan_segments_deleted >= 1);
        assert_eq!(fixed.dangling_links_deleted, 1);
        assert_eq!(fixed.zombie_skills_marked, 1);
        assert_eq!(fixed.zombie_mcps_marked, 1);
        assert_eq!(fixed.zombie_artifacts_marked, 1);
        assert_eq!(fixed.expired_memories_archived, 1);
        assert!(
            fixed.after_health_score > fixed.before_health_score + 25.0,
            "自愈后健康分应大幅回升: before={} after={}",
            fixed.before_health_score,
            fixed.after_health_score
        );

        // Disk files must remain untouched
        assert!(keep_file.exists());
        assert!(drifted_file.exists());
        assert_eq!(
            storage
                .get_asset_content(&drifted_str)
                .expect("content")
                .unwrap_or_default()
                .trim(),
            "omega"
        );
        assert!(storage
            .list_asset_segments(&orphan_path, 10)
            .expect("segs after")
            .is_empty());
    }

    #[test]
    fn test_anti_entropy_extract_missing_mcp_local_path_ignores_urls_and_bare_cmds() {
        assert!(extract_missing_mcp_local_path("http", "https://example.com/mcp").is_none());
        assert!(extract_missing_mcp_local_path("stdio", "npx -y @scope/server").is_none());
        assert!(extract_missing_mcp_local_path("stdio", "node /definitely/nonexistent/server.js").is_some());
        assert!(extract_missing_mcp_local_path("stdio", "/definitely/nonexistent/bin --serve").is_some());
    }

    #[test]
    fn test_anti_entropy_stat_fast_path_and_sidecar_skip() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("fast.md");
        std::fs::write(&file, "hello").expect("write hello");
        let file_str = file.to_string_lossy().to_string();
        let (rec, _) = refresh_asset_from_disk(
            storage.provider().as_ref(),
            &file_str,
            "user:tester",
            None,
            DEFAULT_STAT_REFRESH_MAX_BYTES,
        )
        .expect("refresh")
        .expect("record");

        // 同 size + 同 mtime 且已有 content_sha256 -> 快路径返回 false（即使原地恢复 exact mtime）
        let orig_mtime = std::fs::metadata(&file).expect("meta").modified().expect("mtime");
        std::fs::write(&file, "world").expect("overwrite same len");
        let fh = std::fs::OpenOptions::new().write(true).open(&file).expect("open");
        fh.set_modified(orig_mtime).expect("restore mtime");
        drop(fh);
        assert!(
            !asset_needs_refresh(&rec, &file),
            "size+mtime 未变且已有 content_sha256 时应走 stat 快路径返回 false"
        );

        // mtime 变化 -> 返回 true
        let fh = std::fs::OpenOptions::new().write(true).open(&file).expect("open");
        fh.set_modified(orig_mtime + std::time::Duration::from_secs(2))
            .expect("bump mtime");
        drop(fh);
        assert!(
            asset_needs_refresh(&rec, &file),
            "mtime 变化时应返回 true"
        );

        // size 变化（恢复 mtime） -> 返回 true
        std::fs::write(&file, "much longer content").expect("write longer");
        let fh = std::fs::OpenOptions::new().write(true).open(&file).expect("open");
        fh.set_modified(orig_mtime).expect("restore mtime");
        drop(fh);
        assert!(
            asset_needs_refresh(&rec, &file),
            "size 变化时应返回 true"
        );

        // sidecar 路径始终跳过
        let mut sidecar_rec = rec.clone();
        sidecar_rec.path = format!("{}.DB-SHM", file_str);
        assert!(!asset_needs_refresh(&sidecar_rec, &file));
    }

    #[test]
    fn test_anti_entropy_filters_svg_media_without_starving_md_and_rs() {
        assert!(is_optionally_segmentable_media_ext("/a/b/arch.svg"));
        assert!(is_optionally_segmentable_media_ext("/a/b/PHOTO.PNG"));
        assert!(is_optionally_segmentable_media_ext("/a/b/clip.WEBM"));
        assert!(!is_optionally_segmentable_media_ext("/a/b/doc.md"));
        assert!(!is_optionally_segmentable_media_ext("/a/b/main.rs"));

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let body = "x".repeat(120);

        // 插入 210 个超过原 LIMIT 200 的无切片 .svg 资产，以及 1 个 .md 和 1 个 .rs 无切片资产
        let svg_file = dir.path().join("icon_0.svg");
        std::fs::write(&svg_file, format!("<svg>{}</svg>", body)).expect("write svg");
        let md_file = dir.path().join("z_doc.md");
        std::fs::write(&md_file, &body).expect("write md");
        let rs_file = dir.path().join("z_lib.rs");
        std::fs::write(&rs_file, format!("fn main() {{ /* {} */ }}", body)).expect("write rs");

        let sqlite = storage.sqlite_provider().expect("sqlite");
        {
            let conn_mtx = sqlite.conn();
            let conn = conn_mtx.lock().expect("lock");
            for i in 0..210 {
                let p = dir.path().join(format!("icon_{}.svg", i));
                if i > 0 {
                    std::fs::write(&p, format!("<svg>{}</svg>", body)).expect("write svg");
                }
                let p_str = p.to_string_lossy().to_string();
                conn.execute(
                    "INSERT INTO assets (id, path, type, owner, security_level, scan_tier, status, content_text, desc_kv)
                     VALUES (?1, ?2, 'media', 'user:tester', 'internal', 'deep', 'active', ?3, '{}')",
                    rusqlite::params![format!("a-svg-{}", i), p_str, format!("<svg>{}</svg>", body)],
                )
                .expect("insert svg");
            }
            for (id, path) in [("a-md", &md_file), ("a-rs", &rs_file)] {
                let p_str = path.to_string_lossy().to_string();
                conn.execute(
                    "INSERT INTO assets (id, path, type, owner, security_level, scan_tier, status, content_text, desc_kv)
                     VALUES (?1, ?2, 'document', 'user:tester', 'internal', 'deep', 'active', ?3, '{}')",
                    rusqlite::params![id, p_str, body],
                )
                .expect("insert text asset");
            }
        }

        let report = AntiEntropyEngine::audit(&storage).expect("audit");
        let seg_dim = report
            .dimensions
            .iter()
            .find(|d| d.key == "segment_integrity")
            .expect("segment_integrity");
        assert_eq!(
            seg_dim.defect_count, 2,
            "210 个 .svg 不应被误报为缺切片且不得截断后面的 .md/.rs，实际 sample: {:?}",
            seg_dim.sample_items
        );
        assert!(
            seg_dim.sample_items.iter().any(|s| s.trim_end().ends_with("z_doc.md")),
            "expected z_doc.md in {:?}",
            seg_dim.sample_items
        );
        assert!(
            seg_dim.sample_items.iter().any(|s| s.trim_end().ends_with("z_lib.rs")),
            "expected z_lib.rs in {:?}",
            seg_dim.sample_items
        );
        assert!(seg_dim.sample_items.iter().all(|s| !s.trim_end().ends_with(".svg")));
    }

    #[test]
    fn test_anti_entropy_detects_and_rebuilds_fts_mismatch() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        storage
            .insert_memory(&MemoryRecord {
                id: "mem-fts-1".into(),
                memory_type: "note".into(),
                content: "fts consistency check record".into(),
                summary: None,
                source_agent: None,
                source_session: None,
                tags: vec![],
                weight: 0.5,
                pinned: false,
                status: "active".into(),
                embedding: vec![],
                provenance: "unknown".into(),
                confidence: 0.5,
                trust_level: "low".into(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: vec![],
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })
            .expect("insert memory");

        // 人为清空 memories_fts 造成 docsize 与主表行数失步
        let sqlite = storage.sqlite_provider().expect("sqlite");
        let conn_arc = sqlite.conn();
        conn_arc
            .lock()
            .expect("lock")
            .execute("DELETE FROM memories_fts_docsize", [])
            .expect("break fts docsize");

        let before = AntiEntropyEngine::audit(&storage).expect("audit");
        let fts_dim = before
            .dimensions
            .iter()
            .find(|d| d.key == "fts_consistency")
            .expect("fts dim");
        assert_eq!(fts_dim.defect_count, 1);
        assert!(before.health_score < 100.0);

        let fixed = AntiEntropyEngine::repair(&storage, false).expect("repair");
        assert!(fixed.fts_tables_rebuilt.contains(&"memories_fts".to_string()));
        assert_eq!(fixed.after_health_score, 100.0);
    }

    #[test]
    fn test_anti_entropy_repair_syncs_oversized_drifted_asset_stat_and_clears_defect() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let big_file = dir.path().join("oversized.bin");
        let f = std::fs::File::create(&big_file).expect("create sparse file");
        let actual_len = DEFAULT_STAT_REFRESH_MAX_BYTES + 4096;
        f.set_len(actual_len).expect("set_len");
        drop(f);
        let big_path = big_file.to_string_lossy().to_string();

        let rec = AssetRecord {
            id: "asset-oversized-1".to_string(),
            path: big_path.clone(),
            asset_type: "other".to_string(),
            owner: "user:tester".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("oversized binary".to_string()),
            desc_kv: json!({
                "size_bytes": actual_len + 1024,
                "mtime_secs": 1000u64,
                "mtime_nanos": 0u64,
                "content_sha256": "deadbeef"
            }),
            usage: None,
            size_bytes: Some((actual_len + 1024) as i64),
            file_count: None,
            tags: vec![],
            status: "active".to_string(),
        };
        storage.upsert_asset(&rec).expect("upsert oversized asset");

        let before = AntiEntropyEngine::audit(&storage).expect("audit before");
        assert_eq!(before.total_defects, 1);

        let fixed = AntiEntropyEngine::repair(&storage, false).expect("repair");
        assert_eq!(fixed.drifted_assets_refreshed, 1);
        assert_eq!(fixed.after_health_score, 100.0);

        let after = AntiEntropyEngine::audit(&storage).expect("audit after");
        assert_eq!(after.total_defects, 0);

        let refreshed = storage
            .get_asset_by_path(&big_path)
            .expect("get refreshed")
            .expect("exists");
        assert_eq!(refreshed.size_bytes, Some(actual_len as i64));
        assert_eq!(refreshed.desc_kv.get("stat_synced_only"), Some(&json!(true)));
        assert!(refreshed.desc_kv.get("stale_pending").is_none());
        assert!(refreshed.desc_kv.get("content_sha256").is_none());
    }

    #[test]
    fn test_anti_entropy_repair_skips_cow_branch_when_only_advisory_memory_defects() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("body.db");
        let storage = Storage::open(&db_path).expect("open file sqlite");

        storage
            .insert_memory(&MemoryRecord {
                id: "mem-demoted-only".into(),
                memory_type: "note".into(),
                content: "advisory demoted memory".into(),
                summary: None,
                source_agent: None,
                source_session: None,
                tags: vec![],
                weight: 0.3,
                pinned: false,
                status: "active".into(),
                embedding: vec![],
                provenance: "unknown".into(),
                confidence: 0.5,
                trust_level: "low".into(),
                expires_at: None,
                last_verified_at: Some(Utc::now().to_rfc3339()),
                contradiction_refs: vec![],
                access_count: 0,
                last_accessed_at: None,
                demote_count: 2,
                demote_reason: Some("misrecall".into()),
                demoted_at: Some(Utc::now().to_rfc3339()),
            })
            .expect("insert demoted memory");

        let fixed = AntiEntropyEngine::repair(&storage, false).expect("repair");
        assert!(fixed.planned_actions.is_empty());
        assert!(fixed.pre_repair_branch_id.is_none());
    }
}
