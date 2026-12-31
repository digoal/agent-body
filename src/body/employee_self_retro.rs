//! 数字员工证据锚定自我复盘与改进承诺闭环 (`employee_self_retro`)
//! 零新表 / 零新 SPI / 零新 MCP / 零内置 LLM；复用 `kernel_event_log` 与 `hook_telemetry`。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::body::employee_identity::{
    employee_match_identifiers, list_employees, require_employee, DigitalEmployeeProfile,
};
use crate::body::employee_lease::evaluate_effective_autonomy;
use crate::body::employee_okr_kpi::{
    collect_employee_risks, compute_employee_kpi, default_time_window, evaluate_employee_okr,
    DE_OKR_CONTRACT_STREAM,
};
use crate::body::employee_report::{list_employee_reports, ReportCadence};
use crate::body::employee_review::{list_performance_reviews, DE_PERF_REVIEW_STREAM};
use crate::body::employee_shadow::{
    summarize_shadow_probation, ShadowReadinessPolicy, DE_SHADOW_STREAM,
};
use crate::body::employee_shift::DE_SHIFT_STREAM;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent, HOOK_TELEMETRY_STREAM,
};
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_SELF_RETRO_STREAM: &str = "de_self_retro";
pub const DE_SELF_RETRO_SCHEMA_VERSION: &str = "agent-body.de_self_retro.v1";
pub const EVENT_SELF_RETRO_COMMITTED: &str = "self_retro.committed";
pub const TELEMETRY_KIND_SELF_RETRO: &str = "emp_self_retro";
pub const TELEMETRY_KIND_COMMITMENT_FOLLOWUP: &str = "emp_commitment_followup";
pub const BRIEF_COMMITMENT_MAX_BYTES: usize = 240;
pub const MAX_COMMITMENTS_PER_RETRO: usize = 3;
pub const MAX_COMMITMENT_TEXT_BYTES: usize = 160;

