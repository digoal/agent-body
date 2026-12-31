//! MCP 记忆读写与品质治理处理器（`body_memory_add` / `body_memory_search` 及 `body_state` 记忆治理子操作）。
//!
//! 1:1:1 同源映射：
//! - `memory_detail`     -> `agent-body memory detail`     -> `GET  /api/v1/memories/detail`
//! - `memory_quality`    -> `agent-body memory quality`    -> `GET  /api/v1/memories/quality`
//! - `memory_boost`      -> `agent-body memory boost`      -> `POST /api/v1/memories/boost`
//! - `memory_downweight` -> `agent-body memory downweight` -> `POST /api/v1/memories/downweight`
//! - `memory_govern`     -> `agent-body memory govern`     -> `POST /api/v1/memories/govern`

use std::sync::Arc;

use anyhow::{bail, Result};
use serde_json::Value;

use crate::memory::{
    boost_memory, downweight_memory, evaluate_memory_quality, govern_memories, inspect_memory_detail,
    MemoryBoostRequest, MemoryDownweightRequest, MemoryGovernOptions, MemoryManager,
};
use crate::storage::Storage;

use super::{
    arg_bool, arg_f32_opt, arg_str, arg_str_any_trimmed, arg_str_trimmed, arg_usize, pretty_json,
    McpToolRegistry,
};

pub(crate) fn dispatch_body_state_memory_governance(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Result<String> {
    match action {
        "memory_detail" => {
            let Some(memory_id) = arg_str_any_trimmed(args, &["memory_id", "target", "id"]) else {
                bail!("memory_detail 需要传入 memory_id");
            };
            let rep = inspect_memory_detail(
                storage,
                memory_id,
                arg_str(args, "query"),
                arg_usize(args, "limit", 50),
                arg_bool(args, "include_revisions", true),
            )?;
            pretty_json(&rep)
        }
        "memory_quality" => pretty_json(&evaluate_memory_quality(
            storage,
            arg_str(args, "tier"),
            arg_str(args, "query"),
            arg_usize(args, "limit", 50),
        )?),
        "memory_boost" => {
            let memory_id = arg_str_any_trimmed(args, &["memory_id", "target", "id"])
                .unwrap_or("")
                .to_string();
            let req = MemoryBoostRequest {
                memory_id,
                delta: arg_f32_opt(args, "delta"),
                reason: arg_str(args, "reason").map(str::to_string),
                pin: args.get("pin").and_then(|v| v.as_bool()),
                trust_level: arg_str(args, "trust_level").map(str::to_string),
                actor: Some("mcp:body_state".to_string()),
            };
            pretty_json(&boost_memory(storage, &req)?)
        }
        "memory_downweight" => {
            let memory_id = arg_str_any_trimmed(args, &["memory_id", "target", "id"])
                .unwrap_or("")
                .to_string();
            let req = MemoryDownweightRequest {
                memory_id,
                factor: arg_f32_opt(args, "factor"),
                delta: arg_f32_opt(args, "delta"),
                reason: arg_str(args, "reason").map(str::to_string),
                actor: Some("mcp:body_state".to_string()),
            };
            pretty_json(&downweight_memory(storage, &req)?)
        }
        "memory_govern" => {
            let opts = MemoryGovernOptions {
                apply: arg_bool(args, "apply", false),
                evict_threshold: arg_f32_opt(args, "evict_threshold").unwrap_or(0.35),
                decay_days: arg_f32_opt(args, "decay_days").unwrap_or(30.0),
                max_evict: arg_usize(args, "max_evict", 20),
                limit: arg_usize(args, "limit", 200),
                actor: Some("mcp:body_state".to_string()),
            };
            pretty_json(&govern_memories(storage, &opts)?)
        }
        _ => bail!("未知记忆治理 action: {action}"),
    }
}

struct ReceiptMeta<'a> {
    include: bool,
    query: &'a str,
    budget_tokens: usize,
    backend: &'a str,
    search_mode: &'a str,
    fallback_reason: Option<String>,
    raw_hit_count: usize,
    candidate_count: usize,
    hybrid_hits: Option<&'a [crate::memory::hybrid::HybridSearchResult]>,
}

