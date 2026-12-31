use super::*;

pub(super) fn default_memory_provider() -> String {
    "builtin".to_string()
}

pub(super) fn default_memory_pg_pool_size() -> usize {
    8
}

pub(super) fn default_memory_tenant_scope() -> String {
    "default".to_string()
}

pub(super) fn default_memory_vector_backend() -> String {
    "none".to_string()
}

pub(super) fn default_memory_seekdb_hybrid_alpha() -> f32 {
    0.5
}

pub(super) fn default_sleep_idle_cpu_pct() -> f32 {
    45.0
}

pub(super) fn default_sleep_min_events() -> usize {
    4
}

pub(super) fn default_sleep_max_batch() -> usize {
    64
}

pub(super) fn default_fast_weight_max_norm_ratio() -> f32 {
    1.50
}

pub(super) fn default_fast_weight_min_glue_delta() -> f64 {
    -0.03
}

pub(super) fn default_fast_weight_max_unlearn_leak() -> f64 {
    0.001
}

impl Default for WorkspaceConfig {
    fn default() -> Self {
        Self {
            base_dir: default_workspace_base(),
            workspace_roots: default_workspace_roots(),
            temp_dir: default_temp_dir(),
            skills_dirs: default_skills_dirs(),
            notes_dirs: default_notes_dirs(),
            shared_git_dirs: default_shared_git_dirs(),
        }
    }
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            provider: default_memory_provider(),
            pg_url: None,
            pg_pool_size: default_memory_pg_pool_size(),
            pg_tenant_scope: default_memory_tenant_scope(),
            vector_backend: default_memory_vector_backend(),
            fallback_to_sqlite: true,
            seekdb_url: None,
            seekdb_pool_size: default_memory_pg_pool_size(),
            seekdb_tenant_scope: default_memory_tenant_scope(),
            seekdb_vector_dim: 0,
            seekdb_hybrid_alpha: default_memory_seekdb_hybrid_alpha(),
            sleep_compaction_enabled: true,
            sleep_idle_cpu_pct: default_sleep_idle_cpu_pct(),
            sleep_min_events: default_sleep_min_events(),
            sleep_max_batch: default_sleep_max_batch(),
            fast_weight_enabled: false,
            fast_weight_runtime_url: String::new(),
            fast_weight_max_norm_ratio: default_fast_weight_max_norm_ratio(),
            fast_weight_min_glue_delta: default_fast_weight_min_glue_delta(),
            fast_weight_max_unlearn_leak: default_fast_weight_max_unlearn_leak(),
            powercontext_url: None,
            powercontext_scope_id: None,
            mem0_url: None,
            mem0_api_key_env: None,
            mem0_user_id: None,
            letta_url: None,
            letta_agent_id: None,
            letta_token_env: None,
        }
    }
}

pub(super) fn default_runtime_mode() -> String {
    "body_only".to_string()
}

pub(super) fn default_mcp_profile() -> String {
    "core".to_string()
}

pub(super) fn default_gateway_profile() -> String {
    "minimal".to_string()
}

pub(super) fn default_gateway_pin_policy() -> String {
    "fail_closed".to_string()
}

pub(super) fn default_gateway_timeout_ms() -> u64 {
    15_000
}

pub(super) fn default_gateway_distill_max_lines() -> usize {
    120
}

pub(super) fn default_gateway_distill_max_bytes() -> usize {
    16_384
}

pub(super) fn default_shadow_primary() -> String {
    "live".to_string()
}

pub(super) fn default_shadow_max_live_ms() -> u64 {
    800
}

pub(super) fn default_ab_sample_rate() -> f64 {
    1.0
}

pub(super) fn default_true_flag() -> bool {
    true
}

pub(super) fn default_false_flag() -> bool {
    false
}

pub(super) fn default_multimodal_tool_timeout_ms() -> u64 {
    500
}

pub(super) fn default_token_guard_max_full_read_bytes() -> usize {
    36 * 1024
}

pub(super) fn default_token_guard_max_full_read_lines() -> usize {
    600
}

pub(super) fn default_token_guard_auto_slice_lines() -> usize {
    250
}

pub(super) fn default_token_guard_search_max_lines() -> usize {
    180
}

