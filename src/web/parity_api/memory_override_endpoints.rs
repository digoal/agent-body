//! Web Parity API — 记忆矛盾治理与权威覆盖端点
//!
//! - `GET  /api/v1/memories/conflicts?q=&limit=50` — 查询活跃语义矛盾对与隔离区记忆（不含 embedding）
//! - `POST /api/v1/memories/override` — 执行原子权威覆盖（`keep_existing` / `replace_with_new`）
//!
//! 1:1:1 同源映射 MCP `body_state(memory_conflicts | memory_override)` 与 CLI `agent-body memory conflicts | override`。

use std::collections::HashSet;

use serde::Deserialize;

use crate::memory::{MemoryOverrideEngine, MemoryOverrideMode, MemoryOverrideRequest};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

#[derive(Debug, Default, Deserialize)]
struct MemoryOverrideBody {
    #[serde(default, alias = "override_mode")]
    mode: Option<String>,
    #[serde(default, alias = "memory_id")]
    winner_id: Option<String>,
    #[serde(default)]
    retire_ids: Vec<String>,
    #[serde(default)]
    supersedes_ids: Vec<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default, alias = "type")]
    memory_type: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    evidence_refs: Vec<String>,
    #[serde(default)]
    expected_version: Option<u32>,
    #[serde(default)]
    trust_level: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    expires_at: Option<String>,
}

fn override_error_status(err_msg: &str) -> StatusCode {
    if err_msg.contains("MEMORY_NOT_FOUND") {
        StatusCode::NOT_FOUND
    } else if err_msg.contains("MEMORY_VERSION_CONFLICT") {
        StatusCode::CONFLICT
    } else if err_msg.contains("INVALID_")
        || err_msg.contains("EMPTY_")
        || err_msg.contains("PROMPT_INJECTION_BLOCKED")
        || err_msg.contains("NO_TARGETS_")
        || err_msg.contains("WINNER_ARCHIVED")
        || err_msg.contains("evidence_ref")
        || err_msg.contains("supersedes_id")
        || err_msg.contains("expected_version")
    {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

fn merge_target_ids(retire_ids: Vec<String>, supersedes_ids: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in retire_ids.into_iter().chain(supersedes_ids) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub fn handle_memories_conflicts(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let q = req
        .query_params
        .get("q")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 500);

    match MemoryOverrideEngine::list_conflicts(storage, limit, q) {
        Ok(report) => WebResponse::success(&report),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_memories_override(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let body: MemoryOverrideBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };

    let mode = match MemoryOverrideMode::parse_opt(body.mode.as_deref()) {
        Ok(m) => m,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };

    let merged_targets = merge_target_ids(body.retire_ids, body.supersedes_ids);
    let override_req = MemoryOverrideRequest {
        mode,
        winner_id: body.winner_id,
        retire_ids: merged_targets,
        content: body.content,
        memory_type: body.memory_type,
        summary: body.summary,
        tags: body.tags,
        evidence_refs: body.evidence_refs,
        expected_version: body.expected_version,
        trust_level: body.trust_level,
        reason: body.reason,
        expires_at: body.expires_at,
    };

    match MemoryOverrideEngine::execute_override(storage, override_req, "web") {
        Ok(result) => WebResponse::success(&result),
        Err(e) => {
            let msg = e.to_string();
            WebResponse::error(override_error_status(&msg), &msg)
        }
    }
}
