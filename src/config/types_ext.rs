//! 扩展配置结构体定义 (`types_ext`)
//!
//! 自 `src/config/types.rs` 拆分，保持单文件生产代码卫生规约（零外部行为变化）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::defaults::*;
use super::*;

/// 行业 Know-How 知识网络与 Omni-RRF 多路融合检索配置 (`[knowledge_graph]`, Phase 61 / ISSUE #44)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeGraphConfig {
    /// 是否启用 L1 确定性知识网络与图扩展检索
    #[serde(default = "default_kg_enabled")]
    pub enabled: bool,

    /// Heading-Aware 章节语义切片的最大字符数
    #[serde(default = "default_kg_max_section_chars")]
    pub max_section_chars: usize,

    /// 跨章节 PMI 点互信息共现边阈值
    #[serde(default = "default_kg_pmi_threshold")]
    pub pmi_threshold: f64,

    /// 是否在 Omni-RRF 中启用纯 Rust Fuzzy 模糊查询通道
    #[serde(default = "default_kg_fuzzy_enabled")]
    pub fuzzy_enabled: bool,

    /// 层级结构通道基础权重
    #[serde(default = "default_kg_hierarchy_boost")]
    pub hierarchy_boost: f64,

    /// 文档间互链通道基础权重
    #[serde(default = "default_kg_doc_link_boost")]
    pub doc_link_boost: f64,

    /// 是否允许本地 Ollama 进行章节级原子 Know-How 因果抽取 (Phase 62)
    #[serde(default)]
    pub l2_extract_enabled: bool,

    /// 检索默认图扩展跳数 (0 | 1 | 2)
    #[serde(default = "default_kg_default_search_hops")]
    pub default_search_hops: usize,

    /// 是否启用数据库侧三元组模糊索引加速 (ISSUE #56: SQLite FTS5 trigram / PG pg_trgm)
    #[serde(default = "default_true_flag")]
    pub db_fuzzy_index: bool,

    /// 单文件入库索引正文 content_text 最大字节上限 (默认 128KB，大文件保留首尾)
    #[serde(default = "default_kg_max_index_content_bytes")]
    pub max_index_content_bytes: usize,

    /// 语义向量召回最低余弦相似度门禁 (默认 0.58，防止弱相似无关资产充当多余噪音)
    #[serde(default = "default_kg_min_vec_similarity")]
    pub min_vec_similarity: f64,

    /// 对严格代码标识符查询启用精准门禁 (已命中精确/模糊/FTS 时不再填充纯语义弱相关噪声)
    #[serde(default = "default_true_flag")]
    pub strict_identifier_vec_gate: bool,

    /// 自定义行业术语别名归一化映射
    #[serde(default)]
    pub aliases: std::collections::HashMap<String, String>,

    /// 可编辑语义字典文件路径（默认 None -> `{data_dir}/dictionary.toml`）
    #[serde(default)]
    pub dictionary_path: Option<PathBuf>,

    /// 是否启用 Relate 嵌入式 openCypher 图谱引擎 (contrib/graph_relate + librelate_ffi.so)
    #[serde(default)]
    pub relate_enabled: bool,

    /// Relate 图库落盘路径（默认 None -> {data_dir}/graph.rl）
    #[serde(default)]
    pub relate_db_path: Option<PathBuf>,

    /// 可选显式指定 `librelate_ffi.so` 路径
    #[serde(default)]
    pub relate_lib_path: Option<PathBuf>,

    /// Relate 单条 Cypher 语句超时毫秒数（默认 5000）
    #[serde(default = "default_kg_relate_timeout_ms")]
    pub relate_timeout_ms: u64,

    /// Relate 查询最大返回行数（默认 200）
    #[serde(default = "default_kg_relate_max_rows")]
    pub relate_max_rows: usize,

    /// 当 Relate 共享库不可用或未同步时是否自动无损回退 SQLite/PG（默认 true）
    #[serde(default = "default_true_flag")]
    pub relate_fallback_to_sqlite: bool,
}