pub(super) fn default_token_guard_distill_max_lines() -> usize {
    160
}

pub(super) fn default_token_guard_distill_max_bytes() -> usize {
    12_288
}

pub(super) fn default_token_guard_read_ledger_window_steps() -> usize {
    40
}

pub(super) fn default_token_guard_outline_max_bytes() -> usize {
    1400
}

pub(super) fn default_token_guard_context_window_tokens() -> usize {
    1_000_000
}

pub(super) fn default_token_guard_watermark_compact_pct() -> u8 {
    50
}

pub(super) fn default_token_guard_watermark_emergency_pct() -> u8 {
    75
}

pub(super) fn default_loop_breaker_cmd_threshold() -> usize {
    3
}

pub(super) fn default_loop_breaker_edit_threshold() -> usize {
    4
}

pub(super) fn default_verify_gate_mode() -> String {
    "warn".to_string()
}

pub(super) fn default_budget_max_tool_calls() -> usize {
    200
}

pub(super) fn default_budget_max_consecutive_failures() -> usize {
    8
}

pub(super) fn default_task_claim_default_ttl_secs() -> u64 {
    300
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            mode: default_runtime_mode(),
            mcp_profile: default_mcp_profile(),
            shadow_primary: default_shadow_primary(),
            shadow_max_live_ms: default_shadow_max_live_ms(),
            ab_sample_rate: default_ab_sample_rate(),
            auto_heal_on_hindering: false,
            token_guard_enabled: default_true_flag(),
            token_guard_max_full_read_bytes: default_token_guard_max_full_read_bytes(),
            token_guard_max_full_read_lines: default_token_guard_max_full_read_lines(),
            token_guard_auto_slice_lines: default_token_guard_auto_slice_lines(),
            token_guard_search_max_lines: default_token_guard_search_max_lines(),
            token_guard_distill_enabled: default_true_flag(),
            token_guard_distill_max_lines: default_token_guard_distill_max_lines(),
            token_guard_distill_max_bytes: default_token_guard_distill_max_bytes(),
            token_guard_read_ledger_enabled: default_true_flag(),
            token_guard_read_ledger_window_steps: default_token_guard_read_ledger_window_steps(),
            token_guard_outline_enabled: default_false_flag(),
            token_guard_outline_max_bytes: default_token_guard_outline_max_bytes(),
            token_guard_watermark_enabled: default_true_flag(),
            token_guard_context_window_tokens: default_token_guard_context_window_tokens(),
            token_guard_watermark_compact_pct: default_token_guard_watermark_compact_pct(),
            token_guard_watermark_emergency_pct: default_token_guard_watermark_emergency_pct(),
            loop_breaker_enabled: default_true_flag(),
            loop_breaker_cmd_threshold: default_loop_breaker_cmd_threshold(),
            loop_breaker_edit_threshold: default_loop_breaker_edit_threshold(),
            verify_gate_mode: default_verify_gate_mode(),
            budget_guard_enabled: default_true_flag(),
            budget_max_tool_calls: default_budget_max_tool_calls(),
            budget_max_consecutive_failures: default_budget_max_consecutive_failures(),
            temporal_policy_enabled: default_false_flag(),
            change_freeze_windows: Vec::new(),
            task_claim_default_ttl_secs: default_task_claim_default_ttl_secs(),
            work_receipt_auto_on_close: default_false_flag(),
        }
    }
}

pub(super) fn default_evolution_collection_mode() -> String {
    "standard".to_string()
}

pub(super) fn default_evolution_snapshot_interval_secs() -> u64 {
    21_600
}

pub(super) fn default_evolution_harvest_interval_secs() -> u64 {
    21_600
}

pub(super) fn default_evolution_harvest_max_cases() -> usize {
    200
}

pub(super) fn default_evolution_harvest_max_bytes() -> usize {
    524_288
}

pub(super) fn default_evolution_shadow_sample_rate() -> f64 {
    0.15
}

