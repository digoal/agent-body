//! Phase 98: 机制级随机化实验（运行时侧 · 会话级机制闸门）
//!
//! Phase 97 的随机化只覆盖「Eagle 会话级处方」一条通道，且其延迟语义是
//! **文本晚到**（冻结注入文本 → 到期投递）。本体的节流机制
//! （Token 守卫 / 输出蒸馏 / 重复读拦截）产出的是**同步改写或阻断**，
//! 没有「晚到」语义——对照臂只能是「本会话该机制不生效」。
//!
//! ```text
//! 分组：score = sha256(salt | mechanism | conv_id) → [0,100)
//!       score < control_pct → 延迟臂（机制在 deliver_at 前不生效）
//!                          → 立即臂（与未开实验时行为完全一致）
//! ```
//!
//! **延迟而非剥夺**：延迟臂的机制在 `assigned_ts + defer_seconds` 后自动恢复生效；
//! 会话先结束则记 `expired` 并如实披露，不补投到别的会话。
//!
//! 边界：只影响「机制是否生效」这一个维度，不改变机制内容、不阻断 Agent 动作、
//! 不新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具。实验默认关闭——关闭时本模块
//! 的所有入口都不产生任何副作用。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::eagle::effect::EFFECT_WINDOW_SECS;
use crate::audit::eagle::experiment::ARM_CONTROL;
use crate::config::Config;

/// Token 守卫机制（含 outline 连带：outline 寄生于切片产物，必须同臂）
pub const MECH_GUARD: &str = "guard";
/// 命令输出蒸馏机制
pub const MECH_DISTILL: &str = "distill";
/// 会话级重复读拦截机制
pub const MECH_READ_LEDGER: &str = "read_ledger";

/// 延迟下限：必须大于结局窗，否则机制会在结局窗内提前生效、窗口被污染
pub const MIN_DEFER_SECONDS: i64 = EFFECT_WINDOW_SECS + 60;

/// 延迟队列条目最长保留时间（秒）——分析侧据此派生「会话先结束 → expired」
pub const DEFER_ENTRY_TTL_SECONDS: i64 = 7 * 86_400;

/// 干预账本最大行数（超出后压缩，只保留最近 N 行）
pub const INTERVENTION_LEDGER_MAX_LINES: usize = 50_000;

/// 参与随机化的机制
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    /// Token 守卫（噪音目录阻断 / 大文件切片 / 搜索限流）+ outline 连带
    Guard,
    /// 命令输出蒸馏
    Distill,
    /// 会话级重复读与重叠盲翻页拦截
    ReadLedger,
}

impl Mechanism {
    /// 机制标识
    pub fn as_str(self) -> &'static str {
        match self {
            Mechanism::Guard => MECH_GUARD,
            Mechanism::Distill => MECH_DISTILL,
            Mechanism::ReadLedger => MECH_READ_LEDGER,
        }
    }

    /// 按标识解析
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            MECH_GUARD => Some(Mechanism::Guard),
            MECH_DISTILL => Some(Mechanism::Distill),
            MECH_READ_LEDGER => Some(Mechanism::ReadLedger),
            _ => None,
        }
    }

    /// 全部可选机制
    pub fn all() -> [Mechanism; 3] {
        [Mechanism::Guard, Mechanism::Distill, Mechanism::ReadLedger]
    }

    /// 该机制所辖的动作类型——结局窗内这些动作的**实际输出 token** 即 outcome
    pub fn governed_tools(self) -> &'static [&'static str] {
        match self {
            Mechanism::Guard => &[
                "read_file", "view_file", "read", "grep_search", "find_by_name", "grep", "glob",
            ],
            Mechanism::Distill => &["run_command", "bash", "exec"],
            Mechanism::ReadLedger => &["read_file", "view_file", "read"],
        }
    }
}

/// 一次会话在某个机制上的随机分配
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechAssignment {
    /// 实验记录 ID（同一会话同一机制唯一）
    pub exp_id: String,
    /// 机制标识
    pub mechanism: String,
    /// 会话 ID（随机化单元 = 统计单元）
    pub conv_id: String,
    /// 归属 Agent
    pub agent_id: String,
    /// 随机臂：`treatment` / `control`
    pub arm: String,
    /// 随机化盐
    pub salt: String,
    /// 分配时生效的对照比例（%）
    pub control_pct: u8,
    /// 分配时刻（Unix 秒）——结局窗锚点
    pub assigned_ts: i64,
    /// 分配时刻（ISO 8601）
    pub assigned_at: String,
    /// 应生效时刻（立即臂 = 分配时刻；延迟臂 = 分配时刻 + 延迟时长）
    pub deliver_at: i64,
    /// 状态：`deferred` / `delivered` / `expired`
    pub status: String,
    /// 延迟时长（秒）
    pub defer_seconds: i64,
}

