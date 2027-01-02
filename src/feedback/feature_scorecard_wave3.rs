//! Wave 3 反纸上谈兵特征评估规则（从 `feature_scorecard_rules.rs` 拆分）。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::KernelEventRecord;
use serde_json::Value;

use super::feature_scorecard_rules::{
    action_contains, count_next_hop_matches, count_override_matches, events_of_kinds,
    injected_tokens_for, injected_tokens_for_window, outcome_in, parse_ts, payload_sig,
    payload_str, ratio, sum_saved_tokens, NEXT_HOP_WINDOW_SECS, OVERRIDE_WINDOW_SECS, RawScore,
};
use super::product_evolution::EvalInputs;

pub(super) fn eval_simple_outcome(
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

pub(super) fn eval_undo_checkpoint(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["undo_checkpoint"]);
    if evs.is_empty() { return RawScore::default(); }
    let restores: Vec<&KernelEventRecord> = evs.iter().copied().filter(|r| action_contains(r, &["restore", "rollback", "undo"])).collect();
    let real_restores: Vec<&KernelEventRecord> = restores.iter().copied().filter(|r| !outcome_in(r, &["dry_run", "preview"])).collect();
    let dry_run_excluded = if real_restores.is_empty() { 0 } else { restores.len().saturating_sub(real_restores.len()) };
    let pool = if !real_restores.is_empty() {
        &real_restores
    } else if !restores.is_empty() {
        &restores
    } else {
        &evs
    };
    let n = pool.len();
    let ok = pool.iter().filter(|r| outcome_in(r, &["ok", "success", "verified", "restored", "deleted_new_file", "hit"])).count();
    let corrupt = pool.iter().filter(|r| outcome_in(r, &["mismatch", "corrupt", "error", "failed"])).count();
    RawScore {
        telemetry_events: evs.len(), sample_size: n, trigger_count: evs.len(),
        primary_value: ratio(ok, n), counter_value: ratio(corrupt, n),
        saved_tokens: 0, injected_tokens: 0,
        rationale: format!("sha256_ok={}/{}, corrupt={}/{}, dry_run_excluded={}", ok, n, corrupt, n, dry_run_excluded),
    }
}

pub(super) fn eval_session_taint(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["session_taint"]);
    if evs.is_empty() { return RawScore::default(); }
    let n = evs.len();
    let enforcements: Vec<&KernelEventRecord> = evs.iter().copied().filter(|r| !action_contains(r, &["mark", "clear"])).collect();
    let primary_den = enforcements.len();
    let blocked = enforcements.iter().filter(|r| outcome_in(r, &["blocked", "deny", "ask", "escalated", "intercepted"])).count();
    let clears: Vec<i64> = evs.iter().filter(|r| action_contains(r, &["clear"])).filter_map(|r| parse_ts(&r.occurred_at)).collect();
    let recurrences = if clears.is_empty() {
        evs.iter().filter(|r| outcome_in(r, &["recurrence", "re_tainted", "override"])).count()
    } else {
        clears.iter().filter(|c_ts| evs.iter().any(|r| {
            action_contains(r, &["mark", "taint", "escalate"])
                && parse_ts(&r.occurred_at).is_some_and(|t| t > **c_ts && t - **c_ts <= NEXT_HOP_WINDOW_SECS)
        })).count()
    };
    let ctr_den = if !clears.is_empty() { clears.len() } else { primary_den };
    RawScore {
        telemetry_events: n,
        sample_size: primary_den,
        trigger_count: primary_den.max(blocked),
        primary_value: ratio(blocked, primary_den),
        counter_value: ratio(recurrences, ctr_den),
        saved_tokens: 0,
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["session_taint"]),
        rationale: format!("intercepted={}/{}, recurrence_180s={}/{}, total_events={}", blocked, primary_den, recurrences, ctr_den, n),
    }
}

pub(super) fn extract_sid_tag(rec: &KernelEventRecord) -> Option<String> {
    if let Some(sid) = rec.payload.get("session_id").and_then(Value::as_str) {
        let trimmed = sid.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.chars().take(12).collect());
        }
    }
    let detail = payload_str(rec, "detail");
    let pos = detail.find("sid=")?;
    let rest = &detail[pos + 4..];
    let val: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != ',' && *c != ';')
        .take(12)
        .collect();
    (!val.is_empty()).then_some(val)
}

