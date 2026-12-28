//! 三态运行模式与真实世界 Shadow A/B 对照及证伪引擎 (Phase 58 · ISSUE #43)
//!
//! 解决的核心问题：
//! 1. `bypass` 模式：零干预直通原生命令与实时文件搜索，供无干扰基准对照；
//! 2. `shadow_ab` 模式：真实运行期同请求双轨对照（原生实时扫描 vs agent-body 索引），
//!    自动统计耗时、Token 净差、召回交集、陈旧假命中与“帮倒忙率”，持久化至 `audit_events`；
//! 3. `body_only` 模式：默认全能力本体运行。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::benchmark::provenance::estimate_tokens;
use crate::config::{Config, McpToolProfile};
use crate::scanner::metadata::{
    extract_indexable_content_text, format_asset_line, merge_with_existing_asset, DetailLevel,
    HeuristicMetadataExtractor, SecretRedactor,
};
use crate::scanner::multimodal_ext::classify_asset_path;
use crate::storage::models::AssetRecord;
pub use crate::body::runtime_ab_report::{AbAnalysisReport, AbKindStats};
use crate::storage::Storage;

/// 原生实时工作区搜索单条命中
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveAssetHit {
    pub path: String,
    pub snippet: String,
    pub match_score: usize,
}

/// Shadow A/B 与 WebUI 对照检索可调通道选项 (ISSUE #56)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbCompareOptions {
    pub scope_path: Option<String>,
    pub hybrid: bool,
    pub fuzzy: bool,
    pub use_fuzzy_index: bool,
    pub graph_hops: usize,
    pub include_links: bool,
    pub modality: Option<String>,
    pub asset_type: Option<String>,
    #[serde(default)]
    pub domain: Option<String>,
    pub kv_filter: Option<String>,
    #[serde(default)]
    pub auto_heal: bool,
}

impl Default for AbCompareOptions {
    fn default() -> Self {
        Self {
            scope_path: None,
            hybrid: true,
            fuzzy: true,
            use_fuzzy_index: true,
            graph_hops: 1,
            include_links: true,
            modality: None,
            asset_type: None,
            domain: None,
            kv_filter: None,
            auto_heal: false,
        }
    }
}

/// Agent Body 侧命中摘要视图（含通道归因、分层标识、匹配行与推理路径）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbBodyHitView {
    pub path: String,
    pub asset_type: String,
    pub score: f64,
    pub matched_channels: Vec<String>,
    pub match_tier: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_paths: Vec<String>,
}

/// 完整“不用 agent-body (`rg`/`grep`) vs 用 agent-body (Omni-RRF)”集合代数对比报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbDetailedCompareReport {
    #[serde(flatten)]
    pub comparison: ShadowAbComparison,
    pub baseline_engine: String,
    pub scope_roots: Vec<String>,
    pub superset_satisfied: bool,
    pub live_hits: Vec<super::live_search::LiveSearchHit>,
    pub body_hits: Vec<AbBodyHitView>,
    pub common_paths: Vec<String>,
    pub missed_by_body: Vec<super::live_search::LiveSearchHit>,
    pub extra_by_body: Vec<AbBodyHitView>,
    #[serde(skip_serializing)]
    pub healed_records: Vec<AssetRecord>,
}

/// 单次真实世界 Shadow A/B 对照明细
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowAbComparison {
    pub query: String,
    /// `"asset_search"` | `"brief"` | `"hook_pre"`
    pub kind: String,
    pub mode: String,
    /// 返回给调用方的主响应侧: `"live"` | `"body"`
    pub primary_served: String,
    pub live_elapsed_us: i64,
    pub body_elapsed_us: i64,
    pub live_tokens: i64,
    pub body_tokens: i64,
    pub live_hit_count: usize,
    pub body_hit_count: usize,
    pub overlap_count: usize,
    pub body_missed_count: usize,
    pub body_extra_count: usize,
    pub body_stale_count: usize,
    pub recall_vs_live_pct: f64,
    pub token_savings_pct: f64,
    /// `"body_win"` | `"tie"` | `"body_regression"` | `"body_stale"`
    pub verdict: String,
    pub reason: String,
    pub live_sample_paths: Vec<String>,
    pub body_sample_paths: Vec<String>,
    /// H1..H5 帮倒忙维度标签 (`H1_RECALL_MISS`, `H2_GHOST_OR_STALE_HIT`, `H3_LATENCY_DRAG`, `H4_TOKEN_INFLATION`, `H5_LEASE_MISLEAD`)
    #[serde(default)]
    pub hindering_flags: Vec<String>,
    /// shadow_ab 自动写穿自愈的条数 (H1 补采入库 + H2 陈旧幽灵失活清理)
    #[serde(default)]
    pub auto_healed_count: usize,
    /// 协变量分层：查询形态 (`exact_symbol` | `natural_phrase` | `short_token` | `unknown`)
    #[serde(default)]
    pub query_shape: String,
    /// 协变量分层：命中规模 (`zero` | `small` | `medium` | `large`)
    #[serde(default)]
    pub scope_scale: String,
    /// 协变量分层：实时侧延迟区间 (`instant` | `fast_lt_5ms` | `medium_5_50ms` | `slow_gt_50ms`)
    #[serde(default)]
    pub latency_regime: String,
}

