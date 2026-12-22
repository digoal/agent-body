use crate::coordination::LockInfo;
use crate::storage::CoordinationStore;

/// 归一化 subagent 标识（空串与 `main`/`primary`/`root` 视为顶层主代理 `None`）。
pub fn normalize_subagent_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "main" | "primary" | "root"
    ) {
        return None;
    }
    Some(trimmed.to_string())
}

/// 从锁 `metadata` 中提取当前绑定的子代理所有者。
pub fn extract_lock_subagent_owner(meta: Option<&serde_json::Value>) -> Option<String> {
    let obj = meta?;
    let raw = obj
        .get("subagent_id")
        .or_else(|| obj.get("agent_id"))
        .and_then(|v| v.as_str());
    normalize_subagent_id(raw)
}

/// 从环境变量读取当前子代理标识（供 CLI acquire 等路径记录首写归属）。
pub fn env_subagent_id() -> Option<String> {
    for key in ["CLAUDE_CODE_AGENT_ID", "AGENT_BODY_SUBAGENT_ID"] {
        if let Ok(val) = std::env::var(key) {
            if let Some(norm) = normalize_subagent_id(Some(&val)) {
                return Some(norm);
            }
        }
    }
    None
}

/// 在保留原有 metadata 字段的前提下写入 `subagent_id`（若尚未存在）。
pub fn merge_subagent_metadata(
    base: Option<serde_json::Value>,
    explicit: Option<&str>,
) -> Option<serde_json::Value> {
    let subagent = normalize_subagent_id(explicit).or_else(env_subagent_id);
    let Some(sub_id) = subagent else {
        return base;
    };
    let mut map = match base {
        Some(serde_json::Value::Object(m)) => m,
        Some(other) => {
            let mut m = serde_json::Map::new();
            m.insert("raw_metadata".to_string(), other);
            m
        }
        None => serde_json::Map::new(),
    };
    if !map.contains_key("subagent_id") {
        map.insert("subagent_id".to_string(), serde_json::json!(sub_id));
    }
    Some(serde_json::Value::Object(map))
}

/// 同会话内跨 subagent 写入同一锁定资源的竞争校验结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentLockCheck {
    Allow,
    ClaimedFirstSubagent,
    Contention {
        holder_subagent: String,
        caller_subagent: String,
        resource_type: String,
        resource_id: String,
        expires_at: String,
    },
}

struct SubagentClaimFileLock {
    path: std::path::PathBuf,
}

impl SubagentClaimFileLock {
    fn lock_dir() -> std::path::PathBuf {
        if let Ok(home) = std::env::var("AGENT_BODY_HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return std::path::PathBuf::from(trimmed).join(".locks");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return std::path::PathBuf::from(trimmed).join(".agent-body").join(".locks");
            }
        }
        std::env::temp_dir().join("agent-body-locks")
    }

    fn acquire(lock_id: &str) -> Option<Self> {
        use sha2::{Digest, Sha256};
        let dir = Self::lock_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            eprintln!("[Coordination][WARN] 创建 subagent 认领锁目录失败 ({}): {}", dir.display(), err);
            return None;
        }
        let digest = Sha256::digest(lock_id.as_bytes());
        let hex_digest: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let name = format!("subagent-claim-{hex_digest}.lock");
        let path = dir.join(name);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Some(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = std::fs::metadata(&path) {
                        if let Ok(modified) = meta.modified() {
                            if modified.elapsed().map(|d| d.as_secs() > 30).unwrap_or(false) {
                                if let Err(err) = std::fs::remove_file(&path) {
                                    if err.kind() != std::io::ErrorKind::NotFound {
                                        eprintln!(
                                            "[Coordination][WARN] 清理陈旧 subagent 认领锁失败 ({}): {}",
                                            path.display(),
                                            err
                                        );
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    if std::time::Instant::now() >= deadline {
                        eprintln!("[Coordination][WARN] subagent 认领跨进程锁超时: {}", path.display());
                        return None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(err) => {
                    eprintln!("[Coordination][WARN] 打开 subagent 认领锁失败 ({}): {}", path.display(), err);
                    return None;
                }
            }
        }
    }
}

impl Drop for SubagentClaimFileLock {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_file(&self.path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "[Coordination][WARN] 释放 subagent 认领锁失败 ({}): {}",
                    self.path.display(),
                    err
                );
            }
        }
    }
}

