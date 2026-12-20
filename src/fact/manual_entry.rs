//! 事实层面元数据手工录入统一服务（MCP / CLI / WebUI 三端同源）。
//!
//! 覆盖三大事实实体：
//! 1. 文件/目录资产 (`assets`)
//! 2. 内容级/多模态语义切片 (`asset_segments`, `extraction_tier="MANUAL"`)
//! 3. 宿主机客观事实属性图 (`fact_nodes` & `fact_edges`)
//!
//! 设计约束：
//! - 严格校验 schema.sql CHECK 约束与 DQ6 `evidence_tier`/`weight` 不变量；
//! - 全链路密钥脱敏 (`SecretRedactor`)；
//! - 写入受协作锁 fencing token 保护 (`CoordinationEngine::guard_resource_write_store`)；
//! - 变更同步写入 `changes` 表，确保可追溯与抗熵增自洽。

use std::fmt;
use std::path::Path;

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::coordination::CoordinationEngine;
use crate::scanner::redactor::SecretRedactor;
use crate::storage::{
    AssetRecord, AssetSegmentRecord, ChangeRecord, FactEdgeRecord, FactNodeRecord, StorageProvider,
};

pub const VALID_ASSET_TYPES: &[&str] = &[
    "directory",
    "project",
    "script",
    "document",
    "dataset",
    "config",
    "media",
    "other",
];

pub const VALID_SECURITY_LEVELS: &[&str] = &["public", "internal", "confidential", "secret"];
pub const VALID_SCAN_TIERS: &[&str] = &["deep", "shallow", "restricted"];
pub const VALID_ASSET_STATUSES: &[&str] = &["active", "archived", "missing"];

pub const VALID_SEGMENT_MODALITIES: &[&str] = &[
    "text", "code", "document", "image", "audio", "video", "table", "other",
];

pub const VALID_NODE_TYPES: &[&str] = &[
    "project",
    "tool",
    "port",
    "service",
    "cron",
    "file",
    "authoritative_site",
    "section",
    "domain_term",
    "knowhow",
];

pub const VALID_EDGE_RELATIONS: &[&str] = &[
    "depends_on",
    "listens_on",
    "scheduled_by",
    "reads",
    "writes",
    "part_of",
    "calls",
    "contains",
    "uses_tool",
    "runs_as",
    "documented_by",
    "semantically_related",
    "mentions",
    "co_occurs_with",
    "causes",
    "mitigates",
    "contrasts_with",
    "applies_when",
    "supersedes",
];

/// DQ6 门禁合法的 evidence_tier 枚举（手工边默认 L1_EXPLICIT，溯源写入 properties.source="manual"）
pub const VALID_EVIDENCE_TIERS: &[&str] = &[
    "L1_EXPLICIT",
    "L1_INTERVENTIONAL",
    "L2_STRUCTURAL",
    "L3_SEMANTIC",
    "L1_KNOWLEDGE",
    "L2_KNOWLEDGE_PMI",
    "L2_KNOWHOW",
];

#[derive(Debug)]
pub enum ManualEntryError {
    Validation(String),
    Conflict(String),
    NotFound(String),
    Internal(anyhow::Error),
}

impl fmt::Display for ManualEntryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(msg) => write!(f, "validation error: {}", msg),
            Self::Conflict(msg) => write!(f, "conflict error: {}", msg),
            Self::NotFound(msg) => write!(f, "not found: {}", msg),
            Self::Internal(err) => write!(f, "{}", err),
        }
    }
}

impl std::error::Error for ManualEntryError {}