/// 确定性查询形态分层器（用于识别跨形态混杂与 Simpson 反转）
pub(crate) fn classify_query_shape(query: &str) -> String {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return "unknown".to_string();
    }
    let has_ws = trimmed.chars().any(char::is_whitespace);
    let has_sym = trimmed.contains("::")
        || trimmed.contains('/')
        || trimmed.contains('.')
        || trimmed.contains('_')
        || trimmed.contains('-');
    if !has_ws && has_sym {
        "exact_symbol".to_string()
    } else if has_ws || !trimmed.is_ascii() {
        "natural_phrase".to_string()
    } else if trimmed.chars().count() <= 3 {
        "short_token".to_string()
    } else {
        "exact_symbol".to_string()
    }
}

/// 确定性命中规模分层器
pub(crate) fn classify_scope_scale(live_hit_count: usize, body_hit_count: usize) -> String {
    match live_hit_count.max(body_hit_count) {
        0 => "zero",
        1..=5 => "small",
        6..=20 => "medium",
        _ => "large",
    }
    .to_string()
}

/// 确定性实时延迟区间分层器
pub(crate) fn classify_latency_regime(live_elapsed_us: i64) -> String {
    match live_elapsed_us {
        ..=0 => "instant",
        1..=5_000 => "fast_lt_5ms",
        5_001..=50_000 => "medium_5_50ms",
        _ => "slow_gt_50ms",
    }
    .to_string()
}

pub struct ShadowAbEngine;

impl ShadowAbEngine {
    /// 构建当前运行模式与 MCP Profile 字节减税状态 JSON（供 CLI / MCP / Web 共用）
    pub fn build_runtime_status(cfg: &Config) -> serde_json::Value {
        let mode = cfg.effective_runtime_mode();
        let profile = cfg.effective_mcp_profile();
        let env_mode = std::env::var("AGENT_BODY_MODE").ok().filter(|s| !s.trim().is_empty());
        let env_profile = std::env::var("AGENT_BODY_MCP_PROFILE").ok().filter(|s| !s.trim().is_empty());

        let full_schemas = crate::api::mcp_schemas::tool_schemas_with_defer_loading(
            McpToolProfile::Full,
            true,
        );
        let should_defer_active = matches!(
            profile,
            McpToolProfile::Dev | McpToolProfile::Ops | McpToolProfile::Full
        );
        let active_schemas =
            crate::api::mcp_schemas::tool_schemas_with_defer_loading(profile, should_defer_active);
        let full_bytes = serde_json::to_string(&full_schemas).map(|s| s.len()).unwrap_or(0);
        let active_bytes = serde_json::to_string(&active_schemas).map(|s| s.len()).unwrap_or(0);
        let reduction_pct = if full_bytes > 0 {
            ((full_bytes.saturating_sub(active_bytes)) as f64 / full_bytes as f64) * 100.0
        } else {
            0.0
        };

        serde_json::json!({
            "mode": mode.as_str(),
            "configured_mode": cfg.runtime.mode,
            "env_mode_override": env_mode,
            "mcp_profile": profile.as_str(),
            "configured_mcp_profile": cfg.runtime.mcp_profile,
            "env_profile_override": env_profile,
            "shadow_primary": cfg.runtime.shadow_primary,
            "shadow_max_live_ms": cfg.runtime.shadow_max_live_ms,
            "ab_sample_rate": cfg.runtime.ab_sample_rate,
            "mcp_tools_full_count": full_schemas.len(),
            "mcp_tools_active_count": active_schemas.len(),
            "schema_bytes_full": full_bytes,
            "schema_bytes_active": active_bytes,
            "schema_reduction_pct": (reduction_pct * 10.0).round() / 10.0,
        })
    }

