//! Phase 87 / ISSUE #61: Active Session Live View
//!
//! 灵感来自 PostgreSQL `pg_stat_activity`：只读、低开销、实时聚合。
//!
//! ## 数据来源
//! - `audit_events` 表（TTL 窗口内，按 `session_id` 分组）
//! - `before_after_delta` JSON 字段中的 `parent_session_id`、`agent_id`、`client`
//! - `actor_id` 字段（Phase 85 写入的 agent_id）
//!
//! ## 边界约束
//! - 不新增 SQLite 表（28 张表不变）
//! - 不新增 Cargo 依赖
//! - MCP 工具数维持 43（通过扩展 `body_state action=sessions` 对外暴露）
//! - `audit_events` 表结构不变

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::storage::{
    models::{AuditEventRecord, AuditQueryFilter},
    spi::StorageProvider,
};

/// 会话活跃状态
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// 最近 5s 内有事件且上次事件非终态
    Active,
    /// 最近 5s 内无事件（但在 TTL 窗口内）
    Idle,
    /// 最近事件为 failed / blocked 且 error_count >= 1
    Error,
}

impl SessionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Idle => "idle",
            Self::Error => "error",
        }
    }
}

/// 水位级别（从 watermark 文件读取；无法读取时退化为 Unknown）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkLevel {
    Normal,
    Compact,
    Emergency,
    Unknown,
}

impl WatermarkLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
            Self::Emergency => "emergency",
            Self::Unknown => "unknown",
        }
    }
}

/// 活跃会话行（对应前端一张 Session Card）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSessionRow {
    /// agent_id（Phase 85，取自 actor_id 或 before_after_delta.agent_id）
    pub agent_id: String,
    /// 本次会话 ID
    pub session_id: String,
    /// 父会话 ID（subagent 场景，取自 before_after_delta.parent_session_id）
    pub parent_session_id: Option<String>,
    /// 客户端标识（取自 before_after_delta.agent_client 或 source_channel）
    pub client: String,
    /// 会话状态
    pub status: SessionStatus,
    /// 最近一次 action 名称
    pub current_action: String,
    /// 最近一次 MCP 工具名（仅 category=mcp_call 时有值）
    pub current_tool: Option<String>,
    /// 来源渠道（首条事件的 source_channel）
    pub source_channel: String,
    /// 会话首个事件时间（ISO 8601）
    pub started_at: String,
    /// 最近事件时间（ISO 8601）
    pub last_event_at: String,
    /// 相对于 now 的总时长（秒）
    pub elapsed_secs: u64,
    /// TTL 窗口内事件总数
    pub event_count: u64,
    /// MCP 调用次数（category = "mcp_call"）
    pub mcp_calls: u64,
    /// Hook 调用次数（category = "hook"）
    pub hook_calls: u64,
    /// 失败/阻断次数（outcome = "failed" | "blocked"）
    pub error_count: u64,
    /// 估算 token（将 out_bytes / 4 累加，粗略）
    pub est_tokens: u64,
    /// 水位级别（尽力而为，失败则 Unknown）
    pub watermark: WatermarkLevel,
    /// 最近若干事件快照（最多 20 条，倒序）
    pub recent_events: Vec<RecentEvent>,
}

/// 供前端 Stream Log 展示的简化事件条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentEvent {
    pub ts: String,
    pub category: String,
    pub action: String,
    pub outcome: String,
    pub elapsed_us: i64,
}

// ─────────────────────────── 核心聚合函数 ────────────────────────────

