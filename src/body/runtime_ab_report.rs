//! Shadow A/B 事件落盘记录与诚实收益/回退聚合报告 (Phase 58 · ISSUE #43)

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::body::runtime_ab::{
    classify_latency_regime, classify_query_shape, classify_scope_scale, ShadowAbComparison,
};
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

/// 按多维协变量分层统计（防止 Simpson 混杂反转掩盖局部回退）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbStratumStats {
    pub dimension: String,
    pub stratum: String,
    pub comparisons: usize,
    pub body_wins: usize,
    pub ties: usize,
    pub regressions: usize,
    pub stale_hits: usize,
    pub win_rate_pct: f64,
    pub regression_rate_pct: f64,
    pub avg_token_savings_pct: f64,
    pub avg_recall_vs_live_pct: f64,
}

/// Simpson 混杂反转告警
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimpsonReversalAlert {
    pub dimension: String,
    pub stratum: String,
    pub comparisons: usize,
    pub body_wins: usize,
    pub regressions: usize,
    pub stale_hits: usize,
    pub stratum_regression_rate_pct: f64,
    pub global_win_rate_pct: f64,
    pub opposing_stratum: String,
    pub opposing_win_rate_pct: f64,
    /// `"high"` | `"medium"`
    pub severity: String,
    pub message: String,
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
    #[serde(default)]
    pub by_stratum: Vec<AbStratumStats>,
    #[serde(default)]
    pub simpson_reversal_detected: bool,
    #[serde(default)]
    pub simpson_alerts: Vec<SimpsonReversalAlert>,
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

/// 仅真实检索对照（`asset_search`）参与胜率/均值/裁决与 Simpson 分层统计；
/// `hook_pre` / `lease_mislead` 等异构事件单独保留在 `by_kind` 与告警建议中，避免混杂污染。
fn is_retrieval_ab_kind(kind: &str) -> bool {
    kind == "asset_search"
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
        query_shape: "non_retrieval".to_string(),
        scope_scale: "non_retrieval".to_string(),
        latency_regime: "non_retrieval".to_string(),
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
        query_shape: "non_retrieval".to_string(),
        scope_scale: "non_retrieval".to_string(),
        latency_regime: "non_retrieval".to_string(),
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
            if let Ok(mut cmp) =
                serde_json::from_value::<ShadowAbComparison>(ev.before_after_delta.clone())
            {
                if is_retrieval_ab_kind(&cmp.kind) {
                    if cmp.query_shape.trim().is_empty() {
                        cmp.query_shape = classify_query_shape(&cmp.query);
                    }
                    if cmp.scope_scale.trim().is_empty() {
                        cmp.scope_scale =
                            classify_scope_scale(cmp.live_hit_count, cmp.body_hit_count);
                    }
                    if cmp.latency_regime.trim().is_empty() {
                        cmp.latency_regime = classify_latency_regime(cmp.live_elapsed_us);
                    }
                }
                comparisons.push(cmp);
            }
        }
    }

    let shadow_comparisons = comparisons.len();
    let mut retrieval_comparisons = 0usize;
    let mut lease_mislead_incidents = 0usize;
    let mut body_wins = 0usize;
    let mut ties = 0usize;
    let mut body_regressions = 0usize;
    let mut body_stale_incidents = 0usize;
    let mut sum_live_us = 0.0f64;
    let mut sum_body_us = 0.0f64;
    let mut sum_tok_save = 0.0f64;
    let mut sum_recall = 0.0f64;

    let mut groups: BTreeMap<String, Vec<&ShadowAbComparison>> = BTreeMap::new();
    let mut strata_groups: BTreeMap<(String, String), Vec<&ShadowAbComparison>> = BTreeMap::new();
    let mut worst_regressions: Vec<ShadowAbComparison> = Vec::new();

    for cmp in &comparisons {
        groups.entry(cmp.kind.clone()).or_default().push(cmp);
        if !is_retrieval_ab_kind(&cmp.kind) {
            if cmp.kind == "lease_mislead" {
                lease_mislead_incidents += 1;
            }
            if cmp.verdict == "body_stale" || cmp.verdict == "body_regression" {
                worst_regressions.push(cmp.clone());
            }
            continue;
        }
        retrieval_comparisons += 1;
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
        strata_groups
            .entry(("query_shape".to_string(), cmp.query_shape.clone()))
            .or_default()
            .push(cmp);
        strata_groups
            .entry(("scope_scale".to_string(), cmp.scope_scale.clone()))
            .or_default()
            .push(cmp);
        strata_groups
            .entry(("latency_regime".to_string(), cmp.latency_regime.clone()))
            .or_default()
            .push(cmp);
    }

    let denom = retrieval_comparisons.max(1) as f64;
    let win_rate_pct = if retrieval_comparisons > 0 {
        (body_wins as f64 / denom) * 100.0
    } else {
        0.0
    };
    let negative_cnt = body_regressions + body_stale_incidents;
    let regression_rate_pct = if retrieval_comparisons > 0 {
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

    let mut by_stratum = Vec::new();
    for ((dimension, stratum), items) in strata_groups {
        let count = items.len();
        let n = count.max(1) as f64;
        let wins = items.iter().filter(|c| c.verdict == "body_win").count();
        let s_ties = items.iter().filter(|c| c.verdict == "tie").count();
        let s_reg = items.iter().filter(|c| c.verdict == "body_regression").count();
        let s_stale = items.iter().filter(|c| c.verdict == "body_stale").count();
        let s_win_pct = ((wins as f64 / n) * 1000.0).round() / 10.0;
        let s_reg_pct = (((s_reg + s_stale) as f64 / n) * 1000.0).round() / 10.0;
        by_stratum.push(AbStratumStats {
            dimension,
            stratum,
            comparisons: count,
            body_wins: wins,
            ties: s_ties,
            regressions: s_reg,
            stale_hits: s_stale,
            win_rate_pct: s_win_pct,
            regression_rate_pct: s_reg_pct,
            avg_token_savings_pct: items.iter().map(|c| c.token_savings_pct).sum::<f64>() / n,
            avg_recall_vs_live_pct: items.iter().map(|c| c.recall_vs_live_pct).sum::<f64>() / n,
        });
    }

    let simpson_alerts = detect_simpson_reversals(
        retrieval_comparisons,
        win_rate_pct,
        regression_rate_pct,
        &by_stratum,
    );
    let simpson_reversal_detected = !simpson_alerts.is_empty();

    let (mut verdict, mut verdict_summary) = if retrieval_comparisons < 3 {
        (
            "INSUFFICIENT_DATA".to_string(),
            format!(
                "当前仅采集到 {} 次真实检索对照样本（含 {} 条异构事件，至少建议 >= 3 次 asset_search 对照后评估）",
                retrieval_comparisons,
                shadow_comparisons.saturating_sub(retrieval_comparisons)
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

    if simpson_reversal_detected && verdict == "NET_POSITIVE" {
        let has_high_stale = simpson_alerts
            .iter()
            .any(|a| a.severity == "high" && a.stale_hits > 0);
        verdict = if has_high_stale {
            "HURTING_INVESTIGATE".to_string()
        } else {
            "MIXED_NEEDS_TUNING".to_string()
        };
        if let Some(first) = simpson_alerts.first() {
            verdict_summary = format!(
                "检测到 Simpson 混杂反转（共 {} 处）：全局胜率 {:.1}% 掩盖了切片 `{}={}` 的 {:.1}% 回退/陈旧率，已阻断净正收益误判。",
                simpson_alerts.len(),
                win_rate_pct,
                first.dimension,
                first.stratum,
                first.stratum_regression_rate_pct
            );
        }
    }

    let mut recommendations = Vec::new();
    for alert in &simpson_alerts {
        recommendations.push(format!(
            "Simpson 反转告警 [{}]：切片 `{}={}` 回退率 {:.1}%（样本={}，胜={}，退={}，陈旧={}），与同维优势切片 `{}`（胜率 {:.1}%）相反，建议按该维度定向分流或调优。",
            alert.severity,
            alert.dimension,
            alert.stratum,
            alert.stratum_regression_rate_pct,
            alert.comparisons,
            alert.body_wins,
            alert.regressions,
            alert.stale_hits,
            alert.opposing_stratum,
            alert.opposing_win_rate_pct
        ));
    }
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
    if lease_mislead_incidents > 0 {
        recommendations.push(format!(
            "检测到 {} 次 H5 乐观租约误导事件（已隔离于检索胜率之外），建议排查 Watcher/写通失效链路并执行 `agent-body feedback reconcile`。",
            lease_mislead_incidents
        ));
    }
    if cfg.effective_mcp_profile() == McpToolProfile::Full {
        recommendations.push(
            "当前 MCP Profile 为 `full`（43 工具全量 Schema）；建议切换 `mcp_profile = \"core\"` 削减 ~92% 工具定义上下文税。"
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
        avg_live_us: if retrieval_comparisons > 0 {
            sum_live_us / denom
        } else {
            0.0
        },
        avg_body_us: if retrieval_comparisons > 0 {
            sum_body_us / denom
        } else {
            0.0
        },
        avg_token_savings_pct: if retrieval_comparisons > 0 {
            sum_tok_save / denom
        } else {
            0.0
        },
        avg_recall_vs_live_pct: if retrieval_comparisons > 0 {
            sum_recall / denom
        } else {
            0.0
        },
        verdict,
        verdict_summary,
        recommendations,
        by_kind,
        by_stratum,
        simpson_reversal_detected,
        simpson_alerts,
        worst_regressions,
    })
}

fn detect_simpson_reversals(
    shadow_comparisons: usize,
    global_win_rate_pct: f64,
    global_regression_rate_pct: f64,
    by_stratum: &[AbStratumStats],
) -> Vec<SimpsonReversalAlert> {
    if shadow_comparisons < 4
        || global_win_rate_pct < 50.0
        || global_win_rate_pct <= global_regression_rate_pct
    {
        return Vec::new();
    }

    let rounded_global_win = (global_win_rate_pct * 10.0).round() / 10.0;
    let mut alerts = Vec::new();

    for dim in ["query_shape", "scope_scale", "latency_regime"] {
        let dim_items: Vec<&AbStratumStats> =
            by_stratum.iter().filter(|s| s.dimension == dim).collect();
        let best_opposing = dim_items
            .iter()
            .filter(|s| s.comparisons >= 2 && s.body_wins > (s.regressions + s.stale_hits))
            .max_by(|a, b| {
                a.win_rate_pct
                    .total_cmp(&b.win_rate_pct)
                    .then_with(|| a.comparisons.cmp(&b.comparisons))
            })
            .copied();

        let Some(opposing) = best_opposing else {
            continue;
        };

        for s in dim_items {
            let neg = s.regressions + s.stale_hits;
            if s.comparisons >= 2 && s.regression_rate_pct >= 50.0 && neg > s.body_wins {
                let severity = if s.regression_rate_pct >= 75.0 || s.stale_hits > 0 {
                    "high"
                } else {
                    "medium"
                };
                let message = format!(
                    "聚合胜率 {:.1}% 被切片 `{}={}`（回归率 {:.1}%，样本={}）反转，与 `{}`（胜率 {:.1}%）相反",
                    rounded_global_win,
                    dim,
                    s.stratum,
                    s.regression_rate_pct,
                    s.comparisons,
                    opposing.stratum,
                    opposing.win_rate_pct
                );
                alerts.push(SimpsonReversalAlert {
                    dimension: dim.to_string(),
                    stratum: s.stratum.clone(),
                    comparisons: s.comparisons,
                    body_wins: s.body_wins,
                    regressions: s.regressions,
                    stale_hits: s.stale_hits,
                    stratum_regression_rate_pct: s.regression_rate_pct,
                    global_win_rate_pct: rounded_global_win,
                    opposing_stratum: opposing.stratum.clone(),
                    opposing_win_rate_pct: opposing.win_rate_pct,
                    severity: severity.to_string(),
                    message,
                });
            }
        }
    }

    alerts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;

    fn record_cmp(
        storage: &Storage,
        query: &str,
        verdict: &str,
        live_hits: usize,
        body_hits: usize,
        live_us: i64,
        omit_strata: bool,
    ) {
        let mut delta = serde_json::json!({
            "query": query,
            "kind": "asset_search",
            "mode": "shadow_ab",
            "primary_served": "live",
            "live_elapsed_us": live_us,
            "body_elapsed_us": 500,
            "live_tokens": 100,
            "body_tokens": 60,
            "live_hit_count": live_hits,
            "body_hit_count": body_hits,
            "overlap_count": body_hits.min(live_hits),
            "body_missed_count": if verdict == "body_regression" { 1 } else { 0 },
            "body_extra_count": if verdict == "body_win" { 1 } else { 0 },
            "body_stale_count": if verdict == "body_stale" { 1 } else { 0 },
            "recall_vs_live_pct": if verdict == "body_regression" { 0.0 } else { 100.0 },
            "token_savings_pct": 40.0,
            "verdict": verdict,
            "reason": "test fixture",
            "live_sample_paths": [],
            "body_sample_paths": [],
            "hindering_flags": [],
            "auto_healed_count": 0
        });
        if !omit_strata {
            delta["query_shape"] = serde_json::json!(classify_query_shape(query));
            delta["scope_scale"] = serde_json::json!(classify_scope_scale(live_hits, body_hits));
            delta["latency_regime"] = serde_json::json!(classify_latency_regime(live_us));
        }
        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::in_agent("ab_shadow", "ab_shadow", "shadow_compare")
                .with_actor("test")
                .with_target("ab_query", query)
                .with_concurrency_mode("shadow_ab")
                .with_outcome("success")
                .with_delta(delta),
        );
    }

    #[test]
    fn anti_simpson_blocks_false_net_positive_verdict() {
        let storage = Storage::open_in_memory().expect("open storage");
        let cfg = Config::default();

        // 14 exact_symbol wins + 2 natural_phrase regressions
        // Global: win_rate=87.5%, regression_rate=12.5% (< 15%) -> would be NET_POSITIVE without Simpson detection
        for i in 0..14 {
            record_cmp(
                &storage,
                &format!("FactEdgeRecord_{}", i),
                "body_win",
                3,
                3,
                2_000,
                false,
            );
        }
        record_cmp(&storage, "如何 优化 慢查询", "body_regression", 3, 1, 2_000, false);
        record_cmp(&storage, "怎么 排查 死锁", "body_regression", 3, 1, 2_000, false);

        let rep = build_ab_report(&storage, &cfg, "7d", 100).expect("build report");
        assert_eq!(rep.shadow_comparisons, 16);
        assert_eq!(rep.win_rate_pct, 87.5);
        assert_eq!(rep.regression_rate_pct, 12.5);
        assert!(rep.simpson_reversal_detected);
        assert_eq!(rep.verdict, "MIXED_NEEDS_TUNING");
        let q_alert = rep
            .simpson_alerts
            .iter()
            .find(|a| a.dimension == "query_shape" && a.stratum == "natural_phrase")
            .expect("must detect query_shape=natural_phrase reversal");
        assert_eq!(q_alert.stratum_regression_rate_pct, 100.0);
        assert_eq!(q_alert.opposing_stratum, "exact_symbol");
        assert_eq!(q_alert.severity, "high");
        assert!(rep.recommendations.iter().any(|r| r.contains("Simpson")));
    }

    #[test]
    fn consistent_strata_remain_net_positive_and_legacy_rows_classify() {
        let storage = Storage::open_in_memory().expect("open storage");
        let cfg = Config::default();

        // 4 exact_symbol wins + 4 natural_phrase wins (omitting strata fields to test legacy fallback)
        for i in 0..4 {
            record_cmp(
                &storage,
                &format!("symbol_name_{}", i),
                "body_win",
                2,
                2,
                3_000,
                true,
            );
            record_cmp(
                &storage,
                &format!("数据库 索引 优化 {}", i),
                "body_win",
                2,
                2,
                3_000,
                true,
            );
        }

        let rep = build_ab_report(&storage, &cfg, "7d", 100).expect("build report");
        assert_eq!(rep.shadow_comparisons, 8);
        assert!(!rep.simpson_reversal_detected);
        assert!(rep.simpson_alerts.is_empty());
        assert_eq!(rep.verdict, "NET_POSITIVE");
        assert!(rep
            .by_stratum
            .iter()
            .any(|s| s.dimension == "query_shape" && s.stratum == "exact_symbol" && s.comparisons == 4));
        assert!(rep
            .by_stratum
            .iter()
            .any(|s| s.dimension == "query_shape" && s.stratum == "natural_phrase" && s.comparisons == 4));
    }

    #[test]
    fn hook_pre_warnings_do_not_pollute_retrieval_win_rate_or_means() {
        let storage = Storage::open_in_memory().expect("open storage");
        let cfg = Config::default();

        for i in 0..4 {
            record_cmp(
                &storage,
                &format!("query_{}", i),
                "body_regression",
                3,
                1,
                4_000,
                false,
            );
        }
        for i in 0..10 {
            record_hook_shadow(&storage, "edit_file", &format!("/tmp/f{}.rs", i), false, true, 50);
        }
        record_lease_mislead_h5(&storage, "/tmp/stale.rs", "mtime changed", "sess-1");

        let rep = build_ab_report(&storage, &cfg, "7d", 100).expect("build report");
        assert_eq!(rep.shadow_comparisons, 15);
        assert_eq!(rep.body_wins, 0);
        assert_eq!(rep.body_regressions, 4);
        assert_eq!(rep.body_stale_incidents, 0);
        assert_eq!(rep.win_rate_pct, 0.0);
        assert_eq!(rep.regression_rate_pct, 100.0);
        assert!((rep.avg_live_us - 4_000.0).abs() < 1e-6);
        assert!((rep.avg_body_us - 500.0).abs() < 1e-6);
        assert!((rep.avg_recall_vs_live_pct - 0.0).abs() < 1e-6);
        assert_eq!(rep.verdict, "HURTING_INVESTIGATE");
        assert!(rep.by_kind.iter().any(|k| k.kind == "hook_pre" && k.comparisons == 10));
        assert!(rep.by_kind.iter().any(|k| k.kind == "lease_mislead" && k.comparisons == 1));
        assert!(rep.by_stratum.iter().all(|s| s.dimension != "kind"));
        assert!(rep.recommendations.iter().any(|r| r.contains("H5")));
    }

    #[test]
    fn only_hook_pre_events_report_insufficient_data() {
        let storage = Storage::open_in_memory().expect("open storage");
        let cfg = Config::default();

        for i in 0..5 {
            record_hook_shadow(&storage, "run_command", &format!("cmd_{}", i), true, true, 20);
        }

        let rep = build_ab_report(&storage, &cfg, "7d", 100).expect("build report");
        assert_eq!(rep.shadow_comparisons, 5);
        assert_eq!(rep.body_wins, 0);
        assert_eq!(rep.win_rate_pct, 0.0);
        assert_eq!(rep.verdict, "INSUFFICIENT_DATA");
    }

    #[test]
    fn hook_pre_does_not_mask_asset_search_simpson_reversal() {
        let storage = Storage::open_in_memory().expect("open storage");
        let cfg = Config::default();

        for i in 0..14 {
            record_cmp(
                &storage,
                &format!("FactEdgeRecord_{}", i),
                "body_win",
                3,
                3,
                2_000,
                false,
            );
        }
        record_cmp(&storage, "如何 优化 慢查询", "body_regression", 3, 1, 2_000, false);
        record_cmp(&storage, "怎么 排查 死锁", "body_regression", 3, 1, 2_000, false);
        for i in 0..8 {
            record_hook_shadow(&storage, "write_file", &format!("/tmp/w{}.rs", i), false, true, 15);
        }

        let rep = build_ab_report(&storage, &cfg, "7d", 100).expect("build report");
        assert_eq!(rep.shadow_comparisons, 24);
        assert_eq!(rep.win_rate_pct, 87.5);
        assert_eq!(rep.regression_rate_pct, 12.5);
        assert!(rep.simpson_reversal_detected);
        assert_eq!(rep.verdict, "MIXED_NEEDS_TUNING");
        assert!(rep.simpson_alerts.iter().all(|a| a.dimension != "kind"));
    }
}
