//! 产品自我进化可观测性引擎 (`ProductEvolutionEngine`) — v2 终局罗盘
//!
//! 10 项护城河加权断言 (B1..B4 / C1..C4 / A1 / R1) + Layer-0 反指标护栏 +
//! 4 类决策队列 + 纵向演进快照 (`kernel_event_log` stream `"evolution_obs"`)。
//! 0 新增 SQLite 表、0 新增 SPI 方法、0 新增 MCP 工具。

use std::collections::BTreeMap;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use super::feature_scorecard::{
    detect_slow_drift, DriftSnapshotSample, FeatureScorecard, FeatureVerdict, FeatureVerdictCounts,
    SlowDriftAlert,
};
use super::feature_scorecard_rules::evaluate_feature_scorecards;
use super::product_evolution_moats::{
    build_decision_queue, classify_adoption_items, evaluate_endgame_v2, EvolutionDecisionItem,
    GuardrailStatus, PillarScore, PILLAR_BASE_FLOOR, PILLAR_QUADRANT_A, PILLAR_QUADRANT_B,
    PILLAR_QUADRANT_C,
};
use super::product_evolution_ops::{cluster_recovery_failures, collect_signals, compute_adoption};
use crate::benchmark::provenance::sha256_hex;
use crate::body::vitals::HomeostasisVitalsEngine;
use crate::feedback::anti_entropy::AntiEntropyEngine;
use crate::hooks::prescription::{
    injections_path, is_test_binary, load_injections_at, InjectionRecord,
};
use crate::hooks::sovereign_ledger::SovereignLedgerReport;
use crate::hooks::telemetry_sink::{
    summarize_hook_telemetry, HookTelemetrySummary, HOOK_TELEMETRY_STREAM,
};
use crate::storage::models::{
    AuditEventRecord, AuditQueryFilter, BenchmarkRunRecord, BodyCheckpointRecord,
    CoordinationLock, EffectivenessSummary, MemoryRecord,
};
use crate::storage::{window_to_cutoff_iso, Storage, StorageProvider};

pub const EVOLUTION_OBS_STREAM: &str = "evolution_obs";
pub const EVOLUTION_SNAPSHOT_EVENT_TYPE: &str = "evolution.scorecard.snapshot";
pub const EVOLUTION_OBS_SOURCE: &str = "agent-body:evolution";
pub const EVOLUTION_SCORING_MODEL_V1: &str = "v1_claims";
pub const EVOLUTION_SCORING_MODEL_V2: &str = "v2_endgame";

fn default_scoring_model_v2() -> String {
    EVOLUTION_SCORING_MODEL_V2.to_string()
}

