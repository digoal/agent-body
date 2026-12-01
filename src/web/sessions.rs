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
    /// 最近 5s 内有事件（心跳活跃），且不处于错误态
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
    /// Phase 88: 本会话事件耗时 P95（毫秒）
    #[serde(default)]
    pub p95_elapsed_ms: f64,
    /// Phase 88: 本会话最慢工具/动作名称
    #[serde(default)]
    pub slowest_tool: Option<String>,
    /// Phase 88: 本会话最慢工具/动作单次最大耗时（毫秒）
    #[serde(default)]
    pub slowest_tool_ms: f64,
    /// Phase 89: 距最近一次事件的静默时长（秒）——用于「停滞会话」排行
    #[serde(default)]
    pub idle_secs: u64,
    /// Phase 89: 会话内相邻事件平均间隔（秒）——用于「吞吐偏低」洞察
    #[serde(default)]
    pub avg_gap_secs: f64,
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

/// Phase 88: `pg_stat_statements` 风格慢工具统计行
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStatRow {
    /// 聚合主键：`category:tool_name`
    pub tool_key: String,
    /// 事件类别（如 `mcp_call` / `hook` / `llm_turn`）
    pub category: String,
    /// 工具或动作名（`mcp_call` 优先取非空 `target_id`，否则取 `action`）
    pub tool_name: String,
    /// 调用总次数
    pub calls: u64,
    /// 失败/阻断次数
    pub error_count: u64,
    /// 错误率（百分比 0.0~100.0）
    pub error_rate_pct: f64,
    /// 累计总耗时（毫秒）
    pub total_time_ms: f64,
    /// 平均耗时（毫秒）
    pub mean_time_ms: f64,
    /// 最小耗时（毫秒）
    pub min_time_ms: f64,
    /// 最大耗时（毫秒）
    pub max_time_ms: f64,
    /// P95 耗时（毫秒）
    pub p95_time_ms: f64,
    /// P99 耗时（毫秒）
    pub p99_time_ms: f64,
    /// 标准差（毫秒，对标 `pg_stat_statements.stddev_exec_time`）
    pub stddev_time_ms: f64,
    /// 累计输出字节数
    pub total_out_bytes: u64,
    /// 涉及的 Agent 列表（去重排序）
    pub agents_used: Vec<String>,
    /// 最近一次调用时间（ISO 8601）
    pub last_seen_at: String,
}

/// Phase 88: 单个时间桶内的延迟采样摘要
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencyBucket {
    /// 桶起始时间（ISO 8601）
    pub bucket_start: String,
    /// 桶内调用次数
    pub calls: u64,
    /// 桶内失败/阻断次数
    pub errors: u64,
    /// 桶内 P95 耗时（毫秒）
    pub p95_ms: f64,
    /// 桶内平均耗时（毫秒）
    pub mean_ms: f64,
}

/// Phase 88: 跨 Agent P95 趋势统计
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentP95Trend {
    /// Agent ID
    pub agent_id: String,
    /// 客户端标识（最近一次事件）
    pub client: String,
    /// 窗口内总调用数
    pub total_calls: u64,
    /// 窗口内失败/阻断数
    pub error_count: u64,
    /// 总体平均耗时（毫秒）
    pub mean_time_ms: f64,
    /// 总体 P50 耗时（毫秒）
    pub p50_time_ms: f64,
    /// 总体 P95 耗时（毫秒）
    pub p95_time_ms: f64,
    /// 总体最大耗时（毫秒）
    pub max_time_ms: f64,
    /// 时间序列分桶（按时间升序）
    pub buckets: Vec<LatencyBucket>,
    /// 趋势方向：`improving` / `degrading` / `stable` / `insufficient`
    pub trend_direction: String,
    /// 后半段相对前半段 P95 变化百分比（正值表示变慢，负值表示变快）
    pub delta_pct: f64,
}

/// Phase 88: `pg_stat_statements` 风格会话级慢工具与跨 Agent P95 趋势报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionStatementsReport {
    /// 统计时间窗口（秒）
    pub window_secs: u64,
    /// 排序字段（`p95` / `total` / `calls` / `errors`）
    pub sort_by: String,
    /// 窗口内纳入统计的总事件数
    pub total_events: u64,
    /// 慢工具 Top-N
    pub top_slow_tools: Vec<ToolStatRow>,
    /// 跨 Agent P95 趋势列表（按 P95 降序）
    pub agent_p95_trends: Vec<AgentP95Trend>,
    /// 报告生成时间（ISO 8601）
    pub generated_at: String,
}