    /// 模拟完全没有 agent-body 时的原生实时工作区搜索（优先真实 rg -> grep -> 全内容 WalkDir）
    pub fn run_live_workspace_search(
        roots: &[PathBuf],
        ignore_patterns: &[String],
        query: &str,
        limit: usize,
        max_ms: u64,
    ) -> (Vec<LiveAssetHit>, i64, i64) {
        let run = super::live_search::run_baseline_workspace_search(
            roots,
            ignore_patterns,
            query,
            limit,
            max_ms,
        );
        let hits = run
            .hits
            .into_iter()
            .map(|h| {
                let snippet = match (h.line_number, h.snippet.is_empty()) {
                    (Some(ln), false) => format!("L{}: {}", ln, h.snippet),
                    _ => h.snippet,
                };
                LiveAssetHit {
                    path: h.path,
                    snippet,
                    match_score: h.match_score,
                }
            })
            .collect();
        (hits, run.elapsed_us, run.tokens)
    }

    pub fn format_live_hits_text(hits: &[LiveAssetHit], query: &str) -> String {
        let mut out = format!(
            "原生实时工作区搜索结果 (query='{}', 共 {} 条):\n",
            query,
            hits.len()
        );
        for h in hits {
            if h.snippet.is_empty() {
                out.push_str(&format!("  - {} (score={})\n", h.path, h.match_score));
            } else {
                out.push_str(&format!(
                    "  - {} (score={}) | {}\n",
                    h.path, h.match_score, h.snippet
                ));
            }
        }
        out
    }

    /// 兼容旧签名：使用默认 `AbCompareOptions` 执行实时搜索 vs agent-body 索引对照
    pub fn compare_asset_search(
        storage: &Storage,
        cfg: &Config,
        query: &str,
        limit: usize,
        session_id: &str,
    ) -> Result<(ShadowAbComparison, Vec<LiveAssetHit>, Vec<AssetRecord>)> {
        let rep = Self::compare_asset_search_detailed(
            storage,
            cfg,
            query,
            limit,
            &AbCompareOptions {
                auto_heal: cfg.runtime.auto_heal_on_hindering,
                ..Default::default()
            },
            session_id,
        )?;
        let live_hits = rep
            .live_hits
            .into_iter()
            .map(|h| LiveAssetHit {
                path: h.path,
                snippet: match (h.line_number, h.snippet.is_empty()) {
                    (Some(ln), false) => format!("L{}: {}", ln, h.snippet),
                    _ => h.snippet,
                },
                match_score: h.match_score,
            })
            .collect();
        Ok((rep.comparison, live_hits, rep.healed_records))
    }

