//! 轻量记忆修订链、证据引用 (`evidence_ref`)、`retire` 语义与乐观并发 (`expected_version`) CAS 防护。
//!
//! 零新表/零新 SPI 设计：
//! - 版本号存储在 `memories.tags` 中的 `rev:v<N>`（缺省视为 v1）；
//! - 证据引用存储在 `memories.tags` 中的 `evidence:<ref>`，并在 `links` 表写入 `references` 边；
//! - 修订链在 `links` 表写入 `(memory, new_id) --supersedes--> (memory, old_id)`，并将旧记录标记为 `outdated`；
//! - `retire` 复用 `memories.status = 'outdated'` 与 `archived`（冷存储淘汰）严格区分。

use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};

static REVISION_CAS_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub(crate) fn revision_cas_guard() -> std::sync::MutexGuard<'static, ()> {
    REVISION_CAS_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::scanner::metadata::SecretRedactor;
use crate::storage::{LinkRecord, MemoryRecord, Storage};

pub const VERSION_TAG_PREFIX: &str = "rev:v";
pub const EVIDENCE_TAG_PREFIX: &str = "evidence:";
pub const EVIDENCE_SHA256_TAG_PREFIX: &str = "evidence_sha256:";
const MAX_CHAIN_DEPTH: usize = 64;
const MAX_EVIDENCE_LEN: usize = 512;

fn compute_file_sha256_hex16(path: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let p = std::path::Path::new(path);
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(p).ok()?;
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(16);
    for b in &digest[..8] {
        out.push_str(&format!("{b:02x}"));
    }
    Some(out)
}

/// 解析单条证据引用的结构化结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEvidenceRef {
    pub canonical: String,
    pub link_target: Option<(String, String)>,
}

/// 淘汰 (`retire`) 一条记忆的结果摘要
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryRetireOutcome {
    pub id: String,
    pub previous_status: String,
    pub new_status: String,
    pub version: u32,
    pub reason: Option<String>,
}

/// 历史修订链中的单条版本节点
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryRevisionEntry {
    pub id: String,
    pub version: u32,
    pub status: String,
    pub summary: Option<String>,
    pub content_preview: String,
    pub source_agent: Option<String>,
    pub last_verified_at: Option<String>,
    pub evidence_refs: Vec<String>,
    pub supersedes_id: Option<String>,
    #[serde(default)]
    pub supersedes_ids: Vec<String>,
    pub superseded_by_ids: Vec<String>,
    pub is_requested: bool,
}

/// 查询某条记忆所属修订链的完整报告
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryHistoryReport {
    pub requested_id: String,
    pub latest_id: String,
    pub latest_version: u32,
    pub total_revisions: usize,
    pub chain: Vec<MemoryRevisionEntry>,
}

/// 从标签列表读取记忆版本号（若不存在合法 `rev:v<N>` 标签，默认 v1）
pub fn memory_version(tags: &[String]) -> u32 {
    tags.iter()
        .filter_map(|t| t.strip_prefix(VERSION_TAG_PREFIX))
        .filter_map(|num| num.parse::<u32>().ok())
        .filter(|&v| v >= 1)
        .max()
        .unwrap_or(1)
}

/// 从标签列表读取证据引用列表（去重且保序）
pub fn memory_evidence_refs(tags: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for tag in tags {
        if let Some(ev) = tag.strip_prefix(EVIDENCE_TAG_PREFIX) {
            if !ev.is_empty() && seen.insert(ev.to_string()) {
                out.push(ev.to_string());
            }
        }
    }
    out
}

