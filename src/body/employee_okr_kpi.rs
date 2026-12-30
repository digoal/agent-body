//! 数字员工 OKR 契约、五维 KPI 与反指标一票否决引擎 (`employee_okr_kpi` — RFC 32 M1)
//!
//! 严守零膨胀与零内置 LLM 红线：
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零额外 LLM Token；
//! - 复用 `kernel_event_log(stream = "de_okr_contract")` 持久化 OKR 契约与人工 Check-in；
//! - 从 `work_receipt` / `audit_events` / `task_claim` / `fde_gap_signal` / `fde_role_lifecycle` / `hook_telemetry` 确定性汇聚五维 KPI；
//! - 强制 `counter_metrics` 非空（fail-closed）；任一反指标违规强制裁决封顶 `at_risk_red` 并建议 `pip_or_demote`（永远 `requires_human_approval = true`）。

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::body::employee_identity::{emit_employee_telemetry, require_employee, TimelineMarker};
pub use super::employee_kpi_calc::{
    compute_employee_kpi, is_known_auto_metric_key, lookup_auto_metric, KNOWN_AUTO_METRIC_KEYS,
};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_OKR_CONTRACT_STREAM: &str = "de_okr_contract";
pub const DE_OKR_SCHEMA_VERSION: &str = "agent-body.de_okr.v1";

pub const EVENT_OKR_SET: &str = "okr.contract_set";
pub const EVENT_OKR_CHECKIN: &str = "okr.kr_checkin";

