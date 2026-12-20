//! 内核执行硬不变量与强制非空命名空间隔离 (`execution_invariants`)
//!
//! 统一收口四类微内核级执行护栏：
//! 1. **持久化写屏障 (`WriteBarrierGuard`)**：外部/副作用动作默认要求已确认 WAL/事件回执 (`allow_unconfirmed: false`)
//! 2. **动作结果分层与紧凑回执 (`ActionOutcomeClass` / `CompactReplayLog`)**：区分可重试、人工挂起（不消耗重试预算）、终态失败，并以 SHA-256 紧凑帧跳过重放执行
//! 3. **非嵌套回合执行队列与幂等重放 (`TurnExecutionGuard` / `SideChannelInbox` / `IdempotencyLedger`)**：阻止同会话嵌套阻塞回合，允许旁路消息并发入队，重复幂等键直接返回缓存结果
//! 4. **强制非空命名空间校验 (`validate_namespace`)**：默认归一化为 `"default"`，拒绝空白、通配符与路径穿越模式

mod turn_and_ns;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use agent_body_sdk::{ActionEnvelope, AutonomyLevel};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use turn_and_ns::{
    validate_namespace, ActiveTurnPermit, CachedActionResult, IdempotencyLedger,
    IdempotencyReserve, NamespaceError, SideChannelInbox, SideChannelMessage, TurnExecutionGuard,
    TurnInvariantError,
};

fn canonical_json_string(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::Object(map) => {
            let mut sorted: BTreeMap<&str, &serde_json::Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.as_str(), v);
            }
            let parts: Vec<String> = sorted
                .into_iter()
                .map(|(k, v)| {
                    let key_json =
                        serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string());
                    format!("{key_json}:{}", canonical_json_string(v))
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(canonical_json_string).collect();
            format!("[{}]", parts.join(","))
        }
        _ => serde_json::to_string(val).unwrap_or_else(|_| "null".to_string()),
    }
}

/// 基于键排序规范 JSON 计算确定性小写十六进制 SHA-256
pub fn sha256_canonical_json(val: &serde_json::Value) -> String {
    let canonical = canonical_json_string(val);
    let digest = Sha256::digest(canonical.as_bytes());
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

// ============================================================================
// 不变量 1：持久化写屏障 (WAL Durability Write Barrier)
// ============================================================================

/// 持久化写屏障配置（默认 fail-closed：`allow_unconfirmed = false`）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteBarrierConfig {
    pub allow_unconfirmed: bool,
}

/// 持久化写屏障回执
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurabilityReceipt {
    pub event_id: String,
    pub wal_lsn_or_seq: u64,
    pub confirmed: bool,
}

/// 写屏障拒绝错误
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WriteBarrierError {
    MissingReceipt {
        action_id: String,
        capability: String,
    },
    UnconfirmedReceipt {
        action_id: String,
        capability: String,
        event_id: String,
        wal_lsn_or_seq: u64,
    },
}

impl fmt::Display for WriteBarrierError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingReceipt {
                action_id,
                capability,
            } => write!(
                f,
                "write barrier blocked action '{action_id}' ({capability}): missing durability receipt"
            ),
            Self::UnconfirmedReceipt {
                action_id,
                capability,
                event_id,
                wal_lsn_or_seq,
            } => write!(
                f,
                "write barrier blocked action '{action_id}' ({capability}): receipt '{event_id}' (seq={wal_lsn_or_seq}) is unconfirmed"
            ),
        }
    }
}

impl std::error::Error for WriteBarrierError {}

/// 持久化写屏障守卫
pub struct WriteBarrierGuard;

impl WriteBarrierGuard {
    /// 判断动作信封是否要求先落盘确认（仅 `L0Observe` 默认豁免，未声明等级按 fail-closed 处理）
    pub fn requires_durability(envelope: &ActionEnvelope) -> bool {
        envelope.autonomy_level != Some(AutonomyLevel::L0Observe)
    }

    /// 校验外部/副作用动作是否已持有已确认的持久化回执
    pub fn assert_confirmed(
        envelope: &ActionEnvelope,
        receipt: Option<&DurabilityReceipt>,
        cfg: &WriteBarrierConfig,
    ) -> Result<(), WriteBarrierError> {
        Self::assert_confirmed_for_op(envelope, !Self::requires_durability(envelope), receipt, cfg)
    }

    /// 结合算子只读属性校验写屏障（非只读或非 `L0Observe` 均要求已确认回执）
    pub fn assert_confirmed_for_op(
        envelope: &ActionEnvelope,
        is_read_only: bool,
        receipt: Option<&DurabilityReceipt>,
        cfg: &WriteBarrierConfig,
    ) -> Result<(), WriteBarrierError> {
        if cfg.allow_unconfirmed {
            return Ok(());
        }
        if is_read_only && !Self::requires_durability(envelope) {
            return Ok(());
        }
        match receipt {
            Some(r) if r.confirmed => Ok(()),
            Some(r) => Err(WriteBarrierError::UnconfirmedReceipt {
                action_id: envelope.action_id.clone(),
                capability: envelope.capability.clone(),
                event_id: r.event_id.clone(),
                wal_lsn_or_seq: r.wal_lsn_or_seq,
            }),
            None => Err(WriteBarrierError::MissingReceipt {
                action_id: envelope.action_id.clone(),
                capability: envelope.capability.clone(),
            }),
        }
    }
}