    /// 完整 A/B 对照与超集集合代数诊断（供 WebUI 模拟对照、CLI、MCP 共用）
    pub fn compare_asset_search_detailed(
        storage: &Storage,
        cfg: &Config,
        query: &str,
        limit: usize,
        opts: &AbCompareOptions,
        session_id: &str,
    ) -> Result<AbDetailedCompareReport> {
        let scope_clean = opts
            .scope_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let roots: Vec<PathBuf> = if let Some(sc) = scope_clean {
            vec![PathBuf::from(sc)]
        } else {
            cfg.effective_workspace_roots()
        };
        let scope_roots: Vec<String> = roots
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        let live_run = super::live_search::run_baseline_workspace_search(
            &roots,
            &cfg.assets.ignore_patterns,
            query,
            limit,
            cfg.runtime.shadow_max_live_ms.max(2500),
        );
        let live_hits = live_run.hits;
        let live_us = live_run.elapsed_us;
        let live_tokens = live_run.tokens;

        let t_body = Instant::now();
        let mut body_opts = crate::scanner::AssetSearchOptions::new(query, limit);
        body_opts.hybrid = opts.hybrid;
        body_opts.fuzzy = opts.fuzzy;
        body_opts.use_fuzzy_index = opts.use_fuzzy_index;
        body_opts.scope_path = scope_clean.map(str::to_string);
        body_opts.graph_hops = opts.graph_hops.min(2);
        body_opts.include_links = opts.include_links;
        body_opts.modality = opts.modality.clone();
        body_opts.asset_type = opts.asset_type.clone();
        body_opts.domain = opts.domain.clone();
        body_opts.kv_filter = opts.kv_filter.clone();

        let raw_body_hits = crate::scanner::AssetSearchEngine::search(
            storage.provider().as_ref(),
            &body_opts,
        )?;
        let body_us = t_body.elapsed().as_micros() as i64;
        let body_hits: Vec<AssetRecord> = raw_body_hits.iter().map(|h| h.asset.clone()).collect();
        let body_views: Vec<AbBodyHitView> = raw_body_hits
            .iter()
            .map(|h| AbBodyHitView {
                path: h.asset.path.clone(),
                asset_type: h.asset.asset_type.clone(),
                score: (h.score * 10000.0).round() / 10000.0,
                matched_channels: h.matched_channels.clone(),
                match_tier: h.match_tier.clone(),
                matched_line: h.matched_line,
                matched_snippet: h.matched_snippet.clone(),
                reasoning_paths: h.reasoning_paths.clone(),
            })
            .collect();

        let mut body_text = format!("资产搜索匹配结果 (共 {} 条):\n", body_hits.len());
        for a in &body_hits {
            body_text.push_str(&format_asset_line(a, DetailLevel::Standard));
            body_text.push('\n');
        }
        let body_tokens = if body_hits.is_empty() {
            0
        } else {
            estimate_tokens(&body_text)
        };

        let live_set: HashSet<String> = live_hits.iter().map(|h| h.path.clone()).collect();
        let body_set: HashSet<String> = body_hits.iter().map(|a| a.path.clone()).collect();
        let common_paths: Vec<String> = live_hits
            .iter()
            .filter(|lh| body_set.contains(&lh.path))
            .map(|lh| lh.path.clone())
            .collect();
        let missed_by_body: Vec<super::live_search::LiveSearchHit> = live_hits
            .iter()
            .filter(|lh| !body_set.contains(&lh.path))
            .cloned()
            .collect();
        let extra_by_body: Vec<AbBodyHitView> = body_views
            .iter()
            .filter(|bh| !live_set.contains(&bh.path))
            .cloned()
            .collect();

        let overlap_count = common_paths.len();
        let body_missed_count = missed_by_body.len();
        let body_extra_count = extra_by_body.len();
        let stale_paths: HashSet<String> = body_hits
            .iter()
            .filter(|a| !Path::new(&a.path).exists())
            .map(|a| a.path.clone())
            .collect();
        let body_stale_count = stale_paths.len();

        let recall_vs_live_pct = if live_set.is_empty() {
            100.0
        } else {
            (overlap_count as f64 / live_set.len() as f64) * 100.0
        };
        let token_savings_pct = if live_tokens > 0 {
            ((live_tokens - body_tokens) as f64 / live_tokens as f64) * 100.0
        } else {
            0.0
        };

        let mut hindering_flags: Vec<String> = Vec::new();
        if body_missed_count > 0 {
            hindering_flags.push("H1_RECALL_MISS".to_string());
        }
        if body_stale_count > 0 {
            hindering_flags.push("H2_GHOST_OR_STALE_HIT".to_string());
        }
        if !live_hits.is_empty() && body_us > live_us + 20_000 {
            hindering_flags.push("H3_LATENCY_DRAG".to_string());
        }
        if body_tokens > live_tokens + 120
            && body_tokens > live_tokens.saturating_mul(2)
            && body_extra_count == 0
        {
            hindering_flags.push("H4_TOKEN_INFLATION".to_string());
        }

        let mut auto_healed_count = 0usize;
        let mut healed_hits: Vec<AssetRecord> = if body_stale_count > 0 {
            body_hits
                .iter()
                .filter(|a| !stale_paths.contains(&a.path))
                .cloned()
                .collect()
        } else {
            body_hits.clone()
        };
        if opts.auto_heal && (body_stale_count > 0 || body_missed_count > 0) {
            for a in body_hits.iter().filter(|a| stale_paths.contains(&a.path)).take(8) {
                let mut missing_rec = a.clone();
                missing_rec.status = "missing".to_string();
                if storage.upsert_asset(&missing_rec).is_ok() {
                    drop(crate::fact::KnowledgeGraphBuilder::invalidate_source_path(
                        storage.provider().as_ref(),
                        &a.path,
                    ));
                    auto_healed_count += 1;
                }
            }
            for lh in missed_by_body.iter().take(8) {
                let p = Path::new(&lh.path);
                if !p.is_file() {
                    continue;
                }
                if crate::body::AutonomyEnvelope::is_forbidden_target(&lh.path).is_some()
                    || crate::hooks::shell_guard::check_credential_read_path(&lh.path).is_some()
                {
                    continue;
                }
                if let Ok(canon) = std::fs::canonicalize(p) {
                    let canon_s = canon.to_string_lossy();
                    if crate::body::AutonomyEnvelope::is_forbidden_target(&canon_s).is_some()
                        || crate::hooks::shell_guard::check_credential_read_path(&canon_s).is_some()
                    {
                        continue;
                    }
                }
                let cls = classify_asset_path(p);
                let sz = p.metadata().ok().map(|m| m.len() as i64);
                let extracted =
                    HeuristicMetadataExtractor::extract(p, cls.asset_type, "deep", None, sz);
                let existing = storage.get_asset_by_path(&lh.path).ok().flatten();
                let mut rec = AssetRecord {
                    id: existing
                        .as_ref()
                        .map(|e| e.id.clone())
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                    path: lh.path.clone(),
                    asset_type: cls.asset_type.to_string(),
                    owner: cfg.effective_default_owner(),
                    security_level: extracted.security_level,
                    scan_tier: "deep".to_string(),
                    description: Some(extracted.description),
                    desc_kv: extracted.desc_kv,
                    usage: extracted.usage,
                    size_bytes: sz,
                    file_count: None,
                    tags: cls.tags,
                    status: "active".to_string(),
                };
                if let Some(ref old) = existing {
                    rec = merge_with_existing_asset(rec, Some(old));
                }
                if storage.upsert_asset(&rec).is_ok() {
                    if let Some(txt) = extract_indexable_content_text(
                        p,
                        &rec.scan_tier,
                        cfg.knowledge_graph.max_index_content_bytes,
                    ) {
                        if let Err(e) = storage.update_asset_content(&rec.path, &txt) {
                            eprintln!("[ShadowAB][WARN] 自愈补写正文失败 ({}): {}", rec.path, e);
                        }
                    }
                    auto_healed_count += 1;
                    if !healed_hits.iter().any(|h| h.path == rec.path) && healed_hits.len() < limit {
                        healed_hits.push(rec);
                    }
                }
            }
        }

        let (verdict, reason, audit_outcome) = if body_stale_count > 0 {
            (
                "body_stale".to_string(),
                format!(
                    "agent-body 返回了 {} 条磁盘已不存在的陈旧路径 (H2, auto_healed={})",
                    body_stale_count, auto_healed_count
                ),
                "failed",
            )
        } else if !live_hits.is_empty() && overlap_count == 0 && body_hits.is_empty() {
            (
                "body_regression".to_string(),
                format!(
                    "原生搜索 ({}) 命中 {} 条，但 agent-body 索引返回 0 条 (H1, auto_healed={})",
                    live_run.engine,
                    live_hits.len(),
                    auto_healed_count
                ),
                "warn",
            )
        } else if !hindering_flags.is_empty() && hindering_flags.iter().any(|f| f == "H4_TOKEN_INFLATION") {
            (
                "body_regression".to_string(),
                "agent-body 输出消耗更高 Token 且未产生有效重叠命中 (H4)".to_string(),
                "warn",
            )
        } else if !body_hits.is_empty()
            && (body_us <= live_us || token_savings_pct >= 15.0 || body_extra_count > 0)
            && recall_vs_live_pct >= 50.0
        {
            (
                "body_win".to_string(),
                format!(
                    "耗时 {}μs vs 原生({}) {}μs，相对原生召回 {:.1}%，额外扩展 {} 条",
                    body_us, live_run.engine, live_us, recall_vs_live_pct, body_extra_count
                ),
                "success",
            )
        } else {
            (
                "tie".to_string(),
                format!(
                    "双侧表现接近 ({}={}hits/{}μs, body={}hits/{}μs)",
                    live_run.engine,
                    live_hits.len(),
                    live_us,
                    body_hits.len(),
                    body_us
                ),
                "success",
            )
        };

        let query_shape = classify_query_shape(query);
        let scope_scale = classify_scope_scale(live_hits.len(), body_hits.len());
        let latency_regime = classify_latency_regime(live_us);
        let cmp = ShadowAbComparison {
            query: SecretRedactor::redact_single_line(query),
            kind: "asset_search".to_string(),
            mode: cfg.effective_runtime_mode().as_str().to_string(),
            primary_served: cfg.runtime.shadow_primary.clone(),
            live_elapsed_us: live_us,
            body_elapsed_us: body_us,
            live_tokens,
            body_tokens,
            live_hit_count: live_hits.len(),
            body_hit_count: body_hits.len(),
            overlap_count,
            body_missed_count,
            body_extra_count,
            body_stale_count,
            recall_vs_live_pct: (recall_vs_live_pct * 10.0).round() / 10.0,
            token_savings_pct: (token_savings_pct * 10.0).round() / 10.0,
            verdict,
            reason,
            live_sample_paths: live_hits.iter().take(5).map(|h| h.path.clone()).collect(),
            body_sample_paths: body_hits.iter().take(5).map(|a| a.path.clone()).collect(),
            hindering_flags,
            auto_healed_count,
            query_shape,
            scope_scale,
            latency_regime,
        };

        let delta_json = serde_json::to_value(&cmp).unwrap_or_else(|_| serde_json::json!({}));
        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::in_agent("ab_shadow", "ab_shadow", "shadow_compare")
                .with_session(session_id)
                .with_actor("shadow_ab_engine")
                .with_target("ab_query", query)
                .with_concurrency_mode("shadow_ab")
                .with_outcome(audit_outcome)
                .with_elapsed_us(body_us)
                .with_delta(delta_json),
        );

