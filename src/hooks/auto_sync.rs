use std::fs;
use std::path::Path;
use anyhow::Result;
use crate::storage::Storage;
use crate::storage::models::{AssetRecord, ChangeRecord, FactNodeRecord};
use crate::scanner::importance::{ImportanceScorer, RuleBasedImportanceScorer};

/// 自动回写同步报告
#[derive(Debug, Clone, Default)]
pub struct AutoSyncResult {
    pub asset_registered: bool,
    pub memory_created: Option<String>,
    pub topology_updated: bool,
    pub reason: String,
}

/// Post-Hook 全自动回写引擎
pub struct AutoSyncEngine {
    storage: Storage,
    scorer: Box<dyn ImportanceScorer>,
    blacklist_patterns: Vec<String>,
    default_owner: String,
}

impl AutoSyncEngine {
    pub fn new(storage: Storage) -> Self {
        let cfg = crate::config::Config::load_effective_or_default();
        let mut blacklist_patterns = vec![
            ".git".to_string(),
            "node_modules".to_string(),
            "__pycache__".to_string(),
            ".agent-body".to_string(),
            "target".to_string(),
            ".venv".to_string(),
            ".cache".to_string(),
        ];
        for p in cfg.assets.ignore_patterns.iter() {
            if !blacklist_patterns.contains(p) {
                blacklist_patterns.push(p.clone());
            }
        }
        let default_owner = cfg.effective_default_owner();
        Self {
            storage,
            scorer: Box::new(RuleBasedImportanceScorer::with_ignore_patterns(
                0.35,
                cfg.assets.ignore_patterns,
            )),
            blacklist_patterns,
            default_owner,
        }
    }

    /// 评估路径是否在黑名单中 (规约 #6 白黑名单深度法则)
    pub fn is_blacklisted(&self, path: &Path) -> bool {
        for comp in path.components() {
            let comp_str = comp.as_os_str().to_string_lossy();
            for pattern in &self.blacklist_patterns {
                if pattern.trim_matches('/').trim_matches('*') == comp_str {
                    return true;
                }
            }
        }
        false
    }

