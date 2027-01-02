//! Agent 本体第七涌现中枢：意识觉醒与自动逆熵（RFC 42 · DMN 自由能点火底座）
//!
//! 神经科学与第一性原理锚点：
//! - Default Mode Network (Raichle et al., 2001, PNAS, doi:10.1073/pnas.98.2.676)
//! - Brain's Dark Energy (Raichle, 2006, Science, doi:10.1126/science.1134405):
//!   人脑仅占体重 2% 却消耗 20% 静息能量，外源任务增量不到 5%，95% 为内源维持与预测误差校准。
//! - Free-Energy Principle (Friston, 2010, Nat Rev Neurosci, doi:10.1038/nrn2787):
//!   所谓的“脑内喃喃自语”并非无休止 Cron 轮询，而是预测误差（失调张力）超过阈值时触发的全局工作空间点火。
//!
//! 工程约束：
//! - 零新 SQLite 表：全部脉冲/结晶/反刍隔离/晨间顿悟复用 `kernel_event_log(stream="body_consciousness")`；
//! - 零新 SPI 方法、零内置 LLM SDK、零生产 `unwrap/expect`；
//! - 零额外后台 Token（默认 `morning_epiphany` 模式仅在 `F(t) >= θ` 时于下一次 `body_brief` 夹带 `<= 280 B` 脉冲）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::body::vitals::HomeostasisVitalsEngine;
use crate::config::ConsciousnessConfig;
use crate::feedback::anti_entropy::AntiEntropyEngine;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::redactor::{PromptInjectionScanner, SecretRedactor};
use crate::storage::Storage;

pub const CONSCIOUSNESS_STREAM: &str = "body_consciousness";
pub const CONSCIOUSNESS_SOURCE: &str = "agent-body:consciousness";
pub const TELEMETRY_KIND_CONSCIOUSNESS: &str = "consciousness_negentropy";
pub const MAX_EPIPHANY_BRIEF_BYTES: usize = 280;
pub(crate) const MAX_STREAM_SCAN: usize = 500;
pub(crate) const RECENT_COOLDOWN_CHECK: usize = 200;

static CONSCIOUSNESS_IGNITIONS_TOTAL: AtomicU64 = AtomicU64::new(0);
static CONSCIOUSNESS_CRYSTALS_SETTLED_TOTAL: AtomicU64 = AtomicU64::new(0);
static CONSCIOUSNESS_RUMINATION_BLOCKED_TOTAL: AtomicU64 = AtomicU64::new(0);
static CONSCIOUSNESS_TOKENS_SPENT_TOTAL: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn record_ignition_metric() { CONSCIOUSNESS_IGNITIONS_TOTAL.fetch_add(1, Ordering::Relaxed); }
#[inline]
pub fn record_crystal_settled_metric() { CONSCIOUSNESS_CRYSTALS_SETTLED_TOTAL.fetch_add(1, Ordering::Relaxed); }
#[inline]
pub fn record_rumination_blocked_metric() { CONSCIOUSNESS_RUMINATION_BLOCKED_TOTAL.fetch_add(1, Ordering::Relaxed); }
#[inline]
pub fn record_tokens_spent_metric(tokens: u64) {
    if tokens > 0 { CONSCIOUSNESS_TOKENS_SPENT_TOTAL.fetch_add(tokens, Ordering::Relaxed); }
}

/// Prometheus 导出用的意识觉醒原子计数器快照。
pub fn consciousness_metrics_snapshot() -> (u64, u64, u64, u64) {
    (
        CONSCIOUSNESS_IGNITIONS_TOTAL.load(Ordering::Relaxed),
        CONSCIOUSNESS_CRYSTALS_SETTLED_TOTAL.load(Ordering::Relaxed),
        CONSCIOUSNESS_RUMINATION_BLOCKED_TOTAL.load(Ordering::Relaxed),
        CONSCIOUSNESS_TOKENS_SPENT_TOTAL.load(Ordering::Relaxed),
    )
}

/// 意识觉醒四级运行模式（控制 Token 热力学预算）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsciousnessMode {
    SomaticOnly,
    MorningEpiphany,
    LocalSubconscious,
    ActiveMonologue,
}

impl ConsciousnessMode {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "somatic_only" | "somatic" => Self::SomaticOnly,
            "local_subconscious" | "local" => Self::LocalSubconscious,
            "active_monologue" | "active" => Self::ActiveMonologue,
            _ => Self::MorningEpiphany,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SomaticOnly => "somatic_only",
            Self::MorningEpiphany => "morning_epiphany",
            Self::LocalSubconscious => "local_subconscious",
            Self::ActiveMonologue => "active_monologue",
        }
    }
}

