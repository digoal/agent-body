//! RFC 42 v3.0 主动推断可证伪假设引擎、连续内观线程与去噪跨域灵感检测
//!
//! 认知神经科学与第一性原理依据：
//! - **Predictive Processing / Active Inference (Clark, 2013, Behav. Brain Sci., doi:10.1017/S0140525X12000477)**：
//!   真正有价值的“内观独白”不止于事后解释过去，而是签发可证伪的前向假设（Hypothesis）；
//!   下一次脉冲执行 0-Token 谓词核验，若预测被推翻，立即产生认识论惊奇（Epistemic Surprisal）重新点亮突显网络。
//! - **Continuous Inner Speech Thread (Alderson-Day & Fernyhough, 2015, Psychol. Bull., doi:10.1037/bul0000021)**：
//!   人类内省声音具有跨时间的连续性；此处通过紧凑（`<= 1024 B`）的 `IntrospectionThreadSummary`
//!   将最近结晶、待验假设与近期证伪串联给外置觉醒驱动，消除“每次点火都失忆”的断层。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::EventQueryFilter;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::body::consciousness::{
    append_consciousness_event, emit_consciousness_telemetry, parse_rfc3339_utc,
    query_consciousness_events, round1, sha256_hex_str, MAX_STREAM_SCAN,
    TELEMETRY_KIND_CONSCIOUSNESS,
};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM;
use crate::scanner::redactor::{PromptInjectionScanner, SecretRedactor};
use crate::storage::{MemoryRecord, Storage};

/// `IntrospectionThreadSummary` 序列化后 UTF-8 字节硬上限。
pub const MAX_THREAD_SUMMARY_BYTES: usize = 1024;
/// 假设 `claim` 字段 UTF-8 字节硬上限。
pub const MAX_HYPOTHESIS_CLAIM_BYTES: usize = 220;
/// 默认假设前向核验窗口（小时）。
pub const DEFAULT_VERIFY_AFTER_HOURS: u64 = 24;
/// 证伪认识论惊奇的 72h 活跃窗口。
pub const FALSIFICATION_SURPRISAL_HOURS: i64 = 72;
/// 跨域灵感已结晶配对的去重抑制窗口（天）。
pub const SERENDIPITY_SUPPRESS_DAYS: i64 = 14;

/// 主动推断签发的可证伪前向假设（复用 `body_consciousness` 事件流，零新表）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsciousnessHypothesis {
    pub hypothesis_id: String,
    pub impulse_id: String,
    pub channel: String,
    pub claim: String,
    pub predicate: String,
    pub created_at: String,
    #[serde(default = "default_verify_after_hours")]
    pub verify_after_hours: u64,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_note: Option<String>,
}

fn default_verify_after_hours() -> u64 {
    DEFAULT_VERIFY_AFTER_HOURS
}

/// 单次脉冲执行前向假设核验的汇总结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HypothesisVerificationSummary {
    pub confirmed_count: usize,
    pub falsified_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmed_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub falsified_ids: Vec<String>,
}

/// 连续内观线程中携带的历史结晶摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriorCrystalDigest {
    pub impulse_id: String,
    pub channel: String,
    pub delta_f: f64,
    pub summary: String,
    pub occurred_at: String,
}

/// 跨脉冲连续内观线程摘要（总序列化严格 `<= 1024 B`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IntrospectionThreadSummary {
    pub thread_continuity_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prior_crystals: Vec<PriorCrystalDigest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_hypotheses: Vec<ConsciousnessHypothesis>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_falsifications: Vec<ConsciousnessHypothesis>,
}

/// 去噪后的跨领域潜在交汇火花（含触发锚点词）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerendipitySpark {
    pub anchor_term: String,
    pub mem_a: String,
    pub mem_b: String,
}

fn memory_conflict_key(m: &MemoryRecord) -> Option<&str> {
    m.tags
        .iter()
        .find_map(|t| t.strip_prefix("conflict:").map(str::trim))
        .filter(|s| !s.is_empty())
}

