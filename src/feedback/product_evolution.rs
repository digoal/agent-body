//! 产品自我进化可观测性引擎 (`ProductEvolutionEngine`) — Slice 2
//!
//! 8 项可证伪断言 (C1..C8) + 纵向演进快照 (`kernel_event_log` stream `"evolution_obs"`)。
//! 0 新增 SQLite 表、0 新增 SPI 方法、0 新增 MCP 工具。

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::product_evolution_ops::{cluster_recovery_failures, collect_signals, compute_adoption};
use crate::benchmark::provenance::sha256_hex;
use crate::body::vitals::HomeostasisVitalsEngine;
use crate::feedback::anti_entropy::AntiEntropyEngine;
use crate::hooks::prescription::{injections_path, is_test_binary, load_injections_at, InjectionRecord};
use crate::hooks::telemetry_sink::{summarize_hook_telemetry, HookTelemetrySummary};
use crate::storage::models::{
    AuditEventRecord, AuditQueryFilter, BenchmarkRunRecord, BodyCheckpointRecord,
    EffectivenessSummary, MemoryRecord,
};
use crate::storage::{window_to_cutoff_iso, Storage, StorageProvider};

pub const EVOLUTION_OBS_STREAM: &str = "evolution_obs";
pub const EVOLUTION_SNAPSHOT_EVENT_TYPE: &str = "evolution.scorecard.snapshot";
pub const EVOLUTION_OBS_SOURCE: &str = "agent-body:evolution";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus { Pass, Partial, Miss, InsufficientData }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimVerdict {
    pub id: String,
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
pub struct AdoptionBreakdown {
    pub active_cli_commands: Vec<String>,
    pub dark_cli_commands: Vec<String>,
    pub active_mcp_tools: Vec<String>,
    pub dark_mcp_tools: Vec<String>,
    pub top_channels: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClaimCounts { pub pass: usize, pub partial: usize, pub miss: usize, pub insufficient_data: usize }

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
    pub regressions: Vec<String>,
    pub improvements: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductEvolutionReport {
    pub generated_at: String,
    pub window: String,
    pub overall_readiness_score: f64,
    pub overall_verdict: String,
    pub claim_counts: ClaimCounts,
    pub claims: Vec<ClaimVerdict>,
    pub signals: Vec<EvolutionSignal>,
    pub missing_capability_clusters: Vec<FailureCluster>,
    pub adoption: AdoptionBreakdown,
    pub telemetry_coverage: TelemetryCoverage,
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
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EvolutionSnapshotPayload {
    meta: EvolutionSnapshotMeta,
    #[serde(default)] claim_counts: ClaimCounts,
    #[serde(default)] p0_signals: usize,
    #[serde(default)] p1_signals: usize,
    #[serde(default)] p2_signals: usize,
}

pub(super) struct EvalInputs {
    pub window: String,
    pub audit_events: Vec<AuditEventRecord>,
    pub eff: EffectivenessSummary,
    pub hook_telemetry: HookTelemetrySummary,
    pub injections: Vec<InjectionRecord>,
    pub checkpoints: Vec<BodyCheckpointRecord>,
    pub memories: Vec<MemoryRecord>,
    pub benchmark_runs: Vec<BenchmarkRunRecord>,
    pub homeostasis_score: f64,
    pub anti_entropy_score: Option<f64>,
}

pub struct ProductEvolutionEngine;

impl ProductEvolutionEngine {
    pub fn evaluate(storage: &Storage, window: &str, history_limit: usize) -> ProductEvolutionReport {
        let win = normalize_window(window);
        let since_iso = window_to_cutoff_iso(&win);
        let ht = summarize_hook_telemetry(storage, since_iso.as_deref(), 0);
        let ae = match AntiEntropyEngine::audit(storage) {
            Ok(rep) => Some(rep.health_score),
            Err(err) => { eprintln!("[ProductEvolution][WARN] 抗熵增体检失败: {}", err); None }
        };
        let inputs = collect_inputs_provider(storage.provider().as_ref(), &win, since_iso, ht, ae);
        build_report(inputs, Self::list_snapshots(storage, history_limit.max(1)))
    }

    pub fn evaluate_provider(provider: &dyn StorageProvider, window: &str, history_limit: usize) -> ProductEvolutionReport {
        let win = normalize_window(window);
        let since_iso = window_to_cutoff_iso(&win);
        let inputs = collect_inputs_provider(provider, &win, since_iso, HookTelemetrySummary::default(), None);
        build_report(inputs, list_snapshots_provider(provider, history_limit.max(1)))
    }

    /// 供 Prometheus `/metrics` 与 JSON 遥测使用的轻量摘要（优先复用最近快照，零磁盘扫描）。
    pub fn metrics_summary_provider(provider: &dyn StorageProvider) -> EvolutionMetricsSummary {
        if let Some(p) = latest_snapshot_payload_provider(provider) {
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
                source: "snapshot".to_string(),
            };
        }
        let report = Self::evaluate_provider(provider, "7d", 1);
        let (p0_signals, p1_signals, p2_signals) = count_signal_priorities(&report.signals);
        let recovery_hit_rate = claim_observed(&report, "C2_AOPCC_RECOVERY_RATE").unwrap_or(0.0) / 100.0;
        EvolutionMetricsSummary {
            readiness_score: report.overall_readiness_score,
            verdict: report.overall_verdict,
            pass_claims: report.claim_counts.pass,
            partial_claims: report.claim_counts.partial,
            miss_claims: report.claim_counts.miss,
            insufficient_claims: report.claim_counts.insufficient_data,
            recovery_hit_rate,
            p0_signals, p1_signals, p2_signals,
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
            overall_readiness_score: report.overall_readiness_score,
            overall_verdict: report.overall_verdict.clone(),
            recovery_rate_pct: claim_observed(report, "C2_AOPCC_RECOVERY_RATE"),
            memory_reuse_pct: claim_observed(report, "C4_MEMORY_REUSE_AND_HEALTH"),
            net_tokens_saved: extract_net_tokens_saved(report),
            miss_count: report.claim_counts.miss,
            partial_count: report.claim_counts.partial,
            open_signals: report.signals.len(),
        };
        let payload = serde_json::to_value(&EvolutionSnapshotPayload {
            meta, claim_counts: report.claim_counts.clone(), p0_signals, p1_signals, p2_signals,
        }).context("序列化进化快照失败")?;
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
                if Utc::now().signed_duration_since(prev_dt.with_timezone(&Utc)).num_seconds() < min_interval_secs {
                    return Ok(None);
                }
            }
        }
        Self::save_snapshot(storage, &Self::evaluate(storage, "7d", 5)).map(Some)
    }

    pub fn list_snapshots(storage: &Storage, limit: usize) -> Vec<EvolutionSnapshotMeta> {
        list_snapshots_provider(storage.provider().as_ref(), limit)
    }

    pub fn compute_trend_delta(current: &ProductEvolutionReport, prev: &EvolutionSnapshotMeta) -> EvolutionTrendDelta {
        let readiness_score_delta = round2(current.overall_readiness_score - prev.overall_readiness_score);
        let recovery_rate_delta_pct = opt_delta(claim_observed(current, "C2_AOPCC_RECOVERY_RATE"), prev.recovery_rate_pct);
        let memory_reuse_delta_pct = opt_delta(claim_observed(current, "C4_MEMORY_REUSE_AND_HEALTH"), prev.memory_reuse_pct);
        let net_tokens_saved_delta = extract_net_tokens_saved(current) - prev.net_tokens_saved;
        let (mut regressions, mut improvements) = (Vec::new(), Vec::new());

        if readiness_score_delta <= -5.0 { regressions.push(format!("综合就绪分回退 {:+.1}", readiness_score_delta)); }
        else if readiness_score_delta >= 5.0 { improvements.push(format!("综合就绪分提升 {:+.1}", readiness_score_delta)); }
        if let Some(d) = recovery_rate_delta_pct {
            if d <= -5.0 { regressions.push(format!("AOPCC 恢复率下降 {:+.1}%", d)); }
            else if d >= 5.0 { improvements.push(format!("AOPCC 恢复率提升 {:+.1}%", d)); }
        }
        if let Some(d) = memory_reuse_delta_pct {
            if d <= -5.0 { regressions.push(format!("记忆复用率下降 {:+.1}%", d)); }
            else if d >= 5.0 { improvements.push(format!("记忆复用率提升 {:+.1}%", d)); }
        }
        if current.claim_counts.miss > prev.miss_count {
            regressions.push(format!("未达标断言增加 {} -> {}", prev.miss_count, current.claim_counts.miss));
        } else if current.claim_counts.miss < prev.miss_count {
            improvements.push(format!("未达标断言减少 {} -> {}", prev.miss_count, current.claim_counts.miss));
        }
        if net_tokens_saved_delta < 0 { regressions.push(format!("净节省 Token 减少 {}", net_tokens_saved_delta)); }
        else if net_tokens_saved_delta > 0 { improvements.push(format!("净节省 Token 增加 +{}", net_tokens_saved_delta)); }

        EvolutionTrendDelta {
            previous_snapshot_at: prev.captured_at.clone(),
            readiness_score_delta, recovery_rate_delta_pct, memory_reuse_delta_pct,
            net_tokens_saved_delta, regressions, improvements,
        }
    }
}

