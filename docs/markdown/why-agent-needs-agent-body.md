# 为什么你的 AI Agent 总是“换脑失忆”还搞垮开发机？我们用 Rust 打造了「脑体分离」的 Agent 本体底座

> **作者**: digoal德哥  
> **项目开源地址**: `https://github.com/digoal/agent-body`  
> **当前版本**: `v1.4.3` · **核心定位**: 脑体分离 · Agent 本体（驻留在宿主机上的轻量级具身底座）

---

## 引言：越聪明、越自主的 Agent，为什么越容易“翻车”？

随着 Claude Code、Codex、Cursor、Antigravity 等终端与编码助手走向普及，大模型正在从“对话窗口”演进为“拥有宿主机 Shell 权限的数字员工”。然而，在开发机与生产服务器上放开权限后，一线工程师最常遇到五大结构性尴尬：

- **痛点一：暴力盲扫，磁盘吞入 30 万个小文件卡死**  
  Agent 起手就是一个无边界全局遍历，一头扎进 `node_modules`、`.cache` 和 `.git/objects`，瞬间拉满磁盘 I/O 与 inotify 句柄，把向量库打爆几十 GB，甚至顺手将 `~/.ssh/id_rsa` 编入嵌入检索；
- **痛点二：随手占端口，击沉后台核心服务**  
  临时脚本起个测试 Web 服务顺手监听 `8080`，恰好撞翻已在后台跑了数周的生产监控看板；
- **痛点三：误改公共库，半夜 5 个定时任务全线雪崩**  
  以为重构一个 `utils.py` 只是局部调整，却不知宿主机上多个脚本与凌晨 Cron 正通过路径或同体服务依赖它；
- **痛点四：跨会话 / 跨大脑“换脑失忆”**  
  同一个任务，上午在 Claude 里分析了一半，下午切到 Codex 或新开窗口立刻从零摸索；或者因为口语问“防雪崩预案”而搜不到标题为“PostgreSQL 熔断降级方案”的历史记忆；
- **痛点五：黑盒运行与“过度悲观”对话税**  
  要么事无巨细每条命令都先查询造成额外的整轮大模型思考延迟（“过度悲观”），要么出错后盲目重试；守护进程本身若出现 CPU 飙高、401 鉴权拒绝尖峰或 SQLite 锁争用也无从自省追踪。

**根因只有一个**：大语言模型只是可热切换的**瞬态大脑**，它天生缺乏在宿主机上长期驻留的**物理身体（Agent 本体）**——既没有感觉神经，也没有痛觉反射弧和跨大脑延续的海马体。

面对这一本质问题，我们以第一性原理（比较优势 × 递弱代偿）用 Rust 纯原生打造了 **Agent Body（Agent 本体）**。

---

## 第一性原理：脑体分离与六大生理器官

Agent Body 不造重型 Agent Runtime、不接管大模型 ReAct 规划，而是严格锚定「宿主机物理具身底座」，用高内聚的 **27 个 Rust 模块** 构筑起六大生理器官，并自 Phase 70~80 起在同仓演进出 **PostgreSQL 式纯机制微内核 (`kernel/`) + 12 个独立周边扩展 (`contrib/`) + 四大发行版 (`distributions/`)**：

![Agent Body 分层架构与微内核全景图](svg/architecture.svg)

