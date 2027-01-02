//! Wave 7 意识觉醒与自动逆熵特征记分卡评估器 (#27)
//!
//! - `#27 consciousness_negentropy` (`n_min=6, max_avg_inj=80`)
//!
//! 纯确定性聚合 `hook_telemetry(kind="consciousness_negentropy")`，零额外 LLM Token，禁止 panic 解包。

use super::feature_scorecard_rules::{events_of_kinds, payload_str, ratio, RawScore};
use super::product_evolution::EvalInputs;
use crate::hooks::token_audit_helpers::estimate_tokens;

fn extract_u64_kv(detail: &str, key: &str) -> u64 {
    for part in detail.split(|c: char| c.is_whitespace() || c == ';' || c == ',') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix(key) {
            if let Some(val) = rest.strip_prefix('=') {
                if let Ok(n) = val.parse::<u64>() {
                    return n;
                }
            }
        }
    }
    0
}

/// #27 `consciousness_negentropy`:
/// 统计 `resting` / `tier0_resolved` / `ignited` / `delivered` / `settled` /
/// `cooldown_suppressed` vs `rumination_quarantined` / `injection_blocked` / `driver_error`。
pub(super) fn eval_consciousness_negentropy(inputs: &EvalInputs) -> RawScore {
    let evs = events_of_kinds(&inputs.hook_telemetry_events, &["consciousness_negentropy"]);
    if evs.is_empty() {
        return RawScore::default();
    }

    let mut healthy = 0usize;
    let mut rumination_or_bad = 0usize;
    let mut crystals = 0usize;
    let mut ignitions = 0usize;
    let mut deliveries = 0usize;
    let mut tier0 = 0usize;
    let mut hyp_confirmed = 0usize;
    let mut hyp_falsified = 0usize;
    let mut total_inj_bytes = 0u64;
    let mut total_inj_tokens = 0i64;

    for r in &evs {
        let out = payload_str(r, "outcome").to_ascii_lowercase();
        let action_kind = payload_str(r, "action_kind");
        let detail = payload_str(r, "detail");
        let inj_b = extract_u64_kv(detail, "bytes");
        if (out == "delivered" || action_kind == "brief_deliver") && inj_b > 0 {
            deliveries += 1;
            total_inj_bytes = total_inj_bytes.saturating_add(inj_b);
            total_inj_tokens = total_inj_tokens.saturating_add(estimate_tokens(inj_b) as i64);
        }

        match out.as_str() {
            "resting"
            | "no_spark_resting"
            | "already_staged"
            | "recently_delivered_suppressed"
            | "cooldown_suppressed"
            | "ok"
            | "pass" => {
                healthy += 1;
            }
            "tier0_resolved" => {
                healthy += 1;
                tier0 += 1;
            }
            "ignited" => {
                healthy += 1;
                ignitions += 1;
            }
            "delivered" => {
                healthy += 1;
            }
            "settled"
            | "crystal_settled"
            | "settled_crystal"
            | "settled_negentropy"
            | "interoceptive_auto" => {
                healthy += 1;
                crystals += 1;
            }
            "hypothesis_confirmed" => {
                healthy += 1;
                hyp_confirmed += 1;
            }
            "hypothesis_falsified" => {
                healthy += 1;
                hyp_falsified += 1;
            }
            "rumination_quarantined" | "injection_blocked" | "driver_error" | "error" | "failed" => {
                rumination_or_bad += 1;
            }
            _ => {
                healthy += 1;
            }
        }
    }

    let total = evs.len();
    let denom = healthy + rumination_or_bad;
    let avg_inj = if total > 0 {
        total_inj_tokens as f64 / total as f64
    } else {
        0.0
    };

    RawScore {
        telemetry_events: total,
        sample_size: denom,
        trigger_count: total,
        primary_value: ratio(healthy, denom),
        counter_value: ratio(rumination_or_bad, denom),
        saved_tokens: 0,
        injected_tokens: total_inj_tokens,
        rationale: format!(
            "tier0={tier0}, ignitions={ignitions}, deliveries={deliveries}, crystals={crystals}, hyp_confirmed={hyp_confirmed}, hyp_falsified={hyp_falsified}, rumination_or_bad={rumination_or_bad}, inj_bytes={total_inj_bytes}, avg_inj_tok={avg_inj:.1}"
        ),
    }
}
