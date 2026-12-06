//! Phase 91/92/93: Eagle 处方回灌触发器
//!
//! 把 Eagle 的会话级浪费画像，转成 Agent **下一轮上下文里能读到的行动指令**：
//!
//! 1. **节流**——同一会话 60s 内只扫描一次（工具调用很频繁，不能每次都查库）
//! 2. **去重**——处方指纹不变则不重复回灌、不重复沉淀记忆
//! 3. **回灌**——写入 `agy_rx_<conv>.txt`，由 PreInvocation 通道注入上下文
//! 4. **沉淀**——critical 级结论写入 `memories`（type=experience），下次开工简报可召回
//! 5. **Phase 92**——测量处方疗效（前后对比，非 A/B）
//! 6. **Phase 93**——采集 Agent 级画像快照，画像相对基线劣化时追加告警处方
//!
//! 边界：只对**会话自身**的行为开处方；不阻断任何动作、不改配置。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::eagle::remedy::persist_experience;
use crate::config::Config;
use crate::storage::Storage;

/// 同一会话两次扫描的最小间隔（秒）
pub const REMEDY_SCAN_INTERVAL_SECS: i64 = 60;

/// 回灌结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemedyOutcome {
    /// 会话 ID
    pub conv_id: String,
    /// 是否真正写入处方缓存
    pub pushed: bool,
    /// 处置说明：`pushed` / `throttled` / `unchanged` / `no_waste` / `disabled`
    pub reason: String,
    /// 处方严重级别
    pub severity: String,
    /// 浪费发现条数
    pub findings: usize,
    /// 处方 token 估算
    pub est_tokens: u64,
    /// 沉淀的记忆 ID（若有）
    pub memory_id: Option<String>,
    /// 沉淀状态：`persisted`（本次沉淀）/ `already_persisted`（此前已沉淀，幂等跳过）/ `below_threshold`（未达门槛）
    pub memory_status: String,
    /// Phase 93: 当前画像相对基线的判定（空串表示未评估）
    pub baseline_verdict: String,
    /// Phase 93: 劣化告警条数
    pub alerts: usize,
    /// Phase 93: 本轮是否把告警注入了 Agent 上下文
    pub alerts_pushed: bool,
    /// Phase 97: 随机化分组结果：`treatment`（立即回灌）/ `control`（延迟投递）/ 空串（实验未开启）
    pub ab_arm: String,
}

/// 回灌状态（落盘，跨进程共享）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RemedyState {
    /// 上次扫描时间（Unix 秒）
    pub last_scan_ts: i64,
    /// 上次回灌的处方指纹
    pub last_fingerprint: String,
    /// 上次沉淀记忆的处方指纹
    pub last_memory_fingerprint: String,
    /// 上次沉淀的记忆 ID
    pub last_memory_id: String,
    /// Phase 93: 上次注入的画像告警集合指纹
    pub last_alert_fingerprint: String,
}

/// 状态文件路径：`~/.agent-body/tmp/remedy/<conv>.json`
pub fn state_path(conv_id: &str) -> PathBuf {
    let safe: String = conv_id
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
    let final_id = if safe.is_empty() {
        "default".to_string()
    } else {
        safe
    };
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".agent-body")
        .join("tmp")
        .join("remedy")
        .join(format!("{}.json", final_id))
}

/// 读取回灌状态（缺失或损坏时返回默认态）
pub fn load_state(conv_id: &str) -> RemedyState {
    let path = state_path(conv_id);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return RemedyState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

const MAX_REMEDY_STATE_FILES: usize = 64;

fn prune_old_remedy_states(dir: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, String, PathBuf)> = entries
        .flatten()
        .filter_map(|ent| {
            let p = ent.path();
            if !p.is_file() {
                return None;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if !name.ends_with(".json") {
                return None;
            }
            let modified = ent
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, name, p))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, old_path) in files.into_iter().skip(max_files) {
        if let Err(e) = std::fs::remove_file(&old_path) {
            eprintln!(
                "[RemedyFeedback][WARN] 清理旧处方状态文件失败 ({:?}): {}",
                old_path, e
            );
        }
    }
}