1. **接入与可观测面（黑白屏 1:1:1 同源）**：内置标准 MCP Stdio（**47 个原生 `body_*` 工具**，分为 `core`［别名 `minimal`，10 工具 / `4,024 B`］/`dev` 21/`ops` 23/`full` 47 四档，叠加 `agent-body mcp --gateway --gateway-profile minimal|full` 聚合代理——Gateway `minimal` 暴露 10 个核心前门工具并对上游启用 `defer_loading: true` 与确定性错误导航）、**34 组顶层 CLI 命令**（含 `body metrics` 与 `shim install|status|uninstall`）、自动化 Hook 与脑体神经总线（Antigravity / Claude / Cursor / Codex / Hermes / Git 声明式能力矩阵 + `SENSE`/`GUARD`/`COMMIT`/`GOVERN` 四原语 + 原生 PreToolUse `TokenGuardEngine` + opt-in Shell Shim）、单二进制内嵌 Web 控制台（默认 `8765` 端口，**10 大顶层视图 / 14 大功能工作台** + **7 幕真引擎路演剧场**），以及原生 `GET /metrics`（Prometheus / OpenMetrics 0.0.4）、全响应 W3C `traceparent` / `X-Trace-Id` 与 `AGENT_BODY_LOG_FORMAT=json`；
2. **六大核心本体器官**：覆盖 **宿主机感官图谱**（`/proc`/`libproc` 探测、纯 Rust 多模态 L1A、白黑灰分级扫描、Omni-RRF 知识网络）、**小脑反射**（AOPCC 乐观-悲观并发控制 + PreToolUse Token 守卫 + 多 Agent 协作锁与 WFG 死锁检测）、**海马体**（写穿失效保鲜 + `<=300 tok` 跨脑接力胶囊）、**规约脊柱**（放置规则自学习与 Context 防爆路由）、**内生性能与免疫**（6 类 18 种等待事件 `<100ns` 埋点、性能快照黄金基线差分、`DIAG` 一键自调优、Shadow A/B `H1~H5` 证伪自愈、全链路脱敏/抗投毒与双域审计）以及 **多体联邦 Mesh v1.0**（HMAC-SHA256 防重放与沙盒收件箱）；
3. **三后端存储 SPI（66 核心方法 + 13 窄能力 SPI）**：一套强类型语义接口无缝切换并热迁移 SQLite（默认 `~/.agent-body/body.db` 33 张 SQLite 逻辑表（27 基础 + 6 FTS5 虚拟） WAL+FTS5/Trigram）、PostgreSQL（`tsvector` + Advisory Lock）与 DuckDB（OLAP 列存与 Parquet 导出）。

---

## 核心特性一：分级颗粒度扫描（白黑灰三层）——敲门绝不进屋

![分级颗粒度治理机制](svg/granularity-tiering.svg)

- **白名单目录（Deep Tier）**：针对活跃工程与公共工具库，递归解析到底，提取多模态 L1A 结构化元数据、L1/L2 语义标注（本地 Ollama 脱敏精炼）、代码依赖与 FTS5 全文索引；
- **灰名单目录（Restricted Tier）**：针对海量三方开源浅克隆目录，仅采集顶层目录与入口 README，不做盲目深挖；
- **黑名单目录（Shallow Tier）**：针对 `node_modules/`、`.cache/`、`.git/`、`target/`、`~/.ssh/`，在 `WalkDir` 与 `FileWatcher` 双重层面仅记录目录节点本身并直接执行 `skip_current_dir()` 与 watch 剪枝——**“敲门绝不进屋”**。

---

## 核心特性二：内核级端口防撞 & AOPCC 自适应并发控制

![内核级端口防撞流水线与 AOPCC 控制](svg/port-guard-pipeline.svg)

1. **客户端直连乐观放行**：开工时由 `SessionStart (body_brief)` 签发 `<=120 tok` 短时乐观租约，像直连已知本地数据库或安全沙盒临时文件直接执行，免除冗余问询轮次；
2. **高风险写操作悲观锁守门**：一旦涉及绑定监听端口、重构公共代码库或竞争共享目录，直接读取宿主机 `/proc/net/tcp`（macOS 下为 `libproc/lsof`）与 `coordination_locks`（含多机/跨目录递归锁与 Wait-For Graph 死锁检测），在 **Linux 下约 `0.2ms`（macOS `lsof` 约 `25–30ms`）** 内识别占用者 PID 并推荐安全空闲端口；
3. **碰壁 `<2ms` 毫秒级自愈**：万一乐观直连撞上 `ECONNREFUSED` / `command not found` / 端口冲突，Post-Hook 在 2 毫秒内反查宿主机真实环境注入替代处方并降级失效租约（`W15` 实测节省 **83.9% Token**、加速 **4.25x**）。

