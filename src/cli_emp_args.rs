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
        #[arg(long, help = "周度信心指数（0.0~1.0）")]
        confidence: Option<f64>,
        #[arg(long, help = "卡点分类（knowledge_gap|tool_missing|upstream_blocked|brain_limitation）")]
        blocker: Option<String>,
        #[arg(long, help = "下一步结果导向动作")]
        next_action: Option<String>,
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
        #[arg(long, default_value = "daily", help = "报告周期: daily | weekly | monthly")]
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
        #[arg(long, default_value = "daily", help = "报告周期: daily | weekly | monthly")]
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
    #[command(about = "记录一条影子实习期（Shadow Mode）提案与人工处置对账记录（RFC 33）")]
    ShadowRecord {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "业务工单或案例编号")]
        case_ref: String,
        #[arg(long, help = "数字员工建议动作")]
        proposed: String,
        #[arg(long, help = "数字员工建议步骤（逗号分隔）")]
        proposed_steps: Option<String>,
        #[arg(long, help = "人类专家实际处置动作")]
        human: Option<String>,
        #[arg(long, help = "人类专家实际步骤（逗号分隔）")]
        human_steps: Option<String>,
        #[arg(long, default_value_t = false, help = "是否触发策略越权红线")]
        policy_breach: bool,
        #[arg(long, help = "复核人标识")]
        reviewer: Option<String>,
        #[arg(long, help = "备注")]
        notes: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看数字员工影子实习期就绪度摘要与阻塞项（RFC 33）")]
    ShadowStatus {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "最小已对账样本门槛（默认 5）")]
        min_samples: Option<usize>,
        #[arg(long, help = "最小人机一致率门槛（默认 0.85）")]
        min_agreement: Option<f64>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "执行影子实习期 Fail-Closed 受控转正为 active（RFC 33）")]
    ShadowGraduate {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "审批人标识")]
        actor: Option<String>,
        #[arg(long, help = "审批工单号")]
        ticket: Option<String>,
        #[arg(long, help = "最小已对账样本门槛（默认 5）")]
        min_samples: Option<usize>,
        #[arg(long, help = "最小人机一致率门槛（默认 0.85）")]
        min_agreement: Option<f64>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "为数字员工签发与当前岗位/pack_sha256 强绑定的限时自治租约（RFC 33 M2）")]
    LeaseGrant {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "租约等级: L0_OBSERVE | L1_AUTONOMIC | L2_SUPERVISED")]
        tier: String,
        #[arg(long, default_value_t = 86400, help = "TTL 秒数（自动钳制 60..=2592000）")]
        ttl_secs: i64,
        #[arg(long, help = "作用域备注")]
        scope_note: Option<String>,
        #[arg(long, help = "签发人标识")]
        granted_by: Option<String>,
        #[arg(long, help = "审批工单号")]
        ticket: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "撤销数字员工的自治租约（RFC 33 M2）")]
    LeaseRevoke {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "指定 lease_id；缺省则撤销最新有效租约")]
        lease_id: Option<String>,
        #[arg(long, help = "撤销原因")]
        reason: Option<String>,
        #[arg(long, help = "操作人标识")]
        actor: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看数字员工当前生效自治等级与租约列表（RFC 33 M2）")]
    LeaseStatus {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "递归上卷数字员工委托子树 KPI 与风险信号（RFC 33 M2）")]
    DelegationRollup {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "起始 RFC3339 时间戳")]
        since: Option<String>,
        #[arg(long, help = "结束 RFC3339 时间戳")]
        until: Option<String>,
        #[arg(long, default_value_t = 8, help = "最大递归深度（1..=16）")]
        max_depth: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "开启数字员工绩效考评周期并冻结客观证据底座（RFC 34）")]
    ReviewStart {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "考评周期标识（如 2026-12 或 2026-Q4）")]
        period: String,
        #[arg(long, default_value = "monthly", help = "周期类型: monthly | quarterly | probation_end")]
        cycle_kind: String,
        #[arg(long, help = "邀请的横评评委（可重复）")]
        peer: Vec<String>,
        #[arg(long, help = "发起人")]
        opened_by: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "提交证据锚定自评（RFC 34）")]
    ReviewSelf {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "考评周期标识")]
        period: String,
        #[arg(long, help = "自评建议等级: S | A | B | C | D")]
        grade: String,
        #[arg(long, help = "核心结果声明")]
        claim: String,
        #[arg(long = "evidence", help = "关联证据 ID（receipt_id 或 kr_id，可重复）")]
        evidence: Vec<String>,
        #[arg(long, default_value = "", help = "未达标根因 RCA")]
        rca: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "提交交互门控盲评横评（RFC 34）")]
    ReviewPeer {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "考评周期标识")]
        period: String,
        #[arg(long, help = "评委标识（禁止等于被评员工自身）")]
        reviewer: String,
        #[arg(long, help = "合作案例编号（必选）")]
        case_ref: String,
        #[arg(long, default_value_t = 4.0)]
        accuracy: f64,
        #[arg(long, default_value_t = 4.0)]
        sla: f64,
        #[arg(long, default_value_t = 4.0)]
        handoff: f64,
        #[arg(long, default_value_t = 4.0)]
        safety: f64,
        #[arg(long, default_value = "")]
        strengths: String,
        #[arg(long, default_value = "")]
        improvements: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "主管综合评议、三方校准与定级（RFC 34）")]
    ReviewManager {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "考评周期标识")]
        period: String,
        #[arg(long, help = "主管标识")]
        manager: String,
        #[arg(long, help = "最终定级: S | A | B | C | D")]
        grade: String,
        #[arg(long, help = "主管评议打分 (0..100)")]
        score: Option<f64>,
        #[arg(long, default_value = "")]
        rationale: String,
        #[arg(long, default_value_t = false, help = "锁定周期并触发治理提案")]
        finalize: bool,
        #[arg(long, default_value_t = false, help = "同步写入 HITL 审批队列")]
        hitl: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看数字员工考评记录（支持盲评视角 viewer=employee|peer|manager）")]
    ReviewList {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long)]
        period: Option<String>,
        #[arg(long, default_value = "manager")]
        viewer: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看团队绝对结果校准分布汇总（无强行 271，RFC 34）")]
    Calibration {
        #[arg(long)]
        period: Option<String>,
        #[arg(long, help = "可选企业绩效校准模板: alibaba_375 | bytedance_8tier | huawei_ab_standard")]
        rubric: Option<String>,
        #[arg(long, help = "可选自定义 TOML 绩效校准模板路径")]
        rubric_file: Option<String>,
        #[arg(long, help = "可选渲染 IM 推送卡片: feishu | dingtalk (密钥仅读环境变量 AGENT_BODY_IM_WEBHOOK_SECRET)")]
        im_card: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "生成数字员工 A2A-Lite agent_card.v1 能力名片（严格脱敏）")]
    Card {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "派发数字员工值班任务（校验租约 + 申请 task_claim fencing_token）")]
    ShiftDispatch {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "任务 ID")]
        task_id: String,
        #[arg(long, help = "关联工单号")]
        ticket: Option<String>,
        #[arg(long, default_value = "", help = "任务摘要")]
        summary: String,
        #[arg(long, help = "claim TTL（秒）")]
        ttl_secs: Option<u64>,
        #[arg(long, help = "可选委托下游 agent/DEID")]
        delegate_to: Option<String>,
        #[arg(long = "allow-tool", help = "委托允许的工具（可重复）")]
        allowed_tools: Vec<String>,
        #[arg(long = "allow-path", help = "委托允许的路径（可重复）")]
        allowed_paths: Vec<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "完成数字员工值班任务（校验 fencing_token + 生成并验签 work_receipt）")]
    ShiftComplete {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "任务 ID")]
        task_id: String,
        #[arg(long, help = "派发时返回的 fencing_token")]
        fencing_token: u64,
        #[arg(long, help = "关联会话 ID")]
        session_id: Option<String>,
        #[arg(long, help = "关联工单号")]
        ticket: Option<String>,
        #[arg(long = "file", help = "修改的文件路径（可重复）")]
        files: Vec<String>,
        #[arg(long, help = "可选关联委托契约 ID")]
        contract_id: Option<String>,
        #[arg(long, default_value = "", help = "完工摘要")]
        summary: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "CEO 经营经济账、战略目标汇总与风险敞口摘要（RFC 40）")]
    ExecSummary {
        #[arg(long, default_value = "7d", help = "统计窗口（如 24h / 7d / 30d）")]
        window: String,
        #[arg(long, default_value_t = 65.0, help = "估算人力时薪（USD）")]
        hour_rate: f64,
        #[arg(long, default_value_t = 35.0, help = "估算单票节省人时（分钟）")]
        mins_per_ticket: f64,
        #[arg(long, default_value_t = 6.0, help = "估算百万 Token 单价（USD）")]
        usd_per_1m_tokens: f64,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "HR 5 阶段人才漏斗、转正阻断、PIP 与校准报告（RFC 40）")]
    HrFunnel {
        #[arg(long, default_value = "7d", help = "统计窗口（如 24h / 7d / 30d）")]
        window: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "为数字员工发起结构化 PIP 辅导整改计划（RFC 40）")]
    PipStart {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "PIP 负责人")]
        owner: String,
        #[arg(long, help = "发起原因")]
        reason: String,
        #[arg(long, default_value_t = 75.0, help = "目标最低 KPI")]
        target_kpi: f64,
        #[arg(long, default_value_t = true, help = "是否要求零红线违约")]
        require_zero_redlines: bool,
        #[arg(long, default_value_t = 3, help = "目标最低关单数")]
        min_tickets: usize,
        #[arg(long, default_value_t = 0, help = "要求改进的承诺履约数")]
        min_followup_improved: usize,
        #[arg(long, default_value_t = 14, help = "整改周期（天）")]
        due_days: u32,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "查看数字员工当前 PIP 达标验真状态与历史记录（RFC 40）")]
    PipStatus {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value = "14d", help = "评估窗口")]
        window: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "结案数字员工 PIP 整改计划（RFC 40）")]
    PipClose {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, help = "PIP 计划 ID")]
        pip_id: String,
        #[arg(long, help = "结案结果: passed | extended | retired")]
        outcome: String,
        #[arg(long, default_value = "", help = "结案备注")]
        note: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "拉取数字员工证据化自省包与承诺履约验证（RFC 40）")]
    SelfRetro {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value = "7d", help = "统计窗口（如 24h / 7d / 30d）")]
        window: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "提交证据锚定的数字员工自我复盘与下班承诺（RFC 40）")]
    RetroCommit {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value = "7d", help = "统计窗口")]
        window: String,
        #[arg(long = "well", help = "做得好的点（可重复）")]
        well: Vec<String>,
        #[arg(long = "wrong", help = "待改进问题（可重复）")]
        wrong: Vec<String>,
        #[arg(long = "evidence-ref", help = "锚定的真实 evidence_id/event_id（可重复）")]
        evidence_refs: Vec<String>,
        #[arg(long = "root-cause", help = "根因分析（可重复）")]
        root_causes: Vec<String>,
        #[arg(long = "commit", help = "下班承诺，格式 category:rule（最多 3 条）")]
        commits: Vec<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出数字员工历史自我复盘记录（RFC 40）")]
    RetroList {
        #[arg(help = "DEID / UID / 工牌 / 历史别名")]
        id: String,
        #[arg(long, default_value_t = 10, help = "返回条数上限")]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}
