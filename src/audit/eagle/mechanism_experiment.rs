//! Phase 98: 机制级随机化实验（分析侧 · 因果效应 + 反事实校准 + 安慰剂）
//!
//! Phase 97 把随机化用在「Eagle 会话级处方」一条链上；本模块把同一套
//! **随机分组 → 会话级聚合 → ATE → 偏差校准**用到本体节流机制上，
//! 让「本体替 Agent 省了多少」从「规则基线估算」升级为「随机实验因果估计」。
//!
//! 三个数（三者口径不同、**不可相加**）：
//!
//! | # | 指标 | 口径 | 真值 |
//! |---|---|---|---|
//! | ① | 随机化 ATE | `mean(outcome\|control) − mean(outcome\|treatment)`，outcome = 结局窗内该机制所辖动作的**实际输出 token** | 真实因果效应（正值 = 机制省下的 token） |
//! | ② | 本体反事实估算 | 立即臂里逐次干预「本可节省的字节」合计 | 本体自估（偏乐观） |
//! | ③ | 安慰剂 | **标签打乱重算**后的 \|ATE\| 分布 | 应 ≈ 0；真实效应应显著超出 |
//!
//! **偏差 = ② − ①** —— 直接量化「本体自估比因果效应高估/低估了多少」。
//!
//! 边界：只读聚合（不写账本、不改配置、不阻断动作）；
//! 零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::audit::eagle::effect::EFFECT_WINDOW_SECS;
use crate::audit::eagle::experiment::{
    ate_estimate, bias_estimate, summarize_arm, AbAssignment, AbRecord, ArmStats, ARM_CONTROL,
    ARM_TREATMENT, MAX_WINDOW_DAYS,
};
use crate::hooks::mech_experiment::{MechAssignment, MechIntervention, Mechanism};

/// 安慰剂重算轮次（固定，保证可复算）
pub const PLACEBO_ROUNDS: usize = 200;

/// 单个会话在某个机制上的实验记录
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechanismSessionRecord {
    /// 会话 ID
    pub conv_id: String,
    /// 归属 Agent
    pub agent_id: String,
    /// 机制标识
    pub mechanism: String,
    /// 随机臂
    pub arm: String,
    /// 分配时刻（Unix 秒）
    pub assigned_ts: i64,
    /// 应生效时刻
    pub deliver_at: i64,
    /// 机制状态：`deferred` / `delivered` / `expired`
    pub status: String,
    /// 结局窗内该机制所辖动作的实际输出 token（None = 不可估，**不拿 0 充数**）
    pub outcome_tokens: Option<u64>,
    /// 本体反事实估算：该会话已生效干预「本可节省的字节」
    pub applied_saved_bytes: u64,
    /// 被搁置干预「本可节省的字节」（延迟臂的潜在节省）
    pub withheld_saved_bytes: u64,
    /// 该会话的机制干预次数（结局窗内）
    pub interventions: u64,
    /// 其中真正生效的次数
    pub applied_interventions: u64,
    /// 结局窗**外**的干预次数（单列披露，不计入 ② 反事实估算）
    pub out_of_window_interventions: u64,
    /// 是否可判定（outcome 可估）
    pub decidable: bool,
}

/// 单臂统计（会话级）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MechanismArmStats {
    /// 臂名
    pub arm: String,
    /// 会话数（随机化单元 = 统计单元）
    pub sessions: u64,
    /// 可判定会话数（outcome 可估）
    pub decidable_sessions: u64,
    /// 可判定会话占比
    pub decidable_rate: f64,
    /// 会话级平均实际输出 token
    pub mean_outcome_tokens: Option<f64>,
    /// 会话级平均「已生效干预的反事实节省」（token）
    pub mean_applied_saved_tokens: Option<f64>,
    /// 仍待生效（延迟臂未到期）
    pub deferred: u64,
    /// 已生效
    pub delivered: u64,
    /// 已过期（会话先结束）
    pub expired: u64,
    /// 结局窗内干预次数（两臂合计）
    pub interventions: u64,
    /// 结局窗内真正生效的干预次数
    pub applied_interventions: u64,
    /// 结局窗外的干预次数（单列披露——主估计不做选择性排除）
    pub out_of_window_interventions: u64,
}

