//! 产品自我进化可观测性 v2 — 终局罗盘护城河评分、反指标护栏与决策队列。
//!
//! 0 新增 SQLite 表、0 新增 SPI 方法、0 新增 MCP 工具；纯确定性聚合。

use std::collections::BTreeSet;

use agent_body_sdk::KernelEventRecord;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::product_evolution::{round2, AdoptionBreakdown, ClaimStatus, ClaimVerdict, EvalInputs, FeatureAdoptionItem};
use crate::hooks::sovereign_ledger::SovereignLedgerReport;
use crate::storage::models::{AuditEventRecord, MemoryRecord};

pub const PILLAR_QUADRANT_B: &str = "quadrant_b";
pub const PILLAR_QUADRANT_C: &str = "quadrant_c";
pub const PILLAR_QUADRANT_A: &str = "quadrant_a";
pub const PILLAR_BASE_FLOOR: &str = "base_floor";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PillarScore {
    pub pillar_id: String,
    pub title: String,
    pub weight: f64,
    pub score: f64,
    pub status: String,
    #[serde(default)]
    pub claim_ids: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardrailStatus {
    pub id: String,
    pub title: String,
    pub status: String,
    pub tripped: bool,
    pub value_summary: String,
    pub threshold: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionDecisionItem {
    pub action: String,
    pub priority: String,
    pub pillar: String,
    pub target_id: String,
    pub title: String,
    pub rationale: String,
    pub suggested_action: String,
}

pub(super) struct EndgameEvalOutput {
    pub claims: Vec<ClaimVerdict>,
    pub pillar_scores: Vec<PillarScore>,
    pub guardrails: Vec<GuardrailStatus>,
    pub guardrails_tripped: usize,
    pub overall_readiness_score: f64,
    pub overall_verdict: String,
    pub marginal_savings_pct: Option<f64>,
}

pub(super) fn evaluate_endgame_v2(inputs: &EvalInputs) -> EndgameEvalOutput {
    let g1 = eval_g1_kv_cache_write_spike(inputs.ledger.as_ref());
    let g2 = eval_g2_over_distill_fallback(&inputs.hook_telemetry_events, &inputs.audit_events);
    let g3 = eval_g3_false_block_override(&inputs.audit_events);
    let guardrails = vec![g1, g2, g3];
    let guardrails_tripped = guardrails.iter().filter(|g| g.tripped).count();
    let g3_tripped = guardrails.iter().any(|g| g.id == "G3_FALSE_BLOCK_OVERRIDE" && g.tripped);

    let (a1_claim, marginal_savings_pct) = eval_a1_transitional_token_roi(inputs);
    let claims = vec![
        eval_b1_cross_brain_sovereignty(inputs),
        eval_b2_independent_eff_ledger(inputs),
        eval_b3_memory_and_live_falsification(inputs),
        eval_b4_local_privacy_firewall(inputs),
        eval_c1_out_of_band_guard(inputs, g3_tripped),
        eval_c2_physical_host_causality(inputs),
        eval_c3_multi_agent_coordination(inputs),
        eval_c4_aopcc_true_recovery(inputs),
        a1_claim,
        eval_r1_benchmark_and_runtime_floor(inputs),
    ];

    let specs: [(&str, &str, f64); 4] = [
        (PILLAR_QUADRANT_B, "象限 B · 跨大脑主权与独立裁判", 0.35),
        (PILLAR_QUADRANT_C, "象限 C · 跨进程物理控制面", 0.40),
        (PILLAR_QUADRANT_A, "象限 A · 过渡杠杆与减法罗盘", 0.15),
        (PILLAR_BASE_FLOOR, "底盘卫生与基准门槛", 0.10),
    ];
    let (mut pillar_scores, mut weighted_sum) = (Vec::with_capacity(4), 0.0f64);
    for (id, title, weight) in specs {
        let matched: Vec<&ClaimVerdict> = claims.iter().filter(|c| c.pillar == id).collect();
        let evaluated: Vec<&&ClaimVerdict> = matched.iter().filter(|c| c.status != ClaimStatus::InsufficientData).collect();
        let score = if evaluated.is_empty() { 0.0 } else {
            round2(evaluated.iter().map(|c| c.score_pct).sum::<f64>() / evaluated.len() as f64)
        };
        let status = if evaluated.is_empty() { "insufficient_data" } else if score >= 80.0 { "healthy" } else if score >= 60.0 { "evolving" } else { "needs_attention" };
        weighted_sum += weight * score;
        pillar_scores.push(PillarScore {
            pillar_id: id.to_string(), title: title.to_string(), weight, score, status: status.to_string(),
            claim_ids: matched.iter().map(|c| c.id.clone()).collect(),
            summary: format!("{}/{} 断言可评，加权权重 {:.0}%，当前得分 {:.1}", evaluated.len(), matched.len(), weight * 100.0, score),
        });
    }

    let floor_penalty = if claims.iter().any(|c| c.id == "R1_BENCHMARK_AND_RUNTIME_FLOOR" && c.status == ClaimStatus::Miss) { 10.0 } else { 0.0 };
    let overall_readiness_score = round2((weighted_sum - floor_penalty).clamp(0.0, 100.0));
    let overall_verdict = resolve_overall_verdict(guardrails_tripped, overall_readiness_score, &claims);

    EndgameEvalOutput { claims, pillar_scores, guardrails, guardrails_tripped, overall_readiness_score, overall_verdict, marginal_savings_pct }
}

fn resolve_overall_verdict(guardrails_tripped: usize, overall_readiness_score: f64, claims: &[ClaimVerdict]) -> String {
    let insufficient_count = claims.iter().filter(|c| matches!(c.status, ClaimStatus::InsufficientData)).count();
    let evaluated_count = claims.len().saturating_sub(insufficient_count);
    if guardrails_tripped > 0 { "degraded" }
    else if evaluated_count == 0 || (!claims.is_empty() && insufficient_count * 2 > claims.len()) { "insufficient_data" }
    else if overall_readiness_score >= 80.0 { "healthy" }
    else if overall_readiness_score >= 60.0 { "evolving" }
    else { "needs_attention" }.to_string()
}

pub(super) fn classify_adoption_items(adoption: &mut AdoptionBreakdown, marginal_savings_pct: Option<f64>) {
    let low_roi_a = marginal_savings_pct.is_some_and(|pct| pct < 5.0);
    let mut items = Vec::new();
    for (kind, active, list) in [
        ("cli", true, adoption.active_cli_commands.as_slice()),
        ("cli", false, adoption.dark_cli_commands.as_slice()),
        ("mcp", true, adoption.active_mcp_tools.as_slice()),
        ("mcp", false, adoption.dark_mcp_tools.as_slice()),
    ] {
        for name in list {
            let quad = classify_feature_quadrant(name);
            let action = if !active {
                if quad == PILLAR_QUADRANT_A { "SUNSET" } else if quad == PILLAR_QUADRANT_B || quad == PILLAR_QUADRANT_C { "ACTIVATE" } else { "KEEP" }
            } else if quad == PILLAR_QUADRANT_A && low_roi_a { "SUNSET" } else { "KEEP" };
            items.push(FeatureAdoptionItem { kind: kind.to_string(), name: name.clone(), active, strategic_quadrant: quad.to_string(), recommended_action: action.to_string() });
        }
    }
    adoption.items = items;
}

pub(super) fn build_decision_queue(claims: &[ClaimVerdict], guardrails: &[GuardrailStatus], adoption: &AdoptionBreakdown, missing_clusters_count: usize) -> Vec<EvolutionDecisionItem> {
    let (mut queue, mut seen) = (Vec::new(), BTreeSet::new());
    let mut push = |item: EvolutionDecisionItem| {
        if seen.insert(format!("{}:{}", item.action, item.target_id)) { queue.push(item); }
    };

    for g in guardrails.iter().filter(|g| g.tripped) {
        push(EvolutionDecisionItem {
            action: "FIX_DEBT".to_string(), priority: "P0".to_string(), pillar: PILLAR_BASE_FLOOR.to_string(),
            target_id: g.id.clone(), title: format!("反指标护栏触发: {}", g.title),
            rationale: format!("{} (阈值 {})", g.value_summary, g.threshold), suggested_action: g.detail.clone(),
        });
    }
    for c in claims {
        match c.status {
            ClaimStatus::Miss => push(EvolutionDecisionItem {
                action: "FIX_DEBT".to_string(), priority: if c.pillar == PILLAR_QUADRANT_A { "P1" } else { "P0" }.to_string(),
                pillar: c.pillar.clone(), target_id: c.id.clone(), title: format!("未达标断言: {}", c.name),
                rationale: format!("{} | {}", c.observed_summary, c.gap_summary), suggested_action: c.recommended_action.clone(),
            }),
            ClaimStatus::Partial | ClaimStatus::InsufficientData if c.pillar == PILLAR_QUADRANT_B || c.pillar == PILLAR_QUADRANT_C => {
                let action = if c.sample_size == 0 { "ACTIVATE" } else { "INVEST" };
                push(EvolutionDecisionItem {
                    action: action.to_string(), priority: if action == "ACTIVATE" { "P1" } else { "P2" }.to_string(),
                    pillar: c.pillar.clone(), target_id: c.id.clone(),
                    title: format!("{}: {}", if action == "ACTIVATE" { "待激活护城河" } else { "待加深护城河" }, c.name),
                    rationale: format!("{} | {}", c.observed_summary, c.gap_summary), suggested_action: c.recommended_action.clone(),
                });
            }
            ClaimStatus::Partial if c.pillar == PILLAR_QUADRANT_A => push(EvolutionDecisionItem {
                action: "SUNSET".to_string(), priority: "P2".to_string(), pillar: c.pillar.clone(), target_id: c.id.clone(),
                title: format!("评估收敛象限 A 投入: {}", c.name), rationale: c.gap_summary.clone(),
                suggested_action: "若边际收益持续低于 5%，降低默认暴露面或转为按需调用".to_string(),
            }),
            _ => {}
        }
    }
    let mut activate_groups: std::collections::BTreeMap<(String, String), Vec<&FeatureAdoptionItem>> = Default::default();
    let mut sunset_groups: std::collections::BTreeMap<(String, String), Vec<&FeatureAdoptionItem>> = Default::default();
    for item in &adoption.items {
        let key = (item.strategic_quadrant.clone(), item.kind.clone());
        if item.recommended_action == "ACTIVATE" && !item.active {
            activate_groups.entry(key).or_default().push(item);
        } else if item.recommended_action == "SUNSET" {
            sunset_groups.entry(key).or_default().push(item);
        }
    }
    let quad_label = |q: &str| match q {
        PILLAR_QUADRANT_A => "象限 A",
        PILLAR_QUADRANT_B => "象限 B",
        PILLAR_QUADRANT_C => "象限 C",
        _ => "底盘",
    };
    let preview_names = |items: &[&FeatureAdoptionItem]| -> String {
        let mut names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        names.sort_unstable();
        let shown: Vec<&str> = names.iter().copied().take(5).collect();
        if names.len() > 5 {
            format!("{} 等 {} 项", shown.join(", "), names.len())
        } else {
            shown.join(", ")
        }
    };
    for ((quad, kind), items) in activate_groups {
        let kind_upper = kind.to_ascii_uppercase();
        push(EvolutionDecisionItem {
            action: "ACTIVATE".to_string(),
            priority: "P2".to_string(),
            pillar: quad.clone(),
            target_id: format!("dark_activate:{}:{}", quad, kind),
            title: format!("暗特性待激活汇总: {} {} ({} 项)", quad_label(&quad), kind_upper, items.len()),
            rationale: format!("窗口内零活跃调用: {}", preview_names(&items)),
            suggested_action: "补齐默认触发入口或在工作流中验证真实收益".to_string(),
        });
    }
    for ((quad, kind), items) in sunset_groups {
        let kind_upper = kind.to_ascii_uppercase();
        let dark_n = items.iter().filter(|i| !i.active).count();
        let active_n = items.len().saturating_sub(dark_n);
        let reason_prefix = if active_n > 0 && dark_n > 0 {
            format!("活跃 {} 项边际节省低于 5%，暗特性 {} 项长期沉寂", active_n, dark_n)
        } else if active_n > 0 {
            "象限 A 边际节省低于 5%，进入减法审视".to_string()
        } else {
            "象限 A 能力长期沉寂，建议收敛".to_string()
        };
        push(EvolutionDecisionItem {
            action: "SUNSET".to_string(),
            priority: "P2".to_string(),
            pillar: quad.clone(),
            target_id: format!("sunset_group:{}:{}", quad, kind),
            title: format!("减法候选汇总: {} {} ({} 项)", quad_label(&quad), kind_upper, items.len()),
            rationale: format!("{}: {}", reason_prefix, preview_names(&items)),
            suggested_action: "保持 deferred、合并入口或规划退役".to_string(),
        });
    }
    if missing_clusters_count > 0 {
        push(EvolutionDecisionItem {
            action: "INVEST".to_string(), priority: "P1".to_string(), pillar: PILLAR_QUADRANT_C.to_string(),
            target_id: "missing_capability_clusters".to_string(), title: format!("补齐高频失败处方聚类 ({} 类)", missing_clusters_count),
            rationale: "存在重复未命中的环境/工具自愈失配样本".to_string(), suggested_action: "按 missing_capability_clusters 优先级增补 AOPCC 处方规则".to_string(),
        });
    }
    let prio_rank = |p: &str| match p { "P0" => 0, "P1" => 1, _ => 2 };
    let act_rank = |a: &str| match a { "FIX_DEBT" => 0, "ACTIVATE" => 1, "INVEST" => 2, _ => 3 };
    queue.sort_by(|a, b| prio_rank(&a.priority).cmp(&prio_rank(&b.priority)).then_with(|| act_rank(&a.action).cmp(&act_rank(&b.action))).then_with(|| a.target_id.cmp(&b.target_id)));
    queue
}

fn eval_g1_kv_cache_write_spike(ledger: Option<&SovereignLedgerReport>) -> GuardrailStatus {
    let thr = "cache_write_pct <= 25.0% (sessions >= 3)";
    let Some(l) = ledger else {
        return GuardrailStatus { id: "G1_KV_CACHE_WRITE_SPIKE".into(), title: "KV Cache 写入飙升护栏".into(), status: "observing".into(), tripped: false, value_summary: "ledger=none".into(), threshold: thr.into(), detail: "轻量模式未扫描宿主 transcript，暂处于观察态".into() };
    };
    let total_sessions: usize = l.per_brain.iter().map(|b| b.sessions).sum();
    let (mut input_tok, mut create_tok, mut read_tok) = (0u64, 0u64, 0u64);
    for b in &l.per_brain {
        input_tok = input_tok.saturating_add(b.total_input_tokens);
        create_tok = create_tok.saturating_add(b.total_cache_creation_tokens);
        read_tok = read_tok.saturating_add(b.total_cache_read_tokens);
    }
    let denom = input_tok.saturating_add(create_tok).saturating_add(read_tok);
    let weighted_pct = if denom > 0 { create_tok as f64 / denom as f64 * 100.0 }
        else if total_sessions > 0 { l.per_brain.iter().map(|b| b.cache_write_pct * b.sessions as f64).sum::<f64>() / total_sessions as f64 }
        else { 0.0 };
    let (status, tripped, detail) = if total_sessions < 3 { ("observing", false, format!("会话样本 {}/3 不足", total_sessions)) }
        else if weighted_pct > 25.0 { ("tripped", true, "排查高频 Hook 注入破坏前缀缓存或系统提示词抖动".to_string()) }
        else { ("ok", false, "缓存写入占比处于安全区间".to_string()) };
    GuardrailStatus { id: "G1_KV_CACHE_WRITE_SPIKE".into(), title: "KV Cache 写入飙升护栏".into(), status: status.into(), tripped, value_summary: format!("cache_write={:.1}% (sessions={})", weighted_pct, total_sessions), threshold: thr.into(), detail }
}

fn eval_g2_over_distill_fallback(ht_events: &[KernelEventRecord], audit_events: &[AuditEventRecord]) -> GuardrailStatus {
    let distill_ts: Vec<(i64, String)> = ht_events.iter()
        .filter(|rec| rec.event_type == "hook.telemetry.distill" || rec.payload.get("kind").and_then(Value::as_str) == Some("distill"))
        .filter_map(|rec| Some((parse_rfc3339_ts(&rec.occurred_at)?, rec.payload.get("detail").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase())))
        .collect();
    let audit_reads: Vec<(i64, String)> = audit_events.iter()
        .filter(|ev| matches!(ev.category.as_str(), "hook_post_exec" | "hook_pre_guard"))
        .filter_map(|ev| {
            let act = ev.action.to_ascii_lowercase();
            (act.contains("read") || matches!(act.as_str(), "cat" | "sed" | "head" | "tail" | "view_file"))
                .then(|| parse_rfc3339_ts(&ev.created_at).map(|ts| (ts, ev.target_id.to_ascii_lowercase())))?
        }).collect();
    let ht_fallbacks: Vec<i64> = ht_events.iter()
        .filter(|rec| rec.payload.get("action_kind").and_then(Value::as_str).unwrap_or("").contains("fallback") || rec.payload.get("outcome").and_then(Value::as_str) == Some("fallback"))
        .filter_map(|rec| parse_rfc3339_ts(&rec.occurred_at)).collect();
    let total = distill_ts.len();
    let fallbacks = distill_ts.iter().filter(|(ts, hint)| {
        audit_reads.iter().any(|(rts, tgt)| *rts >= *ts && (*rts - *ts) <= 180 && (tgt.is_empty() || hint.is_empty() || hint.contains(tgt) || tgt.contains(hint)))
            || ht_fallbacks.iter().any(|fts| *fts >= *ts && (*fts - *ts) <= 180)
    }).count();
    let rate = if total > 0 { fallbacks as f64 / total as f64 * 100.0 } else { 0.0 };
    let (status, tripped, detail) = if total < 5 { ("observing", false, format!("distill 样本 {}/5 不足", total)) }
        else if rate > 20.0 { ("tripped", true, "压缩摘要后 180s 内频繁回退全文读取，应放宽 distill 保留度".to_string()) }
        else { ("ok", false, "过度压缩回退率可控".to_string()) };
    GuardrailStatus { id: "G2_OVER_DISTILL_FALLBACK".into(), title: "过度蒸馏回退护栏".into(), status: status.into(), tripped, value_summary: format!("fallback={}/{} ({:.1}%)", fallbacks, total, rate), threshold: "fallback_rate <= 20.0% (distill >= 5)".into(), detail }
}

fn normalize_guard_target(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_explicit_override_flag(ev: &AuditEventRecord) -> bool {
    ev.before_after_delta.as_object().is_some_and(|obj| {
        ["override", "bypass", "user_approved"]
            .iter()
            .any(|k| obj.get(*k).and_then(Value::as_bool) == Some(true))
    })
}

fn target_hash_of(ev: &AuditEventRecord) -> Option<&str> {
    ev.before_after_delta
        .get("target_hash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn is_truncated_target(ev: &AuditEventRecord) -> bool {
    ev.before_after_delta
        .get("target_truncated")
        .and_then(Value::as_bool)
        == Some(true)
        || ev.target_id.chars().count() >= 120
}

fn has_zero_warnings(ev: &AuditEventRecord) -> bool {
    ev.before_after_delta
        .get("warnings_count")
        .and_then(Value::as_u64)
        == Some(0)
}

fn eval_g3_false_block_override(audit_events: &[AuditEventRecord]) -> GuardrailStatus {
    let mut sorted: Vec<(i64, &AuditEventRecord)> = audit_events.iter()
        .filter(|e| matches!(e.category.as_str(), "hook_pre_guard" | "hook_post_exec"))
        .filter_map(|e| Some((parse_rfc3339_ts(&e.created_at)?, e))).collect();
    sorted.sort_by_key(|(ts, _)| *ts);
    let (mut blocked, mut overridden, mut compliant_rewrites) = (0usize, 0usize, 0usize);
    for (i, (ts1, ev1)) in sorted.iter().enumerate() {
        if ev1.category != "hook_pre_guard" || ev1.outcome != "blocked" { continue; }
        blocked += 1;
        let norm_b = normalize_guard_target(&ev1.target_id);
        let (mut is_override, mut saw_rewrite) = (false, false);
        for (_, ev2) in sorted.iter().skip(i + 1).take_while(|(ts2, _)| *ts2 - *ts1 <= 60) {
            if !ev2.action.eq_ignore_ascii_case(&ev1.action) || !matches!(ev2.outcome.as_str(), "success" | "warn") {
                continue;
            }
            if has_explicit_override_flag(ev2) {
                is_override = true;
                break;
            }
            if let (Some(h1), Some(h2)) = (target_hash_of(ev1), target_hash_of(ev2)) {
                if h1 == h2 {
                    is_override = true;
                    break;
                }
                saw_rewrite = true;
                continue;
            }
            let norm_n = normalize_guard_target(&ev2.target_id);
            if !norm_b.is_empty() && norm_n == norm_b {
                if ev2.category == "hook_pre_guard"
                    && ev2.outcome == "success"
                    && is_truncated_target(ev1)
                    && is_truncated_target(ev2)
                    && has_zero_warnings(ev2)
                {
                    saw_rewrite = true;
                } else {
                    is_override = true;
                    break;
                }
            } else if !norm_n.is_empty() && norm_n != norm_b {
                saw_rewrite = true;
            }
        }
        if is_override {
            overridden += 1;
        } else if saw_rewrite {
            compliant_rewrites += 1;
        }
    }
    let rate = if blocked > 0 { overridden as f64 / blocked as f64 * 100.0 } else { 0.0 };
    let (status, tripped, detail) = if blocked < 5 { ("observing", false, format!("拦截样本 {}/5 不足", blocked)) }
        else if rate > 15.0 { ("tripped", true, "拦截后 60s 内同目标频繁放行/绕过，检查护栏误杀规则".to_string()) }
        else { ("ok", false, "真实同目标绕过率可控（合规改写已单列）".to_string()) };
    GuardrailStatus { id: "G3_FALSE_BLOCK_OVERRIDE".into(), title: "误拦绕过护栏".into(), status: status.into(), tripped, value_summary: format!("override={}/{} ({:.1}%), compliant_rewrites={}", overridden, blocked, rate, compliant_rewrites), threshold: "override_rate <= 15.0% (blocked >= 5)".into(), detail }
}

#[allow(clippy::too_many_arguments)]
fn mk_claim(pillar: &str, id: &str, name: &str, advertised_claim: &str, target_threshold: &str, observed_value: Option<f64>, observed_summary: String, sample_size: usize, status: ClaimStatus, score_pct: f64, gap_summary: String, recommended_action: &str) -> ClaimVerdict {
    ClaimVerdict { id: id.into(), pillar: pillar.into(), name: name.into(), advertised_claim: advertised_claim.into(), target_threshold: target_threshold.into(), observed_value, observed_summary, sample_size, status, score_pct: round2(score_pct), gap_summary, recommended_action: recommended_action.into() }
}

fn eval_b1_cross_brain_sovereignty(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut same_brain, mut cross_window, mut families) = (0usize, 0usize, BTreeSet::new());
    for cp in &inputs.checkpoints {
        let from_fam = normalize_brain_family(&cp.from_brain);
        if !from_fam.is_empty() { families.insert(from_fam.clone()); }
        if cp.status == "resumed" {
            if let Some(by) = cp.resumed_by_brain.as_deref().filter(|s| !is_non_brain_sentinel(s)) {
                let to_fam = normalize_brain_family(by);
                if !to_fam.is_empty() { families.insert(to_fam.clone()); }
                if !from_fam.is_empty() && !to_fam.is_empty() && from_fam != to_fam { cross_window += 1; } else { same_brain += 1; }
            }
        }
    }
    let all_time_cross = inputs.ledger.as_ref().map(|l| l.quadrant_c_hard_limits.cross_brain_handoff_count).unwrap_or(0);
    if let Some(l) = &inputs.ledger {
        for b in &l.quadrant_c_hard_limits.distinct_checkpoint_brains {
            let f = normalize_brain_family(b);
            if !f.is_empty() { families.insert(f); }
        }
    }
    let (distinct_n, total) = (families.len(), inputs.checkpoints.len());
    let (st, score, gap) = if total == 0 && all_time_cross == 0 {
        (ClaimStatus::InsufficientData, 0.0, "窗口内无接力胶囊样本".to_string())
    } else if cross_window >= 2 && distinct_n >= 2 {
        (ClaimStatus::Pass, (85.0 + (cross_window as f64).min(5.0) * 3.0).clamp(85.0, 100.0), "真实异构跨大脑接力已达成".to_string())
    } else if same_brain > 0 || all_time_cross > 0 || cross_window == 1 {
        let g = if cross_window > 0 { format!("窗口内仅 {} 次异构接力（需 >= 2）", cross_window) } else { format!("仅同构续写 ({})，尚无窗口内异构跨大脑接力", same_brain) };
        (ClaimStatus::Partial, 62.0, g)
    } else { (ClaimStatus::Miss, 30.0, "存在胶囊但均未被消费".to_string()) };
    mk_claim(PILLAR_QUADRANT_B, "B1_CROSS_BRAIN_SOVEREIGNTY", "跨大脑零锁定接力主权", "支持异构 AI 大脑之间真实交接胶囊续传", "窗口内 cross_brain >= 2 且 distinct_families >= 2",
        (total > 0 || all_time_cross > 0).then_some(cross_window as f64),
        format!("cross_win={}, same_win={}, all_time_cross={}, families={}", cross_window, same_brain, all_time_cross, distinct_n),
        total, st, score, gap, "在第二个异构客户端验证 handoff_resume 闭环")
}

fn eval_b2_independent_eff_ledger(inputs: &EvalInputs) -> ClaimVerdict {
    let brief_events = inputs.audit_events.iter().filter(|e| e.category == "brief_lease" || e.source_channel == "brief").count();
    if let Some(l) = &inputs.ledger {
        let qb = &l.quadrant_b_vendor_conflict;
        let (detected, enforced, read_only) = (qb.brains_detected.len(), qb.brains_enforced.len() + qb.brains_enforced_via_shim.len(), qb.brains_read_only.len());
        let eff_units: f64 = l.per_brain.iter().map(|b| b.effective_input_cost_units).sum();
        let (mut tok_denom, mut weighted_hit) = (0u64, 0.0f64);
        for b in &l.per_brain {
            let w = b.total_input_tokens.saturating_add(b.total_cache_creation_tokens).saturating_add(b.total_cache_read_tokens);
            tok_denom = tok_denom.saturating_add(w);
            weighted_hit += b.avg_cache_hit_pct * w as f64;
        }
        let avg_hit = if tok_denom > 0 { weighted_hit / tok_denom as f64 } else { 0.0 };
        let tier_mix: Vec<String> = l.per_brain.iter().map(|b| format!("{}:{}", b.brain_client, b.enforcement_tier)).collect();
        let (st, score, gap) = if detected == 0 { (ClaimStatus::InsufficientData, 0.0, "账本未检测到活跃客户端".to_string()) }
            else if detected >= 2 && enforced >= 1 && avg_hit >= 50.0 {
                (ClaimStatus::Pass, (82.0 + (enforced as f64 / detected as f64) * 12.0 + (avg_hit - 50.0).clamp(0.0, 50.0) / 50.0 * 6.0).clamp(82.0, 100.0), "多大脑独立防浪费账本已生效".to_string())
            } else if enforced >= 1 || detected >= 2 { (ClaimStatus::Partial, 64.0, format!("enforced={}/{}, avg_cache_hit={:.1}%", enforced, detected, avg_hit)) }
            else { (ClaimStatus::Miss, 38.0, "仅存在只读客户端，缺少物理强控护栏".to_string()) };
        return mk_claim(PILLAR_QUADRANT_B, "B2_INDEPENDENT_EFF_LEDGER", "独立防浪费效能账本", "跨客户端统一计量 EFF_UNITS、缓存命中与 SKILL 泄漏税", "detected >= 2, enforced >= 1, cache_hit >= 50%",
            (detected > 0).then_some(round2(eff_units)),
            format!("det={}, enf={}, ro={}, EFF={:.1}, hit={:.1}%, skill_leak={}tok/vault_save={}tok, tiers=[{}]", detected, enforced, read_only, eff_units, avg_hit, qb.skill_leaked_description_tokens, qb.skill_cold_vault_saved_tokens, tier_mix.join(",")),
            l.scanned_sessions.max(detected), st, score, gap, "扩大 os_pretool_hook/shim 覆盖以减少 read-only 盲区");
    }
    let (clients, sample) = (inputs.hook_telemetry.by_brain_client.len(), inputs.hook_telemetry.total_events + brief_events);
    let (st, score, gap) = if sample < 3 { (ClaimStatus::InsufficientData, 0.0, "未加载宿主账本且 hook_telemetry/brief_lease 样本 < 3".to_string()) }
        else { (ClaimStatus::Partial, 60.0, "DB-only 模式未扫描 transcript（已用遥测替代观察）".to_string()) };
    mk_claim(PILLAR_QUADRANT_B, "B2_INDEPENDENT_EFF_LEDGER", "独立防浪费效能账本", "跨客户端统一计量 EFF_UNITS、缓存命中与 SKILL 泄漏税", "detected >= 2, enforced >= 1, cache_hit >= 50%",
        (sample > 0).then_some(clients as f64), format!("ledger=skipped, ht_clients={}, ht_events={}, brief_lease={}", clients, inputs.hook_telemetry.total_events, brief_events),
        sample, st, score, gap, "运行 `agent-body hooks audit --sovereign` 生成完整跨大脑账本")
}

fn eval_b3_memory_and_live_falsification(inputs: &EvalInputs) -> ClaimVerdict {
    let active: Vec<&MemoryRecord> = inputs.memories.iter().filter(|m| m.status == "active").collect();
    let mem_n = active.len();
    let accessed = active.iter().filter(|m| m.access_count > 0).count();
    let conflict = active.iter().filter(|m| !m.contradiction_refs.is_empty()).count();
    let reuse_pct = if mem_n > 0 { accessed as f64 / mem_n as f64 * 100.0 } else { 0.0 };
    let conflict_pct = if mem_n > 0 { conflict as f64 / mem_n as f64 * 100.0 } else { 0.0 };
    let (mut shadow_search, mut shadow_search_ok, mut shadow_hook, mut lease_mislead, mut manual_ab) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for ev in &inputs.audit_events {
        if ev.category == "ab_shadow" {
            match ev.before_after_delta.get("kind").and_then(Value::as_str).unwrap_or("") {
                "asset_search" => { shadow_search += 1; if ev.outcome == "success" { shadow_search_ok += 1; } }
                "hook_pre" => shadow_hook += 1,
                "lease_mislead" => lease_mislead += 1,
                _ => {}
            }
        } else if ev.category == "ab_compare" || ev.action == "ab_compare" { manual_ab += 1; }
    }
    let shadow_total = shadow_search + shadow_hook + lease_mislead;
    let shadow_ok_pct = if shadow_search > 0 { shadow_search_ok as f64 / shadow_search as f64 * 100.0 } else { 100.0 };
    let (st, score, gap) = if mem_n < 3 && shadow_total == 0 {
        (ClaimStatus::InsufficientData, 0.0, "活跃记忆 < 3 且无 live ab_shadow 样本".to_string())
    } else if mem_n >= 3 {
        let mem_ok = reuse_pct >= 30.0 && conflict_pct <= 10.0;
        let shadow_ok = shadow_search < 20 || (shadow_ok_pct >= 90.0 && lease_mislead == 0);
        if mem_ok && shadow_ok {
            let bonus = if shadow_search >= 20 { 5.0 } else { 0.0 };
            (ClaimStatus::Pass, (85.0 + (reuse_pct - 30.0).min(70.0) / 70.0 * 10.0 + bonus).clamp(85.0, 100.0),
             if shadow_search < 20 { format!("记忆达标；live ab_shadow={}/20 持续累积", shadow_search) } else { "记忆复用与 live 证伪双达标".to_string() })
        } else if reuse_pct < 15.0 || conflict_pct > 20.0 || (!mem_ok && !shadow_ok) || (shadow_search >= 20 && shadow_ok_pct < 80.0) {
            (ClaimStatus::Miss, (reuse_pct.min(30.0) / 30.0 * 35.0 + (20.0 - conflict_pct.min(20.0)) / 20.0 * 14.0).clamp(0.0, 49.0),
             format!("reuse={:.1}%, conflict={:.1}%, shadow_ok={:.1}%, lease_mislead={}", reuse_pct, conflict_pct, shadow_ok_pct, lease_mislead))
        } else { (ClaimStatus::Partial, 65.0, format!("单维待改进: reuse={:.1}%, conflict={:.1}%, manual_ab={}", reuse_pct, conflict_pct, manual_ab)) }
    } else if shadow_search >= 20 {
        if shadow_ok_pct >= 90.0 && lease_mislead == 0 { (ClaimStatus::Pass, 88.0, "live ab_shadow 达标".to_string()) }
        else { (ClaimStatus::Miss, 40.0, format!("live ab_shadow 非回归率仅 {:.1}%", shadow_ok_pct)) }
    } else { (ClaimStatus::InsufficientData, 0.0, format!("live ab_shadow={}/20, manual_ab={}", shadow_search, manual_ab)) };
    mk_claim(PILLAR_QUADRANT_B, "B3_MEMORY_AND_LIVE_FALSIFICATION", "记忆复用与实时证伪裁判", "长期记忆高复用低冲突，并区分被动 live ab_shadow 与手动 CLI ab_compare", "reuse >= 30%, conflict <= 10%; shadow_ok >= 90% (>=20)",
        (mem_n > 0).then_some(round2(reuse_pct)),
        format!("mem_reuse={}/{} ({:.1}%), conflict={:.1}%; live_shadow(search={}/{}, hook_pre={}, mislead={}) | manual_ab_compare={}", accessed, mem_n, reuse_pct, conflict_pct, shadow_search_ok, shadow_search, shadow_hook, lease_mislead, manual_ab),
        mem_n + shadow_total, st, score, gap, "消解记忆冲突并扩充被动 asset_search Shadow A/B 样本")
}

fn eval_b4_local_privacy_firewall(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut leaks, mut mem_scanned, mut audit_scanned, mut secret_blocks) = (0usize, 0usize, 0usize, 0usize);
    for m in inputs.memories.iter().take(200) {
        mem_scanned += 1;
        if contains_high_conf_secret(&m.content) || m.summary.as_deref().is_some_and(contains_high_conf_secret) { leaks += 1; }
    }
    for ev in inputs.audit_events.iter().take(200) {
        audit_scanned += 1;
        let delta_str = ev.before_after_delta.to_string();
        if contains_high_conf_secret(&delta_str) { leaks += 1; }
        if matches!(ev.category.as_str(), "hook_pre_guard" | "hook_pre_token_guard") && ev.outcome == "blocked"
            && ["secret", "token", "key", "password", "credential", "redact"].iter().any(|k| delta_str.to_ascii_lowercase().contains(k))
        { secret_blocks += 1; }
    }
    let total = mem_scanned + audit_scanned;
    let (st, score, gap) = if leaks > 0 { (ClaimStatus::Miss, 0.0, format!("检测到 {} 处疑似未脱敏高置信度密钥", leaks)) }
        else if total == 0 { (ClaimStatus::InsufficientData, 0.0, "无本地记忆或审计记录可供隐私扫描".to_string()) }
        else if total < 5 { (ClaimStatus::InsufficientData, 0.0, format!("本地隐私扫描样本不足 ({}/5，mem={}, audit={})", total, mem_scanned, audit_scanned)) }
        else { (ClaimStatus::Pass, if secret_blocks > 0 { 92.0 } else { 86.0 }, "零高置信度密钥泄漏（Local-First 防火墙清洁）".to_string()) };
    mk_claim(PILLAR_QUADRANT_B, "B4_LOCAL_PRIVACY_FIREWALL", "本地隐私与密钥防火墙", "记忆与审计增量保持零未脱敏高置信密钥泄漏", "unredacted_secret_leaks == 0",
        (total >= 5 || leaks > 0).then_some(leaks as f64), format!("leaks={}, scanned(mem={}, audit={}), secret_blocks={}", leaks, mem_scanned, audit_scanned, secret_blocks),
        total, st, score, gap, "发现泄漏后立即轮换凭证并加固脱敏 redactor")
}

fn eval_c1_out_of_band_guard(inputs: &EvalInputs, g3_tripped: bool) -> ClaimVerdict {
    let (mut guard_ok, mut guard_warn, mut guard_blocked, mut token_guard) = (0usize, 0usize, 0usize, 0usize);
    for ev in &inputs.audit_events {
        match ev.category.as_str() {
            "hook_pre_guard" => match ev.outcome.as_str() { "success" => guard_ok += 1, "warn" => guard_warn += 1, "blocked" => guard_blocked += 1, _ => {} },
            "hook_pre_token_guard" => token_guard += 1,
            _ => {}
        }
    }
    let guard_total = guard_ok + guard_warn + guard_blocked + token_guard;
    let enforced = inputs.ledger.as_ref().map(|l| l.quadrant_b_vendor_conflict.brains_enforced.len() + l.quadrant_b_vendor_conflict.brains_enforced_via_shim.len()).unwrap_or(0);
    let soft_only = inputs.ledger.as_ref().map(|l| l.quadrant_b_vendor_conflict.brains_read_only.len()).unwrap_or(0);
    let (st, score, gap) = if guard_total == 0 && enforced == 0 { (ClaimStatus::InsufficientData, 0.0, "无 hook_pre_guard / token_guard 事件且无强控客户端".to_string()) }
        else if g3_tripped { (ClaimStatus::Miss, 35.0, "G3 误拦重写护栏已触发，须优先校准拦截阈值".to_string()) }
        else if guard_total >= 5 && (enforced > 0 || inputs.ledger.is_none()) { (ClaimStatus::Pass, (85.0 + (guard_blocked + token_guard).min(10) as f64).clamp(85.0, 95.0), "带外物理拦截正常且无误杀告警".to_string()) }
        else { (ClaimStatus::Partial, 66.0, format!("guard_events={}, enforced={}, soft_only={}", guard_total, enforced, soft_only)) };
    mk_claim(PILLAR_QUADRANT_C, "C1_OUT_OF_BAND_GUARD", "带外物理安全护栏", "在工具执行前由 OS Hook/Shim 拦截风险与浪费动作", "guard_events >= 5 且 G3 未触发",
        (guard_total > 0).then_some(guard_total as f64), format!("pre_guard(ok={}, warn={}, blk={}), token_guard={}, enf={}, soft={}", guard_ok, guard_warn, guard_blocked, token_guard, enforced, soft_only),
        guard_total, st, score, gap, "确保主力客户端挂载 os_pretool_hook 并控制误拦率")
}

fn eval_c2_physical_host_causality(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut in_agent, mut out_of_agent) = (0usize, 0usize);
    if !inputs.audit_kernel_events.is_empty() {
        for rec in &inputs.audit_kernel_events {
            match rec.event_type.as_str() { "audit.in_agent" => in_agent += 1, "audit.out_of_agent" => out_of_agent += 1, _ => {} }
        }
    } else {
        for ev in &inputs.audit_events {
            match ev.domain.as_str() { "IN_AGENT" => in_agent += 1, "OUT_OF_AGENT" => out_of_agent += 1, _ => {} }
        }
    }
    let session_close = inputs.audit_events.iter().filter(|e| e.category == "session_close").count();
    let fs_watch = inputs.audit_events.iter().filter(|e| matches!(e.category.as_str(), "fs_watch_sync" | "fs_watch_delete")).count();
    let causal_total = in_agent + out_of_agent + session_close + fs_watch;
    if causal_total < 3 {
        let ae_str = inputs.anti_entropy_score.map(|v| format!("{:.1}", v)).unwrap_or_else(|| "skip".into());
        return mk_claim(
            PILLAR_QUADRANT_C,
            "C2_PHYSICAL_HOST_CAUSALITY",
            "宿主机物理因果与稳态",
            "统一追踪 IN_AGENT/OUT_OF_AGENT 因果并维持高稳态分",
            "稳态 >= 85 且抗熵增 >= 85",
            None,
            format!("in_agent={}, out_of_agent={}, session_close={}, fs_watch={}, homeo={:.1}, ae={}", in_agent, out_of_agent, session_close, fs_watch, inputs.homeostasis_score, ae_str),
            causal_total,
            ClaimStatus::InsufficientData,
            0.0,
            format!("因果观测样本不足 ({}/3，in_agent={}, out_of_agent={}, session_close={}, fs_watch={})", causal_total, in_agent, out_of_agent, session_close, fs_watch),
            "执行 anti_entropy repair 或检查 watcher/session_close 覆盖",
        );
    }
    let (h, combined) = (inputs.homeostasis_score, match inputs.anti_entropy_score { Some(ae) => (inputs.homeostasis_score + ae) / 2.0, None => inputs.homeostasis_score });
    let (st, score, gap) = if combined >= 85.0 && inputs.anti_entropy_score.is_none_or(|ae| ae >= 85.0) { (ClaimStatus::Pass, combined, "稳态与宿主因果账本健康".to_string()) }
        else if let Some(ae) = inputs.anti_entropy_score.filter(|&ae| combined >= 85.0 && ae < 85.0) { (ClaimStatus::Partial, combined, format!("抗熵增评分 {:.1} < 85（综合 {:.1}）", ae, combined)) }
        else if combined >= 70.0 { (ClaimStatus::Partial, combined, format!("稳态/抗熵增综合 {:.1} < 85", combined)) }
        else { (ClaimStatus::Miss, combined.clamp(0.0, 69.0), format!("宿主稳态偏低 ({:.1})", combined)) };
    mk_claim(PILLAR_QUADRANT_C, "C2_PHYSICAL_HOST_CAUSALITY", "宿主机物理因果与稳态", "统一追踪 IN_AGENT/OUT_OF_AGENT 因果并维持高稳态分", "稳态 >= 85 且抗熵增 >= 85",
        Some(round2(combined)),
        format!("in_agent={}, out_of_agent={}, session_close={}, fs_watch={}, homeo={:.1}, ae={}", in_agent, out_of_agent, session_close, fs_watch, h, inputs.anti_entropy_score.map(|v| format!("{:.1}", v)).unwrap_or_else(|| "skip".into())),
        causal_total.max(1), st, score, gap, "执行 anti_entropy repair 或检查 watcher/session_close 覆盖")
}

fn eval_c3_multi_agent_coordination(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut lock_events, mut gc_or_force) = (0usize, 0usize);
    for rec in &inputs.coordination_events {
        if rec.event_type.starts_with("coordination.lock.") {
            lock_events += 1;
            if matches!(rec.event_type.as_str(), "coordination.lock.force_released" | "coordination.lock.gc") { gc_or_force += 1; }
        }
    }
    let mesh_events = inputs.audit_events.iter().filter(|e| e.category == "mesh_collab" || e.source_channel == "mesh").count();
    let now_iso = Utc::now().to_rfc3339();
    let (mut active_locks, mut expired_locks) = (0usize, 0usize);
    for l in &inputs.coordination_locks { if l.expires_at < now_iso { expired_locks += 1; } else { active_locks += 1; } }
    let total = lock_events + mesh_events + active_locks + expired_locks;
    let (st, score, gap) = if total == 0 { (ClaimStatus::InsufficientData, 0.0, "窗口内无协作锁或 Mesh 协同事件".to_string()) }
        else if expired_locks > active_locks && expired_locks >= 3 { (ClaimStatus::Miss, 35.0, format!("存在 {} 把过期未清理协作锁", expired_locks)) }
        else if (lock_events >= 1 || mesh_events >= 1) && expired_locks == 0 { (ClaimStatus::Pass, (85.0 + (lock_events + mesh_events).min(10) as f64).clamp(85.0, 95.0), "跨进程协作与锁卫生正常".to_string()) }
        else { (ClaimStatus::Partial, 66.0, format!("locks(act={}, exp={}), lock_ev={}, mesh={}", active_locks, expired_locks, lock_events, mesh_events)) };
    mk_claim(PILLAR_QUADRANT_C, "C3_MULTI_AGENT_COORDINATION", "多 Agent 跨进程物理协调", "提供可观测的互斥协作锁、GC 回收与 Mesh 协同通道", "有协作活动且 expired_locks == 0",
        (total > 0).then_some((lock_events + mesh_events) as f64), format!("lock_ev={} (gc/force={}), mesh={}, active_locks={}, expired_locks={}", lock_events, gc_or_force, mesh_events, active_locks, expired_locks),
        total, st, score, gap, "定期触发锁 GC 并保持并发写任务走 coordination lock")
}

