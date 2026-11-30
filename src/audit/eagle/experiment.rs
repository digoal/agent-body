//! Phase 97: 随机化对照组（严格 A/B · 因果校准）
//!
//! Phase 94 的 DiD 是**观察性准实验**——对照组不是随机分配的，而是按确定性规则挑出来的
//! 「同期同会话未被处方的同口径替身」。它的纪律第 1 条写得很直白：
//!
//! > **无随机化**——这是观察性准实验，不是随机 A/B；结论只能表述为「与处方相关的净降幅」。
//!
//! 于是 Phase 95 的累计净贡献 token、Phase 96 的 ROI，都只是**相关**，不是**因果**。
//! 本 Phase 把这一步补上：**真随机分组 + 延迟投递**得到一个真对照，再用同一套统计函数
//! 算出三个数——
//!
//! | # | 指标 | 口径 | 真值 |
//! |---|---|---|---|
//! | ① | 随机化 ATE | `mean(Δ_处理) − mean(Δ_对照)`，随机分组保证无选择偏差 | 真实效应 |
//! | ② | 观察性 DiD 估计 | Phase 94 同款估计器在处理臂上的均值 | 未知（可能偏） |
//! | ③ | 安慰剂估计 | Phase 94 同款估计器在对照臂上的均值 | **应为 0** |
//!
//! 偏差校准 = ② − ①；③ 是估计器在「本该无效」处的假阳性幅度。
//!
//! ## 三个数同源（代码层保证口径一致）
//!
//! 所有数值都来自 `attribution::attribute_effect_refs` **一个函数**——它内部用
//! `scoped_events` + `fingerprint_stats` 算完 before/after 两窗的命中率，产出
//! `AttributionResult`。本模块**不新写任何统计代码**，只做分组与汇总。
//!
//! 关键事实：`treatment_*` 四个字段在对照组构造**之前**就被填充
//! （`attribution.rs:384-387`），所以即使 verdict 为 `insufficient_control`，
//! 处理组口径的 Δ 仍然拿得到 → 随机化 ATE 不依赖「凑齐 Phase 94 式的替代指纹」。
//! 但 `pending` / 聚合口径 / kind 不支持这三条早退路径的 `treatment_*` 全为 0，
//! 必须靠判定与样本门槛过滤，否则会以 `0.0 − 0.0 = 0.0` **静默稀释**效应量。
//!
//! ## 统计单元 = 随机化单元（会话）
//!
//! 随机化发生在**会话**级，但一个会话可能开出多条处方，且处理本身会改变后续处方的
//! 产生数量。若按「处方条数」平均，同一会话的多条记录彼此相关，且两臂的记录数会系统性
//! 不同 → 聚类错配 + 选择偏倚。因此**主分析单元固定为会话**：先在会话内平均，再在臂间
//! 比较。臂间的**差分流失率**（可判定记录占比）单列披露，供判断可比性。
//!
//! ## 诚实性纪律（严守，否则就是在自欺）
//!
//! 1. **随机化只保证分组无偏**，不保证样本有代表性；结论只在被随机化的会话范围内成立。
//! 2. **延迟组不是「不给处方」，是「晚给」**：到期必投；投不出去记 `expired` 并披露。
//! 3. **延迟时长必须 > 结局窗**（程序强制下限），否则处理在窗口内提前落地、窗口被污染。
//! 4. **估计量是「窗口内有无处方」的效应**；跨会话效应不在估计量内——经验记忆沉淀两侧
//!    一致未延迟，延迟臂可能在**下一次会话**经开工简报间接获得指引，故结论只限同会话窗。
//! 5. **对照组就是安慰剂**：真实效应为 0，其上的观察性估计偏离即假阳性信号，必须单列。
//! 6. **观察性估计与随机化 ATE 两个都报**，并给出差值；不得只报对自己有利的那个数。
//! 7. **治疗落地在结局窗外的记录单列**，主估计不做选择性排除（避免按效果筛样本）。
//! 8. 样本不足、结局窗未走满、会话事件缺失的记录**一律不下结论**，只计数披露。
//! 9. 随机化只覆盖 **Eagle 会话级处方**；水位档位、ReadLedger 骨架、AOPCC 自愈不参与。
//! 10. 数字随新增数据滚动变化，**不是不可变审计结论**；实验**默认关闭**，开启即知情同意。
//!
//! 边界：只读聚合，不改配置、不阻断 Agent 动作；
//! 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具。

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::eagle::attribution;
use crate::audit::eagle::effect::{self, RemedyEffect};
use crate::audit::eagle::remedy;
use crate::storage::models::AuditEventRecord;
use crate::storage::Storage;

/// 最大回溯天数
pub const MAX_WINDOW_DAYS: u32 = 90;
/// 每臂可判定会话门槛（低于此不下结论）
pub const MIN_ARM_RECORDS: u64 = 5;
/// 判定阈值（10 个百分点，沿用 Phase 94）
pub const DELTA_THRESHOLD: f64 = 0.10;
/// 明细最大返回条数
pub const MAX_RECORDS: usize = 200;
/// 账本最大行数（超出后压缩，每个 exp_id 只留最新一条）
pub const LEDGER_MAX_LINES: usize = 5_000;

