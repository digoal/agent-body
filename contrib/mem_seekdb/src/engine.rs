//! OceanBase SeekDB 事务级双时态海马体核心引擎（ACID + FULLTEXT + HNSW Vector）。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use mysql::prelude::Queryable;
use mysql::{params, Opts, OptsBuilder, Pool, PooledConn, Row, TxOpts};
use serde::{Deserialize, Serialize};

use crate::schema::{
    compute_evidence_sha256, deterministic_feature_vector, epoch_seq_ddl, events_table_ddl,
    format_vector_literal, fulltext_index_default_ddl, fulltext_index_ik_ddl, parse_embedding_ref,
    redact_seekdb_url, segments_table_ddl, validate_seekdb_url, vector_index_hnsw_ddl,
};

/// SeekDB 事务级记忆引擎配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeekDbConfig {
    pub seekdb_url: String,
    pub pool_size: usize,
    pub tenant_scope: String,
    /// `0` 表示仅使用 FULLTEXT + 关系索引；`> 0` 表示启用 SeekDB 原生 `VECTOR(dim)` + HNSW 索引。
    pub vector_dim: usize,
    /// Hybrid Search 中向量路相对权重 `[0.0, 1.0]`，文本路权重为 `1.0 - hybrid_alpha`。
    pub hybrid_alpha: f32,
    pub max_occ_retries: u32,
}

impl SeekDbConfig {
    pub fn new(seekdb_url: impl Into<String>) -> Self {
        Self {
            seekdb_url: seekdb_url.into(),
            pool_size: 8,
            tenant_scope: "default".to_string(),
            vector_dim: 0,
            hybrid_alpha: 0.5,
            max_occ_retries: 16,
        }
    }
}

/// 写入双时态记忆事件输入载荷。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeekDbWriteInput {
    pub body_id: String,
    pub tenant_scope: String,
    pub fact_key: String,
    pub memory_type: String,
    pub evidence_tier: String,
    pub content: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub salience_score: f32,
    pub expected_epoch: Option<i64>,
    pub source_agent: Option<String>,
    pub source_session: Option<String>,
    pub embedding_ref: Option<String>,
}

/// 写穿事务提交结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeekDbWriteResult {
    pub event_id: i64,
    pub tx_epoch: i64,
    pub superseded_event_id: Option<i64>,
    pub retries: u32,
    pub evidence_sha256: String,
}

/// 双时态记忆事件视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeekDbEventRow {
    pub event_id: i64,
    pub body_id: String,
    pub tenant_scope: String,
    pub fact_key: String,
    pub memory_type: String,
    pub evidence_tier: String,
    pub content: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub evidence_sha256: String,
    pub valid_from: String,
    pub valid_to: Option<String>,
    pub tx_epoch: i64,
    pub embedding_status: String,
    pub salience_score: f32,
    pub consolidation_st: String,
    pub created_at: String,
    pub score: Option<f64>,
}

/// 双时态检索快照结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeekDbSnapshot {
    pub snapshot_epoch: i64,
    pub search_mode: String,
    pub hits: Vec<SeekDbEventRow>,
}

/// SeekDB 引擎健康与能力状态。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeekDbStatus {
    pub connected: bool,
    pub fallback_active: bool,
    pub current_epoch: i64,
    pub active_events: i64,
    pub tombstoned_events: i64,
    pub active_segments: i64,
    pub deleted_segments: i64,
    pub pool_size: usize,
    pub vector_backend: String,
    pub fts_backend: String,
    pub server_version: Option<String>,
    pub detail: String,
}

/// OceanBase SeekDB 事务级记忆引擎。
pub struct SeekDbTxEngine {
    pool: Pool,
    config: SeekDbConfig,
    server_version: Option<String>,
    vector_enabled: bool,
    fts_backend: String,
    vector_backend: String,
}

impl std::fmt::Debug for SeekDbTxEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeekDbTxEngine")
            .field("seekdb_url", &redact_seekdb_url(&self.config.seekdb_url))
            .field("pool_size", &self.config.pool_size)
            .field("tenant_scope", &self.config.tenant_scope)
            .field("vector_dim", &self.config.vector_dim)
            .field("fts_backend", &self.fts_backend)
            .field("vector_backend", &self.vector_backend)
            .field("server_version", &self.server_version)
            .finish()
    }
}

