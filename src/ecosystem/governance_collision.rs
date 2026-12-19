//! 4 维资产碰撞检测引擎（供 `ecosystem::governance` 复用）。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::Result;

use super::governance::{
    normalize_artifact_kind, normalize_location, normalize_name_key, CollisionReport,
    DEFAULT_SEMANTIC_OVERLAP_THRESHOLD, MAX_ARTIFACTS_QUERY,
};
use crate::storage::models::{AgentArtifactRecord, ArtifactCollision};
use crate::storage::Storage;

/// 确定性分词（兼容英文 token + 中文字符 bigram），用于语义重叠 Jaccard 计算。
pub fn tokenize_for_similarity(text: &str) -> BTreeSet<String> {
    let stopwords: HashSet<&'static str> = [
        "the", "and", "for", "with", "from", "that", "this", "are", "was", "via", "use", "using",
        "tool", "script", "skill", "mcp", "server", "helper", "cli", "api", "env", "test", "app",
        "util", "utils", "run", "auto", "data",
        "工具", "脚本", "技能", "服务", "用于", "一个", "支持", "提供", "助手", "执行", "进行",
    ]
    .into_iter()
    .collect();

    let mut tokens = BTreeSet::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut BTreeSet<String>| {
        if buf.len() >= 2 && !stopwords.contains(buf.as_str()) {
            out.insert(buf.clone());
        }
        buf.clear();
    };
    let flush_cjk = |buf: &mut Vec<char>, out: &mut BTreeSet<String>| {
        if buf.len() == 1 {
            buf.clear();
            return;
        }
        for win in buf.windows(2) {
            let bg: String = win.iter().collect();
            if !stopwords.contains(bg.as_str()) {
                out.insert(bg);
            }
        }
        buf.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk_buf, &mut tokens);
            ascii_buf.push(ch.to_ascii_lowercase());
        } else if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
            flush_ascii(&mut ascii_buf, &mut tokens);
            // 中文虚词切分，防止跨短语伪 bigram
            if matches!(ch, '的' | '与' | '和' | '或' | '及' | '为' | '对' | '在' | '中' | '并' | '将' | '把' | '被') {
                flush_cjk(&mut cjk_buf, &mut tokens);
            } else {
                cjk_buf.push(ch);
            }
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_buf, &mut tokens);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_buf, &mut tokens);
    tokens
}