fn default_legacy_scoring_model() -> String {
    EVOLUTION_SCORING_MODEL_V1.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
    Pass,
    Partial,
    Miss,
    InsufficientData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimVerdict {
    pub id: String,
    #[serde(default)]
    pub pillar: String,
    pub name: String,
    pub advertised_claim: String,
    pub target_threshold: String,
    pub observed_value: Option<f64>,
    pub observed_summary: String,
    pub sample_size: usize,
    pub status: ClaimStatus,
    pub score_pct: f64,
    pub gap_summary: String,
    pub recommended_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionSignal {
    pub priority: String,
    pub category: String,
    pub signal_id: String,
    pub title: String,
    pub evidence: String,
    pub impact_estimate: String,
    pub suggested_fix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureCluster {
    pub category: String,
    pub action: String,
    pub signature: String,
    pub count: usize,
    pub sample_snippet: String,
    pub suggested_capability: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeatureAdoptionItem {
    pub kind: String,
    pub name: String,
    pub active: bool,
    #[serde(default)]
    pub strategic_quadrant: String,
    #[serde(default)]
    pub recommended_action: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AdoptionBreakdown {
    pub active_cli_commands: Vec<String>,
    pub dark_cli_commands: Vec<String>,
    pub active_mcp_tools: Vec<String>,
    pub dark_mcp_tools: Vec<String>,
    pub top_channels: Vec<(String, usize)>,
    #[serde(default)]
    pub items: Vec<FeatureAdoptionItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClaimCounts {
    pub pass: usize,
    pub partial: usize,
    pub miss: usize,
    pub insufficient_data: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetryCoverage {
    pub audit_events: usize,
    pub effectiveness_entries: usize,
    pub hook_telemetry_events: usize,
    pub prescription_injections: usize,
    pub prescription_unknown_injections: usize,
    pub body_checkpoints: usize,
    pub active_memories: usize,
    pub benchmark_runs: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionSnapshotMeta {
    pub snapshot_id: String,
    pub captured_at: String,
    pub window: String,
    #[serde(default = "default_legacy_scoring_model")]
    pub scoring_model: String,
    #[serde(default)]
    pub pillar_scores: BTreeMap<String, f64>,
    #[serde(default)]
    pub guardrails_tripped: usize,
    pub overall_readiness_score: f64,
    pub overall_verdict: String,
    pub recovery_rate_pct: Option<f64>,
    pub memory_reuse_pct: Option<f64>,
    pub net_tokens_saved: i64,
    pub miss_count: usize,
    pub partial_count: usize,
    pub open_signals: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionTrendDelta {
    pub previous_snapshot_at: String,
    pub readiness_score_delta: f64,
    pub recovery_rate_delta_pct: Option<f64>,
    pub memory_reuse_delta_pct: Option<f64>,
    pub net_tokens_saved_delta: i64,
    #[serde(default)]
    pub model_changed: bool,
    #[serde(default)]
    pub comparison_note: Option<String>,
    pub regressions: Vec<String>,
    pub improvements: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductEvolutionReport {
    pub generated_at: String,
    pub window: String,
    #[serde(default = "default_scoring_model_v2")]
    pub scoring_model: String,
    pub overall_readiness_score: f64,
    pub overall_verdict: String,
    #[serde(default)]
    pub pillar_scores: Vec<PillarScore>,
    #[serde(default)]
    pub guardrails: Vec<GuardrailStatus>,
    #[serde(default)]
    pub guardrails_tripped: usize,
    #[serde(default)]
    pub decision_queue: Vec<EvolutionDecisionItem>,
    pub claim_counts: ClaimCounts,
    pub claims: Vec<ClaimVerdict>,
    pub signals: Vec<EvolutionSignal>,
    pub missing_capability_clusters: Vec<FailureCluster>,
    pub adoption: AdoptionBreakdown,
    pub telemetry_coverage: TelemetryCoverage,
    #[serde(default)]
    pub feature_scorecards: Vec<FeatureScorecard>,
    #[serde(default)]
    pub failure_taxonomy_summary: BTreeMap<String, usize>,
    #[serde(default)]
    pub slow_drift_alerts: Vec<SlowDriftAlert>,
    pub trend: Option<EvolutionTrendDelta>,
    pub recent_snapshots: Vec<EvolutionSnapshotMeta>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvolutionMetricsSummary {
    pub readiness_score: f64,
    pub verdict: String,
    pub pass_claims: usize,
    pub partial_claims: usize,
    pub miss_claims: usize,
    pub insufficient_claims: usize,
    pub recovery_hit_rate: f64,
    pub p0_signals: usize,
    pub p1_signals: usize,
    pub p2_signals: usize,
    pub quadrant_b_score: f64,
    pub quadrant_c_score: f64,
    pub quadrant_a_score: f64,
    pub base_floor_score: f64,
    pub guardrails_tripped: usize,
    #[serde(default)]
    pub feature_verdicts: BTreeMap<String, usize>,
    #[serde(default)]
    pub slow_drift_alerts: usize,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EvolutionSnapshotPayload {
    pub(crate) meta: EvolutionSnapshotMeta,
    #[serde(default)]
    pub(crate) claim_counts: ClaimCounts,
    #[serde(default)]
    pub(crate) p0_signals: usize,
    #[serde(default)]
    pub(crate) p1_signals: usize,
    #[serde(default)]
    pub(crate) p2_signals: usize,
    #[serde(default)]
    pub(crate) feature_verdicts: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) feature_primary_values: BTreeMap<String, f64>,
}

pub(super) struct EvalInputs {
    pub window: String,
    pub audit_events: Vec<AuditEventRecord>,
    pub eff: EffectivenessSummary,
    pub hook_telemetry: HookTelemetrySummary,
    pub hook_telemetry_events: Vec<KernelEventRecord>,
    pub task_claim_events: Vec<KernelEventRecord>,
    pub coordination_events: Vec<KernelEventRecord>,
    pub audit_kernel_events: Vec<KernelEventRecord>,
    pub coordination_locks: Vec<CoordinationLock>,
    pub injections: Vec<InjectionRecord>,
    pub checkpoints: Vec<BodyCheckpointRecord>,
    pub memories: Vec<MemoryRecord>,
    pub benchmark_runs: Vec<BenchmarkRunRecord>,
    pub homeostasis_score: f64,
    pub anti_entropy_score: Option<f64>,
    pub ledger: Option<SovereignLedgerReport>,
}

pub struct ProductEvolutionEngine;

impl ProductEvolutionEngine {
    /// 使用显式可选跨大脑账本评估终局罗盘 v2（测试与自定义编排可传入 `None` 或隔离账本）。
    pub fn evaluate_with_ledger(
        storage: &Storage,
        window: &str,
        history_limit: usize,
        ledger: Option<&SovereignLedgerReport>,
    ) -> ProductEvolutionReport {
        let win = normalize_window(window);
        let since_iso = window_to_cutoff_iso(&win);
        let ht = summarize_hook_telemetry(storage, since_iso.as_deref(), 0);
        let ae = match AntiEntropyEngine::audit(storage) {
            Ok(rep) => Some(rep.health_score),
            Err(err) => {
                eprintln!("[ProductEvolution][WARN] 抗熵增体检失败: {}", err);
                None
            }
        };
        let inputs = collect_inputs_provider(
            storage.provider().as_ref(),
            &win,
            since_iso,
            ht,
            ae,
            ledger.cloned(),
        );
        let (recent, drift) = load_snapshots_and_drift_provider(storage.provider().as_ref(), history_limit.max(1));
        build_report(inputs, recent, drift)
    }

    pub fn evaluate(storage: &Storage, window: &str, history_limit: usize) -> ProductEvolutionReport {
        #[cfg(not(test))]
        let ledger = crate::hooks::sovereign_ledger::SovereignLedgerEngine::build_default_host(
            &crate::hooks::token_audit::TokenAuditOptions {
                latest: 12,
                no_cache: false,
                ..crate::hooks::token_audit::TokenAuditOptions::default()
            },
            &crate::hooks::token_guard::TokenGuardPolicy::default(),
            Some(storage),
        )
        .ok();
        #[cfg(test)]
        let ledger: Option<SovereignLedgerReport> = None;

        Self::evaluate_with_ledger(storage, window, history_limit, ledger.as_ref())
    }

    pub fn evaluate_provider(
        provider: &dyn StorageProvider,
        window: &str,
        history_limit: usize,
    ) -> ProductEvolutionReport {
        let win = normalize_window(window);
        let since_iso = window_to_cutoff_iso(&win);
        let inputs = collect_inputs_provider(
            provider,
            &win,
            since_iso,
            HookTelemetrySummary::default(),
            None,
            None,
        );
        let (recent, drift) = load_snapshots_and_drift_provider(provider, history_limit.max(1));
        build_report(inputs, recent, drift)
    }

    /// 供 Prometheus `/metrics` 与 JSON 遥测使用的轻量摘要（优先复用 24h 内 v2 快照，绝不扫描宿主 transcript）。
    pub fn metrics_summary_provider(provider: &dyn StorageProvider) -> EvolutionMetricsSummary {
        if let Some(p) = latest_snapshot_payload_provider(provider) {
            let fresh_v2 = p.meta.scoring_model == EVOLUTION_SCORING_MODEL_V2
                && DateTime::parse_from_rfc3339(&p.meta.captured_at)
                    .ok()
                    .is_some_and(|dt| {
                        Utc::now().signed_duration_since(dt.with_timezone(&Utc))
                            < Duration::hours(24)
                    });
            if fresh_v2 {
                let mut fv_counts = FeatureVerdictCounts::default().to_btree_map();
                for v in p.feature_verdicts.values() {
                    if let Some(slot) = fv_counts.get_mut(v) {
                        *slot += 1;
                    }
                }
                return EvolutionMetricsSummary {
                    readiness_score: p.meta.overall_readiness_score,
                    verdict: p.meta.overall_verdict,
                    pass_claims: p.claim_counts.pass,
                    partial_claims: p.claim_counts.partial,
                    miss_claims: p.claim_counts.miss,
                    insufficient_claims: p.claim_counts.insufficient_data,
                    recovery_hit_rate: p.meta.recovery_rate_pct.unwrap_or(0.0) / 100.0,
                    p0_signals: p.p0_signals,
                    p1_signals: p.p1_signals,
                    p2_signals: p.p2_signals,
                    quadrant_b_score: *p.meta.pillar_scores.get(PILLAR_QUADRANT_B).unwrap_or(&0.0),
                    quadrant_c_score: *p.meta.pillar_scores.get(PILLAR_QUADRANT_C).unwrap_or(&0.0),
                    quadrant_a_score: *p.meta.pillar_scores.get(PILLAR_QUADRANT_A).unwrap_or(&0.0),
                    base_floor_score: *p.meta.pillar_scores.get(PILLAR_BASE_FLOOR).unwrap_or(&0.0),
                    guardrails_tripped: p.meta.guardrails_tripped,
                    feature_verdicts: fv_counts,
                    slow_drift_alerts: 0,
                    source: "snapshot".to_string(),
                };
            }
        }
        let report = Self::evaluate_provider(provider, "7d", 1);
        let (p0_signals, p1_signals, p2_signals) = count_signal_priorities(&report.signals);
        let recovery_hit_rate = recovery_rate_observed(&report).unwrap_or(0.0) / 100.0;
        let pillar_map = pillar_score_map(&report);
        let feature_verdicts = FeatureVerdictCounts::from_scorecards(&report.feature_scorecards).to_btree_map();
        EvolutionMetricsSummary {
            readiness_score: report.overall_readiness_score,
            verdict: report.overall_verdict,
            pass_claims: report.claim_counts.pass,
            partial_claims: report.claim_counts.partial,
            miss_claims: report.claim_counts.miss,
            insufficient_claims: report.claim_counts.insufficient_data,
            recovery_hit_rate,
            p0_signals,
            p1_signals,
            p2_signals,
            quadrant_b_score: *pillar_map.get(PILLAR_QUADRANT_B).unwrap_or(&0.0),
            quadrant_c_score: *pillar_map.get(PILLAR_QUADRANT_C).unwrap_or(&0.0),
            quadrant_a_score: *pillar_map.get(PILLAR_QUADRANT_A).unwrap_or(&0.0),
            base_floor_score: *pillar_map.get(PILLAR_BASE_FLOOR).unwrap_or(&0.0),
            guardrails_tripped: report.guardrails_tripped,
            feature_verdicts,
            slow_drift_alerts: report.slow_drift_alerts.len(),
            source: "live_fast".to_string(),
        }
    }

    pub fn save_snapshot(storage: &Storage, report: &ProductEvolutionReport) -> Result<String> {
        let snapshot_id = format!("evo-snap-{}", uuid::Uuid::new_v4().simple());
        let (p0_signals, p1_signals, p2_signals) = count_signal_priorities(&report.signals);
        let meta = EvolutionSnapshotMeta {
            snapshot_id: snapshot_id.clone(),
            captured_at: report.generated_at.clone(),
            window: report.window.clone(),
            scoring_model: report.scoring_model.clone(),
            pillar_scores: pillar_score_map(report),
            guardrails_tripped: report.guardrails_tripped,
            overall_readiness_score: report.overall_readiness_score,
            overall_verdict: report.overall_verdict.clone(),
            recovery_rate_pct: recovery_rate_observed(report),
            memory_reuse_pct: memory_reuse_observed(report),
            net_tokens_saved: extract_net_tokens_saved(report),
            miss_count: report.claim_counts.miss,
            partial_count: report.claim_counts.partial,
            open_signals: report.signals.len(),
        };
        let feature_verdicts: BTreeMap<String, String> = report
            .feature_scorecards
            .iter()
            .map(|c| (c.id.clone(), c.verdict.as_str().to_string()))
            .collect();
        let feature_primary_values: BTreeMap<String, f64> = report
            .feature_scorecards
            .iter()
            .filter_map(|c| c.primary_value.map(|v| (c.id.clone(), v)))
            .collect();
        let payload = serde_json::to_value(&EvolutionSnapshotPayload {
            meta,
            claim_counts: report.claim_counts.clone(),
            p0_signals,
            p1_signals,
            p2_signals,
            feature_verdicts,
            feature_primary_values,
        })
        .context("序列化进化快照失败")?;
        let payload_str = serde_json::to_string(&payload).context("编码进化快照载荷失败")?;
        let record = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: snapshot_id.clone(),
            stream: EVOLUTION_OBS_STREAM.to_string(),
            event_type: EVOLUTION_SNAPSHOT_EVENT_TYPE.to_string(),
            source_ext: EVOLUTION_OBS_SOURCE.to_string(),
            entity_id: Some(report.window.clone()),
            occurred_at: report.generated_at.clone(),
            payload,
            evidence_sha256: sha256_hex(&payload_str),
            action: None,
        };
        storage.provider().event_append(EVOLUTION_OBS_STREAM, &record)?;
        Ok(snapshot_id)
    }

    pub fn save_snapshot_if_stale(storage: &Storage, min_interval_secs: i64) -> Result<Option<String>> {
        if let Some(latest) = Self::list_snapshots(storage, 1).into_iter().next() {
            if let Ok(prev_dt) = DateTime::parse_from_rfc3339(&latest.captured_at) {
                if Utc::now().signed_duration_since(prev_dt.with_timezone(&Utc)).num_seconds()
                    < min_interval_secs
                {
                    return Ok(None);
                }
            }
        }
        Self::save_snapshot(storage, &Self::evaluate(storage, "7d", 5)).map(Some)
    }

    pub fn list_snapshots(storage: &Storage, limit: usize) -> Vec<EvolutionSnapshotMeta> {
        list_snapshots_provider(storage.provider().as_ref(), limit)
    }

    pub fn compute_trend_delta(
        current: &ProductEvolutionReport,
        prev: &EvolutionSnapshotMeta,
    ) -> EvolutionTrendDelta {
        let model_changed = current.scoring_model != prev.scoring_model;
        let comparison_note = model_changed.then(|| {
            format!(
                "评分模型已从 {} 升级至 {}（护城河加权+反指标护栏），分数不可直接按同口径作回归判定",
                prev.scoring_model, current.scoring_model
            )
        });
        let readiness_score_delta = round2(current.overall_readiness_score - prev.overall_readiness_score);
        let recovery_rate_delta_pct = opt_delta(recovery_rate_observed(current), prev.recovery_rate_pct);
        let memory_reuse_delta_pct = opt_delta(memory_reuse_observed(current), prev.memory_reuse_pct);
        let net_tokens_saved_delta = extract_net_tokens_saved(current) - prev.net_tokens_saved;
        let (mut regressions, mut improvements) = (Vec::new(), Vec::new());

        if !model_changed {
            if readiness_score_delta <= -5.0 {
                regressions.push(format!("综合就绪分回退 {:+.1}", readiness_score_delta));
            } else if readiness_score_delta >= 5.0 {
                improvements.push(format!("综合就绪分提升 {:+.1}", readiness_score_delta));
            }
        }
        if let Some(d) = recovery_rate_delta_pct {
            if d <= -5.0 {
                regressions.push(format!("AOPCC 恢复率下降 {:+.1}%", d));
            } else if d >= 5.0 {
                improvements.push(format!("AOPCC 恢复率提升 {:+.1}%", d));
            }
        }
        if let Some(d) = memory_reuse_delta_pct {
            if d <= -5.0 {
                regressions.push(format!("记忆复用率下降 {:+.1}%", d));
            } else if d >= 5.0 {
                improvements.push(format!("记忆复用率提升 {:+.1}%", d));
            }
        }
        if !model_changed {
            if current.claim_counts.miss > prev.miss_count {
                regressions.push(format!("未达标断言增加 {} -> {}", prev.miss_count, current.claim_counts.miss));
            } else if current.claim_counts.miss < prev.miss_count {
                improvements.push(format!("未达标断言减少 {} -> {}", prev.miss_count, current.claim_counts.miss));
            }
        }
        if net_tokens_saved_delta < 0 {
            regressions.push(format!("净节省 Token 减少 {}", net_tokens_saved_delta));
        } else if net_tokens_saved_delta > 0 {
            improvements.push(format!("净节省 Token 增加 +{}", net_tokens_saved_delta));
        }

        EvolutionTrendDelta {
            previous_snapshot_at: prev.captured_at.clone(),
            readiness_score_delta,
            recovery_rate_delta_pct,
            memory_reuse_delta_pct,
            net_tokens_saved_delta,
            model_changed,
            comparison_note,
            regressions,
            improvements,
        }
    }
}

fn normalize_window(w: &str) -> String {
    let trimmed = w.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "24h" | "1d" => return "24h".to_string(),
        "7d" => return "7d".to_string(),
        "14d" => return "14d".to_string(),
        "30d" => return "30d".to_string(),
        "all" => return "all".to_string(),
        _ => {}
    }
    if trimmed.len() >= 2 {
        let (num_str, unit) = trimmed.split_at(trimmed.len() - 1);
        if let Ok(n) = num_str.parse::<u32>() {
            let valid = match unit {
                "h" => (1..=8760).contains(&n),
                "d" => (1..=365).contains(&n),
                _ => false,
            };
            if valid {
                return format!("{n}{unit}");
            }
        }
    }
    "7d".to_string()
}

pub(super) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn opt_delta(cur: Option<f64>, prev: Option<f64>) -> Option<f64> {
    cur.zip(prev).map(|(c, p)| round2(c - p))
}

fn claim_observed(r: &ProductEvolutionReport, id: &str) -> Option<f64> {
    r.claims.iter().find(|c| c.id == id).and_then(|c| c.observed_value)
}

fn recovery_rate_observed(r: &ProductEvolutionReport) -> Option<f64> {
    claim_observed(r, "C4_AOPCC_TRUE_RECOVERY").or_else(|| claim_observed(r, "C2_AOPCC_RECOVERY_RATE"))
}

fn memory_reuse_observed(r: &ProductEvolutionReport) -> Option<f64> {
    claim_observed(r, "B3_MEMORY_AND_LIVE_FALSIFICATION")
        .or_else(|| claim_observed(r, "C4_MEMORY_REUSE_AND_HEALTH"))
}

fn extract_net_tokens_saved(r: &ProductEvolutionReport) -> i64 {
    claim_observed(r, "A1_TRANSITIONAL_TOKEN_ROI")
        .or_else(|| claim_observed(r, "C1_TOKEN_NET_ROI"))
        .map(|v| v.round() as i64)
        .unwrap_or(0)
}

fn pillar_score_map(r: &ProductEvolutionReport) -> BTreeMap<String, f64> {
    r.pillar_scores.iter().map(|p| (p.pillar_id.clone(), p.score)).collect()
}

fn count_signal_priorities(signals: &[EvolutionSignal]) -> (usize, usize, usize) {
    signals.iter().fold((0, 0, 0), |(p0, p1, p2), s| match s.priority.as_str() {
        "P0" => (p0 + 1, p1, p2),
        "P1" => (p0, p1 + 1, p2),
        _ => (p0, p1, p2 + 1),
    })
}

const MAX_STREAM_WINDOW_EVENTS: usize = 10_000;

fn query_stream_window(
    provider: &dyn StorageProvider,
    stream: &str,
    since_iso: Option<&str>,
) -> Vec<KernelEventRecord> {
    let filter = EventQueryFilter {
        stream: Some(stream.to_string()),
        since_iso: since_iso.map(str::to_string),
        limit: 0,
        ..Default::default()
    };
    let mut events = provider.event_query(&filter).unwrap_or_default();
    if events.len() > MAX_STREAM_WINDOW_EVENTS {
        events = events.split_off(events.len() - MAX_STREAM_WINDOW_EVENTS);
    }
    events
}

fn collect_inputs_provider(
    provider: &dyn StorageProvider,
    window: &str,
    since_iso: Option<String>,
    hook_telemetry: HookTelemetrySummary,
    anti_entropy_score: Option<f64>,
    ledger: Option<SovereignLedgerReport>,
) -> EvalInputs {
    let audit_events = provider
        .query_audit_events(&AuditQueryFilter {
            window: (window != "all").then(|| window.to_string()),
            limit: 5_000,
            ..Default::default()
        })
        .unwrap_or_default();
    let eff = provider.query_effectiveness_ledger(window, None, 200).unwrap_or_default();
    let hook_telemetry_events = query_stream_window(provider, HOOK_TELEMETRY_STREAM, since_iso.as_deref());
    let task_claim_events = query_stream_window(
        provider,
        crate::coordination::task_claim::TASK_CLAIM_EVENT_STREAM,
        since_iso.as_deref(),
    );
    let coordination_events = query_stream_window(provider, "coordination", since_iso.as_deref());
    let audit_kernel_events = query_stream_window(provider, "audit", since_iso.as_deref());
    let coordination_locks = provider.list_coordination_locks(None).unwrap_or_default();
    let injections = load_injections_window(since_iso.as_deref());
    let checkpoints = provider
        .list_body_checkpoints(None, 500)
        .unwrap_or_default()
        .into_iter()
        .filter(|cp| since_iso.as_deref().is_none_or(|since| cp.created_at.as_str() >= since))
        .collect();
    let memories = provider.list_all_memories(2_000).unwrap_or_default();
    let benchmark_runs = provider.list_benchmark_runs(30, false).unwrap_or_default();
    let homeostasis_score = HomeostasisVitalsEngine::assess_provider(provider).overall_score;
    EvalInputs {
        window: window.to_string(),
        audit_events,
        eff,
        hook_telemetry,
        hook_telemetry_events,
        task_claim_events,
        coordination_events,
        audit_kernel_events,
        coordination_locks,
        injections,
        checkpoints,
        memories,
        benchmark_runs,
        homeostasis_score,
        anti_entropy_score,
        ledger,
    }
}

fn load_injections_window(since_iso: Option<&str>) -> Vec<InjectionRecord> {
    if is_test_binary() && std::env::var_os("AGENT_BODY_PRESCRIPTION_INJECTIONS").is_none() {
        return Vec::new();
    }
    let records = load_injections_at(&injections_path());
    match since_iso.and_then(|s| DateTime::parse_from_rfc3339(s).ok()) {
        Some(dt) => records.into_iter().filter(|r| r.injected_ts >= dt.timestamp()).collect(),
        None => records,
    }
}

fn snapshot_event_filter() -> EventQueryFilter {
    EventQueryFilter {
        stream: Some(EVOLUTION_OBS_STREAM.to_string()),
        event_type: Some(EVOLUTION_SNAPSHOT_EVENT_TYPE.to_string()),
        limit: 0,
        ..Default::default()
    }
}

fn latest_snapshot_payload_provider(provider: &dyn StorageProvider) -> Option<EvolutionSnapshotPayload> {
    provider
        .event_query(&snapshot_event_filter())
        .ok()?
        .into_iter()
        .rev()
        .find_map(|rec| serde_json::from_value::<EvolutionSnapshotPayload>(rec.payload).ok())
}

fn load_snapshots_and_drift_provider(
    provider: &dyn StorageProvider,
    limit: usize,
) -> (Vec<EvolutionSnapshotMeta>, Vec<DriftSnapshotSample>) {
    let records = match provider.event_query(&snapshot_event_filter()) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[ProductEvolution][WARN] 查询历史快照失败: {}", err);
            return (Vec::new(), Vec::new());
        }
    };
    let mut payloads: Vec<EvolutionSnapshotPayload> = records
        .into_iter()
        .filter_map(|r| serde_json::from_value::<EvolutionSnapshotPayload>(r.payload).ok())
        .collect();
    payloads.sort_by(|a, b| b.meta.captured_at.cmp(&a.meta.captured_at));
    let drift: Vec<DriftSnapshotSample> = payloads
        .iter()
        .filter(|p| p.meta.scoring_model == EVOLUTION_SCORING_MODEL_V2)
        .take(5)
        .map(|p| DriftSnapshotSample {
            captured_at: p.meta.captured_at.clone(),
            scoring_model: p.meta.scoring_model.clone(),
            overall_readiness_score: p.meta.overall_readiness_score,
            feature_primary_values: p.feature_primary_values.clone(),
        })
        .collect();
    let mut metas: Vec<EvolutionSnapshotMeta> = payloads.into_iter().map(|p| p.meta).collect();
    if limit > 0 {
        metas.truncate(limit);
    }
    (metas, drift)
}

fn list_snapshots_provider(provider: &dyn StorageProvider, limit: usize) -> Vec<EvolutionSnapshotMeta> {
    load_snapshots_and_drift_provider(provider, limit).0
}

fn append_feature_decisions(queue: &mut Vec<EvolutionDecisionItem>, cards: &[FeatureScorecard]) {
    for card in cards {
        match card.verdict {
            FeatureVerdict::Harmful => queue.push(EvolutionDecisionItem {
                action: "FIX_DEBT".to_string(),
                priority: "P0".to_string(),
                pillar: PILLAR_BASE_FLOOR.to_string(),
                target_id: format!("feature:{}", card.id),
                title: format!("反指标/负收益特征: {}", card.id),
                rationale: card.rationale.clone(),
                suggested_action: "排查反指标越线或注入成本倒挂，人工确认后降级为 warn/off 或修复规则".to_string(),
            }),
            FeatureVerdict::Vaporware => {
                let is_moat = matches!(
                    card.id.as_str(),
                    "aopcc_recovery" | "handoff_verify" | "session_taint" | "undo_checkpoint" | "task_claim"
                );
                let act = if is_moat { "ACTIVATE" } else { "SUNSET" };
                queue.push(EvolutionDecisionItem {
                    action: act.to_string(),
                    priority: "P2".to_string(),
                    pillar: PILLAR_BASE_FLOOR.to_string(),
                    target_id: format!("feature:{}", card.id),
                    title: format!("高触发低增益特征 ({}): {}", act, card.id),
                    rationale: card.rationale.clone(),
                    suggested_action: if is_moat {
                        "补齐热路径接线与有效反馈闭环后复评".to_string()
                    } else {
                        "评估收敛触发面、重构规则或规划退役".to_string()
                    },
                });
            }
            _ => {}
        }
    }
    let prio_rank = |p: &str| match p { "P0" => 0, "P1" => 1, _ => 2 };
    let act_rank = |a: &str| match a { "FIX_DEBT" => 0, "ACTIVATE" => 1, "INVEST" => 2, _ => 3 };
    queue.sort_by(|a, b| {
        prio_rank(&a.priority)
            .cmp(&prio_rank(&b.priority))
            .then_with(|| act_rank(&a.action).cmp(&act_rank(&b.action)))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
}

fn build_report(
    inputs: EvalInputs,
    recent_snapshots: Vec<EvolutionSnapshotMeta>,
    drift_samples: Vec<DriftSnapshotSample>,
) -> ProductEvolutionReport {
    let unknown_inj = inputs.injections.iter().filter(|r| r.source == "unknown").count();
    let coverage = TelemetryCoverage {
        audit_events: inputs.audit_events.len(),
        effectiveness_entries: inputs.eff.total_events,
        hook_telemetry_events: inputs.hook_telemetry.total_events,
        prescription_injections: inputs.injections.len(),
        prescription_unknown_injections: unknown_inj,
        body_checkpoints: inputs.checkpoints.len(),
        active_memories: inputs.memories.iter().filter(|m| m.status == "active").count(),
        benchmark_runs: inputs.benchmark_runs.len(),
    };
    let eval = evaluate_endgame_v2(&inputs);
    let mut claim_counts = ClaimCounts::default();
    for c in &eval.claims {
        match c.status {
            ClaimStatus::Pass => claim_counts.pass += 1,
            ClaimStatus::Partial => claim_counts.partial += 1,
            ClaimStatus::Miss => claim_counts.miss += 1,
            ClaimStatus::InsufficientData => claim_counts.insufficient_data += 1,
        }
    }
    let missing_capability_clusters = cluster_recovery_failures(&inputs.audit_events);
    let mut adoption = compute_adoption(&inputs.audit_events, &inputs.eff);
    classify_adoption_items(&mut adoption, eval.marginal_savings_pct);
    let mut feature_scorecards = evaluate_feature_scorecards(&inputs);
    let failure_taxonomy_summary =
        crate::hooks::failure_taxonomy::summarize_failure_taxonomy(&inputs.hook_telemetry_events);
    let slow_drift_alerts =
        detect_slow_drift(eval.overall_readiness_score, &mut feature_scorecards, &drift_samples);
    let mut decision_queue = build_decision_queue(
        &eval.claims,
        &eval.guardrails,
        &adoption,
        missing_capability_clusters.len(),
    );
    append_feature_decisions(&mut decision_queue, &feature_scorecards);
    let signals = collect_signals(&eval.claims, &missing_capability_clusters, &inputs, &adoption, unknown_inj);
    let mut report = ProductEvolutionReport {
        generated_at: Utc::now().to_rfc3339(),
        window: inputs.window,
        scoring_model: EVOLUTION_SCORING_MODEL_V2.to_string(),
        overall_readiness_score: eval.overall_readiness_score,
        overall_verdict: eval.overall_verdict,
        pillar_scores: eval.pillar_scores,
        guardrails: eval.guardrails,
        guardrails_tripped: eval.guardrails_tripped,
        decision_queue,
        claim_counts,
        claims: eval.claims,
        signals,
        missing_capability_clusters,
        adoption,
        telemetry_coverage: coverage,
        feature_scorecards,
        failure_taxonomy_summary,
        slow_drift_alerts,
        trend: None,
        recent_snapshots,
    };
    if let Some(prev) = report.recent_snapshots.first().cloned() {
        report.trend = Some(ProductEvolutionEngine::compute_trend_delta(&report, &prev));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditEventInput, AuditLogger};
    use crate::storage::models::EffectivenessLedgerRecord;
    use serde_json::Value;

    fn add_audit_at(
        storage: &Storage,
        category: &str,
        action: &str,
        target: &str,
        outcome: &str,
        delta: Value,
    ) {
        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::out_of_agent("agent_session", "claude", category, action)
                .with_target("tool", target)
                .with_outcome(outcome)
                .with_elapsed_us(1000)
                .with_delta(delta),
        );
    }

    fn add_audit_row(
        storage: &Storage,
        category: &str,
        action: &str,
        target: &str,
        outcome: &str,
        delta: Value,
        ts_offset_secs: i64,
    ) {
        let ts = (Utc::now() + Duration::seconds(ts_offset_secs)).to_rfc3339();
        let rec = AuditEventRecord {
            event_id: format!("ev-{}", uuid::Uuid::new_v4().simple()),
            trace_id: "t-1".to_string(),
            session_id: "s-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: "claude".to_string(),
            source_channel: "hook".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "tool".to_string(),
            target_id: target.to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: delta,
            elapsed_us: 1000,
            evidence_sha256: "0".to_string(),
            created_at: ts,
        };
        storage.provider().insert_audit_event(&rec).expect("insert audit event");
    }

    fn mk_mem(id: &str, access_count: i64, conflict: bool) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(),
            memory_type: "experience".to_string(),
            content: format!("memory {id}"),
            summary: None,
            source_agent: Some("claude".to_string()),
            source_session: None,
            tags: vec![],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "test".to_string(),
            confidence: 0.8,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: if conflict { vec!["mem-other".to_string()] } else { vec![] },
            access_count,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    fn mk_cp(id: &str, from: &str, resumed_by: Option<&str>) -> BodyCheckpointRecord {
        BodyCheckpointRecord {
            checkpoint_id: id.to_string(),
            body_id: "b-1".to_string(),
            from_brain: from.to_string(),
            session_id: format!("s-{id}"),
            goal_summary: "goal".to_string(),
            active_files: vec![],
            active_locks: vec![],
            verified_facts: vec![],
            open_blockers: vec![],
            next_step_hint: "next".to_string(),
            token_budget: 500,
            status: if resumed_by.is_some() { "resumed" } else { "active" }.to_string(),
            evidence_sha256: "0".to_string(),
            created_at: Utc::now().to_rfc3339(),
            resumed_by_brain: resumed_by.map(str::to_string),
            resumed_at: resumed_by.map(|_| Utc::now().to_rfc3339()),
            tx_epoch: 0,
            fast_weight_snapshot_id: None,
            fast_weight_base_model: None,
            workspace_root: None,
        }
    }

    #[test]
    fn test_v2_weighted_scoring_formula_and_10_claims() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        for i in 0..6 {
            storage.provider().insert_effectiveness_event(&EffectivenessLedgerRecord {
                event_id: format!("eff-{i}"), session_id: "s-1".to_string(), source_channel: "mcp".to_string(),
                tool_or_action: "body_brief".to_string(), provenance_rule: "brief_compact".to_string(),
                baseline_tokens: 1000, body_tokens: 200, tokens_saved: 800, baseline_rounds: 3,
                body_rounds: 1, rounds_saved: 2, hazard_intercepted: 0, noise_blocked: 0,
                elapsed_us: 1200, evidence_summary: "ok".to_string(), created_at: Utc::now().to_rfc3339(),
            })?;
            add_audit_at(&storage, "hook_post_recovery", "run_command", "cargo", "recovered", serde_json::json!({}));
            add_audit_at(&storage, "web_api", "GET", "/api/status", "success", serde_json::json!({}));
            storage.insert_memory(&mk_mem(&format!("mem-{i}"), 3, false))?;
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        assert_eq!(report.scoring_model, EVOLUTION_SCORING_MODEL_V2);
        assert_eq!(report.claims.len(), 10);
        assert_eq!(report.pillar_scores.len(), 4);
        let p = |id: &str| report.pillar_scores.iter().find(|x| x.pillar_id == id).expect("pillar").score;
        let expected = round2((0.35 * p(PILLAR_QUADRANT_B) + 0.40 * p(PILLAR_QUADRANT_C) + 0.15 * p(PILLAR_QUADRANT_A) + 0.10 * p(PILLAR_BASE_FLOOR)).clamp(0.0, 100.0));
        assert!((report.overall_readiness_score - expected).abs() < 0.05);
        Ok(())
    }

    #[test]
    fn test_v2_guardrail_trip_caps_verdict_and_queues_p0() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        for i in 0..6 {
            let base = i * 100;
            add_audit_row(&storage, "hook_pre_guard", "run_command", "rm", "blocked", serde_json::json!({}), base);
            add_audit_row(&storage, "hook_post_exec", "run_command", "rm", "success", serde_json::json!({}), base + 15);
            add_audit_row(&storage, "web_api", "GET", "/api/status", "success", serde_json::json!({}), base);
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        assert!(report.guardrails_tripped >= 1);
        assert_eq!(report.overall_verdict, "degraded");
        assert!(report.decision_queue.iter().any(|d| d.priority == "P0" && d.action == "FIX_DEBT" && d.target_id == "G3_FALSE_BLOCK_OVERRIDE"));
        Ok(())
    }

    #[test]
    fn test_v2_c4_depollutes_tdd_and_tracks_next_hop() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        for i in 0..5 {
            let base = i * 200;
            add_audit_row(&storage, "hook_post_recovery", "run_command", "cargo", "recovered", serde_json::json!({}), base);
            add_audit_row(&storage, "hook_post_exec", "run_command", "cargo", "success", serde_json::json!({}), base + 30);
            add_audit_row(&storage, "hook_post_recovery", "run_command", "cargo", "failed",
                serde_json::json!({"error_snippet": "error[E0425]: cannot find value in cargo test"}), base + 60);
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let c4 = report.claims.iter().find(|c| c.id == "C4_AOPCC_TRUE_RECOVERY").expect("c4");
        assert_eq!(c4.status, ClaimStatus::Pass);
        assert_eq!(c4.observed_value, Some(100.0));
        assert!(c4.observed_summary.contains("raw=5/10 (50.0%)"));
        assert!(c4.observed_summary.contains("excl_tdd=5"));
        assert!(c4.observed_summary.contains("next_hop_120s=5/5 (100.0%)"));
        Ok(())
    }

    #[test]
    fn test_v2_b1_separates_same_brain_vs_cross_brain() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        storage.insert_body_checkpoint(&mk_cp("cp-same", "hook:agy:stop", Some("antigravity")))?;
        let report_same = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let b1_same = report_same.claims.iter().find(|c| c.id == "B1_CROSS_BRAIN_SOVEREIGNTY").expect("b1");
        assert_eq!(b1_same.status, ClaimStatus::Partial);
        assert!(b1_same.observed_summary.contains("cross_win=0, same_win=1"));

        storage.insert_body_checkpoint(&mk_cp("cp-x1", "hook:agy:stop", Some("claude-code")))?;
        storage.insert_body_checkpoint(&mk_cp("cp-x2", "claude-code", Some("codex")))?;
        let report_cross = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let b1_cross = report_cross.claims.iter().find(|c| c.id == "B1_CROSS_BRAIN_SOVEREIGNTY").expect("b1");
        assert_eq!(b1_cross.status, ClaimStatus::Pass);
        assert!(b1_cross.observed_summary.contains("cross_win=2"));
        Ok(())
    }

    #[test]
    fn test_v2_legacy_v1_snapshot_deserialization_and_model_changed_delta() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let legacy_json = serde_json::json!({
            "meta": {
                "snapshot_id": "evo-snap-legacy",
                "captured_at": Utc::now().to_rfc3339(),
                "window": "7d",
                "overall_readiness_score": 88.0,
                "overall_verdict": "healthy",
                "recovery_rate_pct": 75.0,
                "memory_reuse_pct": 50.0,
                "net_tokens_saved": 1000,
                "miss_count": 0,
                "partial_count": 1,
                "open_signals": 1
            }
        });
        let meta: EvolutionSnapshotMeta = serde_json::from_value(legacy_json["meta"].clone())?;
        assert_eq!(meta.scoring_model, EVOLUTION_SCORING_MODEL_V1);

        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let delta = ProductEvolutionEngine::compute_trend_delta(&report, &meta);
        assert!(delta.model_changed);
        let note = delta.comparison_note.expect("note");
        assert!(note.contains(EVOLUTION_SCORING_MODEL_V1) && note.contains(EVOLUTION_SCORING_MODEL_V2));
        Ok(())
    }

    #[test]
    fn test_v2_decision_queue_classifies_dark_bc_activate_and_dark_a_sunset() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        assert!(report.decision_queue.iter().any(|d| d.action == "ACTIVATE" && matches!(d.pillar.as_str(), PILLAR_QUADRANT_B | PILLAR_QUADRANT_C)));
        assert!(report.decision_queue.iter().any(|d| d.action == "SUNSET" && d.pillar == PILLAR_QUADRANT_A));
        Ok(())
    }

    #[test]
    fn test_v2_g3_ignores_different_target_rewrites_and_counts_same_target_override() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        for i in 0..6 {
            let base = i * 100;
            add_audit_row(&storage, "hook_pre_guard", "run_command", "rm -rf /tmp/foo", "blocked", serde_json::json!({}), base);
            add_audit_row(&storage, "hook_post_exec", "run_command", "ls /tmp/foo", "success", serde_json::json!({}), base + 10);
        }
        let report_ok = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let g3_ok = report_ok.guardrails.iter().find(|g| g.id == "G3_FALSE_BLOCK_OVERRIDE").expect("g3");
        assert!(!g3_ok.tripped);
        assert_eq!(g3_ok.status, "ok");
        assert!(g3_ok.value_summary.contains("override=0/6 (0.0%)"));
        assert!(g3_ok.value_summary.contains("compliant_rewrites=6"));

        let storage2 = Storage::open_in_memory()?;
        for i in 0..6 {
            let base = i * 100;
            add_audit_row(&storage2, "hook_pre_guard", "run_command", "rm   -rf   /tmp/foo", "blocked", serde_json::json!({}), base);
            let follow_target = if i == 0 { "echo safe" } else { "rm -rf /tmp/foo" };
            let delta = if i == 0 { serde_json::json!({"override": true}) } else { serde_json::json!({}) };
            add_audit_row(&storage2, "hook_post_exec", "run_command", follow_target, "success", delta, base + 15);
        }
        let report_trip = ProductEvolutionEngine::evaluate(&storage2, "7d", 5);
        let g3_trip = report_trip.guardrails.iter().find(|g| g.id == "G3_FALSE_BLOCK_OVERRIDE").expect("g3");
        assert!(g3_trip.tripped);
        assert!(g3_trip.value_summary.contains("override=6/6 (100.0%)"));
        assert!(g3_trip.value_summary.contains("compliant_rewrites=0"));
        Ok(())
    }

    #[test]
    fn test_g3_truncated_120_prefix_clean_pre_guard_counts_as_compliant_rewrite() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let preamble = "SB=/tmp/ab_audit_sandbox\nexport HOME=\"$SB/home\"\nexport AGENT_BODY_HOME=\"$SB/ab_home\"\n".to_string()
            + &"X".repeat(120);
        let prefix120: String = preamble.chars().take(120).collect();
        for i in 0..6 {
            let base = i * 100;
            add_audit_row(&storage, "hook_pre_guard", "run_command", &prefix120, "blocked", serde_json::json!({"warnings_count": 1}), base);
            add_audit_row(&storage, "hook_pre_guard", "run_command", &prefix120, "success", serde_json::json!({"warnings_count": 0}), base + 10);
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let g3 = report.guardrails.iter().find(|g| g.id == "G3_FALSE_BLOCK_OVERRIDE").expect("g3");
        assert!(!g3.tripped);
        assert_eq!(g3.status, "ok");
        assert!(g3.value_summary.contains("override=0/6 (0.0%)"));
        assert!(g3.value_summary.contains("compliant_rewrites=6"));
        Ok(())
    }

    #[test]
    fn test_g3_target_hash_distinguishes_rewrite_vs_override() -> Result<()> {
        let prefix120 = "A".repeat(120);
        let storage_ok = Storage::open_in_memory()?;
        for i in 0..6 {
            let base = i * 100;
            add_audit_row(&storage_ok, "hook_pre_guard", "run_command", &prefix120, "blocked", serde_json::json!({"target_hash": "1111111111111111", "target_truncated": true, "warnings_count": 1}), base);
            add_audit_row(&storage_ok, "hook_pre_guard", "run_command", &prefix120, "success", serde_json::json!({"target_hash": "2222222222222222", "target_truncated": true, "warnings_count": 0}), base + 10);
        }
        let report_ok = ProductEvolutionEngine::evaluate(&storage_ok, "7d", 5);
        let g3_ok = report_ok.guardrails.iter().find(|g| g.id == "G3_FALSE_BLOCK_OVERRIDE").expect("g3");
        assert!(!g3_ok.tripped);
        assert!(g3_ok.value_summary.contains("override=0/6 (0.0%)"));
        assert!(g3_ok.value_summary.contains("compliant_rewrites=6"));

        let storage_trip = Storage::open_in_memory()?;
        for i in 0..6 {
            let base = i * 100;
            add_audit_row(&storage_trip, "hook_pre_guard", "run_command", &prefix120, "blocked", serde_json::json!({"target_hash": "aaaaaaaaaaaaaaaa", "target_truncated": true, "warnings_count": 1}), base);
            add_audit_row(&storage_trip, "hook_pre_guard", "run_command", &prefix120, "success", serde_json::json!({"target_hash": "aaaaaaaaaaaaaaaa", "target_truncated": true, "warnings_count": 0}), base + 10);
        }
        let report_trip = ProductEvolutionEngine::evaluate(&storage_trip, "7d", 5);
        let g3_trip = report_trip.guardrails.iter().find(|g| g.id == "G3_FALSE_BLOCK_OVERRIDE").expect("g3");
        assert!(g3_trip.tripped);
        assert!(g3_trip.value_summary.contains("override=6/6 (100.0%)"));
        assert!(g3_trip.value_summary.contains("compliant_rewrites=0"));
        Ok(())
    }

    #[test]
    fn test_v2_c4_excludes_extended_tdd_and_preserves_env_errors() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let tdd_samples = [
            "exited with code 101",
            "[build_test:failed] Compiling agent-body",
            "Traceback (most recent call last): File \"<stdin>\", line 1",
            "[FAIL] expect=ok got=err",
        ];
        for (i, msg) in tdd_samples.iter().enumerate() {
            add_audit_row(
                &storage, "hook_post_recovery", "run_command", "cmd", "failed",
                serde_json::json!({"error_snippet": msg}), (i as i64) * 30,
            );
        }
        let env_samples = [
            "No such file or directory: /tmp/missing",
            "Agent Body 尚未初始化",
            "curl exited with code 22",
        ];
        for (i, msg) in env_samples.iter().enumerate() {
            add_audit_row(
                &storage, "hook_post_recovery", "run_command", "cmd", "failed",
                serde_json::json!({"error_snippet": msg}), 200 + (i as i64) * 30,
            );
        }
        for i in 0..2 {
            add_audit_row(
                &storage, "hook_post_recovery", "run_command", "cmd", "recovered",
                serde_json::json!({}), 400 + (i as i64) * 30,
            );
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let c4 = report.claims.iter().find(|c| c.id == "C4_AOPCC_TRUE_RECOVERY").expect("c4");
        assert_eq!(c4.sample_size, 5);
        assert!(c4.observed_summary.contains("env=2/5 (40.0%)"));
        assert!(c4.observed_summary.contains("excl_tdd=4"));
        let total_clustered: usize = report.missing_capability_clusters.iter().map(|c| c.count).sum();
        assert_eq!(total_clustered, 3);
        Ok(())
    }

    #[test]
    fn test_v2_r1_uses_core_elapsed_ms_and_recent20_median() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        // 5 very old 522s outliers that should not poison recent-20 median
        for i in 0..5 {
            let ts = (Utc::now() - Duration::hours(48) + Duration::seconds(i)).to_rfc3339();
            let rec = AuditEventRecord {
                event_id: format!("ev-old-{i}"), trace_id: "t-old".into(), session_id: "s-old".into(),
                domain: "IN_AGENT".into(), actor_kind: "daemon".into(), actor_id: "daemon".into(),
                source_channel: "daemon".into(), category: "daemon_cycle".into(), action: "tick".into(),
                target_type: "daemon".into(), target_id: "cycle".into(), concurrency_mode: None,
                outcome: "success".into(), before_after_delta: serde_json::json!({}),
                elapsed_us: 522_000_000, evidence_sha256: "0".into(), created_at: ts,
            };
            storage.provider().insert_audit_event(&rec)?;
        }
        // 20 recent fast cycles where elapsed_us is large but core_elapsed_ms is small
        for i in 0..20 {
            let ts = (Utc::now() - Duration::seconds(200 - i)).to_rfc3339();
            let rec = AuditEventRecord {
                event_id: format!("ev-new-{i}"), trace_id: "t-new".into(), session_id: "s-new".into(),
                domain: "IN_AGENT".into(), actor_kind: "daemon".into(), actor_id: "daemon".into(),
                source_channel: "daemon".into(), category: "daemon_cycle".into(), action: "tick".into(),
                target_type: "daemon".into(), target_id: "cycle".into(), concurrency_mode: None,
                outcome: "success".into(), before_after_delta: serde_json::json!({"core_elapsed_ms": 1200.0}),
                elapsed_us: 40_000_000, evidence_sha256: "0".into(), created_at: ts,
            };
            storage.provider().insert_audit_event(&rec)?;
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let r1 = report.claims.iter().find(|c| c.id == "R1_BENCHMARK_AND_RUNTIME_FLOOR").expect("r1");
        assert_eq!(r1.status, ClaimStatus::Pass);
        assert!(r1.observed_summary.contains("daemon=25 (recent20_p50 1200ms)"));
        Ok(())
    }

    #[test]
    fn test_v2_decision_queue_groups_dark_activate_and_sunset_rows() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        let dark_activate_rows: Vec<_> = report.decision_queue.iter()
            .filter(|d| d.target_id.starts_with("dark_activate:"))
            .collect();
        let sunset_group_rows: Vec<_> = report.decision_queue.iter()
            .filter(|d| d.target_id.starts_with("sunset_group:"))
            .collect();
        assert!(!dark_activate_rows.is_empty());
        assert!(dark_activate_rows.len() <= 4);
        assert!(!sunset_group_rows.is_empty());
        assert!(sunset_group_rows.len() <= 2);
        // No individual cli:/mcp: adoption rows remain in decision_queue
        assert!(!report.decision_queue.iter().any(|d| d.target_id.starts_with("cli:") || d.target_id.starts_with("mcp:")));
        // Adoption items themselves are completely preserved
        assert!(!report.adoption.items.is_empty());
        Ok(())
    }

    #[test]
    fn test_old_snapshot_payload_without_feature_fields_deserializes_and_decisions_map() -> Result<()> {
        let old_json = serde_json::json!({
            "meta": {
                "snapshot_id": "evo-snap-old-v2",
                "captured_at": Utc::now().to_rfc3339(),
                "window": "7d",
                "scoring_model": EVOLUTION_SCORING_MODEL_V2,
                "overall_readiness_score": 72.0,
                "overall_verdict": "evolving",
                "recovery_rate_pct": 60.0,
                "memory_reuse_pct": 50.0,
                "net_tokens_saved": 200,
                "miss_count": 0,
                "partial_count": 1,
                "open_signals": 1
            }
        });
        let payload: EvolutionSnapshotPayload = serde_json::from_value(old_json)?;
        assert!(payload.feature_verdicts.is_empty());
        assert!(payload.feature_primary_values.is_empty());

        let mut cards = Vec::new();
        let make = |id: &str, verdict: FeatureVerdict| FeatureScorecard {
            id: id.to_string(),
            owner_module: "m".to_string(),
            verdict,
            primary_kpi_name: "p".to_string(),
            primary_value: Some(0.5),
            baseline: 0.5,
            target: 0.6,
            counter_metric_name: "c".to_string(),
            counter_value: Some(0.1),
            counter_redline: 0.2,
            sample_size: 50,
            min_sample_size: 50,
            trigger_count: 50,
            telemetry_events: 50,
            saved_tokens: 0,
            injected_tokens: 0,
            net_tokens: 0,
            next_hop_window_secs: 180,
            override_window_secs: 0,
            attribution_mode: super::super::feature_scorecard::AttributionMode::Observational,
            slow_drift: false,
            recommended_action: None,
            rationale: "unit".to_string(),
        };
        cards.push(make("distill", FeatureVerdict::Harmful));
        cards.push(make("token_guard", FeatureVerdict::Vaporware));
        cards.push(make("aopcc_recovery", FeatureVerdict::Vaporware));

        let mut queue = Vec::new();
        append_feature_decisions(&mut queue, &cards);
        assert!(queue.iter().any(|d| d.target_id == "feature:distill" && d.priority == "P0" && d.action == "FIX_DEBT"));
        assert!(queue.iter().any(|d| d.target_id == "feature:token_guard" && d.priority == "P2" && d.action == "SUNSET"));
        assert!(queue.iter().any(|d| d.target_id == "feature:aopcc_recovery" && d.priority == "P2" && d.action == "ACTIVATE"));
        Ok(())
    }

    #[test]
    fn test_query_stream_window_keeps_newest_slice_above_2000() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let base = chrono::Utc::now() - chrono::Duration::seconds(2_100);
        for i in 0..2_005usize {
            let ts = (base + chrono::Duration::seconds(i as i64)).to_rfc3339();
            let ev = agent_body_sdk::KernelEventRecord {
                schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
                event_id: format!("ev-{i}"),
                stream: HOOK_TELEMETRY_STREAM.to_string(),
                event_type: "hook.telemetry.test".to_string(),
                source_ext: "unit".to_string(),
                entity_id: Some(format!("e-{i}")),
                occurred_at: ts,
                payload: serde_json::json!({"seq": i}),
                evidence_sha256: "0".repeat(64),
                action: None,
            };
            storage.provider().event_append(HOOK_TELEMETRY_STREAM, &ev)?;
        }
        let got = query_stream_window(storage.provider().as_ref(), HOOK_TELEMETRY_STREAM, None);
        assert_eq!(got.len(), 2_005);
        assert_eq!(got.last().and_then(|e| e.payload.get("seq").and_then(Value::as_u64)), Some(2_004));
        Ok(())
    }

    #[test]
    fn test_normalize_window_preserves_14d_and_custom_windows() -> Result<()> {
        assert_eq!(normalize_window("14d"), "14d");
        assert_eq!(normalize_window("14D"), "14d");
        assert_eq!(normalize_window("7d"), "7d");
        assert_eq!(normalize_window("30d"), "30d");
        assert_eq!(normalize_window("24h"), "24h");
        assert_eq!(normalize_window("1d"), "24h");
        assert_eq!(normalize_window("all"), "all");
        assert_eq!(normalize_window("48h"), "48h");
        assert_eq!(normalize_window("90d"), "90d");

        assert_eq!(normalize_window(""), "7d");
        assert_eq!(normalize_window("0d"), "7d");
        assert_eq!(normalize_window("invalid"), "7d");
        assert_eq!(normalize_window("9999d"), "7d");

        let storage = Storage::open_in_memory()?;
        let report = ProductEvolutionEngine::evaluate_provider(storage.provider().as_ref(), "14d", 1);
        assert_eq!(report.window, "14d");
        let md = crate::feedback::product_evolution_ops::render_evolution_markdown(&report);
        assert!(md.contains("(14d)"), "markdown header should contain (14d), got:\n{}", md.lines().next().unwrap_or(""));
        Ok(())
    }
}
