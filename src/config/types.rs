use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use super::*;
use super::defaults::*;

/// 可移植宿主机工作区与规范目录配置 (Phase 55)
/// 若宿主机存在 `~/new`（历史约定工作台），自动将其作为默认基准目录以保持零回归；
/// 在全新开源宿主机上自动采用便携式 `~/agent-body-workspace` 与系统临时目录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// 宿主机工作区根目录 (默认: $AGENT_BODY_WORKSPACE_BASE 或 ~/new 或 ~/agent-body-workspace)
    #[serde(default = "default_workspace_base")]
    pub base_dir: PathBuf,

    /// 代码仓库与工程根目录列表 (用于 Fact 编目、Daemon 默认监听与拓扑深度归一化)
    #[serde(default = "default_workspace_roots")]
    pub workspace_roots: Vec<PathBuf>,

    /// 受管临时验证与导出安全目录 (默认: $AGENT_BODY_TMP_DIR 或 {base_dir}/tmp 或 OS temp_dir)
    #[serde(default = "default_temp_dir")]
    pub temp_dir: PathBuf,

    /// SKILL 生态扫描目录列表
    #[serde(default = "default_skills_dirs")]
    pub skills_dirs: Vec<PathBuf>,

    /// 笔记与权威资料目录列表
    #[serde(default = "default_notes_dirs")]
    pub notes_dirs: Vec<PathBuf>,

    /// 对外开源/镜像 Git 仓库目录列表 (供 GC 冗余缓存扫描)
    #[serde(default = "default_shared_git_dirs")]
    pub shared_git_dirs: Vec<PathBuf>,
}

/// 长期记忆引擎提供者配置 (`[memory]`, 驱动 MemoryFactory)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryConfig {
    /// 提供者类型: "builtin" | "pg_tx" | "powercontext" | "mem0" | "letta"
    #[serde(default = "default_memory_provider")]
    pub provider: String,

    /// Phase 76: PostgreSQL 事务级记忆连接串（留空则回退 `[storage].pg_url` 或 `AGENT_BODY_MEMORY_PG_URL`）
    #[serde(default)]
    pub pg_url: Option<String>,

    /// Phase 76: PostgreSQL 事务记忆连接池最大连接数 (1..=64，默认 8)
    #[serde(default = "default_memory_pg_pool_size")]
    pub pg_pool_size: usize,

    /// Phase 76: 事务记忆租户/项目隔离域 (默认 "default")
    #[serde(default = "default_memory_tenant_scope")]
    pub pg_tenant_scope: String,

    /// Phase 76: 解耦向量索引后端: "none" | "pgvector" | "pg_vectorsearch" | "external_lsm"
    #[serde(default = "default_memory_vector_backend")]
    pub vector_backend: String,

    /// Phase 76: 当 PostgreSQL 不可达时是否自动无损降级为本地内置 SQLite 引擎 (默认 true)
    #[serde(default = "default_true_flag")]
    pub fallback_to_sqlite: bool,

    /// Phase 77: 是否在 L1_AUTONOMIC 空闲窗口期启用睡眠整理 (`SleepTimeCompactor`)
    #[serde(default = "default_true_flag")]
    pub sleep_compaction_enabled: bool,

    /// Phase 77: 空闲窗口 CPU 利用率/归一化负载阈值 (%)，超过则延后睡眠整理 (5.0..=95.0，默认 45.0)
    #[serde(default = "default_sleep_idle_cpu_pct")]
    pub sleep_idle_cpu_pct: f32,

    /// Phase 77: 触发单轮聚类压缩的最小事件数 (>= 2，默认 4)
    #[serde(default = "default_sleep_min_events")]
    pub sleep_min_events: usize,

    /// Phase 77: 单轮睡眠整理最大扫描事件批大小 (>= sleep_min_events，默认 64)
    #[serde(default = "default_sleep_max_batch")]
    pub sleep_max_batch: usize,

    /// Phase 78 (方案 B / M3): 是否启用旁路快权重血缘控制面与神经 Compaction
    #[serde(default)]
    pub fast_weight_enabled: bool,

    /// Phase 78 (方案 B / M3): 外部旁路 Model Runtime JSON-RPC 2.0 端点 URL（留空仅管快照元数据，不内置训练/推理）
    #[serde(default)]
    pub fast_weight_runtime_url: String,

    /// Phase 78 (方案 B / M3): 快权重范数增量比防雪崩上限 (默认 1.50)
    #[serde(default = "default_fast_weight_max_norm_ratio")]
    pub fast_weight_max_norm_ratio: f32,

    /// Phase 78 (方案 B / M3): 通用基准回归允许下限 (默认 -0.03，即衰减 < 3%)
    #[serde(default = "default_fast_weight_min_glue_delta")]
    pub fast_weight_min_glue_delta: f64,

    /// Phase 78 (方案 B / M3): 定向遗忘墓碑诱导召回泄漏率上限 (默认 0.001，即 < 0.1%)
    #[serde(default = "default_fast_weight_max_unlearn_leak")]
    pub fast_weight_max_unlearn_leak: f64,

    #[serde(default)]
    pub powercontext_url: Option<String>,

    #[serde(default)]
    pub powercontext_scope_id: Option<String>,

    #[serde(default)]
    pub mem0_url: Option<String>,

    /// 仅填环境变量名 (例如 "MEM0_API_KEY")，不在 config.toml 中明文落盘凭据
    #[serde(default)]
    pub mem0_api_key_env: Option<String>,

    #[serde(default)]
    pub mem0_user_id: Option<String>,

    #[serde(default)]
    pub letta_url: Option<String>,

    #[serde(default)]
    pub letta_agent_id: Option<String>,

    /// 仅填环境变量名 (例如 "LETTA_API_TOKEN")
    #[serde(default)]
    pub letta_token_env: Option<String>,
}