---

## 核心特性三：L1~L3 分层知识网络、爆炸半径与 CodeGraph 宏微联邦

![L1~L3 分层有向加权图谱与 CodeGraph 宏微联邦](svg/blast-radius-codegraph.svg)

基于**递弱代偿**原则，Agent Body 不重复造 AST 解析轮子，而是构建多维知识网络并向下联邦接力：
- **弱向量 Omni-RRF 多路融合**：结合加权 BM25（含驼峰标识符拆词）、纯 Rust Fuzzy、可选向量、Heading-Aware 章节与 PMI 共现图（`1~2` 跳）、层级、文档互链及标量过滤调制，小模型不在线也能高精度召回；
- **加权衰减爆炸半径 & CodeGraph 穿透**：修改关键脚本前评估上游调用与定时任务波及面（`W5` 省 **96.2% Token**），微观符号下钻通过 `body_codegraph_bridge` 无缝交棒 CodeGraph。

---

## 核心特性四：海马体写穿保鲜与跨大脑 `1ms` 无损接力

![海马体 RRF 混合检索与跨大脑接力胶囊](svg/rrf-hybrid-search.svg)

1. **全生命周期写穿保鲜**：文件一经修改或删除，`Watcher`（300ms 智能防抖）同步执行写穿失效——重置旧向量、`status='missing'` 隔离僵尸召回、级联清理图边与自动记忆（`W12` 实测省 **91.2% Token**）；
2. **跨大脑 `<=300 tok` 接力胶囊（`body_checkpoints`）**：切换大模型或新开窗口时，脱敏抗投毒的接力胶囊瞬间注入目标、关键事实、阻塞项与下一步行动（`W17` 省 **92.7% Token**，质量 **100.0**）。

---

## 核心特性五：微内核 (`kernel/`) + 12 周边 (`contrib/`)、全栈可观测与事务级海马体 (`Phase 70~80+`)

借鉴 PostgreSQL 插件体系，同一套微内核底座已衍生出 **四大发行版** 并进一步演进出 **PostgreSQL SPI 事务级海马体（方案 A → 方案 B 全闭环）**、嵌入式 openCypher 图谱与原生 PreToolUse Token 守卫：
- **纯机制微内核 (`kernel/`)**：`body-sdk` + `body-protocol` + `body-kernel`（8 张 `body_cat_*` 目录表 + 6 大 Routine + 7 大 Lifecycle Hook + `FastWeightCheckpointSpi` 旁路契约 + 轨 B `OutOfProcessFdwAdapter` 超时强杀沙盒 + 只读 `ObservabilityProvider`），`arch_boundary_check.py` 强制守卫零业务与零观测协议词污染；
- **12 个独立周边扩展 (`contrib/`)**：按标准五件套与 `ext_<id>__*` 前缀隔离实现——包含 `idx_fts_fuzzy`、`probe_db_engines`、Linux/JVM/Nginx 深度探针、mTLS/RBAC+租户 RLS、合规脱敏、SIEM 外发、轨 B CMDB 工单沙盒、`obs_telemetry`、`mem_pg_tx`（双时态 MVCC + LSM 向量解耦 + 空闲睡眠整理 + 旁路快权重三门禁/定向遗忘/`tx_epoch` 秒级回滚，PG 18.6 100 万事件流实测 `search_tx P99 = 4.42 ms`、回滚 `24 ms`，PG 不可达零崩溃透明降级 SQLite）、`mem_seekdb`（OceanBase SeekDB 单引擎双时态 + 原生 `ik` 全文 + HNSW `vsag` 向量混合检索，详见 `docs/best_practices/01-database-extension-seekdb.md`）与 **`graph_relate`**（嵌入式 openCypher 多跳图谱引擎）；
- **三大零 C++/零 DuckDB 精简发行版（Maintenance-Only 冻结参考构建）**：`agent-body-kernel-minimal`（**3.9M**）、政务云探针 `agent-body-probe`（**6.7M**，`otool -L` 零 `libc++`/`libstdc++`/DuckDB）与 `agent-body-dba`（**6.4M**），均内置 OpenMetrics `metrics` 与 `diagnose`（`OBS-01~05` 异常规则），全链路单一 `trace_id` 贯穿请求、审计 `AuditEnvelope`、慢环与 RFC 5424 SIEM 日志。

