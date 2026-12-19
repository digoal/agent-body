use clap::Args;

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryConflictsArgs {
    #[arg(short, long, help = "可选按 ID/正文/冲突原因关键词过滤")]
    pub query: Option<String>,

    #[arg(short, long, default_value_t = 50, help = "返回条数上限")]
    pub limit: usize,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub(crate) struct MemoryOverrideArgs {
    #[arg(long, help = "keep_existing 模式：选定胜出的权威记忆 ID")]
    pub keep: Option<String>,

    #[arg(long, help = "配合 --keep 显式指定被覆盖淘汰的记忆 ID（可重复传入，缺省自动收集冲突对端）")]
    pub retire: Vec<String>,

    #[arg(long, alias = "supersedes", help = "replace_with_new 模式：被新权威记忆覆盖的旧/矛盾记忆 ID（可重复传入）")]
    pub supersede: Vec<String>,

    #[arg(long, help = "replace_with_new 模式：新权威记忆正文内容")]
    pub content: Option<String>,

    #[arg(short = 't', long = "type", help = "新权威记忆类型 (decision/task/experience/preference/fact/note)")]
    pub r#type: Option<String>,

    #[arg(short, long, help = "新权威记忆一句话摘要")]
    pub summary: Option<String>,

    #[arg(long, help = "新权威记忆标签（可重复传入）")]
    pub tag: Vec<String>,

    #[arg(long, help = "覆盖仲裁依据的证据引用（可重复传入）")]
    pub evidence: Vec<String>,

    #[arg(long, help = "可选 CAS 期望版本号")]
    pub expected_version: Option<u32>,

    #[arg(long, help = "权威记忆可信等级 (medium/high，默认 high)")]
    pub trust_level: Option<String>,

    #[arg(long, help = "覆盖原因说明")]
    pub reason: Option<String>,

    #[arg(long, help = "可选过期时间 (RFC3339)")]
    pub expires_at: Option<String>,

    #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
    pub json: bool,
}