impl MemoryConfig {
    /// 校验长期记忆引擎、空闲睡眠整理与 Phase 78 快权重门禁配置参数
    pub fn validate(&self, storage_pg_url: Option<&str>) -> anyhow::Result<()> {
        match self.provider.trim() {
            "builtin" | "pg_tx" | "powercontext" | "mem0" | "letta" => {}
            other => anyhow::bail!(
                "未知 memory.provider: '{}'，仅支持 'builtin' / 'pg_tx' / 'powercontext' / 'mem0' / 'letta'",
                other
            ),
        }
        if self.pg_pool_size == 0 || self.pg_pool_size > 64 {
            anyhow::bail!("memory.pg_pool_size ({}) 必须位于 1..=64 之间", self.pg_pool_size);
        }
        match self.vector_backend.trim().to_ascii_lowercase().as_str() {
            "none" | "pgvector" | "pg_vectorsearch" | "external_lsm" => {}
            other => anyhow::bail!(
                "未知 memory.vector_backend: '{}'，仅支持 'none' / 'pgvector' / 'pg_vectorsearch' / 'external_lsm'",
                other
            ),
        }
        if self.provider.trim() == "pg_tx"
            && !self.fallback_to_sqlite
            && self.pg_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none()
            && storage_pg_url.map(str::trim).filter(|s| !s.is_empty()).is_none()
        {
            anyhow::bail!(
                "当 memory.provider='pg_tx' 且关闭 fallback_to_sqlite 时，必须配置 memory.pg_url 或 storage.pg_url"
            );
        }
        if !(5.0..=95.0).contains(&self.sleep_idle_cpu_pct) {
            anyhow::bail!(
                "memory.sleep_idle_cpu_pct ({}) 必须位于 5.0..=95.0 之间",
                self.sleep_idle_cpu_pct
            );
        }
        if self.sleep_min_events < 2 {
            anyhow::bail!("memory.sleep_min_events ({}) 不能小于 2", self.sleep_min_events);
        }
        if self.sleep_max_batch < self.sleep_min_events {
            anyhow::bail!(
                "memory.sleep_max_batch ({}) 不能小于 memory.sleep_min_events ({})",
                self.sleep_max_batch,
                self.sleep_min_events
            );
        }
        if !self.fast_weight_max_norm_ratio.is_finite() || self.fast_weight_max_norm_ratio <= 1.0 {
            anyhow::bail!(
                "memory.fast_weight_max_norm_ratio ({}) 必须为大于 1.0 的有限浮点数",
                self.fast_weight_max_norm_ratio
            );
        }
        if !self.fast_weight_min_glue_delta.is_finite()
            || self.fast_weight_min_glue_delta < -0.5
            || self.fast_weight_min_glue_delta > 0.5
        {
            anyhow::bail!(
                "memory.fast_weight_min_glue_delta ({}) 必须位于 -0.5..=0.5 之间",
                self.fast_weight_min_glue_delta
            );
        }
        if !self.fast_weight_max_unlearn_leak.is_finite()
            || self.fast_weight_max_unlearn_leak <= 0.0
            || self.fast_weight_max_unlearn_leak > 0.1
        {
            anyhow::bail!(
                "memory.fast_weight_max_unlearn_leak ({}) 必须位于 (0.0, 0.1] 之间",
                self.fast_weight_max_unlearn_leak
            );
        }
        let fw_url = self.fast_weight_runtime_url.trim();
        if !(fw_url.is_empty() || fw_url.starts_with("http://") || fw_url.starts_with("https://")) {
            anyhow::bail!(
                "memory.fast_weight_runtime_url ('{}') 必须以 http:// 或 https:// 开头",
                fw_url
            );
        }
        Ok(())
    }
}

