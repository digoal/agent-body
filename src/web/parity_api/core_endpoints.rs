use super::{query_str};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use serde::Deserialize;
use crate::api::hooks::AgentHookEngine;
use crate::brief::{BriefAssembler, BriefRequest};
use crate::config::Config;
use crate::env::port::PortChecker;
use crate::fact::FactFacade;
use crate::hooks::{ClientHookGenerator, ClientType};
use crate::links::audit::LinkAuditor;
use crate::links::codegraph_bridge::CodeGraphBridge;
use crate::links::repair::LinkRepairer;
use crate::links::LinksEngine;
use crate::placement::learner::PlacementLearner;
use crate::placement::{PlacementEngine, PlacementRequest};
use crate::scanner::Scanner;
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

/* ─── 21.1.1 领域 A/B/C: Brief / Placement / Assets / Facts / Links ─── */

pub fn handle_brief(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let query = query_str(req, "intent", "");
    let session_id = query_str(req, "session_id", "web-console");
    let budget = query_str(req, "budget", "1500")
        .parse::<usize>()
        .unwrap_or(1500)
        .clamp(300, 8000);
    let include_receipt = matches!(
        query_str(req, "include_receipt", "false")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "true" | "1" | "yes"
    );

    let storage_ref = storage.clone();
    let st = Storage::new(storage);
    let provider = Config::load_effective_or_default().build_memory_provider(st.clone());
    let assembler = BriefAssembler::new(st, Some(provider));
    let brief_req = BriefRequest {
        query,
        session_id,
        budget_tokens: budget,
        workspace_root: None,
    };
    match assembler.assemble(&brief_req) {
        Ok(output) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_brief",
                &output.markdown,
                t0.elapsed().as_micros() as i64,
            );
            let mut payload = serde_json::json!({
                "markdown": output.markdown,
                "budget_tokens": budget,
                "quality": output.quality,
            });
            if include_receipt {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert(
                        "receipt".to_string(),
                        serde_json::to_value(&output.receipt).unwrap_or(serde_json::Value::Null),
                    );
                }
            }
            WebResponse::success(payload)
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Failed to assemble brief: {}", e),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct PlacementSuggestBody {
    pub object_type: Option<String>,
    pub name: String,
    pub intent: Option<String>,
    pub security_level: Option<String>,
}

pub fn handle_placement_suggest(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: PlacementSuggestBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let st = Storage::new(storage);
    let engine = PlacementEngine::new(st);
    let preq = PlacementRequest {
        object_type: body.object_type.unwrap_or_else(|| "script".to_string()),
        name: body.name,
        intent: body.intent.unwrap_or_default(),
        tags: vec![],
        security_level: body.security_level.unwrap_or_else(|| "internal".to_string()),
    };
    match engine.suggest(&preq) {
        Ok(s) => WebResponse::success(s),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Placement suggest failed: {}", e),
        ),
    }
}

pub fn handle_placement_learn(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let min_samples = query_str(req, "min_samples", "3")
        .parse::<usize>()
        .unwrap_or(3)
        .clamp(1, 50);
    let st = Storage::new(storage);
    let learner = PlacementLearner::new(&st);
    match learner.learn_rules(min_samples) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Placement learn failed: {}", e),
        ),
    }
}