---

## 核心特性六：脑体神经总线与安全控制面——“管住自己，也管住邻居”

当开发者在本地同时跑多个 Agent 客户端、十几个第三方 MCP Server 和一串终端命令时，真正棘手的问题变成了**安全边界、供应链投毒与记忆退化**。围绕这三件事，Agent 本体在零新增外部 Cargo 依赖的前提下把三套机制融进了同一个底座：

- **统一神经总线与诚实分级**：所有接入通道（原生 Hook / MCP Gateway / Shell Shim）收敛到 `SENSE`/`GUARD`/`COMMIT`/`GOVERN` 四条原语与 `ReflexPipeline`，覆盖 6 家主流客户端，并在 `SovereignLedger` 里如实区分 `os_pretool_hook`（硬拦截）、`enforced_via_shim`（单会话命令垫片守卫）和 `soft_rules_only`（仅软规约）——绝不把提示词规约吹成内核硬阻断。
- **中央 PDP、IFC 污点保险库与 MCP Gateway**：运行 `agent-body mcp --gateway`（上游、Pinning 与蒸馏规则写在 `config.toml` 的 `[gateway]` / `[[gateway.upstreams]]`），即可让第三方 stdio MCP 统一经过 SHA-256 能力钉扎 **Fail-Closed**、递归提示词注入与不可见 Unicode 扫描、中央 PDP（debug P50=7µs / P99=28µs）、双标签 IFC `secret_ref` 零明文防泄密与 `TrajectoryGuard` 轨迹防环（联合 P99=59.83µs，对抗测试 `42/42` 拦截 / `0.00% ASR`），回环代理额外延迟 **P99 `< 2ms`**；`--gateway-profile minimal` 仅展开 10 个核心前门工具（`3,589 B`），避免启动时把几十 KB 上游 Schema 塞爆上下文。
- **Opt-In Shell Shim 与双轨稳定控制面**：对于缺乏原生 `PreToolUse` 的客户端，第 **34** 组 CLI `agent-body shim {install,status,uninstall}` 提供按需启用的薄垫片（`git`/`docker`/`psql`/`cargo`/`curl`），零 DB 启停、零改写 shell rc、只读快路径 **`p50=1µs / p99=21µs`**；后台则配合双轨 `VQueue`（在线 P99 抖动 `-8.87%`）、原子认领 `task_claim`（12 Agent 零脑裂）、Ed25519 联邦令牌、TTL CoW 状态分支与 `MemoryRecord v2` 品质治理（`detail`/`quality`/`boost`/`downweight`/`govern`/`recompile`，UTF-8 边界预算 P95=`2.408ms`）及 `ColdExportReport` 离线一致性导出，让多智能体协作真正经得起长期运转。

---

## 内生性能工程 & Benchmark `v4.1` 三轨实证

