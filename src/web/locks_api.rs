use serde::{Deserialize, Serialize};
use crate::storage::StorageProvider;
use crate::storage::CoordinationLock;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};
use crate::web::api::WebResponse;

/// Web 展示的活跃锁数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockViewItem {
    pub lock_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub holder_agent: String,
    pub scope: String,
    pub acquired_at: String,
    pub expires_at: String,
    pub remaining_ttl_secs: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fencing_token: Option<u64>,
}

impl From<CoordinationLock> for LockViewItem {
    fn from(rec: CoordinationLock) -> Self {
        let remaining = if let Ok(expires) = chrono::DateTime::parse_from_rfc3339(&rec.expires_at) {
            let now = chrono::Utc::now();
            (expires.with_timezone(&chrono::Utc) - now).num_seconds().max(0)
        } else {
            0
        };
        let fencing_token = crate::coordination::CoordinationEngine::extract_fencing_token(&rec);

        Self {
            lock_id: rec.lock_id,
            resource_type: rec.resource_type,
            resource_id: rec.resource_id,
            holder_agent: rec.holder_agent,
            scope: rec.scope,
            acquired_at: rec.acquired_at,
            expires_at: rec.expires_at,
            remaining_ttl_secs: remaining,
            fencing_token,
        }
    }
}

/// 释放锁请求体（支持 lock_id 或 resource_type + resource_id 二选一，兼容 holder_agent / agent_id）
#[derive(Debug, Deserialize)]
pub struct ReleaseLockRequest {
    pub lock_id: Option<String>,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub agent_id: Option<String>,
    pub holder_agent: Option<String>,
    pub force: Option<bool>,
    #[serde(default)]
    pub approval_token: Option<String>,
    #[serde(default)]
    pub fencing_token: Option<u64>,
    #[serde(default)]
    pub session_id: Option<String>,
}

fn record_lock_audit_best_effort(
    storage: &dyn StorageProvider,
    input: crate::audit::AuditEventInput,
) {
    let action = input.action_envelope.clone();
    let rec = crate::audit::AuditLogger::build_sanitized_record(input);
    if let Err(err) =
        crate::storage::canonical::record_audit_event(storage, &rec, action.as_ref())
    {
        eprintln!("[LocksApi] 规范审计写入失败(已降级忽略): {}", err);
    }
    if let Err(err) = storage.insert_audit_event(&rec) {
        eprintln!("[LocksApi] 审计事件写入失败(已降级忽略): {}", err);
    }
    crate::audit::chain::append_best_effort(&rec);
}

/// 处理 GET /api/v1/locks
pub fn handle_locks_list(storage: &dyn StorageProvider) -> HttpResponse {
    match storage.list_coordination_locks(None) {
        Ok(locks) => {
            let items: Vec<LockViewItem> = locks.into_iter().map(LockViewItem::from).collect();
            WebResponse::success(items)
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &format!("Failed to list locks: {}", e)),
    }
}

/// 处理 GET /api/v1/locks/history (从 changes 表检索锁相关审计历史)
pub fn handle_locks_history(storage: &dyn StorageProvider) -> HttpResponse {
    match storage.list_changes(150) {
        Ok(changes) => {
            let lock_changes: Vec<_> = changes
                .into_iter()
                .filter(|c| {
                    let t = c.change_type.to_lowercase();
                    let target = c.target.to_lowercase();
                    t.contains("lock")
                        || t.contains("coordination")
                        || target.contains("lock:")
                        || target.contains("coordination")
                })
                .take(50)
                .collect();
            WebResponse::success(lock_changes)
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Failed to query locks history: {}", e),
        ),
    }
}

/// 处理 GET /api/v1/locks/wait-queue (Phase 17)
pub fn handle_locks_wait_queue(storage: &dyn StorageProvider) -> HttpResponse {
    match storage.list_lock_wait_queue(None, None) {
        Ok(items) => WebResponse::success(items),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &format!("Failed to list wait queue: {}", e)),
    }
}

