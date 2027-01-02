//! Wave 5 企业级执行治理特征记分卡评估器 (#19~#22)
//!
//! 对齐 `docs/design_doc/30-digital-employee-wave5-enterprise-execution-spec.md` §3.1：
//! - `#19 temporal_policy_guard`
//! - `#20 change_window_guard`
//! - `#21 saga_lifecycle`
//! - `#22 delegation_contract`
//!
//! 纯确定性计算，零额外 LLM Token。

use super::feature_scorecard_rules::{events_of_kinds, payload_str, ratio, RawScore};
use super::product_evolution::EvalInputs;

/// #19 `temporal_policy_guard`:
/// - `window_check` / `allow` | `denied`
/// - `attenuation_check` / `attenuated` | `escalation_blocked`
/// - `policy_eval` / `false_deny`
pub(super) fn eval_temporal_policy_guard(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["temporal_policy_guard"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut allowed = 0usize;
    let mut denied = 0usize;
    let mut attenuated = 0usize;
    let mut escalation_blocked = 0usize;
    let mut false_deny = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("window_check", "allow") => allowed += 1,
            ("window_check", "denied") => denied += 1,
            ("attenuation_check", "attenuated") => attenuated += 1,
            ("attenuation_check", "escalation_blocked") => escalation_blocked += 1,
            ("policy_eval", "false_deny") => false_deny += 1,
            _ => {}
        }
    }
    let good = allowed + denied + attenuated + escalation_blocked;
    let denom = good + false_deny;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: (denied + escalation_blocked).max(good),
        primary_value: ratio(good, denom),
        counter_value: ratio(false_deny, denom),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "allow={allowed}, denied={denied}, attenuated={attenuated}, escalation_blocked={escalation_blocked}, false_deny={false_deny}"
        ),
    }
}

/// #20 `change_window_guard`:
/// - `freeze_check` / `blocked` | `allowed`
/// - `hitl_enqueue` / `queued`
/// - `hitl_resolve` / `approved` | `rejected` | `expired`
/// - `bypass_attempt` / `denied`
pub(super) fn eval_change_window_guard(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["change_window_guard"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut blocked = 0usize;
    let mut allowed = 0usize;
    let mut queued = 0usize;
    let mut resolved = 0usize;
    let mut bypass_denied = 0usize;
    let mut bypass_allowed = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("freeze_check", "blocked") => blocked += 1,
            ("freeze_check", "allowed") => allowed += 1,
            ("hitl_enqueue", "queued") => queued += 1,
            ("hitl_resolve", "approved" | "rejected" | "expired") => resolved += 1,
            ("bypass_attempt", "denied") => bypass_denied += 1,
            ("bypass_attempt", "allowed" | "bypassed") => bypass_allowed += 1,
            _ => {}
        }
    }
    let compliant = blocked + allowed + resolved + bypass_denied;
    let denom = compliant + bypass_allowed;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: (blocked + queued + bypass_denied).max(total),
        primary_value: ratio(compliant, denom),
        counter_value: ratio(bypass_allowed, denom),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "blocked={blocked}, allowed={allowed}, queued={queued}, resolved={resolved}, bypass_denied={bypass_denied}, bypass_allowed={bypass_allowed}"
        ),
    }
}

