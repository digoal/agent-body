//! 作用域虚拟队列与双轨配额调度器（M4 · Restate VQueues + Sleep-time Compute 隔离思想）
//!
//! - 按 `(host, repo, agent_role)` 划分独立作用域；
//! - 将 `OnlineInteractive` 与 `OfflineConsolidation` 的计数器与配额上限物理隔离；
//! - 离线睡眠巩固流量 100% 打满时，绝不阻塞、延迟或拒绝在线交互请求。

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// 配额隔离作用域
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QuotaScope {
    pub host: String,
    pub repo: String,
    pub agent_role: String,
}

impl QuotaScope {
    pub fn new(
        host: impl Into<String>,
        repo: impl Into<String>,
        agent_role: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            repo: repo.into(),
            agent_role: agent_role.into(),
        }
    }
}

impl fmt::Display for QuotaScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.host, self.repo, self.agent_role)
    }
}

/// 双轨流量通道（在线交互与离线巩固物理隔离）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficTrack {
    OnlineInteractive,
    OfflineConsolidation,
}

impl fmt::Display for TrafficTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrafficTrack::OnlineInteractive => f.write_str("online_interactive"),
            TrafficTrack::OfflineConsolidation => f.write_str("offline_consolidation"),
        }
    }
}

/// 声明式作用域双轨并发配额规则
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedQuotaRule {
    pub scope: QuotaScope,
    pub max_online: usize,
    pub max_offline: usize,
}

impl ScopedQuotaRule {
    pub fn new(scope: QuotaScope, max_online: usize, max_offline: usize) -> Self {
        Self {
            scope,
            max_online,
            max_offline,
        }
    }
}

/// 配额拒绝错误
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuotaDeniedError {
    TrackSaturated {
        scope: QuotaScope,
        track: TrafficTrack,
        limit: usize,
    },
}

impl fmt::Display for QuotaDeniedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QuotaDeniedError::TrackSaturated {
                scope,
                track,
                limit,
            } => write!(
                f,
                "quota saturated for scope '{}' on track '{}' (limit={})",
                scope, track, limit
            ),
        }
    }
}

impl std::error::Error for QuotaDeniedError {}

/// 作用域实时双轨快照
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub online_in_flight: usize,
    pub offline_in_flight: usize,
    pub max_online: usize,
    pub max_offline: usize,
}

#[derive(Debug, Clone, Copy)]
struct TrackSlot {
    in_flight: usize,
    limit: usize,
}

impl TrackSlot {
    fn new(limit: usize) -> Self {
        Self {
            in_flight: 0,
            limit,
        }
    }
}

/// 线程安全作用域虚拟队列调度器（在线与离线通道各自持有独立锁与计数表，物理零共享锁竞争）
#[derive(Clone, Debug)]
pub struct VirtualQueueScheduler {
    default_max_online: usize,
    default_max_offline: usize,
    online_pools: Arc<Mutex<HashMap<QuotaScope, TrackSlot>>>,
    offline_pools: Arc<Mutex<HashMap<QuotaScope, TrackSlot>>>,
}

impl Default for VirtualQueueScheduler {
    fn default() -> Self {
        Self::with_defaults(8, 2)
    }
}

impl VirtualQueueScheduler {
    /// 使用指定规则列表创建调度器（未命中规则的作用域采用保守默认上限 8/2）
    pub fn new(rules: Vec<ScopedQuotaRule>) -> Self {
        Self::from_rules_with_defaults(rules, 8, 2)
    }

    /// 仅指定默认双轨上限创建调度器
    pub fn with_defaults(default_max_online: usize, default_max_offline: usize) -> Self {
        Self::from_rules_with_defaults(Vec::new(), default_max_online, default_max_offline)
    }

    /// 使用指定规则与默认双轨上限创建调度器
    pub fn from_rules_with_defaults(
        rules: Vec<ScopedQuotaRule>,
        default_max_online: usize,
        default_max_offline: usize,
    ) -> Self {
        let mut online = HashMap::with_capacity(rules.len());
        let mut offline = HashMap::with_capacity(rules.len());
        for rule in rules {
            online.insert(rule.scope.clone(), TrackSlot::new(rule.max_online));
            offline.insert(rule.scope, TrackSlot::new(rule.max_offline));
        }
        Self {
            default_max_online,
            default_max_offline,
            online_pools: Arc::new(Mutex::new(online)),
            offline_pools: Arc::new(Mutex::new(offline)),
        }
    }

    fn pools_for(
        &self,
        track: TrafficTrack,
    ) -> (&Arc<Mutex<HashMap<QuotaScope, TrackSlot>>>, usize) {
        match track {
            TrafficTrack::OnlineInteractive => (&self.online_pools, self.default_max_online),
            TrafficTrack::OfflineConsolidation => (&self.offline_pools, self.default_max_offline),
        }
    }

    /// 动态更新或注册作用域配额规则（不影响已有在途计数）
    pub fn set_rule(&self, rule: ScopedQuotaRule) {
        let mut online_guard = self
            .online_pools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match online_guard.get_mut(&rule.scope) {
            Some(slot) => slot.limit = rule.max_online,
            None => {
                online_guard.insert(rule.scope.clone(), TrackSlot::new(rule.max_online));
            }
        }
        drop(online_guard);

        let mut offline_guard = self
            .offline_pools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match offline_guard.get_mut(&rule.scope) {
            Some(slot) => slot.limit = rule.max_offline,
            None => {
                offline_guard.insert(rule.scope, TrackSlot::new(rule.max_offline));
            }
        }
    }