fn memory_conflict_tags(m: &MemoryRecord) -> BTreeSet<&str> {
    m.tags
        .iter()
        .filter_map(|t| t.strip_prefix("conflict:").map(str::trim))
        .filter(|s| !s.is_empty())
        .collect()
}

fn sanitize_bounded(raw: &str, max_bytes: usize) -> String {
    let single = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let redacted = SecretRedactor::redact(&single);
    let scan = PromptInjectionScanner::scan_and_sanitize(redacted.trim());
    let clean = if scan.suspected {
        "[PROMPT_INJECTION_SANITIZED]".to_string()
    } else {
        scan.sanitized
    };
    truncate_utf8_bytes(clean.trim(), max_bytes)
}

/// 校验并归一化 4 类确定性 0-Token 假设谓词。
pub fn normalize_hypothesis_predicate(raw: &str) -> Option<String> {
    let s = raw.trim();
    if let Some(key) = s.strip_prefix("zero_conflicts:") {
        let k = key.trim();
        if !k.is_empty() && !k.contains(char::is_whitespace) {
            return Some(format!("zero_conflicts:{k}"));
        }
        return None;
    }
    if let Some(pair) = s.strip_prefix("memory_pair_unlinked:") {
        let mut parts = pair.splitn(2, ':').map(str::trim);
        let a = parts.next().unwrap_or("").trim_start_matches("mem:");
        let b = parts.next().unwrap_or("").trim_start_matches("mem:");
        if !a.is_empty() && !b.is_empty() && a != b {
            return Some(format!("memory_pair_unlinked:{a}:{b}"));
        }
        return None;
    }
    if let Some(target) = s.strip_prefix("no_friction_recurrence:") {
        let t = target.trim();
        if !t.is_empty() && !t.contains(char::is_whitespace) {
            return Some(format!("no_friction_recurrence:{t}"));
        }
        return None;
    }
    if let Some(score_raw) = s.strip_prefix("free_energy_below:") {
        if let Ok(v) = score_raw.trim().parse::<f64>() {
            if v.is_finite() && (0.0..=100.0).contains(&v) {
                return Some(format!("free_energy_below:{:.1}", round1(v)));
            }
        }
        return None;
    }
    None
}

/// 从结算输入与宿主实证锚点推导可证伪的 0-Token 谓词（显式合规谓词优先）。
pub fn derive_hypothesis_predicate(
    storage: &Storage,
    explicit_prediction: Option<&str>,
    resolved_conflicts: &[String],
    verified_refs: &[String],
    free_energy_after: f64,
) -> String {
    if let Some(raw) = explicit_prediction {
        if let Some(valid) = normalize_hypothesis_predicate(raw) {
            return valid;
        }
    }

    for entry in resolved_conflicts {
        let trimmed = entry.trim();
        if let Some(pair_raw) = trimmed
            .strip_prefix("coexist:")
            .or_else(|| trimmed.strip_prefix("orthogonal:"))
        {
            if let Some(pred) =
                normalize_hypothesis_predicate(&format!("memory_pair_unlinked:{pair_raw}"))
            {
                return pred;
            }
        }
        if let Some(ckey) = trimmed.strip_prefix("conflict:") {
            if let Some(pred) = normalize_hypothesis_predicate(&format!("zero_conflicts:{ckey}")) {
                return pred;
            }
        }
        let mem_id = trimmed.strip_prefix("mem:").unwrap_or(trimmed).trim();
        if !mem_id.is_empty() {
            if let Ok(Some(rec)) = storage.get_memory_by_id(mem_id) {
                if let Some(ckey) = memory_conflict_key(&rec) {
                    if let Some(pred) =
                        normalize_hypothesis_predicate(&format!("zero_conflicts:{ckey}"))
                    {
                        return pred;
                    }
                }
            }
        }
    }

    for r in verified_refs {
        let trimmed = r.trim();
        if let Some(ckey) = trimmed.strip_prefix("conflict:") {
            if let Some(pred) = normalize_hypothesis_predicate(&format!("zero_conflicts:{ckey}")) {
                return pred;
            }
        }
        if let Some(ev_id) = trimmed.strip_prefix("retro:") {
            if let Ok(Some(ev)) = storage.provider().event_get(ev_id.trim()) {
                let target = ev
                    .payload
                    .get("tool_name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        ev.payload
                            .get("kind")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    });
                if let Some(t) = target {
                    if let Some(pred) =
                        normalize_hypothesis_predicate(&format!("no_friction_recurrence:{t}"))
                    {
                        return pred;
                    }
                }
            }
        }
    }

    let target = round1((free_energy_after + 5.0).clamp(10.0, 95.0));
    format!("free_energy_below:{target:.1}")
}

