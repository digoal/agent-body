use std::path::PathBuf;
use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum StorageCommands {
    #[command(about = "在不同的存储后端之间执行全量数据热迁移")]
    Migrate {
        #[arg(long, help = "源存储类型 (sqlite / postgres / duckdb)", default_value = "sqlite")]
        from: String,

        #[arg(long, help = "源端连接串或文件路径 (默认使用当前配置)")]
        from_url: Option<String>,

        #[arg(long, help = "目标存储类型 (sqlite / postgres / duckdb)", default_value = "postgres")]
        to: String,

        #[arg(long, help = "目标端连接串或文件路径 (默认 postgresql://postgres@127.0.0.1:5432/agent_body)")]
        to_url: Option<String>,
    },
    #[command(about = "执行主存储到分析副本 (DuckDB) 的增量或全量数据同步")]
    Sync {
        #[arg(long, help = "目标分析引擎类型 (duckdb)", default_value = "duckdb")]
        to: String,

        #[arg(long, help = "目标端数据库文件路径 (默认 ~/.agent-body/body.duckdb)")]
        to_path: Option<String>,
    },
    #[command(about = "查看当前生效的存储后端技术栈与配置")]
    Info,
    #[command(about = "压缩历史 SQLite TEXT 向量为二进制 BLOB、清理归档记忆向量并执行 VACUUM")]
    Compact,
    #[command(about = "零停机导出一致的独立 SQLite 冷快照（VACUUM INTO + 原子 rename）")]
    Export {
        #[arg(long, default_value_t = true, help = "启用零停机冷快照导出模式")]
        cold: bool,
        #[arg(value_name = "FILE", help = "目标快照文件路径 (*.sqlite)")]
        output: PathBuf,
        #[arg(long, help = "输出 JSON 格式报告")]
        json: bool,
    },
    #[command(about = "校验冷快照与伴生审计链清单并原子恢复至目标目录")]
    Restore {
        #[arg(value_name = "FILE", help = "源冷快照文件路径 (*.sqlite)")]
        input: PathBuf,
        #[arg(long, help = "目标数据目录（默认使用当前配置 data_dir）")]
        target_dir: Option<PathBuf>,
        #[arg(long, help = "输出 JSON 格式报告")]
        json: bool,
    },
    #[command(about = "从规范事件日志重建或检查审计投影")]
    Projections {
        #[command(subcommand)]
        action: ProjectionCommands,
    },
}

#[derive(Subcommand)]
pub(crate) enum ProjectionCommands {
    #[command(about = "从规范审计日志重建投影（默认预演，--apply 才落盘）")]
    Rebuild {
        #[arg(long, default_value = "all", help = "投影类型: all|audit|chain|siem|duckdb")]
        projection: String,
        #[arg(long, help = "实际执行重建；未指定时仅输出计划")]
        apply: bool,
        #[arg(long, help = "输出 JSON 格式")]
        json: bool,
        #[arg(long, help = "DuckDB 投影文件路径（默认数据目录/body.duckdb）")]
        duckdb_path: Option<String>,
        #[arg(long, help = "JSONL 审计链路径（默认 AGENT_BODY_AUDIT_CHAIN 或 ~/.agent-body/audit_chain.jsonl）")]
        chain_path: Option<String>,
    },
    #[command(about = "只读检查投影与规范审计日志是否一致")]
    Check {
        #[arg(long, default_value = "all", help = "投影类型: all|audit|chain|siem|duckdb")]
        projection: String,
        #[arg(long, help = "输出 JSON 格式")]
        json: bool,
        #[arg(long, help = "DuckDB 投影文件路径（默认数据目录/body.duckdb）")]
        duckdb_path: Option<String>,
        #[arg(long, help = "JSONL 审计链路径（默认 AGENT_BODY_AUDIT_CHAIN 或 ~/.agent-body/audit_chain.jsonl）")]
        chain_path: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum LinksCommands {
    #[command(about = "查询指定实体的关联拓扑（含 L1/L2/L3 属性图谱边）")]
    Query {
        #[arg(short, long, help = "实体类型: asset, service, project, tool, memory", default_value = "asset")]
        r#type: String,

        #[arg(help = "实体唯一标识或路径")]
        id: String,

        #[arg(long, default_value_t = 2, help = "属性图谱最大跳数")]
        max_hops: usize,

        #[arg(long, default_value_t = 0.0, help = "最低边权重过滤 (0.0~1.0)")]
        min_weight: f32,

        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, help = "是否包含 L3_SEMANTIC 隐式语义边")]
        include_semantic: bool,
    },

