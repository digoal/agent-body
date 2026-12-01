//! Phase 94: 处方归因分析（DiD · 净贡献）
//!
//! Phase 92 的诚实性纪律第 5 条写着「**无对照组**——前后对比不是 A/B」。
//! 于是「处方推送后浪费下降了」只能说明**相关**，回答不了：
//!
//! > 这个降幅到底是处方带来的，还是 Agent 自己调整 / 会话自然漂移？
//!
//! 本 Phase 补上对照组，用**观察性双重差分（Difference-in-Differences）**做归因：
//!
//! ```text
//!                  before 窗         after 窗
//!   处理组 T       命中率 t0    →    命中率 t1     （被处方针对的动作形态）
//!   对照组 C       命中率 c0    →    命中率 c1     （同期同会话、未被任何处方针对的同口径形态）
//!
//!   DiD = (t1 - t0) - (c1 - c0)
//! ```
//!
//! DiD 为负说明「处理组降得比对照组多」，那部分才是与处方相关的净降幅。
//!
//! ## 诚实性纪律（严守，否则就是在自欺）
//!
//! 1. **无随机化**——这是观察性准实验，不是随机 A/B；结论只能表述为「与处方相关的净降幅」，
//!    不能表述为「处方导致的降幅」。
//! 2. **偏向低估**——若对照组同期也在改善，净差会被抵消；宁可判 `not_attributed`，也不虚报贡献。
//! 3. **对照必须自己会「犯」**——对照组在 before 窗零命中的形态提供不了反事实信号，直接排除。
//! 4. **排除污染**——同窗内被其它处方针对过的形态不得充当对照组。
//! 5. **同窗同期同口径**——处理组与对照组用同一套指纹级统计函数重算，窗口等长。
//! 6. **样本门槛**——处理组沿用 Phase 92 门槛；对照组 before/after 各需 ≥5 次调用。
//! 7. **无对照即不下结论**——会话只有单一动作形态时判 `insufficient_control`，不拿自己当对照。
//!
//! 边界：只读聚合 + 无账本写入；不改配置、不阻断动作；
//! 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::audit::eagle::effect::{
    RemedyEffect, EFFECT_WINDOW_SECS, MIN_AFTER_SAMPLES, MIN_BEFORE_SAMPLES,
};
use crate::storage::models::AuditEventRecord;
use crate::storage::Storage;

/// 归因显著性阈值：处理组相对对照组的命中率净差（10 个百分点）
pub const ATTRIBUTION_DELTA_THRESHOLD: f64 = 0.10;

/// 对照组在 before / after 窗各自所需的最小调用数
pub const MIN_CONTROL_SAMPLES: u64 = 5;

/// 单条处方的归因结论
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AttributionResult {
    /// 关联的疗效记录 ID
    pub effect_id: String,
    /// 会话 ID
    pub conv_id: String,
    /// Agent ID
    pub agent_id: String,
    /// 浪费形态：repeat_call / retry_after_failure / zero_hit_recall
    pub kind: String,
    /// 处理组动作指纹（`category:action`）
    pub action_fingerprint: String,
    /// 对照组动作指纹（无对照时为空）
    pub control_fingerprint: String,
    /// 对照口径：`same_category` / `same_scope` / `none`
    pub control_scope: String,
    /// 处理组 before 窗命中 / 基数
    pub treatment_before_hits: u64,
    pub treatment_before_calls: u64,
    /// 处理组 after 窗命中 / 基数
    pub treatment_after_hits: u64,
    pub treatment_after_calls: u64,
    /// 对照组 before 窗命中 / 基数
    pub control_before_hits: u64,
    pub control_before_calls: u64,
    /// 对照组 after 窗命中 / 基数
    pub control_after_hits: u64,
    pub control_after_calls: u64,
    /// 处理组命中率变化（after − before）
    pub treatment_delta: f64,
    /// 对照组命中率变化（after − before）
    pub control_delta: f64,
    /// 双重差分估计（treatment_delta − control_delta）
    pub did_estimate: f64,
    /// 判定：`attributed` / `not_attributed` / `contradicted` / `insufficient_control` /
    ///       `insufficient_data` / `pending`
    pub verdict: String,
    /// 判定说明（含数字）
    pub note: String,
    /// 口径声明
    pub basis_note: String,
}

