# Agent Body 终局反推与首轮项目复盘

> 日期：2026-12-01
> 基线：`main@99751db`，文档版本 `v1.1.0`
> 范围：产品终局、架构事实、安全正确性、工程效能、生态边界与 Roadmap
> 状态：已完成
> 验收问题：Agent Body 是否面向终局设计？距离终局还有哪些 GAP？当前应先做什么、停止做什么？

## 1. 执行摘要

1. **终局不是“更大的 Agent”，而是“可替换大脑 + 永驻身体 + 可信记忆 + 治理审计 + 生态器官”。** Agent Body 的正确定位是 Agent Host Control Plane，而不是通用 Memory、编排框架或沙箱。
2. **项目方向正确，Phase 99–100 已摸到终局骨架。** `ActionEnvelope`、规范事件日志、可重建投影、身份链、`L0~L3`、AOPCC、协作锁、Freshness 都是长期不变量。
3. **旗舰尚未真正运行在微内核上。** `kernel/` 是目标运行时和协议原型；旗舰仍围绕传统 `StorageProvider` 单体演进，不能把目标架构表述为当前事实。
4. **当前 P0 不是缺功能，而是信任与正确性未闭合。** MCP 缺少统一自治门禁、规范审计 FailOpen 且错误被丢弃、协作锁存在假授权路径、Web/Mesh/SSRF/RLS 仍有高风险缺口。
5. **下一阶段应停止扩面，进入“核心冻结 + 可信发布 + 真实任务验证”。** 先发布默认 10 工具、可审计、可回滚的核心版本，再扩展生态和多 Agent 控制面。

## 2. 终局与成立前提

### 2.1 终局形态

```text
瞬态大脑：任意 LLM 客户端 / 模型 / 编排框架
        ↕ MCP / Hook / CLI
永驻身体：身份、事实、记忆、策略、租约、审计、保鲜、协作
        ↕ 协议与适配器
生态器官：CodeGraph、沙箱、Vault、数据库、SIEM、Mem0/Letta、Mesh
```

五个终局不变量：

1. **大脑可替换**：模型和客户端变化，不丢失身份、记忆、权限和任务状态。
2. **上下文是工作内存**：Prompt 只保留当前任务最小高信号集合，事实与历史在体外。
3. **动作可治理**：每个动作有身份、能力、策略、幂等、fencing、trace 和审计。
4. **资源可协调**：多 Agent 共用端口、目录、数据库、服务时，有确定性租约和冲突处理。
5. **知识有生命周期**：记忆有来源、置信度、时效、矛盾、隔离和遗忘机制。

### 2.2 主观概率判断

以下为判断，不是统计结论：

- 通用记忆、摘要、工具目录被主流客户端原生吸收：**75%**。
- 跨客户端身份、宿主治理、审计、多 Agent 协调仍需要独立层：**70%**。
- Agent Body 成为每台电脑必装的 OS 级入口：**25%**。
- Agent Body 成为该层的开放协议、参考实现或事实标准之一：**45%**。

### 2.3 成立前提

- Agent 会长期驻留并拥有一定宿主权限。
- 客户端愿意接入并遵守 Hook/MCP 契约。
- 宿主事实可以增量、低噪声感知。
- 本地优先的 Token、磁盘和质量净收益可被真实任务验证。
- 身体层保持足够小和可信，避免重演“大厂 IT 系统 landing 成本”。

## 3. 定位、边界与生态

### 3.1 主要矛盾

Agent 的主要矛盾不是模型不够聪明，而是：

- 瞬态认知与持续宿主状态断裂。
- 无限增长的工具/记忆与有限上下文注意力冲突。
- 自主性提升与信任、权限、审计要求同步提升。
- 多 Agent 并发与共享资源冲突。
- 跨模型、跨客户端连续性与专有会话封闭性冲突。

### 3.2 产品边界

