//! Hooks A 层自动让位协议 (`AGENT_BODY_YIELD_A_LAYER`)
//!
//! 当宿主客户端或新模型原生具备强上下文管理能力时，允许按客户端/模型/功能粒度
//! 优雅让出 A 层（Token 守卫、ReadLedger 去重、输出蒸馏），同时**绝对 fail-closed
//! 保留 B/C 层安全红线**（`shell_guard`、敏感路径 `~/.ssh/` / `.env` / 凭证拦截、
//! 写入/审计防护、交接胶囊与跨会话状态防护）。
//!
//! 支持逗号分隔语法（忽略大小写与空白）：
//! - `all`：让出全部 3 个 A 层开关（`token_guard`、`read_ledger`、`distill`）；
//! - 单项功能：`token_guard`、`read_ledger`、`distill`；
//! - 客户端粒度：`claude`、`agy`、`codex`、`cursor`、`hermes`（匹配时让出全部 3 个 A 层开关）；
//! - `客户端:功能`：如 `claude:read_ledger`、`claude:distill`、`agy:token_guard`；
//! - `客户端:模型`：如 `agy:gemini-2.5-pro`（匹配时让出全部 3 个 A 层开关）；
//! - `客户端:模型:功能`：如 `agy:gemini-2.5-pro:distill`。
//!
//! 任何未知 token 或不匹配的客户端/模型均按 fail-closed 忽略，绝不影响安全红线。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 环境变量名：A 层自动让位配置
pub const ENV_YIELD_A_LAYER: &str = "AGENT_BODY_YIELD_A_LAYER";

/// A 层自动让位推荐的安全不变量声明
pub const AUTO_YIELD_SAFETY_INVARIANT: &str =
    "B/C 层安全红线（shell_guard、敏感路径拦截、写审计、交接胶囊）永不让位";

/// 回放实证驱动的 A 层自动让位推荐结果（纯确定性计算，+0 LLM Token）
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutoYieldRecommendation {
    pub env_spec: String,
    pub yield_targets: Vec<String>,
    pub rationale: Vec<String>,
    pub safety_invariant: String,
}

#[derive(Default)]
struct ClientReplayYieldAgg {
    sessions: usize,
    tool_executions: usize,
    baseline_bytes: u64,
    distill_saved_bytes: u64,
    distill_hits: usize,
    distill_native_already: usize,
    read_ledger_saved_bytes: u64,
    read_ledger_hits: usize,
    token_guard_saved_bytes: u64,
    token_guard_hits: usize,
    token_guard_native_already: usize,
}

fn eval_mech_yield(
    client: &str,
    mech: &str,
    saved_bytes: u64,
    hits: usize,
    native_already: usize,
    baseline_bytes: u64,
) -> Option<String> {
    let low_savings = (saved_bytes as u128).saturating_mul(100) < (baseline_bytes as u128)
        && saved_bytes < 4096;
    let native_total = native_already.saturating_add(hits);
    let natively_covered = native_already > 0
        && (native_already as u128).saturating_mul(100) >= (native_total as u128).saturating_mul(80);
    if !low_savings && !natively_covered {
        return None;
    }
    let save_pct = (saved_bytes as f64 / baseline_bytes as f64) * 100.0;
    let native_pct = if native_total > 0 {
        (native_already as f64 / native_total as f64) * 100.0
    } else {
        0.0
    };
    let reason = if natively_covered && low_savings {
        format!(
            "{}:{} 客户端原生已覆盖 {}/{} ({:.1}%) 且净省仅 {} B / {} B ({:.2}% < 1% 且 < 4096 B)",
            client, mech, native_already, native_total, native_pct, saved_bytes, baseline_bytes, save_pct
        )
    } else if natively_covered {
        format!(
            "{}:{} 客户端原生已覆盖 {}/{} ({:.1}% >= 80%)",
            client, mech, native_already, native_total, native_pct
        )
    } else {
        format!(
            "{}:{} 净省仅 {} B / {} B ({:.2}% < 1% 且 < 4096 B)",
            client, mech, saved_bytes, baseline_bytes, save_pct
        )
    };
    Some(reason)
}

