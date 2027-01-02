# Agent Body — 自进化工程手册与零重扫演进活地图 (`EVOLUTION_GUIDE.md`)

<!-- MANIFEST: modules=27 mcp_tools=47 spi_methods=66 tables=33 workloads=22 micro=6 dq=12 pr_rules=16 kernel_crates=3 contrib_exts=13 distributions=3 verified_tests=1781 -->

> **核心定位（解决 ISSUE #17 / #22 / #26 / #52）**：同时统筹 Agent Body 的**运行时自进化飞轮**与**工程态零重扫演进闭环**——让任何新接手的 AI Agent 或开发者在不重复扫描全仓源码与 70+ 份历史阶段文档的前提下，**2 轮以内**完成需求定位、变更触点锁定、无损升级校验与高质量交付。

---

## 一、双引擎自进化全景架构

Agent Body 的自进化不是抽象口号，而是由**运行时数据自愈飞轮**与**工程态零重扫确定性门禁**咬合而成的双闭环系统：

```mermaid
flowchart LR
    subgraph RUNTIME["引擎 1 · 运行时自进化飞轮 (Runtime Self-Evolution)"]
        direction TB
        R1["写穿保鲜与无损自愈<br/>(FreshnessReconciler + schema_reconcile.rs<br/>FTS5 脱同步重建 + WAL 64MB 控容)"]
        R2["五点探针与双域审计<br/>(P1~P5 对比探针 + IN_AGENT / OUT_OF_AGENT<br/>60s 防洪折叠 + before_after_delta)"]
        R3["经验收敛与 A/B 证伪<br/>(AOPCC 租约滑窗升降级 + PlacementLearner<br/>ShadowAbEngine H1~H5 写穿自愈)"]
        R4["反馈总账与记忆沉淀<br/>(FeedbackEngine 去重写入 user_feedback.md<br/>已验证经验晋升长期记忆)"]
        R1 --> R2 --> R3 --> R4 --> R1
    end

    subgraph ENG["引擎 2 · 工程态零重扫自进化 (Engineering Self-Evolution)"]
        direction TB
        E1["Tier-0 零重扫开工<br/>(本文件 + 最新路线图 + evolution-check<br/>+ codegraph explore)"]
        E2["16 类一等公民 O(1) 传导<br/>(make citizen-impact 锁定毛细血管<br/>0 Panic / <1000L / kernel 防腐)"]
        E3["7 项门禁 + 全栈回归<br/>(make quality-gate [含 citizen-audit]<br/>+ 1781 tests + verify-webui/decks)"]
        E4["发版对账与一等公民齐平<br/>(make restart + git_hash 核验<br/>feedback reconcile DQ5>=98% + sync-mirror)"]
        E1 --> E2 --> E3 --> E4 --> E1
    end

    R4 ==>|"暴露真痛点 CON/BENCH/REQ"| E1
    E4 ==>|"固化新探针/Schema/Benchmark v4.1"| R1
```

> **终局罗盘 v2 · 产品自进化可观测性支线（`evolution_obs` / `v2_endgame`）**：在零新增 SQLite 表（`33`）、零新增 SPI（`66` 核心）、零新增 MCP 工具（历史基线 `43`，当前 `v1.5.1` 含 RFC 28 四领域拆分共 `47`）约束下，复用 `kernel_event_log`（stream `"hook_telemetry"` 与 `"evolution_obs"`）建成 `src/hooks/telemetry_sink.rs` + `src/feedback/product_evolution{,_moats,_ops}.rs`——采用 **`v2_endgame`** 评分模型（旧快照标记 **`v1_claims`**，跨模型差分置 `model_changed: true` 并附 `comparison_note` 抑制误报回归）：**4 大加权支柱**（象限 B `35%`：`B1~B4`；象限 C `40%`：`C1~C4`，含剔除编译/测试退出的去噪 `C4_AOPCC_TRUE_RECOVERY` 与 120s 下一跳验证；象限 A `15%`：`A1_TRANSITIONAL_TOKEN_ROI` 边际 `<5%` 标 `SUNSET`；底盘门槛 `10%`：`R1_BENCHMARK_AND_RUNTIME_FLOOR` `Miss` 扣 `-10.0`）+ **Layer 0 反指标护栏**（`G1_KV_CACHE_WRITE_SPIKE` / `G2_OVER_DISTILL_FALLBACK` / `G3_FALSE_BLOCK_OVERRIDE`，触发即封顶 `"degraded"` 并插入 `P0 FIX_DEBT`）+ **4 类决策队列**（`FIX_DEBT`/`ACTIVATE`/`INVEST`/`SUNSET`）。后台巡检步骤 `7.8` 每 `6h` 自动快照，暴露 1:1:1 接口（`agent-body body evolution` / `body_state(action="evolution_obs"|"evolution_snapshot")` / `/api/v1/body/evolution`）及 **6 项 Prometheus 指标**；同时 `backfill_multimodal_assets` 已升级为 SQLite path-only 快路径（避免 `feedback reconcile` 误加载大体积 `content_text` + `desc_kv`）。

---

## 二、零重扫 5 分钟开工协议（必读 SOP）

任何新会话接手研发、排障或文档迭代，**严禁全仓 `grep` 或通读历史归档 `roadmap-phase*.md`**，必须按以下 3 步在 2 轮内进入实施：

1. **只读 `Tier-0` 入口（仅 2 份文档）**：
   - 本文件 `EVOLUTION_GUIDE.md`（架构锚点 + 10 大场景变更触点矩阵 + 模块/测试坐标）；
   - 当前唯一活跃路线图 [docs/src_doc/roadmap-endgame-m0-m4.md](docs/src_doc/roadmap-endgame-m0-m4.md)（Phase100 为实现台账）（Phase 99 信任收敛与运行时正确性基线见 [docs/src_doc/roadmap-phase99.md](docs/src_doc/roadmap-phase99.md)；历史 Phase 98 机制级随机实验见 [docs/src_doc/roadmap-phase98.md](docs/src_doc/roadmap-phase98.md)；历史 Phase 97 随机化对照组见 [docs/src_doc/roadmap-phase97.md](docs/src_doc/roadmap-phase97.md)；历史 Phase 96 本体净值账见 [docs/src_doc/roadmap-phase96.md](docs/src_doc/roadmap-phase96.md)；历史 Phase 95 本体净贡献趋势见 [docs/src_doc/roadmap-phase95.md](docs/src_doc/roadmap-phase95.md)；历史 Phase 94 处方归因 DiD 净贡献见 [docs/src_doc/roadmap-phase94.md](docs/src_doc/roadmap-phase94.md)；（历史 Phase 93 画像快照基线与劣化告警见 [docs/src_doc/roadmap-phase93.md](docs/src_doc/roadmap-phase93.md)；Phase 92 处方疗效度量见 [docs/src_doc/roadmap-phase92.md](docs/src_doc/roadmap-phase92.md)；Phase 91 Eagle 处方回灌闭环见 [docs/src_doc/roadmap-phase91.md](docs/src_doc/roadmap-phase91.md)；Phase 90 Eagle 效能画像与浪费点归因见 [docs/src_doc/roadmap-phase90.md](docs/src_doc/roadmap-phase90.md)；Phase 89 活跃会话 Top-N 排行 + 实时洞察见 [docs/src_doc/roadmap-phase89.md](docs/src_doc/roadmap-phase89.md)；Phase 88 工具耗时画像 Top-N 与跨 Agent P95 趋势见 [docs/src_doc/roadmap-phase88.md](docs/src_doc/roadmap-phase88.md)；Phase 87 实时会话活动可视化见 [docs/src_doc/roadmap-phase87.md](docs/src_doc/roadmap-phase87.md)；Phase 86 见 [docs/src_doc/roadmap-phase86.md](docs/src_doc/roadmap-phase86.md)；Phase 85 见 [docs/src_doc/roadmap-phase85.md](docs/src_doc/roadmap-phase85.md)；Phase 84 `ISSUE #58` 多客户端 Hook 矩阵同步 + 离线 Transcript 回放 A/B Benchmark 见 [docs/src_doc/roadmap-phase84.md](docs/src_doc/roadmap-phase84.md)；Phase 83 `token-audit` 与动态水位见 [docs/src_doc/roadmap-phase83.md](docs/src_doc/roadmap-phase83.md)；Phase 82 `Session Read Ledger` × 结构骨架见 [docs/src_doc/roadmap-phase82.md](docs/src_doc/roadmap-phase82.md)；Phase 81 Rust 单入口 Hook 统一与命令蒸馏见 [docs/src_doc/roadmap-phase81.md](docs/src_doc/roadmap-phase81.md)；Phase 80 Token 守卫见 [docs/src_doc/roadmap-phase80.md](docs/src_doc/roadmap-phase80.md)；Phase 79 超集检索见 [docs/src_doc/roadmap-phase79.md](docs/src_doc/roadmap-phase79.md)；PG 事务海马体方案 A→B 见 [docs/src_doc/roadmap-phase76-78.md](docs/src_doc/roadmap-phase76-78.md)；已完成基线见 [docs/src_doc/roadmap-phase75.md](docs/src_doc/roadmap-phase75.md) 与 [docs/src_doc/progress.md](docs/src_doc/progress.md)）。
2. **运行 O(1) 实时架构快照与一等公民变更路由（`<100ms`，禁止手工扫全仓）**：
   ```bash
   # 看全局计数与漂移校验
   make evolution-check
   # 改完代码后一键路由受影响的毛细血管与最小验证命令（替代全仓扫描，省 90%+ Token）
   make citizen-impact
   # 执行 16 类一等公民 8 项动态交叉审计（CC-1 ~ CC-8）
   make citizen-audit
   ```
3. **查源码符号优先用 CodeGraph**：
   ```bash
   codegraph explore "<SymbolOrFile>"
   # 源码改动收口后刷新符号地图：make codegraph
   ```

