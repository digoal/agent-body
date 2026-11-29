# Phase 86 规划 — 鹰眼 (Agent Eagle-Eye)：Agent 行为全景诊断 (ISSUE #60)

> 状态：**✅ 核心已落地**（按全部 5 项推荐方案实施）。上游依赖：Phase 85 的 `agent_id` 与审计哈希链。

## 0. 需求原文与拆解

> 60. 鹰眼功能（分析 Agent 的行为，宏观、微观全面细致地了解 Agent 的会话、跨会话等行为。基于数据诊断 Agent 和 LLM、MCP、A2A、Hook、Tools 的交互，各种 Skill / Prompt / Profile / Memory 的组合能力、召回、上下文质量等）。

| 关键词 | 落成的能力 | 一句话 |
| --- | --- | --- |
| 微观 | 单会话时间线 + 逐工具归因 | 这一次会话里到底发生了什么、哪一步浪费了 |
| 宏观 / 跨会话 | 按 `agent_id` 的趋势与对比 | 这个 Agent 这周比上周好还是差、差在哪 |
| 交互诊断 | LLM / MCP / A2A(Mesh) / Hook / Tools 五类"边"的调用量、时延、失败、成本 | 哪条边是瓶颈 |
| 组合能力 | Skill / Prompt / Profile / Memory 组合 vs 结果 | 哪种组合更省、更稳 |
| 召回与上下文质量 | 记忆命中率、重复读、水位曲线、无效上下文占比 | 喂给模型的东西有多少是有用的 |

## 1. 终局推演与 GAP

**终局**：每个 `agent_id` 都有一张持续更新的"体检单"——效率、稳定性、上下文质量三个分数，加一份可执行的诊断清单（"第 3 步起连续 4 次读同一个文件"、"memory_search 近 20 次 70% 零命中"）。人和 Agent 自己都能读，改配置后能看到分数变化。

**现状资产（已实测，不是纸面）**

| 资产 | 现状 | 鹰眼可用度 |
| --- | --- | --- |
| `audit_events` | 本机近 30 天 14,261 条（IN_AGENT 10,856），含工具名、结果、耗时 | 高，宏观主数据源 |
| 审计链 + `agent_id` | Phase 85 刚落地，从现在起才有归属 | 高，但**历史数据没有 agent_id** |
| `token_audit` | 已能读 `transcriptPath` 按工具归因字节与 Token、水位档位 | 高，微观主数据源，可直接复用 |
| `replay_bench` | 离线回放 A/B | 中，可复用解析 |
| Transcript | 本机 `brain/` 下 387 个会话，每步有 `type`/`source`/`created_at` | 高，但各客户端格式不同 |
| 记忆召回 | `body_memory_search` 有，但**命中与后续是否被用**没有记录 | **缺口** |
| Skill / Prompt / Profile 组合 | 没有结构化记录；只能从 transcript 里推（读了哪个 SKILL.md） | **缺口** |
| A2A(Mesh) | 有 `mesh_collab` 审计，量小 | 中 |

**GAP**：① 没有统一的"会话事件"模型把多客户端 transcript 与审计事件对齐；② 召回与组合信息缺失；③ 没有确定性的诊断规则与评分；④ 没有查看入口。

## 2. 产品边界（什么做、什么不做）

| 做 | 不做 | 不做部分如何协作 |
| --- | --- | --- |
| 确定性统计、规则诊断、评分、趋势 | **LLM-as-judge 评估答案对错** | 导出标准化会话事件 JSON，交给外部评测/可观测产品（Langfuse、Phoenix 一类） |
| 只读元数据：工具名、字节数、耗时、命中数、哈希 | 不存会话正文、不存 prompt 原文 | 需要正文的场景由用户在外部产品里做 |
| 指出相关性（"这类组合平均省 X%"） | **不宣称因果**，不自动改 Agent 配置 | 建议以"处方"形式给出，由人或 Agent 自己决定是否采纳 |
| 本机、单宿主视角 | 跨机汇总看板 | 经 Mesh 或导出文件交给上层 |

## 3. 方案（含差异与推荐）

### 3.1 数据来源选型

