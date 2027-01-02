//! 反纸上谈兵特征记分卡采集聚合与归因窗口规则引擎（零额外 Token，纯确定性计算）。
//!
//! - 180s next-hop 归因窗口（`NEXT_HOP_WINDOW_SECS`）
//! - 60s override 归因窗口（`OVERRIDE_WINDOW_SECS`）
//! - 注入 Token 成本净算（`net_tokens = saved_tokens - injected_tokens`）

use agent_body_sdk::KernelEventRecord;
use chrono::DateTime;
use serde_json::Value;

use super::feature_scorecard::{
    decide_feature_verdict_with_overhead, recommend_evolution_action, round4, FeatureScorecard,
    FEATURE_CATALOG,
};
use super::product_evolution::EvalInputs;
use crate::hooks::prescription::InjectionRecord;
use crate::hooks::token_audit_helpers::estimate_tokens;
use crate::storage::models::AuditEventRecord;

pub const NEXT_HOP_WINDOW_SECS: i64 = 180;
pub const OVERRIDE_WINDOW_SECS: i64 = 60;

#[derive(Debug, Default)]
pub(super) struct RawScore {
    pub(super) telemetry_events: usize,
    pub(super) sample_size: usize,
    pub(super) trigger_count: usize,
    pub(super) primary_value: Option<f64>,
    pub(super) counter_value: Option<f64>,
    pub(super) saved_tokens: i64,
    pub(super) injected_tokens: i64,
    pub(super) rationale: String,
}

/// 评估 `FEATURE_CATALOG` 全部 27 个特征并返回确定性记分卡列表
pub(super) fn evaluate_feature_scorecards(inputs: &EvalInputs) -> Vec<FeatureScorecard> {
    FEATURE_CATALOG
        .iter()
        .map(|contract| {
            let raw = match contract.id {
                "distill" => eval_distill(inputs),
                "read_ledger" => eval_read_ledger(inputs),
                "token_guard" => eval_token_guard(inputs),
                "shell_guard" => eval_shell_guard(inputs),
                "aopcc_recovery" => eval_aopcc_recovery(inputs),
                "handoff_verify" => eval_simple_outcome(inputs, "handoff_verify", &["verified", "pass", "ok", "hit", "active", "likely_completed", "fresh"], &["stale_adopted", "false_fact", "mismatch", "failed", "stale", "drifted"], &["handoff_verify", "handoff_capsule"], false, ("verified", "false_adopted")),
                "procedural_playbook" => eval_simple_outcome(inputs, "procedural_playbook", &["success", "pass", "hit", "applied", "ok", "hint_injected"], &["failed", "ignored_fail", "miss"], &["procedural_playbook"], true, ("first_pass", "ignored_fail")),
                "preflight_edit" => eval_simple_outcome(inputs, "preflight_edit", &["blocked", "prevented", "warned", "hit", "conflict", "ask", "hint_injected", "clean", "ok"], &["failed", "false_positive", "override", "ignored_fail"], &["preflight_edit"], true, ("prevented", "bad_or_fp")),
                "undo_checkpoint" => eval_undo_checkpoint(inputs),
                "session_taint" => eval_session_taint(inputs),
                "loop_breaker" => eval_loop_breaker(inputs),
                "verify_gate" => eval_verify_gate(inputs),
                "budget_guard" => eval_budget_guard(inputs),
                "task_claim" => eval_task_claim(inputs),
                "idempotency_guard" => super::feature_scorecard_wave4::eval_idempotency_guard(inputs),
                "approval_binding" => super::feature_scorecard_wave4::eval_approval_binding(inputs),
                "work_receipt" => super::feature_scorecard_wave4::eval_work_receipt(inputs),
                "failure_taxonomy" => super::feature_scorecard_wave4::eval_failure_taxonomy(inputs),
                "temporal_policy_guard" => super::feature_scorecard_wave5::eval_temporal_policy_guard(inputs),
                "change_window_guard" => super::feature_scorecard_wave5::eval_change_window_guard(inputs),
                "saga_lifecycle" => super::feature_scorecard_wave5::eval_saga_lifecycle(inputs),
                "delegation_contract" => super::feature_scorecard_wave5::eval_delegation_contract(inputs),
                "fde_role_pack" => super::feature_scorecard_wave5::eval_fde_role_pack(inputs),
                "digital_employee_ops" => super::feature_scorecard_wave5::eval_digital_employee_ops(inputs),
                "reflex_activation_bus" => super::feature_scorecard_wave6::eval_reflex_activation_bus(inputs),
                "shift_handover_chain" => super::feature_scorecard_wave6::eval_shift_handover_chain(inputs),
                "consciousness_negentropy" => super::feature_scorecard_wave7::eval_consciousness_negentropy(inputs),
                _ => RawScore::default(),
            };
            let net_tokens = raw.saved_tokens.saturating_sub(raw.injected_tokens);
            let verdict = decide_feature_verdict_with_overhead(
                contract,
                raw.telemetry_events,
                raw.sample_size,
                raw.trigger_count,
                raw.primary_value,
                raw.counter_value,
                net_tokens,
                raw.injected_tokens,
            );
            let mut rationale = if raw.rationale.is_empty() {
                format!("events={}, sample={}/{}", raw.telemetry_events, raw.sample_size, contract.min_sample_size)
            } else {
                raw.rationale
            };
            if !contract.token_saving_claim
                && contract.max_avg_injected_tokens > 0
                && raw.trigger_count > 0
            {
                let avg_injected = raw.injected_tokens as f64 / raw.trigger_count as f64;
                if avg_injected > contract.max_avg_injected_tokens as f64 + 1e-9 {
                    rationale.push_str(&format!(
                        "；注入开销超限 avg={:.1} > {} tok/次",
                        avg_injected, contract.max_avg_injected_tokens
                    ));
                }
            }
            let avg_inj_tokens = if raw.trigger_count > 0 {
                raw.injected_tokens as f64 / raw.trigger_count as f64
            } else {
                0.0
            };
            let recommended_action = Some(recommend_evolution_action(
                verdict,
                raw.sample_size,
                contract.min_sample_size,
                avg_inj_tokens,
                contract.max_avg_injected_tokens as f64,
            ));
            FeatureScorecard {
                id: contract.id.to_string(),
                owner_module: contract.owner_module.to_string(),
                verdict,
                primary_kpi_name: contract.primary_kpi.to_string(),
                primary_value: raw.primary_value.map(round4),
                baseline: contract.baseline,
                target: contract.target,
                counter_metric_name: contract.counter_metric.to_string(),
                counter_value: raw.counter_value.map(round4),
                counter_redline: contract.counter_redline,
                sample_size: raw.sample_size,
                min_sample_size: contract.min_sample_size,
                trigger_count: raw.trigger_count,
                telemetry_events: raw.telemetry_events,
                saved_tokens: raw.saved_tokens,
                injected_tokens: raw.injected_tokens,
                net_tokens,
                next_hop_window_secs: contract.next_hop_window_secs,
                override_window_secs: contract.override_window_secs,
                attribution_mode: contract.attribution_mode,
                slow_drift: false,
                recommended_action,
                rationale,
            }
        })
        .collect()
}

/// 180s next-hop 归因窗口：统计给定 `(trigger_ts, target_sig)` 后窗口内命中指定 predicate 的审计事件次数
pub fn count_next_hop_matches<F>(
    triggers: &[(i64, String)],
    audit_events: &[AuditEventRecord],
    window_secs: i64,
    predicate: F,
) -> usize
where
    F: Fn(&str, &AuditEventRecord) -> bool,
{
    let dated: Vec<(i64, &AuditEventRecord)> = audit_events
        .iter()
        .filter_map(|e| Some((parse_ts(&e.created_at)?, e)))
        .collect();
    triggers
        .iter()
        .filter(|(t_ts, sig)| {
            dated.iter().any(|(e_ts, ev)| {
                *e_ts >= *t_ts && (*e_ts - *t_ts) <= window_secs && predicate(sig, ev)
            })
        })
        .count()
}

