//! Phase 92: 处方疗效度量（Remedy Effect Measurement）
//!
//! Phase 91 完成了「观测 → 归因 → 处方 → 回灌」的闭环，但闭环本身**还没有被证明有效**：
//! 处方写进了 Agent 的上下文，Agent 到底采纳没有？浪费形态真的下降了吗？
//! 没有度量，这套机制就只是「看起来成立」。
//!
//! ## 度量模型（前后对比，**非严格 A/B**）
//!
//! ```text
//! 处方推送时刻 T
//!   before 窗 (T-300s, T)   ──┐
//!                             ├── 同一浪费形态的「命中率」对比
//!   after  窗 (T, T+300s)   ──┘
//! ```
//!
//! ## 诚实性纪律（严守，否则就是自欺）
//!
//! 1. **对齐观测窗**——before 与 after 都是 300s。窗口不等长时，短 after 窗天然显得「有效」。
//! 2. **after 窗必须走完**——`now < T+300s` 时不下结论，否则是拿截断窗口对比完整窗口。
//! 3. **样本门槛**——after 窗样本不足即判「数据不足」，绝不把「没数据」当成「有效」。
//! 4. **会话结束即无结论**——会话提前结束只会得到「数据不足」，不会被当成「有效」。
//! 5. **无对照组**——前后对比不是 A/B，无随机化、无对照组，结论只在同会话同动作内成立。
//!
//! 边界：只读聚合 + 账本追加，不改配置、不阻断动作；不新增 SQLite 表、不新增 Cargo 依赖。

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::storage::models::AuditEventRecord;

/// 观测窗长度（秒）——与 Phase 90/91 的重复判定时间窗一致
pub const EFFECT_WINDOW_SECS: i64 = 300;

/// Phase 92: before 观测窗 `[T-300s, T]`（秒级闭区间）
///
/// 边界秒归属 before——处方正是基于「截至推送时刻（含）」的事件算出来的，
/// 把同秒事件排除在外会让基线凭空失真。
pub fn before_window(pushed_ts: i64) -> (i64, i64) {
    (pushed_ts - EFFECT_WINDOW_SECS, pushed_ts + 1)
}

/// Phase 92: after 观测窗 `[T+1s, T+301s]`
///
/// 与 before 窗等长（均为 300s 跨度），保证前后可比。
pub fn after_window(pushed_ts: i64) -> (i64, i64) {
    (pushed_ts + 1, pushed_ts + 1 + EFFECT_WINDOW_SECS)
}
/// after 窗最小样本数（低于此判「数据不足」）
pub const MIN_AFTER_SAMPLES: u64 = 5;
/// before 窗最小样本数（低于此判「数据不足」）
pub const MIN_BEFORE_SAMPLES: u64 = 3;
/// 判定为「有效」的命中率下降阈值
const EFFECTIVE_RATIO: f64 = 0.7;
/// 判定为「恶化」的命中率上升阈值
const WORSENED_RATIO: f64 = 1.3;
/// 疗效账本最大行数（超过后压缩，只保留每个 effect_id 的最新一条）
const LEDGER_MAX_LINES: usize = 5_000;

/// 单条处方疗效记录
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemedyEffect {
    /// 记录 ID（会话 + 动作指纹 + 推送时刻的确定性哈希）
    pub effect_id: String,
    /// 会话 ID
    pub conv_id: String,
    /// Agent ID
    pub agent_id: String,
    /// 处方类型：repeat_call / retry_after_failure / zero_hit_recall / large_output
    pub kind: String,
    /// 被处方的动作指纹（`category:action`）
    pub action_fingerprint: String,
    /// 处方主要目标
    pub target_id: String,
    /// 推送时刻（ISO 8601）
    pub pushed_at: String,
    /// 推送时刻（Unix 秒）
    pub pushed_ts: i64,
    /// before 窗分母（该浪费形态的判定基数）
    pub baseline_calls: u64,
    /// before 窗分子（命中浪费形态的次数）
    pub baseline_hits: u64,
    /// 测量时刻（ISO 8601，未测量为空）
    pub measured_at: String,
    /// after 窗分母
    pub after_calls: u64,
    /// after 窗分子
    pub after_hits: u64,
    /// 判定：`pending` / `effective` / `improved` / `ineffective` / `worsened` / `insufficient_data`
    pub verdict: String,
    /// 判定说明
    pub note: String,
}

