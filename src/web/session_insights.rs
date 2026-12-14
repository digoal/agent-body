//! Phase 89: 会话维度 Top-N 排行 + 实时洞察诊断
//!
//! 灵感来自全链路性能洞察引擎：把「谁在跑」升级为「谁跑得慢、哪里在出错、
//! 谁卡住了、现在该做什么」。
//!
//! ## 边界约束
//! - 不新增 SQLite 表（28 张表不变）、不新增 Cargo 依赖、不新增 MCP 顶层工具
//! - 结论全部由确定性规则与统计指标推导（无 LLM-as-judge），可复算可审计
//! - 只读聚合：不自动改配置、不写告警记忆（留待后续 Phase）
//! - 复用 `audit_events` 同一批事件，仪表盘不额外发起 SQL 查询

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::storage::{
    models::AuditEventRecord,
    spi::StorageProvider,
};

use super::sessions::{
    aggregate_session_rows, extract_agent_id, extract_str_field, fetch_window_events, percentile_ms,
    round2, unix_now_secs, ActiveSessionRow, WatermarkLevel,
};

// ─────────────────────────── 对外数据结构 ────────────────────────────

/// Phase 89: 排行维度
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankDim {
    /// 最慢会话（按会话 P95 耗时）
    Slowest,
    /// 最忙会话（按事件数）
    Busiest,
    /// 错误会话（按失败/阻断数）
    Errors,
    /// 停滞会话（按距最近事件的静默时长）
    Stalled,
    /// Token 消耗（按估算 Token）
    Tokens,
}

impl RankDim {
    /// 稳定的维度标识（用于 JSON 与前端 Tab key）
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Slowest => "slowest",
            Self::Busiest => "busiest",
            Self::Errors => "errors",
            Self::Stalled => "stalled",
            Self::Tokens => "tokens",
        }
    }

    /// 榜单标题
    pub fn label(&self) -> &'static str {
        match self {
            Self::Slowest => "最慢会话 (P95)",
            Self::Busiest => "最忙会话 (调用量)",
            Self::Errors => "错误会话 (失败数)",
            Self::Stalled => "停滞会话 (静默时长)",
            Self::Tokens => "Token 消耗 (估算)",
        }
    }

    /// 主指标单位
    pub fn unit(&self) -> &'static str {
        match self {
            Self::Slowest => "ms",
            Self::Busiest => "次",
            Self::Errors => "次",
            Self::Stalled => "秒",
            Self::Tokens => "tok",
        }
    }

    /// 全部维度（固定顺序，供前端 Tab 渲染）
    pub fn all() -> [RankDim; 5] {
        [
            Self::Slowest,
            Self::Busiest,
            Self::Errors,
            Self::Stalled,
            Self::Tokens,
        ]
    }
}

/// Phase 89: 排行条目（一个会话在某维度上的排名）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRankEntry {
    /// 名次（从 1 开始）
    pub rank: u32,
    /// 会话 ID
    pub session_id: String,
    /// Agent ID
    pub agent_id: String,
    /// 客户端标识
    pub client: String,
    /// 会话状态（active / idle / error）
    pub status: String,
    /// 该维度的主指标值
    pub metric_value: f64,
    /// 主指标中文名
    pub metric_label: String,
    /// 窗口内事件总数
    pub event_count: u64,
    /// MCP 调用数
    pub mcp_calls: u64,
    /// 失败/阻断数
    pub error_count: u64,
    /// 会话 P95 耗时（毫秒）
    pub p95_elapsed_ms: f64,
    /// 估算 Token
    pub est_tokens: u64,
    /// 距最近事件的静默时长（秒）
    pub idle_secs: u64,
    /// 会话总时长（秒）
    pub elapsed_secs: u64,
    /// 最慢工具/动作
    pub slowest_tool: Option<String>,
    /// 上下文水位
    pub watermark: String,
}

/// Phase 89: 单个维度的 Top-N 榜单
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRankBoard {
    /// 维度标识（slowest / busiest / errors / stalled / tokens）
    pub dim: String,
    /// 榜单标题
    pub label: String,
    /// 主指标单位
    pub metric_unit: String,
    /// 榜单条目（按主指标降序）
    pub entries: Vec<SessionRankEntry>,
}

/// Phase 89: 单条洞察结论
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInsight {
    /// 规则编号（S1~S8）
    pub rule_id: String,
    /// 严重级别（critical / warn / info）
    pub severity: String,
    /// 结论标题
    pub title: String,
    /// 带数字的证据
    pub evidence: String,
    /// 处置处方
    pub prescription: String,
    /// 影响范围（session / agent / tool / global）
    pub scope: String,
    /// 关联实体（session_id / agent_id / tool_key）
    pub refs: Vec<String>,
}

/// Phase 89: 可复算健康分
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionHealthScore {
    /// 健康分（0~100）
    pub score: u8,
    /// 计分公式
    pub formula: String,
    /// 实际扣分明细
    pub deductions: Vec<String>,
}

/// Phase 89: 活跃会话仪表盘（排行 + 洞察 + 健康分）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionDashboard {
    /// 统计窗口（秒）
    pub window_secs: u64,
    /// 报告生成时间（ISO 8601）
    pub generated_at: String,
    /// 窗口内会话总数
    pub total_sessions: u64,
    /// 活跃会话数
    pub active_sessions: u64,
    /// 空闲会话数
    pub idle_sessions: u64,
    /// 错误会话数
    pub error_sessions: u64,
    /// 停滞会话数（静默超阈值）
    pub stalled_sessions: u64,
    /// 窗口内事件总数
    pub total_events: u64,
    /// 窗口内失败/阻断总数
    pub total_errors: u64,
    /// 健康分
    pub health: SessionHealthScore,
    /// 各维度 Top-N 榜单
    pub rankings: Vec<SessionRankBoard>,
    /// 洞察结论列表
    pub insights: Vec<SessionInsight>,
}