/// #21 `saga_lifecycle`:
/// - `saga_begin` / `opened`
/// - `savepoint_push` / `recorded`
/// - `saga_commit` / `committed`
/// - `compensate_step` / `ok` | `failed`
/// - `saga_close` / `compensated` | `aborted`
pub(super) fn eval_saga_lifecycle(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["saga_lifecycle"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut opened = 0usize;
    let mut savepoints = 0usize;
    let mut committed = 0usize;
    let mut comp_ok = 0usize;
    let mut comp_failed = 0usize;
    let mut closed_compensated = 0usize;
    let mut closed_aborted = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("saga_begin", "opened") => opened += 1,
            ("savepoint_push", "recorded") => savepoints += 1,
            ("saga_commit", "committed") => committed += 1,
            ("compensate_step", "ok") => comp_ok += 1,
            ("compensate_step", "failed") => comp_failed += 1,
            ("saga_close", "compensated") => closed_compensated += 1,
            ("saga_close", "aborted") => closed_aborted += 1,
            _ => {}
        }
    }
    let good = committed + comp_ok + closed_compensated;
    let bad = comp_failed + closed_aborted;
    let denom = good + bad;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: (opened + savepoints).max(total),
        primary_value: if denom > 0 { ratio(good, denom) } else { None },
        counter_value: if denom > 0 { ratio(bad, denom) } else { None },
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "opened={opened}, savepoints={savepoints}, committed={committed}, comp_ok={comp_ok}, comp_failed={comp_failed}, compensated={closed_compensated}, aborted={closed_aborted}"
        ),
    }
}

/// #22 `delegation_contract`:
/// - `delegate_issue` / `issued`
/// - `delegate_accept` / `accepted`
/// - `fencing_check` / `ok` | `stale_rejected`
/// - `scope_check` / `scope_denied`
/// - `delegate_close` / `completed` | `expired`
pub(super) fn eval_delegation_contract(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["delegation_contract"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut issued = 0usize;
    let mut accepted = 0usize;
    let mut fence_ok = 0usize;
    let mut stale_rejected = 0usize;
    let mut scope_denied = 0usize;
    let mut completed = 0usize;
    let mut expired = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("delegate_issue", "issued") => issued += 1,
            ("delegate_accept", "accepted") => accepted += 1,
            ("fencing_check", "ok") => fence_ok += 1,
            ("fencing_check", "stale_rejected") => stale_rejected += 1,
            ("scope_check", "scope_denied") => scope_denied += 1,
            ("delegate_close", "completed") => completed += 1,
            ("delegate_close", "expired") => expired += 1,
            _ => {}
        }
    }
    let guarded = fence_ok + stale_rejected + scope_denied + completed;
    let denom = guarded + expired;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: (issued + stale_rejected + scope_denied).max(total),
        primary_value: if denom > 0 {
            ratio(guarded, denom)
        } else {
            None
        },
        counter_value: if denom > 0 {
            ratio(expired, denom)
        } else {
            None
        },
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "issued={issued}, accepted={accepted}, fence_ok={fence_ok}, stale_rejected={stale_rejected}, scope_denied={scope_denied}, completed={completed}, expired={expired}"
        ),
    }
}

/// #23 `fde_role_pack`:
/// - `role_ingest` / `ok`
/// - `role_switch` / `ok`
/// - `role_exam` / `pass` | `fail` | `redline_breach`
/// - `role_recall` / `hit` | `superseded_filtered` | `miss`
/// - `role_gap` / `recorded`
pub(super) fn eval_fde_role_pack(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["fde_role_pack"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut ingest_ok = 0usize;
    let mut switch_ok = 0usize;
    let mut exam_pass = 0usize;
    let mut exam_fail = 0usize;
    let mut exam_redline_breach = 0usize;
    let mut recall_hit = 0usize;
    let mut recall_superseded_filtered = 0usize;
    let mut recall_miss = 0usize;
    let mut doctor_ok = 0usize;
    let mut doctor_bad = 0usize;
    let mut gaps_recorded = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("role_ingest", "ok") => ingest_ok += 1,
            ("role_switch", "ok") => switch_ok += 1,
            ("role_exam", "pass") => exam_pass += 1,
            ("role_exam", "fail") => exam_fail += 1,
            ("role_exam", "redline_breach") => exam_redline_breach += 1,
            ("role_recall", "hit") => recall_hit += 1,
            ("role_recall", "superseded_filtered") => recall_superseded_filtered += 1,
            ("role_recall", "miss") => recall_miss += 1,
            ("role_doctor", "ok") => doctor_ok += 1,
            ("role_doctor", "blocked" | "error" | "fail" | "failed") => doctor_bad += 1,
            ("role_gap", "recorded") => gaps_recorded += 1,
            _ => {}
        }
    }
    let good = exam_pass + recall_hit + recall_superseded_filtered + doctor_ok;
    let bad = exam_fail + exam_redline_breach + recall_miss + doctor_bad;
    let denom = good + bad;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: (exam_pass + exam_fail + exam_redline_breach + recall_hit + recall_superseded_filtered + recall_miss + doctor_ok + doctor_bad + gaps_recorded).max(total),
        primary_value: if denom > 0 { ratio(good, denom) } else { None },
        counter_value: if denom > 0 { ratio(bad, denom) } else { None },
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "ingest_ok={ingest_ok}, switch_ok={switch_ok}, exam_pass={exam_pass}, exam_fail={exam_fail}, redline_breach={exam_redline_breach}, recall_hit={recall_hit}, superseded_filtered={recall_superseded_filtered}, recall_miss={recall_miss}, doctor_ok={doctor_ok}, doctor_bad={doctor_bad}, gaps={gaps_recorded}"
        ),
    }
}