// ─────────────────────────── 核心聚合函数 ────────────────────────────

/// Phase 89: 拉取时间窗口内的审计事件
///
/// SSE 推送与仪表盘共用同一次查询，避免为排行/洞察额外增加 SQL 负载。
pub fn fetch_window_events(
    storage: &dyn StorageProvider,
    window_secs: u64,
) -> Vec<AuditEventRecord> {
    let filter = AuditQueryFilter {
        window: Some(format!("{}s", window_secs)),
        limit: 10_000, // 大批量拉取，后续按 session_id 分组
        ..Default::default()
    };
    storage.query_audit_events(&filter).unwrap_or_default()
}

/// Phase 89: 从已拉取的事件聚合活跃会话行
///
/// - `events`：窗口内的审计事件（借用，不克隆）
/// - `ttl_secs`：活跃窗口秒数
/// - `limit`：返回会话上限
/// - `now_secs`：当前 Unix 秒（显式传入，便于测试与复用同一时间基准）
pub fn aggregate_session_rows(
    events: &[AuditEventRecord],
    ttl_secs: u64,
    limit: usize,
    now_secs: u64,
) -> Vec<ActiveSessionRow> {
    // 按 session_id 分组（借用事件，避免逐条克隆 JSON 负载）
    let mut buckets: HashMap<String, Vec<&AuditEventRecord>> = HashMap::new();
    for ev in events {
        buckets
            .entry(ev.session_id.clone())
            .or_default()
            .push(ev);
    }

    let mut rows: Vec<ActiveSessionRow> = buckets
        .into_values()
        .filter_map(|mut evs| {
            if evs.is_empty() {
                return None;
            }
            // 按 created_at 排序（ASC）
            evs.sort_by(|a, b| a.created_at.cmp(&b.created_at));

            let first = evs[0];
            let last = evs[evs.len() - 1];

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
                    extract_str_field(e, "agent_client").or_else(|| extract_str_field(e, "client"))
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
            let mcp_calls = evs.iter().filter(|e| is_body_tool_call(e)).count() as u64;
            let hook_calls = evs.iter().filter(|e| is_hook_event(e)).count() as u64;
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
            } else if secs_since_last < 5 {
                // Phase 89 修正：5s 内有心跳即视为活跃。此前要求「上次事件非 success」，
                // 导致正在成功推进的会话被误判为 idle，绿色活跃态几乎不会出现。
                SessionStatus::Active
            } else {
                SessionStatus::Idle
            };

            // 当前 action / tool
            let current_action = last.action.clone();
            let current_tool = if is_body_tool_call(last) {
                let (_, tool_name) = resolve_tool_identity(last);
                Some(tool_name)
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

            // Phase 88: 会话级 P95 耗时与最慢工具
            let mut session_us: Vec<i64> = evs.iter().map(|e| e.elapsed_us.max(0)).collect();
            session_us.sort_unstable();
            let p95_elapsed_ms = percentile_ms(&session_us, 0.95);
            let (slowest_tool, slowest_tool_ms) = evs
                .iter()
                .max_by_key(|e| e.elapsed_us.max(0))
                .map(|e| {
                    let (_, name) = resolve_tool_identity(e);
                    (Some(name), round2(e.elapsed_us.max(0) as f64 / 1000.0))
                })
                .unwrap_or((None, 0.0));

            // Phase 89: 静默时长与平均事件间隔
            let idle_secs = secs_since_last;
            let avg_gap_secs = if evs.len() >= 2 {
                let span = parse_unix_secs(&last_event_at).saturating_sub(parse_unix_secs(&started_at));
                span as f64 / (evs.len() - 1) as f64
            } else {
                0.0
            };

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
                p95_elapsed_ms,
                slowest_tool,
                slowest_tool_ms,
                idle_secs,
                avg_gap_secs,
            })
        })
        .collect();

    // 按 last_event_at 降序排列（最新活跃的排前面）
    rows.sort_by(|a, b| b.last_event_at.cmp(&a.last_event_at));
    rows.truncate(limit);
    rows
}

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
    let events = fetch_window_events(storage, ttl_secs);
    aggregate_session_rows(&events, ttl_secs, limit, unix_now_secs())
}

