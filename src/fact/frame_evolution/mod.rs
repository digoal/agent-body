use std::collections::{HashMap, HashSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fact::knowledge_terms::{tokenize_terms, AliasCanonicalizer};
use crate::storage::models::{
    FactFrameRecord, FrameQueryFilter,
};
use crate::storage::spi::StorageProvider;

mod dream;
mod projection;
#[cfg(test)]
mod tests;

pub use dream::{
    crystallize_procedural_motifs, evolve_frame_metabolism, merge_entities_reversible,
    run_incremental_dream_cycle, split_entity_merge,
};
pub use projection::project_memory_to_frames;

const FUNCTIONAL_STATE_PREDICATES: &[&str] = &[
    "listens_on_port",
    "current_branch",
    "default_model",
    "runs_on",
    "located_at",
    "uses_provider",
    "status_of",
];

const MAX_QUERY_ANCHORS: usize = 15;
const MAX_CANDIDATE_FRAMES: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryOperator {
    Single,
    Temporal,
    Intersection,
    ListUnion,
    Count,
}

impl QueryOperator {
    /// 返回 (base_row_budget, ref_row_budget)，总和上限锁死在 10~20 条常数级
    pub fn row_budgets(self) -> (usize, usize) {
        match self {
            Self::Single => (6, 4),
            Self::Temporal => (8, 6),
            Self::Intersection => (8, 8),
            Self::ListUnion => (8, 10),
            Self::Count => (8, 12),
        }
    }

    pub fn total_budget(self) -> usize {
        let (base, refs) = self.row_budgets();
        base + refs
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestFrameOutcome {
    Inserted(String),
    Merged {
        frame_id: String,
        evidence_count: i64,
    },
    Quarantined {
        frame_id: String,
        reason: String,
    },
    NonIndexable(String),
}

#[derive(Debug, Clone)]
pub struct ScoredFrame {
    pub frame: FactFrameRecord,
    pub score: f64,
}

#[derive(Debug, Clone)]
pub struct FrameRecallResult {
    pub operator: QueryOperator,
    pub frames: Vec<ScoredFrame>,
    pub memory_scores: HashMap<String, f64>,
    pub memory_frame_ids: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DreamCycleReport {
    pub pairs_inspected: usize,
    pub merged_count: usize,
    pub neg_cached_count: usize,
    pub skipped_neg_cache: usize,
    pub merge_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetabolismReport {
    pub scanned_frames: usize,
    pub decayed_frames: usize,
    pub quarantined_frames: usize,
}

pub(super) fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

pub fn canonical_pair_hash(entity_a: &str, entity_b: &str) -> String {
    let a = entity_a.trim().to_ascii_lowercase();
    let b = entity_b.trim().to_ascii_lowercase();
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    sha256_hex(&format!("pair|{}|{}", lo, hi))
}

pub fn is_functional_state_predicate(predicate: &str) -> bool {
    let norm = predicate.trim().to_ascii_lowercase();
    FUNCTIONAL_STATE_PREDICATES.contains(&norm.as_str())
}

/// 双轨身份键：
/// - semantic / procedural 按 (kind, predicate, sorted_roles) 归并；
/// - episodic 额外加入 occurrence_key（有 event_date 按事件日期，否则用 source_memory_id 兜底防塌缩）。
pub fn compute_frame_identity_key(frame: &FactFrameRecord) -> String {
    let kind = frame.frame_kind.trim().to_ascii_lowercase();
    let pred = frame.predicate.trim().to_ascii_lowercase();
    let mut role_keys: Vec<String> = frame
        .roles
        .iter()
        .map(|r| {
            format!(
                "{}={}",
                r.role_name.trim().to_ascii_lowercase(),
                r.entity_id.trim().to_ascii_lowercase()
            )
        })
        .collect();
    role_keys.sort();
    role_keys.dedup();
    let roles_sig = role_keys.join(",");

    let raw = if kind == "episodic" {
        let occ = frame
            .literals
            .get("event_date")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if !frame.source_memory_id.trim().is_empty() {
                    format!("mem:{}", frame.source_memory_id.trim())
                } else {
                    format!("frm:{}", frame.frame_id.trim())
                }
            });
        format!("{}|{}|{}|occ:{}", kind, pred, roles_sig, occ)
    } else {
        format!("{}|{}|{}", kind, pred, roles_sig)
    };
    sha256_hex(&raw)
}

pub(super) fn merge_literals_deterministically(
    base: &serde_json::Value,
    incoming: &serde_json::Value,
) -> serde_json::Value {
    match (base, incoming) {
        (serde_json::Value::Object(b_map), serde_json::Value::Object(i_map)) => {
            let mut merged = serde_json::Map::new();
            let mut keys: Vec<String> = b_map.keys().chain(i_map.keys()).cloned().collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                match (b_map.get(&k), i_map.get(&k)) {
                    (Some(bv), Some(iv)) => {
                        // 为满足合并顺序无关的可交换性，同一标量键按规范化 JSON 字典序择一
                        let b_str = bv.to_string();
                        let i_str = iv.to_string();
                        if b_str <= i_str {
                            merged.insert(k, bv.clone());
                        } else {
                            merged.insert(k, iv.clone());
                        }
                    }
                    (Some(bv), None) => {
                        merged.insert(k, bv.clone());
                    }
                    (None, Some(iv)) => {
                        merged.insert(k, iv.clone());
                    }
                    (None, None) => {}
                }
            }
            serde_json::Value::Object(merged)
        }
        (serde_json::Value::Object(_), _) => base.clone(),
        (_, serde_json::Value::Object(_)) => incoming.clone(),
        _ => base.clone(),
    }
}

pub(super) fn merge_source_memory_ids(
    left: &[String],
    right: &[String],
    primary_left: &str,
    primary_right: &str,
) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for s in left.iter().chain(right.iter()) {
        let t = s.trim();
        if !t.is_empty() {
            all.push(t.to_string());
        }
    }
    if !primary_left.trim().is_empty() {
        all.push(primary_left.trim().to_string());
    }
    if !primary_right.trim().is_empty() {
        all.push(primary_right.trim().to_string());
    }
    all.sort();
    all.dedup();
    all
}

pub(super) fn primary_subject_entity(frame: &FactFrameRecord) -> Option<&str> {
    frame
        .roles
        .iter()
        .find(|r| r.role_name.eq_ignore_ascii_case("subject"))
        .or_else(|| frame.roles.first())
        .map(|r| r.entity_id.as_str())
}

pub(super) fn verify_procedural_grounding(
    provider: &dyn StorageProvider,
    frame: &FactFrameRecord,
) -> Result<std::result::Result<(), String>> {
    let Some(span) = frame
        .source_span
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(Err(
            "procedural frame 缺少非空 source_span 引文锚点".to_string()
        ));
    };
    if frame.source_memory_id.trim().is_empty() {
        return Ok(Err("procedural frame 缺少 source_memory_id".to_string()));
    }
    let Some(mem) = provider.get_memory_by_id(&frame.source_memory_id)? else {
        return Ok(Err(format!(
            "引文核验失败：底表记忆 {} 不存在",
            frame.source_memory_id
        )));
    };
    let grounded = mem.content.contains(span)
        || mem
            .summary
            .as_deref()
            .map(|s| s.contains(span))
            .unwrap_or(false);
    if grounded {
        Ok(Ok(()))
    } else {
        Ok(Err(format!(
            "引文核验失败：source_span 未作为精确子串出现在记忆 {} 原文中",
            frame.source_memory_id
        )))
    }
}