fn normalize_window(w: &str) -> String {
    match w.trim().to_ascii_lowercase().as_str() { "24h" | "1d" => "24h", "30d" => "30d", "all" => "all", _ => "7d" }.to_string()
}
fn round2(v: f64) -> f64 { (v * 100.0).round() / 100.0 }
fn opt_delta(cur: Option<f64>, prev: Option<f64>) -> Option<f64> { cur.zip(prev).map(|(c, p)| round2(c - p)) }
fn claim_observed(r: &ProductEvolutionReport, id: &str) -> Option<f64> { r.claims.iter().find(|c| c.id == id).and_then(|c| c.observed_value) }
fn extract_net_tokens_saved(r: &ProductEvolutionReport) -> i64 { claim_observed(r, "C1_TOKEN_NET_ROI").map(|v| v.round() as i64).unwrap_or(0) }
fn count_signal_priorities(signals: &[EvolutionSignal]) -> (usize, usize, usize) {
    signals.iter().fold((0, 0, 0), |(p0, p1, p2), s| match s.priority.as_str() {
        "P0" => (p0 + 1, p1, p2), "P1" => (p0, p1 + 1, p2), _ => (p0, p1, p2 + 1),
    })
}

#[allow(clippy::too_many_arguments)]
fn verdict(
    id: &str, name: &str, advertised_claim: &str, target_threshold: &str,
    observed_value: Option<f64>, observed_summary: String, sample_size: usize,
    status: ClaimStatus, score_pct: f64, gap_summary: String, recommended_action: &str,
) -> ClaimVerdict {
    ClaimVerdict {
        id: id.to_string(), name: name.to_string(), advertised_claim: advertised_claim.to_string(),
        target_threshold: target_threshold.to_string(), observed_value, observed_summary,
        sample_size, status, score_pct: round2(score_pct), gap_summary,
        recommended_action: recommended_action.to_string(),
    }
}