/// 基于离线回放结果确定性推荐 `AGENT_BODY_YIELD_A_LAYER` 配置（+0 LLM Token）。
pub fn recommend_auto_yield_from_replay(
    batch: &crate::hooks::replay_bench::ReplayBenchBatchReport,
) -> AutoYieldRecommendation {
    let mut aggs: BTreeMap<String, ClientReplayYieldAgg> = BTreeMap::new();
    for session in &batch.sessions {
        let raw = session.brain_client.trim().to_ascii_lowercase();
        if raw.is_empty() {
            continue;
        }
        let client = normalize_client(&raw).to_string();
        let dw = &session.dynamic_watermark;
        let entry = aggs.entry(client).or_default();
        entry.sessions = entry.sessions.saturating_add(1);
        entry.tool_executions = entry.tool_executions.saturating_add(session.tool_executions);
        entry.baseline_bytes = entry.baseline_bytes.saturating_add(dw.baseline_bytes);
        entry.distill_saved_bytes = entry.distill_saved_bytes.saturating_add(dw.distill_saved_bytes);
        entry.distill_hits = entry.distill_hits.saturating_add(dw.distill_hits);
        entry.distill_native_already =
            entry.distill_native_already.saturating_add(dw.already_distilled_calls);
        entry.read_ledger_saved_bytes =
            entry.read_ledger_saved_bytes.saturating_add(dw.read_ledger_saved_bytes);
        entry.read_ledger_hits = entry
            .read_ledger_hits
            .saturating_add(dw.read_ledger_denies)
            .saturating_add(dw.read_ledger_trims);
        entry.token_guard_saved_bytes = entry
            .token_guard_saved_bytes
            .saturating_add(dw.read_slice_saved_bytes)
            .saturating_add(dw.guard_deny_saved_bytes)
            .saturating_add(dw.search_cap_saved_bytes);
        entry.token_guard_hits = entry
            .token_guard_hits
            .saturating_add(dw.read_slice_hits)
            .saturating_add(dw.guard_denies)
            .saturating_add(dw.search_caps);
        entry.token_guard_native_already =
            entry.token_guard_native_already.saturating_add(dw.already_guarded_denies);
    }

    let mut yield_targets = Vec::new();
    let mut rationale = Vec::new();
    for (client, agg) in aggs {
        if agg.sessions < 2 || agg.tool_executions < 10 || agg.baseline_bytes == 0 {
            continue;
        }
        let mechs = [
            (
                "distill",
                agg.distill_saved_bytes,
                agg.distill_hits,
                agg.distill_native_already,
            ),
            (
                "read_ledger",
                agg.read_ledger_saved_bytes,
                agg.read_ledger_hits,
                0usize,
            ),
            (
                "token_guard",
                agg.token_guard_saved_bytes,
                agg.token_guard_hits,
                agg.token_guard_native_already,
            ),
        ];
        let mut low_hits: Vec<(&str, String)> = Vec::new();
        for (mech, saved, hits, native) in mechs {
            if let Some(reason) = eval_mech_yield(&client, mech, saved, hits, native, agg.baseline_bytes) {
                low_hits.push((mech, reason));
            }
        }
        if low_hits.len() == 3 {
            let joined = low_hits
                .iter()
                .map(|(_, r)| r.as_str())
                .collect::<Vec<_>>()
                .join("；");
            yield_targets.push(client.clone());
            rationale.push(format!(
                "{} 全部 3 项 A 层机制低收益或已被原生覆盖（sessions={}, tools={}, baseline={} B）: {}",
                client, agg.sessions, agg.tool_executions, agg.baseline_bytes, joined
            ));
        } else {
            for (mech, reason) in low_hits {
                yield_targets.push(format!("{}:{}", client, mech));
                rationale.push(reason);
            }
        }
    }

    let env_spec = if yield_targets.is_empty() {
        String::new()
    } else {
        format!("{}={}", ENV_YIELD_A_LAYER, yield_targets.join(","))
    };
    AutoYieldRecommendation {
        env_spec,
        yield_targets,
        rationale,
        safety_invariant: AUTO_YIELD_SAFETY_INVARIANT.to_string(),
    }
}

