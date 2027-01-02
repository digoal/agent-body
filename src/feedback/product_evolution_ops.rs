//! 产品自我进化可观测性：聚类、采纳分析、信号提取、渲染、策略分类与 `body_state` 分发。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Result};
use serde_json::Value;

use super::product_evolution::{
    AdoptionBreakdown, ClaimStatus, ClaimVerdict, EvalInputs, EvolutionSignal, FailureCluster,
    ProductEvolutionEngine, ProductEvolutionReport,
};
use super::product_evolution_moats::{
    PILLAR_BASE_FLOOR, PILLAR_QUADRANT_A, PILLAR_QUADRANT_B, PILLAR_QUADRANT_C,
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

fn pillar_short_tag(pillar: &str) -> &'static str {
    match pillar {
        PILLAR_QUADRANT_B | "B" => "B",
        PILLAR_QUADRANT_C | "C" => "C",
        PILLAR_QUADRANT_A | "A" => "A",
        PILLAR_BASE_FLOOR | "FLOOR" => "FLOOR",
        _ => "-",
    }
}

/// 将 `ProductEvolutionReport` 渲染为 4 层终局罗盘 Markdown 报告。
pub fn render_evolution_markdown(report: &ProductEvolutionReport) -> String {
    let gr_status = if report.guardrails_tripped > 0 {
        format!("TRIPPED ({})", report.guardrails_tripped)
    } else {
        "OK (0 tripped)".to_string()
    };
    let total_claims = report.claims.len();
    let evaluated_claims = total_claims.saturating_sub(report.claim_counts.insufficient_data);
    let mut lines = vec![
        format!("# 产品自我进化观测报告 · 终局罗盘 ({})", report.window),
        format!(
            "- **评分模型**: `{}` | **生成时间**: `{}` | **综合就绪分**: `{:.1}/100` (`{}`) | **Layer 0 护栏**: `{}`",
            report.scoring_model, report.generated_at, report.overall_readiness_score,
            report.overall_verdict, gr_status
        ),
        format!(
            "- **数据覆盖**: `{}/{}` | **断言统计**: PASS={} | PARTIAL={} | MISS={} | NO_DATA={} | **决策队列**: {} | **开放信号**: {}",
            evaluated_claims, total_claims,
            report.claim_counts.pass, report.claim_counts.partial, report.claim_counts.miss,
            report.claim_counts.insufficient_data, report.decision_queue.len(), report.signals.len()
        ),
    ];
    if let Some(ref tr) = report.trend {
        lines.push(format!(
            "- **趋势差分 (vs `{}`)**: score `{:+.1}` | net_tokens `{:+}` | regressions={} | improvements={}",
            tr.previous_snapshot_at, tr.readiness_score_delta, tr.net_tokens_saved_delta,
            tr.regressions.len(), tr.improvements.len()
        ));
        if tr.model_changed {
            let note = tr.comparison_note.as_deref().unwrap_or(
                "评分模型已变更，分数不可直接按同口径作回归判定",
            );
            lines.push(format!("> ⚠️ **模型变更提示**: {}", note));
        }
    }

    if !report.pillar_scores.is_empty() {
        lines.push(String::new());
        lines.push("## 四象限支柱计分板 (Pillar Scoreboard)".to_string());
        lines.push("| 支柱 | 名称 | 权重 | 得分 | 状态 | 断言 | 摘要 |".to_string());
        lines.push("| --- | --- | ---: | ---: | --- | --- | --- |".to_string());
        for p in &report.pillar_scores {
            lines.push(format!(
                "| `{}` | {} | {:.0}% | {:.1} | `{}` | {} | {} |",
                pillar_short_tag(&p.pillar_id), p.title.replace('|', "/"),
                p.weight * 100.0, p.score, p.status,
                p.claim_ids.join(", "), p.summary.replace('|', "/")
            ));
        }
    }

    if !report.guardrails.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "## Layer 0 反指标护栏 (触发 {}/{})",
            report.guardrails_tripped, report.guardrails.len()
        ));
        lines.push("| 护栏 | 状态 | 实测值 | 阈值 | 说明 |".to_string());
        lines.push("| --- | --- | --- | --- | --- |".to_string());
        for g in &report.guardrails {
            let badge = if g.tripped { "TRIPPED" } else if g.status == "ok" { "OK" } else { "OBSERVING" };
            lines.push(format!(
                "| `{}` {} | `{}` | {} | {} | {} |",
                g.id, g.title.replace('|', "/"), badge,
                g.value_summary.replace('|', "/"), g.threshold.replace('|', "/"),
                g.detail.replace('|', "/")
            ));
        }
    }

    lines.push(String::new());
    lines.push("## 10 项终局护城河断言 (Endgame Claims)".to_string());
    lines.push("| 象限 | 断言 | 状态 | 得分 | 样本 | 实测摘要 | 差距说明 |".to_string());
    lines.push("| --- | --- | --- | ---: | ---: | --- | --- |".to_string());
    for c in &report.claims {
        lines.push(format!(
            "| `{}` | `{}` {} | `{}` | {:.1} | {} | {} | {} |",
            pillar_short_tag(&c.pillar), c.id, c.name.replace('|', "/"),
            status_badge(c.status), c.score_pct, c.sample_size,
            c.observed_summary.replace('|', "/"), c.gap_summary.replace('|', "/")
        ));
    }

    if !report.decision_queue.is_empty() {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for d in &report.decision_queue {
            *counts.entry(d.action.as_str()).or_insert(0) += 1;
        }
        lines.push(String::new());
        lines.push(format!(
            "## 战略演进决策队列 (FIX_DEBT={} | ACTIVATE={} | INVEST={} | SUNSET={})",
            counts.get("FIX_DEBT").copied().unwrap_or(0),
            counts.get("ACTIVATE").copied().unwrap_or(0),
            counts.get("INVEST").copied().unwrap_or(0),
            counts.get("SUNSET").copied().unwrap_or(0),
        ));
        lines.push("| 动作 | 优先级 | 象限 | 目标 | 依据 | 建议动作 |".to_string());
        lines.push("| --- | --- | --- | --- | --- | --- |".to_string());
        for d in report.decision_queue.iter().take(20) {
            lines.push(format!(
                "| `{}` | `{}` | `{}` | {} (`{}`) | {} | {} |",
                d.action, d.priority, pillar_short_tag(&d.pillar),
                d.title.replace('|', "/"), d.target_id,
                d.rationale.replace('|', "/"), d.suggested_action.replace('|', "/")
            ));
        }
        if report.decision_queue.len() > 20 {
            lines.push(format!("_（其余 {} 项决策见 JSON 输出）_", report.decision_queue.len() - 20));
        }
    }

    if !report.missing_capability_clusters.is_empty() {
        lines.push(String::new());
        lines.push("## 高频缺失能力聚类".to_string());
        lines.push("| 动作 | 特征签名 | 次数 | 建议能力 |".to_string());
        lines.push("| --- | --- | ---: | --- |".to_string());
        for cl in &report.missing_capability_clusters {
            lines.push(format!(
                "| `{}` | `{}` | {} | {} |",
                cl.action, cl.signature, cl.count, cl.suggested_capability.replace('|', "/")
            ));
        }
    }

    if !report.adoption.items.is_empty() {
        let mut act_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for it in &report.adoption.items {
            *act_counts.entry(it.recommended_action.as_str()).or_insert(0) += 1;
        }
        lines.push(String::new());
        lines.push(format!(
            "## 特性采纳矩阵 (KEEP={} | ACTIVATE={} | SUNSET={})",
            act_counts.get("KEEP").copied().unwrap_or(0),
            act_counts.get("ACTIVATE").copied().unwrap_or(0),
            act_counts.get("SUNSET").copied().unwrap_or(0),
        ));
        let actionable: Vec<_> = report
            .adoption
            .items
            .iter()
            .filter(|it| it.recommended_action != "KEEP")
            .collect();
        if !actionable.is_empty() {
            lines.push("| 类型 | 名称 | 活跃 | 象限 | 建议动作 |".to_string());
            lines.push("| --- | --- | --- | --- | --- |".to_string());
            for it in actionable.iter().take(20) {
                lines.push(format!(
                    "| `{}` | `{}` | {} | `{}` | `{}` |",
                    it.kind, it.name, if it.active { "yes" } else { "no" },
                    pillar_short_tag(&it.strategic_quadrant), it.recommended_action
                ));
            }
            if actionable.len() > 20 {
                lines.push(format!("_（其余 {} 项采纳候选见 JSON 输出）_", actionable.len() - 20));
            }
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

    if !report.recent_snapshots.is_empty() {
        lines.push(String::new());
        lines.push("## 历史快照 (Recent Snapshots)".to_string());
        lines.push("| 快照 ID | 时间 | 评分模型 | 得分 | 结论 | 护栏触发 | 象限 (B/C/A/F) |".to_string());
        lines.push("| --- | --- | --- | ---: | --- | ---: | --- |".to_string());
        for sn in &report.recent_snapshots {
            let p_sum = if sn.pillar_scores.is_empty() {
                "-".to_string()
            } else {
                let fmt_p = |k: &str| {
                    sn.pillar_scores
                        .get(k)
                        .map(|v| format!("{:.0}", v))
                        .unwrap_or_else(|| "-".to_string())
                };
                format!(
                    "{}/{}/{}/{}",
                    fmt_p(PILLAR_QUADRANT_B),
                    fmt_p(PILLAR_QUADRANT_C),
                    fmt_p(PILLAR_QUADRANT_A),
                    fmt_p(PILLAR_BASE_FLOOR)
                )
            };
            lines.push(format!(
                "| `{}` | `{}` | `{}` | {:.1} | `{}` | {} | `{}` |",
                sn.snapshot_id, sn.captured_at, sn.scoring_model,
                sn.overall_readiness_score, sn.overall_verdict,
                sn.guardrails_tripped, p_sum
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
        for key in ["error_snippet", "error", "error_summary", "message", "detail", "reason", "snippet"] {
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

fn classify_failure_signature(action: &str, snippet: &str, cmd_skeleton: &str) -> (&'static str, &'static str) {
    let (lower, act, cmd_lower) = (
        snippet.to_ascii_lowercase(),
        action.to_ascii_lowercase(),
        cmd_skeleton.to_ascii_lowercase(),
    );
    if act.contains("edit")
        && (lower.contains("target") || lower.contains("not found") || lower.contains("no edits") || lower.contains("old_string") || lower.contains("mismatch"))
    {
        return ("edit_file_target_mismatch", "edit_file 失配自愈处方 + 局部锚点重读");
    }
    if act.contains("command") || act.contains("bash") || act.contains("shell") {
        if lower.contains("truncated") || lower.contains("context canceled") || lower.contains("timeout") || lower.contains("timed out") {
            if lower.contains("playwright") && lower.contains("timeout") {
                return ("playwright_timeout", "Playwright 浏览器等待/定位器自愈处方");
            }
            return ("cmd_timeout_or_truncated", "高频命令失败规则库扩展");
        }
        if lower.contains("auto_mode_unchecked")
            || lower.contains("auto mode could not check")
            || lower.contains("auto mode can't check")
        {
            return ("claude_auto_mode_unchecked", "无头 Claude Code 权限模式自愈处方");
        }
        if lower.contains("traceback (most recent call last)")
            || lower.contains("syntaxerror")
            || lower.contains("nameerror")
            || lower.contains("importerror")
            || lower.contains("modulenotfounderror")
        {
            return ("python_script_error", "内联/脚本 Python 语法与依赖自检处方");
        }
        if lower.contains("make: *** [") || lower.contains("makefile:") {
            return ("make_target_failed", "Makefile 子目标失败定位与定向重跑处方");
        }
        let explicit_cli_usage = [
            "usage:",
            "unrecognized arguments",
            "unrecognized subcommand",
            "unexpected argument",
            "unknown flag",
            "unknown option",
            "invalid option",
            "the following arguments are required",
        ]
        .iter()
        .any(|p| lower.contains(p));
        let exit_2 = ["exited with code 2.", "exited with code 2 ", "exit code 2.", "exit code 2 "]
            .iter().any(|p| lower.contains(p))
            || lower.ends_with("exit code 2")
            || lower.ends_with("exited with code 2");
        let is_non_usage_exit_2 = lower.contains("wc -l")
            || cmd_lower.contains("wc -l")
            || lower.contains("ls:")
            || cmd_lower.starts_with("ls ")
            || lower.contains("make:")
            || cmd_lower.contains("make ");
        if explicit_cli_usage || (exit_2 && !is_non_usage_exit_2) {
            return ("cmd_exit_2_usage", "CLI 参数/子命令纠错与用法提示");
        }
        let exit_1 = lower.contains("exit 1") || lower.contains("exit code 1") || lower.contains("exited with code 1") || lower.contains("status 1");
        if lower.contains("no output from the command") && exit_1 {
            return ("cmd_silent_exit_1", "静默非零退出检查（区分只读探测与真实失败）");
        }
        if exit_1 {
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
        if super::product_evolution_moats::is_tdd_compile_or_test(ev) {
            continue;
        }
        let snippet = extract_error_snippet(ev);
        let cmd_skeleton = ev
            .before_after_delta
            .get("command_skeleton")
            .and_then(Value::as_str)
            .unwrap_or("");
        let (sig, cap) = classify_failure_signature(&ev.action, &snippet, cmd_skeleton);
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

/// 汇总 CLI / MCP 活跃与暗特性分布；紧随其后由 `build_report` 调用 `classify_adoption_items`
/// 结合 `marginal_savings_pct` 一次性填充 `items` 的 `strategic_quadrant` 与 `recommended_action`，避免重复计算。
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
    AdoptionBreakdown {
        active_cli_commands,
        dark_cli_commands,
        active_mcp_tools,
        dark_mcp_tools,
        top_channels,
        items: Vec::new(),
    }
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
            ClaimStatus::InsufficientData if c.id == "B3_MEMORY_AND_LIVE_FALSIFICATION" => signals.push(EvolutionSignal {
                priority: "P1".to_string(), category: "optimization".to_string(),
                signal_id: "b3-live-falsification-samples".to_string(), title: "记忆与实网证伪样本不足以证伪".to_string(),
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
            impact_estimate: "直接拉高 C4_AOPCC_TRUE_RECOVERY".to_string(), suggested_fix: cl.suggested_capability.clone(),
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
            evidence: format!("窗口内失败 {} 次", count), impact_estimate: "改善 R1_BENCHMARK_AND_RUNTIME_FLOOR 运行时可靠性".to_string(),
            suggested_fix: "检查该端点错误日志并补充回归测试".to_string(),
        });
    }
    if unknown_inj > 0 {
        signals.push(EvolutionSignal {
            priority: "P2".to_string(), category: "optimization".to_string(),
            signal_id: "rx-unknown-source".to_string(), title: "存在未归因的处方注入文本".to_string(),
            evidence: format!("{} 条 prescription_injections 标记为 unknown", unknown_inj),
            impact_estimate: "提高 A1_TRANSITIONAL_TOKEN_ROI 注入税归因精度".to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::product_evolution::{
        EvolutionSnapshotMeta, EvolutionTrendDelta, ProductEvolutionEngine,
        EVOLUTION_SCORING_MODEL_V1, EVOLUTION_SCORING_MODEL_V2,
    };

    #[test]
    fn test_render_evolution_markdown_4_layers_and_model_changed_notice() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let mut report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        report.recent_snapshots.push(EvolutionSnapshotMeta {
            snapshot_id: "evo-snap-v1".to_string(),
            captured_at: "2026-12-20T00:00:00Z".to_string(),
            window: "7d".to_string(),
            scoring_model: EVOLUTION_SCORING_MODEL_V1.to_string(),
            pillar_scores: BTreeMap::new(),
            guardrails_tripped: 0,
            overall_readiness_score: 70.0,
            overall_verdict: "evolving".to_string(),
            recovery_rate_pct: None,
            memory_reuse_pct: None,
            net_tokens_saved: 0,
            miss_count: 0,
            partial_count: 1,
            open_signals: 1,
        });
        report.trend = Some(EvolutionTrendDelta {
            previous_snapshot_at: "2026-12-20T00:00:00Z".to_string(),
            readiness_score_delta: report.overall_readiness_score - 70.0,
            recovery_rate_delta_pct: None,
            memory_reuse_delta_pct: None,
            net_tokens_saved_delta: 0,
            model_changed: true,
            comparison_note: Some("v1_claims -> v2_endgame 口径升级".to_string()),
            regressions: Vec::new(),
            improvements: Vec::new(),
        });

        let md = render_evolution_markdown(&report);
        assert!(md.contains(EVOLUTION_SCORING_MODEL_V2));
        assert!(md.contains("四象限支柱计分板"));
        assert!(md.contains("Layer 0 反指标护栏"));
        assert!(md.contains("10 项终局护城河断言"));
        assert!(md.contains("战略演进决策队列"));
        assert!(md.contains("特性采纳矩阵"));
        assert!(md.contains("历史快照"));
        assert!(md.contains("v1_claims -> v2_endgame 口径升级"));
        assert!(md.contains("B1_CROSS_BRAIN_SOVEREIGNTY"));
        assert!(md.contains("C4_AOPCC_TRUE_RECOVERY"));
        assert!(md.contains("A1_TRANSITIONAL_TOKEN_ROI"));
        assert!(md.contains("R1_BENCHMARK_AND_RUNTIME_FLOOR"));
        assert!(md.contains("evo-snap-v1"));
        assert!(!md.contains("C7_SHADOW_AB_FALSIFICATION"));
        assert!(!md.contains("C2_AOPCC_RECOVERY_RATE"));
        Ok(())
    }

    #[test]
    fn test_collect_signals_uses_v2_claim_ids() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let report = ProductEvolutionEngine::evaluate(&storage, "7d", 5);
        assert!(report.signals.iter().any(|s| s.signal_id == "b3-live-falsification-samples"));
        assert!(!report.signals.iter().any(|s| s.signal_id == "shadow-ab-samples"));
        Ok(())
    }

    #[test]
    fn test_wave11_classify_failure_signature_splits_generic_failures() {
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 2. usage: foo", "").0, "cmd_exit_2_usage");
        assert_eq!(classify_failure_signature("run_command", "Traceback (most recent call last): NameError: x", "").0, "python_script_error");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 1. No output from the command.", "").0, "cmd_silent_exit_1");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 22. curl failed", "").0, "generic_failure");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 2. make: *** [Makefile:90: verify-tooling] Error 1", "").0, "make_target_failed");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 2. Traceback (most recent call last): NameError: x", "").0, "python_script_error");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 2. ls: cannot access 'foo'", "").0, "generic_failure");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 2.", "wc -l src/a.rs src/missing.rs").0, "generic_failure");
        assert_eq!(classify_failure_signature("run_command", "Command exited with code 1.\nTraceback (most recent call last):\nplaywright._impl._errors.TimeoutError: Page.goto: Timeout 20000ms exceeded.", "").0, "playwright_timeout");
        assert_eq!(classify_failure_signature("run_command", "Error: Auto mode could not check some actions [auto_mode_unchecked]", "").0, "claude_auto_mode_unchecked");
        assert_eq!(classify_failure_signature("run_command", "Error: Auto mode can't check actions in thi", "").0, "claude_auto_mode_unchecked");
    }
}