/// 在 `body_consciousness` 事件流中签发一条主动推断前向假设。
pub fn register_hypothesis(
    storage: &Storage,
    impulse_id: &str,
    channel: &str,
    claim: &str,
    predicate: &str,
    verify_after_hours: u64,
) -> Option<ConsciousnessHypothesis> {
    let norm_pred = normalize_hypothesis_predicate(predicate)?;
    let now = Utc::now();
    let suffix: String = uuid::Uuid::new_v4().simple().to_string().chars().take(6).collect();
    let hypothesis_id = format!("hyp-{}-{suffix}", now.format("%Y%m%d%H%M%S"));
    let safe_claim = sanitize_bounded(claim, MAX_HYPOTHESIS_CLAIM_BYTES);
    let hyp = ConsciousnessHypothesis {
        hypothesis_id: hypothesis_id.clone(),
        impulse_id: impulse_id.trim().to_string(),
        channel: if channel.trim().is_empty() {
            "homeostatic_calm".to_string()
        } else {
            channel.trim().to_string()
        },
        claim: safe_claim,
        predicate: norm_pred,
        created_at: now.to_rfc3339(),
        verify_after_hours: verify_after_hours.max(1),
        status: "pending".to_string(),
        verified_at: None,
        verification_note: None,
    };
    let payload = serde_json::to_value(&hyp).ok()?;
    if let Err(err) = append_consciousness_event(
        storage,
        "consciousness.hypothesis_registered",
        Some(hypothesis_id),
        payload,
    ) {
        eprintln!("[Consciousness][WARN] 注册前向假设失败: {err}");
        return None;
    }
    Some(hyp)
}

/// 回放 `body_consciousness` 事件流，返回最新状态的前向假设列表（按创建时间倒序）。
pub fn list_hypotheses(storage: &Storage, limit: usize) -> Vec<ConsciousnessHypothesis> {
    let mut events = query_consciousness_events(storage, MAX_STREAM_SCAN);
    events.reverse();
    let mut by_id: BTreeMap<String, ConsciousnessHypothesis> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();

    for ev in events {
        match ev.event_type.as_str() {
            "consciousness.hypothesis_registered" => {
                if let Ok(h) = serde_json::from_value::<ConsciousnessHypothesis>(ev.payload) {
                    if !by_id.contains_key(&h.hypothesis_id) {
                        order.push(h.hypothesis_id.clone());
                    }
                    by_id.insert(h.hypothesis_id.clone(), h);
                }
            }
            "consciousness.hypothesis_verified" => {
                if let Ok(updated) = serde_json::from_value::<ConsciousnessHypothesis>(ev.payload) {
                    if !by_id.contains_key(&updated.hypothesis_id) {
                        order.push(updated.hypothesis_id.clone());
                    }
                    by_id.insert(updated.hypothesis_id.clone(), updated);
                }
            }
            _ => {}
        }
    }

    order.reverse();
    order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .take(limit.max(1))
        .collect()
}

