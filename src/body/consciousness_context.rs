//! RFC 42 v2.0 意识觉醒演进内核：三网耦合突显分诊、变构稳态自标定、具身上下文水合、内感受隐式消解与正交冲突对账
//!
//! 认知神经科学与第一性原理依据：
//! - **Triple-Network Model (Menon, 2011, Trends Cogn. Sci., doi:10.1016/j.tics.2011.08.003)**：
//!   内省独白并非单一 DMN 孤立运转，而是默认模式网络（DMN，背景漂移监测）、突显网络（SN / 前脑岛-背侧前扣带回，
//!   误差显著性分诊与状态切换）与中央执行网络（CEN，外置慢思考大脑）的三网耦合。
//! - **Homeostatic Synaptic Scaling & Allostasis (Turrigiano, 2008, Cell, doi:10.1016/j.cell.2008.05.002;
//!   Sterling, 2012, Physiol. Behav., doi:10.1016/j.physbeh.2011.06.004)**：
//!   点火阈值并非死常数，持续无实证反刍会触发脱敏上调（抑制噪声），高质量实证结晶则小幅敏化下调（有界变构稳态）。
//! - **Interoceptive Inference (Seth, 2013, Trends Cogn. Sci., doi:10.1016/j.tics.2013.09.007)**：
//!   晨间顿悟送达意识工作空间后，若宿主在正常工作中消除了底层失调张力，内感受误差自然回落并完成 0-Token 隐式闭环。

use std::collections::BTreeSet;

use agent_body_sdk::EventQueryFilter;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::body::consciousness::{
    append_consciousness_event, emit_consciousness_telemetry, parse_rfc3339_utc,
    query_consciousness_events, record_crystal_settled_metric, round1, AwakeningImpulse,
    ConsciousnessMode, FreeEnergySnapshot, InspirationBreakdown, MAX_EPIPHANY_BRIEF_BYTES,
    MAX_STREAM_SCAN, RECENT_COOLDOWN_CHECK, TELEMETRY_KIND_CONSCIOUSNESS,
};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM;
use crate::scanner::redactor::{PromptInjectionScanner, SecretRedactor};
use crate::storage::{MemoryRecord, Storage};

/// 外置驱动水合上下文卡片最大条数。
pub const MAX_CONTEXT_CARDS: usize = 8;
/// 外置驱动水合上下文总 UTF-8 字节硬上限（`<= 4 KiB`）。
pub const MAX_CONTEXT_PACK_BYTES: usize = 4096;
/// 内感受隐式消解所需的最小自由能真实降幅（分）。
pub const MIN_INTEROCEPTIVE_DELTA_F: f64 = 4.0;

/// 脱敏防注入的具身证据水合卡片（喂给 `awaken_driver.v1`，消除“只见裸 UUID 不见内容”的失忆潜意识）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SomaticContextCard {
    pub ref_id: String,
    pub kind: String,
    pub title: String,
    pub excerpt: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflict_peers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// 变构稳态自适应阈值标定结果（围绕配置基线 `[-6.0, +12.0]` 有界浮动）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllostasisCalibration {
    pub base_threshold: f64,
    pub effective_threshold: f64,
    pub offset: f64,
    pub reason: String,
}

/// 三网耦合（DMN / Salience Network / Central Executive Network）实时状态与主导通道。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TripleNetworkSalience {
    pub network_state: String,
    pub dominant_channel: String,
}

/// 自由能历史轨迹点（供 CLI / WebUI 绘制 F(t) 演化曲线）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreeEnergyPoint {
    pub occurred_at: String,
    pub free_energy_score: f64,
    pub delta_f: f64,
    pub event_type: String,
}

/// 内感受 0-Token 隐式闭环消解汇总。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InteroceptiveSettleSummary {
    pub settled_count: usize,
    pub settled_ids: Vec<String>,
    pub total_delta_f: f64,
}

fn memory_conflict_key(m: &MemoryRecord) -> Option<&str> {
    m.tags
        .iter()
        .find_map(|t| t.strip_prefix("conflict:").map(str::trim))
        .filter(|s| !s.is_empty())
}

fn sanitize_card_text(raw: &str, max_bytes: usize) -> String {
    let single_line = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    let redacted = SecretRedactor::redact(&single_line);
    let scan = PromptInjectionScanner::scan_and_sanitize(redacted.trim());
    let clean = if scan.suspected {
        "[PROMPT_INJECTION_SANITIZED]".to_string()
    } else {
        scan.sanitized
    };
    truncate_utf8_bytes(clean.trim(), max_bytes)
}