/// 归因汇总
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AttributionSummary {
    /// 参与归因的处方数
    pub total: u64,
    /// 可归因于处方（净降幅显著）
    pub attributed: u64,
    /// 无法与对照漂移区分
    pub not_attributed: u64,
    /// 反向：对照组降幅更大
    pub contradicted: u64,
    /// 无合格对照组
    pub insufficient_control: u64,
    /// 处理组样本不足
    pub insufficient_data: u64,
    /// after 窗未走满
    pub pending: u64,
    /// 本窗口内无会话事件而跳过
    pub skipped: u64,
    /// 可判定样本中的净贡献率（attributed / 可判定）
    pub attribution_rate: f64,
    /// 可判定样本的平均净差
    pub avg_did: f64,
}

/// 判定排序权重（越小越优先展示）
fn verdict_rank(verdict: &str) -> u8 {
    match verdict {
        "attributed" => 0,
        "contradicted" => 1,
        "not_attributed" => 2,
        "insufficient_control" => 3,
        "insufficient_data" => 4,
        _ => 5,
    }
}

/// 命中率（命中 / 基数）
fn rate(hits: u64, calls: u64) -> f64 {
    if calls == 0 {
        0.0
    } else {
        hits as f64 / calls as f64
    }
}

/// 命中率的紧凑写法：`12.5%(1/8)`
pub fn fmt_rate(hits: u64, calls: u64) -> String {
    format!("{:.1}%({}/{})", rate(hits, calls) * 100.0, hits, calls)
}

/// 百分点差值的紧凑写法（带符号）
fn fmt_pp(delta: f64) -> String {
    format!("{:+.1}pp", delta * 100.0)
}

/// 指纹级作用域事件：给定形态与指纹，返回窗口内属于该指纹的全部动作事件
///
/// **Phase 94/95 共用的唯一事件过滤实现**——DiD 命中率统计（`fingerprint_stats`）
/// 与 token 成本统计（`fingerprint_token_stats`）必须走同一套过滤规则，
/// 否则「处理组/对照组」与「token 口径」会各说各话。
pub(crate) fn scoped_events<'a>(
    events: &[&'a AuditEventRecord],
    kind: &str,
    fingerprint: &str,
    from_ts: i64,
    to_ts: i64,
) -> Vec<&'a AuditEventRecord> {
    use crate::audit::eagle::efficiency::{scope_of, Scope};

    let (want_cat, want_action) = match fingerprint.split_once(':') {
        Some((c, a)) => (c.to_string(), a.to_string()),
        None => (String::new(), fingerprint.to_string()),
    };

    events
        .iter()
        .copied()
        .filter(|ev| {
            let ts = crate::audit::eagle::effect::event_ts(&ev.created_at).unwrap_or(0);
            ts >= from_ts && ts < to_ts && scope_of(&ev.category) == Scope::Action
        })
        .filter(|ev| match kind {
            "zero_hit_recall" => ev.category == "memory_recall" && ev.action == want_action,
            "repeat_call" | "retry_after_failure" => {
                ev.category == want_cat && ev.action == want_action
            }
            _ => false,
        })
        .collect()
}

/// 单个事件的 token 估算（Phase 90 浪费点口径）：`est_tokens` 优先，缺失时回退 `out_bytes / 4`
pub(crate) fn event_est_tokens(ev: &AuditEventRecord) -> u64 {
    if let Some(t) = ev
        .before_after_delta
        .get("est_tokens")
        .and_then(|v| v.as_u64())
    {
        return t;
    }
    ev.before_after_delta
        .get("out_bytes")
        .and_then(|v| v.as_u64())
        .map(|b| b / 4)
        .unwrap_or(0)
}

