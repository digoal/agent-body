use crate::storage::StorageProvider;
use crate::web::api;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

/// 只读 Agent 行为链端点 (`GET /api/v1/audit/agent-trace?agent_id=&limit=`) 与链校验 (`GET /api/v1/audit/chain/verify`)
pub(crate) fn handle_audit_agent_trace(req: &HttpRequest) -> HttpResponse {
    let Some(p) = crate::audit::chain::default_path() else {
        return api::WebResponse::error(StatusCode::BAD_REQUEST, "audit chain disabled");
    };
    let agent = req.query_params.get("agent_id").map(|s| s.trim()).filter(|s| !s.is_empty());
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(100)
        .clamp(1, 5000);
    match crate::audit::chain::read_entries(&p, agent) {
        Ok(mut rows) => {
            let skip = rows.len().saturating_sub(limit);
            let rows: Vec<_> = rows.drain(skip..).collect();
            HttpResponse::json(
                StatusCode::OK,
                &serde_json::json!({ "agent_id": agent, "count": rows.len(), "entries": rows }),
            )
        }
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub(crate) fn handle_audit_chain_verify(
    req: &HttpRequest,
    storage: std::sync::Arc<dyn StorageProvider>,
) -> HttpResponse {
    let Some(p) = crate::audit::chain::default_path() else {
        return api::WebResponse::error(StatusCode::BAD_REQUEST, "audit chain disabled");
    };
    handle_audit_chain_verify_at(req, storage, &p)
}

pub(crate) fn handle_audit_chain_verify_at(
    req: &HttpRequest,
    storage: std::sync::Arc<dyn StorageProvider>,
    path: &std::path::Path,
) -> HttpResponse {
    let rep = match crate::audit::chain::verify(path) {
        Ok(rep) => rep,
        Err(e) => return api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let reconcile_projection = matches!(
        req.query_params
            .get("reconcile_projection")
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("1" | "true" | "yes")
    );
    if !reconcile_projection {
        return HttpResponse::json(StatusCode::OK, &rep);
    }
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(500)
        .min(50_000);
    let digest = match crate::storage::canonical::reconcile_audit_projection_digest(storage.as_ref(), limit) {
        Ok(d) => d,
        Err(e) => {
            return api::WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("canonical projection digest failed: {}", e),
            );
        }
    };
    let canonical_records: Vec<_> = match crate::storage::canonical::load_canonical_audit_events(storage.as_ref()) {
        Ok(events) => events.into_iter().map(|payload| payload.audit_record).collect(),
        Err(e) => {
            return api::WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("load canonical audit events failed: {}", e),
            );
        }
    };
    let expected_chain_events = canonical_records
        .iter()
        .filter(|rec| crate::audit::chain::should_record_in_chain(rec))
        .count();
    let (actual_chain_events, chain_first_diff) =
        match crate::audit::chain_projection::check(path, &canonical_records) {
            Ok(res) => res,
            Err(e) => {
                return api::WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("chain projection coverage check failed: {}", e),
                );
            }
        };
    let chain_in_sync = chain_first_diff.is_none();
    HttpResponse::json(
        StatusCode::OK,
        &serde_json::json!({
            "ok": rep.ok && digest.in_sync && chain_in_sync,
            "chain": rep,
            "canonical_projection": digest,
            "chain_coverage": {
                "expected_chain_events": expected_chain_events,
                "actual_chain_events": actual_chain_events,
                "in_sync": chain_in_sync,
                "first_difference": chain_first_diff,
            },
        }),
    )
}

