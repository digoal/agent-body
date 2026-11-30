//! Phase 93: L3 画像快照基线与劣化告警（Profile Baseline & Degradation Alert）
//!
//! Phase 90~92 完成的是「单点闭环」：
//! - Phase 90 效能画像：Agent **此刻**烧了什么
//! - Phase 91 处方回灌：把浪费结论变成 Agent 下一轮能读到的行动指令
//! - Phase 92 疗效度量：处方之后浪费是否真的下降
//!
//! 但整条链路仍缺**时间维度**：所有结论都是「此刻」的一张快照。
//! Agent 的画像会漂移——昨天健康的 Agent，今天可能开始重复调用、烧 token、
//! 失败率上升；而这些劣化**不会触发任何告警**，因为画像本身没有基线。
//!
//! 对标 Oracle AWR / perfinsight：**基线（Baseline）**——把「表现良好时的状态」
//! 存下来，之后拿当前状态与之对比，找出显著偏差（degradation）。
//!
//! ## 诚实性纪律（严守，否则就是自欺）
//!
//! 1. **基线取中位数而非最优值**——挑最好的一份当基线会系统性夸大劣化；中位数更保守、更抗离群。
//! 2. **双闸门判定**——相对变化率达标 **且** 绝对变化量达标，才算劣化；否则视为噪声。
//! 3. **当前样本不足一律不下结论**——当前窗口事件数不足 → `insufficient_data`。
//! 4. **基线样本不足一律不下结论**——历史快照少于 3 份 → `insufficient_baseline`。
//! 5. **同口径才可比**——不同 Agent、不同窗口长度的快照不参与同一基线。
//! 6. **滚动窗口基线偏保守**——基线由滚动窗口快照构成，与当前窗口存在重叠，
//!    因此偏差只会**低估**劣化，不会高估。
//! 7. **只报现象不报因果**——「相对基线劣化」是观测结论，不是归因结论。
//!
//! 边界：只读聚合 + 本地 JSONL 账本追加；不改配置、不阻断动作；
//! 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具。

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::audit::eagle::efficiency::{build_efficiency_profile, EfficiencyProfile};
use crate::storage::models::{AuditEventRecord, AuditQueryFilter};

/// Phase 93: 快照口径窗口（固定 24h 滚动窗口，保证所有快照同口径可比）
pub const SNAPSHOT_WINDOW: &str = "24h";
/// Phase 93: 快照时间桶（小时）——同一小时内重复采集只更新同一条
pub const SNAPSHOT_BUCKET_SECS: i64 = 3_600;
/// Phase 93: 出基线结论所需的最少历史快照数
pub const BASELINE_MIN_SNAPSHOTS: usize = 3;
/// Phase 93: 基线回溯窗口（秒，7 天）
pub const BASELINE_LOOKBACK_SECS: i64 = 7 * 86_400;
/// Phase 93: 当前窗口最小事件数（低于此判「数据不足」）
pub const MIN_CURRENT_EVENTS: u64 = 20;
/// Phase 93: 判定劣化的相对变化率（warn 级）
pub const DEGRADE_WARN_RATIO: f64 = 1.3;
/// Phase 93: 判定劣化的相对变化率（critical 级）
pub const DEGRADE_CRIT_RATIO: f64 = 2.0;
/// Phase 93: 判定改善的相对变化率
pub const IMPROVE_RATIO: f64 = 0.7;
/// Phase 93: 快照账本最大行数（超过后压缩，只保留每个 snapshot_id 的最新一条）
const LEDGER_MAX_LINES: usize = 5_000;

/// 指标口径定义（方向、最小绝对变化量、处置处方）
struct MetricSpec {
    key: &'static str,
    label: &'static str,
    /// true = 越大越好（如本体依赖度）；false = 越小越好
    higher_is_better: bool,
    /// 绝对变化量门槛（低于此值视为噪声，不判劣化）
    min_abs_delta: f64,
    /// 展示单位：`pct` / `num` / `tok`
    unit: &'static str,
    /// 劣化时的处置处方
    prescription: &'static str,
}

/// Phase 93: 参与基线对比的指标（口径全部固定，禁止运行时变更）
const METRICS: &[MetricSpec] = &[
    MetricSpec {
        key: "wasted_ratio",
        label: "浪费调用占比",
        higher_is_better: false,
        min_abs_delta: 0.02,
        unit: "pct",
        prescription: "回到会话级处方的做法：同一目标先检索后读、失败先定位根因再重试，避免重复动作进入上下文",
    },
    MetricSpec {
        key: "repeat_ratio",
        label: "动作重复率",
        higher_is_better: false,
        min_abs_delta: 0.02,
        unit: "pct",
        prescription: "同一目标先检索（body_asset_search）或按行切片读取；改写前先读回确认状态，别在旧内容上反复叠改",
    },
    MetricSpec {
        key: "failed_ratio",
        label: "调用失败率",
        higher_is_better: false,
        min_abs_delta: 0.02,
        unit: "pct",
        prescription: "先定位失败根因（参数/依赖/端口）再重试；优先使用本体的乐观直通与 AOPCC 自愈处方，避免二次碰壁",
    },
    MetricSpec {
        key: "zero_hit_rate",
        label: "召回零命中率",
        higher_is_better: false,
        min_abs_delta: 0.05,
        unit: "pct",
        prescription: "召回为空时不要重复同义检索：改用 Live 文件搜索或资产检索（body_asset_search）；或先把经验写入记忆再召回",
    },
    MetricSpec {
        key: "avg_tokens_per_event",
        label: "单事件 token 成本",
        higher_is_better: false,
        min_abs_delta: 20.0,
        unit: "tok",
        prescription: "对大输出启用 distill 蒸馏或按行切片读取，避免整份文件进入上下文",
    },
    MetricSpec {
        key: "body_dependence",
        label: "本体依赖度",
        higher_is_better: true,
        min_abs_delta: 0.02,
        unit: "pct",
        prescription: "检索/记忆/事实类动作优先走本体（body_asset_search / body_memory_search），既省 token 又能拿到可复用资产",
    },
];