/// 机制实验汇总
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MechanismExperimentSummary {
    /// 统计窗口天数
    pub window_days: u32,
    /// 生成时刻（ISO 8601）
    pub generated_at: String,
    /// 机制标识
    pub mechanism: String,
    /// 账本中是否存在分配记录（区分「实验未开」与「开了但没数据」）
    pub has_assignments: bool,
    /// 本轮随机化盐
    pub salt: String,
    /// 窗口内分配总数
    pub total_sessions: u64,
    /// 立即臂统计
    pub treatment: MechanismArmStats,
    /// 延迟臂统计
    pub control: MechanismArmStats,
    /// ① 随机化因果效应（token；**正值 = 机制省下的 token**）
    pub ate_saved_tokens: Option<f64>,
    /// ①' 干净对比：仅用「其它机制均在立即臂」的会话（隔离机制间耦合）
    pub ate_clean_saved_tokens: Option<f64>,
    /// ② 本体反事实估算（token；来自立即臂已生效干预的节省估算）
    pub counterfactual_saved_tokens: Option<f64>,
    /// ② − ① 偏差（正值 = 本体自估高于因果效应）
    pub bias_tokens: Option<f64>,
    /// ③ 安慰剂 |ATE| 均值
    pub placebo_ate_mean: Option<f64>,
    /// ③ 安慰剂 |ATE| 的 95 分位
    pub placebo_ate_p95: Option<f64>,
    /// 真实效应是否显著超出安慰剂分布
    pub exceeds_placebo: bool,
    /// 总判定
    pub verdict: String,
    /// 判定说明
    pub verdict_note: String,
}

/// 机制随机化实验报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MechanismExperimentReport {
    /// 作用域（恒为 `global`）
    pub scope: String,
    /// 汇总
    pub summary: MechanismExperimentSummary,
    /// 诚实性纪律
    pub discipline: Vec<String>,
    /// 逐会话记录
    pub records: Vec<MechanismSessionRecord>,
    /// 是否被截断
    pub truncated: bool,
    /// 口径声明
    pub basis_note: String,
}

/// 字节 → token 估算（与 `attribution::event_est_tokens` 同口径：bytes / 4）
fn bytes_to_tokens(bytes: u64) -> u64 {
    bytes / 4
}

/// 会话 transcript 路径（AGY brain 目录）
pub fn find_transcript(conv_id: &str) -> Option<std::path::PathBuf> {
    let analyzer = crate::hooks::token_audit::TokenAuditAnalyzer::default_host();
    let opts = crate::hooks::token_audit::TokenAuditOptions {
        session: Some(conv_id.to_string()),
        ..Default::default()
    };
    let targets = analyzer.resolve_targets(&opts).ok()?;
    targets.into_iter().next().map(|(_, path, _)| path)
}

/// 结局窗内、属于所辖动作集合的**实际输出 token**
///
/// 只读扫描 transcript（不写缓存）：`PLANNER_RESPONSE.tool_calls` 维护工具名 FIFO 队列，
/// 紧随其后的 `GENERIC` 记录即该次工具调用的输出正文。
pub fn scan_outcome_tokens(
    transcript_path: &std::path::Path,
    from_ts: i64,
    to_ts: i64,
    governed_tools: &[&str],
) -> Option<u64> {
    let raw = std::fs::read_to_string(transcript_path).ok()?;
    let mut queue: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut bytes = 0u64;
    let mut matched = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let ev_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let ts = v
            .get("created_at")
            .and_then(|t| t.as_str())
            .and_then(parse_iso8601);
        match ev_type {
            "PLANNER_RESPONSE" => {
                if let Some(calls) = v.get("tool_calls").and_then(|c| c.as_array()) {
                    for call in calls {
                        let name = call
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("unknown_tool")
                            .to_lowercase();
                        queue.push_back(name);
                    }
                }
            }
            "GENERIC" => {
                let name = queue.pop_front().unwrap_or_else(|| "unknown_tool".to_string());
                let in_window = ts.map(|t| t >= from_ts && t <= to_ts).unwrap_or(false);
                if in_window && governed_tools.iter().any(|g| *g == name) {
                    let content = v.get("content").and_then(|c| c.as_str()).unwrap_or("");
                    bytes += content.len() as u64;
                    matched = true;
                }
            }
            _ => {}
        }
    }
    if !matched {
        return None;
    }
    Some(bytes_to_tokens(bytes))
}

