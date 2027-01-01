//! 情境简报四段构建器：Fact / Pref / Memory / Ecosystem（从 `brief/assembler.rs` 拆分）。

use std::collections::HashSet;

use crate::brief::assembler::{estimate_tokens, BriefAssembler};
use crate::brief::format;
use crate::fact::FactFacade;
use crate::memory::{MemoryFilter, RecallDeliveredItem, RecallOmittedItem, RecallReceipt};
use crate::placement::conventions::ConventionsEngine;
use crate::placement::PlacementEngine;

impl BriefAssembler {
    // ── 事实模块（Index-First：优先读取 fact_nodes / assets 持久化索引） ────────

    pub(super) fn build_fact_section(&self, query: &str, budget_tokens: usize) -> (String, u8) {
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

    pub(super) fn build_pref_section(&self, query: &str, budget_tokens: usize) -> (String, u8) {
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

    pub(super) fn build_memory_section(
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

    pub(super) fn build_ecosystem_section(&self, query: &str, budget_tokens: usize) -> String {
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