/// 立即臂（处方照常回灌）
pub const ARM_TREATMENT: &str = "treatment";
/// 延迟臂（处方延迟投递）
pub const ARM_CONTROL: &str = "control";

/// 状态：已延迟（等待到期投递）
pub const STATUS_DEFERRED: &str = "deferred";
/// 状态：已投递（进入 rx 信箱）
pub const STATUS_DELIVERED: &str = "delivered";
/// 状态：已过期（会话不再活跃，永不投递）
pub const STATUS_EXPIRED: &str = "expired";
/// 状态：投递被共享字节预算挤掉
pub const STATUS_BUDGET_REJECTED: &str = "budget_rejected";

/// 一条随机分配记录（AB 账本的一行）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AbAssignment {
    /// 实验记录 ID（同一处方在状态迁移时保持不变）
    pub exp_id: String,
    /// 会话 ID（随机化单元）
    pub conv_id: String,
    /// 归属 Agent
    pub agent_id: String,
    /// 随机臂：`treatment` / `control`
    pub arm: String,
    /// 浪费形态（repeat_call / retry_after_failure / zero_hit_recall）
    pub kind: String,
    /// 被处方的动作指纹（`category:action`）
    pub action_fingerprint: String,
    /// 浪费目标
    pub target_id: String,
    /// 分配时刻（Unix 秒）——与疗效账本的 `pushed_ts` 取同一时刻，也是结局窗锚点（ITT）
    pub assigned_ts: i64,
    /// 分配时刻（ISO 8601）
    pub assigned_at: String,
    /// 应投递时刻（延迟臂 = 分配时刻 + 延迟时长）
    pub deliver_at: i64,
    /// 实际投递时刻（0 = 未投递）
    pub delivered_ts: i64,
    /// 实际投递的字节数（0 = 未投递）
    pub delivered_bytes: u64,
    /// 状态：`deferred` / `delivered` / `expired` / `budget_rejected`
    pub status: String,
    /// 随机化盐（换盐即换一轮实验，不同盐不混池）
    pub salt: String,
    /// 分配时生效的对照比例（%）
    pub control_pct: u8,
}

/// 单条分配的观测结果
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AbRecord {
    /// 分配记录
    pub assignment: AbAssignment,
    /// 组内变化（after 命中率 − before 命中率，比例；None = 不可判定）
    pub delta: Option<f64>,
    /// 观察性 DiD 估计（同一记录集；None = 估计器未能给出结论）
    pub observational_did: Option<f64>,
    /// Phase 94 估计器的判定
    pub verdict: String,
    /// 是否进入主估计（可判定）
    pub decidable: bool,
    /// 治疗实际落地时刻（None = 未查到注入记录）
    pub onset_ts: Option<i64>,
    /// 治疗是否落在结局窗内
    pub onset_in_window: bool,
    /// 生效状态（延迟臂逾期未投 → 派生为 expired）
    pub effective_status: String,
    /// 说明
    pub note: String,
}

/// 单臂统计（会话级）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArmStats {
    /// 臂名
    pub arm: String,
    /// 会话数（随机化单元 = 统计单元）
    pub sessions: u64,
    /// 分配记录数
    pub records: u64,
    /// 可判定记录数
    pub decidable_records: u64,
    /// 同时可算出观察性 DiD 的记录数
    pub comparable_records: u64,
    /// 可判定记录占比（差分流失披露）
    pub decidable_rate: f64,
    /// 会话级组内 Δ 均值（比例）
    pub mean_delta: Option<f64>,
    /// 会话级观察性 DiD 均值（比例）
    pub mean_did: Option<f64>,
    /// 结局窗未走满
    pub pending: u64,
    /// 样本不足 / 口径不支持
    pub insufficient: u64,
    /// 治疗已落在结局窗内
    pub onset_verified: u64,
    /// 治疗落在结局窗外
    pub onset_outside_window: u64,
    /// 未查到注入记录（落地未知）
    pub onset_unknown: u64,
    /// 已投递
    pub delivered: u64,
    /// 仍在等待投递
    pub deferred: u64,
    /// 已过期（永不投递）
    pub expired: u64,
    /// 投递被字节预算挤掉
    pub budget_rejected: u64,
    /// 实际投递字节合计
    pub delivered_bytes: u64,
    /// 平均每条投递字节（两臂对照用）
    pub mean_delivered_bytes: Option<f64>,
}

/// 汇总结论
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExperimentSummary {
    /// 统计窗口天数
    pub window_days: u32,
    /// 生成时刻（ISO 8601）
    pub generated_at: String,
    /// 账本中是否存在任何分配记录（区分「实验未开」与「开了但没数据」）
    pub has_assignments: bool,
    /// 本轮随机化盐（不同盐不混池）
    pub salt: String,
    /// 因盐不同而被排除的记录数
    pub other_salt_records: u64,
    /// 窗口内分配总数
    pub total_assignments: u64,
    /// 立即臂统计
    pub treatment: ArmStats,
    /// 延迟臂统计
    pub control: ArmStats,
    /// ① 随机化因果效应（比例；None = 样本不足）
    pub ate: Option<f64>,
    /// ① 的同子集版本（仅用「观察性 DiD 也算得出」的会话，与 ②③ 同集可比）
    pub ate_common: Option<f64>,
    /// ② 观察性 DiD 估计（相关）
    pub observational_did: Option<f64>,
    /// ③ 安慰剂估计（对照臂，真实效应为 0）
    pub placebo_did: Option<f64>,
    /// 观察性估计的偏差（② − ①，同子集）
    pub bias: Option<f64>,
    /// 次要估计：仅用「治疗已落地在结局窗内」的记录
    pub ate_onset_verified: Option<f64>,
    /// 总判定
    pub verdict: String,
    /// 判定说明
    pub verdict_note: String,
}