/// ISO 8601 → Unix 秒
fn parse_iso8601(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|d| d.timestamp())
}

/// 把机制分配记录映射为 Phase 97 的 `AbRecord`（复用同一套会话级聚合与 ATE 口径）
///
/// Δ 的含义与 Phase 97 相反：Phase 97 衡量「命中率下降」（负值更好），
/// 本模块衡量「实际输出 token」（**正值 = 机制省下的 token**）。
fn to_ab_records(
    assignments: &[MechAssignment],
    outcomes: &BTreeMap<String, Option<u64>>,
    applied_savings: &BTreeMap<String, u64>,
    mechanism: Mechanism,
    now_ts: i64,
) -> Vec<AbRecord> {
    assignments
        .iter()
        .map(|a| {
            let outcome = outcomes.get(&a.conv_id).copied().flatten();
            // 延迟臂逾期仍未生效 → 派生为 expired（会话先结束），如实披露
            let effective_status = if a.status == "deferred" && now_ts > a.deliver_at {
                "expired".to_string()
            } else {
                a.status.clone()
            };
            let assignment = AbAssignment {
                exp_id: a.exp_id.clone(),
                conv_id: a.conv_id.clone(),
                agent_id: a.agent_id.clone(),
                arm: a.arm.clone(),
                kind: a.mechanism.clone(),
                action_fingerprint: mechanism.governed_tools().join(","),
                target_id: String::new(),
                assigned_ts: a.assigned_ts,
                assigned_at: a.assigned_at.clone(),
                deliver_at: a.deliver_at,
                delivered_ts: if a.status == "deferred" { 0 } else { a.assigned_ts },
                delivered_bytes: applied_savings.get(&a.conv_id).copied().unwrap_or(0),
                status: effective_status.clone(),
                salt: a.salt.clone(),
                control_pct: 0,
            };
            AbRecord {
                assignment,
                delta: outcome.map(|t| -(t as f64)),
                observational_did: None,
                verdict: if outcome.is_some() {
                    "estimable".to_string()
                } else {
                    "insufficient_data".to_string()
                },
                decidable: outcome.is_some(),
                onset_ts: Some(a.assigned_ts),
                onset_in_window: true,
                effective_status,
                note: String::new(),
            }
        })
        .collect()
}

/// 单臂统计（机制口径；从 Phase 97 的 `ArmStats` 派生）
fn mechanism_arm_stats(
    st: &ArmStats,
    records: &[AbRecord],
    applied_savings: &BTreeMap<String, u64>,
    intervention_counts: &BTreeMap<String, (u64, u64, u64)>,
) -> MechanismArmStats {
    let mut out = MechanismArmStats {
        arm: st.arm.clone(),
        sessions: st.sessions,
        decidable_sessions: st.decidable_records,
        decidable_rate: st.decidable_rate,
        deferred: st.deferred,
        delivered: st.delivered,
        expired: st.expired,
        ..Default::default()
    };
    out.mean_outcome_tokens = st.mean_delta.map(|d| -d);
    let savings: Vec<f64> = records
        .iter()
        .filter(|r| r.assignment.arm == st.arm)
        .map(|r| applied_savings.get(&r.assignment.conv_id).copied().unwrap_or(0) as f64)
        .collect();
    out.mean_applied_saved_tokens = if savings.is_empty() {
        None
    } else {
        let mean = savings.iter().sum::<f64>() / savings.len() as f64;
        Some(bytes_to_tokens(mean.round() as u64) as f64)
    };
    for r in records.iter().filter(|r| r.assignment.arm == st.arm) {
        let (total, applied, out_of_window) = intervention_counts
            .get(&r.assignment.conv_id)
            .copied()
            .unwrap_or((0, 0, 0));
        out.interventions += total;
        out.applied_interventions += applied;
        out.out_of_window_interventions += out_of_window;
    }
    out
}