// ─────────────────────────── 对外数据结构 ────────────────────────────

/// Phase 93: Agent 级画像快照（AWR snapshot 语义）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSnapshot {
    /// 快照 ID（agent + window + 时间桶的确定性哈希）
    pub snapshot_id: String,
    /// Agent ID（`all` 表示全量聚合口径）
    pub agent_id: String,
    /// 口径窗口（固定 `24h`）
    pub window: String,
    /// 采集时刻（ISO 8601）
    pub captured_at: String,
    /// 采集时刻（Unix 秒）
    pub captured_ts: i64,
    /// Agent 动作事件数
    pub events: u64,
    /// 涉及会话数
    pub sessions: u64,
    /// 失败调用数
    pub failed_calls: u64,
    /// 失败率
    pub failed_ratio: f64,
    /// 浪费调用数
    pub wasted_calls: u64,
    /// 浪费调用占比
    pub wasted_ratio: f64,
    /// 动作重复率
    pub repeat_ratio: f64,
    /// 召回零命中率
    pub zero_hit_rate: f64,
    /// 本体依赖度
    pub body_dependence: f64,
    /// 审计口径 token 估算合计
    pub est_tokens: u64,
    /// 单事件 token 成本
    pub avg_tokens_per_event: f64,
    /// 大输出调用次数
    pub large_output_calls: u64,
    /// Phase 98: 快照来源（`runtime` / `test` / `unknown`）
    ///
    /// 老账本行没有此字段——必须 `serde(default)`，否则历史账本整本读不出来。
    /// `test` 来源的快照**不参与基线构造**（测试污染会抬高基线、削弱劣化告警）。
    #[serde(default)]
    pub source: String,
}

/// 单项指标相对基线的偏差
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricDeviation {
    /// 指标键
    pub metric: String,
    /// 指标中文名
    pub label: String,
    /// 当前值
    pub current: f64,
    /// 基线值
    pub baseline: f64,
    /// 相对变化率（当前 / 基线；基线为 0 时无意义，取 0）
    pub delta_ratio: f64,
    /// 展示单位：`pct` / `num` / `tok`
    pub unit: String,
    /// 判定：`degraded` / `improved` / `stable` / `insufficient`
    pub direction: String,
    /// 严重级别：`critical` / `warn` / `info`
    pub severity: String,
    /// 带数字的证据
    pub evidence: String,
}

/// Phase 93: 画像劣化告警
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileAlert {
    /// 告警 ID（确定性哈希，用于去重）
    pub alert_id: String,
    /// Agent ID
    pub agent_id: String,
    /// 劣化指标键
    pub metric: String,
    /// 严重级别：`critical` / `warn`
    pub severity: String,
    /// 告警标题
    pub title: String,
    /// 带数字的证据
    pub evidence: String,
    /// 处置处方
    pub prescription: String,
}

/// Phase 93: 基线偏差报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaselineReport {
    /// Agent ID（`all` 表示全量聚合口径）
    pub agent_id: String,
    /// 口径窗口（固定 `24h`）
    pub window: String,
    /// 总判定：`degraded` / `improved` / `stable` / `insufficient_baseline` / `insufficient_data`
    pub verdict: String,
    /// 判定理由（为什么是这个结论）
    pub verdict_reason: String,
    /// 基线构造方法
    pub baseline_method: String,
    /// 基线作用域
    pub baseline_scope: String,
    /// 参与基线的历史快照数
    pub baseline_candidates: usize,
    /// 当前画像快照
    pub current: ProfileSnapshot,
    /// 基线快照（候选不足时为空）
    pub baseline: Option<ProfileSnapshot>,
    /// 逐指标偏差
    pub deviations: Vec<MetricDeviation>,
    /// 劣化告警（样本不足时为空——不下结论即不告警）
    pub alerts: Vec<ProfileAlert>,
    /// 口径声明
    pub basis_note: String,
}

// ─────────────────────────── 快照账本 ────────────────────────────────

/// 快照账本路径：`~/.agent-body/eagle_snapshots.jsonl`
///
/// 可用 `AGENT_BODY_EAGLE_SNAPSHOTS` 覆盖（测试与多实例隔离）。
pub fn snapshots_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_EAGLE_SNAPSHOTS") {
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
        .join("eagle_snapshots.jsonl")
}

