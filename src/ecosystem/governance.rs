//! Multi-Agent 沉淀资产统一注册表与 4 维碰撞防重治理（Requirement 5）。
//!
//! 核心目标：
//! 1. 消除 `skills_catalog` / `mcp_catalog` 的 last-writer-wins 静默覆盖，
//!    统一在 `agent_artifacts` 中保留完整 `source_agent` 与 `location`；
//! 2. 4 维碰撞检测：同名异源冲突 / 异名同哈希重复 / 描述语义重叠（ASCII token + CJK bigram Jaccard）/ 实证环境端口或路径冲突；
//! 3. 新建前防撞预检（`check_before_create`），返回碰撞告警与可复用候选；
//! 4. 权威版本晋升收敛（`promote_canonical`），只更新元数据与状态，绝不物理删除源文件。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};
use crate::storage::models::{AgentArtifactRecord, ArtifactCollision, ChangeRecord};
use crate::storage::Storage;

pub use super::governance_collision::{
    detect_collisions, detect_collisions_in_storage, jaccard_similarity, tokenize_for_similarity,
};
use super::governance_collision::paths_overlap;
pub use super::governance_scan::{default_scan_sources, sync_all_artifacts, sync_from_sources};
use super::governance_scan::extract_port_from_text;

pub const DEFAULT_SEMANTIC_OVERLAP_THRESHOLD: f64 = 0.40;
pub(super) const MAX_ARTIFACTS_QUERY: usize = 5000;
/// 受支持的资产类型
pub const VALID_ARTIFACT_KINDS: &[&str] = &["skill", "mcp", "script", "verify_env"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArtifactScanSources {
    /// `(source_agent, root_dir)`
    pub skill_roots: Vec<(String, PathBuf)>,
    /// `(source_agent, config_file)`
    pub mcp_configs: Vec<(String, PathBuf)>,
    /// `(source_agent, root_dir)`
    pub script_roots: Vec<(String, PathBuf)>,
    /// 显式实证环境条目
    pub verify_envs: Vec<VerifyEnvSpec>,
    /// 扫描包含 `docker-compose.yml` / `compose.yaml` 的目录集合
    pub verify_env_roots: Vec<(String, PathBuf)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyEnvSpec {
    pub name: String,
    pub source_agent: String,
    pub location: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub listen_port: Option<i32>,
    #[serde(default)]
    pub content_sha256: String,
    #[serde(default)]
    pub metadata_json: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArtifactSyncReport {
    pub skills_synced: usize,
    pub mcps_synced: usize,
    pub scripts_synced: usize,
    pub verify_envs_synced: usize,
    pub total_synced: usize,
    pub missing_marked: usize,
    pub sanitized_env_keys: usize,
    pub active_collisions: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateCheckRequest {
    pub artifact_kind: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content_sha256: Option<String>,
    #[serde(default)]
    pub listen_port: Option<i32>,
    #[serde(default)]
    pub location: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCheckReport {
    pub allowed_without_warning: bool,
    pub has_blocking_conflict: bool,
    pub collisions: Vec<ArtifactCollision>,
    pub reusable_candidates: Vec<AgentArtifactRecord>,
    pub recommendation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromoteCanonicalReport {
    pub canonical: AgentArtifactRecord,
    pub superseded: Vec<AgentArtifactRecord>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollisionReport {
    pub total_artifacts: usize,
    pub total_collisions: usize,
    pub by_dimension: BTreeMap<String, usize>,
    pub collisions: Vec<ArtifactCollision>,
}

/// 生成确定性资产主键：同一 `(kind, canonical_name, source_agent, location)` 恒定映射，异源/异路径绝不互相覆盖。
pub fn make_artifact_id(
    artifact_kind: &str,
    canonical_name: &str,
    source_agent: &str,
    location: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(artifact_kind.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b"\0");
    hasher.update(normalize_name_key(canonical_name).as_bytes());
    hasher.update(b"\0");
    hasher.update(source_agent.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b"\0");
    hasher.update(normalize_location(location).as_bytes());
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect();
    format!("art-{}", &hex[..16])
}

/// 标准化名称用于碰撞对比（忽略大小写，统一 `-`/`_`/空白为 `-`）。
pub fn normalize_name_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if matches!(ch, '-' | '_' | ' ' | '\t') {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_dash = false;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn normalize_location(location: &str) -> String {
    let trimmed = location.trim();
    if trimmed.len() > 1 {
        trimmed.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn normalize_artifact_kind(kind: &str) -> Result<String> {
    let k = kind.trim().to_ascii_lowercase();
    let mapped = match k.as_str() {
        "skill" | "skills" => "skill",
        "mcp" | "mcp_server" | "mcps" => "mcp",
        "script" | "scripts" | "tool" => "script",
        "verify_env" | "env" | "environment" => "verify_env",
        other => bail!(
            "不支持的 artifact_kind '{}'（可选: skill | mcp | script | verify_env）",
            other
        ),
    };
    Ok(mapped.to_string())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

pub(super) fn sanitize_description(raw: &str) -> String {
    let cleaned = PromptInjectionScanner::scan_and_sanitize(raw.trim()).sanitized;
    SecretRedactor::redact(&cleaned)
}

/// 新建前防撞预检：检查候选名称/描述/哈希/端口/路径与现有活跃资产的 4 维碰撞情况。
pub fn check_before_create(
    storage: &Storage,
    req: &CreateCheckRequest,
) -> Result<CreateCheckReport> {
    let kind = normalize_artifact_kind(&req.artifact_kind)?;
    let name = req.name.trim();
    if name.is_empty() {
        bail!("name 不能为空");
    }
    let candidate_id = "__candidate__".to_string();
    let candidate = AgentArtifactRecord {
        id: candidate_id.clone(),
        artifact_kind: kind,
        canonical_name: name.to_string(),
        source_agent: "candidate".to_string(),
        location: normalize_location(req.location.as_deref().unwrap_or("")),
        description: sanitize_description(&req.description),
        content_sha256: req
            .content_sha256
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string(),
        listen_port: req.listen_port,
        is_canonical: false,
        status: "active".to_string(),
        discovered_at: String::new(),
        updated_at: String::new(),
        metadata_json: serde_json::json!({}),
    };

    let mut pool = storage.list_agent_artifacts(None, Some("active"), MAX_ARTIFACTS_QUERY)?;
    pool.push(candidate);

    let collisions: Vec<ArtifactCollision> =
        detect_collisions(&pool, DEFAULT_SEMANTIC_OVERLAP_THRESHOLD, false)
            .into_iter()
            .filter(|c| c.related_artifacts.iter().any(|r| r.id == candidate_id))
            .map(|mut c| {
                c.related_artifacts.retain(|r| r.id != candidate_id);
                c
            })
            .filter(|c| !c.related_artifacts.is_empty())
            .collect();

    let mut seen_ids = HashSet::new();
    let mut reusable_candidates = Vec::new();
    for c in &collisions {
        for r in &c.related_artifacts {
            if seen_ids.insert(r.id.clone()) {
                reusable_candidates.push(r.clone());
            }
        }
    }
    reusable_candidates.sort_by(|a, b| b.is_canonical.cmp(&a.is_canonical).then(a.id.cmp(&b.id)));

    let has_blocking_conflict = collisions.iter().any(|c| c.severity == "high");
    let allowed_without_warning = collisions.is_empty();
    let recommendation = if allowed_without_warning {
        "未检测到重复或碰撞，可以安全新建。".to_string()
    } else if has_blocking_conflict {
        format!(
            "检测到 {} 项高危冲突/重复，强烈建议优先复用已有候选（{} 个），避免重复造轮子或端口/路径冲突。",
            collisions.iter().filter(|c| c.severity == "high").count(),
            reusable_candidates.len()
        )
    } else {
        format!(
            "检测到 {} 项语义重叠告警，建议先核验已有候选（{} 个）是否可直接复用或扩展。",
            collisions.len(),
            reusable_candidates.len()
        )
    };

    Ok(CreateCheckReport {
        allowed_without_warning,
        has_blocking_conflict,
        collisions,
        reusable_candidates,
        recommendation,
    })
}

/// 晋升唯一权威版本，并将同组冲突/重复条目降标为 `superseded`（绝不物理删除源文件）。
pub fn promote_canonical(storage: &Storage, artifact_id: &str) -> Result<PromoteCanonicalReport> {
    let target_id = artifact_id.trim();
    if target_id.is_empty() {
        bail!("artifact_id 不能为空");
    }
    let Some(mut target) = storage.get_agent_artifact(target_id)? else {
        bail!("未找到资产记录: {}", target_id);
    };

    let target_norm_name = normalize_name_key(&target.canonical_name);
    let target_hash = target.content_sha256.trim().to_string();
    let target_loc = normalize_location(&target.location);
    let now = chrono::Utc::now().to_rfc3339();

    let all = storage.list_agent_artifacts(None, None, MAX_ARTIFACTS_QUERY)?;
    let mut superseded = Vec::new();
    let mut superseded_ids = Vec::new();

    for mut other in all {
        if other.id == target.id || other.status == "missing" {
            continue;
        }
        let same_name = other.artifact_kind == target.artifact_kind
            && normalize_name_key(&other.canonical_name) == target_norm_name;
        let same_hash = !target_hash.is_empty() && other.content_sha256.trim() == target_hash;
        let same_env_port = target.artifact_kind == "verify_env"
            && other.artifact_kind == "verify_env"
            && target.listen_port.is_some()
            && target.listen_port == other.listen_port;
        let same_env_path = target.artifact_kind == "verify_env"
            && other.artifact_kind == "verify_env"
            && paths_overlap(&target_loc, &other.location);

        let reason = if same_name {
            "same_name_conflict"
        } else if same_hash {
            "duplicate_content_hash"
        } else if same_env_port || same_env_path {
            "env_port_or_path_conflict"
        } else {
            continue;
        };

        if let Some(obj) = other.metadata_json.as_object_mut() {
            obj.insert("superseded_by".to_string(), serde_json::json!(target.id));
            obj.insert("superseded_at".to_string(), serde_json::json!(now));
            obj.insert("superseded_reason".to_string(), serde_json::json!(reason));
        } else {
            other.metadata_json = serde_json::json!({
                "superseded_by": target.id,
                "superseded_at": now,
                "superseded_reason": reason,
            });
        }
        other.is_canonical = false;
        other.status = "superseded".to_string();
        storage.set_agent_artifact_canonical_state(
            &other.id,
            false,
            "superseded",
            &other.metadata_json,
        )?;
        superseded_ids.push(other.id.clone());
        superseded.push(other);
    }

    if let Some(obj) = target.metadata_json.as_object_mut() {
        obj.insert("promoted_at".to_string(), serde_json::json!(now));
        obj.insert("superseded_ids".to_string(), serde_json::json!(superseded_ids));
        obj.remove("superseded_by");
        obj.remove("superseded_at");
        obj.remove("superseded_reason");
    } else {
        target.metadata_json = serde_json::json!({
            "promoted_at": now,
            "superseded_ids": superseded_ids,
        });
    }
    target.is_canonical = true;
    target.status = "active".to_string();
    storage.set_agent_artifact_canonical_state(
        &target.id,
        true,
        "active",
        &target.metadata_json,
    )?;

    if let Err(err) = storage.record_change(&ChangeRecord {
        id: None,
        change_type: "artifact_promoted".to_string(),
        target: target.id.clone(),
        description: Some(format!(
            "Promoted canonical {} '{}' ({}), superseded {} sibling(s)",
            target.artifact_kind,
            target.canonical_name,
            target.source_agent,
            superseded.len()
        )),
        details: serde_json::json!({
            "canonical_id": target.id,
            "artifact_kind": target.artifact_kind,
            "canonical_name": target.canonical_name,
            "superseded_ids": superseded_ids,
            "physical_files_deleted": false,
        }),
        source: "ecosystem_governance".to_string(),
        source_session: None,
        created_at: None,
    }) {
        eprintln!(
            "[Ecosystem][WARN] 记录 artifact_promoted 变更日志失败 ({}): {}",
            target.id, err
        );
    }

    Ok(PromoteCanonicalReport {
        note: "已完成权威版本元数据晋升收敛；所有源文件均保持原样，未执行任何物理删除。".to_string(),
        canonical: target,
        superseded,
    })
}

/// 供 `placement::PlacementEngine::suggest` 联动调用：若待建对象与已登记资产撞名/撞语义/撞路径，返回告警摘要。
pub fn suggest_placement_warnings(
    storage: &Storage,
    object_type: &str,
    name: &str,
    intent: &str,
    suggested_path: &Path,
) -> Vec<String> {
    let lower_type = object_type.trim().to_ascii_lowercase();
    let lower_intent = intent.to_ascii_lowercase();
    let mapped_kind = match lower_type.as_str() {
        "skill" => Some("skill"),
        "script" => Some("script"),
        "mcp" | "mcp_server" => Some("mcp"),
        "verify_env" | "env" => Some("verify_env"),
        _ if lower_intent.contains("skill") || lower_intent.contains("技能") => Some("skill"),
        _ if lower_intent.contains("mcp") => Some("mcp"),
        _ if lower_intent.contains("实证环境") || lower_intent.contains("verify_env") => {
            Some("verify_env")
        }
        _ => None,
    };
    let Some(kind) = mapped_kind else {
        return Vec::new();
    };
    let req = CreateCheckRequest {
        artifact_kind: kind.to_string(),
        name: name.to_string(),
        description: intent.to_string(),
        content_sha256: None,
        listen_port: extract_port_from_text(intent),
        location: Some(suggested_path.to_string_lossy().to_string()),
    };
    let Ok(rep) = check_before_create(storage, &req) else {
        return Vec::new();
    };
    if rep.allowed_without_warning {
        return Vec::new();
    }
    let mut warnings: Vec<String> = rep
        .collisions
        .iter()
        .take(5)
        .map(|c| format!("[{}] {}", c.dimension, c.summary))
        .collect();
    if !rep.reusable_candidates.is_empty() {
        let names: Vec<String> = rep
            .reusable_candidates
            .iter()
            .take(3)
            .map(|r| format!("{}({})", r.canonical_name, r.source_agent))
            .collect();
        warnings.push(format!("建议优先复用既有候选: {}", names.join(", ")));
    }
    warnings
}

/// 供 `body/policy.rs` 复用的 `body_state` 资产治理动作策略分类。
pub fn classify_body_state_artifact_action(
    state_action: &str,
    args: &serde_json::Value,
) -> Option<(String, Option<String>, bool)> {
    let pick_target = || {
        ["artifact_id", "name", "location", "target"]
            .iter()
            .find_map(|key| {
                args.get(*key)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
    };
    match state_action {
        "artifacts_sync"
        | "artifacts_collisions"
        | "artifact_check_create"
        | "artifact_promote_canonical" => Some((state_action.to_string(), pick_target(), false)),
        _ => None,
    }
}

/// 供 `api/mcp_tools/body_handlers.rs` 复用的 `body_state` 资产治理动作分发（控制主文件 < 1000L）。
pub fn dispatch_body_state_artifact_action(
    storage: &Storage,
    action: &str,
    args: &serde_json::Value,
) -> Result<String> {
    match action {
        "artifacts_sync" => {
            let rep = sync_all_artifacts(storage)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        "artifacts_collisions" => {
            let kind = args.get("artifact_kind").and_then(|v| v.as_str());
            let include_superseded = args
                .get("include_superseded")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let rep = detect_collisions_in_storage(storage, kind, include_superseded)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        "artifact_check_create" => {
            let kind = args
                .get("artifact_kind")
                .or_else(|| args.get("kind"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("artifact_check_create 需要 artifact_kind"))?;
            let name = args
                .get("name")
                .or_else(|| args.get("target"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("artifact_check_create 需要 name"))?;
            let req = CreateCheckRequest {
                artifact_kind: kind.to_string(),
                name: name.to_string(),
                description: args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                content_sha256: args
                    .get("content_sha256")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                listen_port: args
                    .get("listen_port")
                    .and_then(|v| v.as_i64())
                    .and_then(|p| i32::try_from(p).ok()),
                location: args
                    .get("location")
                    .or_else(|| args.get("path"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            };
            let rep = check_before_create(storage, &req)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        "artifact_promote_canonical" => {
            let id = args
                .get("artifact_id")
                .or_else(|| args.get("target"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("artifact_promote_canonical 需要 artifact_id"))?;
            let rep = promote_canonical(storage, id)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        _ => bail!("未知 body_state action: {}", action),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_four_dimension_collisions_zero_silent_overwrite_and_promote() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let storage = Storage::open_in_memory().expect("open_in_memory");

        // 1. 多 Agent 同名不同内容 Skill -> 零静默覆盖 + same_name_conflict
        let claude_skills = tmp.path().join("claude_skills");
        let agy_skills = tmp.path().join("agy_skills");
        let s1 = claude_skills.join("pg-tuning");
        let s2 = agy_skills.join("pg-tuning");
        fs::create_dir_all(&s1).expect("mkdir s1");
        fs::create_dir_all(&s2).expect("mkdir s2");
        fs::write(
            s1.join("SKILL.md"),
            "---\nname: pg-tuning\ndescription: PostgreSQL autovacuum tuning guide for production\n---\n# v1\n",
        )
        .expect("write s1");
        fs::write(
            s2.join("SKILL.md"),
            "---\nname: pg-tuning\ndescription: PostgreSQL WAL checkpoint and memory tuning playbook\n---\n# v2\n",
        )
        .expect("write s2");

        // 2. 异名同内容哈希完全重复 Script -> duplicate_content_hash
        let scripts_dir = tmp.path().join("scripts");
        fs::create_dir_all(&scripts_dir).expect("mkdir scripts");
        let script_body = "#!/usr/bin/env bash\n# Export database metrics snapshot\necho ok\n";
        fs::write(scripts_dir.join("export_metrics_a.sh"), script_body).expect("write script a");
        fs::write(scripts_dir.join("backup_exporter_b.sh"), script_body).expect("write script b");

        // 3. 异名语义重叠 MCP / Script -> semantic_overlap
        let mcp_cfg = tmp.path().join("mcp_config.json");
        fs::write(
            &mcp_cfg,
            r#"{
  "mcpServers": {
    "pg-slow-query-mcp": {
      "command": "node",
      "args": ["slow_sql.js"],
      "description": "PostgreSQL 慢查询诊断与索引优化分析",
      "env": { "PG_PASSWORD": "must-not-leak-secret" }
    }
  }
}"#,
        )
        .expect("write mcp");
        fs::write(
            scripts_dir.join("slow_sql_diag.py"),
            "# PostgreSQL 慢查询诊断与索引优化分析\nprint('ok')\n",
        )
        .expect("write slow_sql_diag");

        // 4. 撞端口 + 撞路径实证环境 -> env_port_or_path_conflict
        let env_dir_a = tmp.path().join("envs").join("pg17_bench");
        let env_dir_b = tmp.path().join("envs").join("pg17_bench_copy");
        let env_dir_nested = env_dir_a.join("sub_env");
        let sources = ArtifactScanSources {
            skill_roots: vec![
                ("claude".to_string(), claude_skills),
                ("antigravity".to_string(), agy_skills),
            ],
            mcp_configs: vec![("antigravity".to_string(), mcp_cfg)],
            script_roots: vec![("host_shared".to_string(), scripts_dir)],
            verify_envs: vec![
                VerifyEnvSpec {
                    name: "pg17_bench".to_string(),
                    source_agent: "claude".to_string(),
                    location: env_dir_a.to_string_lossy().to_string(),
                    description: "PostgreSQL 17 实证压测环境".to_string(),
                    listen_port: Some(15432),
                    content_sha256: String::new(),
                    metadata_json: serde_json::json!({}),
                },
                VerifyEnvSpec {
                    name: "pg17_bench_copy".to_string(),
                    source_agent: "codex".to_string(),
                    location: env_dir_b.to_string_lossy().to_string(),
                    description: "Another PG17 sandbox on same port".to_string(),
                    listen_port: Some(15432),
                    content_sha256: String::new(),
                    metadata_json: serde_json::json!({}),
                },
                VerifyEnvSpec {
                    name: "pg17_sub".to_string(),
                    source_agent: "hermes".to_string(),
                    location: env_dir_nested.to_string_lossy().to_string(),
                    description: "Nested env dir".to_string(),
                    listen_port: Some(15433),
                    content_sha256: String::new(),
                    metadata_json: serde_json::json!({}),
                },
            ],
            verify_env_roots: Vec::new(),
        };

        let sync_rep = sync_from_sources(&storage, &sources).expect("sync_from_sources");
        assert_eq!(sync_rep.skills_synced, 2, "同名异源 Skill 必须全部保留，零静默覆盖");
        assert_eq!(sync_rep.mcps_synced, 1);
        assert_eq!(sync_rep.scripts_synced, 3);
        assert_eq!(sync_rep.verify_envs_synced, 3);
        assert_eq!(sync_rep.sanitized_env_keys, 1);

        let all = storage
            .list_agent_artifacts(None, None, 100)
            .expect("list artifacts");
        assert_eq!(all.len(), 9);
        assert!(
            !serde_json::to_string(&all)
                .expect("serialize")
                .contains("must-not-leak-secret"),
            "严禁持久化明文 env 密钥"
        );

        let col_rep =
            detect_collisions_in_storage(&storage, None, false).expect("detect collisions");
        assert!(
            col_rep.by_dimension.get("same_name_conflict").copied().unwrap_or(0) >= 1,
            "应检出 same_name_conflict: {:?}",
            col_rep.by_dimension
        );
        assert!(
            col_rep
                .by_dimension
                .get("duplicate_content_hash")
                .copied()
                .unwrap_or(0)
                >= 1,
            "应检出 duplicate_content_hash: {:?}",
            col_rep.by_dimension
        );
        assert!(
            col_rep
                .by_dimension
                .get("semantic_overlap")
                .copied()
                .unwrap_or(0)
                >= 1,
            "应检出 semantic_overlap (MCP vs Script): {:?}",
            col_rep.by_dimension
        );
        assert!(
            col_rep
                .by_dimension
                .get("env_port_or_path_conflict")
                .copied()
                .unwrap_or(0)
                >= 2,
            "应同时检出端口与路径冲突: {:?}",
            col_rep.by_dimension
        );

        // check_before_create 应给出复用建议
        let check = check_before_create(
            &storage,
            &CreateCheckRequest {
                artifact_kind: "skill".to_string(),
                name: "pg-tuning".to_string(),
                description: "PostgreSQL performance tuning".to_string(),
                content_sha256: None,
                listen_port: None,
                location: None,
            },
        )
        .expect("check_before_create");
        assert!(!check.allowed_without_warning);
        assert!(check.has_blocking_conflict);
        assert_eq!(check.reusable_candidates.len(), 2);

        // promote_canonical 正确晋升并降标兄弟条目（不删物理文件）
        let target = all
            .iter()
            .find(|a| a.artifact_kind == "skill" && a.source_agent == "claude")
            .expect("claude skill")
            .clone();
        let promoted = promote_canonical(&storage, &target.id).expect("promote");
        assert!(promoted.canonical.is_canonical);
        assert_eq!(promoted.canonical.status, "active");
        assert_eq!(promoted.superseded.len(), 1);
        assert_eq!(promoted.superseded[0].status, "superseded");
        assert_eq!(
            promoted.superseded[0]
                .metadata_json
                .get("superseded_by")
                .and_then(|v| v.as_str()),
            Some(target.id.as_str())
        );
        assert!(s2.join("SKILL.md").is_file(), "晋升绝不能物理删除源文件");

        // 晋升后该 Skill 的活跃 same_name_conflict 应收敛消除
        let after_cols =
            detect_collisions_in_storage(&storage, Some("skill"), false).expect("after promote");
        assert_eq!(
            after_cols
                .by_dimension
                .get("same_name_conflict")
                .copied()
                .unwrap_or(0),
            0
        );
    }

    #[test]
    fn test_rescan_preserves_canonical_and_superseded_state() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let root_a = tmp.path().join("a");
        let root_b = tmp.path().join("b");
        fs::create_dir_all(root_a.join("dup")).expect("mkdir a");
        fs::create_dir_all(root_b.join("dup")).expect("mkdir b");
        fs::write(
            root_a.join("dup/SKILL.md"),
            "---\nname: dup\ndescription: alpha\n---\n",
        )
        .expect("write a");
        fs::write(
            root_b.join("dup/SKILL.md"),
            "---\nname: dup\ndescription: beta\n---\n",
        )
        .expect("write b");

        let sources = ArtifactScanSources {
            skill_roots: vec![
                ("claude".to_string(), root_a),
                ("codex".to_string(), root_b),
            ],
            ..Default::default()
        };
        sync_from_sources(&storage, &sources).expect("first sync");
        let all = storage
            .list_agent_artifacts(Some("skill"), None, 20)
            .expect("list");
        let winner = all
            .iter()
            .find(|a| a.source_agent == "claude")
            .expect("winner")
            .id
            .clone();
        promote_canonical(&storage, &winner).expect("promote");

        sync_from_sources(&storage, &sources).expect("second sync");
        let reloaded = storage
            .list_agent_artifacts(Some("skill"), None, 20)
            .expect("relist");
        let w = reloaded.iter().find(|a| a.source_agent == "claude").expect("w");
        let l = reloaded.iter().find(|a| a.source_agent == "codex").expect("l");
        assert!(w.is_canonical);
        assert_eq!(w.status, "active");
        assert!(!l.is_canonical);
        assert_eq!(l.status, "superseded");
    }
}