### 一等公民 16 维全景图谱（四圈层 × 战略到毛细血管）

> **治理核心哲学**：改代码/改战略就像公司下发指令，必须从 `Ring 1` 源码契约精准穿透 `Ring 4` 对外认知毛细血管——**不靠人脑记忆、不靠高成本全仓 `grep`、全靠确定性路由 + 动态交叉门禁**：

| 圈层 | 编号 | 一等公民类别 | 真相源与关键落点 |
|:---:|:---:|---|---|
| **Ring 1 · 内核与契约源头** | **C01** | 源码内联注释、Rustdoc 与错误消息 | `src/lib.rs` (`//!`) · 各引擎 Rustdoc (`ledger.rs`/`probes.rs`/`types.rs`) |
| | **C02** | 四类多层次测试套件 | `tests/*.rs` (`36` 集成/契约/PG18压测/E2E) · `tests/real_tasks/` · `contrib/*/tests/regress.rs` · Playwright E2E |
| | **C03** | CLI 命令树与 `--help` 文本 | `src/main.rs` · `src/cli_args.rs` · `src/cli_subcommands.rs` · `src/cli_subcommands/{data,ops}.rs` · `src/cli_handlers/*` |
| | **C04** | MCP Schema、Web API、Parity 与 UI | `src/api/mcp_schemas*.rs` · `src/web/{server.rs,parity_api/*,assets/*}` |
| | **C05** | 配置模板、环境变量与部署清单 | `config.example.toml`（与 `src/config/types.rs` 逐字段对齐）· `Dockerfile` · `docker-compose.yml` · `Makefile` |
| | **C06** | 三后端存储 Schema 与无损迁移 | `src/storage/{schema,pg_schema,duckdb_schema}.sql` · `schema_reconcile.rs` · `contrib/mem_pg_tx/src/schema.rs` |
| **Ring 2 · 自动化验证与门禁** | **C07** | 三轨实证 Benchmark 与 PR 账本 | `src/benchmark/{mod,dq,provenance,ledger}.rs` · `workloads/*` |
| | **C08** | 7 项确定性质量门禁与 CI/CD | `evolution_manifest.py` · `citizen_sync.py` · `arch_boundary_check.py` · `code_hygiene.py` · `package_release.py` · `verify_release.py` · `real_task_eval.py` · `tests/real_tasks/test_tooling.py` · `.github/workflows/{ci,release}.yml` |
| | **C09** | 自进化活地图与 CodeGraph 索引 | `EVOLUTION_GUIDE.md`（`<!-- MANIFEST: -->` + 矩阵）· `.codegraph/codegraph.db` |
| **Ring 3 · 工程知识与操作手册** | **C10** | 架构规格书与产品边界准则 | `docs/design_doc/05~24` · `docs/src_doc/product-boundaries-and-governance.md` |
| | **C11** | 需求账、体验总账与活跃路线图 | `ISSUE.md` · `user_feedback.md` · `docs/src_doc/roadmap-endgame-m0-m4.md` · `progress.md` |
| | **C12** | 开发指南、安装手册与三视角指南 | `docs/src_doc/development.md` · `INSTALL.md` · `docs/arch/01~03` |
| | **C13** | 10 卷官方使用手册与总索引 | `docs/README.md` · `docs/src_doc/product-manual.md` · `docs/manual/README.md` + `01~10` |
| **Ring 4 · 对外阵地与智能体认知** | **C14** | 项目总门面与版本发版说明 | `README.md` · `docs/releases/README.md` · `docs/releases/vX.Y.Z.md` |
| | **C15** | Agent 内置技能包 (`SKILL.md`) | `skills/agent-body-{developer,doc-writer,guide,citizen-align,retrospective,evolution-radar}/SKILL.md` |
| | **C16** | Decks-as-Code 演说、长文与 SVG | `scripts/{deck_engine,deck_visuals,build_*}.py` · `presentation/*.html` · `docs/markdown/{why-*,svg/architecture.svg}` |

### 高效率 × 高质量：O(1) 增量交叉对齐四步工作法

1. **动态 SSoT（一次定义、处处派生）**：所有可计算数字（模块/工具/SPI/表/Workload/DQ/PR/Contrib/Test 总数与版本号）由 `evolution_manifest.py` 从源码实时提取；`scripts/build_*.py`、`deck_engine.py`、`deck_visuals.py` 一律读取 Manifest，严禁手写“旧版 Bench 版本 / 旧测试总数”类静态孤立数字。
2. **增量变更路由（`make citizen-impact`）**：编码或修改设计后立即执行 `make citizen-impact`（基于 `git diff` 匹配申报式路径规则，`<100 ms`），直接列出**需要补齐的毛细血管清单**和**最小精准验证命令**，彻底告别高消耗、易遗漏的“盲目全仓扫描”。
3. **L1 / L2 / L3 分级传导节奏**：
   - **`L1 微改`**（纯内部实现/Bugfix）：跑 `citizen-impact` 命中测试 + `C01` 注释/`C02` 单测即可；
   - **`L2 特性接口`**（改参数/配置/CLI/MCP/Web/测试）：同步 `C03~C05` + `C13` 手册 + 对应集成测试；
   - **`L3 里程碑全栈`**（改 Schema/Benchmark/Contrib/发版）：全量刷新 `C01~C16`（含 `C14` Release Notes、`C15` SKILL、`C16` 演说 HTML 与 `architecture.svg`）。
4. **8 项交叉自动门禁（`make citizen-audit`，已并入 `make quality-gate`）**：动态校验全毛细血管 Bench/计数零漂移 (`CC-1`)、`config.example.toml` 字段零缺失 (`CC-2`)、`tests/*.rs` 文档全登记 (`CC-3`)、Rustdoc/注释鲜活 (`CC-4`)、演说脚本零硬编码 (`CC-5`)、发版说明/长文/SVG/边界同步 (`CC-6`)、注册路径全有效 (`CC-7`) 与跨平台构建/Skills 防漂移 (`CC-8`)。

### 文档三级分层与禁扫令 (Document Tiering)

| 层级 | 文档集合 | 阅读规则 |
|:---:|---|---|
| **`Tier-0`** | `EVOLUTION_GUIDE.md` + 唯一活跃 `docs/src_doc/roadmap-endgame-m0-m4.md` | **每次新会话必读** |
| **`Tier-1`** | `docs/design_doc/05~24`、`docs/manual/01~10`、`docs/src_doc/{development,progress}.md`、`user_feedback.md`、`ISSUE.md` | **按变更场景精准跳读** |
| **`Tier-2`** | `docs/src_doc/archive/`、`docs/src_doc/roadmap-phase52..75.md`、`docs/design_doc/review*.md`、`docs/retrospective/` | **历史冻结；复盘任务按需精准读取，常规迭代禁止全量扫描** |

---

## 三、10 大高频演进场景 O(1) 变更触点矩阵 (Change-Impact Matrix)

> 遇到以下任何演进需求，直接按行锁定串行改点与必跑门禁，杜绝“漏改一端导致漂移或现网老库崩溃”：

| 演进场景 | 必改代码触点（按串行修改顺序） | 必改测试 / 门禁 / 文档触点 |
|---|---|---|
| **1. 新增 / 修改原生 MCP 工具或子动作** | 1. `src/api/mcp_schemas.rs` + `src/api/mcp_schemas_ops.rs` + `src/api/mcp_tools/*`<br/>2. `src/cli_args.rs` + `src/cli_subcommands.rs` + `src/cli_subcommands/{data,ops}.rs` + `src/cli_handlers/*` (含 `--help` 文本)<br/>3. `src/web/{server.rs,parity_api/*,assets/*}` (`parity/matrix`) | `tests/{mcp_all_tools_e2e,web_full_e2e,cli_e2e}.rs` + `make verify-webui` + `docs/manual/{03,04,08}` + `docs/design_doc/06-api-spec.md` + `make citizen-audit` |
| **2. 新增 / 修改数据库表、列或 FTS 索引** | 1. `src/storage/{schema,pg_schema,duckdb_schema}.sql` + `contrib/mem_pg_tx/src/schema.rs`<br/>2. `src/storage/sqlite_provider/schema_reconcile.rs`（老库无损补列/改名 + FTS5 自愈）<br/>3. `src/storage/{models,spi,migration}.rs` + `{sqlite,pg,duckdb}_provider/*` | `tests/{schema_migration_regression,storage_spi_contract,duckdb_integration}.rs` + `docs/design_doc/07-data-model.md` + `make citizen-audit` |
| **3. 新增 / 修改 Benchmark 负载 / DQ / PR 规则** | 1. `src/benchmark/{mod,micro,dq,provenance,ledger,report,competitors}.rs` & `workloads/*`<br/>2. `src/cli_args.rs` (`bench` help) + `src/feedback/probes.rs` + `src/benchmark/ledger.rs` (注释) | `tests/benchmarks.rs` + `docs/design_doc/10-benchmark-spec.md` + `docs/manual/10-benchmark-and-roi.md` + `docs/markdown/{why-*,svg/architecture.svg}` + 重生成演说 HTML |
| **4. 新增 / 修改安全脱敏与 Pre-Hook 门禁** | 1. `src/scanner/redactor.rs` (`SecretRedactor` / `PromptInjectionScanner`)<br/>2. `src/api/hooks.rs` (`pre_tool_call`) + `src/hooks/dispatcher.rs` + `src/web/server.rs` (`check_auth`) | `W11` + `DQ4` + `docs/design_doc/11-security-spec.md` + `docs/src_doc/product-boundaries-and-governance.md` |
| **5. 新增 / 修改资产放置规约** | 1. `src/storage/schema.sql` (`placement_rules` 预置)<br/>2. `src/placement/{engine_v2,conventions,learner}.rs` | `src/placement/` 单测 + `README.md` 放置规范 |
| **6. 新增 / 修改宿主机物理事实探针** | 1. `src/fact/` (`capability`/`process_net`/`automation`/`knowledge_graph`) + `src/platform/`<br/>2. `src/brief/assembler.rs` (`Index-First`) + 对应 `contrib/probe_*` | `src/fact/` 单测 + `W1`/`W2`/`W8` Benchmark 回归 + `docs/arch/01~03` |
| **7. 新增 / 修改效能存证规则 `PR-XX`** | 1. `src/benchmark/{provenance,ledger}.rs`（`PR-XX` 枚举 + Rustdoc 注释）<br/>2. `src/cli_args.rs` + 对应 CLI/MCP/Web 入口埋点 | `src/benchmark/ledger.rs` 单测 + `docs/manual/10` + `docs/design_doc/10` + `make citizen-audit` |
| **8. 新增 / 修改配置项或外部依赖** | 1. `src/config/{types,mod}.rs` (`Config` + `validate()`)<br/>2. `config.example.toml` + `src/preflight/mod.rs` + `Dockerfile`/`docker-compose.yml` | `INSTALL.md` + `skills/agent-body-guide/SKILL.md` + `agent-body preflight` + `citizen-audit (CC-2)` |
| **9. 新增 / 修改微内核 SPI 或 `contrib/` 扩展与发行版** | 1. `kernel/body-{sdk,protocol,kernel}/src/`<br/>2. `contrib/<ext>/`（标准五件套）+ `distributions/{kernel-minimal,aiops-probe,dba-sentinel}/` | `make arch-check` + `RUST_TEST_THREADS=1 make test` + `docs/design_doc/{20,21,22}-*.md` + `docs/markdown/svg/architecture.svg` |
| **10. 升级自进化、演说、发版、长文或全栈门禁** | 1. `src/feedback/{mod,probes}.rs` + `src/audit/` + `src/body/`<br/>2. `scripts/{evolution_manifest,citizen_sync,code_hygiene,arch_boundary_check,build_*}.py` | `README.md` + `docs/releases/{README,v*}.md` + `docs/markdown/why-*` + `skills/*/SKILL.md` + `make quality-gate` + `make verify-webui` + `make verify-decks` |

