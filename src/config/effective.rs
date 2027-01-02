//! 有效配置快照、只读 `effective_data_dir()` 解析与 TOML 未知键告警 (`effective`)

use anyhow::{Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};

use super::defaults::{default_data_dir, process_config_path};
use super::{resolve_config_path_with, restrict_private_permissions, warn_misplaced_storage_keys, Config};

static PROCESS_EFFECTIVE_CONFIG: RwLock<Option<Config>> = RwLock::new(None);

/// 登记当前进程已加载的有效配置内存快照（供 `WebServer` / `BodyDaemon` / CLI 启动后零写盘读取）。
pub fn set_process_effective_config(cfg: &Config) {
    if let Ok(mut guard) = PROCESS_EFFECTIVE_CONFIG.write() {
        *guard = Some(cfg.clone());
    }
}

/// 清除当前进程的有效配置内存快照（主要用于测试隔离清理）。
pub fn clear_process_effective_config() {
    if let Ok(mut guard) = PROCESS_EFFECTIVE_CONFIG.write() {
        *guard = None;
    }
}

/// 读取当前进程的有效配置内存快照。
pub fn process_effective_config() -> Option<Config> {
    PROCESS_EFFECTIVE_CONFIG
        .read()
        .ok()
        .and_then(|g| g.clone())
}

fn non_empty_parent(path: &Path) -> Option<PathBuf> {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn resolve_data_dir_for_config_path(path: &Path) -> PathBuf {
    let is_file = std::fs::metadata(path).map(|m| m.is_file()).unwrap_or(false);
    if is_file {
        if let Ok(cfg) = Config::load_readonly_or_default(Some(path)) {
            return cfg.data_dir;
        }
    }
    non_empty_parent(path).unwrap_or_else(default_data_dir)
}

/// 统一解析当前进程生效的 `data_dir`（严格遵守 `-c` > 进程快照 > 测试隔离 > `AGENT_BODY_CONFIG` > 默认 `config.toml` > `default_data_dir()`），绝不触发写盘副作用。
pub fn effective_data_dir() -> PathBuf {
    if let Some(p) = process_config_path() {
        return resolve_data_dir_for_config_path(&p);
    }
    if let Some(cfg) = process_effective_config() {
        return cfg.data_dir;
    }
    if cfg!(test) && std::env::var_os("AGENT_BODY_CONFIG").is_none() {
        return default_data_dir();
    }
    if let Ok(env_val) = std::env::var("AGENT_BODY_CONFIG") {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return resolve_data_dir_for_config_path(Path::new(trimmed));
        }
    }
    let default_cfg = default_data_dir().join("config.toml");
    if std::fs::metadata(&default_cfg)
        .map(|m| m.is_file())
        .unwrap_or(false)
    {
        if let Ok(cfg) = Config::load_readonly_or_default(None) {
            return cfg.data_dir;
        }
    }
    default_data_dir()
}

fn allowed_top_level_keys() -> &'static [&'static str] {
    &[
        "data_dir",
        "db_path",
        "workspace",
        "memory",
        "embedding",
        "assets",
        "placement",
        "storage",
        "web",
        "mesh",
        "annotation",
        "runtime",
        "evolution",
        "knowledge_graph",
        "identity",
        "policy",
        "gateway",
        "fde_plugins",
        "consciousness",
        "hooks",
        "pipelines",
    ]
}

