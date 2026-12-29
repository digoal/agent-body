//! `ext-mem-seekdb`: OceanBase SeekDB 事务级双时态海马体与单引擎混合检索周边扩展。
//!
//! 严守脑体分离与微内核防腐边界：
//! - 仅单向依赖 `agent-body-sdk` 与纯 Rust `mysql` 驱动，零业务代码回流 `kernel/`；
//! - 单引擎收敛 ACID 双时态账本（`tx_epoch`）、墓碑擦除、原生 FULLTEXT 与 HNSW 向量检索；
//! - 所有表严格使用 `ext_mem_seekdb__` 前缀隔离。

pub mod engine;
pub mod schema;

use std::sync::{Arc, Mutex};

use agent_body_sdk::{
    body_module_magic, AutonomyLevel, BodyExtension, ExtensionKind, ExtensionMeta,
    ExtensionRegistrar, FunctionCallInfo, KernelServices, MigrationScript, ProcRoutine, ProcSpec,
    ProcVolatility, SDK_API_VERSION,
};

pub use engine::{
    SeekDbConfig, SeekDbEventRow, SeekDbSnapshot, SeekDbStatus, SeekDbTxEngine, SeekDbWriteInput,
    SeekDbWriteResult,
};
pub use schema::{
    compute_evidence_sha256, deterministic_feature_vector, format_vector_literal,
    parse_embedding_ref, redact_seekdb_url, validate_seekdb_url, SEEKDB_SCHEMA_CONTRACT_SQL,
};

body_module_magic!();

const MIGRATION_0_1_0: &str = include_str!("../sql/mem_seekdb--0.1.0.sql");

type CachedEngine = Arc<Mutex<Option<(SeekDbConfig, Arc<SeekDbTxEngine>)>>>;

/// 微内核 `BodyExtension` 注册入口（标准五件套）。
#[derive(Debug, Clone, Default)]
pub struct MemSeekDbExtension {
    pub seekdb_url: Option<String>,
    pub pool_size: usize,
    pub tenant_scope: String,
    pub vector_dim: usize,
    pub hybrid_alpha: f32,
    cached_engine: CachedEngine,
}

impl MemSeekDbExtension {
    pub fn with_seekdb_url(seekdb_url: impl Into<String>) -> Self {
        Self {
            seekdb_url: Some(seekdb_url.into()),
            pool_size: 8,
            tenant_scope: "default".to_string(),
            vector_dim: 0,
            hybrid_alpha: 0.5,
            cached_engine: Arc::new(Mutex::new(None)),
        }
    }

    fn build_config(&self, url: String) -> SeekDbConfig {
        let mut cfg = SeekDbConfig::new(url);
        if self.pool_size > 0 {
            cfg.pool_size = self.pool_size.clamp(1, 64);
        }
        if !self.tenant_scope.trim().is_empty() {
            cfg.tenant_scope = self.tenant_scope.trim().to_string();
        }
        cfg.vector_dim = self.vector_dim;
        if self.hybrid_alpha.is_finite() {
            cfg.hybrid_alpha = self.hybrid_alpha.clamp(0.0, 1.0);
        }
        cfg
    }

    pub fn get_or_open_engine(&self, cfg: &SeekDbConfig) -> anyhow::Result<Arc<SeekDbTxEngine>> {
        let mut guard = self
            .cached_engine
            .lock()
            .map_err(|_| anyhow::anyhow!("mem_seekdb 引擎缓存锁已中毒"))?;
        if let Some((cached_cfg, cached_eng)) = guard.as_ref() {
            if cached_cfg == cfg {
                return Ok(Arc::clone(cached_eng));
            }
        }
        let eng = Arc::new(SeekDbTxEngine::connect(cfg.clone())?);
        *guard = Some((cfg.clone(), Arc::clone(&eng)));
        Ok(eng)
    }
}

impl BodyExtension for MemSeekDbExtension {
    fn meta(&self) -> ExtensionMeta {
        ExtensionMeta {
            ext_id: "mem_seekdb".to_string(),
            version: "0.1.0".to_string(),
            kind: ExtensionKind::CompiledCrate,
            min_sdk_version: SDK_API_VERSION.to_string(),
            table_prefix: "ext_mem_seekdb__".to_string(),
            requires: vec![],
        }
    }