impl Default for EvolutionConfig {
    fn default() -> Self {
        Self {
            collection_mode: default_evolution_collection_mode(),
            snapshot_interval_secs: default_evolution_snapshot_interval_secs(),
            harvest_enabled: default_true_flag(),
            harvest_interval_secs: default_evolution_harvest_interval_secs(),
            harvest_max_cases: default_evolution_harvest_max_cases(),
            harvest_max_bytes: default_evolution_harvest_max_bytes(),
            shadow_sample_rate: default_evolution_shadow_sample_rate(),
        }
    }
}

pub(super) fn default_kg_enabled() -> bool {
    true
}

pub(super) fn default_kg_max_section_chars() -> usize {
    900
}

pub(super) fn default_kg_pmi_threshold() -> f64 {
    1.2
}

pub(super) fn default_kg_fuzzy_enabled() -> bool {
    true
}

pub(super) fn default_kg_hierarchy_boost() -> f64 {
    0.60
}

pub(super) fn default_kg_doc_link_boost() -> f64 {
    0.65
}

pub(super) fn default_kg_default_search_hops() -> usize {
    1
}

pub(super) fn default_kg_max_index_content_bytes() -> usize {
    131_072
}

pub(super) fn default_kg_min_vec_similarity() -> f64 {
    0.58
}

pub(super) fn default_kg_relate_timeout_ms() -> u64 {
    5000
}

pub(super) fn default_kg_relate_max_rows() -> usize {
    200
}

impl Default for KnowledgeGraphConfig {
    fn default() -> Self {
        Self {
            enabled: default_kg_enabled(),
            max_section_chars: default_kg_max_section_chars(),
            pmi_threshold: default_kg_pmi_threshold(),
            fuzzy_enabled: default_kg_fuzzy_enabled(),
            hierarchy_boost: default_kg_hierarchy_boost(),
            doc_link_boost: default_kg_doc_link_boost(),
            l2_extract_enabled: false,
            default_search_hops: default_kg_default_search_hops(),
            db_fuzzy_index: default_true_flag(),
            max_index_content_bytes: default_kg_max_index_content_bytes(),
            min_vec_similarity: default_kg_min_vec_similarity(),
            strict_identifier_vec_gate: default_true_flag(),
            aliases: std::collections::HashMap::new(),
            dictionary_path: None,
            relate_enabled: false,
            relate_db_path: None,
            relate_lib_path: None,
            relate_timeout_ms: default_kg_relate_timeout_ms(),
            relate_max_rows: default_kg_relate_max_rows(),
            relate_fallback_to_sqlite: true,
        }
    }
}

pub(super) fn default_annotation_enabled() -> bool {
    true
}

pub(super) fn default_annotation_model() -> String {
    "qwen3.5:0.8b".to_string()
}

pub(super) fn default_annotation_timeout_ms() -> u64 {
    15000
}

pub(super) fn default_annotation_max_snippet_chars() -> usize {
    1200
}

pub(super) fn default_auto_enrich_batch_size() -> usize {
    10
}

pub(super) fn default_annotation_vision_enabled() -> bool {
    false
}

pub(super) fn default_annotation_vision_model() -> String {
    "qwen3.5:0.8b".to_string()
}

pub(super) fn default_annotation_vision_max_image_bytes() -> usize {
    4 * 1024 * 1024
}

impl Default for AnnotationConfig {
    fn default() -> Self {
        Self {
            enabled: default_annotation_enabled(),
            ollama_url: default_ollama_url(),
            model: default_annotation_model(),
            timeout_ms: default_annotation_timeout_ms(),
            max_snippet_chars: default_annotation_max_snippet_chars(),
            auto_enrich_batch_size: default_auto_enrich_batch_size(),
            vision_enabled: default_annotation_vision_enabled(),
            vision_model: default_annotation_vision_model(),
            vision_max_image_bytes: default_annotation_vision_max_image_bytes(),
            multimodal_tools_enabled: default_true_flag(),
            multimodal_tool_timeout_ms: default_multimodal_tool_timeout_ms(),
        }
    }
}

pub(super) fn default_mesh_timeout_ms() -> u64 {
    1500
}

pub(super) fn default_mesh_replay_window_secs() -> u64 {
    300
}

pub(super) fn default_mesh_max_transfer_bytes() -> usize {
    10 * 1024 * 1024
}