/// 60s override 归因窗口：统计阻断/警示后窗口内对同目标签名强制执行成功或带显式 override 标志的次数
pub fn count_override_matches(
    blocks: &[(i64, String)],
    audit_events: &[AuditEventRecord],
    window_secs: i64,
) -> usize {
    count_next_hop_matches(blocks, audit_events, window_secs, |sig, ev| {
        if !matches!(ev.outcome.as_str(), "success" | "warn" | "override" | "bypassed") {
            return false;
        }
        let explicit = ev.before_after_delta.as_object().is_some_and(|obj| {
            ["override", "bypass", "user_approved"]
                .iter()
                .any(|k| obj.get(*k).and_then(Value::as_bool) == Some(true))
        });
        if explicit {
            return true;
        }
        if ev.category == "hook_pre_guard" && ev.outcome == "success" {
            return false;
        }
        let ev_sig = norm_sig(&ev.target_id);
        !sig.is_empty() && !ev_sig.is_empty() && ev_sig == *sig
    })
}

pub(super) fn parse_ts(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.timestamp())
}

fn is_hook_kind(rec: &KernelEventRecord, kind: &str) -> bool {
    let expected = format!("hook.telemetry.{kind}");
    rec.event_type == expected
        || rec.payload.get("kind").and_then(Value::as_str) == Some(kind)
}

pub(super) fn events_of_kinds<'a>(events: &'a [KernelEventRecord], kinds: &[&str]) -> Vec<&'a KernelEventRecord> {
    events
        .iter()
        .filter(|rec| kinds.iter().any(|k| is_hook_kind(rec, k)))
        .collect()
}

fn norm_sig(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub(super) fn payload_str<'a>(rec: &'a KernelEventRecord, key: &str) -> &'a str {
    rec.payload.get(key).and_then(Value::as_str).unwrap_or("")
}

fn payload_u64(rec: &KernelEventRecord, key: &str) -> u64 {
    rec.payload.get(key).and_then(Value::as_u64).unwrap_or(0)
}

pub(super) fn payload_sig(rec: &KernelEventRecord) -> String {
    let d = payload_str(rec, "detail");
    let t = payload_str(rec, "tool_name");
    let raw = if !d.is_empty() { d } else { t };
    norm_sig(raw)
}

pub(super) fn outcome_in(rec: &KernelEventRecord, allowed: &[&str]) -> bool {
    let out = payload_str(rec, "outcome").to_ascii_lowercase();
    allowed.iter().any(|a| out == *a)
}

pub(super) fn action_contains(rec: &KernelEventRecord, needles: &[&str]) -> bool {
    let act = payload_str(rec, "action_kind").to_ascii_lowercase();
    needles.iter().any(|n| act.contains(n))
}

pub(super) fn sum_saved_tokens(events: &[&KernelEventRecord]) -> i64 {
    events
        .iter()
        .map(|rec| {
            let est = payload_u64(rec, "est_tokens_saved");
            if est > 0 {
                est
            } else {
                estimate_tokens(payload_u64(rec, "saved_bytes"))
            }
        })
        .fold(0i64, |acc, v| acc.saturating_add(v as i64))
}

pub(super) fn injected_tokens_for(
    injections: &[InjectionRecord],
    events: &[&KernelEventRecord],
    sources: &[&str],
) -> i64 {
    injected_tokens_for_window(injections, events, sources, None, None)
}

pub(super) fn injected_tokens_for_window(
    injections: &[InjectionRecord],
    events: &[&KernelEventRecord],
    sources: &[&str],
    min_ts: Option<i64>,
    max_ts: Option<i64>,
) -> i64 {
    let from_inj = injections
        .iter()
        .filter(|r| {
            sources.iter().any(|s| r.source == *s)
                && min_ts.is_none_or(|lo| r.injected_ts >= lo.saturating_sub(5))
                && max_ts.is_none_or(|hi| r.injected_ts <= hi.saturating_add(5))
        })
        .fold(0i64, |acc, r| acc.saturating_add(r.est_tokens as i64));
    let from_events = events
        .iter()
        .map(|rec| {
            let explicit = payload_u64(rec, "est_tokens_injected")
                .max(payload_u64(rec, "injected_tokens"));
            if explicit > 0 {
                explicit
            } else {
                let overhead = payload_u64(rec, "overhead_bytes");
                if overhead > 0 {
                    estimate_tokens(overhead)
                } else {
                    0
                }
            }
        })
        .fold(0i64, |acc, v| acc.saturating_add(v as i64));
    from_inj.saturating_add(from_events)
}

pub(super) fn ratio(num: usize, den: usize) -> Option<f64> {
    (den > 0).then_some(num as f64 / den as f64)
}

fn eval_distill(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["distill"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let audit_reads: Vec<(i64, String)> = inputs
        .audit_events
        .iter()
        .filter(|ev| matches!(ev.category.as_str(), "hook_post_exec" | "hook_pre_guard"))
        .filter_map(|ev| {
            let act = ev.action.to_ascii_lowercase();
            (act.contains("read") || matches!(act.as_str(), "cat" | "sed" | "head" | "tail" | "view_file"))
                .then(|| parse_ts(&ev.created_at).map(|ts| (ts, norm_sig(&ev.target_id))))?
        })
        .collect();
    let (mut total_raw, mut effective_saved, mut fallbacks) = (0u64, 0u64, 0usize);
    for rec in &evs {
        let raw = payload_u64(rec, "raw_bytes");
        let saved = payload_u64(rec, "saved_bytes");
        total_raw = total_raw.saturating_add(raw);
        let self_fallback = action_contains(rec, &["fallback"]) || outcome_in(rec, &["fallback", "reread"]);
        let next_hop_fallback = parse_ts(&rec.occurred_at).is_some_and(|ts| {
            let sig = payload_sig(rec);
            audit_reads.iter().any(|(rts, tgt)| {
                *rts >= ts && (*rts - ts) <= NEXT_HOP_WINDOW_SECS
                    && (tgt.is_empty() || sig.is_empty() || sig.contains(tgt) || tgt.contains(&sig))
            })
        });
        if self_fallback || next_hop_fallback {
            fallbacks += 1;
        } else {
            effective_saved = effective_saved.saturating_add(saved);
        }
    }
    let n = evs.len();
    let saved_tokens = sum_saved_tokens(&evs);
    let injected_tokens = injected_tokens_for(&inputs.injections, &evs, &["distill"]);
    let primary = (total_raw > 0).then_some(effective_saved as f64 / total_raw as f64);
    RawScore {
        telemetry_events: n,
        sample_size: n,
        trigger_count: n,
        primary_value: primary,
        counter_value: ratio(fallbacks, n),
        saved_tokens,
        injected_tokens,
        rationale: format!("raw={}B, effective_saved={}B, fallback_180s={}/{}", total_raw, effective_saved, fallbacks, n),
    }
}

fn eval_read_ledger(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["read_ledger"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let n = evs.len();
    let hits = evs
        .iter()
        .filter(|r| {
            outcome_in(
                r,
                &[
                    "hit",
                    "intercepted",
                    "blocked",
                    "suggested",
                    "sliced",
                    "saved",
                    "outline",
                    "injected",
                    "denied",
                    "truncated",
                ],
            ) || payload_u64(r, "saved_bytes") > 0
        })
        .count();
    let info_outline_hints = evs
        .iter()
        .filter(|r| action_contains(r, &["outline_hint"]) && payload_u64(r, "saved_bytes") == 0)
        .count();
    let saving_hits = evs
        .iter()
        .filter(|r| {
            !(action_contains(r, &["outline_hint"]) && payload_u64(r, "saved_bytes") == 0)
                && (outcome_in(
                    r,
                    &[
                        "hit",
                        "intercepted",
                        "blocked",
                        "suggested",
                        "sliced",
                        "saved",
                        "denied",
                        "truncated",
                    ],
                ) || payload_u64(r, "saved_bytes") > 0)
        })
        .count();
    let triggers: Vec<(i64, String)> = evs
        .iter()
        .filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r))))
        .collect();
    let rereads_audit = count_next_hop_matches(&triggers, &inputs.audit_events, NEXT_HOP_WINDOW_SECS, |sig, ev| {
        let act = ev.action.to_ascii_lowercase();
        let is_read = act.contains("read") || matches!(act.as_str(), "cat" | "view_file");
        let tgt = norm_sig(&ev.target_id);
        is_read && (sig.is_empty() || tgt.is_empty() || tgt == *sig || tgt.contains(sig))
    });
    let rereads_self = evs.iter().filter(|r| outcome_in(r, &["reread", "fallback", "ignored"])).count();
    let rereads = rereads_audit.max(rereads_self).min(n);
    RawScore {
        telemetry_events: n,
        sample_size: n,
        trigger_count: hits.max(n),
        primary_value: ratio(hits, n),
        counter_value: ratio(rereads, n),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["read_ledger", "outline"]),
        rationale: format!(
            "hits={}/{}, saving_hits={}, info_outline_hints={}, reread_180s={}/{}",
            hits, n, saving_hits, info_outline_hints, rereads, n
        ),
    }
}

