//! Beads 风格无冲突哈希短 ID 与原子任务认领注册表（M4 · 零新表 · 严格 Fencing Token 防脑裂）

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
#[derive(Clone, Debug, Default)]
pub struct AtomicTaskClaimRegistry {
    state: Arc<Mutex<RegistryState>>,
}

impl AtomicTaskClaimRegistry {
    pub fn new() -> Self {
        Self::default()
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
            return Err(ClaimError::AlreadyClaimed {
                task_id: task_id.to_string(),
                holder: existing.agent_id.clone(),
                holder_token: existing.fencing_token,
            });
        }
        if let Some(&highest) = guard.highest_token.get(task_id) {
            if fencing_token <= highest {
                return Err(ClaimError::StaleFencingToken {
                    task_id: task_id.to_string(),
                    provided: fencing_token,
                    current: highest,
                });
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
            return Err(ClaimError::NotHolder {
                task_id: task_id.to_string(),
                holder: existing.agent_id.clone(),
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
        match guard.active.remove(task_id) {
            Some(removed) => Ok(removed),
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
}
