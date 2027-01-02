//! REST `/api/v1/body/awaken/*` 端点（RFC 42 意识觉醒与自动逆熵）。
//!
//! - `GET  /api/v1/body/awaken/status`  -> `consciousness_status_report`
//! - `GET  /api/v1/body/awaken/stream`  -> `list_consciousness_stream`
//! - `GET  /api/v1/body/awaken/drivers` -> `list_awaken_drivers`
//! - `POST /api/v1/body/awaken/pulse`   -> `pulse_consciousness` (Bearer auth)
//! - `POST /api/v1/body/awaken/run`     -> `run_awaken_driver` (Bearer auth)
//! - `POST /api/v1/body/awaken/settle`  -> `settle_awakening` (Bearer auth)

use serde::Deserialize;

use crate::body::awaken_driver::{
    list_awaken_drivers, resolve_awaken_drivers_dir, run_awaken_driver,
};
use crate::body::consciousness::{
    consciousness_status_report, list_consciousness_stream, pulse_consciousness,
};
use crate::body::consciousness_verify::{settle_awakening, SettleAwakeningInput};
use crate::config::Config;
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

use super::{check_auth, parse_optional_json_or};

#[derive(Debug, Default, Deserialize)]
struct PulseBody {
    #[serde(default = "default_true")]
    dry_run: bool,
}

#[derive(Debug, Default, Deserialize)]
struct RunBody {
    #[serde(default)]
    driver_id: Option<String>,
    #[serde(default)]
    impulse_id: Option<String>,
    #[serde(default)]
    max_tokens: Option<u64>,
    #[serde(default = "default_true")]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
struct SettleBody {
    impulse_id: String,
    monologue_summary: String,
    #[serde(default)]
    evidence_refs: Vec<String>,
    #[serde(default)]
    resolved_conflicts: Vec<String>,
    #[serde(default)]
    proposed_memory_note: Option<String>,
    #[serde(default)]
    expected_prediction: Option<String>,
    #[serde(default)]
    tokens_spent: u64,
    #[serde(default)]
    driver_id: Option<String>,
    #[serde(default = "default_true")]
    dry_run: bool,
}

fn default_true() -> bool {
    true
}

fn parse_limit(req: &HttpRequest, default_val: usize) -> usize {
    req.query_params
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .map(|n| n.clamp(1, 200))
        .unwrap_or(default_val)
}

pub fn try_route_body_awaken(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let cfg = Config::load_effective_or_default();
    match (req.method.clone(), req.path.as_str()) {
        (Method::Get, "/api/v1/body/awaken/status") => {
            let limit = parse_limit(req, 12);
            let rep = consciousness_status_report(storage, &cfg.consciousness, limit);
            Some(WebResponse::success(rep))
        }
        (Method::Get, "/api/v1/body/awaken/stream") => {
            let limit = parse_limit(req, 30);
            let status_filter = req
                .query_params
                .get("status")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let stream = list_consciousness_stream(storage, limit, status_filter);
            Some(WebResponse::success(serde_json::json!({
                "count": stream.len(),
                "events": stream,
            })))
        }
        (Method::Get, "/api/v1/body/awaken/drivers") => {
            let dir = resolve_awaken_drivers_dir(&cfg.consciousness.drivers_dir);
            match list_awaken_drivers(&dir) {
                Ok(drivers) => Some(WebResponse::success(serde_json::json!({
                    "drivers_dir": dir.display().to_string(),
                    "count": drivers.len(),
                    "drivers": drivers,
                }))),
                Err(e) => Some(WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &e.to_string(),
                )),
            }
        }
        (Method::Post, "/api/v1/body/awaken/pulse") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: PulseBody = match parse_optional_json_or(req, PulseBody::default) {
                Ok(b) => b,
                Err(resp) => return Some(resp),
            };
            match pulse_consciousness(storage, &cfg.consciousness, body.dry_run) {
                Ok(out) => Some(WebResponse::success(out)),
                Err(e) => Some(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string())),
            }
        }
        (Method::Post, "/api/v1/body/awaken/run") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: RunBody = match parse_optional_json_or(req, RunBody::default) {
                Ok(b) => b,
                Err(resp) => return Some(resp),
            };
            match run_awaken_driver(
                storage,
                &cfg.consciousness,
                body.driver_id.as_deref(),
                body.impulse_id.as_deref(),
                None,
                body.max_tokens,
                body.dry_run,
            ) {
                Ok(out) => Some(WebResponse::success(out)),
                Err(e) => Some(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string())),
            }
        }
        (Method::Post, "/api/v1/body/awaken/settle") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let body: SettleBody = match req.json() {
                Ok(b) => b,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {e}"),
                    ))
                }
            };
            match settle_awakening(
                storage,
                &cfg.consciousness,
                SettleAwakeningInput {
                    impulse_id: body.impulse_id,
                    monologue_summary: body.monologue_summary,
                    evidence_refs: body.evidence_refs,
                    resolved_conflicts: body.resolved_conflicts,
                    proposed_memory_note: body.proposed_memory_note,
                    expected_prediction: body.expected_prediction,
                    tokens_spent: body.tokens_spent,
                    driver_id: body.driver_id,
                    dry_run: body.dry_run,
                },
            ) {
                Ok(out) => Some(WebResponse::success(out)),
                Err(e) => Some(WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string())),
            }
        }
        _ => None,
    }
}