/// 三大内源灵感流张力拆解（0..=100）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InspirationBreakdown {
    /// 记忆与现实失调张力（记忆冲突、漂移、6 维抗熵增缺陷、五维稳态下跌）
    pub dissonance_tension: f64,
    /// 复盘与硬摩擦张力（`de_self_retro` 未闭环、`fde_gap_signal`、高频硬摩擦）
    pub retro_friction_tension: f64,
    /// 跨领域灵性涌现（高显著性未连通域交汇；无真火花时诚实保持 0.0）
    pub serendipity_tension: f64,
    /// 处于冷却隔离期内的反刍指纹惩罚阻尼
    pub rumination_penalty: f64,
    /// 触发失调的记忆冲突条数
    pub open_memory_conflicts: usize,
    /// 6 维抗熵增缺陷总数
    pub anti_entropy_defects: usize,
    /// 未闭环复盘/硬摩擦信号数
    pub friction_signals: usize,
    /// 发现的高显著性跨域潜在连接数
    pub serendipity_pairs: usize,
    /// 处于 72h 冷却期内的指纹数
    pub active_cooldown_fingerprints: usize,
    /// 近 72h 未回应的已证伪前向假设（认识论惊奇）
    #[serde(default)]
    pub falsified_hypotheses: usize,
}

/// 零 Token 自由能快照 $F(t) \in [0, 100]$。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreeEnergySnapshot {
    pub free_energy_score: f64,
    pub ignition_threshold: f64,
    #[serde(default)]
    pub base_ignition_threshold: f64,
    #[serde(default)]
    pub allostasis_offset: f64,
    #[serde(default)]
    pub allostasis_reason: String,
    pub ignited: bool,
    pub phase: String,
    #[serde(default)]
    pub network_state: String,
    #[serde(default)]
    pub dominant_channel: String,
    pub recommended_tier: u8,
    pub breakdown: InspirationBreakdown,
    pub evidence_refs: Vec<String>,
    pub summary: String,
    pub evaluated_at: String,
}

/// 全局工作空间点火脉冲（脱敏、可证伪、指纹去重）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwakeningImpulse {
    pub impulse_id: String,
    pub impulse_fp: String,
    pub mode: String,
    #[serde(default)]
    pub dominant_channel: String,
    pub free_energy_before: f64,
    pub ignition_threshold: f64,
    pub focus_question: String,
    pub evidence_refs: Vec<String>,
    pub corollary_prediction: String,
    /// `morning_epiphany` 专用紧凑单行（严格 `<= 280` UTF-8 字节）
    pub epiphany_brief_line: String,
    pub tier0_repairs_applied: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cow_branch_id: Option<String>,
    pub status: String,
    pub created_at: String,
}

/// `pulse_consciousness` 返回结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PulseOutcome {
    pub dry_run: bool,
    pub mode: String,
    pub outcome: String,
    pub before: FreeEnergySnapshot,
    pub after: FreeEnergySnapshot,
    pub delta_f: f64,
    pub tier0_repairs_applied: usize,
    #[serde(default)]
    pub auto_settled_impulses: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_settled_ids: Vec<String>,
    #[serde(default)]
    pub hypotheses_confirmed: usize,
    #[serde(default)]
    pub hypotheses_falsified: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cow_branch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse: Option<AwakeningImpulse>,
    pub cooldown_suppressed: bool,
    pub message: String,
}

/// 意识流时间线单条记录（脱敏展示给 CLI / MCP / WebUI）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsciousnessStreamEvent {
    pub event_id: String,
    pub event_type: String,
    pub occurred_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse_fp: Option<String>,
    pub status: String,
    pub summary: String,
    #[serde(default)]
    pub free_energy_score: f64,
    #[serde(default)]
    pub delta_f: f64,
    #[serde(default)]
    pub tokens_spent: u64,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
}

/// Token 热力学账本。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenThermodynamicsLedger {
    pub tokens_used_24h: u64,
    pub daily_token_budget: u64,
    pub budget_remaining_24h: u64,
    pub ignitions_total: usize,
    pub settled_crystals_total: usize,
    #[serde(default)]
    pub auto_settled_crystals_total: usize,
    #[serde(default)]
    pub delivered_epiphanies_total: usize,
    #[serde(default)]
    pub open_impulses_count: usize,
    pub tier0_resolved_total: usize,
    pub rumination_quarantined_total: usize,
    pub cumulative_negentropy_delta: f64,
    #[serde(default)]
    pub tier0_negentropy_delta: f64,
    #[serde(default)]
    pub crystal_negentropy_delta: f64,
    pub negentropy_yield_per_1k_tok: f64,
    #[serde(default)]
    pub allostasis_offset: f64,
    #[serde(default)]
    pub hypotheses_pending: usize,
    #[serde(default)]
    pub hypotheses_confirmed: usize,
    #[serde(default)]
    pub hypotheses_falsified: usize,
    #[serde(default)]
    pub prediction_accuracy_pct: f64,
    pub auto_downgraded_to_morning_epiphany: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downgrade_reason: Option<String>,
}