/// 只读 Webhook/Transcript Token 归因端点 (`GET /api/v1/hooks/token-audit`)
pub(crate) fn handle_hooks_token_audit(req: &HttpRequest) -> HttpResponse {
    let cfg = crate::config::Config::load_effective_or_default();
    let policy = crate::hooks::TokenGuardPolicy::from_config(&cfg);
    let session = req
        .query_params
        .get("session")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        return api::WebResponse::error(
            StatusCode::BAD_REQUEST,
            "arbitrary 'path' query parameter is disabled over HTTP; use 'session' and 'latest'",
        );
    }
    let path = None;
    let latest = req
        .query_params
        .get("latest")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 20);
    let compact_only = req
        .query_params
        .get("compact_only")
        .map(|s| matches!(s.as_str(), "1" | "true"))
        .unwrap_or(false);
    let client = req
        .query_params
        .get("client")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let sovereign = req
        .query_params
        .get("sovereign")
        .map(|s| matches!(s.as_str(), "1" | "true"))
        .unwrap_or(false);
    // GET 端点保持只读无副作用：默认禁用磁盘缓存写入
    let no_cache = true;

    let opts = crate::hooks::TokenAuditOptions {
        path,
        session,
        latest,
        compact_only,
        no_cache,
        json: true,
        client,
        sovereign,
    };
    if sovereign {
        return match crate::hooks::SovereignLedgerEngine::build_default_host(&opts, &policy, None) {
            Ok(rep) => HttpResponse::json(StatusCode::OK, &rep),
            Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        };
    }
    match crate::hooks::TokenAuditAnalyzer::default_host().audit(&opts, &policy) {
        Ok(batch) => HttpResponse::json(StatusCode::OK, &batch),
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// 只读跨大脑主权效能与护城河账本端点 (`GET /api/v1/body/sovereign-ledger?client=&latest=`)
pub(crate) fn handle_body_sovereign_ledger(
    req: &HttpRequest,
    storage: std::sync::Arc<dyn StorageProvider>,
) -> HttpResponse {
    let cfg = crate::config::Config::load_effective_or_default();
    let policy = crate::hooks::TokenGuardPolicy::from_config(&cfg);
    let client = req
        .query_params
        .get("client")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let latest = req
        .query_params
        .get("latest")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(9)
        .clamp(1, 30);
    let opts = crate::hooks::TokenAuditOptions {
        path: None,
        session: None,
        latest,
        compact_only: false,
        no_cache: true,
        json: true,
        client,
        sovereign: true,
    };
    let store = crate::storage::Storage::new(storage);
    match crate::hooks::SovereignLedgerEngine::build_default_host(&opts, &policy, Some(&store)) {
        Ok(rep) => HttpResponse::json(StatusCode::OK, &rep),
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// 只读离线 Transcript 回放 A/B Benchmark 端点 (`GET /api/v1/hooks/replay-bench`)
pub(crate) fn handle_hooks_replay_bench(req: &HttpRequest) -> HttpResponse {
    let cfg = crate::config::Config::load_effective_or_default();
    let policy = crate::hooks::TokenGuardPolicy::from_config(&cfg);
    let session = req
        .query_params
        .get("session")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        return api::WebResponse::error(
            StatusCode::BAD_REQUEST,
            "arbitrary 'path' query parameter is disabled over HTTP; use 'session' and 'latest'",
        );
    }
    let path = None;
    let latest = req
        .query_params
        .get("latest")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(3)
        .clamp(1, 20);
    let compact_only = req
        .query_params
        .get("compact_only")
        .map(|s| matches!(s.as_str(), "1" | "true"))
        .unwrap_or(false);
    let context_window = req
        .query_params
        .get("context_window")
        .and_then(|s| s.parse::<usize>().ok());

    let client = req
        .query_params
        .get("client")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let opts = crate::hooks::ReplayBenchOptions {
        path,
        session,
        latest,
        compact_only,
        context_window,
        client,
        json: true,
    };
    let analyzer = crate::hooks::TokenAuditAnalyzer::default_host();
    match crate::hooks::ReplayBenchEngine::run(&analyzer, &opts, &policy) {
        Ok(batch) => HttpResponse::json(StatusCode::OK, &batch),
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// 只读跨会话 ReadLedger 摘要缓存可观测端点 (`GET /api/v1/hooks/read-ledger/cross-session`)
pub(crate) fn handle_hooks_cross_session_digests(req: &HttpRequest) -> HttpResponse {
    let store = crate::hooks::ReadLedgerStore::default_host();
    handle_hooks_cross_session_digests_at(req, &store)
}

pub(crate) fn handle_hooks_cross_session_digests_at(
    req: &HttpRequest,
    store: &crate::hooks::ReadLedgerStore,
) -> HttpResponse {
    if req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        return api::WebResponse::error(
            StatusCode::BAD_REQUEST,
            "arbitrary 'path' query parameter is disabled over HTTP; use 'client', 'status', 'workspace', and 'limit'",
        );
    }

    let client_filter = req
        .query_params
        .get("client")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all")
        .map(|s| if s == "antigravity" { "agy".to_string() } else { s });
    let status_filter = req
        .query_params
        .get("status")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");
    let workspace_filter = req
        .query_params
        .get("workspace")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let limit = req
        .query_params
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(100)
        .clamp(1, 256);

    let mut summary = store.inspect_cross_session();
    summary.entries.retain(|e| {
        if let Some(ref cf) = client_filter {
            let hit = e.last_client.eq_ignore_ascii_case(cf)
                || e.observed_clients.iter().any(|c| c.eq_ignore_ascii_case(cf));
            if !hit {
                return false;
            }
        }
        if let Some(ref sf) = status_filter {
            let ok = match sf.as_str() {
                "fresh" => e.freshness_status == "fresh",
                "stale" => e.freshness_status != "fresh",
                other => e.freshness_status == other,
            };
            if !ok {
                return false;
            }
        }
        if let Some(ref wf) = workspace_filter {
            let hit = e.workspace_root.to_ascii_lowercase().contains(wf)
                || e.path.to_ascii_lowercase().contains(wf);
            if !hit {
                return false;
            }
        }
        true
    });
    let filtered_entries = summary.entries.len();
    summary.entries.truncate(limit);

    let mut val = serde_json::to_value(&summary).unwrap_or_else(|_| serde_json::json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("filtered_entries".to_string(), serde_json::json!(filtered_entries));
    }
    HttpResponse::json(StatusCode::OK, &val)
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct CrossSessionPruneRequest {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// 强鉴权跨会话失效摘要裁剪端点 (`POST /api/v1/hooks/read-ledger/cross-session/prune`)
///
/// 即便处于本机回环调用，未配置 `[web].auth_token` 时返回 403，缺少或错误 Bearer Token 返回 401。
/// 仅淘汰非 `fresh`（变更/删除/TTL 过期）条目，保留新鲜摘要。
pub(crate) fn handle_hooks_cross_session_digests_prune(
    req: &HttpRequest,
    auth_token: &Option<String>,
) -> HttpResponse {
    let store = crate::hooks::ReadLedgerStore::default_host();
    handle_hooks_cross_session_digests_prune_at(req, &store, auth_token)
}

pub(crate) fn handle_hooks_cross_session_digests_prune_at(
    req: &HttpRequest,
    store: &crate::hooks::ReadLedgerStore,
    auth_token: &Option<String>,
) -> HttpResponse {
    let Some(expected) = auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return api::WebResponse::error(
            StatusCode::FORBIDDEN,
            "Forbidden: POST /api/v1/hooks/read-ledger/cross-session/prune requires [web].auth_token",
        );
    };
    let auth_header = req.headers.get("authorization").map(String::as_str).unwrap_or("");
    let Some(supplied) = auth_header.strip_prefix("Bearer ").map(str::trim) else {
        return api::WebResponse::error(
            StatusCode::UNAUTHORIZED,
            "Unauthorized: valid Bearer auth_token required for cross-session digest prune",
        );
    };
    if supplied.is_empty() || !crate::mesh::auth::constant_time_eq(supplied, expected) {
        return api::WebResponse::error(
            StatusCode::UNAUTHORIZED,
            "Unauthorized: valid Bearer auth_token required for cross-session digest prune",
        );
    }

    if req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .is_some_and(|s| !s.is_empty())
    {
        return api::WebResponse::error(
            StatusCode::BAD_REQUEST,
            "arbitrary 'path' parameter is disabled over HTTP",
        );
    }

    let payload: CrossSessionPruneRequest = if req.body.is_empty() {
        CrossSessionPruneRequest::default()
    } else {
        match req.json() {
            Ok(p) => p,
            Err(e) => {
                return api::WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid JSON body: {}", e),
                )
            }
        }
    };
    if payload
        .path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return api::WebResponse::error(
            StatusCode::BAD_REQUEST,
            "arbitrary 'path' parameter is disabled over HTTP",
        );
    }

    match store.prune_stale_cross_session_by_reason(payload.dry_run, payload.reason.as_deref()) {
        Ok(res) => match serde_json::to_value(res) {
            Ok(val) => api::WebResponse::success(val),
            Err(e) => api::WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string())
        }
        Err(e) => api::WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct PolicyApproveRequest {
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub issued_by: Option<String>,
    #[serde(default)]
    pub ttl_secs: Option<i64>,
    #[serde(default)]
    pub payload_sha256: Option<String>,
    #[serde(default)]
    pub ticket_ref: Option<String>,
    #[serde(default)]
    pub risk_summary: Option<String>,
    #[serde(default)]
    pub bound_agent: Option<String>,
}

/// 受控本地带外一次性 L2 审批令牌签发端点 (`POST /api/v1/policy/approve`)
pub(crate) fn handle_policy_approve(
    req: &HttpRequest,
    storage: &dyn StorageProvider,
    auth_token: &Option<String>,
) -> HttpResponse {
    // 防自确认兜底：即便处于本机回环调用，未配置 [web].auth_token 时也必须拒绝签发带外审批令牌，
    // 防止同机未授权 Agent 自签令牌绕过 L2 fail-closed 门禁。
    let Some(expected) = auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return api::WebResponse::error(
            StatusCode::FORBIDDEN,
            "Forbidden: POST /api/v1/policy/approve requires [web].auth_token",
        );
    };
    let auth_header = req.headers.get("authorization").cloned().unwrap_or_default();
    let supplied = auth_header.strip_prefix("Bearer ").unwrap_or(&auth_header);
    if !crate::mesh::auth::constant_time_eq(supplied, expected) {
        return api::WebResponse::error(
            StatusCode::FORBIDDEN,
            "Forbidden: invalid or missing Bearer auth_token for /api/v1/policy/approve",
        );
    }

    let payload: PolicyApproveRequest = match req.json() {
        Ok(p) => p,
        Err(e) => {
            return api::WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!("Invalid JSON body: {}", e),
            )
        }
    };
    let action = payload.action.trim();
    if action.is_empty() {
        return api::WebResponse::error(StatusCode::BAD_REQUEST, "action must not be empty");
    }
    let issuer = payload
        .issued_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("web-operator");
    let ttl = payload
        .ttl_secs
        .unwrap_or(crate::body::DEFAULT_APPROVAL_TTL_SECS);

    let bind_opts = crate::body::ApprovalBindOptions {
        payload_sha256: payload.payload_sha256,
        ticket_ref: payload.ticket_ref,
        risk_summary: payload.risk_summary,
        bound_agent: payload.bound_agent,
    };
    match crate::body::issue_approval_token_bound(
        storage,
        action,
        payload.target.as_deref(),
        issuer,
        ttl,
        &bind_opts,
    ) {
        Ok(issued) => {
            // 审计日志仅记录 token_hash 与票据元数据，严禁落盘明文 approval_token
            let rec = crate::audit::AuditLogger::build_sanitized_record(
                crate::audit::AuditEventInput::in_agent(
                    "web",
                    "policy",
                    "issue_approval_token",
                )
                .with_target(
                    "action",
                    format!(
                        "{}{}",
                        issued.ticket.action,
                        issued
                            .ticket
                            .target
                            .as_deref()
                            .map(|t| format!(":{}", t))
                            .unwrap_or_default()
                    ),
                )
                .with_outcome("success")
                .with_delta(serde_json::json!({
                    "token_hash": issued.ticket.token_hash,
                    "action": issued.ticket.action,
                    "target": issued.ticket.target,
                    "issued_by": issued.ticket.issued_by,
                    "expires_at": issued.ticket.expires_at,
                    "payload_sha256": issued.ticket.payload_sha256,
                    "ticket_ref": issued.ticket.ticket_ref,
                    "bound_agent": issued.ticket.bound_agent,
                    "risk_summary": issued.ticket.risk_summary,
                })),
            );
            let action =
                agent_body_sdk::ActionEnvelope::new(&rec.trace_id, "audit.in_agent.policy");
            if let Err(err) = crate::storage::canonical::record_audit_completion_with_outbox(
                storage,
                &rec,
                &action,
                &crate::storage::canonical::default_audit_outbox_path(),
            ) {
                eprintln!(
                    "[AuditApi][WARN] 审批签发规范审计写入与 outbox 溢流均失败: {}",
                    err
                );
            }
            if let Err(err) = storage.insert_audit_event(&rec) {
                eprintln!("[AuditApi][WARN] 审批签发审计事件写入失败: {}", err);
            }
            crate::audit::chain::append_best_effort(&rec);
            crate::audit::siem::append_best_effort(storage, &rec, Some(&action));
            api::WebResponse::success(serde_json::json!({
                "approval_token": issued.token,
                "ticket": issued.ticket,
            }))
        }
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct AuditOutboxFlushRequest {
    #[serde(default)]
    pub path: Option<String>,
}

/// 手动回放并清空规范审计降级 outbox (`POST /api/v1/audit/outbox/flush`)
pub(crate) fn handle_audit_outbox_flush(
    req: &HttpRequest,
    storage: &dyn StorageProvider,
) -> HttpResponse {
    let payload: AuditOutboxFlushRequest = if req.body.is_empty() {
        AuditOutboxFlushRequest::default()
    } else {
        match req.json() {
            Ok(p) => p,
            Err(e) => {
                return api::WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid JSON body: {}", e),
                )
            }
        }
    };
    if payload
        .path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        return api::WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Custom outbox path is forbidden over HTTP; omit `path` to flush the server-managed audit outbox",
        );
    }
    let outbox_path = crate::storage::canonical::default_audit_outbox_path();
    handle_audit_outbox_flush_at(storage, &outbox_path)
}

