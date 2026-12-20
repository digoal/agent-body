//! 记忆品质评估、正向加权、软降权、自然衰减与分级安全淘汰引擎（零新表 / 零新 SPI）。
//!
//! 标签规范（复用 `memories.tags`，写入入口剥离防伪造）：
//! - `boost:<N>`：正向加权次数（提高评分、延长半衰期、抬升排序）
//! - `penalize:<N>`：软降权次数（保留 active 与可召回性，但下沉排序并累计淘汰风险）
//! - `govern_decayed_at:<YYYY-MM-DD>`：最近一次治理衰减日期（7 天冷却防重复衰减）
//! - `govern_evicted`：由品质治理淘汰为 `outdated` 的可逆标记（可通过 `memory restore` 恢复）

use std::collections::HashSet;

use anyhow::Result;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::memory::lifecycle::SalienceScorer;
use crate::memory::revision;
use crate::storage::{MemoryRecord, Storage};

pub const BOOST_TAG_PREFIX: &str = "boost:";
pub const PENALIZE_TAG_PREFIX: &str = "penalize:";
pub const GOVERN_DECAYED_PREFIX: &str = "govern_decayed_at:";
pub const GOVERN_EVICTED_TAG: &str = "govern_evicted";

pub(crate) const DEFAULT_BOOST_DELTA: f32 = 0.15;
pub(crate) const DEFAULT_DOWNWEIGHT_FACTOR: f32 = 0.65;
pub(crate) const DEFAULT_EVICT_THRESHOLD: f32 = 0.35;
pub(crate) const DEFAULT_DECAY_DAYS: f32 = 30.0;
pub(crate) const DEFAULT_MAX_EVICT: usize = 20;
pub(crate) const MIN_MEMORY_WEIGHT: f32 = 0.05;
pub(crate) const DECAY_COOLDOWN_DAYS: i64 = 7;

/// 判断某个标签是否属于品质治理保留标签（写入入口剥离，防止外部伪造）
pub fn is_reserved_quality_tag(tag: &str) -> bool {
    tag.starts_with(BOOST_TAG_PREFIX)
        || tag.starts_with(PENALIZE_TAG_PREFIX)
        || tag.starts_with(GOVERN_DECAYED_PREFIX)
        || tag == GOVERN_EVICTED_TAG
}

