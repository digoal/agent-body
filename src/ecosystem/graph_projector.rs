//! Reality FDW — 网关响应至宿主机 `World Graph` 声明式投影引擎 (`GatewayGraphProjector` · RFC 27)
//!
//! 无需编写 Rust 胶水代码、零新增表、零新增 SPI，即可按 `gene_pack.toml` 的 `[[sense_projectors]]`
//! 将第三方 MCP 工具返回的业务拓扑（数据库表、微服务、云资源、流水线）实时脱敏投影进
//! `fact_nodes` 与 `fact_edges`，并与宿主机既有进程/端口/文件节点建立跨界 `L1_EXPLICIT` 因果桥接。

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::ecosystem::gene_pack::{GenePackManifest, SenseProjectorSpec};
use crate::fact::manual_entry::VALID_NODE_TYPES;
use crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort;
use crate::scanner::redactor::SecretRedactor;
use crate::storage::{FactEdgeRecord, FactNodeRecord, Storage, StorageProvider};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphProjectionReport {
    pub matched_projectors: usize,
    pub nodes_upserted: usize,
    pub edges_upserted: usize,
    pub node_ids: Vec<String>,
}

pub struct GatewayGraphProjector;

impl GatewayGraphProjector {
    /// 生成确定性 FDW 节点主键：`fdw:<pack_id>:<domain_kind>:<sanitized_key>`
    pub fn canonical_node_id(pack_id: &str, domain_kind: &str, raw_key: &str) -> String {
        let safe_raw = SecretRedactor::redact_single_line(raw_key.trim());
        let key = sanitize_node_key(&safe_raw);
        format!(
            "fdw:{}:{}:{}",
            pack_id.trim(),
            domain_kind.trim(),
            if key.is_empty() { "unnamed" } else { &key }
        )
    }