/// 疗效汇总
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EffectSummary {
    /// 记录总数
    pub total: u64,
    /// 有效（命中率下降 ≥30%）
    pub effective: u64,
    /// 改善（命中率下降但未达有效线）
    pub improved: u64,
    /// 无效（持平）
    pub ineffective: u64,
    /// 恶化（命中率上升 ≥30%）
    pub worsened: u64,
    /// 数据不足（样本不够或 after 窗未走完）
    pub insufficient_data: u64,
    /// 待测量
    pub pending: u64,
    /// 可判定记录中的有效占比（effective + improved 计入分子）
    pub effectiveness_rate: f64,
}

/// 疗效账本路径：`~/.agent-body/eagle_effects.jsonl`
///
/// 可用 `AGENT_BODY_EAGLE_EFFECTS` 覆盖（测试与多实例隔离）。
pub fn effects_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_EAGLE_EFFECTS") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".agent-body")
        .join("eagle_effects.jsonl")
}

/// 读取疗效账本（同一 effect_id 以最后一条为准）
pub fn load_effects() -> Vec<RemedyEffect> {
    load_effects_at(&effects_path())
}

/// 读取指定路径的疗效账本
pub fn load_effects_at(path: &std::path::Path) -> Vec<RemedyEffect> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut latest: BTreeMap<String, RemedyEffect> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(eff) = serde_json::from_str::<RemedyEffect>(trimmed) {
            latest.insert(eff.effect_id.clone(), eff);
        }
    }
    latest.into_values().collect()
}

/// 追加一条疗效记录（超出阈值时压缩账本）
pub fn append_effect(effect: &RemedyEffect) -> bool {
    append_effect_at(&effects_path(), effect)
}

/// 追加一条疗效记录到指定路径
pub fn append_effect_at(path: &std::path::Path, effect: &RemedyEffect) -> bool {
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("[EagleEffect][WARN] 创建疗效账本目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let Ok(body) = serde_json::to_string(effect) else {
        return false;
    };
    let appended = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(f, "{}", body)?;
        Ok(())
    })();
    if let Err(e) = appended {
        eprintln!("[EagleEffect][WARN] 追加疗效账本失败 ({:?}): {}", path, e);
        return false;
    }
    if count_lines(path) > LEDGER_MAX_LINES {
        compact(path);
    }
    true
}

