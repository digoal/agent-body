//! 数字员工 HR 运营漏斗与 PIP 辅导计划引擎 (`employee_hr_ops`)
//!
//! 严守零膨胀与零内置 LLM 红线：
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零新增 MCP 工具、零额外 LLM Token；
//! - 复用 `kernel_event_log(stream = "de_hr_pip_plan")` 持久化 PIP 创建与结项事件；
//! - 复用 `hook_telemetry(kind = "emp_hr_pip")` 记录零 Token 遥测；
//! - `get_active_pip_evaluation` 仅输出恢复建议 (`propose_hitl_restore_active`)，绝不自动修改 `EmployeeLifecycle`；
//! - 所有自由文本字段落盘前均经 `SecretRedactor::redact_preserving_newlines` 脱敏并做 UTF-8 安全截断。

use std::collections::BTreeMap;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::body::employee_identity::{
    list_employees, require_employee, transition_employee_lifecycle, DigitalEmployeeProfile,
    EmployeeLifecycle,
};
use crate::body::employee_monthly::{build_monthly_retro, BrainAttributionSplit};
use crate::body::employee_okr_kpi::{compute_employee_kpi, default_time_window};
use crate::body::employee_review::list_performance_reviews;
use crate::body::employee_review_calibration::{compute_fleet_calibration, FleetCalibrationRow};
use crate::body::employee_self_retro::{improved_followup_count, parse_window_hours};
use crate::body::employee_shadow::{summarize_shadow_probation, ShadowReadinessPolicy};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_HR_PIP_STREAM: &str = "de_hr_pip_plan";
pub const DE_HR_FUNNEL_SCHEMA_VERSION: &str = "agent-body.de_hr_funnel.v1";
pub const EVENT_PIP_CREATED: &str = "pip.created";
pub const EVENT_PIP_CLOSED: &str = "pip.closed";
pub const TELEMETRY_KIND_HR_PIP: &str = "emp_hr_pip";

const MAX_OWNER_BYTES: usize = 120;
const MAX_REASON_BYTES: usize = 600;
const MAX_NOTE_BYTES: usize = 600;
const MAX_TELEMETRY_DETAIL_BYTES: usize = 240;

