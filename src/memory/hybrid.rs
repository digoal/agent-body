use std::collections::HashMap;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use anyhow::Result;
use crate::storage::{Storage, models::MemoryRecord};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridSearchResult {
    pub memory: MemoryRecord,
    pub rrf_score: f32,
    pub fts_rank: Option<usize>,
    pub vec_rank: Option<usize>,
    pub cosine_similarity: Option<f32>,
}

/// 混合检索轨迹（用于 RecallReceipt 归因：区分 hybrid_rrf / fts_fallback / fts_only_no_vectors）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HybridGateTrace {
    pub search_mode: String,
    pub fallback_reason: Option<String>,
    pub raw_hit_count: usize,
    pub candidate_count: usize,
}

pub struct HybridSearchEngine {
    storage: Arc<Storage>,
    ollama_endpoint: String,
    model_name: String,
    fallback_fts_only: bool,
    http_client: reqwest::Client,
}

fn is_loopback_endpoint(endpoint: &str) -> bool {
    let lower = endpoint.trim().to_ascii_lowercase();
    lower.starts_with("http://127.0.0.1")
        || lower.starts_with("https://127.0.0.1")
        || lower.starts_with("http://localhost")
        || lower.starts_with("https://localhost")
        || lower.starts_with("http://[::1]")
        || lower.starts_with("https://[::1]")
}

fn build_embedding_http_client(endpoint: &str) -> reqwest::Client {
    static LOOPBACK_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    static REMOTE_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

    if is_loopback_endpoint(endpoint) {
        LOOPBACK_CLIENT
            .get_or_init(|| {
                reqwest::Client::builder()
                    .no_proxy()
                    .timeout(std::time::Duration::from_millis(1500))
                    .build()
                    .unwrap_or_else(|_| reqwest::Client::new())
            })
            .clone()
    } else {
        REMOTE_CLIENT
            .get_or_init(|| {
                reqwest::Client::builder()
                    .timeout(std::time::Duration::from_millis(1500))
                    .build()
                    .unwrap_or_else(|_| reqwest::Client::new())
            })
            .clone()
    }
}

/// 在 Tokio 异步上下文内调用同步 StorageProvider（如 PgStorageProvider 的 postgres::Client）时，
/// 切换到无 Tokio 上下文的 scoped OS 线程执行，避免 nested runtime panic。
fn run_sync_storage<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| match s.spawn(f).join() {
            Ok(v) => v,
            Err(payload) => std::panic::resume_unwind(payload),
        })
    } else {
        f()
    }
}

impl HybridSearchEngine {
    /// 从全局配置文件 `[embedding]` 段加载 Ollama 端点、模型与降级策略（配置缺失时回退为 `EmbeddingConfig::default()`）
    pub fn new(storage: Arc<Storage>) -> Self {
        let cfg = crate::config::Config::load_effective_or_default();
        Self::from_config(storage, &cfg.embedding)
    }

    /// 使用指定的 `EmbeddingConfig` 构造混合检索引擎
    pub fn from_config(storage: Arc<Storage>, cfg: &crate::config::EmbeddingConfig) -> Self {
        Self {
            storage,
            ollama_endpoint: cfg.ollama_url.trim_end_matches('/').to_string(),
            model_name: cfg.model.clone(),
            fallback_fts_only: cfg.fallback_fts_only,
            http_client: build_embedding_http_client(&cfg.ollama_url),
        }
    }

    /// 使用显式指定的 Ollama 端点与模型名称构造混合检索引擎（默认允许 FTS 降级）
    pub fn with_endpoint(storage: Arc<Storage>, ollama_endpoint: &str, model_name: &str) -> Self {
        Self {
            storage,
            ollama_endpoint: ollama_endpoint.trim_end_matches('/').to_string(),
            model_name: model_name.to_string(),
            fallback_fts_only: true,
            http_client: build_embedding_http_client(ollama_endpoint),
        }
    }

    pub fn ollama_endpoint(&self) -> &str {
        &self.ollama_endpoint
    }

    pub fn model_name(&self) -> &str {
        &self.model_name
    }

    /// 尝试调用本地 Ollama 获取文本的 embedding 向量（端点与模型由 `[embedding]` 配置决定）
    pub async fn fetch_embedding(&self, text: &str) -> Option<Vec<f32>> {
        if self.model_name.trim().eq_ignore_ascii_case("offline") && self.fallback_fts_only {
            return None;
        }
        let body = serde_json::json!({
            "model": self.model_name,
            "prompt": text,
        });

        let resp = self
            .http_client
            .post(format!("{}/api/embeddings", self.ollama_endpoint))
            .json(&body)
            .send()
            .await
            .ok()?;

        if resp.status().is_success() {
            let res_json: serde_json::Value = resp.json().await.ok()?;
            if let Some(arr) = res_json.get("embedding").and_then(|v| v.as_array()) {
                let vec: Vec<f32> = arr.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect();
                if !vec.is_empty() {
                    return Some(vec);
                }
            }
        }

        None
    }

    /// 混合检索核心方法：Omni-RRF (BM25/FTS5 + Fuzzy + 向量余弦 + Know-How 图谱扩散 + 标量调制)
    pub async fn search_hybrid(&self, query: &str, limit: usize) -> Result<Vec<HybridSearchResult>> {
        self.search_hybrid_with_options(query, limit, false).await
    }

    /// 带明细下钻选项的混合检索（`include_details=true` 时对命中摘要自动展开关联的归档原始明细）
    pub async fn search_hybrid_with_options(
        &self,
        query: &str,
        limit: usize,
        include_details: bool,
    ) -> Result<Vec<HybridSearchResult>> {
        if include_details {
            let (results, _, _) = self
                .search_hybrid_with_gate_traced_opts(query, limit, true)
                .await?;
            return Ok(results);
        }
        let (final_results, _) = self.search_hybrid_inner_traced(query, limit).await?;
        self.touch_final_results(&final_results);
        Ok(final_results)
    }

    /// 带检索轨迹的混合检索（供 RecallReceipt 使用）
    pub async fn search_hybrid_traced(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<HybridSearchResult>, HybridGateTrace)> {
        let (final_results, trace) = self.search_hybrid_inner_traced(query, limit).await?;
        self.touch_final_results(&final_results);
        Ok((final_results, trace))
    }

    fn touch_final_results(&self, results: &[HybridSearchResult]) {
        let ids: Vec<&str> = results.iter().map(|r| r.memory.id.as_str()).collect();
        if !ids.is_empty() {
            if let Err(e) = run_sync_storage(|| self.storage.touch_memories_accessed(&ids)) {
                eprintln!("[HybridSearch][WARN] 最终 Top-K 记忆热度回写失败: {}", e);
            }
        }
    }

    /// 格式化 `search_mode` 为可读标题标签，避免在纯全文或降级时仍固定宣称“混合模式 RRF”
    pub fn format_search_mode_label(search_mode: &str) -> String {
        match search_mode {
            "hybrid_rrf" => "混合模式 RRF".to_string(),
            "fts_fallback" => "全文降级 fts_fallback".to_string(),
            "fts_only_no_vectors" => "纯全文模式 fts_only_no_vectors".to_string(),
            other => format!("检索模式 {}", other),
        }
    }