/// 写回回灌状态
pub fn save_state(conv_id: &str, state: &RemedyState) -> bool {
    let path = state_path(conv_id);
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("[RemedyFeedback][WARN] 创建处方状态目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let Ok(body) = serde_json::to_string_pretty(state) else {
        return false;
    };
    match std::fs::write(&path, body) {
        Ok(()) => {
            if let Some(parent) = path.parent() {
                prune_old_remedy_states(parent, MAX_REMEDY_STATE_FILES);
            }
            true
        }
        Err(e) => {
            eprintln!("[RemedyFeedback][WARN] 写入处方状态失败 ({:?}): {}", path, e);
            false
        }
    }
}

/// 轻量判定：该会话当前是否到达扫描时间
///
/// 只读状态文件，不碰数据库——让「零 DB 优先」的 Hook 快速路径能先做成本判断。
pub fn should_scan(conv_id: &str, enabled: bool) -> bool {
    if !enabled {
        return false;
    }
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return false;
    }
    if crate::audit::eagle::remedy::is_placeholder_session(conv_id) {
        return false;
    }
    let state = load_state(conv_id);
    let now = chrono::Utc::now().timestamp();
    now - state.last_scan_ts >= REMEDY_SCAN_INTERVAL_SECS
}

/// Phase 91: 扫描会话浪费画像并按需回灌处方
///
/// 由 Hook 的 `post_tool` 阶段调用——此时本轮动作已落审计轨迹，浪费形态才可见。
pub fn maybe_push_remedy(storage: &Storage, cfg: &Config, conv_id: &str) -> Option<RemedyOutcome> {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return None;
    }
    if !cfg.runtime.token_guard_eagle_remedy_enabled {
        return Some(RemedyOutcome {
            conv_id: conv_id.to_string(),
            pushed: false,
            reason: "disabled".to_string(),
            severity: String::new(),
            findings: 0,
            est_tokens: 0,
            memory_id: None,
            memory_status: String::new(),
            baseline_verdict: String::new(),
            alerts: 0,
            alerts_pushed: false,
            ab_arm: String::new(),
        });
    }

    if !should_scan(conv_id, true) {
        return Some(RemedyOutcome {
            conv_id: conv_id.to_string(),
            pushed: false,
            reason: "throttled".to_string(),
            severity: String::new(),
            findings: 0,
            est_tokens: 0,
            memory_id: None,
            memory_status: String::new(),
            baseline_verdict: String::new(),
            alerts: 0,
            alerts_pushed: false,
            ab_arm: String::new(),
        });
    }
    apply_remedy_with(storage, cfg, conv_id)
}

/// Phase 91/92/93: 执行回灌（写处方缓存 + 沉淀经验 + 疗效基线 + 画像告警 + 更新节流状态）
///
/// 显式动作（CLI `--apply`）与自动触发共用此函数，保证节流状态一致。
pub fn apply_remedy(storage: &Storage, conv_id: &str) -> Option<RemedyOutcome> {
    let cfg = Config::load_effective_or_default();
    apply_remedy_with(storage, &cfg, conv_id)
}