/// 随机化对照组报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExperimentReport {
    /// 作用域（全局）
    pub scope: String,
    /// 汇总
    pub summary: ExperimentSummary,
    /// 诚实性纪律
    pub discipline: Vec<String>,
    /// 逐条明细（最多 `MAX_RECORDS` 条）
    pub records: Vec<AbRecord>,
    /// 明细是否被截断
    pub truncated: bool,
    /// 口径声明
    pub basis_note: String,
}

/// 会话内取哪些 Δ 参与聚合
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeltaMode {
    /// 全部可判定记录
    All,
    /// 仅「观察性 DiD 也算得出」的记录（与 ②③ 同集）
    Comparable,
    /// 仅「治疗已落地在结局窗内」的记录
    OnsetVerified,
}

/// 确定性随机分数（0~99）——只由 salt 与 conv_id 决定，与配置阈值无关
pub fn assignment_score(conv_id: &str, salt: &str) -> u8 {
    let digest = crate::benchmark::provenance::sha256_hex(&format!("{}|{}", salt, conv_id));
    let head = digest.get(..8).unwrap_or("0");
    (u64::from_str_radix(head, 16).unwrap_or(0) % 100) as u8
}

/// 随机分组：`score < control_pct` → 延迟臂，否则立即臂
pub fn assign_arm(conv_id: &str, salt: &str, control_pct: u8) -> &'static str {
    let pct = control_pct.min(100);
    if assignment_score(conv_id, salt) < pct {
        ARM_CONTROL
    } else {
        ARM_TREATMENT
    }
}

/// 命中率（hits / calls），分母为 0 时返回 None（**不拿 0 充数**）
fn rate(hits: u64, calls: u64) -> Option<f64> {
    if calls == 0 {
        None
    } else {
        Some(hits as f64 / calls as f64)
    }
}

/// 观测口径的可判定性（与 Phase 92/94 同门槛；早退路径的零值一律排除）
fn decidable_by(res: &attribution::AttributionResult) -> bool {
    if res.verdict == "pending" || res.verdict == "insufficient_data" {
        return false;
    }
    if res.treatment_before_calls < effect::MIN_BEFORE_SAMPLES
        || res.treatment_after_calls < effect::MIN_AFTER_SAMPLES
    {
        return false;
    }
    res.treatment_before_hits > 0
}

/// 由分配记录构造对应的疗效记录（与 Phase 92 同构，保证 effect_id 一致）
fn build_effect(events: &[AuditEventRecord], a: &AbAssignment) -> RemedyEffect {
    effect::build_pending_effect(
        events,
        &a.conv_id,
        &a.agent_id,
        &a.kind,
        &a.action_fingerprint,
        &a.target_id,
        a.assigned_ts,
    )
}

/// AB 账本路径：`~/.agent-body/eagle_ab.jsonl`
///
/// 可用 `AGENT_BODY_EAGLE_AB` 覆盖（测试与多实例隔离）。
pub fn ab_ledger_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_EAGLE_AB") {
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
        .join("eagle_ab.jsonl")
}

/// 读取 AB 账本（同一 exp_id 以最后一条为准）
pub fn load_assignments() -> Vec<AbAssignment> {
    load_assignments_at(&ab_ledger_path())
}

/// 读取指定路径的 AB 账本
pub fn load_assignments_at(path: &Path) -> Vec<AbAssignment> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut latest: BTreeMap<String, AbAssignment> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(a) = serde_json::from_str::<AbAssignment>(trimmed) {
            latest.insert(a.exp_id.clone(), a);
        }
    }
    latest.into_values().collect()
}

/// 追加一条分配记录（超出阈值时压缩账本）
pub fn append_assignment(a: &AbAssignment) -> bool {
    append_assignment_at(&ab_ledger_path(), a)
}

/// 追加一条分配记录到指定路径
pub fn append_assignment_at(path: &Path, a: &AbAssignment) -> bool {
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("[EagleAb][WARN] 创建 AB 账本目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let Ok(body) = serde_json::to_string(a) else {
        return false;
    };
    let appended = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(f, "{}", body)?;
        Ok(())
    })();
    if let Err(e) = appended {
        eprintln!("[EagleAb][WARN] 追加 AB 账本失败 ({:?}): {}", path, e);
        return false;
    }
    if count_lines(path) > LEDGER_MAX_LINES {
        compact(path);
    }
    true
}

