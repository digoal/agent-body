//! 记忆品质变更与批量分级治理执行器（正向加权 / 软降权 / 衰减 / 冷归档 / 可逆淘汰）。
//!
//! 从 `memory::quality` 拆分以维持单文件精炼（`< 1000L`），所有公开符号经 `memory::quality` 统一重导出。

use anyhow::{bail, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::memory::lifecycle::SalienceScorer;
use crate::memory::quality::{
    assess_memory_quality, get_boost_count, get_penalize_count, last_decayed_date, round3,
    set_boost_count, set_decayed_date, set_penalize_count, GovernAction, MemoryQualityAssessment,
    QualityTier, DECAY_COOLDOWN_DAYS, DEFAULT_BOOST_DELTA, DEFAULT_DECAY_DAYS,
    DEFAULT_DOWNWEIGHT_FACTOR, DEFAULT_EVICT_THRESHOLD, DEFAULT_MAX_EVICT, GOVERN_EVICTED_TAG,
    MIN_MEMORY_WEIGHT,
};
use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};
use crate::storage::{MemoryRecord, Storage};

/// 正向加权请求
#[derive(Debug, Clone, Deserialize)]
pub struct MemoryBoostRequest {
    pub memory_id: String,
    #[serde(default)]
    pub delta: Option<f32>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub pin: Option<bool>,
    #[serde(default)]
    pub trust_level: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
}

/// 软降权请求（保留 active 与可召回性，区别于 `demote_memory` 硬归零）
#[derive(Debug, Clone, Deserialize)]
pub struct MemoryDownweightRequest {
    pub memory_id: String,
    #[serde(default)]
    pub factor: Option<f32>,
    #[serde(default)]
    pub delta: Option<f32>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
}

/// 加权 / 软降权变更回执
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryWeightMutationResult {
    pub memory_id: String,
    pub action: String,
    pub old_weight: f32,
    pub new_weight: f32,
    pub old_confidence: f32,
    pub new_confidence: f32,
    pub old_score: f32,
    pub new_score: f32,
    pub new_tier: QualityTier,
    pub trust_level: String,
    pub pinned: bool,
    pub boost_count: u32,
    pub penalize_count: u32,
    pub status: String,
    pub reason: Option<String>,
    pub eviction_warning: Option<String>,
}

fn sanitize_governance_reason(raw: Option<&str>) -> Result<Option<String>> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let redacted = SecretRedactor::redact_single_line(text);
    let scan = PromptInjectionScanner::scan_and_sanitize(&redacted);
    if scan.suspected {
        bail!(
            "PROMPT_INJECTION_BLOCKED: 治理原因命中疑似提示词注入模式 ({})",
            scan.matched_patterns.join(", ")
        );
    }
    Ok(Some(redacted))
}

