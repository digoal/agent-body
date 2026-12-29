//! PostgreSQL 事务级海马体适配器 (`PgTxMemoryAdapter`)
//!
//! 桥接 `contrib/mem_pg_tx`（`ext-mem-pg-tx`）与旗舰 `MemoryProvider` / `TxMemoryProvider` SPI：
//! - 写前强制经 `SecretRedactor` 脱敏与 `PromptInjectionScanner` 清洗；
//! - PostgreSQL 不可达时依据 `fallback_to_sqlite` 自动无损降级至本地 `BuiltinMemoryProvider` 并记审计告警；
//! - 提供 SQLite ⇄ PostgreSQL 双向热同步能力，保障离线零依赖与多 Agent 事务底座自由切换。

use std::collections::HashMap;

use anyhow::Result;
use chrono::Utc;
use ext_mem_pg_tx::{PgTxConfig, PgTxEngine, PgTxEventRow, PgTxWriteInput, VectorBackendKind};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::body::manifest::compute_body_id;
use crate::memory::builtin_provider::BuiltinMemoryProvider;
use crate::memory::spi::{
    EvictCriteria, FastWeightCheckpointSpi, FastWeightSnapshotMeta, MemoryFilter, MemoryItem,
    MemoryProvider, SessionContext, TxEvidenceTier, TxMemoryEvent, TxMemoryProvider,
    TxMemorySnapshot, TxMemoryWriteInput, TxProviderHealth, TxSearchOptions, TxWriteOutcome,
};
use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};
use crate::storage::models::MemoryRecord;
use crate::storage::Storage;

/// 为 PG 事务记忆的本地 SQLite 镜像生成确定性且无碰撞的 ID（避免 `a:b_c` 与 `a_b:c` 冲突）。
pub fn pgtx_mirror_memory_id(fact_key: &str) -> String {
    let prefix: String = fact_key
        .chars()
        .take(24)
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let digest = crate::benchmark::provenance::sha256_hex(fact_key);
    format!("pgtx-{}-{}", prefix, &digest[..24])
}

/// 防复活判定：本地已被隔离/归档/过时/删除/低可信/降级或存在冲突引用的记忆不得被同步静默覆写为 active。
fn should_block_sync_resurrection(rec: &MemoryRecord) -> bool {
    rec.is_quarantined()
        || matches!(
            rec.status.as_str(),
            "quarantined" | "archived" | "outdated" | "deleted"
        )
        || rec.trust_level == "low"
        || !rec.contradiction_refs.is_empty()
        || rec.is_demoted()
        || rec.tags.iter().any(|t| t == "quarantined")
}

/// `PgTxMemoryAdapter` 连接与降级配置
#[derive(Clone)]
pub struct PgTxAdapterConfig {
    pub pg_url: String,
    pub pool_size: usize,
    pub tenant_scope: String,
    pub vector_backend: String,
    pub fallback_to_sqlite: bool,
    pub mirror_writes_to_sqlite: bool,
}

impl std::fmt::Debug for PgTxAdapterConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgTxAdapterConfig")
            .field("pg_url", &if self.pg_url.is_empty() { "" } else { "<redacted>" })
            .field("pool_size", &self.pool_size)
            .field("tenant_scope", &self.tenant_scope)
            .field("vector_backend", &self.vector_backend)
            .field("fallback_to_sqlite", &self.fallback_to_sqlite)
            .field("mirror_writes_to_sqlite", &self.mirror_writes_to_sqlite)
            .finish()
    }
}

impl Default for PgTxAdapterConfig {
    fn default() -> Self {
        Self {
            pg_url: String::new(),
            pool_size: 8,
            tenant_scope: "default".to_string(),
            vector_backend: "none".to_string(),
            fallback_to_sqlite: true,
            mirror_writes_to_sqlite: true,
        }
    }
}

/// 事务级 PostgreSQL 记忆适配器（支持自动无损降级为本地 SQLite）
pub struct PgTxMemoryAdapter {
    engine: Option<PgTxEngine>,
    fallback: BuiltinMemoryProvider,
    storage: Storage,
    config: PgTxAdapterConfig,
    fallback_reason: Option<String>,
}

