use std::path::PathBuf;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "agent-body", version = agent_body::VERSION, about = "Agent Body — 脑体分离 Agent 本体（宿主机具身底座 · Rust 版）")]
pub(crate) struct Cli {
    #[arg(short, long, help = "自定义配置文件路径")]
    pub(crate) config: Option<PathBuf>,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    #[command(about = "查看 Agent 本体运行状态与六器官统计")]
    Status,

    #[command(about = "启动交互式终端全景实时看板")]
    Tui {
        #[arg(short, long, default_value_t = 2, help = "看板刷新间隔秒数")]
        interval: u64,
    },

    #[command(about = "一键获取 Agent 本体开工简报与宿主机上下文 (默认走 BriefAssembler 三位一体组装)")]
    Brief {
        #[arg(short, long, default_value = "", help = "任务查询意图关键词")]
        query: String,

        #[arg(short, long, default_value = "", help = "会话 ID (可选，用于召回本会话关键决策)")]
        session_id: String,

        #[arg(short = 'b', long, default_value_t = 1500, help = "Token 预算上限")]
        budget_tokens: usize,

        #[arg(long, default_value_t = false, help = "使用兼容旧版极简动态扫描输出")]
        legacy: bool,
    },

    #[command(about = "新对象放置与目录位置建议")]
    Place {
        #[command(subcommand)]
        action: PlaceCommands,
    },

    #[command(about = "资产分级纳管与检索")]
    Asset {
        #[command(subcommand)]
        action: AssetCommands,
    },

    #[command(about = "宿主系统环境与动态进程")]
    Env {
        #[command(subcommand)]
        action: EnvCommands,
    },

    #[command(about = "跨会话长期记忆管理")]
    Memory {
        #[command(subcommand)]
        action: MemoryCommands,
    },

    #[command(about = "启动 MCP (Model Context Protocol) stdio 服务端供 Agent 接入")]
    Mcp {
        #[arg(long, help = "MCP 工具暴露档位: core (10工具省78% Token) | dev | ops | full")]
        profile: Option<String>,
    },

    #[command(about = "启动 Agent 本体常驻后台守护进程 (含 inotify 监听、定时进程巡检与稳态自愈)")]
    Daemon,

    #[command(about = "实体依赖关联与拓扑图")]
    Links {
        #[command(subcommand)]
        action: LinksCommands,
    },

    #[command(about = "宿主环境变更历史与开工回溯")]
    Changes {
        #[arg(short, long, help = "查询自该时间戳以来的变更 (ISO 8601, 如 2026-11-15T00:00:00)")]
        since: Option<String>,

        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },

    #[command(about = "会话完工结清与环境治理 (清理临时测试资产并归档会话纪要)")]
    Close {
        #[arg(help = "当前会话的唯一标识 (Session ID)")]
        session_id: String,

        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true", help = "是否清理受管临时目录下属于本会话的临时文件")]
        clean_temp: bool,

        #[arg(long, default_value_t = false, help = "仅预览待清理临时文件与归档摘要，不物理删除")]
        dry_run: bool,
    },

    #[command(about = "宿主机孤儿进程与临时垃圾资源安全扫描与回收")]
    Gc {
        #[arg(long, help = "待清理的临时目录路径 (缺省使用 [workspace].temp_dir，强制安全白名单)")]
        tmp_dir: Option<PathBuf>,

        #[arg(long, default_value_t = 72, help = "文件超期阈值 (小时)")]
        max_age_hours: u64,

        #[arg(long, help = "是否直接执行清理删除 (默认仅 dry-run 预览)")]
        apply: bool,
    },

    #[command(about = "宿主机客观事实图谱查询 (工具能力/端口/Systemd/Cron/源码资料)")]
    Fact {
        #[arg(help = "查询意图或关键词 (如 '处理 PDF 提取文字', '8080', 'all')")]
        query: Option<String>,

        #[arg(short, long, default_value = "auto", help = "事实类型 (capability, port, automation, impact, repo, doc, all, auto)")]
        fact_type: String,
    },

    #[command(about = "跨存储后端管理与热迁移 (SQLite / PostgreSQL / DuckDB)")]
    Storage {
        #[command(subcommand)]
        action: StorageCommands,
    },

    #[command(about = "多 Agent 协作互斥锁管理与冲突排查")]
    Coordination {
        #[command(subcommand)]
        action: CoordinationCommands,
    },