/// 处理 GET /api/v1/locks/deadlocks (Phase 17)
pub fn handle_locks_deadlocks(storage: &dyn StorageProvider) -> HttpResponse {
    let locks = match storage.list_coordination_locks(None) {
        Ok(l) => l,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &format!("Failed to list locks: {}", e)),
    };
    let waits = match storage.list_lock_wait_queue(None, None) {
        Ok(w) => w,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &format!("Failed to list wait queue: {}", e)),
    };
    let report = crate::coordination::DeadlockDetector::detect(&locks, &waits, None);
    WebResponse::success(report)
}

/// 处理 POST /api/v1/locks/release
pub fn handle_lock_release(
    req: &HttpRequest,
    storage: &dyn StorageProvider,
    auth_token: &Option<String>,
) -> HttpResponse {
    let policy = crate::config::Config::load_effective_or_default().policy;
    handle_lock_release_with_policy(req, storage, auth_token, &policy)
}

pub(crate) fn handle_lock_release_with_policy(
    req: &HttpRequest,
    storage: &dyn StorageProvider,
    auth_token: &Option<String>,
    policy: &crate::body::PolicyConfig,
) -> HttpResponse {
    // 若配置了 auth_token，则使用常量时间比较校验请求头 Authorization
    if let Some(expected_token) = auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let auth_header = req.headers.get("authorization").cloned().unwrap_or_default();
        let token = auth_header.strip_prefix("Bearer ").unwrap_or(&auth_header);
        if !crate::mesh::auth::constant_time_eq(token, expected_token) {
            return WebResponse::error(StatusCode::UNAUTHORIZED, "Unauthorized: invalid auth token");
        }
    }

    let payload: ReleaseLockRequest = match req.json() {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON body: {}", e)),
    };

    let holder = payload
        .holder_agent
        .as_deref()
        .or(payload.agent_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let force = payload.force.unwrap_or(false);
    if force {
        let target_label = payload
            .lock_id
            .as_deref()
            .or(payload.resource_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let header_token = req
            .headers
            .get("x-approval-token")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let body_token = payload
            .approval_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let approval_token = header_token.or(body_token);

        let (decision, approved_by) = match crate::body::PolicyDecisionPoint::from_config(policy) {
            Ok(pdp) => pdp.evaluate_with_approval_token(
                "lock_force_release",
                target_label,
                false,
                approval_token,
                Some(storage),
            ),
            Err(err) => (
                crate::body::EnvelopeDecision {
                    action: "lock_force_release".to_string(),
                    target: target_label.unwrap_or_default().to_string(),
                    level: crate::body::AutonomyLevel::L3Forbidden,
                    level_code: crate::body::AutonomyLevel::L3Forbidden.as_str().to_string(),
                    allowed: false,
                    requires_confirmation: false,
                    reason: format!("invalid policy configuration: {err}"),
                },
                None,
            ),
        };
        if !decision.allowed {
            record_lock_audit_best_effort(
                storage,
                crate::audit::AuditEventInput::in_agent("web", "locks", "lock_force_release")
                    .with_target("lock_id", target_label.unwrap_or(""))
                    .with_outcome("blocked")
                    .with_delta(serde_json::json!({
                        "force": true,
                        "level": decision.level_code,
                        "reason": decision.reason,
                    })),
            );
            return WebResponse::error(
                StatusCode::FORBIDDEN,
                &format!("fail-closed: {}", decision.reason),
            );
        }

        let Some(lid) = payload
            .lock_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                "lock_id is required for force release",
            );
        };
        let trace_id = uuid::Uuid::new_v4().to_string();
        let envelope =
            agent_body_sdk::ActionEnvelope::new(trace_id.clone(), "web:locks:lock_force_release")
                .with_policy(agent_body_sdk::PolicyDecision::Allow)
                .with_autonomy(
                    agent_body_sdk::AutonomyLevel::L2Supervised,
                    agent_body_sdk::AopccMode::PessimisticLock,
                );
        let intent_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("web", "locks", "lock_force_release")
                .with_trace(&trace_id)
                .with_target("lock_id", lid)
                .with_outcome("intent")
                .with_action(envelope.clone())
                .with_delta(serde_json::json!({
                    "force": true,
                    "approved_by": approved_by,
                })),
        );
        if let Err(err) =
            crate::storage::canonical::record_audit_intent(storage, &intent_rec, &envelope)
        {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Force lock release fail-closed: 预写审计 intent 失败: {}", err),
            );
        }

        let res = storage.delete_coordination_lock(lid);
        let outcome = match &res {
            Ok(true) => "success",
            Ok(false) => "warn",
            Err(_) => "failed",
        };
        let completion_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("web", "locks", "lock_force_release")
                .with_trace(&trace_id)
                .with_target("lock_id", lid)
                .with_outcome(outcome)
                .with_action(envelope.clone())
                .with_delta(serde_json::json!({
                    "force": true,
                    "approved_by": approved_by,
                    "released": matches!(res, Ok(true)),
                    "error": res.as_ref().err().map(|e| e.to_string()),
                })),
        );
        if let Err(err) = crate::storage::canonical::record_audit_completion_with_outbox(
            storage,
            &completion_rec,
            &envelope,
            &crate::storage::canonical::default_audit_outbox_path(),
        ) {
            eprintln!("[LocksApi][WARN] 规范审计 completion/outbox 写入失败: {}", err);
        }
        if let Err(err) = storage.insert_audit_event(&completion_rec) {
            eprintln!("[LocksApi][WARN] 审计事件写入失败: {}", err);
        }
        crate::audit::chain::append_best_effort(&completion_rec);

        return match res {
            Ok(true) => WebResponse::success(serde_json::json!({
                "released": true,
                "lock_id": lid,
                "force": true
            })),
            Ok(false) => WebResponse::error(StatusCode::NOT_FOUND, "Lock not found"),
            Err(e) => WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Failed to force release lock: {}", e),
            ),
        };
    }

    let lock_opt = if let Some(lid) = payload
        .lock_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match storage.list_coordination_locks(None) {
            Ok(locks) => locks.into_iter().find(|l| l.lock_id == lid),
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Error checking lock: {}", e),
                )
            }
        }
    } else if let (Some(rt), Some(rid)) = (
        payload
            .resource_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        payload
            .resource_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let rt_enum = crate::coordination::ResourceType::from_str_loose(rt);
        let norm_id = crate::coordination::LockRegistry::normalize_resource_id(&rt_enum, rid);
        match storage.get_coordination_lock(rt_enum.as_str(), &norm_id) {
            Ok(l) => l,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Error checking lock: {}", e),
                )
            }
        }
    } else {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "Must provide lock_id or (resource_type + resource_id)",
        );
    };

    match lock_opt {
        Some(lock) => {
            let holder = match holder {
                Some(agent) => agent,
                None => {
                    return WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        "holder_agent is required for non-force release",
                    )
                }
            };
            if lock.holder_agent != holder {
                return WebResponse::error(
                    StatusCode::FORBIDDEN,
                    "Agent mismatch: lock held by another agent",
                );
            }
            let lock_session =
                crate::coordination::CoordinationEngine::extract_session_id(lock.metadata.as_ref());
            let req_session = payload
                .session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let active_tok =
                crate::coordination::CoordinationEngine::extract_fencing_token(&lock);
            let has_matching_fencing_tok = payload
                .fencing_token
                .is_some_and(|req_tok| active_tok == Some(req_tok));
            if let Some(ls) = lock_session {
                if req_session != Some(ls) && !has_matching_fencing_tok {
                    return WebResponse::error(
                        StatusCode::FORBIDDEN,
                        "Session mismatch: lock held by another session (provide matching session_id or fencing_token)",
                    );
                }
            }
            if let Some(req_tok) = payload.fencing_token {
                if active_tok != Some(req_tok) {
                    return WebResponse::error(
                        StatusCode::CONFLICT,
                        &format!(
                            "fencing_token mismatch: provided {}, active {:?}",
                            req_tok, active_tok
                        ),
                    );
                }
            }
            match storage.delete_coordination_lock_scoped(
                &lock.lock_id,
                holder,
                crate::storage::LockSessionScope::Any,
            ) {
                Ok(true) => WebResponse::success(serde_json::json!({
                    "released": true,
                    "lock_id": lock.lock_id,
                    "resource_type": lock.resource_type,
                    "resource_id": lock.resource_id,
                    "force": force
                })),
                Ok(false) => WebResponse::error(StatusCode::NOT_FOUND, "Failed to release lock"),
                Err(e) => WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Failed to delete lock: {}", e),
                ),
            }
        }
        None => WebResponse::error(StatusCode::NOT_FOUND, "Lock not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::{enter_identity_scope, issue_approval_token, AgentIdentity, PolicyConfig};
    use crate::storage::capabilities::{AuditStore, CoordinationStore};
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::web::http::Method;
    use std::collections::HashMap;

    fn post_release_req(body: serde_json::Value) -> HttpRequest {
        let mut headers = HashMap::new();
        headers.insert("content-type".to_string(), "application/json".to_string());
        HttpRequest {
            method: Method::Post,
            path: "/api/v1/locks/release".to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers,
            body: serde_json::to_vec(&body).expect("serialize req"),
        }
    }

    fn seed_lock(storage: &dyn StorageProvider, lock_id: &str, resource_id: &str) {
        let now = chrono::Utc::now().to_rfc3339();
        let exp = (chrono::Utc::now() + chrono::Duration::seconds(300)).to_rfc3339();
        storage
            .insert_coordination_lock(&crate::storage::models::CoordinationLock {
                lock_id: lock_id.to_string(),
                resource_type: "file".to_string(),
                resource_id: resource_id.to_string(),
                holder_agent: "holder-agent".to_string(),
                holder_pid: None,
                scope: "exclusive".to_string(),
                acquired_at: now,
                expires_at: exp,
                metadata: Some(serde_json::json!({"fencing_token": 1})),
            })
            .expect("seed lock");
    }

    #[test]
    fn test_force_release_denied_under_default_policy_and_audited() {
        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory");
        storage.init().expect("init");
        seed_lock(&storage, "lock-deny-1", "/tmp/demo-deny.rs");

        let _guard = enter_identity_scope(AgentIdentity {
            agent_id: "lock-tester".to_string(),
            principal: "ops".to_string(),
            client: "web".to_string(),
            session_id: "test-deny".to_string(),
        });
        let req = post_release_req(serde_json::json!({
            "lock_id": "lock-deny-1",
            "force": true
        }));
        let resp =
            handle_lock_release_with_policy(&req, &storage, &None, &PolicyConfig::default());
        assert_eq!(resp.status, StatusCode::FORBIDDEN);
        assert!(storage
            .get_coordination_lock("file", "/tmp/demo-deny.rs")
            .expect("get lock")
            .is_some());

        let audits = storage
            .query_audit_events(&crate::storage::models::AuditQueryFilter {
                domain: Some("IN_AGENT".to_string()),
                category: Some("locks".to_string()),
                outcome: Some("blocked".to_string()),
                limit: 10,
                ..Default::default()
            })
            .expect("query audit");
        assert!(audits.iter().any(|e| {
            e.action == "lock_force_release"
                && e.target_id == "lock-deny-1"
                && e.actor_id == "lock-tester"
        }));
    }

    #[test]
    fn test_force_release_requires_single_use_approval_token_and_records_write_ahead_audit() {
        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory");
        storage.init().expect("init");
        seed_lock(&storage, "lock-ok-1", "/tmp/demo-ok-1.rs");
        seed_lock(&storage, "lock-ok-2", "/tmp/demo-ok-2.rs");

        let policy = PolicyConfig {
            allowed_actions: vec!["lock_force_release".to_string()],
            ..Default::default()
        };
        let _guard = enter_identity_scope(AgentIdentity {
            agent_id: "lock-operator".to_string(),
            principal: "ops".to_string(),
            client: "web".to_string(),
            session_id: "test-ok".to_string(),
        });

        // 1. 仅有 confirm=true 无 approval_token 必须被拒绝
        let req_confirm = post_release_req(serde_json::json!({
            "lock_id": "lock-ok-1",
            "force": true,
            "confirm": true
        }));
        let resp_confirm = handle_lock_release_with_policy(&req_confirm, &storage, &None, &policy);
        assert_eq!(resp_confirm.status, StatusCode::FORBIDDEN);

        // 2. 签发一次性 approval_token 后执行放行并落盘 canonical intent + success
        let issued = issue_approval_token(
            &storage,
            "lock_force_release",
            Some("lock-ok-1"),
            "human:ops",
            120,
        )
        .expect("issue token");
        let req_approved = post_release_req(serde_json::json!({
            "lock_id": "lock-ok-1",
            "force": true,
            "approval_token": issued.token
        }));
        let resp_approved = handle_lock_release_with_policy(&req_approved, &storage, &None, &policy);
        assert_eq!(resp_approved.status, StatusCode::OK);
        assert!(storage
            .get_coordination_lock("file", "/tmp/demo-ok-1.rs")
            .expect("get lock 1")
            .is_none());

        let events = crate::storage::canonical::load_canonical_audit_events(&storage)
            .expect("load canonical audit events");
        let has_intent = events.iter().any(|p| {
            p.audit_record.outcome == "intent" && p.audit_record.target_id == "lock-ok-1"
        });
        let has_success = events.iter().any(|p| {
            p.audit_record.outcome == "success" && p.audit_record.target_id == "lock-ok-1"
        });
        assert!(has_intent && has_success);

        // 3. 重放同一 token 必须被拒绝
        let req_replay = post_release_req(serde_json::json!({
            "lock_id": "lock-ok-1",
            "force": true,
            "approval_token": issued.token
        }));
        let resp_replay = handle_lock_release_with_policy(&req_replay, &storage, &None, &policy);
        assert_eq!(resp_replay.status, StatusCode::FORBIDDEN);
    }

    #[test]
    fn test_lock_view_exposes_fencing_token_and_release_rejects_stale_token() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("open"));
        storage.init().expect("init");
        let engine = crate::coordination::CoordinationEngine::new(storage.clone());

        let (lock_id, normalized_resource_id, active_token) = match engine
            .try_acquire(&crate::coordination::LockRequest {
                resource_type: crate::coordination::ResourceType::File,
                resource_id: "/tmp/web-fencing-lock.rs".to_string(),
                scope: crate::coordination::LockScope::Exclusive,
                holder_agent: "web-holder".to_string(),
                holder_pid: None,
                ttl_seconds: 120,
                metadata: None,
            })
            .expect("acquire")
        {
            crate::coordination::LockResult::Granted {
                lock_id,
                resource_id,
                fencing_token,
                ..
            } => (lock_id, resource_id, fencing_token),
            other => panic!("expected granted, got {:?}", other),
        };

        // 1. LockViewItem 暴露 fencing_token
        let list_resp = handle_locks_list(storage.as_ref());
        assert_eq!(list_resp.status, StatusCode::OK);
        let list_json: serde_json::Value =
            serde_json::from_slice(&list_resp.body).expect("list json");
        assert_eq!(list_json["data"][0]["fencing_token"], active_token);

        // 2. 陈旧/错误的 fencing_token 返回 409 CONFLICT 且锁不被删除
        let stale_req = post_release_req(serde_json::json!({
            "lock_id": lock_id,
            "holder_agent": "web-holder",
            "fencing_token": active_token + 10
        }));
        let policy = PolicyConfig::default();
        let stale_resp =
            handle_lock_release_with_policy(&stale_req, storage.as_ref(), &None, &policy);
        assert_eq!(stale_resp.status, StatusCode::CONFLICT);
        assert!(storage
            .get_coordination_lock("file", &normalized_resource_id)
            .expect("lock still exists")
            .is_some());

        // 3. 匹配的 fencing_token 返回 200 OK 并释放锁
        let ok_req = post_release_req(serde_json::json!({
            "lock_id": lock_id,
            "holder_agent": "web-holder",
            "fencing_token": active_token
        }));
        let ok_resp = handle_lock_release_with_policy(&ok_req, storage.as_ref(), &None, &policy);
        assert_eq!(ok_resp.status, StatusCode::OK);
        assert!(storage
            .get_coordination_lock("file", &normalized_resource_id)
            .expect("lock released")
            .is_none());
    }
}