/// 统计账本行数
fn count_lines(path: &std::path::Path) -> usize {
    std::fs::read_to_string(path)
        .map(|raw| raw.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

/// 压缩账本：每个 effect_id 只保留最新一条
fn compact(path: &std::path::Path) {
    let effects = load_effects();
    let mut buf = String::new();
    for eff in &effects {
        if let Ok(line) = serde_json::to_string(eff) {
            buf.push_str(&line);
            buf.push('\n');
        }
    }
    if let Err(e) = std::fs::write(path, buf) {
        eprintln!("[EagleEffect][WARN] 压缩疗效账本失败 ({:?}): {}", path, e);
    }
}

/// 判定严重级别（用于排序与展示）
fn verdict_rank(verdict: &str) -> u8 {
    match verdict {
        "effective" => 0,
        "improved" => 1,
        "ineffective" => 2,
        "worsened" => 3,
        "insufficient_data" => 4,
        _ => 5,
    }
}

/// 解析 ISO 8601 时间戳为 Unix 秒
pub(crate) fn event_ts(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|d| d.timestamp())
}

/// 计算某浪费形态在给定时间窗内的 (分子, 分母)
///
/// - 分母 = 该形态的判定基数（重复率看动作调用数；零命中看召回次数）
/// - 分子 = 命中浪费形态的次数
fn window_stats(
    events: &[&AuditEventRecord],
    kind: &str,
    fingerprint: &str,
    from_ts: i64,
    to_ts: i64,
) -> (u64, u64) {
    use crate::audit::eagle::efficiency::{scope_of, Scope};

    let (want_cat, want_action) = match fingerprint.split_once(':') {
        Some((c, a)) => (c.to_string(), a.to_string()),
        None => (String::new(), fingerprint.to_string()),
    };

    // 该形态的相关事件（时间窗内 + Action 作用域）
    let scoped: Vec<&AuditEventRecord> = events
        .iter()
        .copied()
        .filter(|ev| {
            let ts = event_ts(&ev.created_at).unwrap_or(0);
            ts >= from_ts && ts < to_ts && scope_of(&ev.category) == Scope::Action
        })
        .filter(|ev| match kind {
            "zero_hit_recall" => ev.category == "memory_recall",
            // 聚合型发现（large_output）不按单一指纹过滤，分母取全部 Agent 动作
            "large_output" => true,
            _ => ev.category == want_cat && ev.action == want_action,
        })
        .collect();

    match kind {
        "repeat_call" => {
            // 按目标分组，统计窗口内被再次发起的次数
            let mut groups: BTreeMap<String, Vec<i64>> = BTreeMap::new();
            for ev in &scoped {
                if ev.target_id.is_empty() {
                    continue;
                }
                groups
                    .entry(ev.target_id.clone())
                    .or_default()
                    .push(event_ts(&ev.created_at).unwrap_or(0));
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
            (hits, scoped.len() as u64)
        }
        "retry_after_failure" => {
            let mut groups: BTreeMap<String, (u64, u64)> = BTreeMap::new();
            for ev in &scoped {
                let key = ev.target_id.clone();
                let entry = groups.entry(key).or_insert((0, 0));
                entry.1 += 1;
                if ev.outcome == "failed" || ev.outcome == "blocked" {
                    entry.0 += 1;
                }
            }
            let hits: u64 = groups
                .values()
                .filter(|(failures, calls)| *failures > 0 && *calls >= 2)
                .map(|(_, calls)| calls - 1)
                .sum();
            (hits, scoped.len() as u64)
        }
        "zero_hit_recall" => {
            let hits = scoped
                .iter()
                .filter(|ev| {
                    ev.before_after_delta
                        .get("hits")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        == 0
                })
                .count() as u64;
            (hits, scoped.len() as u64)
        }
        "large_output" => {
            let hits = scoped
                .iter()
                .filter(|ev| {
                    ev.before_after_delta
                        .get("out_bytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        >= 16 * 1024
                })
                .count() as u64;
            (hits, scoped.len() as u64)
        }
        _ => (0, scoped.len() as u64),
    }
}

/// 构造待测量的疗效记录（处方推送时调用）
///
/// `events` 为该会话的完整审计事件；before 窗取 `[pushed_ts-300, pushed_ts)`。
pub fn build_pending_effect(
    events: &[AuditEventRecord],
    conv_id: &str,
    agent_id: &str,
    kind: &str,
    action_fingerprint: &str,
    target_id: &str,
    pushed_ts: i64,
) -> RemedyEffect {
    let refs: Vec<&AuditEventRecord> = events.iter().collect();
    let (b_from, b_to) = before_window(pushed_ts);
    let (baseline_hits, baseline_calls) =
        window_stats(&refs, kind, action_fingerprint, b_from, b_to);
    let effect_id = crate::benchmark::provenance::sha256_hex(&format!(
        "{}|{}|{}|{}",
        conv_id, action_fingerprint, kind, pushed_ts
    ));
    RemedyEffect {
        effect_id,
        conv_id: conv_id.to_string(),
        agent_id: agent_id.to_string(),
        kind: kind.to_string(),
        action_fingerprint: action_fingerprint.to_string(),
        target_id: target_id.to_string(),
        pushed_at: chrono::DateTime::from_timestamp(pushed_ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        pushed_ts,
        baseline_calls,
        baseline_hits,
        measured_at: String::new(),
        after_calls: 0,
        after_hits: 0,
        verdict: "pending".to_string(),
        note: "after 观测窗尚未走满，暂不下结论".to_string(),
    }
}

/// 测量一条待测疗效记录
///
/// 返回更新后的记录；未满足判定条件时 `verdict` 保持 `pending` 或转为 `insufficient_data`。
pub fn measure_effect(events: &[AuditEventRecord], effect: &RemedyEffect, now_ts: i64) -> RemedyEffect {
    let refs: Vec<&AuditEventRecord> = events.iter().collect();
    measure_effect_refs(&refs, effect, now_ts)
}

/// 借用版核心（供效能画像在只读视图内就地重算）
pub fn measure_effect_refs(
    events: &[&AuditEventRecord],
    effect: &RemedyEffect,
    now_ts: i64,
) -> RemedyEffect {
    let mut out = effect.clone();
    if effect.verdict != "pending" {
        return out;
    }
    let (after_from, after_to) = after_window(effect.pushed_ts);

    if now_ts < after_to {
        out.note = format!(
            "after 观测窗还差 {}s 走满，暂不下结论",
            after_to - now_ts
        );
        return out;
    }

    let (after_hits, after_calls) = window_stats(
        events,
        &effect.kind,
        &effect.action_fingerprint,
        after_from,
        after_to,
    );
    out.after_calls = after_calls;
    out.after_hits = after_hits;
    out.measured_at = chrono::DateTime::from_timestamp(now_ts, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();

    if effect.baseline_calls == 0 {
        out.verdict = "insufficient_data".to_string();
        out.note = "before 观测窗无样本：该浪费形态在处方推送时已不活跃，疗效不可判定".to_string();
        return out;
    }
    if after_calls < MIN_AFTER_SAMPLES || effect.baseline_calls < MIN_BEFORE_SAMPLES {
        out.verdict = "insufficient_data".to_string();
        out.note = format!(
            "样本不足（before 基数 {}，after 基数 {}，门槛 {}/{}），不下结论",
            effect.baseline_calls, after_calls, MIN_BEFORE_SAMPLES, MIN_AFTER_SAMPLES
        );
        return out;
    }

    let before_rate = effect.baseline_hits as f64 / effect.baseline_calls as f64;
    let after_rate = after_hits as f64 / after_calls as f64;
    out.verdict = if after_rate <= before_rate * EFFECTIVE_RATIO {
        "effective"
    } else if after_rate < before_rate {
        "improved"
    } else if after_rate >= before_rate * WORSENED_RATIO {
        "worsened"
    } else {
        "ineffective"
    }
    .to_string();
    out.note = format!(
        "命中率 before {:.1}%（{}/{}）→ after {:.1}%（{}/{}），判定 {}",
        before_rate * 100.0,
        effect.baseline_hits,
        effect.baseline_calls,
        after_rate * 100.0,
        after_hits,
        after_calls,
        out.verdict
    );
    out
}

/// 测量某会话的全部待测记录
pub fn measure_pending(
    events: &[AuditEventRecord],
    effects: &[RemedyEffect],
    conv_id: &str,
    now_ts: i64,
) -> Vec<RemedyEffect> {
    effects
        .iter()
        .filter(|e| e.conv_id == conv_id && e.verdict == "pending")
        .map(|e| measure_effect(events, e, now_ts))
        .collect()
}

/// 载入疗效账本并就地测量待测记录（**只读，不写账本**）
///
/// 返回 `(全部记录, 本次新测出判定的记录)`；after 窗未走满的保持 `pending`。
pub fn load_measured_effects(
    storage: &crate::storage::Storage,
    conv_id: Option<&str>,
    now_ts: i64,
) -> (Vec<RemedyEffect>, Vec<RemedyEffect>) {
    let mut effects = load_effects();
    if let Some(c) = conv_id {
        effects.retain(|e| e.conv_id == c);
    }
    let mut newly_measured: Vec<RemedyEffect> = Vec::new();
    for eff in effects.iter_mut() {
        if eff.verdict != "pending" {
            continue;
        }
        let events = crate::audit::eagle::remedy::load_session_events(storage, &eff.conv_id);
        let refs: Vec<&AuditEventRecord> = events.iter().collect();
        let measured = measure_effect_refs(&refs, eff, now_ts);
        if measured.verdict != "pending" {
            newly_measured.push(measured.clone());
        }
        *eff = measured;
    }
    sort_effects(&mut effects);
    (effects, newly_measured)
}

/// 把新测出的判定写回疗效账本，返回成功写入条数
pub fn persist_effects(effects: &[RemedyEffect]) -> usize {
    let mut written = 0usize;
    for eff in effects {
        if append_effect(eff) {
            written += 1;
        }
    }
    written
}

/// 汇总疗效
pub fn summarize(effects: &[RemedyEffect]) -> EffectSummary {
    let mut summary = EffectSummary {
        total: effects.len() as u64,
        ..Default::default()
    };
    let mut decidable = 0u64;
    let mut effective_like = 0u64;
    for eff in effects {
        match eff.verdict.as_str() {
            "effective" => {
                summary.effective += 1;
                decidable += 1;
                effective_like += 1;
            }
            "improved" => {
                summary.improved += 1;
                decidable += 1;
                effective_like += 1;
            }
            "ineffective" => {
                summary.ineffective += 1;
                decidable += 1;
            }
            "worsened" => {
                summary.worsened += 1;
                decidable += 1;
            }
            "insufficient_data" => summary.insufficient_data += 1,
            _ => summary.pending += 1,
        }
    }
    summary.effectiveness_rate = if decidable > 0 {
        (effective_like as f64 * 100.0 / decidable as f64 * 100.0).round() / 100.0
    } else {
        0.0
    };
    summary
}

/// 排序：先按判定严重度，再按推送时刻倒序
pub fn sort_effects(effects: &mut [RemedyEffect]) {
    effects.sort_by(|a, b| {
        verdict_rank(&a.verdict)
            .cmp(&verdict_rank(&b.verdict))
            .then_with(|| b.pushed_ts.cmp(&a.pushed_ts))
            .then_with(|| a.effect_id.cmp(&b.effect_id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(
        category: &str,
        action: &str,
        target: &str,
        outcome: &str,
        ts: i64,
        delta: serde_json::Value,
    ) -> AuditEventRecord {
        AuditEventRecord {
            event_id: format!("e-{}-{}", category, action),
            trace_id: "t1".to_string(),
            session_id: "s1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "mcp_client".to_string(),
            actor_id: "agt-test".to_string(),
            source_channel: "mcp".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "tool_arg".to_string(),
            target_id: target.to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: delta,
            elapsed_us: 100,
            evidence_sha256: "h".to_string(),
            created_at: chrono::DateTime::from_timestamp(ts, 0)
                .map(|d| d.to_rfc3339())
                .unwrap_or_default(),
        }
    }

    #[test]
    fn window_stats_counts_repeats() {
        let events = vec![
            ev("tool_call", "edit_file", "/a", "success", 1000, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1010, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1020, serde_json::json!({})),
            ev("tool_call", "edit_file", "/b", "success", 1030, serde_json::json!({})),
        ];
        let refs: Vec<&AuditEventRecord> = events.iter().collect();
        let (hits, calls) = window_stats(&refs, "repeat_call", "tool_call:edit_file", 900, 1400);
        assert_eq!(hits, 2);
        assert_eq!(calls, 4);
    }

    #[test]
    fn window_stats_respects_time_bounds() {
        let events = vec![ev(
            "tool_call",
            "edit_file",
            "/a",
            "success",
            5000,
            serde_json::json!({}),
        )];
        let refs: Vec<&AuditEventRecord> = events.iter().collect();
        let (hits, calls) = window_stats(&refs, "repeat_call", "tool_call:edit_file", 900, 1400);
        assert_eq!(hits, 0);
        assert_eq!(calls, 0);
    }

    #[test]
    fn effect_stays_pending_before_window_closes() {
        let events = vec![
            ev("tool_call", "edit_file", "/a", "success", 1000, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1010, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1020, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1030, serde_json::json!({})),
        ];
        let eff = build_pending_effect(
            &events,
            "s1",
            "agt-test",
            "repeat_call",
            "tool_call:edit_file",
            "/a",
            1100,
        );
        assert_eq!(eff.verdict, "pending");
        assert_eq!(eff.baseline_calls, 4);
        let measured = measure_effect(&events, &eff, 1200);
        assert_eq!(measured.verdict, "pending");
        assert!(measured.note.contains("还差"));
    }

    #[test]
    fn effect_is_effective_when_repeats_stop() {
        let mut events = vec![
            ev("tool_call", "edit_file", "/a", "success", 1000, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1010, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1020, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1030, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1040, serde_json::json!({})),
        ];
        let eff = build_pending_effect(
            &events,
            "s1",
            "agt-test",
            "repeat_call",
            "tool_call:edit_file",
            "/a",
            1100,
        );
        // after 窗内同一目标不再重复
        for i in 0..6 {
            events.push(ev(
                "tool_call",
                "edit_file",
                &format!("/b{}", i),
                "success",
                1200 + i * 10,
                serde_json::json!({}),
            ));
        }
        let measured = measure_effect(&events, &eff, 1500);
        assert_eq!(measured.verdict, "effective");
        assert_eq!(measured.after_hits, 0);
        assert_eq!(measured.after_calls, 6);
    }

    #[test]
    fn effect_is_worsened_when_repeats_continue() {
        let mut events = vec![
            ev("tool_call", "edit_file", "/a", "success", 1000, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1010, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1020, serde_json::json!({})),
        ];
        let eff = build_pending_effect(
            &events,
            "s1",
            "agt-test",
            "repeat_call",
            "tool_call:edit_file",
            "/a",
            1100,
        );
        for i in 0..8 {
            events.push(ev(
                "tool_call",
                "edit_file",
                "/a",
                "success",
                1200 + i * 5,
                serde_json::json!({}),
            ));
        }
        let measured = measure_effect(&events, &eff, 1500);
        assert_eq!(measured.verdict, "worsened");
    }

    #[test]
    fn insufficient_samples_yield_no_verdict() {
        let events = vec![
            ev("tool_call", "edit_file", "/a", "success", 1000, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1010, serde_json::json!({})),
            ev("tool_call", "edit_file", "/a", "success", 1020, serde_json::json!({})),
        ];
        let eff = build_pending_effect(
            &events,
            "s1",
            "agt-test",
            "repeat_call",
            "tool_call:edit_file",
            "/a",
            1100,
        );
        let measured = measure_effect(&events, &eff, 1500);
        assert_eq!(measured.verdict, "insufficient_data");
        assert!(measured.note.contains("样本不足"));
    }

    #[test]
    fn ledger_round_trips_and_dedups_by_effect_id() {
        let dir = std::env::temp_dir().join(format!("eagle-effect-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("effects.jsonl");
        let _ = std::fs::remove_file(&path);

        let mut eff = build_pending_effect(
            &[],
            "s1",
            "agt-test",
            "repeat_call",
            "tool_call:edit_file",
            "/a",
            1000,
        );
        assert!(append_effect_at(&path, &eff));
        eff.verdict = "effective".to_string();
        eff.after_calls = 9;
        assert!(append_effect_at(&path, &eff));

        let loaded = load_effects_at(&path);
        assert_eq!(loaded.len(), 1, "同一 effect_id 只保留最新一条");
        assert_eq!(loaded[0].verdict, "effective");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn effect_id_is_deterministic() {
        let a = build_pending_effect(&[], "s1", "a", "repeat_call", "tool_call:x", "/a", 1000);
        let b = build_pending_effect(&[], "s1", "a", "repeat_call", "tool_call:x", "/a", 1000);
        let c = build_pending_effect(&[], "s2", "a", "repeat_call", "tool_call:x", "/a", 1000);
        assert_eq!(a.effect_id, b.effect_id);
        assert_ne!(a.effect_id, c.effect_id);
    }

    #[test]
    fn summary_counts_verdicts() {
        let mk = |verdict: &str| RemedyEffect {
            effect_id: verdict.to_string(),
            conv_id: "s1".to_string(),
            agent_id: "a".to_string(),
            kind: "repeat_call".to_string(),
            action_fingerprint: "tool_call:x".to_string(),
            target_id: "/a".to_string(),
            pushed_at: String::new(),
            pushed_ts: 1,
            baseline_calls: 10,
            baseline_hits: 5,
            measured_at: String::new(),
            after_calls: 10,
            after_hits: 2,
            verdict: verdict.to_string(),
            note: String::new(),
        };
        let effects = vec![
            mk("effective"),
            mk("improved"),
            mk("ineffective"),
            mk("worsened"),
            mk("insufficient_data"),
            mk("pending"),
        ];
        let summary = summarize(&effects);
        assert_eq!(summary.total, 6);
        assert_eq!(summary.effective, 1);
        assert_eq!(summary.improved, 1);
        assert_eq!(summary.ineffective, 1);
        assert_eq!(summary.worsened, 1);
        assert_eq!(summary.insufficient_data, 1);
        assert_eq!(summary.pending, 1);
        assert_eq!(summary.effectiveness_rate, 50.0);
    }
}
