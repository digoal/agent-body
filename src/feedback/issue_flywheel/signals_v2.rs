//! RFC 41: 8 类零 Token 信号分类、分母基线统计与静态模块提示映射

use std::collections::BTreeMap;

use agent_body_sdk::EventQueryFilter;

use crate::body::employee_self_retro::{SelfRetroRecord, DE_SELF_RETRO_STREAM, EVENT_SELF_RETRO_COMMITTED};
use crate::ecosystem::role_pack_m3::FDE_GAP_SIGNAL_STREAM;
use crate::hooks::telemetry_sink::StoredHookTelemetryEvent;
use crate::storage::models::AuditEventRecord;
use crate::storage::Storage;

/// 规范 8 类硬摩擦目录
pub const CANONICAL_ISSUE_CATEGORIES: &[&str] = &[
    "self_fault",
    "guard_fp",
    "prescription_miss",
    "waste_signal",
    "dx_contract_ambiguity",
    "perf_regression",
    "feature_harmful_or_dead",
    "retro_recurring_friction",
];

/// 判断分类过滤条件是否命中（兼容旧 RFC 36 别名 `dx_friction` 与 `capability_gap`）
pub fn matches_category_filter(filter: &str, candidate_category: &str) -> bool {
    let f = filter.trim().to_ascii_lowercase();
    if f.is_empty() || f == "all" {
        return true;
    }
    if f == candidate_category {
        return true;
    }
    match f.as_str() {
        "dx_friction" => candidate_category == "dx_contract_ambiguity",
        "capability_gap" => matches!(
            candidate_category,
            "retro_recurring_friction" | "feature_harmful_or_dead"
        ),
        _ => false,
    }
}

/// 分母调用基线（消除幸存者偏差与纯报错组件 10000 bps 分母倒置）
#[derive(Debug, Default)]
pub struct ComponentDenominators {
    pub total_calls: usize,
    by_component: BTreeMap<String, usize>,
    success_by_component: BTreeMap<String, usize>,
}

fn is_error_only_synthetic_component(component: &str) -> bool {
    matches!(
        component.trim().to_ascii_lowercase().as_str(),
        "cli_parse"
            | "cli"
            | "self_fault"
            | "issue_friction"
            | "dx_friction"
            | "dx_contract_ambiguity"
            | "guard_fp"
            | "prescription_miss"
            | "waste_signal"
            | "fde_gap"
            | "self_retro"
            | "shadow_ab"
            | "feedback"
    )
}

fn is_error_only_telemetry_kind(kind: &str) -> bool {
    matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "self_fault"
            | "guard_fp"
            | "distill_reread"
            | "recall_waste"
            | "dx_friction"
            | "dx_contract_ambiguity"
            | "issue_friction"
    )
}

impl ComponentDenominators {
    pub fn from_window(audits: &[AuditEventRecord], telemetry: &[StoredHookTelemetryEvent]) -> Self {
        let mut out = Self::default();
        for ev in audits {
            out.total_calls += 1;
            let outcome_ok = matches!(
                ev.outcome.trim().to_ascii_lowercase().as_str(),
                "success" | "ok" | "allow" | "allowed" | "recovered" | "verified"
            );
            let comp = if ev.action.is_empty() {
                ev.category.as_str()
            } else {
                ev.action.as_str()
            };
            if !comp.is_empty() {
                let k = comp.to_ascii_lowercase();
                *out.by_component.entry(k.clone()).or_insert(0) += 1;
                if outcome_ok {
                    *out.success_by_component.entry(k).or_insert(0) += 1;
                }
            }
            if !ev.category.is_empty() {
                let k = ev.category.to_ascii_lowercase();
                *out.by_component.entry(k.clone()).or_insert(0) += 1;
                if outcome_ok {
                    *out.success_by_component.entry(k).or_insert(0) += 1;
                }
            }
        }
        for st in telemetry {
            out.total_calls += 1;
            let kind = st.event.kind.trim().to_ascii_lowercase();
            let outcome = st.event.outcome.trim().to_ascii_lowercase();
            let ok = !is_error_only_telemetry_kind(&kind)
                && !matches!(
                    outcome.as_str(),
                    "failed" | "error" | "fail" | "blocked" | "denied" | "cli_arg_error"
                );
            let tool = st.event.tool_name.trim().to_ascii_lowercase();
            if !tool.is_empty() {
                *out.by_component.entry(tool.clone()).or_insert(0) += 1;
                if ok {
                    *out.success_by_component.entry(tool).or_insert(0) += 1;
                }
            }
            if !kind.is_empty() {
                *out.by_component.entry(kind.clone()).or_insert(0) += 1;
                if ok {
                    *out.success_by_component.entry(kind).or_insert(0) += 1;
                }
            }
        }
        out
    }

