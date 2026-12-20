//! 摘要与明细双层保留及血缘下钻引擎（零新表 / 零新 SPI）。
//!
//! 设计原则：
//! - 写入期保留 100% 无损原始 `content`，并在调用方未提供 `summary` 时生成确定性中文/混合摘要；
//! - 睡眠整理 (`sleep_compaction`) 压缩源记忆时，在既有 `links` 表写入
//!   `(memory, sleep-sum-<topic>) --references (provenance="sleep_compaction_lineage")--> (memory, src_id)`
//!   血缘边，并在摘要 `tags` 中维护 `lineage_sources:<N>` 计数标签；
//! - 摘要正文增长超过阈值时，不再硬截断丢弃历史，而是滚动快照为 `sleep-sum-<topic>-snap-<ms>`
//!   （`status='archived'`），建立 `supersedes` + `references` 血缘链，保证随时可无损下钻；
//! - `extract_search_terms` 同时支持 ASCII 词项与连续中文 2-gram，修复归档明细回查的中文盲区。

use std::collections::{HashSet, VecDeque};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::memory::quality::{self, MemoryQualityAssessment};
use crate::memory::revision;
use crate::storage::{LinkRecord, MemoryRecord, Storage};

pub const PROVENANCE_SLEEP_LINEAGE: &str = "sleep_compaction_lineage";
pub const PROVENANCE_SLEEP_ROTATION: &str = "sleep_compaction_rotation";
pub const LINEAGE_SOURCES_TAG_PREFIX: &str = "lineage_sources:";
pub const SLEEP_SNAPSHOT_TAG: &str = "sleep_summary_snapshot";
pub const MAX_LINEAGE_EXPAND_IDS: usize = 500;
const SUMMARY_FIRST_CLAUSE_MAX_CHARS: usize = 120;
const SUMMARY_TOTAL_MAX_CHARS: usize = 180;
const SUMMARY_ANCHOR_LIMIT: usize = 3;

/// 判断某个标签是否属于系统保留的血缘计数标签（防止外部写入伪造）
pub fn is_reserved_lineage_tag(tag: &str) -> bool {
    tag.starts_with(LINEAGE_SOURCES_TAG_PREFIX) || tag == SLEEP_SNAPSHOT_TAG
}

/// 从标签列表解析 `lineage_sources:<N>` 计数
pub fn extract_lineage_source_count(tags: &[String]) -> Option<usize> {
    tags.iter()
        .filter_map(|t| t.strip_prefix(LINEAGE_SOURCES_TAG_PREFIX))
        .filter_map(|n| n.parse::<usize>().ok())
        .max()
}

/// 更新或插入 `lineage_sources:<N>` 标签（去重旧值）
pub fn upsert_lineage_source_count_tag(tags: &mut Vec<String>, count: usize) {
    tags.retain(|t| !t.starts_with(LINEAGE_SOURCES_TAG_PREFIX));
    tags.push(format!("{LINEAGE_SOURCES_TAG_PREFIX}{count}"));
}

/// 判断一条记忆是否为压缩摘要节点
pub fn is_compacted_summary_record(rec: &MemoryRecord) -> bool {
    rec.id.starts_with("sleep-sum-")
        || rec
            .tags
            .iter()
            .any(|t| t == "sleep_compacted" || t == "sleep_summary")
        || extract_lineage_source_count(&rec.tags).is_some()
}

fn truncate_unicode_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

