use chrono::Utc;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::coordination::CoordinationEngine;
use crate::scanner::redactor::SecretRedactor;
use crate::storage::{AssetSegmentRecord, StorageProvider};

use super::manual_entry::{
    normalize_channel, record_manual_change, redact_tags, resolve_holder_agent, validate_enum,
    FactManualEntryService, ManualAssetUpsertRequest, ManualEntryError,
    ManualSegmentDeleteReport, ManualSegmentDeleteRequest, ManualSegmentUpsertReport,
    ManualSegmentUpsertRequest, VALID_SEGMENT_MODALITIES,
};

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


impl FactManualEntryService {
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
