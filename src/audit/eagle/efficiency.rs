//! Phase 90: Agent 效能画像与浪费点归因（Eagle Efficiency Profile）
//!
//! 灵感来自 PostgreSQL `pg_stat_statements`（把开销归因到**具体动作指纹**）与
//! Oracle AWR / perfinsight（基线对比与偏差诊断）。但本模块比数据库多一层：
//! **浪费点必须带处置处方**——因为 agent-body 的终局不是"给人看报表"，
//! 而是**让 Agent 自己少花 token、少绕路、不爆上下文**。
//!
//! ## 口径纪律（重要）
//! 项目里存在多套 token 计量口径，**禁止跨口径相加**：
//! - `audited_*`：审计事件口径（Phase 90 起写入侧记录真实输出字节与 token 估算）
//! - `ledger_*`：有效性账本口径（`effectiveness_ledger`，baseline 为规则假设值）
//!   两者量纲不同，本模块分列并在 `basis_note` 中显式标注。
//!
//! ## 边界
//! - 只读聚合：不自动改配置、不写记忆、不阻断任何动作
//! - 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::storage::models::{AuditEventRecord, EffectivenessSummary};

/// Phase 90: 单次输出超过该字节数视为「大输出」（对标 Eagle R5 的 16KB 阈值）
const LARGE_OUTPUT_BYTES: u64 = 16 * 1024;
/// Phase 90: 动作指纹耗时判定阈值（毫秒）
const SLOW_FINGERPRINT_MS: f64 = 5_000.0;
/// Phase 90: 本体依赖度健康线（低于该值视为"裸奔倾向"）
const HEALTHY_BODY_DEPENDENCE: f64 = 0.15;
/// Phase 90: 重复调用判定时间窗（秒）——同一目标在该窗口内被再次发起才算浪费
const REPEAT_WINDOW_SECS: i64 = 300;

/// Phase 90: 事件作用域
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Agent 发起的动作（工具调用、前置守卫、召回、LLM 轮次）
    Action,
    /// 执行回声（后置守卫等对同一动作的完成回执）
    Echo,
    /// 本体自身 / 外围行为（CLI、Web、守护巡检、治理任务等）
    System,
}

impl Scope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Action => "action",
            Self::Echo => "echo",
            Self::System => "system",
        }
    }
}

/// Phase 90: 事件作用域判定
///
/// 关键口径：**本体自身的巡检/治理/CLI 心跳不是 Agent 的浪费**，必须排除，
/// 否则会产出"守护进程周期性调用被当成重复劳动"的噪音洞察。
pub fn scope_of(category: &str) -> Scope {
    match category {
        "tool_call" | "mcp_call" | "hook_pre_guard" | "hook_pre_token_guard" | "memory_recall"
        | "llm_turn" | "llm" | "planner_turn" | "skill_read" | "checkpoint" => Scope::Action,
        "hook_post_exec" | "hook_post_recovery" => Scope::Echo,
        _ => Scope::System,
    }
}

// ─────────────────────────── 对外数据结构 ────────────────────────────

/// Phase 90: 动作指纹（`pg_stat_statements` 风格）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionFingerprint {
    /// 指纹键：`category:action`
    pub fingerprint: String,
    /// 事件类别
    pub category: String,
    /// 动作 / 工具名
    pub action: String,
    /// 作用域：`action`（Agent 发起） / `echo`（执行回声） / `system`（本体自身）
    pub scope: String,
    /// 调用次数
    pub calls: u64,
    /// 失败/阻断次数
    pub errors: u64,
    /// 涉及会话数
    pub sessions: u64,
    /// 涉及 Agent（去重排序）
    pub agents: Vec<String>,
    /// 累计耗时（毫秒）
    pub total_time_ms: f64,
    /// P95 耗时（毫秒）
    pub p95_time_ms: f64,
    /// 累计输出字节
    pub total_out_bytes: u64,
    /// 累计 token 估算
    pub total_est_tokens: u64,
    /// 重复调用次数（同一会话同一目标在时间窗内被再次调用）
    pub repeat_calls: u64,
    /// 重复部分造成的 token 浪费估算
    pub waste_tokens: u64,
}

/// Phase 90: Token 账（分层口径，禁止跨口径累加）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenLedger {
    /// 口径说明（前端与 Agent 必须据此解读）
    pub basis_note: String,
    /// 审计事件口径：本体工具调用输出字节合计
    pub audited_out_bytes: u64,
    /// 审计事件口径：token 估算合计（写入侧统一估算器）
    pub audited_est_tokens: u64,
    /// 有效性账本口径：规则假设的裸奔基线 token
    pub ledger_baseline_tokens: i64,
    /// 有效性账本口径：本体实际输出 token
    pub ledger_body_tokens: i64,
    /// 有效性账本口径：本体节省 token（可为负）
    pub ledger_saved_tokens: i64,
    /// 参与记账的调用次数
    pub ledger_calls: u64,
}

