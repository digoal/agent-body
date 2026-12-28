use super::{check_auth, query_str};
use std::path::{Path};
use std::sync::Arc;
use serde::Deserialize;
use crate::api::mcp_tools::McpToolRegistry;
use crate::config::Config;
use crate::coordination::{CoordinationEngine, LockRequest, LockScope, ResourceType};
use crate::ecosystem::ExternalContactsManager;
use crate::env::gc::HostGarbageCollector;
use crate::mesh::MeshClient;
use crate::session::SessionManager;
use crate::storage::{AnalyticsProvider, DuckDbAnalyticsEngine, Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

pub fn handle_analytics_heatmap(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let days = query_str(req, "days", "30")
        .parse::<usize>()
        .unwrap_or(30)
        .clamp(1, 365);
    let engine = match DuckDbAnalyticsEngine::from_synced_storage(storage) {
        Ok(e) => e,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("DuckDB sync failed: {}", e),
            )
        }
    };
    match engine.changes_heatmap(days) {
        Ok(heatmap) => WebResponse::success(serde_json::json!({
            "time_span_days": days,
            "heatmap": heatmap,
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Heatmap query failed: {}", e),
        ),
    }
}

pub fn handle_analytics_trend(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let days = query_str(req, "days", "30")
        .parse::<usize>()
        .unwrap_or(30)
        .clamp(1, 365);
    let engine = match DuckDbAnalyticsEngine::from_synced_storage(storage) {
        Ok(e) => e,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("DuckDB sync failed: {}", e),
            )
        }
    };
    let trend = engine.asset_growth_trend(days).unwrap_or_default();
    let decay = engine.memory_decay_curve().unwrap_or_default();
    let stats = match engine.fact_graph_stats() {
        Ok(s) => s,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Graph stats failed: {}", e),
            )
        }
    };
    WebResponse::success(serde_json::json!({
        "time_span_days": days,
        "asset_growth_trend": trend,
        "memory_decay": decay,
        "graph_stats": stats,
    }))
}

#[derive(Debug, Deserialize)]
pub struct AnalyticsExportBody {
    pub table: Option<String>,
    pub output_path: Option<String>,
}

pub fn handle_analytics_export(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: AnalyticsExportBody = match super::parse_optional_json_or(req, || AnalyticsExportBody {
        table: None,
        output_path: None,
    }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let cfg = Config::load_effective_or_default();
    let table = body.table.unwrap_or_else(|| "assets".to_string());
    let default_path = cfg
        .effective_temp_dir()
        .join(format!("agent_body_{}.parquet", table))
        .to_string_lossy()
        .to_string();
    let output_path = body
        .output_path
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_path);
    if !cfg.is_allowed_temp_path(Path::new(&output_path)) {
        return WebResponse::error(
            StatusCode::FORBIDDEN,
            "Export path must reside inside configured temporary directory or /tmp",
        );
    }
    let engine = match DuckDbAnalyticsEngine::from_synced_storage(storage) {
        Ok(e) => e,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("DuckDB sync failed: {}", e),
            )
        }
    };
    match engine.export_to_parquet(&table, &output_path) {
        Ok(summary) => WebResponse::success(summary),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Export failed: {}", e),
        ),
    }
}


#[derive(Debug, Default, Deserialize)]
pub struct EnvGcPostBody {
    pub max_age_hours: Option<u64>,
    pub apply: Option<bool>,
}

pub fn handle_env_gc(req: &HttpRequest) -> HttpResponse {
    let max_age_hours = query_str(req, "max_age_hours", "72")
        .parse::<u64>()
        .unwrap_or(72)
        .clamp(1, 8760);
    let tmp_dir = Config::load_effective_or_default().effective_temp_dir();
    // GET /api/v1/env/gc 严格只读 dry_run=true，绝不执行写操作
    match HostGarbageCollector::run_gc(&tmp_dir, max_age_hours, true) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("GC dry-run failed: {}", e),
        ),
    }
}