/// 资产语义元数据 Ollama 自动标注配置 (Phase 23)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnotationConfig {
    /// 是否启用本地 Ollama 小模型语义标注精炼
    #[serde(default = "default_annotation_enabled")]
    pub enabled: bool,

    /// 本地或内网 Ollama 服务地址
    #[serde(default = "default_ollama_url")]
    pub ollama_url: String,

    /// 用于生成资产结构化元数据的轻量小模型（推荐 qwen3.5:0.8b）
    #[serde(default = "default_annotation_model")]
    pub model: String,

    /// 单文件标注请求超时毫秒
    #[serde(default = "default_annotation_timeout_ms")]
    pub timeout_ms: u64,

    /// 送入小模型的文件头部最大摘录字符数
    #[serde(default = "default_annotation_max_snippet_chars")]
    pub max_snippet_chars: usize,

    /// 守护进程每次巡检自动精炼的待标注资产批量上限
    #[serde(default = "default_auto_enrich_batch_size")]
    pub auto_enrich_batch_size: usize,

    /// 是否对图片资产启用 Ollama Vision 视觉模型增强理解 (ISSUE #42)
    #[serde(default = "default_annotation_vision_enabled")]
    pub vision_enabled: bool,

    /// 本地视觉理解模型名称 (推荐轻量多模态模型 qwen3.5:0.8b，与文本标注共享常驻模型)
    #[serde(default = "default_annotation_vision_model")]
    pub vision_model: String,

    /// 送入本地视觉模型的单张图片最大字节数（默认 4MB，防止大图 OOM/超时）
    #[serde(default = "default_annotation_vision_max_image_bytes")]
    pub vision_max_image_bytes: usize,

    /// 是否允许多模态元数据提取按有界超时调用宿主机只读工具 (pdfinfo/pdftotext/ffprobe)
    #[serde(default = "default_true_flag")]
    pub multimodal_tools_enabled: bool,

    /// 宿主机多模态只读工具探针超时上限 (ms，默认 500ms)
    #[serde(default = "default_multimodal_tool_timeout_ms")]
    pub multimodal_tool_timeout_ms: u64,
}

/// 三态运行模式 (ISSUE #43): 默认仅用本体 / 旁路直通 / 真实使用 A/B 对照
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeMode {
    BodyOnly,
    Bypass,
    ShadowAb,
}

