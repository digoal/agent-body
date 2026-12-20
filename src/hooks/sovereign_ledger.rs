//! 跨大脑主权效能与护城河账本 (`SovereignLedgerEngine`)
//!
//! 聚合三象限战略中的两条不可替代护城河：
//! - **象限 B（损害模型/Agent 厂商商业利益）**：跨异构大脑（Antigravity / Claude Code / Codex）
//!   独立防浪费账本、`distill`/`ReadLedger`/`TokenGuard`/`Outline` 拦截实测与 SKILL 常驻泄漏税；
//! - **象限 C（单一 Agent 软件物理硬限）**：跨大脑接力胶囊、跨进程协作锁、24h IN_AGENT/OUT_OF_AGENT
//!   物理审计投影、事实图谱节点/边、资产与降级/隔离记忆稳态。
//!
//! 约束：零新增 DB 表、零新增 SPI、零新增顶层 MCP 工具；纯只读聚合。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Config;
use crate::ecosystem::skill_vault::{
    audit_context_leak, default_native_skill_dirs, default_vault_root,
};
use crate::hooks::token_audit::{TokenAuditAnalyzer, TokenAuditOptions};
use crate::hooks::token_audit_helpers::round1;
use crate::hooks::token_guard::TokenGuardPolicy;
use crate::memory::demote::MemoryDemoteEngine;
use crate::storage::Storage;

pub const SOVEREIGN_LEDGER_SCHEMA_VERSION: &str = "agent-body.sovereign_ledger.v1";
pub const SOVEREIGN_VALUE_FORMULA: &str =
    "不可替代价值 = 跨大脑零锁定主权 × 独立防浪费账本 × 跨进程物理控制面";

/// 单大脑客户端聚合对比行
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainComparisonRow {
    pub brain_client: String,
    pub sessions: usize,
    pub planner_turns: usize,
    pub total_input_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_output_tokens: u64,
    pub avg_cache_hit_pct: f64,
    pub total_tool_output_bytes: u64,
    pub total_distill_saved_bytes: u64,
    pub read_ledger_hook_denies: usize,
    pub token_guard_denies: usize,
    pub outline_injections: usize,
}

/// 象限 B：损害厂商商业利益的独立防浪费/零锁定护城河摘要
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VendorConflictMoatSummary {
    pub brains_detected: Vec<String>,
    pub cross_brain_sessions: usize,
    pub total_tool_output_bytes: u64,
    pub distill_hits: usize,
    pub distill_saved_bytes: u64,
    pub read_ledger_hook_denies: usize,
    pub read_ledger_est_saved_bytes: u64,
    pub token_guard_denies: usize,
    pub outline_injections: usize,
    pub skill_resident_native_count: usize,
    pub skill_cold_vault_count: usize,
    pub skill_leaked_description_tokens: usize,
    pub skill_cold_vault_saved_tokens: usize,
    pub skill_audit_note: Option<String>,
}

/// 象限 C：单一 Agent 软件物理硬限控制面摘要
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HardLimitMoatSummary {
    pub storage_attached: bool,
    pub checkpoint_count: usize,
    pub distinct_checkpoint_brains: Vec<String>,
    pub active_coordination_locks: usize,
    pub expired_coordination_locks: usize,
    pub audit_24h_total: usize,
    pub audit_24h_in_agent: usize,
    pub audit_24h_out_of_agent: usize,
    pub audit_24h_failed_or_blocked: usize,
    pub fact_nodes_count: usize,
    pub fact_edges_count: usize,
    pub assets_count: usize,
    pub demoted_memories_count: usize,
    pub quarantined_memories_count: usize,
}

/// 跨大脑主权效能与护城河总账本报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SovereignLedgerReport {
    pub schema_version: String,
    pub generated_at: String,
    pub value_formula: String,
    pub scanned_sessions: usize,
    pub per_brain: Vec<BrainComparisonRow>,
    pub quadrant_b_vendor_conflict: VendorConflictMoatSummary,
    pub quadrant_c_hard_limits: HardLimitMoatSummary,
    pub insights: Vec<String>,
    pub honest_notice: String,
}

