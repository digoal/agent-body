use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;

use crate::fact::knowledge_terms::AliasCanonicalizer;
use crate::storage::models::{
    FactFrameRecord, FactFrameRoleRecord, FactNodeRecord, FrameQueryFilter,
    GraphMergeLineageRecord, GraphNegCacheRecord,
};
use crate::storage::spi::StorageProvider;

use super::projection::extract_verbatim_span;
use super::{
    canonical_pair_hash, compute_frame_identity_key, ingest_fact_frame,
    merge_source_memory_ids, DreamCycleReport, IngestFrameOutcome, MetabolismReport,
};

const DREAM_SAFE_ENTITY_TYPES: &[&str] = &[
    "project",
    "tool",
    "service",
    "file",
    "authoritative_site",
    "person",
    "organization",
    "location",
    "concept",
];

/// 可逆实体合并：重定向角色槽位、对重算后碰撞的语义帧做可交换合并，并记录精确谱系
pub fn merge_entities_reversible(
    provider: &dyn StorageProvider,
    canonical_entity_id: &str,
    absorbed_entity_id: &str,
    evidence_score: f32,
) -> Result<GraphMergeLineageRecord> {
    if canonical_entity_id.trim().is_empty() || absorbed_entity_id.trim().is_empty() {
        anyhow::bail!("canonical_entity_id 与 absorbed_entity_id 不能为空");
    }
    if canonical_entity_id == absorbed_entity_id {
        anyhow::bail!("拒绝自合并同一实体: {}", canonical_entity_id);
    }

    let now_iso = chrono::Utc::now().to_rfc3339();
    let affected_frames =
        provider.redirect_frame_roles_entity(absorbed_entity_id, canonical_entity_id)?;

    let mut seen_identities: HashMap<String, FactFrameRecord> = HashMap::new();
    for fid in &affected_frames {
        let Some(mut frame) = provider.get_fact_frame(fid)? else {
            continue;
        };
        if frame.status != "active" || frame.frame_kind == "episodic" {
            continue;
        }
        let new_ik = compute_frame_identity_key(&frame);
        if let Some(mut survivor) = seen_identities.remove(&new_ik) {
            survivor.source_memory_ids = merge_source_memory_ids(
                &survivor.source_memory_ids,
                &frame.source_memory_ids,
                &survivor.source_memory_id,
                &frame.source_memory_id,
            );
            survivor.evidence_count = survivor
                .evidence_count
                .saturating_add(frame.evidence_count.max(1));
            survivor.confidence = survivor.confidence.max(frame.confidence);
            survivor.salience_weight = survivor.salience_weight.max(frame.salience_weight);
            survivor.updated_at = Some(now_iso.clone());
            provider.upsert_fact_frame(&survivor)?;
            let _sup =
                provider.supersede_fact_frame(&frame.frame_id, &survivor.frame_id, &now_iso)?;
            seen_identities.insert(new_ik, survivor);
        } else if let Some(mut existing) = provider.find_active_frame_by_identity(&new_ik)? {
            if existing.frame_id != frame.frame_id {
                existing.source_memory_ids = merge_source_memory_ids(
                    &existing.source_memory_ids,
                    &frame.source_memory_ids,
                    &existing.source_memory_id,
                    &frame.source_memory_id,
                );
                existing.evidence_count = existing
                    .evidence_count
                    .saturating_add(frame.evidence_count.max(1));
                existing.confidence = existing.confidence.max(frame.confidence);
                existing.salience_weight = existing.salience_weight.max(frame.salience_weight);
                existing.updated_at = Some(now_iso.clone());
                provider.upsert_fact_frame(&existing)?;
                let _sup =
                    provider.supersede_fact_frame(&frame.frame_id, &existing.frame_id, &now_iso)?;
                seen_identities.insert(new_ik, existing);
            } else {
                frame.identity_key = new_ik.clone();
                provider.upsert_fact_frame(&frame)?;
                seen_identities.insert(new_ik, frame);
            }
        } else {
            frame.identity_key = new_ik.clone();
            provider.upsert_fact_frame(&frame)?;
            seen_identities.insert(new_ik, frame);
        }
    }

    let merge_id = format!("mrg-{}", uuid::Uuid::new_v4().simple());
    let rec = GraphMergeLineageRecord {
        merge_id,
        canonical_entity_id: canonical_entity_id.to_string(),
        absorbed_entity_id: absorbed_entity_id.to_string(),
        affected_frames,
        evidence_score,
        merged_at: now_iso,
        reverted_at: None,
        revert_reason: None,
    };
    provider.insert_graph_merge_lineage(&rec)?;
    Ok(rec)
}