---

## 四、架构资产与测试全景坐标表

### 4.1 旗舰 27 个顶层模块坐标（`src/lib.rs` · 全量 `<1000L`）

| 模块路径 | 核心公开 Struct / Trait | 职责边界（严守规约 #2） |
|---|---|---|
| `src/api/` | `McpToolRegistry`, `AgentHookEngine`, `McpServer` | 47 个原生 MCP stdio 工具注册、Schema 档位（含 4 领域拆分工具）与 Hook 门禁（不写业务逻辑） |
| `src/audit/` | `AuditLogger`, `AuditEvolutionAnalyzer`, `AuditOlapReport` | `IN_AGENT`/`OUT_OF_AGENT` 双域行为审计、脱敏防洪、AOPCC 滑窗自进化与 DuckDB OLAP |
| `src/benchmark/` | `BenchmarkEngine`, `EffectivenessLedger`, `ProvenanceRule` | 三轨实证评测 `v4.1`（`W1~W22`/`M1~M6`/`DQ1~DQ12`/`COMP-C1~C4`）与 `PR-01~16` 存证 |
| `src/body/` | `BodyManifestEngine`, `ContinuityManager`, `HomeostasisVitalsEngine`, `AutonomyEnvelope`, `ShadowAbEngine`, `BodyPerfEngine` | 本体身份证、`<=300 tok` 跨大脑胶囊、五维稳态自愈、`L0~L3` 包络、Shadow A/B `H1~H5` 自愈与 18 等待事件性能体检自诊 |
| `src/brief/` | `BriefAssembler`, `BriefRequest`, `OptimisticLeaseEngine` | 索引优先自适应情境组装（`<15ms`，40% 记忆预算，AOPCC 乐观直通租约） |
| `src/changes/` | `ChangesEngine` | 宿主变更审计流与开工回溯摘要（含脱敏） |
| `src/config/` | `Config`, `WebConfig`, `StorageConfig`, `RuntimeConfig` | TOML 配置加载、校验、三态运行模式与 `~/.agent-body/` 权限收敛 |
| `src/coordination/` | `CoordinationEngine`, `DeadlockDetector`, `LockWaitQueue` | 多 Agent 协作锁、层级互斥传播与 WFG 死锁环路检测 |
| `src/daemon/` | `BodyDaemon`, `BackgroundScheduler` | 常驻守护主循环、后台巡检、堆页收敛与生命周期托管 |
| `src/demo/` | `DemoEngine`, `RoiReport` | 7 大路演沙盒剧目（`demo:*` 隔离，真引擎实跑） |
| `src/ecosystem/` | `McpConfigScanner`, `SkillCatalogScanner`, `ContextBudgetRouter` | MCP/SKILL 目录、外部服务通讯录与 Token 防爆路由 |
| `src/env/` | `EnvCollector`, `PortChecker`, `HostGarbageCollector` | `/proc` 任务采集（脱敏+去噪）、端口防撞与白名单 `dry-run` GC |
| `src/fact/` | `FactFacade`, `CapabilityEngine`, `ProcessNetTopology`, `AutomationScanner`, `PropertyGraphOrganizer`, `KnowledgeGraphBuilder`, `KnowHowExtractor` | 宿主机客观事实图谱（工具/端口/Systemd/Cron/资料编目、`L1~L3` 属性图与 Know-How 知识网络） |
| `src/feedback/` | `FeedbackEngine`, `FreshnessReconciler`, `SelfEvolutionProbeEngine`, `ProductEvolutionEngine`, `FEATURE_CATALOG`, `FeatureScorecard`, `SlowDriftAlert` | `user_feedback.md` 双向总账、新鲜度写穿对账、`P1~P5` 五点对比探针、`v2_endgame` 终局罗盘与 24 项反纸上谈兵特征记分卡（`feature_scorecard{,_rules,_wave4,_wave5}.rs`） |
| `src/hooks/` | `EventBus`, `HookDispatcher`, `ClientHookGenerator`, `HookPipelineEngine`, `OptimisticFailureDiagnoser`, `TokenGuardEngine`, `LoopBreaker`, `VerifyGate`, `BudgetGuard` | 事件总线、POSIX 转义防注入、客户端生成（含 `token_optimizer.py`+`.ripgreprc`）、PreToolUse Token 守卫、`<2ms` 碰壁处方自愈及 Wave 3 护栏（`loop_breaker.rs` / `verify_gate.rs` / `budget_guard.rs` / `undo_checkpoint` / `preflight_edit` / `session_taint`） |
| `src/links/` | `LinksEngine`, `ImpactAnalyzer`, `LinkAuditor`, `LinkRepairer`, `CodeGraphBridge` | 宏观依赖拓扑、加权 3 跳爆炸半径、假阳性免疫与 CodeGraph 桥接 |
| `src/memory/` | `MemoryManager`, `TxMemoryProvider`, `PgTxMemoryAdapter`, `MemoryFactory`, `MemoryIntakeFilter` | FTS5+CJK+Ollama RRF 混合检索、PG 事务级海马体 (`pg_tx` 透明降级)、SPI 与 Mem0/Letta/PowerContext 适配 |
| `src/mesh/` | `MeshClient`, `MeshNodeFacts`, `MeshEnvelope` | 轻量多机联邦 HTTP Peer Mesh、HMAC 防重放信封、跨机对话与 `<=10MB` 沙盒收件箱 |
| `src/placement/` | `PlacementEngineV2`, `ConventionChecker`, `PlacementLearner` | 8 大目录放置建议、工程安全规约与搬移纠偏自演化 |
| `src/platform/` | `PlatformProbe`, `LinuxProbe`, `MacosProbe`, `WindowsProbe` | 跨平台系统探针抽象与纯函数解析 |
| `src/preflight/` | `PreflightChecker`, `PreflightReport` | 依赖预检、磁盘水位预警与 `0600/0700` 安全基线检查 |
| `src/scanner/` | `Scanner`, `SecretRedactor`, `PromptInjectionScanner`, `OllamaAnnotator`, `AssetSearchEngine`, `multimodal`, `multimodal_ext` | 白黑灰分级扫描、纯 Rust 多模态 L1A & 魔数统一分类、Omni-RRF + `kv_filter` 检索及三层语义标注 |
| `src/session/` | `SessionManager`, `SessionLifecycleManager` | 会话绑定、完工结清与临时垃圾回收 |
| `src/storage/` | `Storage`, `StorageProvider`, `EventLogStore`, `AuditStore`, `CoordinationStore`, `MemoryGovernanceStore`, `MemoryTouchStore`, `BenchmarkStore`, `MeshStore`, `ContinuityStore`, `VitalsStatsStore`, `SessionChangesStore`, `AssetSegmentStore`, `ArtifactRegistryStore`, `FactEdgeLookupStore`, `Sqlite/Pg/DuckDbStorageProvider`, `DuckDbAnalyticsEngine`, `schema_reconcile`, `canonical` | 66 方法核心 SPI + 13 个窄能力 SPI、三端规范事件日志、老库无损 Schema 自愈与 FTS5 重建、规范事件迁移与 Parquet/CSV 导出 |
| `src/tui/` | `TuiDashboard` | 终端单屏实时看板 |
| `src/watcher/` | `FileWatcher`, `ChangeHandler` | `inotify` 剪枝监听、300ms 防抖与 60s 审计防洪同步 |
| `src/web/` | `WebServer`, `TopologyGraph`, `parity_api/*`, `assets/*` | 单二进制 HTTP/SSE、昼夜双主题 12 顶层视图 / 16 大工作台、`/metrics`、`X-Trace-Id`、`check_auth` 与 Parity 校验 |

