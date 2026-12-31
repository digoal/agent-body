use std::path::PathBuf;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "agent-body", version = concat!(env!("CARGO_PKG_VERSION"), " (", env!("BUILD_GIT_HASH"), ")"), about = "Agent Body — 脑体分离 Agent 本体（宿主机具身底座 · Rust 版）")]
pub(crate) struct Cli {
    #[arg(short, long, help = "自定义配置文件路径")]
    pub(crate) config: Option<PathBuf>,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    #[command(about = "一键冷启动初始化 (持久化 MCP 档位 + 建库 + 环境预检 + 可选客户端 Hook 生成)")]
    Init {
        #[arg(long, default_value = "core", help = "MCP 工具暴露档位: core | dev | ops | full")]
        profile: String,

        #[arg(long, help = "可选同步生成客户端 Hook: agy | cursor | claude | codex | hermes | git | none")]
        client: Option<String>,

        #[arg(long, help = "客户端 Hook 输出根目录 (配合 --client 使用)")]
        out_dir: Option<PathBuf>,

        #[arg(long, default_value_t = false, help = "仅预览初始化步骤与环境预检，不写入 config.toml / body.db / Hook")]
        dry_run: bool,

        #[arg(long, default_value_t = false, help = "覆盖已有非托管客户端文件前先备份（默认仅非破坏式合并并跳过冲突脚本）")]
        force: bool,

        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },

    #[command(about = "无损卸载客户端托管 Hook/规则区块并可选清理本地本体数据")]
    Uninstall {
        #[arg(long, default_value = "all", help = "目标客户端: all | agy | cursor | claude | codex | hermes | git (支持逗号分隔)")]
        client: String,

        #[arg(long, help = "项目根目录（用于剥离仓库内生成的前端规则/Hook/脚本；未传则仅处理本地数据）")]
        out_dir: Option<PathBuf>,

        #[arg(long, default_value_t = false, help = "显式清理 ~/.agent-body/ 本地数据与配置文件")]
        purge_data: bool,

        #[arg(long, default_value_t = false, help = "仅预览将清理或删除的文件，不落盘修改")]
        dry_run: bool,

        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },

    #[command(about = "查看 Agent 本体运行状态与六器官统计")]
    Status,

    #[command(about = "启动交互式终端全景实时看板 (可选特性 --features tui，推荐改用 web 或 body vitals)")]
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

        #[arg(long, default_value_t = false, help = "附加脱敏召回因果收据 (RecallReceipt)")]
        receipt: bool,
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
        #[arg(long, help = "MCP 工具暴露档位: core (别名 minimal, 10工具省~92% Schema Token) | dev | ops | full")]
        profile: Option<String>,

        #[arg(long, default_value_t = false, help = "启用 MCP Gateway 聚合代理模式（纳管 [gateway.upstreams] 第三方 MCP 并强制经由脑体总线裁决）")]
        gateway: bool,

        #[arg(long, help = "MCP Gateway 认知面档位: minimal | full（缺省读取 [gateway].profile）")]
        gateway_profile: Option<String>,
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

        #[arg(long, allow_hyphen_values = true, help = "可选目标接力摘要（提供后自动写入跨大脑断点续传胶囊）")]
        handoff_goal: Option<String>,

        #[arg(long, allow_hyphen_values = true, help = "接力来源标识（如 hook:claude:stop 或人工指定）")]
        from_brain: Option<String>,

        #[arg(long = "next-step", allow_hyphen_values = true, help = "下一步建议说明")]
        next_steps: Vec<String>,

        #[arg(long = "active-file", allow_hyphen_values = true, help = "活跃工作文件路径（可多次传入，写入接力胶囊）")]
        active_files: Vec<String>,

        #[arg(long = "workspace-root", allow_hyphen_values = true, help = "所属工作区根目录（用于跨项目接力胶囊隔离）")]
        workspace_root: Option<String>,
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