impl Default for MeshConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            node_id: None,
            peers: vec![],
            timeout_ms: default_mesh_timeout_ms(),
            shared_secret: None,
            peer_keys: std::collections::HashMap::new(),
            peer_scopes: std::collections::HashMap::new(),
            replay_window_secs: default_mesh_replay_window_secs(),
            max_transfer_bytes: default_mesh_max_transfer_bytes(),
            inbox_dir: None,
            transfer_allowed_roots: vec![],
            ha: HaConfig::default(),
        }
    }
}

pub(super) fn default_ha_cluster_id() -> String { "default".to_string() }
pub(super) fn default_ha_lease_ttl_secs() -> u64 { 10 }
pub(super) fn default_ha_heartbeat_interval_secs() -> u64 { 2 }
pub(super) fn default_ha_standby_write_policy() -> String { "forward".to_string() }

impl Default for HaConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cluster_id: default_ha_cluster_id(),
            lease_ttl_secs: default_ha_lease_ttl_secs(),
            heartbeat_interval_secs: default_ha_heartbeat_interval_secs(),
            standby_write_policy: default_ha_standby_write_policy(),
            shared_lease_file: String::new(),
            advertise_url: String::new(),
        }
    }
}

pub(super) fn default_web_enabled() -> bool {
    true
}

pub(super) fn default_web_host() -> String {
    "127.0.0.1".to_string()
}

pub(super) fn default_web_port() -> u16 {
    8765
}

pub(super) fn default_oidc_role_claim() -> String {
    "groups".to_string()
}

pub(super) fn default_oidc_cache_ttl_secs() -> u64 {
    60
}

pub(super) fn default_oidc_clock_skew_secs() -> u64 {
    30
}

pub(super) fn default_oidc_allow_static_token_fallback() -> bool {
    true
}

impl Default for OidcConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            issuer: String::new(),
            audience: String::new(),
            jwks_uri: String::new(),
            hs256_secret_env: String::new(),
            introspection_endpoint: String::new(),
            userinfo_endpoint: String::new(),
            client_id: String::new(),
            client_secret_env: String::new(),
            role_claim: default_oidc_role_claim(),
            admin_groups: Vec::new(),
            approver_groups: Vec::new(),
            operator_groups: Vec::new(),
            cache_ttl_secs: default_oidc_cache_ttl_secs(),
            clock_skew_secs: default_oidc_clock_skew_secs(),
            allow_static_token_fallback: default_oidc_allow_static_token_fallback(),
        }
    }
}

pub(super) fn default_im_gateway_max_skew_secs() -> u64 {
    300
}

pub(super) fn default_im_gateway_dispatch_timeout_ms() -> u64 {
    5000
}

impl Default for ImGatewayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            feishu_webhook_url: String::new(),
            feishu_secret_env: String::new(),
            dingtalk_webhook_url: String::new(),
            dingtalk_secret_env: String::new(),
            slack_webhook_url: String::new(),
            slack_signing_secret_env: String::new(),
            callback_base_url: String::new(),
            max_skew_secs: default_im_gateway_max_skew_secs(),
            dispatch_timeout_ms: default_im_gateway_dispatch_timeout_ms(),
            approver_allowlist: Vec::new(),
        }
    }
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: default_web_enabled(),
            host: default_web_host(),
            port: default_web_port(),
            auth_token: None,
            oidc: OidcConfig::default(),
            im_gateway: ImGatewayConfig::default(),
        }
    }
}

pub(super) fn default_storage_provider() -> String {
    "sqlite".to_string()
}

pub(super) fn default_pg_url() -> Option<String> {
    None
}

pub(super) fn default_duckdb_path() -> Option<PathBuf> {
    None
}

pub(super) fn default_event_archive_enabled() -> bool {
    true
}

pub(super) fn default_event_retention_days() -> u32 {
    30
}

pub(super) fn default_event_archive_max_per_cycle() -> usize {
    2000
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            provider: default_storage_provider(),
            pg_url: default_pg_url(),
            duckdb_path: default_duckdb_path(),
            event_archive_enabled: default_event_archive_enabled(),
            event_retention_days: default_event_retention_days(),
            event_archive_max_per_cycle: default_event_archive_max_per_cycle(),
        }
    }
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self {
            ollama_url: default_ollama_url(),
            model: default_model(),
            dimensions: default_dimensions(),
            fallback_fts_only: default_fallback_fts_only(),
        }
    }
}

