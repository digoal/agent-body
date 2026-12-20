//! Web REST endpoints for Multi-Agent Artifact Registry & 4-Dimension Collision Governance (1:1:1 parity).

use std::sync::Arc;

use serde::Deserialize;

use super::{check_auth, query_str};
use crate::ecosystem::governance::{
    check_before_create, detect_collisions_in_storage, normalize_artifact_kind,
    promote_canonical, sync_all_artifacts, CreateCheckRequest,
};
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

#[derive(Debug, Deserialize)]
struct CheckCreateBody {
    #[serde(alias = "kind")]
    artifact_kind: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    content_sha256: Option<String>,
    #[serde(default)]
    listen_port: Option<i32>,
    #[serde(default)]
    location: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PromoteCanonicalBody {
    #[serde(alias = "id")]
    artifact_id: String,
}

/// 分发 `/api/v1/ecosystem/*` 四个多 Agent 资产治理端点（控制 `web/server.rs` 体量 < 1000L）。
pub fn try_route_ecosystem_artifacts(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    match (&req.method, req.path.as_str()) {
        (Method::Get, "/api/v1/ecosystem/artifacts") => {
            let do_sync = matches!(
                query_str(req, "sync", "false").trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            );
            if do_sync {
                if let Some(resp) = check_auth(req, auth_token) {
                    return Some(resp);
                }
            }
            let mut resp = handle_artifacts_list(req, storage);
            if do_sync {
                resp.headers.insert("Deprecation".to_string(), "true".to_string());
                resp.headers.insert(
                    "Warning".to_string(),
                    "299 - \"GET /api/v1/ecosystem/artifacts?sync=true is deprecated; use POST /api/v1/ecosystem/artifacts/sync\"".to_string(),
                );
                resp.headers.insert(
                    "Link".to_string(),
                    "</api/v1/ecosystem/artifacts/sync>; rel=\"successor-version\"".to_string(),
                );
            }
            Some(resp)
        }
        (Method::Post, "/api/v1/ecosystem/artifacts/sync") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_artifacts_sync(req, storage))
        }
        (Method::Get, "/api/v1/ecosystem/collisions") => {
            Some(handle_artifacts_collisions(req, storage))
        }
        (Method::Post, "/api/v1/ecosystem/check-create") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_artifact_check_create(req, storage))
        }
        (Method::Post, "/api/v1/ecosystem/promote") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_artifact_promote(req, storage))
        }
        _ => None,
    }
}

pub fn handle_artifacts_list(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    let do_sync = matches!(
        query_str(req, "sync", "false").trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    );
    let sync_report = if do_sync {
        match sync_all_artifacts(&st) {
            Ok(rep) => Some(rep),
            Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }
    } else {
        None
    };
    let kind_raw = query_str(req, "kind", "");
    let kind_norm = if kind_raw.trim().is_empty() {
        None
    } else {
        match normalize_artifact_kind(&kind_raw) {
            Ok(k) => Some(k),
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        }
    };
    let status_raw = query_str(req, "status", "");
    let status_opt = if status_raw.trim().is_empty() {
        None
    } else {
        Some(status_raw.trim().to_string())
    };
    let limit = query_str(req, "limit", "200")
        .parse::<usize>()
        .unwrap_or(200)
        .clamp(1, 5000);
    match st.list_agent_artifacts(kind_norm.as_deref(), status_opt.as_deref(), limit) {
        Ok(items) => WebResponse::success(serde_json::json!({
            "count": items.len(),
            "sync_report": sync_report,
            "artifacts": items,
        })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_artifacts_sync(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body_json: Option<serde_json::Value> = if req.body.is_empty() {
        None
    } else {
        serde_json::from_slice(&req.body).ok()
    };
    let kind_raw = body_json
        .as_ref()
        .and_then(|v| v.get("kind"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| query_str(req, "kind", ""));
    let kind_norm = if kind_raw.trim().is_empty() {
        None
    } else {
        match normalize_artifact_kind(&kind_raw) {
            Ok(k) => Some(k),
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        }
    };
    let status_raw = body_json
        .as_ref()
        .and_then(|v| v.get("status"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| query_str(req, "status", ""));
    let status_opt = if status_raw.trim().is_empty() {
        None
    } else {
        Some(status_raw.trim().to_string())
    };
    let limit = body_json
        .as_ref()
        .and_then(|v| v.get("limit"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or_else(|| query_str(req, "limit", "200").parse::<usize>().unwrap_or(200))
        .clamp(1, 5000);

    let st = Storage::new(storage);
    let sync_report = match sync_all_artifacts(&st) {
        Ok(rep) => rep,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    match st.list_agent_artifacts(kind_norm.as_deref(), status_opt.as_deref(), limit) {
        Ok(items) => WebResponse::success(serde_json::json!({
            "count": items.len(),
            "sync_report": sync_report,
            "artifacts": items,
        })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_artifacts_collisions(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let st = Storage::new(storage);
    let kind_raw = query_str(req, "kind", "");
    let kind_opt = if kind_raw.trim().is_empty() {
        None
    } else {
        Some(kind_raw.as_str())
    };
    let include_superseded = matches!(
        query_str(req, "include_superseded", "false")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "true" | "1" | "yes"
    );
    match detect_collisions_in_storage(&st, kind_opt, include_superseded) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_artifact_check_create(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: CheckCreateBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let st = Storage::new(storage);
    let check_req = CreateCheckRequest {
        artifact_kind: body.artifact_kind,
        name: body.name,
        description: body.description,
        content_sha256: body.content_sha256,
        listen_port: body.listen_port,
        location: body.location,
    };
    match check_before_create(&st, &check_req) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_artifact_promote(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: PromoteCanonicalBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let st = Storage::new(storage);
    match promote_canonical(&st, &body.artifact_id) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