/// #24 `digital_employee_ops`:
/// 数字员工身份建档、换脑/轮岗、OKR 评估、日报/周报合规与 RFC 40 高管/HR/自复盘遥测评分。
pub(super) fn eval_digital_employee_ops(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(
        &inputs.hook_telemetry_events,
        &[
            "digital_employee_ops",
            "emp_exec_brief",
            "emp_hr_pip",
            "emp_self_retro",
            "emp_commitment_followup",
        ],
    );
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut good = 0usize;
    let mut bad = 0usize;
    let mut registered = 0usize;
    let mut reports_saved = 0usize;
    let mut vetoes = 0usize;
    let mut contract_rejected = 0usize;
    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("register", "registered") => {
                good += 1;
                registered += 1;
            }
            ("bind_brain", "changed")
            | ("switch_role", "switched")
            | ("lifecycle", "probation" | "active")
            | ("bind_alias", "bound")
            | ("okr_set", "saved")
            | ("okr_checkin", "recorded")
            | ("okr_eval", "exceeding" | "on_track" | "needs_attention")
            | ("summary", "ok")
            | ("self_retro_commit", "verified")
            | ("commitment_followup", "improved" | "flat")
            | ("closed_passed", "closed_passed") => good += 1,
            ("report_save", "daily" | "weekly") => {
                good += 1;
                reports_saved += 1;
            }
            ("hitl_propose", "queued") | ("report_sweep", "daily" | "weekly") => {
                good += 1;
            }
            ("okr_set", "rejected_no_counter") => {
                bad += 1;
                contract_rejected += 1;
            }
            ("okr_veto", "triggered") => {
                bad += 1;
                vetoes += 1;
            }
            ("lifecycle", "pip_restricted")
            | ("okr_eval", "at_risk_red")
            | ("self_retro_commit", "unverified_claims")
            | ("commitment_followup", "regressed")
            | ("created", "created")
            | ("closed_extended", "closed_extended")
            | ("closed_retired", "closed_retired") => bad += 1,
            _ => {}
        }
    }
    let denom = good + bad;
    let total = evs.len();
    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: total,
        primary_value: if denom > 0 { ratio(good, denom) } else { None },
        counter_value: if denom > 0 { ratio(bad, denom) } else { None },
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "good={good}, bad={bad}, registered={registered}, reports_saved={reports_saved}, vetoes={vetoes}, contract_rejected={contract_rejected}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::{HookTelemetrySummary, HOOK_TELEMETRY_STREAM};
    use crate::storage::models::EffectivenessSummary;
    use agent_body_sdk::{KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
    use chrono::Utc;

    fn mk_ev(kind: &str, action_kind: &str, outcome: &str) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("ht-w5-{}", uuid::Uuid::new_v4().simple()),
            stream: HOOK_TELEMETRY_STREAM.into(),
            event_type: format!("hook.telemetry.{kind}"),
            source_ext: "test".into(),
            entity_id: Some("body".into()),
            occurred_at: Utc::now().to_rfc3339(),
            payload: serde_json::json!({
                "kind": kind,
                "action_kind": action_kind,
                "outcome": outcome,
                "detail": "test",
            }),
            evidence_sha256: "0".into(),
            action: None,
        }
    }

    fn empty_inputs() -> EvalInputs {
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
    fn wave5_evaluators_compute_expected_ratios() {
        let mut inputs = empty_inputs();
        inputs.hook_telemetry_events.push(mk_ev("temporal_policy_guard", "window_check", "allow"));
        inputs.hook_telemetry_events.push(mk_ev("temporal_policy_guard", "attenuation_check", "escalation_blocked"));
        let tp = eval_temporal_policy_guard(&inputs);
        assert_eq!(tp.primary_value, Some(1.0));
        assert_eq!(tp.counter_value, Some(0.0));

        inputs.hook_telemetry_events.push(mk_ev("change_window_guard", "freeze_check", "blocked"));
        inputs.hook_telemetry_events.push(mk_ev("change_window_guard", "hitl_resolve", "approved"));
        let cw = eval_change_window_guard(&inputs);
        assert_eq!(cw.primary_value, Some(1.0));
        assert_eq!(cw.counter_value, Some(0.0));

        inputs.hook_telemetry_events.push(mk_ev("saga_lifecycle", "compensate_step", "ok"));
        inputs.hook_telemetry_events.push(mk_ev("saga_lifecycle", "saga_close", "compensated"));
        let sg = eval_saga_lifecycle(&inputs);
        assert_eq!(sg.primary_value, Some(1.0));
        assert_eq!(sg.counter_value, Some(0.0));

        inputs.hook_telemetry_events.push(mk_ev("delegation_contract", "fencing_check", "stale_rejected"));
        inputs.hook_telemetry_events.push(mk_ev("delegation_contract", "delegate_close", "completed"));
        let dl = eval_delegation_contract(&inputs);
        assert_eq!(dl.primary_value, Some(1.0));
        assert_eq!(dl.counter_value, Some(0.0));

        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_ingest", "ok"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_exam", "pass"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_recall", "hit"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_recall", "superseded_filtered"));
        let fde = eval_fde_role_pack(&inputs);
        assert_eq!(fde.primary_value, Some(1.0));
        assert_eq!(fde.counter_value, Some(0.0));

        inputs.hook_telemetry_events.push(mk_ev("digital_employee_ops", "register", "registered"));
        inputs.hook_telemetry_events.push(mk_ev("digital_employee_ops", "report_save", "weekly"));
        inputs.hook_telemetry_events.push(mk_ev("digital_employee_ops", "okr_set", "saved"));
        inputs.hook_telemetry_events.push(mk_ev("digital_employee_ops", "hitl_propose", "queued"));
        inputs.hook_telemetry_events.push(mk_ev("digital_employee_ops", "report_sweep", "daily"));
        inputs.hook_telemetry_events.push(mk_ev("digital_employee_ops", "okr_veto", "triggered"));
        let de = eval_digital_employee_ops(&inputs);
        assert!((de.primary_value.unwrap_or(0.0) - (5.0 / 6.0)).abs() < 1e-6);
        assert!((de.counter_value.unwrap_or(0.0) - (1.0 / 6.0)).abs() < 1e-6);

        // Wave 12: RFC 40 emitter-evaluator parity
        let mut rfc40 = empty_inputs();
        rfc40.hook_telemetry_events.push(mk_ev("emp_exec_brief", "summary", "ok"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_self_retro", "self_retro_commit", "verified"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_self_retro", "self_retro_commit", "unverified_claims"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_commitment_followup", "commitment_followup", "improved"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_commitment_followup", "commitment_followup", "flat"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_commitment_followup", "commitment_followup", "regressed"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_commitment_followup", "commitment_followup", "pending_data"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_hr_pip", "closed_passed", "closed_passed"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_hr_pip", "created", "created"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_hr_pip", "closed_extended", "closed_extended"));
        rfc40.hook_telemetry_events.push(mk_ev("emp_hr_pip", "closed_retired", "closed_retired"));
        let rfc40_score = eval_digital_employee_ops(&rfc40);
        // good=5 (summary/ok, verified, improved, flat, closed_passed), bad=5 (unverified_claims, regressed, created, closed_extended, closed_retired), pending_data neutral
        assert_eq!(rfc40_score.sample_size, 10, "rationale={}", rfc40_score.rationale);
        assert_eq!(rfc40_score.primary_value, Some(0.5), "rationale={}", rfc40_score.rationale);
        assert_eq!(rfc40_score.counter_value, Some(0.5), "rationale={}", rfc40_score.rationale);
    }

    #[test]
    fn wave19_delegation_contract_uses_total_denom_not_guarded() {
        let mut high_exp = empty_inputs();
        high_exp.hook_telemetry_events.push(mk_ev("delegation_contract", "delegate_close", "completed"));
        for _ in 0..9 {
            high_exp.hook_telemetry_events.push(mk_ev("delegation_contract", "delegate_close", "expired"));
        }
        let s1 = eval_delegation_contract(&high_exp);
        assert!((s1.primary_value.unwrap_or(-1.0) - 0.1).abs() < 1e-6, "got {:?}", s1.primary_value);
        assert!((s1.counter_value.unwrap_or(-1.0) - 0.9).abs() < 1e-6, "got {:?}", s1.counter_value);

        let mut all_exp = empty_inputs();
        for _ in 0..5 {
            all_exp.hook_telemetry_events.push(mk_ev("delegation_contract", "delegate_close", "expired"));
        }
        let s2 = eval_delegation_contract(&all_exp);
        assert_eq!(s2.primary_value, Some(0.0));
        assert_eq!(s2.counter_value, Some(1.0));

        let mut all_ok = empty_inputs();
        for _ in 0..4 {
            all_ok.hook_telemetry_events.push(mk_ev("delegation_contract", "fencing_check", "ok"));
        }
        let s3 = eval_delegation_contract(&all_ok);
        assert_eq!(s3.primary_value, Some(1.0));
        assert_eq!(s3.counter_value, Some(0.0));
    }

    #[test]
    fn wave20_fde_role_pack_counts_role_doctor_and_aligns_sample_size() {
        let mut inputs = empty_inputs();
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_ingest", "ok"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_switch", "ok"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_exam", "pass"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_doctor", "ok"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_doctor", "error"));
        inputs.hook_telemetry_events.push(mk_ev("fde_role_pack", "role_doctor", "blocked"));
        let s = eval_fde_role_pack(&inputs);
        assert_eq!(s.telemetry_events, 6);
        assert_eq!(s.sample_size, 4, "rationale={}", s.rationale);
        assert!((s.primary_value.unwrap_or(-1.0) - 0.5).abs() < 1e-6);
        assert!((s.counter_value.unwrap_or(-1.0) - 0.5).abs() < 1e-6);
        assert!(s.rationale.contains("doctor_ok=1") && s.rationale.contains("doctor_bad=2"));
    }

    #[test]
    fn wave20_saga_and_delegation_setup_only_never_harmful() {
        use crate::feedback::feature_scorecard::FeatureVerdict;
        use crate::feedback::feature_scorecard_rules::evaluate_feature_scorecards;

        let mut inputs = empty_inputs();
        for _ in 0..15 {
            inputs.hook_telemetry_events.push(mk_ev("saga_lifecycle", "saga_begin", "opened"));
            inputs.hook_telemetry_events.push(mk_ev("delegation_contract", "delegate_issue", "issued"));
        }
        let cards = evaluate_feature_scorecards(&inputs);
        for id in ["saga_lifecycle", "delegation_contract"] {
            let c = cards.iter().find(|c| c.id == id).expect(id);
            assert_eq!(c.sample_size, 0, "{id}");
            assert_eq!(c.primary_value, None, "{id}");
            assert_eq!(c.verdict, FeatureVerdict::InsufficientData, "{id}");
        }
    }
}
