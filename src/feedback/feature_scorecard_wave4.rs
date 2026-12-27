//! Wave 4 企业级工作流特征记分卡评估器 (#15~#18)
//!
//! 精确匹配 `idempotency_guard`、`approval_binding`、`work_receipt`、`failure_taxonomy`
//! 的零 Token `hook_telemetry` 发射词表；保持 `feature_scorecard_rules.rs` 精简 (< 700L prod)。

use super::feature_scorecard_rules::{events_of_kinds, payload_str, ratio, RawScore};
use super::product_evolution::EvalInputs;

/// #15 `idempotency_guard`:
/// - `("idempotency_guard", "duplicate_block", "blocked")`
/// - `("idempotency_guard", "commit_lock", "committed")`
/// - `("idempotency_guard", "release_retryable", "failed_retryable")`
pub(super) fn eval_idempotency_guard(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["idempotency_guard"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut blocks = 0usize;
    let mut commits = 0usize;
    let mut retryable = 0usize;
    let mut false_pos = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("duplicate_block", "blocked") => blocks += 1,
            ("commit_lock", "committed") => commits += 1,
            ("release_retryable", "failed_retryable") => retryable += 1,
            (_, "false_positive" | "override" | "bypassed") => false_pos += 1,
            _ => {}
        }
    }
    let protected = commits + blocks;
    let denom = protected + false_pos;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: total,
        trigger_count: protected.max(blocks),
        primary_value: ratio(protected, denom),
        counter_value: ratio(false_pos, denom.max(1)),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "commits={commits}, blocks={blocks}, retryable={retryable}, false_pos={false_pos}"
        ),
    }
}

/// #16 `approval_binding`:
/// - `("approval_binding", "issue_bound", "issued")` / `("approval_binding", "issue_unbound", "issued")`
/// - `("approval_binding", "verify_payload", "mismatch")`
/// - `("approval_binding", "verify_agent", "mismatch")`
/// - `("approval_binding", "verify_expiry", "expired")`
/// - `("approval_binding", "verify_replay", "replayed")`
/// - `("approval_binding", "consume_verified", "ok")` / `("approval_binding", "consume_unbound", "ok")`
pub(super) fn eval_approval_binding(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["approval_binding"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut issued_bound = 0usize;
    let mut issued_unbound = 0usize;
    let mut consume_verified = 0usize;
    let mut consume_unbound = 0usize;
    let mut rejected_tamper = 0usize;
    let mut bad = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("issue_bound", "issued") => issued_bound += 1,
            ("issue_unbound", "issued") => issued_unbound += 1,
            ("consume_verified", "ok") => consume_verified += 1,
            ("consume_unbound", "ok") => consume_unbound += 1,
            ("verify_payload", "mismatch")
            | ("verify_agent", "mismatch")
            | ("verify_expiry", "expired")
            | ("verify_replay", "replayed") => rejected_tamper += 1,
            (_, "bypassed" | "tampered_allowed" | "failed" | "error") => bad += 1,
            _ => {}
        }
    }
    let good_decisions = consume_verified + rejected_tamper;
    let decisions_total = good_decisions + bad;
    let ctr_denom = (good_decisions + consume_unbound + bad).max(1);
    let primary_value = if decisions_total > 0 {
        ratio(good_decisions, decisions_total)
    } else if issued_bound + issued_unbound > 0 {
        ratio(issued_bound, issued_bound + issued_unbound)
    } else {
        None
    };
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: total,
        trigger_count: decisions_total.max(total),
        primary_value,
        counter_value: ratio(bad + consume_unbound, ctr_denom),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "issued_bound={issued_bound}, issued_unbound={issued_unbound}, verified={consume_verified}, rejected={rejected_tamper}, unbound_ok={consume_unbound}, bad={bad}"
        ),
    }
}

/// #17 `work_receipt`:
/// - `("work_receipt", "generate", "generated")`
/// - `("work_receipt", "verify", "verified" | "tampered")`
pub(super) fn eval_work_receipt(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["work_receipt"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut generated = 0usize;
    let mut verified = 0usize;
    let mut tampered = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("generate", "generated") => generated += 1,
            ("verify", "verified") => verified += 1,
            ("verify", "tampered") => tampered += 1,
            _ => {}
        }
    }
    let verify_total = verified + tampered;
    let primary_value = if verify_total > 0 {
        ratio(verified, verify_total)
    } else {
        ratio(generated, generated)
    };
    let ctr_denom = verify_total.max(generated).max(1);
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: total,
        trigger_count: total,
        primary_value,
        counter_value: ratio(tampered, ctr_denom),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!("generated={generated}, verified={verified}, tampered={tampered}"),
    }
}

/// #18 `failure_taxonomy`:
/// - `kind = "failure_taxonomy"`, `action_kind = <class_snake_case>`, `outcome = "classified"`
pub(super) fn eval_failure_taxonomy(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["failure_taxonomy"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let total = evs.len();
    let other_count = evs
        .iter()
        .filter(|r| {
            let cls = payload_str(r, "action_kind").to_ascii_lowercase();
            cls.is_empty() || cls == "other" || cls == "unknown"
        })
        .count();
    let classified = total.saturating_sub(other_count);
    RawScore {
        telemetry_events: total,
        sample_size: total,
        trigger_count: total,
        primary_value: ratio(classified, total),
        counter_value: ratio(other_count, total),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!("classified={classified}/{total}, other={other_count}/{total}"),
    }
}