/// 校验并规范化单条证据引用，解析可映射到 `links` 表 `(target_type, target_id)` 的实体目标。
///
/// 支持：
/// - `mem-...` / `memory:<id>` -> `("memory", id)`
/// - `asset:<id>` -> `("asset", id)`
/// - `file:<path>` -> `("asset", path)` (preserving `file:` prefix)
/// - `path:<path>` -> `("asset", path)` (preserving `path:` prefix)
/// - `service:<id>` -> `("service", id)`
/// - `change:<id>` -> `("change", id)`
/// - `http://...` / `https://...` -> 仅落盘 `evidence:<url>` 标签，不写 `links` 边
/// - 相对或绝对文件路径 -> `("asset", path)`
pub fn normalize_and_parse_evidence_ref(raw: &str) -> Result<ParsedEvidenceRef> {
    let cleaned = SecretRedactor::redact_single_line(raw.trim());
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        anyhow::bail!("evidence_ref 不能为空");
    }
    if cleaned.len() > MAX_EVIDENCE_LEN {
        anyhow::bail!(
            "evidence_ref 长度超出上限 ({} > {})",
            cleaned.len(),
            MAX_EVIDENCE_LEN
        );
    }

    if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        return Ok(ParsedEvidenceRef {
            canonical: cleaned.to_string(),
            link_target: None,
        });
    }

    if cleaned.starts_with("mem-") {
        return Ok(ParsedEvidenceRef {
            canonical: cleaned.to_string(),
            link_target: Some(("memory".to_string(), cleaned.to_string())),
        });
    }

    if let Some((prefix, rest)) = cleaned.split_once(':') {
        let target_id = rest.trim();
        if target_id.is_empty() {
            anyhow::bail!("evidence_ref '{}' 缺少 ':' 后的目标标识", cleaned);
        }
        let lowered = prefix.trim().to_ascii_lowercase();
        let (canonical_prefix, target_type) = match lowered.as_str() {
            "memory" => ("memory", Some("memory")),
            "asset" => ("asset", Some("asset")),
            "file" => ("file", Some("asset")),
            "path" => ("path", Some("asset")),
            "service" => ("service", Some("service")),
            "change" => ("change", Some("change")),
            other => {
                anyhow::bail!(
                    "不支持的 evidence_ref 前缀 '{}'，仅支持 memory/asset/file/path/service/change 或 http(s) URL / 路径",
                    other
                );
            }
        };
        return Ok(ParsedEvidenceRef {
            canonical: format!("{canonical_prefix}:{target_id}"),
            link_target: target_type.map(|t| (t.to_string(), target_id.to_string())),
        });
    }

    Ok(ParsedEvidenceRef {
        canonical: cleaned.to_string(),
        link_target: Some(("asset".to_string(), cleaned.to_string())),
    })
}

/// 批量解析并去重证据引用
pub fn parse_evidence_refs(raw_refs: &[String]) -> Result<Vec<ParsedEvidenceRef>> {
    let mut parsed = Vec::new();
    let mut seen = HashSet::new();
    for raw in raw_refs {
        let item = normalize_and_parse_evidence_ref(raw)?;
        if seen.insert(item.canonical.clone()) {
            parsed.push(item);
        }
    }
    Ok(parsed)
}

