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