### 4.2 微内核、周边插件与精简发行版坐标（`kernel/` · `contrib/` · `distributions/`）

| 层次 | 成员清单 | 防腐门禁与自检命令 |
|---|---|---|
| **微内核 `kernel/` (3 Crates)** | `body-sdk` · `body-protocol` · `body-kernel`（8 张 `body_cat_*` 目录 + 7 Hook + 6 Routine + `ObservabilityProvider` + 轨 B 沙盒 + 持久化扩展幂等重装/版本升级 + 指定 Worker 单次执行 + `ActionEnvelope` 与规范审计事件日志） | `make arch-check`（单向依赖，0 业务词/观测协议词污染） |
| **周边 `contrib/` (13 五件套)** | 主仓活跃：`mem_pg_tx` · `mem_seekdb` · `graph_relate` · `workforce_hr_adapter`；解耦保留（`Cargo.toml` `exclude` + `make check-extensions`）：`probe_linux_ops` · `idx_fts_fuzzy` · `obs_telemetry` · `probe_db_engines` · `probe_jvm_middleware` · `hook_audit_siem` · `fdw_cmdb_ticket` · `hook_auth_mtls_rbac` · `hook_gov_compliance` | `ext_<id>__*` 表前缀隔离 + `body_module_magic!()` + `contrib/<ext>/tests/regress.rs` |
| **发行版 `distributions/` (3 精简版)** | 主 CI 收敛为单旗舰二进制 `agent-body`；3 套精简发行版（`kernel-minimal` · `aiops-probe` · `dba-sentinel`）已从默认 workspace 解耦，通过 `make check-extensions` 按需构建验证 | `agent-body --version` / `make check-extensions` |

### 4.3 72 套 Rust 自动化集成与回归测试矩阵（当前 MANIFEST `verified_tests=1781`：`1775 passed / 0 failed / 6 ignored` 基线，含 RFC 42 意识觉醒与自动逆熵 E2E、Wave 4/5/6/7/8、RFC 27、RFC 31 M1/M2/M3、RFC 32 M1/M2/M3、RFC 33 M1/M2 `pass^k`/process_rubric/影子实习转正/可撤销自治租约/蓝图熔断/递归委托 KPI 上卷、RFC 34 目标导向 OKR 信心指数/月度复盘/360 考评与校准、RFC 35 企业 HR/OKR 适配器、RFC 36 零 Token Issue 飞轮、RFC 37 Wave 6 反射总线与班次交接、真实二进制 `approval-decide`/`budget_guard`/`token_guard` 黑盒 CLI E2E、RFC 38 OIDC/SSO、双向 IM 审批网关与多节点 HA 故障切换 E2E、RFC 39 FDE 5 阶段交付工作台与 `fde_plugin.v1` 插件 E2E、RFC 40 CEO/HR/Self 数字员工三视角闭环 E2E、RFC 41 全栈 Issue 自进化飞轮 v2 E2E、Wave 7 可信底盘止血加固套件及 Wave 8 企业生产就绪版回归套件）

| 测试类别 | 覆盖文件（`tests/`） | 守护目标 |
|---|---|---|
| **存储契约、事务记忆与无损迁移** | `tests/schema_migration_regression.rs` · `tests/storage_spi_contract.rs` · `tests/duckdb_integration.rs` · `tests/canonical_projection_integration.rs` · `tests/pg_tx_memory_integration.rs` · `tests/seekdb_memory_integration.rs` · `tests/sleep_compaction_integration.rs` · `tests/fast_weight_m3_integration.rs` · `tests/m2_memory_v2_eval.rs` | 老库列改名/补列无损自愈（含 `tx_epoch` 与 `Continuity v2` 快权重列）、重复排他锁收敛与部分唯一索引、FTS5 重建、WAL 控容、SQLite/DuckDB 12 域等价、三端规范事件 roundtrip/prune、投影删除后重建/幂等/首差定位、PG 18 MVCC 压测、M2 睡眠整理、M3 百万事件流与三门禁回滚、M2 `MemoryRecord v2` 认知分层/只读库守卫/`memory recompile` 零过期回声/惊喜门禁/字节预算/UTF-8 安全截断/本地稀疏 PPR 与 P95 `<15ms` 回归 |
| **意识觉醒与自动逆熵（RFC 42）** | `tests/consciousness_awakening_negentropy_e2e.rs` | 0-Token 躯体 DMN 自由能点火、晨间顿悟 ≤280B 单次投递、伪锚点反刍隔离、真锚点结晶 ΔF>0、注入 fail-closed、三驱动 SHA-256 钉扎与篡改检测、MCP/REST/指标/Scorecard #27 跨面对齐 |
| **全端 E2E 与 Parity** | `tests/superset_search_regression.rs` · `tests/mcp_all_tools_e2e.rs` · `tests/web_full_e2e.rs` · `tests/test_web_dashboard.rs` · `tests/cli_e2e.rs` · `tests/cli_approval_and_guards_e2e.rs` · `tests/webui_fde_workforce_first_class.rs` · `tests/rfc33_probation_shadow_and_passk.rs` · `tests/rfc33_m2_lease_blueprint_and_delegation_rollup.rs` · `tests/rfc34_goal_outcome_performance_review.rs` · `tests/workforce_hr_adapter_integration.rs` · `tests/rfc36_zero_token_issue_flywheel.rs` · `tests/rfc37_wave6_reflex_and_shift_closure.rs` · `tests/mcp_digital_employee_e2e.rs` · `tests/shell_guard_adversarial_e2e.rs` · `tests/siem_export_e2e.rs` · `tests/web_shift_and_metrics_e2e.rs` · `tests/oidc_sso_auth_e2e.rs` · `tests/im_approval_gateway_e2e.rs` · `tests/cluster_ha_failover_e2e.rs` · `tests/fde_delivery_workbench_e2e.rs` · `tests/digital_employee_ceo_hr_self_e2e.rs` · `tests/issue_flywheel_v2_e2e.rs` · `tests/wave8_contracts_mcp_rest_and_ux.rs` · `tests/wave8_economics_hr_and_flywheel.rs` · `tests/wave8_privacy_storage_and_plugin.rs` · `tests/wave9_memory_conflict_and_risk_guard.rs` · `tests/wave9_runtime_probes_locks_and_signing.rs` · `tests/shell_guard_ports_unit.rs` | 47/47 MCP 工具真调用与必填校验、Web 全工作台 API & 鉴权 & 错误透传、非回环敏感读/SSE 鉴权、WebUI FDE/Workforce 一等公民对齐、RFC 35 `contrib/workforce_hr_adapter` REST 投影/Track-B FDW→OKR/Mock 飞书 HMAC 零泄漏、CLI 端到端行为（含隔离环境真实二进制 `approval-decide` SoD、`budget_guard` 80%/100% 累计阈值与 `token_guard` 触发）与 RFC 38 企业连接器 v2.0（OIDC/SSO JWT+Introspection+SoD 绑定、飞书/钉钉/Slack 双向 IM 审批网关、多节点 HA `shared_lease_file` 主备选举/写转发/故障切换） |
| **核心引擎与协同安全** | `tests/coordination_integration.rs` · `tests/deadlock_wait_integration.rs` · `tests/mesh_integration.rs` · `tests/ecosystem_integration.rs` · `tests/hooks_integration.rs` · `tests/shell_guard_regression.rs` · `tests/relate_graph_integration.rs` · `tests/m1_security_adversarial.rs` · `tests/m3_conformance_kit.rs` · `tests/m4_control_plane_stress.rs` · `tests/mcp_gateway_integration.rs` · `tests/shell_shim_integration.rs` · `tests/wave7_shell_and_taint_hardening.rs` | 跨连接排他锁原子竞争、目录祖先/后代互斥锁、WFG 死锁唤醒、Mesh Scope 强制来源与 HMAC 防重放、Hook L3 fail-closed/Token Guard `deny`+`overwrite`/`<2ms` 碰壁自愈、Shell Guard 高危路径(.ssh/.gnupg/.agent-body)与 rm -rf 逃逸拦截、Relate 图谱集成、M1 对抗安全矩阵（42 用例 IFC 双标签/Vault/PDP/轨迹守卫/PID 校验与 P99 `<500μs`）、M3 供应链投毒扫描/SHA-256 钉扎/零宽注入 Fail-Closed 隔离、`input_examples` 按需加载（`core10 < 12KB`）与 5 大标准化一致性套件、M4 双宿主 12 Agent 并发压测（VQueue 双轨隔离 P99 抖动 `<15%`/哈希短 ID 与原子认领防脑裂/Ed25519 联邦短周期令牌防重放/TTL CoW 状态分支隔离合并与过期回收）、B2 MCP Gateway 聚合代理（真实 stdio 上游、供应链 Fail-Closed 钉扎、PDP Enforce/LogOnly、IFC 污点与脱敏蒸馏、TrajectoryGuard、双域审计、`minimal`/`full` 认知面与本地回环 P99 `<2ms`）、B3 Shell Shim 边界垫片（opt-in `git`/`docker`/`psql`/`cargo`/`curl` 零残留启停、无 Hook 硬阻断与 `Recovery:` 提示、端口/资源锁冲突、双域审计、零 DB 只读快路径 `<5ms` 与 `SovereignLedger` 诚实分级 `enforced_via_shim`） |
| **自进化、多模态与基准** | `tests/audit_integration.rs` · `tests/body_perf_integration.rs` · `tests/multimodal_integration.rs` · `tests/benchmarks.rs` · `tests/wave1_security_regressions.rs` · `tests/wave2_storage_lock_regressions.rs` · `tests/wave3_mcp_hooks_runtime_regressions.rs` · `tests/wave4_p3_governance_regressions.rs` · `tests/wave3_digital_employee_integration.rs` · `tests/wave4_enterprise_digital_employee_integration.rs` · `tests/wave5_digital_employee_enterprise_integration.rs` · `tests/gene_pack_reality_algebra_integration.rs` · `tests/fde_role_pack_integration.rs` · `tests/fde_role_pack_m2_studio_and_stress.rs` · `tests/fde_role_pack_m3_flywheel_and_scorecard.rs` · `tests/digital_employee_identity_and_ops_integration.rs` · `tests/digital_employee_m2_workforce_webui.rs` · `tests/digital_employee_m3_fleet_and_governance.rs` · `tests/wave7_governance_and_auth_hardening.rs` · `tests/wave7_runtime_resilience_hardening.rs` | 双域审计脱敏与自进化、性能体检快照与 `L0~L3` 包络、纯 Rust 多模态解析、`v4.1` 基准与微基准 SLA、Wave 1–4 全仓审计回归（安全/锁与存储/MCP 与 Hook 运行时/P3 治理与边界）、Wave 3 反纸上谈兵特征记分卡/慢漂移/会话污点 v2/循环熔断/验证门禁/预算护栏集成回归、Wave 4 企业级工作流原语（幂等去重/载荷绑定审批/防篡改回执/故障分类/18 项记分卡校准）集成回归、Wave 5 企业级执行治理（时序最小权限守卫/变更冻结窗口/人机审批队列/Saga 补偿生命周期/租约续期与委派契约/RFC 2104 `hmac_sha256` 回执/22 项记分卡）集成回归、RFC 27 零编译四槽位基因包（`Reality FDW` 因果图谱投影/`R0~R3` 四级现实事务引擎/确定性 Saga 补偿计划/载荷绑定 `approval_token` 与污点熔断/扩展达尔文 6 态记分卡与结晶守门）集成验证、RFC 32 M1 数字员工 DEID 身份/FSM/换脑不断账/强制反指标一票否决/零 Token 日报周报与 XSS 防护集成验证、RFC 32 M2/M3 Workforce 可视化与舰队总览/跨脑 A/B 对比/安全优先排行/HITL 提案零静默改态与定时日报/周报幂等巡检集成验证 |

