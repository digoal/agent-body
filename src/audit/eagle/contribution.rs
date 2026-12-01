//! Phase 95: 本体净贡献趋势（长期归因聚合 · 时间序列）
//!
//! Phase 94 给单条处方补上了对照组（观察性 DiD），能回答
//! 「这次降幅是处方的功劳，还是会话自己漂移」。
//! 但单点结论回答不了对外最该被回答的那句���：
//!
//! > 本体到底替 Agent 省了多少？
//!
//! 本 Phase 把 Phase 94 的归因结论按 **UTC 自然日 / 按 Agent** 聚合成时间序列，
//! 产出「累计净贡献次数 / 累计净贡献 token / 净贡献率」这类可复算、可对外的数字。
//!
//! ## 口径推导（唯一一处公式，三端共用）
//!
//! Phase 94 的 DiD：`did = (t1 - t0) - (c1 - c0)`。
//! 反事实：若无处方，after 窗处理组命中率应为 `t_cf = t0 + (c1 - c0) = t1 - did`。
//! 于是 **相对反事实少发生的浪费次数**：
//!
//! ```text
//! A = treatment_after_calls * (t_cf - t1) = -treatment_after_calls * did
//! ```
//!
//! ## 诚实性纪律（严守，否则就是在自欺）
//!
//! 1. **累计是估计之和**——`A` 由 DiD 净差反推，不是实测浪费计数。
//! 2. **可能重复计量**——同会话同指纹的相邻 300s 窗会覆盖同一批事件，逐条打标披露。
//! 3. **偏向低估**——DiD 无随机化；对照组同期若也在改善，净差会被抵消。
//! 4. **反向照记**——`contradicted` 按负贡献计入净额，既不丢弃也不混入「避免」。
//! 5. **无对照不下结论**——`insufficient_*` / `pending` 只计数披露，零贡献。
//! 6. **token 是估算**——无计量时报「不可估」，绝不报 0（0 会被误读成「没省到」）。
//! 7. **UTC 日桶**——以 UTC 00:00 为界，与宿主本地时区可能跨日错位。
//! 8. **不等于总浪费归零**——净贡献是相对同期对照形态的净增量。
//! 9. **截断必披露**——触发扫描上限时给出被截断的处方数与会话数。
//! 10. **只读观测**——数字随新增处方滚动变化，不是不可变审计结论。
//!
//! 边界：只读聚合，不写账本、不改配置、不阻断 Agent 动作；
//! 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::audit::eagle::attribution::AttributionResult;
use crate::audit::eagle::effect::{RemedyEffect, EFFECT_WINDOW_SECS};
use crate::storage::models::AuditEventRecord;
use crate::storage::Storage;

/// 最大回溯天数（CLI `--days` / MCP `days` / Web `days` 统一 clamp）
pub const MAX_WINDOW_DAYS: u32 = 90;
/// 最大扫描处方数（超限按推送时刻倒序保留最近 N 条，并显式披露截断量）
pub const MAX_EFFECTS_SCANNED: usize = 5_000;
/// 最大扫描会话数（每会话一次审计事件查询）
pub const MAX_SESSIONS_SCANNED: usize = 500;
/// 明细返回条数上限（**只截断明细，聚合值仍基于全量**）
pub const MAX_RECORDS: usize = 500;
/// 趋势判定的净贡献强度门槛（次/处方）
pub const TREND_EPSILON: f64 = 0.5;
/// 趋势判定所需的每侧最小可判定处方数
pub const MIN_TREND_DECIDABLE: u64 = 2;

/// 单条处方的净贡献估计
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContributionRecord {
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
    /// 对照组动作指纹（无对照为空）
    pub control_fingerprint: String,
    /// 处方推送时刻（ISO 8601）
    pub pushed_at: String,
    /// 处方推送时刻（Unix 秒）
    pub pushed_ts: i64,
    /// 归因日桶（UTC `YYYY-MM-DD`）
    pub day: String,
    /// DiD 净差（负值代表净下降）
    pub did_estimate: f64,
    /// Phase 94 判定：attributed / not_attributed / contradicted / insufficient_* / pending
    pub verdict: String,
    /// 计入方式：`credited`（计入避免）/ `debited`（计入反向超额）/ `excluded`（不下结论）
    pub contribution_role: String,
    /// 净避免浪费次数（估计值，可为负——反向后为负）
    pub net_avoided_calls: f64,
    /// 单次浪费调用的 token 成本估计（0 = 无 token 计量）
    pub est_tokens_per_call: u64,
    /// 净避免 token 估算（`None` = 无计量，不可估；负值 = 反向超额）
    pub net_avoided_tokens: Option<i64>,
    /// 该处方的观测窗是否与同会话同指纹的其它处方重叠（存在重复计量风险）
    pub overlapping_window: bool,
    /// 口径与依据说明
    pub basis_note: String,
}