/// Phase 91/92/93/97: 执行回灌（显式传入配置，便于随机化对照组读取实验参数）
pub fn apply_remedy_with(storage: &Storage, cfg: &Config, conv_id: &str) -> Option<RemedyOutcome> {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return None;
    }
    // 本体占位会话没有 rx_cache 通道——无处方、无告警可回灌
    if crate::audit::eagle::remedy::is_placeholder_session(conv_id) {
        return None;
    }
    let events = crate::audit::eagle::remedy::load_session_events(storage, conv_id);
    let remedy = crate::audit::eagle::remedy::build_session_remedy(&events, conv_id);
    // Phase 92: 先测量本会话待测疗效（观测窗走满才下结论）
    measure_and_persist(&events, conv_id);

    let mut state = load_state(conv_id);

    // ── Phase 93: Agent 级画像快照采集 + 劣化告警 ──
    let agent_id = remedy
        .as_ref()
        .map(|r| r.agent_id.clone())
        .or_else(|| agent_id_of(&events))
        .unwrap_or_default();
    let baseline = capture_baseline(storage, &agent_id);
    let baseline_verdict = baseline
        .as_ref()
        .map(|b| b.verdict.clone())
        .unwrap_or_default();
    let alert_fingerprint = baseline
        .as_ref()
        .map(|b| crate::audit::eagle::snapshot::alerts_fingerprint(&b.alerts))
        .unwrap_or_default();
    let alerts_total = baseline.as_ref().map(|b| b.alerts.len()).unwrap_or(0);
    // 同一告警集合不重复注入（指纹不变则跳过——本体不做噪音源）
    let fresh_alerts: Vec<crate::audit::eagle::snapshot::ProfileAlert> = match baseline.as_ref() {
        Some(b) if !alert_fingerprint.is_empty() && alert_fingerprint != state.last_alert_fingerprint => {
            b.alerts.clone()
        }
        _ => Vec::new(),
    };

    // ── 组装回灌文本：会话级处方 + Agent 级画像劣化告警 ──
    let mut hint = String::new();
    if let Some(r) = &remedy {
        hint.push_str(&r.rendered);
    }
    for alert in &fresh_alerts {
        if !hint.is_empty() {
            hint.push_str("\n\n");
        }
        hint.push_str(&crate::audit::eagle::snapshot::render_alert_line(alert));
    }
    // ── Phase 97: 随机化分组（默认关闭；关闭时行为与 Phase 96 完全一致）──
    // 分组单元 = 会话：同一会话的所有处方同组，避免「半延迟半立即」的组内污染。
    // 分配时刻必须与疗效账本的 pushed_ts 取同一值，两臂窗口才与 Phase 94 逐秒对齐。
    let ab_enabled = crate::hooks::ab_experiment::experiment_enabled(cfg);
    let ab_arm = if ab_enabled {
        crate::hooks::ab_experiment::session_arm(conv_id, cfg)
    } else {
        ""
    };
    let assigned_ts = chrono::Utc::now().timestamp();
    let ab_findings = remedy.as_ref().map(|r| r.findings.clone()).unwrap_or_default();

    let mut deferred = false;
    let pushed = if hint.trim().is_empty() {
        false
    } else if ab_arm == crate::audit::eagle::experiment::ARM_CONTROL {
        // 延迟臂：原样冻结注入文本，到期再投（**延迟不是剥夺**：到期必投，投不出去记 expired）
        deferred = true;
        let assignments = crate::hooks::ab_experiment::build_assignments(
            conv_id,
            &agent_id,
            &ab_findings,
            ab_arm,
            assigned_ts,
            hint.trim().len() as u64,
            cfg,
        );
        let deliver_at = assignments.first().map(|a| a.deliver_at).unwrap_or(assigned_ts);
        let delivery_id = crate::hooks::ab_experiment::delivery_id(conv_id, assigned_ts);
        crate::hooks::ab_experiment::defer_delivery(
            conv_id,
            &delivery_id,
            &hint,
            deliver_at,
            assignments.clone(),
        );
        crate::hooks::ab_experiment::record_assignments(&assignments);
        false
    } else {
        let ok = crate::hooks::prescription::push_rx_hint(conv_id, &hint);
        if ab_enabled {
            let mut assignments = crate::hooks::ab_experiment::build_assignments(
                conv_id,
                &agent_id,
                &ab_findings,
                ab_arm,
                assigned_ts,
                hint.trim().len() as u64,
                cfg,
            );
            if !ok {
                // 共享字节预算把立即臂挤掉了——如实记，不假装已投
                for a in assignments.iter_mut() {
                    a.status = crate::audit::eagle::experiment::STATUS_BUDGET_REJECTED.to_string();
                    a.delivered_bytes = 0;
                    a.delivered_ts = 0;
                }
            }
            crate::hooks::ab_experiment::record_assignments(&assignments);
        }
        ok
    };

    // ── 沉淀（会话级处方 → 长期记忆）──
    let mut memory_id = None;
    let mut memory_status = String::new();
    if let Some(r) = &remedy {
        if r.fingerprint != state.last_memory_fingerprint {
            match persist_experience(storage, r) {
                Some(id) => {
                    state.last_memory_fingerprint = r.fingerprint.clone();
                    state.last_memory_id = id.clone();
                    memory_id = Some(id);
                    memory_status = "persisted".to_string();
                }
                None => memory_status = "below_threshold".to_string(),
            }
        } else if !state.last_memory_id.is_empty() {
            // 此前已沉淀同一处方的结论——幂等跳过，不重复写入
            memory_id = Some(state.last_memory_id.clone());
            memory_status = "already_persisted".to_string();
        }
    }

    // ── 状态回写 ──
    // 节流时间必须**无条件**更新：否则无浪费会话会在每次工具调用时重新查库。
    if let Some(r) = &remedy {
        state.last_fingerprint = r.fingerprint.clone();
    }
    if !alert_fingerprint.is_empty() {
        state.last_alert_fingerprint = alert_fingerprint;
    }
    state.last_scan_ts = assigned_ts;
    save_state(conv_id, &state);

    // Phase 92: 记录疗效基线（before 窗），供后续测量「处方是否真的起作用」
    // Phase 97: 延迟臂**不写**疗效账本——否则会稀释 Phase 94 归因率、压低 Phase 95
    // 净贡献、扭曲 Phase 96 的 ROI。延迟臂的数据只进 AB 账本。
    if let Some(r) = &remedy {
        if !deferred {
            record_effect_baseline(&events, r, assigned_ts);
        }
    }

    let reason = if deferred {
        "deferred".to_string()
    } else if pushed {
        "pushed".to_string()
    } else if remedy.is_some() || !fresh_alerts.is_empty() {
        "no_channel".to_string()
    } else {
        "no_waste".to_string()
    };

    Some(RemedyOutcome {
        conv_id: conv_id.to_string(),
        pushed,
        reason,
        severity: remedy.as_ref().map(|r| r.severity.clone()).unwrap_or_default(),
        findings: remedy.as_ref().map(|r| r.findings.len()).unwrap_or(0),
        est_tokens: remedy.as_ref().map(|r| r.est_tokens).unwrap_or(0),
        memory_id,
        memory_status,
        baseline_verdict,
        alerts: alerts_total,
        alerts_pushed: !fresh_alerts.is_empty(),
        ab_arm: ab_arm.to_string(),
    })
}