    /// 对上游 MCP 工具返回载荷执行声明式图谱投影（全链路 `SecretRedactor` 脱敏 + 宿主机节点自动缝合）
    pub fn project_response(
        packs: &[GenePackManifest],
        storage: &Storage,
        upstream: &str,
        tool_name: &str,
        mcp_result: &Value,
        brain_client: &str,
    ) -> Result<GraphProjectionReport> {
        let matching: Vec<(&GenePackManifest, &SenseProjectorSpec)> = packs
            .iter()
            .flat_map(|pack| {
                pack.sense_projectors
                    .iter()
                    .map(move |spec| (pack, spec))
            })
            .filter(|(_, spec)| projector_matches(spec, upstream, tool_name))
            .collect();

        if matching.is_empty() {
            return Ok(GraphProjectionReport::default());
        }

        let Some(root_payload) = extract_structured_payload(mcp_result) else {
            return Ok(GraphProjectionReport::default());
        };

        let mut report = GraphProjectionReport::default();
        let store = storage.provider().as_ref();
        let client = if brain_client.trim().is_empty() {
            "gateway"
        } else {
            brain_client.trim()
        };

        for (pack, spec) in matching {
            report.matched_projectors += 1;
            let mut pack_nodes = 0usize;
            let mut pack_edges = 0usize;

            let Some(target_slice) = traverse_dot_path(&root_payload, &spec.items_path) else {
                continue;
            };
            let items: Vec<&Value> = match target_slice {
                Value::Array(arr) => arr.iter().collect(),
                obj @ Value::Object(_) => vec![obj],
                _ => Vec::new(),
            };

            for item in items {
                let Some(item_obj) = item.as_object() else {
                    continue;
                };
                let Some(raw_id) = extract_scalar_string(item, &spec.id_field) else {
                    continue;
                };
                let trimmed_id = raw_id.trim();
                if trimmed_id.is_empty() {
                    continue;
                }

                let node_id =
                    Self::canonical_node_id(&pack.pack.id, &spec.domain_kind, trimmed_id);
                let safe_raw_key = SecretRedactor::redact_single_line(trimmed_id);
                let raw_label = if !spec.label_field.trim().is_empty() {
                    extract_scalar_string(item, &spec.label_field)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| trimmed_id.to_string())
                } else {
                    trimmed_id.to_string()
                };
                let safe_label = SecretRedactor::redact_single_line(raw_label.trim());

                let now = Utc::now().to_rfc3339();
                let props = build_node_properties(
                    store,
                    &node_id,
                    pack,
                    spec,
                    upstream,
                    tool_name,
                    &safe_raw_key,
                    item,
                    item_obj,
                    &now,
                )?;

                let node = FactNodeRecord {
                    id: node_id.clone(),
                    node_type: spec.node_type.clone(),
                    name: safe_raw_key.clone(),
                    label: safe_label,
                    properties: Value::Object(props),
                    updated_at: Some(now.clone()),
                };
                store.upsert_fact_node(&node)?;
                pack_nodes += 1;
                report.nodes_upserted += 1;
                if !report.node_ids.contains(&node_id) {
                    report.node_ids.push(node_id.clone());
                }

                if let (Some(rel), Some(target_field)) = (
                    spec.edge_relation.as_deref(),
                    spec.edge_target_field.as_deref(),
                ) {
                    let targets = extract_target_list(item, target_field);
                    let target_node_type = spec
                        .edge_target_node_type
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(spec.node_type.as_str());
                    let target_domain_kind = spec
                        .edge_target_domain_kind
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("external_target");

                    for raw_target in targets {
                        let trimmed_target = raw_target.trim();
                        if trimmed_target.is_empty() {
                            continue;
                        }
                        let target_id = resolve_or_ensure_target_node(
                            store,
                            &pack.pack.id,
                            target_node_type,
                            target_domain_kind,
                            trimmed_target,
                            &now,
                        )?;
                        if target_id == node_id {
                            continue;
                        }
                        let edge = FactEdgeRecord {
                            id: None,
                            source_id: node_id.clone(),
                            target_id,
                            relation: rel.to_string(),
                            properties: json!({
                                "source": "reality_fdw",
                                "gene_pack_id": pack.pack.id,
                                "projector_id": spec.id,
                                "upstream": upstream.trim(),
                                "tool": tool_name.trim(),
                                "projected_at": now,
                            }),
                            confidence: 0.95,
                            evidence_tier: spec.evidence_tier.clone(),
                            weight: 1.0,
                            direction_kind: FactEdgeRecord::infer_direction_kind(rel).to_string(),
                            updated_at: Some(now.clone()),
                        };
                        store.upsert_fact_edge(&edge)?;
                        pack_edges += 1;
                        report.edges_upserted += 1;
                    }
                }
            }

            if pack_nodes > 0 || pack_edges > 0 {
                record_feature_event_with_storage_best_effort(
                    storage,
                    &pack.telemetry_kind(),
                    client,
                    &format!("{}::{}", upstream.trim(), tool_name.trim()),
                    "fdw_projected",
                    "projected",
                    &format!(
                        "projector={} nodes={} edges={}",
                        spec.id, pack_nodes, pack_edges
                    ),
                );
            }
        }

        Ok(report)
    }
}

fn projector_matches(spec: &SenseProjectorSpec, upstream: &str, tool_name: &str) -> bool {
    let up_ok = spec.upstream.trim() == "*"
        || spec
            .upstream
            .trim()
            .eq_ignore_ascii_case(upstream.trim());
    let tool_ok =
        spec.tool.trim() == "*" || spec.tool.trim().eq_ignore_ascii_case(tool_name.trim());
    up_ok && tool_ok
}

fn extract_structured_payload(mcp_result: &Value) -> Option<Value> {
    if let Some(sc) = mcp_result.get("structuredContent") {
        if sc.is_object() || sc.is_array() {
            return Some(sc.clone());
        }
    }
    if let Some(arr) = mcp_result.get("content").and_then(Value::as_array) {
        for entry in arr {
            if entry.get("type").and_then(Value::as_str) != Some("text") {
                continue;
            }
            let Some(txt) = entry.get("text").and_then(Value::as_str) else {
                continue;
            };
            let trimmed = txt.trim();
            if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
                continue;
            }
            if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                if parsed.is_object() || parsed.is_array() {
                    return Some(parsed);
                }
            }
        }
    }
    if (mcp_result.is_object() && mcp_result.get("content").is_none()) || mcp_result.is_array() {
        return Some(mcp_result.clone());
    }
    None
}