fn allowed_section_keys(section: &str) -> Option<&'static [&'static str]> {
    match section {
        "workspace" => Some(&[
            "base_dir",
            "workspace_roots",
            "temp_dir",
            "skills_dirs",
            "notes_dirs",
            "shared_git_dirs",
        ]),
        "memory" => Some(&[
            "provider",
            "pg_url",
            "pg_pool_size",
            "pg_tenant_scope",
            "vector_backend",
            "fallback_to_sqlite",
            "seekdb_url",
            "seekdb_pool_size",
            "seekdb_tenant_scope",
            "seekdb_vector_dim",
            "seekdb_hybrid_alpha",
            "sleep_compaction_enabled",
            "sleep_idle_cpu_pct",
            "sleep_min_events",
            "sleep_max_batch",
            "fast_weight_enabled",
            "fast_weight_runtime_url",
            "fast_weight_max_norm_ratio",
            "fast_weight_min_glue_delta",
            "fast_weight_max_unlearn_leak",
            "powercontext_url",
            "powercontext_scope_id",
            "mem0_url",
            "mem0_api_key_env",
            "mem0_user_id",
            "letta_url",
            "letta_agent_id",
            "letta_token_env",
        ]),
        "embedding" => Some(&["ollama_url", "model", "dimensions", "fallback_fts_only"]),
        "assets" => Some(&["auto_scan_dirs", "ignore_patterns"]),
        "placement" => Some(&["default_owner", "default_security_level"]),
        "storage" => Some(&[
            "provider",
            "pg_url",
            "duckdb_path",
            "event_archive_enabled",
            "event_retention_days",
            "event_archive_max_per_cycle",
        ]),
        "web" => Some(&[
            "enabled",
            "host",
            "port",
            "auth_token",
            "oidc",
            "im_gateway",
        ]),
        "web.oidc" => Some(&[
            "enabled",
            "issuer",
            "audience",
            "jwks_uri",
            "hs256_secret_env",
            "introspection_endpoint",
            "userinfo_endpoint",
            "client_id",
            "client_secret_env",
            "role_claim",
            "admin_groups",
            "approver_groups",
            "operator_groups",
            "cache_ttl_secs",
            "clock_skew_secs",
            "allow_static_token_fallback",
        ]),
        "web.im_gateway" => Some(&[
            "enabled",
            "feishu_webhook_url",
            "feishu_secret_env",
            "dingtalk_webhook_url",
            "dingtalk_secret_env",
            "slack_webhook_url",
            "slack_signing_secret_env",
            "callback_base_url",
            "max_skew_secs",
            "dispatch_timeout_ms",
            "approver_allowlist",
        ]),
        "mesh" => Some(&[
            "enabled",
            "node_id",
            "peers",
            "timeout_ms",
            "shared_secret",
            "peer_keys",
            "peer_scopes",
            "replay_window_secs",
            "max_transfer_bytes",
            "inbox_dir",
            "transfer_allowed_roots",
            "ha",
        ]),
        "mesh.ha" => Some(&[
            "enabled",
            "cluster_id",
            "lease_ttl_secs",
            "heartbeat_interval_secs",
            "standby_write_policy",
            "shared_lease_file",
            "advertise_url",
        ]),
        "annotation" => Some(&[
            "enabled",
            "ollama_url",
            "model",
            "timeout_ms",
            "max_snippet_chars",
            "auto_enrich_batch_size",
            "vision_enabled",
            "vision_model",
            "vision_max_image_bytes",
            "multimodal_tools_enabled",
            "multimodal_tool_timeout_ms",
        ]),
        "runtime" => Some(&[
            "mode",
            "mcp_profile",
            "shadow_primary",
            "shadow_max_live_ms",
            "ab_sample_rate",
            "auto_heal_on_hindering",
            "token_guard_enabled",
            "token_guard_max_full_read_bytes",
            "token_guard_max_full_read_lines",
            "token_guard_auto_slice_lines",
            "token_guard_search_max_lines",
            "token_guard_distill_enabled",
            "token_guard_distill_max_lines",
            "token_guard_distill_max_bytes",
            "token_guard_read_ledger_enabled",
            "token_guard_read_ledger_window_steps",
            "token_guard_outline_enabled",
            "token_guard_outline_max_bytes",
            "token_guard_watermark_enabled",
            "token_guard_context_window_tokens",
            "token_guard_watermark_compact_pct",
            "token_guard_watermark_emergency_pct",
            "loop_breaker_enabled",
            "loop_breaker_cmd_threshold",
            "loop_breaker_edit_threshold",
            "verify_gate_mode",
            "budget_guard_enabled",
            "budget_max_tool_calls",
            "budget_max_consecutive_failures",
            "temporal_policy_enabled",
            "change_freeze_windows",
            "task_claim_default_ttl_secs",
            "work_receipt_auto_on_close",
        ]),
        "evolution" => Some(&[
            "collection_mode",
            "snapshot_interval_secs",
            "harvest_enabled",
            "harvest_interval_secs",
            "harvest_max_cases",
            "harvest_max_bytes",
            "shadow_sample_rate",
        ]),
        "knowledge_graph" => Some(&[
            "enabled",
            "max_section_chars",
            "pmi_threshold",
            "fuzzy_enabled",
            "hierarchy_boost",
            "doc_link_boost",
            "l2_extract_enabled",
            "default_search_hops",
            "db_fuzzy_index",
            "max_index_content_bytes",
            "min_vec_similarity",
            "strict_identifier_vec_gate",
            "aliases",
            "dictionary_path",
            "relate_enabled",
            "relate_db_path",
            "relate_lib_path",
            "relate_timeout_ms",
            "relate_max_rows",
            "relate_fallback_to_sqlite",
        ]),
        "identity" => Some(&["agent_id", "principal", "profile", "sign"]),
        "policy" => Some(&[
            "allowed_actions",
            "max_autonomy",
            "mode",
            "admin_frozen",
            "trajectory_window",
        ]),
        "gateway" => Some(&[
            "enabled",
            "profile",
            "pin_policy",
            "timeout_ms",
            "distill_max_lines",
            "distill_max_bytes",
            "upstreams",
            "secret_bindings",
            "gene_pack_paths",
        ]),
        "fde_plugins" => Some(&[
            "enabled",
            "plugins_dir",
            "timeout_ms",
            "require_sha256_pin",
        ]),
        "consciousness" => Some(&[
            "enabled",
            "mode",
            "ignition_threshold",
            "daily_token_budget",
            "max_tokens_per_awakening",
            "rumination_cooldown_hours",
            "drivers_dir",
            "active_driver",
            "driver_timeout_ms",
            "require_sha256_pin",
            "auto_dispatch_in_daemon",
        ]),
        _ => None,
    }
}