    #[command(about = "宿主运行环境与依赖完整性预检 (Preflight Check)")]
    Preflight {
        #[arg(short, long, help = "输出原始 JSON 格式以便 CI/CD 或 Agent 机器解析")]
        json: bool,
    },

    #[command(about = "启动基于浏览器的轻量级Agent 本体拓扑图与协作锁监控大屏")]
    Web {
        #[arg(long, help = "监听地址 (默认 127.0.0.1)")]
        host: Option<String>,

        #[arg(short, long, help = "监听端口 (默认 8765)")]
        port: Option<u16>,

        #[arg(long, help = "管理员操作鉴权 Token")]
        auth_token: Option<String>,
    },

    #[command(about = "HOOK 驱动集成与各 Agent 客户端自动化钩子生成")]
    Hooks {
        #[command(subcommand)]
        action: HooksCommands,
    },

    #[command(about = "确定性命令输出流式蒸馏器（压缩超阈值刷屏，100% 透传退出码并无损落盘）")]
    Distill {
        #[arg(long, default_value = "auto", help = "输出类型: auto | build_test | git_diff | search_list | http_fetch | generic")]
        kind: String,

        #[arg(long, default_value_t = 120, help = "蒸馏输出最大保留行数")]
        max_lines: usize,

        #[arg(long, default_value_t = 6144, help = "蒸馏输出最大保留字节数")]
        max_bytes: usize,

        #[arg(long, help = "通过 bash -c 执行整段命令字符串")]
        shell: Option<String>,

        #[arg(trailing_var_arg = true, allow_hyphen_values = true, help = "直接执行的命令与参数（与 --shell 二选一）")]
        cmd: Vec<String>,
    },

    #[command(about = "基于 DuckDB 列存分析引擎的宿主机时序统计与数据导出")]
    Analytics {
        #[command(subcommand)]
        action: AnalyticsCommands,
    },

    #[command(about = "宿主机已配置 MCP Server 目录扫描、列表与路由")]
    McpCatalog {
        #[command(subcommand)]
        action: McpCatalogCommands,
    },

    #[command(about = "百级 SKILL 目录扫描与 Context 防爆按需路由")]
    Skill {
        #[command(subcommand)]
        action: SkillCommands,
    },

    #[command(about = "宿主机外部可用服务通讯录与轻量健康探活")]
    Service {
        #[command(subcommand)]
        action: ServiceCommands,
    },

    #[command(about = "轻量多机联邦 Peer Mesh：对等节点 ping/facts/locks/端口/跨节点锁/图谱/对话/沙盒投递")]
    Mesh {
        #[command(subcommand)]
        action: MeshCommands,
    },

    #[command(about = "跨平台原生探针：查看当前平台探针识别的监听端口与自动化服务")]
    Platform {
        #[command(subcommand)]
        action: PlatformCommands,
    },

    #[command(about = "路演场景演示与黑白屏同步自检引擎 (list/run/roi/parity/reset)")]
    Demo {
        #[command(subcommand)]
        action: DemoCommands,
    },

    #[command(about = "实证 Benchmark 对照评测与生产效能存证账本 (workloads/run/report/ledger/compare/export/reset)")]
    Bench {
        #[command(subcommand)]
        action: BenchCommands,
    },

    #[command(about = "实际使用反馈总账 (user_feedback.md) 查看、追加与沉淀至长期记忆")]
    Feedback {
        #[command(subcommand)]
        action: FeedbackCommands,
    },

    #[command(about = "双域全链路行为审计 (IN_AGENT + OUT_OF_AGENT)、DuckDB OLAP 分析与审计驱动自进化")]
    Audit {
        #[command(subcommand)]
        action: AuditCommands,
    },

    #[command(about = "Agent 本体中枢 (BodyManifest 六器官自省、五维稳态生命体征、四级自治包络与跨大脑连续性接力)")]
    Body {
        #[command(subcommand)]
        action: BodyCommands,
    },
}