    /// 判断查询是否为空白、纯标点符号或仅由 FTS 布尔操作符组成（避免向量检索返回噪声记忆）。
    fn is_empty_or_non_lexical_query(query: &str) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_alphanumeric()) {
            return true;
        }
        let tokens: Vec<&str> = trimmed
            .split_whitespace()
            .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric()))
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return true;
        }
        tokens
            .iter()
            .all(|t| matches!(t.to_ascii_uppercase().as_str(), "AND" | "OR" | "NOT" | "NEAR"))
    }

    /// 纯读内部混合检索（不触发 access_count / last_accessed_at 写入，避免非 Top-K 候选污染）
    async fn search_hybrid_inner_traced(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<HybridSearchResult>, HybridGateTrace)> {
        if limit == 0 {
            return Ok((
                Vec::new(),
                HybridGateTrace {
                    search_mode: "hybrid_rrf".to_string(),
                    fallback_reason: None,
                    raw_hit_count: 0,
                    candidate_count: 0,
                },
            ));
        }
        if Self::is_empty_or_non_lexical_query(query) {
            return Ok((
                Vec::new(),
                HybridGateTrace {
                    search_mode: "empty_query".to_string(),
                    fallback_reason: Some("empty_or_non_lexical_query".to_string()),
                    raw_hit_count: 0,
                    candidate_count: 0,
                },
            ));
        }
        // 先完成唯一的异步 embedding 调用，随后将全部同步 DB/图谱/超图检索置于非 Tokio 线程隔离执行
        let query_vec = self.fetch_embedding(query).await;
        if query_vec.is_none() && !self.fallback_fts_only {
            anyhow::bail!(
                "Ollama embedding 服务不可用 ({}, model={}) 且配置 [embedding].fallback_fts_only=false，拒绝静默降级为纯 FTS 检索",
                self.ollama_endpoint,
                self.model_name
            );
        }
        let storage = &self.storage;
        let q_vec_ref = query_vec.as_deref();
        run_sync_storage(move || {
            // 1. 获取 BM25 / FTS5 关键词排序列表（失败时记录诊断原因供 HybridGateTrace 透出）
            //    同时通过 AliasCanonicalizer 对短缩写做单向同义词扩展（如 pg -> postgresql）
            let aliases = storage.load_alias_canonicalizer();
            let mut fts_error: Option<String> = None;
            let mut fts_results = match storage.search_memories_fts(query, limit.saturating_mul(2)) {
                Ok(rows) => rows.into_iter().filter(|m| !m.is_demoted()).collect(),
                Err(err) => {
                    fts_error = Some(err.to_string());
                    Vec::new()
                }
            };
            let expanded_terms = aliases.expand_query_terms(query);
            for term in &expanded_terms {
                if !term.eq_ignore_ascii_case(query.trim()) {
                    if let Ok(extra) = storage.search_memories_fts(term, limit) {
                        for row in extra {
                            if !row.is_demoted() && !fts_results.iter().any(|r| r.id == row.id) {
                                fts_results.push(row);
                            }
                        }
                    }
                }
            }
            let mut fts_ranks: HashMap<String, usize> = HashMap::new();
            for (idx, m) in fts_results.iter().enumerate() {
                fts_ranks.insert(m.id.clone(), idx + 1);
            }

            let mut vec_ranks: HashMap<String, usize> = HashMap::new();
            let mut cos_sims: HashMap<String, f32> = HashMap::new();

            // 2. 单次查库加载活跃记忆（提升上限至 2000，消除重复全表查询）
            let all_memories: Vec<MemoryRecord> = storage
                .list_all_active_memories(2000)?
                .into_iter()
                .filter(MemoryRecord::is_recallable)
                .collect();
            let mut all_memories_map: HashMap<String, MemoryRecord> =
                HashMap::with_capacity(all_memories.len().saturating_add(fts_results.len()));
            for fts_m in fts_results {
                all_memories_map.insert(fts_m.id.clone(), fts_m);
            }
            let db_fuzzy_mems = storage
                .search_memories_fuzzy_db(query, limit.saturating_mul(3))
                .unwrap_or_default()
                .into_iter()
                .filter(|m| !m.is_demoted());
            for fm in db_fuzzy_mems {
                let next_rank = fts_ranks.len() + 1;
                fts_ranks.entry(fm.id.clone()).or_insert(next_rank);
                all_memories_map.entry(fm.id.clone()).or_insert(fm);
            }

            // 2.5 Pure-Rust Fuzzy 模糊通道 + Know-How 知识图扩散通道（无向量时重点补偿语义断层）
            let mut fuzzy_scored: Vec<(String, f64)> = Vec::new();
            for m in &all_memories {
                let hay = format!(
                    "{} {} {}",
                    m.summary.as_deref().unwrap_or(""),
                    m.content,
                    m.tags.join(" ")
                );
                let fz = crate::scanner::asset_search::fuzzy_text_score(query, &hay);
                if fz >= 0.30 {
                    fuzzy_scored.push((m.id.clone(), fz));
                }
            }
            fuzzy_scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            let mut fuzzy_scores_map: HashMap<String, f64> = HashMap::new();
            let mut fuzzy_ranks: HashMap<String, usize> = HashMap::new();
            for (idx, (m_id, fz)) in fuzzy_scored.into_iter().take(limit.saturating_mul(3)).enumerate() {
                fuzzy_scores_map.insert(m_id.clone(), fz);
                fuzzy_ranks.insert(m_id, idx + 1);
            }

            let g_exp = crate::fact::expand_graph_for_query(
                storage.provider().as_ref(),
                query,
                2,
                &aliases,
            );
            let mut g_mem_vec: Vec<(String, f64)> = g_exp.memory_scores.into_iter().collect();
            g_mem_vec.sort_by(|a, b| {
                b.1.partial_cmp(&a.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.0.cmp(&b.0))
            });
            let mut graph_ranks: HashMap<String, usize> = HashMap::new();
            for (idx, (m_id, _)) in g_mem_vec.into_iter().take(limit.saturating_mul(3)).enumerate() {
                graph_ranks.insert(m_id, idx + 1);
            }

            let has_indexed_vectors = all_memories.iter().any(|m| !m.embedding.is_empty());

            if let Some(q_emb) = q_vec_ref {
                let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::CpuVectorCosine);
                let mut scored_memories: Vec<(String, f32)> = Vec::new();

                // 实测校准 (nomic-embed-text): 无关噪声余弦集中在 0.44~0.51，有效语义匹配 >= 0.58；
                // 取 0.55 作为熔断下限，防止 RRF 纯按排名把低相关性噪音注入大脑上下文。
                const MIN_MEMORY_VEC_SIM: f32 = 0.55;
                for m in all_memories {
                    if !m.embedding.is_empty() && m.embedding.len() == q_emb.len() {
                        let sim = cosine_similarity(q_emb, &m.embedding);
                        if sim.is_finite() && sim >= MIN_MEMORY_VEC_SIM {
                            scored_memories.push((m.id.clone(), sim));
                        }
                    }
                    all_memories_map.insert(m.id.clone(), m);
                }

                // 按余弦相似度倒序排序
                scored_memories.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

                for (idx, (m_id, sim)) in scored_memories.into_iter().take(limit.saturating_mul(2)).enumerate() {
                    vec_ranks.insert(m_id.clone(), idx + 1);
                    cos_sims.insert(m_id, sim);
                }
            } else {
                for m in all_memories {
                    all_memories_map.insert(m.id.clone(), m);
                }
            }

            // 3. 计算 Omni-RRF 得分并叠加记忆 weight/pinned 事实标量调制
            let (search_mode, mut fallback_reason) = if q_vec_ref.is_none() {
                (
                    "fts_fallback".to_string(),
                    Some("embedding_unavailable".to_string()),
                )
            } else if all_memories_map.is_empty() {
                (
                    "hybrid_rrf".to_string(),
                    Some("no_active_memories".to_string()),
                )
            } else if !has_indexed_vectors {
                (
                    "fts_only_no_vectors".to_string(),
                    Some("no_indexed_vectors".to_string()),
                )
            } else {
                ("hybrid_rrf".to_string(), None)
            };
            if let Some(err_msg) = fts_error {
                let tag = format!("fts_error: {}", err_msg);
                fallback_reason = Some(match fallback_reason {
                    Some(prev) => format!("{}; {}", prev, tag),
                    None => tag,
                });
            }
            let raw_hit_count = fts_ranks
                .len()
                .saturating_add(vec_ranks.len())
                .saturating_add(fuzzy_ranks.len())
                .saturating_add(graph_ranks.len());

            let mut candidate_ids: Vec<String> = fts_ranks
                .keys()
                .chain(vec_ranks.keys())
                .chain(fuzzy_ranks.keys())
                .chain(graph_ranks.keys())
                .cloned()
                .collect();
            candidate_ids.sort();
            candidate_ids.dedup();
            let candidate_count = candidate_ids.len();

            type RrfScoreRow = (String, f32, Option<usize>, Option<usize>, Option<f32>);
            let mut rrf_scored: Vec<RrfScoreRow> = Vec::new();
            let k = 60.0f32;

            for id in candidate_ids {
                let fts_r = fts_ranks.get(&id).copied();
                let vec_r = vec_ranks.get(&id).copied();
                let fuzzy_r = fuzzy_ranks.get(&id).copied();
                let graph_r = graph_ranks.get(&id).copied();
                let sim = cos_sims.get(&id).copied();

                // 相关性熔断门禁 (Abstention Gate)：
                // 若 FTS5、向量与知识图谱均未命中，仅靠模糊通道弱命中 (< 0.45) 时直接熔断拒答，宁缺毋滥。
                if fts_r.is_none() && vec_r.is_none() && graph_r.is_none() {
                    let fz = fuzzy_scores_map.get(&id).copied().unwrap_or(0.0);
                    if fz < 0.45 {
                        continue;
                    }
                }

                let score_fts = fts_r.map(|r| 1.2 / (k + r as f32)).unwrap_or(0.0);
                let score_vec = vec_r.map(|r| 1.0 / (k + r as f32)).unwrap_or(0.0);
                let score_fuzzy = fuzzy_r.map(|r| 0.7 / (k + r as f32)).unwrap_or(0.0);
                let score_graph = graph_r.map(|r| 1.0 / (k + r as f32)).unwrap_or(0.0);
                let scalar_mod = all_memories_map
                    .get(&id)
                    .map(|m| {
                        let base = crate::memory::quality::recall_ranking_multiplier(m);
                        if !m.pinned && is_auto_session_memory(m) {
                            base * 0.75
                        } else {
                            base
                        }
                    })
                    .unwrap_or(1.0);
                let total_rrf = (score_fts + score_vec + score_fuzzy + score_graph) * scalar_mod;

                rrf_scored.push((id, total_rrf, fts_r, vec_r, sim));
            }

            // 4. 按 RRF 评分排序并组织结果返回
            rrf_scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

            let mut final_results = Vec::new();
            for (id, rrf_score, fts_rank, vec_rank, cosine_similarity) in rrf_scored {
                if let Some(mem) = all_memories_map.get(&id) {
                    if !mem.is_recallable() || mem.is_demoted() {
                        continue;
                    }
                    let stale_factor = if crate::memory::revision::find_stale_file_evidences(&mem.tags).is_empty() {
                        1.0
                    } else {
                        0.4
                    };
                    final_results.push(HybridSearchResult {
                        memory: mem.clone(),
                        rrf_score: rrf_score * stale_factor,
                        fts_rank,
                        vec_rank,
                        cosine_similarity,
                    });
                }
            }
            final_results.sort_by(|a, b| {
                b.rrf_score
                    .partial_cmp(&a.rrf_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            final_results.truncate(limit);

            Ok((
                final_results,
                HybridGateTrace {
                    search_mode,
                    fallback_reason,
                    raw_hit_count,
                    candidate_count,
                },
            ))
        })
    }

    /// 评估查询可预测性并判定是否需要旁路睡眠整理摘要直查原始事件
    pub fn evaluate_predictability(
        &self,
        query: &str,
        as_of_epoch: Option<i64>,
        include_history: bool,
    ) -> ext_mem_pg_tx::PredictabilityDecision {
        let summaries: Vec<String> = run_sync_storage(|| {
            self.storage
                .list_all_active_memories(200)
                .unwrap_or_default()
        })
            .into_iter()
            .filter(|m| {
                m.is_recallable()
                    && m.tags.iter().any(|t| t == "sleep_compacted" || t == "sleep_summary")
            })
            .map(|m| m.content)
            .collect();
        let refs: Vec<&str> = summaries.iter().map(|s| s.as_str()).collect();
        ext_mem_pg_tx::QueryPredictabilityGate::evaluate(query, &refs, as_of_epoch, include_history)
    }

    /// 带可预测性旁路门禁 + 检索轨迹的混合检索
    pub async fn search_hybrid_with_gate_traced(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(
        Vec<HybridSearchResult>,
        ext_mem_pg_tx::PredictabilityDecision,
        HybridGateTrace,
    )> {
        self.search_hybrid_with_gate_traced_opts(query, limit, false)
            .await
    }

    /// 带可预测性旁路门禁 + 血缘明细下钻选项 + 检索轨迹的混合检索
    pub async fn search_hybrid_with_gate_traced_opts(
        &self,
        query: &str,
        limit: usize,
        include_details: bool,
    ) -> Result<(
        Vec<HybridSearchResult>,
        ext_mem_pg_tx::PredictabilityDecision,
        HybridGateTrace,
    )> {
        let dec = self.evaluate_predictability(query, None, false);
        let (mut results, mut trace) = self
            .search_hybrid_inner_traced(query, limit.saturating_mul(2).max(6))
            .await?;

        if !dec.bypass_compacted && !include_details {
            for r in &mut results {
                let is_sum = r
                    .memory
                    .tags
                    .iter()
                    .any(|t| t == "sleep_compacted" || t == "sleep_summary");
                if is_sum {
                    r.rrf_score *= 1.35;
                }
            }
            results.sort_by(|a, b| b.rrf_score.partial_cmp(&a.rrf_score).unwrap_or(std::cmp::Ordering::Equal));
            results.truncate(limit);
            self.touch_final_results(&results);
            trace.candidate_count = trace.candidate_count.max(results.len());
            return Ok((results, dec, trace));
        }

        // 探索型旁路或显式 include_details=true：
        // 1) 从命中摘要沿 `sleep_compaction_lineage` 血缘边下钻关联的归档原始明细；
        // 2) 从 archived（睡眠整理折叠保留的原件，非 outdated/tombstoned）用 CJK+ASCII 词项回补召回。
        // 注意：回补属于“兜底候选”，分值严格低于活跃通道 Rank-1 常规下限，且需达到最小词覆盖率并排除自动收尾流水噪音。
        let real_hybrid_count = results.len();
        let q_terms = crate::memory::lineage::extract_search_terms(query);
        let min_hits = if q_terms.len() >= 2 {
            q_terms.len().div_ceil(2).max(2).min(q_terms.len())
        } else {
            1
        };
        let mut seen: std::collections::HashSet<String> =
            results.iter().map(|r| r.memory.id.clone()).collect();
        let mut archived_hits: Vec<(usize, HybridSearchResult)> = Vec::new();

        // 1) 血缘下钻：针对当前命中的压缩摘要展开原始明细
        let summary_ids: Vec<String> = results
            .iter()
            .filter(|r| crate::memory::lineage::is_compacted_summary_record(&r.memory))
            .map(|r| r.memory.id.clone())
            .collect();
        if !summary_ids.is_empty() {
            let lineage_details: Vec<MemoryRecord> = run_sync_storage(|| {
                let mut rows = Vec::new();
                for sid in &summary_ids {
                    if let Ok(src_ids) =
                        crate::memory::lineage::get_summary_source_ids(&self.storage, sid)
                    {
                        for src_id in src_ids {
                            if let Ok(Some(m)) = self.storage.get_memory_by_id(&src_id) {
                                rows.push(m);
                            }
                        }
                    }
                }
                rows
            });
            for m in lineage_details {
                if m.status != "archived"
                    || !m.is_trusted()
                    || m.is_expired()
                    || m.is_demoted()
                    || seen.contains(&m.id)
                {
                    continue;
                }
                let hay = format!(
                    "{} {} {}",
                    m.id,
                    m.content,
                    m.summary.as_deref().unwrap_or("")
                )
                .to_ascii_lowercase();
                let hit_cnt = if q_terms.is_empty() {
                    0
                } else {
                    q_terms.iter().filter(|t| hay.contains(t.as_str())).count()
                };
                if include_details || hit_cnt > 0 {
                    let hit_ratio = if q_terms.is_empty() {
                        0.5
                    } else {
                        (hit_cnt as f32 / q_terms.len().max(1) as f32).clamp(0.0, 1.0)
                    };
                    let boost = 0.0020 + 0.0025 * hit_ratio + 0.0005 * m.weight.clamp(0.0, 1.0);
                    seen.insert(m.id.clone());
                    archived_hits.push((
                        hit_cnt,
                        HybridSearchResult {
                            memory: m,
                            rrf_score: boost,
                            fts_rank: None,
                            vec_rank: None,
                            cosine_similarity: None,
                        },
                    ));
                }
            }
        }

        // 2) 全库归档明细词项回补（仅在 bypass 或显式 include_details 时按 CJK+ASCII 词项匹配）
        if dec.bypass_compacted || (include_details && !q_terms.is_empty()) {
            let all_archived =
                run_sync_storage(|| self.storage.list_all_memories(1000).unwrap_or_default());
            for m in all_archived {
                if m.status != "archived"
                    || !m.is_trusted()
                    || m.is_expired()
                    || m.is_demoted()
                    || seen.contains(&m.id)
                {
                    continue;
                }
                if !m.pinned && is_auto_session_memory(&m) {
                    continue;
                }
                let hay = format!("{} {} {}", m.id, m.content, m.summary.as_deref().unwrap_or("")).to_ascii_lowercase();
                let hit_cnt = q_terms.iter().filter(|t| hay.contains(t.as_str())).count();
                if !q_terms.is_empty() && hit_cnt >= min_hits {
                    let hit_ratio = (hit_cnt as f32 / q_terms.len().max(1) as f32).clamp(0.0, 1.0);
                    // 维度对齐至 [0.0015, 0.0045]，确保不高于活跃多路/单路 RRF 命中（~0.015+）
                    let boost = 0.0015 + 0.0030 * hit_ratio;
                    seen.insert(m.id.clone());
                    archived_hits.push((
                        hit_cnt,
                        HybridSearchResult {
                            memory: m,
                            rrf_score: boost,
                            fts_rank: None,
                            vec_rank: None,
                            cosine_similarity: None,
                        },
                    ));
                }
            }
        }
        archived_hits.sort_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| {
                b.1.rrf_score
                    .partial_cmp(&a.1.rrf_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        });
        let detail_cap = if include_details {
            archived_hits.len().min(limit.max(5))
        } else if real_hybrid_count == 0 {
            limit
        } else {
            real_hybrid_count.min(limit / 2)
        };
        for (_, hit) in archived_hits.into_iter().take(detail_cap) {
            results.push(hit);
        }
        results.sort_by(|a, b| b.rrf_score.partial_cmp(&a.rrf_score).unwrap_or(std::cmp::Ordering::Equal));
        let final_cap = if include_details {
            limit.saturating_add(detail_cap)
        } else {
            limit
        };
        results.truncate(final_cap);
        self.touch_final_results(&results);
        trace.candidate_count = trace.candidate_count.max(results.len());
        Ok((results, dec, trace))
    }

    /// 带可预测性旁路门禁的混合检索：
    /// - 高可预测常规查询：优先返回高密度 `sleep_compacted` 摘要以压缩上下文 Token；
    /// - 不可预测探索型查询：自动旁路摘要偏置并回补被整理归档的原始详情（`status='archived'` 且非 `outdated`），确保 `ΔRecall >= 0`。
    pub async fn search_hybrid_with_gate(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<HybridSearchResult>, ext_mem_pg_tx::PredictabilityDecision)> {
        let (results, dec, _) = self.search_hybrid_with_gate_traced(query, limit).await?;
        Ok((results, dec))
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let norm_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        0.0
    } else {
        dot / (norm_a * norm_b)
    }
}

/// 判断是否为自动会话收尾/流水任务记忆（非人工决策/事实）
fn is_auto_session_memory(m: &crate::storage::models::MemoryRecord) -> bool {
    let prov = m.provenance.trim();
    let is_session_close = prov.eq_ignore_ascii_case("session:close");
    let is_unknown_task = m.memory_type.eq_ignore_ascii_case("task")
        && (prov.is_empty() || prov.eq_ignore_ascii_case("unknown"));
    is_session_close || is_unknown_task
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_archived_backfill_does_not_outrank_active_and_filters_session_close() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let make_rec = |id: &str, mtype: &str, content: &str, status: &str, prov: &str| MemoryRecord {
            id: id.to_string(),
            memory_type: mtype.to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: Vec::new(),
            weight: 1.0,
            pinned: false,
            status: status.to_string(),
            embedding: Vec::new(),
            provenance: prov.to_string(),
            confidence: 1.0,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        // 1. 插入一条活跃决策记忆，命中 FTS + 摘要
        let active_dec = make_rec(
            "dec-agent-body",
            "decision",
            "agent-body 核心召回与混合检索架构决策：采用 RRF 融合排序",
            "active",
            "manual",
        );
        storage.insert_memory(&active_dec).expect("insert active");

        // 2. 插入一条带高噪声词的 archived session:close 流水记忆（trust_level=high）
        let sess_arch = make_rec(
            "sess-arch-1",
            "task",
            "## 会话收尾记录\n| 文件路径 | 状态 |\n| /root/new/src/agent-body/src/main.rs | modified |",
            "archived",
            "session:close",
        );
        storage.insert_memory(&sess_arch).expect("insert sess_arch");

        // 3. 插入一条普通高信任归档事实记忆（恰好完整命中查询中的两个英文 token）
        let normal_arch = make_rec(
            "arch-fact-1",
            "fact",
            "agent-body benchmark baseline details for search latency",
            "archived",
            "manual",
        );
        storage.insert_memory(&normal_arch).expect("insert normal_arch");

        let engine = HybridSearchEngine::new(storage);
        let (results, _dec, _trace) = engine
            .search_hybrid_with_gate_traced("agent-body benchmark", 5)
            .await
            .expect("search");

        assert!(!results.is_empty());
        assert_eq!(results[0].memory.id, "dec-agent-body", "活跃决策必须排在归档回补之前");
        assert!(
            results.iter().all(|r| r.memory.id != "sess-arch-1"),
            "非 pinned 的 session:close 归档流水不应进入回补"
        );
        if let Some(arch_hit) = results.iter().find(|r| r.memory.id == "arch-fact-1") {
            assert!(
                arch_hit.rrf_score < results[0].rrf_score,
                "归档回补得分 {} 必须严格低于活跃命中 {}",
                arch_hit.rrf_score,
                results[0].rrf_score
            );
        }
    }

    #[tokio::test]
    async fn test_cosine_similarity() {
        let v1 = vec![1.0, 0.0, 0.0];
        let v2 = vec![1.0, 0.0, 0.0];
        let v3 = vec![0.0, 1.0, 0.0];

        assert!((cosine_similarity(&v1, &v2) - 1.0).abs() < 1e-5);
        assert!((cosine_similarity(&v1, &v3) - 0.0).abs() < 1e-5);
    }

    #[tokio::test]
    async fn test_hybrid_search_graceful_fallback() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = HybridSearchEngine::new(storage.clone());

        storage.insert_memory(&MemoryRecord {
            provenance: "unknown".to_string(),
            confidence: 0.0,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: "mem-test-1".to_string(),
            memory_type: "decision".to_string(),
            content: "PostgreSQL pool failover plan".to_string(),
            summary: Some("PG plan".to_string()),
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["pg".to_string(), "emergency".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        }).unwrap();

        // 即使没有本地 embedding 向量，纯 FTS5 也能正常优雅返回结果
        let (results, trace) = engine.search_hybrid_traced("pool", 5).await.unwrap();
        assert!(!results.is_empty());
        assert_eq!(results[0].memory.id, "mem-test-1");
        assert!(results[0].fts_rank.is_some());
        assert!(
            matches!(
                trace.search_mode.as_str(),
                "fts_fallback" | "fts_only_no_vectors"
            ),
            "unexpected search_mode: {:?}",
            trace
        );
        assert!(trace.fallback_reason.is_some());
        assert!(trace.candidate_count >= 1);

        // 显式使用不可达 Ollama 端点验证 fts_fallback / embedding_unavailable
        let offline_engine = HybridSearchEngine::with_endpoint(
            storage,
            "http://127.0.0.1:1",
            "offline-model",
        );
        let (_, offline_trace) = offline_engine.search_hybrid_traced("pool", 5).await.unwrap();
        assert_eq!(offline_trace.search_mode, "fts_fallback");
        assert_eq!(
            offline_trace.fallback_reason.as_deref(),
            Some("embedding_unavailable")
        );
    }

    #[tokio::test]
    async fn test_hybrid_search_excludes_quarantined_memories() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let make_memory = |id: &str, trust_level: &str, contradiction_refs: Vec<String>| MemoryRecord {
            provenance: "test:hybrid".to_string(),
            confidence: 0.8,
            trust_level: trust_level.to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs,
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: format!("{id} PostgreSQL shared_buffers decision"),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["postgresql".to_string()],
            weight: 0.9,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
        };
        storage.insert_memory(&make_memory("trusted", "high", Vec::new())).expect("insert trusted");
        storage.insert_memory(&make_memory("low", "low", Vec::new())).expect("insert low");
        storage.insert_memory(&make_memory("contradicted", "high", vec!["contra-1".to_string()])).expect("insert contradicted");

        let engine = HybridSearchEngine::with_endpoint(storage, "http://127.0.0.1:1", "test");
        let results = engine.search_hybrid("shared_buffers", 10).await.expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].memory.id, "trusted");
    }

    #[test]
    fn test_hybrid_search_engine_respects_embedding_config() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let cfg = crate::config::EmbeddingConfig {
            ollama_url: "http://192.168.1.100:11434/".to_string(),
            model: "qwen3-embedding:0.6b".to_string(),
            dimensions: 1024,
            fallback_fts_only: true,
        };
        let engine = HybridSearchEngine::from_config(storage, &cfg);
        assert_eq!(engine.ollama_endpoint(), "http://192.168.1.100:11434");
        assert_eq!(engine.model_name(), "qwen3-embedding:0.6b");
    }

    #[tokio::test]
    async fn test_fallback_fts_only_false_returns_error_when_embed_unavailable() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let cfg = crate::config::EmbeddingConfig {
            ollama_url: "http://127.0.0.1:1".to_string(),
            model: "nomic-embed-text".to_string(),
            dimensions: 768,
            fallback_fts_only: false,
        };
        let engine = HybridSearchEngine::from_config(storage, &cfg);
        let err = engine
            .search_hybrid("pool", 5)
            .await
            .expect_err("fallback_fts_only=false 且 embedding 不可用时必须显式报错");
        assert!(err.to_string().contains("fallback_fts_only=false"));
    }

    #[tokio::test]
    async fn test_hybrid_search_omni_fuzzy_and_graph_offline() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        storage
            .insert_memory(&MemoryRecord {
                provenance: "unknown".to_string(),
                confidence: 0.0,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "mem-wal-1".to_string(),
                memory_type: "decision".to_string(),
                content: "Checkpointer spike causes WAL bloat on OLTP writes".to_string(),
                summary: Some("Checkpoint WAL bloat diagnosis".to_string()),
                source_agent: Some("test".to_string()),
                source_session: None,
                tags: vec!["postgresql".to_string(), "wal".to_string()],
                weight: 0.9,
                pinned: true,
                status: "active".to_string(),
                embedding: vec![],
            })
            .expect("insert");

        let cfg = crate::config::KnowledgeGraphConfig {
            pmi_threshold: 0.0,
            ..Default::default()
        };
        crate::fact::KnowledgeGraphBuilder::mine_from_storage(&storage, &cfg).expect("mine kg");

        let engine = HybridSearchEngine::new(storage);
        // 即使查询词有轻度拼写误差 Checkpont，Fuzzy + Graph 仍应离线召回
        let results = engine.search_hybrid("Checkpont", 5).await.expect("omni mem search");
        assert!(!results.is_empty(), "Fuzzy + Know-How 图应支持无向量拼写容错召回");
        assert_eq!(results[0].memory.id, "mem-wal-1");
    }

    #[tokio::test]
    async fn test_hybrid_search_with_gate_bypasses_on_unpredictable_query() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        storage
            .insert_memory(&MemoryRecord {
                provenance: "unknown".to_string(),
                confidence: 0.0,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "sleep-sum-pg".to_string(),
                memory_type: "experience".to_string(),
                content: "[sleep_summary:pg] primary port=5432 max_wal_size=2GB".to_string(),
                summary: Some("Sleep compacted PG summary".to_string()),
                source_agent: Some("sleep_time_compactor".to_string()),
                source_session: None,
                tags: vec!["sleep_compacted".to_string(), "sleep_summary".to_string()],
                weight: 0.85,
                pinned: false,
                status: "active".to_string(),
                embedding: vec![],
            })
            .expect("insert summary");
        storage
            .insert_memory(&MemoryRecord {
                provenance: "unknown".to_string(),
                confidence: 0.0,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "raw-orig-1".to_string(),
                memory_type: "experience".to_string(),
                content: "Root trace in PgTxEngine::search_raw_bypass hit SQLSTATE 40001 during burst".to_string(),
                summary: None,
                source_agent: Some("hook".to_string()),
                source_session: None,
                tags: vec!["pg".to_string()],
                weight: 0.5,
                pinned: false,
                status: "archived".to_string(),
                embedding: vec![],
            })
            .expect("insert archived original");

        let engine = HybridSearchEngine::new(storage);
        let (norm_hits, norm_dec) = engine.search_hybrid_with_gate("pg port 5432", 3).await.expect("norm");
        assert!(!norm_dec.bypass_compacted);
        assert_eq!(norm_hits[0].memory.id, "sleep-sum-pg");

        let (rare_hits, rare_dec) = engine
            .search_hybrid_with_gate("PgTxEngine::search_raw_bypass SQLSTATE 40001", 3)
            .await
            .expect("bypass");
        assert!(rare_dec.bypass_compacted);
        assert!(rare_hits.iter().any(|h| h.memory.id == "raw-orig-1"));
    }

    #[tokio::test]
    async fn test_search_hybrid_does_not_double_count_access_count_and_boosts_heat() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));

        let make_mem = |id: &str, access_count: i64| MemoryRecord {
            provenance: "test:hybrid".to_string(),
            confidence: 0.85,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: "zyxwvu heatboost benchmark tuning parameter".to_string(),
            summary: Some("zyxwvu heatboost summary".to_string()),
            source_agent: Some("tester".to_string()),
            source_session: None,
            tags: vec!["zyxwvu".to_string()],
            weight: 0.7,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
        };

        storage.insert_memory(&make_mem("mem-cold", 0)).expect("insert cold");
        storage.insert_memory(&make_mem("mem-hot", 25)).expect("insert hot");

        let engine = HybridSearchEngine::new(storage.clone());
        let results = engine
            .search_hybrid("zyxwvu heatboost", 5)
            .await
            .expect("hybrid search");
        assert_eq!(results.len(), 2);
        assert_eq!(
            results[0].memory.id, "mem-hot",
            "frequently accessed memory should rank higher on equal textual match"
        );

        let after = storage.list_all_active_memories(10).expect("list active");
        let cold_after = after.iter().find(|m| m.id == "mem-cold").expect("cold exists");
        let hot_after = after.iter().find(|m| m.id == "mem-hot").expect("hot exists");
        assert_eq!(
            cold_after.access_count, 1,
            "single search_hybrid call must increment access_count by 1 (not double-counted by FTS+fuzzy)"
        );
        assert_eq!(hot_after.access_count, 26);
        assert!(cold_after.last_accessed_at.is_some());
        assert!(hot_after.last_accessed_at.is_some());
    }

    #[tokio::test]
    async fn test_search_hybrid_only_touches_final_top_k_not_dropped_candidates() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        for idx in 1..=4 {
            storage
                .insert_memory(&MemoryRecord {
                    provenance: "test:topk".to_string(),
                    confidence: 0.9,
                    trust_level: "high".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: Vec::new(),
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                    id: format!("topk-cand-{idx}"),
                    memory_type: "decision".to_string(),
                    content: "qlmtopk isolation database indexing strategy".to_string(),
                    summary: None,
                    source_agent: Some("tester".to_string()),
                    source_session: None,
                    tags: vec!["qlmtopk".to_string()],
                    // 明确拉开权重，保证 Top-2 稳定选中前两名，其余两名仅作为候选被丢弃
                    weight: (5 - idx) as f32 * 0.2,
                    pinned: idx <= 2,
                    status: "active".to_string(),
                    embedding: Vec::new(),
                })
                .expect("insert candidate");
        }

        let engine = HybridSearchEngine::with_endpoint(storage.clone(), "http://127.0.0.1:1", "none");
        let results = engine.search_hybrid("qlmtopk", 2).await.expect("top 2");
        assert_eq!(results.len(), 2);

        let hit_ids: std::collections::HashSet<&str> =
            results.iter().map(|r| r.memory.id.as_str()).collect();
        for m in storage.list_all_active_memories(10).expect("list") {
            if hit_ids.contains(m.id.as_str()) {
                assert_eq!(m.access_count, 1, "Top-K hit {} must be touched once", m.id);
            } else {
                assert_eq!(
                    m.access_count, 0,
                    "dropped candidate {} must NOT be polluted with access_count",
                    m.id
                );
            }
        }
    }

    #[tokio::test]
    async fn test_search_hybrid_vector_cosine_only_hit_touches_access_count() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock ollama");
        let addr = listener.local_addr().expect("local addr");
        let server = tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = socket.read(&mut buf).await;
                let body = r#"{"embedding":[1.0,0.0,0.0]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        // 文本与查询词完全无关（0 FTS / 0 Fuzzy / 0 Graph 命中），仅靠向量余弦 1.0 命中
        storage
            .insert_memory(&MemoryRecord {
                provenance: "test:vec".to_string(),
                confidence: 0.9,
                trust_level: "high".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "vec-only-hit".to_string(),
                memory_type: "decision".to_string(),
                content: "aurora borealis magnetosphere observation".to_string(),
                summary: None,
                source_agent: Some("tester".to_string()),
                source_session: None,
                tags: vec!["astronomy".to_string()],
                weight: 0.9,
                pinned: false,
                status: "active".to_string(),
                embedding: vec![1.0, 0.0, 0.0],
            })
            .expect("insert vec mem");

        let mut engine = HybridSearchEngine::with_endpoint(
            storage.clone(),
            &format!("http://{}", addr),
            "mock-embed",
        );
        engine.http_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(2))
            .build()
            .expect("no-proxy client");

        let results = engine
            .search_hybrid("completely unrelated orthogonal probe", 3)
            .await
            .expect("vector hybrid search");
        let _ = server.await;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].memory.id, "vec-only-hit");
        assert!(results[0].vec_rank.is_some());

        let updated = storage
            .list_all_active_memories(10)
            .expect("list")
            .into_iter()
            .find(|m| m.id == "vec-only-hit")
            .expect("exists");
        assert_eq!(updated.access_count, 1, "vector-only Top-K hit must increment access_count");
    }

    #[tokio::test]
    async fn test_search_hybrid_pure_fuzzy_and_knowhow_graph_hits_touch_access_count() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        // 1) Pure-Rust Fuzzy 容错拼写命中（FTS 不匹配 "Checkpont"）
        storage
            .insert_memory(&MemoryRecord {
                provenance: "test:fuzzy".to_string(),
                confidence: 0.85,
                trust_level: "high".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "fuzzy-only-hit".to_string(),
                memory_type: "decision".to_string(),
                content: "Checkpointer spike causes WAL bloat".to_string(),
                summary: None,
                source_agent: Some("tester".to_string()),
                source_session: None,
                tags: vec!["wal".to_string()],
                weight: 0.9,
                pinned: false,
                status: "active".to_string(),
                embedding: Vec::new(),
            })
            .expect("insert fuzzy mem");

        let engine = HybridSearchEngine::with_endpoint(storage.clone(), "http://127.0.0.1:1", "none");
        // edit distance = 1 ("Checkpointer" 缺失 'e')，触发 Pure-Rust Fuzzy 通道且不被 FTS/DB LIKE 命中
        let fuzzy_res = engine.search_hybrid("Checkpointr", 3).await.expect("fuzzy search");
        assert!(fuzzy_res.iter().any(|r| r.memory.id == "fuzzy-only-hit"));
        let fuzzy_after = storage
            .list_all_active_memories(10)
            .expect("list")
            .into_iter()
            .find(|m| m.id == "fuzzy-only-hit")
            .expect("fuzzy exists");
        assert_eq!(fuzzy_after.access_count, 1, "Pure-Rust Fuzzy hit must increment access_count");

        // 2) Know-How 图谱扩散唯一命中（文本与查询词 "quantumbypass" 完全无关）
        storage
            .insert_memory(&MemoryRecord {
                provenance: "test:kg".to_string(),
                confidence: 0.9,
                trust_level: "high".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "kg-only-hit".to_string(),
                memory_type: "fact".to_string(),
                content: "Deterministic kernel routing boundary handbook".to_string(),
                summary: None,
                source_agent: Some("tester".to_string()),
                source_session: None,
                tags: vec!["kernel".to_string()],
                weight: 0.95,
                pinned: false,
                status: "active".to_string(),
                embedding: Vec::new(),
            })
            .expect("insert kg mem");

        use crate::storage::models::{FactEdgeRecord, FactNodeRecord};
        storage
            .provider()
            .upsert_fact_node(&FactNodeRecord {
                id: "term:quantumbypass".to_string(),
                node_type: "domain_term".to_string(),
                name: "quantumbypass".to_string(),
                label: "quantumbypass".to_string(),
                properties: serde_json::json!({}),
                updated_at: Some(chrono::Utc::now().to_rfc3339()),
            })
            .expect("upsert term node");
        storage
            .provider()
            .upsert_fact_node(&FactNodeRecord {
                id: "memnode:kg-only-hit".to_string(),
                node_type: "knowhow".to_string(),
                name: "kg-only-hit".to_string(),
                label: "kg-only-hit".to_string(),
                properties: serde_json::json!({"memory_id": "kg-only-hit"}),
                updated_at: Some(chrono::Utc::now().to_rfc3339()),
            })
            .expect("upsert mem node");
        storage
            .provider()
            .upsert_fact_edge(&FactEdgeRecord::new_explicit(
                "term:quantumbypass",
                "memnode:kg-only-hit",
                "mentions",
                serde_json::json!({"source": "unit_test"}),
                1.0,
            ))
            .expect("upsert edge");

        let graph_res = engine.search_hybrid("quantumbypass", 3).await.expect("graph search");
        assert_eq!(graph_res.len(), 1);
        assert_eq!(graph_res[0].memory.id, "kg-only-hit");
        let kg_after = storage
            .list_all_active_memories(10)
            .expect("list")
            .into_iter()
            .find(|m| m.id == "kg-only-hit")
            .expect("kg exists");
        assert_eq!(kg_after.access_count, 1, "Know-How Graph hit must increment access_count");
    }

    #[tokio::test]
    async fn test_search_hybrid_with_gate_touches_archived_bypass_hit_without_polluting_truncated() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        storage
            .insert_memory(&MemoryRecord {
                provenance: "test:gate".to_string(),
                confidence: 0.9,
                trust_level: "high".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: "gate-archived-hit".to_string(),
                memory_type: "experience".to_string(),
                content: "Root trace in PgTxEngine::gate_bypass_token SQLSTATE 40001".to_string(),
                summary: None,
                source_agent: Some("hook".to_string()),
                source_session: None,
                tags: vec!["pg".to_string()],
                weight: 0.9,
                pinned: false,
                status: "archived".to_string(),
                embedding: vec![],
            })
            .expect("insert archived hit");
        for idx in 1..=2 {
            storage
                .insert_memory(&MemoryRecord {
                    provenance: "test:gate".to_string(),
                    confidence: 0.9,
                    trust_level: "high".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: Vec::new(),
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                    id: format!("gate-lowrank-{idx}"),
                    memory_type: "experience".to_string(),
                    content: "SQLSTATE 40001 background note".to_string(),
                    summary: None,
                    source_agent: Some("hook".to_string()),
                    source_session: None,
                    tags: vec!["pg".to_string()],
                    weight: 0.1,
                    pinned: false,
                    status: "archived".to_string(),
                    embedding: vec![],
                })
                .expect("insert lower archived");
        }

        let engine = HybridSearchEngine::with_endpoint(storage.clone(), "http://127.0.0.1:1", "none");
        let (hits, dec) = engine
            .search_hybrid_with_gate("PgTxEngine::gate_bypass_token SQLSTATE 40001", 1)
            .await
            .expect("gate search");
        assert!(dec.bypass_compacted);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].memory.id, "gate-archived-hit");

        let all = storage.list_all_memories(10).expect("list all");
        assert_eq!(
            all.iter().find(|m| m.id == "gate-archived-hit").expect("hit").access_count,
            1,
            "archived bypass Top-K hit must be touched once"
        );
        assert_eq!(
            all.iter().find(|m| m.id == "gate-lowrank-1").expect("low1").access_count,
            0,
            "truncated candidate must NOT be touched"
        );
    }

    #[test]
    fn test_empty_or_non_lexical_query_short_circuits() {
        for q in ["", "   \t ", "\"\"", "()*^", "AND OR NOT", "and or"] {
            assert!(
                HybridSearchEngine::is_empty_or_non_lexical_query(q),
                "expected non-lexical query for {q:?}"
            );
        }
        for q in ["C++", "foo:bar", "SQLite WAL", "test-case", "数据库"] {
            assert!(
                !HybridSearchEngine::is_empty_or_non_lexical_query(q),
                "expected lexical query for {q:?}"
            );
        }
    }

    #[tokio::test]
    async fn hybrid_search_include_details_drills_into_summary_sources() {
        let storage = Storage::open_in_memory().expect("open mem");
        let summary = MemoryRecord {
            id: "sleep-sum-alpha".to_string(),
            memory_type: "experience".to_string(),
            content: "summarytopic 常规汇总报告 port=5432".to_string(),
            summary: Some("Sleep compacted summary (alpha)".to_string()),
            source_agent: Some("sleep_time_compactor".to_string()),
            source_session: None,
            tags: vec!["sleep_compacted".to_string(), "sleep_summary".to_string()],
            weight: 0.75,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "sleep_compaction".to_string(),
            confidence: 0.75,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        let detail = MemoryRecord {
            id: "src-alpha-1".to_string(),
            memory_type: "note".to_string(),
            content: "raw event containing DETAIL_UNIQUE_TOKEN_7788".to_string(),
            summary: Some("raw alpha".to_string()),
            source_agent: Some("hook".to_string()),
            source_session: None,
            tags: vec!["alpha".to_string()],
            weight: 0.4,
            pinned: false,
            status: "archived".to_string(),
            embedding: vec![],
            provenance: "hook".to_string(),
            confidence: 0.7,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        storage.insert_memory(&summary).expect("insert sum");
        storage.insert_memory(&detail).expect("insert detail");
        crate::memory::lineage::link_summary_to_sources(
            &storage,
            "sleep-sum-alpha",
            &["src-alpha-1".to_string()],
        )
        .expect("link");

        let engine = HybridSearchEngine::with_endpoint(Arc::new(storage), "http://127.0.0.1:1", "none");
        let compact_hits = engine
            .search_hybrid_with_options("summarytopic", 5, false)
            .await
            .expect("compact search");
        assert!(compact_hits.iter().any(|h| h.memory.id == "sleep-sum-alpha"));
        assert!(!compact_hits.iter().any(|h| h.memory.id == "src-alpha-1"));

        let expanded_hits = engine
            .search_hybrid_with_options("summarytopic", 5, true)
            .await
            .expect("expanded search");
        assert!(expanded_hits.iter().any(|h| h.memory.id == "sleep-sum-alpha"));
        assert!(
            expanded_hits.iter().any(|h| h.memory.id == "src-alpha-1"),
            "include_details=true must drill down linked archived detail"
        );
    }

    #[tokio::test]
    async fn hybrid_search_boost_outranks_soft_downweight_and_cjk_archived_backfill() {
        let storage = Storage::open_in_memory().expect("open mem");
        let now = chrono::Utc::now().to_rfc3339();
        for id in ["mem-rank-boost", "mem-rank-down"] {
            storage
                .insert_memory(&MemoryRecord {
                    id: id.to_string(),
                    memory_type: "experience".to_string(),
                    content: "数据库主从切换演练关键检查项 ranktoken99".to_string(),
                    summary: Some("切换演练".to_string()),
                    source_agent: Some("test".to_string()),
                    source_session: None,
                    tags: vec!["db".to_string()],
                    weight: 0.6,
                    pinned: false,
                    status: "active".to_string(),
                    embedding: vec![],
                    provenance: "test".to_string(),
                    confidence: 0.6,
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: Some(now.clone()),
                    contradiction_refs: Vec::new(),
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                })
                .expect("insert rank mem");
        }
        crate::memory::boost_memory(
            &storage,
            &crate::memory::MemoryBoostRequest {
                memory_id: "mem-rank-boost".to_string(),
                delta: Some(0.25),
                reason: Some("高频验证有效".to_string()),
                pin: Some(false),
                trust_level: Some("high".to_string()),
                actor: Some("unit".to_string()),
            },
        )
        .expect("boost");
        crate::memory::downweight_memory(
            &storage,
            &crate::memory::MemoryDownweightRequest {
                memory_id: "mem-rank-down".to_string(),
                factor: Some(0.5),
                delta: None,
                reason: Some("旧方案权重下调".to_string()),
                actor: Some("unit".to_string()),
            },
        )
        .expect("downweight");

        storage
            .insert_memory(&MemoryRecord {
                id: "arch-cjk-1".to_string(),
                memory_type: "note".to_string(),
                content: "故障排查手册：核心支付网关超时熔断参数配置".to_string(),
                summary: Some("熔断参数".to_string()),
                source_agent: Some("hook".to_string()),
                source_session: None,
                tags: vec!["ops".to_string()],
                weight: 0.5,
                pinned: false,
                status: "archived".to_string(),
                embedding: vec![],
                provenance: "hook".to_string(),
                confidence: 0.7,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: Some(now),
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })
            .expect("insert cjk archived");

        let engine = HybridSearchEngine::with_endpoint(Arc::new(storage.clone()), "http://127.0.0.1:1", "none");
        let hits = engine
            .search_hybrid_with_options("ranktoken99", 5, false)
            .await
            .expect("rank search");
        assert!(hits.len() >= 2);
        assert_eq!(hits[0].memory.id, "mem-rank-boost");
        assert!(hits.iter().any(|h| h.memory.id == "mem-rank-down"));
        assert_eq!(
            storage
                .get_memory_by_id("mem-rank-down")
                .expect("get down")
                .expect("exists")
                .status,
            "active"
        );

        let cjk_hits = engine
            .search_hybrid_with_options("支付网关熔断参数", 5, true)
            .await
            .expect("cjk archived search");
        assert!(
            cjk_hits.iter().any(|h| h.memory.id == "arch-cjk-1"),
            "CJK archived backfill should recall arch-cjk-1"
        );
    }
}