    #[command(about = "宿主机客观事实图谱查询与手工录入 (query / fact manual ...)")]
    Fact {
        #[command(subcommand)]
        action: Option<FactCommands>,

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

    #[command(about = "Opt-in 轻量 Shell Shim 边界守卫生命周期管理 (install / status / uninstall，消灭 soft_rules_only 盲区)")]
    Shim {
        #[command(subcommand)]
        action: ShimCommands,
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
        #[arg(long, visible_alias = "goal-summary")]
        goal: String,
        #[arg(long, default_value = "cli-brain")]
        from_brain: String,
        #[arg(long, default_value = "cli-live")]
        session_id: String,
        #[arg(long, visible_alias = "active-files")]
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
        #[arg(long, visible_alias = "from-brain", default_value = "cli-brain")]
        by_brain: String,
        #[arg(long, help = "可选调用方会话标识（与 body handoff / MCP handoff_resume 对称）")]
        session_id: Option<String>,
        #[arg(long)]
        checkpoint_id: Option<String>,
        #[arg(long, help = "工作区根目录（默认自动解析当前工作区）")]
        workspace_root: Option<String>,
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
    #[command(about = "终局罗盘 v2 产品自进化可观测性体检（v2_endgame：B/C/A/R1 10 项护城河断言、G1~G3 护栏与决策队列）")]
    Evolution {
        #[arg(long, default_value = "7d")]
        window: String,
        #[arg(long, default_value_t = false)]
        snapshot: bool,
        #[arg(long, default_value_t = 10)]
        history: usize,
        #[arg(long, default_value_t = false, help = "输出 26 项反纸上谈兵特征记分卡与慢漂移告警")]
        features: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看或切换零额外 Token 日常演进数据采集档位 (off / standard / deep)")]
    EvolutionCollect {
        #[arg(long, help = "采集档位: off | standard | deep")]
        mode: Option<String>,
        #[arg(long, help = "daemon 周期性演进快照间隔（秒，>= 60）")]
        snapshot_interval_secs: Option<u64>,
        #[arg(long, help = "deep 档位下静默只读 Shadow A/B 采样率 (0.0..=1.0)")]
        shadow_sample_rate: Option<f64>,
        #[arg(long, action = clap::ArgAction::Set, help = "是否启用本地失败样本静默收割: true | false")]
        harvest: Option<bool>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "导出 100% 本地脱敏的离线演进分析包 (evolution_digest.md + harvest_regression.jsonl + manifest.json)")]
    EvolutionExport {
        #[arg(long, default_value = "14d")]
        window: String,
        #[arg(long, help = "自定义导出目录（默认 ~/.agent-body/evolution/packs/pack-<timestamp>）")]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "0-Token 扫描 6 类硬摩擦并输出带跨机指纹 ab-fp:<12hex> 的 GitHub Issue 候选列表")]
    IssueCandidates {
        #[arg(long, default_value = "14d")] window: String,
        #[arg(long, default_value_t = 3)] min_count: usize,
        #[arg(long, default_value = "l1", help = "外发隐私分级: l0 | l1 | l2")] tier: String,
        #[arg(long, help = "按分类过滤: self_fault | guard_fp | waste_signal | dx_friction | perf_regression | capability_gap")] category: Option<String>,
        #[arg(long, default_value = "digoal/agent-body")] repo: String,
        #[arg(long, default_value_t = false)] json: bool,
    },
    #[command(about = "生成单题脱敏 GitHub Issue 草案与指纹查重 +1 评论模板（0 Token 确定性模板）")]
    IssueDraft {
        #[arg(long, help = "指定指纹（如 ab-fp:1234567890ab）；省略时取最高优先级候选")] fingerprint: Option<String>,
        #[arg(long, default_value = "14d")] window: String,
        #[arg(long, default_value_t = 1)] min_count: usize,
        #[arg(long, default_value = "digoal/agent-body")] repo: String,
        #[arg(long, help = "可选落盘 Markdown 路径")] out: Option<PathBuf>,
        #[arg(long, default_value_t = false)] json: bool,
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
    #[command(about = "立即执行一次原生实时搜索 (rg/grep) vs agent-body 索引超集 A/B 对照并入库（默认只读，--auto-heal 开启写穿自愈）")]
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
        #[arg(long, default_value_t = false, help = "检测到 H1/H2 时显式写穿自愈索引（默认只读）")]
        auto_heal: bool,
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
        /// 可选载荷 SHA-256 绑定摘要（64 位十六进制，失配 fail-closed）
        #[arg(long)]
        payload_sha256: Option<String>,
        /// 可选审批工单/变更单引用编号
        #[arg(long)]
        ticket_ref: Option<String>,
        /// 可选绑定的调用代理 ID（仅该 agent 可消费令牌）
        #[arg(long)]
        bound_agent: Option<String>,
        /// 可选风险摘要说明
        #[arg(long)]
        risk_summary: Option<String>,
        /// 以 JSON 格式输出完整签发回执
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// 会话级临时资源账本查询、登记与分级回收（0 新 DB 表）
    #[command(about = "会话临时资源账本追踪与安全分级回收 (resources / register-resource / reclaim)")]
    Session {
        #[command(subcommand)]
        action: SessionCommands,
    },
    #[command(about = "查看、预览/回滚或回收 CoW 本地状态分支快照 (默认只读；--restore 需配 --confirm 才写入)")]
    Branches {
        #[arg(long, help = "指定待恢复的 branch_id（未带 --confirm 时仅做只读预检）")]
        restore: Option<String>,
        #[arg(long, default_value_t = false, help = "与 --restore 联用：确认执行原子分支回滚（回滚前自动生成 pre-merge 备份）")]
        confirm: bool,
        #[arg(long, default_value_t = false, help = "回收所有已过期的状态分支快照文件")]
        gc: bool,
        #[arg(long, help = "自定义分支目录（缺省为当前 SQLite 库同级 branches/ 目录）")]
        branch_dir: Option<PathBuf>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "undo-list", about = "列出写前自动微快照（含与磁盘实时差异状态）")]
    UndoList {
        #[arg(long, help = "按会话 ID 过滤")]
        session_id: Option<String>,
        #[arg(long, help = "按目标文件路径过滤")]
        path: Option<String>,
        #[arg(long, default_value_t = 20, help = "最多返回条数")]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "undo-rollback", about = "回滚单个微快照或按 group_id 批量回滚（默认 dry-run，传 --apply 实际写入）")]
    UndoRollback {
        #[arg(long, help = "目标 snapshot_id（与 --group-id 二选一）")]
        snapshot_id: Option<String>,
        #[arg(long, help = "成组批量回滚 group_id（与 --snapshot-id 二选一）")]
        group_id: Option<String>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, help = "是否仅预览不写入（默认 true）")]
        dry_run: bool,
        #[arg(long, default_value_t = false, help = "实际执行回滚（等价 --dry-run=false）")]
        apply: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "preflight-edit", about = "编辑前高风险感知与历史避坑预检")]
    PreflightEdit {
        #[arg(help = "待编辑文件路径")]
        path: String,
        #[arg(long, help = "可选会话 ID")]
        session_id: Option<String>,
        #[arg(long, default_value_t = 2, help = "返回风险提示上限")]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "taint-status", about = "查看会话 CaMeL 污点状态")]
    TaintStatus {
        #[arg(long, help = "可选会话 ID（留空列出全部活跃污点会话）")]
        session_id: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "taint-clear", about = "清除指定会话的 CaMeL 污点状态并记录审计")]
    TaintClear {
        #[arg(help = "目标会话 ID")]
        session_id: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "task-claim", about = "原子认领多 Agent 协同任务（带 fencing_token）")]
    TaskClaim {
        #[arg(help = "目标 task_id")]
        task_id: String,
        #[arg(long, help = "认领方 agent_id")]
        agent_id: String,
        #[arg(long, default_value_t = 1, help = "单调递增 fencing_token（>= 1）")]
        fencing_token: u64,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "task-release", about = "释放多 Agent 协同任务认领（须匹配持有者与 fencing_token）")]
    TaskRelease {
        #[arg(help = "目标 task_id")]
        task_id: String,
        #[arg(long, help = "当前持有者 agent_id")]
        agent_id: String,
        #[arg(long, default_value_t = 1, help = "精确匹配当前 fencing_token")]
        fencing_token: u64,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "task-list", about = "列出当前活跃的多 Agent 协同任务认领")]
    TaskList {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(name = "receipt", about = "生成、离线验真或列出防篡改工单回执 (work_receipt)")]
    Receipt(crate::cli_wave4_args::ReceiptArgs),
    #[command(name = "idempotency-list", about = "只读列出最近的写操作幂等去重守卫记录")]
    IdempotencyList(crate::cli_wave4_args::IdempotencyListArgs),
    #[command(name = "approval-request", about = "创建并入队一条 HITL 待人工审批请求")]
    ApprovalRequest(crate::cli_wave5_args::ApprovalRequestArgs),
    #[command(name = "approval-pending", about = "列出当前待人工审批请求")]
    ApprovalPending(crate::cli_wave5_args::ApprovalPendingArgs),
    #[command(name = "approval-decide", about = "裁决一条 HITL 审批请求 (L2_SUPERVISED)")]
    ApprovalDecide(crate::cli_wave5_args::ApprovalDecideArgs),
    #[command(name = "approval-dispatch", about = "向飞书/钉钉/Slack 派发待审批卡片 (RFC 38 Wave 2)")]
    ApprovalDispatch(crate::cli_wave5_args::ApprovalDispatchArgs),
    #[command(name = "saga-list", about = "列出已登记的现实动作 Saga 生命周期记录")]
    SagaList(crate::cli_wave5_args::SagaListArgs),
    #[command(name = "saga-compensate", about = "按 LIFO 逆序执行 Saga 补偿 (L2_SUPERVISED)")]
    SagaCompensate(crate::cli_wave5_args::SagaCompensateArgs),
    #[command(name = "task-renew", about = "按 TTL 续租已认领的多 Agent 协同任务")]
    TaskRenew(crate::cli_wave5_args::TaskRenewArgs),
    #[command(name = "task-delegate", about = "签发作用域单调收窄的跨 Agent 委托契约 (L2_SUPERVISED)")]
    TaskDelegate(crate::cli_wave5_args::TaskDelegateArgs),
    #[command(name = "change-window-status", about = "评估当前企业变更冻结窗口状态")]
    ChangeWindowStatus(crate::cli_wave5_args::ChangeWindowStatusArgs),
    #[command(about = "FDE 岗位包与数字员工上岗控制面（init / ingest / exam / promote / recall）")]
    Role {
        #[command(subcommand)]
        action: crate::cli_role_args::RoleCommands,
    },
    #[command(about = "数字员工身份档案、OKR/KPI 考核与日报/周报控制面（init / okr-set / kpi / report）")]
    Emp {
        #[command(subcommand)]
        action: Box<crate::cli_emp_args::EmpCommands>,
    },
}