/// 每日时间序列桶（UTC 自然日）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DailyContribution {
    /// UTC 日期 `YYYY-MM-DD`
    pub day: String,
    /// 当日处方数
    pub prescriptions: u64,
    /// 当日可判定处方数（attributed + not_attributed + contradicted）
    pub decidable: u64,
    /// 当日可归因处方数
    pub attributed: u64,
    /// 当日不可归因处方数
    pub not_attributed: u64,
    /// 当日反向归因处方数
    pub contradicted: u64,
    /// 当日无结论处方数（无对照 / 数据不足 / 待观测）
    pub no_conclusion: u64,
    /// 当日净避免次数（正 = 净省，负 = 净超）
    pub net_avoided_calls: f64,
    /// 当日净避免 token 估算（`None` = 不可估）
    pub net_avoided_tokens: Option<i64>,
    /// 当日无 token 计量的处方数（其 token 未计入上值）
    pub token_unmeasured: u64,
    /// 当日方向：improving / weakening / flat / insufficient_data
    pub trend: String,
    /// 方向判定理由
    pub trend_note: String,
}

/// 按 Agent 汇总
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentContribution {
    /// Agent ID
    pub agent_id: String,
    /// 处方数
    pub prescriptions: u64,
    /// 可判定处方数
    pub decidable: u64,
    /// 可归因处方数
    pub attributed: u64,
    /// 反向归因处方数
    pub contradicted: u64,
    /// 净避免次数
    pub net_avoided_calls: f64,
    /// 净避免 token 估算（`None` = 不可估）
    pub net_avoided_tokens: Option<i64>,
    /// 无 token 计量的处方数（其 token 未计入上值）
    pub token_unmeasured: u64,
    /// 占本体累计避免量的份额（%，分母 = 全体累计避免次数）
    pub share_pct: f64,
}

/// 总体汇总（对外头条数字）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContributionSummary {
    /// 窗口内处方数
    pub total: u64,
    /// 可判定处方数
    pub decidable: u64,
    /// 可归因处方数
    pub attributed: u64,
    /// 不可归因处方数
    pub not_attributed: u64,
    /// 反向归因处方数
    pub contradicted: u64,
    /// 无合格对照组
    pub insufficient_control: u64,
    /// 处理组样本不足
    pub insufficient_data: u64,
    /// after 窗未走满
    pub pending: u64,
    /// 归因率（attributed / decidable，百分数）
    pub attribution_rate: f64,
    /// 累计避免次数（仅 credited 求和）
    pub cumulative_avoided_calls: f64,
    /// 累计反向超额次数（仅 debited 求和，绝对值）
    pub cumulative_excess_calls: f64,
    /// 本体累计净贡献次数（= 避免 − 超额）
    pub cumulative_net_avoided_calls: f64,
    /// 本体累计净贡献 token 估算（`None` = 不可估）
    pub cumulative_net_avoided_tokens: Option<i64>,
    /// 无 token 计量的处方数（其 token 未计入上值 → 累计值是不完整和）
    pub token_unmeasured: u64,
    /// 窗口内因会话无审计事件而被跳过的处方数（不计入任何汇总）
    pub skipped_no_events: u64,
    /// 窗口整体趋势方向
    pub trend: String,
    /// 趋势判定理由
    pub trend_note: String,
    /// 观测窗重叠的处方数（存在重复计量风险）
    pub overlapping_count: u64,
}

/// 完整报告（CLI / MCP / Web 三端共用同一份 JSON）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContributionReport {
    /// 统计对象 Agent（`all` 表示全量）
    pub agent_id: String,
    /// 窗口标识（如 `7d`）
    pub window: String,
    /// 窗口天数
    pub window_days: u32,
    /// 生成时间（ISO 8601）
    pub generated_at: String,
    /// 总体汇总
    pub summary: ContributionSummary,
    /// 每日时间序列
    pub daily: Vec<DailyContribution>,
    /// 按 Agent 汇总
    pub by_agent: Vec<AgentContribution>,
    /// 逐条明细（最多 `MAX_RECORDS` 条，聚合值仍基于全量）
    pub records: Vec<ContributionRecord>,
    /// 是否触发扫描上限（结果为部分聚合）
    pub truncated: bool,
    /// 被截断的处方数
    pub truncated_effects: u64,
    /// 被截断的会话数
    pub truncated_sessions: u64,
    /// 诚实性纪律清单（三端直接复用）
    pub discipline: Vec<String>,
    /// 口径声明
    pub basis_note: String,
}

/// 两位小数舍入
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// 可选数值相加：`None` 表示「不可估」，与「0」语义不同
fn add_opt(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (None, None) => None,
        (None, Some(v)) => Some(v),
        (Some(x), None) => Some(x),
        (Some(x), Some(y)) => Some(x + y),
    }
}