### 4.4 Wave N2c 工程收敛要点（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **死锁检测与截断透明度**：`src/coordination/deadlock.rs` 在进入 `wait_queue × active_locks` 双层循环前预归一化全部活跃锁路径，消除重复 `canonicalize` syscall；`src/links/audit.rs` 显式暴露 `truncated` / `scan_limit` (`LINK_AUDIT_SCAN_LIMIT = 2000`) 并在摘要中附 `[截断: ...]`，`src/fact/knowledge_graph.rs` 对 5000 条资产截断打印告警。
- **5 客户端 Hook 漂移预检**：`src/preflight/client_health.rs` 新增 `check_all_clients_hooks_drift`（静默跳过未安装客户端，检出相对路径、缺失 flag、坏 JSON 及不可执行脚本）。
- **跨平台原语与 ReusableEnv 停服校验**：`src/platform/{mod,linux,macos,windows}.rs` 新增 `process_cmdline(pid)`；`src/session/ephemeral_ledger_ops.rs` 对 `ReusableEnv` 增加 `container_id` 合法性校验与 `docker stop` best-effort 收尾。
- **跨机联邦双轨鉴权与租约生命周期**：`src/mesh/http_leases.rs` 与 `src/web/{server,policy_guard}.rs` 接入 `POST /api/v1/mesh/locks/renew` 与 `POST /api/v1/mesh/locks/release`（复用 `lock_acquire`/`lock_release` PDP 分类）；携带 `X-Body-Federated-Token` 的 `/api/v1/mesh/*` 请求走 Ed25519 双轨 fail-closed 鉴权。
- **反馈总账去仓库硬编码**：`src/feedback/mod.rs` 新增 `find_existing_feedback_path()`（不污染外部仓库 cwd）、`default_feedback_path()` 回退 `data_dir/feedback/user_feedback.md`，以及复用既有 `audit_events`（`category="feedback"`, `action="feedback_record"`, `source_channel="feedback"`）的 `record_item_to_storage()` / `list_items_from_storage()`；`add_item()` 无中文锚点时干净追加到 EOF。
- **守护进程 opt-in 反熵增零破坏自愈**：`src/daemon/scheduler.rs` Step 7.5 默认保持严格只读；仅当环境变量 `AGENT_BODY_AUTO_REPAIR_ANTI_ENTROPY` 为 `1`/`true`/`yes` 且 `health_score < 95.0 && total_defects > 0` 时调用 `AntiEntropyEngine::repair(&self.storage, false)`（绝不删除磁盘文件），并在 `SchedulerCycleReport` 中上报 `anti_entropy_repairs_applied`。

### 4.5 Wave N2d 审计锚定、证据防漂移与 A 层让位（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **审计归档锚点、锁争用统计与可选异步扇出**：`src/audit/chain_anchor.rs` 在删除超限归档前流式计算整文件 SHA-256 与首尾条目元数据，持久化写入 `<stem>.anchors.jsonl` 并完成 `flush` / `sync_data` 后才允许删除原归档；`src/audit/chain.rs` 暴露 `AuditChainLockStats` / `chain_lock_stats()` 统计文件锁争用；`src/audit/mod.rs` 提供默认关闭（严格同步）的 `AGENT_BODY_AUDIT_ASYNC_FANOUT`（`1`/`true`/`yes` 开启），启用后次级扇出（`chain` / `siem`）经有界 `sync_channel(1024)` 异步投递，队满或断开时回退同步执行。
- **知识图谱默认过滤未验证 `L3_SEMANTIC` 边**：`src/fact/epistemic.rs` 新增 `is_unverified_l3_semantic_edge()`，并在 `src/fact/knowledge_graph.rs` 默认召回路径跳过未验证的 `L3_SEMANTIC` 隐式语义边（仅保留 `epistemic_status` 为 `verified` / `corroborated` 的边与全部 `L1_*` / `L2_*` 边）。
- **记忆证据锚点零额外查询漂移降级**：`src/feedback/probes.rs` `FreshnessReconciler` Step 3.5 直接复用已加载集合（零额外 DB 查询）检测绑定 `evidence:<path>` 的资产缺失或漂移，幂等将置信度收敛为 `(confidence * 0.6).clamp(0.1, 0.5)` 并打标 `evidence_drifted`（累加 `evidence_drifted_memories`）。
- **Hooks A 层自动让位协议（fail-closed）**：`src/hooks/auto_yield.rs` 新增 `AGENT_BODY_YIELD_A_LAYER`（支持 `all`、单功能 `token_guard`/`read_ledger`/`distill`、客户端 `claude`/`agy`/`codex`/`cursor`/`hermes` 及 `客户端:功能` / `客户端:模型` / `客户端:模型:功能` 组合），在 `src/hooks/bridge_tool.rs` 中严格置于所有 B/C 层安全红线放行之后生效；无论该变量为何值，`shell_guard`、敏感路径（`~/.ssh/`、`.env` 等）与写入/审计/会话状态防护均绝对不可绕过。
- **Windows 定时/手动 Smoke CI**：`.github/workflows/ci.yml` 新增 `windows-smoke` job（仅 `schedule` / `workflow_dispatch` 触发，`windows-latest`，`timeout-minutes: 30`），执行 `cargo check --locked --lib` 与 `cargo test --locked --lib platform::windows::`。

### 4.6 Wave N3a 修复前快照、物理漂移冲突与回放让位推荐（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **反熵增修复前自动 CoW 状态分支快照**：`src/storage/state_branch.rs` 新增 `StateBranchManager::create_pre_mutation_branch`，并接入 `src/feedback/anti_entropy.rs` `AntiEntropyEngine::repair`（仅在 `!dry_run && before.total_defects > 0` 且为文件型 SQLite 时生成 TTL `24h` 的 CoW 快照分支，写入 `AntiEntropyRepairReport::pre_repair_branch_id`；非 SQLite 或 `:memory:` 返回 `Ok(None)`，建分支失败记入 `warnings` 且不阻断零破坏修复）。
- **`OUT_OF_AGENT` 物理漂移冲突一等信号**：`src/watcher/handler.rs` 新增 `detect_out_of_agent_conflicts` 与 `record_drift_conflict_audit`，在 `fs_watch_sync` / `fs_watch_delete` 路径按路径边界匹配活跃协同锁（`file`/`dir`/`directory`/`workspace`/`path`，跳过已过期锁）及活跃 `BodyCheckpointRecord`（`status="active"`，校验 `workspace_root` 与 `active_files`）；命中冲突时在原事件 delta 补充 `drift_conflict: true`，并写入 `category="drift_conflict"`、`action="out_of_agent_drift_conflict"`、`outcome="warn"` 审计事件。
- **回放实证驱动的 A 层自动让位推荐器**：`src/hooks/auto_yield.rs` 新增 `AutoYieldRecommendation`、`AUTO_YIELD_SAFETY_INVARIANT`、`recommend_auto_yield_from_replay` 与 `format_auto_yield_recommendation_lines`，并接入 `ReplayBenchBatchReport::auto_yield_recommendation`（`src/hooks/replay_bench.rs`）与 `format_replay_batch_table`（`src/hooks/replay_bench_helpers.rs`）。仅当单客户端样本充分（`sessions >= 2 && tool_executions >= 10 && baseline_bytes > 0`）且某项 A 层机制净省 `< 1%` 基线与 `< 4096 B` 或客户端原生覆盖 `>= 80%` 时输出推荐（三项全低收益时合并为客户端粒度），并始终附带安全不变量声明：**B/C 层安全红线（`shell_guard`、敏感路径拦截、写审计、交接胶囊）永不让位**。