/// 读取快照账本（同一 snapshot_id 以最后一条为准）
pub fn load_snapshots() -> Vec<ProfileSnapshot> {
    load_snapshots_at(&snapshots_path())
}

/// 读取指定路径的快照账本
pub fn load_snapshots_at(path: &std::path::Path) -> Vec<ProfileSnapshot> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut latest: BTreeMap<String, ProfileSnapshot> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(snap) = serde_json::from_str::<ProfileSnapshot>(trimmed) {
            latest.insert(snap.snapshot_id.clone(), snap);
        }
    }
    latest.into_values().collect()
}

/// 追加一条快照（超出阈值时压缩账本）
pub fn append_snapshot(snapshot: &ProfileSnapshot) -> bool {
    append_snapshot_at(&snapshots_path(), snapshot)
}

/// 追加一条快照到指定路径
pub fn append_snapshot_at(path: &std::path::Path, snapshot: &ProfileSnapshot) -> bool {
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!("[EagleSnapshot][WARN] 创建快照账本目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let Ok(body) = serde_json::to_string(snapshot) else {
        return false;
    };
    let appended = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(f, "{}", body)?;
        Ok(())
    })();
    if let Err(e) = appended {
        eprintln!("[EagleSnapshot][WARN] 追加快照账本失败 ({:?}): {}", path, e);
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

/// 压缩账本：每个 snapshot_id 只保留最新一条
fn compact(path: &std::path::Path) {
    let snapshots = load_snapshots_at(path);
    let mut buf = String::new();
    for snap in &snapshots {
        if let Ok(line) = serde_json::to_string(snap) {
            buf.push_str(&line);
            buf.push('\n');
        }
    }
    if let Err(e) = std::fs::write(path, buf) {
        eprintln!("[EagleSnapshot][WARN] 压缩快照账本失败 ({:?}): {}", path, e);
    }
}

// ─────────────────────────── 快照构造 ────────────────────────────────

/// 时间桶（小时对齐）
pub fn bucket_of(ts: i64) -> i64 {
    ts - ts.rem_euclid(SNAPSHOT_BUCKET_SECS)
}

/// 快照 ID（确定性：同 Agent + 同口径 + 同时间桶 → 同 ID）
pub fn snapshot_id(agent_id: &str, window: &str, bucket_ts: i64) -> String {
    crate::benchmark::provenance::sha256_hex(&format!("{}|{}|{}", agent_id, window, bucket_ts))
}

/// 由效能画像构造当前快照
pub fn build_current_snapshot(profile: &EfficiencyProfile, now_ts: i64) -> ProfileSnapshot {
    let lp = &profile.loop_profile;
    let events = lp.events;
    let failed_ratio = if events > 0 {
        round2(lp.failed_calls as f64 / events as f64)
    } else {
        0.0
    };
    let avg_tokens_per_event = if events > 0 {
        round2(profile.token.audited_est_tokens as f64 / events as f64)
    } else {
        0.0
    };
    ProfileSnapshot {
        snapshot_id: snapshot_id(&profile.agent_id, &profile.window, bucket_of(now_ts)),
        agent_id: profile.agent_id.clone(),
        window: profile.window.clone(),
        captured_at: iso_ts(now_ts),
        captured_ts: now_ts,
        events,
        sessions: lp.sessions,
        failed_calls: lp.failed_calls,
        failed_ratio,
        wasted_calls: lp.wasted_calls,
        wasted_ratio: lp.wasted_ratio,
        repeat_ratio: lp.repeat_ratio,
        zero_hit_rate: profile.context.zero_hit_rate,
        body_dependence: lp.body_dependence,
        est_tokens: profile.token.audited_est_tokens,
        avg_tokens_per_event,
        large_output_calls: profile.context.large_output_calls,
        source: current_source().to_string(),
    }
}

/// 取候选基线快照（同口径 + 同作用域 + 回溯窗内 + 排除当前快照）
pub fn load_candidates(agent_id: &str, now_ts: i64, exclude_id: &str) -> Vec<ProfileSnapshot> {
    load_candidates_from(&load_snapshots(), agent_id, now_ts, exclude_id)
}

/// 候选基线筛选（纯函数，便于测试）
///
/// 作用域**严格按 agent_id 精确匹配**：`all` 只取全量口径快照，`agt-x` 只取该 Agent 快照。
/// 绝不跨作用域混合——否则「当前全局聚合值」会与「各 Agent 快照中位数」不同口径，
/// 必然产出系统性误报（例如某 Agent 大量调用本体，会把全局聚合值抬高，
/// 而基线取自从不调用本体的 Agent 快照 → 误判为「本体依赖度劣化」）。
pub fn load_candidates_from(
    snapshots: &[ProfileSnapshot],
    agent_id: &str,
    now_ts: i64,
    exclude_id: &str,
) -> Vec<ProfileSnapshot> {
    let cutoff = now_ts - BASELINE_LOOKBACK_SECS;
    snapshots
        .iter()
        .filter(|s| s.window == SNAPSHOT_WINDOW)
        .filter(|s| s.agent_id == agent_id)
        .filter(|s| s.captured_ts >= cutoff)
        .filter(|s| s.snapshot_id != exclude_id)
        .filter(|s| s.source != SOURCE_TEST)
        .cloned()
        .collect()
}

/// Phase 98: 快照来源打标
///
/// - `test`：测试二进制采集——**不参与基线构造**（污染会抬高基线、削弱劣化告警）
/// - `runtime`：真实运行时采集（daemon / hook / CLI 人工采集）
/// - `unknown`：历史账本行（无来源字段）——保留参与基线，但计数披露
pub const SOURCE_TEST: &str = "test";
pub const SOURCE_RUNTIME: &str = "runtime";
pub const SOURCE_UNKNOWN: &str = "unknown";

/// 当前采集来源（测试二进制 → `test`）
pub fn current_source() -> &'static str {
    if crate::hooks::prescription::is_test_binary() {
        SOURCE_TEST
    } else {
        SOURCE_RUNTIME
    }
}

