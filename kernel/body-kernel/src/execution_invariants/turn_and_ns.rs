//! 非嵌套回合执行队列、旁路收件箱、幂等账本与强制非空命名空间隔离

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::sha256_canonical_json;

// ============================================================================
// 不变量 3：非嵌套回合执行队列、旁路收件箱与幂等账本
// ============================================================================

/// 回合执行不变量错误
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnInvariantError {
    EmptySessionId,
    EmptyTurnId,
    NestedTurnBlocked {
        session_id: String,
        active_turn_id: String,
        attempted_turn_id: String,
    },
}

impl fmt::Display for TurnInvariantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySessionId => write!(f, "session_id cannot be empty"),
            Self::EmptyTurnId => write!(f, "turn_id cannot be empty"),
            Self::NestedTurnBlocked {
                session_id,
                active_turn_id,
                attempted_turn_id,
            } => write!(
                f,
                "nested turn '{attempted_turn_id}' blocked on session '{session_id}': active turn '{active_turn_id}' still running"
            ),
        }
    }
}

impl std::error::Error for TurnInvariantError {}

/// 活跃回合许可（RAII Drop 时自动释放对应会话槽位）
#[derive(Debug)]
pub struct ActiveTurnPermit {
    active_turns: Arc<Mutex<BTreeMap<String, String>>>,
    session_id: String,
    turn_id: String,
}

impl ActiveTurnPermit {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }
}

impl Drop for ActiveTurnPermit {
    fn drop(&mut self) {
        let mut map = self.active_turns.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&self.session_id).map(String::as_str) == Some(self.turn_id.as_str()) {
            map.remove(&self.session_id);
        }
    }
}

/// 单会话非嵌套回合守卫
#[derive(Debug, Clone, Default)]
pub struct TurnExecutionGuard {
    active_turns: Arc<Mutex<BTreeMap<String, String>>>,
}

impl TurnExecutionGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// 进入会话回合；若该会话已有活跃回合则立即失败返回 `NestedTurnBlocked`
    pub fn enter_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<ActiveTurnPermit, TurnInvariantError> {
        let sid = session_id.trim();
        if sid.is_empty() {
            return Err(TurnInvariantError::EmptySessionId);
        }
        let tid = turn_id.trim();
        if tid.is_empty() {
            return Err(TurnInvariantError::EmptyTurnId);
        }
        let mut map = self.active_turns.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = map.get(sid) {
            return Err(TurnInvariantError::NestedTurnBlocked {
                session_id: sid.to_string(),
                active_turn_id: active.clone(),
                attempted_turn_id: tid.to_string(),
            });
        }
        map.insert(sid.to_string(), tid.to_string());
        Ok(ActiveTurnPermit {
            active_turns: Arc::clone(&self.active_turns),
            session_id: sid.to_string(),
            turn_id: tid.to_string(),
        })
    }

    pub fn active_turn(&self, session_id: &str) -> Option<String> {
        let map = self.active_turns.lock().unwrap_or_else(|e| e.into_inner());
        map.get(session_id.trim()).cloned()
    }

    pub fn is_turn_active(&self, session_id: &str) -> bool {
        self.active_turn(session_id).is_some()
    }
}

/// 旁路非阻塞消息
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideChannelMessage {
    pub from: String,
    pub content: String,
    pub enqueued_at: String,
}

impl SideChannelMessage {
    pub fn new(from: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            content: content.into(),
            enqueued_at: Utc::now().to_rfc3339(),
        }
    }
}

/// 与回合锁完全解耦的旁路收件箱（回合活跃期间亦可非阻塞入队）
#[derive(Debug, Clone, Default)]
pub struct SideChannelInbox {
    queues: Arc<Mutex<BTreeMap<String, VecDeque<SideChannelMessage>>>>,
}

impl SideChannelInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_message(&self, session_id: &str, msg: SideChannelMessage) {
        let mut queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        queues
            .entry(session_id.trim().to_string())
            .or_default()
            .push_back(msg);
    }

    pub fn drain_messages(&self, session_id: &str) -> Vec<SideChannelMessage> {
        let mut queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        match queues.remove(session_id.trim()) {
            Some(queue) => queue.into_iter().collect(),
            None => Vec::new(),
        }
    }

    pub fn pending_count(&self, session_id: &str) -> usize {
        let queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        queues
            .get(session_id.trim())
            .map(VecDeque::len)
            .unwrap_or(0)
    }
}

