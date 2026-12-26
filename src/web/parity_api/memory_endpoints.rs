//! Web Parity API — 长期记忆、双时态 PG 事务海马体、睡眠整理与快权重审计端点
//!
//! 从 `ops_endpoints.rs` 拆出，由 `parity_api/mod.rs` 统一重导出，外部路由与 JSON 契约零变更。

use std::sync::Arc;

use serde::Deserialize;

use super::query_str;
use crate::config::Config;
use crate::memory::hybrid::HybridSearchEngine;
use crate::memory::lifecycle::MemoryLifecycleManager;
use crate::memory::MemoryManager;
use crate::storage::{Storage, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

#[derive(Debug, Deserialize)]
pub struct MemoryAddBody {
    #[serde(default, alias = "type")]
    pub memory_type: Option<String>,
    pub content: String,
    pub summary: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub fact_key: Option<String>,
    #[serde(default)]
    pub evidence_tier: Option<String>,
    #[serde(default)]
    pub expected_epoch: Option<i64>,
    #[serde(default)]
    pub tenant_scope: Option<String>,
    #[serde(default)]
    pub supersedes_id: Option<String>,
    #[serde(default)]
    pub expected_version: Option<u32>,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
}

fn revision_error_status(err_msg: &str) -> StatusCode {
    if err_msg.contains("MEMORY_VERSION_CONFLICT") {
        StatusCode::CONFLICT
    } else if err_msg.contains("MEMORY_NOT_FOUND") {
        StatusCode::NOT_FOUND
    } else if err_msg.contains("evidence_ref")
        || err_msg.contains("supersedes_id")
        || err_msg.contains("expected_version")
    {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

pub fn handle_memories_add(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: MemoryAddBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {}", e)),
    };
    if body.content.trim().is_empty() {
        return WebResponse::error(StatusCode::BAD_REQUEST, "content must not be empty");
    }
    let st = Storage::new(storage);
    let raw_type = body.memory_type.unwrap_or_else(|| "decision".to_string());
    let canonical_type = match MemoryManager::normalize_memory_type(&raw_type) {
        Ok(t) => t,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let fk_opt = body.fact_key.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let scope_opt = body.tenant_scope.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let cfg = Config::load_effective_or_default();
    let is_pg_provider = cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx");
    if is_pg_provider || fk_opt.is_some() || body.expected_epoch.is_some() || scope_opt.is_some() {
        let pg_err: Option<String> = match cfg.build_tx_memory_provider(st.clone()) {
            Ok(tx_prov) => match tx_prov.tx_health() {
                Ok(health) if health.connected => {
                    let fk = fk_opt
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("web:{}", uuid::Uuid::new_v4()));
                    let scope = scope_opt.unwrap_or(&cfg.memory.pg_tenant_scope).to_string();
                    match tx_prov.append_tx_event(&crate::memory::TxMemoryWriteInput {
                        body_id: crate::body::manifest::compute_body_id(),
                        tenant_scope: scope,
                        fact_key: fk.clone(),
                        memory_type: canonical_type.to_string(),
                        content: body.content.trim().to_string(),
                        summary: body.summary.clone(),
                        tags: vec![],
                        evidence_tier: crate::memory::TxEvidenceTier::parse_str(
                            body.evidence_tier.as_deref().unwrap_or("L3_SEMANTIC"),
                        ),
                        salience_score: 0.75,
                        expected_epoch: body.expected_epoch,
                        source_agent: Some("web_console".to_string()),
                        source_session: None,
                        embedding_ref: None,
                    }) {
                        Ok(out) => {
                            return WebResponse::success(serde_json::json!({
                                "id": format!("pgtx-ev-{}", out.event_id),
                                "event_id": out.event_id,
                                "fact_key": fk,
                                "tx_epoch": out.tx_epoch,
                                "retries": out.retries,
                                "memory_type": canonical_type,
                                "backend": "pg_tx",
                                "saved": true,
                            }));
                        }
                        Err(e) => {
                            let status = if e.to_string().contains("MVCC_EPOCH_CONFLICT") {
                                StatusCode::CONFLICT
                            } else {
                                StatusCode::INTERNAL_SERVER_ERROR
                            };
                            return WebResponse::error(
                                status,
                                &format!("Tx memory add failed: {}", e),
                            );
                        }
                    }
                }
                Ok(health) => Some(if health.detail.trim().is_empty() {
                    "PG 未连通".to_string()
                } else {
                    health.detail
                }),
                Err(e) => Some(e.to_string()),
            },
            Err(e) => Some(e.to_string()),
        };
        let suffix = pg_err.as_deref().map(|e| format!(": {e}")).unwrap_or_default();
        if body.expected_epoch.is_some() {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!(
                    "expected_epoch (MVCC CAS) 要求连通 PostgreSQL 事务记忆后端 (memory.provider=\"pg_tx\")，拒绝静默降级至 SQLite{suffix}"
                ),
            );
        }
        if scope_opt.is_some() {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!(
                    "tenant_scope 多租户隔离要求连通 PostgreSQL 事务记忆后端 (memory.provider=\"pg_tx\")，拒绝静默降级至 SQLite{suffix}"
                ),
            );
        }
        if is_pg_provider && !cfg.memory.fallback_to_sqlite {
            return WebResponse::error(
                StatusCode::BAD_REQUEST,
                &format!(
                    "已配置 memory.provider=\"pg_tx\" 且关闭 fallback_to_sqlite，PostgreSQL 事务记忆后端不可用{suffix}"
                ),
            );
        }
    }

    if body.expected_version == Some(0) {
        return WebResponse::error(StatusCode::BAD_REQUEST, "expected_version must be >= 1");
    }
    let mm = MemoryManager::new(st);
    let mut local_tags = Vec::new();
    if let Some(fk) = fk_opt {
        local_tags.push(format!("fact_key:{fk}"));
    }
    let resolved_supersedes = body
        .supersedes_id
        .or_else(|| mm.resolve_local_fact_supersedes(canonical_type, body.content.trim(), fk_opt));
    let fk_owned = fk_opt.map(str::to_string);
    match mm.add_with_options(
        canonical_type,
        body.content.trim(),
        body.summary.as_deref(),
        Some("web_console"),
        local_tags,
        crate::memory::MemoryAddOptions {
            expires_at: body.expires_at,
            supersedes_id: resolved_supersedes,
            expected_version: body.expected_version,
            evidence_refs: body.evidence_refs,
        },
    ) {
        Ok(outcome) => WebResponse::success(serde_json::json!({
            "id": outcome.id,
            "version": outcome.version,
            "superseded_id": outcome.superseded_id,
            "evidence_refs": outcome.evidence_refs,
            "contradiction_ids": outcome.contradiction_ids,
            "fact_key": fk_owned,
            "backend": "sqlite",
            "memory_type": canonical_type,
            "saved": true,
        })),
        Err(e) => {
            let msg = e.to_string();
            WebResponse::error(revision_error_status(&msg), &format!("Memory add failed: {}", msg))
        }
    }
}