#[derive(Subcommand)]
pub(crate) enum BodyCommands {
    #[command(about = "查看本体身份证 (body_id) 与六大器官自省清单")]
    Manifest {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "评估五维本体稳态生命体征评分")]
    Vitals {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查询四级自治权限包络矩阵或评估单个动作权限")]
    Envelope {
        #[arg(long)]
        action: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
        dry_run: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "保存跨大脑连续性接力胶囊 (<=300 tok, 强制脱敏防投毒)")]
    Handoff {
        #[arg(long)]
        goal: String,
        #[arg(long, default_value = "cli-brain")]
        from_brain: String,
        #[arg(long, default_value = "cli-live")]
        session_id: String,
        #[arg(long)]
        files: Option<String>,
        #[arg(long)]
        facts: Option<String>,
        #[arg(long)]
        blockers: Option<String>,
        #[arg(long, default_value = "")]
        next_step: String,
        #[arg(long, help = "Phase 78 Continuity v2: 绑定基座模型 ID")]
        base_model_id: Option<String>,
        #[arg(long, help = "Phase 78 Continuity v2: 显式绑定快权重快照 UUID")]
        fast_weight_snapshot_id: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "恢复最近激活的跨大脑接力胶囊")]
    Resume {
        #[arg(long, default_value = "cli-brain")]
        by_brain: String,
        #[arg(long)]
        checkpoint_id: Option<String>,
        #[arg(long, help = "Phase 78 Continuity v2: 当前接管大脑基座模型 ID（同基座热挂/异构回退文本胶囊）")]
        base_model_id: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "在 L1_AUTONOMIC 包络内触发可逆稳态反射自愈")]
    Heal {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "探测跨机多本体联邦名片 (/api/v1/mesh/body_manifest)")]
    Peers {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "抓取本体内生等待事件与 /proc/self 内核性能快照（可选设为黄金性能基准）")]
    PerfSnapshot {
        #[arg(long, default_value = "cli-snap")]
        label: String,
        #[arg(long, default_value_t = false)]
        set_baseline: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "perf-report", alias = "perf-awr", about = "生成本体性能快照/黄金基线差分体检报告与瓶颈自诊处方")]
    PerfReport {
        #[arg(long)]
        snap_a: Option<String>,
        #[arg(long)]
        snap_b: Option<String>,
        #[arg(long, help = "查看已保存的历史体检报告 ID (如 perf-... / awr-...)")]
        report_id: Option<String>,
        #[arg(long, default_value_t = true, num_args = 0..=1, default_missing_value = "true", action = clap::ArgAction::Set)]
        vs_baseline: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出已保存的性能快照库元数据与黄金基线标识")]
    PerfSnapshots {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出已保存的历史性能体检差分报告清单")]
    PerfReports {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "删除指定性能快照或历史体检报告（同步清理索引）")]
    PerfDelete {
        #[arg(long, default_value = "auto", help = "删除目标类型: auto | snapshot | report")]
        kind: String,
        #[arg(long, help = "快照 ID (snap-...) 或体检报告 ID (perf-... / awr-...)")]
        id: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "在 L1_AUTONOMIC 包络内执行一键性能与内存自优化 (PRAGMA optimize + WAL + malloc_trim)")]
    PerfTune {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "输出 Prometheus / OpenMetrics 0.0.4 或 JSON 格式实时本体指标（含 18 等待事件与进程遥测）")]
    Metrics {
        #[arg(long, default_value = "prometheus", help = "输出格式: prometheus | json")]
        format: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看或切换三态运行模式 (body_only / bypass / shadow_ab) 与 MCP 工具档位 (core / dev / ops / full)")]
    RuntimeMode {
        #[arg(long, help = "设置并持久化运行模式: body_only | bypass | shadow_ab")]
        set: Option<String>,
        #[arg(long, help = "设置 shadow_ab 主响应侧: live | body")]
        shadow_primary: Option<String>,
        #[arg(long, help = "设置 MCP Schema 暴露档位: core | dev | ops | full")]
        mcp_profile: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看真实世界 Shadow A/B 对照收益与回退诊断报告 (ISSUE #43)")]
    AbReport {
        #[arg(long, default_value = "7d")]
        window: String,
        #[arg(long, default_value_t = 200)]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "立即执行一次原生实时搜索 (rg/grep) vs agent-body 索引超集 A/B 对照并入库")]
    AbCompare {
        #[arg(help = "检索查询词")]
        query: String,
        #[arg(short, long, default_value_t = 10)]
        limit: usize,
        #[arg(long, help = "限定对比检索路径前缀目录")]
        scope: Option<String>,
        #[arg(long, help = "禁用语义向量通道")]
        no_hybrid: bool,
        #[arg(long, help = "禁用数据库模糊通道")]
        no_fuzzy: bool,
        #[arg(long, help = "禁用数据库 Trigram 索引加速")]
        no_fuzzy_index: bool,
        #[arg(long, default_value_t = 1)]
        graph_hops: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Phase 87: 活跃会话实时视图
    #[command(about = "活跃会话实时视图：列出当前 TTL 窗口内的 Agent 会话 (Phase 87, ISSUE #61)")]
    Sessions {
        #[arg(long, default_value_t = 60, help = "活跃时间窗口（秒，默认 60）")]
        ttl_secs: u64,
        #[arg(long, default_value_t = 50, help = "最多返回条数")]
        limit: usize,
        #[arg(long, default_value_t = false, help = "JSON 输出（默认表格）")]
        json: bool,
    },
    /// Phase 88: 工具耗时画像 Top-N 与跨 Agent P95 趋势统计
    #[command(name = "tool-stats", alias = "statements", about = "工具耗时画像 Top-N 与跨 Agent P95 趋势统计 (Phase 88)")]
    ToolStats {
        #[arg(long, default_value_t = 3600, help = "统计时间窗口（秒，默认 3600）")]
        window_secs: u64,
        #[arg(long, default_value_t = 10, help = "慢工具返回 Top-N 条数")]
        top_n: usize,
        #[arg(long, default_value_t = 8, help = "趋势时间分桶数量")]
        buckets: usize,
        #[arg(long, default_value = "p95", help = "排序字段: p95 | total | calls | errors")]
        sort_by: String,
        #[arg(long, default_value_t = false, help = "JSON 输出（默认表格）")]
        json: bool,
    },
    /// Phase 89: 会话维度 Top-N 排行 + 实时洞察诊断
    #[command(about = "会话维度 Top-N 排行 + 实时洞察 + 健康分 (Phase 89)")]
    Dashboard {
        #[arg(long, default_value_t = 60, help = "统计时间窗口（秒，默认 60）")]
        ttl_secs: u64,
        #[arg(long, default_value_t = 5, help = "每个维度榜单返回条数")]
        top_n: usize,
        #[arg(long, default_value_t = false, help = "JSON 输出（默认表格）")]
        json: bool,
    },
    /// 签发带外一次性 L2 审批令牌（防 AI 自确认，原子防重放）
    #[command(about = "签发带外一次性 L2 审批令牌（防 AI 自确认，原子防重放）")]
    Approve {
        /// 待授权动作标识（如 lock_force_release / env_gc / link_repair_apply / runtime_mode_update）
        #[arg(long)]
        action: String,
        /// 可选目标资源标识（例如 lock_id 或路径）
        #[arg(long)]
        target: Option<String>,
        /// 签发操作人标识（默认取环境变量 USER/USERNAME 或 "cli-operator"）
        #[arg(long)]
        issued_by: Option<String>,
        /// 令牌有效期（秒，范围 5..=3600，默认 300）
        #[arg(long, default_value_t = 300)]
        ttl_secs: i64,
        /// 以 JSON 格式输出完整签发回执
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum AuditCommands {
    #[command(about = "查询双域行为审计明细")]
    Query {
        #[arg(long)]
        domain: Option<String>,
        #[arg(long)]
        actor_kind: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        outcome: Option<String>,
        #[arg(long)]
        trace_id: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long, default_value = "7d")]
        window: String,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看双域行为审计汇总与 DuckDB OLAP 热榜")]
    Summary {
        #[arg(long, default_value = "7d")]
        window: String,
        #[arg(long, default_value_t = 7)]
        days: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "按 trace_id 回溯因果审计链路")]
    Trace {
        trace_id: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "运行审计驱动自进化周期 (AOPCC 租约校准 + 摩擦热点沉淀 + 目录规则聚类)")]
    Evolve {
        #[arg(long, default_value_t = false)]
        auto_feedback: bool,
        #[arg(long, default_value_t = 3)]
        min_hits: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "校验 Agent 行为哈希链账本完整性 (Phase 85，零 DB)")]
    Verify {
        #[arg(long, help = "账本路径 (缺省 AGENT_BODY_AUDIT_CHAIN 或 ~/.agent-body/audit_chain.jsonl)")]
        path: Option<String>,
        #[arg(long, default_value_t = false, help = "要求每条带有效 ed25519 签名")]
        require_signed: bool,
        #[arg(long, help = "钉扎受信公钥(hex)；给定即隐含要求签名")]
        pubkey: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "按 agent_id 追溯行为链并可导出证据包 (Phase 85，零 DB)")]
    Agent {
        #[arg(long, help = "Agent ID；缺省列出全部")]
        agent_id: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, help = "导出证据包 JSON 到该路径")]
        export: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "鹰眼：Agent 行为宏观/微观诊断与评分 (Phase 86，ISSUE #60)")]
    Eagle {
        #[command(subcommand)]
        subcommand: EagleCommands,
    },
    #[command(about = "导出 audit_events 审计账本至 Parquet/CSV (安全白名单路径)")]
    Export {
        #[arg(long, help = "导出路径 (缺省导出到 [workspace].temp_dir/audit_events_export.csv)")]
        output_path: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "flush-outbox", about = "手动回放并清空规范审计降级 outbox 文件 (R7-1 M1 闭环)")]
    FlushOutbox {
        #[arg(long, help = "可选 outbox JSONL 路径（默认 ~/.agent-body/audit-outbox.jsonl）")]
        path: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum EagleCommands {
    #[command(about = "微观单会话画像（时间线、Top 工具、水位曲线、交互边）")]
    Session {
        #[arg(long, help = "指定 transcript 文件路径（缺省取最近 1 个会话）")]
        path: Option<String>,
        #[arg(long, help = "客户端类型 agy|claude")]
        client: Option<String>,
        #[arg(long, help = "归属 Agent ID（缺省归入 legacy）")]
        agent_id: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "宏观跨会话汇总（按 agent_id 统计趋势、失败率、交互边）")]
    Agent {
        #[arg(long, help = "Agent ID（缺省全量，历史无归属数据归入 legacy）")]
        agent_id: Option<String>,
        #[arg(long, help = "客户端过滤 agy|claude")]
        client: Option<String>,
        #[arg(long, default_value_t = 10)]
        latest: usize,
        #[arg(long, default_value = "30d")]
        window: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "按日趋势（calls / failures / out_bytes / est_tokens）")]
    Trend {
        #[arg(long)]
        agent_id: Option<String>,
        #[arg(long, default_value_t = 10)]
        latest: usize,
        #[arg(long, default_value = "30d")]
        window: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "运行 R1~R7 诊断规则并输出三项透明评分")]
    Diagnose {
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        client: Option<String>,
        #[arg(long)]
        agent_id: Option<String>,
        #[arg(long, default_value_t = 5)]
        latest: usize,
        #[arg(long, default_value = "30d")]
        window: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "Agent 效能画像与浪费点归因（token 账 / 任务 loop / 上下文质量 / 本体依赖，Phase 90）")]
    Efficiency {
        #[arg(long, help = "归属 Agent ID（缺省全量统计）")]
        agent_id: Option<String>,
        #[arg(long, default_value = "7d", help = "统计窗口 24h|7d|30d|all")]
        window: String,
        #[arg(long, default_value_t = 10, help = "动作指纹 / 浪费点返回条数")]
        top_n: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "会话级效能处方：查看浪费画像生成的行动指令，并可回灌给 Agent（Phase 91）")]
    Remedy {
        #[arg(long, help = "会话 ID（conversationId）")]
        conv_id: String,
        #[arg(long, default_value_t = false, help = "写入处方缓存（下一轮 PreInvocation 注入）并沉淀为记忆")]
        apply: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "处方疗效度量：处方回灌后浪费形态是否真的下降（Phase 92）")]
    Effect {
        #[arg(long, help = "仅看指定会话（conversationId）")]
        conv_id: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "处方归因分析：DiD 净贡献，区分「处方作用」与「会话自身漂移」（Phase 94）")]
    Attribution {
        #[arg(long, help = "仅看指定会话（conversationId）")]
        conv_id: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "本体净贡献趋势：把 DiD 归因按 UTC 日/按 Agent 聚合成时间序列（Phase 95）")]
    Contribution {
        #[arg(long, help = "归属 Agent ID（缺省全量统计）")]
        agent_id: Option<String>,
        #[arg(long, default_value_t = 7, help = "统计窗口天数（1~90）")]
        days: u32,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "本体净值账：本体自身开销 vs 本体收益，同口径对比（Phase 96）")]
    Roi {
        #[arg(long, default_value_t = 7, help = "统计窗口天数（1~90）")]
        days: u32,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "随机化对照组：真随机 A/B 的因果效应 + 观察性 DiD 偏差校准（Phase 97）")]
    Experiment {
        #[arg(long, default_value_t = 7, help = "统计窗口天数（1~90）")]
        days: u32,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "机制级随机化对照组：本体节流机制的因果节省 + 反事实偏差校准（Phase 98）")]
    Mechanism {
        #[arg(long, default_value_t = 7, help = "统计窗口天数（1~90）")]
        days: u32,
        #[arg(long, default_value = "guard", help = "机制标识：guard / distill / read_ledger")]
        mechanism: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "Agent 级画像基线与劣化告警：当前画像 vs 历史快照中位数基线（Phase 93）")]
    Baseline {
        #[arg(long, help = "归属 Agent ID（缺省全量统计）")]
        agent_id: Option<String>,
        #[arg(long, default_value_t = false, help = "先采集一条画像快照再出报告（默认只读）")]
        capture: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "导出标准化 EagleEvent JSON（供外部评测/可观测产品消费）")]
    Export {        #[arg(long)]
        output: String,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        client: Option<String>,
        #[arg(long)]
        agent_id: Option<String>,
        #[arg(long, default_value_t = 10)]
        latest: usize,
        #[arg(long, default_value = "30d")]
        window: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum FeedbackCommands {
    #[command(about = "列出 user_feedback.md 中的反馈条目")]
    List,
    #[command(about = "追加一条新反馈到 user_feedback.md")]
    Add {
        #[arg(long, default_value = "CON")]
        category: String,
        #[arg(long, default_value = "P1")]
        priority: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        evidence: String,
        #[arg(long, default_value = "")]
        target: String,
    },
    #[command(about = "将已验证反馈 (✅ Verified) 沉淀入长期记忆库")]
    Sync,
    #[command(about = "执行全生命周期信息新鲜度对账（资产写穿失效/幽灵节点剪枝/记忆去重）")]
    Reconcile {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "运行 Agent 执行回路五点对比自进化探针 (P1~P5)")]
    Probes {
        #[arg(long, default_value_t = false)]
        auto_heal: bool,
        #[arg(long, default_value_t = false)]
        auto_feedback: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum BenchCommands {
    #[command(about = "列出 22 大标准 A/B 负载与 PR-01~16 推导规则")]
    Workloads,
    #[command(about = "运行宿主机真机 A/B 对照基准 (full/macro/micro/dq/competitors/W1~W22)")]
    Run {
        #[arg(long, default_value = "full")]
        suite: String,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        save: bool,
    },
    #[command(about = "查看实证基准报告与 SHA-256 存证指纹")]
    Report {
        #[arg(long)]
        run_id: Option<String>,
        #[arg(long, default_value = "table")]
        format: String,
    },
    #[command(about = "审计生产运行态效能存证账本")]
    Ledger {
        #[arg(long, default_value = "7d")]
        window: String,
        #[arg(long)]
        tool: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = "对比两次基准评测批次的回归差异")]
    Compare {
        run_a: String,
        run_b: String,
    },
    #[command(about = "导出带 SHA-256 签名的评测报告")]
    Export {
        #[arg(long, default_value = "markdown")]
        format: String,
        #[arg(long)]
        out: Option<String>,
    },
    #[command(about = "清理 bench:* 隔离测试数据")]
    Reset,
    #[command(about = "运行四大赛道热门竞品横向实证对标 (C1记忆 / C2上下文DB / C3 AgentFS / C4宿主探针)")]
    Competitors {
        #[arg(long, default_value = "all")]
        track: String,
        #[arg(long, default_value = "markdown")]
        format: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum DemoCommands {
    #[command(about = "列出 6 大黄金路演演示剧目")]
    List,
    #[command(about = "用真实宿主机引擎执行指定路演剧目 (scene-1 ~ scene-6)")]
    Run {
        #[arg(help = "剧目 ID，如 scene-1")]
        scenario_id: String,
    },
    #[command(about = "核算宿主机实时商业价值 ROI 指标")]
    Roi,
    #[command(about = "输出黑白屏 43 工具对齐自检列表")]
    Parity,
    #[command(about = "一键清理 demo:* 沙盒隔离锁与等待队列")]
    Reset,
}


pub(crate) use crate::cli_subcommands::*;