/// 机制闸门裁决
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// 机制未参与实验（实验未开 / 未入选清单）——照常生效
    NotInExperiment,
    /// 立即臂，或延迟臂已到期——机制照常生效
    Active,
    /// 延迟臂且未到期——机制本次**不生效**（但仍记录潜在节省，用于反事实估算）
    Deferred { deliver_at: i64 },
}

/// 一次机制干预记录（应用或被搁置）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechIntervention {
    /// 机制标识
    pub mechanism: String,
    /// 会话 ID
    pub conv_id: String,
    /// 归属 Agent
    pub agent_id: String,
    /// 随机臂
    pub arm: String,
    /// 发生时刻（Unix 秒）
    pub ts: i64,
    /// 决策类型：`deny` / `overwrite` / `trim`
    pub decision: String,
    /// 本次干预本可节省的字节（反事实估算；对照臂为「被搁置的节省」）
    pub estimated_saved_bytes: u64,
    /// 是否真的生效（延迟臂被搁置时为 false）
    pub applied: bool,
    /// 目标（文件路径 / 命令摘要）
    pub target: String,
}

/// 实验是否开启（默认关闭）
pub fn experiment_enabled(cfg: &Config) -> bool {
    cfg.runtime.token_guard_mech_ab_enabled
}

/// 配置中入选随机化的机制清单
pub fn selected_mechanisms(cfg: &Config) -> Vec<Mechanism> {
    cfg.runtime
        .token_guard_mech_ab_mechanisms
        .split(',')
        .filter_map(Mechanism::parse)
        .collect()
}

/// 某机制是否参与本次实验
pub fn mechanism_selected(mech: Mechanism, cfg: &Config) -> bool {
    selected_mechanisms(cfg).contains(&mech)
}

/// 延迟时长（秒）——程序强制下限，防止机制在结局窗内提前生效
pub fn defer_seconds(cfg: &Config) -> i64 {
    (cfg.runtime.token_guard_mech_ab_defer_seconds as i64).max(MIN_DEFER_SECONDS)
}

/// 某机制使用的随机化盐（与其它机制、以及与 Eagle 处方盐相互独立）
pub fn mechanism_salt(mech: Mechanism, cfg: &Config) -> String {
    format!("{}|{}", cfg.runtime.token_guard_mech_ab_salt, mech.as_str())
}

/// 会话在某机制上的随机臂（确定性；只由盐、机制、会话决定）
pub fn mechanism_arm(conv_id: &str, mech: Mechanism, cfg: &Config) -> &'static str {
    crate::audit::eagle::experiment::assign_arm(
        conv_id,
        &mechanism_salt(mech, cfg),
        cfg.runtime.token_guard_mech_ab_control_pct,
    )
}

/// 分配状态目录：`$AGENT_BODY_MECH_DIR` 或 `~/.agent-body/tmp/mech`
fn state_dir() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_MECH_DIR") {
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
        .join("tmp")
        .join("mech")
}

/// 会话 ID 安全化（与 rx 信箱同规则）
fn safe_id(raw: &str) -> String {
    let safe: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if safe.is_empty() {
        "default".to_string()
    } else {
        safe
    }
}

/// 分配状态文件路径（每个会话每个机制一个文件——热路径 O(1)，不做全账本扫描）
pub fn assignment_path(conv_id: &str, mech: Mechanism) -> PathBuf {
    state_dir().join(format!("{}__{}.json", safe_id(conv_id), mech.as_str()))
}

/// 读取分配状态
pub fn load_assignment(conv_id: &str, mech: Mechanism) -> Option<MechAssignment> {
    let raw = fs::read_to_string(assignment_path(conv_id, mech)).ok()?;
    serde_json::from_str(raw.trim()).ok()
}

/// 写入分配状态（latest-wins：同一 exp_id 覆盖）
pub fn save_assignment(conv_id: &str, mech: Mechanism, a: &MechAssignment) -> bool {
    let path = assignment_path(conv_id, mech);
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("[MechAb][WARN] 创建机制实验状态目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let Ok(body) = serde_json::to_string(a) else {
        return false;
    };
    if let Err(e) = fs::write(&path, body) {
        eprintln!("[MechAb][WARN] 写机制实验状态失败 ({:?}): {}", path, e);
        return false;
    }
    true
}

/// 扫描全部分配状态（分析侧用）
pub fn load_assignments() -> Vec<MechAssignment> {
    load_assignments_at(&state_dir())
}