- **双口径诚实披露（不拿微基准冒充端到端省费）**：
  - 真实编码任务 A/B 基线：`Track 3`（跨会话/长任务）**`cache_inclusive -47.28%` / `uncached -19.29%`**；单次冷启动轻量探索 `Track 1` 为 **`+1.11%`**（明确存在冷前缀开销，因此我们克制盲目注入）；
  - 可复现微基准 **`Bench v4.1`**（`W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4` + `PR-01~16`）：覆盖 22 大标准负载（含 `W20` PG 18 MVCC 防丢写、`W21` 睡眠压缩 `3.73×` 与低可预测自动旁路、`W22` 快权重三门禁/定向遗忘与 `ContinuityCapsule v2` 热挂），输出带 **SHA-256 防篡改存证指纹**；
  - `Shadow A/B` 真世界对照面板实时捕获 `H1~H5` 帮倒忙事件并自动写穿自愈；
  - **终局罗盘 v2 · 产品自进化可观测性（`evolution_obs` / `v2_endgame`）——用三象限护城河与现网证据自证**：离线合成跑分再漂亮，也替代不了宿主机长期运行的真实体检。我们在 **0 新建表（33）/ 0 新 SPI（66 核心）/ 0 新 MCP 工具（43）** 下建成 `ProductEvolutionEngine`，把 `distill`/`read_ledger`/`token_guard`/`prescription` 遥测写入 `kernel_event_log`（stream `"hook_telemetry"`），按 **`v2_endgame`** 四大支柱加权核验 **10 项终局断言**（象限 B `35%`：`B1~B4`；象限 C `40%`：`C1~C4` 含去噪 `C4_AOPCC_TRUE_RECOVERY` + 120s 下一跳验真；象限 A `15%`：`A1_TRANSITIONAL_TOKEN_ROI` `<5%` 标 `SUNSET`；底盘 `10%`：`R1` `Miss` 扣 `-10.0`），叠加 **Layer 0 反指标护栏**（`G1~G3`，触发即封顶 `"degraded"` 并插入 `P0 FIX_DEBT`）与 **4 类战略演进决策队列**（`FIX_DEBT`/`ACTIVATE`/`INVEST`/`SUNSET`）；旧版快照标为 `v1_claims`，跨模型差分置 `model_changed: true` 附 `comparison_note` 抑制误报回归。后台每 6 小时落盘趋势快照（`agent-body body evolution` / `GET /api/v1/body/evolution` / **6 项 Prometheus Gauge**）；`backfill_multimodal_assets` 同步升级为 SQLite path-only 快路径以避免 `feedback reconcile` 误加载大体积文本列。升级前 `v1_claims` 基线（2026-12-27）曾第一时间照出真实短板（当时口径下 `hook_post_recovery` 恢复率 **`35.2%`** 含 `70` 起 `edit_file` 匹配失败、记忆复用 **`8.3%`** 冲突 **`22.2%`**、接力胶囊 `superseded` **`40.0%`**、`ab_shadow` 仅 `9` 样本标 `insufficient_data`），促使我们完成 `v2_endgame` 去噪与护栏升级。
- **7 项确定性工程门禁与 O(1) 一等公民传导**：>1000 行生产文件清零（`0` 个）、核心自治路径 `let _ =` 严格受控（`11 / 15`）、全仓库零 `unwrap`/`expect` 与零 `CARGO_MANIFEST_DIR` 硬编码、微内核零业务词污染、**`make citizen-impact` + `make citizen-audit` 16 类一等公民增量交叉对齐**、**1848 项全工作区自动化测试基线**（72 套集成套件，含根包、微内核 `kernel`/`protocol`/`sdk`/`dba`、`contrib` 与 `distributions`）、Playwright WebUI 12 大顶层视图（16 大功能工作台）与全套演说无头全检。

---

## 三象限护城河：什么厂商会自己做，什么厂商不愿做或做不到？

从第一性原理与商业激励切开 `agent-body` 的全部能力（详见 [05-strategic-moat-and-vendor-incentives.md](../idea_doc/05-strategic-moat-and-vendor-incentives.md)）：