/// 轻量多机联邦 (Peer Mesh) 配置 (Phase 18 -> Phase 41 Wire Protocol v1.0)
/// 鉴权支持节点独立 `[mesh.peer_keys]`、全局 `[mesh].shared_secret` 或回退 `[web].auth_token`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshConfig {
    /// 是否启用联邦客户端能力（服务端 /api/v1/mesh/* 随 Web 服务常驻）
    #[serde(default)]
    pub enabled: bool,

    /// 本机节点标识（缺省自动取系统 hostname）
    #[serde(default)]
    pub node_id: Option<String>,

    /// 对等节点 Web 基地址列表，如 ["http://192.168.31.161:8765"]
    #[serde(default)]
    pub peers: Vec<String>,

    /// 单次对等节点请求超时毫秒
    #[serde(default = "default_mesh_timeout_ms")]
    pub timeout_ms: u64,

    /// Mesh 共享 HMAC 签名密钥（缺省回退至 [web].auth_token）
    #[serde(default)]
    pub shared_secret: Option<String>,

    /// 按节点 ID 指定的独立共享密钥 (node_id -> secret)
    #[serde(default)]
    pub peer_keys: std::collections::HashMap<String, String>,

    /// 按节点 ID 授权的作用域白名单 (node_id -> ["read:facts", "write:locks", "exchange:dialogue", "transfer:artifact"])
    #[serde(default)]
    pub peer_scopes: std::collections::HashMap<String, Vec<String>>,

    /// 信封防重放时间窗（秒，默认 ±300s）
    #[serde(default = "default_mesh_replay_window_secs")]
    pub replay_window_secs: u64,

    /// 跨机文件投递单文件体积上限（字节，默认 10MB）
    #[serde(default = "default_mesh_max_transfer_bytes")]
    pub max_transfer_bytes: usize,

    /// 跨机接收文件隔离沙盒收件箱路径（默认 ~/.agent-body/mesh_inbox）
    #[serde(default)]
    pub inbox_dir: Option<String>,

    /// 允许 transfer_send 读取本地源文件的根目录白名单（为空时默认仅允许当前工作目录与 ~/.agent-body）
    #[serde(default)]
    pub transfer_allowed_roots: Vec<String>,

    /// 多节点高可用控制面租约配置 (RFC 38 Wave 3)
    #[serde(default)]
    pub ha: HaConfig,
}

