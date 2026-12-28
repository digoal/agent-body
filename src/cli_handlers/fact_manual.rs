use anyhow::{Context, Result};
use agent_body::fact::{
    FactManualEntryService, ManualAssetUpsertRequest, ManualFactEdgeUpsertRequest,
    ManualFactNodeUpsertRequest, ManualSegmentDeleteRequest, ManualSegmentUpsertRequest,
};
use agent_body::storage::Storage;
use crate::cli_fact_subcommands::{FactCommands, FactManualCommands};

fn parse_csv_tags(raw: Option<String>) -> Option<Vec<String>> {
    raw.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect()
    })
}

fn parse_json_object(raw: &str, field: &str) -> Result<serde_json::Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({}));
    }
    let val: serde_json::Value =
        serde_json::from_str(trimmed).with_context(|| format!("{} 不是合法 JSON", field))?;
    if !val.is_object() {
        anyhow::bail!("{} 必须是 JSON 对象", field);
    }
    Ok(val)
}

pub fn run_fact_query_with_manual(fact_type: &str, query: &str, storage: &Storage) -> Result<String> {
    let mut report = agent_body::fact::FactFacade::query_facts(fact_type, query)?;
    let ft = fact_type.trim().to_ascii_lowercase();
    if matches!(ft.as_str(), "auto" | "all" | "manual" | "node" | "graph") {
        let q = query.trim();
        let q_lower = q.to_ascii_lowercase();
        let is_all = q.is_empty() || q_lower == "all";
        if let Ok(nodes) = storage.list_all_fact_nodes(500) {
            let matched: Vec<_> = nodes
                .into_iter()
                .filter(|n| {
                    if is_all {
                        return n.id.starts_with("manual:");
                    }
                    n.id.to_ascii_lowercase().contains(&q_lower)
                        || n.name.to_ascii_lowercase().contains(&q_lower)
                        || n.label.to_ascii_lowercase().contains(&q_lower)
                        || n.node_type.to_ascii_lowercase().contains(&q_lower)
                        || n.properties.to_string().to_ascii_lowercase().contains(&q_lower)
                })
                .take(20)
                .collect();
            if !matched.is_empty() {
                report.push_str("\n\n=== 匹配的事实图谱节点 (含手工录入) ===\n");
                for n in matched {
                    let sum = n
                        .properties
                        .get("summary")
                        .or_else(|| n.properties.get("description"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if sum.is_empty() {
                        report.push_str(&format!("- [{}] {} (id={})\n", n.node_type, n.label, n.id));
                    } else {
                        report.push_str(&format!("- [{}] {} — {} (id={})\n", n.node_type, n.label, sum, n.id));
                    }
                }
            }
        }
    }
    Ok(report)
}

pub fn handle_fact_command(cmd: FactCommands, storage: &Storage) -> Result<()> {
    match cmd {
        FactCommands::Query { query, fact_type } => {
            let t0 = std::time::Instant::now();
            let report = run_fact_query_with_manual(&fact_type, &query, storage)?;
            println!("{}", report);
            agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
                storage.provider().as_ref(),
                "cli",
                "body_fact_query",
                &report,
                t0.elapsed().as_micros() as i64,
            );
            Ok(())
        }
        FactCommands::Manual { action } => handle_fact_manual(*action, storage),
    }
}

fn handle_fact_manual(action: FactManualCommands, storage: &Storage) -> Result<()> {
    let provider = storage.provider().as_ref();
    match action {
        FactManualCommands::Asset {
            path,
            asset_type,
            owner,
            security_level,
            scan_tier,
            status,
            description,
            usage,
            tags,
            desc_kv,
            no_merge,
            fencing_token,
            holder_agent,
            json,
        } => {
            let kv = parse_json_object(&desc_kv, "--desc-kv")?;
            let rep = FactManualEntryService::upsert_asset(
                provider,
                ManualAssetUpsertRequest {
                    path,
                    asset_type,
                    owner,
                    security_level,
                    scan_tier,
                    status,
                    description,
                    usage,
                    tags: parse_csv_tags(tags),
                    desc_kv: Some(kv),
                    merge: Some(!no_merge),
                    fencing_token,
                    holder_agent,
                    channel: Some("cli".to_string()),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 资产手工{}成功: {} [{}] (id={}, disk_exists={})",
                    if rep.created { "录入" } else if rep.merged { "合并" } else { "覆盖" },
                    rep.record.path,
                    rep.record.asset_type,
                    rep.record.id,
                    rep.disk_exists
                );
            }
        }
        FactManualCommands::Segment {
            path,
            segment_index,
            segment_kind,
            modality,
            title,
            locator,
            summary,
            content_text,
            tags,
            no_ensure_asset,
            fencing_token,
            holder_agent,
            json,
        } => {
            let rep = FactManualEntryService::upsert_segment(
                provider,
                ManualSegmentUpsertRequest {
                    asset_path: path,
                    segment_index,
                    segment_kind,
                    modality: Some(modality),
                    title,
                    locator,
                    summary: Some(summary),
                    content_text,
                    tags: parse_csv_tags(tags),
                    ensure_asset: Some(!no_ensure_asset),
                    fencing_token,
                    holder_agent,
                    channel: Some("cli".to_string()),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 语义切片手工录入成功: {} #{} [{} / MANUAL] (id={}, total={}{})",
                    rep.segment.asset_path,
                    rep.segment.segment_index,
                    rep.segment.modality,
                    rep.segment.id,
                    rep.total_segments_for_asset,
                    if rep.asset_auto_created { ", 已自动补建宿主资产" } else { "" }
                );
            }
        }
        FactManualCommands::SegmentDelete {
            path,
            segment_id,
            segment_index,
            all,
            manual_only,
            fencing_token,
            holder_agent,
            json,
        } => {
            let rep = FactManualEntryService::delete_segment(
                provider,
                ManualSegmentDeleteRequest {
                    asset_path: path,
                    segment_id,
                    segment_index,
                    delete_all: all,
                    manual_only,
                    fencing_token,
                    holder_agent,
                    channel: Some("cli".to_string()),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 已删除 {} 条切片 ({}，剩余 {})",
                    rep.deleted_count, rep.asset_path, rep.remaining_count
                );
            }
        }
        FactManualCommands::Node {
            id,
            node_type,
            name,
            label,
            summary,
            properties,
            no_merge,
            json,
        } => {
            let props = parse_json_object(&properties, "--properties")?;
            let rep = FactManualEntryService::upsert_fact_node(
                provider,
                ManualFactNodeUpsertRequest {
                    id,
                    node_type,
                    name,
                    label,
                    summary,
                    properties: Some(props),
                    merge: Some(!no_merge),
                    channel: Some("cli".to_string()),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 事实节点手工{}成功: {} [{}] (id={})",
                    if rep.created { "录入" } else { "更新" },
                    rep.node.label,
                    rep.node.node_type,
                    rep.node.id
                );
            }
        }
        FactManualCommands::NodeDelete { id, json } => {
            let rep = FactManualEntryService::delete_fact_node(provider, &id, Some("cli"))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!("✅ 已删除事实节点: {} (count={})", rep.id, rep.deleted_nodes);
            }
        }
        FactManualCommands::Nodes {
            node_type,
            query,
            manual_only,
            limit,
            json,
        } => {
            let nodes = FactManualEntryService::list_fact_nodes(
                provider,
                node_type.as_deref(),
                query.as_deref(),
                manual_only,
                limit,
            )?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "count": nodes.len(),
                        "nodes": nodes
                    }))?
                );
            } else {
                println!("事实图谱节点 (共 {} 条):", nodes.len());
                for n in nodes {
                    println!("  - [{}] {} ({})", n.node_type, n.label, n.id);
                }
            }
        }
        FactManualCommands::Edge {
            source_id,
            target_id,
            relation,
            weight,
            confidence,
            evidence_tier,
            direction_kind,
            properties,
            json,
        } => {
            let props = parse_json_object(&properties, "--properties")?;
            let rep = FactManualEntryService::upsert_fact_edge(
                provider,
                ManualFactEdgeUpsertRequest {
                    source_id,
                    target_id,
                    relation,
                    weight,
                    confidence,
                    evidence_tier,
                    direction_kind,
                    properties: Some(props),
                    channel: Some("cli".to_string()),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 事实关系边手工录入成功: {} -[{}]-> {} (tier={}, weight={})",
                    rep.edge.source_id,
                    rep.edge.relation,
                    rep.edge.target_id,
                    rep.edge.evidence_tier,
                    rep.edge.weight
                );
            }
        }
        FactManualCommands::EdgeDelete {
            source_id,
            target_id,
            relation,
            json,
        } => {
            let rep = FactManualEntryService::delete_fact_edge(
                storage,
                &source_id,
                &target_id,
                &relation,
                Some("cli"),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 已删除事实关系边: {} -[{}]-> {} (count={})",
                    rep.source_id, rep.relation, rep.target_id, rep.deleted_edges
                );
            }
        }
        FactManualCommands::EdgeFeedback {
            source_id,
            target_id,
            relation,
            outcome,
            evidence_weight,
            pre_state,
            intervention,
            post_state,
            note,
            json,
        } => {
            let parsed_outcome = agent_body::fact::epistemic::EpistemicOutcome::parse(&outcome)?;
            let rep = agent_body::fact::epistemic::apply_fact_edge_feedback(
                provider,
                agent_body::fact::epistemic::FactEdgeFeedbackRequest {
                    source_id,
                    target_id,
                    relation,
                    outcome: parsed_outcome,
                    evidence_weight,
                    pre_state,
                    intervention,
                    post_state,
                    note,
                    channel: Some("cli".to_string()),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "✅ 事实边认识论反馈已更新: {} -[{}]-> {} | status={} (tier={}, dir={}, mean={:.4}, lower95={:.4}, hits={}, misses={})",
                    rep.source_id,
                    rep.relation,
                    rep.target_id,
                    rep.epistemic_status,
                    rep.evidence_tier,
                    rep.direction_kind,
                    rep.posterior.mean,
                    rep.posterior.lower_bound_95,
                    rep.hit_count,
                    rep.miss_count
                );
            }
        }
        FactManualCommands::Edges {
            node_id,
            source_id,
            target_id,
            relation,
            manual_only,
            limit,
            json,
        } => {
            let edges = FactManualEntryService::list_fact_edges(
                storage,
                node_id.as_deref(),
                source_id.as_deref(),
                target_id.as_deref(),
                relation.as_deref(),
                manual_only,
                limit,
            )?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "count": edges.len(),
                        "edges": edges
                    }))?
                );
            } else {
                println!("事实图谱关系边 (共 {} 条):", edges.len());
                for e in edges {
                    println!(
                        "  - {} -[{}]-> {} (tier={}, w={})",
                        e.source_id, e.relation, e.target_id, e.evidence_tier, e.weight
                    );
                }
            }
        }
    }
    Ok(())
}