impl Default for AssetsConfig {
    fn default() -> Self {
        Self {
            auto_scan_dirs: vec![],
            ignore_patterns: default_ignore_patterns(),
        }
    }
}

impl Default for PlacementConfig {
    fn default() -> Self {
        Self {
            default_owner: default_owner(),
            default_security_level: default_security_level(),
        }
    }
}

/// 展开路径前缀 `~` / `~/` / `~\` 为当前用户 Home 目录
pub(super) fn expand_tilde_path(path: &std::path::Path) -> std::path::PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return home_dir().join(rest);
    }
    path.to_path_buf()
}

/// 展开配置中的 `~` 路径并执行 `data_dir -> db_path` 联动
pub(super) fn normalize_config_paths(cfg: &mut Config) {
    cfg.data_dir = expand_tilde_path(&cfg.data_dir);
    cfg.db_path = expand_tilde_path(&cfg.db_path);
    cfg.workspace.base_dir = expand_tilde_path(&cfg.workspace.base_dir);
    cfg.workspace.temp_dir = expand_tilde_path(&cfg.workspace.temp_dir);
    for p in &mut cfg.workspace.workspace_roots {
        *p = expand_tilde_path(p);
    }
    for p in &mut cfg.workspace.skills_dirs {
        *p = expand_tilde_path(p);
    }
    for p in &mut cfg.workspace.notes_dirs {
        *p = expand_tilde_path(p);
    }
    for p in &mut cfg.workspace.shared_git_dirs {
        *p = expand_tilde_path(p);
    }
    for p in &mut cfg.assets.auto_scan_dirs {
        *p = expand_tilde_path(p);
    }
    if let Some(p) = cfg.storage.duckdb_path.as_mut() {
        *p = expand_tilde_path(p);
    }
    if let Some(p) = cfg.knowledge_graph.dictionary_path.as_mut() {
        *p = expand_tilde_path(p);
    }
    if let Some(p) = cfg.knowledge_graph.relate_db_path.as_mut() {
        *p = expand_tilde_path(p);
    }
    if let Some(p) = cfg.knowledge_graph.relate_lib_path.as_mut() {
        *p = expand_tilde_path(p);
    }
    if let Some(s) = cfg.mesh.inbox_dir.as_mut() {
        let expanded = expand_tilde_path(Path::new(s.trim()));
        *s = expanded.to_string_lossy().to_string();
    }
    for s in &mut cfg.mesh.transfer_allowed_roots {
        let expanded = expand_tilde_path(Path::new(s.trim()));
        *s = expanded.to_string_lossy().to_string();
    }
    if cfg.data_dir != default_data_dir() && cfg.db_path == default_db_path() {
        cfg.db_path = cfg.data_dir.join("body.db");
    }
}

/// `AGENT_BODY_WEB_HOST` / `AGENT_BODY_WEB_PORT` 覆盖 `[web].host/port`（环境变量优先于配置文件；非法值忽略）
pub(super) fn apply_web_bind_env_overrides(cfg: &mut Config, host: Option<&str>, port: Option<&str>) {
    if let Some(h) = host.map(str::trim).filter(|h| !h.is_empty() && h.parse::<std::net::IpAddr>().is_ok()) {
        cfg.web.host = h.to_string();
    }
    if let Some(p) = port.and_then(|p| p.trim().parse::<u16>().ok()).filter(|p| *p > 0) {
        cfg.web.port = p;
    }
}

/// 注入环境变量覆盖（`AGENT_BODY_WEB_TOKEN` / `AGENT_BODY_AUTH_TOKEN` -> `[web].auth_token`）
pub(super) fn apply_config_env_overrides(cfg: &mut Config) {
    apply_web_bind_env_overrides(
        cfg,
        std::env::var("AGENT_BODY_WEB_HOST").ok().as_deref(),
        std::env::var("AGENT_BODY_WEB_PORT").ok().as_deref(),
    );
    let token_missing = cfg
        .web
        .auth_token
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true);
    if token_missing {
        let env_tok = std::env::var("AGENT_BODY_WEB_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("AGENT_BODY_AUTH_TOKEN")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            });
        if let Some(tok) = env_tok {
            cfg.web.auth_token = Some(tok.trim().to_string());
        }
    }
}

