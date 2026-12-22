use std::path::PathBuf;
use serde_json::Value;
use anyhow::{bail, Result};
use crate::placement::{PlacementEngine, PlacementRequest};
use crate::scanner::Scanner;
use crate::env::EnvCollector;
use crate::memory::MemoryManager;
use crate::links::LinksEngine;
use crate::changes::ChangesEngine;
use crate::brief::{BriefAssembler, BriefRequest};
use std::sync::Arc;


use super::McpToolRegistry;

impl McpToolRegistry {
    pub(super) fn call_core_tool(&self, name: &str, args: &Value) -> Option<Result<String>> {
        if !matches!(name, "body_brief" | "body_placement_suggest" | "body_placement_rules" | "body_asset_search" | "body_asset_register" | "body_asset_scan" | "body_env_processes" | "body_env_show" | "body_memory_add" | "body_memory_search" | "body_links_query" | "body_links_visualize" | "body_changes_since" | "body_port_check" | "body_links_impact" | "body_links_audit" | "body_codegraph_bridge") {
            return None;
        }
        Some(self.call_core_tool_inner(name, args))
    }

    fn call_core_tool_inner(&self, name: &str, args: &Value) -> Result<String> {
        match name {
            "body_brief" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let session_id = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let budget_tokens = args.get("budget_tokens").and_then(|v| v.as_u64()).unwrap_or(1500) as usize;
                let include_receipt = args.get("include_receipt").and_then(|v| v.as_bool()).unwrap_or(false);
                let mode = cfg.effective_runtime_mode();
                if mode == crate::config::RuntimeMode::Bypass {
                    crate::body::ShadowAbEngine::record_bypass_event(
                        &self.storage,
                        "mcp",
                        "body_brief",
                        &session_id,
                        &query,
                    );
                    return Ok("[agent-body runtime.mode=bypass] 已旁路开工上下文注入，请按原生方式直接探索宿主机。".to_string());
                }

                let provider = cfg.build_memory_provider(self.storage.clone());
                let assembler = BriefAssembler::new(self.storage.clone(), Some(provider));
                let req = BriefRequest {
                    query,
                    session_id,
                    budget_tokens,
                };
                let output = assembler.assemble(&req)?;
                if mode == crate::config::RuntimeMode::ShadowAb && cfg.runtime.shadow_primary == "live" {
                    return Ok(format!(
                        "[agent-body runtime.mode=shadow_ab | shadow_primary=live] 本次简报已旁路注入（后台已采集 {} tokens 对比快照）。",
                        output.tokens_used
                    ));
                }
                let mut text = output.markdown;
                if include_receipt {
                    text.push_str(&output.receipt.render_markdown_block());
                }
                Ok(text)
            }

            "body_placement_suggest" => {
                let engine = PlacementEngine::new(self.storage.clone());
                let object_type = args
                    .get("object_type")
                    .or_else(|| args.get("type"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Missing required parameter 'object_type' (expected one of: project, script, skill, note, tmp, src, other)"
                        )
                    })?
                    .to_string();
                let name_arg = args.get("name").and_then(|v| v.as_str()).unwrap_or("unnamed").to_string();
                let intent = args.get("intent").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let security_level = args.get("security_level").and_then(|v| v.as_str()).unwrap_or("internal").to_string();

                let req = PlacementRequest {
                    object_type,
                    name: name_arg,
                    intent,
                    tags: vec![],
                    security_level,
                };
                let suggestion = engine.suggest(&req)?;

                let mut out = String::new();
                out.push_str("=== Agent 本体对象放置建议 ===\n");
                out.push_str(&format!("推荐目标路径: {:?}\n", suggestion.suggested_path));
                out.push_str(&format!("命中规范规则: {}\n", suggestion.rule_matched));
                out.push_str(&format!("规则理由:     {}\n", suggestion.reason));
                out.push_str(&format!("命名建议:     {}\n", suggestion.naming_convention));
                out.push_str(&format!("冲突状态:     {}\n", if suggestion.conflict_detected { "⚠️ 路径已存在冲突！" } else { "✅ 路径空闲可用" }));
                if !suggestion.artifact_warnings.is_empty() {
                    out.push_str("多 Agent 资产碰撞/防重告警:\n");
                    for w in &suggestion.artifact_warnings {
                        out.push_str(&format!("  ! {}\n", w));
                    }
                }
                out.push_str("伴随开发与安全指引:\n");
                for g in suggestion.guidelines {
                    out.push_str(&format!("  * {}\n", g));
                }
                Ok(out)
            }

            "body_placement_rules" => {
                let rules = self.storage.get_placement_rules()?;
                let mut out = format!("当前生效的宿主机目录放置规范 (共 {} 条):\n", rules.len());
                for r in rules {
                    out.push_str(&format!("  - [{}] {} -> {} (优先级 {})\n", r.rule_name, r.pattern_type, r.target_base_dir, r.priority));
                    if let Some(desc) = r.description {
                        out.push_str(&format!("    说明: {}\n", desc));
                    }
                }
                Ok(out)
            }