/// 多节点 HA 控制面租约配置 (RFC 38 Wave 3)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HaConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_ha_cluster_id")]
    pub cluster_id: String,
    #[serde(default = "default_ha_lease_ttl_secs")]
    pub lease_ttl_secs: u64,
    #[serde(default = "default_ha_heartbeat_interval_secs")]
    pub heartbeat_interval_secs: u64,
    #[serde(default = "default_ha_standby_write_policy")]
    pub standby_write_policy: String,
    #[serde(default)]
    pub shared_lease_file: String,
    #[serde(default)]
    pub advertise_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcConfig {
    #[serde(default)]
    pub enabled: bool,

    #[serde(default)]
    pub issuer: String,

    #[serde(default)]
    pub audience: String,

    #[serde(default)]
    pub jwks_uri: String,

    #[serde(default)]
    pub hs256_secret_env: String,

    #[serde(default)]
    pub introspection_endpoint: String,

    #[serde(default)]
    pub userinfo_endpoint: String,

    #[serde(default)]
    pub client_id: String,

    #[serde(default)]
    pub client_secret_env: String,

    #[serde(default = "default_oidc_role_claim")]
    pub role_claim: String,

    #[serde(default)]
    pub admin_groups: Vec<String>,

    #[serde(default)]
    pub approver_groups: Vec<String>,

    #[serde(default)]
    pub operator_groups: Vec<String>,

    #[serde(default = "default_oidc_cache_ttl_secs")]
    pub cache_ttl_secs: u64,

    #[serde(default = "default_oidc_clock_skew_secs")]
    pub clock_skew_secs: u64,

    #[serde(default = "default_oidc_allow_static_token_fallback")]
    pub allow_static_token_fallback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImGatewayConfig {
    #[serde(default)]
    pub enabled: bool,

    #[serde(default)]
    pub feishu_webhook_url: String,

    #[serde(default)]
    pub feishu_secret_env: String,

    #[serde(default)]
    pub dingtalk_webhook_url: String,

    #[serde(default)]
    pub dingtalk_secret_env: String,

    #[serde(default)]
    pub slack_webhook_url: String,

    #[serde(default)]
    pub slack_signing_secret_env: String,

    #[serde(default)]
    pub callback_base_url: String,

    #[serde(default = "default_im_gateway_max_skew_secs")]
    pub max_skew_secs: u64,

    #[serde(default = "default_im_gateway_dispatch_timeout_ms")]
    pub dispatch_timeout_ms: u64,

    #[serde(default)]
    pub approver_allowlist: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebConfig {
    #[serde(default = "default_web_enabled")]
    pub enabled: bool,

    #[serde(default = "default_web_host")]
    pub host: String,

    #[serde(default = "default_web_port")]
    pub port: u16,

    #[serde(default)]
    pub auth_token: Option<String>,

    #[serde(default)]
    pub oidc: OidcConfig,

    #[serde(default)]
    pub im_gateway: ImGatewayConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    #[serde(default = "default_storage_provider")]
    pub provider: String,

    #[serde(default = "default_pg_url")]
    pub pg_url: Option<String>,

    #[serde(default = "default_duckdb_path")]
    pub duckdb_path: Option<PathBuf>,

    #[serde(default = "default_event_archive_enabled")]
    pub event_archive_enabled: bool,

    #[serde(default = "default_event_retention_days")]
    pub event_retention_days: u32,

    #[serde(default = "default_event_archive_max_per_cycle")]
    pub event_archive_max_per_cycle: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbeddingConfig {
    #[serde(default = "default_ollama_url")]
    pub ollama_url: String,

    #[serde(default = "default_model")]
    pub model: String,

    #[serde(default = "default_dimensions")]
    pub dimensions: usize,

    #[serde(default = "default_fallback_fts_only")]
    pub fallback_fts_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetsConfig {
    #[serde(default)]
    pub auto_scan_dirs: Vec<PathBuf>,

    #[serde(default = "default_ignore_patterns")]
    pub ignore_patterns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacementConfig {
    #[serde(default = "default_owner")]
    pub default_owner: String,

    #[serde(default = "default_security_level")]
    pub default_security_level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FdePluginConfig {
    #[serde(default = "default_fde_plugins_enabled")]
    pub enabled: bool,

    #[serde(default)]
    pub plugins_dir: String,

    #[serde(default = "default_fde_plugins_timeout_ms")]
    pub timeout_ms: u64,

    #[serde(default = "default_fde_plugins_require_sha256_pin")]
    pub require_sha256_pin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsciousnessConfig {
    #[serde(default = "default_consciousness_enabled")]
    pub enabled: bool,

    #[serde(default = "default_consciousness_mode")]
    pub mode: String,

    #[serde(default = "default_consciousness_ignition_threshold")]
    pub ignition_threshold: f64,

    #[serde(default = "default_consciousness_daily_token_budget")]
    pub daily_token_budget: u64,

    #[serde(default = "default_consciousness_max_tokens_per_awakening")]
    pub max_tokens_per_awakening: u64,

    #[serde(default = "default_consciousness_rumination_cooldown_hours")]
    pub rumination_cooldown_hours: u64,

    #[serde(default = "default_consciousness_drivers_dir")]
    pub drivers_dir: String,

    #[serde(default = "default_consciousness_active_driver")]
    pub active_driver: String,

    #[serde(default = "default_consciousness_driver_timeout_ms")]
    pub driver_timeout_ms: u64,

    #[serde(default = "default_consciousness_require_sha256_pin")]
    pub require_sha256_pin: bool,

    #[serde(default = "default_consciousness_auto_dispatch_in_daemon")]
    pub auto_dispatch_in_daemon: bool,
}
