//! RFC 34 — 数字员工高管经营简报（Executive Brief）与 ROI / 风险敞口聚合引擎。
//!
//! 关键设计保证：
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零新增外部依赖、零内置 LLM Token 消耗；
//! - 复用 `compute_fleet_summary`、`list_employees`、`evaluate_employee_okr`、
//!   `evaluate_effective_autonomy`、`list_pending_approvals` 与 `employee_self_retro`；
//! - 所有财务估算公式透明可审计，除零与非有限浮点数全部安全兜底为 `0.0`；
//! - 产出零 Token `hook_telemetry(kind = "emp_exec_brief")`。

use std::collections::BTreeMap;

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::body::approval::list_pending_approvals;
use crate::body::employee_fleet::{compute_fleet_summary, FleetEmployeeRow, FleetQueryOptions};
use crate::body::employee_hr_ops::has_open_pip_plan;
use crate::body::employee_identity::{
    employee_match_identifiers, list_employees, EmployeeLifecycle,
};
use crate::body::employee_lease::evaluate_effective_autonomy;
use crate::body::employee_okr_kpi::{
    compute_employee_kpi, default_time_window, evaluate_employee_okr, in_window,
    load_latest_okr_contract, OkrVerdict,
};
use crate::body::employee_self_retro::{build_fleet_self_retro_summary, parse_window_hours};
use crate::body::work_receipt::list_work_receipts;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::storage::Storage;

pub const DE_EXEC_SCHEMA_VERSION: &str = "agent-body.de_exec.v1";
pub const TELEMETRY_KIND_EXEC_BRIEF: &str = "emp_exec_brief";

const DEFAULT_HUMAN_HOUR_RATE_USD: f64 = 65.0;
const DEFAULT_EST_HUMAN_MINS_PER_TICKET: f64 = 35.0;
const DEFAULT_HUMAN_REVIEW_MINS_PER_TICKET: f64 = 5.0;
const DEFAULT_HUMAN_REVIEW_MINS_PER_HITL: f64 = 5.0;
const DEFAULT_REWORK_MINS_PER_FAILURE: f64 = 15.0;
const DEFAULT_USD_PER_1M_TOKENS: f64 = 6.0;
const CONCENTRATION_WARN_THRESHOLD_PCT: f64 = 70.0;
const LEASE_EXPIRING_SECS_24H: i64 = 86_400;
const CONSERVATIVE_TOKENS_PER_TICKET_FALLBACK: u64 = 4_000;
const MAX_TELEMETRY_DETAIL_BYTES: usize = 240;

pub const EVIDENCE_MODE_MEASURED: &str = "measured";
pub const EVIDENCE_MODE_ESTIMATED: &str = "estimated";
pub const EVIDENCE_MODE_INSUFFICIENT: &str = "insufficient_evidence";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecEconomicsAssumptions {
    pub human_hour_rate_usd: f64,
    pub est_human_mins_per_ticket: f64,
    pub usd_per_1m_tokens: f64,
}

impl Default for ExecEconomicsAssumptions {
    fn default() -> Self {
        Self {
            human_hour_rate_usd: DEFAULT_HUMAN_HOUR_RATE_USD,
            est_human_mins_per_ticket: DEFAULT_EST_HUMAN_MINS_PER_TICKET,
            usd_per_1m_tokens: DEFAULT_USD_PER_1M_TOKENS,
        }
    }
}

