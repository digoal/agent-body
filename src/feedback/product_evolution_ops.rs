//! 产品自我进化可观测性：聚类、采纳分析、信号提取、渲染、策略分类与 `body_state` 分发。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Result};
use serde_json::Value;

use super::product_evolution::{
    AdoptionBreakdown, ClaimStatus, ClaimVerdict, EvalInputs, EvolutionSignal, FailureCluster,
    ProductEvolutionEngine, ProductEvolutionReport,
};
use crate::api::mcp_schemas::all_tool_schemas;
use crate::body::envelope::AutonomyLevel;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::storage::models::{AuditEventRecord, EffectivenessSummary};
use crate::storage::Storage;

const CORE_CLI_COMMANDS: &[&str] = &[
    "status", "brief", "place", "env", "memory", "mcp", "daemon", "changes", "close", "gc",
    "fact", "asset", "links", "storage", "init", "coordination", "preflight", "web", "hooks",
    "distill", "analytics", "mcp-catalog", "skill", "service", "mesh", "bench", "feedback",
    "audit", "body",
];

/// 将 `body_state` 进化可观测性子动作映射为本体自治等级。
pub fn classify_body_state_evolution_action(action: &str) -> Option<AutonomyLevel> {
    match action {
        "evolution_obs" => Some(AutonomyLevel::L0Observe),
        "evolution_snapshot" => Some(AutonomyLevel::L1Autonomic),
        _ => None,
    }
}

/// Policy classifier forwarded from `src/body/policy.rs`.
/// 只读 `evolution_obs` (L0Observe) 返回 `None` 放行，`evolution_snapshot` (L1Autonomic) 返回受策略包络校验的动作元组。
pub fn classify_body_state_evolution_policy_action(
    action: &str,
    _args: &Value,
) -> Option<(String, Option<String>, bool)> {
    match classify_body_state_evolution_action(action)? {
        AutonomyLevel::L0Observe => None,
        AutonomyLevel::L1Autonomic | AutonomyLevel::L2Supervised | AutonomyLevel::L3Forbidden => {
            Some((action.to_string(), None, false))
        }
    }
}

/// 分发 `body_state(action="evolution_obs" | "evolution_snapshot")`。
pub fn dispatch_body_state_evolution_action(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Result<String> {
    let window = args.get("window").and_then(Value::as_str).unwrap_or("7d");
    let history_limit = args
        .get("history_limit")
        .or_else(|| args.get("limit"))
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, 100))
        .unwrap_or(10);
    match action {
        "evolution_obs" => {
            let report = ProductEvolutionEngine::evaluate(storage, window, history_limit);
            Ok(serde_json::to_string_pretty(&report)?)
        }
        "evolution_snapshot" => {
            let mut report = ProductEvolutionEngine::evaluate(storage, window, history_limit);
            let snapshot_id = ProductEvolutionEngine::save_snapshot(storage, &report)?;
            report.recent_snapshots = ProductEvolutionEngine::list_snapshots(storage, history_limit);
            Ok(serde_json::to_string_pretty(&serde_json::json!({
                "snapshot_id": snapshot_id,
                "report": report,
            }))?)
        }
        _ => bail!("未知产品自我进化 body_state action: {}", action),
    }
}

fn status_badge(status: ClaimStatus) -> &'static str {
    match status {
        ClaimStatus::Pass => "PASS",
        ClaimStatus::Partial => "PARTIAL",
        ClaimStatus::Miss => "MISS",
        ClaimStatus::InsufficientData => "NO_DATA",
    }
}