pub fn handle_assets_search(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let q = query_str(req, "q", "");
    let limit = query_str(req, "limit", "40")
        .parse::<usize>()
        .unwrap_or(40)
        .clamp(1, 200);
    let detail_param = query_str(req, "detail", "standard");
    let level = crate::scanner::DetailLevel::from_str_opt(Some(&detail_param));
    let opt_param = |key: &str| -> Option<String> {
        let v = query_str(req, key, "");
        if v.trim().is_empty() { None } else { Some(v) }
    };
    let hybrid_raw = query_str(req, "hybrid", "true");
    let hybrid = !matches!(hybrid_raw.trim().to_ascii_lowercase().as_str(), "false" | "0" | "no");

    let mut opts = crate::scanner::AssetSearchOptions::new(q.trim(), limit);
    opts.modality = opt_param("modality");
    opts.asset_type = opt_param("asset_type");
    opts.domain = opt_param("domain");
    opts.scope_path = opt_param("scope_path");
    opts.kv_key = opt_param("kv_key");
    opts.kv_value = opt_param("kv_value");
    opts.kv_filter = opt_param("kv_filter");
    opts.hybrid = hybrid;
    opts.graph_hops = query_str(req, "graph_hops", "1")
        .parse::<usize>()
        .unwrap_or(1)
        .min(2);
    opts.fuzzy = !matches!(
        query_str(req, "fuzzy", "true").trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no"
    );
    opts.use_fuzzy_index = !matches!(
        query_str(req, "use_fuzzy_index", "true").trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no"
    );
    opts.include_links = !matches!(
        query_str(req, "include_links", "true").trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "no"
    );

    match crate::scanner::AssetSearchEngine::search(storage, &opts) {
        Ok(hits) => {
            let projected: Vec<serde_json::Value> = hits
                .iter()
                .map(|h| {
                    let mut view = crate::scanner::project_asset_view(&h.asset, level);
                    if let Some(obj) = view.as_object_mut() {
                        obj.insert("search_score".to_string(), serde_json::json!(h.score));
                        obj.insert(
                            "matched_channels".to_string(),
                            serde_json::json!(h.matched_channels),
                        );
                        obj.insert("match_tier".to_string(), serde_json::json!(h.match_tier));
                        if let Some(ln) = h.matched_line {
                            obj.insert("matched_line".to_string(), serde_json::json!(ln));
                        }
                        if let Some(ref snip) = h.matched_snippet {
                            obj.insert("matched_snippet".to_string(), serde_json::json!(snip));
                        }
                        if !h.matched_sections.is_empty() {
                            obj.insert(
                                "matched_sections".to_string(),
                                serde_json::json!(h.matched_sections),
                            );
                        }
                        if !h.reasoning_paths.is_empty() {
                            obj.insert(
                                "reasoning_paths".to_string(),
                                serde_json::json!(h.reasoning_paths),
                            );
                        }
                    }
                    view
                })
                .collect();
            let summary_txt = serde_json::to_string(&projected).unwrap_or_default();
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage,
                "web",
                "body_asset_search",
                &summary_txt,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(projected)
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Asset search failed: {}", e),
        ),
    }
}