impl SeekDbTxEngine {
    /// 连接 SeekDB，自动建库、建表并探测全文/向量索引能力。
    pub fn connect(config: SeekDbConfig) -> Result<Self> {
        validate_seekdb_url(&config.seekdb_url)?;
        if config.vector_dim > 4096 {
            anyhow::bail!("seekdb.vector_dim ({}) 不能超过 4096", config.vector_dim);
        }
        let redacted = redact_seekdb_url(&config.seekdb_url);
        let opts = Opts::from_url(config.seekdb_url.trim())
            .with_context(|| format!("解析 seekdb_url 失败: {}", redacted))?;

        let db_name_opt = opts.get_db_name().map(str::to_string);
        if let Some(ref db_name) = db_name_opt {
            if !db_name.is_empty() {
                validate_identifier(db_name)?;
                ensure_database_exists(&opts, db_name)
                    .with_context(|| format!("初始化 SeekDB 数据库 '{}' 失败 ({})", db_name, redacted))?;
            }
        }

        let pool = Pool::new(opts)
            .with_context(|| format!("创建 SeekDB 连接池失败: {}", redacted))?;

        let mut conn = pool
            .get_conn()
            .with_context(|| format!("连接 SeekDB 失败: {}", redacted))?;

        let server_version: Option<String> = conn.query_first("SELECT VERSION()").ok().flatten();
        let (fts_backend, vector_enabled, vector_backend) =
            bootstrap_schema(&mut conn, config.vector_dim)?;
        drop(conn);

        Ok(Self {
            pool,
            config,
            server_version,
            vector_enabled,
            fts_backend,
            vector_backend,
        })
    }

    pub fn config(&self) -> &SeekDbConfig {
        &self.config
    }

    pub fn vector_enabled(&self) -> bool {
        self.vector_enabled
    }

    pub fn fts_backend(&self) -> &str {
        &self.fts_backend
    }

    pub fn vector_backend(&self) -> &str {
        &self.vector_backend
    }