impl PgTxMemoryAdapter {
    /// 连接 PostgreSQL 事务记忆引擎；若不可达且允许降级则无缝切回本地 SQLite
    pub fn connect_or_fallback(config: PgTxAdapterConfig, storage: Storage) -> Result<Self> {
        let fallback = BuiltinMemoryProvider::new(storage.clone());
        let resolved_url = if !config.pg_url.trim().is_empty() {
            config.pg_url.trim().to_string()
        } else {
            std::env::var("AGENT_BODY_MEMORY_PG_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };

        if resolved_url.is_empty() {
            if config.fallback_to_sqlite {
                return Ok(Self {
                    engine: None,
                    fallback,
                    storage,
                    config,
                    fallback_reason: Some("未配置 memory.pg_url，已自动降级至本地 SQLite 引擎".to_string()),
                });
            }
            anyhow::bail!("memory.provider='pg_tx' 未配置 pg_url 且禁止降级");
        }

        let vec_kind = VectorBackendKind::parse_str(&config.vector_backend)?;
        let mut pg_cfg = PgTxConfig::new(resolved_url);
        pg_cfg.pool_size = config.pool_size.clamp(1, 64);
        pg_cfg.tenant_scope = if config.tenant_scope.trim().is_empty() {
            "default".to_string()
        } else {
            config.tenant_scope.trim().to_string()
        };
        pg_cfg.vector_backend = vec_kind;

        match PgTxEngine::connect(pg_cfg) {
            Ok(engine) => Ok(Self {
                engine: Some(engine),
                fallback,
                storage,
                config,
                fallback_reason: None,
            }),
            Err(err) if config.fallback_to_sqlite => {
                let safe_err = SecretRedactor::redact_single_line(&err.to_string());
                let reason = format!("PostgreSQL 事务记忆不可达，已自动降级 SQLite: {}", safe_err);
                eprintln!("[PgTx][WARN] {}", reason);
                AuditLogger::record_best_effort(
                    &storage,
                    AuditEventInput::out_of_agent(
                        "memory_adapter",
                        "pg_tx_memory",
                        "memory_op",
                        "fallback_to_sqlite",
                    )
                    .with_target("memory_provider", "pg_tx")
                    .with_outcome("warn")
                    .with_delta(serde_json::json!({ "reason": reason })),
                );
                Ok(Self {
                    engine: None,
                    fallback,
                    storage,
                    config,
                    fallback_reason: Some(reason),
                })
            }
            Err(err) => Err(err),
        }
    }

    pub fn is_pg_active(&self) -> bool {
        self.engine.is_some()
    }

    pub fn engine(&self) -> Option<&PgTxEngine> {
        self.engine.as_ref()
    }

    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    /// 将本地 SQLite `memories` 中的活跃记忆无损同步入 PostgreSQL 双时态事件表
    pub fn sync_sqlite_to_pg(&self, limit: usize) -> Result<usize> {
        let Some(engine) = &self.engine else {
            return Ok(0);
        };
        let body_id = compute_body_id();
        let memories: Vec<MemoryRecord> = self
            .storage
            .list_all_active_memories(limit.clamp(1, 5000))?
            .into_iter()
            .filter(|m| m.is_recallable() && !m.tags.iter().any(|t| t == "quarantined"))
            .collect();
        let mut synced = 0usize;
        for m in memories {
            let input = TxMemoryWriteInput {
                body_id: body_id.clone(),
                tenant_scope: self.config.tenant_scope.clone(),
                fact_key: format!("sqlite_mem:{}", m.id),
                memory_type: m.memory_type,
                content: m.content,
                summary: m.summary,
                tags: m.tags,
                evidence_tier: TxEvidenceTier::L2Structural,
                salience_score: m.weight.clamp(0.0, 1.0),
                expected_epoch: None,
                source_agent: m.source_agent,
                source_session: m.source_session,
                embedding_ref: None,
            };
            let _outcome = self.append_with_engine(engine, &input)?;
            synced += 1;
        }
        Ok(synced)
    }

    /// 将 PostgreSQL 当前活跃双时态记忆镜像回本地 SQLite（保障离线降级时零数据断层）
    pub fn sync_pg_to_sqlite(&self, limit: usize) -> Result<usize> {
        let Some(engine) = &self.engine else {
            return Ok(0);
        };
        let snap = engine.search("", &self.config.tenant_scope, limit.clamp(1, 5000), None, false)?;
        let mut synced = 0usize;
        for row in snap.hits {
            let mem_id = pgtx_mirror_memory_id(&row.fact_key);
            let prev = self.storage.get_memory_by_id(&mem_id)?;
            // 防复活：已被隔离/归档/过时/删除/低可信/降级或存在冲突引用的本地记忆不得被同步静默覆写为 active medium
            if prev.as_ref().is_some_and(should_block_sync_resurrection) {
                continue;
            }
            let rec = MemoryRecord {
                provenance: "pg_tx:sync".to_string(),
                confidence: row.salience_score.clamp(0.0, 1.0),
                trust_level: "medium".to_string(),
                expires_at: prev.as_ref().and_then(|p| p.expires_at.clone()),
                last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
                contradiction_refs: prev.as_ref().map(|p| p.contradiction_refs.clone()).unwrap_or_default(),
                access_count: prev.as_ref().map(|p| p.access_count).unwrap_or(0),
                last_accessed_at: prev.as_ref().and_then(|p| p.last_accessed_at.clone()),
                demote_count: prev.as_ref().map(|p| p.demote_count).unwrap_or(0),
                demote_reason: prev.as_ref().and_then(|p| p.demote_reason.clone()),
                demoted_at: prev.as_ref().and_then(|p| p.demoted_at.clone()),
                id: mem_id,
                memory_type: crate::memory::MemoryManager::normalize_memory_type(&row.memory_type)
                    .unwrap_or("fact")
                    .to_string(),
                content: row.content,
                summary: row.summary,
                source_agent: Some("pg_tx_sync".to_string()),
                source_session: None,
                tags: row.tags,
                weight: row.salience_score.clamp(0.1, 1.0),
                pinned: prev.as_ref().is_some_and(|p| p.pinned),
                status: "active".to_string(),
                embedding: vec![],
            };
            self.storage.insert_memory(&rec)?;
            synced += 1;
        }
        Ok(synced)
    }

    fn sanitize_input(input: &TxMemoryWriteInput) -> PgTxWriteInput {
        let redacted_content = SecretRedactor::redact_preserving_newlines(&input.content);
        let scan_content = PromptInjectionScanner::scan_and_sanitize(&redacted_content);
        let clean_summary = input.summary.as_deref().map(|s| {
            let r = SecretRedactor::redact_single_line(s);
            PromptInjectionScanner::scan_and_sanitize(&r).sanitized
        });
        let body_id = if input.body_id.trim().is_empty() {
            compute_body_id()
        } else {
            input.body_id.trim().to_string()
        };
        let canonical_type = crate::memory::MemoryManager::normalize_memory_type(&input.memory_type)
            .unwrap_or("fact")
            .to_string();

        PgTxWriteInput {
            body_id,
            tenant_scope: input.tenant_scope.clone(),
            fact_key: input.fact_key.clone(),
            memory_type: canonical_type,
            evidence_tier: input.evidence_tier.as_str().to_string(),
            content: scan_content.sanitized,
            summary: clean_summary,
            tags: input
                .tags
                .iter()
                .map(|t| SecretRedactor::redact_single_line(t))
                .collect(),
            salience_score: input.salience_score.clamp(0.0, 1.0),
            expected_epoch: input.expected_epoch,
            source_agent: input.source_agent.clone(),
            source_session: input.source_session.clone(),
            embedding_ref: input.embedding_ref.clone(),
        }
    }

    fn append_with_engine(
        &self,
        engine: &PgTxEngine,
        input: &TxMemoryWriteInput,
    ) -> Result<TxWriteOutcome> {
        let sanitized = Self::sanitize_input(input);
        let res = engine.append_event(&sanitized)?;
        let effective_scope = if sanitized.tenant_scope.trim().is_empty() {
            self.config.tenant_scope.as_str()
        } else {
            sanitized.tenant_scope.trim()
        };

        if self.config.mirror_writes_to_sqlite && effective_scope == self.config.tenant_scope {
            let mem_id = pgtx_mirror_memory_id(&sanitized.fact_key);
            let prev = self.storage.get_memory_by_id(&mem_id).ok().flatten();
            let preserve_quarantine = prev.as_ref().is_some_and(should_block_sync_resurrection);
            let mirror_rec = if let Some(p) = prev.filter(|_| preserve_quarantine) {
                let mut kept = p;
                kept.content = sanitized.content.clone();
                kept.summary = sanitized.summary.clone();
                kept.source_agent = sanitized.source_agent.clone().or(kept.source_agent);
                kept.source_session = sanitized.source_session.clone().or(kept.source_session);
                kept.last_verified_at = Some(chrono::Utc::now().to_rfc3339());
                kept
            } else {
                MemoryRecord {
                    provenance: "pg_tx:mirror".to_string(),
                    confidence: sanitized.salience_score.clamp(0.0, 1.0),
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
                    contradiction_refs: Vec::new(),
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                    id: mem_id,
                    memory_type: sanitized.memory_type.clone(),
                    content: sanitized.content.clone(),
                    summary: sanitized.summary.clone(),
                    source_agent: sanitized.source_agent.clone(),
                    source_session: sanitized.source_session.clone(),
                    tags: sanitized.tags.clone(),
                    weight: sanitized.salience_score.clamp(0.1, 1.0),
                    pinned: false,
                    status: "active".to_string(),
                    embedding: vec![],
                }
            };
            if let Err(e) = self.storage.insert_memory(&mirror_rec) {
                eprintln!("[PgTx][WARN] SQLite 本地镜像写入失败（不影响 PG 主事务）: {}", e);
            }
        }

        AuditLogger::record_best_effort(
            &self.storage,
            AuditEventInput::in_agent("memory", "memory_op", "pg_tx_append")
                .with_target("fact_key", &sanitized.fact_key)
                .with_concurrency_mode("OPTIMISTIC_MVCC")
                .with_outcome("success")
                .with_delta(serde_json::json!({
                    "event_id": res.event_id,
                    "tx_epoch": res.tx_epoch,
                    "superseded_event_id": res.superseded_event_id,
                    "retries": res.retries,
                    "evidence_tier": sanitized.evidence_tier,
                })),
        );

        Ok(TxWriteOutcome {
            event_id: res.event_id,
            tx_epoch: res.tx_epoch,
            superseded_event_id: res.superseded_event_id,
            retries: res.retries,
            evidence_sha256: res.evidence_sha256,
        })
    }
}

fn convert_row(row: PgTxEventRow) -> TxMemoryEvent {
    TxMemoryEvent {
        event_id: row.event_id,
        body_id: row.body_id,
        tenant_scope: row.tenant_scope,
        fact_key: row.fact_key,
        memory_type: row.memory_type,
        content: row.content,
        summary: row.summary,
        tags: row.tags,
        evidence_tier: row.evidence_tier,
        evidence_sha256: row.evidence_sha256,
        valid_from: row.valid_from,
        valid_to: row.valid_to,
        tx_epoch: row.tx_epoch,
        embedding_status: row.embedding_status,
        salience_score: row.salience_score,
        consolidation_st: row.consolidation_st,
        created_at: row.created_at,
        score: row.score,
    }
}

fn event_to_item(ev: TxMemoryEvent) -> MemoryItem {
    let mut extra = HashMap::new();
    extra.insert("fact_key".to_string(), ev.fact_key);
    extra.insert("tx_epoch".to_string(), ev.tx_epoch.to_string());
    extra.insert("evidence_tier".to_string(), ev.evidence_tier);
    extra.insert("evidence_sha256".to_string(), ev.evidence_sha256);
    extra.insert("valid_from".to_string(), ev.valid_from);
    if let Some(vt) = ev.valid_to {
        extra.insert("valid_to".to_string(), vt);
    }
    extra.insert("embedding_status".to_string(), ev.embedding_status);
    MemoryItem {
        id: format!("pgtx-ev-{}", ev.event_id),
        memory_type: ev.memory_type,
        content: ev.content,
        summary: ev.summary,
        tags: ev.tags,
        source_agent: Some("pg_tx".to_string()),
        source_session: None,
        created_at: ev.created_at,
        score: ev.score,
        extra,
    }
}

impl MemoryProvider for PgTxMemoryAdapter {
    fn provider_name(&self) -> &'static str {
        if self.engine.is_some() {
            "pg_tx"
        } else {
            "pg_tx_fallback_sqlite"
        }
    }

    fn search(
        &self,
        query: &str,
        limit: usize,
        filter: Option<&MemoryFilter>,
    ) -> Result<Vec<MemoryItem>> {
        let Some(engine) = &self.engine else {
            return self.fallback.search(query, limit, filter);
        };
        let snap = engine.search(query, &self.config.tenant_scope, limit, None, false)?;
        let mut items: Vec<MemoryItem> = snap
            .hits
            .into_iter()
            .map(|r| event_to_item(convert_row(r)))
            .collect();
        if let Some(f) = filter {
            if let Some(mt) = f.memory_type.as_deref() {
                items.retain(|i| i.memory_type == mt);
            }
            if !f.tags.is_empty() {
                items.retain(|i| f.tags.iter().all(|t| i.tags.contains(t)));
            }
            if let Some(ss) = f.source_session.as_deref() {
                items.retain(|i| i.source_session.as_deref() == Some(ss));
            }
            if let Some(min_s) = f.min_score {
                items.retain(|i| i.score.unwrap_or(0.0) >= min_s);
            }
        }
        Ok(items)
    }

    fn store(&self, item: &MemoryItem) -> Result<String> {
        let Some(engine) = &self.engine else {
            return self.fallback.store(item);
        };
        let fact_key = item
            .extra
            .get("fact_key")
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if item.id.trim().is_empty() {
                    format!("mem:{}", uuid::Uuid::new_v4())
                } else {
                    item.id.clone()
                }
            });
        let tier = item
            .extra
            .get("evidence_tier")
            .map(|s| TxEvidenceTier::parse_str(s))
            .unwrap_or(TxEvidenceTier::L3Semantic);
        let input = TxMemoryWriteInput {
            body_id: compute_body_id(),
            tenant_scope: self.config.tenant_scope.clone(),
            fact_key,
            memory_type: item.memory_type.clone(),
            content: item.content.clone(),
            summary: item.summary.clone(),
            tags: item.tags.clone(),
            evidence_tier: tier,
            salience_score: 0.7,
            expected_epoch: None,
            source_agent: item.source_agent.clone(),
            source_session: item.source_session.clone(),
            embedding_ref: item.extra.get("embedding_ref").cloned(),
        };
        let out = self.append_with_engine(engine, &input)?;
        Ok(format!("pgtx-ev-{}@epoch:{}", out.event_id, out.tx_epoch))
    }

    fn get_context(&self, session_id: &str) -> Result<SessionContext> {
        let Some(_) = &self.engine else {
            return self.fallback.get_context(session_id);
        };
        let all = self.search(
            "",
            30,
            Some(&MemoryFilter {
                source_session: Some(session_id.to_string()),
                ..Default::default()
            }),
        )?;
        let mut key_decisions = Vec::new();
        let mut active_tasks = Vec::new();
        let mut relevant_experiences = Vec::new();
        for item in all {
            match item.memory_type.as_str() {
                "decision" => key_decisions.push(item),
                "task" => active_tasks.push(item),
                _ => relevant_experiences.push(item),
            }
        }
        Ok(SessionContext {
            session_id: session_id.to_string(),
            key_decisions,
            active_tasks,
            relevant_experiences,
        })
    }

    fn evict(&self, criteria: &EvictCriteria) -> Result<usize> {
        // 事务底座只允许显式墓碑化或通过睡眠整理队列归档；本地镜像交由 fallback 处理
        self.fallback.evict(criteria)
    }
}