/// 正向加权记忆：提升 weight/confidence、递增 `boost:N`、刷新 `last_verified_at`、按需置顶/提信
pub fn boost_memory(
    storage: &Storage,
    req: &MemoryBoostRequest,
) -> Result<MemoryWeightMutationResult> {
    let id = req.memory_id.trim();
    if id.is_empty() {
        bail!("memory_id 不能为空");
    }
    let mut rec = storage
        .get_memory_by_id(id)?
        .ok_or_else(|| anyhow::anyhow!("未找到记忆: {id}"))?;
    if rec.status != "active" || rec.is_demoted() {
        bail!(
            "记忆 {id} 当前状态为 {} (demote_count={})，请先执行 memory restore 恢复后再加权",
            rec.status,
            rec.demote_count
        );
    }

    let clean_reason = sanitize_governance_reason(req.reason.as_deref())?;
    let peers = storage.list_all_active_memories(200).unwrap_or_default();
    let now = Utc::now();
    let old_score = assess_memory_quality(&rec, &peers, now).score;
    let old_weight = rec.weight;
    let old_confidence = rec.confidence;

    let delta = match req.delta {
        Some(d) => {
            if !d.is_finite() {
                bail!("delta 必须为有限数值");
            }
            d.clamp(0.01, 0.50)
        }
        None => DEFAULT_BOOST_DELTA,
    };
    rec.weight = (rec.weight + delta).clamp(MIN_MEMORY_WEIGHT, 1.0);
    rec.confidence = (rec.confidence + delta * 0.5).clamp(MIN_MEMORY_WEIGHT, 1.0);
    let new_boost = get_boost_count(&rec.tags).saturating_add(1);
    set_boost_count(&mut rec.tags, new_boost);
    rec.last_verified_at = Some(now.to_rfc3339());

    if let Some(pin) = req.pin {
        rec.pinned = pin;
    }
    if let Some(ref trust) = req.trust_level {
        let t = trust.trim().to_ascii_lowercase();
        if !t.is_empty() {
            rec.trust_level = t;
            rec.validate_trust()?;
        }
    }

    storage.insert_memory(&rec)?;
    let new_assessed = assess_memory_quality(&rec, &peers, now);

    let actor = req.actor.as_deref().unwrap_or("operator");
    AuditLogger::record_best_effort(
        storage,
        AuditEventInput::in_agent("memory_governance", actor, "memory_boost")
            .with_target("memory_id", id)
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "old_weight": round3(old_weight),
                "new_weight": round3(rec.weight),
                "boost_count": new_boost,
                "old_score": old_score,
                "new_score": new_assessed.score,
                "pinned": rec.pinned,
                "trust_level": rec.trust_level,
                "reason": clean_reason,
            })),
    );

    Ok(MemoryWeightMutationResult {
        memory_id: rec.id,
        action: "boost".to_string(),
        old_weight: round3(old_weight),
        new_weight: round3(rec.weight),
        old_confidence: round3(old_confidence),
        new_confidence: round3(rec.confidence),
        old_score,
        new_score: new_assessed.score,
        new_tier: new_assessed.tier,
        trust_level: rec.trust_level,
        pinned: rec.pinned,
        boost_count: new_boost,
        penalize_count: get_penalize_count(&rec.tags),
        status: rec.status,
        reason: clean_reason,
        eviction_warning: None,
    })
}

/// 软降权记忆：降低 weight/confidence、递增 `penalize:N`，保持 active 且仍可被召回但排序靠后
pub fn downweight_memory(
    storage: &Storage,
    req: &MemoryDownweightRequest,
) -> Result<MemoryWeightMutationResult> {
    let id = req.memory_id.trim();
    if id.is_empty() {
        bail!("memory_id 不能为空");
    }
    let mut rec = storage
        .get_memory_by_id(id)?
        .ok_or_else(|| anyhow::anyhow!("未找到记忆: {id}"))?;
    if rec.status != "active" || rec.is_demoted() {
        bail!(
            "记忆 {id} 当前状态为 {} (demote_count={})，无法软降权",
            rec.status,
            rec.demote_count
        );
    }

    let clean_reason = sanitize_governance_reason(req.reason.as_deref())?;
    let peers = storage.list_all_active_memories(200).unwrap_or_default();
    let now = Utc::now();
    let old_score = assess_memory_quality(&rec, &peers, now).score;
    let old_weight = rec.weight;
    let old_confidence = rec.confidence;

    rec.weight = if let Some(delta) = req.delta {
        if !delta.is_finite() {
            bail!("delta 必须为有限数值");
        }
        let d = delta.clamp(0.01, 0.80);
        (rec.weight - d).max(MIN_MEMORY_WEIGHT)
    } else {
        let factor = match req.factor {
            Some(f) => {
                if !f.is_finite() {
                    bail!("factor 必须为有限数值");
                }
                f.clamp(0.10, 0.95)
            }
            None => DEFAULT_DOWNWEIGHT_FACTOR,
        };
        (rec.weight * factor).max(MIN_MEMORY_WEIGHT)
    };
    rec.confidence = (rec.confidence * 0.90).max(0.10);
    let new_pen = get_penalize_count(&rec.tags).saturating_add(1);
    set_penalize_count(&mut rec.tags, new_pen);

    storage.insert_memory(&rec)?;
    let new_assessed = assess_memory_quality(&rec, &peers, now);

    let eviction_warning = if new_pen >= 3 || new_assessed.score < DEFAULT_EVICT_THRESHOLD {
        Some(format!(
            "该记忆已累计软降权 {new_pen} 次，品质分 {:.3}，可进入 memory govern 淘汰/归档候选",
            new_assessed.score
        ))
    } else {
        None
    };

    let actor = req.actor.as_deref().unwrap_or("operator");
    AuditLogger::record_best_effort(
        storage,
        AuditEventInput::in_agent("memory_governance", actor, "memory_downweight")
            .with_target("memory_id", id)
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "old_weight": round3(old_weight),
                "new_weight": round3(rec.weight),
                "penalize_count": new_pen,
                "old_score": old_score,
                "new_score": new_assessed.score,
                "reason": clean_reason,
                "eviction_warning": eviction_warning,
            })),
    );

    Ok(MemoryWeightMutationResult {
        memory_id: rec.id,
        action: "downweight".to_string(),
        old_weight: round3(old_weight),
        new_weight: round3(rec.weight),
        old_confidence: round3(old_confidence),
        new_confidence: round3(rec.confidence),
        old_score,
        new_score: new_assessed.score,
        new_tier: new_assessed.tier,
        trust_level: rec.trust_level,
        pinned: rec.pinned,
        boost_count: get_boost_count(&rec.tags),
        penalize_count: new_pen,
        status: rec.status,
        reason: clean_reason,
        eviction_warning,
    })
}