    /// 执行完整的产出文件后置自动同步 (资产注册 + 门禁记忆沉淀 + 拓扑关联)
    pub fn sync_file_output(&self, path_str: &str, tool_name: &str) -> Result<AutoSyncResult> {
        let path = Path::new(path_str);

        // 1. 黑名单目录严格过滤（无论文件当前是否已在磁盘生成，黑名单目录一律最优先拦截）
        if self.is_blacklisted(path) {
            return Ok(AutoSyncResult {
                asset_registered: false,
                memory_created: None,
                topology_updated: false,
                reason: "命中黑名单目录，依据白黑名单深度法则严禁入库".to_string(),
            });
        }

        if !path.exists() {
            return Ok(AutoSyncResult {
                asset_registered: false,
                memory_created: None,
                topology_updated: false,
                reason: "目标文件在宿主机上不存在，跳过回写".to_string(),
            });
        }

        let mut res = AutoSyncResult::default();

        // 2. 自动资产注册 (Asset Catalog Ingestion)
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let cls = crate::scanner::multimodal_ext::classify_asset_path(path);
        let asset_type = cls.asset_type;

        let metadata = path.metadata().ok();
        let size_bytes = metadata.map(|m| m.len() as i64);
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();

        let extracted = crate::scanner::metadata::HeuristicMetadataExtractor::extract(
            path,
            asset_type,
            "deep",
            None,
            size_bytes,
        );
        let mut tags = cls.tags;
        if !tags.iter().any(|t| t == "agent_output") {
            tags.push("agent_output".to_string());
        }
        for t in extracted.extra_tags {
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        let mut desc_kv = extracted.desc_kv;
        if let Some(obj) = desc_kv.as_object_mut() {
            obj.insert("created_by_tool".to_string(), serde_json::json!(tool_name));
        }

        let asset_rec = AssetRecord {
            id: uuid::Uuid::new_v4().to_string(),
            path: path_str.to_string(),
            asset_type: asset_type.to_string(),
            owner: self.default_owner.clone(),
            security_level: extracted.security_level,
            scan_tier: "deep".to_string(),
            description: Some(extracted.description),
            desc_kv,
            usage: extracted.usage,
            size_bytes,
            file_count: None,
            tags,
            status: "active".to_string(),
        };

        let existing = self.storage.get_asset_by_path(path_str).ok().flatten();
        let mut merged = crate::scanner::metadata::merge_with_existing_asset(asset_rec, existing.as_ref());
        if let Some(obj) = merged.desc_kv.as_object_mut() {
            obj.remove("stale_pending");
            obj.remove("stale_reason");
            obj.remove("pending_size_bytes");
        }
        self.storage.upsert_asset(&merged)?;
        let base_txt = crate::scanner::metadata::extract_indexable_content_text(
            path,
            &merged.scan_tier,
            131_072,
        );
        let modality = merged
            .desc_kv
            .get("modality")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| crate::scanner::infer_modality(&merged.asset_type, ext).to_string());
        let (segs, seg_agg) = if merged.scan_tier != "shallow" && merged.asset_type != "directory" {
            crate::scanner::SemanticSegmentExtractor::extract_segments_for_file(
                path,
                &merged.asset_type,
                &modality,
                base_txt.as_deref(),
            )
        } else {
            (Vec::new(), String::new())
        };
        if !segs.is_empty() {
            if let Err(e) = self.storage.replace_asset_segments(path_str, &segs) {
                eprintln!("[AutoSync][WARN] 更新语义切片失败 ({}): {}", path_str, e);
            }
        } else if merged.scan_tier != "shallow" && merged.asset_type != "directory" {
            if let Err(e) = self.storage.delete_asset_segments_for_path(path_str) {
                eprintln!("[AutoSync][WARN] 清理旧语义切片失败 ({}): {}", path_str, e);
            }
        }
        let final_txt = match base_txt {
            Some(t) if !t.trim().is_empty() => Some(t),
            _ if !seg_agg.trim().is_empty() => Some(seg_agg),
            _ => None,
        };
        if let Some(txt) = final_txt {
            if let Err(e) = self.storage.update_asset_content(path_str, &txt) {
                eprintln!("[AutoSync][WARN] 更新正文索引失败 ({}): {}", path_str, e);
            }
        } else if merged.scan_tier != "shallow" && merged.asset_type != "directory" {
            if let Err(e) = self.storage.update_asset_content(path_str, "") {
                eprintln!("[AutoSync][WARN] 清空正文索引失败 ({}): {}", path_str, e);
            }
        }
        res.asset_registered = true;

        // 同步刷新脚本/文档静态依赖边（保持拓扑实时新鲜）
        if matches!(ext, "rs" | "py" | "sh" | "bash" | "js" | "ts" | "toml" | "yaml" | "yml" | "md") {
            let links_engine = crate::links::LinksEngine::new(std::sync::Arc::new(self.storage.clone()));
            if let Err(e) = links_engine.refresh_links_for_asset(path) {
                eprintln!("[AutoSync][WARN] 刷新静态依赖边失败 ({}): {}", path_str, e);
            }
        }

        // 3. 记录结构化文件变更台账至 changes（不再向长期记忆 memories 灌水文件流水账）
        let score = self.scorer.score_asset(path, asset_type, size_bytes, None);
        if !score.is_noise {
            let change_type = if tool_name.contains("write") {
                "file_written"
            } else if tool_name.contains("edit") {
                "file_edited"
            } else {
                "file_synced"
            };
            let mut summary_lines = Vec::new();
            if let Ok(content) = fs::read_to_string(path) {
                for line in content.lines().take(5) {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        summary_lines.push(trimmed.to_string());
                    }
                }
            }
            let change_rec = ChangeRecord {
                id: None,
                change_type: change_type.to_string(),
                target: path_str.to_string(),
                description: Some(format!("文件产出同步 ({}): {}", tool_name, file_name)),
                details: serde_json::json!({
                    "asset_type": asset_type,
                    "ext": ext,
                    "size_bytes": size_bytes,
                    "summary_preview": summary_lines.join(" "),
                }),
                source: format!("hook:{}", tool_name),
                source_session: None,
                created_at: None,
            };
            if let Err(e) = self.storage.record_change(&change_rec) {
                eprintln!("[AutoSync][WARN] 记录文件变更台账失败 ({}): {}", path_str, e);
            }
        }

