---
name: agent-body-doc-writer
description: 指导 Agent 编写与同步 agent-body 使用手册（`docs/manual/`）、根目录 `README.md` 与公众技术长文（`docs/markdown/`），严守代码事实第一、实跑验证、图表无错渲染与门禁防漂移规范。适用于新增特性或重构后的文档更新。
---

# Agent Body 文档编写与手册迭代技能 (agent-body-doc-writer)

> **定位**: 本技能驻留在 `agent-body` 项目内部（`skills/agent-body-doc-writer/SKILL.md`），是指导任何接手该项目的 AI Agent（无论是主 Agent 还是文档 Subagent）高保真、可复现、接地气地编写与迭代项目根目录 `README.md`、`docs/manual/` 分卷技术手册与 `docs/markdown/` 对外深度长文的操作指南。

---

## 一、核心原则与写作戒律（红线）

写技术文档不是堆砌名词，更不是凭空编造。编写本项目的任何文档，必须严格遵守以下 **六大铁律**：

1. **代码真实性第一（Zero Hallucination）**：
   - 所有的命令参数、子命令名称、配置项键名、MCP 工具名称（共 47 个）、JSON 返回结构，必须直接源自 `src/` 源码（如 `src/cli_args.rs`, `src/cli_subcommands.rs`, `src/cli_subcommands/{data,ops}.rs`, `src/api/mcp_schemas*.rs`, `src/api/mcp_tools/mod.rs`, `src/config/mod.rs`, `src/body/`），绝不允许擅自发明不存在的命令或参数。
   - 遵循 **三层命名兼容纪律**：对外文档叙事统一围绕 **「脑体分离 · Agent 本体（宿主机具身底座）」**，同时工程标识（`agent-body`、`body_*`、`~/.agent-body/`）100% 保持原样不误导改动。
   - 凡涉及运行依赖、环境要求与部署配置，必须严格注明**“必选 (Required)”**与**“可选 (Optional)”**，并在 [INSTALL.md](../../INSTALL.md) 与 [config.example.toml](../../config.example.toml) 中保持事实对齐。
2. **命令必须实跑验证（Execution-Verified）**：
   - 文档中凡是贴出的 CLI 输出、curl 返回或 JSON 示例，**必须使用编译出来的实际二进制执行一次**（例如 `./target/release/agent-body env port 22`、`./target/release/agent-body links audit`），捕获真实输出后贴入，严禁“凭印象编造输出”。
3. **通俗易懂与直击痛点（小白听得懂，架构师有共鸣）**：
   - 开篇不讲枯燥概念，先讲**场景痛点**（“为什么 Agent 换了个会话就乱放文件？”、“为什么启动测试服务会把宿主机端口打架打崩？”、“改动一个公共脚本怎么知道下游哪几个 cron 会挂？”）；
   - 用大白话类比解释核心机制（例如：黑名单浅层阻断 = “敲门但不进屋”，防止把 node_modules 万级无用碎片扫爆数据库；宏微双层联邦 = “Agent 本体管城市交通网，CodeGraph 管大楼内部房间”）。
4. **全套结构化排版与防渲染踩坑**：
   - 代码块标注具体语言（`bash`, `json`, `toml`, `sql`）；
   - 所有 Mermaid 图必须使用标准语法（节点文字含特殊符号或括号必须用双引号包裹，如 `node["描述 (详情)"]`），布局美观，避免文字重叠或溢出；
   - 矢量图解必须先落盘为独立 SVG 文件（统一置于 `docs/markdown/svg/`），在 Markdown 中使用标准图片语法引用对应 SVG 路径；
   - 全局相对链接与文件引用必须 100% 真实有效，严禁出现断链或死链。