/// 从 `audit_events` 聚合活跃会话列表
///
/// - `storage`：StorageProvider trait 对象（兼容 route_request 的 `&dyn StorageProvider`）
/// - `ttl_secs`：活跃窗口秒数（默认 60）
/// - `limit`：返回会话上限（默认 50）
pub fn build_active_sessions(
    storage: &dyn StorageProvider,
    ttl_secs: u64,
    limit: usize,
) -> Vec<ActiveSessionRow> {
    let window = format!("{}s", ttl_secs);
    let filter = AuditQueryFilter {
        window: Some(window),
        limit: 10_000, // 大批量拉取，后续按 session_id 分组
        ..Default::default()
    };

    let events = match storage.query_audit_events(&filter) {
        Ok(v) => v,
        Err(_) => return vec![],
    };

    // 按 session_id 分组
    let mut buckets: HashMap<String, Vec<AuditEventRecord>> = HashMap::new();
    for ev in events {
        buckets
            .entry(ev.session_id.clone())
            .or_default()
            .push(ev);
    }

    // 获取当前时间用于时差计算
    let now_secs = unix_now_secs();

    let mut rows: Vec<ActiveSessionRow> = buckets
        .into_values()
        .filter_map(|mut evs| {
            if evs.is_empty() {
                return None;
            }
            // 按 created_at 排序（ASC）
            evs.sort_by(|a, b| a.created_at.cmp(&b.created_at));

            let first = &evs[0];
            let last = &evs[evs.len() - 1];

            let session_id = first.session_id.clone();

            // 从 actor_id 或 before_after_delta.agent_id 取 agent_id
            let agent_id = extract_agent_id(last);

            // parent_session_id 从最新一条带该字段的事件取
            let parent_session_id = evs
                .iter()
                .rev()
                .find_map(|e| extract_str_field(e, "parent_session_id"));

            // client：从最新一条带 agent_client/client 的事件取，回退 source_channel
            let client = evs
                .iter()
                .rev()
                .find_map(|e| {
                    extract_str_field(e, "agent_client")
                        .or_else(|| extract_str_field(e, "client"))
                })
                .unwrap_or_else(|| first.source_channel.clone());

            // source_channel
            let source_channel = first.source_channel.clone();

            // 时间
            let started_at = first.created_at.clone();
            let last_event_at = last.created_at.clone();

            // elapsed_secs：now - started_at
            let elapsed_secs = now_secs.saturating_sub(parse_unix_secs(&started_at));

            // 统计
            let event_count = evs.len() as u64;
            let mcp_calls = evs
                .iter()
                .filter(|e| e.category == "mcp_call")
                .count() as u64;
            let hook_calls = evs.iter().filter(|e| e.category == "hook").count() as u64;
            let error_count = evs
                .iter()
                .filter(|e| e.outcome == "failed" || e.outcome == "blocked")
                .count() as u64;
            let est_tokens: u64 = evs
                .iter()
                .map(|e| {
                    // before_after_delta.out_bytes / 4，粗略估算
                    extract_u64_field(e, "out_bytes") / 4
                })
                .sum();

            // 状态判定与 TTL 过滤
            let last_event_secs = parse_unix_secs(&last_event_at);
            let secs_since_last = now_secs.saturating_sub(last_event_secs);
            if secs_since_last > ttl_secs {
                return None;
            }

            let status = if error_count > 0
                && (last.outcome == "failed" || last.outcome == "blocked")
                && secs_since_last < 10
            {
                SessionStatus::Error
            } else if secs_since_last < 5 && last.outcome != "success" {
                SessionStatus::Active
            } else {
                SessionStatus::Idle
            };

            // 当前 action / tool
            let current_action = last.action.clone();
            let current_tool = if last.category == "mcp_call" {
                Some(last.target_id.clone())
            } else {
                None
            };

            // 水位（尽力而为）
            let watermark = load_watermark_level(&session_id);

            // 最近 20 条事件（倒序）
            let recent_events: Vec<RecentEvent> = evs
                .iter()
                .rev()
                .take(20)
                .map(|e| RecentEvent {
                    ts: e.created_at.clone(),
                    category: e.category.clone(),
                    action: e.action.clone(),
                    outcome: e.outcome.clone(),
                    elapsed_us: e.elapsed_us,
                })
                .collect();

            Some(ActiveSessionRow {
                agent_id,
                session_id,
                parent_session_id,
                client,
                status,
                current_action,
                current_tool,
                source_channel,
                started_at,
                last_event_at,
                elapsed_secs,
                event_count,
                mcp_calls,
                hook_calls,
                error_count,
                est_tokens,
                watermark,
                recent_events,
            })
        })
        .collect();

    // 按 last_event_at 降序排列（最新活跃的排前面）
    rows.sort_by(|a, b| b.last_event_at.cmp(&a.last_event_at));
    rows.truncate(limit);
    rows
}

// ─────────────────────────── 工具函数 ────────────────────────────────

