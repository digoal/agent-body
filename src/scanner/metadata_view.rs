//! 资产元数据渐进式披露视图与高信噪比文本格式化（Micro / Standard / Full）。

use serde_json::{json, Map, Value};

use crate::storage::models::AssetRecord;

/// 渐进式元数据披露粒度 (ISSUE #8 Context 防爆设计)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailLevel {
    /// 极简名片 (~25 tokens): path, type, purpose, domain, entry_point
    Micro,
    /// 标准语义卡 (~85 tokens): L1 核心层 + L2 类型特化层，自动剥离 L0 管线噪音键
    Standard,
    /// 全量诊断卡 (~180 tokens): 完整 AssetRecord 含 L0 管线溯源键
    Full,
}

impl DetailLevel {
    pub fn from_str_opt(s: Option<&str>) -> Self {
        match s.unwrap_or("standard").trim().to_lowercase().as_str() {
            "micro" | "min" | "brief" => Self::Micro,
            "full" | "all" | "raw" => Self::Full,
            _ => Self::Standard,
        }
    }
}

/// L0 管线治理与溯源内部键（在 Standard 级别对 Agent 隐藏以节省 Context Token）
const L0_PIPELINE_KEYS: &[&str] = &[
    "content_hash",
    "annotation_status",
    "annotation_model",
    "annotated_at",
    "importance_score",
    "importance_reason",
    "tier",
    "filename",
    "watcher_sync",
];

fn extract_view_fields<'a>(asset: &'a AssetRecord, empty_purpose: &str) -> (Option<&'a Map<String, Value>>, String, &'a str, &'a str) {
    let kv = asset.desc_kv.as_object();
    let purpose = kv
        .and_then(|m| m.get("purpose"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| asset.description.clone())
        .unwrap_or_else(|| empty_purpose.to_string());
    let domain = kv.and_then(|m| m.get("domain")).and_then(|v| v.as_str()).unwrap_or("general");
    let entry = kv.and_then(|m| m.get("entry_point")).and_then(|v| v.as_str()).unwrap_or("");
    (kv, purpose, domain, entry)
}

/// 按披露级别投影资产 JSON 视图
pub fn project_asset_view(asset: &AssetRecord, level: DetailLevel) -> Value {
    let (kv_obj, purpose, domain, entry_point) = extract_view_fields(asset, "");

    match level {
        DetailLevel::Micro => json!({
            "path": asset.path,
            "type": asset.asset_type,
            "domain": domain,
            "purpose": purpose,
            "entry_point": entry_point,
        }),
        DetailLevel::Standard => {
            let mut filtered_kv = Map::new();
            if let Some(map) = kv_obj {
                for (k, v) in map {
                    if !L0_PIPELINE_KEYS.contains(&k.as_str()) {
                        filtered_kv.insert(k.clone(), v.clone());
                    }
                }
            }
            json!({
                "id": asset.id,
                "path": asset.path,
                "type": asset.asset_type,
                "owner": asset.owner,
                "security_level": asset.security_level,
                "scan_tier": asset.scan_tier,
                "description": asset.description,
                "usage": asset.usage,
                "tags": asset.tags,
                "desc_kv": Value::Object(filtered_kv),
            })
        }
        DetailLevel::Full => serde_json::to_value(asset).unwrap_or_else(|_| json!({})),
    }
}

/// 格式化单条资产为高信噪比可读文本行（供 MCP / CLI 输出）
pub fn format_asset_line(asset: &AssetRecord, level: DetailLevel) -> String {
    let (kv, purpose, domain_raw, entry) = extract_view_fields(asset, "(无描述)");
    let domain = kv.and_then(|m| m.get("domain")).and_then(|v| v.as_str()).unwrap_or(if domain_raw == "general" { "-" } else { domain_raw });

    match level {
        DetailLevel::Micro => {
            if entry.is_empty() {
                format!("  - [{}|{}] {} | {}", asset.asset_type, domain, asset.path, purpose)
            } else {
                format!("  - [{}|{}] {} | {} (入口: {})", asset.asset_type, domain, asset.path, purpose, entry)
            }
        }
        DetailLevel::Standard => {
            let caps = kv
                .and_then(|m| m.get("capabilities"))
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" / "))
                .unwrap_or_default();
            let symbols_or_headings = kv
                .and_then(|m| m.get("symbols").or_else(|| m.get("headings")).or_else(|| m.get("config_sections")))
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str()).take(5).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            let modality_spec = kv.map(crate::scanner::multimodal::format_modality_spec).unwrap_or_default();
            let mut line = format!("  - [{}|{}] {}\n    用途: {}", asset.asset_type, domain, asset.path, purpose);
            if !modality_spec.is_empty() {
                line.push_str(&format!(" | 多模态: [{}]", modality_spec));
            }
            if !caps.is_empty() {
                line.push_str(&format!(" | 能力: [{}]", caps));
            }
            if !entry.is_empty() {
                line.push_str(&format!("\n    入口: {}", entry));
            }
            if !symbols_or_headings.is_empty() {
                line.push_str(&format!(" | 关键符号/章节: [{}]", symbols_or_headings));
            }
            if let Some(ref u) = asset.usage {
                if !u.is_empty() {
                    line.push_str(&format!("\n    用法: {}", u));
                }
            }
            line
        }
        DetailLevel::Full => {
            let model = kv.and_then(|m| m.get("annotation_model")).and_then(|v| v.as_str()).unwrap_or("unknown");
            let status = kv.and_then(|m| m.get("annotation_status")).and_then(|v| v.as_str()).unwrap_or("unknown");
            format!(
                "  - [{}|{}|status:{}|model:{}] {}\n    用途: {}\n    desc_kv: {}",
                asset.asset_type,
                domain,
                status,
                model,
                asset.path,
                purpose,
                serde_json::to_string(&asset.desc_kv).unwrap_or_default()
            )
        }
    }
}