fn count_lines(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|raw| raw.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

fn compact(path: &Path) {
    let assignments = load_assignments_at(path);
    let mut buf = String::new();
    for a in &assignments {
        if let Ok(line) = serde_json::to_string(a) {
            buf.push_str(&line);
            buf.push('\n');
        }
    }
    if let Err(e) = std::fs::write(path, buf) {
        eprintln!("[EagleAb][WARN] 压缩 AB 账本失败 ({:?}): {}", path, e);
    }
}

/// 取某条记录在指定模式下参与聚合的 Δ
fn select_delta(r: &AbRecord, mode: DeltaMode) -> Option<f64> {
    if !r.decidable {
        return None;
    }
    match mode {
        DeltaMode::All => r.delta,
        DeltaMode::Comparable => {
            if r.observational_did.is_some() {
                r.delta
            } else {
                None
            }
        }
        DeltaMode::OnsetVerified => {
            if r.onset_in_window {
                r.delta
            } else {
                None
            }
        }
    }
}

/// 会话级聚合：先在会话内平均，再在臂间比较
///
/// 随机化单元是会话，统计单元也必须是会话——否则同会话多条处方彼此相关，
/// 且处理会改变后续处方的产生数量 → 聚类错配 + 选择偏倚。
///
/// Phase 98 的机制级实验沿用同一套聚合口径（仅 Δ 的含义不同）。
pub fn session_level_means(records: &[AbRecord], arm: &str, mode: DeltaMode) -> Vec<f64> {
    let mut per_conv: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for r in records {
        if r.assignment.arm != arm {
            continue;
        }
        let Some(d) = select_delta(r, mode) else {
            continue;
        };
        per_conv
            .entry(r.assignment.conv_id.as_str())
            .or_default()
            .push(d);
    }
    per_conv
        .values()
        .map(|v| v.iter().sum::<f64>() / v.len() as f64)
        .collect()
}

/// 会话级观察性 DiD 均值（仅用可判定的可比记录）
fn session_level_did_means(records: &[AbRecord], arm: &str) -> Vec<f64> {
    let mut per_conv: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for r in records {
        if r.assignment.arm != arm || !r.decidable {
            continue;
        }
        let Some(d) = r.observational_did else {
            continue;
        };
        per_conv
            .entry(r.assignment.conv_id.as_str())
            .or_default()
            .push(d);
    }
    per_conv
        .values()
        .map(|v| v.iter().sum::<f64>() / v.len() as f64)
        .collect()
}

fn mean_of(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        None
    } else {
        Some(values.iter().sum::<f64>() / values.len() as f64)
    }
}

/// 汇总单臂统计
pub fn summarize_arm(arm: &str, records: &[AbRecord]) -> ArmStats {
    let mut st = ArmStats {
        arm: arm.to_string(),
        ..Default::default()
    };
    let mut sessions: BTreeMap<&str, ()> = BTreeMap::new();
    for r in records {
        if r.assignment.arm != arm {
            continue;
        }
        st.records += 1;
        sessions.insert(r.assignment.conv_id.as_str(), ());
        match r.effective_status.as_str() {
            STATUS_DELIVERED => st.delivered += 1,
            STATUS_DEFERRED => st.deferred += 1,
            STATUS_EXPIRED => st.expired += 1,
            STATUS_BUDGET_REJECTED => st.budget_rejected += 1,
            _ => {}
        }
        match r.verdict.as_str() {
            "pending" => st.pending += 1,
            "insufficient_data" | "insufficient_control" => st.insufficient += 1,
            _ => {}
        }
        if r.onset_in_window {
            st.onset_verified += 1;
        } else if r.onset_ts.is_some() {
            st.onset_outside_window += 1;
        } else {
            st.onset_unknown += 1;
        }
        if r.decidable {
            st.decidable_records += 1;
            if r.observational_did.is_some() {
                st.comparable_records += 1;
            }
        }
        st.delivered_bytes += r.assignment.delivered_bytes;
    }
    st.sessions = sessions.len() as u64;
    if st.records > 0 {
        st.decidable_rate = st.decidable_records as f64 / st.records as f64;
    }
    st.mean_delta = mean_of(&session_level_means(records, arm, DeltaMode::All));
    st.mean_did = mean_of(&session_level_did_means(records, arm));
    if st.delivered > 0 {
        st.mean_delivered_bytes = Some(st.delivered_bytes as f64 / st.delivered as f64);
    }
    st
}

/// 随机化效应：处理臂会话均值 − 延迟臂会话均值（None = 任一臂不可判定）
pub fn ate_estimate(treatment: &ArmStats, control: &ArmStats) -> Option<f64> {
    let t = treatment.mean_delta?;
    let c = control.mean_delta?;
    Some(t - c)
}

/// 观察性估计的偏差：② − ①（同一子集口径）
pub fn bias_estimate(observational: Option<f64>, randomized: Option<f64>) -> Option<f64> {
    Some(observational? - randomized?)
}