            "body_asset_search" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
                let budget_tokens = args
                    .get("budget_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1200) as usize;
                let explicit_detail = args
                    .get("detail_level")
                    .and_then(|v| v.as_str())
                    .is_some();
                let detail = crate::scanner::DetailLevel::from_str_opt(
                    args.get("detail_level").and_then(|v| v.as_str()),
                );
                let mut search_opts = crate::scanner::AssetSearchOptions::new(query, limit);
                search_opts.modality = args.get("modality").and_then(|v| v.as_str()).map(str::to_string);
                search_opts.asset_type = args.get("asset_type").and_then(|v| v.as_str()).map(str::to_string);
                search_opts.domain = args.get("domain").and_then(|v| v.as_str()).map(str::to_string);
                search_opts.kv_key = args.get("kv_key").and_then(|v| v.as_str()).map(str::to_string);
                search_opts.kv_value = args.get("kv_value").and_then(|v| v.as_str()).map(str::to_string);
                search_opts.kv_filter = args.get("kv_filter").and_then(|v| v.as_str()).map(str::to_string);
                if let Some(hops) = args.get("graph_hops").and_then(|v| v.as_u64()) {
                    search_opts.graph_hops = (hops as usize).min(2);
                }
                if let Some(fz) = args.get("fuzzy").and_then(|v| v.as_bool()) {
                    search_opts.fuzzy = fz;
                }
                if let Some(fi) = args.get("use_fuzzy_index").and_then(|v| v.as_bool()) {
                    search_opts.use_fuzzy_index = fi;
                }
                if let Some(hy) = args.get("hybrid").and_then(|v| v.as_bool()) {
                    search_opts.hybrid = hy;
                }
                if let Some(sc) = args.get("scope_path").and_then(|v| v.as_str()) {
                    let trimmed = sc.trim();
                    if !trimmed.is_empty() {
                        search_opts.scope_path = Some(trimmed.to_string());
                    }
                }
                if let Some(lk) = args.get("include_links").and_then(|v| v.as_bool()) {
                    search_opts.include_links = lk;
                }
                if let Some(seg) = args.get("include_segments").and_then(|v| v.as_bool()) {
                    search_opts.include_segments = seg;
                }
                let cfg = crate::config::Config::load_effective_or_default();
                match cfg.effective_runtime_mode() {
                    crate::config::RuntimeMode::Bypass => {
                        let roots = cfg.effective_workspace_roots();
                        let (hits, _, _) = crate::body::ShadowAbEngine::run_live_workspace_search(
                            &roots,
                            &cfg.assets.ignore_patterns,
                            query,
                            limit,
                            cfg.runtime.shadow_max_live_ms,
                        );
                        crate::body::ShadowAbEngine::record_bypass_event(
                            &self.storage,
                            "mcp",
                            "body_asset_search",
                            "mcp-live",
                            query,
                        );
                        let raw_hits = crate::body::ShadowAbEngine::format_live_hits_text(&hits, query);
                        if budget_tokens > 0 {
                            Ok(crate::brief::truncate_to_budget_clean(raw_hits, budget_tokens))
                        } else {
                            Ok(raw_hits)
                        }
                    }
                    crate::config::RuntimeMode::ShadowAb => {
                        let ab_opts = crate::body::AbCompareOptions {
                            scope_path: search_opts.scope_path.clone(),
                            hybrid: search_opts.hybrid,
                            fuzzy: search_opts.fuzzy,
                            use_fuzzy_index: search_opts.use_fuzzy_index,
                            graph_hops: search_opts.graph_hops,
                            include_links: search_opts.include_links,
                            modality: search_opts.modality.clone(),
                            asset_type: search_opts.asset_type.clone(),
                            domain: search_opts.domain.clone(),
                            kv_filter: search_opts.kv_filter.clone(),
                            auto_heal: cfg.runtime.auto_heal_on_hindering,
                        };
                        let rep = crate::body::ShadowAbEngine::compare_asset_search_detailed(
                            &self.storage,
                            &cfg,
                            query,
                            limit,
                            &ab_opts,
                            "mcp-live",
                        )?;
                        let cmp = rep.comparison;
                        let body_hits = rep.healed_records;
                        let live_hits: Vec<crate::body::LiveAssetHit> = rep
                            .live_hits
                            .into_iter()
                            .map(|h| crate::body::LiveAssetHit {
                                path: h.path,
                                snippet: match (h.line_number, h.snippet.is_empty()) {
                                    (Some(ln), false) => format!("L{}: {}", ln, h.snippet),
                                    _ => h.snippet,
                                },
                                match_score: h.match_score,
                            })
                            .collect();
                        let mut out = if cfg.runtime.shadow_primary == "live" {
                            crate::body::ShadowAbEngine::format_live_hits_text(&live_hits, query)
                        } else {
                            let mut buf = format!("资产搜索匹配结果 (共 {} 条, detail={:?}):\n", body_hits.len(), detail);
                            for a in &body_hits {
                                buf.push_str(&crate::scanner::format_asset_line(a, detail));
                                buf.push('\n');
                            }
                            if budget_tokens > 0
                                && !explicit_detail
                                && detail != crate::scanner::DetailLevel::Micro
                                && crate::brief::estimate_tokens(&buf) > budget_tokens
                            {
                                let mut micro_buf = format!(
                                    "资产搜索匹配结果 (共 {} 条, detail=Micro/JIT):\n",
                                    body_hits.len()
                                );
                                for a in &body_hits {
                                    micro_buf.push_str(&crate::scanner::format_asset_line(
                                        a,
                                        crate::scanner::DetailLevel::Micro,
                                    ));
                                    micro_buf.push('\n');
                                }
                                buf = micro_buf;
                            }
                            buf
                        };
                        out.push_str(&format!(
                            "[shadow_ab: verdict={}, live={}μs/{}hits, body={}μs/{}hits, recall={:.1}%]\n",
                            cmp.verdict, cmp.live_elapsed_us, cmp.live_hit_count, cmp.body_elapsed_us, cmp.body_hit_count, cmp.recall_vs_live_pct
                        ));
                        if budget_tokens > 0 {
                            Ok(crate::brief::truncate_to_budget_clean(out, budget_tokens))
                        } else {
                            Ok(out)
                        }
                    }
                    crate::config::RuntimeMode::BodyOnly => {
                        let hits = crate::scanner::AssetSearchEngine::search(
                            self.storage.provider().as_ref(),
                            &search_opts,
                        )?;
                        let mut rendered = crate::scanner::format_search_results(&hits, detail);
                        if budget_tokens > 0 {
                            if !explicit_detail
                                && detail != crate::scanner::DetailLevel::Micro
                                && crate::brief::estimate_tokens(&rendered) > budget_tokens
                            {
                                rendered = crate::scanner::format_search_results(
                                    &hits,
                                    crate::scanner::DetailLevel::Micro,
                                );
                            }
                            rendered = crate::brief::truncate_to_budget_clean(rendered, budget_tokens);
                        }
                        Ok(rendered)
                    }
                }
            }

