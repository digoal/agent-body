//! RFC 34: 数字员工月度跟踪复盘引擎 (`employee_monthly`)
//!
//! - 零新增 SQLite 表、零内置 LLM Token；
//! - 汇聚月度窗口内的历次 `weekly` 快照趋势、高频盲区聚类、换脑前后归因对比与下月结果导向行动项；
//! - Markdown / HTML 渲染严格使用 `escape_html` 防 XSS。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::body::employee_identity::DigitalEmployeeProfile;
use crate::body::employee_okr_kpi::{
    compute_employee_kpi, KpiFiveDimReport, OkrEvaluationReport, RiskItem,
};
use crate::body::employee_report::{
    escape_html, list_employee_reports, GapSummaryItem, ReportCadence,
};
use crate::storage::Storage;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeeklyTrendPoint {
    pub report_id: String,
    pub window_end: String,
    pub overall_kpi: f64,
    pub closed_tickets: usize,
    pub redline_breaches: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_score: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainAttributionSplit {
    pub switched_at: String,
    pub from_brain: String,
    pub to_brain: String,
    pub before_score: f64,
    pub after_score: f64,
    pub score_delta: f64,
    pub before_tickets: usize,
    pub after_tickets: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonthlyRetroSummary {
    pub outcome_headline: String,
    #[serde(default)]
    pub weekly_trend: Vec<WeeklyTrendPoint>,
    #[serde(default)]
    pub recurring_gaps: Vec<GapSummaryItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_attribution: Option<BrainAttributionSplit>,
    #[serde(default)]
    pub next_month_actions: Vec<String>,
}

fn parse_ts(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

#[allow(clippy::too_many_arguments)]
pub fn build_monthly_retro(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    kpi: &KpiFiveDimReport,
    okr_eval: Option<&OkrEvaluationReport>,
    top_gaps: &[GapSummaryItem],
    risks: &[RiskItem],
) -> MonthlyRetroSummary {
    let mut weekly_trend = Vec::new();
    if let Ok(weekly_snaps) = list_employee_reports(storage, &profile.deid, Some(ReportCadence::Weekly), 12) {
        for snap in weekly_snaps.into_iter().rev() {
            if let Some(dt) = parse_ts(&snap.generated_at) {
                if dt < start || dt > end {
                    continue;
                }
            }
            weekly_trend.push(WeeklyTrendPoint {
                report_id: snap.report_id,
                window_end: snap.window_end,
                overall_kpi: snap.kpi.overall_score,
                closed_tickets: snap.kpi.delivery.closed_tickets,
                redline_breaches: snap.kpi.safety.redline_breaches,
                okr_score: snap.okr_eval.map(|o| o.weighted_kr_score),
            });
        }
    }

    let brain_attribution = detect_brain_attribution(storage, profile, start, end);

    let outcome_headline = match okr_eval {
        Some(okr) => format!(
            "本月 OKR 加权达成 {:.1}%（{}），五维 KPI {:.1}，闭环工单 {}，红线违规 {}（反指标否决={}）",
            okr.weighted_kr_score * 100.0,
            okr.verdict.as_str(),
            kpi.overall_score,
            kpi.delivery.closed_tickets,
            kpi.safety.redline_breaches,
            okr.veto_triggered
        ),
        None => format!(
            "本月尚未绑定 OKR 契约；五维 KPI {:.1}，闭环工单 {}，红线违规 {}",
            kpi.overall_score, kpi.delivery.closed_tickets, kpi.safety.redline_breaches
        ),
    };

    let mut next_month_actions = Vec::new();
    if let Some(okr) = okr_eval {
        if okr.veto_triggered {
            next_month_actions.push("【P0 红线止血】立即复盘反指标违约根因，提交 HITL 审核是否收紧租约或进入 PIP".to_string());
        }
        for kr in okr.kr_results.iter().filter(|k| !k.met) {
            let conf_tag = kr
                .confidence_light
                .as_deref()
                .map(|l| format!(" [信心:{l}]"))
                .unwrap_or_default();
            next_month_actions.push(format!(
                "【KR 追赶】{} ({}) 当前进度 {:.0}%{} — 需明确下月责任人与里程碑",
                kr.kr_id,
                kr.title,
                kr.progress * 100.0,
                conf_tag
            ));
        }
    } else {
        next_month_actions.push("【目标补齐】尽快绑定下月 OKR 契约与反指标护栏，进入结果导向考核".to_string());
    }
    for g in top_gaps.iter().take(2) {
        next_month_actions.push(format!(
            "【FDE 补课】针对高频盲区 {} `{}`（命中 {} 次）补充语料与考卷断言",
            g.kind, g.target, g.count
        ));
    }
    for rk in risks.iter().filter(|r| r.severity == "critical" || r.severity == "high").take(2) {
        next_month_actions.push(format!("【风险闭环】{} — {}", rk.title, rk.remediation));
    }
    if next_month_actions.is_empty() {
        next_month_actions.push("【持续提效】核心目标达标且零高危风险，可评估提升自治租约并沉淀标杆案例".to_string());
    }

    MonthlyRetroSummary {
        outcome_headline,
        weekly_trend,
        recurring_gaps: top_gaps.to_vec(),
        brain_attribution,
        next_month_actions,
    }
}

fn detect_brain_attribution(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Option<BrainAttributionSplit> {
    if profile.brain_history.len() < 2 {
        return None;
    }
    let last_idx = profile.brain_history.len() - 1;
    for idx in (1..=last_idx).rev() {
        let cur = &profile.brain_history[idx];
        let prev = &profile.brain_history[idx - 1];
        let Some(sw_dt) = parse_ts(&cur.bound_at) else {
            continue;
        };
        if sw_dt <= start || sw_dt >= end {
            continue;
        }
        let before = compute_employee_kpi(
            storage,
            &profile.deid,
            Some(&start.to_rfc3339()),
            Some(&sw_dt.to_rfc3339()),
        )
        .ok()?;
        let after = compute_employee_kpi(
            storage,
            &profile.deid,
            Some(&sw_dt.to_rfc3339()),
            Some(&end.to_rfc3339()),
        )
        .ok()?;
        let delta = ((after.overall_score - before.overall_score) * 100.0).round() / 100.0;
        return Some(BrainAttributionSplit {
            switched_at: cur.bound_at.clone(),
            from_brain: prev.brain_ref.clone(),
            to_brain: cur.brain_ref.clone(),
            before_score: before.overall_score,
            after_score: after.overall_score,
            score_delta: delta,
            before_tickets: before.delivery.closed_tickets,
            after_tickets: after.delivery.closed_tickets,
        });
    }
    None
}

pub fn render_monthly_retro_md(m: &MonthlyRetroSummary) -> String {
    let mut s = String::new();
    s.push_str("## 月度跟踪复盘 (Monthly Outcome Review)\n\n");
    s.push_str(&format!("- **核心结果结论**: {}\n", m.outcome_headline));
    if !m.weekly_trend.is_empty() {
        s.push_str("\n### 周度趋势\n\n| 周报 | KPI 总分 | 闭环工单 | 红线 | OKR |\n|---|---:|---:|---:|---:|\n");
        for p in &m.weekly_trend {
            let okr_s = p
                .okr_score
                .map(|v| format!("{:.1}%", v * 100.0))
                .unwrap_or_else(|| "-".to_string());
            s.push_str(&format!(
                "| `{}` | {:.2} | {} | {} | {} |\n",
                p.report_id, p.overall_kpi, p.closed_tickets, p.redline_breaches, okr_s
            ));
        }
    }
    if let Some(ref ba) = m.brain_attribution {
        s.push_str(&format!(
            "\n### 换脑前后归因对比\n\n- `{}` -> `{}` (时间: `{}`)\n- 切换前 KPI: **{:.2}** ({} 单) -> 切换后 KPI: **{:.2}** ({} 单) | 变化: **`{:+.2}`**\n",
            ba.from_brain, ba.to_brain, ba.switched_at, ba.before_score, ba.before_tickets, ba.after_score, ba.after_tickets, ba.score_delta
        ));
    }
    s.push_str("\n### 下月结果导向行动项\n\n");
    for act in &m.next_month_actions {
        s.push_str(&format!("- {}\n", act));
    }
    s.push('\n');
    s
}

pub fn render_monthly_retro_html(m: &MonthlyRetroSummary) -> String {
    let trend_html = if m.weekly_trend.is_empty() {
        "<p class=\"meta\">本窗口内暂无周报快照趋势。</p>".to_string()
    } else {
        let rows: String = m
            .weekly_trend
            .iter()
            .map(|p| {
                let okr_s = p
                    .okr_score
                    .map(|v| format!("{:.1}%", v * 100.0))
                    .unwrap_or_else(|| "-".to_string());
                format!(
                    "<tr><td><code>{}</code></td><td>{:.2}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    escape_html(&p.report_id),
                    p.overall_kpi,
                    p.closed_tickets,
                    p.redline_breaches,
                    escape_html(&okr_s)
                )
            })
            .collect();
        format!(
            "<table><tr><th>周报</th><th>KPI</th><th>工单</th><th>红线</th><th>OKR</th></tr>{}</table>",
            rows
        )
    };
    let ba_html = match &m.brain_attribution {
        Some(ba) => format!(
            "<p><strong>换脑归因</strong>: <code>{}</code> → <code>{}</code> ({}) | {:.2} ({}单) → {:.2} ({}单) | Δ {:+.2}</p>",
            escape_html(&ba.from_brain),
            escape_html(&ba.to_brain),
            escape_html(&ba.switched_at),
            ba.before_score,
            ba.before_tickets,
            ba.after_score,
            ba.after_tickets,
            ba.score_delta
        ),
        None => String::new(),
    };
    let actions: String = m
        .next_month_actions
        .iter()
        .map(|a| format!("<li>{}</li>", escape_html(a)))
        .collect();
    format!(
        "<section class=\"card\"><h2>月度跟踪复盘</h2><p>{}</p>{}{}<h3>下月行动项</h3><ul>{}</ul></section>",
        escape_html(&m.outcome_headline),
        trend_html,
        ba_html,
        actions
    )
}