/// 指纹级 token 成本统计（Phase 95）：返回窗口内该指纹的 (token 合计, 调用数)
///
/// 与 `fingerprint_stats` 共用 `scoped_events`，保证 token 口径与 DiD 口径同源。
/// 聚合口径（`large_output`）没有单一指纹 → 调用数为 0 → token 不可估。
pub(crate) fn fingerprint_token_stats(
    events: &[&AuditEventRecord],
    kind: &str,
    fingerprint: &str,
    from_ts: i64,
    to_ts: i64,
) -> (u64, u64) {
    let scoped = scoped_events(events, kind, fingerprint, from_ts, to_ts);
    let mut total = 0u64;
    for ev in &scoped {
        total += event_est_tokens(ev);
    }
    (total, scoped.len() as u64)
}

/// 指纹级统计：给定形态与指纹，返回窗口内的 (命中数, 调用数)
///
/// 口径与 Phase 92 的 `window_stats` 对齐，但**严格限定到单一指纹**——
/// 处理组与对照组必须用同一套函数重算，口径一致性是 DiD 的前提。
///
/// `large_output` 是聚合口径、没有单一指纹，无法构造同口径对照，返回 `None`。
fn fingerprint_stats(
    events: &[&AuditEventRecord],
    kind: &str,
    fingerprint: &str,
    from_ts: i64,
    to_ts: i64,
) -> Option<(u64, u64)> {
    let scoped = scoped_events(events, kind, fingerprint, from_ts, to_ts);

    let hits = match kind {
        "repeat_call" => {
            let mut groups: BTreeMap<String, Vec<i64>> = BTreeMap::new();
            for ev in &scoped {
                if ev.target_id.is_empty() {
                    continue;
                }
                groups
                    .entry(ev.target_id.clone())
                    .or_default()
                    .push(crate::audit::eagle::effect::event_ts(&ev.created_at).unwrap_or(0));
            }
            let mut hits = 0u64;
            for ts_list in groups.values_mut() {
                ts_list.sort_unstable();
                for pair in ts_list.windows(2) {
                    let gap = pair[1] - pair[0];
                    if (0..=EFFECT_WINDOW_SECS).contains(&gap) {
                        hits += 1;
                    }
                }
            }
            hits
        }
        "retry_after_failure" => {
            let mut groups: BTreeMap<String, (u64, u64)> = BTreeMap::new();
            for ev in &scoped {
                let entry = groups.entry(ev.target_id.clone()).or_insert((0, 0));
                entry.1 += 1;
                if ev.outcome == "failed" || ev.outcome == "blocked" {
                    entry.0 += 1;
                }
            }
            groups
                .values()
                .filter(|(failures, calls)| *failures > 0 && *calls >= 2)
                .map(|(_, calls)| calls - 1)
                .sum()
        }
        "zero_hit_recall" => scoped
            .iter()
            .filter(|ev| {
                ev.before_after_delta
                    .get("hits")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    == 0
            })
            .count() as u64,
        _ => return None,
    };

    Some((hits, scoped.len() as u64))
}

/// 对照组候选
struct ControlCandidate {
    fingerprint: String,
    same_category: bool,
    before_hits: u64,
    before_calls: u64,
    after_hits: u64,
    after_calls: u64,
}

