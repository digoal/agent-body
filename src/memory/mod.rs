use anyhow::Result;
use crate::storage::Storage;
use crate::storage::models::MemoryRecord;

pub mod hybrid;
pub mod lifecycle;
pub mod spi;
pub mod builtin_provider;
pub mod adapters;
pub mod intake;
pub mod embedding;
pub mod fast_weight;
pub mod sleep_compaction;

pub use spi::{
    EvictCriteria, FastWeightCheckpointSpi, FastWeightSnapshotMeta, MemoryFilter, MemoryItem,
    MemoryProvider, SessionContext, TxEvidenceTier, TxMemoryEvent, TxMemoryProvider,
    TxMemorySnapshot, TxMemoryWriteInput, TxProviderHealth, TxSearchOptions, TxWriteOutcome,
};
pub use builtin_provider::BuiltinMemoryProvider;
pub use adapters::{AdapterConfig, MemoryFactory, PgTxAdapterConfig, PgTxMemoryAdapter};
pub use intake::{MemoryIntakeFilter, MemoryIntakeEvaluation};
pub use embedding::{EmbeddingClient, inject_embedding_meta, inject_pending_embedding_meta};
pub use sleep_compaction::{
    IdleWindowStatus, SleepCompactionOrchestrator, SleepCompactionStatus,
};
pub use fast_weight::{FastWeightOrchestrator, FastWeightStatusReport};
pub use lifecycle::{
    SalienceBreakdown, SalienceInput, SalienceScore, SalienceScorer, SalienceTier,
};

pub struct MemoryManager {
    storage: Storage,
}

struct SanitizedMemoryDraft<'a> {
    memory_type: &'a str,
    content: String,
    summary: Option<String>,
    source_agent: Option<&'a str>,
    tags: Vec<String>,
    weight: f32,
    expires_at: Option<String>,
}

impl MemoryManager {
    pub fn new(storage: Storage) -> Self {
        Self { storage }
    }