5. **双轮驱动 × 16 类一等公民 O(1) 同步机制**：
   - 先运行 `make citizen-impact` 锁定本次代码变动真正波及的毛细血管（源码注释/Rustdoc、`tests/`、CLI `--help`、MCP/Web、`config.example.toml`、Schema、Benchmark、根目录 `README.md`、`docs/manual/`、`docs/releases/`、`docs/markdown/` 与 `presentation/`），**严禁盲目全仓扫描**；
   - 收口强制通过 `make citizen-audit` **9 项**动态交叉审计（`CC-1~CC-9`，含 `CC-9_feature_scorecard_coverage`），确保每条战线 0 漂移、0 断链。
   - **事实优先 / 严禁编造数字**：SQLite 表数（当前 `33` = `27` 实表 + `6` FTS5 虚表）、集成测试套件数（当前 `72` 个 `tests/*.rs`）、`body_state` action 数（当前 `7/78/105`）与 `verified_tests` 一律以代码和实测输出为唯一真相源；未重跑的测试总数必须如实标注“待实跑回填”。
6. **断点式增量推进**：
   - 当需要重构或批量撰写 `docs/manual/` 多章节长手册时，必须在 [docs/manual/README.md](../../docs/manual/README.md) 中维护章节目录进度清单，按章节串行步进。

---

## 二、文档目标受众与手册目录体系架构

### 2.1 读者画像
1. **AI Agent 本身**：通过阅读 `README.md` 和 `docs/manual/04-mcp-integration.md`，知道如何通过 stdio MCP 挂载Agent 本体，在开工时主动调用 `body_brief`。
2. **普通开发者与工程师**：希望能一条命令安装并作为后台守护进程跑起来，规范本地文件和记忆。
3. **系统架构师与平台运维**：关心安全隐私（数据是否全部本地 SQLite）、资源消耗（CLI/MCP 单次 `< 15 MB`，全功能常驻守护含 Web/DuckDB `< 90 MB`）、分级扫描黑名单阻断、端口防撞以及宏微代码拓扑穿透机制。

### 2.2 `docs/manual/` 目录落地的标准分卷体系
`docs/manual/` 目录下已建立规范的 10 卷技术手册体系：

```
docs/manual/
├── README.md                      # 手册全景导航、章节说明与阅读路线
├── 01-getting-started.md          # 快速上手与编译部署
├── 02-core-concepts.md            # 核心理念与设计哲学（三位一体与分级扫描）
├── 03-cli-reference.md            # 全量 CLI 命令行实战字典
├── 04-mcp-integration.md          # Agent 接入与 MCP 协议指南（47 个原生工具）
├── 05-daemon-and-watcher.md       # 守护进程与 inotify 实时监听
├── 06-advanced-features.md        # 进阶特性指南（断链修复、GC、记忆生命周期、TUI）
├── 07-troubleshooting.md          # 故障诊断与常见问题 (FAQ)
├── 08-web-dashboard.md            # Web UI 2.0 昼夜蓝图、拓扑大屏、路演剧场与实证基准
├── 09-hooks-integration.md        # HOOK 驱动集成引擎与 Pipeline 编排
└── 10-benchmark-and-roi.md        # 实证 Benchmark 与生产效能存证账本
```

---

## 三、文档编写与迭代五步工作流

```mermaid
flowchart TD
    A["步骤 1: 提取代码事实<br/>(核对 src/ 源码中的 CLI、MCP 与存储结构)"] --> B["步骤 2: 实操命令获取真实输出<br/>(运行 target/release/agent-body)"]
    B --> C["步骤 3: 拟定或更新章节草稿<br/>(落盘至 docs/manual/、README.md 或 docs/markdown/)"]
    C --> D["步骤 4: 渲染合规性与死链自检<br/>(运行 Python 链接检查器 + Mermaid 校验)"]
    D --> E["步骤 5: 提交前三段式小结<br/>(同步 shared_git 镜像，提供 Commit 建议)"]
```