    #[command(about = "导出当前关联依赖的 Mermaid 架构图")]
    Graph {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,

        #[arg(long, help = "导出前先触发 L2 结构上卷与 L3 语义挖掘")]
        discover_semantic: bool,
    },

    #[command(about = "分析指定资产变更或删除的爆炸半径与加权上下游依赖")]
    Impact {
        #[arg(help = "被评估资产绝对路径、项目或服务标识")]
        target: String,

        #[arg(short, long, default_value_t = 3, help = "依赖多跳推演最大深度")]
        max_depth: usize,

        #[arg(long, default_value_t = 0.50, help = "最低有效权重阈值 (0.0~1.0)")]
        min_weight: f32,

        #[arg(long, help = "是否包含 L3_SEMANTIC 隐式语义边")]
        include_semantic: bool,
    },

    #[command(about = "主动审计依赖拓扑中的断链、悬空文件与离线服务")]
    Audit {
        #[arg(long, help = "是否自动清理已确认失效的死链")]
        fix: bool,
    },

    #[command(about = "智能推演断链修复建议并可一键应用补丁")]
    Repair {
        #[arg(long, help = "是否直接应用修复修改源文件与关联表")]
        apply: bool,
    },

    #[command(about = "跨层联动 CodeGraph 微观代码图")]
    Codegraph {
        #[arg(help = "目标项目工程路径或代码文件")]
        path: String,

        #[arg(help = "待查询的微观符号/函数/类名称 (可选)")]
        symbol: Option<String>,
    },

    #[command(about = "探测 Relate FFI 嵌入式图引擎可用性与图库统计")]
    RelateStatus {
        #[arg(long, help = "可选 Relate 图库路径（默认使用配置中的 graph.rl）")]
        db: Option<String>,

        #[arg(long, help = "可选显式 librelate_ffi.so 路径")]
        lib: Option<String>,
    },

    #[command(about = "将主存储资产与关联图谱增量同步至 Relate 图库")]
    RelateSync {
        #[arg(long, help = "可选 Relate 图库路径（默认使用配置中的 graph.rl）")]
        db: Option<String>,

        #[arg(long, help = "可选显式 librelate_ffi.so 路径")]
        lib: Option<String>,
    },

    #[command(about = "在 Relate 图库上执行 openCypher 查询（默认只读护栏）")]
    RelateQuery {
        #[arg(help = "openCypher 查询语句")]
        cypher: String,

        #[arg(long, help = "可选 Relate 图库路径（默认使用配置中的 graph.rl）")]
        db: Option<String>,

        #[arg(long, help = "可选显式 librelate_ffi.so 路径")]
        lib: Option<String>,

        #[arg(long, help = "显式允许写操作（默认关闭，开启只读护栏）")]
        allow_write: bool,

        #[arg(long, default_value_t = 200, help = "最大返回行数")]
        max_rows: usize,
    },
}

#[derive(Subcommand)]
pub(crate) enum PlaceCommands {
    #[command(about = "获取新对象规范存放位置建议")]
    Suggest {
        #[arg(short, long, help = "对象类别 (project/script/skill/note/tmp/src)")]
        r#type: String,

        #[arg(short, long, help = "对象名称")]
        name: String,

        #[arg(short, long, help = "对象用途与预期生命周期")]
        intent: String,

        #[arg(short, long, help = "保密级别 (public/internal/confidential/secret)", default_value = "internal")]
        security: String,
    },

    #[command(about = "列出当前生效的宿主机目录放置规范")]
    Rules,

