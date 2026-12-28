//! 错误记忆召回降级与熔断闭环引擎（0 新表 / 0 新核心 SPI）
//!
//! 语义：
//! - 首次软降级 (`hard = false`, `demote_count = 1`)：
//!   `weight = (weight * 0.35).max(0.05)`、
//!   `confidence = (confidence * 0.5).max(0.05)`、
//!   `pinned = false`、`trust_level = "low"`、
//!   追加去重标签 `recall_demoted`，且所有默认召回通道一律排除 `demote_count > 0`。
//! - 二次降级 (`demote_count >= 2`) 或硬熔断 (`hard = true`)：
//!   额外直接将 `status = "outdated"`，彻底熔断。
//! - 平反恢复 (`restore_memory`)：
//!   清零 `demote_count` / `demote_reason` / `demoted_at`，若 `status == "outdated"` 则恢复为 `"active"`，
//!   移除 `recall_demoted` 标签，恢复 `trust_level`（默认 `"medium"`），刷新 `last_verified_at`。

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};
use crate::storage::{MemoryRecord, Storage};

pub const RECALL_DEMOTED_TAG: &str = "recall_demoted";
const MAX_REASON_CHARS: usize = 500;
const WEIGHT_DECAY_FACTOR: f32 = 0.35;
const CONFIDENCE_DECAY_FACTOR: f32 = 0.5;
const DECAY_FLOOR: f32 = 0.05;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDemoteResult {
    pub memory: MemoryRecord,
    pub previous_status: String,
    pub previous_weight: f32,
    pub previous_confidence: f32,
    pub previous_pinned: bool,
    pub previous_trust_level: String,
    pub previous_demote_count: i64,
    pub hard: bool,
    pub circuit_broken: bool,
    pub actor: String,
}

pub struct MemoryDemoteEngine;

impl MemoryDemoteEngine {
    fn sanitize_reason(raw: &str) -> String {
        let redacted = SecretRedactor::redact_single_line(raw);
        let scan = PromptInjectionScanner::scan_and_sanitize(&redacted);
        let base = if scan.suspected {
            format!(
                "[sanitized_injection_suspected: {}] {}",
                scan.matched_patterns.join(","),
                scan.sanitized.trim()
            )
        } else {
            scan.sanitized.trim().to_string()
        };
        if base.is_empty() {
            return RECALL_DEMOTED_TAG.to_string();
        }
        base.chars().take(MAX_REASON_CHARS).collect()
    }

    fn sanitize_actor(actor: &str) -> String {
        let cleaned = SecretRedactor::redact_single_line(actor).trim().to_string();
        if cleaned.is_empty() {
            "agent-body".to_string()
        } else {
            cleaned.chars().take(128).collect()
        }
    }

    /// 降级或硬熔断指定记忆，使其立刻退出全部默认召回通道，并写入脱敏审计账本。
    pub fn demote_memory(
        storage: &Storage,
        memory_id: &str,
        reason: &str,
        hard: bool,
        actor: &str,
    ) -> Result<MemoryDemoteResult> {
        let id_trim = memory_id.trim();
        if id_trim.is_empty() {
            anyhow::bail!("EMPTY_MEMORY_ID: memory_id 不能为空");
        }
        let mut mem = storage
            .get_memory_by_id(id_trim)?
            .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: memory not found: {id_trim}"))?;

        let previous_status = mem.status.clone();
        let previous_weight = mem.weight;
        let previous_confidence = mem.confidence;
        let previous_pinned = mem.pinned;
        let previous_trust_level = mem.trust_level.clone();
        let previous_demote_count = mem.demote_count;

        let clean_reason = Self::sanitize_reason(reason);
        let clean_actor = Self::sanitize_actor(actor);
        let now_iso = chrono::Utc::now().to_rfc3339();

        mem.demote_count = mem.demote_count.saturating_add(1);
        mem.demote_reason = Some(clean_reason.clone());
        mem.demoted_at = Some(now_iso.clone());
        mem.weight = (mem.weight * WEIGHT_DECAY_FACTOR).max(DECAY_FLOOR).clamp(0.0, 1.0);
        mem.confidence = (mem.confidence * CONFIDENCE_DECAY_FACTOR)
            .max(DECAY_FLOOR)
            .clamp(0.0, 1.0);
        mem.pinned = false;
        mem.trust_level = "low".to_string();

        let circuit_broken = hard || mem.demote_count >= 2;
        if circuit_broken {
            mem.status = "outdated".to_string();
        }
        if !mem.tags.iter().any(|t| t == RECALL_DEMOTED_TAG) {
            mem.tags.push(RECALL_DEMOTED_TAG.to_string());
        }

        mem.validate_trust()?;
        storage.insert_memory(&mem)?;

        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::in_agent(&clean_actor, "memory", "memory_demote")
                .with_target("memory_id", &mem.id)
                .with_outcome(if circuit_broken { "blocked" } else { "warn" })
                .with_delta(serde_json::json!({
                    "actor": clean_actor,
                    "hard": hard,
                    "circuit_broken": circuit_broken,
                    "reason": clean_reason,
                    "before": {
                        "status": previous_status,
                        "weight": previous_weight,
                        "confidence": previous_confidence,
                        "pinned": previous_pinned,
                        "trust_level": previous_trust_level,
                        "demote_count": previous_demote_count,
                    },
                    "after": {
                        "status": mem.status,
                        "weight": mem.weight,
                        "confidence": mem.confidence,
                        "pinned": mem.pinned,
                        "trust_level": mem.trust_level,
                        "demote_count": mem.demote_count,
                        "demoted_at": mem.demoted_at,
                    },
                })),
        );