### 4.7 Wave N3b 稳态感知联动、周期审计进化与规范投影摘要对账（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **预防性模块拆分（严格控制单文件 `< 1,000L` 生产行数）**：从 `src/watcher/handler.rs` 拆出 `src/watcher/drift_conflict.rs`（`496L`），`handler.rs` 降至 `496L`（生产 `294L`）；从 `src/hooks/replay_bench.rs` 拆出 `src/hooks/replay_bench_sim.rs`（`115L`），`replay_bench.rs` 生产行数降至 `887L`。
- **`HomeostasisVitals` 漂移冲突零额外查询感知与 `L1_AUTONOMIC` 只读体检联动**：`src/body/vitals.rs` 直接复用已加载审计列表统计 `category == "drift_conflict" && outcome == "warn"` 的漂移冲突数，提示至 `recommended_l1_actions` 与 `immune_traceability` 维度 `detail`（不改变 `immune_score` 计分权重）；`run_l1_autonomic_heal` 联动只读 `AntiEntropyEngine::audit`，仅在 `total_defects > 0` 时追加健康分与缺陷汇总并提示按需运行 `agent-body feedback anti-entropy --repair`，绝不自动调用 `repair`。
- **自治周期审计进化（60 分钟节流 + 同轮去重）**：`src/daemon/scheduler.rs` 新增 `audit_evolution_ran` 与 `audit_evolution_hotspots` 字段；在 `!homeostasis_healed`、非 `:memory:` 存储（`resolve_storage_data_dir(&self.storage).is_some()`）且满足 `should_run_periodic_audit_evolution(&self.storage, 60)` 时执行 `AuditEvolutionAnalyzer::run_evolution_cycle(&self.storage, None, false, 3)`（`+0` 额外 LLM Token）。
- **规范事件流与投影表多重集 SHA-256 只读对账**：`src/storage/canonical.rs` 新增 `CanonicalProjectionDigestReport` 与 `reconcile_audit_projection_digest(provider, limit)`，复用既有 `load_canonical_audit_events` 与 `list_all_audit_events`（`limit == 0` 全量，规避 `query_audit_events` 默认 `50` / 上限 `100_000` 截断）/ `query_audit_events`（`limit > 0` 按 `created_at DESC, event_id DESC` 对称截取最近 `limit.min(100_000)` 条）；基于 7 个同源确定性字段（`evidence_sha256`、`domain`、`category`、`action`、`target_type`、`target_id`、`outcome`）经 `BTreeMap` 多重集与 `sha2::Sha256` 计算 64 位小写 hex 摘要，精准捕获漏写投影、漏写规范流及重复指纹数量漂移。

### 4.8 Wave N3c 状态分支回滚闭环、审计投影对账 CLI 与守护进程低频巡检（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **状态分支列表、安全加载与只读预检**：`src/storage/state_branch.rs` 新增 `BranchListEntry`、`BranchInspectStatus` 及 `StateBranchManager::{list_branches, load_branch_metadata, inspect_branch}`；`list_branches` 按 `created_at DESC, branch_id ASC` 列出 `.meta.json`（目录不存在返回空列表，损坏元数据仅告警跳过），`load_branch_metadata` 拒绝空串、路径分隔符与 `..` 并校验 `meta.branch_id` 一致性，`inspect_branch` 只读核验 `expired`、`branch_db_exists`、`sha256_valid` 与 `ready_to_restore`。
- **`agent-body body branches` 回滚与回收 CLI**：`src/cli_args.rs` 与 `src/cli_handlers/governance/body.rs` 新增 `BodyCommands::Branches`：默认只读列出分支（`active`/`expired`/`missing`）；`--restore <id>` 默认执行只读 `dry_run` 预检；`--restore <id> --confirm` 先 `drop(storage)` 释放自身 SQLite 连接（防止自阻塞 `PRAGMA wal_checkpoint(TRUNCATE)`）再调用 `StateBranchManager::merge_branch(&meta, now)` 执行原子回滚并输出 `pre_merge_backup`；`--gc` 回收过期分支（与 `--restore` 互斥）；支持 `--branch-dir`（非文件型 SQLite 后端必填）与 `--json`。
- **`agent-body audit verify --reconcile-projection` 可选对账入口**：`src/cli_args.rs` 与 `src/cli_handlers/governance/audit.rs` 为 `AuditCommands::Verify` 新增严格 opt-in 的 `--reconcile-projection`（默认 `false`）与 `--projection-limit N`（默认 `0` 表示全量），缺省行为保持不变；启用后 `--json` 输出 `{ "chain", "canonical_projection", "ok" }`，退出码约定为：审计链断裂退出 `2`，链完好但投影摘要漂移退出 `3`。
- **守护进程低频投影漂移巡检**：`src/daemon/scheduler.rs` 为 `SchedulerCycleReport` 新增 `#[serde(default)]` 字段 `canonical_projection_checked` 与 `canonical_projection_drifts`（兼容历史 JSON 反序列化），并在 Step 9.5（60 分钟节流、跳过 `:memory:` 且同轮未触发 `homeostasis_healed`）搭车调用只读 `check_canonical_projection_drift(&self.storage, 5_000)`，检出漂移时仅输出 `[Scheduler][Canonical][WARN]` 告警，不自动修改数据（`+0` 额外 LLM Token）。

### 4.9 Wave N3d 调度器预防性拆瘦与 WebUI 只读治理视图接入（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **调度器测试预防性拆分（控制单文件 `< 1,000L`）**：从 `src/daemon/scheduler.rs` 拆出独立测试模块 `src/daemon/scheduler_tests.rs`（`385L`），`scheduler.rs` 由 `971L` 降至 `596L`，保持生产与测试职责隔离。
- **只读状态分支 Web API（`GET /api/v1/body/branches`）**：`src/web/parity_api/gov_body_endpoints.rs` 新增 `handle_body_branches_storage(&storage_facade)`（并在 `src/web/server.rs` 路由直接传递 `&storage_facade`），经 `sqlite_provider()` 守卫仅对文件型 SQLite 后端启用本地 CoW 分支枚举，不接受客户端传入文件系统路径；非文件型 SQLite 返回 `supported: false` 与空列表，避免误回退宿主 `~/.agent-body`。
- **审计链验签可选投影摘要对账 Web API（`GET /api/v1/audit/chain/verify?reconcile_projection=1&limit=...`）**：`src/web/audit_api.rs` 为 `handle_audit_chain_verify_at` 增加严格 opt-in 的 `reconcile_projection`（`1`/`true`/`yes`）与 `limit`（默认 `500`，上限 `50_000`）查询参数；默认行为保持原样，启用后返回 `{ ok, chain, canonical_projection }`。
- **WebUI 双只读治理卡片（维持 `9` 个 JS 模块零增文件）**：
  - 审计视图（`src/web/assets/index.html`、`src/web/assets/js/04_demo_bench_audit.js`）：`🔐 审计链 SHA-256 验签` 卡片保留 `🔐 立即验签` 并新增 `⚖️ 验签+投影对账`，兼容 `chain.total` 并展示 `canonical_projection` 的一致/漂移徽章、双侧计数、缺失数与 12 位 `canonical_sha256` 前缀。
  - 本体视图（`src/web/assets/index.html`、`src/web/assets/js/05_body.js`）：新增 `🌿 CoW 本地状态分支快照 (StateBranch · 只读)` 卡片（`#body-branches-badge`、`#btn-body-branches-refresh`、`#body-branches-box`），展示 `active`/`expired`/`missing` 状态、KB 体积、12 位 SHA-256 前缀与人工 CLI 回滚提示（`agent-body body branches --restore <branch_id> --confirm`），全部输出经 `esc(...)` 转义且异常隔离不产生未捕获报错。

### 4.10 Wave N3e Daemon 核心巡检去重提速、AOPCC 尾错截断与架构尾巴收口（零新表 / 零新 SPI / 零新 MCP 工具 / +0 Token）

- **R1 Daemon 核心巡检高延迟三大根因修复**：
  - `src/fact/property_graph.rs`（`899L`）：`embed_fact_nodes` 遇到已有向量且非 `stale` 的节点跳过 Ollama HTTP 重算，仅补齐 `embedding_status="ready"`；`build_host_graph_with_options` 通过 `preserve_fact_node_embedding_meta` 在 `description` 未变时无损保留 embedding 元数据。
  - `src/feedback/probes.rs`（`1572L`）+ `src/scanner/metadata.rs`（`1085L`）：`FreshnessReconciler::reconcile` 对未漂移且 `> DEFAULT_STAT_REFRESH_MAX_BYTES`（4 MiB）的大文件跳过哈希计算，未漂移缺失 `content_sha256` 受每轮 `MAX_SHA256_BACKFILL_PER_CYCLE = 64` 限流（真实漂移不受限）；`merge_with_existing_asset` 在未漂移且新记录未提供 `content_sha256` 时保留 `old` 的哈希值。
  - `src/scanner/multimodal_ext/mod.rs`（`1039L`）：收敛 `backfill_multimodal_assets` SQL 中 `OR type = 'other'` 为 `OR (type = 'other' AND COALESCE(json_extract(desc_kv, '$.multimodal_v2_checked'), 0) != 1)`，避免合法 `schema_version='2.0'` 的 `other` 资产每轮反复重扫。
- **C4 AOPCC 尾部报错截断修复、噪音过滤与新处方**：
  - `src/hooks/bridge_helpers.rs`（`1025L`）、`src/hooks/bridge_tool.rs`（`989L`）、`src/api/hooks.rs`（`1418L`）：新增 UTF-8 字符边界安全的 `extract_head_tail_error_snippet`（头部摘要 + 关键错误行 + ~500 字符尾部），并经 `is_benign_search_no_match` 过滤 `rg`/`grep` 0 命中且无 stderr 报错的 exit-1 误报（真实 `os error 2` 等仍正常诊断）。
  - `src/hooks/diagnoser_rules.rs`（`787L`）：新增 `SQLITE_SCHEMA_OR_SQL_ERROR` 与 `PYTHON_INLINE_SCRIPT_ERROR` 两条自愈处方。
