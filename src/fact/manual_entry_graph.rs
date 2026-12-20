//! 事实图谱节点/边手工维护与 MCP `body_state` 动作分发（自 `manual_entry.rs` 拆分以保持模块 <1000L）。

use anyhow::Result;
use chrono::Utc;
use serde_json::{json, Map, Value};

use crate::scanner::redactor::SecretRedactor;
use crate::storage::{FactEdgeRecord, FactNodeRecord, Storage, StorageProvider};

use super::manual_entry::{
    extract_string_list, normalize_channel, record_manual_change, validate_enum,
    FactManualEntryService, ManualAssetUpsertRequest, ManualEntryError,
    ManualFactEdgeDeleteReport, ManualFactEdgeUpsertReport, ManualFactEdgeUpsertRequest,
    ManualFactNodeDeleteReport, ManualFactNodeUpsertReport, ManualFactNodeUpsertRequest,
    ManualSegmentDeleteRequest, ManualSegmentUpsertRequest, VALID_EDGE_RELATIONS,
    VALID_EVIDENCE_TIERS, VALID_NODE_TYPES,
};

impl FactManualEntryService {
    /// 手工录入或合并事实图谱节点 (`fact_nodes`)
    pub fn upsert_fact_node(
        storage: &dyn StorageProvider,
        req: ManualFactNodeUpsertRequest,
    ) -> Result<ManualFactNodeUpsertReport, ManualEntryError> {
        let node_type = validate_enum("node_type", &req.node_type, VALID_NODE_TYPES)?;
        let label_trimmed = req.label.trim();
        if label_trimmed.is_empty() {
            return Err(ManualEntryError::Validation(
                "label must not be empty".to_string(),
            ));
        }
        let channel = normalize_channel(req.channel.as_deref());
        let id = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("manual:{}:{}", node_type, uuid::Uuid::new_v4().simple()));

        let existing = storage.get_fact_node(&id)?;
        let merge = req.merge.unwrap_or(true);
        let merged = existing.is_some() && merge;
        let created = existing.is_none();

        let safe_label = SecretRedactor::redact_single_line(label_trimmed);
        let safe_name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(SecretRedactor::redact_single_line)
            .unwrap_or_else(|| {
                if merged {
                    existing
                        .as_ref()
                        .map(|n| n.name.clone())
                        .unwrap_or_else(|| safe_label.clone())
                } else {
                    safe_label.clone()
                }
            });

        let mut props = Map::new();
        if merged {
            if let Some(ref ex) = existing {
                if let Some(obj) = ex.properties.as_object() {
                    for (k, v) in obj {
                        props.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        if let Some(raw_props) = req.properties {
            let safe_props = SecretRedactor::redact_json_value(&raw_props);
            if let Some(obj) = safe_props.as_object() {
                for (k, v) in obj {
                    props.insert(k.clone(), v.clone());
                }
            } else if !safe_props.is_null() {
                return Err(ManualEntryError::Validation(
                    "properties must be a JSON object".to_string(),
                ));
            }
        }
        if let Some(sum) = req.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            props.insert(
                "summary".to_string(),
                json!(SecretRedactor::redact_single_line(sum)),
            );
        }
        let now = Utc::now().to_rfc3339();
        props.insert("source".to_string(), json!("manual"));
        props.insert("manual_channel".to_string(), json!(channel));
        props.insert("manual_updated_at".to_string(), json!(now));

        let node = FactNodeRecord {
            id: id.clone(),
            node_type,
            name: safe_name,
            label: safe_label,
            properties: Value::Object(props),
            updated_at: Some(now),
        };
        storage.upsert_fact_node(&node)?;

        record_manual_change(
            storage,
            "manual_fact_node_upsert",
            &node.id,
            format!(
                "手工{}事实节点: {} ({})",
                if created { "录入" } else { "更新" },
                node.label,
                node.node_type
            ),
            json!({"id": node.id, "node_type": node.node_type, "created": created, "merged": merged}),
            &channel,
        );

        Ok(ManualFactNodeUpsertReport {
            node,
            created,
            merged,
            channel,
        })
    }

    /// 手工删除事实图谱节点（级联清理关联边）
    pub fn delete_fact_node(
        storage: &dyn StorageProvider,
        id: &str,
        channel: Option<&str>,
    ) -> Result<ManualFactNodeDeleteReport, ManualEntryError> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return Err(ManualEntryError::Validation("id must not be empty".to_string()));
        }
        let channel = normalize_channel(channel);
        if storage.get_fact_node(trimmed)?.is_none() {
            return Err(ManualEntryError::NotFound(format!(
                "fact node '{}' not found",
                trimmed
            )));
        }
        let deleted_nodes = storage.delete_fact_node(trimmed)?;
        record_manual_change(
            storage,
            "manual_fact_node_delete",
            trimmed,
            format!("手工删除事实节点: {}", trimmed),
            json!({"id": trimmed, "deleted_nodes": deleted_nodes}),
            &channel,
        );
        Ok(ManualFactNodeDeleteReport {
            id: trimmed.to_string(),
            deleted_nodes,
            channel,
        })
    }

