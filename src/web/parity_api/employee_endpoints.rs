//! RFC 32 M2/M3: 数字员工花名册、五维 KPI、OKR 反指标、日报/周报、团队治理与 HITL 提案 Web REST 端点。
//!
//! - `GET  /api/v1/body/employees?tenant=&lifecycle=`
//! - `POST /api/v1/body/employees`
//! - `GET  /api/v1/body/employees/fleet?tenant=&role_family=&lifecycle=&since=&until=&period=&include_retired=`
//! - `GET  /api/v1/body/employees/fleet/export?format=json|markdown|html&...`
//! - `POST /api/v1/body/employees/fleet/sweep`
//! - `GET  /api/v1/body/employees/:id`
//! - `POST /api/v1/body/employees/:id/bind-brain`
//! - `POST /api/v1/body/employees/:id/switch-role`
//! - `POST /api/v1/body/employees/:id/lifecycle`
//! - `POST /api/v1/body/employees/:id/bind-alias`
//! - `POST /api/v1/body/employees/:id/okr`
//! - `POST /api/v1/body/employees/:id/okr/checkin`
//! - `POST /api/v1/body/employees/:id/hitl-propose`
//! - `GET  /api/v1/body/employees/:id/kpi?since=&until=&period=&trend_limit=12`
//! - `GET  /api/v1/body/employees/:id/reports?cadence=daily|weekly&limit=20`
//! - `POST /api/v1/body/employees/:id/reports`
//! - `GET  /api/v1/body/employees/:id/report-export?cadence=weekly&format=json|markdown|html&since=&until=&narrative=false`
//! - `GET  /api/v1/body/employees/:id/risks?since=&until=`

use serde::Deserialize;
use serde_json::{json, Value};

use crate::body::employee_fleet::{
    compute_fleet_summary, render_fleet_report, run_scheduled_report_sweep,
    submit_employee_governance_proposal, FleetQueryOptions, HitlGovernanceProposalInput,
    ReportSweepOptions,
};
use crate::body::employee_identity::{
    bind_employee_brain, bind_legacy_agent_id, get_employee, list_employees, register_employee,
    switch_employee_role, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use crate::body::employee_okr_kpi::{
    collect_employee_risks, compute_employee_kpi, evaluate_employee_okr, load_latest_okr_contract,
    parse_okr_contract_str, record_okr_checkin_ex, save_okr_contract, OkrContract,
};
use crate::body::employee_report::{
    generate_employee_report, list_employee_reports, render_employee_report, ReportCadence,
    ReportExportFormat,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

use super::{check_auth, query_str};

fn decode_employee_segment(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') {
        return None;
    }
    let decoded = urlencoding::decode(trimmed)
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| trimmed.to_string());
    let clean = decoded.trim();
    if clean.is_empty() || clean.contains('/') || clean.contains('\\') || clean.contains("..") {
        return None;
    }
    Some(clean.to_string())
}

pub(super) fn opt_query<'a>(req: &'a HttpRequest, key: &str) -> Option<&'a str> {
    req.query_params
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_bool_query(req: &HttpRequest, key: &str, default_val: bool) -> bool {
    match opt_query(req, key).map(|s| s.to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "1" | "true" | "yes" | "on") => true,
        Some(v) if matches!(v.as_str(), "0" | "false" | "no" | "off") => false,
        _ => default_val,
    }
}