impl RuntimeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::BodyOnly => "body_only",
            Self::Bypass => "bypass",
            Self::ShadowAb => "shadow_ab",
        }
    }

    pub fn parse_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "body_only" | "body" | "default" => Some(Self::BodyOnly),
            "bypass" | "off" | "passthrough" => Some(Self::Bypass),
            "shadow_ab" | "shadow" | "ab" | "both" => Some(Self::ShadowAb),
            _ => None,
        }
    }
}

/// MCP 工具暴露档位：按场景裁剪 tools/list Schema，大幅压降每轮上下文工具税
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpToolProfile {
    Core,
    Dev,
    Ops,
    Full,
}

impl McpToolProfile {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Dev => "dev",
            Self::Ops => "ops",
            Self::Full => "full",
        }
    }

    pub fn parse_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "core" | "minimal" => Some(Self::Core),
            "dev" | "developer" => Some(Self::Dev),
            "ops" | "governance" => Some(Self::Ops),
            "full" | "all" => Some(Self::Full),
            _ => None,
        }
    }
}

/// 运行模式与真实 A/B 对照配置 (`[runtime]`, Phase 58 / ISSUE #43)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeConfig {
    /// 运行模式: "body_only" (默认) | "bypass" (旁路直通) | "shadow_ab" (实时搜索与本体双轨对照)
    #[serde(default = "default_runtime_mode")]
    pub mode: String,

    /// MCP 工具暴露与调用档位: "core" (默认10核心工具) | "dev" (18工具) | "ops" (20工具) | "full" (43工具)
    #[serde(default = "default_mcp_profile")]
    pub mcp_profile: String,

    /// shadow_ab 模式下优先返回给 Agent 的结果侧: "live" (默认，真实对照基准) | "body"
    #[serde(default = "default_shadow_primary")]
    pub shadow_primary: String,

    /// shadow_ab / bypass 模式下实时工作区扫描的时间预算上限（毫秒，默认 800ms）
    #[serde(default = "default_shadow_max_live_ms")]
    pub shadow_max_live_ms: u64,

    /// shadow_ab 采样率 (0.0..=1.0，默认 1.0 全量采集)
    #[serde(default = "default_ab_sample_rate")]
    pub ab_sample_rate: f64,

    /// shadow_ab 检测到 H1 漏召回 / H2 幽灵陈旧命中时是否写穿自愈索引 (默认 false，查询路径默认只读；需显式开启才写穿自愈)
    #[serde(default)]
    pub auto_heal_on_hindering: bool,

    /// Phase 80: 是否启用 PreToolUse 原生 Token 守卫（拦截噪音目录/锁文件/压缩文件整读，大文件自动切片与搜索输出限流）
    #[serde(default = "default_true_flag")]
    pub token_guard_enabled: bool,

    /// Phase 80: 允许整读的单文件最大字节数（超出则自动注入 StartLine/EndLine 切片，默认 36864 = 36KB）
    #[serde(default = "default_token_guard_max_full_read_bytes")]
    pub token_guard_max_full_read_bytes: usize,

    /// Phase 80: 允许整读的单文件最大行数（超出则自动注入 StartLine/EndLine 切片，默认 600）
    #[serde(default = "default_token_guard_max_full_read_lines")]
    pub token_guard_max_full_read_lines: usize,

    /// Phase 80: 触发大文件自动切片时的首屏读取行数上限（默认 250）
    #[serde(default = "default_token_guard_auto_slice_lines")]
    pub token_guard_auto_slice_lines: usize,

    /// Phase 80: 独立 rg / grep -r / find 搜索命令自动注入的最多输出行数（默认 180）
    #[serde(default = "default_token_guard_search_max_lines")]
    pub token_guard_search_max_lines: usize,

    /// Phase 81: 是否启用对复合/高噪 `run_command` 自动注入 `agent-body distill` 输出蒸馏包装
    #[serde(default = "default_true_flag")]
    pub token_guard_distill_enabled: bool,

    /// Phase 81: `agent-body distill` 蒸馏输出的最大保留行数（默认 120）
    #[serde(default = "default_token_guard_distill_max_lines")]
    pub token_guard_distill_max_lines: usize,

    /// Phase 81: `agent-body distill` 蒸馏输出的最大保留字节数（默认 6144 = 6KB）
    #[serde(default = "default_token_guard_distill_max_bytes")]
    pub token_guard_distill_max_bytes: usize,

    /// Phase 82: 是否启用会话级 `Session Read Ledger`（拦截长会话重复读与重叠盲翻页）
    #[serde(default = "default_true_flag")]
    pub token_guard_read_ledger_enabled: bool,

    /// Phase 82: 会话读账本滑窗步数上限（超出步数窗口允许重新读取，默认 40）
    #[serde(default = "default_token_guard_read_ledger_window_steps")]
    pub token_guard_read_ledger_window_steps: usize,

    /// Phase 82: 大文件首屏自动切片时是否通过 PreInvocation 注入多语言结构骨架导览（默认关闭，按需开启）
    #[serde(default = "default_false_flag")]
    pub token_guard_outline_enabled: bool,

    /// Phase 82: 注入结构骨架导览的最大字节预算（默认 1400）
    #[serde(default = "default_token_guard_outline_max_bytes")]
    pub token_guard_outline_max_bytes: usize,

    /// Phase 83: 是否启用基于 `transcriptPath` 的高水位动态紧凑档位调节
    #[serde(default = "default_true_flag")]
    pub token_guard_watermark_enabled: bool,

    /// Phase 83: 上下文窗口总容量基线（tokens，默认 1_000_000；支持 AGENT_BODY_CONTEXT_WINDOW 热覆盖）
    #[serde(default = "default_token_guard_context_window_tokens")]
    pub token_guard_context_window_tokens: usize,

    /// Phase 83: 进入 Compact 紧凑档位的上下文占用百分比阈值（默认 50%）
    #[serde(default = "default_token_guard_watermark_compact_pct")]
    pub token_guard_watermark_compact_pct: u8,

    /// Phase 83: 进入 Emergency 紧急紧凑档位的上下文占用百分比阈值（默认 75%）
    #[serde(default = "default_token_guard_watermark_emergency_pct")]
    pub token_guard_watermark_emergency_pct: u8,

    /// Stage 2B: 是否启用会话循环熔断器（同失败命令/同文件震荡达阈值返回 ask）
    #[serde(default = "default_true_flag")]
    pub loop_breaker_enabled: bool,

    /// Stage 2B: 同一规范化命令连续失败触发熔断的阈值（默认 3）
    #[serde(default = "default_loop_breaker_cmd_threshold")]
    pub loop_breaker_cmd_threshold: usize,

    /// Stage 2B: 同一文件短窗重复编辑或 A→B→A→B 震荡触发熔断的阈值（默认 4）
    #[serde(default = "default_loop_breaker_edit_threshold")]
    pub loop_breaker_edit_threshold: usize,

    /// Stage 2B: Stop 阶段验证门禁模式: "off" | "warn" (默认) | "strict"
    #[serde(default = "default_verify_gate_mode")]
    pub verify_gate_mode: String,

    /// Stage 2B: 是否启用会话预算护栏（80% 预警 / 100% 触发 ask）
    #[serde(default = "default_true_flag")]
    pub budget_guard_enabled: bool,

    /// Stage 2B: 单会话工具调用次数预算上限（默认 200）
    #[serde(default = "default_budget_max_tool_calls")]
    pub budget_max_tool_calls: usize,

    /// Stage 2B: 单会话连续失败次数预算上限（默认 8）
    #[serde(default = "default_budget_max_consecutive_failures")]
    pub budget_max_consecutive_failures: usize,

    /// Wave 5 (RFC 30): 是否启用时序与单调最小权限策略守卫（默认 false，按需开启）
    #[serde(default = "default_false_flag")]
    pub temporal_policy_enabled: bool,

    /// Wave 5 (RFC 30): 企业变更冻结窗口规则列表（如 "Mon-Fri 09:00-17:00 UTC:block"）
    #[serde(default)]
    pub change_freeze_windows: Vec<String>,

    /// Wave 5 (RFC 30): `task_claim` 默认租约 TTL（秒，默认 300）
    #[serde(default = "default_task_claim_default_ttl_secs")]
    pub task_claim_default_ttl_secs: u64,

    /// Wave 5 (RFC 30): 会话关闭时是否自动签发可验工单回执（默认 false）
    #[serde(default = "default_false_flag")]
    pub work_receipt_auto_on_close: bool,
}

