use anyhow::Result;
use agent_body::config::Config;
use agent_body::scanner::Scanner;
use agent_body::storage::Storage;
use crate::cli_args::*;

pub fn handle_asset_links(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    match cmd {
        Commands::Asset { action } => {
            match action {
                AssetCommands::Scan {
                    path,
                    enrich,
                    enrich_limit,
                    mine_knowledge,
                    extract_knowhow,
                    backfill_multimodal,
                    backfill_content,
                    backfill_limit,
                    keep_missing,
                } => {
                    println!("正在执行分级颗粒度扫描: {:?}", path);
                    let scanner = Scanner::new(storage.clone())?;
                    let report = scanner.scan_path(&path)?;
                    let mut pruned_missing = 0usize;
                    if storage.provider_name() == "sqlite" && cfg.db_path.exists() {
                        if let Ok(provider) = agent_body::storage::SqliteStorageProvider::open(&cfg.db_path) {
                            let raw_root = path.to_string_lossy().to_string();
                            pruned_missing += provider.prune_missing_assets_under_root(&raw_root, keep_missing)?;
                            if let Ok(canon) = std::fs::canonicalize(&path) {
                                let canon_str = canon.to_string_lossy().to_string();
                                if canon_str != raw_root {
                                    pruned_missing += provider.prune_missing_assets_under_root(&canon_str, keep_missing)?;
                                }
                            }
                        }
                    }
                    println!("扫描完成报告:");
                    println!("  - 扫描目录数:       {}", report.scanned_dirs);
                    println!("  - 深层索引文件数:   {} (已完成 L1 确定性元数据提取)", report.deep_indexed_files);
                    println!("  - 注销已删除资产数: {}", pruned_missing);
                    println!("  - 黑名单阻断目录数: {}", report.shallow_blocked_dirs.len());
                    for b in report.shallow_blocked_dirs {
                        println!("    ★ [Shallow Tier 阻断] {} ({})", b.path, b.reason);
                    }
                    if enrich {
                        let prefix = path.to_string_lossy().to_string();
                        println!("\n🤖 正在调用本地 Ollama 小模型进行 L2 语义标注精炼 (limit={})...", enrich_limit);
                        let annotator = agent_body::scanner::OllamaAnnotator::with_default_config(storage.clone());
                        let er = annotator.enrich_pending_assets(enrich_limit, Some(&prefix))?;
                        println!("  - 模型: {} | 在线: {} | 候选: {} | 成功: {} | 跳过: {} | 失败: {} | 耗时: {}ms",
                            er.model_used, er.ollama_available, er.total_candidates, er.enriched_count, er.skipped_count, er.failed_count, er.elapsed_ms);
                        for s in er.samples {
                            println!("    ✅ [{}] {} -> {} (入口: {})", s.domain, s.path, s.purpose, s.entry_point);
                        }
                        let emb_cnt = annotator.embed_pending_assets(enrich_limit, Some(&prefix)).unwrap_or(0);
                        println!("  - Ollama Embedding 向量化完成: {} 个核心资产已生成向量", emb_cnt);
                    }
                    if mine_knowledge {
                        let kg_rep = agent_body::fact::KnowledgeGraphBuilder::mine_from_storage(
                            &storage,
                            &cfg.knowledge_graph,
                        )?;
                        println!(
                            "\n🧠 L1 Know-How 知识网络构建完成: 文档={} | 章节={} | 记忆={} | 概念={} | 层级边={} | 引用边={} | PMI边={}",
                            kg_rep.docs_indexed,
                            kg_rep.sections_created,
                            kg_rep.memories_indexed,
                            kg_rep.terms_created,
                            kg_rep.hierarchy_edges,
                            kg_rep.mention_edges,
                            kg_rep.pmi_edges
                        );
                    }
                    if extract_knowhow || (mine_knowledge && cfg.knowledge_graph.l2_extract_enabled) {
                        let prefix = path.to_string_lossy().to_string();
                        let kh_rep = agent_body::fact::KnowHowExtractor::extract_from_storage(
                            &storage,
                            &cfg.annotation,
                            &cfg.knowledge_graph,
                            enrich_limit.clamp(1, 20),
                            Some(&prefix),
                        )?;
                        println!(
                            "🔬 L2 Know-How 小模型抽取完成: model={} | ollama在线={} | 扫描章节={} | 原文锚定通过={}/{} | 幻觉拦截={} | 新增Know-How={} | 新增边={} | 耗时={}ms",
                            kh_rep.model_used,
                            kh_rep.ollama_available,
                            kh_rep.sections_scanned,
                            kh_rep.triples_grounded,
                            kh_rep.triples_extracted,
                            kh_rep.hallucinations_rejected,
                            kh_rep.knowhow_nodes_created,
                            kh_rep.edges_created,
                            kh_rep.elapsed_ms
                        );
                    }
                    if backfill_multimodal {
                        let prefix = path.to_string_lossy().to_string();
                        let bf = agent_body::scanner::backfill_multimodal_assets(
                            &storage,
                            200,
                            Some(&prefix),
                        )?;
                        println!(
                            "🎨 多模态元数据回填完成: scanned={} | upgraded={} | skipped={} | missing={} | 耗时={}ms",
                            bf.scanned, bf.upgraded, bf.skipped_existing, bf.skipped_missing_on_disk, bf.duration_ms
                        );
                    }
                    if backfill_content {
                        let prefix = path.to_string_lossy().to_string();
                        let cb = agent_body::scanner::backfill_asset_contents(
                            &storage,
                            cfg.knowledge_graph.max_index_content_bytes,
                            backfill_limit,
                            Some(&prefix),
                            false,
                        )?;
                        println!(
                            "📄 正文内容与 DB Fuzzy 索引回填完成: scanned={} | updated={} | skipped_existing={} | non_text_or_sensitive={} | missing={} | 耗时={}ms",
                            cb.scanned, cb.updated, cb.skipped_existing, cb.skipped_non_text_or_sensitive, cb.skipped_missing_on_disk, cb.duration_ms
                        );
                    }
                }
                AssetCommands::Search {
                    query,
                    limit,
                    detail,
                    modality,
                    asset_type,
                    domain,
                    kv_key,
                    kv_value,
                    kv_filter,
                    no_hybrid,
                    graph_hops,
                    no_fuzzy,
                    no_fuzzy_index,
                    scope,
                    no_links,
                } => {
                    let t0 = std::time::Instant::now();
                    let level = agent_body::scanner::DetailLevel::from_str_opt(Some(&detail));
                    let mut opts = agent_body::scanner::AssetSearchOptions::new(&query, limit);
                    opts.modality = modality;
                    opts.asset_type = asset_type;
                    opts.domain = domain;
                    opts.kv_key = kv_key;
                    opts.kv_value = kv_value;
                    opts.kv_filter = kv_filter;
                    opts.hybrid = !no_hybrid;
                    opts.graph_hops = graph_hops.min(2);
                    opts.fuzzy = !no_fuzzy;
                    if no_fuzzy_index {
                        opts.use_fuzzy_index = false;
                    }
                    opts.scope_path = scope;
                    opts.include_links = !no_links;
                    let hits = agent_body::scanner::AssetSearchEngine::search(
                        storage.provider().as_ref(),
                        &opts,
                    )?;
                    let out = agent_body::scanner::format_search_results(&hits, level);
                    print!("{}", out);
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        storage.provider().as_ref(),
                        "cli",
                        "body_asset_search",
                        &out,
                        t0.elapsed().as_micros() as i64,
                    );
                }
                AssetCommands::Register {
                    path,
                    r#type,
                    owner,
                    security_level,
                    description,
                    desc_kv,
                    fencing_token,
                    holder_agent,
                } => {
                    const VALID_ASSET_TYPES: &[&str] = &[
                        "directory",
                        "project",
                        "script",
                        "document",
                        "dataset",
                        "config",
                        "media",
                        "other",
                    ];
                    if !VALID_ASSET_TYPES.contains(&r#type.as_str()) {
                        anyhow::bail!(
                            "无效资产类型 '{}'；合法值: {}",
                            r#type,
                            VALID_ASSET_TYPES.join(", ")
                        );
                    }
                    let ambient_agent = agent_body::body::agent_identity::current().map(|i| i.agent_id);
                    let effective_holder = holder_agent
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or(ambient_agent.as_deref());
                    let lock_res_type = if r#type == "directory" { "directory" } else { "file" };
                    agent_body::coordination::CoordinationEngine::guard_resource_write_store(
                        storage.provider().as_ref(),
                        lock_res_type,
                        &path,
                        effective_holder,
                        fencing_token,
                    )?;
                    let parsed_kv: serde_json::Value = serde_json::from_str(&desc_kv)
                        .unwrap_or_else(|_| serde_json::json!({}));
                    let owner = owner.unwrap_or_else(|| cfg.effective_default_owner());
                    let record = agent_body::storage::models::AssetRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        path: path.clone(),
                        asset_type: r#type.clone(),
                        owner,
                        security_level,
                        scan_tier: "deep".to_string(),
                        description,
                        desc_kv: parsed_kv,
                        usage: None,
                        size_bytes: None,
                        file_count: None,
                        tags: vec![],
                        status: "active".to_string(),
                    };
                    storage.upsert_asset(&record)?;
                    println!("✅ 资产登记成功: {} [{}]", path, r#type);
                    if !std::path::Path::new(&path).exists() {
                        println!("  - ⚠️ 提示: 目标路径当前在磁盘上尚不存在（已作为逻辑资产预登记）");
                    }
                }
                AssetCommands::List { limit } => {
                    let results = storage.list_assets(limit)?;
                    println!("最近资产清单 (前 {} 条):", results.len());
                    for a in results {
                        println!("  - [{:8}] {:6} | {}", a.asset_type, a.scan_tier, a.path);
                    }
                }
                AssetCommands::Segments { path, limit } => {
                    let raw = path.to_string_lossy().to_string();
                    let segs = storage.list_asset_segments(&raw, limit)?;
                    if segs.is_empty() {
                        println!("未找到资产切片: {}", raw);
                    } else {
                        println!("资产内容切片清单 (共 {} 条): {}", segs.len(), raw);
                        for s in segs {
                            let title = s.title.as_deref().unwrap_or("-");
                            println!(
                                "  - [#{} | {} | {} | {}] {} — {}",
                                s.segment_index,
                                s.extraction_tier,
                                s.segment_kind,
                                s.locator,
                                title,
                                s.semantic_summary
                            );
                        }
                    }
                }
                AssetCommands::Remove { path, prefix } => {
                    if storage.provider_name() != "sqlite" {
                        anyhow::bail!("当前仅 SQLite 后端支持资产注销");
                    }
                    let provider = agent_body::storage::SqliteStorageProvider::open(&cfg.db_path)?;
                    let raw = path.to_string_lossy().to_string();
                    let mut candidates: Vec<String> = Vec::new();
                    let mut push_candidate = |s: String| {
                        let trimmed = s.trim_end_matches('/').to_string();
                        if !trimmed.is_empty() && !candidates.contains(&trimmed) {
                            candidates.push(trimmed.clone());
                        }
                        if !s.is_empty() && !candidates.contains(&s) {
                            candidates.push(s);
                        }
                    };
                    push_candidate(raw.clone());
                    if let Some(stripped) = raw.strip_prefix("./") {
                        push_candidate(stripped.to_string());
                    } else if !path.is_absolute() {
                        push_candidate(format!("./{}", raw));
                    }
                    if let Ok(canon) = std::fs::canonicalize(&path) {
                        let canon_str = canon.to_string_lossy().to_string();
                        push_candidate(canon_str);
                        if let Ok(cwd) = std::env::current_dir() {
                            let cwd_canon = std::fs::canonicalize(&cwd).unwrap_or(cwd);
                            if let Ok(rel) = canon.strip_prefix(&cwd_canon) {
                                let rel_str = rel.to_string_lossy().to_string();
                                if !rel_str.is_empty() {
                                    push_candidate(rel_str.clone());
                                    push_candidate(format!("./{}", rel_str));
                                }
                            }
                        }
                    }
                    let mut removed = 0usize;
                    for cand in candidates {
                        removed += provider.delete_assets_by_path_or_prefix(&cand, prefix)?;
                    }
                    if removed == 0 {
                        anyhow::bail!(
                            "⚠️ 未找到匹配资产: {}（注销目录请追加 --prefix，或先运行 `agent-body asset list` 查看已索引路径）",
                            raw
                        );
                    }
                    println!("✅ 已从资产索引注销 {} 条记录: {}", removed, raw);
                }
                AssetCommands::Job { action, target, limit } => {
                    let sm = agent_body::scanner::ScanStateMachine::new(storage.clone())?;
                    match action.as_str() {
                        "create" => {
                            let p = target.ok_or_else(|| anyhow::anyhow!("缺少目标扫描路径"))?;
                            let job = sm.create_job(std::path::Path::new(&p))?;
                            println!("✅ 成功创建断点续扫任务:");
                            println!("  - Job ID:    {}", job.id);
                            println!("  - 根路径:    {}", job.root_path);
                            println!("  - 当前状态:  {}", job.status);
                        }
                        "run" | "resume" => {
                            let jid = target.ok_or_else(|| anyhow::anyhow!("缺少 Job ID"))?;
                            println!("正在启动或恢复断点续扫任务: {}", jid);
                            let job = sm.run_or_resume(&jid, limit)?;
                            println!("任务执行阶段完成:");
                            println!("  - 状态:       {}", job.status);
                            println!("  - 最新断点:   {:?}", job.last_path);
                            println!("  - 扫描目录数: {}", job.scanned_dirs);
                            println!("  - 扫描文件数: {}", job.scanned_files);
                            println!("  - 录入资产数: {}", job.total_assets);
                        }
                        "pause" => {
                            let jid = target.ok_or_else(|| anyhow::anyhow!("缺少 Job ID"))?;
                            let job = sm.pause_job(&jid)?;
                            println!("任务已暂停: {} (状态: {})", job.id, job.status);
                        }
                        "list" => {
                            let jobs = sm.list_jobs(20)?;
                            println!("最近断点续扫任务记录 (共 {} 条):", jobs.len());
                            for j in jobs {
                                println!("  - [{:9}] {} | 根路径: {} | 资产数: {}", j.status, j.id, j.root_path, j.total_assets);
                            }
                        }
                        "status" => {
                            let jid = target.ok_or_else(|| anyhow::anyhow!("缺少 Job ID"))?;
                            if let Some(j) = sm.get_job(&jid)? {
                                println!("断点任务状态详情:");
                                println!("  - Job ID:      {}", j.id);
                                println!("  - 状态:        {}", j.status);
                                println!("  - 根路径:      {}", j.root_path);
                                println!("  - 最新断点:    {:?}", j.last_path);
                                println!("  - 扫描文件数:  {}", j.scanned_files);
                                println!("  - 总资产数:    {}", j.total_assets);
                                println!("  - 创建时间:    {:?}", j.created_at);
                                println!("  - 完成时间:    {:?}", j.completed_at);
                            } else {
                                println!("未找到 Job ID: {}", jid);
                            }
                        }
                        _ => {
                            println!("未知动作: {} (支持: create, run, pause, list, status)", action);
                        }
                    }
                }
            }
        }

        Commands::Links { action } => {
            let arc_storage = std::sync::Arc::new(storage);
            let engine = agent_body::links::LinksEngine::new(arc_storage.clone());
            match action {
                LinksCommands::Query { r#type, id, max_hops, min_weight, include_semantic } => {
                    let report = engine.format_query_report(&r#type, &id, max_hops, min_weight, include_semantic)?;
                    print!("{}", report);
                }
                LinksCommands::Graph { limit, discover_semantic } => {
                    if discover_semantic {
                        let miner = agent_body::fact::GraphRelationshipMiner::new(arc_storage.as_ref());
                        let rep = miner.mine_all(true)?;
                        println!("# 关系挖掘完成: L2上卷={}, 服务桥接={}, 工具={}, 衍生={}, L3语义={}",
                            rep.l2_rollup_edges, rep.l2_service_bridge_edges, rep.l2_tool_usage_edges, rep.l2_derivation_edges, rep.l3_semantic_edges);
                    }
                    let mermaid = engine.export_mermaid(limit)?;
                    println!("{}", mermaid);
                }
                LinksCommands::Impact { target, max_depth, min_weight, include_semantic } => {
                    let analyzer = agent_body::links::impact::ImpactAnalyzer::new(arc_storage);
                    let res = analyzer.analyze_impact_weighted(&target, max_depth, min_weight, include_semantic)?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                LinksCommands::Audit { fix } => {
                    let t0 = std::time::Instant::now();
                    let auditor = agent_body::links::audit::LinkAuditor::new(arc_storage.clone());
                    let rep = auditor.audit_links(fix)?;
                    println!("{}", rep.summary);
                    if !rep.issues.is_empty() {
                        println!("\n发现以下异常断链 (共 {} 处):", rep.issues.len());
                        for iss in &rep.issues {
                            println!("  - [{}] {} -> {} (行号: {:?})", iss.severity, iss.source, iss.target, iss.line_number);
                            println!("    详情: {}", iss.description);
                            if let Some(snip) = &iss.snippet {
                                println!("    代码: {}", snip);
                            }
                            println!("    建议: {}", iss.suggested_fix);
                        }
                    }
                    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                        arc_storage.provider().as_ref(),
                        "cli",
                        "body_links_audit",
                        &rep.summary,
                        t0.elapsed().as_micros() as i64,
                    );
                }
                LinksCommands::Repair { apply } => {
                    let repairer = agent_body::links::repair::LinkRepairer::new(arc_storage);
                    let rep = repairer.repair_links(apply)?;
                    if rep.suggestions.is_empty() {
                        println!("✅ 未发现可修复的断链或拓扑完全健康。");
                    } else {
                        println!("🔍 发现 {} 处缺失目标，找到 {} 处可自动修复候选 (已应用: {}):",
                            rep.total_missing, rep.reparable_count, rep.applied_count);
                        for sug in &rep.suggestions {
                            println!("\n源文件: {} (行号: {:?})", sug.source_file, sug.line_number);
                            println!("失效目标: {}", sug.missing_target);
                            println!("推荐重定向: {} (相似度: {:.2}, 置信度: {})", sug.candidate_target, sug.similarity, sug.confidence);
                            println!("补丁预览:\n{}", sug.patch_diff);
                        }
                        if !apply && rep.reparable_count > 0 {
                            println!("\n💡 提示: 添加 --apply 参数可自动应用补丁并更新关联表。");
                        }
                    }
                }
                LinksCommands::Codegraph { path, symbol } => {
                    let p = std::path::Path::new(&path);
                    if let Some(sym) = symbol {
                        let callers = agent_body::links::codegraph_bridge::CodeGraphBridge::query_symbol_callers(p, &sym)?;
                        println!("CodeGraph 符号调用方分析: '{}' (共 {} 条):", sym, callers.len());
                        for c in callers {
                            println!("  - [{}] {} ({}:{:?})", c.kind, c.qualified_name, c.file_path, c.line);
                        }
                        if matches!(
                            agent_body::links::codegraph_bridge::CodeGraphBridge::inspect_project(p),
                            Ok(None)
                        ) {
                            println!("💡 提示: 未在 '{}' 及其父目录中检测到 .codegraph/ 索引，请先在仓库根目录执行 `codegraph init`。", path);
                        }
                    } else {
                        let info = agent_body::links::codegraph_bridge::CodeGraphBridge::inspect_project(p)?;
                        match info {
                            Some(stats) => {
                                println!("CodeGraph 工程概览:");
                                println!("  根目录: {}", stats.root_dir);
                                println!("  数据库: {}", stats.db_path);
                                println!("  节点数: {} (Nodes)", stats.node_count);
                                println!("  调用边: {} (Edges)", stats.edge_count);
                                println!("  文件数: {} (Files)", stats.file_count);
                            }
                            None => println!("未在 '{}' 及其父目录中检测到 .codegraph/ 索引。", path),
                        }
                    }
                }
                LinksCommands::RelateStatus { db, lib } => {
                    let lib_path = lib.as_deref().map(std::path::Path::new).or(cfg.knowledge_graph.relate_lib_path.as_deref());
                    let probe = ext_graph_relate::RelateGraphEngine::probe_library(lib_path);
                    if !probe.available {
                        println!("{}", serde_json::to_string_pretty(&probe)?);
                    } else {
                        let resolved_db = db
                            .clone()
                            .unwrap_or_else(|| cfg.resolve_relate_config().db_path);
                        let eng = agent_body::links::relate_bridge::RelateGraphBridge::open_with_overrides(
                            cfg,
                            Some(&resolved_db),
                            lib.as_deref(),
                            None,
                        )?;
                        let st = eng.status()?;
                        println!("{}", serde_json::to_string_pretty(&st)?);
                    }
                }
                LinksCommands::RelateSync { db, lib } => {
                    let eng = agent_body::links::relate_bridge::RelateGraphBridge::open_with_overrides(
                        cfg,
                        db.as_deref(),
                        lib.as_deref(),
                        None,
                    )?;
                    let stats = agent_body::links::relate_bridge::RelateGraphBridge::sync_from_storage(
                        arc_storage.as_ref(),
                        &eng,
                    )?;
                    println!("{}", serde_json::to_string_pretty(&stats)?);
                }
                LinksCommands::RelateQuery { cypher, db, lib, allow_write, max_rows } => {
                    let eng = agent_body::links::relate_bridge::RelateGraphBridge::open_with_overrides(
                        cfg,
                        db.as_deref(),
                        lib.as_deref(),
                        Some(max_rows),
                    )?;
                    let params = serde_json::Map::new();
                    let out = if allow_write {
                        eng.query(&cypher, &params)?
                    } else {
                        eng.query_readonly(&cypher, &params)?
                    };
                    println!("{}", serde_json::to_string_pretty(&out)?);
                }
            }
        }

        _ => unreachable!(),
    }
    Ok(())
}
