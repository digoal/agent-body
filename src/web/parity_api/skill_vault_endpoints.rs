//! Web REST endpoints for Skill Cold-Vault & Context-Leak Audit (1:1:1 parity).

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::check_auth;
use crate::ecosystem::skill_vault::{
    audit_context_leak, default_native_skill_dirs, default_vault_root, default_wake_dir,
    park_skill, restore_skill, unstage_skill, wake_skill, WakeMode, DEFAULT_STAGE_TTL_SECS,
};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

#[derive(Debug, Deserialize)]
struct SkillParkBody {
    skill_name: Option<String>,
    skill: Option<String>,
    path: Option<String>,
    vault_root: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SkillRestoreBody {
    skill_name: Option<String>,
    skill: Option<String>,
    vault_root: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SkillWakeBody {
    skill_name: Option<String>,
    skill: Option<String>,
    mode: Option<String>,
    conv_id: Option<String>,
    session_id: Option<String>,
    target_dir: Option<String>,
    ttl_secs: Option<u64>,
    vault_root: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SkillUnstageBody {
    skill_name: Option<String>,
    skill: Option<String>,
    vault_root: Option<String>,
}

fn has_parent_dir(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn resolve_canonical_or_ancestor(path: &Path) -> Option<PathBuf> {
    if has_parent_dir(path) {
        return None;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut cur = abs.as_path();
    let mut tail = Vec::new();
    while !cur.exists() {
        tail.push(cur.file_name()?.to_os_string());
        cur = cur.parent()?;
    }
    let mut base = std::fs::canonicalize(cur).ok()?;
    for seg in tail.into_iter().rev() {
        base.push(seg);
    }
    Some(base)
}

fn resolve_safe_vault_root(raw: Option<&str>) -> Result<PathBuf, &'static str> {
    let default_root = default_vault_root();
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default_root);
    };
    let candidate = Path::new(trimmed);
    if has_parent_dir(candidate) {
        return Err("vault_root must not contain '..'");
    }
    let base = resolve_canonical_or_ancestor(&default_root).unwrap_or(default_root);
    let resolved = resolve_canonical_or_ancestor(candidate)
        .ok_or("vault_root could not be resolved safely")?;
    if !resolved.starts_with(&base) {
        return Err("vault_root must stay within the default skill vault root");
    }
    Ok(resolved)
}

fn resolve_safe_target_dir(raw: Option<&str>) -> Result<Option<PathBuf>, &'static str> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let candidate = Path::new(trimmed);
    if has_parent_dir(candidate) {
        return Err("target_dir must not contain '..'");
    }
    let resolved = resolve_canonical_or_ancestor(candidate)
        .ok_or("target_dir could not be resolved safely")?;
    let mut allowed_roots = vec![default_wake_dir()];
    allowed_roots.extend(default_native_skill_dirs());
    let allowed = allowed_roots.iter().any(|root| {
        let base = resolve_canonical_or_ancestor(root).unwrap_or_else(|| root.clone());
        resolved.starts_with(&base)
    });
    if !allowed {
        return Err("target_dir must stay within the default wake or native skill directories");
    }
    Ok(Some(resolved))
}

/// 分发 `/api/v1/skills/*` 五个冷库与泄漏审计端点（供 `web/server.rs` 复用，控制主文件体量）。
pub fn try_route_skill_vault(
    req: &HttpRequest,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    match (&req.method, req.path.as_str()) {
        (Method::Get, "/api/v1/skills/audit") => Some(handle_skill_audit(req)),
        (Method::Post, "/api/v1/skills/vault/park") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_skill_vault_park(req))
        }
        (Method::Post, "/api/v1/skills/vault/restore") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_skill_vault_restore(req))
        }
        (Method::Post, "/api/v1/skills/wake") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_skill_wake(req))
        }
        (Method::Post, "/api/v1/skills/unstage") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            Some(handle_skill_unstage(req))
        }
        _ => None,
    }
}