        // 4. 宏观属性图拓扑刷新
        let node_id = format!("file:{}", path_str);
        let fact_node = FactNodeRecord {
            id: node_id.clone(),
            node_type: "file".to_string(),
            name: file_name.to_string(),
            label: format!("{}:{}", asset_type, file_name),
            properties: serde_json::json!({
                "path": path_str,
                "asset_type": asset_type,
                "source": "hook_auto_sync"
            }),
            updated_at: Some(chrono::Local::now().to_rfc3339()),
        };
        if let Err(e) = self.storage.upsert_fact_node(&fact_node) {
            eprintln!("[AutoSync][WARN] 刷新属性图节点失败 ({}): {}", node_id, e);
        }
        res.topology_updated = true;
        res.reason = "产出文件自动完成资产入库、变更台账记录与属性图关联".to_string();

        Ok(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_sync_file_output_full_flow() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = AutoSyncEngine::new(storage.clone());

        // 创建带 /work/ 目录且 .md 后缀的临时文件，验证同步仅落资产、拓扑与 changes 台账，不再污染 memories
        let temp_dir = tempfile::tempdir().expect("temp dir");
        let work_dir = temp_dir.path().join("work");
        fs::create_dir_all(&work_dir).expect("create dir");
        let file_path = work_dir.join("architecture.md");
        fs::write(&file_path, "# Architecture 架构重构决策记录\n核心设计原则落地于 Phase 14。\n第二行重要信息").expect("write file");
        let path = file_path.to_str().unwrap();

        let sync_res = engine.sync_file_output(path, "write_file").expect("sync");
        assert!(sync_res.asset_registered);
        assert!(sync_res.topology_updated);
        assert!(sync_res.memory_created.is_none(), "auto_sync 不应再向 memories 灌水文件流水账");

        // 验证资产已注册
        let asset = storage.get_asset_by_path(path).unwrap().expect("asset");
        assert_eq!(asset.asset_type, "document");

        // 验证 memories 未被污染，changes 正确记账
        let mems = storage.list_all_active_memories(10).unwrap();
        assert!(mems.is_empty(), "auto_sync 不应写入 memories 表");
        let changes = storage.list_changes(10).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].target, path);
        assert_eq!(changes[0].change_type, "file_written");

        // 再次编辑同一文件，changes 追加 edit 记录，memories 仍保持干净
        fs::write(&file_path, "# Architecture v2 架构演进\n全新 Phase 38 更新").expect("rewrite");
        let sync_res2 = engine.sync_file_output(path, "edit_file").expect("sync2");
        assert!(sync_res2.memory_created.is_none());
        assert!(storage.list_all_active_memories(20).unwrap().is_empty());
        let changes_after = storage.list_changes(10).unwrap();
        assert_eq!(changes_after.len(), 2);
        assert!(changes_after.iter().any(|c| c.change_type == "file_edited"));
    }

    #[test]
    fn test_auto_sync_blocks_blacklist_path() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = AutoSyncEngine::new(storage);

        let sync_res = engine.sync_file_output("/root/new/work/frontend/node_modules/lib/test.js", "write_file").expect("sync");
        assert!(!sync_res.asset_registered);
        assert!(sync_res.reason.contains("黑名单"));
    }
}