/// 扫描指定目录下的全部分配状态
pub fn load_assignments_at(dir: &Path) -> Vec<MechAssignment> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<MechAssignment> = Vec::new();
    for item in rd.flatten() {
        let path = item.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(a) = serde_json::from_str::<MechAssignment>(raw.trim()) {
                out.push(a);
            }
        }
    }
    out
}

/// Unix 秒 → RFC 3339
fn to_rfc3339(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

/// 构造分配记录
fn build_assignment(
    conv_id: &str,
    agent_id: &str,
    mech: Mechanism,
    arm: &str,
    assigned_ts: i64,
    cfg: &Config,
) -> MechAssignment {
    let defer = defer_seconds(cfg);
    let delivered = arm != ARM_CONTROL;
    MechAssignment {
        exp_id: crate::benchmark::provenance::sha256_hex(&format!(
            "{}|{}|{}",
            mechanism_salt(mech, cfg),
            mech.as_str(),
            conv_id
        )),
        mechanism: mech.as_str().to_string(),
        conv_id: conv_id.to_string(),
        agent_id: agent_id.to_string(),
        arm: arm.to_string(),
        salt: mechanism_salt(mech, cfg),
        control_pct: cfg.runtime.token_guard_mech_ab_control_pct,
        assigned_ts,
        assigned_at: to_rfc3339(assigned_ts),
        deliver_at: if delivered { assigned_ts } else { assigned_ts + defer },
        status: if delivered { "delivered" } else { "deferred" }.to_string(),
        defer_seconds: defer,
    }
}

/// 机制闸门：本次调用该机制是否应当生效
///
/// - 实验未开 / 机制未入选 → `NotInExperiment`（照常生效，且不产生任何副作用）
/// - 立即臂 → `Active`
/// - 延迟臂且未到期 → `Deferred`（机制不生效）
/// - 延迟臂已到期 → `Active`（到期必生效；会话早已结束的记 `expired`）
pub fn gate(
    conv_id: &str,
    agent_id: &str,
    mech: Mechanism,
    cfg: &Config,
    now_ts: i64,
) -> Gate {
    if !experiment_enabled(cfg) || !mechanism_selected(mech, cfg) {
        return Gate::NotInExperiment;
    }
    let conv = conv_id.trim();
    if conv.is_empty() {
        return Gate::NotInExperiment;
    }
    let arm = mechanism_arm(conv, mech, cfg);
    match load_assignment(conv, mech) {
        Some(mut existing) => {
            if existing.arm == ARM_CONTROL && existing.status == "deferred" {
                if now_ts < existing.deliver_at {
                    return Gate::Deferred {
                        deliver_at: existing.deliver_at,
                    };
                }
                // 到期必生效（延迟而非剥夺）
                existing.status = "delivered".to_string();
                if !save_assignment(conv, mech, &existing) {
                    eprintln!("[MechAb][WARN] 写机制实验状态失败（到期生效标记未落盘）");
                }
                return Gate::Active;
            }
            Gate::Active
        }
        None => {
            let assignment = build_assignment(conv, agent_id, mech, arm, now_ts, cfg);
            if !save_assignment(conv, mech, &assignment) {
                eprintln!("[MechAb][WARN] 写机制实验分配状态失败");
            }
            if arm == ARM_CONTROL {
                Gate::Deferred {
                    deliver_at: assignment.deliver_at,
                }
            } else {
                Gate::Active
            }
        }
    }
}

/// 干预账本路径：`~/.agent-body/mech_interventions.jsonl`
///
/// 可用 `AGENT_BODY_MECH_INTERVENTIONS` 覆盖（测试与多实例隔离）。
pub fn interventions_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_MECH_INTERVENTIONS") {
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
        .join("mech_interventions.jsonl")
}

/// 追加一条干预记录（失败只告警，绝不阻断主链路）
pub fn append_intervention_at(path: &Path, i: &MechIntervention) -> bool {
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("[MechAb][WARN] 创建干预账本目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let Ok(body) = serde_json::to_string(i) else {
        return false;
    };
    let appended = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(f, "{}", body)?;
        Ok(())
    })();
    if let Err(e) = appended {
        eprintln!("[MechAb][WARN] 追加干预账本失败 ({:?}): {}", path, e);
        return false;
    }
    if count_lines(path) > INTERVENTION_LEDGER_MAX_LINES {
        compact_interventions(path);
    }
    true
}