/// 确定性准入、引文核验、单值状态写时退位与可交换合并写入入口
pub fn ingest_fact_frame(
    provider: &dyn StorageProvider,
    mut frame: FactFrameRecord,
) -> Result<IngestFrameOutcome> {
    let now_iso = chrono::Utc::now().to_rfc3339();
    frame.frame_kind = frame.frame_kind.trim().to_ascii_lowercase();
    if frame.frame_kind.is_empty() {
        frame.frame_kind = "semantic".to_string();
    }
    frame.predicate = frame.predicate.trim().to_ascii_lowercase();
    if frame.frame_id.trim().is_empty() {
        frame.frame_id = format!("frm-{}", uuid::Uuid::new_v4().simple());
    }
    frame.source_memory_ids = merge_source_memory_ids(
        &frame.source_memory_ids,
        &[],
        &frame.source_memory_id,
        "",
    );
    frame.evidence_count = frame.evidence_count.max(1);
    if frame.valid_from.is_none() {
        frame.valid_from = Some(now_iso.clone());
    }
    if frame.created_at.is_none() {
        frame.created_at = Some(now_iso.clone());
    }
    frame.updated_at = Some(now_iso.clone());
    if frame.status.trim().is_empty() {
        frame.status = "active".to_string();
    }
    frame.identity_key = compute_frame_identity_key(&frame);

    if !frame.indexable {
        frame.roles.clear();
        provider.upsert_fact_frame(&frame)?;
        return Ok(IngestFrameOutcome::NonIndexable(frame.frame_id));
    }

    if frame.frame_kind == "procedural" {
        if let Err(reason) = verify_procedural_grounding(provider, &frame)? {
            frame.status = "quarantined".to_string();
            frame.indexable = false;
            provider.upsert_fact_frame(&frame)?;
            return Ok(IngestFrameOutcome::Quarantined {
                frame_id: frame.frame_id,
                reason,
            });
        }
    }

    if frame.frame_kind == "semantic" && is_functional_state_predicate(&frame.predicate) {
        if let Some(subj) = primary_subject_entity(&frame).map(str::to_string) {
            let candidates = provider.query_fact_frames(&FrameQueryFilter {
                entity_ids: vec![subj.clone()],
                predicate: Some(frame.predicate.clone()),
                frame_kind: Some("semantic".to_string()),
                status: Some("active".to_string()),
                only_indexable: true,
                limit: 64,
                ..Default::default()
            })?;
            for old in candidates {
                if old.identity_key != frame.identity_key
                    && primary_subject_entity(&old)
                        .map(|s| s.eq_ignore_ascii_case(&subj))
                        .unwrap_or(false)
                {
                    let _changed =
                        provider.supersede_fact_frame(&old.frame_id, &frame.frame_id, &now_iso)?;
                }
            }
        }
    }

    if let Some(mut existing) = provider.find_active_frame_by_identity(&frame.identity_key)? {
        existing.source_memory_ids = merge_source_memory_ids(
            &existing.source_memory_ids,
            &frame.source_memory_ids,
            &existing.source_memory_id,
            &frame.source_memory_id,
        );
        existing.evidence_count = existing.evidence_count.saturating_add(frame.evidence_count);
        existing.confidence = existing.confidence.max(frame.confidence);
        existing.salience_weight = existing.salience_weight.max(frame.salience_weight);
        existing.literals = merge_literals_deterministically(&existing.literals, &frame.literals);
        if existing.valid_from.is_none() {
            existing.valid_from = frame.valid_from.clone();
        } else if let (Some(a), Some(b)) = (&existing.valid_from, &frame.valid_from) {
            if b < a {
                existing.valid_from = Some(b.clone());
            }
        }
        if existing.source_span.is_none() {
            existing.source_span = frame.source_span.clone();
        }
        existing.updated_at = Some(now_iso);
        provider.upsert_fact_frame(&existing)?;
        return Ok(IngestFrameOutcome::Merged {
            frame_id: existing.frame_id,
            evidence_count: existing.evidence_count,
        });
    }

    provider.upsert_fact_frame(&frame)?;
    Ok(IngestFrameOutcome::Inserted(frame.frame_id))
}

