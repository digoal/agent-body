use crate::storage::Storage;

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

pub(crate) fn record_drift_conflict_audit(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watcher::handler::ChangeHandler;
    use crate::watcher::{FileChangeEvent, FileChangeKind};
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;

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
