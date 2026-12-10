//! Web Parity API — N 元演化超图事实帧、合并谱系、可逆回滚与 AutoDream 治理端点

use std::sync::Arc;

use serde::Deserialize;

use super::query_str;
use crate::fact::frame_evolution::{
    crystallize_procedural_motifs, evolve_frame_metabolism, run_incremental_dream_cycle,
    split_entity_merge,
};
use crate::storage::models::FrameQueryFilter;
use crate::storage::StorageProvider;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

#[derive(Debug, Deserialize)]
pub struct FramesSplitBody {
    pub merge_id: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct FramesDreamBody {
    #[serde(default)]
    pub max_pairs: Option<usize>,
    #[serde(default)]
    pub with_metabolism: Option<bool>,
    #[serde(default)]
    pub stale_days: Option<i64>,
    #[serde(default)]
    pub crystallize: Option<bool>,
    #[serde(default)]
    pub min_occurrences: Option<usize>,
}

fn clean_query_opt(req: &HttpRequest, key: &str) -> Option<String> {
    let raw = query_str(req, key, "");
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn handle_memory_frames(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let limit = query_str(req, "limit", "50")
        .trim()
        .parse::<usize>()
        .unwrap_or(50)
        .clamp(1, 200);
    let all_raw = query_str(req, "all", "false");
    let l = all_raw.trim().to_ascii_lowercase();
    let include_all = l == "true" || l == "1";

    let filter = FrameQueryFilter {
        entity_ids: clean_query_opt(req, "entity")
            .map(|e| vec![e])
            .unwrap_or_default(),
        predicate: clean_query_opt(req, "predicate"),
        frame_kind: clean_query_opt(req, "kind"),
        status: clean_query_opt(req, "status"),
        source_memory_id: clean_query_opt(req, "memory_id"),
        only_indexable: !include_all,
        limit,
    };

    match storage.query_fact_frames(&filter) {
        Ok(frames) => WebResponse::success(serde_json::json!({
            "count": frames.len(),
            "limit": limit,
            "only_indexable": !include_all,
            "frames": frames,
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Query fact frames failed: {}", e),
        ),
    }
}

pub fn handle_memory_frames_lineage(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let limit = query_str(req, "limit", "50")
        .trim()
        .parse::<usize>()
        .unwrap_or(50)
        .clamp(1, 200);
    let inc_raw = query_str(req, "include_neg_cache", "true");
    let l = inc_raw.trim().to_ascii_lowercase();
    let include_neg_cache = l != "false" && l != "0";

    let lineage = match storage.list_graph_merge_lineage(limit) {
        Ok(rows) => rows,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("List graph merge lineage failed: {}", e),
            )
        }
    };
    let neg_cache = if include_neg_cache {
        match storage.list_graph_neg_cache(limit) {
            Ok(rows) => rows,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("List graph neg cache failed: {}", e),
                )
            }
        }
    } else {
        Vec::new()
    };

    WebResponse::success(serde_json::json!({
        "lineage_count": lineage.len(),
        "lineage": lineage,
        "neg_cache_count": neg_cache.len(),
        "neg_cache": neg_cache,
    }))
}

pub fn handle_memory_frames_split(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: FramesSplitBody = match req.json() {
        Ok(b) => b,
        Err(e) => {
            return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e))
        }
    };
    let merge_id = body.merge_id.trim();
    if merge_id.is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "merge_id is required");
    }
    let reason = body
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("webui manual split rollback");

    match split_entity_merge(storage.as_ref(), merge_id, reason) {
        Ok(restored_frames) => WebResponse::success(serde_json::json!({
            "merge_id": merge_id,
            "restored_frames": restored_frames,
            "reason": reason,
            "neg_cached": true,
        })),
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.contains("不存在") {
                StatusCode::NOT_FOUND
            } else if msg.contains("已") {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            WebResponse::error(status, &format!("Split merge failed: {}", msg))
        }
    }
}