/// 基线候选中被来源打标排除的统计（供报告披露）
pub fn source_census(snapshots: &[ProfileSnapshot]) -> (usize, usize) {
    let test_rows = snapshots.iter().filter(|s| s.source == SOURCE_TEST).count();
    let unknown_rows = snapshots
        .iter()
        .filter(|s| s.source.is_empty() || s.source == SOURCE_UNKNOWN)
        .count();
    (test_rows, unknown_rows)
}

// ─────────────────────────── 偏差分析 ────────────────────────────────

/// 构造中位数基线（抗离群，不挑最好的一份）
fn composite_baseline(candidates: &[ProfileSnapshot], agent_id: &str) -> ProfileSnapshot {
    let mut events = Vec::new();
    let mut sessions = Vec::new();
    let mut failed_calls = Vec::new();
    let mut failed_ratio = Vec::new();
    let mut wasted_calls = Vec::new();
    let mut wasted_ratio = Vec::new();
    let mut repeat_ratio = Vec::new();
    let mut zero_hit_rate = Vec::new();
    let mut body_dependence = Vec::new();
    let mut est_tokens = Vec::new();
    let mut avg_tokens_per_event = Vec::new();
    let mut large_output_calls = Vec::new();
    let mut captured_ts = Vec::new();
    let mut ids: Vec<String> = Vec::new();

    for c in candidates {
        events.push(c.events as f64);
        sessions.push(c.sessions as f64);
        failed_calls.push(c.failed_calls as f64);
        failed_ratio.push(c.failed_ratio);
        wasted_calls.push(c.wasted_calls as f64);
        wasted_ratio.push(c.wasted_ratio);
        repeat_ratio.push(c.repeat_ratio);
        zero_hit_rate.push(c.zero_hit_rate);
        body_dependence.push(c.body_dependence);
        est_tokens.push(c.est_tokens as f64);
        avg_tokens_per_event.push(c.avg_tokens_per_event);
        large_output_calls.push(c.large_output_calls as f64);
        captured_ts.push(c.captured_ts as f64);
        ids.push(c.snapshot_id.clone());
    }
    ids.sort();

    let median_ts = median(&mut captured_ts) as i64;
    ProfileSnapshot {
        snapshot_id: format!(
            "composite-{}",
            &crate::benchmark::provenance::sha256_hex(&ids.join(","))[..16]
        ),
        agent_id: agent_id.to_string(),
        window: SNAPSHOT_WINDOW.to_string(),
        captured_at: iso_ts(median_ts),
        captured_ts: median_ts,
        events: median(&mut events) as u64,
        sessions: median(&mut sessions) as u64,
        failed_calls: median(&mut failed_calls) as u64,
        failed_ratio: round2(median(&mut failed_ratio)),
        wasted_calls: median(&mut wasted_calls) as u64,
        wasted_ratio: round2(median(&mut wasted_ratio)),
        repeat_ratio: round2(median(&mut repeat_ratio)),
        zero_hit_rate: round2(median(&mut zero_hit_rate)),
        body_dependence: round2(median(&mut body_dependence)),
        est_tokens: median(&mut est_tokens) as u64,
        avg_tokens_per_event: round2(median(&mut avg_tokens_per_event)),
        large_output_calls: median(&mut large_output_calls) as u64,
        source: SOURCE_UNKNOWN.to_string(),
    }
}

/// 中位数（空集返回 0）
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        return values[n / 2];
    }
    round2((values[n / 2 - 1] + values[n / 2]) / 2.0)
}

/// 取快照中某指标的值
fn metric_value(snap: &ProfileSnapshot, key: &str) -> f64 {
    match key {
        "wasted_ratio" => snap.wasted_ratio,
        "repeat_ratio" => snap.repeat_ratio,
        "failed_ratio" => snap.failed_ratio,
        "zero_hit_rate" => snap.zero_hit_rate,
        "avg_tokens_per_event" => snap.avg_tokens_per_event,
        "body_dependence" => snap.body_dependence,
        _ => 0.0,
    }
}

