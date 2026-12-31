use clap::Subcommand;

#[derive(Subcommand, Debug)]
pub(crate) enum RoleCommands {
    #[command(about = "生成标准 5 文件 FDE 岗位包脚手架")]
    Init {
        #[arg(help = "目标目录")]
        dir: String,
        #[arg(long, help = "岗位 ID（如 pg-dba-prod）")]
        role: String,
        #[arg(long, help = "岗位中文展示名")]
        name: Option<String>,
        #[arg(long, default_value_t = false, help = "覆盖非空目录")]
        force: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "校验、扫描并入库 5 文件 FDE 岗位包（含 DDL/OpenAPI/护栏图谱编织）")]
    Ingest {
        #[arg(help = "岗位包目录")]
        dir: String,
        #[arg(long, default_value_t = false, help = "仅校验与预演统计，不写入存储")]
        dry_run: bool,
        #[arg(long, default_value_t = false, help = "允许清洗后纳入含可疑注入提示的文本")]
        allow_untrusted_text: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "在隔离临时沙盒内运行 exam.toml 上岗资格考卷")]
    Exam {
        #[arg(help = "岗位包目录")]
        dir: String,
        #[arg(long, default_value = "shadow", help = "考试模式（默认 shadow）")]
        mode: String,
        #[arg(long, help = "输出 JSON 报告路径")]
        out_report: Option<String>,
        #[arg(long, help = "pass^k 稳定性试验次数（1..=10，默认读取 exam.toml 或 1）")]
        trials: Option<usize>,
        #[arg(long, default_value_t = false, help = "将考卷结果写入宿主 fde_role_lifecycle 事件流")]
        record: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "校验考卷指纹并晋升岗位包至当前本体")]
    Promote {
        #[arg(help = "岗位包目录")]
        dir: String,
        #[arg(long, help = "审批工单号")]
        ticket: Option<String>,
        #[arg(long, help = "审批人标识")]
        approver: Option<String>,
        #[arg(long, help = "可选：幂等挂载 guards.toml 到指定 config.toml 的 [gateway].gene_pack_paths")]
        mount_config: Option<String>,
        #[arg(long, default_value_t = false, help = "挂载 config.toml 时同步开启 [gateway].enabled")]
        enable_gateway: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "执行策略耦合五路召回并展示被过滤的过期规约与 attached_policies")]
    Recall {
        #[arg(help = "岗位 ID")]
        role_id: String,
        #[arg(help = "查询问题")]
        query: String,
        #[arg(long, default_value_t = 5)]
        limit: usize,
        #[arg(long, default_value_t = false, help = "包含已被 supersedes 的旧版语料")]
        include_superseded: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出全部已入库/已晋升的 FDE 岗位与当前活跃工牌")]
    List {
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "热切换当前活跃数字员工岗位（仅允许已通过考卷并晋升的角色）")]
    Switch {
        #[arg(help = "目标岗位 ID")]
        role_id: String,
        #[arg(long, help = "切换原因说明")]
        reason: Option<String>,
        #[arg(long, help = "操作人标识")]
        switched_by: Option<String>,
        #[arg(long, help = "可选：幂等挂载目标岗位 guards.toml 到指定 config.toml")]
        mount_config: Option<String>,
        #[arg(long, default_value_t = false, help = "挂载 config.toml 时同步开启 [gateway].enabled")]
        enable_gateway: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "导出数字员工上岗验收报告（json / markdown / html）")]
    Report {
        #[arg(help = "岗位 ID")]
        role_id: String,
        #[arg(long, default_value = "markdown", help = "报告格式: json | markdown | html")]
        format: String,
        #[arg(long, help = "可选：输出到指定文件路径")]
        out: Option<String>,
    },
    #[command(about = "聚合岗位运行期盲区飞轮报告（0 命中 / 护栏拦截 / 待审核冲突 / 人工接管）")]
    Gaps {
        #[arg(help = "岗位 ID")]
        role_id: String,
        #[arg(long, help = "可选：仅聚合该 RFC3339 时间戳之后的信号")]
        since: Option<String>,
        #[arg(long, default_value_t = 10, help = "每类 Top-K 数量上限")]
        limit: usize,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "将岗位包跨客户去敏结晶导出为可复用骨架包（默认 fail-closed 自检）")]
    Export {
        #[arg(help = "源岗位包目录")]
        dir: String,
        #[arg(long, help = "导出目标目录（不得与源目录嵌套）")]
        out: String,
        #[arg(long, default_value_t = false, help = "必须显式确认执行去敏结晶导出")]
        sanitize: bool,
        #[arg(
            long,
            help = "可选：自定义业务别名替换映射文件（TOML 或 JSON，优先于默认占位词并强制自检零残留）"
        )]
        alias_map: Option<String>,
        #[arg(long, default_value_t = false, help = "覆盖非空目标目录")]
        force: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "蓝图→实例批量熔断：撤销指定岗位下在岗员工的有效自治租约并可选降级 PIP（RFC 33 M2）")]
    RevokeBlueprint {
        #[arg(help = "岗位 ID")]
        role_id: String,
        #[arg(long, help = "仅匹配指定 pack_sha256")]
        pack_sha256: Option<String>,
        #[arg(long, help = "仅匹配指定租户")]
        tenant: Option<String>,
        #[arg(long, help = "熔断原因")]
        reason: Option<String>,
        #[arg(long, help = "操作人标识")]
        actor: Option<String>,
        #[arg(long, help = "审批工单号")]
        ticket: Option<String>,
        #[arg(long, default_value_t = false, help = "仅预演影响范围，不落盘撤销")]
        dry_run: bool,
        #[arg(long, default_value_t = false, help = "同步将受影响员工降级为 pip_restricted")]
        demote_to_pip: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "FDE 岗位包五文件契约与连接器活体体检（env/明文密钥/占位符/可选 TCP 探活）")]
    Doctor {
        #[arg(help = "岗位包目录路径或受管 role_id")]
        target: String,
        #[arg(long, default_value_t = false, help = "启用 500ms TCP 连通性探活")]
        live: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "对比两个岗位包的结构差异并识别护栏/红线退化风险")]
    Diff {
        #[arg(help = "基线岗位包目录")]
        base_dir: String,
        #[arg(help = "目标岗位包目录")]
        target_dir: String,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "将运行期盲区信号（zero_hit/guard_blocked/handoff_escalated）回流为考题或 SOP 草案")]
    GapPromote {
        #[arg(long, help = "岗位 ID")]
        role_id: String,
        #[arg(long, help = "岗位包目录路径")]
        pack_dir: String,
        #[arg(long, help = "盲区类型: zero_hit | guard_blocked | handoff_escalated")]
        gap_kind: String,
        #[arg(long, help = "盲区查询词或目标动作")]
        target: String,
        #[arg(long, help = "回流补丁类型: exam_case | sop_draft")]
        patch_kind: String,
        #[arg(long, help = "可选说明备注")]
        note: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "跨客户参数化克隆岗位包模板（占位符绑定与未解析 Fail-Closed 门禁）")]
    Clone {
        #[arg(help = "源模板岗位包目录")]
        template_dir: String,
        #[arg(long, help = "克隆输出目标目录")]
        out: String,
        #[arg(long, help = "可选：占位符绑定文件（TOML 或 JSON 键值映射）")]
        bindings: Option<String>,
        #[arg(long, help = "可选：克隆后的新 role_id")]
        new_role_id: Option<String>,
        #[arg(long, default_value_t = false, help = "允许保留未解析占位符（默认 Fail-Closed 阻断）")]
        allow_unresolved: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "列出并核验 fde_plugin.v1 外置边界拓展插件（含 SHA-256 钉扎校验）")]
    PluginList {
        #[arg(long, help = "可选：插件根目录（默认取 config [fde_plugins].plugins_dir 或 ./examples/fde_plugins）")]
        plugins_dir: Option<String>,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    #[command(about = "执行指定 fde_plugin.v1 外置插件（强制 SHA-256 钉扎与双重消毒）")]
    PluginRun {
        #[arg(help = "插件 ID")]
        plugin_id: String,
        #[arg(long, help = "目标岗位 ID")]
        role: String,
        #[arg(long, help = "可选：插件根目录")]
        plugins_dir: Option<String>,
        #[arg(long, help = "可选：JSON 格式参数字符串")]
        params_json: Option<String>,
        #[arg(long, help = "可选：将校验通过的语料与考题安全回写至目标岗位包目录")]
        apply_pack_dir: Option<String>,
        #[arg(long, default_value_t = false, help = "临时跳过 SHA-256 钉扎校验（仅限本地调试）")]
        no_pin: bool,
        #[arg(long, default_value_t = false)]
        json: bool,
    },
}
