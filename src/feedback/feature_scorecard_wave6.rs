//! Wave 6 反射总线与交接班链路特征记分卡评估器 (#25~#26)
//!
//! - `#25 reflex_activation_bus` (`n_min=20, max_avg_inj=80`)
//! - `#26 shift_handover_chain` (`n_min=10, max_avg_inj=0`)
//!
//! 纯确定性计算，零额外 LLM Token，禁止任何 panic 解包调用。

use super::feature_scorecard_rules::{events_of_kinds, payload_str, ratio, RawScore};
use super::product_evolution::EvalInputs;
use crate::hooks::token_audit_helpers::estimate_tokens;

/// 从 `detail` 字符串中提取 `inj_bytes=<u64>`（支持 `;` 或空白分隔）
pub(super) fn extract_inj_bytes(detail: &str) -> u64 {
    for part in detail.split(|c: char| c.is_whitespace() || c == ';' || c == ',') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix("inj_bytes=") {
            if let Ok(n) = val.parse::<u64>() {
                return n;
            }
        }
    }
    0
}

/// #25 `reflex_activation_bus`:
/// 统计 `fast_path` / `allow` / `warn` / `block` / `degrade`，计算放行/告警/阻断比例与平均注入 Token（保持 `+0` 放行）。
pub(super) fn eval_reflex_activation_bus(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["reflex_activation_bus"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut fast_path = 0usize;
    let mut allow = 0usize;
    let mut warn = 0usize;
    let mut block = 0usize;
    let mut degrade = 0usize;
    let mut total_inj_bytes = 0u64;
    let mut total_inj_tokens = 0i64;

    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        let detail = payload_str(r, "detail");
        let inj_b = extract_inj_bytes(detail);
        total_inj_bytes = total_inj_bytes.saturating_add(inj_b);

        if out == "fast_path" || act == "fast_path" {
            fast_path += 1;
        } else if out == "degrade" || out == "degraded" || act == "degrade" {
            degrade += 1;
        } else if out == "block" || out == "blocked" || out == "deny" || out == "denied" {
            block += 1;
        } else if out == "warn" || out == "warned" || out == "ask" {
            warn += 1;
        } else if out == "allow" || out == "allowed" || out == "ok" || out == "pass" {
            allow += 1;
        }

        if inj_b > 0 {
            total_inj_tokens = total_inj_tokens.saturating_add(estimate_tokens(inj_b) as i64);
        }
    }

    let total = evs.len();
    let healthy = fast_path + allow + warn + block;
    let zero_overhead_allow = fast_path + allow;
    let denom = healthy + degrade;
    let trigger_count = total;
    let avg_inj = if trigger_count > 0 {
        total_inj_tokens as f64 / trigger_count as f64
    } else {
        0.0
    };
    let fast_allow_pct = ratio(zero_overhead_allow, total).unwrap_or(0.0) * 100.0;
    let block_pct = ratio(block, total).unwrap_or(0.0) * 100.0;
    let warn_pct = ratio(warn, total).unwrap_or(0.0) * 100.0;

    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count,
        primary_value: ratio(healthy, denom),
        counter_value: ratio(degrade, denom),
        saved_tokens: 0,
        injected_tokens: total_inj_tokens,
        rationale: format!(
            "fast_path={fast_path}, allow={allow}, warn={warn} ({warn_pct:.1}%), block={block} ({block_pct:.1}%), degrade={degrade}, zero_overhead_allow={fast_allow_pct:.1}%, inj_bytes={total_inj_bytes}, avg_inj_tok={avg_inj:.1}"
        ),
    }
}

