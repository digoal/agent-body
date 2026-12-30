//! RFC 34: 目标导向 & 结果导向的数字员工三位一体绩效考评与校准引擎 (`employee_review`)
//!
//! 严守零膨胀与脑体分离红线：
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零内置 LLM Token；
//! - 复用 `kernel_event_log(stream = "de_perf_review")` 持久化全周期不可变考评事件；
//! - 证据锚定自评（核验 `receipt_id` / `kr_id`，无证据声明标 `unverified_claim`）；
//! - 交互门控盲评横评（严禁自吹、必选合作案例编号、4 维结果 Rubric、定级前盲评掩码）；
//! - 主管评与三方校准（绝对结果基线无强行 271、偏差雷达告警、红线/反指标 Fail-Closed 封顶、HITL 治理提案）。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::body::approval::{canonical_payload_sha256, request_approval, ApprovalQueueInput};
use crate::body::employee_identity::{
    emit_employee_telemetry, employee_match_identifiers, require_employee, DigitalEmployeeProfile,
};
pub use crate::body::employee_review_calibration::{
    compute_fleet_calibration, FleetCalibrationRow, FleetCalibrationSummary,
};
use crate::body::employee_review_calibration::{
    build_governance_action_plan, compute_drift_alerts,
};
use crate::body::employee_okr_kpi::{
    compute_employee_kpi, default_time_window, evaluate_employee_okr,
};
use crate::body::work_receipt::list_work_receipts;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_PERF_REVIEW_STREAM: &str = "de_perf_review";
pub const DE_PERF_REVIEW_SCHEMA_VERSION: &str = "agent-body.de_perf_review.v1";

pub const EVENT_REVIEW_OPENED: &str = "review.opened";
pub const EVENT_REVIEW_SELF: &str = "review.self_submitted";
pub const EVENT_REVIEW_PEER: &str = "review.peer_submitted";
pub const EVENT_REVIEW_MANAGER: &str = "review.manager_submitted";

const MAX_TEXT_BYTES: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReviewGrade {
    S,
    A,
    B,
    C,
    D,
}

