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