    /// 叠加来自 `effectiveness_ledger` 等全局账本的总调用基线（取 max 避免重复计数）。
    pub fn with_extra_total_calls(&mut self, extra_total_calls: usize) {
        self.total_calls = self.total_calls.max(extra_total_calls);
    }

    pub fn denominator_for(&self, component: &str, category: &str, occurrences: usize) -> (usize, u32) {
        let key = component.trim().to_ascii_lowercase();
        let cat_key = category.trim().to_ascii_lowercase();
        let raw_denom = if is_error_only_synthetic_component(&key) {
            self.total_calls
        } else {
            let comp_has_success = self.success_by_component.get(&key).copied().unwrap_or(0) > 0;
            let cat_has_success = self.success_by_component.get(&cat_key).copied().unwrap_or(0) > 0;
            if comp_has_success {
                self.by_component
                    .get(&key)
                    .copied()
                    .filter(|&v| v > 0)
                    .unwrap_or(self.total_calls)
            } else if cat_has_success && !is_error_only_synthetic_component(&cat_key) {
                self.by_component
                    .get(&cat_key)
                    .copied()
                    .filter(|&v| v > 0)
                    .unwrap_or(self.total_calls)
            } else {
                self.total_calls
            }
        };
        let denom = raw_denom.max(occurrences).max(1);
        let bps = ((occurrences as u64).saturating_mul(10_000) / (denom as u64)).min(10_000) as u32;
        (denom, bps)
    }
}

/// 判断事件/信号是否属于“预期内的 Fail-Closed 安全拦截”而非 `agent-body` 软件缺陷。
///
/// 当 `fde_role_pack`（`role_ingest`、`role_export`、`role_clone`、`role_plugin_run` 等）
/// 或安全护栏按设计拦截明文密钥、未解析占位符、提示注入或越权动作时，
/// 豁免为预期安全行为，绝不计入 `P0` / `Harmful` / `redline_breach` 缺陷。
pub fn is_expected_security_block(
    component: &str,
    action_or_outcome: &str,
    detail: &str,
) -> bool {
    let comp = component.trim().to_ascii_lowercase();
    let act = action_or_outcome.trim().to_ascii_lowercase();
    let det = detail.trim().to_ascii_lowercase();
    let combined = format!("{act} {det}");

    const SECURITY_BLOCK_MARKERS: &[&str] = &[
        "injection_blocked",
        "secret_blocked",
        "secret_detected",
        "plaintext_secret",
        "unresolved_placeholder",
        "placeholder_unresolved",
        "missing_placeholder",
        "fail_closed",
        "fail-closed",
        "unauthorized_blocked",
        "permission_denied",
        "policy_blocked",
        "security_block",
        "redline_blocked",
        "blocked_secret",
        "blocked_injection",
        "blocked_placeholder",
        "明文密钥",
        "未解析占位符",
        "提示注入",
        "安全拦截",
        "越权",
    ];

    if SECURITY_BLOCK_MARKERS.iter().any(|m| combined.contains(m)) {
        return true;
    }

    let is_fde_pack = comp.contains("fde_role_pack")
        || comp.contains("role_ingest")
        || comp.contains("role_export")
        || comp.contains("role_clone")
        || comp.contains("role_plugin_run")
        || comp.contains("role_pack")
        || act.contains("role_ingest")
        || act.contains("role_export")
        || act.contains("role_clone")
        || act.contains("role_plugin_run");

    if is_fde_pack {
        const FDE_EXPECTED_BLOCK_TOKENS: &[&str] = &[
            "secret",
            "placeholder",
            "injection",
            "unauthorized",
            "forbidden",
            "denied",
            "blocked",
            "rejected",
            "tampered",
            "signature",
            "redline",
        ];
        return FDE_EXPECTED_BLOCK_TOKENS.iter().any(|t| combined.contains(t));
    }

    false
}

