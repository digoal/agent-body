use serde::{Deserialize, Serialize};
use anyhow::Result;
use crate::storage::Storage;
use crate::storage::models::MemoryRecord;

pub use ext_mem_pg_tx::{
    SalienceBreakdown, SalienceInput, SalienceScore, SalienceScorer, SalienceTier,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryConflictIssue {
    pub memory_id_a: String,
    pub content_a: String,
    pub memory_id_b: String,
    pub content_b: String,
    pub conflict_reason: String,
    pub suggested_resolution: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDecayCandidate {
    pub memory_id: String,
    pub content: String,
    pub current_weight: f32,
    pub decayed_weight: f32,
    pub access_count: i64,
    pub recommendation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryAuditReport {
    pub total_memories: usize,
    pub active_memories: usize,
    pub decayed_count: usize,
    pub conflict_count: usize,
    pub conflicts: Vec<MemoryConflictIssue>,
    pub decay_candidates: Vec<MemoryDecayCandidate>,
}

pub struct MemoryLifecycleManager<'a> {
    storage: &'a Storage,
}

impl<'a> MemoryLifecycleManager<'a> {
    pub fn new(storage: &'a Storage) -> Self {
        Self { storage }
    }

    /// 全面体检长期记忆健康度（检测潜在认知矛盾与衰减淘汰候选）
    pub fn audit_memories(&self) -> Result<MemoryAuditReport> {
        let memories = self.storage.list_all_memories(1000)?;
        let total_memories = memories.len();
        let active_memories = memories.iter().filter(|m| m.status == "active").count();

        let mut conflicts = Vec::new();
        let mut decay_candidates = Vec::new();

        // 1. 冲突矛盾检测 (双重循环配对分析，对仍可召回的活跃冲突对回写隔离标记)
        let active_list: Vec<&MemoryRecord> = memories.iter().filter(|m| m.status == "active").collect();
        let active_map: std::collections::HashMap<&str, &MemoryRecord> =
            active_list.iter().map(|m| (m.id.as_str(), *m)).collect();
        let mut quarantine_links: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        for i in 0..active_list.len() {
            for j in (i + 1)..active_list.len() {
                let m1 = active_list[i];
                let m2 = active_list[j];

                if crate::memory::contradiction::are_coexisting_pair(
                    &m1.id, &m1.tags, &m2.id, &m2.tags,
                ) {
                    continue;
                }
                if let Some(reason) = Self::detect_contradiction(&m1.content, &m2.content).filter(
                    |r| {
                        !crate::memory::contradiction::should_skip_disjoint_fact_key_polarity(
                            &m1.tags, &m2.tags, r,
                        )
                    },
                ) {
                    if m1.is_recallable() && m2.is_recallable() {
                        quarantine_links
                            .entry(m1.id.clone())
                            .or_default()
                            .push(m2.id.clone());
                        quarantine_links
                            .entry(m2.id.clone())
                            .or_default()
                            .push(m1.id.clone());
                    }
                    conflicts.push(MemoryConflictIssue {
                        memory_id_a: m1.id.clone(),
                        content_a: m1.content.clone(),
                        memory_id_b: m2.id.clone(),
                        content_b: m2.content.clone(),
                        conflict_reason: reason,
                        suggested_resolution: "建议将较旧或已被覆盖的条目标记为 'outdated'，保留最新有效决策".to_string(),
                    });
                }
            }
        }

        // 1b. 合并隔离新增与陈旧/已解除 contradiction_refs 自动对账清理（避免快照互相覆盖）
        let mut target_ids: std::collections::BTreeSet<&str> = active_list
            .iter()
            .filter(|m| !m.contradiction_refs.is_empty())
            .map(|m| m.id.as_str())
            .collect();
        for mem_id in quarantine_links.keys() {
            target_ids.insert(mem_id.as_str());
        }

        if !target_ids.is_empty() {
            let now_iso = chrono::Utc::now().to_rfc3339();
            let mut quarantined_ids = Vec::new();
            let mut reconciled_ids = Vec::new();
            let compute_refs = |id: &str,
                                content: &str,
                                tags: &[String],
                                current: &[String],
                                fresh: Option<&Vec<String>>| {
                let mut next_refs: Vec<String> = Vec::new();
                let mut removed = false;
                let mut added = false;
                for r in current {
                    let still_conflicting = active_map
                        .get(r.as_str())
                        .and_then(|peer| {
                            if crate::memory::contradiction::are_coexisting_pair(
                                id, tags, &peer.id, &peer.tags,
                            ) {
                                return None;
                            }
                            Self::detect_contradiction(content, &peer.content).filter(|reason| {
                                !crate::memory::contradiction::should_skip_disjoint_fact_key_polarity(
                                    tags,
                                    &peer.tags,
                                    reason,
                                )
                            })
                        })
                        .is_some();
                    if still_conflicting {
                        if !next_refs.iter().any(|x| x == r) {
                            next_refs.push(r.clone());
                        }
                    } else {
                        removed = true;
                    }
                }
                if let Some(peer_ids) = fresh {
                    for peer_id in peer_ids {
                        if !next_refs.iter().any(|x| x == peer_id) {
                            next_refs.push(peer_id.clone());
                            added = true;
                        }
                    }
                }
                (next_refs, removed, added)
            };

            for mem_id in target_ids {
                let Some(snapshot) = active_map.get(mem_id) else {
                    continue;
                };
                let fresh_peers = quarantine_links.get(mem_id);
                let (_, snap_removed, snap_added) = compute_refs(
                    &snapshot.id,
                    &snapshot.content,
                    &snapshot.tags,
                    &snapshot.contradiction_refs,
                    fresh_peers,
                );
                if !snap_removed && !snap_added {
                    continue;
                }
                if let Some(mut rec) = self.storage.get_memory_by_id(mem_id)? {
                    let (next_refs, removed, added) = compute_refs(
                        &rec.id,
                        &rec.content,
                        &rec.tags,
                        &rec.contradiction_refs,
                        fresh_peers,
                    );
                    if removed || added {
                        rec.contradiction_refs = next_refs;
                        // MemoryRecord::validate_trust() only allows "low" | "medium" | "high".
                        // If a legacy row carried "conflicting", restore it to "medium" once cleared.
                        if rec.contradiction_refs.is_empty() && rec.trust_level == "conflicting" {
                            rec.trust_level = "medium".to_string();
                        }
                        rec.last_verified_at = Some(now_iso.clone());
                        self.storage.insert_memory(&rec)?;
                        if added {
                            quarantined_ids.push(mem_id.to_string());
                        }
                        if removed {
                            reconciled_ids.push(mem_id.to_string());
                        }
                    }
                }
            }
            if !quarantined_ids.is_empty() {
                let event = crate::audit::AuditEventInput::in_agent(
                    "memory_contradiction",
                    "memory",
                    "memory.contradiction.quarantine",
                )
                .with_outcome("warn")
                .with_delta(serde_json::json!({
                    "phase": "audit",
                    "quarantined_ids": quarantined_ids,
                }));
                crate::audit::AuditLogger::record_best_effort(self.storage, event);
            }
            if !reconciled_ids.is_empty() {
                let event = crate::audit::AuditEventInput::in_agent(
                    "memory_contradiction",
                    "memory",
                    "memory.contradiction.reconciled",
                )
                .with_outcome("success")
                .with_delta(serde_json::json!({
                    "phase": "audit",
                    "reconciled_ids": reconciled_ids,
                }));
                crate::audit::AuditLogger::record_best_effort(self.storage, event);
            }
        }

        // 2. 衰减候选分析 (非 pinned 且低权重的记忆，高频召回给予对数热度保留加成)
        for m in &active_list {
            if m.pinned {
                continue;
            }
            let heat = 1.0 + ((m.access_count.max(0) as f32).ln_1p() * 0.08).min(0.30);
            let decayed_weight = (m.weight * 0.85 * heat).clamp(0.0, 1.0); // 周期性温和衰减 + 热度护航
            if decayed_weight < 0.35 {
                decay_candidates.push(MemoryDecayCandidate {
                    memory_id: m.id.clone(),
                    content: m.content.clone(),
                    current_weight: m.weight,
                    decayed_weight,
                    access_count: m.access_count,
                    recommendation: "记忆热度过低且未被常驻固定，建议归档以净化上下文".to_string(),
                });
            }
        }

        let conflict_count = conflicts.len();
        let decayed_count = decay_candidates.len();
        let report = MemoryAuditReport {
            total_memories,
            active_memories,
            decayed_count,
            conflict_count,
            conflicts,
            decay_candidates,
        };

        crate::audit::AuditLogger::record_best_effort(
            self.storage,
            crate::audit::AuditEventInput::out_of_agent(
                "daemon_scheduler",
                "memory_lifecycle",
                "memory_audit",
                "audit_memories",
            )
            .with_target("table", "memories")
            .with_outcome(if conflict_count > 0 { "warn" } else { "success" })
            .with_delta(serde_json::json!({
                "total_memories": total_memories,
                "active_memories": active_memories,
                "conflict_count": conflict_count,
                "decayed_count": decayed_count,
            })),
        );

        Ok(report)
    }

    /// 检测两段文本是否包含语义对立或相互矛盾的断言
    pub fn detect_contradiction(text1: &str, text2: &str) -> Option<String> {
        crate::memory::contradiction::detect_contradiction(text1, text2)
    }

    /// 归档某条过时冲突记忆
    pub fn archive_memory(&self, memory_id: &str) -> Result<()> {
        self.storage.update_memory_status(memory_id, "outdated")?;
        Ok(())
    }

    pub fn archive_expired(&self) -> Result<usize> {
        let archived = self.storage.archive_expired_memories()?;
        if archived > 0 {
            crate::audit::AuditLogger::record_best_effort(
                self.storage,
                crate::audit::AuditEventInput::out_of_agent(
                    "daemon_scheduler",
                    "memory_lifecycle",
                    "memory_retention",
                    "archive_expired",
                )
                .with_target("table", "memories")
                .with_outcome("success")
                .with_delta(serde_json::json!({ "archived_count": archived })),
            );
        }
        Ok(archived)
    }

    /// 对本地 SQLite 记忆条目计算 STC 突触显著性评分 (`SalienceScore`)
    pub fn score_memory_record(rec: &MemoryRecord, peers: &[&str]) -> SalienceScore {
        let novelty = if peers.is_empty() {
            0.80
        } else {
            SalienceScorer::compute_corpus_novelty(&rec.content, peers)
        };
        let is_auto = SalienceScorer::looks_like_auto_sync(&rec.id, &rec.content, &rec.tags);
        let tier = if rec.pinned || rec.memory_type == "decision" {
            "L1_EXPLICIT"
        } else if rec.tags.iter().any(|t| t == "architecture" || t == "verified") {
            "L2_STRUCTURAL"
        } else {
            "L3_SEMANTIC"
        };
        let real_age_hours = crate::memory::quality::elapsed_days_since_fresh(rec, chrono::Utc::now())
            .map(|d| d * 24.0)
            .unwrap_or(if is_auto { 48.0 } else { 4.0 });
        SalienceScorer::score(&SalienceInput {
            content: rec.content.clone(),
            memory_type: rec.memory_type.clone(),
            evidence_tier: tier.to_string(),
            cross_session_reuses: (if rec.pinned { 2u32 } else { 0u32 })
                .max(rec.access_count.clamp(0, 100) as u32),
            conflict_corrections: rec.contradiction_refs.len() as u32,
            novelty_ratio: novelty,
            age_hours: real_age_hours,
            is_auto_sync: is_auto,
            pinned: rec.pinned,
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_detect_contradiction() {
        let text1 = "禁止使用端口 8000 进行本地开发";
        let text2 = "允许使用端口 8000 启动测试服务";
        let res = MemoryLifecycleManager::detect_contradiction(text1, text2);
        assert!(res.is_some());
        assert!(res.unwrap().contains("禁止"));
    }

    #[test]
    fn test_audit_and_archive_memory() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("test_mem_life.db");
        let storage = Storage::open(&db_path)?;

        let mem1 = MemoryRecord {
            provenance: "unknown".to_string(),
            confidence: 0.0,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: "mem-01".to_string(),
            memory_type: "decision".to_string(),
            content: "废弃旧编译方式，禁止使用 debug 构建".to_string(),
            summary: None,
            source_agent: Some("agent_a".to_string()),
            source_session: None,
            tags: vec!["build".to_string()],
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };

        let mem2 = MemoryRecord {
            provenance: "unknown".to_string(),
            confidence: 0.0,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: "mem-02".to_string(),
            memory_type: "decision".to_string(),
            content: "推荐在本地调试时采用 debug 构建以获取完整栈追踪".to_string(),
            summary: None,
            source_agent: Some("agent_b".to_string()),
            source_session: None,
            tags: vec!["build".to_string()],
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };

        storage.insert_memory(&mem1)?;
        storage.insert_memory(&mem2)?;

        let mgr = MemoryLifecycleManager::new(&storage);
        let rep = mgr.audit_memories()?;

        assert_eq!(rep.conflict_count, 1);
        let c = &rep.conflicts[0];
        assert!(
            (c.memory_id_a == "mem-01" && c.memory_id_b == "mem-02")
                || (c.memory_id_a == "mem-02" && c.memory_id_b == "mem-01")
        );

        // 归档旧条目
        mgr.archive_memory("mem-01")?;

        // 再次审计，冲突已消除
        let rep2 = mgr.audit_memories()?;
        assert_eq!(rep2.conflict_count, 0);

        Ok(())
    }

    #[test]
    fn test_archive_expired_removes_only_expired_active_memories() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let make_memory = |id: &str, expires_at: Option<&str>, pinned: bool| MemoryRecord {
            provenance: "test:retention".to_string(),
            confidence: 0.8,
            trust_level: "high".to_string(),
            expires_at: expires_at.map(str::to_string),
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "note".to_string(),
            content: format!("{id} retention memory"),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["retention".to_string()],
            weight: 0.8,
            pinned,
            status: "active".to_string(),
            embedding: vec![],
        };
        storage.insert_memory(&make_memory("expired", Some("2000-01-01T00:00:00Z"), false))?;
        storage.insert_memory(&make_memory("expired-pinned", Some("2000-01-01T00:00:00Z"), true))?;
        storage.insert_memory(&make_memory("future", Some("2999-01-01T00:00:00Z"), false))?;

        let manager = MemoryLifecycleManager::new(&storage);
        assert_eq!(manager.archive_expired()?, 2);
        assert_eq!(manager.archive_expired()?, 0);

        let memories = storage.list_all_memories(10)?;
        assert_eq!(memories.iter().find(|m| m.id == "expired").unwrap().status, "archived");
        assert_eq!(memories.iter().find(|m| m.id == "expired-pinned").unwrap().status, "archived");
        assert_eq!(memories.iter().find(|m| m.id == "future").unwrap().status, "active");
        Ok(())
    }

    #[test]
    fn test_salience_scorer_separates_decisions_from_auto_sync_noise() {
        let decision = MemoryRecord {
            provenance: "unknown".to_string(),
            confidence: 0.0,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: "mem-dec-1".to_string(),
            memory_type: "decision".to_string(),
            content: "PostgreSQL pool_size 必须设为 8 且禁用跨推理 2PL 长锁".to_string(),
            summary: Some("核心架构决策".to_string()),
            source_agent: Some("architect".to_string()),
            source_session: None,
            tags: vec!["verified".to_string()],
            weight: 0.95,
            pinned: true,
            status: "active".to_string(),
            embedding: vec![],
        };
        let noise = MemoryRecord {
            provenance: "unknown".to_string(),
            confidence: 0.0,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: "auto_sync:123".to_string(),
            memory_type: "note".to_string(),
            content: "auto_sync: 产出文件 `/tmp/a.log` 摘要: routine check ok".to_string(),
            summary: None,
            source_agent: Some("hook".to_string()),
            source_session: None,
            tags: vec!["auto_sync".to_string()],
            weight: 0.4,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };
        let peers = [noise.content.as_str(), "auto_sync: routine check ok"];
        let d_score = MemoryLifecycleManager::score_memory_record(&decision, &peers);
        let n_score = MemoryLifecycleManager::score_memory_record(&noise, &[decision.content.as_str(), noise.content.as_str()]);
        assert_eq!(d_score.tier, SalienceTier::High);
        assert!(d_score.score >= 0.85, "decision score={}", d_score.score);
        assert_eq!(n_score.tier, SalienceTier::Low);
        assert!(n_score.score < 0.35, "noise score={}", n_score.score);
    }

    #[test]
    fn test_audit_memories_heat_retention_and_real_access_count() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("lifecycle_heat.db");
        let storage = Storage::open(&db_path).expect("open");

        let make_mem = |id: &str, content: &str, weight: f32, access_count: i64| MemoryRecord {
            id: id.to_string(),
            memory_type: "experience".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("tester".to_string()),
            source_session: None,
            tags: vec![],
            weight,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "test:lifecycle".to_string(),
            confidence: 0.7,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };

        // cold vs hot: both weight 0.36; cold decays below 0.35, hot is retained by heat boost
        storage
            .insert_memory(&make_mem("mem-cold", "cold memory entry", 0.36, 0))
            .expect("insert cold");
        storage
            .insert_memory(&make_mem("mem-hot", "hot memory entry", 0.36, 20))
            .expect("insert hot");
        // recalled low-weight entry: pure-read FTS plus explicit MemoryTouchStore increments access_count to 1
        storage
            .insert_memory(&make_mem("mem-recalled-low", "kaleidoscope unique recall token", 0.30, 0))
            .expect("insert recalled low");

        let recalled = storage
            .search_memories_fts("kaleidoscope", 5)
            .expect("fts recall");
        assert_eq!(recalled.len(), 1);
        assert_eq!(
            storage.touch_memories_accessed(&["mem-recalled-low"]).expect("touch recalled low"),
            1
        );

        let mgr = MemoryLifecycleManager::new(&storage);
        let report = mgr.audit_memories().expect("audit_memories");

        assert!(
            report.decay_candidates.iter().any(|c| c.memory_id == "mem-cold" && c.access_count == 0),
            "cold memory should enter decay candidates with access_count=0"
        );
        assert!(
            !report.decay_candidates.iter().any(|c| c.memory_id == "mem-hot"),
            "hot memory with access_count=20 should be retained"
        );
        let low_cand = report
            .decay_candidates
            .iter()
            .find(|c| c.memory_id == "mem-recalled-low")
            .expect("recalled low-weight memory still decays below 0.35");
        assert_eq!(low_cand.access_count, 1);

        let cold_note = make_mem("note-cold", "reuse signal verification", 0.5, 0);
        let hot_note = make_mem("note-hot", "reuse signal verification", 0.5, 10);
        let s_cold = MemoryLifecycleManager::score_memory_record(&cold_note, &[]);
        let s_hot = MemoryLifecycleManager::score_memory_record(&hot_note, &[]);
        assert!(
            s_hot.score > s_cold.score,
            "hot record score ({}) must exceed cold score ({})",
            s_hot.score,
            s_cold.score
        );
    }

    #[test]
    fn test_audit_memories_persists_quarantine_idempotently() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let make_recallable = |id: &str, content: &str| MemoryRecord {
            provenance: "agent:test".to_string(),
            confidence: 0.9,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["policy".to_string()],
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
        };

        // Insert directly via storage to simulate legacy/bulk-imported recallable records
        storage.insert_memory(&make_recallable("mem-legacy-a", "禁止使用端口 7001 暴露调试端点"))?;
        storage.insert_memory(&make_recallable("mem-legacy-b", "允许使用端口 7001 暴露调试端点"))?;

        let mgr = MemoryLifecycleManager::new(&storage);
        let report1 = mgr.audit_memories()?;
        assert_eq!(report1.conflict_count, 1);

        let a = storage.get_memory_by_id("mem-legacy-a")?.expect("a exists");
        let b = storage.get_memory_by_id("mem-legacy-b")?.expect("b exists");
        assert!(a.contradiction_refs.contains(&"mem-legacy-b".to_string()));
        assert!(b.contradiction_refs.contains(&"mem-legacy-a".to_string()));
        assert!(a.is_quarantined());
        assert!(b.is_quarantined());

        // Re-running audit is idempotent and does not break already quarantined state
        let report2 = mgr.audit_memories()?;
        assert_eq!(report2.conflict_count, 1);

        // Operator releases `mem-legacy-b`; subsequent audit must NOT re-quarantine it against quarantined `a`
        let mm = crate::memory::MemoryManager::new(storage.clone());
        let released = mm.update_trust("mem-legacy-b", "high", Some(Vec::new()))?;
        assert!(!released.is_quarantined());
        let _report3 = mgr.audit_memories()?;
        let b_after = storage.get_memory_by_id("mem-legacy-b")?.expect("b exists");
        assert!(!b_after.is_quarantined());
        Ok(())
    }

    #[test]
    fn test_audit_memories_reconciles_stale_contradiction_refs() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("reconcile_test.db");
        let storage = Storage::open(&db_path)?;
        let make_mem = |id: &str, content: &str, status: &str, refs: Vec<&str>| MemoryRecord {
            provenance: "agent:test".to_string(),
            confidence: 0.9,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: refs.into_iter().map(str::to_string).collect(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec![],
            weight: 0.9,
            pinned: false,
            status: status.to_string(),
            embedding: Vec::new(),
        };

        // 1. 对端已归档：stale ref 必须自动清除并解除隔离
        storage.insert_memory(&make_mem(
            "mem-keep-1",
            "api-gateway port=8080",
            "active",
            vec!["mem-archived-peer"],
        ))?;
        storage.insert_memory(&make_mem(
            "mem-archived-peer",
            "api-gateway port=9090",
            "outdated",
            vec![],
        ))?;

        // 2. 规则修正后不再冲突（Duration / [Error->Fix] / [sleep_summary:*]）：旧误报 ref 必须清除
        storage.insert_memory(&make_mem(
            "mem-fp-a",
            "[Error->Fix] cargo test failed Duration: 2m2s",
            "active",
            vec!["mem-fp-b", "mem-sleep-1"],
        ))?;
        storage.insert_memory(&make_mem(
            "mem-fp-b",
            "[Error->Fix] cargo test failed Duration: 1m2s",
            "active",
            vec!["mem-fp-a"],
        ))?;
        storage.insert_memory(&make_mem(
            "mem-sleep-1",
            "[sleep_summary:daily] 汇总日志 Duration: 3m0s",
            "active",
            vec!["mem-fp-a"],
        ))?;

        // 3. 遗留 trust_level == "conflicting" 的记录在 ref 清空后应恢复为合法信任级别 "medium"
        storage.insert_memory(&make_mem(
            "mem-legacy-conflicting",
            "service timeout=5s",
            "active",
            vec!["mem-missing-peer"],
        ))?;
        {
            let raw_conn = rusqlite::Connection::open(&db_path)?;
            raw_conn.execute(
                "UPDATE memories SET trust_level = 'conflicting' WHERE id = 'mem-legacy-conflicting'",
                [],
            )?;
        }

        let mgr = MemoryLifecycleManager::new(&storage);
        let report = mgr.audit_memories()?;
        assert_eq!(report.conflict_count, 0);

        let keep1 = storage.get_memory_by_id("mem-keep-1")?.expect("keep1");
        assert!(keep1.contradiction_refs.is_empty());
        assert!(!keep1.is_quarantined());

        for id in ["mem-fp-a", "mem-fp-b", "mem-sleep-1"] {
            let rec = storage.get_memory_by_id(id)?.expect("fp rec");
            assert!(rec.contradiction_refs.is_empty(), "{id} should clear stale refs");
            assert!(!rec.is_quarantined());
        }

        let healed = storage
            .get_memory_by_id("mem-legacy-conflicting")?
            .expect("legacy conflicting");
        assert!(healed.contradiction_refs.is_empty());
        assert_eq!(healed.trust_level, "medium");
        assert!(healed.validate_trust().is_ok());
        assert!(healed.is_trusted());

        let events = storage.query_audit_events(&crate::storage::models::AuditQueryFilter {
            action: Some("memory.contradiction.reconciled".to_string()),
            limit: 10,
            ..Default::default()
        })?;
        assert!(
            !events.is_empty(),
            "expected memory.contradiction.reconciled audit event"
        );
        Ok(())
    }

    #[test]
    fn test_audit_memories_skips_disjoint_fact_key_polarity_and_reconciles_stale_refs() -> Result<()>
    {
        let dir = tempdir()?;
        let db_path = dir.path().join("test_disjoint_fk_audit.db");
        let storage = Storage::open(&db_path)?;

        let make_rec = |id: &str, content: &str, fk: &str, stale_ref: &str| MemoryRecord {
            provenance: "user_explicit".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![stale_ref.to_string()],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "fact".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("tester".to_string()),
            source_session: None,
            tags: vec![format!("fact_key:{fk}")],
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };

        storage.insert_memory(&make_rec(
            "mem-fk-1",
            "生产环境数据库连接池已启用事务复用模式",
            "pool_mode",
            "mem-fk-2",
        ))?;
        storage.insert_memory(&make_rec(
            "mem-fk-2",
            "生产环境数据库慢查询审计日志未启用采样功能",
            "slow_audit",
            "mem-fk-1",
        ))?;

        let audit = MemoryLifecycleManager::new(&storage).audit_memories()?;
        assert!(audit.conflicts.is_empty(), "expected 0 conflicts: {:?}", audit.conflicts);

        let report = crate::memory::MemoryOverrideEngine::list_conflicts(&storage, 20, None)?;
        assert!(report.conflicts.is_empty(), "expected 0 report conflicts");
        assert!(report.quarantined.is_empty(), "expected 0 quarantined");

        let rec1 = storage.get_memory_by_id("mem-fk-1")?.expect("mem-fk-1");
        let rec2 = storage.get_memory_by_id("mem-fk-2")?.expect("mem-fk-2");
        assert!(rec1.contradiction_refs.is_empty(), "stale ref should be cleared on mem-fk-1");
        assert!(rec2.contradiction_refs.is_empty(), "stale ref should be cleared on mem-fk-2");
        Ok(())
    }

    #[test]
    fn test_coexist_with_tags_persist_and_skip_audit_quarantine() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let make = |id: &str, content: &str, peer: &str| MemoryRecord {
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec![],
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "user".to_string(),
            confidence: 0.9,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![peer.to_string()],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage.insert_memory(&make("mem-co-1", "必须开启 WAL 归档策略", "mem-co-2"))?;
        storage.insert_memory(&make("mem-co-2", "禁止开启 WAL 归档策略", "mem-co-1"))?;

        let closed = crate::body::consciousness_context::reconcile_conflict_entries(
            &storage,
            &["coexist:mem-co-1:mem-co-2".to_string()],
            false,
        );
        assert_eq!(closed, 1);
        let r1 = storage.get_memory_by_id("mem-co-1")?.expect("r1");
        let r2 = storage.get_memory_by_id("mem-co-2")?.expect("r2");
        assert!(r1.tags.iter().any(|t| t == "coexist_with:mem-co-2"));
        assert!(r2.tags.iter().any(|t| t == "coexist_with:mem-co-1"));
        assert!(r1.contradiction_refs.is_empty() && r2.contradiction_refs.is_empty());

        let audit = MemoryLifecycleManager::new(&storage).audit_memories()?;
        assert!(audit.conflicts.is_empty(), "coexist pair must stay unquarantined: {:?}", audit.conflicts);
        Ok(())
    }
}