- **3 处残余架构尾巴收口**：
  - `src/cli_handlers/governance/audit.rs`（`355L`）：`audit verify --reconcile-projection` 在 `#[cfg(feature = "kernel-runtime")]` 下 fail-soft 接入 `KernelRuntimeBridge::pending_audit_intents`（JSON 增量字段 `pending_kernel_intents: Option<usize>`；默认构建未开启该 feature 时返回 `null`）。
  - `src/env/port.rs`（`179L`）→ `src/fact/process_net.rs`（`483L`）：`PortChecker::check_port` 单源委托给 `ProcessNetTopology::check_port`，后者补齐 `port == 0` 守卫（同时保留脱敏与 120 字符单行截断及 `PortChecker::find_next_free_ports` 公共方法）。
  - 预防性拆分 `src/web/parity_api/gov_body_endpoints.rs`（`476L`）+ `src/web/parity_api/gov_body_perf_evolution_endpoints.rs`（`465L`），经 `src/web/parity_api/mod.rs`（`112L`）统一导出，两文件均 `< 550L`。
- **Wave N3e-2 现网复核加固与实测回填**：
  - `src/daemon/mod.rs`（`682L`）：新增 `MAX_INSPECTION_DEFER_SECS = 60` 与 `should_defer_inspection` / `spawn_inspection_cycle`，避免启动阶段脏重扫与深度巡检并发互撞。
  - `src/feedback/probes.rs`（`1738L`）：新增 `load_reconcile_assets` 与 `entry_needs_refresh_with_meta` 精简对账热路径；`src/daemon/scheduler.rs`（`603L`）在 `FreshnessReconciler::reconcile` 成功后调用 `AntiEntropyEngine::audit_after_reconcile`（`src/feedback/anti_entropy.rs`，`1186L`）跳过重复磁盘 `stat` 遍历，保留其余维度审计。
  - `src/watcher/mod.rs`（`345L`）：新增 `with_ignore_patterns_and_cap` 与 `watch_cap_hit()`，区分监听目录上限截断与真实脏重扫标记。
  - `src/fact/property_graph.rs`（`937L`）：`embed_fact_nodes` 扫描窗口自 `limit.max(500)` 提升至 `limit.max(5_000)`，消除 500 条截断尾盲区。
  - 现网重启实测（`agent-body 1.4.3 (4e9a4c4)`，`DEPLOY_ENV=sandbox`，`2026-12-27T11:09:48Z`）：首轮 `run_inspection_cycle` `core_elapsed_ms=9579`（`< 10,000 ms` 门禁通过；部署前近 6 轮最高 `117,861 ms` / `78,902 ms`）、`enrichment_elapsed_ms=19335`、`total_ms=28915`、`anti_entropy_health_score=79.0`、`repairs_applied=0`、`canonical_projection_drifts=0`；启动无 Watcher 脏重扫警告（`0` 次）；`fact_nodes` `748/748` 全量具备向量且 `embedding_status='ready'`（`cron=7, file=454, port=11, project=236, service=21, tool=19`）；2 条活跃 WebUI 连接（sandbox WebUI 端口）下稳态采样瞬时 CPU `12.00%`（待进一步观察纯静默后台基线）；`body evolution --window 7d` `overall_readiness_score=60.15`，因历史 20 轮滑窗仍含部署前高耗时样本，`R1` `recent20_p50=55911ms` 暂未转绿，`C4` `env=31/86 (36.0%)`。
- **Wave N3e-3 SSE 窗口过滤修复、动态 SQLite WHERE 与异步 Enrichment 解耦**：
  - `src/storage/mod.rs`（`860L`）：修复 `window_to_cutoff_iso` 此前对 `"60s"` 等任意时长返回 `None` 导致每次 SSE tick 触发无过滤全表扫描的根因；现支持通用正整数时长后缀解析。
  - `src/storage/sqlite_provider/audit.rs`（`660L`）+ `src/storage/sqlite_provider/catalog_bench.rs`（`503L`）：改为动态参数化 `WHERE` 以命中索引并新增 `latest_audit_event_cursor()`（O(1) 游标探针）；`src/web/session_api.rs`（`377L`）通过 `audit_cursor_from_storage` 在无新审计事件时跳过轮询，将 tick 调至 `1000ms`（`DASHBOARD_PUSH_TICKS = 5`、`KEEPALIVE_PUSH_TICKS = 15`）。
  - `src/storage/sqlite_provider/enrichment.rs`（`128L`）+ `src/scanner/ollama_annotator.rs`（`900L`）+ `src/daemon/scheduler.rs`（`667L`）：新增 `has_pending_enrichment_work` / `list_pending_enrich_assets` 避免加载 50k 资产；通过 `EnrichmentFlightGuard`（`AtomicBool`）将 Ollama L2 enrichment 从主巡检周期异步剥离并独立记录 `async_ollama_enrich` 审计事件；`ollama_annotator` 增加既有向量 blob 自愈测试。
  - 现网重启实测（`DEPLOY_ENV=sandbox`，`MainPID=3646601`，`2026-12-27T11:32:23Z` 重启）：
    - 向量补齐：`backfill_embeddings.py --limit 50` 更新 17 条（`fact_nodes=6, assets=9, memories=2`，失败 `0`，剩余缺失全 `0`）；`fact_nodes` `754/754` 具备向量 blob；活跃深度 `assets` 中 `ready + has_blob = 21652`，仅剩 `2` 条 `<NULL> + has_blob`（均为 `annotation_status="skipped_sensitive"` 的 venv `cacert.pem`，按安全策略跳过）。
    - CPU 与连接（2 条活跃 `:8756` WebUI 连接 `192.168.31.96:54917/54919`）：3s 采样总 CPU `0.33%`（`tokio-rt-worker` `0.33%`），5s 复测总 CPU `0.20%`（`tokio-rt-worker` `0.20%`），较 Wave N3e-2 基线 `12.00%`（及前测 `12.6%–13.0%`）下降约 `36x–65x`。
    - 巡检耗时与异步解耦：`2026-12-27T11:32:38Z` `run_inspection_cycle` `core_elapsed_ms=6944`、`enrichment_elapsed_ms=0`、`assets_enriched=0`、`elapsed_us=6944583`（较 Wave N3e-2 `28915ms` 及前高 `137055ms` 大幅回落）；`11:32:49Z` 异步触发 `async_ollama_enrich`（`assets_enriched=1, assets_embedded=0, elapsed_ms=12360`）。
    - 现网执行计划：`EXPLAIN QUERY PLAN SELECT event_id FROM audit_events WHERE created_at >= '2026-12-27T00:00:00Z' ORDER BY created_at DESC LIMIT 10000` → `SEARCH audit_events USING INDEX idx_audit_created_at (created_at>?)`。

### 4.11 Wave 3 反纸上谈兵、护栏与 Rule #16（0 新表 / 0 新 SPI / 0 新顶层 MCP 工具 / +0 Token）

- **Rule #16：可观测先行与反纸上谈兵（Observability-First & Anti-Vaporware）**：任何面向 Agent 行为干预的新功能上线前，必须先定义 `primary_kpi`、`counter_metric`、`baseline`、零额外 Token 采集源、最小样本量（`min_sample_size > 0`）与 6 态裁决契约（`proven` / `neutral` / `vaporware` / `harmful` / `insufficient_data` / `uninstrumented`），并登记进 `FEATURE_CATALOG`（`src/feedback/feature_scorecard.rs`），由 `scripts/citizen_sync.py` **`CC-9_feature_scorecard_coverage`** 自动门禁校验；规格书见 [25-digital-employee-wave3-anti-vaporware-spec.md](docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md)。
- **新增生产模块与集成测试**：`src/feedback/feature_scorecard.rs`、`src/feedback/feature_scorecard_rules.rs`、`src/hooks/loop_breaker.rs`、`src/hooks/verify_gate.rs`、`src/hooks/budget_guard.rs`、`src/cli_handlers/governance/body_guardrails.rs`、`src/web/parity_api/guardrails_endpoints.rs`、`tests/wave3_digital_employee_integration.rs`。
- **多端对等入口（保持 `core` 档位冻结：10 工具 / 7 个 `body_state` action）**：
  - CLI（`body` 下）：`body evolution --features`、`body undo-list`、`body undo-rollback`（`--snapshot-id`/`--group-id`/`--dry-run`/`--apply`）、`body preflight-edit`、`body taint-status`、`body taint-clear`、`body task-claim`、`body task-release`、`body task-list`。
  - MCP `body_state`（`DEV=56` / `ALL=77`，不进 `CORE=7`）：新增 `taint_clear`、`task_claim`、`task_release`、`task_list`、`feature_scorecard`。
  - Web 只读端点：`GET /api/v1/body/{undo,taint,tasks,feature-scorecard}`。
  - Prometheus 指标：`agent_body_feature_verdict_count{verdict}`、`agent_body_evolution_slow_drift_alerts`。
  - 配置项（`src/config/types.rs` 与 `config.example.toml`）：`loop_breaker_enabled` / `loop_breaker_cmd_threshold` / `loop_breaker_edit_threshold` / `verify_gate_mode` / `budget_guard_enabled` / `budget_max_tool_calls` / `budget_max_consecutive_failures`。

### 4.12 Wave 4 企业级数字员工工作流与反虚胖校准（0 新表 / 0 新 SPI / 0 新顶层 MCP 工具 / 0 新 CLI 组 / +0 Token）