pub fn find_hypothesis_by_id(
    storage: &Storage,
    hypothesis_id: &str,
) -> Option<ConsciousnessHypothesis> {
    let target = hypothesis_id.trim();
    if target.is_empty() {
        return None;
    }
    list_hypotheses(storage, MAX_STREAM_SCAN)
        .into_iter()
        .find(|h| h.hypothesis_id == target)
}

fn is_friction_telemetry_outcome(kind: &str, outcome: &str) -> bool {
    matches!(
        outcome,
        "error" | "failed" | "harmful" | "unfulfilled" | "regressed" | "stale_rejected" | "tampered"
    ) || (kind == "emp_self_retro"
        && matches!(outcome, "gap" | "miss" | "unfulfilled" | "regressed"))
}

fn evaluate_predicate(
    storage: &Storage,
    hyp: &ConsciousnessHypothesis,
    live_free_energy: f64,
) -> (bool, String) {
    let pred = hyp.predicate.trim();
    if let Some(key) = pred.strip_prefix("zero_conflicts:") {
        let target = key.trim();
        let active_dupes = storage
            .list_all_memories(500)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.status == "active" && memory_conflict_key(m) == Some(target))
            .count();
        if active_dupes >= 2 {
            return (
                false,
                format!("冲突键 {target} 复发 {active_dupes} 条活跃副本"),
            );
        }
        return (true, format!("冲突键 {target} 当前活跃副本={active_dupes} (<2)"));
    }

    if let Some(pair) = pred.strip_prefix("memory_pair_unlinked:") {
        let mut parts = pair.splitn(2, ':').map(str::trim);
        let id_a = parts.next().unwrap_or("");
        let id_b = parts.next().unwrap_or("");
        let a_opt = storage.get_memory_by_id(id_a).ok().flatten();
        let b_opt = storage.get_memory_by_id(id_b).ok().flatten();
        let (Some(a), Some(b)) = (a_opt, b_opt) else {
            return (true, "配对记忆之一已归档或不存在，不再互指".to_string());
        };
        if a.status != "active" || b.status != "active" {
            return (true, "配对记忆之一已非活跃状态，无活跃矛盾互指".to_string());
        }
        let linked = a.contradiction_refs.iter().any(|r| r.trim() == id_b)
            || b.contradiction_refs.iter().any(|r| r.trim() == id_a);
        if linked {
            return (false, format!("记忆对 {id_a}:{id_b} 重新出现 contradiction_refs 互指"));
        }
        return (true, format!("记忆对 {id_a}:{id_b} 保持正交无互指"));
    }

    if let Some(target) = pred.strip_prefix("no_friction_recurrence:") {
        let t = target.trim();
        let filter = EventQueryFilter {
            stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
            since_iso: Some(hyp.created_at.clone()),
            limit: 0,
            ..Default::default()
        };
        if let Ok(rows) = storage.provider().event_query(&filter) {
            for r in rows {
                let kind = r.payload.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                if kind == TELEMETRY_KIND_CONSCIOUSNESS {
                    continue;
                }
                let tool = r.payload.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
                let outcome = r
                    .payload
                    .get("outcome")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if (tool == t || kind == t) && is_friction_telemetry_outcome(kind, &outcome) {
                    return (false, format!("检出 {t} 复发摩擦遥测 ({outcome})"));
                }
            }
        }
        return (true, format!("窗口内未检出 {t} 复发摩擦"));
    }

    if let Some(score_raw) = pred.strip_prefix("free_energy_below:") {
        if let Ok(bound) = score_raw.trim().parse::<f64>() {
            if live_free_energy < bound {
                return (
                    true,
                    format!("自由能 {live_free_energy:.1} 维持在目标 {bound:.1} 以下"),
                );
            }
            return (
                false,
                format!("自由能 {live_free_energy:.1} 已越过预期上限 {bound:.1}"),
            );
        }
    }

    (true, "未知谓词格式，跳过证伪".to_string())
}