            "body_asset_register" => {
                let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
                if path.is_empty() {
                    bail!("缺少必填参数 path（资产绝对路径不能为空）");
                }
                let tags = args.get("tags").map(|v| match v {
                    serde_json::Value::Array(arr) => arr
                        .iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect(),
                    serde_json::Value::String(s) => s
                        .split(',')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(str::to_string)
                        .collect(),
                    _ => Vec::new(),
                });
                let req = crate::fact::ManualAssetUpsertRequest {
                    path: path.to_string(),
                    asset_type: args
                        .get("type")
                        .or_else(|| args.get("asset_type"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    owner: args.get("owner").and_then(|v| v.as_str()).map(str::to_string),
                    security_level: args
                        .get("security_level")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    scan_tier: args
                        .get("scan_tier")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    status: args.get("status").and_then(|v| v.as_str()).map(str::to_string),
                    description: args
                        .get("description")
                        .or_else(|| args.get("desc"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    usage: args.get("usage").and_then(|v| v.as_str()).map(str::to_string),
                    tags,
                    desc_kv: args.get("desc_kv").cloned(),
                    merge: args.get("merge").and_then(|v| v.as_bool()),
                    fencing_token: args.get("fencing_token").and_then(|v| v.as_u64()),
                    holder_agent: args
                        .get("holder_agent")
                        .or_else(|| args.get("agent_id"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    channel: Some("mcp".to_string()),
                };
                let rep = crate::fact::FactManualEntryService::upsert_asset(
                    self.storage.provider().as_ref(),
                    req,
                )?;
                Ok(format!(
                    "✅ 资产登记成功: {} [{}] (id={}, mode={}, annotation_status=manual, disk_exists={})",
                    rep.record.path,
                    rep.record.asset_type,
                    rep.record.id,
                    if rep.created {
                        "created"
                    } else if rep.merged {
                        "merged"
                    } else {
                        "replaced"
                    },
                    rep.disk_exists
                ))
            }

            "body_asset_scan" => {
                let path_str = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
                if path_str.is_empty() {
                    bail!("缺少必填参数 path（扫描目录不能为空）");
                }
                let enrich = args.get("enrich_with_ollama").and_then(|v| v.as_bool()).unwrap_or(false);
                let mine_kg = args.get("mine_knowledge").and_then(|v| v.as_bool()).unwrap_or(false);
                let extract_kh = args.get("extract_knowhow").and_then(|v| v.as_bool()).unwrap_or(false);
                let backfill_mm = args.get("backfill_multimodal").and_then(|v| v.as_bool()).unwrap_or(false);
                let enrich_limit = args.get("enrich_limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;

                let scanner = Scanner::new(self.storage.clone())?;
                let report = scanner.scan_path(&PathBuf::from(path_str))?;

                let mut out = format!("分级颗粒度扫描报告 ({:?}):\n", path_str);
                out.push_str(&format!("  - 扫描目录数:       {}\n", report.scanned_dirs));
                out.push_str(&format!("  - 深层索引文件数:   {} (已完成 L1 确定性元数据提取)\n", report.deep_indexed_files));
                out.push_str(&format!("  - 黑名单阻断目录数: {}\n", report.shallow_blocked_dirs.len()));
                for b in report.shallow_blocked_dirs {
                    out.push_str(&format!("    ★ [Shallow 阻断] {} ({})\n", b.path, b.reason));
                }
                if enrich {
                    let annotator = crate::scanner::OllamaAnnotator::with_default_config(self.storage.clone());
                    let er = annotator.enrich_pending_assets(enrich_limit, Some(path_str))?;
                    out.push_str(&format!(
                        "  - Ollama L2 精炼:   模型={} | 在线={} | 成功={}/{} (耗时 {}ms)\n",
                        er.model_used, er.ollama_available, er.enriched_count, er.total_candidates, er.elapsed_ms
                    ));
                    for s in er.samples {
                        out.push_str(&format!("    🤖 [{}] {} -> {} (入口: {})\n", s.domain, s.path, s.purpose, s.entry_point));
                    }
                }
                if mine_kg {
                    let cfg = crate::config::Config::load_effective_or_default();
                    let kg = crate::fact::KnowledgeGraphBuilder::mine_from_storage(&self.storage, &cfg.knowledge_graph)?;
                    out.push_str(&format!("  - L1 Know-How 建网: 文档={} 章节={} 概念={} PMI边={}\n", kg.docs_indexed, kg.sections_created, kg.terms_created, kg.pmi_edges));
                }
                if extract_kh {
                    let cfg = crate::config::Config::load_effective_or_default();
                    let kh = crate::fact::KnowHowExtractor::extract_from_storage(&self.storage, &cfg.annotation, &cfg.knowledge_graph, enrich_limit.clamp(1, 20), Some(path_str))?;
                    out.push_str(&format!("  - L2 Know-How 抽取: model={} 章节={} 原文锚定={}/{} 幻觉拦截={} 新增边={}\n", kh.model_used, kh.sections_scanned, kh.triples_grounded, kh.triples_extracted, kh.hallucinations_rejected, kh.edges_created));
                }
                if backfill_mm {
                    let bf = crate::scanner::backfill_multimodal_assets(&self.storage, 200, Some(path_str))?;
                    out.push_str(&format!("  - 多模态增量回填: scanned={} upgraded={} skipped={}\n", bf.scanned, bf.upgraded, bf.skipped_existing));
                }
                Ok(out)
            }

            "body_env_processes" => {
                let collector = EnvCollector::new(self.storage.clone());
                let procs = collector.collect_and_sync_processes()?;
                let mut out = format!("当前活跃动态任务进程 (共 {} 个):\n", procs.len());
                for p in procs {
                    let mem_mb = p.mem_bytes as f64 / (1024.0 * 1024.0);
                    out.push_str(&format!("  - [PID {}] {} (CPU {:.1}%, 内存 {:.1}MB) [{}] -> {}\n", p.pid, p.name, p.cpu_pct, mem_mb, p.owner, p.command));
                }
                Ok(out)
            }

            "body_env_show" => {
                let collector = EnvCollector::new(self.storage.clone());
                let s = collector.collect_system_summary();
                let mut out = String::new();
                out.push_str("=== 系统与硬件规格 ===\n");
                out.push_str(&format!("OS:     {}\n", s.os_name));
                out.push_str(&format!("Kernel: {}\n", s.kernel_version));
                out.push_str(&format!("CPU:    {} 核心 ({})\n", s.cpu_cores, s.cpu_brand));
                out.push_str(&format!("Memory: {} MB 总量 (已用: {} MB, {:.1}%)\n", s.total_memory_mb, s.used_memory_mb, s.memory_used_pct));
                for d in s.disks {
                    out.push_str(&format!("Disk:   {:<10} 总计 {:.1} GB / 可用 {:.1} GB\n", d.mount_point, d.total_space_gb, d.available_space_gb));
                }
                Ok(out)
            }

            "body_memory_add" => {
                let mm = MemoryManager::new(self.storage.clone());
                let mem_type = args
                    .get("type")
                    .or_else(|| args.get("memory_type"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("decision");
                let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("").trim();
                if content.is_empty() {
                    bail!("缺少必填参数 content（记忆正文不能为空）");
                }
                let summary = args.get("summary").and_then(|v| v.as_str());
                let expires_at = args.get("expires_at").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
                let fact_key = args.get("fact_key").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
                let explicit_evidence_tier = args.get("evidence_tier").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
                let evidence_tier = explicit_evidence_tier.unwrap_or("L3_SEMANTIC");
                let expected_epoch = args.get("expected_epoch").and_then(|v| v.as_i64());
                let tenant_scope = args.get("tenant_scope").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
                let supersedes_id = args
                    .get("supersedes_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let expected_version = super::parse_optional_expected_version(args)?;
                let evidence_refs: Vec<String> = match args.get("evidence_refs") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(items)) => items
                        .iter()
                        .filter_map(|it| it.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect(),
                    Some(_) => bail!("evidence_refs 必须为字符串数组"),
                };

                let cfg = crate::config::Config::load_effective_or_default();
                let is_pg_provider = cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx");
                if is_pg_provider
                    || fact_key.is_some()
                    || expected_epoch.is_some()
                    || !tenant_scope.is_empty()
                {
                    let pg_err: Option<String> = match cfg.build_tx_memory_provider(self.storage.clone()) {
                        Ok(tx_prov) => match tx_prov.tx_health() {
                            Ok(health) if health.connected => {
                                if expires_at.is_some() {
                                    bail!("expires_at 暂不支持 pg_tx 写入，请使用内置记忆存储");
                                }
                                if supersedes_id.is_some() || expected_version.is_some() {
                                    bail!("supersedes_id/expected_version 暂不支持 pg_tx 写入，请改用 fact_key + expected_epoch 或内置记忆存储");
                                }
                                let fk = fact_key
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("mcp:{}", uuid::Uuid::new_v4()));
                                let scope = if tenant_scope.is_empty() {
                                    cfg.memory.pg_tenant_scope.clone()
                                } else {
                                    tenant_scope.to_string()
                                };
                                let out = tx_prov.append_tx_event(&crate::memory::TxMemoryWriteInput {
                                    body_id: crate::body::manifest::compute_body_id(),
                                    tenant_scope: scope,
                                    fact_key: fk.clone(),
                                    memory_type: mem_type.to_string(),
                                    content: content.to_string(),
                                    summary: summary.map(|s| s.to_string()),
                                    tags: evidence_refs.iter().map(|r| format!("evidence:{r}")).collect(),
                                    evidence_tier: crate::memory::TxEvidenceTier::parse_str(evidence_tier),
                                    salience_score: 0.75,
                                    expected_epoch,
                                    source_agent: Some("mcp".to_string()),
                                    source_session: None,
                                    embedding_ref: None,
                                })?;
                                return Ok(format!(
                                    "✅ 事务级长期记忆已录入 (PG MVCC): event_id={}, fact_key={}, tx_epoch={}, retries={}",
                                    out.event_id, fk, out.tx_epoch, out.retries
                                ));
                            }
                            Ok(health) => {
                                if health.detail.trim().is_empty() {
                                    Some("PG 未连通".to_string())
                                } else {
                                    Some(health.detail)
                                }
                            }
                            Err(e) => Some(e.to_string()),
                        },
                        Err(e) => Some(e.to_string()),
                    };
                    if expected_epoch.is_some() {
                        bail!("expected_epoch (MVCC CAS) 要求连通 PostgreSQL 事务记忆后端 (memory.provider=\"pg_tx\")，拒绝静默降级至 SQLite{}", pg_err.as_deref().map(|e| format!(": {e}")).unwrap_or_default());
                    }
                    if !tenant_scope.is_empty() {
                        bail!("tenant_scope 多租户隔离要求连通 PostgreSQL 事务记忆后端 (memory.provider=\"pg_tx\")，拒绝静默降级至 SQLite{}", pg_err.as_deref().map(|e| format!(": {e}")).unwrap_or_default());
                    }
                    if is_pg_provider && (fact_key.is_some() || explicit_evidence_tier.is_some()) {
                        bail!("已配置 memory.provider=\"pg_tx\" 但 PostgreSQL 事务记忆后端不可用，拒绝静默丢弃 PG 专属字段{}", pg_err.as_deref().map(|e| format!(": {e}")).unwrap_or_default());
                    }
                }

                let mut degraded_fields = Vec::new();
                if fact_key.is_some() {
                    degraded_fields.push("fact_key");
                }
                if explicit_evidence_tier.is_some() {
                    degraded_fields.push("evidence_tier");
                }
                let degrade_suffix = if degraded_fields.is_empty() {
                    String::new()
                } else {
                    format!(
                        "\n⚠️ [降级提示] 当前未启用 PostgreSQL 事务记忆后端 (provider={})，已回退至本地 SQLite 写入；以下 PG 专属字段未持久化 (degraded_fields=[{}])",
                        cfg.memory.provider,
                        degraded_fields.join(", ")
                    )
                };

                let outcome = mm.add_with_options(
                    mem_type,
                    content,
                    summary,
                    Some("mcp"),
                    vec![],
                    crate::memory::MemoryAddOptions {
                        expires_at,
                        supersedes_id,
                        expected_version,
                        evidence_refs,
                    },
                )?;
                let rev_suffix = match &outcome.superseded_id {
                    Some(old) => format!(", 版本: v{} (supersedes={})", outcome.version, old),
                    None => format!(", 版本: v{}", outcome.version),
                };
                let ev_suffix = if outcome.evidence_refs.is_empty() {
                    String::new()
                } else {
                    format!(", evidence_refs=[{}]", outcome.evidence_refs.join(", "))
                };
                if outcome.contradiction_ids.is_empty() {
                    Ok(format!("✅ 长期记忆已录入, ID: {}{}{}{}", outcome.id, rev_suffix, ev_suffix, degrade_suffix))
                } else {
                    Ok(format!(
                        "⚠️ 长期记忆已录入但因冲突自动进入隔离区 (quarantined), ID: {}{}{} | 冲突记忆: [{}] | 原因: {}{}",
                        outcome.id,
                        rev_suffix,
                        ev_suffix,
                        outcome.contradiction_ids.join(", "),
                        outcome.reasons.join("; "),
                        degrade_suffix
                    ))
                }
            }

            "body_memory_search" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
                let budget_tokens = args.get("budget_tokens").and_then(|v| v.as_u64()).unwrap_or(1200) as usize;
                let detail = crate::memory::MemoryDetailLevel::from_str_opt(
                    args.get("detail_level").and_then(|v| v.as_str()),
                );
                let use_hybrid = args.get("hybrid").and_then(|v| v.as_bool()).unwrap_or(true);
                let as_of_epoch = args.get("as_of_epoch").and_then(|v| v.as_i64());
                let include_history = args.get("include_history").and_then(|v| v.as_bool()).unwrap_or(false);
                let tenant_scope = args.get("tenant_scope").and_then(|v| v.as_str()).unwrap_or("");
                let include_receipt = args.get("include_receipt").and_then(|v| v.as_bool()).unwrap_or(false);
                let include_details = args.get("include_details").and_then(|v| v.as_bool()).unwrap_or(false);

                let cfg = crate::config::Config::load_effective_or_default();
                if as_of_epoch.is_some()
                    || include_history
                    || cfg.memory.provider.trim().eq_ignore_ascii_case("pg_tx")
                {
                    if let Ok(tx_prov) = cfg.build_tx_memory_provider(self.storage.clone()) {
                        let opts = crate::memory::TxSearchOptions {
                            tenant_scope: if tenant_scope.trim().is_empty() {
                                cfg.memory.pg_tenant_scope.clone()
                            } else {
                                tenant_scope.trim().to_string()
                            },
                            as_of_epoch,
                            include_history,
                            limit,
                        };
                        let snap = tx_prov.search_tx(query, &opts)?;
                        if !snap.fallback_active || as_of_epoch.is_some() || include_history {
                            let hit_count = snap.hits.len();
                            let header = format!(
                                "记忆检索结果 (事务快照 {}, snapshot_epoch={}, 共 {} 条):\n",
                                snap.backend,
                                snap.snapshot_epoch,
                                hit_count
                            );
                            let entries: Vec<crate::memory::JitMemoryEntry<'_>> = snap
                                .hits
                                .iter()
                                .map(|ev| crate::memory::JitMemoryEntry {
                                    id: &ev.fact_key,
                                    memory_type: &ev.memory_type,
                                    content: &ev.content,
                                    summary: None,
                                    pinned: ev.evidence_tier == "L1_EXPLICIT",
                                    trust_level: if ev.evidence_tier == "L1_EXPLICIT" {
                                        "high"
                                    } else {
                                        "medium"
                                    },
                                    provenance: None,
                                    meta_suffix: format!(
                                        " [epoch:{}|{}|{}]",
                                        ev.tx_epoch, ev.evidence_tier, ev.embedding_status
                                    ),
                                })
                                .collect();
                            let packed = crate::memory::pack_memory_entries(
                                &header,
                                &entries,
                                budget_tokens,
                                detail,
                            );
                            let mut text = packed.text;
                            if include_receipt {
                                let mut receipt = crate::memory::RecallReceipt::empty(
                                    query,
                                    "",
                                    budget_tokens,
                                    &snap.backend,
                                    "pg_tx",
                                );
                                receipt.tokens_used = packed.tokens_used;
                                receipt.search.raw_hit_count = hit_count;
                                receipt.search.candidate_count = hit_count;
                                receipt.delivered = packed.delivered_items;
                                receipt.omitted = packed.omitted_items;
                                text.push_str(&receipt.render_markdown_block());
                            }
                            return Ok(text);
                        }
                    }
                }

                if use_hybrid {
                    let arc_storage = Arc::new(self.storage.clone());
                    let engine = crate::memory::hybrid::HybridSearchEngine::new(arc_storage);
                    let (results, gate_dec, trace) = match tokio::runtime::Handle::try_current() {
                        Ok(rt) => {
                            if rt.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
                                tokio::task::block_in_place(|| {
                                    rt.block_on(engine.search_hybrid_with_gate_traced_opts(
                                        query,
                                        limit,
                                        include_details,
                                    ))
                                })?
                            } else {
                                std::thread::scope(|s| {
                                    s.spawn(|| -> Result<_> {
                                        let local_rt = tokio::runtime::Builder::new_current_thread()
                                            .enable_all()
                                            .build()?;
                                        local_rt.block_on(engine.search_hybrid_with_gate_traced_opts(
                                            query,
                                            limit,
                                            include_details,
                                        ))
                                    })
                                    .join()
                                    .map_err(|_| anyhow::anyhow!("hybrid gate worker thread panicked"))?
                                })?
                            }
                        }
                        Err(_) => {
                            let rt = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()?;
                            rt.block_on(engine.search_hybrid_with_gate_traced_opts(
                                query,
                                limit,
                                include_details,
                            ))?
                        }
                    };

                    let hit_count = results.len();
                    let gate_tag = if gate_dec.bypass_compacted {
                        "bypass"
                    } else {
                        "summary"
                    };
                    let mode_label = crate::memory::hybrid::HybridSearchEngine::format_search_mode_label(
                        &trace.search_mode,
                    );
                    let header = format!(
                        "记忆检索结果 ({}, gate={}, 共 {} 条):\n",
                        mode_label, gate_tag, hit_count
                    );
                    let entries: Vec<crate::memory::JitMemoryEntry<'_>> = results
                        .iter()
                        .map(|r| {
                            let sim_str = r
                                .cosine_similarity
                                .map(|s| format!(" (语义相似度: {:.2})", s))
                                .unwrap_or_default();
                            let lineage_note = crate::memory::lineage::extract_lineage_source_count(
                                &r.memory.tags,
                            )
                            .map(|n| format!(" [明细:{n}条, 可用memory_detail展开]"))
                            .unwrap_or_default();
                            let detail_note = if r.memory.status == "archived" {
                                " [原始明细]"
                            } else {
                                ""
                            };
                            crate::memory::JitMemoryEntry {
                                id: &r.memory.id,
                                memory_type: &r.memory.memory_type,
                                content: &r.memory.content,
                                summary: r.memory.summary.as_deref(),
                                pinned: r.memory.pinned,
                                trust_level: &r.memory.trust_level,
                                provenance: Some(&r.memory.provenance),
                                meta_suffix: format!(
                                    " [RRF: {:.4}]{}{}{}",
                                    r.rrf_score, sim_str, lineage_note, detail_note
                                ),
                            }
                        })
                        .collect();
                    let packed = crate::memory::pack_memory_entries(
                        &header,
                        &entries,
                        budget_tokens,
                        detail,
                    );
                    let mut text = packed.text;
                    if include_receipt {
                        let mut receipt = crate::memory::RecallReceipt::empty(
                            query,
                            "",
                            budget_tokens,
                            "sqlite",
                            &trace.search_mode,
                        );
                        receipt.tokens_used = packed.tokens_used;
                        receipt.search.fallback_reason = trace.fallback_reason;
                        receipt.search.raw_hit_count = trace.raw_hit_count;
                        receipt.search.candidate_count = trace.candidate_count;
                        receipt.delivered = packed
                            .delivered_items
                            .into_iter()
                            .map(|mut item| {
                                if let Some(hit) = results.iter().find(|r| r.memory.id == item.id) {
                                    item.fts_rank = hit.fts_rank;
                                    item.vec_rank = hit.vec_rank;
                                    item.rrf_score = Some(hit.rrf_score);
                                }
                                item
                            })
                            .collect();
                        receipt.omitted = packed.omitted_items;
                        text.push_str(&receipt.render_markdown_block());
                    }
                    Ok(text)
                } else {
                    let mm = MemoryManager::new(self.storage.clone());
                    let results = mm.search(query, limit)?;
                    let hit_count = results.len();
                    let header = format!("记忆检索结果 (FTS 纯文本, 共 {} 条):\n", hit_count);
                    let entries: Vec<crate::memory::JitMemoryEntry<'_>> = results
                        .iter()
                        .map(|m| crate::memory::JitMemoryEntry {
                            id: &m.id,
                            memory_type: &m.memory_type,
                            content: &m.content,
                            summary: m.summary.as_deref(),
                            pinned: m.pinned,
                            trust_level: &m.trust_level,
                            provenance: Some(&m.provenance),
                            meta_suffix: String::new(),
                        })
                        .collect();
                    let packed = crate::memory::pack_memory_entries(
                        &header,
                        &entries,
                        budget_tokens,
                        detail,
                    );
                    let mut text = packed.text;
                    if include_receipt {
                        let mut receipt = crate::memory::RecallReceipt::empty(
                            query,
                            "",
                            budget_tokens,
                            "sqlite",
                            "fts_only",
                        );
                        receipt.tokens_used = packed.tokens_used;
                        receipt.search.raw_hit_count = hit_count;
                        receipt.search.candidate_count = hit_count;
                        receipt.delivered = packed.delivered_items;
                        receipt.omitted = packed.omitted_items;
                        text.push_str(&receipt.render_markdown_block());
                    }
                    Ok(text)
                }
            }

            "body_links_query" => {
                let arc_storage = Arc::new(self.storage.clone());
                let engine = LinksEngine::new(arc_storage);
                let node_type = args.get("type").and_then(|v| v.as_str()).unwrap_or("asset");
                let node_id = args.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                if node_id.is_empty() {
                    bail!("缺少必填参数 id（节点标识不能为空）");
                }
                let max_hops = args.get("max_hops").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
                let min_weight = args.get("min_weight").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let include_semantic = args.get("include_semantic").and_then(|v| v.as_bool()).unwrap_or(true);

                engine.format_query_report(node_type, node_id, max_hops, min_weight, include_semantic)
            }

            "body_links_visualize" => {
                let arc_storage = Arc::new(self.storage.clone());
                let discover = args.get("discover_semantic").and_then(|v| v.as_bool()).unwrap_or(false);
                let mut header = String::new();
                if discover {
                    let miner = crate::fact::GraphRelationshipMiner::new(arc_storage.as_ref());
                    let rep = miner.mine_all(true)?;
                    header = format!(
                        "%% 关系挖掘完成: L2上卷={}, 服务桥接={}, 工具={}, 衍生={}, L3语义={}\n",
                        rep.l2_rollup_edges, rep.l2_service_bridge_edges, rep.l2_tool_usage_edges, rep.l2_derivation_edges, rep.l3_semantic_edges
                    );
                }
                let engine = LinksEngine::new(arc_storage);
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
                let mermaid = engine.export_mermaid(limit)?;
                Ok(format!("{}{}", header, mermaid))
            }

            "body_changes_since" => {
                let arc_storage = Arc::new(self.storage.clone());
                let engine = ChangesEngine::new(arc_storage);
                let since = args.get("since").and_then(|v| v.as_str());
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
                engine.generate_summary_markdown(since, limit)
            }

            "body_port_check" => {
                let Some(port_u64) = args
                    .get("port")
                    .and_then(|v| v.as_u64())
                    .filter(|&p| (1..=65535).contains(&p))
                else {
                    bail!("缺少合法必填参数 port (1-65535)");
                };
                let port = port_u64 as u16;
                let suggest_count = args.get("suggest_count").and_then(|v| v.as_u64()).unwrap_or(3) as usize;
                let res = crate::env::port::PortChecker::check_port(port, suggest_count)?;
                Ok(serde_json::to_string_pretty(&res)?)
            }

            "body_links_impact" => {
                let arc_storage = Arc::new(self.storage.clone());
                let analyzer = crate::links::impact::ImpactAnalyzer::new(arc_storage);
                let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("").trim();
                if target.is_empty() {
                    bail!("缺少必填参数 target（目标路径或标识不能为空）");
                }
                let max_depth = args.get("max_depth").and_then(|v| v.as_u64()).unwrap_or(3) as usize;
                let min_weight = args.get("min_weight").and_then(|v| v.as_f64()).unwrap_or(0.50) as f32;
                let include_semantic = args.get("include_semantic").and_then(|v| v.as_bool()).unwrap_or(false);
                let res = analyzer.analyze_impact_weighted(target, max_depth, min_weight, include_semantic)?;
                Ok(serde_json::to_string_pretty(&res)?)
            }

            "body_links_audit" => {
                let arc_storage = Arc::new(self.storage.clone());
                let auditor = crate::links::audit::LinkAuditor::new(arc_storage);
                let fix_dangling = args.get("fix_dangling").and_then(|v| v.as_bool()).unwrap_or(false);
                let res = auditor.audit_links(fix_dangling)?;
                Ok(serde_json::to_string_pretty(&res)?)
            }

            "body_codegraph_bridge" => {
                let path_str = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
                if path_str.is_empty() {
                    bail!("缺少必填参数 path（工程目录不能为空）");
                }
                let symbol_opt = args.get("symbol").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
                let p = std::path::Path::new(path_str);

                if let Some(symbol) = symbol_opt {
                    let callers = crate::links::codegraph_bridge::CodeGraphBridge::query_symbol_callers(p, symbol)?;
                    Ok(serde_json::to_string_pretty(&serde_json::json!({
                        "path": path_str,
                        "symbol": symbol,
                        "callers_count": callers.len(),
                        "callers": callers,
                    }))?)
                } else {
                    let info = crate::links::codegraph_bridge::CodeGraphBridge::inspect_project(p)?;
                    Ok(serde_json::to_string_pretty(&serde_json::json!({
                        "path": path_str,
                        "has_codegraph": info.is_some(),
                        "project_info": info,
                    }))?)
                }
            }

            _ => bail!("Unknown tool: {}", name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::AssetRecord;
    use crate::storage::Storage;

    #[test]
    fn test_body_memory_add_honors_memory_type_alias() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("body.db")).unwrap();
        let reg = McpToolRegistry::new(storage.clone());

        let res = reg
            .call_core_tool_inner(
                "body_memory_add",
                &serde_json::json!({
                    "memory_type": "note",
                    "content": "Alias test note",
                    "summary": "Alias test"
                }),
            )
            .expect("memory_type=note should succeed");
        assert!(res.contains("长期记忆已录入"));

        let all = storage.list_all_memories(10).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].memory_type, "note");

        let bad = reg.call_core_tool_inner(
            "body_memory_add",
            &serde_json::json!({
                "memory_type": "pitfall",
                "content": "Invalid type via alias"
            }),
        );
        assert!(bad.is_err(), "invalid memory_type alias must be rejected");
    }

    #[test]
    fn test_body_asset_search_shadow_ab_honors_filters() {
        struct ModeTestGuard(Option<crate::config::RuntimeMode>);
        impl Drop for ModeTestGuard {
            fn drop(&mut self) {
                crate::config::Config::set_test_runtime_mode_override(self.0);
            }
        }
        let _guard = ModeTestGuard(crate::config::Config::set_test_runtime_mode_override(Some(
            crate::config::RuntimeMode::ShadowAb,
        )));

        let dir = tempfile::tempdir().unwrap();
        let dir_a = dir.path().join("alpha");
        let dir_b = dir.path().join("beta");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let file_a = dir_a.join("shadow_filter_probe.rs");
        let file_b = dir_b.join("shadow_filter_probe.md");
        std::fs::write(&file_a, "fn shadow_filter_probe_token() {}\n").unwrap();
        std::fs::write(&file_b, "# shadow_filter_probe_token\n").unwrap();

        let storage = Storage::open(&dir.path().join("body.db")).unwrap();
        for (p, atype) in [(&file_a, "script"), (&file_b, "document")] {
            storage
                .upsert_asset(&AssetRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    path: p.to_string_lossy().to_string(),
                    asset_type: atype.to_string(),
                    owner: "test".to_string(),
                    security_level: "internal".to_string(),
                    scan_tier: "deep".to_string(),
                    description: Some("shadow_filter_probe_token".to_string()),
                    desc_kv: serde_json::json!({
                        "symbols": ["shadow_filter_probe_token"]
                    }),
                    usage: None,
                    size_bytes: None,
                    file_count: None,
                    tags: vec![],
                    status: "active".to_string(),
                })
                .unwrap();
        }

        let reg = McpToolRegistry::new(storage);
        let out = reg
            .call_core_tool_inner(
                "body_asset_search",
                &serde_json::json!({
                    "query": "shadow_filter_probe_token",
                    "scope_path": dir_a.to_string_lossy(),
                    "asset_type": "script",
                    "limit": 10
                }),
            )
            .expect("body_asset_search in shadow_ab mode should succeed");

        assert!(
            out.contains("shadow_filter_probe.rs"),
            "expected alpha code file in filtered shadow_ab result, got: {out}"
        );
        assert!(
            !out.contains("shadow_filter_probe.md"),
            "beta doc file should be filtered out by scope_path/asset_type in shadow_ab mode, got: {out}"
        );
    }
}
