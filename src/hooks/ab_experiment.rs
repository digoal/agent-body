//! Phase 97: 随机化对照组的运行时侧（确定性分组 · 延迟投递队列）
//!
//! Phase 94 的 DiD 是观察性准实验——对照组不是随机分配的。本模块提供**真随机分组**
//! 与**延迟投递**这两个运行时原语，让「处方是否真的让 Agent 少浪费」从相关变成因果：
//!
//! ```text
//! 分配：score = sha256(salt | conv_id) → [0,100)
//!       score < control_pct → 延迟臂（处方照常生成，但延后投递）
//!                          → 立即臂（与 Phase 91 行为完全一致）
//! ```
//!
//! **延迟不是剥夺**：到期必投，投不出去记 `expired` 并披露；不补投到别的会话
//! （跨会话会污染），也不静默丢弃。
//!
//! 边界：只影响「Eagle 会话级处方」这一条通道的**投递时点**，不改变处方内容、
//! 不阻断 Agent 动作、不新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具。
//! 实验默认关闭——关闭时本模块的所有入口都不产生任何副作用。

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::audit::eagle::effect::EFFECT_WINDOW_SECS;
use crate::audit::eagle::experiment::{
    self, AbAssignment, ARM_CONTROL, STATUS_BUDGET_REJECTED, STATUS_DEFERRED,
    STATUS_DELIVERED, STATUS_EXPIRED,
};
use crate::audit::eagle::remedy::RemedyFinding;
use crate::config::Config;

/// 延迟下限：必须大于结局窗，否则处理会在窗口内提前落地、窗口被污染
pub const MIN_DEFER_SECONDS: i64 = EFFECT_WINDOW_SECS + 60;
/// 延迟队列目录名
pub const DEFER_DIR_NAME: &str = "defer";
/// 延迟队列条目最长保留时间（秒）——超期未投递视为过期并清理
pub const DEFER_ENTRY_TTL_SECONDS: i64 = 7 * 86_400;

/// 一次延迟投递（冻结的注入文本 + 它覆盖的处方记录）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeferredEntry {
    /// 投递 ID
    pub delivery_id: String,
    /// 会话 ID
    pub conv_id: String,
    /// 应投递时刻（Unix 秒）
    pub deliver_at: i64,
    /// 原样冻结的注入文本（与立即臂逐字节相同，只有时点不同）
    pub hint: String,
    /// 本次投递覆盖的处方记录（每条浪费形态一条）
    pub assignments: Vec<AbAssignment>,
}

/// 一次到期投递的结果
#[derive(Debug, Clone)]
pub struct FlushOutcome {
    /// 投递 ID
    pub delivery_id: String,
    /// 状态：`delivered` / `budget_rejected`
    pub status: String,
    /// 投递时刻
    pub delivered_ts: i64,
    /// 投递字节
    pub delivered_bytes: u64,
}

/// 实验是否开启（默认关闭）
pub fn experiment_enabled(cfg: &Config) -> bool {
    cfg.runtime.token_guard_eagle_ab_enabled
}

/// 延迟时长（秒）——程序强制下限，防止处理在结局窗内提前落地
pub fn defer_seconds(cfg: &Config) -> i64 {
    let configured = cfg.runtime.token_guard_eagle_ab_defer_seconds as i64;
    configured.max(MIN_DEFER_SECONDS)
}

/// 会话所属臂（确定性；分组分数只由 salt 与 conv_id 决定）
pub fn session_arm(conv_id: &str, cfg: &Config) -> &'static str {
    experiment::assign_arm(
        conv_id,
        &cfg.runtime.token_guard_eagle_ab_salt,
        cfg.runtime.token_guard_eagle_ab_control_pct,
    )
}

/// 延迟队列目录：`$AGENT_BODY_DEAGER_DIR` 或 `~/.agent-body/tmp/defer`
fn defer_dir() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_DEFER_DIR") {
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
        .join(DEFER_DIR_NAME)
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

fn defer_file_name(conv_id: &str, delivery_id: &str) -> String {
    format!("{}__{}.json", safe_id(conv_id), delivery_id)
}