pub fn handle_env_gc_post(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: EnvGcPostBody = if req.body.is_empty() {
        EnvGcPostBody::default()
    } else {
        match req.json() {
            Ok(b) => b,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid JSON body: {}", e),
                )
            }
        }
    };
    let apply = body.apply.unwrap_or(false)
        || matches!(
            req.query_params.get("apply").map(|v| v.trim()),
            Some("true" | "1")
        );
    let max_age_hours = body
        .max_age_hours
        .unwrap_or_else(|| query_str(req, "max_age_hours", "72").parse::<u64>().unwrap_or(72))
        .clamp(1, 8760);
    let tmp_dir = Config::load_effective_or_default().effective_temp_dir();
    if !apply {
        return match HostGarbageCollector::run_gc(&tmp_dir, max_age_hours, true) {
            Ok(rep) => WebResponse::success(rep),
            Err(e) => WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("GC dry-run failed: {}", e),
            ),
        };
    }

    let trace_id = uuid::Uuid::new_v4().to_string();
    let envelope = agent_body_sdk::ActionEnvelope::new(trace_id.clone(), "web:env_gc")
        .with_policy(agent_body_sdk::PolicyDecision::Allow)
        .with_autonomy(
            agent_body_sdk::AutonomyLevel::L2Supervised,
            agent_body_sdk::AopccMode::PessimisticLock,
        );
    let intent_rec = crate::audit::AuditLogger::build_sanitized_record(
        crate::audit::AuditEventInput::in_agent("web", "env_gc", "POST /api/v1/env/gc")
            .with_trace(&trace_id)
            .with_target("tmp_dir", tmp_dir.to_string_lossy().to_string())
            .with_outcome("intent")
            .with_action(envelope.clone())
            .with_delta(serde_json::json!({
                "max_age_hours": max_age_hours,
                "apply": true,
            })),
    );
    if let Err(err) =
        crate::storage::canonical::record_audit_intent(storage.as_ref(), &intent_rec, &envelope)
    {
        return WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("GC fail-closed: 预写审计 intent 失败，已阻断执行: {}", err),
        );
    }

    let t0 = std::time::Instant::now();
    let res = HostGarbageCollector::run_gc(&tmp_dir, max_age_hours, false);
    let elapsed_us = t0.elapsed().as_micros() as i64;
    let completion_rec = crate::audit::AuditLogger::build_sanitized_record(
        crate::audit::AuditEventInput::in_agent("web", "env_gc", "POST /api/v1/env/gc")
            .with_trace(&trace_id)
            .with_target("tmp_dir", tmp_dir.to_string_lossy().to_string())
            .with_outcome(if res.is_ok() { "success" } else { "failed" })
            .with_elapsed_us(elapsed_us)
            .with_action(envelope.clone())
            .with_delta(serde_json::json!({
                "max_age_hours": max_age_hours,
                "apply": true,
                "ok": res.is_ok(),
                "error": res.as_ref().err().map(|e| e.to_string()),
            })),
    );
    if let Err(err) = crate::storage::canonical::record_audit_completion_with_outbox(
        storage.as_ref(),
        &completion_rec,
        &envelope,
        &crate::storage::canonical::default_audit_outbox_path(),
    ) {
        eprintln!("[EnvGc][WARN] 规范审计 completion/outbox 写入失败: {}", err);
    }
    if let Err(err) = storage.insert_audit_event(&completion_rec) {
        eprintln!("[EnvGc][WARN] 审计事件写入失败: {}", err);
    }
    crate::audit::chain::append_best_effort(&completion_rec);

    match res {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("GC apply failed: {}", e),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct SessionCloseBody {
    pub session_id: Option<String>,
    pub clean_temp: Option<bool>,
    pub dry_run: Option<bool>,
}

pub fn handle_session_close(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: SessionCloseBody = match super::parse_optional_json_or(req, || SessionCloseBody {
        session_id: None,
        clean_temp: None,
        dry_run: None,
    }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let session_id = body
        .session_id
        .unwrap_or_else(|| "web-preview-session".to_string());
    let clean_temp = body.clean_temp.unwrap_or(true);
    let dry_run = body.dry_run.unwrap_or(true);
    let sm = SessionManager::new(Arc::new(Storage::new(storage)));
    match sm.close_session_with_dry_run(&session_id, clean_temp, dry_run) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Session close failed: {}", e),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct LockAcquireBody {
    pub resource_type: String,
    pub resource_id: String,
    pub scope: Option<String>,
    pub holder_agent: Option<String>,
    pub ttl_seconds: Option<u64>,
    pub wait_timeout_ms: Option<u64>,
    pub priority: Option<i32>,
}

pub fn handle_locks_acquire(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> HttpResponse {
    if let Some(err_resp) = check_auth(req, auth_token) {
        return err_resp;
    }
    let body: LockAcquireBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    if body.resource_id.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "Missing required field: resource_id");
    }
    let engine = CoordinationEngine::new(storage);
    let lreq = LockRequest {
        resource_type: ResourceType::from_str_loose(&body.resource_type),
        resource_id: body.resource_id,
        scope: LockScope::from_str_loose(body.scope.as_deref().unwrap_or("exclusive")),
        holder_agent: body.holder_agent.unwrap_or_else(|| "web-console".to_string()),
        holder_pid: None,
        ttl_seconds: body.ttl_seconds.unwrap_or(120).clamp(10, 3600),
        metadata: Some(serde_json::json!({"source": "web_console"})),
    };
    match engine.try_acquire(&lreq) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Lock acquire failed: {}", e),
        ),
    }
}