| 象限 | 典型能力 | 战略姿态 |
|---|---|---|
| **象限 A · 厂商未来会自己解决** | 单客户端读缓存与自动 Compact、云端专属锁定记忆、单仓库静态搜索、静态规则文件 | **主动克制 / 做减法**（如 Track 1 冷启动 `uncached +1.11%`，不盲目叠加冷前缀税） |
| **象限 B · 损害厂商商业利益（不愿解决）** | 真·跨厂商大脑热切换与零锁定记忆主权、激进省 Token 与跨厂商废料审计（`distill`/ReadLedger/SKILL 泄漏税）、本地 0-Token 确定性执行、第三方问责与记忆熔断 | **护城河 #1**：独立于卖 Token/席位厂商的 **主权与防浪费账本** |
| **象限 C · 单一 Agent 软件物理硬限（解决不了）** | 跨异构 Agent/跨进程并发控制（锁/WFG/端口/4D防撞）、`OUT_OF_AGENT` 宿主机常驻漂移感知、概率 LLM 环外 Fail-Closed 门禁（`L0~L3`/OOB 令牌）、跨仓库×OS 单元爆炸半径 & Mesh | **护城河 #2**：驻留宿主机的 **跨进程物理控制面** |

> **最大不可替代价值公式**：`不可替代价值 = 跨大脑零锁定主权 × 独立防浪费账本 × 跨进程物理控制面`。配套落地的 **`sovereign_ledger`**（`agent-body hooks token-audit --latest 12 --sovereign` / `body_state(action="sovereign_ledger")` / `GET /api/v1/body/sovereign-ledger`）以 **0 新建表、0 新 SPI、0 新顶层 MCP 工具** 原生同口径对比 Antigravity / Claude Code / Codex。

---

## 从个人主力机到企业业务流程：AI 数字员工上岗的最后一公里

个人开发机装上 Agent 本体解决的是“不踩坑、不失忆”；当企业要把 AI 真正接进工单、CMDB、数据库巡检、CI/CD 与研发运维流程，让它充当长期值守的**数字员工**时，瓶颈会立刻转向另外三件事：**接外部系统安不安全、无人值守会不会跑飞、装上去到底有没有真省钱/真避险**。

基于同一套零新增外部依赖的单二进制底座，我们在 `v1.4.3`（Wave 1–3）把这最后一公里补成了一条确定性闭环：

1. **接企业工具链的零明文前门（MCP Gateway + 会话污点 v2）**：外部企业 MCP 统一经由 `agent-body mcp --gateway` 接驳，做 SHA-256 能力钉扎 Fail-Closed 与递归防投毒扫描；敏感凭据通过 `[[gateway.secret_bindings]]` 以环境变量句柄绑定，明文不进 LLM 上下文。同时，`session_taint` v2 不仅拦截外发动作，还覆盖失败命令回显污点与持久化敏感路径写入提级，人工显式解除 `taint-clear` 必须双域审计留痕。
2. **变更前哨与整组撤回（`preflight_edit` + `undo_checkpoint` v2）**：改核心配置前一次合成读即可拿到协作锁、影响面爆炸半径与历史经验；写前自动存盘 `<=2 MiB` 微快照（`0700/0600`），支持单文件或 `group_id` 多文件成组回滚（默认 `dry_run=true`，并记录 `existed_before` 兼容删新建文件），不污染 Git 历史。
3. **防跑飞三道护栏与多体认领秩序**：`loop_breaker` 阻断同失败命令（3 次）或编辑震荡（4 次）死循环；`verify_gate` 在 `git commit`/`push` 或 Stop 检查点提醒未验证脏源码（默认 `warn`）；`budget_guard` 在 80% 预警、100% 请求人工确认；多数字员工并发则靠带单调 `fencing_token` 的原子 `task_claim`（双宿主 12 Agent 零脑裂）与协作锁/WFG 死锁雷达避免互相踩踏。
4. **反纸上谈兵的零 Token 记分卡（Rule #16 + `FEATURE_CATALOG`）**：每项行为干预都必须在 `FEATURE_CATALOG`（14 项核心特征）登记主指标、反向指标与采集源，边用边采集（0 额外 LLM Token），确定性输出 `Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented` 六态裁决，配合最近 5 次 `v2_endgame` 快照慢漂移检测与 `CC-9_feature_scorecard_coverage` 门禁，让企业用实证而非口号决定留存、修复或淘汰。

