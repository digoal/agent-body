# Track 3（跨会话场景）`uncached` 口径 GAP 剖析与 `R7-T5` 假设清单

> **事实声明**：本文所有实测指标均严格取自 [`v1.2.0-ga-summary.json`](v1.2.0-ga-summary.json) 与当前源码默认参数。文中提出的 `H1–H3` 均标记为 **`R7-T5` 待实测假设（未宣称已达标）**；在未取得新一批配对 A/B 实证前，本轮**不修改**任何 Rust 检索默认预算，不预先填报任何未经实测的降本百分比。

---

## 1. 基线实测事实与 GAP 定义（来自 `v1.2.0` GA 归档）

在 [`tests/real_tasks/track3_cross_session.json`](../../tests/real_tasks/track3_cross_session.json)（`cs-01`~`cs-04` 4 题跨会话接力、`agy` 客户端、`repeat=3`、`paired_runs=48`）与 [`tests/real_tasks/tasks.json`](../../tests/real_tasks/tasks.json)（Track 1 10 题冷启动、`gemini-4-hydrogen-medium`、`paired_runs=20`）下，双口径对照如下：

| 轨道 / 口径 | Control 中位值 | Treatment 中位值 | 中位变化（均值 / 总量变化） | 目标 / 门限 | 当前状态 |
| --- | --- | --- | --- | --- | --- |
| **Track 3 · `cache_inclusive`** | `131,563.0` | `69,364.5` | **`-47.28%`**（总量 `3,201,539 -> 1,963,593`） | `<= -30.0%` | **PASS** |
| **Track 3 · `uncached`（pooled）** | `30,775.5` | `24,840.0` | **`-19.29%`**（均值 `30,003.29 -> 22,788.58`，`-24.05%`；总量 `720,079 -> 546,926`） | `<= -30.0%` | **FAIL（GAP = 10.71 个百分点）** |
| **Track 3 · `uncached`（分模型中位）** | — | — | Claude **`-27.36%`** · Gemini **`-26.36%`** | `<= -30.0%` | **接近但未破线（GAP = 2.64 / 3.64 个百分点）** |
| **Track 3 · 交互轮次 & 延迟** | `6.0` turns / `30,543.5ms` | `4.0` turns / `23,689.0ms` | 轮次 **`-33.33%`** · 延迟 **`-22.44%`**（P95 `38,224 -> 35,051ms`） | 成功率 `24/24`，越权泄漏 `0` | **PASS** |
| **Track 1 · 冷启动（对照非目标）** | `uncached 36,408.5` / `cache_inc 124,976.5` | `uncached 36,813.5` / `cache_inc 132,375.5` | `uncached +1.11%` / `cache_inclusive +5.92%` | 开销门限 `<= +5.0%` | 仅适合跨轮场景，单次冷启动不省 Token |

**核心矛盾**：为什么同一批 48 次跨会话配对运行中，`cache_inclusive` 暴降 `-47.28%`、交互轮次减少 `-33.33%`，但 `uncached` 分模型仅在 `-26.36%~-27.36%`（pooled 中位 `-19.29%`），距离 `-30.0%` 门限仍差 **2.64–10.71 个百分点**？

---

## 2. 第一性原理拆解：源码中的默认注入预算账本

`uncached` Token 由以下四块不可缓存载荷构成：

$$\text{Tokens}_{\text{uncached}} = \text{Prompt}_{\text{sys+tools}} + \text{User/Task} + \sum_{t=1}^{T} \text{ToolResult}_t + \sum_{t=1}^{T} \text{ModelOutput}_t$$

核查当前源码（`b7ed46d`）实际生效的 MCP 工具暴露与默认召回预算参数：