/// 在 `same_lock_holder == true` 的前提下校验或首次认领同会话 subagent 归属。
pub fn check_or_claim_same_session_subagent(
    store: &dyn CoordinationStore,
    lock: &LockInfo,
    caller_subagent: Option<&str>,
) -> SubagentLockCheck {
    static SUBAGENT_CLAIM_MUTEX: std::sync::OnceLock<std::sync::Mutex<()>> =
        std::sync::OnceLock::new();
    let Some(caller) = normalize_subagent_id(caller_subagent) else {
        return SubagentLockCheck::Allow;
    };

    let _guard = SUBAGENT_CLAIM_MUTEX
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _file_lock = SubagentClaimFileLock::acquire(&lock.lock_id);

    // 持锁重读底层存储中的最新 metadata，消除并发 subagent 首次认领 TOCTOU 竞态
    let latest_meta = store
        .list_coordination_locks(Some(&lock.resource_type))
        .ok()
        .and_then(|locks| locks.into_iter().find(|l| l.lock_id == lock.lock_id))
        .and_then(|l| l.metadata)
        .or_else(|| lock.metadata.clone());

    if let Some(holder) = extract_lock_subagent_owner(latest_meta.as_ref()) {
        if holder == caller {
            return SubagentLockCheck::Allow;
        }
        return SubagentLockCheck::Contention {
            holder_subagent: holder,
            caller_subagent: caller,
            resource_type: lock.resource_type.clone(),
            resource_id: lock.resource_id.clone(),
            expires_at: lock.expires_at.clone(),
        };
    }

    let mut map = match latest_meta.as_ref() {
        Some(serde_json::Value::Object(m)) => m.clone(),
        _ => serde_json::Map::new(),
    };
    map.insert("subagent_id".to_string(), serde_json::json!(caller));
    let updated = serde_json::Value::Object(map);
    if let Err(e) = store.update_coordination_lock_metadata(&lock.lock_id, &updated) {
        eprintln!(
            "[Coordination][WARN] 绑定同会话 subagent_id 到锁 '{}' 失败: {}",
            lock.lock_id, e
        );
        return SubagentLockCheck::Contention {
            holder_subagent: "metadata_persist_failed".to_string(),
            caller_subagent: caller,
            resource_type: lock.resource_type.clone(),
            resource_id: lock.resource_id.clone(),
            expires_at: lock.expires_at.clone(),
        };
    }
    SubagentLockCheck::ClaimedFirstSubagent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::{CoordinationEngine, LockRequest, LockResult, LockScope, ResourceType};
    use crate::storage::Storage;

    #[test]
    fn test_aud035_subagent_claim_file_lock_acquire_and_drop() {
        let lock_id = format!("test-claim-lock-{}", std::process::id());
        let g = SubagentClaimFileLock::acquire(&lock_id).expect("acquire file lock");
        let path = g.path.clone();
        assert!(path.exists());
        drop(g);
        assert!(!path.exists());
    }

    #[test]
    fn test_subagent_first_claim_same_allow_other_contention_and_main_bypass() {
        let storage = Storage::open_in_memory().expect("open");
        let coord = CoordinationEngine::new(storage.provider().clone());
        let granted = coord
            .try_acquire(&LockRequest {
                resource_type: ResourceType::File,
                resource_id: "/tmp/subagent-shared.rs".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "claude-main".to_string(),
                holder_pid: None,
                ttl_seconds: 120,
                metadata: Some(serde_json::json!({ "session_id": "sess-sub-1" })),
            })
            .expect("acquire");
        assert!(matches!(granted, LockResult::Granted { .. }));

        let lock = coord
            .check_resource(&ResourceType::File, "/tmp/subagent-shared.rs")
            .expect("check")
            .expect("exists");
        // First subagent `a1` claims ownership of the session lock
        assert_eq!(
            coord.check_same_session_subagent_contention(&lock, Some("a1")),
            SubagentLockCheck::ClaimedFirstSubagent
        );

        let updated = coord
            .check_resource(&ResourceType::File, "/tmp/subagent-shared.rs")
            .expect("re-check")
            .expect("exists");
        // Same subagent `a1` continues freely
        assert_eq!(
            coord.check_same_session_subagent_contention(&updated, Some("a1")),
            SubagentLockCheck::Allow
        );

        // Main agent (`None` or `"main"`) is never blocked by child claim
        assert_eq!(
            coord.check_same_session_subagent_contention(&updated, None),
            SubagentLockCheck::Allow
        );
        assert_eq!(
            coord.check_same_session_subagent_contention(&updated, Some("main")),
            SubagentLockCheck::Allow
        );

        // Second sibling subagent `a2` triggers contention naming both `a1` and `a2`
        match coord.check_same_session_subagent_contention(&updated, Some("a2")) {
            SubagentLockCheck::Contention {
                holder_subagent,
                caller_subagent,
                ..
            } => {
                assert_eq!(holder_subagent, "a1");
                assert_eq!(caller_subagent, "a2");
            }
            other => panic!("expected Contention, got {:?}", other),
        }
    }
}