/// 在脉冲阶段对所有 `pending` 假设执行 0-Token 前向核验：
/// - 违背谓词：**立即**判为 `falsified`（认识论惊奇）；
/// - 满足谓词且已满 `verify_after_hours`：判为 `confirmed`；
/// - 满足谓词但未到期：保持 `pending`。
pub fn verify_open_hypotheses(
    storage: &Storage,
    live_free_energy: f64,
    dry_run: bool,
) -> HypothesisVerificationSummary {
    let now = Utc::now();
    let mut summary = HypothesisVerificationSummary::default();
    let pending: Vec<ConsciousnessHypothesis> = list_hypotheses(storage, MAX_STREAM_SCAN)
        .into_iter()
        .filter(|h| h.status == "pending")
        .collect();

    for mut hyp in pending {
        let (holds, note) = evaluate_predicate(storage, &hyp, live_free_energy);
        let elapsed_ok = parse_rfc3339_utc(&hyp.created_at)
            .map(|ts| now - ts >= Duration::hours(hyp.verify_after_hours.max(1) as i64))
            .unwrap_or(false);

        let new_status = if !holds {
            "falsified"
        } else if elapsed_ok {
            "confirmed"
        } else {
            continue;
        };

        if !dry_run {
            hyp.status = new_status.to_string();
            hyp.verified_at = Some(now.to_rfc3339());
            hyp.verification_note = Some(truncate_utf8_bytes(&note, 200));
            if let Ok(payload) = serde_json::to_value(&hyp) {
                if let Err(err) = append_consciousness_event(
                    storage,
                    "consciousness.hypothesis_verified",
                    Some(hyp.hypothesis_id.clone()),
                    payload,
                ) {
                    eprintln!("[Consciousness][WARN] 写入假设核验事件失败: {err}");
                    continue;
                }
            }
            emit_consciousness_telemetry(
                storage,
                "hypothesis_verify",
                if new_status == "confirmed" {
                    "hypothesis_confirmed"
                } else {
                    "hypothesis_falsified"
                },
                &format!("id={};pred={}", hyp.hypothesis_id, hyp.predicate),
            );
        }

        if new_status == "confirmed" {
            summary.confirmed_count += 1;
            summary.confirmed_ids.push(hyp.hypothesis_id);
        } else {
            summary.falsified_count += 1;
            summary.falsified_ids.push(hyp.hypothesis_id);
        }
    }

    summary
}

/// 统计近 72h 尚未被后续逆熵结晶回应的已证伪假设（每条贡献认识论惊奇 `+18.0`）。
pub(crate) fn count_unaddressed_falsifications(
    storage: &Storage,
    extra_closed_refs: &BTreeSet<String>,
) -> (usize, Vec<String>) {
    let cutoff = Utc::now() - Duration::hours(FALSIFICATION_SURPRISAL_HOURS);
    let mut crystal_closed_after: BTreeMap<String, chrono::DateTime<Utc>> = BTreeMap::new();

    for ev in query_consciousness_events(storage, MAX_STREAM_SCAN) {
        if ev.event_type != "consciousness.crystal_settled" {
            continue;
        }
        let Some(settled_ts) = parse_rfc3339_utc(&ev.occurred_at) else {
            continue;
        };
        if let Some(arr) = ev.payload.get("verified_refs").and_then(|v| v.as_array()) {
            for r in arr.iter().filter_map(|v| v.as_str()) {
                let t = r.trim();
                if t.starts_with("hyp:") {
                    crystal_closed_after
                        .entry(t.to_string())
                        .and_modify(|prev| {
                            if settled_ts > *prev {
                                *prev = settled_ts;
                            }
                        })
                        .or_insert(settled_ts);
                }
            }
        }
    }

    let mut refs = Vec::new();
    for h in list_hypotheses(storage, MAX_STREAM_SCAN) {
        if h.status != "falsified" {
            continue;
        }
        let ref_key = format!("hyp:{}", h.hypothesis_id);
        if extra_closed_refs.contains(&ref_key) {
            continue;
        }
        let verified_ts = h
            .verified_at
            .as_deref()
            .and_then(parse_rfc3339_utc)
            .or_else(|| parse_rfc3339_utc(&h.created_at));
        let Some(vts) = verified_ts else {
            continue;
        };
        if vts < cutoff {
            continue;
        }
        if let Some(cts) = crystal_closed_after.get(&ref_key) {
            if *cts >= vts {
                continue;
            }
        }
        refs.push(ref_key);
    }
    (refs.len(), refs)
}