    /// 查询/过滤事实图谱节点
    pub fn list_fact_nodes(
        storage: &dyn StorageProvider,
        node_type: Option<&str>,
        query: Option<&str>,
        manual_only: bool,
        limit: usize,
    ) -> Result<Vec<FactNodeRecord>, ManualEntryError> {
        let clamped = limit.clamp(1, 200);
        let fetch_limit = if manual_only {
            clamped.saturating_mul(4).clamp(50, 500)
        } else {
            clamped
        };
        let mut nodes = match node_type.map(str::trim).filter(|s| !s.is_empty()) {
            Some(nt) => {
                let valid = validate_enum("node_type", nt, VALID_NODE_TYPES)?;
                storage.list_fact_nodes_by_type(&valid, fetch_limit)?
            }
            None => storage.list_all_fact_nodes(fetch_limit)?,
        };
        if manual_only {
            nodes.retain(|n| n.properties.get("source").and_then(|v| v.as_str()) == Some("manual"));
        }
        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let ql = q.to_lowercase();
            nodes.retain(|n| {
                n.id.to_lowercase().contains(&ql)
                    || n.name.to_lowercase().contains(&ql)
                    || n.label.to_lowercase().contains(&ql)
                    || n.properties
                        .get("summary")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_lowercase().contains(&ql))
                        .unwrap_or(false)
            });
        }
        nodes.truncate(clamped);
        Ok(nodes)
    }

    /// 手工录入或更新事实图谱边 (`fact_edges`，遵循 FK 与 DQ6 约束)
    pub fn upsert_fact_edge(
        storage: &dyn StorageProvider,
        req: ManualFactEdgeUpsertRequest,
    ) -> Result<ManualFactEdgeUpsertReport, ManualEntryError> {
        let source_id = req.source_id.trim().to_string();
        let target_id = req.target_id.trim().to_string();
        if source_id.is_empty() || target_id.is_empty() {
            return Err(ManualEntryError::Validation(
                "source_id and target_id must not be empty".to_string(),
            ));
        }
        if source_id == target_id {
            return Err(ManualEntryError::Validation(
                "self-loop edge is not allowed (source_id == target_id)".to_string(),
            ));
        }
        let relation = validate_enum("relation", &req.relation, VALID_EDGE_RELATIONS)?;
        let evidence_tier = match req.evidence_tier.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(t) => validate_enum("evidence_tier", t, VALID_EVIDENCE_TIERS)?,
            None => "L1_EXPLICIT".to_string(),
        };
        let weight = req.weight.unwrap_or(1.0);
        if !weight.is_finite() || weight <= 0.0 || weight > 1.0 {
            return Err(ManualEntryError::Validation(
                "weight must be in (0.0, 1.0]".to_string(),
            ));
        }
        let confidence = req.confidence.unwrap_or(1.0);
        if !confidence.is_finite() || confidence <= 0.0 || confidence > 1.0 {
            return Err(ManualEntryError::Validation(
                "confidence must be in (0.0, 1.0]".to_string(),
            ));
        }
        if storage.get_fact_node(&source_id)?.is_none() {
            return Err(ManualEntryError::NotFound(format!(
                "source fact node '{}' does not exist",
                source_id
            )));
        }
        if storage.get_fact_node(&target_id)?.is_none() {
            return Err(ManualEntryError::NotFound(format!(
                "target fact node '{}' does not exist",
                target_id
            )));
        }

        let channel = normalize_channel(req.channel.as_deref());
        let mut props = Map::new();
        if let Some(raw_props) = req.properties {
            let safe_props = SecretRedactor::redact_json_value(&raw_props);
            if let Some(obj) = safe_props.as_object() {
                for (k, v) in obj {
                    if FactEdgeRecord::RESERVED_EPISTEMIC_PROP_KEYS.contains(&k.as_str()) {
                        continue;
                    }
                    props.insert(k.clone(), v.clone());
                }
            } else if !safe_props.is_null() {
                return Err(ManualEntryError::Validation(
                    "properties must be a JSON object".to_string(),
                ));
            }
        }
        let now = Utc::now().to_rfc3339();
        props.insert("source".to_string(), json!("manual"));
        props.insert("manual_channel".to_string(), json!(channel));
        props.insert("manual_updated_at".to_string(), json!(now));

        let direction_kind = req
            .direction_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| FactEdgeRecord::infer_direction_kind(&relation).to_string());

        let edge = FactEdgeRecord {
            id: None,
            source_id: source_id.clone(),
            target_id: target_id.clone(),
            relation: relation.clone(),
            properties: Value::Object(props),
            confidence,
            evidence_tier,
            weight,
            direction_kind,
            updated_at: Some(now),
        };
        storage.upsert_fact_edge(&edge)?;

        record_manual_change(
            storage,
            "manual_fact_edge_upsert",
            &format!("{}->{}:{}", source_id, target_id, relation),
            format!("手工录入事实关系边: {} -[{}]-> {}", source_id, relation, target_id),
            json!({
                "source_id": source_id,
                "target_id": target_id,
                "relation": relation,
                "evidence_tier": edge.evidence_tier,
                "weight": edge.weight,
            }),
            &channel,
        );

        Ok(ManualFactEdgeUpsertReport { edge, channel })
    }

    /// 手工删除单条事实图谱边
    pub fn delete_fact_edge(
        storage: &Storage,
        source_id: &str,
        target_id: &str,
        relation: &str,
        channel: Option<&str>,
    ) -> Result<ManualFactEdgeDeleteReport, ManualEntryError> {
        let src = source_id.trim();
        let dst = target_id.trim();
        if src.is_empty() || dst.is_empty() {
            return Err(ManualEntryError::Validation(
                "source_id and target_id must not be empty".to_string(),
            ));
        }
        let rel = validate_enum("relation", relation, VALID_EDGE_RELATIONS)?;
        let channel = normalize_channel(channel);
        let deleted_edges = storage.delete_fact_edge(src, dst, &rel)?;
        if deleted_edges == 0 {
            return Err(ManualEntryError::NotFound(format!(
                "fact edge ({}) -[{}]-> ({}) not found",
                src, rel, dst
            )));
        }
        record_manual_change(
            storage.provider().as_ref(),
            "manual_fact_edge_delete",
            &format!("{}->{}:{}", src, dst, rel),
            format!("手工删除事实关系边: {} -[{}]-> {}", src, rel, dst),
            json!({"source_id": src, "target_id": dst, "relation": rel, "deleted_edges": deleted_edges}),
            &channel,
        );
        Ok(ManualFactEdgeDeleteReport {
            source_id: src.to_string(),
            target_id: dst.to_string(),
            relation: rel,
            deleted_edges,
            channel,
        })
    }

    /// 查询/过滤事实图谱边
    pub fn list_fact_edges(
        storage: &Storage,
        node_id: Option<&str>,
        source_id: Option<&str>,
        target_id: Option<&str>,
        relation: Option<&str>,
        manual_only: bool,
        limit: usize,
    ) -> Result<Vec<FactEdgeRecord>, ManualEntryError> {
        let clamped = limit.clamp(1, 200);
        let fetch_limit = if manual_only || node_id.is_some() {
            clamped.saturating_mul(4).clamp(50, 500)
        } else {
            clamped
        };
        let valid_rel = match relation.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => Some(validate_enum("relation", r, VALID_EDGE_RELATIONS)?),
            None => None,
        };
        let mut edges = if let Some(sp) = storage.sqlite_provider() {
            sp.list_fact_edges(valid_rel.as_deref(), source_id, target_id, fetch_limit)?
        } else {
            storage.provider().list_all_fact_edges(fetch_limit)?
        };
        if let Some(nid) = node_id.map(str::trim).filter(|s| !s.is_empty()) {
            edges.retain(|e| e.source_id == nid || e.target_id == nid);
        }
        if let Some(src) = source_id.map(str::trim).filter(|s| !s.is_empty()) {
            edges.retain(|e| e.source_id == src);
        }
        if let Some(dst) = target_id.map(str::trim).filter(|s| !s.is_empty()) {
            edges.retain(|e| e.target_id == dst);
        }
        if let Some(ref rel) = valid_rel {
            edges.retain(|e| &e.relation == rel);
        }
        if manual_only {
            edges.retain(|e| e.properties.get("source").and_then(|v| v.as_str()) == Some("manual"));
        }
        edges.truncate(clamped);
        Ok(edges)
    }
}