fn finalize_packed_memory(packed: crate::memory::JitPackResult, meta: ReceiptMeta<'_>) -> String {
    let mut text = packed.text;
    if meta.include {
        let mut receipt = crate::memory::RecallReceipt::empty(
            meta.query,
            "",
            meta.budget_tokens,
            meta.backend,
            meta.search_mode,
        );
        receipt.tokens_used = packed.tokens_used;
        receipt.search.fallback_reason = meta.fallback_reason;
        receipt.search.raw_hit_count = meta.raw_hit_count;
        receipt.search.candidate_count = meta.candidate_count;
        receipt.delivered = match meta.hybrid_hits {
            Some(hits) => packed
                .delivered_items
                .into_iter()
                .map(|mut item| {
                    if let Some(hit) = hits.iter().find(|r| r.memory.id == item.id) {
                        item.fts_rank = hit.fts_rank;
                        item.vec_rank = hit.vec_rank;
                        item.rrf_score = Some(hit.rrf_score);
                    }
                    item
                })
                .collect(),
            None => packed.delivered_items,
        };
        receipt.omitted = packed.omitted_items;
        text.push_str(&receipt.render_markdown_block());
    }
    text
}



impl McpToolRegistry {
    pub(super) fn handle_body_memory_add(&self, args: &Value) -> Result<String> {
        let mm = MemoryManager::new(self.storage.clone());
        let mem_type = arg_str_any_trimmed(args, &["type", "memory_type", "category"]).unwrap_or("decision");
        let Some(content) = arg_str_trimmed(args, "content") else {
            bail!("缺少必填参数 content（记忆正文不能为空）");
        };
        let summary = arg_str(args, "summary");
        let expires_at = arg_str_trimmed(args, "expires_at").map(str::to_string);
        let fact_key = arg_str_trimmed(args, "fact_key");
        let explicit_evidence_tier = arg_str_trimmed(args, "evidence_tier");
        let evidence_tier = explicit_evidence_tier.unwrap_or("L3_SEMANTIC");
        let expected_epoch = args.get("expected_epoch").and_then(|v| v.as_i64());
        let tenant_scope = arg_str(args, "tenant_scope").map(str::trim).unwrap_or("");
        let mut supersedes_id = arg_str_trimmed(args, "supersedes_id").map(str::to_string);
        let expected_version = super::parse_optional_expected_version(args)?;
        let evidence_refs: Vec<String> = match args.get("evidence_refs") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|it| it.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            Some(_) => bail!("evidence_refs 必须为字符串数组"),
        };

