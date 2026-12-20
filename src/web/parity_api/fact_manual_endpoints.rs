//! Web REST endpoints for manual fact-layer metadata maintenance (MCP/CLI/WebUI 1:1:1 parity).

use super::{check_auth, query_str};
use crate::fact::{
    FactManualEntryService, ManualAssetUpsertRequest, ManualEntryError,
    ManualFactEdgeUpsertRequest, ManualFactNodeUpsertRequest, ManualSegmentDeleteRequest,
    ManualSegmentUpsertRequest,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

fn map_manual_err(err: ManualEntryError) -> HttpResponse {
    match err {
        ManualEntryError::Validation(msg) => WebResponse::error(StatusCode::BAD_REQUEST, &msg),
        ManualEntryError::Conflict(msg) => WebResponse::error(StatusCode::CONFLICT, &msg),
        ManualEntryError::NotFound(msg) => WebResponse::error(StatusCode::NOT_FOUND, &msg),
        ManualEntryError::Internal(e) => {
            WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())
        }
    }
}

fn opt_query(req: &HttpRequest, key: &str) -> Option<String> {
    let val = query_str(req, key, "");
    let trimmed = val.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn bool_query(req: &HttpRequest, key: &str) -> bool {
    matches!(
        query_str(req, key, "false").trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    )
}

/// 分发 `/api/v1/assets/segments` (POST/DELETE) 与 `/api/v1/facts/{manual/asset,nodes,edges}`
pub fn try_route_fact_manual(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let path = req.path.as_str();
    let provider = storage.provider().as_ref();

    // 写操作统一防线鉴权
    if matches!(req.method, Method::Post | Method::Delete) {
        if let Some(resp) = check_auth(req, auth_token) {
            return Some(resp);
        }
    }

    match (&req.method, path) {
        (Method::Post, "/api/v1/facts/manual/asset") => {
            let mut body: ManualAssetUpsertRequest = match req.json() {
                Ok(b) => b,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {}", e),
                    ))
                }
            };
            body.channel = Some("web".to_string());
            Some(match FactManualEntryService::upsert_asset(provider, body) {
                Ok(rep) => WebResponse::success(rep),
                Err(e) => map_manual_err(e),
            })
        }
        (Method::Post, "/api/v1/assets/segments") => {
            let mut body: ManualSegmentUpsertRequest = match req.json() {
                Ok(b) => b,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {}", e),
                    ))
                }
            };
            body.channel = Some("web".to_string());
            Some(match FactManualEntryService::upsert_segment(provider, body) {
                Ok(rep) => WebResponse::success(rep),
                Err(e) => map_manual_err(e),
            })
        }
        (Method::Delete, "/api/v1/assets/segments") => {
            let mut body = if req.body.is_empty() {
                ManualSegmentDeleteRequest {
                    asset_path: opt_query(req, "path")
                        .or_else(|| opt_query(req, "asset_path"))
                        .unwrap_or_default(),
                    segment_id: opt_query(req, "segment_id"),
                    segment_index: opt_query(req, "segment_index").and_then(|s| s.parse::<i64>().ok()),
                    delete_all: bool_query(req, "delete_all"),
                    manual_only: bool_query(req, "manual_only"),
                    fencing_token: opt_query(req, "fencing_token").and_then(|s| s.parse::<u64>().ok()),
                    holder_agent: opt_query(req, "holder_agent"),
                    channel: Some("web".to_string()),
                }
            } else {
                match req.json::<ManualSegmentDeleteRequest>() {
                    Ok(b) => b,
                    Err(e) => {
                        return Some(WebResponse::error(
                            StatusCode::BAD_REQUEST,
                            &format!("Invalid JSON: {}", e),
                        ))
                    }
                }
            };
            body.channel = Some("web".to_string());
            Some(match FactManualEntryService::delete_segment(provider, body) {
                Ok(rep) => WebResponse::success(rep),
                Err(e) => map_manual_err(e),
            })
        }
        (Method::Get, "/api/v1/facts/nodes") => {
            let node_type = opt_query(req, "node_type");
            let q = opt_query(req, "q").or_else(|| opt_query(req, "query"));
            let manual_only = bool_query(req, "manual_only");
            let limit = query_str(req, "limit", "50")
                .parse::<usize>()
                .unwrap_or(50)
                .clamp(1, 200);
            Some(
                match FactManualEntryService::list_fact_nodes(
                    provider,
                    node_type.as_deref(),
                    q.as_deref(),
                    manual_only,
                    limit,
                ) {
                    Ok(nodes) => WebResponse::success(serde_json::json!({
                        "count": nodes.len(),
                        "nodes": nodes
                    })),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        (Method::Post, "/api/v1/facts/nodes") => {
            let mut body: ManualFactNodeUpsertRequest = match req.json() {
                Ok(b) => b,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {}", e),
                    ))
                }
            };
            body.channel = Some("web".to_string());
            Some(
                match FactManualEntryService::upsert_fact_node(provider, body) {
                    Ok(rep) => WebResponse::success(rep),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        (Method::Delete, "/api/v1/facts/nodes") => {
            let id = if req.body.is_empty() {
                opt_query(req, "id")
                    .or_else(|| opt_query(req, "node_id"))
                    .unwrap_or_default()
            } else {
                match req.json::<serde_json::Value>() {
                    Ok(v) => v
                        .get("id")
                        .or_else(|| v.get("node_id"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    Err(e) => {
                        return Some(WebResponse::error(
                            StatusCode::BAD_REQUEST,
                            &format!("Invalid JSON: {}", e),
                        ))
                    }
                }
            };
            Some(
                match FactManualEntryService::delete_fact_node(provider, &id, Some("web")) {
                    Ok(rep) => WebResponse::success(rep),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        (Method::Get, "/api/v1/facts/edges") => {
            let node_id = opt_query(req, "node_id");
            let source_id = opt_query(req, "source_id");
            let target_id = opt_query(req, "target_id");
            let relation = opt_query(req, "relation");
            let manual_only = bool_query(req, "manual_only");
            let limit = query_str(req, "limit", "50")
                .parse::<usize>()
                .unwrap_or(50)
                .clamp(1, 200);
            Some(
                match FactManualEntryService::list_fact_edges(
                    storage,
                    node_id.as_deref(),
                    source_id.as_deref(),
                    target_id.as_deref(),
                    relation.as_deref(),
                    manual_only,
                    limit,
                ) {
                    Ok(edges) => WebResponse::success(serde_json::json!({
                        "count": edges.len(),
                        "edges": edges
                    })),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        (Method::Post, "/api/v1/facts/edges") => {
            let mut body: ManualFactEdgeUpsertRequest = match req.json() {
                Ok(b) => b,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {}", e),
                    ))
                }
            };
            body.channel = Some("web".to_string());
            Some(
                match FactManualEntryService::upsert_fact_edge(provider, body) {
                    Ok(rep) => WebResponse::success(rep),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        (Method::Delete, "/api/v1/facts/edges") => {
            let (source_id, target_id, relation) = if req.body.is_empty() {
                (
                    opt_query(req, "source_id").unwrap_or_default(),
                    opt_query(req, "target_id").unwrap_or_default(),
                    opt_query(req, "relation").unwrap_or_default(),
                )
            } else {
                match req.json::<serde_json::Value>() {
                    Ok(v) => (
                        v.get("source_id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        v.get("target_id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        v.get("relation").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    ),
                    Err(e) => {
                        return Some(WebResponse::error(
                            StatusCode::BAD_REQUEST,
                            &format!("Invalid JSON: {}", e),
                        ))
                    }
                }
            };
            Some(
                match FactManualEntryService::delete_fact_edge(
                    storage,
                    &source_id,
                    &target_id,
                    &relation,
                    Some("web"),
                ) {
                    Ok(rep) => WebResponse::success(rep),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        (Method::Post, "/api/v1/facts/edges/feedback") => {
            let mut body: crate::fact::epistemic::FactEdgeFeedbackRequest = match req.json() {
                Ok(b) => b,
                Err(e) => {
                    return Some(WebResponse::error(
                        StatusCode::BAD_REQUEST,
                        &format!("Invalid JSON: {}", e),
                    ))
                }
            };
            body.channel = Some("web".to_string());
            Some(
                match crate::fact::epistemic::apply_fact_edge_feedback(provider, body) {
                    Ok(rep) => WebResponse::success(rep),
                    Err(e) => map_manual_err(e),
                },
            )
        }
        _ => None,
    }
}