pub fn jaccard_similarity(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    let union = a.union(b).count();
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

pub(super) fn paths_overlap(a: &str, b: &str) -> bool {
    let pa = normalize_location(a);
    let pb = normalize_location(b);
    if pa.is_empty() || pb.is_empty() {
        return false;
    }
    if pa == pb {
        return true;
    }
    pa.starts_with(&format!("{}/", pb)) || pb.starts_with(&format!("{}/", pa))
}

/// 4 维碰撞检测核心算法（纯函数，便于单测与预检复用）。
pub fn detect_collisions(
    artifacts: &[AgentArtifactRecord],
    semantic_threshold: f64,
    include_superseded: bool,
) -> Vec<ArtifactCollision> {
    let active: Vec<&AgentArtifactRecord> = artifacts
        .iter()
        .filter(|a| {
            a.status == "active" || (include_superseded && a.status == "superseded")
        })
        .collect();

    let mut collisions = Vec::new();
    let mut paired_exact: HashSet<(String, String)> = HashSet::new();
    let record_pair = |set: &mut HashSet<(String, String)>, id1: &str, id2: &str| {
        if id1 <= id2 {
            set.insert((id1.to_string(), id2.to_string()));
        } else {
            set.insert((id2.to_string(), id1.to_string()));
        }
    };
    let has_pair = |set: &HashSet<(String, String)>, id1: &str, id2: &str| -> bool {
        if id1 <= id2 {
            set.contains(&(id1.to_string(), id2.to_string()))
        } else {
            set.contains(&(id2.to_string(), id1.to_string()))
        }
    };

    // 维度 1：同名异源/异哈希冲突（same_name_conflict）
    let mut by_name: BTreeMap<(String, String), Vec<&AgentArtifactRecord>> = BTreeMap::new();
    for rec in &active {
        let key = (rec.artifact_kind.clone(), normalize_name_key(&rec.canonical_name));
        by_name.entry(key).or_default().push(*rec);
    }
    for ((kind, norm_name), group) in by_name {
        if group.len() < 2 {
            continue;
        }
        let hashes: HashSet<&str> = group
            .iter()
            .map(|r| r.content_sha256.as_str())
            .filter(|h| !h.is_empty())
            .collect();
        let summary = if hashes.len() > 1 {
            format!(
                "同名异内容冲突: {} '{}' 存在 {} 个来源且内容哈希不同",
                kind, norm_name, group.len()
            )
        } else {
            format!(
                "同名多来源重复: {} '{}' 存在 {} 个不同来源/路径副本",
                kind, norm_name, group.len()
            )
        };
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                record_pair(&mut paired_exact, &group[i].id, &group[j].id);
            }
        }
        collisions.push(ArtifactCollision {
            dimension: "same_name_conflict".to_string(),
            severity: "high".to_string(),
            artifact_kind: kind,
            summary,
            similarity: Some(1.0),
            conflict_key: Some(norm_name),
            related_artifacts: group.into_iter().cloned().collect(),
            recommendation: "选定唯一权威版本执行 promote-canonical 收敛，避免多 Agent 调用歧义。".to_string(),
        });
    }

    // 维度 2：异名同内容哈希完全重复（duplicate_content_hash）
    let mut by_hash: BTreeMap<String, Vec<&AgentArtifactRecord>> = BTreeMap::new();
    for rec in &active {
        let h = rec.content_sha256.trim();
        if !h.is_empty() {
            by_hash.entry(h.to_string()).or_default().push(*rec);
        }
    }
    for (hash, group) in by_hash {
        if group.len() < 2 {
            continue;
        }
        let distinct_names: HashSet<String> = group
            .iter()
            .map(|r| normalize_name_key(&r.canonical_name))
            .collect();
        if distinct_names.len() < 2 {
            continue;
        }
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                record_pair(&mut paired_exact, &group[i].id, &group[j].id);
            }
        }
        let short_hash = &hash[..hash.len().min(12)];
        let kind = group[0].artifact_kind.clone();
        collisions.push(ArtifactCollision {
            dimension: "duplicate_content_hash".to_string(),
            severity: "high".to_string(),
            artifact_kind: kind,
            summary: format!(
                "异名同内容哈希重复 (sha256={}): 发现 {} 个完全相同的资产",
                short_hash,
                group.len()
            ),
            similarity: Some(1.0),
            conflict_key: Some(short_hash.to_string()),
            related_artifacts: group.into_iter().cloned().collect(),
            recommendation: "建议复用已有资产并执行 promote-canonical 将重复条目降标为 superseded。".to_string(),
        });
    }

    // 维度 3：描述语义重叠（semantic_overlap）
    let token_sets: Vec<BTreeSet<String>> = active
        .iter()
        .map(|r| tokenize_for_similarity(&format!("{} {}", r.canonical_name, r.description)))
        .collect();
    for i in 0..active.len() {
        for j in (i + 1)..active.len() {
            let a = active[i];
            let b = active[j];
            if has_pair(&paired_exact, &a.id, &b.id) {
                continue;
            }
            let same_kind = a.artifact_kind == b.artifact_kind;
            let mcp_script_pair = matches!(
                (a.artifact_kind.as_str(), b.artifact_kind.as_str()),
                ("mcp", "script") | ("script", "mcp")
            );
            if !same_kind && !mcp_script_pair {
                continue;
            }
            let sim = jaccard_similarity(&token_sets[i], &token_sets[j]);
            if sim >= semantic_threshold {
                let kind_label = if same_kind {
                    a.artifact_kind.clone()
                } else {
                    "mcp/script".to_string()
                };
                collisions.push(ArtifactCollision {
                    dimension: "semantic_overlap".to_string(),
                    severity: "medium".to_string(),
                    artifact_kind: kind_label,
                    summary: format!(
                        "描述语义高度重叠 (Jaccard={:.2}): '{}' 与 '{}'",
                        sim, a.canonical_name, b.canonical_name
                    ),
                    similarity: Some((sim * 1000.0).round() / 1000.0),
                    conflict_key: None,
                    related_artifacts: vec![a.clone(), b.clone()],
                    recommendation: "请核验是否功能重复建设；若可合并，建议保留权威版本并复用。".to_string(),
                });
            }
        }
    }

    // 维度 4：verify_env 端口或目录路径冲突（env_port_or_path_conflict）
    let mut by_port: BTreeMap<i32, Vec<&AgentArtifactRecord>> = BTreeMap::new();
    for rec in &active {
        if let Some(port) = rec.listen_port {
            if port > 0 {
                by_port.entry(port).or_default().push(*rec);
            }
        }
    }
    for (port, group) in by_port {
        if group.len() < 2 {
            continue;
        }
        let has_env = group.iter().any(|r| r.artifact_kind == "verify_env");
        if !has_env {
            continue;
        }
        collisions.push(ArtifactCollision {
            dimension: "env_port_or_path_conflict".to_string(),
            severity: "high".to_string(),
            artifact_kind: "verify_env".to_string(),
            summary: format!(
                "实证环境监听端口冲突: 端口 {} 被 {} 个活跃资产同时声明",
                port,
                group.len()
            ),
            similarity: None,
            conflict_key: Some(format!("port:{}", port)),
            related_artifacts: group.into_iter().cloned().collect(),
            recommendation: "请复用既有实证环境或改用空闲端口后再部署。".to_string(),
        });
    }

    let envs: Vec<&AgentArtifactRecord> = active
        .iter()
        .copied()
        .filter(|r| r.artifact_kind == "verify_env")
        .collect();
    for i in 0..envs.len() {
        for j in (i + 1)..envs.len() {
            if paths_overlap(&envs[i].location, &envs[j].location) {
                if has_pair(&paired_exact, &envs[i].id, &envs[j].id)
                    && envs[i].listen_port == envs[j].listen_port
                    && envs[i].listen_port.is_some()
                {
                    continue;
                }
                collisions.push(ArtifactCollision {
                    dimension: "env_port_or_path_conflict".to_string(),
                    severity: "high".to_string(),
                    artifact_kind: "verify_env".to_string(),
                    summary: format!(
                        "实证环境目录路径冲突: '{}' ({}) 与 '{}' ({}) 重叠",
                        envs[i].canonical_name,
                        envs[i].location,
                        envs[j].canonical_name,
                        envs[j].location
                    ),
                    similarity: None,
                    conflict_key: Some(format!("path:{}", normalize_location(&envs[i].location))),
                    related_artifacts: vec![envs[i].clone(), envs[j].clone()],
                    recommendation: "请隔离各自独立目录或复用既有环境。".to_string(),
                });
            }
        }
    }

    collisions
}

pub fn detect_collisions_in_storage(
    storage: &Storage,
    artifact_kind: Option<&str>,
    include_superseded: bool,
) -> Result<CollisionReport> {
    let kind_norm = match artifact_kind.map(str::trim).filter(|s| !s.is_empty()) {
        Some(k) => Some(normalize_artifact_kind(k)?),
        None => None,
    };
    let all = storage.list_agent_artifacts(None, None, MAX_ARTIFACTS_QUERY)?;
    let mut collisions = detect_collisions(&all, DEFAULT_SEMANTIC_OVERLAP_THRESHOLD, include_superseded);
    if let Some(ref k) = kind_norm {
        collisions.retain(|c| {
            c.artifact_kind == *k
                || c.related_artifacts.iter().any(|r| r.artifact_kind == *k)
        });
    }
    let mut by_dimension = BTreeMap::new();
    for c in &collisions {
        *by_dimension.entry(c.dimension.clone()).or_insert(0) += 1;
    }
    let total_artifacts = match kind_norm {
        Some(ref k) => all.iter().filter(|a| a.artifact_kind == *k).count(),
        None => all.len(),
    };
    Ok(CollisionReport {
        total_artifacts,
        total_collisions: collisions.len(),
        by_dimension,
        collisions,
    })
}
