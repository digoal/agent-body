//! 自适应情境简报组装器（BriefAssembler）
//!
//! 在 `≤ budget_tokens` 的 token 预算内，从三大模块按优先级矩阵采样，
//! 组装为 Agent 可直接消费的高信噪比 Markdown 情境简报。
//!
//! ## 三模块采样优先级矩阵
//!
//! | 模块 | 预算占比 | 采样内容 |
//! |---|:---:|---|
//! | 事实图谱 (Fact) | 30% | 工具能力 / 活跃端口 / 相关仓库 |
//! | 偏好规约 (Pref) | 25% | 放置规则 / 工程纪律摘要 |
//! | 记忆经验 (Memory) | 45% + 未用结转 | 历史决策 / 语义搜索命中经验 |
//!
//! ## Token 预算估算
//!
//! 使用 `chars / 4` 快速近似（1 token ≈ 4 chars ASCII；中文字符按 1.5x 计）。

use std::collections::HashSet;

use anyhow::Result;
use chrono::Local;

use crate::brief::format;
use crate::brief::optimistic::{OptimisticLease, OptimisticLeaseEngine};
use crate::fact::FactFacade;
use crate::memory::{
    MemoryFilter, MemoryProvider, RecallDeliveredItem, RecallOmittedItem, RecallReceipt,
};
use crate::placement::conventions::ConventionsEngine;
use crate::placement::PlacementEngine;
use crate::storage::Storage;

// ─── 质量分结构 ──────────────────────────────────────────────────────────────

/// 情境简报质量评分（0-100）
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct BriefQuality {
    /// 事实覆盖率分（0-100）：工具/端口/仓库命中与查询词的匹配程度
    pub fact_coverage: u8,
    /// 记忆命中率分（0-100）：返回条目相关度均值
    pub memory_relevance: u8,
    /// 偏好合规率分（0-100）：放置规则与工程纪律是否被注入
    pub preference_compliance: u8,
    /// 综合质量分（加权平均）
    pub overall: u8,
}

impl BriefQuality {
    /// 计算综合质量分：Fact 30% / Memory 40% / Pref 30%
    pub fn compute(fact: u8, memory: u8, pref: u8) -> Self {
        let overall = (fact as u32 * 30 + memory as u32 * 40 + pref as u32 * 30) / 100;
        Self {
            fact_coverage: fact,
            memory_relevance: memory,
            preference_compliance: pref,
            overall: overall as u8,
        }
    }
}

// ─── 简报请求与响应 ──────────────────────────────────────────────────────────

/// BriefAssembler 请求参数
#[derive(Debug, Clone)]
pub struct BriefRequest {
    /// 本次任务意图/关键词（用于语义检索事实与记忆）
    pub query: String,
    /// 当前会话 ID（用于拉取历史决策记录）
    pub session_id: String,
    /// Token 预算上限（默认 1500）
    pub budget_tokens: usize,
    /// 当前工作区根目录（可选；未传时回退当前 cwd，用于过滤异项目接力胶囊）
    pub workspace_root: Option<String>,
}

impl Default for BriefRequest {
    fn default() -> Self {
        Self {
            query: String::new(),
            session_id: String::new(),
            budget_tokens: 1500,
            workspace_root: None,
        }
    }
}

/// BriefAssembler 响应
#[derive(Debug, Clone)]
pub struct BriefOutput {
    /// Markdown 格式的情境简报正文
    pub markdown: String,
    /// 实际估算消耗 tokens
    pub tokens_used: usize,
    /// 质量评分
    pub quality: BriefQuality,
    /// 开工签发的 MVCC 乐观直通租约列表 (Phase 42 AOPCC)
    pub optimistic_leases: Vec<OptimisticLease>,
    /// 本次注入的跨大脑连续性接力胶囊 ID (Phase 44 Agent 本体)
    pub active_capsule_id: Option<String>,
    /// 本次召回的脱敏因果收据（按需随 MCP / CLI / Web 输出附带）
    pub receipt: RecallReceipt,
}

// ─── 组装器主体 ─────────────────────────────────────────────────────────────

/// 自适应情境简报组装器
pub struct BriefAssembler {
    storage: Storage,
    memory_provider: Option<std::sync::Arc<dyn MemoryProvider>>,
}

impl BriefAssembler {
    /// 创建组装器（memory_provider 可选，为 None 时跳过记忆模块）
    pub fn new(
        storage: Storage,
        memory_provider: Option<std::sync::Arc<dyn MemoryProvider>>,
    ) -> Self {
        Self {
            storage,
            memory_provider,
        }
    }