pub fn handle_locks_wait(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    auth_token: &Option<String>,
) -> HttpResponse {
    if let Some(err_resp) = check_auth(req, auth_token) {
        return err_resp;
    }
    let body: LockAcquireBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    if body.resource_id.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "Missing required field: resource_id");
    }
    let engine = CoordinationEngine::new(storage);
    let lreq = LockRequest {
        resource_type: ResourceType::from_str_loose(&body.resource_type),
        resource_id: body.resource_id,
        scope: LockScope::from_str_loose(body.scope.as_deref().unwrap_or("exclusive")),
        holder_agent: body.holder_agent.unwrap_or_else(|| "web-waiter".to_string()),
        holder_pid: None,
        ttl_seconds: body.ttl_seconds.unwrap_or(120).clamp(10, 3600),
        metadata: Some(serde_json::json!({"source": "web_console"})),
    };
    let wait_ms = body.wait_timeout_ms.unwrap_or(1200).clamp(100, 5000);
    let priority = body.priority.unwrap_or(100);
    match engine.wait_and_acquire(&lreq, wait_ms, priority) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Lock wait failed: {}", e),
        ),
    }
}

pub fn handle_service_check(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let name = query_str(req, "name", "");
    if name.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "name parameter is required");
    }
    let mgr = ExternalContactsManager::new(Storage::new(storage));
    match mgr.check_health(name.trim()) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Service health check failed: {}", e),
        ),
    }
}

pub fn handle_mesh_query(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let action = query_str(req, "action", "ping");
    let cfg = Config::load_or_default(None).unwrap_or_default();
    let client = MeshClient::new(&cfg.mesh, cfg.web.auth_token.clone());
    match action.as_str() {
        "facts" => WebResponse::success(client.facts_all()),
        "locks" => WebResponse::success(client.locks_all()),
        "port" => {
            let port = query_str(req, "port", "8080").parse::<u16>().unwrap_or(8080);
            WebResponse::success(client.federated_port_check(port))
        }
        "graph" => {
            let q = query_str(req, "query", "");
            let hops = query_str(req, "hops", "2").parse::<usize>().unwrap_or(2).clamp(1, 4);
            WebResponse::success(client.federated_graph_query(&q, hops))
        }
        "dialogue_inbox" => match storage.list_mesh_dialogues(30) {
            Ok(items) => WebResponse::success(items),
            Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        },
        "transfer_inbox" => match storage.list_mesh_transfers(30) {
            Ok(items) => WebResponse::success(items),
            Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        },
        _ => WebResponse::success(client.ping_all()),
    }
}