/// 从 audit_event 提取 agent_id
fn extract_agent_id(ev: &AuditEventRecord) -> String {
    // Phase 85: actor_id 写的就是 agent_id
    if !ev.actor_id.is_empty() && ev.actor_id != "unknown" {
        return ev.actor_id.clone();
    }
    // 兜底：from before_after_delta
    extract_str_field(ev, "agent_id").unwrap_or_else(|| "unknown".to_string())
}

/// 从 before_after_delta JSON 提取字符串字段
fn extract_str_field(ev: &AuditEventRecord, key: &str) -> Option<String> {
    ev.before_after_delta
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 从 before_after_delta JSON 提取 u64 字段
fn extract_u64_field(ev: &AuditEventRecord, key: &str) -> u64 {
    ev.before_after_delta
        .get(key)
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
}

/// 获取当前 Unix 秒数（无依赖）
fn unix_now_secs() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 解析 ISO 8601 格式字符串为 Unix 秒（尽力而为，失败返回 0）
///
/// 支持格式：`2024-01-02T03:04:05Z` / `2024-01-02T03:04:05.123Z` / `2024-01-02 03:04:05`
fn parse_unix_secs(ts: &str) -> u64 {
    // 简化解析：截取前 19 字符 "YYYY-MM-DDTHH:MM:SS"
    let s = ts.replace('T', " ");
    let s = s.trim_end_matches('Z');
    let s = if s.len() >= 19 { &s[..19] } else { s };

    // 手动解析
    let parts: Vec<&str> = s.splitn(2, ' ').collect();
    if parts.len() != 2 {
        return 0;
    }
    let date_parts: Vec<u32> = parts[0].split('-').filter_map(|p| p.parse().ok()).collect();
    let time_parts: Vec<u32> = parts[1].split(':').filter_map(|p| p.parse().ok()).collect();
    if date_parts.len() < 3 || time_parts.len() < 3 {
        return 0;
    }
    // 粗略计算（忽略闰秒、时区，仅用于时差估算）
    let y = date_parts[0] as u64;
    let m = date_parts[1] as u64;
    let d = date_parts[2] as u64;
    let h = time_parts[0] as u64;
    let mi = time_parts[1] as u64;
    let sc = time_parts[2] as u64;
    // 从 1970 粗估（Zeller 简化）
    let days_per_month = [0u64, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let year_days = (y - 1970) * 365 + (y - 1969) / 4; // 粗略闰年
    let month_days: u64 = (1..m).map(|i| days_per_month[i as usize]).sum();
    let total_days = year_days + month_days + d.saturating_sub(1);
    total_days * 86400 + h * 3600 + mi * 60 + sc
}

/// 尝试从 watermark 文件读取当前会话的水位级别
///
/// 文件路径模式：`~/.agent-body/tmp/token_audit/{session_id}.watermark.json`
fn load_watermark_level(session_id: &str) -> WatermarkLevel {
    use std::fs;
    let home = match std::env::var("HOME") {
        Ok(h) => h,
        Err(_) => return WatermarkLevel::Unknown,
    };
    // sanitize session_id（与 watermark.rs 中 sanitize_conv_id 保持一致）
    let safe_id: String = session_id
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let path = format!(
        "{}/.agent-body/tmp/token_audit/{}.watermark.json",
        home, safe_id
    );
    let content = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(_) => return WatermarkLevel::Unknown,
    };
    let v: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(_) => return WatermarkLevel::Unknown,
    };
    match v.get("tier").and_then(|t| t.as_str()) {
        Some("normal") => WatermarkLevel::Normal,
        Some("compact") => WatermarkLevel::Compact,
        Some("emergency") => WatermarkLevel::Emergency,
        _ => WatermarkLevel::Unknown,
    }
}

