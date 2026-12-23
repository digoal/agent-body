use anyhow::Result;
use chrono::{Duration, Utc};
use uuid::Uuid;

use super::{
    events, CoordinationEngine, DeadlockDetector, DeadlockReport, LockRegistry, LockRequest,
    LockResult, ResourceType,
};
use crate::storage::LockWaitEntry;

impl CoordinationEngine {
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
    pub(super) fn notify_next_waiter(&self, resource_type: &str, resource_id: &str) {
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