pub fn handle_assets_segments(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let path = query_str(req, "path", "");
    let path_trim = path.trim();
    if path_trim.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "Query param `path` is required");
    }
    let limit = query_str(req, "limit", "50")
        .parse::<usize>()
        .unwrap_or(50)
        .clamp(1, 500);
    match storage.list_asset_segments(path_trim, limit) {
        Ok(segments) => WebResponse::success(serde_json::json!({
            "path": path_trim,
            "count": segments.len(),
            "segments": segments,
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Asset segments query failed: {}", e),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct AssetRegisterBody {
    pub path: String,
    #[serde(alias = "type")]
    pub asset_type: Option<String>,
    pub owner: Option<String>,
    pub security_level: Option<String>,
    pub scan_tier: Option<String>,
    pub status: Option<String>,
    pub description: Option<String>,
    pub usage: Option<String>,
    pub tags: Option<Vec<String>>,
    pub desc_kv: Option<serde_json::Value>,
    pub merge: Option<bool>,
    #[serde(default)]
    pub fencing_token: Option<u64>,
    #[serde(default)]
    pub holder_agent: Option<String>,
}

pub fn handle_assets_register(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let body: AssetRegisterBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let req_model = crate::fact::ManualAssetUpsertRequest {
        path: body.path,
        asset_type: body.asset_type,
        owner: body.owner,
        security_level: body.security_level,
        scan_tier: body.scan_tier,
        status: body.status,
        description: body.description,
        usage: body.usage,
        tags: body.tags,
        desc_kv: body.desc_kv,
        merge: body.merge,
        fencing_token: body.fencing_token,
        holder_agent: body.holder_agent,
        channel: Some("web".to_string()),
    };
    match crate::fact::FactManualEntryService::upsert_asset(storage, req_model) {
        Ok(rep) => WebResponse::success(rep),
        Err(crate::fact::ManualEntryError::Validation(msg)) => {
            WebResponse::error(StatusCode::BAD_REQUEST, &msg)
        }
        Err(crate::fact::ManualEntryError::Conflict(msg)) => {
            WebResponse::error(StatusCode::CONFLICT, &msg)
        }
        Err(crate::fact::ManualEntryError::NotFound(msg)) => {
            WebResponse::error(StatusCode::NOT_FOUND, &msg)
        }
        Err(crate::fact::ManualEntryError::Internal(err)) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Asset register failed: {}", err),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct AssetScanBody {
    pub path: String,
    #[serde(default)]
    pub enrich_with_ollama: bool,
    #[serde(default = "default_enrich_limit")]
    pub enrich_limit: usize,
    #[serde(default)]
    pub mine_knowledge: bool,
    #[serde(default)]
    pub extract_knowhow: bool,
    #[serde(default)]
    pub backfill_multimodal: bool,
}

fn default_enrich_limit() -> usize {
    10
}

pub fn handle_assets_scan(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: AssetScanBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    if body.path.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "path must not be empty");
    }
    let st = Storage::new(storage);
    let scanner = match Scanner::new(st.clone()) {
        Ok(s) => s,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Scanner init failed: {}", e),
            )
        }
    };
    match scanner.scan_path(&PathBuf::from(body.path.trim())) {
        Ok(report) => {
            let enrich_report = if body.enrich_with_ollama {
                let annotator = crate::scanner::OllamaAnnotator::with_default_config(st.clone());
                annotator
                    .enrich_pending_assets(body.enrich_limit.clamp(1, 50), Some(body.path.trim()))
                    .ok()
            } else {
                None
            };
            let cfg = Config::load_effective_or_default();
            let knowledge_report = if body.mine_knowledge {
                crate::fact::KnowledgeGraphBuilder::mine_from_storage(&st, &cfg.knowledge_graph).ok()
            } else {
                None
            };
            let knowhow_report = if body.extract_knowhow {
                crate::fact::KnowHowExtractor::extract_from_storage(
                    &st,
                    &cfg.annotation,
                    &cfg.knowledge_graph,
                    body.enrich_limit.clamp(1, 20),
                    Some(body.path.trim()),
                )
                .ok()
            } else {
                None
            };
            let backfill_report = if body.backfill_multimodal {
                crate::scanner::backfill_multimodal_assets(&st, 200, Some(body.path.trim())).ok()
            } else {
                None
            };
            WebResponse::success(serde_json::json!({
                "scan_report": report,
                "enrich_report": enrich_report,
                "knowledge_report": knowledge_report,
                "knowhow_report": knowhow_report,
                "backfill_report": backfill_report,
            }))
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Scan failed: {}", e),
        ),
    }
}

pub fn handle_facts_port_check(req: &HttpRequest) -> HttpResponse {
    let raw_port = query_str(req, "port", "8080");
    let port = match raw_port.trim().parse::<u16>() {
        Ok(p) if p >= 1 => p,
        _ => {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!("Invalid port parameter: '{}' (must be 1..=65535)", raw_port),
            );
        }
    };
    let suggest_count = query_str(req, "suggest_count", "3")
        .parse::<usize>()
        .unwrap_or(3)
        .clamp(1, 10);
    match PortChecker::check_port(port, suggest_count) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Port check failed: {}", e),
        ),
    }
}