/// #26 `shift_handover_chain`:
/// 统计 `card` / `dispatch` / `complete` / `reject_stale` / `receipt_auto_verify` / `receipt_tamper`。
pub(super) fn eval_shift_handover_chain(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["shift_handover_chain"]);
    if evs.is_empty() {
        return RawScore::default();
    }
    let mut card = 0usize;
    let mut dispatch = 0usize;
    let mut complete = 0usize;
    let mut reject_stale = 0usize;
    let mut receipt_auto_verify = 0usize;
    let mut receipt_tamper = 0usize;
    let mut other_bad = 0usize;

    for r in &evs {
        let act = payload_str(r, "action_kind").to_ascii_lowercase();
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        match (act.as_str(), out.as_str()) {
            ("receipt_tamper", _) | (_, "receipt_tamper" | "tampered") => {
                receipt_tamper += 1;
            }
            ("reject_stale", _) | (_, "reject_stale" | "stale_rejected") => {
                reject_stale += 1;
            }
            (_, "failed" | "error" | "denied" | "mismatch") => {
                other_bad += 1;
            }
            ("card", "ok" | "created" | "card" | "pass")
            | ("handover_card", "created" | "ok")
            | (_, "card") => {
                card += 1;
            }
            ("dispatch", "ok" | "dispatched" | "pass")
            | ("shift_dispatch", "ok")
            | (_, "dispatched") => {
                dispatch += 1;
            }
            ("complete", "ok" | "completed" | "pass")
            | ("shift_complete", "ok")
            | (_, "completed") => {
                complete += 1;
            }
            ("receipt_auto_verify", "ok" | "verified" | "pass" | "receipt_auto_verify")
            | (_, "receipt_auto_verify" | "verified") => {
                receipt_auto_verify += 1;
            }
            _ => {}
        }
    }

    let total = evs.len();
    let good = card + dispatch + complete + receipt_auto_verify;
    let bad = reject_stale + receipt_tamper + other_bad;
    let denom = good + bad;

    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: total,
        primary_value: ratio(good, denom),
        counter_value: ratio(bad, denom),
        saved_tokens: 0,
        injected_tokens: 0,
        rationale: format!(
            "card={card}, dispatch={dispatch}, complete={complete}, reject_stale={reject_stale}, receipt_auto_verify={receipt_auto_verify}, receipt_tamper={receipt_tamper}, other_bad={other_bad}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::KernelEventRecord;
    use serde_json::json;

    fn mk_telem(kind: &str, action_kind: &str, outcome: &str, detail: &str) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("ev-{kind}-{action_kind}-{outcome}"),
            stream: "hook_telemetry".to_string(),
            event_type: "feature_event".to_string(),
            source_ext: "hooks".to_string(),
            entity_id: Some("test".to_string()),
            occurred_at: "2026-12-31T00:00:00Z".to_string(),
            payload: json!({
                "kind": kind,
                "action_kind": action_kind,
                "outcome": outcome,
                "detail": detail,
            }),
            evidence_sha256: "0".repeat(64),
            action: None,
        }
    }

    fn empty_inputs() -> EvalInputs {
        EvalInputs {
            window: "30d".to_string(),
            audit_events: Vec::new(),
            eff: Default::default(),
            hook_telemetry: Default::default(),
            hook_telemetry_events: Vec::new(),
            task_claim_events: Vec::new(),
            coordination_events: Vec::new(),
            audit_kernel_events: Vec::new(),
            coordination_locks: Vec::new(),
            injections: Vec::new(),
            checkpoints: Vec::new(),
            memories: Vec::new(),
            benchmark_runs: Vec::new(),
            homeostasis_score: 0.0,
            anti_entropy_score: None,
            ledger: None,
        }
    }

    #[test]
    fn test_extract_inj_bytes() {
        assert_eq!(extract_inj_bytes("sid=s1;inj_bytes=120;rule=r1"), 120);
        assert_eq!(extract_inj_bytes("inj_bytes=0"), 0);
        assert_eq!(extract_inj_bytes("no_field_here"), 0);
    }

    #[test]
    fn test_eval_reflex_activation_bus_empty_and_mixed() {
        let mut inputs = empty_inputs();
        assert_eq!(eval_reflex_activation_bus(&inputs).telemetry_events, 0);

        for _ in 0..14 {
            inputs.hook_telemetry_events.push(mk_telem(
                "reflex_activation_bus",
                "route",
                "fast_path",
                "sid=s1;inj_bytes=0",
            ));
        }
        for _ in 0..3 {
            inputs.hook_telemetry_events.push(mk_telem(
                "reflex_activation_bus",
                "route",
                "allow",
                "inj_bytes=0",
            ));
        }
        inputs.hook_telemetry_events.push(mk_telem(
            "reflex_activation_bus",
            "route",
            "warn",
            "inj_bytes=120",
        ));
        inputs.hook_telemetry_events.push(mk_telem(
            "reflex_activation_bus",
            "route",
            "block",
            "inj_bytes=160",
        ));
        inputs.hook_telemetry_events.push(mk_telem(
            "reflex_activation_bus",
            "route",
            "degrade",
            "inj_bytes=0",
        ));

        let score = eval_reflex_activation_bus(&inputs);
        assert_eq!(score.telemetry_events, 20);
        assert_eq!(score.sample_size, 20);
        assert_eq!(score.trigger_count, 20);
        assert!((score.primary_value.unwrap_or(0.0) - 0.95).abs() < 1e-6);
        assert!((score.counter_value.unwrap_or(0.0) - 0.05).abs() < 1e-6);
        assert!(score.injected_tokens > 0);
        assert!(score.rationale.contains("fast_path=14"));
        assert!(score.rationale.contains("allow=3"));
        assert!(score.rationale.contains("warn=1"));
        assert!(score.rationale.contains("block=1"));
        assert!(score.rationale.contains("degrade=1"));
    }

    #[test]
    fn test_eval_shift_handover_chain_empty_and_mixed() {
        let mut inputs = empty_inputs();
        assert_eq!(eval_shift_handover_chain(&inputs).telemetry_events, 0);

        inputs.hook_telemetry_events = vec![
            mk_telem("shift_handover_chain", "card", "ok", "sid=s1"),
            mk_telem("shift_handover_chain", "card", "ok", "sid=s2"),
            mk_telem("shift_handover_chain", "dispatch", "ok", "sid=s1"),
            mk_telem("shift_handover_chain", "dispatch", "ok", "sid=s2"),
            mk_telem("shift_handover_chain", "complete", "ok", "sid=s1"),
            mk_telem("shift_handover_chain", "complete", "ok", "sid=s2"),
            mk_telem("shift_handover_chain", "receipt_auto_verify", "verified", "sid=s1"),
            mk_telem("shift_handover_chain", "receipt_auto_verify", "verified", "sid=s2"),
            mk_telem("shift_handover_chain", "receipt_auto_verify", "verified", "sid=s3"),
            mk_telem("shift_handover_chain", "reject_stale", "stale_rejected", "sid=s4"),
        ];

        let score = eval_shift_handover_chain(&inputs);
        assert_eq!(score.telemetry_events, 10);
        assert_eq!(score.sample_size, 10);
        assert!((score.primary_value.unwrap_or(0.0) - 0.90).abs() < 1e-6);
        assert!((score.counter_value.unwrap_or(0.0) - 0.10).abs() < 1e-6);
        assert_eq!(score.injected_tokens, 0);
        assert!(score.rationale.contains("card=2"));
        assert!(score.rationale.contains("dispatch=2"));
        assert!(score.rationale.contains("complete=2"));
        assert!(score.rationale.contains("reject_stale=1"));
        assert!(score.rationale.contains("receipt_auto_verify=3"));
        assert!(score.rationale.contains("receipt_tamper=0"));
    }

    #[test]
    fn wave20_shift_handover_chain_does_not_swallow_failed_outcomes() {
        let mut inputs = empty_inputs();
        inputs.hook_telemetry_events = vec![
            mk_telem("shift_handover_chain", "receipt_auto_verify", "tampered", "sid=s1"),
            mk_telem("shift_handover_chain", "complete", "failed", "sid=s2"),
            mk_telem("shift_handover_chain", "card", "ok", "sid=s3"),
            mk_telem("shift_handover_chain", "unknown_noise", "info", "sid=s4"),
        ];
        let s = eval_shift_handover_chain(&inputs);
        assert_eq!(s.telemetry_events, 4);
        assert_eq!(s.sample_size, 3, "rationale={}", s.rationale);
        assert!((s.primary_value.unwrap_or(-1.0) - (1.0 / 3.0)).abs() < 1e-4);
        assert!((s.counter_value.unwrap_or(-1.0) - (2.0 / 3.0)).abs() < 1e-4);
        assert!(s.rationale.contains("receipt_tamper=1"));
        assert!(s.rationale.contains("other_bad=1"));
        assert!(s.rationale.contains("complete=0"));
    }
}
