//! RFC 33 M2 — 数字员工自治租约（Autonomy Lease）、蓝图批量熔断与递归委托 KPI 上卷 Web REST 端点。
//!
//! - `GET  /api/v1/body/employees/:id/leases`
//! - `POST /api/v1/body/employees/:id/leases`
//! - `POST /api/v1/body/employees/:id/leases/revoke`
//! - `GET  /api/v1/body/employees/:id/delegation-rollup?since=&until=&max_depth=`
//! - `POST /api/v1/body/roles/:id/revoke-blueprint`

use serde::Deserialize;
use serde_json::json;

use crate::body::employee_delegation_rollup::rollup_delegation_tree;
use crate::body::employee_lease::{
    evaluate_effective_autonomy, grant_autonomy_lease, revoke_autonomy_lease,
    revoke_role_blueprint_instances, BlueprintRevokeInput, GrantLeaseInput,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};
use crate::web::parity_api::check_auth;

#[derive(Debug, Default, Deserialize)]
struct RevokeLeaseBody {
    #[serde(default)]
    lease_id: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    actor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RevokeBlueprintBody {
    #[serde(default)]
    pack_sha256: Option<String>,
    #[serde(default)]
    tenant_filter: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    actor: Option<String>,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    demote_to_pip: bool,
}

pub fn handle_leases_get(storage: &Storage, emp_id: &str) -> HttpResponse {
    match evaluate_effective_autonomy(storage, emp_id) {
        Ok(decision) => WebResponse::success(json!(decision)),
        Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

pub fn handle_lease_grant(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: GrantLeaseInput = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    match grant_autonomy_lease(storage, emp_id, body) {
        Ok(view) => WebResponse::success(json!(view)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_lease_revoke(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: RevokeLeaseBody = if req.body.is_empty() {
        RevokeLeaseBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => {
                return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
            }
        }
    };
    match revoke_autonomy_lease(
        storage,
        emp_id,
        body.lease_id.as_deref(),
        body.reason.as_deref(),
        body.actor.as_deref(),
    ) {
        Ok(view) => WebResponse::success(json!(view)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_delegation_rollup(
    req: &HttpRequest,
    storage: &Storage,
    emp_id: &str,
) -> HttpResponse {
    let since = req
        .query_params
        .get("since")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let until = req
        .query_params
        .get("until")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let max_depth = req
        .query_params
        .get("max_depth")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(8);
    match rollup_delegation_tree(storage, emp_id, since, until, max_depth) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

pub fn handle_role_revoke_blueprint(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: RevokeBlueprintBody = if req.body.is_empty() {
        RevokeBlueprintBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => {
                return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
            }
        }
    };
    let input = BlueprintRevokeInput {
        role_id: role_id.to_string(),
        pack_sha256: body.pack_sha256,
        tenant_filter: body.tenant_filter,
        reason: body.reason,
        actor: body.actor,
        ticket: body.ticket,
        dry_run: body.dry_run,
        demote_to_pip: body.demote_to_pip,
    };
    match revoke_role_blueprint_instances(storage, input) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_employee_card_get(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let cfg = crate::config::Config::load_or_default(None).unwrap_or_default();
    match crate::body::employee_shift::build_employee_agent_card(&cfg, storage, emp_id) {
        Ok(card) => WebResponse::success(json!(card)),
        Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

pub fn handle_employee_shift_dispatch(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: crate::body::employee_shift::ShiftDispatchRequest = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    let cfg = crate::config::Config::load_or_default(None).unwrap_or_default();
    match crate::body::employee_shift::dispatch_employee_shift(&cfg, storage, emp_id, &body) {
        Ok(res) => WebResponse::success(json!(res)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_employee_shift_complete(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: crate::body::employee_shift::ShiftCompleteRequest = match req.json() {
        Ok(v) => v,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"));
        }
    };
    let cfg = crate::config::Config::load_or_default(None).unwrap_or_default();
    match crate::body::employee_shift::complete_employee_shift(&cfg, storage, emp_id, &body) {
        Ok(res) => WebResponse::success(json!(res)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
