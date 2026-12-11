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

/// 从锁 metadata 中提取 `session_id`（不存在或为空返回 `None`）
pub(crate) fn extract_lock_session_id(meta: Option<&serde_json::Value>) -> Option<&str> {
    meta.and_then(|v| v.get("session_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 判断两把锁是否属于同一个逻辑所有者（同 `holder_agent` 且会话一致或均未声明会话）。
///
/// 当同一工作区开启多个独立会话时，若两者持有不同 `session_id`，即使 `holder_agent`
/// 同名也不视为同一所有者，避免互相覆盖或越权释放。
pub(crate) fn lock_same_owner(
    holder_a: &str,
    meta_a: Option<&serde_json::Value>,
    holder_b: &str,
    meta_b: Option<&serde_json::Value>,
) -> bool {
    if holder_a != holder_b {
        return false;
    }
    match (extract_lock_session_id(meta_a), extract_lock_session_id(meta_b)) {
        (Some(sa), Some(sb)) => sa == sb,
        (None, None) => true,
        _ => false,
    }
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
    fn update_coordination_lock_metadata(
        &self,
        _lock_id: &str,
        _metadata: &serde_json::Value,
    ) -> Result<bool> {
        Ok(false)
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
    /// 跨进程持久单调递增分配 fencing_token（消除进程级静态原子计数器重启回退风险）
    fn next_fencing_token(&self) -> Result<u64> {
        unsupported("CoordinationStore", "next_fencing_token")
    }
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

/// R6-3 Slice 1: 记忆治理与下推查询窄能力（按 ID 精准读取与隔离态 SQL 下推列表，
/// 消除 update_trust / list_quarantined 对 list_all_memories(100_000) 的全表扫描）。
pub trait MemoryGovernanceStore: Send + Sync {
    /// 按 ID 精确读取单条记忆记录，不存在则返回 Ok(None)。
    fn get_memory_by_id(&self, _id: &str) -> Result<Option<MemoryRecord>> {
        Ok(None)
    }

    /// SQL 下推列出处于隔离态的活跃记忆（status = 'active' 且 trust_level 非 medium/high 或 contradiction_refs 非空），
    /// 支持可选关键字模糊过滤（id / content / summary / tags）与 limit 截断。
    fn list_quarantined_memories(
        &self,
        _limit: usize,
        _query: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        Ok(Vec::new())
    }
}

/// R6-2 T4: Benchmark 运行记录与效能总账存储窄能力。
pub trait BenchmarkStore: Send + Sync {
    fn insert_benchmark_run(&self, _run: &BenchmarkRunRecord) -> Result<()> {
        unsupported("BenchmarkStore", "insert_benchmark_run")
    }
    fn get_benchmark_run(&self, _run_id: &str) -> Result<Option<BenchmarkRunRecord>> {
        unsupported("BenchmarkStore", "get_benchmark_run")
    }
    fn list_benchmark_runs(&self, _limit: usize) -> Result<Vec<BenchmarkRunRecord>> {
        unsupported("BenchmarkStore", "list_benchmark_runs")
    }
    fn list_all_benchmark_runs(&self, limit: usize) -> Result<Vec<BenchmarkRunRecord>> {
        self.list_benchmark_runs(limit)
    }
    fn delete_benchmark_run(&self, _run_id: &str) -> Result<bool> {
        unsupported("BenchmarkStore", "delete_benchmark_run")
    }
    fn insert_effectiveness_event(&self, _event: &EffectivenessLedgerRecord) -> Result<()> {
        unsupported("BenchmarkStore", "insert_effectiveness_event")
    }
    fn query_effectiveness_ledger(
        &self,
        _window: &str,
        _tool_filter: Option<&str>,
        _limit: usize,
    ) -> Result<EffectivenessSummary> {
        unsupported("BenchmarkStore", "query_effectiveness_ledger")
    }
    fn delete_bench_sandbox_records(&self) -> Result<usize> {
        unsupported("BenchmarkStore", "delete_bench_sandbox_records")
    }
}

/// R6-2 T4: Mesh Protocol v1.0 联邦对话与沙盒文件投递存储窄能力。
pub trait MeshStore: Send + Sync {
    fn insert_mesh_dialogue(&self, _rec: &MeshDialogueRecord) -> Result<()> {
        unsupported("MeshStore", "insert_mesh_dialogue")
    }
    fn list_mesh_dialogues(&self, _limit: usize) -> Result<Vec<MeshDialogueRecord>> {
        unsupported("MeshStore", "list_mesh_dialogues")
    }
    fn update_mesh_dialogue_status(&self, _dialogue_id: &str, _status: &str) -> Result<bool> {
        unsupported("MeshStore", "update_mesh_dialogue_status")
    }
    fn insert_mesh_transfer(&self, _rec: &MeshTransferRecord) -> Result<()> {
        unsupported("MeshStore", "insert_mesh_transfer")
    }
    fn list_mesh_transfers(&self, _limit: usize) -> Result<Vec<MeshTransferRecord>> {
        unsupported("MeshStore", "list_mesh_transfers")
    }
    fn update_mesh_transfer_status(
        &self,
        _transfer_id: &str,
        _status: &str,
        _accepted_path: Option<&str>,
    ) -> Result<bool> {
        unsupported("MeshStore", "update_mesh_transfer_status")
    }
}

/// R6-2 T4: Agent 本体跨大脑接力胶囊（Continuity Capsules）存储窄能力。
pub trait ContinuityStore: Send + Sync {
    fn insert_body_checkpoint(&self, _rec: &BodyCheckpointRecord) -> Result<()> {
        unsupported("ContinuityStore", "insert_body_checkpoint")
    }
    fn get_latest_active_body_checkpoint(
        &self,
        _body_id: &str,
    ) -> Result<Option<BodyCheckpointRecord>> {
        unsupported("ContinuityStore", "get_latest_active_body_checkpoint")
    }
    fn get_latest_body_checkpoint_for_workspace(
        &self,
        _body_id: &str,
        _workspace_root: &str,
        _status: &str,
    ) -> Result<Option<BodyCheckpointRecord>> {
        Ok(None)
    }
    fn list_body_checkpoints(
        &self,
        _status_filter: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<BodyCheckpointRecord>> {
        unsupported("ContinuityStore", "list_body_checkpoints")
    }
    fn mark_body_checkpoint_resumed(
        &self,
        _checkpoint_id: &str,
        _by_brain: &str,
        _resumed_at: &str,
    ) -> Result<bool> {
        unsupported("ContinuityStore", "mark_body_checkpoint_resumed")
    }
}

/// N 元双时态可演化超图存储窄能力 (`fact_frames` / `fact_frame_roles` / `graph_merge_lineage` / `graph_neg_cache`)
pub trait FactFrameStore: Send + Sync {
    fn upsert_fact_frame(&self, _frame: &FactFrameRecord) -> Result<()> {
        unsupported("FactFrameStore", "upsert_fact_frame")
    }
    fn get_fact_frame(&self, _frame_id: &str) -> Result<Option<FactFrameRecord>> {
        unsupported("FactFrameStore", "get_fact_frame")
    }
    fn find_active_frame_by_identity(
        &self,
        _identity_key: &str,
    ) -> Result<Option<FactFrameRecord>> {
        unsupported("FactFrameStore", "find_active_frame_by_identity")
    }
    fn query_fact_frames(&self, _filter: &FrameQueryFilter) -> Result<Vec<FactFrameRecord>> {
        unsupported("FactFrameStore", "query_fact_frames")
    }
    fn list_all_fact_frames(&self, _limit: usize) -> Result<Vec<FactFrameRecord>> {
        unsupported("FactFrameStore", "list_all_fact_frames")
    }
    fn supersede_fact_frame(
        &self,
        _old_frame_id: &str,
        _new_frame_id: &str,
        _valid_until: &str,
    ) -> Result<bool> {
        unsupported("FactFrameStore", "supersede_fact_frame")
    }
    fn record_fact_frame_feedback(
        &self,
        _frame_id: &str,
        _hit_delta: i64,
        _miss_delta: i64,
        _salience_weight: f32,
        _status: Option<&str>,
    ) -> Result<bool> {
        unsupported("FactFrameStore", "record_fact_frame_feedback")
    }
    fn count_entity_frame_degree(&self, _entity_id: &str) -> Result<i64> {
        unsupported("FactFrameStore", "count_entity_frame_degree")
    }
    fn insert_graph_merge_lineage(&self, _record: &GraphMergeLineageRecord) -> Result<()> {
        unsupported("FactFrameStore", "insert_graph_merge_lineage")
    }
    fn list_graph_merge_lineage(&self, _limit: usize) -> Result<Vec<GraphMergeLineageRecord>> {
        unsupported("FactFrameStore", "list_graph_merge_lineage")
    }
    fn revert_graph_merge_lineage(
        &self,
        _merge_id: &str,
        _reverted_at: &str,
        _reason: &str,
    ) -> Result<bool> {
        unsupported("FactFrameStore", "revert_graph_merge_lineage")
    }
    fn redirect_frame_roles_entity(
        &self,
        _from_entity_id: &str,
        _to_entity_id: &str,
    ) -> Result<Vec<String>> {
        unsupported("FactFrameStore", "redirect_frame_roles_entity")
    }
    fn restore_frame_roles_entity(
        &self,
        _frame_ids: &[String],
        _from_entity_id: &str,
        _to_entity_id: &str,
    ) -> Result<usize> {
        unsupported("FactFrameStore", "restore_frame_roles_entity")
    }
    fn upsert_graph_neg_cache(&self, _record: &GraphNegCacheRecord) -> Result<()> {
        unsupported("FactFrameStore", "upsert_graph_neg_cache")
    }
    fn has_graph_neg_cache(
        &self,
        _pair_hash: &str,
        _rule_kind: &str,
        _now_iso: &str,
    ) -> Result<bool> {
        unsupported("FactFrameStore", "has_graph_neg_cache")
    }
    fn list_graph_neg_cache(&self, _limit: usize) -> Result<Vec<GraphNegCacheRecord>> {
        unsupported("FactFrameStore", "list_graph_neg_cache")
    }
}

/// 资产库全量真实体征计数（消除 list_assets(2000) 截断失真）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssetVitalsStats {
    pub total_assets: usize,
    pub assets_with_description: usize,
}

/// 事实图谱全量真实体征计数（消除 2000/4000 采样截断失真）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FactGraphCounts {
    pub total_nodes: usize,
    pub total_edges: usize,
    pub project_nodes: usize,
    pub connected_project_nodes: usize,
}

/// 稳态体征精确聚合统计能力（独立窄 trait，不扩大 StorageProvider 核心 66 方法契约）
pub trait VitalsStatsStore: Send + Sync {
    fn asset_vitals_stats(&self) -> Result<AssetVitalsStats> {
        unsupported("VitalsStatsStore", "asset_vitals_stats")
    }

    fn fact_graph_counts(&self) -> Result<FactGraphCounts> {
        unsupported("VitalsStatsStore", "fact_graph_counts")
    }
}

/// 按来源会话隔离检索变更流水（Issue 14，独立窄 trait，不扩大 StorageProvider 核心 66 方法契约）
pub trait SessionChangesStore: Send + Sync {
    fn list_changes_by_session(&self, _session_id: &str, _limit: usize) -> Result<Vec<ChangeRecord>> {
        unsupported("SessionChangesStore", "list_changes_by_session")
    }

    fn list_changes_before(&self, _before_iso: &str, _limit: usize) -> Result<Vec<ChangeRecord>> {
        unsupported("SessionChangesStore", "list_changes_before")
    }

    fn prune_old_changes(&self, _before_iso: &str) -> Result<usize> {
        unsupported("SessionChangesStore", "prune_old_changes")
    }
}