/// 标签打乱安慰剂：按确定性哈希重排臂标签后重算 |ATE|
pub fn placebo_distribution(records: &[AbRecord], rounds: usize, salt: &str) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for round in 0..rounds {
        let shuffled: Vec<AbRecord> = records
            .iter()
            .map(|r| {
                let mut c = r.clone();
                let digest = crate::benchmark::provenance::sha256_hex(&format!(
                    "{}|{}|{}",
                    salt, round, r.assignment.conv_id
                ));
                let flip = digest
                    .chars()
                    .next()
                    .and_then(|ch| ch.to_digit(16))
                    .map(|d| d % 2 == 0)
                    .unwrap_or(false);
                c.assignment.arm = if flip {
                    ARM_TREATMENT.to_string()
                } else {
                    ARM_CONTROL.to_string()
                };
                c
            })
            .collect();
        let t = summarize_arm(ARM_TREATMENT, &shuffled);
        let c = summarize_arm(ARM_CONTROL, &shuffled);
        if let Some(ate) = ate_estimate(&t, &c) {
            out.push(ate.abs());
        }
    }
    out
}

/// 诚实性纪律（三端同源复用）
pub fn discipline_notes() -> Vec<String> {
    vec![
        "随机化只保证分组无偏，不保证样本有代表性；结论只在被随机化的会话范围内成立，不外推。".to_string(),
        "延迟臂不是「关掉机制」，是「晚点生效」：到期必生效；会话先结束记 expired 并披露，不补投到别的会话。".to_string(),
        "延迟时长强制大于结局窗（程序下限），否则机制会在结局窗内提前生效、窗口被污染。".to_string(),
        "机制间耦合未消除：outline 寄生于 guard 的切片产物（二者同臂）；read_ledger 的重叠裁剪子效应依赖 guard 切片。".to_string(),
        "反馈回路偏保守：延迟臂上下文膨胀会触发水位升档并收紧其它预算，部分抵消关停机制的效果 → 因果效应偏向低估。".to_string(),
        "outcome 依赖客户端 transcript：缺失时该会话「不可估」，不拿 0 充数；可判定率单列披露；覆盖范围按「机制所辖动作」限定——guard 组覆盖读文件与检索类工具，**不含 shell 层 `rg`/`grep`/`find` 限流**（输出长度事前不可估），distill 组延迟臂无标记 → 该臂反事实估算不可得。".to_string(),
        "符号约定：本报告 ATE 为「正值 = 机制省下的 token」，与 Phase 97 处方 ATE（负值更好）相反。".to_string(),
        "① 随机化 ATE、② 本体反事实估算、③ 安慰剂三套口径不可相加；偏差仅作对照，不进净值公式。".to_string(),
        "安慰剂为标签打乱重算，非真随机对照；真实效应未显著超出安慰剂分布时判「不可归因」。".to_string(),
        "机制级随机化只在具备会话标识的 hook bridge 路径生效；MCP body_hook_pre 无会话标识，不参与分组。".to_string(),
        "实验默认关闭，开启即代表知情同意；关闭时运行时行为与未开实验完全一致。".to_string(),
        "数字随新增数据滚动变化，不是不可变审计结论。".to_string(),
    ]
}