/// 组装带版本号与证据引用的标准标签集合，剔除调用方手写伪造的 `rev:v*` / `evidence:*` / `evidence_sha256:*` 前缀标签
pub fn with_revision_tags(
    base_tags: &[String],
    version: u32,
    parsed_evidence: &[ParsedEvidenceRef],
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for tag in base_tags {
        let trimmed = tag.trim();
        if trimmed.is_empty()
            || trimmed.starts_with(VERSION_TAG_PREFIX)
            || trimmed.starts_with(EVIDENCE_TAG_PREFIX)
            || trimmed.starts_with(EVIDENCE_SHA256_TAG_PREFIX)
        {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    let ver_tag = format!("{VERSION_TAG_PREFIX}{}", version.max(1));
    if seen.insert(ver_tag.clone()) {
        out.push(ver_tag);
    }
    for ev in parsed_evidence {
        let ev_tag = format!("{EVIDENCE_TAG_PREFIX}{}", ev.canonical);
        if seen.insert(ev_tag.clone()) {
            out.push(ev_tag.clone());
        }
        if let Some(norm_path) = extract_evidence_anchor_path(&ev_tag) {
            if let Some(hex16) = compute_file_sha256_hex16(&norm_path) {
                let sha_tag = format!("{EVIDENCE_SHA256_TAG_PREFIX}{norm_path}={hex16}");
                if seen.insert(sha_tag.clone()) {
                    out.push(sha_tag);
                }
            }
        }
    }
    out
}

/// 构造修订关系 `supersedes` 边
pub fn build_supersedes_link(new_id: &str, old_id: &str) -> LinkRecord {
    LinkRecord {
        id: None,
        source_type: "memory".to_string(),
        source_id: new_id.to_string(),
        target_type: "memory".to_string(),
        target_id: old_id.to_string(),
        relation: "supersedes".to_string(),
        confidence: 1.0,
        auto_discovered: false,
        line_number: None,
        snippet: Some("memory revision supersedes previous version".to_string()),
        provenance: Some("memory_revision".to_string()),
        created_at: None,
    }
}

/// 构造证据引用 `references` 边
pub fn build_evidence_link(new_id: &str, target_type: &str, target_id: &str) -> LinkRecord {
    LinkRecord {
        id: None,
        source_type: "memory".to_string(),
        source_id: new_id.to_string(),
        target_type: target_type.to_string(),
        target_id: target_id.to_string(),
        relation: "references".to_string(),
        confidence: 1.0,
        auto_discovered: false,
        line_number: None,
        snippet: Some("memory evidence_ref".to_string()),
        provenance: Some("evidence_ref".to_string()),
        created_at: None,
    }
}

/// 写入前检查被修订目标记忆与 CAS `expected_version`，返回新记录应赋予的版本号
pub fn validate_revision_precondition(
    storage: &Storage,
    supersedes_id: Option<&str>,
    expected_version: Option<u32>,
) -> Result<u32> {
    match supersedes_id {
        None => {
            if let Some(exp) = expected_version {
                anyhow::bail!(
                    "MEMORY_VERSION_CONFLICT: 指定 expected_version={} 时必须同时提供 supersedes_id",
                    exp
                );
            }
            Ok(1)
        }
        Some(raw_target) => {
            let target_id = raw_target.trim();
            if target_id.is_empty() {
                anyhow::bail!("supersedes_id 不能为空");
            }
            let target = storage
                .get_memory_by_id(target_id)?
                .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: 被修订记忆 '{}' 不存在", target_id))?;
            if target.status != "active" {
                anyhow::bail!(
                    "MEMORY_VERSION_CONFLICT: 记忆 '{}' 当前状态为 '{}'（非 active），禁止基于已淘汰/归档版本发起修订",
                    target_id,
                    target.status
                );
            }
            let current_ver = memory_version(&target.tags);
            if let Some(exp) = expected_version {
                if exp != current_ver {
                    anyhow::bail!(
                        "MEMORY_VERSION_CONFLICT: 记忆 '{}' 当前版本为 v{}，与 expected_version=v{} 不一致",
                        target_id,
                        current_ver,
                        exp
                    );
                }
            }
            Ok(current_ver.saturating_add(1))
        }
    }
}

/// 从活跃隔离区记忆中清扫指向已淘汰 (`retired_ids`) 记忆的过期 `contradiction_refs`，
/// 防止幸存活跃记忆因对端已淘汰而永久卡死在隔离区。返回本次彻底解除隔离的记忆 ID 列表。
pub(crate) fn scrub_retired_contradiction_refs(
    storage: &Storage,
    retired_ids: &[String],
) -> Result<Vec<String>> {
    if retired_ids.is_empty() {
        return Ok(Vec::new());
    }
    let retired_set: HashSet<&str> = retired_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if retired_set.is_empty() {
        return Ok(Vec::new());
    }
    let now_iso = chrono::Utc::now().to_rfc3339();
    let mut unblocked = Vec::new();
    let quarantined = storage.list_quarantined_memories(1000, None)?;
    for mut rec in quarantined {
        if retired_set.contains(rec.id.as_str()) || rec.contradiction_refs.is_empty() {
            continue;
        }
        let orig_len = rec.contradiction_refs.len();
        rec.contradiction_refs
            .retain(|r| !retired_set.contains(r.trim()));
        if rec.contradiction_refs.len() != orig_len {
            rec.last_verified_at = Some(now_iso.clone());
            storage.insert_memory(&rec)?;
            if rec.contradiction_refs.is_empty()
                && !rec.is_quarantined()
                && !rec.is_demoted()
            {
                unblocked.push(rec.id);
            }
        }
    }
    unblocked.sort();
    Ok(unblocked)
}

/// 在同一 CAS 临界区内原子校验前任、写入新修订记录并淘汰前任；若淘汰前任失败则回滚新记录为 outdated，杜绝孤儿 active 记录。
pub fn commit_revision_record(
    storage: &Storage,
    record: &crate::storage::MemoryRecord,
    supersedes_id: Option<&str>,
    expected_version: Option<u32>,
    new_version: u32,
    parsed_evidence: &[ParsedEvidenceRef],
) -> Result<()> {
    let _cas = revision_cas_guard();
    if let Some(old_id) = supersedes_id.map(str::trim).filter(|s| !s.is_empty()) {
        let cur = storage
            .get_memory_by_id(old_id)?
            .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: 被修订记忆 '{}' 不存在", old_id))?;
        if cur.status != "active" {
            anyhow::bail!(
                "MEMORY_VERSION_CONFLICT: 记忆 '{}' 已被并发修订/淘汰（当前状态 '{}'）",
                old_id,
                cur.status
            );
        }
        let current_ver = memory_version(&cur.tags);
        if let Some(exp) = expected_version {
            if exp != current_ver {
                anyhow::bail!(
                    "MEMORY_VERSION_CONFLICT: 记忆 '{}' 当前版本为 v{}，与 expected_version=v{} 不一致",
                    old_id,
                    current_ver,
                    exp
                );
            }
        }
    }
    storage.insert_memory(record)?;
    if let Some(old_id) = supersedes_id.map(str::trim).filter(|s| !s.is_empty()) {
        let updated = storage.update_memory_status(old_id, "outdated")?;
        if updated == 0 {
            if let Err(rollback_err) = storage.update_memory_status(&record.id, "outdated") {
                eprintln!(
                    "[Memory][WARN] compensating rollback failed for {}: {}",
                    record.id, rollback_err
                );
            }
            anyhow::bail!("MEMORY_VERSION_CONFLICT: 记忆 '{}' 状态更新失败", old_id);
        }
        storage.add_link(&build_supersedes_link(&record.id, old_id))?;
        let retired = vec![old_id.to_string()];
        let unblocked = scrub_retired_contradiction_refs(storage, &retired)?;
        let event = AuditEventInput::in_agent("memory_revision", "memory", "memory.revision.supersede")
            .with_target("memory_id", &record.id)
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "new_memory_id": record.id,
                "supersedes_id": old_id,
                "new_version": new_version,
                "unblocked_ids": unblocked,
            }));
        AuditLogger::record_best_effort(storage, event);
    }
    for ev in parsed_evidence {
        if let Some((ref target_type, ref target_id)) = ev.link_target {
            storage.add_link(&build_evidence_link(&record.id, target_type, target_id))?;
        }
    }
    Ok(())
}