/// 判定日桶键（UTC `YYYY-MM-DD`）
///
/// 仓库既有惯例即 UTC（审计事件 `created_at`、疗效账本 `pushed_at`、Phase 86 趋势桶），
/// 本 Phase 沿用并显式披露，避免引入第二套时区口径。
pub fn day_key(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// 把一条 Phase 94 归因结论折算为净贡献估计
///
/// `est_tokens_per_call` 为该处理组指纹在 after 观测窗内的单次调用 token 成本；
/// 为 0 表示无 token 计量 → token 字段报「不可估」而非 0。
pub fn estimate_record(
    attr: &AttributionResult,
    pushed_ts: i64,
    est_tokens_per_call: u64,
) -> ContributionRecord {
    let after_calls = attr.treatment_after_calls as f64;
    let (role, net) = match attr.verdict.as_str() {
        "attributed" => ("credited", -attr.did_estimate * after_calls),
        "contradicted" => ("debited", -attr.did_estimate * after_calls),
        _ => ("excluded", 0.0),
    };
    let net = round2(net);
    let net_avoided_tokens = if role == "excluded" || est_tokens_per_call == 0 {
        None
    } else {
        Some((net * est_tokens_per_call as f64).round() as i64)
    };

    ContributionRecord {
        effect_id: attr.effect_id.clone(),
        conv_id: attr.conv_id.clone(),
        agent_id: attr.agent_id.clone(),
        kind: attr.kind.clone(),
        action_fingerprint: attr.action_fingerprint.clone(),
        control_fingerprint: attr.control_fingerprint.clone(),
        pushed_at: chrono::DateTime::from_timestamp(pushed_ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        pushed_ts,
        day: day_key(pushed_ts),
        did_estimate: attr.did_estimate,
        verdict: attr.verdict.clone(),
        contribution_role: role.to_string(),
        net_avoided_calls: net,
        est_tokens_per_call,
        net_avoided_tokens,
        overlapping_window: false,
        basis_note: attr.basis_note.clone(),
    }
}

/// 趋势方向判定（纯函数）
///
/// `series` 为按时间升序的 `(可判定处方数, 净避免次数)` 分段序列；
/// 对半切分后比较两段的「净贡献强度」（次/处方）。
///
/// 返回 `(方向, 理由)`；方向取值：`improving` / `weakening` / `flat` / `insufficient_data`。
pub fn classify_trend(series: &[(u64, f64)]) -> (String, String) {
    if series.len() < 2 {
        return (
            "insufficient_data".to_string(),
            "样本不足：至少需要 2 个可比较的分段".to_string(),
        );
    }
    let mid = series.len().div_ceil(2);
    let (dec_e, net_e) = sum_side(&series[..mid]);
    let (dec_r, net_r) = sum_side(&series[mid..]);
    if dec_e < MIN_TREND_DECIDABLE || dec_r < MIN_TREND_DECIDABLE {
        return (
            "insufficient_data".to_string(),
            format!(
                "样本不足：前半段可判定 {} 条 / 后半段 {} 条（门槛 {}）",
                dec_e, dec_r, MIN_TREND_DECIDABLE
            ),
        );
    }
    let rate_e = net_e / dec_e as f64;
    let rate_r = net_r / dec_r as f64;
    let delta = rate_r - rate_e;
    let verdict = if delta >= TREND_EPSILON {
        "improving"
    } else if delta <= -TREND_EPSILON {
        "weakening"
    } else {
        "flat"
    };
    (
        verdict.to_string(),
        format!(
            "后半段 {:+.2} 次/处方 vs 前半段 {:+.2} 次/处方（差 {:+.2}，门槛 ±{:.2}）",
            rate_r, rate_e, delta, TREND_EPSILON
        ),
    )
}

/// 汇总某一段的 (可判定数, 净避免次数)
fn sum_side(side: &[(u64, f64)]) -> (u64, f64) {
    let decidable: u64 = side.iter().map(|x| x.0).sum();
    let net: f64 = side.iter().map(|x| x.1).sum();
    (decidable, net)
}

/// 按 UTC 日分桶
pub fn bucket_by_day(records: &[ContributionRecord]) -> Vec<DailyContribution> {
    let mut buckets: BTreeMap<String, DailyContribution> = BTreeMap::new();
    for r in records {
        let b = buckets
            .entry(r.day.clone())
            .or_insert_with(|| DailyContribution {
                day: r.day.clone(),
                ..Default::default()
            });
        b.prescriptions += 1;
        match r.verdict.as_str() {
            "attributed" => {
                b.attributed += 1;
                b.decidable += 1;
            }
            "not_attributed" => {
                b.not_attributed += 1;
                b.decidable += 1;
            }
            "contradicted" => {
                b.contradicted += 1;
                b.decidable += 1;
            }
            _ => b.no_conclusion += 1,
        }
        b.net_avoided_calls += r.net_avoided_calls;
        b.net_avoided_tokens = add_opt(b.net_avoided_tokens, r.net_avoided_tokens);
        if r.est_tokens_per_call == 0 {
            b.token_unmeasured += 1;
        }
    }

    let mut out: Vec<DailyContribution> = buckets.into_values().collect();
    for b in out.iter_mut() {
        b.net_avoided_calls = round2(b.net_avoided_calls);
    }
    // 日级方向：本桶 vs 上一桶（两侧可判定数各需 ≥ 门槛，否则「样本不足」）
    for i in 0..out.len() {
        if i == 0 {
            out[i].trend = "insufficient_data".to_string();
            out[i].trend_note = "窗口首日，无可比基线".to_string();
            continue;
        }
        let (v, note) = classify_trend(&[
            (out[i - 1].decidable, out[i - 1].net_avoided_calls),
            (out[i].decidable, out[i].net_avoided_calls),
        ]);
        out[i].trend = v;
        out[i].trend_note = note;
    }
    out
}

/// 按 Agent 汇总
pub fn aggregate_by_agent(records: &[ContributionRecord]) -> Vec<AgentContribution> {
    let mut map: BTreeMap<String, AgentContribution> = BTreeMap::new();
    for r in records {
        let e = map
            .entry(r.agent_id.clone())
            .or_insert_with(|| AgentContribution {
                agent_id: r.agent_id.clone(),
                ..Default::default()
            });
        e.prescriptions += 1;
        match r.verdict.as_str() {
            "attributed" => {
                e.attributed += 1;
                e.decidable += 1;
            }
            "not_attributed" => e.decidable += 1,
            "contradicted" => {
                e.contradicted += 1;
                e.decidable += 1;
            }
            _ => {}
        }
        e.net_avoided_calls += r.net_avoided_calls;
        e.net_avoided_tokens = add_opt(e.net_avoided_tokens, r.net_avoided_tokens);
        if r.est_tokens_per_call == 0 {
            e.token_unmeasured += 1;
        }
    }

    let mut out: Vec<AgentContribution> = map.into_values().collect();
    let total_avoided: f64 = records
        .iter()
        .filter(|r| r.contribution_role == "credited")
        .map(|r| r.net_avoided_calls)
        .sum();
    for a in out.iter_mut() {
        a.net_avoided_calls = round2(a.net_avoided_calls);
        a.share_pct = if total_avoided.abs() > 0.0 {
            round2(a.net_avoided_calls / total_avoided * 100.0)
        } else {
            0.0
        };
    }
    out.sort_by(|x, y| {
        y.net_avoided_calls
            .partial_cmp(&x.net_avoided_calls)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| x.agent_id.cmp(&y.agent_id))
    });
    out
}

/// 总体汇总
pub fn summarize(records: &[ContributionRecord]) -> ContributionSummary {
    let mut s = ContributionSummary {
        total: records.len() as u64,
        ..Default::default()
    };
    for r in records {
        match r.verdict.as_str() {
            "attributed" => {
                s.attributed += 1;
                s.decidable += 1;
            }
            "not_attributed" => {
                s.not_attributed += 1;
                s.decidable += 1;
            }
            "contradicted" => {
                s.contradicted += 1;
                s.decidable += 1;
            }
            "insufficient_control" => s.insufficient_control += 1,
            "insufficient_data" => s.insufficient_data += 1,
            "pending" => s.pending += 1,
            _ => {}
        }
        match r.contribution_role.as_str() {
            "credited" => s.cumulative_avoided_calls += r.net_avoided_calls,
            "debited" => s.cumulative_excess_calls += -r.net_avoided_calls,
            _ => {}
        }
        s.cumulative_net_avoided_tokens = add_opt(s.cumulative_net_avoided_tokens, r.net_avoided_tokens);
        if r.est_tokens_per_call == 0 {
            s.token_unmeasured += 1;
        }
        if r.overlapping_window {
            s.overlapping_count += 1;
        }
    }
    s.cumulative_avoided_calls = round2(s.cumulative_avoided_calls);
    s.cumulative_excess_calls = round2(s.cumulative_excess_calls);
    s.cumulative_net_avoided_calls = round2(s.cumulative_avoided_calls - s.cumulative_excess_calls);
    s.attribution_rate = if s.decidable > 0 {
        round2(s.attributed as f64 * 100.0 / s.decidable as f64)
    } else {
        0.0
    };

    // 窗口级趋势：按可判定处方（时间升序）对半切分，比较两段的净贡献强度
    let mut decidable: Vec<&ContributionRecord> = records
        .iter()
        .filter(|r| {
            matches!(
                r.verdict.as_str(),
                "attributed" | "not_attributed" | "contradicted"
            )
        })
        .collect();
    decidable.sort_by(|a, b| a.pushed_ts.cmp(&b.pushed_ts));
    let series: Vec<(u64, f64)> = decidable.iter().map(|r| (1u64, r.net_avoided_calls)).collect();
    let (trend, note) = classify_trend(&series);
    s.trend = trend;
    s.trend_note = note;
    s
}

/// 标记观测窗重叠（同会话同指纹且推送时刻相距 ≤ 300s）
///
/// 重叠意味着两条处方覆盖了同一批事件，累计值存在重复计量风险。
/// 本 Phase **只标记不合并**——合并口径需与 Phase 94 对齐，留待后续阶段。
pub fn mark_overlaps(records: &mut [ContributionRecord]) {
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, r) in records.iter().enumerate() {
        if r.action_fingerprint.is_empty() {
            continue;
        }
        groups
            .entry((r.conv_id.clone(), r.action_fingerprint.clone()))
            .or_default()
            .push(i);
    }
    for (_, idxs) in groups {
        if idxs.len() < 2 {
            continue;
        }
        for a in 0..idxs.len() {
            for b in (a + 1)..idxs.len() {
                let (i, j) = (idxs[a], idxs[b]);
                let gap = (records[i].pushed_ts - records[j].pushed_ts).abs();
                if gap <= EFFECT_WINDOW_SECS {
                    records[i].overlapping_window = true;
                    records[j].overlapping_window = true;
                }
            }
        }
    }
}

