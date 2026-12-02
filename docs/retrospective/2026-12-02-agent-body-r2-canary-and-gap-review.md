# Agent Body 第二轮复盘：Canary 发布受阻、双轨割裂与治理再校准

> 日期：2026-12-02（Asia/Shanghai）
> 基线：`main@1cdb416` · `Cargo.toml` 版本 `1.1.0` · Git Tags `0` · GitHub Releases `0`
> 对比起点：首轮复盘 [2026-12-01-agent-body-endgame-review.md](2026-12-01-agent-body-endgame-review.md)（基线 `99751db`）
> 增量规模：`99751db..1cdb416` 共 3 个提交，主工作集为 `074ed44`（`feat(core): establish trustworthy canary foundations`，156 files changed, +16,397 / -949 lines含演说与工程同步）
> 范围：全仓架构与安全真实性（排除 `presentation/*.html`）、CI/Release 发布链、M0–M4 承诺兑现与下阶段路线图重校准
> 状态：**已激活（同步修订活跃路线图 `roadmap-endgame-m0-m4.md`）**
> 验收口径：必须如实回答三件事——① 首轮承诺到底哪些在默认主路径真闭环、哪些被虚标 `[x]`；② 为何 M0 至今零发布、真实阻碍是什么；③ 未来 12 周不跳级、可停损的严格门控执行计划是什么。

---

## 1. 执行摘要（Executive Summary）