/// 从会话事件推断归属 Agent（用于 Agent 级画像快照）
///
/// 同一会话内 Agent 标识可能随轮次切换，故取**出现次数最多**的归属（同票取最新一次），
/// 而不是简单取第一条事件——否则画像会落进错误的基线桶。
fn agent_id_of(events: &[crate::storage::models::AuditEventRecord]) -> Option<String> {
    use std::collections::HashMap;
    let mut counts: HashMap<String, (u64, i64)> = HashMap::new();
    for ev in events {
        let raw = ev.actor_id.trim();
        if raw.is_empty() {
            continue;
        }
        let agent = crate::audit::eagle::normalize_agent_id(raw);
        let ts = crate::audit::eagle::efficiency::event_ts(&ev.created_at).unwrap_or(0);
        let entry = counts.entry(agent).or_insert((0, i64::MIN));
        entry.0 += 1;
        if ts > entry.1 {
            entry.1 = ts;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1 .0.cmp(&b.1 .0).then_with(|| a.1 .1.cmp(&b.1 .1)))
        .map(|(agent, _)| agent)
}

/// Phase 93: 采集 Agent 级画像快照并与历史基线对比
fn capture_baseline(
    storage: &Storage,
    agent_id: &str,
) -> Option<crate::audit::eagle::snapshot::BaselineReport> {
    let agent_id = agent_id.trim();
    if agent_id.is_empty() {
        return None;
    }
    let now_ts = chrono::Utc::now().timestamp();
    crate::audit::eagle::snapshot::capture_from_storage(
        storage.provider().as_ref(),
        Some(agent_id),
        now_ts,
    )
}

/// Phase 92: 记录疗效基线
///
/// 同一会话同一动作指纹若已有待测记录，则不重复建（避免窗口重叠导致统计失真）。
fn record_effect_baseline(
    events: &[crate::storage::models::AuditEventRecord],
    remedy: &crate::audit::eagle::remedy::SessionRemedy,
    pushed_ts: i64,
) {
    use crate::audit::eagle::effect;

    let existing = effect::load_effects();
    for finding in &remedy.findings {
        let fingerprint = finding.action_fingerprint.clone();
        if fingerprint.is_empty() {
            continue;
        }
        let already_pending = existing.iter().any(|e| {
            e.conv_id == remedy.conv_id
                && e.action_fingerprint == fingerprint
                && e.verdict == "pending"
        });
        if already_pending {
            continue;
        }
        let eff = effect::build_pending_effect(
            events,
            &remedy.conv_id,
            &remedy.agent_id,
            &finding.kind,
            &fingerprint,
            &finding.target_id,
            pushed_ts,
        );
        effect::append_effect(&eff);
    }
}

/// Phase 92: 测量某会话待测的疗效记录并落账
///
/// 会话仍在活动时才有意义——会话提前结束只会得到「数据不足」。
pub fn measure_and_persist(
    events: &[crate::storage::models::AuditEventRecord],
    conv_id: &str,
) -> Vec<crate::audit::eagle::effect::RemedyEffect> {
    use crate::audit::eagle::effect;

    let effects = effect::load_effects();
    if !effects
        .iter()
        .any(|e| e.conv_id == conv_id && e.verdict == "pending")
    {
        return Vec::new();
    }
    let now_ts = chrono::Utc::now().timestamp();
    let measured = effect::measure_pending(events, &effects, conv_id, now_ts);
    for eff in &measured {
        if eff.verdict != "pending" {
            effect::append_effect(eff);
        }
    }
    measured
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_path_is_sanitized_and_scoped() {
        let p = state_path("abc/def");
        let s = p.to_string_lossy().to_string();
        assert!(s.contains("remedy"));
        assert!(s.ends_with("abc_def.json"));
        assert!(!s.contains("abc/def"));
    }

    #[test]
    fn empty_conv_id_is_ignored() {
        let cfg = Config::default();
        let storage = Storage::open_in_memory().expect("in-memory storage");
        assert!(maybe_push_remedy(&storage, &cfg, "  ").is_none());
    }

    #[test]
    fn disabled_switch_skips_push() {
        let mut cfg = Config::default();
        cfg.runtime.token_guard_eagle_remedy_enabled = false;
        let storage = Storage::open_in_memory().expect("in-memory storage");
        let out = maybe_push_remedy(&storage, &cfg, "s1").expect("outcome");
        assert!(!out.pushed);
        assert_eq!(out.reason, "disabled");
    }

    #[test]
    fn placeholder_session_never_scans() {
        assert!(!should_scan("mcp-live", true));
        assert!(!should_scan("hook-live", true));
        assert!(!should_scan("", true));
        assert!(!should_scan("conv-x", false));
        assert!(should_scan("conv-remedy-test-scan", true));
    }

    #[test]
    fn state_round_trips_and_throttles_scan() {
        let conv = "conv-remedy-test-state";
        let state = RemedyState {
            last_scan_ts: 1_700_000_000,
            last_fingerprint: "fp1".to_string(),
            last_memory_fingerprint: "fp2".to_string(),
            last_memory_id: "mem-x".to_string(),
            last_alert_fingerprint: "fp3".to_string(),
        };
        assert!(save_state(conv, &state));
        let loaded = load_state(conv);
        assert_eq!(loaded.last_scan_ts, 1_700_000_000);
        assert_eq!(loaded.last_fingerprint, "fp1");
        assert_eq!(loaded.last_memory_fingerprint, "fp2");
        assert_eq!(loaded.last_memory_id, "mem-x");
        assert_eq!(loaded.last_alert_fingerprint, "fp3");
        // 时间戳很旧 → 允许扫描
        assert!(should_scan(conv, true));
        // 刚扫描过 → 节流
        let mut fresh = loaded.clone();
        fresh.last_scan_ts = chrono::Utc::now().timestamp();
        assert!(save_state(conv, &fresh));
        assert!(!should_scan(conv, true));
        let _ = std::fs::remove_file(state_path(conv));
    }

    #[test]
    fn legacy_state_file_without_alert_field_still_parses() {
        let conv = "conv-remedy-test-legacy";
        let path = state_path(conv);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            &path,
            r#"{"last_scan_ts":1700000000,"last_fingerprint":"fp1","last_memory_fingerprint":"fp2","last_memory_id":"mem-x"}"#,
        );
        let loaded = load_state(conv);
        assert_eq!(loaded.last_scan_ts, 1_700_000_000);
        assert!(loaded.last_alert_fingerprint.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn remedy_reaches_next_turn_context() {
        let conv = "conv-remedy-test-inject";
        // 注入账本隔离到临时文件——单测不得写生产账本
        let inj = std::env::temp_dir()
            .join(format!("eagle-inj-unit-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&inj);
        std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &inj);
        let hint = "🦅 [agent-body 效能处方] 单元测试注入样本";
        assert!(crate::hooks::prescription::push_rx_hint(conv, hint));
        // 同内容重复写入应被去重
        assert!(!crate::hooks::prescription::push_rx_hint(conv, hint));
        let popped = crate::hooks::prescription::pop_rx_cache(&serde_json::json!({
            "conversationId": conv
        }))
        .expect("prescription popped");
        assert_eq!(popped, hint);
        // 消费后缓存被删除
        assert!(crate::hooks::prescription::pop_rx_cache(&serde_json::json!({
            "conversationId": conv
        }))
        .is_none());
        let _ = std::fs::remove_file(&inj);
        std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    }

    #[test]
    fn no_waste_session_still_updates_throttle_state() {
        let conv = "conv-remedy-test-nothrottle";
        // 画像快照账本隔离到临时文件——单测不得写生产基线账本
        let snap = std::env::temp_dir()
            .join(format!("eagle-snap-unit-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&snap);
        std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &snap);
        let storage = Storage::open_in_memory().expect("in-memory storage");
        let out = apply_remedy(&storage, conv).expect("outcome");
        assert!(!out.pushed);
        assert_eq!(out.reason, "no_waste");
        // 节流时间已写入 → 60s 内不再扫描
        assert!(!should_scan(conv, true));
        let _ = std::fs::remove_file(state_path(conv));
        let _ = std::fs::remove_file(&snap);
        std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
    }

    #[test]
    fn prune_old_remedy_states_caps_directory_at_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        for i in 0..70 {
            let p = dir.path().join(format!("conv-{:03}.json", i));
            std::fs::write(&p, format!(r#"{{"last_scan_ts":{}}}"#, i)).expect("write dummy");
        }
        prune_old_remedy_states(dir.path(), 64);
        let remaining: usize = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
            .count();
        assert_eq!(remaining, 64, "tmp/remedy states should be capped at 64");
    }

    #[test]
    fn default_config_disables_eagle_remedy_push_per_adr() {
        let cfg = Config::default();
        assert!(
            !cfg.runtime.token_guard_eagle_remedy_enabled,
            "R6-2 T6-3 ADR: token_guard_eagle_remedy_enabled must default to false"
        );
        let storage = Storage::open_in_memory().expect("in-memory storage");
        let out = maybe_push_remedy(&storage, &cfg, "conv-default-off").expect("outcome");
        assert!(!out.pushed);
        assert_eq!(out.reason, "disabled");
    }
}
