---
name: agent-body-developer
description: 指导 Agent 持续迭代、维护与演化 agent-body 的闭环工作流，包含零重扫开工协议、架构红线、断点续传、测试与门禁验收及交付规范。适用于特性扩展、缺陷修复、协议升级与架构重构。
---

# Agent Body 持续迭代技能 (agent-body-developer)

> **定位**: 本技能驻留在 `agent-body` 项目内部（`skills/agent-body-developer/SKILL.md`），是指导任何接手该项目的 AI Agent（无论是主 Agent 还是 Subagent）进行高品质、自闭环、防御性演进的操作准则。

---

## 零、零重扫三步开工协议（Zero-Rescan Protocol，必先执行）

任何新会话接手迭代任务时，**严禁全仓 `grep` 或扫描历史 `docs/src_doc/roadmap-phase*.md` 与 `docs/src_doc/archive/` 归档**，必须先执行以下 3 步（2 轮内精准锁定改点）：
1. **读 `Tier-0` 入口（仅 2 文件）**：[EVOLUTION_GUIDE.md](../../EVOLUTION_GUIDE.md)（双引擎自进化架构 + 16 类一等公民全景图 + 10 大场景 O(1) 变更触点矩阵）+ 当前活跃 `docs/src_doc/roadmap-endgame-m0-m4.md`；
2. **跑确定性架构快照与影响路由**：`make evolution-check`（`<200ms` 获取最新计数与零漂移校验）；编码后立即运行 `make citizen-impact`（基于 `git diff` O(1) 列出受影响的毛细血管清单，**严禁靠盲目全仓扫描发现变更面**）；
3. **查符号用 CodeGraph**：`codegraph explore "<SymbolName>"` 穿透源码定义与调用链。

---

## 一、项目核心信条与设计红线（必须严格遵守）

接手修改任何代码或文档前，必须在脑中重放本项目的核心定位与架构红线：

1. **Agent 本体，而非任务单次协作工具**:
   - 目标是让 Agent 清楚所处宿主机的全景静态/动态对象（硬件、文件、脚本、动态任务进程、网络端口、长期记忆与资产图谱）。
2. **放置建议（Placement Advice）是第一优先级**:
   - 任何产生新文件、新项目、新技能、新笔记的行为，必须优先通过 `PlacementEngine` 给出规范目录和命名，禁止散落。
3. **颗粒度分级与白黑名单深度法则（Granularity Tiering）**:
   - **白名单目录**（如 `~/new/shared_proj/`, `~/new/work/`）：必须深度递归解析到底，构建完整元数据与全文索引。
   - **黑名单目录**（如 `**/node_modules/**`, `**/.cache/**`, `**/.git/**`, `~/.ssh/**`, `/proc/**`）：**仅记录当前目录实体本身**（`type: directory, scan_tier: shallow`），**严禁递归下钻，严禁扫描子文件，严禁入库子文件 FTS/向量**，防止数据库扫爆与敏感信息泄露。
   - **受限目录**（`restricted`）：受限深度扫描（如开源代码库仅索引 README 与入口）。
4. **动态任务进程过滤底噪**:
   - 进程纳管只抓取 Agent 会话任务、Python 脚本、构建编译 Worker、常见轻量测试服务；系统底噪（如内核工作线程、systemd 基础进程）必须通过白名单与启发式规则过滤。
5. **图智能与宏微双层联邦（Macro-Micro Federation）**:
   - Agent 本体负责**宏观宿主拓扑**（文件、服务、端口、定时任务间的依赖网络）；
   - 微观符号调用（函数、类、AST）下钻交给 **CodeGraph**，Agent 本体通过 `CodeGraphBridge` 无缝桥接，绝不重复造轮子。
6. **零破坏与断点续传（No Breaking & Resumable）**:
   - 严禁一次性大范围盲改；必须使用串行原子化分步执行，在 `docs/src_doc/roadmap-endgame-m0-m4.md` 中建立检查点追踪。
7. **纵深安全防御、全链路脱敏与抗投毒（Defense-in-Depth，对齐规约 #8 & #19）**:
   - 任何写入资产库、`/proc` 进程记录、长期记忆、变更审计流水与本地大模型输入的内容，必须经过 `SecretRedactor` 脱敏；
   - `HookDispatcher` 命令插值强制安全转义防 Shell 注入，导出操作严格限定目录白名单与 SQL 转义；
   - Web REST 写端点及敏感接口必须统一校验 `auth_token`，`~/.agent-body/` (`0700`) 与 `body.db`/`config.toml` (`0600`) 保持最小权限；外部语料入库需警惕间接提示词注入。
8. **图谱证据分层与有向加权（Graph Evidence Tiering，对齐规约 #5 & #23）**:
   - 所有跨实体关系边必须标明 `evidence_tier`（`L1_EXPLICIT` 物理事实 / `L2_STRUCTURAL` 结构聚合 / `L3_SEMANTIC` 向量标签隐式发现）、方向语义与合法权重；严禁将语义相似边混作物理硬依赖。
9. **联邦网格信封协议与沙盒收件箱隔离（Mesh Wire Protocol & Sandbox，对齐规约 #2, #19 & #24）**:
   - 跨节点协同（对话、文件投递、跨机锁）必须走 `MeshEnvelope v1.0`（HMAC-SHA256 签名 + 时间窗/Nonce 防重放 + Peer Scope 校验）；文件传输严格限制体积上限并隔离落盘至 `~/.agent-body/mesh_inbox/`，严禁跨机直写宿主机路径。