/// 将 `ProductEvolutionReport` 渲染为简洁易读的 Markdown 表格。
pub fn render_evolution_markdown(report: &ProductEvolutionReport) -> String {
    let mut lines = vec![
        format!("# 产品自我进化观测报告 ({})", report.window),
        format!(
            "- **生成时间**: `{}` | **综合就绪分**: `{:.1}/100` (`{}`)",
            report.generated_at, report.overall_readiness_score, report.overall_verdict
        ),
        format!(
            "- **断言统计**: PASS={} | PARTIAL={} | MISS={} | NO_DATA={} | **开放信号**: {}",
            report.claim_counts.pass, report.claim_counts.partial, report.claim_counts.miss,
            report.claim_counts.insufficient_data, report.signals.len()
        ),
    ];
    if let Some(ref tr) = report.trend {
        lines.push(format!(
            "- **趋势差分 (vs `{}`)**: score `{:+.1}` | net_tokens `{:+}` | regressions={} | improvements={}",
            tr.previous_snapshot_at, tr.readiness_score_delta, tr.net_tokens_saved_delta,
            tr.regressions.len(), tr.improvements.len()
        ));
    }
    lines.push(String::new());
    lines.push("| 断言 | 状态 | 得分 | 样本 | 实测摘要 | 差距说明 |".to_string());
    lines.push("| --- | --- | ---: | ---: | --- | --- |".to_string());
    for c in &report.claims {
        lines.push(format!(
            "| `{}` {} | `{}` | {:.1} | {} | {} | {} |",
            c.id, c.name, status_badge(c.status), c.score_pct, c.sample_size,
            c.observed_summary.replace('|', "/"), c.gap_summary.replace('|', "/")
        ));
    }
    if !report.missing_capability_clusters.is_empty() {
        lines.push(String::new());
        lines.push("## 高频缺失能力聚类".to_string());
        lines.push("| 动作 | 特征签名 | 次数 | 建议能力 |".to_string());
        lines.push("| --- | --- | ---: | --- |".to_string());
        for cl in &report.missing_capability_clusters {
            lines.push(format!("| `{}` | `{}` | {} | {} |", cl.action, cl.signature, cl.count, cl.suggested_capability));
        }
    }
    if !report.signals.is_empty() {
        lines.push(String::new());
        lines.push("## 进化信号队列".to_string());
        for sig in report.signals.iter().take(12) {
            lines.push(format!(
                "- **[{}]** (`{}`) {} — {} _(建议: {})_",
                sig.priority, sig.category, sig.title, sig.evidence, sig.suggested_fix
            ));
        }
    }
    let tc = &report.telemetry_coverage;
    lines.push(String::new());
    lines.push(format!(
        "> 遥测覆盖: audit={} | ledger={} | hook_telemetry={} | rx_inj={} (unknown={}) | checkpoints={} | active_mem={} | bench={}",
        tc.audit_events, tc.effectiveness_entries, tc.hook_telemetry_events, tc.prescription_injections,
        tc.prescription_unknown_injections, tc.body_checkpoints, tc.active_memories, tc.benchmark_runs
    ));
    lines.push(format!(
        "> 采纳覆盖: CLI active={}/{} | MCP active={}/{}",
        report.adoption.active_cli_commands.len(),
        report.adoption.active_cli_commands.len() + report.adoption.dark_cli_commands.len(),
        report.adoption.active_mcp_tools.len(),
        report.adoption.active_mcp_tools.len() + report.adoption.dark_mcp_tools.len()
    ));
    lines.join("\n")
}

fn extract_error_snippet(ev: &AuditEventRecord) -> String {
    if let Some(obj) = ev.before_after_delta.as_object() {
        for key in ["error", "error_summary", "message", "detail", "reason", "snippet"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                return truncate_utf8_bytes(s.trim(), 120);
            }
        }
    }
    if !ev.target_id.trim().is_empty() {
        return truncate_utf8_bytes(ev.target_id.trim(), 120);
    }
    truncate_utf8_bytes(&ev.before_after_delta.to_string(), 120)
}

fn classify_failure_signature(action: &str, snippet: &str) -> (&'static str, &'static str) {
    let (lower, act) = (snippet.to_ascii_lowercase(), action.to_ascii_lowercase());
    if act.contains("edit")
        && (lower.contains("target") || lower.contains("not found") || lower.contains("no edits") || lower.contains("old_string") || lower.contains("mismatch"))
    {
        return ("edit_file_target_mismatch", "edit_file 失配自愈处方 + 局部锚点重读");
    }
    if act.contains("command") || act.contains("bash") || act.contains("shell") {
        if lower.contains("truncated") || lower.contains("context canceled") || lower.contains("timeout") || lower.contains("timed out") {
            return ("cmd_timeout_or_truncated", "高频命令失败规则库扩展");
        }
        if lower.contains("exit 1") || lower.contains("exit code 1") || lower.contains("status 1") {
            return ("cmd_exit_1", "高频命令失败规则库扩展");
        }
    }
    if lower.contains("not found") || lower.contains("no such file") {
        return ("path_not_found", "路径纠错与模糊匹配提示");
    }
    ("generic_failure", "补充该动作失败特征到 AOPCC 自愈处方库")
}

