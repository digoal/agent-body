//! RFC 33 M1 — 数字员工影子实习期（Shadow Mode）Web REST 端点。
//!
//! - `GET  /api/v1/body/employees/:id/shadow?min_samples=&min_agreement=&min_process_compliance=`
//! - `POST /api/v1/body/employees/:id/shadow`
//! - `POST /api/v1/body/employees/:id/shadow/graduate`

use serde::Deserialize;
use serde_json::json;

use crate::body::employee_shadow::{
    graduate_employee_from_shadow, record_shadow_reconciliation, summarize_shadow_probation,
    ShadowProposalInput, ShadowReadinessPolicy,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};
use crate::web::parity_api::check_auth;

#[derive(Debug, Default, Deserialize)]
struct ShadowGraduateBody {
    #[serde(default)]
    actor: Option<String>,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    min_reconciled_samples: Option<usize>,
    #[serde(default)]
    min_agreement_rate: Option<f64>,
    #[serde(default)]
    min_process_compliance_rate: Option<f64>,
    #[serde(default)]
    max_policy_breaches: Option<usize>,
}

fn policy_from_query(req: &HttpRequest) -> ShadowReadinessPolicy {
    let mut p = ShadowReadinessPolicy::default();
    if let Some(v) = req.query_params.get("min_samples").and_then(|s| s.parse().ok()) {
        p.min_reconciled_samples = v;
    }
    if let Some(v) = req.query_params.get("min_agreement").and_then(|s| s.parse().ok()) {
        p.min_agreement_rate = v;
    }
    if let Some(v) = req
        .query_params
        .get("min_process_compliance")
        .and_then(|s| s.parse().ok())
    {
        p.min_process_compliance_rate = v;
    }
    p
}

pub fn handle_shadow_get(
    req: &HttpRequest,
    storage: &Storage,
    emp_id: &str,
) -> HttpResponse {
    let policy = policy_from_query(req);
    match summarize_shadow_probation(storage, emp_id, &policy) {
        Ok(summary) => WebResponse::success(json!(summary)),
        Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

pub fn handle_shadow_record(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: ShadowProposalInput = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    match record_shadow_reconciliation(storage, emp_id, body) {
        Ok(rec) => WebResponse::success(json!(rec)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_shadow_graduate(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: ShadowGraduateBody = if req.body.is_empty() {
        ShadowGraduateBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => {
                return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
            }
        }
    };
    let mut policy = ShadowReadinessPolicy::default();
    if let Some(v) = body.min_reconciled_samples {
        policy.min_reconciled_samples = v;
    }
    if let Some(v) = body.min_agreement_rate {
        policy.min_agreement_rate = v;
    }
    if let Some(v) = body.min_process_compliance_rate {
        policy.min_process_compliance_rate = v;
    }
    if let Some(v) = body.max_policy_breaches {
        policy.max_policy_breaches = v;
    }
    match graduate_employee_from_shadow(
        storage,
        emp_id,
        &policy,
        body.actor.as_deref(),
        body.ticket.as_deref(),
    ) {
        Ok(res) => WebResponse::success(json!(res)),
        Err(e) => WebResponse::error(StatusCode::CONFLICT, &e.to_string()),
    }
}
