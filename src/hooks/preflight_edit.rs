//! 复合编辑前哨 (`preflight_edit`) 与 `PreToolUse` 主动唤醒 (`Wave 2 Req 5`)
//!
//! 零新 SQLite 表 / 零新 SPI / 零新顶层 MCP 工具：
//! 1. `run_preflight_edit`：一次聚合协作锁状态、下游影响爆炸半径、文件相关活跃记忆/排障剧本、
//!    以及 Undo 微快照就绪度，减少大脑多轮串行工具税。
//! 2. `lookup_pre_edit_reactive_hint`：在 `PreToolUse` 放行 `write_file` / `edit_file` 前，
//!    仅针对高爆炸半径（直接引用 `>= 3`）或有高置信历史踩坑记忆的文件，按会话去重注入 1 行风险提示。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::body::AutonomyEnvelope;
use crate::config::Config;
use crate::coordination::CoordinationEngine;
use crate::hooks::bridge_helpers::canonicalize_with_existing_ancestor;
use crate::hooks::shell_guard::normalize_shell_path;
use crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort;
use crate::hooks::undo_checkpoint::{self, MAX_SNAPSHOT_BYTES};
use crate::links::impact::ImpactAnalyzer;
use crate::storage::models::MemoryRecord;
use crate::storage::Storage;

const MAX_ACTIVE_MEMORY_SCAN: usize = 200;
const MAX_RELATED_MEMORIES: usize = 5;
const REACTIVE_DIRECT_DEP_THRESHOLD: usize = 3;
const MIN_REACTIVE_MEM_CONFIDENCE: f32 = 0.70;
const MAX_SEEN_PATHS_PER_SESSION: usize = 64;

#[cfg(unix)]
fn set_owner_only(path: &Path, is_dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if is_dir { 0o700 } else { 0o600 };
    if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        eprintln!(
            "[PreflightEdit][WARN] 设置权限失败 ({}): {}",
            path.display(),
            e
        );
    }
}

#[cfg(not(unix))]
fn set_owner_only(_path: &Path, _is_dir: bool) {}

fn resolve_target_path(path: &str, cwd: Option<&str>) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lex = normalize_shell_path(trimmed, cwd);
    let base = if lex.is_empty() { trimmed } else { lex.as_str() };
    canonicalize_with_existing_ancestor(base)
}

fn is_live_memory(rec: &MemoryRecord, now: DateTime<Utc>) -> bool {
    if rec.status != "active" {
        return false;
    }
    if rec.tags.iter().any(|t| t == "evidence_drifted") {
        return false;
    }
    if let Some(exp) = rec.expires_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(dt) = DateTime::parse_from_rfc3339(exp) {
            if dt.with_timezone(&Utc) <= now {
                return false;
            }
        }
    }
    true
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn match_file_memory_score(rec: &MemoryRecord, resolved: &str, basename: &str) -> u8 {
    let resolved_lower = resolved.to_ascii_lowercase();
    let base_lower = basename.to_ascii_lowercase();
    let mut score = 0u8;

    for tag in &rec.tags {
        let tl = tag.to_ascii_lowercase();
        if let Some(ev) = tl.strip_prefix("evidence:") {
            if ev == resolved_lower {
                score = score.max(4);
            }
        } else if let Some(fp) = tl.strip_prefix("file:") {
            if !base_lower.is_empty() && fp == base_lower {
                score = score.max(3);
            }
        }
    }
    if score == 0 && !base_lower.is_empty() && base_lower.len() >= 5 {
        let hay = format!(
            "{}\n{}",
            rec.summary.as_deref().unwrap_or(""),
            rec.content
        )
        .to_ascii_lowercase();
        if hay.contains(&resolved_lower) {
            score = 2;
        } else if hay.contains(&base_lower) {
            score = 1;
        }
    }
    score
}