/// Phase 90: 任务 Loop 画像
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoopProfile {
    /// 涉及会话数
    pub sessions: u64,
    /// 事件总数
    pub events: u64,
    /// 本体工具调用数
    pub body_calls: u64,
    /// Hook 事件数
    pub hook_calls: u64,
    /// CLI 命令调用数
    pub cli_calls: u64,
    /// LLM 轮次数（审计链有写时才有值）
    pub llm_turns: u64,
    /// 不同动作指纹数
    pub distinct_actions: u64,
    /// 动作重复率（1 - 去重动作数 / 事件数）
    pub repeat_ratio: f64,
    /// 失败调用数
    pub failed_calls: u64,
    /// 失败后重试次数（同一会话同一目标）
    pub retry_after_failure: u64,
    /// 本体依赖度（本体调用 / 事件数）
    pub body_dependence: f64,
    /// 浪费调用数（重复 + 失败重试）
    pub wasted_calls: u64,
    /// 浪费调用占比
    pub wasted_ratio: f64,
}

/// Phase 90: Context 质量画像
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextQuality {
    /// 记忆召回次数
    pub recall_calls: u64,
    /// 召回命中条目合计
    pub recall_hits: u64,
    /// 零命中召回次数
    pub zero_hit_calls: u64,
    /// 零命中率
    pub zero_hit_rate: f64,
    /// 大输出调用次数（单次 ≥16KB）
    pub large_output_calls: u64,
    /// 大输出 token 估算合计
    pub large_output_tokens: u64,
    /// 单次最大输出字节
    pub peak_output_bytes: u64,
    /// 已蒸馏的输出次数
    pub distilled_calls: u64,
}

/// Phase 90: 本体工具用量条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUsage {
    /// 工具名
    pub tool: String,
    /// 调用次数
    pub calls: u64,
    /// 失败次数
    pub errors: u64,
    /// token 估算合计
    pub est_tokens: u64,
}

/// Phase 90: 本体依赖画像
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BodyDependence {
    /// 本体调用数
    pub body_calls: u64,
    /// 总调用数
    pub total_calls: u64,
    /// 本体依赖度
    pub dependence: f64,
    /// 本体工具用量 Top-N
    pub top_body_tools: Vec<ToolUsage>,
    /// 本体累计节省 token（有效性账本口径）
    pub saved_tokens: i64,
    /// 裸奔基线 token（有效性账本口径）
    pub baseline_tokens: i64,
    /// 本体实际输出 token（有效性账本口径）
    pub body_tokens: i64,
    /// 被本体拦截的高危动作数
    pub hazards_intercepted: i64,
    /// 被本体消噪的噪音数
    pub noise_blocked: i64,
}

/// Phase 90: 浪费点（归因 + 证据 + 处方）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WastePoint {
    /// 浪费类型：repeat_call / retry_after_failure / zero_hit_recall / large_output / slow_fingerprint / low_body_dependence
    pub kind: String,
    /// 严重级别：critical / warn / info
    pub severity: String,
    /// 归因目标（指纹 / 目标 / Agent）
    pub target: String,
    /// 带数字的证据
    pub evidence: String,
    /// 浪费的 token 估算
    pub waste_tokens: u64,
    /// 浪费的调用次数
    pub wasted_calls: u64,
    /// 处置处方
    pub prescription: String,
}

/// Phase 90: Agent 效能画像
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EfficiencyProfile {
    /// Agent ID（`legacy` 表示未归属历史数据）
    pub agent_id: String,
    /// 统计窗口
    pub window: String,
    /// 生成时间（ISO 8601）
    pub generated_at: String,
    /// 纳入统计的 Agent 动作事件总数
    pub total_events: u64,
    /// 被排除的本体自身/外围事件数（守护巡检、CLI、Web、治理任务等）
    pub system_events: u64,
    /// 当前活跃会话摘要（`v$session` 对标）
    pub active_sessions: Vec<crate::audit::eagle::active_sessions::ActiveSessionBrief>,
    /// Token 账
    pub token: TokenLedger,
    /// 任务 Loop 画像
    pub loop_profile: LoopProfile,
    /// Context 质量画像
    pub context: ContextQuality,
    /// 本体依赖画像
    pub body: BodyDependence,
    /// 动作指纹 Top-N（按 token 消耗降序）
    pub fingerprints: Vec<ActionFingerprint>,
    /// 浪费点 Top-N（按浪费 token 降序）
    pub waste_points: Vec<WastePoint>,
    /// 可执行处方汇总（去重）
    pub prescriptions: Vec<String>,
    /// Phase 91: 会话级处方（可回灌给 Agent 的行动指令）
    pub remedies: Vec<crate::audit::eagle::remedy::SessionRemedy>,
    /// Phase 92: 处方疗效记录（处方是否真的让浪费下降）
    pub effects: Vec<crate::audit::eagle::effect::RemedyEffect>,
    /// Phase 92: 疗效汇总
    pub effect_summary: crate::audit::eagle::effect::EffectSummary,
    /// Phase 93: 画像基线偏差报告（当前画像 vs 历史快照中位数基线）
    #[serde(default)]
    pub baseline: Option<crate::audit::eagle::snapshot::BaselineReport>,
    /// Phase 94: 处方归因结论（DiD 净贡献，处理组 vs 未受处方对照组）
    #[serde(default)]
    pub attributions: Vec<crate::audit::eagle::attribution::AttributionResult>,
    /// Phase 94: 归因汇总
    #[serde(default)]
    pub attribution_summary: crate::audit::eagle::attribution::AttributionSummary,
}