/// 意识觉醒中枢全景状态报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsciousnessStatusReport {
    pub enabled: bool,
    pub configured_mode: String,
    pub effective_mode: String,
    pub active_driver: String,
    pub ignition_threshold: f64,
    #[serde(default)]
    pub effective_ignition_threshold: f64,
    #[serde(default)]
    pub allostasis_offset: f64,
    #[serde(default)]
    pub allostasis_reason: String,
    #[serde(default)]
    pub auto_dispatch_in_daemon: bool,
    #[serde(default)]
    pub network_state: String,
    #[serde(default)]
    pub dominant_channel: String,
    pub rumination_cooldown_hours: u64,
    pub require_sha256_pin: bool,
    pub free_energy: FreeEnergySnapshot,
    pub thermodynamics: TokenThermodynamicsLedger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_epiphany: Option<AwakeningImpulse>,
    #[serde(default)]
    pub introspection_thread: crate::body::consciousness_hypothesis::IntrospectionThreadSummary,
    #[serde(default)]
    pub hypotheses: Vec<crate::body::consciousness_hypothesis::ConsciousnessHypothesis>,
    #[serde(default)]
    pub context_preview: Vec<crate::body::consciousness_context::SomaticContextCard>,
    #[serde(default)]
    pub f_trajectory: Vec<crate::body::consciousness_context::FreeEnergyPoint>,
    pub recent_stream: Vec<ConsciousnessStreamEvent>,
    pub drivers: Vec<crate::body::awaken_driver::AwakenDriverDescriptor>,
}

pub(crate) fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub(crate) fn sha256_hex_str(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    let digest = h.finalize();
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _err = write!(&mut s, "{:02x}", b);
    }
    s
}

pub(crate) fn compute_impulse_fp(evidence_refs: &[String], breakdown: &InspirationBreakdown) -> String {
    let mut sorted: Vec<&str> = evidence_refs.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut canonical = format!(
        "d={}|r={}|s={}|refs={}",
        breakdown.open_memory_conflicts,
        breakdown.friction_signals,
        breakdown.serendipity_pairs,
        sorted.join(",")
    );
    if breakdown.falsified_hypotheses > 0 {
        canonical.push_str(&format!("|h={}", breakdown.falsified_hypotheses));
    }
    let hex = sha256_hex_str(&canonical);
    let short: String = hex.chars().take(12).collect();
    format!("ab-imp-{short}")
}

