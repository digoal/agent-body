use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use anyhow::{Context, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,

    #[serde(default = "default_db_path")]
    pub db_path: PathBuf,

    #[serde(default)]
    pub workspace: WorkspaceConfig,

    #[serde(default)]
    pub memory: MemoryConfig,

    #[serde(default)]
    pub embedding: EmbeddingConfig,

    #[serde(default)]
    pub assets: AssetsConfig,

    #[serde(default)]
    pub placement: PlacementConfig,

    #[serde(default)]
    pub storage: StorageConfig,

    #[serde(default)]
    pub web: WebConfig,

    #[serde(default)]
    pub mesh: MeshConfig,

    #[serde(default)]
    pub annotation: AnnotationConfig,

    #[serde(default)]
    pub runtime: RuntimeConfig,

    #[serde(default)]
    pub evolution: EvolutionConfig,

    #[serde(default)]
    pub knowledge_graph: KnowledgeGraphConfig,

    #[serde(default)]
    pub identity: crate::body::IdentityConfig,

    #[serde(default)]
    pub policy: crate::body::PolicyConfig,

    #[serde(default)]
    pub gateway: GatewayConfig,

    #[serde(default)]
    pub fde_plugins: FdePluginConfig,

    #[serde(default)]
    pub consciousness: ConsciousnessConfig,

    #[serde(default)]
    pub hooks: Vec<crate::hooks::HookRule>,

    #[serde(default)]
    pub pipelines: Vec<crate::hooks::HookPipeline>,
}

mod defaults;
pub use defaults::{
    build_async_http_client, build_blocking_http_client, default_data_dir, default_db_path,
    default_notes_dirs, default_owner, default_shared_git_dirs, default_skills_dirs,
    default_temp_dir, default_workspace_base, default_workspace_roots, home_dir, is_loopback_url,
    process_config_path, set_process_config_path,
};
mod effective;
pub use effective::{
    check_unknown_config_keys, clear_process_effective_config, detect_unknown_toml_keys,
    effective_data_dir, process_effective_config, set_process_effective_config,
};
mod types;
mod types_ext;
pub use types::*;
mod gateway;
pub use gateway::*;
mod memory_builder;

#[cfg(test)]
thread_local! {
    static TEST_RUNTIME_MODE_OVERRIDE: std::cell::RefCell<Option<RuntimeMode>> =
        const { std::cell::RefCell::new(None) };
    static TEST_EVOLUTION_MODE_OVERRIDE: std::cell::RefCell<Option<EvolutionCollectionMode>> =
        const { std::cell::RefCell::new(None) };
    static TEST_EVOLUTION_SAMPLE_RATE_OVERRIDE: std::cell::RefCell<Option<f64>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn default_ollama_url() -> String {
    "http://localhost:11434".to_string()
}

pub(super) fn default_model() -> String {
    "nomic-embed-text".to_string()
}

pub(super) fn default_dimensions() -> usize {
    768
}

pub(super) fn default_fallback_fts_only() -> bool {
    true
}

pub(super) fn default_security_level() -> String {
    "internal".to_string()
}

pub(super) fn default_fde_plugins_enabled() -> bool {
    true
}

pub(super) fn default_fde_plugins_timeout_ms() -> u64 {
    15_000
}

pub(super) fn default_fde_plugins_require_sha256_pin() -> bool {
    true
}

impl Default for FdePluginConfig {
    fn default() -> Self {
        Self {
            enabled: default_fde_plugins_enabled(),
            plugins_dir: String::new(),
            timeout_ms: default_fde_plugins_timeout_ms(),
            require_sha256_pin: default_fde_plugins_require_sha256_pin(),
        }
    }
}

pub(super) fn default_consciousness_enabled() -> bool {
    true
}

pub(super) fn default_consciousness_mode() -> String {
    "morning_epiphany".to_string()
}

pub(super) fn default_consciousness_ignition_threshold() -> f64 {
    72.0
}

pub(super) fn default_consciousness_daily_token_budget() -> u64 {
    16_000
}

pub(super) fn default_consciousness_max_tokens_per_awakening() -> u64 {
    4_000
}

pub(super) fn default_consciousness_rumination_cooldown_hours() -> u64 {
    72
}

pub(super) fn default_consciousness_drivers_dir() -> String {
    "examples/awaken_drivers".to_string()
}

pub(super) fn default_consciousness_active_driver() -> String {
    "ollama_local".to_string()
}

pub(super) fn default_consciousness_driver_timeout_ms() -> u64 {
    20_000
}

pub(super) fn default_consciousness_require_sha256_pin() -> bool {
    true
}

pub(super) fn default_consciousness_auto_dispatch_in_daemon() -> bool {
    false
}

impl Default for ConsciousnessConfig {
    fn default() -> Self {
        Self {
            enabled: default_consciousness_enabled(),
            mode: default_consciousness_mode(),
            ignition_threshold: default_consciousness_ignition_threshold(),
            daily_token_budget: default_consciousness_daily_token_budget(),
            max_tokens_per_awakening: default_consciousness_max_tokens_per_awakening(),
            rumination_cooldown_hours: default_consciousness_rumination_cooldown_hours(),
            drivers_dir: default_consciousness_drivers_dir(),
            active_driver: default_consciousness_active_driver(),
            driver_timeout_ms: default_consciousness_driver_timeout_ms(),
            require_sha256_pin: default_consciousness_require_sha256_pin(),
            auto_dispatch_in_daemon: default_consciousness_auto_dispatch_in_daemon(),
        }
    }
}

pub(super) fn default_ignore_patterns() -> Vec<String> {
    vec![
        ".git".to_string(),
        "node_modules".to_string(),
        "__pycache__".to_string(),
        ".agent-body".to_string(),
        "target".to_string(),
        ".venv".to_string(),
        "venv".to_string(),
        "site-packages".to_string(),
        "dist-packages".to_string(),
        ".idea".to_string(),
        ".vscode".to_string(),
        "dist".to_string(),
        "build".to_string(),
        ".next".to_string(),
        ".nuxt".to_string(),
        ".cache".to_string(),
        "coverage".to_string(),
        ".pytest_cache".to_string(),
        ".mypy_cache".to_string(),
        ".ruff_cache".to_string(),
        "*_wheel_extract".to_string(),
        "*.whl.extract".to_string(),
    ]
}

impl Default for Config {
    fn default() -> Self {
        Self {
            data_dir: default_data_dir(),
            db_path: default_db_path(),
            workspace: WorkspaceConfig::default(),
            memory: MemoryConfig::default(),
            embedding: EmbeddingConfig::default(),
            assets: AssetsConfig::default(),
            placement: PlacementConfig::default(),
            storage: StorageConfig::default(),
            web: WebConfig::default(),
            mesh: MeshConfig::default(),
            annotation: AnnotationConfig::default(),
            runtime: RuntimeConfig::default(),
            evolution: EvolutionConfig::default(),
            knowledge_graph: KnowledgeGraphConfig::default(),
            identity: crate::body::IdentityConfig::default(),
            policy: crate::body::PolicyConfig::default(),
            gateway: GatewayConfig::default(),
            fde_plugins: FdePluginConfig::default(),
            consciousness: ConsciousnessConfig::default(),
            hooks: vec![],
            pipelines: vec![],
        }
    }
}

/// 纯函数解析配置文件查找优先级：`custom_path` > `AGENT_BODY_CONFIG` > `~/.agent-body/config.toml`
pub fn resolve_config_path_with(
    custom_path: Option<&Path>,
    agent_body_env: Option<&str>,
) -> PathBuf {
    if let Some(p) = custom_path {
        return p.to_path_buf();
    }
    if let Some(v) = agent_body_env.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(v);
    }
    default_data_dir().join("config.toml")
}