/// Phase 89: 洞察规则阈值（集中声明，便于调整与复算）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInsightThresholds {
    /// S1: 停滞判定阈值（秒，实际取 max(该值, 窗口/2)）
    pub stall_idle_secs: u64,
    /// S2: 单工具耗时占比阈值（%）
    pub tool_bottleneck_pct: f64,
    /// S2: 触发所需的全局最小总耗时（毫秒）
    pub tool_bottleneck_min_total_ms: f64,
    /// S3: 错误集中判定阈值（%）
    pub error_concentration_pct: f64,
    /// S3: 触发所需的最小错误数
    pub error_concentration_min_count: u64,
    /// S4: compact 水位会话数达此值时降级为 warn
    pub watermark_compact_min_count: usize,
    /// S5: 延迟恶化判定阈值（%）
    pub degrading_pct: f64,
    /// S5: 触发所需的最小样本数
    pub degrading_min_samples: usize,
    /// S5: 触发所需的最小绝对劣化幅度（毫秒，避免毫秒级抖动被误判为恶化）
    pub degrading_min_delta_ms: f64,
    /// S6: SubAgent 扇出判定阈值（子会话数）
    pub subagent_fanout_min: usize,
    /// S7: 长时会话阈值（秒）
    pub long_running_secs: u64,
    /// S7: 长时会话所需最小事件数
    pub long_running_min_events: u64,
    /// S8: 吞吐偏低判定阈值（平均事件间隔，秒）
    pub low_throughput_gap_secs: f64,
    /// S8: 吞吐偏低所需最小事件数
    pub low_throughput_min_events: u64,
}

impl Default for SessionInsightThresholds {
    fn default() -> Self {
        Self {
            stall_idle_secs: 30,
            tool_bottleneck_pct: 40.0,
            tool_bottleneck_min_total_ms: 200.0,
            error_concentration_pct: 30.0,
            error_concentration_min_count: 3,
            watermark_compact_min_count: 2,
            degrading_pct: 15.0,
            degrading_min_samples: 6,
            degrading_min_delta_ms: 10.0,
            subagent_fanout_min: 3,
            long_running_secs: 1800,
            long_running_min_events: 20,
            low_throughput_gap_secs: 10.0,
            low_throughput_min_events: 5,
        }
    }
}

// ─────────────────────────── 内部聚合结构 ────────────────────────────

/// 工具级累计（用于 S2 耗时集中度判定）
#[derive(Debug, Clone)]
struct ToolStat {
    tool_name: String,
    calls: u64,
    errors: u64,
    total_ms: f64,
}

/// Agent 级累计（用于 S3 错误集中 / S5 延迟恶化）
#[derive(Debug, Clone)]
struct AgentStat {
    calls: u64,
    errors: u64,
    /// (事件时间秒, 耗时微秒, 是否失败)
    samples: Vec<(u64, i64, bool)>,
}

// ─────────────────────────── 核心聚合入口 ────────────────────────────

/// Phase 89: 构建活跃会话仪表盘（排行 + 洞察 + 健康分）
///
/// - `storage`：存储提供者
/// - `window_secs`：统计窗口（秒）
/// - `limit`：纳入统计的会话上限
/// - `top_n`：每个维度的榜单条数
pub fn build_session_dashboard(
    storage: &dyn StorageProvider,
    window_secs: u64,
    limit: usize,
    top_n: usize,
) -> SessionDashboard {
    let events = fetch_window_events(storage, window_secs);
    build_session_dashboard_from_events(&events, window_secs, limit, top_n)
}

/// Phase 89: 从已拉取的事件构建仪表盘（SSE 与 HTTP 共用同一批事件，零额外查询）
pub fn build_session_dashboard_from_events(
    events: &[AuditEventRecord],
    window_secs: u64,
    limit: usize,
    top_n: usize,
) -> SessionDashboard {
    let rows = aggregate_session_rows(events, window_secs, limit, unix_now_secs());
    build_session_dashboard_from_rows(&rows, events, window_secs, top_n)
}

/// Phase 89: 从已聚合的会话行构建仪表盘（避免重复聚合会话行）
pub fn build_session_dashboard_from_rows(
    rows: &[ActiveSessionRow],
    events: &[AuditEventRecord],
    window_secs: u64,
    top_n: usize,
) -> SessionDashboard {
    let th = SessionInsightThresholds::default();
    // 底层 provider 仅对 24h/7d/30d 生效，`60s` 这类窗口不会下推到 SQL，
    // 因此这里按时间戳二次过滤，避免窗口外的历史事件污染工具/Agent 维度的聚合。
    let now_secs = unix_now_secs();
    let window_events: Vec<&AuditEventRecord> = events
        .iter()
        .filter(|ev| {
            let ts = super::sessions::parse_unix_secs(&ev.created_at);
            ts == 0 || now_secs.saturating_sub(ts) <= window_secs
        })
        .collect();
    let tool_stats = aggregate_tools(&window_events);
    let agent_stats = aggregate_agents(&window_events);
    let rankings = compute_rankings(rows, top_n);
    let insights = compute_insights(rows, &tool_stats, &agent_stats, window_secs, &th);
    let health = compute_health(rows, &insights, &th, window_secs);

    let total_events: u64 = rows.iter().map(|r| r.event_count).sum();
    let total_errors: u64 = rows.iter().map(|r| r.error_count).sum();
    let active_sessions = rows
        .iter()
        .filter(|r| r.status == super::sessions::SessionStatus::Active)
        .count() as u64;
    let idle_sessions = rows
        .iter()
        .filter(|r| r.status == super::sessions::SessionStatus::Idle)
        .count() as u64;
    let error_sessions = rows
        .iter()
        .filter(|r| r.status == super::sessions::SessionStatus::Error)
        .count() as u64;
    let stall_threshold = stall_threshold_secs(window_secs, &th);
    let stalled_sessions = rows
        .iter()
        .filter(|r| is_stalled_session(r, stall_threshold))
        .count() as u64;

    SessionDashboard {
        window_secs,
        generated_at: chrono::Utc::now().to_rfc3339(),
        total_sessions: rows.len() as u64,
        active_sessions,
        idle_sessions,
        error_sessions,
        stalled_sessions,
        total_events,
        total_errors,
        health,
        rankings,
        insights,
    }
}