fn maybe_attach_receipt(
    payload: &mut serde_json::Value,
    receipt: Option<&crate::memory::RecallReceipt>,
) {
    let Some(r) = receipt else {
        return;
    };
    if let Ok(r_val) = serde_json::to_value(r) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("receipt".to_string(), r_val);
        }
    }
}

fn build_records_receipt(
    query: &str,
    budget_tokens: usize,
    mode: &str,
    items: &[crate::storage::models::MemoryRecord],
) -> crate::memory::RecallReceipt {
    let mut receipt = crate::memory::RecallReceipt::empty(query, "", budget_tokens, "sqlite", mode);
    receipt.search.raw_hit_count = items.len();
    receipt.search.candidate_count = items.len();
    for m in items {
        let est = crate::brief::estimate_tokens(&m.content).max(1);
        receipt.tokens_used += est;
        receipt.delivered.push(crate::memory::RecallDeliveredItem {
            id: m.id.clone(),
            kind: m.memory_type.clone(),
            detail_level: "standard".to_string(),
            tokens_estimated: est,
            fts_rank: None,
            vec_rank: None,
            rrf_score: None,
        });
    }
    receipt
}

/// 搜索响应不应携带向量（单条约 37KB，对 Web/Agent 无价值），递归剔除 `embedding` 字段。
fn strip_embeddings(mut v: serde_json::Value) -> serde_json::Value {
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                m.remove("embedding");
                m.values_mut().for_each(walk);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    v
}