/// 持久化修订边（`new_id --supersedes--> old_id`）、证据引用边，并将被替代记忆状态置为 `outdated`
pub fn apply_revision_links_and_retire_predecessor(
    storage: &Storage,
    new_id: &str,
    supersedes_id: Option<&str>,
    new_version: u32,
    parsed_evidence: &[ParsedEvidenceRef],
) -> Result<()> {
    let _cas = revision_cas_guard();
    if let Some(old_id) = supersedes_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(cur) = storage.get_memory_by_id(old_id)? {
            if cur.status != "active" {
                anyhow::bail!(
                    "MEMORY_VERSION_CONFLICT: 记忆 '{}' 已被并发修订/淘汰（当前状态 '{}'）",
                    old_id,
                    cur.status
                );
            }
        }
        let updated = storage.update_memory_status(old_id, "outdated")?;
        if updated == 0 {
            anyhow::bail!("MEMORY_VERSION_CONFLICT: 记忆 '{}' 状态更新失败", old_id);
        }
        storage.add_link(&build_supersedes_link(new_id, old_id))?;
        let event = AuditEventInput::in_agent("memory_revision", "memory", "memory.revision.supersede")
            .with_target("memory_id", new_id)
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "new_memory_id": new_id,
                "supersedes_id": old_id,
                "new_version": new_version,
            }));
        AuditLogger::record_best_effort(storage, event);
    }

    for ev in parsed_evidence {
        if let Some((ref target_type, ref target_id)) = ev.link_target {
            storage.add_link(&build_evidence_link(new_id, target_type, target_id))?;
        }
    }
    Ok(())
}