fn map_tool_parity(tool_name: &str) -> (&'static str, &'static str, &'static str) {
    match tool_name {
        "body_brief" => ("agent-body brief", "GET /api/v1/brief", "governance"),
        "body_placement_suggest" => ("agent-body place suggest", "POST /api/v1/placement/suggest", "governance"),
        "body_placement_rules" => ("agent-body place rules", "GET /api/v1/governance", "governance"),
        "body_placement_learn" => ("agent-body place learn", "GET /api/v1/placement/learn", "governance"),
        "body_asset_search" => ("agent-body asset search", "GET /api/v1/assets/search", "facts"),
        "body_asset_register" => ("agent-body asset register", "POST /api/v1/assets/register", "facts"),
        "body_asset_scan" => ("agent-body asset scan", "POST /api/v1/assets/scan", "facts"),
        "body_env_processes" => ("agent-body env processes", "GET /api/v1/facts", "facts"),
        "body_env_show" => ("agent-body env show", "GET /api/v1/overview", "topbar"),
        "body_env_gc" => ("agent-body gc", "GET/POST /api/v1/env/gc", "governance"),
        "body_memory_add" => ("agent-body memory add", "POST /api/v1/memories/add", "governance"),
        "body_memory_search" => ("agent-body memory search", "GET /api/v1/memories/search", "governance"),
        "body_memory_audit" => ("agent-body memory audit", "GET /api/v1/memories/audit", "governance"),
        "body_links_query" => ("agent-body links query", "GET /api/v1/topology", "topology"),
        "body_links_visualize" => ("agent-body links graph", "GET /api/v1/links/mermaid", "topology"),
        "body_links_impact" => ("agent-body links impact", "GET /api/v1/topology/impact", "topology"),
        "body_links_audit" => ("agent-body links audit", "GET /api/v1/links/audit", "topology"),
        "body_links_repair" => ("agent-body links repair", "POST /api/v1/links/repair", "topology"),
        "body_codegraph_bridge" => ("agent-body links codegraph", "GET /api/v1/links/codegraph", "topology"),
        "body_changes_since" => ("agent-body changes", "GET /api/v1/governance", "governance"),
        "body_port_check" => ("agent-body env port", "GET /api/v1/facts/port-check", "facts"),
        "body_session_close" => ("agent-body close", "POST /api/v1/session/close", "governance"),
        "body_fact_query" => ("agent-body fact", "GET /api/v1/facts/query", "facts"),
        "body_hook_pre" => ("agent-body hooks pre", "POST /api/v1/hooks/pre", "ecosystem"),
        "body_hook_post" => ("agent-body hooks post", "POST /api/v1/hooks/post", "ecosystem"),
        "body_hook_generate" => ("agent-body hooks generate", "GET /api/v1/hooks/generate", "ecosystem"),
        "body_analytics_heatmap" => ("agent-body analytics heatmap", "GET /api/v1/analytics/heatmap", "governance"),
        "body_analytics_trend" => ("agent-body analytics trend", "GET /api/v1/analytics/trend", "governance"),
        "body_analytics_export" => ("agent-body analytics export", "POST /api/v1/analytics/export", "governance"),
        "body_lock_acquire" => ("agent-body coordination acquire", "POST /api/v1/locks/acquire", "locks"),
        "body_lock_release" => ("agent-body coordination release", "POST /api/v1/locks/release", "locks"),
        "body_lock_list" => ("agent-body coordination list", "GET /api/v1/locks", "locks"),
        "body_lock_wait" => ("agent-body coordination wait", "POST /api/v1/locks/wait", "locks"),
        "body_lock_deadlock_check" => ("agent-body coordination deadlock", "GET /api/v1/locks/deadlocks", "locks"),
        "body_mcp_catalog" => ("agent-body mcp-catalog", "GET /api/v1/ecosystem", "ecosystem"),
        "body_skill_route" => ("agent-body skill route", "GET /api/v1/ecosystem/route", "ecosystem"),
        "body_service_contact" => ("agent-body service", "GET /api/v1/ecosystem/service-check", "ecosystem"),
        "body_mesh_query" => ("agent-body mesh", "GET /api/v1/mesh/query", "governance"),
        "body_demo_scenario" => ("agent-body demo", "POST /api/v1/demo/run", "demo"),
        "body_benchmark" => ("agent-body bench", "POST /api/v1/benchmark/run", "benchmark"),
        "body_feedback" => ("agent-body feedback", "GET/POST /api/v1/feedback", "benchmark"),
        "body_audit_query" => ("agent-body audit", "GET /api/v1/audit/events", "audit"),
        "body_handoff" => ("agent-body body handoff", "POST /api/v1/body/handoff", "body"),
        "body_governance" => ("agent-body memory govern", "GET /api/v1/governance", "governance"),
        "body_fact_write" => ("agent-body fact manual", "GET /api/v1/facts", "facts"),
        "body_ops_state" => ("agent-body body vitals", "GET /api/v1/body/vitals", "body"),
        "body_state" => ("agent-body body", "GET /api/v1/body/manifest", "body"),
        _ => ("", "", ""),
    }
}