fn collect_inputs_provider(
    provider: &dyn StorageProvider, window: &str, since_iso: Option<String>,
    hook_telemetry: HookTelemetrySummary, anti_entropy_score: Option<f64>,
) -> EvalInputs {
    let audit_events = provider.query_audit_events(&AuditQueryFilter {
        window: (window != "all").then(|| window.to_string()), limit: 5_000, ..Default::default()
    }).unwrap_or_default();
    let eff = provider.query_effectiveness_ledger(window, None, 200).unwrap_or_default();
    let injections = load_injections_window(since_iso.as_deref());
    let checkpoints = provider.list_body_checkpoints(None, 500).unwrap_or_default().into_iter()
        .filter(|cp| since_iso.as_deref().is_none_or(|since| cp.created_at.as_str() >= since)).collect();
    let memories = provider.list_all_memories(2_000).unwrap_or_default();
    let benchmark_runs = provider.list_benchmark_runs(30, false).unwrap_or_default();
    let homeostasis_score = HomeostasisVitalsEngine::assess_provider(provider).overall_score;
    EvalInputs { window: window.to_string(), audit_events, eff, hook_telemetry, injections, checkpoints, memories, benchmark_runs, homeostasis_score, anti_entropy_score }
}

fn load_injections_window(since_iso: Option<&str>) -> Vec<InjectionRecord> {
    if is_test_binary() && std::env::var_os("AGENT_BODY_PRESCRIPTION_INJECTIONS").is_none() { return Vec::new(); }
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
        limit: 0, ..Default::default()
    }
}

fn latest_snapshot_payload_provider(provider: &dyn StorageProvider) -> Option<EvolutionSnapshotPayload> {
    provider.event_query(&snapshot_event_filter()).ok()?.into_iter().rev()
        .find_map(|rec| serde_json::from_value::<EvolutionSnapshotPayload>(rec.payload).ok())
}

fn list_snapshots_provider(provider: &dyn StorageProvider, limit: usize) -> Vec<EvolutionSnapshotMeta> {
    let records = match provider.event_query(&snapshot_event_filter()) {
        Ok(list) => list,
        Err(err) => { eprintln!("[ProductEvolution][WARN] 查询历史快照失败: {}", err); return Vec::new(); }
    };
    let mut metas: Vec<_> = records.into_iter()
        .filter_map(|r| serde_json::from_value::<EvolutionSnapshotPayload>(r.payload).ok().map(|p| p.meta))
        .collect();
    metas.sort_by(|a, b| b.captured_at.cmp(&a.captured_at));
    if limit > 0 { metas.truncate(limit); }
    metas
}