/// 基于近 7 天 `body_consciousness` 真实结晶与反刍记录计算有界变构稳态阈值 $\theta_{\text{eff}}(t)$。
///
/// - 新库或无近 7 天结案记录时：`offset = 0.0`，`effective_threshold == base_threshold`；
/// - 近期存在反刍隔离：每次上调 `+4.0`（最高 `+12.0`），通过突触脱敏抑制无效点火；
/// - 近期零反刍且高收益结晶 `>= 2` 次（`ΔF >= 2.0`）：适度敏化 `-3.0 ~ -6.0`。
pub fn compute_allostasis_calibration(
    storage: &Storage,
    base_threshold: f64,
) -> AllostasisCalibration {
    let base = round1(base_threshold.clamp(10.0, 99.0));
    let cutoff = Utc::now() - Duration::days(7);
    let mut recent_ruminations = 0usize;
    let mut high_yield_crystals = 0usize;
    let mut confirmed_hypotheses = 0usize;

    for ev in query_consciousness_events(storage, RECENT_COOLDOWN_CHECK) {
        let in_window = parse_rfc3339_utc(&ev.occurred_at)
            .map(|ts| ts >= cutoff)
            .unwrap_or(false);
        if !in_window {
            continue;
        }
        match ev.event_type.as_str() {
            "consciousness.rumination_quarantined" => {
                recent_ruminations += 1;
            }
            "consciousness.crystal_settled" => {
                let df = ev
                    .payload
                    .get("delta_f")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if df >= 2.0 {
                    high_yield_crystals += 1;
                }
            }
            "consciousness.hypothesis_verified"
                if ev.payload.get("status").and_then(|v| v.as_str()) == Some("confirmed") =>
            {
                confirmed_hypotheses += 1;
            }
            _ => {}
        }
    }

    let positive_support = high_yield_crystals + confirmed_hypotheses;
    let desensitize = (recent_ruminations.min(3) as f64) * 4.0;
    let sensitize = if recent_ruminations == 0 && positive_support >= 2 {
        -((positive_support.min(3) - 1) as f64) * 3.0
    } else {
        0.0
    };
    let offset = round1((desensitize + sensitize).clamp(-6.0, 12.0));
    let effective = round1((base + offset).clamp(10.0, 99.0));
    let reason = if offset > 0.0 {
        format!(
            "近7d检出 {recent_ruminations} 次无实证反刍，突触脱敏上调阈值 +{offset:.1}"
        )
    } else if offset < 0.0 {
        format!(
            "近7d连续 {high_yield_crystals} 次高收益结晶 / {confirmed_hypotheses} 次假设兑现且零反刍，变构敏化下调阈值 {offset:.1}"
        )
    } else {
        "稳态基线标定（Δθ=0.0）".to_string()
    };

    AllostasisCalibration {
        base_threshold: base,
        effective_threshold: effective,
        offset,
        reason,
    }
}

/// 三网耦合（DMN / SN / CEN）状态与主导认知通道判定。
pub fn classify_triple_network_salience(
    mode: ConsciousnessMode,
    ignited: bool,
    score: f64,
    effective_threshold: f64,
    breakdown: &InspirationBreakdown,
) -> TripleNetworkSalience {
    let network_state = if breakdown.rumination_penalty > 0.0 {
        "refractory_quarantine"
    } else if ignited {
        match mode {
            ConsciousnessMode::SomaticOnly => "autonomic_reflex",
            ConsciousnessMode::MorningEpiphany => "salience_switching",
            ConsciousnessMode::LocalSubconscious | ConsciousnessMode::ActiveMonologue => {
                "cen_engaged"
            }
        }
    } else if breakdown.anti_entropy_defects > 0 || score >= effective_threshold * 0.7 {
        "autonomic_reflex"
    } else {
        "dmn_resting"
    }
    .to_string();

    let dominant_channel = if breakdown.anti_entropy_defects > 0
        && breakdown.open_memory_conflicts == 0
        && breakdown.friction_signals == 0
    {
        "somatic_repair"
    } else if breakdown.open_memory_conflicts > 0
        && breakdown.dissonance_tension >= breakdown.retro_friction_tension
    {
        "conflict_reconciliation"
    } else if breakdown.friction_signals > 0
        && breakdown.retro_friction_tension >= breakdown.serendipity_tension
    {
        "friction_retrospective"
    } else if breakdown.serendipity_pairs > 0 {
        "episodic_synthesis"
    } else if breakdown.dissonance_tension >= 10.0 {
        "somatic_repair"
    } else {
        "homeostatic_calm"
    }
    .to_string();

    TripleNetworkSalience {
        network_state,
        dominant_channel,
    }
}