/// 诚实性纪律（三端同源复用）
pub fn discipline_notes() -> Vec<String> {
    vec![
        "随机化只保证分组无偏，不保证样本有代表性；结论只在被随机化的会话范围内成立，不外推到未参与实验的会话。".to_string(),
        "延迟组不是「不给处方」，是「晚给」：到期必投；投不出去记 expired 并披露，绝不静默丢弃，也不补投到别的会话。注意：会话通常在延迟时长内结束，故延迟在实践中常表现为「这一轮不给指引」——这是实验开启的真实代价，由 control_pct 调节。".to_string(),
        "延迟时长必须大于结局窗（程序强制下限），否则处理在窗口内提前落地、窗口被污染；报告披露实际时长。".to_string(),
        "估计量是「窗口内有无处方」的效应；经验记忆沉淀两侧一致未延迟，延迟臂可能在下一会话经开工简报间接获得指引，故结论只限同会话结局窗。".to_string(),
        "对照组就是安慰剂：真实效应为 0，观察性估计在其上的偏离即假阳性信号，必须单列披露，不得当噪声丢弃。".to_string(),
        "观察性估计与随机化 ATE 两个都报，并给出差值（偏差）；不得只报对自己有利的那个数。".to_string(),
        "治疗落地在结局窗外的记录单列，主估计不做选择性排除（避免按治疗是否生效来筛样本）；次要估计给出「落地已核实」子集。".to_string(),
        "组内样本不足、结局窗未走满、会话事件缺失的记录一律不下结论，只计数披露；两臂的可判定占比（差分流失）必须对照看。".to_string(),
        "本视图只覆盖 Eagle 会话级处方这一条通道（机制级随机实验见 Phase 98 的独立视图 view=mechanism）；水位档位、AOPCC 自愈不参与随机化，其效果不在本估计量内。".to_string(),
        "本 Phase 数字随新增数据滚动变化，不是不可变审计结论；实验默认关闭，开启即代表知情同意（延迟组短期内拿不到指引）。".to_string(),
    ]
}

/// 生成一份实验报告
pub fn build_experiment_from_storage(storage: &Storage, days: u32, now_ts: i64) -> ExperimentReport {
    let window_days = days.clamp(1, MAX_WINDOW_DAYS);
    let from_ts = now_ts - (window_days as i64) * 86_400;
    let all = load_assignments();
    let has_assignments = !all.is_empty();
    let in_window: Vec<AbAssignment> = all
        .into_iter()
        .filter(|a| a.assigned_ts >= from_ts && a.assigned_ts <= now_ts)
        .collect();

    // 换盐即换一轮实验——不同盐不混池
    let salt = in_window
        .iter()
        .max_by_key(|a| a.assigned_ts)
        .map(|a| a.salt.clone())
        .unwrap_or_default();
    let other_salt_records = in_window.iter().filter(|a| a.salt != salt).count() as u64;
    let scoped: Vec<AbAssignment> = in_window
        .into_iter()
        .filter(|a| a.salt == salt)
        .collect();

    // 同会话分组：两臂共用同一份兄弟处方集合，保证污染排除集合对称
    let mut by_conv: BTreeMap<String, Vec<AbAssignment>> = BTreeMap::new();
    for a in &scoped {
        by_conv.entry(a.conv_id.clone()).or_default().push(a.clone());
    }

    let injections = crate::hooks::prescription::load_injections();
    let mut records: Vec<AbRecord> = Vec::new();

    for (conv_id, group) in &by_conv {
        let events = remedy::load_session_events(storage, conv_id);
        let effects: Vec<RemedyEffect> = group.iter().map(|a| build_effect(&events, a)).collect();
        let effect_refs: Vec<&RemedyEffect> = effects.iter().collect();
        let event_refs: Vec<&AuditEventRecord> = events.iter().collect();

        for (i, a) in group.iter().enumerate() {
            let res = attribution::attribute_effect_refs(&event_refs, &effects[i], &effect_refs, now_ts);
            let decidable = decidable_by(&res);
            let delta = if decidable {
                match (
                    rate(res.treatment_after_hits, res.treatment_after_calls),
                    rate(res.treatment_before_hits, res.treatment_before_calls),
                ) {
                    (Some(a_rate), Some(b_rate)) => Some(a_rate - b_rate),
                    _ => None,
                }
            } else {
                None
            };
            let observational = match res.verdict.as_str() {
                "attributed" | "not_attributed" | "contradicted" => Some(res.did_estimate),
                _ => None,
            };

            // 治疗落地核实：以「实际投递时刻」为基准（投递早于注入），取同会话之后的首条注入
            let onset_ref = if a.delivered_ts > 0 {
                a.delivered_ts
            } else {
                a.assigned_ts
            };
            let onset_ts = injections
                .iter()
                .filter(|inj| inj.conv_id == *conv_id && inj.injected_ts >= onset_ref)
                .map(|inj| inj.injected_ts)
                .min();
            let onset_in_window = match onset_ts {
                Some(ts) => ts <= a.assigned_ts + effect::EFFECT_WINDOW_SECS,
                None => false,
            };

            // 生效状态：延迟臂逾期仍未投递 → 派生为 expired（如实披露，不假装已投）
            let effective_status = if a.status == STATUS_DEFERRED && now_ts > a.deliver_at {
                STATUS_EXPIRED.to_string()
            } else {
                a.status.clone()
            };

            records.push(AbRecord {
                assignment: a.clone(),
                delta,
                observational_did: observational,
                verdict: res.verdict.clone(),
                decidable,
                onset_ts,
                onset_in_window,
                effective_status,
                note: res.note.clone(),
            });
        }
    }

    records.sort_by(|x, y| {
        y.assignment
            .assigned_ts
            .cmp(&x.assignment.assigned_ts)
            .then_with(|| x.assignment.exp_id.cmp(&y.assignment.exp_id))
    });

    let treatment = summarize_arm(ARM_TREATMENT, &records);
    let control = summarize_arm(ARM_CONTROL, &records);
    let ate = ate_estimate(&treatment, &control);

    // 同子集口径：仅用「观察性 DiD 也算得出」的会话做偏差校准
    let ate_common = match (
        mean_of(&session_level_means(&records, ARM_TREATMENT, DeltaMode::Comparable)),
        mean_of(&session_level_means(&records, ARM_CONTROL, DeltaMode::Comparable)),
    ) {
        (Some(t), Some(c)) => Some(t - c),
        _ => None,
    };
    let observational_did = mean_of(&session_level_did_means(&records, ARM_TREATMENT));
    let placebo_did = mean_of(&session_level_did_means(&records, ARM_CONTROL));
    let bias = bias_estimate(observational_did, ate_common);

    // 次要估计：仅用「治疗已落地在结局窗内」的记录 + 全部可判定的延迟臂记录
    let ate_onset_verified = match (
        mean_of(&session_level_means(
            &records,
            ARM_TREATMENT,
            DeltaMode::OnsetVerified,
        )),
        mean_of(&session_level_means(&records, ARM_CONTROL, DeltaMode::All)),
    ) {
        (Some(t), Some(c)) => Some(t - c),
        _ => None,
    };

    let (verdict, verdict_note) = decide_verdict(&treatment, &control, ate);
    let summary = ExperimentSummary {
        window_days,
        generated_at: chrono::Utc::now().to_rfc3339(),
        has_assignments,
        salt,
        other_salt_records,
        total_assignments: scoped.len() as u64,
        treatment,
        control,
        ate,
        ate_common,
        observational_did,
        placebo_did,
        bias,
        ate_onset_verified,
        verdict,
        verdict_note,
    };

    let basis_note = build_basis_note(&summary);
    let truncated = records.len() > MAX_RECORDS;
    let kept: Vec<AbRecord> = records.into_iter().take(MAX_RECORDS).collect();

    ExperimentReport {
        scope: "global".to_string(),
        summary,
        discipline: discipline_notes(),
        records: kept,
        truncated,
        basis_note,
    }
}