fn build_report(inputs: EvalInputs, recent_snapshots: Vec<EvolutionSnapshotMeta>) -> ProductEvolutionReport {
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
    let claims = vec![
        eval_c1_token_roi(&inputs), eval_c2_recovery_rate(&inputs), eval_c3_continuity(&inputs),
        eval_c4_memory(&inputs), eval_c5_homeostasis(&inputs), eval_c6_benchmark(&inputs),
        eval_c7_ab_shadow(&inputs), eval_c8_runtime(&inputs),
    ];
    let mut claim_counts = ClaimCounts::default();
    let (mut score_sum, mut evaluated) = (0.0f64, 0usize);
    for c in &claims {
        match c.status {
            ClaimStatus::Pass => { claim_counts.pass += 1; score_sum += c.score_pct; evaluated += 1; }
            ClaimStatus::Partial => { claim_counts.partial += 1; score_sum += c.score_pct; evaluated += 1; }
            ClaimStatus::Miss => { claim_counts.miss += 1; score_sum += c.score_pct; evaluated += 1; }
            ClaimStatus::InsufficientData => claim_counts.insufficient_data += 1,
        }
    }
    let overall_readiness_score = if evaluated > 0 { round2(score_sum / evaluated as f64) } else { 0.0 };
    let overall_verdict = match (evaluated, overall_readiness_score) {
        (0, _) => "insufficient_data", (_, s) if s >= 80.0 => "healthy", (_, s) if s >= 60.0 => "evolving", _ => "needs_attention",
    }.to_string();

    let missing_capability_clusters = cluster_recovery_failures(&inputs.audit_events);
    let adoption = compute_adoption(&inputs.audit_events, &inputs.eff);
    let signals = collect_signals(&claims, &missing_capability_clusters, &inputs, &adoption, unknown_inj);
    let mut report = ProductEvolutionReport {
        generated_at: Utc::now().to_rfc3339(), window: inputs.window,
        overall_readiness_score, overall_verdict, claim_counts, claims, signals,
        missing_capability_clusters, adoption, telemetry_coverage: coverage, trend: None, recent_snapshots,
    };
    if let Some(prev) = report.recent_snapshots.first().cloned() {
        report.trend = Some(ProductEvolutionEngine::compute_trend_delta(&report, &prev));
    }
    report
}

fn eval_c1_token_roi(inputs: &EvalInputs) -> ClaimVerdict {
    let (eff_saved, ht_saved) = (inputs.eff.total_tokens_saved, inputs.hook_telemetry.total_est_tokens_saved as i64);
    let inj_tax: i64 = inputs.injections.iter().map(|r| r.est_tokens as i64).sum();
    let gross = eff_saved.saturating_add(ht_saved);
    let net = gross.saturating_sub(inj_tax);
    let n = inputs.eff.total_events + inputs.hook_telemetry.total_events + inputs.injections.len();
    let tax_ratio = if gross > 0 { inj_tax as f64 / gross as f64 } else if inj_tax > 0 { 1.0 } else { 0.0 };
    let underlogged = inputs.hook_telemetry.total_events == 0 && inputs.eff.total_events > 0;
    let (st, score, gap) = if n < 5 {
        (ClaimStatus::InsufficientData, 0.0, "样本不足（需 >= 5 条账本/遥测/注入记录）".to_string())
    } else if net <= 0 {
        let s = if gross > 0 { (gross as f64 / inj_tax.max(1) as f64 * 30.0).clamp(0.0, 30.0) } else { 0.0 };
        (ClaimStatus::Miss, s, format!("净节省为 {}，注入税 ({}) 已吞噬收益", net, inj_tax))
    } else if tax_ratio >= 0.25 || underlogged {
        let r = if underlogged { "Hook 遥测尚未覆盖（hook_telemetry=0）".to_string() } else { format!("注入税占比 {:.1}% >= 25%", tax_ratio * 100.0) };
        (ClaimStatus::Partial, (60.0 + (1.0 - tax_ratio.min(1.0)) * 20.0).clamp(50.0, 79.0), r)
    } else {
        (ClaimStatus::Pass, (85.0 + (0.25 - tax_ratio) / 0.25 * 15.0).clamp(85.0, 100.0), "净 ROI 为正且注入税可控".to_string())
    };
    verdict("C1_TOKEN_NET_ROI", "净 Token 节省 ROI", "节省 Token 显著高于处方/胶囊注入税",
        "net_saved > 0 且注入税占比 < 25% (>=5 样本)", (n > 0).then_some(net as f64),
        format!("净省 {} (账本={} + Hook={} - 注入税={})", net, eff_saved, ht_saved, inj_tax),
        n, st, score, gap, "收敛低价值处方注入并确保 hook_telemetry 持续沉降")
}