    #[command(about = "从历史资产分布中自动挖掘自学习放置规则候选")]
    Learn {
        #[arg(short, long, default_value_t = 3, help = "聚类最小样本数")]
        min_samples: usize,

        #[arg(long, help = "自动采纳并入库发现的规则候选")]
        accept: bool,

        #[arg(long, help = "可选：配合 --accept 仅定向采纳指定 candidate_id 或 rule_name")]
        candidate_id: Option<String>,

        #[arg(long, help = "可选 CAS 期望当前规则总数，防止并发覆写")]
        expected_rule_count: Option<usize>,
    },
}

#[derive(Subcommand)]
pub(crate) enum AssetCommands {
    #[command(about = "执行白黑名单分级扫描（含 L1 确定性元数据提取，可选 --enrich 触发本地 Ollama 语义标注）")]
    Scan {
        #[arg(help = "目标目录路径")]
        path: PathBuf,

        #[arg(long, help = "调用本地 Ollama 小模型进行 L2 语义标注精炼")]
        enrich: bool,

        #[arg(long, default_value_t = 10, help = "Ollama 单次最多精炼资产数")]
        enrich_limit: usize,

        #[arg(long, help = "扫描后同步构建 L1 行业 Know-How 知识网络（章节切片 + 别名归一 + PMI 共现图）")]
        mine_knowledge: bool,

        #[arg(long, help = "调用本地 Ollama 小模型 (think=false) 抽取章节级 L2 Know-How 因果与边界边（带原文锚定防幻觉）")]
        extract_knowhow: bool,

        #[arg(long, help = "幂等升级存量 other 误判或旧版 schema 资产的多模态元数据")]
        backfill_multimodal: bool,

        #[arg(long, help = "幂等回填存量活跃文本资产的脱敏正文 content_text (ISSUE #56，支持 --backfill-limit)")]
        backfill_content: bool,

        #[arg(long, default_value_t = 0, help = "正文回填最多处理条数 (0 表示扫描前缀下全部缺失正文的资产)")]
        backfill_limit: usize,

        #[arg(long, help = "对扫描根下磁盘已不存在的旧资产仅标记 missing 而非物理删除")]
        keep_missing: bool,
    },

    #[command(about = "全文与语义搜索资产（支持多模态、领域与 KV 过滤及 Omni-RRF 多路融合检索）")]
    Search {
        #[arg(help = "搜索关键词（传空字符串时可纯按过滤器检索）")]
        query: String,

        #[arg(short, long, default_value_t = 10)]
        limit: usize,

        #[arg(long, default_value = "standard", help = "披露粒度: micro | standard | full")]
        detail: String,

        #[arg(long, help = "按多模态类型过滤: image | audio | video | pdf | office | dataset | code | document | config")]
        modality: Option<String>,

        #[arg(long, help = "按资产类别过滤: script | document | dataset | config | media | other")]
        asset_type: Option<String>,

        #[arg(long, help = "按业务领域过滤 (如 web_dashboard, storage_engine)")]
        domain: Option<String>,

        #[arg(long, help = "要求 desc_kv 中存在指定键 (如 table_names, columns, dimensions)")]
        kv_key: Option<String>,

        #[arg(long, help = "要求 desc_kv（或 --kv-key 对应值）匹配子串")]
        kv_value: Option<String>,

        #[arg(long, help = "多谓词结构化过滤表达式 (如 \"importance_score>=0.7,modality=document;has:doc_title\")")]
        kv_filter: Option<String>,

        #[arg(long, help = "禁用 Ollama 向量 RRF 混合检索，仅使用确定性 Omni-RRF 与结构化过滤")]
        no_hybrid: bool,

        #[arg(long, default_value_t = 1, help = "知识网络扩散跳数 (0 | 1 | 2)")]
        graph_hops: usize,

        #[arg(long, help = "禁用数据库侧模糊容错检索通道")]
        no_fuzzy: bool,

        #[arg(long, help = "禁用数据库侧 Trigram 索引加速（退化为纯数据库 LIKE 扫描）")]
        no_fuzzy_index: bool,

        #[arg(long, help = "限定搜索路径前缀目录 (对标 rg <query> <dir>)")]
        scope: Option<String>,

        #[arg(long, help = "禁用 links 文档互链扩展通道")]
        no_links: bool,
    },