/// 诚实性纪律清单（三端复用同一份字符串）
pub fn discipline_notes() -> Vec<String> {
    vec![
        "累计避免次数是各处方 300s 观测窗内估计之和，同会话相邻窗可能重复计量（逐条已标记 overlapping_window）。".to_string(),
        "净避免次数由 DiD 净差反推（A = −after 基数 × 净差），是估计值，不是实测浪费计数。".to_string(),
        "DiD 无随机化，是观察性准实验，设计偏向低估归因：对照组同期若也在改善，净差会被抵消。".to_string(),
        "反向归因（contradicted）按负贡献计入净额，既不丢弃也不计入「避免」。".to_string(),
        "无对照组、样本不足、after 窗未走满的处方一律不下结论，只计数披露。".to_string(),
        "避免 token 是「单次调用平均 token 成本 × 避免次数」的估算；无计量时报「不可估」，不报 0；部分记录无计量时累计值是不完整和，未计入条数会被披露。".to_string(),
        "日桶以 UTC 00:00 为界，与宿主本地时区可能跨日错位（本地 UTC+8 时 08:00 前的处方落在前一个 UTC 日）。".to_string(),
        "累计净贡献是「相对同期对照形态」的净增量，不等于「总浪费归零」，也不等于 Agent 整体效率提升。".to_string(),
        "触发扫描上限时结果是部分聚合而非全量，报告会显式给出被截断的处方数与会话数。".to_string(),
        "本 Phase 为只读观测，数字随新增处方滚动变化，不是不可变审计结论。".to_string(),
    ]
}