fn decide_verdict(treatment: &ArmStats, control: &ArmStats, ate: Option<f64>) -> (String, String) {
    if treatment.records == 0 && control.records == 0 {
        return (
            "insufficient_data".to_string(),
            "窗口内尚无实验分配记录：随机化对照组默认关闭，需在配置中开启 token_guard_eagle_ab_enabled 后自然积累（账本已有历史记录则说明该窗口内无样本）".to_string(),
        );
    }
    if treatment.sessions < MIN_ARM_RECORDS || control.sessions < MIN_ARM_RECORDS {
        return (
            "insufficient_data".to_string(),
            format!(
                "样本不足：可判定会话 处理臂 {} / 延迟臂 {}，门槛各 {} 个",
                treatment.sessions, control.sessions, MIN_ARM_RECORDS
            ),
        );
    }
    let Some(ate) = ate else {
        return (
            "insufficient_data".to_string(),
            "无法计算随机化效应（处理臂或延迟臂缺少可判定的组内变化）".to_string(),
        );
    };
    let treatment_down = treatment.mean_delta.map(|d| d < 0.0).unwrap_or(false);
    if ate <= -DELTA_THRESHOLD && treatment_down {
        (
            "causal_confirmed".to_string(),
            format!(
                "随机化因果效应 {:+.1}pp：处理臂会话级组内变化为负，效应量超过 10pp 阈值",
                ate * 100.0
            ),
        )
    } else if ate >= DELTA_THRESHOLD {
        (
            "contradicted".to_string(),
            format!(
                "随机化因果效应 {:+.1}pp：延迟臂降幅更大，处方未带来净改善",
                ate * 100.0
            ),
        )
    } else {
        (
            "not_attributed".to_string(),
            format!(
                "随机化因果效应 {:+.1}pp：未达 10pp 阈值，观察到的变化与噪声无法区分",
                ate * 100.0
            ),
        )
    }
}