#[derive(Subcommand)]
pub(crate) enum SessionCommands {
    #[command(about = "列出并审计会话登记的临时资源与存活残留")]
    Resources {
        #[arg(help = "会话 ID")]
        session_id: String,
    },
    #[command(name = "register-resource", about = "显式登记会话临时资源或可复用实证环境")]
    RegisterResource {
        #[arg(help = "会话 ID")]
        session_id: String,
        #[arg(long, help = "资源类型: temp_file | temp_clone | verify_process | docker_container | reusable_env")]
        kind: String,
        #[arg(long, help = "处置策略: ephemeral | reusable_env")]
        disposition: Option<String>,
        #[arg(long, help = "文件/目录路径")]
        path: Option<String>,
        #[arg(long, help = "进程 PID")]
        pid: Option<u32>,
        #[arg(long, help = "监听端口")]
        port: Option<u16>,
        #[arg(long, help = "启动或克隆命令（自动脱敏）")]
        command: Option<String>,
        #[arg(long, help = "Docker 容器 ID 或名称")]
        container_id: Option<String>,
        #[arg(long, default_value = "", help = "资源用途说明")]
        purpose: String,
    },
    #[command(about = "安全分级回收会话临时资源（默认 dry-run 预览）")]
    Reclaim {
        #[arg(help = "会话 ID")]
        session_id: String,
        #[arg(long, default_value_t = false, help = "真实执行清理/停服/写备忘笔记（默认仅 dry-run 预览）")]
        apply: bool,
        #[arg(long, help = "可复用环境备忘笔记目录（默认 ~/new/note/）")]
        note_dir: Option<PathBuf>,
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
        #[arg(long, default_value_t = false, help = "附加执行 kernel_event_log 规范流与 audit_events 投影表多重集 SHA-256 只读对账")]
        reconcile_projection: bool,
        #[arg(long, default_value_t = 0, help = "投影对账样本上限（0 为全量对账，与 --reconcile-projection 联用）")]
        projection_limit: usize,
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
    #[command(name = "siem-export", about = "导出 siem_outbox 为 JSONL/OTLP-JSON 或推送 webhook")]
    SiemExport {
        #[arg(long, default_value = "jsonl", help = "格式: jsonl | otlp-json")] format: String,
        #[arg(long, help = "写入指定文件路径")] output: Option<String>,
        #[arg(long, help = "推送至 HTTP/HTTPS webhook URL")] webhook_url: Option<String>,
        #[arg(long, default_value_t = 0, help = "记录上限（0=全量）")] limit: usize,
        #[arg(long, default_value_t = 15, help = "webhook 超时秒数")] timeout_secs: u64,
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
    #[command(name = "anti-entropy", about = "抗熵增 6 维元数据健康评估与确定性自纠错闭环（绝不删除磁盘文件）")]
    AntiEntropy {
        #[arg(long, default_value_t = false, help = "执行确定性修复（配合 --dry-run 仅预览）")]
        repair: bool,
        #[arg(long, default_value_t = false, help = "仅预览预计修复动作，零写入")]
        dry_run: bool,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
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
    #[command(about = "列出 7 大黄金路演演示剧目")]
    List,
    #[command(about = "用真实宿主机引擎执行指定路演剧目 (scene-1 ~ scene-7)")]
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
#[derive(Subcommand)]
pub(crate) enum PlatformCommands {
    #[command(about = "显示当前平台探针名称与 OS")]
    Info,
    #[command(about = "用当前平台探针枚举监听端口")]
    Ports,
    #[command(about = "用当前平台探针枚举自动化服务/计划任务")]
    Services,
}
#[derive(Subcommand)]
pub(crate) enum McpCatalogCommands {
    #[command(about = "扫描宿主机客户端 (Hermes/AGY/Claude/Cursor) MCP 配置并脱敏入库")]
    Scan,
    #[command(about = "列出已入库的 MCP Server 目录")]
    List,
    #[command(about = "按任务意图检索匹配 MCP")]
    Route {
        #[arg(help = "查询关键词或意图")]
        query: String,
        #[arg(short, long, default_value_t = 5)]
        limit: usize,
    },
}

pub(crate) use crate::cli_fact_subcommands::*;
pub(crate) use crate::cli_subcommands::*;