fn is_dynamic_map_section(section: &str) -> bool {
    matches!(
        section,
        "mesh.peer_keys" | "mesh.peer_scopes" | "knowledge_graph.aliases"
    )
}

fn collect_unknown_in_table(
    prefix: &str,
    tbl: &toml::map::Map<String, toml::Value>,
    out: &mut Vec<String>,
) {
    if is_dynamic_map_section(prefix) {
        return;
    }
    let Some(allowed) = allowed_section_keys(prefix) else {
        return;
    };
    for (k, v) in tbl {
        let full = format!("{prefix}.{k}");
        if !allowed.contains(&k.as_str()) {
            out.push(full);
            continue;
        }
        if let toml::Value::Table(sub) = v {
            collect_unknown_in_table(&full, sub, out);
        }
    }
}

/// 扫描 TOML 内容中的顶层与已知子节未知键（自动豁免动态 HashMap 节，如 `[mesh.peer_keys]`、`[mesh.peer_scopes]`、`[knowledge_graph.aliases]`）。
pub fn detect_unknown_toml_keys(content: &str) -> Vec<String> {
    let mut unknown = Vec::new();
    let Ok(toml::Value::Table(root)) = toml::from_str::<toml::Value>(content) else {
        return unknown;
    };
    let top_allowed = allowed_top_level_keys();
    for (k, v) in &root {
        if !top_allowed.contains(&k.as_str()) {
            unknown.push(k.clone());
            continue;
        }
        if let toml::Value::Table(sub) = v {
            collect_unknown_in_table(k, sub, &mut unknown);
        }
    }
    unknown.sort();
    unknown
}

/// 只读检查配置文件中的未知键（供 `preflight` 等诊断工具使用；文件不存在或不可读时返回空列表）。
pub fn check_unknown_config_keys(config_path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return Vec::new();
    };
    detect_unknown_toml_keys(&content)
}