### 步骤 1: 提取代码事实
在动笔前，Agent 必须快速查阅：
- `EVOLUTION_GUIDE.md` & `ISSUE.md`：双引擎自进化活地图、27 模块 / 47 工具 / 66 核心 SPI + 13 窄能力 SPI（含 `FactEdgeLookupStore`，另含 `AnalyticsProvider`）/ 33 表（27 实表 + 6 FTS5 虚表）/ 51 套 `tests/*.rs` 集成测试 + 3 微内核 Crate / 13 `contrib/` 扩展 / 3 精简发行版与 10 大演进场景触点矩阵（最新测试总数以 `make evolution-check` / `EVOLUTION_GUIDE.md` `verified_tests` 为唯一真相源，严禁编造）；
- `kernel/`、`contrib/`、`distributions/` 与 [20-plugin-microkernel-architecture-spec.md](../../docs/design_doc/20-plugin-microkernel-architecture-spec.md) / [21-observability-and-telemetry-spec.md](../../docs/design_doc/21-observability-and-telemetry-spec.md) / [22-pg-tx-memory-spi-a-to-b-spec.md](../../docs/design_doc/22-pg-tx-memory-spi-a-to-b-spec.md) / `24` / [25-digital-employee-wave3-anti-vaporware-spec.md](../../docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md) / `26`~`37`（含 [37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md](../../docs/design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md)）：纯微内核契约、标准五件套扩展、全栈可观测闭环、现实与行动代数、RFC 28 领域拆分 4 KiB 预算、Wave 3~6 数字员工企业执行内核与热路径反射激活总线；
- `src/cli_args.rs` & `src/cli_handlers/*`：当前支持的所有 34 个顶级子命令与 flags 参数；
- `src/api/mcp_schemas.rs`、`src/api/mcp_schemas_ops.rs`、`src/api/mcp_schemas_domains.rs` & `src/api/mcp_tools/mod.rs`：当前注册的全部 **47 个原生 MCP 工具** 名与 inputSchema；
- `src/body/`：Agent 本体中枢（`BodyManifest`、`ContinuityCapsule`、`HomeostasisVitals`、`AutonomyEnvelope`、`ShadowAbEngine`、`perf/*`）；
- `src/config/mod.rs`：当前的 `config.toml` 配置项结构体（含 `AGENT_BODY_CONFIG`、`[workspace]` 与三态 `[runtime]`）；
- `src/storage/schema.sql` & `src/storage/sqlite_provider/schema_reconcile.rs`：预置的 8 大放置规则、分级扫描策略与老库事务式无损自愈；
- `src/links/` & `src/fact/`：`L1_EXPLICIT`/`L2_STRUCTURAL`/`L3_SEMANTIC` 分层加权图谱、断链体检规则与 CodeGraph 穿透接口；
- `src/brief/optimistic.rs` & `src/hooks/diagnoser.rs`：AOPCC 开工乐观直通租约、三态并发分类器与 `<2ms` 碰壁处方自愈；
- `src/mesh/`：`MeshEnvelope v1.0` HMAC-SHA256 签名防重放、跨机图谱、双向脱敏对话与沙盒收件箱投递；
- `src/feedback/` & `src/audit/`：`user_feedback.md` 双向同步、`FreshnessReconciler`、`P1~P5` 自进化探针与双域审计流水；
- `src/benchmark/`：`v4.1` 实证评测引擎（`W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4` + `PR-01~16`）；
- **活体治理 9 大核心模块与环境变量参考**：`src/memory/{revision,override_engine}.rs`（分级降级与 Append-Only 原子覆盖）、`src/scanner/semantic_chunks.rs`（`asset_segments` 切片）、`src/ecosystem/{skill_vault,governance}.rs`（SKILL 冷库与 4D 碰撞防重）、`src/hooks/write_through.rs`（三道写穿屏障）、`src/session/ephemeral_ledger.rs`（临时环境回收账本）、`src/feedback/anti_entropy.rs`（6D 反熵增三端对等）、`src/web/{policy_guard,parity_api/*}.rs` 与前端 `07_fact_manual.js` / `08_memory_override.js`（文档须如实区分 WebUI+REST 与仅 REST 入口，并同步核对 `docs/manual/06-advanced-features.md` 第 19 节 42 个 `AGENT_BODY_*` 环境变量参考）。

### 步骤 2: 实操命令获取真实输出
针对文档中需要出现的示例，在终端中以 release 二进制执行捕获：
```bash
./target/release/agent-body place suggest --type script --name demo_tool --intent "数据抓取"
./target/release/agent-body env port 22
./target/release/agent-body links audit
./target/release/agent-body links impact <workspace>/shared_proj/demo.py
./target/release/agent-body links codegraph <repo-root> StorageProvider
```
将真实返回结果原汁原味地嵌入文档代码块中。

