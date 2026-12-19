//! Web REST endpoints for anti-entropy audit & deterministic repair (1:1:1 parity).

use std::sync::Arc;

use serde::Deserialize;

use super::{check_auth, parse_optional_json_or};
use crate::feedback::anti_entropy::AntiEntropyEngine;
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

#[derive(Debug, Deserialize)]
struct RepairRequest {
    #[serde(default = "default_true")]
    dry_run: bool,
}

impl Default for RepairRequest {
    fn default() -> Self {
        Self { dry_run: true }
    }
}

fn default_true() -> bool {
    true
}

/// 分发 `/api/v1/feedback/anti-entropy` 与 `/api/v1/feedback/anti-entropy/repair`
pub fn try_route_anti_entropy(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    match (&req.method, req.path.as_str()) {
        (Method::Get, "/api/v1/feedback/anti-entropy") => {
            Some(handle_anti_entropy_report(storage))
        }
        (Method::Post, "/api/v1/feedback/anti-entropy/repair") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_anti_entropy_repair(req, storage))
        }
        _ => None,
    }
}

pub fn handle_anti_entropy_report(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    match AntiEntropyEngine::audit(&st) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_anti_entropy_repair(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: RepairRequest = match parse_optional_json_or(req, RepairRequest::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let st = Storage::new(storage);
    match AntiEntropyEngine::repair(&st, body.dry_run) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}