pub fn classify_query_operator(query: &str) -> QueryOperator {
    let q = query.trim().to_ascii_lowercase();
    if q.contains("多少")
        || q.contains("几次")
        || q.contains("数量")
        || q.contains("总数")
        || q.contains("how many")
        || q.contains("count")
    {
        return QueryOperator::Count;
    }
    if q.contains("什么时候")
        || q.contains("何时")
        || q.contains("之前")
        || q.contains("之后")
        || q.contains("曾经")
        || q.contains("历史")
        || q.contains("最近")
        || q.contains("when")
        || q.contains("before")
        || q.contains("after")
        || q.contains("history")
    {
        return QueryOperator::Temporal;
    }
    if q.contains("同时")
        || q.contains("并且")
        || q.contains("交集")
        || q.contains("both")
        || q.contains("and also")
    {
        return QueryOperator::Intersection;
    }
    if q.contains("哪些")
        || q.contains("所有")
        || q.contains("列出")
        || q.contains("清单")
        || q.contains("list all")
        || q.contains("which")
    {
        return QueryOperator::ListUnion;
    }
    QueryOperator::Single
}

fn collect_anchor_entities(
    provider: &dyn StorageProvider,
    query: &str,
    tokens: &[String],
) -> Vec<String> {
    let q_lower = query.to_ascii_lowercase();
    let mut anchors: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if let Ok(nodes) = provider.list_all_fact_nodes(2000) {
        for n in nodes {
            let id_l = n.id.to_ascii_lowercase();
            let name_l = n.name.to_ascii_lowercase();
            let label_l = n.label.to_ascii_lowercase();
            let hit = (!name_l.is_empty() && q_lower.contains(&name_l))
                || (!label_l.is_empty() && q_lower.contains(&label_l))
                || tokens
                    .iter()
                    .any(|t| t == &name_l || t == &id_l || t == &label_l);
            if hit && seen.insert(n.id.clone()) {
                anchors.push(n.id);
                if anchors.len() >= MAX_QUERY_ANCHORS {
                    return anchors;
                }
            }
        }
    }

    for tok in tokens {
        if seen.insert(tok.clone()) {
            anchors.push(tok.clone());
            if anchors.len() >= MAX_QUERY_ANCHORS {
                break;
            }
        }
    }
    anchors
}