/// 幂等缓存结果
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedActionResult {
    pub idempotency_key: String,
    pub accepted: bool,
    pub result_json: serde_json::Value,
    pub outcome_sha256: String,
}

/// 幂等键预占结果
#[derive(Debug, Clone, PartialEq)]
pub enum IdempotencyReserve {
    Acquired,
    Pending,
    Duplicate(CachedActionResult),
}

#[derive(Debug, Clone)]
enum LedgerEntry {
    Pending,
    Completed {
        result_json: serde_json::Value,
        outcome_sha256: String,
    },
}

/// 幂等账本：重复 `idempotency_key` 返回 `accepted: false` 与相同缓存结果，不重复执行副作用
#[derive(Debug, Clone, Default)]
pub struct IdempotencyLedger {
    entries: Arc<Mutex<BTreeMap<String, LedgerEntry>>>,
}

impl IdempotencyLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn check_or_insert_pending(&self, key: &str) -> IdempotencyReserve {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        match entries.get(key) {
            None => {
                entries.insert(key.to_string(), LedgerEntry::Pending);
                IdempotencyReserve::Acquired
            }
            Some(LedgerEntry::Pending) => IdempotencyReserve::Pending,
            Some(LedgerEntry::Completed {
                result_json,
                outcome_sha256,
            }) => IdempotencyReserve::Duplicate(CachedActionResult {
                idempotency_key: key.to_string(),
                accepted: false,
                result_json: result_json.clone(),
                outcome_sha256: outcome_sha256.clone(),
            }),
        }
    }

    pub fn record_result(&self, key: &str, result_json: serde_json::Value) -> CachedActionResult {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(LedgerEntry::Completed {
            result_json: existing,
            outcome_sha256,
        }) = entries.get(key)
        {
            return CachedActionResult {
                idempotency_key: key.to_string(),
                accepted: false,
                result_json: existing.clone(),
                outcome_sha256: outcome_sha256.clone(),
            };
        }
        let outcome_sha256 = sha256_canonical_json(&result_json);
        entries.insert(
            key.to_string(),
            LedgerEntry::Completed {
                result_json: result_json.clone(),
                outcome_sha256: outcome_sha256.clone(),
            },
        );
        CachedActionResult {
            idempotency_key: key.to_string(),
            accepted: true,
            result_json,
            outcome_sha256,
        }
    }

    pub fn release_pending(&self, key: &str) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(entries.get(key), Some(LedgerEntry::Pending)) {
            entries.remove(key);
        }
    }

    pub fn resolve(&self, key: &str) -> Option<CachedActionResult> {
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        match entries.get(key) {
            Some(LedgerEntry::Completed {
                result_json,
                outcome_sha256,
            }) => Some(CachedActionResult {
                idempotency_key: key.to_string(),
                accepted: false,
                result_json: result_json.clone(),
                outcome_sha256: outcome_sha256.clone(),
            }),
            _ => None,
        }
    }
}

// ============================================================================
// 强制非空命名空间隔离
// ============================================================================

/// 命名空间校验错误
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NamespaceError {
    Empty,
    InvalidPattern { namespace: String, reason: String },
}

impl fmt::Display for NamespaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "namespace cannot be empty or whitespace-only"),
            Self::InvalidPattern { namespace, reason } => {
                write!(f, "invalid namespace '{namespace}': {reason}")
            }
        }
    }
}

impl std::error::Error for NamespaceError {}

/// 强制校验并归一化命名空间：
/// - `None` 归一化为 `"default"`
/// - `Some("")` 或纯空白拒绝为 `NamespaceError::Empty`
/// - 拒绝通配符 (`*`, `?`)、路径穿越 (`..`, `.`)、分隔符 (`/`, `\`)、空字节 (`\0`) 及内部空白
pub fn validate_namespace(ns: Option<&str>) -> Result<String, NamespaceError> {
    let Some(raw) = ns else {
        return Ok("default".to_string());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NamespaceError::Empty);
    }
    let invalid = |reason: &str| NamespaceError::InvalidPattern {
        namespace: trimmed.to_string(),
        reason: reason.to_string(),
    };
    if trimmed == "." || trimmed.contains("..") {
        return Err(invalid("path traversal sequence is forbidden"));
    }
    if trimmed.contains('*') || trimmed.contains('?') {
        return Err(invalid("wildcard characters are forbidden"));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(invalid("path separators and NUL bytes are forbidden"));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(invalid("whitespace inside namespace is forbidden"));
    }
    Ok(trimmed.to_string())
}