fn eval_c2_recovery_rate(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut rec, mut fail) = (0usize, 0usize);
    for ev in inputs.audit_events.iter().filter(|e| e.category == "hook_post_recovery") {
        match ev.outcome.as_str() { "recovered" => rec += 1, "failed" => fail += 1, _ => {} }
    }
    let total = rec + fail;
    let rate = if total > 0 { rec as f64 / total as f64 * 100.0 } else { 0.0 };
    let (st, score, gap) = if total < 5 { (ClaimStatus::InsufficientData, 0.0, "hook_post_recovery 样本 < 5".to_string()) }
    else if rate >= 70.0 { (ClaimStatus::Pass, (80.0 + (rate - 70.0) / 30.0 * 20.0).clamp(80.0, 100.0), "达标".to_string()) }
    else if rate >= 45.0 { (ClaimStatus::Partial, (50.0 + (rate - 45.0) / 25.0 * 29.0).clamp(50.0, 79.0), format!("距 70% 差距 {:.1}%", 70.0 - rate)) }
    else { (ClaimStatus::Miss, (rate / 45.0 * 49.0).clamp(0.0, 49.0), format!("恢复率仅 {:.1}%，高频失败未命中处方", rate)) };
    verdict("C2_AOPCC_RECOVERY_RATE", "AOPCC 自愈恢复率", "工具失败后通过自愈处方稳定恢复",
        ">= 70% (>=5 样本)", (total > 0).then_some(round2(rate)),
        format!("recovered={}/{} ({:.1}%)", rec, total, rate), total, st, score, gap,
        "优先针对 missing_capability_clusters 补齐处方规则")
}

fn brain_family(raw: &str) -> &str {
    let s = raw.trim();
    if s.starts_with("claude") { "claude" } else if s.starts_with("agy") || s.starts_with("antigravity") { "agy" }
    else if s.starts_with("codex") { "codex" } else if s.starts_with("cursor") { "cursor" }
    else if s.starts_with("hermes") { "hermes" } else { s.split([':', '-', '_']).next().unwrap_or(s) }
}

fn eval_c3_continuity(inputs: &EvalInputs) -> ClaimVerdict {
    let total = inputs.checkpoints.len();
    let (mut resumed, mut cross) = (0usize, 0usize);
    for cp in &inputs.checkpoints {
        if cp.status == "resumed" && cp.resumed_by_brain.as_deref() != Some("superseded") {
            resumed += 1;
            if cp.resumed_by_brain.as_deref().is_some_and(|by| brain_family(&cp.from_brain) != brain_family(by)) { cross += 1; }
        }
    }
    let rate = if total > 0 { resumed as f64 / total as f64 * 100.0 } else { 0.0 };
    let (st, score, gap) = if total < 3 { (ClaimStatus::InsufficientData, 0.0, "接力胶囊样本 < 3".to_string()) }
    else if rate >= 60.0 { (ClaimStatus::Pass, (80.0 + (rate - 60.0) / 40.0 * 20.0).clamp(80.0, 100.0), "达标".to_string()) }
    else if rate >= 35.0 { (ClaimStatus::Partial, (50.0 + (rate - 35.0) / 25.0 * 29.0).clamp(50.0, 79.0), format!("消费率 {:.1}%，部分胶囊未被接续", rate)) }
    else { (ClaimStatus::Miss, (rate / 35.0 * 49.0).clamp(0.0, 49.0), format!("真实消费率仅 {:.1}%", rate)) };
    verdict("C3_CROSS_BRAIN_CONTINUITY", "跨大脑接力连续性", "会话交接胶囊可被真实消费并支撑跨大脑接力",
        "真实消费率 >= 60% (>=3 胶囊)", (total > 0).then_some(round2(rate)),
        format!("resumed={}/{} ({:.1}%), cross_brain={}", resumed, total, rate, cross), total, st, score, gap,
        "排查 superseded 覆盖率并校验 SessionStart 工作区注入匹配")
}

