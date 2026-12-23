pub mod lock_registry;
pub mod deadlock;
pub mod subagent;
pub mod task_claim;
pub mod vqueue;
mod events;
mod lease;

use std::sync::Arc;
use anyhow::Result;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use lock_registry::{LockRegistry, LockScope, ResourceType};
pub use deadlock::{DeadlockCycle, DeadlockDetector, DeadlockReport};
pub use lease::{format_local_rfc3339, ExpiredLockNotice, ExpiringLockNotice, LockRenewOutcome};
use crate::storage::{CoordinationLock, LockWaitEntry, StorageProvider};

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

fn is_lock_expired_at(expires_at: &str, now: chrono::DateTime<Utc>) -> bool {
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
                let meta_with_ttl = inject_ttl_metadata(merged_meta, ttl);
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

            // 排他锁冲突：任意一方为 exclusive 即拒绝
            if req.scope == LockScope::Exclusive || existing.scope == "exclusive" {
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
        let meta_with_ttl = inject_ttl_metadata(meta_with_subagent, ttl);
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

    /// 释放锁（校验持有者身份）
    pub fn release(&self, lock_id: &str, holder_agent: &str) -> Result<bool> {
        self.release_for_session(lock_id, holder_agent, None)
    }

    /// 释放锁（校验持有者身份及会话隔离边界）
    pub fn release_for_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        caller_session: Option<&str>,
    ) -> Result<bool> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::LockCoordination);
        let locks = self.storage.list_coordination_locks(None)?;
        let mut target_lock = None;
        if let Some(l) = locks.iter().find(|x| x.lock_id == lock_id) {
            let is_expired = chrono::DateTime::parse_from_rfc3339(&l.expires_at)
                .map(|dt| dt.with_timezone(&Utc) <= Utc::now())
                .unwrap_or(false);
            if !is_expired
                && !Self::same_lock_holder(
                    &l.holder_agent,
                    l.metadata.as_ref(),
                    holder_agent,
                    caller_session,
                )
            {
                return Ok(false); // 拒绝非持有者或跨会话越权释放
            }
            target_lock = Some(l.clone());
        }
        let db_holder = target_lock
            .as_ref()
            .map(|l| l.holder_agent.as_str())
            .unwrap_or(holder_agent);
        let res = self.storage.delete_coordination_lock_scoped(
            lock_id,
            db_holder,
            crate::storage::LockSessionScope::Require(caller_session),
        )?;
        if res {
            if let Some(l) = target_lock {
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.lock.released",
                    Some(&l.lock_id),
                    serde_json::json!({
                        "resource_type": l.resource_type,
                        "resource_id": l.resource_id,
                        "holder_agent": l.holder_agent,
                        "forced": false,
                    }),
                );
                if let Some(ref bus) = self.event_bus {
                    if let Err(e) = bus.emit(crate::hooks::BodyEvent::LockReleased {
                        resource_type: l.resource_type.clone(),
                        resource_id: l.resource_id.clone(),
                        holder_agent: l.holder_agent,
                        timestamp: Utc::now().to_rfc3339(),
                    }) {
                        eprintln!("[Coordination][WARN] 广播 LockReleased 事件失败: {}", e);
                    }
                }
                self.notify_next_waiter(&l.resource_type, &l.resource_id);
            } else {
                self.ack_expired_lock_release(lock_id)?;
            }
            return Ok(true);
        }
        if target_lock.is_none() {
            return self.ack_expired_lock_release(lock_id);
        }
        Ok(false)
    }

    /// 强制释放锁（管理员/运维 CLI 操作）
    pub fn force_release(&self, lock_id: &str) -> Result<bool> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::LockCoordination);
        let locks = self.storage.list_coordination_locks(None)?;
        let target_lock = locks.into_iter().find(|x| x.lock_id == lock_id);
        let res = self.storage.delete_coordination_lock(lock_id)?;
        if res {
            if let Some(l) = target_lock {
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.lock.force_released",
                    Some(&l.lock_id),
                    serde_json::json!({
                        "resource_type": l.resource_type,
                        "resource_id": l.resource_id,
                        "holder_agent": l.holder_agent,
                        "forced": true,
                    }),
                );
                if let Some(ref bus) = self.event_bus {
                    if let Err(e) = bus.emit(crate::hooks::BodyEvent::LockReleased {
                        resource_type: l.resource_type.clone(),
                        resource_id: l.resource_id.clone(),
                        holder_agent: l.holder_agent,
                        timestamp: Utc::now().to_rfc3339(),
                    }) {
                        eprintln!("[Coordination][WARN] 广播 LockReleased 事件失败: {}", e);
                    }
                }
                self.notify_next_waiter(&l.resource_type, &l.resource_id);
            }
        }
        Ok(res)
    }

    /// 统一释放入口：支持按 `lock_id` 或 `(resource_type, resource_id)` 解析目标锁，并按 `force` 决定是否校验 `holder_agent`
    pub fn release_flexible(
        &self,
        lock_id: Option<&str>,
        resource_type: Option<&str>,
        resource_id: Option<&str>,
        holder_agent: Option<&str>,
        force: bool,
    ) -> Result<(Option<String>, bool)> {
        self.release_flexible_with_fencing(
            lock_id,
            resource_type,
            resource_id,
            holder_agent,
            force,
            None,
        )
    }

    /// 带可选 `fencing_token` 校验的统一释放入口：非强制释放且显式提供 `fencing_token` 时强校验令牌与活动锁一致
    pub fn release_flexible_with_fencing(
        &self,
        lock_id: Option<&str>,
        resource_type: Option<&str>,
        resource_id: Option<&str>,
        holder_agent: Option<&str>,
        force: bool,
        fencing_token: Option<u64>,
    ) -> Result<(Option<String>, bool)> {
        self.release_flexible_with_session(
            lock_id,
            resource_type,
            resource_id,
            holder_agent,
            None,
            force,
            fencing_token,
        )
    }

    /// 带可选 `session_id` 与 `fencing_token` 校验的统一释放入口
    #[allow(clippy::too_many_arguments)]
    pub fn release_flexible_with_session(
        &self,
        lock_id: Option<&str>,
        resource_type: Option<&str>,
        resource_id: Option<&str>,
        holder_agent: Option<&str>,
        caller_session: Option<&str>,
        force: bool,
        fencing_token: Option<u64>,
    ) -> Result<(Option<String>, bool)> {
        let explicit_id = lock_id.map(str::trim).filter(|s| !s.is_empty());
        let resolved_id = if let Some(id) = explicit_id {
            id.to_string()
        } else if let (Some(rt), Some(rid)) = (
            resource_type.map(str::trim).filter(|s| !s.is_empty()),
            resource_id.map(str::trim).filter(|s| !s.is_empty()),
        ) {
            let rt_enum = ResourceType::from_str_loose(rt);
            let norm_id = LockRegistry::normalize_resource_id(&rt_enum, rid);
            if let Some(existing) = self.storage.get_coordination_lock(rt_enum.as_str(), &norm_id)? {
                existing.lock_id
            } else {
                if !force {
                    if let Some(tok) = fencing_token {
                        anyhow::bail!(
                            "stale or invalid fencing_token {} for {}:{}: no active lock found",
                            tok,
                            rt_enum.as_str(),
                            norm_id
                        );
                    }
                }
                if let Some(expired_id) = self.find_recent_expired_lock_id(&rt_enum, &norm_id)? {
                    expired_id
                } else {
                    return Ok((None, false));
                }
            }
        } else {
            anyhow::bail!("必须提供 lock_id 或 (resource_type + resource_id)");
        };

        if !force {
            if let Some(tok) = fencing_token {
                Self::verify_lock_id_fencing_token_store(
                    self.storage.as_ref(),
                    &resolved_id,
                    tok,
                )?;
            }
        }

        let released = if force {
            self.force_release(&resolved_id)?
        } else {
            self.release_for_session(
                &resolved_id,
                holder_agent.unwrap_or("current-agent"),
                caller_session,
            )?
        };
        Ok((Some(resolved_id), released))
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

    /// 清理所有过期锁并唤醒排队等待者
    pub fn gc_expired_locks(&self) -> Result<usize> {
        if let Err(e) = self.storage.gc_expired_lock_waits() {
            eprintln!("[Coordination][WARN] 清理过期等待队列失败: {}", e);
        }
        let cleaned = self.storage.gc_expired_coordination_locks()?;
        if cleaned > 0 {
            events::append_best_effort(
                self.storage.as_ref(),
                "coordination.lock.gc",
                None,
                serde_json::json!({ "expired_locks_cleaned": cleaned }),
            );
            if let Ok(waits) = self.storage.list_lock_wait_queue(None, None) {
                for w in waits {
                    if w.status == "waiting" {
                        if let Ok(None) = self.storage.get_coordination_lock(&w.resource_type, &w.resource_id) {
                            self.notify_next_waiter(&w.resource_type, &w.resource_id);
                        }
                    }
                }
            }
            let st = crate::storage::Storage::new(self.storage.clone());
            crate::audit::AuditLogger::record_best_effort(
                &st,
                crate::audit::AuditEventInput::out_of_agent(
                    "daemon_scheduler",
                    "coordination",
                    "lock_gc",
                    "gc_expired_locks",
                )
                .with_target("table", "coordination_locks")
                .with_outcome("success")
                .with_delta(serde_json::json!({
                    "expired_locks_cleaned": cleaned,
                })),
            );
        }
        Ok(cleaned)
    }

    /// 弹出同资源下一个等待者并推送 EventBus 唤醒信号
    fn notify_next_waiter(&self, resource_type: &str, resource_id: &str) {
        if let Ok(Some(waiter)) = self.storage.pop_next_lock_waiter(resource_type, resource_id) {
            events::append_best_effort(
                self.storage.as_ref(),
                "coordination.wait.notified",
                Some(&waiter.wait_id),
                serde_json::json!({
                    "resource_type": waiter.resource_type,
                    "resource_id": waiter.resource_id,
                    "waiting_agent": waiter.waiting_agent,
                }),
            );
            if let Some(ref bus) = self.event_bus {
                if let Err(e) = bus.emit(crate::hooks::BodyEvent::LockWaiterNotified {
                    wait_id: waiter.wait_id,
                    resource_type: waiter.resource_type,
                    resource_id: waiter.resource_id,
                    notified_agent: waiter.waiting_agent,
                    timestamp: Utc::now().to_rfc3339(),
                }) {
                    eprintln!("[Coordination][WARN] 广播 LockWaiterNotified 事件失败: {}", e);
                }
            }
        }
    }

    /// 全局死锁环路检测 (Wait-For Graph)
    pub fn detect_deadlocks(&self) -> Result<DeadlockReport> {
        let active_locks = self.storage.list_coordination_locks(None)?;
        let waits = self.storage.list_lock_wait_queue(None, None)?;
        Ok(DeadlockDetector::detect(&active_locks, &waits, None))
    }

    /// 列出等待队列
    pub fn list_wait_queue(&self, resource_type: Option<&ResourceType>) -> Result<Vec<LockWaitEntry>> {
        self.storage.list_lock_wait_queue(resource_type.map(|r| r.as_str()), None)
    }

    /// 带死锁拦截与等待队列唤醒的协作锁获取原语
    pub fn wait_and_acquire(
        &self,
        req: &LockRequest,
        wait_timeout_ms: u64,
        priority: i32,
    ) -> Result<LockResult> {
        // 1. 先尝试直接拿锁
        match self.try_acquire(req)? {
            granted @ LockResult::Granted { .. } => return Ok(granted),
            LockResult::Error { message } => return Ok(LockResult::Error { message }),
            _ => {}
        }

        let norm_id = LockRegistry::normalize_resource_id(&req.resource_type, &req.resource_id);
        let rt_str = req.resource_type.as_str();

        // 2. 死锁环路预检测
        let applicant_sid = crate::storage::capabilities::extract_lock_session_id(req.metadata.as_ref());
        let active_locks = self.storage.list_coordination_locks(None)?;
        let waits = self.storage.list_lock_wait_queue(None, None)?;
        let dl_rep = DeadlockDetector::detect_with_session_request(
            &active_locks,
            &waits,
            Some((&req.holder_agent, applicant_sid, rt_str, &norm_id, req.scope.as_str())),
        );
        if dl_rep.has_deadlock {
            if let Some(first) = dl_rep.cycles.into_iter().next() {
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.wait.deadlock",
                    Some(req.holder_agent.as_str()),
                    serde_json::json!({
                        "resource_type": rt_str,
                        "resource_id": norm_id,
                        "cycle_agents": first.cycle_agents,
                        "cycle_resources": first.cycle_resources,
                    }),
                );
                return Ok(LockResult::Deadlock {
                    cycle_agents: first.cycle_agents,
                    cycle_resources: first.cycle_resources,
                    suggestion: first.suggestion,
                });
            }
        }

        // 3. 入队等待
        let wait_id = format!("wait-{}", Uuid::new_v4());
        let now = Utc::now();
        let timeout_ms = wait_timeout_ms.clamp(50, 60_000);
        let timeout_at = (now + Duration::milliseconds(timeout_ms as i64)).to_rfc3339();
        let entry = LockWaitEntry {
            wait_id: wait_id.clone(),
            resource_type: rt_str.to_string(),
            resource_id: norm_id.clone(),
            scope: req.scope.as_str().to_string(),
            waiting_agent: DeadlockDetector::owner_key(&req.holder_agent, applicant_sid),
            priority,
            enqueued_at: now.to_rfc3339(),
            timeout_at,
            status: "waiting".to_string(),
        };
        self.storage.enqueue_lock_wait(&entry)?;
        events::append_best_effort(
            self.storage.as_ref(),
            "coordination.wait.enqueued",
            Some(&entry.wait_id),
            serde_json::json!({
                "resource_type": entry.resource_type,
                "resource_id": entry.resource_id,
                "waiting_agent": entry.waiting_agent,
                "timeout_at": entry.timeout_at,
            }),
        );

        // 4. 订阅 EventBus 或短周期检查，直到成功或超时
        let mut rx_opt = self.event_bus.as_ref().map(|b| b.subscribe());
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);

        loop {
            if let LockResult::Granted {
                lock_id,
                resource_type,
                resource_id,
                expires_at,
                fencing_token,
            } = self.try_acquire(req)?
            {
                if let Err(e) = self.storage.update_lock_wait_status(&wait_id, "acquired") {
                    eprintln!("[Coordination][WARN] 更新等待状态为 acquired 失败 ({}): {}", wait_id, e);
                }
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.wait.acquired",
                    Some(&wait_id),
                    serde_json::json!({
                        "lock_id": lock_id,
                        "resource_type": resource_type,
                        "resource_id": resource_id,
                        "expires_at": expires_at,
                        "fencing_token": fencing_token,
                    }),
                );
                return Ok(LockResult::Granted {
                    lock_id,
                    resource_type,
                    resource_id,
                    expires_at,
                    fencing_token,
                });
            }

            let now_inst = std::time::Instant::now();
            if now_inst >= deadline {
                if let Err(e) = self.storage.update_lock_wait_status(&wait_id, "expired") {
                    eprintln!("[Coordination][WARN] 更新等待状态为 expired 失败 ({}): {}", wait_id, e);
                }
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.wait.expired",
                    Some(&wait_id),
                    serde_json::json!({
                        "resource_type": rt_str,
                        "resource_id": norm_id,
                        "wait_timeout_ms": wait_timeout_ms,
                    }),
                );
                return Ok(LockResult::Timeout {
                    wait_id,
                    suggestion: format!("等待资源 '{}:{}' 超时 ({}ms)，请稍后重试或协调持锁方。", rt_str, norm_id, timeout_ms),
                });
            }

            let sleep_dur = (deadline - now_inst).min(std::time::Duration::from_millis(25));
            if let (Some(ref mut rx), Ok(handle)) = (&mut rx_opt, tokio::runtime::Handle::try_current()) {
                let recv_res = tokio::task::block_in_place(|| {
                    handle.block_on(tokio::time::timeout(sleep_dur, rx.recv()))
                });
                if let Ok(Ok(ev)) = recv_res {
                    if matches!(ev.as_ref(), crate::hooks::BodyEvent::LockWaiterNotified { .. }) {
                        continue;
                    }
                }
            }
            std::thread::sleep(sleep_dur);
        }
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