| 领域 | Agent Body 应做 | 不应替代 |
|---|---|---|
| 宿主事实 | 端口、进程、服务、Cron、仓库、工具能力、文件依赖 | 通用监控/APM |
| 身份连续性 | BodyId、AgentId、SessionId、Capsule | IAM、统一身份平台 |
| 上下文代谢 | Brief、Recall、Guard、Read Ledger、预算裁剪 | 客户端最终 Prompt 与主规划循环 |
| 策略自治 | `L0~L3`、PolicyDecision、Capability、审批 | 企业级策略引擎/IAM |
| 协作并发 | Lease、Lock、WFG、Wait Queue、Fencing | Raft、分布式共识 |
| 审计事件 | ActionEnvelope、KernelEvent、可重建投影 | 通用 SIEM/ELK |
| 存储 | 本体元数据、图谱、记忆、审计 | 通用 OLTP/向量数据库 |
| 安全隔离 | 与沙箱协作，提供事实和门禁 | Docker/gVisor/Firecracker |
| 密钥 | 识别敏感路径、脱敏、接入 Keychain | Vault/1Password |
| 编排 | 提供锁、租约、事实、处方 | LangGraph/CrewAI |

### 3.3 生态协作理念

1. **Protocol first**：MCP/Hook/CLI 是入口，`body-sdk`、JSON-RPC、ActionEnvelope、KernelEvent 才是长期契约。
2. **Canonical event first**：审计、JSONL、SIEM、DuckDB、Web 都是可重建投影。
3. **Macro body, micro tools**：Body 管宏观拓扑与治理，CodeGraph 管符号，Vault 管密钥，沙箱管隔离。
4. **Stable core, optional packs**：核心小而稳定，Code、DB/AIOps、Observability、Mesh、Memory Backend 按需装配。
5. **Adapter conformance，不是机械 1:1:1**：核心能力跨入口语义一致，高级能力按场景暴露。

## 4. 架构与代码证据

### 4.1 已具备终局价值的设计

| 设计 | 证据 | 判断 |
|---|---|---|
| 脑体分离 | 根包无 ReAct 主循环，MCP/Hook/CLI/Web 多入口 | 成立 |
| 统一动作信封 | `kernel/body-sdk/src/types.rs:147` 的 `ActionEnvelope` 覆盖 identity、capability、policy、idempotency、fencing、trace | 方向正确 |
| 规范事件与投影 | `kernel/body-kernel/src/audit_journal.rs:8`、`src/audit/projections.rs:181` | 架构价值高，但保证未闭合 |
| 身份与连续性 | BodyManifest、AgentId、ContinuityCapsule | 基础成立，身份链未完全贯穿 |
| 资源协调 | `src/storage/capabilities.rs:71` 的 `CoordinationStore`、AOPCC、WFG | 机制存在，正确性有缺口 |
| 记忆保鲜 | FreshnessReconciler、写穿失效、SleepCompactor | 对抗陈旧，但不等于记忆可信 |
| 微内核与 contrib | `kernel/` 3 crates、12 个 contrib、3 个精简发行版 | 目标架构，不是旗舰现状 |

### 4.2 当前架构事实

- 旗舰 `Cargo.toml:29-42` 只依赖 `body-sdk` 和两个 contrib，没有依赖 `body-kernel` / `body-protocol`。
- `KernelRuntime` 主要在 `kernel-minimal` 等独立发行版和 contrib 测试中使用。
- `StorageProvider` 仍有 81 个方法，见 `src/storage/spi.rs:9`。
- `KernelEventRecord` 没有显式事件版本号，见 `kernel/body-sdk/src/types.rs:230-241`。

**结论**：项目已经设计出终局骨架，但旗舰与微内核仍是两条并行轨道。下一步应先决定 kernel 是“未来核心”还是“实验参考”，避免继续宣传与代码事实分离。

## 5. 问题清单

### P0：信任与正确性

#### P0-1 MCP 缺少统一自治门禁