/// 组装严格 `<= 1024 B` 的跨脉冲连续内观线程摘要。
pub fn build_introspection_thread(storage: &Storage) -> IntrospectionThreadSummary {
    let events = query_consciousness_events(storage, MAX_STREAM_SCAN);
    let mut prior_crystals = Vec::new();
    for ev in &events {
        if ev.event_type != "consciousness.crystal_settled" {
            continue;
        }
        if prior_crystals.len() >= 4 {
            break;
        }
        let p = &ev.payload;
        prior_crystals.push(PriorCrystalDigest {
            impulse_id: p
                .get("impulse_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            channel: p
                .get("dominant_channel")
                .or_else(|| p.get("settlement_mode"))
                .and_then(|v| v.as_str())
                .unwrap_or("crystal")
                .to_string(),
            delta_f: round1(p.get("delta_f").and_then(|v| v.as_f64()).unwrap_or(0.0)),
            summary: sanitize_bounded(
                p.get("monologue_summary").and_then(|v| v.as_str()).unwrap_or(""),
                96,
            ),
            occurred_at: ev.occurred_at.clone(),
        });
    }

    let all_hyps = list_hypotheses(storage, 64);
    let open_hypotheses: Vec<ConsciousnessHypothesis> = all_hyps
        .iter()
        .filter(|h| h.status == "pending")
        .take(4)
        .cloned()
        .map(|mut h| {
            h.claim = sanitize_bounded(&h.claim, 80);
            h.verification_note = None;
            h
        })
        .collect();
    let recent_falsifications: Vec<ConsciousnessHypothesis> = all_hyps
        .iter()
        .filter(|h| h.status == "falsified")
        .take(3)
        .cloned()
        .map(|mut h| {
            h.claim = sanitize_bounded(&h.claim, 80);
            h.verification_note = h.verification_note.map(|n| sanitize_bounded(&n, 64));
            h
        })
        .collect();

    let anchor_seed = prior_crystals
        .last()
        .map(|c| c.impulse_id.as_str())
        .or_else(|| open_hypotheses.first().map(|h| h.hypothesis_id.as_str()))
        .unwrap_or("genesis");
    let hash_hex = sha256_hex_str(&format!("agent-body:thread:{anchor_seed}"));
    let thread_continuity_id = format!("thr-{}", &hash_hex[..10]);

    let mut summary = IntrospectionThreadSummary {
        thread_continuity_id,
        prior_crystals,
        open_hypotheses,
        recent_falsifications,
    };

    // 严格保证序列化体积 <= 1024 B
    let mut guard = 0usize;
    while serde_json::to_vec(&summary).map(|b| b.len()).unwrap_or(0) > MAX_THREAD_SUMMARY_BYTES
        && guard < 16
    {
        guard += 1;
        if summary.prior_crystals.len() > 1 {
            summary.prior_crystals.pop();
        } else if summary.open_hypotheses.len() > 1 {
            summary.open_hypotheses.pop();
        } else if summary.recent_falsifications.len() > 1 {
            summary.recent_falsifications.pop();
        } else {
            for c in &mut summary.prior_crystals {
                c.summary = truncate_utf8_bytes(&c.summary, 36);
            }
            for h in &mut summary.open_hypotheses {
                h.claim = truncate_utf8_bytes(&h.claim, 36);
            }
            for h in &mut summary.recent_falsifications {
                h.claim = truncate_utf8_bytes(&h.claim, 36);
                h.verification_note = None;
            }
        }
    }

    summary
}

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

fn extract_spark_terms(content: &str, stop: &BTreeSet<&str>) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    for tok in content.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-') {
        let lower = tok.to_ascii_lowercase();
        let has_alpha = lower.bytes().any(|b| b.is_ascii_alphabetic());
        if lower.len() >= 6 && has_alpha && !stop.contains(lower.as_str()) {
            terms.insert(lower);
        }
    }
    let mut run = String::new();
    for ch in content.chars().chain(std::iter::once(' ')) {
        if is_cjk_char(ch) {
            run.push(ch);
        } else if !run.is_empty() {
            if run.chars().count() >= 3 && !stop.contains(run.as_str()) {
                terms.insert(std::mem::take(&mut run));
            } else {
                run.clear();
            }
        }
    }
    terms
}

