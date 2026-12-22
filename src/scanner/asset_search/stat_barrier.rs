//! 读时 `stat` 新鲜度校验屏障（用户态三道实时屏障之一）
//!
//! 在 `AssetSearchEngine` 返回 Top-K 命中前执行微秒级 `fs::metadata` 核验：
//! - 若磁盘文件已存在且 `size`/`mtime` 与 DB 记录不一致，就地同步刷新 `assets`、`content_text` 与 `asset_segments`，
//!   并同步更新返回命中的元数据与片段；
//! - 若磁盘文件已被删除（仅针对带磁盘指纹的本地绝对路径），立即标记 DB `status = 'missing'`
//!   （清理失效 `asset_segments` / `links` / `fact_node`），并从返回列表中剔除该过期命中；
//! - 对虚拟/非本地路径（如 URI scheme、相对路径）及权限错误安全降级不 panic。

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::Result;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::AssetSearchHit;
use crate::config::Config;
use crate::scanner::metadata::{
    extract_indexable_content_text, merge_with_existing_asset, HeuristicMetadataExtractor,
};
use crate::scanner::multimodal::infer_modality;
use crate::scanner::multimodal_ext::classify_asset_path;
use crate::scanner::SemanticSegmentExtractor;
use crate::storage::models::AssetRecord;
use crate::storage::spi::StorageProvider;

/// 单文件读时/写穿同步字节阈值默认值（4 MiB）
pub const DEFAULT_STAT_REFRESH_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// 流式计算本地有界大小文件的 SHA-256（十六进制小写）。
/// 若路径不是普通文件、超过 `max_bytes`（含读取期间文件增长）或读取失败，安全返回 `None`。
pub fn compute_bounded_file_sha256(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return None;
        }
        hasher.update(&buf[..n]);
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect(),
    )
}

/// 判定是否为虚拟或非本地路径（URI scheme、相对路径或空路径）
pub fn is_virtual_or_non_local_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if !scheme.is_empty()
            && !rest.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return true;
        }
    }
    !Path::new(trimmed).is_absolute()
}

/// 判定资产记录是否携带真实磁盘采集指纹（区分真实本地文件与无磁盘支撑的虚拟/合成记录）
pub(crate) fn has_disk_fingerprint(asset: &AssetRecord) -> bool {
    asset.desc_kv.get("mtime_secs").is_some()
        || asset.desc_kv.get("mtime_nanos").is_some()
        || asset.desc_kv.get("last_modified_at").is_some()
        || asset.desc_kv.get("canonical_path").is_some()
}

fn meta_mtime_pair(meta: &fs::Metadata) -> Option<(u64, u32)> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
}

fn stored_mtime_nanos(asset: &AssetRecord) -> Option<u32> {
    if let Some(n) = asset.desc_kv.get("mtime_nanos").and_then(|v| v.as_u64()) {
        return u32::try_from(n).ok();
    }
    asset
        .desc_kv
        .get("last_modified_at")
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_subsec_nanos())
        .filter(|&ns| ns != 0)
}

/// 对比磁盘 `Metadata` 与 DB 记录的 `size_bytes`、`mtime_secs`、`mtime_nanos`
pub(crate) fn needs_disk_refresh(asset: &AssetRecord, meta: &fs::Metadata) -> bool {
    let disk_size = meta.len() as i64;
    if let Some(db_size) = asset.size_bytes {
        if db_size != disk_size {
            return true;
        }
    }
    if let Some((disk_secs, disk_nanos)) = meta_mtime_pair(meta) {
        if let Some(db_secs) = asset.desc_kv.get("mtime_secs").and_then(|v| v.as_u64()) {
            if db_secs != disk_secs {
                return true;
            }
            if let Some(db_nanos) = stored_mtime_nanos(asset) {
                if db_nanos != disk_nanos {
                    return true;
                }
            }
        }
    }
    false
}

