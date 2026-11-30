//! Phase 90/91: 活跃会话摘要（`v$session` 对标）
//!
//! 从 Eagle 效能画像中拆出：会话级摘要与「会话级处方」是两个正交关注点，
//! 拆开后 `efficiency.rs` 与 `remedy.rs` 各自保持在 God File 红线以内。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::audit::eagle::efficiency::{event_ts, normalize_agent, percentile, scope_of, Scope};
use crate::storage::models::AuditEventRecord;

/// Phase 90: 活跃会话摘要（鹰眼视角：`v$session` 对标）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSessionBrief {
    /// 会话 ID
    pub session_id: String,
    /// Agent ID
    pub agent_id: String,
    /// 客户端标识
    pub client: String,
    /// 会话状态：active / idle / error
    pub status: String,
    /// 最近一次动作
    pub current_action: String,
    /// 最近事件时间（ISO 8601）
    pub last_event_at: String,
    /// 距最近事件的静默时长（秒）
    pub idle_secs: u64,
    /// 窗口内事件数
    pub event_count: u64,
    /// 失败/阻断数
    pub error_count: u64,
    /// 会话 P95 耗时（毫秒）
    pub p95_elapsed_ms: f64,
    /// 上下文水位
    pub watermark: String,
}

/// Phase 90: 构建活跃会话摘要
///
/// 只统计 Agent 作用域（`action` / `echo`）的事件；本体自身的 CLI/守护会话不计入。
pub fn build_active_session_briefs(
    events: &[&AuditEventRecord],
    now_secs: i64,
) -> Vec<ActiveSessionBrief> {
    struct SessAcc {
        agent_id: String,
        client: String,
        last_ts: i64,
        last_event_at: String,
        last_action: String,
        last_outcome: String,
        event_count: u64,
        error_count: u64,
        latencies_us: Vec<i64>,
    }
    let mut map: HashMap<String, SessAcc> = HashMap::new();

    for ev in events {
        if scope_of(&ev.category) == Scope::System {
            continue;
        }
        let ts = event_ts(&ev.created_at).unwrap_or(0);
        let client = ev
            .before_after_delta
            .get("agent_client")
            .and_then(|v| v.as_str())
            .unwrap_or(ev.source_channel.as_str())
            .to_string();
        let entry = map.entry(ev.session_id.clone()).or_insert_with(|| SessAcc {
            agent_id: normalize_agent(ev.actor_id.as_str()),
            client: client.clone(),
            last_ts: ts,
            last_event_at: ev.created_at.clone(),
            last_action: ev.action.clone(),
            last_outcome: ev.outcome.clone(),
            event_count: 0,
            error_count: 0,
            latencies_us: Vec::new(),
        });
        entry.event_count += 1;
        if ev.outcome == "failed" || ev.outcome == "blocked" {
            entry.error_count += 1;
        }
        entry.latencies_us.push(ev.elapsed_us.max(0));
        if ts >= entry.last_ts {
            entry.last_ts = ts;
            entry.last_event_at = ev.created_at.clone();
            entry.last_action = ev.action.clone();
            entry.last_outcome = ev.outcome.clone();
            entry.client = client;
        }
    }

    let mut briefs: Vec<ActiveSessionBrief> = map
        .into_iter()
        .map(|(session_id, acc)| {
            let mut lat = acc.latencies_us.clone();
            lat.sort_unstable();
            let idle_secs = (now_secs - acc.last_ts).max(0) as u64;
            let status = if acc.error_count > 0
                && (acc.last_outcome == "failed" || acc.last_outcome == "blocked")
                && idle_secs < 10
            {
                "error"
            } else if idle_secs < 5 {
                "active"
            } else {
                "idle"
            };
            ActiveSessionBrief {
                session_id,
                agent_id: acc.agent_id,
                client: acc.client,
                status: status.to_string(),
                current_action: acc.last_action,
                last_event_at: acc.last_event_at,
                idle_secs,
                event_count: acc.event_count,
                error_count: acc.error_count,
                p95_elapsed_ms: percentile(&lat, 0.95),
                watermark: "unknown".to_string(),
            }
        })
        .collect();

    briefs.sort_by(|a, b| {
        b.last_event_at
            .cmp(&a.last_event_at)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
    briefs
}
