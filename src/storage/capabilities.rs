use anyhow::Result;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord};

use crate::storage::models::*;

pub(crate) fn unsupported<T>(capability: &'static str, operation: &'static str) -> Result<T> {
    Err(anyhow::anyhow!(
        "Unsupported storage capability `{}::{}`",
        capability,
        operation
    ))
}

/// 规范事件日志端口。
pub trait EventLogStore: Send + Sync {
    fn event_append(&self, _stream: &str, _event: &KernelEventRecord) -> Result<()> {
        unsupported("EventLogStore", "event_append")
    }

    fn event_get(&self, _event_id: &str) -> Result<Option<KernelEventRecord>> {
        unsupported("EventLogStore", "event_get")
    }

    fn event_query(&self, _filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
        unsupported("EventLogStore", "event_query")
    }

    fn event_prune_before(&self, _stream: &str, _before_iso: &str) -> Result<usize> {
        unsupported("EventLogStore", "event_prune_before")
    }

    fn event_replace_stream(
        &self,
        _stream: &str,
        _source_ext: &str,
        _events: &[KernelEventRecord],
    ) -> Result<usize> {
        unsupported("EventLogStore", "event_replace_stream")
    }
}

/// 双域行为审计存储端口。
pub trait AuditStore: Send + Sync {
    fn insert_audit_event(&self, _rec: &AuditEventRecord) -> Result<()> {
        unsupported("AuditStore", "insert_audit_event")
    }

    fn query_audit_events(&self, _filter: &AuditQueryFilter) -> Result<Vec<AuditEventRecord>> {
        unsupported("AuditStore", "query_audit_events")
    }

    fn audit_domain_summary(&self, _window: &str) -> Result<AuditDomainSummary> {
        unsupported("AuditStore", "audit_domain_summary")
    }

    fn prune_old_audit_events(&self, _before_iso: &str) -> Result<usize> {
        unsupported("AuditStore", "prune_old_audit_events")
    }

    fn list_all_audit_events(&self) -> Result<Vec<AuditEventRecord>> {
        unsupported("AuditStore", "list_all_audit_events")
    }

    fn replace_audit_projection(&self, _events: &[AuditEventRecord]) -> Result<()> {
        unsupported("AuditStore", "replace_audit_projection")
    }
}

pub(crate) fn lock_paths_conflict(
    left_type: &str,
    left_path: &str,
    right_type: &str,
    right_path: &str,
) -> bool {
    if !matches!(left_type, "file" | "directory") || !matches!(right_type, "file" | "directory") {
        return false;
    }
    let left = left_path.trim_end_matches('/');
    let right = right_path.trim_end_matches('/');
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return left_type != right_type;
    }
    left.starts_with(&format!("{right}/")) || right.starts_with(&format!("{left}/"))
}

/// 多 Agent 协作锁与等待队列存储端口。
pub trait CoordinationStore: Send + Sync {
    fn insert_coordination_lock(&self, lock: &CoordinationLock) -> Result<bool>;
    fn delete_coordination_lock(&self, lock_id: &str) -> Result<bool>;
    fn delete_coordination_lock_if_holder(
        &self,
        _lock_id: &str,
        _holder_agent: &str,
    ) -> Result<bool> {
        unsupported("CoordinationStore", "delete_coordination_lock_if_holder")
    }
    fn get_coordination_lock(
        &self,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<Option<CoordinationLock>>;
    fn list_coordination_locks(&self, resource_type: Option<&str>) -> Result<Vec<CoordinationLock>>;
    fn gc_expired_coordination_locks(&self) -> Result<usize>;
    fn count_expired_coordination_locks(&self) -> Result<usize> {
        unsupported("CoordinationStore", "count_expired_coordination_locks")
    }

    fn enqueue_lock_wait(&self, entry: &LockWaitEntry) -> Result<()>;
    fn list_lock_wait_queue(
        &self,
        resource_type: Option<&str>,
        resource_id: Option<&str>,
    ) -> Result<Vec<LockWaitEntry>>;
    fn pop_next_lock_waiter(
        &self,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<Option<LockWaitEntry>>;
    fn update_lock_wait_status(&self, wait_id: &str, status: &str) -> Result<bool>;
    fn gc_expired_lock_waits(&self) -> Result<usize>;
}

/// R6-2 T6-1: 记忆访问热度批量回写窄能力（仅由最终 Top-K 命中入口显式调用，
/// 使底层 FTS/Fuzzy DB 检索保持纯读，不污染非 Top-K 候选并覆盖全路径召回）。
pub trait MemoryTouchStore: Send + Sync {
    /// 批量回写最终命中记忆的 access_count / last_accessed_at（内置 1s 冷却防重计数）。
    /// 返回本次实际递增的记忆条数。
    fn touch_memories_accessed(&self, _ids: &[&str]) -> Result<usize> {
        Ok(0)
    }
}