> **守住边界不越界**：Agent 本体只充当企业数字员工的宿主机与控制面底座，不替代企业既有的 BPM/LangGraph/Dify 编排引擎、Vault 密钥库、容器沙箱、OLTP 数据库或 SIEM（详情见 [25-digital-employee-wave3-anti-vaporware-spec.md](../design_doc/25-digital-employee-wave3-anti-vaporware-spec.md) 与 [01-for-architects.md](../arch/01-for-architects.md)）。

---

## 活体治理九大核心特色：让元数据和记忆“活起来”

底座搭好只是第一步，真正拉开长期工程差距的是**抗熵增与自愈免疫**。`v1.4.3`（承接 `v1.3.0` / `v1.4.0` / `v1.4.1` / `v1.4.2`）围绕日常痛点补齐了九项活体治理能力及记忆血缘/品质治理（CLI / MCP `body_state` 77 actions / WebUI 1:1:1 对等）：

1. **错误记忆分级降级与熔断**：误导召回可软降级或硬熔断，下次起全通道 0 召回，也可平反恢复；
2. **内容级切片与多模态语义元数据**：新增 `asset_segments` + FTS5，纯 Rust 解析 `.docx/.xlsx/.pptx`/PDF/字幕/PNG `tEXt`，可选 Ollama L2 增强；
3. **SKILL 冷库托管与真实按需唤醒**：低频 SKILL 移入 `~/.agent-body/skill_vault/`，根治热目录描述常驻上下文税，按 TTL `inject`/`stage` 并在 `SessionEnd` 自动卸载；
4. **用户态三道同步写穿屏障**：零 eBPF、零特权、无异步竞态——Hook 内联写穿 + Shell 写重定向追踪 + 读时 `stat` 兜底；
5. **多 Agent 沉淀资产 4D 碰撞防重**：统一注册表 `agent_artifacts` 管控 SKILL/MCP/脚本/实证环境，新建前预检并支持晋升 Canonical 唯一正版；
6. **任务后临时实证环境回收账本**：`dry-run`/`--apply` 分级回收；若环境未来可复用，标记 `reusable_env` 后自动先落盘 `<workspace>/note/`（或 `--note-dir`）笔记再停服防空转；
7. **活元数据 6D 反熵增巡检与自纠错**：`AntiEntropyEngine` 定期体检与确定性自修，WebServer 直连 `Storage` 三端对等；
8. **事实层统一手工收工录入工作台**：Assets / Segments / `fact_nodes` / `fact_edges` 收工直录，支持默认合并与 `fencing_token` 防脑裂；
9. **相互矛盾/修订记忆原子权威覆盖**：Append-Only 不可变血缘 DAG，`keep_existing` 前向克隆防成环、`replace_with_new` N→1 覆盖并自动清扫孤儿 `contradiction_refs`。

---

## 极速上手与现网体验

```bash
# 1. 环境预检与本体体检（六大器官 + 第七涌现中枢「意识觉醒，自动逆熵」+ 五维稳态）
agent-body preflight && agent-body body manifest && agent-body body vitals && agent-body body awaken status

# 2. 分级扫描核心工作区（黑名单毫秒级 Depth=0 跳过）
agent-body asset scan ./your-workspace

# 3. 端口防撞、性能体检诊断与 OpenMetrics 导出
agent-body env port 8080
agent-body body perf-snapshot --label baseline --set-baseline
agent-body body perf-report --vs-baseline true
agent-body body metrics --format prometheus | head -n 25

# 4. 打开单二进制内嵌 Web 指挥舱（10 大顶层视图 / 14 大功能工作台 · 昼夜双主题 · 7 幕沙盒路演）
agent-body web --port 8765
# 或使用冻结参考版零 C++ 政务云探针（需 --manifest-path 独立编译）：
./distributions/aiops-probe/target/release/agent-body-probe self-check && ./distributions/aiops-probe/target/release/agent-body-probe diagnose
```