impl RuntimeConfig {
    /// 构建循环熔断器运行时配置（阈值安全收敛至 `u32`）。
    pub fn loop_breaker_config(&self) -> crate::hooks::loop_breaker::LoopBreakerConfig {
        crate::hooks::loop_breaker::LoopBreakerConfig {
            enabled: self.loop_breaker_enabled,
            cmd_fail_threshold: self.loop_breaker_cmd_threshold.max(1).min(u32::MAX as usize) as u32,
            file_osc_threshold: self.loop_breaker_edit_threshold.max(1).min(u32::MAX as usize) as u32,
            ..crate::hooks::loop_breaker::LoopBreakerConfig::default()
        }
    }

    /// 解析 Stop 阶段验证门禁档位（未知值宽松回落至 `Warn`）。
    pub fn verify_gate_mode_parsed(&self) -> crate::hooks::verify_gate::VerifyGateMode {
        crate::hooks::verify_gate::VerifyGateMode::parse_lossy(&self.verify_gate_mode)
    }

    /// 构建会话预算护栏运行时配置（上限安全收敛至 `u32`）。
    pub fn budget_guard_config(&self) -> crate::hooks::budget_guard::BudgetGuardConfig {
        crate::hooks::budget_guard::BudgetGuardConfig {
            enabled: self.budget_guard_enabled,
            max_tool_calls: self.budget_max_tool_calls.max(1).min(u32::MAX as usize) as u32,
            max_consecutive_failures: self
                .budget_max_consecutive_failures
                .max(1)
                .min(u32::MAX as usize) as u32,
        }
    }
}