/// 组装口径声明
fn basis_note(
    days: u32,
    agent_id: &str,
    truncated_effects: u64,
    truncated_sessions: u64,
    records_len: usize,
) -> String {
    let mut note = format!(
        "观察性 DiD 净差反推（A = −after 基数 × DiD 净差）；日桶以 UTC 00:00 为界；窗口 {} 天；统计对象 {}",
        days, agent_id
    );
    if truncated_effects > 0 || truncated_sessions > 0 {
        note.push_str(&format!(
            "；触发扫描上限：本报告为部分聚合（截断处方 {} 条 / 会话 {} 个），非全窗口全量",
            truncated_effects, truncated_sessions
        ));
    }
    if records_len >= MAX_RECORDS {
        note.push_str(&format!(
            "；明细仅返回前 {} 条，聚合值基于全量已扫描处方",
            MAX_RECORDS
        ));
    }
    note
}

/// 组装完整报告（纯函数）
pub fn build_report(
    records: &[ContributionRecord],
    agent_id: Option<&str>,
    window_days: u32,
    now_ts: i64,
    truncated_effects: u64,
    truncated_sessions: u64,
) -> ContributionReport {
    let days = window_days.clamp(1, MAX_WINDOW_DAYS);
    let mut summary = summarize(records);
    if summary.decidable == 0 {
        summary.trend = "insufficient_data".to_string();
        summary.trend_note = "窗口内无可判定样本，不下结论".to_string();
    }
    let agent_label = agent_id.unwrap_or("all").to_string();
    let mut detail: Vec<ContributionRecord> = records.to_vec();
    detail.sort_by(|a, b| {
        b.net_avoided_calls
            .partial_cmp(&a.net_avoided_calls)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.pushed_ts.cmp(&a.pushed_ts))
    });
    let detail_truncated = detail.len() > MAX_RECORDS;
    detail.truncate(MAX_RECORDS);
    let truncated = detail_truncated || truncated_effects > 0 || truncated_sessions > 0;

    ContributionReport {
        agent_id: agent_label.clone(),
        window: format!("{}d", days),
        window_days: days,
        generated_at: chrono::DateTime::from_timestamp(now_ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        daily: bucket_by_day(records),
        by_agent: aggregate_by_agent(records),
        summary,
        records: detail,
        truncated,
        truncated_effects,
        truncated_sessions,
        discipline: discipline_notes(),
        basis_note: basis_note(
            days,
            &agent_label,
            truncated_effects,
            truncated_sessions,
            records.len(),
        ),
    }
}

