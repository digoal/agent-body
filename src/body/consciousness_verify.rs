//! RFC 42 伴随放电（Corollary Discharge）反反刍验真结算器
//!
//! 设计哲学：
//! - 人脑能区分“真实感知”与“脑内自言自语”，靠的是运动神经发射时同步送出的伴随放电副本（Corollary Discharge）。
//! - Agent 本体的每次意识觉醒结案，都必须核验：① 至少 1 个真实宿主 `evidence_refs` 存在；② 零 Prompt 注入与密钥泄露；
//!   ③ 要么自由能真实下降 (`ΔF > 0.5`)，要么给出 `>= 2` 个真实锚点支撑的紧凑可证伪提案。
//! - 未通过验真的长篇散文会被直接判为 `rumination_quarantine`，拒绝写入长期记忆并施加 `rumination_cooldown_hours` 冷却隔离。

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::body::consciousness::{
    append_consciousness_event, compute_impulse_fp, emit_consciousness_telemetry,
    evaluate_free_energy, evaluate_free_energy_with_exclusions, parse_rfc3339_utc,
    query_consciousness_events, record_crystal_settled_metric, record_rumination_blocked_metric,
    record_tokens_spent_metric, round1, AwakeningImpulse, ConsciousnessMode,
    ConsciousnessStatusReport, ConsciousnessStreamEvent, TokenThermodynamicsLedger,
    MAX_EPIPHANY_BRIEF_BYTES, MAX_STREAM_SCAN, RECENT_COOLDOWN_CHECK,
};
use crate::config::ConsciousnessConfig;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM;
use crate::memory::MemoryManager;
use crate::scanner::redactor::{PromptInjectionScanner, SecretRedactor};
use crate::storage::{MemoryRecord, Storage};
use agent_body_sdk::EventQueryFilter;

/// 伴随放电结案输入。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettleAwakeningInput {
    pub impulse_id: String,
    pub monologue_summary: String,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub resolved_conflicts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_memory_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_prediction: Option<String>,
    #[serde(default)]
    pub tokens_spent: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_id: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// 伴随放电结案结果（`settled_negentropy` 或 `quarantined_rumination`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettleAwakeningOutcome {
    pub impulse_id: String,
    pub impulse_fp: String,
    pub status: String,
    pub accepted: bool,
    pub dry_run: bool,
    pub free_energy_before: f64,
    pub free_energy_after: f64,
    pub delta_f: f64,
    pub verified_refs: Vec<String>,
    pub unverified_refs: Vec<String>,
    pub conflicts_closed: usize,
    pub tokens_spent: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crystal_memory_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hypothesis_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hypothesis_predicate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_until: Option<String>,
    pub reason: String,
    pub monologue_summary: String,
}

fn memory_conflict_key(m: &MemoryRecord) -> Option<&str> {
    m.tags
        .iter()
        .find_map(|t| t.strip_prefix("conflict:").map(str::trim))
        .filter(|s| !s.is_empty())
}

fn verify_single_evidence_ref(
    storage: &Storage,
    raw_ref: &str,
    live_ae_defects: usize,
    staged_refs: &[String],
) -> bool {
    let r = raw_ref.trim();
    if r.is_empty() {
        return false;
    }
    if let Some(mem_id) = r.strip_prefix("mem:") {
        let id = mem_id.trim();
        if id.is_empty() {
            return false;
        }
        return storage.get_memory_by_id(id).ok().flatten().is_some();
    }
    if let Some(conflict_key) = r.strip_prefix("conflict:") {
        let target = conflict_key.trim();
        if target.is_empty() {
            return false;
        }
        return storage
            .list_all_memories(500)
            .map(|list| {
                list.iter().any(|m| {
                    m.status == "active"
                        && (memory_conflict_key(m) == Some(target)
                            || m.contradiction_refs.iter().any(|cr| cr.trim() == target))
                })
            })
            .unwrap_or(false);
    }
    if let Some(asset_path) = r.strip_prefix("asset:") {
        let p = asset_path.trim();
        if p.is_empty() {
            return false;
        }
        return storage.get_asset_by_path(p).ok().flatten().is_some();
    }
    if let Some(ev_id) = r.strip_prefix("retro:") {
        let id = ev_id.trim();
        if id.is_empty() {
            return false;
        }
        return storage
            .provider()
            .event_get(id)
            .ok()
            .flatten()
            .map(|ev| ev.stream == HOOK_TELEMETRY_STREAM)
            .unwrap_or(false);
    }
    if let Some(gap_id) = r.strip_prefix("gap:") {
        let id = gap_id.trim();
        if id.is_empty() {
            return false;
        }
        return storage
            .provider()
            .event_get(id)
            .ok()
            .flatten()
            .map(|ev| ev.stream == "fde_gap_signal")
            .unwrap_or(false);
    }
    if let Some(receipt_id) = r.strip_prefix("receipt:") {
        let id = receipt_id.trim();
        if id.is_empty() {
            return false;
        }
        if let Ok(Some(ev)) = storage.provider().event_get(id) {
            if ev.stream == crate::body::WORK_RECEIPT_STREAM {
                return true;
            }
        }
        let filter = EventQueryFilter {
            stream: Some(crate::body::WORK_RECEIPT_STREAM.to_string()),
            since_iso: Some((Utc::now() - Duration::days(30)).to_rfc3339()),
            limit: 0,
            ..Default::default()
        };
        return storage
            .provider()
            .event_query(&filter)
            .map(|rows| rows.iter().any(|row| row.entity_id.as_deref() == Some(id)))
            .unwrap_or(false);
    }
    if let Some(hyp_id) = r.strip_prefix("hyp:") {
        let id = hyp_id.trim();
        if id.is_empty() {
            return false;
        }
        return crate::body::consciousness_hypothesis::find_hypothesis_by_id(storage, id).is_some();
    }
    if let Some(def_str) = r.strip_prefix("anti_entropy:defects=") {
        if let Ok(n) = def_str.trim().parse::<usize>() {
            return n > 0 && (live_ae_defects > 0 || staged_refs.iter().any(|x| x == r));
        }
    }
    false
}