10. **悲观与乐观并发自适应（AOPCC，对齐规约 #8 & #25）**:
   - 高危/写共享/绑定端口/高爆炸半径操作必须坚守悲观前置门禁（`body_hook_pre`）；可逆只读/服务客户端连接/已授权工具优先消费开工乐观租约直行，并由 `body_hook_post` 兜底碰壁秒级自愈，禁止低风险回路强行加塞无谓全悲观查询税。
11. **双域全链路行为审计与自治动作留痕（Dual-Domain Behavioral Audit，对齐规约 #4, #8, #18, #22 & #26）**:
    - 严禁仅审计含 `path` 参数的写文件操作而丢弃命令/服务/锁/非路径工具调用，更严禁后台 `Daemon`、`Reconciler`、`HostGC`、`LinkRepair`、`PlacementLearner` 等 Agent 之外主动/被动更改宿主对象时静默“黑盒变更”；所有双域关键行为必须经 `SecretRedactor` 脱敏、附带 `before_after_delta` 与 `evidence_sha256` 落库，并对 `Watcher` 高频事件实施时间窗折叠防洪。
12. **Agent 本体脑体分离、四级自治包络与三层命名兼容（Agent Embodiment，对齐规约 #1, #2, #3, #8 & #27）**:
    - 确立 LLM=瞬态大脑、本项目=永驻宿主机的 Agent 本体（感官/小脑反射/海马体连续性/代谢稳态/多体联邦）；严守递弱代偿，绝不内置主战 LLM 规划循环或替代编排框架；自治行为严格遵循 `L0_OBSERVE` / `L1_AUTONOMIC` / `L2_SUPERVISED` / `L3_FORBIDDEN` 四级权限包络；对外叙事升级为「Agent 本体」，但工程标识（`agent-body` / `body_*` / `~/.agent-body/`）100% 向后兼容。
13. **微内核 (`kernel/`) 与周边 (`contrib/`) 物理分离红线（对齐 ISSUE #52）**:
    - `kernel/`（`body-sdk` / `body-protocol` / `body-kernel`）仅承载领域无关机制（8 张 `body_cat_*` 目录表 + 6 大 Routine + 7 大 Hook + `OutOfProcessFdwAdapter`），严禁混入周边业务/OS/行业词与跨层依赖；
    - 新行业与运维能力一律在 `contrib/<ext>/` 以标准五件套（`Cargo.toml` + `<ext>.control.toml` + `sql/` `ext_<ext>__*` + `body_module_magic!()` + `contrib/<ext>/tests/regress.rs`）落地，并按需组装至 `distributions/`，由 [arch_boundary_check.py](../../scripts/arch_boundary_check.py) 强制守卫。
14. **存量数据库无损 Schema 自愈与三后端契约红线（对齐规约 #13 & #21）**:
    - 严禁只改 `schema.sql` 却不兼容已部署的老版本 `body.db`；任何新增或改名表/列操作，必须同步在 `src/storage/sqlite_provider/schema_reconcile.rs` 补齐事务式无损迁移与 FTS5 脱同步校验，并在 `tests/schema_migration_regression.rs` 与 `tests/storage_spi_contract.rs` 固化老库升级与 SQLite/DuckDB 等价回归。
15. **活体治理 9 大自愈能力与 HTTP PDP 门禁红线**:
    - 九大活体治理能力覆盖：① 错误记忆分级降级与熔断（`src/memory/revision.rs`）、② 内容级/多模态语义切片 `asset_segments` / `asset_segments_fts`（`src/scanner/semantic_chunks.rs`）、③ SKILL 冷库托管 SHA-256 与 TTL 按需唤醒（`src/ecosystem/skill_vault.rs`）、④ 用户态三道同步写穿屏障（`src/hooks/write_through.rs`）、⑤ 多 Agent 资产注册表与 4D 碰撞防重（`src/ecosystem/governance.rs`）、⑥ 任务后临时环境回收账本（默认 `dry-run`、`reusable_env` 先落 `~/new/note/` 再停服，`src/session/ephemeral_ledger.rs`）、⑦ 活元数据 6D 反熵增三端对等（`src/feedback/anti_entropy.rs`）、⑧ 事实层统一手工收工录入（`07_fact_manual.js`）、⑨ 冲突/修订记忆 Append-Only 原子权威覆盖（`src/memory/override_engine.rs`、`08_memory_override.js`）。
    - 所有 HTTP 写路由与带副作用查询（含 `GET /api/v1/ecosystem/artifacts?sync=true|1|yes`）必须经过 `src/web/policy_guard.rs` 鉴权与 PDP `L1/L2/L3` 策略评估；`/api/v1/benchmark/run` SLA/质量门禁失败返回 `422 Unprocessable Entity`，`/api/v1/sessions/:id/reclaim` 拒绝矛盾参数 `{"apply":true,"dry_run":true}`（`400 Bad Request`）。