- `src/api/mcp_tools/mod.rs:31-91` 直接分发工具调用，没有统一 `PolicyDecisionPoint`。
- `mesh_transfer_send` 可读取任意本地文件并发送，见 `src/api/mcp_tools/infra_handlers.rs:551`、`src/mesh/mod.rs:528`。
- `body_lock_release` 支持 `force`，可直接强制释放他人锁，见 `src/api/mcp_tools/infra_handlers.rs:300-327`。
- 部分高危能力依赖客户端 Hook，但 MCP 直调可绕过。

**影响**：Prompt Injection 或恶意 Skill 可能把 Body 变成外发、强解锁、改配置的通道。

#### P0-2 规范审计未形成硬保证

- `CanonicalAuditJournal` 使用 `FailOpen`，见 `kernel/body-kernel/src/audit_journal.rs:27-29`。
- kernel 调用方丢弃审计错误，如 `let _audit_errs`、`let _errs`，见 `kernel/body-kernel/src/engine.rs:335`、`engine_fdw.rs:361`、`dispatcher/pipeline.rs:392`。
- BgWorker 审计的 `evidence_sha256` 为空，见 `kernel/body-kernel/src/engine.rs:343,368`。

**影响**：“所有动作可追溯、可重放”尚未成立。低风险读操作可讨论 FailOpen；L2/L3 写操作必须 FailClosed 或进入持久化 outbox。

#### P0-3 协作锁存在假授权路径

- 同一 Agent 从 shared 升级 exclusive 时，即使写入失败仍可能返回 `Granted`，见 `src/coordination/mod.rs:115-149`。
- 祖先/后代目录冲突只在 PreToolUse Hook 检查，没有进入锁获取原语。
- `release` 先查持有者再按 `lock_id` 删除，检查与删除非原子，见 `src/coordination/mod.rs:233-244`。

**影响**：多 Agent 场景可能出现并发写覆盖，直接破坏 Body 的核心承诺。

#### P0-4 Web 与 kernel 安全边界仍有缺口

- Web 默认回环且无 token 时写端点不鉴权，见 `src/web/server.rs:55-99`。
- JSON 解析不校验 `Content-Type`，也不拒绝非受信任 `Origin`，见 `src/web/http.rs:129-133`，存在 CSRF 风险。
- kernel `run_object_access_gate` 丢弃 `AllowWithRls(_)` 的 RLS 条件，见 `kernel/body-kernel/src/dispatcher/pipeline.rs:357-375`。

### P1：契约、记忆与上下文

#### P1-1 旗舰未接入微内核，SPI 过胖

- 旗舰没有依赖 `body-kernel` / `body-protocol`。
- `StorageProvider` 仍有 81 个方法。
- `KernelEventRecord` 缺少显式版本号。
- Phase 100.4 外部协议、兼容矩阵、一致性测试 kit 仍待实施，见 `docs/src_doc/roadmap-phase100.md:95-110`。

#### P1-2 记忆有新鲜度，缺少可信度

`MemoryRecord` 见 `src/storage/models.rs:83-96`，缺少：

- `provenance`
- `confidence`
- `trust_level`
- `expires_at`
- `last_verified_at`
- `contradiction_refs`

文件新鲜不等于记忆正确。需要写入屏障、召回屏障、隔离区和遗忘策略。

#### P1-3 默认仍制造上下文税

`default_mcp_profile()` 返回 `full`，见 `src/config/defaults.rs:90-92`。默认暴露 43 个工具与“递弱代偿防膨胀”的初心冲突。

#### P1-4 发布与 CI 未达到可信底座标准

- GitHub 当前没有 release。
- PG helper 未设置 `AGENT_BODY_REQUIRE_PG` 时静默跳过，见 `tests/common/pg.rs:18-25`。
- Relate 测试缺动态库时直接返回，见 `tests/relate_graph_integration.rs:43-45`。
- 性能基准主要是 debug 计时断言，见 `tests/benchmarks.rs:35-44,134-144`。
- release 工作流不依赖 CI，macOS Intel 跳过冒烟，见 `.github/workflows/release.yml:44-87`。
- systemd 安装以 root 运行时没有 `User=` 和加固配置，见 `Makefile:114-130`。
- 无 `rust-version`，构建未使用 `--locked`，制品无 SBOM/签名/provenance。