/// 将推荐结果渲染为适合附在回放批量表末尾的紧凑中文行。
pub fn format_auto_yield_recommendation_lines(rec: &AutoYieldRecommendation) -> Vec<String> {
    if rec.yield_targets.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::with_capacity(rec.rationale.len() + 2);
    lines.push(format!("  A 层自动让位建议: {}", rec.env_spec));
    for r in &rec.rationale {
        lines.push(format!("    - {}", r));
    }
    lines.push(format!("    * 安全不变量: {}", rec.safety_invariant));
    lines
}

/// A 层自动让位决策结果（仅覆盖三个 A 层优化开关，绝不包含 B/C 层安全红线）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoYieldDecision {
    pub yield_token_guard: bool,
    pub yield_read_ledger: bool,
    pub yield_distill: bool,
    pub reason: Option<String>,
}

impl AutoYieldDecision {
    /// 是否至少让出了一个 A 层功能开关
    pub fn yields_any(&self) -> bool {
        self.yield_token_guard || self.yield_read_ledger || self.yield_distill
    }

    fn apply_feature(&mut self, feature: &str) -> bool {
        match feature {
            "token_guard" | "tokenguard" => {
                self.yield_token_guard = true;
                true
            }
            "read_ledger" | "readledger" => {
                self.yield_read_ledger = true;
                true
            }
            "distill" => {
                self.yield_distill = true;
                true
            }
            "all" | "*" => {
                self.yield_token_guard = true;
                self.yield_read_ledger = true;
                self.yield_distill = true;
                true
            }
            _ => false,
        }
    }

    fn apply_all_a_layer(&mut self) {
        self.yield_token_guard = true;
        self.yield_read_ledger = true;
        self.yield_distill = true;
    }
}

fn normalize_client(raw: &str) -> &str {
    match raw {
        "claude-code" | "claudecode" => "claude",
        "antigravity" => "agy",
        "openai-codex" => "codex",
        "hermes-agent" => "hermes",
        other => other,
    }
}

fn is_known_client(name: &str) -> bool {
    matches!(
        normalize_client(name),
        "claude" | "agy" | "codex" | "cursor" | "hermes"
    )
}

fn is_known_feature(name: &str) -> bool {
    matches!(
        name,
        "token_guard" | "tokenguard" | "read_ledger" | "readledger" | "distill" | "all" | "*"
    )
}

/// 纯函数解析 `AGENT_BODY_YIELD_A_LAYER` 规则（无环境变量竞态，便于隔离单测）。
pub fn evaluate_auto_yield(
    raw_spec: Option<&str>,
    client: &str,
    model: Option<&str>,
) -> AutoYieldDecision {
    let mut decision = AutoYieldDecision::default();
    let Some(spec) = raw_spec else {
        return decision;
    };
    let client_owned = client.trim().to_ascii_lowercase();
    let client_key = normalize_client(&client_owned);
    let model_key = model
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty());

    let mut matched_tokens: Vec<String> = Vec::new();
    for raw_tok in spec.split(',') {
        let tok = raw_tok.trim().to_ascii_lowercase();
        if tok.is_empty() {
            continue;
        }
        let parts: Vec<&str> = tok.split(':').map(str::trim).collect();
        let matched = match parts.as_slice() {
            [single] => {
                if *single == "all" {
                    decision.apply_all_a_layer();
                    true
                } else if decision.apply_feature(single) {
                    true
                } else if is_known_client(single) && normalize_client(single) == client_key {
                    decision.apply_all_a_layer();
                    true
                } else {
                    false
                }
            }
            [c, second] => {
                if !is_known_client(c) || normalize_client(c) != client_key || second.is_empty() {
                    false
                } else if is_known_feature(second) {
                    decision.apply_feature(second)
                } else if model_key.as_deref() == Some(*second) {
                    decision.apply_all_a_layer();
                    true
                } else {
                    false
                }
            }
            [c, m, feat]
                if is_known_client(c)
                    && normalize_client(c) == client_key
                    && !m.is_empty()
                    && model_key.as_deref() == Some(*m)
                    && is_known_feature(feat) =>
            {
                decision.apply_feature(feat)
            }
            _ => false,
        };
        if matched && !matched_tokens.contains(&tok) {
            matched_tokens.push(tok);
        }
    }

    if !matched_tokens.is_empty() {
        decision.reason = Some(format!("yield={}", matched_tokens.join(",")));
    }
    decision
}