pub(super) fn eval_budget_guard(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["budget_guard"]);
    if evs.is_empty() { return RawScore::default(); }
    let (first_telem_ts, last_telem_ts) = evs.iter().filter_map(|r| parse_ts(&r.occurred_at)).fold((None::<i64>, None::<i64>), |(lo, hi), t| (Some(lo.map_or(t, |a| a.min(t))), Some(hi.map_or(t, |b| b.max(t)))));
    let n = evs.len();
    let warns: Vec<&KernelEventRecord> = evs.iter().copied().filter(|r| action_contains(r, &["warn"]) || outcome_in(r, &["warn"])).collect();
    let asks: Vec<&KernelEventRecord> = evs.iter().copied().filter(|r| action_contains(r, &["ask"]) || outcome_in(r, &["exceeded", "overrun", "unconverged", "failed"])).collect();
    let converged_evs: Vec<&KernelEventRecord> = evs.iter().copied().filter(|r| outcome_in(r, &["converged", "within_budget", "ok", "paused", "pass"])).collect();
    let any_sid = evs.iter().any(|r| extract_sid_tag(r).is_some());
    const LEGACY_BUCKET_SECS: i64 = 600;

    let (ok, bad, denom, rationale_extra) = if any_sid {
        // 按 sid= 作用域隔离现代会话，隔离跳过无 sid= 的 Wave 5 之前历史行（避免缺少 budget_converged 污染分母）
        let mut by_sid: BTreeMap<String, (Vec<i64>, Vec<i64>, usize)> = BTreeMap::new();
        let mut legacy_skipped = 0usize;
        for w in &warns {
            let Some(key) = extract_sid_tag(w) else { legacy_skipped += 1; continue; };
            if let Some(ts) = parse_ts(&w.occurred_at) {
                by_sid.entry(key).or_default().0.push(ts);
            }
        }
        for a in &asks {
            let Some(key) = extract_sid_tag(a) else { legacy_skipped += 1; continue; };
            if let Some(ts) = parse_ts(&a.occurred_at) {
                by_sid.entry(key).or_default().1.push(ts);
            }
        }
        for c in &converged_evs {
            let Some(key) = extract_sid_tag(c) else { legacy_skipped += 1; continue; };
            by_sid.entry(key).or_default().2 += 1;
        }
        let mut ok_s = 0usize;
        let mut bad_s = 0usize;
        for (w_ts, a_ts, c_cnt) in by_sid.values() {
            if !w_ts.is_empty() && *c_cnt > 0 {
                let ask_buckets: BTreeSet<i64> = a_ts.iter().map(|at| at.div_euclid(LEGACY_BUCKET_SECS)).collect();
                ok_s += *c_cnt;
                bad_s += ask_buckets.len();
            } else if !w_ts.is_empty() {
                if !a_ts.is_empty() { bad_s += 1; } else { ok_s += 1; }
            } else if !a_ts.is_empty() {
                if *c_cnt > 0 { ok_s += 1; } else { bad_s += 1; }
            } else if *c_cnt > 0 {
                ok_s += *c_cnt;
            }
        }
        let d = ok_s + bad_s;
        (
            ok_s,
            bad_s,
            d,
            format!(" sid_scoped={} legacy_skipped={legacy_skipped}", by_sid.len()),
        )
    } else if !converged_evs.is_empty() {
        let explicit_ok = converged_evs.len();
        let d = explicit_ok + asks.len();
        (explicit_ok, asks.len(), d, String::new())
    } else if !warns.is_empty() {
        let ask_ts: Vec<i64> = asks.iter().filter_map(|r| parse_ts(&r.occurred_at)).collect();
        let escalated_warns = warns
            .iter()
            .filter(|w| {
                parse_ts(&w.occurred_at).is_some_and(|w_ts| {
                    ask_ts.iter().any(|a_ts| *a_ts >= w_ts && (*a_ts - w_ts) <= NEXT_HOP_WINDOW_SECS)
                })
            })
            .count();
        let converged_warns = warns.len().saturating_sub(escalated_warns);
        let asks_unmatched = asks.len().saturating_sub(escalated_warns);
        let d = warns.len() + asks_unmatched;
        (converged_warns, escalated_warns + asks_unmatched, d, String::new())
    } else {
        (0, asks.len(), asks.len(), String::new())
    };
    RawScore {
        telemetry_events: n,
        sample_size: denom,
        trigger_count: n,
        primary_value: ratio(ok, denom),
        counter_value: ratio(bad, denom),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for_window(&inputs.injections, &evs, &["budget_guard"], first_telem_ts, last_telem_ts),
        rationale: format!(
            "warns={}, asks={}, converged={}/{}, escalated_or_overrun={}/{}{}",
            warns.len(), asks.len(), ok, denom, bad, denom, rationale_extra
        ),
    }
}