/// 按指标口径格式化数值
fn format_metric(spec: &MetricSpec, value: f64) -> String {
    match spec.unit {
        "pct" => format!("{:.1}%", value * 100.0),
        "tok" => format!("{:.0}", value),
        _ => format!("{:.2}", value),
    }
}

/// 单项指标偏差判定（双闸门：相对变化率 + 绝对变化量）
fn deviation_for(spec: &MetricSpec, current: f64, baseline: f64) -> MetricDeviation {
    let (direction, severity, ratio) = if baseline <= 0.0 {
        if current <= 0.0 {
            ("stable", "info", 1.0)
        } else if current - baseline >= spec.min_abs_delta * 2.0 {
            ("degraded", "critical", 0.0)
        } else if current - baseline >= spec.min_abs_delta {
            ("degraded", "warn", 0.0)
        } else {
            ("stable", "info", 1.0)
        }
    } else {
        let ratio = current / baseline;
        let abs_delta = (current - baseline).abs();
        if spec.higher_is_better {
            if ratio <= 1.0 / DEGRADE_CRIT_RATIO && abs_delta >= spec.min_abs_delta {
                ("degraded", "critical", ratio)
            } else if ratio <= 1.0 / DEGRADE_WARN_RATIO && abs_delta >= spec.min_abs_delta {
                ("degraded", "warn", ratio)
            } else if ratio >= 1.0 / IMPROVE_RATIO && abs_delta >= spec.min_abs_delta {
                ("improved", "info", ratio)
            } else {
                ("stable", "info", ratio)
            }
        } else if ratio >= DEGRADE_CRIT_RATIO && abs_delta >= spec.min_abs_delta {
            ("degraded", "critical", ratio)
        } else if ratio >= DEGRADE_WARN_RATIO && abs_delta >= spec.min_abs_delta {
            ("degraded", "warn", ratio)
        } else if ratio <= IMPROVE_RATIO && abs_delta >= spec.min_abs_delta {
            ("improved", "info", ratio)
        } else {
            ("stable", "info", ratio)
        }
    };

    let evidence = if baseline <= 0.0 {
        format!(
            "{} 当前 {}（基线 0，无相对倍数）",
            spec.label,
            format_metric(spec, current)
        )
    } else if spec.higher_is_better {
        format!(
            "{} 当前 {}（基线 {}，{}x）",
            spec.label,
            format_metric(spec, current),
            format_metric(spec, baseline),
            format!("{:.2}", ratio)
        )
    } else {
        format!(
            "{} 当前 {}（基线 {}，{}x）",
            spec.label,
            format_metric(spec, current),
            format_metric(spec, baseline),
            format!("{:.2}", ratio)
        )
    };

    MetricDeviation {
        metric: spec.key.to_string(),
        label: spec.label.to_string(),
        current: round2(current),
        baseline: round2(baseline),
        delta_ratio: round2(ratio),
        unit: spec.unit.to_string(),
        direction: direction.to_string(),
        severity: severity.to_string(),
        evidence,
    }
}

/// 按展示单位格式化指标值（CLI / 复用同一口径）
pub fn format_metric_value(unit: &str, value: f64) -> String {
    match unit {
        "pct" => format!("{:.1}%", value * 100.0),
        "tok" => format!("{:.0}", value),
        _ => format!("{:.2}", value),
    }
}

/// 依据偏差生成告警
fn build_alert(agent_id: &str, dev: &MetricDeviation, spec: &MetricSpec) -> ProfileAlert {
    let alert_id = crate::benchmark::provenance::sha256_hex(&format!(
        "{}|{}|{}",
        agent_id, dev.metric, dev.severity
    ));
    ProfileAlert {
        alert_id: format!("alert-{}", &alert_id[..16]),
        agent_id: agent_id.to_string(),
        metric: dev.metric.clone(),
        severity: dev.severity.clone(),
        title: format!("画像劣化：{}", dev.label),
        evidence: dev.evidence.clone(),
        prescription: spec.prescription.to_string(),
    }
}

