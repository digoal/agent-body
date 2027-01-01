//! 协作锁租期续期与临期自动维护（从 `coordination/mod.rs` 拆分以控制单文件体量）。

use anyhow::Result;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use super::{events, inject_ttl_metadata, CoordinationEngine, LockInfo, LockRegistry, ResourceType};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpiredLockNotice {
    pub lock_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub holder_agent: String,
    pub holder_session: Option<String>,
    pub expired_at: String,
    pub expired_seconds_ago: i64,
}

type LockTrackRow = (String, String, String, String, Option<String>, String);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpiringLockNotice {
    pub lock_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub holder_agent: String,
    pub expires_at: String,
    pub remaining_seconds: i64,
    pub ttl_seconds: u64,
}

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
            let authorized = Self::same_lock_holder(
                &l.holder_agent,
                l.metadata.as_ref(),
                holder_agent,
                caller_sid,
            );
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
            if current_exp <= now {
                return Ok(LockRenewOutcome {
                    lock_id: Some(l.lock_id),
                    resource_type: Some(l.resource_type),
                    resource_id: Some(l.resource_id),
                    renewed: false,
                    expires_at: Some(l.expires_at),
                    fencing_token: None,
                });
            }
            let new_exp = (current_exp + Duration::seconds(add_sec as i64)).to_rfc3339();

            let mut updated = l;
            let meta_with_ttl = inject_ttl_metadata(updated.metadata.take(), add_sec);
            let (fencing_token, meta_val) = self.allocate_fencing_token(meta_with_ttl)?;
            updated.expires_at = new_exp;
            updated.metadata = Some(meta_val);
            let renewed = self.storage.renew_coordination_lock_for_session(
                &updated.lock_id,
                &updated.holder_agent,
                caller_sid,
                &updated.expires_at,
                updated.metadata.as_ref(),
            )?;
            if renewed {
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.lock.renewed",
                    Some(&updated.lock_id),
                    serde_json::json!({
                        "resource_type": updated.resource_type,
                        "resource_id": updated.resource_id,
                        "holder_agent": updated.holder_agent,
                        "holder_session": Self::extract_session_id(updated.metadata.as_ref()),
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
                let token_note = outcome
                    .fencing_token
                    .map(|t| format!("，fencing_token={}", t))
                    .unwrap_or_default();
                return Ok(Some(format!(
                    "🔄 [协作锁自动续期] 锁 `{}` ({}:{}) 原剩余 {}s，已按 {}s 自动续期至 {}{}",
                    lock.lock_id,
                    lock.resource_type,
                    lock.resource_id,
                    remaining,
                    orig_ttl,
                    outcome.expires_at.unwrap_or_default(),
                    token_note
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

    /// 重放 `coordination` 规范事件流，查找最近 `lookback_seconds` 内自然过期且未显式释放的路径锁（仅限非当前会话持有者）
    pub fn find_recent_expired_path_lock(
        &self,
        path: &str,
        caller_agent: &str,
        caller_session: Option<&str>,
        lookback_seconds: u64,
    ) -> Result<Option<ExpiredLockNotice>> {
        self.find_recent_expired_path_lock_any(&[path], caller_agent, caller_session, lookback_seconds)
    }

    /// 重放 `coordination` 事件流，返回尚未显式释放的近期锁轨迹
    fn replay_recent_lock_tracks(&self, lookback_seconds: u64) -> Result<Vec<LockTrackRow>> {
        let now = Utc::now();
        let lookback_i64 = lookback_seconds.min(365 * 86_400 * 10) as i64;
        let query_since = (now - Duration::seconds(lookback_i64.saturating_add(86_400))).to_rfc3339();
        let events = self.storage.event_query(&agent_body_sdk::EventQueryFilter {
            stream: Some("coordination".to_string()),
            event_type: None,
            source_ext: None,
            action_id: None,
            since_iso: Some(query_since),
            until_iso: None,
            limit: 0,
        })?;
        if events.is_empty() {
            return Ok(Vec::new());
        }

        struct LockTrack {
            lock_id: String,
            resource_type: String,
            resource_id: String,
            holder_agent: String,
            holder_session: Option<String>,
            expires_at: String,
            released: bool,
        }

        let mut tracks: std::collections::HashMap<String, LockTrack> = std::collections::HashMap::new();
        for ev in events {
            let Some(lock_id) = ev.entity_id.clone() else {
                continue;
            };
            match ev.event_type.as_str() {
                "coordination.lock.acquired" | "coordination.lock.renewed" => {
                    let rt = ev
                        .payload
                        .get("resource_type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let rid = ev
                        .payload
                        .get("resource_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let holder_agent = ev
                        .payload
                        .get("holder_agent")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let holder_session = ev
                        .payload
                        .get("holder_session")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let expires_at = ev
                        .payload
                        .get("expires_at")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if rt.is_empty() || rid.is_empty() || expires_at.is_empty() {
                        continue;
                    }
                    if ev.event_type == "coordination.lock.acquired" {
                        // 新锁接管同一资源时，自动核销同资源旧锁的未释放过期提醒（兼容未规范化或跨符号链接的路径）
                        let rt_enum = ResourceType::from_str_loose(&rt);
                        let norm_rid = LockRegistry::normalize_resource_id(&rt_enum, &rid);
                        for prev in tracks.values_mut() {
                            if prev.lock_id != lock_id
                                && prev.resource_type == rt
                                && (prev.resource_id == rid
                                    || LockRegistry::normalize_resource_id(&rt_enum, &prev.resource_id)
                                        == norm_rid)
                            {
                                prev.released = true;
                            }
                        }
                    }
                    tracks.insert(
                        lock_id.clone(),
                        LockTrack {
                            lock_id,
                            resource_type: rt,
                            resource_id: rid,
                            holder_agent,
                            holder_session,
                            expires_at,
                            released: false,
                        },
                    );
                }
                "coordination.lock.released" | "coordination.lock.force_released" => {
                    if let Some(t) = tracks.get_mut(&lock_id) {
                        t.released = true;
                    }
                }
                _ => {}
            }
        }

        Ok(tracks
            .into_values()
            .filter(|t| !t.released)
            .map(|t| {
                (
                    t.lock_id,
                    t.resource_type,
                    t.resource_id,
                    t.holder_agent,
                    t.holder_session,
                    t.expires_at,
                )
            })
            .collect())
    }

    /// 判断锁持有者是否与调用方属于同一逻辑会话所有者
    pub fn same_lock_holder(
        holder: &str,
        lock_meta: Option<&serde_json::Value>,
        caller_agent: &str,
        caller_session: Option<&str>,
    ) -> bool {
        let lock_sid = Self::extract_session_id(lock_meta);
        let caller_sid = caller_session.map(str::trim).filter(|s| !s.is_empty());
        // 显式双端会话均存在时，严格要求会话一致；同会话 subagent 竞争由 subagent.rs 仲裁
        if let (Some(ls), Some(cs)) = (lock_sid, caller_sid) {
            return ls == cs;
        }
        match (lock_sid, caller_sid) {
            (None, None) => holder == caller_agent,
            _ => false,
        }
    }

    pub(super) fn find_matching_lock_for_acquire(
        &self,
        rt_str: &str,
        norm_id: &str,
        holder_agent: &str,
        caller_session: Option<&str>,
    ) -> Result<Option<crate::storage::CoordinationLock>> {
        let matching: Vec<crate::storage::CoordinationLock> = self
            .storage
            .list_coordination_locks(Some(rt_str))?
            .into_iter()
            .filter(|l| l.resource_id == norm_id)
            .collect();
        let same_holder = matching
            .iter()
            .find(|l| Self::same_lock_holder(&l.holder_agent, l.metadata.as_ref(), holder_agent, caller_session))
            .cloned();
        Ok(same_holder.or_else(|| matching.into_iter().next()))
    }

    pub(super) fn merge_lock_metadata(
        existing: Option<serde_json::Value>,
        incoming: Option<serde_json::Value>,
    ) -> Option<serde_json::Value> {
        match (existing, incoming) {
            (Some(serde_json::Value::Object(mut base)), Some(serde_json::Value::Object(upd))) => {
                for (k, v) in upd {
                    base.insert(k, v);
                }
                Some(serde_json::Value::Object(base))
            }
            (_, Some(new_m)) => Some(new_m),
            (old_m, None) => old_m,
        }
    }

    /// 列出最近 `lookback_seconds` 内自然过期且尚未显式释放的协作锁（供 `body_state(action=locks, lock_action=list)` 排查与释放）
    pub fn list_recent_expired_locks(
        &self,
        lookback_seconds: u64,
        resource_type: Option<&ResourceType>,
    ) -> Result<Vec<ExpiredLockNotice>> {
        let tracks = self.replay_recent_lock_tracks(lookback_seconds)?;
        let now = Utc::now();
        let lookback_i64 = lookback_seconds.min(i64::MAX as u64) as i64;
        let rt_filter = resource_type.map(|r| r.as_str());
        let mut out = Vec::new();
        for (lock_id, rt, rid, holder_agent, holder_session, expires_at) in tracks {
            if let Some(rf) = rt_filter {
                if rt != rf {
                    continue;
                }
            }
            let Ok(exp_dt) =
                chrono::DateTime::parse_from_rfc3339(&expires_at).map(|dt| dt.with_timezone(&Utc))
            else {
                continue;
            };
            let ago_ms = now.signed_duration_since(exp_dt).num_milliseconds();
            let lookback_ms = lookback_i64.saturating_mul(1000);
            if ago_ms <= 0 || ago_ms > lookback_ms {
                continue;
            }
            out.push(ExpiredLockNotice {
                lock_id,
                resource_type: rt,
                resource_id: rid,
                holder_agent,
                holder_session,
                expired_at: expires_at,
                expired_seconds_ago: ago_ms / 1000,
            });
        }
        Ok(out)
    }

    /// 确认并标记一条已过期但尚未显式释放的历史锁为已释放
    pub(super) fn ack_expired_lock_release(&self, lock_id: &str) -> Result<bool> {
        if let Some(expired) = self
            .list_recent_expired_locks(900, None)?
            .into_iter()
            .find(|l| l.lock_id == lock_id)
        {
            events::append_best_effort(
                self.storage.as_ref(),
                "coordination.lock.released",
                Some(&expired.lock_id),
                serde_json::json!({
                    "resource_type": expired.resource_type,
                    "resource_id": expired.resource_id,
                    "holder_agent": expired.holder_agent,
                    "forced": false,
                    "expired_ack": true,
                }),
            );
            return Ok(true);
        }
        Ok(false)
    }

    /// 按规范化资源定位最近已过期且未释放的锁 ID
    pub(super) fn find_recent_expired_lock_id(
        &self,
        rt_enum: &ResourceType,
        norm_id: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .list_recent_expired_locks(900, Some(rt_enum))?
            .into_iter()
            .find(|l| LockRegistry::normalize_resource_id(rt_enum, &l.resource_id) == norm_id)
            .map(|l| l.lock_id))
    }

    /// 对多个等价候选路径（如规范化路径与原始路径）合并执行一次 `coordination` 事件流回放，避免重复查询
    pub fn find_recent_expired_path_lock_any(
        &self,
        paths: &[&str],
        caller_agent: &str,
        caller_session: Option<&str>,
        lookback_seconds: u64,
    ) -> Result<Option<ExpiredLockNotice>> {
        if paths.is_empty() {
            return Ok(None);
        }
        let now = Utc::now();
        let lookback_i64 = lookback_seconds.min(i64::MAX as u64) as i64;
        let tracks = self.replay_recent_lock_tracks(lookback_seconds)?;
        if tracks.is_empty() {
            return Ok(None);
        }

        let norm_pairs: Vec<(String, String)> = paths
            .iter()
            .map(|p| {
                (
                    LockRegistry::normalize_resource_id(&ResourceType::File, p),
                    LockRegistry::normalize_resource_id(&ResourceType::Directory, p),
                )
            })
            .collect();

        let mut best: Option<ExpiredLockNotice> = None;
        for (lock_id, resource_type, resource_id, holder_agent, holder_session, expires_at) in tracks {
            if !matches!(resource_type.as_str(), "file" | "directory") {
                continue;
            }
            let path_matches = norm_pairs.iter().any(|(norm_file, norm_dir)| {
                resource_id == *norm_file
                    || resource_id == *norm_dir
                    || crate::storage::capabilities::lock_paths_conflict(
                        &resource_type,
                        &resource_id,
                        "file",
                        norm_file,
                    )
                    || crate::storage::capabilities::lock_paths_conflict(
                        &resource_type,
                        &resource_id,
                        "directory",
                        norm_dir,
                    )
            });
            if !path_matches {
                continue;
            }
            let holder_meta = holder_session
                .as_deref()
                .map(|sid| serde_json::json!({ "session_id": sid }));
            if Self::same_lock_holder(
                &holder_agent,
                holder_meta.as_ref(),
                caller_agent,
                caller_session,
            ) {
                continue;
            }
            let Ok(exp_dt) =
                chrono::DateTime::parse_from_rfc3339(&expires_at).map(|dt| dt.with_timezone(&Utc))
            else {
                continue;
            };
            let expired_ms = (now - exp_dt).num_milliseconds();
            if expired_ms <= 0 {
                continue;
            }
            let expired_ago = expired_ms / 1000;
            if expired_ago > lookback_i64 {
                continue;
            }
            let replace = best
                .as_ref()
                .map(|cur| expired_ago < cur.expired_seconds_ago)
                .unwrap_or(true);
            if replace {
                best = Some(ExpiredLockNotice {
                    lock_id,
                    resource_type,
                    resource_id,
                    holder_agent,
                    holder_session,
                    expired_at: expires_at,
                    expired_seconds_ago: expired_ago,
                });
            }
        }
        Ok(best)
    }

    /// 计算单把活跃锁的剩余租期与临期告警状态（剩余 TTL < 20%，常规锁 <= 60s）
    pub fn annotate_lock_expiry(lock: &LockInfo) -> (Option<i64>, bool, Option<String>) {
        let now = Utc::now();
        let Ok(exp) = chrono::DateTime::parse_from_rfc3339(&lock.expires_at).map(|dt| dt.with_timezone(&Utc))
        else {
            return (None, false, None);
        };
        let remaining = (exp - now).num_seconds().max(0);
        let orig_ttl = lock
            .metadata
            .as_ref()
            .and_then(|m| m.get("ttl_seconds"))
            .and_then(|v| v.as_u64())
            .unwrap_or(300)
            .clamp(5, 3600);
        let pct20 = ((orig_ttl / 5) as i64).max(2);
        let threshold = if orig_ttl > 60 { pct20.max(60) } else { pct20 };
        let expiring_soon = remaining <= threshold;
        let hint = if expiring_soon {
            Some(format!(
                "锁 `{}` ({}:{}) 剩余 {}s（阈值 {}s），请尽快调用 body_state(action='locks', lock_action='renew', lock_id='{}') 续期或完成后释放。",
                lock.lock_id, lock.resource_type, lock.resource_id, remaining, threshold, lock.lock_id
            ))
        } else {
            None
        };
        (Some(remaining), expiring_soon, hint)
    }

    /// 检查指定 Agent/会话当前持有的临期活跃锁（只读检测，不主动续期）
    pub fn check_expiring_session_locks(
        &self,
        caller_agent: &str,
        caller_session: Option<&str>,
    ) -> Vec<ExpiringLockNotice> {
        let Ok(locks) = self.list_active_locks(None) else {
            return Vec::new();
        };
        let mut notices = Vec::new();
        for lock in locks {
            if !Self::same_lock_holder(
                &lock.holder_agent,
                lock.metadata.as_ref(),
                caller_agent,
                caller_session,
            ) {
                continue;
            }
            let (Some(remaining), expiring_soon, _) = Self::annotate_lock_expiry(&lock) else {
                continue;
            };
            if !expiring_soon {
                continue;
            }
            let orig_ttl = lock
                .metadata
                .as_ref()
                .and_then(|m| m.get("ttl_seconds"))
                .and_then(|v| v.as_u64())
                .unwrap_or(300)
                .clamp(5, 3600);
            notices.push(ExpiringLockNotice {
                lock_id: lock.lock_id,
                resource_type: lock.resource_type,
                resource_id: lock.resource_id,
                holder_agent: lock.holder_agent,
                expires_at: lock.expires_at,
                remaining_seconds: remaining,
                ttl_seconds: orig_ttl,
            });
        }
        notices
    }

    /// 扫描并安全回收本机已死亡/僵尸 PID 持有的协作锁（绝不回收远端 `holder_host` 锁）。
    pub fn reap_zombie_locks(&self) -> Result<usize> {
        let locks = self.storage.list_coordination_locks(None)?;
        let mut reclaimed = 0usize;
        for lock in locks {
            if !super::is_zombie_local_lock(&lock) {
                continue;
            }
            let host = super::extract_holder_host(lock.metadata.as_ref()).unwrap_or("unspecified");
            if self.storage.delete_coordination_lock(&lock.lock_id)? {
                reclaimed += 1;
                events::append_best_effort(
                    self.storage.as_ref(),
                    "coordination.lock.zombie_reclaimed",
                    Some(&lock.lock_id),
                    serde_json::json!({
                        "resource_type": lock.resource_type,
                        "resource_id": lock.resource_id,
                        "holder_agent": lock.holder_agent,
                        "holder_pid": lock.holder_pid,
                        "holder_host": host,
                        "reclaimed_by": "reap_zombie_locks",
                    }),
                );
            }
        }
        Ok(reclaimed)
    }
}

/// 将 RFC3339 时间戳转换为宿主本地时区 RFC3339 字符串；无法解析时原样返回。
pub fn format_local_rfc3339(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|dt| dt.with_timezone(&chrono::Local).to_rfc3339())
        .unwrap_or_else(|_| ts.to_string())
}

impl super::LockResult {
    /// 将 Granted/Denied 中的时间戳转换为宿主本地时区 RFC3339 字符串，便于 CLI/MCP 统一展示。
    pub fn into_local_timestamps(mut self) -> Self {
        match &mut self {
            super::LockResult::Granted { expires_at, .. } => {
                *expires_at = format_local_rfc3339(expires_at);
            }
            super::LockResult::Denied {
                holder_since,
                expires_at,
                ..
            } => {
                *holder_since = format_local_rfc3339(holder_since);
                *expires_at = format_local_rfc3339(expires_at);
            }
            _ => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;
    use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};

    #[test]
    fn test_find_recent_expired_path_lock_any_matches_either_candidate() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let engine = CoordinationEngine::new(storage.provider().clone());
        let now = Utc::now();
        let occurred_at = (now - Duration::seconds(20)).to_rfc3339();
        let expired_at = (now - Duration::seconds(10)).to_rfc3339();

        let ev = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: "coordination:test-expired-any-1".to_string(),
            stream: "coordination".to_string(),
            event_type: "coordination.lock.acquired".to_string(),
            source_ext: "core".to_string(),
            entity_id: Some("lock-any-1".to_string()),
            occurred_at,
            payload: serde_json::json!({
                "resource_type": "file",
                "resource_id": LockRegistry::normalize_resource_id(
                    &ResourceType::File,
                    "/tmp/shared-ws/expired_any.rs"
                ),
                "holder_agent": "agent-alpha",
                "holder_session": "sess-1",
                "expires_at": expired_at,
            }),
            evidence_sha256: "0000000000000000000000000000000000000000000000000000000000000000"
                .to_string(),
            action: None,
        };
        storage
            .provider()
            .event_append("coordination", &ev)
            .expect("append lock event");

        assert!(engine
            .find_recent_expired_path_lock_any(&[], "agent-beta", Some("sess-2"), 900)
            .expect("empty candidates")
            .is_none());

        assert!(engine
            .find_recent_expired_path_lock_any(
                &["/tmp/unrelated.rs", "/tmp/shared-ws/expired_any.rs"],
                "agent-alpha",
                Some("sess-1"),
                900
            )
            .expect("same session")
            .is_none());

        let notice = engine
            .find_recent_expired_path_lock_any(
                &["/tmp/unrelated.rs", "/tmp/shared-ws/expired_any.rs"],
                "agent-beta",
                Some("sess-2"),
                900,
            )
            .expect("other session")
            .expect("should match second candidate");
        assert_eq!(notice.lock_id, "lock-any-1");
        assert_eq!(notice.holder_agent, "agent-alpha");
    }
}
