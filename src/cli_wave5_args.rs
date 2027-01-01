use clap::Args;

#[derive(Args)]
pub(crate) struct ApprovalRequestArgs {
    #[arg(long, help = "需人工审批的动作名")]
    pub action: String,
    #[arg(long, help = "动作目标（可选）")]
    pub target: Option<String>,
    #[arg(long, default_value = "cli-agent", help = "发起申请的 agent_id")]
    pub requested_by: String,
    #[arg(long, default_value = "", help = "申请原因说明")]
    pub reason: String,
    #[arg(long, help = "可选绑定的 64 位 SHA-256 载荷摘要")]
    pub payload_sha256: Option<String>,
    #[arg(long, default_value_t = 300, help = "审批请求有效期（秒）")]
    pub ttl_secs: i64,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct ApprovalPendingArgs {
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct ApprovalDecideArgs {
    #[arg(long, help = "审批请求 ID (apr-*)")]
    pub request_id: String,
    #[arg(long, help = "裁决结果: approved | rejected | revoked")]
    pub decision: String,
    #[arg(long, help = "裁决人标识（必填，不可冒充 Agent 自签）")]
    pub decided_by: String,
    #[arg(long, help = "可选裁决备注")]
    pub note: Option<String>,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct ApprovalDispatchArgs {
    #[arg(long, help = "待派发的审批请求 ID (apr-*)")]
    pub approval_id: String,
    #[arg(long, help = "目标 IM 渠道: feishu | dingtalk | slack")]
    pub channel: String,
    #[arg(long, help = "可选覆盖 webhook URL（必须为 http/https 且无 CRLF）")]
    pub webhook_url: Option<String>,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct SagaListArgs {
    #[arg(long, help = "按 session_id 过滤（可选）")]
    pub session_id: Option<String>,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct SagaCompensateArgs {
    #[arg(long, help = "目标 saga_id")]
    pub saga_id: String,
    #[arg(long, default_value = "cli", help = "执行补偿的客户端标识")]
    pub client: String,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct TaskRenewArgs {
    #[arg(help = "目标 task_id")]
    pub task_id: String,
    #[arg(long, help = "当前持有者 agent_id")]
    pub agent_id: String,
    #[arg(long, default_value_t = 1, help = "精确匹配当前 fencing_token")]
    pub fencing_token: u64,
    #[arg(long, default_value_t = 300, help = "续租 TTL（秒）")]
    pub ttl_secs: u64,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct TaskDelegateArgs {
    #[arg(long, help = "父任务委托契约 ID（可选，链式收窄）")]
    pub parent_contract_id: Option<String>,
    #[arg(long, help = "父 Agent ID")]
    pub parent_agent: String,
    #[arg(long, help = "子 Agent ID")]
    pub child_agent: String,
    #[arg(long = "tool", help = "允许的工具列表（可重复传入）")]
    pub allowed_tools: Vec<String>,
    #[arg(long = "path", help = "允许的路径前缀（可重复传入）")]
    pub allowed_paths: Vec<String>,
    #[arg(long, default_value = "", help = "验收标准")]
    pub acceptance_criteria: String,
    #[arg(long, default_value_t = 300, help = "委托契约 TTL（秒）")]
    pub ttl_secs: u64,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct ChangeWindowStatusArgs {
    #[arg(long = "window", help = "额外评估的冻结窗口规则（未传则读取配置）")]
    pub windows: Vec<String>,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct IssueCandidatesArgs {
    #[arg(long, default_value = "14d")]
    pub window: String,
    #[arg(long, help = "窗口天数别名（如 --days 14 等价于 --window 14d）")]
    pub days: Option<u32>,
    #[arg(long, default_value_t = 3)]
    pub min_count: usize,
    #[arg(long, default_value = "l1", help = "外发隐私分级: l0 | l1 | l2")]
    pub tier: String,
    #[arg(long, help = "按分类过滤（8 类规范名或 legacy 别名 dx_friction/capability_gap）")]
    pub category: Option<String>,
    #[arg(long, default_value = "digoal/agent-body")]
    pub repo: String,
    #[arg(long, default_value_t = false, help = "包含本地冷却期/已静默候选")]
    pub include_reported: bool,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct IssueDraftArgs {
    #[arg(long, help = "指定指纹（如 ab-fp:1234567890ab）；省略时取最高优先级候选")]
    pub fingerprint: Option<String>,
    #[arg(long, default_value = "14d")]
    pub window: String,
    #[arg(long, default_value_t = 1)]
    pub min_count: usize,
    #[arg(long, default_value = "digoal/agent-body")]
    pub repo: String,
    #[arg(long, help = "可选落盘 Markdown 路径")]
    pub out: Option<std::path::PathBuf>,
    #[arg(long, default_value_t = false, help = "附带 <=2KiB 隔离式 LLM 润色输入包")]
    pub llm_bundle: bool,
    #[arg(long, default_value_t = false, help = "包含已提报或已静默候选")]
    pub include_reported: bool,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct IssueMarkArgs {
    #[arg(long, help = "目标跨机指纹（ab-fp:<12hex>）")]
    pub fingerprint: String,
    #[arg(long, help = "状态: reported | commented_plus_one | muted | reset")]
    pub status: String,
    #[arg(long, help = "关联 GitHub Issue 编号（可选）")]
    pub issue_number: Option<u64>,
    #[arg(long, help = "关联 GitHub Issue URL（可选，仅限 https://）")]
    pub issue_url: Option<String>,
    #[arg(long, default_value = "", help = "备注（写入前自动脱敏）")]
    pub note: String,
    #[arg(long, default_value_t = 14, help = "同版本冷却天数（1..365）")]
    pub cooldown_days: i64,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct IssueSubmitArgs {
    #[arg(long, help = "目标跨机指纹（ab-fp:<12hex>）")]
    pub fingerprint: String,
    #[arg(long, default_value = "14d")]
    pub window: String,
    #[arg(long, default_value = "digoal/agent-body")]
    pub repo: String,
    #[arg(long, help = "可选覆盖 Issue 标题")]
    pub title: Option<String>,
    #[arg(long, help = "可选待外发 Markdown 文件（含润色后稿件，将强制二次隐私验毒）")]
    pub body_file: Option<std::path::PathBuf>,
    #[arg(long, default_value_t = false, help = "显式预览模式（默认不传 --confirm 即为 dry-run）")]
    pub dry_run: bool,
    #[arg(long, default_value_t = false, help = "确认执行真实 gh 外发并写入本地冷却账本")]
    pub confirm: bool,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}