pub fn get_boost_count(tags: &[String]) -> u32 {
    tags.iter()
        .filter_map(|t| t.strip_prefix(BOOST_TAG_PREFIX))
        .filter_map(|n| n.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
}

pub fn set_boost_count(tags: &mut Vec<String>, count: u32) {
    tags.retain(|t| !t.starts_with(BOOST_TAG_PREFIX));
    if count > 0 {
        tags.push(format!("{BOOST_TAG_PREFIX}{count}"));
    }
}

pub fn get_penalize_count(tags: &[String]) -> u32 {
    tags.iter()
        .filter_map(|t| t.strip_prefix(PENALIZE_TAG_PREFIX))
        .filter_map(|n| n.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
}

pub fn set_penalize_count(tags: &mut Vec<String>, count: u32) {
    tags.retain(|t| !t.starts_with(PENALIZE_TAG_PREFIX));
    if count > 0 {
        tags.push(format!("{PENALIZE_TAG_PREFIX}{count}"));
    }
}

pub fn last_decayed_date(tags: &[String]) -> Option<NaiveDate> {
    tags.iter()
        .filter_map(|t| t.strip_prefix(GOVERN_DECAYED_PREFIX))
        .filter_map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .max()
}

pub(crate) fn set_decayed_date(tags: &mut Vec<String>, date: NaiveDate) {
    tags.retain(|t| !t.starts_with(GOVERN_DECAYED_PREFIX));
    tags.push(format!("{GOVERN_DECAYED_PREFIX}{}", date.format("%Y-%m-%d")));
}

pub(crate) fn round3(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// 取 `last_accessed_at` 与 `last_verified_at` 中较新者的 RFC3339 时间戳计算真实经过天数
pub fn elapsed_days_since_fresh(rec: &MemoryRecord, now: DateTime<Utc>) -> Option<f32> {
    let parse_ts = |raw: &Option<String>| -> Option<DateTime<Utc>> {
        raw.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
    };
    let latest = match (parse_ts(&rec.last_accessed_at), parse_ts(&rec.last_verified_at)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }?;
    let secs = now.signed_duration_since(latest).num_seconds().max(0);
    Some(secs as f32 / 86_400.0)
}

/// 混合检索 RRF 品质敏感排序调制因子（拉开高权重/加权/高信与低权重/软降权记忆的差距，但不硬归零）
pub fn recall_ranking_multiplier(m: &MemoryRecord) -> f32 {
    let w = m.weight.clamp(0.0, 1.0);
    let weight_factor = 0.55 + 0.65 * w; // [0.55, 1.20]
    let pin_bonus = if m.pinned { 0.12 } else { 0.0 };
    let heat_bonus = ((m.access_count.max(0) as f32).ln_1p() * 0.035).min(0.12);
    let trust_bonus = match m.trust_level.as_str() {
        "high" => 0.08,
        "low" => -0.15,
        _ => 0.0,
    };
    let evidence_bonus = if !revision::memory_evidence_refs(&m.tags).is_empty() {
        0.06
    } else {
        0.0
    };
    let boost_cnt = get_boost_count(&m.tags);
    let boost_bonus = (0.05 * (1.0 + boost_cnt as f32).ln()).min(0.15);
    let pen_cnt = get_penalize_count(&m.tags);
    let pen_mult = (1.0 - 0.15 * (pen_cnt.min(4) as f32)).max(0.40);

    ((weight_factor + pin_bonus + heat_bonus + trust_bonus + evidence_bonus + boost_bonus) * pen_mult)
        .clamp(0.25, 1.80)
}

/// 记忆品质等级
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QualityTier {
    Golden,
    Healthy,
    Cooling,
    Low,
}

impl QualityTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            QualityTier::Golden => "golden",
            QualityTier::Healthy => "healthy",
            QualityTier::Cooling => "cooling",
            QualityTier::Low => "low",
        }
    }

    pub fn from_score(score: f32) -> Self {
        if score >= 0.80 {
            QualityTier::Golden
        } else if score >= 0.55 {
            QualityTier::Healthy
        } else if score >= 0.35 {
            QualityTier::Cooling
        } else {
            QualityTier::Low
        }
    }
}

/// 治理建议动作
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GovernAction {
    Keep,
    DecayWeight,
    ArchiveCold,
    EvictOutdated,
}

/// 品质分项明细（可解释、可审计）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityBreakdown {
    pub base_value: f32,
    pub trust_delta: f32,
    pub evidence_bonus: f32,
    pub reinforcement_delta: f32,
    pub heat_bonus: f32,
    pub freshness_decay: f32,
    pub content_delta: f32,
    pub risk_penalty: f32,
}

/// 单条记忆的品质评估结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryQualityAssessment {
    pub memory_id: String,
    pub memory_type: String,
    pub status: String,
    pub score: f32,
    pub tier: QualityTier,
    pub weight: f32,
    pub confidence: f32,
    pub trust_level: String,
    pub pinned: bool,
    pub access_count: i64,
    pub boost_count: u32,
    pub penalize_count: u32,
    pub evidence_count: usize,
    pub elapsed_days: Option<f32>,
    pub protected: bool,
    pub protection_reason: Option<String>,
    pub recommended_action: GovernAction,
    pub reasons: Vec<String>,
    pub summary_preview: String,
    pub breakdown: QualityBreakdown,
}

fn memory_type_base_score(memory_type: &str) -> f32 {
    match memory_type {
        "decision" | "preference" => 0.76,
        "experience" => 0.70,
        "fact" => 0.66,
        "task" => 0.54,
        _ => 0.48,
    }
}

fn memory_half_life_days(rec: &MemoryRecord, is_auto: bool, boost_cnt: u32) -> f32 {
    let base = if is_auto {
        14.0
    } else {
        match rec.memory_type.as_str() {
            "decision" | "preference" => 180.0,
            "experience" | "fact" => 90.0,
            "note" => 45.0,
            "task" => 30.0,
            _ => 45.0,
        }
    };
    base * (1.0 + 0.5 * boost_cnt as f32)
}

