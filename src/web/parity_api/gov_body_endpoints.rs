use super::{query_str};
use std::sync::Arc;
use serde::Deserialize;
use crate::config::Config;
use crate::mesh::MeshClient;
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

pub fn handle_feedback_list(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let result = match crate::feedback::FeedbackEngine::find_existing_feedback_path() {
        Some(fb_path) => crate::feedback::FeedbackEngine::list_items(&fb_path)
            .map(|items| (fb_path.to_string_lossy().to_string(), items)),
        None => crate::feedback::FeedbackEngine::list_items_from_storage(&Storage::new(storage), 200)
            .map(|items| ("storage:audit_events".to_string(), items)),
    };
    match result {
        Ok((path_label, items)) => WebResponse::success(serde_json::json!({
            "path": path_label,
            "count": items.len(),
            "items": items,
        })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub struct FeedbackActionBody {
    pub action: Option<String>,
    pub category: Option<String>,
    pub priority: Option<String>,
    pub title: Option<String>,
    pub evidence: Option<String>,
    pub target: Option<String>,
    pub auto_heal: Option<bool>,
    pub auto_feedback: Option<bool>,
}

pub fn handle_feedback_post(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: FeedbackActionBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let fb_opt = crate::feedback::FeedbackEngine::find_existing_feedback_path();
    let action = body.action.as_deref().unwrap_or("sync");
    match action {
        "add" => {
            let cat = body.category.as_deref().unwrap_or("CON");
            let prio = body.priority.as_deref().unwrap_or("P1");
            let title = body.title.as_deref().unwrap_or("");
            let evidence = body.evidence.as_deref().unwrap_or("");
            let target = body.target.as_deref().unwrap_or("");
            let res = match fb_opt.as_deref() {
                Some(fb_path) => {
                    crate::feedback::FeedbackEngine::add_item(fb_path, cat, prio, title, evidence, target)
                }
                None => {
                    let st = Storage::new(storage.clone());
                    crate::feedback::FeedbackEngine::record_item_to_storage(
                        &st, cat, prio, title, evidence, target,
                    )
                }
            };
            match res {
                Ok(item) => {
                    crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.as_ref(),
                        "web",
                        "body_feedback",
                        &item.title,
                        t0.elapsed().as_micros() as i64,
                    );
                    WebResponse::success(item)
                }
                Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
            }
        }
        "reconcile" => {
            let st = Storage::new(storage.clone());
            match crate::feedback::probes::FreshnessReconciler::reconcile(&st) {
                Ok(rep) => WebResponse::success(rep),
                Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
        "probes" => {
            let st = Storage::new(storage.clone());
            let auto_heal = body.auto_heal.unwrap_or(true);
            let auto_feedback = body.auto_feedback.unwrap_or(false);
            let probe_fb_path =
                fb_opt.unwrap_or_else(crate::feedback::FeedbackEngine::default_feedback_path);
            match crate::feedback::probes::SelfEvolutionProbeEngine::run_probes(
                &st,
                &probe_fb_path,
                auto_heal,
                auto_feedback,
            ) {
                Ok(rep) => WebResponse::success(rep),
                Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
        _ => {
            let res = match fb_opt.as_deref() {
                Some(fb_path) => {
                    let st = Storage::new(storage.clone());
                    crate::feedback::FeedbackEngine::sync_verified_to_memories(fb_path, &st)
                }
                None => Ok(0),
            };
            match res {
                Ok(added) => {
                    crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.as_ref(),
                        "web",
                        "body_feedback",
                        &format!("synced {} items", added),
                        t0.elapsed().as_micros() as i64,
                    );
                    WebResponse::success(serde_json::json!({ "synced_to_memories": added }))
                }
                Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
    }
}

/// 处理 GET /api/v1/audit/events
pub fn handle_audit_query(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    let filter = crate::storage::models::AuditQueryFilter {
        domain: req.query_params.get("domain").filter(|s| !s.is_empty()).cloned(),
        actor_kind: req.query_params.get("actor_kind").filter(|s| !s.is_empty()).cloned(),
        category: req.query_params.get("category").filter(|s| !s.is_empty()).cloned(),
        action: req.query_params.get("action").filter(|s| !s.is_empty()).cloned(),
        outcome: req.query_params.get("outcome").filter(|s| !s.is_empty()).cloned(),
        trace_id: req.query_params.get("trace_id").filter(|s| !s.is_empty()).cloned(),
        session_id: req.query_params.get("session_id").filter(|s| !s.is_empty()).cloned(),
        target_contains: req.query_params.get("target").filter(|s| !s.is_empty()).cloned(),
        window: Some(
            req.query_params
                .get("window")
                .cloned()
                .unwrap_or_else(|| "7d".to_string()),
        ),
        limit: req
            .query_params
            .get("limit")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(50),
    };
    match st.query_audit_events(&filter) {
        Ok(events) => WebResponse::success(serde_json::json!({
            "count": events.len(),
            "events": events,
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Audit query failed: {}", e),
        ),
    }
}

/// 处理 GET /api/v1/audit/summary
pub fn handle_audit_summary(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    use crate::storage::duckdb_analytics::{AnalyticsProvider, DuckDbAnalyticsEngine};
    let window = req
        .query_params
        .get("window")
        .map(|s| s.as_str())
        .unwrap_or("7d");
    let days = req
        .query_params
        .get("days")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(7);
    let st = Storage::new(storage.clone());
    match st.audit_domain_summary(window) {
        Ok(summary) => {
            let olap = DuckDbAnalyticsEngine::from_synced_audit_events(storage)
                .and_then(|eng| eng.audit_analytics_summary(days))
                .ok();
            WebResponse::success(serde_json::json!({
                "summary": summary,
                "olap": olap,
            }))
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Audit summary failed: {}", e),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct AuditEvolveBody {
    pub auto_feedback: Option<bool>,
    pub min_hits: Option<usize>,
}

/// 处理 POST /api/v1/audit/evolve
pub fn handle_audit_evolve(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: AuditEvolveBody = match super::parse_optional_json_or(req, || AuditEvolveBody {
        auto_feedback: Some(false),
        min_hits: Some(3),
    }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let st = Storage::new(storage);
    let fb_path = crate::feedback::FeedbackEngine::find_existing_feedback_path();
    match crate::audit::AuditEvolutionAnalyzer::run_evolution_cycle(
        &st,
        fb_path.as_deref(),
        body.auto_feedback.unwrap_or(false),
        body.min_hits.unwrap_or(3),
    ) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Audit evolution failed: {}", e),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct AuditExportBody {
    pub output_path: Option<String>,
}

/// 处理 POST /api/v1/audit/export
pub fn handle_audit_export(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    use crate::storage::duckdb_analytics::{AnalyticsProvider, DuckDbAnalyticsEngine};
    let body: AuditExportBody =
        match super::parse_optional_json_or(req, || AuditExportBody { output_path: None }) {
            Ok(b) => b,
            Err(resp) => return resp,
        };
    let default_out = Config::load_effective_or_default()
        .effective_temp_dir()
        .join("audit_events_export.csv")
        .to_string_lossy()
        .to_string();
    let out_path = body
        .output_path
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_out);
    match DuckDbAnalyticsEngine::from_synced_audit_events(storage)
        .and_then(|eng| eng.export_to_parquet("audit_events", &out_path))
    {
        Ok(exp) => WebResponse::success(exp),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &format!("Audit export failed: {}", e)),
    }
}

/* ─── Phase 44: Agent 本体中枢 (BodyManifest / Vitals / Envelope / Continuity / Peers) ─── */

pub fn handle_body_manifest(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    WebResponse::success(crate::body::BodyManifestEngine::build(&st))
}

pub fn handle_body_vitals(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    WebResponse::success(crate::body::HomeostasisVitalsEngine::assess(&st))
}

pub fn handle_body_envelope(req: &HttpRequest) -> HttpResponse {
    let act = query_str(req, "action", "");
    if !act.trim().is_empty() {
        let target = req.query_params.get("target").map(|s| s.as_str());
        let dry_run = query_str(req, "dry_run", "true") != "false";
        WebResponse::success(crate::body::AutonomyEnvelope::evaluate(&act, target, dry_run))
    } else {
        WebResponse::success(serde_json::json!({
            "matrix": crate::body::AutonomyEnvelope::policy_matrix(),
        }))
    }
}

pub fn handle_body_checkpoints(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    let status = req
        .query_params
        .get("status")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.as_str());
    let limit = query_str(req, "limit", "20").parse::<usize>().unwrap_or(20);
    match st.list_body_checkpoints(status, limit) {
        Ok(items) => WebResponse::success(serde_json::json!({
            "count": items.len(),
            "checkpoints": items,
        })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_body_peers() -> HttpResponse {
    let cfg = Config::load_or_default(None).unwrap_or_default();
    let client = MeshClient::new(&cfg.mesh, cfg.web.auth_token.clone());
    let results = client.query_peer_body_manifests();
    WebResponse::success(serde_json::json!({
        "configured_peers": client.peers(),
        "results": results,
    }))
}

/// 只读状态分支列表端点 (`GET /api/v1/body/branches`)：不接受客户端传入的文件系统路径。
/// 调用方应优先使用 `handle_body_branches_storage(&storage_facade)` 以保留 `Storage` 门面中的 SQLite 句柄，
/// 避免经 `Storage::new(Arc)` 丢失底层库路径并回退至宿主 `~/.agent-body`。
pub fn handle_body_branches(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    handle_body_branches_storage(&st)
}

/// 持有完整 `Storage` 门面的只读状态分支列表端点 (`GET /api/v1/body/branches`)。
pub fn handle_body_branches_storage(st: &Storage) -> HttpResponse {
    let data_dir = st
        .sqlite_provider()
        .and_then(|_| crate::body::capsule_lease::resolve_storage_data_dir(st));
    match data_dir {
        None => WebResponse::success(serde_json::json!({
            "supported": false,
            "branch_dir": serde_json::Value::Null,
            "total": 0,
            "active": 0,
            "expired": 0,
            "branches": [],
            "cli_hint": "agent-body body branches",
        })),
        Some(data_dir) => {
            let branch_dir = crate::storage::state_branch::default_branch_dir(&data_dir);
            let now = chrono::Utc::now().timestamp();
            match crate::storage::state_branch::StateBranchManager::list_branches(&branch_dir, now) {
                Ok(entries) => {
                    let active = entries
                        .iter()
                        .filter(|e| !e.expired && e.branch_db_exists)
                        .count();
                    let expired = entries.iter().filter(|e| e.expired).count();
                    WebResponse::success(serde_json::json!({
                        "supported": true,
                        "branch_dir": branch_dir,
                        "total": entries.len(),
                        "active": active,
                        "expired": expired,
                        "branches": entries,
                        "cli_hint": "agent-body body branches --restore <branch_id> --confirm",
                    }))
                }
                Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct BodyHandoffBody {
    pub from_brain: Option<String>,
    pub session_id: Option<String>,
    pub goal_summary: String,
    pub active_files: Option<Vec<String>>,
    pub verified_facts: Option<Vec<String>>,
    pub open_blockers: Option<Vec<String>>,
    pub next_step_hint: Option<String>,
    pub base_model_id: Option<String>,
    pub fast_weight_snapshot_id: Option<String>,
    pub active_locks: Option<Vec<String>>,
    pub token_budget: Option<usize>,
    pub workspace_root: Option<String>,
}

pub fn handle_body_handoff(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyHandoffBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    if body.goal_summary.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "goal_summary cannot be empty");
    }
    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    let tx_ep = crate::config::Config::load_effective_or_default()
        .build_tx_memory_provider(st.clone())
        .ok()
        .and_then(|p| p.current_tx_epoch().ok())
        .unwrap_or(0);
    match crate::body::ContinuityManager::save_capsule_with_fast_weight(
        &st,
        crate::body::ContinuityInput {
            from_brain: body.from_brain.unwrap_or_else(|| "web-console".to_string()),
            session_id: body.session_id.unwrap_or_else(|| "web-live".to_string()),
            goal_summary: body.goal_summary,
            active_files: body.active_files.unwrap_or_default(),
            active_locks: body.active_locks.unwrap_or_default(),
            verified_facts: body.verified_facts.unwrap_or_default(),
            open_blockers: body.open_blockers.unwrap_or_default(),
            next_step_hint: body.next_step_hint.unwrap_or_default(),
            token_budget: Some(body.token_budget.unwrap_or(300)),
            workspace_root: body.workspace_root,
        },
        tx_ep,
        body.base_model_id.as_deref(),
        body.fast_weight_snapshot_id.as_deref(),
    ) {
        Ok(cp) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_state",
                &cp.goal_summary,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(cp)
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub struct BodyResumeBody {
    pub by_brain: Option<String>,
    pub checkpoint_id: Option<String>,
    pub base_model_id: Option<String>,
}

pub fn handle_body_resume(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyResumeBody = match super::parse_optional_json_or(req, || BodyResumeBody {
        by_brain: None,
        checkpoint_id: None,
        base_model_id: None,
    }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    let by = body.by_brain.as_deref().unwrap_or("web-console");
    match crate::body::ContinuityManager::resume_for_brain(
        &st,
        by,
        body.checkpoint_id.as_deref(),
        body.base_model_id.as_deref(),
    ) {
        Ok(Some(outcome)) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_state",
                &outcome.brief_snippet,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(serde_json::json!({
                "resumed": true,
                "checkpoint": outcome.checkpoint,
                "attach_mode": outcome.attach_mode,
                "reason": outcome.reason,
                "brief_snippet": outcome.brief_snippet,
            }))
        }
        Ok(None) => WebResponse::success(serde_json::json!({
            "resumed": false,
            "checkpoint": serde_json::Value::Null,
        })),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub fn handle_body_heal(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    match crate::body::HomeostasisVitalsEngine::run_l1_autonomic_heal(&st) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}