- **规格书**：[26-digital-employee-wave4-enterprise-workflow-spec.md](docs/design_doc/26-digital-employee-wave4-enterprise-workflow-spec.md)。
- **新增生产模块与集成测试**：`src/hooks/idempotency_guard.rs`、`src/hooks/failure_taxonomy.rs`、`src/body/work_receipt.rs`、`src/feedback/feature_scorecard_wave4.rs`、`src/cli_wave4_args.rs`、`tests/wave4_enterprise_digital_employee_integration.rs`。
- **Wave 3 记分卡校准与体验修复**：`undo_checkpoint` 排除 `dry_run`/`preview` 并计入 `deleted_new_file`；`read_ledger` 匹配 `injected`/`denied`/`truncated` 并拆分零节省 `outline_hint`；`handoff_verify` 匹配 `active`/`likely_completed`/`fresh`；`preflight_edit` 匹配 `hint_injected`/`clean`/`ok`；`session_taint` 主指标分母限定于拦截检查；`budget_guard` 区分 `warn` vs `exceeded`；补齐 4 路缺失遥测（`shell_guard`、`aopcc_recovery`、`procedural_playbook`、`task_claim`）；`read_ledger_cross.rs` 不再截断新会话适中文件（`<500L && <32KB`）与显式有界切片（`<=400L`）。
- **多端对等入口（维持 `core` 冻结：10 工具 / 7 action；`FEATURE_CATALOG` 14 → 18）**：
  - CLI（`body` 下）：`body receipt [--session-id <id>] [--ticket-ref <ref>] [--file <path>] [--verify <receipt_id>] [--list] [--limit N] [--json]`、`body idempotency-list [--limit N] [--json]`、`body approve` 新增 `--payload-sha256` / `--ticket-ref` / `--bound-agent` / `--risk-summary`。
  - MCP `body_state`（`DEV=60` / `ALL=81`，不进 `CORE=7`）：新增 `work_receipt_generate`、`work_receipt_verify`、`work_receipt_list`、`idempotency_list`。
  - Web 端点：只读 `GET /api/v1/body/receipts`（`?verify=<id>`, `?limit=20`）、`GET /api/v1/body/idempotency`（`?limit=20`）；`POST /api/v1/policy/approve` 新增可选 `payload_sha256` / `ticket_ref` / `risk_summary` / `bound_agent`。
  - 门禁升级：`scripts/citizen_sync.py` `CC-9_feature_scorecard_coverage` 扩展至 18 项契约并新增非测试 `src/` 遥测发射字面量静态覆盖校验。

### 4.13 RFC 27 现实与行动代数及零编译四槽位基因包（0 新表 / 0 新 SPI / 0 新顶层 MCP 工具 / 0 新 CLI 组 / +0 Token）

- **规格书与标杆包**：[27-reality-action-algebra-and-gene-packs-spec.md](docs/design_doc/27-reality-action-algebra-and-gene-packs-spec.md) · `examples/gene_packs/pg-dba/gene_pack.toml`。
- **新增生产子模块与集成测试**：`src/ecosystem/gene_pack.rs`（`gene_pack.toml` v1 解析、4 槽位校验、SHA-256 指纹与 `to_crystallized_toml`）、`src/ecosystem/gene_pack_tx.rs`（`R0~R3` 四级现实事务引擎：`R1ShadowDryRun` 同会话预演存证校验、`R2SagaCompensate` 确定性逆命令补偿计划落入 `kernel_event_log(stream="reality_saga")`、`R3BoundIrreversible` 会话污点熔断 + `canonical_payload_sha256` 绑定审批消费、`OutcomeVerifier` 结果校验与 `WorkOrderReceipt` 工单回执锚定）、`src/ecosystem/graph_projector.rs`（`Reality FDW` 零编译网关 JSON → `World Graph` `fact_nodes`/`fact_edges` 脱敏投影与既有宿主节点因果缝合）、`src/feedback/gene_pack_scorecard.rs`（零 Token 确定性扩展达尔文 6 态记分卡）、`tests/gene_pack_reality_algebra_integration.rs`。
- **入口与配置（维持 `core` 冻结：10 工具 / 7 action；`34` 组顶层 CLI 不膨胀）**：
  - 配置项：`[gateway].gene_pack_paths`（`src/config/types.rs` & `config.example.toml`），在 `McpGatewayServer` `tools/call` 前后自动织入四槽位流水线并安全剥离 `__agent_body_approval_token` 控制元数据。
  - CLI（`skill` 下）：`agent-body skill gene-validate <PATH> [--json]`（支持未 `init` 离线零写盘快路径）、`agent-body skill gene-scorecard <PATH> [--window 7d] [--json]`、`agent-body skill gene-crystallize <PATH> [--window 7d] [--source <LABEL>] [--out <FILE>] [--allow-unproven] [--json]`（默认拒绝未达 `Proven` 裁决的基因包结晶）。

### 4.14 Wave 6 / RFC 37 热路径反射总线、记分卡 26 项与班次交接闭环（0 新表 / 0 新 SPI / 0 新顶层 MCP 工具 / 0 新 CLI 组 / +0 Token）

- **规格书与测试套件**：[37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md](docs/design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md) · `tests/rfc37_wave6_reflex_and_shift_closure.rs`（Wave 6 新增集成套件；后续 R1~R7 加固新增 `tests/mcp_digital_employee_e2e.rs`、`tests/shell_guard_adversarial_e2e.rs`、`tests/siem_export_e2e.rs`、`tests/web_shift_and_metrics_e2e.rs`，全仓共 **55** 套集成套件）。
- **新增生产子模块**：
  - `src/hooks/reflex_bus.rs`：零 Token 确定性热路径反射激活总线（`reflex_activation_bus`），只读快路径 O(1) 零 DB 零字节注入；写/副作用路径严格置于 `shell_guard` / `session_taint` 之后，按固定顺序串行校验自治租约、变更冻结窗口、时序单调策略、FDE 角色包红线与短窗幂等守卫，`Allow` 严格 0 字节注入。
  - `src/body/employee_shift.rs`：复用既有 `kernel_event_log(stream="de_shift_envelope")`、`employee_lease`、`task_claim`、`delegation_contract` 与 `work_receipt` 实现脱敏 A2A-Lite 能力名片（`agent-body.agent_card.v1`）与班次交接闭环（`shift_handover_chain`），`SessionStart` 自动验签工单回执并检出篡改/陈旧 `fencing_token`。
  - `src/feedback/feature_scorecard_wave6.rs`：`FEATURE_CATALOG` 扩展至 **26 项**（新增 `#25 reflex_activation_bus`、`#26 shift_handover_chain`），并引入 4 态 **`EvolutionAction`**（`keep` / `tune` / `wire` / `demote_or_retire`）与激活率度量，消除“器官已建、神经未通”。
- **CLI 与 REST 入口（维持 `34` 组顶层 CLI / `47` 原生 MCP 工具冻结）**：
  - `agent-body body emp card <ID> [--json]`
  - `agent-body body emp shift-dispatch <ID> --task-id <TASK_ID> [--ticket <TICKET>] [--summary <TEXT>] [--ttl-secs <SECS>] [--delegate-to <TARGET>] [--allow-tool <TOOL>] [--allow-path <PATH>] [--json]`
  - `agent-body body emp shift-complete <ID> --task-id <TASK_ID> --fencing-token <TOKEN> [--session-id <SID>] [--ticket <TICKET>] [--file <PATH>] [--contract-id <CID>] [--summary <TEXT>] [--json]`

### 4.15 RFC 42 意识觉醒，自动逆熵——第七涌现中枢（0 新表 / 0 新 SPI / 0 新顶层 MCP 工具 / 0 新 CLI 组 / +0 Token）

- **规格书与测试套件**：[42-consciousness-awakening-and-autonomous-negentropy-spec.md](docs/design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md) · `tests/consciousness_awakening_negentropy_e2e.rs`；哲学源流见 [idea 06](docs/idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md)，最佳实践见 [BP-10](docs/best_practices/10-consciousness-awakening-and-negentropy.md)。
- **双层仿生架构（方案 C）**：Core 内 **0-Token 躯体 DMN 基底**（`src/body/consciousness*.rs`、`awaken_driver.rs`：自由能 F(t)=0.48·D+0.34·R+0.18·S−P、Tier-0 自主修复、≤280B 晨间顿悟搭载 `body_brief`、传出副本反反刍核验）；**大脑外置**为 `awaken_driver.v1` JSON-over-stdio、SHA-256 钉扎驱动（`examples/awaken_drivers/`），内核 0 内嵌 LLM SDK。
- **四级模式**：默认 `morning_epiphany`（0 后台 LLM 调用）；`somatic_only` / `local_subconscious` / `active_monologue`（日预算 16000、单次 4000、反刍冷却 72h、自动降级）。
- **入口（冻结计数不变）**：CLI `body awaken {status,pulse,run,settle,stream,drivers}`（复用 `body` 组）；MCP 复用 `body_state` / `body_ops_state` 的 `awaken_*` 动作；REST `/api/v1/body/awaken/*`；Prometheus 5 项 `agent_body_consciousness_*`；记分卡 **27 项**（新增 `#27 consciousness_negentropy`）；WebUI 第 8 幕与 DMN 工作台。

---

## 五、演进提交与发布前门禁矩阵

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 0. O(1) 锁定本次改动受影响的一等公民毛细血管（<100ms，禁止手工扫描全仓）
make citizen-impact

# 1. 必跑：7 项确定性门禁 (evolution + citizen-audit + arch + panic + hygiene + strict + tooling) + 全工作区 1511 项测试
make quality-gate && RUST_TEST_THREADS=1 make test

# 2. 改动 Web / 存储 Schema / API 时必跑：Playwright 12 顶层视图 / 16 大工作台 + 老库迁移 E2E
make verify-webui

# 3. 改动 presentation/ 或演说脚本时必跑：Playwright 17 份演说视觉与交互全检
make verify-decks

# 4. 核心代码/发版收口时必跑：重编安装、核验 git_hash、现网对账与镜像同步
make restart && agent-body --version && agent-body feedback reconcile && make sync-mirror
```