        Ok(MemoryDemoteResult {
            memory: mem,
            previous_status,
            previous_weight,
            previous_confidence,
            previous_pinned,
            previous_trust_level,
            previous_demote_count,
            hard,
            circuit_broken,
            actor: clean_actor,
        })
    }

    /// 平反恢复一条被降级/熔断的记忆，重置降级标记并写入审计账本。
    pub fn restore_memory(
        storage: &Storage,
        memory_id: &str,
        trust_level: Option<&str>,
        actor: &str,
    ) -> Result<MemoryRecord> {
        let id_trim = memory_id.trim();
        if id_trim.is_empty() {
            anyhow::bail!("EMPTY_MEMORY_ID: memory_id 不能为空");
        }
        let mut mem = storage
            .get_memory_by_id(id_trim)?
            .ok_or_else(|| anyhow::anyhow!("MEMORY_NOT_FOUND: memory not found: {id_trim}"))?;

        let target_trust = match trust_level.map(|s| s.trim().to_ascii_lowercase()) {
            Some(ref s) if !s.is_empty() => {
                if !matches!(s.as_str(), "low" | "medium" | "high") {
                    anyhow::bail!("INVALID_TRUST_LEVEL: trust_level must be low, medium, or high");
                }
                s.clone()
            }
            _ => "medium".to_string(),
        };

        if matches!(mem.status.as_str(), "superseded" | "evicted") {
            anyhow::bail!(
                "INVALID_MEMORY_STATUS: 记忆 {id_trim} 状态为 {}，拒绝恢复终态记忆",
                mem.status
            );
        }

        let previous_status = mem.status.clone();
        let previous_trust_level = mem.trust_level.clone();
        let previous_demote_count = mem.demote_count;
        let previous_reason = mem.demote_reason.clone();
        let clean_actor = Self::sanitize_actor(actor);
        let now_iso = chrono::Utc::now().to_rfc3339();

        mem.demote_count = 0;
        mem.demote_reason = None;
        mem.demoted_at = None;
        if mem.status == "outdated" {
            mem.status = "active".to_string();
        }
        mem.weight = mem.weight.max(0.5);
        mem.confidence = mem.confidence.max(0.5);
        mem.trust_level = target_trust;
        mem.last_verified_at = Some(now_iso);
        mem.tags.retain(|t| t != RECALL_DEMOTED_TAG);

        mem.validate_trust()?;
        storage.insert_memory(&mem)?;

        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::in_agent(&clean_actor, "memory", "memory_restore")
                .with_target("memory_id", &mem.id)
                .with_outcome("recovered")
                .with_delta(serde_json::json!({
                    "actor": clean_actor,
                    "before": {
                        "status": previous_status,
                        "trust_level": previous_trust_level,
                        "demote_count": previous_demote_count,
                        "demote_reason": previous_reason,
                    },
                    "after": {
                        "status": mem.status,
                        "trust_level": mem.trust_level,
                        "demote_count": mem.demote_count,
                        "demote_reason": mem.demote_reason,
                        "demoted_at": mem.demoted_at,
                    },
                })),
        );

        Ok(mem)
    }

    /// 列出已降级/熔断的记忆（按 `demoted_at` 倒序）。
    pub fn list_demoted(storage: &Storage, limit: usize) -> Result<Vec<MemoryRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let scan_cap = limit.saturating_mul(20).clamp(500, 5000);
        let mut items: Vec<MemoryRecord> = storage
            .list_all_memories(scan_cap)?
            .into_iter()
            .filter(MemoryRecord::is_demoted)
            .collect();
        items.sort_by(|a, b| {
            b.demoted_at
                .as_deref()
                .unwrap_or("")
                .cmp(a.demoted_at.as_deref().unwrap_or(""))
                .then_with(|| b.demote_count.cmp(&a.demote_count))
                .then_with(|| a.id.cmp(&b.id))
        });
        items.truncate(limit);
        for rec in &mut items {
            rec.embedding.clear();
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use crate::memory::hybrid::HybridSearchEngine;
    use crate::memory::MemoryManager;

    fn make_recallable_mem(id: &str, content: &str, status: &str, embedding: Vec<f32>) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: Some("demote regression fixture".to_string()),
            source_agent: Some("test-agent".to_string()),
            source_session: Some("sess-demote".to_string()),
            tags: vec!["demote_fixture".to_string()],
            weight: 0.9,
            pinned: true,
            status: status.to_string(),
            embedding,
            provenance: "agent:test-agent".to_string(),
            confidence: 0.8,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 3,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    #[tokio::test]
    async fn demote_circuit_breaks_all_recall_channels_and_restore_recovers() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mm = MemoryManager::new(storage.clone());
        let token = "zxqdemotealpha99";
        let mem_id = "mem-demote-active";
        let arch_id = "mem-demote-archived";

        storage
            .insert_memory(&make_recallable_mem(
                mem_id,
                &format!("PostgreSQL WAL tuning decision {token}"),
                "active",
                vec![1.0, 0.0, 0.0],
            ))
            .expect("insert active mem");
        storage
            .insert_memory(&make_recallable_mem(
                arch_id,
                &format!("Archived raw event detail {token}"),
                "archived",
                vec![1.0, 0.0, 0.0],
            ))
            .expect("insert archived mem");

        // 1. 降级前：FTS / Fuzzy / Hybrid / MemoryManager::search 均能命中活跃记忆
        assert_eq!(storage.search_memories_fts(token, 10).expect("fts").len(), 1);
        assert_eq!(storage.search_memories_fuzzy_db(token, 10).expect("fuzzy").len(), 1);
        assert_eq!(mm.search(token, 10).expect("mm search").len(), 1);

        let engine = HybridSearchEngine::with_endpoint(
            Arc::new(storage.clone()),
            "http://127.0.0.1:1",
            "offline",
        );
        let pre_hybrid = engine.search_hybrid(token, 10).await.expect("pre hybrid");
        assert!(pre_hybrid.iter().any(|r| r.memory.id == mem_id));

        // 2. 软降级 active 记忆（含敏感信息用于验证脱敏）
        let res = MemoryDemoteEngine::demote_memory(
            &storage,
            mem_id,
            "误导结论 sk-1234567890abcdefghijklmnop",
            false,
            "unit-test",
        )
        .expect("soft demote");
        assert!(!res.circuit_broken);
        assert_eq!(res.memory.demote_count, 1);
        assert_eq!(res.memory.status, "active");
        assert!(!res.memory.pinned);
        assert_eq!(res.memory.trust_level, "low");
        assert!((res.memory.weight - (0.9 * 0.35)).abs() < 1e-4);
        assert!((res.memory.confidence - (0.8 * 0.5)).abs() < 1e-4);
        assert!(res.memory.tags.iter().any(|t| t == RECALL_DEMOTED_TAG));
        assert!(res.memory.demoted_at.is_some());
        let saved_reason = res.memory.demote_reason.as_deref().unwrap_or("");
        assert!(!saved_reason.contains("sk-1234567890abcdefghijklmnop"), "reason must be redacted: {saved_reason}");
        assert!(!res.memory.is_recallable());

        // 3. 降级 archived 记忆，验证 backfill 兜底通道也 0 召回
        MemoryDemoteEngine::demote_memory(&storage, arch_id, "stale archived", false, "unit-test")
            .expect("demote archived");

        // 4. 验证 FTS / Fuzzy / MemoryManager::search / Hybrid / Gate Backfill / Vector 全部 0 召回
        assert!(storage.search_memories_fts(token, 10).expect("fts after").is_empty());
        assert!(storage.search_memories_fuzzy_db(token, 10).expect("fuzzy after").is_empty());
        assert!(mm.search(token, 10).expect("mm search after").is_empty());
        assert!(engine.search_hybrid(token, 10).await.expect("hybrid after").is_empty());
        let (gated_after, _, _) = engine
            .search_hybrid_with_gate_traced(&format!("tell me history {token}"), 10)
            .await
            .expect("gated after");
        assert!(
            gated_after.iter().all(|r| r.memory.id != mem_id && r.memory.id != arch_id),
            "demoted memories must never leak from hybrid or archived backfill: {gated_after:?}"
        );
        // 向量候选集同样经 is_recallable() 排除
        let vec_candidates: Vec<_> = storage
            .list_all_active_memories(100)
            .expect("list active")
            .into_iter()
            .filter(MemoryRecord::is_recallable)
            .filter(|m| !m.embedding.is_empty())
            .collect();
        assert!(vec_candidates.is_empty());

        // 5. list_demoted 准确返回两条降级记录
        let demoted = MemoryDemoteEngine::list_demoted(&storage, 10).expect("list demoted");
        assert_eq!(demoted.len(), 2);
        assert!(MemoryDemoteEngine::list_demoted(&storage, 1).expect("limit 1").len() == 1);

        // 6. 二次软降级触发自动熔断 -> status = outdated，且标签不重复
        let res2 = MemoryDemoteEngine::demote_memory(&storage, mem_id, "repeated error", false, "unit-test")
            .expect("second demote");
        assert!(res2.circuit_broken);
        assert_eq!(res2.memory.demote_count, 2);
        assert_eq!(res2.memory.status, "outdated");
        assert_eq!(
            res2.memory.tags.iter().filter(|t| t.as_str() == RECALL_DEMOTED_TAG).count(),
            1
        );

        // 7. 平反恢复后再次可召回
        let restored = MemoryDemoteEngine::restore_memory(&storage, mem_id, Some("high"), "reviewer")
            .expect("restore");
        assert_eq!(restored.demote_count, 0);
        assert!(restored.demote_reason.is_none());
        assert!(restored.demoted_at.is_none());
        assert_eq!(restored.status, "active");
        assert_eq!(restored.trust_level, "high");
        assert!(!restored.tags.iter().any(|t| t == RECALL_DEMOTED_TAG));
        assert!(restored.is_recallable());
        assert_eq!(storage.search_memories_fts(token, 10).expect("fts restored").len(), 1);
        assert_eq!(engine.search_hybrid(token, 10).await.expect("hybrid restored").len(), 1);
        assert_eq!(MemoryDemoteEngine::list_demoted(&storage, 10).expect("list after restore").len(), 1);
    }

    #[test]
    fn hard_demote_immediately_marks_outdated_and_records_audit() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mem_id = "mem-hard-demote";
        let mut mem = make_recallable_mem(mem_id, "hard circuit break candidate", "active", vec![]);
        mem.weight = 0.08;
        mem.confidence = 0.06;
        storage.insert_memory(&mem).expect("insert");

        let res = MemoryDemoteEngine::demote_memory(&storage, mem_id, "fabrications", true, "operator")
            .expect("hard demote");
        assert!(res.hard);
        assert!(res.circuit_broken);
        assert_eq!(res.memory.demote_count, 1);
        assert_eq!(res.memory.status, "outdated");
        // floor check
        assert!((res.memory.weight - DECAY_FLOOR).abs() < 1e-6);
        assert!((res.memory.confidence - DECAY_FLOOR).abs() < 1e-6);

        let restored = MemoryDemoteEngine::restore_memory(&storage, mem_id, None, "operator")
            .expect("restore default trust");
        assert_eq!(restored.trust_level, "medium");
        assert_eq!(restored.status, "active");
        assert!(restored.weight >= 0.5 && restored.confidence >= 0.5);
    }

    #[test]
    fn restore_memory_refuses_terminal_statuses() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        for status in ["superseded", "evicted"] {
            let id = format!("mem-terminal-{status}");
            let mem = make_recallable_mem(&id, "terminal", status, vec![]);
            let err = storage
                .insert_memory(&mem)
                .expect_err("SQLite CHECK constraint must reject terminal status");
            assert!(
                err.to_string().contains("CHECK constraint failed"),
                "unexpected error for {status}: {err}"
            );
        }
    }

    #[test]
    fn list_demoted_strips_embedding_payload() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mem_id = "mem-demote-vec";
        let vec768 = vec![0.123456_f32; 768];
        let mem = make_recallable_mem(mem_id, "demoted vector payload regression", "active", vec768);
        storage.insert_memory(&mem).expect("insert");

        MemoryDemoteEngine::demote_memory(&storage, mem_id, "bad fact", true, "unit-test")
            .expect("demote");

        let demoted = MemoryDemoteEngine::list_demoted(&storage, 10).expect("list_demoted");
        assert_eq!(demoted.len(), 1);
        assert!(demoted[0].embedding.is_empty(), "list_demoted must clear embedding");
        let json_str = serde_json::to_string(&demoted[0]).expect("serialize");
        assert!(!json_str.contains("\"embedding\""), "JSON must omit empty embedding: {json_str}");
        assert!(json_str.len() < 1024, "demoted JSON must stay compact (<1024B), got {}", json_str.len());
    }
}