| 方案 | 做法 | 优点 | 缺点 |
| --- | --- | --- | --- |
| A 仅 Transcript | 离线解析各客户端会话文件 | 零侵入、历史可回溯 | 格式碎片化，缺召回信息 |
| B 仅审计事件 | 只用 `audit_events` + 链 | 格式统一 | 只有工具粒度，看不到上下文/Token |
| **C 混合（推荐）** | Transcript 作微观主源，审计事件/链作宏观与归属主源，召回缺口用新增审计事件补 | 覆盖最全，历史可回溯 | 要写适配器，工作量最大 |

### 3.2 存储选型

| 方案 | 说明 |
| --- | --- |
| **按需计算 + 游标缓存文件（推荐）** | 不加表；沿用 `token_audit` 的字节游标思路，缓存放 `~/.agent-body/eagle/` |
| 新增 SQLite/PG/DuckDB 表 | 三后端都要改，成本高，需单独批准 |

### 3.3 入口选型

在既有命名空间下扩展，**不新增顶层命令/模块/MCP 工具**：

- CLI：`audit eagle` 子命令族（`session` / `agent` / `trend` / `diagnose` / `export`）。
- Web（只读）：`GET /api/v1/eagle/session`、`/agent`、`/diagnose`（沿用查询参数风格）。
- 代码落在 `src/audit/eagle/`（子目录，不增顶层模块）。
- MCP：不新增第 44 个工具；给 `body_audit_query` 增加 `view=eagle` 参数即可（待确认）。

## 4. 设计

### 4.1 统一会话事件 `EagleEvent`

```text
EagleEvent { ts, agent_id, session_id, client, kind, name, ok,
             elapsed_us, in_bytes, out_bytes, est_tokens, hits, ref_hash }
kind ∈ llm_turn | tool | mcp | hook | a2a | memory_recall | skill_read | checkpoint
```

- 适配器：`agy`（`transcript.jsonl`）、`claude`（`~/.claude/projects/*.jsonl`）先做；cursor/codex/hermes 复用 Phase 84 的 `BridgeClient` 分类，按需补。
- 只保留元数据与内容哈希（`ref_hash`，用于识别"重复读同一内容"），**正文不落盘**，路径与命令经 `SecretRedactor`。

### 4.2 三层视图

1. **微观 `session`**：时间线、每工具耗时/字节/Token Top N、水位曲线、重复与重试片段。
2. **宏观 `agent`**：按 `agent_id` 的日/周趋势、工具组合占比、失败率、成本。
3. **交互边 `edges`**：LLM / MCP / A2A / Hook / Tool 五类边的 `calls / p50·p95 / 失败率 / 字节`。

### 4.3 确定性诊断规则（程序，不靠模型）

| 编号 | 规则 | 阈值（可配置） | 处方 |
| --- | --- | --- | --- |
| R1 | 同一 `ref_hash` 重复读取 | ≥3 次 | 启用/检查 ReadLedger |
| R2 | 同一失败命令连续重试 | ≥3 次 | 提示改变策略，查看失败堆栈 |
| R3 | 水位到达 Emergency | 任一次 | 提前 CHECKPOINT / 拆会话 |
| R4 | `memory_search` 零命中率 | 近 20 次 >60% | 检查查询词、事实键、索引新鲜度 |
| R5 | 单次工具输出过大 | >N KB 且未 distill | 启用 distill / outline |
| R6 | Hook 拦截率异常 | 近窗口突变 | 查看拦截原因分布 |
| R7 | 大量 Skill 被读取但随后未调用相关工具 | 比例阈值 | 精简常驻 Skill（对应 ISSUE 58 的 GEMINI.md 瘦身议题） |

评分：`efficiency`（有效 Token 占比）、`stability`（失败/重试/拦截）、`context_quality`（重复读、零命中、水位）三项 0~100，**公式写进文档且可复算**，每项分数同时给出扣分来源。

### 4.4 补齐召回与组合的采集缺口

- `body_memory_search` 完成后追加一条 `memory_recall` 审计事件：`query_hash`、`hits`、`top_score`，不存查询原文。
- "后续是否被用"：同一会话内，召回结果的 `id` 或事实键是否在后续 `memory_add` / 工具参数里出现，**只作弱信号**，文档里明说。
- Skill/Profile 组合：从 Transcript 的 `SKILL.md` 读取与 `agent_id.profile` 推断，不要求客户端配合。

## 5. 里程碑与验收标准

