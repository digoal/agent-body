//! Digital Employee Wave 3 只读运维观测端点 (`/api/v1/body/{undo,taint,tasks,feature-scorecard}`)

use std::sync::Arc;

use serde_json::json;

use crate::config::Config;
use crate::coordination::task_claim::AtomicTaskClaimRegistry;
use crate::feedback::feature_scorecard::FeatureVerdictCounts;
use crate::feedback::product_evolution::ProductEvolutionEngine;
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

use super::query_str;

/// GET /api/v1/body/undo?session_id=&path=&limit=20 —— 只读列出写前自动微快照
pub fn handle_body_undo(req: &HttpRequest) -> HttpResponse {
    let cfg = Config::load_effective_or_default();
    let session_id = req
        .query_params
        .get("session_id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let path = req
        .query_params
        .get("path")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let limit = query_str(req, "limit", "20")
        .parse::<usize>()
        .unwrap_or(20)
        .clamp(1, 200);
    match crate::hooks::undo_checkpoint::list_snapshots(&cfg, session_id, path, limit) {
        Ok(val) => WebResponse::success(val),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// GET /api/v1/body/taint?session_id= —— 只读查看 CaMeL 会话污点状态
pub fn handle_body_taint(req: &HttpRequest) -> HttpResponse {
    let cfg = Config::load_effective_or_default();
    let session_id = req
        .query_params
        .get("session_id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    match crate::hooks::session_taint::inspect_taint_status(&cfg, session_id) {
        Ok(val) => WebResponse::success(val),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// GET /api/v1/body/tasks —— 只读列出当前活跃的多 Agent 协同任务认领
pub fn handle_body_tasks(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Arc::new(Storage::new(storage));
    match AtomicTaskClaimRegistry::open_persistent(st) {
        Ok(reg) => {
            let tasks = reg.list_active();
            WebResponse::success(json!({ "count": tasks.len(), "tasks": tasks }))
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// GET /api/v1/body/feature-scorecard?window=7d&history=10 —— 只读返回 26 项反纸上谈兵特征记分卡与慢漂移
pub fn handle_body_feature_scorecard(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let window = query_str(req, "window", "7d");
    let history = query_str(req, "history", "10")
        .parse::<usize>()
        .unwrap_or(10)
        .clamp(1, 100);
    let st = Storage::new(storage);
    let report = ProductEvolutionEngine::evaluate(&st, &window, history);
    let verdict_counts = FeatureVerdictCounts::from_scorecards(&report.feature_scorecards);
    let total_features = report.feature_scorecards.len();
    let active_features = total_features.saturating_sub(verdict_counts.uninstrumented);
    let activation_rate = if total_features == 0 {
        0.0
    } else {
        active_features as f64 / total_features as f64
    };
    WebResponse::success(json!({
        "window": report.window,
        "generated_at": report.generated_at,
        "total_features": total_features,
        "active_features": active_features,
        "activation_rate": activation_rate,
        "verdict_counts": verdict_counts,
        "feature_scorecards": report.feature_scorecards,
        "failure_taxonomy_summary": report.failure_taxonomy_summary,
        "slow_drift_alerts": report.slow_drift_alerts,
    }))
}