#[derive(Default)]
struct BrainAgg {
    sessions: usize,
    planner_turns: usize,
    total_input_tokens: u64,
    total_cache_read_tokens: u64,
    total_output_tokens: u64,
    total_tool_output_bytes: u64,
    total_distill_saved_bytes: u64,
    read_ledger_hook_denies: usize,
    token_guard_denies: usize,
    outline_injections: usize,
}

/// 跨大脑主权效能与护城河账本聚合器
pub struct SovereignLedgerEngine;

impl SovereignLedgerEngine {
    /// 使用显式隔离目录与可选存储构造账本（单测与自定义编排用）
    pub fn build(
        analyzer: &TokenAuditAnalyzer,
        opts: &TokenAuditOptions,
        policy: &TokenGuardPolicy,
        storage: Option<&Storage>,
        native_skill_dirs: &[PathBuf],
        vault_root: &Path,
    ) -> Result<SovereignLedgerReport> {
        let max_per_client = if opts.client.is_some() {
            opts.latest.clamp(1, 20)
        } else if opts.latest <= 1 {
            1
        } else {
            (opts.latest.clamp(1, 60)).div_ceil(3)
        };
        let targets = analyzer
            .resolve_targets_balanced(opts, max_per_client)
            .unwrap_or_default();

        let mut brain_map: BTreeMap<String, BrainAgg> = BTreeMap::new();
        let mut scanned_sessions = 0usize;
        let mut q_b = VendorConflictMoatSummary::default();

        for (conv_id, path, used_full, client) in targets {
            let report = match analyzer.audit_single(
                &conv_id,
                &path,
                used_full,
                opts.no_cache,
                policy,
                &client,
            ) {
                Ok(r) => r,
                Err(err) => {
                    eprintln!(
                        "[SovereignLedger][WARN] 跳过无法解析的会话 {} ({:?}): {}",
                        conv_id, path, err
                    );
                    continue;
                }
            };
            scanned_sessions = scanned_sessions.saturating_add(1);
            let client_key = if report.brain_client.is_empty() {
                client
            } else {
                report.brain_client
            };
            let agg = brain_map.entry(client_key).or_default();
            agg.sessions = agg.sessions.saturating_add(1);
            agg.planner_turns = agg.planner_turns.saturating_add(report.all_epochs.planner_turns);
            agg.total_input_tokens = agg
                .total_input_tokens
                .saturating_add(report.all_epochs.total_input_tokens);
            agg.total_cache_read_tokens = agg
                .total_cache_read_tokens
                .saturating_add(report.all_epochs.total_cache_read_tokens);
            agg.total_output_tokens = agg
                .total_output_tokens
                .saturating_add(report.all_epochs.total_output_tokens);
            agg.total_tool_output_bytes = agg
                .total_tool_output_bytes
                .saturating_add(report.all_epochs.total_tool_output_bytes);
            agg.total_distill_saved_bytes = agg
                .total_distill_saved_bytes
                .saturating_add(report.savings.distill_saved_bytes);
            agg.read_ledger_hook_denies = agg
                .read_ledger_hook_denies
                .saturating_add(report.savings.read_ledger_hook_denies);
            agg.token_guard_denies = agg
                .token_guard_denies
                .saturating_add(report.savings.token_guard_denies);
            agg.outline_injections = agg
                .outline_injections
                .saturating_add(report.savings.outline_injections);

            q_b.total_tool_output_bytes = q_b
                .total_tool_output_bytes
                .saturating_add(report.all_epochs.total_tool_output_bytes);
            q_b.distill_hits = q_b.distill_hits.saturating_add(report.savings.distill_hits);
            q_b.distill_saved_bytes = q_b
                .distill_saved_bytes
                .saturating_add(report.savings.distill_saved_bytes);
            q_b.read_ledger_hook_denies = q_b
                .read_ledger_hook_denies
                .saturating_add(report.savings.read_ledger_hook_denies);
            q_b.read_ledger_est_saved_bytes = q_b
                .read_ledger_est_saved_bytes
                .saturating_add(report.savings.read_ledger_est_saved_bytes);
            q_b.token_guard_denies = q_b
                .token_guard_denies
                .saturating_add(report.savings.token_guard_denies);
            q_b.outline_injections = q_b
                .outline_injections
                .saturating_add(report.savings.outline_injections);
        }

        let per_brain: Vec<BrainComparisonRow> = brain_map
            .into_iter()
            .map(|(client, a)| {
                let denom = a.total_input_tokens.saturating_add(a.total_cache_read_tokens);
                let avg_cache_hit_pct = if denom > 0 {
                    round1((a.total_cache_read_tokens as f64 / denom as f64) * 100.0)
                } else {
                    0.0
                };
                BrainComparisonRow {
                    brain_client: client,
                    sessions: a.sessions,
                    planner_turns: a.planner_turns,
                    total_input_tokens: a.total_input_tokens,
                    total_cache_read_tokens: a.total_cache_read_tokens,
                    total_output_tokens: a.total_output_tokens,
                    avg_cache_hit_pct,
                    total_tool_output_bytes: a.total_tool_output_bytes,
                    total_distill_saved_bytes: a.total_distill_saved_bytes,
                    read_ledger_hook_denies: a.read_ledger_hook_denies,
                    token_guard_denies: a.token_guard_denies,
                    outline_injections: a.outline_injections,
                }
            })
            .collect();

        q_b.brains_detected = per_brain.iter().map(|r| r.brain_client.clone()).collect();
        q_b.cross_brain_sessions = scanned_sessions;

        if !native_skill_dirs.is_empty() {
            match audit_context_leak(native_skill_dirs, vault_root) {
                Ok(skill_rep) => {
                    q_b.skill_resident_native_count = skill_rep.resident_native_count;
                    q_b.skill_cold_vault_count = skill_rep.cold_vault_count;
                    q_b.skill_leaked_description_tokens = skill_rep.leaked_description_tokens;
                    q_b.skill_cold_vault_saved_tokens =
                        skill_rep.cold_vault_saved_description_tokens;
                }
                Err(err) => {
                    q_b.skill_audit_note = Some(format!("SKILL 泄漏审计跳过: {}", err));
                }
            }
        } else {
            q_b.skill_audit_note = Some("未配置原生 SKILL 扫描目录".to_string());
        }

        let q_c = collect_hard_limits(storage);
        let insights = build_insights(&per_brain, &q_b, &q_c);

        Ok(SovereignLedgerReport {
            schema_version: SOVEREIGN_LEDGER_SCHEMA_VERSION.to_string(),
            generated_at: Utc::now().to_rfc3339(),
            value_formula: SOVEREIGN_VALUE_FORMULA.to_string(),
            scanned_sessions,
            per_brain,
            quadrant_b_vendor_conflict: q_b,
            quadrant_c_hard_limits: q_c,
            insights,
            honest_notice: "本账本仅聚合宿主机真实 transcript、SKILL 目录与只读存储投影；ReadLedger 省流字节为 48B/行估算口径，其余为实测计数，零捏造数据。".to_string(),
        })
    }

