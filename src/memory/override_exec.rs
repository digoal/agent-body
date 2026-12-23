use std::collections::HashSet;

use anyhow::{bail, Result};

use crate::memory::demote::RECALL_DEMOTED_TAG;
use crate::memory::lifecycle::MemoryLifecycleManager;
use crate::memory::{revision, MemoryManager};
use crate::scanner::metadata::SecretRedactor;
use crate::storage::{MemoryRecord, Storage};

use super::override_engine::{
    preview_text, MemoryOverrideMode, MemoryOverrideRequest, MemoryOverrideResult,
};

pub(super) struct OverrideExecCtx<'a> {
    pub(super) storage: &'a Storage,
    pub(super) target_trust: &'a str,
    pub(super) parsed_evidence: &'a [revision::ParsedEvidenceRef],
    pub(super) sanitized_reason: Option<String>,
    pub(super) actor: &'a str,
    pub(super) now_iso: &'a str,
}

fn load_memories_by_ids(storage: &Storage, ids: &[String]) -> Result<Vec<MemoryRecord>> {
    let mut records = Vec::with_capacity(ids.len());
    for tid in ids {
        let rec = storage
            .get_memory_by_id(tid)?
            .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: 待覆盖记忆 '{}' 不存在", tid))?;
        records.push(rec);
    }
    Ok(records)
}