/// 构建机制随机化实验报告
pub fn build_report(
    mechanism: Mechanism,
    window_days: u32,
    now_ts: i64,
    all_assignments: &[MechAssignment],
    interventions: &[MechIntervention],
) -> MechanismExperimentReport {
    let days = window_days.clamp(1, MAX_WINDOW_DAYS);
    let from_ts = now_ts - (days as i64) * 86_400;
    let scoped: Vec<MechAssignment> = all_assignments
        .iter()
        .filter(|a| a.mechanism == mechanism.as_str() && a.assigned_ts >= from_ts)
        .cloned()
        .collect();

    let mut outcomes: BTreeMap<String, Option<u64>> = BTreeMap::new();
    let mut applied_savings: BTreeMap<String, u64> = BTreeMap::new();
    let mut withheld_savings: BTreeMap<String, u64> = BTreeMap::new();
    // (结局窗内总数, 窗内生效数, 窗外干预数)
    let mut intervention_counts: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    for a in &scoped {
        let to_ts = a.assigned_ts + EFFECT_WINDOW_SECS;
        let outcome = find_transcript(&a.conv_id).and_then(|p| {
            scan_outcome_tokens(&p, a.assigned_ts, to_ts, mechanism.governed_tools())
        });
        outcomes.insert(a.conv_id.clone(), outcome);
        let mut applied = 0u64;
        let mut withheld = 0u64;
        let mut total = 0u64;
        let mut applied_count = 0u64;
        let mut out_of_window = 0u64;
        for i in interventions {
            if i.mechanism != mechanism.as_str() || i.conv_id != a.conv_id {
                continue;
            }
            if i.ts < a.assigned_ts || i.ts > to_ts {
                // 窗外记录单列——不计入 ② 反事实估算，也不按「治疗是否生效」筛掉会话
                out_of_window += 1;
                continue;
            }
            total += 1;
            if i.applied {
                applied_count += 1;
                applied += i.estimated_saved_bytes;
            } else {
                withheld += i.estimated_saved_bytes;
            }
        }
        applied_savings.insert(a.conv_id.clone(), applied);
        withheld_savings.insert(a.conv_id.clone(), withheld);
        intervention_counts.insert(a.conv_id.clone(), (total, applied_count, out_of_window));
    }

    let records = to_ab_records(&scoped, &outcomes, &applied_savings, mechanism, now_ts);
    let arm_t = summarize_arm(ARM_TREATMENT, &records);
    let arm_c = summarize_arm(ARM_CONTROL, &records);
    let ate = ate_estimate(&arm_t, &arm_c);

    let treatment_stats = mechanism_arm_stats(&arm_t, &records, &applied_savings, &intervention_counts);
    let control_stats = mechanism_arm_stats(&arm_c, &records, &applied_savings, &intervention_counts);

    // 干净对比：仅保留「其它机制全部处于立即臂」的会话（隔离机制间耦合）
    let clean_convs = clean_stratum(all_assignments, mechanism, &scoped);
    let clean_records: Vec<AbRecord> = records
        .iter()
        .filter(|r| clean_convs.contains(&r.assignment.conv_id))
        .cloned()
        .collect();
    let ate_clean = ate_estimate(
        &summarize_arm(ARM_TREATMENT, &clean_records),
        &summarize_arm(ARM_CONTROL, &clean_records),
    );

    let placebo = placebo_distribution(&records, PLACEBO_ROUNDS, mechanism.as_str());
    let placebo_mean = if placebo.is_empty() {
        None
    } else {
        Some(placebo.iter().sum::<f64>() / placebo.len() as f64)
    };
    let placebo_p95 = percentile(&placebo, 0.95);
    let exceeds_placebo = match (ate, placebo_p95) {
        (Some(a), Some(p)) => a.abs() > p,
        _ => false,
    };

    let counterfactual_tokens = treatment_stats.mean_applied_saved_tokens;
    let bias = bias_estimate(counterfactual_tokens, ate);

    let (verdict, verdict_note) = decide_verdict(ate, exceeds_placebo, &treatment_stats, &control_stats);

    let mut session_records: Vec<MechanismSessionRecord> = Vec::new();
    for r in &records {
        let (total, applied_count, out_of_window) = intervention_counts
            .get(&r.assignment.conv_id)
            .copied()
            .unwrap_or((0, 0, 0));
        session_records.push(MechanismSessionRecord {
            conv_id: r.assignment.conv_id.clone(),
            agent_id: r.assignment.agent_id.clone(),
            mechanism: mechanism.as_str().to_string(),
            arm: r.assignment.arm.clone(),
            assigned_ts: r.assignment.assigned_ts,
            deliver_at: r.assignment.deliver_at,
            status: r.effective_status.clone(),
            outcome_tokens: r.delta.map(|d| (-d) as u64),
            applied_saved_bytes: applied_savings
                .get(&r.assignment.conv_id)
                .copied()
                .unwrap_or(0),
            withheld_saved_bytes: withheld_savings
                .get(&r.assignment.conv_id)
                .copied()
                .unwrap_or(0),
            interventions: total,
            applied_interventions: applied_count,
            out_of_window_interventions: out_of_window,
            decidable: r.decidable,
        });
    }
    session_records.sort_by(|a, b| a.assigned_ts.cmp(&b.assigned_ts).then(a.conv_id.cmp(&b.conv_id)));

    let truncated = session_records.len() > 500;
    session_records.truncate(500);

    MechanismExperimentReport {
        scope: "global".to_string(),
        summary: MechanismExperimentSummary {
            window_days: days,
            generated_at: chrono::Utc::now().to_rfc3339(),
            mechanism: mechanism.as_str().to_string(),
            has_assignments: !scoped.is_empty(),
            salt: scoped
                .first()
                .map(|a| a.salt.clone())
                .unwrap_or_default(),
            total_sessions: scoped.len() as u64,
            treatment: treatment_stats,
            control: control_stats,
            ate_saved_tokens: ate,
            ate_clean_saved_tokens: ate_clean,
            counterfactual_saved_tokens: counterfactual_tokens,
            bias_tokens: bias,
            placebo_ate_mean: placebo_mean,
            placebo_ate_p95: placebo_p95,
            exceeds_placebo,
            verdict,
            verdict_note,
        },
        discipline: discipline_notes(),
        records: session_records,
        truncated,
        basis_note: build_basis_note(&scoped, &records),
    }
}