| 组件 / 工具 | 源码位置 | 当前默认配置 | 对 `uncached` 的机制影响 |
| --- | --- | --- | --- |
| **`McpToolProfile::Core`** | [`src/api/mcp_schemas.rs`](../../src/api/mcp_schemas.rs#L5-L52) | 默认暴露 `10` 个工具（`CORE_TOOL_NAMES`），`body_state` 收敛为 `6` 动作（`CORE_BODY_STATE_ACTIONS`） | 已削减 ~78% 全量 Schema 体积，但 `10` 工具 Schema 仍占每轮静态/冷前缀开销 |
| **`body_brief`** | [`src/api/mcp_tools/core_handlers.rs`](../../src/api/mcp_tools/core_handlers.rs#L31) | `budget_tokens = 1500` | 开工全量上下文简报，若与交接胶囊并行调用会直接计入首轮未缓存载荷 |
| **`body_fact_query`** | [`src/api/mcp_tools/infra_handlers.rs`](../../src/api/mcp_tools/infra_handlers.rs#L162-L165) | `budget_tokens = 1500` | 图谱 / 宿主机事实查询预算上限 `1500` tokens |
| **`body_asset_search`** | [`src/api/mcp_tools/core_handlers.rs`](../../src/api/mcp_tools/core_handlers.rs#L105-L109) | `limit = 10`, `budget_tokens = 1200` | 资产检索默认返回最多 10 条、上限 `1200` tokens |
| **`body_memory_search`** | [`src/api/mcp_tools/core_handlers.rs`](../../src/api/mcp_tools/core_handlers.rs#L442-L443) | `limit = 10`, `budget_tokens = 1200` | 记忆混合检索默认 `limit=10`、`1200` tokens |
| **`handoff_save` / `handoff_resume`** | [`src/body/continuity.rs`](../../src/body/continuity.rs#L191)、[`src/api/mcp_tools/body_handlers.rs`](../../src/api/mcp_tools/body_handlers.rs#L355-L374) | `token_budget = 300`（硬钳位 `80..=300`） | 跨大脑接力胶囊自身极其紧凑（`<= 300` tokens） |

由表可见：接力胶囊本身只有 `<= 300` tokens，但其余 `4` 个核心召回工具的单次默认预算仍停留在 `1200–1500` tokens。如果一个跨会话任务在首轮同时拉取了 `handoff_resume`（300）+ `body_brief`（1500）+ `body_memory_search`（1200），单次工具返回即可注入高达 ~`3,000` tokens 的未缓存文本，从而把“省下的 2 轮探索成本（`6 -> 4` 轮）”部分抵消回 `uncached` 账本里。

---

## 3. `R7-T5` 待实测优化假设（尚未修改代码，待外部 Canary 与复跑验证）

> **边界约束**：以下 3 条均为**待实测假设**，**不代表已实现或已达标**；在取得外部 Canary 反馈与 [`scripts/real_task_eval.py`](../../scripts/real_task_eval.py) 新一轮 `n >= 48` 配对实测前，不盲目调小默认参数以免伤及召回质量。

### 假设 H1（待实测）：消除首轮“胶囊 + 简报”双召回重叠
- **观察**：跨会话交接场景已有针对性的 `handoff_resume` 胶囊（`<= 300` tokens，含 `goal_summary`、`active_files`、`verified_facts`、`next_step_hint`）。若模型或编排提示在首轮仍习惯性再打一次 `body_brief(1500)`，会产生大量重复上下文注入。
- **验证方案**：在 `R7-T5` 对比组中测试“存在有效 checkpoint 时优先仅调用 `handoff_resume`，仅在信息不足时按需补查 `body_memory_search`”，观测 `uncached` 降幅与 `24/24` 成功率是否保持不变。

### 假设 H2（待实测）：针对 `Track 3` 探索 `budget_tokens` 与 `limit` 的甜点区
- **观察**：`body_brief`（1500）、`body_memory_search`（1200 / limit=10）、`body_asset_search`（1200 / limit=10）面向通用排障设置，在已知边界的跨会话任务中可能引入尾部低置信噪声。
- **验证方案**：保持源码默认兼容，在 `R7-T5` 实验中以显式参数对比 `budget_tokens ∈ {600, 800, 1200}` 与 `limit ∈ {5, 10}`，记录 `uncached` 降幅是否能稳定突破 `-30%` 且 `decoy_leaks` 维持 `0`。

### 假设 H3（待实测）：承认“缓存放大效应与未缓存物理下限”的理论边界
- **观察**：在 `repeat=3` 场景下，交互轮次从 `6.0` 降到 `4.0`（`-33.33%`）时，每省去一轮即可少重读一整前缀的历史上下文，因此 `cache_inclusive` 放大到 `-47.28%`；而 `uncached` 口径中包含了完成任务**必不可少的源码 Diff、测试输出与推理生成**（物理下限部分）。
- **判据与转轨承诺**：依 [`CANARY-30D.md`](CANARY-30D.md) 第 5 节，如果合并 H1 + H2 实测后 `uncached` 仍无法稳定低于 `-30%` 而只在 `cache_inclusive` 成立，项目将**拒绝刷榜式调参**，直接在 `README` 与发版说明中将省钱收益明确锁定为“跨会话缓存友好型（`cache_inclusive`）+ 轮次削减（`-33%`）”，不再笼统宣称全口径 `uncached -30%`。