fn eval_c4_aopcc_true_recovery(inputs: &EvalInputs) -> ClaimVerdict {
    let (mut raw_rec, mut raw_fail, mut env_rec, mut env_fail, mut excluded_tdd) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for ev in inputs.audit_events.iter().filter(|e| e.category == "hook_post_recovery") {
        match ev.outcome.as_str() {
            "recovered" => { raw_rec += 1; env_rec += 1; }
            "failed" => { raw_fail += 1; if is_tdd_compile_or_test(ev) { excluded_tdd += 1; } else { env_fail += 1; } }
            _ => {}
        }
    }
    let mut timeline: Vec<(i64, &AuditEventRecord)> = inputs.audit_events.iter()
        .filter(|e| matches!(e.category.as_str(), "hook_post_exec" | "hook_pre_guard" | "hook_post_recovery"))
        .filter_map(|e| Some((parse_rfc3339_ts(&e.created_at)?, e))).collect();
    timeline.sort_by_key(|(ts, _)| *ts);
    let (mut nh_ok, mut nh_fail) = (0usize, 0usize);
    for (i, (ts1, ev1)) in timeline.iter().enumerate() {
        if ev1.category != "hook_post_recovery" || ev1.outcome != "recovered" { continue; }
        for (_, ev2) in timeline.iter().skip(i + 1).take_while(|(ts2, _)| *ts2 - *ts1 <= 120) {
            if !ev2.action.eq_ignore_ascii_case(&ev1.action) { continue; }
            if matches!(ev2.category.as_str(), "hook_post_exec" | "hook_pre_guard") && ev2.outcome == "success" { nh_ok += 1; break; }
            if ev2.category == "hook_post_recovery" && ev2.outcome == "failed" { nh_fail += 1; break; }
        }
    }
    let (raw_total, env_total, nh_total) = (raw_rec + raw_fail, env_rec + env_fail, nh_ok + nh_fail);
    let raw_rate = if raw_total > 0 { raw_rec as f64 / raw_total as f64 * 100.0 } else { 0.0 };
    let env_rate = if env_total > 0 { env_rec as f64 / env_total as f64 * 100.0 } else { 0.0 };
    let nh_str = if nh_total == 0 { "observing".to_string() } else { format!("{}/{} ({:.1}%)", nh_ok, nh_total, nh_ok as f64 / nh_total as f64 * 100.0) };
    let (st, score, gap) = if env_total < 5 { (ClaimStatus::InsufficientData, 0.0, format!("去噪后环境故障样本 {}/5 不足（已剔除 TDD {}）", env_total, excluded_tdd)) }
        else if env_rate >= 70.0 { (ClaimStatus::Pass, (80.0 + (env_rate - 70.0) / 30.0 * 20.0).clamp(80.0, 100.0), "环境故障自愈率达标".to_string()) }
        else if env_rate >= 45.0 { (ClaimStatus::Partial, (50.0 + (env_rate - 45.0) / 25.0 * 29.0).clamp(50.0, 79.0), format!("距 70% 差距 {:.1}%", 70.0 - env_rate)) }
        else { (ClaimStatus::Miss, (env_rate / 45.0 * 49.0).clamp(0.0, 49.0), format!("去噪恢复率仅 {:.1}%", env_rate)) };
    mk_claim(PILLAR_QUADRANT_C, "C4_AOPCC_TRUE_RECOVERY", "AOPCC 去噪真自愈率", "剔除正常 TDD 编译/测试失败后衡量真实环境故障恢复与 120s 下一跳成功率", "env_hit_rate >= 70% (>=5 环境样本)",
        (env_total > 0).then_some(round2(env_rate)), format!("env={}/{} ({:.1}%), raw={}/{} ({:.1}%), excl_tdd={}, next_hop_120s={}", env_rec, env_total, env_rate, raw_rec, raw_total, raw_rate, excluded_tdd, nh_str),
        env_total, st, score, gap, "优先针对 missing_capability_clusters 补齐环境处方")
}

