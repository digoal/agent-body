use clap::Args;

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryAddArgs {
    #[arg(short, long, visible_alias = "category", help = "记忆类型 (decision/task/experience/preference/fact/note)", default_value = "decision")]
    pub r#type: String,

    #[arg(short, long, help = "记忆正文内容")]
    pub content: String,

    #[arg(short, long, help = "一句话摘要")]
    pub summary: Option<String>,

    #[arg(long, help = "可选逻辑主键（用于双时态版本链与写穿更新）")]
    pub fact_key: Option<String>,

    #[arg(long, default_value = "L3_SEMANTIC", help = "证据分级 (L1_EXPLICIT/L2_STRUCTURAL/L3_SEMANTIC)")]
    pub evidence_tier: String,

    #[arg(long, help = "可选 CAS 期望逻辑纪元 (tx_epoch)")]
    pub expected_epoch: Option<i64>,

    #[arg(long, help = "可选项目/租户隔离域")]
    pub tenant_scope: Option<String>,

    #[arg(long, help = "可选：声明修订并替代既有活跃记忆 ID（旧记录转为 outdated，新记录版本 +1）")]
    pub supersedes: Option<String>,

    #[arg(long, help = "可选 CAS 期望版本号（配合 --supersedes 校验当前版本）")]
    pub expected_version: Option<u32>,

    #[arg(long, help = "可选：证据引用（可重复传入，如 memory:<id> / asset:<id> / file:<path> / URL）")]
    pub evidence: Vec<String>,

    #[arg(long, help = "可选：记忆过期时间（RFC3339 或 YYYY-MM-DD HH:MM:SS，到期后自动失效）")]
    pub expires_at: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryAuditArgs {
    #[arg(long, help = "若存在冲突，指定归档淘汰的旧记忆 ID")]
    pub archive_id: Option<String>,

    #[arg(long, default_value_t = false, help = "查看 PostgreSQL 事务级记忆健康状态与当前 tx_epoch")]
    pub tx_status: bool,

    #[arg(long, alias = "tombstone-fact-key", help = "将指定 fact_key 墓碑化（0% 僵尸召回）")]
    pub tombstone_fact: Option<String>,

    #[arg(long, help = "L1_AUTONOMIC 空闲睡眠整理控制: status | run | dry_run | pause | resume")]
    pub sleep_action: Option<String>,

    #[arg(long, default_value_t = false, help = "配合 --sleep-action run 忽略空闲窗口门禁强制执行一轮整理")]
    pub force: bool,

    #[arg(long, help = "Phase 78 方案 B 旁路快权重控制: status | lineage | compact | unlearn | rollback")]
    pub fast_weight_action: Option<String>,

    #[arg(long, help = "配合 --fast-weight-action rollback 指定目标 tx_epoch")]
    pub target_epoch: Option<i64>,

    #[arg(long, help = "配合 --fast-weight-action lineage 指定快照 UUID")]
    pub snapshot_id: Option<String>,

    #[arg(long, help = "配合 --fast-weight-action compact/unlearn 指定基座模型 ID")]
    pub base_model_id: Option<String>,

    #[arg(long, help = "可选快权重适配器形态 (inplace_ttt/atlas_state/larimar_mem/scol_lora)")]
    pub adapter_kind: Option<String>,

    #[arg(long, help = "可选：主动淘汰指定记忆 ID（status=outdated，区别于冷存储 archived）")]
    pub retire_id: Option<String>,

    #[arg(long, help = "可选：配合 --retire-id 校验 CAS 期望版本号")]
    pub expected_version: Option<u32>,

    #[arg(long, visible_alias = "reason", help = "可选：配合 --retire-id 记录淘汰原因")]
    pub retire_reason: Option<String>,

    #[arg(long, help = "可选：沿 supersedes 边双向追溯指定记忆 ID 的版本演进历史")]
    pub history_id: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryConflictsArgs {
    #[arg(short, long, help = "可选按 ID/正文/冲突原因关键词过滤")]
    pub query: Option<String>,

    #[arg(short, long, default_value_t = 50, help = "返回条数上限")]
    pub limit: usize,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryOverrideArgs {
    #[arg(long, help = "keep_existing 模式：选定胜出的权威记忆 ID")]
    pub keep: Option<String>,

    #[arg(long, help = "配合 --keep 显式指定被覆盖淘汰的记忆 ID（可重复传入，缺省自动收集冲突对端）")]
    pub retire: Vec<String>,

    #[arg(long, alias = "supersedes", help = "replace_with_new 模式：被新权威记忆覆盖的旧/矛盾记忆 ID（可重复传入）")]
    pub supersede: Vec<String>,

    #[arg(long, help = "replace_with_new 模式：新权威记忆正文内容")]
    pub content: Option<String>,

    #[arg(short = 't', long = "type", help = "新权威记忆类型 (decision/task/experience/preference/fact/note)")]
    pub r#type: Option<String>,

    #[arg(short, long, help = "新权威记忆一句话摘要")]
    pub summary: Option<String>,

    #[arg(long, help = "新权威记忆标签（可重复传入）")]
    pub tag: Vec<String>,

    #[arg(long, help = "覆盖仲裁依据的证据引用（可重复传入）")]
    pub evidence: Vec<String>,

    #[arg(long, help = "可选 CAS 期望版本号")]
    pub expected_version: Option<u32>,

    #[arg(long, help = "权威记忆可信等级 (medium/high，默认 high)")]
    pub trust_level: Option<String>,

    #[arg(long, help = "覆盖原因说明")]
    pub reason: Option<String>,

    #[arg(long, help = "可选过期时间 (RFC3339)")]
    pub expires_at: Option<String>,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryDetailArgs {
    #[arg(help = "目标记忆 ID（支持摘要节点下钻原始明细或明细节点反查父摘要）")]
    pub id: String,

    #[arg(short, long, help = "可选：在关联原始明细中按关键词过滤")]
    pub query: Option<String>,

    #[arg(short, long, default_value_t = 50, help = "关联原始明细展示上限")]
    pub limit: usize,

    #[arg(long, default_value_t = true, help = "是否展开修订历史链（默认展开）")]
    pub revisions: bool,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryQualityArgs {
    #[arg(long, help = "按品质等级过滤 (golden/healthy/cooling/low)")]
    pub tier: Option<String>,

    #[arg(short, long, help = "按 ID/正文/摘要关键词过滤")]
    pub query: Option<String>,

    #[arg(short, long, default_value_t = 50, help = "返回条数上限")]
    pub limit: usize,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryBoostArgs {
    #[arg(help = "目标记忆 ID")]
    pub id: String,

    #[arg(long, help = "正向加权增量 (默认 0.15，范围 0.01~0.50)")]
    pub delta: Option<f32>,

    #[arg(long, help = "加权原因说明")]
    pub reason: Option<String>,

    #[arg(long, default_value_t = false, help = "置顶保护")]
    pub pin: bool,

    #[arg(long, default_value_t = false, help = "取消置顶")]
    pub unpin: bool,

    #[arg(long, help = "可选调整信任等级 (low/medium/high)")]
    pub trust: Option<String>,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryDownweightArgs {
    #[arg(help = "目标记忆 ID（软降权：保留 active 可召回但排序下沉）")]
    pub id: String,

    #[arg(long, help = "降权乘数因子 (默认 0.65，范围 0.10~0.95)")]
    pub factor: Option<f32>,

    #[arg(long, help = "或显式指定扣减步长 (范围 0.01~0.80)")]
    pub delta: Option<f32>,

    #[arg(long, help = "软降权原因说明")]
    pub reason: Option<String>,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryGovernArgs {
    #[arg(long, default_value_t = false, help = "真实执行落盘（缺省为只读 Dry-Run 预览）")]
    pub apply: bool,

    #[arg(long, default_value_t = 0.35, help = "归档/淘汰品质阈值")]
    pub evict_threshold: f32,

    #[arg(long, default_value_t = 30.0, help = "冷置衰减触发天数")]
    pub decay_days: f32,

    #[arg(long, default_value_t = 20, help = "单次最大归档/淘汰条数上限")]
    pub max_evict: usize,

    #[arg(short, long, default_value_t = 200, help = "扫描活跃记忆条数上限")]
    pub limit: usize,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}
