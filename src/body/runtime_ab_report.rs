//! Shadow A/B 事件落盘记录与诚实收益/回退聚合报告 (Phase 58 · ISSUE #43)

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::body::runtime_ab::ShadowAbComparison;
use crate::config::{Config, McpToolProfile};
use crate::scanner::metadata::SecretRedactor;
use crate::storage::models::AuditQueryFilter;
use crate::storage::Storage;

/// 按观测类别分组统计
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbKindStats {
    pub kind: String,
    pub comparisons: usize,
    pub body_wins: usize,
    pub ties: usize,
    pub regressions: usize,
    pub stale_hits: usize,
    pub avg_live_us: f64,
    pub avg_body_us: f64,
    pub avg_token_savings_pct: f64,
    pub avg_recall_vs_live_pct: f64,
}

/// 真实世界 A/B 对照汇总报告（诚实披露正收益与帮倒忙场景）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbAnalysisReport {
    pub window: String,
    pub current_mode: String,
    pub current_mcp_profile: String,
    pub total_observations: usize,
    pub bypass_events: usize,
    pub shadow_comparisons: usize,
    pub body_wins: usize,
    pub ties: usize,
    pub body_regressions: usize,
    pub body_stale_incidents: usize,
    pub win_rate_pct: f64,
    pub regression_rate_pct: f64,
    pub avg_live_us: f64,
    pub avg_body_us: f64,
    pub avg_token_savings_pct: f64,
    pub avg_recall_vs_live_pct: f64,
    /// `"NET_POSITIVE"` | `"MIXED_NEEDS_TUNING"` | `"HURTING_INVESTIGATE"` | `"INSUFFICIENT_DATA"`
    pub verdict: String,
    pub verdict_summary: String,
    pub recommendations: Vec<String>,
    pub by_kind: Vec<AbKindStats>,
    pub worst_regressions: Vec<ShadowAbComparison>,
}

/// 记录一次 bypass 旁路直通事件，便于跨会话对照
pub(crate) fn record_bypass_event(
    storage: &Storage,
    channel: &str,
    operation: &str,
    session_id: &str,
    target: &str,
) {
    AuditLogger::record_best_effort(
        storage,
        AuditEventInput::in_agent(channel, "ab_shadow", "bypass_passthrough")
            .with_session(session_id)
            .with_actor("runtime_bypass")
            .with_target(operation, target)
            .with_concurrency_mode("bypass")
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "kind": operation,
                "mode": "bypass",
                "channel": channel,
            })),
    );
}

/// 记录 `shadow_ab` 下 Pre-Hook 的影子干预判定（用于统计拦截收益与潜在误伤）
pub(crate) fn record_hook_shadow(
    storage: &Storage,
    tool_name: &str,
    target: &str,
    would_block: bool,
    has_warnings: bool,
    elapsed_us: i64,
) {
    let verdict = if would_block || has_warnings {
        "body_win"
    } else {
        "tie"
    };
    let reason = if would_block {
        format!("Pre-Hook 捕获高危/阻断级风险 ({})", tool_name)
    } else if has_warnings {
        format!("Pre-Hook 发出前置冲突预警 ({})", tool_name)
    } else {
        format!("Pre-Hook 无冲突放行 ({})", tool_name)
    };
    let cmp = ShadowAbComparison {
        query: SecretRedactor::redact_single_line(target),
        kind: "hook_pre".to_string(),
        mode: "shadow_ab".to_string(),
        primary_served: "live".to_string(),
        live_elapsed_us: 0,
        body_elapsed_us: elapsed_us,
        live_tokens: 0,
        body_tokens: if has_warnings { 40 } else { 0 },
        live_hit_count: 0,
        body_hit_count: if has_warnings { 1 } else { 0 },
        overlap_count: 0,
        body_missed_count: 0,
        body_extra_count: if has_warnings { 1 } else { 0 },
        body_stale_count: 0,
        recall_vs_live_pct: 100.0,
        token_savings_pct: 0.0,
        verdict: verdict.to_string(),
        reason,
        live_sample_paths: vec![],
        body_sample_paths: if target.is_empty() {
            vec![]
        } else {
            vec![SecretRedactor::redact_single_line(target)]
        },
        hindering_flags: vec![],
        auto_healed_count: 0,
    };
    let delta_json = serde_json::to_value(&cmp).unwrap_or_else(|_| serde_json::json!({}));
    AuditLogger::record_best_effort(
        storage,
        AuditEventInput::in_agent("hook", "ab_shadow", "shadow_compare")
            .with_actor("shadow_ab_hook")
            .with_target("hook_tool", tool_name)
            .with_concurrency_mode("shadow_ab")
            .with_outcome(if would_block { "warn" } else { "success" })
            .with_elapsed_us(elapsed_us)
            .with_delta(delta_json),
    );
}