/// 分级治理运行选项（默认 `apply=false` 只读干跑预览）
#[derive(Debug, Clone, Deserialize)]
pub struct MemoryGovernOptions {
    #[serde(default)]
    pub apply: bool,
    #[serde(default = "default_evict_threshold")]
    pub evict_threshold: f32,
    #[serde(default = "default_decay_days")]
    pub decay_days: f32,
    #[serde(default = "default_max_evict")]
    pub max_evict: usize,
    #[serde(default = "default_govern_limit")]
    pub limit: usize,
    #[serde(default)]
    pub actor: Option<String>,
}

fn default_evict_threshold() -> f32 {
    DEFAULT_EVICT_THRESHOLD
}
fn default_decay_days() -> f32 {
    DEFAULT_DECAY_DAYS
}
fn default_max_evict() -> usize {
    DEFAULT_MAX_EVICT
}
fn default_govern_limit() -> usize {
    200
}

impl Default for MemoryGovernOptions {
    fn default() -> Self {
        Self {
            apply: false,
            evict_threshold: DEFAULT_EVICT_THRESHOLD,
            decay_days: DEFAULT_DECAY_DAYS,
            max_evict: DEFAULT_MAX_EVICT,
            limit: 200,
            actor: None,
        }
    }
}

/// 单条治理操作条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryGovernEntry {
    pub memory_id: String,
    pub memory_type: String,
    pub action: GovernAction,
    pub score: f32,
    pub tier: QualityTier,
    pub old_weight: f32,
    pub new_weight: f32,
    pub old_status: String,
    pub new_status: String,
    pub reasons: Vec<String>,
    pub summary_preview: String,
}

/// 记忆品质治理报告（预览或真实执行）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryGovernReport {
    pub apply: bool,
    pub total_scanned: usize,
    pub protected_count: usize,
    pub decayed_count: usize,
    pub archived_count: usize,
    pub evicted_count: usize,
    pub evict_threshold: f32,
    pub decay_days: f32,
    pub max_evict: usize,
    pub decayed: Vec<MemoryGovernEntry>,
    pub archived: Vec<MemoryGovernEntry>,
    pub evicted: Vec<MemoryGovernEntry>,
}

