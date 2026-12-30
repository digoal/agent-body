//! 证据优先零 Token 日报 / 周报引擎 (`employee_report` — RFC 32 M1)
//!
//! - 零新增 SQLite 表、零新增外部依赖、零内置 LLM Token 消耗；
//! - 复用 `kernel_event_log(stream = "de_report_snapshot")` 持久化防篡改报告快照（`body_sha256`）；
//! - 导出支持 `json` / `markdown` / `html`（HTML 全字段严格 XSS 转义）；
//! - `--narrative` 仅输出强证据锚定的外部大脑叙事 Prompt 模板（严守脑体分离）。

use std::collections::BTreeMap;

use agent_body_sdk::{
    canonical_json_string, sha256_hex as sdk_sha256_hex, EventQueryFilter, KernelEventRecord,
    KERNEL_EVENT_SCHEMA_VERSION,
};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::body::employee_identity::{
    emit_employee_telemetry, employee_match_identifiers, require_employee, DigitalEmployeeProfile,
    TimelineMarker,
};
use crate::body::employee_okr_kpi::{
    collect_employee_risks, compute_employee_kpi, default_time_window, evaluate_employee_okr,
    HitlRecommendation, KpiFiveDimReport, OkrEvaluationReport, RiskItem,
};
use crate::body::work_receipt::list_work_receipts;
use crate::ecosystem::role_pack_m3::FDE_GAP_SIGNAL_STREAM;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_REPORT_SNAPSHOT_STREAM: &str = "de_report_snapshot";
pub const DE_REPORT_SCHEMA_VERSION: &str = "agent-body.de_report.v1";
pub const EVENT_REPORT_SNAPSHOT_SAVED: &str = "report.snapshot_saved";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportCadence {
    Daily,
    Weekly,
    Monthly,
}

impl ReportCadence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "daily" | "day" | "shift" => Ok(Self::Daily),
            "weekly" | "week" | "ops" => Ok(Self::Weekly),
            "monthly" | "month" | "retro" => Ok(Self::Monthly),
            other => bail!("无效的报告周期 '{other}'，合法值: daily | weekly | monthly"),
        }
    }

    pub fn default_hours(self) -> i64 {
        match self {
            Self::Daily => 24,
            Self::Weekly => 24 * 7,
            Self::Monthly => 24 * 30,
        }
    }

    pub fn display_title(self) -> &'static str {
        match self {
            Self::Daily => "值班日报 (Shift Brief)",
            Self::Weekly => "运营周报 (Weekly Ops Review)",
            Self::Monthly => "月度跟踪复盘 (Monthly Outcome Review)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportExportFormat {
    Json,
    Markdown,
    Html,
}