/// Phase 88: 聚合 `pg_stat_statements` 风格的慢工具 Top-N 与跨 Agent P95 趋势统计
pub fn build_statements_report(
    storage: &dyn StorageProvider,
    window_secs: u64,
    top_n: usize,
    bucket_count: usize,
    sort_by: &str,
) -> SessionStatementsReport {
    let window_secs = window_secs.max(10);
    let top_n = top_n.clamp(1, 100);
    let bucket_count = bucket_count.clamp(2, 24);
    let normalized_sort = match sort_by {
        "total" | "calls" | "errors" | "p95" => sort_by,
        _ => "p95",
    };

    let filter = AuditQueryFilter {
        window: Some(format!("{}s", window_secs)),
        limit: 20_000,
        ..Default::default()
    };

    let events = storage.query_audit_events(&filter).unwrap_or_default();
    let now_secs = unix_now_secs();
    let window_start = now_secs.saturating_sub(window_secs);

    // 严格按时间戳过滤窗口内事件，避免底层 provider 未按 window 过滤旧记录
    let filtered: Vec<(u64, AuditEventRecord)> = events
        .into_iter()
        .filter_map(|ev| {
            let ts = parse_unix_secs(&ev.created_at);
            if ts == 0 || now_secs.saturating_sub(ts) <= window_secs {
                Some((if ts == 0 { now_secs } else { ts }, ev))
            } else {
                None
            }
        })
        .collect();

    let total_events = filtered.len() as u64;

    // 1) 按 tool_key 聚合（pg_stat_statements 维度）
    struct ToolAcc {
        category: String,
        tool_name: String,
        latencies_us: Vec<i64>,
        error_count: u64,
        total_out_bytes: u64,
        agents: std::collections::BTreeSet<String>,
        last_seen_at: String,
    }

    // 2) 按 agent_id 聚合（跨 Agent P95 趋势维度）
    struct AgentAcc {
        client: String,
        last_seen_at: String,
        samples: Vec<(u64, i64, bool)>, // (ts_secs, elapsed_us, is_error)
    }

    let mut tool_map: HashMap<String, ToolAcc> = HashMap::new();
    let mut agent_map: HashMap<String, AgentAcc> = HashMap::new();

    for (ts, ev) in &filtered {
        let (category, tool_name) = resolve_tool_identity(ev);
        let tool_key = format!("{}:{}", category, tool_name);
        let agent_id = extract_agent_id(ev);
        let is_err = ev.outcome == "failed" || ev.outcome == "blocked";
        let elapsed_us = ev.elapsed_us.max(0);
        let out_bytes = extract_u64_field(ev, "out_bytes");

        let t_entry = tool_map.entry(tool_key).or_insert_with(|| ToolAcc {
            category: category.clone(),
            tool_name: tool_name.clone(),
            latencies_us: Vec::new(),
            error_count: 0,
            total_out_bytes: 0,
            agents: std::collections::BTreeSet::new(),
            last_seen_at: ev.created_at.clone(),
        });
        t_entry.latencies_us.push(elapsed_us);
        if is_err {
            t_entry.error_count += 1;
        }
        t_entry.total_out_bytes += out_bytes;
        t_entry.agents.insert(agent_id.clone());
        if ev.created_at > t_entry.last_seen_at {
            t_entry.last_seen_at = ev.created_at.clone();
        }

        let client = extract_str_field(ev, "agent_client")
            .or_else(|| extract_str_field(ev, "client"))
            .unwrap_or_else(|| ev.source_channel.clone());
        let a_entry = agent_map.entry(agent_id).or_insert_with(|| AgentAcc {
            client: client.clone(),
            last_seen_at: ev.created_at.clone(),
            samples: Vec::new(),
        });
        if ev.created_at >= a_entry.last_seen_at {
            a_entry.last_seen_at = ev.created_at.clone();
            a_entry.client = client;
        }
        a_entry.samples.push((*ts, elapsed_us, is_err));
    }

    let mut top_slow_tools: Vec<ToolStatRow> = tool_map
        .into_iter()
        .map(|(tool_key, mut acc)| {
            acc.latencies_us.sort_unstable();
            let calls = acc.latencies_us.len() as u64;
            let sum_us: i128 = acc.latencies_us.iter().map(|&x| x as i128).sum();
            let mean_us = if calls > 0 {
                sum_us as f64 / calls as f64
            } else {
                0.0
            };
            let min_us = *acc.latencies_us.first().unwrap_or(&0) as f64;
            let max_us = *acc.latencies_us.last().unwrap_or(&0) as f64;
            let p95_time_ms = percentile_ms(&acc.latencies_us, 0.95);
            let p99_time_ms = percentile_ms(&acc.latencies_us, 0.99);
            let stddev_time_ms = stddev_ms(&acc.latencies_us, mean_us);
            let error_rate_pct = if calls > 0 {
                round2(acc.error_count as f64 * 100.0 / calls as f64)
            } else {
                0.0
            };

            ToolStatRow {
                tool_key,
                category: acc.category,
                tool_name: acc.tool_name,
                calls,
                error_count: acc.error_count,
                error_rate_pct,
                total_time_ms: round2(sum_us as f64 / 1000.0),
                mean_time_ms: round2(mean_us / 1000.0),
                min_time_ms: round2(min_us / 1000.0),
                max_time_ms: round2(max_us / 1000.0),
                p95_time_ms,
                p99_time_ms,
                stddev_time_ms,
                total_out_bytes: acc.total_out_bytes,
                agents_used: acc.agents.into_iter().collect(),
                last_seen_at: acc.last_seen_at,
            }
        })
        .collect();

    top_slow_tools.sort_by(|a, b| match normalized_sort {
        "total" => b
            .total_time_ms
            .partial_cmp(&a.total_time_ms)
            .unwrap_or(std::cmp::Ordering::Equal),
        "calls" => b.calls.cmp(&a.calls),
        "errors" => b
            .error_count
            .cmp(&a.error_count)
            .then_with(|| b.p95_time_ms.partial_cmp(&a.p95_time_ms).unwrap_or(std::cmp::Ordering::Equal)),
        _ => b
            .p95_time_ms
            .partial_cmp(&a.p95_time_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.total_time_ms.partial_cmp(&a.total_time_ms).unwrap_or(std::cmp::Ordering::Equal)),
    });
    top_slow_tools.truncate(top_n);

    // 3) 生成跨 Agent P95 趋势
    let bucket_width = (window_secs / bucket_count as u64).max(1);
    let mut agent_p95_trends: Vec<AgentP95Trend> = agent_map
        .into_iter()
        .map(|(agent_id, acc)| {
            let mut all_us: Vec<i64> = acc.samples.iter().map(|s| s.1).collect();
            all_us.sort_unstable();
            let total_calls = all_us.len() as u64;
            let error_count = acc.samples.iter().filter(|s| s.2).count() as u64;
            let sum_us: i128 = all_us.iter().map(|&x| x as i128).sum();
            let mean_time_ms = if total_calls > 0 {
                round2(sum_us as f64 / total_calls as f64 / 1000.0)
            } else {
                0.0
            };
            let p50_time_ms = percentile_ms(&all_us, 0.50);
            let p95_time_ms = percentile_ms(&all_us, 0.95);
            let max_time_ms = round2(*all_us.last().unwrap_or(&0) as f64 / 1000.0);

            // 分桶
            let mut bucket_slots: Vec<Vec<(i64, bool)>> = vec![Vec::new(); bucket_count];
            for (ts, us, is_err) in &acc.samples {
                let offset = ts.saturating_sub(window_start);
                let idx = ((offset / bucket_width) as usize).min(bucket_count - 1);
                bucket_slots[idx].push((*us, *is_err));
            }

            let buckets: Vec<LatencyBucket> = bucket_slots
                .into_iter()
                .enumerate()
                .map(|(idx, slot)| {
                    let b_start = window_start + idx as u64 * bucket_width;
                    let calls = slot.len() as u64;
                    let errors = slot.iter().filter(|x| x.1).count() as u64;
                    let mut us_list: Vec<i64> = slot.into_iter().map(|x| x.0).collect();
                    us_list.sort_unstable();
                    let b_sum: i128 = us_list.iter().map(|&x| x as i128).sum();
                    let mean_ms = if calls > 0 {
                        round2(b_sum as f64 / calls as f64 / 1000.0)
                    } else {
                        0.0
                    };
                    let p95_ms = percentile_ms(&us_list, 0.95);
                    LatencyBucket {
                        bucket_start: format_unix_iso(b_start),
                        calls,
                        errors,
                        p95_ms,
                        mean_ms,
                    }
                })
                .collect();

            // 趋势判定：对比非空桶的前半段与后半段 P95
            let non_empty_p95: Vec<f64> = buckets
                .iter()
                .filter(|b| b.calls > 0)
                .map(|b| b.p95_ms)
                .collect();
            let (trend_direction, delta_pct) = compute_trend_direction(&non_empty_p95);

            AgentP95Trend {
                agent_id,
                client: acc.client,
                total_calls,
                error_count,
                mean_time_ms,
                p50_time_ms,
                p95_time_ms,
                max_time_ms,
                buckets,
                trend_direction,
                delta_pct,
            }
        })
        .collect();

    agent_p95_trends.sort_by(|a, b| {
        b.p95_time_ms
            .partial_cmp(&a.p95_time_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.total_calls.cmp(&a.total_calls))
    });

    SessionStatementsReport {
        window_secs,
        sort_by: normalized_sort.to_string(),
        total_events,
        top_slow_tools,
        agent_p95_trends,
        generated_at: chrono::Utc::now().to_rfc3339(),
    }
}

