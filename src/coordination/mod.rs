pub mod lock_registry;
pub mod deadlock;
pub mod delegation;
pub mod subagent;
pub mod task_claim;
pub mod vqueue;
mod events;
mod lease;
mod release;
mod wait_queue;

use std::sync::Arc;
use anyhow::Result;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use lock_registry::{LockRegistry, LockScope, ResourceType};
pub use deadlock::{DeadlockCycle, DeadlockDetector, DeadlockReport};
pub use lease::{format_local_rfc3339, ExpiredLockNotice, ExpiringLockNotice, LockRenewOutcome};
use crate::storage::{CoordinationLock, StorageProvider};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockRequest {
    pub resource_type: ResourceType,
    pub resource_id: String,
    #[serde(default = "default_scope")]
    pub scope: LockScope,
    pub holder_agent: String,
    pub holder_pid: Option<u32>,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: u64,
    pub metadata: Option<serde_json::Value>,
}

fn default_scope() -> LockScope {
    LockScope::Exclusive
}

fn default_ttl() -> u64 {
    300
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum LockResult {
    Granted {
        lock_id: String,
        resource_type: String,
        resource_id: String,
        expires_at: String,
        fencing_token: u64,
    },
    Denied {
        holder_agent: String,
        holder_since: String,
        expires_at: String,
        suggestion: String,
    },
    Deadlock {
        cycle_agents: Vec<String>,
        cycle_resources: Vec<String>,
        suggestion: String,
    },
    Timeout {
        wait_id: String,
        suggestion: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockInfo {
    pub lock_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub scope: String,
    pub holder_agent: String,
    pub holder_pid: Option<u32>,
    pub acquired_at: String,
    pub expires_at: String,
    pub fencing_token: u64,
    pub metadata: Option<serde_json::Value>,
}

impl From<CoordinationLock> for LockInfo {
    fn from(c: CoordinationLock) -> Self {
        let fencing_token = c
            .metadata
            .as_ref()
            .and_then(|m| m.get("fencing_token"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        Self {
            lock_id: c.lock_id,
            resource_type: c.resource_type,
            resource_id: c.resource_id,
            scope: c.scope,
            holder_agent: c.holder_agent,
            holder_pid: c.holder_pid,
            acquired_at: format_local_rfc3339(&c.acquired_at),
            expires_at: format_local_rfc3339(&c.expires_at),
            fencing_token,
            metadata: c.metadata,
        }
    }
}

pub(super) fn is_lock_expired_at(expires_at: &str, now: chrono::DateTime<Utc>) -> bool {
    chrono::DateTime::parse_from_rfc3339(expires_at)
        .map(|dt| dt.with_timezone(&Utc) <= now)
        .unwrap_or(false)
}

fn merge_fencing_token_metadata(
    base_metadata: Option<serde_json::Value>,
    token: u64,
) -> serde_json::Value {
    match base_metadata {
        Some(serde_json::Value::Object(mut map)) => {
            map.insert("fencing_token".to_string(), serde_json::json!(token));
            serde_json::Value::Object(map)
        }
        Some(other) => serde_json::json!({
            "raw_metadata": other,
            "fencing_token": token,
        }),
        None => serde_json::json!({ "fencing_token": token }),
    }
}

fn inject_ttl_metadata(base_metadata: Option<serde_json::Value>, ttl_seconds: u64) -> Option<serde_json::Value> {
    let mut map = match base_metadata {
        Some(serde_json::Value::Object(m)) => m,
        Some(other) => {
            let mut m = serde_json::Map::new();
            m.insert("raw_metadata".to_string(), other);
            m
        }
        None => serde_json::Map::new(),
    };
    map.insert("ttl_seconds".to_string(), serde_json::json!(ttl_seconds));
    Some(serde_json::Value::Object(map))
}

fn inject_holder_host_metadata(
    base_metadata: Option<serde_json::Value>,
    holder_pid: Option<u32>,
) -> Option<serde_json::Value> {
    if holder_pid.is_none() {
        return base_metadata;
    }
    let mut map = match base_metadata {
        Some(serde_json::Value::Object(m)) => m,
        Some(other) => {
            let mut m = serde_json::Map::new();
            m.insert("raw_metadata".to_string(), other);
            m
        }
        None => serde_json::Map::new(),
    };
    let has_host = map
        .get("holder_host")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if !has_host {
        map.insert(
            "holder_host".to_string(),
            serde_json::json!(crate::platform::local_hostname()),
        );
    }
    if let Some(pid) = holder_pid {
        map.entry("holder_pid".to_string())
            .or_insert_with(|| serde_json::json!(pid));
    }
    Some(serde_json::Value::Object(map))
}

pub(super) fn extract_holder_host(meta: Option<&serde_json::Value>) -> Option<&str> {
    meta.and_then(|m| m.get("holder_host"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn is_zombie_local_lock(lock: &CoordinationLock) -> bool {
    let Some(pid) = lock.holder_pid else {
        return false;
    };
    if let Some(host) = extract_holder_host(lock.metadata.as_ref()) {
        if host != crate::platform::local_hostname() {
            return false;
        }
    }
    crate::platform::is_pid_alive(pid) == Some(false)
}

pub struct CoordinationEngine {
    storage: Arc<dyn StorageProvider>,
    event_bus: Option<crate::hooks::EventBusHandle>,
}

impl CoordinationEngine {
    pub fn new(storage: Arc<dyn StorageProvider>) -> Self {
        Self { storage, event_bus: None }
    }

    pub fn with_event_bus(storage: Arc<dyn StorageProvider>, event_bus: crate::hooks::EventBusHandle) -> Self {
        Self { storage, event_bus: Some(event_bus) }
    }

    fn allocate_fencing_token(
        &self,
        base_metadata: Option<serde_json::Value>,
    ) -> Result<(u64, serde_json::Value)> {
        let token = self.storage.next_fencing_token()?;
        let merged = merge_fencing_token_metadata(base_metadata, token);
        Ok((token, merged))
    }

    /// 从锁 metadata 中提取单调 fencing_token
    pub fn extract_fencing_token(lock: &CoordinationLock) -> Option<u64> {
        lock.metadata
            .as_ref()
            .and_then(|m| m.get("fencing_token"))
            .and_then(|v| v.as_u64())
    }

    /// 校验指定 lock_id 的活动锁是否持有匹配的 fencing_token
    pub fn verify_lock_id_fencing_token_store(
        storage: &dyn crate::storage::CoordinationStore,
        lock_id: &str,
        expected_token: u64,
    ) -> Result<()> {
        let now = Utc::now();
        let active = storage
            .list_coordination_locks(None)?
            .into_iter()
            .find(|l| l.lock_id == lock_id && !is_lock_expired_at(&l.expires_at, now));
        let Some(lock) = active else {
            anyhow::bail!(
                "stale or expired lock '{}': fencing_token {} is no longer active",
                lock_id,
                expected_token
            );
        };
        match Self::extract_fencing_token(&lock) {
            Some(actual) if actual == expected_token => Ok(()),
            Some(actual) => anyhow::bail!(
                "fencing_token mismatch for lock '{}': expected {}, active {}",
                lock_id,
                expected_token,
                actual
            ),
            None => anyhow::bail!(
                "fencing_token mismatch for lock '{}': active lock has no fencing_token",
                lock_id
            ),
        }
    }

    pub fn verify_fencing_token(&self, lock_id: &str, expected_token: u64) -> Result<()> {
        Self::verify_lock_id_fencing_token_store(self.storage.as_ref(), lock_id, expected_token)
    }

    /// 下游写入/变更保护：若调用方携带 fencing_token 则强校验仍匹配活动锁且未过期/未易主；
    /// 若未携带 fencing_token，当目标资源或其父路径被其他持有者排他锁定时拒绝写入。
    pub fn guard_resource_write_store_for_session(
        storage: &dyn crate::storage::CoordinationStore,
        resource_type: &str,
        resource_id: &str,
        holder_agent: Option<&str>,
        session_id: Option<&str>,
        fencing_token: Option<u64>,
    ) -> Result<()> {
        LockRegistry::guard_resource_write_store_for_session(
            storage,
            resource_type,
            resource_id,
            holder_agent,
            session_id,
            fencing_token,
        )
    }

    pub fn guard_resource_write_store(
        storage: &dyn crate::storage::CoordinationStore,
        resource_type: &str,
        resource_id: &str,
        holder_agent: Option<&str>,
        fencing_token: Option<u64>,
    ) -> Result<()> {
        let ambient = crate::body::agent_identity::current();
        let ambient_session = ambient
            .as_ref()
            .map(|i| i.session_id.as_str())
            .filter(|s| !s.is_empty());
        Self::guard_resource_write_store_for_session(
            storage,
            resource_type,
            resource_id,
            holder_agent,
            ambient_session,
            fencing_token,
        )
    }

    pub fn guard_resource_write(
        &self,
        resource_type: &str,
        resource_id: &str,
        holder_agent: Option<&str>,
        fencing_token: Option<u64>,
    ) -> Result<()> {
        Self::guard_resource_write_store(
            self.storage.as_ref(),
            resource_type,
            resource_id,
            holder_agent,
            fencing_token,
        )
    }

    /// 尝试获取资源协作互斥/共享锁（非阻塞）
    pub fn try_acquire(&self, req: &LockRequest) -> Result<LockResult> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::LockCoordination);
        let norm_id = LockRegistry::normalize_resource_id(&req.resource_type, &req.resource_id);
        let rt_str = req.resource_type.as_str();

        // 1. 查询当前资源上是否已被加锁（遍历活跃锁优先匹配同持有者，避免多共享锁时 LIMIT 1 错过重入）
        let caller_session = Self::extract_session_id(req.metadata.as_ref());
        if let Some(existing) = self.find_matching_lock_for_acquire(rt_str, &norm_id, &req.holder_agent, caller_session)? {
            // 如果已经被同一 Agent 且同一会话持有，允许重入并续期
            if Self::same_lock_holder(
                &existing.holder_agent,
                existing.metadata.as_ref(),
                &req.holder_agent,
                caller_session,
            ) {
                let ttl = req.ttl_seconds.clamp(5, 3600);
                let new_expires = (Utc::now() + Duration::seconds(ttl as i64)).to_rfc3339();
                let merged_meta = Self::merge_lock_metadata(existing.metadata.clone(), req.metadata.clone());
                let meta_with_host = inject_holder_host_metadata(merged_meta, req.holder_pid);
                let meta_with_ttl = inject_ttl_metadata(meta_with_host, ttl);
                let (fencing_token, meta_val) = self.allocate_fencing_token(meta_with_ttl)?;
                let updated_lock = CoordinationLock {
                    lock_id: existing.lock_id.clone(),
                    resource_type: rt_str.to_string(),
                    resource_id: norm_id.clone(),
                    scope: req.scope.as_str().to_string(),
                    holder_agent: req.holder_agent.clone(),
                    holder_pid: req.holder_pid,
                    acquired_at: existing.acquired_at.clone(),
                    expires_at: new_expires.clone(),
                    metadata: Some(meta_val),
                };
                let renewed = self.storage.insert_coordination_lock(&updated_lock)?;
                if renewed {
                    events::append_best_effort(
                        self.storage.as_ref(),
                        "coordination.lock.renewed",
                        Some(&updated_lock.lock_id),
                        serde_json::json!({
                            "resource_type": updated_lock.resource_type,
                            "resource_id": updated_lock.resource_id,
                            "holder_agent": updated_lock.holder_agent,
                            "holder_session": Self::extract_session_id(updated_lock.metadata.as_ref()),
                            "expires_at": updated_lock.expires_at,
                            "fencing_token": fencing_token,
                        }),
                    );
                    return Ok(LockResult::Granted {
                        lock_id: existing.lock_id,
                        resource_type: rt_str.to_string(),
                        resource_id: norm_id,
                        expires_at: new_expires,
                        fencing_token,
                    });
                }
                return Ok(LockResult::Denied {
                    holder_agent: existing.holder_agent,
                    holder_since: existing.acquired_at,
                    expires_at: existing.expires_at,
                    suggestion: "锁升级或续期未通过原子写入，可能与其他共享持有者冲突".to_string(),
                });
            }

            // 僵尸锁安全回收：仅当持锁 PID 为本机（host 缺省或等于本机名）且确认已死亡时回收
            if is_zombie_local_lock(&existing) {
                let host = extract_holder_host(existing.metadata.as_ref()).unwrap_or("unspecified");
                if self.storage.delete_coordination_lock(&existing.lock_id)? {
                    events::append_best_effort(
                        self.storage.as_ref(),
                        "coordination.lock.zombie_reclaimed",
                        Some(&existing.lock_id),
                        serde_json::json!({
                            "resource_type": existing.resource_type,
                            "resource_id": existing.resource_id,
                            "holder_agent": existing.holder_agent,
                            "holder_pid": existing.holder_pid,
                            "holder_host": host,
                            "reclaimed_by": req.holder_agent,
                        }),
                    );
                }
            } else if req.scope == LockScope::Exclusive || existing.scope == "exclusive" {
                let holder_desc = match Self::extract_session_id(existing.metadata.as_ref()) {
                    Some(sid) => format!("{} (session: {})", existing.holder_agent, sid),
                    None => existing.holder_agent.clone(),
                };
                return Ok(LockResult::Denied {
                    holder_agent: existing.holder_agent.clone(),
                    holder_since: existing.acquired_at,
                    expires_at: existing.expires_at.clone(),
                    suggestion: format!(
                        "资源 '{}:{}' 当前被 Agent '{}' 持有至 {}。建议等待或申请其他资源。",
                        rt_str,
                        norm_id,
                        holder_desc,
                        format_local_rfc3339(&existing.expires_at)
                    ),
                });
            }
        }

        // 2. 构造并插入新锁
        let lock_id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let ttl = req.ttl_seconds.clamp(5, 3600); // 最小 5 秒，最大 1 小时
        let expires_at = (now + Duration::seconds(ttl as i64)).to_rfc3339();
        let meta_with_subagent = subagent::merge_subagent_metadata(req.metadata.clone(), None);
        let meta_with_host = inject_holder_host_metadata(meta_with_subagent, req.holder_pid);
        let meta_with_ttl = inject_ttl_metadata(meta_with_host, ttl);
        let (fencing_token, meta_val) = self.allocate_fencing_token(meta_with_ttl)?;

        let lock = CoordinationLock {
            lock_id: lock_id.clone(),
            resource_type: rt_str.to_string(),
            resource_id: norm_id.clone(),
            scope: req.scope.as_str().to_string(),
            holder_agent: req.holder_agent.clone(),
            holder_pid: req.holder_pid,
            acquired_at: now.to_rfc3339(),
            expires_at: expires_at.clone(),
            metadata: Some(meta_val),
        };

        let granted = self.storage.insert_coordination_lock(&lock)?;
        if granted {
            events::append_best_effort(
                self.storage.as_ref(),
                "coordination.lock.acquired",
                Some(&lock.lock_id),
                serde_json::json!({
                    "resource_type": lock.resource_type,
                    "resource_id": lock.resource_id,
                    "scope": lock.scope,
                    "holder_agent": lock.holder_agent,
                    "holder_session": Self::extract_session_id(lock.metadata.as_ref()),
                    "expires_at": lock.expires_at,
                    "fencing_token": fencing_token,
                }),
            );
            if let Some(ref bus) = self.event_bus {
                if let Err(e) = bus.emit(crate::hooks::BodyEvent::LockAcquired {
                    resource_type: rt_str.to_string(),
                    resource_id: norm_id.clone(),
                    holder_agent: req.holder_agent.clone(),
                    ttl_seconds: ttl,
                    timestamp: now.to_rfc3339(),
                }) {
                    eprintln!("[Coordination][WARN] 广播 LockAcquired 事件失败: {}", e);
                }
            }
            Ok(LockResult::Granted {
                lock_id,
                resource_type: rt_str.to_string(),
                resource_id: norm_id,
                expires_at,
                fencing_token,
            })
        } else {
            // 并发竞争下被其他 Agent 先手拿走
            if let Some(existing) = self.storage.get_coordination_lock(rt_str, &norm_id)? {
                Ok(LockResult::Denied {
                    holder_agent: existing.holder_agent.clone(),
                    holder_since: existing.acquired_at,
                    expires_at: existing.expires_at.clone(),
                    suggestion: format!("并发竞争中资源被 Agent '{}' 优先获取。", existing.holder_agent),
                })
            } else if let Some(conflict) = self.storage.list_coordination_locks(None)?.into_iter().find(|lock| {
                !Self::same_lock_holder(
                    &lock.holder_agent,
                    lock.metadata.as_ref(),
                    &req.holder_agent,
                    caller_session,
                )
                    && (req.scope == LockScope::Exclusive || lock.scope == "exclusive")
                    && crate::storage::capabilities::lock_paths_conflict(
                        &lock.resource_type,
                        &lock.resource_id,
                        rt_str,
                        &norm_id,
                    )
            }) {
                Ok(LockResult::Denied {
                    holder_agent: conflict.holder_agent.clone(),
                    holder_since: conflict.acquired_at.clone(),
                    expires_at: conflict.expires_at.clone(),
                    suggestion: format!(
                        "资源 '{}:{}' 与 Agent '{}' 持有的 '{}:{}' 存在父子路径冲突。",
                        rt_str, norm_id, conflict.holder_agent, conflict.resource_type, conflict.resource_id
                    ),
                })
            } else {
                Ok(LockResult::Error {
                    message: "协作锁写入失败".to_string(),
                })
            }
        }
    }

    /// 从锁 metadata 提取 `session_id`
    pub fn extract_session_id(meta: Option<&serde_json::Value>) -> Option<&str> {
        crate::storage::capabilities::extract_lock_session_id(meta)
    }

    /// 校验同会话内同持锁方下不同 subagent 的写入归属与潜在竞争（#29）
    pub fn check_same_session_subagent_contention(
        &self,
        lock: &LockInfo,
        caller_subagent: Option<&str>,
    ) -> subagent::SubagentLockCheck {
        subagent::check_or_claim_same_session_subagent(self.storage.as_ref(), lock, caller_subagent)
    }

    /// 查询特定资源的活跃锁
    pub fn check_resource(&self, resource_type: &ResourceType, resource_id: &str) -> Result<Option<LockInfo>> {
        let norm_id = LockRegistry::normalize_resource_id(resource_type, resource_id);
        let opt = self.storage.get_coordination_lock(resource_type.as_str(), &norm_id)?;
        Ok(opt.map(LockInfo::from))
    }

    /// 查询文件/目录路径命中的活跃锁（覆盖 file、directory 与父子路径冲突）
    pub fn check_path_lock(&self, path: &str) -> Result<Option<LockInfo>> {
        let norm_file = LockRegistry::normalize_resource_id(&ResourceType::File, path);
        let norm_dir = LockRegistry::normalize_resource_id(&ResourceType::Directory, path);
        let locks = self.storage.list_coordination_locks(None)?;
        let hit = locks.into_iter().find(|lock| {
            matches!(lock.resource_type.as_str(), "file" | "directory")
                && (lock.resource_id == norm_file
                    || lock.resource_id == norm_dir
                    || crate::storage::capabilities::lock_paths_conflict(
                        &lock.resource_type,
                        &lock.resource_id,
                        "file",
                        &norm_file,
                    )
                    || crate::storage::capabilities::lock_paths_conflict(
                        &lock.resource_type,
                        &lock.resource_id,
                        "directory",
                        &norm_dir,
                    ))
        });
        Ok(hit.map(LockInfo::from))
    }

    /// 列出所有活跃有效锁
    pub fn list_active_locks(&self, resource_type: Option<&ResourceType>) -> Result<Vec<LockInfo>> {
        let rt_str = resource_type.map(|r| r.as_str());
        let list = self.storage.list_coordination_locks(rt_str)?;
        Ok(list.into_iter().map(LockInfo::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;

    #[test]
    fn test_aud035_guard_resource_write_isolates_same_holder_different_session() {
        let storage = Storage::open_in_memory().expect("storage");
        let engine = CoordinationEngine::new(storage.provider().clone());
        let req = LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/aud035_session_guard.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "same-agent".to_string(),
            holder_pid: Some(123),
            ttl_seconds: 60,
            metadata: Some(serde_json::json!({ "session_id": "sess-a" })),
        };
        let lock_res = engine.try_acquire(&req).expect("acquire");
        let tok = match lock_res {
            LockResult::Granted { fencing_token, .. } => fencing_token,
            other => panic!("expected Granted, got {other:?}"),
        };
        // Same holder + same session allowed
        assert!(CoordinationEngine::guard_resource_write_store_for_session(
            storage.provider().as_ref(),
            "file",
            "/tmp/aud035_session_guard.rs",
            Some("same-agent"),
            Some("sess-a"),
            None,
        )
        .is_ok());
        // Same holder + different session denied (with or without fencing token)
        assert!(CoordinationEngine::guard_resource_write_store_for_session(
            storage.provider().as_ref(),
            "file",
            "/tmp/aud035_session_guard.rs",
            Some("same-agent"),
            Some("sess-b"),
            None,
        )
        .is_err());
        assert!(CoordinationEngine::guard_resource_write_store_for_session(
            storage.provider().as_ref(),
            "file",
            "/tmp/aud035_session_guard.rs",
            Some("same-agent"),
            Some("sess-b"),
            Some(tok),
        )
        .is_err());
        // Same holder + missing session denied when lock declares session_id
        assert!(CoordinationEngine::guard_resource_write_store(
            storage.provider().as_ref(),
            "file",
            "/tmp/aud035_session_guard.rs",
            Some("same-agent"),
            None,
        )
        .is_err());
    }

    #[test]
    fn test_coordination_engine_acquire_and_release() {
        let storage = Storage::open_in_memory().expect("storage");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let req = LockRequest {
            resource_type: ResourceType::Port,
            resource_id: "8080".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-1".to_string(),
            holder_pid: Some(1234),
            ttl_seconds: 60,
            metadata: Some(serde_json::json!({"purpose": "web-server"})),
        };

        // 1. 成功加锁
        let res = engine.try_acquire(&req).expect("acquire");
        let lock_id = match res {
            LockResult::Granted { lock_id, resource_id, .. } => {
                assert_eq!(resource_id, "8080");
                lock_id
            }
            _ => panic!("必须成功获取锁"),
        };

        // 2. 检查活跃锁
        let info = engine.check_resource(&ResourceType::Port, "8080").expect("check").expect("exists");
        assert_eq!(info.holder_agent, "agent-1");
        assert_eq!(info.holder_pid, Some(1234));

        // 3. 非持有者释放被拒绝
        let rel_other = engine.release(&lock_id, "agent-intruder").expect("release other");
        assert!(!rel_other, "非持有者不能释放他人锁");

        // 4. 持有者释放成功
        let rel_ok = engine.release(&lock_id, "agent-1").expect("release ok");
        assert!(rel_ok, "持有者可正常释放锁");

        // 5. 再次检查，锁已解除
        let info2 = engine.check_resource(&ResourceType::Port, "8080").expect("check");
        assert!(info2.is_none());
    }

    #[test]
    fn test_coordination_engine_exclusive_conflict() {
        let storage = Storage::open_in_memory().expect("storage");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let req1 = LockRequest {
            resource_type: ResourceType::Directory,
            resource_id: "/etc/nginx".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-alpha".to_string(),
            holder_pid: None,
            ttl_seconds: 120,
            metadata: None,
        };
        let res1 = engine.try_acquire(&req1).expect("acquire 1");
        assert!(matches!(res1, LockResult::Granted { .. }));

        // 另一 Agent 竞争同一目录排他锁
        let req2 = LockRequest {
            resource_type: ResourceType::Directory,
            resource_id: "/etc/nginx/".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-beta".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: None,
        };
        let res2 = engine.try_acquire(&req2).expect("acquire 2");
        match res2 {
            LockResult::Denied { holder_agent, suggestion, .. } => {
                assert_eq!(holder_agent, "agent-alpha");
                assert!(suggestion.contains("agent-alpha"));
            }
            _ => panic!("排他锁冲突必须返回 Denied"),
        }
    }

    #[test]
    fn test_coordination_engine_reentrant_renewal() {
        let storage = Storage::open_in_memory().expect("storage");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let req = LockRequest {
            resource_type: ResourceType::Service,
            resource_id: "redis".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-self".to_string(),
            holder_pid: None,
            ttl_seconds: 30,
            metadata: None,
        };
        let res = engine.try_acquire(&req).expect("acquire");
        let lock_id = match res {
            LockResult::Granted { lock_id, .. } => lock_id,
            _ => panic!("granted"),
        };

        // 同一 Agent 续租
        let renewed = engine.renew(&lock_id, "agent-self", 120).expect("renew");
        assert!(renewed);
    }

    #[test]
    fn test_release_flexible_by_id_or_resource_and_holder_guard() {
        let storage = Storage::open_in_memory().expect("storage");
        let engine = CoordinationEngine::new(storage.provider().clone());
        let res = engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::Port,
                resource_id: "19876".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "owner-agent".to_string(),
                holder_pid: None,
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("acquire");
        let lock_id = match res {
            LockResult::Granted { lock_id, .. } => lock_id,
            _ => panic!("expected granted"),
        };

        // 1. 错误持有者非强制释放应被拒绝
        let (id1, rel1) = engine
            .release_flexible(None, Some("port"), Some("19876"), Some("other-agent"), false)
            .expect("rel1");
        assert_eq!(id1.as_deref(), Some(lock_id.as_str()));
        assert!(!rel1);

        // 2. 正确持有者按 (resource_type, resource_id) 释放成功
        let (id2, rel2) = engine
            .release_flexible(None, Some("port"), Some("19876"), Some("owner-agent"), false)
            .expect("rel2");
        assert_eq!(id2.as_deref(), Some(lock_id.as_str()));
        assert!(rel2);

        // 3. 按 lock_id + force=true 强制释放
        let res2 = engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::File,
                resource_id: "/tmp/flex_lock_test.txt".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "owner-b".to_string(),
                holder_pid: None,
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("acquire 2");
        let lock_id2 = match res2 {
            LockResult::Granted { lock_id, .. } => lock_id,
            _ => panic!("expected granted 2"),
        };
        let (id3, rel3) = engine
            .release_flexible(Some(&lock_id2), None, None, Some("admin"), true)
            .expect("rel3");
        assert_eq!(id3.as_deref(), Some(lock_id2.as_str()));
        assert!(rel3);
    }

    #[test]
    fn test_fencing_token_persists_monotonic_across_reopen_sqlite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("fencing-persist.db");

        let t1 = {
            let s1 = crate::storage::Storage::open(&db_path).expect("open db 1");
            let e1 = CoordinationEngine::new(s1.provider().clone());
            let res = e1
                .try_acquire(&LockRequest {
                    resource_type: ResourceType::File,
                    resource_id: "/tmp/persist_lock.rs".to_string(),
                    scope: LockScope::Exclusive,
                    holder_agent: "proc-1".to_string(),
                    holder_pid: None,
                    ttl_seconds: 60,
                    metadata: None,
                })
                .expect("acquire 1");
            match res {
                LockResult::Granted { fencing_token, .. } => fencing_token,
                other => panic!("expected granted 1, got {:?}", other),
            }
        };

        let t2 = {
            let s2 = crate::storage::Storage::open(&db_path).expect("open db 2");
            let e2 = CoordinationEngine::new(s2.provider().clone());
            let res = e2
                .try_acquire(&LockRequest {
                    resource_type: ResourceType::File,
                    resource_id: "/tmp/persist_lock.rs".to_string(),
                    scope: LockScope::Exclusive,
                    holder_agent: "proc-1".to_string(),
                    holder_pid: None,
                    ttl_seconds: 60,
                    metadata: None,
                })
                .expect("acquire 2");
            match res {
                LockResult::Granted { fencing_token, .. } => fencing_token,
                other => panic!("expected granted 2, got {:?}", other),
            }
        };

        assert!(t1 >= 1);
        assert!(t2 > t1, "expected t2 ({}) > t1 ({}) across DB reopen", t2, t1);
    }

    #[test]
    fn test_fencing_token_concurrent_sqlite_threads_unique_monotonic() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("fencing-concurrent.db");
        let storage = crate::storage::Storage::open(&db_path).expect("open db");
        let provider = storage.provider().clone();

        let mut handles = Vec::new();
        for idx in 0..4 {
            let p = provider.clone();
            handles.push(std::thread::spawn(move || {
                let engine = CoordinationEngine::new(p);
                let mut tokens = Vec::new();
                for iter in 0..5 {
                    let res = engine
                        .try_acquire(&LockRequest {
                            resource_type: ResourceType::Custom,
                            resource_id: format!("res-{}-{}", idx, iter),
                            scope: LockScope::Exclusive,
                            holder_agent: format!("worker-{}", idx),
                            holder_pid: None,
                            ttl_seconds: 60,
                            metadata: None,
                        })
                        .expect("acquire");
                    if let LockResult::Granted { fencing_token, .. } = res {
                        tokens.push(fencing_token);
                    }
                }
                tokens
            }));
        }

        let mut all_tokens = Vec::new();
        for h in handles {
            all_tokens.extend(h.join().expect("join"));
        }
        assert_eq!(all_tokens.len(), 20);
        all_tokens.sort_unstable();
        all_tokens.dedup();
        assert_eq!(all_tokens.len(), 20);
        assert_eq!(all_tokens.last().copied().unwrap_or(0), 20);
    }

    #[test]
    fn test_duckdb_next_fencing_token_monotonic() {
        use crate::storage::CoordinationStore;
        let duck = crate::storage::DuckDbStorageProvider::open_in_memory().expect("duckdb");
        let t1 = duck.next_fencing_token().expect("t1");
        let t2 = duck.next_fencing_token().expect("t2");
        let t3 = duck.next_fencing_token().expect("t3");
        assert_eq!((t1, t2, t3), (1, 2, 3));
    }

    #[test]
    fn test_guard_resource_write_and_release_flexible_fencing_enforcement() {
        let storage = Arc::new(crate::storage::SqliteStorageProvider::open_in_memory().expect("open"));
        storage.init().expect("init");
        let engine = CoordinationEngine::new(storage.clone());

        let (dir_lock_id, dir_tok) = match engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::Directory,
                resource_id: "/tmp/guarded-ws".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "agent-alpha".to_string(),
                holder_pid: None,
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("acquire dir lock")
        {
            LockResult::Granted {
                lock_id,
                fencing_token,
                ..
            } => (lock_id, fencing_token),
            other => panic!("expected granted, got {:?}", other),
        };

        // 1. 合法 fencing_token 对子文件路径写入校验通过
        engine
            .guard_resource_write(
                "file",
                "/tmp/guarded-ws/main.rs",
                Some("agent-alpha"),
                Some(dir_tok),
            )
            .expect("valid token should pass");

        // 2. 错误/陈旧 fencing_token 或不同 holder 无 token 写入子文件均被拒绝
        assert!(engine
            .guard_resource_write(
                "file",
                "/tmp/guarded-ws/main.rs",
                Some("agent-alpha"),
                Some(dir_tok + 99),
            )
            .is_err());
        assert!(engine
            .guard_resource_write("file", "/tmp/guarded-ws/main.rs", Some("agent-beta"), None)
            .is_err());

        // 3. 释放时错误 fencing_token 拒绝，正确 fencing_token 成功
        assert!(engine
            .release_flexible_with_fencing(
                Some(&dir_lock_id),
                None,
                None,
                Some("agent-alpha"),
                false,
                Some(dir_tok + 1),
            )
            .is_err());
        let (_, released) = engine
            .release_flexible_with_fencing(
                Some(&dir_lock_id),
                None,
                None,
                Some("agent-alpha"),
                false,
                Some(dir_tok),
            )
            .expect("release with valid token");
        assert!(released);

        // 4. 锁释放后，原 fencing_token 即成为 stale token，必须继续拒绝写入
        assert!(engine
            .guard_resource_write(
                "file",
                "/tmp/guarded-ws/main.rs",
                Some("agent-alpha"),
                Some(dir_tok),
            )
            .is_err());
    }

    #[test]
    fn test_same_agent_different_sessions_cannot_hijack_or_release_lock() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let req_s1 = LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/shared-ws/locked.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "claude-core".to_string(),
            holder_pid: None,
            ttl_seconds: 120,
            metadata: Some(serde_json::json!({ "session_id": "sess-1" })),
        };
        let lock_id = match engine.try_acquire(&req_s1).expect("acquire s1") {
            LockResult::Granted { lock_id, .. } => lock_id,
            other => panic!("expected Granted, got {:?}", other),
        };

        // 同一 agent_id 但不同 session_id 抢锁必须 Denied
        let req_s2 = LockRequest {
            metadata: Some(serde_json::json!({ "session_id": "sess-2" })),
            ..req_s1.clone()
        };
        match engine.try_acquire(&req_s2).expect("acquire s2") {
            LockResult::Denied { holder_agent, .. } => assert_eq!(holder_agent, "claude-core"),
            other => panic!("expected Denied for cross-session acquire, got {:?}", other),
        }

        // 无 session_id 或不同 session_id 释放必须返回 false
        assert!(!engine
            .release_for_session(&lock_id, "claude-core", Some("sess-2"))
            .expect("release s2"));
        assert!(!engine
            .release_for_session(&lock_id, "claude-core", None)
            .expect("release none"));

        // 同 session_id 允许续期并释放
        assert!(matches!(
            engine.try_acquire(&req_s1).expect("reenter s1"),
            LockResult::Granted { .. }
        ));
        assert!(engine
            .release_for_session(&lock_id, "claude-core", Some("sess-1"))
            .expect("release s1"));
    }

    #[test]
    fn test_auto_maintain_session_locks_renews_and_warns_near_expiry() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let req = LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/shared-ws/expiring.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "claude-core".to_string(),
            holder_pid: None,
            ttl_seconds: 4,
            metadata: Some(serde_json::json!({ "session_id": "sess-auto" })),
        };
        let lock_id = match engine.try_acquire(&req).expect("acquire") {
            LockResult::Granted { lock_id, .. } => lock_id,
            other => panic!("expected Granted, got {:?}", other),
        };

        // ttl=4, clamp(2, 3, 60)=3 => wait just past 1.1s so remaining <= 3s triggers auto-renew
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let warnings = engine.auto_maintain_session_locks("claude-core", Some("sess-auto"));
        assert!(
            !warnings.is_empty(),
            "expected near-expiry auto-renew warning for ttl=4 after 1.2s"
        );

        let locks = engine.list_active_locks(None).expect("list");
        let kept = locks.iter().find(|l| l.lock_id == lock_id).expect("lock still active");
        assert!(kept.expires_at > kept.acquired_at);
    }

    #[test]
    fn test_issue_21_expired_lock_replay_and_expiring_notice() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let req_expired = LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/shared-ws/watch_ttl.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-alpha".to_string(),
            holder_pid: None,
            ttl_seconds: 5,
            metadata: Some(serde_json::json!({ "session_id": "sess-1" })),
        };
        let _ = engine.try_acquire(&req_expired).expect("acquire watch_ttl");

        let expiring_req = LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/tmp/shared-ws/near_exp.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-alpha".to_string(),
            holder_pid: None,
            ttl_seconds: 5,
            metadata: Some(serde_json::json!({ "session_id": "sess-1" })),
        };
        let near_id = match engine.try_acquire(&expiring_req).expect("acquire expiring") {
            LockResult::Granted { lock_id, .. } => lock_id,
            other => panic!("expected Granted, got {:?}", other),
        };

        // ttl is clamped to min 5s (expiring threshold = 2s):
        // after 3.2s remaining ~1s -> expiring notice must fire
        std::thread::sleep(std::time::Duration::from_millis(3200));
        let expiring = engine.check_expiring_session_locks("agent-alpha", Some("sess-1"));
        assert_eq!(expiring.len(), 2);
        assert!(expiring.iter().all(|e| e.remaining_seconds <= 2));

        // Release near_exp cleanly so only watch_ttl expires without release
        assert!(engine
            .release_for_session(&near_id, "agent-alpha", Some("sess-1"))
            .expect("release near_exp"));

        // after 2.1s more (5.3s total), watch_ttl (ttl=5s) has expired without release
        std::thread::sleep(std::time::Duration::from_millis(2100));

        // 同会话不提醒自己已过期锁；跨会话/跨 Agent 必须检索到近期过期未释放锁
        assert!(
            engine
                .find_recent_expired_path_lock("/tmp/shared-ws/watch_ttl.rs", "agent-alpha", Some("sess-1"), 900)
                .expect("query same session")
                .is_none(),
            "same session must not self-warn on expired lock"
        );
        let noticed = engine
            .find_recent_expired_path_lock("/tmp/shared-ws/watch_ttl.rs", "agent-beta", Some("sess-2"), 900)
            .expect("query other session")
            .expect("expired lock notice must be returned");
        assert_eq!(noticed.holder_agent, "agent-alpha");
    }

    #[test]
    fn test_canary_mcp_synthetic_and_expired_lock_list_release() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = CoordinationEngine::new(storage.provider().clone());

        // 1. mcp_synthetic lock must NOT permit cross-agent takeover without matching session
        let meta = serde_json::json!({ "mcp_synthetic": true });
        assert!(CoordinationEngine::same_lock_holder(
            "agt-mcp-1",
            Some(&meta),
            "agt-mcp-1",
            None,
        ));
        assert!(!CoordinationEngine::same_lock_holder(
            "agt-mcp-1",
            Some(&meta),
            "agt-hook-2",
            None,
        ));
        assert!(!CoordinationEngine::same_lock_holder(
            "agt-mcp-1",
            Some(&meta),
            "external-agent",
            None,
        ));

        // 2. Expired lock still in DB or already GC'd appears in list_recent_expired_locks
        //    and can be released via release_flexible_with_session across sessions.
        let past_exp = (Utc::now() - chrono::Duration::seconds(30)).to_rfc3339();
        events::append_best_effort(
            storage.provider().as_ref(),
            "coordination.lock.acquired",
            Some("lock-exp-1"),
            serde_json::json!({
                "resource_type": "directory",
                "resource_id": LockRegistry::normalize_resource_id(&ResourceType::Directory, "/tmp/canary-dir"),
                "holder_agent": "agt-mcp-1",
                "expires_at": past_exp,
            }),
        );

        let expired = engine
            .list_recent_expired_locks(900, Some(&ResourceType::Directory))
            .expect("list_recent_expired_locks");
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].lock_id, "lock-exp-1");

        let (resolved_id, released) = engine
            .release_flexible_with_session(
                None,
                Some("directory"),
                Some("/tmp/canary-dir"),
                Some("agt-mcp-2"),
                Some("sess-other"),
                false,
                None,
            )
            .expect("release expired lock");
        assert!(released);
        assert_eq!(resolved_id.as_deref(), Some("lock-exp-1"));

        // After release, it must no longer appear in list_recent_expired_locks
        assert!(engine
            .list_recent_expired_locks(900, Some(&ResourceType::Directory))
            .expect("list_recent_expired_locks after release")
            .is_empty());

        // 3. Re-acquiring the same resource supersedes prior expired notice
        events::append_best_effort(
            storage.provider().as_ref(),
            "coordination.lock.acquired",
            Some("lock-exp-2"),
            serde_json::json!({
                "resource_type": "directory",
                "resource_id": LockRegistry::normalize_resource_id(&ResourceType::Directory, "/tmp/canary-dir-2"),
                "holder_agent": "agt-mcp-1",
                "expires_at": past_exp,
            }),
        );
        assert_eq!(
            engine
                .list_recent_expired_locks(900, Some(&ResourceType::Directory))
                .expect("before supersede")
                .len(),
            1
        );
        let req = LockRequest {
            resource_type: ResourceType::Directory,
            resource_id: "/tmp/canary-dir-2".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agt-mcp-2".to_string(),
            holder_pid: None,
            ttl_seconds: 60,
            metadata: Some(serde_json::json!({ "mcp_synthetic": true })),
        };
        match engine.try_acquire(&req).expect("re-acquire") {
            LockResult::Granted { .. } => {}
            other => panic!("expected Granted, got {:?}", other),
        }
        assert!(engine
            .list_recent_expired_locks(900, Some(&ResourceType::Directory))
            .expect("after supersede")
            .is_empty());
    }

    #[test]
    fn test_denied_suggestion_and_into_local_timestamps_use_local_tz() {
        let storage = Storage::open_in_memory().expect("storage");
        let engine = CoordinationEngine::new(storage.provider().clone());
        let req_a = LockRequest {
            resource_type: ResourceType::Directory,
            resource_id: "/tmp/tz-lock-dir".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-a".to_string(),
            holder_pid: None,
            ttl_seconds: 120,
            metadata: None,
        };
        assert!(matches!(
            engine.try_acquire(&req_a).expect("acquire a"),
            LockResult::Granted { .. }
        ));
        let req_b = LockRequest {
            holder_agent: "agent-b".to_string(),
            ..req_a
        };
        let denied = engine
            .try_acquire(&req_b)
            .expect("acquire b")
            .into_local_timestamps();
        match denied {
            LockResult::Denied {
                holder_since,
                expires_at,
                suggestion,
                ..
            } => {
                let local_offset = chrono::Local::now().offset().to_string();
                assert!(
                    holder_since.ends_with(&local_offset),
                    "holder_since should use local tz offset {}, got {}",
                    local_offset,
                    holder_since
                );
                assert!(
                    expires_at.ends_with(&local_offset),
                    "expires_at should use local tz offset {}, got {}",
                    local_offset,
                    expires_at
                );
                assert!(
                    suggestion.contains(&expires_at),
                    "suggestion `{}` should contain local expires_at `{}`",
                    suggestion,
                    expires_at
                );
            }
            other => panic!("expected Denied, got {:?}", other),
        }
    }
}