### P2：复杂度与外部验证

- 当前有 19 个 crate、12 个 contrib、43 个 MCP、31 组 CLI、43 份 roadmap、28 份 design doc。
- 公开仓库截至 2026-12-01 为 15 stars、3 forks，尚无 release。
- Phase 98 明确披露真实因果数据尚未积累、合成场景不等于真实分布，见 `docs/src_doc/roadmap-phase98.md:301-313`。

**判断**：工程完成度已高于产品验证度。项目需要复杂度预算和真实用户canary，而不是继续按器官和 Phase 数量扩面。

## 6. GAP 分析

| GAP | 现状 | 目标 | 解决思路 |
|---|---|---|---|
| 信任门禁 | Hook 与部分 Handler 分散裁决 | 所有入口统一 PolicyDecisionPoint | 能力作用域、L2/L3 FailClosed、审批与审计 |
| 审计保证 | FailOpen、错误丢弃、部分证据为空 | 动作可追溯、可重放、可告警 | 持久化 outbox、事件版本、trace 贯穿、保留策略 |
| 协作正确性 | 锁升级、祖先冲突、释放竞态 | 确定性资源协调 | 原子 CAS、层次锁、条件删除、fencing |
| 架构收敛 | 旗舰与 kernel 并行 | 旗舰逐步运行在稳定 kernel 上 | 先定 kernel 战略，再按 ports/adapters 渐进迁移 |
| 记忆可信 | 有来源字段和新鲜度 | 有证据、置信、时效、隔离 | MemoryRecord v2、写入/召回屏障 |
| 上下文代谢 | 工具多、默认 full | 最小高信号上下文 | 默认 core、渐进披露、JIT Recall、Token Budget |
| 发布可信 | 无 release、CI/release 断层 | 可复现、可验证、可回滚 | semver、locked、SBOM、签名、非 root |
| 生态契约 | 内部 SPI 为主 | 第三方可开发、验证、发布 | Phase 100.4、语言无关协议、conformance kit |
| 真实证据 | 机制基准和合成场景 | 真实任务质量/成本帕累托 | 20+ 真实任务、多模型、多客户端 A/B |
| 复杂度治理 | Phase/文档/工具持续增长 | 核心小、能力包可选 | 复杂度预算、单一活跃 roadmap、归档历史 |

## 7. 决策与路线图

### 7.1 战略决策

1. **把 Agent Body 定位为 Host Control Plane，不做通用 Agent Runtime。**
2. **把 Phase 100.4 提前**，与核心冻结合并。
3. **默认暴露 core，不再以工具数量为 KPI。**
4. **先修 P0 信任与正确性，再扩生态和场景。**
5. **kernel 先定型为“未来核心”或“实验参考”之一，禁止继续模糊叙事。**

### 7.2 Roadmap