    /// 使用宿主机默认路径与可选存储构造账本
    pub fn build_default_host(
        opts: &TokenAuditOptions,
        policy: &TokenGuardPolicy,
        storage: Option<&Storage>,
    ) -> Result<SovereignLedgerReport> {
        let analyzer = TokenAuditAnalyzer::default_host();
        let native_dirs = default_native_skill_dirs();
        let vault_root = default_vault_root();
        Self::build(&analyzer, opts, policy, storage, &native_dirs, &vault_root)
    }
}

fn collect_hard_limits(storage: Option<&Storage>) -> HardLimitMoatSummary {
    let Some(store) = storage else {
        return HardLimitMoatSummary::default();
    };
    let mut s = HardLimitMoatSummary {
        storage_attached: true,
        ..HardLimitMoatSummary::default()
    };
    if let Ok(cps) = store.list_body_checkpoints(None, 200) {
        s.checkpoint_count = cps.len();
        let brains: BTreeSet<String> = cps
            .into_iter()
            .map(|c| c.from_brain.trim().to_string())
            .filter(|b| !b.is_empty())
            .collect();
        s.distinct_checkpoint_brains = brains.into_iter().collect();
    }
    if let Ok(locks) = store.list_coordination_locks(None) {
        s.active_coordination_locks = locks.len();
    }
    if let Ok(expired) = store.count_expired_coordination_locks() {
        s.expired_coordination_locks = expired;
    }
    if let Ok(audit) = store.audit_domain_summary("24h") {
        s.audit_24h_total = audit.total_events;
        s.audit_24h_in_agent = audit.in_agent_count;
        s.audit_24h_out_of_agent = audit.out_of_agent_count;
        s.audit_24h_failed_or_blocked = audit.failed_or_blocked_count;
    }
    if let Ok(nodes) = store.list_all_fact_nodes(5000) {
        s.fact_nodes_count = nodes.len();
    }
    if let Ok(edges) = store.list_all_fact_edges(10000) {
        s.fact_edges_count = edges.len();
    }
    if let Ok(assets) = store.list_assets(5000) {
        s.assets_count = assets.len();
    }
    if let Ok(demoted) = MemoryDemoteEngine::list_demoted(store, 500) {
        s.demoted_memories_count = demoted.len();
    }
    if let Ok(quarantined) = store.list_quarantined_memories(500, None) {
        s.quarantined_memories_count = quarantined.len();
    }
    s
}