impl Config {
    /// 展开 `~/` 路径；当 `data_dir` 被自定义而 `db_path` 仍为默认值时自动联动到 `<data_dir>/body.db`
    pub fn normalize_paths(&mut self) {
        defaults::normalize_config_paths(self);
    }

    /// 注入文档承诺的环境变量覆盖（如 `AGENT_BODY_WEB_TOKEN`）
    pub fn apply_env_overrides(&mut self) {
        defaults::apply_config_env_overrides(self);
    }

    /// 获取有效工作区基准目录
    pub fn effective_workspace_base(&self) -> PathBuf {
        self.workspace.base_dir.clone()
    }

    /// 获取有效工作区代码根目录列表
    pub fn effective_workspace_roots(&self) -> Vec<PathBuf> {
        if self.workspace.workspace_roots.is_empty() {
            default_workspace_roots()
        } else {
            self.workspace.workspace_roots.clone()
        }
    }

    /// 获取有效临时工作目录
    pub fn effective_temp_dir(&self) -> PathBuf {
        self.workspace.temp_dir.clone()
    }

    /// 解析当前生效的运行模式（`AGENT_BODY_MODE` > override 文件 > `[runtime].mode`）
    pub fn effective_runtime_mode(&self) -> RuntimeMode {
        #[cfg(test)]
        if let Some(m) = TEST_RUNTIME_MODE_OVERRIDE.with(|cell| *cell.borrow()) {
            return m;
        }
        if let Ok(env_mode) = std::env::var("AGENT_BODY_MODE") {
            if let Some(m) = RuntimeMode::parse_str(&env_mode) {
                return m;
            }
        }
        if !cfg!(test) {
            if let Some(m) = Self::read_mode_override_in(&self.data_dir) {
                return m;
            }
        }
        RuntimeMode::parse_str(&self.runtime.mode).unwrap_or(RuntimeMode::BodyOnly)
    }

    #[cfg(test)]
    pub(crate) fn set_test_runtime_mode_override(mode: Option<RuntimeMode>) -> Option<RuntimeMode> {
        TEST_RUNTIME_MODE_OVERRIDE.with(|cell| cell.replace(mode))
    }

    pub fn read_mode_override_in(dir: &Path) -> Option<RuntimeMode> {
        for name in ["runtime_mode.override", "execution_mode.override"] {
            if let Ok(raw) = std::fs::read_to_string(dir.join(name)) {
                if let Some(m) = RuntimeMode::parse_str(&raw) {
                    return Some(m);
                }
            }
        }
        None
    }

    /// 解析当前生效的 MCP 工具暴露档位（环境变量 `AGENT_BODY_MCP_PROFILE` 优先于 `[runtime].mcp_profile`）
    pub fn effective_mcp_profile(&self) -> McpToolProfile {
        if let Ok(env_prof) = std::env::var("AGENT_BODY_MCP_PROFILE") {
            if let Some(p) = McpToolProfile::parse_str(&env_prof) {
                return p;
            }
        }
        McpToolProfile::parse_str(&self.runtime.mcp_profile).unwrap_or(McpToolProfile::Core)
    }