/// 「其它机制全部处于立即臂」的会话集合（干净对比的分层）
fn clean_stratum(
    all_assignments: &[MechAssignment],
    mechanism: Mechanism,
    scoped: &[MechAssignment],
) -> BTreeSet<String> {
    let mut others: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for a in all_assignments {
        if a.mechanism == mechanism.as_str() {
            continue;
        }
        others
            .entry(a.conv_id.as_str())
            .or_default()
            .push(a.arm.as_str());
    }
    scoped
        .iter()
        .filter(|a| {
            others
                .get(a.conv_id.as_str())
                .map(|arms| arms.iter().all(|arm| *arm == ARM_TREATMENT))
                .unwrap_or(true)
        })
        .map(|a| a.conv_id.clone())
        .collect()
}

/// 判定
fn decide_verdict(
    ate: Option<f64>,
    exceeds_placebo: bool,
    treatment: &MechanismArmStats,
    control: &MechanismArmStats,
) -> (String, String) {
    match ate {
        None => (
            "insufficient_data".to_string(),
            format!(
                "样本不足：立即臂可判定 {} 个会话、延迟臂可判定 {} 个会话，且未产出可估结局量 → 不下结论。",
                treatment.decidable_sessions, control.decidable_sessions
            ),
        ),
        Some(v) => {
            if !exceeds_placebo {
                return (
                    "not_attributed".to_string(),
                    format!(
                        "真实效应 {:+.0} tok 未超出安慰剂分布 → 不能断言因果，判「不可归因」。",
                        v
                    ),
                );
            }
            if v > 0.0 {
                (
                    "causal_confirmed".to_string(),
                    format!(
                        "随机化对照证实：该机制因果节省 {:+.0} tok/会话（延迟臂比立即臂多消耗）。",
                        v
                    ),
                )
            } else {
                (
                    "contradicted".to_string(),
                    format!(
                        "随机化对照反证：该机制因果节省 {:+.0} tok/会话（方向与预期相反，可能存在帮倒忙）。",
                        v
                    ),
                )
            }
        }
    }
}