    /// 组装情境简报
    pub fn assemble(&self, req: &BriefRequest) -> Result<BriefOutput> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::CpuBriefAssemble);
        let now = Local::now().format("%Y-%m-%dT%H:%M%:z").to_string();
        let budget = req.budget_tokens.max(300); // 至少 300 tokens
        let body_id = crate::body::manifest::compute_body_id();
        let header_reserve = 62usize;
        let mut rem = budget.saturating_sub(header_reserve);

        // ── 0.5 跨大脑连续性接力胶囊 (按实际预算先预扣并过滤过期自动胶囊) ──
        let (capsule_section, active_cp) = if budget >= 800
            && rem >= 300
            && !req.session_id.starts_with("bench:")
            && !req.session_id.starts_with("demo:")
        {
            let now_utc = chrono::Utc::now();
            let ttl_days = crate::body::ContinuityManager::auto_capsule_ttl_days();
            let cwd_fallback = std::env::current_dir()
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            let effective_ws_raw = req
                .workspace_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(cwd_fallback.as_deref());
            let active_ws = effective_ws_raw
                .and_then(crate::body::ContinuityManager::resolve_workspace_root);
            let matched_cp = match self.storage.list_body_checkpoints(Some("active"), 50) {
                Ok(cps) => cps.into_iter().find(|cp| {
                    let body_ok = body_id.is_empty()
                        || cp.body_id.is_empty()
                        || cp.body_id == body_id;
                    if !body_ok
                        || crate::body::ContinuityManager::is_capsule_expired(
                            cp, now_utc, ttl_days,
                        )
                    {
                        return false;
                    }
                    match (cp.workspace_root.as_deref(), active_ws.as_deref()) {
                        (Some(cap_ws), Some(cur_ws))
                            if !cap_ws.trim().is_empty() =>
                        {
                            crate::body::ContinuityManager::workspace_roots_match(
                                Some(cap_ws),
                                cur_ws,
                            )
                        }
                        _ => true,
                    }
                }),
                Err(_) => None,
            };
            match matched_cp {
                Some(cp) => {
                    let cap_budget = (rem * 12 / 100).min(120);
                    let raw_cap = format!(
                        "{}\n",
                        crate::body::ContinuityManager::render_brief_snippet(&cp, cap_budget)
                    );
                    let bounded = if estimate_tokens(&raw_cap) > cap_budget {
                        format::truncate_to_budget_clean(raw_cap, cap_budget)
                    } else {
                        raw_cap
                    };
                    (bounded, Some(cp))
                }
                None => (String::new(), None),
            }
        } else {
            (String::new(), None)
        };
        let active_capsule_id = active_cp.as_ref().map(|cp| cp.checkpoint_id.clone());
        if !capsule_section.is_empty() {
            rem = rem.saturating_sub(estimate_tokens(&capsule_section));
        }

        // ── 1.5 开工乐观直通租约签发 + 可选 FDE 数字员工上岗工牌 (<= 500 tok) ──
        let role_badge_cap = (rem * 20 / 100).min(crate::ecosystem::role_pack::MAX_ROLE_BRIEF_TOKENS);
        let role_badge_section = crate::ecosystem::role_pack_ops::render_active_role_brief_badge(
            &self.storage,
            role_badge_cap,
        )
        .unwrap_or_default();
        if !role_badge_section.is_empty() {
            rem = rem.saturating_sub(estimate_tokens(&role_badge_section));
        }
        let lease_report = OptimisticLeaseEngine::issue_leases(&self.storage, &req.query);
        let lease_section = if budget > 350 && rem >= 220 && !lease_report.markdown_section.is_empty() {
            let lease_cap = (rem * 15 / 100).min(120);
            if estimate_tokens(&lease_report.markdown_section) > lease_cap {
                format::truncate_to_budget_clean(lease_report.markdown_section.clone(), lease_cap)
            } else {
                lease_report.markdown_section.clone()
            }
        } else {
            String::new()
        };
        if !lease_section.is_empty() {
            rem = rem.saturating_sub(estimate_tokens(&lease_section));
        }

        // ── 2. 核心三模块按需分配 + 未用预算自动再分配 ──────────────────────
        let eco_reserve = if !req.query.trim().is_empty() && rem >= 400 {
            (rem * 12 / 100).min(220)
        } else {
            0
        };
        let core_rem = rem.saturating_sub(eco_reserve);

        let fact_budget = (core_rem * 30 / 100).max(40);
        let (fact_section, fact_score) = self.build_fact_section(&req.query, fact_budget);
        let fact_used = estimate_tokens(&fact_section);

        let pref_budget = (core_rem * 25 / 100).max(40);
        let (pref_section, pref_score) = self.build_pref_section(&req.query, pref_budget);
        let pref_used = estimate_tokens(&pref_section);

        // Fact / Pref 未耗尽的预算自动再分配给 Memory，提升核心记忆召回率
        let mem_budget = core_rem
            .saturating_sub(fact_used)
            .saturating_sub(pref_used)
            .max(40);
        let (mem_section, mem_score, receipt) = self.build_memory_section(
            &req.query,
            &req.session_id,
            mem_budget,
            active_cp.as_ref(),
        );
        let mem_used = estimate_tokens(&mem_section);

        // ── 3. 按需生态路由 (仅消费剩余预算) ─────────────────────────────
        let actual_eco_budget = rem
            .saturating_sub(fact_used + pref_used + mem_used)
            .min(260);
        let eco_section = if actual_eco_budget >= 100 {
            let raw_eco = self.build_ecosystem_section(&req.query, actual_eco_budget);
            if estimate_tokens(&raw_eco) > actual_eco_budget {
                format::truncate_to_budget_clean(raw_eco, actual_eco_budget)
            } else {
                raw_eco
            }
        } else {
            String::new()
        };

        // ── 4. 拼装最终 Markdown（静态前缀在前、易变状态与时间戳置尾以最大化 KV-Cache 复用）
        let quality = BriefQuality::compute(fact_score, mem_score, pref_score);
        let session_disp = if req.session_id.is_empty() {
            "未指定".to_string()
        } else {
            req.session_id.chars().take(16).collect::<String>()
        };

        let mut body_markdown = format!(
            "# 🧬 Agent 本体开工简报 (body_brief)\n\n\
             **本体**: {body_id}\n\n\
             {role_badge_section}\
             {fact_section}\n\
             {pref_section}\n\
             {lease_section}\
             {capsule_section}\
             {mem_section}\
             {eco_section}",
            body_id = body_id,
            role_badge_section = role_badge_section,
            fact_section = fact_section,
            pref_section = pref_section,
            lease_section = lease_section,
            capsule_section = capsule_section,
            mem_section = mem_section,
            eco_section = eco_section,
        );
        let quality_footer = format!(
            "\n**会话**: {session_disp} | **质量分**: {overall}/100 (Fact {fact} · Mem {mem} · Pref {pref})\n",
            session_disp = session_disp,
            overall = quality.overall,
            fact = quality.fact_coverage,
            mem = quality.memory_relevance,
            pref = quality.preference_compliance,
        );
        let footer_block = if budget > 350 {
            format!("{quality_footer}_生成锚点: {now}_\n")
        } else {
            quality_footer
        };
        let footer_tokens = estimate_tokens(&footer_block);
        let body_budget = budget.saturating_sub(footer_tokens).max(60);
        if estimate_tokens(&body_markdown) > body_budget {
            body_markdown = format::truncate_to_budget_clean(body_markdown, body_budget);
            if !body_markdown.ends_with('\n') {
                body_markdown.push('\n');
            }
        }
        body_markdown.push_str(&footer_block);
        let markdown = body_markdown;
        let tokens_used = estimate_tokens(&markdown);
        let leases_count = lease_report.leases.len();

        if !req.session_id.starts_with("bench:") && !req.session_id.starts_with("demo:") {
            let lease_ids: Vec<&str> = lease_report
                .leases
                .iter()
                .map(|l| l.lease_id.as_str())
                .collect();
            crate::audit::AuditLogger::record_best_effort(
                &self.storage,
                crate::audit::AuditEventInput::in_agent("brief", "brief_lease", "assemble_brief")
                    .with_session(if req.session_id.is_empty() {
                        "default".to_string()
                    } else {
                        req.session_id.clone()
                    })
                    .with_target("query", req.query.chars().take(120).collect::<String>())
                    .with_concurrency_mode("OPTIMISTIC")
                    .with_outcome("success")
                    .with_delta(serde_json::json!({
                        "tokens_used": tokens_used,
                        "quality_overall": quality.overall,
                        "leases_count": leases_count,
                        "lease_ids": lease_ids,
                        "active_capsule_id": active_capsule_id,
                    })),
            );
        }

        Ok(BriefOutput {
            markdown,
            tokens_used,
            quality,
            optimistic_leases: lease_report.leases,
            active_capsule_id,
            receipt,
        })
    }

    // ── 事实模块（Index-First：优先读取 fact_nodes / assets 持久化索引） ────────

    fn build_fact_section(&self, query: &str, budget_tokens: usize) -> (String, u8) {
        let mut lines: Vec<String> = vec!["## 🔧 宿主机事实\n".to_string()];
        let mut score: u8 = 60; // 基础分
        let q_lower = query.trim().to_lowercase();
        let q_terms: Vec<&str> = q_lower
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .filter(|s| s.len() >= 2)
            .collect();

        // 按 node_type 精确拉取持久化事实图谱节点，彻底避免 list_all_fact_nodes(500) 字典序截断 tool:/service:
        let tool_owned = self.storage.list_fact_nodes_by_type("tool", 200).unwrap_or_default();
        let port_owned = self.storage.list_fact_nodes_by_type("port", 200).unwrap_or_default();
        let proj_owned = self.storage.list_fact_nodes_by_type("project", 500).unwrap_or_default();
        let tool_nodes: Vec<&crate::storage::models::FactNodeRecord> = tool_owned.iter().collect();
        let port_nodes: Vec<&crate::storage::models::FactNodeRecord> = port_owned.iter().collect();
        let proj_nodes: Vec<&crate::storage::models::FactNodeRecord> = proj_owned.iter().collect();

        let tight_mode = budget_tokens <= 120;
        let max_tools = if tight_mode { 3 } else { 5 };
        let max_ports = if tight_mode { 3 } else { 5 };
        let max_repos = if tight_mode { 2 } else { 3 };

        // 1. 工具能力：优先消费 fact_nodes(tool) 中的已安装工具，空库或零匹配时回退至免子进程已安装清单概览
        if !tool_nodes.is_empty() {
            let is_node_installed = |n: &crate::storage::models::FactNodeRecord| -> bool {
                n.properties
                    .get("installed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or_else(|| n.properties.get("binary_path").map(|v| !v.is_null()).unwrap_or(false))
            };
            let mut scored_tools: Vec<(bool, usize, &crate::storage::models::FactNodeRecord)> = tool_nodes
                .iter()
                .map(|n| {
                    let tags_str = n
                        .properties
                        .get("tags")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    let hay = format!(
                        "{} {} {} {} {}",
                        n.name.to_lowercase(),
                        n.label.to_lowercase(),
                        n.properties
                            .get("category")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_lowercase(),
                        tags_str.to_lowercase(),
                        n.properties
                            .get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_lowercase()
                    );
                    let hits = q_terms.iter().filter(|t| hay.contains(*t)).count();
                    (is_node_installed(n), hits, *n)
                })
                .collect();
            if scored_tools.iter().any(|(inst, _, _)| *inst) {
                scored_tools.retain(|(inst, _, _)| *inst);
            }
            scored_tools.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.name.cmp(&b.2.name))
            });
            let tool_line = scored_tools
                .iter()
                .take(max_tools)
                .map(|(_, _, n)| {
                    let desc = n
                        .properties
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&n.label);
                    format!("{} ({})", n.name, format::truncate_clean(desc, 36))
                })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("- **可用工具**: {}\n", tool_line));
            score = score.saturating_add(15);
        } else {
            let tool_query = if query.is_empty() { "文件处理" } else { query };
            let mut cap_engine = crate::fact::CapabilityEngine::new();
            cap_engine.scan_host_paths_only();
            let res = cap_engine.query(tool_query);
            let has_direct_match = !res.all_matching_tools.is_empty();
            let fallback_tools = if has_direct_match {
                res.all_matching_tools
            } else {
                cap_engine.list_installed_tools(max_tools)
            };
            if !fallback_tools.is_empty() {
                let tool_line = fallback_tools
                    .iter()
                    .take(max_tools)
                    .map(|t| format!("{} ({})", t.tool_name, format::truncate_clean(&t.description, 36)))
                    .collect::<Vec<_>>()
                    .join(", ");
                if has_direct_match {
                    lines.push(format!("- **可用工具**: {}\n", tool_line));
                } else {
                    lines.push(format!("- **可用工具 (宿主机高频概览)**: {}\n", tool_line));
                }
                score = score.saturating_add(15);
            } else {
                lines.push("- **可用工具**: 未发现直接匹配工具（可用 `body_fact_query` 查询完整宿主机工具清单）\n".to_string());
            }
        }

        // 2. 活跃监听端口：优先消费 fact_nodes(port)，空库时回退物理探针（先按 port+process 去重后再截断）
        if !port_nodes.is_empty() {
            let mut seen_ports = std::collections::HashSet::new();
            let mut entries = Vec::new();
            for n in &port_nodes {
                let port_str = n
                    .properties
                    .get("port")
                    .and_then(|v| v.as_u64())
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| n.name.trim_start_matches("port:").to_string());
                let proc_name: String = n
                    .properties
                    .get("process_name")
                    .or_else(|| n.properties.get("process"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("未知")
                    .chars()
                    .take(20)
                    .collect();
                if seen_ports.insert((port_str.clone(), proc_name.clone())) {
                    entries.push(format!(":{} ({})", port_str, proc_name));
                    if entries.len() >= max_ports {
                        break;
                    }
                }
            }
            lines.push(format!("- **活跃端口**: {}\n", entries.join(", ")));
            score = score.saturating_add(10);
        } else {
            match FactFacade::query_ports() {
                Ok(ports) if !ports.is_empty() => {
                    let mut seen_ports = std::collections::HashSet::new();
                    let mut entries = Vec::new();
                    for p in ports {
                        let proc_name: String = p
                            .process_name
                            .as_deref()
                            .unwrap_or("未知")
                            .chars()
                            .take(20)
                            .collect();
                        if seen_ports.insert((p.port.to_string(), proc_name.clone())) {
                            entries.push(format!(":{} ({})", p.port, proc_name));
                            if entries.len() >= max_ports {
                                break;
                            }
                        }
                    }
                    lines.push(format!("- **活跃端口**: {}\n", entries.join(", ")));
                    score = score.saturating_add(10);
                }
                _ => {
                    lines.push("- **活跃端口**: 无监听信息\n".to_string());
                }
            }
        }

        // 3. 相关 Git 仓库/工程：优先消费 fact_nodes(project)，其次 assets FTS，避免派生 git 子进程扫盘
        if !proj_nodes.is_empty() {
            let mut scored_proj: Vec<(usize, &crate::storage::models::FactNodeRecord)> = proj_nodes
                .iter()
                .map(|n| {
                    let path_str = n
                        .properties
                        .get("canonical_path")
                        .or_else(|| n.properties.get("path"))
                        .and_then(|v| v.as_str())
                        .unwrap_or(&n.name);
                    let hay = format!(
                        "{} {} {}",
                        n.name.to_lowercase(),
                        path_str.to_lowercase(),
                        n.properties
                            .get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_lowercase()
                    );
                    let hits = q_terms.iter().filter(|t| hay.contains(*t)).count();
                    (hits, *n)
                })
                .collect();
            scored_proj.sort_by_key(|a| std::cmp::Reverse(a.0));
            let repo_line = scored_proj
                .iter()
                .take(max_repos)
                .map(|(_, n)| {
                    let path_str = n
                        .properties
                        .get("canonical_path")
                        .or_else(|| n.properties.get("path"))
                        .and_then(|v| v.as_str())
                        .unwrap_or(&n.name);
                    let cg = if n
                        .properties
                        .get("codegraph_ready")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        || std::path::Path::new(path_str).join(".codegraph").exists()
                    {
                        " [codegraph✓]"
                    } else {
                        ""
                    };
                    format!("{}{}", format::truncate_clean(path_str, 64), cg)
                })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("- **相关仓库**: {}\n", repo_line));
            score = score.saturating_add(15);
        } else if !q_lower.is_empty() {
            let mut opts = crate::scanner::AssetSearchOptions::new(query, 5);
            opts.hybrid = false;
            opts.include_links = false;
            if let Ok(hits) =
                crate::scanner::AssetSearchEngine::search(self.storage.provider().as_ref(), &opts)
            {
                let repos: Vec<_> = hits
                    .into_iter()
                    .map(|h| h.asset)
                    .filter(|a| a.asset_type == "project" || a.asset_type == "repo")
                    .collect();
                if !repos.is_empty() {
                    let repo_line = repos
                        .iter()
                        .take(max_repos)
                        .map(|a| format::truncate_clean(&a.path, 64))
                        .collect::<Vec<_>>()
                        .join(", ");
                    lines.push(format!("- **相关仓库**: {}\n", repo_line));
                    score = score.saturating_add(15);
                }
            }
        }

        // 4. 活跃动态任务（索引优先读取 active_processes 表，避免阻塞扫 /proc）
        if let Ok(procs) = self.storage.list_active_processes() {
            if !procs.is_empty() {
                let proc_line = procs
                    .iter()
                    .take(3)
                    .map(|p| format!("{} (PID {})", p.name, p.pid))
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!("- **活跃任务**: {}\n", proc_line));
            }
        }

        let section = format::truncate_to_budget_clean(lines.join(""), budget_tokens);
        (section, score.min(100))
    }

    // ── 偏好规约模块 ─────────────────────────────────────────────────────

    fn build_pref_section(&self, query: &str, budget_tokens: usize) -> (String, u8) {
        let conventions = ConventionsEngine::get_filtered_conventions(query);
        let placement_engine = PlacementEngine::new(self.storage.clone());
        let mut lines: Vec<String> = vec!["## 📐 工程偏好\n".to_string()];
        let mut score: u8 = 50;

        let conv_take = if budget_tokens <= 100 { 2 } else { 3 };
        let summary_chars = if budget_tokens <= 100 { 80 } else { 120 };

        // 核心工程纪律
        for conv in conventions.iter().take(conv_take) {
            let desc = format!("{}: {}", conv.rule_title, conv.requirement);
            let short = format::truncate_clean(&desc, 96);
            lines.push(format!("- {}\n", short));
            score = score.saturating_add(10);
        }

        // 放置规则摘要（从引擎获取核心规则提示）
        let rules_summary = placement_engine.get_rules_summary();
        if !rules_summary.is_empty() {
            lines.push(format!(
                "- **放置规则摘要**: {}\n",
                format::truncate_clean(&rules_summary, summary_chars)
            ));
            score = score.saturating_add(20);
        }

        let section = format::truncate_to_budget_clean(lines.join(""), budget_tokens);
        (section, score.min(100))
    }

    // ── 记忆经验模块 ─────────────────────────────────────────────────────

    fn build_memory_section(
        &self,
        query: &str,
        session_id: &str,
        budget_tokens: usize,
        active_cp: Option<&crate::storage::models::BodyCheckpointRecord>,
    ) -> (String, u8, RecallReceipt) {
        let mut lines: Vec<String> = vec!["## 🧠 相关历史经验\n".to_string()];
        let mut score: u8 = 40;
        let mut receipt = RecallReceipt::empty(
            query,
            session_id,
            budget_tokens,
            "memory_provider",
            "provider_search",
        );

        let Some(ref provider) = self.memory_provider else {
            lines.push("- 记忆模块未启用\n".to_string());
            let section = lines.join("");
            receipt.search.fallback_reason = Some("memory_provider_disabled".to_string());
            receipt.tokens_used = estimate_tokens(&section);
            return (section, score, receipt);
        };

        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_norm_keys: HashSet<String> = HashSet::new();
        let mut seen_targets: HashSet<String> = HashSet::new();
        let mut shown_count: usize = 0;
        let mut pending_delivered: Vec<(String, String, String, String, usize)> = Vec::new();

        let mut accept_memory = |id: &str, clean_text: &str| -> bool {
            if !id.is_empty() && seen_ids.contains(id) {
                return false;
            }
            let (norm_key, target_key) = format::memory_dedup_keys(clean_text);
            if !norm_key.is_empty() && seen_norm_keys.contains(&norm_key) {
                return false;
            }
            if let Some(ref tk) = target_key {
                if seen_targets.contains(tk) {
                    return false;
                }
            }
            if !id.is_empty() {
                seen_ids.insert(id.to_string());
            }
            if !norm_key.is_empty() {
                seen_norm_keys.insert(norm_key);
            }
            if let Some(tk) = target_key {
                seen_targets.insert(tk);
            }
            true
        };

        // 1. 历史决策（按 session_id 过滤）
        if !session_id.is_empty() {
            if let Ok(ctx) = provider.get_context(session_id) {
                receipt.search.raw_hit_count = receipt
                    .search
                    .raw_hit_count
                    .saturating_add(ctx.key_decisions.len());
                receipt.search.candidate_count = receipt
                    .search
                    .candidate_count
                    .saturating_add(ctx.key_decisions.len());
                let mut dec_shown = 0usize;
                for item in ctx.key_decisions.iter() {
                    if dec_shown >= 3 {
                        receipt.omitted.push(RecallOmittedItem {
                            id: item.id.clone(),
                            reason: "cap_limit".to_string(),
                            tokens_estimated: estimate_tokens(&item.content),
                        });
                        continue;
                    }
                    let clean = crate::scanner::metadata::PromptInjectionScanner::scan_and_sanitize(&item.content).sanitized;
                    if let Some(cp) = active_cp {
                        if format::is_memory_covered_by_checkpoint(&clean, cp) {
                            receipt.omitted.push(RecallOmittedItem {
                                id: item.id.clone(),
                                reason: "covered_by_active_capsule".to_string(),
                                tokens_estimated: estimate_tokens(&clean),
                            });
                            score = score.saturating_add(8);
                            continue;
                        }
                    }
                    if !accept_memory(&item.id, &clean) {
                        receipt.omitted.push(RecallOmittedItem {
                            id: item.id.clone(),
                            reason: "dedup_filtered".to_string(),
                            tokens_estimated: estimate_tokens(&clean),
                        });
                        continue;
                    }
                    shown_count += 1;
                    dec_shown += 1;
                    let preview = format::truncate_clean(&clean, 120);
                    let line = format!("{}. [决策] {}\n", shown_count, preview);
                    let est = estimate_tokens(&line);
                    pending_delivered.push((
                        item.id.clone(),
                        "decision".to_string(),
                        "standard".to_string(),
                        line.clone(),
                        est,
                    ));
                    lines.push(line);
                    score = score.saturating_add(10);
                }
            }
        }

        // 2. 语义搜索命中经验（结合 QueryPredictabilityGate 在常规 queries 优先利用睡眠压缩摘要）
        let search_query = if query.trim().is_empty() {
            active_cp
                .map(|cp| cp.goal_summary.trim())
                .filter(|g| !g.is_empty())
                .unwrap_or("agent body")
        } else {
            query
        };
        let filter = MemoryFilter {
            memory_type: None,
            tags: vec![],
            source_session: None,
            min_score: Some(0.1),
        };
        if let Ok(mut items) = provider.search(search_query, 20, Some(&filter)) {
            receipt.search.raw_hit_count =
                receipt.search.raw_hit_count.saturating_add(items.len());
            receipt.search.candidate_count =
                receipt.search.candidate_count.saturating_add(items.len());
            let summaries: Vec<String> = items
                .iter()
                .filter(|it| {
                    it.tags
                        .iter()
                        .any(|t| t == "sleep_compacted" || t == "sleep_summary")
                })
                .map(|it| it.content.clone())
                .collect();
            if !summaries.is_empty() {
                let s_refs: Vec<&str> = summaries.iter().map(|s| s.as_str()).collect();
                let dec = ext_mem_pg_tx::QueryPredictabilityGate::evaluate(
                    search_query,
                    &s_refs,
                    None,
                    false,
                );
                if !dec.bypass_compacted {
                    items.sort_by_key(|it| {
                        if it.tags.iter().any(|t| t == "sleep_compacted" || t == "sleep_summary") {
                            0u8
                        } else {
                            1u8
                        }
                    });
                }
            }
            let preview_chars = if budget_tokens <= 180 { 64 } else { 120 };
            let mut search_shown = 0usize;
            for item in items.iter() {
                if search_shown >= 5 {
                    receipt.omitted.push(RecallOmittedItem {
                        id: item.id.clone(),
                        reason: "cap_limit".to_string(),
                        tokens_estimated: estimate_tokens(&item.content),
                    });
                    continue;
                }
                let clean = crate::scanner::metadata::PromptInjectionScanner::scan_and_sanitize(&item.content).sanitized;
                if let Some(cp) = active_cp {
                    if format::is_memory_covered_by_checkpoint(&clean, cp) {
                        receipt.omitted.push(RecallOmittedItem {
                            id: item.id.clone(),
                            reason: "covered_by_active_capsule".to_string(),
                            tokens_estimated: estimate_tokens(&clean),
                        });
                        score = score.saturating_add(8);
                        continue;
                    }
                }
                if !accept_memory(&item.id, &clean) {
                    receipt.omitted.push(RecallOmittedItem {
                        id: item.id.clone(),
                        reason: "dedup_filtered".to_string(),
                        tokens_estimated: estimate_tokens(&clean),
                    });
                    continue;
                }
                shown_count += 1;
                search_shown += 1;
                let preview = format::truncate_clean(&clean, preview_chars);
                let score_str = item.score.map(|s| format!(" ({:.2})", s)).unwrap_or_default();
                let stale = crate::memory::revision::find_stale_file_evidences(&item.tags);
                let stale_badge = if stale.is_empty() {
                    String::new()
                } else {
                    format!(" [STALE_EVIDENCE: {}]", stale.join(", "))
                };
                let line = format!(
                    "{}. [{}]{}{} {}\n",
                    shown_count,
                    item.memory_type,
                    score_str,
                    stale_badge,
                    preview
                );
                let est = estimate_tokens(&line);
                pending_delivered.push((
                    item.id.clone(),
                    item.memory_type.clone(),
                    "standard".to_string(),
                    line.clone(),
                    est,
                ));
                lines.push(line);
                score = score.saturating_add(8);
            }
        }

        if lines.len() == 1 {
            lines.push("- 暂无相关历史经验\n".to_string());
        }

        let section = format::truncate_to_budget_clean(lines.join(""), budget_tokens);
        for (id, kind, detail_level, line, est) in pending_delivered {
            if section.contains(line.trim_end()) {
                receipt.delivered.push(RecallDeliveredItem {
                    id,
                    kind,
                    detail_level,
                    tokens_estimated: est,
                    fts_rank: None,
                    vec_rank: None,
                    rrf_score: None,
                });
            } else {
                receipt.omitted.push(RecallOmittedItem {
                    id,
                    reason: "budget_exceeded".to_string(),
                    tokens_estimated: est,
                });
            }
        }
        receipt.tokens_used = estimate_tokens(&section);
        (section, score.min(100), receipt)
    }

    // ── 生态按需路由模块 (Phase 16) ─────────────────────────────────────────

    fn build_ecosystem_section(&self, query: &str, budget_tokens: usize) -> String {
        if query.trim().is_empty() || budget_tokens < 100 {
            return String::new();
        }
        let router = crate::ecosystem::ContextBudgetRouter::new(self.storage.clone());
        let req = crate::ecosystem::ContextRouteRequest {
            intent: query.to_string(),
            budget_tokens,
            max_skills: 2,
            max_mcps: 2,
            max_services: 2,
        };
        match router.route(&req) {
            Ok(plan) if !plan.skills.is_empty() || !plan.mcps.is_empty() || !plan.services.is_empty() => {
                format!("\n{}", plan.markdown)
            }
            _ => String::new(),
        }
    }
}