impl TxMemoryProvider for PgTxMemoryAdapter {
    fn append_tx_event(&self, input: &TxMemoryWriteInput) -> Result<TxWriteOutcome> {
        if let Some(engine) = &self.engine {
            return self.append_with_engine(engine, input);
        }
        // SQLite 降级写入路径
        let rec = MemoryRecord {
            provenance: "pg_tx:fallback".to_string(),
            confidence: input.salience_score.clamp(0.0, 1.0),
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: format!("fallback-{}", input.fact_key.replace(':', "_")),
            memory_type: crate::memory::MemoryManager::normalize_memory_type(&input.memory_type)
                .unwrap_or("fact")
                .to_string(),
            content: SecretRedactor::redact_preserving_newlines(&input.content),
            summary: input
                .summary
                .as_deref()
                .map(SecretRedactor::redact_single_line),
            source_agent: input.source_agent.clone(),
            source_session: input.source_session.clone(),
            tags: input.tags.clone(),
            weight: input.salience_score.clamp(0.1, 1.0),
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };
        self.storage.insert_memory(&rec)?;
        Ok(TxWriteOutcome {
            event_id: 0,
            tx_epoch: 0,
            superseded_event_id: None,
            retries: 0,
            evidence_sha256: crate::benchmark::provenance::sha256_hex(&rec.content),
        })
    }