    fn effective_scope<'a>(&'a self, requested: &'a str) -> &'a str {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            if self.config.tenant_scope.trim().is_empty() {
                "default"
            } else {
                self.config.tenant_scope.trim()
            }
        } else {
            trimmed
        }
    }

    /// 单事务写穿：行锁递增纪元 + 乐观锁 `expected_epoch` 校验 + 截断旧有效窗 + 标旧段失效 + 插入新事件与检索段。
    pub fn append_event(&self, input: &SeekDbWriteInput) -> Result<SeekDbWriteResult> {
        let scope = self.effective_scope(&input.tenant_scope).to_string();
        let fact_key = input.fact_key.trim();
        if fact_key.is_empty() {
            anyhow::bail!("fact_key 不能为空");
        }
        let content = input.content.as_str();
        let tags_json = serde_json::to_string(&input.tags).unwrap_or_else(|_| "[]".to_string());
        let tags_text = input.tags.join(" ");
        let sha = compute_evidence_sha256(&input.body_id, &scope, fact_key, content);
        let now_str = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();

        let vec_literal_opt = if self.vector_enabled && self.config.vector_dim > 0 {
            let vec = parse_embedding_ref(input.embedding_ref.as_deref(), self.config.vector_dim)
                .unwrap_or_else(|| {
                    let combined = format!("{}\n{}", content, tags_text);
                    deterministic_feature_vector(&combined, self.config.vector_dim)
                });
            Some(format_vector_literal(&vec))
        } else {
            None
        };
        let embedding_status = if vec_literal_opt.is_some() {
            "ready"
        } else {
            "fts_only"
        };

        let max_retries = self.config.max_occ_retries.max(1);
        for attempt in 0..max_retries {
            match self.try_append_once(
                input,
                &scope,
                fact_key,
                &tags_json,
                &tags_text,
                &sha,
                &now_str,
                vec_literal_opt.as_deref(),
                embedding_status,
                attempt,
            ) {
                Ok(res) => return Ok(res),
                Err(err) if is_retryable_lock_error(&err) && attempt + 1 < max_retries => {
                    let backoff_ms = 2u64 * (1u64 << attempt.min(5));
                    std::thread::sleep(Duration::from_millis(backoff_ms));
                }
                Err(err) => return Err(err),
            }
        }
        Err(anyhow!("SeekDB 写穿事务超过最大重试次数 ({})", max_retries))
    }

    #[allow(clippy::too_many_arguments)]
    fn try_append_once(
        &self,
        input: &SeekDbWriteInput,
        scope: &str,
        fact_key: &str,
        tags_json: &str,
        tags_text: &str,
        sha: &str,
        now_str: &str,
        vec_literal: Option<&str>,
        embedding_status: &str,
        retries: u32,
    ) -> Result<SeekDbWriteResult> {
        let mut conn = self.pool.get_conn().context("获取 SeekDB 连接失败")?;
        let mut tx = conn
            .start_transaction(TxOpts::default())
            .context("开启 SeekDB 事务失败")?;

        // 1. 锁定纪元序列行，保证严格单调 tx_epoch 并串行化同库写入窗口
        let current_epoch: i64 = tx
            .query_first("SELECT current_epoch FROM ext_mem_seekdb__epoch_seq WHERE id = 1 FOR UPDATE")?
            .unwrap_or(0);

        // 2. 查当前 (tenant_scope, fact_key) 活跃事件
        let active_opt: Option<(i64, i64)> = tx.exec_first(
            "SELECT event_id, tx_epoch FROM ext_mem_seekdb__events \
             WHERE tenant_scope = :scope AND fact_key = :fk \
               AND valid_to IS NULL AND tombstoned = 0 \
             ORDER BY tx_epoch DESC LIMIT 1 FOR UPDATE",
            params! {
                "scope" => scope,
                "fk" => fact_key,
            },
        )?;
        let (superseded_event_id, active_epoch) = match active_opt {
            Some((eid, ep)) => (Some(eid), ep),
            None => (None, 0),
        };

        // 3. 乐观锁 CAS 校验
        if let Some(expected) = input.expected_epoch {
            if expected != active_epoch {
                if let Err(rb_err) = tx.rollback() {
                    eprintln!("[SeekDB][WARN] 乐观锁冲突回滚失败: {rb_err}");
                }
                anyhow::bail!(
                    "MVCC_EPOCH_CONFLICT: fact_key='{}' 期望纪元 expected_epoch={}，但当前活跃纪元为 {} (tenant_scope='{}')",
                    fact_key,
                    expected,
                    active_epoch,
                    scope
                );
            }
        }

        // 4. 递增全局逻辑纪元
        let next_epoch = current_epoch + 1;
        tx.exec_drop(
            "UPDATE ext_mem_seekdb__epoch_seq SET current_epoch = :ep WHERE id = 1",
            params! { "ep" => next_epoch },
        )?;

        // 5. 写穿关闭旧事件有效窗并标旧检索段失效
        if let Some(old_id) = superseded_event_id {
            tx.exec_drop(
                "UPDATE ext_mem_seekdb__events SET valid_to = :now_ts WHERE event_id = :eid",
                params! { "now_ts" => now_str, "eid" => old_id },
            )?;
            tx.exec_drop(
                "UPDATE ext_mem_seekdb__segments SET is_deleted = 1 WHERE event_id = :eid AND tenant_scope = :scope",
                params! { "eid" => old_id, "scope" => scope },
            )?;
        }

        // 6. 插入新双时态事件
        tx.exec_drop(
            "INSERT INTO ext_mem_seekdb__events (\
                body_id, tenant_scope, fact_key, memory_type, evidence_tier, \
                content, summary, tags_json, evidence_sha256, valid_from, valid_to, \
                tx_epoch, tombstoned, embedding_status, salience_score, consolidation_st, \
                source_agent, source_session, embedding_ref, created_at\
            ) VALUES (\
                :body_id, :scope, :fk, :mtype, :tier, \
                :content, :summary, :tags_json, :sha, :now_ts, NULL, \
                :ep, 0, :emb_st, :sal, 'raw', \
                :src_agent, :src_sess, :emb_ref, :now_ts\
            )",
            params! {
                "body_id" => input.body_id.as_str(),
                "scope" => scope,
                "fk" => fact_key,
                "mtype" => input.memory_type.as_str(),
                "tier" => input.evidence_tier.as_str(),
                "content" => input.content.as_str(),
                "summary" => input.summary.as_deref(),
                "tags_json" => tags_json,
                "sha" => sha,
                "now_ts" => now_str,
                "ep" => next_epoch,
                "emb_st" => embedding_status,
                "sal" => f64::from(input.salience_score.clamp(0.0, 1.0)),
                "src_agent" => input.source_agent.as_deref(),
                "src_sess" => input.source_session.as_deref(),
                "emb_ref" => input.embedding_ref.as_deref(),
            },
        )?;
        let event_id = tx.last_insert_id().unwrap_or(0) as i64;

        // 7. 插入新活跃检索段（含原生 VECTOR 列）
        if let Some(vec_lit) = vec_literal {
            tx.exec_drop(
                "INSERT INTO ext_mem_seekdb__segments (\
                    event_id, tenant_scope, fact_key, memory_type, content, tags_text, \
                    salience_score, tx_epoch, is_deleted, embedding\
                ) VALUES (\
                    :eid, :scope, :fk, :mtype, :content, :tags_text, \
                    :sal, :ep, 0, :vec\
                )",
                params! {
                    "eid" => event_id,
                    "scope" => scope,
                    "fk" => fact_key,
                    "mtype" => input.memory_type.as_str(),
                    "content" => input.content.as_str(),
                    "tags_text" => tags_text,
                    "sal" => f64::from(input.salience_score.clamp(0.0, 1.0)),
                    "ep" => next_epoch,
                    "vec" => vec_lit,
                },
            )?;
        } else {
            tx.exec_drop(
                "INSERT INTO ext_mem_seekdb__segments (\
                    event_id, tenant_scope, fact_key, memory_type, content, tags_text, \
                    salience_score, tx_epoch, is_deleted\
                ) VALUES (\
                    :eid, :scope, :fk, :mtype, :content, :tags_text, \
                    :sal, :ep, 0\
                )",
                params! {
                    "eid" => event_id,
                    "scope" => scope,
                    "fk" => fact_key,
                    "mtype" => input.memory_type.as_str(),
                    "content" => input.content.as_str(),
                    "tags_text" => tags_text,
                    "sal" => f64::from(input.salience_score.clamp(0.0, 1.0)),
                    "ep" => next_epoch,
                },
            )?;
        }

        tx.commit().context("提交 SeekDB 写穿事务失败")?;
        Ok(SeekDbWriteResult {
            event_id,
            tx_epoch: next_epoch,
            superseded_event_id,
            retries,
            evidence_sha256: sha.to_string(),
        })
    }

    /// 合规墓碑化：关闭有效窗 + 标 `tombstoned=1` + 失效检索段（确保 0% 僵尸召回）。
    pub fn tombstone_fact(
        &self,
        _body_id: &str,
        tenant_scope: &str,
        fact_key: &str,
        _reason: &str,
    ) -> Result<u64> {
        let scope = self.effective_scope(tenant_scope);
        let fk = fact_key.trim();
        if fk.is_empty() {
            return Ok(0);
        }
        let now_str = Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
        let mut conn = self.pool.get_conn().context("获取 SeekDB 连接失败")?;
        let mut tx = conn.start_transaction(TxOpts::default())?;

        let ids: Vec<i64> = tx.exec(
            "SELECT event_id FROM ext_mem_seekdb__events \
             WHERE tenant_scope = :scope AND fact_key = :fk \
               AND tombstoned = 0 AND valid_to IS NULL",
            params! { "scope" => scope, "fk" => fk },
        )?;
        if ids.is_empty() {
            tx.commit()?;
            return Ok(0);
        }

        let next_epoch: i64 = tx
            .query_first("SELECT current_epoch FROM ext_mem_seekdb__epoch_seq WHERE id = 1 FOR UPDATE")?
            .unwrap_or(0)
            + 1;
        tx.exec_drop(
            "UPDATE ext_mem_seekdb__epoch_seq SET current_epoch = :ep WHERE id = 1",
            params! { "ep" => next_epoch },
        )?;

        for eid in &ids {
            tx.exec_drop(
                "UPDATE ext_mem_seekdb__events \
                 SET valid_to = :now_ts, tombstoned = 1 \
                 WHERE event_id = :eid AND tenant_scope = :scope",
                params! { "now_ts" => &now_str, "eid" => eid, "scope" => scope },
            )?;
            tx.exec_drop(
                "UPDATE ext_mem_seekdb__segments \
                 SET is_deleted = 1 \
                 WHERE event_id = :eid AND tenant_scope = :scope",
                params! { "eid" => eid, "scope" => scope },
            )?;
        }
        tx.commit()?;
        Ok(ids.len() as u64)
    }

    /// 支持双时态 `as_of_epoch`、`include_history` 以及单引擎 FULLTEXT + HNSW Vector RRF 混合检索。
    pub fn search(
        &self,
        query: &str,
        tenant_scope: &str,
        limit: usize,
        as_of_epoch: Option<i64>,
        include_history: bool,
        query_embedding: Option<&[f32]>,
    ) -> Result<SeekDbSnapshot> {
        let scope = self.effective_scope(tenant_scope);
        let lim = limit.clamp(1, 500);
        let trimmed_q = query.trim();
        let mut conn = self.pool.get_conn().context("获取 SeekDB 连接失败")?;
        let snapshot_epoch: i64 = conn
            .query_first("SELECT current_epoch FROM ext_mem_seekdb__epoch_seq WHERE id = 1")?
            .unwrap_or(0);

        // 双时态快照或历史检索直查事件账本
        if as_of_epoch.is_some() || include_history || trimmed_q.is_empty() {
            let hits = query_events_bitemporal(
                &mut conn,
                scope,
                trimmed_q,
                as_of_epoch,
                include_history,
                lim,
            )?;
            return Ok(SeekDbSnapshot {
                snapshot_epoch: as_of_epoch.unwrap_or(snapshot_epoch),
                search_mode: if as_of_epoch.is_some() {
                    "seekdb_bitemporal_snapshot".to_string()
                } else {
                    "seekdb_events_scan".to_string()
                },
                hits,
            });
        }

        // 当前态单引擎混合检索：FULLTEXT (+ LIKE 短词补召回) + 原生 HNSW Vector
        let cand_lim = (lim * 4).clamp(20, 200);
        let mut fts_ranks: HashMap<i64, usize> = HashMap::new();
        let mut fts_used = false;
        let like_pat = format!("%{}%", trimmed_q);

        if self.fts_backend != "none" {
            let ft_sql = "SELECT event_id FROM ext_mem_seekdb__segments \
                          WHERE tenant_scope = :scope AND is_deleted = 0 \
                            AND MATCH(content, tags_text) AGAINST(:q IN NATURAL LANGUAGE MODE) \
                          LIMIT :lim";
            if let Ok(ids) = conn.exec::<i64, _, _>(
                ft_sql,
                params! { "scope" => scope, "q" => trimmed_q, "lim" => cand_lim },
            ) {
                fts_used = true;
                for (idx, eid) in ids.into_iter().enumerate() {
                    fts_ranks.entry(eid).or_insert(idx + 1);
                }
            }
        }

        // 精确子串补充（覆盖短 token、错误码与英文标识符）
        let like_ids: Vec<i64> = conn
            .exec(
                "SELECT event_id FROM ext_mem_seekdb__segments \
                 WHERE tenant_scope = :scope AND is_deleted = 0 \
                   AND (content LIKE :pat OR tags_text LIKE :pat OR fact_key LIKE :pat) \
                 ORDER BY tx_epoch DESC LIMIT :lim",
                params! { "scope" => scope, "pat" => &like_pat, "lim" => cand_lim },
            )
            .unwrap_or_default();
        let base_rank = fts_ranks.len();
        for (idx, eid) in like_ids.into_iter().enumerate() {
            fts_ranks.entry(eid).or_insert(base_rank + idx + 1);
        }

        let mut vec_ranks: HashMap<i64, usize> = HashMap::new();
        let mut vec_used = false;
        if self.vector_enabled && self.config.vector_dim > 0 {
            let q_vec = query_embedding
                .filter(|v| v.len() == self.config.vector_dim)
                .map(|v| v.to_vec())
                .unwrap_or_else(|| deterministic_feature_vector(trimmed_q, self.config.vector_dim));
            let vec_lit = format_vector_literal(&q_vec);
            let vec_sql = "SELECT event_id FROM ext_mem_seekdb__segments \
                           WHERE tenant_scope = :scope AND is_deleted = 0 AND embedding IS NOT NULL \
                           ORDER BY cosine_distance(embedding, :qvec) APPROXIMATE \
                           LIMIT :lim";
            let res = conn.exec::<i64, _, _>(
                vec_sql,
                params! { "scope" => scope, "qvec" => &vec_lit, "lim" => cand_lim },
            );
            let ids = match res {
                Ok(v) => Ok(v),
                Err(_) => conn.exec::<i64, _, _>(
                    "SELECT event_id FROM ext_mem_seekdb__segments \
                     WHERE tenant_scope = :scope AND is_deleted = 0 AND embedding IS NOT NULL \
                     ORDER BY cosine_distance(embedding, :qvec) ASC \
                     LIMIT :lim",
                    params! { "scope" => scope, "qvec" => &vec_lit, "lim" => cand_lim },
                ),
            };
            if let Ok(vids) = ids {
                vec_used = true;
                for (idx, eid) in vids.into_iter().enumerate() {
                    vec_ranks.entry(eid).or_insert(idx + 1);
                }
            }
        }

        // RRF 融合排序
        let alpha = f64::from(self.config.hybrid_alpha.clamp(0.0, 1.0));
        let text_w = 1.0 - alpha;
        let k = 60.0;
        let mut fused: HashMap<i64, f64> = HashMap::new();
        for (eid, r) in &fts_ranks {
            let w = if vec_used { text_w.max(0.05) } else { 1.0 };
            *fused.entry(*eid).or_insert(0.0) += w / (k + *r as f64);
        }
        for (eid, r) in &vec_ranks {
            let w = if fts_ranks.is_empty() { 1.0 } else { alpha.max(0.05) };
            *fused.entry(*eid).or_insert(0.0) += w / (k + *r as f64);
        }

        let mut ranked: Vec<(i64, f64)> = fused.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(lim);

        let mut hits = Vec::with_capacity(ranked.len());
        for (eid, score) in ranked {
            if let Some(mut row) = fetch_event_by_id(&mut conn, scope, eid)? {
                row.score = Some(score);
                hits.push(row);
            }
        }

        let search_mode = match (fts_used, vec_used) {
            (true, true) => "seekdb_hybrid_fts_hnsw",
            (true, false) => "seekdb_fts",
            (false, true) => "seekdb_hnsw",
            (false, false) => "seekdb_like",
        }
        .to_string();

        Ok(SeekDbSnapshot {
            snapshot_epoch,
            search_mode,
            hits,
        })
    }

    /// 查询单个 `fact_key` 的完整双时态版本演进链。
    pub fn fact_history(
        &self,
        _body_id: &str,
        tenant_scope: &str,
        fact_key: &str,
        limit: usize,
    ) -> Result<Vec<SeekDbEventRow>> {
        let scope = self.effective_scope(tenant_scope);
        let lim = limit.clamp(1, 500);
        let mut conn = self.pool.get_conn().context("获取 SeekDB 连接失败")?;
        let rows: Vec<Row> = conn.exec(
            "SELECT event_id, body_id, tenant_scope, fact_key, memory_type, evidence_tier, \
                    content, summary, tags_json, evidence_sha256, \
                    CAST(valid_from AS CHAR), CAST(valid_to AS CHAR), \
                    tx_epoch, embedding_status, salience_score, consolidation_st, \
                    CAST(created_at AS CHAR) \
             FROM ext_mem_seekdb__events \
             WHERE tenant_scope = :scope AND fact_key = :fk \
             ORDER BY tx_epoch DESC LIMIT :lim",
            params! { "scope" => scope, "fk" => fact_key.trim(), "lim" => lim },
        )?;
        Ok(rows.into_iter().filter_map(row_to_event).collect())
    }

    /// O(1) 获取当前全局逻辑纪元号。
    pub fn current_epoch(&self) -> Result<i64> {
        let mut conn = self.pool.get_conn().context("获取 SeekDB 连接失败")?;
        let ep: i64 = conn
            .query_first("SELECT current_epoch FROM ext_mem_seekdb__epoch_seq WHERE id = 1")?
            .unwrap_or(0);
        Ok(ep)
    }

    /// 返回连接池、全文/向量能力、事件/检索段统计信息。
    pub fn status(&self) -> Result<SeekDbStatus> {
        let started = Instant::now();
        let mut conn = self.pool.get_conn().context("获取 SeekDB 连接失败")?;
        let current_epoch: i64 = conn
            .query_first("SELECT current_epoch FROM ext_mem_seekdb__epoch_seq WHERE id = 1")?
            .unwrap_or(0);
        let active_events: i64 = conn
            .query_first(
                "SELECT COUNT(*) FROM ext_mem_seekdb__events WHERE valid_to IS NULL AND tombstoned = 0",
            )?
            .unwrap_or(0);
        let tombstoned_events: i64 = conn
            .query_first("SELECT COUNT(*) FROM ext_mem_seekdb__events WHERE tombstoned = 1")?
            .unwrap_or(0);
        let active_segments: i64 = conn
            .query_first("SELECT COUNT(*) FROM ext_mem_seekdb__segments WHERE is_deleted = 0")?
            .unwrap_or(0);
        let deleted_segments: i64 = conn
            .query_first("SELECT COUNT(*) FROM ext_mem_seekdb__segments WHERE is_deleted = 1")?
            .unwrap_or(0);

        Ok(SeekDbStatus {
            connected: true,
            fallback_active: false,
            current_epoch,
            active_events,
            tombstoned_events,
            active_segments,
            deleted_segments,
            pool_size: self.config.pool_size,
            vector_backend: self.vector_backend.clone(),
            fts_backend: self.fts_backend.clone(),
            server_version: self.server_version.clone(),
            detail: format!(
                "SeekDB 在线 (fts={}, vec={}, rtt={:.2}ms)",
                self.fts_backend,
                self.vector_backend,
                started.elapsed().as_secs_f64() * 1000.0
            ),
        })
    }
}