    #[command(about = "手动向Agent 本体登记一个文件或目录资产")]
    Register {
        #[arg(short, long, help = "文件或目录绝对路径")]
        path: String,

        #[arg(short = 't', long, default_value = "other", help = "资产类型 (directory/project/script/document/dataset/config/media/other)")]
        r#type: String,

        #[arg(short, long, help = "归属主体 (缺省使用 [placement].default_owner 配置)")]
        owner: Option<String>,

        #[arg(short, long, default_value = "internal", help = "安全分级 (public/internal/confidential/secret)")]
        security_level: String,

        #[arg(short, long, help = "文字描述")]
        description: Option<String>,

        #[arg(long, default_value = "{}", help = "结构化键值 JSON 字符串")]
        desc_kv: String,

        #[arg(long, help = "用途/使用方式说明")]
        usage: Option<String>,

        #[arg(long, help = "逗号分隔标签")]
        tags: Option<String>,

        #[arg(long, help = "扫描层级 (deep/shallow/restricted)")]
        scan_tier: Option<String>,

        #[arg(long, help = "资产状态 (active/archived/missing)")]
        status: Option<String>,

        #[arg(long, default_value_t = false, help = "关闭合并模式，覆盖既有字段")]
        no_merge: bool,

        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,

        #[arg(long, help = "协作锁防脑裂递增令牌 (目标路径被排他锁定时强校验)")]
        fencing_token: Option<u64>,

        #[arg(long, help = "调用方 Agent 身份 (与排他锁 holder_agent 对齐校验)")]
        holder_agent: Option<String>,
    },

    #[command(about = "列出最近索引的资产")]
    List {
        #[arg(short, long, default_value_t = 10)]
        limit: usize,
    },

    #[command(about = "查看资产的内容级语义切片（页/幻灯片/工作表/标题/符号/字幕时间码）")]
    Segments {
        #[arg(help = "目标资产文件路径")]
        path: PathBuf,

        #[arg(short, long, default_value_t = 50)]
        limit: usize,
    },

    #[command(about = "从资产索引中注销指定文件；加 --prefix 按目录前缀递归注销（同时清理双 FTS 索引）")]
    Remove {
        #[arg(help = "要注销的文件路径或目录前缀")]
        path: PathBuf,

        #[arg(long, help = "按目录前缀递归注销该路径下的全部资产")]
        prefix: bool,
    },

    #[command(about = "断点续扫状态机任务管控 (create, run, pause, list, status)")]
    Job {
        #[arg(short, long, default_value = "list", help = "操作动作: create, run, pause, list, status")]
        action: String,

        #[arg(help = "目标目录路径或 Job ID")]
        target: Option<String>,

        #[arg(long, help = "单次推进步数限制 (用于调试)")]
        limit: Option<usize>,
    },
}

#[derive(Subcommand)]
pub(crate) enum EnvCommands {
    #[command(about = "查看操作系统与硬件规格")]
    Show,

    #[command(about = "查看活跃动态任务与普通进程 (过滤系统底噪)")]
    Processes,

    #[command(about = "端口防撞预警与空闲端口推荐")]
    Port {
        #[arg(value_parser = clap::value_parser!(u16).range(1..=65535), help = "拟占用的网络端口号 (1-65535)")]
        port: u16,

        #[arg(short, long, default_value_t = 3, help = "推荐备用空闲端口个数")]
        suggest_count: usize,
    },
}

#[derive(Subcommand)]
pub(crate) enum MemoryCommands {
    #[command(about = "写入一条新记忆（支持 pg_tx 双时态 fact_key 与 expected_epoch）")]
    Add(crate::cli_memory_args::MemoryAddArgs),

