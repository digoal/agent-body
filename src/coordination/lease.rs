//! 协作锁租期续期与临期自动维护（从 `coordination/mod.rs` 拆分以控制单文件体量）。

use anyhow::Result;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use super::{events, inject_ttl_metadata, CoordinationEngine, LockInfo, LockRegistry, ResourceType};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockRenewOutcome {
    pub lock_id: Option<String>,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub renewed: bool,
    pub expires_at: Option<String>,
    pub fencing_token: Option<u64>,
}

impl CoordinationEngine {
    /// 续期
    pub fn renew(&self, lock_id: &str, holder_agent: &str, additional_seconds: u64) -> Result<bool> {
        Ok(self
            .renew_for_session(lock_id, holder_agent, None, additional_seconds)?
            .renewed)
    }

    /// 续期（支持同会话跨客户端标识协同续期）
    pub fn renew_for_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        caller_session: Option<&str>,
        additional_seconds: u64,
    ) -> Result<LockRenewOutcome> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::LockCoordination);
        let locks = self.storage.list_coordination_locks(None)?;
        if let Some(l) = locks.into_iter().find(|x| x.lock_id == lock_id) {
            let caller_sid = caller_session.map(str::trim).filter(|s| !s.is_empty());
            let authorized = match (Self::extract_session_id(l.metadata.as_ref()), caller_sid) {
                (Some(_), Some(_)) => {
                    Self::same_lock_holder(&l.holder_agent, l.metadata.as_ref(), holder_agent, caller_sid)
                }
                // 无会话上下文的显式 CLI/内部续期保持对 holder_agent 校验兼容
                (_, None) => l.holder_agent == holder_agent,
                (None, Some(_)) => l.holder_agent == holder_agent,
            };
            if !authorized {
                return Ok(LockRenewOutcome {
                    lock_id: Some(l.lock_id),
                    resource_type: Some(l.resource_type),
                    resource_id: Some(l.resource_id),
                    renewed: false,
                    expires_at: Some(l.expires_at),
                    fencing_token: None,
                });
            }
            let add_sec = additional_seconds.clamp(5, 3600);
            let now = Utc::now();
            let current_exp = chrono::DateTime::parse_from_rfc3339(&l.expires_at)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or(now);
            let new_exp = (current_exp.max(now) + Duration::seconds(add_sec as i64)).to_rfc3339();

            let mut updated = l;
            let meta_with_ttl = inject_ttl_metadata(updated.metadata.take(), add_sec);
            let (fencing_token, meta_val) = self.allocate_fencing_token(meta_with_ttl)?;
            updated.expires_at = new_exp;
            updated.metadata = Some(meta_val);
            let renewed = self.storage.insert_coordination_lock(&updated)?;
            if renewed {
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.lock.renewed",
                    Some(&updated.lock_id),
                    serde_json::json!({
                        "resource_type": updated.resource_type,
                        "resource_id": updated.resource_id,
                        "holder_agent": updated.holder_agent,
                        "expires_at": updated.expires_at,
                        "fencing_token": fencing_token,
                    }),
                );
            }
            return Ok(LockRenewOutcome {
                lock_id: Some(updated.lock_id),
                resource_type: Some(updated.resource_type),
                resource_id: Some(updated.resource_id),
                renewed,
                expires_at: Some(updated.expires_at),
                fencing_token: if renewed { Some(fencing_token) } else { None },
            });
        }
        Ok(LockRenewOutcome {
            lock_id: Some(lock_id.to_string()),
            resource_type: None,
            resource_id: None,
            renewed: false,
            expires_at: None,
            fencing_token: None,
        })
    }

    /// 统一续期入口：支持按 `lock_id` 或 `(resource_type, resource_id)` 解析活跃锁并续期
    pub fn renew_flexible_with_session(
        &self,
        lock_id: Option<&str>,
        resource_type: Option<&str>,
        resource_id: Option<&str>,
        holder_agent: Option<&str>,
        caller_session: Option<&str>,
        additional_seconds: u64,
    ) -> Result<LockRenewOutcome> {
        let explicit_id = lock_id.map(str::trim).filter(|s| !s.is_empty());
        if let Some(id) = explicit_id {
            return self.renew_for_session(
                id,
                holder_agent.unwrap_or("current-agent"),
                caller_session,
                additional_seconds,
            );
        }
        if let (Some(rt), Some(rid)) = (
            resource_type.map(str::trim).filter(|s| !s.is_empty()),
            resource_id.map(str::trim).filter(|s| !s.is_empty()),
        ) {
            let rt_enum = ResourceType::from_str_loose(rt);
            let norm_id = LockRegistry::normalize_resource_id(&rt_enum, rid);
            let Some(existing) = self.storage.get_coordination_lock(rt_enum.as_str(), &norm_id)? else {
                return Ok(LockRenewOutcome {
                    lock_id: None,
                    resource_type: Some(rt_enum.as_str().to_string()),
                    resource_id: Some(norm_id),
                    renewed: false,
                    expires_at: None,
                    fencing_token: None,
                });
            };
            return self.renew_for_session(
                &existing.lock_id,
                holder_agent.unwrap_or("current-agent"),
                caller_session,
                additional_seconds,
            );
        }
        anyhow::bail!("必须提供 lock_id 或 (resource_type + resource_id)");
    }

    /// 若本会话持有的活跃锁即将过期，自动续期并返回提示文案；未达阈值则返回 None
    pub fn maybe_auto_renew_if_expiring(
        &self,
        lock: &LockInfo,
        caller_agent: &str,
        caller_session: Option<&str>,
    ) -> Result<Option<String>> {
        if !Self::same_lock_holder(&lock.holder_agent, lock.metadata.as_ref(), caller_agent, caller_session) {
            return Ok(None);
        }
        let now = Utc::now();
        let Ok(exp) = chrono::DateTime::parse_from_rfc3339(&lock.expires_at).map(|dt| dt.with_timezone(&Utc)) else {
            return Ok(None);
        };
        let remaining = (exp - now).num_seconds();
        if remaining <= 0 {
            return Ok(None);
        }
        let orig_ttl = lock
            .metadata
            .as_ref()
            .and_then(|m| m.get("ttl_seconds"))
            .and_then(|v| v.as_u64())
            .unwrap_or(300)
            .clamp(5, 3600);
        let renew_threshold = ((orig_ttl / 2) as i64).clamp(3, 60);
        if remaining <= renew_threshold {
            let outcome = self.renew_for_session(&lock.lock_id, caller_agent, caller_session, orig_ttl)?;
            if outcome.renewed {
                return Ok(Some(format!(
                    "🔄 [协作锁自动续期] 锁 `{}` ({}:{}) 原剩余 {}s，已按 {}s 自动续期至 {}",
                    lock.lock_id,
                    lock.resource_type,
                    lock.resource_id,
                    remaining,
                    orig_ttl,
                    outcome.expires_at.unwrap_or_default()
                )));
            }
            if remaining <= 60 {
                return Ok(Some(format!(
                    "⏳ [协作锁即将过期] 锁 `{}` ({}:{}) 仅剩 {}s，自动续期未生效，请尽快调用 body_state(action='locks', lock_action='renew') 续期。",
                    lock.lock_id, lock.resource_type, lock.resource_id, remaining
                )));
            }
        } else if remaining <= 60 {
            return Ok(Some(format!(
                "⏳ [协作锁即将过期] 锁 `{}` ({}:{}) 剩余 {}s（阈值 {}s 内将触发自动续期），如需延长可主动 renew。",
                lock.lock_id, lock.resource_type, lock.resource_id, remaining, renew_threshold
            )));
        }
        Ok(None)
    }

    /// 扫描并维护本会话名下所有即将过期的活跃协作锁，返回续期/临期提示
    pub fn auto_maintain_session_locks(
        &self,
        caller_agent: &str,
        caller_session: Option<&str>,
    ) -> Vec<String> {
        if caller_session.map(str::trim).filter(|s| !s.is_empty()).is_none() {
            return Vec::new();
        }
        let Ok(locks) = self.list_active_locks(None) else {
            return Vec::new();
        };
        let mut notices = Vec::new();
        for lock in locks {
            if let Ok(Some(msg)) = self.maybe_auto_renew_if_expiring(&lock, caller_agent, caller_session) {
                notices.push(msg);
            }
        }
        notices
    }
}
