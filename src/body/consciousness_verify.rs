//! RFC 42 伴随放电（Corollary Discharge）反反刍验真结算器
//!
//! 设计哲学：
//! - 人脑能区分“真实感知”与“脑内自言自语”，靠的是运动神经发射时同步送出的伴随放电副本（Corollary Discharge）。
//! - Agent 本体的每次意识觉醒结案，都必须核验：① 至少 1 个真实宿主 `evidence_refs` 存在；② 零 Prompt 注入与密钥泄露；
//!   ③ 要么自由能真实下降 (`ΔF > 0.5`)，要么给出 `>= 2` 个真实锚点支撑的紧凑可证伪提案。
//! - 未通过验真的长篇散文会被直接判为 `rumination_quarantine`，拒绝写入长期记忆并施加 `rumination_cooldown_hours` 冷却隔离。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::body::consciousness::{
    append_consciousness_event, compute_impulse_fp, emit_consciousness_telemetry,
    evaluate_free_energy, parse_rfc3339_utc, query_consciousness_events,
    record_crystal_settled_metric, record_rumination_blocked_metric, record_tokens_spent_metric,
    round1, AwakeningImpulse, ConsciousnessMode, ConsciousnessStatusReport,
    ConsciousnessStreamEvent, TokenThermodynamicsLedger, MAX_EPIPHANY_BRIEF_BYTES,
    MAX_STREAM_SCAN, RECENT_COOLDOWN_CHECK,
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

fn memory_conflict_tags(m: &MemoryRecord) -> BTreeSet<&str> {
    m.tags
        .iter()
        .filter_map(|t| t.strip_prefix("conflict:").map(str::trim))
        .filter(|s| !s.is_empty())
        .collect()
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

/// 严格遵守“宁缺毋滥”：仅扫描 active 记忆，稀有度 IDF 护栏 (2..=4 条)，跨 >=2 种类型且无共同 conflict:* 标签。
pub(crate) fn detect_serendipity_sparks(storage: &Storage) -> (usize, Vec<String>) {
    let active: Vec<_> = storage
        .list_all_memories(500)
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m.status == "active")
        .take(80)
        .collect();
    if active.len() < 2 {
        return (0, Vec::new());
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
        "version", "branch", "commit", "change", "changes", "failed", "passed", "enabled",
        "disabled", "return", "string", "number", "object", "array", "field", "fields",
        "已经完成", "需要注意", "默认配置", "当前系统", "执行结果", "相关内容",
    ]
    .into_iter()
    .collect();

    let mut anchors: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, m) in active.iter().enumerate() {
        for term in extract_spark_terms(&m.content, &stop) {
            anchors.entry(term).or_default().push(idx);
        }
    }

    let mut pairs = 0usize;
    let mut refs = Vec::new();
    for (_anchor, hits) in anchors {
        if hits.len() < 2 || hits.len() > 4 {
            continue;
        }
        let distinct_types: BTreeSet<&str> =
            hits.iter().map(|&i| active[i].memory_type.as_str()).collect();
        if distinct_types.len() < 2 {
            continue;
        }
        let mut has_shared_conflict = false;
        let tag_sets: Vec<BTreeSet<&str>> =
            hits.iter().map(|&i| memory_conflict_tags(&active[i])).collect();
        'outer: for i in 0..tag_sets.len() {
            for j in (i + 1)..tag_sets.len() {
                if tag_sets[i].intersection(&tag_sets[j]).next().is_some() {
                    has_shared_conflict = true;
                    break 'outer;
                }
            }
        }
        if has_shared_conflict {
            continue;
        }
        pairs += 1;
        if refs.len() < 4 {
            refs.push(format!("mem:{}", active[hits[0]].id));
            refs.push(format!("mem:{}", active[hits[1]].id));
        }
        if pairs >= 4 {
            break;
        }
    }
    refs.sort();
    refs.dedup();
    (pairs, refs)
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