fn eval_c4_memory(inputs: &EvalInputs) -> ClaimVerdict {
    let active: Vec<&MemoryRecord> = inputs.memories.iter().filter(|m| m.status == "active").collect();
    let total = active.len();
    let accessed = active.iter().filter(|m| m.access_count > 0).count();
    let conflict = active.iter().filter(|m| !m.contradiction_refs.is_empty()).count();
    let (reuse_pct, conflict_pct) = if total > 0 { (accessed as f64 / total as f64 * 100.0, conflict as f64 / total as f64 * 100.0) } else { (0.0, 0.0) };
    let (reuse_ok, conflict_ok) = (reuse_pct >= 30.0, conflict_pct <= 10.0);
    let (st, score, gap) = if total < 3 { (ClaimStatus::InsufficientData, 0.0, "活跃记忆 < 3 条".to_string()) }
    else if reuse_ok && conflict_ok { (ClaimStatus::Pass, (85.0 + (reuse_pct - 30.0).min(70.0) / 70.0 * 15.0).clamp(85.0, 100.0), "达标".to_string()) }
    else if (!reuse_ok && !conflict_ok) || reuse_pct < 15.0 || conflict_pct > 20.0 {
        let s = (reuse_pct.min(30.0) / 30.0 * 35.0 + (20.0 - conflict_pct.min(20.0)) / 20.0 * 14.0).clamp(0.0, 49.0);
        (ClaimStatus::Miss, s, format!("复用率={:.1}%, 冲突率={:.1}%", reuse_pct, conflict_pct))
    } else { (ClaimStatus::Partial, 65.0, format!("单维未达标: 复用率={:.1}%, 冲突率={:.1}%", reuse_pct, conflict_pct)) };
    verdict("C4_MEMORY_REUSE_AND_HEALTH", "记忆复用率与健康度", "沉淀记忆高频复用且低矛盾率",
        "复用 >= 30% 且冲突 <= 10% (>=3 活跃)", (total > 0).then_some(round2(reuse_pct)),
        format!("reuse={}/{} ({:.1}%), conflict={}/{} ({:.1}%)", accessed, total, reuse_pct, conflict, total, conflict_pct),
        total, st, score, gap, "执行 memory govern 归档僵尸记忆并消解冲突引用")
}

fn eval_c5_homeostasis(inputs: &EvalInputs) -> ClaimVerdict {
    let h = inputs.homeostasis_score;
    let (st, score, summary, gap) = match inputs.anti_entropy_score {
        Some(ae) => {
            let min_s = h.min(ae);
            let st = if h >= 85.0 && ae >= 85.0 { ClaimStatus::Pass } else if min_s >= 70.0 { ClaimStatus::Partial } else { ClaimStatus::Miss };
            let g = if st == ClaimStatus::Pass { "达标".to_string() } else { format!("最低维得分 {:.1} < 85", min_s) };
            (st, (h + ae) / 2.0, format!("稳态={:.1}, 抗熵增={:.1}", h, ae), g)
        }
        None => {
            let st = if h >= 85.0 { ClaimStatus::Pass } else if h >= 70.0 { ClaimStatus::Partial } else { ClaimStatus::Miss };
            (st, h, format!("稳态={:.1} (抗熵增跳过)", h), "仅评估稳态（轻量模式未执行抗熵增扫描）".to_string())
        }
    };
    verdict("C5_HOMEOSTASIS_AND_ANTI_ENTROPY", "本体稳态与抗熵增", "宿主元信息持续自愈并维持高健康分",
        "稳态 >= 85 且抗熵增 >= 85", Some(round2(score)), summary,
        if inputs.anti_entropy_score.is_some() { 2 } else { 1 }, st, score, gap,
        "运行 anti_entropy repair 或 homeostasis heal 消除低分项")
}

fn eval_c6_benchmark(inputs: &EvalInputs) -> ClaimVerdict {
    let Some(run) = inputs.benchmark_runs.iter().find(|r| r.suite_name == "full") else {
        return verdict("C6_BENCHMARK_SLA_INTEGRITY", "基准测试 SLA 完整性",
            "full 基准套件通过 SLA 且 Token 节省 >= 90%", "sla_passed=true 且 savings >= 90%",
            None, "尚无 full 基准运行记录".to_string(), 0, ClaimStatus::InsufficientData, 0.0,
            "缺失 full suite 基准基线".to_string(), "运行 `agent-body bench run --suite full` 建立基线");
    };
    let (st, score, gap) = if run.sla_passed && run.overall_token_savings_pct >= 90.0 {
        (ClaimStatus::Pass, (90.0 + (run.overall_token_savings_pct - 90.0).clamp(0.0, 10.0)).clamp(90.0, 100.0), "达标".to_string())
    } else if run.sla_passed {
        (ClaimStatus::Partial, (60.0 + run.overall_token_savings_pct / 90.0 * 20.0).clamp(55.0, 79.0), format!("节省 {:.1}% < 90%", run.overall_token_savings_pct))
    } else { (ClaimStatus::Miss, 30.0, "最近一次 full 基准未通过 SLA".to_string()) };
    verdict("C6_BENCHMARK_SLA_INTEGRITY", "基准测试 SLA 完整性",
        "full 基准套件通过 SLA 且 Token 节省 >= 90%", "sla_passed=true 且 savings >= 90%",
        Some(round2(run.overall_token_savings_pct)),
        format!("run={}, sla={}, savings={:.1}%", run.run_id, run.sla_passed, run.overall_token_savings_pct),
        1, st, score, gap, "检查 benchmark 退化工作负载并修复回归")
}