    fn tombstone_fact(
        &self,
        body_id: &str,
        tenant_scope: &str,
        fact_key: &str,
        reason: &str,
    ) -> Result<u64> {
        let count = if let Some(engine) = &self.engine {
            let resolved_body = if body_id.trim().is_empty() {
                compute_body_id()
            } else {
                body_id.trim().to_string()
            };
            engine.tombstone_fact(&resolved_body, tenant_scope, fact_key, reason)?
        } else {
            0
        };
        let effective_scope = if tenant_scope.trim().is_empty() {
            self.config.tenant_scope.as_str()
        } else {
            tenant_scope.trim()
        };
        if effective_scope == self.config.tenant_scope {
            // 同步归档本地 SQLite 镜像与历史命名/降级记录
            let sanitized_key = fact_key.replace(':', "_");
            for local_id in [
                pgtx_mirror_memory_id(fact_key),
                format!("pgtx-{}", sanitized_key),
                format!("fallback-{}", sanitized_key),
            ] {
                if let Err(e) = self.storage.update_memory_status(&local_id, "archived") {
                    eprintln!("[PgTx][WARN] 归档 SQLite 镜像记录 '{}' 失败: {}", local_id, e);
                }
            }
        }
        AuditLogger::record_best_effort(
            &self.storage,
            AuditEventInput::out_of_agent(
                "memory_adapter",
                "pg_tx_memory",
                "memory_op",
                "tombstone_fact",
            )
            .with_target("fact_key", fact_key)
            .with_outcome("success")
            .with_delta(serde_json::json!({
                "tombstoned_events": count,
                "reason": reason,
            })),
        );
        Ok(count)
    }