/// 将已删除的资产在 DB 中标记为 `missing`，并级联清理旧 `asset_segments`、自动依赖边与事实节点
pub fn mark_asset_missing_and_clean(
    storage: &dyn StorageProvider,
    path_str: &str,
) -> Result<bool> {
    let Some(mut asset) = storage.get_asset_by_path(path_str)? else {
        return Ok(false);
    };
    if asset.status != "missing" {
        asset.status = "missing".to_string();
        if let Some(obj) = asset.desc_kv.as_object_mut() {
            obj.insert("embedding_status".to_string(), json!("stale"));
            obj.remove("stale_pending");
            obj.remove("stale_reason");
            obj.remove("pending_size_bytes");
        }
        storage.upsert_asset(&asset)?;
    }
    if let Err(e) = storage.delete_asset_segments_for_path(path_str) {
        eprintln!("[StatBarrier][WARN] 清理失效切片失败 ({}): {}", path_str, e);
    }
    if let Err(e) = storage.delete_auto_links_for_source(path_str) {
        eprintln!("[StatBarrier][WARN] 清理已删文件源边失败 ({}): {}", path_str, e);
    }
    if let Err(e) = storage.delete_links_for_target(path_str) {
        eprintln!("[StatBarrier][WARN] 清理已删文件目标边失败 ({}): {}", path_str, e);
    }
    if let Err(e) = storage.delete_fact_node(&format!("file:{}", path_str)) {
        eprintln!("[StatBarrier][WARN] 清理已删文件事实节点失败 ({}): {}", path_str, e);
    }
    Ok(true)
}

/// 从磁盘重新提取并刷新单文件 `assets`、`content_text` 与 `asset_segments`
///
/// 返回 `Ok(Some(record))` 表示已刷新；若文件超出 `max_bytes` 则标记 `stale_pending` 并返回 `Ok(None)`。
pub fn refresh_asset_from_disk(
    storage: &dyn StorageProvider,
    path_str: &str,
    default_owner: &str,
    tool_tag: Option<&str>,
    max_bytes: u64,
) -> Result<Option<(AssetRecord, Option<String>)>> {
    let path = Path::new(path_str);
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Ok(None);
    }
    let size_u64 = meta.len();
    let existing = storage.get_asset_by_path(path_str).ok().flatten();
    if size_u64 > max_bytes {
        if let Some(mut asset) = existing {
            if let Some(obj) = asset.desc_kv.as_object_mut() {
                obj.insert("stale_pending".to_string(), json!(true));
                obj.insert("stale_reason".to_string(), json!("oversized_stat_refresh"));
                obj.insert("pending_size_bytes".to_string(), json!(size_u64));
            }
            storage.upsert_asset(&asset)?;
        }
        return Ok(None);
    }

    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    let cls = classify_asset_path(path);
    let asset_type = cls.asset_type;
    let size_bytes = Some(size_u64 as i64);
    let scan_tier: &str = if crate::scanner::redactor::is_sensitive_file(path) {
        "restricted"
    } else if let Some(ref old) = existing {
        match old.scan_tier.as_str() {
            "restricted" | "shallow" | "deep" => old.scan_tier.as_str(),
            _ => "deep",
        }
    } else {
        "deep"
    };
    let extracted =
        HeuristicMetadataExtractor::extract(path, asset_type, scan_tier, None, size_bytes);
    let mut tags = cls.tags;
    if let Some(ref old) = existing {
        for t in &old.tags {
            if !tags.contains(t) {
                tags.push(t.clone());
            }
        }
    }
    for t in extracted.extra_tags {
        if !tags.contains(&t) {
            tags.push(t);
        }
    }
    let mut desc_kv = extracted.desc_kv;
    if let Some(sha) = compute_bounded_file_sha256(path, max_bytes) {
        if let Some(obj) = desc_kv.as_object_mut() {
            obj.insert("content_sha256".to_string(), json!(sha));
        }
    }
    if let Some(tool) = tool_tag {
        if let Some(obj) = desc_kv.as_object_mut() {
            obj.insert("created_by_tool".to_string(), json!(tool));
        }
    }
    let owner = existing
        .as_ref()
        .map(|a| a.owner.clone())
        .filter(|o| !o.trim().is_empty())
        .unwrap_or_else(|| default_owner.to_string());
    let fresh_rec = AssetRecord {
        id: uuid::Uuid::new_v4().to_string(),
        path: path_str.to_string(),
        asset_type: asset_type.to_string(),
        owner,
        security_level: extracted.security_level,
        scan_tier: scan_tier.to_string(),
        description: Some(extracted.description),
        desc_kv,
        usage: extracted.usage,
        size_bytes,
        file_count: None,
        tags,
        status: "active".to_string(),
    };
    let mut merged = merge_with_existing_asset(fresh_rec, existing.as_ref());
    if let Some(obj) = merged.desc_kv.as_object_mut() {
        obj.remove("stale_pending");
        obj.remove("stale_reason");
        obj.remove("pending_size_bytes");
    }
    storage.upsert_asset(&merged)?;

    let base_txt = extract_indexable_content_text(path, &merged.scan_tier, 131_072);
    let modality = merged
        .desc_kv
        .get("modality")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| infer_modality(&merged.asset_type, ext).to_string());
    let (segs, seg_agg) = if merged.scan_tier != "shallow" && merged.asset_type != "directory" {
        SemanticSegmentExtractor::extract_segments_for_file(
            path,
            &merged.asset_type,
            &modality,
            base_txt.as_deref(),
        )
    } else {
        (Vec::new(), String::new())
    };
    let existing_segs = storage
        .list_asset_segments(path_str, 512)
        .unwrap_or_default();
    let merged_segs =
        crate::scanner::semantic_chunks::preserve_manual_segments(segs, &existing_segs);
    if !merged_segs.is_empty() {
        if let Err(e) = storage.replace_asset_segments(path_str, &merged_segs) {
            eprintln!("[StatBarrier][WARN] 刷新语义切片失败 ({}): {}", path_str, e);
        }
    } else if merged.scan_tier != "shallow" && merged.asset_type != "directory" {
        if let Err(e) = storage.delete_asset_segments_for_path(path_str) {
            eprintln!("[StatBarrier][WARN] 清理旧语义切片失败 ({}): {}", path_str, e);
        }
    }
    let final_txt = match base_txt {
        Some(t) if !t.trim().is_empty() => Some(t),
        _ if !seg_agg.trim().is_empty() => Some(seg_agg),
        _ => None,
    };
    if let Some(ref txt) = final_txt {
        if let Err(e) = storage.update_asset_content(path_str, txt) {
            eprintln!("[StatBarrier][WARN] 更新正文索引失败 ({}): {}", path_str, e);
        }
    } else if merged.scan_tier != "shallow" && merged.asset_type != "directory" {
        if let Err(e) = storage.update_asset_content(path_str, "") {
            eprintln!("[StatBarrier][WARN] 清空正文索引失败 ({}): {}", path_str, e);
        }
    }
    Ok(Some((merged, final_txt)))
}

