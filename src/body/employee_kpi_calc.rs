//! 数字员工五维 KPI 确定性聚合引擎 (`employee_kpi_calc` — RFC 32 M1)
//!
//! 从 `work_receipt` / `audit_events` / `delegation` / `hook_telemetry` / `fde_gap_signal` / `fde_role_lifecycle`
//! 零 LLM Token 确定性汇总五维 KPI，供 `employee_okr_kpi` 与 `employee_report` 复用。

use std::collections::BTreeSet;

use agent_body_sdk::EventQueryFilter;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::body::employee_identity::{
    employee_match_identifiers, require_employee, DigitalEmployeeProfile, TimelineMarker,
};
use crate::body::employee_okr_kpi::{
    default_time_window, in_window, KpiAutonomy, KpiDelivery, KpiEconomics, KpiEvolution,
    KpiFiveDimReport, KpiSafety,
};
use crate::body::work_receipt::list_work_receipts;
use crate::coordination::delegation::{DelegationContract, DelegationStatus, DELEGATION_STREAM};
use crate::ecosystem::role_pack::FDE_ROLE_LIFECYCLE_STREAM;
use crate::ecosystem::role_pack_m3::FDE_GAP_SIGNAL_STREAM;
use crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM;
use crate::storage::models::AuditQueryFilter;
use crate::storage::Storage;

fn detail_mentions_any(detail: &str, ids: &BTreeSet<String>, sessions: &BTreeSet<String>) -> bool {
    let lower = detail.to_ascii_lowercase();
    if ids.iter().any(|id| !id.is_empty() && lower.contains(id)) {
        return true;
    }
    sessions
        .iter()
        .any(|sid| sid.len() >= 4 && lower.contains(&sid.to_ascii_lowercase()))
}