/// 零额外 Token 日常演进数据采集档位 (`[evolution].collection_mode`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvolutionCollectionMode {
    Off,
    #[default]
    Standard,
    Deep,
}

impl EvolutionCollectionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Standard => "standard",
            Self::Deep => "deep",
        }
    }

    pub fn parse_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "disabled" | "none" => Some(Self::Off),
            "standard" | "default" | "normal" => Some(Self::Standard),
            "deep" | "shadow" | "full" => Some(Self::Deep),
            _ => None,
        }
    }
}

/// 日常演进闭环静默采集配置 (`[evolution]`) — 红线：零额外 LLM Token 返回开销
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionConfig {
    /// 采集档位: "off" | "standard" (默认，零额外 Token) | "deep" (低频静默 Shadow A/B 采样，仍零额外 Token)
    #[serde(default = "default_evolution_collection_mode")]
    pub collection_mode: String,

    /// daemon 周期性演进快照间隔（秒，>= 60，默认 21600 = 6h）
    #[serde(default = "default_evolution_snapshot_interval_secs")]
    pub snapshot_interval_secs: u64,

    /// 是否启用本地审计失败样本静默收割
    #[serde(default = "default_true_flag")]
    pub harvest_enabled: bool,

    /// 样本收割间隔（秒，>= 60，默认 21600 = 6h）
    #[serde(default = "default_evolution_harvest_interval_secs")]
    pub harvest_interval_secs: u64,

    /// 单次/存量样本收割条数上限（>= 10，默认 200）
    #[serde(default = "default_evolution_harvest_max_cases")]
    pub harvest_max_cases: usize,

    /// 样本收割体积上限（字节，>= 16384，默认 524288 = 512KB）
    #[serde(default = "default_evolution_harvest_max_bytes")]
    pub harvest_max_bytes: usize,

    /// `deep` 档位下静默只读 Shadow A/B 采样率 (0.0..=1.0，默认 0.15)
    #[serde(default = "default_evolution_shadow_sample_rate")]
    pub shadow_sample_rate: f64,
}

