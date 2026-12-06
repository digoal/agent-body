//! 鹰眼 (Agent Eagle-Eye · Phase 86 / ISSUE #60)
//!
//! > **R6-2 T6-3 冻结状态说明**：本模块（16 文件 / ~10.4k 行）已按 `docs/design_doc/adr-eagle-adjudication.md`
//! > 裁决为 **Frozen / Opt-in Only**——默认关闭 `token_guard_eagle_remedy_enabled = false`，暂停一切新特征、
//! > 新端点与新检测器开发，仅保留既有只读诊断与 R6-3 A/B 仲裁能力。
//!
//! 确定性 Agent 行为全景诊断引擎：
//! - 微观（单会话时间线、工具/Token 归因、水位曲线、重复/重试片段）
//! - 宏观（按 `agent_id` 的跨会话趋势与对比，无归属历史数据归入 `legacy`）
//! - 交互边（`llm` / `mcp` / `a2a` / `hook` / `tool` 五类边的调用量、P50/P95 时延、失败率、字节）
//! - 确定性规则 R1~R7 与三项公开可复算评分（`efficiency` / `stability` / `context_quality`）
//!
//! 边界：只存元数据与 `ref_hash`，不存会话正文；不做 LLM-as-judge；不自动改配置。

use serde::{Deserialize, Serialize};

pub mod active_sessions;
pub mod adapters;
pub mod aggregator;
pub mod attribution;
pub mod contribution;
pub mod effect;
pub mod efficiency;
mod efficiency_types;
pub mod experiment;
pub mod mechanism_experiment;
pub mod remedy;
pub mod roi;
pub mod rules;
pub mod snapshot;

pub use adapters::{
    discover_sessions, events_from_chain, events_from_storage, parse_transcript_file,
    AdapterMeta, DiscoveredSession,
};
pub use aggregator::{
    aggregate_agent, aggregate_edges, aggregate_session, AgentReport, EdgeKind, EdgeStats,
    SessionReport, ToolSummary, TrendBucket, WatermarkPoint,
};
pub use attribution::{AttributionResult, AttributionSummary};
pub use contribution::{
    AgentContribution, ContributionRecord, ContributionReport, ContributionSummary,
    DailyContribution,
};
pub use effect::{EffectSummary, RemedyEffect};
pub use experiment::{
    AbAssignment, AbRecord, ArmStats, ExperimentReport, ExperimentSummary,
};
pub use mechanism_experiment::{
    MechanismArmStats, MechanismExperimentReport, MechanismExperimentSummary,
    MechanismSessionRecord,
};
pub use remedy::{RemedyFinding, SessionRemedy};
pub use roi::{BenefitBreakdown, CostBreakdown, NetValue, RoiReport, RoiSummary};
pub use snapshot::{BaselineReport, MetricDeviation, ProfileAlert, ProfileSnapshot};
pub use rules::{
    diagnose_events, DiagnoseReport, EagleThresholds, Finding, ScoreBreakdown, ScoresReport,
};

pub const LEGACY_AGENT_ID: &str = "legacy";

/// 统一事件类别
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EagleKind {
    LlmTurn,
    Tool,
    Mcp,
    Hook,
    A2a,
    MemoryRecall,
    SkillRead,
    Checkpoint,
    Unknown,
}

impl EagleKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LlmTurn => "llm_turn",
            Self::Tool => "tool",
            Self::Mcp => "mcp",
            Self::Hook => "hook",
            Self::A2a => "a2a",
            Self::MemoryRecall => "memory_recall",
            Self::SkillRead => "skill_read",
            Self::Checkpoint => "checkpoint",
            Self::Unknown => "unknown",
        }
    }
}

/// 统一会话事件（只含元数据与内容哈希，不含会话正文）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EagleEvent {
    pub ts: String,
    pub agent_id: String,
    pub session_id: String,
    pub client: String,
    pub kind: EagleKind,
    /// 工具名 / 模型名 / 技能名 / 动作名
    pub name: String,
    pub ok: bool,
    pub elapsed_us: u64,
    pub in_bytes: u64,
    pub out_bytes: u64,
    pub est_tokens: u64,
    /// 记忆召回命中数（非召回事件为 None）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hits: Option<u64>,
    /// 标准化目标/命令/查询哈希，用于识别重复读、重试、召回后续引用
    pub ref_hash: String,
    /// 水位参考：该轮上下文输入总 Token（含 cache_read），仅 `llm_turn` 填充
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// 是否经过 `distill` 压缩（仅 `tool` 输出）
    #[serde(default)]
    pub distilled: bool,
    /// 是否为 `hook` 拦截/阻断
    #[serde(default)]
    pub blocked: bool,
}

/// 规范化 `agent_id`：空值或通用占位统一归入 `legacy`
pub fn normalize_agent_id(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() || t == "agent" || t == "unknown" || t == "anonymous" {
        LEGACY_AGENT_ID.to_string()
    } else {
        t.to_string()
    }
}

/// 记录一次 `body_memory_search` 召回事件（只存 `query_hash` / `hits` / `top_score`，不存查询原文）
pub fn record_memory_recall(
    storage: &crate::storage::Storage,
    query: &str,
    mode: &str,
    hits: usize,
    top_score: Option<f64>,
    elapsed_us: i64,
) {
    let qhash = crate::benchmark::provenance::sha256_hex(query.trim());
    let inp = crate::audit::AuditEventInput::in_agent("mcp", "memory_recall", "body_memory_search")
        .with_target("memory_query", qhash.clone())
        .with_outcome("success")
        .with_elapsed_us(elapsed_us)
        .with_delta(serde_json::json!({
            "mode": mode,
            "query_hash": qhash,
            "hits": hits,
            "top_score": top_score,
        }));
    crate::audit::AuditLogger::record_best_effort(storage, inp);
}

/// 统一收集事件（供 CLI / Web / MCP 复用）：
/// - 若提供 `path`：解析指定 transcript 文件
/// - 否则：扫描最近 `latest` 个本机会话（agy/claude）+ 审计链（若存在）+ `storage` 近期 `IN_AGENT` 审计事件
pub fn collect_events(
    storage: Option<&crate::storage::Storage>,
    path: Option<&std::path::Path>,
    client: Option<&str>,
    agent_id: Option<&str>,
    latest: usize,
    window: Option<&str>,
) -> anyhow::Result<(Vec<EagleEvent>, Vec<AdapterMeta>)> {
    let mut events = Vec::new();
    let mut metas = Vec::new();

    if let Some(p) = path {
        let (evs, m) = parse_transcript_file(p, client, agent_id, None, true)?;
        events.extend(evs);
        metas.push(m);
        return Ok((events, metas));
    }

    let sessions = discover_sessions(client, latest.max(1));
    for s in sessions {
        if let Ok((evs, m)) = parse_transcript_file(
            &s.path,
            Some(&s.client),
            agent_id,
            Some(&s.session_id),
            true,
        ) {
            events.extend(evs);
            metas.push(m);
        }
    }

    if let Some(cp) = crate::audit::chain::default_path() {
        if cp.exists() {
            if let Ok(cevs) = events_from_chain(&cp, agent_id) {
                events.extend(cevs);
            }
        }
    }

    if let Some(st) = storage {
        if let Ok(sevs) = events_from_storage(st, agent_id, window, 2000) {
            events.extend(sevs);
        }
    }

    Ok((events, metas))
}

#[cfg(test)]
mod tests;