pub fn handle_facts_query(req: &HttpRequest) -> HttpResponse {
    let query = query_str(req, "q", "all");
    let fact_type = query_str(req, "type", "auto");
    match FactFacade::query_facts(&fact_type, &query) {
        Ok(answer) => WebResponse::success(serde_json::json!({
            "query": query,
            "fact_type": fact_type,
            "answer": answer,
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Fact query failed: {}", e),
        ),
    }
}

pub fn handle_links_audit(storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let t0 = std::time::Instant::now();
    let storage_ref = storage.clone();
    let auditor = LinkAuditor::new(Arc::new(Storage::new(storage)));
    match auditor.audit_links(false) {
        Ok(rep) => {
            crate::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage_ref.as_ref(),
                "web",
                "body_links_audit",
                &rep.summary,
                t0.elapsed().as_micros() as i64,
            );
            WebResponse::success(rep)
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Links audit failed: {}", e),
        ),
    }
}

pub fn handle_links_repair(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body_json: Option<serde_json::Value> = if req.body.is_empty() {
        None
    } else {
        serde_json::from_slice(&req.body).ok()
    };
    let apply = body_json
        .as_ref()
        .and_then(|v| v.get("apply"))
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            matches!(
                query_str(req, "apply", "false")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "true" | "1" | "yes"
            )
        });
    let repairer = LinkRepairer::new(Arc::new(Storage::new(storage)));
    match repairer.repair_links(apply) {
        Ok(rep) => WebResponse::success(rep),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Links repair failed: {}", e),
        ),
    }
}

pub fn handle_links_mermaid(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body_json: Option<serde_json::Value> = if req.body.is_empty() {
        None
    } else {
        serde_json::from_slice(&req.body).ok()
    };
    let limit = body_json
        .as_ref()
        .and_then(|v| v.get("limit"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or_else(|| query_str(req, "limit", "25").parse::<usize>().unwrap_or(25))
        .clamp(5, 100);
    let discover_semantic = body_json
        .as_ref()
        .and_then(|v| v.get("discover_semantic"))
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            matches!(
                query_str(req, "discover_semantic", "false")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "true" | "1" | "yes"
            )
        });
    let st = Storage::new(storage);
    let mut mining_summary = None;
    if discover_semantic {
        if let Ok(rep) = crate::fact::GraphRelationshipMiner::new(&st).mine_all(true) {
            mining_summary = Some(rep);
        }
    }
    let engine = LinksEngine::new(Arc::new(st));
    match engine.export_mermaid(limit) {
        Ok(mermaid) => {
            let mut resp = WebResponse::success(serde_json::json!({
                "limit": limit,
                "discover_semantic": discover_semantic,
                "mining_report": mining_summary,
                "mermaid": mermaid,
            }));
            if req.method == Method::Get && discover_semantic {
                resp.headers
                    .insert("Deprecation".to_string(), "true".to_string());
                resp.headers.insert(
                    "Warning".to_string(),
                    "299 - \"GET /api/v1/links/mermaid?discover_semantic=true is deprecated; use POST /api/v1/links/mermaid\"".to_string(),
                );
                resp.headers.insert(
                    "Link".to_string(),
                    "</api/v1/links/mermaid>; rel=\"successor-version\"".to_string(),
                );
            }
            resp
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Mermaid export failed: {}", e),
        ),
    }
}

pub fn handle_links_codegraph(req: &HttpRequest) -> HttpResponse {
    let path_str = query_str(req, "path", "");
    if path_str.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "path parameter is required");
    }
    let symbol = query_str(req, "symbol", "");
    let p = Path::new(path_str.trim());
    if !symbol.trim().is_empty() {
        match CodeGraphBridge::query_symbol_callers(p, symbol.trim()) {
            Ok(callers) => WebResponse::success(serde_json::json!({
                "path": path_str,
                "symbol": symbol,
                "callers_count": callers.len(),
                "callers": callers,
            })),
            Err(e) => WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("CodeGraph symbol query failed: {}", e),
            ),
        }
    } else {
        match CodeGraphBridge::inspect_project(p) {
            Ok(info) => WebResponse::success(serde_json::json!({
                "path": path_str,
                "has_codegraph": info.is_some(),
                "project_info": info,
            })),
            Err(e) => WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("CodeGraph inspect failed: {}", e),
            ),
        }
    }
}

