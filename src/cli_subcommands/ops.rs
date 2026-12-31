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
    #[command(about = "查看本节点 HA 集群租约角色与 fencing_epoch (RFC 38 Wave 3)")]
    HaStatus,
    #[command(about = "主动让出本节点 HA Leader 租约以触发无损切主 (RFC 38 Wave 3)")]
    HaStepDown,
}

#[derive(Subcommand)]
pub(crate) enum SkillCommands {
    #[command(about = "扫描宿主机全局与本地 SKILL.md 摘要目录（含冷库停泊项）")]
    Scan {
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
    #[command(about = "列出已索引的 SKILL 清单")]
    List {
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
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
    #[command(about = "静态校验零编译四槽位领域基因包 (gene_pack.toml · RFC 27) 并输出规范 SHA-256 指纹")]
    GeneValidate {
        #[arg(help = "gene_pack.toml 文件路径或包含它的基因包目录")]
        path: PathBuf,
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
    #[command(about = "零 Token 评估领域基因包 6 态反纸上谈兵达尔文记分卡 (Proven/Neutral/Vaporware/Harmful/...)")]
    GeneScorecard {
        #[arg(help = "gene_pack.toml 文件路径或包含它的基因包目录")]
        path: PathBuf,
        #[arg(long, help = "可选起始时间 RFC3339 (如 2026-12-01T00:00:00Z)")]
        since: Option<String>,
        #[arg(long, default_value_t = false, help = "输出 JSON")]
        json: bool,
    },
    #[command(about = "将已实证达标 (Proven) 的领域基因包结晶导出为带源指纹溯源的可复现 gene_pack.toml")]
    GeneCrystallize {
        #[arg(help = "源 gene_pack.toml 文件路径或包含它的基因包目录")]
        path: PathBuf,
        #[arg(short, long, help = "输出目标文件路径（留空则打印至标准输出）")]
        out: Option<PathBuf>,
        #[arg(long, default_value = "local-proven", help = "结晶来源标签")]
        source: String,
        #[arg(long, default_value_t = false, help = "允许在未满 Proven 样本前强制预览结晶导出")]
        allow_unproven: bool,
    },
    #[command(about = "校验并将 gene_pack.toml 幂等挂载至当前 config.toml 的 [gateway].gene_pack_paths")]
    GeneInstall {
        #[arg(help = "gene_pack.toml 文件路径或包含它的基因包目录")]
        path: PathBuf,
        #[arg(long, default_value_t = false, help = "同时将 [gateway].enabled 设为 true")]
        enable_gateway: bool,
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
    #[command(about = "查看或清空指定会话的 Session Read Ledger 读账本或跨会话摘要缓存（零 DB）")]
    ReadLedger {
        #[arg(
            required_unless_present = "cross_session",
            help = "会话 ID (conversationId)；传入 --cross-session 时可省略"
        )]
        conversation_id: Option<String>,
        #[arg(long, default_value_t = false, help = "查看或清空跨会话文件摘要复用缓存 (cross_session_digests.json)")]
        cross_session: bool,
        #[arg(long, default_value_t = false, help = "清空对应账本或跨会话摘要缓存文件")]
        clear: bool,
        #[arg(long, default_value_t = false, help = "仅清理跨会话摘要缓存中已失效（文件变更/删除/TTL过期）的条目")]
        prune_stale: bool,
        #[arg(long, help = "按失效原因过滤查看或定向清理: modified_on_disk | missing_on_disk | ttl_expired")]
        stale_reason: Option<String>,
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
        #[arg(long, help = "过滤大脑客户端：antigravity / claude / codex / all")]
        client: Option<String>,
        #[arg(long, default_value_t = false, help = "以 JSON 格式输出")]
        json: bool,
    },
    #[command(about = "确定性收割生产摩擦与失败样本并导出同构 JSONL（双重脱敏 + 去重 + ReplayBench 自检）")]
    Harvest {
        #[arg(long, help = "显式指定 transcript_full.jsonl / transcript.jsonl 或日志目录")]
        path: Option<PathBuf>,
        #[arg(long, help = "显式指定会话 ID (conversationId)")]
        session: Option<String>,
        #[arg(long, default_value_t = 5, help = "自动扫描最近活跃的 N 个会话")]
        latest: usize,
        #[arg(long, default_value_t = false, help = "仅读取 transcript.jsonl，不自动切换 transcript_full.jsonl")]
        compact_only: bool,
        #[arg(long, default_value = "7d", help = "审计事件回溯时间窗口（如 24h / 7d / 30d）")]
        window: String,
        #[arg(long, default_value_t = 4096, help = "高噪声输出收割最小原始字节数阈值")]
        min_raw_bytes: usize,
        #[arg(
            long,
            default_value_t = true,
            action = clap::ArgAction::Set,
            num_args = 0..=1,
            default_missing_value = "true",
            help = "是否只读附着 audit_events 中的 IN_AGENT 摩擦事件"
        )]
        include_audit: bool,
        #[arg(long, help = "过滤大脑客户端：antigravity / claude / codex / all")]
        client: Option<String>,
        #[arg(long, help = "导出同构回归 JSONL 文件路径（0o600 权限，并自动执行 ReplayBench 回放自检）")]
        out: Option<PathBuf>,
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
pub(crate) enum ShimCommands {
    #[command(about = "安装 opt-in 薄 Shell 垫片 (git/docker/psql/cargo/curl) 至 ~/.agent-body/shims，绝不改写全局 PATH")]
    Install {
        #[arg(long, help = "自定义 shim 安装目录（默认 ~/.agent-body/shims 或 AGENT_BODY_SHIM_DIR）")]
        dir: Option<PathBuf>,

        #[arg(long, value_delimiter = ',', help = "仅安装指定命令（默认全部: git,docker,psql,cargo,curl）")]
        commands: Vec<String>,

        #[arg(long, default_value_t = false, help = "仅预览安装计划，不写入磁盘")]
        dry_run: bool,

        #[arg(long, default_value_t = false, help = "强制替换目标目录内已存在的非托管同名文件")]
        force: bool,

        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "体检 opt-in Shell 垫片安装状态、PATH 激活状态与真实二进制解析结果")]
    Status {
        #[arg(long, help = "自定义 shim 目录（默认 ~/.agent-body/shims 或 AGENT_BODY_SHIM_DIR）")]
        dir: Option<PathBuf>,

        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "100% 无残留卸载受管 Shell 垫片与清单（保留目录内用户非托管文件）")]
    Uninstall {
        #[arg(long, help = "自定义 shim 目录（默认 ~/.agent-body/shims 或 AGENT_BODY_SHIM_DIR）")]
        dir: Option<PathBuf>,

        #[arg(long, default_value_t = false, help = "仅预览将清理的受管垫片，不实际删除")]
        dry_run: bool,

        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
}