pub fn handle_memory_frames_dream(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: FramesDreamBody = if req.body.is_empty() {
        FramesDreamBody::default()
    } else {
        match req.json() {
            Ok(b) => b,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid JSON: {}", e),
                )
            }
        }
    };

    let max_pairs = body.max_pairs.unwrap_or(80).clamp(1, 500);
    let dream = match run_incremental_dream_cycle(storage.as_ref(), max_pairs) {
        Ok(rep) => rep,
        Err(e) => {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("AutoDream cycle failed: {}", e),
            )
        }
    };

    let metabolism = if body.with_metabolism.unwrap_or(false) {
        let stale_days = body.stale_days.unwrap_or(30).max(1);
        match evolve_frame_metabolism(storage.as_ref(), stale_days) {
            Ok(rep) => Some(rep),
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Frame metabolism failed: {}", e),
                )
            }
        }
    } else {
        None
    };

    let crystallized_motifs = if body.crystallize.unwrap_or(false) {
        let min_occ = body.min_occurrences.unwrap_or(2).max(1);
        match crystallize_procedural_motifs(storage.as_ref(), min_occ) {
            Ok(count) => Some(count),
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Procedural crystallization failed: {}", e),
                )
            }
        }
    } else {
        None
    };

    WebResponse::success(serde_json::json!({
        "dream": dream,
        "metabolism": metabolism,
        "crystallized_motifs": crystallized_motifs,
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Instant;

    use crate::fact::frame_evolution::{compute_frame_identity_key, ingest_fact_frame};
    use crate::storage::models::{FactFrameRecord, FactFrameRoleRecord, FactNodeRecord};
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::storage::StorageProvider;
    use crate::web::http::{HttpRequest, Method, StatusCode};
    use crate::web::server::WebServer;

    fn mk_get(path: &str, params: &[(&str, &str)]) -> HttpRequest {
        let mut qp = HashMap::new();
        for (k, v) in params {
            qp.insert((*k).to_string(), (*v).to_string());
        }
        HttpRequest {
            method: Method::Get,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: qp,
            headers: HashMap::new(),
            body: Vec::new(),
        }
    }

    fn mk_post(path: &str, json: serde_json::Value) -> HttpRequest {
        HttpRequest {
            method: Method::Post,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers: [("content-type".to_string(), "application/json".to_string())]
                .into_iter()
                .collect(),
            body: serde_json::to_vec(&json).expect("serialize test body"),
        }
    }

    #[test]
    fn test_web_frames_lineage_dream_and_split_roundtrip() {
        let storage = Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite mem"));
        storage.init().expect("init");
        let start = Instant::now();

        // 1. Seed two alias-equivalent semantic nodes and one frame referencing svc:gw_short
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "svc:gateway_edge".to_string(),
                node_type: "service".to_string(),
                name: "gateway_edge".to_string(),
                label: "gateway_edge".to_string(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .expect("node 1");
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "svc:gateway-edge".to_string(),
                node_type: "service".to_string(),
                name: "gateway-edge".to_string(),
                label: "gateway-edge".to_string(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .expect("node 2");

        let mut frame = FactFrameRecord {
            frame_id: "frm-web-e2e-1".to_string(),
            frame_kind: "semantic".to_string(),
            predicate: "listens_on_port".to_string(),
            identity_key: String::new(),
            roles: vec![
                FactFrameRoleRecord {
                    role_name: "subject".to_string(),
                    entity_id: "svc:gateway_edge".to_string(),
                    role_seq: 0,
                },
                FactFrameRoleRecord {
                    role_name: "port".to_string(),
                    entity_id: "port:19443".to_string(),
                    role_seq: 1,
                },
            ],
            literals: serde_json::json!({ "port": 19443 }),
            source_memory_id: "mem-web-1".to_string(),
            source_memory_ids: vec!["mem-web-1".to_string()],
            source_span: None,
            evidence_count: 1,
            status: "active".to_string(),
            valid_from: None,
            valid_until: None,
            superseded_by: None,
            confidence: 0.9,
            salience_weight: 1.0,
            hit_count: 0,
            miss_count: 0,
            indexable: true,
            created_at: None,
            updated_at: None,
        };
        frame.identity_key = compute_frame_identity_key(&frame);
        ingest_fact_frame(storage.as_ref(), frame).expect("ingest frame");

        // Second frame anchors canonical alias svc:gateway-edge so tie-break absorbs svc:gateway_edge
        let mut frame2 = FactFrameRecord {
            frame_id: "frm-web-e2e-2".to_string(),
            frame_kind: "semantic".to_string(),
            predicate: "runs_on_host".to_string(),
            identity_key: String::new(),
            roles: vec![
                FactFrameRoleRecord {
                    role_name: "subject".to_string(),
                    entity_id: "svc:gateway-edge".to_string(),
                    role_seq: 0,
                },
                FactFrameRoleRecord {
                    role_name: "host".to_string(),
                    entity_id: "host:edge01".to_string(),
                    role_seq: 1,
                },
            ],
            literals: serde_json::json!({ "host": "edge01" }),
            source_memory_id: "mem-web-2".to_string(),
            source_memory_ids: vec!["mem-web-2".to_string()],
            source_span: None,
            evidence_count: 1,
            status: "active".to_string(),
            valid_from: None,
            valid_until: None,
            superseded_by: None,
            confidence: 0.9,
            salience_weight: 1.0,
            hit_count: 0,
            miss_count: 0,
            indexable: true,
            created_at: None,
            updated_at: None,
        };
        frame2.identity_key = compute_frame_identity_key(&frame2);
        ingest_fact_frame(storage.as_ref(), frame2).expect("ingest frame 2");

        // 2. Write auth guard check
        let unauth = WebServer::route_request_arc_with_policy(
            &mk_post("/api/v1/memories/frames/dream", serde_json::json!({})),
            storage.clone(),
            &start,
            &None,
            true,
        );
        assert_eq!(unauth.status, StatusCode::FORBIDDEN);

        // 3. Query /api/v1/memories/frames
        let r_list = WebServer::route_request_arc(
            &mk_get(
                "/api/v1/memories/frames",
                &[("predicate", "listens_on_port"), ("limit", "20")],
            ),
            storage.clone(),
            &start,
            &None,
        );
        assert_eq!(r_list.status, StatusCode::OK);
        let j_list: serde_json::Value = serde_json::from_slice(&r_list.body).expect("list json");
        assert_eq!(j_list["data"]["count"], 1);

        // 4. Trigger AutoDream
        let r_dream = WebServer::route_request_arc(
            &mk_post(
                "/api/v1/memories/frames/dream",
                serde_json::json!({
                    "max_pairs": 40,
                    "with_metabolism": true,
                    "stale_days": 30,
                    "crystallize": true
                }),
            ),
            storage.clone(),
            &start,
            &None,
        );
        assert_eq!(r_dream.status, StatusCode::OK);
        let j_dream: serde_json::Value = serde_json::from_slice(&r_dream.body).expect("dream json");
        assert_eq!(j_dream["data"]["dream"]["merged_count"], 1);
        let merge_id = j_dream["data"]["dream"]["merge_ids"][0]
            .as_str()
            .expect("merge_id present")
            .to_string();

        // 5. Inspect Lineage
        let r_lin = WebServer::route_request_arc(
            &mk_get("/api/v1/memories/frames/lineage", &[("limit", "10")]),
            storage.clone(),
            &start,
            &None,
        );
        assert_eq!(r_lin.status, StatusCode::OK);
        let j_lin: serde_json::Value = serde_json::from_slice(&r_lin.body).expect("lin json");
        assert_eq!(j_lin["data"]["lineage_count"], 1);
        assert_eq!(j_lin["data"]["lineage"][0]["merge_id"], merge_id);

        // 6. Split empty merge_id -> 400 BAD_REQUEST
        let r_bad_split = WebServer::route_request_arc(
            &mk_post(
                "/api/v1/memories/frames/split",
                serde_json::json!({ "merge_id": "   " }),
            ),
            storage.clone(),
            &start,
            &None,
        );
        assert_eq!(r_bad_split.status, StatusCode::BAD_REQUEST);

        // 7. Split valid merge_id -> 200 OK & writes neg_cache
        let r_split = WebServer::route_request_arc(
            &mk_post(
                "/api/v1/memories/frames/split",
                serde_json::json!({ "merge_id": merge_id, "reason": "web test rollback" }),
            ),
            storage.clone(),
            &start,
            &None,
        );
        assert_eq!(r_split.status, StatusCode::OK);
        let j_split: serde_json::Value = serde_json::from_slice(&r_split.body).expect("split json");
        assert_eq!(j_split["data"]["neg_cached"], true);
        assert!(j_split["data"]["restored_frames"].as_u64().unwrap_or(0) >= 1);

        let r_lin_after = WebServer::route_request_arc(
            &mk_get("/api/v1/memories/frames/lineage", &[("include_neg_cache", "true")]),
            storage.clone(),
            &start,
            &None,
        );
        let j_lin_after: serde_json::Value =
            serde_json::from_slice(&r_lin_after.body).expect("lin after json");
        assert!(j_lin_after["data"]["neg_cache_count"].as_u64().unwrap_or(0) >= 1);
        assert!(j_lin_after["data"]["lineage"][0]["reverted_at"].is_string());
    }
}