fn evaluate_tool_parity_status(cli_cmd: &str, web_ep: &str, server_src: &str) -> &'static str {
    if !cli_cmd.starts_with("agent-body ") || web_ep.contains('*') {
        return "missing";
    }
    let Some(route_path) = web_ep
        .split_whitespace()
        .find(|s| s.starts_with("/api/v1/"))
    else {
        return "missing";
    };
    let quoted = format!("\"{route_path}\"");
    if server_src.contains(&quoted) {
        "synced"
    } else {
        "missing"
    }
}

/// 处理 GET /api/v1/parity/matrix (黑白屏全能力对齐自检矩阵)
pub fn handle_parity_matrix(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let server_src = include_str!("../server.rs");
    let registry = McpToolRegistry::new(Storage::new(storage));
    let tools = registry.list_tools();
    let mut items = Vec::with_capacity(tools.len());
    let mut synced_count = 0usize;

    for t in &tools {
        let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let desc = t.get("description").and_then(|v| v.as_str()).unwrap_or("");
        let (cli_cmd, web_ep, workbench) = map_tool_parity(name);
        let status = evaluate_tool_parity_status(cli_cmd, web_ep, server_src);
        if status == "synced" {
            synced_count += 1;
        }
        items.push(serde_json::json!({
            "mcp_tool": name,
            "description": desc,
            "cli_command": cli_cmd,
            "web_endpoint": web_ep,
            "web_workbench": workbench,
            "status": status,
        }));
    }

    let total = tools.len();
    let coverage_pct = if total == 0 {
        100.0
    } else {
        (synced_count as f64 / total as f64) * 100.0
    };

    WebResponse::success(serde_json::json!({
        "total_mcp_tools": total,
        "synced_count": synced_count,
        "missing_count": total.saturating_sub(synced_count),
        "coverage_pct": coverage_pct,
        "items": items,
    }))
}

/* ─── Phase 22: 路演演示剧场沙盒 API ─────────────────────────────── */

pub fn handle_demo_scenarios() -> HttpResponse {
    WebResponse::success(crate::demo::DemoEngine::list_scenarios())
}

#[derive(Debug, Deserialize)]
pub struct DemoRunBody {
    pub scenario_id: Option<String>,
}

pub fn handle_demo_run(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: DemoRunBody = match super::parse_optional_json_or(req, || DemoRunBody { scenario_id: None }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let id = body
        .scenario_id
        .or_else(|| req.query_params.get("id").cloned())
        .unwrap_or_else(|| "scene-1".to_string());
    match crate::demo::DemoEngine::run_scenario(storage, &id) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(
            StatusCode::BAD_REQUEST,
            &format!("Demo run failed: {}", e),
        ),
    }
}

pub fn handle_demo_reset(storage: &dyn StorageProvider) -> HttpResponse {
    match crate::demo::DemoEngine::reset_sandbox(storage) {
        Ok(cleaned) => WebResponse::success(serde_json::json!({ "cleaned": cleaned })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Demo reset failed: {}", e),
        ),
    }
}

