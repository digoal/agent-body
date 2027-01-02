use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum BodyAwakenCommands {
    #[command(about = "查看 DMN 自由能、四级运行模式、Token 热力学账本与外置觉醒驱动状态")]
    Status {
        #[arg(long, default_value_t = 12)]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "触发一次 0-Token 躯体 DMN 自由能脉动与 Tier-0 自主逆熵")]
    Pulse {
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
        dry_run: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "调用经 SHA-256 钉扎的外置 awaken_driver.v1 驱动执行单轮觉醒并回流反反刍核验")]
    Run {
        #[arg(long)]
        driver: Option<String>,
        #[arg(long)]
        impulse_id: Option<String>,
        #[arg(long)]
        max_tokens: Option<u64>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
        dry_run: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "将外部大脑的独白/提案提交至传出副本（Corollary Discharge）门禁结案入库")]
    Settle {
        #[arg(long)]
        impulse_id: String,
        #[arg(long)]
        summary: String,
        #[arg(long = "evidence-ref")]
        evidence_refs: Vec<String>,
        #[arg(long = "resolve-conflict")]
        resolved_conflicts: Vec<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        prediction: Option<String>,
        #[arg(long, default_value_t = 0)]
        tokens_spent: u64,
        #[arg(long)]
        driver_id: Option<String>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, default_missing_value = "true")]
        dry_run: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "浏览 body_consciousness 事件流（脉动 / 点火 / 晨间顿悟 / 结晶 / 反刍隔离）")]
    Stream {
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出并校验外置 awaken_driver.v1 驱动清单与 SHA-256 钉扎状态")]
    Drivers {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}