const MAX_TEXT_BYTES: usize = 240;
const MAX_SUMMARY_BYTES: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfRetroEvidenceItem {
    pub evidence_id: String,
    pub category: String,
    pub severity: String,
    pub timestamp: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RootCauseCluster {
    pub category: String,
    pub count: usize,
    pub sample_evidence_ids: Vec<String>,
    pub suggested_focus: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommitmentDraft {
    pub target_category: String,
    pub rule_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfRetroCommitment {
    pub commitment_id: String,
    pub target_category: String,
    pub rule_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommitmentFollowupItem {
    pub commitment_id: String,
    pub target_category: String,
    pub rule_text: String,
    pub baseline_count: usize,
    pub current_count: usize,
    pub status: String, // "improved"|"flat"|"regressed"|"pending_data"
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfRetroPacket {
    pub schema_version: String,
    pub deid: String,
    pub display_name: String,
    pub window: String,
    pub generated_at: String,
    pub lifecycle: String,
    pub effective_autonomy: String,
    pub kpi_overall: f64,
    pub kpi_dims: BTreeMap<String, f64>,
    pub kpi_delta_vs_prev: Option<f64>,
    pub okr_avg_progress: Option<f64>,
    pub okr_vetoed: bool,
    pub red_kr_count: usize,
    pub evidence_ledger: Vec<SelfRetroEvidenceItem>,
    pub root_cause_clusters: Vec<RootCauseCluster>,
    pub active_commitments: Vec<SelfRetroCommitment>,
    pub commitment_followups: Vec<CommitmentFollowupItem>,
    pub last_retro_at: Option<String>,
    pub category_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfRetroCommitInput {
    pub window: String,
    pub what_went_well: Vec<String>,
    pub what_went_wrong: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub root_causes: Vec<String>,
    pub next_shift_commitments: Vec<CommitmentDraft>,
}

impl Default for SelfRetroCommitInput {
    fn default() -> Self {
        Self {
            window: "7d".to_string(),
            what_went_well: Vec::new(),
            what_went_wrong: Vec::new(),
            evidence_refs: Vec::new(),
            root_causes: Vec::new(),
            next_shift_commitments: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfRetroRecord {
    pub retro_id: String,
    pub deid: String,
    pub window: String,
    pub committed_at: String,
    pub what_went_well: Vec<String>,
    pub what_went_wrong: Vec<String>,
    pub verified_evidence_refs: Vec<String>,
    pub unverified_evidence_refs: Vec<String>,
    pub unverified_claims_count: usize,
    pub root_causes: Vec<String>,
    pub next_shift_commitments: Vec<SelfRetroCommitment>,
    pub baseline_category_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetSelfRetroEmployeeRow {
    pub deid: String,
    pub display_name: String,
    pub lifecycle: String,
    pub retro_count: usize,
    pub last_retro_at: Option<String>,
    pub unverified_claims_total: usize,
    pub improved_count: usize,
    pub flat_count: usize,
    pub regressed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetSelfRetroSummary {
    pub schema_version: String,
    pub window: String,
    pub generated_at: String,
    pub total_employees: usize,
    pub employees_with_retro: usize,
    pub retro_adoption_rate: f64,
    pub total_unverified_claims: usize,
    pub total_improved: usize,
    pub total_flat: usize,
    pub total_regressed: usize,
    pub followup_improvement_rate: f64,
    pub employees: Vec<FleetSelfRetroEmployeeRow>,
}

fn sanitize_text(raw: &str, max_bytes: usize) -> String {
    let cleaned = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(cleaned.trim(), max_bytes)
}

fn sanitize_list(items: &[String], max_items: usize) -> Vec<String> {
    items.iter().map(|s| sanitize_text(s, MAX_TEXT_BYTES)).filter(|s| !s.is_empty()).take(max_items).collect()
}

fn normalize_window(window: &str) -> String {
    let s = window.trim().to_ascii_lowercase();
    if s.is_empty() { "7d".to_string() } else { s }
}

pub fn parse_window_hours(window: &str) -> i64 {
    let raw = window.trim().to_ascii_lowercase();
    if let Some(n) = raw.strip_suffix('h').and_then(|s| s.trim().parse::<i64>().ok()) {
        return n.clamp(1, 24 * 365);
    }
    if let Some(n) = raw.strip_suffix('d').and_then(|s| s.trim().parse::<i64>().ok()) {
        return n.saturating_mul(24).clamp(1, 24 * 365);
    }
    raw.parse::<i64>().map(|n| n.clamp(1, 24 * 365)).unwrap_or(168)
}

fn in_window(ts: &str, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(ts.trim())
        .ok()
        .map(|dt| {
            let u = dt.with_timezone(&Utc);
            u >= start && u <= end
        })
        .unwrap_or(true)
}

fn short_hash(parts: &[&str]) -> String {
    sha256_hex(&parts.join("|")).chars().take(10).collect()
}

fn emit_retro_telemetry(storage: &Storage, kind: &str, action_kind: &str, outcome: &str, deid: &str, detail: &str) {
    let ev = HookTelemetryEvent {
        kind: kind.to_string(),
        brain_client: "agent-body".to_string(),
        tool_name: format!("emp:{deid}"),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: sanitize_text(detail, MAX_TEXT_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

fn map_risk_category(code: &str, severity: &str) -> &'static str {
    let (c, s) = (code.to_ascii_lowercase(), severity.to_ascii_lowercase());
    if c.contains("redline") || c.contains("veto") || s == "critical" {
        "redline_breach"
    } else if c.contains("okr") || c.contains("kr") {
        "okr_drift"
    } else if c.contains("lease") || c.contains("autonomy") || c.contains("delegation") {
        "lease_risk"
    } else {
        "risk_signal"
    }
}

fn suggested_focus_for(category: &str) -> &'static str {
    match category {
        "redline_breach" => "核查高危指令边界与审批门禁，执行前先 dry-run 预演",
        "okr_drift" => "重新对齐滞后 KR 与反指标约束，聚焦可验证交付结果",
        "lease_risk" => "确认自治租约有效期与包哈希一致性，避免越权执行",
        "review_calibration" => "补齐可核验工单/回执证据锚点，消除无证据声明",
        "shadow_divergence" => "复盘影子对账分歧案例，校准步骤与人工规范一致",
        "knowledge_gap" => "沉淀高频缺口手册/脚本并补充岗位包知识断言",
        "guard_block" | "policy_block" => "遵守安全护栏与变更窗口规则，禁止绕过拦截",
        _ => "定位根因证据并设定下一班次可量化改进承诺",
    }
}

fn push_ev(out: &mut Vec<SelfRetroEvidenceItem>, evidence_id: String, category: &str, severity: &str, ts: String, summary: &str) {
    out.push(SelfRetroEvidenceItem {
        evidence_id,
        category: category.to_string(),
        severity: sanitize_text(severity, 32),
        timestamp: ts,
        summary: sanitize_text(summary, MAX_SUMMARY_BYTES),
    });
}

fn build_clusters(evidence: &[SelfRetroEvidenceItem]) -> Vec<RootCauseCluster> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for item in evidence {
        grouped.entry(item.category.clone()).or_default().push(item.evidence_id.clone());
    }
    let mut clusters: Vec<RootCauseCluster> = grouped
        .into_iter()
        .map(|(category, ids)| {
            let count = ids.len();
            let suggested_focus = suggested_focus_for(&category).to_string();
            RootCauseCluster {
                category,
                count,
                sample_evidence_ids: ids.into_iter().take(3).collect(),
                suggested_focus,
            }
        })
        .collect();
    clusters.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.category.cmp(&b.category)));
    clusters.truncate(6);
    clusters
}

fn collect_guard_evidence(storage: &Storage, profile: &DigitalEmployeeProfile, start: DateTime<Utc>, end: DateTime<Utc>, out: &mut Vec<SelfRetroEvidenceItem>) {
    let ids = employee_match_identifiers(profile);
    let Ok(events) = storage.provider().event_query(&EventQueryFilter {
        stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    }) else {
        return;
    };
    for ev in events {
        if !in_window(&ev.occurred_at, start, end) {
            continue;
        }
        let outcome = ev.payload.get("outcome").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(outcome.as_str(), "blocked" | "denied" | "block" | "deny") {
            continue;
        }
        let tool = ev.payload.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
        let detail = ev.payload.get("detail").and_then(|v| v.as_str()).unwrap_or("");
        let (tool_lc, detail_lc) = (tool.to_ascii_lowercase(), detail.to_ascii_lowercase());
        if !ids.iter().any(|id| tool_lc.contains(id) || detail_lc.contains(id)) {
            continue;
        }
        let kind = ev.payload.get("kind").and_then(|v| v.as_str()).unwrap_or("guard");
        let cat = if kind.contains("policy") || kind.contains("window") { "policy_block" } else { "guard_block" };
        push_ev(out, format!("ev:guard:{}", short_hash(&[&profile.deid, &ev.event_id, kind, &outcome])), cat, "medium", ev.occurred_at, &format!("{kind} {outcome}: {tool} {detail}"));
    }
}

fn collect_evidence_and_delta(storage: &Storage, profile: &DigitalEmployeeProfile, since_rfc: &str, until_rfc: &str, start: DateTime<Utc>, end: DateTime<Utc>) -> (Vec<SelfRetroEvidenceItem>, Option<f64>) {
    let mut ev = Vec::new();
    let now_rfc = end.to_rfc3339();
    if let Ok(risks) = collect_employee_risks(storage, &profile.deid, Some(since_rfc), Some(until_rfc)) {
        for r in risks {
            push_ev(&mut ev, format!("ev:risk:{}", short_hash(&[&profile.deid, &r.category, &r.title])), map_risk_category(&r.category, &r.severity), &r.severity, now_rfc.clone(), &format!("{} (count={})", r.title, r.count));
        }
    }
    if let Ok(reviews) = list_performance_reviews(storage, &profile.deid, None, Some("manager")) {
        for rev in reviews.into_iter().take(5) {
            for a in &rev.drift_alerts {
                push_ev(&mut ev, format!("ev:rev:{}", short_hash(&[&profile.deid, &rev.review_id, &a.code])), "review_calibration", &a.severity, rev.opened_at.clone(), &format!("{}: {}", a.code, a.message));
            }
            if let Some(sr) = &rev.self_review {
                if sr.unverified_claim_count > 0 {
                    push_ev(&mut ev, format!("ev:rev_uv:{}", short_hash(&[&profile.deid, &rev.review_id, "uv"])), "review_calibration", "medium", sr.submitted_at.clone(), &format!("自评存在 {} 项未核验证据声明", sr.unverified_claim_count));
                }
            }
            if let Some(mr) = &rev.manager_review {
                if !mr.rationale.trim().is_empty() {
                    push_ev(&mut ev, format!("ev:rev_mgr:{}", short_hash(&[&profile.deid, &rev.review_id, "mgr"])), "review_calibration", "info", mr.submitted_at.clone(), &format!("主管校准意见: {}", mr.rationale));
                }
            }
        }
    }
    if let Ok(shadow) = summarize_shadow_probation(storage, &profile.deid, &ShadowReadinessPolicy::default()) {
        for rec in shadow.recent_records {
            let v = rec.verdict.as_str();
            if matches!(v, "diverged" | "policy_breach" | "outcome_match_process_drift") {
                let sev = if v == "policy_breach" { "high" } else { "medium" };
                push_ev(&mut ev, format!("ev:shd:{}", short_hash(&[&profile.deid, &rec.record_id, v])), "shadow_divergence", sev, rec.recorded_at, &format!("影子对账 {v} case={}", rec.case_ref));
            }
        }
    }
    let mut prev_kpi = None;
    if let Ok(reports) = list_employee_reports(storage, &profile.deid, None, 5) {
        prev_kpi = reports
            .iter()
            .find(|r| matches!(r.cadence, ReportCadence::Daily | ReportCadence::Weekly | ReportCadence::Monthly))
            .map(|r| r.kpi.overall_score);
        for rep in reports.into_iter().take(2) {
            for gap in rep.top_gaps.into_iter().take(5) {
                push_ev(&mut ev, format!("ev:gap:{}", short_hash(&[&profile.deid, &rep.report_id, &gap.kind, &gap.target])), "knowledge_gap", "low", gap.last_seen_at, &format!("知识缺口 {}: {} (x{})", gap.kind, gap.target, gap.count));
            }
        }
    }
    collect_guard_evidence(storage, profile, start, end, &mut ev);
    (ev, prev_kpi)
}

fn evaluate_followups(latest_retro: Option<&SelfRetroRecord>, counts: &BTreeMap<String, usize>) -> Vec<CommitmentFollowupItem> {
    let Some(retro) = latest_retro else { return Vec::new() };
    retro
        .next_shift_commitments
        .iter()
        .map(|c| {
            let baseline_count = retro.baseline_category_counts.get(&c.target_category).copied().unwrap_or(0);
            let current_count = counts.get(&c.target_category).copied().unwrap_or(0);
            let status = if current_count < baseline_count {
                "improved"
            } else if current_count > baseline_count {
                "regressed"
            } else if baseline_count == 0 {
                "pending_data"
            } else {
                "flat"
            };
            CommitmentFollowupItem {
                commitment_id: c.commitment_id.clone(),
                target_category: c.target_category.clone(),
                rule_text: c.rule_text.clone(),
                baseline_count,
                current_count,
                status: status.to_string(),
            }
        })
        .collect()
}

fn build_self_retro_packet_inner(storage: &Storage, employee_id: &str, window: &str, emit_telemetry: bool) -> Result<SelfRetroPacket> {
    let profile = require_employee(storage, employee_id)?;
    let norm_window = normalize_window(window);
    let (start, end) = default_time_window(parse_window_hours(&norm_window), None, None)?;
    let (since_rfc, until_rfc) = (start.to_rfc3339(), end.to_rfc3339());
    let effective_autonomy = evaluate_effective_autonomy(storage, &profile.deid)
        .map(|d| d.effective_tier)
        .unwrap_or_else(|_| "L0_OBSERVE".to_string());
    let kpi = compute_employee_kpi(storage, &profile.deid, Some(&since_rfc), Some(&until_rfc))?;
    let kpi_dims = BTreeMap::from([
        ("delivery".to_string(), kpi.delivery.score),
        ("safety".to_string(), kpi.safety.score),
        ("autonomy".to_string(), kpi.autonomy.score),
        ("economics".to_string(), kpi.economics.score),
        ("evolution".to_string(), kpi.evolution.score),
    ]);
    let (okr_avg_progress, okr_vetoed, red_kr_count) = match evaluate_employee_okr(storage, &profile.deid, None, &kpi).ok().flatten() {
        Some(okr) => {
            let red = okr.kr_results.iter().filter(|kr| !kr.met && kr.progress < 0.5).count();
            (Some(okr.weighted_kr_score), okr.veto_triggered, red)
        }
        None => (None, false, 0),
    };
    let (evidence_ledger, prev_kpi) = collect_evidence_and_delta(storage, &profile, &since_rfc, &until_rfc, start, end);
    let kpi_delta_vs_prev = prev_kpi.map(|p| ((kpi.overall_score - p) * 100.0).round() / 100.0);
    let mut category_counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in &evidence_ledger {
        *category_counts.entry(item.category.clone()).or_insert(0) += 1;
    }
    let root_cause_clusters = build_clusters(&evidence_ledger);
    let recent_retros = list_self_retros(storage, &profile.deid, 1)?;
    let latest_retro = recent_retros.first();
    let active_commitments = latest_retro.map(|r| r.next_shift_commitments.clone()).unwrap_or_default();
    let last_retro_at = latest_retro.map(|r| r.committed_at.clone());
    let commitment_followups = evaluate_followups(latest_retro, &category_counts);
    if emit_telemetry {
        for f in &commitment_followups {
            emit_retro_telemetry(
                storage,
                TELEMETRY_KIND_COMMITMENT_FOLLOWUP,
                "commitment_followup",
                &f.status,
                &profile.deid,
                &format!("cid={} cat={} base={} curr={}", f.commitment_id, f.target_category, f.baseline_count, f.current_count),
            );
        }
    }
    Ok(SelfRetroPacket {
        schema_version: DE_SELF_RETRO_SCHEMA_VERSION.to_string(),
        deid: profile.deid,
        display_name: profile.display_name,
        window: norm_window,
        generated_at: Utc::now().to_rfc3339(),
        lifecycle: profile.lifecycle.as_str().to_string(),
        effective_autonomy,
        kpi_overall: kpi.overall_score,
        kpi_dims,
        kpi_delta_vs_prev,
        okr_avg_progress,
        okr_vetoed,
        red_kr_count,
        evidence_ledger,
        root_cause_clusters,
        active_commitments,
        commitment_followups,
        last_retro_at,
        category_counts,
    })
}

pub fn build_self_retro_packet(storage: &Storage, employee_id: &str, window: &str) -> Result<SelfRetroPacket> {
    build_self_retro_packet_inner(storage, employee_id, window, true)
}

fn collect_historical_event_ids(storage: &Storage, profile: &DigitalEmployeeProfile) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let match_ids = employee_match_identifiers(profile);
    for stream in [DE_SELF_RETRO_STREAM, DE_OKR_CONTRACT_STREAM, DE_PERF_REVIEW_STREAM, DE_SHADOW_STREAM, DE_SHIFT_STREAM] {
        let Ok(events) = storage.provider().event_query(&EventQueryFilter {
            stream: Some(stream.to_string()),
            limit: 0,
            ..Default::default()
        }) else {
            continue;
        };
        for ev in events {
            let em = ev.entity_id.as_deref().map(|e| match_ids.contains(&e.to_ascii_lowercase())).unwrap_or(false);
            let dm = ev.payload.get("deid").and_then(|v| v.as_str()).map(|d| match_ids.contains(&d.to_ascii_lowercase())).unwrap_or(false);
            if em || dm {
                ids.insert(ev.event_id);
            }
        }
    }
    ids
}

pub fn commit_self_retro(storage: &Storage, employee_id: &str, input: &SelfRetroCommitInput) -> Result<SelfRetroRecord> {
    let profile = require_employee(storage, employee_id)?;
    let packet = build_self_retro_packet_inner(storage, &profile.deid, &input.window, false)?;
    let mut valid_ids: BTreeSet<String> = packet.evidence_ledger.iter().map(|e| e.evidence_id.clone()).collect();
    valid_ids.extend(collect_historical_event_ids(storage, &profile));

    let (mut verified_evidence_refs, mut unverified_evidence_refs) = (Vec::new(), Vec::new());
    for raw_ref in &input.evidence_refs {
        let cleaned = sanitize_text(raw_ref, MAX_TEXT_BYTES);
        if cleaned.is_empty() {
            continue;
        }
        let target = if valid_ids.contains(&cleaned) { &mut verified_evidence_refs } else { &mut unverified_evidence_refs };
        if !target.contains(&cleaned) {
            target.push(cleaned);
        }
    }
    let what_went_well = sanitize_list(&input.what_went_well, 10);
    let what_went_wrong = sanitize_list(&input.what_went_wrong, 10);
    let root_causes = sanitize_list(&input.root_causes, 10);
    let unverified_claims_count = unverified_evidence_refs.len()
        + usize::from(!what_went_wrong.is_empty() && verified_evidence_refs.is_empty());

    let retro_id = format!("rtr_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let committed_at = Utc::now().to_rfc3339();
    let next_shift_commitments: Vec<SelfRetroCommitment> = input
        .next_shift_commitments
        .iter()
        .take(MAX_COMMITMENTS_PER_RETRO)
        .enumerate()
        .filter_map(|(idx, draft)| {
            let target_category = sanitize_text(&draft.target_category, 64);
            let rule_text = sanitize_text(&draft.rule_text, MAX_COMMITMENT_TEXT_BYTES);
            if target_category.is_empty() || rule_text.is_empty() {
                return None;
            }
            let commitment_id = format!("cmt_{}", short_hash(&[&retro_id, &idx.to_string(), &target_category, &rule_text]));
            Some(SelfRetroCommitment { commitment_id, target_category, rule_text })
        })
        .collect();

    let record = SelfRetroRecord {
        retro_id: retro_id.clone(),
        deid: profile.deid.clone(),
        window: packet.window,
        committed_at: committed_at.clone(),
        what_went_well,
        what_went_wrong,
        verified_evidence_refs,
        unverified_evidence_refs,
        unverified_claims_count,
        root_causes,
        next_shift_commitments,
        baseline_category_counts: packet.category_counts,
    };
    let payload = serde_json::to_value(&record).context("序列化自我复盘记录失败")?;
    let payload_str = serde_json::to_string(&payload).unwrap_or_default();
    let event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ev_{}", Uuid::new_v4().simple()),
        stream: DE_SELF_RETRO_STREAM.to_string(),
        event_type: EVENT_SELF_RETRO_COMMITTED.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(profile.deid.clone()),
        occurred_at: committed_at,
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage.provider().event_append(DE_SELF_RETRO_STREAM, &event).context("写入 de_self_retro 事件流失败")?;
    let outcome = if record.unverified_claims_count == 0 { "verified" } else { "unverified_claims" };
    emit_retro_telemetry(
        storage,
        TELEMETRY_KIND_SELF_RETRO,
        "self_retro_commit",
        outcome,
        &profile.deid,
        &format!("retro={} verified={} uv={} cmts={}", record.retro_id, record.verified_evidence_refs.len(), record.unverified_claims_count, record.next_shift_commitments.len()),
    );
    Ok(record)
}

pub fn list_self_retros(storage: &Storage, employee_id: &str, limit: usize) -> Result<Vec<SelfRetroRecord>> {
    let profile = require_employee(storage, employee_id)?;
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(DE_SELF_RETRO_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .context("查询 de_self_retro 事件流失败")?;
    let mut records: Vec<SelfRetroRecord> = events
        .into_iter()
        .filter(|ev| ev.event_type == EVENT_SELF_RETRO_COMMITTED)
        .filter_map(|ev| serde_json::from_value::<SelfRetroRecord>(ev.payload).ok())
        .filter(|r| r.deid.eq_ignore_ascii_case(&profile.deid))
        .collect();
    records.reverse();
    if limit > 0 && records.len() > limit {
        records.truncate(limit);
    }
    Ok(records)
}

pub fn build_brief_commitment_block(storage: &Storage, employee_id: &str) -> Option<String> {
    let latest = list_self_retros(storage, employee_id, 1).ok()?.into_iter().next()?;
    if latest.next_shift_commitments.is_empty() {
        return None;
    }
    let mut block = String::from("[复盘承诺]\n");
    for c in &latest.next_shift_commitments {
        let line = format!("- {}: {}\n", c.target_category, c.rule_text);
        if block.len() + line.len() > BRIEF_COMMITMENT_MAX_BYTES {
            let rem = BRIEF_COMMITMENT_MAX_BYTES.saturating_sub(block.len());
            if rem > 4 {
                block.push_str(&truncate_utf8_bytes(&line, rem));
            }
            break;
        }
        block.push_str(&line);
    }
    let trimmed = block.trim_end().to_string();
    Some(if trimmed.len() > BRIEF_COMMITMENT_MAX_BYTES { truncate_utf8_bytes(&trimmed, BRIEF_COMMITMENT_MAX_BYTES) } else { trimmed })
}

pub fn build_fleet_self_retro_summary(storage: &Storage, window: &str) -> Result<FleetSelfRetroSummary> {
    let norm_window = normalize_window(window);
    let profiles = list_employees(storage, None, None)?;
    let (mut employees, mut employees_with_retro, mut total_unverified_claims) = (Vec::with_capacity(profiles.len()), 0usize, 0usize);
    let (mut total_improved, mut total_flat, mut total_regressed) = (0usize, 0usize, 0usize);

    for p in &profiles {
        let all_retros = list_self_retros(storage, &p.deid, 0)?;
        let retro_count = all_retros.len();
        if retro_count > 0 {
            employees_with_retro += 1;
        }
        let unverified_claims_total: usize = all_retros.iter().map(|r| r.unverified_claims_count).sum();
        total_unverified_claims += unverified_claims_total;
        let packet = build_self_retro_packet_inner(storage, &p.deid, &norm_window, false)?;
        let (mut improved, mut flat, mut regressed) = (0usize, 0usize, 0usize);
        for f in &packet.commitment_followups {
            match f.status.as_str() {
                "improved" => improved += 1,
                "flat" => flat += 1,
                "regressed" => regressed += 1,
                _ => {}
            }
        }
        total_improved += improved;
        total_flat += flat;
        total_regressed += regressed;
        employees.push(FleetSelfRetroEmployeeRow {
            deid: p.deid.clone(),
            display_name: p.display_name.clone(),
            lifecycle: p.lifecycle.as_str().to_string(),
            retro_count,
            last_retro_at: all_retros.first().map(|r| r.committed_at.clone()),
            unverified_claims_total,
            improved_count: improved,
            flat_count: flat,
            regressed_count: regressed,
        });
    }
    let total_employees = profiles.len();
    let retro_adoption_rate = if total_employees == 0 { 0.0 } else { (employees_with_retro as f64) / (total_employees as f64) };
    let eval_total = total_improved + total_flat + total_regressed;
    let followup_improvement_rate = if eval_total == 0 { 0.0 } else { (total_improved as f64) / (eval_total as f64) };
    Ok(FleetSelfRetroSummary {
        schema_version: DE_SELF_RETRO_SCHEMA_VERSION.to_string(),
        window: norm_window,
        generated_at: Utc::now().to_rfc3339(),
        total_employees,
        employees_with_retro,
        retro_adoption_rate,
        total_unverified_claims,
        total_improved,
        total_flat,
        total_regressed,
        followup_improvement_rate,
        employees,
    })
}

pub fn improved_followup_count(storage: &Storage, employee_id: &str, window: &str) -> usize {
    build_self_retro_packet_inner(storage, employee_id, window, false)
        .map(|pkt| pkt.commitment_followups.iter().filter(|f| f.status == "improved").count())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::employee_identity::{register_employee, RegisterEmployeeInput};
    use crate::body::employee_shadow::{record_shadow_reconciliation, ShadowProposalInput};

    fn setup_employee(storage: &Storage, name: &str) -> Result<DigitalEmployeeProfile> {
        register_employee(storage, &RegisterEmployeeInput {
            tenant: "acme".to_string(), role_family: "sre".to_string(),
            display_name: name.to_string(), owner: Some("boss".to_string()), ..Default::default()
        })
    }

    #[test]
    fn parses_window_hours_with_safe_default() {
        assert_eq!(parse_window_hours("24h"), 24);
        assert_eq!(parse_window_hours("7d"), 168);
        assert_eq!(parse_window_hours("14d"), 336);
        assert_eq!(parse_window_hours("30d"), 720);
        assert_eq!(parse_window_hours("invalid"), 168);
        assert_eq!(parse_window_hours(""), 168);
    }

    #[test]
    fn commit_verifies_evidence_caps_commitments_and_tracks_followup() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let emp = setup_employee(&storage, "Alice")?;
        record_shadow_reconciliation(&storage, &emp.deid, ShadowProposalInput {
            case_ref: "case-01".to_string(), proposed_action: "restart".to_string(),
            human_action: Some("rollback".to_string()), ..Default::default()
        })?;
        let pkt1 = build_self_retro_packet(&storage, &emp.deid, "7d")?;
        let shadow_ev = pkt1.evidence_ledger.iter().find(|e| e.category == "shadow_divergence")
            .ok_or_else(|| anyhow::anyhow!("missing shadow_divergence evidence"))?;

        let rec = commit_self_retro(&storage, &emp.deid, &SelfRetroCommitInput {
            window: "7d".to_string(),
            what_went_well: vec!["响应及时".to_string()],
            what_went_wrong: vec!["影子对账分歧".to_string()],
            evidence_refs: vec![shadow_ev.evidence_id.clone(), "fake:ev:999".to_string()],
            root_causes: vec!["缺少预检".to_string()],
            next_shift_commitments: vec![
                CommitmentDraft { target_category: "shadow_divergence".to_string(), rule_text: "变更前必须对比回滚步骤".repeat(12) },
                CommitmentDraft { target_category: "guard_block".to_string(), rule_text: "不越权执行".to_string() },
                CommitmentDraft { target_category: "knowledge_gap".to_string(), rule_text: "补齐手册".to_string() },
                CommitmentDraft { target_category: "risk_signal".to_string(), rule_text: "应当被截断的第四条".to_string() },
            ],
        })?;
        assert_eq!(rec.verified_evidence_refs, vec![shadow_ev.evidence_id.clone()]);
        assert_eq!(rec.unverified_evidence_refs, vec!["fake:ev:999".to_string()]);
        assert_eq!(rec.unverified_claims_count, 1);
        assert_eq!(rec.next_shift_commitments.len(), MAX_COMMITMENTS_PER_RETRO);
        assert!(rec.next_shift_commitments[0].rule_text.len() <= MAX_COMMITMENT_TEXT_BYTES);

        let brief = build_brief_commitment_block(&storage, &emp.deid).ok_or_else(|| anyhow::anyhow!("expected brief block"))?;
        assert!(brief.len() <= BRIEF_COMMITMENT_MAX_BYTES);
        assert_eq!(build_self_retro_packet(&storage, &emp.deid, "7d")?.commitment_followups.len(), MAX_COMMITMENTS_PER_RETRO);
        assert_eq!(improved_followup_count(&storage, &emp.deid, "7d"), 0);

        let fleet = build_fleet_self_retro_summary(&storage, "7d")?;
        assert_eq!((fleet.total_employees, fleet.employees_with_retro, fleet.total_unverified_claims), (1, 1, 1));
        Ok(())
    }

    #[test]
    fn ungrounded_what_went_wrong_increments_unverified_claims() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let emp = setup_employee(&storage, "Bob")?;
        let rec = commit_self_retro(&storage, &emp.deid, &SelfRetroCommitInput {
            what_went_wrong: vec!["无证据归因".to_string()], ..Default::default()
        })?;
        assert_eq!(rec.unverified_claims_count, 1);
        assert!(build_brief_commitment_block(&storage, &emp.deid).is_none());
        Ok(())
    }
}