fn close_resolved_conflicts(storage: &Storage, resolved_conflicts: &[String], dry_run: bool) -> usize {
    if dry_run || resolved_conflicts.is_empty() {
        return 0;
    }
    // `list_all_memories` 已按 updated_at DESC 排序；仅处理 active 状态
    let memories = storage.list_all_memories(500).unwrap_or_default();
    let mut closed = 0usize;
    for raw_key in resolved_conflicts {
        let key = raw_key.trim();
        if key.is_empty() {
            continue;
        }
        // 支持直接传 memory_id 或 conflict:<key>
        if let Some(target_mem) = memories.iter().find(|m| m.id == key) {
            if !target_mem.pinned
                && target_mem.memory_type != "pinned"
                && target_mem.status == "active"
                && storage.update_memory_status(&target_mem.id, "archived").is_ok()
            {
                closed += 1;
            }
            continue;
        }
        let ckey = key.trim_start_matches("conflict:");
        let matches: Vec<MemoryRecord> = memories
            .iter()
            .filter(|m| memory_conflict_key(m) == Some(ckey) && m.status == "active")
            .cloned()
            .collect();
        if matches.len() < 2 {
            continue;
        }
        // 稳定排序：pinned 优先置顶，其次保留最新 updated_at 的 1 条，归档较旧非 pinned 副本
        let mut sorted = matches;
        sorted.sort_by_key(|m| !(m.pinned || m.memory_type == "pinned"));
        for stale in sorted.into_iter().skip(1) {
            if stale.pinned || stale.memory_type == "pinned" {
                continue;
            }
            if storage.update_memory_status(&stale.id, "archived").is_ok() {
                closed += 1;
            }
        }
    }
    closed
}

