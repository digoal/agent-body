//! Beads 风格无冲突哈希短 ID 与原子任务认领注册表（M4 · 零新表 · 严格 Fencing Token 防脑裂）

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};

use crate::benchmark::provenance::sha256_hex;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

/// `kernel_event_log` 中任务认领事件的规范流名称
pub const TASK_CLAIM_EVENT_STREAM: &str = "task_claim";

/// 基于规范化字段 SHA-256 生成抗碰撞短哈希任务 ID（格式：`ab-<8-hex>`）
pub fn generate_short_task_id(
    namespace: &str,
    title: &str,
    creator: &str,
    entropy: &str,
) -> String {
    let mut hasher = Sha256::new();
    for field in [namespace, title, creator, entropy] {
        let bytes = field.as_bytes();
        hasher.update((bytes.len() as u64).to_be_bytes());
        hasher.update(bytes);
    }
    let digest = hasher.finalize();
    let hex_prefix: String = digest
        .iter()
        .take(4)
        .map(|b| format!("{:02x}", b))
        .collect();
    format!("ab-{}", hex_prefix)
}

/// 活跃任务认领记录
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskClaim {
    pub task_id: String,
    pub agent_id: String,
    pub fencing_token: u64,
    pub claimed_at: String,
}

/// 原子任务认领错误
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClaimError {
    AlreadyClaimed {
        task_id: String,
        holder: String,
        holder_token: u64,
    },
    StaleFencingToken {
        task_id: String,
        provided: u64,
        current: u64,
    },
    NotFound {
        task_id: String,
    },
    NotHolder {
        task_id: String,
        holder: String,
        caller: String,
    },
    InvalidInput {
        reason: String,
    },
}

impl fmt::Display for ClaimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClaimError::AlreadyClaimed {
                task_id,
                holder,
                holder_token,
            } => write!(
                f,
                "task '{}' already claimed by '{}' (token={})",
                task_id, holder, holder_token
            ),
            ClaimError::StaleFencingToken {
                task_id,
                provided,
                current,
            } => write!(
                f,
                "stale fencing token {} for task '{}' (current={})",
                provided, task_id, current
            ),
            ClaimError::NotFound { task_id } => {
                write!(f, "no active claim found for task '{}'", task_id)
            }
            ClaimError::NotHolder {
                task_id,
                holder,
                caller,
            } => write!(
                f,
                "agent '{}' is not holder of task '{}' (holder='{}')",
                caller, task_id, holder
            ),
            ClaimError::InvalidInput { reason } => {
                write!(f, "invalid claim input: {}", reason)
            }
        }
    }
}

impl std::error::Error for ClaimError {}

#[derive(Debug, Default)]
struct RegistryState {
    active: HashMap<String, TaskClaim>,
    highest_token: HashMap<String, u64>,
}

/// 线程安全原子任务认领注册表（拒绝双认领与过期 fencing token，零脑裂，零新数据库表）
/// - `new()`：纯内存模式（零 I/O 延迟，适用于压测与瞬态调度）；
/// - `open_persistent(storage)`：复用既有 `kernel_event_log` (`stream = "task_claim"`) 持久化与重启回放，保证跨进程重启 Fencing Token 严格单调递增。
#[derive(Clone, Default)]
pub struct AtomicTaskClaimRegistry {
    state: Arc<Mutex<RegistryState>>,
    storage: Option<Arc<Storage>>,
}

impl fmt::Debug for AtomicTaskClaimRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f.debug_struct("AtomicTaskClaimRegistry")
            .field("active_count", &guard.active.len())
            .field("persistent", &self.storage.is_some())
            .finish()
    }
}