/// 按突显网络（Salience Network）识别的主导通道生成针对性点火聚焦指令。
pub(crate) fn build_salience_focus_question(after: &FreeEnergySnapshot) -> String {
    let bd = &after.breakdown;
    let directive = match after.dominant_channel.as_str() {
        "conflict_reconciliation" => {
            "主导矛盾为【dACC 记忆冲突对账】：请对照水合卡片甄别“过期/错误副本（归档旧 ID）”与“不同领域/RFC 正交并存（用 coexist:<idA>:<idB> 无损解绑）”，严禁盲目覆盖置顶真相。"
        }
        "friction_retrospective" => {
            "主导矛盾为【程序性复盘减摩】：请锁定近期重复报错或岗位盲区锚点，提炼 1 条可直接阻断复发的最小确定性自愈或防呆规则。"
        }
        "episodic_synthesis" => {
            "主导矛盾为【海马体跨域交汇】：请核查跨类型记忆之间的真实因果桥梁；若仅为表面术语巧合则保持克制不强行拼凑。"
        }
        _ => {
            "主导矛盾为【躯体抗熵稳态】：请仅依据所列宿主实证锚点定位残余漂移并给出最小可验证逆熵动作。"
        }
    };
    let surprisal_note = if bd.falsified_hypotheses > 0 {
        format!("；另检出 {} 条前向假设被证伪（认识论惊奇），请优先复核 hyp:* 卡片修正防呆规则。", bd.falsified_hypotheses)
    } else {
        String::new()
    };
    format!(
        "当前自由能 F={:.1} 越过有效阈值 {:.1} (通道={})：冲突={}、熵缺陷={}、摩擦={}、跨域候选={}。{}{}",
        after.free_energy_score,
        after.ignition_threshold,
        after.dominant_channel,
        bd.open_memory_conflicts,
        bd.anti_entropy_defects,
        bd.friction_signals,
        bd.serendipity_pairs,
        directive,
        surprisal_note
    )
}

/// 生成严格 `<= 280` UTF-8 字节的晨间顿悟单行简报（含可执行 `impulse_id` 与突显通道标签）。
pub(crate) fn build_epiphany_brief_line(
    score: f64,
    impulse_id: &str,
    _impulse_fp: &str,
    channel: &str,
    conflicts: usize,
    friction: usize,
    refs: &[String],
) -> String {
    let ch_tag = match channel {
        "conflict_reconciliation" => "冲突对账",
        "friction_retrospective" => "复盘减摩",
        "episodic_synthesis" => "跨域综合",
        "somatic_repair" => "躯体修复",
        _ => "稳态",
    };
    let sample_refs = refs
        .iter()
        .take(2)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",");
    let raw = format!(
        "[🌅 觉醒顿悟·{ch_tag} F={score:.1} | {impulse_id}] 失调{conflicts}/摩擦{friction} ({sample_refs})；消解自闭或用 awaken_settle {impulse_id} 结案"
    );
    let safe = SecretRedactor::redact(&raw);
    truncate_utf8_bytes(&safe, MAX_EPIPHANY_BRIEF_BYTES)
}

fn select_card_tags(
    mem: &MemoryRecord,
    spark_terms: &std::collections::BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let mut priority = Vec::new();
    let mut normal = Vec::new();
    for raw in &mem.tags {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let safe = sanitize_card_text(t, 48);
        if safe.is_empty() {
            continue;
        }
        if safe.starts_with("conflict:") || safe.starts_with("dmn:") {
            priority.push(safe);
        } else {
            normal.push(safe);
        }
    }
    if let Some(terms) = spark_terms.get(&mem.id) {
        for term in terms {
            let tag = sanitize_card_text(&format!("spark:{term}"), 48);
            if !tag.is_empty() {
                priority.push(tag);
            }
        }
    }
    let mut out = Vec::new();
    for t in priority.into_iter().chain(normal) {
        if !out.contains(&t) {
            out.push(t);
            if out.len() >= 6 {
                break;
            }
        }
    }
    out
}

