use clap::Subcommand;

#[derive(Subcommand, Debug)]
pub(crate) enum EmpCommands {
    #[command(about = "注册新数字员工并签发不可变 DEID / Ed25519 公钥 / UID")]
    Init {
        #[arg(long, help = "租户标识（如 acme）")]
        tenant: String,
        #[arg(long, help = "岗位族（如 pg-dba）")]
        role_family: String,
        #[arg(long, help = "可选序列号（省略则自动递增补零）")]
        seq: Option<String>,
        #[arg(long, help = "可选工牌显示名（如 EMP-PG-001）")]
        badge: Option<String>,
        #[arg(long, help = "数字员工中文/英文展示名")]
        name: String,
        #[arg(long, help = "责任人/直属主管")]
        owner: Option<String>,
        #[arg(long, help = "初始绑定的 FDE 岗位 ID")]
        role_id: Option<String>,
        #[arg(long, help = "初始绑定的大脑/模型引用（如 claude:sonnet-4）")]
        brain_ref: Option<String>,
        #[arg(long, help = "自主分级标签（默认 L2_SUPERVISED）")]
        autonomy_tier: Option<String>,
        #[arg(long = "legacy-alias", help = "绑定历史 agent_id 别名（可重复）")]
        legacy_aliases: Vec<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出已登记数字员工及当前生命周期/岗位/大脑")]
    List {
        #[arg(long, help = "按租户过滤")]
        tenant: Option<String>,
        #[arg(long, help = "按生命周期过滤: probation | active | pip_restricted | retired")]
        lifecycle: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看单个数字员工完整档案、轮岗历史与换脑时间轴")]
    Show {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "换脑不断账：切换大脑/模型引用并保持 DEID 恒定")]
    BindBrain {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "目标大脑引用（如 gemini:pro-2.5）")]
        brain_ref: String,
        #[arg(long, help = "变更原因")]
        reason: Option<String>,
        #[arg(long, help = "操作人")]
        actor: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "岗位聘用与轮岗（默认要求 FDE role_promoted 考卷通过）")]
    SwitchRole {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "目标岗位 ID")]
        role_id: String,
        #[arg(long, help = "轮岗原因")]
        reason: Option<String>,
        #[arg(long, help = "操作人")]
        actor: Option<String>,
        #[arg(long, default_value_t = false, help = "允许预演尚未 role_promoted 的岗位")]
        allow_unpromoted: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "执行严格生命周期 FSM 状态流转（probation/active/pip_restricted/retired）")]
    Lifecycle {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "目标状态: probation | active | pip_restricted | retired")]
        to: String,
        #[arg(long, help = "流转原因")]
        reason: Option<String>,
        #[arg(long, help = "操作人")]
        actor: Option<String>,
        #[arg(long, help = "审批工单号")]
        ticket: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "绑定历史 agent_id 别名以实现既有账本无损归因")]
    BindAlias {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "待绑定的历史 agent_id")]
        alias: String,
        #[arg(long, help = "操作人")]
        actor: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "为数字员工设置 OKR 契约（TOML/JSON 文件，强制要求反指标护栏）")]
    OkrSet {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "OKR 契约文件路径（.toml 或 .json）")]
        file: String,
        #[arg(long, help = "操作人/签发人")]
        actor: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "为人工里程碑 KR 提交签字 Check-in 进度")]
    OkrCheckin {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "KeyResult ID")]
        kr: String,
        #[arg(long, help = "当前进度数值")]
        value: f64,
        #[arg(long, help = "可选周期标识（如 2026-Q4）")]
        period: Option<String>,
        #[arg(long, help = "备注说明")]
        note: Option<String>,
        #[arg(long, help = "关联证据引用")]
        evidence_ref: Option<String>,
        #[arg(long, help = "签字人")]
        signed_by: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "零 Token 计算数字员工五维 KPI 与可选 OKR 评估")]
    Kpi {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "起始 RFC3339 时间戳")]
        since: Option<String>,
        #[arg(long, help = "结束 RFC3339 时间戳")]
        until: Option<String>,
        #[arg(long, help = "可选周期标识（评估对应 OKR 契约）")]
        period: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "生成零 Token 证据优先工作日报/周报（支持快照、增量对比与外部大脑叙事 Prompt）")]
    Report {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value = "daily", help = "报告周期: daily | weekly")]
        cadence: String,
        #[arg(long, help = "起始 RFC3339 时间戳")]
        since: Option<String>,
        #[arg(long, help = "结束 RFC3339 时间戳")]
        until: Option<String>,
        #[arg(long, default_value = "markdown", help = "导出格式: json | markdown | html")]
        format: String,
        #[arg(long, help = "可选输出文件路径")]
        out: Option<String>,
        #[arg(long, default_value_t = false, help = "附带供外部大脑润色的叙事 Prompt 模板")]
        narrative: bool,
        #[arg(long, default_value_t = false, help = "跳过写入 de_report_snapshot 历史快照")]
        no_save: bool,
    },
    #[command(about = "查看数字员工分级风险雷达（红线拦截/死循环/人工接管/知识盲区）")]
    Risks {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "起始 RFC3339 时间戳")]
        since: Option<String>,
        #[arg(long, help = "结束 RFC3339 时间戳")]
        until: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "团队级数字员工汇总、安全优先排行榜与跨大脑 A/B 对比")]
    Fleet {
        #[arg(long, help = "按租户过滤")]
        tenant: Option<String>,
        #[arg(long, help = "按岗位族过滤")]
        role_family: Option<String>,
        #[arg(long, help = "按生命周期过滤: probation | active | pip_restricted | retired")]
        lifecycle: Option<String>,
        #[arg(long, help = "起始 RFC3339 时间戳")]
        since: Option<String>,
        #[arg(long, help = "结束 RFC3339 时间戳")]
        until: Option<String>,
        #[arg(long, help = "可选 OKR 周期标识")]
        period: Option<String>,
        #[arg(long, default_value_t = false, help = "包含已 retired 员工")]
        include_retired: bool,
        #[arg(long, default_value = "markdown", help = "导出格式: json | markdown | html")]
        format: String,
        #[arg(long, help = "可选输出文件路径")]
        out: Option<String>,
    },
    #[command(about = "将数字员工治理建议提交至 HITL 人工审批队列（不自动改状态）")]
    HitlPropose {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "可选 OKR 周期标识")]
        period: Option<String>,
        #[arg(long, help = "起始 RFC3339 时间戳")]
        since: Option<String>,
        #[arg(long, help = "结束 RFC3339 时间戳")]
        until: Option<String>,
        #[arg(long, default_value = "cli-operator", help = "提案发起人")]
        requested_by: String,
        #[arg(long, default_value_t = 86400, help = "审批单 TTL（秒）")]
        ttl_secs: i64,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "幂等错峰定时报告清扫（默认 dry-run，显式 --apply 落盘）")]
    Sweep {
        #[arg(long, default_value = "daily", help = "报告周期: daily | weekly")]
        cadence: String,
        #[arg(long, help = "按租户过滤")]
        tenant: Option<String>,
        #[arg(long, help = "覆盖最小去重间隔（小时）")]
        min_interval_hours: Option<i64>,
        #[arg(long, default_value_t = 10, help = "单批最大生成数量（削峰错峰）")]
        max_per_sweep: usize,
        #[arg(long, default_value_t = false, help = "实际生成并落盘快照")]
        apply: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}