/// 从给定疗效集合构建报告（核心实现；测试与嵌入式调用走这里）
pub fn build_report_from_effects(
    storage: &Storage,
    effects: &[RemedyEffect],
    agent_id: Option<&str>,
    window_days: u32,
    now_ts: i64,
) -> ContributionReport {
    let days = window_days.clamp(1, MAX_WINDOW_DAYS) as i64;
    let from_ts = now_ts - days * 86_400;

    // 全量排序（保留最近 MAX_EFFECTS_SCANNED 条），超限显式披露
    let mut sorted: Vec<&RemedyEffect> = effects.iter().collect();
    sorted.sort_by(|a, b| b.pushed_ts.cmp(&a.pushed_ts));

    // 窗口内谓词（截断前后共用，保证「被上限截断的条数」精确）
    let in_window_total = sorted
        .iter()
        .copied()
        .filter(|e| {
            e.pushed_ts >= from_ts
                && e.pushed_ts <= now_ts
                && match agent_id {
                    Some(a) if !a.is_empty() => e.agent_id == a,
                    _ => true,
                }
        })
        .count();

    sorted.truncate(MAX_EFFECTS_SCANNED);
    let in_window: Vec<&RemedyEffect> = sorted
        .iter()
        .copied()
        .filter(|e| {
            e.pushed_ts >= from_ts
                && e.pushed_ts <= now_ts
                && match agent_id {
                    Some(a) if !a.is_empty() => e.agent_id == a,
                    _ => true,
                }
        })
        .collect();
    // 截断披露只算**窗口内**真正被上限丢弃的处方，窗口外的旧记录不构成缺失
    let truncated_effects = in_window_total.saturating_sub(in_window.len()) as u64;

    // 会话事件：每个会话只查一次
    let mut convs: Vec<String> = Vec::new();
    let mut seen_convs: BTreeSet<String> = BTreeSet::new();
    for e in &in_window {
        if seen_convs.insert(e.conv_id.clone()) {
            convs.push(e.conv_id.clone());
        }
    }
    let truncated_sessions = convs.len().saturating_sub(MAX_SESSIONS_SCANNED) as u64;
    convs.truncate(MAX_SESSIONS_SCANNED);

    let mut events_by_conv: BTreeMap<String, Vec<AuditEventRecord>> = BTreeMap::new();
    for conv in &convs {
        let evs = crate::audit::eagle::remedy::load_session_events(storage, conv);
        events_by_conv.insert(conv.clone(), evs);
    }

    let mut records: Vec<ContributionRecord> = Vec::new();
    let mut skipped_no_events: u64 = 0;
    for eff in &in_window {
        let Some(evs) = events_by_conv.get(&eff.conv_id) else {
            skipped_no_events += 1;
            continue;
        };
        if evs.is_empty() {
            skipped_no_events += 1;
            continue;
        }
        let refs: Vec<&AuditEventRecord> = evs.iter().collect();
        let siblings: Vec<&RemedyEffect> = sorted
            .iter()
            .copied()
            .filter(|e| e.conv_id == eff.conv_id)
            .collect();
        let attr = crate::audit::eagle::attribution::attribute_effect_refs(
            &refs,
            eff,
            &siblings,
            now_ts,
        );

        // token 成本：与 DiD 口径同源（同一套事件过滤）
        let (a_from, a_to) = crate::audit::eagle::effect::after_window(eff.pushed_ts);
        let (token_total, token_calls) = crate::audit::eagle::attribution::fingerprint_token_stats(
            &refs,
            &eff.kind,
            &eff.action_fingerprint,
            a_from,
            a_to,
        );
        let per_call = if token_calls > 0 {
            token_total / token_calls
        } else {
            0
        };

        records.push(estimate_record(&attr, eff.pushed_ts, per_call));
    }

    mark_overlaps(&mut records);
    // 会话上限导致的跳过同样计入「被截断的处方数」，不静默丢弃
    let truncated_effects = truncated_effects + skipped_no_events;
    let mut report = build_report(
        &records,
        agent_id,
        window_days,
        now_ts,
        truncated_effects,
        truncated_sessions,
    );
    report.summary.skipped_no_events = skipped_no_events;
    report
}