// ─────────────────────────── 排行 ──────────────────────────────────

/// Phase 89: 计算各维度 Top-N 榜单（纯函数，便于单测）
pub fn compute_rankings(rows: &[ActiveSessionRow], top_n: usize) -> Vec<SessionRankBoard> {
    let top_n = top_n.clamp(1, 100);
    RankDim::all()
        .iter()
        .map(|dim| {
            let mut entries: Vec<SessionRankEntry> = rows
                .iter()
                .map(|row| {
                    let (metric_value, metric_label) = dim_metric(*dim, row);
                    SessionRankEntry {
                        rank: 0,
                        session_id: row.session_id.clone(),
                        agent_id: row.agent_id.clone(),
                        client: row.client.clone(),
                        status: row.status.as_str().to_string(),
                        metric_value,
                        metric_label,
                        event_count: row.event_count,
                        mcp_calls: row.mcp_calls,
                        error_count: row.error_count,
                        p95_elapsed_ms: row.p95_elapsed_ms,
                        est_tokens: row.est_tokens,
                        idle_secs: row.idle_secs,
                        elapsed_secs: row.elapsed_secs,
                        slowest_tool: row.slowest_tool.clone(),
                        watermark: row.watermark.as_str().to_string(),
                    }
                })
                .collect();

            entries.sort_by(|a, b| {
                b.metric_value
                    .partial_cmp(&a.metric_value)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.event_count.cmp(&a.event_count))
                    .then_with(|| a.session_id.cmp(&b.session_id))
            });
            entries.truncate(top_n);
            for (i, entry) in entries.iter_mut().enumerate() {
                entry.rank = (i + 1) as u32;
            }

            SessionRankBoard {
                dim: dim.as_str().to_string(),
                label: dim.label().to_string(),
                metric_unit: dim.unit().to_string(),
                entries,
            }
        })
        .collect()
}

/// 维度主指标取值
fn dim_metric(dim: RankDim, row: &ActiveSessionRow) -> (f64, String) {
    match dim {
        RankDim::Slowest => (row.p95_elapsed_ms, "P95 耗时".to_string()),
        RankDim::Busiest => (row.event_count as f64, "事件数".to_string()),
        RankDim::Errors => (row.error_count as f64, "失败数".to_string()),
        RankDim::Stalled => (row.idle_secs as f64, "静默时长".to_string()),
        RankDim::Tokens => (row.est_tokens as f64, "Token 估算".to_string()),
    }
}

// ─────────────────────────── 洞察规则 ────────────────────────────────

/// 停滞判定阈值：取配置值与窗口一半的较大者
fn stall_threshold_secs(window_secs: u64, th: &SessionInsightThresholds) -> u64 {
    th.stall_idle_secs.max(window_secs / 2)
}

/// 仅长驻交互会话（非一次性 cli 短命令）才纳入 S1 停滞阻塞判定
fn is_stalled_session(row: &ActiveSessionRow, stall_threshold: u64) -> bool {
    !row.client.eq_ignore_ascii_case("cli") && row.idle_secs >= stall_threshold
}