impl ReportExportFormat {
    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "json" => Ok(Self::Json),
            "markdown" | "md" => Ok(Self::Markdown),
            "html" | "htm" => Ok(Self::Html),
            other => bail!("无效的导出格式 '{other}'，合法值: json | markdown | html"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptEvidenceItem {
    pub receipt_id: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_ref: Option<String>,
    pub generated_at: String,
    pub tool_total: usize,
    pub tool_succeeded: usize,
    pub tool_failed: usize,
    pub tool_denied: usize,
    pub idempotency_blocks: usize,
    pub body_sha256_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockerItem {
    pub source: String,
    pub reference_id: String,
    pub summary: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapSummaryItem {
    pub kind: String,
    pub target: String,
    pub count: usize,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeeklyDeltaSummary {
    pub prev_report_id: String,
    pub prev_generated_at: String,
    pub closed_tickets_delta: i64,
    pub overall_kpi_delta: f64,
    pub redline_breaches_delta: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_score_delta: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmployeeWorkReport {
    pub schema_version: String,
    pub report_id: String,
    pub cadence: ReportCadence,
    pub deid: String,
    pub uid: String,
    pub badge: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_brain: Option<String>,
    pub lifecycle: String,
    pub window_start: String,
    pub window_end: String,
    pub generated_at: String,
    #[serde(default)]
    pub completed_receipts: Vec<ReceiptEvidenceItem>,
    #[serde(default)]
    pub open_blockers: Vec<BlockerItem>,
    #[serde(default)]
    pub risks: Vec<RiskItem>,
    #[serde(default)]
    pub top_gaps: Vec<GapSummaryItem>,
    pub kpi: KpiFiveDimReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okr_eval: Option<OkrEvaluationReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_delta: Option<WeeklyDeltaSummary>,
    #[serde(default)]
    pub timeline_markers: Vec<TimelineMarker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<HitlRecommendation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrative_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_retro: Option<crate::body::employee_monthly::MonthlyRetroSummary>,
    pub body_sha256: String,
}

fn parse_rfc3339(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn in_window(ts: &str, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
    match parse_rfc3339(ts) {
        Some(dt) => dt >= start && dt <= end,
        None => true,
    }
}

/// 严格 HTML 转义防 XSS（覆盖 `&`, `<`, `>`, `"`, `'`）
pub fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 计算报告正文规范 SHA-256（不含 `body_sha256` 字段本身）
pub fn compute_report_body_sha256(report: &EmployeeWorkReport) -> String {
    let mut body = json!({
        "badge": report.badge,
        "cadence": report.cadence,
        "completed_receipts": report.completed_receipts,
        "current_brain": report.current_brain,
        "current_role": report.current_role,
        "deid": report.deid,
        "display_name": report.display_name,
        "generated_at": report.generated_at,
        "kpi": report.kpi,
        "lifecycle": report.lifecycle,
        "narrative_prompt": report.narrative_prompt,
        "okr_eval": report.okr_eval,
        "open_blockers": report.open_blockers,
        "recommendation": report.recommendation,
        "report_id": report.report_id,
        "risks": report.risks,
        "schema_version": report.schema_version,
        "timeline_markers": report.timeline_markers,
        "top_gaps": report.top_gaps,
        "uid": report.uid,
        "weekly_delta": report.weekly_delta,
        "window_end": report.window_end,
        "window_start": report.window_start,
    });
    if let Some(ref mr) = report.monthly_retro {
        if let Some(obj) = body.as_object_mut() {
            obj.insert("monthly_retro".to_string(), json!(mr));
        }
    }
    let canonical = canonical_json_string(&body);
    sdk_sha256_hex(canonical.as_bytes())
}

fn collect_completed_receipts(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Vec<ReceiptEvidenceItem> {
    let ids = employee_match_identifiers(profile);
    let mut out = Vec::new();
    for r in list_work_receipts(storage, 0) {
        if !in_window(&r.generated_at, start, end) {
            continue;
        }
        let matched = r
            .agent_id
            .as_deref()
            .map(str::trim)
            .map(|a| ids.contains(&a.to_ascii_lowercase()))
            .unwrap_or(false);
        if !matched {
            continue;
        }
        let prefix: String = r.body_sha256.chars().take(12).collect();
        out.push(ReceiptEvidenceItem {
            receipt_id: r.receipt_id,
            session_id: r.session_id,
            ticket_ref: r.ticket_ref,
            generated_at: r.generated_at,
            tool_total: r.tool_calls_summary.total,
            tool_succeeded: r.tool_calls_summary.succeeded,
            tool_failed: r.tool_calls_summary.failed,
            tool_denied: r.tool_calls_summary.denied,
            idempotency_blocks: r.idempotency_blocks,
            body_sha256_prefix: prefix,
        });
    }
    out
}

fn collect_open_blockers(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
) -> Vec<BlockerItem> {
    let ids = employee_match_identifiers(profile);
    let cps = storage
        .list_body_checkpoints(Some("active"), 50)
        .unwrap_or_default();
    let mut blockers = Vec::new();
    for cp in cps {
        if cp.open_blockers.is_empty() {
            continue;
        }
        let brain_lower = cp.from_brain.to_ascii_lowercase();
        let goal_lower = cp.goal_summary.to_ascii_lowercase();
        let matches = ids.iter().any(|id| {
            !id.is_empty() && (brain_lower.contains(id) || goal_lower.contains(id))
        }) || profile
            .current_brain
            .as_ref()
            .map(|b| brain_lower.contains(&b.client.to_ascii_lowercase()))
            .unwrap_or(false);
        if !matches {
            continue;
        }
        for b in cp.open_blockers {
            let trimmed = b.trim();
            if !trimmed.is_empty() {
                blockers.push(BlockerItem {
                    source: "body_checkpoint".to_string(),
                    reference_id: cp.checkpoint_id.clone(),
                    summary: trimmed.to_string(),
                    updated_at: cp.created_at.clone(),
                });
            }
        }
    }
    blockers
}

fn collect_top_gaps(
    storage: &Storage,
    profile: &DigitalEmployeeProfile,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    limit: usize,
) -> Vec<GapSummaryItem> {
    let ids = employee_match_identifiers(profile);
    let bound_role = profile.current_role.as_ref().map(|r| r.role_id.as_str());
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(FDE_GAP_SIGNAL_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .unwrap_or_default();
    let mut buckets: BTreeMap<(String, String), (usize, String)> = BTreeMap::new();
    for ev in events {
        if !in_window(&ev.occurred_at, start, end) {
            continue;
        }
        let ev_role = ev.payload.get("role_id").and_then(Value::as_str);
        let ev_deid = ev
            .payload
            .get("meta")
            .and_then(|m| m.get("deid"))
            .and_then(Value::as_str);
        let matched = ev_deid
            .map(|d| ids.contains(&d.to_ascii_lowercase()))
            .unwrap_or(false)
            || (bound_role.is_some() && ev_role == bound_role);
        if !matched {
            continue;
        }
        let kind = ev
            .payload
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let target = ev
            .payload
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let entry = buckets
            .entry((kind, target))
            .or_insert_with(|| (0usize, ev.occurred_at.clone()));
        entry.0 += 1;
        if ev.occurred_at > entry.1 {
            entry.1 = ev.occurred_at.clone();
        }
    }
    let mut items: Vec<GapSummaryItem> = buckets
        .into_iter()
        .map(|((kind, target), (count, last_seen_at))| GapSummaryItem {
            kind,
            target,
            count,
            last_seen_at,
        })
        .collect();
    items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| b.last_seen_at.cmp(&a.last_seen_at)));
    items.truncate(limit);
    items
}

fn build_narrative_prompt(report: &EmployeeWorkReport) -> String {
    let mut lines = Vec::new();
    lines.push("你是企业数字员工绩效汇报整理助手。请基于以下【确定性证据清单】撰写一份简洁、专业、面向管理者的中文汇报。".to_string());
    lines.push("硬约束：严禁编造任何未在下方出现的数字、工单或结论；每条关键陈述必须在括号内引用真实证据编号（如 receipt_id / checkpoint_id / event）。".to_string());
    lines.push(String::new());
    lines.push(format!(
        "员工: {} ({} / {}) | 周期: {} | 窗口: {} ~ {}",
        report.display_name,
        report.badge,
        report.deid,
        report.cadence.as_str(),
        report.window_start,
        report.window_end
    ));
    lines.push(format!(
        "五维 KPI 总分: {:.2} | 交付: {:.2} ({} 单) | 安全: {:.2} (红线违规 {}) | 自治: {:.2} | 经济: {:.2} (省 {} tok) | 进化: {:.2}",
        report.kpi.overall_score,
        report.kpi.delivery.score,
        report.kpi.delivery.closed_tickets,
        report.kpi.safety.score,
        report.kpi.safety.redline_breaches,
        report.kpi.autonomy.score,
        report.kpi.economics.score,
        report.kpi.economics.est_tokens_saved,
        report.kpi.evolution.score,
    ));
    if let Some(ref okr) = report.okr_eval {
        lines.push(format!(
            "OKR 裁决: {} (加权 {:.1}%, veto_triggered={}, 建议={})",
            okr.verdict.as_str(),
            okr.weighted_kr_score * 100.0,
            okr.veto_triggered,
            okr.recommendation.kind.as_str()
        ));
    }
    if !report.completed_receipts.is_empty() {
        lines.push("已完成工单回执:".to_string());
        for r in &report.completed_receipts {
            lines.push(format!(
                "- [{}] ticket={} tools={}/{} sha256={}...",
                r.receipt_id,
                r.ticket_ref.as_deref().unwrap_or("-"),
                r.tool_succeeded,
                r.tool_total,
                r.body_sha256_prefix
            ));
        }
    }
    if !report.risks.is_empty() {
        lines.push("风险项:".to_string());
        for rk in &report.risks {
            lines.push(format!("- [{}] {}: {} (count={})", rk.severity, rk.category, rk.title, rk.count));
        }
    }
    if !report.open_blockers.is_empty() {
        lines.push("在途阻塞:".to_string());
        for b in &report.open_blockers {
            lines.push(format!("- [{}] {}", b.reference_id, b.summary));
        }
    }
    lines.join("\n")
}

/// 查询指定数字员工的历史报告快照（最新在前）
pub fn list_employee_reports(
    storage: &Storage,
    id_or_alias: &str,
    cadence: Option<ReportCadence>,
    limit: usize,
) -> Result<Vec<EmployeeWorkReport>> {
    let profile = require_employee(storage, id_or_alias)?;
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(DE_REPORT_SNAPSHOT_STREAM.to_string()),
            limit: 0,
            ..Default::default()
        })
        .context("查询 de_report_snapshot 事件流失败")?;
    let mut reports: Vec<EmployeeWorkReport> = events
        .into_iter()
        .filter_map(|ev| serde_json::from_value::<EmployeeWorkReport>(ev.payload).ok())
        .filter(|r| r.deid.eq_ignore_ascii_case(&profile.deid))
        .filter(|r| cadence.map(|c| r.cadence == c).unwrap_or(true))
        .collect();
    reports.reverse();
    if limit > 0 && reports.len() > limit {
        reports.truncate(limit);
    }
    Ok(reports)
}

/// 生成证据优先零 Token 日报 / 周报（可选保存防篡改快照与生成外部大脑叙事 Prompt）
pub fn generate_employee_report(
    storage: &Storage,
    id_or_alias: &str,
    cadence: ReportCadence,
    since: Option<&str>,
    until: Option<&str>,
    include_narrative_prompt: bool,
    persist_snapshot: bool,
) -> Result<EmployeeWorkReport> {
    let profile = require_employee(storage, id_or_alias)?;
    let (start, end) = default_time_window(cadence.default_hours(), since, until)?;
    let start_s = start.to_rfc3339();
    let end_s = end.to_rfc3339();

    let kpi = compute_employee_kpi(storage, &profile.deid, Some(&start_s), Some(&end_s))?;
    let okr_eval = evaluate_employee_okr(storage, &profile.deid, None, &kpi)?;
    let risks = collect_employee_risks(storage, &profile.deid, Some(&start_s), Some(&end_s))?;
    let completed_receipts = collect_completed_receipts(storage, &profile, start, end);
    let open_blockers = collect_open_blockers(storage, &profile);
    let top_gaps = collect_top_gaps(storage, &profile, start, end, 3);

    let prev_reports = list_employee_reports(storage, &profile.deid, Some(cadence), 1)?;
    let weekly_delta = prev_reports.first().map(|prev| {
        let okr_score_delta = match (&okr_eval, &prev.okr_eval) {
            (Some(cur), Some(old)) => {
                Some(((cur.weighted_kr_score - old.weighted_kr_score) * 10000.0).round() / 10000.0)
            }
            _ => None,
        };
        WeeklyDeltaSummary {
            prev_report_id: prev.report_id.clone(),
            prev_generated_at: prev.generated_at.clone(),
            closed_tickets_delta: kpi.delivery.closed_tickets as i64
                - prev.kpi.delivery.closed_tickets as i64,
            overall_kpi_delta: ((kpi.overall_score - prev.kpi.overall_score) * 100.0).round()
                / 100.0,
            redline_breaches_delta: kpi.safety.redline_breaches as i64
                - prev.kpi.safety.redline_breaches as i64,
            okr_score_delta,
        }
    });

    let recommendation = okr_eval.as_ref().map(|o| o.recommendation.clone());
    let now = Utc::now().to_rfc3339();
    let report_id = format!("rep-{}-{}", cadence.as_str(), &Uuid::new_v4().simple().to_string()[..12]);

    let monthly_retro = if cadence == ReportCadence::Monthly {
        Some(crate::body::employee_monthly::build_monthly_retro(
            storage,
            &profile,
            start,
            end,
            &kpi,
            okr_eval.as_ref(),
            &top_gaps,
            &risks,
        ))
    } else {
        None
    };

    let mut report = EmployeeWorkReport {
        schema_version: DE_REPORT_SCHEMA_VERSION.to_string(),
        report_id: report_id.clone(),
        cadence,
        deid: profile.deid.clone(),
        uid: profile.uid.clone(),
        badge: profile.badge.clone(),
        display_name: profile.display_name.clone(),
        current_role: profile.current_role.as_ref().map(|r| r.role_id.clone()),
        current_brain: profile.current_brain.as_ref().map(|b| b.brain_ref.clone()),
        lifecycle: profile.lifecycle.as_str().to_string(),
        window_start: start_s,
        window_end: end_s,
        generated_at: now.clone(),
        completed_receipts,
        open_blockers,
        risks,
        top_gaps,
        kpi: kpi.clone(),
        okr_eval,
        weekly_delta,
        timeline_markers: kpi.brain_markers,
        recommendation,
        narrative_prompt: None,
        monthly_retro,
        body_sha256: String::new(),
    };
    if include_narrative_prompt {
        report.narrative_prompt = Some(build_narrative_prompt(&report));
    }
    report.body_sha256 = compute_report_body_sha256(&report);

    if persist_snapshot {
        let payload = serde_json::to_value(&report).context("序列化数字员工报告快照失败")?;
        let record = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("derep-{report_id}"),
            stream: DE_REPORT_SNAPSHOT_STREAM.to_string(),
            event_type: EVENT_REPORT_SNAPSHOT_SAVED.to_string(),
            source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
            entity_id: Some(profile.deid.clone()),
            occurred_at: now,
            payload,
            evidence_sha256: report.body_sha256.clone(),
            action: None,
        };
        storage
            .provider()
            .event_append(DE_REPORT_SNAPSHOT_STREAM, &record)
            .context("保存报告快照至 de_report_snapshot 失败")?;
        emit_employee_telemetry(
            storage,
            "report_save",
            cadence.as_str(),
            &profile.deid,
            &format!("report_id={report_id} tickets={}", report.kpi.delivery.closed_tickets),
        );
        if report.okr_eval.as_ref().is_some_and(|o| o.veto_triggered) {
            emit_employee_telemetry(
                storage,
                "okr_veto",
                "triggered",
                &profile.deid,
                &format!("report_id={report_id}"),
            );
        }
    }

    Ok(report)
}

/// 渲染报告为 JSON / Markdown / HTML（HTML 严格转义防 XSS）
pub fn render_employee_report(
    report: &EmployeeWorkReport,
    format: ReportExportFormat,
) -> Result<String> {
    match format {
        ReportExportFormat::Json => {
            serde_json::to_string_pretty(report).context("序列化报告 JSON 失败")
        }
        ReportExportFormat::Markdown => Ok(render_markdown(report)),
        ReportExportFormat::Html => Ok(render_html(report)),
    }
}

fn render_markdown(r: &EmployeeWorkReport) -> String {
    let mut s = String::new();
    s.push_str(&format!("# {} — {} ({})\n\n", r.cadence.display_title(), r.display_name, r.badge));
    s.push_str(&format!(
        "- **DEID**: `{}` | **UID**: `{}` | **生命周期**: `{}`\n",
        r.deid, r.uid, r.lifecycle
    ));
    s.push_str(&format!(
        "- **岗位**: `{}` | **当前大脑**: `{}`\n",
        r.current_role.as_deref().unwrap_or("-"),
        r.current_brain.as_deref().unwrap_or("-")
    ));
    s.push_str(&format!(
        "- **统计窗口**: `{}` ~ `{}` | **防篡改指纹**: `{}`\n\n",
        r.window_start,
        r.window_end,
        &r.body_sha256[..r.body_sha256.len().min(16)]
    ));

    s.push_str("## 五维 KPI 概览\n\n");
    s.push_str("| 维度 | 得分 | 关键指标 |\n|---|---:|---|\n");
    s.push_str(&format!(
        "| 交付 (Delivery) | {:.2} | 工单 {} / 成功率 {:.1}% |\n",
        r.kpi.delivery.score,
        r.kpi.delivery.closed_tickets,
        r.kpi.delivery.first_pass_rate * 100.0
    ));
    s.push_str(&format!(
        "| 安全合规 (Safety) | {:.2} | 红线违规 {} / 回滚 {} (veto={}) |\n",
        r.kpi.safety.score,
        r.kpi.safety.redline_breaches,
        r.kpi.safety.rollback_count,
        r.kpi.safety.veto_breached
    ));
    s.push_str(&format!(
        "| 自治效率 (Autonomy) | {:.2} | 独立闭环率 {:.1}% / 熔断 {} |\n",
        r.kpi.autonomy.score,
        r.kpi.autonomy.independent_closure_rate * 100.0,
        r.kpi.autonomy.loop_breaker_triggers
    ));
    s.push_str(&format!(
        "| 单位经济学 (Economics) | {:.2} | 省 {} tok / 预算合规 {:.1}% |\n",
        r.kpi.economics.score,
        r.kpi.economics.est_tokens_saved,
        r.kpi.economics.budget_compliance_rate * 100.0
    ));
    s.push_str(&format!(
        "| 成长进化 (Evolution) | {:.2} | 盲区信号 {} / 0 命中 {} |\n",
        r.kpi.evolution.score, r.kpi.evolution.knowledge_gap_signals, r.kpi.evolution.zero_hit_count
    ));
    s.push_str(&format!("| **综合总分** | **{:.2}** | - |\n\n", r.kpi.overall_score));

    if let Some(ref d) = r.weekly_delta {
        s.push_str("## 较上期快照变化 (Delta)\n\n");
        s.push_str(&format!(
            "- 对比快照: `{}` (`{}`)\n- 工单变化: `{:+}` | 总分变化: `{:+.2}` | 红线变化: `{:+}`\n\n",
            d.prev_report_id, d.prev_generated_at, d.closed_tickets_delta, d.overall_kpi_delta, d.redline_breaches_delta
        ));
    }

    if let Some(ref okr) = r.okr_eval {
        s.push_str(&format!(
            "## OKR 评估 (`{}` · {})\n\n- 加权进度: **{:.1}%** | 反指标否决: `{}` | 裁决: **`{}`**\n- HITL 建议: **`{}`** — {}\n\n",
            okr.contract_id,
            okr.period,
            okr.weighted_kr_score * 100.0,
            okr.veto_triggered,
            okr.verdict.as_str(),
            okr.recommendation.kind.as_str(),
            okr.recommendation.summary
        ));
    }

    s.push_str(&format!("## 已完成工单回执 ({})\n\n", r.completed_receipts.len()));
    if r.completed_receipts.is_empty() {
        s.push_str("- (本窗口无已归属工单回执)\n\n");
    } else {
        for item in &r.completed_receipts {
            s.push_str(&format!(
                "- `{}` ticket=`{}` tools={}/{} sha256=`{}...`\n",
                item.receipt_id,
                item.ticket_ref.as_deref().unwrap_or("-"),
                item.tool_succeeded,
                item.tool_total,
                item.body_sha256_prefix
            ));
        }
        s.push('\n');
    }

    s.push_str(&format!("## 在途阻塞 ({})\n\n", r.open_blockers.len()));
    if r.open_blockers.is_empty() {
        s.push_str("- (无)\n\n");
    } else {
        for b in &r.open_blockers {
            s.push_str(&format!("- [{}] `{}`: {}\n", b.source, b.reference_id, b.summary));
        }
        s.push('\n');
    }

    s.push_str(&format!("## 风险雷达 ({})\n\n", r.risks.len()));
    if r.risks.is_empty() {
        s.push_str("- (当前无风险告警)\n\n");
    } else {
        for rk in &r.risks {
            s.push_str(&format!(
                "- **[{}]** `{}`: {} (count={}) — {}\n",
                rk.severity, rk.category, rk.title, rk.count, rk.remediation
            ));
        }
        s.push('\n');
    }

    s.push_str(&format!("## Top 知识盲区 ({})\n\n", r.top_gaps.len()));
    if r.top_gaps.is_empty() {
        s.push_str("- (无)\n\n");
    } else {
        for g in &r.top_gaps {
            s.push_str(&format!("- `{}` `{}` (count={})\n", g.kind, g.target, g.count));
        }
        s.push('\n');
    }

    if let Some(ref mr) = r.monthly_retro {
        s.push_str(&crate::body::employee_monthly::render_monthly_retro_md(mr));
    }

    if let Some(ref prompt) = r.narrative_prompt {
        s.push_str("## 外部大脑叙事 Prompt 模板 (--narrative)\n\n```text\n");
        s.push_str(prompt);
        s.push_str("\n```\n");
    }
    s
}

fn render_html(r: &EmployeeWorkReport) -> String {
    let mut receipts_html = String::new();
    if r.completed_receipts.is_empty() {
        receipts_html.push_str("<li>(本窗口无已归属工单回执)</li>");
    } else {
        for item in &r.completed_receipts {
            receipts_html.push_str(&format!(
                "<li><code>{}</code> · ticket={} · tools={}/{} · sha256=<code>{}...</code></li>",
                escape_html(&item.receipt_id),
                escape_html(item.ticket_ref.as_deref().unwrap_or("-")),
                item.tool_succeeded,
                item.tool_total,
                escape_html(&item.body_sha256_prefix)
            ));
        }
    }

    let mut blockers_html = String::new();
    if r.open_blockers.is_empty() {
        blockers_html.push_str("<li>(无)</li>");
    } else {
        for b in &r.open_blockers {
            blockers_html.push_str(&format!(
                "<li><code>{}</code>: {}</li>",
                escape_html(&b.reference_id),
                escape_html(&b.summary)
            ));
        }
    }

    let mut risks_html = String::new();
    if r.risks.is_empty() {
        risks_html.push_str("<li>(当前无风险告警)</li>");
    } else {
        for rk in &r.risks {
            risks_html.push_str(&format!(
                "<li><strong>[{}]</strong> {} (count={}) — {}</li>",
                escape_html(&rk.severity),
                escape_html(&rk.title),
                rk.count,
                escape_html(&rk.remediation)
            ));
        }
    }

    let okr_block = if let Some(ref okr) = r.okr_eval {
        format!(
            "<section class=\"card\"><h2>OKR 评估 ({})</h2><p>加权进度: <strong>{:.1}%</strong> · 反指标否决: <code>{}</code> · 裁决: <strong>{}</strong></p><p>HITL 建议: <code>{}</code> — {}</p></section>",
            escape_html(&okr.period),
            okr.weighted_kr_score * 100.0,
            okr.veto_triggered,
            escape_html(okr.verdict.as_str()),
            escape_html(okr.recommendation.kind.as_str()),
            escape_html(&okr.recommendation.summary)
        )
    } else {
        String::new()
    };

    let monthly_block = r
        .monthly_retro
        .as_ref()
        .map(crate::body::employee_monthly::render_monthly_retro_html)
        .unwrap_or_default();

    let sha_prefix: String = r.body_sha256.chars().take(16).collect();
    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<title>{title} - {badge}</title>
<style>
body{{font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;background:#f8fafc;color:#0f172a;margin:0;padding:24px;line-height:1.6}}
.wrap{{max-width:960px;margin:0 auto}}
.card{{background:#fff;border:1px solid #e2e8f0;border-radius:10px;padding:18px 22px;margin-bottom:16px;box-shadow:0 1px 2px rgba(15,23,42,.04)}}
h1{{margin:0 0 8px;font-size:22px}}
h2{{margin:0 0 10px;font-size:16px;color:#1e293b}}
table{{width:100%;border-collapse:collapse}}
th,td{{text-align:left;padding:8px 10px;border-bottom:1px solid #e2e8f0}}
code{{background:#f1f5f9;padding:2px 5px;border-radius:4px;font-size:12px}}
.meta{{font-size:13px;color:#475569}}
</style>
</head>
<body>
<div class="wrap">
  <section class="card">
    <h1>{title} — {display_name} ({badge})</h1>
    <div class="meta">DEID: <code>{deid}</code> · UID: <code>{uid}</code> · 生命周期: <code>{lifecycle}</code> · 岗位: <code>{role}</code> · 大脑: <code>{brain}</code></div>
    <div class="meta">窗口: {win_start} ~ {win_end} · 防篡改指纹: <code>{sha_prefix}</code></div>
  </section>
  <section class="card">
    <h2>五维 KPI 概览（综合总分：{overall:.2}）</h2>
    <table>
      <tr><th>维度</th><th>得分</th><th>摘要</th></tr>
      <tr><td>交付 (Delivery)</td><td>{s_del:.2}</td><td>工单 {tickets} / 成功率 {fpr:.1}%</td></tr>
      <tr><td>安全合规 (Safety)</td><td>{s_saf:.2}</td><td>红线违规 {redline} / 回滚 {rollbacks}</td></tr>
      <tr><td>自治效率 (Autonomy)</td><td>{s_aut:.2}</td><td>独立闭环率 {icr:.1}% / 熔断 {loops}</td></tr>
      <tr><td>单位经济学 (Economics)</td><td>{s_eco:.2}</td><td>节省 {tok} tok</td></tr>
      <tr><td>成长进化 (Evolution)</td><td>{s_evo:.2}</td><td>盲区信号 {gaps} / 0 命中 {zh}</td></tr>
    </table>
  </section>
  {okr_block}
  {monthly_block}
  <section class="card"><h2>已完成工单回执</h2><ul>{receipts_html}</ul></section>
  <section class="card"><h2>在途阻塞</h2><ul>{blockers_html}</ul></section>
  <section class="card"><h2>风险雷达</h2><ul>{risks_html}</ul></section>
</div>
</body>
</html>"#,
        title = escape_html(r.cadence.display_title()),
        display_name = escape_html(&r.display_name),
        badge = escape_html(&r.badge),
        deid = escape_html(&r.deid),
        uid = escape_html(&r.uid),
        lifecycle = escape_html(&r.lifecycle),
        role = escape_html(r.current_role.as_deref().unwrap_or("-")),
        brain = escape_html(r.current_brain.as_deref().unwrap_or("-")),
        win_start = escape_html(&r.window_start),
        win_end = escape_html(&r.window_end),
        sha_prefix = escape_html(&sha_prefix),
        overall = r.kpi.overall_score,
        s_del = r.kpi.delivery.score,
        tickets = r.kpi.delivery.closed_tickets,
        fpr = r.kpi.delivery.first_pass_rate * 100.0,
        s_saf = r.kpi.safety.score,
        redline = r.kpi.safety.redline_breaches,
        rollbacks = r.kpi.safety.rollback_count,
        s_aut = r.kpi.autonomy.score,
        icr = r.kpi.autonomy.independent_closure_rate * 100.0,
        loops = r.kpi.autonomy.loop_breaker_triggers,
        s_eco = r.kpi.economics.score,
        tok = r.kpi.economics.est_tokens_saved,
        s_evo = r.kpi.evolution.score,
        gaps = r.kpi.evolution.knowledge_gap_signals,
        zh = r.kpi.evolution.zero_hit_count,
        okr_block = okr_block,
        monthly_block = monthly_block,
        receipts_html = receipts_html,
        blockers_html = blockers_html,
        risks_html = risks_html,
    )
}