/// 供 `body/policy.rs` 复用的 `body_state` 事实手工维护写动作策略分类（7 个写动作均走 PDP + L3 目标扫描）。
pub fn classify_body_state_fact_manual_action(
    state_action: &str,
    args: &Value,
) -> Option<(String, Option<String>, bool)> {
    let pick = |keys: &[&str]| crate::body::policy::pick_non_empty_str(args, keys);
    match state_action {
        "fact_asset_upsert" => Some((
            "fact_asset_upsert".to_string(),
            pick(&["path", "asset_path", "target"]),
            false,
        )),
        "fact_segment_upsert" => Some((
            "fact_segment_upsert".to_string(),
            pick(&["asset_path", "path", "target"]),
            false,
        )),
        "fact_segment_delete" => Some((
            "fact_segment_delete".to_string(),
            pick(&["asset_path", "path", "segment_id", "target"]),
            false,
        )),
        "fact_node_upsert" => Some((
            "fact_node_upsert".to_string(),
            pick(&["node_id", "id", "name", "target"]),
            false,
        )),
        "fact_node_delete" => Some((
            "fact_node_delete".to_string(),
            pick(&["node_id", "id", "target"]),
            false,
        )),
        "fact_edge_upsert" | "fact_edge_delete" => Some((
            state_action.to_string(),
            pick(&["source_id", "target_id", "target"]),
            false,
        )),
        "fact_edge_feedback" => Some((
            state_action.to_string(),
            pick(&[
                "source_id",
                "target_id",
                "relation",
                "pre_state",
                "intervention",
                "post_state",
                "target",
            ]),
            false,
        )),
        _ => None,
    }
}