fn extract_high_value_anchors(text: &str, already_in: &str) -> Vec<String> {
    let mut anchors = Vec::new();
    let mut seen = HashSet::new();
    let already_lower = already_in.to_ascii_lowercase();

    for raw in text.split(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | '，' | '；' | '。' | '、' | ')' | '(' | '（' | '）' | '[' | ']' | '"' | '\'')
    }) {
        let tok = raw.trim_matches(|c: char| matches!(c, ':' | '：' | '.' | '!' | '！' | '?' | '？'));
        if tok.len() < 4 || tok.len() > 64 {
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        let is_anchor = tok.contains('=')
            || tok.starts_with('/')
            || tok.contains("::")
            || lower.starts_with("sqlstate")
            || lower.starts_with("port")
            || lower.starts_with("http")
            || (tok.bytes().any(|b| b.is_ascii_digit())
                && (tok.contains('_') || tok.contains('-') || tok.contains('.') || tok.contains(':')));
        if !is_anchor || already_lower.contains(&lower) {
            continue;
        }
        if seen.insert(lower) {
            anchors.push(tok.to_string());
            if anchors.len() >= SUMMARY_ANCHOR_LIMIT {
                break;
            }
        }
    }
    anchors
}

/// 零 LLM 确定性摘要生成（Unicode/中文边界安全，不修改无损原文）
pub fn generate_deterministic_summary(_memory_type: &str, content: &str) -> String {
    let normalized = content.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return String::new();
    }

    // 提取首句 / 核心子句（按常见中英文断句符切分）
    let mut first_end = normalized.len();
    let chars: Vec<(usize, char)> = normalized.char_indices().collect();
    for i in 0..chars.len() {
        let (idx, ch) = chars[i];
        let is_boundary = matches!(ch, '。' | '！' | '？' | ';' | '；')
            || (ch == '.'
                && chars
                    .get(i + 1)
                    .map(|(_, next)| next.is_whitespace())
                    .unwrap_or(true));
        if is_boundary && idx > 0 {
            let candidate_end = idx + ch.len_utf8();
            // 仅在首句已经足够表达语义（至少 6 个字符）时截断
            if normalized[..candidate_end].chars().count() >= 6 {
                first_end = candidate_end;
                break;
            }
        }
    }

    let first_raw = normalized[..first_end]
        .trim()
        .trim_end_matches(['。', ';', '；']);
    let base = truncate_unicode_chars(first_raw, SUMMARY_FIRST_CLAUSE_MAX_CHARS);

    let remainder = normalized.get(first_end..).unwrap_or("");
    let anchors = if !remainder.trim().is_empty() {
        extract_high_value_anchors(remainder, &base)
    } else {
        Vec::new()
    };

    if anchors.is_empty() {
        truncate_unicode_chars(&base, SUMMARY_TOTAL_MAX_CHARS)
    } else {
        let suffix = format!(" [关键细节: {}]", anchors.join(", "));
        let allowed_base = SUMMARY_TOTAL_MAX_CHARS
            .saturating_sub(suffix.chars().count())
            .max(40);
        let fitted_base = truncate_unicode_chars(&base, allowed_base);
        truncate_unicode_chars(&format!("{fitted_base}{suffix}"), SUMMARY_TOTAL_MAX_CHARS)
    }
}

/// 在既有 `links` 表中建立摘要 -> 原始明细的幂等血缘边，返回摘要当前累计关联明细总数
pub fn link_summary_to_sources(
    storage: &Storage,
    summary_id: &str,
    source_ids: &[String],
) -> Result<usize> {
    let existing = storage.query_links_for_node("memory", summary_id)?;
    let mut linked: HashSet<String> = existing
        .into_iter()
        .filter(|l| {
            l.source_type == "memory"
                && l.source_id == summary_id
                && l.target_type == "memory"
                && l.relation == "references"
                && l.provenance.as_deref() == Some(PROVENANCE_SLEEP_LINEAGE)
        })
        .map(|l| l.target_id)
        .collect();

    for src_id in source_ids {
        let trimmed = src_id.trim();
        if trimmed.is_empty() || trimmed == summary_id || !linked.insert(trimmed.to_string()) {
            continue;
        }
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "memory".to_string(),
            source_id: summary_id.to_string(),
            target_type: "memory".to_string(),
            target_id: trimmed.to_string(),
            relation: "references".to_string(),
            confidence: 1.0,
            auto_discovered: true,
            line_number: None,
            snippet: None,
            provenance: Some(PROVENANCE_SLEEP_LINEAGE.to_string()),
            created_at: None,
        })?;
    }

    Ok(linked.len())
}