pub(super) fn cluster_recovery_failures(events: &[AuditEventRecord]) -> Vec<FailureCluster> {
    let mut map: BTreeMap<(String, String), FailureCluster> = BTreeMap::new();
    for ev in events.iter().filter(|e| e.category == "hook_post_recovery" && e.outcome == "failed") {
        let snippet = extract_error_snippet(ev);
        let (sig, cap) = classify_failure_signature(&ev.action, &snippet);
        let entry = map.entry((ev.action.clone(), sig.to_string())).or_insert_with(|| FailureCluster {
            category: ev.category.clone(), action: ev.action.clone(), signature: sig.to_string(),
            count: 0, sample_snippet: snippet, suggested_capability: cap.to_string(),
        });
        entry.count += 1;
    }
    let mut clusters: Vec<_> = map.into_values().collect();
    clusters.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.action.cmp(&b.action)));
    clusters.truncate(10);
    clusters
}

pub(super) fn compute_adoption(events: &[AuditEventRecord], eff: &EffectivenessSummary) -> AdoptionBreakdown {
    let all_mcp: BTreeSet<String> = all_tool_schemas().into_iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_string)).collect();
    let (mut seen_cli, mut seen_mcp) = (BTreeSet::new(), BTreeSet::new());
    let mut channels: BTreeMap<String, usize> = BTreeMap::new();
    for ev in events {
        if !ev.source_channel.trim().is_empty() { *channels.entry(ev.source_channel.clone()).or_insert(0) += 1; }
        if ev.actor_kind == "cli_user" || ev.category == "cli_command" || ev.source_channel.starts_with("cli") {
            let cmd = ev.action.split([':', ' ', '/']).next().unwrap_or("").trim().to_ascii_lowercase();
            if CORE_CLI_COMMANDS.contains(&cmd.as_str()) { seen_cli.insert(cmd); }
        }
        if (ev.actor_kind == "mcp_client" || ev.action.starts_with("body_")) && all_mcp.contains(&ev.action) {
            seen_mcp.insert(ev.action.clone());
        }
        if all_mcp.contains(&ev.target_id) { seen_mcp.insert(ev.target_id.clone()); }
    }
    for rec in &eff.recent_events {
        if all_mcp.contains(&rec.tool_or_action) { seen_mcp.insert(rec.tool_or_action.clone()); }
    }
    let (mut active_cli_commands, mut dark_cli_commands) = (Vec::new(), Vec::new());
    for cmd in CORE_CLI_COMMANDS {
        if seen_cli.contains(*cmd) { active_cli_commands.push((*cmd).to_string()); } else { dark_cli_commands.push((*cmd).to_string()); }
    }
    let (mut active_mcp_tools, mut dark_mcp_tools) = (Vec::new(), Vec::new());
    for tool in &all_mcp {
        if seen_mcp.contains(tool) { active_mcp_tools.push(tool.clone()); } else { dark_mcp_tools.push(tool.clone()); }
    }
    let mut top_channels: Vec<_> = channels.into_iter().collect();
    top_channels.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top_channels.truncate(10);
    AdoptionBreakdown { active_cli_commands, dark_cli_commands, active_mcp_tools, dark_mcp_tools, top_channels }
}

