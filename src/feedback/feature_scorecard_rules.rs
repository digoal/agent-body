//! 反纸上谈兵特征记分卡采集聚合与归因窗口规则引擎（零额外 Token，纯确定性计算）。
//!
//! - 180s next-hop 归因窗口（`NEXT_HOP_WINDOW_SECS`）
//! - 60s override 归因窗口（`OVERRIDE_WINDOW_SECS`）
//! - 注入 Token 成本净算（`net_tokens = saved_tokens - injected_tokens`）

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::KernelEventRecord;
use chrono::DateTime;
use serde_json::Value;

use super::feature_scorecard::{
    decide_feature_verdict, round4, FeatureScorecard, FEATURE_CATALOG,
};
use super::product_evolution::EvalInputs;
use crate::hooks::prescription::InjectionRecord;
use crate::hooks::token_audit_helpers::estimate_tokens;
use crate::storage::models::AuditEventRecord;

pub const NEXT_HOP_WINDOW_SECS: i64 = 180;
pub const OVERRIDE_WINDOW_SECS: i64 = 60;

#[derive(Debug, Default)]
struct RawScore {
    telemetry_events: usize,
    sample_size: usize,
    trigger_count: usize,
    primary_value: Option<f64>,
    counter_value: Option<f64>,
    saved_tokens: i64,
    injected_tokens: i64,
    rationale: String,
}

/// 评估 `FEATURE_CATALOG` 全部 14 个特征并返回确定性记分卡列表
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
                "handoff_verify" => eval_simple_outcome(inputs, "handoff_verify", &["verified", "pass", "ok", "hit"], &["stale_adopted", "false_fact", "mismatch", "failed"], &["handoff_verify", "handoff_capsule"], false, ("verified", "false_adopted")),
                "procedural_playbook" => eval_simple_outcome(inputs, "procedural_playbook", &["success", "pass", "hit", "applied", "ok"], &["failed", "ignored_fail", "miss"], &["procedural_playbook"], true, ("first_pass", "ignored_fail")),
                "preflight_edit" => eval_simple_outcome(inputs, "preflight_edit", &["blocked", "prevented", "warned", "hit", "conflict", "ask"], &["failed", "false_positive", "override", "ignored_fail"], &["preflight_edit"], true, ("prevented", "bad_or_fp")),
                "undo_checkpoint" => eval_undo_checkpoint(inputs),
                "session_taint" => eval_session_taint(inputs),
                "loop_breaker" => eval_loop_breaker(inputs),
                "verify_gate" => eval_verify_gate(inputs),
                "budget_guard" => eval_simple_outcome(inputs, "budget_guard", &["converged", "within_budget", "ok", "paused", "pass"], &["overrun", "exceeded", "unconverged", "failed"], &["budget_guard"], true, ("converged", "overrun")),
                "task_claim" => eval_task_claim(inputs),
                _ => RawScore::default(),
            };
            let net_tokens = raw.saved_tokens.saturating_sub(raw.injected_tokens);
            let verdict = decide_feature_verdict(
                contract,
                raw.telemetry_events,
                raw.sample_size,
                raw.trigger_count,
                raw.primary_value,
                raw.counter_value,
                net_tokens,
            );
            let rationale = if raw.rationale.is_empty() {
                format!("events={}, sample={}/{}", raw.telemetry_events, raw.sample_size, contract.min_sample_size)
            } else {
                raw.rationale
            };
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
        let ev_sig = norm_sig(&ev.target_id);
        !sig.is_empty() && !ev_sig.is_empty() && ev_sig == *sig
    })
}

fn parse_ts(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.timestamp())
}

fn is_hook_kind(rec: &KernelEventRecord, kind: &str) -> bool {
    let expected = format!("hook.telemetry.{kind}");
    rec.event_type == expected
        || rec.payload.get("kind").and_then(Value::as_str) == Some(kind)
}

fn events_of_kinds<'a>(events: &'a [KernelEventRecord], kinds: &[&str]) -> Vec<&'a KernelEventRecord> {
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