/// 计算当前画像相对基线的偏差报告
pub fn compute_report(current: &ProfileSnapshot, candidates: &[ProfileSnapshot]) -> BaselineReport {
    let candidates = candidates.to_vec();
    let enough = candidates.len() >= BASELINE_MIN_SNAPSHOTS;
    let baseline = if enough {
        Some(composite_baseline(&candidates, &current.agent_id))
    } else {
        None
    };

    let mut deviations: Vec<MetricDeviation> = Vec::new();
    let mut alerts: Vec<ProfileAlert> = Vec::new();
    let mut verdict = "insufficient_baseline".to_string();
    let mut verdict_reason = format!(
        "历史快照仅 {} 份（需 ≥{} 份才出基线结论），不下劣化结论",
        candidates.len(),
        BASELINE_MIN_SNAPSHOTS
    );

    if let Some(base) = &baseline {
        for spec in METRICS {
            let dev = deviation_for(
                spec,
                metric_value(current, spec.key),
                metric_value(base, spec.key),
            );
            deviations.push(dev);
        }
        deviations.sort_by(|a, b| {
            deviation_rank(&a.direction)
                .cmp(&deviation_rank(&b.direction))
                .then_with(|| b.delta_ratio.partial_cmp(&a.delta_ratio).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.metric.cmp(&b.metric))
        });

        if current.events < MIN_CURRENT_EVENTS {
            verdict = "insufficient_data".to_string();
            verdict_reason = format!(
                "当前 {} 窗口事件仅 {} 条（需 ≥{} 条），偏差是噪声，不下结论",
                SNAPSHOT_WINDOW,
                current.events,
                MIN_CURRENT_EVENTS
            );
        } else {
            let degraded: Vec<&MetricDeviation> =
                deviations.iter().filter(|d| d.direction == "degraded").collect();
            let improved = deviations.iter().any(|d| d.direction == "improved");
            if !degraded.is_empty() {
                verdict = "degraded".to_string();
                verdict_reason = format!(
                    "{} / {} 项指标相对基线劣化（{}）",
                    degraded.len(),
                    METRICS.len(),
                    degraded
                        .iter()
                        .map(|d| d.label.clone())
                        .collect::<Vec<String>>()
                        .join("、")
                );
                for dev in degraded {
                    if let Some(spec) = METRICS.iter().find(|s| s.key == dev.metric) {
                        alerts.push(build_alert(&current.agent_id, dev, spec));
                    }
                }
            } else if improved {
                verdict = "improved".to_string();
                verdict_reason = "全部指标未劣化，且至少一项相对基线改善".to_string();
            } else {
                verdict = "stable".to_string();
                verdict_reason = "全部指标相对基线变化在阈值内，画像稳定".to_string();
            }
        }
    }

    let scope = if current.agent_id == "all" {
        "全量口径快照中位数（与当前全量聚合同口径）"
    } else {
        "同 Agent 同口径快照中位数"
    };

    BaselineReport {
        agent_id: current.agent_id.clone(),
        window: current.window.clone(),
        verdict,
        verdict_reason,
        baseline_method: "median_of_recent_snapshots".to_string(),
        baseline_scope: scope.to_string(),
        baseline_candidates: candidates.len(),
        current: current.clone(),
        baseline,
        deviations,
        alerts,
        basis_note: format!(
            "口径：固定 {} 滚动窗口；基线取历史 {} 份快照的中位数（不挑最优）；相对变化率 ≥{}x 且绝对变化量达标才判劣化；当前样本 <{} 或基线 <{} 份一律不下结论；滚动窗口相互重叠，故偏差偏保守（只会低估劣化）",
            SNAPSHOT_WINDOW,
            BASELINE_MIN_SNAPSHOTS,
            DEGRADE_WARN_RATIO,
            MIN_CURRENT_EVENTS,
            BASELINE_MIN_SNAPSHOTS
        ),
    }
}

/// 偏差方向排序权重（劣化在前）
fn deviation_rank(direction: &str) -> u8 {
    match direction {
        "degraded" => 0,
        "improved" => 1,
        "stable" => 2,
        _ => 3,
    }
}

// ─────────────────────────── 对外入口 ────────────────────────────────

/// 只读分析：当前画像 vs 历史基线（不写账本）
pub fn analyze_from_storage(
    storage: &dyn crate::storage::spi::StorageProvider,
    agent_id: Option<&str>,
    now_ts: i64,
) -> Option<BaselineReport> {
    let events = load_snapshot_events(storage, now_ts)?;
    let profile = build_scope_profile(&events, agent_id);
    let current = build_current_snapshot(&profile, now_ts);
    let candidates = load_candidates(&profile.agent_id, now_ts, &current.snapshot_id);
    Some(compute_report(&current, &candidates))
}

/// 采集并分析：先落快照，再与历史基线对比
///
/// 每次采集落**两条**快照：一条当前作用域（Agent 级），一条全量口径（`all`）。
/// 两者同源同一批事件，保证「全量口径」的历史基线与当前的全局聚合值**同口径可比**。
pub fn capture_from_storage(
    storage: &dyn crate::storage::spi::StorageProvider,
    agent_id: Option<&str>,
    now_ts: i64,
) -> Option<BaselineReport> {
    let events = load_snapshot_events(storage, now_ts)?;
    let all_profile = build_scope_profile(&events, None);
    append_snapshot(&build_current_snapshot(&all_profile, now_ts));

    let profile = match agent_id {
        Some(a) => {
            let scoped = build_scope_profile(&events, Some(a));
            append_snapshot(&build_current_snapshot(&scoped, now_ts));
            scoped
        }
        None => all_profile,
    };
    let current = build_current_snapshot(&profile, now_ts);
    let candidates = load_candidates(&profile.agent_id, now_ts, &current.snapshot_id);
    Some(compute_report(&current, &candidates))
}

/// 加载快照口径（固定 24h）的 Agent 动作事件
fn load_snapshot_events(
    storage: &dyn crate::storage::spi::StorageProvider,
    now_ts: i64,
) -> Option<Vec<AuditEventRecord>> {
    let rows = storage
        .query_audit_events(&AuditQueryFilter {
            domain: Some("IN_AGENT".to_string()),
            window: Some(SNAPSHOT_WINDOW.to_string()),
            limit: 20_000,
            ..Default::default()
        })
        .ok()?;
    let cutoff = now_ts - 86_400;
    Some(
        rows.into_iter()
            .filter(|ev| {
                crate::audit::eagle::efficiency::event_ts(&ev.created_at)
                    .map(|ts| ts >= cutoff)
                    .unwrap_or(false)
            })
            .collect(),
    )
}