    fn search_tx(&self, query: &str, opts: &TxSearchOptions) -> Result<TxMemorySnapshot> {
        if let Some(engine) = &self.engine {
            let scope = if opts.tenant_scope.trim().is_empty() {
                self.config.tenant_scope.as_str()
            } else {
                opts.tenant_scope.trim()
            };
            // Phase 77 M2.3: 查询可预测性评估，若遇到探索型或低摘要覆盖查询且非时间旅行/历史请求，自动旁路预整理摘要直查原始事件
            let should_bypass = if opts.as_of_epoch.is_none() && !opts.include_history && !query.trim().is_empty() {
                let summaries = engine.list_sleep_summary_texts(scope, 40).unwrap_or_default();
                if summaries.is_empty() {
                    false
                } else {
                    let s_refs: Vec<&str> = summaries.iter().map(|s| s.as_str()).collect();
                    let dec = ext_mem_pg_tx::QueryPredictabilityGate::evaluate(
                        query,
                        &s_refs,
                        opts.as_of_epoch,
                        opts.include_history,
                    );
                    dec.bypass_compacted
                }
            } else {
                false
            };

            let snap = if should_bypass {
                engine.search_raw_bypass(query, scope, opts.limit)?
            } else {
                let regular = engine.search(
                    query,
                    scope,
                    opts.limit,
                    opts.as_of_epoch,
                    opts.include_history,
                )?;
                // 兜底防漏召回：若常规解耦段未命中且未开启时间旅行，尝试旁路直查未墓碑原始事件
                if regular.hits.is_empty()
                    && opts.as_of_epoch.is_none()
                    && !opts.include_history
                    && !query.trim().is_empty()
                {
                    engine.search_raw_bypass(query, scope, opts.limit)?
                } else {
                    regular
                }
            };
            return Ok(TxMemorySnapshot {
                snapshot_epoch: snap.snapshot_epoch,
                backend: "pg_tx".to_string(),
                fallback_active: false,
                hits: snap.hits.into_iter().map(convert_row).collect(),
            });
        }
        // SQLite 降级快照检索（include_history=true 时包含 outdated/archived 历史版本）
        let trimmed_q = query.trim();
        let local: Vec<MemoryRecord> = if opts.include_history {
            let ql = trimmed_q.to_ascii_lowercase();
            let tokens: Vec<&str> = ql.split_whitespace().collect();
            self.storage
                .list_all_memories(opts.limit.max(200))?
                .into_iter()
                .filter(|m| {
                    if ql.is_empty() {
                        return true;
                    }
                    let hay = format!(
                        "{} {} {}",
                        m.content,
                        m.summary.as_deref().unwrap_or(""),
                        m.tags.join(" ")
                    )
                    .to_ascii_lowercase();
                    hay.contains(&ql) || tokens.iter().all(|t| hay.contains(t))
                })
                .take(opts.limit)
                .collect()
        } else {
            if trimmed_q.is_empty() {
                self.storage.list_all_active_memories(opts.limit)?
            } else {
                self.storage.search_memories_fts(trimmed_q, opts.limit)?
            }
            .into_iter()
            .filter(|m| m.is_recallable() && !m.tags.iter().any(|t| t == "quarantined"))
            .collect()
        };
        let now = Utc::now().to_rfc3339();
        if !trimmed_q.is_empty() && !local.is_empty() {
            let ids: Vec<&str> = local.iter().map(|m| m.id.as_str()).collect();
            if let Err(e) = self.storage.touch_memories_accessed(&ids) {
                eprintln!("[PgTxMemoryAdapter][WARN] 降级检索命中记忆热度回写失败: {}", e);
            }
        }
        let hits = local
            .into_iter()
            .enumerate()
            .map(|(idx, m)| {
                let fact_key = m
                    .tags
                    .iter()
                    .find_map(|t| t.strip_prefix("fact_key:").map(str::to_string))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| m.id.clone());
                let status = m.status.clone();
                TxMemoryEvent {
                    event_id: (idx as i64) + 1,
                    body_id: compute_body_id(),
                    tenant_scope: opts.tenant_scope.clone(),
                    fact_key,
                    memory_type: m.memory_type,
                    content: m.content,
                    summary: m.summary,
                    tags: m.tags,
                    evidence_tier: "L3_SQLITE_FALLBACK".to_string(),
                    evidence_sha256: String::new(),
                    valid_from: now.clone(),
                    valid_to: None,
                    tx_epoch: 0,
                    embedding_status: status,
                    salience_score: m.weight,
                    consolidation_st: "raw".to_string(),
                    created_at: now.clone(),
                    score: Some(m.weight as f64),
                }
            })
            .collect();
        Ok(TxMemorySnapshot {
            snapshot_epoch: 0,
            backend: "sqlite_fallback".to_string(),
            fallback_active: true,
            hits,
        })
    }

    fn fact_history(
        &self,
        body_id: &str,
        tenant_scope: &str,
        fact_key: &str,
        limit: usize,
    ) -> Result<Vec<TxMemoryEvent>> {
        let Some(engine) = &self.engine else {
            return Ok(vec![]);
        };
        let rows = engine.fact_history(body_id, tenant_scope, fact_key, limit)?;
        Ok(rows.into_iter().map(convert_row).collect())
    }

    fn current_tx_epoch(&self) -> Result<i64> {
        match &self.engine {
            Some(engine) => engine.current_epoch(),
            None => Ok(0),
        }
    }

    fn tx_health(&self) -> Result<TxProviderHealth> {
        if let Some(engine) = &self.engine {
            let st = engine.status()?;
            return Ok(TxProviderHealth {
                provider: "pg_tx".to_string(),
                connected: st.connected,
                fallback_active: false,
                current_epoch: st.current_epoch,
                active_events: st.active_events,
                tombstoned_events: st.tombstoned_events,
                active_segments: st.active_segments,
                deleted_segments: st.deleted_segments,
                pool_size: st.pool_max_size,
                vector_backend: st.vector_backend,
                server_version: Some(st.server_version),
                detail: format!(
                    "PG 事务海马体运行中 (pool active={}/idle={}/max={}, extensions={:?})",
                    st.pool_active, st.pool_idle, st.pool_max_size, st.detected_extensions
                ),
            });
        }
        Ok(TxProviderHealth {
            provider: "pg_tx_fallback_sqlite".to_string(),
            connected: false,
            fallback_active: true,
            current_epoch: 0,
            active_events: 0,
            tombstoned_events: 0,
            active_segments: 0,
            deleted_segments: 0,
            pool_size: self.config.pool_size,
            vector_backend: self.config.vector_backend.clone(),
            server_version: None,
            detail: self
                .fallback_reason
                .clone()
                .unwrap_or_else(|| "使用本地 SQLite 降级模式".to_string()),
        })
    }
}