fn is_impulse_already_settled(storage: &Storage, impulse_id: &str) -> bool {
    let target = impulse_id.trim();
    if target.is_empty() {
        return false;
    }
    query_consciousness_events(storage, MAX_STREAM_SCAN)
        .iter()
        .any(|ev| {
            ev.event_type == "consciousness.crystal_settled"
                && ev.payload.get("impulse_id").and_then(|v| v.as_str()) == Some(target)
        })
}

fn is_system_meta_tag(tag: &str) -> bool {
    let t = tag.trim().to_ascii_lowercase();
    t.is_empty() || t.starts_with("rev:v") || t.starts_with("src:") || t.starts_with("fact_key:")
}

fn extract_domain_terms(m: &MemoryRecord) -> BTreeSet<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "are", "was", "were", "has", "have",
        "not", "but", "all", "can", "will", "use", "using", "into",
    ];
    // 0=分隔符 1=ASCII 词字符 2=CJK；同类连续字符成 run，ASCII run>=3 字入词，CJK run 取 3 字滑窗。
    fn class(ch: char) -> u8 {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            1
        } else if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            2
        } else {
            0
        }
    }
    fn flush(run: &mut Vec<char>, kind: u8, out: &mut BTreeSet<String>) {
        if kind == 1 && run.len() >= 3 {
            let w: String = run.iter().collect::<String>().to_ascii_lowercase();
            if !STOP.contains(&w.as_str()) {
                out.insert(w);
            }
        } else if kind == 2 {
            out.extend(run.windows(3).map(|w| w.iter().collect::<String>()));
        }
        run.clear();
    }
    let text = m.summary.as_deref().map_or_else(|| m.content.clone(), |s| format!("{} {s}", m.content));
    let (mut terms, mut run, mut kind) = (BTreeSet::new(), Vec::new(), 0u8);
    for ch in text.chars() {
        let c = class(ch);
        if c != kind {
            flush(&mut run, kind, &mut terms);
            kind = c;
        }
        if c != 0 {
            run.push(ch);
        }
    }
    flush(&mut run, kind, &mut terms);
    terms
}