fn filter_and_rank_memories(
    records: Vec<MemoryRecord>,
    resolved: &str,
    basename: &str,
    strict_tag_only: bool,
    now: DateTime<Utc>,
) -> Vec<(u8, MemoryRecord)> {
    let mut hits = Vec::new();
    for rec in records {
        if !is_live_memory(&rec, now) {
            continue;
        }
        let score = match_file_memory_score(&rec, resolved, basename);
        if strict_tag_only {
            if score < 3 {
                continue;
            }
            let is_playbook_or_exp = rec.memory_type == "experience"
                || rec
                    .tags
                    .iter()
                    .any(|t| t == "auto_error_fix" || t == "procedural_playbook");
            if !is_playbook_or_exp || rec.confidence < MIN_REACTIVE_MEM_CONFIDENCE {
                continue;
            }
        } else if score == 0 {
            continue;
        }
        hits.push((score, rec));
    }
    hits.sort_by(|a, b| {
        let a_fix = u8::from(a.1.tags.iter().any(|t| t == "auto_error_fix"));
        let b_fix = u8::from(b.1.tags.iter().any(|t| t == "auto_error_fix"));
        (b.0, b_fix, (b.1.confidence * 1000.0) as u32)
            .cmp(&(a.0, a_fix, (a.1.confidence * 1000.0) as u32))
    });
    hits.truncate(MAX_RELATED_MEMORIES);
    hits
}