impl EvolutionConfig {
    /// 校验 `[evolution]` 采集档位与资源边界参数
    pub fn validate(&self) -> anyhow::Result<()> {
        if EvolutionCollectionMode::parse_str(&self.collection_mode).is_none() {
            anyhow::bail!(
                "未知 evolution.collection_mode: '{}'，仅支持 'off' / 'standard' / 'deep'",
                self.collection_mode
            );
        }
        if self.snapshot_interval_secs < 60 {
            anyhow::bail!(
                "evolution.snapshot_interval_secs ({}) 不能小于 60",
                self.snapshot_interval_secs
            );
        }
        if self.harvest_interval_secs < 60 {
            anyhow::bail!(
                "evolution.harvest_interval_secs ({}) 不能小于 60",
                self.harvest_interval_secs
            );
        }
        if self.harvest_max_cases < 10 {
            anyhow::bail!(
                "evolution.harvest_max_cases ({}) 不能小于 10",
                self.harvest_max_cases
            );
        }
        if self.harvest_max_bytes < 16_384 {
            anyhow::bail!(
                "evolution.harvest_max_bytes ({}) 不能小于 16384",
                self.harvest_max_bytes
            );
        }
        if !self.shadow_sample_rate.is_finite() || !(0.0..=1.0).contains(&self.shadow_sample_rate) {
            anyhow::bail!(
                "evolution.shadow_sample_rate ({}) 必须为 0.0..=1.0 之间的有限浮点数",
                self.shadow_sample_rate
            );
        }
        Ok(())
    }
}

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

/// MCP Gateway 单个上游第三方 MCP 服务配置 (`[[gateway.upstreams]]`, RFC 24 / v1.4 B2)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayUpstreamConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub trusted_sha256: String,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

/// MCP Gateway 边界秘密绑定配置 (`[[gateway.secret_bindings]]`，零明文：仅绑定环境变量名与允许域名/请求头)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GatewaySecretBindingConfig {
    pub key: String,
    pub env_var: String,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub allowed_headers: Vec<String>,
}

/// MCP Gateway 聚合代理配置 (`[gateway]`, RFC 24 / v1.4 B2)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    #[serde(default)]
    pub enabled: bool,

    #[serde(default = "default_gateway_profile")]
    pub profile: String,

    #[serde(default = "default_gateway_pin_policy")]
    pub pin_policy: String,

    #[serde(default = "default_gateway_timeout_ms")]
    pub timeout_ms: u64,

    #[serde(default = "default_gateway_distill_max_lines")]
    pub distill_max_lines: usize,

    #[serde(default = "default_gateway_distill_max_bytes")]
    pub distill_max_bytes: usize,

    #[serde(default)]
    pub upstreams: Vec<GatewayUpstreamConfig>,

    #[serde(default)]
    pub secret_bindings: Vec<GatewaySecretBindingConfig>,

    /// 挂载的零编译四槽位领域基因包路径列表 (`gene_pack.toml` · RFC 27)
    #[serde(default)]
    pub gene_pack_paths: Vec<String>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            profile: default_gateway_profile(),
            pin_policy: default_gateway_pin_policy(),
            timeout_ms: default_gateway_timeout_ms(),
            distill_max_lines: default_gateway_distill_max_lines(),
            distill_max_bytes: default_gateway_distill_max_bytes(),
            upstreams: Vec::new(),
            secret_bindings: Vec::new(),
            gene_pack_paths: Vec::new(),
        }
    }
}