pub fn handle_skill_audit(req: &HttpRequest) -> HttpResponse {
    let vault_root = match resolve_safe_vault_root(req.query_params.get("vault_root").map(String::as_str)) {
        Ok(p) => p,
        Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, msg),
    };
    let native_dirs = default_native_skill_dirs();
    match audit_context_leak(&native_dirs, &vault_root) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_skill_vault_park(req: &HttpRequest) -> HttpResponse {
    let body: SkillParkBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let Some(target) = body
        .skill_name
        .as_deref()
        .or(body.skill.as_deref())
        .or(body.path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return WebResponse::error(StatusCode::BAD_REQUEST, "skill_name or path is required");
    };
    let vault_root = match resolve_safe_vault_root(body.vault_root.as_deref()) {
        Ok(p) => p,
        Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, msg),
    };
    let native_dirs = default_native_skill_dirs();
    match park_skill(target, &native_dirs, &vault_root) {
        Ok(entry) => WebResponse::success(entry),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_skill_vault_restore(req: &HttpRequest) -> HttpResponse {
    let body: SkillRestoreBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let Some(skill) = body
        .skill_name
        .as_deref()
        .or(body.skill.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return WebResponse::error(StatusCode::BAD_REQUEST, "skill_name is required");
    };
    let vault_root = match resolve_safe_vault_root(body.vault_root.as_deref()) {
        Ok(p) => p,
        Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, msg),
    };
    match restore_skill(skill, &vault_root) {
        Ok(entry) => WebResponse::success(entry),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_skill_wake(req: &HttpRequest) -> HttpResponse {
    let body: SkillWakeBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let Some(skill) = body
        .skill_name
        .as_deref()
        .or(body.skill.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return WebResponse::error(StatusCode::BAD_REQUEST, "skill_name is required");
    };
    let mode = match WakeMode::parse_str(body.mode.as_deref().unwrap_or("inject")) {
        Ok(m) => m,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let vault_root = match resolve_safe_vault_root(body.vault_root.as_deref()) {
        Ok(p) => p,
        Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, msg),
    };
    let wake_dir = default_wake_dir();
    let target_dir = match resolve_safe_target_dir(body.target_dir.as_deref()) {
        Ok(p) => p,
        Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, msg),
    };
    let ttl_secs = body.ttl_secs.unwrap_or(DEFAULT_STAGE_TTL_SECS);
    match wake_skill(
        skill,
        mode,
        body.conv_id.as_deref(),
        body.session_id.as_deref(),
        target_dir.as_deref(),
        ttl_secs,
        &vault_root,
        &wake_dir,
    ) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_skill_unstage(req: &HttpRequest) -> HttpResponse {
    let body: SkillUnstageBody = match super::parse_optional_json_or(req, || SkillUnstageBody {
        skill_name: Some("all".to_string()),
        skill: None,
        vault_root: None,
    }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let skill = body
        .skill_name
        .as_deref()
        .or(body.skill.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("all");
    let vault_root = match resolve_safe_vault_root(body.vault_root.as_deref()) {
        Ok(p) => p,
        Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, msg),
    };
    match unstage_skill(skill, &vault_root) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aud033_skill_vault_endpoints_reject_outside_paths_and_parent_dir() {
        let audit_req = HttpRequest {
            method: Method::Get,
            path: "/api/v1/skills/audit".to_string(),
            raw_query: "vault_root=/tmp/escape".to_string(),
            query_params: [("vault_root".to_string(), "/tmp/escape".to_string())]
                .into_iter()
                .collect(),
            headers: Default::default(),
            body: Vec::new(),
        };
        assert_eq!(handle_skill_audit(&audit_req).status, StatusCode::BAD_REQUEST);

        assert!(resolve_safe_vault_root(Some("../escape")).is_err());
        assert!(resolve_safe_vault_root(Some("/tmp/escape")).is_err());
        assert!(resolve_safe_target_dir(Some("/tmp/escape")).is_err());
        assert!(resolve_safe_target_dir(Some("../escape")).is_err());

        let inside_vault = default_vault_root().join("sub");
        assert!(resolve_safe_vault_root(inside_vault.to_str()).is_ok());
        let inside_wake = default_wake_dir().join("sub");
        assert!(resolve_safe_target_dir(inside_wake.to_str()).is_ok());
    }
}