16. **可观测先行与反纸上谈兵（Observability-First & Anti-Vaporware，对齐规约 #25 & #26）**:
    - 任何面向生产或数字员工的新特性上线前，必须先定义 `primary_kpi`、`counter_metric`、`baseline`、零额外 Token 确定性采集源、`min_sample_size > 0` 与 6 态裁决枚举（`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`，唯一真相源 `src/feedback/feature_scorecard.rs`），并登记进 `FEATURE_CATALOG`（当前 **26 项**：Wave 3 14 项 + Wave 4 4 项 + Wave 5 4 项 + RFC 31/32 2 项 + Wave 6 `reflex_activation_bus` / `shift_handover_chain` 2 项）；
    - **Emitter-Evaluator Parity 红线**：发射端 `action_kind`/`outcome` 词表必须与评估端规则集合严格对齐（排除 `dry_run`/`preview`、拆分零节省提示 vs 真实省流截断、隔离 `mark`/`clear` 与拦截分母），杜绝静默 `Uninstrumented` 或假 `Harmful`；
    - 无足够样本或零遥测埋点时必须诚实返回 `InsufficientData` / `Uninstrumented`，严禁把“无报错”或“纸面设计”宣称为“已验证有效”；门禁由 `CC-9_feature_scorecard_coverage`（26 项契约 + 非测试遥测发射点覆盖）强制守卫。
17. **企业级执行内核、RFC 28 4 KiB 预算与零膨胀红线（Wave 5，对齐 [30-digital-employee-wave5-enterprise-execution-spec.md](../../docs/design_doc/30-digital-employee-wave5-enterprise-execution-spec.md)）**:
    - 坚持 **47 个顶层 MCP 工具 (+0)**、**34 个顶层 CLI 组 (+0)** 与 **`core` 档位绝对冻结**（10 工具 / 7 `body_state` actions / `< 4096 B`）；
    - RFC 28 四个领域拆分工具（`body_handoff` / `body_governance` / `body_fact_write` / `body_ops_state`）在 `dev` 与 `ops` 档位必须各自严守 **`<= 4075 B`**（预留 21 B 给 `defer_loading`）；
    - Wave 5 新增企业级能力（`temporal_policy_guard` / `change_window_guard` / `saga_lifecycle` / `delegation_contract`、HITL 审批队列、任务 TTL 续租）必须零新增 SQLite 表、零新增 `core` 体积、高危写动作（`approval_decide` / `saga_compensate` / `task_delegate`）强制归类 `L2_SUPERVISED`；
    - 第七涌现中枢「意识觉醒 · 自动逆熵」（RFC 42；0 内置 LLM SDK / 0 新表 / 0 新 SPI，外置 `awaken_driver.v1` 驱动 SHA-256 钉扎，默认 `morning_epiphany` 0 后台 Token）见 [42-consciousness-awakening-and-autonomous-negentropy-spec.md](../../docs/design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md)；
    - 后续 FDE 岗位交付包（`role-pack/`）与数字员工上岗控制面草案见 [31-fde-role-pack-and-onboarding-control-plane-spec.md](../../docs/design_doc/31-fde-role-pack-and-onboarding-control-plane-spec.md)；数字员工唯一身份（DEID）与 OKR/KPI/日报周报绩效运营层见 [32-digital-employee-identity-and-performance-ops-spec.md](../../docs/design_doc/32-digital-employee-identity-and-performance-ops-spec.md)；FDE 考卷 `pass^k`/过程门禁、影子实习转正及可撤销自治租约见 [33-fde-hr-probation-rubric-and-autonomy-lease-spec.md](../../docs/design_doc/33-fde-hr-probation-rubric-and-autonomy-lease-spec.md)；目标导向 OKR 信心指数、月度跟踪复盘与 360 证据锚定考评校准见 [34-goal-outcome-performance-review-spec.md](../../docs/design_doc/34-goal-outcome-performance-review-spec.md)；Core 契约与 `contrib/` 企业定制适配器分层边界见 [35-core-contract-and-contrib-enterprise-adapters-spec.md](../../docs/design_doc/35-core-contract-and-contrib-enterprise-adapters-spec.md)；零 Token 硬摩擦采集与 GitHub Issue 飞轮见 [36-zero-token-telemetry-and-issue-flywheel-spec.md](../../docs/design_doc/36-zero-token-telemetry-and-issue-flywheel-spec.md)；Wave 6 热路径反射激活总线、记分卡 26 项与 `EvolutionAction` 及 A2A-Lite 班次交接闭环见 [37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md](../../docs/design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md)；企业连接器 v2.0（OIDC/SSO、飞书/钉钉/Slack 双向 IM 审批网关与多节点 HA 控制面）见 [38-enterprise-connectors-v2-ha-oidc-im-spec.md](../../docs/design_doc/38-enterprise-connectors-v2-ha-oidc-im-spec.md)；FDE 5 阶段交付工作台与 `fde_plugin.v1` 外置边界拓展插件 SPI 见 [39-fde-delivery-workbench-and-plugin-spi-spec.md](../../docs/design_doc/39-fde-delivery-workbench-and-plugin-spi-spec.md)；数字员工 CEO/HR/Self 三视角闭环（ROI 经济账、HR 人才漏斗与 PIP、零 Token 证据锚定自省与 `body_brief` 承诺注入）见 [40-digital-employee-ceo-hr-self-retro-spec.md](../../docs/design_doc/40-digital-employee-ceo-hr-self-retro-spec.md)；全栈零 Token Issue 自进化飞轮 v2（8 类硬摩擦、分母基线、隔离 `<=2KiB` 润色包、冷却/回归账本与二次验毒提单）见 [41-distributed-digital-employee-issue-flywheel-v2-spec.md](../../docs/design_doc/41-distributed-digital-employee-issue-flywheel-v2-spec.md)。