// ─────────────────────────── 核心聚合 ────────────────────────────────

/// Phase 90: 构建 Agent 效能画像
///
/// - `events`：窗口内的审计事件（`IN_AGENT` 域）
/// - `ledger`：有效性账本汇总（可为 None）
/// - `agent_id`：按 Agent 过滤（None 表示全部）
/// - `window`：统计窗口标识
/// - `top_n`：指纹 / 浪费点返回条数
pub fn build_efficiency_profile(
    events: &[AuditEventRecord],
    ledger: Option<&EffectivenessSummary>,
    agent_id: Option<&str>,
    window: &str,
    top_n: usize,
) -> EfficiencyProfile {
    let top_n = top_n.clamp(1, 100);
    let filtered: Vec<&AuditEventRecord> = events
        .iter()
        .filter(|ev| {
            agent_id
                .map(|a| normalize_agent(ev.actor_id.as_str()) == a)
                .unwrap_or(true)
        })
        .collect();

    let profile_agent = agent_id
        .map(|a| a.to_string())
        .unwrap_or_else(|| "all".to_string());

    // ── 动作指纹聚合（仅 Agent 动作与执行回声；本体自身行为不进入 loop 分析）──
    struct FpAcc {
        category: String,
        action: String,
        scope: String,
        calls: u64,
        errors: u64,
        sessions: std::collections::BTreeSet<String>,
        agents: std::collections::BTreeSet<String>,
        latencies_us: Vec<i64>,
        total_out_bytes: u64,
        total_est_tokens: u64,
    }
    let mut fp_map: BTreeMap<String, FpAcc> = BTreeMap::new();
    // (session, fingerprint|target) → 该目标的动作时间线（用于时间窗去重）
    let mut target_map: HashMap<(String, String), Vec<i64>> = HashMap::new();
    let mut failed_targets: HashSet<(String, String)> = HashSet::new();

    let mut body_calls = 0u64;
    let mut hook_calls = 0u64;
    let mut cli_calls = 0u64;
    let mut llm_turns = 0u64;
    let mut failed_calls = 0u64;
    let mut action_events = 0u64;
    let mut system_events = 0u64;
    let mut sessions: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    let mut audited_out_bytes = 0u64;
    let mut audited_est_tokens = 0u64;
    let mut recall_calls = 0u64;
    let mut recall_hits = 0u64;
    let mut zero_hit_calls = 0u64;
    let mut large_output_calls = 0u64;
    let mut large_output_tokens = 0u64;
    let mut peak_output_bytes = 0u64;
    let mut distilled_calls = 0u64;

    for ev in &filtered {
        let category = ev.category.clone();
        let action = ev.action.clone();
        let scope = scope_of(&category);
        let is_err = ev.outcome == "failed" || ev.outcome == "blocked";
        let ts = event_ts(&ev.created_at).unwrap_or(0);

        if scope == Scope::System {
            system_events += 1;
            continue;
        }
        action_events += 1;
        if is_err {
            failed_calls += 1;
        }
        if !ev.session_id.is_empty() {
            sessions.insert(ev.session_id.clone());
        }

        let out_bytes = ev
            .before_after_delta
            .get("out_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let est_tokens = ev
            .before_after_delta
            .get("est_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        audited_out_bytes += out_bytes;
        audited_est_tokens += est_tokens;
        if out_bytes > peak_output_bytes {
            peak_output_bytes = out_bytes;
        }
        if out_bytes >= LARGE_OUTPUT_BYTES {
            large_output_calls += 1;
            large_output_tokens += est_tokens.max(out_bytes / 4);
        }
        if ev
            .before_after_delta
            .get("distilled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            distilled_calls += 1;
        }

        if scope == Scope::Action {
            if is_body_tool_call(&category) {
                body_calls += 1;
            }
            if is_hook_category(&category) {
                hook_calls += 1;
            }
            if category == "cli_command" {
                cli_calls += 1;
            }
            if is_llm_category(&category) {
                llm_turns += 1;
            }
            if is_recall_event(&category, &action) {
                recall_calls += 1;
                let hits = ev
                    .before_after_delta
                    .get("hits")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                recall_hits += hits;
                if hits == 0 {
                    zero_hit_calls += 1;
                }
            }
        }

        // 指纹累计
        let fingerprint = format!("{}:{}", category, action);
        let entry = fp_map.entry(fingerprint.clone()).or_insert_with(|| FpAcc {
            category: category.clone(),
            action: action.clone(),
            scope: scope.as_str().to_string(),
            calls: 0,
            errors: 0,
            sessions: std::collections::BTreeSet::new(),
            agents: std::collections::BTreeSet::new(),
            latencies_us: Vec::new(),
            total_out_bytes: 0,
            total_est_tokens: 0,
        });
        entry.calls += 1;
        if is_err {
            entry.errors += 1;
        }
        entry.sessions.insert(ev.session_id.clone());
        entry.agents.insert(normalize_agent(ev.actor_id.as_str()));
        entry.latencies_us.push(ev.elapsed_us.max(0));
        entry.total_out_bytes += out_bytes;
        entry.total_est_tokens += est_tokens;

        // 目标级动作时间线（仅发起侧，用于时间窗内的重复判定）
        if scope == Scope::Action && !ev.target_id.is_empty() {
            let key = (ev.session_id.clone(), format!("{}|{}", fingerprint, ev.target_id));
            target_map.entry(key.clone()).or_default().push(ts);
            if is_err {
                failed_targets.insert(key);
            }
        }
    }

    // 重复调用：同一会话同一目标，在 REPEAT_WINDOW_SECS 内被再次发起才算浪费
    let mut repeat_calls: u64 = 0;
    let mut retry_after_failure: u64 = 0;
    let mut repeat_by_fp: HashMap<String, u64> = HashMap::new();
    for (key, ts_list) in &target_map {
        if ts_list.len() < 2 {
            continue;
        }
        let mut sorted_ts = ts_list.clone();
        sorted_ts.sort_unstable();
        let mut rapid = 0u64;
        for pair in sorted_ts.windows(2) {
            let gap = pair[1] - pair[0];
            if (0..=REPEAT_WINDOW_SECS).contains(&gap) {
                rapid += 1;
            }
        }
        if rapid == 0 {
            continue;
        }
        repeat_calls += rapid;
        let fp = key.1.split('|').next().unwrap_or("unknown").to_string();
        *repeat_by_fp.entry(fp).or_insert(0) += rapid;
        if failed_targets.contains(key) {
            retry_after_failure += rapid;
        }
    }

    let distinct_actions = fp_map.len() as u64;
    let mut fingerprints: Vec<ActionFingerprint> = fp_map
        .into_iter()
        .map(|(key, acc)| {
            let mut lat = acc.latencies_us.clone();
            lat.sort_unstable();
            let p95 = percentile(&lat, 0.95);
            let total_time_ms =
                round2(acc.latencies_us.iter().map(|v| *v as f64).sum::<f64>() / 1000.0);
            let avg_tokens = if acc.calls > 0 {
                acc.total_est_tokens / acc.calls
            } else {
                0
            };
            let repeat = repeat_by_fp.get(&key).copied().unwrap_or(0);
            let waste_tokens = repeat.saturating_mul(avg_tokens);
            ActionFingerprint {
                fingerprint: key,
                category: acc.category,
                action: acc.action,
                scope: acc.scope,
                calls: acc.calls,
                errors: acc.errors,
                sessions: acc.sessions.len() as u64,
                agents: acc.agents.into_iter().collect(),
                total_time_ms,
                p95_time_ms: p95,
                total_out_bytes: acc.total_out_bytes,
                total_est_tokens: acc.total_est_tokens,
                repeat_calls: repeat,
                waste_tokens,
            }
        })
        .collect();

    // 排序：token 消耗降序 → 调用次数降序 → 耗时降序
    // （无 token 计量时退化为「谁被调用得最多」，对标 pg_stat_statements 的 calls 维度）
    fingerprints.sort_by(|a, b| {
        b.total_est_tokens
            .cmp(&a.total_est_tokens)
            .then_with(|| b.calls.cmp(&a.calls))
            .then_with(|| b.total_time_ms.partial_cmp(&a.total_time_ms).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.fingerprint.cmp(&b.fingerprint))
    });
    fingerprints.truncate(top_n);

    let total_events = action_events;
    let repeat_ratio = if action_events > 0 {
        round2(repeat_calls as f64 / action_events as f64)
    } else {
        0.0
    };
    let wasted_calls = repeat_calls + retry_after_failure;
    let body_dependence = if action_events > 0 {
        round2(body_calls as f64 / action_events as f64)
    } else {
        0.0
    };
    let zero_hit_rate = if recall_calls > 0 {
        round2(zero_hit_calls as f64 / recall_calls as f64)
    } else {
        0.0
    };

    let loop_profile = LoopProfile {
        sessions: sessions.len() as u64,
        events: total_events,
        body_calls,
        hook_calls,
        cli_calls,
        llm_turns,
        distinct_actions,
        repeat_ratio,
        failed_calls,
        retry_after_failure,
        body_dependence,
        wasted_calls,
        wasted_ratio: if action_events > 0 {
            round2(wasted_calls as f64 / action_events as f64)
        } else {
            0.0
        },
    };

    let context = ContextQuality {
        recall_calls,
        recall_hits,
        zero_hit_calls,
        zero_hit_rate,
        large_output_calls,
        large_output_tokens,
        peak_output_bytes,
        distilled_calls,
    };

    // 本体依赖
    let mut body_tools: Vec<ToolUsage> = fingerprints
        .iter()
        .filter(|f| is_body_tool_call(&f.category))
        .map(|f| ToolUsage {
            tool: f.action.clone(),
            calls: f.calls,
            errors: f.errors,
            est_tokens: f.total_est_tokens,
        })
        .collect();
    body_tools.sort_by(|a, b| b.calls.cmp(&a.calls));
    body_tools.truncate(top_n);

    let body = BodyDependence {
        body_calls,
        total_calls: action_events,
        dependence: body_dependence,
        top_body_tools: body_tools,
        saved_tokens: ledger.map(|l| l.total_tokens_saved).unwrap_or(0),
        baseline_tokens: ledger.map(|l| l.total_baseline_tokens).unwrap_or(0),
        body_tokens: ledger.map(|l| l.total_body_tokens).unwrap_or(0),
        hazards_intercepted: ledger.map(|l| l.total_hazards_intercepted).unwrap_or(0),
        noise_blocked: ledger.map(|l| l.total_noise_blocked).unwrap_or(0),
    };

    let token = TokenLedger {
        basis_note: "audited_* 为审计事件口径（真实输出字节/统一估算器）；ledger_* 为有效性账本口径（baseline 为规则假设值）；两者量纲不同，禁止相加".to_string(),
        audited_out_bytes,
        audited_est_tokens,
        ledger_baseline_tokens: ledger.map(|l| l.total_baseline_tokens).unwrap_or(0),
        ledger_body_tokens: ledger.map(|l| l.total_body_tokens).unwrap_or(0),
        ledger_saved_tokens: ledger.map(|l| l.total_tokens_saved).unwrap_or(0),
        ledger_calls: ledger.map(|l| l.total_events as u64).unwrap_or(0),
    };

    // ── 浪费点归因 ──
    let mut waste_points: Vec<WastePoint> = Vec::new();

    // W1 重复调用（仅发起侧、且时间窗内的真重复）
    for f in fingerprints
        .iter()
        .filter(|f| f.repeat_calls > 0 && f.scope == Scope::Action.as_str())
    {
        let repeat_pct = if f.calls > 0 {
            (f.repeat_calls as f64 * 100.0 / f.calls as f64).round()
        } else {
            0.0
        };
        waste_points.push(WastePoint {
            kind: "repeat_call".to_string(),
            severity: if f.repeat_calls >= 3 { "critical" } else { "warn" }.to_string(),
            target: f.fingerprint.clone(),
            evidence: format!(
                "动作 {} 在 {}s 窗口内被重复发起 {} 次（占该动作调用 {}%，累计 token 估算 {}，重复浪费约 {}）",
                f.fingerprint,
                REPEAT_WINDOW_SECS,
                f.repeat_calls,
                repeat_pct,
                f.total_est_tokens,
                f.waste_tokens
            ),
            waste_tokens: f.waste_tokens,
            wasted_calls: f.repeat_calls,
            prescription: "同一目标重复进入上下文是纯浪费：改用本体索引检索（body_asset_search）或按行切片读取，避免重复载入".to_string(),
        });
    }

    // W2 失败后重试
    if retry_after_failure > 0 {
        waste_points.push(WastePoint {
            kind: "retry_after_failure".to_string(),
            severity: "critical".to_string(),
            target: profile_agent.clone(),
            evidence: format!(
                "{} 次调用在失败后被原样重试（窗口内失败 {} 次）",
                retry_after_failure, failed_calls
            ),
            waste_tokens: 0,
            wasted_calls: retry_after_failure,
            prescription: "先定位失败根因（参数/依赖/端口）再重试；可依赖本体的乐观直通与 AOPCC 自愈处方避免二次碰壁".to_string(),
        });
    }

    // W3 记忆召回零命中
    if zero_hit_calls >= 2 {
        waste_points.push(WastePoint {
            kind: "zero_hit_recall".to_string(),
            severity: "warn".to_string(),
            target: "body_memory_search".to_string(),
            evidence: format!(
                "{} / {} 次记忆召回零命中（命中率 {:.0}%）",
                zero_hit_calls, recall_calls, (1.0 - zero_hit_rate) * 100.0
            ),
            waste_tokens: 0,
            wasted_calls: zero_hit_calls,
            prescription: "召回为空时不要重复同义检索：改用 Live 文件搜索或资产检索；或先把经验写入记忆再召回".to_string(),
        });
    }

    // W4 大输出挤占上下文
    if large_output_calls > 0 {
        waste_points.push(WastePoint {
            kind: "large_output".to_string(),
            severity: "warn".to_string(),
            target: "large_tool_output".to_string(),
            evidence: format!(
                "{} 次工具输出超过 {}KB（合计 token 估算 {}，已蒸馏 {} 次）",
                large_output_calls,
                LARGE_OUTPUT_BYTES / 1024,
                large_output_tokens,
                distilled_calls
            ),
            waste_tokens: large_output_tokens,
            wasted_calls: large_output_calls,
            prescription: "对大输出启用 distill 蒸馏或按行切片读取，避免整份进入上下文".to_string(),
        });
    }

    // W5 慢动作指纹
    for f in fingerprints
        .iter()
        .filter(|f| f.p95_time_ms >= SLOW_FINGERPRINT_MS && f.scope == Scope::Action.as_str())
        .take(3)
    {
        waste_points.push(WastePoint {
            kind: "slow_fingerprint".to_string(),
            severity: "warn".to_string(),
            target: f.fingerprint.clone(),
            evidence: format!(
                "动作 {} P95 耗时 {:.0}ms（累计 {:.0}ms，调用 {} 次）",
                f.fingerprint, f.p95_time_ms, f.total_time_ms, f.calls
            ),
            waste_tokens: 0,
            wasted_calls: f.calls,
            prescription: "下钻该动作的慢查询明细（pg_stat_statements 风格），优先优化最慢路径".to_string(),
        });
    }

    // W6 本体依赖过低（裸奔倾向）—— 仅在有足够 Agent 动作样本时判定
    if action_events >= 20 && body_dependence < HEALTHY_BODY_DEPENDENCE {
        waste_points.push(WastePoint {
            kind: "low_body_dependence".to_string(),
            severity: "info".to_string(),
            target: profile_agent.clone(),
            evidence: format!(
                "本体调用仅占 Agent 动作的 {:.1}%（{} / {}），低于健康线 {:.0}%",
                body_dependence * 100.0,
                body_calls,
                action_events,
                HEALTHY_BODY_DEPENDENCE * 100.0
            ),
            waste_tokens: 0,
            wasted_calls: 0,
            prescription: "检索/记忆/事实类动作优先走本体（body_asset_search / body_memory_search），既省 token 又能拿到可复用资产".to_string(),
        });
    }

    waste_points.sort_by(|a, b| {
        b.waste_tokens
            .cmp(&a.waste_tokens)
            .then_with(|| b.wasted_calls.cmp(&a.wasted_calls))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    waste_points.truncate(top_n);

    let mut prescriptions: Vec<String> = Vec::new();
    for w in &waste_points {
        if !prescriptions.contains(&w.prescription) {
            prescriptions.push(w.prescription.clone());
        }
    }

    // ── 活跃会话摘要（v$session 对标：仅统计仍有动作的会话）──
    let now_secs = chrono::Utc::now().timestamp();
    let mut active_sessions =
        crate::audit::eagle::active_sessions::build_active_session_briefs(&filtered, now_secs);
    active_sessions.truncate(top_n.clamp(10, 50));

    // ── Phase 91: 会话级处方（把浪费结论转成 Agent 可执行指令）──
    let remedies = crate::audit::eagle::remedy::build_session_remedies(&filtered, top_n);

    // ── Phase 92: 疗效判定（只读就地重算，不写账本）──
    let (effects, effect_summary) = compute_effects(&filtered);

    // ── Phase 94: 归因（DiD 处理组 vs 未受处方对照组，只读）──
    let (attributions, attribution_summary) =
        crate::audit::eagle::attribution::compute_attributions(&filtered, &effects, now_secs);

    EfficiencyProfile {
        agent_id: profile_agent,
        window: window.to_string(),
        generated_at: chrono::Utc::now().to_rfc3339(),
        total_events: action_events,
        system_events,
        active_sessions,
        token,
        loop_profile,
        context,
        body,
        fingerprints,
        waste_points,
        prescriptions,
        remedies,
        effects,
        effect_summary,
        baseline: None,
        attributions,
        attribution_summary,
    }
}

/// Phase 92: 依据疗效账本 + 当前窗口事件，就地重算处方疗效
///
/// 只读：不写账本。账本里的 `pending` 记录在事件窗口走满后自动得出判定。
fn compute_effects(
    filtered: &[&AuditEventRecord],
) -> (
    Vec<crate::audit::eagle::effect::RemedyEffect>,
    crate::audit::eagle::effect::EffectSummary,
) {
    use crate::audit::eagle::effect;

    let mut by_session: std::collections::BTreeMap<String, Vec<&AuditEventRecord>> =
        std::collections::BTreeMap::new();
    for ev in filtered {
        if ev.session_id.is_empty() {
            continue;
        }
        by_session.entry(ev.session_id.clone()).or_default().push(ev);
    }

    let mut effects = effect::load_effects();
    let now_ts = chrono::Utc::now().timestamp();
    for eff in effects.iter_mut() {
        if eff.verdict != "pending" {
            continue;
        }
        let Some(evs) = by_session.get(&eff.conv_id) else {
            continue;
        };
        *eff = effect::measure_effect_refs(evs, eff, now_ts);
    }
    effect::sort_effects(&mut effects);
    let summary = effect::summarize(&effects);
    (effects, summary)
}


// ─────────────────────────── 辅助函数 ────────────────────────────────

/// Phase 90: 从存储构建效能画像（读审计事件 + 读有效性账本）
///
/// - `storage`：存储提供者
/// - `agent_id`：按 Agent 过滤（None 表示全部）
/// - `window`：统计窗口（`24h` / `7d` / `30d` / `all` / `Ns`）
/// - `top_n`：指纹 / 浪费点返回条数
pub fn build_efficiency_profile_from_storage(
    storage: &dyn crate::storage::spi::StorageProvider,
    agent_id: Option<&str>,
    window: &str,
    top_n: usize,
) -> Result<EfficiencyProfile, String> {
    use crate::storage::models::AuditQueryFilter;

    let rows = storage
        .query_audit_events(&AuditQueryFilter {
            domain: Some("IN_AGENT".to_string()),
            window: Some(window.to_string()),
            limit: 20_000,
            ..Default::default()
        })
        .map_err(|e| format!("查询审计事件失败: {}", e))?;

    // 底层 provider 仅对 24h/7d/30d/all 下推窗口，`Ns` 形态需在此二次过滤
    let cutoff = window
        .parse::<u64>()
        .ok()
        .or(match window {
            "24h" => Some(86_400),
            "7d" => Some(604_800),
            "30d" => Some(2_592_000),
            _ => None,
        })
        .map(|secs| chrono::Utc::now().timestamp() - secs as i64);

    let events: Vec<AuditEventRecord> = rows
        .into_iter()
        .filter(|ev| match cutoff {
            Some(cut) => event_ts(&ev.created_at).map(|ts| ts >= cut).unwrap_or(true),
            None => true,
        })
        .collect();

    let ledger = storage
        .query_effectiveness_ledger(window, None, 500)
        .ok();

    let mut profile = build_efficiency_profile(
        &events,
        ledger.as_ref(),
        agent_id,
        window,
        top_n,
    );

    // Phase 93: 画像基线偏差（固定 24h 口径，与请求窗口解耦，保证同口径可比）
    let now_ts = chrono::Utc::now().timestamp();
    profile.baseline =
        crate::audit::eagle::snapshot::analyze_from_storage(storage, agent_id, now_ts);

    Ok(profile)
}

/// 解析 ISO 8601 时间戳为 Unix 秒
pub(crate) fn event_ts(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|d| d.timestamp())
}

pub(crate) fn normalize_agent(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() || t == "agent" || t == "unknown" || t == "anonymous" {
        "legacy".to_string()
    } else {
        t.to_string()
    }
}

/// Phase 90: 本体工具调用判定（与 `web::sessions` 口径一致）
fn is_body_tool_call(category: &str) -> bool {
    category == "tool_call" || category == "mcp_call"
}

/// Phase 90: Hook 事件判定
fn is_hook_category(category: &str) -> bool {
    category == "hook" || category.starts_with("hook_")
}

/// Phase 90: LLM 轮次判定
fn is_llm_category(category: &str) -> bool {
    category == "llm_turn" || category == "llm" || category == "planner_turn"
}

/// Phase 90: 记忆召回事件判定
///
/// 只认专用召回记录（`category="memory_recall"`，由 `body_memory_search` 内部写入）。
/// 不按 action 名匹配——否则 MCP 的 `tool_call:body_memory_search` 调用记录会与召回
/// 记录被重复计数（一次召回 = 一条召回记录 + 一条工具调用记录）。
fn is_recall_event(category: &str, _action: &str) -> bool {
    category == "memory_recall"
}

/// 基于已排序样本计算百分位（毫秒）
pub(crate) fn percentile(sorted_us: &[i64], pct: f64) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    if sorted_us.len() == 1 {
        return round2(sorted_us[0].max(0) as f64 / 1000.0);
    }
    let idx = ((sorted_us.len() - 1) as f64 * pct.clamp(0.0, 1.0)).ceil() as usize;
    round2(sorted_us[idx.min(sorted_us.len() - 1)].max(0) as f64 / 1000.0)
}

pub(crate) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

// ─────────────────────────── 单元测试 ────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::AuditEventRecord;

    #[allow(clippy::too_many_arguments)]
    fn ev(
        category: &str,
        action: &str,
        target: &str,
        session: &str,
        agent: &str,
        outcome: &str,
        secs_ago: i64,
        delta: serde_json::Value,
    ) -> AuditEventRecord {
        let ts = (chrono::Utc::now() - chrono::Duration::seconds(secs_ago))
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string();
        AuditEventRecord {
            event_id: format!("evt-{}", uuid::Uuid::new_v4()),
            trace_id: "trace-1".to_string(),
            session_id: session.to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: agent.to_string(),
            source_channel: "mcp".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "tool".to_string(),
            target_id: target.to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: delta,
            elapsed_us: 1_000,
            evidence_sha256: "deadbeef".to_string(),
            created_at: ts,
        }
    }

    #[test]
    fn test_scope_classification() {
        assert_eq!(scope_of("tool_call"), Scope::Action);
        assert_eq!(scope_of("hook_pre_guard"), Scope::Action);
        assert_eq!(scope_of("memory_recall"), Scope::Action);
        assert_eq!(scope_of("hook_post_exec"), Scope::Echo);
        assert_eq!(scope_of("hook_post_recovery"), Scope::Echo);
        assert_eq!(scope_of("cli_command"), Scope::System);
        assert_eq!(scope_of("daemon_cycle"), Scope::System);
        assert_eq!(scope_of("web_api"), Scope::System);
    }

    #[test]
    fn test_system_events_excluded_from_loop_profile() {
        let events = vec![
            ev("tool_call", "body_state", "x", "s1", "agt-1", "success", 1, serde_json::json!({})),
            ev("cli_command", "hooks", "hooks", "cli-live", "agent", "success", 1, serde_json::json!({})),
            ev("daemon_cycle", "cycle", "", "daemon", "agent-body", "success", 1, serde_json::json!({})),
        ];
        let p = build_efficiency_profile(&events, None, None, "24h", 10);
        assert_eq!(p.loop_profile.events, 1, "本体自身事件不应进入 loop 画像");
        assert_eq!(p.system_events, 2);
        assert_eq!(p.loop_profile.body_calls, 1);
    }

    #[test]
    fn test_repeat_detection_respects_time_window() {
        // 同一目标相隔 10s：算重复
        let close = vec![
            ev("hook_pre_guard", "edit_file", "/a.rs", "s1", "agt-1", "success", 100, serde_json::json!({})),
            ev("hook_pre_guard", "edit_file", "/a.rs", "s1", "agt-1", "success", 90, serde_json::json!({})),
        ];
        let p1 = build_efficiency_profile(&close, None, None, "24h", 10);
        assert_eq!(p1.loop_profile.repeat_ratio, 0.5);

        // 同一目标相隔 20 分钟：不算重复（长任务合理回访）
        let far = vec![
            ev("hook_pre_guard", "edit_file", "/a.rs", "s1", "agt-1", "success", 1300, serde_json::json!({})),
            ev("hook_pre_guard", "edit_file", "/a.rs", "s1", "agt-1", "success", 100, serde_json::json!({})),
        ];
        let p2 = build_efficiency_profile(&far, None, None, "24h", 10);
        assert_eq!(p2.loop_profile.repeat_ratio, 0.0);
    }

    #[test]
    fn test_echo_scope_not_counted_as_repeat() {
        // pre/post 回声对不应被判定为重复动作
        let events = vec![
            ev("hook_pre_guard", "read_file", "/a.rs", "s1", "agt-1", "success", 100, serde_json::json!({})),
            ev("hook_post_exec", "read_file", "/a.rs", "s1", "agt-1", "success", 99, serde_json::json!({})),
        ];
        let p = build_efficiency_profile(&events, None, None, "24h", 10);
        assert_eq!(p.loop_profile.repeat_ratio, 0.0, "pre/post 回声不算重复动作");
        assert_eq!(p.fingerprints.len(), 2, "两类作用域都应保留在指纹表中");
    }

    #[test]
    fn test_zero_hit_recall_produces_waste_point() {
        let events = vec![
            ev("memory_recall", "body_memory_search", "q1", "s1", "agt-1", "success", 10, serde_json::json!({"hits": 0})),
            ev("memory_recall", "body_memory_search", "q2", "s1", "agt-1", "success", 9, serde_json::json!({"hits": 0})),
        ];
        let p = build_efficiency_profile(&events, None, None, "24h", 10);
        assert_eq!(p.context.recall_calls, 2);
        assert_eq!(p.context.zero_hit_calls, 2);
        assert!(p.waste_points.iter().any(|w| w.kind == "zero_hit_recall"));
    }

    #[test]
    fn test_token_ledger_uses_audited_and_ledger_bases_separately() {
        let events = vec![
            ev("tool_call", "body_asset_search", "q", "s1", "agt-1", "success", 5,
               serde_json::json!({"out_bytes": 4000, "est_tokens": 1000})),
        ];
        let p = build_efficiency_profile(&events, None, None, "24h", 10);
        assert_eq!(p.token.audited_out_bytes, 4000);
        assert_eq!(p.token.audited_est_tokens, 1000);
        assert_eq!(p.token.ledger_saved_tokens, 0);
        assert!(p.token.basis_note.contains("禁止相加"));
    }

    #[test]
    fn test_low_body_dependence_waste_point_only_with_enough_actions() {
        let mut events = Vec::new();
        for i in 0..25 {
            events.push(ev(
                "hook_pre_guard",
                "read_file",
                &format!("/f{}.rs", i),
                "s1",
                "agt-1",
                "success",
                100 - i as i64,
                serde_json::json!({}),
            ));
        }
        let p = build_efficiency_profile(&events, None, None, "24h", 10);
        assert!(p.waste_points.iter().any(|w| w.kind == "low_body_dependence"));

        // 样本不足时不判定
        let few = vec![events[0].clone()];
        let p2 = build_efficiency_profile(&few, None, None, "24h", 10);
        assert!(!p2.waste_points.iter().any(|w| w.kind == "low_body_dependence"));
    }

    #[test]
    fn test_active_session_briefs_track_latest_action() {
        let events = vec![
            ev("tool_call", "body_state", "x", "s1", "agt-1", "success", 2, serde_json::json!({})),
            ev("tool_call", "body_brief", "y", "s1", "agt-1", "success", 30, serde_json::json!({})),
            // 本体自身的 CLI 会话不应出现在活跃会话里
            ev("cli_command", "hooks", "hooks", "cli-live", "agent", "success", 1, serde_json::json!({})),
        ];
        let p = build_efficiency_profile(&events, None, None, "24h", 10);
        assert_eq!(p.active_sessions.len(), 1, "只应统计 Agent 作用域会话");
        let s = &p.active_sessions[0];
        assert_eq!(s.session_id, "s1");
        assert_eq!(s.current_action, "body_state", "当前动作应为最新一次");
        assert_eq!(s.status, "active");
        assert_eq!(s.event_count, 2);
    }

    #[test]
    fn test_agent_filter_isolates_single_agent() {
        let events = vec![
            ev("tool_call", "body_state", "x", "s1", "agt-1", "success", 5, serde_json::json!({})),
            ev("tool_call", "body_state", "y", "s2", "agt-2", "success", 4, serde_json::json!({})),
        ];
        let p = build_efficiency_profile(&events, None, Some("agt-1"), "24h", 10);
        assert_eq!(p.loop_profile.events, 1);
        assert_eq!(p.agent_id, "agt-1");
    }
}