/// 按合并谱系无损回滚实体拆分，并自动将该实体对拉入 graph_neg_cache 防止后续误合
pub fn split_entity_merge(
    provider: &dyn StorageProvider,
    merge_id: &str,
    reason: &str,
) -> Result<usize> {
    let lineages = provider.list_graph_merge_lineage(10_000)?;
    let Some(target) = lineages
        .into_iter()
        .find(|r| r.merge_id == merge_id && r.reverted_at.is_none())
    else {
        anyhow::bail!("未找到可回滚的活跃合并谱系: {}", merge_id);
    };

    let restored = provider.restore_frame_roles_entity(
        &target.affected_frames,
        &target.canonical_entity_id,
        &target.absorbed_entity_id,
    )?;

    let now_iso = chrono::Utc::now().to_rfc3339();
    for fid in &target.affected_frames {
        if let Some(mut frame) = provider.get_fact_frame(fid)? {
            frame.identity_key = compute_frame_identity_key(&frame);
            if frame.status == "superseded" {
                frame.status = "active".to_string();
                frame.valid_until = None;
                frame.superseded_by = None;
            }
            frame.updated_at = Some(now_iso.clone());
            provider.upsert_fact_frame(&frame)?;
        }
    }

    let _reverted = provider.revert_graph_merge_lineage(merge_id, &now_iso, reason)?;
    provider.upsert_graph_neg_cache(&GraphNegCacheRecord {
        pair_hash: canonical_pair_hash(&target.canonical_entity_id, &target.absorbed_entity_id),
        rule_kind: "entity_merge_reverted".to_string(),
        decided_at: now_iso,
        expires_at: None,
    })?;

    Ok(restored)
}

fn normalize_entity_surface(s: &str) -> String {
    s.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ' ' | '.'))
        .collect()
}

fn char_trigrams(s: &str) -> HashSet<String> {
    let padded = format!("  {}  ", s);
    let chars: Vec<char> = padded.chars().collect();
    let mut set = HashSet::new();
    for win in chars.windows(3) {
        let tri: String = win.iter().collect();
        set.insert(tri);
    }
    set
}

fn entity_pair_similarity(
    a: &FactNodeRecord,
    b: &FactNodeRecord,
    aliases: &AliasCanonicalizer,
) -> f32 {
    let ca = aliases.canonicalize(&a.name);
    let cb = aliases.canonicalize(&b.name);
    if !ca.is_empty() && ca == cb {
        return 1.0;
    }
    let na = normalize_entity_surface(&a.name);
    let nb = normalize_entity_surface(&b.name);
    if !na.is_empty() && na == nb {
        return 0.96;
    }
    let ta = char_trigrams(&na);
    let tb = char_trigrams(&nb);
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count() as f32;
    let union = ta.union(&tb).count() as f32;
    if union == 0.0 {
        0.0
    } else {
        inter / union
    }
}