fn traverse_dot_path<'a>(root: &'a Value, dot_path: &str) -> Option<&'a Value> {
    let trimmed = dot_path.trim();
    if trimmed.is_empty() {
        return Some(root);
    }
    let mut cur = root;
    for seg in trimmed.split('.') {
        let key = seg.trim();
        if key.is_empty() {
            continue;
        }
        cur = cur.get(key)?;
    }
    Some(cur)
}

fn extract_scalar_string(item: &Value, field_path: &str) -> Option<String> {
    let val = traverse_dot_path(item, field_path)?;
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn extract_target_list(item: &Value, field_path: &str) -> Vec<String> {
    let Some(val) = traverse_dot_path(item, field_path) else {
        return Vec::new();
    };
    match val {
        Value::String(s) => vec![s.clone()],
        Value::Number(n) => vec![n.to_string()],
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_node_properties(
    store: &dyn StorageProvider,
    node_id: &str,
    pack: &GenePackManifest,
    spec: &SenseProjectorSpec,
    upstream: &str,
    tool_name: &str,
    safe_raw_key: &str,
    item: &Value,
    item_obj: &Map<String, Value>,
    now: &str,
) -> Result<Map<String, Value>> {
    let mut props = Map::new();
    if let Some(existing) = store.get_fact_node(node_id)? {
        if let Some(ex_obj) = existing.properties.as_object() {
            for (k, v) in ex_obj {
                props.insert(k.clone(), v.clone());
            }
        }
    }

    if spec.property_fields.is_empty() {
        for (k, v) in item_obj {
            if k == &spec.id_field {
                continue;
            }
            props.insert(k.clone(), SecretRedactor::redact_json_value(v));
        }
    } else {
        for field in &spec.property_fields {
            let trimmed = field.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(v) = traverse_dot_path(item, trimmed) {
                let prop_key = trimmed.rsplit('.').next().unwrap_or(trimmed).to_string();
                props.insert(prop_key, SecretRedactor::redact_json_value(v));
            }
        }
    }

    props.insert("source".to_string(), json!("reality_fdw"));
    props.insert("gene_pack_id".to_string(), json!(pack.pack.id));
    props.insert("projector_id".to_string(), json!(spec.id));
    props.insert("upstream".to_string(), json!(upstream.trim()));
    props.insert("tool".to_string(), json!(tool_name.trim()));
    props.insert("domain_kind".to_string(), json!(spec.domain_kind));
    props.insert("raw_key".to_string(), json!(safe_raw_key));
    props.insert("projected_at".to_string(), json!(now));
    Ok(props)
}

/// 优先缝合宿主机 `World Graph` 已存在的实体节点（如 `service:order-api`、`port:5432`），
/// 若不存在则创建零悬空 FDW 桩节点，确保多跳影响分析 (`traverse_fact_graph` / `FactGraphEngine`) 外键完整。
fn resolve_or_ensure_target_node(
    store: &dyn StorageProvider,
    pack_id: &str,
    target_node_type: &str,
    target_domain_kind: &str,
    raw_target: &str,
    now: &str,
) -> Result<String> {
    let safe_target = SecretRedactor::redact_single_line(raw_target.trim());

    // 1. 直接匹配既有节点 ID（如上游直接给出 `service:order-api` 或 `port:5432`）
    if store.get_fact_node(&safe_target)?.is_some() {
        return Ok(safe_target);
    }

    // 2. 尝试 `<target_node_type>:<safe_target>` 缝合宿主机标准命名空间节点
    let typed_candidate = format!("{}:{}", target_node_type, safe_target);
    if store.get_fact_node(&typed_candidate)?.is_some() {
        return Ok(typed_candidate);
    }

    // 3. 若带合法节点类型前缀（如 `service:billing-worker`），直接采用该规范 ID；否则收敛至 `fdw:<pack>:<domain>:<key>`
    let target_id = if let Some((prefix, rest)) = safe_target.split_once(':') {
        if VALID_NODE_TYPES.contains(&prefix) && !rest.trim().is_empty() {
            format!("{}:{}", prefix, sanitize_node_key(rest))
        } else {
            GatewayGraphProjector::canonical_node_id(pack_id, target_domain_kind, &safe_target)
        }
    } else {
        GatewayGraphProjector::canonical_node_id(pack_id, target_domain_kind, &safe_target)
    };

    if store.get_fact_node(&target_id)?.is_none() {
        let stub = FactNodeRecord {
            id: target_id.clone(),
            node_type: target_node_type.to_string(),
            name: safe_target.clone(),
            label: safe_target,
            properties: json!({
                "source": "reality_fdw_stub",
                "gene_pack_id": pack_id,
                "domain_kind": target_domain_kind,
                "projected_at": now,
            }),
            updated_at: Some(now.to_string()),
        };
        store.upsert_fact_node(&stub)?;
    }

    Ok(target_id)
}

fn sanitize_node_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' || ch == '/' {
            out.push(ch);
            prev_sep = false;
        } else if !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    out.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_PACK_TOML: &str = r#"
schema_version = "agent-body.gene-pack.v1"

[pack]
id = "pg-fdw-unit"
name = "PG Reality FDW Unit"
version = "0.1.0"
domain = "database.postgresql"
description = "Unit test projector"
upstreams = ["postgres"]

[scorecard]
primary_kpi = "guarded_or_verified_ratio"
counter_metric = "failed_or_bypassed_ratio"
baseline = 0.70
min_sample_size = 5
primary_threshold = 0.90
max_counter_metric = 0.05

[[sense_projectors]]
id = "tables_to_graph"
upstream = "postgres"
tool = "inspect_schema"
items_path = "tables"
node_type = "service"
domain_kind = "db_table"
id_field = "qualified_name"
label_field = "qualified_name"
property_fields = ["row_estimate", "dsn_hint"]
edge_relation = "depends_on"
edge_target_field = "consumers"
edge_target_node_type = "service"
edge_target_domain_kind = "app_service"
evidence_tier = "L1_EXPLICIT"
"#;

    #[test]
    fn test_project_response_stitches_existing_host_nodes_and_redacts_secrets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let storage = Storage::open(&dir.path().join("body.db")).expect("open storage");

        // Pre-populate a host service node `service:order-api`
        storage
            .provider()
            .upsert_fact_node(&FactNodeRecord {
                id: "service:order-api".to_string(),
                node_type: "service".to_string(),
                name: "order-api".to_string(),
                label: "Order Microservice".to_string(),
                properties: json!({"source": "host_systemd"}),
                updated_at: None,
            })
            .expect("seed host service");

        let pack = GenePackManifest::from_toml_str(SAMPLE_PACK_TOML).expect("valid pack");
        let payload = json!({
            "tables": [
                {
                    "qualified_name": "public.orders",
                    "row_estimate": 125000,
                    "dsn_hint": "postgres://admin:SuperSecretPass123!@10.0.0.8:5432/prod",
                    "consumers": ["order-api", "billing-worker"]
                }
            ]
        });
        let mcp_result = json!({
            "content": [
                { "type": "text", "text": serde_json::to_string(&payload).expect("json") }
            ]
        });

        let rep = GatewayGraphProjector::project_response(
            &[pack],
            &storage,
            "postgres",
            "inspect_schema",
            &mcp_result,
            "agy",
        )
        .expect("project");

        assert_eq!(rep.matched_projectors, 1);
        assert_eq!(rep.nodes_upserted, 1);
        assert_eq!(rep.edges_upserted, 2);

        let table_id = "fdw:pg-fdw-unit:db_table:public.orders";
        let node = storage
            .provider()
            .get_fact_node(table_id)
            .expect("query node")
            .expect("node exists");
        let dsn_prop = node
            .properties
            .get("dsn_hint")
            .and_then(Value::as_str)
            .expect("dsn_hint");
        assert!(
            !dsn_prop.contains("SuperSecretPass123!"),
            "projected property must be redacted: {dsn_prop}"
        );

        let subgraph = storage
            .provider()
            .traverse_fact_graph(table_id, 1)
            .expect("traverse 1-hop");
        let targets: Vec<&str> = subgraph.edges.iter().map(|e| e.target_id.as_str()).collect();
        // `order-api` stitched directly to pre-existing `service:order-api`!
        assert!(targets.contains(&"service:order-api"));
        // `billing-worker` created deterministic FDW stub node!
        assert!(targets.contains(&"fdw:pg-fdw-unit:app_service:billing-worker"));
    }
}