impl AtomicTaskClaimRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 打开持久化任务认领注册表：从既有 `kernel_event_log` 的 `"task_claim"` 流按 `epoch_seq ASC` 重放活跃租约与单调 `highest_token`。
    pub fn open_persistent(storage: Arc<Storage>) -> Result<Self> {
        let events = storage
            .provider()
            .event_query(&EventQueryFilter {
                stream: Some(TASK_CLAIM_EVENT_STREAM.to_string()),
                limit: 100_000,
                ..Default::default()
            })
            .unwrap_or_else(|err| {
                eprintln!("[TaskClaim][WARN] 回放 task_claim 事件流失败，降级为空状态: {}", err);
                Vec::new()
            });

        let mut state = RegistryState::default();
        for ev in events {
            let Some(task_id) = ev
                .payload
                .get("task_id")
                .and_then(|v| v.as_str())
                .or(ev.entity_id.as_deref())
                .map(str::to_string)
            else {
                continue;
            };
            if ev.event_type == "task_claim.conflict" {
                continue;
            }
            let fencing_token = ev
                .payload
                .get("fencing_token")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if fencing_token == 0 {
                continue;
            }
            match ev.event_type.as_str() {
                "task_claim.claimed" | "task_claim.renewed" => {
                    let entry = state.highest_token.entry(task_id.clone()).or_insert(0);
                    if fencing_token > *entry {
                        *entry = fencing_token;
                    }
                    let agent_id = ev
                        .payload
                        .get("agent_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if agent_id.is_empty() {
                        continue;
                    }
                    let claimed_at = ev
                        .payload
                        .get("claimed_at")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&ev.occurred_at)
                        .to_string();
                    state.active.insert(
                        task_id.clone(),
                        TaskClaim {
                            task_id,
                            agent_id,
                            fencing_token,
                            claimed_at,
                        },
                    );
                }
                "task_claim.released" => {
                    let entry = state.highest_token.entry(task_id.clone()).or_insert(0);
                    if fencing_token > *entry {
                        *entry = fencing_token;
                    }
                    if let Some(existing) = state.active.get(&task_id) {
                        if existing.fencing_token == fencing_token {
                            state.active.remove(&task_id);
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(Self {
            state: Arc::new(Mutex::new(state)),
            storage: Some(storage),
        })
    }

    fn persist_event_best_effort(&self, event_type: &str, claim: &TaskClaim) {
        let Some(ref storage) = self.storage else {
            return;
        };
        let payload = serde_json::json!({
            "task_id": claim.task_id,
            "agent_id": claim.agent_id,
            "fencing_token": claim.fencing_token,
            "claimed_at": claim.claimed_at,
        });
        let payload_str = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        let event = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!(
                "task_claim:{}:{}:{}",
                event_type,
                claim.task_id,
                uuid::Uuid::new_v4()
            ),
            stream: TASK_CLAIM_EVENT_STREAM.to_string(),
            event_type: event_type.to_string(),
            source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
            entity_id: Some(claim.task_id.clone()),
            occurred_at: Utc::now().to_rfc3339(),
            payload,
            evidence_sha256: sha256_hex(&payload_str),
            action: None,
        };
        if let Err(err) = storage
            .provider()
            .event_append(TASK_CLAIM_EVENT_STREAM, &event)
        {
            eprintln!(
                "[TaskClaim][WARN] 写入规范事件 {} (task={}) 失败: {}",
                event_type, claim.task_id, err
            );
        }
    }

    fn persist_conflict_event_best_effort(&self, task_id: &str, agent_id: &str, fencing_token: u64, reason: &str) {
        let Some(ref storage) = self.storage else {
            return;
        };
        let payload = serde_json::json!({
            "task_id": task_id,
            "agent_id": agent_id,
            "fencing_token": fencing_token,
            "rejected": true,
            "reason": reason,
        });
        let payload_str = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        let event = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("task_claim:conflict:{}:{}", task_id, uuid::Uuid::new_v4()),
            stream: TASK_CLAIM_EVENT_STREAM.to_string(),
            event_type: "task_claim.conflict".to_string(),
            source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
            entity_id: Some(task_id.to_string()),
            occurred_at: Utc::now().to_rfc3339(),
            payload,
            evidence_sha256: sha256_hex(&payload_str),
            action: None,
        };
        if let Err(err) = storage
            .provider()
            .event_append(TASK_CLAIM_EVENT_STREAM, &event)
        {
            eprintln!(
                "[TaskClaim][WARN] 写入冲突事件 (task={}) 失败: {}",
                task_id, err
            );
        }
    }

    fn record_telemetry_best_effort(&self, action_kind: &str, outcome: &str, detail: &str) {
        let Some(ref storage) = self.storage else {
            return;
        };
        crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort(
            storage,
            "task_claim",
            "coordination",
            "task_claim",
            action_kind,
            outcome,
            detail,
        );
    }

    fn validate_inputs(
        task_id: &str,
        agent_id: &str,
        fencing_token: u64,
    ) -> Result<(), ClaimError> {
        if task_id.trim().is_empty() {
            return Err(ClaimError::InvalidInput {
                reason: "task_id must not be empty".to_string(),
            });
        }
        if agent_id.trim().is_empty() {
            return Err(ClaimError::InvalidInput {
                reason: "agent_id must not be empty".to_string(),
            });
        }
        if fencing_token == 0 {
            return Err(ClaimError::InvalidInput {
                reason: "fencing_token must be >= 1".to_string(),
            });
        }
        Ok(())
    }

    /// 原子认领任务；若已被认领或携带陈旧/重复 fencing token 则立即拒绝
    pub fn claim(
        &self,
        task_id: &str,
        agent_id: &str,
        fencing_token: u64,
    ) -> Result<TaskClaim, ClaimError> {
        Self::validate_inputs(task_id, agent_id, fencing_token)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(existing) = guard.active.get(task_id) {
            let err = ClaimError::AlreadyClaimed {
                task_id: task_id.to_string(),
                holder: existing.agent_id.clone(),
                holder_token: existing.fencing_token,
            };
            drop(guard);
            self.persist_conflict_event_best_effort(task_id, agent_id, fencing_token, "already_claimed");
            self.record_telemetry_best_effort("claim_conflict", "conflict_rejected", &format!("task={task_id};reason=already_claimed"));
            return Err(err);
        }
        if let Some(&highest) = guard.highest_token.get(task_id) {
            if fencing_token <= highest {
                let err = ClaimError::StaleFencingToken {
                    task_id: task_id.to_string(),
                    provided: fencing_token,
                    current: highest,
                };
                drop(guard);
                self.persist_conflict_event_best_effort(task_id, agent_id, fencing_token, "stale_token");
                self.record_telemetry_best_effort("claim_conflict", "conflict_rejected", &format!("task={task_id};reason=stale_token"));
                return Err(err);
            }
        }

        let claim = TaskClaim {
            task_id: task_id.to_string(),
            agent_id: agent_id.to_string(),
            fencing_token,
            claimed_at: Utc::now().to_rfc3339(),
        };
        guard
            .highest_token
            .insert(task_id.to_string(), fencing_token);
        guard.active.insert(task_id.to_string(), claim.clone());
        drop(guard);
        self.persist_event_best_effort("task_claim.claimed", &claim);
        self.record_telemetry_best_effort("claim", "claimed", &format!("task={task_id};token={fencing_token}"));
        Ok(claim)
    }

    /// 续租：仅当前持有者可用 `== current` 的 fencing token 续租（不匹配则返回 StaleFencingToken）
    pub fn renew(
        &self,
        task_id: &str,
        agent_id: &str,
        fencing_token: u64,
    ) -> Result<TaskClaim, ClaimError> {
        Self::validate_inputs(task_id, agent_id, fencing_token)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let Some(existing) = guard.active.get(task_id).cloned() else {
            return Err(ClaimError::NotFound {
                task_id: task_id.to_string(),
            });
        };
        if fencing_token < existing.fencing_token {
            return Err(ClaimError::StaleFencingToken {
                task_id: task_id.to_string(),
                provided: fencing_token,
                current: existing.fencing_token,
            });
        }
        if existing.agent_id != agent_id {
            return Err(ClaimError::NotHolder {
                task_id: task_id.to_string(),
                holder: existing.agent_id,
                caller: agent_id.to_string(),
            });
        }
        if fencing_token != existing.fencing_token {
            return Err(ClaimError::StaleFencingToken {
                task_id: task_id.to_string(),
                provided: fencing_token,
                current: existing.fencing_token,
            });
        }

        let updated = TaskClaim {
            claimed_at: Utc::now().to_rfc3339(),
            ..existing
        };
        guard.active.insert(task_id.to_string(), updated.clone());
        drop(guard);
        self.persist_event_best_effort("task_claim.renewed", &updated);
        self.record_telemetry_best_effort("renew", "ok", &format!("task={task_id};token={fencing_token}"));
        Ok(updated)
    }

    /// 释放认领：必须由当前持有者且携带精确 fencing token 释放
    pub fn release(
        &self,
        task_id: &str,
        agent_id: &str,
        fencing_token: u64,
    ) -> Result<TaskClaim, ClaimError> {
        Self::validate_inputs(task_id, agent_id, fencing_token)?;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let Some(existing) = guard.active.get(task_id) else {
            return Err(ClaimError::NotFound {
                task_id: task_id.to_string(),
            });
        };
        if existing.agent_id != agent_id {
            let err = ClaimError::NotHolder {
                task_id: task_id.to_string(),
                holder: existing.agent_id.clone(),
                caller: agent_id.to_string(),
            };
            drop(guard);
            self.record_telemetry_best_effort("release_conflict", "conflict_rejected", &format!("task={task_id};reason=not_holder"));
            return Err(err);
        }
        if fencing_token != existing.fencing_token {
            let err = ClaimError::StaleFencingToken {
                task_id: task_id.to_string(),
                provided: fencing_token,
                current: existing.fencing_token,
            };
            drop(guard);
            self.record_telemetry_best_effort("release_conflict", "conflict_rejected", &format!("task={task_id};reason=stale_token"));
            return Err(err);
        }
        match guard.active.remove(task_id) {
            Some(removed) => {
                drop(guard);
                self.persist_event_best_effort("task_claim.released", &removed);
                self.record_telemetry_best_effort("release", "released", &format!("task={task_id};token={fencing_token}"));
                Ok(removed)
            }
            None => Err(ClaimError::NotFound {
                task_id: task_id.to_string(),
            }),
        }
    }

    /// 查询当前活跃认领记录
    pub fn get(&self, task_id: &str) -> Option<TaskClaim> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.active.get(task_id).cloned()
    }

    /// 列出全部活跃认领记录
    pub fn list_active(&self) -> Vec<TaskClaim> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.active.values().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn short_hash_ids_are_deterministic_and_unique_across_entropy() {
        let id1 = generate_short_task_id("host-a", "refactor pdp", "agent-1", "nonce-1");
        let id1_dup = generate_short_task_id("host-a", "refactor pdp", "agent-1", "nonce-1");
        assert_eq!(id1, id1_dup);
        assert!(id1.starts_with("ab-"));
        assert_eq!(id1.len(), 11);

        let mut seen = HashSet::new();
        for i in 0..200 {
            let id = generate_short_task_id("host-a", "task", "agent-1", &format!("e-{}", i));
            assert!(seen.insert(id), "collision detected at {}", i);
        }
    }

    #[test]
    fn claim_renew_release_enforces_holder_and_monotonic_fencing() {
        let reg = AtomicTaskClaimRegistry::new();
        let tid = generate_short_task_id("ns", "build", "agent-a", "1");

        let c1 = reg.claim(&tid, "agent-a", 1).expect("first claim");
        assert_eq!(c1.fencing_token, 1);

        let dup = reg.claim(&tid, "agent-b", 2).expect_err("double claim denied");
        assert!(matches!(dup, ClaimError::AlreadyClaimed { .. }));

        let bad_holder = reg.release(&tid, "agent-b", 1).expect_err("wrong holder");
        assert!(matches!(bad_holder, ClaimError::NotHolder { .. }));

        let bad_tok = reg.renew(&tid, "agent-a", 2).expect_err("mismatched token");
        assert!(matches!(bad_tok, ClaimError::StaleFencingToken { .. }));

        assert!(reg.renew(&tid, "agent-a", 1).is_ok());
        assert!(reg.release(&tid, "agent-a", 1).is_ok());
        assert!(reg.get(&tid).is_none());

        let stale = reg.claim(&tid, "agent-b", 1).expect_err("stale token reuse");
        assert!(matches!(
            stale,
            ClaimError::StaleFencingToken {
                provided: 1,
                current: 1,
                ..
            }
        ));

        let c2 = reg.claim(&tid, "agent-b", 2).expect("higher token succeeds");
        assert_eq!(c2.agent_id, "agent-b");
        assert_eq!(c2.fencing_token, 2);
    }

    #[test]
    fn test_persistent_task_claim_survives_restart_and_preserves_monotonic_fencing_token() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("body.db");
        let tid = generate_short_task_id("ns", "persist", "agent-a", "restart-1");

        // Phase 1: claim and renew, then drop registry
        {
            let storage = Arc::new(Storage::open(&db_path).expect("open db"));
            let reg = AtomicTaskClaimRegistry::open_persistent(storage).expect("open persistent");
            let c1 = reg.claim(&tid, "agent-a", 1).expect("claim 1");
            assert_eq!(c1.fencing_token, 1);
            let r1 = reg.renew(&tid, "agent-a", 1).expect("renew 1");
            assert_eq!(r1.agent_id, "agent-a");
        }

        // Phase 2: reopen and verify active lease persists & competing claim rejected
        {
            let storage = Arc::new(Storage::open(&db_path).expect("reopen db"));
            let reg = AtomicTaskClaimRegistry::open_persistent(storage).expect("reopen persistent");
            let active = reg.get(&tid).expect("lease must survive restart");
            assert_eq!(active.agent_id, "agent-a");
            assert_eq!(active.fencing_token, 1);

            let dup = reg.claim(&tid, "agent-b", 2).expect_err("competing claim rejected");
            assert!(matches!(dup, ClaimError::AlreadyClaimed { .. }));

            reg.release(&tid, "agent-a", 1).expect("release 1");
        }

        // Phase 3: reopen after release and verify fencing token stays strictly monotonic
        {
            let storage = Arc::new(Storage::open(&db_path).expect("reopen db 3"));
            let reg = AtomicTaskClaimRegistry::open_persistent(storage.clone()).expect("reopen persistent 3");
            assert!(reg.get(&tid).is_none());

            let stale = reg.claim(&tid, "agent-b", 1).expect_err("stale token must stay rejected");
            assert!(matches!(
                stale,
                ClaimError::StaleFencingToken {
                    provided: 1,
                    current: 1,
                    ..
                }
            ));

            let c2 = reg.claim(&tid, "agent-b", 2).expect("token 2 succeeds");
            assert_eq!(c2.fencing_token, 2);
            assert_eq!(c2.agent_id, "agent-b");

            let tc_stream = storage
                .provider()
                .event_query(&EventQueryFilter {
                    stream: Some(TASK_CLAIM_EVENT_STREAM.to_string()),
                    limit: 50,
                    ..Default::default()
                })
                .expect("query task_claim stream");
            assert!(tc_stream.iter().any(|e| e.event_type == "task_claim.conflict"
                && e.payload.get("rejected").and_then(|v| v.as_bool()) == Some(true)));

            let ht = crate::hooks::telemetry_sink::load_recent_hook_telemetry_events(
                &storage,
                Some("task_claim"),
                None,
                50,
            );
            assert!(ht.iter().any(|e| e.event.outcome == "claimed"));
            assert!(ht.iter().any(|e| e.event.outcome == "conflict_rejected"));
            assert!(ht.iter().any(|e| e.event.outcome == "released"));
        }
    }
}