fn eval_a1_transitional_token_roi(inputs: &EvalInputs) -> (ClaimVerdict, Option<f64>) {
    let (eff_saved, ht_saved) = (inputs.eff.total_tokens_saved, inputs.hook_telemetry.total_est_tokens_saved as i64);
    let inj_tax: i64 = inputs.injections.iter().map(|r| r.est_tokens as i64).sum();
    let (gross, net) = (eff_saved.saturating_add(ht_saved), eff_saved.saturating_add(ht_saved).saturating_sub(inj_tax));
    let brief_events = inputs.audit_events.iter().filter(|e| e.category == "brief_lease" || e.source_channel == "brief").count();
    let n = inputs.eff.total_events + inputs.hook_telemetry.total_events + inputs.injections.len() + brief_events;
    let tax_ratio = if gross > 0 { inj_tax as f64 / gross as f64 } else if inj_tax > 0 { 1.0 } else { 0.0 };
    let marginal_pct = inputs.ledger.as_ref().and_then(|l| {
        let qb = &l.quadrant_b_vendor_conflict;
        let saved = qb.distill_saved_bytes.saturating_add(qb.read_ledger_est_saved_bytes);
        (qb.total_tool_output_bytes > 0).then_some(round2(saved as f64 / qb.total_tool_output_bytes as f64 * 100.0))
    }).or_else(|| (inputs.hook_telemetry.total_raw_bytes > 0).then_some(round2(inputs.hook_telemetry.total_saved_bytes as f64 / inputs.hook_telemetry.total_raw_bytes as f64 * 100.0)));
    let sunset_flag = marginal_pct.is_some_and(|p| p < 5.0);
    let (st, score, gap) = if n < 5 { (ClaimStatus::InsufficientData, 0.0, "样本不足（需 >= 5 条账本/遥测/注入记录）".to_string()) }
        else if net <= 0 { (ClaimStatus::Miss, if gross > 0 { (gross as f64 / inj_tax.max(1) as f64 * 30.0).clamp(0.0, 30.0) } else { 0.0 }, format!("净节省 {}，注入税 ({}) 已吞噬收益", net, inj_tax)) }
        else if sunset_flag { (ClaimStatus::Partial, 58.0, format!("边际省流仅 {:.2}% < 5%，列为 SUNSET 审视候选", marginal_pct.unwrap_or(0.0))) }
        else if tax_ratio >= 0.25 { (ClaimStatus::Partial, (60.0 + (1.0 - tax_ratio.min(1.0)) * 20.0).clamp(50.0, 79.0), format!("注入税占比 {:.1}% >= 25%", tax_ratio * 100.0)) }
        else { (ClaimStatus::Pass, (85.0 + (0.25 - tax_ratio) / 0.25 * 15.0).clamp(85.0, 100.0), "过渡期 Token 净 ROI 为正且边际有效".to_string()) };
    let marginal_txt = marginal_pct.map(|p| format!("{:.2}%{}", p, if sunset_flag { " [SUNSET]" } else { "" })).unwrap_or_else(|| "n/a".into());
    (mk_claim(PILLAR_QUADRANT_A, "A1_TRANSITIONAL_TOKEN_ROI", "过渡期 Token ROI 与减法罗盘", "节省大于注入税；边际增益 < 5% 时触发 SUNSET 审视", "net_saved > 0, tax < 25%, marginal >= 5%",
        (n > 0).then_some(net as f64), format!("net={} (eff={}+ht={}-tax={}), marginal={}, brief={}", net, eff_saved, ht_saved, inj_tax, marginal_txt, brief_events),
        n, st, score, gap, "收敛低 ROI 压缩/注入链路，把预算转向象限 B/C"), marginal_pct)
}

