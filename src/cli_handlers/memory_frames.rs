use anyhow::Result;
use agent_body::fact::frame_evolution::{
    crystallize_procedural_motifs, evolve_frame_metabolism, run_incremental_dream_cycle,
    split_entity_merge,
};
use agent_body::storage::models::FrameQueryFilter;
use agent_body::storage::Storage;

pub struct FramesQueryArgs {
    pub entity: Option<String>,
    pub predicate: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub memory_id: Option<String>,
    pub all: bool,
    pub limit: usize,
    pub json: bool,
}

pub fn handle_frames_query(storage: &Storage, args: FramesQueryArgs) -> Result<()> {
    let clean = |opt: Option<String>| -> Option<String> {
        opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    let bounded_limit = args.limit.clamp(1, 200);
    let entity_ids = clean(args.entity).map(|e| vec![e]).unwrap_or_default();
    let filter = FrameQueryFilter {
        entity_ids,
        predicate: clean(args.predicate),
        frame_kind: clean(args.kind),
        status: clean(args.status),
        source_memory_id: clean(args.memory_id),
        only_indexable: !args.all,
        limit: bounded_limit,
    };

    let frames = storage.provider().query_fact_frames(&filter)?;
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "count": frames.len(),
                "limit": bounded_limit,
                "frames": frames,
            }))?
        );
        return Ok(());
    }

    println!("超图演化事实帧（共 {} 条，上限 {}）:", frames.len(), bounded_limit);
    if frames.is_empty() {
        println!("  (无匹配事实帧)");
        return Ok(());
    }
    for f in frames {
        let roles_desc = f
            .roles
            .iter()
            .map(|r| format!("{}={}", r.role_name, r.entity_id))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "  - [{} | {}] {} ({}) | ev={} hit={} sal={:.2} idx={} | roles=[{}] | src={}",
            f.frame_id,
            f.status,
            f.predicate,
            f.frame_kind,
            f.evidence_count,
            f.hit_count,
            f.salience_weight,
            f.indexable,
            roles_desc,
            f.source_memory_id
        );
        if let Some(ref sup) = f.superseded_by {
            println!("    superseded_by: {}", sup);
        }
    }
    Ok(())
}

pub fn handle_lineage_list(
    storage: &Storage,
    limit: usize,
    include_neg_cache: bool,
    json: bool,
) -> Result<()> {
    let bounded_limit = limit.clamp(1, 200);
    let provider = storage.provider();
    let lineage = provider.list_graph_merge_lineage(bounded_limit)?;
    let neg_cache = if include_neg_cache {
        provider.list_graph_neg_cache(bounded_limit)?
    } else {
        Vec::new()
    };

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "lineage_count": lineage.len(),
                "lineage": lineage,
                "neg_cache_count": neg_cache.len(),
                "neg_cache": neg_cache,
            }))?
        );
        return Ok(());
    }

    println!("AutoDream 实体合并谱系（共 {} 条）:", lineage.len());
    for rec in &lineage {
        let state = if let Some(ref rev) = rec.reverted_at {
            format!(
                "REVERTED at {} ({})",
                rev,
                rec.revert_reason.as_deref().unwrap_or("-")
            )
        } else {
            "ACTIVE".to_string()
        };
        println!(
            "  - {} | {} <- {} | score={:.2} | affected_frames={} | {}",
            rec.merge_id,
            rec.canonical_entity_id,
            rec.absorbed_entity_id,
            rec.evidence_score,
            rec.affected_frames.len(),
            state
        );
    }
    if include_neg_cache {
        println!("否定缓存配对（共 {} 条）:", neg_cache.len());
        for nc in &neg_cache {
            println!(
                "  - {} | rule={} | decided_at={}",
                nc.pair_hash, nc.rule_kind, nc.decided_at
            );
        }
    }
    Ok(())
}

pub fn handle_split_merge(
    storage: &Storage,
    merge_id: String,
    reason: String,
    json: bool,
) -> Result<()> {
    let mid = merge_id.trim();
    if mid.is_empty() {
        anyhow::bail!("merge_id 不能为空");
    }
    let clean_reason = if reason.trim().is_empty() {
        "manual cli split rollback"
    } else {
        reason.trim()
    };
    let restored_frames = split_entity_merge(storage.provider().as_ref(), mid, clean_reason)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "merge_id": mid,
                "restored_frames": restored_frames,
                "reason": clean_reason,
                "neg_cached": true,
            }))?
        );
        return Ok(());
    }
    println!(
        "✅ 已撤销合并 '{}'，恢复 {} 条帧关联并写入否定缓存（原因: {}）。",
        mid, restored_frames, clean_reason
    );
    Ok(())
}

pub fn handle_dream_cycle(
    storage: &Storage,
    max_pairs: usize,
    with_metabolism: bool,
    stale_days: i64,
    crystallize: bool,
    min_occurrences: usize,
    json: bool,
) -> Result<()> {
    let provider = storage.provider();
    let dream = run_incremental_dream_cycle(provider.as_ref(), max_pairs.clamp(1, 500))?;
    let metabolism = if with_metabolism {
        Some(evolve_frame_metabolism(provider.as_ref(), stale_days.max(1))?)
    } else {
        None
    };
    let crystallized_motifs = if crystallize {
        Some(crystallize_procedural_motifs(
            provider.as_ref(),
            min_occurrences.max(1),
        )?)
    } else {
        None
    };

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "dream": dream,
                "metabolism": metabolism,
                "crystallized_motifs": crystallized_motifs,
            }))?
        );
        return Ok(());
    }

    println!(
        "🌙 AutoDream 增量整理完成: pairs_inspected={}, merged={}, neg_cached={}, skipped_neg_cache={}",
        dream.pairs_inspected, dream.merged_count, dream.neg_cached_count, dream.skipped_neg_cache
    );
    if !dream.merge_ids.is_empty() {
        println!("  merge_ids: {:?}", dream.merge_ids);
    }
    if let Some(ref m) = metabolism {
        println!(
            "  🧬 帧代谢整理: scanned={}, decayed={}, quarantined={}",
            m.scanned_frames, m.decayed_frames, m.quarantined_frames
        );
    }
    if let Some(motifs) = crystallized_motifs {
        println!("  💎 程序记忆结晶: crystallized_motifs={}", motifs);
    }
    Ok(())
}
