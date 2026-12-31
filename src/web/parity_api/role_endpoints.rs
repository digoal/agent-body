//! RFC 31 M2: FDE 岗位交付台（Onboarding Studio）Web REST 端点。
//!
//! - `GET  /api/v1/body/roles`
//! - `POST /api/v1/body/roles/:id/switch`
//! - `POST /api/v1/body/roles/:id/recall-xray`
//! - `GET  /api/v1/body/roles/:id/graph`
//! - `POST /api/v1/body/roles/:id/graph`
//! - `GET  /api/v1/body/roles/:id/acceptance-report?format=json|markdown|html`
//! - `GET  /api/v1/body/roles/:id/gaps?since=<rfc3339>&limit=10`

use serde::Deserialize;
use serde_json::{json, Value};

use crate::ecosystem::role_pack_m3::aggregate_role_gaps;
use crate::ecosystem::role_pack_ops::recall_for_role;
use crate::ecosystem::role_pack_studio::{
    curate_role_graph, get_role_graph_projection, list_roles_projection,
    render_role_acceptance_report, switch_active_role, AcceptanceReportFormat, RoleGraphMutation,
    RoleSwitchOptions,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

use super::{check_auth, query_str};

fn decode_role_segment(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('/') {
        return None;
    }
    let decoded = urlencoding::decode(trimmed)
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| trimmed.to_string());
    let clean = decoded.trim();
    if clean.is_empty() || clean.contains('/') || clean.contains("..") {
        return None;
    }
    Some(clean.to_string())
}

#[derive(Debug, Default, Deserialize)]
struct RecallXrayBody {
    query: String,
    #[serde(default = "default_xray_limit")]
    limit: usize,
    #[serde(default)]
    include_superseded: bool,
}

fn default_xray_limit() -> usize {
    5
}

pub fn try_route_body_roles(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let path = req.path.as_str();
    if path == "/api/v1/body/roles" && req.method == Method::Get {
        return Some(match list_roles_projection(storage) {
            Ok(proj) => WebResponse::success(json!(proj)),
            Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        });
    }
    if path == "/api/v1/body/roles" && req.method == Method::Post {
        return Some(super::role_authoring_endpoints::handle_role_create(
            req,
            storage,
            auth_token,
        ));
    }

    let rest = path.strip_prefix("/api/v1/body/roles/")?;
    let mut parts = rest.split('/');
    let raw_id = parts.next()?;
    let action = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let Some(role_id) = decode_role_segment(raw_id) else {
        return Some(WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Invalid role_id path segment",
        ));
    };

    match (req.method.clone(), action) {
        (Method::Get, "assets") => Some(super::role_authoring_endpoints::handle_role_assets_get(
            req,
            storage,
            &role_id,
        )),
        (Method::Post, "assets") => Some(super::role_authoring_endpoints::handle_role_asset_upsert(
            req,
            storage,
            auth_token,
            &role_id,
        )),
        (Method::Post, "ingest") => Some(super::role_authoring_endpoints::handle_role_ingest(
            req,
            storage,
            auth_token,
            &role_id,
        )),
        (Method::Post, "exam") => Some(super::role_authoring_endpoints::handle_role_exam(
            req,
            storage,
            auth_token,
            &role_id,
        )),
        (Method::Post, "promote") => Some(super::role_authoring_endpoints::handle_role_promote(
            req,
            storage,
            auth_token,
            &role_id,
        )),
        (Method::Post, "switch") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let opts: RoleSwitchOptions = if req.body.is_empty() {
                RoleSwitchOptions::default()
            } else {
                match req.json() {
                    Ok(v) => v,
                    Err(e) => {
                        return Some(WebResponse::error(
                            StatusCode::BAD_REQUEST,
                            &format!("Invalid JSON: {e}"),
                        ));
                    }
                }
            };
            Some(match switch_active_role(storage, &role_id, &opts) {
                Ok(report) => WebResponse::success(json!(report)),
                Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
            })
        }
        (Method::Post, "recall-xray") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: RecallXrayBody = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            if body.query.trim().is_empty() {
                return Some(WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    "query 不能为空",
                ));
            }
            Some(
                match recall_for_role(
                    storage,
                    &role_id,
                    body.query.trim(),
                    body.limit.clamp(1, 30),
                    body.include_superseded,
                ) {
                    Ok(report) => WebResponse::success(json!(report)),
                    Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
                },
            )
        }
        (Method::Get, "graph") => Some(match get_role_graph_projection(storage, &role_id) {
            Ok(proj) => WebResponse::success(json!(proj)),
            Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        }),
        (Method::Post, "graph") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let mutation: RoleGraphMutation = match req.json() {
                Ok(v) => v,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ));
                }
            };
            Some(match curate_role_graph(storage, &role_id, &mutation) {
                Ok(report) => WebResponse::success(json!(report)),
                Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
            })
        }
        (Method::Get, "acceptance-report") => {
            let fmt_raw = query_str(req, "format", "json");
            let fmt = match AcceptanceReportFormat::parse(&fmt_raw) {
                Ok(f) => f,
                Err(e) => return Some(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string())),
            };
            let rendered = match render_role_acceptance_report(storage, &role_id, fmt) {
                Ok(s) => s,
                Err(e) => return Some(WebResponse::error(StatusCode::NOT_FOUND, &e.to_string())),
            };
            Some(match fmt {
                AcceptanceReportFormat::Html => HttpResponse::html(&rendered),
                AcceptanceReportFormat::Markdown => WebResponse::success(json!({
                    "role_id": role_id,
                    "format": "markdown",
                    "content": rendered,
                })),
                AcceptanceReportFormat::Json => match serde_json::from_str::<Value>(&rendered) {
                    Ok(v) => WebResponse::success(v),
                    Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
                },
            })
        }
        (Method::Get, "gaps") => {
            let since = query_str(req, "since", "");
            let limit_raw = query_str(req, "limit", "10");
            let limit = limit_raw.parse::<usize>().unwrap_or(10).clamp(1, 100);
            let since_opt = if since.trim().is_empty() {
                None
            } else {
                Some(since.trim())
            };
            Some(match aggregate_role_gaps(storage, &role_id, since_opt, limit) {
                Ok(report) => WebResponse::success(json!(report)),
                Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
            })
        }
        (Method::Post, "revoke-blueprint") => Some(
            super::employee_lease_endpoints::handle_role_revoke_blueprint(
                req, storage, auth_token, &role_id,
            ),
        ),
        (Method::Get, "doctor") => Some(super::role_workbench_endpoints::handle_role_doctor(
            req, storage, &role_id,
        )),
        (Method::Post, "diff") => Some(super::role_workbench_endpoints::handle_role_diff(
            req, storage, auth_token, &role_id,
        )),
        (Method::Post, "gap-promote") => Some(
            super::role_workbench_endpoints::handle_role_gap_promote(
                req, storage, auth_token, &role_id,
            ),
        ),
        (Method::Post, "export") => Some(super::role_workbench_endpoints::handle_role_export(
            req, storage, auth_token, &role_id,
        )),
        (Method::Post, "clone") => Some(super::role_workbench_endpoints::handle_role_clone(
            req, storage, auth_token, &role_id,
        )),
        (Method::Post, "exam-cases") => Some(
            super::role_workbench_endpoints::handle_role_exam_case_upsert(
                req, storage, auth_token, &role_id,
            ),
        ),
        _ => None,
    }
}