18. **热路径反射优先与零死水原则（Reflex-First Activation & Zero-Dead-Water，Wave 6，对齐 [37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md](../../docs/design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md)）**:
    - 严禁继续堆砌“只在冷门 CLI / 单元测试存在、日常热路径静音”的死水功能；所有安全与治理能力必须通过零 Token 确定性反射总线 `src/hooks/reflex_bus.rs` 接线至 `PreTool` / `SessionStart` 热路径（只读快路径 O(1) 零 DB 零字节注入，写路径严格置于 `shell_guard` / `session_taint` 之后，`Allow` 严格 `+0` 注入字节）；
    - 每项 `FEATURE_CATALOG` 特征（27 项）必须给出 4 态 **`EvolutionAction`**（`keep` / `tune` / `wire` / `demote_or_retire`）并持续追踪整体**激活率**，优先清零 `harmful` 与 `uninstrumented` 积压后再规划新器官；
    - 班次交接与委派闭环（`src/body/employee_shift.rs`：`body emp card` / `shift-dispatch` / `shift-complete`）必须复用既有 `kernel_event_log`、`task_claim` `fencing_token`、`employee_lease` 与 `work_receipt` 自动验签，严禁新增 SQLite 表、顶层 MCP 工具或外部依赖。

---

## 二、项目目录结构与资产指引