/// 执行记忆品质衰减、冷归档与低质淘汰治理（默认 dry-run，不修改存储）
pub fn govern_memories(
    storage: &Storage,
    opts: &MemoryGovernOptions,
) -> Result<MemoryGovernReport> {
    if !opts.evict_threshold.is_finite() {
        bail!("evict_threshold 必须为有限数值");
    }
    if !opts.decay_days.is_finite() {
        bail!("decay_days 必须为有限数值");
    }
    let evict_threshold = opts.evict_threshold.clamp(0.10, 0.70);
    let decay_days = opts.decay_days.clamp(1.0, 365.0);
    let max_evict = opts.max_evict.clamp(1, 200);
    let scan_limit = opts.limit.clamp(10, 1000);

    let active = storage.list_all_active_memories(scan_limit)?;
    let now = Utc::now();
    let today = now.date_naive();

    let mut assessed_pairs: Vec<(MemoryRecord, MemoryQualityAssessment)> = active
        .iter()
        .map(|rec| (rec.clone(), assess_memory_quality(rec, &active, now)))
        .collect();
    // 按品质从低到高优先处理
    assessed_pairs.sort_by(|a, b| {
        a.1.score
            .partial_cmp(&b.1.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.id.cmp(&b.0.id))
    });

    let mut protected_count = 0usize;
    let mut decayed = Vec::new();
    let mut archived = Vec::new();
    let mut evicted = Vec::new();
    let mut evict_budget_used = 0usize;

    for (mut rec, assessed) in assessed_pairs {
        if assessed.protected {
            protected_count += 1;
            continue;
        }
        let is_auto = SalienceScorer::looks_like_auto_sync(&rec.id, &rec.content, &rec.tags);
        let is_auto_noise =
            is_auto && assessed.evidence_count == 0 && assessed.boost_count == 0 && !rec.pinned;

        let wants_evict = (assessed.score < evict_threshold
            && (assessed.penalize_count >= 2 || rec.is_expired() || is_auto_noise))
            || assessed.score < evict_threshold * 0.65;
        let wants_archive = !wants_evict && assessed.score < evict_threshold;

        if wants_evict && evict_budget_used < max_evict {
            evict_budget_used += 1;
            let entry = MemoryGovernEntry {
                memory_id: rec.id.clone(),
                memory_type: rec.memory_type.clone(),
                action: GovernAction::EvictOutdated,
                score: assessed.score,
                tier: assessed.tier,
                old_weight: round3(rec.weight),
                new_weight: round3(rec.weight),
                old_status: rec.status.clone(),
                new_status: "outdated".to_string(),
                reasons: assessed.reasons.clone(),
                summary_preview: assessed.summary_preview.clone(),
            };
            if opts.apply {
                rec.status = "outdated".to_string();
                if !rec.tags.iter().any(|t| t == GOVERN_EVICTED_TAG) {
                    rec.tags.push(GOVERN_EVICTED_TAG.to_string());
                }
                storage.insert_memory(&rec)?;
            }
            evicted.push(entry);
            continue;
        }

        if wants_archive && evict_budget_used < max_evict {
            evict_budget_used += 1;
            let entry = MemoryGovernEntry {
                memory_id: rec.id.clone(),
                memory_type: rec.memory_type.clone(),
                action: GovernAction::ArchiveCold,
                score: assessed.score,
                tier: assessed.tier,
                old_weight: round3(rec.weight),
                new_weight: round3(rec.weight),
                old_status: rec.status.clone(),
                new_status: "archived".to_string(),
                reasons: assessed.reasons.clone(),
                summary_preview: assessed.summary_preview.clone(),
            };
            if opts.apply {
                rec.status = "archived".to_string();
                storage.insert_memory(&rec)?;
            }
            archived.push(entry);
            continue;
        }

        let cooldown_ok = last_decayed_date(&rec.tags)
            .map(|d| today.signed_duration_since(d).num_days() >= DECAY_COOLDOWN_DAYS)
            .unwrap_or(true);
        let cold_enough = assessed.elapsed_days.unwrap_or(0.0) >= decay_days
            || matches!(assessed.tier, QualityTier::Cooling);
        if cooldown_ok && cold_enough && rec.weight > 0.25 {
            let old_w = rec.weight;
            let new_w = (rec.weight * 0.85).max(0.15);
            let mut reasons = assessed.reasons.clone();
            reasons.push("冷置权重自然衰减(x0.85)".to_string());
            let entry = MemoryGovernEntry {
                memory_id: rec.id.clone(),
                memory_type: rec.memory_type.clone(),
                action: GovernAction::DecayWeight,
                score: assessed.score,
                tier: assessed.tier,
                old_weight: round3(old_w),
                new_weight: round3(new_w),
                old_status: rec.status.clone(),
                new_status: rec.status.clone(),
                reasons,
                summary_preview: assessed.summary_preview.clone(),
            };
            if opts.apply {
                rec.weight = new_w;
                set_decayed_date(&mut rec.tags, today);
                storage.insert_memory(&rec)?;
            }
            decayed.push(entry);
        }
    }

    if opts.apply && (!decayed.is_empty() || !archived.is_empty() || !evicted.is_empty()) {
        let actor = opts.actor.as_deref().unwrap_or("operator");
        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::in_agent("memory_governance", actor, "memory_govern")
                .with_target("table", "memories")
                .with_outcome("success")
                .with_delta(serde_json::json!({
                    "decayed_count": decayed.len(),
                    "archived_count": archived.len(),
                    "evicted_count": evicted.len(),
                    "evict_threshold": evict_threshold,
                    "decay_days": decay_days,
                    "max_evict": max_evict,
                })),
        );
    }

    Ok(MemoryGovernReport {
        apply: opts.apply,
        total_scanned: active.len(),
        protected_count,
        decayed_count: decayed.len(),
        archived_count: archived.len(),
        evicted_count: evicted.len(),
        evict_threshold,
        decay_days,
        max_evict,
        decayed,
        archived,
        evicted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryManager;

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
    fn boost_and_soft_downweight_update_tags_and_keep_recallable() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let rec = make_mem(
            "mem-q1",
            "experience",
            "PostgreSQL slow query tuning with composite index scan",
            0.6,
        );
        storage.insert_memory(&rec)?;

        let boosted = boost_memory(
            &storage,
            &MemoryBoostRequest {
                memory_id: "mem-q1".to_string(),
                delta: Some(0.2),
                reason: Some("实战验证有效".to_string()),
                pin: Some(false),
                trust_level: Some("high".to_string()),
                actor: Some("unit-test".to_string()),
            },
        )?;
        assert!(boosted.new_weight > boosted.old_weight);
        assert_eq!(boosted.boost_count, 1);
        assert_eq!(boosted.trust_level, "high");

        let down = downweight_memory(
            &storage,
            &MemoryDownweightRequest {
                memory_id: "mem-q1".to_string(),
                factor: Some(0.5),
                delta: None,
                reason: Some("场景适用性变窄".to_string()),
                actor: Some("unit-test".to_string()),
            },
        )?;
        assert!(down.new_weight < down.old_weight);
        assert_eq!(down.penalize_count, 1);
        assert_eq!(down.status, "active");

        let saved = storage.get_memory_by_id("mem-q1")?.expect("exists");
        assert!(!saved.is_demoted());
        assert!(saved.is_recallable());
        Ok(())
    }

    #[test]
    fn govern_dry_run_is_readonly_and_apply_evicts_and_restores() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let old_ts = (Utc::now() - chrono::Duration::days(90)).to_rfc3339();

        let mut cold_noise = make_mem("auto_sync:old-noise", "note", "routine check", 0.25);
        cold_noise.tags = vec!["auto_sync".to_string()];
        cold_noise.trust_level = "low".to_string();
        cold_noise.last_verified_at = Some(old_ts.clone());
        storage.insert_memory(&cold_noise)?;

        let mut cold_good = make_mem(
            "mem-cold-good",
            "fact",
            "生产集群数据库端口 port=5432 备份保留 30 天",
            0.65,
        );
        cold_good.last_verified_at = Some(old_ts);
        storage.insert_memory(&cold_good)?;

        let dry = govern_memories(&storage, &MemoryGovernOptions::default())?;
        assert!(!dry.apply);
        assert!(dry.evicted_count >= 1);
        assert_eq!(
            storage
                .get_memory_by_id("auto_sync:old-noise")?
                .expect("exists")
                .status,
            "active"
        );

        let applied = govern_memories(
            &storage,
            &MemoryGovernOptions {
                apply: true,
                evict_threshold: 0.40,
                decay_days: 30.0,
                max_evict: 10,
                limit: 100,
                actor: Some("test-gov".to_string()),
            },
        )?;
        assert!(applied.apply);
        assert_eq!(
            storage
                .get_memory_by_id("auto_sync:old-noise")?
                .expect("exists")
                .status,
            "outdated"
        );
        let decayed_good = storage
            .get_memory_by_id("mem-cold-good")?
            .expect("exists");
        assert!(decayed_good.weight < 0.65);
        assert!(last_decayed_date(&decayed_good.tags).is_some());

        crate::memory::MemoryDemoteEngine::restore_memory(
            &storage,
            "auto_sync:old-noise",
            Some("medium"),
            "test-restore",
        )?;
        assert_eq!(
            storage
                .get_memory_by_id("auto_sync:old-noise")?
                .expect("exists")
                .status,
            "active"
        );
        Ok(())
    }

    #[test]
    fn memory_add_strips_reserved_governance_tags() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let mm = MemoryManager::new(storage.clone());
        let id = mm.add(
            "fact",
            "测试伪造治理标签拦截 port=8080",
            None,
            Some("test"),
            vec![
                "boost:99".to_string(),
                "penalize:5".to_string(),
                "lineage_sources:999".to_string(),
                "govern_evicted".to_string(),
                "normal_tag".to_string(),
            ],
        )?;
        let saved = storage.get_memory_by_id(&id)?.expect("exists");
        assert_eq!(get_boost_count(&saved.tags), 0);
        assert_eq!(get_penalize_count(&saved.tags), 0);
        assert_eq!(
            crate::memory::lineage::extract_lineage_source_count(&saved.tags),
            None
        );
        assert!(!saved.tags.iter().any(|t| t == GOVERN_EVICTED_TAG));
        assert!(saved.tags.iter().any(|t| t == "normal_tag"));
        assert!(saved.summary.as_deref().is_some_and(|s| !s.is_empty()));
        Ok(())
    }

    #[test]
    fn rejects_non_finite_delta_factor_and_govern_thresholds() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let mm = MemoryManager::new(storage.clone());
        let id = mm.add("fact", "finite check", None, Some("test"), vec![])?;
        assert!(boost_memory(&storage, &MemoryBoostRequest {
            memory_id: id.clone(),
            delta: Some(f32::NAN),
            pin: None,
            trust_level: None,
            reason: None,
            actor: None,
        }).is_err());
        assert!(downweight_memory(&storage, &MemoryDownweightRequest {
            memory_id: id.clone(),
            factor: Some(f32::INFINITY),
            delta: None,
            reason: None,
            actor: None,
        }).is_err());
        assert!(govern_memories(&storage, &MemoryGovernOptions {
            evict_threshold: f32::NAN,
            ..Default::default()
        }).is_err());
        assert!(govern_memories(&storage, &MemoryGovernOptions {
            decay_days: f32::NEG_INFINITY,
            ..Default::default()
        }).is_err());
        Ok(())
    }

    #[test]
    fn test_boost_memory_succeeds_on_conflicted_active_memory() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let mm = MemoryManager::new(storage.clone());
        let id_a = mm.add(
            "fact",
            "定时报表任务默认使用 SQLite 作为本地存储后端。",
            None,
            Some("test"),
            vec![],
        )?;
        let res_b = mm.add_with_options(
            "fact",
            "定时报表任务禁止使用 SQLite 作为本地存储后端，必须使用 DuckDB。",
            None,
            Some("test"),
            vec![],
            crate::memory::MemoryAddOptions::default(),
        )?;
        assert!(
            res_b.contradiction_ids.contains(&id_a),
            "expected contradiction with {id_a}, got {:?}",
            res_b.contradiction_ids
        );
        let before = storage.get_memory_by_id(&res_b.id)?.expect("mem b exists");
        assert_eq!(before.status, "active");
        let boosted = boost_memory(
            &storage,
            &MemoryBoostRequest {
                memory_id: res_b.id.clone(),
                delta: Some(0.4),
                pin: None,
                trust_level: None,
                reason: Some("authority override".to_string()),
                actor: Some("test".to_string()),
            },
        )?;
        assert!(boosted.new_weight > before.weight);
        assert!(boosted.new_confidence >= before.confidence);
        Ok(())
    }
}