/// 主动淘汰一条过时/错误记忆（标记 `status = 'outdated'`），带 CAS `expected_version` 校验。
/// 注意：这与冷层归档 (`archived`) 语义严格区分：`outdated` 不再参与常规召回或归档回填。
pub fn retire_memory(
    storage: &Storage,
    memory_id: &str,
    expected_version: Option<u32>,
    reason: Option<&str>,
    actor: Option<&str>,
) -> Result<MemoryRetireOutcome> {
    let _cas = revision_cas_guard();
    let target_id = memory_id.trim();
    if target_id.is_empty() {
        anyhow::bail!("retire 需要提供非空 memory id");
    }
    let rec = storage
        .get_memory_by_id(target_id)?
        .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: 记忆 '{}' 不存在", target_id))?;
    let current_ver = memory_version(&rec.tags);
    if let Some(exp) = expected_version {
        if exp != current_ver {
            anyhow::bail!(
                "MEMORY_VERSION_CONFLICT: 记忆 '{}' 当前版本为 v{}，与 expected_version=v{} 不一致",
                target_id,
                current_ver,
                exp
            );
        }
    }
    if rec.status == "outdated" {
        anyhow::bail!(
            "MEMORY_VERSION_CONFLICT: 记忆 '{}' 当前已处于 outdated 状态，无需重复 retire",
            target_id
        );
    }

    let updated = storage.update_memory_status(target_id, "outdated")?;
    if updated == 0 {
        anyhow::bail!("MEMORY_NOT_FOUND: 未更新任何记忆 '{}'", target_id);
    }
    if !rec.contradiction_refs.is_empty() {
        let mut cleared = rec.clone();
        cleared.status = "outdated".to_string();
        cleared.contradiction_refs.clear();
        cleared.last_verified_at = Some(chrono::Utc::now().to_rfc3339());
        storage.insert_memory(&cleared)?;
    }
    let unblocked = scrub_retired_contradiction_refs(storage, &[target_id.to_string()])?;

    let sanitized_reason = reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SecretRedactor::redact_single_line);

    let event = AuditEventInput::in_agent(
        actor.unwrap_or("memory_lifecycle"),
        "memory",
        "memory.lifecycle.retire",
    )
    .with_target("memory_id", target_id)
    .with_outcome("success")
    .with_delta(serde_json::json!({
        "previous_status": rec.status,
        "new_status": "outdated",
        "version": current_ver,
        "reason": sanitized_reason,
        "unblocked_ids": unblocked,
    }));
    AuditLogger::record_best_effort(storage, event);

    Ok(MemoryRetireOutcome {
        id: target_id.to_string(),
        previous_status: rec.status,
        new_status: "outdated".to_string(),
        version: current_ver,
        reason: sanitized_reason,
    })
}

