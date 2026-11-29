use super::query_str;
use serde::Deserialize;
use std::sync::Arc;
use crate::storage::{ScanPolicy, Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

/* ─── GET /api/v1/scan-policies ─────────────────────────────────────── */

pub fn handle_scan_policies_list(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    match st.get_scan_policies() {
        Ok(policies) => WebResponse::success(serde_json::json!({
            "count": policies.len(),
            "policies": policies,
        })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/* ─── POST /api/v1/scan-policies (upsert) ───────────────────────────── */

#[derive(Debug, Deserialize)]
pub struct ScanPolicyBody {
    pub id: Option<String>,
    pub path_pattern: String,
    pub tier: Option<String>,
    pub max_depth: Option<i32>,
    pub enable_fts: Option<bool>,
    pub enable_vec: Option<bool>,
    pub enable_graph: Option<bool>,
    pub notes: Option<String>,
}

pub fn handle_scan_policies_upsert(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: ScanPolicyBody = match serde_json::from_slice(if req.body.is_empty() { b"{}" } else { &req.body }) {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    if body.path_pattern.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "path_pattern is required");
    }
    let id = body.id.unwrap_or_else(|| {
        format!("policy-{}", chrono::Local::now().timestamp_millis())
    });
    let policy = ScanPolicy {
        id: id.clone(),
        path_pattern: body.path_pattern,
        tier: body.tier.unwrap_or_else(|| "shallow".to_string()),
        max_depth: body.max_depth.unwrap_or(2),
        enable_fts: body.enable_fts.unwrap_or(false),
        enable_vec: body.enable_vec.unwrap_or(false),
        enable_graph: body.enable_graph.unwrap_or(false),
        notes: body.notes,
    };
    let st = Storage::new(storage);
    match st.upsert_scan_policy(&policy) {
        Ok(()) => WebResponse::success(serde_json::json!({ "ok": true, "policy": policy })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/* ─── DELETE /api/v1/scan-policies?id=...&path_pattern=... ──────────── */

pub fn handle_scan_policies_delete(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let id = query_str(req, "id", "");
    let path_pattern = query_str(req, "path_pattern", "");
    if id.is_empty() && path_pattern.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "id or path_pattern required");
    }
    let st = Storage::new(storage);
    match st.delete_scan_policy(&id, &path_pattern) {
        Ok(()) => WebResponse::success(serde_json::json!({ "ok": true })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}