pub fn handle_memories_search(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let q = query_str(req, "q", "");
    let limit = query_str(req, "limit", "15")
        .parse::<usize>()
        .unwrap_or(15)
        .clamp(1, 100);
    let budget_tokens = query_str(req, "budget_tokens", "1200")
        .parse::<usize>()
        .unwrap_or(1200)
        .clamp(1, 100_000);
    let hybrid = query_str(req, "hybrid", "true") != "false";
    let as_of_epoch = query_str(req, "as_of_epoch", "").parse::<i64>().ok();
    let include_history = query_str(req, "include_history", "false") == "true";
    let tenant_scope = query_str(req, "tenant_scope", "");
    let include_receipt = matches!(
        query_str(req, "include_receipt", "false")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    );

    let cfg = Config::load_effective_or_default();
    if as_of_epoch.is_some()
        || include_history
        || cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx")
    {
        let st_tx = Storage::new(storage.clone());
        if let Ok(tx_prov) = cfg.build_tx_memory_provider(st_tx) {
            let scope = if tenant_scope.trim().is_empty() {
                cfg.memory.pg_tenant_scope.clone()
            } else {
                tenant_scope.trim().to_string()
            };
            match tx_prov.search_tx(
                q.trim(),
                &crate::memory::TxSearchOptions {
                    tenant_scope: scope,
                    as_of_epoch,
                    include_history,
                    limit,
                },
            ) {
                Ok(snap) if !snap.fallback_active || as_of_epoch.is_some() || include_history => {
                    let receipt = if include_receipt {
                        let mut r = crate::memory::RecallReceipt::empty(
                            q.trim(),
                            "",
                            budget_tokens,
                            &snap.backend,
                            "pg_tx",
                        );
                        if snap.fallback_active {
                            r.search.fallback_reason = Some("pg_tx_fallback".to_string());
                        }
                        r.search.raw_hit_count = snap.hits.len();
                        r.search.candidate_count = snap.hits.len();
                        for ev in &snap.hits {
                            let est = crate::brief::estimate_tokens(&ev.content).max(1);
                            r.tokens_used += est;
                            r.delivered.push(crate::memory::RecallDeliveredItem {
                                id: ev.fact_key.clone(),
                                kind: ev.memory_type.clone(),
                                detail_level: "standard".to_string(),
                                tokens_estimated: est,
                                fts_rank: None,
                                vec_rank: None,
                                rrf_score: None,
                            });
                        }
                        Some(r)
                    } else {
                        None
                    };
                    let mut payload = serde_json::json!({
                        "mode": snap.backend,
                        "snapshot_epoch": snap.snapshot_epoch,
                        "fallback_active": snap.fallback_active,
                        "items": snap.hits,
                    });
                    maybe_attach_receipt(&mut payload, receipt.as_ref());
                    return WebResponse::success(strip_embeddings(payload));
                }
                _ => {}
            }
        }
    }

    if q.trim().is_empty() {
        let items = storage
            .list_all_active_memories(limit.saturating_mul(2))
            .unwrap_or_default()
            .into_iter()
            .filter(|memory| memory.is_recallable())
            .take(limit)
            .collect::<Vec<_>>();
        let receipt = include_receipt.then(|| build_records_receipt("", budget_tokens, "recent", &items));
        let mut payload = serde_json::json!({
            "mode": "recent",
            "items": items,
        });
        maybe_attach_receipt(&mut payload, receipt.as_ref());
        return WebResponse::success(strip_embeddings(payload));
    }

    let st = Storage::new(storage);
    if hybrid {
        let engine = HybridSearchEngine::new(Arc::new(st));
        let fut = engine.search_hybrid_traced(q.trim(), limit);
        let results = match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                if rt.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
                    tokio::task::block_in_place(|| rt.block_on(fut))
                } else {
                    match std::thread::scope(|s| {
                        s.spawn(|| {
                            tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .map(|local_rt| local_rt.block_on(fut))
                        })
                        .join()
                    }) {
                        Ok(Ok(r)) => r,
                        Ok(Err(e)) => {
                            return WebResponse::error(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                &format!("Runtime init failed: {}", e),
                            )
                        }
                        Err(_) => {
                            return WebResponse::error(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "Hybrid search worker thread panicked",
                            )
                        }
                    }
                }
            }
            Err(_) => match tokio::runtime::Runtime::new() {
                Ok(rt) => rt.block_on(fut),
                Err(e) => {
                    return WebResponse::error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("Runtime init failed: {}", e),
                    )
                }
            },
        };
        match results {
            Ok((list, trace)) => {
                let mut payload = serde_json::json!({
                    "mode": trace.search_mode,
                    "items": list,
                });
                if let Some(ref reason) = trace.fallback_reason {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert(
                            "fallback_reason".to_string(),
                            serde_json::Value::String(reason.clone()),
                        );
                    }
                }
                if include_receipt {
                    let mut receipt = crate::memory::RecallReceipt::empty(
                        q.trim(),
                        "",
                        budget_tokens,
                        "sqlite",
                        &trace.search_mode,
                    );
                    receipt.search.fallback_reason = trace.fallback_reason;
                    receipt.search.raw_hit_count = trace.raw_hit_count;
                    receipt.search.candidate_count = trace.candidate_count;
                    for r in &list {
                        let est = crate::brief::estimate_tokens(&r.memory.content).max(1);
                        receipt.tokens_used += est;
                        receipt.delivered.push(crate::memory::RecallDeliveredItem {
                            id: r.memory.id.clone(),
                            kind: r.memory.memory_type.clone(),
                            detail_level: "standard".to_string(),
                            tokens_estimated: est,
                            fts_rank: r.fts_rank,
                            vec_rank: r.vec_rank,
                            rrf_score: Some(r.rrf_score),
                        });
                    }
                    maybe_attach_receipt(&mut payload, Some(&receipt));
                }
                WebResponse::success(strip_embeddings(payload))
            }
            Err(e) => WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Hybrid memory search failed: {}", e),
            ),
        }
    } else {
        let mm = MemoryManager::new(st);
        match mm.search(q.trim(), limit) {
            Ok(list) => {
                let receipt =
                    include_receipt.then(|| build_records_receipt(q.trim(), budget_tokens, "fts", &list));
                let mut payload = serde_json::json!({
                    "mode": "fts",
                    "items": list,
                });
                maybe_attach_receipt(&mut payload, receipt.as_ref());
                WebResponse::success(strip_embeddings(payload))
            }
            Err(e) => WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("FTS memory search failed: {}", e),
            ),
        }
    }
}