/// 静态组件 -> 仓内源码模块路径提示（严禁返回任何宿主机绝对路径）
pub fn crate_module_hints_for_component(component: &str, category: &str) -> Vec<String> {
    let comp = component.trim().to_ascii_lowercase();
    let hints: &[&str] = if comp.contains("shell_guard") {
        &["src/hooks/shell_guard.rs", "src/hooks/shell_guard_rules.rs"]
    } else if comp.contains("cli_parse") || comp.starts_with("cli_") {
        &["src/cli_args.rs", "src/cli_wave5_args.rs", "src/main.rs"]
    } else if comp.contains("failure_taxonomy") {
        &["src/hooks/failure_taxonomy.rs"]
    } else if comp.contains("aopcc") || comp.contains("prescription") {
        &["src/hooks/prescription.rs", "src/hooks/cognitive_loop.rs"]
    } else if comp.contains("distill") {
        &["src/hooks/distill.rs"]
    } else if comp.contains("read_ledger") {
        &["src/hooks/read_ledger.rs"]
    } else if comp.contains("shadow_ab") {
        &["src/body/runtime_ab.rs"]
    } else if comp.contains("brief") || comp.contains("recall") {
        &["src/brief/mod.rs", "src/scanner/search.rs"]
    } else if comp.contains("mcp_gateway") {
        &["src/api/mcp_gateway_calls.rs"]
    } else if comp.contains("mcp") || comp.starts_with("body_") {
        &["src/api/mcp.rs", "src/api/mcp_tools/"]
    } else if comp.contains("fde_gap") {
        &["src/ecosystem/role_pack_m3.rs", "src/ecosystem/role_pack_workbench.rs"]
    } else if comp.contains("self_retro") || category == "retro_recurring_friction" {
        &["src/body/employee_self_retro.rs"]
    } else if category == "feature_harmful_or_dead" {
        &["src/feedback/feature_scorecard.rs"]
    } else {
        &["src/feedback/issue_flywheel/"]
    };
    hints.iter().map(|s| (*s).to_string()).collect()
}

/// 解析 `issue_friction` 遥测事件携带的 `kind=<k> ...` 前缀
pub fn parse_issue_friction_kind(detail: &str, action_kind: &str) -> (&'static str, &'static str) {
    let lower = detail.trim().to_ascii_lowercase();
    if lower.starts_with("kind=dx_contract_ambiguity")
        || lower.starts_with("kind=dx_friction")
        || action_kind.contains("param_error")
        || action_kind.contains("cli_arg_error")
        || action_kind.contains("fail_then_succeed")
    {
        ("dx_contract_ambiguity", "P2")
    } else if lower.starts_with("kind=guard_fp") {
        ("guard_fp", "P1")
    } else if lower.starts_with("kind=prescription_miss") {
        ("prescription_miss", "P1")
    } else if lower.starts_with("kind=waste_signal") {
        ("waste_signal", "P2")
    } else {
        ("self_fault", "P0")
    }
}