/// 增量 AutoDream：仅在 T_safe 稳定实体白名单内巡检、查负缓存、有界合并高置信重复实体
pub fn run_incremental_dream_cycle(
    provider: &dyn StorageProvider,
    max_pairs: usize,
) -> Result<DreamCycleReport> {
    let mut report = DreamCycleReport::default();
    let cap = if max_pairs == 0 { 80 } else { max_pairs };
    let now_iso = chrono::Utc::now().to_rfc3339();
    let aliases = AliasCanonicalizer::default();

    let all_nodes = provider.list_all_fact_nodes(2000)?;
    let safe_nodes: Vec<FactNodeRecord> = all_nodes
        .into_iter()
        .filter(|n| {
            let nt = n.node_type.trim().to_ascii_lowercase();
            DREAM_SAFE_ENTITY_TYPES.contains(&nt.as_str())
        })
        .collect();

    let mut merged_ids: HashSet<String> = HashSet::new();
    'outer: for i in 0..safe_nodes.len() {
        if merged_ids.contains(&safe_nodes[i].id) {
            continue;
        }
        for j in (i + 1)..safe_nodes.len() {
            if report.pairs_inspected >= cap {
                break 'outer;
            }
            if merged_ids.contains(&safe_nodes[j].id) {
                continue;
            }
            if !safe_nodes[i]
                .node_type
                .eq_ignore_ascii_case(&safe_nodes[j].node_type)
            {
                continue;
            }

            let pair_hash = canonical_pair_hash(&safe_nodes[i].id, &safe_nodes[j].id);
            let blocked_reverted =
                provider.has_graph_neg_cache(&pair_hash, "entity_merge_reverted", &now_iso)?;
            let blocked_rejected =
                provider.has_graph_neg_cache(&pair_hash, "entity_merge_rejected", &now_iso)?;
            if blocked_reverted || blocked_rejected {
                report.skipped_neg_cache += 1;
                continue;
            }

            let sim = entity_pair_similarity(&safe_nodes[i], &safe_nodes[j], &aliases);
            if sim < 0.72 {
                continue;
            }
            report.pairs_inspected += 1;

            if sim >= 0.88 {
                let deg_i = provider
                    .count_entity_frame_degree(&safe_nodes[i].id)
                    .unwrap_or(0);
                let deg_j = provider
                    .count_entity_frame_degree(&safe_nodes[j].id)
                    .unwrap_or(0);
                let (canonical, absorbed) = if deg_i > deg_j
                    || (deg_i == deg_j && safe_nodes[i].id <= safe_nodes[j].id)
                {
                    (&safe_nodes[i].id, &safe_nodes[j].id)
                } else {
                    (&safe_nodes[j].id, &safe_nodes[i].id)
                };
                let lineage = merge_entities_reversible(provider, canonical, absorbed, sim)?;
                merged_ids.insert(absorbed.clone());
                report.merged_count += 1;
                report.merge_ids.push(lineage.merge_id);
            } else {
                provider.upsert_graph_neg_cache(&GraphNegCacheRecord {
                    pair_hash,
                    rule_kind: "entity_merge_rejected".to_string(),
                    decided_at: now_iso.clone(),
                    expires_at: None,
                })?;
                report.neg_cached_count += 1;
            }
        }
    }

    Ok(report)
}

/// 图谱自身新陈代谢：基于命中/错失反馈衰减低价值事实帧；长期零命中极低显著度仅隔离索引帧，绝不动 memories 原文
pub fn evolve_frame_metabolism(
    provider: &dyn StorageProvider,
    stale_days: i64,
) -> Result<MetabolismReport> {
    let mut report = MetabolismReport::default();
    let now = chrono::Utc::now();
    let frames = provider.query_fact_frames(&FrameQueryFilter {
        status: Some("active".to_string()),
        limit: 1000,
        ..Default::default()
    })?;
    report.scanned_frames = frames.len();

    for frame in frames {
        let ts_opt = frame.updated_at.as_deref().or(frame.created_at.as_deref());
        let is_stale = ts_opt
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| {
                now.signed_duration_since(dt.with_timezone(&chrono::Utc))
                    .num_days()
                    >= stale_days.max(0)
            })
            .unwrap_or(false);

        let too_many_misses = frame.miss_count > frame.hit_count.saturating_mul(2).saturating_add(3);
        if !(too_many_misses || (is_stale && frame.hit_count == 0 && frame.miss_count > 0)) {
            continue;
        }

        let heat_floor = (0.05 * ((1.0 + frame.hit_count.max(0) as f32).ln())).min(0.30);
        let new_salience = (frame.salience_weight * 0.85).max(heat_floor).max(0.05);
        let next_status = if new_salience < 0.15 && frame.hit_count == 0 {
            report.quarantined_frames += 1;
            Some("quarantined")
        } else {
            None
        };
        if provider.record_fact_frame_feedback(&frame.frame_id, 0, 0, new_salience, next_status)? {
            report.decayed_frames += 1;
        }
    }

    Ok(report)
}

