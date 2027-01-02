# 宏观定位与竞品全景：Agent Body 到底站在哪条赛道，凭什么赢得未来 3–5 年？

> **作者**：digoal德哥  
> **适用读者**：技术 VP / 首席架构师 / 开源贡献者 / 企业 AI 落地负责人（FDE）  
> **项目地址**：[`https://github.com/digoal/agent-body`](https://github.com/digoal/agent-body) · **当前版本**：`v1.6.0`（`2026-12`）  
> **前置阅读**：[为什么 AI Agent 需要「脑体分离」的本体底座](why-agent-needs-agent-body.md) · [三象限护城河与商业激励推演](../idea_doc/05-strategic-moat-and-vendor-incentives.md) · [竞品实跑基准规格书](../design_doc/12-competitor-benchmark-spec.md)

---

## 大脑已经卷成红海，身体才刚刚开始通电

这两年聊 AI 基础设施，大家的注意力几乎全挤在了“怎么让大脑更聪明、怎么把对话存下来、怎么把工具接进来”。大模型能力季度级跃迁，编排框架层出不穷，向量库和记忆中间件一个接一个冒出来。

但如果你真把 Claude Code、Cursor、Codex 或内部自研 Agent 放进企业宿主机，去碰工单、改数据库、跑 CI/CD、管后台服务，很快会发现一个残酷的错位：**卡住 AI 上生产的，往往不是模型智商，而是它没有“物理身体”**。

- 它不知道今天这台机器上 `8080` 端口被谁占着，也不知道改完一个公共脚本会牵连凌晨哪几个定时任务；
- 上午在 Claude 里排完一半故障，下午切到 Codex 又从零摸黑；
- 第三方 MCP 工具一个响应里藏一段提示词注入，就能顺着统一注意力流把凭据套走；
- 多个数字员工并发抢同一目录、同一工单，没有互斥锁也没有 `fencing_token`，改完连个防篡改回执和一键撤回都没有；
- 装了一堆“记忆系统”“治理插件”，老板问一句“到底省了多少钱、拦了多少事故、哪个员工靠谱”，没人拿得出环外可证伪的账本。

从第一性原理拆开看，今天的 AI 生产栈正在清晰地分化成四层：

| 层级 | 核心职责 | 典型代表 | 是否 `agent-body` 主阵地 |
|---|---|---|---|
| **L4 · 模型与对话大脑层** | 推理、规划、代码生成 | Claude / Gemini / GPT / 国产大模型、Claude Code / Cursor / Codex | ❌ 不造模型，随时可热切换 |
| **L3 · 业务编排与工作流层** | 多步骤 ReAct、审批流、ITSM/BPM | LangGraph、Dify、CrewAI、企业既有工单流 | ❌ 互补协作，不替代编排器 |
| **L2 · 记忆、上下文与 MCP 网关层** | 事实抽取、图谱记忆、工具路由聚合 | Mem0、Letta、Zep/Graphiti、Cognee、OpenViking、LangMem、ToolHive、Docker MCP | ⚖️ 局部重叠（跨脑主权与轻量 Gateway），但视角不同 |
| **L1 · 宿主机具身底座与数字员工控制面** | 物理感官、环外 Fail-Closed 门禁、跨进程并发锁、微快照撤回、FDE 入职与数字员工绩效审计、四层可扩展内核 | **Agent Body (`agent-body`)** | ✅ **核心主阵地** |
| **L0 · 强隔离执行与底座基础设施层** | MicroVM/容器强隔离、KMS 密钥托管、OLTP 主数据、SIEM 日志中心 | E2B、Docker/gVisor、Vault/KMS、PostgreSQL/DuckDB/SeekDB | ❌ 互补协作（句柄引用与插件外挂） |

一句话定性 `agent-body` 所在的赛道：**「宿主机具身底座 & 数字员工控制面（Host-Resident Embodiment & Digital Employee Control Plane）」**。

---

## 全景赛道图谱：用四象限把 14 类玩家摆上桌面

拿“记忆库”去和“宿主机控制面”硬比，就像拿 Redis 和 Kubernetes 比——维度没对齐，得出的结论一定失真。为了看清真正的位置，我们取两个最决定生产命运的坐标轴：

- **横轴（作用平面与运行形态）**：从左端的「对话层 / 云端 / 旁路记忆」，到右端的「宿主机物理层 / 本地控制面」；
- **纵轴（工程确定性与企业治理深度）**：从底端的「概率驱动 / 软提示词引导」，到顶端的「确定性 Fail-Closed 治理 / 生产可验收」。

![Agent 基础设施赛道定位与竞品四象限图](svg/competitive-quadrant.svg)

这张图把当前活跃的开源项目与相邻产品清晰切成了五个阵营，也顺带标出了谁是直接交集、谁是天生搭档：

1. **记忆与上下文引擎阵营（Q2 / Q3 左侧）**：代表有 [`Mem0`](https://github.com/mem0ai/mem0)、[`Letta`](https://github.com/letta-ai/letta)（原 MemGPT）、[`Zep`](https://github.com/getzep/zep) / [`Graphiti`](https://github.com/getzep/graphiti)、[`Cognee`](https://github.com/topoteretes/cognee)、[`OpenViking`](https://github.com/volcengine/OpenViking) 以及 LangChain 生态的 LangMem。它们把“记住对话与文档”做得很深——Mem0 擅长轻量 API 化用户记忆，Letta 擅长 OS 式自改记忆运行时，Zep/Graphiti 擅长双时态知识图谱，Cognee 擅长非结构化文档图谱入库，OpenViking 创新地用 `viking://` 虚拟文件系统组织上下文。但它们的重心都在**认知与内容层**，默认假设运行在应用进程或后端集群里，天生不感知宿主机的 `/proc`、监听端口、定时任务和进程锁。
2. **原生助手内置记忆与轻量任务链（Q3 下方）**：Claude Code / Cursor / Codex 的单端记忆，以及 [`Beads`](https://github.com/steveyegge/beads) 这类轻量图式任务链。胜在零配置、贴身顺手；短板也极其明显——原生记忆强绑定自家客户端，换大脑即失忆，且卖 Token/席位的商业模式注定了厂商不可能替你做激进的跨厂商防浪费审计。
3. **MCP 网关与分发平台阵营（Q1 边缘 / Q4 右下）**：代表是 Stacklok 的 [`ToolHive`](https://github.com/stacklok/toolhive) 与 [`Docker MCP Gateway`](https://github.com/docker/mcp-gateway)。Docker 擅长在开发者本机用签名容器隔离启动三方 MCP；ToolHive 把 MCP 的生命周期管理、vMCP 聚合与 K8s Operator (`MCPServer` CRDs) 做到了云原生生产级。它们是**极佳的北向工具网关**，但并不负责宿主感官图谱、跨脑接力记忆、编辑前哨微快照、死循环熔断或数字员工 OKR/KPI 治理。
4. **语义护栏与云端隔离沙箱（Q2 上 / Q4 左下）**：代表是 [`NeMo Guardrails`](https://github.com/NVIDIA/NeMo-Guardrails) 与 [`E2B`](https://github.com/e2b-dev/e2b)。NeMo 守的是“说了什么”（对话流语义防火墙），E2B 守的是“代码在哪跑”（云端 MicroVM 一次性沙箱）。两者都不是 `agent-body` 要替代的东西——恰恰相反，生产上把它们串起来才最稳。
5. **本地 VFS 与编排框架（Q4 右下 / Q2 中上）**：代表是 AgentFS（SQLite VFS 文件审计）与 [`LangGraph`](https://github.com/langchain-ai/langgraph)（状态图工作流编排）。前者把文件操作落盘进 SQLite VFS 做审计，但缺乏分级扫盘阻断、放置规约与多 Agent 死锁消解；后者负责业务流程编排，与 `agent-body` 的宿主机控制面完全正交。

而右上角 **Q1「宿主机具身底座 & 数字员工控制面」**，恰恰是目前全球开源生态里最稀缺的蓝海——**既驻留宿主机物理层零幻觉感知，又以确定性非 LLM 代码实现 Fail-Closed 治理、跨脑主权、企业执行语义（幂等/审批/Saga/回执）与数字员工组织化运营（FDE 岗位包 / DEID / OKR）**。

---

## 硬实力正面对决：12 维客观对比大表

为了避免“王婆卖瓜”，以下对比严格守住两条红线：**① 竞品侧只写开源仓库可核验的架构事实、主语言与协议，不编造任何竞品跑分数字；② Agent Body 侧所有数字均来自 `v1.6.0` 仓内实测报告与自动化门禁。**

| 对比维度 | **Agent Body (`v1.6.0`)** | Mem0 / LangMem | Letta (MemGPT) | Zep / Graphiti | Cognee / OpenViking | ToolHive / Docker MCP | NeMo Guardrails / E2B |
|---|---|---|---|---|---|---|---|
| **主语言与交付形态** | **Rust 单二进制**（旗舰版内嵌 Web UI；精简发行版 3.9–6.7 MB） | Python / TS SDK & API 服务 | Python / TS 有状态守护运行时 | Go / Python / TS 服务 + 图库 | Cognee: Python；OpenViking: Python / Rust / C++ | Go（CLI / K8s Operator / 容器插件） | NeMo: Python SDK；E2B: TS/Python SDK + Go 底座 |
| **外部基础设施依赖** | **0 外部依赖**（SQLite FTS5 内嵌；PG / DuckDB / SeekDB 可按需外挂） | 向量库 / Qdrant / PG (`pgvector`) 等 | PostgreSQL (`pgvector`) + 运行时 | 专用图库（Neo4j / FalkorDB） | 图库/向量库或导入 `viking://` 虚拟目录 | 容器运行时（Docker / K8s） | E2B 依赖云端/自建 MicroVM 集群 |
| **跨大脑零锁定连续性** | **原生核心**（6 客户端共享 `<=300 tok` 脱敏胶囊；`Track 3` 总 Token **`-47.28%`**） | 通过 API 共享事实，无客户端接力胶囊 | 偏重自身 OS 式 Agent Harness | 通过服务 API 共享实体图谱 | 偏重文档/知识库检索 grounding | 共享工具面，不管记忆接力 | 不负责跨会话记忆 |
| **宿主机物理感官** | **原生 `/proc` / `libproc` / Watcher**（端口防撞、Cron、进程、零 eBPF 写穿屏障） | 无 | 无（面向虚拟内存块 / MemFS） | 无 | 无（需先导入文档/目录） | 无 | 无 |
| **环外确定性安全控制** | **中央 PDP `P99=28µs` + IFC 污点保险库 + CaMeL v2 + 对抗 `42/42 (0% ASR)`** | 无（偏重记忆抽取而非工具拦截） | 依赖模型自调用与外层护栏 | 专注实体时间一致性 | 无环外工具硬门禁 | 容器隔离 / 工具级 RBAC | NeMo: 语义对话护栏；E2B: MicroVM 隔离 |
| **MCP 网关与供应链钉扎** | **内置 `mcp --gateway`（SHA-256 钉扎 Fail-Closed + 递归注入扫描，回环 `P99 < 2ms`）+ `shim`（`p50=1µs`）** | 无 | 非专用 MCP 网关 | 无 | 非专用 MCP 网关 | **极强**（ToolHive vMCP + K8s CRD；Docker 签名镜像） | 无 |
| **多 Agent 并发与死锁** | **互斥租约 + WFG 死锁消解 + `task_claim` CAS（12 Agent 零脑裂）+ TTL CoW 分支** | 无宿主级文件/端口锁 | 单体状态管理为主 | 无宿主级并发控制 | 无 | 面向服务调度，非文件/端口锁 | 无 |
| **企业执行与组织治理** | **幂等去重 · 载荷绑定审批 · Saga 补偿 · HMAC 回执 · 冻结窗 · FDE 岗位包 · DEID / OKR / KPI** | 无 | 无 | 双时态审计强，无审批/Saga/HR 体系 | 无 | 企业 RBAC / OTel 强，无审批/HR 体系 | 无 |
| **离线可用性与隐私主权** | **默认 100% 本地离线零上传**（`SecretRedactor` 全链路脱敏，可选本地 Ollama） | 取决于自建或 SaaS 部署 | 支持自托管 | 支持自托管（开源库/SDK） | 支持自托管 | Docker 本地强；ToolHive 偏集群 | NeMo 本地；E2B 默认云端沙箱 |
| **实测延迟 / 执行开销** | PDP **`P99=28µs`** · Shim **`p50=1µs / p99=21µs`** · 3 跳图 **`~120µs`** · FTS5 **`~250µs`** | 依赖网络/LLM 抽取往返 | 依赖 LLM 工具调用循环 | 依赖图库与两阶段去重 | 依赖文档分片与图构建管线 | 受容器冷启与网络跳数影响 | NeMo 含模型/规则开销；E2B 含 MicroVM 调度 |
| **开源协议** | **Apache-2.0**（无传染风险） | Apache-2.0 | Apache-2.0 | Apache-2.0（开源 SDK / Graphiti） | Cognee: Apache-2.0；**OpenViking: AGPL-3.0**（部分 CLI/示例 Apache-2.0） | ToolHive: Apache-2.0；Docker MCP: MIT | 均为 Apache-2.0 |
| **与 Agent Body 的关系** | — | 局部重叠；重型用户记忆可互补 | 局部重叠；自托管运行时可参考 | 局部重叠；`contrib/mem_pg_tx` 与 `mem_seekdb` 亦提供双时态 | 局部重叠；分层文档理念互补 | **天然互补**（容器/K8s 层强网关） | **天然互补**（语义层 + 强沙箱层） |

从这张表里，能一眼看出 `agent-body` 在硬实力上的四个“不对称优势”：

1. **零依赖的单二进制密度**：绝大多数竞品要么让你先起一套 PostgreSQL + 向量库，要么让你先拉一个 Neo4j / FalkorDB，要么强绑定 Docker / K8s。`agent-body` 把 SQLite FTS5、图谱、PDP、网关、审计、Web 指挥舱（10 大顶层视图 / 14 大工作台）全部压进一个 Rust 单二进制里，装完 3 分钟就能进生产宿主机。
2. **微秒级非 LLM 确定性**：在 Transformer 的统一上下文里，靠 Prompt 约束模型“别删库、别泄密”在数学上做不到 Fail-Closed。`agent-body` 把红线放在概率模型环外，中央 PDP 做到 `P99=28µs`，opt-in `shim` 快路径做到 `p50=1µs / p99=21µs`，不抢主模型的思考轮次，也不烧额外的 LLM Token。
3. **跨物理世界与数字员工组织面的唯一闭环**：只有 `agent-body` 同时打通了“文件/进程/端口感官 → `preflight-edit` 变更前哨与微快照撤回 → 幂等/审批/Saga/HMAC 回执 → FDE 岗位包 → DEID 身份与 OKR/KPI 绩效运维”。
4. **可审计的真机实证底座**：内置 `Bench v4.1`（`W1~W22`、`M1~M6`、`DQ1~DQ12`、`COMP-C1~C4`、`PR-01~16`）与 68 组配对真机 A/B，把“单操作微基准压缩 `-99.23%`”和“跨会话真实总 Token `-47.28%`”严格分开汇报，绝不拿微基准冒充端到端省钱。

---

## 真正拉开 3–5 年代差的，是这 7 大“软优势”

做基础软件久了都会明白一个道理：**单点功能 6 个月就能被抄平，真正让一个项目在 3–5 年后形成生态势能、别人抄也抄不走的，往往是那些看不见摸不着、却渗透在架构基因和社区文化里的“软优势”。**

![Agent Body 竞争护城河双轮模型：6 大硬实力 × 7 大软优势](svg/hard-vs-soft-moat-matrix.svg)

先把 7 大软优势与常见开源竞品放在一张表里对照看：

| 软优势维度 | 常见竞品现状 | **Agent Body 的结构性做法** | 长期复利效应 |
|---|---|---|---|
| **1. PG 级四层可扩展生态** | 多数为单仓 Python/Go 工具，扩展常需改主干源码或硬耦合外部服务 | **零编译包 → 轨 B 沙盒 → `13` 个 `contrib/` 插件 → `3` 款精简发行版**，微内核 `3 crates` 零业务词污染 | 社区开发者不改一行主干，就能按需接入任意数据库、图谱、安全链或行业岗位包 |
| **2. 商业中立与独立裁判位** | 卖 Token/席位的厂商倾向锁定自家生态；部分 SaaS 工具依赖云端绑定 | 不卖 Token、不绑单一模型/云厂商；内置 `SovereignLedger` 跨大脑对比效率与三档执行力诚实分级 | 越是多模型混用时代，独立中立的“第三方裁判”越不可替代 |
| **3. 反虚胖 / 诚实度量文化** | 普遍只展示最佳跑分，很少公开“什么场景不该用我” | `FEATURE_CATALOG` 6 态裁决（敢标 `Vaporware` / `Harmful`）；公开披露 `Track 1 +1.11%` 与 `Track 3 uncached -19.29%` 差距 | 赢得架构师与一线工程师的最高稀缺品——**工程信任** |
| **4. 递弱代偿与极简可组合性** | 动辄做“大一统平台”，试图重写编排、沙箱、密钥库、OLTP | 明确划出 5 条“不替代”边界，通过 `secret_ref` / `Gateway` / `FDW` 借势既有基础设施 | 嵌入企业存量 IT 栈的阻力最低，上线周期从月级降到天级 |
| **5. FDE × HR 组织语言落地力** | 只说开发者黑话（Embedding / Chunker / Node），难与业务和老板对齐 | **RFC 31 岗位包**（一键入职 + `--alias-map` 去敏导出）× **RFC 32 数字员工 DEID / OKR / KPI / 周报** | 同时打动一线工程师、FDE 交付团队与企业管理层 |
| **6. O(1) 一等公民纪律与自进化** | 功能膨胀后文档/CLI/MCP/测试快速漂移，`>1000L` 大泥球横行 | `16` 类一等公民交叉审计、`make quality-gate` 7/7 门禁、`0` 个 `>1000L` 文件、`0` `unwrap`/`expect`、`1724` 项测试 | 长期高速演进不烂尾，新贡献者与 AI Agent 协作接手成本极低 |
| **7. Apache-2.0 与渐进隐私主权** | 部分强竞品采用 AGPL-3.0 带来企业合规顾虑，或默认上传云端 | **Apache-2.0** 零传染；默认纯本地 SQLite 零上传，随需求渐进升级到 PG `FORCE RLS` / SIEM | 轻松过政企、金融、制造等高合规行业的法务与安全关 |

其中有四条软优势，特别值得拿出来深挖一下：

### 软优势一（最核心）：像 PostgreSQL 一样“可插拔、可裁剪、零编译扩展”的四层扩展架构

很多 AI 项目开源半年就僵死了，根因是把核心底座和业务插件焊死在了一起——你想加个国产数据库，得改主流程；你想接个企业工单系统，得背一套沉重的依赖；你想删掉不用的功能，发现整个二进制拆不开。

`agent-body` 从一开始就照着 PostgreSQL 的经典微内核哲学来做减法，沉淀出了 **4 条从轻到重的零摩擦扩展阶梯**（每一层都有真实代码、实测数据和独立文档样板）：

1. **第一层 · 零编译宣言包（最轻，业务团队与 FDE 就能写）**：不需要装 Rust 工具链、不用改一行代码，写一份 `gene_pack.toml`（[RFC 27 基因包](../design_doc/27-reality-action-algebra-and-gene-packs-spec.md)）或 `role_pack.toml`（[RFC 31 FDE 岗位包](../design_doc/31-fde-role-pack-and-onboarding-control-plane-spec.md)），就能把数据库运维 SOP、业务手册、API 契约与 `R0~R3` 现实事务守卫一键装进底座，还能用 `--sanitize --alias-map` 去敏打包分享给同行（详见 [最佳实践 08](../best_practices/08-zero-compile-gene-and-role-packs-extension.md)）。
2. **第二层 · 轨 B 进程外 FDW 沙盒（高隔离外部系统桥接）**：对接 CMDB、工单、内网 RPC 等不可信外部系统时，通过独立进程 + 超时强杀契约接入（`contrib/fdw_cmdb_ticket`），第三方插件挂了绝不拖垮微内核（详见 [最佳实践 04](../best_practices/04-out-of-process-fdw-sandbox-extension.md)）。
3. **第三层 · 标准五件套 `contrib/` 插件生态（`13` 套独立扩展）**：遵循 `ext_<id>__*` 前缀隔离和单向依赖铁律（`arch_boundary_check.py` 强制守护微内核 `3 crates` 零业务词污染），仓库已经实证落地了 **OceanBase SeekDB 单引擎双时态混合检索**（`mem_seekdb`）、**PG 18 `FORCE RLS` 多租户事务海马体**（`mem_pg_tx`）、**openCypher 图谱引擎**（`graph_relate`）、**零信任 Hook 链**（mTLS/RBAC/合规脱敏/SIEM 外发）、**IndexAM 与 RRF 检索**（`idx_fts_fuzzy`）以及 **Linux/JVM/DB 探针与可观测套件**（详见 [docs/best_practices/ 全部 8 篇与 32 张 SVG](../best_practices/README.md)）。
4. **第四层 · 按需裁剪的自定义发行版（`3` 款精简参考构建）**：不需要 DuckDB 或 C++ 运行时？直接从微内核和选定插件拼出 **3.9 MB** 的 `agent-body-kernel-minimal`、**6.4 MB** 的 `agent-body-dba` 或 **6.7 MB** 的政务云只读探针 `agent-body-probe`（详见 [最佳实践 07](../best_practices/07-infra-probes-observability-and-custom-distro.md)）。

这种**“零编译包拉新 → 沙盒集成破冰 → `contrib/` 生态繁荣 → 精简发行版通吃政企/边缘”**的扩展阶梯，让 `agent-body` 不只是一个工具，而是一个天然能长出开发者生态的开源平台底座。

### 软优势二：商业激励中立性与“反虚胖”的工程诚实度

我们在 [05-strategic-moat-and-vendor-incentives.md](../idea_doc/05-strategic-moat-and-vendor-incentives.md) 里把能力按商业激励切成三象限：单端自动 Compact 属于**象限 A**（固定订阅厂商有极强动力内化，我们借势不内卷）；跨厂商热切换、第三方防浪费审计与离线脱敏属于**象限 B**（损害卖 Token 厂商利益，天然需要中立第三方）；跨进程并发锁、宿主机漂移感知与环外 Fail-Closed 门禁属于**象限 C**（单一概率模型存在物理硬限）。

更难得的是把这种诚实写进了代码：**`FEATURE_CATALOG`（27 项特征记分卡）** 会用零额外 Token 自动把没证据、没收益的功能判成 `InsufficientData` 或 `Vaporware`，并映射为 4 态可执行动作 **`EvolutionAction`**（`keep` / `tune` / `wire` / `demote_or_retire`）与激活率指标（新增的**第七涌现中枢 / RFC 42**「意识觉醒，自动逆熵」亦不例外：0-Token DMN 基底、默认 `morning_epiphany` 零后台 LLM 调用、外置 SHA-256 钉扎 `awaken_driver.v1` 驱动与传出副本反反刍核验，同样接受 `#27 consciousness_negentropy` 记分卡约束）；`SovereignLedger` 会如实区分 `os_pretool_hook`、`enforced_via_shim` 和 `soft_rules_only`，绝不把提示词规约吹成内核硬拦截；连 `Track 1` 冷启动一次性问答 `+1.11%` 略亏一点，也清清楚楚写在 README 首页提醒大家别装错了场景。短期看似乎少吹了点牛，长期看，这种克制恰恰是赢得架构师深度信任的最快路径。

### 软优势三：同时听懂“工程师语言”和“企业管理语言”

开源基础设施常死在最后一公里：工程师觉得很酷，但交付团队（FDE）不知道怎么按客户行业快速复制，老板不知道怎么把 Agent 纳入组织绩效。`agent-body` 通过 RFC 27/31–37 把**底层技术原语翻译成了企业业务流程与数字员工的完整闭环**：
- **入职与考评（RFC 27 / 31 / 33）**：零编译基因包与 FDE 岗位包、`pass^k` / `process_rubric` 考卷、影子实习转正与可撤销自治租约；
- **上岗与交接（RFC 37）**：脱敏 A2A-Lite 能力名片（`body emp card`）、带 `fencing_token` 互斥与回执自动验签的班次交接（`shift-dispatch` / `shift-complete`），以及零额外 Token 的热路径反射激活总线（`reflex_bus`，串行校验租约、冻结窗、时序策略、角色包红线与幂等守卫）；
- **考核与组织对接（RFC 32 / 34 / 35 / 36）**：DEID 唯一身份、目标导向 OKR 信心指数、360° 证据锚定考评与校准、`contrib/workforce_hr_adapter` 企业 HR/IM 适配器，以及零 Token 硬摩擦 Issue 飞轮。

### 软优势四：把“工程自律”做成自动化门禁

很多项目写着写着就失控了。`agent-body` 把 16 类一等公民（源码、CLI、MCP、Web、测试、规格书、手册、Release、长文、SVG、演说等）纳入 `make evolution-check` 和 `make citizen-audit` 的机器校验，叠加 `0` 个 `>1000L` 生产文件、`0` 处 `unwrap`/`expect`、Playwright 真实 Chromium 视觉验真以及 **1724 项工作区自动化测试基线**。对开源贡献者和重度使用 AI 协作迭代的团队来说，这意味着**改得动、敢升级、不烂尾**。

---

## 说真话：什么时候不该用 Agent Body，什么时候该“组合拳”？

没有银弹。把边界划清楚，比罗列一百个亮点更有用：

| 你的真实场景 | 推荐选型 | 理由与组合建议 |
|---|---|---|
| **多客户端重度开发（Claude Code / Cursor / Codex / Antigravity），经常隔夜续做、切模型** | ✅ **直接上 `agent-body` (`core` 档)** | `Track 3` 总 Token **`-47.28%`**，跨脑接力与端口/爆炸半径兜底收益立竿见影 |
| **企业落地 AI 数字员工（DBA / 运维 / 研发 / 工单），需要防误操作、可审计、可撤回、可考核** | ✅ **`agent-body` 作为宿主机控制面** + 既有编排/KMS | `Gateway` + `PDP` + `undo_checkpoint` + `FDE/DEID/OKR` 全闭环 |
| **需要把国产数据库 / 图谱 / 行业合规接进统一 Agent 底座** | ✅ **基于 `agent-body` 四层扩展开发** | 直接参考 `docs/best_practices/01~08`，零侵入扩展 |
| **只跑一次性冷启动问答、不做跨会话延续** | ❌ **不建议** | `Track 1` 实测 `uncached +1.11%`，冷前缀税回不了本 |
| **纯云端无宿主 SaaS 聊天机器人，只需给用户记偏好** | ⚖️ 优先用 **Mem0 / Zep** 等 API 记忆层 | 不涉及宿主机物理感知和环外命令门禁，轻量 API 更省事 |
| **运行不可信第三方任意代码，需要硬件级隔离** | 🤝 **`agent-body` + E2B / Docker / gVisor** | `agent-body` 管控制面、策略与审计，E2B/Docker 管强隔离沙箱 |
| **大型 K8s 集群集中编排几十个云端 MCP 服务** | 🤝 **`ToolHive`（集群北向）+ `agent-body`（宿主机侧）** | 云原生分发归 ToolHive，本机/单节点具身治理归 `agent-body` |
| **重度复杂业务状态机审批编排** | 🤝 **`LangGraph` / 企业 BPM + `agent-body`** | 编排归上层，幂等/审批绑定/Saga/回执与物理安全归 `agent-body` |

---

## 终局推演：2–3 年后，哪些东西会归零，哪些壁垒会更值钱？

做一个带概率判断的推演：

- **大概率（`>80%`）会被模型与客户端原生吃掉的能力**：单客户端自动 Compact、读输出折叠、基础冷/热工具惰性加载、云端单厂商记忆。如果项目只靠这些活着，窗口期只有 18–24 个月。
- **就算上下文涨到 10M Token、模型再聪明十倍，也依然刚需的三件事**：
  1. **中立的跨大脑资产主权与第三方独立问责**：只要企业不想被单一模型厂商锁定，就必须有独立于卖 Token 者的记忆、规则与账本；
  2. **概率模型环外的确定性物理控制面**：跨进程并发锁、宿主机漂移感知、`Fail-Closed` 拦截与不可篡改工单回执，属于计算机体系结构的客观硬限，不是调大参数就能解决的；
  3. **多方共建的扩展生态网络效应**：一旦围绕 `gene_pack`、`role_pack` 与 `contrib/` 沉淀出足够多的行业样板（SeekDB、PG 18、Relate、各类数据库/中间件/运维岗位包），后发者再想追赶，面对的就不只是代码量，而是**跨行业最佳实践的复利**。

如果前提假设变了——比如未来全行业彻底转向“本地免费开源大模型 + 纯按结果计费”，那么“跨厂商防浪费账本”的锐度会下降；但**物理安全门禁、多智能体并发控制、数据主权与四层扩展生态**这几根柱子，反而会因为本地自主 Agent 数量爆炸而变得更值钱。

---

## 信源与仓内实证索引

- **仓内一手实证与架构文档**：
  - [为什么 AI Agent 需要「脑体分离」的本体底座](why-agent-needs-agent-body.md)
  - [三象限护城河、商业激励二分与 27 模块终局裁决](../idea_doc/05-strategic-moat-and-vendor-incentives.md)
  - [热门开源竞品横向对标与 Benchmark 规格书](../design_doc/12-competitor-benchmark-spec.md)
  - [68 组配对真机 A/B 实测汇总 (`v1.2.0-ga-summary.md`)](../eval/v1.2.0-ga-summary.md) · [`agy` `core` 跨会话 A/B 实测](../eval/agy-core-ab-2026-12-25.md) · [`Track 3 uncached` 差距公开复盘](../eval/track3-uncached-gap-analysis.md)
  - [8 篇全栈扩展功能最佳实践与 32 张 SVG 图解](../best_practices/README.md)（覆盖 SeekDB / PG 18 `FORCE RLS` / Relate 图谱 / 轨 B FDW 沙盒 / 零信任 Hook 链 / IndexAM & RRF / 探针可观测与精简发行版 / 零编译基因包与 FDE 岗位包）
  - [RFC 27 基因包](../design_doc/27-reality-action-algebra-and-gene-packs-spec.md) · [RFC 30 企业执行治理](../design_doc/30-digital-employee-wave5-enterprise-execution-spec.md) · [RFC 31 FDE 岗位包控制面](../design_doc/31-fde-role-pack-and-onboarding-control-plane-spec.md) · [RFC 32 数字员工 DEID 与绩效运维](../design_doc/32-digital-employee-identity-and-performance-ops-spec.md) · [RFC 37 Wave 6 热路径反射与班次交接](../design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md)
- **外部开源项目官方仓库（用于核验主语言、定位与开源协议）**：
  - Mem0: [`https://github.com/mem0ai/mem0`](https://github.com/mem0ai/mem0)（Python / TS · Apache-2.0）
  - Letta: [`https://github.com/letta-ai/letta`](https://github.com/letta-ai/letta)（Python / TS · Apache-2.0）
  - Zep / Graphiti: [`https://github.com/getzep/zep`](https://github.com/getzep/zep) · [`https://github.com/getzep/graphiti`](https://github.com/getzep/graphiti)（Go / Python / TS · Apache-2.0）
  - Cognee: [`https://github.com/topoteretes/cognee`](https://github.com/topoteretes/cognee)（Python · Apache-2.0）
  - OpenViking: [`https://github.com/volcengine/OpenViking`](https://github.com/volcengine/OpenViking)（Python / Rust / C++ · AGPL-3.0，部分 CLI/示例 Apache-2.0）
  - ToolHive: [`https://github.com/stacklok/toolhive`](https://github.com/stacklok/toolhive)（Go · Apache-2.0）
  - Docker MCP Gateway: [`https://github.com/docker/mcp-gateway`](https://github.com/docker/mcp-gateway)（Go · MIT）
  - NeMo Guardrails: [`https://github.com/NVIDIA/NeMo-Guardrails`](https://github.com/NVIDIA/NeMo-Guardrails)（Python · Apache-2.0）
  - E2B: [`https://github.com/e2b-dev/e2b`](https://github.com/e2b-dev/e2b)（TS / Python / Go · Apache-2.0）
  - LangGraph: [`https://github.com/langchain-ai/langgraph`](https://github.com/langchain-ai/langgraph)（Python / TS · MIT）
  - Beads: [`https://github.com/steveyegge/beads`](https://github.com/steveyegge/beads)（轻量图式任务链记忆）
