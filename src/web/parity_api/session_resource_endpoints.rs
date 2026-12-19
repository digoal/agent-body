//! Web REST endpoints for session ephemeral resource ledger & graduated reclaim (1:1:1 parity).

use serde::Deserialize;

use super::check_auth;
use crate::session::ephemeral_ledger::{
    audit_session_residue, default_ledger_dir, load_session_resources, reclaim_session,
    register_resource, RegisterResourceInput, ResourceDisposition, ResourceKind,
};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

#[derive(Debug, Deserialize)]
struct RegisterResourceBody {
    #[serde(alias = "resource_kind")]
    kind: String,
    #[serde(default)]
    disposition: Option<String>,
    #[serde(default, alias = "resource_id")]
    id: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    container_id: Option<String>,
    #[serde(default)]
    purpose: String,
}

#[derive(Debug, Deserialize, Default)]
struct ReclaimBody {
    #[serde(default)]
    apply: bool,
    #[serde(default)]
    dry_run: Option<bool>,
    #[serde(default)]
    note_dir: Option<String>,
}

/// 分发 `/api/v1/sessions/:id/resources` 与 `/api/v1/sessions/:id/reclaim`（控制 `web/server.rs` < 1000L）。
pub fn try_route_session_resources(
    req: &HttpRequest,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let rest = req.path.strip_prefix("/api/v1/sessions/")?;
    let (session_id, action) = rest.split_once('/')?;
    if session_id.is_empty() {
        return None;
    }
    match (&req.method, action) {
        (Method::Get, "resources") => Some(handle_list_resources(session_id)),
        (Method::Post, "resources") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_register_resource(req, session_id))
        }
        (Method::Post, "reclaim") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_reclaim_session(req, session_id))
        }
        _ => None,
    }
}

fn handle_list_resources(session_id: &str) -> HttpResponse {
    let resources = match load_session_resources(&default_ledger_dir(), session_id) {
        Ok(list) => list,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let audit = match audit_session_residue(session_id) {
        Ok(a) => a,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    WebResponse::success(serde_json::json!({
        "session_id": audit.session_id,
        "count": resources.len(),
        "resources": resources,
        "audit": audit,
    }))
}

fn handle_register_resource(req: &HttpRequest, session_id: &str) -> HttpResponse {
    let body: RegisterResourceBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let kind = match ResourceKind::parse(&body.kind) {
        Ok(k) => k,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let disposition = match body.disposition.as_deref().map(ResourceDisposition::parse).transpose() {
        Ok(d) => d,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    match register_resource(RegisterResourceInput {
        session_id: session_id.to_string(),
        kind,
        disposition,
        id: body.id,
        path: body.path,
        pid: body.pid,
        port: body.port,
        command: body.command,
        container_id: body.container_id,
        purpose: body.purpose,
    }) {
        Ok(entry) => WebResponse::success(entry),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_reclaim_session(req: &HttpRequest, session_id: &str) -> HttpResponse {
    let body: ReclaimBody = if req.body.is_empty() {
        ReclaimBody::default()
    } else {
        match req.json() {
            Ok(b) => b,
            Err(e) => {
                return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e))
            }
        }
    };
    if body.apply && body.dry_run == Some(true) {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Conflicting parameters: apply=true cannot be combined with dry_run=true",
        );
    }
    let dry_run = !body.apply && body.dry_run.unwrap_or(true);
    let note_dir = body.note_dir.as_deref().map(std::path::Path::new);
    match reclaim_session(session_id, dry_run, note_dir, None) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
