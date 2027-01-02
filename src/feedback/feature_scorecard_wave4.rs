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
        sample_size: denom,
        trigger_count: protected.max(blocks),
        primary_value: ratio(protected, denom),
        counter_value: ratio(false_pos, denom),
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
    let decisions_total = good_decisions + consume_unbound + bad;
    let primary_value = ratio(good_decisions, decisions_total);
    let counter_value = ratio(bad + consume_unbound, decisions_total);
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: decisions_total,
        trigger_count: decisions_total.max(issued_bound + issued_unbound),
        primary_value,
        counter_value,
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
        None
    };
    let counter_value = if verify_total > 0 {
        ratio(tampered, verify_total)
    } else {
        None
    };
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: verify_total,
        trigger_count: total,
        primary_value,
        counter_value,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::feature_scorecard::FeatureVerdict;
    use crate::feedback::feature_scorecard_rules::evaluate_feature_scorecards;
    use crate::hooks::telemetry_sink::{HookTelemetrySummary, HOOK_TELEMETRY_STREAM};
    use crate::storage::models::EffectivenessSummary;
    use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
    use chrono::Utc;

    fn mk_wr_event(action_kind: &str, outcome: &str) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("ht-wr-{}", uuid::Uuid::new_v4().simple()),
            stream: HOOK_TELEMETRY_STREAM.into(),
            event_type: "hook.telemetry.work_receipt".into(),
            source_ext: "test".into(),
            entity_id: Some("body".into()),
            occurred_at: Utc::now().to_rfc3339(),
            payload: serde_json::json!({
                "kind": "work_receipt",
                "brain_client": "antigravity",
                "tool_name": "body",
                "action_kind": action_kind,
                "raw_bytes": 0,
                "out_bytes": 0,
                "saved_bytes": 0,
                "est_tokens_saved": 0,
                "exit_code": 0,
                "outcome": outcome,
                "detail": "r",
            }),
            evidence_sha256: "0".into(),
            action: None,
        }
    }

    #[test]
    fn work_receipt_without_verifications_never_claims_proven() {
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
            homeostasis_score: 100.0,
            anti_entropy_score: None,
            ledger: None,
        };
        for _ in 0..15 {
            inputs.hook_telemetry_events.push(mk_wr_event("generate", "generated"));
        }
        let raw = eval_work_receipt(&inputs);
        assert_eq!(raw.telemetry_events, 15);
        assert_eq!(raw.sample_size, 0);
        assert_eq!(raw.primary_value, None);
        assert_eq!(raw.counter_value, None);
        assert_eq!(raw.rationale, "generated=15, verified=0, tampered=0");

        let cards = evaluate_feature_scorecards(&inputs);
        let card = cards.iter().find(|c| c.id == "work_receipt").expect("work_receipt card");
        assert_ne!(card.verdict, FeatureVerdict::Proven);
        assert_eq!(card.primary_value, None);
    }

    fn mk_kind_event(kind: &str, action_kind: &str, outcome: &str) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("ht-{kind}-{}", uuid::Uuid::new_v4().simple()),
            stream: HOOK_TELEMETRY_STREAM.into(),
            event_type: format!("hook.telemetry.{kind}"),
            source_ext: "test".into(),
            entity_id: Some("body".into()),
            occurred_at: Utc::now().to_rfc3339(),
            payload: serde_json::json!({
                "kind": kind,
                "brain_client": "antigravity",
                "tool_name": "body",
                "action_kind": action_kind,
                "raw_bytes": 0,
                "out_bytes": 0,
                "saved_bytes": 0,
                "est_tokens_saved": 0,
                "exit_code": 0,
                "outcome": outcome,
                "detail": "r",
            }),
            evidence_sha256: "0".into(),
            action: None,
        }
    }

    fn empty_w4_inputs() -> EvalInputs {
        EvalInputs {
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
            homeostasis_score: 100.0,
            anti_entropy_score: None,
            ledger: None,
        }
    }

    #[test]
    fn wave20_approval_binding_penalizes_consume_unbound_in_primary_and_blocks_issue_only_proven() {
        let mut mixed = empty_w4_inputs();
        mixed.hook_telemetry_events.push(mk_kind_event("approval_binding", "consume_verified", "ok"));
        for _ in 0..9 {
            mixed.hook_telemetry_events.push(mk_kind_event("approval_binding", "consume_unbound", "ok"));
        }
        let s = eval_approval_binding(&mixed);
        assert_eq!(s.sample_size, 10);
        assert!((s.primary_value.unwrap_or(-1.0) - 0.1).abs() < 1e-6);
        assert!((s.counter_value.unwrap_or(-1.0) - 0.9).abs() < 1e-6);

        let mut issue_only = empty_w4_inputs();
        for _ in 0..15 {
            issue_only.hook_telemetry_events.push(mk_kind_event("approval_binding", "issue_bound", "issued"));
        }
        let s2 = eval_approval_binding(&issue_only);
        assert_eq!(s2.sample_size, 0);
        assert_eq!(s2.primary_value, None);
        assert_eq!(s2.counter_value, None);
        let cards = evaluate_feature_scorecards(&issue_only);
        let card = cards.iter().find(|c| c.id == "approval_binding").expect("approval_binding");
        assert_ne!(card.verdict, FeatureVerdict::Proven);
    }

    #[test]
    fn wave20_idempotency_guard_excludes_retryable_from_sample_size() {
        let mut inputs = empty_w4_inputs();
        inputs.hook_telemetry_events.push(mk_kind_event("idempotency_guard", "commit_lock", "committed"));
        for _ in 0..15 {
            inputs.hook_telemetry_events.push(mk_kind_event("idempotency_guard", "release_retryable", "failed_retryable"));
        }
        let s = eval_idempotency_guard(&inputs);
        assert_eq!(s.telemetry_events, 16);
        assert_eq!(s.sample_size, 1);
        assert_eq!(s.primary_value, Some(1.0));
        assert_eq!(s.counter_value, Some(0.0));

        let mut retry_only = empty_w4_inputs();
        for _ in 0..12 {
            retry_only.hook_telemetry_events.push(mk_kind_event("idempotency_guard", "release_retryable", "failed_retryable"));
        }
        let s2 = eval_idempotency_guard(&retry_only);
        assert_eq!(s2.sample_size, 0);
        assert_eq!(s2.primary_value, None);
        assert_eq!(s2.counter_value, None);
    }
}
