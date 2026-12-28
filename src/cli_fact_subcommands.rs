use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum FactCommands {
    #[command(about = "查询宿主机客观事实图谱与已录入手工事实")]
    Query {
        #[arg(help = "查询意图或关键词 (如 'demo-eval', '8080', 'all')")]
        query: String,
        #[arg(short, long, default_value = "auto", help = "事实类型 (capability, port, automation, impact, repo, doc, all, auto)")]
        fact_type: String,
    },
    #[command(about = "事实层面元数据手工录入与维护 (asset/segment/node/edge)")]
    Manual {
        #[command(subcommand)]
        action: Box<FactManualCommands>,
    },
}

#[derive(Subcommand)]
pub(crate) enum FactManualCommands {
    #[command(about = "手工录入或合并资产元数据 (assets)")]
    Asset {
        #[arg(short, long, help = "资产绝对路径或逻辑路径")]
        path: String,
        #[arg(short = 't', long = "asset-type", alias = "type", help = "资产类型 (directory/project/script/document/dataset/config/media/other)")]
        asset_type: Option<String>,
        #[arg(short, long, help = "归属主体")]
        owner: Option<String>,
        #[arg(short, long, help = "安全分级 (public/internal/confidential/secret)")]
        security_level: Option<String>,
        #[arg(long, help = "扫描层级 (deep/shallow/restricted)")]
        scan_tier: Option<String>,
        #[arg(long, help = "资产状态 (active/archived/missing)")]
        status: Option<String>,
        #[arg(short, long = "desc", alias = "description", help = "描述文本")]
        description: Option<String>,
        #[arg(short, long, help = "用途/使用方式说明")]
        usage: Option<String>,
        #[arg(long, help = "逗号分隔标签")]
        tags: Option<String>,
        #[arg(long, default_value = "{}", help = "结构化键值 JSON 对象")]
        desc_kv: String,
        #[arg(long, default_value_t = false, help = "关闭合并模式，覆盖既有字段")]
        no_merge: bool,
        #[arg(long, help = "协作锁防脑裂递增令牌")]
        fencing_token: Option<u64>,
        #[arg(long, help = "调用方 Agent 身份")]
        holder_agent: Option<String>,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "手工录入或更新内容/多模态语义切片 (asset_segments)")]
    Segment {
        #[arg(short, long, help = "所属资产路径")]
        path: String,
        #[arg(long, help = "切片序号 (>=0，缺省自动递增)")]
        segment_index: Option<i64>,
        #[arg(long, help = "切片类型 (如 image_text/media_tag/paragraph/symbol)")]
        segment_kind: Option<String>,
        #[arg(long, default_value = "document", help = "模态 (text/code/document/image/audio/video/table/other)")]
        modality: String,
        #[arg(long, help = "切片标题")]
        title: Option<String>,
        #[arg(long, help = "定位锚点 (如 page:2 / 00:01:10-00:01:45)")]
        locator: Option<String>,
        #[arg(short, long, help = "语义摘要")]
        summary: String,
        #[arg(long = "content", alias = "content-text", help = "正文摘录（缺省取 summary）")]
        content_text: Option<String>,
        #[arg(long, help = "逗号分隔实体/标签")]
        tags: Option<String>,
        #[arg(long, default_value_t = false, help = "父资产不存在时不自动补建宿主记录")]
        no_ensure_asset: bool,
        #[arg(long, help = "协作锁防脑裂递增令牌")]
        fencing_token: Option<u64>,
        #[arg(long, help = "调用方 Agent 身份")]
        holder_agent: Option<String>,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(name = "segment-delete", about = "手工删除内容/多模态语义切片")]
    SegmentDelete {
        #[arg(short, long, help = "所属资产路径")]
        path: String,
        #[arg(long, help = "精确切片 ID")]
        segment_id: Option<String>,
        #[arg(long, help = "切片序号")]
        segment_index: Option<i64>,
        #[arg(long, default_value_t = false, help = "删除该路径全部切片")]
        all: bool,
        #[arg(long, default_value_t = false, help = "配合 --all 仅删除 MANUAL 切片")]
        manual_only: bool,
        #[arg(long, help = "协作锁防脑裂递增令牌")]
        fencing_token: Option<u64>,
        #[arg(long, help = "调用方 Agent 身份")]
        holder_agent: Option<String>,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "手工录入或合并事实图谱节点 (fact_nodes)")]
    Node {
        #[arg(long, help = "节点 ID（缺省自动生成 manual:<type>:<uuid>）")]
        id: Option<String>,
        #[arg(long, help = "节点类型 (project/tool/port/service/cron/file/authoritative_site/section/domain_term/knowhow)")]
        node_type: String,
        #[arg(long, help = "节点短名（缺省取 label）")]
        name: Option<String>,
        #[arg(long, help = "节点显示标签")]
        label: String,
        #[arg(long, help = "节点摘要（存入 properties.summary）")]
        summary: Option<String>,
        #[arg(long, default_value = "{}", help = "附加属性 JSON 对象")]
        properties: String,
        #[arg(long, default_value_t = false, help = "关闭合并模式，覆盖既有属性")]
        no_merge: bool,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(name = "node-delete", about = "手工删除事实图谱节点（级联清理边）")]
    NodeDelete {
        #[arg(long, help = "目标节点 ID")]
        id: String,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "列出/过滤事实图谱节点")]
    Nodes {
        #[arg(long, help = "按节点类型过滤")]
        node_type: Option<String>,
        #[arg(short, long, help = "关键词过滤 (id/name/label/summary)")]
        query: Option<String>,
        #[arg(long, default_value_t = false, help = "仅显示手工录入节点")]
        manual_only: bool,
        #[arg(short, long, default_value_t = 50, help = "返回上限")]
        limit: usize,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "手工录入或更新事实图谱关系边 (fact_edges)")]
    Edge {
        #[arg(long, help = "源节点 ID")]
        source_id: String,
        #[arg(long, help = "目标节点 ID")]
        target_id: String,
        #[arg(long, help = "关系类型")]
        relation: String,
        #[arg(long, help = "边权重 (0.0, 1.0]")]
        weight: Option<f32>,
        #[arg(long, help = "置信度 (0.0, 1.0]")]
        confidence: Option<f32>,
        #[arg(long, help = "证据等级（DQ6 合法值，默认 L1_EXPLICIT）")]
        evidence_tier: Option<String>,
        #[arg(long, help = "方向语义（可选）")]
        direction_kind: Option<String>,
        #[arg(long, default_value = "{}", help = "附加属性 JSON 对象")]
        properties: String,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(name = "edge-delete", about = "手工删除单条事实图谱关系边")]
    EdgeDelete {
        #[arg(long, help = "源节点 ID")]
        source_id: String,
        #[arg(long, help = "目标节点 ID")]
        target_id: String,
        #[arg(long, help = "关系类型")]
        relation: String,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(
        name = "edge-feedback",
        about = "提交事实图谱关系边的认识论反馈（Beta 后验更新、非对称证伪与干预验证晋升）"
    )]
    EdgeFeedback {
        #[arg(long, help = "源节点 ID")]
        source_id: String,
        #[arg(long, help = "目标节点 ID")]
        target_id: String,
        #[arg(long, help = "关系类型")]
        relation: String,
        #[arg(
            long,
            help = "证据结果: confirmed | refuted | interventional_verified"
        )]
        outcome: String,
        #[arg(long, help = "可选证据权重 (0.0, 5.0]，默认 1.0")]
        evidence_weight: Option<f64>,
        #[arg(long, help = "可选干预前状态快照（自动脱敏）")]
        pre_state: Option<String>,
        #[arg(long, help = "可选干预动作描述（自动脱敏）")]
        intervention: Option<String>,
        #[arg(long, help = "可选干预后状态快照（自动脱敏）")]
        post_state: Option<String>,
        #[arg(long, help = "可选备注说明（自动脱敏）")]
        note: Option<String>,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
    #[command(about = "列出/过滤事实图谱关系边")]
    Edges {
        #[arg(long, help = "按关联节点 ID 过滤（源或目标）")]
        node_id: Option<String>,
        #[arg(long, help = "按源节点 ID 过滤")]
        source_id: Option<String>,
        #[arg(long, help = "按目标节点 ID 过滤")]
        target_id: Option<String>,
        #[arg(long, help = "按关系类型过滤")]
        relation: Option<String>,
        #[arg(long, default_value_t = false, help = "仅显示手工录入边")]
        manual_only: bool,
        #[arg(short, long, default_value_t = 50, help = "返回上限")]
        limit: usize,
        #[arg(long, default_value_t = false, help = "输出结构化 JSON")]
        json: bool,
    },
}