fn pg_snapshot_to_spi(s: ext_mem_pg_tx::PgFastWeightSnapshot) -> FastWeightSnapshotMeta {
    FastWeightSnapshotMeta {
        snapshot_id: s.snapshot_id,
        body_id: s.body_id,
        tenant_scope: s.tenant_scope,
        base_model_id: s.base_model_id,
        parent_snapshot: s.parent_snapshot,
        anchored_epoch: s.anchored_epoch,
        adapter_kind: s.adapter_kind,
        artifact_uri: s.artifact_uri,
        norm_ratio: s.norm_ratio,
        status: s.status,
        created_at: s.created_at,
    }
}

impl FastWeightCheckpointSpi for PgTxMemoryAdapter {
    fn register_snapshot(&self, meta: &FastWeightSnapshotMeta) -> Result<()> {
        let Some(engine) = &self.engine else {
            anyhow::bail!("PostgreSQL 事务底座未激活（当前 SQLite 降级模式），无法写入 fast_weight_snapshots");
        };
        let body_id = if meta.body_id.trim().is_empty() {
            compute_body_id()
        } else {
            meta.body_id.trim().to_string()
        };
        let scope = if meta.tenant_scope.trim().is_empty() {
            self.config.tenant_scope.as_str()
        } else {
            meta.tenant_scope.trim()
        };
        let policy = ext_mem_pg_tx::FastWeightGatePolicy::default();
        let snap_opt = Some(meta.snapshot_id.as_str()).filter(|s| !s.trim().is_empty());
        engine.register_snapshot_meta(
            snap_opt,
            &body_id,
            scope,
            &meta.base_model_id,
            meta.parent_snapshot.as_deref(),
            meta.anchored_epoch,
            &meta.adapter_kind,
            &meta.artifact_uri,
            meta.norm_ratio,
            &meta.status,
            &policy,
        )?;
        Ok(())
    }

