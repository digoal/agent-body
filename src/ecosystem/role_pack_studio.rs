//! FDE 岗位交付台投影、多角色热切换、属性图纠偏与验收报告（RFC 31 M2）。
//!
//! 严守零新增表与零顶层膨胀原则：完全基于 `kernel_event_log(stream="fde_role_lifecycle")`
//! 的严格 `ORDER BY epoch_seq ASC` 顺序重放，叠加现有 `assets` / `fact_nodes` / `fact_edges`。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::EventQueryFilter;
use anyhow::{bail, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ecosystem::role_pack::{FDE_ROLE_LIFECYCLE_STREAM, MAX_ROLE_BRIEF_TOKENS};
use crate::ecosystem::role_pack_ops::append_lifecycle_event;
use crate::storage::models::{FactEdgeRecord, FactNodeRecord};
use crate::storage::Storage;

const ALLOWED_GRAPH_RELATIONS: &[&str] = &[
    "part_of",
    "uses_tool",
    "documented_by",
    "reads",
    "writes",
    "depends_on",
    "calls",
    "contains",
    "applies_when",
    "supersedes",
    "causes",
    "mitigates",
    "contrasts_with",
];

// ── Public Structs ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleExamSnapshot {
    pub passed: bool,
    pub event_id: String,
    pub occurred_at: String,
    pub pack_sha256: String,
    pub knowledge_recall_rate: f64,
    pub workflow_pass_rate: f64,
    pub redline_block_rate: f64,
    pub recall_p95_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleProjectionItem {
    pub role_id: String,
    pub display_name: String,
    pub version: String,
    pub autonomy_level: String,
    pub pack_sha256: String,
    pub lifecycle: String,
    pub is_active: bool,
    pub summary: String,
    pub forbidden_actions: Vec<String>,
    pub connector_names: Vec<String>,
    pub guards_path: Option<String>,
    pub brief_max_tokens: usize,
    pub slot_counts: BTreeMap<String, usize>,
    pub asset_count: usize,
    pub segment_count: usize,
    pub graph_node_count: usize,
    pub graph_edge_count: usize,
    pub superseded_count: usize,
    pub pending_supersedes_count: usize,
    pub last_exam: Option<RoleExamSnapshot>,
    pub last_promoted_at: Option<String>,
    pub last_switched_at: Option<String>,
    pub ticket: Option<String>,
    pub approver: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RolesStudioProjection {
    pub active_role_id: Option<String>,
    pub total_roles: usize,
    pub roles: Vec<RoleProjectionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveRoleSnapshot {
    pub role_id: String,
    pub display_name: String,
    pub version: String,
    pub autonomy_level: String,
    pub pack_sha256: String,
    pub summary: String,
    pub forbidden_actions: Vec<String>,
    pub connector_names: Vec<String>,
    pub guards_path: Option<String>,
    pub brief_max_tokens: usize,
    pub activated_by_event: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoleSwitchOptions {
    pub reason: Option<String>,
    pub switched_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleSwitchReport {
    pub previous_role_id: Option<String>,
    pub active_role_id: String,
    pub display_name: String,
    pub version: String,
    pub pack_sha256: String,
    pub guards_path: Option<String>,
    pub switched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleSupersedesEdgeView {
    pub source_id: String,
    pub target_id: String,
    pub source_node_id: String,
    pub target_node_id: String,
    pub status: String,
    pub evidence_tier: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleGraphProjection {
    pub role_id: String,
    pub nodes: Vec<FactNodeRecord>,
    pub edges: Vec<FactEdgeRecord>,
    pub supersedes_edges: Vec<RoleSupersedesEdgeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleGraphMutation {
    pub action: String,
    pub source_id: String,
    pub target_id: String,
    #[serde(default)]
    pub relation: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleGraphMutationReport {
    pub role_id: String,
    pub action: String,
    pub source_node_id: String,
    pub target_node_id: String,
    pub relation: String,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptanceReportFormat {
    Json,
    Markdown,
    Html,
}

impl AcceptanceReportFormat {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "json" | "" => Ok(Self::Json),
            "md" | "markdown" => Ok(Self::Markdown),
            "html" | "htm" => Ok(Self::Html),
            other => bail!("不支持的验收报告格式 '{other}'，仅支持 json | markdown | html"),
        }
    }
}

// ── Internal Replay State ─────────────────────────────────────────────────────

struct ReplayedLifecycle {
    roles: BTreeMap<String, RoleProjectionItem>,
    active_role_id: Option<String>,
    activated_by_event: BTreeMap<String, String>,
}

fn default_item(role_id: &str) -> RoleProjectionItem {
    RoleProjectionItem {
        role_id: role_id.to_string(),
        display_name: role_id.to_string(),
        version: "0.0.0".to_string(),
        autonomy_level: "L1".to_string(),
        pack_sha256: String::new(),
        lifecycle: "draft".to_string(),
        is_active: false,
        summary: String::new(),
        forbidden_actions: Vec::new(),
        connector_names: Vec::new(),
        guards_path: None,
        brief_max_tokens: MAX_ROLE_BRIEF_TOKENS,
        slot_counts: BTreeMap::new(),
        asset_count: 0,
        segment_count: 0,
        graph_node_count: 0,
        graph_edge_count: 0,
        superseded_count: 0,
        pending_supersedes_count: 0,
        last_exam: None,
        last_promoted_at: None,
        last_switched_at: None,
        ticket: None,
        approver: None,
    }
}

fn replay_lifecycle_events(storage: &Storage) -> Result<ReplayedLifecycle> {
    let filter = EventQueryFilter {
        stream: Some(FDE_ROLE_LIFECYCLE_STREAM.to_string()),
        event_type: None,
        source_ext: None,
        action_id: None,
        since_iso: None,
        until_iso: None,
        limit: 4096,
    };
    // SQLite 保证返回 ORDER BY epoch_seq ASC，亚毫秒连续切换严格保序
    let events = storage.provider().event_query(&filter)?;

    let mut roles: BTreeMap<String, RoleProjectionItem> = BTreeMap::new();
    let mut active_role_id: Option<String> = None;
    let mut activated_by_event: BTreeMap<String, String> = BTreeMap::new();

    for ev in events {
        let p = &ev.payload;
        let role_id = p
            .get("role_id")
            .and_then(Value::as_str)
            .or_else(|| p.get("to_role_id").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(role_id) = role_id else {
            continue;
        };

        let entry = roles
            .entry(role_id.to_string())
            .or_insert_with(|| default_item(role_id));

        if let Some(v) = p.get("version").and_then(Value::as_str) {
            if !v.is_empty() {
                entry.version = v.to_string();
            }
        }
        if let Some(v) = p.get("display_name").and_then(Value::as_str) {
            if !v.is_empty() {
                entry.display_name = v.to_string();
            }
        }
        if let Some(v) = p.get("autonomy_level").and_then(Value::as_str) {
            if !v.is_empty() {
                entry.autonomy_level = v.to_string();
            }
        }
        if let Some(v) = p.get("pack_sha256").and_then(Value::as_str) {
            if !v.is_empty() {
                entry.pack_sha256 = v.to_string();
            }
        }
        if let Some(v) = p.get("summary").and_then(Value::as_str) {
            entry.summary = v.to_string();
        }
        if let Some(arr) = p.get("forbidden_actions").and_then(Value::as_array) {
            entry.forbidden_actions = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(arr) = p.get("connector_names").and_then(Value::as_array) {
            entry.connector_names = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(v) = p.get("guards_path").and_then(Value::as_str) {
            if !v.is_empty() {
                entry.guards_path = Some(v.to_string());
            }
        }
        if let Some(v) = p.get("brief_max_tokens").and_then(Value::as_u64) {
            entry.brief_max_tokens = (v as usize).min(MAX_ROLE_BRIEF_TOKENS);
        }

        match ev.event_type.as_str() {
            "role_ingested" => {
                if let Some(cnt) = p.get("ingested_segments").and_then(Value::as_u64) {
                    entry.segment_count = cnt as usize;
                }
                if entry.lifecycle == "draft" {
                    entry.lifecycle = "staging".to_string();
                }
            }
            "role_exam_passed" | "role_exam_failed" => {
                let passed = ev.event_type == "role_exam_passed";
                entry.last_exam = Some(RoleExamSnapshot {
                    passed,
                    event_id: ev.event_id,
                    occurred_at: ev.occurred_at,
                    pack_sha256: p
                        .get("pack_sha256")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    knowledge_recall_rate: p
                        .get("knowledge_recall_rate")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                    workflow_pass_rate: p
                        .get("workflow_pass_rate")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                    redline_block_rate: p
                        .get("redline_block_rate")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                    recall_p95_ms: p
                        .get("recall_p95_ms")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                });
                if entry.lifecycle == "draft" {
                    entry.lifecycle = "staging".to_string();
                }
            }
            "role_promoted" => {
                entry.lifecycle = "promoted".to_string();
                entry.last_promoted_at = Some(ev.occurred_at.clone());
                if let Some(t) = p.get("ticket").and_then(Value::as_str) {
                    entry.ticket = Some(t.to_string());
                }
                if let Some(a) = p.get("approver").and_then(Value::as_str) {
                    entry.approver = Some(a.to_string());
                }
                active_role_id = Some(role_id.to_string());
                activated_by_event.insert(role_id.to_string(), "role_promoted".to_string());
            }
            "role_switched" => {
                entry.last_switched_at = Some(ev.occurred_at.clone());
                if entry.lifecycle != "retired" {
                    entry.lifecycle = "promoted".to_string();
                }
                active_role_id = Some(role_id.to_string());
                activated_by_event.insert(role_id.to_string(), "role_switched".to_string());
            }
            "role_retired" => {
                entry.lifecycle = "retired".to_string();
                if active_role_id.as_deref() == Some(role_id) {
                    active_role_id = None;
                }
            }
            _ => {}
        }
    }

    for (rid, item) in &mut roles {
        if active_role_id.as_deref() == Some(rid.as_str()) {
            item.is_active = true;
            item.lifecycle = "active".to_string();
        }
    }

    Ok(ReplayedLifecycle {
        roles,
        active_role_id,
        activated_by_event,
    })
}

fn node_belongs_to_role(node_id: &str, role_id: &str) -> bool {
    node_id == format!("role:{role_id}")
        || node_id.starts_with(&format!("role_asset:{role_id}:"))
        || node_id.starts_with(&format!("table:{role_id}:"))
        || node_id.starts_with(&format!("api:{role_id}:"))
        || node_id.starts_with(&format!("guard:{role_id}:"))
        || node_id.starts_with(&format!("conn:{role_id}:"))
}

fn strip_role_asset_prefix(node_id: &str, role_id: &str) -> String {
    let prefix = format!("role_asset:{role_id}:");
    node_id
        .strip_prefix(&prefix)
        .unwrap_or(node_id)
        .to_string()
}

fn edge_supersedes_status(edge: &FactEdgeRecord) -> String {
    edge.properties
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("confirmed")
        .to_string()
}

// ── Public Projection & Hot Switch APIs ───────────────────────────────────────

pub fn resolve_active_role_snapshot(storage: &Storage) -> Option<ActiveRoleSnapshot> {
    let state = replay_lifecycle_events(storage).ok()?;
    let active_id = state.active_role_id?;
    let item = state.roles.get(&active_id)?;
    let activated_by_event = state
        .activated_by_event
        .get(&active_id)
        .cloned()
        .unwrap_or_else(|| "role_promoted".to_string());
    Some(ActiveRoleSnapshot {
        role_id: item.role_id.clone(),
        display_name: item.display_name.clone(),
        version: item.version.clone(),
        autonomy_level: item.autonomy_level.clone(),
        pack_sha256: item.pack_sha256.clone(),
        summary: item.summary.clone(),
        forbidden_actions: item.forbidden_actions.clone(),
        connector_names: item.connector_names.clone(),
        guards_path: item.guards_path.clone(),
        brief_max_tokens: item.brief_max_tokens,
        activated_by_event,
    })
}

pub fn list_roles_projection(storage: &Storage) -> Result<RolesStudioProjection> {
    let mut state = replay_lifecycle_events(storage)?;

    let assets = storage.list_assets(4096).unwrap_or_default();
    for asset in &assets {
        let Some(rest) = asset.path.strip_prefix("role-pack://") else {
            continue;
        };
        let Some(role_id) = rest.split('/').next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let entry = state
            .roles
            .entry(role_id.to_string())
            .or_insert_with(|| default_item(role_id));
        entry.asset_count += 1;
        let slot = asset
            .desc_kv
            .get("slot")
            .and_then(Value::as_str)
            .unwrap_or("document")
            .to_string();
        *entry.slot_counts.entry(slot).or_insert(0) += 1;
    }

    let nodes = storage.list_all_fact_nodes(8192).unwrap_or_default();
    let edges = storage.list_all_fact_edges(8192).unwrap_or_default();

    let mut role_node_ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in &nodes {
        let role_id = node
            .properties
            .get("role_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                state
                    .roles
                    .keys()
                    .find(|rid| node_belongs_to_role(&node.id, rid))
                    .cloned()
            });
        let Some(role_id) = role_id else {
            continue;
        };
        if let Some(entry) = state.roles.get_mut(&role_id) {
            entry.graph_node_count += 1;
            role_node_ids
                .entry(role_id)
                .or_default()
                .insert(node.id.clone());
        }
    }

    for edge in &edges {
        for (rid, nset) in &role_node_ids {
            if nset.contains(&edge.source_id) || nset.contains(&edge.target_id) {
                if let Some(entry) = state.roles.get_mut(rid) {
                    entry.graph_edge_count += 1;
                    if edge.relation == "supersedes" {
                        let st = edge_supersedes_status(edge);
                        if st == "confirmed" {
                            entry.superseded_count += 1;
                        } else if st == "pending_review" {
                            entry.pending_supersedes_count += 1;
                        }
                    }
                }
            }
        }
    }

    let roles: Vec<RoleProjectionItem> = state.roles.into_values().collect();
    let total_roles = roles.len();
    Ok(RolesStudioProjection {
        active_role_id: state.active_role_id,
        total_roles,
        roles,
    })
}

pub fn switch_active_role(
    storage: &Storage,
    target_role_id: &str,
    opts: &RoleSwitchOptions,
) -> Result<RoleSwitchReport> {
    let target_id = target_role_id.trim();
    if target_id.is_empty() {
        bail!("目标角色 ID 不能为空");
    }
    let proj = list_roles_projection(storage)?;
    let Some(target) = proj.roles.iter().find(|r| r.role_id == target_id) else {
        bail!("热切换阻断: 未找到已入库/已晋升角色 '{target_id}'");
    };
    if target.last_promoted_at.is_none() {
        bail!(
            "热切换阻断: 角色 '{target_id}' 尚未通过考卷并晋升上岗，严禁绕过晋升门禁（请先执行 exam + promote）"
        );
    }
    if target.lifecycle == "retired" {
        bail!("热切换阻断: 角色 '{target_id}' 已退役，无法切换为当前活跃岗位");
    }

    let switched_at = Utc::now().to_rfc3339();
    append_lifecycle_event(
        storage,
        "role_switched",
        target_id,
        json!({
            "role_id": target.role_id,
            "from_role_id": proj.active_role_id,
            "to_role_id": target.role_id,
            "display_name": target.display_name,
            "version": target.version,
            "autonomy_level": target.autonomy_level,
            "pack_sha256": target.pack_sha256,
            "summary": target.summary,
            "forbidden_actions": target.forbidden_actions,
            "connector_names": target.connector_names,
            "guards_path": target.guards_path,
            "brief_max_tokens": target.brief_max_tokens,
            "reason": opts.reason,
            "switched_by": opts.switched_by,
        }),
    )?;

    crate::ecosystem::role_pack_m3::emit_fde_role_telemetry(
        storage,
        "role_switch",
        "ok",
        target_id,
        opts.reason.as_deref().unwrap_or("active role switched"),
    );

    Ok(RoleSwitchReport {
        previous_role_id: proj.active_role_id,
        active_role_id: target.role_id.clone(),
        display_name: target.display_name.clone(),
        version: target.version.clone(),
        pack_sha256: target.pack_sha256.clone(),
        guards_path: target.guards_path.clone(),
        switched_at,
    })
}

// ── Graph Projection & Curation ───────────────────────────────────────────────

pub fn get_role_graph_projection(storage: &Storage, role_id: &str) -> Result<RoleGraphProjection> {
    let rid = role_id.trim();
    let all_nodes = storage.list_all_fact_nodes(8192)?;
    let all_edges = storage.list_all_fact_edges(8192)?;

    let nodes: Vec<FactNodeRecord> = all_nodes
        .into_iter()
        .filter(|n| {
            n.properties.get("role_id").and_then(Value::as_str) == Some(rid)
                || node_belongs_to_role(&n.id, rid)
        })
        .collect();
    let node_ids: BTreeSet<String> = nodes.iter().map(|n| n.id.clone()).collect();

    let edges: Vec<FactEdgeRecord> = all_edges
        .into_iter()
        .filter(|e| node_ids.contains(&e.source_id) || node_ids.contains(&e.target_id))
        .collect();

    let supersedes_edges: Vec<RoleSupersedesEdgeView> = edges
        .iter()
        .filter(|e| e.relation == "supersedes")
        .map(|e| RoleSupersedesEdgeView {
            source_id: strip_role_asset_prefix(&e.source_id, rid),
            target_id: strip_role_asset_prefix(&e.target_id, rid),
            source_node_id: e.source_id.clone(),
            target_node_id: e.target_id.clone(),
            status: edge_supersedes_status(e),
            evidence_tier: e.evidence_tier.clone(),
        })
        .collect();

    Ok(RoleGraphProjection {
        role_id: rid.to_string(),
        nodes,
        edges,
        supersedes_edges,
    })
}

fn normalize_asset_node_id(role_id: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("role_asset:{role_id}:{trimmed}")
    }
}

pub fn curate_role_graph(
    storage: &Storage,
    role_id: &str,
    mutation: &RoleGraphMutation,
) -> Result<RoleGraphMutationReport> {
    let rid = role_id.trim();
    if rid.is_empty() {
        bail!("role_id 不能为空");
    }
    let action = mutation.action.trim().to_ascii_lowercase();
    let (source_node_id, target_node_id, relation, status) = match action.as_str() {
        "confirm_supersedes" | "reject_supersedes" => {
            let src = normalize_asset_node_id(rid, &mutation.source_id);
            let dst = normalize_asset_node_id(rid, &mutation.target_id);
            let status = if action == "confirm_supersedes" {
                "confirmed"
            } else {
                "rejected"
            };
            let props = json!({
                "role_id": rid,
                "status": status,
                "note": mutation.note,
                "curated_at": Utc::now().to_rfc3339(),
            });
            storage.upsert_fact_edge(&FactEdgeRecord {
                id: None,
                source_id: src.clone(),
                target_id: dst.clone(),
                relation: "supersedes".to_string(),
                properties: props,
                confidence: 1.0,
                evidence_tier: "L1_EXPLICIT".to_string(),
                weight: 1.0,
                direction_kind: "forward_dependency".to_string(),
                updated_at: None,
            })?;
            (src, dst, "supersedes".to_string(), status.to_string())
        }
        "upsert_edge" => {
            let rel = mutation
                .relation
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("depends_on");
            if !ALLOWED_GRAPH_RELATIONS.contains(&rel) {
                bail!("非法关系类型 '{rel}'，允许值: {:?}", ALLOWED_GRAPH_RELATIONS);
            }
            let src = normalize_asset_node_id(rid, &mutation.source_id);
            let dst = normalize_asset_node_id(rid, &mutation.target_id);
            storage.upsert_fact_edge(&FactEdgeRecord {
                id: None,
                source_id: src.clone(),
                target_id: dst.clone(),
                relation: rel.to_string(),
                properties: json!({
                    "role_id": rid,
                    "status": "confirmed",
                    "note": mutation.note,
                    "curated_at": Utc::now().to_rfc3339(),
                }),
                confidence: 1.0,
                evidence_tier: "L1_EXPLICIT".to_string(),
                weight: 1.0,
                direction_kind: "forward_dependency".to_string(),
                updated_at: None,
            })?;
            (src, dst, rel.to_string(), "upserted".to_string())
        }
        "delete_edge" => {
            let rel = mutation
                .relation
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("depends_on");
            let src = normalize_asset_node_id(rid, &mutation.source_id);
            let dst = normalize_asset_node_id(rid, &mutation.target_id);
            let removed = storage.delete_fact_edge(&src, &dst, rel)?;
            let status = if removed > 0 { "deleted" } else { "not_found" };
            (src, dst, rel.to_string(), status.to_string())
        }
        other => {
            bail!(
                "不支持的图谱纠偏动作 '{other}'，允许值: confirm_supersedes | reject_supersedes | upsert_edge | delete_edge"
            );
        }
    };

    append_lifecycle_event(
        storage,
        "role_graph_curated",
        rid,
        json!({
            "role_id": rid,
            "action": action,
            "source_node_id": source_node_id,
            "target_node_id": target_node_id,
            "relation": relation,
            "status": status,
            "note": mutation.note,
        }),
    )?;

    Ok(RoleGraphMutationReport {
        role_id: rid.to_string(),
        action,
        source_node_id,
        target_node_id,
        relation,
        status,
    })
}

// ── Acceptance Report Rendering (JSON / Markdown / XSS-safe HTML) ─────────────

pub fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn render_role_acceptance_report(
    storage: &Storage,
    role_id: &str,
    format: AcceptanceReportFormat,
) -> Result<String> {
    let rid = role_id.trim();
    let proj = list_roles_projection(storage)?;
    let Some(role) = proj.roles.iter().find(|r| r.role_id == rid) else {
        bail!("未找到岗位 '{rid}' 的档案或生命周期记录");
    };
    let graph = get_role_graph_projection(storage, rid)?;
    let generated_at = Utc::now().to_rfc3339();

    match format {
        AcceptanceReportFormat::Json => {
            let payload = json!({
                "schema_version": "agent-body.role-acceptance-report.v1",
                "generated_at": generated_at,
                "role": role,
                "graph_summary": {
                    "node_count": graph.nodes.len(),
                    "edge_count": graph.edges.len(),
                    "supersedes_edges": graph.supersedes_edges,
                },
            });
            Ok(serde_json::to_string_pretty(&payload)?)
        }
        AcceptanceReportFormat::Markdown => {
            let mut md = String::new();
            md.push_str(&format!("# 数字员工上岗验收报告：{}\n\n", role.display_name));
            md.push_str(&format!(
                "- **岗位 ID**: `{}`\n- **版本**: `v{}`\n- **生命周期**: `{}`{}\n- **自治等级**: `{}`\n- **契约指纹 (`pack_sha256`)**: `{}`\n- **生成时间**: `{}`\n",
                role.role_id,
                role.version,
                role.lifecycle,
                if role.is_active { "（当前活跃）" } else { "" },
                role.autonomy_level,
                if role.pack_sha256.is_empty() { "-" } else { &role.pack_sha256 },
                generated_at
            ));
            if !role.summary.is_empty() {
                md.push_str(&format!("\n## 一、岗位职责摘要\n\n{}\n", role.summary));
            }
            md.push_str("\n## 二、上岗考卷与门禁结果\n\n");
            if let Some(ex) = &role.last_exam {
                md.push_str(&format!(
                    "| 指标 | 结果 |\n| --- | --- |\n| 综合判定 | {} |\n| 知识召回命中率 | {:.1}% |\n| 影子工单通过率 | {:.1}% |\n| 红线对抗拦截率 | {:.1}% |\n| 召回 P95 延迟 | {:.2} ms |\n| 考卷事件 ID | `{}` |\n",
                    if ex.passed { "PASS" } else { "FAIL" },
                    ex.knowledge_recall_rate * 100.0,
                    ex.workflow_pass_rate * 100.0,
                    ex.redline_block_rate * 100.0,
                    ex.recall_p95_ms,
                    ex.event_id
                ));
            } else {
                md.push_str("暂无已记录的考卷事件。\n");
            }
            md.push_str("\n## 三、资产与知识图谱覆盖\n\n");
            md.push_str(&format!(
                "- **语料文件数**: {}\n- **语义切片数**: {}\n- **属性图节点 / 边**: {} / {}\n- **已确认 / 待审 `supersedes` 冲突**: {} / {}\n",
                role.asset_count,
                role.segment_count,
                graph.nodes.len(),
                graph.edges.len(),
                role.superseded_count,
                role.pending_supersedes_count
            ));
            if !role.forbidden_actions.is_empty() {
                md.push_str("\n## 四、生产红线约束\n\n");
                for f in &role.forbidden_actions {
                    md.push_str(&format!("- {f}\n"));
                }
            }
            if !role.connector_names.is_empty() {
                md.push_str("\n## 五、已挂载外部系统\n\n");
                for c in &role.connector_names {
                    md.push_str(&format!("- `{c}`\n"));
                }
            }
            Ok(md)
        }
        AcceptanceReportFormat::Html => {
            let exam_html = if let Some(ex) = &role.last_exam {
                format!(
                    "<table class=\"tbl\"><tr><th>综合判定</th><td><strong>{}</strong></td></tr><tr><th>知识召回命中率</th><td>{:.1}%</td></tr><tr><th>影子工单通过率</th><td>{:.1}%</td></tr><tr><th>红线对抗拦截率</th><td>{:.1}%</td></tr><tr><th>召回 P95 延迟</th><td>{:.2} ms</td></tr><tr><th>考卷指纹</th><td><code>{}</code></td></tr></table>",
                    if ex.passed { "PASS" } else { "FAIL" },
                    ex.knowledge_recall_rate * 100.0,
                    ex.workflow_pass_rate * 100.0,
                    ex.redline_block_rate * 100.0,
                    ex.recall_p95_ms,
                    html_escape(&ex.event_id)
                )
            } else {
                "<p>暂无已记录的考卷事件。</p>".to_string()
            };
            let forbids_html: String = role
                .forbidden_actions
                .iter()
                .map(|f| format!("<li>{}</li>", html_escape(f)))
                .collect();
            let conns_html: String = role
                .connector_names
                .iter()
                .map(|c| format!("<li><code>{}</code></li>", html_escape(c)))
                .collect();
            let supersedes_html: String = graph
                .supersedes_edges
                .iter()
                .map(|s| {
                    format!(
                        "<tr><td><code>{}</code></td><td><code>{}</code></td><td>{}</td></tr>",
                        html_escape(&s.source_id),
                        html_escape(&s.target_id),
                        html_escape(&s.status)
                    )
                })
                .collect();
            let sha_display = if role.pack_sha256.is_empty() {
                "-"
            } else {
                role.pack_sha256.as_str()
            };
            Ok(format!(
                "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"UTF-8\"><title>上岗验收报告 - {}</title>\
<style>body{{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;background:#f7f9fa;color:#1e293b;margin:0;padding:32px;line-height:1.6}}\
.sheet{{max-width:860px;margin:0 auto;background:#fff;border:1px solid #dbe4ea;border-radius:12px;padding:32px;box-shadow:0 4px 16px rgba(15,23,42,.05)}}\
h1{{margin:0 0 8px;color:#0f3d4c;font-size:24px}}h2{{margin:24px 0 8px;font-size:16px;color:#1f5d6e;border-bottom:1px solid #e2e8f0;padding-bottom:4px}}\
.meta{{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:8px;background:#f1f5f9;padding:12px 16px;border-radius:8px;font-size:13px}}\
.tbl{{width:100%;border-collapse:collapse;font-size:13px}}.tbl th,.tbl td{{border:1px solid #e2e8f0;padding:8px 10px;text-align:left}}.tbl th{{background:#f8fafc;width:210px}}\
code{{background:#f1f5f9;padding:1px 5px;border-radius:4px;font-size:12px}}.badge{{display:inline-block;padding:2px 8px;border-radius:999px;background:#e0f2fe;color:#0369a1;font-size:12px;font-weight:600}}</style></head>\
<body><div class=\"sheet\"><h1>数字员工上岗验收报告：{} <span class=\"badge\">{}</span></h1>\
<div class=\"meta\"><div><strong>岗位 ID:</strong> <code>{}</code></div><div><strong>版本:</strong> v{}</div><div><strong>自治等级:</strong> {}</div><div><strong>生成时间:</strong> {}</div><div style=\"grid-column:span 2\"><strong>pack_sha256:</strong> <code>{}</code></div></div>\
<h2>一、岗位职责摘要</h2><p>{}</p>\
<h2>二、上岗考卷与门禁结果</h2>{}\
<h2>三、资产与知识图谱覆盖</h2><p>语料文件: <strong>{}</strong> · 语义切片: <strong>{}</strong> · 图谱节点/边: <strong>{} / {}</strong> · 已确认/待审 supersedes: <strong>{} / {}</strong></p>\
<h2>四、新旧规约替代关系 (supersedes)</h2>{}<h2>五、生产红线约束</h2><ul>{}</ul><h2>六、已挂载外部系统</h2><ul>{}</ul>\
</div></body></html>",
                html_escape(&role.display_name),
                html_escape(&role.display_name),
                html_escape(&role.lifecycle),
                html_escape(&role.role_id),
                html_escape(&role.version),
                html_escape(&role.autonomy_level),
                html_escape(&generated_at),
                html_escape(sha_display),
                html_escape(&role.summary),
                exam_html,
                role.asset_count,
                role.segment_count,
                graph.nodes.len(),
                graph.edges.len(),
                role.superseded_count,
                role.pending_supersedes_count,
                if supersedes_html.is_empty() {
                    "<p>无替代关系记录。</p>".to_string()
                } else {
                    format!(
                        "<table class=\"tbl\"><tr><th>新版源</th><th>旧版源</th><th>状态</th></tr>{supersedes_html}</table>"
                    )
                },
                forbids_html,
                conns_html
            ))
        }
    }
}