// ─── Token 估算工具 ──────────────────────────────────────────────────────────

/// 统一分词估算：委托至 canonical `benchmark::provenance::estimate_tokens` (ASCII / 4, 中文 * 1.5)
pub fn estimate_tokens(text: &str) -> usize {
    crate::benchmark::provenance::estimate_tokens(text).max(0) as usize
}

// ─── 单元测试 ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;

    #[test]
    fn test_brief_fact_section_not_truncated_at_500_and_no_unobtainable_fallback() {
        let storage = Storage::open_in_memory().expect("in-memory");
        // 插入 510 个 file/project 节点以模拟超过 500 字典序阈值
        for idx in 0..510 {
            let id = format!("file:/tmp/filler_{idx:04}.rs");
            storage
                .upsert_fact_node(&crate::storage::models::FactNodeRecord {
                    id,
                    node_type: "file".to_string(),
                    name: format!("filler_{idx:04}.rs"),
                    label: "filler".to_string(),
                    properties: serde_json::json!({}),
                    updated_at: None,
                })
                .expect("upsert filler");
        }
        // 插入字典序在 500 之后的 tool 节点（包含未安装与已安装工具）
        storage
            .upsert_fact_node(&crate::storage::models::FactNodeRecord {
                id: "tool:uninstalled_tool".to_string(),
                node_type: "tool".to_string(),
                name: "uninstalled_tool".to_string(),
                label: "未安装测试工具".to_string(),
                properties: serde_json::json!({"binary_path": null, "description": "核心场景与效果无关工具"}),
                updated_at: None,
            })
            .expect("upsert uninstalled");
        storage
            .upsert_fact_node(&crate::storage::models::FactNodeRecord {
                id: "tool:rg".to_string(),
                node_type: "tool".to_string(),
                name: "rg".to_string(),
                label: "ripgrep".to_string(),
                properties: serde_json::json!({"binary_path": "/usr/bin/rg", "installed": true, "description": "高速文本搜索"}),
                updated_at: None,
            })
            .expect("upsert rg");

        let assembler = BriefAssembler::new(storage, None);
        let output = assembler
            .assemble(&BriefRequest {
                query: "agent-body 核心场景与效果".to_string(),
                session_id: "sess-brief-tool".to_string(),
                budget_tokens: 1200,
                ..Default::default()
            })
            .expect("assemble");
        assert!(!output.markdown.contains("无法获取"));
        assert!(!output.markdown.contains("uninstalled_tool"), "存在已安装工具时应过滤未安装工具:\n{}", output.markdown);
        assert!(output.markdown.contains("rg ("), "应优先输出已安装 tool:rg:\n{}", output.markdown);

        // 冷启动空库也绝不输出 "无法获取"
        let empty_assembler = make_assembler();
        let cold_out = empty_assembler
            .assemble(&BriefRequest {
                query: "完全无工具关键词的非能力意图".to_string(),
                session_id: "sess-cold".to_string(),
                budget_tokens: 1200,
                ..Default::default()
            })
            .expect("assemble cold");
        assert!(!cold_out.markdown.contains("无法获取"), "冷启动不应输出无法获取:\n{}", cold_out.markdown);
    }

    fn make_assembler() -> BriefAssembler {
        let storage = Storage::open_in_memory().expect("in-memory storage");
        BriefAssembler::new(storage, None)
    }

    #[test]
    fn test_estimate_tokens_ascii() {
        let text = "hello world this is a test of token estimation for ascii";
        let t = estimate_tokens(text);
        // 57 chars / 4 ≈ 14~15 tokens
        assert!(t > 10 && t < 25, "ASCII token 估算应合理，实际: {}", t);
    }

    #[test]
    fn test_estimate_tokens_chinese() {
        let text = "选用 Rust 编写高性能Agent 本体守护进程";
        let t = estimate_tokens(text);
        assert!(t > 5, "中文 token 估算应大于 5，实际: {}", t);
    }

    #[test]
    fn test_brief_assembly_no_memory_provider() {
        let assembler = make_assembler();
        let req = BriefRequest {
            query: "rust agent".to_string(),
            session_id: "sess-test-001".to_string(),
            budget_tokens: 1500,
            ..Default::default()
        };
        let output = assembler.assemble(&req).expect("assemble 应成功");
        assert!(!output.markdown.is_empty(), "简报不应为空");
        assert!(output.markdown.contains("Agent 本体开工简报"), "简报应包含标题");
        assert!(output.markdown.contains("🔧 宿主机事实"), "应包含事实模块");
        assert!(output.markdown.contains("📐 工程偏好"), "应包含偏好模块");
        assert!(output.markdown.contains("🧠 相关历史经验"), "应包含记忆模块");
        assert!(output.tokens_used > 0, "token 消耗应大于 0");
    }

    #[test]
    fn test_brief_quality_compute() {
        let q = BriefQuality::compute(80, 70, 90);
        // 80*30 + 70*40 + 90*30 = 2400 + 2800 + 2700 = 7900 / 100 = 79
        assert_eq!(q.overall, 79);
        assert_eq!(q.fact_coverage, 80);
        assert_eq!(q.memory_relevance, 70);
        assert_eq!(q.preference_compliance, 90);
    }

    #[test]
    fn test_brief_respects_token_budget() {
        let assembler = make_assembler();
        let req = BriefRequest {
            query: String::new(),
            session_id: String::new(),
            budget_tokens: 300, // 极小预算，测试截断
            ..Default::default()
        };
        let output = assembler.assemble(&req).expect("assemble 应成功");
        // 极小预算下也应生成合理简报
        assert!(!output.markdown.is_empty());
        // 严格端到端硬预算：实际估算消耗不得超过请求预算 300
        assert!(
            output.tokens_used <= 300,
            "token 消耗 {} 严禁超出 300 硬预算",
            output.tokens_used
        );
    }

    #[test]
    fn test_brief_with_memory_provider() {
        use crate::memory::builtin_provider::BuiltinMemoryProvider;
        use crate::memory::spi::MemoryItem;
        use std::sync::Arc;
        use std::collections::HashMap;

        let storage = Storage::open_in_memory().expect("in-memory");
        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));

        // 预植入一条记忆
        let item = MemoryItem {
            id: "mem-p4-001".to_string(),
            memory_type: "decision".to_string(),
            content: "Phase 4 决策：BriefAssembler 三模块优先级矩阵".to_string(),
            summary: Some("BriefAssembler 设计".to_string()),
            tags: vec!["brief".to_string(), "phase4".to_string()],
            source_agent: Some("test".to_string()),
            source_session: Some("sess-p4".to_string()),
            created_at: "2026-11-17 19:00:00".to_string(),
            score: Some(1.0),
            extra: HashMap::new(),
        };
        provider.store(&item).expect("store 应成功");

        let assembler = BriefAssembler::new(storage, Some(provider));
        let req = BriefRequest {
            query: "BriefAssembler".to_string(),
            session_id: "sess-p4".to_string(),
            budget_tokens: 1500,
            ..Default::default()
        };
        let output = assembler.assemble(&req).expect("assemble 应成功");
        assert!(output.markdown.contains("🧠 相关历史经验"), "应包含记忆模块");
        // 预植入的决策应出现在简报中
        assert!(
            output.markdown.contains("BriefAssembler") || output.markdown.contains("Phase 4"),
            "简报应包含预植入记忆内容"
        );
    }

    #[test]
    fn test_brief_index_first_uses_fact_nodes() {
        use crate::storage::models::FactNodeRecord;

        let storage = Storage::open_in_memory().expect("in-memory");
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "tool:rg".to_string(),
                node_type: "tool".to_string(),
                name: "rg".to_string(),
                label: "ripgrep".to_string(),
                properties: serde_json::json!({"description": "极速代码检索工具"}),
                updated_at: None,
            })
            .expect("upsert tool");
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "port:8765".to_string(),
                node_type: "port".to_string(),
                name: "port:8765".to_string(),
                label: "8765".to_string(),
                properties: serde_json::json!({"port": 8765, "process_name": "agent-body"}),
                updated_at: None,
            })
            .expect("upsert port");
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "project:agent-body".to_string(),
                node_type: "project".to_string(),
                name: "agent-body".to_string(),
                label: "agent-body".to_string(),
                properties: serde_json::json!({
                    "canonical_path": "/root/new/work/agent-body",
                    "description": "Agent 本体"
                }),
                updated_at: None,
            })
            .expect("upsert project");

        let assembler = BriefAssembler::new(storage, None);
        let output = assembler
            .assemble(&BriefRequest {
                query: "agent-body".to_string(),
                session_id: "sess-idx".to_string(),
                budget_tokens: 1500,
                ..Default::default()
            })
            .expect("assemble");

        assert!(output.markdown.contains("rg (极速代码检索工具)"));
        assert!(output.markdown.contains(":8765 (agent-body)"));
        assert!(output.markdown.contains("/root/new/work/agent-body"));
    }

    #[test]
    fn test_brief_includes_active_process_index() {
        use crate::storage::models::ActiveProcessRecord;

        let storage = Storage::open_in_memory().expect("in-memory");
        storage
            .replace_active_processes(&[ActiveProcessRecord {
                id: "proc-1234".to_string(),
                pid: 1234,
                name: "uvicorn".to_string(),
                command: "uvicorn app:main --port 8000".to_string(),
                owner: "user:digoal".to_string(),
                associated_path: None,
                listening_ports: vec![8000],
                status: "running".to_string(),
                cpu_pct: 1.0,
                mem_bytes: 1024 * 1024,
                gpu_allocated_mb: 0,
                started_at: None,
            }])
            .expect("replace active procs");

        let assembler = BriefAssembler::new(storage, None);
        let output = assembler
            .assemble(&BriefRequest {
                query: "uvicorn".to_string(),
                session_id: String::new(),
                budget_tokens: 1500,
                ..Default::default()
            })
            .expect("assemble");

        assert!(output.markdown.contains("活跃任务"));
        assert!(output.markdown.contains("uvicorn (PID 1234)"));
    }

    #[test]
    fn test_brief_memory_dedup_and_clean_truncation() {
        use crate::memory::builtin_provider::BuiltinMemoryProvider;
        use crate::memory::spi::MemoryItem;
        use std::collections::HashMap;
        use std::sync::Arc;

        let storage = Storage::open_in_memory().expect("in-memory");
        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));

        let samples = vec![
            (
                "mem-dup-1",
                "task",
                "会话 [7e171592-8786-4328-8bf1-8e5f593a260a] 完工环境总结 (dry_run: false):\n- 清理/待清理临时文件数: 0\n- 环境变更: agent-body",
                vec!["session".to_string(), "close".to_string()],
            ),
            (
                "mem-dup-2",
                "task",
                "会话 [7e171592-8786-4328-8bf1-8e5f593a260a] 完工环境总结 (dry_run: false):\n- 清理/待清理临时文件数: 0\n- 环境变更: agent-body",
                vec!["session".to_string(), "close".to_string()],
            ),
            (
                "mem-dup-sleep",
                "experience",
                "[sleep_summary:session] 会话 [7e171592-8786-4328-8bf1-8e5f593a260a] 完工环境总结 (dry_run: false) agent-body",
                vec!["sleep_summary".to_string()],
            ),
            (
                "mem-note-toml",
                "note",
                "产出文件 `/root/new/src/agent-body/config.example.toml` 摘要:\n# ======================\n# agent-body 配置示例说明",
                vec!["auto_sync".to_string()],
            ),
            (
                "mem-md-sleep",
                "experience",
                "[sleep_summary:md] 产出文件 `/root/new/src/agent-body/docs/src_doc/roadmap-phase80.md` 完成阶段80开发、测试与一等公民同步",
                vec!["sleep_summary".to_string()],
            ),
        ];

        for (id, mtype, content, tags) in samples {
            provider
                .store(&MemoryItem {
                    id: id.to_string(),
                    memory_type: mtype.to_string(),
                    content: content.to_string(),
                    summary: None,
                    tags,
                    source_agent: Some("test".to_string()),
                    source_session: None,
                    created_at: "2026-11-28 22:00:00".to_string(),
                    score: Some(1.0),
                    extra: HashMap::new(),
                })
                .expect("store sample");
        }

        assert_eq!(provider.search("", 10, None).expect("provider list").len(), 5);
        assert!(!provider.search("agent body", 10, None).expect("provider search").is_empty());
        let assembler = BriefAssembler::new(storage, Some(provider));
        let output = assembler
            .assemble(&BriefRequest {
                query: "agent body".to_string(),
                session_id: String::new(),
                budget_tokens: 1500,
                ..Default::default()
            })
            .expect("assemble");

        let mem_block = output
            .markdown
            .split("## 🧠 相关历史经验")
            .nth(1)
            .expect("memory section");
        let occ = mem_block
            .matches("7e171592-8786-4328-8bf1-8e5f593a260a")
            .count();
        assert_eq!(occ, 1, "同一会话总结与睡眠摘要应只出现 1 次:\n{}", mem_block);
        assert!(!mem_block.contains("==="), "不应包含装饰等号:\n{}", mem_block);
        assert!(
            mem_block.contains("roadmap-phase80.md`"),
            "反引号路径应完整闭合:\n{}",
            mem_block
        );
        assert!(mem_block.contains("1. ") && mem_block.contains("2. ") && mem_block.contains("3. "));
    }

    #[test]
    fn test_brief_hard_budget_and_redistribution_under_heavy_cjk_corpus() {
        use crate::memory::builtin_provider::BuiltinMemoryProvider;
        use crate::memory::spi::MemoryItem;
        use std::collections::HashMap;
        use std::sync::Arc;

        let storage = Storage::open_in_memory().expect("in-memory");
        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));
        for idx in 0..15 {
            provider
                .store(&MemoryItem {
                    id: format!("mem-cjk-{idx:02}"),
                    memory_type: "decision".to_string(),
                    content: format!(
                        "高密度中文关键架构决策 #{idx}：数据库并发控制与事务隔离策略必须在压力下严格守住预算。"
                    ),
                    summary: None,
                    tags: vec!["cjk".to_string(), "budget".to_string()],
                    source_agent: Some("test".to_string()),
                    source_session: None,
                    created_at: format!("2026-12-06 10:{:02}:00", idx),
                    score: Some(1.0),
                    extra: HashMap::new(),
                })
                .expect("store cjk memory");
        }

        let assembler = BriefAssembler::new(storage, Some(provider));
        for budget in [300usize, 600, 1200] {
            let output = assembler
                .assemble(&BriefRequest {
                    query: "高密度中文关键架构决策".to_string(),
                    session_id: "sess-heavy-cjk".to_string(),
                    budget_tokens: budget,
                    ..Default::default()
                })
                .expect("assemble");
            assert!(
                output.tokens_used <= budget,
                "budget={budget} 被突破，实际 {}",
                output.tokens_used
            );
            assert!(output.markdown.contains("Agent 本体开工简报"));
        }

        let out_1200 = assembler
            .assemble(&BriefRequest {
                query: "高密度中文关键架构决策".to_string(),
                session_id: "sess-heavy-cjk".to_string(),
                budget_tokens: 1200,
                ..Default::default()
            })
            .expect("assemble 1200");
        let mem_block = out_1200
            .markdown
            .split("## 🧠 相关历史经验")
            .nth(1)
            .expect("memory section");
        assert!(mem_block.contains("5. "), "未用预算再分配后应能容纳至少 5 条记忆:\n{}", mem_block);
    }

    #[test]
    fn test_brief_output_includes_redacted_recall_receipt() {
        use crate::memory::{BuiltinMemoryProvider, MemoryItem, MemoryProvider};
        use std::collections::HashMap;
        use std::sync::Arc;

        let storage = Storage::open_in_memory().expect("in-memory");
        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));
        for idx in 0..8 {
            provider
                .store(&MemoryItem {
                    id: format!("mem-receipt-{idx:02}"),
                    memory_type: "decision".to_string(),
                    content: format!(
                        "receipt attribution test unique token alpha_{idx}_guardrail database policy"
                    ),
                    summary: None,
                    tags: vec!["receipt".to_string()],
                    source_agent: Some("test".to_string()),
                    source_session: Some("sess-rcp".to_string()),
                    created_at: format!("2026-12-06 11:{:02}:00", idx),
                    score: Some(0.95),
                    extra: HashMap::new(),
                })
                .expect("store memory");
        }

        let assembler = BriefAssembler::new(storage, Some(provider));
        let secret_query = "alpha guardrail secret=token_xyz_42";
        let output = assembler
            .assemble(&BriefRequest {
                query: secret_query.to_string(),
                session_id: "sess-rcp".to_string(),
                budget_tokens: 900,
                ..Default::default()
            })
            .expect("assemble");

        assert_eq!(output.receipt.schema, crate::memory::RECALL_RECEIPT_SCHEMA);
        assert_eq!(
            output.receipt.query_sha256,
            crate::benchmark::provenance::sha256_hex(secret_query)
        );
        let rendered = output.receipt.render_markdown_block();
        assert!(!rendered.contains("token_xyz_42"));
        assert!(
            !output.receipt.delivered.is_empty() || !output.receipt.omitted.is_empty(),
            "receipt must trace delivered/omitted entries"
        );
    }

    #[test]
    fn test_brief_deduplicates_ports_before_truncation() {
        use crate::storage::models::FactNodeRecord;

        let storage = Storage::open_in_memory().expect("in-memory");
        for (id, name, port, proc_name) in [
            ("fn-port-22-v4", "port:22@0.0.0.0", 22u64, "sshd"),
            ("fn-port-22-v6", "port:22@[::]", 22u64, "sshd"),
            ("fn-port-139-v4", "port:139@0.0.0.0", 139u64, "smbd"),
            ("fn-port-139-v6", "port:139@[::]", 139u64, "smbd"),
            ("fn-port-8756", "port:8756@0.0.0.0", 8756u64, "agent-body"),
        ] {
            storage
                .upsert_fact_node(&FactNodeRecord {
                    id: id.to_string(),
                    node_type: "port".to_string(),
                    name: name.to_string(),
                    label: format!("{}:{} ({})", proc_name, port, name),
                    properties: serde_json::json!({
                        "port": port,
                        "process_name": proc_name,
                    }),
                    updated_at: Some("2026-12-11T00:00:00Z".to_string()),
                })
                .expect("upsert port");
        }

        let assembler = BriefAssembler::new(storage, None);
        let output = assembler
            .assemble(&BriefRequest {
                query: "check port".to_string(),
                session_id: "sess-port-dedup".to_string(),
                budget_tokens: 900,
                ..Default::default()
            })
            .expect("assemble");

        let port_line = output
            .markdown
            .lines()
            .find(|l| l.contains("**活跃端口**"))
            .expect("must contain active ports line");
        assert_eq!(port_line.matches(":22 (sshd)").count(), 1);
        assert_eq!(port_line.matches(":139 (smbd)").count(), 1);
        assert!(port_line.contains(":8756 (agent-body)"));

        let header_line = output
            .markdown
            .lines()
            .find(|l| l.contains("**质量分**:"))
            .expect("must contain quality line");
        assert!(!header_line.contains("CST"), "must use ISO offset instead of hardcoded CST: {header_line}");
        assert!(header_line.contains("(Fact "), "must show Fact sub-score: {header_line}");
        assert!(header_line.contains(" · Mem "), "must show Mem sub-score: {header_line}");
        assert!(header_line.contains(" · Pref "), "must show Pref sub-score: {header_line}");
    }

    #[test]
    fn test_brief_kv_cache_prefix_order_and_capsule_dedup() {
        use crate::body::{ContinuityInput, ContinuityManager};
        use crate::memory::builtin_provider::BuiltinMemoryProvider;
        use crate::memory::spi::MemoryItem;
        use std::collections::HashMap;
        use std::sync::Arc;

        let storage = Storage::open_in_memory().expect("in-memory");
        let cp = ContinuityManager::save_capsule(
            &storage,
            ContinuityInput {
                from_brain: "claude".to_string(),
                session_id: "sess-kv-dedup".to_string(),
                goal_summary: "完成 P0 蒸馏与 KV-Cache 稳定化".to_string(),
                active_files: vec!["src/brief/assembler.rs".to_string()],
                active_locks: vec![],
                verified_facts: vec![
                    "已完成 distill_profiles 语义折叠回归测试 100% 通过".to_string(),
                ],
                open_blockers: vec![],
                next_step_hint: "继续推进 failure_harvest".to_string(),
                token_budget: Some(240),
                workspace_root: None,
            },
        )
        .expect("save capsule");

        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));
        provider
            .store(&MemoryItem {
                id: "mem-dup-cap".to_string(),
                memory_type: "fact".to_string(),
                content: "已完成 distill_profiles 语义折叠回归测试 100% 通过".to_string(),
                summary: Some("distill_profiles".to_string()),
                tags: vec!["distill".to_string()],
                source_agent: Some("test".to_string()),
                source_session: Some("sess-kv-dedup".to_string()),
                created_at: "2026-12-26 16:00:00".to_string(),
                score: Some(1.0),
                extra: HashMap::new(),
            })
            .expect("store dup");
        provider
            .store(&MemoryItem {
                id: "mem-unique".to_string(),
                memory_type: "decision".to_string(),
                content: "独立架构约束：core MCP schema 保持 3589 字节不膨胀".to_string(),
                summary: Some("core schema freeze".to_string()),
                tags: vec!["mcp".to_string()],
                source_agent: Some("test".to_string()),
                source_session: Some("sess-kv-dedup".to_string()),
                created_at: "2026-12-26 16:05:00".to_string(),
                score: Some(0.9),
                extra: HashMap::new(),
            })
            .expect("store unique");

        let assembler = BriefAssembler::new(storage, Some(provider));
        let output = assembler
            .assemble(&BriefRequest {
                query: "distill_profiles".to_string(),
                session_id: "sess-kv-dedup".to_string(),
                budget_tokens: 1500,
                ..Default::default()
            })
            .expect("assemble");

        let header_line = output
            .markdown
            .lines()
            .find(|l| l.contains("**质量分**:"))
            .expect("header");
        assert!(
            !header_line.contains("**时间**:"),
            "volatile timestamp must not sit in static prefix header: {header_line}"
        );
        let pos_fact = output.markdown.find("## 🔧 宿主机事实").expect("fact");
        let pos_pref = output.markdown.find("## 📐 工程偏好").expect("pref");
        let pos_mem = output.markdown.find("## 🧠 相关历史经验").expect("mem");
        let pos_ts = output.markdown.find("_生成锚点:").expect("tail ts");
        assert!(pos_fact < pos_pref && pos_pref < pos_mem && pos_mem < pos_ts);

        assert_eq!(output.active_capsule_id.as_deref(), Some(cp.checkpoint_id.as_str()));
        assert!(
            output
                .receipt
                .omitted
                .iter()
                .any(|o| o.id == "mem-dup-cap" && o.reason == "covered_by_active_capsule"),
            "expected duplicate memory omitted as covered_by_active_capsule: {:?}",
            output.receipt.omitted
        );
        assert!(
            output.markdown.contains("core MCP schema"),
            "unique memory must remain in brief:\n{}",
            output.markdown
        );
    }

    #[test]
    fn test_brief_static_prefix_invariant_across_sessions_and_memory_scores() {
        use crate::memory::builtin_provider::BuiltinMemoryProvider;
        use crate::memory::spi::MemoryItem;
        use std::collections::HashMap;
        use std::sync::Arc;

        let storage = Storage::open_in_memory().expect("in-memory");
        let provider = Arc::new(BuiltinMemoryProvider::new(storage.clone()));
        let assembler = BriefAssembler::new(storage, Some(provider.clone()));

        let out_a = assembler
            .assemble(&BriefRequest {
                query: "kv-cache stability".to_string(),
                session_id: "sess-alpha-111".to_string(),
                budget_tokens: 1200,
                ..Default::default()
            })
            .expect("assemble a");

        provider
            .store(&MemoryItem {
                id: "mem-kv-hit-1".to_string(),
                memory_type: "decision".to_string(),
                content: "kv-cache stability requires immutable static prefix before volatile footer".to_string(),
                summary: Some("kv-cache stability rule".to_string()),
                tags: vec!["kv-cache".to_string()],
                source_agent: Some("test".to_string()),
                source_session: Some("sess-beta-222".to_string()),
                created_at: "2026-12-27 10:00:00".to_string(),
                score: Some(0.95),
                extra: HashMap::new(),
            })
            .expect("store memory");

        let out_b = assembler
            .assemble(&BriefRequest {
                query: "kv-cache stability".to_string(),
                session_id: "sess-beta-222".to_string(),
                budget_tokens: 1200,
                ..Default::default()
            })
            .expect("assemble b");

        let split_a = out_a.markdown.find("## 🧠").expect("mem heading a");
        let split_b = out_b.markdown.find("## 🧠").expect("mem heading b");
        assert_eq!(
            &out_a.markdown[..split_a],
            &out_b.markdown[..split_b],
            "static prefix (header + fact + pref) must be byte-identical across sessions"
        );

        let footer_a = out_a
            .markdown
            .lines()
            .find(|l| l.contains("**质量分**:"))
            .expect("footer a");
        let footer_b = out_b
            .markdown
            .lines()
            .find(|l| l.contains("**质量分**:"))
            .expect("footer b");
        assert!(footer_a.contains("sess-alpha-111"));
        assert!(footer_b.contains("sess-beta-222"));
        assert_ne!(footer_a, footer_b);
    }

    #[test]
    fn test_brief_isolates_active_capsule_by_workspace_root() {
        use crate::body::{ContinuityInput, ContinuityManager};
        let storage = Storage::open_in_memory().expect("in-memory");
        let cp = ContinuityManager::save_capsule(
            &storage,
            ContinuityInput {
                from_brain: "claude".to_string(),
                session_id: "sess-ws-a".to_string(),
                goal_summary: "PROJECT_A_ONLY_SECRET_GOAL".to_string(),
                active_files: vec!["src/a.rs".to_string()],
                active_locks: vec![],
                verified_facts: vec!["fact a".to_string()],
                open_blockers: vec![],
                next_step_hint: "next a".to_string(),
                token_budget: Some(240),
                workspace_root: Some("/tmp/agent-body-ws-proj-a".to_string()),
            },
        )
        .expect("save capsule");

        let assembler = BriefAssembler::new(storage, None);

        let out_b = assembler
            .assemble(&BriefRequest {
                query: "hello".to_string(),
                session_id: "sess-ws-b".to_string(),
                budget_tokens: 1500,
                workspace_root: Some("/tmp/agent-body-ws-proj-b".to_string()),
            })
            .expect("assemble b");
        assert!(
            out_b.active_capsule_id.is_none(),
            "checkpoint from proj-a must not leak into proj-b"
        );
        assert!(
            !out_b.markdown.contains("PROJECT_A_ONLY_SECRET_GOAL"),
            "proj-a goal must not appear in proj-b brief:\n{}",
            out_b.markdown
        );

        let out_a = assembler
            .assemble(&BriefRequest {
                query: "hello".to_string(),
                session_id: "sess-ws-a2".to_string(),
                budget_tokens: 1500,
                workspace_root: Some("/tmp/agent-body-ws-proj-a".to_string()),
            })
            .expect("assemble a");
        assert_eq!(out_a.active_capsule_id.as_deref(), Some(cp.checkpoint_id.as_str()));
        assert!(out_a.markdown.contains("PROJECT_A_ONLY_SECRET_GOAL"));
    }
}
