//! Digital Employee Wave 5 企业级执行端点 (`/api/v1/body/{approvals/*,sagas,change-window,delegations}`)

use std::sync::Arc;

use chrono::Utc;
use serde::Deserialize;
use serde_json::json;

use crate::body::approval::{
    decide_approval, list_pending_approvals, request_approval, validate_human_approver_identity,
    ApprovalQueueInput, ApprovalRequestStatus,
};
use crate::config::Config;
use crate::coordination::delegation::list_delegations;
use crate::ecosystem::saga_lifecycle::list_sagas;
use crate::hooks::change_window::{evaluate_change_window_at, parse_freeze_windows};
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};
use crate::web::oidc::{record_oidc_auth_metric, RbacRole, VerifiedPrincipal};

use super::{check_auth, query_str};

/// GET /api/v1/body/approvals/pending —— 只读列出当前待人工审批请求
pub fn handle_body_approvals_pending(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let items = list_pending_approvals(storage.as_ref());
    WebResponse::success(json!({ "count": items.len(), "requests": items }))
}

#[derive(Debug, Deserialize)]
struct ApprovalRequestBody {
    action: String,
    #[serde(default)]
    target: Option<String>,
    #[serde(default = "default_requested_by")]
    requested_by: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    payload_sha256: Option<String>,
    #[serde(default = "default_ttl_secs")]
    ttl_secs: i64,
}

fn default_requested_by() -> String {
    "web-client".to_string()
}

fn default_ttl_secs() -> i64 {
    300
}

