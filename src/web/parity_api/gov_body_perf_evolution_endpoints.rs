use super::query_str;
use std::sync::Arc;
use serde::Deserialize;
use crate::config::Config;
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

#[derive(Debug, Deserialize, Default)]
pub struct BodyPerfSnapshotBody {
    pub label: Option<String>,
    pub set_baseline: Option<bool>,
}

pub fn handle_body_perf_snapshot(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyPerfSnapshotBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    let set_base = body.set_baseline.unwrap_or(false);
    match crate::body::BodyPerfEngine::capture_snapshot(&st, body.label.as_deref(), set_base) {
        Ok(snap) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_state",
                &snap.snapshot_id,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(snap)
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct BodyPerfReportBody {
    pub snap_a: Option<String>,
    pub snap_b: Option<String>,
    pub vs_baseline: Option<bool>,
}

fn render_body_perf_report_response(
    storage_ref: Arc<dyn StorageProvider>,
    rep_res: anyhow::Result<crate::body::PerfDiffReport>,
    t0: std::time::Instant,
) -> HttpResponse {
    match rep_res {
        Ok(rep) => {
            let (snapshots_meta, baseline_meta) =
                crate::body::BodyPerfEngine::list_snapshots_meta(storage_ref.as_ref());
            let reports_meta =
                crate::body::BodyPerfEngine::list_perf_reports_meta(storage_ref.as_ref());
            let snapshot_ids: Vec<String> =
                snapshots_meta.iter().map(|m| m.snapshot_id.clone()).collect();
            let baseline_id = baseline_meta.as_ref().map(|m| m.snapshot_id.clone());
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_state",
                &rep.markdown_summary,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(serde_json::json!({
                "report": rep,
                "snapshots": snapshot_ids,
                "snapshots_meta": snapshots_meta,
                "baseline_id": baseline_id,
                "baseline_meta": baseline_meta,
                "reports_meta": reports_meta,
            }))
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// GET /api/v1/body/perf/report (兼容 /api/v1/body/perf/awr) —— 严格只读（查询已保存历史报告或实时内存预览差分，零写库）
pub fn handle_body_perf_report(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let report_id = req
        .query_params
        .get("report_id")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty());
    let snap_a = req
        .query_params
        .get("snap_a")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty());
    let snap_b = req
        .query_params
        .get("snap_b")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty());
    let vs_baseline = req
        .query_params
        .get("vs_baseline")
        .map(|s| s != "false" && s != "0")
        .unwrap_or(true);
    let view_only = req
        .query_params
        .get("view_only")
        .map(|s| s == "true" || s == "1")
        .unwrap_or(false);

    let storage_ref = storage.clone();
    let st = Storage::new(storage);

    let rep_res = if let Some(rid) = report_id {
        crate::body::BodyPerfEngine::load_perf_report(storage_ref.as_ref(), rid)
            .ok_or_else(|| anyhow::anyhow!("未找到历史性能体检报告: {}", rid))
    } else if view_only {
        let existing_reports = crate::body::BodyPerfEngine::list_perf_reports_meta(storage_ref.as_ref());
        if let Some(first) = existing_reports.first() {
            crate::body::BodyPerfEngine::load_perf_report(storage_ref.as_ref(), &first.report_id)
                .ok_or_else(|| anyhow::anyhow!("加载最新历史性能体检报告失败"))
        } else {
            crate::body::BodyPerfEngine::generate_perf_report_with_options(
                &st,
                snap_a,
                snap_b,
                vs_baseline,
                false,
            )
        }
    } else {
        crate::body::BodyPerfEngine::generate_perf_report_with_options(
            &st,
            snap_a,
            snap_b,
            vs_baseline,
            false,
        )
    };

    render_body_perf_report_response(storage_ref, rep_res, t0)
}

/// POST /api/v1/body/perf/report (兼容 /api/v1/body/perf/awr) —— 生成并持久化保存性能体检差分报告（受 write auth 保护）
pub fn handle_body_perf_report_post(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyPerfReportBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let snap_a_q = req
        .query_params
        .get("snap_a")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty());
    let snap_b_q = req
        .query_params
        .get("snap_b")
        .map(|s| s.as_str())
        .filter(|s| !s.trim().is_empty());
    let snap_a = body
        .snap_a
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(snap_a_q);
    let snap_b = body
        .snap_b
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(snap_b_q);
    let vs_baseline = body.vs_baseline.unwrap_or_else(|| {
        req.query_params
            .get("vs_baseline")
            .map(|s| s != "false" && s != "0")
            .unwrap_or(true)
    });

    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    let rep_res = crate::body::BodyPerfEngine::generate_perf_report(&st, snap_a, snap_b, vs_baseline);
    render_body_perf_report_response(storage_ref, rep_res, t0)
}

pub fn handle_body_perf_tune(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    match crate::body::BodyPerfEngine::run_l1_auto_tune(&st) {
        Ok(rep) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_state",
                "perf_tune",
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(rep)
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct BodyPerfDeleteBody {
    pub kind: Option<String>,
    pub target_kind: Option<String>,
    pub id: Option<String>,
    pub target_id: Option<String>,
    pub report_id: Option<String>,
    pub snapshot_id: Option<String>,
}

/// POST/DELETE /api/v1/body/perf/delete —— 删除指定性能快照或历史诊断报告（受 write auth 保护）
pub fn handle_body_perf_delete(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyPerfDeleteBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let kind = body
        .target_kind
        .as_deref()
        .or(body.kind.as_deref())
        .or_else(|| req.query_params.get("kind").map(String::as_str))
        .unwrap_or("auto");
    let target_id = body
        .target_id
        .as_deref()
        .or(body.id.as_deref())
        .or(body.report_id.as_deref())
        .or(body.snapshot_id.as_deref())
        .or_else(|| req.query_params.get("id").map(String::as_str))
        .or_else(|| req.query_params.get("report_id").map(String::as_str))
        .or_else(|| req.query_params.get("snapshot_id").map(String::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let Some(tid) = target_id else {
        return WebResponse::error(
            StatusCode::BAD_REQUEST,
            "缺少待删除目标 id / target_id / report_id / snapshot_id",
        );
    };

    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    match crate::body::BodyPerfEngine::delete_perf_artifact(&st, kind, tid) {
        Ok(res) => {
            let (snapshots_meta, baseline_meta) =
                crate::body::BodyPerfEngine::list_snapshots_meta(storage_ref.as_ref());
            let reports_meta =
                crate::body::BodyPerfEngine::list_perf_reports_meta(storage_ref.as_ref());
            let out_str = serde_json::to_string(&res).unwrap_or_default();
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_state",
                &out_str,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(serde_json::json!({
                "result": res,
                "snapshots_meta": snapshots_meta,
                "baseline_meta": baseline_meta,
                "reports_meta": reports_meta,
            }))
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/* ─── Phase 58: 三态运行模式与真实 Shadow A/B 对照 API ─────────────────── */

pub fn handle_body_runtime_mode_get() -> HttpResponse {
    let cfg = Config::load_effective_or_default();
    WebResponse::success(crate::body::ShadowAbEngine::build_runtime_status(&cfg))
}

#[derive(Debug, Deserialize, Default)]
pub struct BodyRuntimeModeBody {
    pub mode: Option<String>,
    pub shadow_primary: Option<String>,
    pub mcp_profile: Option<String>,
}

pub fn handle_body_runtime_mode_post(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyRuntimeModeBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let cur = Config::load_effective_or_default();
    let next_mode = match body.mode.as_deref() {
        Some(m) => match crate::config::RuntimeMode::parse_str(m) {
            Some(v) => v,
            None => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("未知 mode: {}", m)),
        },
        None => crate::config::RuntimeMode::parse_str(&cur.runtime.mode)
            .unwrap_or(crate::config::RuntimeMode::BodyOnly),
    };
    let next_prof = match body.mcp_profile.as_deref() {
        Some(p) => match crate::config::McpToolProfile::parse_str(p) {
            Some(v) => Some(v),
            None => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("未知 mcp_profile: {}", p)),
        },
        None => None,
    };
    match Config::update_runtime_mode(None, next_mode, body.shadow_primary.as_deref(), next_prof) {
        Ok((cfg_path, updated)) => {
            let mut payload = crate::body::ShadowAbEngine::build_runtime_status(&updated);
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("config_path".to_string(), serde_json::json!(cfg_path.to_string_lossy()));
            }
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage.as_ref(),
                "web",
                "body_state",
                next_mode.as_str(),
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(payload)
        }
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub fn handle_body_ab_report(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let cfg = Config::load_effective_or_default();
    let window = query_str(req, "window", "7d");
    let limit = query_str(req, "limit", "200")
        .parse::<usize>()
        .unwrap_or(200)
        .clamp(20, 2000);
    let st = Storage::new(storage);
    match crate::body::ShadowAbEngine::build_ab_report(&st, &cfg, &window, limit) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct BodyAbCompareBody {
    pub query: Option<String>,
    pub limit: Option<usize>,
    pub scope_path: Option<String>,
    pub hybrid: Option<bool>,
    pub fuzzy: Option<bool>,
    pub use_fuzzy_index: Option<bool>,
    pub graph_hops: Option<usize>,
    pub include_links: Option<bool>,
    pub modality: Option<String>,
    pub asset_type: Option<String>,
    pub kv_filter: Option<String>,
    pub auto_heal: Option<bool>,
}

pub fn handle_body_ab_compare(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyAbCompareBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let q = body
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| query_str(req, "query", ""));
    if q.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "缺少对照检索参数 query");
    }
    let limit = body.limit.unwrap_or(10).clamp(1, 50);
    let cfg = Config::load_effective_or_default();
    let opts = crate::body::AbCompareOptions {
        scope_path: body.scope_path.filter(|s| !s.trim().is_empty()),
        hybrid: body.hybrid.unwrap_or(true),
        fuzzy: body.fuzzy.unwrap_or(true),
        use_fuzzy_index: body.use_fuzzy_index.unwrap_or(cfg.knowledge_graph.db_fuzzy_index),
        graph_hops: body.graph_hops.unwrap_or(1).min(2),
        include_links: body.include_links.unwrap_or(true),
        modality: body.modality.filter(|s| !s.trim().is_empty()),
        asset_type: body.asset_type.filter(|s| !s.trim().is_empty()),
        domain: None,
        kv_filter: body.kv_filter.filter(|s| !s.trim().is_empty()),
        auto_heal: body.auto_heal.unwrap_or(false),
    };
    let st = Storage::new(storage.clone());
    match crate::body::ShadowAbEngine::compare_asset_search_detailed(&st, &cfg, &q, limit, &opts, "web-ab") {
        Ok(rep) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage.as_ref(),
                "web",
                "body_state",
                &rep.comparison.verdict,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(rep)
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// GET /api/v1/body/evolution?window=7d&history=10 —— 严格只读：按 `v2_endgame` 模型评估 10 项终局护城河断言、Layer 0 反指标护栏与决策队列
pub fn handle_body_evolution(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let window = query_str(req, "window", "7d");
    let history = query_str(req, "history", "10")
        .parse::<usize>()
        .unwrap_or(10)
        .clamp(1, 100);
    let st = Storage::new(storage);
    let report = crate::feedback::product_evolution::ProductEvolutionEngine::evaluate(
        &st, &window, history,
    );
    WebResponse::success(report)
}

#[derive(Debug, Deserialize, Default)]
pub struct BodyEvolutionSnapshotBody {
    pub window: Option<String>,
    pub history: Option<usize>,
}

/// POST /api/v1/body/evolution/snapshot —— 受 policy_guard (L1Autonomic) 保护，落盘进化快照至 kernel_event_log
pub fn handle_body_evolution_snapshot(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let body: BodyEvolutionSnapshotBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let window = body
        .window
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("7d");
    let history = body.history.unwrap_or(10).clamp(1, 100);
    let st = Storage::new(storage.clone());
    let mut report = crate::feedback::product_evolution::ProductEvolutionEngine::evaluate(
        &st, window, history,
    );
    match crate::feedback::product_evolution::ProductEvolutionEngine::save_snapshot(&st, &report) {
        Ok(snapshot_id) => {
            report.recent_snapshots =
                crate::feedback::product_evolution::ProductEvolutionEngine::list_snapshots(
                    &st, history,
                );
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage.as_ref(),
                "web",
                "body_state",
                &snapshot_id,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(serde_json::json!({
                "snapshot_id": snapshot_id,
                "report": report,
            }))
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// GET /api/v1/body/receipts?verify=<id>&limit=20 —— 只读查询或离线验真工单回执
pub fn handle_body_receipts(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let st = Storage::new(storage);
    if let Some(receipt_id) = req
        .query_params
        .get("verify")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return match crate::body::work_receipt::verify_work_receipt(&st, receipt_id) {
            Ok(v) => WebResponse::success(serde_json::to_value(v).unwrap_or_default()),
            Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
        };
    }
    let limit = query_str(req, "limit", "20")
        .parse::<usize>()
        .unwrap_or(20)
        .clamp(1, 200);
    let receipts = crate::body::work_receipt::list_work_receipts(&st, limit);
    WebResponse::success(serde_json::json!({
        "count": receipts.len(),
        "receipts": receipts,
    }))
}

/// GET /api/v1/body/idempotency?limit=20 —— 只读列出最近的幂等去重守卫记录
pub fn handle_body_idempotency(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let st = Storage::new(storage);
    let limit = query_str(req, "limit", "20")
        .parse::<usize>()
        .unwrap_or(20)
        .clamp(1, 200);
    let records = crate::hooks::idempotency_guard::list_recent_records(&st, limit);
    WebResponse::success(serde_json::json!({
        "count": records.len(),
        "records": records,
    }))
}