/// 在候选中选出对照组：同类别优先，其次样本量最大，再按指纹名定序保证可复算
fn pick_control(candidates: &[ControlCandidate]) -> Option<&ControlCandidate> {
    candidates
        .iter()
        .filter(|c| c.same_category)
        .max_by(|a, b| {
            let sa = a.before_calls + a.after_calls;
            let sb = b.before_calls + b.after_calls;
            sa.cmp(&sb).then_with(|| b.fingerprint.cmp(&a.fingerprint))
        })
        .or_else(|| {
            candidates
                .iter()
                .filter(|c| !c.same_category)
                .max_by(|a, b| {
                    let sa = a.before_calls + a.after_calls;
                    let sb = b.before_calls + b.after_calls;
                    sa.cmp(&sb).then_with(|| b.fingerprint.cmp(&a.fingerprint))
                })
        })
}
/// 对单条处方做归因（借用版）
///
/// - `events`：该会话的审计事件
/// - `effect`：待归因的处方疗效记录
/// - `siblings`：同一会话的其它处方（用于排除被污染的对照组形态）
/// - `now_ts`：当前时刻
pub fn attribute_effect_refs(
    events: &[&AuditEventRecord],
    effect: &RemedyEffect,
    siblings: &[&RemedyEffect],
    now_ts: i64,
) -> AttributionResult {
    use crate::audit::eagle::efficiency::{scope_of, Scope};

    let (b_from, b_to) = crate::audit::eagle::effect::before_window(effect.pushed_ts);
    let (a_from, a_to) = crate::audit::eagle::effect::after_window(effect.pushed_ts);

    let mut out = AttributionResult {
        effect_id: effect.effect_id.clone(),
        conv_id: effect.conv_id.clone(),
        agent_id: effect.agent_id.clone(),
        kind: effect.kind.clone(),
        action_fingerprint: effect.action_fingerprint.clone(),
        control_scope: "none".to_string(),
        ..Default::default()
    };

    if now_ts < a_to {
        out.verdict = "pending".to_string();
        out.note = format!("after 观测窗还差 {}s 走满，暂不归因", a_to - now_ts);
        out.basis_note = format!(
            "口径：处理组与对照组均按同一指纹级统计重算（窗口等长 {}s）｜after 窗未走满即不下结论",
            EFFECT_WINDOW_SECS
        );
        return out;
    }

    // 聚合口径（large_output）没有单一指纹 → 没有同口径对照，不归因
    if effect.kind == "large_output" || effect.action_fingerprint.is_empty() {
        out.verdict = "insufficient_control".to_string();
        out.note = "该形态为聚合口径（无单一动作指纹），无法构造同口径对照组，不做归因".to_string();
        out.basis_note = "口径：处理组与对照组均按同一指纹级统计重算｜聚合口径无对照".to_string();
        return out;
    }

    let Some((t_b_hits, t_b_calls)) =
        fingerprint_stats(events, &effect.kind, &effect.action_fingerprint, b_from, b_to)
    else {
        out.verdict = "insufficient_data".to_string();
        out.note = "处理组口径无法重算（形态不支持指纹级统计），不归因".to_string();
        out.basis_note = "口径：处理组与对照组均按同一指纹级统计重算｜该形态无指纹级口径，无法构造对照组".to_string();
        return out;
    };
    let Some((t_a_hits, t_a_calls)) =
        fingerprint_stats(events, &effect.kind, &effect.action_fingerprint, a_from, a_to)
    else {
        out.verdict = "insufficient_data".to_string();
        out.note = "处理组口径无法重算（形态不支持指纹级统计），不归因".to_string();
        out.basis_note = "口径：处理组与对照组均按同一指纹级统计重算｜该形态无指纹级口径，无法构造对照组".to_string();
        return out;
    };

    out.treatment_before_hits = t_b_hits;
    out.treatment_before_calls = t_b_calls;
    out.treatment_after_hits = t_a_hits;
    out.treatment_after_calls = t_a_calls;

    if t_b_calls < MIN_BEFORE_SAMPLES || t_a_calls < MIN_AFTER_SAMPLES {
        out.verdict = "insufficient_data".to_string();
        out.note = format!(
            "处理组样本不足（before 基数 {}，after 基数 {}，门槛 {}/{}），不归因",
            t_b_calls, t_a_calls, MIN_BEFORE_SAMPLES, MIN_AFTER_SAMPLES
        );
        out.basis_note = format!(
            "口径：处理组与对照组均按同一指纹级统计重算（窗口等长 {}s）｜处理组门槛 before ≥{} / after ≥{}｜观察性 DiD，无随机化，偏向低估归因",
            EFFECT_WINDOW_SECS, MIN_BEFORE_SAMPLES, MIN_AFTER_SAMPLES
        );
        return out;
    }

    // ── 对照组构造 ──
    // 排除被污染的形态：处理组自身 + 同窗内其它处方针对过的形态
    let mut excluded: BTreeSet<String> = BTreeSet::new();
    excluded.insert(effect.action_fingerprint.clone());
    for s in siblings {
        if s.conv_id != effect.conv_id {
            continue;
        }
        if s.pushed_ts < b_from || s.pushed_ts > a_to {
            continue;
        }
        if s.action_fingerprint.is_empty() {
            continue;
        }
        excluded.insert(s.action_fingerprint.clone());
    }

    let treat_cat = effect
        .action_fingerprint
        .split_once(':')
        .map(|(c, _)| c.to_string())
        .unwrap_or_default();

    let mut candidate_fps: BTreeSet<String> = BTreeSet::new();
    for ev in events {
        let ts = crate::audit::eagle::effect::event_ts(&ev.created_at).unwrap_or(0);
        if ts < b_from || ts >= a_to {
            continue;
        }
        if scope_of(&ev.category) != Scope::Action {
            continue;
        }
        let fp = format!("{}:{}", ev.category, ev.action);
        if excluded.contains(&fp) {
            continue;
        }
        candidate_fps.insert(fp);
    }

    let mut candidates: Vec<ControlCandidate> = Vec::new();
    for fp in candidate_fps {
        let Some((b_hits, b_calls)) = fingerprint_stats(events, &effect.kind, &fp, b_from, b_to)
        else {
            continue;
        };
        let Some((a_hits, a_calls)) = fingerprint_stats(events, &effect.kind, &fp, a_from, a_to)
        else {
            continue;
        };
        // 对照组必须自己会「犯」：before 窗零命中 → 提供不了反事实信号
        if b_calls < MIN_CONTROL_SAMPLES
            || a_calls < MIN_CONTROL_SAMPLES
            || b_hits == 0
        {
            continue;
        }
        let same_category = fp.split_once(':').map(|(c, _)| c == treat_cat).unwrap_or(false);
        candidates.push(ControlCandidate {
            fingerprint: fp,
            same_category,
            before_hits: b_hits,
            before_calls: b_calls,
            after_hits: a_hits,
            after_calls: a_calls,
        });
    }

    let Some(control) = pick_control(&candidates) else {
        out.verdict = "insufficient_control".to_string();
        out.note = format!(
            "会话内无合格对照（同窗未被处方的形态不足 {} 次调用，或其 before 窗零命中），不归因",
            MIN_CONTROL_SAMPLES
        );
        out.basis_note = format!(
            "口径：处理组与对照组均按同一指纹级统计重算｜对照门槛 before/after 各 ≥{} 次调用且 before 命中 ≥1｜观察性 DiD，无随机化，偏向低估归因",
            MIN_CONTROL_SAMPLES
        );
        return out;
    };

    out.control_fingerprint = control.fingerprint.clone();
    out.control_scope = if control.same_category {
        "same_category".to_string()
    } else {
        "same_scope".to_string()
    };
    out.control_before_hits = control.before_hits;
    out.control_before_calls = control.before_calls;
    out.control_after_hits = control.after_hits;
    out.control_after_calls = control.after_calls;

    let t_before = rate(t_b_hits, t_b_calls);
    let t_after = rate(t_a_hits, t_a_calls);
    let c_before = rate(control.before_hits, control.before_calls);
    let c_after = rate(control.after_hits, control.after_calls);

    out.treatment_delta = t_after - t_before;
    out.control_delta = c_after - c_before;
    out.did_estimate = out.treatment_delta - out.control_delta;

    out.verdict = if out.did_estimate <= -ATTRIBUTION_DELTA_THRESHOLD && out.treatment_delta < 0.0 {
        "attributed".to_string()
    } else if out.did_estimate >= ATTRIBUTION_DELTA_THRESHOLD {
        "contradicted".to_string()
    } else {
        "not_attributed".to_string()
    };

    out.note = format!(
        "处理组 {} → {}（{}）；对照组 {} → {}（{}）；净差 {}（门槛 {}pp）",
        fmt_rate(t_b_hits, t_b_calls),
        fmt_rate(t_a_hits, t_a_calls),
        fmt_pp(out.treatment_delta),
        fmt_rate(control.before_hits, control.before_calls),
        fmt_rate(control.after_hits, control.after_calls),
        fmt_pp(out.control_delta),
        fmt_pp(out.did_estimate),
        (ATTRIBUTION_DELTA_THRESHOLD * 100.0) as i64
    );
    out.basis_note = format!(
        "口径：处理组与对照组均按同一指纹级统计重算（窗口等长 {}s）｜对照={}｜观察性 DiD，无随机化，设计偏向低估归因",
        EFFECT_WINDOW_SECS,
        if control.same_category {
            "同期同会话同类别"
        } else {
            "同期同会话异类别（可比性弱于同类别）"
        }
    );

    out
}