/// 仅提取 RFC 39 `fde_gap_signal` 的跨角色类别聚合计数（零 query 文本、零客户 `role_id`）
pub fn collect_fde_gap_category_counts(storage: &Storage, since_iso: &str) -> BTreeMap<String, usize> {
    let Ok(events) = storage.provider().event_query(&EventQueryFilter {
        stream: Some(FDE_GAP_SIGNAL_STREAM.to_string()),
        since_iso: Some(since_iso.to_string()),
        limit: 1000,
        ..Default::default()
    }) else {
        return BTreeMap::new();
    };
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for ev in events {
        let kind = match ev.event_type.as_str() {
            "zero_hit" | "guard_blocked" | "supersedes_conflict" | "handoff_escalated" => {
                ev.event_type.clone()
            }
            _ => continue,
        };
        *counts.entry(kind).or_insert(0) += 1;
    }
    counts
}

/// 仅提取 RFC 40 `de_self_retro` 承诺对应的退化类别计数（零 `rule_text` / 零业务文本）
pub fn collect_self_retro_regressed_categories(
    storage: &Storage,
    since_iso: &str,
) -> BTreeMap<String, usize> {
    let Ok(events) = storage.provider().event_query(&EventQueryFilter {
        stream: Some(DE_SELF_RETRO_STREAM.to_string()),
        since_iso: Some(since_iso.to_string()),
        limit: 500,
        ..Default::default()
    }) else {
        return BTreeMap::new();
    };
    let mut latest_by_deid: BTreeMap<String, SelfRetroRecord> = BTreeMap::new();
    for ev in events {
        if ev.event_type != EVENT_SELF_RETRO_COMMITTED {
            continue;
        }
        let Ok(rec) = serde_json::from_value::<SelfRetroRecord>(ev.payload) else {
            continue;
        };
        let replace = latest_by_deid
            .get(&rec.deid)
            .map(|prev| rec.committed_at >= prev.committed_at)
            .unwrap_or(true);
        if replace {
            latest_by_deid.insert(rec.deid.clone(), rec);
        }
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for rec in latest_by_deid.values() {
        for cmt in &rec.next_shift_commitments {
            let cat = sanitize_category_slug(&cmt.target_category);
            let cur = rec
                .baseline_category_counts
                .get(&cmt.target_category)
                .copied()
                .unwrap_or(0);
            if cur > 0 {
                *counts.entry(cat).or_insert(0) += cur;
            }
        }
    }
    // 也纳入跨多次复盘的退化趋势：同一 deid 最新计数 > 历史基线
    let Ok(all_events) = storage.provider().event_query(&EventQueryFilter {
        stream: Some(DE_SELF_RETRO_STREAM.to_string()),
        limit: 500,
        ..Default::default()
    }) else {
        return counts;
    };
    let mut history_by_deid: BTreeMap<String, Vec<SelfRetroRecord>> = BTreeMap::new();
    for ev in all_events {
        if ev.event_type != EVENT_SELF_RETRO_COMMITTED {
            continue;
        }
        if let Ok(rec) = serde_json::from_value::<SelfRetroRecord>(ev.payload) {
            history_by_deid.entry(rec.deid.clone()).or_default().push(rec);
        }
    }
    for mut list in history_by_deid.into_values() {
        if list.len() < 2 {
            continue;
        }
        list.sort_by(|a, b| a.committed_at.cmp(&b.committed_at));
        let prev = &list[list.len() - 2];
        let latest = &list[list.len() - 1];
        for cmt in &prev.next_shift_commitments {
            let base = prev
                .baseline_category_counts
                .get(&cmt.target_category)
                .copied()
                .unwrap_or(0);
            let cur = latest
                .baseline_category_counts
                .get(&cmt.target_category)
                .copied()
                .unwrap_or(0);
            if cur > base {
                let cat = sanitize_category_slug(&cmt.target_category);
                *counts.entry(cat).or_insert(0) += cur - base;
            }
        }
    }
    counts
}

fn sanitize_category_slug(raw: &str) -> String {
    let slug: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(32)
        .collect();
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "general".to_string()
    } else {
        trimmed.to_string()
    }
}