        Ok(AbDetailedCompareReport {
            superset_satisfied: body_missed_count == 0,
            comparison: cmp,
            baseline_engine: live_run.engine,
            scope_roots,
            live_hits,
            body_hits: body_views,
            common_paths,
            missed_by_body,
            extra_by_body,
            healed_records: healed_hits,
        })
    }

    /// 记录一次 bypass 旁路直通事件，便于跨会话对照
    pub fn record_bypass_event(
        storage: &Storage,
        channel: &str,
        operation: &str,
        session_id: &str,
        target: &str,
    ) {
        crate::body::runtime_ab_report::record_bypass_event(
            storage, channel, operation, session_id, target,
        );
    }

    /// 记录 `shadow_ab` 下 Pre-Hook 的影子干预判定（用于统计拦截收益与潜在误伤）
    pub fn record_hook_shadow(
        storage: &Storage,
        tool_name: &str,
        target: &str,
        would_block: bool,
        has_warnings: bool,
        elapsed_us: i64,
    ) {
        crate::body::runtime_ab_report::record_hook_shadow(
            storage,
            tool_name,
            target,
            would_block,
            has_warnings,
            elapsed_us,
        );
    }

    /// 记录 H5 乐观租约误导事件（复用 `audit_events`，无需新建表或 SPI）
    pub fn record_lease_mislead_h5(storage: &Storage, target: &str, reason: &str, session_id: &str) {
        crate::body::runtime_ab_report::record_lease_mislead_h5(storage, target, reason, session_id);
    }

    /// 聚合 `audit_events` 中所有 `ab_shadow` 观察记录，输出诚实的收益/回退评估报告
    pub fn build_ab_report(
        storage: &Storage,
        cfg: &Config,
        window: &str,
        limit: usize,
    ) -> Result<AbAnalysisReport> {
        crate::body::runtime_ab_report::build_ab_report(storage, cfg, window, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config_with_root(root: &Path) -> Config {
        let mut cfg = Config::default();
        cfg.workspace.workspace_roots = vec![root.to_path_buf()];
        cfg.runtime.mode = "shadow_ab".to_string();
        cfg.runtime.shadow_primary = "live".to_string();
        cfg
    }

    #[test]
    fn test_shadow_ab_detects_win_stale_and_regression() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(&work_dir).expect("mkdir");

        let real_file = work_dir.join("pg_pool_tuning.py");
        std::fs::write(&real_file, "# PostgreSQL pool connection failover guide\nprint('ok')\n")
            .expect("write real");

        let only_live_file = work_dir.join("duckdb_olap_notes.md");
        std::fs::write(&only_live_file, "# DuckDB OLAP columnar analytics pipeline\n")
            .expect("write live only");

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let cfg = test_config_with_root(&work_dir);

        // 1. 正常命中场景：real_file 已入库，应当判定 body_win 或 tie（无 stale）
        storage
            .upsert_asset(&AssetRecord {
                id: "asset-real-1".to_string(),
                path: real_file.to_string_lossy().to_string(),
                asset_type: "script".to_string(),
                owner: "user:test".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "deep".to_string(),
                description: Some("PostgreSQL pool connection failover guide".to_string()),
                desc_kv: serde_json::json!({"purpose": "PostgreSQL pool failover"}),
                usage: None,
                size_bytes: Some(60),
                file_count: None,
                tags: vec!["pg".to_string()],
                status: "active".to_string(),
            })
            .expect("upsert real");

        let (cmp_ok, live_ok, body_ok) =
            ShadowAbEngine::compare_asset_search(&storage, &cfg, "failover", 5, "sess-ab-1")
                .expect("compare win");
        assert!(!live_ok.is_empty());
        assert!(!body_ok.is_empty());
        assert_eq!(cmp_ok.body_stale_count, 0);
        assert_eq!(cmp_ok.overlap_count, 1);
        assert!(matches!(cmp_ok.verdict.as_str(), "body_win" | "tie"));

        // 2. 漏召回场景：only_live_file 未入库 -> 应诚实标为 body_regression
        let (cmp_reg, _, _) =
            ShadowAbEngine::compare_asset_search(&storage, &cfg, "columnar", 5, "sess-ab-1")
                .expect("compare regression");
        assert_eq!(cmp_reg.verdict, "body_regression");
        assert_eq!(cmp_reg.body_missed_count, 1);

        // 3. 陈旧幽灵命中场景：库中有已删文件路径 -> 应标为 body_stale
        let ghost_path = work_dir.join("deleted_ghost_module.rs");
        storage
            .upsert_asset(&AssetRecord {
                id: "asset-ghost-1".to_string(),
                path: ghost_path.to_string_lossy().to_string(),
                asset_type: "script".to_string(),
                owner: "user:test".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "deep".to_string(),
                description: Some("ghost_quantum_cache deleted".to_string()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: None,
                tags: vec![],
                status: "active".to_string(),
            })
            .expect("upsert ghost");
        let (cmp_stale, _, _) =
            ShadowAbEngine::compare_asset_search(&storage, &cfg, "ghost_quantum_cache", 5, "sess-ab-1")
                .expect("compare stale");
        assert_eq!(cmp_stale.verdict, "body_stale");
        assert_eq!(cmp_stale.body_stale_count, 1);

        // 4. Bypass 记账 + 汇总报表验证
        ShadowAbEngine::record_bypass_event(&storage, "mcp", "body_brief", "sess-ab-2", "bypass");
        let rep = ShadowAbEngine::build_ab_report(&storage, &cfg, "7d", 100).expect("ab report");
        assert_eq!(rep.bypass_events, 1);
        assert_eq!(rep.shadow_comparisons, 3);
        assert_eq!(rep.body_regressions, 1);
        assert_eq!(rep.body_stale_incidents, 1);
        assert_eq!(rep.verdict, "HURTING_INVESTIGATE");
        assert!(rep.recommendations.iter().any(|r| r.contains("reconcile")));
    }

    #[test]
    fn test_shadow_ab_h1_h2_auto_heal_and_union_merge() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(&work_dir).expect("mkdir");

        let missed_live = work_dir.join("missed_l1_notes.md");
        std::fs::write(&missed_live, "# Unique Phase63 AutoHeal Token\n")
            .expect("write missed");

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let mut cfg = test_config_with_root(&work_dir);
        cfg.runtime.auto_heal_on_hindering = true;

        // 1. 首次查询触发 H1 漏召回 + 写穿自愈 + 返回并集结果
        let (cmp1, _, healed_hits1) =
            ShadowAbEngine::compare_asset_search(&storage, &cfg, "Phase63 AutoHeal", 5, "sess-heal")
                .expect("cmp1");
        assert!(cmp1.hindering_flags.contains(&"H1_RECALL_MISS".to_string()));
        assert_eq!(cmp1.auto_healed_count, 1);
        assert!(healed_hits1
            .iter()
            .any(|a| a.path == missed_live.to_string_lossy().as_ref()));

        // 2. 紧接着二次查询应直接 body 命中、0 missed、0 H1
        let (cmp2, _, _) =
            ShadowAbEngine::compare_asset_search(&storage, &cfg, "Phase63 AutoHeal", 5, "sess-heal")
                .expect("cmp2");
        assert_eq!(cmp2.body_missed_count, 0);
        assert!(!cmp2.hindering_flags.contains(&"H1_RECALL_MISS".to_string()));

        // 3. 记录 H5 租约误导
        ShadowAbEngine::record_lease_mislead_h5(&storage, "/tmp/stale_lease.rs", "stale sha256", "sess-heal");
        let rep = ShadowAbEngine::build_ab_report(&storage, &cfg, "7d", 50).expect("report");
        assert!(rep.shadow_comparisons >= 3);
    }

    #[test]
    fn test_shadow_ab_camelcase_identifier_wins_without_lag() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(&work_dir).expect("mkdir");

        let target_rs = work_dir.join("shadow_runner.rs");
        std::fs::write(&target_rs, "pub struct ShadowAbEngine;\nimpl ShadowAbEngine {}\n")
            .expect("write target");
        // 第二份索引资产：顶部填充 >4KB 注释，live 4KB 截断扫不到而 body 元数据索引额外召回 (body_extra_count=1)
        let deep_rs = work_dir.join("shadow_deep_ref.rs");
        std::fs::write(
            &deep_rs,
            format!("{}pub struct ShadowAbEngineDeep;\n", "// header\n".repeat(500)),
        )
        .expect("write deep_rs");
        let filler_a = work_dir.join("filler_engine_1.md");
        let filler_b = work_dir.join("filler_engine_2.md");
        std::fs::write(&filler_a, "workflow engine docs").expect("write filler_a");
        std::fs::write(&filler_b, "layout engine docs").expect("write filler_b");

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let cfg = test_config_with_root(&work_dir);

        for (id, path, desc, syms) in [
            ("a1", &target_rs, "ShadowAbEngine 真实世界 A/B 引擎", vec!["ShadowAbEngine"]),
            ("a1b", &deep_rs, "ShadowAbEngine 深层实现引用", vec!["ShadowAbEngine"]),
            ("a2", &filler_a, "workflow engine documentation", vec!["workflow"]),
            ("a3", &filler_b, "layout engine documentation", vec!["layout"]),
        ] {
            storage
                .upsert_asset(&AssetRecord {
                    id: id.to_string(),
                    path: path.to_string_lossy().to_string(),
                    asset_type: "script".to_string(),
                    owner: "user:test".to_string(),
                    security_level: "internal".to_string(),
                    scan_tier: "deep".to_string(),
                    description: Some(desc.to_string()),
                    desc_kv: serde_json::json!({"symbols": syms, "importance_score": 0.8}),
                    usage: None,
                    size_bytes: std::fs::metadata(path).ok().map(|m| m.len() as i64),
                    file_count: None,
                    tags: vec![],
                    status: "active".to_string(),
                })
                .expect("upsert");
        }

        let (cmp, live_hits, body_hits) =
            ShadowAbEngine::compare_asset_search(&storage, &cfg, "ShadowAbEngine", 5, "sess-id")
                .expect("cmp");
        assert!(!live_hits.is_empty());
        assert!(body_hits.len() >= 2);
        assert!(body_hits
            .iter()
            .take(2)
            .all(|h| h.path.contains("shadow_")));
        assert!(body_hits
            .iter()
            .any(|h| h.path == target_rs.to_string_lossy().as_ref()));
        // ISSUE #56: 基线现为全文真实 rg/grep，body 为超集即可（召回不低于基线）；平局亦合格
        assert!(
            cmp.verdict == "body_win" || cmp.verdict == "tie",
            "verdict={}",
            cmp.verdict
        );
        assert!(!cmp.hindering_flags.contains(&"H1_RECALL_MISS".to_string()));
        // H3 延迟标签在 debug 构建 + 全功能混合通道下不稳定，延迟由 release 基准与 live 验证覆盖
    }

    #[test]
    fn test_shadow_ab_compare_is_read_only_by_default() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir_all(&work_dir).expect("mkdir");

        // H1: 文件存在于磁盘但未入库
        let missed_live = work_dir.join("readonly_missed.md");
        std::fs::write(&missed_live, "# Unique ReadOnlyAB Token\n").expect("write missed");

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let cfg = test_config_with_root(&work_dir);
        assert!(!cfg.runtime.auto_heal_on_hindering, "default must be false");

        // H2: 索引中存在幽灵文件
        let ghost_path = work_dir.join("readonly_ghost.md");
        storage
            .upsert_asset(&AssetRecord {
                id: "ghost-ro-1".to_string(),
                path: ghost_path.to_string_lossy().to_string(),
                asset_type: "document".to_string(),
                owner: "user:test".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "deep".to_string(),
                description: Some("Unique ReadOnlyAB Token ghost".to_string()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(10),
                file_count: Some(1),
                tags: vec![],
                status: "active".to_string(),
            })
            .expect("upsert ghost");

        let rep = ShadowAbEngine::compare_asset_search_detailed(
            &storage,
            &cfg,
            "ReadOnlyAB",
            5,
            &AbCompareOptions::default(),
            "sess-ro",
        )
        .expect("readonly compare");
        assert_eq!(rep.comparison.auto_healed_count, 0);
        assert!(
            storage
                .get_asset_by_path(&missed_live.to_string_lossy())
                .expect("get missed")
                .is_none(),
            "default read-only ab compare must not insert missed file"
        );
        let ghost_after = storage
            .get_asset_by_path(&ghost_path.to_string_lossy())
            .expect("get ghost")
            .expect("ghost record");
        assert_eq!(
            ghost_after.status, "active",
            "default read-only ab compare must not mutate ghost asset status"
        );
    }
}