/// 从存储与疗效账本构建报告（CLI / MCP / Web 的统一入口）
pub fn build_report_from_storage(
    storage: &Storage,
    agent_id: Option<&str>,
    window_days: u32,
    now_ts: i64,
) -> ContributionReport {
    let effects = crate::audit::eagle::effect::load_effects();
    build_report_from_effects(storage, &effects, agent_id, window_days, now_ts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn attr(verdict: &str, did: f64, after_calls: u64) -> AttributionResult {
        AttributionResult {
            effect_id: "e1".to_string(),
            conv_id: "c1".to_string(),
            agent_id: "a1".to_string(),
            kind: "repeat_call".to_string(),
            action_fingerprint: "hook_pre_guard:edit_file".to_string(),
            treatment_before_hits: 5,
            treatment_before_calls: 6,
            treatment_after_hits: 0,
            treatment_after_calls: after_calls,
            control_before_hits: 5,
            control_before_calls: 6,
            control_after_hits: 5,
            control_after_calls: 6,
            treatment_delta: -0.833_333,
            control_delta: 0.0,
            did_estimate: did,
            verdict: verdict.to_string(),
            note: "note".to_string(),
            basis_note: "basis".to_string(),
            ..Default::default()
        }
    }

    fn rec(verdict: &str, did: f64, after_calls: u64, ts: i64, agent: &str) -> ContributionRecord {
        let mut a = attr(verdict, did, after_calls);
        a.agent_id = agent.to_string();
        estimate_record(&a, ts, 0)
    }

    #[test]
    fn attributed_credits_avoided_calls() {
        let r = estimate_record(&attr("attributed", -0.5, 10), 1_700_000_000, 0);
        assert_eq!(r.contribution_role, "credited");
        assert_eq!(r.net_avoided_calls, 5.0);
        assert_eq!(r.did_estimate, -0.5);
    }

    #[test]
    fn algebraic_identity_matches_counterfactual() {
        // A = after_calls * (t0 + control_delta) - after_hits  ≡  -after_calls * did
        let a = attr("attributed", -0.833_333, 6);
        let t0 = a.treatment_before_hits as f64 / a.treatment_before_calls as f64;
        let identity = a.treatment_after_calls as f64 * (t0 + a.control_delta)
            - a.treatment_after_hits as f64;
        let r = estimate_record(&a, 1_700_000_000, 0);
        assert!((identity - r.net_avoided_calls).abs() < 1e-6);
    }

    #[test]
    fn contradicted_debits_excess() {
        let r = estimate_record(&attr("contradicted", 0.5, 10), 1_700_000_000, 0);
        assert_eq!(r.contribution_role, "debited");
        assert_eq!(r.net_avoided_calls, -5.0);
    }

    #[test]
    fn excluded_verdicts_contribute_nothing() {
        for v in [
            "not_attributed",
            "insufficient_control",
            "insufficient_data",
            "pending",
        ] {
            let r = estimate_record(&attr(v, -0.9, 10), 1_700_000_000, 100);
            assert_eq!(r.contribution_role, "excluded", "verdict={}", v);
            assert_eq!(r.net_avoided_calls, 0.0, "verdict={}", v);
            assert_eq!(r.net_avoided_tokens, None, "verdict={}", v);
        }
    }

    #[test]
    fn token_estimate_none_without_metering() {
        let r = estimate_record(&attr("attributed", -0.5, 10), 1_700_000_000, 0);
        assert_eq!(r.est_tokens_per_call, 0);
        assert_eq!(r.net_avoided_tokens, None);
    }

    #[test]
    fn token_estimate_scales_with_avoided_calls() {
        let r = estimate_record(&attr("attributed", -0.5, 10), 1_700_000_000, 120);
        assert_eq!(r.net_avoided_tokens, Some(600));
        let d = estimate_record(&attr("contradicted", 0.5, 10), 1_700_000_000, 120);
        assert_eq!(d.net_avoided_tokens, Some(-600));
    }

    #[test]
    fn day_key_is_utc() {
        // 2026-11-09T16:30:00Z（本地 UTC+8 已是 11-10 00:30）→ 仍归 UTC 11-09
        let ts = chrono::Utc
            .with_ymd_and_hms(2026, 11, 9, 16, 30, 0)
            .single()
            .map(|d| d.timestamp())
            .unwrap_or(0);
        assert_eq!(day_key(ts), "2026-11-09");
    }

    #[test]
    fn bucket_by_day_groups_by_utc_day() {
        let day1 = chrono::Utc
            .with_ymd_and_hms(2026, 11, 9, 1, 0, 0)
            .single()
            .map(|d| d.timestamp())
            .unwrap_or(0);
        let day2 = chrono::Utc
            .with_ymd_and_hms(2026, 11, 10, 1, 0, 0)
            .single()
            .map(|d| d.timestamp())
            .unwrap_or(0);
        let rs = vec![
            rec("attributed", -0.5, 10, day1, "a1"),
            rec("attributed", -0.5, 10, day1, "a1"),
            rec("contradicted", 0.5, 10, day2, "a2"),
        ];
        let buckets = bucket_by_day(&rs);
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0].day, "2026-11-09");
        assert_eq!(buckets[0].prescriptions, 2);
        assert_eq!(buckets[0].attributed, 2);
        assert_eq!(buckets[1].day, "2026-11-10");
        assert_eq!(buckets[1].contradicted, 1);
        assert_eq!(buckets[1].no_conclusion, 0);
        assert_eq!(buckets[0].trend, "insufficient_data");
    }

    #[test]
    fn aggregate_by_agent_shares_sum_to_100() {
        let rs = vec![
            rec("attributed", -0.5, 10, 1_700_000_000, "a1"),
            rec("attributed", -0.5, 10, 1_700_000_100, "a2"),
        ];
        let aggs = aggregate_by_agent(&rs);
        assert_eq!(aggs.len(), 2);
        let sum: f64 = aggs.iter().map(|a| a.share_pct).sum();
        assert!((sum - 100.0).abs() < 0.01, "share sum = {}", sum);
    }

    #[test]
    fn summary_net_equals_gross_minus_excess() {
        let rs = vec![
            rec("attributed", -0.5, 10, 1_700_000_000, "a1"),
            rec("contradicted", 0.5, 10, 1_700_000_100, "a1"),
            rec("not_attributed", 0.0, 10, 1_700_000_200, "a1"),
            rec("insufficient_control", 0.0, 0, 1_700_000_300, "a1"),
        ];
        let s = summarize(&rs);
        assert_eq!(s.total, 4);
        assert_eq!(s.decidable, 3);
        assert_eq!(s.attributed, 1);
        assert_eq!(s.not_attributed, 1);
        assert_eq!(s.contradicted, 1);
        assert_eq!(s.insufficient_control, 1);
        assert_eq!(s.cumulative_avoided_calls, 5.0);
        assert_eq!(s.cumulative_excess_calls, 5.0);
        assert_eq!(s.cumulative_net_avoided_calls, 0.0);
        assert!((s.attribution_rate - 33.33).abs() < 0.01);
    }

    #[test]
    fn classify_trend_four_verdicts() {
        let improving = classify_trend(&[(1, 0.0), (1, 0.0), (1, 4.0), (1, 4.0)]);
        assert_eq!(improving.0, "improving");
        let weakening = classify_trend(&[(1, 4.0), (1, 4.0), (1, 0.0), (1, 0.0)]);
        assert_eq!(weakening.0, "weakening");
        let flat = classify_trend(&[(1, 2.0), (1, 2.0), (1, 2.0), (1, 2.0)]);
        assert_eq!(flat.0, "flat");
        let thin = classify_trend(&[(1, 2.0)]);
        assert_eq!(thin.0, "insufficient_data");
    }

    #[test]
    fn classify_trend_respects_epsilon() {
        // 每侧可判定数需 ≥ 2（门槛 MIN_TREND_DECIDABLE），故用 4 段序列
        // 差 0.4 次/处方 → 持平；差 0.6 → 增强
        assert_eq!(classify_trend(&[(1, 0.0), (1, 0.0), (1, 0.4), (1, 0.4)]).0, "flat");
        assert_eq!(
            classify_trend(&[(1, 0.0), (1, 0.0), (1, 0.6), (1, 0.6)]).0,
            "improving"
        );
        // 单侧可判定数不足 → 样本不足
        assert_eq!(
            classify_trend(&[(1, 0.0), (1, 0.4)]).0,
            "insufficient_data"
        );
    }

    #[test]
    fn mark_overlaps_flags_same_session_same_fingerprint() {
        let mut rs = vec![
            rec("attributed", -0.5, 10, 1_700_000_000, "a1"),
            rec("attributed", -0.5, 10, 1_700_000_100, "a1"),
            rec("attributed", -0.5, 10, 1_700_000_000 + 86_400, "a1"),
        ];
        rs[0].conv_id = "c1".to_string();
        rs[1].conv_id = "c1".to_string();
        rs[2].conv_id = "c1".to_string();
        mark_overlaps(&mut rs);
        assert!(rs[0].overlapping_window);
        assert!(rs[1].overlapping_window);
        assert!(!rs[2].overlapping_window, "相隔一天不构成重叠");
    }

    #[test]
    fn token_unmeasured_counted_for_disclosure() {
        // 一条可估、一条无计量 → 累计值是不完整和，未计入条数必须被披露
        let mut rs = vec![
            rec("attributed", -0.5, 10, 1_700_000_000, "a1"),
            rec("attributed", -0.5, 10, 1_700_000_100, "a1"),
        ];
        rs[0].est_tokens_per_call = 120;
        rs[0].net_avoided_tokens = Some(600);
        let s = summarize(&rs);
        assert_eq!(s.token_unmeasured, 1);
        assert_eq!(s.cumulative_net_avoided_tokens, Some(600));
        let buckets = bucket_by_day(&rs);
        assert_eq!(buckets[0].token_unmeasured, 1);
        let aggs = aggregate_by_agent(&rs);
        assert_eq!(aggs[0].token_unmeasured, 1);
    }

    #[test]
    fn discipline_notes_have_ten_items() {
        let notes = discipline_notes();
        assert_eq!(notes.len(), 10);
        assert!(notes.iter().all(|n| !n.trim().is_empty()));
    }

    #[test]
    fn report_discloses_truncation_and_stable_keys() {
        let rs = vec![rec("attributed", -0.5, 10, 1_700_000_000, "a1")];
        let rep = build_report(&rs, None, 7, 1_700_000_500, 12, 3);
        assert!(rep.truncated);
        assert_eq!(rep.truncated_effects, 12);
        assert_eq!(rep.truncated_sessions, 3);
        assert!(rep.basis_note.contains("部分聚合"));
        assert_eq!(rep.discipline.len(), 10);
        let v = serde_json::to_value(&rep).unwrap_or(serde_json::Value::Null);
        for k in [
            "summary",
            "daily",
            "by_agent",
            "records",
            "discipline",
            "basis_note",
            "truncated",
        ] {
            assert!(v.get(k).is_some(), "缺少字段 {}", k);
        }
    }
}