/// 将裸 `evidence_refs` 水合为脱敏、防注入且总字节 `<= 4 KiB` 的具身上下文卡片集。
pub fn hydrate_somatic_context_cards(
    storage: &Storage,
    evidence_refs: &[String],
) -> Vec<SomaticContextCard> {
    let mut cards = Vec::new();
    let mut total_bytes = 0usize;
    let all_memories = storage.list_all_memories(500).unwrap_or_default();
    let mut spark_terms_by_mem: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for sp in crate::body::consciousness_hypothesis::detect_serendipity_sparks_detailed(storage) {
        spark_terms_by_mem
            .entry(sp.mem_a)
            .or_default()
            .push(sp.anchor_term.clone());
        spark_terms_by_mem
            .entry(sp.mem_b)
            .or_default()
            .push(sp.anchor_term);
    }
    let mut queue: std::collections::VecDeque<String> =
        evidence_refs.iter().map(|s| s.trim().to_string()).collect();
    let mut visited = BTreeSet::new();

    while let Some(raw_ref) = queue.pop_front() {
        if cards.len() >= MAX_CONTEXT_CARDS {
            break;
        }
        let r = raw_ref.trim();
        if r.is_empty() || !visited.insert(r.to_string()) {
            continue;
        }
        let card_opt = if let Some(mem_id) = r.strip_prefix("mem:") {
            let id = mem_id.trim();
            storage
                .get_memory_by_id(id)
                .ok()
                .flatten()
                .or_else(|| all_memories.iter().find(|m| m.id == id).cloned())
                .map(|m| {
                    let peers: Vec<String> = m
                        .contradiction_refs
                        .iter()
                        .map(|p| p.trim().to_string())
                        .filter(|p| !p.is_empty())
                        .take(4)
                        .collect();
                    let kind = if !peers.is_empty() || memory_conflict_key(&m).is_some() {
                        "memory_conflict"
                    } else {
                        "memory"
                    };
                    let raw_title = m
                        .summary
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(m.content.as_str());
                    let tags = select_card_tags(&m, &spark_terms_by_mem);
                    SomaticContextCard {
                        ref_id: r.to_string(),
                        kind: kind.to_string(),
                        title: sanitize_card_text(raw_title, 110),
                        excerpt: sanitize_card_text(&m.content, 260),
                        pinned: m.pinned || m.memory_type == "pinned",
                        conflict_peers: peers,
                        tags,
                    }
                })
        } else if let Some(ckey) = r.strip_prefix("conflict:") {
            let key = ckey.trim();
            let peers: Vec<&MemoryRecord> = all_memories
                .iter()
                .filter(|m| m.status == "active" && memory_conflict_key(m) == Some(key))
                .take(3)
                .collect();
            if peers.is_empty() {
                None
            } else {
                let joined = peers
                    .iter()
                    .map(|m| {
                        format!(
                            "{}({}): {}",
                            m.id,
                            if m.pinned { "pinned" } else { "active" },
                            m.summary.as_deref().unwrap_or(m.content.as_str())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" || ");
                Some(SomaticContextCard {
                    ref_id: r.to_string(),
                    kind: "conflict_group".to_string(),
                    title: sanitize_card_text(&format!("冲突键 {key} ({} 条活跃副本)", peers.len()), 110),
                    excerpt: sanitize_card_text(&joined, 260),
                    pinned: peers.iter().any(|m| m.pinned),
                    conflict_peers: peers.iter().map(|m| m.id.clone()).collect(),
                    tags: vec![sanitize_card_text(&format!("conflict:{key}"), 48)],
                })
            }
        } else if let Some(hyp_id) = r.strip_prefix("hyp:") {
            crate::body::consciousness_hypothesis::find_hypothesis_by_id(storage, hyp_id.trim())
                .map(|h| {
                    let kind = if h.status == "falsified" {
                        "hypothesis_falsified"
                    } else {
                        "hypothesis"
                    };
                    let note = h.verification_note.as_deref().unwrap_or("");
                    SomaticContextCard {
                        ref_id: r.to_string(),
                        kind: kind.to_string(),
                        title: sanitize_card_text(&format!("假设 {} ({})", h.predicate, h.status), 110),
                        excerpt: sanitize_card_text(&format!("{} | {}", h.claim, note), 240),
                        pinned: false,
                        conflict_peers: Vec::new(),
                        tags: vec![sanitize_card_text(&format!("hypothesis:{}", h.status), 48)],
                    }
                })
        } else if let Some(ev_id) = r
            .strip_prefix("retro:")
            .or_else(|| r.strip_prefix("gap:"))
            .or_else(|| r.strip_prefix("receipt:"))
        {
            let id = ev_id.trim();
            storage.provider().event_get(id).ok().flatten().map(|ev| {
                let kind_lbl = ev
                    .payload
                    .get("kind")
                    .or_else(|| ev.payload.get("category"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(ev.event_type.as_str());
                let tool_lbl = ev
                    .payload
                    .get("tool_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let detail_lbl = ev
                    .payload
                    .get("detail")
                    .or_else(|| ev.payload.get("summary"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                SomaticContextCard {
                    ref_id: r.to_string(),
                    kind: "friction_event".to_string(),
                    title: sanitize_card_text(&format!("{kind_lbl} · {tool_lbl}"), 110),
                    excerpt: sanitize_card_text(detail_lbl, 240),
                    pinned: false,
                    conflict_peers: Vec::new(),
                    tags: Vec::new(),
                }
            })
        } else {
            r.strip_prefix("anti_entropy:defects=")
                .map(|def_n| SomaticContextCard {
                    ref_id: r.to_string(),
                    kind: "somatic_defect".to_string(),
                    title: sanitize_card_text(
                        &format!("6 维抗熵增检出 {} 项残余缺陷", def_n.trim()),
                        110,
                    ),
                    excerpt: "可通过 Tier-0 自主修复或 body heal 在 L1 安全包络内收敛漂移。"
                        .to_string(),
                    pinned: false,
                    conflict_peers: Vec::new(),
                    tags: Vec::new(),
                })
        };

        if let Some(card) = card_opt {
            for peer_id in &card.conflict_peers {
                let peer_ref = format!("mem:{}", peer_id.trim());
                if !visited.contains(&peer_ref) {
                    queue.push_back(peer_ref);
                }
            }
            let est_bytes = card.ref_id.len()
                + card.kind.len()
                + card.title.len()
                + card.excerpt.len()
                + card.conflict_peers.iter().map(String::len).sum::<usize>()
                + card.tags.iter().map(String::len).sum::<usize>()
                + 96;
            if total_bytes + est_bytes > MAX_CONTEXT_PACK_BYTES && !cards.is_empty() {
                break;
            }
            total_bytes += est_bytes;
            cards.push(card);
        }
    }

    cards
}

/// 内感受隐式消解（Interoceptive Auto-Settlement）：
/// 当先前已点火（`staged` 或 `brief_delivered`）但尚未人工 `settle` 的脉冲，在后续正常作业中底层失调已被消除
/// （当前 `!after.ignited` 且 `imp.free_energy_before - after.free_energy_score >= 4.0`），自动以 0-Token 结案记入逆熵结晶账本。
pub fn settle_resolved_open_impulses(
    storage: &Storage,
    after: &FreeEnergySnapshot,
    dry_run: bool,
) -> InteroceptiveSettleSummary {
    if dry_run || after.ignited {
        return InteroceptiveSettleSummary::default();
    }
    let events = query_consciousness_events(storage, RECENT_COOLDOWN_CHECK);
    let mut terminal_ids: BTreeSet<String> = BTreeSet::new();
    let mut open_impulses: Vec<AwakeningImpulse> = Vec::new();

    for ev in &events {
        if matches!(
            ev.event_type.as_str(),
            "consciousness.crystal_settled" | "consciousness.rumination_quarantined"
        ) {
            if let Some(id) = ev.payload.get("impulse_id").and_then(|v| v.as_str()) {
                terminal_ids.insert(id.to_string());
            }
        }
    }
    for ev in events {
        if ev.event_type != "consciousness.impulse_staged" {
            continue;
        }
        if let Ok(imp) = serde_json::from_value::<AwakeningImpulse>(ev.payload) {
            if !terminal_ids.contains(&imp.impulse_id) {
                terminal_ids.insert(imp.impulse_id.clone());
                open_impulses.push(imp);
            }
        }
    }

    let mut summary = InteroceptiveSettleSummary::default();
    for imp in open_impulses {
        let delta_f = round1((imp.free_energy_before - after.free_energy_score).max(0.0));
        if delta_f < MIN_INTEROCEPTIVE_DELTA_F {
            continue;
        }
        let auto_summary = format!(
            "内感受隐式闭环：原点火张力已从 F={:.1} 自然回落至 {:.1} (ΔF={delta_f:.1}，0-Token 躯体消解)",
            imp.free_energy_before, after.free_energy_score
        );
        if let Err(err) = append_consciousness_event(
            storage,
            "consciousness.crystal_settled",
            Some(imp.impulse_id.clone()),
            serde_json::json!({
                "impulse_id": imp.impulse_id,
                "impulse_fp": imp.impulse_fp,
                "status": "settled_negentropy",
                "settlement_mode": "interoceptive_auto",
                "monologue_summary": auto_summary,
                "free_energy_before": imp.free_energy_before,
                "free_energy_after": after.free_energy_score,
                "delta_f": delta_f,
                "verified_refs": imp.evidence_refs,
                "unverified_refs": [],
                "conflicts_closed": 0,
                "crystal_memory_id": serde_json::Value::Null,
                "tokens_spent": 0,
                "driver_id": "somatic_interoceptive",
            }),
        ) {
            eprintln!("[Consciousness][WARN] 记录内感受自动消解事件失败: {err}");
            continue;
        }
        record_crystal_settled_metric();
        emit_consciousness_telemetry(
            storage,
            "settle",
            "interoceptive_auto",
            &format!("id={};fp={};df={delta_f:.1}", imp.impulse_id, imp.impulse_fp),
        );
        summary.settled_count += 1;
        summary.total_delta_f = round1(summary.total_delta_f + delta_f);
        summary.settled_ids.push(imp.impulse_id);
    }

    summary
}

/// 冲突收敛与正交误报无损解绑：
/// 1. `coexist:<mem_a>:<mem_b>` / `orthogonal:<mem_a>:<mem_b>`：核验两条活跃记忆确有互相/单向 `contradiction_refs` 后，
///    无损剥离双方误报隔离指针（保留两条正交领域决策均不归档）；
/// 2. `<memory_id>` / `mem:<memory_id>`：归档非置顶旧副本，并清扫幸存活跃对端上的孤儿 `contradiction_refs`；
/// 3. `conflict:<key>` / `<key>`：保留置顶/最新副本，归档旧副本并同步清扫孤儿隔离指针。
pub fn reconcile_conflict_entries(
    storage: &Storage,
    resolved_conflicts: &[String],
    dry_run: bool,
) -> usize {
    if dry_run || resolved_conflicts.is_empty() {
        return 0;
    }
    let memories = storage.list_all_memories(500).unwrap_or_default();
    let mut closed = 0usize;
    let mut retired_ids: Vec<String> = Vec::new();
    let now_iso = Utc::now().to_rfc3339();

    for raw_key in resolved_conflicts {
        let key = raw_key.trim();
        if key.is_empty() {
            continue;
        }

        // 模式 1：正交并存无损解绑 coexist:<id_a>:<id_b>
        if let Some(pair_raw) = key
            .strip_prefix("coexist:")
            .or_else(|| key.strip_prefix("orthogonal:"))
        {
            let mut parts = pair_raw.splitn(2, ':').map(str::trim);
            let id_a = parts.next().unwrap_or("").trim_start_matches("mem:");
            let id_b = parts.next().unwrap_or("").trim_start_matches("mem:");
            if id_a.is_empty() || id_b.is_empty() || id_a == id_b {
                continue;
            }
            let ( Ok(Some(mut rec_a)), Ok(Some(mut rec_b)) ) = (
                storage.get_memory_by_id(id_a),
                storage.get_memory_by_id(id_b),
            ) else {
                continue;
            };
            if rec_a.status != "active" || rec_b.status != "active" {
                continue;
            }
            let a_had_b = rec_a.contradiction_refs.iter().any(|r| r.trim() == id_b);
            let b_had_a = rec_b.contradiction_refs.iter().any(|r| r.trim() == id_a);
            let tag_a_for_b = format!("{}{id_b}", crate::memory::contradiction::COEXIST_TAG_PREFIX);
            let tag_b_for_a = format!("{}{id_a}", crate::memory::contradiction::COEXIST_TAG_PREFIX);
            let a_missing_tag = !rec_a.tags.iter().any(|t| t == &tag_a_for_b);
            let b_missing_tag = !rec_b.tags.iter().any(|t| t == &tag_b_for_a);
            if !a_had_b && !b_had_a && !a_missing_tag && !b_missing_tag {
                continue;
            }
            if a_had_b || a_missing_tag {
                rec_a.contradiction_refs.retain(|r| r.trim() != id_b);
                if a_missing_tag {
                    rec_a.tags.push(tag_a_for_b);
                }
                if rec_a.contradiction_refs.is_empty()
                    && matches!(rec_a.trust_level.as_str(), "low" | "conflicting")
                {
                    rec_a.trust_level = "medium".to_string();
                }
                rec_a.last_verified_at = Some(now_iso.clone());
                if let Err(err) = storage.insert_memory(&rec_a) {
                    eprintln!("[Consciousness][WARN] 正交解绑更新记忆 {id_a} 失败: {err}");
                    continue;
                }
            }
            if b_had_a || b_missing_tag {
                rec_b.contradiction_refs.retain(|r| r.trim() != id_a);
                if b_missing_tag {
                    rec_b.tags.push(tag_b_for_a);
                }
                if rec_b.contradiction_refs.is_empty()
                    && matches!(rec_b.trust_level.as_str(), "low" | "conflicting")
                {
                    rec_b.trust_level = "medium".to_string();
                }
                rec_b.last_verified_at = Some(now_iso.clone());
                if let Err(err) = storage.insert_memory(&rec_b) {
                    eprintln!("[Consciousness][WARN] 正交解绑更新记忆 {id_b} 失败: {err}");
                    continue;
                }
            }
            let ev = AuditEventInput::in_agent(
                "consciousness_verify",
                "memory",
                "memory.conflict.orthogonal_coexist",
            )
            .with_target("memory_pair", format!("{id_a}:{id_b}"))
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "memory_a": id_a,
                "memory_b": id_b,
            }));
            AuditLogger::record_best_effort(storage, ev);
            closed += 1;
            continue;
        }

        // 模式 2：按明确 memory_id 归档旧副本并清理自身与对端孤儿 contradiction_refs
        let maybe_mem_id = key.strip_prefix("mem:").unwrap_or(key).trim();
        if let Some(target_mem) = memories.iter().find(|m| m.id == maybe_mem_id) {
            if !target_mem.pinned
                && target_mem.memory_type != "pinned"
                && target_mem.status == "active"
                && storage.update_memory_status(&target_mem.id, "archived").is_ok()
            {
                if !target_mem.contradiction_refs.is_empty() {
                    let mut cleared = target_mem.clone();
                    cleared.status = "archived".to_string();
                    cleared.contradiction_refs.clear();
                    cleared.last_verified_at = Some(now_iso.clone());
                    if let Err(err) = storage.insert_memory(&cleared) {
                        eprintln!(
                            "[Consciousness][WARN] 清空归档记忆 {} 矛盾引用失败: {err}",
                            target_mem.id
                        );
                    }
                }
                retired_ids.push(target_mem.id.clone());
                closed += 1;
            }
            continue;
        }

        // 模式 3：按 conflict:<key> 保留置顶/最新 1 条，归档其余非 pinned 副本
        let ckey = key.trim_start_matches("conflict:");
        let matches: Vec<MemoryRecord> = memories
            .iter()
            .filter(|m| memory_conflict_key(m) == Some(ckey) && m.status == "active")
            .cloned()
            .collect();
        if matches.len() < 2 {
            continue;
        }
        let mut sorted = matches;
        sorted.sort_by_key(|m| !(m.pinned || m.memory_type == "pinned"));
        for stale in sorted.into_iter().skip(1) {
            if stale.pinned || stale.memory_type == "pinned" {
                continue;
            }
            if storage.update_memory_status(&stale.id, "archived").is_ok() {
                retired_ids.push(stale.id);
                closed += 1;
            }
        }
    }

    if !retired_ids.is_empty() {
        if let Err(err) =
            crate::memory::revision::scrub_retired_contradiction_refs(storage, &retired_ids)
        {
            eprintln!("[Consciousness][WARN] 清扫幸存记忆孤儿矛盾指针失败: {err}");
        }
    }

    closed
}

/// 统计当前未结案开环脉冲数、累计晨间顿悟投递数与内感受自动消解结晶数。
pub fn count_open_impulses_and_deliveries(storage: &Storage) -> (usize, usize, usize) {
    let events = query_consciousness_events(storage, MAX_STREAM_SCAN);
    let mut staged_ids: BTreeSet<String> = BTreeSet::new();
    let mut terminal_ids: BTreeSet<String> = BTreeSet::new();
    let mut delivered_total = 0usize;
    let mut auto_settled_total = 0usize;

    for ev in &events {
        match ev.event_type.as_str() {
            "consciousness.impulse_staged" => {
                if let Some(id) = ev.payload.get("impulse_id").and_then(|v| v.as_str()) {
                    staged_ids.insert(id.to_string());
                }
            }
            "consciousness.brief_delivered" => {
                delivered_total += 1;
            }
            "consciousness.crystal_settled" => {
                if let Some(id) = ev.payload.get("impulse_id").and_then(|v| v.as_str()) {
                    terminal_ids.insert(id.to_string());
                }
                if ev.payload.get("settlement_mode").and_then(|v| v.as_str())
                    == Some("interoceptive_auto")
                {
                    auto_settled_total += 1;
                }
            }
            "consciousness.rumination_quarantined" => {
                if let Some(id) = ev.payload.get("impulse_id").and_then(|v| v.as_str()) {
                    terminal_ids.insert(id.to_string());
                }
            }
            _ => {}
        }
    }
    let open_count = staged_ids.difference(&terminal_ids).count();
    (open_count, delivered_total, auto_settled_total)
}

/// 提取最近 `limit` 个按时间正序排列的自由能演化轨迹点（末尾追加当前实时快照）。
pub fn build_free_energy_trajectory(
    storage: &Storage,
    live_score: f64,
    limit: usize,
) -> Vec<FreeEnergyPoint> {
    let cap = limit.clamp(2, 32);
    let mut pts: Vec<FreeEnergyPoint> = query_consciousness_events(storage, cap * 2)
        .into_iter()
        .filter_map(|ev| {
            let score = ev
                .payload
                .get("free_energy_after")
                .or_else(|| ev.payload.get("free_energy_before"))
                .and_then(|v| v.as_f64())?;
            let df = ev
                .payload
                .get("delta_f")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            Some(FreeEnergyPoint {
                occurred_at: ev.occurred_at,
                free_energy_score: round1(score),
                delta_f: round1(df),
                event_type: ev.event_type,
            })
        })
        .take(cap.saturating_sub(1))
        .collect();
    pts.reverse();
    pts.push(FreeEnergyPoint {
        occurred_at: Utc::now().to_rfc3339(),
        free_energy_score: round1(live_score),
        delta_f: 0.0,
        event_type: "live_now".to_string(),
    });
    pts
}

/// 扫描近 72h `hook_telemetry` 硬错误/未兑现处方与 `fde_gap_signal` 盲区，提炼去重摩擦信号（自动跳过意识自身遥测与已结案锚点）。
pub(crate) fn count_friction_signals_excluding(
    storage: &Storage,
    extra_closed_refs: &BTreeSet<String>,
) -> (usize, Vec<String>) {
    let mut closed_refs: BTreeSet<String> = extra_closed_refs.clone();
    for ev in query_consciousness_events(storage, MAX_STREAM_SCAN) {
        if ev.event_type != "consciousness.crystal_settled" {
            continue;
        }
        if let Some(arr) = ev.payload.get("verified_refs").and_then(|v| v.as_array()) {
            for r in arr.iter().filter_map(|v| v.as_str()) {
                let t = r.trim();
                if t.starts_with("retro:") || t.starts_with("gap:") {
                    closed_refs.insert(t.to_string());
                }
            }
        }
    }

    let mut refs = Vec::new();
    let mut seen_keys: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut count = 0usize;
    let cutoff = Utc::now() - Duration::hours(72);
    let since_iso = Some(cutoff.to_rfc3339());

    // 1. hook_telemetry 中的硬摩擦/错误/反刍告警（跳过自身 kind 防止自激放大）
    let ht_filter = EventQueryFilter {
        stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
        since_iso: since_iso.clone(),
        limit: 0,
        ..Default::default()
    };
    if let Ok(mut rows) = storage.provider().event_query(&ht_filter) {
        rows.reverse();
        for r in rows {
            let ref_key = format!("retro:{}", r.event_id);
            if closed_refs.contains(&ref_key) {
                continue;
            }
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
            let is_friction = matches!(
                outcome.as_str(),
                "error" | "failed" | "harmful" | "unfulfilled" | "regressed" | "stale_rejected" | "tampered"
            ) || (kind == "emp_self_retro"
                && matches!(outcome.as_str(), "gap" | "miss" | "unfulfilled" | "regressed"));
            if is_friction && seen_keys.insert((kind.to_string(), tool.to_string(), outcome)) {
                count += 1;
                if refs.len() < 12 {
                    refs.push(ref_key);
                }
            }
        }
    }

    // 2. FDE 岗位盲区信号
    let gap_filter = EventQueryFilter {
        stream: Some("fde_gap_signal".to_string()),
        since_iso,
        limit: 0,
        ..Default::default()
    };
    if let Ok(mut rows) = storage.provider().event_query(&gap_filter) {
        rows.reverse();
        for r in rows {
            let ref_key = format!("gap:{}", r.event_id);
            if closed_refs.contains(&ref_key) {
                continue;
            }
            let key = r
                .entity_id
                .as_deref()
                .unwrap_or(&r.event_type)
                .to_string();
            if seen_keys.insert(("fde_gap_signal".to_string(), key, r.event_type.clone())) {
                count += 1;
                if refs.len() < 12 {
                    refs.push(ref_key);
                }
            }
        }
    }

    (count, refs)
}