    fn active_snapshot(
        &self,
        body_id: &str,
        tenant_scope: &str,
    ) -> Result<Option<FastWeightSnapshotMeta>> {
        let Some(engine) = &self.engine else {
            return Ok(None);
        };
        let body = if body_id.trim().is_empty() {
            compute_body_id()
        } else {
            body_id.trim().to_string()
        };
        Ok(engine
            .active_fast_weight_snapshot(&body, tenant_scope)?
            .map(pg_snapshot_to_spi))
    }

    fn rollback_to_epoch(
        &self,
        body_id: &str,
        tenant_scope: &str,
        target_epoch: i64,
    ) -> Result<Option<FastWeightSnapshotMeta>> {
        let Some(engine) = &self.engine else {
            return Ok(None);
        };
        let body = if body_id.trim().is_empty() {
            compute_body_id()
        } else {
            body_id.trim().to_string()
        };
        let trace_id = format!("spi-rb-{}", uuid::Uuid::new_v4());
        let outcome = engine.rollback_fast_weight_to_epoch(&body, tenant_scope, target_epoch, None, &trace_id)?;
        Ok(outcome.restored_snapshot.map(pg_snapshot_to_spi))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aud014_pg_tx_fallback_excludes_unrecallable_memories() {
        let storage = Storage::open_in_memory().expect("in_memory");
        let make = |id: &str, trust: &str, tags: Vec<String>, content: &str| MemoryRecord {
            id: id.to_string(),
            memory_type: "fact".to_string(),
            content: content.to_string(),
            summary: Some(content.to_string()),
            source_agent: None,
            source_session: None,
            tags,
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "observed".to_string(),
            confidence: 0.9,
            trust_level: trust.to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage
            .insert_memory(&make("m-ok", "high", vec![], "alpha pg_tx clean fact"))
            .expect("insert ok");
        storage
            .insert_memory(&make("m-low", "low", vec![], "alpha pg_tx low trust"))
            .expect("insert low");
        storage
            .insert_memory(&make(
                "m-quar",
                "high",
                vec!["quarantined".to_string()],
                "alpha pg_tx quarantined",
            ))
            .expect("insert quar");

        let adapter = PgTxMemoryAdapter::connect_or_fallback(
            PgTxAdapterConfig {
                pg_url: String::new(),
                fallback_to_sqlite: true,
                ..Default::default()
            },
            storage,
        )
        .expect("fallback adapter");

        let snap = adapter
            .search_tx("alpha", &TxSearchOptions::default())
            .expect("fallback search");
        assert!(snap.fallback_active);
        assert_eq!(snap.hits.len(), 1);
        assert_eq!(snap.hits[0].fact_key, "m-ok");
    }

    #[test]
    fn test_aud035_memory_filter_source_session_isolation() {
        let storage = Storage::open_in_memory().expect("mem");
        let make = |id: &str, session: &str, content: &str| MemoryRecord {
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: Some(content.to_string()),
            source_agent: Some("agent-a".to_string()),
            source_session: Some(session.to_string()),
            tags: vec![],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "test".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage
            .insert_memory(&make("m-s1", "sess-1", "session one isolation decision"))
            .expect("insert s1");
        storage
            .insert_memory(&make("m-s2", "sess-2", "session two isolation decision"))
            .expect("insert s2");

        let adapter = PgTxMemoryAdapter::connect_or_fallback(
            PgTxAdapterConfig {
                pg_url: String::new(),
                fallback_to_sqlite: true,
                ..Default::default()
            },
            storage,
        )
        .expect("fallback adapter");

        let ctx = adapter.get_context("sess-1").expect("ctx");
        assert!(
            ctx.key_decisions
                .iter()
                .all(|m| m.source_session.as_deref() == Some("sess-1"))
        );
        assert_eq!(ctx.key_decisions.len(), 1);
        assert_eq!(ctx.key_decisions[0].id, "m-s1");
    }

    #[test]
    fn sqlite_fallback_honors_include_history_and_reports_real_status() {
        let storage = Storage::open_in_memory().expect("mem storage");
        let make = |id: &str, status: &str, content: &str, fact_key: &str| MemoryRecord {
            id: id.to_string(),
            memory_type: "fact".to_string(),
            content: content.to_string(),
            summary: Some(content.to_string()),
            source_agent: Some("agent-a".to_string()),
            source_session: Some("sess-h".to_string()),
            tags: vec![format!("fact_key:{fact_key}")],
            weight: 1.0,
            pinned: false,
            status: status.to_string(),
            embedding: vec![],
            provenance: "test".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage
            .insert_memory(&make("m-old", "outdated", "billing backend sqlite legacy", "billing_db"))
            .expect("insert old");
        storage
            .insert_memory(&make("m-new", "active", "billing backend duckdb current", "billing_db"))
            .expect("insert new");

        let adapter = PgTxMemoryAdapter::connect_or_fallback(
            PgTxAdapterConfig {
                pg_url: String::new(),
                fallback_to_sqlite: true,
                ..Default::default()
            },
            storage,
        )
        .expect("fallback adapter");

        let active_only = adapter
            .search_tx(
                "billing",
                &TxSearchOptions {
                    include_history: false,
                    limit: 10,
                    ..Default::default()
                },
            )
            .expect("active only");
        assert!(active_only.hits.iter().all(|h| h.embedding_status != "outdated"));

        let with_hist = adapter
            .search_tx(
                "billing",
                &TxSearchOptions {
                    include_history: true,
                    limit: 10,
                    ..Default::default()
                },
            )
            .expect("with history");
        let old_hit = with_hist
            .hits
            .iter()
            .find(|h| h.content.contains("sqlite legacy"))
            .expect("outdated history must be included");
        assert_eq!(old_hit.embedding_status, "outdated");
        assert_eq!(old_hit.evidence_tier, "L3_SQLITE_FALLBACK");
        assert_eq!(old_hit.fact_key, "billing_db");
    }
}