pub fn handle_memories_audit(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let st = Storage::new(storage);
    let history_id = query_str(req, "history_id", "");
    if !history_id.trim().is_empty() {
        return match crate::memory::get_memory_history(&st, history_id.trim()) {
            Ok(hist) => WebResponse::success(serde_json::json!({ "history": hist })),
            Err(e) => {
                let msg = e.to_string();
                WebResponse::error(revision_error_status(&msg), &format!("Memory history failed: {}", msg))
            }
        };
    }
    let mgr = MemoryLifecycleManager::new(&st);
    let cfg = Config::load_effective_or_default();
    let tx_health = cfg
        .build_tx_memory_provider(st.clone())
        .ok()
        .and_then(|p| p.tx_health().ok());
    let sleep_status = crate::memory::SleepCompactionOrchestrator::status(&st, &cfg);
    let fw_status = crate::memory::FastWeightOrchestrator::status(&cfg).ok();
    match mgr.audit_memories() {
        Ok(rep) => {
            if let Ok(mut val) = serde_json::to_value(&rep) {
                if let Some(obj) = val.as_object_mut() {
                    if let Some(health) = tx_health {
                        obj.insert(
                            "tx_memory_health".to_string(),
                            serde_json::to_value(&health).unwrap_or(serde_json::Value::Null),
                        );
                    }
                    obj.insert(
                        "sleep_compaction".to_string(),
                        serde_json::to_value(&sleep_status).unwrap_or(serde_json::Value::Null),
                    );
                    if let Some(fw) = fw_status {
                        obj.insert(
                            "fast_weight".to_string(),
                            serde_json::to_value(&fw).unwrap_or(serde_json::Value::Null),
                        );
                    }
                }
                return WebResponse::success(val);
            }
            WebResponse::success(rep)
        }
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Memory audit failed: {}", e),
        ),
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct MemoryAuditActionBody {
    pub archive_id: Option<String>,
    pub retire_id: Option<String>,
    pub expected_version: Option<u32>,
    pub retire_reason: Option<String>,
    pub history_id: Option<String>,
    pub tombstone_fact_key: Option<String>,
    pub sleep_action: Option<String>,
    pub force: Option<bool>,
    pub fast_weight_action: Option<String>,
    pub target_epoch: Option<i64>,
    pub snapshot_id: Option<String>,
    pub base_model_id: Option<String>,
    pub adapter_kind: Option<String>,
}

pub fn handle_memories_audit_action(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let body: MemoryAuditActionBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let st = Storage::new(storage);
    let cfg = Config::load_effective_or_default();
    let mgr = MemoryLifecycleManager::new(&st);

    if body.expected_version == Some(0) {
        return WebResponse::error(StatusCode::BAD_REQUEST, "expected_version must be >= 1");
    }

    let retire_result = if let Some(rid) = body.retire_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match crate::memory::retire_memory(
            &st,
            rid,
            body.expected_version,
            body.retire_reason.as_deref(),
            Some("web_console"),
        ) {
            Ok(out) => Some(out),
            Err(e) => {
                let msg = e.to_string();
                return WebResponse::error(revision_error_status(&msg), &format!("Retire memory failed: {}", msg));
            }
        }
    } else {
        None
    };

    let history_result = if let Some(hid) = body.history_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match crate::memory::get_memory_history(&st, hid) {
            Ok(hist) => Some(hist),
            Err(e) => {
                let msg = e.to_string();
                return WebResponse::error(revision_error_status(&msg), &format!("Memory history failed: {}", msg));
            }
        }
    } else {
        None
    };

    if let Some(aid) = body.archive_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Err(e) = mgr.archive_memory(aid) {
            return WebResponse::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Archive memory failed: {}", e),
            );
        }
    }

    let mut tombstoned_events = 0u64;
    if let Some(fk) = body.tombstone_fact_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match cfg.build_tx_memory_provider(st.clone()).and_then(|p| {
            p.tombstone_fact(
                &crate::body::manifest::compute_body_id(),
                &cfg.memory.pg_tenant_scope,
                fk,
                "web_memory_audit_tombstone",
            )
        }) {
            Ok(n) => tombstoned_events = n,
            Err(e) => {
                return WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Tombstone failed: {}", e),
                )
            }
        }
    }

    let force = body.force.unwrap_or(false);
    let sleep_result = if let Some(act) = body.sleep_action.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let res = match act.to_ascii_lowercase().as_str() {
            "status" => serde_json::to_value(crate::memory::SleepCompactionOrchestrator::status(&st, &cfg))
                .map_err(anyhow::Error::from),
            "dry_run" => crate::memory::SleepCompactionOrchestrator::execute(&st, &cfg, true, true)
                .and_then(|r| serde_json::to_value(r).map_err(anyhow::Error::from)),
            "run" => crate::memory::SleepCompactionOrchestrator::execute(&st, &cfg, false, force)
                .and_then(|r| serde_json::to_value(r).map_err(anyhow::Error::from)),
            "pause" => crate::memory::SleepCompactionOrchestrator::set_paused(&cfg.data_dir, true)
                .and_then(|_| serde_json::to_value(crate::memory::SleepCompactionOrchestrator::status(&st, &cfg)).map_err(anyhow::Error::from)),
            "resume" => crate::memory::SleepCompactionOrchestrator::set_paused(&cfg.data_dir, false)
                .and_then(|_| serde_json::to_value(crate::memory::SleepCompactionOrchestrator::status(&st, &cfg)).map_err(anyhow::Error::from)),
            other => Err(anyhow::anyhow!("未知 sleep_action '{}'", other)),
        };
        match res {
            Ok(v) => Some(v),
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        }
    } else {
        Some(serde_json::to_value(crate::memory::SleepCompactionOrchestrator::status(&st, &cfg)).unwrap_or(serde_json::Value::Null))
    };

    let fast_weight_result = if let Some(fw) = body.fast_weight_action.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match crate::memory::FastWeightOrchestrator::execute_action(
            &st,
            &cfg,
            fw,
            body.snapshot_id.as_deref(),
            body.target_epoch,
            body.base_model_id.as_deref(),
            body.adapter_kind.as_deref(),
            None,
        ) {
            Ok(v) => Some(v),
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        }
    } else {
        None
    };

    match mgr.audit_memories() {
        Ok(rep) => WebResponse::success(serde_json::json!({
            "audit": rep,
            "retire": retire_result,
            "history": history_result,
            "tombstoned_events": tombstoned_events,
            "sleep_compaction": sleep_result,
            "fast_weight": fast_weight_result,
        })),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Memory audit failed: {}", e),
        ),
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct MemoryDemoteBody {
    pub reason: Option<String>,
    pub hard: Option<bool>,
}