| 里程碑 | 内容 | 验收 |
| --- | --- | --- |
| 86.1 | `EagleEvent` 模型 + agy / claude 适配器 | 用本机 ≥10 个真实会话解析，事件数与 `token_audit` 的工具数偏差 ≤2%（抽样人工核对） |
| 86.2 | 微观 `session` + 宏观 `agent` + `edges` 聚合 | 对同一会话重复运行结果完全一致；游标增量与全量结果一致 |
| 86.3 | R1~R7 规则与三项评分 | 每条规则有构造的正例/反例单测；真实数据上人工抽查命中样本，误报率写入文档 |
| 86.4 | `memory_recall` 采集 | 单测 + 真实 `body_memory_search` 调用后 `audit agent` 可见 |
| 86.5 | `audit eagle` CLI + Web 只读端点 + `export` | 无 `agent_id` 的历史数据显示为 `legacy`，不报错；不新增顶层命令/模块/MCP 工具 |
| 86.6 | 文档、真实数据验证、全量测试 | `cargo test` 全绿；README/手册/`ISSUE.md` 同步 |

**不新增**：顶层模块、MCP 工具、顶层 CLI 命令、数据库表、外部依赖（新增表或依赖需另行批准）。

## 6. 风险与诚实的局限

| 风险 | 概率 | 缓解 |
| --- | --- | --- |
| Transcript 格式随客户端升级变化，适配器失效 | 高 | 适配器带版本探测，解析不了就降级为"未知事件"并计数，不静默丢弃 |
| 历史数据无 `agent_id`，趋势断层 | 确定 | 归入 `legacy`，从 Phase 85 起才有精确归属 |
| 评分被误读为"Agent 好坏" | 中 | 文档强调是相关性的体检指标，不是能力评测；不做排名 |
| 规则阈值不贴合场景，误报多 | 中 | 阈值可配置；先在真实数据上标定再定默认值 |
| 召回"是否被用"口径弱 | 高 | 只作辅助信号，不进总分 |

## 7. 需要你拍板的点

1. 数据来源：**C 混合（推荐）** / A / B。
2. 存储：**按需计算 + 游标缓存（推荐）** / 新增表（需单独批准）。
3. MCP：**不新增工具，用 `body_audit_query` 加 `view` 参数（推荐）** / 暂不碰 MCP。
4. 首批适配的客户端：**agy + claude（推荐）** / 加 cursor / 全部五个。
5. 评分是否进首版：**进，但只含三项且公式公开（推荐）** / 首版只做诊断规则不打分。

## 8. 交付台账与实测结果（Phase 86）

- **模块**：`src/audit/eagle/{mod.rs, adapters.rs, aggregator.rs, rules.rs, tests.rs}`（未新增顶层模块、MCP 工具、顶层 CLI 命令、数据库表或外部依赖）。
- **已落地**：
  - `EagleEvent` 模型与 `agy`/`claude` Transcript 适配器 + `~/.agent-body/eagle/` 字节游标增量缓存；
  - `audit_chain.jsonl` 与 `audit_events` 融合；`body_memory_search` 接入 `memory_recall` 采集（只记 `query_hash` / `hits` / `top_score`）；
  - `session` / `agent` / `edges`（LLM/MCP/A2A/Hook/Tool）三层聚合 + R1~R7 规则 + 三项公开可复算评分；
  - `audit eagle {session, agent, trend, diagnose, export}` CLI、Web 只读端点 `/api/v1/eagle/{session,agent,diagnose}`、`body_audit_query` `view="eagle"`。
- **实测验证**：
  - `cargo test --lib`：**376 passed, 0 failed**（含 `audit::eagle::tests` 4 项：增量缓存==全量、Claude 解析、三层聚合、R1~R7 正反例）。
  - 本机真实会话实跑：`agy`（56 turns / 54 tools / unknown=0）、`claude`（405 turns / 120 tools / unknown=0）、11 会话 771 事件聚合与 R3/R5 诊断、37KB 事件导出；MCP `body_memory_search` + `body_audit_query(view="eagle")` 实测通过。
- **未做 / 后续**：`cursor`/`codex`/`hermes` Transcript 适配器按需补充；`cargo test` 全量集成测试未在本轮重跑（仅跑了 `--lib`）。