/// Phase 89: 计算洞察结论（纯函数，便于单测）
fn compute_insights(
    rows: &[ActiveSessionRow],
    tool_stats: &[ToolStat],
    agent_stats: &HashMap<String, AgentStat>,
    window_secs: u64,
    th: &SessionInsightThresholds,
) -> Vec<SessionInsight> {
    let mut insights: Vec<SessionInsight> = Vec::new();

    if rows.is_empty() {
        insights.push(SessionInsight {
            rule_id: "S0".to_string(),
            severity: "info".to_string(),
            title: "当前窗口无活跃会话".to_string(),
            evidence: format!("最近 {}s 窗口内没有任何 Agent 事件", window_secs),
            prescription: "确认 Agent 客户端已接入 MCP/Hook，或放宽统计窗口".to_string(),
            scope: "global".to_string(),
            refs: Vec::new(),
        });
        return insights;
    }

    // S1: 会话停滞疑似阻塞
    let stall_threshold = stall_threshold_secs(window_secs, th);
    let mut stalled: Vec<&ActiveSessionRow> = rows
        .iter()
        .filter(|r| is_stalled_session(r, stall_threshold))
        .collect();
    stalled.sort_by_key(|a| std::cmp::Reverse(a.idle_secs));
    if !stalled.is_empty() {
        let longest = stalled[0];
        insights.push(SessionInsight {
            rule_id: "S1".to_string(),
            severity: "warn".to_string(),
            title: "会话停滞疑似阻塞".to_string(),
            evidence: format!(
                "{} 个会话超过 {}s 无新事件（最长 {}s，会话 {}，当前动作 {}）",
                stalled.len(),
                stall_threshold,
                longest.idle_secs,
                short_id(&longest.session_id),
                longest.current_action
            ),
            prescription: "检查这些会话最后一步工具是否阻塞或正在等待外部输入".to_string(),
            scope: "session".to_string(),
            refs: stalled
                .iter()
                .take(5)
                .map(|r| r.session_id.clone())
                .collect(),
        });
    }

    // S2: 单工具耗时高度集中
    let global_total_ms: f64 = tool_stats.iter().map(|t| t.total_ms).sum();
    if global_total_ms >= th.tool_bottleneck_min_total_ms {
        if let Some(top) = tool_stats
            .iter()
            .max_by(|a, b| a.total_ms.partial_cmp(&b.total_ms).unwrap_or(std::cmp::Ordering::Equal))
        {
            let share = top.total_ms * 100.0 / global_total_ms;
            if share >= th.tool_bottleneck_pct {
                insights.push(SessionInsight {
                    rule_id: "S2".to_string(),
                    severity: "warn".to_string(),
                    title: "单工具耗时高度集中".to_string(),
                    evidence: format!(
                        "工具 {} 占窗口总耗时 {:.1}%（累计 {:.1}ms / {} 次调用，错误 {} 次）",
                        top.tool_name, share, top.total_ms, top.calls, top.errors
                    ),
                    prescription: "优先优化或替换该工具调用路径（可下钻到该工具的慢查询明细）"
                        .to_string(),
                    scope: "tool".to_string(),
                    refs: vec![top.tool_name.clone()],
                });
            }
        }
    }

    // S3: 错误集中于某 Agent
    let mut error_agents: Vec<(&String, &AgentStat)> = agent_stats
        .iter()
        .filter(|(_, stat)| {
            stat.errors >= th.error_concentration_min_count
                && stat.calls > 0
                && stat.errors as f64 * 100.0 / stat.calls as f64 >= th.error_concentration_pct
        })
        .collect();
    error_agents.sort_by_key(|a| std::cmp::Reverse(a.1.errors));
    for (agent_id, stat) in error_agents.iter().take(3) {
        let rate = stat.errors as f64 * 100.0 / stat.calls.max(1) as f64;
        insights.push(SessionInsight {
            rule_id: "S3".to_string(),
            severity: "critical".to_string(),
            title: "错误集中于某 Agent".to_string(),
            evidence: format!(
                "Agent {} 错误率 {:.1}%（{} / {} 次调用失败）",
                agent_id, rate, stat.errors, stat.calls
            ),
            prescription: "检查该 Agent 的调用入参与依赖服务可用性，确认是否可重试或降级"
                .to_string(),
            scope: "agent".to_string(),
            refs: vec![(*agent_id).clone()],
        });
    }

    // S4: 上下文水位告警
    let emergency: Vec<&ActiveSessionRow> = rows
        .iter()
        .filter(|r| r.watermark == WatermarkLevel::Emergency)
        .collect();
    let compact: Vec<&ActiveSessionRow> = rows
        .iter()
        .filter(|r| r.watermark == WatermarkLevel::Compact)
        .collect();
    if !emergency.is_empty() {
        insights.push(SessionInsight {
            rule_id: "S4".to_string(),
            severity: "critical".to_string(),
            title: "上下文水位告警".to_string(),
            evidence: format!(
                "{} 个会话上下文水位已达 Emergency（{}）",
                emergency.len(),
                emergency
                    .iter()
                    .map(|r| short_id(&r.session_id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            prescription: "立即触发上下文压缩/蒸馏，或将会话拆分为更小的子任务".to_string(),
            scope: "session".to_string(),
            refs: emergency
                .iter()
                .take(5)
                .map(|r| r.session_id.clone())
                .collect(),
        });
    } else if compact.len() >= th.watermark_compact_min_count {
        insights.push(SessionInsight {
            rule_id: "S4".to_string(),
            severity: "warn".to_string(),
            title: "上下文水位偏高".to_string(),
            evidence: format!("{} 个会话上下文水位为 Compact", compact.len()),
            prescription: "关注上下文增长趋势，必要时提前压缩".to_string(),
            scope: "session".to_string(),
            refs: compact
                .iter()
                .take(5)
                .map(|r| r.session_id.clone())
                .collect(),
        });
    }

    // S5: 延迟趋势恶化
    let mut degrading: Vec<(&String, f64, f64, f64)> = Vec::new();
    for (agent_id, stat) in agent_stats.iter() {
        if stat.samples.len() < th.degrading_min_samples {
            continue;
        }
        let mut sorted = stat.samples.clone();
        sorted.sort_by_key(|s| s.0);
        let mid = sorted.len() / 2;
        let mut first: Vec<i64> = sorted[..mid].iter().map(|s| s.1.max(0)).collect();
        let mut second: Vec<i64> = sorted[mid..].iter().map(|s| s.1.max(0)).collect();
        first.sort_unstable();
        second.sort_unstable();
        let p_first = percentile_ms(&first, 0.95);
        let p_second = percentile_ms(&second, 0.95);
        if p_first <= 0.001 {
            continue;
        }
        let delta_pct = round2((p_second - p_first) * 100.0 / p_first);
        if delta_pct >= th.degrading_pct && (p_second - p_first) >= th.degrading_min_delta_ms {
            degrading.push((agent_id, delta_pct, p_first, p_second));
        }
    }
    degrading.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    for (agent_id, delta_pct, p_first, p_second) in degrading.iter().take(3) {
        insights.push(SessionInsight {
            rule_id: "S5".to_string(),
            severity: "warn".to_string(),
            title: "延迟趋势恶化".to_string(),
            evidence: format!(
                "Agent {} 后半段 P95 = {:.1}ms，较前半段 {:.1}ms 恶化 +{:.1}%",
                agent_id, p_second, p_first, delta_pct
            ),
            prescription: "对比劣化发生时刻的变更与依赖版本，定位变慢的外部依赖".to_string(),
            scope: "agent".to_string(),
            refs: vec![(*agent_id).clone()],
        });
    }

    // S6: SubAgent 扇出
    let mut fanout: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows.iter() {
        if let Some(parent) = row.parent_session_id.as_ref() {
            fanout
                .entry(parent.clone())
                .or_default()
                .push(row.session_id.clone());
        }
    }
    let mut fanout_items: Vec<(&String, &Vec<String>)> = fanout.iter().collect();
    fanout_items.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
    for (parent, children) in fanout_items.iter() {
        if children.len() < th.subagent_fanout_min {
            continue;
        }
        insights.push(SessionInsight {
            rule_id: "S6".to_string(),
            severity: "info".to_string(),
            title: "SubAgent 扇出".to_string(),
            evidence: format!(
                "父会话 {} 下挂 {} 个子会话",
                short_id(parent),
                children.len()
            ),
            prescription: "关注并发扇出带来的上下文膨胀与协作锁竞争".to_string(),
            scope: "session".to_string(),
            refs: vec![(*parent).clone()],
        });
    }

    // S7: 长时会话
    let long_running: Vec<&ActiveSessionRow> = rows
        .iter()
        .filter(|r| r.elapsed_secs >= th.long_running_secs && r.event_count >= th.long_running_min_events)
        .collect();
    if !long_running.is_empty() {
        let longest = long_running
            .iter()
            .max_by_key(|r| r.elapsed_secs)
            .unwrap_or(&long_running[0]);
        insights.push(SessionInsight {
            rule_id: "S7".to_string(),
            severity: "info".to_string(),
            title: "长时会话持续运行".to_string(),
            evidence: format!(
                "{} 个会话已运行超过 {} 分钟（最长 {} 秒，会话 {}）",
                long_running.len(),
                th.long_running_secs / 60,
                longest.elapsed_secs,
                short_id(&longest.session_id)
            ),
            prescription: "长跑任务考虑分段执行并打 checkpoint，避免单会话无限增长".to_string(),
            scope: "session".to_string(),
            refs: long_running
                .iter()
                .take(5)
                .map(|r| r.session_id.clone())
                .collect(),
        });
    }

    // S8: 会话吞吐偏低
    let low_throughput: Vec<&ActiveSessionRow> = rows
        .iter()
        .filter(|r| {
            r.event_count >= th.low_throughput_min_events
                && r.avg_gap_secs >= th.low_throughput_gap_secs
        })
        .collect();
    if !low_throughput.is_empty() {
        let slowest = low_throughput
            .iter()
            .max_by(|a, b| a.avg_gap_secs.partial_cmp(&b.avg_gap_secs).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or(&low_throughput[0]);
        insights.push(SessionInsight {
            rule_id: "S8".to_string(),
            severity: "info".to_string(),
            title: "会话吞吐偏低".to_string(),
            evidence: format!(
                "{} 个会话平均事件间隔 ≥ {}s（最慢 {:.1}s，会话 {}）",
                low_throughput.len(),
                th.low_throughput_gap_secs,
                slowest.avg_gap_secs,
                short_id(&slowest.session_id)
            ),
            prescription: "检查是否在等待人工确认或长耗时网络请求".to_string(),
            scope: "session".to_string(),
            refs: low_throughput
                .iter()
                .take(5)
                .map(|r| r.session_id.clone())
                .collect(),
        });
    }

    insights
}

// ─────────────────────────── 健康分 ──────────────────────────────────

/// Phase 89: 计算可复算健康分（纯函数，便于单测）
pub fn compute_health(
    rows: &[ActiveSessionRow],
    insights: &[SessionInsight],
    th: &SessionInsightThresholds,
    window_secs: u64,
) -> SessionHealthScore {
    let formula = "score = 100 - min(40, 错误率%) - min(20, 停滞会话×10) \
                    - min(20, Emergency水位×15) - min(20, 延迟恶化Agent×10)";

    let total_events: u64 = rows.iter().map(|r| r.event_count).sum();
    let total_errors: u64 = rows.iter().map(|r| r.error_count).sum();
    let error_rate_pct = if total_events > 0 {
        total_errors as f64 * 100.0 / total_events as f64
    } else {
        0.0
    };

    let stall_threshold = stall_threshold_secs(window_secs, th);
    let stalled = rows
        .iter()
        .filter(|r| is_stalled_session(r, stall_threshold))
        .count() as u64;
    let emergency = rows
        .iter()
        .filter(|r| r.watermark == WatermarkLevel::Emergency)
        .count() as u64;
    let degrading = insights.iter().filter(|i| i.rule_id == "S5").count() as u64;

    let mut deductions: Vec<String> = Vec::new();
    let mut score: f64 = 100.0;

    let d_error = error_rate_pct.min(40.0);
    if d_error > 0.0 {
        score -= d_error;
        deductions.push(format!(
            "错误率 {:.1}%（{} / {} 次事件失败）：-{:.1}",
            error_rate_pct, total_errors, total_events, d_error
        ));
    }

    let d_stall = (stalled as f64 * 10.0).min(20.0);
    if d_stall > 0.0 {
        score -= d_stall;
        deductions.push(format!("{} 个会话停滞超过 {}s：-{:.0}", stalled, stall_threshold, d_stall));
    }

    let d_watermark = (emergency as f64 * 15.0).min(20.0);
    if d_watermark > 0.0 {
        score -= d_watermark;
        deductions.push(format!("{} 个会话水位 Emergency：-{:.0}", emergency, d_watermark));
    }

    let d_degrade = (degrading as f64 * 10.0).min(20.0);
    if d_degrade > 0.0 {
        score -= d_degrade;
        deductions.push(format!("{} 个 Agent 延迟恶化：-{:.0}", degrading, d_degrade));
    }

    SessionHealthScore {
        score: score.clamp(0.0, 100.0) as u8,
        formula: formula.to_string(),
        deductions,
    }
}

// ─────────────────────────── 辅助聚合 ────────────────────────────────

/// 按工具聚合耗时与错误
fn aggregate_tools(events: &[&AuditEventRecord]) -> Vec<ToolStat> {
    let mut map: HashMap<String, ToolStat> = HashMap::new();
    for ev in events {
        let (category, tool_name) = super::sessions::resolve_tool_identity(ev);
        let key = format!("{}:{}", category, tool_name);
        let is_err = ev.outcome == "failed" || ev.outcome == "blocked";
        let entry = map.entry(key).or_insert_with(|| ToolStat {
            tool_name: tool_name.clone(),
            calls: 0,
            errors: 0,
            total_ms: 0.0,
        });
        entry.calls += 1;
        if is_err {
            entry.errors += 1;
        }
        entry.total_ms += ev.elapsed_us.max(0) as f64 / 1000.0;
    }
    let mut stats: Vec<ToolStat> = map.into_values().collect();
    stats.sort_by(|a, b| {
        b.total_ms
            .partial_cmp(&a.total_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    stats
}

/// 按 Agent 聚合调用与样本
fn aggregate_agents(events: &[&AuditEventRecord]) -> HashMap<String, AgentStat> {
    let mut map: HashMap<String, AgentStat> = HashMap::new();
    for ev in events {
        let agent_id = extract_agent_id(ev);
        let is_err = ev.outcome == "failed" || ev.outcome == "blocked";
        let ts = super::sessions::parse_unix_secs(&ev.created_at);
        let entry = map.entry(agent_id).or_insert_with(|| AgentStat {
            calls: 0,
            errors: 0,
            samples: Vec::new(),
        });
        entry.calls += 1;
        if is_err {
            entry.errors += 1;
        }
        entry.samples.push((ts, ev.elapsed_us, is_err));
    }
    map
}

/// 客户端标识（供 MCP/CLI 侧复用同一口径）
pub fn agent_client_of(ev: &AuditEventRecord) -> String {
    extract_str_field(ev, "agent_client")
        .or_else(|| extract_str_field(ev, "client"))
        .unwrap_or_else(|| ev.source_channel.clone())
}

/// 会话 ID 短标识（便于在证据文本中展示）
fn short_id(session_id: &str) -> String {
    session_id.chars().take(12).collect()
}

// ─────────────────────────── 单元测试 ────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::storage::{Storage, StorageProvider};
    use crate::web::sessions::SessionStatus;

    #[allow(clippy::too_many_arguments)]
    fn make_row(
        session_id: &str,
        agent_id: &str,
        status: SessionStatus,
        event_count: u64,
        mcp_calls: u64,
        error_count: u64,
        est_tokens: u64,
        p95_elapsed_ms: f64,
        idle_secs: u64,
        elapsed_secs: u64,
        avg_gap_secs: f64,
        parent: Option<&str>,
        watermark: WatermarkLevel,
    ) -> ActiveSessionRow {
        ActiveSessionRow {
            agent_id: agent_id.to_string(),
            session_id: session_id.to_string(),
            parent_session_id: parent.map(|p| p.to_string()),
            client: "claude".to_string(),
            status,
            current_action: "body_state".to_string(),
            current_tool: Some("body_state".to_string()),
            source_channel: "mcp".to_string(),
            started_at: "2026-01-01T00:00:00Z".to_string(),
            last_event_at: "2026-01-01T00:01:00Z".to_string(),
            elapsed_secs,
            event_count,
            mcp_calls,
            hook_calls: 0,
            error_count,
            est_tokens,
            watermark,
            recent_events: Vec::new(),
            p95_elapsed_ms,
            slowest_tool: Some("slow_tool".to_string()),
            slowest_tool_ms: p95_elapsed_ms,
            idle_secs,
            avg_gap_secs,
        }
    }

    fn default_row(session_id: &str) -> ActiveSessionRow {
        make_row(
            session_id,
            "agent-a",
            SessionStatus::Active,
            4,
            2,
            0,
            100,
            10.0,
            1,
            30,
            1.0,
            None,
            WatermarkLevel::Normal,
        )
    }

    fn find_insight<'a>(insights: &'a [SessionInsight], rule_id: &str) -> Option<&'a SessionInsight> {
        insights.iter().find(|i| i.rule_id == rule_id)
    }

    #[test]
    fn test_rankings_pick_correct_leader_per_dim() {
        let rows = vec![
            make_row(
                "s-slow",
                "agent-a",
                SessionStatus::Active,
                3,
                1,
                0,
                10,
                900.0,
                1,
                20,
                1.0,
                None,
                WatermarkLevel::Normal,
            ),
            make_row(
                "s-busy",
                "agent-b",
                SessionStatus::Active,
                50,
                30,
                0,
                20,
                5.0,
                1,
                20,
                1.0,
                None,
                WatermarkLevel::Normal,
            ),
            make_row(
                "s-err",
                "agent-c",
                SessionStatus::Error,
                10,
                5,
                7,
                30,
                5.0,
                1,
                20,
                1.0,
                None,
                WatermarkLevel::Normal,
            ),
            make_row(
                "s-stall",
                "agent-d",
                SessionStatus::Idle,
                6,
                2,
                0,
                40,
                5.0,
                900,
                1000,
                1.0,
                None,
                WatermarkLevel::Normal,
            ),
            make_row(
                "s-token",
                "agent-e",
                SessionStatus::Active,
                8,
                4,
                0,
                99_999,
                5.0,
                1,
                20,
                1.0,
                None,
                WatermarkLevel::Normal,
            ),
        ];

        let boards = compute_rankings(&rows, 5);
        assert_eq!(boards.len(), 5, "应有 5 个维度榜单");

        let leader = |dim: &str| -> String {
            boards
                .iter()
                .find(|b| b.dim == dim)
                .and_then(|b| b.entries.first())
                .map(|e| e.session_id.clone())
                .unwrap_or_default()
        };
        assert_eq!(leader("slowest"), "s-slow");
        assert_eq!(leader("busiest"), "s-busy");
        assert_eq!(leader("errors"), "s-err");
        assert_eq!(leader("stalled"), "s-stall");
        assert_eq!(leader("tokens"), "s-token");

        let slowest = boards.iter().find(|b| b.dim == "slowest").unwrap();
        assert_eq!(slowest.entries[0].rank, 1);
        assert_eq!(slowest.entries[0].metric_value, 900.0);
        assert_eq!(slowest.metric_unit, "ms");
    }

    #[test]
    fn test_insight_s1_stalled_session() {
        let rows = vec![make_row(
            "s-stall",
            "agent-a",
            SessionStatus::Idle,
            5,
            2,
            0,
            10,
            10.0,
            120,
            200,
            1.0,
            None,
            WatermarkLevel::Normal,
        )];
        let insights = compute_insights(
            &rows,
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        let s1 = find_insight(&insights, "S1").expect("应触发 S1 停滞洞察");
        assert_eq!(s1.severity, "warn");
        assert!(s1.evidence.contains("120"), "证据应含静默秒数: {}", s1.evidence);

        // 一次性 CLI 短命令（client="cli"）不应被误判为停滞阻塞
        let mut cli_row = make_row(
            "cli-short",
            "agt-cli",
            SessionStatus::Idle,
            1,
            1,
            0,
            10,
            10.0,
            120,
            0,
            0.0,
            None,
            WatermarkLevel::Normal,
        );
        cli_row.client = "cli".to_string();
        let cli_insights = compute_insights(
            &[cli_row],
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        assert!(find_insight(&cli_insights, "S1").is_none(), "client=cli 短命令不应触发 S1 停滞告警");
    }

    #[test]
    fn test_insight_s2_tool_bottleneck() {
        let rows = vec![default_row("s-1")];
        let tool_stats = vec![
            ToolStat {
                tool_name: "body_memory_search".to_string(),
                calls: 10,
                errors: 0,
                total_ms: 900.0,
            },
            ToolStat {
                tool_name: "body_brief".to_string(),
                calls: 10,
                errors: 0,
                total_ms: 100.0,
            },
        ];
        let insights = compute_insights(
            &rows,
            &tool_stats,
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        let s2 = find_insight(&insights, "S2").expect("应触发 S2 耗时集中洞察");
        assert!(s2.evidence.contains("body_memory_search"));
    }

    #[test]
    fn test_insight_s3_error_concentration() {
        let rows = vec![default_row("s-1")];
        let mut agents = HashMap::new();
        agents.insert(
            "agent-bad".to_string(),
            AgentStat {
                calls: 10,
                errors: 5,
                samples: Vec::new(),
            },
        );
        let insights = compute_insights(
            &rows,
            &[],
            &agents,
            60,
            &SessionInsightThresholds::default(),
        );
        let s3 = find_insight(&insights, "S3").expect("应触发 S3 错误集中洞察");
        assert_eq!(s3.severity, "critical");
        assert!(s3.evidence.contains("50.0%"), "证据应含错误率: {}", s3.evidence);
    }

    #[test]
    fn test_insight_s4_watermark_emergency() {
        let rows = vec![make_row(
            "s-wm",
            "agent-a",
            SessionStatus::Active,
            3,
            1,
            0,
            10,
            10.0,
            1,
            20,
            1.0,
            None,
            WatermarkLevel::Emergency,
        )];
        let insights = compute_insights(
            &rows,
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        let s4 = find_insight(&insights, "S4").expect("应触发 S4 水位告警");
        assert_eq!(s4.severity, "critical");
    }

    #[test]
    fn test_insight_s5_degrading_agent() {
        let rows = vec![default_row("s-1")];
        let mut agents = HashMap::new();
        agents.insert(
            "agent-slow".to_string(),
            AgentStat {
                calls: 6,
                errors: 0,
                samples: vec![
                    (100, 10_000, false),
                    (150, 12_000, false),
                    (200, 11_000, false),
                    (300, 80_000, false),
                    (350, 90_000, false),
                    (400, 95_000, false),
                ],
            },
        );
        let insights = compute_insights(
            &rows,
            &[],
            &agents,
            600,
            &SessionInsightThresholds::default(),
        );
        let s5 = find_insight(&insights, "S5").expect("应触发 S5 延迟恶化洞察");
        assert_eq!(s5.severity, "warn");
        assert!(s5.evidence.contains("agent-slow"));
    }

    #[test]
    fn test_insight_s5_ignores_small_sample_and_tiny_delta() {
        let rows = vec![default_row("s-1")];
        let mut agents = HashMap::new();
        // 样本不足（4 个）+ 绝对劣化幅度极小（1ms）：均不应误报
        agents.insert(
            "agent-noise".to_string(),
            AgentStat {
                calls: 4,
                errors: 0,
                samples: vec![
                    (100, 4_000, false),
                    (200, 4_000, false),
                    (300, 4_500, false),
                    (400, 4_100, false),
                ],
            },
        );
        let insights = compute_insights(
            &rows,
            &[],
            &agents,
            600,
            &SessionInsightThresholds::default(),
        );
        assert!(
            find_insight(&insights, "S5").is_none(),
            "样本不足/幅度过小不应触发 S5: {:?}",
            insights.iter().map(|i| &i.rule_id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_insight_s6_subagent_fanout() {
        let rows = vec![
            make_row(
                "child-1",
                "agent-a",
                SessionStatus::Active,
                2,
                1,
                0,
                10,
                5.0,
                1,
                10,
                1.0,
                Some("parent-1"),
                WatermarkLevel::Normal,
            ),
            make_row(
                "child-2",
                "agent-a",
                SessionStatus::Active,
                2,
                1,
                0,
                10,
                5.0,
                1,
                10,
                1.0,
                Some("parent-1"),
                WatermarkLevel::Normal,
            ),
            make_row(
                "child-3",
                "agent-a",
                SessionStatus::Active,
                2,
                1,
                0,
                10,
                5.0,
                1,
                10,
                1.0,
                Some("parent-1"),
                WatermarkLevel::Normal,
            ),
        ];
        let insights = compute_insights(
            &rows,
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        let s6 = find_insight(&insights, "S6").expect("应触发 S6 扇出洞察");
        assert_eq!(s6.severity, "info");
        assert!(s6.evidence.contains("3"), "证据应含子会话数: {}", s6.evidence);
    }

    #[test]
    fn test_insight_s7_long_running_and_s8_low_throughput() {
        let rows = vec![make_row(
            "s-long",
            "agent-a",
            SessionStatus::Active,
            30,
            10,
            0,
            10,
            10.0,
            1,
            7200,
            15.0,
            None,
            WatermarkLevel::Normal,
        )];
        let insights = compute_insights(
            &rows,
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        assert!(find_insight(&insights, "S7").is_some(), "应触发 S7 长时会话");
        assert!(
            find_insight(&insights, "S8").is_some(),
            "应触发 S8 吞吐偏低"
        );
    }

    #[test]
    fn test_insight_no_data_when_window_empty() {
        let insights = compute_insights(
            &[],
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        assert_eq!(insights.len(), 1);
        assert_eq!(insights[0].rule_id, "S0");
        assert_eq!(insights[0].severity, "info");
    }

    #[test]
    fn test_health_score_deductions_are_reproducible() {
        let rows = vec![
            make_row(
                "s-err",
                "agent-a",
                SessionStatus::Error,
                10,
                5,
                5,
                10,
                10.0,
                1,
                20,
                1.0,
                None,
                WatermarkLevel::Emergency,
            ),
            make_row(
                "s-stall",
                "agent-b",
                SessionStatus::Idle,
                10,
                5,
                0,
                10,
                10.0,
                600,
                700,
                1.0,
                None,
                WatermarkLevel::Normal,
            ),
        ];
        let insights = compute_insights(
            &rows,
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        let health = compute_health(
            &rows,
            &insights,
            &SessionInsightThresholds::default(),
            60,
        );
        assert!(health.score < 100, "有扣分项时健康分应低于 100");
        assert!(health.score >= 40, "扣分上限合计 100，实际应更高: {}", health.score);
        assert!(!health.deductions.is_empty());
        assert!(health.formula.contains("score = 100"));

        // 健康会话应满分
        let clean = vec![default_row("s-ok")];
        let clean_insights = compute_insights(
            &clean,
            &[],
            &HashMap::new(),
            60,
            &SessionInsightThresholds::default(),
        );
        let clean_health = compute_health(
            &clean,
            &clean_insights,
            &SessionInsightThresholds::default(),
            60,
        );
        assert_eq!(clean_health.score, 100);
        assert!(clean_health.deductions.is_empty());
    }

    fn insert_audit_at(
        storage: &Storage,
        session_id: &str,
        agent_id: &str,
        target_id: &str,
        outcome: &str,
        elapsed_us: i64,
        secs_ago: i64,
    ) {
        let ts = (chrono::Utc::now() - chrono::Duration::seconds(secs_ago))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let ev = crate::storage::models::AuditEventRecord {
            event_id: uuid::Uuid::new_v4().to_string(),
            trace_id: uuid::Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: agent_id.to_string(),
            source_channel: "mcp".to_string(),
            category: "mcp_call".to_string(),
            action: "call".to_string(),
            target_type: "tool".to_string(),
            target_id: target_id.to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us,
            evidence_sha256: "deadbeef".to_string(),
            created_at: ts,
        };
        storage.insert_audit_event(&ev).expect("insert_audit_event");
    }

    #[test]
    fn test_dashboard_ignores_events_outside_window() {
        let provider = SqliteStorageProvider::open_in_memory().expect("in-memory sqlite");
        provider.init().expect("init");
        let storage = Storage::new(std::sync::Arc::new(provider));

        // 窗口外（10 分钟前）的超慢调用：不应污染窗口内的工具耗时聚合
        insert_audit_at(
            &storage,
            "s-old",
            "agent-old",
            "old_slow_tool",
            "success",
            5_000_000,
            600,
        );
        // 窗口内的两条普通调用
        insert_audit_at(&storage, "s-new", "agent-new", "new_tool", "success", 1_000, 1);
        insert_audit_at(&storage, "s-new", "agent-new", "new_tool", "success", 2_000, 1);

        let dash = build_session_dashboard(storage.provider().as_ref(), 60, 50, 5);
        assert_eq!(dash.total_sessions, 1, "仅窗口内会话应被统计");
        assert!(
            !dash.insights.iter().any(|i| i.rule_id == "S2"),
            "窗口外的超慢工具不应触发 S2 耗时集中: {:?}",
            dash.insights
                .iter()
                .map(|i| i.rule_id.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_build_session_dashboard_end_to_end() {        let provider = SqliteStorageProvider::open_in_memory().expect("in-memory sqlite");
        provider.init().expect("init");
        let storage = Storage::new(std::sync::Arc::new(provider));

        let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        for i in 0..3 {
            let ev = crate::storage::models::AuditEventRecord {
                event_id: uuid::Uuid::new_v4().to_string(),
                trace_id: uuid::Uuid::new_v4().to_string(),
                session_id: format!("sess-{}", i),
                domain: "IN_AGENT".to_string(),
                actor_kind: "agent_session".to_string(),
                actor_id: format!("agent-{}", i),
                source_channel: "mcp".to_string(),
                category: "mcp_call".to_string(),
                action: "call".to_string(),
                target_type: "tool".to_string(),
                target_id: format!("tool-{}", i),
                concurrency_mode: None,
                outcome: if i == 2 { "failed".to_string() } else { "success".to_string() },
                before_after_delta: serde_json::json!({"out_bytes": 400}),
                elapsed_us: 1000 * (i as i64 + 1),
                evidence_sha256: "deadbeef".to_string(),
                created_at: now.clone(),
            };
            storage.insert_audit_event(&ev).expect("insert_audit_event");
        }

        let dash = build_session_dashboard(storage.provider().as_ref(), 60, 50, 5);
        assert_eq!(dash.total_sessions, 3);
        assert_eq!(dash.total_events, 3);
        assert_eq!(dash.total_errors, 1);
        assert_eq!(dash.rankings.len(), 5);
        assert_eq!(dash.rankings[0].dim, "slowest");
        assert!(!dash.rankings[0].entries.is_empty());
        assert!(dash.health.score <= 100);
        assert!(dash.generated_at.contains('T'));
    }
}