// ============================================================================
// 不变量 2：动作结果分层与紧凑回执日志 (Outcome Stratification & Compact Ack)
// ============================================================================

/// 动作执行结果分层：区分可重试异常、人工挂起与终态失败
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum ActionOutcomeClass {
    Retryable { retry_after_ms: u64, reason: String },
    PauseForHuman { reason: String, resume_token: String },
    TerminalFail { code: String, message: String },
}

impl ActionOutcomeClass {
    /// 仅 `Retryable` 消耗重试预算；`PauseForHuman` 与 `TerminalFail` 均不消耗
    pub fn consumes_retry_budget(&self) -> bool {
        matches!(self, Self::Retryable { .. })
    }

    /// 是否允许立即进入自动重试调度
    pub fn should_retry(&self) -> bool {
        matches!(self, Self::Retryable { .. })
    }

    /// 是否为终态失败（必须立即终止重试）
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::TerminalFail { .. })
    }

    /// 是否因人工审批/介入而挂起
    pub fn is_paused_for_human(&self) -> bool {
        matches!(self, Self::PauseForHuman { .. })
    }

    /// 结果类别短标签
    pub fn class_name(&self) -> &'static str {
        match self {
            Self::Retryable { .. } => "retryable",
            Self::PauseForHuman { .. } => "pause_for_human",
            Self::TerminalFail { .. } => "terminal_fail",
        }
    }
}

/// 紧凑型重放确认帧（仅保留索引键与结果 SHA-256 摘要，避免日志膨胀）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactAckFrame {
    pub action_id: String,
    pub idempotency_key: String,
    pub outcome_sha256: String,
    pub seq: u64,
    pub recorded_at: String,
}

impl CompactAckFrame {
    /// 当前确认帧序列化为 JSON 后的字节长度
    pub fn encoded_byte_len(&self) -> usize {
        serde_json::to_vec(self).map(|v| v.len()).unwrap_or(0)
    }
}

#[derive(Debug, Default)]
struct CompactReplayState {
    next_seq: u64,
    by_action_id: BTreeMap<String, CompactAckFrame>,
    by_idempotency_key: BTreeMap<String, String>,
}

/// 内存态紧凑重放确认日志
#[derive(Debug, Clone, Default)]
pub struct CompactReplayLog {
    inner: Arc<Mutex<CompactReplayState>>,
}

impl CompactReplayLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// 基于结果 JSON 计算确定性 SHA-256 并写入确认帧（首次写入生效）
    pub fn record_ack(
        &self,
        action_id: impl Into<String>,
        idempotency_key: impl Into<String>,
        outcome: &serde_json::Value,
    ) -> CompactAckFrame {
        let digest = sha256_canonical_json(outcome);
        self.record_ack_with_digest(action_id, idempotency_key, digest)
    }

    /// 直接以给定 SHA-256 摘要写入确认帧（首次写入生效）
    pub fn record_ack_with_digest(
        &self,
        action_id: impl Into<String>,
        idempotency_key: impl Into<String>,
        outcome_sha256: impl Into<String>,
    ) -> CompactAckFrame {
        let action_id = action_id.into();
        let idempotency_key = idempotency_key.into();
        let outcome_sha256 = outcome_sha256.into();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing_aid) = state.by_idempotency_key.get(&idempotency_key) {
            if let Some(frame) = state.by_action_id.get(existing_aid) {
                return frame.clone();
            }
        }
        if let Some(frame) = state.by_action_id.get(&action_id) {
            return frame.clone();
        }
        state.next_seq = state.next_seq.saturating_add(1);
        let frame = CompactAckFrame {
            action_id: action_id.clone(),
            idempotency_key: idempotency_key.clone(),
            outcome_sha256,
            seq: state.next_seq,
            recorded_at: Utc::now().to_rfc3339(),
        };
        if !idempotency_key.is_empty() {
            state
                .by_idempotency_key
                .insert(idempotency_key, action_id.clone());
        }
        state.by_action_id.insert(action_id, frame.clone());
        frame
    }

    pub fn lookup_by_action_id(&self, action_id: &str) -> Option<CompactAckFrame> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.by_action_id.get(action_id).cloned()
    }

    pub fn lookup_by_idempotency_key(&self, key: &str) -> Option<CompactAckFrame> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let aid = state.by_idempotency_key.get(key)?;
        state.by_action_id.get(aid).cloned()
    }

    /// 重放阶段判定：命中 `action_id` 或 `idempotency_key` 即返回既有确认帧并跳过执行
    pub fn should_skip_on_replay(
        &self,
        action_id: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> Option<CompactAckFrame> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(key) = idempotency_key {
            if let Some(aid) = state.by_idempotency_key.get(key) {
                if let Some(frame) = state.by_action_id.get(aid) {
                    return Some(frame.clone());
                }
            }
        }
        if let Some(aid) = action_id {
            if let Some(frame) = state.by_action_id.get(aid) {
                return Some(frame.clone());
            }
        }
        None
    }

    pub fn len(&self) -> usize {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.by_action_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 所有唯一确认帧序列化后的总字节数
    pub fn compact_byte_size(&self) -> usize {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .by_action_id
            .values()
            .map(CompactAckFrame::encoded_byte_len)
            .sum()
    }
}