/// 对单条处方做归因（拥有版）
pub fn attribute_effect(
    events: &[AuditEventRecord],
    effect: &RemedyEffect,
    siblings: &[RemedyEffect],
    now_ts: i64,
) -> AttributionResult {
    let refs: Vec<&AuditEventRecord> = events.iter().collect();
    let sibling_refs: Vec<&RemedyEffect> = siblings.iter().collect();
    attribute_effect_refs(&refs, effect, &sibling_refs, now_ts)
}

/// 对一批处方做归因（借用版，按会话分组）
///
/// `events` 为窗口内事件；某处方的会话在窗口内无事件时跳过并计入 `skipped`。
pub fn compute_attributions(
    events: &[&AuditEventRecord],
    effects: &[RemedyEffect],
    now_ts: i64,
) -> (Vec<AttributionResult>, AttributionSummary) {
    let mut by_session: BTreeMap<String, Vec<&AuditEventRecord>> = BTreeMap::new();
    for ev in events {
        if ev.session_id.is_empty() {
            continue;
        }
        by_session.entry(ev.session_id.clone()).or_default().push(ev);
    }

    let mut results: Vec<AttributionResult> = Vec::new();
    let mut skipped = 0u64;
    for eff in effects {
        let Some(evs) = by_session.get(&eff.conv_id) else {
            skipped += 1;
            continue;
        };
        let siblings: Vec<&RemedyEffect> = effects
            .iter()
            .filter(|e| e.conv_id == eff.conv_id)
            .collect();
        results.push(attribute_effect_refs(evs, eff, &siblings, now_ts));
    }
    sort_attributions(&mut results);
    let mut summary = summarize_attributions(&results);
    summary.skipped = skipped;
    (results, summary)
}