/// 记录摘要滚动快照血缘边（供统一明细下钻与版本追踪）
pub fn link_summary_rotation(
    storage: &Storage,
    current_summary_id: &str,
    snapshot_id: &str,
) -> Result<()> {
    let existing = storage.query_links_for_node("memory", current_summary_id)?;
    let has_lineage = existing.iter().any(|l| {
        l.source_type == "memory"
            && l.source_id == current_summary_id
            && l.target_type == "memory"
            && l.target_id == snapshot_id
            && l.relation == "references"
            && l.provenance.as_deref() == Some(PROVENANCE_SLEEP_LINEAGE)
    });
    if !has_lineage {
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "memory".to_string(),
            source_id: current_summary_id.to_string(),
            target_type: "memory".to_string(),
            target_id: snapshot_id.to_string(),
            relation: "references".to_string(),
            confidence: 1.0,
            auto_discovered: true,
            line_number: None,
            snippet: None,
            provenance: Some(PROVENANCE_SLEEP_LINEAGE.to_string()),
            created_at: None,
        })?;
    }

    let has_supersedes = existing.iter().any(|l| {
        l.source_type == "memory"
            && l.source_id == current_summary_id
            && l.target_type == "memory"
            && l.target_id == snapshot_id
            && l.relation == "supersedes"
            && l.provenance.as_deref() == Some(PROVENANCE_SLEEP_ROTATION)
    });
    if !has_supersedes {
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "memory".to_string(),
            source_id: current_summary_id.to_string(),
            target_type: "memory".to_string(),
            target_id: snapshot_id.to_string(),
            relation: "supersedes".to_string(),
            confidence: 1.0,
            auto_discovered: true,
            line_number: None,
            snippet: None,
            provenance: Some(PROVENANCE_SLEEP_ROTATION.to_string()),
            created_at: None,
        })?;
    }
    Ok(())
}

/// 查询某条摘要关联的原始明细记忆 ID（遇滚动快照时安全向下展开 1 跳，防环且限流）
pub fn get_summary_source_ids(storage: &Storage, summary_id: &str) -> Result<Vec<String>> {
    let mut visited = HashSet::new();
    visited.insert(summary_id.to_string());
    let mut out = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back((summary_id.to_string(), 0usize));

    while let Some((node_id, depth)) = queue.pop_front() {
        let links = storage.query_links_for_node("memory", &node_id)?;
        for link in links {
            if link.source_type != "memory"
                || link.source_id != node_id
                || link.target_type != "memory"
                || link.relation != "references"
                || link.provenance.as_deref() != Some(PROVENANCE_SLEEP_LINEAGE)
            {
                continue;
            }
            let target = link.target_id;
            if !visited.insert(target.clone()) {
                continue;
            }
            out.push(target.clone());
            if out.len() >= MAX_LINEAGE_EXPAND_IDS {
                return Ok(out);
            }
            if depth < 1 && target.starts_with("sleep-sum-") && target.contains("-snap-") {
                queue.push_back((target, depth + 1));
            }
        }
    }

    Ok(out)
}

/// 从明细记忆反向查询归属的父摘要 ID 列表
pub fn get_parent_summary_ids(storage: &Storage, detail_id: &str) -> Result<Vec<String>> {
    let links = storage.query_links_for_node("memory", detail_id)?;
    let mut seen = HashSet::new();
    let mut parents = Vec::new();
    for link in links {
        if link.target_type == "memory"
            && link.target_id == detail_id
            && link.source_type == "memory"
            && link.relation == "references"
            && link.provenance.as_deref() == Some(PROVENANCE_SLEEP_LINEAGE)
            && link.source_id != detail_id
            && seen.insert(link.source_id.clone())
        {
            parents.push(link.source_id);
        }
    }
    Ok(parents)
}