fn build_fresh_snippet(content: &str, max_chars: usize) -> Option<String> {
    let preview = content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ");
    if preview.is_empty() {
        return None;
    }
    Some(preview.chars().take(max_chars).collect())
}

/// 在返回 Top-K 命中前执行微秒级 `fs::metadata` 新鲜度校验屏障。
///
/// - 文件存在且 `size`/`mtime` 变更：就地刷新 DB 并更新返回命中的 `asset` 与 `matched_snippet`；
/// - 文件已删（`NotFound` 且为真实本地磁盘记录）：标记 `missing`、清理旧切片并从结果中剔除；
/// - 虚拟/非本地路径或权限错误：安全降级保留，不 panic。
pub fn verify_and_refresh_hits_stat(
    storage: &dyn StorageProvider,
    hits: Vec<AssetSearchHit>,
) -> Vec<AssetSearchHit> {
    if hits.is_empty() {
        return hits;
    }
    let default_owner = Config::load_effective_or_default().effective_default_owner();
    let mut verified = Vec::with_capacity(hits.len());

    for mut hit in hits {
        let path_str = hit.asset.path.clone();
        if is_virtual_or_non_local_path(&path_str) {
            verified.push(hit);
            continue;
        }
        match fs::metadata(&path_str) {
            Ok(meta) => {
                if meta.is_file() && needs_disk_refresh(&hit.asset, &meta) {
                    match refresh_asset_from_disk(
                        storage,
                        &path_str,
                        &default_owner,
                        None,
                        DEFAULT_STAT_REFRESH_MAX_BYTES,
                    ) {
                        Ok(Some((updated_asset, fresh_txt))) => {
                            hit.asset = updated_asset;
                            if let Some(txt) = fresh_txt {
                                hit.matched_snippet = build_fresh_snippet(&txt, 220);
                                hit.matched_line = Some(1);
                                hit.matched_segment_summary = None;
                                hit.matched_segment_locator = None;
                            }
                            if !hit.matched_channels.iter().any(|c| c == "stat_refreshed") {
                                hit.matched_channels.push("stat_refreshed".to_string());
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            eprintln!(
                                "[StatBarrier][WARN] 读时刷新资产失败 ({}): {}",
                                path_str, e
                            );
                        }
                    }
                }
                verified.push(hit);
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if has_disk_fingerprint(&hit.asset) {
                    if let Err(e) = mark_asset_missing_and_clean(storage, &path_str) {
                        eprintln!(
                            "[StatBarrier][WARN] 标记已删资产 missing 失败 ({}): {}",
                            path_str, e
                        );
                    }
                    continue;
                }
                verified.push(hit);
            }
            Err(_) => {
                // 权限错误或其他 OS I/O 异常安全降级保留
                verified.push(hit);
            }
        }
    }

    verified
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::asset_search::{AssetSearchEngine, AssetSearchOptions};
    use crate::storage::models::AssetSegmentRecord;
    use crate::storage::Storage;

    fn ingest_file(storage: &Storage, path: &Path) -> AssetRecord {
        let path_str = path.to_string_lossy().to_string();
        let (rec, _) = refresh_asset_from_disk(
            storage.provider().as_ref(),
            &path_str,
            "user:tester",
            Some("write_file"),
            DEFAULT_STAT_REFRESH_MAX_BYTES,
        )
        .expect("refresh")
        .expect("asset record");
        rec
    }

    #[test]
    fn test_stat_barrier_refreshes_externally_modified_file() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("guide.md");
        fs::write(&file, "# Alpha Guide\nold_marker_token_v1\n").expect("write v1");
        let path_str = file.to_string_lossy().to_string();
        ingest_file(&storage, &file);

        // 确保绕过 Hook 直接改写文件，且覆盖不同长度内容
        std::thread::sleep(std::time::Duration::from_millis(15));
        fs::write(
            &file,
            "# Alpha Guide\nbrand_new_refreshed_marker_v2\nextra line for fresh stat\n",
        )
        .expect("write v2");

        let mut opts = AssetSearchOptions::new("old_marker_token_v1", 5);
        opts.hybrid = false;
        let hits = AssetSearchEngine::search_with_query_vec(
            storage.provider().as_ref(),
            &opts,
            None,
        )
        .expect("search");
        assert_eq!(hits.len(), 1);
        assert!(
            hits[0]
                .matched_snippet
                .as_deref()
                .unwrap_or("")
                .contains("brand_new_refreshed_marker_v2"),
            "读时 stat 屏障应刷新返回片段为最新磁盘内容，实际: {:?}",
            hits[0].matched_snippet
        );
        assert!(hits[0].matched_channels.contains(&"stat_refreshed".to_string()));

        // 验证 DB 中的 content_text 已同步更新为新内容
        let stored_txt = storage
            .get_asset_content(&path_str)
            .expect("get content")
            .unwrap_or_default();
        assert!(stored_txt.contains("brand_new_refreshed_marker_v2"));
        assert!(!stored_txt.contains("old_marker_token_v1"));
    }

    #[test]
    fn test_stat_barrier_marks_deleted_file_missing_and_drops_hit() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("obsolete.md");
        fs::write(&file, "# Obsolete Note\nunique_deleted_barrier_token\n").expect("write");
        let path_str = file.to_string_lossy().to_string();
        ingest_file(&storage, &file);

        // 写入一条语义切片确认删除时会一并清理
        storage
            .replace_asset_segments(
                &path_str,
                &[AssetSegmentRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    asset_path: path_str.clone(),
                    segment_index: 0,
                    segment_kind: "section".to_string(),
                    locator: "L1-L2".to_string(),
                    title: Some("Obsolete".to_string()),
                    content_text: "unique_deleted_barrier_token".to_string(),
                    semantic_summary: "obsolete summary".to_string(),
                    entities_json: "[]".to_string(),
                    modality: "document".to_string(),
                    extraction_tier: "L1".to_string(),
                    content_sha256: "abc".to_string(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed seg");

        // 绕过 Hook 直接删除磁盘文件
        fs::remove_file(&file).expect("remove");

        let mut opts = AssetSearchOptions::new("unique_deleted_barrier_token", 5);
        opts.hybrid = false;
        let hits = AssetSearchEngine::search_with_query_vec(
            storage.provider().as_ref(),
            &opts,
            None,
        )
        .expect("search");
        assert!(hits.is_empty(), "已删文件应被读时 stat 屏障剔除");

        let db_asset = storage
            .get_asset_by_path(&path_str)
            .expect("get asset")
            .expect("asset exists");
        assert_eq!(db_asset.status, "missing");
        let remaining_segs = storage
            .list_asset_segments(&path_str, 10)
            .expect("list segs");
        assert!(remaining_segs.is_empty(), "已删文件旧切片应被清空");
    }

    #[test]
    fn test_stat_barrier_degrades_safely_for_virtual_paths() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let virtual_asset = AssetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            path: "https://example.com/virtual/doc.md".to_string(),
            asset_type: "document".to_string(),
            owner: "user:tester".to_string(),
            security_level: "public".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("virtual doc".to_string()),
            desc_kv: json!({"mtime_secs": 12345}),
            usage: None,
            size_bytes: Some(100),
            file_count: None,
            tags: vec![],
            status: "active".to_string(),
        };
        let rel_asset = AssetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            path: "relative/virtual/item.md".to_string(),
            asset_type: "document".to_string(),
            owner: "user:tester".to_string(),
            security_level: "public".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("relative doc".to_string()),
            desc_kv: json!({"mtime_secs": 12345}),
            usage: None,
            size_bytes: Some(50),
            file_count: None,
            tags: vec![],
            status: "active".to_string(),
        };
        let mk_hit = |asset: AssetRecord| AssetSearchHit {
            asset,
            score: 1.0,
            matched_channels: vec!["bm25_fts".to_string()],
            matched_sections: vec![],
            reasoning_paths: vec![],
            matched_line: None,
            matched_snippet: None,
            matched_segment_locator: None,
            matched_segment_summary: None,
            match_tier: "deterministic".to_string(),
        };
        let out = verify_and_refresh_hits_stat(
            storage.provider().as_ref(),
            vec![mk_hit(virtual_asset), mk_hit(rel_asset)],
        );
        assert_eq!(out.len(), 2, "虚拟 URI 与相对路径应安全保留不误标 missing");
    }

    #[test]
    fn test_refresh_asset_preserves_existing_tier_and_restricts_sensitive() {
        let dir = tempfile::tempdir().expect("tempdir");
        let storage = Storage::open_in_memory().expect("open_in_memory");

        let shallow_file = dir.path().join("notes.md");
        std::fs::write(&shallow_file, "# Shallow note\nhello").expect("write notes");
        let shallow_path = shallow_file.to_string_lossy().to_string();
        storage
            .upsert_asset(&AssetRecord {
                id: uuid::Uuid::new_v4().to_string(),
                path: shallow_path.clone(),
                asset_type: "document".to_string(),
                owner: "user:tester".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "shallow".to_string(),
                description: Some("shallow".to_string()),
                desc_kv: json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: None,
                tags: vec![],
                status: "active".to_string(),
            })
            .expect("upsert shallow");

        let (refreshed, _) = refresh_asset_from_disk(
            storage.provider().as_ref(),
            &shallow_path,
            "user:tester",
            None,
            1024 * 1024,
        )
        .expect("refresh shallow")
        .expect("some shallow");
        assert_eq!(refreshed.scan_tier, "shallow", "must preserve existing shallow tier");

        let secret_file = dir.path().join("SECRETS.JSON");
        std::fs::write(&secret_file, "{\"token\":\"dummy\"}").expect("write secret");
        let secret_path = secret_file.to_string_lossy().to_string();
        let (secret_rec, _) = refresh_asset_from_disk(
            storage.provider().as_ref(),
            &secret_path,
            "user:tester",
            None,
            1024 * 1024,
        )
        .expect("refresh secret")
        .expect("some secret");
        assert_eq!(secret_rec.scan_tier, "restricted", "sensitive file must use restricted tier");
    }
}
