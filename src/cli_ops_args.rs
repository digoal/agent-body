use std::path::PathBuf;
use clap::Subcommand;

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
        #[arg(long, default_value_t = false, help = "以 JSON 输出回收结果（默认已为 JSON，保留兼容）")]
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
    #[command(about = "列出 8 大黄金路演演示剧目")]
    List,
    #[command(about = "用真实宿主机引擎执行指定路演剧目 (scene-1 ~ scene-8)")]
    Run {
        #[arg(help = "剧目 ID，如 scene-1")]
        scenario_id: String,
    },
    #[command(about = "核算宿主机实时商业价值 ROI 指标")]
    Roi,
    #[command(about = "输出黑白屏 47 工具对齐自检列表")]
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