fn payload_str<'a>(rec: &'a KernelEventRecord, key: &str) -> &'a str {
    rec.payload.get(key).and_then(Value::as_str).unwrap_or("")
}

fn payload_u64(rec: &KernelEventRecord, key: &str) -> u64 {
    rec.payload.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn payload_sig(rec: &KernelEventRecord) -> String {
    let d = payload_str(rec, "detail");
    let t = payload_str(rec, "tool_name");
    let raw = if !d.is_empty() { d } else { t };
    norm_sig(raw)
}

fn outcome_in(rec: &KernelEventRecord, allowed: &[&str]) -> bool {
    let out = payload_str(rec, "outcome").to_ascii_lowercase();
    allowed.iter().any(|a| out == *a)
}

fn action_contains(rec: &KernelEventRecord, needles: &[&str]) -> bool {
    let act = payload_str(rec, "action_kind").to_ascii_lowercase();
    needles.iter().any(|n| act.contains(n))
}

fn sum_saved_tokens(events: &[&KernelEventRecord]) -> i64 {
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

fn injected_tokens_for(
    injections: &[InjectionRecord],
    events: &[&KernelEventRecord],
    sources: &[&str],
) -> i64 {
    let from_inj = injections
        .iter()
        .filter(|r| sources.iter().any(|s| r.source == *s))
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

fn ratio(num: usize, den: usize) -> Option<f64> {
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
            outcome_in(r, &["hit", "intercepted", "blocked", "suggested", "sliced", "saved", "outline"])
                || payload_u64(r, "saved_bytes") > 0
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
        rationale: format!("hits={}/{}, reread_180s={}/{}", hits, n, rereads, n),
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
    let denom = blocks.len().max(1);
    let audit_ov = count_override_matches(&blocks, &inputs.audit_events, OVERRIDE_WINDOW_SECS);
    let self_ov = evs.iter().filter(|r| outcome_in(r, &["override", "bypassed"])).count();
    let overrides = audit_ov.max(self_ov).min(denom);
    let rerouted = denom.saturating_sub(overrides);
    RawScore {
        telemetry_events: n,
        sample_size: if blocks.is_empty() { n } else { blocks.len() },
        trigger_count: blocks.len().max(n),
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
    let n = evs.len();
    let triggers: Vec<(i64, String)> = evs
        .iter()
        .filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r))))
        .collect();
    let self_ok = evs.iter().filter(|r| outcome_in(r, &["recovered", "success", "hit", "pass"])).count();
    let hop_ok = count_next_hop_matches(&triggers, &inputs.audit_events, NEXT_HOP_WINDOW_SECS, |sig, ev| {
        matches!(ev.outcome.as_str(), "success" | "recovered")
            && (sig.is_empty() || norm_sig(&ev.target_id).contains(sig) || sig.contains(&norm_sig(&ev.target_id)))
    });
    let ok = self_ok.max(hop_ok).min(n);
    let self_fail = evs.iter().filter(|r| outcome_in(r, &["failed", "repeat_fail", "miss"])).count();
    RawScore {
        telemetry_events: n,
        sample_size: n,
        trigger_count: n,
        primary_value: ratio(ok, n),
        counter_value: ratio(self_fail, n),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["aopcc_recovery", "remedy"]),
        rationale: format!("next_hop_ok_180s={}/{}, repeat_fail={}/{}", ok, n, self_fail, n),
    }
}

fn eval_simple_outcome(
    inputs: &EvalInputs, kind: &str, ok_outcomes: &[&str], bad_outcomes: &[&str],
    inj_sources: &[&str], count_saved: bool, labels: (&str, &str),
) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &[kind]);
    if evs.is_empty() { return RawScore::default(); }
    let n = evs.len();
    let ok = evs.iter().filter(|r| outcome_in(r, ok_outcomes)).count();
    let bad = evs.iter().filter(|r| outcome_in(r, bad_outcomes)).count();
    RawScore {
        telemetry_events: n, sample_size: n,
        trigger_count: if kind == "preflight_edit" { ok.max(n) } else { n },
        primary_value: ratio(ok, n), counter_value: ratio(bad, n),
        saved_tokens: if count_saved { sum_saved_tokens(&evs) } else { 0 },
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, inj_sources),
        rationale: format!("{}={}/{}, {}={}/{}", labels.0, ok, n, labels.1, bad, n),
    }
}

