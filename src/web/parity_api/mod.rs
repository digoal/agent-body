use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

pub(super) fn query_str(req: &HttpRequest, key: &str, default_val: &str) -> String {
    req.query_params
        .get(key)
        .cloned()
        .unwrap_or_else(|| default_val.to_string())
}

pub(super) fn parse_optional_json_or<T: serde::de::DeserializeOwned>(
    req: &HttpRequest,
    default_fn: impl FnOnce() -> T,
) -> Result<T, HttpResponse> {
    if req.body.is_empty() {
        return Ok(default_fn());
    }
    req.json()
        .map_err(|e| WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)))
}

pub(super) fn check_auth(req: &HttpRequest, auth_token: &Option<String>) -> Option<HttpResponse> {
    if let Some(expected_token) = auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let auth_header = req.headers.get("authorization").map(String::as_str).unwrap_or("");
        let Some(token) = crate::web::server::extract_bearer_token(auth_header) else {
            return Some(WebResponse::error(
                StatusCode::UNAUTHORIZED,
                "Unauthorized: invalid auth token",
            ));
        };
        if !crate::mesh::auth::constant_time_eq(token, expected_token) {
            return Some(WebResponse::error(
                StatusCode::UNAUTHORIZED,
                "Unauthorized: invalid auth token",
            ));
        }
    }
    None
}

pub mod anti_entropy_endpoints;
pub mod artifact_endpoints;
pub mod consciousness_endpoints;
pub mod core_endpoints;
pub mod employee_endpoints;
pub mod employee_lease_endpoints;
pub mod employee_persona_endpoints;
pub mod employee_review_endpoints;
pub mod employee_shadow_endpoints;
pub mod enterprise_endpoints;
pub mod evolution_collect_endpoints;
pub mod fact_manual_endpoints;
pub mod gov_body_endpoints;
pub mod gov_body_perf_evolution_endpoints;
pub mod guardrails_endpoints;
pub mod issue_flywheel_endpoints;
pub mod memory_endpoints;
pub mod memory_governance_endpoints;
pub mod memory_override_endpoints;
pub mod ops_endpoints;
pub mod role_authoring_endpoints;
pub mod role_endpoints;
pub mod role_workbench_endpoints;
pub mod scan_policy_endpoints;
pub mod session_resource_endpoints;
pub mod skill_vault_endpoints;

pub use anti_entropy_endpoints::*;
pub use artifact_endpoints::*;
pub use consciousness_endpoints::*;
pub use core_endpoints::*;
pub use employee_endpoints::*;
pub use enterprise_endpoints::*;
pub use evolution_collect_endpoints::*;
pub use fact_manual_endpoints::*;
pub use gov_body_endpoints::*;
pub use gov_body_perf_evolution_endpoints::*;
pub use guardrails_endpoints::*;
pub use issue_flywheel_endpoints::*;
pub use memory_endpoints::*;
pub use memory_governance_endpoints::*;
pub use memory_override_endpoints::*;
pub use ops_endpoints::*;
pub use role_authoring_endpoints::*;
pub use role_endpoints::*;
pub use role_workbench_endpoints::*;
pub use scan_policy_endpoints::*;
pub use session_resource_endpoints::*;
pub use skill_vault_endpoints::*;

/// 统一分发带前缀的 parity API 路由组（使 `web/server.rs` 严守 `< 1000L`）。
pub fn try_route_prefixed(
    req: &HttpRequest,
    storage: &crate::storage::Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let path = req.path.as_str();
    if req.method == crate::web::http::Method::Get && path == "/api/v1/memories/conflicts" {
        return Some(handle_memories_conflicts(req, storage));
    }
    if req.method == crate::web::http::Method::Post && path == "/api/v1/memories/override" {
        return Some(handle_memories_override(req, storage));
    }
    if let Some(resp) = try_route_memory_governance(req, storage, auth_token) {
        return Some(resp);
    }
    if req.method == crate::web::http::Method::Post && path.starts_with("/api/v1/memories/") {
        return try_route_memory_action(req, storage.provider().clone());
    }
    if path.starts_with("/api/v1/skills/") {
        return try_route_skill_vault(req, auth_token);
    }
    if path.starts_with("/api/v1/ecosystem/") {
        return try_route_ecosystem_artifacts(req, storage.provider().clone(), auth_token);
    }
    if path.starts_with("/api/v1/sessions/") {
        return try_route_session_resources(req, auth_token);
    }
    if path == "/api/v1/body/evolution/collect" || path == "/api/v1/body/evolution/export" {
        return try_route_evolution_collect(req, storage, auth_token);
    }
    if path == "/api/v1/body/roles" || path.starts_with("/api/v1/body/roles/") {
        return try_route_body_roles(req, storage, auth_token);
    }
    if path == "/api/v1/body/fde-plugins" || path.starts_with("/api/v1/body/fde-plugins/") {
        return try_route_fde_plugins(req, storage, auth_token);
    }
    if path.starts_with("/api/v1/body/issues/") {
        return try_route_body_issues(req, storage, auth_token);
    }
    if path.starts_with("/api/v1/body/awaken/") {
        return try_route_body_awaken(req, storage, auth_token);
    }
    if path == "/api/v1/body/employees" || path.starts_with("/api/v1/body/employees/") {
        return try_route_body_employees(req, storage, auth_token);
    }
    if path.starts_with("/api/v1/feedback/anti-entropy") {
        return try_route_anti_entropy(req, storage, auth_token);
    }
    if (path == "/api/v1/assets/segments"
        && matches!(
            req.method,
            crate::web::http::Method::Post | crate::web::http::Method::Delete
        ))
        || path.starts_with("/api/v1/facts/nodes")
        || path.starts_with("/api/v1/facts/edges")
        || path.starts_with("/api/v1/facts/manual/")
    {
        return try_route_fact_manual(req, storage, auth_token);
    }
    None
}