### 步骤 3: 结构化撰写规范
每个命令或工具的介绍必须遵循 **四段式结构**：
1. **这是什么（一句话大白话直击核心）**；
2. **为什么需要它（解决什么痛点、不用的严重后果）**；
3. **真实调用示例与参数说明（含 CLI 与 MCP 对应方法）**；
4. **实际返回输出与结果解读**。

### 步骤 4: Markdown、SVG 与死链自检
- **代码块语法声明**：严格区分 `bash`、`json`、`toml`、`sql`；
- **Mermaid 括号转义**：
  - 错误写法: `A[客户端(Agent)]`
  - 正确写法: `A["客户端 (Agent)"]`
- **SVG 图表规范**：矢量图保存为独立 `.svg` 文件置于 `docs/markdown/svg/`，保证自适应与文字高对比度无遮挡；
- **死链检查与防漂移门禁**：运行 `make quality-gate`（含 `make evolution-check` 动态校验模块/工具/SPI/表/微内核/周边/发行版/Benchmark 计数锚点与活跃 `.md` 0 死链、`make citizen-audit` **9 项**交叉审计（含 `CC-9_feature_scorecard_coverage`）+ `make arch-check` 防腐边界门禁）；默认已解耦 `presentation/*.html`（需 `--include-decks` 显式纳入）且严禁擅改 `presentation/*.html` 或在无实证时篡改指标；涉及 Web UI 变更时追加 `make verify-webui`；并自检 URL 内无 `**bold**`、无未配对 `$...$` 冲突与 Mermaid 括号双引号包裹。

### 步骤 5: 交付检查与 Commit
- 检查 `README.md`、`docs/manual/` 与 `docs/src_doc/` 是否无缝互引；
- 交付三段式小结给用户，并附上规范的 Git Commit Message；
- 同步更新 `~/new/shared_git/agent-body` 开源镜像。

---

## 四、文档风格与表达指南（"德哥"接地气风范）

- **杜绝官话套话**：不要写“本系统采用了高效的分布式协同机制”，而要写“Agent 本体死守一条原则：白名单深挖到底，黑名单绝不下钻，哪怕你目录里有十万个 node_modules 垃圾碎片，也绝不把 SQLite 扫爆”。
- **注重实战场景**：多举具体路径（如 `~/new/shared_proj/`, `~/new/work/`, `~/new/tmp/`, `~/new/skills/`）。
- **善用图解**：复杂的数据流动与生命周期，用 Mermaid 流程图直观表现；系统全景架构与宏微联邦用矢量 SVG 清晰展示。

---

## 五、自检 Checklist（发布文档前必对）

- [ ] 文档中的 CLI 命令是否与 `src/cli_args.rs` / `src/cli_subcommands.rs` / `src/cli_subcommands/{data,ops}.rs`（34 个顶级子命令）中的定义 100% 吻合？
- [ ] 文档中的 MCP 工具名是否与 `src/api/mcp_schemas.rs` / `src/api/mcp_schemas_domains.rs` / `src/api/mcp_tools/mod.rs`（共 47 个）100% 吻合？
- [ ] 文档中贴出的 JSON 输出是否经过实际命令运行捕获，而非凭空假想？
- [ ] Mermaid 节点文字中的括号是否全部加了双引号（防渲染崩溃）？
- [ ] 矢量 SVG 资源是否已独立落盘于 `docs/markdown/svg/` 并在 Markdown 中以标准语法正确引用？
- [ ] `README.md` 是否已同步最新「Agent 本体」架构、全量 47 个 MCP 工具与演进路线？
- [ ] `docs/manual/` 目录下的 10 卷分卷手册超链接是否全部有效无死链？
- [ ] 是否已通过 `make quality-gate`（含 `evolution-check` 零漂移、`citizen-audit` `CC-1~CC-9`、0 断链与 `arch-check` 架构边界检查）并对齐四大发行版（旗舰版 + 3 精简发行版）口径？
- [ ] 文档中的 SQLite 表数（`33 = 27 + 6`）、集成测试套件数（`72`）、`body_state` action 数（`7/78/105`）是否均经源码核实且无编造数字？