/// 读取当前进程环境变量 `AGENT_BODY_YIELD_A_LAYER` 并返回 A 层让位决策。
pub fn current_auto_yield(client: &str, model: Option<&str>) -> AutoYieldDecision {
    let raw = std::env::var(ENV_YIELD_A_LAYER).ok();
    evaluate_auto_yield(raw.as_deref(), client, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_empty_or_none_does_not_yield() {
        assert_eq!(
            evaluate_auto_yield(None, "claude", None),
            AutoYieldDecision::default()
        );
        assert_eq!(
            evaluate_auto_yield(Some(""), "agy", Some("gemini-2.5-pro")),
            AutoYieldDecision::default()
        );
        assert_eq!(
            evaluate_auto_yield(Some("  ,  "), "codex", None),
            AutoYieldDecision::default()
        );
    }

    #[test]
    fn wildcard_all_yields_only_a_layer_flags() {
        let d = evaluate_auto_yield(Some("all"), "claude", None);
        assert!(d.yield_token_guard);
        assert!(d.yield_read_ledger);
        assert!(d.yield_distill);
        assert_eq!(d.reason.as_deref(), Some("yield=all"));
    }

    #[test]
    fn single_feature_tokens_work() {
        let tg = evaluate_auto_yield(Some("token_guard"), "agy", None);
        assert!(tg.yield_token_guard && !tg.yield_read_ledger && !tg.yield_distill);
        assert_eq!(tg.reason.as_deref(), Some("yield=token_guard"));

        let rl = evaluate_auto_yield(Some("read_ledger"), "agy", None);
        assert!(!rl.yield_token_guard && rl.yield_read_ledger && !rl.yield_distill);
        assert_eq!(rl.reason.as_deref(), Some("yield=read_ledger"));

        let ds = evaluate_auto_yield(Some("distill"), "agy", None);
        assert!(!ds.yield_token_guard && !ds.yield_read_ledger && ds.yield_distill);
        assert_eq!(ds.reason.as_deref(), Some("yield=distill"));
    }

    #[test]
    fn client_level_yield_matches_exact_client_and_aliases() {
        let matched = evaluate_auto_yield(Some("claude"), "claude", None);
        assert!(matched.yield_token_guard && matched.yield_read_ledger && matched.yield_distill);
        assert_eq!(matched.reason.as_deref(), Some("yield=claude"));

        let alias = evaluate_auto_yield(Some("claude-code"), "claude", None);
        assert!(alias.yields_any());

        let other = evaluate_auto_yield(Some("claude"), "agy", None);
        assert!(!other.yields_any());
        assert_eq!(other.reason, None);
    }

    #[test]
    fn client_feature_combinations_work() {
        let d = evaluate_auto_yield(Some("claude:read_ledger, claude:distill"), "claude", None);
        assert!(!d.yield_token_guard);
        assert!(d.yield_read_ledger);
        assert!(d.yield_distill);
        assert_eq!(
            d.reason.as_deref(),
            Some("yield=claude:read_ledger,claude:distill")
        );

        let agy = evaluate_auto_yield(Some("agy:token_guard"), "agy", None);
        assert!(agy.yield_token_guard && !agy.yield_read_ledger && !agy.yield_distill);

        let miss = evaluate_auto_yield(Some("claude:read_ledger"), "cursor", None);
        assert!(!miss.yields_any());
    }

    #[test]
    fn client_model_and_client_model_feature_work_case_insensitively() {
        let d = evaluate_auto_yield(
            Some("  AGY:Gemini-2.5-Pro  "),
            "agy",
            Some("gemini-2.5-pro"),
        );
        assert!(d.yield_token_guard && d.yield_read_ledger && d.yield_distill);
        assert_eq!(d.reason.as_deref(), Some("yield=agy:gemini-2.5-pro"));

        let no_model = evaluate_auto_yield(Some("agy:gemini-2.5-pro"), "agy", None);
        assert!(!no_model.yields_any());

        let wrong_model = evaluate_auto_yield(
            Some("agy:gemini-2.5-pro"),
            "agy",
            Some("gemini-2.5-flash"),
        );
        assert!(!wrong_model.yields_any());

        let triple = evaluate_auto_yield(
            Some("agy:gemini-2.5-pro:distill"),
            "agy",
            Some("GEMINI-2.5-PRO"),
        );
        assert!(!triple.yield_token_guard && !triple.yield_read_ledger && triple.yield_distill);
        assert_eq!(
            triple.reason.as_deref(),
            Some("yield=agy:gemini-2.5-pro:distill")
        );
    }

    #[test]
    fn unknown_and_safety_redline_tokens_are_ignored() {
        let d = evaluate_auto_yield(
            Some("shell_guard, sensitive_path, unknown_client:read_ledger, a:b:c:d"),
            "claude",
            Some("claude-sonnet-4-5"),
        );
        assert!(!d.yields_any());
        assert_eq!(d.reason, None);
    }

    fn make_session(
        client: &str,
        tool_executions: usize,
        dw: crate::hooks::replay_bench::ReplayPolicyStats,
    ) -> crate::hooks::replay_bench::ReplaySessionReport {
        crate::hooks::replay_bench::ReplaySessionReport {
            conversation_id: "conv".to_string(),
            brain_client: client.to_string(),
            transcript_path: "t.jsonl".to_string(),
            used_full_transcript: true,
            total_events: tool_executions * 2,
            tool_executions,
            checkpoint_count: 0,
            peak_context_tokens: 0,
            peak_watermark_tier: "normal".to_string(),
            baseline_bytes: dw.baseline_bytes,
            prefix_cache_preserved: true,
            static_normal: dw.clone(),
            dynamic_watermark: dw,
            watermark_extra_saved_bytes: 0,
            top_savings: Vec::new(),
        }
    }

    fn make_batch(
        sessions: Vec<crate::hooks::replay_bench::ReplaySessionReport>,
    ) -> crate::hooks::replay_bench::ReplayBenchBatchReport {
        crate::hooks::replay_bench::ReplayBenchBatchReport {
            scanned_sessions: sessions.len(),
            context_window_tokens: 200_000,
            prefix_cache_preserved: true,
            total_baseline_bytes: 0,
            total_static_bytes: 0,
            total_static_saved_bytes: 0,
            total_static_saved_pct: 0.0,
            total_dynamic_bytes: 0,
            total_dynamic_saved_bytes: 0,
            total_dynamic_saved_pct: 0.0,
            total_watermark_extra_saved_bytes: 0,
            overall_failure_stack_preservation_pct: 100.0,
            by_client: Vec::new(),
            cross_session: Default::default(),
            sessions,
            auto_yield_recommendation: Default::default(),
        }
    }

    fn high_yield_stats() -> crate::hooks::replay_bench::ReplayPolicyStats {
        crate::hooks::replay_bench::ReplayPolicyStats {
            baseline_bytes: 500_000,
            distill_saved_bytes: 20_000,
            distill_hits: 5,
            read_ledger_saved_bytes: 15_000,
            read_ledger_denies: 2,
            read_ledger_trims: 1,
            read_slice_saved_bytes: 10_000,
            read_slice_hits: 2,
            guard_deny_saved_bytes: 5_000,
            guard_denies: 1,
            search_cap_saved_bytes: 5_000,
            search_caps: 1,
            ..Default::default()
        }
    }

    #[test]
    fn replay_rec_skips_insufficient_samples_and_keeps_invariant() {
        let low_dw = crate::hooks::replay_bench::ReplayPolicyStats {
            baseline_bytes: 500_000,
            ..Default::default()
        };
        let one_sess = make_batch(vec![make_session("claude", 20, low_dw.clone())]);
        let r1 = recommend_auto_yield_from_replay(&one_sess);
        assert!(r1.yield_targets.is_empty());
        assert!(r1.env_spec.is_empty());
        assert_eq!(r1.safety_invariant, AUTO_YIELD_SAFETY_INVARIANT);
        assert!(format_auto_yield_recommendation_lines(&r1).is_empty());

        let few_tools = make_batch(vec![
            make_session("claude", 4, low_dw.clone()),
            make_session("claude", 5, low_dw),
        ]);
        let r2 = recommend_auto_yield_from_replay(&few_tools);
        assert!(r2.yield_targets.is_empty());
        assert!(r2.env_spec.is_empty());
        assert_eq!(r2.safety_invariant, AUTO_YIELD_SAFETY_INVARIANT);
    }

    #[test]
    fn replay_rec_does_not_yield_high_savings_sessions() {
        let dw = high_yield_stats();
        let batch = make_batch(vec![
            make_session("claude", 10, dw.clone()),
            make_session("claude", 10, dw),
        ]);
        let rec = recommend_auto_yield_from_replay(&batch);
        assert!(rec.yield_targets.is_empty());
        assert!(rec.env_spec.is_empty());
        assert_eq!(rec.safety_invariant, AUTO_YIELD_SAFETY_INVARIANT);
    }

    #[test]
    fn replay_rec_recommends_single_low_yield_mechanism() {
        let mut dw = high_yield_stats();
        dw.distill_saved_bytes = 500;
        dw.distill_hits = 1;
        let batch = make_batch(vec![
            make_session("claude", 8, dw.clone()),
            make_session("claude", 8, dw),
        ]);
        let rec = recommend_auto_yield_from_replay(&batch);
        assert_eq!(rec.yield_targets, vec!["claude:distill"]);
        assert_eq!(rec.env_spec, "AGENT_BODY_YIELD_A_LAYER=claude:distill");
        assert!(rec.rationale[0].contains("1000 B"));
        assert_eq!(rec.safety_invariant, AUTO_YIELD_SAFETY_INVARIANT);
        assert!(!format_auto_yield_recommendation_lines(&rec).is_empty());
    }

    #[test]
    fn replay_rec_recommends_when_native_coverage_at_least_80_pct() {
        let mut dw = high_yield_stats();
        dw.already_guarded_denies = 8; // total across 2 sessions: 16 native vs 8 hits -> 66.7%
        dw.read_slice_hits = 1;
        dw.guard_denies = 0;
        dw.search_caps = 0; // total across 2 sessions: 16 native vs 2 hits -> 88.9% >= 80%
        let batch = make_batch(vec![
            make_session("agy", 6, dw.clone()),
            make_session("agy", 6, dw),
        ]);
        let rec = recommend_auto_yield_from_replay(&batch);
        assert_eq!(rec.yield_targets, vec!["agy:token_guard"]);
        assert_eq!(rec.env_spec, "AGENT_BODY_YIELD_A_LAYER=agy:token_guard");
        assert!(rec.rationale[0].contains("16/18"));
        assert_eq!(rec.safety_invariant, AUTO_YIELD_SAFETY_INVARIANT);
    }

    #[test]
    fn replay_rec_merges_client_when_all_three_low_yield() {
        let dw = crate::hooks::replay_bench::ReplayPolicyStats {
            baseline_bytes: 500_000,
            distill_saved_bytes: 100,
            read_ledger_saved_bytes: 200,
            read_slice_saved_bytes: 300,
            ..Default::default()
        };
        let batch = make_batch(vec![
            make_session("Claude-Code", 6, dw.clone()),
            make_session("claude", 6, dw.clone()),
            make_session("", 20, dw),
        ]);
        let rec = recommend_auto_yield_from_replay(&batch);
        assert_eq!(rec.yield_targets, vec!["claude"]);
        assert_eq!(rec.env_spec, "AGENT_BODY_YIELD_A_LAYER=claude");
        assert!(rec.rationale[0].contains("全部 3 项 A 层机制"));
        assert_eq!(rec.safety_invariant, AUTO_YIELD_SAFETY_INVARIANT);
    }
}