/// 记录 H5 乐观租约误导事件（复用 `audit_events`，无需新建表或 SPI）
pub(crate) fn record_lease_mislead_h5(storage: &Storage, target: &str, reason: &str, session_id: &str) {
    let cmp = ShadowAbComparison {
        query: SecretRedactor::redact_single_line(target),
        kind: "lease_mislead".to_string(),
        mode: "shadow_ab".to_string(),
        primary_served: "body".to_string(),
        live_elapsed_us: 0,
        body_elapsed_us: 0,
        live_tokens: 0,
        body_tokens: 0,
        live_hit_count: 0,
        body_hit_count: 1,
        overlap_count: 0,
        body_missed_count: 0,
        body_extra_count: 0,
        body_stale_count: 1,
        recall_vs_live_pct: 100.0,
        token_savings_pct: 0.0,
        verdict: "body_stale".to_string(),
        reason: SecretRedactor::redact_single_line(reason),
        live_sample_paths: vec![],
        body_sample_paths: vec![SecretRedactor::redact_single_line(target)],
        hindering_flags: vec!["H5_LEASE_MISLEAD".to_string()],
        auto_healed_count: 0,
    };
    let delta_json = serde_json::to_value(&cmp).unwrap_or_else(|_| serde_json::json!({}));
    AuditLogger::record_best_effort(
        storage,
        AuditEventInput::in_agent("ab_shadow", "ab_shadow", "shadow_compare")
            .with_session(session_id)
            .with_actor("shadow_ab_lease")
            .with_target("lease_h5", target)
            .with_concurrency_mode("shadow_ab")
            .with_outcome("warn")
            .with_delta(delta_json),
    );
}

