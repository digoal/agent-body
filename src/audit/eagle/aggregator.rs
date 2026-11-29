//! 鹰眼三层聚合器：
//! - 微观 `session`：时间线概览、Top 工具、水位曲线、重复/重试片段、Skill/记忆召回统计
//! - 宏观 `agent`：按 `agent_id` 的日趋势、工具组合占比、失败率、Token 成本（无归属归入 `legacy`）
//! - 交互边 `edges`：LLM / MCP / A2A / Hook / Tool 五类边的调用量、P50/P95 时延、失败率、字节

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use super::{normalize_agent_id, EagleEvent, EagleKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Llm,
    Mcp,
    A2a,
    Hook,
    Tool,
}

impl EdgeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Llm => "llm",
            Self::Mcp => "mcp",
            Self::A2a => "a2a",
            Self::Hook => "hook",
            Self::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeStats {
    pub edge: EdgeKind,
    pub calls: u64,
    pub failures: u64,
    pub blocked: u64,
    pub fail_rate_pct: f64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub total_bytes: u64,
    pub est_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSummary {
    pub name: String,
    pub kind: String,
    pub calls: u64,
    pub failures: u64,
    pub out_bytes: u64,
    pub est_tokens: u64,
    pub distilled_calls: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatermarkPoint {
    pub seq: usize,
    pub ts: String,
    pub context_tokens: u64,
    pub usage_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionReport {
    pub session_id: String,
    pub agent_id: String,
    pub client: String,
    pub total_events: usize,
    pub llm_turns: u64,
    pub tool_calls: u64,
    pub checkpoints: u64,
    pub total_out_bytes: u64,
    pub total_est_tokens: u64,
    pub peak_context_tokens: u64,
    pub skills_read: Vec<String>,
    pub memory_recalls: u64,
    pub memory_zero_hits: u64,
    pub top_tools: Vec<ToolSummary>,
    pub watermark_curve: Vec<WatermarkPoint>,
    pub edges: Vec<EdgeStats>,
    pub unknown_events: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendBucket {
    /// YYYY-MM-DD（无时间戳时归入 `unknown`）
    pub date: String,
    pub calls: u64,
    pub failures: u64,
    pub out_bytes: u64,
    pub est_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentReport {
    pub agent_id: String,
    pub total_events: usize,
    pub sessions: usize,
    pub failure_rate_pct: f64,
    pub total_out_bytes: u64,
    pub total_est_tokens: u64,
    pub edges: Vec<EdgeStats>,
    pub top_tools: Vec<ToolSummary>,
    pub daily_trend: Vec<TrendBucket>,
}

/// 聚合五类交互边（LLM / MCP / A2A / Hook / Tool）
pub fn aggregate_edges(events: &[EagleEvent]) -> Vec<EdgeStats> {
    let mut map: HashMap<EdgeKind, Vec<&EagleEvent>> = HashMap::new();
    for e in events {
        let edge = match e.kind {
            EagleKind::LlmTurn => EdgeKind::Llm,
            EagleKind::Mcp | EagleKind::MemoryRecall => EdgeKind::Mcp,
            EagleKind::A2a => EdgeKind::A2a,
            EagleKind::Hook => EdgeKind::Hook,
            EagleKind::Tool | EagleKind::SkillRead => EdgeKind::Tool,
            EagleKind::Checkpoint | EagleKind::Unknown => continue,
        };
        map.entry(edge).or_default().push(e);
    }

    let order = [
        EdgeKind::Llm,
        EdgeKind::Mcp,
        EdgeKind::A2a,
        EdgeKind::Hook,
        EdgeKind::Tool,
    ];
    let mut out = Vec::new();
    for edge in order {
        let Some(list) = map.get(&edge) else {
            continue;
        };
        let calls = list.len() as u64;
        let failures = list.iter().filter(|e| !e.ok).count() as u64;
        let blocked = list.iter().filter(|e| e.blocked).count() as u64;
        let total_bytes: u64 = list.iter().map(|e| e.in_bytes + e.out_bytes).sum();
        let est_tokens: u64 = list.iter().map(|e| e.est_tokens).sum();
        let mut lat: Vec<u64> = list.iter().map(|e| e.elapsed_us).filter(|&x| x > 0).collect();
        lat.sort_unstable();
        let p50_us = percentile(&lat, 50);
        let p95_us = percentile(&lat, 95);
        out.push(EdgeStats {
            edge,
            calls,
            failures,
            blocked,
            fail_rate_pct: if calls > 0 {
                (failures as f64 / calls as f64) * 100.0
            } else {
                0.0
            },
            p50_us,
            p95_us,
            total_bytes,
            est_tokens,
        });
    }
    out
}

fn percentile(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

fn build_top_tools(events: &[EagleEvent], limit: usize) -> Vec<ToolSummary> {
    let mut map: HashMap<(String, String), ToolSummary> = HashMap::new();
    for e in events {
        if matches!(
            e.kind,
            EagleKind::LlmTurn | EagleKind::Checkpoint | EagleKind::Unknown
        ) {
            continue;
        }
        let key = (e.name.clone(), e.kind.as_str().to_string());
        let entry = map.entry(key).or_insert_with(|| ToolSummary {
            name: e.name.clone(),
            kind: e.kind.as_str().to_string(),
            calls: 0,
            failures: 0,
            out_bytes: 0,
            est_tokens: 0,
            distilled_calls: 0,
        });
        entry.calls += 1;
        if !e.ok {
            entry.failures += 1;
        }
        entry.out_bytes += e.out_bytes;
        entry.est_tokens += e.est_tokens;
        if e.distilled {
            entry.distilled_calls += 1;
        }
    }
    let mut list: Vec<ToolSummary> = map.into_values().collect();
    list.sort_by(|a, b| {
        b.out_bytes
            .cmp(&a.out_bytes)
            .then_with(|| b.calls.cmp(&a.calls))
            .then_with(|| a.name.cmp(&b.name))
    });
    if limit > 0 && list.len() > limit {
        list.truncate(limit);
    }
    list
}

/// 微观单会话聚合
pub fn aggregate_session(events: &[EagleEvent], context_window_tokens: u64) -> SessionReport {
    let win = context_window_tokens.max(1);
    let session_id = events
        .first()
        .map(|e| e.session_id.clone())
        .unwrap_or_else(|| "empty".to_string());
    let agent_id = events
        .first()
        .map(|e| normalize_agent_id(&e.agent_id))
        .unwrap_or_else(|| super::LEGACY_AGENT_ID.to_string());
    let client = events
        .first()
        .map(|e| e.client.clone())
        .unwrap_or_else(|| "unknown".to_string());

    let mut llm_turns = 0u64;
    let mut tool_calls = 0u64;
    let mut checkpoints = 0u64;
    let mut total_out_bytes = 0u64;
    let mut total_est_tokens = 0u64;
    let mut peak_context_tokens = 0u64;
    let mut skills_read = Vec::new();
    let mut memory_recalls = 0u64;
    let mut memory_zero_hits = 0u64;
    let mut unknown_events = 0u64;
    let mut watermark_curve = Vec::new();

    for (idx, e) in events.iter().enumerate() {
        total_out_bytes += e.out_bytes;
        total_est_tokens += e.est_tokens;
        match e.kind {
            EagleKind::LlmTurn => {
                llm_turns += 1;
                if let Some(ctx) = e.context_tokens {
                    if ctx > peak_context_tokens {
                        peak_context_tokens = ctx;
                    }
                    watermark_curve.push(WatermarkPoint {
                        seq: idx + 1,
                        ts: e.ts.clone(),
                        context_tokens: ctx,
                        usage_pct: (ctx as f64 / win as f64) * 100.0,
                    });
                }
            }
            EagleKind::Checkpoint => checkpoints += 1,
            EagleKind::SkillRead => {
                tool_calls += 1;
                if !skills_read.contains(&e.name) {
                    skills_read.push(e.name.clone());
                }
            }
            EagleKind::MemoryRecall => {
                tool_calls += 1;
                memory_recalls += 1;
                if e.hits == Some(0) {
                    memory_zero_hits += 1;
                }
            }
            EagleKind::Unknown => unknown_events += 1,
            _ => tool_calls += 1,
        }
    }

    SessionReport {
        session_id,
        agent_id,
        client,
        total_events: events.len(),
        llm_turns,
        tool_calls,
        checkpoints,
        total_out_bytes,
        total_est_tokens,
        peak_context_tokens,
        skills_read,
        memory_recalls,
        memory_zero_hits,
        top_tools: build_top_tools(events, 12),
        watermark_curve,
        edges: aggregate_edges(events),
        unknown_events,
    }
}

/// 宏观跨会话聚合（按 `agent_id` 过滤；空则全量按 `legacy` 或各自 ID 汇总）
pub fn aggregate_agent(events: &[EagleEvent], agent_filter: Option<&str>) -> AgentReport {
    let target_id = agent_filter.map(normalize_agent_id);
    let filtered: Vec<EagleEvent> = events
        .iter()
        .filter(|e| match &target_id {
            Some(aid) => &normalize_agent_id(&e.agent_id) == aid,
            None => true,
        })
        .cloned()
        .collect();

    let mut sessions = std::collections::HashSet::new();
    let mut daily: BTreeMap<String, TrendBucket> = BTreeMap::new();
    let mut failures = 0u64;
    let mut total_out_bytes = 0u64;
    let mut total_est_tokens = 0u64;

    for e in &filtered {
        if !e.session_id.is_empty() {
            sessions.insert(e.session_id.clone());
        }
        if !e.ok {
            failures += 1;
        }
        total_out_bytes += e.out_bytes;
        total_est_tokens += e.est_tokens;
        let date = if e.ts.len() >= 10 {
            e.ts[..10].to_string()
        } else {
            "unknown".to_string()
        };
        let b = daily.entry(date.clone()).or_insert_with(|| TrendBucket {
            date,
            calls: 0,
            failures: 0,
            out_bytes: 0,
            est_tokens: 0,
        });
        b.calls += 1;
        if !e.ok {
            b.failures += 1;
        }
        b.out_bytes += e.out_bytes;
        b.est_tokens += e.est_tokens;
    }

    let n = filtered.len() as u64;
    AgentReport {
        agent_id: target_id.unwrap_or_else(|| "all".to_string()),
        total_events: filtered.len(),
        sessions: sessions.len(),
        failure_rate_pct: if n > 0 {
            (failures as f64 / n as f64) * 100.0
        } else {
            0.0
        },
        total_out_bytes,
        total_est_tokens,
        edges: aggregate_edges(&filtered),
        top_tools: build_top_tools(&filtered, 15),
        daily_trend: daily.into_values().collect(),
    }
}