首轮复盘落地后的这波工程突击，确实打掉了一批高危历史欠账：默认 MCP Profile 终于切到 `core` 并在 `tools/call` 拦截越权调用（[defaults.rs:90-92](../../src/config/defaults.rs#L90-L92)、[mcp_tools/mod.rs:88-94](../../src/api/mcp_tools/mod.rs#L88-L94)）；Web 写端点对回环地址也强制校验 Bearer Token 与 Origin（[web/server.rs:113-148](../../src/web/server.rs#L113-L148)）；SQLite/PG 协作锁补齐了事务内祖先/后代路径冲突与原子条件释放（[sqlite_provider/locks.rs:11-61](../../src/storage/sqlite_provider/locks.rs#L11-L61)、[pg_provider/locks.rs:10-73](../../src/storage/pg_provider/locks.rs#L10-L73)）；CI 与 Release 工作流改成了“CI 单次构建 + 同 SHA 晋级 + cosign/SLSA 验签”。

**但从 CEO、产品经理、架构师、开发者四维联合审视看，项目已掉入一个危险的经典陷阱：“用高度勤奋的工程扩张，掩盖产品外部验证与发布闭环的缺口”。** 具体表现为三大反常现实（均已实证）：

1. **M0 未过门先跳级，且产生“勾选漂移”**：M0 的三道硬退出门——GitHub CI 4 平台绿灯制品、`v1.2.0-rc1` 真发版可验签、20 题真实外部任务对比数据——**截至 2026-12-02 11:21 CST 全部未过**；但团队在一次 156 文件的大提交里把 M1 全部 5 项、M2 前 3 项推进并勾选成 `[x]`（[roadmap-endgame-m0-m4.md:97-110](../../docs/src_doc/roadmap-endgame-m0-m4.md#L97-L110)）。实际上，旗舰默认 MCP 主路径仍在调用 `AuditLogger::record_best_effort`（[mcp_tools/mod.rs:69](../../src/api/mcp_tools/mod.rs#L69)），`KernelRuntimeBridge` 生产代码仅 16 行且默认 feature 未启用（[kernel_runtime.rs:8-15](../../src/body/kernel_runtime.rs#L8-L15)、[Cargo.toml:61-62](../../Cargo.toml#L61-L62)），`StorageProvider` SPI 方法数甚至从 81 反增至 **82**。
2. **远程 CI 实况红灯卡死发布链，本地却“假绿”**：2026-12-02 11:21 CST 实查 GitHub Run `46799359554`（`1cdb416`），`Supply-Chain Security Audit (RustSec)` 明确失败（`Audit Cargo.lock advisories`），`Build, Quality Gate & Test (ubuntu-24.04-arm)` 亦已在 `Run quality gate` 步骤失败，直接阻塞 `.github/workflows/ci.yml:158` 的 4 平台 `release-artifacts` 生成。而本地因未安装 `clippy`，`Makefile:40` 回退跳过 `clippy` 报绿，造成了“本地绿灯、CI 红灯”的认知幻觉。
3. **关键防御机制存在“无生产者”与“防线绕过”**：`body_state` 在冻结后的 `core10` 里继续膨胀到 **23 个 `action` / 41 个参数**（[mcp_schemas_ops.rs:416-469](../../src/api/mcp_schemas_ops.rs#L416-L469)），形同变相 `full` Profile；PDP 直接采信 MCP 调用方传入的 `args.get("confirm")` 完成 L2 人类确认（[policy.rs:150](../../src/body/policy.rs#L150)）；Mesh 缺乏 peer SSRF 白名单拦截（[mesh/mod.rs:399-439](../../src/mesh/mod.rs#L399-L439)）；`MemoryRecord v2` 的所有生产写入器仍硬编码 `trust_level = "medium"` 与空 `contradiction_refs`（[memory/mod.rs:144-147](../../src/memory/mod.rs#L144-L147)）；`tests/real_tasks/tasks.json` 里 17/20 道题本质上是围绕本仓库自身的“自指测试”，且迄今 **0 次**真实运行留档。

**概率性判断（以当前基线推演未来 90 天）**：
- **成立前提**：GitHub 上已有 `16 stars / 3 forks / 0 open_issues / 0 releases`（2026-12-02 11:21 CST），说明核心认知价值已有早期认同，主要瓶颈纯属“可安装、可验证、可闭环”的最后临门一脚。
- **判断 A（置信度 65%–75%）**：若接下来 14 天严格执行“M0 解封铁律”——冻结一切 M2/M3 新代码，先把 RustSec 与 `clippy` 修绿、真实放出可验签 `v1.2.0-rc1`、把评测集替换为外部真实工程/DBA 负载并完成首批 paired A/B 实跑——项目将在 90 天内拿到第一批可信外部标杆用户与真实 Token/磁盘收益实证。
- **判断 B（反证与失败风险 >70%）**：若继续维持“大提交混做多个阶段 + 本地不对齐 CI + 在未出货时继续堆叠内部架构与演说”，产品将大概率停留在高自洽的内部工程样本阶段，边际复杂度收益迅速转负。

---

## 2. 首轮承诺兑现审计（Round 1 -> Round 2 Delta Audit）

基于确定性快照脚本 `skills/agent-body-retrospective/scripts/retro_snapshot.py` 与源码核查，对首轮复盘的路线图承诺与“明确不做”红线逐项验真：

| 首轮承诺 / 红线 | 路线图当前标注 | 实证定性 | 代码与运行事实（`file:line`） |
|---|---|---|---|
| 默认 MCP Profile 切为 `core10` 并在 `tools/call` 强拦截 | M0 W1–W2 `[x]` | **真闭环** | [defaults.rs:90-92](../../src/config/defaults.rs#L90-L92) 默认 `"core"`；[mcp_tools/mod.rs:88-94](../../src/api/mcp_tools/mod.rs#L88-L94) 在分发前调用 `tool_allowed_in_profile` 拦截。 |
| Web 写鉴权、Origin、Content-Type 与 repair POST 化 | M0 W3–W4 `[x]` | **基本闭环（留残口）** | [web/server.rs:113-148](../../src/web/server.rs#L113-L148) 已校验；但 `/api/v1/env/gc?apply=true` 仍为 GET 改状态（[web/server.rs:68-72](../../src/web/server.rs#L68-L72)）。 |
| 协作锁原子性、shared→exclusive 修复与父子路径冲突 | M0 W3–W4 `[x]` | **主体闭环（缺 Fencing 与正则化）** | SQLite `BEGIN IMMEDIATE`（[sqlite_provider/locks.rs:11-61](../../src/storage/sqlite_provider/locks.rs#L11-L61)）与 PG `pg_advisory_xact_lock`（[pg_provider/locks.rs:10-73](../../src/storage/pg_provider/locks.rs#L10-L73)）已真落地；但缺 `fencing_token` 与 `..`/symlink 规范化。 |
| CI 零静默 skip、4 平台确定性发布链与 `v1.2.0-rc1` | M0 W5–W8 部分 `[ ]` | **受阻（CI 红灯）** | `ci.yml` 与 `release.yml` 框架已写好；但 RustSec 与 `ubuntu-24.04-arm` quality-gate 在 CI 失败，Relate 因未配 `RELATE_LIB` 跳过，0 tag / 0 release。 |
| 20 任务真实基线与 paired A/B 验证 | M0 W7–W8 `[x]`（建脚本） | **自嗨偏置 + 0 实跑** | [tasks.json](../../tests/real_tasks/tasks.json) 已建，但 17/20 题面向本仓库自身；本地评测目录不存在，**0 条**真实运行记录。 |
| M1：中央 PDP、L2/L3 FailClosed、审计 Outbox、kernel 切片 | M1 **5/5 全勾 `[x]`** | **勾选漂移（仅原型/未接默认主路径）** | `body-kernel` 内实现了写前 Outbox，但旗舰 `call_tool` 仍在 `record_best_effort`（[mcp_tools/mod.rs:69](../../src/api/mcp_tools/mod.rs#L69)）；`KernelRuntimeBridge` 仅 16 行 SQLite 只读包装且默认不编译；PDP 仅 7 条黑名单并采信入参 `confirm: true`。 |
| M2：MemoryRecord v2、写入/召回屏障、过期遗忘 | M2 **3/5 勾 `[x]`** | **半闭环（缺自动生产者）** | 数据库字段、校验与召回过滤已写；但全部 6+ 生产写入源仍填 `trust_level="medium"` 与 `contradiction_refs: Vec::new()`，[lifecycle.rs:50-76](../../src/memory/lifecycle.rs#L50-L76) 检测完不落盘。 |
| 非目标红线：“不把 AWR / Fast-Weight / Mesh 塞进核心路径” | M0 边界承诺 | **实质违背** | `core10` 中的 `body_state` 已胀大至 23 个 `action` / 41 个参数（[mcp_schemas_ops.rs:416-469](../../src/api/mcp_schemas_ops.rs#L416-L469)），吞并了 `perf_awr`、`ab_report`、`peers`、`fast_weight_snapshot_id` 等边缘能力。 |

---

## 3. 以终为始：终局假设校验与产品定位再校准

跳出代码细节看未来 3–5 年，基础模型的上下文窗口价格只会继续坍塌，主流编码客户端（Claude Code、Codex CLI、Cursor、OpenClaw 等）本身也会内置越来越强的会话压缩与简单记忆功能。这意味着一个冷酷的产品推论：**如果 Agent Body 只做“会话摘要 + 向量检索省 Token”，它会在 18 个月内被模型原生能力与 IDE 吞并。**

真正穿越周期、模型厂商和单个 IDE 都不愿也不便替宿主机彻底兜底的终局层，是一个**跨客户端、确定性优先的宿主机“运行时控制面（Agent Host Control Plane）”**——它在四个物理与工程硬约束上不可替代：

1. **宿主机环境与资产代谢**：管住 Agent 长期运行带来的临时仓库、孤儿进程、端口碰撞、测试脏库和膨胀磁盘（而不是把垃圾留给用户人工擦屁股）。
2. **抗腐烂记忆免疫系统**：长上下文不等于高信噪比；未经验证的错误经验、过期配置与幻觉记忆如果反复被召回，会让更强的模型也稳定变蠢。控制面必须把记忆变成“带来源、带置信度、可矛盾隔离、可自动过期、有审计轨迹”的可信资产。
3. **不可由 LLM 自证绕过的确定性护栏**：概率脑擅长规划，但绝不能自己批准自己的高危动作。所有敏感副作用必须穿过宿主机侧带外审批、最小权限白名单、防 SSRF/路径穿越边界与写前持久审计。
4. **多 Agent 宿主机资源仲裁原语**：当一台机器或一套库上同时跑起多个编码与运维大脑，端口、目录、工作树和共享状态的串行化与 Fencing Token 必须下沉到本体底座，而不是靠 Prompt 口头约定。

**前提假设与失效边界**：上述终局成立依赖三条假设——（H1）多终端/多 Agent 异构并存；（H2）开发者本地与企业私有数据库环境长期存在合规与防误操作诉求；（H3）控制面自身保持轻量、零外部强依赖可落地。如果未来某 OS 厂商或单一巨型 IDE 彻底垄断所有宿主机权限与跨会话状态（H1 失效），Agent Body 的生态位应立即收缩为“面向数据库运维与团队协同的 PostgreSQL 事务记忆与并发锁插件层”，不再追求全能个人宿主机代理。

**产品边界因此必须再次削尖**：
- **核心定位**：服务于高频使用多款 AI 编码/运维工具的个人极客与工程团队，作为 **MCP 侧极简十工具底座（Core Host Control Plane）**，向下依托 SQLite（单机零门槛）与 PostgreSQL（团队事务记忆、RLS 与分布式协作锁）。
- **明确不做**：不自研全能 Agent 编排框架，不做通用网盘或百科 RAG，不把性能剖析（AWR）、实验性快权重（Fast-Weight）、多机联邦网络（Mesh）塞进默认核心工作集——这些能力必须彻底隔离在 `ops` / `full` Profile 或独立扩展包里。

---

## 4. 四视角深剖与问题总账（P0 / P1 / P2）

把 CEO、产品经理、架构师和开发者的审视合并成一张问题总账，剔除情绪和修辞，只留可定位到具体代码的真问题：

### 4.1 关键结构性洞察

- **CEO 视角（主要矛盾转移判断）**：首轮复盘时我们说“工程复杂度跑在产品验证前面”；第二轮之后，这个矛盾没有缩小，反而被 `074ed44` 的大跨步拉大了——156 个文件一次性修改了 M0、M1、M2，但外部依然只有 0 个 Release、0 条第三方 Canary 安装反馈、0 次真实外部任务 A/B 跑分。**在 M0 没有真正把可验签安装包交给第一个外部用户之前，任何对 M2/M3 的继续投入都在制造净负面复杂度。**
- **产品经理视角（`core10` 的诚实性危机）**：把工具数从 43 个压成 10 个本来是为了降低 LLM 上下文税和选择噪音，但 `body_state` 变成了一个 23 个动作、41 个字段的“万能瑞士军刀”（[mcp_schemas_ops.rs:416-469](../../src/api/mcp_schemas_ops.rs#L416-L469)）。更尴尬的是，默认 `core10` 暴露给大模型看的 Schema 里带着 `audit_pending_intents`，而默认二进制并未编译 `kernel-runtime` feature——大模型真按 Schema 调用只会吃一个报错（[body_handlers.rs:613-617](../../src/api/mcp_tools/body_handlers.rs#L613-L617)）。这是典型的“指标降了、实际心智负担和调用失败率没降”。
- **架构师视角（旗舰与微内核的双轨惯性）**：架构文档把 `body-kernel` 定为未来唯一可信运行时，但旗舰与内核目前更像“两套平行宇宙 + 一根 16 行只读细线”。更直接的警报是 `StorageProvider` SPI 方法数在“收敛”口号下反而从 81 涨到 82；旗舰 `call_tool` 每次仍走 `record_best_effort`（审计写入失败直接静默吞掉）。这说明缺乏一道强制规则来阻止新功能继续往旧旗舰单体里塞方法。
- **开发者视角（安全与 CI 的真闭环缺口）**：在细读安全边界代码后，至少还有三处可直接打穿防护的工程漏洞与一处 CI 假绿机制，均需在标榜“可信”前清零。

### 4.2 优先级问题总账（全量附 `file:line` 实证）

| 编号 | 级别 | 问题与源码证据 | 真实影响与风险 |
|---|---|---|---|
| **P0-1** | **P0** | **RustSec 与 CI Quality-Gate 阻断全部发布制品**。<br>证据：[ci.yml:158](../../.github/workflows/ci.yml#L158) 规定 `release-artifacts` 依赖 `security-audit` 与 `quality-and-test`；实测 2026-12-02 11:21 CST Run `46799359554`（`1cdb416`）中 `Supply-Chain Security Audit (RustSec)` 失败（`Audit Cargo.lock advisories`），`ubuntu-24.04-arm` 在 `Run quality gate` 步骤失败。`Cargo.toml:3` 仍为 `1.1.0`，0 tag / 0 release。 | 4 平台安装包完全产不出来，`v1.2.0-rc1` 无法发布；且本地无 `clippy` 时 [Makefile:40](../../Makefile#L40) 跳过 lint 导致假绿错觉。 |
| **P0-2** | **P0** | **M1 勾选漂移与旗舰/内核双轨割裂**。<br>证据：[roadmap-endgame-m0-m4.md:97-103](../../docs/src_doc/roadmap-endgame-m0-m4.md#L97-L103) M1 全勾 `[x]`；但旗舰 [mcp_tools/mod.rs:69](../../src/api/mcp_tools/mod.rs#L69) 仍用 `AuditLogger::record_best_effort`，[kernel_runtime.rs:8-15](../../src/body/kernel_runtime.rs#L8-L15) 仅 16 行且默认未启用（[Cargo.toml:61-62](../../Cargo.toml#L61-L62)），SPI 反增至 82 方法。 | 真实生产路径并没有 L2/L3 写前 Outbox 与 Fail-Closed 审计保证，PG/DuckDB 模式下 `audit_pending_intents` 直接失效。 |
| **P0-3** | **P0** | **PDP 自证式确认与窄黑名单绕过**。<br>证据：[policy.rs:150](../../src/body/policy.rs#L150) 直接读 MCP 入参 `args.get("confirm")` 当确认凭证；`classify_mcp_high_risk`（[policy.rs:155-197](../../src/body/policy.rs#L155-L197)）仅列 7 类模式，其余直接返回 `L0Observe / allowed=true`，导致 `body_state(heal/perf_delete/perf_tune/handoff_save)`、`body_mesh_query(dialogue_send/lock_acquire)`、`body_memory_add`、`body_session_close` 绕过 PDP；Web [server.rs:65-79](../../src/web/server.rs#L65-L79) 只管 3 路由且 `/api/v1/env/gc?apply=true` 仍是 GET 改状态；[locks_api.rs:139](../../src/web/locks_api.rs#L139) 绕开配置态 `PolicyDecisionPoint::from_config`。 | 提示词注入即可自传 `{"confirm": true}` 放行 L2 动作；大量有副作用工具与 HTTP 接口游离在策略控制面之外。 |
| **P0-4** | **P0** | **Mesh SSRF 与任意文件读取未收敛**。<br>证据：[mesh/mod.rs:399-439](../../src/mesh/mod.rs#L399-L439) `MeshClient::request` 对任意 `peer` 字符串直接发 HTTP 请求，无白名单/内网与云元数据 IP 校验；[infra_handlers.rs:513-540](../../src/api/mcp_tools/infra_handlers.rs#L513-L540) 把 MCP 传入的 `peer` 直接送进 `acquire_on_peer` / `send_dialogue` 且均不在 PDP 高危分类中；[mesh/mod.rs:541](../../src/mesh/mod.rs#L541) `send_transfer` 只校验文件名 basename（未校验 `canonicalize()` 根目录允许列表）。 | 一旦开启 `full` Profile 或暴露 Mesh 入口，存在明确 SSRF 探测内网与越权读取宿主目录外文件的风险。 |
| **P1-1** | **P1** | **`body_state` God-Tool 膨胀与不可用枚举泄漏**。<br>证据：[mcp_schemas_ops.rs:416-469](../../src/api/mcp_schemas_ops.rs#L416-L469) 含 23 个 `action`、41 个参数；[body_handlers.rs:613-617](../../src/api/mcp_tools/body_handlers.rs#L613-L617) 默认编译下调 `audit_pending_intents` 直接报错。 | 变相击穿 `core10` 降噪承诺，放大 Schema Token 消耗并诱导模型调用默认构建不存在的动作。 |
| **P1-2** | **P1** | **记忆免疫“有盾无兵”与 `100_000` 全表扫描**。<br>证据：所有非测试 `MemoryRecord` 生产写入（[memory/mod.rs:144-147](../../src/memory/mod.rs#L144-L147)、[session/mod.rs:124](../../src/session/mod.rs#L124)、[watcher/handler.rs:369](../../src/watcher/handler.rs#L369)、[auto_sync.rs:194](../../src/hooks/auto_sync.rs#L194)、[remedy.rs:613](../../src/audit/eagle/remedy.rs#L613)、[sleep_compaction.rs:415](../../src/memory/sleep_compaction.rs#L415)）均硬编码 `trust_level="medium"` 与空 `contradiction_refs`；[lifecycle.rs:50-76, 135-156](../../src/memory/lifecycle.rs#L50-L76) 仅靠 7 对中文词组和 `"8000"` 检测矛盾且永不落盘；[memory/mod.rs:178, 195](../../src/memory/mod.rs#L178-L195) 用 `list_all_memories(100_000)` 内存中遍历。 | 新写入的污染/幻觉记忆直接穿过 `medium/high` 召回屏障；记忆库规模增长后更新与巡检退化为全量扫表。 |
| **P1-3** | **P1** | **Real-Task 评测集严重自指且 0 次实跑**。<br>证据：[tests/real_tasks/tasks.json](../../tests/real_tasks/tasks.json) 20 题中有 17 题（关键词脚本命中 16 题 + `research-02` 讨论本库 kernel/ADR）在考 `agent-body` 本身；实跑产物目录尚不存在（0 记录）；[real_task_eval.py](../../scripts/real_task_eval.py) 缺少内置配对 `arm=control|treatment` 对照流。 | 无法向外部证明在通用编码/数据库任务上真有 ≥30% Token 节省或质量正收益。 |
| **P1-4** | **P1** | **协作锁缺 Fencing Token、路径规范化与范围区分**。<br>证据：[coordination/mod.rs:39-44](../../src/coordination/mod.rs#L39-L44) `LockResult::Granted` 无单调递增 `fencing_token`；[lock_registry.rs:64-93](../../src/coordination/lock_registry.rs#L64-L93) 未展开 `..` 与符号链接；[sqlite_provider/locks.rs:39-61](../../src/storage/sqlite_provider/locks.rs#L39-L61) 与 [pg_provider/locks.rs:51-73](../../src/storage/pg_provider/locks.rs#L51-L73) 层级冲突检测未区分 `shared` 与 `exclusive`。 | 发生租约过期脑裂或路径别名绕过时缺乏单调栅栏防覆盖，同一目录下多 Agent 只读共享锁也会被误杀。 |
| **P2-1** | **P2** | **开源社区健康底座与插件契约待补齐**。<br>证据：仓库根目录缺失 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`；Phase 100.4 外部插件一致性测试包尚未启动；`Relate live integration` 在 GitHub CI 因无 `vars.RELATE_LIB` 长期处于 `skipped`。 | 外部开发者缺少安全漏洞上报与贡献准入规范，Relate 图谱后端缺少公开持续回归护栏。 |

---

## 5. 终局 GAP 矩阵与填平路径

| 维度 | 终局要求（3–5 年） | 当前已验证现实（`1cdb416`） | 主要矛盾 | 填平手段 | 量化验收门 |
|---|---|---|---|---|---|
| **可信分发与 CI** | 每次提交确定性全绿，4 平台无人工介入晋级签名制品 | RustSec 与 ARM quality-gate 红灯，0 tag / 0 release，本地缺 `clippy` 致感知失真 | 本地/CI 门禁不对等 + 历史依赖漏洞未升级 | 清理 `Cargo.lock` advisory、补齐本地 `clippy` & `cargo-audit`、真发 `v1.2.0-rc1` 并保护 GitHub Environment | CI 100% 绿灯；GitHub Release 上线并通过 `verify_release.py` |
| **运行时控制面** | 默认主路径经过统一 PDP、带外确认与写前持久审计，零旁路 | `call_tool` 仍走 `record_best_effort`，`confirm` 由 LLM 自填，Mesh SSRF 敞口，SPI 升至 82 | 新旧双轨并行、只建 `body-kernel` 未切默认流量 | L2/L3 写路径与审计主线切入 `body-kernel` Outbox（SQLite+PG）；引入一次性带外确认；封死 Mesh SSRF 与 GET 写接口 | 渗透红队用例 100% 拒绝；故障注入验证审计失败即 Fail-Closed；SPI 冻结不再增长 |
| **记忆免疫与代谢** | 未验证记忆自动进观察/低信区，冲突自动隔离，30 天磁盘有界 | 全员默认写 `"medium"`，`contradiction_refs` 自动生产量为 0，查询 `100_000` 全扫 | 只有“Schema 骨架与被动过滤”，没有“自动生产者与生命周期调度” | 默认未校验来源落 `low`；生命周期审计持久化写入 `contradiction_refs`；索引 SQL 替代全扫；30 天冷归档 GC | 人工注入矛盾经验 100% 自动隔离；7 天连续运行内存/磁盘稳定且检索 P95 不劣化 |
| **极简心智与实证** | 默认工作集极简锐利，真实外部任务稳定证明降本增效 | `body_state` 塞进 23 动作 / 41 参数；17/20 评测题自指且 0 实跑 | 既要控制 Token 税，又舍不得把非核心能力请出 `core10` | 把 `body_state` 削回核心 5–6 个基础状态动作；重构 20 题为外部真实开发/DBA 任务并跑完 `control/treatment` 配对 | `body_state` 动作数 ≤6；真实外部任务配对 A/B 中位 Token 降 ≥30%、成功率不降 |
| **多 Agent 与生态** | 标准化外部插件契约、单调 Fencing 锁、团队级 PG 控制面 | 缺社区治理文件；锁无 `fencing_token` 与 `canonicalize` | 地基未稳就试图提前讨论联邦扩展 | 先补锁安全原语与社区治理文件，待 M0–M2 稳固后在 M3 启动插件 Conformance Kit | 外部至少 1 个独立贡献插件跑通一致性测试；100 并发压测 0 路径穿透冲突 |

---

## 6. 下一阶段可执行 Roadmap 与排期规划

### 6.1 执行铁律（第 2 轮强制加锁）

1. **严格阶段门控（No Exit Gate, No Next Stage）**：上一阶段所有硬退出门全部实证通过并留痕前，**绝对冻结**下一阶段功能开发。
2. **禁止混合大提交**：单个 PR / 提交不得同时跨越 M0 发布修复与 M2/M3 新特性研发。
3. **本地/CI 门禁同构**：开发者合入前必须运行与 CI 完全同口径的 `clippy` 与 `cargo audit`，不允许依赖降级回退“假绿”。

### 6.2 分阶段实施路径（未来 12 周 + M3/M4 前置约束）

#### Sprint R2-A（第 1–2 周）：M0 真解封与外部 Canary 首发
- **唯一目标**：让系统第一次真正离开开发机，作为一个可验签、有真实外部对照基线的 Canary 产物跑起来。
- **关键任务**：
  1. 排查并修复 `Cargo.lock` 的 RustSec 漏洞告警；排查 `ubuntu-24.04-arm` `quality-gate` 失败根因；补齐本地 `clippy` 与 `cargo-audit` 门禁一致性。
  2. 明确 `Relate live integration` 在无自托管 Runner 时的公开策略（如暂标为可选扩展能力，不在 `v1.2.0-rc1` Canary 虚假宣称已跨平台验证）。
  3. 对齐版本号，保护 GitHub `release` Environment 与 `v*` tag，跑通一次完整的 CI 4 平台制品 + 双次 Clean Build SHA-256 一致校验 + Tag 触发 `release.yml` 真正生成 `v1.2.0-rc1` GitHub Release（含 SBOM、cosign 签名、SLSA provenance）并由 `make verify-release` 验签通过。
  4. 重构 `tests/real_tasks/tasks.json`：最多保留 3 题本体基础自检，其余 ≥17 题全部换成**独立外部工作负载**（第三方开源小仓定位 Bug、真实 SQL/PG 慢查询诊断、日志异常排查、跨会话断点接续）；在 `scripts/real_task_eval.py` 内置 `arm=control|treatment` 配对输出，完成首轮基线实测。
- **M0 硬退出门（全部满足才算过关）**：GitHub Actions 主工作流全绿出齐 4 平台压缩包 + `v1.2.0-rc1` 在 GitHub Releases 公开发布且验签通过 + 实跑配对评测记录落盘 + 至少 3 名外部/异构环境 Canary 安装与 5 分钟内回滚演练成功。

#### Sprint R2-B（第 3–6 周）：重启并真闭环 M1 旗舰可信控制面
- **唯一目标**：把已勾选却仍是“原型/半吊子”的 M1 真正焊死在默认旗舰运行路径上，解决所有 P0 安全短板。
- **关键任务**：
  1. **消灭自证式确认**：移除 `policy.rs` 直接信任 `args.get("confirm")` 的逻辑，改为由 CLI TTY 或 Web 控制台带外签发短时效、一次性绑定 `(action, target, nonce)` 的审批凭证。
  2. **收敛全量写操作 PDP 与 HTTP 边界**：将 `classify_mcp_high_risk` 的窄黑名单改成全量写操作/外部通信操作显式分级（未分级写操作默认拦截）；纳管 `body_state` 写动作、`body_mesh_query`、`body_memory_add`、`body_session_close`；将 `/api/v1/env/gc?apply=true` 改为 POST；`locks_api.rs` 统一改走 `PolicyDecisionPoint::from_config`。
  3. **封死 Mesh SSRF 与文件越权**：`MeshClient` 强制校验配置的 peer 白名单并拦截私网/回环/云元数据网段及非 HTTP(S) 协议；文件传输强制做根目录白名单 + `canonicalize()` 校验防符号链接逃逸。
  4. **加固协作锁**：为 `LockResult::Granted` 引入后端原子生成的单调 `fencing_token`；在加锁入口规范化 `..` 与真实路径；层级冲突检查区分 `shared`（共享读不互斥）与 `exclusive`。
  5. **单轨切流与 SPI 止血**：将旗舰核心 L2/L3 写路径与审计主路径切入 `body-kernel` 的写前持久 Outbox（同时覆盖 SQLite 与 PostgreSQL，清除主路径 `record_best_effort` 依赖）；宣布冻结 `StorageProvider` 方法数（≤82 只减不增）。
- **M1 硬退出门**：构造针对“伪造 confirm、SSRF、文件越权、GET 删资源、脑裂锁覆盖”的安全回归套件 100% 拦截；审计写失败故障注入测试证明业务拒绝执行或进入明确 `audit-pending` 恢复队列。

#### Sprint R2-C（第 7–12 周）：M2 瘦身 `core10` 与真记忆免疫
- **唯一目标**：砍掉偷渡进核心的 God-Tool 噪音，让记忆系统从“靠人工打标”变成“默认防御 + 自动纠偏”。
- **关键任务**：
  1. **拆解 `body_state`**：`core10` 中的 `body_state` 仅保留 ≤6 个极简核心动作（如 `manifest/vitals/envelope/handoff_save/handoff_resume/runtime_mode`），将 `perf_awr`、`ab_report`、`peers`、`memory_quarantine`、`audit_pending_intents` 等迁出至 `ops`/`dev` 专用工具；按编译 feature 动态生成 Schema，禁止暴露当前未编译能力的枚举项。
  2. **记忆自动分级与冲突落盘**：自动同步/监听采集写入默认标为 `low` 或待校验状态，仅经人工确认或实证测试通过的经验升为 `medium/high`；改造 `MemoryLifecycleManager`，将检测到的冲突真实写回双方的 `contradiction_refs` 并自动隔离污染源；把 `update_trust` / `list_quarantined` 的 `list_all_memories(100_000)` 改成带条件 SQL 索引查询。
  3. **30 天代谢压测与真 A/B 达标**：执行包含热/温/冷归档与自动清理的 7–30 天模拟压缩验证，并用重构后的 20 题外部真实负载完成 ≥2 模型 × 2 客户端多轮配对 A/B 实跑。
- **M2 硬退出门**：`core10` 全工具 Schema 体积稳定可控且无死枚举；外部真实任务配对 A/B 实测 Token 中位降幅 **≥30%**、任务成功率不低于对照组；连续运行磁盘增长受配置上限约束。

#### M3 / M4（第 13 周之后，受前述阶段硬门控约束）
- **M3（生态契约与社区治理）**：补齐 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`，完成 Phase 100.4 外部插件协议稳定版与 Conformance Kit，达成至少 1 个仓库外插件和 3 个主流客户端适配器（Claude Code / Codex / OpenClaw）零侵入稳定接入。
- **M4（多 Agent 团队控制面）**：基于单调 Fencing Token、PostgreSQL 事务隔离与配置化策略路由，支撑多 Agent 并发协作与跨机安全接力。

### 6.3 止损与转向条件（Stop-Loss Triggers）

- **止损线 1（发布纪律）**：若 Sprint R2-A（2 周）结束时 RustSec 或 CI 4 平台仍未绿、或 `v1.2.0-rc1` 仍未发布，**无限期冻结所有功能分支**，直到发布链恢复绿灯。
- **止损线 2（核心价值证伪）**：在外部真实任务配对 A/B 中，若开启 `agent-body` `core10` 相比原生对照组的**中位 Token 降幅 <15%** 或**任务成功率下降 >5%**，停止扩写任何周边模块，立即回溯 `body_brief` / 记忆召回信噪比与工具税，必要时做减法砍工具。
- **止损线 3（内核双轨成本失控）**：若在 Sprint R2-B 结束时旗舰仍无法将 L2/L3 切到 `body-kernel`、且 `StorageProvider` 方法继续超过 85 个，停止双轨兼容幻觉，二选一拍板：要么冻结旧旗舰进入维护模式直接让 Slim Kernel 作为下一代主二进制，要么正式放弃重做微内核把安全约束直接做进单一运行时。

---

## 7. 验证记录、未决问题与下轮触发条件

### 7.1 本轮实操验证记录（全部于本机及 GitHub API 实测，2026-12-02 CST）

- `python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github`（采集时间 `2026-12-02T11:21:42+08:00`）：exit 0。实测 `modules=27`、`mcp_tools=43`、`cli_commands=31`、`spi_methods=82`、`tables=29`、`verified_tests=744`、`rust_code=334 files / 144,050 lines`、`body_state=23 actions / 41 params`、`KernelRuntimeBridge prod=16 lines`；GitHub 实时状态为 `stars=16, forks=3, open_issues=0, releases=0`，Run `46799359554`（`1cdb416`）处于 `in_progress`，其中 `Supply-Chain Security Audit (RustSec)` 已 `failure`、`Build, Quality Gate & Test (ubuntu-24.04-arm)` 已 `failure`（失败步 `Run quality gate`）、`PostgreSQL 18 Transactional Memory` 为 `success`、`Relate live integration` 为 `skipped`，`ubuntu-latest` / `macos-latest` / `Release Benchmark & SLA Gate` 仍为 `in_progress`（**未宣称这些进行中 Job 通过**）。
- `make quality-gate && make verify-tooling`：exit 0。`evolution_manifest.py --check`（0 漂移）、`citizen_sync.py --audit`（CC-1~CC-8 全过）、`arch_boundary_check.py`、`lint-panic`、`code_hygiene.py`（`let _ =` 1/15、`>1000L` 文件 0、WaitEventId 18/18）、`cargo rustc --lib/--bin -D warnings`、`cargo check --locked --workspace --all-targets` 与 `tests/real_tasks` 4 项工具链单测通过；**注：本机未安装 `clippy`，`Makefile:40` 跳过了 `cargo clippy`**。
- 注：本轮复盘严格未执行新 Cargo 发布构建或 `make verify-decks`（且 HTML 演说不作为架构证据）。

### 7.2 需要创始人拍板的三件事

1. **L2 人类带外确认的交互形态**：在无人值守/无头终端调用 MCP 时，彻底废除 `args.confirm=true` 后，L2 审批优先采用“Web 控制台挂起确认队列 + 短超时阻塞/轮询”还是“本地 Unix Socket / TTY 审批守护弹窗”？
2. **`body_state` 瘦身后的兼容性方案**：将 `perf_awr` / `ab_report` / `peers` / `memory_quarantine` 拆出 `core10` 时，是直接从 `core10` 删除并引导用户按需切 `ops` Profile，还是保留一个短周期弃用提示？
3. **Relate 图谱后端的 CI 策略**：在公有 GitHub Actions 尚无自托管 Runner 运行 `librelate_ffi.so` 的当下，是否将 Relate 明确降级为“Experimental 可选扩展”，从 `v1.2.0-rc1` 主干发布承诺中解耦？

### 7.3 下一轮（第 3 轮）复盘触发条件

满足以下任一条件即启动第 3 轮复盘（不设空转日历）：
- **正向里程碑触发**：GitHub Actions 4 平台全绿且 `v1.2.0-rc1` 正式发布，同时首批 ≥20 题外部真实任务 A/B 基线数据采集完成；
- **时间盒强触发**：距离本轮 14 天后（**2026-12-16**），无论 `v1.2.0-rc1` 是否上线，强制盘点 Sprint R2-A 是否完成或触发“止损线 1”。

---

## Sources

- 上一轮复盘：[2026-12-01-agent-body-endgame-review.md](2026-12-01-agent-body-endgame-review.md)
- 唯一活跃路线图：[docs/src_doc/roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md)
- 发布与 CI 证据：[Cargo.toml](../../Cargo.toml)、[Makefile](../../Makefile)、[.github/workflows/ci.yml](../../.github/workflows/ci.yml)、[.github/workflows/release.yml](../../.github/workflows/release.yml)
- 核心源码核查位置：
  - 默认配置与 MCP 分发：`src/config/defaults.rs:90-92`、`src/api/mcp_tools/mod.rs:69,88-94`、`src/api/mcp_schemas_ops.rs:416-469`、`src/api/mcp_tools/body_handlers.rs:613-617`
  - 内核桥接与策略控制面：`src/body/kernel_runtime.rs:8-15`、`src/body/policy.rs:135-197`、`src/web/server.rs:65-79,113-148`、`src/web/locks_api.rs:137-145`
  - Mesh 与协作锁：`src/mesh/mod.rs:399-439,541`、`src/api/mcp_tools/infra_handlers.rs:513-540`、`src/coordination/mod.rs:38-44,130-156`、`src/coordination/lock_registry.rs:64-93`、`src/storage/sqlite_provider/locks.rs:11-61`、`src/storage/pg_provider/locks.rs:10-73`
  - 记忆免疫与评测基线：`src/memory/mod.rs:141-198`、`src/memory/lifecycle.rs:50-76,130-158`、`tests/real_tasks/tasks.json`、`scripts/real_task_eval.py`
- 实时 GitHub API 状态采集（2026-12-02 11:21:42 +08:00）：`https://api.github.com/repos/digoal/agent-body` 及 `/actions/runs/46799359554/jobs`