| 路径 | 角色与用途 | 读写权限/规则 |
|---|---|---|
| `Cargo.toml`, `Cargo.lock` | Rust 依赖与工作空间配置（旗舰 root + `kernel/*` + `contrib/*` + `distributions/*`） | 引入新 crate 需考虑编译耗时与轻量化 |
| `kernel/` | 纯机制微内核底座（3 crates：`body-sdk` / `body-protocol` / `body-kernel`） | 单向依赖隔离，0 业务词污染（`make arch-check`） |
| `contrib/` | 独立周边扩展插件目录（13 个标准五件套模块，含 `obs_telemetry`、`mem_pg_tx`、`mem_seekdb`、`graph_relate` 与 `workforce_hr_adapter`） | 严格 `ext_<id>__*` 前缀、`body_module_magic!()` 与 `contrib/<ext>/tests/regress.rs` |
| `distributions/` | 多发行版组装入口（3 精简版：`kernel-minimal` / `aiops-probe` / `dba-sentinel`） | 精简版 0 DuckDB / 0 C++ 运行时依赖，内置 `self-check` |
| `scripts/arch_boundary_check.py` | 微内核防腐与 `contrib/` 五件套边界门禁脚本 | 纳管于 `make quality-gate` |
| `src/` | Rust 旗舰版源码目录（27 个顶层模块） | 旗舰业务实现与单元测试所在（`<1000L` / 模块） |
| ├── `src/config/` | 配置文件结构体与 `~/.agent-body/config.toml` 引导、参数校验 | 保持向后兼容 |
| ├── `src/preflight/` | 运行时环境与依赖完整性预检引擎 | 严格保障可移植部署与优雅降级 |
| ├── `src/storage/` | SQLite/PG/DuckDB 三引擎、66 核心方法 + 13 窄能力 SPI（含 `FactEdgeLookupStore`，另含 `AnalyticsProvider`）、33 张 SQLite 表（27 实表 + 6 FTS5 虚表）、`state_branch.rs` TTL CoW、`cold_export.rs` 与分域子模块 (`{init,assets,facts,memory,locks,audit,audit_projection,catalog_bench,events}.rs`) 及 `canonical.rs` | 任何表变更必须同步 schema |
| ├── `src/audit/` | 双域行为审计（`IN_AGENT`/`OUT_OF_AGENT`）、脱敏防洪与 AOPCC 自进化 | 写入严禁 Panic，强制脱敏 |
| ├── `src/body/` | Agent 本体中枢（`BodyManifest`、`<300 tok` 接力胶囊、五维稳态、`L0~L3` 包络、`ShadowAbEngine` `H1~H5` 自愈、`work_receipt.rs` 防篡改工单回执、`approval.rs` 载荷绑定审批、`perf/*`） | 严守脑体分离不内置 LLM 循环 |
| ├── `src/coordination/` | 多 Agent 协作锁中枢 (Port/Dir/File 互斥、TTL、WFG 死锁、Advisory Lock) | 跨 Agent 资源互斥保证 |
| ├── `src/fact/` | 宿主机客观事实图谱 (`KnowledgeGraphBuilder` 知识网络 + `KnowHowExtractor` L2 抽取 + 端口/Systemd/Cron) | 客观图谱抽取、原文锚定防幻觉与语义查询 |
| ├── `src/brief/` | 自适应情境组装引擎 (`BriefAssembler` + `OptimisticLeaseEngine`) | 意图驱动自适应情境裁剪与 AOPCC 租约 |
| ├── `src/placement/` | 8 大规范放置引擎与建议逻辑 (自演化学习) | 严格对齐 README 与放置规则 |
| ├── `src/scanner/` | 分级扫描器、纯 Rust 多模态 L1A (`multimodal`/`multimodal_ext`)、三通道魔数统一分类、`AssetSearchEngine` (Omni-RRF + `kv_filter`) | 深度递归、全链路脱敏、0 Panic 与阻断的核心 |
| ├── `src/env/` | 系统硬件规格、端口防撞、`/proc` 进程采集与白名单 GC | 过滤系统级底噪与端口冲突检测 |
| ├── `src/memory/` | 跨会话长期记忆、PG 事务级海马体 (`PgTxMemoryAdapter`/`SleepCompactionOrchestrator`/`FastWeightOrchestrator`) 与多适配器体系 (内置/pg_tx/PowerContext/Mem0/Letta) | 降级机制保障与写前脱敏 |
| ├── `src/watcher/` | inotify 监听器与变更同步流水线 | 300ms 防抖，同步 `changes` 表与写穿失效 |
| ├── `src/daemon/` | 常驻守护进程主循环与定时轮询、依赖预检 | 优雅信号捕获与 Systemd 托管 |
| ├── `src/links/` | 分层加权关联拓扑图、Mermaid 导出、断链审计与 CodeGraph 桥接 | AST 引用提取与宏微联邦 |
| ├── `src/changes/` | 变更历史回溯与 Agent 会话简报 | 生成开工 markdown |
| ├── `src/session/` | 会话绑定、完工结清与临时垃圾回收 | 会话生命周期自洁 |
| ├── `src/hooks/` | 脑体神经总线 (`bus/{mod,pipeline,types}.rs`)、多面连接器 (`connectors/{native,native_render,mcp_gateway,shim_lifecycle,shell_shim,shell_shim_rules}.rs`)、Wave 3/4 护栏与原语 (`loop_breaker.rs` / `verify_gate.rs` / `budget_guard.rs` / `session_taint.rs` / `idempotency_guard.rs` / `failure_taxonomy.rs`)、中间件 (`middleware/*`)、事件总线、`AutoSyncEngine`、客户端生成器、`TokenGuardEngine` 与 `OptimisticFailureDiagnoser` | POSIX 转义防注入、Fail-Closed 门禁与零残留 Shim |
| ├── `src/api/` | 47 个原生 MCP (JSON-RPC 2.0 stdio) 工具注册（含 4 领域拆分工具）与 Hook 门禁 | 必须与 CLI/Web 1:1:1 映射 |
| ├── `src/benchmark/` | 双轨/三轨实证 Benchmark `v4.1` 引擎（`W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4` + `PR-01~16` 账本） | 必须真机实测与 SHA-256 存证 |
| ├── `src/demo/` | 路演沙盒引擎（7 大黄金剧目、ROI 核算、`demo:*` 隔离） | 严禁假数据，必须真引擎实跑 |
| ├── `src/feedback/` | `user_feedback.md` 双向总账、`FreshnessReconciler`、`P1~P5` 五点对比自进化探针、Wave 3~6 与 RFC 42 `FEATURE_CATALOG`（27 项）/ `FeatureScorecard` / `EvolutionAction` 4 态动作 / 慢漂移告警 (`feature_scorecard{,_rules,_wave4,_wave5,_wave6}.rs`) | 探针自愈、反纸上谈兵裁决与反馈沉淀闭环 |
| ├── `src/platform/` | 跨平台原生探针 (Linux/macOS/Windows) | 解析函数纯函数跨平台编译 |
| ├── `src/mesh/` | 轻量多机联邦 HTTP Peer Mesh & `MeshEnvelope v1.0` | 写接口鉴权、HMAC 签名防重放与沙盒收件箱 |
| ├── `src/ecosystem/` | MCP/SKILL 目录、外部服务通讯录与 Context 防爆路由 | 严禁存明文密钥 |
| ├── `src/tui/` | 终端单屏实时看板 | 轻量 ANSI 交互刷新 |
| └── `src/web/` | 内嵌单二进制 HTTP/SSE、昼夜双主题 12 大顶层视图 / 16 大工作台 (`assets/{index.html,style.css,js/*.js}`, `parity_api/*`, `policy_guard.rs`) | 写端点与副作用查询强制鉴权/PDP 门禁，100% 黑白屏对齐 |
| `EVOLUTION_GUIDE.md` | 双引擎自进化手册、零重扫演进活地图与 10 大场景变更触点矩阵 | 新会话 `Tier-0` 必读入口 |
| `INSTALL.md` | 生产安装、依赖矩阵、Docker 与 Systemd 部署指南 | 与 `preflight` 保持事实对齐 |
| `ISSUE.md` | 未来演进与待探讨 ISSUE 总账 | 与 Roadmap 及反馈总账协同 |
| `user_feedback.md` | 主理人与 Agent 实际使用体验与探针自上报总账 | `body_feedback` 双向读写目标 |
| `docs/manual/` | 面向使用者与架构师的分卷深度技术手册 (01~10) | 保持与代码演进实时同步 |
| `docs/src_doc/` | 开发者指南、产品边界治理、活跃演进路线图与历史 `archive/` | 任务流转枢纽，统一 kebab-case |
| `docs/design_doc/` | 架构设计文档闭环交付件 (01~37，含 CLI 参数模块 `src/cli_wave4_args.rs` / `src/cli_wave5_args.rs` / `src/cli_emp_args.rs`) | 顶层架构事实依据，统一 kebab-case |
| `docs/idea_doc/` | 初始思考、方案推导与设计全过程长文 | 原始产品哲学思考沉淀 |
| `docs/markdown/` | 面向公众传播的技术长文与高保真 SVG 架构图 | 宣传与技术分享沉淀 |
| `skills/` | 本项目内置技能库 (`developer`, `doc-writer`, `guide`, `citizen-align`, `retrospective`, `evolution-radar`, `fde-onboarder`, `agent-body-issue-reporter`) | 指导 Agent 认知、迭代、文档对齐、FDE 交付、Issue 飞轮、复盘沉淀与演进雷达 |

---

## 三、持续迭代标准工作流（五步法）

当被要求增加功能、修复缺陷或重构时，Agent 必须按以下标准闭环流程推进：