| 阶段 | 时间 | 目标 | 关键交付 | 验收 |
|---|---|---|---|---|
| M0 | 0–8 周 | 可信发布与核心冻结 | 默认 core；统一核心入口；修 CI/release；semver、`rust-version`、`--locked`；v1.2.0 tag、checksum、SBOM、签名；非 root systemd；20 个真实任务基线 | clean checkout locked 构建通过；0 静默 skip；CI 失败不能发 release；四平台真实 smoke；安装 <5 分钟 |
| M1 | 2–4 个月 | 信任与身份契约 | 中央 PDP；Capability Scope；AgentId 全链路；L2/L3 FailClosed；审计 outbox；事件 schema v1；trace 贯穿；Web/SSRF/Mesh 修复 | 100% L2/L3 动作可审计；审计失败可重试/告警；外部安全审计无高危；锁回归全绿 |
| M2 | 4–8 个月 | 上下文代谢与记忆可信 | Memory provenance/confidence/expiry/quarantine；Token Budget；渐进工具披露；JIT Recall；事件保留/归档/压缩；真实任务 A/B | Token 中位数降 ≥30%；关键事实召回 ≥95%；任务成功率不下降；30 天磁盘增长有界 |
| M3 | 8–12 个月 | 生态契约 | Phase 100.4；语言无关插件协议；一致性测试 kit；签名能力包；OTel/SIEM/沙箱/DB/CodeGraph 适配器 | 至少一个仓库外插件通过契约测试；3 个参考集成；SDK 升级有迁移指南 |
| M4 | 12–24 个月 | 多 Agent 控制面 | 资源调度、配额、联邦身份、Mesh 密钥轮换/撤销、跨机租约、租户隔离 | 100 并发 Agent；0 端口/目录冲突；P95 锁延迟 <10ms；审计完整重放 |

### 7.3 明确不做

- 不追求 MCP/CLI/Web 机械 1:1:1 全覆盖。
- 不在外部消费者出现前继续拆 SPI 和 kernel。
- 不把 fast-weight、AWR、Eagle、Mesh 全部塞进核心路径。
- 不自建编排器、IAM、沙箱、通用向量数据库、SIEM。
- 不允许自动进化直接修改安全策略；事实可自动学习，策略必须受控演进。
- 不让每次代码变更都同步所有 HTML 和历史 roadmap。
- 四平台发布链路未稳前，不扩 Windows 和新发行版。

### 7.4 北极星指标

> **质量不下降的前提下，每个可信完成任务的全成本持续下降。**

全成本包括 Token、磁盘增长、人工纠错、任务返工、安全与合规风险。

## 8. 验证记录

| 检查 | 结果 | 说明 |
|---|---|---|
| `make quality-gate` | 通过 | 0 drift；架构边界、panic、hygiene、strict lint 均通过 |
| `RUST_TEST_THREADS=1 make test` | 未完成 | 10 分钟窗口内被终止于 `fast_weight_m3_live_pg18_gates_unlearn_rollback_and_million_events`；此前完成的 target 全部通过 |
| 源码审计 | 完成 | 使用 CodeGraph + 精确源码读取，未分析 presentation HTML |
| 公开仓库核查 | 完成 | 截至 2026-12-01：15 stars、3 forks、无 release |
| 工作树 | 干净 | 复盘过程未修改产品代码 |

## 9. 未决问题与下次复盘触发条件

### 未决问题

1. kernel 是未来旗舰核心，还是独立实验运行时？
2. 默认 core 的 10 个工具具体清单如何确定？
3. Body 的审计失败策略如何按 L0~L3 分级？
4. 记忆可信度的最小字段和默认保留策略是什么？
5. 第一个真实用户 canary 场景选代码研发、数据库运维还是内容研究？

### 下次复盘触发条件

- M0 发布完成并获得首批外部用户。
- 出现真实安全事件、锁冲突或审计丢失。
- 主流客户端原生记忆/工具治理覆盖大部分 Body 能力。
- kernel 与旗舰完成首次运行时集成。
- 真实任务 A/B 证明 Token/质量/磁盘净收益达到或未达到阈值。

## Sources

- [Agent Body GitHub](https://github.com/digoal/agent-body)
- [Agent Body Releases](https://github.com/digoal/agent-body/releases)
- [MCP Specification 2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18)
- [Anthropic: Effective context engineering for AI agents](https://www.anthropic.com/research/effective-context-engineering-for-ai-agents)
- [Anthropic: Code execution with MCP](https://www.anthropic.com/research/code-execution-with-mcp)
- [Letta: Stateful Agents](https://docs.letta.com/guides/agents/memory)
- [Mem0 Open Source Overview](https://docs.mem0.ai/open-source/overview)