fn build_basis_note(s: &ExperimentSummary) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "口径：处理臂/延迟臂的组内变化与观察性 DiD 均由 attribution::attribute_effect_refs 同一函数重算（窗口等长 {}s，锚点=分配时刻 ITT）；随机分组单元=会话（sha256(salt|conv_id) 分数 < 对照比例 → 延迟臂）",
        effect::EFFECT_WINDOW_SECS
    ));
    parts.push(
        "① 随机化 ATE = 处理臂会话级组内变化均值 − 延迟臂会话级组内变化均值（因果，无选择偏差）；② 观察性 DiD 估计 = 同一估计器在处理臂的均值（相关）；③ 安慰剂估计 = 同一估计器在延迟臂的均值（真实效应为 0，应为 0）".to_string(),
    );
    parts.push(format!(
        "统计单元=会话（先会话内平均再跨会话比较，避免同会话多条处方相关与两臂记录数错配）；偏差 = ② − ①（同子集：仅用「观察性 DiD 也算得出」的会话）",
    ));
    parts.push(format!(
        "差分流失披露：可判定记录占比 处理臂 {:.1}%（{}/{}）/ 延迟臂 {:.1}%（{}/{}）；两臂占比差异过大时不可直接比较",
        s.treatment.decidable_rate * 100.0,
        s.treatment.decidable_records,
        s.treatment.records,
        s.control.decidable_rate * 100.0,
        s.control.decidable_records,
        s.control.records
    ));
    parts.push(format!(
        "治疗落地核实：以实际投递时刻为基准，取同会话之后的首条注入记录（eagle_injections.jsonl）；落在结局窗内的处理臂记录 {} 条 / 窗外 {} 条 / 未知 {} 条",
        s.treatment.onset_verified, s.treatment.onset_outside_window, s.treatment.onset_unknown
    ));
    parts.push(format!(
        "两臂投递体积对照：立即臂平均每条 {} 字节 / 延迟臂平均每条 {} 字节（两臂文本逐字节相同，体积差异只可能来自共享 2600B 预算的挤占，由 budget_rejected 计数披露）",
        s.treatment.mean_delivered_bytes.unwrap_or(0.0),
        s.control.mean_delivered_bytes.unwrap_or(0.0)
    ));
    parts.push(format!(
        "延迟臂投递状态：已投递 {} / 待投递 {} / 已过期 {} / 预算挤掉 {}（到期必投；投不出去记 expired，不补投到别的会话）",
        s.control.delivered, s.control.deferred, s.control.expired, s.control.budget_rejected
    ));
    if !s.salt.is_empty() {
        parts.push(format!(
            "本轮随机化盐={}；不同盐不混池，被排除的其他盐记录 {} 条",
            s.salt, s.other_salt_records
        ));
    }
    if !s.has_assignments {
        parts.push("实验默认关闭：账本中没有任何分配记录".to_string());
    }
    parts.push(
        "实验开启期间，Phase 94/95/96 的处方样本只含处理臂，跨期数字不可直接比较；随机化只覆盖 Eagle 会话级处方通道".to_string(),
    );
    parts.join("；")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(conv: &str, arm: &str, ts: i64) -> AbAssignment {
        AbAssignment {
            exp_id: format!("exp-{}-{}", conv, ts),
            conv_id: conv.to_string(),
            agent_id: "agt-test".to_string(),
            arm: arm.to_string(),
            kind: "repeat_call".to_string(),
            action_fingerprint: "hook_pre_guard:edit_file".to_string(),
            target_id: "/tmp/x".to_string(),
            assigned_ts: ts,
            assigned_at: "2026-01-01T00:00:00+00:00".to_string(),
            deliver_at: ts,
            delivered_ts: 0,
            delivered_bytes: 0,
            status: STATUS_DEFERRED.to_string(),
            salt: "v1".to_string(),
            control_pct: 50,
        }
    }

    fn rec(conv: &str, arm: &str, ts: i64, delta: f64, did: f64) -> AbRecord {
        AbRecord {
            assignment: mk(conv, arm, ts),
            delta: Some(delta),
            observational_did: Some(did),
            verdict: "attributed".to_string(),
            decidable: true,
            onset_ts: Some(ts + 1),
            onset_in_window: true,
            effective_status: STATUS_DELIVERED.to_string(),
            note: String::new(),
        }
    }

    #[test]
    fn assignment_is_deterministic_and_stable() {
        let a = assignment_score("conv-1", "v1");
        let b = assignment_score("conv-1", "v1");
        assert_eq!(a, b);
        for pct in [0u8, 25, 50, 75, 100] {
            let arm = assign_arm("conv-1", "v1", pct);
            assert_eq!(arm == ARM_CONTROL, a < pct);
        }
    }

    #[test]
    fn different_salt_changes_assignment() {
        let mut differs = false;
        for i in 0..50 {
            let c = format!("conv-{}", i);
            if assignment_score(&c, "v1") != assignment_score(&c, "v2") {
                differs = true;
                break;
            }
        }
        assert!(differs, "换盐必须改变分组，否则无法开新一轮实验");
    }

    #[test]
    fn control_pct_zero_means_no_control() {
        for i in 0..20 {
            let c = format!("conv-{}", i);
            assert_eq!(assign_arm(&c, "v1", 0), ARM_TREATMENT);
        }
    }

    #[test]
    fn control_pct_hundred_means_all_control() {
        for i in 0..20 {
            let c = format!("conv-{}", i);
            assert_eq!(assign_arm(&c, "v1", 100), ARM_CONTROL);
        }
    }

    #[test]
    fn session_level_aggregation_averages_within_session_first() {
        // 同一会话两条记录：一个会话不能被当成两个独立样本
        let mut recs = Vec::new();
        recs.push(rec("c1", ARM_TREATMENT, 1000, -0.4, -0.4));
        recs.push(rec("c1", ARM_TREATMENT, 1001, 0.0, 0.0));
        recs.push(rec("c2", ARM_CONTROL, 2000, 0.0, 0.0));
        let means = session_level_means(&recs, ARM_TREATMENT, DeltaMode::All);
        assert_eq!(means.len(), 1, "同会话必须聚成一个统计单元");
        assert!((means[0] - (-0.2)).abs() < 1e-9);
    }

    #[test]
    fn arm_stats_separates_arms_and_computes_means() {
        let mut recs = Vec::new();
        for i in 0..3 {
            recs.push(rec(&format!("c1-{}", i), ARM_TREATMENT, 1000 + i, -0.2, -0.15));
            recs.push(rec(&format!("c2-{}", i), ARM_CONTROL, 2000 + i, 0.0, 0.01));
        }
        let t = summarize_arm(ARM_TREATMENT, &recs);
        let c = summarize_arm(ARM_CONTROL, &recs);
        assert_eq!(t.sessions, 3);
        assert_eq!(c.sessions, 3);
        assert_eq!(t.decidable_records, 3);
        assert_eq!(t.comparable_records, 3);
        assert!((t.mean_delta.unwrap() - (-0.2)).abs() < 1e-9);
        assert!((c.mean_delta.unwrap() - 0.0).abs() < 1e-9);
        let ate = ate_estimate(&t, &c).unwrap();
        assert!((ate - (-0.2)).abs() < 1e-9);
    }

    #[test]
    fn attrition_rate_is_disclosed_per_arm() {
        let mut recs = Vec::new();
        recs.push(rec("c1", ARM_TREATMENT, 1000, -0.2, -0.2));
        let mut bad = rec("c2", ARM_CONTROL, 2000, 0.0, 0.0);
        bad.decidable = false;
        bad.delta = None;
        bad.observational_did = None;
        recs.push(bad);
        let t = summarize_arm(ARM_TREATMENT, &recs);
        let c = summarize_arm(ARM_CONTROL, &recs);
        assert!((t.decidable_rate - 1.0).abs() < 1e-9);
        assert!((c.decidable_rate - 0.0).abs() < 1e-9);
    }

    #[test]
    fn bias_is_observational_minus_randomized() {
        assert_eq!(bias_estimate(Some(-0.1), Some(-0.2)), Some(0.1));
        assert_eq!(bias_estimate(None, Some(-0.2)), None);
        assert_eq!(bias_estimate(Some(-0.1), None), None);
    }

    #[test]
    fn insufficient_arm_yields_no_conclusion() {
        let t = ArmStats {
            arm: ARM_TREATMENT.to_string(),
            records: 2,
            sessions: 2,
            ..Default::default()
        };
        let c = ArmStats {
            arm: ARM_CONTROL.to_string(),
            records: 2,
            sessions: 2,
            ..Default::default()
        };
        let (v, note) = decide_verdict(&t, &c, Some(-0.3));
        assert_eq!(v, "insufficient_data");
        assert!(note.contains("样本不足"));
    }

    #[test]
    fn negative_ate_with_treatment_drop_is_causal_confirmed() {
        let t = ArmStats {
            arm: ARM_TREATMENT.to_string(),
            records: 10,
            sessions: 10,
            decidable_records: 10,
            mean_delta: Some(-0.25),
            ..Default::default()
        };
        let c = ArmStats {
            arm: ARM_CONTROL.to_string(),
            records: 10,
            sessions: 10,
            decidable_records: 10,
            mean_delta: Some(0.0),
            ..Default::default()
        };
        let (v, _) = decide_verdict(&t, &c, Some(-0.25));
        assert_eq!(v, "causal_confirmed");
    }

    #[test]
    fn positive_ate_is_contradicted() {
        let t = ArmStats {
            arm: ARM_TREATMENT.to_string(),
            records: 10,
            sessions: 10,
            decidable_records: 10,
            mean_delta: Some(0.05),
            ..Default::default()
        };
        let c = ArmStats {
            arm: ARM_CONTROL.to_string(),
            records: 10,
            sessions: 10,
            decidable_records: 10,
            mean_delta: Some(0.0),
            ..Default::default()
        };
        let (v, _) = decide_verdict(&t, &c, Some(0.2));
        assert_eq!(v, "contradicted");
    }

    #[test]
    fn no_assignments_yields_insufficient_data() {
        let t = ArmStats::default();
        let c = ArmStats::default();
        let (v, note) = decide_verdict(&t, &c, None);
        assert_eq!(v, "insufficient_data");
        assert!(note.contains("默认关闭"));
    }

    #[test]
    fn ledger_roundtrip_keeps_latest_per_exp() {
        let dir = std::env::temp_dir().join(format!("eagle-ab-{}", std::process::id()));
        let path = dir.join("ab.jsonl");
        let mut a = mk("c1", ARM_CONTROL, 1000);
        a.exp_id = "exp-x".to_string();
        assert!(append_assignment_at(&path, &a));
        a.status = STATUS_DELIVERED.to_string();
        a.delivered_ts = 1600;
        assert!(append_assignment_at(&path, &a));
        let loaded = load_assignments_at(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].status, STATUS_DELIVERED);
        assert_eq!(loaded[0].delivered_ts, 1600);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn discipline_has_ten_items() {
        assert_eq!(discipline_notes().len(), 10);
    }

    #[test]
    fn report_json_has_stable_keys() {
        let report = ExperimentReport {
            scope: "global".to_string(),
            summary: ExperimentSummary::default(),
            discipline: discipline_notes(),
            records: Vec::new(),
            truncated: false,
            basis_note: "x".to_string(),
        };
        let v = serde_json::to_value(&report).expect("serialize");
        assert!(v.get("scope").is_some());
        assert!(v.get("summary").is_some());
        assert!(v.get("discipline").is_some());
        assert!(v.get("records").is_some());
        assert!(v.get("basis_note").is_some());
        let s = v.get("summary").unwrap();
        for key in [
            "ate",
            "ate_common",
            "observational_did",
            "placebo_did",
            "bias",
            "ate_onset_verified",
            "verdict",
            "treatment",
            "control",
            "salt",
        ] {
            assert!(s.get(key).is_some(), "summary 缺键 {}", key);
        }
    }
}