static PROCESS_CONFIG_PATH: std::sync::RwLock<Option<PathBuf>> =
    std::sync::RwLock::new(None);

/// 注册当前进程通过 `--config` 传入的配置文件路径，供无参 `Config::load_effective_or_default()` 统一读取。
pub fn set_process_config_path(path: Option<&std::path::Path>) {
    if let Ok(mut guard) = PROCESS_CONFIG_PATH.write() {
        *guard = path.map(std::path::Path::to_path_buf);
    }
}

/// 读取当前进程注册的 `--config` 配置文件路径。
pub fn process_config_path() -> Option<PathBuf> {
    PROCESS_CONFIG_PATH.read().ok().and_then(|g| g.clone())
}

/// 跨平台读取当前用户 Home 目录
pub fn home_dir() -> PathBuf {
    if let Ok(h) = std::env::var("HOME") {
        if !h.trim().is_empty() {
            return PathBuf::from(h);
        }
    }
    if let Ok(h) = std::env::var("USERPROFILE") {
        if !h.trim().is_empty() {
            return PathBuf::from(h);
        }
    }
    std::env::temp_dir()
}

/// 判断 URL 是否指向本机回环地址（`127.0.0.0/8` / `::1` / `::ffff:127.0.0.0/8` / `localhost` / `*.localhost`），
/// 用于在宿主机启用了 HTTP_PROXY / ALL_PROXY 时显式绕过代理直连本机服务。
/// 严格排除通配地址（`0.0.0.0` / `::`）与前缀仿冒域名（如 `127.attacker.com`）。
pub fn is_loopback_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if h.is_empty() {
        return false;
    }
    if let Ok(ip) = h.parse::<std::net::IpAddr>() {
        return ip.is_loopback()
            || matches!(
                ip,
                std::net::IpAddr::V6(v6)
                    if v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            );
    }
    h.eq_ignore_ascii_case("localhost") || h.to_ascii_lowercase().ends_with(".localhost")
}

/// 构造尊重回环直连的 blocking reqwest Client：目标为本机回环 URL 时自动禁用代理。
pub fn build_blocking_http_client(
    url: &str,
    timeout: std::time::Duration,
) -> std::result::Result<reqwest::blocking::Client, reqwest::Error> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if is_loopback_url(url) {
        builder = builder.no_proxy();
    }
    builder.build()
}

/// 构造尊重回环直连的 async reqwest Client：目标为本机回环 URL 时自动禁用代理。
pub fn build_async_http_client(
    url: &str,
    timeout: std::time::Duration,
) -> std::result::Result<reqwest::Client, reqwest::Error> {
    let mut builder = reqwest::Client::builder().timeout(timeout);
    if is_loopback_url(url) {
        builder = builder.no_proxy();
    }
    builder.build()
}

pub(crate) fn default_data_dir_with(data_dir_env: Option<&str>, home_env: Option<&str>) -> PathBuf {
    for raw in [data_dir_env, home_env].into_iter().flatten() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return expand_tilde_path(Path::new(trimmed));
        }
    }
    home_dir().join(".agent-body")
}

pub fn default_data_dir() -> PathBuf {
    default_data_dir_with(
        std::env::var("AGENT_BODY_DATA_DIR").ok().as_deref(),
        std::env::var("AGENT_BODY_HOME").ok().as_deref(),
    )
}

pub fn default_db_path() -> PathBuf {
    default_data_dir().join("body.db")
}

/// 宿主机默认工作区基准目录：优先 `$AGENT_BODY_WORKSPACE_BASE` -> `$HOME/new` (若存在) -> `$HOME/agent-body-workspace`
pub fn default_workspace_base() -> PathBuf {
    if let Ok(v) = std::env::var("AGENT_BODY_WORKSPACE_BASE") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let home = home_dir();
    let legacy_new = home.join("new");
    if legacy_new.is_dir() {
        legacy_new
    } else {
        home.join("agent-body-workspace")
    }
}