/// 聚合 `audit_events` 中所有 `ab_shadow` 观察记录，输出诚实的收益/回退评估报告
pub(crate) fn build_ab_report(
    storage: &Storage,
    cfg: &Config,
    window: &str,
    limit: usize,
) -> Result<AbAnalysisReport> {
    let filter = AuditQueryFilter {
        category: Some("ab_shadow".to_string()),
        window: Some(window.to_string()),
        limit: limit.clamp(20, 2000),
        ..Default::default()
    };
    let events = storage.query_audit_events(&filter)?;

    let mut bypass_events = 0usize;
    let mut comparisons: Vec<ShadowAbComparison> = Vec::new();
    for ev in &events {
        if ev.action == "bypass_passthrough" {
            bypass_events += 1;
            continue;
        }
        if ev.action == "shadow_compare" {
            if let Ok(cmp) =
                serde_json::from_value::<ShadowAbComparison>(ev.before_after_delta.clone())
            {
                comparisons.push(cmp);
            }
        }
    }

    let shadow_comparisons = comparisons.len();
    let mut body_wins = 0usize;
    let mut ties = 0usize;
    let mut body_regressions = 0usize;
    let mut body_stale_incidents = 0usize;
    let mut sum_live_us = 0.0f64;
    let mut sum_body_us = 0.0f64;
    let mut sum_tok_save = 0.0f64;
    let mut sum_recall = 0.0f64;

    let mut groups: BTreeMap<String, Vec<&ShadowAbComparison>> = BTreeMap::new();
    let mut worst_regressions: Vec<ShadowAbComparison> = Vec::new();

    for cmp in &comparisons {
        match cmp.verdict.as_str() {
            "body_win" => body_wins += 1,
            "body_stale" => {
                body_stale_incidents += 1;
                worst_regressions.push(cmp.clone());
            }
            "body_regression" => {
                body_regressions += 1;
                worst_regressions.push(cmp.clone());
            }
            _ => ties += 1,
        }
        sum_live_us += cmp.live_elapsed_us as f64;
        sum_body_us += cmp.body_elapsed_us as f64;
        sum_tok_save += cmp.token_savings_pct;
        sum_recall += cmp.recall_vs_live_pct;
        groups.entry(cmp.kind.clone()).or_default().push(cmp);
    }

    let denom = shadow_comparisons.max(1) as f64;
    let win_rate_pct = if shadow_comparisons > 0 {
        (body_wins as f64 / denom) * 100.0
    } else {
        0.0
    };
    let negative_cnt = body_regressions + body_stale_incidents;
    let regression_rate_pct = if shadow_comparisons > 0 {
        (negative_cnt as f64 / denom) * 100.0
    } else {
        0.0
    };

    let mut by_kind = Vec::new();
    for (kind, items) in groups {
        let n = items.len().max(1) as f64;
        let wins = items.iter().filter(|c| c.verdict == "body_win").count();
        let k_ties = items.iter().filter(|c| c.verdict == "tie").count();
        let k_reg = items.iter().filter(|c| c.verdict == "body_regression").count();
        let k_stale = items.iter().filter(|c| c.verdict == "body_stale").count();
        by_kind.push(AbKindStats {
            kind,
            comparisons: items.len(),
            body_wins: wins,
            ties: k_ties,
            regressions: k_reg,
            stale_hits: k_stale,
            avg_live_us: items.iter().map(|c| c.live_elapsed_us as f64).sum::<f64>() / n,
            avg_body_us: items.iter().map(|c| c.body_elapsed_us as f64).sum::<f64>() / n,
            avg_token_savings_pct: items.iter().map(|c| c.token_savings_pct).sum::<f64>() / n,
            avg_recall_vs_live_pct: items.iter().map(|c| c.recall_vs_live_pct).sum::<f64>() / n,
        });
    }

    let (verdict, verdict_summary) = if shadow_comparisons < 3 {
        (
            "INSUFFICIENT_DATA".to_string(),
            format!(
                "当前仅采集到 {} 次对照样本（至少建议 >= 3 次真实检索/任务后评估）",
                shadow_comparisons
            ),
        )
    } else if regression_rate_pct >= 25.0 || body_stale_incidents > 0 && regression_rate_pct >= 15.0
    {
        (
            "HURTING_INVESTIGATE".to_string(),
            format!(
                "检测到 {:.1}% 负面回退/陈旧命中率（回退={}, 陈旧={}），建议排查索引新鲜度或暂切 shadow/bypass",
                regression_rate_pct, body_regressions, body_stale_incidents
            ),
        )
    } else if win_rate_pct >= 50.0 && regression_rate_pct < 15.0 {
        (
            "NET_POSITIVE".to_string(),
            format!(
                "真实对照净正收益：胜率 {:.1}%，回退+陈旧率 {:.1}%，平均相对实时召回 {:.1}%",
                win_rate_pct,
                regression_rate_pct,
                sum_recall / denom
            ),
        )
    } else {
        (
            "MIXED_NEEDS_TUNING".to_string(),
            format!(
                "收益与摩擦并存：胜率 {:.1}%，平局 {}，负向 {:.1}%",
                win_rate_pct, ties, regression_rate_pct
            ),
        )
    };

    let mut recommendations = Vec::new();
    if body_stale_incidents > 0 {
        recommendations.push(
            "存在磁盘已删除但索引仍在召回的陈旧命中：建议立即执行 `agent-body feedback reconcile` 清理并核对 Watcher 监听目录。"
                .to_string(),
        );
    }
    if body_regressions > 0 {
        recommendations.push(
            "存在实时搜索命中但 FTS 漏召回的场景：建议对工作区执行 `agent-body asset scan <dir>` 或为 `body_asset_search` 补齐向量混合检索。"
                .to_string(),
        );
    }
    if cfg.effective_mcp_profile() == McpToolProfile::Full {
        recommendations.push(
            "当前 MCP Profile 为 `full`（43 工具全量 Schema）；建议切换 `mcp_profile = \"core\"` 削减 ~78% 工具定义上下文税。"
                .to_string(),
        );
    }
    if recommendations.is_empty() {
        recommendations.push("当前 A/B 观测健康，可继续保持 `shadow_ab` 或切回 `body_only`。".to_string());
    }

    worst_regressions.truncate(10);

    Ok(AbAnalysisReport {
        window: window.to_string(),
        current_mode: cfg.effective_runtime_mode().as_str().to_string(),
        current_mcp_profile: cfg.effective_mcp_profile().as_str().to_string(),
        total_observations: events.len(),
        bypass_events,
        shadow_comparisons,
        body_wins,
        ties,
        body_regressions,
        body_stale_incidents,
        win_rate_pct: (win_rate_pct * 10.0).round() / 10.0,
        regression_rate_pct: (regression_rate_pct * 10.0).round() / 10.0,
        avg_live_us: if shadow_comparisons > 0 {
            sum_live_us / denom
        } else {
            0.0
        },
        avg_body_us: if shadow_comparisons > 0 {
            sum_body_us / denom
        } else {
            0.0
        },
        avg_token_savings_pct: if shadow_comparisons > 0 {
            sum_tok_save / denom
        } else {
            0.0
        },
        avg_recall_vs_live_pct: if shadow_comparisons > 0 {
            sum_recall / denom
        } else {
            0.0
        },
        verdict,
        verdict_summary,
        recommendations,
        by_kind,
        worst_regressions,
    })
}
