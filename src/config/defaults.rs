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

pub(super) fn default_fast_weight_min_glue_delta() -> f32 {
    -0.03
}

pub(super) fn default_fast_weight_max_unlearn_leak() -> f32 {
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

/// Phase 97: 随机化对照组默认关闭——开启即代表知情同意（延迟臂短期内拿不到指引）
pub(super) fn default_false_flag() -> bool {
    false
}

/// Phase 97: 延迟臂会话比例默认 50%
pub(super) fn default_token_guard_eagle_ab_control_pct() -> u8 {
    50
}

/// Phase 97: 延迟投递默认 600s（> 结局窗 300s）
pub(super) fn default_token_guard_eagle_ab_defer_seconds() -> u64 {
    600
}

/// Phase 97: 随机化盐默认值
pub(super) fn default_token_guard_eagle_ab_salt() -> String {
    "v1".to_string()
}

/// Phase 98: 机制随机化延迟臂会话比例默认 50%
pub(super) fn default_token_guard_mech_ab_control_pct() -> u8 {
    50
}

/// Phase 98: 机制随机化延迟生效时长默认 600s（> 结局窗 300s）
pub(super) fn default_token_guard_mech_ab_defer_seconds() -> u64 {
    600
}

/// Phase 98: 机制随机化盐默认值（与 Eagle 处方盐独立，不混池）
pub(super) fn default_token_guard_mech_ab_salt() -> String {
    "v1".to_string()
}

/// Phase 98: 参与随机化的机制清单默认值（outline 寄生于 guard 切片产物，故随 guard 组）
pub(super) fn default_token_guard_mech_ab_mechanisms() -> String {
    "guard,distill,read_ledger".to_string()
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
    120
}

pub(super) fn default_token_guard_distill_max_bytes() -> usize {
    6144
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

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            mode: default_runtime_mode(),
            mcp_profile: default_mcp_profile(),
            shadow_primary: default_shadow_primary(),
            shadow_max_live_ms: default_shadow_max_live_ms(),
            ab_sample_rate: default_ab_sample_rate(),
            auto_heal_on_hindering: default_true_flag(),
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
            token_guard_outline_enabled: default_true_flag(),
            token_guard_outline_max_bytes: default_token_guard_outline_max_bytes(),
            token_guard_watermark_enabled: default_true_flag(),
            token_guard_context_window_tokens: default_token_guard_context_window_tokens(),
            token_guard_watermark_compact_pct: default_token_guard_watermark_compact_pct(),
            token_guard_watermark_emergency_pct: default_token_guard_watermark_emergency_pct(),
            token_guard_eagle_remedy_enabled: default_false_flag(),
            token_guard_eagle_ab_enabled: default_false_flag(),
            token_guard_eagle_ab_control_pct: default_token_guard_eagle_ab_control_pct(),
            token_guard_eagle_ab_defer_seconds: default_token_guard_eagle_ab_defer_seconds(),
            token_guard_eagle_ab_salt: default_token_guard_eagle_ab_salt(),
            token_guard_mech_ab_enabled: default_false_flag(),
            token_guard_mech_ab_control_pct: default_token_guard_mech_ab_control_pct(),
            token_guard_mech_ab_defer_seconds: default_token_guard_mech_ab_defer_seconds(),
            token_guard_mech_ab_salt: default_token_guard_mech_ab_salt(),
            token_guard_mech_ab_mechanisms: default_token_guard_mech_ab_mechanisms(),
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

pub(super) fn default_kg_min_vec_similarity() -> f32 {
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

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: default_web_enabled(),
            host: default_web_host(),
            port: default_web_port(),
            auth_token: None,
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