fn validate_identifier(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        anyhow::bail!("非法 SeekDB 数据库名 '{}'（仅允许字母/数字/下划线）", name);
    }
    Ok(())
}

fn ensure_database_exists(opts: &Opts, db_name: &str) -> Result<()> {
    let builder = OptsBuilder::from_opts(opts.clone()).db_name(None::<String>);
    let mut conn = mysql::Conn::new(builder)?;
    let ddl = format!("CREATE DATABASE IF NOT EXISTS `{}`", db_name);
    conn.query_drop(ddl)?;
    Ok(())
}

fn bootstrap_schema(conn: &mut PooledConn, vector_dim: usize) -> Result<(String, bool, String)> {
    conn.query_drop(epoch_seq_ddl())
        .context("创建 ext_mem_seekdb__epoch_seq 失败")?;
    conn.query_drop(
        "INSERT IGNORE INTO ext_mem_seekdb__epoch_seq (id, current_epoch) VALUES (1, 0)",
    )?;
    conn.query_drop(events_table_ddl())
        .context("创建 ext_mem_seekdb__events 失败")?;
    conn.query_drop(segments_table_ddl(vector_dim))
        .context("创建 ext_mem_seekdb__segments 失败")?;

    // 探测或创建 FULLTEXT 索引（优先 SeekDB IK 中文分词器）
    let existing_ft: Option<i64> = conn
        .query_first(
            "SELECT COUNT(*) FROM information_schema.statistics \
             WHERE table_schema = DATABASE() \
               AND table_name = 'ext_mem_seekdb__segments' \
               AND index_name = 'idx_ext_mem_seekdb_seg_ft'",
        )
        .ok()
        .flatten();
    let fts_backend = if existing_ft.unwrap_or(0) > 0 {
        "seekdb_fulltext".to_string()
    } else if conn.query_drop(fulltext_index_ik_ddl()).is_ok() {
        "seekdb_fulltext_ik".to_string()
    } else if conn.query_drop(fulltext_index_default_ddl()).is_ok() {
        "seekdb_fulltext_default".to_string()
    } else {
        "none".to_string()
    };

    // 探测或创建原生 HNSW 向量索引
    let (vector_enabled, vector_backend) = if vector_dim > 0 {
        let existing_vec: Option<i64> = conn
            .query_first(
                "SELECT COUNT(*) FROM information_schema.statistics \
                 WHERE table_schema = DATABASE() \
                   AND table_name = 'ext_mem_seekdb__segments' \
                   AND index_name = 'idx_ext_mem_seekdb_seg_vec'",
            )
            .ok()
            .flatten();
        if existing_vec.unwrap_or(0) > 0 || conn.query_drop(vector_index_hnsw_ddl()).is_ok() {
            (true, format!("seekdb_hnsw_vsag({})", vector_dim))
        } else {
            (true, format!("seekdb_vector_exact({})", vector_dim))
        }
    } else {
        (false, "none".to_string())
    };

    Ok((fts_backend, vector_enabled, vector_backend))
}