fn has_high_density_signal(content: &str) -> bool {
    let chars = content.chars().count();
    if chars < 24 {
        return false;
    }
    content.contains('/')
        || content.contains("::")
        || content.contains('=')
        || content.contains("决定")
        || content.contains("原则")
        || content.contains("禁止")
        || content.contains("必须")
        || content.contains("根因")
        || content.contains("修复")
        || content.bytes().any(|b| b.is_ascii_digit())
}

fn token_jaccard_similarity(a: &str, b: &str) -> f32 {
    let set_a: HashSet<String> = crate::memory::lineage::extract_search_terms(a)
        .into_iter()
        .collect();
    let set_b: HashSet<String> = crate::memory::lineage::extract_search_terms(b)
        .into_iter()
        .collect();
    if set_a.len() < 3 || set_b.len() < 3 {
        return 0.0;
    }
    let inter = set_a.intersection(&set_b).count();
    let union = set_a.union(&set_b).count();
    if union == 0 {
        0.0
    } else {
        inter as f32 / union as f32
    }
}

/// 判断是否与语料库中更高优先/更早的活跃记忆高度重复
fn has_near_duplicate_peer(rec: &MemoryRecord, peers: &[MemoryRecord]) -> bool {
    if rec.pinned || rec.id.starts_with("sleep-sum-") {
        return false;
    }
    for peer in peers {
        if peer.id == rec.id || peer.status != "active" {
            continue;
        }
        let peer_stronger = peer.pinned
            || peer.weight > rec.weight + 0.01
            || (peer.weight == rec.weight && peer.id < rec.id);
        if !peer_stronger {
            continue;
        }
        if token_jaccard_similarity(&rec.content, &peer.content) >= 0.80 {
            return true;
        }
    }
    false
}