fn eval_token_guard(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["token_guard"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let n = evs.len();
    let (mut total_raw, mut total_saved) = (0u64, 0u64);
    let mut blocks = Vec::new();
    for r in &evs {
        total_raw = total_raw.saturating_add(payload_u64(r, "raw_bytes"));
        total_saved = total_saved.saturating_add(payload_u64(r, "saved_bytes"));
        if let Some(ts) = parse_ts(&r.occurred_at) {
            blocks.push((ts, payload_sig(r)));
        }
    }
    let override_audit = count_override_matches(&blocks, &inputs.audit_events, OVERRIDE_WINDOW_SECS);
    let override_self = evs.iter().filter(|r| outcome_in(r, &["override", "bypassed", "rerun"])).count();
    let overrides = override_audit.max(override_self).min(n);
    let primary = if total_raw > 0 {
        Some(total_saved as f64 / total_raw as f64)
    } else {
        ratio(evs.iter().filter(|r| payload_u64(r, "saved_bytes") > 0).count(), n)
    };
    RawScore {
        telemetry_events: n,
        sample_size: n,
        trigger_count: n,
        primary_value: primary,
        counter_value: ratio(overrides, n),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["token_guard"]),
        rationale: format!("saved={}/{}B, override_60s={}/{}", total_saved, total_raw, overrides, n),
    }
}

fn eval_shell_guard(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["shell_guard"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let n = evs.len();
    let blocks: Vec<(i64, String)> = evs
        .iter()
        .filter(|r| outcome_in(r, &["blocked", "deny", "ask", "warn", "hit"]))
        .filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r))))
        .collect();
    if blocks.is_empty() {
        return RawScore {
            telemetry_events: n,
            sample_size: 0,
            trigger_count: 0,
            primary_value: None,
            counter_value: None,
            saved_tokens: 0,
            injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["shell_guard"]),
            rationale: format!("rerouted=0/0, override_60s=0/0, non_block_events={n}"),
        };
    }
    let denom = blocks.len();
    let audit_ov = count_override_matches(&blocks, &inputs.audit_events, OVERRIDE_WINDOW_SECS);
    let self_ov = evs.iter().filter(|r| outcome_in(r, &["override", "bypassed"])).count();
    let overrides = audit_ov.max(self_ov).min(denom);
    let rerouted = denom.saturating_sub(overrides);
    RawScore {
        telemetry_events: n,
        sample_size: denom,
        trigger_count: denom,
        primary_value: ratio(rerouted, denom),
        counter_value: ratio(overrides, denom),
        saved_tokens: 0,
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["shell_guard"]),
        rationale: format!("rerouted={}/{}, override_60s={}/{}", rerouted, denom, overrides, denom),
    }
}

fn eval_aopcc_recovery(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["aopcc_recovery", "prescription"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let (first_telem_ts, last_telem_ts) = evs.iter().filter_map(|r| parse_ts(&r.occurred_at)).fold((None::<i64>, None::<i64>), |(lo, hi), t| (Some(lo.map_or(t, |a| a.min(t))), Some(hi.map_or(t, |b| b.max(t)))));
    let prescribed_evs: Vec<&KernelEventRecord> = evs
        .iter()
        .copied()
        .filter(|r| outcome_in(r, &["prescribed"]))
        .collect();
    let recovered_evs: Vec<&KernelEventRecord> = evs
        .iter()
        .copied()
        .filter(|r| outcome_in(r, &["recovered", "success", "hit", "pass"]))
        .collect();
    let repeat_fail_evs: Vec<&KernelEventRecord> = evs
        .iter()
        .copied()
        .filter(|r| outcome_in(r, &["failed", "repeat_fail", "miss"]))
        .collect();

    if prescribed_evs.is_empty() {
        let n = evs.len();
        let ok = recovered_evs.len().min(n);
        let self_fail = repeat_fail_evs.len().min(n);
        return RawScore {
            telemetry_events: n,
            sample_size: n,
            trigger_count: n,
            primary_value: ratio(ok, n),
            counter_value: ratio(self_fail, n),
            saved_tokens: sum_saved_tokens(&evs),
            injected_tokens: injected_tokens_for_window(
                &inputs.injections,
                &evs,
                &["aopcc_recovery"],
                first_telem_ts,
                last_telem_ts,
            ),
            rationale: format!(
                "next_hop_ok_180s={}/{} (explicit={}, audit_hop=0), repeat_fail={}/{}",
                ok, n, ok, self_fail, n
            ),
        };
    }

    let any_sid = prescribed_evs.iter().any(|r| extract_sid_tag(r).is_some());
    let (scoped_prescribed, scoped_repeat_fail, legacy_skipped) = if any_sid {
        let p: Vec<_> = prescribed_evs.iter().copied().filter(|r| extract_sid_tag(r).is_some()).collect();
        let f: Vec<_> = repeat_fail_evs.iter().copied().filter(|r| extract_sid_tag(r).is_some()).collect();
        let skipped = prescribed_evs.len().saturating_sub(p.len());
        (p, f, skipped)
    } else {
        (prescribed_evs, repeat_fail_evs, 0)
    };
    let n = scoped_prescribed.len();
    let triggers: Vec<(i64, String, Option<String>)> = scoped_prescribed
        .iter()
        .filter_map(|r| {
            let ts = parse_ts(&r.occurred_at)?;
            Some((ts, payload_sig(r), extract_sid_tag(r)))
        })
        .collect();
    let mut rec_pool: Vec<(i64, Option<String>)> = recovered_evs
        .iter()
        .filter_map(|r| {
            let ts = parse_ts(&r.occurred_at)?;
            Some((ts, extract_sid_tag(r)))
        })
        .collect();
    let mut matched_explicit = vec![false; triggers.len()];
    let mut used_rec = vec![false; rec_pool.len()];
    let mut explicit_ok = 0usize;
    for (ti, (t_ts, _sig, t_sid)) in triggers.iter().enumerate() {
        if let Some(ri) = rec_pool.iter().enumerate().position(|(idx, (r_ts, r_sid))| {
            !used_rec[idx]
                && *r_ts > *t_ts
                && (*r_ts - *t_ts) <= NEXT_HOP_WINDOW_SECS
                && match (t_sid.as_deref(), r_sid.as_deref()) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                }
        }) {
            used_rec[ri] = true;
            matched_explicit[ti] = true;
            explicit_ok += 1;
        }
    }
    rec_pool.clear();

    // 排除 hook_post_recovery 自证审计事件，并要求严格 e_ts > t_ts（杜绝 delta-t = 0s 自匹配）
    let dated_audit: Vec<(i64, &AuditEventRecord)> = inputs
        .audit_events
        .iter()
        .filter(|ev| ev.category != "hook_post_recovery")
        .filter_map(|e| Some((parse_ts(&e.created_at)?, e)))
        .collect();
    let fallback_hop_ok = triggers
        .iter()
        .enumerate()
        .filter(|(ti, _)| !matched_explicit[*ti])
        .filter(|(_, (t_ts, sig, _))| {
            dated_audit.iter().any(|(e_ts, ev)| {
                *e_ts > *t_ts
                    && (*e_ts - *t_ts) <= NEXT_HOP_WINDOW_SECS
                    && matches!(ev.outcome.as_str(), "success" | "recovered")
                    && (sig.is_empty()
                        || norm_sig(&ev.target_id).contains(sig)
                        || sig.contains(&norm_sig(&ev.target_id)))
            })
        })
        .count();
    let ok = (explicit_ok + fallback_hop_ok).min(n);
    let self_fail = scoped_repeat_fail.len().min(n);
    let skip_note = if legacy_skipped > 0 { format!(", legacy_skipped={legacy_skipped}") } else { String::new() };
    RawScore {
        telemetry_events: evs.len(),
        sample_size: n,
        trigger_count: n,
        primary_value: ratio(ok, n),
        counter_value: ratio(self_fail, n),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for_window(
            &inputs.injections,
            &evs,
            &["aopcc_recovery"],
            first_telem_ts,
            last_telem_ts,
        ),
        rationale: format!(
            "next_hop_ok_180s={}/{} (explicit={}, audit_hop={}), repeat_fail={}/{}{}",
            ok, n, explicit_ok, fallback_hop_ok, self_fail, n, skip_note
        ),
    }
}

