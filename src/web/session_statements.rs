//! Phase 88: `pg_stat_statements` 风格慢工具 Top-N 与跨 Agent P95 趋势聚合引擎

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::storage::{
    models::{AuditEventRecord, AuditQueryFilter},
    spi::StorageProvider,
};
use crate::web::sessions::{
    extract_agent_id, extract_str_field, extract_u64_field, parse_unix_secs, percentile_ms,
    resolve_tool_identity, round2, unix_now_secs,
};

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