fn build_insights(
    per_brain: &[BrainComparisonRow],
    q_b: &VendorConflictMoatSummary,
    q_c: &HardLimitMoatSummary,
) -> Vec<String> {
    let mut out = Vec::new();
    if q_b.brains_detected.len() >= 2 {
        out.push(format!(
            "已实现 {} 大异构大脑统一纳管与同口径审计（{}），打破单一厂商云端记忆锁定。",
            q_b.brains_detected.len(),
            q_b.brains_detected.join(" / ")
        ));
    } else if q_b.brains_detected.len() == 1 {
        out.push(format!(
            "当前仅采样到单一活跃大脑（{}）；接入更多客户端后本账本将自动呈现跨厂商成本对照。",
            q_b.brains_detected[0]
        ));
    } else {
        out.push("当前未发现可读会话 transcript，请检查 --client 或宿主机三大脑日志目录。".to_string());
    }
    if let (Some(best), Some(worst)) = (
        per_brain
            .iter()
            .filter(|r| r.planner_turns > 0)
            .max_by(|a, b| a.avg_cache_hit_pct.total_cmp(&b.avg_cache_hit_pct)),
        per_brain
            .iter()
            .filter(|r| r.planner_turns > 0)
            .min_by(|a, b| a.avg_cache_hit_pct.total_cmp(&b.avg_cache_hit_pct)),
    ) {
        if best.brain_client != worst.brain_client {
            out.push(format!(
                "PrefixCache 命中率对比：{} ({:.1}%) 高于 {} ({:.1}%)，可据此动态路由长上下文任务。",
                best.brain_client, best.avg_cache_hit_pct, worst.brain_client, worst.avg_cache_hit_pct
            ));
        }
    }
    if q_b.skill_leaked_description_tokens > 0 {
        out.push(format!(
            "常驻 SKILL 泄漏税：{} 个原生常驻技能每轮白烧 ~{} tok 描述前缀（冷库已停泊 {} 个，省 ~{} tok）。",
            q_b.skill_resident_native_count,
            q_b.skill_leaked_description_tokens,
            q_b.skill_cold_vault_count,
            q_b.skill_cold_vault_saved_tokens
        ));
    }
    if q_c.storage_attached && q_c.audit_24h_out_of_agent > 0 {
        out.push(format!(
            "物理硬限观测：近 24h 共捕获 {} 条 Agent 外物理变更 (OUT_OF_AGENT)，单一 Agent 会话永远盲视这部分宿主机漂移。",
            q_c.audit_24h_out_of_agent
        ));
    }
    if q_c.storage_attached && (q_c.demoted_memories_count > 0 || q_c.quarantined_memories_count > 0)
    {
        out.push(format!(
            "第三方记忆问责：当前熔断/降级 {} 条、隔离 {} 条记忆，防止幻觉长期污染多大脑决策。",
            q_c.demoted_memories_count, q_c.quarantined_memories_count
        ));
    }
    out
}