/// 宿主机默认安全临时目录：优先 `$AGENT_BODY_TMP_DIR` -> `{base}/tmp`（按 HOME/工作区天然隔离）
pub fn default_temp_dir() -> PathBuf {
    if let Ok(v) = std::env::var("AGENT_BODY_TMP_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    default_workspace_base().join("tmp")
}

pub fn default_workspace_roots() -> Vec<PathBuf> {
    let base = default_workspace_base();
    vec![
        base.join("work"),
        base.join("shared_proj"),
        base.join("src"),
        base.join("shared_git"),
    ]
}

pub fn default_skills_dirs() -> Vec<PathBuf> {
    let home = home_dir();
    let candidates = [
        default_workspace_base().join("skills"),
        home.join(".agent-body").join("skills"),
        home.join(".gemini/config/skills"),
        home.join(".gemini/skills"),
        home.join(".agents/skills"),
        home.join(".gemini/antigravity-cli/skills"),
        home.join(".gemini/antigravity-cli/builtin/skills"),
        home.join(".claude/skills"),
        home.join(".cursor/skills"),
        home.join(".codex/skills"),
        home.join(".hermes/skills"),
    ];
    let mut out = Vec::new();
    for c in candidates {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

pub fn default_notes_dirs() -> Vec<PathBuf> {
    vec![default_workspace_base().join("note")]
}

pub fn default_shared_git_dirs() -> Vec<PathBuf> {
    vec![default_workspace_base().join("shared_git")]
}

/// 从当前环境变量推导可移植默认归属主体 (`user:<username>`，缺省 `user:local`)
pub fn default_owner() -> String {
    if let Ok(u) = std::env::var("USER") {
        let t = u.trim();
        if !t.is_empty() {
            return format!("user:{}", t);
        }
    }
    if let Ok(u) = std::env::var("USERNAME") {
        let t = u.trim();
        if !t.is_empty() {
            return format!("user:{}", t);
        }
    }
    "user:local".to_string()
}

#[cfg(test)]
mod tests {
    use super::is_loopback_url;

    #[test]
    fn is_loopback_url_accepts_true_loopback_and_rfc6761_localhost() {
        for url in [
            "http://127.0.0.1:8756",
            "http://127.0.1.1:11434/api",
            "http://127.255.255.254:9000",
            "http://[::1]:8756",
            "http://[0:0:0:0:0:0:0:1]:8756",
            "http://[::ffff:127.0.0.1]:8080",
            "http://localhost:11434",
            "http://LOCALHOST.:8080",
            "http://ollama.localhost:8080",
            "  http://127.0.0.1:8756/health  ",
        ] {
            assert!(is_loopback_url(url), "expected loopback: {url}");
        }
    }

    #[test]
    fn default_data_dir_with_respects_env_precedence_and_ignores_blank() {
        use super::default_data_dir_with;
        use std::path::PathBuf;

        assert_eq!(
            default_data_dir_with(None, Some("/tmp/ab-home-only")),
            PathBuf::from("/tmp/ab-home-only")
        );
        assert_eq!(
            default_data_dir_with(Some("/tmp/ab-data-dir"), Some("/tmp/ab-home-only")),
            PathBuf::from("/tmp/ab-data-dir")
        );
        assert_eq!(
            default_data_dir_with(Some("   "), Some("/tmp/ab-home-only")),
            PathBuf::from("/tmp/ab-home-only")
        );
        assert_eq!(
            default_data_dir_with(Some(""), Some("  ")),
            super::home_dir().join(".agent-body")
        );
    }

    #[test]
    fn is_loopback_url_rejects_wildcard_spoofed_domains_and_remote_hosts() {
        for url in [
            "http://0.0.0.0:8756",
            "http://[::]:8756",
            "http://[::ffff:0.0.0.0]:8756",
            "http://127.attacker.com:8080",
            "http://127.0.0.1.attacker.com",
            "http://evil-localhost:8080",
            "http://localhost.attacker.com",
            "http://192.168.1.1:8080",
            "http://10.0.0.1:8080",
            "https://api.openai.com/v1",
            "not-a-url",
            "",
        ] {
            assert!(!is_loopback_url(url), "expected non-loopback: {url}");
        }
    }
}