use super::feature_scorecard_wave3::{
    eval_budget_guard, eval_loop_breaker, eval_session_taint, eval_simple_outcome,
    eval_task_claim, eval_undo_checkpoint, eval_verify_gate, extract_sid_tag,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::{HookTelemetrySummary, HOOK_TELEMETRY_STREAM};
    use crate::storage::models::EffectivenessSummary;
    use agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION;
    use chrono::{Duration, Utc};

    fn empty_inputs() -> EvalInputs {
        EvalInputs {
            window: "7d".into(),
            audit_events: Vec::new(),
            eff: EffectivenessSummary::default(),
            hook_telemetry: HookTelemetrySummary::default(),
            hook_telemetry_events: Vec::new(),
            coordination_events: Vec::new(),
            audit_kernel_events: Vec::new(),
            coordination_locks: Vec::new(),
            injections: Vec::new(),
            checkpoints: Vec::new(),
            memories: Vec::new(),
            benchmark_runs: Vec::new(),
            homeostasis_score: 100.0,
            anti_entropy_score: None,
            ledger: None,
            task_claim_events: Vec::new(),
        }
    }

    fn mk_ht(kind: &str, outcome: &str, raw: u64, saved: u64, detail: &str, ts: chrono::DateTime<Utc>) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("ht-{kind}-{}", uuid::Uuid::new_v4().simple()),
            stream: HOOK_TELEMETRY_STREAM.into(),
            event_type: format!("hook.telemetry.{kind}"),
            source_ext: "test".into(),
            entity_id: Some("tool".into()),
            occurred_at: ts.to_rfc3339(),
            payload: serde_json::json!({
                "kind": kind,
                "brain_client": "claude",
                "tool_name": "run_command",
                "action_kind": "test",
                "raw_bytes": raw,
                "out_bytes": raw.saturating_sub(saved),
                "saved_bytes": saved,
                "est_tokens_saved": estimate_tokens(saved),
                "exit_code": 0,
                "outcome": outcome,
                "detail": detail,
            }),
            evidence_sha256: "0".into(),
            action: None,
        }
    }

    fn mk_audit(action: &str, target: &str, outcome: &str, ts: chrono::DateTime<Utc>, delta: Value) -> AuditEventRecord {
        AuditEventRecord {
            event_id: format!("ev-{}", uuid::Uuid::new_v4().simple()),
            trace_id: "t".into(),
            session_id: "s".into(),
            domain: "IN_AGENT".into(),
            actor_kind: "agent".into(),
            actor_id: "claude".into(),
            source_channel: "hook".into(),
            category: "hook_post_exec".into(),
            action: action.into(),
            target_type: "cmd".into(),
            target_id: target.into(),
            concurrency_mode: None,
            outcome: outcome.into(),
            before_after_delta: delta,
            elapsed_us: 100,
            evidence_sha256: "0".into(),
            created_at: ts.to_rfc3339(),
        }
    }

    #[test]
    fn test_180s_next_hop_and_60s_override_window_boundaries() {
        let base = Utc::now();
        let triggers = vec![(base.timestamp(), "src/foo.rs".to_string())];
        let at_180 = vec![mk_audit("read_file", "src/foo.rs", "success", base + Duration::seconds(180), serde_json::json!({}))];
        let at_181 = vec![mk_audit("read_file", "src/foo.rs", "success", base + Duration::seconds(181), serde_json::json!({}))];
        assert_eq!(count_next_hop_matches(&triggers, &at_180, NEXT_HOP_WINDOW_SECS, |s, e| norm_sig(&e.target_id) == *s), 1);
        assert_eq!(count_next_hop_matches(&triggers, &at_181, NEXT_HOP_WINDOW_SECS, |s, e| norm_sig(&e.target_id) == *s), 0);

        let blocks = vec![(base.timestamp(), "rm -rf /tmp/x".to_string())];
        let ov_60 = vec![mk_audit("run_command", "rm   -rf /tmp/x", "success", base + Duration::seconds(60), serde_json::json!({}))];
        let ov_61 = vec![mk_audit("run_command", "rm -rf /tmp/x", "success", base + Duration::seconds(61), serde_json::json!({}))];
        assert_eq!(count_override_matches(&blocks, &ov_60, OVERRIDE_WINDOW_SECS), 1);
        assert_eq!(count_override_matches(&blocks, &ov_61, OVERRIDE_WINDOW_SECS), 0);
    }

    #[test]
    fn test_injected_token_net_cost_turns_proven_distill_harmful() {
        let mut inputs = empty_inputs();
        let now = Utc::now();
        for i in 0..55 {
            inputs.hook_telemetry_events.push(mk_ht("distill", "hit", 1000, 700, "build", now + Duration::seconds(i)));
        }
        let cards_ok = evaluate_feature_scorecards(&inputs);
        let distill_ok = cards_ok.iter().find(|c| c.id == "distill").expect("distill");
        assert_eq!(distill_ok.verdict, super::super::feature_scorecard::FeatureVerdict::Proven);
        assert!(distill_ok.net_tokens > 0);

        // Inject massive overhead tokens -> net_tokens < 0 -> Harmful
        inputs.injections.push(InjectionRecord {
            conv_id: "c1".into(),
            injected_at: now.to_rfc3339(),
            injected_ts: now.timestamp(),
            bytes: 400_000,
            est_tokens: 100_000,
            source: "distill".into(),
        });
        let cards_bad = evaluate_feature_scorecards(&inputs);
        let distill_bad = cards_bad.iter().find(|c| c.id == "distill").expect("distill");
        assert!(distill_bad.net_tokens < 0);
        assert_eq!(distill_bad.verdict, super::super::feature_scorecard::FeatureVerdict::Harmful);
    }

    #[test]
    fn test_evaluate_all_18_uninstrumented_when_empty() {
        let inputs = empty_inputs();
        let cards = evaluate_feature_scorecards(&inputs);
        assert_eq!(cards.len(), 27);
        assert!(cards.iter().all(|c| c.verdict == super::super::feature_scorecard::FeatureVerdict::Uninstrumented));
    }

    fn mk_ht_act(kind: &str, action_kind: &str, outcome: &str, raw: u64, saved: u64, detail: &str, ts: chrono::DateTime<Utc>) -> KernelEventRecord {
        let mut rec = mk_ht(kind, outcome, raw, saved, detail, ts);
        if let Some(obj) = rec.payload.as_object_mut() {
            obj.insert("action_kind".into(), serde_json::json!(action_kind));
        }
        rec
    }

    #[test]
    fn test_wave4_undo_checkpoint_excludes_dry_run_and_counts_deleted_new_file() {
        let mut inputs = empty_inputs();
        let now = Utc::now();
        for i in 0..6 {
            inputs.hook_telemetry_events.push(mk_ht_act("undo_checkpoint", "rollback_restore", "dry_run", 0, 0, "p", now + Duration::seconds(i)));
        }
        for i in 0..3 {
            inputs.hook_telemetry_events.push(mk_ht_act("undo_checkpoint", "rollback_group", "dry_run", 0, 0, "p", now + Duration::seconds(10 + i)));
            inputs.hook_telemetry_events.push(mk_ht_act("undo_checkpoint", "rollback_new_file", "dry_run", 0, 0, "p", now + Duration::seconds(20 + i)));
            inputs.hook_telemetry_events.push(mk_ht_act("undo_checkpoint", "rollback_group", "restored", 0, 0, "r", now + Duration::seconds(30 + i)));
            inputs.hook_telemetry_events.push(mk_ht_act("undo_checkpoint", "rollback_restore", "restored", 0, 0, "r", now + Duration::seconds(40 + i)));
            inputs.hook_telemetry_events.push(mk_ht_act("undo_checkpoint", "rollback_new_file", "deleted_new_file", 0, 0, "r", now + Duration::seconds(50 + i)));
        }
        let cards = evaluate_feature_scorecards(&inputs);
        let undo = cards.iter().find(|c| c.id == "undo_checkpoint").expect("undo");
        assert_eq!(undo.sample_size, 9);
        assert_eq!(undo.primary_value, Some(1.0));
        assert_eq!(undo.counter_value, Some(0.0));
        assert!(undo.rationale.contains("dry_run_excluded=12"), "rationale={}", undo.rationale);
    }

    #[test]
    fn test_wave4_outcome_parity_read_ledger_handoff_preflight_playbook_taint_budget() {
        let mut inputs = empty_inputs();
        let now = Utc::now();
        // read_ledger: 10 outline_hint/injected (0B) + 2 deny_duplicate/denied (816B) + 1 cross_session_reuse/truncated (4000B)
        for i in 0..10 {
            inputs.hook_telemetry_events.push(mk_ht_act("read_ledger", "outline_hint", "injected", 0, 0, "f.rs", now + Duration::seconds(i)));
        }
        for i in 0..2 {
            inputs.hook_telemetry_events.push(mk_ht_act("read_ledger", "deny_duplicate", "denied", 408, 408, "f.rs", now + Duration::seconds(20 + i)));
        }
        inputs.hook_telemetry_events.push(mk_ht_act("read_ledger", "cross_session_reuse", "truncated", 4000, 4000, "big.rs", now + Duration::seconds(30)));
        inputs.injections.push(InjectionRecord {
            conv_id: "c1".into(),
            injected_at: now.to_rfc3339(),
            injected_ts: now.timestamp(),
            bytes: 4000,
            est_tokens: 2000,
            source: "outline".into(),
        });

        // handoff_verify
        inputs.hook_telemetry_events.push(mk_ht_act("handoff_verify", "git_verify", "active", 0, 0, "h", now));
        inputs.hook_telemetry_events.push(mk_ht_act("handoff_verify", "git_verify", "likely_completed", 0, 0, "h", now + Duration::seconds(1)));
        inputs.hook_telemetry_events.push(mk_ht_act("handoff_verify", "git_verify", "fresh", 0, 0, "h", now + Duration::seconds(2)));
        inputs.hook_telemetry_events.push(mk_ht_act("handoff_verify", "git_verify", "stale", 0, 0, "h", now + Duration::seconds(3)));

        // preflight_edit
        inputs.hook_telemetry_events.push(mk_ht_act("preflight_edit", "pre_edit_hint", "hint_injected", 0, 0, "a.rs", now));
        inputs.hook_telemetry_events.push(mk_ht_act("preflight_edit", "preflight_check", "clean", 0, 0, "b.rs", now));
        inputs.hook_telemetry_events.push(mk_ht_act("preflight_edit", "preflight_check", "ok", 0, 0, "c.rs", now));

        // procedural_playbook
        inputs.hook_telemetry_events.push(mk_ht_act("procedural_playbook", "dynamic_playbook", "hit", 0, 0, "cmd", now));
        inputs.hook_telemetry_events.push(mk_ht_act("procedural_playbook", "pre_command_tip_cached", "hint_injected", 0, 0, "cmd", now));

        // session_taint: 3 mark + 3 clear + 3 pre_write_escalate/ask -> 3/3 = 100%, recurrence 0/3 = 0%
        for i in 0..3 {
            inputs.hook_telemetry_events.push(mk_ht_act("session_taint", "mark_failed_output", "tainted", 0, 0, "cmd", now + Duration::seconds(i)));
            inputs.hook_telemetry_events.push(mk_ht_act("session_taint", "clear", "cleared", 0, 0, "user", now + Duration::seconds(50 + i)));
            inputs.hook_telemetry_events.push(mk_ht_act("session_taint", "pre_write_escalate", "ask", 0, 0, ".bashrc", now + Duration::seconds(10 + i)));
        }

        // budget_guard: 3 warn + 3 ask within 180s -> escalated 3/3 (primary 0%, counter 100%)
        for i in 0..3 {
            inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_warn", "warn", 0, 0, "b", now + Duration::seconds(i)));
            inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_ask", "exceeded", 0, 0, "b", now + Duration::seconds(30 + i)));
        }

        let cards = evaluate_feature_scorecards(&inputs);
        let get = |id: &str| cards.iter().find(|c| c.id == id).expect("card");

        let rl = get("read_ledger");
        assert_eq!(rl.primary_value, Some(1.0));
        assert!(rl.rationale.contains("saving_hits=3"), "rl={}", rl.rationale);
        assert!(rl.rationale.contains("info_outline_hints=10"), "rl={}", rl.rationale);
        assert!(rl.net_tokens < 0, "must preserve honest negative net_tokens: {}", rl.net_tokens);

        let hv = get("handoff_verify");
        assert_eq!(hv.primary_value, Some(0.75));
        assert_eq!(hv.counter_value, Some(0.25));

        let pf = get("preflight_edit");
        assert_eq!(pf.primary_value, Some(1.0));

        let pp = get("procedural_playbook");
        assert_eq!(pp.primary_value, Some(1.0));

        let st = get("session_taint");
        assert_eq!(st.primary_value, Some(1.0));
        assert_eq!(st.counter_value, Some(0.0));
        assert_eq!(st.sample_size, 3);

        let bg = get("budget_guard");
        assert_eq!(bg.primary_value, Some(0.0));
        assert_eq!(bg.counter_value, Some(1.0));

        // Warn-only budget_guard scenario -> 100% converged, 0% escalated
        let mut warn_only = empty_inputs();
        for i in 0..3 {
            warn_only.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_warn", "warn", 0, 0, "b", now + Duration::seconds(i)));
        }
        let bg_ok = evaluate_feature_scorecards(&warn_only).into_iter().find(|c| c.id == "budget_guard").expect("bg");
        assert_eq!(bg_ok.primary_value, Some(1.0));
        assert_eq!(bg_ok.counter_value, Some(0.0));
    }

    #[test]
    fn test_wave41_eval_loop_breaker_excludes_command_resets() {
        let mut inputs = empty_inputs();
        let now = Utc::now();
        // 17 routine command_reset/ok events must NOT inflate sample_size / trigger_count
        for i in 0..17 {
            inputs.hook_telemetry_events.push(mk_ht_act(
                "loop_breaker",
                "command_reset",
                "ok",
                0,
                0,
                "cargo test",
                now + Duration::seconds(i),
            ));
        }
        // 12 real ask triggers (below n_min=15)
        for i in 0..12 {
            inputs.hook_telemetry_events.push(mk_ht_act(
                "loop_breaker",
                "command_loop_ask",
                "ask",
                0,
                0,
                "cargo test",
                now + Duration::seconds(100 + i),
            ));
        }
        let lb = evaluate_feature_scorecards(&inputs)
            .into_iter()
            .find(|c| c.id == "loop_breaker")
            .expect("loop_breaker");
        assert_eq!(lb.telemetry_events, 29);
        assert_eq!(lb.sample_size, 12);
        assert_eq!(lb.trigger_count, 12);
        assert_eq!(lb.primary_value, Some(1.0));
        assert_eq!(lb.counter_value, Some(0.0));
        assert_eq!(lb.verdict, crate::feedback::feature_scorecard::FeatureVerdict::InsufficientData);
        assert!(lb.rationale.contains("resets_excluded=17"), "rationale={}", lb.rationale);
    }

    #[test]
    fn test_wave5_aopcc_recovery_excludes_self_fulfilling_audit_and_aligns_injection_window() {
        let mut inputs = empty_inputs();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z")
            .expect("t0")
            .with_timezone(&Utc);
        let t1 = t0 + Duration::seconds(60);

        // 2 个处方遥测：第 1 个只有 delta-t=0s 的 hook_post_recovery 自证审计（不得匹配）
        // 第 2 个在 +10s 有真实工具调用成功（应当匹配）
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery",
            "prescribe",
            "prescribed",
            0,
            0,
            "cmd_a",
            t0,
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery",
            "prescribe",
            "prescribed",
            0,
            0,
            "cmd_b",
            t1,
        ));
        let mut self_ev = mk_audit("run_command", "cmd_a", "recovered", t0, serde_json::json!({}));
        self_ev.category = "hook_post_recovery".into();
        inputs.audit_events.push(self_ev);
        inputs.audit_events.push(mk_audit(
            "run_command",
            "cmd_b",
            "success",
            t1 + Duration::seconds(10),
            serde_json::json!({}),
        ));
        // 旧窗口（早于 first_telem_ts）的注入税不得计入
        inputs.injections.push(InjectionRecord {
            conv_id: "old".into(),
            injected_at: (t0 - Duration::days(3)).to_rfc3339(),
            injected_ts: (t0 - Duration::days(3)).timestamp(),
            bytes: 4000,
            est_tokens: 1000,
            source: "aopcc_recovery".into(),
        });
        // 窗口内注入税应计入
        inputs.injections.push(InjectionRecord {
            conv_id: "cur".into(),
            injected_at: (t0 + Duration::seconds(5)).to_rfc3339(),
            injected_ts: (t0 + Duration::seconds(5)).timestamp(),
            bytes: 400,
            est_tokens: 100,
            source: "aopcc_recovery".into(),
        });

        let card = evaluate_feature_scorecards(&inputs)
            .into_iter()
            .find(|c| c.id == "aopcc_recovery")
            .expect("aopcc_recovery");
        assert_eq!(card.primary_value, Some(0.5), "rationale={}", card.rationale);
        assert_eq!(card.injected_tokens, 100, "must exclude pre-window injection tax");
    }

    #[test]
    fn test_aopcc_recovery_denominator_uses_prescribed_only_and_dedups_audit_hop() {
        let mut inputs = empty_inputs();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z")
            .expect("t0")
            .with_timezone(&Utc);
        let t1 = t0 + Duration::seconds(60);

        // 2 prescribed + 1 explicit recovered (sid-a) + 1 repeat_fail (sid-b)
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "aopcc_recovery", "prescribed", 0, 0,
            "sid=sess-aaa kind=CLI_USAGE target=cli:usage", t0,
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "aopcc_recovery", "recovered", 0, 0,
            "sid=sess-aaa kind=CLI_USAGE target=cli:usage", t0 + Duration::seconds(20),
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "aopcc_recovery", "prescribed", 0, 0,
            "sid=sess-bbb kind=SQLITE_SCHEMA target=sqlite:schema_sql", t1,
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "aopcc_recovery", "repeat_fail", 0, 0,
            "sid=sess-bbb kind=SQLITE_SCHEMA target=sqlite:schema_sql", t1 + Duration::seconds(10),
        ));
        // 若 audit_events 里也有同一条成功，不得重复计入分母/分子
        inputs.audit_events.push(mk_audit(
            "run_command", "cli:usage", "success", t0 + Duration::seconds(25), serde_json::json!({}),
        ));

        let card = evaluate_feature_scorecards(&inputs)
            .into_iter()
            .find(|c| c.id == "aopcc_recovery")
            .expect("aopcc_recovery");
        assert_eq!(card.sample_size, 2, "rationale={}", card.rationale);
        assert_eq!(card.trigger_count, 2);
        assert_eq!(card.primary_value, Some(0.5), "rationale={}", card.rationale);
        assert_eq!(card.counter_value, Some(0.5), "rationale={}", card.rationale);

        // 再加 1 条无 explicit recovered 但有 audit_events 下一跳命中的历史 prescribed
        let t2 = t1 + Duration::seconds(120);
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "aopcc_recovery", "prescribed", 0, 0,
            "sid=sess-ccc cmd_hist", t2,
        ));
        inputs.audit_events.push(mk_audit(
            "run_command", "cmd_hist", "success", t2 + Duration::seconds(15), serde_json::json!({}),
        ));
        let card2 = evaluate_feature_scorecards(&inputs)
            .into_iter()
            .find(|c| c.id == "aopcc_recovery")
            .expect("aopcc_recovery");
        assert_eq!(card2.sample_size, 3, "rationale={}", card2.rationale);
        assert!(
            (card2.primary_value.expect("primary") - (2.0 / 3.0)).abs() < 1e-3,
            "rationale={}",
            card2.rationale
        );
    }

    #[test]
    fn test_wave5_budget_guard_scopes_by_sid_and_folds_duplicate_asks() {
        let mut inputs = empty_inputs();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z")
            .expect("t0")
            .with_timezone(&Utc);
        // 会话 A：warn 后未升级（收敛）
        inputs.hook_telemetry_events.push(mk_ht_act(
            "budget_guard",
            "budget_warn",
            "warn",
            0,
            0,
            "sid=sess-aaa calls=8/10",
            t0,
        ));
        // 会话 B：warn 后连发 5 次 ask，应按 sid 折叠为 1 次升级，且不污染会话 A
        inputs.hook_telemetry_events.push(mk_ht_act(
            "budget_guard",
            "budget_warn",
            "warn",
            0,
            0,
            "sid=sess-bbb calls=8/10",
            t0 + Duration::seconds(5),
        ));
        for i in 0..5 {
            inputs.hook_telemetry_events.push(mk_ht_act(
                "budget_guard",
                "budget_ask",
                "exceeded",
                0,
                0,
                "sid=sess-bbb calls=10/10",
                t0 + Duration::seconds(10 + i * 20),
            ));
        }
        // 会话 C：仅 ask 但有收敛事件 -> 计 1 收敛
        inputs.hook_telemetry_events.push(mk_ht_act(
            "budget_guard",
            "budget_ask",
            "exceeded",
            0,
            0,
            "sid=sess-ccc calls=10/10",
            t0 + Duration::seconds(200),
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "budget_guard",
            "budget_converged",
            "converged",
            0,
            0,
            "sid=sess-ccc calls=10 reason=reset",
            t0 + Duration::seconds(260),
        ));

        let card = evaluate_feature_scorecards(&inputs)
            .into_iter()
            .find(|c| c.id == "budget_guard")
            .expect("budget_guard");
        assert_eq!(card.primary_value, Some(0.6667), "rationale={}", card.rationale);
        assert_eq!(card.counter_value, Some(0.3333), "rationale={}", card.rationale);
        assert!(card.rationale.contains("sid_scoped=3"), "rationale={}", card.rationale);
    }

    #[test]
    fn test_wave11_sid_truncation_window_bound_and_budget_converged() {
        let mut inputs = empty_inputs();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z").expect("t0").with_timezone(&Utc);
        let long_ev = mk_ht_act("budget_guard", "budget_warn", "warn", 0, 0, "sid=0123456789abcdef calls=8/10", t0);
        assert_eq!(extract_sid_tag(&long_ev).as_deref(), Some("0123456789ab"));

        // 多轮会话：1 warn + 2 converged + 1 ask bucket -> ok=2, bad=1
        inputs.hook_telemetry_events.push(long_ev);
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_ask", "exceeded", 0, 0, "sid=0123456789abcdef calls=10/10", t0 + Duration::seconds(10)));
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_converged", "converged", 0, 0, "sid=0123456789abcdef reset=1", t0 + Duration::seconds(20)));
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_converged", "converged", 0, 0, "sid=0123456789abcdef reset=2", t0 + Duration::seconds(30)));
        inputs.injections.push(InjectionRecord { conv_id: "c1".into(), injected_at: t0.to_rfc3339(), injected_ts: t0.timestamp() + 10, bytes: 400, est_tokens: 100, source: "budget_guard".to_string() });
        inputs.injections.push(InjectionRecord { conv_id: "c1".into(), injected_at: (t0 + Duration::seconds(300)).to_rfc3339(), injected_ts: t0.timestamp() + 300, bytes: 3996, est_tokens: 999, source: "budget_guard".to_string() });
        let card = evaluate_feature_scorecards(&inputs).into_iter().find(|c| c.id == "budget_guard").expect("budget_guard");
        assert_eq!(card.primary_value, Some(0.6667), "rationale={}", card.rationale);
        assert_eq!(card.counter_value, Some(0.3333), "rationale={}", card.rationale);
        assert_eq!(card.injected_tokens, 100, "post-window injection must be excluded");
    }

    #[test]
    fn test_wave11_shell_guard_pre_guard_allow_is_not_override() {
        let base = Utc::now();
        let cmd = "export home=/tmp/sandbox && echo safe".to_string();
        let blocks = vec![(base.timestamp(), cmd.clone())];
        let mut pre_allow = mk_audit("run_command", &cmd, "success", base + Duration::seconds(10), serde_json::json!({}));
        pre_allow.category = "hook_pre_guard".into();
        assert_eq!(count_override_matches(&blocks, &[pre_allow.clone()], OVERRIDE_WINDOW_SECS), 0);

        pre_allow.before_after_delta = serde_json::json!({"override": true});
        assert_eq!(count_override_matches(&blocks, &[pre_allow], OVERRIDE_WINDOW_SECS), 1);

        let post_exec = mk_audit("run_command", &cmd, "success", base + Duration::seconds(10), serde_json::json!({}));
        assert_eq!(count_override_matches(&blocks, &[post_exec], OVERRIDE_WINDOW_SECS), 1);
    }

    #[test]
    fn test_wave11_budget_guard_skips_legacy_rows_when_sid_scoped_present() {
        let mut inputs = empty_inputs();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z").expect("t0").with_timezone(&Utc);
        for i in 0..10 {
            inputs.hook_telemetry_events.push(mk_ht_act(
                "budget_guard", "budget_ask", "exceeded", 0, 0,
                "calls=5/5 fails=0/5",
                t0 + Duration::seconds(i * 600),
            ));
        }
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_warn", "warn", 0, 0, "sid=0123456789abcdef calls=8/10", t0));
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_ask", "exceeded", 0, 0, "sid=0123456789abcdef calls=10/10", t0 + Duration::seconds(10)));
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_converged", "converged", 0, 0, "sid=0123456789abcdef reset=1", t0 + Duration::seconds(20)));
        inputs.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_converged", "converged", 0, 0, "sid=0123456789abcdef reset=2", t0 + Duration::seconds(30)));
        let card = evaluate_feature_scorecards(&inputs).into_iter().find(|c| c.id == "budget_guard").expect("budget_guard");
        assert_eq!(card.primary_value, Some(0.6667), "rationale={}", card.rationale);
        assert_eq!(card.counter_value, Some(0.3333), "rationale={}", card.rationale);
        assert!(card.rationale.contains("sid_scoped=1"), "rationale={}", card.rationale);
        assert!(card.rationale.contains("legacy_skipped=10"), "rationale={}", card.rationale);
    }

    #[test]
    fn test_wave12_aopcc_recovery_skips_legacy_no_sid_when_sid_present() {
        let mut inputs = empty_inputs();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z").expect("t0").with_timezone(&Utc);
        for i in 0..4 {
            inputs.hook_telemetry_events.push(mk_ht_act(
                "aopcc_recovery", "prescribe", "prescribed", 0, 0,
                "legacy=1 kind=cmd_exit_1",
                t0 + Duration::seconds(i * 300),
            ));
        }
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "prescribe", "prescribed", 0, 0,
            "sid=abcdef1234567890 kind=cmd_exit_1",
            t0 + Duration::seconds(1500),
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "recover", "recovered", 0, 0,
            "sid=abcdef1234567890 kind=cmd_exit_1",
            t0 + Duration::seconds(1520),
        ));
        inputs.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "prescribe", "prescribed", 0, 0,
            "sid=abcdef1234567890 kind=cmd_exit_2",
            t0 + Duration::seconds(1800),
        ));
        let score = eval_aopcc_recovery(&inputs);
        assert_eq!(score.sample_size, 2, "rationale={}", score.rationale);
        assert_eq!(score.primary_value, Some(0.5), "rationale={}", score.rationale);
        assert!(score.rationale.contains("legacy_skipped=4"), "rationale={}", score.rationale);

        // 全无 sid 的历史兼容路径不受影响
        let mut legacy_only = empty_inputs();
        legacy_only.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "prescribe", "prescribed", 0, 0, "kind=legacy", t0,
        ));
        legacy_only.hook_telemetry_events.push(mk_ht_act(
            "aopcc_recovery", "recover", "recovered", 0, 0, "kind=legacy", t0 + Duration::seconds(15),
        ));
        let legacy_score = eval_aopcc_recovery(&legacy_only);
        assert_eq!(legacy_score.sample_size, 1);
        assert_eq!(legacy_score.primary_value, Some(1.0));
        assert!(!legacy_score.rationale.contains("legacy_skipped="));
    }

    #[test]
    fn test_task_claim_orphan_respects_ttl_and_renew() {
        let now = Utc::now();
        let mk_claim_ev = |id: &str, event_type: &str, task_id: &str, token: u64, ts: chrono::DateTime<Utc>, expires_at: Option<i64>| KernelEventRecord {
            event_id: id.to_string(),
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            stream: "task_claim".to_string(),
            event_type: event_type.to_string(),
            source_ext: "test".to_string(),
            entity_id: Some(task_id.to_string()),
            occurred_at: ts.to_rfc3339(),
            payload: serde_json::json!({
                "task_id": task_id,
                "fencing_token": token,
                "claimed_at": ts.to_rfc3339(),
                "ttl_secs": 0,
                "expires_at": expires_at,
            }),
            evidence_sha256: "0".to_string(),
            action: None,
        };

        // 1. Fresh claim with future expiry -> NOT orphan, NOT Harmful
        let mut inputs = empty_inputs();
        inputs.task_claim_events.push(mk_claim_ev(
            "tc-1",
            "task_claim.claimed",
            "ab-active",
            1,
            now - Duration::seconds(10),
            Some((now + Duration::seconds(600)).timestamp()),
        ));
        let score_active = eval_task_claim(&inputs);
        assert_eq!(score_active.counter_value, Some(0.0), "rationale={}", score_active.rationale);
        assert!(score_active.rationale.contains("orphans=0"));

        // 2. Expired claim with no release -> counted as orphan
        let mut inputs_exp = empty_inputs();
        inputs_exp.task_claim_events.push(mk_claim_ev(
            "tc-2",
            "task_claim.claimed",
            "ab-expired",
            2,
            now - Duration::seconds(7200),
            Some((now - Duration::seconds(120)).timestamp()),
        ));
        let score_exp = eval_task_claim(&inputs_exp);
        assert_eq!(score_exp.counter_value, Some(1.0), "rationale={}", score_exp.rationale);
        assert!(score_exp.rationale.contains("orphans=1"));

        // 3. Old unbounded claim renewed recently -> NOT orphan
        let mut inputs_ren = empty_inputs();
        inputs_ren.task_claim_events.push(mk_claim_ev(
            "tc-3",
            "task_claim.claimed",
            "ab-renew",
            3,
            now - Duration::seconds(7200),
            None,
        ));
        inputs_ren.task_claim_events.push(mk_claim_ev(
            "tc-4",
            "task_claim.renewed",
            "ab-renew",
            3,
            now - Duration::seconds(30),
            None,
        ));
        let score_ren = eval_task_claim(&inputs_ren);
        assert_eq!(score_ren.counter_value, Some(0.0), "rationale={}", score_ren.rationale);
        assert!(score_ren.rationale.contains("orphans=0"));
    }

    #[test]
    fn wave20_shell_guard_non_block_only_never_claims_proven() {
        let mut inputs = empty_inputs();
        let t0 = Utc::now();
        for i in 0..35 {
            inputs.hook_telemetry_events.push(mk_ht_act(
                "shell_guard",
                "shell_guard_allow",
                "allowed",
                0,
                0,
                "echo ok",
                t0 + Duration::seconds(i),
            ));
        }
        let card = evaluate_feature_scorecards(&inputs)
            .into_iter()
            .find(|c| c.id == "shell_guard")
            .expect("shell_guard");
        assert_eq!(card.telemetry_events, 35);
        assert_eq!(card.sample_size, 0);
        assert_eq!(card.primary_value, None);
        assert_eq!(card.counter_value, None);
        assert_eq!(card.verdict, crate::feedback::feature_scorecard::FeatureVerdict::InsufficientData);
    }

    #[test]
    fn wave20_session_taint_verify_gate_and_budget_guard_alignment() {
        use crate::feedback::feature_scorecard::FeatureVerdict;

        let mut taint_in = empty_inputs();
        let t0 = Utc::now();
        for i in 0..25 {
            taint_in.hook_telemetry_events.push(mk_ht_act(
                "session_taint",
                if i % 2 == 0 { "mark_post_tool" } else { "clear" },
                if i % 2 == 0 { "tainted" } else { "cleared" },
                0,
                0,
                "s",
                t0 + Duration::seconds(i * 400),
            ));
        }
        let taint = evaluate_feature_scorecards(&taint_in)
            .into_iter()
            .find(|c| c.id == "session_taint")
            .expect("session_taint");
        assert_eq!(taint.sample_size, 0);
        assert_eq!(taint.primary_value, None);
        assert_eq!(taint.verdict, FeatureVerdict::InsufficientData);

        let mut vg_in = empty_inputs();
        for i in 0..10 {
            vg_in.hook_telemetry_events.push(mk_ht_act(
                "verify_gate",
                "stop_warn",
                "warn",
                0,
                0,
                "edit",
                t0 + Duration::seconds(i * 300),
            ));
            vg_in.hook_telemetry_events.push(mk_ht_act(
                "verify_gate",
                "verified_clear",
                "verified",
                0,
                0,
                "cargo test",
                t0 + Duration::seconds(i * 300 + 30),
            ));
        }
        let vg = eval_verify_gate(&vg_in);
        assert_eq!(vg.telemetry_events, 20);
        assert_eq!(vg.sample_size, 10);
        assert_eq!(vg.primary_value, Some(1.0), "rationale={}", vg.rationale);
        assert_eq!(vg.counter_value, Some(0.0), "rationale={}", vg.rationale);

        let mut vg_clear_only = empty_inputs();
        for i in 0..5 {
            vg_clear_only.hook_telemetry_events.push(mk_ht_act(
                "verify_gate",
                "verified_clear",
                "verified",
                0,
                0,
                "cargo test",
                t0 + Duration::seconds(i * 30),
            ));
        }
        let vgc = eval_verify_gate(&vg_clear_only);
        assert_eq!(vgc.telemetry_events, 5);
        assert_eq!(vgc.sample_size, 0);
        assert_eq!(vgc.primary_value, None);
        assert_eq!(vgc.counter_value, None);

        let mut bg_in = empty_inputs();
        for i in 0..10 {
            bg_in.hook_telemetry_events.push(mk_ht_act(
                "budget_guard",
                "budget_ask",
                "exceeded",
                0,
                0,
                "calls=5/5 fails=0/5",
                t0 + Duration::seconds(i * 600),
            ));
        }
        bg_in.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_warn", "warn", 0, 0, "sid=0123456789abcdef calls=8/10", t0));
        bg_in.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_ask", "exceeded", 0, 0, "sid=0123456789abcdef calls=10/10", t0 + Duration::seconds(10)));
        bg_in.hook_telemetry_events.push(mk_ht_act("budget_guard", "budget_converged", "converged", 0, 0, "sid=0123456789abcdef reset=1", t0 + Duration::seconds(20)));
        let bg = eval_budget_guard(&bg_in);
        assert_eq!(bg.telemetry_events, 13);
        assert_eq!(bg.sample_size, 2, "rationale={}", bg.rationale);
    }
}