/// Unix 秒 → RFC 3339
fn to_rfc3339(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

/// 为本次处方投递构造 AB 记录（每条有指纹的浪费形态一条）
pub fn build_assignments(
    conv_id: &str,
    agent_id: &str,
    findings: &[RemedyFinding],
    arm: &str,
    assigned_ts: i64,
    hint_bytes: u64,
    cfg: &Config,
) -> Vec<AbAssignment> {
    let salt = cfg.runtime.token_guard_eagle_ab_salt.clone();
    let control_pct = cfg.runtime.token_guard_eagle_ab_control_pct;
    let defer = defer_seconds(cfg);
    let delivered = arm != ARM_CONTROL;
    findings
        .iter()
        .filter(|f| !f.action_fingerprint.trim().is_empty())
        .map(|f| {
            let exp_id = crate::benchmark::provenance::sha256_hex(&format!(
                "{}|{}|{}|{}|{}",
                salt, conv_id, f.action_fingerprint, f.kind, assigned_ts
            ));
            AbAssignment {
                exp_id,
                conv_id: conv_id.to_string(),
                agent_id: agent_id.to_string(),
                arm: arm.to_string(),
                kind: f.kind.clone(),
                action_fingerprint: f.action_fingerprint.clone(),
                target_id: f.target_id.clone(),
                assigned_ts,
                assigned_at: to_rfc3339(assigned_ts),
                deliver_at: if delivered { assigned_ts } else { assigned_ts + defer },
                delivered_ts: if delivered { assigned_ts } else { 0 },
                delivered_bytes: if delivered { hint_bytes } else { 0 },
                status: if delivered {
                    STATUS_DELIVERED.to_string()
                } else {
                    STATUS_DEFERRED.to_string()
                },
                salt: salt.clone(),
                control_pct,
            }
        })
        .collect()
}

/// 冻结一次投递（延迟臂）——写延迟队列条目
pub fn defer_delivery(
    conv_id: &str,
    delivery_id: &str,
    hint: &str,
    deliver_at: i64,
    assignments: Vec<AbAssignment>,
) -> bool {
    let dir = defer_dir();
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("[EagleAb][WARN] 创建延迟队列目录失败 ({:?}): {}", dir, e);
        return false;
    }
    let entry = DeferredEntry {
        delivery_id: delivery_id.to_string(),
        conv_id: conv_id.to_string(),
        deliver_at,
        hint: hint.to_string(),
        assignments,
    };
    let Ok(body) = serde_json::to_string(&entry) else {
        return false;
    };
    let path = dir.join(defer_file_name(conv_id, delivery_id));
    if let Err(e) = fs::write(&path, body) {
        eprintln!("[EagleAb][WARN] 写延迟队列条目失败 ({:?}): {}", path, e);
        return false;
    }
    true
}

/// 读取延迟队列条目
pub fn read_deferred(path: &std::path::Path) -> Option<DeferredEntry> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<DeferredEntry>(raw.trim()).ok()
}

/// 同会话的延迟队列条目（按应投递时刻排序）
pub fn pending_for_conv(conv_id: &str) -> Vec<(PathBuf, DeferredEntry)> {
    let dir = defer_dir();
    let prefix = format!("{}__", safe_id(conv_id));
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, DeferredEntry)> = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        let path = item.path();
        if let Some(entry) = read_deferred(&path) {
            out.push((path, entry));
        }
    }
    out.sort_by_key(|(_, e)| e.deliver_at);
    out
}

/// rx 信箱中是否已含该文本（`push_rx_hint` 去重时返回 false，需区分「已含」与「预算不足」）
fn rx_cache_contains(conv_id: &str, hint: &str) -> bool {
    let path = crate::hooks::prescription::rx_cache_path_for_conv(conv_id);
    fs::read_to_string(path)
        .map(|raw| raw.contains(hint.trim()))
        .unwrap_or(false)
}