/// 同时支持 ASCII/路径/标识符 与 连续中文 2-gram 的检索词抽取器
pub fn extract_search_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    let mut push_term = |raw: String| {
        if terms.len() >= 24 {
            return;
        }
        let cleaned = raw.trim().to_ascii_lowercase();
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            terms.push(cleaned);
        }
    };

    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, push: &mut dyn FnMut(String)| {
        if buf.is_empty() {
            return;
        }
        let trimmed = buf
            .trim_matches(|c: char| matches!(c, '/' | ':' | '-' | '_' | '.'))
            .to_string();
        let has_digit = trimmed.bytes().any(|b| b.is_ascii_digit());
        if trimmed.len() >= 2 || (trimmed.len() == 1 && has_digit) {
            push(trimmed);
        }
        buf.clear();
    };

    let flush_cjk = |buf: &mut Vec<char>, push: &mut dyn FnMut(String)| {
        if buf.is_empty() {
            return;
        }
        let len = buf.len();
        if (2..=6).contains(&len) {
            push(buf.iter().collect());
        }
        if len >= 2 {
            for win in buf.windows(2) {
                push(win.iter().collect());
            }
        }
        buf.clear();
    };

    for ch in query.chars() {
        if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut push_term);
            cjk_buf.push(ch);
        } else if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/' | ':' | '.') {
            flush_cjk(&mut cjk_buf, &mut push_term);
            ascii_buf.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut push_term);
            flush_cjk(&mut cjk_buf, &mut push_term);
        }
    }
    flush_ascii(&mut ascii_buf, &mut push_term);
    flush_cjk(&mut cjk_buf, &mut push_term);

    terms
}

/// 剥离向量字段后的完整记忆详情（供 MCP/CLI/Web 直接返回，零 embedding 膨胀）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDetailItem {
    pub id: String,
    pub memory_type: String,
    pub content: String,
    pub summary: Option<String>,
    pub source_agent: Option<String>,
    pub source_session: Option<String>,
    pub tags: Vec<String>,
    pub weight: f32,
    pub confidence: f32,
    pub trust_level: String,
    pub provenance: String,
    pub pinned: bool,
    pub status: String,
    pub version: u32,
    pub access_count: i64,
    pub last_accessed_at: Option<String>,
    pub last_verified_at: Option<String>,
    pub expires_at: Option<String>,
    pub contradiction_refs: Vec<String>,
    pub demote_count: i64,
    pub demote_reason: Option<String>,
    pub is_snapshot: bool,
    pub match_hits: usize,
}

impl MemoryDetailItem {
    pub fn from_record(rec: &MemoryRecord, match_hits: usize) -> Self {
        Self {
            id: rec.id.clone(),
            memory_type: rec.memory_type.clone(),
            content: rec.content.clone(),
            summary: rec.summary.clone(),
            source_agent: rec.source_agent.clone(),
            source_session: rec.source_session.clone(),
            tags: rec.tags.clone(),
            weight: rec.weight,
            confidence: rec.confidence,
            trust_level: rec.trust_level.clone(),
            provenance: rec.provenance.clone(),
            pinned: rec.pinned,
            status: rec.status.clone(),
            version: revision::memory_version(&rec.tags),
            access_count: rec.access_count,
            last_accessed_at: rec.last_accessed_at.clone(),
            last_verified_at: rec.last_verified_at.clone(),
            expires_at: rec.expires_at.clone(),
            contradiction_refs: rec.contradiction_refs.clone(),
            demote_count: rec.demote_count,
            demote_reason: rec.demote_reason.clone(),
            is_snapshot: rec.tags.iter().any(|t| t == SLEEP_SNAPSHOT_TAG)
                || rec.id.contains("-snap-"),
            match_hits,
        }
    }
}