pub fn handle_demo_roi(storage: &dyn StorageProvider) -> HttpResponse {
    match crate::demo::DemoEngine::compute_roi(storage) {
        Ok(roi) => WebResponse::success(roi),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("ROI compute failed: {}", e),
        ),
    }
}

/* ─── Phase 28: 实证 Benchmark 与生产效能存证账本 API ──────────────────── */

pub fn handle_benchmark_workloads() -> HttpResponse {
    WebResponse::success(serde_json::json!({
        "workloads": crate::benchmark::workloads::list_workload_specs(),
        "provenance_rules": crate::benchmark::provenance::ProvenanceRule::list_all(),
    }))
}

#[derive(Debug, Deserialize)]
pub struct BenchmarkRunBody {
    pub suite: Option<String>,
    pub save: Option<bool>,
}

fn collect_failed_benchmark_gates(
    report: &crate::benchmark::report::BenchmarkReportPayload,
) -> Vec<String> {
    let mut failed = Vec::new();
    for w in &report.workloads {
        if !w.sla_passed {
            failed.push(format!("{}({})", w.id, w.name));
        }
    }
    for m in &report.micro_benchmarks {
        if !m.passed {
            failed.push(format!(
                "{}(avg={}us>{}us,p95={}us)",
                m.id, m.avg_us, m.sla_limit_us, m.p95_us
            ));
        }
    }
    for dq in &report.data_quality {
        if !dq.passed {
            failed.push(format!("{}({:.1}%<{:.1}%)", dq.id, dq.measured_pct, dq.target_pct));
        }
    }
    for c in &report.competitors {
        if !c.passed {
            failed.push(format!("{}({})", c.id, c.competitor_name));
        }
    }
    failed
}

pub fn handle_benchmark_run(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: BenchmarkRunBody = match super::parse_optional_json_or(req, || BenchmarkRunBody {
        suite: None,
        save: None,
    }) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let suite = body
        .suite
        .or_else(|| req.query_params.get("suite").cloned())
        .unwrap_or_else(|| "full".to_string());
    let save = body.save.unwrap_or(true);
    match crate::benchmark::BenchmarkEngine::run_suite(storage, &suite, save, None) {
        Ok(report) if report.sla_passed && report.quality_non_degraded => WebResponse::success(report),
        Ok(report) => {
            let failed_gates = collect_failed_benchmark_gates(&report);
            let mut msg = format!(
                "Benchmark gate failed: sla_passed={}, quality_non_degraded={}",
                report.sla_passed, report.quality_non_degraded
            );
            if !failed_gates.is_empty() {
                msg.push_str(&format!(" | failed_gates=[{}]", failed_gates.join(", ")));
            }
            WebResponse::error_with_data(StatusCode::UNPROCESSABLE_ENTITY, &msg, report)
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Benchmark run failed: {}", e),
        ),
    }
}

pub fn handle_benchmark_report(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let run_id = req.query_params.get("run_id").map(|s| s.as_str());
    let history = match storage.list_benchmark_runs(20, false) {
        Ok(list) => list,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Failed to list benchmark runs: {}", e),
            )
        }
    };
    let rec_opt = if let Some(id) = run_id {
        match storage.get_benchmark_run(id) {
            Ok(opt) => opt,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Failed to load benchmark run {}: {}", id, e),
                )
            }
        }
    } else {
        history.first().cloned()
    };
    let report = rec_opt.map(|r| crate::benchmark::report::BenchmarkReportPayload::from_record(&r));
    let history_meta: Vec<_> = history
        .iter()
        .map(|r| {
            serde_json::json!({
                "run_id": r.run_id,
                "suite_name": r.suite_name,
                "app_version": r.app_version,
                "git_commit": r.git_commit,
                "overall_token_savings_pct": r.overall_token_savings_pct,
                "overall_speedup_factor": r.overall_speedup_factor,
                "sla_passed": r.sla_passed,
                "report_sha256": r.report_sha256,
                "created_at": r.created_at,
            })
        })
        .collect();
    WebResponse::success(serde_json::json!({
        "latest": report,
        "history": history_meta,
    }))
}

