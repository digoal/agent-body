use clap::Args;

#[derive(Args)]
pub(crate) struct ReceiptArgs {
    #[arg(long, help = "生成回执对应的 session_id")]
    pub session_id: Option<String>,
    #[arg(long, help = "可选关联工单号 (如 JIRA-101)")]
    pub ticket_ref: Option<String>,
    #[arg(long, help = "可选绑定 agent_id")]
    pub agent_id: Option<String>,
    #[arg(long = "file", help = "需计算 SHA-256 的变更文件路径（可多次传入，绝不落盘正文）")]
    pub files: Vec<String>,
    #[arg(long, help = "离线校验指定 receipt_id 的 SHA-256 与哈希链完整性")]
    pub verify: Option<String>,
    #[arg(long = "verify-file", help = "脱离数据库离线校验导出的工单回执 JSON 文件的 SHA-256 完整性")]
    pub verify_file: Option<std::path::PathBuf>,
    #[arg(long, default_value_t = false, help = "列出最近工单回执")]
    pub list: bool,
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}

#[derive(Args)]
pub(crate) struct IdempotencyListArgs {
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
    #[arg(long, default_value_t = false)]
    pub json: bool,
}