fn eval_r1_benchmark_and_runtime_floor(inputs: &EvalInputs) -> ClaimVerdict {
    let bench = inputs.benchmark_runs.iter().find(|r| r.suite_name == "full");
    let (mut web_n, mut web_f) = (0usize, 0usize);
    let mut daemon_samples: Vec<(i64, &str, f64)> = Vec::new();
    for ev in &inputs.audit_events {
        match ev.category.as_str() {
            "web_api" => { web_n += 1; if matches!(ev.outcome.as_str(), "failed" | "error") { web_f += 1; } }
            "daemon_cycle" => {
                let dur_ms = ev.before_after_delta.get("core_elapsed_ms")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or_else(|| ev.elapsed_us.max(0) as f64 / 1000.0);
                let ts = DateTime::parse_from_rfc3339(&ev.created_at).map(|dt| dt.timestamp_millis()).unwrap_or(0);
                daemon_samples.push((ts, ev.created_at.as_str(), dur_ms));
            }
            _ => {}
        }
    }
    let daemon_n = daemon_samples.len();
    daemon_samples.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(a.1)));
    let mut recent_durs: Vec<f64> = daemon_samples.into_iter().take(20).map(|(_, _, ms)| ms).collect();
    recent_durs.sort_by(f64::total_cmp);
    let daemon_p50_ms = match recent_durs.len() {
        0 => 0.0,
        n if n % 2 == 1 => recent_durs[n / 2],
        n => (recent_durs[n / 2 - 1] + recent_durs[n / 2]) / 2.0,
    };
    let web_fail_pct = if web_n > 0 { web_f as f64 / web_n as f64 * 100.0 } else { 0.0 };
    let runtime_total = web_n + daemon_n;
    let bench_miss = bench.is_some_and(|r| !r.sla_passed);
    let bench_pass = bench.is_some_and(|r| r.sla_passed && r.overall_token_savings_pct >= 90.0);
    let severe_rt = (web_n > 0 && web_fail_pct > 5.0) || (daemon_n > 0 && daemon_p50_ms > 15_000.0);
    let rt_pass = runtime_total >= 5 && (web_n == 0 || web_fail_pct <= 2.0) && (daemon_n == 0 || daemon_p50_ms <= 10_000.0);
    let (st, score, gap) = if bench.is_none() && runtime_total < 5 { (ClaimStatus::InsufficientData, 0.0, "缺少 full 基准基线且运行时样本 < 5".to_string()) }
        else if bench_miss || severe_rt { (ClaimStatus::Miss, 30.0, format!("底盘门槛违例: bench_miss={}, web_fail={:.1}%, daemon_p50={:.0}ms", bench_miss, web_fail_pct, daemon_p50_ms)) }
        else if (bench_pass || bench.is_none()) && (rt_pass || runtime_total == 0) { (ClaimStatus::Pass, 92.0, "基准 SLA 与运行时底盘健康".to_string()) }
        else { (ClaimStatus::Partial, 68.0, format!("单维待补齐: bench={}, web_fail={:.1}%, daemon_p50={:.0}ms", bench_pass, web_fail_pct, daemon_p50_ms)) };
    let obs_val = bench.map(|r| round2(r.overall_token_savings_pct)).or_else(|| (runtime_total > 0).then_some(round2(web_fail_pct)));
    mk_claim(PILLAR_BASE_FLOOR, "R1_BENCHMARK_AND_RUNTIME_FLOOR", "基准 SLA 与运行时底盘", "full 基准 SLA 通过且 Web/Daemon 稳定；违例扣减总分 -10", "sla_passed=true, web_fail <= 2%, daemon_p50 <= 10s",
        obs_val, format!("bench={}, web={}/{} ({:.1}% fail), daemon={} (recent20_p50 {:.0}ms)", bench.map(|r| format!("{}({:.1}%)", if r.sla_passed { "ok" } else { "FAIL" }, r.overall_token_savings_pct)).unwrap_or_else(|| "none".into()), web_f, web_n, web_fail_pct, daemon_n, daemon_p50_ms),
        runtime_total + usize::from(bench.is_some()), st, score, gap, "优先修复 benchmark SLA 或运行时高失败端点")
}

