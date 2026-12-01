//! Phase 90: Agent 效能画像数据结构、作用域分类与通用指标辅助函数
//!
//! 从 `efficiency.rs` 拆出，保持聚合逻辑与数据契约解耦；所有类型由 `efficiency.rs` 原路径重导出，
//! 外部调用方与 JSON 序列化结构 100% 兼容。

use serde::{Deserialize, Serialize};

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

// ─────────────────────────── 通用辅助函数 ────────────────────────────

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
pub(crate) fn is_body_tool_call(category: &str) -> bool {
    category == "tool_call" || category == "mcp_call"
}

/// Phase 90: Hook 事件判定
pub(crate) fn is_hook_category(category: &str) -> bool {
    category == "hook" || category.starts_with("hook_")
}

/// Phase 90: LLM 轮次判定
pub(crate) fn is_llm_category(category: &str) -> bool {
    category == "llm_turn" || category == "llm" || category == "planner_turn"
}

/// Phase 90: 记忆召回事件判定
///
/// 只认专用召回记录（`category="memory_recall"`，由 `body_memory_search` 内部写入）。
/// 不按 action 名匹配——否则 MCP 的 `tool_call:body_memory_search` 调用记录会与召回
/// 记录被重复计数（一次召回 = 一条召回记录 + 一条工具调用记录）。
pub(crate) fn is_recall_event(category: &str, _action: &str) -> bool {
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