```mermaid
flowchart TD
    A["步骤 1: 需求对齐与设计查验<br/>(核对 design_doc 与 README)"] --> B["步骤 2: 任务拆解与断点登记<br/>(更新 docs/src_doc/roadmap-endgame-m0-m4.md)"]
    B --> C["步骤 3: 串行编码与单元测试驱动<br/>(TDD + cargo test 局部验证)"]
    C --> D["步骤 4: 编译检查与全量回归<br/>(workspace 测试全绿 + release 构建)"]
    D --> E["步骤 5: 文档同步与交付三段式小结<br/>(更新手册/README + 状态标记)"]
```

### 步骤 1: 需求对齐与设计查验
1. 检查用户的需求是否符合第一节的“核心信条与设计红线”。
2. 查阅 `docs/design_doc/` 中对应章节（如 API 规范查 [06-api-spec.md](../../docs/design_doc/06-api-spec.md)，数据模型查 [07-data-model.md](../../docs/design_doc/07-data-model.md)，图智能查 [08-graph-intelligence.md](../../docs/design_doc/08-graph-intelligence.md) 与 [14-graph-intelligence-and-mesh-protocol-spec.md](../../docs/design_doc/14-graph-intelligence-and-mesh-protocol-spec.md)，AOPCC 并发策略查 [15-adaptive-optimistic-pessimistic-concurrency-spec.md](../../docs/design_doc/15-adaptive-optimistic-pessimistic-concurrency-spec.md)，双域审计与自进化查 [16-dual-domain-audit-and-self-evolution-spec.md](../../docs/design_doc/16-dual-domain-audit-and-self-evolution-spec.md)，Agent 本体与跨大脑连续性查 [17-agent-embodiment-and-continuity-spec.md](../../docs/design_doc/17-agent-embodiment-and-continuity-spec.md)，Wait Events 与内生性能体检诊断查 [18-wait-events-and-awr-perf-diagnostics-spec.md](../../docs/design_doc/18-wait-events-and-awr-perf-diagnostics-spec.md)，微内核与周边插件架构查 [20-plugin-microkernel-architecture-spec.md](../../docs/design_doc/20-plugin-microkernel-architecture-spec.md)，全栈可观测闭环查 [21-observability-and-telemetry-spec.md](../../docs/design_doc/21-observability-and-telemetry-spec.md)，PostgreSQL 事务级海马体方案 A→B 查 [22-pg-tx-memory-spi-a-to-b-spec.md](../../docs/design_doc/22-pg-tx-memory-spi-a-to-b-spec.md)，超集检索与 DB 模糊索引查 [23-superset-search-and-db-fuzzy-spec.md](../../docs/design_doc/23-superset-search-and-db-fuzzy-spec.md)，脑体神经总线与多面连接器架构 RFC 查 [24-brain-body-bus-and-connectors-spec.md](../../docs/design_doc/24-brain-body-bus-and-connectors-spec.md)，Wave 3 反纸上谈兵与数字员工护栏查 [25-digital-employee-wave3-anti-vaporware-spec.md](../../docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md)，Wave 4 企业级数字员工工作流与反虚胖校准查 [26-digital-employee-wave4-enterprise-workflow-spec.md](../../docs/design_doc/26-digital-employee-wave4-enterprise-workflow-spec.md)，现实与行动代数及零编译四槽位基因包查 [27-reality-action-algebra-and-gene-packs-spec.md](../../docs/design_doc/27-reality-action-algebra-and-gene-packs-spec.md)，`body_state` Schema 渐进式减税与拆分 RFC 查 [28-body-state-schema-slimming-rfc.md](../../docs/design_doc/28-body-state-schema-slimming-rfc.md)，`/api/v1/sessions/*` 响应信封统一查 [29-sessions-envelope-unification.md](../../docs/design_doc/29-sessions-envelope-unification.md)）。
3. 如涉及新增数据表或字段，先在 `src/storage/schema.sql`、`src/storage/models.rs`、`src/storage/mod.rs` 设计对齐。

### 步骤 2: 任务拆解与断点登记（严禁大步跨越）
1. 将大任务拆解为粒度在 30 分钟以内的原子任务（如：数据模型扩展 -> 核心算法实现 -> MCP 工具注册 -> CLI 命令暴露 -> 单元测试）。
2. 在 `docs/src_doc/roadmap-endgame-m0-m4.md` 中追加或认领任务，标记当前正在进行的任务为 `⏳ 进行中`。
3. 确保任何环节遭遇会话重置或中断，后续 Agent 只需读取该状态表即可瞬间无缝续传。

### 步骤 3: 串行编码与测试驱动
1. **测试先行或同步编写**:
   - 存储层新增方法 -> 在 `src/storage/mod.rs` 的 `tests` 模块编写单元测试；
   - 引擎新增逻辑 -> 在对应子模块内编写 `tests`；
   - MCP 工具扩展 -> 在 `src/api/mcp.rs` 测试 JSON-RPC 解析与工具调用。
2. **环境路径提醒**:
   - 确保 Rust 工具链在 PATH 中，执行命令时可前置环境变量：
     `export PATH="$HOME/.cargo/bin:$PATH"`
   - 运行针对性测试：`cargo test <module_name>::tests` 或 `cargo test -p <crate_name>`。