fn classify_feature_quadrant(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    if ["distill", "token", "outline", "compact", "read_ledger"].iter().any(|k| low.contains(k)) { PILLAR_QUADRANT_A }
    else if ["brief", "memory", "handoff", "checkpoint", "audit", "hook", "skill", "analytics", "ab_", "ledger"].iter().any(|k| low.contains(k)) { PILLAR_QUADRANT_B }
    else if ["coordination", "lock", "mesh", "watch", "daemon", "service", "port", "place", "links", "fact", "asset", "env", "preflight", "close", "gc", "recovery"].iter().any(|k| low.contains(k)) { PILLAR_QUADRANT_C }
    else { PILLAR_BASE_FLOOR }
}

fn normalize_brain_family(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("hook:agy:") || lower == "antigravity" || lower == "agy" || lower.starts_with("gemini") || lower.contains("antigravity") { "antigravity".into() }
    else if lower.contains("claude") { "claude".into() }
    else if lower.contains("codex") || lower.contains("openai") { "codex".into() }
    else if lower.contains("cursor") { "cursor".into() }
    else if lower.contains("hermes") { "hermes".into() }
    else { lower.split([':', '-', '_']).next().unwrap_or("").into() }
}

fn is_non_brain_sentinel(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "" | "superseded" | "expired" | "cancelled" | "canceled")
}

