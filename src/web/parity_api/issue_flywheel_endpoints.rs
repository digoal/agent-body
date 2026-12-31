//! RFC 41: Issue Flywheel v2 REST Parity Endpoints
//!
//! - `GET  /api/v1/body/issues/candidates`
//! - `GET  /api/v1/body/issues/draft`
//! - `POST /api/v1/body/issues/mark`
//! - `POST /api/v1/body/issues/submit` (默认 `confirm=false` dry-run，强制二次隐私验毒)

use serde::Deserialize;

use crate::config::Config;
use crate::feedback::issue_flywheel::{
    record_issue_mark, submit_or_preview_issue, IssueCandidatesOptions, IssueDraftOptions,
    IssueFlywheelEngine, IssueLedgerEntry, IssueMarkStatus, IssueSubmitOptions, PrivacyTier,
    DEFAULT_GITHUB_REPO, DEFAULT_ISSUE_COOLDOWN_DAYS,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

use super::{check_auth, parse_optional_json_or, query_str};

#[derive(Debug, Deserialize)]
struct IssueMarkBody {
    fingerprint: String,
    status: String,
    #[serde(default)]
    issue_number: Option<u64>,
    #[serde(default)]
    issue_url: Option<String>,
    #[serde(default)]
    note: String,
    #[serde(default = "default_cooldown_days")]
    cooldown_days: i64,
}

fn default_cooldown_days() -> i64 {
    DEFAULT_ISSUE_COOLDOWN_DAYS
}

#[derive(Debug, Default, Deserialize)]
struct IssueSubmitBody {
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    window: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    markdown: Option<String>,
    #[serde(default)]
    confirm: bool,
}

pub fn try_route_body_issues(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    if !req.path.starts_with("/api/v1/body/issues/") {
        return None;
    }
    if let Some(err) = check_auth(req, auth_token) {
        return Some(err);
    }
    let resp = match (req.method.clone(), req.path.as_str()) {
        (Method::Get, "/api/v1/body/issues/candidates") => handle_candidates(req, storage),
        (Method::Get, "/api/v1/body/issues/draft") => handle_draft(req, storage),
        (Method::Post, "/api/v1/body/issues/mark") => handle_mark(req, storage),
        (Method::Post, "/api/v1/body/issues/submit") => handle_submit(req, storage),
        _ => WebResponse::error(StatusCode::NOT_FOUND, "Unknown issue flywheel endpoint"),
    };
    Some(resp)
}

fn parse_bool_query(req: &HttpRequest, key: &str, default_val: bool) -> bool {
    req.query_params
        .get(key)
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(default_val)
}

fn handle_candidates(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let window = query_str(req, "window", "14d");
    let min_count = query_str(req, "min_count", "1")
        .parse::<usize>()
        .unwrap_or(1)
        .max(1);
    let tier_raw = query_str(req, "tier", "l1");
    let Some(tier) = PrivacyTier::parse_str(&tier_raw) else {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            &format!("Invalid privacy tier '{tier_raw}': expected l0 | l1 | l2"),
        );
    };
    let category = req
        .query_params
        .get("category")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let repo = query_str(req, "repo", DEFAULT_GITHUB_REPO);
    let include_reported = parse_bool_query(req, "include_reported", false);
    let cfg = Config::load_effective_or_default();

    match IssueFlywheelEngine::collect_candidates(
        storage,
        &cfg,
        &IssueCandidatesOptions {
            window,
            min_count,
            tier,
            category_filter: category,
            repo,
            include_reported,
        },
    ) {
        Ok(rep) => WebResponse::success(&rep),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_draft(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let window = query_str(req, "window", "14d");
    let min_count = query_str(req, "min_count", "1")
        .parse::<usize>()
        .unwrap_or(1)
        .max(1);
    let fingerprint = req
        .query_params
        .get("fingerprint")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let repo = query_str(req, "repo", DEFAULT_GITHUB_REPO);
    let include_llm_bundle = parse_bool_query(req, "llm_bundle", true);
    let include_reported = parse_bool_query(req, "include_reported", true);
    let cfg = Config::load_effective_or_default();

    match IssueFlywheelEngine::build_draft(
        storage,
        &cfg,
        &IssueDraftOptions {
            window,
            min_count,
            fingerprint,
            repo,
            out_path: None,
            include_llm_bundle,
            include_reported,
        },
    ) {
        Ok(draft) => WebResponse::success(&draft),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_mark(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let body: IssueMarkBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let Some(status) = IssueMarkStatus::parse_str(&body.status) else {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            &format!(
                "Invalid status '{}': expected reported | commented_plus_one | muted | reset",
                body.status
            ),
        );
    };
    let entry = IssueLedgerEntry::new(
        body.fingerprint,
        status,
        env!("CARGO_PKG_VERSION"),
        body.issue_number,
        body.issue_url,
        &body.note,
        body.cooldown_days,
    );
    match record_issue_mark(storage, entry) {
        Ok(saved) => WebResponse::success(&saved),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

fn handle_submit(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let body: IssueSubmitBody = match parse_optional_json_or(req, IssueSubmitBody::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    if body.fingerprint.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "Missing required field: fingerprint");
    }
    let cfg = Config::load_effective_or_default();
    let res = submit_or_preview_issue(
        storage,
        &cfg,
        &IssueSubmitOptions {
            fingerprint: body.fingerprint,
            window: body.window.unwrap_or_else(|| "14d".to_string()),
            repo: body.repo.unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string()),
            title: body.title,
            body_file: None,
            inline_markdown: body.markdown,
            confirm: body.confirm,
        },
    );
    match res {
        Ok(report) => WebResponse::success(&report),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