fn are_memory_refs_related(storage: &Storage, verified_refs: &[String]) -> bool {
    let ids: Vec<String> = verified_refs
        .iter()
        .filter_map(|r| r.strip_prefix("mem:").map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect();
    if ids.len() < 2 {
        return false;
    }
    let id_set: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    if storage.list_all_links(1000).is_ok_and(|links| {
        links.iter().any(|l| {
            l.source_id != l.target_id && id_set.contains(l.source_id.as_str()) && id_set.contains(l.target_id.as_str())
        })
    }) {
        return true;
    }
    let recs: Vec<MemoryRecord> = ids.iter().filter_map(|id| storage.get_memory_by_id(id).ok().flatten()).collect();
    let tags: Vec<BTreeSet<String>> = recs.iter().map(|m| {
        m.tags.iter().filter(|t| !is_system_meta_tag(t)).map(|t| t.trim().to_ascii_lowercase()).collect()
    }).collect();
    let terms: Vec<BTreeSet<String>> = recs.iter().map(extract_domain_terms).collect();
    (0..recs.len()).any(|i| {
        ((i + 1)..recs.len()).any(|j| {
            recs[i].contradiction_refs.iter().any(|r| r.trim() == recs[j].id)
                || recs[j].contradiction_refs.iter().any(|r| r.trim() == recs[i].id)
                || tags[i].intersection(&tags[j]).next().is_some()
                || terms[i].intersection(&terms[j]).next().is_some()
        })
    })
}

/// 执行伴随放电验真结算：区分“真实逆熵结晶”与“无实证反刍空想”。
pub fn settle_awakening(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
    input: SettleAwakeningInput,
) -> Result<SettleAwakeningOutcome> {
    let impulse_opt = find_impulse_by_id(storage, &input.impulse_id);
    let resolved_impulse_id = impulse_opt
        .as_ref()
        .map(|imp| imp.impulse_id.clone())
        .unwrap_or_else(|| input.impulse_id.clone());
    let current_before = evaluate_free_energy(storage, cfg);
    let (impulse_fp, f_before) = match &impulse_opt {
        Some(imp) => (
            imp.impulse_fp.clone(),
            imp.free_energy_before.max(current_before.free_energy_score),
        ),
        None => (
            compute_impulse_fp(&current_before.evidence_refs, &current_before.breakdown),
            current_before.free_energy_score,
        ),
    };

    // 0. 幂等防重复结案（允许仅被 quarantined_rumination 的脉冲携带真实锚点重试）
    if is_impulse_already_settled(storage, &resolved_impulse_id) {
        return Ok(SettleAwakeningOutcome {
            impulse_id: resolved_impulse_id,
            impulse_fp,
            status: "already_settled".to_string(),
            accepted: false,
            dry_run: input.dry_run,
            free_energy_before: f_before,
            free_energy_after: current_before.free_energy_score,
            delta_f: 0.0,
            verified_refs: Vec::new(),
            unverified_refs: Vec::new(),
            conflicts_closed: 0,
            tokens_spent: 0,
            crystal_memory_id: None,
            hypothesis_id: None,
            hypothesis_predicate: None,
            cooldown_until: None,
            reason: "该觉醒脉冲已完成逆熵结晶结案，已拒绝重复写入与重复记账".to_string(),
            monologue_summary: SecretRedactor::redact(input.monologue_summary.trim()),
        });
    }

    // 1. 强制脱敏与 Prompt 注入扫描（Fail-Closed）
    let safe_summary = SecretRedactor::redact(input.monologue_summary.trim());
    let safe_note = input
        .proposed_memory_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SecretRedactor::redact);

    let mut injection_hits = PromptInjectionScanner::scan_and_sanitize(&safe_summary).matched_patterns;
    if let Some(ref note) = safe_note {
        injection_hits.extend(PromptInjectionScanner::scan_and_sanitize(note).matched_patterns);
    }
    if !injection_hits.is_empty() {
        let cooldown_until =
            (Utc::now() + Duration::hours(cfg.rumination_cooldown_hours.max(1) as i64)).to_rfc3339();
        if !input.dry_run {
            if let Err(err) = append_consciousness_event(
                storage,
                "consciousness.rumination_quarantined",
                Some(resolved_impulse_id.clone()),
                serde_json::json!({
                    "impulse_id": resolved_impulse_id,
                    "impulse_fp": impulse_fp,
                    "status": "quarantined_rumination",
                    "reason": "prompt_injection_blocked",
                    "tokens_spent": input.tokens_spent,
                    "cooldown_until": cooldown_until,
                    "driver_id": input.driver_id,
                    "verified_refs": [],
                    "delta_f": 0.0,
                    "summary": "命中 Prompt 注入护栏，已 Fail-Closed 隔离",
                }),
            ) {
                eprintln!("[Consciousness][WARN] 记录注入隔离事件失败: {err}");
            }
            record_rumination_blocked_metric();
            record_tokens_spent_metric(input.tokens_spent);
            emit_consciousness_telemetry(
                storage,
                "settle",
                "injection_blocked",
                &format!("id={resolved_impulse_id};fp={impulse_fp}"),
            );
        }
        return Ok(SettleAwakeningOutcome {
            impulse_id: resolved_impulse_id,
            impulse_fp,
            status: "quarantined_rumination".to_string(),
            accepted: false,
            dry_run: input.dry_run,
            free_energy_before: f_before,
            free_energy_after: current_before.free_energy_score,
            delta_f: 0.0,
            verified_refs: Vec::new(),
            unverified_refs: input.evidence_refs,
            conflicts_closed: 0,
            tokens_spent: input.tokens_spent,
            crystal_memory_id: None,
            hypothesis_id: None,
            hypothesis_predicate: None,
            cooldown_until: Some(cooldown_until),
            reason: "PROMPT_INJECTION_BLOCKED: 独白或结晶内容命中注入规则，已 Fail-Closed 隔离".to_string(),
            monologue_summary: "（已拦截）".to_string(),
        });
    }

    // 2. 逐条核验 evidence_refs 是否真实存在于宿主存储
    let staged_refs: &[String] = impulse_opt
        .as_ref()
        .map(|i| i.evidence_refs.as_slice())
        .unwrap_or(&[]);
    let live_ae_defects = current_before.breakdown.anti_entropy_defects;
    let mut verified_refs = Vec::new();
    let mut unverified_refs = Vec::new();
    for raw_ref in &input.evidence_refs {
        let trimmed = raw_ref.trim();
        if trimmed.is_empty() {
            continue;
        }
        if verify_single_evidence_ref(storage, trimmed, live_ae_defects, staged_refs) {
            if !verified_refs.contains(&trimmed.to_string()) {
                verified_refs.push(trimmed.to_string());
            }
        } else {
            unverified_refs.push(trimmed.to_string());
        }
    }

    // 3. 若传入 resolved_conflicts 且非 dry_run，安全关闭旧冲突副本（或无损解除正交误报隔离）；
    //    对 retro:/gap:/hyp: 锚点采用无副作用排除重算，确保单条有效复盘/证伪回应也能得到诚实 ΔF。
    let conflicts_closed = if !verified_refs.is_empty() {
        crate::body::consciousness_context::reconcile_conflict_entries(
            storage,
            &input.resolved_conflicts,
            input.dry_run,
        )
    } else {
        0
    };
    let projected_closed_refs: BTreeSet<String> = verified_refs
        .iter()
        .filter(|r| r.starts_with("retro:") || r.starts_with("gap:") || r.starts_with("hyp:"))
        .cloned()
        .collect();
    let after_eval = if conflicts_closed > 0 || !projected_closed_refs.is_empty() {
        evaluate_free_energy_with_exclusions(storage, cfg, &projected_closed_refs)
    } else {
        current_before
    };
    let delta_f = round1((f_before - after_eval.free_energy_score).max(0.0));
    let summary_chars = safe_summary.chars().count();

    // 4. 反反刍判据：至少 1 个真实锚点，且满足 (ΔF > 0.5) 或 (>=2 真实锚点且非长篇散文 <=600 字；
    //    若 ΔF <= 0.5 且仅由 mem:* 组成，则要求记忆之间存在真实关联，防止任意两条孤立记忆绕过结晶门禁)
    let only_mem_refs = verified_refs.iter().all(|r| r.starts_with("mem:"));
    let mem_only_unrelated = delta_f <= 0.5
        && only_mem_refs
        && verified_refs.len() >= 2
        && !are_memory_refs_related(storage, &verified_refs);
    let is_genuine_negentropy = !verified_refs.is_empty()
        && summary_chars >= 6
        && !mem_only_unrelated
        && (delta_f > 0.5 || (verified_refs.len() >= 2 && summary_chars <= 600));

    if !is_genuine_negentropy {
        let cooldown_until =
            (Utc::now() + Duration::hours(cfg.rumination_cooldown_hours.max(1) as i64)).to_rfc3339();
        let reason = if verified_refs.is_empty() {
            "无有效宿主实证锚点 (verified_refs=0)，判定为无锚点反刍空想，拒绝污染长期记忆并进入冷却隔离"
        } else if mem_only_unrelated {
            "仅引用无真实关联的孤立 mem:* 锚点且 ΔF <= 0.5，未能证明真实逆熵收益，拒绝结晶并进入冷却隔离"
        } else if summary_chars > 600 {
            "独白过于冗长 (>600 字) 且未造成自由能实际下降，判定为散文化反刍并进入冷却隔离"
        } else {
            "实证锚点不足 (<2) 且 ΔF <= 0.5，未能证明真实逆熵收益，已隔离冷却"
        }
        .to_string();

        if !input.dry_run {
            if let Err(err) = append_consciousness_event(
                storage,
                "consciousness.rumination_quarantined",
                Some(resolved_impulse_id.clone()),
                serde_json::json!({
                    "impulse_id": resolved_impulse_id,
                    "impulse_fp": impulse_fp,
                    "status": "quarantined_rumination",
                    "reason": reason,
                    "free_energy_before": f_before,
                    "free_energy_after": after_eval.free_energy_score,
                    "delta_f": delta_f,
                    "verified_refs": verified_refs,
                    "unverified_refs": unverified_refs,
                    "tokens_spent": input.tokens_spent,
                    "cooldown_until": cooldown_until,
                    "driver_id": input.driver_id,
                    "summary": safe_summary,
                }),
            ) {
                eprintln!("[Consciousness][WARN] 记录反刍隔离事件失败: {err}");
            }
            record_rumination_blocked_metric();
            record_tokens_spent_metric(input.tokens_spent);
            emit_consciousness_telemetry(
                storage,
                "settle",
                "rumination_quarantined",
                &format!("id={resolved_impulse_id};fp={impulse_fp};vrefs={};df={delta_f:.1}", verified_refs.len()),
            );
        }

        return Ok(SettleAwakeningOutcome {
            impulse_id: resolved_impulse_id,
            impulse_fp,
            status: "quarantined_rumination".to_string(),
            accepted: false,
            dry_run: input.dry_run,
            free_energy_before: f_before,
            free_energy_after: after_eval.free_energy_score,
            delta_f,
            verified_refs,
            unverified_refs,
            conflicts_closed,
            tokens_spent: input.tokens_spent,
            crystal_memory_id: None,
            hypothesis_id: None,
            hypothesis_predicate: None,
            cooldown_until: Some(cooldown_until),
            reason,
            monologue_summary: safe_summary,
        });
    }

    // 5. 真逆熵结晶：落盘 MonologueCrystal、通道化经验记忆与主动推断前向假设（绝不静默篡改 pinned 记忆）
    let dominant_channel = impulse_opt
        .as_ref()
        .map(|i| i.dominant_channel.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| after_eval.dominant_channel.clone());
    let channel_tag = match dominant_channel.as_str() {
        "friction_retrospective" => "dmn:prevention",
        "episodic_synthesis" => "dmn:synthesis",
        "conflict_reconciliation" => "dmn:reconciliation",
        _ => "dmn:homeostasis",
    };
    let hypothesis_predicate = crate::body::consciousness_hypothesis::derive_hypothesis_predicate(
        storage,
        input.expected_prediction.as_deref(),
        &input.resolved_conflicts,
        &verified_refs,
        after_eval.free_energy_score,
    );
    let mut crystal_memory_id: Option<String> = None;
    let mut hypothesis_id: Option<String> = None;
    if !input.dry_run {
        if let Some(ref note) = safe_note {
            let content = format!(
                "[DMN 觉醒结晶 | {impulse_fp}] {note}\n验证锚点: {}\n自由能变化: ΔF={delta_f:.1}\n前向假设: {hypothesis_predicate}",
                verified_refs.join(", ")
            );
            let mm = MemoryManager::new(storage.clone());
            if let Ok(mid) = mm.add(
                "experience",
                &content,
                Some(&safe_summary),
                Some("body:consciousness"),
                vec![
                    "dmn".to_string(),
                    "negentropy".to_string(),
                    channel_tag.to_string(),
                ],
            ) {
                crystal_memory_id = Some(mid);
            }
        }
        if let Some(hyp) = crate::body::consciousness_hypothesis::register_hypothesis(
            storage,
            &resolved_impulse_id,
            &dominant_channel,
            &safe_summary,
            &hypothesis_predicate,
            crate::body::consciousness_hypothesis::DEFAULT_VERIFY_AFTER_HOURS,
        ) {
            hypothesis_id = Some(hyp.hypothesis_id);
        }
        if let Err(err) = append_consciousness_event(
            storage,
            "consciousness.crystal_settled",
            Some(resolved_impulse_id.clone()),
            serde_json::json!({
                "impulse_id": resolved_impulse_id,
                "impulse_fp": impulse_fp,
                "dominant_channel": dominant_channel,
                "status": "settled_negentropy",
                "monologue_summary": safe_summary,
                "free_energy_before": f_before,
                "free_energy_after": after_eval.free_energy_score,
                "delta_f": delta_f,
                "verified_refs": verified_refs,
                "unverified_refs": unverified_refs,
                "conflicts_closed": conflicts_closed,
                "crystal_memory_id": crystal_memory_id,
                "hypothesis_id": hypothesis_id,
                "hypothesis_predicate": hypothesis_predicate,
                "tokens_spent": input.tokens_spent,
                "driver_id": input.driver_id,
            }),
        ) {
            eprintln!("[Consciousness][WARN] 记录逆熵结晶事件失败: {err}");
        }
        record_crystal_settled_metric();
        record_tokens_spent_metric(input.tokens_spent);
        emit_consciousness_telemetry(
            storage,
            "settle",
            "settled_negentropy",
            &format!(
                "id={resolved_impulse_id};fp={impulse_fp};vrefs={};df={delta_f:.1};tok={}",
                verified_refs.len(),
                input.tokens_spent
            ),
        );
    }

    Ok(SettleAwakeningOutcome {
        impulse_id: resolved_impulse_id,
        impulse_fp,
        status: "settled_negentropy".to_string(),
        accepted: true,
        dry_run: input.dry_run,
        free_energy_before: f_before,
        free_energy_after: after_eval.free_energy_score,
        delta_f,
        verified_refs,
        unverified_refs,
        conflicts_closed,
        tokens_spent: input.tokens_spent,
        crystal_memory_id,
        hypothesis_id,
        hypothesis_predicate: Some(hypothesis_predicate),
        cooldown_until: None,
        reason: if delta_f > 0.5 {
            format!("伴随放电验真通过：自由能真实下降 ΔF={delta_f:.1}，已结晶归档")
        } else {
            "伴随放电验真通过：>=2 真实宿主锚点支撑的紧凑逆熵提案已结晶".to_string()
        },
        monologue_summary: safe_summary,
    })
}

