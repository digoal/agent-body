//! CLI `agent-body memory detail | quality | boost | downweight | govern` 处理器。

use anyhow::Result;

use crate::cli_memory_args::{
    MemoryBoostArgs, MemoryDetailArgs, MemoryDownweightArgs, MemoryGovernArgs, MemoryQualityArgs,
};
use agent_body::memory::{
    boost_memory, downweight_memory, evaluate_memory_quality, govern_memories, inspect_memory_detail,
    MemoryBoostRequest, MemoryDownweightRequest, MemoryGovernOptions,
};
use agent_body::storage::Storage;

pub(crate) fn handle_memory_detail(args: MemoryDetailArgs, storage: &Storage) -> Result<()> {
    let rep = inspect_memory_detail(
        storage,
        &args.id,
        args.query.as_deref(),
        args.limit,
        args.revisions,
    )?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rep)?);
        return Ok(());
    }

    println!("记忆详情: {} [{} | {} | v{}]", rep.memory.id, rep.memory.memory_type, rep.memory.status, rep.memory.version);
    println!(
        "品质评分: {:.3} ({:?}) | weight={:.3} | confidence={:.3} | trust={} | pinned={} | hits={} | boost={} | penalize={}",
        rep.quality.score,
        rep.quality.tier,
        rep.memory.weight,
        rep.memory.confidence,
        rep.memory.trust_level,
        rep.memory.pinned,
        rep.memory.access_count,
        rep.quality.boost_count,
        rep.quality.penalize_count
    );
    if let Some(ref sum) = rep.memory.summary {
        println!("摘要: {sum}");
    }
    println!("无损正文:\n{}", rep.memory.content);
    if !rep.evidence_refs.is_empty() {
        println!("证据引用: {}", rep.evidence_refs.join(", "));
    }
    if !rep.parent_summaries.is_empty() {
        println!("归属父摘要 ({} 条):", rep.parent_summaries.len());
        for p in &rep.parent_summaries {
            println!("  - {} [{}] {}", p.id, p.status, p.summary.as_deref().unwrap_or(""));
        }
    }
    if rep.total_source_details > 0 {
        println!(
            "关联原始明细: 共 {} 条 (命中 {} 条, 展示 {} 条):",
            rep.total_source_details,
            rep.matched_source_details,
            rep.source_details.len()
        );
        for d in &rep.source_details {
            let preview: String = d.content.chars().take(120).collect();
            let snap_tag = if d.is_snapshot { " [快照]" } else { "" };
            println!("  - {}{} [{} | w={:.2}] {}", d.id, snap_tag, d.status, d.weight, preview);
        }
    }
    if !rep.revision_chain.is_empty() {
        println!("修订链 ({} 版):", rep.revision_chain.len());
        for r in &rep.revision_chain {
            println!("  - v{} {} [{}] {}", r.version, r.id, r.status, r.summary.as_deref().unwrap_or(""));
        }
    }
    Ok(())
}

pub(crate) fn handle_memory_quality(args: MemoryQualityArgs, storage: &Storage) -> Result<()> {
    let rep = evaluate_memory_quality(storage, args.tier.as_deref(), args.query.as_deref(), args.limit)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rep)?);
        return Ok(());
    }

    println!(
        "活跃记忆品质总览: 共 {} 条 | 均分 {:.3} | 黄金={} 健康={} 降温={} 低质={} | 受保护={} | 压缩摘要={}",
        rep.total_active,
        rep.avg_score,
        rep.tier_counts.golden,
        rep.tier_counts.healthy,
        rep.tier_counts.cooling,
        rep.tier_counts.low,
        rep.protected_count,
        rep.compacted_summary_count
    );
    if rep.items.is_empty() {
        println!("（无匹配记忆）");
        return Ok(());
    }
    for item in &rep.items {
        let prot = if item.protected { " [保护]" } else { "" };
        println!(
            "  [{:?} {:.3}] {}{} | w={:.2} trust={} hits={} boost={} pen={} | {:?} | {}",
            item.tier,
            item.score,
            item.memory_id,
            prot,
            item.weight,
            item.trust_level,
            item.access_count,
            item.boost_count,
            item.penalize_count,
            item.recommended_action,
            item.summary_preview
        );
    }
    Ok(())
}

pub(crate) fn handle_memory_boost(args: MemoryBoostArgs, storage: &Storage) -> Result<()> {
    let pin = if args.pin {
        Some(true)
    } else if args.unpin {
        Some(false)
    } else {
        None
    };
    let res = boost_memory(
        storage,
        &MemoryBoostRequest {
            memory_id: args.id,
            delta: args.delta,
            reason: args.reason,
            pin,
            trust_level: args.trust,
            actor: Some("cli:memory_boost".to_string()),
        },
    )?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&res)?);
        return Ok(());
    }
    println!(
        "已加权记忆 {}: weight {:.3} -> {:.3} | score {:.3} -> {:.3} ({:?}) | boost={} | trust={} | pinned={}",
        res.memory_id,
        res.old_weight,
        res.new_weight,
        res.old_score,
        res.new_score,
        res.new_tier,
        res.boost_count,
        res.trust_level,
        res.pinned
    );
    Ok(())
}

pub(crate) fn handle_memory_downweight(args: MemoryDownweightArgs, storage: &Storage) -> Result<()> {
    let res = downweight_memory(
        storage,
        &MemoryDownweightRequest {
            memory_id: args.id,
            factor: args.factor,
            delta: args.delta,
            reason: args.reason,
            actor: Some("cli:memory_downweight".to_string()),
        },
    )?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&res)?);
        return Ok(());
    }
    println!(
        "已软降权记忆 {} (保持 active 可召回): weight {:.3} -> {:.3} | score {:.3} -> {:.3} ({:?}) | penalize={}",
        res.memory_id,
        res.old_weight,
        res.new_weight,
        res.old_score,
        res.new_score,
        res.new_tier,
        res.penalize_count
    );
    if let Some(ref w) = res.eviction_warning {
        println!("⚠️  {w}");
    }
    Ok(())
}

pub(crate) fn handle_memory_govern(args: MemoryGovernArgs, storage: &Storage) -> Result<()> {
    let rep = govern_memories(
        storage,
        &MemoryGovernOptions {
            apply: args.apply,
            evict_threshold: args.evict_threshold,
            decay_days: args.decay_days,
            max_evict: args.max_evict,
            limit: args.limit,
            actor: Some("cli:memory_govern".to_string()),
        },
    )?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rep)?);
        return Ok(());
    }
    let mode = if rep.apply { "已执行落盘" } else { "Dry-Run 预览 (加 --apply 执行)" };
    println!(
        "记忆品质治理 [{mode}]: 扫描={} 受保护={} 衰减={} 冷归档={} 淘汰={}",
        rep.total_scanned,
        rep.protected_count,
        rep.decayed_count,
        rep.archived_count,
        rep.evicted_count
    );
    for e in &rep.decayed {
        println!("  [衰减] {} score={:.3} w={:.2}->{:.2} | {}", e.memory_id, e.score, e.old_weight, e.new_weight, e.reasons.join("; "));
    }
    for e in &rep.archived {
        println!("  [冷归档] {} score={:.3} {}->{} | {}", e.memory_id, e.score, e.old_status, e.new_status, e.reasons.join("; "));
    }
    for e in &rep.evicted {
        println!("  [淘汰] {} score={:.3} {}->{} | {}", e.memory_id, e.score, e.old_status, e.new_status, e.reasons.join("; "));
    }
    Ok(())
}