pub(super) fn execute_keep_existing(
    ctx: &OverrideExecCtx<'_>,
    req: &MemoryOverrideRequest,
    explicit_retire: &[String],
) -> Result<MemoryOverrideResult> {
    let storage = ctx.storage;
    let target_trust = ctx.target_trust;
    let parsed_evidence = ctx.parsed_evidence;
    let sanitized_reason = ctx.sanitized_reason.clone();
    let actor = ctx.actor;
    let now_iso = ctx.now_iso;
    let winner_id = req
        .winner_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("INVALID_ARGUMENT: keep_existing 模式必须提供 winner_id"))?;

    let mut winner = storage
        .get_memory_by_id(winner_id)?
        .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: 胜出记忆 '{}' 不存在", winner_id))?;
    if winner.status == "archived" {
        bail!(
            "WINNER_ARCHIVED: 记忆 '{}' 已进入冷归档 archived，禁止直接晋升覆盖",
            winner_id
        );
    }

    let winner_ver = revision::memory_version(&winner.tags);
    if let Some(exp) = req.expected_version {
        if exp != winner_ver {
            bail!(
                "MEMORY_VERSION_CONFLICT: 胜出记忆 '{}' 当前版本为 v{}，与 expected_version=v{} 不一致",
                winner_id,
                winner_ver,
                exp
            );
        }
    }

    let target_ids = if explicit_retire.is_empty() {
        collect_auto_conflict_peers(storage, &winner)?
    } else {
        explicit_retire
            .iter()
            .filter(|id| id.as_str() != winner_id)
            .cloned()
            .collect()
    };
    if target_ids.is_empty() {
        bail!(
            "NO_TARGETS_TO_OVERRIDE: 未找到记忆 '{}' 的待覆盖冲突对端，请显式传入 retire_ids",
            winner_id
        );
    }

    let mut loser_records = load_memories_by_ids(storage, &target_ids)?;

    // 防 DAG 成环检测：若任一待覆盖目标已存在 target --supersedes--> winner_id，则自动前向回滚生成新版本
    let winner_links = storage.query_links_for_node("memory", winner_id)?;
    let target_set: HashSet<&str> = target_ids.iter().map(String::as_str).collect();
    let creates_cycle = winner_links.iter().any(|lnk| {
        lnk.relation == "supersedes"
            && lnk.source_type == "memory"
            && lnk.target_type == "memory"
            && lnk.target_id == winner_id
            && target_set.contains(lnk.source_id.as_str())
    });

    if creates_cycle || winner.status != "active" {
        let mut rollback_evidence = req.evidence_refs.clone();
        let winner_ref = format!("memory:{winner_id}");
        if !rollback_evidence.iter().any(|e| e.trim() == winner_ref) {
            rollback_evidence.push(winner_ref);
        }
        let parsed_rb_ev = revision::parse_evidence_refs(&rollback_evidence)?;
        let base_tags: Vec<String> = winner
            .tags
            .iter()
            .filter(|t| *t != RECALL_DEMOTED_TAG)
            .cloned()
            .collect();
        let max_ver = loser_records
            .iter()
            .map(|r| revision::memory_version(&r.tags))
            .fold(winner_ver, u32::max);
        let new_ver = max_ver.saturating_add(1);
        let canonical_ev: Vec<String> = parsed_rb_ev.iter().map(|e| e.canonical.clone()).collect();
        let new_id = format!("mem-{}", uuid::Uuid::new_v4());
        let final_tags = revision::with_revision_tags(&base_tags, new_ver, &parsed_rb_ev);
        let mut new_rec = MemoryRecord {
            id: new_id.clone(),
            memory_type: winner.memory_type.clone(),
            content: winner.content.clone(),
            summary: winner.summary.clone(),
            source_agent: Some(actor.to_string()),
            source_session: None,
            tags: final_tags,
            weight: winner.weight.max(0.8),
            pinned: winner.pinned,
            status: "active".to_string(),
            embedding: MemoryManager::try_embed_memory(&winner.content, winner.summary.as_deref()),
            provenance: format!("override_rollback:{winner_id}"),
            confidence: winner.confidence.max(0.8),
            trust_level: target_trust.to_string(),
            expires_at: req.expires_at.clone().or_else(|| winner.expires_at.clone()),
            last_verified_at: Some(now_iso.to_string()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        let mm = MemoryManager::new(storage.clone());
        let mut exclude_set: HashSet<String> = target_ids.iter().cloned().collect();
        exclude_set.insert(winner_id.to_string());
        let (matched, c_ids, _) =
            mm.find_write_contradictions_excluding(&new_id, &new_rec.content, &exclude_set);
        new_rec.contradiction_refs = c_ids.clone();
        new_rec.validate_trust()?;
        storage.insert_memory(&new_rec)?;
        attach_new_conflicts(storage, &matched, &new_id, now_iso)?;

        let retired_ids = retire_and_link_losers(
            storage,
            &new_id,
            &mut loser_records,
            parsed_rb_ev.as_slice(),
            now_iso,
        )?;
        let unblocked_ids = revision::scrub_retired_contradiction_refs(storage, &retired_ids)?;

        return Ok(MemoryOverrideResult {
            mode: MemoryOverrideMode::KeepExisting.as_str().to_string(),
            action_taken: "rolled_back_as_new_revision".to_string(),
            canonical_memory_id: new_id,
            canonical_version: new_ver,
            canonical_trust_level: target_trust.to_string(),
            canonical_content_preview: preview_text(&new_rec.content, 160),
            retired_ids,
            unblocked_ids,
            remaining_contradictions: c_ids,
            evidence_refs: canonical_ev,
            reason: sanitized_reason,
        });
    }

    // 常规无环胜出晋升：清空 winner 隔离与降级状态，提升 trust_level，追加 evidence
    let mut merged_ev = revision::memory_evidence_refs(&winner.tags);
    for ev in parsed_evidence {
        if !merged_ev.contains(&ev.canonical) {
            merged_ev.push(ev.canonical.clone());
        }
    }
    let final_parsed_ev = revision::parse_evidence_refs(&merged_ev)?;
    let base_tags: Vec<String> = winner
        .tags
        .iter()
        .filter(|t| *t != RECALL_DEMOTED_TAG)
        .cloned()
        .collect();
    winner.tags = revision::with_revision_tags(&base_tags, winner_ver, &final_parsed_ev);
    winner.status = "active".to_string();
    winner.trust_level = target_trust.to_string();
    winner.contradiction_refs.clear();
    winner.demote_count = 0;
    winner.demote_reason = None;
    winner.demoted_at = None;
    winner.last_verified_at = Some(now_iso.to_string());
    if let Some(ref exp) = req.expires_at {
        winner.expires_at = Some(exp.clone());
    }
    winner.validate_trust()?;
    storage.insert_memory(&winner)?;

    let retired_ids = retire_and_link_losers(
        storage,
        winner_id,
        &mut loser_records,
        parsed_evidence,
        now_iso,
    )?;
    let unblocked_ids = revision::scrub_retired_contradiction_refs(storage, &retired_ids)?;

    Ok(MemoryOverrideResult {
        mode: MemoryOverrideMode::KeepExisting.as_str().to_string(),
        action_taken: "promoted_winner".to_string(),
        canonical_memory_id: winner_id.to_string(),
        canonical_version: winner_ver,
        canonical_trust_level: target_trust.to_string(),
        canonical_content_preview: preview_text(&winner.content, 160),
        retired_ids,
        unblocked_ids,
        remaining_contradictions: Vec::new(),
        evidence_refs: final_parsed_ev.into_iter().map(|e| e.canonical).collect(),
        reason: sanitized_reason,
    })
}

pub(super) fn execute_replace_with_new(
    ctx: &OverrideExecCtx<'_>,
    req: &MemoryOverrideRequest,
    supersedes_ids: &[String],
) -> Result<MemoryOverrideResult> {
    let storage = ctx.storage;
    let target_trust = ctx.target_trust;
    let parsed_evidence = ctx.parsed_evidence;
    let sanitized_reason = ctx.sanitized_reason.clone();
    let actor = ctx.actor;
    let now_iso = ctx.now_iso;
    let raw_content = req.content.as_deref().unwrap_or("");
    if raw_content.trim().is_empty() {
        bail!("EMPTY_MEMORY_CONTENT: replace_with_new 模式必须提供非空 content");
    }
    if supersedes_ids.is_empty() {
        bail!("INVALID_ARGUMENT: replace_with_new 模式必须提供至少一个待覆盖记忆 ID (retire_ids / supersedes_ids)");
    }

    let mut old_records = load_memories_by_ids(storage, supersedes_ids)?;

    let active_count = old_records.iter().filter(|r| r.status == "active").count();
    if active_count == 0 {
        bail!(
            "MEMORY_VERSION_CONFLICT: 指定的 {} 条待覆盖记忆均已非 active 状态",
            old_records.len()
        );
    }

    let max_ver = old_records
        .iter()
        .map(|r| revision::memory_version(&r.tags))
        .max()
        .unwrap_or(1);
    if let Some(exp) = req.expected_version {
        if exp != max_ver {
            bail!(
                "MEMORY_VERSION_CONFLICT: 待覆盖记忆当前最高版本为 v{}，与 expected_version=v{} 不一致",
                max_ver,
                exp
            );
        }
    }

    let fallback_type = old_records
        .first()
        .map(|r| r.memory_type.as_str())
        .unwrap_or("decision");
    let canonical_type =
        MemoryManager::normalize_memory_type(req.memory_type.as_deref().unwrap_or(fallback_type))?;
    let sanitized_content = SecretRedactor::redact_preserving_newlines(raw_content);
    let mm = MemoryManager::new(storage.clone());
    mm.reject_if_prompt_injection(canonical_type, &sanitized_content)?;
    let sanitized_summary = req
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SecretRedactor::redact_single_line);
    let sanitized_tags: Vec<String> = req
        .tags
        .iter()
        .map(|t| SecretRedactor::redact_single_line(t.trim()))
        .filter(|t| !t.is_empty())
        .collect();

    let new_ver = max_ver.saturating_add(1);
    let final_tags = revision::with_revision_tags(&sanitized_tags, new_ver, parsed_evidence);
    let canonical_ev: Vec<String> = parsed_evidence.iter().map(|e| e.canonical.clone()).collect();
    let new_id = format!("mem-{}", uuid::Uuid::new_v4());
    let embedding =
        MemoryManager::try_embed_memory(&sanitized_content, sanitized_summary.as_deref());

    let exclude_set: HashSet<String> = supersedes_ids.iter().cloned().collect();
    let (matched, remaining_c_ids, _) =
        mm.find_write_contradictions_excluding(&new_id, &sanitized_content, &exclude_set);

    let new_rec = MemoryRecord {
        id: new_id.clone(),
        memory_type: canonical_type.to_string(),
        content: sanitized_content.clone(),
        summary: sanitized_summary,
        source_agent: Some(actor.to_string()),
        source_session: None,
        tags: final_tags,
        weight: 0.9,
        pinned: false,
        status: "active".to_string(),
        embedding,
        provenance: format!("override:{actor}"),
        confidence: 0.9,
        trust_level: target_trust.to_string(),
        expires_at: req.expires_at.clone(),
        last_verified_at: Some(now_iso.to_string()),
        contradiction_refs: remaining_c_ids.clone(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
    };
    new_rec.validate_trust()?;
    storage.insert_memory(&new_rec)?;
    attach_new_conflicts(storage, &matched, &new_id, now_iso)?;

    let retired_ids = retire_and_link_losers(
        storage,
        &new_id,
        &mut old_records,
        parsed_evidence,
        now_iso,
    )?;
    let unblocked_ids = revision::scrub_retired_contradiction_refs(storage, &retired_ids)?;

    Ok(MemoryOverrideResult {
        mode: MemoryOverrideMode::ReplaceWithNew.as_str().to_string(),
        action_taken: "replaced_with_new".to_string(),
        canonical_memory_id: new_id,
        canonical_version: new_ver,
        canonical_trust_level: target_trust.to_string(),
        canonical_content_preview: preview_text(&sanitized_content, 160),
        retired_ids,
        unblocked_ids,
        remaining_contradictions: remaining_c_ids,
        evidence_refs: canonical_ev,
        reason: sanitized_reason,
    })
}

fn collect_auto_conflict_peers(storage: &Storage, winner: &MemoryRecord) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in &winner.contradiction_refs {
        let id = r.trim();
        if !id.is_empty() && id != winner.id && seen.insert(id.to_string()) {
            out.push(id.to_string());
        }
    }
    let audit = MemoryLifecycleManager::new(storage).audit_memories()?;
    for issue in audit.conflicts {
        let peer = if issue.memory_id_a == winner.id {
            Some(issue.memory_id_b)
        } else if issue.memory_id_b == winner.id {
            Some(issue.memory_id_a)
        } else {
            None
        };
        if let Some(pid) = peer {
            if pid != winner.id && seen.insert(pid.clone()) {
                out.push(pid);
            }
        }
    }
    Ok(out)
}