/// 查找最新待投递（`"staged"`）的觉醒脉冲。
pub fn latest_staged_impulse(storage: &Storage) -> Option<AwakeningImpulse> {
    let events = query_consciousness_events(storage, RECENT_COOLDOWN_CHECK);
    let mut closed_ids: BTreeSet<String> = BTreeSet::new();
    for ev in &events {
        if matches!(
            ev.event_type.as_str(),
            "consciousness.brief_delivered"
                | "consciousness.crystal_settled"
                | "consciousness.rumination_quarantined"
        ) {
            if let Some(id) = ev.payload.get("impulse_id").and_then(|v| v.as_str()) {
                closed_ids.insert(id.to_string());
            }
        }
    }
    for ev in events {
        if ev.event_type != "consciousness.impulse_staged" {
            continue;
        }
        let imp: AwakeningImpulse = match serde_json::from_value(ev.payload) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if !closed_ids.contains(&imp.impulse_id) {
            return Some(imp);
        }
    }
    None
}

/// 按 `impulse_id` 或 `impulse_fp` 查找历史上已签发的脉冲（无论是否已在简报中投递）。
pub fn find_impulse_by_id(storage: &Storage, impulse_id: &str) -> Option<AwakeningImpulse> {
    let target = impulse_id.trim();
    if target.is_empty() {
        return None;
    }
    for ev in query_consciousness_events(storage, MAX_STREAM_SCAN) {
        if ev.event_type != "consciousness.impulse_staged" {
            continue;
        }
        if let Ok(imp) = serde_json::from_value::<AwakeningImpulse>(ev.payload) {
            if imp.impulse_id == target || imp.impulse_fp == target {
                return Some(imp);
            }
        }
    }
    None
}

