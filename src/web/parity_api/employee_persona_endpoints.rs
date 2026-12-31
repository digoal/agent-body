//! RFC 40 REST 端点：CEO 经营经济账、HR 人才漏斗与 PIP 整改计划、数字员工证据化自省。

use serde::Deserialize;
use serde_json::json;

use crate::body::employee_exec::{build_exec_summary, ExecEconomicsAssumptions};
use crate::body::employee_hr_ops::{
    build_hr_funnel_report, close_pip_plan, create_pip_plan, get_active_pip_evaluation,
    list_pip_plans, PipPlanCreateInput,
};
use crate::body::employee_self_retro::{
    build_fleet_self_retro_summary, build_self_retro_packet, commit_self_retro, list_self_retros,
    CommitmentDraft, SelfRetroCommitInput,
};
use crate::storage::Storage;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};
use crate::web::api::WebResponse;

use super::check_auth;

fn query_window(req: &HttpRequest, default_val: &str) -> String {
    req.query_params
        .get("window")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_val)
        .to_string()
}

fn query_f64(req: &HttpRequest, key: &str, default_val: f64) -> f64 {
    req.query_params
        .get(key)
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(default_val)
}

pub fn handle_exec_summary(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let window = query_window(req, "7d");
    let defaults = ExecEconomicsAssumptions::default();
    let assumptions = ExecEconomicsAssumptions {
        human_hour_rate_usd: query_f64(req, "human_hour_rate_usd", defaults.human_hour_rate_usd),
        est_human_mins_per_ticket: query_f64(
            req,
            "est_human_mins_per_ticket",
            defaults.est_human_mins_per_ticket,
        ),
        usd_per_1m_tokens: query_f64(req, "usd_per_1m_tokens", defaults.usd_per_1m_tokens),
    };
    match build_exec_summary(storage, &window, Some(assumptions)) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_hr_funnel(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let window = query_window(req, "7d");
    match build_hr_funnel_report(storage, &window) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_self_retro_fleet(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let window = query_window(req, "7d");
    match build_fleet_self_retro_summary(storage, &window) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_employee_self_retro_get(
    req: &HttpRequest,
    storage: &Storage,
    emp_id: &str,
) -> HttpResponse {
    let window = query_window(req, "7d");
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(10)
        .clamp(1, 50);
    let packet = match build_self_retro_packet(storage, emp_id, &window) {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    };
    let history = list_self_retros(storage, emp_id, limit).unwrap_or_default();
    WebResponse::success(json!({
        "packet": packet,
        "history": history,
    }))
}

#[derive(Debug, Default, Deserialize)]
struct SelfRetroCommitBody {
    #[serde(default)]
    window: Option<String>,
    #[serde(default)]
    what_went_well: Vec<String>,
    #[serde(default)]
    what_went_wrong: Vec<String>,
    #[serde(default)]
    evidence_refs: Vec<String>,
    #[serde(default)]
    root_causes: Vec<String>,
    #[serde(default)]
    next_shift_commitments: Vec<CommitmentDraft>,
}

pub fn handle_employee_self_retro_post(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: SelfRetroCommitBody = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    let input = SelfRetroCommitInput {
        window: body.window.unwrap_or_else(|| "7d".to_string()),
        what_went_well: body.what_went_well,
        what_went_wrong: body.what_went_wrong,
        evidence_refs: body.evidence_refs,
        root_causes: body.root_causes,
        next_shift_commitments: body.next_shift_commitments,
    };
    match commit_self_retro(storage, emp_id, &input) {
        Ok(rec) => WebResponse::success(json!(rec)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_employee_pip_get(
    req: &HttpRequest,
    storage: &Storage,
    emp_id: &str,
) -> HttpResponse {
    let window = query_window(req, "14d");
    let active = match get_active_pip_evaluation(storage, emp_id, &window) {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    };
    let history = list_pip_plans(storage, emp_id).unwrap_or_default();
    WebResponse::success(json!({
        "deid": emp_id,
        "active": active,
        "history": history,
    }))
}

#[derive(Debug, Default, Deserialize)]
struct PipCreateBody {
    owner: String,
    reason: String,
    #[serde(default = "default_target_kpi")]
    target_min_kpi: f64,
    #[serde(default = "default_true")]
    require_zero_redlines: bool,
    #[serde(default = "default_min_tickets")]
    min_closed_tickets: usize,
    #[serde(default)]
    min_followup_improved: usize,
    #[serde(default = "default_due_days")]
    due_days: u32,
}

fn default_target_kpi() -> f64 {
    75.0
}
fn default_true() -> bool {
    true
}
fn default_min_tickets() -> usize {
    3
}
fn default_due_days() -> u32 {
    14
}

pub fn handle_employee_pip_post(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: PipCreateBody = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    let input = PipPlanCreateInput {
        owner: body.owner,
        reason: body.reason,
        target_min_kpi: body.target_min_kpi,
        require_zero_redlines: body.require_zero_redlines,
        min_closed_tickets: body.min_closed_tickets,
        min_followup_improved: body.min_followup_improved,
        due_days: body.due_days,
    };
    match create_pip_plan(storage, emp_id, &input) {
        Ok(plan) => WebResponse::success(json!(plan)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

#[derive(Debug, Default, Deserialize)]
struct PipCloseBody {
    pip_id: String,
    outcome: String,
    #[serde(default)]
    note: String,
}

pub fn handle_employee_pip_close(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: PipCloseBody = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    match close_pip_plan(storage, emp_id, &body.pip_id, &body.outcome, &body.note) {
        Ok(plan) => WebResponse::success(json!(plan)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