fn eval_c7_ab_shadow(inputs: &EvalInputs) -> ClaimVerdict {
    let ab: Vec<&AuditEventRecord> = inputs.audit_events.iter().filter(|e| e.category == "ab_shadow").collect();
    let total = ab.len();
    let ok = ab.iter().filter(|e| e.outcome == "success").count();
    let rate = if total > 0 { ok as f64 / total as f64 * 100.0 } else { 0.0 };
    let (st, score, gap) = if total < 20 { (ClaimStatus::InsufficientData, 0.0, format!("Shadow A/B 样本 {}/20 不足，拒绝伪置信", total)) }
    else if rate >= 95.0 { (ClaimStatus::Pass, (85.0 + (rate - 95.0) * 3.0).clamp(85.0, 100.0), "达标".to_string()) }
    else if rate >= 80.0 { (ClaimStatus::Partial, (55.0 + (rate - 80.0) / 15.0 * 24.0).clamp(55.0, 79.0), format!("非回归率 {:.1}% < 95%", rate)) }
    else { (ClaimStatus::Miss, (rate / 80.0 * 49.0).clamp(0.0, 49.0), format!("非回归率仅 {:.1}%", rate)) };
    verdict("C7_SHADOW_AB_FALSIFICATION", "Shadow A/B 证伪护栏", "线上 Shadow A/B 非回归率 >= 95%",
        ">= 95% (>=20 样本)", (total > 0).then_some(round2(rate)),
        format!("success={}/{} ({:.1}%)", ok, total, rate), total, st, score, gap, "扩大 Shadow A/B 采样并核查差异样本")
}