    /// 规范化记忆类型，兼容常见语义别名（如 troubleshooting -> experience），拒绝非法值避免触碰数据库 CHECK 约束
    pub fn normalize_memory_type(raw: &str) -> Result<&'static str> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "decision" => Ok("decision"),
            "task" | "todo" | "plan" => Ok("task"),
            "experience" | "troubleshooting" | "debug" | "lesson" | "incident" | "bugfix" => {
                Ok("experience")
            }
            "preference" | "style" | "rule" => Ok("preference"),
            "fact" | "knowledge" => Ok("fact"),
            "note" => Ok("note"),
            other => anyhow::bail!(
                "不支持的记忆类型 '{}'，仅支持: decision, task, experience, preference, fact, note",
                other
            ),
        }
    }

    /// 写入一条新记忆（入库前强制经 SecretRedactor 全链路脱敏）
    pub fn add(
        &self,
        memory_type: &str,
        content: &str,
        summary: Option<&str>,
        source_agent: Option<&str>,
        tags: Vec<String>,
    ) -> Result<String> {
        self.add_with_expiry(memory_type, content, summary, source_agent, tags, None)
    }

    pub fn add_with_expiry(
        &self,
        memory_type: &str,
        content: &str,
        summary: Option<&str>,
        source_agent: Option<&str>,
        tags: Vec<String>,
        expires_at: Option<String>,
    ) -> Result<String> {
        let canonical_type = Self::normalize_memory_type(memory_type)?;
        let sanitized_content = crate::scanner::metadata::SecretRedactor::redact_preserving_newlines(content);
        let sanitized_summary = summary.map(crate::scanner::metadata::SecretRedactor::redact_single_line);
        let filter = MemoryIntakeFilter::default();
        let eval = filter.evaluate(canonical_type, &sanitized_content);
        let weight = if eval.accepted { eval.calculated_weight } else { 0.5 };
        self.insert_sanitized_record(SanitizedMemoryDraft {
            memory_type: canonical_type,
            content: sanitized_content,
            summary: sanitized_summary,
            source_agent,
            tags,
            weight,
            expires_at,
        })
    }

    /// 智能门禁入库：经过脱敏、重要性评估与噪声过滤后写入，返回 (Option<id>, 评估报告)
    pub fn add_filtered(
        &self,
        memory_type: &str,
        content: &str,
        summary: Option<&str>,
        source_agent: Option<&str>,
        tags: Vec<String>,
    ) -> Result<(Option<String>, MemoryIntakeEvaluation)> {
        let canonical_type = Self::normalize_memory_type(memory_type)?;
        let sanitized_content = crate::scanner::metadata::SecretRedactor::redact_preserving_newlines(content);
        let sanitized_summary = summary.map(crate::scanner::metadata::SecretRedactor::redact_single_line);
        let filter = MemoryIntakeFilter::default();
        let eval = filter.evaluate(canonical_type, &sanitized_content);
        if !eval.accepted {
            return Ok((None, eval));
        }

        let id = self.insert_sanitized_record(SanitizedMemoryDraft {
            memory_type: canonical_type,
            content: sanitized_content,
            summary: sanitized_summary,
            source_agent,
            tags,
            weight: eval.calculated_weight,
            expires_at: None,
        })?;
        Ok((Some(id), eval))
    }

    fn insert_sanitized_record(&self, draft: SanitizedMemoryDraft<'_>) -> Result<String> {
        // Phase 85: 未显式指定来源时，以环境身份 agent_id 作为记忆写入者
        let ambient_agent = crate::body::agent_identity::current().map(|i| i.agent_id);
        let source_agent: Option<&str> = draft.source_agent.or(ambient_agent.as_deref());
        let id = format!("mem-{}", uuid::Uuid::new_v4());
        let mut record = MemoryRecord {
            provenance: source_agent.map(|agent| format!("agent:{agent}")).unwrap_or_else(|| "user".to_string()),
            confidence: draft.weight,
            trust_level: "medium".to_string(),
            expires_at: draft.expires_at,
            last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            id: id.clone(),
            memory_type: draft.memory_type.to_string(),
            content: draft.content,
            summary: draft.summary,
            source_agent: source_agent.map(|s| s.to_string()),
            source_session: None,
            tags: draft.tags,
            weight: draft.weight,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
        };
        record.validate_trust()?;
        record.embedding = Self::try_embed_memory(&record.content, record.summary.as_deref());

        self.storage.insert_memory(&record)?;
        Ok(id)
    }

    /// 全文检索记忆
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        let hits = self.storage.search_memories_fts(query, limit)?;
        let ids: Vec<&str> = hits.iter().map(|m| m.id.as_str()).collect();
        if !ids.is_empty() {
            if let Err(e) = self.storage.touch_memories_accessed(&ids) {
                eprintln!("[MemoryManager][WARN] 检索命中记忆热度回写失败: {}", e);
            }
        }
        Ok(hits)
    }

    pub fn update_trust(
        &self,
        memory_id: &str,
        trust_level: &str,
        contradiction_refs: Option<Vec<String>>,
    ) -> Result<MemoryRecord> {
        let mut memories = self.storage.list_all_memories(100_000)?;
        let memory = memories
            .iter_mut()
            .find(|memory| memory.id == memory_id)
            .ok_or_else(|| anyhow::anyhow!("memory not found: {memory_id}"))?;
        memory.trust_level = trust_level.to_string();
        if let Some(contradiction_refs) = contradiction_refs {
            memory.contradiction_refs = contradiction_refs;
        }
        memory.last_verified_at = Some(chrono::Utc::now().to_rfc3339());
        memory.validate_trust()?;
        self.storage.insert_memory(memory)?;
        Ok(memory.clone())
    }

    pub fn list_quarantined(&self, limit: usize, query: Option<&str>) -> Result<Vec<MemoryRecord>> {
        let query = query.unwrap_or("").trim().to_lowercase();
        let mut records = self.storage.list_all_memories(100_000)?;
        records.retain(|memory| {
            memory.is_quarantined()
                && (query.is_empty()
                    || memory.id.to_lowercase().contains(&query)
                    || memory.content.to_lowercase().contains(&query)
                    || memory.summary.as_deref().unwrap_or("").to_lowercase().contains(&query)
                    || memory.tags.iter().any(|tag| tag.to_lowercase().contains(&query)))
        });
        records.truncate(limit);
        Ok(records)
    }

    fn try_embed_memory(content: &str, summary: Option<&str>) -> Vec<f32> {
        if cfg!(test) {
            return Vec::new();
        }
        let client = EmbeddingClient::default();
        if !client.is_available() {
            return Vec::new();
        }
        let text = match summary {
            Some(s) if !s.trim().is_empty() => format!("{} — {}", s.trim(), content.trim()),
            _ => content.trim().to_string(),
        };
        client.embed_text(&text).unwrap_or_default()
    }

    /// 批量补全历史记忆缺失的 Embedding 向量
    pub fn backfill_missing_embeddings(&self, limit: usize) -> Result<usize> {
        let client = EmbeddingClient::default();
        if !client.is_available() {
            return Ok(0);
        }
        let all = self.storage.list_all_active_memories(limit.max(100))?;
        let mut updated = 0usize;
        for mut m in all {
            if !m.embedding.is_empty() {
                continue;
            }
            let text = match m.summary.as_deref() {
                Some(s) if !s.trim().is_empty() => format!("{} — {}", s.trim(), m.content.trim()),
                _ => m.content.trim().to_string(),
            };
            if let Some(vec) = client.embed_text(&text) {
                m.embedding = vec;
                self.storage.insert_memory(&m)?;
                updated += 1;
                if updated >= limit {
                    break;
                }
            }
        }
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_memory_add_and_search() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mm = MemoryManager::new(storage);

        let id = mm.add(
            "decision",
            "选型决定使用 Rust 编写 Agent Body 核心守护进程",
            Some("选用 Rust 做核心"),
            Some("agent:main"),
            vec!["rust".to_string(), "decision".to_string()],
        ).expect("add memory");

        assert!(!id.is_empty());

        let results = mm.search("Rust", 10).expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, id);
    }

    #[test]
    fn test_list_quarantined_memories() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let manager = MemoryManager::new(storage.clone());
        let make_memory = |id: &str, trust_level: &str, contradiction_refs: Vec<String>| MemoryRecord {
            provenance: "test:quarantine".to_string(),
            confidence: 0.5,
            trust_level: trust_level.to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs,
            access_count: 0,
            last_accessed_at: None,
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: format!("{id} quarantine decision"),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["quarantine".to_string()],
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };
        storage.insert_memory(&make_memory("trusted", "high", Vec::new()))?;
        storage.insert_memory(&make_memory("low", "low", Vec::new()))?;
        storage.insert_memory(&make_memory("contradicted", "high", vec!["contra-1".to_string()]))?;

        let quarantined = manager.list_quarantined(10, None)?;
        assert_eq!(quarantined.len(), 2);
        assert!(quarantined.iter().any(|memory| memory.id == "low"));
        assert!(quarantined.iter().any(|memory| memory.id == "contradicted"));
        let filtered = manager.list_quarantined(10, Some("contradicted"))?;
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "contradicted");
        Ok(())
    }

    #[test]
    fn test_update_memory_trust_controls_recall() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let manager = MemoryManager::new(storage.clone());
        storage.insert_memory(&MemoryRecord {
            provenance: "test:trust_update".to_string(),
            confidence: 0.7,
            trust_level: "low".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            id: "mem-trust-update".to_string(),
            memory_type: "decision".to_string(),
            content: "trust update decision".to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["trust".to_string()],
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        })?;
        assert!(manager.search("trust update", 5)?.is_empty());
        let promoted = manager.update_trust("mem-trust-update", "high", Some(Vec::new()))?;
        assert_eq!(promoted.trust_level, "high");
        assert_eq!(manager.search("trust update", 5)?.len(), 1);
        manager.update_trust("mem-trust-update", "high", Some(vec!["contra-1".to_string()]))?;
        assert!(manager.search("trust update", 5)?.is_empty());
        Ok(())
    }

    #[test]
    fn test_memory_add_filtered_noise_rejection() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mm = MemoryManager::new(storage);

        // 1. 无效口头禅应该被过滤拒绝
        let (id_rej, eval_rej) = mm.add_filtered("note", "好的", None, None, vec![]).expect("call");
        assert!(id_rej.is_none());
        assert!(!eval_rej.accepted);

        // 2. 有效架构决断应该被接收入库并给予高权重
        let (id_ok, eval_ok) = mm.add_filtered(
            "decision",
            "确定三位一体架构：宿主机事实图谱作为底层只读体系",
            None,
            Some("agent:main"),
            vec!["arch".to_string()],
        ).expect("call");
        assert!(id_ok.is_some());
        assert!(eval_ok.accepted);
        assert!(eval_ok.calculated_weight >= 0.85);
    }

    #[test]
    fn test_memory_add_redacts_secrets() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mm = MemoryManager::new(storage.clone());

        let id = mm.add(
            "experience",
            "连接 PG postgres://agent_body:MyPgSecret77@127.0.0.1:5432/db 与 OPENAI_API_KEY=sk-1234567890abcdef 排障",
            Some("TOKEN=ghp_1234567890abcdef 备注"),
            Some("agent:sec"),
            vec!["security".to_string()],
        ).expect("add secret memory");

        let list = storage.list_all_active_memories(10).expect("list");
        let rec = list.iter().find(|m| m.id == id).expect("found");
        assert!(!rec.content.contains("MyPgSecret77"));
        assert!(!rec.content.contains("sk-1234567890abcdef"));
        assert!(!rec.summary.as_deref().unwrap_or("").contains("ghp_1234567890abcdef"));
    }
}