    /// 非阻塞申请指定作用域与通道的 RAII 许可；仅访问对应轨道独立锁表
    pub fn try_acquire(
        &self,
        scope: &QuotaScope,
        track: TrafficTrack,
    ) -> Result<QuotaPermit, QuotaDeniedError> {
        let (pools, default_limit) = self.pools_for(track);
        let mut guard = pools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = guard.get_mut(scope) {
            if slot.in_flight >= slot.limit {
                return Err(QuotaDeniedError::TrackSaturated {
                    scope: scope.clone(),
                    track,
                    limit: slot.limit,
                });
            }
            slot.in_flight += 1;
            return Ok(QuotaPermit {
                pools: Arc::clone(pools),
                scope: scope.clone(),
                track,
                released: false,
            });
        }

        if guard.len() > 1024 {
            guard.retain(|_, s| !(s.in_flight == 0 && s.limit == default_limit));
        }
        if default_limit == 0 {
            guard.insert(scope.clone(), TrackSlot::new(0));
            return Err(QuotaDeniedError::TrackSaturated {
                scope: scope.clone(),
                track,
                limit: 0,
            });
        }
        let mut slot = TrackSlot::new(default_limit);
        slot.in_flight = 1;
        guard.insert(scope.clone(), slot);

        Ok(QuotaPermit {
            pools: Arc::clone(pools),
            scope: scope.clone(),
            track,
            released: false,
        })
    }

    /// 读取指定作用域当前双轨并发快照
    pub fn snapshot(&self, scope: &QuotaScope) -> QuotaSnapshot {
        let (online_in_flight, max_online) = {
            let guard = self
                .online_pools
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match guard.get(scope) {
                Some(slot) => (slot.in_flight, slot.limit),
                None => (0, self.default_max_online),
            }
        };
        let (offline_in_flight, max_offline) = {
            let guard = self
                .offline_pools
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match guard.get(scope) {
                Some(slot) => (slot.in_flight, slot.limit),
                None => (0, self.default_max_offline),
            }
        };
        QuotaSnapshot {
            online_in_flight,
            offline_in_flight,
            max_online,
            max_offline,
        }
    }
}

/// RAII 并发许可；离开作用域时自动归还对应轨道计数
#[derive(Debug)]
pub struct QuotaPermit {
    pools: Arc<Mutex<HashMap<QuotaScope, TrackSlot>>>,
    scope: QuotaScope,
    track: TrafficTrack,
    released: bool,
}

impl QuotaPermit {
    pub fn scope(&self) -> &QuotaScope {
        &self.scope
    }

    pub fn track(&self) -> TrafficTrack {
        self.track
    }
}

impl Drop for QuotaPermit {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let mut guard = self
            .pools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = guard.get_mut(&self.scope) {
            slot.in_flight = slot.in_flight.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_saturation_never_blocks_online_interactive() {
        let scope = QuotaScope::new("host-a", "agent-body", "coder");
        let scheduler = VirtualQueueScheduler::new(vec![ScopedQuotaRule::new(scope.clone(), 4, 2)]);

        let off1 = scheduler
            .try_acquire(&scope, TrafficTrack::OfflineConsolidation)
            .expect("off1");
        let off2 = scheduler
            .try_acquire(&scope, TrafficTrack::OfflineConsolidation)
            .expect("off2");
        let off_err = scheduler
            .try_acquire(&scope, TrafficTrack::OfflineConsolidation)
            .expect_err("offline must saturate at 2");
        assert!(matches!(
            off_err,
            QuotaDeniedError::TrackSaturated {
                track: TrafficTrack::OfflineConsolidation,
                limit: 2,
                ..
            }
        ));

        let on_permits: Vec<QuotaPermit> = (0..4)
            .map(|_| {
                scheduler
                    .try_acquire(&scope, TrafficTrack::OnlineInteractive)
                    .expect("online unaffected by offline saturation")
            })
            .collect();
        let snap = scheduler.snapshot(&scope);
        assert_eq!(snap.offline_in_flight, 2);
        assert_eq!(snap.online_in_flight, 4);

        drop(off1);
        drop(off2);
        drop(on_permits);
        let snap_after = scheduler.snapshot(&scope);
        assert_eq!(snap_after.offline_in_flight, 0);
        assert_eq!(snap_after.online_in_flight, 0);
    }

    #[test]
    fn scopes_are_isolated_from_each_other() {
        let s1 = QuotaScope::new("host-a", "repo-1", "worker");
        let s2 = QuotaScope::new("host-b", "repo-1", "worker");
        let scheduler = VirtualQueueScheduler::with_defaults(1, 1);

        let _p1 = scheduler
            .try_acquire(&s1, TrafficTrack::OnlineInteractive)
            .expect("s1 online");
        assert!(scheduler
            .try_acquire(&s1, TrafficTrack::OnlineInteractive)
            .is_err());
        let _p2 = scheduler
            .try_acquire(&s2, TrafficTrack::OnlineInteractive)
            .expect("s2 isolated from s1");
    }

    #[test]
    fn cold_path_zero_default_limit_rejects_and_keeps_zero_in_flight() {
        let scope = QuotaScope::new("host-z", "repo-z", "worker");
        let scheduler = VirtualQueueScheduler::with_defaults(0, 0);

        let err = scheduler
            .try_acquire(&scope, TrafficTrack::OnlineInteractive)
            .expect_err("zero default limit must reject on cold path");
        assert!(matches!(
            err,
            QuotaDeniedError::TrackSaturated {
                track: TrafficTrack::OnlineInteractive,
                limit: 0,
                ..
            }
        ));
        let snap = scheduler.snapshot(&scope);
        assert_eq!(snap.online_in_flight, 0);
        assert_eq!(snap.max_online, 0);
    }
}