    #[command(about = "搜索记忆 (支持 FTS5/向量 RRF 与 pg_tx 双时态快照回溯)")]
    Search {
        #[arg(help = "搜索关键词或语义描述")]
        query: String,

        #[arg(short, long, default_value_t = 10)]
        limit: usize,

        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, require_equals = true, default_missing_value = "true", help = "是否启用 Ollama 向量混合 RRF 检索（关闭请传 --hybrid=false）")]
        hybrid: bool,

        #[arg(long, help = "可选逻辑纪元时间旅行 (tx_epoch <= as_of_epoch)")]
        as_of_epoch: Option<i64>,

        #[arg(long, default_value_t = false, help = "是否包含历史已关闭版本")]
        include_history: bool,

        #[arg(long, help = "可选项目/租户隔离域")]
        tenant_scope: Option<String>,

        #[arg(long, default_value_t = false, help = "附加脱敏召回因果收据 (RecallReceipt)")]
        receipt: bool,
    },

    #[command(about = "全面体检长期记忆健康度 (含冲突/衰减检测、PG 事务健康态、墓碑擦除与睡眠整理控制)")]
    Audit(crate::cli_memory_args::MemoryAuditArgs),

    #[command(about = "生成人类可读只读记忆摘要投影 (.agent-body/memory-digest.md，0 新表 / 0 新 SPI)")]
    Digest {
        #[arg(long, help = "输出路径（默认 .agent-body/memory-digest.md；传 '-' 仅打印到 stdout）")]
        out: Option<std::path::PathBuf>,

        #[arg(long, default_value_t = 10, help = "Top 活跃记忆条数上限")]
        limit: usize,

        #[arg(long, default_value_t = false, help = "以 JSON 格式输出摘要报告")]
        json: bool,
    },

    #[command(about = "降级或硬熔断指定错误记忆（下次起全通道 0 召回，可平反恢复）")]
    Demote {
        #[arg(help = "目标记忆 ID")]
        id: String,

        #[arg(long, default_value = "manual_demote", help = "降级原因（自动脱敏写入审计账本）")]
        reason: String,

        #[arg(long, default_value_t = false, help = "硬熔断（直接置 status=outdated）")]
        hard: bool,
    },

    #[command(about = "平反恢复一条被降级/熔断的记忆")]
    Restore {
        #[arg(help = "目标记忆 ID")]
        id: String,

        #[arg(long, help = "恢复后的信任等级 (low/medium/high，默认 medium)")]
        trust_level: Option<String>,
    },

    #[command(about = "列出已降级/熔断的记忆记录")]
    Demoted {
        #[arg(short, long, default_value_t = 20, help = "返回条数上限")]
        limit: usize,
    },

    #[command(about = "列出当前语义矛盾对与隔离区记忆")]
    Conflicts(crate::cli_memory_args::MemoryConflictsArgs),

    #[command(about = "用正确记忆权威覆盖矛盾或修订记忆 (--keep 或 --supersede --content)")]
    Override(crate::cli_memory_args::MemoryOverrideArgs),

    #[command(about = "查看记忆无损原文、品质剖析，或从摘要下钻原始明细 / 反查父摘要")]
    Detail(crate::cli_memory_args::MemoryDetailArgs),

    #[command(about = "评估活跃记忆品质分布与治理建议 (golden/healthy/cooling/low)")]
    Quality(crate::cli_memory_args::MemoryQualityArgs),

    #[command(about = "正向加权高价值记忆（提升权重/置信度/半衰期，可选置顶与提信）")]
    Boost(crate::cli_memory_args::MemoryBoostArgs),

    #[command(about = "软降权低价值记忆（保持 active 可召回但下沉排序，区别于 demote 硬归零）")]
    Downweight(crate::cli_memory_args::MemoryDownweightArgs),

    #[command(about = "记忆品质衰减、冷归档与淘汰治理（默认 Dry-Run 预览，加 --apply 执行）")]
    Govern(crate::cli_memory_args::MemoryGovernArgs),

    #[command(about = "显式记忆重编译屏障（重建 FTS5 投影、推进 epoch、输出 SHA-256 摘要收据，零过期回声）")]
    Recompile {
        #[arg(long, help = "可选工作区标识（写入胶囊摘要域分隔符）")]
        workspace: Option<String>,

        #[arg(long, default_value_t = false, help = "以 JSON 格式输出重编译收据")]
        json: bool,
    },
}