fn parse_rfc3339_ts(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw).ok().map(|dt| dt.timestamp())
}

pub(crate) fn is_tdd_compile_or_test(ev: &AuditEventRecord) -> bool {
    const KEYS: &[&str] = &["error_snippet", "root_cause", "error", "reason", "detail"];
    const PROTECT: &[&str] = &[
        "no such file or directory", "enoent", "permission denied", "connection refused",
        "address already in use", "command not found", "timed out", "context canceled",
        "output was truncated", "target content not found", "尚未初始化",
        "解析配置文件 toml 失败", "usage: ", "unrecognized arguments",
        "unexpected argument", "exited with code 22",
    ];
    const EXCLUDE: &[&str] = &[
        "cargo test", "pytest", "error[e", "test result: failed", "assertionerror", "compile_or_test",
        "[build_test:", "compiling ", "could not compile", "exited with code 101",
        "clippy::", "cargo clippy", "cargo check", "cargo build",
        "file \"<stdin>\"", "file \"<string>\"",
        "[fail] expect=", "evolution_manifest.py", "code_hygiene.py",
        "citizen_sync.py", "verify_cli_doc_flags.py",
        "verify-bench", "verify_presentations.py",
        "[citizenaudit]", "检测到架构文档漂移", "evolution_manifest",
        ": citizen-audit]", ": quality-gate]", ": verify-tooling]", ": lint-",
        "[pass] p0-", "启动隔离测试 webui 服务",
    ];
    let Some(obj) = ev.before_after_delta.as_object() else { return false; };
    let texts: Vec<String> = KEYS.iter()
        .filter_map(|k| obj.get(*k).and_then(Value::as_str))
        .map(str::to_ascii_lowercase)
        .collect();
    if texts.iter().any(|low| PROTECT.iter().any(|p| low.contains(p))) {
        return false;
    }
    if texts.iter().any(|low| {
        EXCLUDE.iter().any(|pat| low.contains(pat))
            || (low.contains("running ") && low.contains(" test"))
            || (low.contains("suites=") && low.contains("failed="))
            || (low.contains("[fail] #") && low.contains("[pass] #"))
    }) {
        return true;
    }
    let Some(skel) = obj.get("command_skeleton").and_then(Value::as_str) else {
        return false;
    };
    let skel_low = skel.to_ascii_lowercase();
    let is_tdd_wrapper = skel_low.contains("distill --kind build_test")
        || skel_low.contains("verify_webui_e2e")
        || skel_low.contains("build_decks_")
        || skel_low.contains("build_flagship_techdeck")
        || skel_low.contains("make quality-gate")
        || skel_low.contains("make check-extensions")
        || skel_low.contains("make verify-tooling")
        || (skel_low.contains("wave") && skel_low.contains("_run_verify"))
        || skel_low.contains("citizen_sync")
        || skel_low.contains("evolution_manifest");
    if is_tdd_wrapper {
        return true;
    }
    let is_search_cmd = skel_low.contains("distill --kind search_list")
        || skel_low.starts_with("rg ")
        || skel_low.starts_with("grep ")
        || skel_low.contains(" | rg ")
        || skel_low.contains(" | grep ");
    is_search_cmd
        && texts.iter().any(|low| {
            low.contains("no output from the command")
                || low.contains("exit_code=1")
                || low.contains("exited with code 1")
                || low.trim() == "exit 1"
        })
}