fn query_events_bitemporal(
    conn: &mut PooledConn,
    scope: &str,
    query: &str,
    as_of_epoch: Option<i64>,
    include_history: bool,
    limit: usize,
) -> Result<Vec<SeekDbEventRow>> {
    let like_pat = format!("%{}%", query);
    let rows: Vec<Row> = if let Some(target_ep) = as_of_epoch {
        // 每个 fact_key 仅取 tx_epoch <= target_ep 的最新版本；若非 include_history 则过滤墓碑
        let hist_filter = if include_history {
            ""
        } else {
            "AND e.tombstoned = 0"
        };
        let q_filter = if query.is_empty() {
            ""
        } else {
            "AND (e.content LIKE :pat OR e.tags_json LIKE :pat OR e.fact_key LIKE :pat)"
        };
        let sql = format!(
            "SELECT e.event_id, e.body_id, e.tenant_scope, e.fact_key, e.memory_type, e.evidence_tier, \
                    e.content, e.summary, e.tags_json, e.evidence_sha256, \
                    CAST(e.valid_from AS CHAR), CAST(e.valid_to AS CHAR), \
                    e.tx_epoch, e.embedding_status, e.salience_score, e.consolidation_st, \
                    CAST(e.created_at AS CHAR) \
             FROM ext_mem_seekdb__events e \
             INNER JOIN ( \
                 SELECT fact_key, MAX(tx_epoch) AS max_ep \
                 FROM ext_mem_seekdb__events \
                 WHERE tenant_scope = :scope AND tx_epoch <= :ep \
                 GROUP BY fact_key \
             ) latest ON e.fact_key = latest.fact_key AND e.tx_epoch = latest.max_ep \
             WHERE e.tenant_scope = :scope {hist_filter} {q_filter} \
             ORDER BY e.tx_epoch DESC LIMIT :lim"
        );
        if query.is_empty() {
            conn.exec(sql, params! { "scope" => scope, "ep" => target_ep, "lim" => limit })?
        } else {
            conn.exec(
                sql,
                params! { "scope" => scope, "ep" => target_ep, "pat" => &like_pat, "lim" => limit },
            )?
        }
    } else if include_history {
        if query.is_empty() {
            conn.exec(
                "SELECT event_id, body_id, tenant_scope, fact_key, memory_type, evidence_tier, \
                        content, summary, tags_json, evidence_sha256, \
                        CAST(valid_from AS CHAR), CAST(valid_to AS CHAR), \
                        tx_epoch, embedding_status, salience_score, consolidation_st, \
                        CAST(created_at AS CHAR) \
                 FROM ext_mem_seekdb__events \
                 WHERE tenant_scope = :scope \
                 ORDER BY tx_epoch DESC LIMIT :lim",
                params! { "scope" => scope, "lim" => limit },
            )?
        } else {
            conn.exec(
                "SELECT event_id, body_id, tenant_scope, fact_key, memory_type, evidence_tier, \
                        content, summary, tags_json, evidence_sha256, \
                        CAST(valid_from AS CHAR), CAST(valid_to AS CHAR), \
                        tx_epoch, embedding_status, salience_score, consolidation_st, \
                        CAST(created_at AS CHAR) \
                 FROM ext_mem_seekdb__events \
                 WHERE tenant_scope = :scope \
                   AND (content LIKE :pat OR tags_json LIKE :pat OR fact_key LIKE :pat) \
                 ORDER BY tx_epoch DESC LIMIT :lim",
                params! { "scope" => scope, "pat" => &like_pat, "lim" => limit },
            )?
        }
    } else {
        conn.exec(
            "SELECT event_id, body_id, tenant_scope, fact_key, memory_type, evidence_tier, \
                    content, summary, tags_json, evidence_sha256, \
                    CAST(valid_from AS CHAR), CAST(valid_to AS CHAR), \
                    tx_epoch, embedding_status, salience_score, consolidation_st, \
                    CAST(created_at AS CHAR) \
             FROM ext_mem_seekdb__events \
             WHERE tenant_scope = :scope AND valid_to IS NULL AND tombstoned = 0 \
             ORDER BY tx_epoch DESC LIMIT :lim",
            params! { "scope" => scope, "lim" => limit },
        )?
    };
    Ok(rows.into_iter().filter_map(row_to_event).collect())
}