fn is_automated_noise_memory(m: &MemoryRecord) -> bool {
    if m.status != "active" {
        return true;
    }
    if m.id.starts_with("sleep-sum-") || m.id.starts_with("mem-errfix-") {
        return true;
    }
    if m.source_agent.as_deref() == Some("body:consciousness") {
        return true;
    }
    m.tags.iter().any(|t| {
        matches!(
            t.trim(),
            "sleep_summary" | "auto_error_fix" | "dmn" | "negentropy"
        )
    })
}

fn settled_serendipity_pairs_14d(storage: &Storage) -> BTreeSet<(String, String)> {
    let cutoff = Utc::now() - Duration::days(SERENDIPITY_SUPPRESS_DAYS);
    let mut pairs = BTreeSet::new();
    for ev in query_consciousness_events(storage, MAX_STREAM_SCAN) {
        if ev.event_type != "consciousness.crystal_settled" {
            continue;
        }
        let in_window = parse_rfc3339_utc(&ev.occurred_at)
            .map(|ts| ts >= cutoff)
            .unwrap_or(false);
        if !in_window {
            continue;
        }
        let mem_ids: Vec<String> = ev
            .payload
            .get("verified_refs")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .filter_map(|s| s.trim().strip_prefix("mem:"))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        for i in 0..mem_ids.len() {
            for j in (i + 1)..mem_ids.len() {
                let key = if mem_ids[i] <= mem_ids[j] {
                    (mem_ids[i].clone(), mem_ids[j].clone())
                } else {
                    (mem_ids[j].clone(), mem_ids[i].clone())
                };
                pairs.insert(key);
            }
        }
    }
    pairs
}