pub(super) fn eval_loop_breaker(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["loop_breaker"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let (first_telem_ts, last_telem_ts) = evs.iter().filter_map(|r| parse_ts(&r.occurred_at)).fold((None::<i64>, None::<i64>), |(lo, hi), t| (Some(lo.map_or(t, |a| a.min(t))), Some(hi.map_or(t, |b| b.max(t)))));
    let telemetry_events = evs.len();
    let triggers: Vec<&&KernelEventRecord> = evs
        .iter()
        .filter(|r| {
            let act = payload_str(r, "action_kind").to_ascii_lowercase();
            let out = payload_str(r, "outcome").to_ascii_lowercase();
            act != "command_reset" && out != "ok"
        })
        .collect();
    let resets_excluded = telemetry_events.saturating_sub(triggers.len());
    let n = triggers.len();
    if n == 0 {
        return RawScore {
            telemetry_events,
            sample_size: 0,
            trigger_count: 0,
            primary_value: None,
            counter_value: None,
            saved_tokens: sum_saved_tokens(&evs),
            injected_tokens: injected_tokens_for_window(&inputs.injections, &evs, &["loop_breaker"], first_telem_ts, last_telem_ts),
            rationale: format!("triggers=0, resets_excluded={}", resets_excluded),
        };
    }
    let blocks: Vec<(i64, String)> = triggers
        .iter()
        .filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r))))
        .collect();
    let overrides = count_override_matches(&blocks, &inputs.audit_events, OVERRIDE_WINDOW_SECS)
        .max(
            triggers
                .iter()
                .filter(|r| outcome_in(r, &["override", "rerun", "ignored"]))
                .count(),
        )
        .min(n);
    let switched = n.saturating_sub(overrides);
    RawScore {
        telemetry_events,
        sample_size: n,
        trigger_count: n,
        primary_value: ratio(switched, n),
        counter_value: ratio(overrides, n),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for_window(&inputs.injections, &evs, &["loop_breaker"], first_telem_ts, last_telem_ts),
        rationale: format!(
            "switched={}/{}, forced_rerun_60s={}/{}, resets_excluded={}",
            switched, n, overrides, n, resets_excluded
        ),
    }
}

pub(super) fn eval_verify_gate(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["verify_gate"]);
    if evs.is_empty() { return RawScore::default(); }
    let n = evs.len();
    let clear_evs: Vec<&KernelEventRecord> = evs
        .iter()
        .copied()
        .filter(|r| outcome_in(r, &["verified", "pass", "test_ok", "exit_0"]))
        .collect();
    let gate_evs: Vec<&KernelEventRecord> = evs
        .iter()
        .copied()
        .filter(|r| !outcome_in(r, &["verified", "pass", "test_ok", "exit_0"]))
        .collect();
    if gate_evs.is_empty() {
        return RawScore {
            telemetry_events: n,
            sample_size: 0,
            trigger_count: 0,
            primary_value: None,
            counter_value: None,
            saved_tokens: sum_saved_tokens(&evs),
            injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["verify_gate"]),
            rationale: format!("gate_triggers=0, clears_only={}", clear_evs.len()),
        };
    }
    let denom = gate_evs.len();
    let clear_ts: Vec<i64> = clear_evs
        .iter()
        .filter_map(|r| parse_ts(&r.occurred_at))
        .collect();
    let gate_triggers: Vec<(i64, String)> = gate_evs
        .iter()
        .filter_map(|r| Some((parse_ts(&r.occurred_at)?, payload_sig(r))))
        .collect();
    let verified = gate_triggers
        .iter()
        .filter(|(g_ts, sig)| {
            let matched_clear = clear_ts
                .iter()
                .any(|c_ts| *c_ts >= *g_ts && (*c_ts - *g_ts) <= NEXT_HOP_WINDOW_SECS);
            if matched_clear {
                return true;
            }
            count_next_hop_matches(&[(*g_ts, sig.clone())], &inputs.audit_events, NEXT_HOP_WINDOW_SECS, |_s, ev| {
                ev.outcome == "success"
                    && (ev.action.contains("test")
                        || ev.target_id.contains("cargo test")
                        || ev.target_id.contains("pytest"))
            }) > 0
        })
        .count()
        .min(denom);
    let ignored = gate_evs
        .iter()
        .filter(|r| outcome_in(r, &["ignored", "bypassed", "override", "committed_dirty"]))
        .count();
    RawScore {
        telemetry_events: n,
        sample_size: denom,
        trigger_count: denom,
        primary_value: ratio(verified, denom),
        counter_value: ratio(ignored, denom),
        saved_tokens: sum_saved_tokens(&evs),
        injected_tokens: injected_tokens_for(&inputs.injections, &evs, &["verify_gate"]),
        rationale: format!("verified_180s={verified}/{denom}, ignored={ignored}/{denom}, clears={}", clear_evs.len()),
    }
}