pub fn handle_memories_demote(
    req: &HttpRequest,
    memory_id: &str,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: MemoryDemoteBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let st = Storage::new(storage);
    let reason = body.reason.as_deref().unwrap_or("web_demote");
    let hard = body.hard.unwrap_or(false);
    match crate::memory::MemoryDemoteEngine::demote_memory(&st, memory_id, reason, hard, "web_console") {
        Ok(res) => WebResponse::success(strip_embeddings(serde_json::json!({
            "demoted": true,
            "circuit_broken": res.circuit_broken,
            "memory": res.memory,
        }))),
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.contains("MEMORY_NOT_FOUND") {
                StatusCode::NOT_FOUND
            } else if msg.contains("EMPTY_MEMORY_ID") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            WebResponse::error(status, &format!("Memory demote failed: {msg}"))
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct MemoryRestoreBody {
    pub trust_level: Option<String>,
}

pub fn handle_memories_restore(
    req: &HttpRequest,
    memory_id: &str,
    storage: Arc<dyn StorageProvider>,
) -> HttpResponse {
    let body: MemoryRestoreBody = match super::parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let st = Storage::new(storage);
    match crate::memory::MemoryDemoteEngine::restore_memory(
        &st,
        memory_id,
        body.trust_level.as_deref(),
        "web_console",
    ) {
        Ok(mem) => WebResponse::success(strip_embeddings(serde_json::json!({
            "restored": true,
            "memory": mem,
        }))),
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.contains("MEMORY_NOT_FOUND") {
                StatusCode::NOT_FOUND
            } else if msg.contains("EMPTY_MEMORY_ID") || msg.contains("INVALID_TRUST_LEVEL") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            WebResponse::error(status, &format!("Memory restore failed: {msg}"))
        }
    }
}

pub fn handle_memories_demoted(req: &HttpRequest, storage: Arc<dyn StorageProvider>) -> HttpResponse {
    let limit = query_str(req, "limit", "50")
        .parse::<usize>()
        .unwrap_or(50)
        .clamp(1, 500);
    let st = Storage::new(storage);
    match crate::memory::MemoryDemoteEngine::list_demoted(&st, limit) {
        Ok(items) => WebResponse::success(strip_embeddings(serde_json::json!({
            "count": items.len(),
            "items": items,
        }))),
        Err(e) => WebResponse::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("List demoted memories failed: {e}"),
        ),
    }
}

/// 动态路由 `/api/v1/memories/:id/demote` 与 `/api/v1/memories/:id/restore`
pub fn try_route_memory_action(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
) -> Option<HttpResponse> {
    let rest = req.path.strip_prefix("/api/v1/memories/")?;
    if let Some(raw_id) = rest.strip_suffix("/demote") {
        if !raw_id.is_empty() && !raw_id.contains('/') {
            let decoded = urlencoding::decode(raw_id)
                .map(|c| c.into_owned())
                .unwrap_or_else(|_| raw_id.to_string());
            return Some(handle_memories_demote(req, &decoded, storage));
        }
    } else if let Some(raw_id) = rest.strip_suffix("/restore") {
        if !raw_id.is_empty() && !raw_id.contains('/') {
            let decoded = urlencoding::decode(raw_id)
                .map(|c| c.into_owned())
                .unwrap_or_else(|_| raw_id.to_string());
            return Some(handle_memories_restore(req, &decoded, storage));
        }
    }
    None
}