/// 投递到期项——**到期必投**；投不出去记 `budget_rejected` 并保留条目待下轮重试
///
/// 调用点：`pop_rx_cache`（Rust 侧唯一注入口）在读取 rx 信箱**之前**触发。
pub fn flush_due(conv_id: &str, now_ts: i64) -> Vec<FlushOutcome> {
    let mut outcomes: Vec<FlushOutcome> = Vec::new();
    for (path, entry) in pending_for_conv(conv_id) {
        if entry.deliver_at > now_ts {
            continue;
        }
        // 超期太久（会话早已消失）→ 过期并清理，如实披露，不补投到别的会话
        if now_ts > entry.deliver_at + DEFER_ENTRY_TTL_SECONDS {
            for a in &entry.assignments {
                let mut expired = a.clone();
                expired.status = STATUS_EXPIRED.to_string();
                experiment::append_assignment(&expired);
            }
            if let Err(e) = fs::remove_file(&path) {
                eprintln!("[EagleAb][WARN] 清理过期延迟条目失败 ({:?}): {}", path, e);
            }
            continue;
        }
        let pushed = crate::hooks::prescription::push_rx_hint(conv_id, &entry.hint);
        let already_present = !pushed && rx_cache_contains(conv_id, &entry.hint);
        let delivered = pushed || already_present;
        let status = if delivered {
            STATUS_DELIVERED
        } else {
            STATUS_BUDGET_REJECTED
        };
        let bytes = entry.hint.trim().len() as u64;
        for a in &entry.assignments {
            let mut updated = a.clone();
            updated.status = status.to_string();
            updated.delivered_ts = now_ts;
            updated.delivered_bytes = if delivered { bytes } else { 0 };
            experiment::append_assignment(&updated);
        }
        if delivered {
            if let Err(e) = fs::remove_file(&path) {
                eprintln!("[EagleAb][WARN] 清理已投递延迟条目失败 ({:?}): {}", path, e);
            }
        }
        outcomes.push(FlushOutcome {
            delivery_id: entry.delivery_id.clone(),
            status: status.to_string(),
            delivered_ts: now_ts,
            delivered_bytes: if delivered { bytes } else { 0 },
        });
    }
    outcomes
}

/// 把处方记录落进 AB 账本
pub fn record_assignments(assignments: &[AbAssignment]) {
    for a in assignments {
        experiment::append_assignment(a);
    }
}

/// 生成投递 ID（同一会话同一时刻唯一）
pub fn delivery_id(conv_id: &str, assigned_ts: i64) -> String {
    crate::benchmark::provenance::sha256_hex(&format!("{}|{}", conv_id, assigned_ts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::eagle::experiment::ARM_TREATMENT;

    fn finding(kind: &str, fp: &str) -> RemedyFinding {
        RemedyFinding {
            kind: kind.to_string(),
            action_fingerprint: fp.to_string(),
            target_id: "/tmp/x".to_string(),
            severity: "warn".to_string(),
            evidence: "e".to_string(),
            prescription: "p".to_string(),
            waste_tokens: 0,
            wasted_calls: 0,
        }
    }

    fn cfg_with(enabled: bool, pct: u8, defer: u64) -> Config {
        let mut c = Config::default();
        c.runtime.token_guard_eagle_ab_enabled = enabled;
        c.runtime.token_guard_eagle_ab_control_pct = pct;
        c.runtime.token_guard_eagle_ab_defer_seconds = defer;
        c.runtime.token_guard_eagle_ab_salt = "v1".to_string();
        c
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
    fn arm_assignment_is_stable_per_session() {
        let cfg = cfg_with(true, 50, 600);
        let arm = session_arm("conv-1", &cfg);
        assert_eq!(arm, session_arm("conv-1", &cfg));
    }

    #[test]
    fn treatment_assignments_are_immediately_delivered() {
        let cfg = cfg_with(true, 50, 600);
        let findings = vec![finding("repeat_call", "hook_pre_guard:edit_file")];
        let a = build_assignments("c1", "agt", &findings, ARM_TREATMENT, 1000, 320, &cfg);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].status, STATUS_DELIVERED);
        assert_eq!(a[0].deliver_at, 1000);
        assert_eq!(a[0].delivered_ts, 1000);
    }

    #[test]
    fn control_assignments_are_deferred_beyond_window() {
        let cfg = cfg_with(true, 50, 600);
        let findings = vec![finding("repeat_call", "hook_pre_guard:edit_file")];
        let a = build_assignments("c1", "agt", &findings, ARM_CONTROL, 1000, 320, &cfg);
        assert_eq!(a[0].status, STATUS_DEFERRED);
        assert!(a[0].deliver_at > 1000 + EFFECT_WINDOW_SECS);
        assert_eq!(a[0].delivered_ts, 0);
    }

    #[test]
    fn empty_fingerprint_findings_are_skipped() {
        let cfg = cfg_with(true, 50, 600);
        let findings = vec![finding("large_output", "")];
        let a = build_assignments("c1", "agt", &findings, ARM_CONTROL, 1000, 320, &cfg);
        assert!(a.is_empty(), "聚合口径无指纹，不进入随机化记录");
    }

    #[test]
    fn delivery_id_is_deterministic() {
        assert_eq!(delivery_id("c1", 100), delivery_id("c1", 100));
        assert_ne!(delivery_id("c1", 100), delivery_id("c1", 101));
    }

    #[test]
    fn safe_id_sanitizes() {
        assert_eq!(safe_id("a/b c"), "a_b_c");
        assert_eq!(safe_id(""), "default");
    }
}