fn fetch_event_by_id(
    conn: &mut PooledConn,
    scope: &str,
    event_id: i64,
) -> Result<Option<SeekDbEventRow>> {
    let row: Option<Row> = conn.exec_first(
        "SELECT event_id, body_id, tenant_scope, fact_key, memory_type, evidence_tier, \
                content, summary, tags_json, evidence_sha256, \
                CAST(valid_from AS CHAR), CAST(valid_to AS CHAR), \
                tx_epoch, embedding_status, salience_score, consolidation_st, \
                CAST(created_at AS CHAR) \
         FROM ext_mem_seekdb__events \
         WHERE tenant_scope = :scope AND event_id = :eid AND tombstoned = 0 LIMIT 1",
        params! { "scope" => scope, "eid" => event_id },
    )?;
    Ok(row.and_then(row_to_event))
}

fn row_to_event(row: Row) -> Option<SeekDbEventRow> {
    let event_id: i64 = row.get(0)?;
    let body_id: String = row.get(1)?;
    let tenant_scope: String = row.get(2)?;
    let fact_key: String = row.get(3)?;
    let memory_type: String = row.get(4)?;
    let evidence_tier: String = row.get(5)?;
    let content: String = row.get(6)?;
    let summary: Option<String> = row.get_opt(7).and_then(Result::ok).flatten();
    let tags_json: String = row.get_opt(8).and_then(Result::ok).unwrap_or_else(|| "[]".to_string());
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let evidence_sha256: String = row.get(9)?;
    let valid_from: String = row.get_opt(10).and_then(Result::ok).unwrap_or_default();
    let valid_to: Option<String> = row.get_opt(11).and_then(Result::ok).flatten();
    let tx_epoch: i64 = row.get(12)?;
    let embedding_status: String = row.get_opt(13).and_then(Result::ok).unwrap_or_else(|| "fts_only".to_string());
    let salience_score: f64 = row.get_opt(14).and_then(Result::ok).unwrap_or(0.75);
    let consolidation_st: String = row.get_opt(15).and_then(Result::ok).unwrap_or_else(|| "raw".to_string());
    let created_at: String = row.get_opt(16).and_then(Result::ok).unwrap_or_default();

    Some(SeekDbEventRow {
        event_id,
        body_id,
        tenant_scope,
        fact_key,
        memory_type,
        evidence_tier,
        content,
        summary,
        tags,
        evidence_sha256,
        valid_from,
        valid_to,
        tx_epoch,
        embedding_status,
        salience_score: salience_score as f32,
        consolidation_st,
        created_at,
        score: None,
    })
}

fn is_retryable_lock_error(err: &anyhow::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("deadlock")
        || msg.contains("lock wait timeout")
        || msg.contains("1205")
        || msg.contains("1213")
        || msg.contains("6003")
        || msg.contains("serialization failure")
}
