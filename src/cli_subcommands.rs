use std::path::PathBuf;
use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum MeshCommands {
    #[command(about = "查看本节点 mesh 配置与对等节点列表")]
    Peers,
    #[command(about = "采集并输出本节点事实（对等节点将收到的同款数据）")]
    Local,
    #[command(about = "探测所有对等节点连通性与延迟")]
    Ping,
    #[command(about = "拉取所有对等节点事实")]
    Facts,
    #[command(about = "拉取所有对等节点活跃协作锁")]
    Locks,
    #[command(about = "联邦端口查询：集群哪台机器占用了某端口")]
    Port {
        port: u16,
    },
    #[command(about = "向属主对等节点申请跨节点协作锁 (HTTP 租约)")]
    Acquire {
        #[arg(long, help = "目标对等节点基地址，如 http://192.168.31.161:8765")]
        peer: String,
        #[arg(short = 't', long)]
        resource_type: String,
        #[arg(short = 'i', long)]
        resource_id: String,
        #[arg(short, long, default_value = "exclusive")]
        scope: String,
        #[arg(short = 'a', long, default_value = "cli-agent")]
        holder_agent: String,
        #[arg(long, default_value_t = 300)]
        ttl_seconds: u64,
    },
    #[command(about = "跨节点图谱联邦探查")]
    Graph {
        #[arg(short, long, default_value = "")]
        query: String,
        #[arg(long, default_value_t = 2)]
        hops: usize,
    },
    #[command(about = "向对等节点发送 HMAC 签名结构化 Agent 对话")]
    DialogueSend {
        #[arg(long)]
        peer: String,
        #[arg(long, default_value = "")]
        thread_id: String,
        #[arg(long, default_value = "ASK_CONTEXT")]
        intent: String,
        #[arg(long)]
        content: String,
        #[arg(long, default_value = "cli-agent")]
        from_agent: String,
        #[arg(long, default_value = "")]
        to_agent: String,
    },
    #[command(about = "查看本机 Mesh 收到的跨机对话收件箱")]
    DialogueInbox {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = "确认已读一条 Mesh 对话")]
    DialogueAck {
        dialogue_id: String,
    },
    #[command(about = "向对等节点投递受控文件 (<=10MB, HMAC 签名 + 沙盒隔离)")]
    TransferSend {
        #[arg(long)]
        peer: String,
        #[arg(long)]
        file: String,
        #[arg(long, default_value = "cli-agent")]
        from_agent: String,
    },
    #[command(about = "查看本机 ~/.agent-body/mesh_inbox/ 隔离收件箱")]
    TransferInbox {
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = "显式放行隔离收件箱中的文件到目标目录")]
    TransferAccept {
        transfer_id: String,
        #[arg(long)]
        dest_dir: String,
    },
    #[command(about = "拒绝并清除隔离收件箱中的文件")]
    TransferReject {
        transfer_id: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum SkillCommands {
    #[command(about = "扫描宿主机全局与本地 SKILL.md 摘要目录（含冷库停泊项）")]
    Scan,
    #[command(about = "列出已索引的 SKILL 清单")]
    List,
    #[command(about = "按 Token 预算按需路由推荐 Top-K SKILL（防止 Context 被打爆）")]
    Route {
        #[arg(help = "任务意图")]
        intent: String,
        #[arg(short, long, default_value_t = 600)]
        budget_tokens: usize,
        #[arg(short, long, default_value_t = 3)]
        max_skills: usize,
    },
    #[command(about = "诚实审计原生目录常驻泄漏的 SKILL.md 与 description Token 开销")]
    Audit {
        #[arg(long, help = "可选显式指定冷库根目录")]
        vault_root: Option<PathBuf>,
        #[arg(long, default_value_t = false, help = "输出 JSON 报告")]
        json: bool,
    },
    #[command(about = "将低频原生 Skill 物理迁入冷库（保留 manifest 与 SHA-256 支持无损恢复）")]
    VaultPark {
        #[arg(help = "Skill 名称或原生目录路径")]
        skill: String,
        #[arg(long, help = "可选显式指定冷库根目录")]
        vault_root: Option<PathBuf>,
    },
    #[command(about = "从冷库无损恢复 Skill 至原始原生目录")]
    VaultRestore {
        #[arg(help = "冷库中的 Skill 名称")]
        skill: String,
        #[arg(long, help = "可选显式指定冷库根目录")]
        vault_root: Option<PathBuf>,
    },
    #[command(about = "按需唤醒冷库 Skill（inject=PreInvocation 一次性注入 / stage=TTL 临时软链）")]
    Wake {
        #[arg(help = "冷库中的 Skill 名称")]
        skill: String,
        #[arg(long, default_value = "inject", help = "唤醒模式: inject | stage")]
        mode: String,
        #[arg(long, help = "目标会话 conversationId（inject 模式防路径穿越校验）")]
        conv_id: Option<String>,
        #[arg(long, help = "归属会话 session_id（stage 模式供 SessionEnd 自动清理）")]
        session_id: Option<String>,
        #[arg(long, default_value_t = 3600, help = "stage 模式软链 TTL 秒数")]
        ttl_secs: u64,
        #[arg(long, help = "可选显式指定冷库根目录")]
        vault_root: Option<PathBuf>,
    },
    #[command(about = "卸载冷库 Skill 的临时软链（仅删除确认指向冷库的软链，绝不删真实目录）")]
    Unstage {
        #[arg(default_value = "all", help = "Skill 名称或 all")]
        skill: String,
        #[arg(long, help = "可选显式指定冷库根目录")]
        vault_root: Option<PathBuf>,
    },
    #[command(about = "多 Agent 沉淀资产统一清单（Skill/MCP/Script/verify_env），消除静默覆盖")]
    Artifacts {
        #[arg(long, help = "按类型过滤: skill | mcp | script | verify_env")]
        kind: Option<String>,
        #[arg(long, help = "按状态过滤: active | superseded | missing")]
        status: Option<String>,
        #[arg(long, default_value_t = false, help = "先执行多 Agent 全量扫描入库")]
        sync: bool,
        #[arg(long, default_value_t = 200, help = "返回条数上限")]
        limit: usize,
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
    #[command(about = "执行 4 维资产碰撞检测（同名异源/异名同哈希/语义重叠/实证环境端口与路径冲突）")]
    Collisions {
        #[arg(long, help = "按类型过滤: skill | mcp | script | verify_env")]
        kind: Option<String>,
        #[arg(long, default_value_t = false, help = "是否包含已降标 superseded 条目")]
        include_superseded: bool,
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
    #[command(about = "新建前防撞预检：返回碰撞告警与可复用候选")]
    CheckCreate {
        #[arg(long, help = "资产类型: skill | mcp | script | verify_env")]
        kind: String,
        #[arg(long, help = "待新建资产名称")]
        name: String,
        #[arg(long, default_value = "", help = "待新建资产描述")]
        description: String,
        #[arg(long, help = "可选内容 SHA-256")]
        sha256: Option<String>,
        #[arg(long, help = "可选监听端口（verify_env）")]
        port: Option<i32>,
        #[arg(long, help = "可选目标路径")]
        location: Option<String>,
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
    #[command(about = "晋升唯一权威版本并将同组冲突条目降标为 superseded（绝不删除源文件）")]
    PromoteCanonical {
        #[arg(help = "待晋升资产 ID")]
        artifact_id: String,
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum ServiceCommands {
    #[command(about = "登记外部服务联系人（仅存环境变量名，严禁明文密钥）")]
    Register {
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "api")]
        category: String,
        #[arg(long)]
        endpoint: String,
        #[arg(long, default_value = "https")]
        protocol: String,
        #[arg(long, default_value = "")]
        capabilities: String,
        #[arg(long, default_value = "none")]
        auth_type: String,
        #[arg(long)]
        auth_env_var: Option<String>,
        #[arg(long)]
        health_endpoint: Option<String>,
        #[arg(long)]
        usage_example: Option<String>,
    },
    #[command(about = "列出外部服务通讯录")]
    List {
        #[arg(short, long)]
        category: Option<String>,
    },
    #[command(about = "按能力关键词检索外部服务")]
    Query {
        #[arg(help = "关键词")]
        query: String,
    },
    #[command(about = "对指定外部服务执行轻量实时探活")]
    Check {
        #[arg(help = "服务名称")]
        name: String,
    },
    #[command(about = "从 config.toml 自动推导并初始化外部服务名片")]
    Bootstrap,
}

#[derive(Subcommand)]
pub(crate) enum AnalyticsCommands {
    #[command(about = "统计近期各目录文件变更热力图")]
    Heatmap {
        #[arg(short, long, default_value_t = 30, help = "回溯天数")]
        days: usize,
    },
    #[command(about = "统计资产增长、记忆衰减与事实图谱趋势")]
    Trend {
        #[arg(short, long, default_value = "assets", help = "指标类型 (assets / memories / changes)")]
        metric: String,

        #[arg(short, long, default_value_t = 30, help = "回溯天数")]
        days: usize,
    },
    #[command(about = "将指定数据表导出为 Parquet/CSV 文件")]
    Export {
        #[arg(short, long, help = "数据表名 (assets / changes / memories / fact_nodes / fact_edges / links / active_processes)")]
        table: String,

        #[arg(short, long, help = "目标输出文件绝对路径")]
        output_path: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum HooksCommands {
    #[command(about = "自动生成指定 Agent 客户端的 Pre/Post Hook 与 Token 优化集成配置 (AGY 含 token_optimizer.py + .ripgreprc)")]
    Generate {
        #[arg(short, long, help = "目标客户端类型 (agy, cursor, claude, codex, hermes, git)")]
        client: String,

        #[arg(short, long, help = "写入目标根目录 (若未指定则输出到标准输出)")]
        out_dir: Option<PathBuf>,

        #[arg(long, help = "仅预览生成内容，不实际写入磁盘", default_value_t = false)]
        dry_run: bool,

        #[arg(long, help = "覆盖已有非托管客户端文件前先备份（默认非破坏式合并并跳过冲突脚本）", default_value_t = false)]
        force: bool,
    },
    #[command(about = "执行前置防撞检查与 Token 守卫门禁 (端口/文件/协作锁/噪音目录拦截与切片 overwrite)")]
    Pre {
        #[arg(short, long, help = "即将调用的工具名 (如 write_file, read_file, run_command, bind_port)")]
        tool_name: String,

        #[arg(short, long, default_value = "{}", help = "工具入参 JSON 字符串")]
        args: String,
    },
    #[command(about = "执行后置变更通知、自动事实同步与 AOPCC 碰壁自愈")]
    Post {
        #[arg(short, long, help = "刚执行完成的工具名")]
        tool_name: String,

        #[arg(short, long, default_value = "{}", help = "工具入参 JSON 字符串")]
        args: String,

        #[arg(
            long,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            action = clap::ArgAction::Set,
            help = "该工具调用是否成功 (兼容 --success 与 --success=false)"
        )]
        success: bool,

        #[arg(short = 'e', long, help = "可选失败错误输出（触发 AOPCC 秒级自愈处方）")]
        error_output: Option<String>,
    },
    #[command(about = "原生 Rust Hook 单入口桥接器（读取 stdin JSON 并输出客户端协议）")]
    Bridge {
        #[arg(help = "Hook 事件名: session_start | pre_tool | post_tool | pre_invocation | stop")]
        event: String,
        #[arg(long, default_value = "agy", help = "客户端协议: agy | claude | cursor | codex | hermes")]
        client: String,
    },
    #[command(about = "零 DB 提取多语言文件结构骨架与精确符号行号（供预读或调试）")]
    Outline {
        #[arg(help = "目标文件绝对或相对路径")]
        path: PathBuf,
        #[arg(long, default_value_t = 80, help = "最大提取符号条数")]
        max_items: usize,
        #[arg(long, help = "仅优先显示该行号之后的符号（如首屏 250 行之后）")]
        after_line: Option<usize>,
        #[arg(long, default_value_t = 4096, help = "文本导览输出最大字节上限")]
        max_bytes: usize,
        #[arg(long, default_value_t = false, help = "以 JSON 格式输出完整 FileOutline")]
        json: bool,
    },
    #[command(about = "查看或清空指定会话的 Session Read Ledger 读账本统计（零 DB）")]
    ReadLedger {
        #[arg(help = "会话 ID (conversationId)")]
        conversation_id: String,
        #[arg(long, default_value_t = false, help = "清空该会话读账本文件")]
        clear: bool,
        #[arg(long, default_value_t = false, help = "以 JSON 格式输出")]
        json: bool,
    },
    #[command(about = "基于 transcriptPath 的增量 Token 归因、降本成效与水位诊断审计（零 DB）")]
    TokenAudit {
        #[arg(long, help = "显式指定 transcript_full.jsonl / transcript.jsonl 或日志目录")]
        path: Option<PathBuf>,
        #[arg(long, help = "显式指定会话 ID (conversationId)")]
        session: Option<String>,
        #[arg(long, default_value_t = 1, help = "自动扫描最近活跃的 N 个会话")]
        latest: usize,
        #[arg(long, default_value_t = false, help = "仅读取 transcript.jsonl，不自动切换 transcript_full.jsonl")]
        compact_only: bool,
        #[arg(long, default_value_t = false, help = "忽略增量字节游标缓存，强制全量重算")]
        no_cache: bool,
        #[arg(long, default_value_t = false, help = "以 JSON 格式输出")]
        json: bool,
        #[arg(long, help = "过滤大脑客户端：antigravity / claude / codex / all")]
        client: Option<String>,
        #[arg(long, default_value_t = false, help = "输出跨大脑主权效能与护城河账本（象限 B/C 聚合）")]
        sovereign: bool,
    },
    #[command(about = "基于历史 transcriptPath 的离线回放 A/B Benchmark（对比裸跑 / 静态 Normal / 动态水位）")]
    ReplayBench {
        #[arg(long, help = "显式指定 transcript_full.jsonl / transcript.jsonl 或日志目录")]
        path: Option<PathBuf>,
        #[arg(long, help = "显式指定会话 ID (conversationId)")]
        session: Option<String>,
        #[arg(long, default_value_t = 3, help = "自动回放最近活跃的 N 个会话")]
        latest: usize,
        #[arg(long, default_value_t = false, help = "仅读取 transcript.jsonl，不自动切换 transcript_full.jsonl")]
        compact_only: bool,
        #[arg(long, help = "覆盖用于动态水位档位测算的上下文窗口大小（如 200000）")]
        context_window: Option<usize>,
        #[arg(long, default_value_t = false, help = "以 JSON 格式输出")]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum CoordinationCommands {
    #[command(about = "原子申请资源协作互斥/共享锁 (端口/目录/服务/文件/自定义)")]
    Acquire {
        #[arg(short = 't', long, help = "资源类型: port, directory, service, file, custom")]
        resource_type: String,

        #[arg(short = 'i', long, help = "资源标识 (例如 8080, /path/to/workspace)")]
        resource_id: String,

        #[arg(short, long, default_value = "exclusive", help = "锁模式: exclusive 或 shared")]
        scope: String,

        #[arg(short = 'a', long, default_value = "cli-agent", help = "持有者 Agent 标识")]
        holder_agent: String,

        #[arg(long, help = "持有者进程 PID (可选)")]
        holder_pid: Option<u32>,

        #[arg(long, default_value_t = 300, help = "锁有效期秒数 (5~3600)")]
        ttl_seconds: u64,
    },
    #[command(about = "列出当前所有生效中的活跃资源协作锁")]
    List {
        #[arg(short, long, help = "按资源类别过滤: port, directory, service, file, custom")]
        resource_type: Option<String>,
    },
    #[command(about = "手动释放指定资源锁 (支持 --lock-id / 位置参数 <LOCK_ID> 或 -t/-i 资源匹配，--force=false 校验持有者)")]
    Release {
        #[arg(long, help = "锁的唯一标识 lock_id（可与 -t/-i 二选一）")]
        lock_id: Option<String>,

        #[arg(value_name = "LOCK_ID", conflicts_with = "lock_id", help = "锁的唯一标识 lock_id（位置参数，等价于 --lock-id）")]
        lock_id_pos: Option<String>,

        #[arg(short = 't', long, help = "按资源类型匹配释放: port, directory, service, file, custom")]
        resource_type: Option<String>,

        #[arg(short = 'i', long, help = "按资源标识匹配释放")]
        resource_id: Option<String>,

        #[arg(short = 'a', long, help = "持有者 Agent 标识（当 --force=false 时用于权限校验）")]
        holder_agent: Option<String>,

        #[arg(long, help = "是否强制释放（默认 false，需显式 --force=true）", default_value_t = false, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
        force: bool,
    },
    #[command(about = "为已有活跃协作锁续期 (支持 --lock-id 或 -t/-i 资源匹配)")]
    Renew {
        #[arg(long, help = "锁的唯一标识 lock_id（可与 -t/-i 二选一）")]
        lock_id: Option<String>,

        #[arg(short = 't', long, help = "按资源类型匹配续期: port, directory, service, file, custom")]
        resource_type: Option<String>,

        #[arg(short = 'i', long, help = "按资源标识匹配续期")]
        resource_id: Option<String>,

        #[arg(short = 'a', long, help = "持有者 Agent 标识（用于校验所有权）")]
        holder_agent: Option<String>,

        #[arg(long, default_value_t = 300, help = "续期增加秒数 (5~3600)")]
        ttl_seconds: u64,
    },
    #[command(about = "手动回收所有已过期的死锁")]
    Gc,
    #[command(about = "排队等待并获取资源协作锁（含死锁环路预检）")]
    Wait {
        #[arg(short = 't', long)]
        resource_type: String,
        #[arg(short = 'i', long)]
        resource_id: String,
        #[arg(short, long, default_value = "exclusive")]
        scope: String,
        #[arg(short = 'a', long, default_value = "cli-agent")]
        holder_agent: String,
        #[arg(long, default_value_t = 300)]
        ttl_seconds: u64,
        #[arg(long, default_value_t = 5000)]
        wait_timeout_ms: u64,
        #[arg(long, default_value_t = 100)]
        priority: i32,
    },
    #[command(about = "执行 Wait-For Graph (WFG) 全局死锁环路与等待队列检测")]
    Deadlock,
}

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
    Add {
        #[arg(short, long, visible_alias = "category", help = "记忆类型 (decision/task/experience/preference/fact/note)", default_value = "decision")]
        r#type: String,

        #[arg(short, long, help = "记忆正文内容")]
        content: String,

        #[arg(short, long, help = "一句话摘要")]
        summary: Option<String>,

        #[arg(long, help = "可选逻辑主键（用于双时态版本链与写穿更新）")]
        fact_key: Option<String>,

        #[arg(long, default_value = "L3_SEMANTIC", help = "证据分级 (L1_EXPLICIT/L2_STRUCTURAL/L3_SEMANTIC)")]
        evidence_tier: String,

        #[arg(long, help = "可选 CAS 期望逻辑纪元 (tx_epoch)")]
        expected_epoch: Option<i64>,

        #[arg(long, help = "可选项目/租户隔离域")]
        tenant_scope: Option<String>,

        #[arg(long, help = "可选：声明修订并替代既有活跃记忆 ID（旧记录转为 outdated，新记录版本 +1）")]
        supersedes: Option<String>,

        #[arg(long, help = "可选 CAS 期望版本号（配合 --supersedes 校验当前版本）")]
        expected_version: Option<u32>,

        #[arg(long, help = "可选：证据引用（可重复传入，如 memory:<id> / asset:<id> / file:<path> / URL）")]
        evidence: Vec<String>,

        #[arg(long, help = "可选：记忆过期时间（RFC3339 或 YYYY-MM-DD HH:MM:SS，到期后自动失效）")]
        expires_at: Option<String>,
    },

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
    Audit {
        #[arg(long, help = "若存在冲突，指定归档淘汰的旧记忆 ID")]
        archive_id: Option<String>,

        #[arg(long, default_value_t = false, help = "查看 PostgreSQL 事务级记忆健康状态与当前 tx_epoch")]
        tx_status: bool,

        #[arg(long, alias = "tombstone-fact-key", help = "将指定 fact_key 墓碑化（0% 僵尸召回）")]
        tombstone_fact: Option<String>,

        #[arg(long, help = "L1_AUTONOMIC 空闲睡眠整理控制: status | run | dry_run | pause | resume")]
        sleep_action: Option<String>,

        #[arg(long, default_value_t = false, help = "配合 --sleep-action run 忽略空闲窗口门禁强制执行一轮整理")]
        force: bool,

        #[arg(long, help = "Phase 78 方案 B 旁路快权重控制: status | lineage | compact | unlearn | rollback")]
        fast_weight_action: Option<String>,

        #[arg(long, help = "配合 --fast-weight-action rollback 指定目标 tx_epoch")]
        target_epoch: Option<i64>,

        #[arg(long, help = "配合 --fast-weight-action lineage 指定快照 UUID")]
        snapshot_id: Option<String>,

        #[arg(long, help = "配合 --fast-weight-action compact/unlearn 指定基座模型 ID")]
        base_model_id: Option<String>,

        #[arg(long, help = "可选快权重适配器形态 (inplace_ttt/atlas_state/larimar_mem/scol_lora)")]
        adapter_kind: Option<String>,

        #[arg(long, help = "可选：主动淘汰指定记忆 ID（status=outdated，区别于冷存储 archived）")]
        retire_id: Option<String>,

        #[arg(long, help = "可选：配合 --retire-id 校验 CAS 期望版本号")]
        expected_version: Option<u32>,

        #[arg(long, visible_alias = "reason", help = "可选：配合 --retire-id 记录淘汰原因")]
        retire_reason: Option<String>,

        #[arg(long, help = "可选：沿 supersedes 边双向追溯指定记忆 ID 的版本演进历史")]
        history_id: Option<String>,
    },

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
}