impl ReviewGrade {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::S => "S",
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "S" => Ok(Self::S),
            "A" => Ok(Self::A),
            "B" => Ok(Self::B),
            "C" => Ok(Self::C),
            "D" => Ok(Self::D),
            other => bail!("无效的考评等级 '{other}'，合法值: S | A | B | C | D"),
        }
    }

    pub fn score_100(self) -> f64 {
        match self {
            Self::S => 95.0,
            Self::A => 85.0,
            Self::B => 75.0,
            Self::C => 60.0,
            Self::D => 40.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCycleKind {
    Monthly,
    Quarterly,
    ProbationEnd,
}

impl ReviewCycleKind {
    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "monthly" | "month" => Ok(Self::Monthly),
            "quarterly" | "quarter" => Ok(Self::Quarterly),
            "probation_end" | "probation" => Ok(Self::ProbationEnd),
            other => bail!("无效的考评类型 '{other}'，合法值: monthly | quarterly | probation_end"),
        }
    }

    pub fn default_hours(self) -> i64 {
        match self {
            Self::Monthly => 24 * 30,
            Self::Quarterly => 24 * 90,
            Self::ProbationEnd => 24 * 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Open,
    SelfSubmitted,
    PeerCollecting,
    ManagerReviewed,
    Finalized,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrozenEvidenceSnapshot {
    pub window_start: String,
    pub window_end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_weighted_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_verdict: Option<String>,
    pub veto_triggered: bool,
    pub kpi_overall_score: f64,
    pub delivery_score: f64,
    pub safety_score: f64,
    pub autonomy_score: f64,
    pub economics_score: f64,
    pub evolution_score: f64,
    pub closed_tickets: usize,
    pub first_pass_rate: f64,
    pub redline_breaches: usize,
    pub objective_outcome_score: f64,
    #[serde(default)]
    pub valid_receipt_ids: Vec<String>,
    #[serde(default)]
    pub valid_kr_ids: Vec<String>,
    pub evidence_sha256: String,
    pub frozen_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeClaim {
    pub summary: String,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub verification_note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfReviewRecord {
    pub submitted_by: String,
    pub proposed_grade: ReviewGrade,
    #[serde(default)]
    pub claims: Vec<OutcomeClaim>,
    pub verified_claim_count: usize,
    pub unverified_claim_count: usize,
    #[serde(default)]
    pub missed_targets_rca: String,
    #[serde(default)]
    pub fde_support_requests: Vec<String>,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerReviewRecord {
    pub reviewer_id: String,
    pub reviewer_role: String,
    pub evidence_case_ref: String,
    pub outcome_accuracy: f64,
    pub sla_reliability: f64,
    pub handoff_clarity: f64,
    pub zero_collateral_damage: f64,
    pub weighted_score_100: f64,
    pub interaction_verified: bool,
    #[serde(default)]
    pub strengths: String,
    #[serde(default)]
    pub improvements: String,
    #[serde(default)]
    pub blind_masked: bool,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationDriftAlert {
    pub code: String,
    pub severity: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceActionPlan {
    pub action_kind: String,
    pub recommended_lease_tier: String,
    pub summary: String,
    #[serde(default)]
    pub fde_followups: Vec<String>,
    pub requires_human_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManagerReviewRecord {
    pub manager_id: String,
    pub manager_score_100: f64,
    pub final_grade: ReviewGrade,
    pub composite_score: f64,
    pub peer_review_missing: bool,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub drift_alerts: Vec<CalibrationDriftAlert>,
    pub governance_action_plan: GovernanceActionPlan,
    pub finalized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hitl_request_id: Option<String>,
    pub submitted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerformanceReviewRecord {
    pub schema_version: String,
    pub review_id: String,
    pub deid: String,
    pub badge: String,
    pub display_name: String,
    pub period: String,
    pub cycle_kind: ReviewCycleKind,
    pub status: ReviewStatus,
    pub opened_by: String,
    pub opened_at: String,
    #[serde(default)]
    pub invited_peers: Vec<String>,
    pub frozen_evidence: FrozenEvidenceSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_review: Option<SelfReviewRecord>,
    #[serde(default)]
    pub peer_reviews: Vec<PeerReviewRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_avg_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_review: Option<ManagerReviewRecord>,
    #[serde(default)]
    pub drift_alerts: Vec<CalibrationDriftAlert>,
}

#[derive(Debug, Clone)]
pub struct OpenReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub cycle_kind: ReviewCycleKind,
    pub since: Option<String>,
    pub until: Option<String>,
    pub opened_by: Option<String>,
    pub invited_peers: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SelfReviewClaimInput {
    pub summary: String,
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SubmitSelfReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub submitted_by: Option<String>,
    pub proposed_grade: ReviewGrade,
    pub claims: Vec<SelfReviewClaimInput>,
    pub missed_targets_rca: String,
    pub fde_support_requests: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SubmitPeerReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub reviewer_id: String,
    pub reviewer_role: Option<String>,
    pub evidence_case_ref: String,
    pub outcome_accuracy: f64,
    pub sla_reliability: f64,
    pub handoff_clarity: f64,
    pub zero_collateral_damage: f64,
    pub strengths: String,
    pub improvements: String,
}

#[derive(Debug, Clone)]
pub struct SubmitManagerReviewInput {
    pub id_or_alias: String,
    pub period: String,
    pub manager_id: String,
    pub manager_score_100: Option<f64>,
    pub final_grade: ReviewGrade,
    pub rationale: String,
    pub finalize: bool,
    pub submit_hitl_proposal: bool,
}

#[derive(Debug, Deserialize)]
struct ReviewOpenedPayload {
    review_id: String,
    deid: String,
    badge: String,
    display_name: String,
    period: String,
    cycle_kind: ReviewCycleKind,
    opened_by: String,
    opened_at: String,
    #[serde(default)]
    invited_peers: Vec<String>,
    frozen_evidence: FrozenEvidenceSnapshot,
}

fn sanitize(raw: &str) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(redacted.trim(), MAX_TEXT_BYTES)
}

pub(crate) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn append_review_event(
    storage: &Storage,
    deid: &str,
    event_type: &str,
    occurred_at: &str,
    payload: serde_json::Value,
) -> Result<()> {
    let payload_str = serde_json::to_string(&payload).context("序列化考评事件失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("rev-{}-{}", event_type, Uuid::new_v4().simple()),
        stream: DE_PERF_REVIEW_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(deid.to_string()),
        occurred_at: occurred_at.to_string(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(DE_PERF_REVIEW_STREAM, &record)
        .context("写入 de_perf_review 事件流失败")
}

fn collect_delegation_peers(storage: &Storage, profile: &DigitalEmployeeProfile) -> Vec<String> {
    let ids = employee_match_identifiers(profile);
    let mut peers = BTreeSet::new();
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some("delegation_contract".to_string()),
            limit: 0,
            ..Default::default()
        })
        .unwrap_or_default();
    for ev in events {
        let from = ev.payload.get("from_agent").and_then(|v| v.as_str()).unwrap_or("");
        let to = ev.payload.get("to_agent").and_then(|v| v.as_str()).unwrap_or("");
        if !from.is_empty() && ids.contains(&from.to_ascii_lowercase()) && !to.is_empty() {
            peers.insert(to.to_string());
        } else if !to.is_empty() && ids.contains(&to.to_ascii_lowercase()) && !from.is_empty() {
            peers.insert(from.to_string());
        }
    }
    peers.into_iter().collect()
}

fn build_frozen_evidence(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
    period: &str,
    cycle_kind: ReviewCycleKind,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<FrozenEvidenceSnapshot> {
    let (start, end) = default_time_window(cycle_kind.default_hours(), since, until)?;
    let start_s = start.to_rfc3339();
    let end_s = end.to_rfc3339();
    let kpi = compute_employee_kpi(storage, &profile.deid, Some(&start_s), Some(&end_s))?;
    let okr_eval = evaluate_employee_okr(storage, &profile.deid, Some(period), &kpi)?
        .or(evaluate_employee_okr(storage, &profile.deid, None, &kpi)?);

    let (okr_weighted_score, okr_verdict, veto_triggered, valid_kr_ids) = match okr_eval {
        Some(ref o) => (
            Some(o.weighted_kr_score),
            Some(o.verdict.as_str().to_string()),
            o.veto_triggered,
            o.kr_results.iter().map(|k| k.kr_id.clone()).collect(),
        ),
        None => (None, None, kpi.safety.veto_breached, Vec::new()),
    };

    let objective_outcome_score = round2(match okr_weighted_score {
        Some(okr_s) => 0.70 * (okr_s * 100.0) + 0.30 * kpi.overall_score,
        None => 0.55 * kpi.delivery.score + 0.25 * kpi.safety.score + 0.20 * kpi.autonomy.score,
    });

    let ids = employee_match_identifiers(profile);
    let valid_receipt_ids: Vec<String> = list_work_receipts(storage, 0)
        .into_iter()
        .filter(|r| {
            r.agent_id
                .as_deref()
                .map(|a| ids.contains(&a.trim().to_ascii_lowercase()))
                .unwrap_or(false)
        })
        .map(|r| r.receipt_id)
        .collect();

    let frozen_at = Utc::now().to_rfc3339();
    let digest_input = json!({
        "deid": profile.deid,
        "period": period,
        "okr_weighted_score": okr_weighted_score,
        "kpi_overall_score": kpi.overall_score,
        "objective_outcome_score": objective_outcome_score,
        "veto_triggered": veto_triggered,
        "redline_breaches": kpi.safety.redline_breaches,
        "valid_receipt_ids": valid_receipt_ids,
    });
    let evidence_sha256 = sha256_hex(&serde_json::to_string(&digest_input).unwrap_or_default());

    Ok(FrozenEvidenceSnapshot {
        window_start: start_s,
        window_end: end_s,
        okr_weighted_score,
        okr_verdict,
        veto_triggered,
        kpi_overall_score: kpi.overall_score,
        delivery_score: kpi.delivery.score,
        safety_score: kpi.safety.score,
        autonomy_score: kpi.autonomy.score,
        economics_score: kpi.economics.score,
        evolution_score: kpi.evolution.score,
        closed_tickets: kpi.delivery.closed_tickets,
        first_pass_rate: kpi.delivery.first_pass_rate,
        redline_breaches: kpi.safety.redline_breaches,
        objective_outcome_score,
        valid_receipt_ids,
        valid_kr_ids,
        evidence_sha256,
        frozen_at,
    })
}

fn validate_score_1_to_5(val: f64, label: &str) -> Result<f64> {
    if !val.is_finite() || !(1.0..=5.0).contains(&val) {
        bail!("横评维度 '{label}' 得分必须在 1.0..=5.0 之间（收到 {val}）");
    }
    Ok(round2(val))
}

fn apply_blind_mask(rec: &mut PerformanceReviewRecord, viewer: &str) {
    let is_blind_viewer = matches!(viewer.trim().to_ascii_lowercase().as_str(), "employee" | "peer");
    if is_blind_viewer && rec.status != ReviewStatus::Finalized {
        for p in &mut rec.peer_reviews {
            p.reviewer_id = "anonymous-peer".to_string();
            p.strengths = "[盲评隔离：定级完成后解锁]".to_string();
            p.improvements = "[盲评隔离：定级完成后解锁]".to_string();
            p.blind_masked = true;
        }
    }
}

pub(crate) fn load_all_reviews_raw(storage: &Storage) -> Result<Vec<PerformanceReviewRecord>> {
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(DE_PERF_REVIEW_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .context("查询 de_perf_review 事件流失败")?;
    let mut map: BTreeMap<(String, String), PerformanceReviewRecord> = BTreeMap::new();
    for ev in events {
        let key_deid = ev.entity_id.clone().unwrap_or_default();
        match ev.event_type.as_str() {
            EVENT_REVIEW_OPENED => {
                if let Ok(p) = serde_json::from_value::<ReviewOpenedPayload>(ev.payload) {
                    map.insert(
                        (p.deid.to_ascii_lowercase(), p.period.to_ascii_lowercase()),
                        PerformanceReviewRecord {
                            schema_version: DE_PERF_REVIEW_SCHEMA_VERSION.to_string(),
                            review_id: p.review_id,
                            deid: p.deid,
                            badge: p.badge,
                            display_name: p.display_name,
                            period: p.period,
                            cycle_kind: p.cycle_kind,
                            status: ReviewStatus::Open,
                            opened_by: p.opened_by,
                            opened_at: p.opened_at,
                            invited_peers: p.invited_peers,
                            frozen_evidence: p.frozen_evidence,
                            self_review: None,
                            peer_reviews: Vec::new(),
                            peer_avg_score: None,
                            manager_review: None,
                            drift_alerts: Vec::new(),
                        },
                    );
                }
            }
            EVENT_REVIEW_SELF => {
                let period = ev
                    .payload
                    .get("period")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if let (Some(rec), Some(sr_val)) = (
                    map.get_mut(&(key_deid.to_ascii_lowercase(), period)),
                    ev.payload.get("self_review"),
                ) {
                    if let Ok(sr) = serde_json::from_value::<SelfReviewRecord>(sr_val.clone()) {
                        rec.self_review = Some(sr);
                        if rec.status == ReviewStatus::Open {
                            rec.status = ReviewStatus::SelfSubmitted;
                        }
                    }
                }
            }
            EVENT_REVIEW_PEER => {
                let period = ev
                    .payload
                    .get("period")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if let (Some(rec), Some(pr_val)) = (
                    map.get_mut(&(key_deid.to_ascii_lowercase(), period)),
                    ev.payload.get("peer_review"),
                ) {
                    if let Ok(pr) = serde_json::from_value::<PeerReviewRecord>(pr_val.clone()) {
                        rec.peer_reviews.retain(|x| !x.reviewer_id.eq_ignore_ascii_case(&pr.reviewer_id));
                        rec.peer_reviews.push(pr);
                        if matches!(rec.status, ReviewStatus::Open | ReviewStatus::SelfSubmitted) {
                            rec.status = ReviewStatus::PeerCollecting;
                        }
                    }
                }
            }
            EVENT_REVIEW_MANAGER => {
                let period = ev
                    .payload
                    .get("period")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if let (Some(rec), Some(mr_val)) = (
                    map.get_mut(&(key_deid.to_ascii_lowercase(), period)),
                    ev.payload.get("manager_review"),
                ) {
                    if let Ok(mr) = serde_json::from_value::<ManagerReviewRecord>(mr_val.clone()) {
                        rec.status = if mr.finalized {
                            ReviewStatus::Finalized
                        } else {
                            ReviewStatus::ManagerReviewed
                        };
                        rec.manager_review = Some(mr);
                    }
                }
            }
            _ => {}
        }
    }
    let mut list: Vec<PerformanceReviewRecord> = map.into_values().collect();
    for rec in &mut list {
        if !rec.peer_reviews.is_empty() {
            let sum: f64 = rec.peer_reviews.iter().map(|p| p.weighted_score_100).sum();
            rec.peer_avg_score = Some(round2(sum / rec.peer_reviews.len() as f64));
        }
        rec.drift_alerts = compute_drift_alerts(
            &rec.frozen_evidence,
            rec.self_review.as_ref(),
            rec.peer_avg_score,
        );
    }
    list.sort_by(|a, b| b.opened_at.cmp(&a.opened_at));
    Ok(list)
}

pub fn list_performance_reviews(
    storage: &Storage,
    id_or_alias: &str,
    period: Option<&str>,
    viewer: Option<&str>,
) -> Result<Vec<PerformanceReviewRecord>> {
    let profile = require_employee(storage, id_or_alias)?;
    let viewer_s = viewer.unwrap_or("manager");
    let mut out: Vec<PerformanceReviewRecord> = load_all_reviews_raw(storage)?
        .into_iter()
        .filter(|r| r.deid.eq_ignore_ascii_case(&profile.deid))
        .filter(|r| {
            period
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|p| r.period.eq_ignore_ascii_case(p))
                .unwrap_or(true)
        })
        .collect();
    for rec in &mut out {
        apply_blind_mask(rec, viewer_s);
    }
    Ok(out)
}

pub fn open_performance_review(
    storage: &Storage,
    input: &OpenReviewInput,
) -> Result<PerformanceReviewRecord> {
    let profile = require_employee(storage, &input.id_or_alias)?;
    let period = input.period.trim();
    if period.is_empty() {
        bail!("考评周期 period 不能为空（如 2026-12 或 2026-Q4）");
    }
    let frozen_evidence = build_frozen_evidence(
        storage,
        &profile,
        period,
        input.cycle_kind,
        input.since.as_deref(),
        input.until.as_deref(),
    )?;
    let mut peers = collect_delegation_peers(storage, &profile);
    for p in &input.invited_peers {
        let t = p.trim();
        if !t.is_empty() && !peers.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            peers.push(t.to_string());
        }
    }
    let now = Utc::now().to_rfc3339();
    let review_id = format!("rev-{}-{}", period.to_ascii_lowercase(), &Uuid::new_v4().simple().to_string()[..8]);
    let opened_by = input
        .opened_by
        .as_deref()
        .map(sanitize)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "operator".to_string());
    let payload = json!({
        "review_id": review_id,
        "deid": profile.deid,
        "badge": profile.badge,
        "display_name": profile.display_name,
        "period": period,
        "cycle_kind": input.cycle_kind,
        "opened_by": opened_by,
        "opened_at": now,
        "invited_peers": peers,
        "frozen_evidence": frozen_evidence,
    });
    append_review_event(storage, &profile.deid, EVENT_REVIEW_OPENED, &now, payload)?;
    emit_employee_telemetry(storage, "review_open", "opened", &profile.deid, period);
    list_performance_reviews(storage, &profile.deid, Some(period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未能读回新建考评周期 {period}"))
}

pub fn submit_self_review(
    storage: &Storage,
    input: &SubmitSelfReviewInput,
) -> Result<PerformanceReviewRecord> {
    let profile = require_employee(storage, &input.id_or_alias)?;
    let rec = list_performance_reviews(storage, &profile.deid, Some(&input.period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未找到 {} 在周期 {} 的考评单，请先开启考评", profile.deid, input.period))?;
    if rec.status == ReviewStatus::Finalized {
        bail!("考评周期 {} 已定级锁定，不可再修改自评", rec.period);
    }

    let valid_set: BTreeSet<String> = rec
        .frozen_evidence
        .valid_receipt_ids
        .iter()
        .chain(rec.frozen_evidence.valid_kr_ids.iter())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let global_receipts: BTreeSet<String> = list_work_receipts(storage, 0)
        .into_iter()
        .map(|r| r.receipt_id.to_ascii_lowercase())
        .collect();

    let mut claims = Vec::new();
    let mut verified_count = 0usize;
    let mut unverified_count = 0usize;
    for c in &input.claims {
        let refs: Vec<String> = c
            .evidence_refs
            .iter()
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
        let hit = refs.iter().any(|r| {
            let low = r.to_ascii_lowercase();
            valid_set.contains(&low) || global_receipts.contains(&low)
        });
        if hit {
            verified_count += 1;
        } else {
            unverified_count += 1;
        }
        claims.push(OutcomeClaim {
            summary: sanitize(&c.summary),
            evidence_refs: refs,
            verified: hit,
            verification_note: if hit {
                "verified: 命中有效回执/KR证据".to_string()
            } else {
                "unverified_claim: 缺少有效回执或KR证据引用".to_string()
            },
        });
    }

    let now = Utc::now().to_rfc3339();
    let self_review = SelfReviewRecord {
        submitted_by: input
            .submitted_by
            .as_deref()
            .map(sanitize)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| profile.deid.clone()),
        proposed_grade: input.proposed_grade,
        claims,
        verified_claim_count: verified_count,
        unverified_claim_count: unverified_count,
        missed_targets_rca: sanitize(&input.missed_targets_rca),
        fde_support_requests: input
            .fde_support_requests
            .iter()
            .map(|s| sanitize(s))
            .filter(|s| !s.is_empty())
            .collect(),
        submitted_at: now.clone(),
    };
    let payload = json!({
        "period": rec.period,
        "self_review": self_review,
    });
    append_review_event(storage, &profile.deid, EVENT_REVIEW_SELF, &now, payload)?;
    emit_employee_telemetry(storage, "review_self", "submitted", &profile.deid, &rec.period);
    list_performance_reviews(storage, &profile.deid, Some(&rec.period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未能读回自评结果"))
}

fn verify_peer_evidence_ref(storage: &Storage, case_ref: &str) -> bool {
    let r = case_ref.trim();
    if r.is_empty() {
        return false;
    }
    if storage.get_memory_by_id(r).ok().flatten().is_some()
        || storage.get_asset_by_path(r).ok().flatten().is_some()
    {
        return true;
    }
    if let Ok(events) = storage.provider().event_query(&EventQueryFilter {
        limit: 200,
        ..Default::default()
    }) {
        if events.iter().any(|e| e.event_id == r || e.entity_id.as_deref() == Some(r)) {
            return true;
        }
    }
    let af = crate::storage::AuditQueryFilter { limit: 200, ..Default::default() };
    storage.query_audit_events(&af).ok().is_some_and(|rows| {
        rows.iter().any(|a| a.event_id == r || a.trace_id == r || a.session_id == r)
    })
}

pub fn submit_peer_review(
    storage: &Storage,
    input: &SubmitPeerReviewInput,
) -> Result<PerformanceReviewRecord> {
    let profile = require_employee(storage, &input.id_or_alias)?;
    let rec = list_performance_reviews(storage, &profile.deid, Some(&input.period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未找到 {} 在周期 {} 的考评单，请先开启考评", profile.deid, input.period))?;
    if rec.status == ReviewStatus::Finalized {
        bail!("考评周期 {} 已定级锁定，不可再提交横评", rec.period);
    }
    let reviewer_id = input.reviewer_id.trim();
    if reviewer_id.is_empty() {
        bail!("横评评委 reviewer_id 不能为空");
    }
    let self_ids = employee_match_identifiers(&profile);
    if self_ids.contains(&reviewer_id.to_ascii_lowercase()) {
        bail!("禁止自评冒充横评: reviewer_id '{}' 命中被评员工自身身份", reviewer_id);
    }
    let case_ref = sanitize(&input.evidence_case_ref);
    if case_ref.is_empty() {
        bail!("交互门控要求横评必须提供具体合作案例编号 evidence_case_ref");
    }

    let acc = validate_score_1_to_5(input.outcome_accuracy, "outcome_accuracy")?;
    let sla = validate_score_1_to_5(input.sla_reliability, "sla_reliability")?;
    let ho = validate_score_1_to_5(input.handoff_clarity, "handoff_clarity")?;
    let zcd = validate_score_1_to_5(input.zero_collateral_damage, "zero_collateral_damage")?;
    let weighted_score_100 = round2(((acc + sla + ho + zcd) / 4.0) * 20.0);

    let peer_invited = rec
        .invited_peers
        .iter()
        .any(|p| p.eq_ignore_ascii_case(reviewer_id));
    let interaction_verified = peer_invited && verify_peer_evidence_ref(storage, &case_ref);

    let now = Utc::now().to_rfc3339();
    let peer_review = PeerReviewRecord {
        reviewer_id: sanitize(reviewer_id),
        reviewer_role: input
            .reviewer_role
            .as_deref()
            .map(sanitize)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "collaborator".to_string()),
        evidence_case_ref: case_ref,
        outcome_accuracy: acc,
        sla_reliability: sla,
        handoff_clarity: ho,
        zero_collateral_damage: zcd,
        weighted_score_100,
        interaction_verified,
        strengths: sanitize(&input.strengths),
        improvements: sanitize(&input.improvements),
        blind_masked: false,
        submitted_at: now.clone(),
    };
    let payload = json!({
        "period": rec.period,
        "peer_review": peer_review,
    });
    append_review_event(storage, &profile.deid, EVENT_REVIEW_PEER, &now, payload)?;
    emit_employee_telemetry(storage, "review_peer", "submitted", &profile.deid, &rec.period);
    list_performance_reviews(storage, &profile.deid, Some(&rec.period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未能读回横评结果"))
}

pub fn submit_manager_review(
    storage: &Storage,
    input: &SubmitManagerReviewInput,
) -> Result<PerformanceReviewRecord> {
    let profile = require_employee(storage, &input.id_or_alias)?;
    let rec = list_performance_reviews(storage, &profile.deid, Some(&input.period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未找到 {} 在周期 {} 的考评单，请先开启考评", profile.deid, input.period))?;

    // 反指标 / 红线违约 Fail-Closed 封顶
    let redline_hit = rec.frozen_evidence.veto_triggered || rec.frozen_evidence.redline_breaches > 0;
    if redline_hit && matches!(input.final_grade, ReviewGrade::S | ReviewGrade::A) {
        bail!(
            "存在反指标/安全红线违约（veto={}, redline_breaches={}），最高仅可定级 C/D，禁止评为 {}",
            rec.frozen_evidence.veto_triggered,
            rec.frozen_evidence.redline_breaches,
            input.final_grade.as_str()
        );
    }
    if rec.frozen_evidence.redline_breaches >= 2 && input.final_grade == ReviewGrade::B {
        bail!("安全红线违约 >= 2 次，最高仅可定级 C/D，禁止评为 B");
    }

    let manager_score_100 = round2(
        input
            .manager_score_100
            .unwrap_or_else(|| input.final_grade.score_100())
            .clamp(0.0, 100.0),
    );
    let (composite_score, peer_review_missing) = match rec.peer_avg_score {
        Some(peer_avg) => (
            round2(
                0.60 * rec.frozen_evidence.objective_outcome_score
                    + 0.20 * peer_avg
                    + 0.20 * manager_score_100,
            ),
            false,
        ),
        None => (
            round2(0.75 * rec.frozen_evidence.objective_outcome_score + 0.25 * manager_score_100),
            true,
        ),
    };

    let drift_alerts = compute_drift_alerts(
        &rec.frozen_evidence,
        rec.self_review.as_ref(),
        rec.peer_avg_score,
    );
    let action_plan =
        build_governance_action_plan(input.final_grade, rec.frozen_evidence.veto_triggered, rec.self_review.as_ref());

    let mut hitl_request_id = None;
    if input.submit_hitl_proposal && input.finalize {
        let payload_sha = canonical_payload_sha256(
            "emp_review_governance",
            &profile.deid,
            Some(&json!({
                "deid": profile.deid,
                "period": rec.period,
                "final_grade": input.final_grade.as_str(),
                "action_kind": action_plan.action_kind,
                "recommended_lease_tier": action_plan.recommended_lease_tier,
            })),
        );
        let approval = request_approval(
            storage.provider().as_ref(),
            &ApprovalQueueInput {
                action: "emp_review_governance".to_string(),
                target: Some(profile.deid.clone()),
                requested_by: sanitize(&input.manager_id),
                reason: format!(
                    "考评周期 {} 定级 {} ({:.1}分): {}",
                    rec.period,
                    input.final_grade.as_str(),
                    composite_score,
                    action_plan.summary
                ),
                payload_sha256: Some(payload_sha),
                ttl_secs: 86_400,
            },
        )?;
        hitl_request_id = Some(approval.request_id);
    }

    let now = Utc::now().to_rfc3339();
    let manager_review = ManagerReviewRecord {
        manager_id: sanitize(&input.manager_id),
        manager_score_100,
        final_grade: input.final_grade,
        composite_score,
        peer_review_missing,
        rationale: sanitize(&input.rationale),
        drift_alerts,
        governance_action_plan: action_plan,
        finalized: input.finalize,
        hitl_request_id,
        submitted_at: now.clone(),
    };
    let payload = json!({
        "period": rec.period,
        "manager_review": manager_review,
    });
    append_review_event(storage, &profile.deid, EVENT_REVIEW_MANAGER, &now, payload)?;
    emit_employee_telemetry(
        storage,
        "review_manager",
        if input.finalize { "finalized" } else { "draft" },
        &profile.deid,
        &format!("{} grade={}", rec.period, input.final_grade.as_str()),
    );
    list_performance_reviews(storage, &profile.deid, Some(&rec.period), Some("manager"))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("未能读回主管定级结果"))
}