fn eval_c8_runtime(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut web_n, mut web_f, mut daemon_n, mut daemon_us, mut guard_n, mut guard_b) = (0usize, 0usize, 0usize, 0i64, 0usize, 0usize);
    for ev in &inputs.audit_events {
        match ev.category.as_str() {
            "web_api" => { web_n += 1; if matches!(ev.outcome.as_str(), "failed" | "error") { web_f += 1; } }
            "daemon_cycle" => { daemon_n += 1; daemon_us = daemon_us.saturating_add(ev.elapsed_us.max(0)); }
            "hook_pre_guard" => { guard_n += 1; if ev.outcome == "blocked" { guard_b += 1; } }
            _ => {}
        }
    }
    let total = web_n + daemon_n;
    let web_fail_pct = if web_n > 0 { web_f as f64 / web_n as f64 * 100.0 } else { 0.0 };
    let daemon_ms = if daemon_n > 0 { daemon_us as f64 / daemon_n as f64 / 1000.0 } else { 0.0 };
    let severe = (web_n > 0 && web_fail_pct > 5.0) || (daemon_n > 0 && daemon_ms > 15_000.0);
    let (st, score, gap) = if total == 0 { (ClaimStatus::InsufficientData, 0.0, "无 web_api 或 daemon_cycle 事件".to_string()) }
    else if severe { (ClaimStatus::Miss, 35.0, format!("严重越界: web_fail={:.1}%, daemon_avg={:.0}ms", web_fail_pct, daemon_ms)) }
    else if total < 5 { (ClaimStatus::InsufficientData, 0.0, format!("样本 {}/5 不足", total)) }
    else if (web_n == 0 || web_fail_pct <= 2.0) && (daemon_n == 0 || daemon_ms <= 10_000.0) {
        (ClaimStatus::Pass, (95.0 - web_fail_pct * 2.0 - daemon_ms / 10_000.0 * 5.0).clamp(85.0, 100.0), "达标".to_string())
    } else { (ClaimStatus::Partial, 68.0, format!("单维越界: web_fail={:.1}%, daemon_avg={:.0}ms", web_fail_pct, daemon_ms)) };
    verdict("C8_RUNTIME_LATENCY_AND_RELIABILITY", "运行时延迟与可靠性",
        "Web API 失败率 <= 2% 且守护巡检平均耗时 <= 10s", "web_fail <= 2%, daemon_avg <= 10000ms",
        (total > 0).then_some(round2(if web_n > 0 { web_fail_pct } else { daemon_ms })),
        format!("web={}/{} ({:.1}% fail), daemon={} (avg {:.0}ms), pre_guard_block={}/{}", web_f, web_n, web_fail_pct, daemon_n, daemon_ms, guard_b, guard_n),
        total, st, score, gap, "排查高频失败 Web 端点及慢巡检子步骤")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditEventInput, AuditLogger};
    use crate::storage::models::EffectivenessLedgerRecord;
    use serde_json::Value;

    fn add_audit(storage: &Storage, category: &str, action: &str, target: &str, outcome: &str, elapsed_us: i64, delta: Value) {
        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::out_of_agent("agent_session", "claude", category, action)
                .with_target("tool", target)
                .with_outcome(outcome)
                .with_elapsed_us(elapsed_us)
                .with_delta(delta),
        );
    }

    fn mk_mem(id: &str, access_count: i64, conflict: bool) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(), memory_type: "experience".to_string(), content: format!("memory {id}"),
            summary: None, source_agent: Some("claude".to_string()), source_session: None,
            tags: vec![], weight: 1.0, pinned: false, status: "active".to_string(), embedding: vec![],
            provenance: "test".to_string(), confidence: 0.8, trust_level: "high".to_string(),
            expires_at: None, last_verified_at: None,
            contradiction_refs: if conflict { vec!["mem-other".to_string()] } else { vec![] },
            access_count, last_accessed_at: None, demote_count: 0, demote_reason: None, demoted_at: None,
        }
    }

    #[test]
    fn test_healthy_fixture_passes_core_claims() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        for i in 0..6 {
            storage.provider().insert_effectiveness_event(&EffectivenessLedgerRecord {
                event_id: format!("eff-{i}"), session_id: "s-1".to_string(), source_channel: "mcp".to_string(),
                tool_or_action: "body_brief".to_string(), provenance_rule: "brief_compact".to_string(),
                baseline_tokens: 1000, body_tokens: 200, tokens_saved: 800, baseline_rounds: 3,
                body_rounds: 1, rounds_saved: 2, hazard_intercepted: 0, noise_blocked: 0,
                elapsed_us: 1200, evidence_summary: "ok".to_string(), created_at: Utc::now().to_rfc3339(),
            })?;
            add_audit(&storage, "hook_post_recovery", "run_command", "cargo", "recovered", 1000, serde_json::json!({}));
            add_audit(&storage, "web_api", "GET", "/api/status", "success", 5000, serde_json::json!({}));
            storage.insert_memory(&mk_mem(&format!("mem-{i}"), 3, false))?;
        }
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        assert_eq!(report.claims.iter().find(|c| c.id == "C2_AOPCC_RECOVERY_RATE").expect("c2").status, ClaimStatus::Pass);
        assert_eq!(report.claims.iter().find(|c| c.id == "C4_MEMORY_REUSE_AND_HEALTH").expect("c4").status, ClaimStatus::Pass);
        assert_eq!(report.claims.iter().find(|c| c.id == "C8_RUNTIME_LATENCY_AND_RELIABILITY").expect("c8").status, ClaimStatus::Pass);
        Ok(())
    }

    #[test]
    fn test_degraded_fixture_clusters_and_snapshot_trend() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        for _ in 0..5 {
            add_audit(&storage, "hook_post_recovery", "edit_file", "src/main.rs", "failed", 800,
                serde_json::json!({ "error": "target not found: no edits applied" }));
        }
        add_audit(&storage, "hook_post_recovery", "run_command", "cargo", "recovered", 900, serde_json::json!({}));
        for i in 0..5 { storage.insert_memory(&mk_mem(&format!("cold-{i}"), 0, true))?; }
        for _ in 0..3 { add_audit(&storage, "ab_shadow", "compare", "brief", "success", 300, serde_json::json!({})); }

        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        assert_eq!(report.claims.iter().find(|c| c.id == "C2_AOPCC_RECOVERY_RATE").expect("c2").status, ClaimStatus::Miss);
        assert_eq!(report.claims.iter().find(|c| c.id == "C4_MEMORY_REUSE_AND_HEALTH").expect("c4").status, ClaimStatus::Miss);
        assert_eq!(report.claims.iter().find(|c| c.id == "C7_SHADOW_AB_FALSIFICATION").expect("c7").status, ClaimStatus::InsufficientData);
        assert!(report.missing_capability_clusters.iter().any(|cl| cl.action == "edit_file" && cl.signature == "edit_file_target_mismatch" && cl.count == 5));

        let id1 = ProductEvolutionEngine::save_snapshot(&storage, &report)?;
        assert!(id1.starts_with("evo-snap-"));
        assert!(ProductEvolutionEngine::save_snapshot_if_stale(&storage, 3600)?.is_none());
        assert_eq!(ProductEvolutionEngine::list_snapshots(&storage, 5).len(), 1);

        let mut prev = ProductEvolutionEngine::list_snapshots(&storage, 1).remove(0);
        prev.overall_readiness_score = report.overall_readiness_score + 12.0;
        prev.recovery_rate_pct = Some(80.0);
        let delta = ProductEvolutionEngine::compute_trend_delta(&report, &prev);
        assert!(!delta.regressions.is_empty());
        assert!(delta.readiness_score_delta <= -10.0);
        Ok(())
    }
}