/// 供 MCP `body_state` 单一 match 分支转发 9 个事实手工维护动作（保持 body_handlers.rs < 1000L）
pub fn dispatch_body_state_fact_manual_action(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Result<String> {
    let provider = storage.provider().as_ref();
    let get_str = |keys: &[&str]| -> Option<String> {
        for k in keys {
            if let Some(v) = args.get(*k).and_then(|x| x.as_str()) {
                let t = v.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        None
    };

    let output = match action {
        "fact_asset_upsert" => {
            let req = ManualAssetUpsertRequest {
                path: get_str(&["path", "asset_path"]).unwrap_or_default(),
                asset_type: get_str(&["asset_type", "type"]),
                owner: get_str(&["owner"]),
                security_level: get_str(&["security_level"]),
                scan_tier: get_str(&["scan_tier"]),
                status: get_str(&["status"]),
                description: get_str(&["description", "desc"]),
                usage: get_str(&["usage"]),
                tags: args.get("tags").map(extract_string_list),
                desc_kv: args.get("desc_kv").cloned(),
                merge: args.get("merge").and_then(|v| v.as_bool()),
                fencing_token: args.get("fencing_token").and_then(|v| v.as_u64()),
                holder_agent: get_str(&["holder_agent", "agent_id"]),
                channel: Some("mcp".to_string()),
            };
            serde_json::to_value(FactManualEntryService::upsert_asset(provider, req)?)?
        }
        "fact_segment_upsert" => {
            let req = ManualSegmentUpsertRequest {
                asset_path: get_str(&["asset_path", "path"]).unwrap_or_default(),
                segment_index: args.get("segment_index").and_then(|v| v.as_i64()),
                segment_kind: get_str(&["segment_kind"]),
                modality: get_str(&["modality"]),
                title: get_str(&["title"]),
                locator: get_str(&["locator"]),
                summary: get_str(&["summary", "semantic_summary"]),
                content_text: get_str(&["content_text", "content_excerpt", "content"]),
                tags: args.get("tags").map(extract_string_list),
                ensure_asset: args.get("ensure_asset").and_then(|v| v.as_bool()),
                fencing_token: args.get("fencing_token").and_then(|v| v.as_u64()),
                holder_agent: get_str(&["holder_agent", "agent_id"]),
                channel: Some("mcp".to_string()),
            };
            serde_json::to_value(FactManualEntryService::upsert_segment(provider, req)?)?
        }
        "fact_segment_delete" => {
            let req = ManualSegmentDeleteRequest {
                asset_path: get_str(&["asset_path", "path"]).unwrap_or_default(),
                segment_id: get_str(&["segment_id"]),
                segment_index: args.get("segment_index").and_then(|v| v.as_i64()),
                delete_all: args
                    .get("delete_all")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                manual_only: args
                    .get("manual_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                fencing_token: args.get("fencing_token").and_then(|v| v.as_u64()),
                holder_agent: get_str(&["holder_agent", "agent_id"]),
                channel: Some("mcp".to_string()),
            };
            serde_json::to_value(FactManualEntryService::delete_segment(provider, req)?)?
        }
        "fact_node_upsert" => {
            let req = ManualFactNodeUpsertRequest {
                id: get_str(&["node_id", "id"]),
                node_type: get_str(&["node_type"]).unwrap_or_default(),
                name: get_str(&["name"]),
                label: get_str(&["label"]).unwrap_or_default(),
                summary: get_str(&["summary"]),
                properties: args.get("properties").cloned(),
                merge: args.get("merge").and_then(|v| v.as_bool()),
                channel: Some("mcp".to_string()),
            };
            serde_json::to_value(FactManualEntryService::upsert_fact_node(provider, req)?)?
        }
        "fact_node_delete" => {
            let id = get_str(&["node_id", "id"]).unwrap_or_default();
            serde_json::to_value(FactManualEntryService::delete_fact_node(
                provider,
                &id,
                Some("mcp"),
            )?)?
        }
        "fact_nodes_list" => {
            let node_type = get_str(&["node_type"]);
            let query = get_str(&["query", "q"]);
            let manual_only = args
                .get("manual_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let nodes = FactManualEntryService::list_fact_nodes(
                provider,
                node_type.as_deref(),
                query.as_deref(),
                manual_only,
                limit,
            )?;
            json!({"count": nodes.len(), "nodes": nodes})
        }
        "fact_edge_upsert" => {
            let req = ManualFactEdgeUpsertRequest {
                source_id: get_str(&["source_id"]).unwrap_or_default(),
                target_id: get_str(&["target_id"]).unwrap_or_default(),
                relation: get_str(&["relation"]).unwrap_or_default(),
                weight: args.get("weight").and_then(|v| v.as_f64()).map(|f| f as f32),
                confidence: args
                    .get("confidence")
                    .and_then(|v| v.as_f64())
                    .map(|f| f as f32),
                evidence_tier: get_str(&["evidence_tier"]),
                direction_kind: get_str(&["direction_kind"]),
                properties: args.get("properties").cloned(),
                channel: Some("mcp".to_string()),
            };
            serde_json::to_value(FactManualEntryService::upsert_fact_edge(provider, req)?)?
        }
        "fact_edge_delete" => {
            let source_id = get_str(&["source_id"]).unwrap_or_default();
            let target_id = get_str(&["target_id"]).unwrap_or_default();
            let relation = get_str(&["relation"]).unwrap_or_default();
            serde_json::to_value(FactManualEntryService::delete_fact_edge(
                storage,
                &source_id,
                &target_id,
                &relation,
                Some("mcp"),
            )?)?
        }
        "fact_edge_feedback" => {
            let outcome_raw = get_str(&["outcome"]).unwrap_or_default();
            let outcome = crate::fact::epistemic::EpistemicOutcome::parse(&outcome_raw)?;
            let req = crate::fact::epistemic::FactEdgeFeedbackRequest {
                source_id: get_str(&["source_id"]).unwrap_or_default(),
                target_id: get_str(&["target_id"]).unwrap_or_default(),
                relation: get_str(&["relation"]).unwrap_or_default(),
                outcome,
                evidence_weight: args.get("evidence_weight").and_then(|v| v.as_f64()),
                pre_state: get_str(&["pre_state"]),
                intervention: get_str(&["intervention"]),
                post_state: get_str(&["post_state"]),
                note: get_str(&["note"]),
                channel: Some("mcp".to_string()),
            };
            serde_json::to_value(crate::fact::epistemic::apply_fact_edge_feedback(
                provider, req,
            )?)?
        }
        "fact_edges_list" => {
            let node_id = get_str(&["node_id"]);
            let source_id = get_str(&["source_id"]);
            let target_id = get_str(&["target_id"]);
            let relation = get_str(&["relation"]);
            let manual_only = args
                .get("manual_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let edges = FactManualEntryService::list_fact_edges(
                storage,
                node_id.as_deref(),
                source_id.as_deref(),
                target_id.as_deref(),
                relation.as_deref(),
                manual_only,
                limit,
            )?;
            json!({"count": edges.len(), "edges": edges})
        }
        other => anyhow::bail!("未知事实手工录入动作: {}", other),
    };
    Ok(serde_json::to_string_pretty(&output)?)
}