        let cfg = crate::config::Config::load_effective_or_default();
        let is_tx_provider = cfg.memory.is_tx_provider();
        let tx_label = if cfg.memory.provider.trim().eq_ignore_ascii_case("seekdb") {
            "SeekDB MVCC"
        } else {
            "PG MVCC"
        };
        if is_tx_provider || fact_key.is_some() || expected_epoch.is_some() || !tenant_scope.is_empty()
        {
            let pg_err: Option<String> = match cfg.build_tx_memory_provider(self.storage.clone()) {
                Ok(tx_prov) => match tx_prov.tx_health() {
                    Ok(health) if health.connected => {
                        if expires_at.is_some() {
                            bail!("expires_at 暂不支持事务后端写入，请使用内置记忆存储");
                        }
                        if supersedes_id.is_some() || expected_version.is_some() {
                            bail!("supersedes_id/expected_version 暂不支持事务后端写入，请改用 fact_key + expected_epoch 或内置记忆存储");
                        }
                        let fk = fact_key
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("mcp:{}", uuid::Uuid::new_v4()));
                        let scope = if tenant_scope.is_empty() {
                            cfg.memory.effective_tx_tenant_scope().to_string()
                        } else {
                            tenant_scope.to_string()
                        };
                        let out = tx_prov.append_tx_event(&crate::memory::TxMemoryWriteInput {
                            body_id: crate::body::manifest::compute_body_id(),
                            tenant_scope: scope,
                            fact_key: fk.clone(),
                            memory_type: mem_type.to_string(),
                            content: content.to_string(),
                            summary: summary.map(str::to_string),
                            tags: evidence_refs.iter().map(|r| format!("evidence:{r}")).collect(),
                            evidence_tier: crate::memory::TxEvidenceTier::parse_str(evidence_tier),
                            salience_score: 0.75,
                            expected_epoch,
                            source_agent: Some("mcp".to_string()),
                            source_session: None,
                            embedding_ref: None,
                        })?;
                        return Ok(format!(
                            "✅ 事务级长期记忆已录入 ({}): event_id={}, fact_key={}, tx_epoch={}, retries={}",
                            tx_label, out.event_id, fk, out.tx_epoch, out.retries
                        ));
                    }
                    Ok(health) => {
                        if health.detail.trim().is_empty() {
                            Some("事务记忆后端未连通".to_string())
                        } else {
                            Some(health.detail)
                        }
                    }
                    Err(e) => Some(e.to_string()),
                },
                Err(e) => Some(e.to_string()),
            };
            let suffix = pg_err.as_deref().map(|e| format!(": {e}")).unwrap_or_default();
            if expected_epoch.is_some() {
                bail!("expected_epoch (MVCC CAS) 要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite{suffix}");
            }
            if !tenant_scope.is_empty() {
                bail!("tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite{suffix}");
            }
            if is_tx_provider && (fact_key.is_some() || explicit_evidence_tier.is_some()) {
                bail!("已配置 memory.provider=\"{}\" 但事务记忆后端不可用，拒绝静默丢弃事务专属字段{suffix}", cfg.memory.provider.trim());
            }
        }

        let mut degraded_fields = Vec::new();
        if fact_key.is_some() {
            degraded_fields.push("fact_key");
        }
        if explicit_evidence_tier.is_some() {
            degraded_fields.push("evidence_tier");
        }
        let degrade_suffix = if degraded_fields.is_empty() {
            String::new()
        } else {
            format!(
                "\n⚠️ [降级提示] 当前未启用 PostgreSQL 事务记忆后端 (provider={})，已回退至本地 SQLite 写入（fact_key 已按本地标签修订链归并）；以下 PG 专属字段未进入 MVCC 事务日志 (degraded_fields=[{}])",
                cfg.memory.provider,
                degraded_fields.join(", ")
            )
        };

        let mut local_tags = Vec::new();
        if let Some(fk) = fact_key {
            local_tags.push(format!("fact_key:{fk}"));
        }
        // 若未显式指定 supersedes_id，按 fact_key 标签（任意类型）或同主体（fact）自动解析既有活跃记忆并走修订链（置为 outdated）。
        if supersedes_id.is_none() {
            supersedes_id = mm.resolve_local_fact_supersedes(mem_type, content, fact_key);
        }

        let outcome = mm.add_with_options(
            mem_type,
            content,
            summary,
            Some("mcp"),
            local_tags,
            crate::memory::MemoryAddOptions {
                expires_at,
                supersedes_id,
                expected_version,
                evidence_refs,
            },
        )?;
        let rev_suffix = match &outcome.superseded_id {
            Some(old) => format!(", 版本: v{} (supersedes={})", outcome.version, old),
            None => format!(", 版本: v{}", outcome.version),
        };
        let ev_suffix = if outcome.evidence_refs.is_empty() {
            String::new()
        } else {
            format!(", evidence_refs=[{}]", outcome.evidence_refs.join(", "))
        };
        if outcome.contradiction_ids.is_empty() {
            Ok(format!(
                "✅ 长期记忆已录入, ID: {}{}{}{}",
                outcome.id, rev_suffix, ev_suffix, degrade_suffix
            ))
        } else {
            Ok(format!(
                "⚠️ 长期记忆已录入但因冲突自动进入隔离区 (quarantined), ID: {}{}{} | 冲突记忆: [{}] | 原因: {}{}",
                outcome.id,
                rev_suffix,
                ev_suffix,
                outcome.contradiction_ids.join(", "),
                outcome.reasons.join("; "),
                degrade_suffix
            ))
        }
    }

    pub(super) fn handle_body_memory_search(&self, args: &Value) -> Result<String> {
        let Some(query) = arg_str_trimmed(args, "query") else {
            bail!("缺少必填参数 query");
        };
        let limit = arg_usize(args, "limit", 10);
        let budget_tokens = arg_usize(args, "budget_tokens", 1200);
        let detail = crate::memory::MemoryDetailLevel::from_str_opt(arg_str(args, "detail_level"));
        let use_hybrid = arg_bool(args, "hybrid", true);
        let as_of_epoch = args.get("as_of_epoch").and_then(|v| v.as_i64());
        let include_history = arg_bool(args, "include_history", false);
        let tenant_scope = arg_str(args, "tenant_scope").unwrap_or("");
        let include_receipt = arg_bool(args, "include_receipt", false);
        let include_details = arg_bool(args, "include_details", false);

        let cfg = crate::config::Config::load_effective_or_default();
        let explicit_scope = (!tenant_scope.trim().is_empty()).then_some(tenant_scope.trim());
        let is_tx_provider = cfg.memory.is_tx_provider();
        let tx_mode = if cfg.memory.provider.trim().eq_ignore_ascii_case("seekdb") {
            "seekdb"
        } else {
            "pg_tx"
        };
        if explicit_scope.is_some() && !is_tx_provider {
            bail!(
                "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite"
            );
        }
        if as_of_epoch.is_some() || include_history || is_tx_provider {
            let tx_prov_res = cfg.build_tx_memory_provider(self.storage.clone());
            if explicit_scope.is_some() && tx_prov_res.is_err() {
                let suffix = tx_prov_res
                    .as_ref()
                    .err()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default();
                bail!(
                    "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，拒绝静默降级至 SQLite{suffix}"
                );
            }
            if let Ok(tx_prov) = tx_prov_res {
                let opts = crate::memory::TxSearchOptions {
                    tenant_scope: explicit_scope
                        .unwrap_or_else(|| cfg.memory.effective_tx_tenant_scope())
                        .to_string(),
                    as_of_epoch,
                    include_history,
                    limit,
                };
                let snap = tx_prov.search_tx(query, &opts)?;
                if explicit_scope.is_some() && snap.fallback_active {
                    bail!(
                        "tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider=\"pg_tx\"|\"seekdb\")，当前检测到后端回退，拒绝静默降级至 SQLite"
                    );
                }
                if !snap.fallback_active || as_of_epoch.is_some() || include_history {
                    let hit_count = snap.hits.len();
                    let header = format!(
                        "记忆检索结果 (事务快照 {}, snapshot_epoch={}, 共 {} 条):\n",
                        snap.backend, snap.snapshot_epoch, hit_count
                    );
                    let entries: Vec<crate::memory::JitMemoryEntry<'_>> = snap
                        .hits
                        .iter()
                        .map(|ev| crate::memory::JitMemoryEntry {
                            id: &ev.fact_key,
                            memory_type: &ev.memory_type,
                            content: &ev.content,
                            summary: None,
                            pinned: ev.evidence_tier == "L1_EXPLICIT",
                            trust_level: if ev.evidence_tier == "L1_EXPLICIT" {
                                "high"
                            } else {
                                "medium"
                            },
                            provenance: None,
                            meta_suffix: format!(
                                " [epoch:{}|{}|{}]",
                                ev.tx_epoch, ev.evidence_tier, ev.embedding_status
                            ),
                        })
                        .collect();
                    let packed = crate::memory::pack_memory_entries(
                        &header,
                        &entries,
                        budget_tokens,
                        detail,
                    );
                    return Ok(finalize_packed_memory(
                        packed,
                        ReceiptMeta {
                            include: include_receipt,
                            query,
                            budget_tokens,
                            backend: &snap.backend,
                            search_mode: tx_mode,
                            fallback_reason: None,
                            raw_hit_count: hit_count,
                            candidate_count: hit_count,
                            hybrid_hits: None,
                        },
                    ));
                }
            }
        }

        if use_hybrid {
            let engine = crate::memory::hybrid::HybridSearchEngine::new(Arc::new(self.storage.clone()));
            let (results, gate_dec, trace) = match tokio::runtime::Handle::try_current() {
                Ok(rt) if rt.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                    tokio::task::block_in_place(|| {
                        rt.block_on(engine.search_hybrid_with_gate_traced_opts(
                            query,
                            limit,
                            include_details,
                        ))
                    })?
                }
                Ok(_) => std::thread::scope(|s| {
                    s.spawn(|| -> Result<_> {
                        let local_rt = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()?;
                        local_rt.block_on(engine.search_hybrid_with_gate_traced_opts(
                            query,
                            limit,
                            include_details,
                        ))
                    })
                    .join()
                    .map_err(|_| anyhow::anyhow!("hybrid gate worker thread panicked"))?
                })?,
                Err(_) => {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    rt.block_on(engine.search_hybrid_with_gate_traced_opts(
                        query,
                        limit,
                        include_details,
                    ))?
                }
            };

            let gate_tag = if gate_dec.bypass_compacted {
                "bypass"
            } else {
                "summary"
            };
            let mode_label =
                crate::memory::hybrid::HybridSearchEngine::format_search_mode_label(
                    &trace.search_mode,
                );
            let header = format!(
                "记忆检索结果 ({}, gate={}, 共 {} 条):\n",
                mode_label,
                gate_tag,
                results.len()
            );
            let entries: Vec<crate::memory::JitMemoryEntry<'_>> = results
                .iter()
                .map(|r| {
                    let sim_str = r
                        .cosine_similarity
                        .map(|s| format!(" (语义相似度: {:.2})", s))
                        .unwrap_or_default();
                    let lineage_note =
                        crate::memory::lineage::extract_lineage_source_count(&r.memory.tags)
                            .map(|n| format!(" [明细:{n}条, 可用memory_detail展开]"))
                            .unwrap_or_default();
                    let detail_note = if r.memory.status == "archived" {
                        " [原始明细]"
                    } else {
                        ""
                    };
                    let conflict_badge = if !r.memory.contradiction_refs.is_empty() {
                        format!(" ⚠️ [CONFLICT: {} 条待核查]", r.memory.contradiction_refs.len())
                    } else {
                        String::new()
                    };
                    crate::memory::JitMemoryEntry {
                        id: &r.memory.id,
                        memory_type: &r.memory.memory_type,
                        content: &r.memory.content,
                        summary: r.memory.summary.as_deref(),
                        pinned: r.memory.pinned,
                        trust_level: &r.memory.trust_level,
                        provenance: Some(&r.memory.provenance),
                        meta_suffix: format!(
                            " [RRF: {:.4}]{}{}{}{}",
                            r.rrf_score, sim_str, lineage_note, detail_note, conflict_badge
                        ),
                    }
                })
                .collect();
            let packed =
                crate::memory::pack_memory_entries(&header, &entries, budget_tokens, detail);
            Ok(finalize_packed_memory(
                packed,
                ReceiptMeta {
                    include: include_receipt,
                    query,
                    budget_tokens,
                    backend: "sqlite",
                    search_mode: &trace.search_mode,
                    fallback_reason: trace.fallback_reason,
                    raw_hit_count: trace.raw_hit_count,
                    candidate_count: trace.candidate_count,
                    hybrid_hits: Some(&results),
                },
            ))
        } else {
            let results = MemoryManager::new(self.storage.clone()).search(query, limit)?;
            let hit_count = results.len();
            let header = format!("记忆检索结果 (FTS 纯文本, 共 {} 条):\n", hit_count);
            let entries: Vec<crate::memory::JitMemoryEntry<'_>> = results
                .iter()
                .map(|m| crate::memory::JitMemoryEntry {
                    id: &m.id,
                    memory_type: &m.memory_type,
                    content: &m.content,
                    summary: m.summary.as_deref(),
                    pinned: m.pinned,
                    trust_level: &m.trust_level,
                    provenance: Some(&m.provenance),
                    meta_suffix: String::new(),
                })
                .collect();
            let packed =
                crate::memory::pack_memory_entries(&header, &entries, budget_tokens, detail);
            Ok(finalize_packed_memory(
                packed,
                ReceiptMeta {
                    include: include_receipt,
                    query,
                    budget_tokens,
                    backend: "sqlite",
                    search_mode: "fts_only",
                    fallback_reason: None,
                    raw_hit_count: hit_count,
                    candidate_count: hit_count,
                    hybrid_hits: None,
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::extract_fact_subject;
    use serde_json::json;

    #[test]
    fn test_extract_fact_subject_delimiters_and_min_len() {
        assert_eq!(
            extract_fact_subject("本项目的发布暗号是 KX-123456").as_deref(),
            Some("本项目的发布暗号")
        );
        assert_eq!(
            extract_fact_subject("生产端口: 8080").as_deref(),
            Some("生产端口")
        );
        assert_eq!(
            extract_fact_subject("primary_db=postgres").as_deref(),
            Some("primary_db")
        );
        // 主体过短 (< 4 字符) 返回 None，避免误覆盖
        assert!(extract_fact_subject("它是旧的").is_none());
        assert!(extract_fact_subject("无分隔符的一句话").is_none());
    }

    #[test]
    fn test_auto_supersede_fact_chain_and_non_collision() {
        let dir = tempfile::tempdir().expect("tempdir");
        let storage = crate::storage::Storage::open(&dir.path().join("body.db")).expect("db");
        let reg = McpToolRegistry::new(storage.clone());

        let _ = reg
            .handle_body_memory_add(&json!({"type": "fact", "content": "本项目的发布暗号是 KX-V1"}))
            .expect("add v1");
        let _ = reg
            .handle_body_memory_add(&json!({"type": "fact", "content": "其他项目的发布暗号是 OTHER-1"}))
            .expect("add unrelated");
        let r2 = reg
            .handle_body_memory_add(&json!({"type": "fact", "content": "本项目的发布暗号是 KX-V2"}))
            .expect("add v2");
        assert!(r2.contains("supersedes="), "v2 should supersede v1: {r2}");
        let r3 = reg
            .handle_body_memory_add(&json!({"type": "fact", "content": "本项目的发布暗号是 KX-V3"}))
            .expect("add v3");
        assert!(r3.contains("supersedes="), "v3 should supersede v2: {r3}");

        let active = storage.list_all_active_memories(20).expect("list active");
        let active_contents: Vec<&str> = active.iter().map(|m| m.content.as_str()).collect();
        assert!(active_contents.contains(&"本项目的发布暗号是 KX-V3"));
        assert!(active_contents.contains(&"其他项目的发布暗号是 OTHER-1"));
        assert!(!active_contents.contains(&"本项目的发布暗号是 KX-V1"));
        assert!(!active_contents.contains(&"本项目的发布暗号是 KX-V2"));
    }
}