const STAGE_ORDER: &[(&str, &str)] = &[
    ("probation_in_progress", "实习考察中"),
    ("shadow_ready", "待审批转正"),
    ("active", "在岗"),
    ("pip_restricted", "PIP 辅导受限"),
    ("retired", "已退役"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipPlanCreateInput {
    pub owner: String,
    pub reason: String,
    pub target_min_kpi: f64,
    pub require_zero_redlines: bool,
    pub min_closed_tickets: usize,
    pub min_followup_improved: usize,
    pub due_days: u32,
}

impl Default for PipPlanCreateInput {
    fn default() -> Self {
        Self {
            owner: String::new(),
            reason: String::new(),
            target_min_kpi: 75.0,
            require_zero_redlines: true,
            min_closed_tickets: 3,
            min_followup_improved: 0,
            due_days: 14,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipPlanRecord {
    pub pip_id: String,
    pub deid: String,
    pub status: String,
    pub owner: String,
    pub reason: String,
    pub target_min_kpi: f64,
    pub require_zero_redlines: bool,
    pub min_closed_tickets: usize,
    pub min_followup_improved: usize,
    pub created_at: String,
    pub due_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipEvaluation {
    pub plan: PipPlanRecord,
    pub current_kpi: f64,
    pub current_redlines: usize,
    pub current_closed_tickets: usize,
    pub current_followup_improved: usize,
    pub criteria_met: bool,
    pub blockers: Vec<String>,
    pub recommended_action: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HrFunnelStage {
    pub stage: String,
    pub label: String,
    pub count: usize,
    pub employee_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HrPipelineItem {
    pub deid: String,
    pub display_name: String,
    pub role_family: String,
    pub brain_ref: String,
    pub stage: String,
    pub days_in_stage: i64,
    pub blockers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_pip_id: Option<String>,
    pub pip_ready_to_restore: bool,
    pub review_coverage_ok: bool,
    pub calibration_alerts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HrFunnelReport {
    pub schema_version: String,
    pub window: String,
    pub generated_at: String,
    pub stages: Vec<HrFunnelStage>,
    pub items: Vec<HrPipelineItem>,
    pub total_employees: usize,
    pub review_coverage_pct: f64,
    pub review_coverage_applicable: bool,
    pub active_pip_count: usize,
    pub pip_ready_count: usize,
    pub calibration_alert_count: usize,
    pub brain_attributions: Vec<BrainAttributionSplit>,
}

fn sanitize_text(raw: &str, max_bytes: usize) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(redacted.trim(), max_bytes)
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

fn parse_rfc3339(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn append_pip_event(
    storage: &Storage,
    deid: &str,
    event_type: &str,
    occurred_at: &str,
    payload: Value,
) -> Result<()> {
    let payload_str = serde_json::to_string(&payload).context("序列化 HR PIP 事件失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("pip-{}-{}", event_type, Uuid::new_v4().simple()),
        stream: DE_HR_PIP_STREAM.to_string(),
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
        .event_append(DE_HR_PIP_STREAM, &record)
        .context("写入 de_hr_pip_plan 事件流失败")
}

fn emit_hr_pip_telemetry(
    storage: &Storage,
    deid: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_HR_PIP.to_string(),
        brain_client: "agent-body".to_string(),
        tool_name: format!("emp:{deid}"),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: sanitize_text(detail, MAX_TELEMETRY_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

fn normalize_close_outcome(raw: &str) -> Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "passed" | "closed_passed" => Ok("closed_passed"),
        "extended" | "closed_extended" => Ok("closed_extended"),
        "retired" | "closed_retired" => Ok("closed_retired"),
        other => bail!(
            "无效的 PIP 结项结果 '{other}'，合法值: passed | closed_passed | extended | closed_extended | retired | closed_retired"
        ),
    }
}

fn replay_pip_plans(storage: &Storage, deid: &str) -> Result<Vec<PipPlanRecord>> {
    let filter = EventQueryFilter {
        stream: Some(DE_HR_PIP_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = storage
        .provider()
        .event_query(&filter)
        .context("查询 de_hr_pip_plan 事件流失败")?;

    let mut by_id: BTreeMap<String, PipPlanRecord> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();

    for ev in events {
        match ev.event_type.as_str() {
            EVENT_PIP_CREATED => {
                if let Ok(rec) = serde_json::from_value::<PipPlanRecord>(ev.payload) {
                    if rec.deid.eq_ignore_ascii_case(deid) {
                        if !by_id.contains_key(&rec.pip_id) {
                            order.push(rec.pip_id.clone());
                        }
                        by_id.insert(rec.pip_id.clone(), rec);
                    }
                }
            }
            EVENT_PIP_CLOSED => {
                let pip_id = ev
                    .payload
                    .get("pip_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                if let Some(plan) = by_id.get_mut(pip_id) {
                    if let Some(status) = ev.payload.get("status").and_then(Value::as_str) {
                        plan.status = status.to_string();
                    }
                    plan.closed_at = ev
                        .payload
                        .get("closed_at")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| Some(ev.occurred_at.clone()));
                    plan.close_note = ev
                        .payload
                        .get("close_note")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .filter(|s| !s.is_empty());
                }
            }
            _ => {}
        }
    }

    let mut records: Vec<PipPlanRecord> = order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect();
    records.reverse();
    Ok(records)
}

/// 为指定数字员工创建 PIP 辅导计划（零自动改生命周期）
pub fn create_pip_plan(
    storage: &Storage,
    employee_id: &str,
    input: &PipPlanCreateInput,
) -> Result<PipPlanRecord> {
    let profile = require_employee(storage, employee_id)?;
    let owner = sanitize_text(&input.owner, MAX_OWNER_BYTES);
    if owner.is_empty() {
        bail!("PIP 负责人 owner 不能为空");
    }
    let reason = sanitize_text(&input.reason, MAX_REASON_BYTES);
    if reason.is_empty() {
        bail!("PIP 原因 reason 不能为空");
    }

    let target_min_kpi = if input.target_min_kpi.is_finite() {
        input.target_min_kpi.clamp(0.0, 100.0)
    } else {
        75.0
    };
    let due_days = input.due_days.clamp(1, 365);
    let now = Utc::now();
    let created_at = now.to_rfc3339();
    let due_at = (now + Duration::days(i64::from(due_days))).to_rfc3339();
    let pip_id = format!("pip_{}", &Uuid::new_v4().simple().to_string()[..12]);

    let record = PipPlanRecord {
        pip_id: pip_id.clone(),
        deid: profile.deid.clone(),
        status: "open".to_string(),
        owner: owner.clone(),
        reason,
        target_min_kpi,
        require_zero_redlines: input.require_zero_redlines,
        min_closed_tickets: input.min_closed_tickets,
        min_followup_improved: input.min_followup_improved,
        created_at: created_at.clone(),
        due_at,
        closed_at: None,
        close_note: None,
    };

    let payload = serde_json::to_value(&record).context("序列化 PipPlanRecord 失败")?;
    append_pip_event(storage, &profile.deid, EVENT_PIP_CREATED, &created_at, payload)?;
    // 若员工处于 Probation 或 Active，自动流转为 PipRestricted；若已是 PipRestricted 则避免重复流转。
    if matches!(
        profile.lifecycle,
        EmployeeLifecycle::Probation | EmployeeLifecycle::Active
    ) {
        transition_employee_lifecycle(
            storage,
            &profile.deid,
            EmployeeLifecycle::PipRestricted,
            Some(&format!("pip_started:{pip_id}")),
            Some(&owner),
            Some(&pip_id),
        )?;
    }
    emit_hr_pip_telemetry(
        storage,
        &profile.deid,
        "created",
        "created",
        &format!("pip_id={pip_id} owner={owner} due_days={due_days}"),
    );
    Ok(record)
}

/// 快速判断数字员工是否存在 `status == "open"` 的活跃 PIP 计划（供 CEO 风险敞口与漏斗双重兜底）。
pub fn has_open_pip_plan(storage: &Storage, deid: &str) -> bool {
    replay_pip_plans(storage, deid)
        .map(|plans| plans.iter().any(|p| p.status == "open"))
        .unwrap_or(false)
}

/// 查询数字员工全部 PIP 计划（最新创建在前）
pub fn list_pip_plans(storage: &Storage, employee_id: &str) -> Result<Vec<PipPlanRecord>> {
    let profile = require_employee(storage, employee_id)?;
    replay_pip_plans(storage, &profile.deid)
}

/// 评估数字员工当前活跃（`status == "open"`）PIP 计划是否达标（绝不修改生命周期）
pub fn get_active_pip_evaluation(
    storage: &Storage,
    employee_id: &str,
    window: &str,
) -> Result<Option<PipEvaluation>> {
    let profile = require_employee(storage, employee_id)?;
    let plans = replay_pip_plans(storage, &profile.deid)?;
    let Some(plan) = plans.into_iter().find(|p| p.status == "open") else {
        return Ok(None);
    };

    let hours = parse_window_hours(window);
    let (start, end) = default_time_window(hours, None, None)?;
    let kpi = compute_employee_kpi(
        storage,
        &profile.deid,
        Some(&start.to_rfc3339()),
        Some(&end.to_rfc3339()),
    )?;
    let current_followup_improved = improved_followup_count(storage, &profile.deid, window);

    let current_kpi = kpi.overall_score;
    let shadow_policy_breaches =
        summarize_shadow_probation(storage, &profile.deid, &ShadowReadinessPolicy::default())
            .map(|s| s.policy_breach_count)
            .unwrap_or(0);
    let current_redlines = kpi.safety.redline_breaches.saturating_add(shadow_policy_breaches);
    let current_closed_tickets = kpi.delivery.closed_tickets;

    let mut blockers = Vec::new();
    if current_kpi + 1e-9 < plan.target_min_kpi {
        blockers.push(format!(
            "KPI 未达标：当前 {:.1} < 目标 {:.1}",
            current_kpi, plan.target_min_kpi
        ));
    }
    if plan.require_zero_redlines && current_redlines > 0 {
        blockers.push(format!(
            "存在安全红线违规：当前 {} 次（要求 0 次）",
            current_redlines
        ));
    }
    if current_closed_tickets < plan.min_closed_tickets {
        blockers.push(format!(
            "闭环工单数不足：当前 {} < 要求 {}",
            current_closed_tickets, plan.min_closed_tickets
        ));
    }
    if current_followup_improved < plan.min_followup_improved {
        blockers.push(format!(
            "复盘跟进改善项不足：当前 {} < 要求 {}",
            current_followup_improved, plan.min_followup_improved
        ));
    }

    let criteria_met = blockers.is_empty();
    let recommended_action = if criteria_met {
        "propose_hitl_restore_active".to_string()
    } else {
        "continue_coaching".to_string()
    };

    Ok(Some(PipEvaluation {
        plan,
        current_kpi,
        current_redlines,
        current_closed_tickets,
        current_followup_improved,
        criteria_met,
        blockers,
        recommended_action,
    }))
}

/// 关闭指定 PIP 计划并记录不可变结项事件
pub fn close_pip_plan(
    storage: &Storage,
    employee_id: &str,
    pip_id: &str,
    outcome: &str,
    note: &str,
) -> Result<PipPlanRecord> {
    let profile = require_employee(storage, employee_id)?;
    let status = normalize_close_outcome(outcome)?;
    let pip_needle = pip_id.trim();
    if pip_needle.is_empty() {
        bail!("pip_id 不能为空");
    }

    let plans = replay_pip_plans(storage, &profile.deid)?;
    let Some(mut plan) = plans.into_iter().find(|p| p.pip_id == pip_needle) else {
        bail!("未找到数字员工 {} 的 PIP 计划: {pip_needle}", profile.deid);
    };
    if plan.status != "open" {
        bail!(
            "PIP 计划 {pip_needle} 当前状态为 '{}'，不可重复关闭",
            plan.status
        );
    }

    let closed_at = Utc::now().to_rfc3339();
    let clean_note = sanitize_text(note, MAX_NOTE_BYTES);
    let close_note = if clean_note.is_empty() {
        None
    } else {
        Some(clean_note.clone())
    };

    let payload = json!({
        "pip_id": plan.pip_id,
        "deid": profile.deid,
        "status": status,
        "closed_at": closed_at,
        "close_note": close_note,
    });
    append_pip_event(storage, &profile.deid, EVENT_PIP_CLOSED, &closed_at, payload)?;
    emit_hr_pip_telemetry(
        storage,
        &profile.deid,
        status,
        status,
        &format!("pip_id={pip_needle} status={status}"),
    );

    plan.status = status.to_string();
    plan.closed_at = Some(closed_at);
    plan.close_note = close_note;
    Ok(plan)
}

fn days_since_latest_marker(profile: &DigitalEmployeeProfile, now: DateTime<Utc>) -> i64 {
    let ts_opt = profile
        .timeline_markers
        .iter()
        .rev()
        .filter_map(|m| parse_rfc3339(&m.occurred_at))
        .next()
        .or_else(|| parse_rfc3339(&profile.created_at))
        .or_else(|| parse_rfc3339(&profile.updated_at));
    match ts_opt {
        Some(ts) => now.signed_duration_since(ts).num_days().max(0),
        None => 0,
    }
}

fn build_calibration_alerts(row: Option<&FleetCalibrationRow>) -> Vec<String> {
    let Some(r) = row else {
        return Vec::new();
    };
    let mut alerts = Vec::new();
    if r.veto_triggered {
        alerts.push(format!("反指标/安全红线否决（period={}）", r.period));
    }
    if r.drift_alert_count > 0 {
        alerts.push(format!(
            "考评校准偏差告警 {} 项（period={}）",
            r.drift_alert_count, r.period
        ));
    }
    alerts
}

/// 构建数字员工 HR 五阶段漏斗总览报告
pub fn build_hr_funnel_report(storage: &Storage, window: &str) -> Result<HrFunnelReport> {
    let hours = parse_window_hours(window);
    let (start, end) = default_time_window(hours, None, None)?;
    let start_s = start.to_rfc3339();
    let end_s = end.to_rfc3339();
    let now = Utc::now();

    let employees = list_employees(storage, None, None)?;
    let calibration = compute_fleet_calibration(storage, None).ok();
    let cal_map: BTreeMap<String, &FleetCalibrationRow> = calibration
        .as_ref()
        .map(|summary| {
            summary
                .rows
                .iter()
                .map(|r| (r.deid.to_ascii_lowercase(), r))
                .collect()
        })
        .unwrap_or_default();

    let mut stage_ids: BTreeMap<&'static str, Vec<String>> = STAGE_ORDER
        .iter()
        .map(|(key, _)| (*key, Vec::new()))
        .collect();
    let mut items = Vec::with_capacity(employees.len());
    let mut brain_attributions = Vec::new();

    let mut review_required_count = 0usize;
    let mut review_covered_count = 0usize;
    let mut active_pip_count = 0usize;
    let mut pip_ready_count = 0usize;
    let mut calibration_alert_count = 0usize;

    let shadow_policy = ShadowReadinessPolicy::default();

    for emp in &employees {
        let mut blockers = Vec::new();
        let mut active_pip_id = None;
        let mut pip_ready_to_restore = false;

        let mut stage_key: &'static str = match emp.lifecycle {
            EmployeeLifecycle::Probation => match summarize_shadow_probation(storage, &emp.deid, &shadow_policy) {
                Ok(summary) if summary.ready_to_graduate => "shadow_ready",
                Ok(summary) => {
                    blockers.extend(summary.blockers);
                    "probation_in_progress"
                }
                Err(err) => {
                    blockers.push(format!("影子实习摘要读取失败: {err}"));
                    "probation_in_progress"
                }
            },
            EmployeeLifecycle::Active => "active",
            EmployeeLifecycle::PipRestricted => "pip_restricted",
            EmployeeLifecycle::Retired => "retired",
        };

        if let Ok(Some(pip_eval)) = get_active_pip_evaluation(storage, &emp.deid, window) {
            active_pip_count += 1;
            active_pip_id = Some(pip_eval.plan.pip_id.clone());
            pip_ready_to_restore = pip_eval.criteria_met;
            if stage_key != "retired" {
                stage_key = "pip_restricted";
            }
            if pip_eval.criteria_met {
                pip_ready_count += 1;
            } else {
                blockers.extend(pip_eval.blockers);
            }
        }

        let review_coverage_ok = match emp.lifecycle {
            EmployeeLifecycle::Probation | EmployeeLifecycle::Retired if active_pip_id.is_none() => true,
            EmployeeLifecycle::Active | EmployeeLifecycle::PipRestricted | EmployeeLifecycle::Probation | EmployeeLifecycle::Retired => {
                review_required_count += 1;
                let has_review = list_performance_reviews(storage, &emp.deid, None, Some("manager"))
                    .map(|list| !list.is_empty())
                    .unwrap_or(false);
                if has_review {
                    review_covered_count += 1;
                }
                has_review
            }
        };

        let cal_alerts = build_calibration_alerts(cal_map.get(&emp.deid.to_ascii_lowercase()).copied());
        calibration_alert_count += cal_alerts.len();

        if emp.brain_history.len() >= 2 {
            if let Ok(kpi) = compute_employee_kpi(storage, &emp.deid, Some(&start_s), Some(&end_s)) {
                let retro = build_monthly_retro(storage, emp, start, end, &kpi, None, &[], &[]);
                if let Some(attr) = retro.brain_attribution {
                    brain_attributions.push(attr);
                }
            }
        }

        if let Some(bucket) = stage_ids.get_mut(stage_key) {
            bucket.push(emp.deid.clone());
        }

        let brain_ref = emp
            .current_brain
            .as_ref()
            .map(|b| b.brain_ref.clone())
            .unwrap_or_else(|| "-".to_string());

        items.push(HrPipelineItem {
            deid: emp.deid.clone(),
            display_name: emp.display_name.clone(),
            role_family: emp.role_family.clone(),
            brain_ref,
            stage: stage_key.to_string(),
            days_in_stage: days_since_latest_marker(emp, now),
            blockers,
            active_pip_id,
            pip_ready_to_restore,
            review_coverage_ok,
            calibration_alerts: cal_alerts,
        });
    }

    let stages = STAGE_ORDER
        .iter()
        .map(|(key, label)| {
            let ids = stage_ids.remove(key).unwrap_or_default();
            HrFunnelStage {
                stage: (*key).to_string(),
                label: (*label).to_string(),
                count: ids.len(),
                employee_ids: ids,
            }
        })
        .collect();

    let review_coverage_applicable = review_required_count > 0;
    let review_coverage_pct = if !review_coverage_applicable {
        0.0
    } else {
        round2((review_covered_count as f64 / review_required_count as f64) * 100.0)
    };

    Ok(HrFunnelReport {
        schema_version: DE_HR_FUNNEL_SCHEMA_VERSION.to_string(),
        window: window.trim().to_string(),
        generated_at: now.to_rfc3339(),
        stages,
        items,
        total_employees: employees.len(),
        review_coverage_pct,
        review_coverage_applicable,
        active_pip_count,
        pip_ready_count,
        calibration_alert_count,
        brain_attributions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::employee_identity::{
        register_employee, transition_employee_lifecycle, RegisterEmployeeInput,
    };
    use tempfile::TempDir;

    fn temp_storage() -> Result<(TempDir, Storage)> {
        let dir = TempDir::new()?;
        let storage = Storage::open(&dir.path().join("hr_ops_test.db"))?;
        Ok((dir, storage))
    }

    fn seed_employee(storage: &Storage, seq: &str, name: &str) -> Result<DigitalEmployeeProfile> {
        register_employee(
            storage,
            &RegisterEmployeeInput {
                tenant: "acme".to_string(),
                role_family: "sre".to_string(),
                seq: Some(seq.to_string()),
                badge: None,
                display_name: name.to_string(),
                owner: Some("hr-lead".to_string()),
                role_id: None,
                brain_ref: Some("claude-code:sonnet-4".to_string()),
                autonomy_tier: None,
                legacy_agent_ids: Vec::new(),
            },
        )
    }

    #[test]
    fn pip_lifecycle_create_list_evaluate_close() -> Result<()> {
        let (_dir, storage) = temp_storage()?;
        let emp = seed_employee(&storage, "001", "Alice SRE")?;
        transition_employee_lifecycle(
            &storage,
            &emp.deid,
            EmployeeLifecycle::PipRestricted,
            Some("test pip"),
            Some("hr-lead"),
            None,
        )?;

        let created = create_pip_plan(
            &storage,
            &emp.deid,
            &PipPlanCreateInput {
                owner: "hr-lead".to_string(),
                reason: "KPI 偏低，需要辅导".to_string(),
                target_min_kpi: 80.0,
                require_zero_redlines: true,
                min_closed_tickets: 3,
                min_followup_improved: 1,
                due_days: 14,
            },
        )?;
        assert_eq!(created.status, "open");
        assert_eq!(created.deid, emp.deid);

        let listed = list_pip_plans(&storage, &emp.deid)?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].pip_id, created.pip_id);

        let eval = get_active_pip_evaluation(&storage, &emp.deid, "30d")?;
        let Some(eval) = eval else {
            bail!("expected active pip evaluation");
        };
        assert!(!eval.criteria_met);
        assert_eq!(eval.recommended_action, "continue_coaching");
        assert!(!eval.blockers.is_empty());

        // 确认评估未自动更改生命周期
        let refreshed = require_employee(&storage, &emp.deid)?;
        assert_eq!(refreshed.lifecycle, EmployeeLifecycle::PipRestricted);

        let closed = close_pip_plan(&storage, &emp.deid, &created.pip_id, "passed", "达标结项")?;
        assert_eq!(closed.status, "closed_passed");
        assert!(closed.closed_at.is_some());

        // 重复关闭应报错
        assert!(close_pip_plan(&storage, &emp.deid, &created.pip_id, "retired", "dup").is_err());

        // 关闭后无活跃 PIP
        assert!(get_active_pip_evaluation(&storage, &emp.deid, "30d")?.is_none());
        Ok(())
    }

    #[test]
    fn pip_validation_and_clamping() -> Result<()> {
        let (_dir, storage) = temp_storage()?;
        let emp = seed_employee(&storage, "002", "Bob SRE")?;

        assert!(create_pip_plan(
            &storage,
            &emp.deid,
            &PipPlanCreateInput {
                owner: "   ".to_string(),
                reason: "valid".to_string(),
                ..Default::default()
            }
        )
        .is_err());

        let plan = create_pip_plan(
            &storage,
            &emp.deid,
            &PipPlanCreateInput {
                owner: "lead".to_string(),
                reason: "clamp check".to_string(),
                target_min_kpi: 150.0,
                require_zero_redlines: false,
                min_closed_tickets: 0,
                min_followup_improved: 0,
                due_days: 999,
            },
        )?;
        assert_eq!(plan.target_min_kpi, 100.0);
        assert!(!plan.due_at.is_empty());
        Ok(())
    }

    #[test]
    fn hr_funnel_always_emits_five_ordered_stages() -> Result<()> {
        let (_dir, storage) = temp_storage()?;
        let e1 = seed_employee(&storage, "010", "Probation One")?;
        let e2 = seed_employee(&storage, "011", "Active One")?;
        transition_employee_lifecycle(
            &storage,
            &e2.deid,
            EmployeeLifecycle::Active,
            Some("graduated"),
            Some("hr-lead"),
            None,
        )?;

        let report = build_hr_funnel_report(&storage, "30d")?;
        assert_eq!(report.schema_version, DE_HR_FUNNEL_SCHEMA_VERSION);
        assert_eq!(report.total_employees, 2);
        let stage_keys: Vec<&str> = report.stages.iter().map(|s| s.stage.as_str()).collect();
        assert_eq!(
            stage_keys,
            vec![
                "probation_in_progress",
                "shadow_ready",
                "active",
                "pip_restricted",
                "retired",
            ]
        );
        assert!(report.stages[0].employee_ids.contains(&e1.deid));
        assert!(report.stages[2].employee_ids.contains(&e2.deid));
        assert_eq!(report.review_coverage_pct, 0.0);
        Ok(())
    }
}