### 步骤 4: 编译检查与全量回归
1. 运行主工作区单元与集成测试（推荐设置 `RUST_TEST_THREADS=1` 避免微基准 CPU 争抢）：
   ```bash
   export PATH="$HOME/.cargo/bin:$PATH" && RUST_TEST_THREADS=1 cargo test --workspace
   ```
   **门禁要求**: 主工作区测试**全部 `ok`**（含根包、`kernel/*` 及 `contrib/{mem_pg_tx,graph_relate}`，最新测试总数以 `make evolution-check` / `EVOLUTION_GUIDE.md` `verified_tests` 为准），0 failed；`Cargo.toml` 中 `workspace.exclude` 解耦的其余 9 项周边扩展与 3 个 `distributions/*`（`kernel-minimal` / `aiops-probe` / `dba-sentinel`）通过 `make check-extensions` 按需校验；改动 Web/Schema/API 时追加通过 `make verify-webui`（Playwright 工作台 + 老库无损迁移 E2E）。
2. 运行 release 生产构建（旗舰版与精简发行版按需编译）：
   ```bash
   export PATH="$HOME/.cargo/bin:$PATH" && cargo build --release
   # 零 C++/DuckDB 精简发行版按需构建与自检（distributions 独立于主工作区）：
   cargo build --release --manifest-path distributions/kernel-minimal/Cargo.toml --target-dir target
   cargo build --release --manifest-path distributions/aiops-probe/Cargo.toml --target-dir target
   cargo build --release --manifest-path distributions/dba-sentinel/Cargo.toml --target-dir target
   ./target/release/agent-body-probe self-check
   ```
   **门禁要求**: 编译无 error，旗舰产物位于 `target/release/agent-body`，精简探针产物位于 `target/release/agent-body-probe`（`< 12 MB`）。
3. 冒烟运行验证命令：
   ```bash
   ./target/release/agent-body status
   ./target/release/agent-body brief
   ./target/release/agent-body links audit
   ```

### 步骤 5: 文档同步与交付小结
1. 优先运行 `make citizen-impact` 获取精准受影响的 **16 类一等公民** 列表（涵盖 Rustdoc/源码注释、`tests/`、CLI `--help`、MCP/Web、`config.example.toml`、`schema*.sql`、Benchmark/PR 账本、`docs/manual/`、`docs/design_doc/`、`docs/releases/`、`docs/markdown/`、`skills/`、`presentation/` 等），逐项核对补齐，禁止只改部分文档。
2. 凡新增或调整 CLI / MCP 工具，同步更新 [docs/manual/03-cli-reference.md](../../docs/manual/03-cli-reference.md)、[docs/manual/04-mcp-integration.md](../../docs/manual/04-mcp-integration.md)、[docs/manual/09-hooks-integration.md](../../docs/manual/09-hooks-integration.md) 与 [docs/src_doc/progress.md](../../docs/src_doc/progress.md)。
3. 凡新增或调整配置项、`tests/*.rs` 或 `contrib/`，同步对齐 `config.example.toml`、`INSTALL.md`、`docs/src_doc/development.md` 与 `EVOLUTION_GUIDE.md`，并确保 `make citizen-audit` 9 项交叉审计（`CC-1~CC-9`）全绿。
4. 更新 Roadmap 中的任务状态为 `✅ 已完成`，并记录完成时间。
5. 按照“digoal德哥”三段式交付格式向用户汇报：
   - **文件路径**: 改动和新建的文件列表。
   - **做了什么**: 核心逻辑与功能演进。
   - **验证与下一步建议**: 包含测试用例通过数、编译耗时以及下一步规划。

---

## 四、常见场景与标准模板（Cookbook）

### 场景 A: 新增一个 MCP 宿主感知工具
1. 在 `src/api/mcp_schemas.rs`、`src/api/mcp_schemas_ops.rs` 或 `src/api/mcp_schemas_domains.rs` 中追加工具/领域 action 定义，给出清晰的 `description` 与 JSON Schema 参数校验（领域工具须严守 `dev`/`ops` `<= 4075 B`）。
2. 在 `src/api/mcp_tools/mod.rs` 及其子模块（`core_handlers.rs` / `infra_handlers.rs` / `body_handlers.rs` / `body_state_handlers.rs` / `memory_gov_handlers.rs`）中注入执行代码（必填参数缺失须显式返回错误，禁止静默降级）。
3. 在 `src/cli_args.rs`、`src/cli_subcommands.rs`、`src/cli_subcommands/{data,ops}.rs` 与 `src/cli_handlers/` 及 `src/web/` (`server.rs` + `parity_api/`) 保持 1:1:1 对等支持。
4. 运行 `cargo test --test mcp_all_tools_e2e` 与 `cargo test --test web_full_e2e` 确保全矩阵 E2E 与 Parity 契约全绿。

### 场景 B: 扩展图智能与依赖推演规则
1. 修改 `src/links/` 中的正则与语义提取器（支持新的语言或框架，如 Java、Go import 语法）。
2. 在 `src/links/audit.rs` 补充针对新型挂载资产的可用性探针（如 Unix Domain Socket、自定义 Health Check 接口）。
3. 运行 `cargo test links::tests` 确保通过单测。

### 场景 C: 扩展扫描策略或放置规则
1. 修改 `src/storage/schema.sql` 初始插入的预置规则（`INSERT OR IGNORE INTO placement_rules ...`）。
2. 在 `src/placement/mod.rs` 中调整评分与推荐优先级匹配算法。
3. 运行 `cargo test placement::tests` 验证不会对既有工作区规则产生回退断言。