/// 供 `body_brief` 在 `morning_epiphany` / `local_subconscious` / `active_monologue` 下顺路夹带 `<= 280 B` 顿悟脉冲。
/// 每条脉冲仅自动投递一次，避免后续简报反复刷屏。
pub fn consume_morning_epiphany_for_brief(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
) -> Option<String> {
    if !cfg.enabled {
        return None;
    }
    let mode = ConsciousnessMode::from_str_lossy(&cfg.mode);
    if mode == ConsciousnessMode::SomaticOnly {
        return None;
    }
    let imp = latest_staged_impulse(storage)?;
    let line = truncate_utf8_bytes(&imp.epiphany_brief_line, MAX_EPIPHANY_BRIEF_BYTES);
    if let Err(err) = append_consciousness_event(
        storage,
        "consciousness.brief_delivered",
        Some(imp.impulse_id.clone()),
        serde_json::json!({
            "impulse_id": imp.impulse_id,
            "impulse_fp": imp.impulse_fp,
            "delivered_bytes": line.len(),
        }),
    ) {
        eprintln!("[Consciousness][WARN] 记录晨间顿悟投递事件失败: {err}");
    }
    emit_consciousness_telemetry(
        storage,
        "brief_deliver",
        "delivered",
        &format!("id={};bytes={}", imp.impulse_id, line.len()),
    );
    Some(line)
}