/// 账本行数
fn count_lines(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|raw| raw.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

/// 压缩干预账本（只保留最近 N 行）
fn compact_interventions(path: &Path) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(INTERVENTION_LEDGER_MAX_LINES);
    let kept = lines[start..].join("\n");
    if let Err(e) = fs::write(path, format!("{}\n", kept)) {
        eprintln!("[MechAb][WARN] 压缩干预账本失败 ({:?}): {}", path, e);
    }
}

/// 读取干预账本
pub fn load_interventions() -> Vec<MechIntervention> {
    load_interventions_at(&interventions_path())
}

/// 读取指定路径的干预账本
pub fn load_interventions_at(path: &Path) -> Vec<MechIntervention> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .filter_map(|l| serde_json::from_str::<MechIntervention>(l.trim()).ok())
        .collect()
}

/// 记录一次机制干预（应用或被搁置）
///
/// 延迟臂被搁置时 `applied=false`，但**仍然记录**本可节省的字节——
/// 这正是本体反事实估算（口径 ②）的数据来源。
#[allow(clippy::too_many_arguments)]
pub fn record_intervention(
    conv_id: &str,
    agent_id: &str,
    mech: Mechanism,
    decision: &str,
    estimated_saved_bytes: u64,
    applied: bool,
    target: &str,
    now_ts: i64,
) {
    let path = interventions_path();
    if std::env::var_os("AGENT_BODY_MECH_INTERVENTIONS").is_none()
        && crate::hooks::prescription::is_test_binary()
    {
        // 测试二进制默认不写生产账本（显式设置账本路径时以显式路径为准）
        return;
    }
    let arm = load_assignment(conv_id, mech)
        .map(|a| a.arm)
        .unwrap_or_else(|| "unknown".to_string());
    let record = MechIntervention {
        mechanism: mech.as_str().to_string(),
        conv_id: conv_id.to_string(),
        agent_id: agent_id.to_string(),
        arm,
        ts: now_ts,
        decision: decision.to_string(),
        estimated_saved_bytes,
        applied,
        target: target.to_string(),
    };
    if !append_intervention_at(&path, &record) {
        eprintln!("[MechAb][WARN] 追加干预账本失败（不阻断主链路）");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with(enabled: bool, pct: u8, defer: u64) -> Config {
        let mut c = Config::default();
        c.runtime.token_guard_mech_ab_enabled = enabled;
        c.runtime.token_guard_mech_ab_control_pct = pct;
        c.runtime.token_guard_mech_ab_defer_seconds = defer;
        c.runtime.token_guard_mech_ab_salt = "v1".to_string();
        c.runtime.token_guard_mech_ab_mechanisms = "guard,distill,read_ledger".to_string();
        c
    }

    #[test]
    fn mechanism_parsing_roundtrips() {
        for m in Mechanism::all() {
            assert_eq!(Mechanism::parse(m.as_str()), Some(m));
        }
        assert_eq!(Mechanism::parse("unknown"), None);
    }

    #[test]
    fn defer_seconds_enforces_floor_above_window() {
        let cfg = cfg_with(true, 50, 10);
        assert_eq!(defer_seconds(&cfg), MIN_DEFER_SECONDS);
        const _: () = assert!(MIN_DEFER_SECONDS > EFFECT_WINDOW_SECS);
        let cfg2 = cfg_with(true, 50, 900);
        assert_eq!(defer_seconds(&cfg2), 900);
    }

    #[test]
    fn mechanism_salt_is_independent_per_mechanism() {
        let cfg = cfg_with(true, 50, 600);
        assert_ne!(
            mechanism_salt(Mechanism::Guard, &cfg),
            mechanism_salt(Mechanism::Distill, &cfg)
        );
    }

    #[test]
    fn arm_assignment_is_stable_per_session() {
        let cfg = cfg_with(true, 50, 600);
        let arm = mechanism_arm("conv-1", Mechanism::Guard, &cfg);
        assert_eq!(arm, mechanism_arm("conv-1", Mechanism::Guard, &cfg));
    }

    #[test]
    fn disabled_experiment_is_not_in_experiment() {
        let cfg = cfg_with(false, 50, 600);
        assert_eq!(
            gate("c1", "agt", Mechanism::Guard, &cfg, 1000),
            Gate::NotInExperiment
        );
    }

    #[test]
    fn unselected_mechanism_is_not_in_experiment() {
        let mut cfg = cfg_with(true, 50, 600);
        cfg.runtime.token_guard_mech_ab_mechanisms = "distill".to_string();
        assert_eq!(
            gate("c1", "agt", Mechanism::Guard, &cfg, 1000),
            Gate::NotInExperiment
        );
    }

    #[test]
    fn safe_id_sanitizes() {
        assert_eq!(safe_id("a/b c"), "a_b_c");
        assert_eq!(safe_id(""), "default");
    }
}