fn eval_undo_checkpoint(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["undo_checkpoint"]);
    if evs.is_empty() { return RawScore::default(); }
    let restores: Vec<&KernelEventRecord> = evs.iter().copied().filter(|r| action_contains(r, &["restore", "rollback", "undo"])).collect();
    let pool = if restores.is_empty() { &evs } else { &restores };
    let n = pool.len();
    let ok = pool.iter().filter(|r| outcome_in(r, &["ok", "success", "verified", "restored", "hit"])).count();
    let corrupt = pool.iter().filter(|r| outcome_in(r, &["mismatch", "corrupt", "error", "failed"])).count();
    RawScore {
        telemetry_events: evs.len(), sample_size: n, trigger_count: evs.len(),
        primary_value: ratio(ok, n), counter_value: ratio(corrupt, n),
        saved_tokens: 0, injected_tokens: 0,
        rationale: format!("sha256_ok={}/{}, corrupt={}/{}", ok, n, corrupt, n),
    }
}

fn eval_session_taint(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["session_taint"]);
    if evs.is_empty() { return RawScore::default(); }
    let n = evs.len();
    let blocked = evs.iter().filter(|r| outcome_in(r, &["blocked", "deny", "ask", "escalated", "intercepted"])).count();
    let clears: Vec<i64> = evs.iter().filter(|r| action_contains(r, &["clear"])).filter_map(|r| parse_ts(&r.occurred_at)).collect();
    let recurrences = if clears.is_empty() {
        evs.iter().filter(|r| outcome_in(r, &["recurrence", "re_tainted", "override"])).count()
    } else {
        clears.iter().filter(|c_ts| evs.iter().any(|r| {
            action_contains(r, &["mark", "taint", "escalate"])
                && parse_ts(&r.occurred_at).is_some_and(|t| t > **c_ts && t - **c_ts <= NEXT_HOP_WINDOW_SECS)
        })).count()
    };
    let ctr_den = clears.len().max(n);
    RawScore {
        telemetry_events: n, sample_size: n, trigger_count: blocked.max(n),
        primary_value: ratio(blocked, n), counter_value: ratio(recurrences, ctr_den),
        saved_tokens: 0, injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["session_taint"]),
        rationale: format!("intercepted={}/{}, recurrence_180s={}/{}", blocked, n, recurrences, ctr_den),
    }
}

fn eval_loop_breaker(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["loop_breaker"]);
    if evs.is_empty() { return RawScore::default(); }
    let n = evs.len();
    let blocks: Vec<(i64, String)> = evs.iter().filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r)))).collect();
    let overrides = count_override_matches(&blocks, &inputs.audit_events, OVERRIDE_WINDOW_SECS)
        .max(evs.iter().filter(|r| outcome_in(r, &["override", "rerun", "ignored"])).count()).min(n);
    let switched = n.saturating_sub(overrides);
    RawScore {
        telemetry_events: n, sample_size: n, trigger_count: n,
        primary_value: ratio(switched, n), counter_value: ratio(overrides, n),
        saved_tokens: sum_saved_tokens(&evs), injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["loop_breaker"]),
        rationale: format!("switched={}/{}, forced_rerun_60s={}/{}", switched, n, overrides, n),
    }
}