/// 渲染跨大脑主权效能与护城河账本表格
pub fn format_sovereign_ledger_table(rep: &SovereignLedgerReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "[agent-body SovereignLedger] 跨大脑主权效能与护城河账本 ({})\n",
        rep.schema_version
    ));
    out.push_str(&format!("  价值公式: {}\n", rep.value_formula));
    out.push_str(&format!(
        "  采样时间: {} | 采样会话数: {}\n\n",
        rep.generated_at, rep.scanned_sessions
    ));

    out.push_str("[三大脑同口径成本与防浪费对比]\n");
    if rep.per_brain.is_empty() {
        out.push_str("  (暂未扫描到三大脑 transcript 日志)\n");
    } else {
        out.push_str(&format!(
            "  {:<13} {:>4} {:>6} {:>10} {:>10} {:>7} {:>11} {:>10} {:>4}\n",
            "BRAIN", "SESS", "TURNS", "IN_TOK", "CACHE_TOK", "HIT%", "TOOL_BYTES", "DISTILL_SV", "DENY"
        ));
        for r in &rep.per_brain {
            out.push_str(&format!(
                "  {:<13} {:>4} {:>6} {:>10} {:>10} {:>6.1}% {:>11} {:>10} {:>4}\n",
                r.brain_client,
                r.sessions,
                r.planner_turns,
                r.total_input_tokens,
                r.total_cache_read_tokens,
                r.avg_cache_hit_pct,
                r.total_tool_output_bytes,
                r.total_distill_saved_bytes,
                r.read_ledger_hook_denies + r.token_guard_denies
            ));
        }
    }

    let b = &rep.quadrant_b_vendor_conflict;
    out.push_str("\n[象限 B · 反厂商商业利益护城河（零锁定 × 独立防浪费）]\n");
    out.push_str(&format!(
        "  - 已检测大脑: {} | 跨大脑采样会话: {} | 总工具输出: {} B\n",
        if b.brains_detected.is_empty() {
            "-".to_string()
        } else {
            b.brains_detected.join(", ")
        },
        b.cross_brain_sessions,
        b.total_tool_output_bytes
    ));
    out.push_str(&format!(
        "  - distill 实测省流: {} B ({} 次) | ReadLedger 拦截: {} 次 (~{} B, 48B/行估算) | TokenGuard 阻断: {} | Outline: {}\n",
        b.distill_saved_bytes,
        b.distill_hits,
        b.read_ledger_hook_denies,
        b.read_ledger_est_saved_bytes,
        b.token_guard_denies,
        b.outline_injections
    ));
    out.push_str(&format!(
        "  - SKILL 泄漏税: 原生常驻 {} 个 (~{} tok/轮) | 冷库停泊 {} 个 (省 ~{} tok/轮)\n",
        b.skill_resident_native_count,
        b.skill_leaked_description_tokens,
        b.skill_cold_vault_count,
        b.skill_cold_vault_saved_tokens
    ));
    if let Some(note) = &b.skill_audit_note {
        out.push_str(&format!("  - SKILL 审计备注: {}\n", note));
    }

    let c = &rep.quadrant_c_hard_limits;
    out.push_str("\n[象限 C · 单一 Agent 物理硬限控制面（跨进程 × 宿主机常驻）]\n");
    if !c.storage_attached {
        out.push_str("  - 存储引擎未挂载（纯零 DB 模式仅输出象限 B 账本）\n");
    } else {
        out.push_str(&format!(
            "  - 跨大脑接力胶囊: {} 条 (来源大脑: {})\n",
            c.checkpoint_count,
            if c.distinct_checkpoint_brains.is_empty() {
                "-".to_string()
            } else {
                c.distinct_checkpoint_brains.join(", ")
            }
        ));
        out.push_str(&format!(
            "  - 跨进程协作锁: 活跃 {} / 过期 {} | 24h 物理审计: 总 {} (IN_AGENT {} / OUT_OF_AGENT {} / 阻断失败 {})\n",
            c.active_coordination_locks,
            c.expired_coordination_locks,
            c.audit_24h_total,
            c.audit_24h_in_agent,
            c.audit_24h_out_of_agent,
            c.audit_24h_failed_or_blocked
        ));
        out.push_str(&format!(
            "  - 宿主机事实底座: 资产 {} | 事实节点 {} / 边 {} | 熔断记忆 {} | 隔离记忆 {}\n",
            c.assets_count,
            c.fact_nodes_count,
            c.fact_edges_count,
            c.demoted_memories_count,
            c.quarantined_memories_count
        ));
    }

    if !rep.insights.is_empty() {
        out.push_str("\n[总设计师实证洞察]\n");
        for line in &rep.insights {
            out.push_str(&format!("  * {}\n", line));
        }
    }
    out.push_str(&format!("\n[诚实口径] {}\n", rep.honest_notice));
    out
}