/// POST /api/v1/body/approvals/request —— 需鉴权入队一条待人工审批请求
pub fn handle_body_approvals_request(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: ApprovalRequestBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    match request_approval(
        storage.as_ref(),
        &ApprovalQueueInput {
            action: body.action,
            target: body.target,
            requested_by: body.requested_by,
            reason: body.reason,
            payload_sha256: body.payload_sha256,
            ttl_secs: body.ttl_secs,
        },
    ) {
        Ok(item) => WebResponse::success(json!(item)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct ApprovalDecideBody {
    request_id: String,
    decision: String,
    #[serde(default)]
    decided_by: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

fn default_decided_by() -> String {
    "human-operator".to_string()
}

/// POST /api/v1/body/approvals/decide —— 需鉴权 + L2_SUPERVISED PDP 裁决审批请求
pub fn handle_body_approvals_decide(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
    verified_principal: Option<&VerifiedPrincipal>,
    oidc_enabled: bool,
) -> HttpResponse {
    let approver_token = std::env::var("AGENT_BODY_APPROVER_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    handle_body_approvals_decide_with_approver_token(
        req,
        storage,
        auth_token,
        verified_principal,
        oidc_enabled,
        approver_token.as_deref(),
    )
}

/// 可注入独立 `approver_token` 的 HITL 审批裁决入口（供测试并发隔离与静态 Token 职责分离复用）。
pub fn handle_body_approvals_decide_with_approver_token(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
    verified_principal: Option<&VerifiedPrincipal>,
    oidc_enabled: bool,
    approver_token: Option<&str>,
) -> HttpResponse {
    if verified_principal.is_none() {
        if let Some(resp) = check_auth(req, auth_token) {
            return resp;
        }
    }
    let body: ApprovalDecideBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let status = match body.decision.trim().to_ascii_lowercase().as_str() {
        "approved" | "approve" => ApprovalRequestStatus::Approved,
        "rejected" | "reject" => ApprovalRequestStatus::Rejected,
        "revoked" | "revoke" => ApprovalRequestStatus::Revoked,
        other => {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!("Invalid decision: {other}"),
            )
        }
    };
    let target_req = list_pending_approvals(storage.as_ref())
        .into_iter()
        .find(|r| r.request_id == body.request_id);
    let real_requested_by = target_req.as_ref().map(|r| r.requested_by.as_str());
    let req_agent_id = req
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-agent-id"))
        .map(|(_, v)| v.trim())
        .filter(|s| !s.is_empty());

    if status == ApprovalRequestStatus::Approved {
        let has_agent_session = req
            .headers
            .get("x-agent-body-session")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        let has_agent_caller = req
            .headers
            .get("x-agent-caller")
            .map(|v| {
                let t = v.trim();
                !t.is_empty() && !t.eq_ignore_ascii_case("human")
            })
            .unwrap_or(false);
        if has_agent_session || has_agent_caller {
            return WebResponse::error(
                StatusCode::FORBIDDEN,
                "Forbidden: agent session or caller header cannot approve HITL requests",
            );
        }
        if oidc_enabled && verified_principal.is_none() {
            return WebResponse::error(
                StatusCode::FORBIDDEN,
                "Forbidden: OIDC human strong authentication is required to approve HITL requests",
            );
        }
        if verified_principal.is_none() {
            match approver_token.map(str::trim).filter(|s| !s.is_empty()) {
                Some(expected) => {
                    let supplied_tok = req
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("x-agent-body-approver-token"))
                        .map(|(_, v)| v.trim())
                        .unwrap_or("");
                    if supplied_tok.is_empty()
                        || !crate::mesh::auth::constant_time_eq(supplied_tok, expected)
                    {
                        return WebResponse::error(
                            StatusCode::FORBIDDEN,
                            "Forbidden: missing or invalid X-Agent-Body-Approver-Token for static token approval",
                        );
                    }
                }
                None => {
                    return WebResponse::error(
                        StatusCode::FORBIDDEN,
                        "Forbidden: remote HITL approval in static --auth-token mode requires OIDC, AGENT_BODY_APPROVER_TOKEN, or local CLI (`agent-body body approval-decide`)",
                    );
                }
            }
        }
    }
    let effective_decided_by = if let Some(principal) = verified_principal {
        if !principal.role.has_at_least(RbacRole::Approver) {
            record_oidc_auth_metric(&principal.method, "forbidden");
            return WebResponse::error(
                StatusCode::FORBIDDEN,
                "Forbidden: approval decision requires approver or admin role",
            );
        }
        let actor = principal.effective_actor();
        if let Some(supplied) = body
            .decided_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !supplied.eq_ignore_ascii_case(actor) {
                record_oidc_auth_metric(&principal.method, "spoof_blocked");
                return WebResponse::error(
                    StatusCode::FORBIDDEN,
                    "Forbidden: decided_by does not match verified OIDC principal",
                );
            }
        }
        actor.to_string()
    } else if status == ApprovalRequestStatus::Approved {
        let Some(supplied) = body
            .decided_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                "decided_by is required when approving without OIDC principal",
            );
        };
        if let Err(err) = validate_human_approver_identity(supplied, real_requested_by, req_agent_id) {
            return WebResponse::error(StatusCode::BAD_REQUEST, &err.to_string());
        }
        supplied.to_string()
    } else {
        body.decided_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(default_decided_by)
    };
    let env = crate::body::envelope::AutonomyEnvelope::evaluate(
        "approval_decide",
        Some(&body.request_id),
        false,
    );
    if env.level == crate::body::envelope::AutonomyLevel::L3Forbidden {
        return WebResponse::error(StatusCode::FORBIDDEN, &env.reason);
    }
    match decide_approval(
        storage.as_ref(),
        &body.request_id,
        status,
        &effective_decided_by,
        body.note.as_deref(),
    ) {
        Ok(item) => WebResponse::success(json!(item)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// GET /api/v1/body/sagas?session_id= —— 只读列出所有 Saga 生命周期状态
pub fn handle_body_sagas(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let session_id = req
        .query_params
        .get("session_id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let st = Storage::new(storage);
    let sagas = list_sagas(&st, session_id);
    WebResponse::success(json!({ "count": sagas.len(), "sagas": sagas }))
}

/// GET /api/v1/body/change-window?window= —— 只读评估当前企业变更冻结窗口状态
pub fn handle_body_change_window(req: &HttpRequest) -> HttpResponse {
    let cfg = Config::load_effective_or_default();
    let custom = query_str(req, "window", "");
    let specs: Vec<String> = if custom.trim().is_empty() {
        cfg.runtime.change_freeze_windows.clone()
    } else {
        custom
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };
    let parsed = parse_freeze_windows(&specs);
    let decision = evaluate_change_window_at(&parsed, Utc::now());
    WebResponse::success(json!({
        "configured_windows": specs,
        "parsed_count": parsed.len(),
        "decision": decision,
    }))
}

/// GET /api/v1/body/delegations —— 只读列出所有跨 Agent 委托契约
pub fn handle_body_delegations(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    let items = list_delegations(&st);
    WebResponse::success(json!({ "count": items.len(), "delegations": items }))
}