/// 精简的摘要/修订引用条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySummaryRef {
    pub id: String,
    pub memory_type: String,
    pub status: String,
    pub version: u32,
    pub summary: Option<String>,
    pub weight: f32,
}

impl MemorySummaryRef {
    fn from_record(rec: &MemoryRecord) -> Self {
        Self {
            id: rec.id.clone(),
            memory_type: rec.memory_type.clone(),
            status: rec.status.clone(),
            version: revision::memory_version(&rec.tags),
            summary: rec.summary.clone(),
            weight: rec.weight,
        }
    }
}

/// 单条记忆的完整详情、品质剖析与血缘下钻报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDetailReport {
    pub memory: MemoryDetailItem,
    pub quality: MemoryQualityAssessment,
    pub is_compacted_summary: bool,
    pub total_source_details: usize,
    pub matched_source_details: usize,
    pub source_details: Vec<MemoryDetailItem>,
    pub parent_summaries: Vec<MemorySummaryRef>,
    pub evidence_refs: Vec<String>,
    pub revision_chain: Vec<MemorySummaryRef>,
}

/// 查看记忆无损原文、品质分解、血缘子明细与反向父摘要
pub fn inspect_memory_detail(
    storage: &Storage,
    memory_id: &str,
    query_filter: Option<&str>,
    limit: usize,
    include_revisions: bool,
) -> Result<MemoryDetailReport> {
    let trimmed_id = memory_id.trim();
    if trimmed_id.is_empty() {
        bail!("memory_id 不能为空");
    }
    let rec = storage
        .get_memory_by_id(trimmed_id)?
        .ok_or_else(|| anyhow::anyhow!("未找到记忆: {trimmed_id}"))?;

    let eff_limit = limit.clamp(1, 200);
    let q_terms = query_filter
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(extract_search_terms)
        .unwrap_or_default();

    // 1. 品质评估
    let peers = storage.list_all_active_memories(200).unwrap_or_default();
    let quality_assessment = quality::assess_memory_quality(&rec, &peers, chrono::Utc::now());

    // 2. 下钻原始明细（按需按词项过滤并剔除 hard-demoted 记录）
    let source_ids = get_summary_source_ids(storage, trimmed_id)?;
    let mut source_items = Vec::new();
    for sid in &source_ids {
        if let Ok(Some(src_rec)) = storage.get_memory_by_id(sid) {
            if src_rec.is_demoted() {
                continue;
            }
            let hits = if q_terms.is_empty() {
                0
            } else {
                let hay = format!(
                    "{} {} {}",
                    src_rec.id,
                    src_rec.content,
                    src_rec.summary.as_deref().unwrap_or("")
                )
                .to_ascii_lowercase();
                q_terms.iter().filter(|t| hay.contains(t.as_str())).count()
            };
            if !q_terms.is_empty() && hits == 0 {
                continue;
            }
            source_items.push(MemoryDetailItem::from_record(&src_rec, hits));
        }
    }
    let matched_source_details = source_items.len();
    source_items.sort_by(|a, b| {
        b.match_hits
            .cmp(&a.match_hits)
            .then_with(|| a.is_snapshot.cmp(&b.is_snapshot))
            .then_with(|| {
                b.weight
                    .partial_cmp(&a.weight)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    source_items.truncate(eff_limit);

    // 3. 反向父摘要溯源
    let parent_ids = get_parent_summary_ids(storage, trimmed_id)?;
    let mut parent_summaries = Vec::new();
    for pid in parent_ids {
        if let Ok(Some(p_rec)) = storage.get_memory_by_id(&pid) {
            parent_summaries.push(MemorySummaryRef::from_record(&p_rec));
        }
    }

    // 4. 证据引用（合并 tags 中的 evidence:* 与 links 中的非血缘 references 边）
    let mut evidence_refs = revision::memory_evidence_refs(&rec.tags);
    let mut ev_seen: HashSet<String> = evidence_refs.iter().cloned().collect();
    if let Ok(links) = storage.query_links_for_node("memory", trimmed_id) {
        for link in links {
            if link.source_type == "memory"
                && link.source_id == trimmed_id
                && link.relation == "references"
                && link.provenance.as_deref() != Some(PROVENANCE_SLEEP_LINEAGE)
            {
                let formatted = format!("{}:{}", link.target_type, link.target_id);
                if ev_seen.insert(formatted.clone()) {
                    evidence_refs.push(formatted);
                }
            }
        }
    }

    // 5. 可选修订链回溯
    let mut revision_chain = Vec::new();
    if include_revisions {
        if let Ok(hist) = revision::get_memory_history(storage, trimmed_id) {
            for entry in hist.chain {
                if let Ok(Some(rev_rec)) = storage.get_memory_by_id(&entry.id) {
                    revision_chain.push(MemorySummaryRef::from_record(&rev_rec));
                }
            }
        }
    }

    let is_summary = is_compacted_summary_record(&rec) || !source_ids.is_empty();
    Ok(MemoryDetailReport {
        memory: MemoryDetailItem::from_record(&rec, 0),
        quality: quality_assessment,
        is_compacted_summary: is_summary,
        total_source_details: source_ids.len(),
        matched_source_details,
        source_details: source_items,
        parent_summaries,
        evidence_refs,
        revision_chain,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_summary_handles_chinese_and_preserves_anchors() {
        let content = "决定采用 PostgreSQL 18 作为事务记忆后端。后续压测验证端口 port=5432 与路径 /var/lib/pgdata，遇到 SQLSTATE=40001 自动重试。";
        let sum = generate_deterministic_summary("decision", content);
        assert!(!sum.is_empty());
        assert!(sum.contains("PostgreSQL 18"));
        assert!(sum.contains("port=5432") || sum.contains("/var/lib/pgdata"));
        assert!(sum.chars().count() <= SUMMARY_TOTAL_MAX_CHARS + 2);
    }

    #[test]
    fn deterministic_summary_handles_multibyte_truncation_safely() {
        let long_cjk = "核心架构原则".repeat(60);
        let sum = generate_deterministic_summary("note", &long_cjk);
        assert!(sum.chars().count() <= SUMMARY_TOTAL_MAX_CHARS + 2);
        assert!(sum.ends_with('…'));
    }

    #[test]
    fn extract_search_terms_supports_cjk_bigrams_and_ascii() {
        let terms = extract_search_terms("数据库迁移端口 port=5432 故障排查");
        assert!(terms.iter().any(|t| t == "数据"));
        assert!(terms.iter().any(|t| t == "迁移"));
        assert!(terms.iter().any(|t| t == "端口"));
        assert!(terms.iter().any(|t| t == "port"));
        assert!(terms.iter().any(|t| t == "5432"));
    }

    #[test]
    fn sqlite_sleep_compaction_lineage_drilldown_and_reverse_lookup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut cfg = crate::config::Config {
            data_dir: dir.path().to_path_buf(),
            ..Default::default()
        };
        cfg.memory.provider = "builtin".to_string();
        cfg.memory.sleep_min_events = 3;
        cfg.memory.sleep_max_batch = 64;

        let storage = Storage::open_in_memory()?;
        for i in 1..=5 {
            storage.insert_memory(&MemoryRecord {
                id: format!("auto_sync:db-{i}"),
                memory_type: "note".to_string(),
                content: format!(
                    "auto_sync: Periodic DB patrol #{i} confirmed port=5432 replica lag marker=LAG_DETAIL_{i}."
                ),
                summary: Some(format!("db patrol #{i}")),
                source_agent: Some("hook".to_string()),
                source_session: Some("sess-db".to_string()),
                tags: vec!["dbops".to_string(), "auto_sync".to_string()],
                weight: 0.45,
                pinned: false,
                status: "active".to_string(),
                embedding: Vec::new(),
                provenance: "hook".to_string(),
                confidence: 0.7,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })?;
        }

        let rep = crate::memory::SleepCompactionOrchestrator::execute(&storage, &cfg, false, true)?;
        assert_eq!(rep.state, "committed");
        assert_eq!(rep.events_compacted, 5);

        let full = inspect_memory_detail(&storage, "sleep-sum-dbops", None, 20, false)?;
        assert!(full.is_compacted_summary);
        assert_eq!(full.total_source_details, 5);
        assert_eq!(full.matched_source_details, 5);
        assert_eq!(full.source_details.len(), 5);

        let filtered =
            inspect_memory_detail(&storage, "sleep-sum-dbops", Some("LAG_DETAIL_3"), 20, false)?;
        assert_eq!(filtered.total_source_details, 5);
        assert_eq!(filtered.matched_source_details, 1);
        assert_eq!(filtered.source_details[0].id, "auto_sync:db-3");

        let rev = inspect_memory_detail(&storage, "auto_sync:db-1", None, 20, false)?;
        assert!(rev
            .parent_summaries
            .iter()
            .any(|p| p.id == "sleep-sum-dbops"));
        Ok(())
    }

    #[test]
    fn sleep_compaction_snapshot_rotation_preserves_lossless_history() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut cfg = crate::config::Config {
            data_dir: dir.path().to_path_buf(),
            ..Default::default()
        };
        cfg.memory.provider = "builtin".to_string();
        cfg.memory.sleep_min_events = 3;
        cfg.memory.sleep_max_batch = 64;

        let storage = Storage::open_in_memory()?;
        let old_payload = format!(
            "LEGACY_ANCHOR_9911 {}",
            "Historical compacted summary block. ".repeat(420)
        );
        assert!(old_payload.len() > 12 * 1024);
        storage.insert_memory(&MemoryRecord {
            id: "sleep-sum-rot".to_string(),
            memory_type: "experience".to_string(),
            content: old_payload.clone(),
            summary: Some("Sleep compacted summary (rot)".to_string()),
            source_agent: Some("sleep_time_compactor".to_string()),
            source_session: Some("prev-trace".to_string()),
            tags: vec![
                "rot".to_string(),
                "sleep_compacted".to_string(),
                "sleep_summary".to_string(),
            ],
            weight: 0.7,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
            provenance: "sleep_compaction".to_string(),
            confidence: 0.7,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        })?;

        for i in 1..=3 {
            storage.insert_memory(&MemoryRecord {
                id: format!("auto_sync:rot-{i}"),
                memory_type: "note".to_string(),
                content: format!("auto_sync: Rotation check #{i} verified port=6432."),
                summary: Some(format!("rot #{i}")),
                source_agent: Some("hook".to_string()),
                source_session: Some("sess-rot".to_string()),
                tags: vec!["rot".to_string(), "auto_sync".to_string()],
                weight: 0.4,
                pinned: false,
                status: "active".to_string(),
                embedding: Vec::new(),
                provenance: "hook".to_string(),
                confidence: 0.7,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })?;
        }

        let rep = crate::memory::SleepCompactionOrchestrator::execute(&storage, &cfg, false, true)?;
        assert_eq!(rep.state, "committed");

        let all = storage.list_all_memories(20)?;
        let snap = all
            .iter()
            .find(|m| m.id.starts_with("sleep-sum-rot-snap-"))
            .expect("rotated snapshot must exist");
        assert_eq!(snap.status, "archived");
        assert!(snap.tags.iter().any(|t| t == SLEEP_SNAPSHOT_TAG));
        assert!(snap.content.contains("LEGACY_ANCHOR_9911"));

        let detail = inspect_memory_detail(&storage, "sleep-sum-rot", None, 20, false)?;
        assert!(
            detail.source_details.iter().any(|d| d.id == snap.id)
                || detail.memory.content.contains(&snap.id),
            "rotated summary must remain linked to lossless snapshot"
        );
        Ok(())
    }
}