fn find_related_memories(
    storage: &Storage,
    resolved: &str,
    basename: &str,
    strict_tag_only: bool,
) -> Vec<(u8, MemoryRecord)> {
    let now = Utc::now();
    // 优先走 FTS5 索引检索，失败或无命中时安全回退到有界活跃记忆扫描
    if !basename.trim().is_empty() {
        let stem = Path::new(basename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(basename);
        let fts_query = if stem != basename && !stem.is_empty() {
            format!("{basename} {stem}")
        } else {
            basename.to_string()
        };
        if let Ok(fts_records) = storage.search_memories_fts(&fts_query, 32) {
            let hits = filter_and_rank_memories(fts_records, resolved, basename, strict_tag_only, now);
            if !hits.is_empty() {
                return hits;
            }
        }
    }
    let Ok(records) = storage.list_all_active_memories(MAX_ACTIVE_MEMORY_SCAN) else {
        return Vec::new();
    };
    filter_and_rank_memories(records, resolved, basename, strict_tag_only, now)
}

/// 一次性聚合编辑前 4 项关键上下文：锁状态、影响半径、相关记忆/剧本、Undo 快照就绪度。
pub fn run_preflight_edit(
    cfg: &Config,
    storage: &Storage,
    path: &str,
    cwd: Option<&str>,
    session_id: Option<&str>,
    max_depth: usize,
) -> Result<Value> {
    let resolved = resolve_target_path(path, cwd);
    if resolved.is_empty() {
        bail!("action=preflight_edit 必须提供 path（或别名 target）");
    }
    let basename = Path::new(&resolved)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();

    let forbidden_reason = AutonomyEnvelope::is_forbidden_target(&resolved);

    let coord = CoordinationEngine::new(storage.provider().clone());
    let lock_info = coord.check_path_lock(&resolved).ok().flatten();
    let locked = lock_info.is_some();

    let impact_depth = max_depth.clamp(1, 3);
    let impact = ImpactAnalyzer::new(Arc::new(storage.clone()))
        .analyze_impact(&resolved, impact_depth)
        .ok();
    let direct_count = impact
        .as_ref()
        .map(|i| i.direct_dependents.len())
        .unwrap_or(0);
    let indirect_count = impact
        .as_ref()
        .map(|i| i.indirect_dependents.len())
        .unwrap_or(0);
    let impact_risk = impact
        .as_ref()
        .map(|i| i.risk_level.as_str())
        .unwrap_or("UNKNOWN");
    let top_direct: Vec<Value> = impact
        .as_ref()
        .map(|i| {
            i.direct_dependents
                .iter()
                .take(5)
                .map(|d| {
                    json!({
                        "node_id": d.node_id,
                        "node_type": d.node_type,
                        "relation": d.relation,
                        "confidence": d.confidence,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let related_raw = find_related_memories(storage, &resolved, &basename, false);
    let related_memories: Vec<Value> = related_raw
        .into_iter()
        .map(|(match_score, rec)| {
            json!({
                "id": rec.id,
                "memory_type": rec.memory_type,
                "summary": rec.summary.unwrap_or_else(|| truncate_chars(rec.content.trim(), 120)),
                "confidence": rec.confidence,
                "tags": rec.tags,
                "match_score": match_score,
            })
        })
        .collect();

    let file_meta = fs::symlink_metadata(Path::new(&resolved)).ok();
    let file_exists = file_meta.is_some();
    let undo_eligible = forbidden_reason.is_none()
        && file_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_file() && m.len() <= MAX_SNAPSHOT_BYTES);
    let undo_list = undo_checkpoint::list_snapshots(cfg, session_id, Some(&resolved), 3).ok();
    let snapshot_count = undo_list
        .as_ref()
        .and_then(|v| v.get("returned").and_then(|x| x.as_u64()))
        .unwrap_or(0);
    let latest_snapshot_id = undo_list
        .as_ref()
        .and_then(|v| v.get("snapshots")?.get(0)?.get("snapshot_id")?.as_str())
        .map(str::to_string);

    let overall_risk = if forbidden_reason.is_some() {
        "BLOCKED_FORBIDDEN"
    } else if locked {
        "BLOCKED_LOCK"
    } else if matches!(impact_risk, "HIGH" | "CRITICAL") || direct_count >= 5 {
        "HIGH"
    } else if impact_risk == "MEDIUM" || direct_count >= REACTIVE_DIRECT_DEP_THRESHOLD || !related_memories.is_empty() {
        "MEDIUM"
    } else {
        "LOW"
    };

    let mut recommendations = Vec::new();
    if let Some(reason) = forbidden_reason {
        recommendations.push(format!("禁止编辑：命中 L3 安全红线 ({reason})"));
    }
    if locked {
        recommendations.push("存在活跃协作锁：编辑前请先确认持锁方或等待释放".to_string());
    }
    if direct_count >= REACTIVE_DIRECT_DEP_THRESHOLD {
        recommendations.push(format!(
            "上游/下游存在 {direct_count} 处直接依赖，修改后务必运行相关验证测试"
        ));
    }
    if !related_memories.is_empty() {
        recommendations.push(format!(
            "命中 {} 条相关活跃记忆/排障剧本，建议结合历史经验避免踩坑",
            related_memories.len()
        ));
    }
    if undo_eligible {
        recommendations.push("支持自动 Pre-Write 微快照，出错可通过 body_state(action='undo_rollback') 撤回".to_string());
    }

    record_feature_event_with_storage_best_effort(
        storage,
        "preflight_edit",
        "mcp",
        "preflight_edit",
        "preflight_check",
        overall_risk,
        &format!(
            "direct_deps={direct_count};memories={};undo_eligible={undo_eligible}",
            related_memories.len()
        ),
    );

    Ok(json!({
        "path": resolved,
        "file_exists": file_exists,
        "overall_risk": overall_risk,
        "forbidden": forbidden_reason.is_some(),
        "forbidden_reason": forbidden_reason,
        "lock": {
            "locked": locked,
            "info": lock_info,
        },
        "impact": {
            "risk_level": impact_risk,
            "direct_dependents_count": direct_count,
            "indirect_dependents_count": indirect_count,
            "direct_dependents": top_direct,
        },
        "related_memories": related_memories,
        "undo": {
            "eligible": undo_eligible,
            "snapshot_count": snapshot_count,
            "latest_snapshot_id": latest_snapshot_id,
        },
        "recommendations": recommendations,
    }))
}

fn seen_hint_path(cfg: &Config, session_id: &str) -> PathBuf {
    let safe: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    cfg.effective_temp_dir()
        .join("preflight_hints")
        .join(format!("{safe}.json"))
}

fn mark_path_hinted_once(cfg: &Config, session_id: &str, resolved: &str) -> bool {
    let sid = session_id.trim();
    if sid.is_empty() {
        return true;
    }
    let path = seen_hint_path(cfg, sid);
    let mut seen: Vec<String> = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default();
    if seen.iter().any(|s| s == resolved) {
        return false;
    }
    seen.push(resolved.to_string());
    if seen.len() > MAX_SEEN_PATHS_PER_SESSION {
        let drop_n = seen.len() - MAX_SEEN_PATHS_PER_SESSION;
        seen.drain(0..drop_n);
    }
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!(
                "[PreflightEdit][WARN] 创建提示去重目录失败 ({}): {}",
                parent.display(),
                e
            );
            return true;
        }
        set_owner_only(parent, true);
    }
    if let Ok(json_bytes) = serde_json::to_vec(&seen) {
        if let Err(e) = fs::write(&path, json_bytes) {
            eprintln!(
                "[PreflightEdit][WARN] 写入提示去重缓存失败 ({}): {}",
                path.display(),
                e
            );
        } else {
            set_owner_only(&path, false);
        }
    }
    true
}

/// `PreToolUse` 编辑前主动唤醒：仅在高爆炸半径（直接引用 `>= 3`）或有高置信历史踩坑记忆时，
/// 每会话每文件最多注入 1 行风险提示，避免噪音。
pub(crate) fn lookup_pre_edit_reactive_hint(
    cfg: &Config,
    storage: &Storage,
    session_id: &str,
    path: &str,
    cwd: Option<&str>,
) -> Option<String> {
    let resolved = resolve_target_path(path, cwd);
    if resolved.is_empty() || AutonomyEnvelope::is_forbidden_target(&resolved).is_some() {
        return None;
    }
    let basename = Path::new(&resolved)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&resolved);

    let impact = ImpactAnalyzer::new(Arc::new(storage.clone()))
        .analyze_impact(&resolved, 1)
        .ok();
    let direct_deps: Vec<String> = impact
        .as_ref()
        .map(|i| {
            i.direct_dependents
                .iter()
                .map(|d| {
                    Path::new(&d.node_id)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&d.node_id)
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    let high_blast = direct_deps.len() >= REACTIVE_DIRECT_DEP_THRESHOLD;

    let mem_hits = find_related_memories(storage, &resolved, basename, true);
    let top_mem = mem_hits.first().map(|(_, rec)| {
        rec.summary
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(rec.content.trim())
            .to_string()
    });

    if !high_blast && top_mem.is_none() {
        return None;
    }
    if !mark_path_hinted_once(cfg, session_id, &resolved) {
        return None;
    }

    let mut parts = Vec::new();
    if high_blast {
        let preview: Vec<&str> = direct_deps.iter().take(3).map(String::as_str).collect();
        parts.push(format!(
            "下游直接引用 {} 处 ({})",
            direct_deps.len(),
            preview.join(", ")
        ));
    }
    if let Some(tip) = top_mem {
        parts.push(format!("历史避坑: {}", truncate_chars(&tip, 100)));
    }
    record_feature_event_with_storage_best_effort(
        storage,
        "preflight_edit",
        "hooks",
        "edit_file",
        "pre_edit_hint",
        "hint_injected",
        &format!("direct_deps={};has_mem={}", direct_deps.len(), !mem_hits.is_empty()),
    );
    Some(format!("🧭 [编辑前风险感知] {} {}", basename, parts.join(" | ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::MemoryRecord;
    use tempfile::TempDir;

    fn test_storage(tmp: &TempDir) -> (Config, Storage) {
        let mut cfg = Config::default();
        cfg.workspace.temp_dir = tmp.path().join("tmp");
        let db = tmp.path().join("preflight.db");
        let storage = Storage::open(&db).expect("open storage");
        (cfg, storage)
    }

    #[test]
    fn reactive_hint_silent_for_plain_file_and_dedups_for_high_risk() {
        let tmp = TempDir::new().expect("tempdir");
        let (cfg, storage) = test_storage(&tmp);

        let plain = tmp.path().join("plain.txt");
        fs::write(&plain, "hello\n").expect("write plain");
        assert!(lookup_pre_edit_reactive_hint(
            &cfg,
            &storage,
            "sess-pf",
            &plain.to_string_lossy(),
            None
        )
        .is_none());

        let hot = tmp.path().join("hot_core.rs");
        fs::write(&hot, "pub fn core() {}\n").expect("write hot");
        let hot_str = hot.to_string_lossy().into_owned();
        let mem = MemoryRecord {
            id: "mem-hot-1".to_string(),
            memory_type: "experience".to_string(),
            content: "Always update schema checks after changing hot_core.rs".to_string(),
            summary: Some("修改 hot_core.rs 须同步校验 schema".to_string()),
            source_agent: Some("test".to_string()),
            source_session: Some("sess-pf".to_string()),
            tags: vec![
                "auto_error_fix".to_string(),
                "file:hot_core.rs".to_string(),
                format!("evidence:{hot_str}"),
            ],
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "auto_error_fix".to_string(),
            confidence: 0.9,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage.insert_memory(&mem).expect("insert memory");

        let pre = run_preflight_edit(&cfg, &storage, &hot_str, None, Some("sess-pf"), 2)
            .expect("preflight");
        assert_eq!(pre["overall_risk"], "MEDIUM");
        assert_eq!(pre["undo"]["eligible"], true);
        assert_eq!(pre["related_memories"].as_array().expect("mems").len(), 1);

        let h1 = lookup_pre_edit_reactive_hint(&cfg, &storage, "sess-pf", &hot_str, None);
        assert!(h1.is_some());
        assert!(h1.expect("hint").contains("编辑前风险感知"));

        // 同一会话第二次编辑同一文件不再重复提醒
        let h2 = lookup_pre_edit_reactive_hint(&cfg, &storage, "sess-pf", &hot_str, None);
        assert!(h2.is_none());
    }
}