// ─────────────────────────── 工具函数 ────────────────────────────────

/// Phase 88: 统一解析事件的 `(category, tool_name)` 标识
pub(crate) fn resolve_tool_identity(ev: &AuditEventRecord) -> (String, String) {
    let category = if ev.category.is_empty() {
        "unknown".to_string()
    } else {
        ev.category.clone()
    };
    let tool_name = if category == "mcp_call" && !ev.target_id.is_empty() {
        ev.target_id.clone()
    } else if !ev.action.is_empty() {
        ev.action.clone()
    } else if !ev.target_id.is_empty() {
        ev.target_id.clone()
    } else {
        "unknown".to_string()
    };
    (category, tool_name)
}

/// Phase 90 口径归一：本体工具调用判定
///
/// MCP Server 侧写入的 category 是 `tool_call`（见 `src/api/mcp_tools/mod.rs`），
/// 历史/其它通道可能使用 `mcp_call`；两者都计入「本体调用」。
pub(crate) fn is_body_tool_call(ev: &AuditEventRecord) -> bool {
    ev.category == "tool_call" || ev.category == "mcp_call"
}

/// Phase 90 口径归一：Hook 事件判定
///
/// 实际写入的 category 为 `hook_pre_guard` / `hook_post_exec` / `hook_pre_token_guard` /
/// `hook_post_recovery`，旧通道可能使用 `hook`。
pub(crate) fn is_hook_event(ev: &AuditEventRecord) -> bool {
    ev.category == "hook" || ev.category.starts_with("hook_")
}