### 场景 D: 新增或修改表结构 / 字段（老库无损升级红线）
1. 同步更新 `src/storage/schema.sql`、`src/storage/pg_schema.sql`、`src/storage/duckdb_schema.sql`、`src/storage/models.rs` 与 `src/storage/spi.rs`。
2. 在 `src/storage/sqlite_provider/schema_reconcile.rs` 补齐事务式老库列改名/补列及 FTS5 同步校验逻辑，并在 DuckDB/PG provider 补齐对应旧列兼容迁移。
3. 在 `tests/schema_migration_regression.rs` 新增老库升级回归测试，运行 `cargo test --test schema_migration_regression && cargo test --test storage_spi_contract && make verify-webui`。

---

## 五、自检 Checklist（提交前必查）

- [ ] 是否在任务开始前已将任务标记为 `⏳ 进行中`？
- [ ] 代码中是否存在对黑名单目录进行深度递归扫描的风险？
- [ ] **安全自检（规约 #19 & #24）**：新增采集/记忆/变更/跨机对话路径是否经过 `SecretRedactor` 脱敏与 `PromptInjectionScanner` 检查？新增 Web 写端点是否已接入 `check_auth`？Mesh 协同是否校验证书/HMAC 签名、防重放与 `~/.agent-body/mesh_inbox/` 沙盒？Hook 命令插值与导出路径是否已防注入与防目录穿越？
- [ ] **图谱分级自检（规约 #5 & #23）**：新增图谱连边是否已明确标注 `evidence_tier`（`L1_EXPLICIT`/`L2_STRUCTURAL`/`L3_SEMANTIC`）、方向语义与合法权重，避免语义边伪装物理硬依赖？
- [ ] **并发模式自检（规约 #8 & #25）**：涉及高危/写共享/绑定端口是否坚守悲观门禁？可逆/客户端连接等高频路径是否支持消费开工乐观租约直行并由 `post_tool_call` 兜底碰壁自愈？
- [ ] **双域审计自检（规约 #4, #8, #18, #22 & #26）**：新增 `IN_AGENT` 工具/Hook/Web 写操作或 `OUT_OF_AGENT` 守护巡检/GC/修复/写穿动作是否已写入脱敏 `audit_events` 并携带 `before_after_delta` 与 `evidence_sha256`？被动 `Watcher` 事件是否已防洪折叠？
- [ ] **本体边界与命名兼容自检（规约 #2 & #27）**：是否严守脑体分离不内置业务 LLM 规划循环？自治行为是否遵守 `L0~L3` 权限包络（不越权执行 `L2/L3`）？对外叙事升级为「Agent 本体」的同时，是否保证 `agent-body` / `body_*` / `~/.agent-body/` 100% 向后兼容？
- [ ] 新增的字段和表结构是否已在 `schema.sql`/`pg_schema.sql`/`duckdb_schema.sql`、`models.rs`、`spi.rs` 保持同步，并在 `src/storage/sqlite_provider/schema_reconcile.rs` 与 `tests/schema_migration_regression.rs` 覆盖老库无损迁移？
- [ ] **新增外部依赖或环境假设时，是否已同步在 `INSTALL.md` 说明并在 `src/preflight/mod.rs` 中增加预检探针？**
- [ ] 是否运行 `make citizen-impact` 按 16 类一等公民图谱完成了毛细血管传导，并通过 `make quality-gate`（7 项：`evolution-check` + `citizen-audit` 9 项动态交叉审计含 `CC-9_feature_scorecard_coverage` + `arch-check` 防腐边界 + `lint-panic` + `lint-hygiene` 位置无关/`>1000L` 清零/`let _ = <= 15`/`18/18 WaitEventId` + `lint-strict` 零警告编译 + `verify-tooling` 工具链单测）与 `RUST_TEST_THREADS=1 cargo test --workspace`（全绿，计数以 `make evolution-check` / `EVOLUTION_GUIDE.md` 为准）？改动 Web/Schema/API/演说时是否已通过 `make verify-webui` 与 `make verify-decks`？
- [ ] **活体治理与 PDP 门禁自检**：新增或修改 9 大活体治理能力/路由时，是否已接入 `src/web/policy_guard.rs`（含副作用 GET 鉴权与 L1/L2/L3 PDP 评估），并通过 `python3 scripts/verify_webui_e2e.py --mode both`（当前 14 个 JS 模块 `01_core.js`..`14_workforce_reviews.js`，覆盖 `[0/12]`..`[12/12]` 与 `[13/13]`，含 `07_fact_manual.js`、`08_memory_override.js`、`10_fde_roles.js`..`14_workforce_reviews.js`）？
- [ ] **可观测先行自检（Rule #16）**：新增特性是否已登记 `FEATURE_CATALOG`（非空 `primary_kpi` / `counter_metric` / `min_sample_size > 0` 与 6 态裁决合约）并通过 `CC-9_feature_scorecard_coverage`？
- [ ] **二进制位置无关与发版一致性自检（规约 #11 & #28）**：生产路径是否 0 处 `env!("CARGO_MANIFEST_DIR")`？改名/核心修复提交后是否已重编安装 `make restart` 并核验 `agent-body --version` hash 与 `HEAD` 一致且 `DQ5 >= 98%`？
- [ ] 是否执行了 `agent-body preflight` 验证环境诊断通过？
- [ ] 是否执行了 `cargo build --release` 并且生成了可执行文件？
- [ ] 相关的文档（`docs/src_doc/product-manual.md` / `INSTALL.md` / `docs/src_doc/roadmap-endgame-m0-m4.md`）是否已同步刷新？
- [ ] 工作区改动是否已通过 `make sync-mirror`（`rsync -a --delete --exclude 'target/'`）镜像同步至 `~/new/shared_git/agent-body`？
- [ ] 是否给出了清晰规范的 Git Commit 建议？