pub(crate) fn handle_audit_outbox_flush_at(
    storage: &dyn StorageProvider,
    outbox_path: &std::path::Path,
) -> HttpResponse {
    match crate::storage::canonical::flush_audit_outbox(storage, outbox_path) {
        Ok(flushed) => {
            let remaining_pending_intents =
                crate::storage::canonical::pending_audit_intents(storage, 200)
                    .map(|v| v.len())
                    .unwrap_or(0);
            api::WebResponse::success(serde_json::json!({
                "flushed": flushed,
                "path": outbox_path.display().to_string(),
                "remaining_pending_intents": remaining_pending_intents,
            }))
        }
        Err(e) => api::WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Failed to flush audit outbox: {}", e),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::{enter_identity_scope, AgentIdentity, PolicyConfig};
    use crate::storage::capabilities::CoordinationStore;
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::web::http::Method;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn post_json(path: &str, body: serde_json::Value, bearer: Option<&str>) -> HttpRequest {
        let mut headers = HashMap::new();
        headers.insert("content-type".to_string(), "application/json".to_string());
        if let Some(tok) = bearer {
            headers.insert("authorization".to_string(), format!("Bearer {}", tok));
        }
        HttpRequest {
            method: Method::Post,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers,
            body: serde_json::to_vec(&body).expect("serialize json"),
        }
    }

    #[test]
    fn test_policy_approve_requires_auth_and_completes_lock_force_release_loop() {
        let storage = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
        storage.init().expect("init");
        let now = chrono::Utc::now().to_rfc3339();
        let exp = (chrono::Utc::now() + chrono::Duration::seconds(300)).to_rfc3339();
        storage
            .insert_coordination_lock(&crate::storage::models::CoordinationLock {
                lock_id: "lock-e2e-appr-1".to_string(),
                resource_type: "file".to_string(),
                resource_id: "/tmp/appr-loop.rs".to_string(),
                holder_agent: "other-agent".to_string(),
                holder_pid: None,
                scope: "exclusive".to_string(),
                acquired_at: now,
                expires_at: exp,
                metadata: Some(serde_json::json!({"fencing_token": 1})),
            })
            .expect("seed lock");

        // 1. 未配置 auth_token 或错误 token 访问 /api/v1/policy/approve 必须返回 403
        let req_no_cfg = post_json(
            "/api/v1/policy/approve",
            serde_json::json!({ "action": "lock_force_release", "target": "lock-e2e-appr-1" }),
            None,
        );
        let resp_no_cfg = handle_policy_approve(&req_no_cfg, storage.as_ref(), &None);
        assert_eq!(resp_no_cfg.status, StatusCode::FORBIDDEN);

        let configured = Some("ops-secret-token".to_string());
        let req_bad_tok = post_json(
            "/api/v1/policy/approve",
            serde_json::json!({ "action": "lock_force_release", "target": "lock-e2e-appr-1" }),
            Some("wrong-token"),
        );
        let resp_bad_tok = handle_policy_approve(&req_bad_tok, storage.as_ref(), &configured);
        assert_eq!(resp_bad_tok.status, StatusCode::FORBIDDEN);

        // 2. 无审批令牌强释锁被拒 -> 运维签发审批令牌 -> 携带令牌强释成功 -> 重放被拒
        let policy = PolicyConfig {
            allowed_actions: vec!["lock_force_release".to_string()],
            ..Default::default()
        };
        let _guard = enter_identity_scope(AgentIdentity {
            agent_id: "ops-agent".to_string(),
            principal: "ops".to_string(),
            client: "web".to_string(),
            session_id: "policy-appr-e2e".to_string(),
        });

        let req_blocked = post_json(
            "/api/v1/locks/release",
            serde_json::json!({ "lock_id": "lock-e2e-appr-1", "force": true }),
            Some("ops-secret-token"),
        );
        let resp_blocked = crate::web::locks_api::handle_lock_release_with_policy(
            &req_blocked,
            storage.as_ref(),
            &configured,
            &policy,
        );
        assert_eq!(resp_blocked.status, StatusCode::FORBIDDEN);

        let req_issue = post_json(
            "/api/v1/policy/approve",
            serde_json::json!({
                "action": "lock_force_release",
                "target": "lock-e2e-appr-1",
                "issued_by": "human:admin",
                "ttl_secs": 120
            }),
            Some("ops-secret-token"),
        );
        let resp_issue = handle_policy_approve(&req_issue, storage.as_ref(), &configured);
        assert_eq!(resp_issue.status, StatusCode::OK);
        let issue_json: serde_json::Value =
            serde_json::from_slice(&resp_issue.body).expect("issue json");
        let issued_tok = issue_json["data"]["approval_token"]
            .as_str()
            .expect("approval_token present");
        assert!(issued_tok.starts_with("ab_appr_"));
        assert_eq!(issue_json["data"]["ticket"]["issued_by"], "human:admin");

        let req_retry = post_json(
            "/api/v1/locks/release",
            serde_json::json!({
                "lock_id": "lock-e2e-appr-1",
                "force": true,
                "approval_token": issued_tok
            }),
            Some("ops-secret-token"),
        );
        let resp_retry = crate::web::locks_api::handle_lock_release_with_policy(
            &req_retry,
            storage.as_ref(),
            &configured,
            &policy,
        );
        assert_eq!(resp_retry.status, StatusCode::OK);
        assert!(storage
            .get_coordination_lock("file", "/tmp/appr-loop.rs")
            .expect("get lock")
            .is_none());

        let resp_replay = crate::web::locks_api::handle_lock_release_with_policy(
            &req_retry,
            storage.as_ref(),
            &configured,
            &policy,
        );
        assert_eq!(resp_replay.status, StatusCode::FORBIDDEN);

        let canonical_events =
            crate::storage::canonical::load_canonical_audit_events(storage.as_ref())
                .expect("canonical audit events");
        let policy_ev = canonical_events
            .iter()
            .find(|e| e.audit_record.category == "policy")
            .expect("canonical policy approval event");
        assert_eq!(
            policy_ev.action_envelope.as_ref().map(|a| a.capability.as_str()),
            Some("audit.in_agent.policy")
        );
        assert!(
            !policy_ev
                .audit_record
                .before_after_delta
                .to_string()
                .contains(issued_tok),
            "plaintext approval_token must not appear in canonical audit delta"
        );
    }

    #[test]
    fn test_audit_outbox_flush_replays_pending_intent_via_web_endpoint() {
        let storage = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
        storage.init().expect("init");
        let tmp = tempfile::tempdir().expect("tempdir");
        let outbox = tmp.path().join("audit-outbox.jsonl");

        let trace_id = "trace-web-outbox-flush-1";
        let envelope =
            agent_body_sdk::ActionEnvelope::new(trace_id, "web:locks:lock_force_release");
        let now = chrono::Utc::now().to_rfc3339();
        let intent_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("web", "locks", "lock_force_release")
                .with_trace(trace_id)
                .with_target("lock_id", "lock-outbox-1")
                .with_outcome("intent")
                .with_action(envelope.clone()),
        );
        crate::storage::canonical::record_audit_intent(storage.as_ref(), &intent_rec, &envelope)
            .expect("record intent");
        assert_eq!(
            crate::storage::canonical::pending_audit_intents(storage.as_ref(), 10)
                .expect("pending before")
                .len(),
            1
        );

        let comp_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("web", "locks", "lock_force_release")
                .with_trace(trace_id)
                .with_target("lock_id", "lock-outbox-1")
                .with_outcome("success")
                .with_action(envelope.clone()),
        );
        let spilled = crate::storage::canonical::AuditOutboxEntry {
            record: comp_rec,
            action: envelope,
            failed_at: now,
            last_error: "simulated transient db lock".to_string(),
        };
        std::fs::write(
            &outbox,
            format!("{}\n", serde_json::to_string(&spilled).expect("json")),
        )
        .expect("write spilled outbox");

        // P0-08: HTTP 客户端传入任意 path 必须被 400 拒绝且绝不触碰目标文件
        let req_custom = post_json(
            "/api/v1/audit/outbox/flush",
            serde_json::json!({ "path": outbox.to_string_lossy() }),
            None,
        );
        let resp_custom = handle_audit_outbox_flush(&req_custom, storage.as_ref());
        assert_eq!(resp_custom.status, StatusCode::BAD_REQUEST);
        assert!(outbox.exists(), "custom path rejected over HTTP must not delete target file");

        // 服务端内部指定托管 outbox 路径回放成功
        let resp = handle_audit_outbox_flush_at(storage.as_ref(), &outbox);
        assert_eq!(resp.status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_slice(&resp.body).expect("resp json");
        assert_eq!(json["data"]["flushed"], 1);
        assert_eq!(json["data"]["remaining_pending_intents"], 0);
        assert!(!outbox.exists());
    }

    #[test]
    fn test_hooks_cross_session_digests_endpoint_filters_and_rejects_arbitrary_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ws = tmp.path().join("demo_ws");
        std::fs::create_dir_all(ws.join(".git")).expect("mkdir .git");
        let doc = ws.join("ARCH.md");
        let mut content = String::from("# Architecture\n\nShared digest body.\n");
        for i in 1..=520 {
            content.push_str(&format!(
                "Line {i:03}: Realistic cross-session digest observability line payload.\n"
            ));
        }
        std::fs::write(&doc, content).expect("write doc");

        let store = crate::hooks::ReadLedgerStore::with_dir(tmp.path().join("ledger"));
        let policy = crate::hooks::TokenGuardPolicy::default();
        let args = serde_json::json!({ "Path": doc });
        let _w = store.evaluate_pre_read_for_client(
            &crate::hooks::ReadLedgerRequest {
                conversation_id: "c-claude",
                agent_id: None,
                transcript_path: None,
                cwd: None,
                step_idx: 1,
                args: &args,
                upstream_overwrite: None,
                policy: &policy,
            },
            crate::hooks::BridgeClient::Claude,
        );
        let _r = store.evaluate_pre_read_for_client(
            &crate::hooks::ReadLedgerRequest {
                conversation_id: "c-agy",
                agent_id: None,
                transcript_path: None,
                cwd: None,
                step_idx: 1,
                args: &args,
                upstream_overwrite: None,
                policy: &policy,
            },
            crate::hooks::BridgeClient::Agy,
        );

        let make_get = |params: Vec<(&str, &str)>| HttpRequest {
            method: Method::Get,
            path: "/api/v1/hooks/read-ledger/cross-session".to_string(),
            raw_query: String::new(),
            query_params: params
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            headers: std::collections::HashMap::new(),
            body: Vec::new(),
        };

        // Arbitrary path must be rejected
        let bad = handle_hooks_cross_session_digests_at(
            &make_get(vec![("path", "/etc/passwd")]),
            &store,
        );
        assert_eq!(bad.status, StatusCode::BAD_REQUEST);

        // antigravity normalizes to agy
        let ok = handle_hooks_cross_session_digests_at(
            &make_get(vec![
                ("client", "antigravity"),
                ("status", "fresh"),
                ("workspace", "demo_ws"),
                ("limit", "10"),
            ]),
            &store,
        );
        assert_eq!(ok.status, StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(&ok.body).expect("json");
        assert_eq!(body["max_entries"], 256);
        assert_eq!(body["total_entries"], 1);
        assert_eq!(body["multi_client_shared_entries"], 1);
        assert_eq!(body["cross_client_reuse_hits"], 1);
        assert_eq!(body["stale_by_reason"]["modified_on_disk"], 0);
        assert_eq!(body["stale_by_reason"]["missing_on_disk"], 0);
        assert_eq!(body["stale_by_reason"]["ttl_expired"], 0);
        assert_eq!(body["filtered_entries"], 1);
        assert_eq!(body["entries"].as_array().expect("entries").len(), 1);

        // stale filter excludes fresh entry
        let stale = handle_hooks_cross_session_digests_at(
            &make_get(vec![("status", "stale")]),
            &store,
        );
        assert_eq!(stale.status, StatusCode::OK);
        let stale_body: serde_json::Value = serde_json::from_slice(&stale.body).expect("json");
        assert_eq!(stale_body["filtered_entries"], 0);
        assert_eq!(stale_body["entries"].as_array().expect("entries").len(), 0);
    }

    #[test]
    fn test_hooks_cross_session_digests_prune_auth_and_stale_eviction() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ws = tmp.path().join("prune_ws");
        std::fs::create_dir_all(ws.join(".git")).expect("mkdir .git");
        let make_doc = |name: &str| {
            let p = ws.join(name);
            let mut body = String::from("# Doc\n");
            for i in 1..=520 {
                body.push_str(&format!("Line {i:03}: Realistic prune test line content with extra padding payload.\n"));
            }
            std::fs::write(&p, body).expect("write doc");
            p
        };
        let fresh = make_doc("fresh.md");
        let stale = make_doc("stale.md");
        let store = crate::hooks::ReadLedgerStore::with_dir(tmp.path().join("ledger"));
        let policy = crate::hooks::TokenGuardPolicy::default();
        for p in [&fresh, &stale] {
            let args = serde_json::json!({ "Path": p });
            let _ = store.evaluate_pre_read_for_client(
                &crate::hooks::ReadLedgerRequest {
                    conversation_id: "c-prune",
                    agent_id: None,
                    transcript_path: None,
                    cwd: None,
                    step_idx: 1,
                    args: &args,
                    upstream_overwrite: None,
                    policy: &policy,
                },
                crate::hooks::BridgeClient::Claude,
            );
        }
        std::fs::remove_file(&stale).expect("remove stale doc");

        let make_post = |auth: Option<&str>, json_body: serde_json::Value| {
            let mut headers = std::collections::HashMap::new();
            if let Some(a) = auth {
                headers.insert("authorization".to_string(), a.to_string());
            }
            HttpRequest {
                method: Method::Post,
                path: "/api/v1/hooks/read-ledger/cross-session/prune".to_string(),
                raw_query: String::new(),
                query_params: std::collections::HashMap::new(),
                headers,
                body: serde_json::to_vec(&json_body).expect("serialize body"),
            }
        };

        // 1. Unconfigured auth_token -> 403
        let r_unconf = handle_hooks_cross_session_digests_prune_at(
            &make_post(Some("Bearer tok"), serde_json::json!({"dry_run": true})),
            &store,
            &None,
        );
        assert_eq!(r_unconf.status, StatusCode::FORBIDDEN);

        let configured = Some("tok".to_string());
        // 2. Missing or invalid Bearer -> 401
        let r_missing = handle_hooks_cross_session_digests_prune_at(
            &make_post(None, serde_json::json!({"dry_run": true})),
            &store,
            &configured,
        );
        assert_eq!(r_missing.status, StatusCode::UNAUTHORIZED);
        let r_wrong = handle_hooks_cross_session_digests_prune_at(
            &make_post(Some("Bearer wrong"), serde_json::json!({"dry_run": true})),
            &store,
            &configured,
        );
        assert_eq!(r_wrong.status, StatusCode::UNAUTHORIZED);

        // 3. Arbitrary path rejected -> 400
        let r_bad_path = handle_hooks_cross_session_digests_prune_at(
            &make_post(
                Some("Bearer tok"),
                serde_json::json!({"path": "/etc/passwd", "dry_run": true}),
            ),
            &store,
            &configured,
        );
        assert_eq!(r_bad_path.status, StatusCode::BAD_REQUEST);

        // 4. dry_run reports 1 stale entry without mutating disk
        let r_dry = handle_hooks_cross_session_digests_prune_at(
            &make_post(Some("Bearer tok"), serde_json::json!({"dry_run": true})),
            &store,
            &configured,
        );
        assert_eq!(r_dry.status, StatusCode::OK);
        let dry_val: serde_json::Value = serde_json::from_slice(&r_dry.body).expect("json");
        assert_eq!(dry_val["code"], 200);
        assert_eq!(dry_val["data"]["dry_run"], true);
        assert_eq!(dry_val["data"]["removed_entries"], 1);
        assert_eq!(dry_val["data"]["removed_by_reason"]["missing_on_disk"], 1);
        assert_eq!(dry_val["data"]["remaining_entries"], 1);
        assert_eq!(store.inspect_cross_session().total_entries, 2);

        // 4b. Verify GET status=missing_on_disk filters accurately and invalid prune reason -> 400
        let get_miss = handle_hooks_cross_session_digests_at(
            &HttpRequest {
                method: Method::Get,
                path: "/api/v1/hooks/read-ledger/cross-session".to_string(),
                raw_query: String::new(),
                query_params: [("status".to_string(), "missing_on_disk".to_string())]
                    .into_iter()
                    .collect(),
                headers: std::collections::HashMap::new(),
                body: Vec::new(),
            },
            &store,
        );
        assert_eq!(get_miss.status, StatusCode::OK);
        let miss_val: serde_json::Value = serde_json::from_slice(&get_miss.body).expect("json");
        assert_eq!(miss_val["filtered_entries"], 1);
        assert_eq!(miss_val["stale_by_reason"]["missing_on_disk"], 1);

        let r_bad_reason = handle_hooks_cross_session_digests_prune_at(
            &make_post(
                Some("Bearer tok"),
                serde_json::json!({"dry_run": true, "reason": "bogus"}),
            ),
            &store,
            &configured,
        );
        assert_eq!(r_bad_reason.status, StatusCode::BAD_REQUEST);

        // 5. dry_run=false removes only stale entry and preserves fresh entry
        let r_real = handle_hooks_cross_session_digests_prune_at(
            &make_post(Some("Bearer tok"), serde_json::json!({"dry_run": false})),
            &store,
            &configured,
        );
        assert_eq!(r_real.status, StatusCode::OK);
        let real_val: serde_json::Value = serde_json::from_slice(&r_real.body).expect("json");
        assert_eq!(real_val["code"], 200);
        assert_eq!(real_val["data"]["dry_run"], false);
        assert_eq!(real_val["data"]["removed_entries"], 1);
        assert_eq!(real_val["data"]["removed_by_reason"]["missing_on_disk"], 1);
        assert_eq!(real_val["data"]["remaining_entries"], 1);
        let after = store.inspect_cross_session();
        assert_eq!(after.total_entries, 1);
        assert_eq!(after.fresh_entries, 1);
        assert_eq!(after.stale_entries, 0);
        assert!(after.entries[0].path.ends_with("fresh.md"));
    }

    #[test]
    fn test_audit_chain_verify_default_and_reconcile_projection() {
        use crate::audit::{AuditEventInput, AuditLogger};
        use crate::storage::Storage;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let provider = storage.provider();
        let tmp = tempfile::tempdir().expect("tempdir");
        let ledger_path = tmp.path().join("audit_chain.jsonl");

        for i in 0..3 {
            let input = AuditEventInput::in_agent("web", "asset_op", format!("verify_{i}"))
                .with_session("sess-audit-chain-verify")
                .with_target("file", format!("/tmp/verify-{i}.rs"))
                .with_outcome("success")
                .with_delta(serde_json::json!({ "idx": i }))
                .with_elapsed_us(5 + i as i64);
            AuditLogger::record(&storage, input)
                .expect("record audit")
                .expect("emitted");
        }

        let make_get = |params: Vec<(&str, &str)>| HttpRequest {
            method: Method::Get,
            path: "/api/v1/audit/chain/verify".to_string(),
            raw_query: String::new(),
            query_params: params
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            headers: HashMap::new(),
            body: Vec::new(),
        };

        // 1. Default mode preserves original flat VerifyReport schema exactly;
        //    under G2-P1c a missing ledger fails closed (ok=false) instead of reporting ok=true.
        let resp_default =
            handle_audit_chain_verify_at(&make_get(vec![]), provider.clone(), &ledger_path);
        assert_eq!(resp_default.status, StatusCode::OK);
        let default_val: serde_json::Value =
            serde_json::from_slice(&resp_default.body).expect("default json");
        assert_eq!(default_val["ok"], false);
        assert_eq!(default_val["total"], 0);
        assert!(default_val.get("signed").is_some());
        assert!(default_val.get("reason").is_some());
        assert!(default_val.get("chain").is_none());
        assert!(default_val.get("canonical_projection").is_none());

        // 2. reconcile_projection=1 in sync after rebuilding chain projection from canonical events
        let canonical_records: Vec<_> =
            crate::storage::canonical::load_canonical_audit_events(provider.as_ref())
                .expect("load canonical")
                .into_iter()
                .map(|payload| payload.audit_record)
                .collect();
        crate::audit::chain_projection::rebuild(&ledger_path, &canonical_records)
            .expect("rebuild chain projection");
        let resp_sync = handle_audit_chain_verify_at(
            &make_get(vec![("reconcile_projection", "1")]),
            provider.clone(),
            &ledger_path,
        );
        assert_eq!(resp_sync.status, StatusCode::OK);
        let sync_val: serde_json::Value =
            serde_json::from_slice(&resp_sync.body).expect("sync json");
        assert_eq!(sync_val["ok"], true);
        assert_eq!(sync_val["chain"]["ok"], true);
        assert_eq!(sync_val["canonical_projection"]["in_sync"], true);
        assert_eq!(sync_val["canonical_projection"]["canonical_count"], 3);
        assert_eq!(sync_val["canonical_projection"]["projection_count"], 3);
        assert_eq!(sync_val["chain_coverage"]["in_sync"], true);

        // 3. reconcile_projection=true with limit=2 trims both sides symmetrically
        let resp_lim = handle_audit_chain_verify_at(
            &make_get(vec![("reconcile_projection", "true"), ("limit", "2")]),
            provider.clone(),
            &ledger_path,
        );
        assert_eq!(resp_lim.status, StatusCode::OK);
        let lim_val: serde_json::Value =
            serde_json::from_slice(&resp_lim.body).expect("limit json");
        assert_eq!(lim_val["ok"], true);
        assert_eq!(lim_val["canonical_projection"]["in_sync"], true);
        assert_eq!(lim_val["canonical_projection"]["canonical_count"], 2);
        assert_eq!(lim_val["canonical_projection"]["projection_count"], 2);

        // 4. Projection-only drift makes top-level ok=false while chain.ok remains true
        let extra_rec = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("web", "asset_op", "drift_only")
                .with_session("sess-audit-chain-verify")
                .with_target("file", "/tmp/drift.rs")
                .with_outcome("success"),
        );
        provider
            .insert_audit_event(&extra_rec)
            .expect("insert projection-only event");
        let resp_drift = handle_audit_chain_verify_at(
            &make_get(vec![("reconcile_projection", "yes"), ("limit", "0")]),
            provider.clone(),
            &ledger_path,
        );
        assert_eq!(resp_drift.status, StatusCode::OK);
        let drift_val: serde_json::Value =
            serde_json::from_slice(&resp_drift.body).expect("drift json");
        assert_eq!(drift_val["ok"], false);
        assert_eq!(drift_val["chain"]["ok"], true);
        assert_eq!(drift_val["canonical_projection"]["in_sync"], false);
        assert_eq!(drift_val["canonical_projection"]["missing_in_canonical"], 1);

        // 5. Truncated chain file keeps chain.ok=true but chain_coverage.in_sync=false => ok=false
        let lines: Vec<String> = std::fs::read_to_string(&ledger_path)
            .expect("read ledger")
            .lines()
            .take(1)
            .map(str::to_string)
            .collect();
        std::fs::write(&ledger_path, format!("{}\n", lines.join("\n"))).expect("truncate ledger");
        let resp_cov = handle_audit_chain_verify_at(
            &make_get(vec![("reconcile_projection", "1"), ("limit", "0")]),
            provider.clone(),
            &ledger_path,
        );
        assert_eq!(resp_cov.status, StatusCode::OK);
        let cov_val: serde_json::Value =
            serde_json::from_slice(&resp_cov.body).expect("cov json");
        assert_eq!(cov_val["chain"]["ok"], true);
        assert_eq!(cov_val["chain_coverage"]["in_sync"], false);
        assert_eq!(cov_val["ok"], false);
    }
}