/* ─── 21.1.2 领域 D/E/F: Hooks / Analytics / Memory / GC / Locks / Mesh / Parity ─── */

#[derive(Debug, Deserialize)]
pub struct HookCallBody {
    pub tool_name: String,
    pub args: Option<serde_json::Value>,
    pub success: Option<bool>,
    pub error_output: Option<String>,
}

pub fn handle_hooks_pre(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: HookCallBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let engine = AgentHookEngine::new(Storage::new(storage));
    let args = body.args.unwrap_or_else(|| serde_json::json!({}));
    let res = engine.pre_tool_call(&body.tool_name, &args);
    WebResponse::success(res)
}

pub fn handle_hooks_post(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: HookCallBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    let engine = AgentHookEngine::new(Storage::new(storage));
    let args = body.args.unwrap_or_else(|| serde_json::json!({}));
    let res = engine.post_tool_call_with_error(
        &body.tool_name,
        &args,
        body.success.unwrap_or(true),
        body.error_output.as_deref(),
    );
    WebResponse::success(res)
}

pub fn handle_hooks_generate(req: &HttpRequest) -> HttpResponse {
    let client_str = query_str(req, "client", "agy");
    let client_type = match client_str.parse::<ClientType>() {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid client: {}", e)),
    };
    match ClientHookGenerator::generate(client_type, None, true) {
        Ok(res) => WebResponse::success(res),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Hook generate failed: {}", e),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::{CoordinationEngine, LockRequest, LockResult, LockScope, ResourceType};
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::web::http::Method;
    use std::collections::HashMap;

    fn post_json_req(path: &str, body: serde_json::Value) -> HttpRequest {
        let mut headers = HashMap::new();
        headers.insert("content-type".to_string(), "application/json".to_string());
        HttpRequest {
            method: Method::Post,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers,
            body: serde_json::to_vec(&body).expect("serialize"),
        }
    }

    #[test]
    fn test_web_assets_register_enforces_fencing_guard() {
        let storage = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
        storage.init().expect("init");
        let engine = CoordinationEngine::new(storage.clone());

        let token = match engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::File,
                resource_id: "/tmp/web-guarded-asset.rs".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "owner-agent".to_string(),
                holder_pid: None,
                ttl_seconds: 120,
                metadata: None,
            })
            .expect("acquire")
        {
            LockResult::Granted { fencing_token, .. } => fencing_token,
            other => panic!("expected granted, got {:?}", other),
        };

        let stale_req = post_json_req(
            "/api/v1/assets/register",
            serde_json::json!({
                "path": "/tmp/web-guarded-asset.rs",
                "asset_type": "script",
                "holder_agent": "owner-agent",
                "fencing_token": token + 1
            }),
        );
        let stale_resp = handle_assets_register(&stale_req, storage.as_ref());
        assert_eq!(stale_resp.status, StatusCode::CONFLICT);

        let other_req = post_json_req(
            "/api/v1/assets/register",
            serde_json::json!({
                "path": "/tmp/web-guarded-asset.rs",
                "asset_type": "script",
                "holder_agent": "other-agent"
            }),
        );
        let other_resp = handle_assets_register(&other_req, storage.as_ref());
        assert_eq!(other_resp.status, StatusCode::CONFLICT);

        let omitted_req = post_json_req(
            "/api/v1/assets/register",
            serde_json::json!({
                "path": "/tmp/web-guarded-asset.rs",
                "asset_type": "script"
            }),
        );
        let omitted_resp = handle_assets_register(&omitted_req, storage.as_ref());
        assert_eq!(omitted_resp.status, StatusCode::CONFLICT);

        let ok_req = post_json_req(
            "/api/v1/assets/register",
            serde_json::json!({
                "path": "/tmp/web-guarded-asset.rs",
                "asset_type": "script",
                "holder_agent": "owner-agent",
                "fencing_token": token
            }),
        );
        let ok_resp = handle_assets_register(&ok_req, storage.as_ref());
        assert_eq!(ok_resp.status, StatusCode::OK);
    }
}