/// 读取最近意识流时间线。
pub fn list_consciousness_stream(
    storage: &Storage,
    limit: usize,
    kind_filter: Option<&str>,
) -> Vec<ConsciousnessStreamEvent> {
    let kf = kind_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let mut out = Vec::new();
    for ev in query_consciousness_events(storage, (limit.max(1) * 3).min(MAX_STREAM_SCAN)) {
        if let Some(ref k) = kf {
            if !ev.event_type.to_ascii_lowercase().contains(k) {
                continue;
            }
        }
        let p = &ev.payload;
        let status = p
            .get("status")
            .or_else(|| p.get("outcome"))
            .and_then(|v| v.as_str())
            .unwrap_or(&ev.event_type)
            .to_string();
        let summary = p
            .get("monologue_summary")
            .or_else(|| p.get("summary"))
            .or_else(|| p.get("focus_question"))
            .or_else(|| p.get("reason"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let evidence_refs = p
            .get("verified_refs")
            .or_else(|| p.get("evidence_refs"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        out.push(ConsciousnessStreamEvent {
            event_id: ev.event_id,
            event_type: ev.event_type,
            occurred_at: ev.occurred_at,
            impulse_id: p.get("impulse_id").and_then(|v| v.as_str()).map(String::from),
            impulse_fp: p.get("impulse_fp").and_then(|v| v.as_str()).map(String::from),
            status,
            summary,
            free_energy_score: p
                .get("free_energy_after")
                .or_else(|| p.get("free_energy_before"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            delta_f: p.get("delta_f").and_then(|v| v.as_f64()).unwrap_or(0.0),
            tokens_spent: p.get("tokens_spent").and_then(|v| v.as_u64()).unwrap_or(0),
            evidence_refs,
        });
        if out.len() >= limit.max(1) {
            break;
        }
    }
    out
}

/// 聚合 Token 热力学账本并判定是否触发自动降级保护。
pub fn compute_thermodynamics_ledger(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
) -> TokenThermodynamicsLedger {
    let cutoff = Utc::now() - Duration::hours(24);
    let events = query_consciousness_events(storage, MAX_STREAM_SCAN);
    let mut tokens_used_24h = 0u64;
    let mut ignitions_total = 0usize;
    let mut settled_crystals_total = 0usize;
    let mut tier0_resolved_total = 0usize;
    let mut rumination_quarantined_total = 0usize;
    let mut tier0_negentropy_delta = 0.0f64;
    let mut crystal_negentropy_delta = 0.0f64;
    let mut recent_outcomes: Vec<&str> = Vec::new();

    for ev in &events {
        let in_24h = parse_rfc3339_utc(&ev.occurred_at)
            .map(|ts| ts >= cutoff)
            .unwrap_or(false);
        match ev.event_type.as_str() {
            "consciousness.impulse_staged" => ignitions_total += 1,
            "consciousness.resting_pulse" => {
                if ev.payload.get("outcome").and_then(|v| v.as_str()) == Some("tier0_resolved") {
                    tier0_resolved_total += 1;
                    tier0_negentropy_delta += ev
                        .payload
                        .get("delta_f")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                }
            }
            "consciousness.crystal_settled" => {
                settled_crystals_total += 1;
                crystal_negentropy_delta += ev
                    .payload
                    .get("delta_f")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if in_24h {
                    tokens_used_24h = tokens_used_24h.saturating_add(
                        ev.payload.get("tokens_spent").and_then(|v| v.as_u64()).unwrap_or(0),
                    );
                }
                if recent_outcomes.len() < 2 {
                    recent_outcomes.push("crystal");
                }
            }
            "consciousness.rumination_quarantined" => {
                rumination_quarantined_total += 1;
                if in_24h {
                    tokens_used_24h = tokens_used_24h.saturating_add(
                        ev.payload.get("tokens_spent").and_then(|v| v.as_u64()).unwrap_or(0),
                    );
                }
                if recent_outcomes.len() < 2 {
                    recent_outcomes.push("rumination");
                }
            }
            _ => {}
        }
    }

    let cumulative_negentropy_delta = tier0_negentropy_delta + crystal_negentropy_delta;
    let budget_remaining_24h = cfg.daily_token_budget.saturating_sub(tokens_used_24h);
    let negentropy_yield_per_1k_tok = if tokens_used_24h > 0 {
        round1(cumulative_negentropy_delta * 1000.0 / (tokens_used_24h as f64))
    } else {
        0.0
    };

    let consecutive_ruminations =
        recent_outcomes.len() == 2 && recent_outcomes.iter().all(|s| *s == "rumination");
    let budget_exhausted = cfg.daily_token_budget > 0 && tokens_used_24h >= cfg.daily_token_budget;
    let (auto_downgraded, downgrade_reason) = if budget_exhausted {
        (
            true,
            Some("24h 主动独白 Token 预算已耗尽，自动回落 morning_epiphany".to_string()),
        )
    } else if consecutive_ruminations {
        (
            true,
            Some("连续 2 次无实证反刍触发熔断保护，自动降级 morning_epiphany".to_string()),
        )
    } else {
        (false, None)
    };

    let (open_impulses_count, delivered_epiphanies_total, auto_settled_crystals_total) =
        crate::body::consciousness_context::count_open_impulses_and_deliveries(storage);
    let allostasis = crate::body::consciousness_context::compute_allostasis_calibration(
        storage,
        cfg.ignition_threshold,
    );
    let all_hyps = crate::body::consciousness_hypothesis::list_hypotheses(storage, MAX_STREAM_SCAN);
    let hypotheses_pending = all_hyps.iter().filter(|h| h.status == "pending").count();
    let hypotheses_confirmed = all_hyps.iter().filter(|h| h.status == "confirmed").count();
    let hypotheses_falsified = all_hyps.iter().filter(|h| h.status == "falsified").count();
    let verified_total = hypotheses_confirmed + hypotheses_falsified;
    let prediction_accuracy_pct = if verified_total > 0 {
        round1((hypotheses_confirmed as f64) * 100.0 / (verified_total as f64))
    } else {
        0.0
    };

    TokenThermodynamicsLedger {
        tokens_used_24h,
        daily_token_budget: cfg.daily_token_budget,
        budget_remaining_24h,
        ignitions_total,
        settled_crystals_total,
        auto_settled_crystals_total,
        delivered_epiphanies_total,
        open_impulses_count,
        tier0_resolved_total,
        rumination_quarantined_total,
        cumulative_negentropy_delta: round1(cumulative_negentropy_delta),
        tier0_negentropy_delta: round1(tier0_negentropy_delta),
        crystal_negentropy_delta: round1(crystal_negentropy_delta),
        negentropy_yield_per_1k_tok,
        allostasis_offset: allostasis.offset,
        hypotheses_pending,
        hypotheses_confirmed,
        hypotheses_falsified,
        prediction_accuracy_pct,
        auto_downgraded_to_morning_epiphany: auto_downgraded,
        downgrade_reason,
    }
}

/// 生成意识觉醒中枢全景状态报告。
pub fn consciousness_status_report(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
    stream_limit: usize,
) -> ConsciousnessStatusReport {
    let free_energy = evaluate_free_energy(storage, cfg);
    let thermodynamics = compute_thermodynamics_ledger(storage, cfg);
    let configured_mode = ConsciousnessMode::from_str_lossy(&cfg.mode);
    let effective_mode = if thermodynamics.auto_downgraded_to_morning_epiphany
        && matches!(
            configured_mode,
            ConsciousnessMode::ActiveMonologue | ConsciousnessMode::LocalSubconscious
        )
    {
        ConsciousnessMode::MorningEpiphany
    } else {
        configured_mode
    };
    let staged_epiphany = latest_staged_impulse(storage);
    let preview_refs: &[String] = staged_epiphany
        .as_ref()
        .map(|imp| imp.evidence_refs.as_slice())
        .unwrap_or(free_energy.evidence_refs.as_slice());
    let context_preview =
        crate::body::consciousness_context::hydrate_somatic_context_cards(storage, preview_refs);
    let f_trajectory = crate::body::consciousness_context::build_free_energy_trajectory(
        storage,
        free_energy.free_energy_score,
        16,
    );
    let recent_stream = list_consciousness_stream(storage, stream_limit.clamp(1, 50), None);
    let drivers_dir = crate::body::awaken_driver::resolve_awaken_drivers_dir(&cfg.drivers_dir);
    let drivers = crate::body::awaken_driver::list_awaken_drivers(&drivers_dir).unwrap_or_default();

    let introspection_thread =
        crate::body::consciousness_hypothesis::build_introspection_thread(storage);
    let hypotheses = crate::body::consciousness_hypothesis::list_hypotheses(storage, 12);

    ConsciousnessStatusReport {
        enabled: cfg.enabled,
        configured_mode: configured_mode.as_str().to_string(),
        effective_mode: effective_mode.as_str().to_string(),
        active_driver: cfg.active_driver.clone(),
        ignition_threshold: round1(cfg.ignition_threshold),
        effective_ignition_threshold: free_energy.ignition_threshold,
        allostasis_offset: free_energy.allostasis_offset,
        allostasis_reason: free_energy.allostasis_reason.clone(),
        auto_dispatch_in_daemon: cfg.auto_dispatch_in_daemon,
        network_state: free_energy.network_state.clone(),
        dominant_channel: free_energy.dominant_channel.clone(),
        rumination_cooldown_hours: cfg.rumination_cooldown_hours,
        require_sha256_pin: cfg.require_sha256_pin,
        free_energy,
        thermodynamics,
        staged_epiphany,
        introspection_thread,
        hypotheses,
        context_preview,
        f_trajectory,
        recent_stream,
        drivers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::LinkRecord;

    fn rec(id: &str, content: &str, tags: &[&str]) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(),
            memory_type: "note".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("unit".to_string()),
            source_session: Some("sess-unit".to_string()),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            weight: 0.5,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "unit".to_string(),
            confidence: 0.7,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    fn refs(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|i| format!("mem:{i}")).collect()
    }

    fn store(records: &[MemoryRecord]) -> Storage {
        let storage = Storage::open_in_memory().expect("open sqlite");
        for r in records {
            storage.insert_memory(r).expect("insert memory");
        }
        storage
    }

    #[test]
    fn unrelated_memories_are_not_related() {
        let s = store(&[
            rec("u-a", "alpha banana", &["rev:v1", "src:hook", "fact_key:x"]),
            rec("u-b", "omega zebra", &["rev:v2", "src:hook", "fact_key:x"]),
        ]);
        assert!(!are_memory_refs_related(&s, &refs(&["u-a", "u-b"])));
        // 单条引用永远无法证明“间”关联
        assert!(!are_memory_refs_related(&s, &refs(&["u-a"])));
    }

    #[test]
    fn shared_real_tag_links_and_contradiction_refs_relate() {
        let s = store(&[
            rec("t-a", "alpha banana", &["topic:db", "rev:v1"]),
            rec("t-b", "omega zebra", &["TOPIC:DB", "rev:v9"]),
        ]);
        assert!(are_memory_refs_related(&s, &refs(&["t-a", "t-b"])));

        let mut c1 = rec("c-a", "alpha banana", &[]);
        c1.contradiction_refs = vec!["c-b".to_string()];
        let s2 = store(&[c1, rec("c-b", "omega zebra", &[])]);
        assert!(are_memory_refs_related(&s2, &refs(&["c-a", "c-b"])));

        let s3 = store(&[rec("l-a", "alpha banana", &[]), rec("l-b", "omega zebra", &[])]);
        s3.add_link(&LinkRecord {
            id: None,
            source_type: "memory".to_string(),
            source_id: "l-a".to_string(),
            target_type: "memory".to_string(),
            target_id: "l-b".to_string(),
            relation: "related_to".to_string(),
            confidence: 0.9,
            auto_discovered: false,
            line_number: None,
            snippet: None,
            provenance: Some("unit".to_string()),
            created_at: None,
        })
        .expect("add link");
        assert!(are_memory_refs_related(&s3, &refs(&["l-a", "l-b"])));
    }

    #[test]
    fn shared_domain_term_relates_but_short_or_stop_words_do_not() {
        let s = store(&[
            rec("d-a", "PostgreSQL 备份恢复演练", &[]),
            rec("d-b", "恢复演练 checklist", &[]),
        ]);
        assert!(are_memory_refs_related(&s, &refs(&["d-a", "d-b"])));
        let s2 = store(&[rec("s-a", "the and for 我 ab", &[]), rec("s-b", "the and for 你 ab", &[])]);
        assert!(!are_memory_refs_related(&s2, &refs(&["s-a", "s-b"])));
    }

    fn settle_two(storage: &Storage, a: &str, b: &str, dry_run: bool) -> SettleAwakeningOutcome {
        let cfg = ConsciousnessConfig::default();
        settle_awakening(
            storage,
            &cfg,
            SettleAwakeningInput {
                impulse_id: "imp-unit-none".to_string(),
                monologue_summary: "核验两条记忆之间是否存在真实关联。".to_string(),
                evidence_refs: refs(&[a, b]),
                resolved_conflicts: vec![],
                proposed_memory_note: None,
                expected_prediction: None,
                tokens_spent: 10,
                driver_id: Some("unit".to_string()),
                dry_run,
            },
        )
        .expect("settle")
    }

    #[test]
    fn settle_rejects_two_unrelated_mem_anchors_without_delta_f() {
        let s = store(&[rec("x-a", "alpha banana", &[]), rec("x-b", "omega zebra", &[])]);
        let out = settle_two(&s, "x-a", "x-b", false);
        assert_eq!(out.status, "quarantined_rumination", "{out:?}");
        assert!(!out.accepted);
        assert!(out.crystal_memory_id.is_none());
        assert!(out.reason.contains("孤立"), "{}", out.reason);
    }

    #[test]
    fn settle_accepts_two_related_mem_anchors_without_delta_f() {
        let s = store(&[
            rec("y-a", "alpha banana", &["topic:shared"]),
            rec("y-b", "omega zebra", &["topic:shared"]),
        ]);
        let out = settle_two(&s, "y-a", "y-b", true);
        assert!(out.accepted, "{out:?}");
    }

    #[test]
    fn negentropy_yield_is_zero_when_no_tokens_were_spent() {
        let s = store(&[]);
        let cfg = ConsciousnessConfig::default();
        let ledger = compute_thermodynamics_ledger(&s, &cfg);
        assert_eq!(ledger.tokens_used_24h, 0);
        assert_eq!(ledger.negentropy_yield_per_1k_tok, 0.0);
    }
}