/// 由同一批事件构造指定作用域的画像（`None` = 全量口径）
fn build_scope_profile(
    events: &[AuditEventRecord],
    agent_id: Option<&str>,
) -> EfficiencyProfile {
    build_efficiency_profile(events, None, agent_id, SNAPSHOT_WINDOW, 10)
}

/// 告警回灌文本（供 rx_cache 注入 Agent 上下文）
pub fn render_alert_line(alert: &ProfileAlert) -> String {
    format!(
        "📉 [画像劣化·{}] {}\n   → {}",
        alert.severity, alert.evidence, alert.prescription
    )
}

/// 告警集合指纹（用于跨轮去重，避免同一告警反复注入）
pub fn alerts_fingerprint(alerts: &[ProfileAlert]) -> String {
    if alerts.is_empty() {
        return String::new();
    }
    let mut ids: Vec<String> = alerts.iter().map(|a| a.alert_id.clone()).collect();
    ids.sort();
    crate::benchmark::provenance::sha256_hex(&ids.join(","))
}

/// 四舍五入到两位小数
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Unix 秒 → ISO 8601
fn iso_ts(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(agent: &str, ts: i64, wasted: f64, repeat: f64, tokens: f64) -> ProfileSnapshot {
        ProfileSnapshot {
            snapshot_id: snapshot_id(agent, SNAPSHOT_WINDOW, bucket_of(ts)),
            agent_id: agent.to_string(),
            window: SNAPSHOT_WINDOW.to_string(),
            captured_at: iso_ts(ts),
            captured_ts: ts,
            events: 100,
            sessions: 5,
            failed_calls: 2,
            failed_ratio: 0.02,
            wasted_calls: 10,
            wasted_ratio: wasted,
            repeat_ratio: repeat,
            zero_hit_rate: 0.05,
            body_dependence: 0.2,
            est_tokens: 10_000,
            avg_tokens_per_event: tokens,
            large_output_calls: 1,
            source: SOURCE_RUNTIME.to_string(),
        }
    }

    #[test]
    fn snapshot_id_is_deterministic_per_bucket() {
        let a = snapshot_id("agt-1", SNAPSHOT_WINDOW, bucket_of(1_700_000_000));
        let b = snapshot_id("agt-1", SNAPSHOT_WINDOW, bucket_of(1_700_000_000));
        let c = snapshot_id("agt-1", SNAPSHOT_WINDOW, bucket_of(1_700_000_000 + 7_200));
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn insufficient_baseline_yields_no_verdict() {
        let cur = snap("agt-1", 1_700_000_000, 0.30, 0.30, 100.0);
        let candidates = vec![snap("agt-1", 1_699_000_000, 0.10, 0.10, 50.0)];
        let rep = compute_report(&cur, &candidates);
        assert_eq!(rep.verdict, "insufficient_baseline");
        assert!(rep.alerts.is_empty(), "基线不足不得告警");
        assert!(rep.verdict_reason.contains("历史快照仅 1 份"));
    }

    #[test]
    fn insufficient_current_events_yields_no_verdict() {
        let mut cur = snap("agt-1", 1_700_000_000, 0.30, 0.30, 100.0);
        cur.events = 5;
        let candidates: Vec<ProfileSnapshot> = (0..4)
            .map(|i| snap("agt-1", 1_699_000_000 - i * 3600, 0.10, 0.10, 50.0))
            .collect();
        let rep = compute_report(&cur, &candidates);
        assert_eq!(rep.verdict, "insufficient_data");
        assert!(rep.alerts.is_empty(), "样本不足不得告警");
    }

    #[test]
    fn degraded_metric_produces_alert() {
        let cur = snap("agt-1", 1_700_000_000, 0.40, 0.30, 100.0);
        let candidates: Vec<ProfileSnapshot> = (0..4)
            .map(|i| snap("agt-1", 1_699_000_000 - i * 3600, 0.10, 0.30, 100.0))
            .collect();
        let rep = compute_report(&cur, &candidates);
        assert_eq!(rep.verdict, "degraded");
        assert_eq!(rep.alerts.len(), 1);
        let alert = &rep.alerts[0];
        assert_eq!(alert.metric, "wasted_ratio");
        assert_eq!(alert.severity, "critical");
        assert!(alert.evidence.contains("4.00x"));
        assert!(!alert.prescription.is_empty());
    }

    #[test]
    fn small_relative_change_below_abs_gate_is_noise() {
        // 相对变化 2 倍，但绝对变化 0.005 < 0.02 → 不判劣化
        let cur = snap("agt-1", 1_700_000_000, 0.025, 0.30, 100.0);
        let candidates: Vec<ProfileSnapshot> = (0..4)
            .map(|i| snap("agt-1", 1_699_000_000 - i * 3600, 0.01, 0.30, 100.0))
            .collect();
        let rep = compute_report(&cur, &candidates);
        assert_ne!(rep.verdict, "degraded");
        assert!(rep.alerts.is_empty());
    }

    #[test]
    fn higher_is_better_metric_degrades_on_drop() {
        let mut base = snap("agt-1", 1_699_000_000, 0.10, 0.10, 50.0);
        base.body_dependence = 0.40;
        let mut cur = snap("agt-1", 1_700_000_000, 0.10, 0.10, 50.0);
        cur.body_dependence = 0.10;
        let candidates = vec![base.clone(), base.clone(), base.clone()];
        let rep = compute_report(&cur, &candidates);
        assert_eq!(rep.verdict, "degraded");
        assert_eq!(rep.alerts[0].metric, "body_dependence");
    }

    #[test]
    fn stable_profile_yields_stable_verdict() {
        let cur = snap("agt-1", 1_700_000_000, 0.10, 0.10, 50.0);
        let candidates: Vec<ProfileSnapshot> = (0..4)
            .map(|i| snap("agt-1", 1_699_000_000 - i * 3600, 0.10, 0.10, 50.0))
            .collect();
        let rep = compute_report(&cur, &candidates);
        assert_eq!(rep.verdict, "stable");
        assert!(rep.alerts.is_empty());
    }

    #[test]
    fn baseline_is_median_not_best() {
        // 候选：0.1 / 0.2 / 0.9 → 中位数 0.2（不是最好的 0.1）
        let cur = snap("agt-1", 1_700_000_000, 0.30, 0.30, 100.0);
        let candidates = vec![
            snap("agt-1", 1_699_000_000, 0.10, 0.30, 50.0),
            snap("agt-1", 1_699_000_100, 0.20, 0.30, 50.0),
            snap("agt-1", 1_699_000_200, 0.90, 0.30, 50.0),
        ];
        let rep = compute_report(&cur, &candidates);
        let base = rep.baseline.expect("baseline");
        assert_eq!(base.wasted_ratio, 0.20);
    }

    #[test]
    fn ledger_round_trips_and_keeps_latest_per_id() {
        let dir = std::env::temp_dir().join("agent-body-phase93-ledger-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("snapshots.jsonl");
        let s1 = snap("agt-1", 1_700_000_000, 0.10, 0.10, 50.0);
        assert!(append_snapshot_at(&path, &s1));
        let mut s2 = s1.clone();
        s2.wasted_ratio = 0.25;
        assert!(append_snapshot_at(&path, &s2));
        let loaded = load_snapshots_at(&path);
        assert_eq!(loaded.len(), 1, "同一 snapshot_id 只保留最新一条");
        assert_eq!(loaded[0].wasted_ratio, 0.25);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn candidates_are_scoped_by_agent_window_and_age() {
        let now = 1_700_000_000i64;
        let mut old = snap("agt-1", now - BASELINE_LOOKBACK_SECS - 7200, 0.1, 0.1, 50.0);
        old.snapshot_id = "old-1".to_string();
        let mut other_window = snap("agt-1", now - 3600, 0.1, 0.1, 50.0);
        other_window.snapshot_id = "other-window".to_string();
        other_window.window = "7d".to_string();
        let all = vec![
            snap("agt-1", now - 3600, 0.1, 0.1, 50.0),
            snap("agt-2", now - 3600, 0.1, 0.1, 50.0),
            old,
            other_window,
        ];
        let scoped = load_candidates_from(&all, "agt-1", now, "");
        assert_eq!(scoped.len(), 1, "只应保留同 Agent、同口径、回溯窗内的快照");
        assert_eq!(scoped[0].agent_id, "agt-1");
        // 全量口径只取 all 作用域快照——绝不与其他 Agent 的快照混合（否则不同口径）
        let global = load_candidates_from(&all, "all", now, "");
        assert!(global.is_empty(), "all 口径不得混入各 Agent 的快照");
        let mut all_scope = snap("all", now - 3600, 0.1, 0.1, 50.0);
        all_scope.snapshot_id = "all-1".to_string();
        let mut with_all = all.clone();
        with_all.push(all_scope);
        let global2 = load_candidates_from(&with_all, "all", now, "");
        assert_eq!(global2.len(), 1, "all 口径只取全量作用域快照");
    }

    #[test]
    fn alert_render_and_fingerprint_are_stable() {
        let alert = ProfileAlert {
            alert_id: "alert-1".to_string(),
            agent_id: "agt-1".to_string(),
            metric: "wasted_ratio".to_string(),
            severity: "warn".to_string(),
            title: "画像劣化：浪费调用占比".to_string(),
            evidence: "浪费调用占比 当前 30.0%（基线 10.0%，3.00x）".to_string(),
            prescription: "先检索后读".to_string(),
        };
        let line = render_alert_line(&alert);
        assert!(line.contains("画像劣化"));
        assert!(line.contains("3.00x"));
        let fp = alerts_fingerprint(std::slice::from_ref(&alert));
        assert_eq!(fp.len(), 64);
        assert_eq!(alerts_fingerprint(&[]), "");
    }
}
