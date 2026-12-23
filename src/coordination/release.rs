use anyhow::Result;
use chrono::Utc;

use super::{events, is_lock_expired_at, CoordinationEngine, LockRegistry, ResourceType};
use crate::storage::CoordinationLock;

impl CoordinationEngine {
    fn emit_lock_released(&self, lock: CoordinationLock, event_name: &str, forced: bool) {
        events::append_best_effort(
            self.storage.as_ref(),
            event_name,
            Some(&lock.lock_id),
            serde_json::json!({
                "resource_type": lock.resource_type,
                "resource_id": lock.resource_id,
                "holder_agent": lock.holder_agent,
                "forced": forced,
            }),
        );
        if let Some(ref bus) = self.event_bus {
            if let Err(e) = bus.emit(crate::hooks::BodyEvent::LockReleased {
                resource_type: lock.resource_type.clone(),
                resource_id: lock.resource_id.clone(),
                holder_agent: lock.holder_agent,
                timestamp: Utc::now().to_rfc3339(),
            }) {
                eprintln!("[Coordination][WARN] 广播 LockReleased 事件失败: {}", e);
            }
        }
        self.notify_next_waiter(&lock.resource_type, &lock.resource_id);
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
            let is_expired = is_lock_expired_at(&l.expires_at, Utc::now());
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
                self.emit_lock_released(l, "coordination.lock.released", false);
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
                self.emit_lock_released(l, "coordination.lock.force_released", true);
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
}