impl From<anyhow::Error> for ManualEntryError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManualAssetUpsertRequest {
    pub path: String,
    #[serde(default, alias = "type")]
    pub asset_type: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub security_level: Option<String>,
    #[serde(default)]
    pub scan_tier: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, alias = "desc")]
    pub description: Option<String>,
    #[serde(default)]
    pub usage: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub desc_kv: Option<Value>,
    #[serde(default)]
    pub merge: Option<bool>,
    #[serde(default)]
    pub fencing_token: Option<u64>,
    #[serde(default, alias = "agent_id")]
    pub holder_agent: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualAssetUpsertReport {
    #[serde(flatten)]
    pub record: AssetRecord,
    pub created: bool,
    pub merged: bool,
    pub disk_exists: bool,
    pub channel: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManualSegmentUpsertRequest {
    #[serde(alias = "path")]
    pub asset_path: String,
    #[serde(default)]
    pub segment_index: Option<i64>,
    #[serde(default)]
    pub segment_kind: Option<String>,
    #[serde(default)]
    pub modality: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub locator: Option<String>,
    #[serde(default, alias = "semantic_summary")]
    pub summary: Option<String>,
    #[serde(default, alias = "content_excerpt")]
    pub content_text: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub ensure_asset: Option<bool>,
    #[serde(default)]
    pub fencing_token: Option<u64>,
    #[serde(default, alias = "agent_id")]
    pub holder_agent: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualSegmentUpsertReport {
    pub segment: AssetSegmentRecord,
    pub total_segments_for_asset: usize,
    pub asset_auto_created: bool,
    pub channel: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManualSegmentDeleteRequest {
    #[serde(alias = "path")]
    pub asset_path: String,
    #[serde(default)]
    pub segment_id: Option<String>,
    #[serde(default)]
    pub segment_index: Option<i64>,
    #[serde(default)]
    pub delete_all: bool,
    #[serde(default)]
    pub manual_only: bool,
    #[serde(default)]
    pub fencing_token: Option<u64>,
    #[serde(default, alias = "agent_id")]
    pub holder_agent: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualSegmentDeleteReport {
    pub asset_path: String,
    pub deleted_count: usize,
    pub remaining_count: usize,
    pub channel: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManualFactNodeUpsertRequest {
    #[serde(default, alias = "node_id")]
    pub id: Option<String>,
    pub node_type: String,
    #[serde(default)]
    pub name: Option<String>,
    pub label: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub properties: Option<Value>,
    #[serde(default)]
    pub merge: Option<bool>,
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualFactNodeUpsertReport {
    #[serde(flatten)]
    pub node: FactNodeRecord,
    pub created: bool,
    pub merged: bool,
    pub channel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualFactNodeDeleteReport {
    pub id: String,
    pub deleted_nodes: usize,
    pub channel: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManualFactEdgeUpsertRequest {
    pub source_id: String,
    pub target_id: String,
    pub relation: String,
    #[serde(default)]
    pub weight: Option<f32>,
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(default)]
    pub evidence_tier: Option<String>,
    #[serde(default)]
    pub direction_kind: Option<String>,
    #[serde(default)]
    pub properties: Option<Value>,
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualFactEdgeUpsertReport {
    #[serde(flatten)]
    pub edge: FactEdgeRecord,
    pub channel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualFactEdgeDeleteReport {
    pub source_id: String,
    pub target_id: String,
    pub relation: String,
    pub deleted_edges: usize,
    pub channel: String,
}

pub(super) fn validate_enum(field: &str, value: &str, allowed: &[&str]) -> Result<String, ManualEntryError> {
    let trimmed = value.trim();
    if let Some(matched) = allowed.iter().find(|cand| cand.eq_ignore_ascii_case(trimmed)) {
        return Ok((*matched).to_string());
    }
    Err(ManualEntryError::Validation(format!(
        "invalid {} '{}'; allowed values: {}",
        field,
        trimmed,
        allowed.join(", ")
    )))
}

pub(super) fn normalize_channel(ch: Option<&str>) -> String {
    ch.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("manual")
        .to_lowercase()
}

fn resolve_holder_agent(explicit: Option<&str>) -> Option<String> {
    explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| crate::body::agent_identity::current().map(|i| i.agent_id))
}

fn redact_tags(raw: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let cleaned = SecretRedactor::redact_single_line(item.trim());
        let t = cleaned.trim();
        if !t.is_empty() && !out.iter().any(|x: &String| x == t) {
            out.push(t.to_string());
        }
    }
    out
}

fn merge_tags(base: &[String], extra: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for t in base.iter().chain(extra.iter()) {
        let cleaned = t.trim();
        if !cleaned.is_empty() && !out.iter().any(|x: &String| x == cleaned) {
            out.push(cleaned.to_string());
        }
    }
    out
}

fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

fn default_segment_kind_for_modality(modality: &str) -> &'static str {
    match modality {
        "image" => "image_text",
        "audio" | "video" => "media_tag",
        "code" => "symbol",
        "table" => "sheet",
        "document" => "paragraph",
        _ => "paragraph",
    }
}

fn infer_asset_type_from_modality(modality: &str) -> &'static str {
    match modality {
        "image" | "audio" | "video" => "media",
        "document" => "document",
        "code" => "script",
        "table" => "dataset",
        _ => "other",
    }
}

pub(super) fn record_manual_change(
    storage: &dyn StorageProvider,
    change_type: &str,
    target: &str,
    description: String,
    details: Value,
    channel: &str,
) {
    let rec = ChangeRecord {
        id: None,
        change_type: change_type.to_string(),
        target: target.to_string(),
        description: Some(SecretRedactor::redact_single_line(&description)),
        details: SecretRedactor::redact_json_value(&details),
        source: format!("manual:{}", channel),
        source_session: None,
        created_at: None,
    };
    if let Err(e) = storage.record_change(&rec) {
        eprintln!("[Fact][WARN] 记录手工录入变更日志失败 ({}): {}", change_type, e);
    }
}

pub(super) fn extract_string_list(val: &Value) -> Vec<String> {
    match val {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

pub struct FactManualEntryService;

impl FactManualEntryService {
    /// 手工录入或合并资产元数据 (`assets`)
    pub fn upsert_asset(
        storage: &dyn StorageProvider,
        req: ManualAssetUpsertRequest,
    ) -> Result<ManualAssetUpsertReport, ManualEntryError> {
        let path = req.path.trim().to_string();
        if path.is_empty() {
            return Err(ManualEntryError::Validation(
                "path must not be empty".to_string(),
            ));
        }
        let channel = normalize_channel(req.channel.as_deref());
        let holder = resolve_holder_agent(req.holder_agent.as_deref());

        let req_asset_type = match req.asset_type.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(t) => Some(validate_enum("asset_type", t, VALID_ASSET_TYPES)?),
            None => None,
        };
        let req_security_level = match req.security_level.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(s) => Some(validate_enum("security_level", s, VALID_SECURITY_LEVELS)?),
            None => None,
        };
        let req_scan_tier = match req.scan_tier.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(s) => Some(validate_enum("scan_tier", s, VALID_SCAN_TIERS)?),
            None => None,
        };
        let req_status = match req.status.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(s) => Some(validate_enum("status", s, VALID_ASSET_STATUSES)?),
            None => None,
        };

        let existing = storage.get_asset_by_path(&path)?;
        let merge = req.merge.unwrap_or(true);
        let merged = existing.is_some() && merge;
        let created = existing.is_none();

        let disk_path = Path::new(&path);
        let disk_meta = std::fs::metadata(disk_path).ok();
        let disk_exists = disk_meta.is_some();
        let inferred_lock_type = if req_asset_type.as_deref() == Some("directory")
            || disk_meta.as_ref().map(|m| m.is_dir()).unwrap_or(false)
            || existing
                .as_ref()
                .map(|a| a.asset_type == "directory")
                .unwrap_or(false)
        {
            "directory"
        } else {
            "file"
        };

        CoordinationEngine::guard_resource_write_store(
            storage,
            inferred_lock_type,
            &path,
            holder.as_deref(),
            req.fencing_token,
        )
        .map_err(|e| ManualEntryError::Conflict(e.to_string()))?;

        let default_owner = Config::load_effective_or_default().effective_default_owner();
        let redacted_desc = req
            .description
            .as_deref()
            .map(SecretRedactor::redact_single_line)
            .filter(|s| !s.trim().is_empty());
        let redacted_usage = req
            .usage
            .as_deref()
            .map(SecretRedactor::redact_single_line)
            .filter(|s| !s.trim().is_empty());
        let redacted_tags = req.tags.map(redact_tags);

        let mut desc_map = Map::new();
        if merged {
            if let Some(ref ex) = existing {
                if let Some(obj) = ex.desc_kv.as_object() {
                    for (k, v) in obj {
                        desc_map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        if let Some(raw_kv) = req.desc_kv {
            let safe_kv = SecretRedactor::redact_json_value(&raw_kv);
            if let Some(obj) = safe_kv.as_object() {
                for (k, v) in obj {
                    desc_map.insert(k.clone(), v.clone());
                }
            } else if !safe_kv.is_null() {
                return Err(ManualEntryError::Validation(
                    "desc_kv must be a JSON object".to_string(),
                ));
            }
        }

        let mut size_bytes = if merged {
            existing.as_ref().and_then(|a| a.size_bytes)
        } else {
            None
        };
        let file_count = if merged {
            existing.as_ref().and_then(|a| a.file_count)
        } else {
            None
        };
        if let Some(ref meta) = disk_meta {
            if meta.is_file() && size_bytes.is_none() {
                size_bytes = Some(meta.len() as i64);
            }
            if !desc_map.contains_key("mtime_secs") {
                if let Ok(modified) = meta.modified() {
                    if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                        desc_map.insert("mtime_secs".to_string(), json!(dur.as_secs()));
                        desc_map.insert("mtime_nanos".to_string(), json!(dur.subsec_nanos()));
                    }
                }
            }
        }

        let now = Utc::now().to_rfc3339();
        desc_map.insert("annotation_status".to_string(), json!("manual"));
        desc_map.insert("source".to_string(), json!("manual"));
        desc_map.insert("manual_channel".to_string(), json!(channel));
        desc_map.insert("manual_updated_at".to_string(), json!(now));
        if let Some(ref h) = holder {
            desc_map.insert("manual_updated_by".to_string(), json!(h));
        }
        desc_map.remove("manual_stale_on_content_change");

        let record = if let (true, Some(ex)) = (merged, existing.as_ref()) {
            let asset_type = req_asset_type.unwrap_or_else(|| ex.asset_type.clone());
            let owner = req
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| ex.owner.clone());
            let security_level = req_security_level.unwrap_or_else(|| ex.security_level.clone());
            let scan_tier = req_scan_tier.unwrap_or_else(|| ex.scan_tier.clone());
            let status = req_status.unwrap_or_else(|| ex.status.clone());
            let description = redacted_desc.or_else(|| ex.description.clone());
            let usage = redacted_usage.or_else(|| ex.usage.clone());
            let tags = match redacted_tags {
                Some(ref extra) => merge_tags(&ex.tags, extra),
                None => ex.tags.clone(),
            };
            AssetRecord {
                id: ex.id.clone(),
                path: path.clone(),
                asset_type,
                owner,
                security_level,
                scan_tier,
                description,
                desc_kv: Value::Object(desc_map),
                usage,
                size_bytes,
                file_count,
                tags,
                status,
            }
        } else {
            let id = existing
                .as_ref()
                .map(|a| a.id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let default_type = if disk_meta.as_ref().map(|m| m.is_dir()).unwrap_or(false) {
                "directory"
            } else {
                "other"
            };
            let asset_type = req_asset_type.unwrap_or_else(|| default_type.to_string());
            let owner = req
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or(default_owner);
            AssetRecord {
                id,
                path: path.clone(),
                asset_type,
                owner,
                security_level: req_security_level.unwrap_or_else(|| "internal".to_string()),
                scan_tier: req_scan_tier.unwrap_or_else(|| "deep".to_string()),
                description: redacted_desc,
                desc_kv: Value::Object(desc_map),
                usage: redacted_usage,
                size_bytes,
                file_count,
                tags: redacted_tags.unwrap_or_default(),
                status: req_status.unwrap_or_else(|| "active".to_string()),
            }
        };

        storage.upsert_asset(&record)?;
        record_manual_change(
            storage,
            "manual_asset_upsert",
            &record.path,
            format!(
                "手工{}资产元数据: {} ({})",
                if created { "录入" } else if merged { "合并更新" } else { "覆盖更新" },
                record.path,
                record.asset_type
            ),
            json!({
                "asset_id": record.id,
                "asset_type": record.asset_type,
                "created": created,
                "merged": merged,
                "disk_exists": disk_exists,
            }),
            &channel,
        );

        Ok(ManualAssetUpsertReport {
            record,
            created,
            merged,
            disk_exists,
            channel,
        })
    }

    /// 手工录入或按索引更新内容/多模态语义切片 (`asset_segments`, `extraction_tier="MANUAL"`)
    pub fn upsert_segment(
        storage: &dyn StorageProvider,
        req: ManualSegmentUpsertRequest,
    ) -> Result<ManualSegmentUpsertReport, ManualEntryError> {
        let asset_path = req.asset_path.trim().to_string();
        if asset_path.is_empty() {
            return Err(ManualEntryError::Validation(
                "asset_path must not be empty".to_string(),
            ));
        }
        let channel = normalize_channel(req.channel.as_deref());
        let holder = resolve_holder_agent(req.holder_agent.as_deref());

        let modality = match req.modality.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(m) => validate_enum("modality", m, VALID_SEGMENT_MODALITIES)?,
            None => "document".to_string(),
        };

        let raw_summary = req.summary.as_deref().unwrap_or("").trim();
        let raw_title = req.title.as_deref().unwrap_or("").trim();
        if raw_summary.is_empty() && raw_title.is_empty() {
            return Err(ManualEntryError::Validation(
                "summary or title must not be empty".to_string(),
            ));
        }

        CoordinationEngine::guard_resource_write_store(
            storage,
            "file",
            &asset_path,
            holder.as_deref(),
            req.fencing_token,
        )
        .map_err(|e| ManualEntryError::Conflict(e.to_string()))?;

        let safe_title = if raw_title.is_empty() {
            None
        } else {
            Some(SecretRedactor::redact_single_line(raw_title))
        };
        let safe_summary = SecretRedactor::redact_single_line(if raw_summary.is_empty() {
            raw_title
        } else {
            raw_summary
        });
        let safe_content = SecretRedactor::redact_preserving_newlines(
            req.content_text.as_deref().unwrap_or(&safe_summary),
        );
        let safe_entities = req.tags.map(redact_tags).unwrap_or_default();
        let entities_json = serde_json::to_string(&safe_entities).unwrap_or_else(|_| "[]".to_string());

        let mut asset_auto_created = false;
        let existing_asset = storage.get_asset_by_path(&asset_path)?;
        let source_hash = existing_asset
            .as_ref()
            .and_then(|a| a.desc_kv.get("content_hash"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        if existing_asset.is_none() && req.ensure_asset.unwrap_or(true) {
            let inferred_type = infer_asset_type_from_modality(&modality);
            Self::upsert_asset(
                storage,
                ManualAssetUpsertRequest {
                    path: asset_path.clone(),
                    asset_type: Some(inferred_type.to_string()),
                    description: Some(format!("Manual semantic segment host: {}", safe_summary)),
                    desc_kv: Some(json!({"auto_created_for_segment": true})),
                    merge: Some(true),
                    fencing_token: req.fencing_token,
                    holder_agent: holder.clone(),
                    channel: Some(channel.clone()),
                    ..Default::default()
                },
            )?;
            asset_auto_created = true;
        }

        let mut existing = storage.list_asset_segments(&asset_path, 512)?;
        let target_index = req.segment_index.unwrap_or_else(|| {
            existing
                .iter()
                .map(|s| s.segment_index)
                .max()
                .map(|m| m + 1)
                .unwrap_or(0)
        });
        if target_index < 0 {
            return Err(ManualEntryError::Validation(
                "segment_index must be >= 0".to_string(),
            ));
        }

        let segment_kind = req
            .segment_kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(SecretRedactor::redact_single_line)
            .unwrap_or_else(|| default_segment_kind_for_modality(&modality).to_string());
        let locator = req
            .locator
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(SecretRedactor::redact_single_line)
            .unwrap_or_else(|| format!("manual:{}", target_index));

        let existing_pos = existing.iter().position(|s| s.segment_index == target_index);
        let seg_id = existing_pos
            .map(|idx| existing[idx].id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let now = Utc::now().to_rfc3339();
        let content_sha256 = source_hash.unwrap_or_else(|| {
            sha256_hex(&format!("{}|{}|{}", locator, safe_summary, safe_content))
        });

        let segment = AssetSegmentRecord {
            id: seg_id,
            asset_path: asset_path.clone(),
            segment_index: target_index,
            segment_kind,
            locator,
            title: safe_title,
            content_text: safe_content,
            semantic_summary: safe_summary,
            entities_json,
            modality,
            extraction_tier: "MANUAL".to_string(),
            content_sha256,
            embedding: Vec::new(),
            updated_at: Some(now),
        };

        if let Some(idx) = existing_pos {
            existing[idx] = segment.clone();
        } else {
            existing.push(segment.clone());
        }
        existing.sort_by_key(|s| s.segment_index);
        storage.replace_asset_segments(&asset_path, &existing)?;

        record_manual_change(
            storage,
            "manual_segment_upsert",
            &asset_path,
            format!(
                "手工录入语义切片: {} #{} ({})",
                asset_path, segment.segment_index, segment.modality
            ),
            json!({
                "segment_id": segment.id,
                "segment_index": segment.segment_index,
                "modality": segment.modality,
                "extraction_tier": "MANUAL",
                "asset_auto_created": asset_auto_created,
            }),
            &channel,
        );

        Ok(ManualSegmentUpsertReport {
            segment,
            total_segments_for_asset: existing.len(),
            asset_auto_created,
            channel,
        })
    }

    /// 手工删除内容/多模态语义切片
    pub fn delete_segment(
        storage: &dyn StorageProvider,
        req: ManualSegmentDeleteRequest,
    ) -> Result<ManualSegmentDeleteReport, ManualEntryError> {
        let asset_path = req.asset_path.trim().to_string();
        if asset_path.is_empty() {
            return Err(ManualEntryError::Validation(
                "asset_path must not be empty".to_string(),
            ));
        }
        let channel = normalize_channel(req.channel.as_deref());
        let holder = resolve_holder_agent(req.holder_agent.as_deref());
        CoordinationEngine::guard_resource_write_store(
            storage,
            "file",
            &asset_path,
            holder.as_deref(),
            req.fencing_token,
        )
        .map_err(|e| ManualEntryError::Conflict(e.to_string()))?;

        let existing = storage.list_asset_segments(&asset_path, 512)?;
        let seg_id = req
            .segment_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let remaining: Vec<AssetSegmentRecord> = if req.delete_all {
            if req.manual_only {
                existing
                    .iter()
                    .filter(|s| !s.extraction_tier.eq_ignore_ascii_case("MANUAL"))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            }
        } else if let Some(id) = seg_id {
            existing.iter().filter(|s| s.id != id).cloned().collect()
        } else if let Some(idx) = req.segment_index {
            existing
                .iter()
                .filter(|s| s.segment_index != idx)
                .cloned()
                .collect()
        } else {
            return Err(ManualEntryError::Validation(
                "must specify segment_id, segment_index, or delete_all=true".to_string(),
            ));
        };

        let deleted_count = existing.len().saturating_sub(remaining.len());
        if deleted_count == 0 {
            return Err(ManualEntryError::NotFound(format!(
                "no matching segment found for {}",
                asset_path
            )));
        }

        if remaining.is_empty() {
            storage.delete_asset_segments_for_path(&asset_path)?;
        } else {
            storage.replace_asset_segments(&asset_path, &remaining)?;
        }

        record_manual_change(
            storage,
            "manual_segment_delete",
            &asset_path,
            format!("手工删除语义切片: {} ({} 条)", asset_path, deleted_count),
            json!({
                "deleted_count": deleted_count,
                "remaining_count": remaining.len(),
                "delete_all": req.delete_all,
                "manual_only": req.manual_only,
            }),
            &channel,
        );

        Ok(ManualSegmentDeleteReport {
            asset_path,
            deleted_count,
            remaining_count: remaining.len(),
            channel,
        })
    }

}

pub use super::manual_entry_graph::{
    classify_body_state_fact_manual_action, dispatch_body_state_fact_manual_action,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::CoordinationEngine;
    use crate::scanner::metadata::merge_with_existing_asset;
    use crate::scanner::semantic_chunks::preserve_manual_segments;
    use crate::storage::{AssetSegmentStore, Storage};

    fn test_storage() -> (tempfile::TempDir, Storage) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("body.db");
        let st = Storage::open(&db).expect("open storage");
        (dir, st)
    }

    #[test]
    fn manual_asset_upsert_merge_redact_and_validation() {
        let (dir, st) = test_storage();
        let file = dir.path().join("guide.md");
        std::fs::write(&file, "# Hello\n").expect("write");
        let p = file.to_string_lossy().to_string();

        // invalid enum
        let bad = FactManualEntryService::upsert_asset(
            st.provider().as_ref(),
            ManualAssetUpsertRequest {
                path: p.clone(),
                asset_type: Some("doc".to_string()),
                ..Default::default()
            },
        );
        assert!(matches!(bad, Err(ManualEntryError::Validation(_))));

        // create with secret redaction
        let created = FactManualEntryService::upsert_asset(
            st.provider().as_ref(),
            ManualAssetUpsertRequest {
                path: p.clone(),
                asset_type: Some("document".to_string()),
                description: Some("API guide api_key=sk-1234567890abcdef".to_string()),
                usage: Some("Read before deploying".to_string()),
                tags: Some(vec!["guide".to_string(), "docs".to_string()]),
                desc_kv: Some(json!({"domain": "ops", "password": "secret-value"})),
                channel: Some("cli".to_string()),
                ..Default::default()
            },
        )
        .expect("create");
        assert!(created.created);
        assert!(created.disk_exists);
        assert_eq!(created.record.desc_kv["annotation_status"], "manual");
        assert_eq!(created.record.desc_kv["password"], "<REDACTED>");
        assert!(!created
            .record
            .description
            .as_deref()
            .unwrap_or("")
            .contains("sk-1234567890abcdef"));

        // merge keeps existing description & merges tags/desc_kv
        let merged = FactManualEntryService::upsert_asset(
            st.provider().as_ref(),
            ManualAssetUpsertRequest {
                path: p.clone(),
                tags: Some(vec!["docs".to_string(), "manual".to_string()]),
                desc_kv: Some(json!({"owner_team": "infra"})),
                merge: Some(true),
                channel: Some("web".to_string()),
                ..Default::default()
            },
        )
        .expect("merge");
        assert!(!merged.created);
        assert!(merged.merged);
        assert_eq!(merged.record.id, created.record.id);
        assert_eq!(merged.record.usage.as_deref(), Some("Read before deploying"));
        assert_eq!(merged.record.desc_kv["domain"], "ops");
        assert_eq!(merged.record.desc_kv["owner_team"], "infra");
        assert_eq!(merged.record.tags, vec!["guide", "docs", "manual"]);

        // first scan anti-clobber (old has no content_hash)
        let fresh = AssetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            path: p.clone(),
            asset_type: "other".to_string(),
            owner: "scanner".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("generic heuristic".to_string()),
            desc_kv: json!({"content_hash": "abc123", "mtime_secs": 999}),
            usage: None,
            size_bytes: Some(8),
            file_count: None,
            tags: vec!["scanned".to_string()],
            status: "active".to_string(),
        };
        let after_scan = merge_with_existing_asset(fresh, Some(&merged.record));
        assert_eq!(after_scan.asset_type, "document");
        assert_eq!(after_scan.usage.as_deref(), Some("Read before deploying"));
        assert_eq!(after_scan.desc_kv["annotation_status"], "manual");
        assert_eq!(after_scan.desc_kv["content_hash"], "abc123");
        assert_eq!(after_scan.desc_kv["owner_team"], "infra");
        assert!(after_scan.tags.contains(&"scanned".to_string()));
        assert!(after_scan.tags.contains(&"guide".to_string()));

        // fencing conflict
        let coord = CoordinationEngine::new(st.provider().clone());
        let lock_res = coord
            .try_acquire(&crate::coordination::LockRequest {
                resource_type: crate::coordination::ResourceType::File,
                resource_id: p.clone(),
                scope: crate::coordination::LockScope::Exclusive,
                holder_agent: "agent-owner".to_string(),
                holder_pid: None,
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("lock");
        let token = match lock_res {
            crate::coordination::LockResult::Granted { fencing_token, .. } => fencing_token,
            other => panic!("expected Granted lock, got {:?}", other),
        };
        let conflict = FactManualEntryService::upsert_asset(
            st.provider().as_ref(),
            ManualAssetUpsertRequest {
                path: p,
                holder_agent: Some("other-agent".to_string()),
                fencing_token: Some(token + 99),
                ..Default::default()
            },
        );
        assert!(matches!(conflict, Err(ManualEntryError::Conflict(_))));
    }

    #[test]
    fn manual_segment_lifecycle_and_ranking() {
        let (_dir, st) = test_storage();
        let path = "/virtual/demo-video.mp4";
        let rep = FactManualEntryService::upsert_segment(
            st.provider().as_ref(),
            ManualSegmentUpsertRequest {
                asset_path: path.to_string(),
                modality: Some("video".to_string()),
                title: Some("Architecture Overview".to_string()),
                locator: Some("00:01:00-00:02:30".to_string()),
                summary: Some("Explains pgvector hybrid search pipeline".to_string()),
                tags: Some(vec!["pgvector".to_string()]),
                ensure_asset: Some(true),
                channel: Some("mcp".to_string()),
                ..Default::default()
            },
        )
        .expect("upsert segment");
        assert!(rep.asset_auto_created);
        assert_eq!(rep.segment.extraction_tier, "MANUAL");
        assert!(st
            .provider()
            .get_asset_by_path(path)
            .expect("get asset")
            .is_some());

        // preserve_manual_segments keeps MANUAL segments across rescan
        let fresh_l1 = AssetSegmentRecord {
            id: "fresh-l1".to_string(),
            asset_path: path.to_string(),
            segment_index: 0,
            segment_kind: "media_tag".to_string(),
            locator: "ffprobe".to_string(),
            title: Some("codec".to_string()),
            content_text: "h264 pgvector".to_string(),
            semantic_summary: "h264 pgvector".to_string(),
            entities_json: "[]".to_string(),
            modality: "video".to_string(),
            extraction_tier: "L1".to_string(),
            content_sha256: "h".to_string(),
            embedding: Vec::new(),
            updated_at: None,
        };
        let preserved =
            preserve_manual_segments(vec![fresh_l1.clone()], std::slice::from_ref(&rep.segment));
        assert_eq!(preserved.len(), 2);
        assert!(preserved.iter().any(|s| s.extraction_tier == "MANUAL"));
        assert_ne!(preserved[0].segment_index, preserved[1].segment_index);

        // MANUAL ranks first in LIKE search
        let sp = st.sqlite_provider().expect("sqlite");
        let l1_only = AssetSegmentRecord {
            id: "l1-seg".to_string(),
            segment_index: 1,
            content_text: "unique_zh_phrase_测试".to_string(),
            semantic_summary: "unique_zh_phrase_测试".to_string(),
            extraction_tier: "L1".to_string(),
            ..fresh_l1
        };
        let manual_only = AssetSegmentRecord {
            id: rep.segment.id.clone(),
            content_text: "unique_zh_phrase_测试".to_string(),
            semantic_summary: "unique_zh_phrase_测试".to_string(),
            ..rep.segment.clone()
        };
        sp.replace_asset_segments(path, &[l1_only, manual_only])
            .expect("replace");
        let hits = sp
            .search_asset_segments_fts("unique_zh_phrase_测试", 10, Some(path))
            .expect("search");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].segment.extraction_tier, "MANUAL");

        // delete segment
        let del = FactManualEntryService::delete_segment(
            st.provider().as_ref(),
            ManualSegmentDeleteRequest {
                asset_path: path.to_string(),
                segment_id: Some(rep.segment.id),
                channel: Some("cli".to_string()),
                ..Default::default()
            },
        )
        .expect("delete");
        assert_eq!(del.deleted_count, 1);
        assert_eq!(del.remaining_count, 1);
    }

    #[test]
    fn manual_fact_graph_crud_and_dq6_validation() {
        let (_dir, st) = test_storage();
        let n1 = FactManualEntryService::upsert_fact_node(
            st.provider().as_ref(),
            ManualFactNodeUpsertRequest {
                id: Some("manual:service:pg".to_string()),
                node_type: "service".to_string(),
                label: "PostgreSQL Primary".to_string(),
                summary: Some("Primary OLTP cluster".to_string()),
                channel: Some("web".to_string()),
                ..Default::default()
            },
        )
        .expect("n1");
        let n2 = FactManualEntryService::upsert_fact_node(
            st.provider().as_ref(),
            ManualFactNodeUpsertRequest {
                id: Some("manual:port:5432".to_string()),
                node_type: "port".to_string(),
                label: "Port 5432".to_string(),
                channel: Some("cli".to_string()),
                ..Default::default()
            },
        )
        .expect("n2");

        // missing target node -> NotFound
        let missing = FactManualEntryService::upsert_fact_edge(
            st.provider().as_ref(),
            ManualFactEdgeUpsertRequest {
                source_id: n1.node.id.clone(),
                target_id: "manual:port:missing".to_string(),
                relation: "listens_on".to_string(),
                ..Default::default()
            },
        );
        assert!(matches!(missing, Err(ManualEntryError::NotFound(_))));

        // invalid DQ6 tier -> Validation
        let bad_tier = FactManualEntryService::upsert_fact_edge(
            st.provider().as_ref(),
            ManualFactEdgeUpsertRequest {
                source_id: n1.node.id.clone(),
                target_id: n2.node.id.clone(),
                relation: "listens_on".to_string(),
                evidence_tier: Some("L1_MANUAL".to_string()),
                ..Default::default()
            },
        );
        assert!(matches!(bad_tier, Err(ManualEntryError::Validation(_))));

        let edge = FactManualEntryService::upsert_fact_edge(
            st.provider().as_ref(),
            ManualFactEdgeUpsertRequest {
                source_id: n1.node.id.clone(),
                target_id: n2.node.id.clone(),
                relation: "listens_on".to_string(),
                weight: Some(0.9),
                confidence: Some(0.95),
                channel: Some("mcp".to_string()),
                ..Default::default()
            },
        )
        .expect("edge");
        assert_eq!(edge.edge.evidence_tier, "L1_EXPLICIT");
        assert_eq!(edge.edge.properties["source"], "manual");

        let nodes = FactManualEntryService::list_fact_nodes(
            st.provider().as_ref(),
            Some("service"),
            Some("OLTP"),
            true,
            10,
        )
        .expect("list nodes");
        assert_eq!(nodes.len(), 1);

        let edges = FactManualEntryService::list_fact_edges(
            &st,
            Some(&n1.node.id),
            None,
            None,
            Some("listens_on"),
            true,
            10,
        )
        .expect("list edges");
        assert_eq!(edges.len(), 1);

        let del_edge = FactManualEntryService::delete_fact_edge(
            &st,
            &n1.node.id,
            &n2.node.id,
            "listens_on",
            Some("cli"),
        )
        .expect("del edge");
        assert_eq!(del_edge.deleted_edges, 1);

        let del_node = FactManualEntryService::delete_fact_node(
            st.provider().as_ref(),
            &n2.node.id,
            Some("cli"),
        )
        .expect("del node");
        assert_eq!(del_node.deleted_nodes, 1);
    }
}