/// MCP `body_state(action="sovereign_ledger")` 分发入口（只读无副作用）
pub fn dispatch_body_state_sovereign_ledger(storage: &Storage, args: &Value) -> Result<String> {
    let cfg = Config::load_effective_or_default();
    let policy = TokenGuardPolicy::from_config(&cfg);
    let client = args
        .get("client")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let latest = args
        .get("latest")
        .or_else(|| args.get("limit"))
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(1, 30))
        .unwrap_or(9);
    let opts = TokenAuditOptions {
        path: None,
        session: None,
        latest,
        compact_only: false,
        no_cache: true,
        json: true,
        client,
        sovereign: true,
    };
    let report = SovereignLedgerEngine::build_default_host(&opts, &policy, Some(storage))?;
    Ok(serde_json::to_string_pretty(&report)?)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::api::mcp_schemas::{
        body_state_action_allowed_in_profile, tool_schemas_for_profile,
        ALL_BODY_STATE_ACTIONS, CORE_BODY_STATE_ACTIONS, DEV_BODY_STATE_ACTIONS,
    };
    use crate::body::policy::classify_mcp_action;
    use crate::config::McpToolProfile;

    #[test]
    fn test_sovereign_ledger_multi_brain_isolated() {
        let tmp = TempDir::new().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        let ledger_dir = tmp.path().join("ledger");
        let brain_dir = tmp.path().join("brain");
        let claude_dir = tmp.path().join(".claude").join("projects");
        let codex_dir = tmp.path().join(".codex").join("sessions");
        let native_skills = tmp.path().join("native_skills");
        let vault_root = tmp.path().join("vault");

        let agy_logs = brain_dir
            .join("conv-agy-1")
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&agy_logs).expect("mkdir agy");
        fs::create_dir_all(&claude_dir).expect("mkdir claude");
        fs::create_dir_all(&codex_dir).expect("mkdir codex");
        fs::create_dir_all(&native_skills).expect("mkdir skills");
        fs::create_dir_all(&vault_root).expect("mkdir vault");

        fs::write(
            agy_logs.join("transcript_full.jsonl"),
            format!(
                "{}\n{}\n",
                serde_json::json!({
                    "step_index": 1,
                    "type": "PLANNER_RESPONSE",
                    "model": "gemini-4-neon-high",
                    "input_tokens": 5000,
                    "cache_read_tokens": 15000,
                    "output_tokens": 120,
                    "tool_calls": [{ "name": "run_command", "args": { "CommandLine": "cargo test" } }]
                }),
                serde_json::json!({
                    "step_index": 2,
                    "type": "GENERIC",
                    "content": "[agent-body distill: 10000B -> 500B saved=95.0%]\nok\n"
                })
            ),
        )
        .expect("write agy");

        fs::write(
            claude_dir.join("claude-s1.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({
                    "type": "assistant",
                    "message": {
                        "model": "claude-sonnet-4-5",
                        "usage": {
                            "input_tokens": 2000,
                            "cache_creation_input_tokens": 1000,
                            "cache_read_input_tokens": 7000,
                            "output_tokens": 80
                        },
                        "content": []
                    }
                })
            ),
        )
        .expect("write claude");

        fs::write(
            codex_dir.join("rollout-s1.jsonl"),
            format!(
                "{}\n{}\n",
                serde_json::json!({
                    "type": "turn_context",
                    "payload": { "model": "gpt-5.4" }
                }),
                serde_json::json!({
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {
                            "total_token_usage": {
                                "input_tokens": 8000,
                                "cached_input_tokens": 5000,
                                "output_tokens": 100
                            }
                        }
                    }
                })
            ),
        )
        .expect("write codex");

        let analyzer = TokenAuditAnalyzer::with_multi_brain_dirs(
            &cache_dir,
            &ledger_dir,
            &brain_dir,
            &claude_dir,
            &codex_dir,
        );
        let storage = Storage::open_in_memory().expect("in-memory storage");
        let opts = TokenAuditOptions {
            latest: 9,
            no_cache: true,
            sovereign: true,
            ..TokenAuditOptions::default()
        };
        let report = SovereignLedgerEngine::build(
            &analyzer,
            &opts,
            &TokenGuardPolicy::default(),
            Some(&storage),
            &[native_skills],
            &vault_root,
        )
        .expect("build sovereign ledger");

        assert_eq!(report.schema_version, SOVEREIGN_LEDGER_SCHEMA_VERSION);
        assert_eq!(report.value_formula, SOVEREIGN_VALUE_FORMULA);
        assert_eq!(report.scanned_sessions, 3);
        let names: Vec<&str> = report
            .per_brain
            .iter()
            .map(|r| r.brain_client.as_str())
            .collect();
        assert!(names.contains(&"antigravity"), "missing antigravity: {:?}", names);
        assert!(names.contains(&"claude"), "missing claude: {:?}", names);
        assert!(names.contains(&"codex"), "missing codex: {:?}", names);
        assert_eq!(report.quadrant_b_vendor_conflict.distill_saved_bytes, 9_500);
        assert!(report.quadrant_c_hard_limits.storage_attached);

        let rendered = format_sovereign_ledger_table(&report);
        assert!(rendered.contains("SovereignLedger"));
        assert!(rendered.contains(SOVEREIGN_VALUE_FORMULA));
    }

    #[test]
    fn test_sovereign_ledger_policy_and_profile_boundaries() {
        assert!(
            classify_mcp_action(
                "body_state",
                &serde_json::json!({ "action": "sovereign_ledger" })
            )
            .is_none(),
            "sovereign_ledger must remain read-only (L0)"
        );
        assert!(!CORE_BODY_STATE_ACTIONS.contains(&"sovereign_ledger"));
        assert_eq!(CORE_BODY_STATE_ACTIONS.len(), 7);
        assert!(DEV_BODY_STATE_ACTIONS.contains(&"sovereign_ledger"));
        assert_eq!(DEV_BODY_STATE_ACTIONS.len(), 40);
        assert!(ALL_BODY_STATE_ACTIONS.contains(&"sovereign_ledger"));
        assert_eq!(ALL_BODY_STATE_ACTIONS.len(), 61);

        assert!(!body_state_action_allowed_in_profile(
            McpToolProfile::Core,
            "sovereign_ledger"
        ));
        assert!(body_state_action_allowed_in_profile(
            McpToolProfile::Dev,
            "sovereign_ledger"
        ));
        assert!(body_state_action_allowed_in_profile(
            McpToolProfile::Ops,
            "sovereign_ledger"
        ));
        assert!(body_state_action_allowed_in_profile(
            McpToolProfile::Full,
            "sovereign_ledger"
        ));

        let core = tool_schemas_for_profile(McpToolProfile::Core);
        assert_eq!(core.len(), 10);
        let core_json = serde_json::to_string(&core).expect("serialize core schemas");
        assert!(
            core_json.len() < 3_600,
            "core schema bloat: {} bytes",
            core_json.len()
        );
    }
}