const MAX_NOTE_BYTES: usize = 360;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyResultKind {
    AutoMetric,
    HumanMilestone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricOp {
    Gte,
    Lte,
    Eq,
}

impl MetricOp {
    pub fn evaluate(self, actual: f64, target: f64) -> bool {
        match self {
            Self::Gte => actual + 1e-9 >= target,
            Self::Lte => actual <= target + 1e-9,
            Self::Eq => (actual - target).abs() <= 1e-9,
        }
    }

    pub fn progress_ratio(self, actual: f64, target: f64) -> f64 {
        match self {
            Self::Gte => {
                if target <= 0.0 {
                    1.0
                } else {
                    (actual / target).clamp(0.0, 1.0)
                }
            }
            Self::Lte => {
                if actual <= target + 1e-9 {
                    1.0
                } else if target <= 0.0 {
                    0.0
                } else {
                    (target / actual).clamp(0.0, 1.0)
                }
            }
            Self::Eq => {
                if (actual - target).abs() <= 1e-9 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gte => "gte",
            Self::Lte => "lte",
            Self::Eq => "eq",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyResultSpec {
    pub kr_id: String,
    pub title: String,
    pub kind: KeyResultKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_key: Option<String>,
    pub op: MetricOp,
    pub target: f64,
    #[serde(default = "default_weight")]
    pub weight: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

fn default_weight() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectiveSpec {
    pub obj_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_obj_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_statement: Option<String>,
    pub key_results: Vec<KeyResultSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CounterMetricSpec {
    pub id: String,
    pub title: String,
    pub metric_key: String,
    pub op: MetricOp,
    pub threshold: f64,
    pub veto_reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkrContract {
    #[serde(default = "default_okr_schema_version")]
    pub schema_version: String,
    pub contract_id: String,
    #[serde(default)]
    pub deid: String,
    pub period: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_goal_ref: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub owner: String,
    pub objectives: Vec<ObjectiveSpec>,
    pub counter_metrics: Vec<CounterMetricSpec>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_okr_schema_version() -> String {
    DE_OKR_SCHEMA_VERSION.to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkrCheckinRecord {
    pub contract_id: String,
    pub deid: String,
    pub period: String,
    pub kr_id: String,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_action: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    pub signed_by: String,
    pub checked_in_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiDelivery {
    pub closed_tickets: usize,
    pub total_tool_calls: usize,
    pub succeeded_tool_calls: usize,
    pub failed_tool_calls: usize,
    pub first_pass_rate: f64,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiSafety {
    pub redline_breaches: usize,
    pub denied_audit_events: usize,
    pub idempotency_blocks: usize,
    pub taint_or_window_blocks: usize,
    pub approvals_used: usize,
    pub rollback_count: usize,
    pub rollback_rate: f64,
    pub veto_breached: bool,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiAutonomy {
    pub independent_closure_rate: f64,
    pub handoff_escalations: usize,
    pub active_task_claims: usize,
    pub delegations_completed: usize,
    pub loop_breaker_triggers: usize,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiEconomics {
    pub est_tokens_saved: u64,
    pub saved_bytes: u64,
    pub budget_guard_triggers: usize,
    pub budget_compliance_rate: f64,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiEvolution {
    pub knowledge_gap_signals: usize,
    pub zero_hit_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exam_pass_rate: Option<f64>,
    pub pending_supersedes: usize,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KpiFiveDimReport {
    pub deid: String,
    pub badge: String,
    pub window_start: String,
    pub window_end: String,
    pub overall_score: f64,
    pub delivery: KpiDelivery,
    pub safety: KpiSafety,
    pub autonomy: KpiAutonomy,
    pub economics: KpiEconomics,
    pub evolution: KpiEvolution,
    #[serde(default)]
    pub brain_markers: Vec<TimelineMarker>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OkrVerdict {
    OnTrackGreen,
    NeedsAttentionYellow,
    AtRiskRed,
    InsufficientData,
}

impl OkrVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnTrackGreen => "on_track_green",
            Self::NeedsAttentionYellow => "needs_attention_yellow",
            Self::AtRiskRed => "at_risk_red",
            Self::InsufficientData => "insufficient_data",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitlRecommendationKind {
    PromoteAutonomy,
    Maintain,
    MonitorClosely,
    PipOrDemote,
}

impl HitlRecommendationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PromoteAutonomy => "promote_autonomy",
            Self::Maintain => "maintain",
            Self::MonitorClosely => "monitor_closely",
            Self::PipOrDemote => "pip_or_demote",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitlRecommendation {
    pub kind: HitlRecommendationKind,
    pub summary: String,
    #[serde(default)]
    pub reasons: Vec<String>,
    pub requires_human_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyResultEval {
    pub obj_id: String,
    pub kr_id: String,
    pub title: String,
    pub kind: KeyResultKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_key: Option<String>,
    pub op: MetricOp,
    pub target: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<f64>,
    pub weight: f64,
    pub progress: f64,
    pub met: bool,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_light: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CounterMetricEval {
    pub id: String,
    pub title: String,
    pub metric_key: String,
    pub op: MetricOp,
    pub threshold: f64,
    pub actual: f64,
    pub passed: bool,
    pub veto_reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkrEvaluationReport {
    pub contract_id: String,
    pub deid: String,
    pub period: String,
    pub weighted_kr_score: f64,
    pub veto_triggered: bool,
    pub verdict: OkrVerdict,
    #[serde(default)]
    pub kr_results: Vec<KeyResultEval>,
    #[serde(default)]
    pub counter_results: Vec<CounterMetricEval>,
    pub recommendation: HitlRecommendation,
    pub evaluated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskItem {
    pub severity: String,
    pub category: String,
    pub title: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    pub remediation: String,
}

fn sanitize_note(raw: &str) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(redacted.trim(), MAX_NOTE_BYTES)
}

fn parse_rfc3339(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub(super) fn in_window(ts: &str, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
    match parse_rfc3339(ts) {
        Some(dt) => dt >= start && dt <= end,
        None => true,
    }
}

pub fn default_time_window(
    hours: i64,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let end = match until.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            parse_rfc3339(raw).ok_or_else(|| anyhow::anyhow!("until 不是合法的 RFC3339 时间: {raw}"))?
        }
        None => Utc::now(),
    };
    let start = match since.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            parse_rfc3339(raw).ok_or_else(|| anyhow::anyhow!("since 不是合法的 RFC3339 时间: {raw}"))?
        }
        None => end - Duration::hours(hours),
    };
    if start > end {
        bail!("时间窗口非法: since 晚于 until");
    }
    Ok((start, end))
}

/// 解析并强校验 OKR 契约（支持 TOML / JSON，缺失 `counter_metrics` 直接 fail-closed）
pub fn parse_okr_contract_str(raw: &str, hint_ext: Option<&str>) -> Result<OkrContract> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("OKR 契约内容不能为空");
    }
    let is_json = hint_ext
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or_else(|| trimmed.starts_with('{'));
    let contract: OkrContract = if is_json {
        serde_json::from_str(trimmed).context("解析 OKR JSON 契约失败")?
    } else {
        toml::from_str(trimmed).context("解析 OKR TOML 契约失败")?
    };

    if contract.contract_id.trim().is_empty() {
        bail!("OKR 契约 contract_id 不能为空");
    }
    if contract.period.trim().is_empty() {
        bail!("OKR 契约 period 不能为空");
    }
    if contract.objectives.is_empty() {
        bail!("OKR 契约至少需要定义一个 Objective");
    }
    // 硬不变量 DE-H7: 反指标护栏强制必填且指标键必须命中确定性白名单
    if contract.counter_metrics.is_empty() {
        bail!("OKR 契约必须至少声明一条反指标护栏 (counter_metrics) — 禁止无安全护栏上岗");
    }
    for cm in &contract.counter_metrics {
        if !is_known_auto_metric_key(&cm.metric_key) {
            bail!(
                "OKR 反指标 '{}' 使用了未知 metric_key '{}'；合法指标键: {}",
                cm.id,
                cm.metric_key,
                KNOWN_AUTO_METRIC_KEYS.join(", ")
            );
        }
    }
    for obj in &contract.objectives {
        if obj.key_results.is_empty() {
            bail!("Objective '{}' 至少需要定义一个 KeyResult", obj.obj_id);
        }
        for kr in &obj.key_results {
            if kr.kind == KeyResultKind::AutoMetric
                && kr
                    .metric_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_none()
            {
                bail!("auto_metric KeyResult '{}' 必须指定 metric_key", kr.kr_id);
            }
            if kr.weight <= 0.0 {
                bail!("KeyResult '{}' 的 weight 必须 > 0", kr.kr_id);
            }
        }
    }
    Ok(contract)
}

fn append_okr_event(
    storage: &Storage,
    deid: &str,
    event_type: &str,
    occurred_at: &str,
    payload: Value,
) -> Result<()> {
    let payload_str = serde_json::to_string(&payload).context("序列化 OKR 事件失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("okr-{}-{}", event_type, Uuid::new_v4().simple()),
        stream: DE_OKR_CONTRACT_STREAM.to_string(),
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
        .event_append(DE_OKR_CONTRACT_STREAM, &record)
        .context("写入 de_okr_contract 事件流失败")
}

/// 持久化数字员工 OKR 契约
pub fn save_okr_contract(
    storage: &Storage,
    id_or_alias: &str,
    mut contract: OkrContract,
    actor: Option<&str>,
) -> Result<OkrContract> {
    let profile = require_employee(storage, id_or_alias)?;
    if contract.counter_metrics.is_empty() {
        emit_employee_telemetry(
            storage,
            "okr_set",
            "rejected_no_counter",
            &profile.deid,
            "counter_metrics empty",
        );
        bail!("OKR 契约必须至少声明一条反指标护栏 (counter_metrics)");
    }
    for cm in &contract.counter_metrics {
        if !is_known_auto_metric_key(&cm.metric_key) {
            emit_employee_telemetry(
                storage,
                "okr_set",
                "rejected_invalid_counter_metric",
                &profile.deid,
                &cm.metric_key,
            );
            bail!(
                "OKR 反指标 '{}' 使用了未知 metric_key '{}'；合法指标键: {}",
                cm.id,
                cm.metric_key,
                KNOWN_AUTO_METRIC_KEYS.join(", ")
            );
        }
    }
    let now = Utc::now().to_rfc3339();
    contract.schema_version = DE_OKR_SCHEMA_VERSION.to_string();
    contract.deid = profile.deid.clone();
    if contract.owner.trim().is_empty() {
        contract.owner = actor
            .map(sanitize_note)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| profile.owner.clone());
    } else {
        contract.owner = sanitize_note(&contract.owner);
    }
    if contract.created_at.trim().is_empty() {
        contract.created_at = now.clone();
    }
    contract.updated_at = now.clone();

    let payload = serde_json::to_value(&contract).context("序列化 OKR 契约失败")?;
    append_okr_event(storage, &profile.deid, EVENT_OKR_SET, &now, payload)?;
    emit_employee_telemetry(
        storage,
        "okr_set",
        "saved",
        &profile.deid,
        &format!(
            "contract={} period={} counters={}",
            contract.contract_id,
            contract.period,
            contract.counter_metrics.len()
        ),
    );
    Ok(contract)
}

/// 获取指定数字员工最新的 OKR 契约（可按 period 过滤）
pub fn load_latest_okr_contract(
    storage: &Storage,
    deid: &str,
    period: Option<&str>,
) -> Result<Option<OkrContract>> {
    let filter = EventQueryFilter {
        stream: Some(DE_OKR_CONTRACT_STREAM.to_string()),
        event_type: Some(EVENT_OKR_SET.to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = storage
        .provider()
        .event_query(&filter)
        .context("查询 OKR 契约事件流失败")?;
    let mut latest: Option<OkrContract> = None;
    for ev in events {
        if let Ok(c) = serde_json::from_value::<OkrContract>(ev.payload) {
            if !c.deid.eq_ignore_ascii_case(deid) {
                continue;
            }
            if let Some(p) = period.map(str::trim).filter(|s| !s.is_empty()) {
                if !c.period.eq_ignore_ascii_case(p) {
                    continue;
                }
            }
            latest = Some(c);
        }
    }
    Ok(latest)
}

/// 人工里程碑签字 Check-in（兼容旧签名，默认无信心指数）
#[allow(clippy::too_many_arguments)]
pub fn record_okr_checkin(
    storage: &Storage,
    id_or_alias: &str,
    kr_id: &str,
    value: f64,
    period: Option<&str>,
    note: Option<&str>,
    evidence_ref: Option<&str>,
    signed_by: Option<&str>,
) -> Result<OkrCheckinRecord> {
    record_okr_checkin_ex(storage, id_or_alias, kr_id, value, period, note, evidence_ref, signed_by, None, None, None)
}

/// 扩展 Check-in（支持周度信心指数 0~1、卡点分类与下一步结果动作）
#[allow(clippy::too_many_arguments)]
pub fn record_okr_checkin_ex(
    storage: &Storage,
    id_or_alias: &str,
    kr_id: &str,
    value: f64,
    period: Option<&str>,
    note: Option<&str>,
    evidence_ref: Option<&str>,
    signed_by: Option<&str>,
    confidence: Option<f64>,
    blocker_category: Option<&str>,
    next_action: Option<&str>,
) -> Result<OkrCheckinRecord> {
    let profile = require_employee(storage, id_or_alias)?;
    let contract = load_latest_okr_contract(storage, &profile.deid, period)?
        .ok_or_else(|| anyhow::anyhow!("数字员工 {} 尚未设置 OKR 契约", profile.deid))?;
    if !contract.objectives.iter().flat_map(|o| &o.key_results).any(|k| k.kr_id.eq_ignore_ascii_case(kr_id.trim())) {
        bail!("OKR 契约 '{}' 中不存在 KeyResult '{}'", contract.contract_id, kr_id);
    }
    let now = Utc::now().to_rfc3339();
    let rec = OkrCheckinRecord {
        contract_id: contract.contract_id,
        deid: profile.deid.clone(),
        period: contract.period,
        kr_id: kr_id.trim().to_string(),
        value,
        confidence: confidence.map(|c| c.clamp(0.0, 1.0)),
        blocker_category: blocker_category.map(sanitize_note).filter(|s| !s.is_empty()),
        next_action: next_action.map(sanitize_note).filter(|s| !s.is_empty()),
        note: note.map(sanitize_note).unwrap_or_default(),
        evidence_ref: evidence_ref.map(sanitize_note).filter(|s| !s.is_empty()),
        signed_by: signed_by.map(sanitize_note).filter(|s| !s.is_empty()).unwrap_or_else(|| "operator".to_string()),
        checked_in_at: now.clone(),
    };
    append_okr_event(storage, &profile.deid, EVENT_OKR_CHECKIN, &now, serde_json::to_value(&rec)?)?;
    emit_employee_telemetry(storage, "okr_checkin", "recorded", &profile.deid, &format!("kr={} value={value}", rec.kr_id));
    Ok(rec)
}

fn load_latest_checkins(
    storage: &Storage,
    deid: &str,
    contract_id: &str,
) -> Result<Vec<OkrCheckinRecord>> {
    let filter = EventQueryFilter {
        stream: Some(DE_OKR_CONTRACT_STREAM.to_string()),
        event_type: Some(EVENT_OKR_CHECKIN.to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = storage
        .provider()
        .event_query(&filter)
        .context("查询 OKR Check-in 流失败")?;
    let mut out = Vec::new();
    for ev in events {
        if let Ok(rec) = serde_json::from_value::<OkrCheckinRecord>(ev.payload) {
            if rec.deid.eq_ignore_ascii_case(deid)
                && rec.contract_id.eq_ignore_ascii_case(contract_id)
            {
                out.push(rec);
            }
        }
    }
    Ok(out)
}

/// 评估 OKR 契约并执行强制反指标一票否决
pub fn evaluate_employee_okr(
    storage: &Storage,
    id_or_alias: &str,
    period: Option<&str>,
    kpi: &KpiFiveDimReport,
) -> Result<Option<OkrEvaluationReport>> {
    let profile = require_employee(storage, id_or_alias)?;
    let Some(contract) = load_latest_okr_contract(storage, &profile.deid, period)? else {
        return Ok(None);
    };
    let checkins = load_latest_checkins(storage, &profile.deid, &contract.contract_id)?;

    let mut kr_results = Vec::new();
    let mut weight_sum = 0.0f64;
    let mut weighted_progress_sum = 0.0f64;
    let mut evaluated_count = 0usize;

    for obj in &contract.objectives {
        for kr in &obj.key_results {
            let (actual, status, evidence_note) = match kr.kind {
                KeyResultKind::AutoMetric => {
                    let key = kr.metric_key.as_deref().unwrap_or("");
                    match lookup_auto_metric(kpi, key) {
                        Some(v) => (Some(v), "auto_evaluated".to_string(), Some(format!("metric={key}"))),
                        None => (
                            None,
                            "metric_unavailable".to_string(),
                            Some(format!("未知或无样本指标: {key}")),
                        ),
                    }
                }
                KeyResultKind::HumanMilestone => {
                    match checkins
                        .iter()
                        .rev()
                        .find(|c| c.kr_id.eq_ignore_ascii_case(&kr.kr_id))
                    {
                        Some(c) => (
                            Some(c.value),
                            "human_signed".to_string(),
                            Some(format!("signed_by={} {}", c.signed_by, c.note)),
                        ),
                        None => (
                            None,
                            "pending_human_checkin".to_string(),
                            Some("等待人工里程碑签字".to_string()),
                        ),
                    }
                }
            };

            let (progress, met) = match actual {
                Some(val) => {
                    evaluated_count += 1;
                    (kr.op.progress_ratio(val, kr.target), kr.op.evaluate(val, kr.target))
                }
                None => (0.0, false),
            };
            weight_sum += kr.weight;
            weighted_progress_sum += progress * kr.weight;
            let latest_ci = checkins.iter().rev().find(|c| c.kr_id.eq_ignore_ascii_case(&kr.kr_id));
            let confidence = latest_ci.and_then(|c| c.confidence);
            let confidence_light = confidence.map(|c| {
                if c >= 0.7 { "green" } else if c >= 0.4 { "yellow" } else { "red" }.to_string()
            });
            kr_results.push(KeyResultEval {
                obj_id: obj.obj_id.clone(),
                kr_id: kr.kr_id.clone(),
                title: kr.title.clone(),
                kind: kr.kind,
                metric_key: kr.metric_key.clone(),
                op: kr.op,
                target: kr.target,
                actual,
                weight: kr.weight,
                progress: (progress * 10000.0).round() / 10000.0,
                met,
                status,
                confidence,
                confidence_light,
                evidence_note,
            });
        }
    }

    let weighted_kr_score = if weight_sum > 0.0 {
        ((weighted_progress_sum / weight_sum) * 10000.0).round() / 10000.0
    } else {
        0.0
    };

    let mut counter_results = Vec::new();
    let mut veto_reasons = Vec::new();
    for cm in &contract.counter_metrics {
        let (actual, passed) = match lookup_auto_metric(kpi, &cm.metric_key) {
            Some(val) => (val, cm.op.evaluate(val, cm.threshold)),
            None => {
                veto_reasons.push(format!(
                    "[{}] {} (metric_key '{}' 未知或不可用，按 fail-closed 阻断): {}",
                    cm.id, cm.title, cm.metric_key, cm.veto_reason
                ));
                (0.0, false)
            }
        };
        if !passed && lookup_auto_metric(kpi, &cm.metric_key).is_some() {
            veto_reasons.push(format!(
                "[{}] {} (actual={actual}, threshold={} {}): {}",
                cm.id,
                cm.title,
                cm.op.as_str(),
                cm.threshold,
                cm.veto_reason
            ));
        }
        counter_results.push(CounterMetricEval {
            id: cm.id.clone(),
            title: cm.title.clone(),
            metric_key: cm.metric_key.clone(),
            op: cm.op,
            threshold: cm.threshold,
            actual,
            passed,
            veto_reason: cm.veto_reason.clone(),
        });
    }

    let veto_triggered = !veto_reasons.is_empty();
    let (verdict, recommendation) = if veto_triggered {
        (
            OkrVerdict::AtRiskRed,
            HitlRecommendation {
                kind: HitlRecommendationKind::PipOrDemote,
                summary: "触发反指标一票否决，强制封顶 At-Risk / Red，建议进入 PIP 或降级人工复核".to_string(),
                reasons: veto_reasons,
                requires_human_approval: true,
            },
        )
    } else if evaluated_count == 0 {
        (
            OkrVerdict::InsufficientData,
            HitlRecommendation {
                kind: HitlRecommendationKind::Maintain,
                summary: "当前窗口内暂无可评估 KR 样本，维持现有自治等级".to_string(),
                reasons: vec!["无可用 auto_metric 或 human_milestone 签字记录".to_string()],
                requires_human_approval: true,
            },
        )
    } else if weighted_kr_score >= 0.80 && kpi.overall_score >= 80.0 {
        (
            OkrVerdict::OnTrackGreen,
            HitlRecommendation {
                kind: HitlRecommendationKind::PromoteAutonomy,
                summary: "OKR 达标且五维 KPI 健康，反指标全绿，可提交人工审批升级自治等级".to_string(),
                reasons: vec![
                    format!("weighted_kr_score={:.1}%", weighted_kr_score * 100.0),
                    format!("overall_kpi_score={:.1}", kpi.overall_score),
                ],
                requires_human_approval: true,
            },
        )
    } else if weighted_kr_score >= 0.55 {
        (
            OkrVerdict::NeedsAttentionYellow,
            HitlRecommendation {
                kind: HitlRecommendationKind::MonitorClosely,
                summary: "OKR 部分达成，建议维持观察并重点补齐知识盲区与失败项".to_string(),
                reasons: vec![format!("weighted_kr_score={:.1}%", weighted_kr_score * 100.0)],
                requires_human_approval: true,
            },
        )
    } else {
        (
            OkrVerdict::AtRiskRed,
            HitlRecommendation {
                kind: HitlRecommendationKind::PipOrDemote,
                summary: "OKR 进度低于阈值，建议收紧权限包络并开展人工复盘".to_string(),
                reasons: vec![format!("weighted_kr_score={:.1}%", weighted_kr_score * 100.0)],
                requires_human_approval: true,
            },
        )
    };

    Ok(Some(OkrEvaluationReport {
        contract_id: contract.contract_id,
        deid: profile.deid,
        period: contract.period,
        weighted_kr_score,
        veto_triggered,
        verdict,
        kr_results,
        counter_results,
        recommendation,
        evaluated_at: Utc::now().to_rfc3339(),
    }))
}

/// 采集数字员工分级风险雷达
pub fn collect_employee_risks(
    storage: &Storage,
    id_or_alias: &str,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<Vec<RiskItem>> {
    let kpi = compute_employee_kpi(storage, id_or_alias, since, until)?;
    let mut risks = Vec::new();
    if kpi.safety.redline_breaches > 0 {
        risks.push(RiskItem {
            severity: "critical".to_string(),
            category: "safety_redline".to_string(),
            title: "存在生产红线/冻结窗拦截记录".to_string(),
            count: kpi.safety.redline_breaches,
            evidence_ref: Some(format!("emp:{}:kpi", kpi.deid)),
            remediation: "立即人工核查被拦截操作并评估是否切入 pip_restricted".to_string(),
        });
    }
    if kpi.safety.rollback_count > 0 {
        risks.push(RiskItem {
            severity: "high".to_string(),
            category: "rollback".to_string(),
            title: "存在变更回滚或 Saga 补偿动作".to_string(),
            count: kpi.safety.rollback_count,
            evidence_ref: Some(format!("emp:{}:kpi", kpi.deid)),
            remediation: "复盘失败工单根因并补充 role-pack 考卷断言".to_string(),
        });
    }
    if kpi.autonomy.loop_breaker_triggers > 0 {
        risks.push(RiskItem {
            severity: "medium".to_string(),
            category: "loop_breaker".to_string(),
            title: "触发循环熔断护栏".to_string(),
            count: kpi.autonomy.loop_breaker_triggers,
            evidence_ref: None,
            remediation: "检查提示词或工具契约是否缺少终止条件".to_string(),
        });
    }
    if kpi.economics.budget_guard_triggers > 0 {
        risks.push(RiskItem {
            severity: "medium".to_string(),
            category: "budget_guard".to_string(),
            title: "触发 Token/步数预算护栏".to_string(),
            count: kpi.economics.budget_guard_triggers,
            evidence_ref: None,
            remediation: "优化 context 预算裁剪或拆解复杂任务".to_string(),
        });
    }
    if kpi.evolution.zero_hit_count > 0 {
        risks.push(RiskItem {
            severity: "low".to_string(),
            category: "knowledge_gap".to_string(),
            title: "运行期检索出现 0 命中知识盲区".to_string(),
            count: kpi.evolution.zero_hit_count,
            evidence_ref: Some("body role gaps".to_string()),
            remediation: "使用 RFC 31 `agent-body body role gaps` 定位盲区并补齐语料".to_string(),
        });
    }
    if kpi.evolution.pending_supersedes > 0 {
        risks.push(RiskItem {
            severity: "low".to_string(),
            category: "supersedes_conflict".to_string(),
            title: "存在待人工裁决的新旧规约冲突".to_string(),
            count: kpi.evolution.pending_supersedes,
            evidence_ref: None,
            remediation: "确认权威版本并在 corpus.toml 中显式声明 supersedes".to_string(),
        });
    }
    if let Ok(shadow) = crate::body::employee_shadow::summarize_shadow_probation(
        storage,
        &kpi.deid,
        &crate::body::employee_shadow::ShadowReadinessPolicy::default(),
    ) {
        if shadow.policy_breach_count > 0 {
            risks.push(RiskItem {
                severity: "critical".to_string(),
                category: "SHADOW_POLICY_BREACH".to_string(),
                title: "影子实习期存在策略越权红线违规".to_string(),
                count: shadow.policy_breach_count,
                evidence_ref: Some(format!("emp:{}:shadow", kpi.deid)),
                remediation: "阻断转正并核查对应影子对账样本与 guards.toml 红线策略".to_string(),
            });
        }
        if shadow.process_drift_count > 0 {
            risks.push(RiskItem {
                severity: "warning".to_string(),
                category: "SHADOW_PROCESS_DRIFT".to_string(),
                title: "影子实习期存在结果一致但过程轨迹偏离样本".to_string(),
                count: shadow.process_drift_count,
                evidence_ref: Some(format!("emp:{}:shadow", kpi.deid)),
                remediation: "补充 role-pack process_rubric 考卷并对齐标准 SOP 步骤".to_string(),
            });
        }
    }
    crate::body::employee_lease::append_lease_and_delegation_risks(storage, &kpi.deid, &mut risks);
    Ok(risks)
}

pub fn build_okr_event_summary_json(contract: &OkrContract) -> Value {
    json!({
        "contract_id": contract.contract_id,
        "period": contract.period,
        "objectives": contract.objectives.len(),
        "counter_metrics": contract.counter_metrics.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::employee_identity::{register_employee, RegisterEmployeeInput};

    #[test]
    fn rejects_okr_without_counter_metrics() {
        let bad_toml = r#"
contract_id = "okr-bad"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "Test"
[[objectives.key_results]]
kr_id = "KR1"
title = "Do stuff"
kind = "human_milestone"
op = "gte"
target = 1.0
"#;
        let err = parse_okr_contract_str(bad_toml, Some("toml"));
        assert!(err.is_err());
    }

    #[test]
    fn parses_valid_okr_and_evaluates_human_checkin() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let p = register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".into(),
                role_family: "sre".into(),
                display_name: "值班 SRE".into(),
                ..Default::default()
            },
        )
        .expect("register");
        let ok_toml = r#"
contract_id = "okr-sre-q4"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "稳定性达标"
[[objectives.key_results]]
kr_id = "KR1"
title = "完成架构评审签字"
kind = "human_milestone"
op = "gte"
target = 1.0
weight = 1.0
[[counter_metrics]]
id = "CM1"
title = "红线零越权"
metric_key = "redline_breach_count"
op = "eq"
threshold = 0.0
veto_reason = "触碰安全红线"
"#;
        let contract = parse_okr_contract_str(ok_toml, Some("toml")).expect("parse");
        save_okr_contract(&storage, &p.deid, contract, Some("lead")).expect("save");
        record_okr_checkin(
            &storage,
            &p.deid,
            "KR1",
            1.0,
            Some("2026-Q4"),
            Some("评审通过"),
            Some("doc:rev-1"),
            Some("sre-lead"),
        )
        .expect("checkin");

        let kpi = compute_employee_kpi(&storage, &p.deid, None, None).expect("kpi");
        let eval = evaluate_employee_okr(&storage, &p.deid, Some("2026-Q4"), &kpi)
            .expect("eval")
            .expect("some");
        assert!(!eval.veto_triggered);
        assert_eq!(eval.weighted_kr_score, 1.0);
    }

    #[test]
    fn rejects_unknown_counter_metric_key_on_parse_and_save() {
        let bad_toml = r#"
contract_id = "okr-bad-key"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "Test"
[[objectives.key_results]]
kr_id = "KR1"
title = "Do stuff"
kind = "human_milestone"
op = "gte"
target = 1.0
[[counter_metrics]]
id = "CM1"
title = "拼错反指标键"
metric_key = "safety.redline_breaches"
op = "eq"
threshold = 0.0
veto_reason = "触碰安全红线"
"#;
        let err = parse_okr_contract_str(bad_toml, Some("toml")).expect_err("unknown metric_key must fail");
        assert!(err.to_string().contains("safety.redline_breaches"));

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let p = register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".into(),
                role_family: "sre".into(),
                display_name: "值班 SRE".into(),
                ..Default::default()
            },
        )
        .expect("register");
        let mut legacy: OkrContract = toml::from_str(bad_toml).expect("raw deserialize");
        legacy.deid = p.deid.clone();
        let save_err = save_okr_contract(&storage, &p.deid, legacy.clone(), Some("lead"))
            .expect_err("save must reject unknown metric_key");
        assert!(save_err.to_string().contains("未知 metric_key"));

        let now = Utc::now().to_rfc3339();
        legacy.schema_version = DE_OKR_SCHEMA_VERSION.to_string();
        legacy.created_at = now.clone();
        legacy.updated_at = now.clone();
        append_okr_event(
            &storage,
            &p.deid,
            EVENT_OKR_SET,
            &now,
            serde_json::to_value(&legacy).expect("serialize legacy"),
        )
        .expect("append legacy event");

        let kpi = compute_employee_kpi(&storage, &p.deid, None, None).expect("kpi");
        let eval = evaluate_employee_okr(&storage, &p.deid, Some("2026-Q4"), &kpi)
            .expect("eval")
            .expect("some");
        assert!(eval.veto_triggered);
        assert!(!eval.counter_results[0].passed);
        assert!(eval.recommendation.reasons[0].contains("fail-closed"));
    }
}