    fn register(&self, reg: &mut ExtensionRegistrar) -> anyhow::Result<()> {
        reg.register_migration(MigrationScript {
            version: "0.1.0".to_string(),
            upgrade_from: None,
            sql: MIGRATION_0_1_0.to_string(),
        });
        reg.register_proc(Arc::new(MemSeekDbStatusProc { ext: self.clone() }));
        reg.register_proc(Arc::new(MemSeekDbQueryProc { ext: self.clone() }));
        Ok(())
    }
}

fn reject_url_override(args: &serde_json::Value) -> anyhow::Result<()> {
    if args
        .get("seekdb_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        anyhow::bail!("安全拦截: 禁止调用方通过参数覆盖宿主机配置的 seekdb_url");
    }
    Ok(())
}

fn resolve_configured_scope(configured: &str) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.to_string()
    }
}

struct MemSeekDbStatusProc {
    ext: MemSeekDbExtension,
}

impl ProcRoutine for MemSeekDbStatusProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "ext_mem_seekdb_status",
            cli_path: &["mem", "seekdb", "status"],
            rest_route: ("GET", "/api/v1/mem/seekdb/status"),
            profiles: &["full", "ops"],
            volatility: ProcVolatility::Volatile,
            autonomy_level: AutonomyLevel::L0Observe,
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {}
            }),
            provenance_rule: Some("PR-MEM-SEEKDB"),
        }
    }

    fn invoke(
        &self,
        fcinfo: FunctionCallInfo,
        ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        reject_url_override(&fcinfo.args)?;
        let url_opt = self.ext.seekdb_url.clone().or_else(|| {
            std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });

        let payload = match url_opt {
            Some(url) => {
                let cfg = self.ext.build_config(url);
                match self.ext.get_or_open_engine(&cfg).and_then(|e| e.status()) {
                    Ok(st) => serde_json::to_value(st)?,
                    Err(e) => serde_json::json!({
                        "connected": false,
                        "fallback_active": true,
                        "detail": format!("SeekDB 不可达，已降级为本地模式: {}", e),
                    }),
                }
            }
            None => serde_json::json!({
                "connected": false,
                "fallback_active": true,
                "detail": "未配置 seekdb_url（可设置 [memory].seekdb_url 或 AGENT_BODY_MEMORY_SEEKDB_URL）",
            }),
        };

        ctx.table_am()
            .kv_put("mem_seekdb", "last_status", &payload)?;
        Ok(payload)
    }
}

struct MemSeekDbQueryProc {
    ext: MemSeekDbExtension,
}

impl ProcRoutine for MemSeekDbQueryProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "ext_mem_seekdb_query",
            cli_path: &["mem", "seekdb", "query"],
            rest_route: ("POST", "/api/v1/mem/seekdb/query"),
            profiles: &["full", "ops"],
            volatility: ProcVolatility::Stable,
            autonomy_level: AutonomyLevel::L0Observe,
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "tenant_scope": { "type": "string" },
                    "as_of_epoch": { "type": "integer" },
                    "include_history": { "type": "boolean" },
                    "limit": { "type": "integer" }
                }
            }),
            provenance_rule: Some("PR-MEM-SEEKDB"),
        }
    }

    fn invoke(
        &self,
        fcinfo: FunctionCallInfo,
        _ctx: &KernelServices,
    ) -> anyhow::Result<serde_json::Value> {
        reject_url_override(&fcinfo.args)?;
        let configured_scope = resolve_configured_scope(&self.ext.tenant_scope);
        if let Some(req_scope) = fcinfo
            .args
            .get("tenant_scope")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if req_scope != configured_scope {
                anyhow::bail!(
                    "安全拦截: 跨租户查询被拒绝 (requested='{}', configured='{}')",
                    req_scope,
                    configured_scope
                );
            }
        }

        let url = self
            .ext
            .seekdb_url
            .clone()
            .or_else(|| {
                std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .ok_or_else(|| anyhow::anyhow!("未配置 seekdb_url，无法执行 ext_mem_seekdb_query"))?;

        let query = fcinfo
            .args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let as_of_epoch = fcinfo.args.get("as_of_epoch").and_then(|v| v.as_i64());
        let include_history = fcinfo
            .args
            .get("include_history")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let limit = fcinfo
            .args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(10) as usize;

        let cfg = self.ext.build_config(url);
        let eng = self.ext.get_or_open_engine(&cfg)?;
        let snap = eng.search(query, &configured_scope, limit, as_of_epoch, include_history, None)?;
        Ok(serde_json::to_value(snap)?)
    }
}