// ─────────────────────────── 单元测试 ────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::storage::{Storage, StorageProvider};

    fn make_storage() -> Storage {
        let provider = SqliteStorageProvider::open_in_memory().expect("in-memory sqlite");
        provider.init().expect("init");
        Storage::new(std::sync::Arc::new(provider))
    }

    fn insert_audit(
        storage: &Storage,
        session_id: &str,
        agent_id: &str,
        category: &str,
        action: &str,
        outcome: &str,
        delta: serde_json::Value,
    ) {
        use crate::storage::models::AuditEventRecord;
        let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let ev = AuditEventRecord {
            event_id: uuid::Uuid::new_v4().to_string(),
            trace_id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: agent_id.to_string(),
            source_channel: "mcp".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "tool".to_string(),
            target_id: "body_state".to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: delta,
            elapsed_us: 1234,
            evidence_sha256: "deadbeef".to_string(),
            created_at: now,
        };
        storage.insert_audit_event(&ev).expect("insert_audit_event");
    }

    #[test]
    fn test_active_sessions_basic() {
        let storage = make_storage();
        insert_audit(
            &storage,
            "sess-001",
            "agent-alpha",
            "mcp_call",
            "body_state",
            "success",
            serde_json::json!({"parent_session_id": null, "agent_client": "claude"}),
        );
        insert_audit(
            &storage,
            "sess-001",
            "agent-alpha",
            "hook",
            "pre_invoke",
            "success",
            serde_json::json!({}),
        );

        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        assert!(!rows.is_empty(), "应至少返回 1 个会话");
        let row = rows.iter().find(|r| r.session_id == "sess-001");
        assert!(row.is_some(), "应包含 sess-001");
        let row = row.unwrap();
        assert_eq!(row.agent_id, "agent-alpha");
        assert_eq!(row.client, "claude");
        assert_eq!(row.event_count, 2);
        assert_eq!(row.mcp_calls, 1);
        assert_eq!(row.hook_calls, 1);
    }

    #[test]
    fn test_active_sessions_multi_session() {
        let storage = make_storage();
        insert_audit(
            &storage,
            "sess-A",
            "agent-root",
            "llm_turn",
            "respond",
            "success",
            serde_json::json!({}),
        );
        insert_audit(
            &storage,
            "sess-B",
            "agent-sub",
            "mcp_call",
            "body_memory_add",
            "success",
            serde_json::json!({"parent_session_id": "sess-A"}),
        );

        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        assert!(rows.len() >= 2, "应包含两个会话");

        let row_b = rows.iter().find(|r| r.session_id == "sess-B").unwrap();
        assert_eq!(
            row_b.parent_session_id,
            Some("sess-A".to_string()),
            "子会话应有父会话 ID"
        );
        assert_eq!(row_b.agent_id, "agent-sub");
    }

    #[test]
    fn test_active_sessions_error_status() {
        let storage = make_storage();
        insert_audit(
            &storage,
            "sess-err",
            "agent-err",
            "mcp_call",
            "body_state",
            "failed",
            serde_json::json!({}),
        );

        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        let row = rows.iter().find(|r| r.session_id == "sess-err").unwrap();
        // 刚插入 1s 内，应为 Error
        assert_eq!(row.error_count, 1);
        assert_eq!(row.status, SessionStatus::Error);
    }

    #[test]
    fn test_active_sessions_limit() {
        let storage = make_storage();
        for i in 0..10 {
            insert_audit(
                &storage,
                &format!("sess-lim-{}", i),
                "agent-x",
                "hook",
                "pre_invoke",
                "success",
                serde_json::json!({}),
            );
        }
        let rows = build_active_sessions(storage.provider().as_ref(), 60, 3);
        assert!(rows.len() <= 3, "limit=3 时不应超过 3 条");
    }

    #[test]
    fn test_parse_unix_secs_basic() {
        let ts = "2024-01-01T00:00:00Z";
        let secs = parse_unix_secs(ts);
        // 2024-01-01 大约是 1704067200，粗估误差 ≤ 一天
        assert!(secs > 1_700_000_000, "时间戳解析应大于 2023 年");
    }

    #[test]
    fn test_watermark_level_unknown_on_missing_file() {
        // 随机不存在的 session_id，应返回 Unknown
        let level = load_watermark_level("nonexistent-session-xyz-000");
        assert_eq!(level, WatermarkLevel::Unknown);
    }

    #[test]
    fn test_recent_events_capped_at_20() {
        let storage = make_storage();
        for i in 0..25 {
            insert_audit(
                &storage,
                "sess-cap",
                "agent-cap",
                "hook",
                &format!("action_{}", i),
                "success",
                serde_json::json!({}),
            );
        }
        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        let row = rows.iter().find(|r| r.session_id == "sess-cap").unwrap();
        assert!(
            row.recent_events.len() <= 20,
            "recent_events 不应超过 20 条"
        );
        assert_eq!(row.event_count, 25, "event_count 应为 25");
    }
}