impl GatewayConfig {
    /// 校验 MCP Gateway 档位、钉扎策略、超时与上游命名空间配置
    pub fn validate(&self) -> anyhow::Result<()> {
        match self.profile.trim().to_ascii_lowercase().as_str() {
            "minimal" | "core" | "full" | "all" => {}
            other => anyhow::bail!(
                "未知 gateway.profile: '{}'，仅支持 'minimal' / 'core' / 'full' / 'all'",
                other
            ),
        }
        match self.pin_policy.trim().to_ascii_lowercase().as_str() {
            "fail_closed" | "warn" => {}
            other => anyhow::bail!(
                "未知 gateway.pin_policy: '{}'，仅支持 'fail_closed' / 'warn'",
                other
            ),
        }
        if self.timeout_ms < 100 || self.timeout_ms > 120_000 {
            anyhow::bail!(
                "gateway.timeout_ms ({}) 必须位于 100..=120000 之间",
                self.timeout_ms
            );
        }
        if self.distill_max_lines < 12 || self.distill_max_lines > 5000 {
            anyhow::bail!(
                "gateway.distill_max_lines ({}) 必须位于 12..=5000 之间",
                self.distill_max_lines
            );
        }
        if self.distill_max_bytes < 512 || self.distill_max_bytes > 1_048_576 {
            anyhow::bail!(
                "gateway.distill_max_bytes ({}) 必须位于 512..=1048576 之间",
                self.distill_max_bytes
            );
        }
        let mut seen_names = std::collections::BTreeSet::new();
        for upstream in &self.upstreams {
            let name = upstream.name.trim();
            if name.is_empty() {
                anyhow::bail!("gateway.upstreams[].name 不能为空");
            }
            if name.contains("__") {
                anyhow::bail!(
                    "gateway.upstreams[].name '{}' 不能包含命名空间分隔符 '__'",
                    name
                );
            }
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                anyhow::bail!(
                    "gateway.upstreams[].name '{}' 仅允许 ASCII 字母、数字、'_' 与 '-'",
                    name
                );
            }
            if !seen_names.insert(name.to_string()) {
                anyhow::bail!("gateway.upstreams[].name '{}' 存在重复定义", name);
            }
            if upstream.command.trim().is_empty() {
                anyhow::bail!(
                    "gateway.upstreams['{}'].command 不能为空",
                    name
                );
            }
            let pin = upstream.trusted_sha256.trim();
            if !pin.is_empty() && (pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit())) {
                anyhow::bail!(
                    "gateway.upstreams['{}'].trusted_sha256 必须为空或 64 位十六进制 SHA-256 摘要",
                    name
                );
            }
        }
        let mut seen_secret_keys = std::collections::BTreeSet::new();
        let mut check_vault = crate::body::ifc_vault::BoundarySecretVault::new();
        for binding in &self.secret_bindings {
            let key = binding.key.trim();
            if !seen_secret_keys.insert(key.to_string()) {
                anyhow::bail!("gateway.secret_bindings[].key '{}' 存在重复定义", key);
            }
            let env_var = binding.env_var.trim();
            let valid_env_name = !env_var.is_empty()
                && env_var
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && env_var
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !valid_env_name {
                anyhow::bail!(
                    "gateway.secret_bindings['{}'].env_var '{}' 必须是合法的环境变量名（禁止填入明文密钥）",
                    key,
                    env_var
                );
            }
            check_vault
                .register(crate::body::ifc_vault::SecretBinding::from_env(
                    key,
                    binding.allowed_domains.clone(),
                    binding.allowed_headers.clone(),
                    env_var,
                ))
                .map_err(|e| anyhow::anyhow!("gateway.secret_bindings['{}'] 校验失败: {}", key, e))?;
        }
        let mut seen_pack_paths = std::collections::BTreeSet::new();
        for raw_path in &self.gene_pack_paths {
            let trimmed = raw_path.trim();
            if trimmed.is_empty() {
                anyhow::bail!("gateway.gene_pack_paths[] 不能为空字符串");
            }
            if !seen_pack_paths.insert(trimmed.to_string()) {
                anyhow::bail!("gateway.gene_pack_paths[] '{}' 存在重复配置", trimmed);
            }
        }
        Ok(())
    }
}