/// Phase 88: 基于已排序（ASC）微秒样本计算百分位数（毫秒，保留 2 位小数）
pub(crate) fn percentile_ms(sorted_us: &[i64], pct: f64) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    if sorted_us.len() == 1 {
        return round2(sorted_us[0].max(0) as f64 / 1000.0);
    }
    let idx = ((sorted_us.len() - 1) as f64 * pct.clamp(0.0, 1.0)).ceil() as usize;
    let val = sorted_us[idx.min(sorted_us.len() - 1)].max(0) as f64;
    round2(val / 1000.0)
}

/// Phase 88: 计算样本标准差（毫秒，保留 2 位小数）
fn stddev_ms(values_us: &[i64], mean_us: f64) -> f64 {
    if values_us.len() < 2 {
        return 0.0;
    }
    let variance_us = values_us
        .iter()
        .map(|&v| {
            let diff = v.max(0) as f64 - mean_us;
            diff * diff
        })
        .sum::<f64>()
        / values_us.len() as f64;
    round2(variance_us.sqrt() / 1000.0)
}

pub(crate) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn format_unix_iso(secs: u64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs as i64, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|| secs.to_string())
}

/// Phase 88: 对比非空时间桶前半段与后半段 P95 均值，判断趋势方向（±15% 阈值）
fn compute_trend_direction(non_empty_p95: &[f64]) -> (String, f64) {
    if non_empty_p95.len() < 2 {
        return ("insufficient".to_string(), 0.0);
    }
    let mid = non_empty_p95.len() / 2;
    let first_avg = non_empty_p95[..mid].iter().sum::<f64>() / mid as f64;
    let second_avg =
        non_empty_p95[mid..].iter().sum::<f64>() / (non_empty_p95.len() - mid) as f64;
    if first_avg <= 0.001 {
        let dir = if second_avg > 1.0 { "degrading" } else { "stable" };
        return (dir.to_string(), 0.0);
    }
    let delta_pct = round2((second_avg - first_avg) * 100.0 / first_avg);
    let dir = if delta_pct >= 15.0 {
        "degrading"
    } else if delta_pct <= -15.0 {
        "improving"
    } else {
        "stable"
    };
    (dir.to_string(), delta_pct)
}