/// 执行伴随放电验真结算：区分“真实逆熵结晶”与“无实证反刍空想”。
pub fn settle_awakening(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
    input: SettleAwakeningInput,
) -> Result<SettleAwakeningOutcome> {
    let impulse_opt = find_impulse_by_id(storage, &input.impulse_id);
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
    if is_impulse_already_settled(storage, &input.impulse_id) {
        return Ok(SettleAwakeningOutcome {
            impulse_id: input.impulse_id,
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
                Some(input.impulse_id.clone()),
                serde_json::json!({
                    "impulse_id": input.impulse_id,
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
                &format!("id={};fp={impulse_fp}", input.impulse_id),
            );
        }
        return Ok(SettleAwakeningOutcome {
            impulse_id: input.impulse_id,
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

    // 3. 若传入 resolved_conflicts 且非 dry_run，安全关闭非 pinned 旧冲突副本并重算自由能
    let conflicts_closed = if !verified_refs.is_empty() {
        close_resolved_conflicts(storage, &input.resolved_conflicts, input.dry_run)
    } else {
        0
    };
    let after_eval = if conflicts_closed > 0 {
        evaluate_free_energy(storage, cfg)
    } else {
        current_before
    };
    let delta_f = round1((f_before - after_eval.free_energy_score).max(0.0));
    let summary_chars = safe_summary.chars().count();

    // 4. 反反刍判据：至少 1 个真实锚点，且满足 (ΔF > 0.5) 或 (>=2 真实锚点且非长篇散文 <=600 字)
    let is_genuine_negentropy = !verified_refs.is_empty()
        && summary_chars >= 6
        && (delta_f > 0.5 || (verified_refs.len() >= 2 && summary_chars <= 600));

    if !is_genuine_negentropy {
        let cooldown_until =
            (Utc::now() + Duration::hours(cfg.rumination_cooldown_hours.max(1) as i64)).to_rfc3339();
        let reason = if verified_refs.is_empty() {
            "无有效宿主实证锚点 (verified_refs=0)，判定为无锚点反刍空想，拒绝污染长期记忆并进入冷却隔离"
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
                Some(input.impulse_id.clone()),
                serde_json::json!({
                    "impulse_id": input.impulse_id,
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
                &format!("id={};fp={impulse_fp};vrefs={};df={delta_f:.1}", input.impulse_id, verified_refs.len()),
            );
        }

        return Ok(SettleAwakeningOutcome {
            impulse_id: input.impulse_id,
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
            cooldown_until: Some(cooldown_until),
            reason,
            monologue_summary: safe_summary,
        });
    }

    // 5. 真逆熵结晶：落盘 MonologueCrystal 与可选经验记忆（绝不静默篡改 pinned 记忆）
    let mut crystal_memory_id: Option<String> = None;
    if !input.dry_run {
        if let Some(ref note) = safe_note {
            let content = format!(
                "[DMN 觉醒结晶 | {impulse_fp}] {note}\n验证锚点: {}\n自由能变化: ΔF={delta_f:.1}",
                verified_refs.join(", ")
            );
            let mm = MemoryManager::new(storage.clone());
            if let Ok(mid) = mm.add(
                "experience",
                &content,
                Some(&safe_summary),
                Some("body:consciousness"),
                vec!["dmn".to_string(), "negentropy".to_string()],
            ) {
                crystal_memory_id = Some(mid);
            }
        }
        if let Err(err) = append_consciousness_event(
            storage,
            "consciousness.crystal_settled",
            Some(input.impulse_id.clone()),
            serde_json::json!({
                "impulse_id": input.impulse_id,
                "impulse_fp": impulse_fp,
                "status": "settled_negentropy",
                "monologue_summary": safe_summary,
                "free_energy_before": f_before,
                "free_energy_after": after_eval.free_energy_score,
                "delta_f": delta_f,
                "verified_refs": verified_refs,
                "unverified_refs": unverified_refs,
                "conflicts_closed": conflicts_closed,
                "crystal_memory_id": crystal_memory_id,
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
                "id={};fp={impulse_fp};vrefs={};df={delta_f:.1};tok={}",
                input.impulse_id,
                verified_refs.len(),
                input.tokens_spent
            ),
        );
    }

    Ok(SettleAwakeningOutcome {
        impulse_id: input.impulse_id,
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

/// 按 `impulse_id` 查找历史上已签发的脉冲（无论是否已在简报中投递）。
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
            if imp.impulse_id == target {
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
    let mut cumulative_negentropy_delta = 0.0f64;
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
                    cumulative_negentropy_delta += ev
                        .payload
                        .get("delta_f")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                }
            }
            "consciousness.crystal_settled" => {
                settled_crystals_total += 1;
                cumulative_negentropy_delta += ev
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

    let budget_remaining_24h = cfg.daily_token_budget.saturating_sub(tokens_used_24h);
    let negentropy_yield_per_1k_tok = if tokens_used_24h > 0 {
        round1(cumulative_negentropy_delta * 1000.0 / (tokens_used_24h as f64))
    } else if cumulative_negentropy_delta > 0.0 {
        round1(cumulative_negentropy_delta)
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

    TokenThermodynamicsLedger {
        tokens_used_24h,
        daily_token_budget: cfg.daily_token_budget,
        budget_remaining_24h,
        ignitions_total,
        settled_crystals_total,
        tier0_resolved_total,
        rumination_quarantined_total,
        cumulative_negentropy_delta: round1(cumulative_negentropy_delta),
        negentropy_yield_per_1k_tok,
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
    let recent_stream = list_consciousness_stream(storage, stream_limit.clamp(1, 50), None);
    let drivers_dir = crate::body::awaken_driver::resolve_awaken_drivers_dir(&cfg.drivers_dir);
    let drivers = crate::body::awaken_driver::list_awaken_drivers(&drivers_dir).unwrap_or_default();

    ConsciousnessStatusReport {
        enabled: cfg.enabled,
        configured_mode: configured_mode.as_str().to_string(),
        effective_mode: effective_mode.as_str().to_string(),
        active_driver: cfg.active_driver.clone(),
        ignition_threshold: round1(cfg.ignition_threshold),
        rumination_cooldown_hours: cfg.rumination_cooldown_hours,
        require_sha256_pin: cfg.require_sha256_pin,
        free_energy,
        thermodynamics,
        staged_epiphany,
        recent_stream,
        drivers,
    }
}