impl ExecEconomicsAssumptions {
    fn sanitized(self) -> Self {
        let def = Self::default();
        Self {
            human_hour_rate_usd: sanitize_non_negative(
                self.human_hour_rate_usd,
                def.human_hour_rate_usd,
            ),
            est_human_mins_per_ticket: sanitize_non_negative(
                self.est_human_mins_per_ticket,
                def.est_human_mins_per_ticket,
            ),
            usd_per_1m_tokens: sanitize_non_negative(
                self.usd_per_1m_tokens,
                def.usd_per_1m_tokens,
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecGoalRollupRow {
    pub team_goal_ref: String,
    pub employee_count: usize,
    pub avg_okr_progress: f64,
    pub red_kr_count: usize,
    pub vetoed_count: usize,
    pub closed_tickets: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecBrainEconomicsRow {
    pub brain_ref: String,
    pub employee_count: usize,
    pub closed_tickets: usize,
    pub verified_tickets_count: usize,
    pub evidence_mode: String,
    pub est_tokens_used: u64,
    pub measured_tokens_used: u64,
    pub estimated_tokens_used: u64,
    pub est_token_cost_usd: f64,
    pub est_human_review_cost_usd: f64,
    pub est_rework_penalty_usd: f64,
    pub est_value_saved_usd: f64,
    pub net_roi_usd: f64,
    pub cost_per_ticket_usd: f64,
    pub avg_kpi_score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecRiskExposure {
    pub active_high_autonomy_count: usize,
    pub expiring_leases_24h: usize,
    pub vetoed_or_pip_count: usize,
    pub vetoed_or_pip_ratio: f64,
    pub single_brain_top_ref: String,
    pub single_brain_concentration_pct: f64,
    pub concentration_warning: bool,
    pub pending_hitl_count: usize,
    pub unverified_self_retro_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecSummaryReport {
    pub schema_version: String,
    pub window: String,
    pub generated_at: String,
    pub assumptions: ExecEconomicsAssumptions,
    pub total_employees: usize,
    pub active_employees: usize,
    pub total_closed_tickets: usize,
    pub verified_tickets_count: usize,
    pub evidence_mode: String,
    pub measured_tokens_used: u64,
    pub estimated_tokens_used: u64,
    pub est_human_hours_saved: f64,
    pub est_value_saved_usd: f64,
    pub est_token_cost_usd: f64,
    pub est_human_review_cost_usd: f64,
    pub est_rework_penalty_usd: f64,
    pub net_roi_usd: f64,
    pub roi_multiple: f64,
    pub cost_per_ticket_usd: f64,
    pub goal_rollups: Vec<ExecGoalRollupRow>,
    pub brain_economics: Vec<ExecBrainEconomicsRow>,
    pub risk_exposure: ExecRiskExposure,
    pub top_recommendations: Vec<String>,
}

fn sanitize_non_negative(value: f64, fallback: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        fallback
    }
}

fn round2(value: f64) -> f64 {
    if value.is_finite() {
        (value * 100.0).round() / 100.0
    } else {
        0.0
    }
}

fn round3(value: f64) -> f64 {
    if value.is_finite() {
        (value * 1000.0).round() / 1000.0
    } else {
        0.0
    }
}

fn is_high_autonomy_tier(tier: &str) -> bool {
    matches!(
        tier.trim().to_ascii_uppercase().as_str(),
        "L2" | "L2_SUPERVISED" | "L3" | "L3_AUTONOMOUS" | "L3_FORBIDDEN"
    )
}

/// 估算单个大脑的 token 消耗代理值（确定性、零 LLM 调用）：
/// - 若存在实测 `est_tokens_saved > 0`，按保守系数 `2x` 推算总消耗；
/// - 否则若有**已验证**闭环工单，按每单 `4,000` tokens 保守估算；
/// - 均为空时返回 `0`。
#[cfg(test)]
fn estimate_brain_tokens_used(est_tokens_saved: u64, verified_tickets: usize) -> u64 {
    if est_tokens_saved > 0 {
        est_tokens_saved.saturating_mul(2)
    } else {
        (verified_tickets as u64).saturating_mul(CONSERVATIVE_TOKENS_PER_TICKET_FALLBACK)
    }
}

fn classify_evidence_mode(verified_tickets: usize, measured_tokens: u64) -> &'static str {
    if verified_tickets == 0 {
        EVIDENCE_MODE_INSUFFICIENT
    } else if measured_tokens > 0 {
        EVIDENCE_MODE_MEASURED
    } else {
        EVIDENCE_MODE_ESTIMATED
    }
}

fn receipt_has_substantive_evidence(r: &crate::body::work_receipt::WorkOrderReceipt) -> bool {
    r.tool_calls_summary.total > 0
        || !r.modified_files_hashes.is_empty()
        || !r.approvals_used.is_empty()
        || !r.failure_classes.is_empty()
}

#[derive(Default)]
struct BrainEvidenceAcc {
    verified_tickets: usize,
    measured_tokens: u64,
    estimated_tokens: u64,
    hitl_approvals: usize,
    rework_incidents: usize,
}

struct GoalAcc {
    employee_count: usize,
    progress_sum: f64,
    red_kr_count: usize,
    vetoed_count: usize,
    closed_tickets: usize,
}

impl GoalAcc {
    fn new() -> Self {
        Self {
            employee_count: 0,
            progress_sum: 0.0,
            red_kr_count: 0,
            vetoed_count: 0,
            closed_tickets: 0,
        }
    }
}

/// 构建数字员工高管经营简报（ROI 核算、目标汇聚、风险敞口与可执行建议）。
pub fn build_exec_summary(
    storage: &Storage,
    window: &str,
    assumptions: Option<ExecEconomicsAssumptions>,
) -> Result<ExecSummaryReport> {
    let assumptions = assumptions.unwrap_or_default().sanitized();
    let window_hours = parse_window_hours(window);
    let (win_start, win_end) = default_time_window(window_hours, None, None)?;
    let since_s = win_start.to_rfc3339();
    let until_s = win_end.to_rfc3339();

    let fleet = compute_fleet_summary(
        storage,
        &FleetQueryOptions {
            since: Some(since_s.clone()),
            until: Some(until_s.clone()),
            include_retired: false,
            ..Default::default()
        },
    )?;

    let row_by_deid: BTreeMap<String, &FleetEmployeeRow> = fleet
        .leaderboard
        .iter()
        .map(|row| (row.deid.clone(), row))
        .collect();

    let all_employees = list_employees(storage, None, None)?;
    let live_employees: Vec<_> = all_employees
        .into_iter()
        .filter(|e| e.lifecycle != EmployeeLifecycle::Retired)
        .collect();

    let total_employees = fleet.totals.employee_count;
    let active_employees = fleet.totals.active_count;
    let total_closed_tickets = fleet.totals.total_closed_tickets;

    // ── 1. 核验工单真实证据与跨大脑诚实单位经济学 ──────────────────────────
    let window_receipts: Vec<_> = list_work_receipts(storage, 0)
        .into_iter()
        .filter(|r| in_window(&r.generated_at, win_start, win_end))
        .collect();

    let mut brain_ev_acc: BTreeMap<String, BrainEvidenceAcc> = BTreeMap::new();
    let mut emp_open_pip: BTreeMap<String, bool> = BTreeMap::new();
    for emp in &live_employees {
        let brain_ref = emp
            .current_brain
            .as_ref()
            .map(|b| b.brain_ref.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "unbound".to_string());
        let fleet_row = row_by_deid.get(&emp.deid).copied();
        let emp_tokens_saved = fleet_row.map(|r| r.est_tokens_saved).unwrap_or(0);
        let emp_redlines = fleet_row.map(|r| r.redline_breaches).unwrap_or(0);
        let ids = employee_match_identifiers(emp);

        let mut emp_rcpt_count = 0usize;
        let mut emp_verified_rcpts = 0usize;
        let mut emp_hitl_approvals = 0usize;
        let mut emp_failed_rcpts = 0usize;
        for r in &window_receipts {
            let matched = r
                .agent_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| ids.contains(&s.to_ascii_lowercase()))
                .unwrap_or(false);
            if !matched {
                continue;
            }
            emp_rcpt_count += 1;
            if receipt_has_substantive_evidence(r) {
                emp_verified_rcpts += 1;
            }
            emp_hitl_approvals += r.approvals_used.len();
            if r.tool_calls_summary.failed > 0 {
                emp_failed_rcpts += 1;
            }
        }

        // 0-tool 空工单仅在存在实测 token 证据时视为可核算工单，否则严格计 0。
        let emp_verified_tickets = if emp_verified_rcpts > 0 {
            emp_verified_rcpts
        } else if emp_rcpt_count > 0 && emp_tokens_saved > 0 {
            emp_rcpt_count
        } else {
            0
        };

        let acc = brain_ev_acc.entry(brain_ref).or_default();
        acc.verified_tickets += emp_verified_tickets;
        if emp_tokens_saved > 0 {
            acc.measured_tokens =
                acc.measured_tokens.saturating_add(emp_tokens_saved.saturating_mul(2));
        } else if emp_verified_tickets > 0 {
            acc.estimated_tokens = acc.estimated_tokens.saturating_add(
                (emp_verified_tickets as u64).saturating_mul(CONSERVATIVE_TOKENS_PER_TICKET_FALLBACK),
            );
        }
        acc.hitl_approvals += emp_hitl_approvals;
        acc.rework_incidents += emp_failed_rcpts.saturating_add(emp_redlines);

        emp_open_pip.insert(emp.deid.clone(), has_open_pip_plan(storage, &emp.deid));
    }

    let review_cost_per_min = assumptions.human_hour_rate_usd / 60.0;
    let mut brain_economics = Vec::with_capacity(fleet.by_brain.len());
    let mut sum_verified_tickets: usize = 0;
    let mut sum_measured_tokens: u64 = 0;
    let mut sum_estimated_tokens: u64 = 0;
    let mut sum_human_review_cost_raw: f64 = 0.0;
    let mut sum_rework_penalty_raw: f64 = 0.0;

    for b in &fleet.by_brain {
        let ev = brain_ev_acc.get(&b.brain_ref);
        let verified_tickets = ev.map(|a| a.verified_tickets).unwrap_or(0);
        let measured_tokens = ev.map(|a| a.measured_tokens).unwrap_or(0);
        let estimated_tokens = ev.map(|a| a.estimated_tokens).unwrap_or(0);
        let hitl_approvals = ev.map(|a| a.hitl_approvals).unwrap_or(0);
        let rework_incidents = ev.map(|a| a.rework_incidents).unwrap_or(0);
        let total_tokens = measured_tokens.saturating_add(estimated_tokens);

        sum_verified_tickets += verified_tickets;
        sum_measured_tokens = sum_measured_tokens.saturating_add(measured_tokens);
        sum_estimated_tokens = sum_estimated_tokens.saturating_add(estimated_tokens);

        let est_token_cost_usd =
            (total_tokens as f64 / 1_000_000.0) * assumptions.usd_per_1m_tokens;
        let est_human_review_cost_usd = ((verified_tickets as f64)
            * DEFAULT_HUMAN_REVIEW_MINS_PER_TICKET
            + (hitl_approvals as f64) * DEFAULT_HUMAN_REVIEW_MINS_PER_HITL)
            * review_cost_per_min;
        let est_rework_penalty_usd =
            (rework_incidents as f64) * DEFAULT_REWORK_MINS_PER_FAILURE * review_cost_per_min;
        sum_human_review_cost_raw += est_human_review_cost_usd;
        sum_rework_penalty_raw += est_rework_penalty_usd;

        let total_cost_usd =
            est_token_cost_usd + est_human_review_cost_usd + est_rework_penalty_usd;
        let (est_value_saved_usd, net_roi_usd, cost_per_ticket_usd) = if verified_tickets == 0 {
            (0.0, -total_cost_usd, 0.0)
        } else {
            let human_hours =
                (verified_tickets as f64) * (assumptions.est_human_mins_per_ticket / 60.0);
            let value = human_hours * assumptions.human_hour_rate_usd;
            (value, value - total_cost_usd, total_cost_usd / verified_tickets as f64)
        };
        let evidence_mode = classify_evidence_mode(verified_tickets, measured_tokens);

        brain_economics.push(ExecBrainEconomicsRow {
            brain_ref: b.brain_ref.clone(),
            employee_count: b.employee_count,
            closed_tickets: b.total_closed_tickets,
            verified_tickets_count: verified_tickets,
            evidence_mode: evidence_mode.to_string(),
            est_tokens_used: total_tokens,
            measured_tokens_used: measured_tokens,
            estimated_tokens_used: estimated_tokens,
            est_token_cost_usd: round2(est_token_cost_usd),
            est_human_review_cost_usd: round2(est_human_review_cost_usd),
            est_rework_penalty_usd: round2(est_rework_penalty_usd),
            est_value_saved_usd: round2(est_value_saved_usd),
            net_roi_usd: round2(net_roi_usd),
            cost_per_ticket_usd: round2(cost_per_ticket_usd),
            avg_kpi_score: round2(b.avg_overall_score),
        });
    }

    brain_economics.sort_by(|a, b| {
        b.net_roi_usd
            .partial_cmp(&a.net_roi_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.brain_ref.cmp(&b.brain_ref))
    });

    let sum_tokens_used = sum_measured_tokens.saturating_add(sum_estimated_tokens);
    let est_token_cost_usd_raw =
        (sum_tokens_used as f64 / 1_000_000.0) * assumptions.usd_per_1m_tokens;
    let total_cost_usd_raw =
        est_token_cost_usd_raw + sum_human_review_cost_raw + sum_rework_penalty_raw;
    let evidence_mode = classify_evidence_mode(sum_verified_tickets, sum_measured_tokens);
    let (est_human_hours_saved_raw, est_value_saved_usd_raw, net_roi_usd_raw, roi_multiple_raw, cost_per_ticket_usd_raw) =
        if sum_verified_tickets == 0 {
            (0.0, 0.0, -total_cost_usd_raw, 0.0, 0.0)
        } else {
            let hours =
                (sum_verified_tickets as f64) * (assumptions.est_human_mins_per_ticket / 60.0);
            let value = hours * assumptions.human_hour_rate_usd;
            let roi = if total_cost_usd_raw > 0.0 {
                value / total_cost_usd_raw
            } else {
                0.0
            };
            (
                hours,
                value,
                value - total_cost_usd_raw,
                roi,
                total_cost_usd_raw / sum_verified_tickets as f64,
            )
        };

    // ── 2. 目标汇聚（按 team_goal_ref）与风险敞口 ─────────────────────────
    let mut goal_acc: BTreeMap<String, GoalAcc> = BTreeMap::new();
    let mut active_high_autonomy_count = 0usize;
    let mut expiring_leases_24h = 0usize;
    let mut vetoed_or_pip_count = 0usize;

    for emp in &live_employees {
        let decision = evaluate_effective_autonomy(storage, &emp.deid)?;
        if is_high_autonomy_tier(&decision.effective_tier) {
            active_high_autonomy_count += 1;
        }
        if let Some(ref lease) = decision.active_lease {
            if lease.remaining_secs > 0 && lease.remaining_secs <= LEASE_EXPIRING_SECS_24H {
                expiring_leases_24h += 1;
            }
        }

        let fleet_row = row_by_deid.get(&emp.deid).copied();
        let row_vetoed = fleet_row.map(|r| r.veto_flagged).unwrap_or(false);
        let has_open_pip = emp_open_pip.get(&emp.deid).copied().unwrap_or(false);
        if emp.lifecycle == EmployeeLifecycle::PipRestricted || has_open_pip || row_vetoed {
            vetoed_or_pip_count += 1;
        }

        if let Some(contract) = load_latest_okr_contract(storage, &emp.deid, None)? {
            let team_goal = contract
                .team_goal_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("unassigned")
                .to_string();
            let kpi = compute_employee_kpi(storage, &emp.deid, Some(&since_s), Some(&until_s))?;
            let eval = evaluate_employee_okr(storage, &emp.deid, None, &kpi)?;
            let acc = goal_acc.entry(team_goal).or_insert_with(GoalAcc::new);
            acc.employee_count += 1;
            acc.closed_tickets += fleet_row.map(|r| r.closed_tickets).unwrap_or(0);
            if let Some(ev) = eval {
                acc.progress_sum += ev.weighted_kr_score;
                let red_krs = ev
                    .kr_results
                    .iter()
                    .filter(|kr| {
                        !kr.met
                            && (kr.confidence_light.as_deref() == Some("red")
                                || (kr.actual.is_some() && kr.progress < 0.4))
                    })
                    .count();
                acc.red_kr_count += red_krs;
                if ev.veto_triggered || ev.verdict == OkrVerdict::AtRiskRed || row_vetoed {
                    acc.vetoed_count += 1;
                }
            } else if row_vetoed {
                acc.vetoed_count += 1;
            }
        }
    }

    let goal_rollups: Vec<ExecGoalRollupRow> = goal_acc
        .into_iter()
        .map(|(team_goal_ref, acc)| {
            let avg_okr_progress = if acc.employee_count == 0 {
                0.0
            } else {
                round3(acc.progress_sum / acc.employee_count as f64)
            };
            ExecGoalRollupRow {
                team_goal_ref,
                employee_count: acc.employee_count,
                avg_okr_progress,
                red_kr_count: acc.red_kr_count,
                vetoed_count: acc.vetoed_count,
                closed_tickets: acc.closed_tickets,
            }
        })
        .collect();

    let mut top_brain_ref = "none".to_string();
    let mut top_brain_count = 0usize;
    for b in &fleet.by_brain {
        if b.employee_count > top_brain_count
            || (b.employee_count == top_brain_count && b.brain_ref < top_brain_ref)
        {
            top_brain_count = b.employee_count;
            top_brain_ref = b.brain_ref.clone();
        }
    }
    let single_brain_concentration_pct = if total_employees == 0 {
        0.0
    } else {
        round2((top_brain_count as f64 / total_employees as f64) * 100.0)
    };
    let concentration_warning =
        total_employees >= 2 && single_brain_concentration_pct >= CONCENTRATION_WARN_THRESHOLD_PCT;
    let vetoed_or_pip_ratio = if total_employees == 0 {
        0.0
    } else {
        round3(vetoed_or_pip_count as f64 / total_employees as f64)
    };
    let pending_hitl_count = list_pending_approvals(storage.provider().as_ref()).len();
    let unverified_self_retro_count =
        build_fleet_self_retro_summary(storage, window)?.total_unverified_claims;

    let risk_exposure = ExecRiskExposure {
        active_high_autonomy_count,
        expiring_leases_24h,
        vetoed_or_pip_count,
        vetoed_or_pip_ratio,
        single_brain_top_ref: top_brain_ref,
        single_brain_concentration_pct,
        concentration_warning,
        pending_hitl_count,
        unverified_self_retro_count,
    };

    // ── 3. 可执行高管建议 ────────────────────────────────────────────────
    let mut top_recommendations = Vec::new();
    if risk_exposure.concentration_warning {
        top_recommendations.push(format!(
            "单一大脑集中度过高（{} 占比 {:.1}% >= 70%），建议分散至备选模型做 A/B 冗余。",
            risk_exposure.single_brain_top_ref, risk_exposure.single_brain_concentration_pct
        ));
    }
    if risk_exposure.expiring_leases_24h > 0 {
        top_recommendations.push(format!(
            "{} 条高自治租约将在 24h 内到期，请及时复核续签或提前降级保护。",
            risk_exposure.expiring_leases_24h
        ));
    }
    if risk_exposure.vetoed_or_pip_count > 0 {
        top_recommendations.push(format!(
            "当前有 {} 名在岗员工（{:.1}%）处于 PIP 或触发反指标否决，建议人工优先审查。",
            risk_exposure.vetoed_or_pip_count,
            risk_exposure.vetoed_or_pip_ratio * 100.0
        ));
    }
    if risk_exposure.pending_hitl_count > 0 {
        top_recommendations.push(format!(
            "待审批 HITL 队列积压 {} 条，请及时裁决避免阻塞关键变更。",
            risk_exposure.pending_hitl_count
        ));
    }
    if risk_exposure.unverified_self_retro_count > 0 {
        top_recommendations.push(format!(
            "发现 {} 条未获证据核验的自述复盘声明，请核查证据链并校准置信度。",
            risk_exposure.unverified_self_retro_count
        ));
    }
    if total_closed_tickets > 0 && sum_verified_tickets == 0 {
        top_recommendations.push(format!(
            "窗口内 {} 张闭环工单均无工具调用/实测 token/非空回执证据，已按 insufficient_evidence 计 0.0x ROI。",
            total_closed_tickets
        ));
    }
    if let Some(best) = brain_economics
        .iter()
        .find(|b| b.net_roi_usd > 0.0 || b.verified_tickets_count > 0)
    {
        top_recommendations.push(format!(
            "当前净 ROI 最优大脑为 {}（净收益 ${:.2}，单均成本 ${:.2}），可优先承接高价值工单。",
            best.brain_ref, best.net_roi_usd, best.cost_per_ticket_usd
        ));
    }
    if top_recommendations.is_empty() {
        top_recommendations.push("当前数字员工舰队整体运行平稳，暂无高优先级治理风险。".to_string());
    }

    let report = ExecSummaryReport {
        schema_version: DE_EXEC_SCHEMA_VERSION.to_string(),
        window: window.trim().to_string(),
        generated_at: Utc::now().to_rfc3339(),
        assumptions,
        total_employees,
        active_employees,
        total_closed_tickets,
        verified_tickets_count: sum_verified_tickets,
        evidence_mode: evidence_mode.to_string(),
        measured_tokens_used: sum_measured_tokens,
        estimated_tokens_used: sum_estimated_tokens,
        est_human_hours_saved: round2(est_human_hours_saved_raw),
        est_value_saved_usd: round2(est_value_saved_usd_raw),
        est_token_cost_usd: round2(est_token_cost_usd_raw),
        est_human_review_cost_usd: round2(sum_human_review_cost_raw),
        est_rework_penalty_usd: round2(sum_rework_penalty_raw),
        net_roi_usd: round2(net_roi_usd_raw),
        roi_multiple: round2(roi_multiple_raw),
        cost_per_ticket_usd: round2(cost_per_ticket_usd_raw),
        goal_rollups,
        brain_economics,
        risk_exposure,
        top_recommendations,
    };

    emit_exec_telemetry(storage, &report);
    Ok(report)
}

fn emit_exec_telemetry(storage: &Storage, report: &ExecSummaryReport) {
    let detail = format!(
        "window={} emps={} tickets={} net_roi={:.2} conc_warn={} hitl={}",
        report.window,
        report.total_employees,
        report.total_closed_tickets,
        report.net_roi_usd,
        report.risk_exposure.concentration_warning,
        report.risk_exposure.pending_hitl_count
    );
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_EXEC_BRIEF.to_string(),
        brain_client: "agent-body".to_string(),
        tool_name: "emp:exec_brief".to_string(),
        action_kind: "summary".to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: "ok".to_string(),
        detail: truncate_utf8_bytes(&detail, MAX_TELEMETRY_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_assumptions_clamps_invalid_values() {
        let dirty = ExecEconomicsAssumptions {
            human_hour_rate_usd: -10.0,
            est_human_mins_per_ticket: f64::NAN,
            usd_per_1m_tokens: f64::INFINITY,
        };
        let clean = dirty.sanitized();
        assert_eq!(clean, ExecEconomicsAssumptions::default());
    }

    #[test]
    fn token_proxy_and_division_guards_are_finite() {
        assert_eq!(estimate_brain_tokens_used(0, 0), 0);
        assert_eq!(estimate_brain_tokens_used(0, 3), 12_000);
        assert_eq!(estimate_brain_tokens_used(5_000, 3), 10_000);
        assert_eq!(round2(f64::NAN), 0.0);
        assert_eq!(round3(f64::INFINITY), 0.0);
    }

    #[test]
    fn high_autonomy_tier_matches_lease_tiers() {
        assert!(is_high_autonomy_tier("L2_SUPERVISED"));
        assert!(is_high_autonomy_tier("l2"));
        assert!(is_high_autonomy_tier("L3_FORBIDDEN"));
        assert!(!is_high_autonomy_tier("L1_AUTONOMIC"));
        assert!(!is_high_autonomy_tier("L0_OBSERVE"));
    }

    #[test]
    fn exec_summary_empty_fleet_and_serialization() -> Result<()> {
        let dir = tempfile::TempDir::new()?;
        let db_path = dir.path().join("exec_test.db");
        let storage = Storage::open(&db_path)?;

        let report = build_exec_summary(&storage, "7d", None)?;
        assert_eq!(report.schema_version, DE_EXEC_SCHEMA_VERSION);
        assert_eq!(report.total_employees, 0);
        assert_eq!(report.total_closed_tickets, 0);
        assert_eq!(report.cost_per_ticket_usd, 0.0);
        assert_eq!(report.roi_multiple, 0.0);
        assert!(!report.risk_exposure.concentration_warning);
        assert!(!report.top_recommendations.is_empty());

        let json = serde_json::to_string(&report)?;
        assert!(json.contains(DE_EXEC_SCHEMA_VERSION));
        Ok(())
    }
}