/// 口径声明
fn build_basis_note(assignments: &[MechAssignment], records: &[AbRecord]) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "机制级随机化实验：会话为随机化单元与统计单元，分组分数只由 salt|机制|会话 决定。共 {} 个会话进入窗口。",
        assignments.len()
    ));
    let decidable = records.iter().filter(|r| r.decidable).count();
    parts.push(format!(
        "结局量口径：结局窗（分配时刻起 {}s）内该机制所辖动作的实际输出 token；可判定 {}/{} 个会话。",
        EFFECT_WINDOW_SECS,
        decidable,
        records.len()
    ));
    parts.push(
        "① 随机化 ATE = 延迟臂平均输出 − 立即臂平均输出（正值 = 机制省下的 token）；② 本体反事实估算来自立即臂已生效干预的节省估算；③ 安慰剂为标签打乱重算。"
            .to_string(),
    );
    parts.push(
        "① ② ③ 三套口径不可相加；偏差 ②−① 仅量化「本体自估 vs 因果效应」的差距，不进净值公式。"
            .to_string(),
    );
    parts.push(
        "治疗落地用机制账本核实：结局窗外的干预记录单列计数（不进 ② 反事实估算），主估计不按「治疗是否生效」筛掉会话。"
            .to_string(),
    );
    parts.join(" ")
}