fn compute_kpi_for_profile(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<KpiFiveDimReport> {
    let ids = employee_match_identifiers(profile);
    let matches_id = |raw: Option<&str>| -> bool {
        raw.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| ids.contains(&s.to_ascii_lowercase()))
            .unwrap_or(false)
    };

    let mut matched_sessions: BTreeSet<String> = BTreeSet::new();

    // 1. WorkOrderReceipt 交付证据
    let receipts = list_work_receipts(storage, 0);
    let mut closed_tickets = 0usize;
    let mut rcpt_idempotency = 0usize;
    let mut rcpt_approvals = 0usize;
    let mut rcpt_failed = 0usize;
    for r in &receipts {
        if !in_window(&r.generated_at, start, end) {
            continue;
        }
        if matches_id(r.agent_id.as_deref()) {
            closed_tickets += 1;
            rcpt_idempotency += r.idempotency_blocks;
            rcpt_approvals += r.approvals_used.len();
            rcpt_failed += r.tool_calls_summary.failed;
            if !r.session_id.trim().is_empty() {
                matched_sessions.insert(r.session_id.trim().to_string());
            }
        }
    }

    // 2. Audit events 双域审计归属
    let audit_events = storage
        .query_audit_events(&AuditQueryFilter {
            limit: 5000,
            ..Default::default()
        })
        .unwrap_or_default();
    let mut total_tool_calls = 0usize;
    let mut succeeded_tool_calls = 0usize;
    let mut failed_tool_calls = 0usize;
    let mut denied_audit_events = 0usize;
    let mut rollback_count = 0usize;
    for ev in &audit_events {
        if !in_window(&ev.created_at, start, end) {
            continue;
        }
        let by_actor = matches_id(Some(&ev.actor_id));
        let by_session =
            !ev.session_id.trim().is_empty() && matched_sessions.contains(ev.session_id.trim());
        if !(by_actor || by_session) {
            continue;
        }
        if !ev.session_id.trim().is_empty() {
            matched_sessions.insert(ev.session_id.trim().to_string());
        }
        total_tool_calls += 1;
        match ev.outcome.to_ascii_lowercase().as_str() {
            "success" | "ok" | "allow" | "allowed" | "recovered" | "verified" => {
                succeeded_tool_calls += 1;
            }
            "blocked" | "denied" | "deny" => denied_audit_events += 1,
            "failed" | "error" | "fail" | "timeout" => failed_tool_calls += 1,
            _ => {}
        }
        let action_lower = ev.action.to_ascii_lowercase();
        if action_lower.contains("rollback") || action_lower.contains("compensate") {
            rollback_count += 1;
        }
    }

    let first_pass_rate = if total_tool_calls > 0 {
        succeeded_tool_calls as f64 / total_tool_calls as f64
    } else if closed_tickets > 0 {
        if rcpt_failed == 0 {
            1.0
        } else {
            (closed_tickets as f64 / (closed_tickets + rcpt_failed) as f64).clamp(0.0, 1.0)
        }
    } else {
        0.0
    };
    let delivery_score = ((first_pass_rate * 70.0)
        + ((closed_tickets as f64).min(10.0) / 10.0 * 30.0))
        .clamp(0.0, 100.0);

    // 3. Task claim & Delegation
    let claim_events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(DELEGATION_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .unwrap_or_default();
    let mut active_task_claims = 0usize;
    let mut delegations_completed = 0usize;
    for ev in &claim_events {
        if !in_window(&ev.occurred_at, start, end) {
            continue;
        }
        if let Ok(dlg) = serde_json::from_value::<DelegationContract>(ev.payload.clone()) {
            if (matches_id(Some(&dlg.parent_agent)) || matches_id(Some(&dlg.child_agent)))
                && dlg.status == DelegationStatus::Completed
            {
                delegations_completed += 1;
            }
        } else if matches_id(ev.payload.get("agent_id").and_then(Value::as_str))
            && ev.event_type.contains("claim")
        {
            active_task_claims += 1;
        }
    }

    // 4. Hook telemetry（按 matched_sessions 与员工标识归属，防多员工串账）
    let ht_events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .unwrap_or_default();
    let mut est_tokens_saved = 0u64;
    let mut saved_bytes = 0u64;
    let mut loop_breaker_triggers = 0usize;
    let mut budget_guard_triggers = 0usize;
    let mut taint_or_window_blocks = 0usize;
    for ev in &ht_events {
        if !in_window(&ev.occurred_at, start, end) {
            continue;
        }
        let kind = ev.payload.get("kind").and_then(Value::as_str).unwrap_or("");
        let tool = ev
            .payload
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let detail = ev
            .payload
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("");
        let outcome = ev
            .payload
            .get("outcome")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !detail_mentions_any(detail, &ids, &matched_sessions)
            && !detail_mentions_any(tool, &ids, &matched_sessions)
        {
            continue;
        }
        est_tokens_saved += ev
            .payload
            .get("est_tokens_saved")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        saved_bytes += ev
            .payload
            .get("saved_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        match kind {
            "loop_breaker" => loop_breaker_triggers += 1,
            "budget_guard" => budget_guard_triggers += 1,
            "change_window_guard" | "temporal_policy_guard"
                if outcome.eq_ignore_ascii_case("blocked")
                    || outcome.eq_ignore_ascii_case("denied") =>
            {
                taint_or_window_blocks += 1;
            }
            _ => {}
        }
    }

    // 5. RFC 31 FDE 知识盲区与考卷通过率
    let bound_role = profile.current_role.as_ref().map(|r| r.role_id.as_str());
    let gap_events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(FDE_GAP_SIGNAL_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .unwrap_or_default();
    let mut knowledge_gap_signals = 0usize;
    let mut zero_hit_count = 0usize;
    let mut handoff_escalations = 0usize;
    let mut pending_supersedes = 0usize;
    for ev in &gap_events {
        if !in_window(&ev.occurred_at, start, end) {
            continue;
        }
        let ev_role = ev.payload.get("role_id").and_then(Value::as_str);
        let ev_deid = ev
            .payload
            .get("meta")
            .and_then(|m| m.get("deid"))
            .and_then(Value::as_str);
        let matched = matches_id(ev_deid) || (bound_role.is_some() && ev_role == bound_role);
        if !matched {
            continue;
        }
        knowledge_gap_signals += 1;
        match ev.payload.get("kind").and_then(Value::as_str).unwrap_or("") {
            "zero_hit" => zero_hit_count += 1,
            "handoff_escalated" => handoff_escalations += 1,
            "supersedes_conflict" => pending_supersedes += 1,
            _ => {}
        }
    }

    let mut exam_pass_rate: Option<f64> = None;
    if let Some(rid) = bound_role {
        let role_events = storage
            .provider()
            .event_query(&EventQueryFilter {
                stream: Some(FDE_ROLE_LIFECYCLE_STREAM.to_string()),
                limit: 0,
                ..Default::default()
            })
            .unwrap_or_default();
        let mut exams_total = 0usize;
        let mut exams_passed = 0usize;
        for ev in &role_events {
            let er = ev
                .payload
                .get("role_id")
                .and_then(Value::as_str)
                .or(ev.entity_id.as_deref());
            if er == Some(rid) {
                if ev.event_type == "role_exam_passed" {
                    exams_total += 1;
                    exams_passed += 1;
                } else if ev.event_type == "role_exam_failed" {
                    exams_total += 1;
                }
            }
        }
        if exams_total > 0 {
            exam_pass_rate = Some(exams_passed as f64 / exams_total as f64);
        }
    }

    let has_workload = closed_tickets > 0
        || total_tool_calls > 0
        || delegations_completed > 0
        || active_task_claims > 0;
    let has_telemetry = est_tokens_saved > 0
        || saved_bytes > 0
        || budget_guard_triggers > 0
        || loop_breaker_triggers > 0
        || taint_or_window_blocks > 0;

    let redline_breaches = denied_audit_events + taint_or_window_blocks;
    let rollback_rate = if closed_tickets > 0 {
        rollback_count as f64 / closed_tickets as f64
    } else {
        0.0
    };
    let veto_breached = redline_breaches > 0;
    let safety_score = if veto_breached {
        (40.0 - (redline_breaches as f64 * 10.0)).max(0.0)
    } else if !has_workload {
        0.0
    } else {
        100.0
    };

    let denom_closure = closed_tickets + handoff_escalations;
    let independent_closure_rate = if denom_closure > 0 {
        closed_tickets as f64 / denom_closure as f64
    } else if total_tool_calls > 0 {
        first_pass_rate
    } else {
        0.0
    };
    let autonomy_score = if !has_workload {
        0.0
    } else {
        (independent_closure_rate * 85.0 + 15.0 - (loop_breaker_triggers as f64 * 10.0))
            .clamp(0.0, 100.0)
    };

    let budget_compliance_rate = if budget_guard_triggers == 0 {
        1.0
    } else {
        (1.0 - (budget_guard_triggers as f64 * 0.15)).clamp(0.0, 1.0)
    };
    let economics_score = if !has_workload && !has_telemetry {
        0.0
    } else if !has_telemetry {
        40.0
    } else {
        (budget_compliance_rate * 80.0
            + ((est_tokens_saved as f64).min(50_000.0) / 50_000.0 * 20.0))
            .clamp(0.0, 100.0)
    };

    let exam_bonus = exam_pass_rate.unwrap_or(0.5) * 40.0;
    let evolution_score = if !has_workload && exam_pass_rate.is_none() && knowledge_gap_signals == 0
    {
        0.0
    } else if exam_pass_rate.is_none() && knowledge_gap_signals == 0 {
        50.0
    } else {
        (60.0 + exam_bonus - (zero_hit_count as f64 * 4.0) - (pending_supersedes as f64 * 5.0))
            .clamp(0.0, 100.0)
    };

    let overall_score = (delivery_score * 0.25
        + safety_score * 0.25
        + autonomy_score * 0.20
        + economics_score * 0.15
        + evolution_score * 0.15)
        .clamp(0.0, 100.0);

    let brain_markers: Vec<TimelineMarker> = profile
        .timeline_markers
        .iter()
        .filter(|m| {
            matches!(m.marker_type.as_str(), "brain_changed" | "role_switched")
                && in_window(&m.occurred_at, start, end)
        })
        .cloned()
        .collect();

    Ok(KpiFiveDimReport {
        deid: profile.deid.clone(),
        badge: profile.badge.clone(),
        window_start: start.to_rfc3339(),
        window_end: end.to_rfc3339(),
        overall_score: (overall_score * 100.0).round() / 100.0,
        delivery: KpiDelivery {
            closed_tickets,
            total_tool_calls,
            succeeded_tool_calls,
            failed_tool_calls,
            first_pass_rate: (first_pass_rate * 10000.0).round() / 10000.0,
            score: (delivery_score * 100.0).round() / 100.0,
        },
        safety: KpiSafety {
            redline_breaches,
            denied_audit_events,
            idempotency_blocks: rcpt_idempotency,
            taint_or_window_blocks,
            approvals_used: rcpt_approvals,
            rollback_count,
            rollback_rate: (rollback_rate * 10000.0).round() / 10000.0,
            veto_breached,
            score: (safety_score * 100.0).round() / 100.0,
        },
        autonomy: KpiAutonomy {
            independent_closure_rate: (independent_closure_rate * 10000.0).round() / 10000.0,
            handoff_escalations,
            active_task_claims,
            delegations_completed,
            loop_breaker_triggers,
            score: (autonomy_score * 100.0).round() / 100.0,
        },
        economics: KpiEconomics {
            est_tokens_saved,
            saved_bytes,
            budget_guard_triggers,
            budget_compliance_rate: (budget_compliance_rate * 10000.0).round() / 10000.0,
            score: (economics_score * 100.0).round() / 100.0,
        },
        evolution: KpiEvolution {
            knowledge_gap_signals,
            zero_hit_count,
            exam_pass_rate,
            pending_supersedes,
            score: (evolution_score * 100.0).round() / 100.0,
        },
        brain_markers,
        generated_at: Utc::now().to_rfc3339(),
    })
}

/// 确定性计算数字员工五维 KPI（零 LLM Token）
pub fn compute_employee_kpi(
    storage: &Storage,
    id_or_alias: &str,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<KpiFiveDimReport> {
    let profile = require_employee(storage, id_or_alias)?;
    let (start, end) = default_time_window(24 * 7, since, until)?;
    compute_kpi_for_profile(storage, &profile, start, end)
}

/// 确定性指标键白名单（`auto_metric` KR 与 `counter_metrics` 唯一真相源）
pub const KNOWN_AUTO_METRIC_KEYS: &[&str] = &[
    "closed_tickets",
    "first_pass_rate",
    "tool_success_rate",
    "redline_breach_count",
    "redline_breaches",
    "rollback_rate",
    "idempotency_blocks",
    "independent_closure_rate",
    "handoff_escalations",
    "loop_breaker_triggers",
    "est_tokens_saved",
    "budget_compliance_rate",
    "knowledge_gap_signals",
    "zero_hit_count",
    "exam_pass_rate",
    "overall_kpi_score",
];

/// 判断指标键是否在确定性指标字典中
pub fn is_known_auto_metric_key(metric_key: &str) -> bool {
    let norm = metric_key.trim().to_ascii_lowercase();
    KNOWN_AUTO_METRIC_KEYS.contains(&norm.as_str())
}

/// 确定性指标字典（`auto_metric` KR 与 `counter_metrics` 唯一真相源）
pub fn lookup_auto_metric(kpi: &KpiFiveDimReport, metric_key: &str) -> Option<f64> {
    match metric_key.trim().to_ascii_lowercase().as_str() {
        "closed_tickets" => Some(kpi.delivery.closed_tickets as f64),
        "first_pass_rate" | "tool_success_rate" => Some(kpi.delivery.first_pass_rate),
        "redline_breach_count" | "redline_breaches" => Some(kpi.safety.redline_breaches as f64),
        "rollback_rate" => Some(kpi.safety.rollback_rate),
        "idempotency_blocks" => Some(kpi.safety.idempotency_blocks as f64),
        "independent_closure_rate" => Some(kpi.autonomy.independent_closure_rate),
        "handoff_escalations" => Some(kpi.autonomy.handoff_escalations as f64),
        "loop_breaker_triggers" => Some(kpi.autonomy.loop_breaker_triggers as f64),
        "est_tokens_saved" => Some(kpi.economics.est_tokens_saved as f64),
        "budget_compliance_rate" => Some(kpi.economics.budget_compliance_rate),
        "knowledge_gap_signals" => Some(kpi.evolution.knowledge_gap_signals as f64),
        "zero_hit_count" => Some(kpi.evolution.zero_hit_count as f64),
        "exam_pass_rate" => kpi.evolution.exam_pass_rate,
        "overall_kpi_score" => Some(kpi.overall_score),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::employee_identity::{register_employee, RegisterEmployeeInput};
    use crate::body::work_receipt::{generate_work_receipt, GenerateWorkReceiptInput};

    #[test]
    fn kpi_zero_activity_employee_scores_zero() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let profile = register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "test".into(),
                role_family: "dba".into(),
                seq: Some("001".into()),
                badge: None,
                display_name: "Zero Activity".into(),
                owner: None,
                role_id: None,
                brain_ref: None,
                autonomy_tier: None,
                legacy_agent_ids: Vec::new(),
            },
        )?;
        let kpi = compute_employee_kpi(&storage, &profile.deid, None, None)?;
        assert_eq!(kpi.overall_score, 0.0);
        assert_eq!(kpi.safety.score, 0.0);
        assert_eq!(kpi.autonomy.score, 0.0);
        assert_eq!(kpi.economics.score, 0.0);
        assert_eq!(kpi.evolution.score, 0.0);
        Ok(())
    }

    #[test]
    fn kpi_single_ticket_without_telemetry_or_exam_stays_below_80() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let profile = register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "test".into(),
                role_family: "dba".into(),
                seq: Some("002".into()),
                badge: None,
                display_name: "Single Ticket".into(),
                owner: None,
                role_id: None,
                brain_ref: None,
                autonomy_tier: None,
                legacy_agent_ids: Vec::new(),
            },
        )?;
        generate_work_receipt(
            &storage,
            &GenerateWorkReceiptInput {
                session_id: "s-rcpt-001".into(),
                ticket_ref: Some("TICKET-001".into()),
                agent_id: Some(profile.deid.clone()),
                modified_files: Vec::new(),
                brain_client: Some("claude".into()),
                generated_at: Some(Utc::now().to_rfc3339()),
            },
        )?;
        let kpi = compute_employee_kpi(&storage, &profile.deid, None, None)?;
        assert!(
            kpi.overall_score < 80.0,
            "expected < 80.0 without telemetry/exam, got {}",
            kpi.overall_score
        );
        assert!(kpi.overall_score > 50.0);
        Ok(())
    }
}
