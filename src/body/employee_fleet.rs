//! RFC 32 M3: 数字员工团队治理（Fleet Rollup）、安全优先绩效榜单、跨大脑 A/B 对比、
//! HITL 治理审批桥接与幂等错峰定时报告清扫。
//!
//! 硬不变量（DE-H1 ~ DE-H10）：
//! - 零新增 SQLite 表、零新增外部 Cargo 依赖、零内置 LLM Token 消耗；
//! - 反指标安全优先排序：触发红线/反指标否决者强制排在零红线员工之后；
//! - 严格 HITL 边界：治理提案仅写入 `policy_approval` 待审批队列，绝不自动篡改员工生命周期；
//! - 全字段脱敏（`SecretRedactor`）与 HTML 导出严格 XSS 转义（`escape_html`）。

use std::collections::BTreeMap;

use agent_body_sdk::{canonical_json_string, sha256_hex};
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::body::approval::{
    canonical_payload_sha256, request_approval, ApprovalQueueInput, ApprovalRequest,
};
use crate::body::employee_identity::{
    emit_employee_telemetry, list_employees, require_employee, EmployeeLifecycle,
};
use crate::body::employee_okr_kpi::{
    collect_employee_risks, compute_employee_kpi, default_time_window, evaluate_employee_okr,
    HitlRecommendation, HitlRecommendationKind, OkrVerdict,
};
use crate::body::employee_report::{
    escape_html, generate_employee_report, list_employee_reports, ReportCadence, ReportExportFormat,
};
use crate::scanner::SecretRedactor;
use crate::storage::Storage;

pub const DE_FLEET_SCHEMA_VERSION: &str = "agent-body.de_fleet.v1";
pub const DEFAULT_FLEET_WINDOW_HOURS: i64 = 24 * 7;
pub const DEFAULT_DAILY_SWEEP_INTERVAL_HOURS: i64 = 20;
pub const DEFAULT_WEEKLY_SWEEP_INTERVAL_HOURS: i64 = 156;
pub const DEFAULT_MONTHLY_SWEEP_INTERVAL_HOURS: i64 = 600;
pub const DEFAULT_SWEEP_MAX_PER_BATCH: usize = 10;