/// 算子预算封顶、枢纽对数度数惩罚与计划事件计数降权的确定性超图检索
pub fn recall_frames_for_query(
    provider: &dyn StorageProvider,
    query: &str,
    aliases: &AliasCanonicalizer,
) -> FrameRecallResult {
    let operator = classify_query_operator(query);
    let tokens = tokenize_terms(query, aliases);
    let anchors = collect_anchor_entities(provider, query, &tokens);
    let budget = operator.total_budget();
    let status_filter = if operator == QueryOperator::Temporal {
        None
    } else {
        Some("active".to_string())
    };

    let mut candidate_map: HashMap<String, FactFrameRecord> = HashMap::new();
    if !anchors.is_empty() {
        if let Ok(rows) = provider.query_fact_frames(&FrameQueryFilter {
            entity_ids: anchors.clone(),
            status: status_filter.clone(),
            only_indexable: true,
            limit: MAX_CANDIDATE_FRAMES,
            ..Default::default()
        }) {
            for f in rows {
                if f.status != "quarantined" && f.indexable {
                    candidate_map.insert(f.frame_id.clone(), f);
                }
            }
        }
    }

    if candidate_map.len() < budget {
        if let Ok(fallback_rows) = provider.query_fact_frames(&FrameQueryFilter {
            status: status_filter,
            only_indexable: true,
            limit: MAX_CANDIDATE_FRAMES,
            ..Default::default()
        }) {
            for f in fallback_rows {
                if f.status != "quarantined" && f.indexable {
                    candidate_map.entry(f.frame_id.clone()).or_insert(f);
                    if candidate_map.len() >= MAX_CANDIDATE_FRAMES {
                        break;
                    }
                }
            }
        }
    }

    let anchor_set: HashSet<String> = anchors.iter().map(|s| s.to_ascii_lowercase()).collect();
    let q_lower = query.to_ascii_lowercase();
    let mut degree_cache: HashMap<String, i64> = HashMap::new();
    let mut scored: Vec<ScoredFrame> = Vec::new();

    for (_fid, frame) in candidate_map {
        let mut matched_anchors = 0usize;
        let mut max_deg = 0i64;
        for role in &frame.roles {
            let eid_l = role.entity_id.to_ascii_lowercase();
            if anchor_set.contains(&eid_l)
                || tokens.iter().any(|t| eid_l.contains(t.as_str()))
                || q_lower.contains(&eid_l)
            {
                matched_anchors += 1;
            }
            let deg = *degree_cache
                .entry(role.entity_id.clone())
                .or_insert_with(|| provider.count_entity_frame_degree(&role.entity_id).unwrap_or(1));
            if deg > max_deg {
                max_deg = deg;
            }
        }

        let lit_str = frame.literals.to_string().to_ascii_lowercase();
        let pred_l = frame.predicate.to_ascii_lowercase();
        let span_l = frame
            .source_span
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut lex_hits = 0usize;
        for tok in &tokens {
            if pred_l.contains(tok.as_str())
                || lit_str.contains(tok.as_str())
                || span_l.contains(tok.as_str())
            {
                lex_hits += 1;
            }
        }

        if matched_anchors == 0 && lex_hits == 0 {
            continue;
        }

        let mut score = (matched_anchors as f64) * 0.85
            + (lex_hits as f64) * 0.45
            + (frame.confidence as f64) * 0.6
            + (frame.salience_weight as f64) * 0.5
            + 0.05 * ((1.0 + frame.evidence_count.max(0) as f64).ln());

        // 枢纽节点对数度数惩罚 (-0.15 * ln(1 + degree))，防止高频主角占满预算
        score -= 0.15 * ((1.0 + max_deg.max(0) as f64).ln());

        // 计数算子对 planned=true 帧执行强降权，防止未完成计划混入完成次数
        if operator == QueryOperator::Count
            && frame
                .literals
                .get("planned")
                .and_then(|v| v.as_bool())
                == Some(true)
        {
            score -= 1.5;
        }

        if operator == QueryOperator::Temporal
            && (frame.valid_from.is_some() || frame.literals.get("event_date").is_some())
        {
            score += 0.35;
        }

        scored.push(ScoredFrame { frame, score });
    }

    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.frame.frame_id.cmp(&b.frame.frame_id))
    });
    scored.truncate(budget);

    let mut memory_scores: HashMap<String, f64> = HashMap::new();
    let mut memory_frame_ids: HashMap<String, Vec<String>> = HashMap::new();
    for item in &scored {
        let rank_val = item.score.max(0.05);
        // O(1) bounded evidence fan-out: emit at most 2 representative source IDs per frame
        // (primary anchor + newest distinct linked ID) and never exceed operator `budget`.
        let mut candidates: Vec<&str> = Vec::with_capacity(2);
        if !item.frame.source_memory_id.is_empty() {
            candidates.push(item.frame.source_memory_id.as_str());
        }
        if let Some(newest) = item
            .frame
            .source_memory_ids
            .iter()
            .rev()
            .find(|id| !id.is_empty() && id.as_str() != item.frame.source_memory_id.as_str())
        {
            candidates.push(newest.as_str());
        }
        for mem_id in candidates {
            if !memory_scores.contains_key(mem_id) && memory_scores.len() >= budget {
                continue;
            }
            let entry = memory_scores.entry(mem_id.to_string()).or_insert(0.0);
            if rank_val > *entry {
                *entry = rank_val;
            }
            let fids = memory_frame_ids.entry(mem_id.to_string()).or_default();
            if !fids.contains(&item.frame.frame_id) {
                fids.push(item.frame.frame_id.clone());
            }
        }
    }

    FrameRecallResult {
        operator,
        frames: scored,
        memory_scores,
        memory_frame_ids,
    }
}