pub(super) fn collect_signals(
    claims: &[ClaimVerdict], clusters: &[FailureCluster], inputs: &EvalInputs,
    adoption: &AdoptionBreakdown, unknown_inj: usize,
) -> Vec<EvolutionSignal> {
    let mut signals = Vec::new();
    for c in claims {
        match c.status {
            ClaimStatus::Miss => signals.push(EvolutionSignal {
                priority: "P0".to_string(), category: "unmet_claim".to_string(),
                signal_id: format!("claim-{}", c.id), title: format!("断言未达标: {}", c.name),
                evidence: format!("{} | {}", c.observed_summary, c.gap_summary),
                impact_estimate: "直接损害核心产品承诺".to_string(), suggested_fix: c.recommended_action.clone(),
            }),
            ClaimStatus::Partial => signals.push(EvolutionSignal {
                priority: "P1".to_string(), category: "unmet_claim".to_string(),
                signal_id: format!("claim-{}", c.id), title: format!("断言部分达标: {}", c.name),
                evidence: format!("{} | {}", c.observed_summary, c.gap_summary),
                impact_estimate: "存在稳定改进空间".to_string(), suggested_fix: c.recommended_action.clone(),
            }),
            ClaimStatus::InsufficientData if c.id == "C7_SHADOW_AB_FALSIFICATION" => signals.push(EvolutionSignal {
                priority: "P1".to_string(), category: "optimization".to_string(),
                signal_id: "shadow-ab-samples".to_string(), title: "Shadow A/B 样本不足以证伪".to_string(),
                evidence: c.gap_summary.clone(), impact_estimate: "防止在无统计置信度下盲目放量".to_string(),
                suggested_fix: c.recommended_action.clone(),
            }),
            _ => {}
        }
    }
    for cl in clusters.iter().take(5) {
        signals.push(EvolutionSignal {
            priority: "P1".to_string(), category: "missing_capability".to_string(),
            signal_id: format!("cluster-{}-{}", cl.action, cl.signature),
            title: format!("高频自愈失配: {} ({})", cl.action, cl.signature),
            evidence: format!("出现 {} 次 | 样本: {}", cl.count, cl.sample_snippet),
            impact_estimate: "直接拉高 C2_AOPCC_RECOVERY_RATE".to_string(), suggested_fix: cl.suggested_capability.clone(),
        });
    }
    let mut failing_endpoints: BTreeMap<String, usize> = BTreeMap::new();
    for ev in inputs.audit_events.iter().filter(|e| e.category == "web_api" && matches!(e.outcome.as_str(), "failed" | "error")) {
        let key = if ev.target_id.trim().is_empty() { ev.action.clone() } else { ev.target_id.clone() };
        *failing_endpoints.entry(key).or_insert(0) += 1;
    }
    for (ep, count) in failing_endpoints.into_iter().filter(|(_, n)| *n >= 3) {
        signals.push(EvolutionSignal {
            priority: "P1".to_string(), category: "optimization".to_string(),
            signal_id: format!("web-fail-{}", ep), title: format!("Web API 高频失败端点: {}", ep),
            evidence: format!("窗口内失败 {} 次", count), impact_estimate: "改善 C8 运行时可靠性".to_string(),
            suggested_fix: "检查该端点错误日志并补充回归测试".to_string(),
        });
    }
    if unknown_inj > 0 {
        signals.push(EvolutionSignal {
            priority: "P2".to_string(), category: "optimization".to_string(),
            signal_id: "rx-unknown-source".to_string(), title: "存在未归因的处方注入文本".to_string(),
            evidence: format!("{} 条 prescription_injections 标记为 unknown", unknown_inj),
            impact_estimate: "提高 C1 注入税归因精度".to_string(),
            suggested_fix: "为对应注入模板补充 [agent-body ...] 标记并更新 classify_injection_source".to_string(),
        });
    }
    if adoption.dark_cli_commands.len() >= 10 || adoption.dark_mcp_tools.len() >= 15 {
        signals.push(EvolutionSignal {
            priority: "P2".to_string(), category: "dark_feature".to_string(),
            signal_id: "dark-feature-surface".to_string(), title: "存在大量未活跃 CLI/MCP 能力面".to_string(),
            evidence: format!("暗特性 CLI={}, MCP={}", adoption.dark_cli_commands.len(), adoption.dark_mcp_tools.len()),
            impact_estimate: "收敛文档与默认暴露面可降低认知与工具税".to_string(),
            suggested_fix: "评估低频能力是否保持 deferred 或收敛文档入口".to_string(),
        });
    }
    signals
}