/// 跨情景成功母题晶化为可溯源程序记忆（必须通过原文字串引文门禁）
pub fn crystallize_procedural_motifs(
    provider: &dyn StorageProvider,
    min_occurrences: usize,
) -> Result<usize> {
    let threshold = min_occurrences.max(2);
    let episodes = provider.query_fact_frames(&FrameQueryFilter {
        frame_kind: Some("episodic".to_string()),
        status: Some("active".to_string()),
        only_indexable: true,
        limit: 500,
        ..Default::default()
    })?;

    #[derive(Default)]
    struct MotifBucket {
        predicate: String,
        roles: Vec<FactFrameRoleRecord>,
        mem_ids: Vec<String>,
    }

    let mut groups: BTreeMap<String, MotifBucket> = BTreeMap::new();
    for ep in episodes {
        let is_success = ep
            .literals
            .get("outcome")
            .and_then(|v| v.as_str())
            .map(|s| s.eq_ignore_ascii_case("success"))
            .unwrap_or(false);
        if !is_success || ep.roles.is_empty() {
            continue;
        }
        let mut role_sig: Vec<String> = ep
            .roles
            .iter()
            .map(|r| format!("{}={}", r.role_name, r.entity_id))
            .collect();
        role_sig.sort();
        let group_key = format!("{}|{}", ep.predicate, role_sig.join(","));
        let entry = groups.entry(group_key).or_insert_with(|| MotifBucket {
            predicate: ep.predicate.clone(),
            roles: ep.roles.clone(),
            mem_ids: Vec::new(),
        });
        for mid in &ep.source_memory_ids {
            if !entry.mem_ids.contains(mid) {
                entry.mem_ids.push(mid.clone());
            }
        }
    }

    let mut crystallized = 0usize;
    for (_key, bucket) in groups {
        if bucket.mem_ids.len() < threshold {
            continue;
        }
        let Some(latest_mem_id) = bucket.mem_ids.last() else {
            continue;
        };
        let Some(mem) = provider.get_memory_by_id(latest_mem_id)? else {
            continue;
        };
        let Some(span) = extract_verbatim_span(&mem.content) else {
            continue;
        };
        let proc_frame = FactFrameRecord {
            frame_id: String::new(),
            frame_kind: "procedural".to_string(),
            predicate: format!("skill:{}", bucket.predicate),
            identity_key: String::new(),
            roles: bucket.roles,
            literals: serde_json::json!({
                "crystallized_from_episodes": bucket.mem_ids.len(),
                "outcome": "success",
            }),
            source_memory_id: mem.id.clone(),
            source_memory_ids: bucket.mem_ids,
            source_span: Some(span),
            evidence_count: 1,
            status: "active".to_string(),
            valid_from: None,
            valid_until: None,
            superseded_by: None,
            confidence: 0.85,
            salience_weight: 1.1,
            hit_count: 0,
            miss_count: 0,
            indexable: true,
            created_at: None,
            updated_at: None,
        };
        match ingest_fact_frame(provider, proc_frame)? {
            IngestFrameOutcome::Inserted(_) | IngestFrameOutcome::Merged { .. } => {
                crystallized += 1;
            }
            IngestFrameOutcome::Quarantined { .. } | IngestFrameOutcome::NonIndexable(_) => {}
        }
    }

    Ok(crystallized)
}