    /// 持久化更新 `[runtime]` 配置并写回配置文件（保持 0600 安全权限）
    pub fn update_runtime_mode(
        custom_path: Option<&Path>,
        mode: RuntimeMode,
        shadow_primary: Option<&str>,
        mcp_profile: Option<McpToolProfile>,
    ) -> Result<(PathBuf, Self)> {
        let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
        let config_path = resolve_config_path_with(
            custom_path,
            ab_env.as_deref(),
        );
        let mut cfg = Self::load_or_default(custom_path)?;
        cfg.runtime.mode = mode.as_str().to_string();
        if let Some(primary) = shadow_primary {
            cfg.runtime.shadow_primary = primary.trim().to_ascii_lowercase();
        }
        if let Some(profile) = mcp_profile {
            cfg.runtime.mcp_profile = profile.as_str().to_string();
        }
        cfg.validate()?;
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建配置目录失败: {:?}", parent))?;
            restrict_private_permissions(parent, true);
        }
        let toml_str = toml::to_string_pretty(&cfg).context("序列化配置失败")?;
        std::fs::write(&config_path, toml_str)
            .with_context(|| format!("写入配置文件失败: {:?}", config_path))?;
        restrict_private_permissions(&config_path, false);
        Ok((config_path, cfg))
    }

    /// 解析当前生效的演进数据采集档位（`AGENT_BODY_EVOLUTION_COLLECT` 优先于 `[evolution].collection_mode`）
    pub fn effective_evolution_mode(&self) -> EvolutionCollectionMode {
        #[cfg(test)]
        if let Some(m) = TEST_EVOLUTION_MODE_OVERRIDE.with(|cell| *cell.borrow()) {
            return m;
        }
        if let Ok(env_mode) = std::env::var("AGENT_BODY_EVOLUTION_COLLECT") {
            if let Some(m) = EvolutionCollectionMode::parse_str(&env_mode) {
                return m;
            }
        }
        EvolutionCollectionMode::parse_str(&self.evolution.collection_mode)
            .unwrap_or(EvolutionCollectionMode::Standard)
    }

    /// 解析当前生效的 `deep` 静默 Shadow A/B 采样率（测试态支持线程局部覆盖）
    pub fn effective_evolution_shadow_sample_rate(&self) -> f64 {
        #[cfg(test)]
        if let Some(r) = TEST_EVOLUTION_SAMPLE_RATE_OVERRIDE.with(|cell| *cell.borrow()) {
            return r;
        }
        if self.evolution.shadow_sample_rate.is_finite() {
            self.evolution.shadow_sample_rate.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_evolution_mode_override(
        mode: Option<EvolutionCollectionMode>,
    ) -> Option<EvolutionCollectionMode> {
        TEST_EVOLUTION_MODE_OVERRIDE.with(|cell| cell.replace(mode))
    }

    #[cfg(test)]
    pub(crate) fn set_test_evolution_sample_rate_override(rate: Option<f64>) -> Option<f64> {
        TEST_EVOLUTION_SAMPLE_RATE_OVERRIDE.with(|cell| cell.replace(rate))
    }

    /// 持久化更新 `[evolution]` 配置并写回配置文件（保持 0600 安全权限与其余字段完整）
    pub fn update_evolution_config(
        custom_path: Option<&Path>,
        mode: EvolutionCollectionMode,
        snapshot_interval_secs: Option<u64>,
        shadow_sample_rate: Option<f64>,
        harvest_enabled: Option<bool>,
    ) -> Result<(PathBuf, Self)> {
        let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
        let config_path = resolve_config_path_with(custom_path, ab_env.as_deref());
        let mut cfg = Self::load_or_default(custom_path)?;
        cfg.evolution.collection_mode = mode.as_str().to_string();
        if let Some(interval) = snapshot_interval_secs {
            cfg.evolution.snapshot_interval_secs = interval;
        }
        if let Some(rate) = shadow_sample_rate {
            cfg.evolution.shadow_sample_rate = rate;
        }
        if let Some(enabled) = harvest_enabled {
            cfg.evolution.harvest_enabled = enabled;
        }
        cfg.validate()?;
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建配置目录失败: {:?}", parent))?;
            restrict_private_permissions(parent, true);
        }
        let toml_str = toml::to_string_pretty(&cfg).context("序列化配置失败")?;
        std::fs::write(&config_path, toml_str)
            .with_context(|| format!("写入配置文件失败: {:?}", config_path))?;
        restrict_private_permissions(&config_path, false);
        Ok((config_path, cfg))
    }

    /// 获取有效 SKILL 目录列表
    pub fn effective_skills_dirs(&self) -> Vec<PathBuf> {
        if self.workspace.skills_dirs.is_empty() {
            default_skills_dirs()
        } else {
            self.workspace.skills_dirs.clone()
        }
    }

    /// 获取有效笔记资料目录列表
    pub fn effective_notes_dirs(&self) -> Vec<PathBuf> {
        if self.workspace.notes_dirs.is_empty() {
            default_notes_dirs()
        } else {
            self.workspace.notes_dirs.clone()
        }
    }

    /// 获取有效共享/开源仓库目录列表
    pub fn effective_shared_git_dirs(&self) -> Vec<PathBuf> {
        if self.workspace.shared_git_dirs.is_empty() {
            default_shared_git_dirs()
        } else {
            self.workspace.shared_git_dirs.clone()
        }
    }

    /// 获取构建缓存只读巡检目录列表（合并 shared_git、workspace_roots 与 base/{src,work,shared_git}，并规范化去重）
    pub fn effective_build_cache_scan_dirs(&self) -> Vec<PathBuf> {
        let base = self.effective_workspace_base();
        let mut raw_candidates = self.effective_shared_git_dirs();
        raw_candidates.extend(self.effective_workspace_roots());
        raw_candidates.push(base.join("src"));
        raw_candidates.push(base.join("work"));
        raw_candidates.push(base.join("shared_git"));

        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for dir in raw_candidates {
            if !dir.is_dir() {
                continue;
            }
            let key = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            if seen.insert(key) {
                out.push(dir);
            }
        }
        out
    }

    /// 获取有效默认归属主体
    pub fn effective_default_owner(&self) -> String {
        let trimmed = self.placement.default_owner.trim();
        if trimmed.is_empty() {
            default_owner()
        } else {
            trimmed.to_string()
        }
    }

    /// 返回允许导出/GC/沙盒直写的安全临时根目录白名单
    pub fn allowed_temp_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for cand in [
            self.effective_temp_dir(),
            PathBuf::from("/tmp"),
            std::env::temp_dir(),
        ] {
            if !roots.contains(&cand) {
                roots.push(cand);
            }
        }
        roots
    }

    /// 校验路径是否安全位于受允许临时目录白名单内（拦截目录穿越与软链接逃逸）
    pub fn is_allowed_temp_path(&self, path: &Path) -> bool {
        if !path.is_absolute() {
            return false;
        }
        if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return false;
        }
        let allowed = self.allowed_temp_roots();
        if !allowed.iter().any(|r| path.starts_with(r)) {
            return false;
        }
        // 向上回溯至最深已存在祖先目录进行 canonicalize，杜绝嵌套不存在子目录借软链接祖先逃逸
        let mut cursor = Some(path);
        while let Some(cur) = cursor {
            if cur.exists() {
                if let Ok(canon) = std::fs::canonicalize(cur) {
                    return allowed.iter().any(|r| {
                        std::fs::canonicalize(r)
                            .map(|cr| canon.starts_with(&cr))
                            .unwrap_or_else(|_| canon.starts_with(r))
                    });
                }
                return false;
            }
            cursor = cur.parent();
        }
        false
    }

    /// 校验配置参数合法性与依赖关系
    pub fn validate(&self) -> Result<()> {
        if self.web.enabled && self.web.port < 1024 {
            anyhow::bail!("web.port ({}) 不能小于 1024 (特权端口限制)", self.web.port);
        }
        if self.embedding.dimensions == 0 {
            anyhow::bail!("embedding.dimensions 不能为 0");
        }
        match self.storage.provider.as_str() {
            "sqlite" | "postgres" | "duckdb" => {}
            other => anyhow::bail!(
                "未知存储后端: '{}'，仅支持 'sqlite' / 'postgres' / 'duckdb'",
                other
            ),
        }
        if self.storage.provider == "postgres"
            && self
                .storage
                .pg_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
        {
            anyhow::bail!("当 storage.provider 设置为 'postgres' 时，必须配置非空 storage.pg_url 连接串");
        }
        self.memory.validate(self.storage.pg_url.as_deref())?;
        self.policy.validate()?;
        self.gateway.validate()?;
        self.evolution.validate()?;
        for peer in &self.mesh.peers {
            if !(peer.starts_with("http://") || peer.starts_with("https://")) {
                anyhow::bail!("mesh.peers 中的 '{}' 必须以 http:// 或 https:// 开头", peer);
            }
        }
        if self.mesh.enabled {
            if self.mesh.timeout_ms < 100 || self.mesh.timeout_ms > 60_000 {
                anyhow::bail!(
                    "mesh.timeout_ms ({}) 必须位于 100..=60000 毫秒之间",
                    self.mesh.timeout_ms
                );
            }
            if self.mesh.replay_window_secs == 0 || self.mesh.replay_window_secs > 3600 {
                anyhow::bail!(
                    "mesh.replay_window_secs ({}) 必须位于 1..=3600 秒之间",
                    self.mesh.replay_window_secs
                );
            }
            if self.mesh.max_transfer_bytes == 0 || self.mesh.max_transfer_bytes > 50 * 1024 * 1024 {
                anyhow::bail!(
                    "mesh.max_transfer_bytes ({}) 必须位于 1..=52428800 (50MB) 之间",
                    self.mesh.max_transfer_bytes
                );
            }
            let has_web_token = self
                .web
                .auth_token
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            let has_shared_secret = self
                .mesh
                .shared_secret
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            let has_peer_keys = !self.mesh.peer_keys.is_empty();
            if !self.mesh.peers.is_empty() && !has_web_token && !has_shared_secret && !has_peer_keys {
                anyhow::bail!(
                    "启用 mesh 联邦且配置了 peers 时，必须设置 [mesh].shared_secret、[mesh.peer_keys] 或 [web].auth_token 作为签名密钥"
                );
            }
        }
        if self.annotation.enabled && self.annotation.timeout_ms < 500 {
            anyhow::bail!(
                "annotation.timeout_ms ({}) 不能小于 500ms",
                self.annotation.timeout_ms
            );
        }
        if self.annotation.enabled && self.annotation.max_snippet_chars < 200 {
            anyhow::bail!(
                "annotation.max_snippet_chars ({}) 不能小于 200",
                self.annotation.max_snippet_chars
            );
        }
        if self.annotation.enabled && self.annotation.vision_enabled {
            if self.annotation.vision_model.trim().is_empty() {
                anyhow::bail!("启用 annotation.vision_enabled 时，annotation.vision_model 不能为空");
            }
            if self.annotation.vision_max_image_bytes < 1024
                || self.annotation.vision_max_image_bytes > 50 * 1024 * 1024
            {
                anyhow::bail!(
                    "annotation.vision_max_image_bytes ({}) 必须位于 1024..=52428800 (50MB) 之间",
                    self.annotation.vision_max_image_bytes
                );
            }
        }
        if RuntimeMode::parse_str(&self.runtime.mode).is_none() {
            anyhow::bail!(
                "未知 runtime.mode: '{}'，仅支持 'body_only' / 'bypass' / 'shadow_ab'",
                self.runtime.mode
            );
        }
        if McpToolProfile::parse_str(&self.runtime.mcp_profile).is_none() {
            anyhow::bail!(
                "未知 runtime.mcp_profile: '{}'，仅支持 'core' / 'dev' / 'ops' / 'full'",
                self.runtime.mcp_profile
            );
        }
        if !matches!(
            self.runtime.shadow_primary.trim().to_ascii_lowercase().as_str(),
            "live" | "body"
        ) {
            anyhow::bail!(
                "未知 runtime.shadow_primary: '{}'，仅支持 'live' / 'body'",
                self.runtime.shadow_primary
            );
        }
        if self.runtime.shadow_max_live_ms < 50 || self.runtime.shadow_max_live_ms > 30_000 {
            anyhow::bail!(
                "runtime.shadow_max_live_ms ({}) 必须位于 50..=30000 毫秒之间",
                self.runtime.shadow_max_live_ms
            );
        }
        if !(0.0..=1.0).contains(&self.runtime.ab_sample_rate) || self.runtime.ab_sample_rate.is_nan() {
            anyhow::bail!(
                "runtime.ab_sample_rate ({}) 必须位于 0.0..=1.0 之间",
                self.runtime.ab_sample_rate
            );
        }
        if self.runtime.token_guard_max_full_read_bytes < 4096 {
            anyhow::bail!(
                "runtime.token_guard_max_full_read_bytes ({}) 不能小于 4096",
                self.runtime.token_guard_max_full_read_bytes
            );
        }
        if self.runtime.token_guard_max_full_read_lines < 50 {
            anyhow::bail!(
                "runtime.token_guard_max_full_read_lines ({}) 不能小于 50",
                self.runtime.token_guard_max_full_read_lines
            );
        }
        if self.runtime.token_guard_auto_slice_lines < 20 {
            anyhow::bail!(
                "runtime.token_guard_auto_slice_lines ({}) 不能小于 20",
                self.runtime.token_guard_auto_slice_lines
            );
        }
        if self.runtime.token_guard_search_max_lines < 20 {
            anyhow::bail!(
                "runtime.token_guard_search_max_lines ({}) 不能小于 20",
                self.runtime.token_guard_search_max_lines
            );
        }
        if !(20..=2000).contains(&self.runtime.token_guard_distill_max_lines) {
            anyhow::bail!(
                "runtime.token_guard_distill_max_lines ({}) 必须位于 20..=2000 之间",
                self.runtime.token_guard_distill_max_lines
            );
        }
        if !(1024..=65536).contains(&self.runtime.token_guard_distill_max_bytes) {
            anyhow::bail!(
                "runtime.token_guard_distill_max_bytes ({}) 必须位于 1024..=65536 之间",
                self.runtime.token_guard_distill_max_bytes
            );
        }
        if !(5..=500).contains(&self.runtime.token_guard_read_ledger_window_steps) {
            anyhow::bail!(
                "runtime.token_guard_read_ledger_window_steps ({}) 必须位于 5..=500 之间",
                self.runtime.token_guard_read_ledger_window_steps
            );
        }
        if !(256..=8192).contains(&self.runtime.token_guard_outline_max_bytes) {
            anyhow::bail!(
                "runtime.token_guard_outline_max_bytes ({}) 必须位于 256..=8192 之间",
                self.runtime.token_guard_outline_max_bytes
            );
        }
        if !(32_000..=10_000_000).contains(&self.runtime.token_guard_context_window_tokens) {
            anyhow::bail!(
                "runtime.token_guard_context_window_tokens ({}) 必须位于 32000..=10000000 之间",
                self.runtime.token_guard_context_window_tokens
            );
        }
        if !(20..=85).contains(&self.runtime.token_guard_watermark_compact_pct) {
            anyhow::bail!(
                "runtime.token_guard_watermark_compact_pct ({}) 必须位于 20..=85 之间",
                self.runtime.token_guard_watermark_compact_pct
            );
        }
        if !(30..=95).contains(&self.runtime.token_guard_watermark_emergency_pct) {
            anyhow::bail!(
                "runtime.token_guard_watermark_emergency_pct ({}) 必须位于 30..=95 之间",
                self.runtime.token_guard_watermark_emergency_pct
            );
        }
        if self.runtime.token_guard_watermark_emergency_pct
            <= self.runtime.token_guard_watermark_compact_pct
        {
            anyhow::bail!(
                "runtime.token_guard_watermark_emergency_pct ({}) 必须大于 token_guard_watermark_compact_pct ({})",
                self.runtime.token_guard_watermark_emergency_pct,
                self.runtime.token_guard_watermark_compact_pct
            );
        }
        if !(1..=100).contains(&self.runtime.loop_breaker_cmd_threshold) {
            anyhow::bail!(
                "runtime.loop_breaker_cmd_threshold ({}) 必须位于 1..=100 之间",
                self.runtime.loop_breaker_cmd_threshold
            );
        }
        if !(1..=100).contains(&self.runtime.loop_breaker_edit_threshold) {
            anyhow::bail!(
                "runtime.loop_breaker_edit_threshold ({}) 必须位于 1..=100 之间",
                self.runtime.loop_breaker_edit_threshold
            );
        }
        if crate::hooks::verify_gate::VerifyGateMode::parse_strict(&self.runtime.verify_gate_mode)
            .is_none()
        {
            anyhow::bail!(
                "未知 runtime.verify_gate_mode: '{}'，仅支持 'off' / 'warn' / 'strict'",
                self.runtime.verify_gate_mode
            );
        }
        if !(1..=100_000).contains(&self.runtime.budget_max_tool_calls) {
            anyhow::bail!(
                "runtime.budget_max_tool_calls ({}) 必须位于 1..=100000 之间",
                self.runtime.budget_max_tool_calls
            );
        }
        if !(1..=10_000).contains(&self.runtime.budget_max_consecutive_failures) {
            anyhow::bail!(
                "runtime.budget_max_consecutive_failures ({}) 必须位于 1..=10000 之间",
                self.runtime.budget_max_consecutive_failures
            );
        }
        if self.knowledge_graph.max_section_chars < 200 || self.knowledge_graph.max_section_chars > 8000 {
            anyhow::bail!(
                "knowledge_graph.max_section_chars ({}) 必须位于 200..=8000 之间",
                self.knowledge_graph.max_section_chars
            );
        }
        if self.knowledge_graph.default_search_hops > 2 {
            anyhow::bail!(
                "knowledge_graph.default_search_hops ({}) 必须位于 0..=2 之间",
                self.knowledge_graph.default_search_hops
            );
        }
        if !self.knowledge_graph.pmi_threshold.is_finite()
            || self.knowledge_graph.pmi_threshold < 0.0
        {
            anyhow::bail!(
                "knowledge_graph.pmi_threshold ({}) 必须为非负有限数值",
                self.knowledge_graph.pmi_threshold
            );
        }
        if !self.knowledge_graph.hierarchy_boost.is_finite()
            || self.knowledge_graph.hierarchy_boost < 0.0
        {
            anyhow::bail!(
                "knowledge_graph.hierarchy_boost ({}) 必须为非负有限数值",
                self.knowledge_graph.hierarchy_boost
            );
        }
        if !self.knowledge_graph.doc_link_boost.is_finite()
            || self.knowledge_graph.doc_link_boost < 0.0
        {
            anyhow::bail!(
                "knowledge_graph.doc_link_boost ({}) 必须为非负有限数值",
                self.knowledge_graph.doc_link_boost
            );
        }
        match self.placement.default_security_level.trim().to_ascii_lowercase().as_str() {
            "public" | "internal" | "confidential" | "restricted" | "secret" => {}
            other => anyhow::bail!(
                "未知 placement.default_security_level: '{}'，仅支持 'public' / 'internal' / 'confidential' / 'restricted' / 'secret'",
                other
            ),
        }
        if self.knowledge_graph.relate_timeout_ms == 0 {
            anyhow::bail!("knowledge_graph.relate_timeout_ms 必须大于 0");
        }
        if self.knowledge_graph.relate_max_rows == 0 {
            anyhow::bail!("knowledge_graph.relate_max_rows 必须大于 0");
        }
        Ok(())
    }

    /// 解析 Relate 图谱扩展运行配置
    pub fn dictionary_path(&self) -> PathBuf {
        self.knowledge_graph
            .dictionary_path
            .clone()
            .unwrap_or_else(|| self.data_dir.join("dictionary.toml"))
    }

    pub fn resolve_relate_config(&self) -> ext_graph_relate::RelateGraphConfig {
        let db_path = self
            .knowledge_graph
            .relate_db_path
            .clone()
            .unwrap_or_else(|| self.data_dir.join("graph.rl"));
        ext_graph_relate::RelateGraphConfig {
            db_path: db_path.to_string_lossy().into_owned(),
            lib_path: self.knowledge_graph.relate_lib_path.clone(),
            read_only: false,
            timeout_ms: self.knowledge_graph.relate_timeout_ms,
            max_rows: self.knowledge_graph.relate_max_rows,
            namespace: "neo4j".to_string(),
        }
    }

    /// 按配置尝试打开 Relate 图谱引擎；`relate_enabled=false` 时返回 `Ok(None)`，
    /// 打开失败且 `relate_fallback_to_sqlite=true` 时优雅降级返回 `Ok(None)`
    pub fn try_open_relate_graph(&self) -> Result<Option<ext_graph_relate::RelateGraphEngine>> {
        if !self.knowledge_graph.relate_enabled {
            return Ok(None);
        }
        let cfg = self.resolve_relate_config();
        match ext_graph_relate::RelateGraphEngine::open(cfg) {
            Ok(eng) => Ok(Some(eng)),
            Err(e) => {
                if self.knowledge_graph.relate_fallback_to_sqlite {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
        }
    }
}

/// 在 Unix 平台将私密目录收敛为 0700、私密文件（config.toml / body.db）收敛为 0600
pub fn restrict_private_permissions(path: &Path, is_dir: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if is_dir { 0o700 } else { 0o600 };
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            if (perms.mode() & 0o777) != mode {
                perms.set_mode(mode);
                if let Err(e) = std::fs::set_permissions(path, perms) {
                    let msg = format!("收敛文件权限 {:?} 失败: {}", path, e);
                    crate::body::obs_log::emit_obs_log("WARN", "config", None, &msg, None, None);
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let (_p, _d) = (path, is_dir);
    }
}

/// 检测误写在任意子节（如 `[storage]` / `[runtime]` / `[memory]`）下的顶层路径键（`data_dir` / `db_path`），避免被 serde 静默忽略
fn detect_misplaced_storage_keys(content: &str) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    let Ok(toml::Value::Table(root)) = toml::from_str::<toml::Value>(content) else {
        return found;
    };
    for (section, val) in &root {
        if let toml::Value::Table(tbl) = val {
            if tbl.contains_key("data_dir") {
                found.push((section.clone(), "data_dir"));
            }
            if tbl.contains_key("db_path") {
                found.push((section.clone(), "db_path"));
            }
        }
    }
    found
}

pub(super) fn warn_misplaced_storage_keys(content: &str, config_path: &Path) {
    type WarnedKeySet =
        std::sync::Mutex<std::collections::HashSet<(PathBuf, String, &'static str)>>;
    static WARNED_KEYS: std::sync::OnceLock<WarnedKeySet> = std::sync::OnceLock::new();
    let misplaced = detect_misplaced_storage_keys(content);
    let cache = WARNED_KEYS.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    for (section, key) in misplaced {
        if guard.insert((config_path.to_path_buf(), section.clone(), key)) {
            let msg = format!("{:?} 中 [{}] 节包含无效键 {:?}（将被忽略）；`data_dir` 与 `db_path` 必须置于 config.toml 顶层", config_path, section, key);
            crate::body::obs_log::emit_obs_log("WARN", "config", None, &msg, None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_web_bind_env_overrides_valid_and_invalid() {
        let mut cfg = Config::default();
        assert_eq!(cfg.web.host, "127.0.0.1");
        defaults::apply_web_bind_env_overrides(&mut cfg, Some("0.0.0.0"), Some("9001"));
        assert_eq!((cfg.web.host.as_str(), cfg.web.port), ("0.0.0.0", 9001));
        defaults::apply_web_bind_env_overrides(&mut cfg, Some("not-an-ip"), Some("0"));
        assert_eq!((cfg.web.host.as_str(), cfg.web.port), ("0.0.0.0", 9001));
        defaults::apply_web_bind_env_overrides(&mut cfg, None, Some("99999"));
        assert_eq!(cfg.web.port, 9001);
    }

    use super::*;

    #[test]
    fn test_default_config() {
        let cfg = Config::default();
        assert_eq!(cfg.web.port, 8765);
        assert!(cfg.placement.default_owner.starts_with("user:"));
        assert_eq!(cfg.placement.default_security_level, "internal");
        assert!(cfg.embedding.fallback_fts_only);
        assert_eq!(cfg.memory.provider, "builtin");
        assert!(!cfg.workspace.workspace_roots.is_empty());
    }

    #[test]
    fn test_toml_roundtrip() {
        let cfg = Config::default();
        let toml_str = toml::to_string(&cfg).expect("to_string");
        let parsed: Config = toml::from_str(&toml_str).expect("from_str");
        assert_eq!(parsed.web.port, cfg.web.port);
        assert_eq!(parsed.workspace.temp_dir, cfg.workspace.temp_dir);
    }

    #[test]
    fn test_legacy_config_ignores_removed_api_port_bind() {
        let legacy_toml = r#"
data_dir = "/tmp/ab-data"
db_path = "/tmp/ab-data/body.db"
api_port = 9527
api_bind = "127.0.0.1"

[placement]
default_owner = "user:digoal"
"#;
        let parsed: Config = toml::from_str(legacy_toml).expect("legacy toml parse");
        parsed.validate().expect("legacy validate");
        assert_eq!(parsed.placement.default_owner, "user:digoal");
    }

    #[test]
    fn test_agent_body_config_env_takes_precedence() {
        let explicit = Path::new("/tmp/explicit.toml");
        assert_eq!(
            resolve_config_path_with(Some(explicit), Some("/tmp/ab.toml")),
            explicit
        );
        assert_eq!(
            resolve_config_path_with(None, Some("/tmp/ab.toml")),
            PathBuf::from("/tmp/ab.toml")
        );
        assert_eq!(
            resolve_config_path_with(None, Some("")),
            default_data_dir().join("config.toml")
        );
        assert_eq!(
            resolve_config_path_with(None, None),
            default_data_dir().join("config.toml")
        );
    }

    #[test]
    fn test_config_validation() {
        let mut cfg = Config::default();
        assert!(cfg.validate().is_ok());

        cfg.web.port = 80;
        assert!(cfg.validate().is_err());

        cfg.web.port = 8765;
        cfg.embedding.dimensions = 0;
        assert!(cfg.validate().is_err());

        cfg.embedding.dimensions = 768;
        cfg.storage.provider = "oracle".to_string();
        assert!(cfg.validate().is_err());

        cfg.storage.provider = "postgres".to_string();
        cfg.storage.pg_url = None;
        assert!(cfg.validate().is_err());

        cfg.storage.pg_url = Some("host=localhost dbname=agent_body".to_string());
        assert!(cfg.validate().is_ok());

        cfg.memory.provider = "unknown_mem".to_string();
        assert!(cfg.validate().is_err());
        cfg.memory.provider = "powercontext".to_string();
        assert!(cfg.validate().is_ok());

        cfg.annotation.timeout_ms = 100;
        assert!(cfg.validate().is_err());
        cfg.annotation.timeout_ms = 8000;
        cfg.annotation.max_snippet_chars = 50;
        assert!(cfg.validate().is_err());
        cfg.annotation.max_snippet_chars = 1200;
        assert!(cfg.validate().is_ok());

        cfg.annotation.vision_enabled = true;
        cfg.annotation.vision_max_image_bytes = 512;
        assert!(cfg.validate().is_err());
        cfg.annotation.vision_max_image_bytes = 4 * 1024 * 1024;
        assert!(cfg.validate().is_ok());

        cfg.knowledge_graph.max_section_chars = 100;
        assert!(cfg.validate().is_err());
        cfg.knowledge_graph.max_section_chars = 900;
        cfg.knowledge_graph.default_search_hops = 3;
        assert!(cfg.validate().is_err());
        cfg.knowledge_graph.default_search_hops = 1;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_mesh_validation_accepts_shared_secret_and_checks_bounds() {
        let mut cfg = Config::default();
        cfg.mesh.enabled = true;
        cfg.mesh.peers = vec!["http://127.0.0.1:8765".to_string()];
        // 未配置任何密钥应报错
        assert!(cfg.validate().is_err());

        // 仅配置 mesh.shared_secret 应通过
        cfg.mesh.shared_secret = Some("mesh-secret-xyz".to_string());
        assert!(cfg.validate().is_ok());

        // replay_window 越界检查
        cfg.mesh.replay_window_secs = 0;
        assert!(cfg.validate().is_err());
        cfg.mesh.replay_window_secs = 300;

        // timeout_ms 越界检查
        cfg.mesh.timeout_ms = 20;
        assert!(cfg.validate().is_err());
        cfg.mesh.timeout_ms = 1500;

        // max_transfer_bytes 越界检查 (>50MB)
        cfg.mesh.max_transfer_bytes = 60 * 1024 * 1024;
        assert!(cfg.validate().is_err());
        cfg.mesh.max_transfer_bytes = 10 * 1024 * 1024;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_policy_config_defaults_fail_closed_and_validates() {
        let mut cfg = Config::default();
        assert!(cfg.policy.allowed_actions.is_empty());
        assert!(cfg.validate().is_ok());

        cfg.policy.allowed_actions = vec!["env_gc".to_string()];
        cfg.policy.max_autonomy = "L1_AUTONOMIC".to_string();
        assert!(cfg.validate().is_ok());

        cfg.policy.max_autonomy = "L9".to_string();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn test_memory_config_provider_validation_and_factory() {
        let mut cfg = Config::default();
        cfg.memory.provider = "powercontext".to_string();
        cfg.memory.powercontext_url = Some("http://127.0.0.1:19999".to_string());
        let st = crate::storage::Storage::open_in_memory().expect("open_in_memory");
        let p = cfg.build_memory_provider(st);
        // PowerContext 不可达时应安全降级至 builtin
        assert_eq!(p.provider_name(), "builtin");
    }

    #[test]
    fn test_pipelines_config_deserialization() {
        let toml_str = r#"
[[pipelines]]
id = "pipe-1"
name = "测试编排"
event_pattern = "on_file_created"
debounce_ms = 250

[[pipelines.steps]]
name = "step-1"
action = { action = "exec", command = "echo ok" }
on_failure = "continue"
timeout_ms = 1000
"#;
        let parsed: Config = toml::from_str(toml_str).expect("parse pipelines");
        assert_eq!(parsed.pipelines.len(), 1);
        assert_eq!(parsed.pipelines[0].id, "pipe-1");
        assert_eq!(parsed.pipelines[0].steps.len(), 1);
    }

    #[test]
    fn test_runtime_config_modes_profiles_and_persist() {
        let mut cfg = Config::default();
        assert_eq!(cfg.effective_runtime_mode(), RuntimeMode::BodyOnly);
        assert_eq!(cfg.effective_mcp_profile(), McpToolProfile::Core);

        cfg.runtime.mode = "shadow_ab".to_string();
        cfg.runtime.mcp_profile = "core".to_string();
        cfg.runtime.shadow_primary = "live".to_string();
        assert!(cfg.validate().is_ok());

        cfg.runtime.mode = "invalid_mode".to_string();
        assert!(cfg.validate().is_err());
        cfg.runtime.mode = "bypass".to_string();
        cfg.runtime.mcp_profile = "unknown".to_string();
        assert!(cfg.validate().is_err());
        cfg.runtime.mcp_profile = "dev".to_string();
        cfg.runtime.shadow_primary = "other".to_string();
        assert!(cfg.validate().is_err());
        cfg.runtime.shadow_primary = "body".to_string();
        assert!(cfg.validate().is_ok());

        let tmp_dir = tempfile::tempdir().expect("tempdir");
        let cfg_path = tmp_dir.path().join("config.toml");
        let (written, updated) = Config::update_runtime_mode(
            Some(&cfg_path),
            RuntimeMode::ShadowAb,
            Some("live"),
            Some(McpToolProfile::Core),
        )
        .expect("update_runtime_mode");
        assert_eq!(written, cfg_path);
        assert_eq!(updated.runtime.mode, "shadow_ab");
        assert_eq!(updated.runtime.mcp_profile, "core");

        let reloaded = Config::load_or_default(Some(&cfg_path)).expect("reload");
        assert_eq!(reloaded.runtime.mode, "shadow_ab");
        assert_eq!(reloaded.runtime.mcp_profile, "core");
        assert_eq!(reloaded.runtime.shadow_primary, "live");
    }

    #[test]
    fn test_gateway_config_validate_accepts_core_and_all_aliases() {
        let mut cfg = Config::default();
        for valid in ["minimal", "core", "full", "all"] {
            cfg.gateway.profile = valid.to_string();
            assert!(cfg.gateway.validate().is_ok(), "profile '{valid}' should be valid");
        }
        cfg.gateway.profile = "invalid_gw".to_string();
        assert!(cfg.gateway.validate().is_err());
    }

    #[test]
    fn test_custom_data_dir_auto_links_db_path() {
        let tmp_dir = tempfile::tempdir().expect("tempdir");
        let custom_data = tmp_dir.path().join("isolated_data");
        let cfg_path = tmp_dir.path().join("custom.toml");

        // 仅覆盖 data_dir（省略 db_path）
        std::fs::write(
            &cfg_path,
            format!("data_dir = \"{}\"\n", custom_data.display()),
        )
        .expect("write custom toml");
        let loaded = Config::load_or_default(Some(&cfg_path)).expect("load");
        assert_eq!(loaded.data_dir, custom_data);
        assert_eq!(loaded.db_path, custom_data.join("body.db"));

        // 从默认配置拷贝并仅修改 data_dir（db_path 仍为 default_db_path）
        std::fs::write(
            &cfg_path,
            format!(
                "data_dir = \"{}\"\ndb_path = \"{}\"\n",
                custom_data.display(),
                default_db_path().display()
            ),
        )
        .expect("write copied toml");
        let loaded2 = Config::load_or_default(Some(&cfg_path)).expect("load2");
        assert_eq!(loaded2.db_path, custom_data.join("body.db"));

        // 显式指定自定义 db_path 时不覆盖
        let explicit_db = tmp_dir.path().join("explicit.db");
        std::fs::write(
            &cfg_path,
            format!(
                "data_dir = \"{}\"\ndb_path = \"{}\"\n",
                custom_data.display(),
                explicit_db.display()
            ),
        )
        .expect("write explicit toml");
        let loaded3 = Config::load_or_default(Some(&cfg_path)).expect("load3");
        assert_eq!(loaded3.db_path, explicit_db);
    }

    #[test]
    fn test_detect_misplaced_storage_keys() {
        let bad_storage = "[storage]\ndata_dir = \"/tmp/x\"\ndb_path = \"/tmp/x/body.db\"\n";
        assert_eq!(
            detect_misplaced_storage_keys(bad_storage),
            vec![
                ("storage".to_string(), "data_dir"),
                ("storage".to_string(), "db_path")
            ]
        );
        let bad_runtime_mem = "[runtime]\ndata_dir = \"/tmp/x\"\n[memory]\ndb_path = \"/tmp/x.db\"\n";
        let got = detect_misplaced_storage_keys(bad_runtime_mem);
        assert!(got.contains(&("runtime".to_string(), "data_dir")));
        assert!(got.contains(&("memory".to_string(), "db_path")));
        let good = "data_dir = \"/tmp/x\"\n[storage]\nprovider = \"sqlite\"\n";
        assert!(detect_misplaced_storage_keys(good).is_empty());
    }

    #[test]
    fn test_p1_02_web_token_env_and_p1_13_tilde_expansion() {
        let mut cfg = Config {
            data_dir: PathBuf::from("~/custom-ab-data"),
            ..Default::default()
        };
        cfg.workspace.base_dir = PathBuf::from("~/custom-ws");
        cfg.workspace.workspace_roots = vec![PathBuf::from("~/custom-ws/src")];
        cfg.normalize_paths();
        let expected_data = home_dir().join("custom-ab-data");
        assert_eq!(cfg.data_dir, expected_data);
        assert_eq!(cfg.db_path, expected_data.join("body.db"));
        assert_eq!(cfg.workspace.base_dir, home_dir().join("custom-ws"));
        assert_eq!(cfg.workspace.workspace_roots[0], home_dir().join("custom-ws/src"));

        let prev = std::env::var("AGENT_BODY_WEB_TOKEN").ok();
        std::env::set_var("AGENT_BODY_WEB_TOKEN", "env-secret-token-123456");
        cfg.web.auth_token = None;
        cfg.apply_env_overrides();
        assert_eq!(cfg.web.auth_token.as_deref(), Some("env-secret-token-123456"));
        // 显式配置的 token 不被环境变量覆盖
        cfg.web.auth_token = Some("explicit-token-999999".to_string());
        cfg.apply_env_overrides();
        assert_eq!(cfg.web.auth_token.as_deref(), Some("explicit-token-999999"));
        match prev {
            Some(v) => std::env::set_var("AGENT_BODY_WEB_TOKEN", v),
            None => std::env::remove_var("AGENT_BODY_WEB_TOKEN"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_p1_14_is_allowed_temp_path_blocks_nested_symlink_escape() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut cfg = Config::default();
        cfg.workspace.temp_dir = tmp.path().to_path_buf();
        let link = tmp.path().join("esc_etc");
        std::os::unix::fs::symlink("/etc", &link).expect("symlink");
        // 嵌套不存在子目录：直接 parent 不存在，但祖先 link 指向 /etc，必须拒绝
        let nested = link.join("nonexistent_sub").join("pwn.txt");
        assert!(
            !cfg.is_allowed_temp_path(&nested),
            "nested nonexistent child under symlink escaping temp_dir must be rejected"
        );
        // 合法嵌套不存在子目录必须允许
        let ok_nested = tmp.path().join("safe_sub").join("out.txt");
        assert!(cfg.is_allowed_temp_path(&ok_nested));
    }

    #[test]
    fn test_process_config_path_overrides_load_effective_or_default() {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                set_process_config_path(None);
            }
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let custom_ws = tmp.path().join("custom_ws");
        let cfg_path = tmp.path().join("config.toml");
        let toml_body = format!(
            "[workspace]\nbase_dir = \"{}\"\n",
            custom_ws.to_string_lossy().replace('\\', "\\\\")
        );
        std::fs::write(&cfg_path, toml_body).expect("write config");
        let _guard = ResetGuard;
        set_process_config_path(Some(&cfg_path));
        let loaded = Config::load_effective_or_default();
        assert_eq!(loaded.effective_workspace_base(), custom_ws);
    }

    #[test]
    fn test_tilde_expansion_and_new_validations() {
        let mut cfg = Config::default();
        cfg.storage.duckdb_path = Some(PathBuf::from("~/data/body.duckdb"));
        cfg.knowledge_graph.dictionary_path = Some(PathBuf::from("~/dict.txt"));
        cfg.knowledge_graph.relate_db_path = Some(PathBuf::from("~/relate.db"));
        cfg.knowledge_graph.relate_lib_path = Some(PathBuf::from("~/librelate.dylib"));
        cfg.mesh.inbox_dir = Some("~/inbox".to_string());
        cfg.mesh.transfer_allowed_roots = vec!["~/allowed".to_string()];
        defaults::normalize_config_paths(&mut cfg);
        let h = home_dir();
        assert_eq!(cfg.storage.duckdb_path, Some(h.join("data/body.duckdb")));
        assert_eq!(cfg.knowledge_graph.dictionary_path, Some(h.join("dict.txt")));
        assert_eq!(cfg.knowledge_graph.relate_db_path, Some(h.join("relate.db")));
        assert_eq!(cfg.knowledge_graph.relate_lib_path, Some(h.join("librelate.dylib")));
        assert_eq!(cfg.mesh.inbox_dir, Some(h.join("inbox").to_string_lossy().to_string()));
        assert_eq!(cfg.mesh.transfer_allowed_roots, vec![h.join("allowed").to_string_lossy().to_string()]);

        let mut bad_pg = Config::default();
        bad_pg.storage.provider = "postgres".to_string();
        bad_pg.storage.pg_url = Some("   ".to_string());
        assert!(bad_pg.validate().is_err());

        let mut upper_shadow = Config::default();
        upper_shadow.runtime.shadow_primary = "BODY".to_string();
        assert!(upper_shadow.validate().is_ok());

        let mut bad_pmi = Config::default();
        bad_pmi.knowledge_graph.pmi_threshold = f64::INFINITY;
        assert!(bad_pmi.validate().is_err());

        let mut bad_pin = Config::default();
        bad_pin.gateway.upstreams.push(GatewayUpstreamConfig {
            name: "u1".to_string(),
            command: "echo".to_string(),
            args: vec![],
            trusted_sha256: "not-a-sha256".to_string(),
            env: Default::default(),
        });
        assert!(bad_pin.validate().is_err());
    }

    #[test]
    fn test_evolution_config_defaults_validation_and_roundtrip() {
        let cfg = Config::default();
        assert_eq!(cfg.evolution.collection_mode, "standard");
        assert_eq!(cfg.evolution.snapshot_interval_secs, 21_600);
        assert!(cfg.evolution.harvest_enabled);
        assert_eq!(cfg.evolution.harvest_interval_secs, 21_600);
        assert_eq!(cfg.evolution.harvest_max_cases, 200);
        assert_eq!(cfg.evolution.harvest_max_bytes, 524_288);
        assert!((cfg.evolution.shadow_sample_rate - 0.15).abs() < f64::EPSILON);
        assert_eq!(cfg.effective_evolution_mode(), EvolutionCollectionMode::Standard);
        assert_eq!(EvolutionCollectionMode::parse_str(" DEEP "), Some(EvolutionCollectionMode::Deep));
        assert_eq!(EvolutionCollectionMode::parse_str("Off"), Some(EvolutionCollectionMode::Off));
        assert_eq!(EvolutionCollectionMode::parse_str("invalid"), None);
        assert!(cfg.validate().is_ok());

        let mut bad = cfg.clone();
        bad.evolution.collection_mode = "turbo".to_string();
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.snapshot_interval_secs = 59;
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.harvest_interval_secs = 30;
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.harvest_max_cases = 9;
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.harvest_max_bytes = 16_383;
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.shadow_sample_rate = 1.01;
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.shadow_sample_rate = f64::NAN;
        assert!(bad.validate().is_err());

        let mut bad = cfg.clone();
        bad.evolution.shadow_sample_rate = -0.1;
        assert!(bad.validate().is_err());

        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("config.toml");
        let mut initial = Config::default();
        initial.web.auth_token = Some("keep-me-secret-token".to_string());
        std::fs::write(&cfg_path, toml::to_string_pretty(&initial).expect("serialize"))
            .expect("write initial");

        let (written, updated) = Config::update_evolution_config(
            Some(&cfg_path),
            EvolutionCollectionMode::Deep,
            Some(3600),
            Some(0.25),
            Some(false),
        )
        .expect("update_evolution_config");
        assert_eq!(written, cfg_path);
        assert_eq!(updated.evolution.collection_mode, "deep");
        assert_eq!(updated.evolution.snapshot_interval_secs, 3600);
        assert!((updated.evolution.shadow_sample_rate - 0.25).abs() < f64::EPSILON);
        assert!(!updated.evolution.harvest_enabled);
        assert_eq!(updated.web.auth_token.as_deref(), Some("keep-me-secret-token"));

        let reloaded = Config::load_or_default(Some(&cfg_path)).expect("reload");
        assert_eq!(reloaded.evolution.collection_mode, "deep");
        assert_eq!(reloaded.evolution.snapshot_interval_secs, 3600);
        assert!((reloaded.evolution.shadow_sample_rate - 0.25).abs() < f64::EPSILON);
        assert!(!reloaded.evolution.harvest_enabled);
        assert_eq!(reloaded.evolution.harvest_max_cases, 200);
        assert_eq!(reloaded.evolution.harvest_max_bytes, 524_288);
        assert_eq!(reloaded.web.auth_token.as_deref(), Some("keep-me-secret-token"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cfg_path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn test_effective_data_dir_and_readonly_no_disk_write() {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                set_process_config_path(None);
                clear_process_effective_config();
            }
        }
        let _guard = ResetGuard;
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing_cfg = tmp.path().join("missing_sub").join("config.toml");
        let loaded = Config::load_readonly_or_default(Some(&missing_cfg)).expect("readonly load");
        assert!(!missing_cfg.exists(), "readonly load must not create config.toml");
        assert!(
            !missing_cfg.parent().expect("parent").exists(),
            "readonly load must not create parent directory"
        );
        assert_eq!(loaded.data_dir, default_data_dir());

        set_process_config_path(Some(&missing_cfg));
        assert_eq!(effective_data_dir(), tmp.path().join("missing_sub"));

        let custom_data = tmp.path().join("custom_data");
        let existing_cfg = tmp.path().join("real.toml");
        std::fs::write(
            &existing_cfg,
            format!("data_dir = \"{}\"\n", custom_data.display()),
        )
        .expect("write real.toml");
        set_process_config_path(Some(&existing_cfg));
        assert_eq!(effective_data_dir(), custom_data);

        set_process_config_path(None);
        let snap = Config {
            data_dir: tmp.path().join("snap_data"),
            ..Config::default()
        };
        set_process_effective_config(&snap);
        assert_eq!(effective_data_dir(), tmp.path().join("snap_data"));

        clear_process_effective_config();
        assert_eq!(effective_data_dir(), default_data_dir());
    }

    #[test]
    fn test_validate_kg_boosts_security_level_and_unknown_toml_keys() {
        let mut cfg = Config::default();
        cfg.knowledge_graph.hierarchy_boost = -0.1;
        assert!(cfg.validate().is_err());
        cfg.knowledge_graph.hierarchy_boost = f64::NAN;
        assert!(cfg.validate().is_err());
        cfg.knowledge_graph.hierarchy_boost = 0.8;

        cfg.knowledge_graph.doc_link_boost = -1.0;
        assert!(cfg.validate().is_err());
        cfg.knowledge_graph.doc_link_boost = f64::INFINITY;
        assert!(cfg.validate().is_err());
        cfg.knowledge_graph.doc_link_boost = 0.7;

        cfg.placement.default_security_level = "top_secret_invalid".to_string();
        assert!(cfg.validate().is_err());
        for valid in ["public", "internal", "confidential", "restricted", "secret"] {
            cfg.placement.default_security_level = valid.to_string();
            assert!(cfg.validate().is_ok(), "security_level '{valid}' should pass");
        }

        let toml_with_unknown_and_dynamic = r#"
mystery_top = true

[knowledge_graph]
fuzzy_enabled = false
hierarchy_boost = 1.2
doc_link_boost = 0.4
unknown_kg_knob = 42

[knowledge_graph.aliases]
pg = "postgresql"

[mesh.peer_keys]
node-a = "secret-a"

[mesh.peer_scopes]
node-a = ["read:facts"]

[placement]
default_security_level = "restricted"
typo_key = "oops"
"#;
        let unknown = detect_unknown_toml_keys(toml_with_unknown_and_dynamic);
        assert_eq!(
            unknown,
            vec![
                "knowledge_graph.unknown_kg_knob".to_string(),
                "mystery_top".to_string(),
                "placement.typo_key".to_string(),
            ]
        );
    }
}
