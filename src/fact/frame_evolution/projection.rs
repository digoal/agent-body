use std::collections::HashSet;

use anyhow::Result;

use crate::fact::knowledge_terms::{tokenize_terms, AliasCanonicalizer};
use crate::storage::models::{
    FactFrameRecord, FactFrameRoleRecord, FrameQueryFilter, MemoryRecord,
};
use crate::storage::spi::StorageProvider;

use super::{ingest_fact_frame, IngestFrameOutcome};

pub(super) fn extract_verbatim_span(content: &str) -> Option<String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first_line = trimmed
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(trimmed);
    let span: String = first_line.chars().take(160).collect();
    if span.is_empty() {
        None
    } else {
        Some(span)
    }
}

fn has_sensitive_tag(tags: &[String]) -> bool {
    tags.iter().any(|t| {
        matches!(
            t.trim().to_ascii_lowercase().as_str(),
            "vault" | "secret" | "private" | "sensitive" | "credential" | "knowledge_vault"
        )
    })
}

fn extract_port_literal(content: &str) -> Option<u16> {
    let lower = content.to_ascii_lowercase();
    let has_port_hint = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| matches!(w, "port" | "ports" | "listen" | "listens" | "listening"))
        || content.contains("端口")
        || content.contains("监听");
    if !has_port_hint {
        return None;
    }
    for word in lower.split(|c: char| !c.is_ascii_digit()) {
        if word.len() >= 2 && word.len() <= 5 {
            if let Ok(p) = word.parse::<u16>() {
                if p > 0 {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// 零 LLM 确定性记忆→N元超图投影（在记忆主表落盘后 Fail-Soft 执行）
pub fn project_memory_to_frames(
    provider: &dyn StorageProvider,
    record: &MemoryRecord,
    superseded_memory_id: Option<&str>,
) -> Result<Vec<String>> {
    let now_iso = chrono::Utc::now().to_rfc3339();
    let aliases = AliasCanonicalizer::default();
    let tokens = tokenize_terms(&record.content, &aliases);

    let indexable = !has_sensitive_tag(&record.tags);
    let mem_type = record.memory_type.trim().to_ascii_lowercase();
    let frame_kind = match mem_type.as_str() {
        "skill" | "procedure" | "runbook" => "procedural",
        "task" | "episode" | "event" | "incident" | "session" => "episodic",
        _ => "semantic",
    };

    let mut roles: Vec<FactFrameRoleRecord> = Vec::new();
    let mut seen_entities: HashSet<String> = HashSet::new();

    if let Ok(nodes) = provider.list_all_fact_nodes(2000) {
        let content_lower = record.content.to_ascii_lowercase();
        for node in nodes {
            let name_l = node.name.to_ascii_lowercase();
            let label_l = node.label.to_ascii_lowercase();
            let hit = (!name_l.is_empty() && content_lower.contains(&name_l))
                || (!label_l.is_empty() && content_lower.contains(&label_l))
                || tokens
                    .iter()
                    .any(|t| t == &name_l || t == &node.id.to_ascii_lowercase());
            if hit && seen_entities.insert(node.id.clone()) {
                let rname = if roles.is_empty() {
                    "subject"
                } else {
                    "context"
                };
                roles.push(FactFrameRoleRecord {
                    role_name: rname.to_string(),
                    entity_id: node.id,
                    role_seq: roles.len() as i32,
                });
                if roles.len() >= 6 {
                    break;
                }
            }
        }
    }

    for tag in &record.tags {
        let clean = tag.trim().to_ascii_lowercase();
        if clean.is_empty()
            || clean.starts_with("rev:")
            || clean.starts_with("supersedes:")
            || clean.starts_with("evidence:")
        {
            continue;
        }
        if seen_entities.insert(clean.clone()) {
            let rname = if roles.is_empty() { "subject" } else { "tag" };
            roles.push(FactFrameRoleRecord {
                role_name: rname.to_string(),
                entity_id: clean,
                role_seq: roles.len() as i32,
            });
            if roles.len() >= 6 {
                break;
            }
        }
    }

    if roles.is_empty() {
        for tok in tokens.iter().take(3) {
            if seen_entities.insert(tok.clone()) {
                let rname = if roles.is_empty() { "subject" } else { "term" };
                roles.push(FactFrameRoleRecord {
                    role_name: rname.to_string(),
                    entity_id: tok.clone(),
                    role_seq: roles.len() as i32,
                });
            }
        }
    }

    if roles.is_empty() {
        return Ok(Vec::new());
    }

    let mut predicate = format!(
        "memory_{}",
        if mem_type.is_empty() {
            "fact"
        } else {
            &mem_type
        }
    );
    let mut literals = serde_json::json!({
        "memory_type": record.memory_type,
        "confidence": record.confidence,
    });

    if let Some(port) = extract_port_literal(&record.content) {
        predicate = "listens_on_port".to_string();
        let port_entity = format!("port:{}", port);
        if seen_entities.insert(port_entity.clone()) {
            roles.push(FactFrameRoleRecord {
                role_name: "port".to_string(),
                entity_id: port_entity,
                role_seq: roles.len() as i32,
            });
        }
        literals = serde_json::json!({
            "memory_type": record.memory_type,
            "port": port,
        });
    }

    let span = if frame_kind == "procedural" {
        extract_verbatim_span(&record.content)
    } else {
        record.summary.clone()
    };

    let frame = FactFrameRecord {
        frame_id: String::new(),
        frame_kind: frame_kind.to_string(),
        predicate,
        identity_key: String::new(),
        roles,
        literals,
        source_memory_id: record.id.clone(),
        source_memory_ids: vec![record.id.clone()],
        source_span: span,
        evidence_count: 1,
        status: "active".to_string(),
        valid_from: Some(now_iso.clone()),
        valid_until: None,
        superseded_by: None,
        confidence: record.confidence.max(0.5),
        salience_weight: (0.7 + record.weight * 0.6).clamp(0.5, 1.5),
        hit_count: 0,
        miss_count: 0,
        indexable,
        created_at: None,
        updated_at: None,
    };

    let outcome = ingest_fact_frame(provider, frame)?;
    let mut emitted = Vec::new();
    let new_fid = match outcome {
        IngestFrameOutcome::Inserted(fid)
        | IngestFrameOutcome::Merged { frame_id: fid, .. }
        | IngestFrameOutcome::Quarantined { frame_id: fid, .. }
        | IngestFrameOutcome::NonIndexable(fid) => fid,
    };
    emitted.push(new_fid.clone());

    if let Some(old_mem_id) = superseded_memory_id {
        let old_frames = provider.query_fact_frames(&FrameQueryFilter {
            source_memory_id: Some(old_mem_id.to_string()),
            status: Some("active".to_string()),
            limit: 64,
            ..Default::default()
        })?;
        for old_f in old_frames {
            if old_f.frame_id != new_fid {
                let _sup =
                    provider.supersede_fact_frame(&old_f.frame_id, &new_fid, &now_iso)?;
            }
        }
    }

    Ok(emitted)
}