fn eval_verify_gate(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["verify_gate"]);
    if evs.is_empty() { return RawScore::default(); }
    let n = evs.len();
    let triggers: Vec<(i64, String)> = evs.iter().filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r)))).collect();
    let self_ok = evs.iter().filter(|r| outcome_in(r, &["verified", "pass", "test_ok", "exit_0"])).count();
    let hop_ok = count_next_hop_matches(&triggers, &inputs.audit_events, NEXT_HOP_WINDOW_SECS, |_sig, ev| {
        ev.outcome == "success" && (ev.action.contains("test") || ev.target_id.contains("cargo test") || ev.target_id.contains("pytest"))
    });
    let verified = self_ok.max(hop_ok).min(n);
    let ignored = evs.iter().filter(|r| outcome_in(r, &["ignored", "bypassed", "override", "committed_dirty"])).count();
    RawScore {
        telemetry_events: n, sample_size: n, trigger_count: n,
        primary_value: ratio(verified, n), counter_value: ratio(ignored, n),
        saved_tokens: sum_saved_tokens(&evs), injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["verify_gate"]),
        rationale: format!("verified_180s={}/{}, ignored={}/{}", verified, n, ignored, n),
    }
}

fn eval_task_claim(inputs: &EvalInputs) -> RawScore {
    let ht_evs = events_of_kinds(&inputs.hook_telemetry_events, &["task_claim"]);
    let stream_evs = &inputs.task_claim_events;
    let total_events = ht_evs.len() + stream_evs.len();
    if total_events == 0 {
        return RawScore::default();
    }

    let mut claimed: BTreeMap<(String, u64), String> = BTreeMap::new();
    let mut released: BTreeSet<(String, u64)> = BTreeSet::new();
    let mut conflict_total = 0usize;
    let mut conflict_rejected = 0usize;

    for ev in stream_evs {
        let task_id = ev.payload.get("task_id").and_then(Value::as_str).unwrap_or("").to_string();
        let token = ev.payload.get("fencing_token").and_then(Value::as_u64).unwrap_or(0);
        match ev.event_type.as_str() {
            "task_claim.claimed" => {
                if !task_id.is_empty() && token > 0 {
                    claimed.insert((task_id, token), ev.occurred_at.clone());
                }
            }
            "task_claim.released" => {
                if !task_id.is_empty() && token > 0 {
                    released.insert((task_id, token));
                }
            }
            "task_claim.conflict" => {
                conflict_total += 1;
                if ev.payload.get("rejected").and_then(Value::as_bool).unwrap_or(true) {
                    conflict_rejected += 1;
                }
            }
            _ => {}
        }
    }
    for r in &ht_evs {
        if outcome_in(r, &["conflict_rejected", "rejected", "blocked"]) {
            conflict_total += 1;
            conflict_rejected += 1;
        } else if outcome_in(r, &["conflict_allowed", "double_claim"]) {
            conflict_total += 1;
        }
    }

    let total_claims = claimed.len();
    let orphans = claimed.keys().filter(|k| !released.contains(*k)).count();
    let primary = if conflict_total > 0 {
        ratio(conflict_rejected, conflict_total)
    } else if total_claims > 0 {
        Some(1.0)
    } else {
        ratio(ht_evs.iter().filter(|r| outcome_in(r, &["ok", "success", "claimed", "released"])).count(), ht_evs.len())
    };
    let sample_size = total_claims.max(conflict_total).max(ht_evs.len());
    RawScore {
        telemetry_events: total_events,
        sample_size,
        trigger_count: total_events,
        primary_value: primary,
        counter_value: if total_claims > 0 { ratio(orphans, total_claims) } else { Some(0.0) },
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "claims={}, orphans={}, conflicts_rejected={}/{}",
            total_claims, orphans, conflict_rejected, conflict_total
        ),
    }
}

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
    fn test_evaluate_all_14_uninstrumented_when_empty() {
        let inputs = empty_inputs();
        let cards = evaluate_feature_scorecards(&inputs);
        assert_eq!(cards.len(), 14);
        assert!(cards.iter().all(|c| c.verdict == super::super::feature_scorecard::FeatureVerdict::Uninstrumented));
    }
}