/// 从存储读取会话事件并做归因
///
/// 每个会话只查一次事件；窗口外的老处方不会因为缺事件而污染统计。
pub fn attribute_from_storage(
    storage: &Storage,
    effects: &[RemedyEffect],
    now_ts: i64,
) -> Vec<AttributionResult> {
    let mut by_conv: BTreeMap<String, Vec<AuditEventRecord>> = BTreeMap::new();
    for eff in effects {
        if by_conv.contains_key(&eff.conv_id) {
            continue;
        }
        let evs = crate::audit::eagle::remedy::load_session_events(storage, &eff.conv_id);
        by_conv.insert(eff.conv_id.clone(), evs);
    }

    let mut results: Vec<AttributionResult> = Vec::new();
    for eff in effects {
        let Some(evs) = by_conv.get(&eff.conv_id) else {
            continue;
        };
        let refs: Vec<&AuditEventRecord> = evs.iter().collect();
        if refs.is_empty() {
            continue;
        }
        let siblings: Vec<&RemedyEffect> = effects
            .iter()
            .filter(|e| e.conv_id == eff.conv_id)
            .collect();
        results.push(attribute_effect_refs(&refs, eff, &siblings, now_ts));
    }
    sort_attributions(&mut results);
    results
}

/// 汇总归因结论
pub fn summarize_attributions(results: &[AttributionResult]) -> AttributionSummary {
    let mut summary = AttributionSummary {
        total: results.len() as u64,
        ..Default::default()
    };
    let mut decidable = 0u64;
    let mut did_sum = 0.0f64;
    for r in results {
        match r.verdict.as_str() {
            "attributed" => {
                summary.attributed += 1;
                decidable += 1;
                did_sum += r.did_estimate;
            }
            "not_attributed" => {
                summary.not_attributed += 1;
                decidable += 1;
                did_sum += r.did_estimate;
            }
            "contradicted" => {
                summary.contradicted += 1;
                decidable += 1;
                did_sum += r.did_estimate;
            }
            "insufficient_control" => summary.insufficient_control += 1,
            "insufficient_data" => summary.insufficient_data += 1,
            _ => summary.pending += 1,
        }
    }
    summary.attribution_rate = if decidable > 0 {
        (summary.attributed as f64 * 100.0 / decidable as f64 * 100.0).round() / 100.0
    } else {
        0.0
    };
    summary.avg_did = if decidable > 0 {
        (did_sum / decidable as f64 * 100.0).round() / 100.0
    } else {
        0.0
    };
    summary
}