#[derive(Debug, Default, Deserialize)]
struct RegisterEmployeeBody {
    tenant: String,
    role_family: String,
    seq: Option<String>,
    badge: Option<String>,
    display_name: String,
    owner: Option<String>,
    role_id: Option<String>,
    brain_ref: Option<String>,
    autonomy_tier: Option<String>,
    #[serde(default)]
    legacy_agent_ids: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct BindBrainBody {
    brain_ref: String,
    reason: Option<String>,
    actor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SwitchRoleBody {
    role_id: String,
    reason: Option<String>,
    actor: Option<String>,
    #[serde(default)]
    allow_unpromoted: bool,
}

#[derive(Debug, Default, Deserialize)]
struct LifecycleBody {
    target: String,
    reason: Option<String>,
    actor: Option<String>,
    ticket: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct BindAliasBody {
    legacy_agent_id: String,
    actor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct OkrCheckinBody {
    kr_id: String,
    value: f64,
    period: Option<String>,
    note: Option<String>,
    evidence_ref: Option<String>,
    signed_by: Option<String>,
    confidence: Option<f64>,
    blocker_category: Option<String>,
    next_action: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct GenerateReportBody {
    cadence: Option<String>,
    since: Option<String>,
    until: Option<String>,
    #[serde(default)]
    narrative: bool,
    save: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct HitlProposeBody {
    period: Option<String>,
    since: Option<String>,
    until: Option<String>,
    requested_by: Option<String>,
    ttl_secs: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct FleetSweepBody {
    cadence: Option<String>,
    tenant: Option<String>,
    min_interval_hours: Option<i64>,
    max_per_sweep: Option<usize>,
    #[serde(default)]
    apply: bool,
    dry_run: Option<bool>,
}

fn parse_fleet_query_options(req: &HttpRequest) -> Result<FleetQueryOptions, HttpResponse> {
    let lifecycle = match opt_query(req, "lifecycle") {
        Some(raw) => match EmployeeLifecycle::parse_str(raw) {
            Ok(lc) => Some(lc),
            Err(e) => {
                return Err(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()));
            }
        },
        None => None,
    };
    Ok(FleetQueryOptions {
        tenant: opt_query(req, "tenant").map(str::to_string),
        role_family: opt_query(req, "role_family").map(str::to_string),
        lifecycle,
        since: opt_query(req, "since").map(str::to_string),
        until: opt_query(req, "until").map(str::to_string),
        period: opt_query(req, "period").map(str::to_string),
        include_retired: parse_bool_query(req, "include_retired", false),
    })
}

fn handle_fleet_summary(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let opts = match parse_fleet_query_options(req) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match compute_fleet_summary(storage, &opts) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_fleet_export(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let opts = match parse_fleet_query_options(req) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let fmt = match ReportExportFormat::parse_str(&query_str(req, "format", "markdown")) {
        Ok(f) => f,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let report = match compute_fleet_summary(storage, &opts) {
        Ok(r) => r,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let content = match render_fleet_report(&report, fmt) {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    if fmt == ReportExportFormat::Html {
        return HttpResponse::html(&content);
    }
    WebResponse::success(json!({
        "format": match fmt {
            ReportExportFormat::Json => "json",
            ReportExportFormat::Markdown => "markdown",
            ReportExportFormat::Html => "html",
        },
        "body_sha256": report.body_sha256,
        "content": content,
    }))
}

fn handle_fleet_sweep(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: FleetSweepBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    if body.apply && body.dry_run == Some(true) {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Contradictory parameters: apply=true and dry_run=true cannot both be set",
        );
    }
    let cadence = match ReportCadence::parse_str(body.cadence.as_deref().unwrap_or("daily")) {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let mut opts = ReportSweepOptions::for_cadence(cadence);
    opts.tenant = body.tenant.filter(|s| !s.trim().is_empty());
    if let Some(h) = body.min_interval_hours {
        opts.min_interval_hours = h;
    }
    if let Some(m) = body.max_per_sweep {
        opts.max_per_sweep = m;
    }
    // 默认严格 dry-run；仅显式 apply=true 或 dry_run=false 时落盘
    opts.dry_run = !(body.apply || body.dry_run == Some(false));
    match run_scheduled_report_sweep(storage, &opts) {
        Ok(res) => WebResponse::success(json!(res)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_list_employees(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let tenant = opt_query(req, "tenant");
    let lifecycle = match opt_query(req, "lifecycle") {
        Some(raw) => match EmployeeLifecycle::parse_str(raw) {
            Ok(lc) => Some(lc),
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        },
        None => None,
    };
    let employees = match list_employees(storage, tenant, lifecycle) {
        Ok(list) => list,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let mut probation = 0usize;
    let mut active = 0usize;
    let mut pip_restricted = 0usize;
    let mut retired = 0usize;
    for emp in &employees {
        match emp.lifecycle {
            EmployeeLifecycle::Probation => probation += 1,
            EmployeeLifecycle::Active => active += 1,
            EmployeeLifecycle::PipRestricted => pip_restricted += 1,
            EmployeeLifecycle::Retired => retired += 1,
        }
    }
    WebResponse::success(json!({
        "total_employees": employees.len(),
        "by_lifecycle": {
            "probation": probation,
            "active": active,
            "pip_restricted": pip_restricted,
            "retired": retired,
        },
        "employees": employees,
    }))
}

fn handle_register_employee(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: RegisterEmployeeBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let input = RegisterEmployeeInput {
        tenant: body.tenant,
        role_family: body.role_family,
        seq: body.seq,
        badge: body.badge,
        display_name: body.display_name,
        owner: body.owner,
        role_id: body.role_id,
        brain_ref: body.brain_ref,
        autonomy_tier: body.autonomy_tier,
        legacy_agent_ids: body.legacy_agent_ids,
    };
    match register_employee(storage, &input) {
        Ok(profile) => WebResponse::success(json!(profile)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_set_okr(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let raw_val: Value = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let actor = raw_val
        .get("actor")
        .and_then(Value::as_str)
        .map(str::to_string);
    let contract: OkrContract = if let Some(content) = raw_val.get("content").and_then(Value::as_str)
    {
        let fmt_hint = raw_val.get("format").and_then(Value::as_str);
        match parse_okr_contract_str(content, fmt_hint) {
            Ok(c) => c,
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        }
    } else if let Some(nested) = raw_val.get("contract") {
        match serde_json::from_value(nested.clone()) {
            Ok(c) => c,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid OKR contract JSON: {e}"),
                );
            }
        }
    } else {
        match serde_json::from_value(raw_val) {
            Ok(c) => c,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid OKR contract JSON: {e}"),
                );
            }
        }
    };
    match save_okr_contract(storage, emp_id, contract, actor.as_deref()) {
        Ok(saved) => WebResponse::success(json!(saved)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_get_kpi(req: &HttpRequest, storage: &Storage, emp_id: &str) -> HttpResponse {
    let since = opt_query(req, "since");
    let until = opt_query(req, "until");
    let period = opt_query(req, "period");
    let trend_limit = query_str(req, "trend_limit", "12")
        .parse::<usize>()
        .unwrap_or(12)
        .clamp(1, 50);

    let profile = match get_employee(storage, emp_id) {
        Ok(Some(p)) => p,
        Ok(None) => return WebResponse::error(StatusCode::NOT_FOUND, "未找到数字员工"),
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let kpi = match compute_employee_kpi(storage, &profile.deid, since, until) {
        Ok(k) => k,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let okr_eval = match evaluate_employee_okr(storage, &profile.deid, period, &kpi) {
        Ok(ev) => ev,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let okr_contract = match load_latest_okr_contract(storage, &profile.deid, period) {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let mut snapshots = match list_employee_reports(storage, &profile.deid, None, trend_limit) {
        Ok(list) => list,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    snapshots.reverse();
    let trend_points: Vec<Value> = snapshots
        .iter()
        .map(|r| {
            json!({
                "report_id": r.report_id,
                "cadence": r.cadence.as_str(),
                "generated_at": r.generated_at,
                "overall_score": r.kpi.overall_score,
                "delivery_score": r.kpi.delivery.score,
                "safety_score": r.kpi.safety.score,
                "autonomy_score": r.kpi.autonomy.score,
                "economics_score": r.kpi.economics.score,
                "evolution_score": r.kpi.evolution.score,
                "okr_score": r.okr_eval.as_ref().map(|o| o.weighted_kr_score),
                "veto_triggered": r.okr_eval.as_ref().map(|o| o.veto_triggered).unwrap_or(false),
            })
        })
        .collect();
    WebResponse::success(json!({
        "deid": profile.deid,
        "kpi": kpi,
        "okr_eval": okr_eval,
        "okr_contract": okr_contract,
        "trend_points": trend_points,
        "timeline_markers": profile.timeline_markers,
    }))
}

fn handle_generate_report(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: GenerateReportBody = if req.body.is_empty() {
        GenerateReportBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => {
                return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
            }
        }
    };
    let cadence_raw = body.cadence.as_deref().unwrap_or("weekly");
    let cadence = match ReportCadence::parse_str(cadence_raw) {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let persist = body.save.unwrap_or(true);
    let report = match generate_employee_report(
        storage,
        emp_id,
        cadence,
        body.since.as_deref(),
        body.until.as_deref(),
        body.narrative,
        persist,
    ) {
        Ok(r) => r,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let markdown = render_employee_report(&report, ReportExportFormat::Markdown).unwrap_or_default();
    WebResponse::success(json!({
        "report": report,
        "markdown": markdown,
    }))
}

fn handle_report_export(req: &HttpRequest, storage: &Storage, emp_id: &str) -> HttpResponse {
    let cadence_raw = query_str(req, "cadence", "weekly");
    let cadence = match ReportCadence::parse_str(&cadence_raw) {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let fmt_raw = query_str(req, "format", "json");
    let fmt = match ReportExportFormat::parse_str(&fmt_raw) {
        Ok(f) => f,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let narrative = parse_bool_query(req, "narrative", false);
    // GET strictly read-only: never persist snapshots
    let report = match generate_employee_report(
        storage,
        emp_id,
        cadence,
        opt_query(req, "since"),
        opt_query(req, "until"),
        narrative,
        false,
    ) {
        Ok(r) => r,
        Err(e) => return WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    };
    match fmt {
        ReportExportFormat::Html => match render_employee_report(&report, ReportExportFormat::Html)
        {
            Ok(html) => HttpResponse::html(&html),
            Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        },
        ReportExportFormat::Markdown => {
            match render_employee_report(&report, ReportExportFormat::Markdown) {
                Ok(md) => WebResponse::success(json!({
                    "deid": report.deid,
                    "cadence": report.cadence.as_str(),
                    "format": "markdown",
                    "report_id": report.report_id,
                    "body_sha256": report.body_sha256,
                    "content": md,
                })),
                Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
        ReportExportFormat::Json => WebResponse::success(json!(report)),
    }
}

pub fn try_route_body_employees(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let path = req.path.as_str();
    if path == "/api/v1/body/employees" {
        return match req.method {
            Method::Get => Some(handle_list_employees(req, storage)),
            Method::Post => Some(handle_register_employee(req, storage, auth_token)),
            _ => None,
        };
    }

    // RFC 32 M3: 团队级路由必须先于 `:id` 解析，避免 `fleet` 被误判为员工 ID
    if path == "/api/v1/body/employees/fleet" {
        return match req.method {
            Method::Get => Some(handle_fleet_summary(req, storage)),
            _ => None,
        };
    }
    if path == "/api/v1/body/employees/fleet/export" {
        return match req.method {
            Method::Get => Some(handle_fleet_export(req, storage)),
            _ => None,
        };
    }
    if path == "/api/v1/body/employees/fleet/sweep" {
        return match req.method {
            Method::Post => Some(handle_fleet_sweep(req, storage, auth_token)),
            _ => None,
        };
    }
    if path == "/api/v1/body/employees/calibration" {
        return match req.method {
            Method::Get => Some(super::employee_review_endpoints::handle_fleet_calibration(req, storage)),
            _ => None,
        };
    }
    if path == "/api/v1/body/employees/exec-summary" {
        return match req.method {
            Method::Get => Some(super::employee_persona_endpoints::handle_exec_summary(req, storage)),
            _ => None,
        };
    }
    if path == "/api/v1/body/employees/hr-funnel" {
        return match req.method {
            Method::Get => Some(super::employee_persona_endpoints::handle_hr_funnel(req, storage)),
            _ => None,
        };
    }
    if path == "/api/v1/body/employees/self-retro-fleet" {
        return match req.method {
            Method::Get => Some(super::employee_persona_endpoints::handle_self_retro_fleet(req, storage)),
            _ => None,
        };
    }

    let rest = path.strip_prefix("/api/v1/body/employees/")?;
    let mut parts = rest.split('/');
    let raw_id = parts.next()?;
    let action = parts.next();
    let sub_action = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let Some(emp_id) = decode_employee_segment(raw_id) else {
        return Some(WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Invalid employee id path segment",
        ));
    };

    match (req.method.clone(), action, sub_action) {
        (Method::Get, None, None) => Some(match get_employee(storage, &emp_id) {
            Ok(Some(profile)) => WebResponse::success(json!(profile)),
            Ok(None) => WebResponse::error(StatusCode::NOT_FOUND, "未找到数字员工"),
            Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }),
        (Method::Post, Some("bind-brain"), None) => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: BindBrainBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            Some(
                match bind_employee_brain(
                    storage,
                    &emp_id,
                    &body.brain_ref,
                    body.reason.as_deref(),
                    body.actor.as_deref(),
                ) {
                    Ok(p) => WebResponse::success(json!(p)),
                    Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
                },
            )
        }
        (Method::Post, Some("switch-role"), None) => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: SwitchRoleBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            Some(
                match switch_employee_role(
                    storage,
                    &emp_id,
                    &body.role_id,
                    body.reason.as_deref(),
                    body.actor.as_deref(),
                    !body.allow_unpromoted,
                ) {
                    Ok(p) => WebResponse::success(json!(p)),
                    Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
                },
            )
        }
        (Method::Post, Some("lifecycle"), None) => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: LifecycleBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            let target = match EmployeeLifecycle::parse_str(&body.target) {
                Ok(t) => t,
                Err(e) => return Some(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string())),
            };
            Some(
                match transition_employee_lifecycle(
                    storage,
                    &emp_id,
                    target,
                    body.reason.as_deref(),
                    body.actor.as_deref(),
                    body.ticket.as_deref(),
                ) {
                    Ok(p) => WebResponse::success(json!(p)),
                    Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
                },
            )
        }
        (Method::Post, Some("bind-alias"), None) => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: BindAliasBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            Some(
                match bind_legacy_agent_id(
                    storage,
                    &emp_id,
                    &body.legacy_agent_id,
                    body.actor.as_deref(),
                ) {
                    Ok(p) => WebResponse::success(json!(p)),
                    Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
                },
            )
        }
        (Method::Post, Some("okr"), None) => Some(handle_set_okr(req, storage, auth_token, &emp_id)),
        (Method::Post, Some("okr"), Some("checkin")) => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: OkrCheckinBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            Some(
                match record_okr_checkin_ex(
                    storage,
                    &emp_id,
                    &body.kr_id,
                    body.value,
                    body.period.as_deref(),
                    body.note.as_deref(),
                    body.evidence_ref.as_deref(),
                    body.signed_by.as_deref(),
                    body.confidence,
                    body.blocker_category.as_deref(),
                    body.next_action.as_deref(),
                ) {
                    Ok(rec) => WebResponse::success(json!(rec)),
                    Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
                },
            )
        }
        (Method::Post, Some("hitl-propose"), None) => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: HitlProposeBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            let input = HitlGovernanceProposalInput {
                id_or_alias: emp_id.clone(),
                period: body.period,
                since: body.since,
                until: body.until,
                requested_by: body
                    .requested_by
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "web-operator".to_string()),
                ttl_secs: body.ttl_secs.unwrap_or(86_400),
            };
            Some(match submit_employee_governance_proposal(storage, &input) {
                Ok(res) => WebResponse::success(json!(res)),
                Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
            })
        }
        (Method::Get, Some("kpi"), None) => Some(handle_get_kpi(req, storage, &emp_id)),
        (Method::Get, Some("reports"), None) => {
            let cadence = match opt_query(req, "cadence") {
                Some(raw) => match ReportCadence::parse_str(raw) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        return Some(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()));
                    }
                },
                None => None,
            };
            let limit = query_str(req, "limit", "20")
                .parse::<usize>()
                .unwrap_or(20)
                .clamp(1, 100);
            Some(match list_employee_reports(storage, &emp_id, cadence, limit) {
                Ok(reports) => WebResponse::success(json!({
                    "deid": emp_id,
                    "total": reports.len(),
                    "reports": reports,
                })),
                Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
            })
        }
        (Method::Post, Some("reports"), None) => {
            Some(handle_generate_report(req, storage, auth_token, &emp_id))
        }
        (Method::Get, Some("report-export"), None) => {
            Some(handle_report_export(req, storage, &emp_id))
        }
        (Method::Post, Some("shadow"), Some("graduate")) => Some(
            super::employee_shadow_endpoints::handle_shadow_graduate(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("shadow"), None) => Some(
            super::employee_shadow_endpoints::handle_shadow_get(req, storage, &emp_id),
        ),
        (Method::Post, Some("shadow"), None) => Some(
            super::employee_shadow_endpoints::handle_shadow_record(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Post, Some("leases"), Some("revoke")) => Some(
            super::employee_lease_endpoints::handle_lease_revoke(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("leases"), None) => Some(
            super::employee_lease_endpoints::handle_leases_get(storage, &emp_id),
        ),
        (Method::Post, Some("leases"), None) => Some(
            super::employee_lease_endpoints::handle_lease_grant(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("delegation-rollup"), None) => Some(
            super::employee_lease_endpoints::handle_delegation_rollup(req, storage, &emp_id),
        ),
        (Method::Get, Some("card"), None) => Some(
            super::employee_lease_endpoints::handle_employee_card_get(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Post, Some("shift"), Some("dispatch")) => Some(
            super::employee_lease_endpoints::handle_employee_shift_dispatch(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Post, Some("shift"), Some("complete")) => Some(
            super::employee_lease_endpoints::handle_employee_shift_complete(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("reviews"), None) => Some(
            super::employee_review_endpoints::handle_reviews_list(req, storage, &emp_id),
        ),
        (Method::Post, Some("reviews"), None) => Some(
            super::employee_review_endpoints::handle_review_open(req, storage, auth_token, &emp_id),
        ),
        (Method::Post, Some("reviews"), Some("self")) => Some(
            super::employee_review_endpoints::handle_review_self(req, storage, auth_token, &emp_id),
        ),
        (Method::Post, Some("reviews"), Some("peer")) => Some(
            super::employee_review_endpoints::handle_review_peer(req, storage, auth_token, &emp_id),
        ),
        (Method::Post, Some("reviews"), Some("manager")) => Some(
            super::employee_review_endpoints::handle_review_manager(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("self-retro"), None) => Some(
            super::employee_persona_endpoints::handle_employee_self_retro_get(
                req, storage, &emp_id,
            ),
        ),
        (Method::Post, Some("self-retro"), None) => Some(
            super::employee_persona_endpoints::handle_employee_self_retro_post(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("pip"), None) => Some(
            super::employee_persona_endpoints::handle_employee_pip_get(req, storage, &emp_id),
        ),
        (Method::Post, Some("pip"), None) => Some(
            super::employee_persona_endpoints::handle_employee_pip_post(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Post, Some("pip"), Some("close")) => Some(
            super::employee_persona_endpoints::handle_employee_pip_close(
                req, storage, auth_token, &emp_id,
            ),
        ),
        (Method::Get, Some("risks"), None) => Some(
            match collect_employee_risks(
                storage,
                &emp_id,
                opt_query(req, "since"),
                opt_query(req, "until"),
            ) {
                Ok(risks) => WebResponse::success(json!({
                    "deid": emp_id,
                    "total": risks.len(),
                    "risks": risks,
                })),
                Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
            },
        ),
        _ => None,
    }
}