fn retire_and_link_losers(
    storage: &Storage,
    canonical_id: &str,
    losers: &mut [MemoryRecord],
    parsed_evidence: &[revision::ParsedEvidenceRef],
    now_iso: &str,
) -> Result<Vec<String>> {
    let mut retired = Vec::with_capacity(losers.len());
    for rec in losers.iter_mut() {
        if rec.id == canonical_id {
            continue;
        }
        rec.status = "outdated".to_string();
        rec.contradiction_refs.clear();
        rec.last_verified_at = Some(now_iso.to_string());
        storage.insert_memory(rec)?;
        storage.add_link(&revision::build_supersedes_link(canonical_id, &rec.id))?;
        retired.push(rec.id.clone());
    }
    for ev in parsed_evidence {
        if let Some((ref target_type, ref target_id)) = ev.link_target {
            storage.add_link(&revision::build_evidence_link(
                canonical_id,
                target_type,
                target_id,
            ))?;
        }
    }
    Ok(retired)
}

fn attach_new_conflicts(
    storage: &Storage,
    matched: &[MemoryRecord],
    new_id: &str,
    now_iso: &str,
) -> Result<()> {
    for cand in matched {
        let mut updated = cand.clone();
        if !updated.contradiction_refs.iter().any(|r| r == new_id) {
            updated.contradiction_refs.push(new_id.to_string());
        }
        updated.last_verified_at = Some(now_iso.to_string());
        storage.insert_memory(&updated)?;
    }
    Ok(())
}