/// 多维确定性评估单条记忆的品质、保护状态与治理建议
pub fn assess_memory_quality(
    rec: &MemoryRecord,
    peers: &[MemoryRecord],
    now: DateTime<Utc>,
) -> MemoryQualityAssessment {
    let is_auto = SalienceScorer::looks_like_auto_sync(&rec.id, &rec.content, &rec.tags);
    let boost_count = get_boost_count(&rec.tags);
    let penalize_count = get_penalize_count(&rec.tags);
    let evidence_count = revision::memory_evidence_refs(&rec.tags).len();
    let elapsed_days = elapsed_days_since_fresh(rec, now);
    let mut reasons = Vec::new();

    let type_base = memory_type_base_score(&rec.memory_type);
    let base_value =
        0.50 * type_base + 0.35 * rec.weight.clamp(0.0, 1.0) + 0.15 * rec.confidence.clamp(0.0, 1.0);

    let trust_delta = match rec.trust_level.as_str() {
        "high" => 0.10,
        "low" => -0.28,
        _ => 0.0,
    };

    let evidence_bonus = if evidence_count >= 2 {
        reasons.push(format!("多证据支撑({evidence_count})"));
        0.12
    } else if evidence_count == 1 {
        reasons.push("有证据引用".to_string());
        0.08
    } else {
        0.0
    };

    let boost_bonus = (0.06 * (1.0 + boost_count as f32).ln()).min(0.18);
    let pen_penalty = (0.13 * penalize_count as f32).min(0.45);
    let reinforcement_delta = boost_bonus - pen_penalty;
    if boost_count > 0 {
        reasons.push(format!("正向加权({boost_count}次)"));
    }
    if penalize_count > 0 {
        reasons.push(format!("软降权({penalize_count}次)"));
    }

    let heat_bonus = (0.05 * (1.0 + rec.access_count.max(0) as f32).ln()).min(0.14);
    if rec.access_count >= 5 {
        reasons.push(format!("高频命中({}次)", rec.access_count));
    }

    let effective_days = elapsed_days.unwrap_or(if is_auto { 7.0 } else { 0.0 });
    let freshness_decay = if rec.pinned || effective_days <= 0.0 {
        0.0
    } else {
        let half_life = memory_half_life_days(rec, is_auto, boost_count);
        -((1.0 - (-effective_days / half_life).exp()) * 0.28)
    };
    if freshness_decay <= -0.10 {
        reasons.push(format!("冷置衰减({effective_days:.0}天)"));
    }

    let mut content_delta = 0.0f32;
    if has_high_density_signal(&rec.content) {
        content_delta += 0.04;
    }
    let is_auto_noise = is_auto && evidence_count == 0 && boost_count == 0 && !rec.pinned;
    if is_auto_noise {
        content_delta -= 0.12;
        reasons.push("auto_sync自动同步低密噪声".to_string());
    } else if !rec.pinned
        && rec.memory_type == "note"
        && evidence_count == 0
        && boost_count == 0
        && rec.content.chars().count() < 12
    {
        content_delta -= 0.10;
        reasons.push("极短无证据笔记".to_string());
    }
    if has_near_duplicate_peer(rec, peers) {
        content_delta -= 0.08;
        reasons.push("高冗余重复记忆".to_string());
    }

    let mut risk_penalty = 0.0f32;
    if !rec.contradiction_refs.is_empty() {
        risk_penalty -= 0.35;
        reasons.push(format!("存在矛盾隔离({}条)", rec.contradiction_refs.len()));
    }
    if rec.demote_count > 0 {
        risk_penalty -= 0.40;
        reasons.push(format!("已被硬降权({}次)", rec.demote_count));
    }
    if rec.is_expired() {
        risk_penalty -= 0.50;
        reasons.push("已过有效期".to_string());
    }

    let raw_score = base_value
        + trust_delta
        + evidence_bonus
        + reinforcement_delta
        + heat_bonus
        + freshness_decay
        + content_delta
        + risk_penalty;
    let score = round3(raw_score.clamp(0.0, 1.0));
    let tier = QualityTier::from_score(score);

    // 保护护栏：避免核心资产/压缩摘要/高频/高信加权记忆被误衰减或误淘汰
    let protection_reason = if rec.pinned {
        Some("pinned_protected".to_string())
    } else if rec.id.starts_with("sleep-sum-") {
        Some("compacted_summary_protected".to_string())
    } else if rec.trust_level == "high" && boost_count >= 1 && penalize_count == 0 {
        Some("high_trust_boosted".to_string())
    } else if rec.access_count >= 5 && penalize_count == 0 && !rec.is_expired() {
        Some("high_heat_active".to_string())
    } else if score >= 0.80
        && penalize_count == 0
        && rec.contradiction_refs.is_empty()
        && rec.demote_count == 0
    {
        Some("golden_tier".to_string())
    } else {
        None
    };
    let protected = protection_reason.is_some();

    let recommended_action = if protected || rec.status != "active" {
        GovernAction::Keep
    } else if (score < DEFAULT_EVICT_THRESHOLD
        && (penalize_count >= 2 || rec.is_expired() || is_auto_noise))
        || score < DEFAULT_EVICT_THRESHOLD * 0.65
    {
        GovernAction::EvictOutdated
    } else if score < DEFAULT_EVICT_THRESHOLD {
        GovernAction::ArchiveCold
    } else if (elapsed_days.unwrap_or(0.0) >= DEFAULT_DECAY_DAYS
        || matches!(tier, QualityTier::Cooling))
        && rec.weight > 0.25
    {
        GovernAction::DecayWeight
    } else {
        GovernAction::Keep
    };

    let summary_preview = rec
        .summary
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::memory::lineage::generate_deterministic_summary(&rec.memory_type, &rec.content));

    MemoryQualityAssessment {
        memory_id: rec.id.clone(),
        memory_type: rec.memory_type.clone(),
        status: rec.status.clone(),
        score,
        tier,
        weight: round3(rec.weight),
        confidence: round3(rec.confidence),
        trust_level: rec.trust_level.clone(),
        pinned: rec.pinned,
        access_count: rec.access_count,
        boost_count,
        penalize_count,
        evidence_count,
        elapsed_days: elapsed_days.map(round3),
        protected,
        protection_reason,
        recommended_action,
        reasons,
        summary_preview,
        breakdown: QualityBreakdown {
            base_value: round3(base_value),
            trust_delta: round3(trust_delta),
            evidence_bonus: round3(evidence_bonus),
            reinforcement_delta: round3(reinforcement_delta),
            heat_bonus: round3(heat_bonus),
            freshness_decay: round3(freshness_decay),
            content_delta: round3(content_delta),
            risk_penalty: round3(risk_penalty),
        },
    }
}

/// 品质等级分布统计
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QualityTierCounts {
    pub golden: usize,
    pub healthy: usize,
    pub cooling: usize,
    pub low: usize,
}