#[derive(Debug, Clone, Default)]
pub struct FleetQueryOptions {
    pub tenant: Option<String>,
    pub role_family: Option<String>,
    pub lifecycle: Option<EmployeeLifecycle>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub period: Option<String>,
    pub include_retired: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetEmployeeRow {
    pub rank: usize,
    pub deid: String,
    pub badge: String,
    pub display_name: String,
    pub tenant: String,
    pub role_family: String,
    pub lifecycle: EmployeeLifecycle,
    pub autonomy_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_id: Option<String>,
    pub brain_ref: String,
    pub overall_score: f64,
    pub delivery_score: f64,
    pub safety_score: f64,
    pub autonomy_score: f64,
    pub economics_score: f64,
    pub evolution_score: f64,
    pub closed_tickets: usize,
    pub first_pass_rate: f64,
    pub redline_breaches: usize,
    pub rollback_count: usize,
    pub est_tokens_saved: u64,
    pub risk_count: usize,
    pub veto_triggered: bool,
    pub veto_flagged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_verdict: Option<OkrVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weighted_kr_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<HitlRecommendation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleFamilyRollup {
    pub role_family: String,
    pub employee_count: usize,
    pub avg_overall_score: f64,
    pub avg_first_pass_rate: f64,
    pub total_closed_tickets: usize,
    pub total_redline_breaches: usize,
    pub veto_count: usize,
    pub total_est_tokens_saved: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainComparisonRow {
    pub brain_ref: String,
    pub employee_count: usize,
    pub avg_overall_score: f64,
    pub avg_first_pass_rate: f64,
    pub total_closed_tickets: usize,
    pub total_redline_breaches: usize,
    pub veto_count: usize,
    pub total_est_tokens_saved: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetTotals {
    pub employee_count: usize,
    pub active_count: usize,
    pub probation_count: usize,
    pub pip_restricted_count: usize,
    pub retired_count: usize,
    pub avg_overall_score: f64,
    pub total_closed_tickets: usize,
    pub total_redline_breaches: usize,
    pub veto_count: usize,
    pub total_est_tokens_saved: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetSummaryReport {
    pub schema_version: String,
    pub generated_at: String,
    pub window_start: String,
    pub window_end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_family_filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle_filter: Option<EmployeeLifecycle>,
    pub include_retired: bool,
    pub totals: FleetTotals,
    pub leaderboard: Vec<FleetEmployeeRow>,
    pub by_role_family: Vec<RoleFamilyRollup>,
    pub by_brain: Vec<BrainComparisonRow>,
    pub body_sha256: String,
}

#[derive(Debug, Clone)]
pub struct HitlGovernanceProposalInput {
    pub id_or_alias: String,
    pub period: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub requested_by: String,
    pub ttl_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HitlGovernanceProposalResult {
    pub deid: String,
    pub badge: String,
    pub approval_request: ApprovalRequest,
    pub recommendation: HitlRecommendation,
    pub verdict: OkrVerdict,
    pub veto_triggered: bool,
    pub overall_score: f64,
    pub lifecycle_mutated: bool,
}

#[derive(Debug, Clone)]
pub struct ReportSweepOptions {
    pub cadence: ReportCadence,
    pub tenant: Option<String>,
    pub min_interval_hours: i64,
    pub max_per_sweep: usize,
    pub dry_run: bool,
}

impl ReportSweepOptions {
    pub fn for_cadence(cadence: ReportCadence) -> Self {
        let default_interval = match cadence {
            ReportCadence::Daily => DEFAULT_DAILY_SWEEP_INTERVAL_HOURS,
            ReportCadence::Weekly => DEFAULT_WEEKLY_SWEEP_INTERVAL_HOURS,
            ReportCadence::Monthly => DEFAULT_MONTHLY_SWEEP_INTERVAL_HOURS,
        };
        Self {
            cadence,
            tenant: None,
            min_interval_hours: default_interval,
            max_per_sweep: DEFAULT_SWEEP_MAX_PER_BATCH,
            dry_run: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSweepItem {
    pub deid: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_id: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSweepResult {
    pub cadence: ReportCadence,
    pub dry_run: bool,
    pub min_interval_hours: i64,
    pub max_per_sweep: usize,
    pub scanned: usize,
    pub due: usize,
    pub generated: usize,
    pub skipped_retired: usize,
    pub skipped_fresh: usize,
    pub deferred_batch_cap: usize,
    pub items: Vec<ReportSweepItem>,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn redact_and_cap(raw: &str, max_chars: usize) -> String {
    let clean = SecretRedactor::redact_preserving_newlines(raw.trim());
    clean.chars().take(max_chars).collect()
}

fn parse_rfc3339_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn compute_fleet_body_sha256(report: &FleetSummaryReport) -> String {
    let canonical_payload = json!({
        "schema_version": report.schema_version,
        "window_start": report.window_start,
        "window_end": report.window_end,
        "tenant_filter": report.tenant_filter,
        "role_family_filter": report.role_family_filter,
        "lifecycle_filter": report.lifecycle_filter,
        "include_retired": report.include_retired,
        "totals": report.totals,
        "leaderboard": report.leaderboard,
        "by_role_family": report.by_role_family,
        "by_brain": report.by_brain,
    });
    sha256_hex(canonical_json_string(&canonical_payload).as_bytes())
}

fn recommendation_action_name(kind: HitlRecommendationKind) -> Result<&'static str> {
    match kind {
        HitlRecommendationKind::PromoteAutonomy => Ok("emp_governance_promote_autonomy"),
        HitlRecommendationKind::PipOrDemote => Ok("emp_governance_pip_or_demote"),
        HitlRecommendationKind::MonitorClosely => Ok("emp_governance_monitor"),
        HitlRecommendationKind::Maintain => {
            bail!("当前建议为 maintain（维持现状），无需写入人工审批队列")
        }
    }
}

/// 聚合团队级数字员工 KPI、安全优先排行榜与跨大脑 A/B 对比（零 LLM Token）。
pub fn compute_fleet_summary(
    storage: &Storage,
    opts: &FleetQueryOptions,
) -> Result<FleetSummaryReport> {
    let (start, end) = default_time_window(
        DEFAULT_FLEET_WINDOW_HOURS,
        opts.since.as_deref(),
        opts.until.as_deref(),
    )?;
    let start_s = start.to_rfc3339();
    let end_s = end.to_rfc3339();

    let role_filter = opts
        .role_family
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    let employees = list_employees(storage, opts.tenant.as_deref(), opts.lifecycle)?;
    let mut rows: Vec<FleetEmployeeRow> = Vec::new();
    let mut totals = FleetTotals::default();
    let mut score_sum = 0.0_f64;

    struct GroupAcc {
        count: usize,
        score_sum: f64,
        fpr_sum: f64,
        tickets: usize,
        redlines: usize,
        vetoes: usize,
        tokens_saved: u64,
    }
    impl GroupAcc {
        fn new() -> Self {
            Self {
                count: 0,
                score_sum: 0.0,
                fpr_sum: 0.0,
                tickets: 0,
                redlines: 0,
                vetoes: 0,
                tokens_saved: 0,
            }
        }
        fn push(&mut self, row: &FleetEmployeeRow) {
            self.count += 1;
            self.score_sum += row.overall_score;
            self.fpr_sum += row.first_pass_rate;
            self.tickets += row.closed_tickets;
            self.redlines += row.redline_breaches;
            if row.veto_flagged {
                self.vetoes += 1;
            }
            self.tokens_saved = self.tokens_saved.saturating_add(row.est_tokens_saved);
        }
    }

    let mut role_groups: BTreeMap<String, GroupAcc> = BTreeMap::new();
    let mut brain_groups: BTreeMap<String, GroupAcc> = BTreeMap::new();

    for emp in employees {
        if !opts.include_retired
            && opts.lifecycle != Some(EmployeeLifecycle::Retired)
            && emp.lifecycle == EmployeeLifecycle::Retired
        {
            continue;
        }
        if let Some(ref rf) = role_filter {
            if !emp.role_family.eq_ignore_ascii_case(rf) {
                continue;
            }
        }

        let kpi = compute_employee_kpi(storage, &emp.deid, Some(&start_s), Some(&end_s))?;
        let okr_eval =
            evaluate_employee_okr(storage, &emp.deid, opts.period.as_deref(), &kpi)?;
        let risks = collect_employee_risks(storage, &emp.deid, Some(&start_s), Some(&end_s))?;
        let brain_ref = emp
            .current_brain
            .as_ref()
            .map(|b| b.brain_ref.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "unbound".to_string());

        let veto_triggered = okr_eval.as_ref().map(|e| e.veto_triggered).unwrap_or(false);
        let veto_flagged = veto_triggered || kpi.safety.redline_breaches > 0;

        let row = FleetEmployeeRow {
            rank: 0,
            deid: emp.deid.clone(),
            badge: emp.badge.clone(),
            display_name: emp.display_name.clone(),
            tenant: emp.tenant.clone(),
            role_family: emp.role_family.clone(),
            lifecycle: emp.lifecycle,
            autonomy_tier: emp.autonomy_tier.clone(),
            role_id: emp.current_role.as_ref().map(|r| r.role_id.clone()),
            brain_ref: brain_ref.clone(),
            overall_score: kpi.overall_score,
            delivery_score: kpi.delivery.score,
            safety_score: kpi.safety.score,
            autonomy_score: kpi.autonomy.score,
            economics_score: kpi.economics.score,
            evolution_score: kpi.evolution.score,
            closed_tickets: kpi.delivery.closed_tickets,
            first_pass_rate: kpi.delivery.first_pass_rate,
            redline_breaches: kpi.safety.redline_breaches,
            rollback_count: kpi.safety.rollback_count,
            est_tokens_saved: kpi.economics.est_tokens_saved,
            risk_count: risks.len(),
            veto_triggered,
            veto_flagged,
            okr_verdict: okr_eval.as_ref().map(|e| e.verdict),
            weighted_kr_score: okr_eval.as_ref().map(|e| e.weighted_kr_score),
            recommendation: okr_eval.as_ref().map(|e| e.recommendation.clone()),
        };

        totals.employee_count += 1;
        match emp.lifecycle {
            EmployeeLifecycle::Active => totals.active_count += 1,
            EmployeeLifecycle::Probation => totals.probation_count += 1,
            EmployeeLifecycle::PipRestricted => totals.pip_restricted_count += 1,
            EmployeeLifecycle::Retired => totals.retired_count += 1,
        }
        score_sum += row.overall_score;
        totals.total_closed_tickets += row.closed_tickets;
        totals.total_redline_breaches += row.redline_breaches;
        if row.veto_flagged {
            totals.veto_count += 1;
        }
        totals.total_est_tokens_saved = totals
            .total_est_tokens_saved
            .saturating_add(row.est_tokens_saved);

        role_groups
            .entry(row.role_family.clone())
            .or_insert_with(GroupAcc::new)
            .push(&row);
        brain_groups
            .entry(row.brain_ref.clone())
            .or_insert_with(GroupAcc::new)
            .push(&row);
        rows.push(row);
    }

    if totals.employee_count > 0 {
        totals.avg_overall_score = round1(score_sum / totals.employee_count as f64);
    }

    // 安全优先排序护栏：任何红线/反指标否决员工强制排在零红线员工之后。
    rows.sort_by(|a, b| {
        a.veto_flagged
            .cmp(&b.veto_flagged)
            .then_with(|| {
                b.overall_score
                    .partial_cmp(&a.overall_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.closed_tickets.cmp(&a.closed_tickets))
            .then_with(|| a.deid.cmp(&b.deid))
    });
    for (idx, row) in rows.iter_mut().enumerate() {
        row.rank = idx + 1;
    }

    let by_role_family: Vec<RoleFamilyRollup> = role_groups
        .into_iter()
        .map(|(role_family, acc)| {
            let denom = acc.count.max(1) as f64;
            RoleFamilyRollup {
                role_family,
                employee_count: acc.count,
                avg_overall_score: round1(acc.score_sum / denom),
                avg_first_pass_rate: round3(acc.fpr_sum / denom),
                total_closed_tickets: acc.tickets,
                total_redline_breaches: acc.redlines,
                veto_count: acc.vetoes,
                total_est_tokens_saved: acc.tokens_saved,
            }
        })
        .collect();

    let mut by_brain: Vec<BrainComparisonRow> = brain_groups
        .into_iter()
        .map(|(brain_ref, acc)| {
            let denom = acc.count.max(1) as f64;
            BrainComparisonRow {
                brain_ref,
                employee_count: acc.count,
                avg_overall_score: round1(acc.score_sum / denom),
                avg_first_pass_rate: round3(acc.fpr_sum / denom),
                total_closed_tickets: acc.tickets,
                total_redline_breaches: acc.redlines,
                veto_count: acc.vetoes,
                total_est_tokens_saved: acc.tokens_saved,
            }
        })
        .collect();
    by_brain.sort_by(|a, b| {
        a.veto_count
            .cmp(&b.veto_count)
            .then_with(|| {
                b.avg_overall_score
                    .partial_cmp(&a.avg_overall_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.brain_ref.cmp(&b.brain_ref))
    });

    let mut report = FleetSummaryReport {
        schema_version: DE_FLEET_SCHEMA_VERSION.to_string(),
        generated_at: Utc::now().to_rfc3339(),
        window_start: start_s,
        window_end: end_s,
        tenant_filter: opts.tenant.clone(),
        role_family_filter: role_filter,
        lifecycle_filter: opts.lifecycle,
        include_retired: opts.include_retired,
        totals,
        leaderboard: rows,
        by_role_family,
        by_brain,
        body_sha256: String::new(),
    };
    report.body_sha256 = compute_fleet_body_sha256(&report);
    Ok(report)
}

/// 渲染团队汇总报告（支持 JSON / Markdown / 单文件浅色 HTML，HTML 全字段严格 XSS 转义）。
pub fn render_fleet_report(report: &FleetSummaryReport, format: ReportExportFormat) -> Result<String> {
    match format {
        ReportExportFormat::Json => Ok(serde_json::to_string_pretty(report)?),
        ReportExportFormat::Markdown => Ok(render_fleet_markdown(report)),
        ReportExportFormat::Html => Ok(render_fleet_html(report)),
    }
}

fn render_fleet_markdown(r: &FleetSummaryReport) -> String {
    let mut out = String::new();
    out.push_str("# 数字员工团队治理汇总报告 (Fleet Ops)\n\n");
    out.push_str(&format!(
        "- 时间窗：`{}` ~ `{}`\n- 员工总数：**{}**（active={} / probation={} / pip_restricted={} / retired={}）\n- 平均总分：**{:.1}** · 总工单：**{}** · 总红线：**{}** · 否决数：**{}** · 省 Token：**{}**\n- 指纹：`{}`\n\n",
        r.window_start,
        r.window_end,
        r.totals.employee_count,
        r.totals.active_count,
        r.totals.probation_count,
        r.totals.pip_restricted_count,
        r.totals.retired_count,
        r.totals.avg_overall_score,
        r.totals.total_closed_tickets,
        r.totals.total_redline_breaches,
        r.totals.veto_count,
        r.totals.total_est_tokens_saved,
        &r.body_sha256[..r.body_sha256.len().min(16)]
    ));

    out.push_str("## 安全优先绩效排行榜\n\n");
    out.push_str("| 排名 | 员工 | DEID | 大脑 | 总分 | 工单 | 红线 | 否决 | 状态 |\n|---|---|---|---|---:|---:|---:|---|---|\n");
    for row in &r.leaderboard {
        out.push_str(&format!(
            "| {} | {} ({}) | `{}` | `{}` | {:.1} | {} | {} | {} | {} |\n",
            row.rank,
            row.display_name,
            row.badge,
            row.deid,
            row.brain_ref,
            row.overall_score,
            row.closed_tickets,
            row.redline_breaches,
            if row.veto_flagged { "VETO" } else { "OK" },
            row.lifecycle.as_str()
        ));
    }

    out.push_str("\n## 跨大脑 A/B 对比\n\n");
    out.push_str("| 大脑 | 员工数 | 平均分 | 平均首次通过率 | 总工单 | 总红线 | 否决数 |\n|---|---:|---:|---:|---:|---:|---:|\n");
    for b in &r.by_brain {
        out.push_str(&format!(
            "| `{}` | {} | {:.1} | {:.1}% | {} | {} | {} |\n",
            b.brain_ref,
            b.employee_count,
            b.avg_overall_score,
            b.avg_first_pass_rate * 100.0,
            b.total_closed_tickets,
            b.total_redline_breaches,
            b.veto_count
        ));
    }

    out.push_str("\n## 岗位族汇总\n\n");
    out.push_str("| 岗位族 | 员工数 | 平均分 | 总工单 | 总红线 | 否决数 | 省 Token |\n|---|---:|---:|---:|---:|---:|---:|\n");
    for rf in &r.by_role_family {
        out.push_str(&format!(
            "| `{}` | {} | {:.1} | {} | {} | {} | {} |\n",
            rf.role_family,
            rf.employee_count,
            rf.avg_overall_score,
            rf.total_closed_tickets,
            rf.total_redline_breaches,
            rf.veto_count,
            rf.total_est_tokens_saved
        ));
    }
    out
}

fn render_fleet_html(r: &FleetSummaryReport) -> String {
    let mut rows_html = String::new();
    for row in &r.leaderboard {
        let veto_badge = if row.veto_flagged {
            "<span class=\"tag err\">VETO</span>"
        } else {
            "<span class=\"tag ok\">OK</span>"
        };
        rows_html.push_str(&format!(
            "<tr><td>{}</td><td><strong>{}</strong> <span class=\"muted\">{}</span></td><td class=\"mono\">{}</td><td class=\"mono\">{}</td><td>{:.1}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            row.rank,
            escape_html(&row.display_name),
            escape_html(&row.badge),
            escape_html(&row.deid),
            escape_html(&row.brain_ref),
            row.overall_score,
            row.closed_tickets,
            row.redline_breaches,
            veto_badge,
            escape_html(row.lifecycle.as_str())
        ));
    }

    let mut brain_html = String::new();
    for b in &r.by_brain {
        brain_html.push_str(&format!(
            "<tr><td class=\"mono\">{}</td><td>{}</td><td>{:.1}</td><td>{:.1}%</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_html(&b.brain_ref),
            b.employee_count,
            b.avg_overall_score,
            b.avg_first_pass_rate * 100.0,
            b.total_closed_tickets,
            b.total_redline_breaches,
            b.veto_count
        ));
    }

    let mut role_html = String::new();
    for rf in &r.by_role_family {
        role_html.push_str(&format!(
            "<tr><td class=\"mono\">{}</td><td>{}</td><td>{:.1}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape_html(&rf.role_family),
            rf.employee_count,
            rf.avg_overall_score,
            rf.total_closed_tickets,
            rf.total_redline_breaches,
            rf.veto_count,
            rf.total_est_tokens_saved
        ));
    }

    let sha_short = &r.body_sha256[..r.body_sha256.len().min(16)];
    format!(
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>数字员工团队治理汇总报告</title>\
<style>body{{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;background:#f8fafc;color:#0f172a;margin:24px;line-height:1.5}}\
.wrap{{max-width:1100px;margin:0 auto;background:#fff;border:1px solid #e2e8f0;border-radius:12px;padding:24px}}\
h1{{margin:0 0 8px;font-size:22px}}h2{{margin:22px 0 8px;font-size:16px}}\
.meta{{color:#475569;font-size:13px;margin-bottom:16px}}.grid{{display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:10px;margin-bottom:16px}}\
.kpi{{background:#f1f5f9;border-radius:8px;padding:10px 12px}}.kpi .lbl{{font-size:11px;color:#64748b}}.kpi .val{{font-size:20px;font-weight:700}}\
table{{width:100%;border-collapse:collapse;font-size:13px}}th,td{{border-bottom:1px solid #e2e8f0;padding:8px 6px;text-align:left}}th{{background:#f8fafc;color:#334155}}\
.mono{{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px}}.muted{{color:#64748b;font-size:12px}}\
.tag{{display:inline-block;padding:1px 7px;border-radius:999px;font-size:11px;font-weight:600}}\
.tag.ok{{background:#dcfce7;color:#166534}}.tag.err{{background:#fee2e2;color:#991b1b}}</style></head>\
<body><div class=\"wrap\"><h1>数字员工团队治理汇总报告 (Fleet Ops)</h1>\
<div class=\"meta\">时间窗：{} ~ {} · 指纹：<span class=\"mono\">{}</span></div>\
<div class=\"grid\">\
<div class=\"kpi\"><div class=\"lbl\">员工总数</div><div class=\"val\">{}</div></div>\
<div class=\"kpi\"><div class=\"lbl\">平均总分</div><div class=\"val\">{:.1}</div></div>\
<div class=\"kpi\"><div class=\"lbl\">总工单</div><div class=\"val\">{}</div></div>\
<div class=\"kpi\"><div class=\"lbl\">总红线</div><div class=\"val\">{}</div></div>\
<div class=\"kpi\"><div class=\"lbl\">否决数</div><div class=\"val\">{}</div></div>\
<div class=\"kpi\"><div class=\"lbl\">省 Token</div><div class=\"val\">{}</div></div>\
</div>\
<h2>安全优先绩效排行榜</h2><table><thead><tr><th>#</th><th>员工</th><th>DEID</th><th>大脑</th><th>总分</th><th>工单</th><th>红线</th><th>否决</th><th>状态</th></tr></thead><tbody>{}</tbody></table>\
<h2>跨大脑 A/B 对比</h2><table><thead><tr><th>大脑</th><th>员工数</th><th>平均分</th><th>首次通过率</th><th>总工单</th><th>总红线</th><th>否决数</th></tr></thead><tbody>{}</tbody></table>\
<h2>岗位族汇总</h2><table><thead><tr><th>岗位族</th><th>员工数</th><th>平均分</th><th>总工单</th><th>总红线</th><th>否决数</th><th>省 Token</th></tr></thead><tbody>{}</tbody></table>\
</div></body></html>",
        escape_html(&r.window_start),
        escape_html(&r.window_end),
        escape_html(sha_short),
        r.totals.employee_count,
        r.totals.avg_overall_score,
        r.totals.total_closed_tickets,
        r.totals.total_redline_breaches,
        r.totals.veto_count,
        r.totals.total_est_tokens_saved,
        rows_html,
        brain_html,
        role_html
    )
}

/// 将数字员工绩效/反指标治理建议写入 HITL 审批队列（严格只提案，绝不自动篡改生命周期）。
pub fn submit_employee_governance_proposal(
    storage: &Storage,
    input: &HitlGovernanceProposalInput,
) -> Result<HitlGovernanceProposalResult> {
    let profile = require_employee(storage, &input.id_or_alias)?;
    if profile.lifecycle == EmployeeLifecycle::Retired {
        bail!("已下线（retired）数字员工 {} 禁止提交 HITL 治理提案", profile.deid);
    }

    let (start, end) = default_time_window(
        DEFAULT_FLEET_WINDOW_HOURS,
        input.since.as_deref(),
        input.until.as_deref(),
    )?;
    let kpi = compute_employee_kpi(
        storage,
        &profile.deid,
        Some(&start.to_rfc3339()),
        Some(&end.to_rfc3339()),
    )?;
    let okr_eval = evaluate_employee_okr(storage, &profile.deid, input.period.as_deref(), &kpi)?;

    let (recommendation, verdict, veto_triggered, period_label) = match okr_eval {
        Some(eval) => (eval.recommendation, eval.verdict, eval.veto_triggered, eval.period),
        None if kpi.safety.redline_breaches > 0 => (
            HitlRecommendation {
                kind: HitlRecommendationKind::PipOrDemote,
                summary: format!(
                    "未配置 OKR 契约，但检测到 {} 次生产红线越权，建议人工复核 PIP 限制",
                    kpi.safety.redline_breaches
                ),
                reasons: vec![format!("redline_breaches={}", kpi.safety.redline_breaches)],
                requires_human_approval: true,
            },
            OkrVerdict::AtRiskRed,
            true,
            input
                .period
                .clone()
                .unwrap_or_else(|| "window-7d".to_string()),
        ),
        None => {
            bail!(
                "数字员工 {} 尚未配置 OKR 契约且当前无红线越权，无法生成有效 HITL 治理提案",
                profile.deid
            );
        }
    };

    let action = recommendation_action_name(recommendation.kind)?;
    let requested_by = {
        let r = redact_and_cap(&input.requested_by, 128);
        if r.is_empty() {
            "emp-ops".to_string()
        } else {
            r
        }
    };
    let payload_params = json!({
        "deid": profile.deid,
        "recommendation_kind": recommendation.kind.as_str(),
        "verdict": verdict.as_str(),
        "veto_triggered": veto_triggered,
        "overall_score": kpi.overall_score,
        "period": period_label,
    });
    let payload_sha = canonical_payload_sha256(action, &profile.deid, Some(&payload_params));
    let reason = redact_and_cap(&recommendation.summary, 512);
    let ttl_secs = input.ttl_secs.clamp(60, 2_592_000);

    let approval_request = request_approval(
        storage.provider().as_ref(),
        &ApprovalQueueInput {
            action: action.to_string(),
            target: Some(profile.deid.clone()),
            requested_by,
            reason,
            payload_sha256: Some(payload_sha),
            ttl_secs,
        },
    )?;

    emit_employee_telemetry(
        storage,
        "hitl_propose",
        "queued",
        &profile.deid,
        &approval_request.request_id,
    );

    Ok(HitlGovernanceProposalResult {
        deid: profile.deid,
        badge: profile.badge,
        approval_request,
        recommendation,
        verdict,
        veto_triggered,
        overall_score: kpi.overall_score,
        lifecycle_mutated: false,
    })
}

/// 幂等错峰定时报告清扫（默认 dry-run；按 min_interval_hours 去重，按 max_per_sweep 削峰）。
pub fn run_scheduled_report_sweep(
    storage: &Storage,
    opts: &ReportSweepOptions,
) -> Result<ReportSweepResult> {
    let min_interval_hours = opts.min_interval_hours.max(1);
    let max_per_sweep = opts.max_per_sweep.clamp(1, 200);
    let now = Utc::now();

    let mut employees = list_employees(storage, opts.tenant.as_deref(), None)?;
    employees.sort_by(|a, b| a.deid.cmp(&b.deid));

    let mut result = ReportSweepResult {
        cadence: opts.cadence,
        dry_run: opts.dry_run,
        min_interval_hours,
        max_per_sweep,
        scanned: 0,
        due: 0,
        generated: 0,
        skipped_retired: 0,
        skipped_fresh: 0,
        deferred_batch_cap: 0,
        items: Vec::new(),
    };

    for emp in employees {
        result.scanned += 1;
        if emp.lifecycle == EmployeeLifecycle::Retired {
            result.skipped_retired += 1;
            result.items.push(ReportSweepItem {
                deid: emp.deid,
                status: "skipped_retired".to_string(),
                report_id: None,
                reason: "员工已 retired，跳过自动快照".to_string(),
            });
            continue;
        }

        let recent = list_employee_reports(storage, &emp.deid, Some(opts.cadence), 1)?;
        if let Some(latest) = recent.first() {
            if let Some(ts) = parse_rfc3339_utc(&latest.generated_at) {
                let age_secs = now.signed_duration_since(ts).num_seconds();
                if age_secs < min_interval_hours.saturating_mul(3600) {
                    result.skipped_fresh += 1;
                    result.items.push(ReportSweepItem {
                        deid: emp.deid,
                        status: "skipped_fresh".to_string(),
                        report_id: Some(latest.report_id.clone()),
                        reason: format!("距上次快照不足 {}h", min_interval_hours),
                    });
                    continue;
                }
            }
        }

        result.due += 1;
        let used = result.generated
            + result
                .items
                .iter()
                .filter(|i| i.status == "due_dry_run")
                .count();
        if used >= max_per_sweep {
            result.deferred_batch_cap += 1;
            result.items.push(ReportSweepItem {
                deid: emp.deid,
                status: "deferred_batch_cap".to_string(),
                report_id: None,
                reason: format!("本批已达上限 max_per_sweep={}，延后至下次错峰周期", max_per_sweep),
            });
            continue;
        }

        if opts.dry_run {
            result.items.push(ReportSweepItem {
                deid: emp.deid,
                status: "due_dry_run".to_string(),
                report_id: None,
                reason: "已到期（dry-run 预览未落盘）".to_string(),
            });
        } else {
            let rep = generate_employee_report(
                storage,
                &emp.deid,
                opts.cadence,
                None,
                None,
                false,
                true,
            )?;
            result.generated += 1;
            result.items.push(ReportSweepItem {
                deid: emp.deid,
                status: "generated".to_string(),
                report_id: Some(rep.report_id),
                reason: "已生成并持久化快照".to_string(),
            });
        }
    }

    if !opts.dry_run && result.generated > 0 {
        emit_employee_telemetry(
            storage,
            "report_sweep",
            opts.cadence.as_str(),
            opts.tenant.as_deref().unwrap_or("all"),
            &format!("generated={}", result.generated),
        );
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::approval::list_pending_approvals;
    use crate::body::employee_identity::{register_employee, RegisterEmployeeInput};
    use crate::body::employee_okr_kpi::{parse_okr_contract_str, save_okr_contract};
    use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};

    fn test_storage() -> Storage {
        Storage::open_in_memory().unwrap_or_else(|e| panic!("in_memory storage failed: {e}"))
    }

    fn seed_employee(
        storage: &Storage,
        tenant: &str,
        role_family: &str,
        name: &str,
        brain_ref: &str,
    ) -> String {
        register_employee(
            storage,
            &RegisterEmployeeInput {
                tenant: tenant.to_string(),
                role_family: role_family.to_string(),
                seq: None,
                badge: None,
                display_name: name.to_string(),
                owner: Some("ops-lead".to_string()),
                role_id: None,
                brain_ref: Some(brain_ref.to_string()),
                autonomy_tier: Some("L2_SUPERVISED".to_string()),
                legacy_agent_ids: Vec::new(),
            },
        )
        .unwrap_or_else(|e| panic!("register failed: {e}"))
        .deid
    }

    fn seed_redline_breach(storage: &Storage, deid: &str) {
        let payload = json!({
            "kind": "change_window_guard",
            "tool_name": "exec",
            "action_kind": "freeze_check",
            "outcome": "blocked",
            "detail": deid,
            "agent_id": deid,
        });
        let rec = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("ht-test-{}", uuid::Uuid::new_v4().simple()),
            stream: "hook_telemetry".to_string(),
            event_type: "hook.telemetry.change_window_guard".to_string(),
            source_ext: "test".to_string(),
            entity_id: Some(deid.to_string()),
            occurred_at: Utc::now().to_rfc3339(),
            evidence_sha256: sha256_hex(payload.to_string().as_bytes()),
            payload,
            action: None,
        };
        storage
            .provider()
            .event_append("hook_telemetry", &rec)
            .unwrap_or_else(|e| panic!("append telemetry failed: {e}"));
    }

    #[test]
    fn fleet_summary_orders_veto_last_and_escapes_html() {
        let storage = test_storage();
        let clean = seed_employee(&storage, "acme", "pg-dba", "稳健DBA", "claude:sonnet-4");
        let bad = seed_employee(
            &storage,
            "acme",
            "pg-dba",
            "<script>alert(1)</script>",
            "gpt:5-mini",
        );

        let okr_toml = r#"
contract_id = "okr-q4"
period = "2026-Q4"
[[objectives]]
obj_id = "O1"
title = "质量"
[[objectives.key_results]]
kr_id = "KR1"
title = "工单"
kind = "human_milestone"
op = "gte"
target = 1.0
weight = 1.0
[[counter_metrics]]
id = "CM1"
title = "零红线"
metric_key = "redline_breaches"
op = "eq"
threshold = 0.0
veto_reason = "红线触发"
"#;
        let contract = parse_okr_contract_str(okr_toml, Some("toml"))
            .unwrap_or_else(|e| panic!("parse okr failed: {e}"));
        save_okr_contract(&storage, &bad, contract, Some("lead"))
            .unwrap_or_else(|e| panic!("save okr failed: {e}"));
        seed_redline_breach(&storage, &bad);

        let report = compute_fleet_summary(&storage, &FleetQueryOptions::default())
            .unwrap_or_else(|e| panic!("fleet failed: {e}"));
        assert_eq!(report.totals.employee_count, 2);
        assert_eq!(report.leaderboard.len(), 2);
        assert_eq!(report.leaderboard[0].deid, clean);
        assert_eq!(report.leaderboard[1].deid, bad);
        assert!(report.leaderboard[1].veto_flagged);

        let html = render_fleet_report(&report, ReportExportFormat::Html)
            .unwrap_or_else(|e| panic!("render html failed: {e}"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }

    #[test]
    fn hitl_proposal_queues_without_mutating_lifecycle() {
        let storage = test_storage();
        let emp = seed_employee(&storage, "acme", "sre", "值班SRE", "claude:sonnet-4");
        seed_redline_breach(&storage, &emp);

        let res = submit_employee_governance_proposal(
            &storage,
            &HitlGovernanceProposalInput {
                id_or_alias: emp.clone(),
                period: None,
                since: None,
                until: None,
                requested_by: "ops-admin".to_string(),
                ttl_secs: 3600,
            },
        )
        .unwrap_or_else(|e| panic!("hitl propose failed: {e}"));
        assert!(!res.lifecycle_mutated);
        assert!(res.veto_triggered);
        assert_eq!(res.recommendation.kind, HitlRecommendationKind::PipOrDemote);
        assert_eq!(res.approval_request.action, "emp_governance_pip_or_demote");

        let pending = list_pending_approvals(storage.provider().as_ref());
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request_id, res.approval_request.request_id);

        let profile = require_employee(&storage, &emp)
            .unwrap_or_else(|e| panic!("require emp failed: {e}"));
        assert_eq!(profile.lifecycle, EmployeeLifecycle::Probation);
    }

    #[test]
    fn report_sweep_respects_dry_run_cap_and_idempotency() {
        let storage = test_storage();
        let _e1 = seed_employee(&storage, "acme", "dba", "A", "claude:sonnet-4");
        let _e2 = seed_employee(&storage, "acme", "dba", "B", "claude:sonnet-4");

        let mut dry = ReportSweepOptions::for_cadence(ReportCadence::Daily);
        dry.max_per_sweep = 1;
        let dry_res = run_scheduled_report_sweep(&storage, &dry)
            .unwrap_or_else(|e| panic!("dry sweep failed: {e}"));
        assert!(dry_res.dry_run);
        assert_eq!(dry_res.due, 2);
        assert_eq!(dry_res.generated, 0);
        assert_eq!(dry_res.deferred_batch_cap, 1);

        let mut apply = dry.clone();
        apply.dry_run = false;
        let r1 = run_scheduled_report_sweep(&storage, &apply)
            .unwrap_or_else(|e| panic!("apply sweep 1 failed: {e}"));
        assert_eq!(r1.generated, 1);
        assert_eq!(r1.deferred_batch_cap, 1);

        let r2 = run_scheduled_report_sweep(&storage, &apply)
            .unwrap_or_else(|e| panic!("apply sweep 2 failed: {e}"));
        assert_eq!(r2.skipped_fresh, 1);
        assert_eq!(r2.generated, 1);

        let r3 = run_scheduled_report_sweep(&storage, &apply)
            .unwrap_or_else(|e| panic!("apply sweep 3 failed: {e}"));
        assert_eq!(r3.skipped_fresh, 2);
        assert_eq!(r3.generated, 0);
    }
}