pub(crate) fn append_consciousness_event(
    storage: &Storage,
    event_type: &str,
    entity_id: Option<String>,
    payload: serde_json::Value,
) -> Result<String> {
    let payload_str = serde_json::to_string(&payload).context("序列化意识觉醒事件载荷失败")?;
    let event_id = format!("ce-{}", uuid::Uuid::new_v4().simple());
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: event_id.clone(),
        stream: CONSCIOUSNESS_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CONSCIOUSNESS_SOURCE.to_string(),
        entity_id,
        occurred_at: Utc::now().to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex_str(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(CONSCIOUSNESS_STREAM, &rec)
        .context("写入 body_consciousness 事件流失败")?;
    Ok(event_id)
}

pub(crate) fn emit_consciousness_telemetry(
    storage: &Storage,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let safe_detail = truncate_utf8_bytes(&SecretRedactor::redact(detail), 240);
    record_hook_telemetry_with_storage_best_effort(
        storage,
        &HookTelemetryEvent {
            kind: TELEMETRY_KIND_CONSCIOUSNESS.to_string(),
            brain_client: "body_dmn".to_string(),
            tool_name: "consciousness_negentropy".to_string(),
            action_kind: action_kind.to_string(),
            raw_bytes: 0,
            out_bytes: 0,
            saved_bytes: 0,
            est_tokens_saved: 0,
            exit_code: Some(0),
            outcome: outcome.to_string(),
            detail: safe_detail,
        },
    );
}

pub(crate) fn query_consciousness_events(
    storage: &Storage,
    limit: usize,
) -> Vec<KernelEventRecord> {
    let filter = EventQueryFilter {
        stream: Some(CONSCIOUSNESS_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    };
    let mut rows = storage.provider().event_query(&filter).unwrap_or_default();
    rows.reverse();
    rows.truncate(limit.clamp(1, MAX_STREAM_SCAN));
    rows
}

pub(crate) fn parse_rfc3339_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// 读取当前仍在冷却期内的反刍指纹集合 (`impulse_fp -> cooldown_until`)。
pub(crate) fn active_rumination_cooldowns(
    storage: &Storage,
    now: DateTime<Utc>,
) -> BTreeMap<String, DateTime<Utc>> {
    let mut out = BTreeMap::new();
    for ev in query_consciousness_events(storage, RECENT_COOLDOWN_CHECK) {
        if ev.event_type != "consciousness.rumination_quarantined" {
            continue;
        }
        let fp = ev
            .payload
            .get("impulse_fp")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let until_str = ev
            .payload
            .get("cooldown_until")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if fp.is_empty() {
            continue;
        }
        if let Some(until) = parse_rfc3339_utc(until_str) {
            if until > now {
                out.entry(fp.to_string()).or_insert(until);
            }
        }
    }
    out
}

fn count_open_memory_conflicts(storage: &Storage) -> (usize, Vec<String>) {
    let mut refs = Vec::new();
    let mut conflict_count = 0usize;

    // 1. 显式矛盾引用（contradiction_refs）、conflict:* 标签（仅统计 active，排除 archived/retired/outdated/quarantined）
    let memories = storage.list_all_memories(500).unwrap_or_default();
    let mut active_ids: BTreeSet<&str> = BTreeSet::new();
    let mut inactive_ids: BTreeSet<&str> = BTreeSet::new();
    for m in &memories {
        if m.status == "active" {
            active_ids.insert(m.id.as_str());
        } else {
            inactive_ids.insert(m.id.as_str());
        }
    }

    let mut by_key_active: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut contradiction_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for m in &memories {
        if m.status != "active" {
            continue;
        }
        let key_opt = m
            .tags
            .iter()
            .find_map(|t| t.strip_prefix("conflict:").map(str::trim))
            .filter(|s| !s.is_empty());
        if let Some(k) = key_opt {
            by_key_active
                .entry(k.to_string())
                .or_default()
                .push(m.id.clone());
        } else if !m.contradiction_refs.is_empty() {
            for target in &m.contradiction_refs {
                let t = target.trim();
                if t.is_empty() || t == m.id {
                    continue;
                }
                if inactive_ids.contains(t) && !active_ids.contains(t) {
                    continue;
                }
                let pair = if m.id.as_str() <= t {
                    (m.id.clone(), t.to_string())
                } else {
                    (t.to_string(), m.id.clone())
                };
                if contradiction_pairs.insert(pair) {
                    conflict_count += 1;
                    if refs.len() < 8 {
                        let self_ref = format!("mem:{}", m.id);
                        if !refs.contains(&self_ref) {
                            refs.push(self_ref);
                        }
                    }
                    if active_ids.contains(t) && refs.len() < 8 {
                        let target_ref = format!("mem:{t}");
                        if !refs.contains(&target_ref) {
                            refs.push(target_ref);
                        }
                    }
                }
            }
        }
    }
    for (k, ids) in &by_key_active {
        if ids.len() >= 2 {
            conflict_count += 1;
            if refs.len() < 8 {
                refs.push(format!("conflict:{k}"));
            }
            if let Some(first_id) = ids.first() {
                if refs.len() < 8 {
                    let r = format!("mem:{first_id}");
                    if !refs.contains(&r) {
                        refs.push(r);
                    }
                }
            }
        }
    }
    (conflict_count, refs)
}

/// 零 Token 评估当前宿主躯干的自由能 $F(t) \in [0, 100]$（含三网突显分诊与变构稳态阈值标定）。
pub fn evaluate_free_energy(storage: &Storage, cfg: &ConsciousnessConfig) -> FreeEnergySnapshot {
    evaluate_free_energy_with_exclusions(storage, cfg, &BTreeSet::new())
}

/// 同 `evaluate_free_energy`，支持结算验真阶段无副作用地排除待结案的 `retro:`/`gap:`/`hyp:` 锚点以计算诚实 `ΔF`。
pub(crate) fn evaluate_free_energy_with_exclusions(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
    extra_closed_refs: &BTreeSet<String>,
) -> FreeEnergySnapshot {
    let now = Utc::now();
    let mode = ConsciousnessMode::from_str_lossy(&cfg.mode);
    let allostasis = crate::body::consciousness_context::compute_allostasis_calibration(
        storage,
        cfg.ignition_threshold,
    );
    let threshold = allostasis.effective_threshold;

    let (open_conflicts, conflict_refs) = count_open_memory_conflicts(storage);
    let ae_defects = AntiEntropyEngine::audit(storage)
        .map(|r| r.total_defects)
        .unwrap_or(0);
    let vitals_score = HomeostasisVitalsEngine::assess(storage).overall_score;
    let vitals_penalty = (100.0 - vitals_score).clamp(0.0, 40.0);

    let dissonance_tension =
        ((open_conflicts as f64) * 32.0 + (ae_defects as f64) * 8.0 + vitals_penalty * 0.8)
            .clamp(0.0, 100.0);

    let (friction_signals, friction_refs) =
        crate::body::consciousness_context::count_friction_signals_excluding(
            storage,
            extra_closed_refs,
        );
    let (falsified_hypotheses, hyp_refs) =
        crate::body::consciousness_hypothesis::count_unaddressed_falsifications(
            storage,
            extra_closed_refs,
        );
    let retro_friction_tension =
        ((friction_signals as f64) * 28.0 + (falsified_hypotheses as f64) * 18.0)
            .clamp(0.0, 100.0);

    let (serendipity_pairs, serendipity_refs) =
        crate::body::consciousness_hypothesis::detect_serendipity_sparks(storage);
    // 宁缺毋滥：若没有真实跨领域交叉，严格保持 0.0
    let serendipity_tension = if serendipity_pairs == 0 {
        0.0
    } else {
        ((serendipity_pairs as f64) * 25.0).clamp(0.0, 100.0)
    };

    let mut evidence_refs = Vec::new();
    for r in conflict_refs.into_iter().chain(hyp_refs).chain(friction_refs).chain(serendipity_refs) {
        if !evidence_refs.contains(&r) { evidence_refs.push(r); }
    }
    if ae_defects > 0 && evidence_refs.len() < 16 { evidence_refs.push(format!("anti_entropy:defects={ae_defects}")); }

    let cooldowns = active_rumination_cooldowns(storage, now);
    let preview_breakdown = InspirationBreakdown {
        dissonance_tension: round1(dissonance_tension),
        retro_friction_tension: round1(retro_friction_tension),
        serendipity_tension: round1(serendipity_tension),
        rumination_penalty: 0.0,
        open_memory_conflicts: open_conflicts,
        anti_entropy_defects: ae_defects,
        friction_signals,
        serendipity_pairs,
        active_cooldown_fingerprints: cooldowns.len(),
        falsified_hypotheses,
    };
    let preview_fp = compute_impulse_fp(&evidence_refs, &preview_breakdown);
    let rumination_penalty = if cooldowns.contains_key(&preview_fp) {
        35.0
    } else {
        0.0
    };

    let raw_f = 0.48 * dissonance_tension + 0.34 * retro_friction_tension + 0.18 * serendipity_tension - rumination_penalty;
    let free_energy_score = round1(raw_f.clamp(0.0, 100.0));
    let ignited = cfg.enabled && free_energy_score >= threshold && !evidence_refs.is_empty();
    let recommended_tier = if !ignited || (ae_defects > 0 && open_conflicts == 0 && friction_signals == 0) { 0 } else if serendipity_pairs > 0 && open_conflicts == 0 { 1 } else { 2 };
    let phase = if rumination_penalty > 0.0 { "cooldown_quarantine" } else if ignited { "pre_ignition" } else if free_energy_score >= threshold * 0.7 { "tier0_autonomic" } else { "resting_dmn" }.to_string();
    let spark_note = if serendipity_pairs == 0 { "本周无牵强跨领域火花(0.0)" } else { "存在跨域高显著交汇" };
    let final_breakdown = InspirationBreakdown {
        dissonance_tension: round1(dissonance_tension),
        retro_friction_tension: round1(retro_friction_tension),
        serendipity_tension: round1(serendipity_tension),
        rumination_penalty: round1(rumination_penalty),
        open_memory_conflicts: open_conflicts,
        anti_entropy_defects: ae_defects,
        friction_signals,
        serendipity_pairs,
        active_cooldown_fingerprints: cooldowns.len(),
        falsified_hypotheses,
    };
    let salience = crate::body::consciousness_context::classify_triple_network_salience(
        mode,
        ignited,
        free_energy_score,
        threshold,
        &final_breakdown,
    );
    let summary = format!(
        "F(t)={free_energy_score:.1}/100 (θ_eff={threshold:.1}, Δθ={:+.1}) · 三网={}/{} · 失调={:.1}(冲突={open_conflicts}, 熵缺陷={ae_defects}) · 摩擦={:.1}(信号={friction_signals}) · 灵感={:.1}({spark_note})",
        allostasis.offset,
        salience.network_state,
        salience.dominant_channel,
        dissonance_tension,
        retro_friction_tension,
        serendipity_tension
    );

    FreeEnergySnapshot {
        free_energy_score,
        ignition_threshold: round1(threshold),
        base_ignition_threshold: allostasis.base_threshold,
        allostasis_offset: allostasis.offset,
        allostasis_reason: allostasis.reason,
        ignited,
        phase,
        network_state: salience.network_state,
        dominant_channel: salience.dominant_channel,
        recommended_tier,
        breakdown: final_breakdown,
        evidence_refs,
        summary,
        evaluated_at: now.to_rfc3339(),
    }
}

/// 执行一次零 Token 自由能脉冲：先跑 Tier-0 安全自愈与内感受隐式消解，若残余 $F(t) \ge \theta_{\text{eff}}$ 则签发脱敏觉醒脉冲。
pub fn pulse_consciousness(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
    dry_run: bool,
) -> Result<PulseOutcome> {
    let mode = ConsciousnessMode::from_str_lossy(&cfg.mode);
    let before = evaluate_free_energy(storage, cfg);

    if !cfg.enabled {
        return Ok(PulseOutcome {
            dry_run,
            mode: mode.as_str().to_string(),
            outcome: "disabled".to_string(),
            after: before.clone(),
            before,
            delta_f: 0.0,
            tier0_repairs_applied: 0,
            auto_settled_impulses: 0,
            auto_settled_ids: Vec::new(),
            hypotheses_confirmed: 0,
            hypotheses_falsified: 0,
            cow_branch_id: None,
            impulse: None,
            cooldown_suppressed: false,
            message: "意识觉醒中枢已在 [consciousness].enabled=false 中禁用".to_string(),
        });
    }

    let mut tier0_repairs = 0usize;
    let mut cow_branch_id: Option<String> = None;

    // Tier-0: 若存在确定性抗熵增缺陷，AntiEntropyEngine::repair 自动留存 CoW 快照并执行 L1 安全自愈
    if !dry_run && before.breakdown.anti_entropy_defects > 0 {
        if let Ok(rep) = AntiEntropyEngine::repair(storage, false) {
            cow_branch_id = rep.pre_repair_branch_id;
            tier0_repairs = rep.missing_assets_marked + rep.drifted_assets_refreshed
                + rep.missing_segment_assets_refreshed + rep.orphan_segments_deleted
                + rep.dangling_links_deleted + rep.zombie_skills_marked
                + rep.zombie_mcps_marked + rep.zombie_artifacts_marked
                + rep.expired_memories_archived + rep.fts_tables_rebuilt.len();
        }
    }

    let mut after = if tier0_repairs > 0 {
        evaluate_free_energy(storage, cfg)
    } else {
        before.clone()
    };
    let hyp_verify = crate::body::consciousness_hypothesis::verify_open_hypotheses(
        storage,
        after.free_energy_score,
        dry_run,
    );
    if hyp_verify.falsified_count > 0 && !dry_run {
        after = evaluate_free_energy(storage, cfg);
    }
    let auto_settle =
        crate::body::consciousness_context::settle_resolved_open_impulses(storage, &after, dry_run);
    let delta_f = round1(
        (before.free_energy_score - after.free_energy_score)
            .max(auto_settle.total_delta_f)
            .max(0.0),
    );

    // 若残余自由能低于阈值，零 Token 静息返回
    if !after.ignited || mode == ConsciousnessMode::SomaticOnly {
        let outcome = if tier0_repairs > 0 {
            "tier0_resolved"
        } else if auto_settle.settled_count > 0 {
            "interoceptive_settled"
        } else {
            "no_spark_resting"
        };
        if !dry_run {
            let should_log = if tier0_repairs > 0 || auto_settle.settled_count > 0 {
                true
            } else {
                let latest = query_consciousness_events(storage, 1);
                match latest.first() {
                    Some(ev)
                        if ev.event_type == "consciousness.resting_pulse"
                            && ev.payload.get("outcome").and_then(|v| v.as_str())
                                == Some("no_spark_resting") =>
                    {
                        parse_rfc3339_utc(&ev.occurred_at)
                            .map(|ts| Utc::now() - ts >= Duration::hours(6))
                            .unwrap_or(true)
                    }
                    _ => true,
                }
            };
            if should_log {
                if let Err(err) = append_consciousness_event(
                    storage,
                    "consciousness.resting_pulse",
                    None,
                    serde_json::json!({
                        "mode": mode.as_str(),
                        "outcome": outcome,
                        "free_energy_before": before.free_energy_score,
                        "free_energy_after": after.free_energy_score,
                        "delta_f": delta_f,
                        "tier0_repairs_applied": tier0_repairs,
                        "cow_branch_id": cow_branch_id,
                        "evidence_refs": after.evidence_refs,
                        "summary": after.summary,
                    }),
                ) {
                    eprintln!("[Consciousness][WARN] 记录静息脉冲事件失败: {err}");
                }
                emit_consciousness_telemetry(
                    storage,
                    "pulse",
                    if tier0_repairs > 0 { "tier0_resolved" } else { "resting" },
                    &format!("f_before={:.1};f_after={:.1};delta_f={:.1};tier0={tier0_repairs}", before.free_energy_score, after.free_energy_score, delta_f),
                );
            }
        }
        return Ok(PulseOutcome {
            dry_run,
            mode: mode.as_str().to_string(),
            outcome: outcome.to_string(),
            before,
            after,
            delta_f,
            tier0_repairs_applied: tier0_repairs,
            auto_settled_impulses: auto_settle.settled_count,
            auto_settled_ids: auto_settle.settled_ids,
            hypotheses_confirmed: hyp_verify.confirmed_count,
            hypotheses_falsified: hyp_verify.falsified_count,
            cow_branch_id,
            impulse: None,
            cooldown_suppressed: false,
            message: if tier0_repairs > 0 {
                format!("Tier-0 自主逆熵修复 {tier0_repairs} 项缺陷 (ΔF={delta_f:.1})，残余自由能已回落至静息区")
            } else if auto_settle.settled_count > 0 {
                format!(
                    "内感受 0-Token 自动闭环消解 {} 条历史待结案脉冲 (ΔF={delta_f:.1})，宿主回归静息稳态",
                    auto_settle.settled_count
                )
            } else {
                "宿主稳态均衡，无牵强火花，保持 0-Token DMN 静息潜伏".to_string()
            },
        });
    }

    let impulse_fp = compute_impulse_fp(&after.evidence_refs, &after.breakdown);
    let now = Utc::now();
    let cooldowns = active_rumination_cooldowns(storage, now);
    if cooldowns.contains_key(&impulse_fp) {
        if !dry_run {
            record_rumination_blocked_metric();
            emit_consciousness_telemetry(
                storage,
                "pulse",
                "cooldown_suppressed",
                &format!("fp={impulse_fp};f={:.1}", after.free_energy_score),
            );
        }
        return Ok(PulseOutcome {
            dry_run,
            mode: mode.as_str().to_string(),
            outcome: "cooldown_suppressed".to_string(),
            before,
            after,
            delta_f,
            tier0_repairs_applied: tier0_repairs,
            auto_settled_impulses: auto_settle.settled_count,
            auto_settled_ids: auto_settle.settled_ids,
            hypotheses_confirmed: hyp_verify.confirmed_count,
            hypotheses_falsified: hyp_verify.falsified_count,
            cow_branch_id,
            impulse: None,
            cooldown_suppressed: true,
            message: format!("指纹 {impulse_fp} 仍处于反刍冷却隔离期内，已抑制重复点火以防空想烧 Token"),
        });
    }

    if let Some(existing) = latest_staged_impulse(storage) {
        if existing.impulse_fp == impulse_fp {
            return Ok(PulseOutcome {
                dry_run,
                mode: mode.as_str().to_string(),
                outcome: "already_staged".to_string(),
                before,
                after,
                delta_f,
                tier0_repairs_applied: tier0_repairs,
                auto_settled_impulses: auto_settle.settled_count,
                auto_settled_ids: auto_settle.settled_ids,
                hypotheses_confirmed: hyp_verify.confirmed_count,
                hypotheses_falsified: hyp_verify.falsified_count,
                cow_branch_id,
                impulse: None,
                cooldown_suppressed: false,
                message: format!("相同指纹 {impulse_fp} 已有待投递脉冲 ({})，已跳过重复签发", existing.impulse_id),
            });
        }
    }
    let recently_suppressed = query_consciousness_events(storage, RECENT_COOLDOWN_CHECK)
        .into_iter()
        .any(|ev| {
            let fp_match = ev.payload.get("impulse_fp").and_then(|v| v.as_str()) == Some(impulse_fp.as_str());
            if !fp_match {
                return false;
            }
            let age_opt = parse_rfc3339_utc(&ev.occurred_at).map(|ts| now - ts);
            match (ev.event_type.as_str(), age_opt) {
                ("consciousness.brief_delivered", Some(age)) => age < Duration::hours(6),
                ("consciousness.crystal_settled", Some(age)) => age < Duration::hours(24),
                _ => false,
            }
        });
    if recently_suppressed {
        return Ok(PulseOutcome {
            dry_run,
            mode: mode.as_str().to_string(),
            outcome: "recently_delivered_suppressed".to_string(),
            before,
            after,
            delta_f,
            tier0_repairs_applied: tier0_repairs,
            auto_settled_impulses: auto_settle.settled_count,
            auto_settled_ids: auto_settle.settled_ids,
            hypotheses_confirmed: hyp_verify.confirmed_count,
            hypotheses_falsified: hyp_verify.falsified_count,
            cow_branch_id,
            impulse: None,
            cooldown_suppressed: false,
            message: format!("指纹 {impulse_fp} 近期已投递或已结案，去重抑制重复点火"),
        });
    }

    let raw_focus = crate::body::consciousness_context::build_salience_focus_question(&after);
    let safe_focus = SecretRedactor::redact(&raw_focus);
    if PromptInjectionScanner::scan_and_sanitize(&safe_focus).suspected {
        anyhow::bail!("PROMPT_INJECTION_BLOCKED: 生成的觉醒脉冲包含可疑注入载荷，已 Fail-Closed 拦截");
    }

    let impulse_id = format!(
        "imp-{}-{}",
        Utc::now().format("%Y%m%d%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    let epiphany_brief_line = crate::body::consciousness_context::build_epiphany_brief_line(
        after.free_energy_score,
        &impulse_id,
        &impulse_fp,
        &after.dominant_channel,
        after.breakdown.open_memory_conflicts,
        after.breakdown.friction_signals,
        &after.evidence_refs,
    );
    let impulse = AwakeningImpulse {
        impulse_id: impulse_id.clone(),
        impulse_fp: impulse_fp.clone(),
        mode: mode.as_str().to_string(),
        dominant_channel: after.dominant_channel.clone(),
        free_energy_before: after.free_energy_score,
        ignition_threshold: after.ignition_threshold,
        focus_question: safe_focus,
        evidence_refs: after.evidence_refs.clone(),
        corollary_prediction: "结案必须核验 >=1 个真实宿主 evidence_refs 且 ΔF>0.5（或 >=2 真实锚点闭环提案），否则隔离为无实证反刍并冷却 72h".to_string(),
        epiphany_brief_line,
        tier0_repairs_applied: tier0_repairs,
        cow_branch_id: cow_branch_id.clone(),
        status: "staged".to_string(),
        created_at: Utc::now().to_rfc3339(),
    };

    if !dry_run {
        append_consciousness_event(
            storage,
            "consciousness.impulse_staged",
            Some(impulse_id.clone()),
            serde_json::to_value(&impulse)?,
        )?;
        record_ignition_metric();
        emit_consciousness_telemetry(
            storage,
            "impulse_staged",
            "ignited",
            &format!(
                "id={impulse_id};fp={impulse_fp};ch={};f={:.1};refs={}",
                after.dominant_channel,
                after.free_energy_score,
                after.evidence_refs.len()
            ),
        );
    }

    Ok(PulseOutcome {
        dry_run,
        mode: mode.as_str().to_string(),
        outcome: "impulse_staged".to_string(),
        before,
        after,
        delta_f,
        tier0_repairs_applied: tier0_repairs,
        auto_settled_impulses: auto_settle.settled_count,
        auto_settled_ids: auto_settle.settled_ids,
        hypotheses_confirmed: hyp_verify.confirmed_count,
        hypotheses_falsified: hyp_verify.falsified_count,
        cow_branch_id,
        impulse: Some(impulse),
        cooldown_suppressed: false,
        message: format!("三网突显切换点火 ({impulse_id} / {impulse_fp})，已生成 <=280B 晨间顿悟脉冲"),
    })
}

// 账本、意识流、待投递脉冲与全景状态报告已拆至 sibling `consciousness_verify.rs`，此处保持原导出路径兼容。
pub use crate::body::consciousness_verify::{
    compute_thermodynamics_ledger, consciousness_status_report, consume_morning_epiphany_for_brief,
    find_impulse_by_id, latest_staged_impulse, list_consciousness_stream,
};
