//! Web Parity API — 记忆品质治理与摘要明细下钻端点。
//!
//! - `GET  /api/v1/memories/detail?id=&q=&limit=50&revisions=false`
//! - `GET  /api/v1/memories/quality?tier=&q=&limit=50`
//! - `POST /api/v1/memories/boost`
//! - `POST /api/v1/memories/downweight`
//! - `POST /api/v1/memories/govern`
//!
//! 1:1:1 同源映射 MCP `body_state(memory_detail|memory_quality|memory_boost|memory_downweight|memory_govern)`
//! 与 CLI `agent-body memory detail|quality|boost|downweight|govern`。

use serde::Deserialize;

use crate::memory::{
    boost_memory, downweight_memory, evaluate_memory_quality, govern_memories, inspect_memory_detail,
    MemoryBoostRequest, MemoryDownweightRequest, MemoryGovernOptions,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

fn is_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn gov_err_status(msg: &str) -> StatusCode {
    if msg.contains("未找到记忆") {
        StatusCode::NOT_FOUND
    } else if msg.contains("不能为空")
        || msg.contains("PROMPT_INJECTION_BLOCKED")
        || msg.contains("请先执行")
        || msg.contains("无法软降权")
        || msg.contains("trust_level")
    {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

#[derive(Debug, Default, Deserialize)]
struct BoostBody {
    #[serde(default, alias = "id")]
    memory_id: String,
    #[serde(default)]
    delta: Option<f32>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    pin: Option<bool>,
    #[serde(default)]
    trust_level: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct DownweightBody {
    #[serde(default, alias = "id")]
    memory_id: String,
    #[serde(default)]
    factor: Option<f32>,
    #[serde(default)]
    delta: Option<f32>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct GovernBody {
    #[serde(default)]
    apply: bool,
    #[serde(default)]
    evict_threshold: Option<f32>,
    #[serde(default)]
    decay_days: Option<f32>,
    #[serde(default)]
    max_evict: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

pub fn try_route_memory_governance(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    match (&req.method, req.path.as_str()) {
        (Method::Get, "/api/v1/memories/detail") => Some(handle_memory_detail(req, storage)),
        (Method::Get, "/api/v1/memories/quality") => Some(handle_memory_quality(req, storage)),
        (Method::Post, "/api/v1/memories/boost") => {
            if let Some(unauth) = super::check_auth(req, auth_token) {
                return Some(unauth);
            }
            Some(handle_memory_boost(req, storage))
        }
        (Method::Post, "/api/v1/memories/downweight") => {
            if let Some(unauth) = super::check_auth(req, auth_token) {
                return Some(unauth);
            }
            Some(handle_memory_downweight(req, storage))
        }
        (Method::Post, "/api/v1/memories/govern") => {
            if let Some(unauth) = super::check_auth(req, auth_token) {
                return Some(unauth);
            }
            Some(handle_memory_govern(req, storage))
        }
        _ => None,
    }
}

pub fn handle_memory_detail(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let id = req
        .query_params
        .get("id")
        .or_else(|| req.query_params.get("memory_id"))
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if id.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "missing query param: id");
    }
    let q = req
        .query_params
        .get("q")
        .or_else(|| req.query_params.get("query"))
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty());
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let revisions = req
        .query_params
        .get("revisions")
        .map(|s| is_truthy(s))
        .unwrap_or(false);

    match inspect_memory_detail(storage, id, q, limit, revisions) {
        Ok(rep) => WebResponse::success(&rep),
        Err(e) => {
            let msg = e.to_string();
            WebResponse::error(gov_err_status(&msg), &msg)
        }
    }
}

pub fn handle_memory_quality(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let tier = req
        .query_params
        .get("tier")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty());
    let q = req
        .query_params
        .get("q")
        .or_else(|| req.query_params.get("query"))
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty());
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 500);

    match evaluate_memory_quality(storage, tier, q, limit) {
        Ok(rep) => WebResponse::success(&rep),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_memory_boost(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let body: BoostBody = match req.json() {
        Ok(b) => b,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"))
        }
    };
    let res = boost_memory(
        storage,
        &MemoryBoostRequest {
            memory_id: body.memory_id,
            delta: body.delta,
            reason: body.reason,
            pin: body.pin,
            trust_level: body.trust_level,
            actor: Some("web:memory_boost".to_string()),
        },
    );
    match res {
        Ok(r) => WebResponse::success(&r),
        Err(e) => {
            let msg = e.to_string();
            WebResponse::error(gov_err_status(&msg), &msg)
        }
    }
}

pub fn handle_memory_downweight(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let body: DownweightBody = match req.json() {
        Ok(b) => b,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}"))
        }
    };
    let res = downweight_memory(
        storage,
        &MemoryDownweightRequest {
            memory_id: body.memory_id,
            factor: body.factor,
            delta: body.delta,
            reason: body.reason,
            actor: Some("web:memory_downweight".to_string()),
        },
    );
    match res {
        Ok(r) => WebResponse::success(&r),
        Err(e) => {
            let msg = e.to_string();
            WebResponse::error(gov_err_status(&msg), &msg)
        }
    }
}

pub fn handle_memory_govern(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let body: GovernBody = match super::parse_optional_json_or(req, GovernBody::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let res = govern_memories(
        storage,
        &MemoryGovernOptions {
            apply: body.apply,
            evict_threshold: body.evict_threshold.unwrap_or(0.35),
            decay_days: body.decay_days.unwrap_or(30.0),
            max_evict: body.max_evict.unwrap_or(20),
            limit: body.limit.unwrap_or(200),
            actor: Some("web:memory_govern".to_string()),
        },
    );
    match res {
        Ok(r) => WebResponse::success(&r),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}
