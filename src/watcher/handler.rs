use anyhow::Result;
use crate::storage::Storage;
use crate::storage::models::{AssetRecord, ChangeRecord};
use crate::scanner::Scanner;
use crate::watcher::{FileChangeEvent, FileChangeKind};

const MAX_ACTIVE_CAPSULES_CHECK: usize = 32;

/// Watcher 物理漂移与活跃锁 / 活跃接力胶囊的冲突摘要
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutOfAgentConflictSummary {
    pub conflicting_locks: Vec<String>,
    pub conflicting_capsules: Vec<String>,
}

impl OutOfAgentConflictSummary {
    pub fn is_empty(&self) -> bool {
        self.conflicting_locks.is_empty() && self.conflicting_capsules.is_empty()
    }
}

/// 纯词法规范化冲突比对路径（零额外文件系统 I/O）
fn normalize_conflict_path(raw: &str) -> String {
    let s = raw.trim().replace('\\', "/");
    if s.is_empty() {
        return String::new();
    }
    let is_abs = s.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(last) = parts.last() {
                if *last != ".." {
                    parts.pop();
                    continue;
                }
            }
            if !is_abs {
                parts.push(seg);
            }
            continue;
        }
        parts.push(seg);
    }
    if is_abs {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

/// 按 `/` 路径边界判定两个已规范化路径是否相等或互为祖先/子孙（避免 `/tmp/foo` 误匹配 `/tmp/foobar`）
fn paths_overlap_boundary(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    if a == "/" {
        return b.starts_with('/');
    }
    if b == "/" {
        return a.starts_with('/');
    }
    a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
}

fn is_path_resource_type(resource_type: &str) -> bool {
    matches!(
        resource_type.trim().to_ascii_lowercase().as_str(),
        "file" | "dir" | "directory" | "workspace" | "path"
    )
}

fn is_lock_expired(expires_at: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
    let raw = expires_at.trim();
    if raw.is_empty() {
        return false;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return dt.with_timezone(&chrono::Utc) <= now;
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S") {
        return naive.and_utc() <= now;
    }
    if let Ok(ts) = raw.parse::<i64>() {
        if let Some(dt) = chrono::DateTime::from_timestamp(ts, 0) {
            return dt <= now;
        }
    }
    // 无法解析时保守视为未过期
    false
}

/// 检测物理变更路径是否与活跃协同锁或活跃接力胶囊存在 `OUT_OF_AGENT` 漂移冲突
pub fn detect_out_of_agent_conflicts(
    storage: &Storage,
    changed_path: &str,
) -> OutOfAgentConflictSummary {
    let changed_norm = normalize_conflict_path(changed_path);
    if changed_norm.is_empty() {
        return OutOfAgentConflictSummary::default();
    }

    let now = chrono::Utc::now();
    let mut conflicting_locks = Vec::new();
    if let Ok(locks) = storage.list_coordination_locks(None) {
        for lock in locks {
            if !is_path_resource_type(&lock.resource_type) {
                continue;
            }
            if is_lock_expired(&lock.expires_at, now) {
                continue;
            }
            let lock_norm = normalize_conflict_path(&lock.resource_id);
            if paths_overlap_boundary(&changed_norm, &lock_norm) {
                let label = format!("{}:{}", lock.resource_type, lock.resource_id);
                if !conflicting_locks.contains(&label) {
                    conflicting_locks.push(label);
                }
            }
        }
    }

    let mut conflicting_capsules = Vec::new();
    if let Ok(capsules) = storage.list_body_checkpoints(Some("active"), MAX_ACTIVE_CAPSULES_CHECK) {
        for cp in capsules {
            let mut matched = false;
            if let Some(ref ws) = cp.workspace_root {
                let ws_norm = normalize_conflict_path(ws);
                if paths_overlap_boundary(&changed_norm, &ws_norm) {
                    matched = true;
                }
            }
            if !matched {
                for af in &cp.active_files {
                    let af_norm = normalize_conflict_path(af);
                    if paths_overlap_boundary(&changed_norm, &af_norm) {
                        matched = true;
                        break;
                    }
                }
            }
            if matched && !conflicting_capsules.contains(&cp.checkpoint_id) {
                conflicting_capsules.push(cp.checkpoint_id);
            }
        }
    }

    OutOfAgentConflictSummary {
        conflicting_locks,
        conflicting_capsules,
    }
}

fn record_drift_conflict_audit(
    storage: &Storage,
    path_str: &str,
    change_kind: &str,
    conflicts: &OutOfAgentConflictSummary,
) {
    crate::audit::AuditLogger::record_best_effort(
        storage,
        crate::audit::AuditEventInput::out_of_agent(
            "watcher_inotify",
            "watcher",
            "drift_conflict",
            "out_of_agent_drift_conflict",
        )
        .with_target("file", path_str.to_string())
        .with_outcome("warn")
        .with_delta(serde_json::json!({
            "change_kind": change_kind,
            "conflicting_locks": conflicts.conflicting_locks,
            "conflicting_capsules": conflicts.conflicting_capsules,
        })),
    );
}

pub struct ChangeHandler {
    storage: Storage,
    scanner: Scanner,
    noise_filter: crate::scanner::NoiseFilter,
    event_bus: Option<crate::hooks::EventBusHandle>,
    default_owner: String,
}

impl ChangeHandler {
    pub fn new(storage: Storage) -> Result<Self> {
        let cfg = crate::config::Config::load_effective_or_default();
        Self::with_options(
            storage,
            None,
            cfg.assets.ignore_patterns.clone(),
            cfg.effective_default_owner(),
        )
    }

    pub fn with_event_bus(storage: Storage, event_bus: crate::hooks::EventBusHandle) -> Result<Self> {
        let cfg = crate::config::Config::load_effective_or_default();
        Self::with_options(
            storage,
            Some(event_bus),
            cfg.assets.ignore_patterns.clone(),
            cfg.effective_default_owner(),
        )
    }

    pub fn with_options(
        storage: Storage,
        event_bus: Option<crate::hooks::EventBusHandle>,
        ignore_patterns: Vec<String>,
        default_owner: String,
    ) -> Result<Self> {
        let scanner = Scanner::with_options(storage.clone(), ignore_patterns.clone(), default_owner.clone())?;
        Ok(Self {
            storage,
            scanner,
            noise_filter: crate::scanner::NoiseFilter::with_ignore_patterns(ignore_patterns),
            event_bus,
            default_owner,
        })
    }

    /// 处理一组防抖后的文件变更事件
    pub fn process_events(&self, events: &[FileChangeEvent]) -> Result<usize> {
        let mut processed = 0;

        for event in events {
            let path_str = event.path.to_string_lossy().to_string();

            match event.kind {
                FileChangeKind::Created | FileChangeKind::Modified => {
                    if !event.path.exists() {
                        continue;
                    }

                    let is_dir = event.path.is_dir();
                    let tier = self.scanner.determine_tier(&event.path);

                    if is_dir {
                        if tier == "shallow" {
                            // 黑名单目录：仅建档该目录本身标量，不深入
                            let record = AssetRecord {
                                id: uuid::Uuid::new_v4().to_string(),
                                path: path_str.clone(),
                                asset_type: "directory".to_string(),
                                owner: "system".to_string(),
                                security_level: "confidential".to_string(),
                                scan_tier: "shallow".to_string(),
                                description: Some("黑名单目录 (动态感知)".to_string()),
                                desc_kv: serde_json::json!({"policy": "shallow_watcher_blocked"}),
                                usage: None,
                                size_bytes: None,
                                file_count: None,
                                tags: vec!["shallow_blacklist".to_string()],
                                status: "active".to_string(),
                            };
                            self.storage.upsert_asset(&record)?;
                        }
                    } else if event.path.is_file() {
                        if tier == "shallow" {
                            // 黑名单子文件：直接跳过，既不入资产库也不记变更噪音
                            continue;
                        }
                        let metadata = event.path.metadata().ok();
                        let size_bytes = metadata.as_ref().map(|m| m.len() as i64);
                        let mtime_secs = metadata
                            .as_ref()
                            .and_then(|m| m.modified().ok())
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs());
                        let cls = crate::scanner::multimodal_ext::classify_asset_path(&event.path);
                        let asset_type = cls.asset_type;

                        let (should_record, imp_score) =
                            self.noise_filter.should_record(&event.path, asset_type, size_bytes, mtime_secs);
                        if !should_record {
                            // 噪声文件（.log / .swx / .pyc 等）跳过入库与变更审计
                            continue;
                        }

                        let extracted = crate::scanner::metadata::HeuristicMetadataExtractor::extract(
                            &event.path,
                            asset_type,
                            &tier,
                            Some(&imp_score),
                            size_bytes,
                        );
                        let mut tags = cls.tags;
                        for t in extracted.extra_tags {
                            if !tags.contains(&t) {
                                tags.push(t);
                            }
                        }

                        let record = AssetRecord {
                            id: uuid::Uuid::new_v4().to_string(),
                            path: path_str.clone(),
                            asset_type: asset_type.to_string(),
                            owner: self.default_owner.clone(),
                            security_level: extracted.security_level,
                            scan_tier: tier.clone(),
                            description: Some(extracted.description),
                            desc_kv: extracted.desc_kv,
                            usage: extracted.usage,
                            size_bytes,
                            file_count: None,
                            tags,
                            status: "active".to_string(),
                        };
                        let existing = self.storage.get_asset_by_path(&path_str).ok().flatten();
                        let merged = crate::scanner::metadata::merge_with_existing_asset(record, existing.as_ref());
                        self.storage.upsert_asset(&merged)?;
                        if let Some(txt) = crate::scanner::metadata::extract_indexable_content_text(
                            &event.path,
                            &merged.scan_tier,
                            131_072,
                        ) {
                            if let Err(e) = self.storage.update_asset_content(&path_str, &txt) {
                                eprintln!("[Watcher][WARN] 更新正文索引失败 ({}): {}", path_str, e);
                            }
                        }

                        if tier == "deep" {
                            let links_engine = crate::links::LinksEngine::new(std::sync::Arc::new(self.storage.clone()));
                            if let Err(e) = links_engine.refresh_links_for_asset(&event.path) {
                                eprintln!("[Watcher][WARN] 刷新资产链接失败 ({}): {}", path_str, e);
                            }
                        }
                    }

                    // 写入变更审计日志
                    let change_type = match event.kind {
                        FileChangeKind::Created => "file_created",
                        _ => "file_modified",
                    };
                    self.storage.record_change(&ChangeRecord {
                        id: None,
                        change_type: change_type.to_string(),
                        target: path_str.clone(),
                        description: Some("inotify 实时监听捕获并同步".to_string()),
                        details: serde_json::json!({"tier": tier}),
                        source: "watcher".to_string(),
                        source_session: None,
                        created_at: None,
                    })?;

                    if let Some(ref bus) = self.event_bus {
                        let now = chrono::Local::now().to_rfc3339();
                        let body_ev = match event.kind {
                            FileChangeKind::Created => crate::hooks::BodyEvent::FileCreated {
                                path: path_str.clone(),
                                source: "watcher".to_string(),
                                timestamp: now,
                            },
                            _ => crate::hooks::BodyEvent::FileModified {
                                path: path_str.clone(),
                                source: "watcher".to_string(),
                                timestamp: now,
                            },
                        };
                        let _delivered = bus.emit(body_ev);
                    }
                    let conflicts = detect_out_of_agent_conflicts(&self.storage, &path_str);
                    let mut sync_delta = serde_json::json!({"tier": tier});
                    if !conflicts.is_empty() {
                        if let Some(obj) = sync_delta.as_object_mut() {
                            obj.insert("drift_conflict".to_string(), serde_json::json!(true));
                        }
                    }
                    crate::audit::AuditLogger::record_best_effort(
                        &self.storage,
                        crate::audit::AuditEventInput::out_of_agent(
                            "watcher_inotify",
                            "watcher",
                            "fs_watch_sync",
                            change_type,
                        )
                        .with_target("file", path_str.clone())
                        .with_outcome("success")
                        .with_delta(sync_delta),
                    );
                    if !conflicts.is_empty() {
                        record_drift_conflict_audit(&self.storage, &path_str, change_type, &conflicts);
                    }
                    processed += 1;
                }

                FileChangeKind::Deleted => {
                    if let Ok(Some(mut asset)) = self.storage.get_asset_by_path(&path_str) {
                        asset.status = "missing".to_string();
                        self.storage.upsert_asset(&asset)?;
                    }
                    if let Err(e) = self.storage.delete_auto_links_for_source(&path_str) {
                        eprintln!("[Watcher][WARN] 清理已删文件源边失败 ({}): {}", path_str, e);
                    }
                    if let Err(e) = self.storage.delete_links_for_target(&path_str) {
                        eprintln!("[Watcher][WARN] 清理已删文件目标边失败 ({}): {}", path_str, e);
                    }
                    if let Err(e) = self.storage.delete_fact_node(&format!("file:{}", path_str)) {
                        eprintln!("[Watcher][WARN] 清理已删文件事实节点失败 ({}): {}", path_str, e);
                    }

                    let marker = format!("产出文件 `{}` 摘要:", path_str);
                    if let Err(e) = self.storage.archive_active_memories_containing(&marker) {
                        eprintln!(
                            "[Watcher][WARN] 归档已删文件关联记忆失败 ({}): {}",
                            path_str, e
                        );
                    }

                    self.storage.record_change(&ChangeRecord {
                        id: None,
                        change_type: "file_deleted".to_string(),
                        target: path_str.clone(),
                        description: Some("inotify 实时监听捕获删除".to_string()),
                        details: serde_json::json!({}),
                        source: "watcher".to_string(),
                        source_session: None,
                        created_at: None,
                    })?;

                    if let Some(ref bus) = self.event_bus {
                        let _delivered = bus.emit(crate::hooks::BodyEvent::FileDeleted {
                            path: path_str.clone(),
                            source: "watcher".to_string(),
                            timestamp: chrono::Local::now().to_rfc3339(),
                        });
                    }
                    let conflicts = detect_out_of_agent_conflicts(&self.storage, &path_str);
                    let mut delete_delta = serde_json::json!({"cascaded": true});
                    if !conflicts.is_empty() {
                        if let Some(obj) = delete_delta.as_object_mut() {
                            obj.insert("drift_conflict".to_string(), serde_json::json!(true));
                        }
                    }
                    crate::audit::AuditLogger::record_best_effort(
                        &self.storage,
                        crate::audit::AuditEventInput::out_of_agent(
                            "watcher_inotify",
                            "watcher",
                            "fs_watch_delete",
                            "file_deleted",
                        )
                        .with_target("file", path_str.clone())
                        .with_outcome("success")
                        .with_delta(delete_delta),
                    );
                    if !conflicts.is_empty() {
                        record_drift_conflict_audit(
                            &self.storage,
                            &path_str,
                            "file_deleted",
                            &conflicts,
                        );
                    }
                    processed += 1;
                }
            }
        }

        Ok(processed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use std::fs::File;
    use std::io::Write;

    #[test]
    fn test_change_handler_sync() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let file_path = tmp.path().join("watcher_sync.py");
        let mut f = File::create(&file_path).expect("create file");
        writeln!(f, "print('sync')").expect("write");

        let event = FileChangeEvent {
            path: file_path.clone(),
            kind: FileChangeKind::Created,
        };

        let processed = handler.process_events(&[event]).expect("process_events");
        assert_eq!(processed, 1);

        // 验证 assets 表同步
        let asset = storage.get_asset_by_path(&file_path.to_string_lossy())
            .expect("get_asset")
            .expect("should exist in assets");
        assert_eq!(asset.asset_type, "script");

        // 验证 changes 表同步
        let changes = storage.list_changes(10).expect("list_changes");
        assert!(!changes.is_empty());
        assert_eq!(changes[0].change_type, "file_created");
    }

    #[test]
    fn test_change_handler_blocks_noise_and_shallow_files() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let log_path = tmp.path().join("daemon.log");
        File::create(&log_path).unwrap().write_all(b"noise log").unwrap();

        let git_dir = tmp.path().join(".git");
        std::fs::create_dir_all(&git_dir).unwrap();
        let git_cfg = git_dir.join("config");
        File::create(&git_cfg).unwrap().write_all(b"[core]").unwrap();

        let processed = handler
            .process_events(&[
                FileChangeEvent { path: log_path.clone(), kind: FileChangeKind::Modified },
                FileChangeEvent { path: git_cfg.clone(), kind: FileChangeKind::Modified },
            ])
            .expect("process_events");

        assert_eq!(processed, 0, "噪声日志与 .git 内部文件必须被拦截");
        assert!(storage.get_asset_by_path(&log_path.to_string_lossy()).unwrap().is_none());
        assert!(storage.get_asset_by_path(&git_cfg.to_string_lossy()).unwrap().is_none());
        assert!(storage.list_changes(10).unwrap().is_empty());
    }

    #[test]
    fn test_change_handler_deleted_cascades_fts_fact_node_and_memories() {
        use crate::storage::models::{FactNodeRecord, MemoryRecord};

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let file_path = tmp.path().join("ephemeral_tool.py");
        File::create(&file_path).unwrap().write_all(b"print('hi')").unwrap();
        let path_str = file_path.to_string_lossy().to_string();

        handler
            .process_events(&[FileChangeEvent {
                path: file_path.clone(),
                kind: FileChangeKind::Created,
            }])
            .unwrap();
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: format!("file:{}", path_str),
                node_type: "file".to_string(),
                name: "ephemeral_tool.py".to_string(),
                label: "ephemeral_tool".to_string(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .unwrap();
        storage
            .insert_memory(&MemoryRecord {
                provenance: "unknown".to_string(),
                confidence: 0.0,
                trust_level: "low".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "mem-del-1".to_string(),
                memory_type: "note".to_string(),
                content: format!("产出文件 `{}` 摘要:\nprint('hi')", path_str),
                summary: None,
                source_agent: None,
                source_session: None,
                tags: vec![],
                weight: 0.7,
                pinned: false,
                status: "active".to_string(),
                embedding: vec![],
            })
            .unwrap();

        assert!(!storage.search_assets_fts("ephemeral_tool", 10).unwrap().is_empty());

        std::fs::remove_file(&file_path).unwrap();
        handler
            .process_events(&[FileChangeEvent {
                path: file_path,
                kind: FileChangeKind::Deleted,
            }])
            .unwrap();

        assert!(
            storage.search_assets_fts("ephemeral_tool", 10).unwrap().is_empty(),
            "已删除文件不应再被 FTS 召回"
        );
        assert!(storage.get_fact_node(&format!("file:{}", path_str)).unwrap().is_none());
        assert!(storage.list_all_active_memories(10).unwrap().is_empty());
    }

    #[test]
    fn test_change_handler_deleted_archives_memory_beyond_500_limit() {
        use crate::storage::models::MemoryRecord;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let file_path = tmp.path().join("old_report.md");
        File::create(&file_path).unwrap().write_all(b"# old").unwrap();
        let path_str = file_path.to_string_lossy().to_string();

        // 先写入目标关联记忆，再写入 520 条更新记忆，验证不再受 500 条缓存盲区限制
        let mk = |id: String, content: String| MemoryRecord {
            provenance: "unknown".to_string(),
            confidence: 0.0,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id,
            memory_type: "note".to_string(),
            content,
            summary: None,
            source_agent: None,
            source_session: None,
            tags: vec![],
            weight: 0.5,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };
        storage
            .insert_memory(&mk(
                "mem-oldest-target".to_string(),
                format!("产出文件 `{}` 摘要:\nold report", path_str),
            ))
            .unwrap();
        for i in 0..520usize {
            storage
                .insert_memory(&mk(format!("mem-filler-{}", i), format!("无关笔记 {}", i)))
                .unwrap();
        }

        std::fs::remove_file(&file_path).unwrap();
        handler
            .process_events(&[FileChangeEvent {
                path: file_path,
                kind: FileChangeKind::Deleted,
            }])
            .unwrap();

        let target_mem = storage
            .get_memory_by_id("mem-oldest-target")
            .unwrap()
            .expect("target memory record should still exist");
        assert_eq!(target_mem.status, "archived", "超出 500 条的最早关联记忆也必须被归档");
        assert_eq!(storage.list_all_active_memories(1000).unwrap().len(), 520);
    }

    fn make_test_lock(id: &str, resource_type: &str, resource_id: &str, expires_at: String) -> crate::storage::models::CoordinationLock {
        crate::storage::models::CoordinationLock {
            lock_id: id.to_string(),
            resource_type: resource_type.to_string(),
            resource_id: resource_id.to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "agent-a".to_string(),
            holder_pid: None,
            acquired_at: chrono::Utc::now().to_rfc3339(),
            expires_at,
            metadata: None,
        }
    }

    fn make_test_capsule(
        checkpoint_id: &str,
        workspace_root: Option<&str>,
        active_files: Vec<&str>,
        status: &str,
    ) -> crate::storage::models::BodyCheckpointRecord {
        crate::storage::models::BodyCheckpointRecord {
            checkpoint_id: checkpoint_id.to_string(),
            body_id: "body-test".to_string(),
            from_brain: "brain-a".to_string(),
            session_id: "sess-a".to_string(),
            goal_summary: "test goal".to_string(),
            active_files: active_files.into_iter().map(str::to_string).collect(),
            active_locks: Vec::new(),
            verified_facts: Vec::new(),
            open_blockers: Vec::new(),
            next_step_hint: "next".to_string(),
            token_budget: 256,
            status: status.to_string(),
            evidence_sha256: "deadbeef".to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
            resumed_by_brain: None,
            resumed_at: None,
            tx_epoch: 0,
            fast_weight_snapshot_id: None,
            fast_weight_base_model: None,
            workspace_root: workspace_root.map(str::to_string),
        }
    }

    #[test]
    fn test_drift_conflict_absent_without_locks_or_capsules() {
        use crate::storage::models::AuditQueryFilter;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let file_path = tmp.path().join("clean_file.py");
        File::create(&file_path).unwrap().write_all(b"print('ok')").unwrap();
        let path_str = file_path.to_string_lossy().to_string();

        let processed = handler
            .process_events(&[FileChangeEvent {
                path: file_path,
                kind: FileChangeKind::Modified,
            }])
            .unwrap();
        assert_eq!(processed, 1);

        let drift_events = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("drift_conflict".to_string()),
                target_contains: Some(path_str.clone()),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert!(drift_events.is_empty(), "无锁无胶囊时不应产生 drift_conflict 审计事件");

        let sync_events = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("fs_watch_sync".to_string()),
                target_contains: Some(path_str),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(sync_events.len(), 1);
        assert!(
            sync_events[0].before_after_delta.get("drift_conflict").is_none(),
            "无冲突时原审计 delta 不应含 drift_conflict 字段"
        );
    }

    #[test]
    fn test_drift_conflict_matches_active_file_and_dir_locks_with_boundary() {
        use crate::storage::models::AuditQueryFilter;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let dir_foo = tmp.path().join("foo");
        let dir_foobar = tmp.path().join("foobar");
        std::fs::create_dir_all(&dir_foo).unwrap();
        std::fs::create_dir_all(&dir_foobar).unwrap();

        let locked_file = dir_foobar.join("locked.py");
        let child_in_foo = dir_foo.join("child.py");
        let sibling_in_foobar = dir_foobar.join("other.py");
        File::create(&locked_file).unwrap().write_all(b"print(1)").unwrap();
        File::create(&child_in_foo).unwrap().write_all(b"print(2)").unwrap();
        File::create(&sibling_in_foobar).unwrap().write_all(b"print(3)").unwrap();

        let future = (chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339();
        let past = (chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339();
        storage
            .insert_coordination_lock(&make_test_lock(
                "lock-dir-foo",
                "directory",
                &format!("{}/", dir_foo.to_string_lossy()),
                future.clone(),
            ))
            .unwrap();
        storage
            .insert_coordination_lock(&make_test_lock(
                "lock-file-target",
                "file",
                &locked_file.to_string_lossy(),
                future,
            ))
            .unwrap();
        storage
            .insert_coordination_lock(&make_test_lock(
                "lock-expired-sibling",
                "file",
                &sibling_in_foobar.to_string_lossy(),
                past,
            ))
            .unwrap();
        storage
            .insert_coordination_lock(&make_test_lock(
                "lock-port",
                "port",
                "8080",
                (chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339(),
            ))
            .unwrap();

        // /tmp/.../foobar/other.py 不应误命中目录锁 /tmp/.../foo，也不应命中已过期锁
        assert!(detect_out_of_agent_conflicts(&storage, &sibling_in_foobar.to_string_lossy()).is_empty());

        // Modified: 命中目录锁 /tmp/.../foo
        handler
            .process_events(&[FileChangeEvent {
                path: child_in_foo.clone(),
                kind: FileChangeKind::Modified,
            }])
            .unwrap();

        let child_str = child_in_foo.to_string_lossy().to_string();
        let child_drifts = storage
            .query_audit_events(&AuditQueryFilter {
                domain: Some("OUT_OF_AGENT".to_string()),
                category: Some("drift_conflict".to_string()),
                target_contains: Some(child_str.clone()),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(child_drifts.len(), 1);
        assert_eq!(child_drifts[0].action, "out_of_agent_drift_conflict");
        assert_eq!(child_drifts[0].outcome, "warn");
        assert_eq!(child_drifts[0].before_after_delta["change_kind"], "file_modified");
        let locks_json = child_drifts[0].before_after_delta["conflicting_locks"]
            .as_array()
            .expect("conflicting_locks array");
        assert_eq!(locks_json.len(), 1);
        assert!(locks_json[0].as_str().unwrap().starts_with("directory:"));

        let child_sync = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("fs_watch_sync".to_string()),
                target_contains: Some(child_str),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(child_sync.len(), 1);
        assert_eq!(child_sync[0].before_after_delta["drift_conflict"], true);

        // Deleted: 命中文件锁 /tmp/.../foobar/locked.py
        std::fs::remove_file(&locked_file).unwrap();
        handler
            .process_events(&[FileChangeEvent {
                path: locked_file.clone(),
                kind: FileChangeKind::Deleted,
            }])
            .unwrap();

        let locked_str = locked_file.to_string_lossy().to_string();
        let del_drifts = storage
            .query_audit_events(&AuditQueryFilter {
                domain: Some("OUT_OF_AGENT".to_string()),
                category: Some("drift_conflict".to_string()),
                target_contains: Some(locked_str.clone()),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(del_drifts.len(), 1);
        assert_eq!(del_drifts[0].action, "out_of_agent_drift_conflict");
        assert_eq!(del_drifts[0].outcome, "warn");
        assert_eq!(del_drifts[0].before_after_delta["change_kind"], "file_deleted");
        assert_eq!(
            del_drifts[0].before_after_delta["conflicting_locks"],
            serde_json::json!([format!("file:{}", locked_str)])
        );

        let del_ev = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("fs_watch_delete".to_string()),
                target_contains: Some(locked_str),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(del_ev.len(), 1);
        assert_eq!(del_ev[0].before_after_delta["drift_conflict"], true);
    }

    #[test]
    fn test_drift_conflict_matches_active_capsule_and_ignores_resumed() {
        use crate::storage::models::AuditQueryFilter;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let handler = ChangeHandler::new(storage.clone()).expect("new handler");

        let tmp = tempdir().expect("tempdir");
        let ws = tmp.path().join("proj");
        let ws_sibling = tmp.path().join("proj_other");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&ws_sibling).unwrap();

        let active_target = tmp.path().join("standalone_note.md");
        let ws_file = ws.join("main.py");
        let sibling_file = ws_sibling.join("safe.py");
        File::create(&active_target).unwrap().write_all(b"# note").unwrap();
        File::create(&ws_file).unwrap().write_all(b"print('ws')").unwrap();
        File::create(&sibling_file).unwrap().write_all(b"print('safe')").unwrap();

        storage
            .insert_body_checkpoint(&make_test_capsule(
                "cp-active-1",
                Some(&ws.to_string_lossy()),
                vec![&active_target.to_string_lossy()],
                "active",
            ))
            .unwrap();
        storage
            .insert_body_checkpoint(&make_test_capsule(
                "cp-resumed-1",
                Some(&ws_sibling.to_string_lossy()),
                vec![&sibling_file.to_string_lossy()],
                "resumed",
            ))
            .unwrap();

        // 边界隔离 + 仅匹配 active 胶囊
        assert!(detect_out_of_agent_conflicts(&storage, &sibling_file.to_string_lossy()).is_empty());

        handler
            .process_events(&[FileChangeEvent {
                path: active_target.clone(),
                kind: FileChangeKind::Modified,
            }])
            .unwrap();

        let target_str = active_target.to_string_lossy().to_string();
        let drifts = storage
            .query_audit_events(&AuditQueryFilter {
                domain: Some("OUT_OF_AGENT".to_string()),
                category: Some("drift_conflict".to_string()),
                target_contains: Some(target_str.clone()),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(drifts.len(), 1);
        assert_eq!(drifts[0].action, "out_of_agent_drift_conflict");
        assert_eq!(drifts[0].outcome, "warn");
        assert_eq!(
            drifts[0].before_after_delta["conflicting_capsules"],
            serde_json::json!(["cp-active-1"])
        );

        let sync_ev = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("fs_watch_sync".to_string()),
                target_contains: Some(target_str),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(sync_ev.len(), 1);
        assert_eq!(sync_ev[0].before_after_delta["drift_conflict"], true);

        // workspace_root 命中
        let ws_conflicts = detect_out_of_agent_conflicts(&storage, &ws_file.to_string_lossy());
        assert_eq!(ws_conflicts.conflicting_capsules, vec!["cp-active-1".to_string()]);
    }
}
