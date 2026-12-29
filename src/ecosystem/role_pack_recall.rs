//! FDE 岗位包策略耦合五路召回与开工工牌渲染（RFC 31 M1/M2）。
//!
//! 从 `role_pack_ops.rs` 拆分独立子模块，保持每个生产文件远低于 1000 行上限。

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use anyhow::Result;
use serde_json::Value;

use crate::brief::{estimate_tokens, truncate_to_budget_clean};
use crate::ecosystem::role_pack::MAX_ROLE_BRIEF_TOKENS;
use crate::ecosystem::role_pack_ops::{
    summarize_snippet, AttachedPolicy, RoleRecallHit, RoleRecallReport,
};
use crate::ecosystem::role_pack_studio::resolve_active_role_snapshot;
use crate::scanner::asset_search::{AssetSearchEngine, AssetSearchOptions};
use crate::storage::models::{AssetRecord, FactNodeRecord};
use crate::storage::Storage;

pub fn recall_for_role(
    storage: &Storage,
    role_id: &str,
    query: &str,
    limit: usize,
    include_superseded: bool,
) -> Result<RoleRecallReport> {
    let t0 = Instant::now();
    let prefix = format!("role-pack://{role_id}/");
    let edges = storage.list_all_fact_edges(8192)?;
    let nodes = storage.list_all_fact_nodes(8192)?;
    let node_map: HashMap<String, FactNodeRecord> =
        nodes.into_iter().map(|n| (n.id.clone(), n)).collect();

    let src_prefix = format!("role_asset:{role_id}:");
    let mut superseded_ids: BTreeSet<String> = BTreeSet::new();
    for e in &edges {
        if e.relation == "supersedes" && e.source_id.starts_with(&src_prefix) {
            let status = e
                .properties
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("confirmed");
            if status == "rejected" {
                continue;
            }
            if let Some(old_id) = e.target_id.strip_prefix(&src_prefix) {
                superseded_ids.insert(old_id.to_string());
            }
        }
    }

    // 1. 收集策略挂载映射（1-hop applies_when + documented_by 反向穿透）
    let mut doc_to_guard_ids: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut entity_to_doc: HashMap<String, String> = HashMap::new();
    for e in &edges {
        if e.relation == "documented_by" && e.target_id.starts_with(&src_prefix) {
            entity_to_doc.insert(e.source_id.clone(), e.target_id.clone());
        }
    }
    let guard_prefix = format!("guard:{role_id}:");
    for e in &edges {
        if e.relation == "applies_when" && e.target_id.starts_with(&guard_prefix) {
            if e.source_id.starts_with(&src_prefix) {
                doc_to_guard_ids
                    .entry(e.source_id.clone())
                    .or_default()
                    .insert(e.target_id.clone());
            } else if let Some(doc_id) = entity_to_doc.get(&e.source_id) {
                doc_to_guard_ids
                    .entry(doc_id.clone())
                    .or_default()
                    .insert(e.target_id.clone());
            }
        }
    }

    // 2. 五路 Omni-RRF 召回 + 切片 FTS + 图谱 1-hop 标识符扩展
    let mut scores: HashMap<String, (f64, BTreeSet<String>, String)> = HashMap::new();
    let fetch_k = limit.max(8) * 4;
    let mut opts = AssetSearchOptions::new(query, fetch_k);
    opts.hybrid = false; // 确定性本地五路（exact/fuzzy/bm25/scalar/graph），无外部 embedding 网络依赖
    if let Ok(hits) = AssetSearchEngine::search(storage.provider().as_ref(), &opts) {
        for (idx, h) in hits.into_iter().enumerate() {
            if !h.asset.path.starts_with(&prefix) {
                continue;
            }
            let rrf = 1.0 / (60.0 + idx as f64 + 1.0);
            let entry = scores
                .entry(h.asset.path.clone())
                .or_insert_with(|| (0.0, BTreeSet::new(), String::new()));
            entry.0 += rrf + h.score * 0.01;
            for ch in h.matched_channels {
                entry.1.insert(ch);
            }
            if entry.2.is_empty() {
                if let Some(snip) = h.matched_snippet {
                    entry.2 = snip;
                }
            }
        }
    }

    if let Ok(seg_hits) = storage.search_asset_segments_fts(query, fetch_k, Some(&prefix)) {
        for (idx, sh) in seg_hits.into_iter().enumerate() {
            if !sh.segment.asset_path.starts_with(&prefix) {
                continue;
            }
            let rrf = 1.0 / (60.0 + idx as f64 + 1.0);
            let entry = scores
                .entry(sh.segment.asset_path.clone())
                .or_insert_with(|| (0.0, BTreeSet::new(), String::new()));
            entry.0 += rrf;
            entry.1.insert("segment_fts".to_string());
            if entry.2.is_empty() {
                entry.2 = summarize_snippet(&sh.segment.content_text, 220);
            }
        }
    }

    let query_terms = extract_query_terms(query);
    let query_lower = query.to_lowercase();

    // 2.5 图谱 1-hop 精确实体命中（table:<role>:* / api:<role>:* -> documented_by -> doc）
    let mut graph_matched_source_ids: BTreeSet<String> = BTreeSet::new();
    for (nid, node) in &node_map {
        let is_entity = nid.starts_with(&format!("table:{role_id}:"))
            || nid.starts_with(&format!("api:{role_id}:"));
        if !is_entity {
            continue;
        }
        let name_low = node.name.to_lowercase();
        if !name_low.is_empty()
            && (query_lower.contains(&name_low)
                || query_terms.iter().any(|t| name_low.contains(t.as_str())))
        {
            if let Some(doc_node_id) = entity_to_doc.get(nid) {
                if let Some(src_id) = doc_node_id.strip_prefix(&src_prefix) {
                    graph_matched_source_ids.insert(src_id.to_string());
                }
            }
        }
    }

    let role_assets: Vec<AssetRecord> = storage
        .list_assets(4096)?
        .into_iter()
        .filter(|a| a.path.starts_with(&prefix))
        .collect();
    let scan_all_bodies = role_assets.len() <= 128 || scores.len() < limit.saturating_mul(4);

    let mut asset_map: HashMap<String, AssetRecord> = HashMap::with_capacity(role_assets.len());
    for asset in role_assets {
        let source_id = asset
            .desc_kv
            .get("source_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let graph_hit = graph_matched_source_ids.contains(&source_id);
        let desc_hit = !query_terms.is_empty() && {
            let desc_low = asset.description.as_deref().unwrap_or("").to_lowercase();
            let tags_hit = asset
                .tags
                .iter()
                .any(|t| query_terms.iter().any(|q| t.to_lowercase().contains(q.as_str())));
            tags_hit || query_terms.iter().any(|q| desc_low.contains(q.as_str()))
        };
        let already_scored = scores.contains_key(&asset.path);
        if graph_hit {
            let entry = scores
                .entry(asset.path.clone())
                .or_insert_with(|| (0.0, BTreeSet::new(), String::new()));
            entry.0 += 0.03;
            entry.1.insert("graph_hop".to_string());
        }
        if already_scored || graph_hit || desc_hit || scan_all_bodies {
            let body = storage
                .get_asset_content(&asset.path)?
                .unwrap_or_default();
            let body_lower = body.to_lowercase();
            let mut hit_count = 0usize;
            for term in &query_terms {
                if body_lower.contains(term.as_str()) {
                    hit_count += 1;
                }
            }
            if hit_count > 0 || already_scored || graph_hit {
                let entry = scores
                    .entry(asset.path.clone())
                    .or_insert_with(|| (0.0, BTreeSet::new(), String::new()));
                if hit_count > 0 {
                    let ratio = hit_count as f64 / query_terms.len().max(1) as f64;
                    entry.0 += ratio * 0.05;
                    entry.1.insert("role_term_match".to_string());
                }
                if entry.2.is_empty() {
                    entry.2 = extract_best_snippet(&body, &query_terms, 240);
                }
            }
        }
        asset_map.insert(asset.path.clone(), asset);
    }

    // 3. 过滤 superseded 并按权威等级加权排序 + 挂载策略
    let mut excluded_superseded_ids = Vec::new();
    let mut ranked: Vec<RoleRecallHit> = Vec::new();
    for (asset_path, (raw_score, channels, snippet)) in scores {
        let Some(asset) = asset_map.get(&asset_path) else {
            continue;
        };
        let source_id = asset
            .desc_kv
            .get("source_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let slot = asset
            .desc_kv
            .get("slot")
            .and_then(Value::as_str)
            .unwrap_or("document")
            .to_string();
        let authority_rank = asset
            .desc_kv
            .get("authority_rank")
            .and_then(Value::as_u64)
            .unwrap_or(50) as u8;
        let is_superseded = superseded_ids.contains(&source_id);
        if is_superseded && !include_superseded {
            if !excluded_superseded_ids.contains(&source_id) {
                excluded_superseded_ids.push(source_id);
            }
            continue;
        }
        let weighted = raw_score * (1.0 + 0.005 * authority_rank as f64);
        let doc_node_id = format!("role_asset:{role_id}:{source_id}");
        let mut attached_policies = Vec::new();
        if let Some(g_ids) = doc_to_guard_ids.get(&doc_node_id) {
            for gid in g_ids {
                if let Some(gn) = node_map.get(gid) {
                    let tools = gn
                        .properties
                        .get("tools")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    attached_policies.push(AttachedPolicy {
                        policy_id: gn.name.clone(),
                        label: gn.label.clone(),
                        tier: gn
                            .properties
                            .get("tier")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        verdict: gn
                            .properties
                            .get("verdict")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        tools,
                        reason: gn
                            .properties
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    });
                }
            }
        }
        ranked.push(RoleRecallHit {
            source_id,
            slot,
            asset_path,
            authority_rank,
            score: weighted,
            matched_channels: channels.into_iter().collect(),
            snippet,
            superseded: is_superseded,
            attached_policies,
        });
    }

    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    ranked.truncate(limit.max(1));

    let latency_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let recall_outcome = if ranked.is_empty() {
        "miss"
    } else if !excluded_superseded_ids.is_empty() {
        "superseded_filtered"
    } else {
        "hit"
    };
    crate::ecosystem::role_pack_m3::emit_fde_role_telemetry(
        storage,
        "role_recall",
        recall_outcome,
        role_id,
        &format!("hits={} excluded={} {:.1}ms", ranked.len(), excluded_superseded_ids.len(), latency_ms),
    );
    if ranked.is_empty() {
        let _ = crate::ecosystem::role_pack_m3::record_fde_gap_signal(
            storage,
            role_id,
            "zero_hit",
            query,
            "recall returned 0 hits",
            serde_json::json!({ "include_superseded": include_superseded }),
        );
        crate::ecosystem::role_pack_m3::emit_fde_role_telemetry(
            storage,
            "role_gap",
            "zero_hit",
            role_id,
            query,
        );
    }

    Ok(RoleRecallReport {
        role_id: role_id.to_string(),
        query: query.to_string(),
        include_superseded,
        hits: ranked,
        excluded_superseded_ids,
        latency_ms,
    })
}

pub fn render_active_role_brief_badge(storage: &Storage, max_tokens: usize) -> Option<String> {
    let active = resolve_active_role_snapshot(storage)?;
    let sha_short: String = active.pack_sha256.chars().take(12).collect();
    let badge_cap = max_tokens
        .min(active.brief_max_tokens)
        .min(MAX_ROLE_BRIEF_TOKENS);
    if badge_cap < 40 {
        return None;
    }

    let mut lines = vec![format!(
        "## 🪪 数字员工上岗工牌\n\n**岗位**: {} (`{}` v{}) | **自治**: {} | **指纹**: `{}`",
        active.display_name, active.role_id, active.version, active.autonomy_level, sha_short
    )];
    if !active.summary.trim().is_empty() {
        lines.push(format!("- **职责**: {}", active.summary));
    }
    if !active.forbidden_actions.is_empty() {
        let items: Vec<&str> = active
            .forbidden_actions
            .iter()
            .map(String::as_str)
            .take(2)
            .collect();
        lines.push(format!("- **红线**: {}", items.join("；")));
    }
    if !active.connector_names.is_empty() {
        let names: Vec<&str> = active
            .connector_names
            .iter()
            .map(String::as_str)
            .take(5)
            .collect();
        lines.push(format!("- **系统**: {}", names.join(", ")));
    }
    lines.push(format!(
        "- **检索**: `agent-body body role recall {} \"<问题>\"`",
        active.role_id
    ));

    let mut rendered = format!("{}\n\n", lines.join("\n"));
    if estimate_tokens(&rendered) > badge_cap {
        rendered = truncate_to_budget_clean(rendered, badge_cap);
        if !rendered.ends_with('\n') {
            rendered.push('\n');
        }
        rendered.push('\n');
    }
    Some(rendered)
}

fn extract_query_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for raw in query.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '，' | '。' | '、' | '？' | '?' | ',' | ';' | '；' | ':' | '：' | '(' | ')' | '（' | '）'
            )
    }) {
        let t = raw.trim().to_lowercase();
        if t.chars().count() >= 2 && !terms.contains(&t) {
            terms.push(t);
        }
    }
    terms
}

fn extract_best_snippet(body: &str, query_terms: &[String], max_chars: usize) -> String {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let low = trimmed.to_lowercase();
        if query_terms.iter().any(|t| low.contains(t.as_str())) {
            return summarize_snippet(trimmed, max_chars);
        }
    }
    summarize_snippet(body, max_chars)
}
