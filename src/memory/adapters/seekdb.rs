//! OceanBase SeekDB 事务级海马体与单引擎混合检索适配器 (`SeekDbMemoryAdapter`)
//!
//! 桥接 `contrib/mem_seekdb`（`ext-mem-seekdb`）与旗舰 `MemoryProvider` / `TxMemoryProvider` SPI：
//! - 写前强制经 `SecretRedactor` 脱敏与 `PromptInjectionScanner` 清洗；
//! - SeekDB 不可达时依据 `fallback_to_sqlite` 自动无损降级至本地 `BuiltinMemoryProvider` 并记脱敏审计告警；
//! - 多租户镜像严格限定仅镜像与 `tenant_scope` 匹配的宿主租户记录，防止跨租户串污本地 SQLite。

use std::collections::HashMap;

use anyhow::Result;
use chrono::Utc;
use ext_mem_seekdb::{
    redact_seekdb_url, SeekDbConfig, SeekDbEventRow, SeekDbTxEngine, SeekDbWriteInput,
};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::body::manifest::compute_body_id;
use crate::memory::builtin_provider::BuiltinMemoryProvider;
use crate::memory::spi::{
    EvictCriteria, MemoryFilter, MemoryItem, MemoryProvider, SessionContext, TxEvidenceTier,
    TxMemoryEvent, TxMemoryProvider, TxMemorySnapshot, TxMemoryWriteInput, TxProviderHealth,
    TxSearchOptions, TxWriteOutcome,
};
use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};
use crate::storage::models::MemoryRecord;
use crate::storage::Storage;

/// 为 SeekDB 事务记忆的本地 SQLite 镜像生成确定性且无碰撞的 ID。
pub fn seekdb_mirror_memory_id(fact_key: &str) -> String {
    let prefix: String = fact_key
        .chars()
        .take(24)
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let digest = crate::benchmark::provenance::sha256_hex(fact_key);
    format!("seekdb-{}-{}", prefix, &digest[..24])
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

/// `SeekDbMemoryAdapter` 连接与降级配置。
#[derive(Clone)]
pub struct SeekDbAdapterConfig {
    pub seekdb_url: String,
    pub pool_size: usize,
    pub tenant_scope: String,
    pub vector_dim: usize,
    pub hybrid_alpha: f32,
    pub fallback_to_sqlite: bool,
    pub mirror_writes_to_sqlite: bool,
}

impl std::fmt::Debug for SeekDbAdapterConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeekDbAdapterConfig")
            .field(
                "seekdb_url",
                &if self.seekdb_url.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("pool_size", &self.pool_size)
            .field("tenant_scope", &self.tenant_scope)
            .field("vector_dim", &self.vector_dim)
            .field("hybrid_alpha", &self.hybrid_alpha)
            .field("fallback_to_sqlite", &self.fallback_to_sqlite)
            .field("mirror_writes_to_sqlite", &self.mirror_writes_to_sqlite)
            .finish()
    }
}

impl Default for SeekDbAdapterConfig {
    fn default() -> Self {
        Self {
            seekdb_url: String::new(),
            pool_size: 8,
            tenant_scope: "default".to_string(),
            vector_dim: 0,
            hybrid_alpha: 0.5,
            fallback_to_sqlite: true,
            mirror_writes_to_sqlite: true,
        }
    }
}

/// OceanBase SeekDB 事务级记忆适配器（支持自动无损降级为本地 SQLite）。
pub struct SeekDbMemoryAdapter {
    engine: Option<SeekDbTxEngine>,
    fallback: BuiltinMemoryProvider,
    storage: Storage,
    config: SeekDbAdapterConfig,
    fallback_reason: Option<String>,
}