pub fn handle_benchmark_ledger(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let window = query_str(req, "window", "7d");
    let tool = req.query_params.get("tool").map(|s| s.as_str()).filter(|s| !s.is_empty());
    let limit = query_str(req, "limit", "50")
        .parse::<usize>()
        .unwrap_or(50)
        .clamp(1, 200);
    match storage.query_effectiveness_ledger(&window, tool, limit) {
        Ok(summary) => WebResponse::success(summary),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Ledger query failed: {}", e),
        ),
    }
}

pub fn handle_benchmark_compare(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let a_id = query_str(req, "a", "");
    let b_id = query_str(req, "b", "");
    if a_id.is_empty() || b_id.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "Query parameters 'a' and 'b' are required");
    }
    let a = match storage.get_benchmark_run(&a_id) {
        Ok(Some(r)) => r,
        Ok(None) => return WebResponse::error(StatusCode::NOT_FOUND, &format!("Run not found: {}", a_id)),
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let b = match storage.get_benchmark_run(&b_id) {
        Ok(Some(r)) => r,
        Ok(None) => return WebResponse::error(StatusCode::NOT_FOUND, &format!("Run not found: {}", b_id)),
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let diff = crate::benchmark::ledger::EffectivenessLedger::compare_runs(&a, &b);
    WebResponse::success(diff)
}

pub fn handle_benchmark_reset(storage: &dyn StorageProvider) -> HttpResponse {
    match crate::benchmark::BenchmarkEngine::reset_sandbox(storage) {
        Ok(cleaned) => WebResponse::success(serde_json::json!({ "cleaned": cleaned })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Benchmark sandbox reset failed: {}", e),
        ),
    }
}

pub fn handle_benchmark_competitors(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let track = query_str(req, "track", "all");
    match crate::benchmark::competitors::run_competitor_track(storage, &track) {
        Ok(results) => WebResponse::success(serde_json::json!({
            "spec_version": crate::benchmark::BENCHMARK_SPEC_VERSION,
            "results": results,
            "capability_matrix": crate::benchmark::competitors::build_competitor_capability_matrix(),
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Competitor benchmark failed: {}", e),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::AssetRecord;
    use crate::storage::SqliteStorageProvider;
    use crate::web::http::Method;
    use std::collections::HashMap;

    #[test]
    fn test_handle_benchmark_run_gate_failure_preserves_report_data() {
        let storage = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
        storage
            .upsert_asset(&AssetRecord {
                id: "test-no-vec-asset".to_string(),
                path: "/tmp/no-vec-asset.rs".to_string(),
                asset_type: "script".to_string(),
                owner: "digoal".to_string(),
                security_level: "public".to_string(),
                scan_tier: "deep".to_string(),
                description: Some("asset without embedding".to_string()),
                desc_kv: serde_json::json!({ "embedding_status": "stale" }),
                usage: None,
                size_bytes: Some(42),
                file_count: Some(1),
                tags: vec![],
                status: "active".to_string(),
            })
            .expect("upsert asset");

        let req = HttpRequest {
            method: Method::Post,
            path: "/api/v1/benchmark/run".to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers: HashMap::new(),
            body: br#"{"suite":"dq","save":false}"#.to_vec(),
        };
        let resp = handle_benchmark_run(&req, storage);
        assert_eq!(resp.status, StatusCode::UNPROCESSABLE_ENTITY);

        let body_str = String::from_utf8(resp.body).expect("utf8");
        let parsed: serde_json::Value = serde_json::from_str(&body_str).expect("json");
        let msg = parsed["message"].as_str().unwrap_or("");
        assert!(msg.contains("Benchmark gate failed"), "msg={msg}");
        assert!(msg.contains("DQ2"), "msg={msg}");

        let dqs = parsed["data"]["data_quality"]
            .as_array()
            .expect("data_quality array");
        let dq2 = dqs
            .iter()
            .find(|item| item["id"] == "DQ2")
            .expect("DQ2 entry");
        assert_eq!(dq2["passed"], serde_json::json!(false));
    }
}