fn contains_high_conf_secret(text: &str) -> bool {
    contains_pem_private_key(text)
        || has_prefixed_token(text, "sk-", 20, |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || has_prefixed_token(text, "ghp_", 20, |b| b.is_ascii_alphanumeric())
        || has_prefixed_token(text, "AKIA", 16, |b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn has_prefixed_token(text: &str, prefix: &str, min_tail: usize, valid: impl Fn(u8) -> bool) -> bool {
    let (bytes, p_bytes, mut idx) = (text.as_bytes(), prefix.as_bytes(), 0usize);
    while let Some(pos) = text[idx..].find(prefix) {
        let abs = idx + pos;
        let prev_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let (tail_start, mut tail_len) = (abs + p_bytes.len(), 0usize);
        while tail_start + tail_len < bytes.len() && valid(bytes[tail_start + tail_len]) { tail_len += 1; }
        if prev_ok && tail_len >= min_tail && (prefix != "AKIA" || tail_len == 16) { return true; }
        idx = abs + p_bytes.len();
    }
    false
}

fn contains_pem_private_key(text: &str) -> bool {
    let mut idx = 0usize;
    while let Some(pos) = text[idx..].find("-----BEGIN ") {
        let abs = idx + pos + "-----BEGIN ".len();
        if let Some(end) = text[abs..].find("PRIVATE KEY-----") {
            let mid = &text[abs..abs + end];
            if mid.len() <= 32 && mid.bytes().all(|b| b.is_ascii_uppercase() || b == b' ') { return true; }
        }
        idx = abs;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::HookTelemetrySummary;
    use crate::storage::models::EffectivenessSummary;

    fn mk_audit_event(id: &str) -> crate::storage::models::AuditEventRecord {
        crate::storage::models::AuditEventRecord {
            event_id: id.into(),
            trace_id: format!("tr-{id}"),
            session_id: "s-test".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "cli_user".into(),
            actor_id: "agent-body".into(),
            source_channel: "cli".into(),
            category: "system_init".into(),
            action: "init".into(),
            target_type: "system".into(),
            target_id: "sandbox".into(),
            concurrency_mode: None,
            outcome: "success".into(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 100,
            evidence_sha256: "0".repeat(64),
            created_at: Utc::now().to_rfc3339(),
        }
    }

    #[test]
    fn eval_c2_gap_reports_anti_entropy_when_combined_above_85() {
        let inputs = EvalInputs {
            window: "7d".into(),
            audit_events: vec![
                mk_audit_event("ev-c2-1"),
                mk_audit_event("ev-c2-2"),
                mk_audit_event("ev-c2-3"),
            ],
            eff: EffectivenessSummary::default(),
            hook_telemetry: HookTelemetrySummary::default(),
            hook_telemetry_events: Vec::new(),
            task_claim_events: Vec::new(),
            coordination_events: Vec::new(),
            audit_kernel_events: Vec::new(),
            coordination_locks: Vec::new(),
            injections: Vec::new(),
            checkpoints: Vec::new(),
            memories: Vec::new(),
            benchmark_runs: Vec::new(),
            homeostasis_score: 94.8,
            anti_entropy_score: Some(79.0),
            ledger: None,
        };
        let v = eval_c2_physical_host_causality(&inputs);
        assert_eq!(v.status, ClaimStatus::Partial);
        assert!(v.gap_summary.contains("抗熵增评分 79.0 < 85"), "unexpected gap: {}", v.gap_summary);
        assert!(v.gap_summary.contains("86.9"), "unexpected gap: {}", v.gap_summary);
        assert!(!v.gap_summary.contains("86.9 < 85"), "contradictory gap: {}", v.gap_summary);
    }

    #[test]
    fn eval_empty_sandbox_reports_insufficient_data_and_zero_score() {
        let mut inputs = EvalInputs {
            window: "7d".into(),
            audit_events: Vec::new(),
            eff: EffectivenessSummary::default(),
            hook_telemetry: HookTelemetrySummary::default(),
            hook_telemetry_events: Vec::new(),
            task_claim_events: Vec::new(),
            coordination_events: Vec::new(),
            audit_kernel_events: Vec::new(),
            coordination_locks: Vec::new(),
            injections: Vec::new(),
            checkpoints: Vec::new(),
            memories: Vec::new(),
            benchmark_runs: Vec::new(),
            homeostasis_score: 91.25,
            anti_entropy_score: Some(91.25),
            ledger: None,
        };
        let empty = evaluate_endgame_v2(&inputs);
        assert_eq!(empty.overall_readiness_score, 0.0);
        assert_eq!(empty.overall_verdict, "insufficient_data");

        inputs.audit_events.push(mk_audit_event("ev-init-1"));
        let single_init = evaluate_endgame_v2(&inputs);
        assert_eq!(single_init.overall_readiness_score, 0.0);
        assert_eq!(single_init.overall_verdict, "insufficient_data");
    }

    #[test]
    fn cold_start_sparse_coverage_forces_insufficient_data_verdict() {
        let mk_claim = |idx: usize, status: ClaimStatus| ClaimVerdict {
            id: format!("C{idx}"),
            pillar: PILLAR_QUADRANT_B.to_string(),
            name: format!("claim {idx}"),
            advertised_claim: String::new(),
            target_threshold: String::new(),
            observed_value: Some(90.0),
            observed_summary: String::new(),
            sample_size: if status == ClaimStatus::InsufficientData { 0 } else { 5 },
            status,
            score_pct: if status == ClaimStatus::InsufficientData { 0.0 } else { 95.0 },
            gap_summary: String::new(),
            recommended_action: String::new(),
        };
        let mut claims: Vec<ClaimVerdict> = (0..7)
            .map(|i| mk_claim(i, ClaimStatus::InsufficientData))
            .collect();
        claims.extend((7..10).map(|i| mk_claim(i, ClaimStatus::Pass)));

        assert_eq!(resolve_overall_verdict(0, 92.0, &claims), "insufficient_data");
        // Guardrail trip still takes precedence as "degraded".
        assert_eq!(resolve_overall_verdict(1, 92.0, &claims), "degraded");

        // At exactly 50% (5/10), coverage is no longer strictly < 50% insufficient.
        let mut half_claims: Vec<ClaimVerdict> = (0..5)
            .map(|i| mk_claim(i, ClaimStatus::InsufficientData))
            .collect();
        half_claims.extend((5..10).map(|i| mk_claim(i, ClaimStatus::Pass)));
        assert_eq!(resolve_overall_verdict(0, 85.0, &half_claims), "healthy");
    }

    #[test]
    fn wave12_tdd_filter_checks_command_skeleton_and_keeps_protect() {
        let mut ev = mk_audit_event("ev-tdd-1");
        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "agent-body distill --kind build_test --shell 'cargo test'",
            "error_snippet": "Command exited with code 2."
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "agent-body distill --kind search_list --shell 'rg foo src/'",
            "error_snippet": "No output from the command."
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "agent-body distill --kind build_test --shell 'cargo test'",
            "error_snippet": "Permission denied (os error 13)"
        });
        assert!(!is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "make quality-gate",
            "error_snippet": "Command exited with code 2."
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 tmp/mcp_audit.py",
            "error_snippet": "Command exited with code 1. assertion failed"
        });
        assert!(!is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 - <<'PY'",
            "error_snippet": "en_sync.py --audit\n[CitizenAudit] CC-1 FAIL\nmake: *** [Makefile:329: citizen-audit] Error 1"
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 - <<'PY'",
            "error_snippet": "Command exited with code 1.\n❌ 检测到架构文档漂移:\n  - presentation/presentation.html 缺少当前版本号"
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 - <<'PY'",
            "error_snippet": "[PASS] #01 role export ok\n[FAIL] #12 links audit\nSUMMARY: 11/12 PASSED"
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 - <<'PY'",
            "error_snippet": "[CitizenAudit] Permission denied (os error 13)"
        });
        assert!(!is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 - <<'PY'",
            "error_snippet": "[PASS] #01 ok\n[FAIL] #02 No such file or directory"
        });
        assert!(!is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "rg -n foo src/",
            "error_snippet": "Command exited with code 1. No output from the command."
        });
        assert!(is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "rg -n foo missing/",
            "error_snippet": "rg: missing/: No such file or directory"
        });
        assert!(!is_tdd_compile_or_test(&ev));

        ev.before_after_delta = serde_json::json!({
            "command_skeleton": "python3 scripts/verify_custom.py",
            "error_snippet": "启动隔离测试 WebUI 服务失败"
        });
        assert!(is_tdd_compile_or_test(&ev));
    }
}