/// 活跃记忆品质全景报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryQualityReport {
    pub total_active: usize,
    pub avg_score: f32,
    pub tier_counts: QualityTierCounts,
    pub protected_count: usize,
    pub compacted_summary_count: usize,
    pub items: Vec<MemoryQualityAssessment>,
}

/// 评估活跃记忆品质分布并输出排序清单（默认从低分到高分排列，便于优先治理低质条目）
pub fn evaluate_memory_quality(
    storage: &Storage,
    tier_filter: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> Result<MemoryQualityReport> {
    let active = storage.list_all_active_memories(1000)?;
    let now = Utc::now();
    let tier_norm = tier_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let q_terms = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(crate::memory::lineage::extract_search_terms)
        .unwrap_or_default();

    let mut tier_counts = QualityTierCounts::default();
    let mut protected_count = 0usize;
    let mut compacted_summary_count = 0usize;
    let mut score_sum = 0.0f32;
    let mut items = Vec::new();

    for rec in &active {
        if crate::memory::lineage::is_compacted_summary_record(rec) {
            compacted_summary_count += 1;
        }
        let assessed = assess_memory_quality(rec, &active, now);
        score_sum += assessed.score;
        if assessed.protected {
            protected_count += 1;
        }
        match assessed.tier {
            QualityTier::Golden => tier_counts.golden += 1,
            QualityTier::Healthy => tier_counts.healthy += 1,
            QualityTier::Cooling => tier_counts.cooling += 1,
            QualityTier::Low => tier_counts.low += 1,
        }
        if let Some(ref want_tier) = tier_norm {
            if assessed.tier.as_str() != want_tier.as_str() {
                continue;
            }
        }
        if !q_terms.is_empty() {
            let hay = format!(
                "{} {} {}",
                rec.id,
                rec.content,
                rec.summary.as_deref().unwrap_or("")
            )
            .to_ascii_lowercase();
            if !q_terms.iter().any(|t| hay.contains(t.as_str())) {
                continue;
            }
        }
        items.push(assessed);
    }

    items.sort_by(|a, b| {
        a.score
            .partial_cmp(&b.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.memory_id.cmp(&b.memory_id))
    });
    let eff_limit = limit.clamp(1, 500);
    items.truncate(eff_limit);

    let avg_score = if active.is_empty() {
        0.0
    } else {
        round3(score_sum / active.len() as f32)
    };

    Ok(MemoryQualityReport {
        total_active: active.len(),
        avg_score,
        tier_counts,
        protected_count,
        compacted_summary_count,
        items,
    })
}


pub use crate::memory::quality_ops::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn make_mem(id: &str, mtype: &str, content: &str, weight: f32) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(),
            memory_type: mtype.to_string(),
            content: content.to_string(),
            summary: Some(format!("summary {id}")),
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: Vec::new(),
            weight,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
            provenance: "test".to_string(),
            confidence: weight,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: Some(Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    #[test]
    fn quality_scoring_protects_pinned_summary_and_flags_low_noise() {
        let now = Utc::now();
        let mut pinned = make_mem("mem-pin", "decision", "核心架构原则：禁止在热路径做全表扫描 port=5432", 0.9);
        pinned.pinned = true;
        pinned.trust_level = "high".to_string();

        let summary = make_mem("sleep-sum-pg", "experience", "PG 连接池经验汇总 max_connections=250", 0.7);

        let mut noise = make_mem("auto_sync:noise1", "note", "ok", 0.25);
        noise.tags = vec!["auto_sync".to_string()];
        noise.trust_level = "low".to_string();
        noise.last_verified_at = Some((now - chrono::Duration::days(60)).to_rfc3339());

        let peers = vec![pinned.clone(), summary.clone(), noise.clone()];
        let q_pin = assess_memory_quality(&pinned, &peers, now);
        let q_sum = assess_memory_quality(&summary, &peers, now);
        let q_noise = assess_memory_quality(&noise, &peers, now);

        assert!(q_pin.protected);
        assert_eq!(q_pin.tier, QualityTier::Golden);
        assert!(q_sum.protected);
        assert_eq!(q_noise.tier, QualityTier::Low);
        assert_eq!(q_noise.recommended_action, GovernAction::EvictOutdated);
    }

}
