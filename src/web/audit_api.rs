use std::sync::Arc;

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

pub(crate) fn handle_audit_chain_verify() -> HttpResponse {
    let Some(p) = crate::audit::chain::default_path() else {
        return api::WebResponse::error(StatusCode::BAD_REQUEST, "audit chain disabled");
    };
    match crate::audit::chain::verify(&p) {
        Ok(rep) => HttpResponse::json(StatusCode::OK, &rep),
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// 只读鹰眼端点：`/api/v1/eagle/session`, `/api/v1/eagle/agent`, `/api/v1/eagle/diagnose`,
/// `/api/v1/eagle/efficiency`（Phase 90 效能画像与浪费点归因）、
/// `/api/v1/eagle/contribution`（Phase 95 本体净贡献趋势）、
/// `/api/v1/eagle/roi`（Phase 96 本体净值账）、
/// `/api/v1/eagle/experiment`（Phase 97 随机化对照组）、
/// `/api/v1/eagle/mechanism`（Phase 98 机制级随机实验）
pub(crate) fn handle_eagle_endpoint(
    req: &HttpRequest,
    storage: &Arc<dyn StorageProvider>,
    kind: &str,
) -> HttpResponse {
    use crate::audit::eagle::{
        aggregate_agent, aggregate_session, collect_events, diagnose_events, EagleThresholds,
    };
    let path = req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let client = req.query_params.get("client").map(|s| s.trim()).filter(|s| !s.is_empty());
    let agent_id = req.query_params.get("agent_id").map(|s| s.trim()).filter(|s| !s.is_empty());
    let latest = req
        .query_params
        .get("latest")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(5)
        .clamp(1, 50);
    let window = req
        .query_params
        .get("window")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("30d");
    let st = crate::storage::Storage::new(storage.clone());

    // Phase 90: 效能画像走 DB 侧审计事件 + 有效性账本，不依赖 transcript
    if kind == "efficiency" {
        let top_n = req
            .query_params
            .get("top_n")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(10)
            .clamp(1, 100);
        return match crate::audit::eagle::efficiency::build_efficiency_profile_from_storage(
            storage.as_ref(),
            agent_id,
            window,
            top_n,
        ) {
            Ok(profile) => HttpResponse::json(StatusCode::OK, &profile),
            Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        };
    }

    // Phase 96: 本体净值账（本体自身开销 vs 本体收益）
    if kind == "roi" {
        let days = req
            .query_params
            .get("days")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(7)
            .clamp(1, crate::audit::eagle::roi::MAX_WINDOW_DAYS);
        let now_ts = chrono::Utc::now().timestamp();
        let report = crate::audit::eagle::roi::build_roi_from_storage(&st, days, now_ts);
        return HttpResponse::json(StatusCode::OK, &report);
    }

    // Phase 97: 随机化对照组（真随机 A/B 的因果效应 + 观察性 DiD 偏差校准）
    if kind == "experiment" {
        let days = req
            .query_params
            .get("days")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(7)
            .clamp(1, crate::audit::eagle::experiment::MAX_WINDOW_DAYS);
        let now_ts = chrono::Utc::now().timestamp();
        let report =
            crate::audit::eagle::experiment::build_experiment_from_storage(&st, days, now_ts);
        return HttpResponse::json(StatusCode::OK, &report);
    }

    // Phase 98: 机制级随机实验（本体节流机制的随机化因果节省 + 反事实偏差校准）
    if kind == "mechanism" {
        let days = req
            .query_params
            .get("days")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(7)
            .clamp(1, crate::audit::eagle::experiment::MAX_WINDOW_DAYS);
        let mech_raw = req
            .query_params
            .get("mechanism")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("guard");
        let Some(mech) = crate::hooks::mech_experiment::Mechanism::parse(mech_raw) else {
            return api::WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!(
                    "未知机制 `{}`（可选：guard / distill / read_ledger）",
                    mech_raw
                ),
            );
        };
        let now_ts = chrono::Utc::now().timestamp();
        let report = crate::audit::eagle::mechanism_experiment::build_report(
            mech,
            days,
            now_ts,
            &crate::hooks::mech_experiment::load_assignments(),
            &crate::hooks::mech_experiment::load_interventions(),
        );
        return HttpResponse::json(StatusCode::OK, &report);
    }

    // Phase 95: 本体净贡献趋势（DiD 归因按 UTC 日 / 按 Agent 的时间序列）
    if kind == "contribution" {
        let days = req
            .query_params
            .get("days")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(7)
            .clamp(1, crate::audit::eagle::contribution::MAX_WINDOW_DAYS);
        let now_ts = chrono::Utc::now().timestamp();
        let report = crate::audit::eagle::contribution::build_report_from_storage(
            &st,
            agent_id,
            days,
            now_ts,
        );
        return HttpResponse::json(StatusCode::OK, &report);
    }

    let st_opt = if path.is_some() || kind == "session" { None } else { Some(&st) };
    let lat = if kind == "session" && path.is_none() { 1 } else { latest };
    match collect_events(st_opt, path.as_deref(), client, agent_id, lat, Some(window)) {
        Ok((events, metas)) => {
            let th = EagleThresholds::default();
            match kind {
                "session" => HttpResponse::json(
                    StatusCode::OK,
                    &serde_json::json!({
                        "meta": metas,
                        "session": aggregate_session(&events, th.context_window_tokens),
                    }),
                ),
                "agent" => HttpResponse::json(StatusCode::OK, &aggregate_agent(&events, agent_id)),
                _ => HttpResponse::json(StatusCode::OK, &diagnose_events(&events, &th)),
            }
        }
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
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
    let path = req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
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
    let no_cache = req
        .query_params
        .get("no_cache")
        .map(|s| matches!(s.as_str(), "1" | "true"))
        .unwrap_or(false);

    let opts = crate::hooks::TokenAuditOptions {
        path,
        session,
        latest,
        compact_only,
        no_cache,
        json: true,
    };
    match crate::hooks::TokenAuditAnalyzer::default_host().audit(&opts, &policy) {
        Ok(batch) => HttpResponse::json(StatusCode::OK, &batch),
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
    let path = req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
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

    let opts = crate::hooks::ReplayBenchOptions {
        path,
        session,
        latest,
        compact_only,
        context_window,
        json: true,
    };
    let analyzer = crate::hooks::TokenAuditAnalyzer::default_host();
    match crate::hooks::ReplayBenchEngine::run(&analyzer, &opts, &policy) {
        Ok(batch) => HttpResponse::json(StatusCode::OK, &batch),
        Err(e) => api::WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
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

    match crate::body::issue_approval_token(
        storage,
        action,
        payload.target.as_deref(),
        issuer,
        ttl,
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
                })),
            );
            if let Err(err) = crate::storage::canonical::record_audit_event(storage, &rec, None) {
                eprintln!("[AuditApi][WARN] 审批签发规范审计写入失败: {}", err);
            }
            if let Err(err) = storage.insert_audit_event(&rec) {
                eprintln!("[AuditApi][WARN] 审批签发审计事件写入失败: {}", err);
            }
            crate::audit::chain::append_best_effort(&rec);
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
    let outbox_path = payload
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::storage::canonical::default_audit_outbox_path);
    match crate::storage::canonical::flush_audit_outbox(storage, &outbox_path) {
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

        let req = post_json(
            "/api/v1/audit/outbox/flush",
            serde_json::json!({ "path": outbox.to_string_lossy() }),
            None,
        );
        let resp = handle_audit_outbox_flush(&req, storage.as_ref());
        assert_eq!(resp.status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_slice(&resp.body).expect("resp json");
        assert_eq!(json["data"]["flushed"], 1);
        assert_eq!(json["data"]["remaining_pending_intents"], 0);
        assert!(!outbox.exists());
    }
}