/// 沿 `supersedes` 边双向追溯某条记忆的完整版本演进链（从最早版本到最新版本）
pub fn get_memory_history(storage: &Storage, memory_id: &str) -> Result<MemoryHistoryReport> {
    let req_id = memory_id.trim();
    if req_id.is_empty() {
        anyhow::bail!("history 需要提供非空 memory id");
    }
    let anchor = storage
        .get_memory_by_id(req_id)?
        .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: 记忆 '{}' 不存在", req_id))?;

    let mut records_by_id: std::collections::HashMap<String, MemoryRecord> =
        std::collections::HashMap::new();
    records_by_id.insert(anchor.id.clone(), anchor);

    let mut supersedes_map: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut superseded_by_map: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(req_id.to_string());
    queue.push_back(req_id.to_string());

    while let Some(cur_id) = queue.pop_front() {
        if visited.len() >= MAX_CHAIN_DEPTH {
            break;
        }
        let links = storage.query_links_for_node("memory", &cur_id)?;
        for link in links {
            if link.relation != "supersedes"
                || link.source_type != "memory"
                || link.target_type != "memory"
            {
                continue;
            }
            if link.source_id == cur_id {
                let list = supersedes_map.entry(cur_id.clone()).or_default();
                if !list.contains(&link.target_id) {
                    list.push(link.target_id.clone());
                }
                let next = link.target_id.clone();
                if visited.insert(next.clone()) {
                    if let Ok(Some(rec)) = storage.get_memory_by_id(&next) {
                        records_by_id.insert(rec.id.clone(), rec);
                    }
                    queue.push_back(next);
                }
            } else if link.target_id == cur_id {
                let list = superseded_by_map.entry(cur_id.clone()).or_default();
                if !list.contains(&link.source_id) {
                    list.push(link.source_id.clone());
                }
                let next = link.source_id.clone();
                if visited.insert(next.clone()) {
                    if let Ok(Some(rec)) = storage.get_memory_by_id(&next) {
                        records_by_id.insert(rec.id.clone(), rec);
                    }
                    queue.push_back(next);
                }
            }
        }
    }

    let mut entries: Vec<MemoryRevisionEntry> = records_by_id
        .into_values()
        .map(|rec| {
            let version = memory_version(&rec.tags);
            let evidence_refs = memory_evidence_refs(&rec.tags);
            let mut supersedes_ids = supersedes_map.remove(&rec.id).unwrap_or_default();
            supersedes_ids.sort();
            let supersedes_id = supersedes_ids.first().cloned();
            let mut superseded_by_ids = superseded_by_map.remove(&rec.id).unwrap_or_default();
            superseded_by_ids.sort();
            let preview: String = rec.content.chars().take(120).collect();
            let is_requested = rec.id == req_id;
            MemoryRevisionEntry {
                id: rec.id,
                version,
                status: rec.status,
                summary: rec.summary,
                content_preview: preview,
                source_agent: rec.source_agent,
                last_verified_at: rec.last_verified_at,
                evidence_refs,
                supersedes_id,
                supersedes_ids,
                superseded_by_ids,
                is_requested,
            }
        })
        .collect();

    entries.sort_by(|a, b| a.version.cmp(&b.version).then_with(|| a.id.cmp(&b.id)));
    let (latest_id, latest_version) = entries
        .last()
        .map(|e| (e.id.clone(), e.version))
        .unwrap_or_else(|| (req_id.to_string(), 1));

    Ok(MemoryHistoryReport {
        requested_id: req_id.to_string(),
        latest_id,
        latest_version,
        total_revisions: entries.len(),
        chain: entries,
    })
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
pub fn extract_evidence_anchor_path(tag: &str) -> Option<String> {
    let rest = tag.strip_prefix(EVIDENCE_TAG_PREFIX)?.trim();
    if rest.is_empty() {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mem-") {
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
    (!norm.is_empty()).then_some(norm)
}

/// 返回记忆标签中已不存在（磁盘缺失）或内容 SHA-256 发生漂移的本地文件证据路径列表。
pub fn find_stale_file_evidences(tags: &[String]) -> Vec<String> {
    let mut stale = Vec::new();
    for tag in tags {
        if let Some(p) = extract_evidence_anchor_path(tag) {
            if !std::path::Path::new(&p).exists() && !stale.contains(&p) {
                stale.push(p);
            }
        } else if let Some(rest) = tag.strip_prefix(EVIDENCE_SHA256_TAG_PREFIX) {
            if let Some((path, recorded_hex)) = rest.rsplit_once('=') {
                let p = path.trim();
                let expected = recorded_hex.trim();
                if !p.is_empty() && !expected.is_empty() {
                    let current = compute_file_sha256_hex16(p);
                    if current.as_deref() != Some(expected) {
                        let ps = p.to_string();
                        if !stale.contains(&ps) {
                            stale.push(ps);
                        }
                    }
                }
            }
        }
    }
    stale
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{MemoryAddOptions, MemoryManager};

    #[test]
    fn test_memory_revision_chain_cas_evidence_and_history() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let storage = Storage::open(tmp.path()).unwrap();
        let mm = MemoryManager::new(storage.clone());

        let v1 = mm
            .add_with_options(
                "decision",
                "服务监听端口统一设置为 8080",
                Some("端口决策 v1"),
                Some("test_agent"),
                vec!["port".to_string()],
                MemoryAddOptions {
                    evidence_refs: vec!["file:src/web/server.rs".to_string()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(v1.version, 1);
        assert_eq!(v1.evidence_refs, vec!["file:src/web/server.rs"]);

        // CAS 不匹配应拒绝
        let err = mm
            .add_with_options(
                "decision",
                "端口改为 9090",
                None,
                Some("test_agent"),
                vec![],
                MemoryAddOptions {
                    supersedes_id: Some(v1.id.clone()),
                    expected_version: Some(99),
                    ..Default::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("MEMORY_VERSION_CONFLICT"), "unexpected: {err}");

        // 合法修订 v1 -> v2（带相同互斥语义也不应误隔离自身前序版本）
        let v2 = mm
            .add_with_options(
                "decision",
                "服务监听端口统一修改为 9090",
                Some("端口决策 v2"),
                Some("test_agent"),
                vec![],
                MemoryAddOptions {
                    supersedes_id: Some(v1.id.clone()),
                    expected_version: Some(1),
                    evidence_refs: vec![
                        "https://example.com/rfc/9090".to_string(),
                        format!("memory:{}", v1.id),
                    ],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(v2.version, 2);
        assert_eq!(v2.superseded_id.as_deref(), Some(v1.id.as_str()));
        assert!(v2.contradiction_ids.is_empty(), "不应与被修订前任互相误判矛盾");

        let old_rec = storage.get_memory_by_id(&v1.id).unwrap().unwrap();
        assert_eq!(old_rec.status, "outdated");

        // 再试图修订已被替代的 v1 必须冲突拒绝
        let stale_err = mm
            .add_with_options(
                "decision",
                "试图基于已过时 v1 写入分叉",
                None,
                None,
                vec![],
                MemoryAddOptions {
                    supersedes_id: Some(v1.id.clone()),
                    expected_version: Some(1),
                    ..Default::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(stale_err.contains("MEMORY_VERSION_CONFLICT"), "{stale_err}");

        // 历史追踪无论查 v1 还是 v2 均应返回完整 2 节点链路
        let hist = get_memory_history(&storage, &v1.id).unwrap();
        assert_eq!(hist.total_revisions, 2);
        assert_eq!(hist.latest_id, v2.id);
        assert_eq!(hist.latest_version, 2);
        assert_eq!(hist.chain[0].id, v1.id);
        assert_eq!(hist.chain[0].superseded_by_ids, vec![v2.id.clone()]);
        assert_eq!(hist.chain[1].supersedes_id.as_deref(), Some(v1.id.as_str()));

        // 验证 links 表 supersedes & references 边存在
        let links = storage.query_links_for_node("memory", &v2.id).unwrap();
        assert!(links.iter().any(|l| l.relation == "supersedes" && l.target_id == v1.id));
        assert!(links.iter().any(|l| l.relation == "references" && l.target_type == "memory" && l.target_id == v1.id));
    }

    #[test]
    fn test_retire_memory_semantics_and_cas_guard() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let storage = Storage::open(tmp.path()).unwrap();
        let mm = MemoryManager::new(storage.clone());

        let m_retired = mm
            .add("fact", "旧集群节点 ip 为 10.0.0.1", None, Some("ops"), vec![])
            .unwrap();
        let m_archived = mm
            .add("note", "历史冷存储归档笔记", None, Some("ops"), vec![])
            .unwrap();
        storage.update_memory_status(&m_archived, "archived").unwrap();

        // expected_version 不匹配应报错
        let err = retire_memory(&storage, &m_retired, Some(3), Some("misaligned"), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("MEMORY_VERSION_CONFLICT"), "{err}");

        // 正常 retire -> status = 'outdated'，与 archived 区分
        let out = retire_memory(&storage, &m_retired, Some(1), Some("节点已下线"), Some("test")).unwrap();
        assert_eq!(out.previous_status, "active");
        assert_eq!(out.new_status, "outdated");
        assert_eq!(out.version, 1);

        let rec_retired = storage.get_memory_by_id(&m_retired).unwrap().unwrap();
        let rec_archived = storage.get_memory_by_id(&m_archived).unwrap().unwrap();
        assert_eq!(rec_retired.status, "outdated");
        assert_eq!(rec_archived.status, "archived");
        assert!(!rec_retired.is_recallable());

        // 重复 retire 已 outdated 记忆应拒绝
        let dup_err = retire_memory(&storage, &m_retired, None, None, None)
            .unwrap_err()
            .to_string();
        assert!(dup_err.contains("MEMORY_VERSION_CONFLICT"), "{dup_err}");
    }

    #[test]
    fn test_stale_file_evidence_detected_and_demoted_in_search() {
        let dir = tempfile::tempdir().unwrap();
        let ev_path = dir.path().join("temp_ev.md");
        std::fs::write(&ev_path, "evidence content").unwrap();

        let db_file = tempfile::NamedTempFile::new().unwrap();
        let storage = Storage::open(db_file.path()).unwrap();
        let mm = MemoryManager::new(storage.clone());

        let stale_tag = format!("evidence:file:{}", ev_path.display());
        let stale_id = mm
            .add("note", "pgpool tuning anchor note", None, Some("ops"), vec![stale_tag.clone()])
            .unwrap();
        let fresh_id = mm
            .add("note", "pgpool tuning anchor note", None, Some("ops"), vec![])
            .unwrap();

        assert!(find_stale_file_evidences(std::slice::from_ref(&stale_tag)).is_empty());
        std::fs::remove_file(&ev_path).unwrap();

        let stale = find_stale_file_evidences(&[stale_tag]);
        assert_eq!(stale.len(), 1);
        assert!(stale[0].ends_with("temp_ev.md"), "stale={:?}", stale);

        let hits = mm.search("pgpool tuning anchor note", 5).unwrap();
        assert!(hits.len() >= 2, "expected both memories in search hits");
        assert_eq!(hits[0].id, fresh_id, "fresh memory should rank above stale-evidence memory");
        assert_eq!(hits[1].id, stale_id);
    }

    #[test]
    fn test_evidence_sha256_detects_content_drift() {
        let dir = tempfile::tempdir().unwrap();
        let ev_path = dir.path().join("policy.md");
        std::fs::write(&ev_path, "v1 content").unwrap();

        let parsed = parse_evidence_refs(&[format!("file:{}", ev_path.display())]).unwrap();
        let tags = with_revision_tags(&[], 1, &parsed);
        assert!(
            tags.iter().any(|t| t.starts_with(EVIDENCE_SHA256_TAG_PREFIX)),
            "expected evidence_sha256 tag in {tags:?}"
        );
        assert!(find_stale_file_evidences(&tags).is_empty());

        std::fs::write(&ev_path, "v2 modified content").unwrap();
        let stale = find_stale_file_evidences(&tags);
        assert_eq!(stale.len(), 1, "content drift must trigger stale evidence: {stale:?}");
        assert!(stale[0].ends_with("policy.md"));
    }
}