pub(super) fn warn_unknown_toml_keys(content: &str, config_path: &Path) {
    type WarnedUnknownSet = Mutex<HashSet<(PathBuf, String)>>;
    static WARNED_UNKNOWN: OnceLock<WarnedUnknownSet> = OnceLock::new();
    let unknown = detect_unknown_toml_keys(content);
    if unknown.is_empty() {
        return;
    }
    let cache = WARNED_UNKNOWN.get_or_init(|| Mutex::new(HashSet::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    for key in unknown {
        if guard.insert((config_path.to_path_buf(), key.clone())) {
            eprintln!(
                "[Config][WARN] unknown config key '{}' in {} (ignored by serde)",
                key,
                config_path.display()
            );
        }
    }
}

impl Config {
    fn load_from_existing_file(config_path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(config_path)
            .with_context(|| format!("读取配置文件失败: {:?}", config_path))?;
        warn_misplaced_storage_keys(&content, config_path);
        warn_unknown_toml_keys(&content, config_path);
        let mut cfg: Config = toml::from_str(&content)
            .with_context(|| format!("解析配置文件 TOML 失败: {:?}", config_path))?;
        cfg.normalize_paths();
        cfg.apply_env_overrides();
        cfg.validate()
            .with_context(|| format!("配置文件校验未通过: {:?}", config_path))?;
        Ok(cfg)
    }

    fn probe_config_exists(config_path: &Path) -> Result<bool> {
        match std::fs::metadata(config_path) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(anyhow::Error::new(e)
                .context(format!("访问配置文件失败 (可能是权限不足): {:?}", config_path))),
        }
    }

    /// 只读加载配置：与 `load_or_default` 相同的路径解析/环境变量覆盖/校验逻辑，
    /// 但当 `config.toml` 不存在时**绝不创建目录或写入默认文件**；遇权限拒绝等 I/O 错误立即报错。
    pub fn load_readonly_or_default(custom_path: Option<&Path>) -> Result<Self> {
        let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
        let config_path = resolve_config_path_with(custom_path, ab_env.as_deref());
        if Self::probe_config_exists(&config_path)? {
            Self::load_from_existing_file(&config_path)
        } else {
            let mut cfg = Config::default();
            cfg.apply_env_overrides();
            cfg.validate()?;
            Ok(cfg)
        }
    }

    /// 加载配置，若不存在则创建默认配置；遇权限拒绝等 I/O 错误立即报错，绝不静默覆盖。
    pub fn load_or_default(custom_path: Option<&Path>) -> Result<Self> {
        let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
        let config_path = resolve_config_path_with(custom_path, ab_env.as_deref());

        if Self::probe_config_exists(&config_path)? {
            Self::load_from_existing_file(&config_path)
        } else {
            let mut cfg = Config::default();
            if let Some(parent) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("创建配置目录失败: {:?}", parent))?;
                restrict_private_permissions(parent, true);
            }
            let toml_str = toml::to_string_pretty(&cfg).context("序列化默认配置失败")?;
            std::fs::write(&config_path, toml_str)
                .with_context(|| format!("写入默认配置文件失败: {:?}", config_path))?;
            restrict_private_permissions(&config_path, false);
            cfg.apply_env_overrides();
            cfg.validate()?;
            Ok(cfg)
        }
    }

    /// 零写盘加载当前进程有效配置：`-c` > 进程快照 > 测试隔离 > `AGENT_BODY_CONFIG` > 只读默认路径
    pub fn load_effective_or_default() -> Self {
        if let Some(p) = process_config_path() {
            return Self::load_readonly_or_default(Some(&p)).unwrap_or_else(|_| {
                let mut cfg = Self::default();
                if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                    cfg.data_dir = parent.to_path_buf();
                    cfg.db_path = parent.join("body.db");
                }
                cfg
            });
        }
        if let Some(cfg) = process_effective_config() {
            return cfg;
        }
        if cfg!(test) && std::env::var_os("AGENT_BODY_CONFIG").is_none() {
            return Self::default();
        }
        if let Ok(ab_env) = std::env::var("AGENT_BODY_CONFIG") {
            let trimmed = ab_env.trim();
            if !trimmed.is_empty() {
                return Self::load_readonly_or_default(Some(Path::new(trimmed))).unwrap_or_default();
            }
        }
        Self::load_readonly_or_default(None).unwrap_or_default()
    }
}