/// 排序：先按归因判定严重度，再按推送时刻倒序
pub fn sort_attributions(results: &mut [AttributionResult]) {
    results.sort_by(|a, b| {
        verdict_rank(&a.verdict)
            .cmp(&verdict_rank(&b.verdict))
            .then_with(|| b.effect_id.cmp(&a.effect_id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::eagle::effect::build_pending_effect;

    const PUSH_TS: i64 = 2000;
    const BEFORE_TS: i64 = 1800;
    const AFTER_TS: i64 = 2100;

    fn mk(category: &str, action: &str, target: &str, ts: i64) -> AuditEventRecord {
        AuditEventRecord {
            event_id: format!("e{}", ts),
            trace_id: "t".to_string(),
            session_id: "conv-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: "agt-1".to_string(),
            source_channel: "agy".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "file".to_string(),
            target_id: target.to_string(),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({"hits": 1, "out_bytes": 100}),
            elapsed_us: 1000,
            evidence_sha256: String::new(),
            created_at: chrono::DateTime::from_timestamp(ts, 0)
                .map(|d| d.to_rfc3339())
                .unwrap_or_default(),
        }
    }

    /// 构造 n 个同指纹事件：前 `hits + 1` 个同目标（产生 hits 次重复），其余目标各不相同
    fn patterned(
        category: &str,
        action: &str,
        target: &str,
        n: usize,
        hits: usize,
        start: i64,
    ) -> Vec<AuditEventRecord> {
        (0..n)
            .map(|i| {
                let tgt = if i <= hits {
                    target.to_string()
                } else {
                    format!("{}-{}", target, i)
                };
                mk(category, action, &tgt, start + (i as i64) * 10)
            })
            .collect()
    }

    /// before 窗：处理组与对照组都重复命中
    fn before_scene() -> Vec<AuditEventRecord> {
        let mut v = patterned("hook_pre_guard", "edit_file", "/tmp/a.rs", 6, 5, BEFORE_TS);
        v.extend(patterned(
            "hook_pre_guard",
            "read_file",
            "/tmp/b.rs",
            6,
            5,
            BEFORE_TS,
        ));
        v
    }

    /// after 窗：处理组 / 对照组各自的重复命中数由参数决定
    fn after_scene(treatment_hits: usize, control_hits: usize) -> Vec<AuditEventRecord> {
        let mut v = patterned(
            "hook_pre_guard",
            "edit_file",
            "/tmp/a.rs",
            6,
            treatment_hits,
            AFTER_TS,
        );
        v.extend(patterned(
            "hook_pre_guard",
            "read_file",
            "/tmp/b.rs",
            6,
            control_hits,
            AFTER_TS,
        ));
        v
    }

    fn effect_for(events: &[AuditEventRecord]) -> RemedyEffect {
        build_pending_effect(
            events,
            "conv-1",
            "agt-1",
            "repeat_call",
            "hook_pre_guard:edit_file",
            "/tmp/a.rs",
            PUSH_TS,
        )
    }

    #[test]
    fn pending_until_after_window_elapses() {
        let events = before_scene();
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2200);
        assert_eq!(res.verdict, "pending", "note: {}", res.note);
        assert!(res.note.contains("还差"));
    }

    #[test]
    fn control_is_picked_from_same_category() {
        let mut events = before_scene();
        events.extend(after_scene(0, 5));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.control_fingerprint, "hook_pre_guard:read_file");
        assert_eq!(res.control_scope, "same_category");
    }

    #[test]
    fn treatment_drop_with_flat_control_is_attributed() {
        let mut events = before_scene();
        events.extend(after_scene(0, 5));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "attributed", "note: {}", res.note);
        assert!(res.did_estimate <= -ATTRIBUTION_DELTA_THRESHOLD);
    }

    #[test]
    fn equal_drop_is_not_attributed() {
        let mut events = before_scene();
        events.extend(after_scene(2, 2));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "not_attributed", "note: {}", res.note);
        assert!(res.did_estimate.abs() < ATTRIBUTION_DELTA_THRESHOLD);
    }

    #[test]
    fn control_drop_larger_is_contradicted() {
        let mut events = before_scene();
        events.extend(after_scene(5, 0));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "contradicted", "note: {}", res.note);
        assert!(res.did_estimate >= ATTRIBUTION_DELTA_THRESHOLD);
    }

    #[test]
    fn single_fingerprint_session_has_no_control() {
        let mut events = patterned("hook_pre_guard", "edit_file", "/tmp/a.rs", 6, 5, BEFORE_TS);
        events.extend(patterned(
            "hook_pre_guard",
            "edit_file",
            "/tmp/a.rs",
            6,
            0,
            AFTER_TS,
        ));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "insufficient_control", "note: {}", res.note);
    }

    #[test]
    fn control_with_zero_baseline_hits_is_rejected() {
        // 对照组 before 窗全是不同目标 → 零命中 → 提供不了反事实信号
        let mut events = patterned("hook_pre_guard", "edit_file", "/tmp/a.rs", 6, 5, BEFORE_TS);
        events.extend(patterned(
            "hook_pre_guard",
            "read_file",
            "/tmp/b.rs",
            6,
            0,
            BEFORE_TS,
        ));
        events.extend(after_scene(0, 5));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "insufficient_control", "note: {}", res.note);
    }

    #[test]
    fn sibling_prescription_pollutes_control_and_is_excluded() {
        let mut events = before_scene();
        events.extend(after_scene(0, 5));
        let eff = effect_for(&events);
        // 同期还有一条处方针对 read_file → read_file 不得充当对照
        let mut sibling = effect_for(&events);
        sibling.action_fingerprint = "hook_pre_guard:read_file".to_string();
        let res = attribute_effect(&events, &eff, &[sibling], 2400);
        assert_eq!(res.verdict, "insufficient_control", "note: {}", res.note);
    }

    #[test]
    fn aggregate_kind_is_never_attributed() {
        let events = before_scene();
        let mut eff = effect_for(&events);
        eff.kind = "large_output".to_string();
        eff.action_fingerprint = String::new();
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "insufficient_control", "note: {}", res.note);
    }

    #[test]
    fn summary_counts_verdicts() {
        let mut events = before_scene();
        events.extend(after_scene(0, 5));
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        let summary = summarize_attributions(&[res]);
        assert_eq!(summary.total, 1);
        assert_eq!(summary.attributed, 1);
        assert_eq!(summary.attribution_rate, 100.0);
    }

    #[test]
    fn treatment_sample_shortfall_yields_no_verdict() {
        let events: Vec<AuditEventRecord> = before_scene()
            .into_iter()
            .filter(|e| e.action == "read_file")
            .collect();
        let eff = effect_for(&events);
        let res = attribute_effect(&events, &eff, &[], 2400);
        assert_eq!(res.verdict, "insufficient_data", "note: {}", res.note);
    }
}