impl SeekDbMemoryAdapter {
    /// 连接 SeekDB；若不可达且允许降级则无缝切回本地 SQLite。
    pub fn connect_or_fallback(config: SeekDbAdapterConfig, storage: Storage) -> Result<Self> {
        let fallback = BuiltinMemoryProvider::new(storage.clone());
        let resolved_url = if !config.seekdb_url.trim().is_empty() {
            config.seekdb_url.trim().to_string()
        } else {
            std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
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
                    fallback_reason: Some(
                        "未配置 memory.seekdb_url，已自动降级至本地 SQLite 引擎".to_string(),
                    ),
                });
            }
            anyhow::bail!("memory.provider='seekdb' 未配置 seekdb_url 且禁止降级");
        }

        let mut cfg = SeekDbConfig::new(resolved_url.clone());
        cfg.pool_size = config.pool_size.clamp(1, 64);
        cfg.tenant_scope = if config.tenant_scope.trim().is_empty() {
            "default".to_string()
        } else {
            config.tenant_scope.trim().to_string()
        };
        cfg.vector_dim = config.vector_dim;
        cfg.hybrid_alpha = if config.hybrid_alpha.is_finite() {
            config.hybrid_alpha.clamp(0.0, 1.0)
        } else {
            0.5
        };

        match SeekDbTxEngine::connect(cfg) {
            Ok(engine) => Ok(Self {
                engine: Some(engine),
                fallback,
                storage,
                config,
                fallback_reason: None,
            }),
            Err(err) if config.fallback_to_sqlite => {
                let redacted_url = redact_seekdb_url(&resolved_url);
                let safe_err = SecretRedactor::redact_single_line(&err.to_string());
                let reason = format!(
                    "SeekDB 事务记忆不可达 ({})，已自动降级 SQLite: {}",
                    redacted_url, safe_err
                );
                eprintln!("[SeekDB][WARN] {}", reason);
                AuditLogger::record_best_effort(
                    &storage,
                    AuditEventInput::out_of_agent(
                        "memory_adapter",
                        "seekdb_memory",
                        "memory_op",
                        "fallback_to_sqlite",
                    )
                    .with_target("memory_provider", "seekdb")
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

    pub fn is_seekdb_active(&self) -> bool {
        self.engine.is_some()
    }

    pub fn engine(&self) -> Option<&SeekDbTxEngine> {
        self.engine.as_ref()
    }

    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    /// 将本地 SQLite 活跃记忆同步入 SeekDB 双时态事件表。
    pub fn sync_sqlite_to_seekdb(&self, limit: usize) -> Result<usize> {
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
            let _out = self.append_with_engine(engine, &input)?;
            synced += 1;
        }
        Ok(synced)
    }

    /// 将 SeekDB 当前宿主租户活跃记忆镜像回本地 SQLite（离线降级零断层）。
    pub fn sync_seekdb_to_sqlite(&self, limit: usize) -> Result<usize> {
        let Some(engine) = &self.engine else {
            return Ok(0);
        };
        let snap = engine.search(
            "",
            &self.config.tenant_scope,
            limit.clamp(1, 5000),
            None,
            false,
            None,
        )?;
        let mut synced = 0usize;
        for row in snap.hits {
            let mem_id = seekdb_mirror_memory_id(&row.fact_key);
            let prev = self.storage.get_memory_by_id(&mem_id)?;
            if prev.as_ref().is_some_and(should_block_sync_resurrection) {
                continue;
            }
            let rec = MemoryRecord {
                provenance: "seekdb:sync".to_string(),
                confidence: row.salience_score.clamp(0.0, 1.0),
                trust_level: "medium".to_string(),
                expires_at: prev.as_ref().and_then(|p| p.expires_at.clone()),
                last_verified_at: Some(Utc::now().to_rfc3339()),
                contradiction_refs: prev
                    .as_ref()
                    .map(|p| p.contradiction_refs.clone())
                    .unwrap_or_default(),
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
                source_agent: Some("seekdb_sync".to_string()),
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

    fn sanitize_input(input: &TxMemoryWriteInput) -> SeekDbWriteInput {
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

        SeekDbWriteInput {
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
        engine: &SeekDbTxEngine,
        input: &TxMemoryWriteInput,
    ) -> Result<TxWriteOutcome> {
        let sanitized = Self::sanitize_input(input);
        let res = engine.append_event(&sanitized)?;
        let effective_scope = if sanitized.tenant_scope.trim().is_empty() {
            self.config.tenant_scope.as_str()
        } else {
            sanitized.tenant_scope.trim()
        };

        // 仅镜像与当前宿主配置 tenant_scope 一致的记录，严防跨租户写入污染宿主 SQLite
        if self.config.mirror_writes_to_sqlite && effective_scope == self.config.tenant_scope {
            let mem_id = seekdb_mirror_memory_id(&sanitized.fact_key);
            let prev = self.storage.get_memory_by_id(&mem_id).ok().flatten();
            let preserve_quarantine = prev.as_ref().is_some_and(should_block_sync_resurrection);
            let mirror_rec = if let Some(p) = prev.filter(|_| preserve_quarantine) {
                let mut kept = p;
                kept.content = sanitized.content.clone();
                kept.summary = sanitized.summary.clone();
                kept.source_agent = sanitized.source_agent.clone().or(kept.source_agent);
                kept.source_session = sanitized.source_session.clone().or(kept.source_session);
                kept.last_verified_at = Some(Utc::now().to_rfc3339());
                kept
            } else {
                MemoryRecord {
                    provenance: "seekdb:mirror".to_string(),
                    confidence: sanitized.salience_score.clamp(0.0, 1.0),
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: Some(Utc::now().to_rfc3339()),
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
                eprintln!(
                    "[SeekDB][WARN] SQLite 本地镜像写入失败（不影响 SeekDB 主事务）: {}",
                    e
                );
            }
        }

        AuditLogger::record_best_effort(
            &self.storage,
            AuditEventInput::in_agent("memory", "memory_op", "seekdb_append")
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

fn convert_row(row: SeekDbEventRow) -> TxMemoryEvent {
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
        id: format!("seekdb-ev-{}", ev.event_id),
        memory_type: ev.memory_type,
        content: ev.content,
        summary: ev.summary,
        tags: ev.tags,
        source_agent: Some("seekdb".to_string()),
        source_session: None,
        created_at: ev.created_at,
        score: ev.score,
        extra,
    }
}

impl MemoryProvider for SeekDbMemoryAdapter {
    fn provider_name(&self) -> &'static str {
        if self.engine.is_some() {
            "seekdb"
        } else {
            "seekdb_fallback_sqlite"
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
        let snap = engine.search(query, &self.config.tenant_scope, limit, None, false, None)?;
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
        Ok(format!("seekdb-ev-{}@epoch:{}", out.event_id, out.tx_epoch))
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
        self.fallback.evict(criteria)
    }
}

impl TxMemoryProvider for SeekDbMemoryAdapter {
    fn append_tx_event(&self, input: &TxMemoryWriteInput) -> Result<TxWriteOutcome> {
        if let Some(engine) = &self.engine {
            return self.append_with_engine(engine, input);
        }
        let rec = MemoryRecord {
            provenance: "seekdb:fallback".to_string(),
            confidence: input.salience_score.clamp(0.0, 1.0),
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: Some(Utc::now().to_rfc3339()),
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
            let sanitized_key = fact_key.replace(':', "_");
            for local_id in [
                seekdb_mirror_memory_id(fact_key),
                format!("fallback-{}", sanitized_key),
            ] {
                if let Err(e) = self.storage.update_memory_status(&local_id, "archived") {
                    eprintln!(
                        "[SeekDB][WARN] 归档 SQLite 镜像记录 '{}' 失败: {}",
                        local_id, e
                    );
                }
            }
        }
        Ok(count)
    }

    fn search_tx(&self, query: &str, opts: &TxSearchOptions) -> Result<TxMemorySnapshot> {
        if let Some(engine) = &self.engine {
            let scope = if opts.tenant_scope.trim().is_empty() {
                self.config.tenant_scope.as_str()
            } else {
                opts.tenant_scope.trim()
            };
            let snap = engine.search(
                query,
                scope,
                opts.limit,
                opts.as_of_epoch,
                opts.include_history,
                None,
            )?;
            return Ok(TxMemorySnapshot {
                snapshot_epoch: snap.snapshot_epoch,
                backend: snap.search_mode,
                fallback_active: false,
                hits: snap.hits.into_iter().map(convert_row).collect(),
            });
        }

        // SQLite 降级快照检索
        let items = self.fallback.search(query, opts.limit, None)?;
        let hits = items
            .into_iter()
            .enumerate()
            .map(|(i, m)| TxMemoryEvent {
                event_id: i as i64 + 1,
                body_id: compute_body_id(),
                tenant_scope: opts.tenant_scope.clone(),
                fact_key: m.id,
                memory_type: m.memory_type,
                content: m.content,
                summary: m.summary,
                tags: m.tags,
                evidence_tier: "L3_SEMANTIC".to_string(),
                evidence_sha256: String::new(),
                valid_from: m.created_at.clone(),
                valid_to: None,
                tx_epoch: 0,
                embedding_status: "sqlite_fallback".to_string(),
                salience_score: m.score.unwrap_or(0.5) as f32,
                consolidation_st: "raw".to_string(),
                created_at: m.created_at,
                score: m.score,
            })
            .collect();
        Ok(TxMemorySnapshot {
            snapshot_epoch: 0,
            backend: "seekdb_fallback_sqlite".to_string(),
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
            return Ok(Vec::new());
        };
        let scope = if tenant_scope.trim().is_empty() {
            self.config.tenant_scope.as_str()
        } else {
            tenant_scope.trim()
        };
        let rows = engine.fact_history(body_id, scope, fact_key, limit)?;
        Ok(rows.into_iter().map(convert_row).collect())
    }

    fn current_tx_epoch(&self) -> Result<i64> {
        match &self.engine {
            Some(engine) => engine.current_epoch(),
            None => Ok(0),
        }
    }

    fn tx_health(&self) -> Result<TxProviderHealth> {
        match &self.engine {
            Some(engine) => {
                let st = engine.status()?;
                Ok(TxProviderHealth {
                    provider: "seekdb".to_string(),
                    connected: st.connected,
                    fallback_active: st.fallback_active,
                    current_epoch: st.current_epoch,
                    active_events: st.active_events,
                    tombstoned_events: st.tombstoned_events,
                    active_segments: st.active_segments,
                    deleted_segments: st.deleted_segments,
                    pool_size: st.pool_size,
                    vector_backend: st.vector_backend,
                    server_version: st.server_version,
                    detail: st.detail,
                })
            }
            None => Ok(TxProviderHealth {
                provider: "seekdb_fallback_sqlite".to_string(),
                connected: false,
                fallback_active: true,
                current_epoch: 0,
                active_events: 0,
                tombstoned_events: 0,
                active_segments: 0,
                deleted_segments: 0,
                pool_size: self.config.pool_size,
                vector_backend: if self.config.vector_dim > 0 {
                    format!("seekdb_hnsw_vsag({})", self.config.vector_dim)
                } else {
                    "none".to_string()
                },
                server_version: None,
                detail: self
                    .fallback_reason
                    .clone()
                    .unwrap_or_else(|| "SeekDB 未连接".to_string()),
            }),
        }
    }
}