pub(super) fn eval_task_claim(inputs: &EvalInputs) -> RawScore {
    const UNBOUNDED_TASK_CLAIM_ORPHAN_GRACE_SECS: i64 = 3600;
    let ht_evs = events_of_kinds(&inputs.hook_telemetry_events, &["task_claim"]);
    let stream_evs = &inputs.task_claim_events;
    let total_events = ht_evs.len() + stream_evs.len();
    if total_events == 0 {
        return RawScore::default();
    }

    let parse_ts = |raw: &str| -> Option<i64> {
        chrono::DateTime::parse_from_rfc3339(raw)
            .ok()
            .map(|dt| dt.timestamp())
    };
    let mut claimed_keys: BTreeSet<(String, u64)> = BTreeSet::new();
    let mut active: BTreeMap<(String, u64), (i64, Option<i64>, u64)> = BTreeMap::new();
    let mut conflict_total = 0usize;
    let mut conflict_rejected = 0usize;
    let now_secs = chrono::Utc::now().timestamp();

    for ev in stream_evs {
        let task_id = ev.payload.get("task_id").and_then(Value::as_str).unwrap_or("").to_string();
        let token = ev.payload.get("fencing_token").and_then(Value::as_u64).unwrap_or(0);
        let ev_ts = ev
            .payload
            .get("claimed_at")
            .and_then(Value::as_str)
            .and_then(parse_ts)
            .or_else(|| parse_ts(&ev.occurred_at))
            .unwrap_or(now_secs);
        let expires_at = ev.payload.get("expires_at").and_then(Value::as_i64);
        let ttl_secs = ev.payload.get("ttl_secs").and_then(Value::as_u64).unwrap_or(0);
        match ev.event_type.as_str() {
            "task_claim.claimed" => {
                if !task_id.is_empty() && token > 0 {
                    let key = (task_id, token);
                    claimed_keys.insert(key.clone());
                    active.insert(key, (ev_ts, expires_at, ttl_secs));
                }
            }
            "task_claim.renewed" => {
                if !task_id.is_empty() && token > 0 {
                    let key = (task_id, token);
                    active.insert(key, (ev_ts, expires_at, ttl_secs));
                }
            }
            "task_claim.released" => {
                if !task_id.is_empty() && token > 0 {
                    active.remove(&(task_id, token));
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
    // 避免同一 claim 冲突同时写入 task_claim 流与 hook_telemetry 时重复计数：流事件优先，hook_telemetry 作兜底
    if conflict_total == 0 {
        for r in &ht_evs {
            if outcome_in(r, &["conflict_rejected", "rejected", "blocked"]) {
                conflict_total += 1;
                conflict_rejected += 1;
            } else if outcome_in(r, &["conflict_allowed", "double_claim"]) {
                conflict_total += 1;
            }
        }
    }

    let total_claims = claimed_keys.len();
    let orphans = active
        .values()
        .filter(|&&(ev_ts, expires_at, ttl_secs)| {
            if let Some(exp) = expires_at.filter(|&e| e > 0) {
                now_secs > exp
            } else if ttl_secs > 0 {
                now_secs > ev_ts.saturating_add(ttl_secs as i64)
            } else {
                now_secs.saturating_sub(ev_ts) > UNBOUNDED_TASK_CLAIM_ORPHAN_GRACE_SECS
            }
        })
        .count();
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
        counter_value: ratio(orphans, total_claims),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "claims={}, orphans={}, conflicts_rejected={}/{}",
            total_claims, orphans, conflict_rejected, conflict_total
        ),
    }
}