/// 百分位（线性插值，None = 样本为空）
pub fn percentile(values: &[f64], q: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    Some(sorted[lo] * (1.0 - frac) + sorted[hi] * frac)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assignment(conv: &str, arm: &str, ts: i64, mech: Mechanism) -> MechAssignment {
        MechAssignment {
            exp_id: format!("exp-{}-{}", mech.as_str(), conv),
            mechanism: mech.as_str().to_string(),
            conv_id: conv.to_string(),
            agent_id: "agt".to_string(),
            arm: arm.to_string(),
            salt: "v1|guard".to_string(),
            control_pct: 50,
            assigned_ts: ts,
            assigned_at: "2026-01-01T00:00:00Z".to_string(),
            deliver_at: if arm == ARM_CONTROL { ts + 600 } else { ts },
            status: if arm == ARM_CONTROL {
                "deferred".to_string()
            } else {
                "delivered".to_string()
            },
            defer_seconds: 600,
        }
    }

    fn intervention(conv: &str, mech: Mechanism, saved: u64, applied: bool) -> MechIntervention {
        MechIntervention {
            mechanism: mech.as_str().to_string(),
            conv_id: conv.to_string(),
            agent_id: "agt".to_string(),
            arm: if applied { ARM_TREATMENT } else { ARM_CONTROL }.to_string(),
            ts: 1000,
            decision: "overwrite".to_string(),
            estimated_saved_bytes: saved,
            applied,
            target: "/tmp/x".to_string(),
        }
    }

    #[test]
    fn percentile_basics() {
        assert_eq!(percentile(&[], 0.5), None);
        assert_eq!(percentile(&[4.0], 0.95), Some(4.0));
        let v = percentile(&[1.0, 2.0, 3.0, 4.0], 0.5).unwrap();
        assert!((v - 2.5).abs() < 1e-9);
    }

    #[test]
    fn bytes_to_tokens_uses_quarter_ratio() {
        assert_eq!(bytes_to_tokens(400), 100);
        assert_eq!(bytes_to_tokens(0), 0);
    }

    #[test]
    fn report_without_assignments_is_insufficient() {
        let report = build_report(Mechanism::Guard, 7, 10_000, &[], &[]);
        assert!(!report.summary.has_assignments);
        assert_eq!(report.summary.verdict, "insufficient_data");
        assert_eq!(report.discipline.len(), 12);
    }

    #[test]
    fn report_json_has_stable_top_level_keys() {
        let report = build_report(Mechanism::Guard, 7, 10_000, &[], &[]);
        let v = serde_json::to_value(&report).unwrap();
        for key in ["scope", "summary", "discipline", "records", "truncated", "basis_note"] {
            assert!(v.get(key).is_some(), "缺少顶层键 {}", key);
        }
    }

    #[test]
    fn assignments_are_scoped_to_mechanism_and_window() {
        let mech = Mechanism::Guard;
        let other = Mechanism::Distill;
        let now = 10_000_000i64;
        let assignments = vec![
            assignment("c1", ARM_TREATMENT, now - 100, mech),
            assignment("c2", ARM_CONTROL, now - 100, mech),
            assignment("c3", ARM_TREATMENT, now - 100, other),
            assignment("c4", ARM_TREATMENT, now - 100 * 86_400, mech),
        ];
        let report = build_report(mech, 7, now, &assignments, &[]);
        assert_eq!(report.summary.total_sessions, 2, "只应统计本机制且在窗口内的会话");
    }

    #[test]
    fn clean_stratum_keeps_sessions_without_other_mechanisms() {
        let mech = Mechanism::Guard;
        let now = 10_000_000i64;
        let scoped = vec![assignment("c1", ARM_TREATMENT, now - 100, mech)];
        let all = vec![
            assignment("c1", ARM_TREATMENT, now - 100, mech),
            assignment("c2", ARM_CONTROL, now - 100, Mechanism::Distill),
        ];
        let clean = clean_stratum(&all, mech, &scoped);
        assert!(clean.contains("c1"), "本机制会话无其它机制 → 应入选干净层");
    }

    #[test]
    fn placebo_distribution_is_deterministic() {
        let mech = Mechanism::Guard;
        let now = 10_000_000i64;
        let assignments = vec![
            assignment("c1", ARM_TREATMENT, now - 100, mech),
            assignment("c2", ARM_CONTROL, now - 100, mech),
        ];
        let interventions = vec![intervention("c1", mech, 4000, true)];
        let r1 = build_report(mech, 7, now, &assignments, &interventions);
        let r2 = build_report(mech, 7, now, &assignments, &interventions);
        assert_eq!(r1.summary.verdict, r2.summary.verdict);
        assert_eq!(
            r1.summary.placebo_ate_mean.is_some(),
            r2.summary.placebo_ate_mean.is_some()
        );
    }

    #[test]
    fn out_of_window_interventions_are_counted_separately() {
        let mech = Mechanism::Guard;
        let now = 10_000_000i64;
        let assigned_ts = now - 100;
        let assignments = vec![assignment("c1", ARM_TREATMENT, assigned_ts, mech)];
        // 窗内一条（生效），窗外一条（远离结局窗）
        let mut in_window = intervention("c1", mech, 4000, true);
        in_window.ts = assigned_ts + 10;
        let mut outside = intervention("c1", mech, 8000, true);
        outside.ts = assigned_ts + EFFECT_WINDOW_SECS + 500;
        let report = build_report(mech, 7, now, &assignments, &[in_window, outside]);

        let rec = &report.records[0];
        assert_eq!(rec.interventions, 1, "窗内干预计入");
        assert_eq!(rec.out_of_window_interventions, 1, "窗外干预单列");
        assert_eq!(rec.applied_saved_bytes, 4000, "窗外记录的节省不进 ② 反事实估算");
        assert_eq!(report.summary.treatment.interventions, 1);
        assert_eq!(report.summary.treatment.out_of_window_interventions, 1);
        assert_eq!(report.summary.treatment.applied_interventions, 1);
    }
}