/// 去噪版跨域灵感检测：过滤睡眠摘要/自动纠错/意识自产记忆，扩展通用工程停用词，IDF 收紧至 `2..=3`，
/// 要求跨 `>=2` 种 `memory_type`、无共同 `conflict:*` 标签且未被近 14d 结晶覆盖。
pub fn detect_serendipity_sparks_detailed(storage: &Storage) -> Vec<SerendipitySpark> {
    let active: Vec<MemoryRecord> = storage
        .list_all_memories(500)
        .unwrap_or_default()
        .into_iter()
        .filter(|m| !is_automated_noise_memory(m))
        .take(80)
        .collect();
    if active.len() < 2 {
        return Vec::new();
    }

    let stop: BTreeSet<&str> = [
        "the", "and", "for", "with", "this", "that", "from", "into", "using", "agent", "body",
        "true", "false", "none", "null", "test", "config", "file", "data", "path", "mode",
        "error", "errors", "build", "state", "status", "check", "value", "query", "memory",
        "memories", "cargo", "sqlite", "session", "workspace", "local", "table", "index", "count",
        "score", "output", "input", "result", "report", "module", "target", "default", "system",
        "server", "client", "command", "script", "token", "tokens", "agent-body", "https", "http",
        "json", "toml", "rust", "python", "active", "archived", "updated", "created", "summary",
        "detail", "evidence", "conflict", "decision", "experience", "note", "task", "should",
        "already", "without", "before", "after", "when", "where", "which", "would", "could",
        "version", "branch", "commit", "commits", "change", "changes", "failed", "passed",
        "enabled", "disabled", "return", "string", "number", "object", "array", "field", "fields",
        "github", "workflow", "workflows", "release", "deploy", "docker", "compile", "warning",
        "clippy", "format", "stdout", "stderr", "option", "struct", "vector", "assert", "expect",
        "unwrap", "backup", "repair", "update", "manual", "policy", "schema", "search", "hybrid",
        "timeout", "retries", "request", "response", "endpoint", "handler", "service", "process",
        "thread", "feature", "package", "library", "binary", "debug", "metric", "metrics", "health",
        "delete", "insert", "select", "limit", "offset", "cursor", "record", "records", "column",
        "snapshot", "master", "origin", "review", "issues", "merge", "rebase", "patch", "bytes",
        "parse", "parser", "syntax", "resolve", "resolved", "issue", "problem", "solution",
        "verify", "verified", "ensure", "support", "supported", "allow", "allowed", "reject",
        "rejected", "block", "blocked", "guard", "fallback", "prefix", "suffix", "prompt",
        "redact", "secret", "body_brief", "kernel_event_log", "playwright", "markdown", "webui",
        "presentation", "automation", "pipeline", "runner", "exit_code", "sleep-sum",
        "已经完成", "需要注意", "默认配置", "当前系统", "执行结果", "相关内容", "自动修复",
        "错误处理", "检查通过", "验证通过", "单元测试", "集成测试", "修改文件", "新增功能",
    ]
    .into_iter()
    .collect();

    let suppressed = settled_serendipity_pairs_14d(storage);
    let mut anchors: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, m) in active.iter().enumerate() {
        for term in extract_spark_terms(&m.content, &stop) {
            anchors.entry(term).or_default().push(idx);
        }
    }

    let mut sparks = Vec::new();
    let mut seen_pairs = BTreeSet::new();
    for (anchor, hits) in anchors {
        if hits.len() < 2 || hits.len() > 3 {
            continue;
        }
        let distinct_types: BTreeSet<&str> =
            hits.iter().map(|&i| active[i].memory_type.as_str()).collect();
        if distinct_types.len() < 2 {
            continue;
        }
        let mut chosen: Option<(String, String)> = None;
        'pair: for i in 0..hits.len() {
            for j in (i + 1)..hits.len() {
                let a = &active[hits[i]];
                let b = &active[hits[j]];
                if a.memory_type == b.memory_type {
                    continue;
                }
                let ta = memory_conflict_tags(a);
                let tb = memory_conflict_tags(b);
                if ta.intersection(&tb).next().is_some() {
                    continue;
                }
                let key = if a.id <= b.id {
                    (a.id.clone(), b.id.clone())
                } else {
                    (b.id.clone(), a.id.clone())
                };
                if suppressed.contains(&key) || seen_pairs.contains(&key) {
                    continue;
                }
                seen_pairs.insert(key.clone());
                chosen = Some(key);
                break 'pair;
            }
        }
        if let Some((mem_a, mem_b)) = chosen {
            sparks.push(SerendipitySpark {
                anchor_term: anchor,
                mem_a,
                mem_b,
            });
            if sparks.len() >= 4 {
                break;
            }
        }
    }
    sparks
}

pub(crate) fn detect_serendipity_sparks(storage: &Storage) -> (usize, Vec<String>) {
    let detailed = detect_serendipity_sparks_detailed(storage);
    let pairs = detailed.len();
    let mut refs = Vec::new();
    for s in detailed {
        refs.push(format!("mem:{}", s.mem_a));
        refs.push(format!("mem:{}", s.mem_b));
    }
    refs.sort();
    refs.dedup();
    (pairs, refs)
}
