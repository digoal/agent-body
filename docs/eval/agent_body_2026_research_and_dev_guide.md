# Agent Body（agent-body）2026 前沿生态调研与 M0–M4 工程开发指南

> 基准版本：`agent-body（v1.2.9）`（Phase 99–100，活跃路线图 `roadmap-endgame-m0-m4.md`）
> 调研时间基准：2026-12-20
> 仓库地址：[digoal/agent-body](https://github.com/digoal/agent-body)

---

## 一、先理零碎火花：从 2025–2026 生态里捞出的 18 个高价值借鉴点

在展开逐项深挖前，先把这次从开源社区、商业云控制面、前沿论文三条线里捞出的**非冗余、可直接落进 `agent-body` 代码库**的零碎点按架构切面收拢，剔除我们已经在 v1.2.9 做完的能力（如 `/proc` 感知、端口防撞、WFG 死锁检测、7 路 Omni-RRF、`<300 tok` 接力胶囊、canonical-first `kernel_event_log`）：

### 1. 策略引擎（Central PDP）与安全隔离
1. **Rust 原生嵌入 Cedar + CI 形式化证明**：`cedar-policy`（v4.16.0）可直接作为 Rust crate 嵌入 `body-kernel`，零 IPC 开销；更狠的是 `cedar-policy-symcc` 能在 CI 里用 SMT 求解器静态证明「没有任何策略规则会绕过租户/目录边界」。
2. **Shadow 灰度模式（`LOG_ONLY`）**：AWS Bedrock AgentCore Policy 支持 `LOG_ONLY` 模式，先对真实 `ActionEnvelope` 流量跑策略评估、记审计日志但不拦断，验证误杀率后再切 `ENFORCE`。
3. **轨迹感知的运行时规则（Trigger → Predicate → Enforcement）**：ICSE 2026 论文 AgentSpec 证明，单看当前一次工具调用不够，必须在 Rust 热路径里检查「最近 N 条 `kernel_event_log` 前缀轨迹 $\tau_i$ + 当前动作 $a_i$」（例如：未先执行 backup/dry-run 禁止高危写）。
4. **结构化拒绝反馈自愈（Progent Fallback）**：拦截工具调用时，不要只抛冷冰冰的 403，而是返回可指导大脑改道的确定性拒绝提示，让瞬态大脑自动走合规替代路径（与 `agent-body` 的 AOPCC `<2ms` 处方天然合拍）。
5. **信息流控制（IFC）与不透明句柄（FIDES / CaMeL / Microsandbox / Claude Vaults）**：在 `ActionEnvelope` 与 `MemoryRecord v2` 头部引入 `(confidentiality, integrity)` 双标签，并用 `secret_ref://...` 不透明句柄代替明文密钥进入上下文，由宿主机边界层在出站时做 header-scoped 密钥代填，彻底断绝提示词注入外泄密钥。
6. **双层状态治理防漂移**：微软 Entra Agent ID 踩过「管理员在 Entra 禁用但开发者配置仍启用导致 Agent 继续跑」的坑；`agent-body` 的 PDP 必须显式区分 `admin_governance_state` 与 `owner_config_state`，且管理员冻结拥有无条件最高优先级。

### 2. 确定性执行、事件日志与并发控制
7. **`allowUnconfirmed: false` 持久化写屏障**：Cloudflare Durable Objects 默认在磁盘 WAL 刷盘确认前阻塞一切对外网络/工具副作用，防止「外部动作已发出、本地日志没落盘」的脑裂。
8. **`pause` vs `fail` 精细错误语义与紧凑 Ack**：Restate Protocol v7 把错误拆成 `pause`（挂起等人工介入/恢复，不白烧重试额度）和 `fail`（策略/参数终态失败），并对已完成步骤回放紧凑 ack，显著缩小 `kernel_event_log` 回放开销。
9. **非嵌套 Turn 队列不变量（Non-Nesting Turn Queue）**：Cloudflare `Think` 明确禁止在工具执行内部再次重入阻塞式 turn 操作（直接快失败防死锁），同时提供安全的旁路注入通道 `addMessages()`。
10. **确定性故障注入测试钩子（Named Test Hooks）**：DBOS Rust crate 在工作流内埋具名故障注入点，让崩溃恢复与重放测试成为确定性单元测试，直接服务 M0 零假绿 CI。

### 3. 海马体（MemoryRecord v2）、遗忘与 Token 预算
11. **四层记忆分类法 + 不可变知识库分离**：Hindsight 把记忆拆成 `world facts`、`experiences`、`observations`（后台归纳的带证据信念）、`mental models`（综合认知），并将只读 `knowledge banks` 与可变 `memory banks` 隔离。
12. **显式记忆重编译屏障（`recompile` Barrier）**：Letta 新增 `POST /v1/conversations/{id}/recompile`，确保人工或异步修改记忆块后，强制刷新上下文投影，绝不残留脏缓存。
13. **Surprise-Gated 写入与多频段巩固金字塔（Titans / Nested Learning）**：用「预测误差 / 检索惊喜度（低相似度或事实冲突）」决定哪些 `kernel_event_log` 值得晋升为长期 `MemoryRecord v2`，替代简单全量入库；并把记忆演进拆成多更新频率层（每工具调用 → 每轮 → 小时级对账 → 周级睡眠重放）。
14. **睡眠计算（Sleep-time Compute）与离线配额隔离**：利用宿主机空闲算力预计算高频上下文的推理摘要与接力胶囊，可降低在线推理成本约 5×，但必须与在线交互配额严格隔离，且警惕 Letta 踩过的「30 分钟心跳每天烧 \$29」成本陷阱。
15. **语义衰减与因果取代链（Beads `supersedes`）**：关闭的旧任务和过时事实不物理删除，而是用显式 `supersedes` 有向边挂接并定期语义压缩，同时保留不可变原始 Episode 溯源（Zep/Graphiti `traced_from`）。

### 4. MCP 减税、渐进披露与插件生态
16. **`defer_loading` + L0/L1/L2 披露 + 反模式实证警钟**：Anthropic `defer_loading: true` 在大工具集下可省 ~85% Token，且给 MCP schema 附 1–5 个 `input_examples` 能把复杂嵌套参数准确率从 72% 提到 90%；但 `MikkoParkkola/mcp-gateway` 自己的基准暴露了一个反直觉真相——**在中小工具集（<20 个工具）下，强制 2-tool 元搜索反而多花 1.2%–16.1% 输入 Token 并多走 1 轮！** 这直接证明 `agent-body` 的 `core10` 直曝 + 扩展工具按需延迟加载是更优解。
17. **程序化工具调用（PTC）与截断元数据信封**：Anthropic PTC 允许在沙盒脚本内循环过滤中间结果再汇总回传（省 ~37% Token）；Microsandbox MCP 统一用 `{ ok, data/error, truncated, total_bytes }` 信封返回，杜绝单次输出撑爆上下文。
18. **插件能力哈希钉扎（SHA-256 Pinning）+ 工具投毒扫描 + 协议一致性套件**：面向 M3 仓库外插件，借鉴 `mcp-gateway` 的启动前描述文本投毒扫描与 fail-closed SHA-256 能力钉扎，配合 Cloudflare Agents 风格的 `conformance` 测试套件与 Turso AgentFS 的显式 `migrate` 规范。

---

## 二、终局推演与 GAP 分析（为什么这些借鉴点决定 M0–M4 成败）

按照第一性原理看「脑体分离」的终局：大模型（大脑）会越来越商品化、可热切换，真正产生护城河与数据复利的是驻留宿主机与企业内网的**确定性数字躯干（Agent 本体）**——它必须同时具备三个不可替代属性：**亚毫秒本地确定性（Zero-Hallucination & Sub-ms Reflex）**、**可审计可回滚的事务记忆（ACID Bi-temporal Hippocampus）**、**跨大脑/跨宿主机的零信任控制面（Federated Control Plane）**。

对照 2026 年底业界前沿，`agent-body（v1.2.9）` 在**宿主机本体感觉、单二进制 Rust 性能、SQLite/PG/DuckDB 多端存储、WFG 死锁检测、7 路 Omni-RRF 与工程态自进化门禁**上已经领先大多数开源与商业框架半个身位；但距离 M0–M4 终局，仍存在 5 个结构性 GAP：

| 维度 | `agent-body（v1.2.9）` 现状 | 2026 业界标杆水位 | 核心 GAP 与主要矛盾 | 对应里程碑 |
|---|---|---|---|---|
| **策略与安全内核** | L0–L3 权限包络、基础 PDP 框架、非回环 Token 鉴权 | Cedar 形式化验证 + `LOG_ONLY` 灰度 + CaMeL/FIDES 污点/IFC + 边界密钥代填 | 缺少声明式可验证策略语言、缺少数据流污点标签与轨迹级谓词校验 | M1 |
| **执行语义与一致性** | `ActionEnvelope` + canonical `kernel_event_log` + 投影重建 | `allowUnconfirmed: false` 刷盘屏障 + `pause`/`fail` 错误分层 + 非嵌套队列 | 尚未把「落盘屏障」与「不可重试 vs 挂起」固化为内核级硬不变量 | M1 |
| **记忆演进与披露** | `pg_tx` 双时态、`<300 tok` 接力胶囊、FreshnessReconciler、core10 | Hindsight 四层记忆、Letta `recompile` 屏障、Anthropic `defer_loading` + `input_examples` + PTC | 缺统一 `MemoryRecord v2` 置信/溯源/衰减 schema、缺显式屏障与定量 A/B 门禁 | M0 / M2 |
| **插件与生态治理** | `kernel/` + 11 `contrib/` + 3 精简发行版 | 工具投毒扫描、SHA-256 能力钉扎、标准化 Conformance Kit | 仓库外插件接入缺乏防供应链投毒与自动化兼容性验收工具链 | M3 |
| **多机联邦与调度** | MeshEnvelope v1.0、PG Advisory Lock | Restate VQueues 作用域配额、SPIFFE/SPIRE SVID、Okta XAA 令牌交换、Beads 原子认领 | 跨机租约、多 Agent 配额公平调度、企业 IdP 联邦身份尚未闭环 | M4 |

---

## 三、详细调研一：2025–2026 最新开源项目深度剖析

### 全景对照矩阵

| 项目与官方地址 | 2025–2026 最新状态 | 核心架构与存储底座 | 值得借鉴的具体机制 | 映射 `agent-body` | 实战坑点与反模式 |
|---|---|---|---|---|---|
| **Letta** ([Releases](https://github.com/letta-ai/letta/releases), [letta-code](https://github.com/letta-ai/letta-code/blob/main/README.md)) | Server `v0.16.7`（2026-03）；`lettabot` 持续发版 | 服务端记忆块 + Git 驱动 `memfs` 同步至 system prompt | 睡眠计算 `sleeptime`（`stepCount` 触发）；`POST /v1/conversations/{id}/recompile` 强制重编译屏障；`SKILL.md` 渐进同步；M1–M3 就绪度观测管线 | M2 记忆屏障与渐进披露；M0/M1 可观测 | 30 分钟心跳单次 ~\$0.60 导致每天烧 ~\$29，官方被迫调长到 4h（`#467`）；默认块上限从 20k 扩到 100k 才止住崩溃 |
| **Graphiti / Zep OSS** ([Releases](https://github.com/getzep/graphiti/releases)) | `v0.31.2`（2026-10）+ `v1.x` 破坏性演进（2026-12），~32.9k stars | 增量双时态知识图谱（Neo4j / FalkorDB / Neptune；KuzuDB 已被 Apple 收购归档） | 全接口强制非空 `group_id` 隔离（`#2256`）；双时态失效不物理删除；Episode→Fact 溯源边；冻结 `SearchMethod`/`Reranker` 枚举便于复现实验 | M1 RLS/租户隔离；M2 溯源与 A/B 复现 | 参考 MCP Server 无调用方鉴权与注入过滤；曾爆 4xx 重试把 prompt 越拼越长的放大 Bug（`#2180`）；强依赖外部图库 |
| **Hindsight** ([Repo](https://github.com/hindsightai/hindsight)) | `v1.3.3`（2026-12-18，MIT），~74.8k stars | PostgreSQL / 嵌入式 `.pg0` 独立跨工具记忆服务 | 四层分类（`world facts`/`experiences`/`observations`/`mental models`）；`retain`/`recall`/`reflect` 三原语；只读 `knowledge banks` 与可变库分离；`/mcp/{bank_id}/` | M2 `MemoryRecord v2` 分层模型 | 后台归纳持续消耗 LLM 费用（需本地小模型降本）；其宣称 LongMemEval-S `94.6%` 为厂商自测，需独立复核 |
| **Turso AgentFS** ([CHANGELOG](https://github.com/tursodatabase/agentfs/blob/main/CHANGELOG.md)) | `v0.6.3`（2026-03，Beta），Rust/TS/Py/Go SDK | 单文件 SQLite/Turso 虚拟文件系统 + KV + 工具调用审计，支持 FUSE/NFS 挂载 | Inode 级 overlayfs + whiteout 缓存；POSIX FS + KV + `toolcalls` 三表合一实现文件拷贝级秒级快照回滚；`BEGIN IMMEDIATE` + 预编译缓存；`agentfs migrate` | M1 审计与快照；M3 跨语言规范与 FUSE 插件 | Beta 阶段暴露 WAL 读放大、FUSE 内核缓存目录陈旧、重挂载 inode 失效、权限 copy-up 缺陷 |
| **Beads (`bd`)** ([Repo](https://github.com/gastownhall/beads), [Dolt 架构](https://github.com/gastownhall/beads/blob/main/docs/architecture/dolt.md)) | `v1.4.0`（2026，MIT），~29.7k stars | Dolt 版本化 SQL 驱动的 Agent 任务依赖图谱 | 哈希 ID（`bd-a1b2`）防多分支/多 Agent 撞号；原子认领 `bd update --claim`；`supersedes`/`relates-to` 关系边；关闭任务语义压缩（memory decay）；SQL 持久提交与 Dolt 历史提交分离 | M2 衰减与 `supersedes`；M4 多 Agent 无冲突认领 | 嵌入式模式严格单写者，多 Agent 并发必须切 server 模式加文件锁；Dolt 2.3.0 曾出现 `DOLT_RESET` 回归故障 |
| **DBOS Transact** ([Rust Repo](https://github.com/dbos-inc/dbos-transact-rust)) | TS `v5.7` / Py `v3.0` / **Rust `v0.6`**（预生产，2026-12 活跃） | 纯库内嵌 PostgreSQL 持久化执行，无外部编排守护进程 | `recv_suspend`/`sleep_suspend` 零算力挂起；具名故障注入 `test hooks`；公平队列/限流/防抖；极简依赖 | M0 确定性故障测试；M4 公平配额队列 | Rust 版明确为预生产：暂无 SQLite 后端（`#59`）、未记录 `FuturesUnordered` 完成序（`#57`）、需自建 linter 禁 `select!`（`#56`） |
| **Restate** ([Releases](https://github.com/restatedev/restate/releases), [v1.8.0](https://github.com/restatedev/restate/blob/main/release-notes/v1.8.0.md)) | `v1.8.1`（2026） | 分布式持久执行引擎（Journal + RocksDB/Bifrost） | Virtual Queues（作用域并发规则表）；Protocol v7 `pause` vs `fail` 错误分层 + `ctx.run()` 紧凑 ack；`restate --json`；有界调用内存池 | M1 错误语义与日志压缩；M4 VQueues 并发配额 | 运维参数膨胀（RocksDB 后台预算/压缩）；v1.8.1 开启信号记录后不可回滚至 v1.8.0 |
| **Cloudflare Agents SDK (`Think`)** ([Repo](https://github.com/cloudflare/agents), [Think Docs](https://github.com/cloudflare/agents/blob/main/docs/think/index.md)) | 2026 持续活跃（compat `2026-06-11`） | Durable Objects + 每 Agent 独立嵌入式 SQLite | 树状会话（分支/压缩/FTS/幂等 upsert）；`idempotencyKey` 重放返回 `accepted: false`；非嵌套 turn 队列防重入死锁；可恢复 Fiber；内置 `test:conformance` 套件；GenAI OTLP spans | M1 幂等与防死锁不变量；M3 一致性测试套件 | 强绑定 Cloudflare 运行时，仅可借鉴其协议模式与不变量设计 |
| **Cedar** ([Releases](https://github.com/cedar-policy/cedar/releases)) | `v4.16.0`（2026-12-16，Rust crate）+ `symcc v0.10.0` | 嵌入式、形式化可验证 Rust 原生授权 PDP | 零 IPC 嵌入 `body-kernel`；部分求值 TPE（残余策略下推）；`cedar-policy-symcc` SMT 静态策略证明；模板化策略 + 严格 Schema 校验 | M1 Central PDP 首选内核；M0/M3 策略形式化门禁 | 实验特性 `tpe` 偶发解析边界 Bug（v4.16.0 刚修 IPv4 映射 IPv6 问题 `#2743`）；网关层鉴权需配合下游签名租户断言 |
| **SPIFFE / SPIRE** ([Repo](https://github.com/spiffe/spire), [Identity Exchange](https://github.com/spiffe/spire-identity-exchange)) | `v1.17.0` RC（2026-12，CNCF 毕业项目） | 加密工作负载身份（短周期自动轮换 X.509/JWT-SVID） | 本地 UDS Workload API；跨域 Trust Bundle 联邦；`spire-identity-exchange` 令牌交换；JSON 发布溯源证明（release attestations） | M0 签名发布链；M4 跨机联邦身份（可选特性） | `spire-identity-exchange` 仍为实验状态且多实例需共享重放缓存；单机部署过重，必须做成 M4 opt-in 特性 |
| **MCP Gateway** ([Repo](https://github.com/MikkoParkkola/mcp-gateway)) | 2026 活跃（MIT，纯 Rust `#![deny(unsafe_code)]`） | 自托管 MCP 代理，折叠百余后端服务为固定元工具面 | L0/L1/L2 渐进披露 + `explain=true` 排序诊断；可选 2-tool Code Mode；工具描述投毒扫描器；SHA-256 能力钉扎（fail-closed）；~8ms 配置热重载 | M0/M2 渐进披露；M1/M3 插件安全与热重载 | **实证反模式**：其自带基准证实，中小工具集走元搜索反增 1.2%–16.1% 输入 Token 且多 1 轮，仅 20–50+ 工具时才合算 |
| **Microsandbox** ([Repo](https://github.com/superradcompany/microsandbox), [Issues](https://github.com/superradcompany/microsandbox/issues)) | `v0.8.5`（2026-12-11，Apache-2.0），~8.7k stars | 本地优先无守护进程硬件微虚拟机（`libkrun` + `smoltcp`） | 宿主机代理层 header-scoped 密钥注入（密钥永不进 VM）；CoW 内存快照；JSON 默认网络拒绝日志；统一 `{ok, data/error}` 截断元数据信封 | M1 边界密钥隔离；M2 输出截断信封；M3/M4 不可信插件隔离 | 2026-12 真实坑点：开启密钥即触发全域名 TLS 拦截破坏容器证书（`#2349`）；DNS TTL 过期误杀长任务密钥资格（`#2311`）；`run.pid` 未校验归属即发信号（`#2291`） |

---

## 四、详细调研二：2025–2026 商业平台与企业级产品剖析

商业产品的价值不在照抄，而在**反向推演大厂如何给企业级 Agent 定价、收口合规风险与暴露成本陷阱**，从而放大 `agent-body` 作为本地优先、开源零锁定的结构性优势。

### 头部商业平台能力与定价对照（核验至 2026-12-20）

| 商业平台与厂商 | 定位与核心机制 | 已核验计费/限制（未公开项已注明） | `agent-body` 可直接吸收的思路 | `agent-body` 结构性优势 vs 商业陷阱 |
|---|---|---|---|---|
| **Amazon Bedrock AgentCore** ([Policy](https://www.google.com/search?q=https%3A%2F%2Fdocs.aws.amazon.com%2Fbedrock-agentcore%2Flatest%2Fdevguide%2Fmemory-gateway-fgac-policy-examples.html), [Pricing](https://www.google.com/search?q=https%3A%2F%2Faws.amazon.com%2Fbedrock%2Fagentcore%2Fpricing%2F)) | 全栈控制面（Runtime/Gateway/Memory/Cedar Policy/Token Vault/OTEL）；支持 `LOG_ONLY` 灰度与记忆失败重驱队列（redrive） | Gateway \$0.005/1K 调用、\$0.025/1K 搜索；Policy \$0.000025/次；Memory LTM \$0.75/1K 条/月（自管抽取 \$0.25）+ \$0.50/1K 检索；Runtime ARM \$0.1276/vCPU-hr | M1：`LOG_ONLY` 灰度 + 强制走网关禁直连；M2：自管抽取档位 + 入库失败重驱队列 + TTL；M3：插件隔离态 `quarantined`；M4：OTEL 成本归因属性 | 避免 12+ 计费项账单雪崩、CloudWatch 日志费与 AWS 强锁定；注意 Cedar 无字符串拼接限制 |
| **Microsoft Foundry / Entra Agent ID / Agent 365** ([Entra Governance](https://www.google.com/search?q=https%3A%2F%2Flearn.microsoft.com%2Fen-us%2Fazure%2Ffoundry%2Fcontrol-plane%2Fgovern-agent-infrastructure-entra-admin), [June 2026](https://www.google.com/search?q=https%3A%2F%2Fdevblogs.microsoft.com%2Ffoundry%2Fwhats-new-in-microsoft-foundry-june-2026%2F)) | 租户级 Agent 身份治理 + 版本化 Toolboxes（Skills/Tool Search/Routines）+ Agent Optimizer | 公开分档定价未在本次官方文档中检索到 | M1/M4：显式建模「管理员治理态 > 开发者配置态」防越权绕过；M2：版本化 Skills 目录；M3：基线→候选→评估自动化闭环 | 零 Azure/M365 绑定、亚毫秒本地运行；避开微软双态不同步的历史兼容坑 |
| **Google Vertex AI Memory Bank** ([Launch](https://www.google.com/search?q=https%3A%2F%2Fcloud.google.com%2Fblog%2Fproducts%2Fai-machine-learning%2Fvertex-ai-memory-bank-in-public-preview), [Setup](https://www.google.com/search?q=https%3A%2F%2Fdocs.cloud.google.com%2Fgemini%2Fplatform%2Fscale%2Fmemory-bank%2Fsetup)) | 托管 Sessions + 长期 Memory Bank；4 类托管主题 + 修订历史保留 + `PreloadMemory`/`LoadMemory` 双钩子 | 提供免费层配额，完整生产阶梯价未检索到 | M2：标准化 4 类核心记忆主题（`USER_PERSONAL_INFO` / `USER_PREFERENCES` / `KEY_CONVERSATION_DETAILS` / `EXPLICIT_INSTRUCTIONS`）；区分常驻预载与按需加载；修订历史与活跃 TTL 分离 | **致命对比**：Vertex 一旦写入首条记忆即锁定 Embedding 模型不可换；`agent-body` 在本地 SQLite/PG/DuckDB 可随时无损重刷与多路混合召回 |
| **Anthropic Claude Managed Agents & Advanced Tool Use** ([Research](https://www.google.com/search?q=https%3A%2F%2Fwww.anthropic.com%2Fresearch%2Fadvanced-tool-use), [Managed Agents](https://www.google.com/search?q=https%3A%2F%2Fplatform.claude.com%2Fdocs%2Fen%2Fmanaged-agents%2Foverview)) | `defer_loading: true`（Tool Search，实测 ~77K→~8.7K 省 ~85% Token，Opus 4.5 MCP 79.5%→88.1%）；PTC 沙盒脚本编排（省 37% Token）；`input_examples`（准确率 72%→90%）；Vaults 边界注密 | 遵循 Claude API 计费，Managed Agents 沙盒单独计价未检索到 | M0/M2：`core10` 直曝 + 扩展工具 `defer_loading` 保 Prompt Cache 稳定；M2：PTC 批量过滤；M3：工具 schema 强制支持 1–5 个 `input_examples`；M1：Vault 边界注密 | 跨模型中立（可随意换 Claude/GPT/Gemini/本地模型），不受单一模型厂商托管沙盒锁定 |
| **Cloudflare Agents & SQLite DO** ([SQLite API](https://www.google.com/search?q=https%3A%2F%2Fdevelopers.cloudflare.com%2Fdurable-objects%2Fapi%2Fsqlite-storage-api%2F), [Limits](https://www.google.com/search?q=https%3A%2F%2Fdevelopers.cloudflare.com%2Fagents%2Fplatform%2Flimits%2F)) | 每 Agent 独立微 Actor + SQLite（FTS5/JSON）；`allowUnconfirmed: false` 刷盘屏障；单文件冷导出 `.sqlite` | Workers Paid \$5/月起 + DO 计费（写行 \$1/M，存储 \$0.20/GB-月）；硬上限：单 Agent 10GB、单行 8MB、单消息 30s CPU | M1：`allowUnconfirmed: false` 写屏障保证外部副作用不早于 WAL 落盘；M0/M3：零停机单命令冷导出 `.sqlite` 快照 | 无 30s CPU 熔断、无 10GB 上限、无按行写账单暴涨，同时具备 PG 多机与 DuckDB 列存分析能力 |
| **Databricks Lakebase / Neon** ([Lakebase](https://www.google.com/search?q=https%3A%2F%2Fneon.com%2Flakebase), [Branching](https://www.google.com/search?q=https%3A%2F%2Fanswers.databricks.com%2Fbest-database-branching-tools-2026)) | Serverless PG 秒级 CoW 分支（1TB 克隆≈1GB 耗时）、TTL 自动回收、分支独立 Role/GRANT、WAL 任意点回滚 | 按活跃算力与增量存储计费（50% 算力促销至 2027-01-31，标准单价未检索到） | M2/M4：面向探索性/多 Agent 试错任务引入带 TTL 的 CoW 状态分支（本地 SQLite 快照 / PG 模板库或 ZFS/Btrfs）；M1：分支隔离权限防提权 | 本地 NVMe 亚毫秒延迟，无云端冷启动与出网费用 |
| **Okta Cross App Access (XAA)** ([XAA](https://www.google.com/search?q=https%3A%2F%2Fwww.okta.com%2Fsolutions%2Fcross-app-access%2F), [Guide](https://www.google.com/search?q=https%3A%2F%2Fdeveloper.okta.com%2Fdocs%2Fguides%2Fxaa-agent-to-app%2Fmain%2F)) | 开放 OAuth 扩展，用目录注册 Agent 非对称密钥 + ID-JAG 令牌交换替代静态 API Key，显式 allow/deny scope 列表（上限 100） | Okta 商业插件，公开单价未检索到 | M4：联邦身份契约对齐 XAA/ID-JAG 模式，支持 `allow_any` / `allow_list` / `deny_list` 精细作用域控制 | 支持完全离线/内网自托管，同时保留与企业现有 IdP 的标准化互操作接口 |
| **Kong AI Gateway 2.2** ([MCP Docs](https://www.google.com/search?q=https%3A%2F%2Fdeveloper.konghq.com%2Fmcp%2F), [Release](https://www.google.com/search?q=https%3A%2F%2Fwww.unite.ai%2Fkong-ships-ai-gateway-2-2-with-mcp-tool-governance-identity-policies%2F)) | 2026-09 GA；REST/OpenAPI 转 MCP；CEL 条件策略；工具级 ACL；多上游 MCP 聚合与协议版本钉扎；GenAI/MCP/A2A OTEL | 企业版/Konnect 商业分档，公开单价未检索到 | M1：策略条件支持轻量 CEL 过滤降低开销 + 统一 MCP/A2A OTEL 指标命名；M3：支持协议版本钉扎兼容老旧无状态 MCP Server | 进程内亚毫秒执行，无需部署 K8s/Redis/Kong 重型网关集群 |
| **Zep Cloud / Context Lake** ([Platform](https://www.google.com/search?q=https%3A%2F%2Fwww.getzep.com%2Fplatform%2Fcontext-lake%2F), [Pricing](https://www.google.com/search?q=https%3A%2F%2Fwww.getzep.com%2Fpricing%2F)) | Konig 图运行时（宣称亿级图 p95 <200ms）；四时间戳双时态边 + ABAC + Legal Hold；**注：社区版已废弃** | Free 10K credits；Flex \$125/月（50K）；Flex+ \$375/月（200K）；**1 credit = 350 字节**；Flex 日志仅保留 1 天 | M2：对齐四时间戳模型与数据层 ABAC/Legal Hold；建立入库字节预算守卫（防噪声日志撑爆记忆库） | 极大成本与主权优势：本地 SQLite/PG/DuckDB 彻底规避按 350 字节计费与社区版停维风险 |

---

## 五、详细调研三：2025–2026 前沿学术论文与工程转化

### 1. 记忆架构、双时态图谱与睡眠巩固
- **Zep: A Temporal Knowledge Graph Architecture for Agent Memory**（Rasmussen et al., 2025, [arXiv:2501.13956](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2501.13956)）：三层子图（无损原始 Episode $G_e$ + 双时态语义实体边 $G_s$ + 社区摘要 $G_c$），检索范式 $f(\alpha) = \chi(\rho(\phi(\alpha)))$。在 DMR 达 **94.8%**（MemGPT 93.4%），LongMemEval 最高提升 **+18.5%** 且延迟降 **90%**。
  - **工程转化（M2）**：将 `kernel_event_log` 视为无损 $G_e$，把 `pg_tx` 双时态事实作为 $G_s$，定期 rollup 社区摘要 $G_c$ 直接喂给 `<300 tok` 接力胶囊。注意规避其「隐式时间更新导致 `t_valid` 置空」的缺陷，用宿主机事件时间做确定性兜底。
- **A-MEM: Agentic Memory for LLM Agents**（Xu et al., NeurIPS 2025, [arXiv:2502.12110](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2502.12110)）：Zettelkasten 风格自组织卡片笔记，新记忆入库时触发关联旧记忆的回溯演化（$m_j \to m_j^*$），在 LoCoMo Multi-Hop（GPT-4o-mini）将 ROUGE-L 从 18.09 提至 44.27。
  - **工程转化与避坑（M2）**：可把回溯演化做成 `FreshnessReconciler` 异步任务，但**严禁原地覆写**（独立复现报告指出无 MVCC 原地修改会导致静默语义漂移），必须以 append-only 版本链落库。
- **HippoRAG 2**（Gutiérrez et al., ICML 2025, [arXiv:2502.14802](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2502.14802)）：将抽取三元组与原始段落节点共同写入开放图谱，以查询触发 **Personalized PageRank (PPR)** 扩散，并用轻量识别记忆（recognition memory）裁剪噪声种子，在联想记忆任务上超 SOTA Embedding 模型 **+7%**。
  - **工程转化（M2）**：在 `agent-body` 现有 7 路 Omni-RRF 中增加一路基于 Rust 稀疏矩阵或 PG 递归 CTE 的局部 PPR 通道，仅在冷路径/深度关联查询触发，不拖慢热路径。
- **Sleep-time Compute**（Lin et al., UC Berkeley / Letta, 2025, [arXiv:2504.13171](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2504.13171)）：将推理前移到空闲期预计算中间结论，等精度下降低在线推理算力 **~5×**，Stateful GSM-Symbolic / AIME 准确率最高提升 **+13% / +18%**，多查询分摊降本 **2.5×**。
  - **工程转化与避坑（M2/M4）**：仅对「高查询可预测性」的热上下文（活跃 Git 仓库、近期排障日志）启用空闲期预归纳；论文 SWE 案例显示睡眠计算会促使 Agent 修改更多文件、略微降低精准度，因此必须叠加 `ActionEnvelope` 写范围硬约束。

### 2. 持续学习与海马体—新皮层权重演化（长期 R&D 路线）
- **Titans: Learning to Memorize at Test Time**（Behrouz et al., Google Research, NeurIPS 2025, [arXiv:2501.00663](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2501.00663)）：在精确短时注意力之外引入测试时梯度更新的深度神经记忆 $M_t$，以**惊喜度（瞬时梯度 + 历史动量）**驱动写入，配自适应遗忘门 $\alpha_t$，可扩展至 **>2M** 上下文。
- **Nested Learning**（Behrouz et al., Google Research, NeurIPS 2025, [arXiv:2512.24695](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2512.24695)）：提出 **Continuum Memory System (CMS)**，将二元长短记忆泛化为不同更新频率的嵌套记忆光谱（概念验证模块 Hope 在 340M–1.3B 规模全面优于 Titans/TTT/Mamba-2）。
- **SEAL: Self-Adapting Language Models**（Zweiger et al., MIT, 2025, [arXiv:2506.10943](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2506.10943)）：内环生成自编辑（self-edits）微调权重、外环用强化学习按任务后效奖励自编辑策略，无上下文 SQuAD 准确率从 **33.5% → 47.0%**，ARC-AGI 少样本适应达 **72.5%**。
- **对德哥长期愿景的落地启示**：神经权重压缩天生不擅长精确原样召回（PID、端口、哈希、文件路径），因此**数据库精确索引永远不可替代**。近期（M2）可先做非神经版 **Surprise-Gated 晋升 + CMS 多频段巩固金字塔**；中远期（M4+）将 SEAL 思路接入 `agent-body` 现有的 **Shadow A/B 飞轮**——由数据库侧后台从 `pg_tx` 编译自编辑微调包，在影子 LoRA 分支上跑确定性基准测试，达标才灰度切换，失败一键按 `pg_tx` 快照回滚。

### 3. 形式化安全、策略执行（PDP）与信息流控制
- **CaMeL: Defeating Prompt Injections by Design**（Debenedetti et al., Google DeepMind / ETH, 2025, [arXiv:2503.18813](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2503.18813)）：特权 LLM（仅读可信指令生成受限控制流）与隔离 LLM（解析不可信外部数据，无工具调用权）物理分离，配合数据流溯源图与能力策略；AgentDojo v2 在**零策略违例可证明安全**前提下完成 **77%** 任务（无防护基线 84%，效用税约 7 个百分点）。
- **Progent: Securing AI Agents with Privilege Control**（Shi et al., UC Berkeley / UCSB, v3 2026-05, [arXiv:2504.11703](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fhtml%2F2504.11703v3)）：JSON Schema 最小权限策略代理 + 三态兜底（终止 / 人工确认 / 结构化拒绝自愈），将 AgentDojo 攻击成功率（ASR）从 **39.9% 压低至 1.0%**。
- **AgentSpec**（Wang et al., ICSE 2026, [arXiv:2503.18666](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2503.18666)）：`Trigger → Predicate → Enforcement` 轨迹级运行时强制规则，毫秒级开销；人工规则拦下 **>90%** 不安全代码执行、消除全部具身危险动作；而 o1 自动生成规则在具身场景召回率仅 **70.96%**（漏掉 ~29% 隐患），实证说明**高危红线必须由人类确定性规则把守**。
- **FIDES: Securing AI Agents with Information-Flow Control**（Costa et al., Microsoft, 2025, [arXiv:2505.23643](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2505.23643)）：在规划器内引入经典机密性/完整性双标签动态污点追踪，并用选择性隐藏（变量句柄间接引用）阻断密钥经上下文泄露，在 AgentDojo 949 次攻击下实现确定性防护。

### 4. Agent OS 与严谨基准测试
- **AIOS: LLM Agent Operating System**（Mei et al., COLM 2025, [arXiv:2403.16971](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2403.16971)）：用户态 Agent 与内核态调度/上下文快照/内存/权限分离，多并发 Agent 最高提速 **2.1×**；但其 Python 原型缺少 ACID 日志与防死锁机制，正好反衬 `agent-body` Rust + SQLite/PG + WFG 底座的工业级厚度。
- **LongMemEval**（Wu et al., ICLR 2025, [arXiv:2410.10813](https://www.google.com/search?q=https%3A%2F%2Farxiv.org%2Fabs%2F2410.10813)）：覆盖信息抽取、多会话推理、知识更新、时间推理与拒答（abstention）五大长期记忆维度，可作为 `agent-body` M2 记忆 A/B 测试的标准化外部参照集。

---

## 六、关键架构拍板：三组多方案对比与推荐决策

在做 M1–M4 详细排期前，先把三个最容易返工的底层技术选型用多方案对比拍板：

### 决策 1：M1 Central PDP 策略引擎选型
| 维度 | 方案 A：原生嵌入 `cedar-policy`（Rust）+ 轨迹谓词桥接（**推荐**） | 方案 B：纯 JSON Schema DSL（Progent 风格）+ CEL | 方案 C：外挂 OPA / Rego Sidecar |
|---|---|---|---|
| **延迟与体积** | 进程内微秒级，纯 Rust 零 IPC，适配 3.9MB 精简版 | 进程内微秒级，体积最小 | 需独立 Go 进程或 WASM，增加部署与 IPC 复杂度 |
| **表达力与形式化** | 支持 `permit`/`forbid`、Schema 强校验、`symcc` SMT 静态证明 | 简单参数校验极快，但缺跨实体 RBAC/ABAC 与形式化验证 | 表达力最强，但 Rego 学习曲线陡且无 Rust 原生零依赖 |
| **落地风险** | Cedar 不支持字符串拼接，需在 `ActionEnvelope` 预解析标准路径/命名空间 | 随着 M4 联邦身份接入，易演变成难以审计的脆弱规则堆 | 破坏 `agent-body` 单二进制零重型依赖的核心基因 |

**拍板与翻转条件**：选 **方案 A**（`cedar-policy` 管身份/资源/动作授权 + 轻量轨迹谓词引擎查 `kernel_event_log` 最近 $\tau_i$ + `LOG_ONLY` 灰度模式）。**翻转条件**：若 `cedar-policy` 引入使 `agent-body-kernel-minimal` 二进制膨胀超过 3MB 且无法 feature-gate，则精简版默认启用方案 B 子集、旗舰版启用方案 A。

### 决策 2：M2 记忆归纳与睡眠巩固架构
| 维度 | 方案 A：Surprise-Gated 规则晋升 + 本地小模型空闲期睡眠巩固（**推荐**） | 方案 B：每次交互同步调云端大模型抽取图谱（Graphiti 默认模式） | 方案 C：纯规则/FTS5 索引，不做异步归纳 |
|---|---|---|---|
| **成本与延迟** | 热路径 0 LLM 延迟；空闲期跑本地小模型（如 `qwen3.5:0.8b`）零 API 账单 | 延迟高、按字节/次烧费，易重演 Letta 日烧 \$29 悲剧 | 零成本、微秒级 |
| **记忆质量** | 兼顾精确原样召回与跨会话高层 `observations`/`mental models` | 语义抽取好，但隐式时间易丢且强依赖外部 LLM 可用性 | 多跳归纳与跨会话抽象弱 |

**拍板与翻转条件**：选 **方案 A**，严格采用「低惊喜度不晋升 + 离线独立配额 + append-only 版本链 + 显式 `recompile` 屏障」。**翻转条件**：在无本地 GPU/Ollama 的极简政务探针（`agent-body-probe`）上，自动优雅降级为方案 C。

### 决策 3：M4 跨机联邦身份与多 Agent 协作
| 维度 | 方案 A：内部统一 `PrincipalId` 抽象，插件化对接 OIDC/XAA 与可选 SPIFFE（**推荐**） | 方案 B：强绑定全套 SPIRE Server/Agent | 方案 C：继续沿用静态共享 Token |
|---|---|---|---|
| **单机/中小团队体验** | 零额外基础设施，开箱即用 | 运维门槛极高，劝退 90% 开发者 | 零门槛 |
| **企业/跨云合规** | 可无缝接入企业 Okta XAA / Entra / SPIRE 信任域 | 原生满足零信任 mTLS 联邦 | 无法通过企业安全审计，密钥泄露爆炸半径大 |

**拍板与翻转条件**：选 **方案 A**，在 `body-protocol` 定义与传输无关的 `PrincipalId`（兼容 SPIFFE URI 语法）与短周期签名令牌，将 SPIRE UDS 与 XAA 令牌交换作为 M4 可选 `contrib` 插件。

---

## 七、可直接指导开发的 M0–M4 工程落地指南与验收标准

### M0（0–8 周）：核心收敛、诚实基准与可信发布链
- **工程改造清单**：
  1. **MCP `core10` 渐进披露验证**：保留 `core10` 默认直曝，新增可选 `defer_loading` 元搜索档位；在 20 任务基线中**强制对比**「`core10` 直曝 vs 43 全量 vs 2-tool Code Mode」的真实输入 Token、轮次与成功率（吸取 `mcp-gateway` 反模式教训，用数据说话，不盲从 2-tool 叙事）。
  2. **确定性故障注入钩子**：借鉴 DBOS，在 `body-kernel` 事务写入、锁获取、投影更新关键路径引入 compile-time feature-gated 的具名故障注入点（`#[cfg(feature = "fault-injection")]`），补齐崩溃—重启—幂等恢复回归用例，确保 CI 零假绿。
  3. **签名发布与冷导出**：对齐 SPIRE 发布实践，在 Release CI 产出 SLSA/JSON 签名溯源证明（attestations）；新增单命令 `agent-body storage export --cold <file.sqlite>` 实现零停机冷快照导出。
- **量化验收标准**：
  - 20 任务基准报告同时输出 `core10`、全量、`defer_loading` 三组实测对照数据，且 `core10` 在平均任务轮次不增加的前提下总 Token 下降显著。
  - 注入任意单点崩溃后，`kernel_event_log` 与投影重建 100% 一致（`storage projections check` 零差异）。
  - Release 产物全部附带可独立校验的 SHA-256 与签名证明文件。

### M1（2–4 月）：Central PDP、执行硬不变量与污点安全底座
- **工程改造清单**：
  1. **嵌入 `cedar-policy` + 轨迹谓词 + `LOG_ONLY` 灰度**：
     - 在 `body-kernel` 引入 `PolicyDecisionPoint` trait，默认实现由 `cedar-policy` 评估 `(principal, action, resource, context)`，叠加 AgentSpec 风格轻量轨迹谓词（查询 `kernel_event_log` 最近 $K$ 条记录）。
     - 支持 `ENFORCE` / `LOG_ONLY` 双模式，并显式建模 `admin_governance_state`（最高优先级）与 `owner_config_state`。
     - 拒绝返回采用 Progent 三态结构化响应：`DenyTerminate` / `EscalateConfirm` / `DenyWithPrescription`（附带安全替代路径，无缝对接 AOPCC）。
     - 在 CI 中集成 `cedar-policy-symcc`，对内置 L0–L3 策略集执行静态不变式证明。
  2. **三条内核级执行硬不变量**：
     - **刷盘写屏障（Cloudflare 原则）**：默认 `allow_unconfirmed = false`，任何高风险或外部可见 `ActionEnvelope` 必须在 `kernel_event_log` 事务持久化（WAL fsync/commit）完成后才放行执行。
     - **精细错误分层（Restate 原则）**：`ActionResult` 区分 `Retryable`、`PauseForHuman`（挂起不烧重试预算）与 `TerminalFail`；`kernel_event_log` 回放支持紧凑 ack 帧。
     - **非嵌套 Turn 队列与幂等重放（Cloudflare `Think` 原则）**：禁止在活跃工具回调内同步重入阻塞式 turn 操作（立即返回确定性错误）；重复 `idempotency_key` 返回原结果并标记 `accepted: false`。
  3. **IFC 双标签与边界密钥代填（CaMeL / FIDES / Microsandbox）**：
     - `ActionEnvelope` 与 `MemoryRecord` 增加 `confidentiality`（`Public`/`Internal`/`Secret`）与 `integrity`（`TrustedUser`/`TrustedSystem`/`UntrustedExternal`）标签；禁止 `UntrustedExternal` 来源参数未经清洗或人工确认直接流入高危执行槽。
     - 引入 `secret_ref://<vault_key>` 不透明句柄，由宿主机边界代理按域名/Header 白名单注入真实凭据（注意规避 Microsandbox 坑点：仅对声明的目标域名拦截、不要绑定短 TTL DNS 误杀长连接、发信号前校验 PID 归属与启动时间戳）。
  4. **强制租户/命名空间隔离（Graphiti 教训）**：全量读写与检索接口强制要求非空 `namespace/group_id`（单机默认 `default`，绝不允许隐式跨空间通配查询）。
- **量化验收标准**：
  - 本地 PDP 评估 + 轨迹谓词 P99 延迟 `< 500 μs`。
  - 构造 30+ 典型提示词注入与越权用例（参照 AgentDojo / Progent 场景），`ENFORCE` 模式下高危越权攻击成功率（ASR）`< 2%`，密钥明文在上下文与日志中零泄露。
  - `cedar-policy-symcc` 策略静态证明纳入 `make quality-gate`。

### M2（4–8 月）：`MemoryRecord v2`、记忆屏障与 Token 预算治理
- **工程改造清单**：
  1. **`MemoryRecord v2` 统一 Schema**：
     - 显式分层：`RawEpisode`（不可变溯源源头，关联 `kernel_event_log`）→ `FactEdge`（四时间戳 `valid_from`/`valid_to`/`observed_at`/`invalidated_at` + `supersedes` 因果边 + `traced_from` 溯源）→ `Observation`（带证据置信度的归纳结论）→ `MentalModel`（跨会话稳定认知）。
     - 区分可变记忆库与只读 `KnowledgeBank`（项目文档、规范、历史归档），并支持 4 类标准主题标签与独立修订历史保留策略。
  2. **显式记忆屏障与 Surprise-Gated 巩固**：
     - 提供 `agent-body memory recompile`（及 MCP 对应原语），在人工修订、策略变更或写穿失效后强制刷新接力胶囊与检索投影，消除脏上下文。
     - 在 `FreshnessReconciler` 中加入 **Surprise Score** 门控（基于新事件与现有记忆的相似度/冲突度），仅高惊喜度事件晋升长期记忆；空闲期运行轻量 **Sleep-time Consolidation**（默认仅在本地小模型就绪且满足配额时触发，严格设置入库字节预算上限）。
  3. **Token Budget、PTC 与输出信封**：
     - 统一全部 MCP 返回信封为 `{ ok, data/error, truncated, original_bytes, hint }`，配合 `PreloadMemory`（常驻 `<300 tok` 胶囊）与 `LoadMemory`（按需检索）两级预算切分。
     - 对批量资产/日志扫描类工具支持可选 **PTC 过滤模式**（在本地确定性脚本/DuckDB SQL 中先聚合裁剪，仅返回摘要行给大脑）。
     - 为 7 路 Omni-RRF 冻结检索配置枚举，增加可选局部 PPR 关联通道，并在真实任务集 + LongMemEval 子集上跑 Shadow A/B 对照。
- **量化验收标准**：
  - 跨会话续做与 LongMemEval 抽取/更新/时间推理子集上，A/B 实测准确率较 v1.2.9 基线稳定提升，且在线 P95 检索延迟保持 `< 15 ms`（冷简报 SLA 不退化）。
  - 任意人工编辑记忆触发 `recompile` 后，下一次 `brief` 100% 反映最新状态，零陈旧回显。

### M3（8–12 月）：一致性套件、仓库外插件安全与参考集成
- **工程改造清单**：
  1. **标准化 Conformance Kit（借鉴 Cloudflare Agents）**：发布独立 `agent-body-conformance` 测试套件，覆盖存储后端（SQLite/PG/DuckDB）、PDP 插件、记忆提供方与 MCP 协议版本兼容性，任何外部 `contrib` 插件一键跑通即获认证徽章。
  2. **供应链防投毒与能力钉扎（借鉴 MCP Gateway）**：加载仓库外插件前执行两道确定性闸门——(a) 描述与 Schema 提示词注入/越权静态扫描；(b) `config.toml` 中声明的 SHA-256 能力清单校验（不匹配默认 fail-closed），并支持 `quarantined` 隔离态。
  3. **工具 Schema 示例增强（借鉴 Anthropic）**：插件规范允许每个工具声明 1–3 个 `input_examples`（按需随 L1/L2 披露加载，不污染 L0），提升复杂参数调用一次通过率。
  4. **可选只读/沙盒 FUSE 视图（借鉴 Turso AgentFS）**：作为独立 `contrib` 插件探索把 `agent-body` 资产/记忆视图挂载为只读虚拟目录，方便人类与传统 Unix 工具直接 `grep`/`rg` 检查。
- **量化验收标准**：
  - 至少 2 个仓库外独立插件（1 个存储/记忆插件 + 1 个领域探针插件）通过 `agent-body-conformance` 全绿验收。
  - 修改外部插件二进制或工具描述后，未经重新钉扎 100% 被内核 fail-closed 拦截并写入规范审计日志。

### M4（12–24 月）：配额调度、联邦身份与多机控制面
- **工程改造清单**：
  1. **作用域并发与双轨配额调度（借鉴 Restate VQueues + Sleep-time Compute）**：引入声明式并发规则表（按 `host` / `repo` / `agent_role` 限流），把 **在线交互配额** 与 **离线睡眠巩固配额** 物理隔离，防止后台巡检/归纳饿死前台任务。
  2. **无冲突多 Agent 协作原语（借鉴 Beads）**：在现有目录互斥锁与 WFG 死锁检测之上，为跨机/多分支任务分配引入哈希短 ID 与原子 `--claim` 认领原语，配合 PG Advisory Lock / 租约续期 fencing token 防脑裂写。
  3. **联邦身份互操作（借鉴 SPIFFE/SPIRE + Okta XAA）**：在 `body-protocol` 固化 `PrincipalId` 与短周期签名凭证校验，提供可选 `contrib` 适配器对接企业 Okta XAA / OIDC 令牌交换与 SPIRE UDS Trust Bundle 联邦。
  4. **探索性状态分支（借鉴 Neon/Lakebase）**：为高风险多步重构任务提供带 TTL 的本地状态分支（SQLite 临时快照克隆 / PG 模板库或 CoW 目录），验证通过再合并，失败自动按 TTL 销毁。
- **量化验收标准**：
  - 双机 10 并发 Agent 压测下，零锁脑裂、零未检测死锁、离线巩固满载时在线热路径 P99 延迟抖动 `< 15%`。
  - 跨宿主 Mesh 调用全部携带短周期签名身份与作用域白名单，静态明文密钥彻底退出生产默认配置。

---

## 八、刻意不做的事（反模式红线清单）

明确边界比堆功能更重要。结合本次调研暴露的业界真实翻车案例，`agent-body` 应坚守以下 5 条红线：
1. **绝不为了「极简」强推 2-tool 强制元搜索替代 `core10`**：中小工具集下反而增加 Token 与轮次，得不偿失。
2. **绝不把高频定时心跳直接绑死在云端大模型上**：Letta 30 分钟心跳日烧 \$29 是前车之鉴，宿主机巡检必须 100% 走确定性 Rust 探针，仅高惊喜度事件或本地小模型空闲期才触发语义归纳。
3. **绝不锁定单一 Embedding 模型或强依赖外部图数据库**：避开 Vertex 写入即锁定模型、Graphiti 强依赖 Neo4j/FalkorDB 且 KuzuDB 停维的坑，坚持 SQLite/PG/DuckDB + 多路混合召回。
4. **绝不原地无版本覆写历史记忆**：避开 A-MEM 原地改写引发的静默语义漂移，一切演化必须 append-only 溯源可回滚。
5. **绝不让 LLM 自动生成的安全规则取代确定性硬红线**：AgentSpec 实证 LLM 生成规则召回率仅 ~71%，核心 L0–L3 与租户/路径边界必须由人工 + `cedar-policy-symcc` 静态证明兜底。

---

## 九、M0–M4 工程落地追踪表（2026-12-21）

| 阶段 | 里程碑目标 | 关键落地文件 | 验证测试 / 门禁 |
|---|---|---|---|
| **S0** | 演进雷达技能与基线对齐 | `skills/agent-body-evolution-radar/SKILL.md`、`docs/eval/agent_body_2026_research_and_dev_guide.md` | `make verify-tooling` |
| **S1** | M0 零停机冷快照与具名故障注入钩子 | `src/storage/sqlite_provider/cold_export.rs`、`kernel/body-kernel/src/fault_injection.rs` | `kernel/body-kernel/tests/fault_injection.rs`、`cold_export` 单元测试 |
| **S2** | M1 声明式 PDP、轨迹守卫、双层治理不变量与对抗验证 | `src/body/pdp_engine.rs`、`src/body/pdp_invariants.rs`、`src/body/trajectory_guard.rs`、`src/body/ifc_vault.rs` | `tests/m1_security_adversarial.rs` |
| **S3** | M1 内核执行不变量（刷盘屏障、`pause`/`fail`、非嵌套 Turn 与命名空间隔离） | `kernel/body-kernel/src/execution_invariants.rs`、`kernel/body-kernel/src/execution_invariants/turn_and_ns.rs` | `kernel/body-kernel/tests/execution_invariants.rs` |
| **S4** | M2 `MemoryRecord v2` 分层、`recompile` 屏障、惊喜门禁与局部稀疏 PPR | `src/memory/taxonomy.rs`、`src/memory/recompile.rs`、`src/memory/surprise.rs`、`src/memory/ppr.rs` | `tests/m2_memory_v2_eval.rs` |
| **S5** | M3 供应链投毒扫描、SHA-256 能力钉扎、协议一致性套件与 `input_examples` | `kernel/body-protocol/src/supply_chain.rs`、`src/ecosystem/plugin_security.rs`、`kernel/body-kernel/src/conformance.rs` | `tests/m3_conformance_kit.rs` |
| **S6** | M4 双轨虚拟队列、原子认领哈希短 ID、Ed25519 联邦身份令牌与 TTL CoW 状态分支 | `src/coordination/vqueue.rs`、`src/coordination/task_claim.rs`、`kernel/body-protocol/src/federation.rs`、`src/mesh/federation.rs`、`src/storage/state_branch.rs` | `tests/m4_control_plane_stress.rs`、`make quality-gate`、`make codegraph` |