/// 从 audit_event 提取 agent_id
pub(crate) fn extract_agent_id(ev: &AuditEventRecord) -> String {
    // Phase 85: actor_id 写的就是 agent_id
    if !ev.actor_id.is_empty() && ev.actor_id != "unknown" {
        return ev.actor_id.clone();
    }
    // 兜底：from before_after_delta
    extract_str_field(ev, "agent_id").unwrap_or_else(|| "unknown".to_string())
}

/// 从 before_after_delta JSON 提取字符串字段
pub(crate) fn extract_str_field(ev: &AuditEventRecord, key: &str) -> Option<String> {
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
pub(crate) fn unix_now_secs() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 解析 ISO 8601 格式字符串为 Unix 秒（尽力而为，失败返回 0）
///
/// 支持格式：`2024-01-02T03:04:05Z` / `2024-01-02T03:04:05.123Z` / `2024-01-02 03:04:05`
pub(crate) fn parse_unix_secs(ts: &str) -> u64 {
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
    fn test_active_session_with_recent_success_is_active() {
        let storage = make_storage();
        insert_audit(
            &storage,
            "sess-live",
            "agent-live",
            "mcp_call",
            "body_state",
            "success",
            serde_json::json!({}),
        );

        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        let row = rows.iter().find(|r| r.session_id == "sess-live").unwrap();
        // Phase 89 修正：5s 内有成功事件即视为活跃（此前被误判为 idle）
        assert_eq!(row.status, SessionStatus::Active);
        assert_eq!(row.idle_secs, 0);
    }

    #[test]
    fn test_active_session_without_recent_event_is_idle() {
        let storage = make_storage();
        insert_audit_timed(
            &storage,
            "sess-cold",
            "agent-cold",
            "mcp_call",
            "body_state",
            "body_state",
            "success",
            1_000,
            30,
            serde_json::json!({}),
        );

        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        let row = rows.iter().find(|r| r.session_id == "sess-cold").unwrap();
        assert_eq!(row.status, SessionStatus::Idle);
        assert!(row.idle_secs >= 29, "静默时长应约 30s，实际 {}", row.idle_secs);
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

    #[allow(clippy::too_many_arguments)]
    fn insert_audit_timed(
        storage: &Storage,
        session_id: &str,
        agent_id: &str,
        category: &str,
        action: &str,
        target_id: &str,
        outcome: &str,
        elapsed_us: i64,
        secs_ago: i64,
        delta: serde_json::Value,
    ) {
        use crate::storage::models::AuditEventRecord;
        let ts = (chrono::Utc::now() - chrono::Duration::seconds(secs_ago))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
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
            target_id: target_id.to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: delta,
            elapsed_us,
            evidence_sha256: "deadbeef".to_string(),
            created_at: ts,
        };
        storage.insert_audit_event(&ev).expect("insert_audit_timed");
    }

    #[test]
    fn test_active_session_includes_p95_and_slowest_tool() {
        let storage = make_storage();
        for us in [1_000, 2_000, 3_000, 50_000] {
            let tool = if us == 50_000 { "slow_search" } else { "fast_read" };
            insert_audit_timed(
                &storage,
                "sess-lat",
                "agent-lat",
                "mcp_call",
                "invoke",
                tool,
                "success",
                us,
                1,
                serde_json::json!({}),
            );
        }
        let rows = build_active_sessions(storage.provider().as_ref(), 60, 50);
        let row = rows.iter().find(|r| r.session_id == "sess-lat").unwrap();
        assert_eq!(row.slowest_tool.as_deref(), Some("slow_search"));
        assert!((row.slowest_tool_ms - 50.0).abs() < 0.01);
        assert!(row.p95_elapsed_ms >= 49.9);
    }

    #[test]
    fn test_statements_report_top_slow_tools_and_sort() {
        let storage = make_storage();
        // 工具 A: 调用 4 次，其中一次 120ms
        for us in [5_000, 10_000, 15_000, 120_000] {
            insert_audit_timed(
                &storage,
                "s1",
                "agent-1",
                "mcp_call",
                "call",
                "body_asset_search",
                "success",
                us,
                10,
                serde_json::json!({"out_bytes": 400}),
            );
        }
        // 工具 B: 调用 10 次，每次 20ms，2 次失败（total=200ms > 工具A的150ms，但 p95=20ms < 120ms）
        for i in 0..10 {
            let outcome = if i < 2 { "failed" } else { "success" };
            insert_audit_timed(
                &storage,
                "s2",
                "agent-2",
                "mcp_call",
                "call",
                "body_memory_search",
                outcome,
                20_000,
                5,
                serde_json::json!({"out_bytes": 100}),
            );
        }

        let by_p95 = build_statements_report(storage.provider().as_ref(), 3600, 10, 6, "p95");
        assert_eq!(by_p95.total_events, 14);
        assert_eq!(by_p95.top_slow_tools[0].tool_name, "body_asset_search");
        assert_eq!(by_p95.top_slow_tools[0].calls, 4);
        assert!((by_p95.top_slow_tools[0].p95_time_ms - 120.0).abs() < 0.01);
        assert!(by_p95.top_slow_tools[0].stddev_time_ms > 0.0);

        let by_total = build_statements_report(storage.provider().as_ref(), 3600, 10, 6, "total");
        assert_eq!(by_total.top_slow_tools[0].tool_name, "body_memory_search");
        assert!((by_total.top_slow_tools[0].total_time_ms - 200.0).abs() < 0.01);

        let by_errors = build_statements_report(storage.provider().as_ref(), 3600, 10, 6, "errors");
        assert_eq!(by_errors.top_slow_tools[0].tool_name, "body_memory_search");
        assert_eq!(by_errors.top_slow_tools[0].error_count, 2);
        assert!((by_errors.top_slow_tools[0].error_rate_pct - 20.0).abs() < 0.01);
    }

    #[test]
    fn test_statements_report_cross_agent_p95_trend() {
        let storage = make_storage();
        // agent-degrade: 早期 10ms，近期 80ms -> degrading
        insert_audit_timed(
            &storage,
            "s-d1",
            "agent-degrade",
            "mcp_call",
            "call",
            "tool_x",
            "success",
            10_000,
            500,
            serde_json::json!({"agent_client": "codex"}),
        );
        insert_audit_timed(
            &storage,
            "s-d1",
            "agent-degrade",
            "mcp_call",
            "call",
            "tool_x",
            "success",
            80_000,
            20,
            serde_json::json!({"agent_client": "codex"}),
        );

        // agent-improve: 早期 100ms，近期 10ms -> improving
        insert_audit_timed(
            &storage,
            "s-i1",
            "agent-improve",
            "mcp_call",
            "call",
            "tool_y",
            "success",
            100_000,
            500,
            serde_json::json!({"agent_client": "claude"}),
        );
        insert_audit_timed(
            &storage,
            "s-i1",
            "agent-improve",
            "mcp_call",
            "call",
            "tool_y",
            "success",
            10_000,
            20,
            serde_json::json!({"agent_client": "claude"}),
        );

        let report = build_statements_report(storage.provider().as_ref(), 600, 10, 6, "p95");
        assert_eq!(report.agent_p95_trends.len(), 2);

        let deg = report
            .agent_p95_trends
            .iter()
            .find(|a| a.agent_id == "agent-degrade")
            .unwrap();
        assert_eq!(deg.trend_direction, "degrading");
        assert!(deg.delta_pct > 15.0);
        assert_eq!(deg.client, "codex");

        let imp = report
            .agent_p95_trends
            .iter()
            .find(|a| a.agent_id == "agent-improve")
            .unwrap();
        assert_eq!(imp.trend_direction, "improving");
        assert!(imp.delta_pct < -15.0);
    }
}
