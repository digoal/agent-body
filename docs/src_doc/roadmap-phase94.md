# Phase 94 — 处方归因分析（DiD · 净贡献）

> 状态：**已交付**
> 承接：Phase 91（处方回灌）+ Phase 92（疗效度量）+ Phase 93（画像基线）→ 本 Phase 补上**因果**一环

---

## 一、动机（终局推演）

Phase 92 的诚实性纪律第 5 条原文写着：

> **无对照组**——前后对比不是 A/B，无随机化、无对照组，结论只在同会话同动作内成立。

这条纪律是诚实的，但也留下了整个闭环最关键的一个洞：

```text
Phase 92 能回答：处方推送后，同一会话同一动作形态的浪费率下降了吗？   ✓ 能
Phase 92 回答不了：那个下降，是「处方」带来的，还是 Agent 自己调整 /
                  会话自然漂移带来的？                                    ✗ 不能
```

于是「本体到底帮 Agent 省了多少」这个问题，一直只有**相关性**，没有**归因**。
而这恰恰是本项目对外最需要回答的问题——如果降幅其实是 Agent 自己调整出来的，
那本体就只是「搭便车」；如果不区分清楚，本体的价值永远说不清。

对照现实：药物疗效要设安慰剂组，AB 测试要设对照组，绩效改革要看对照组不改革的人。
**没有对照组的「有效」，只是看起来有效。**

所以 Phase 94 做一件事：**给处方补上对照组**，用**观察性双重差分（DiD）**做归因。

---

## 二、核心设计

### 2.1 DiD 模型（Difference-in-Differences，双重差分）

```text
                  before 窗          after 窗
  处理组 T        命中率 t0     →     命中率 t1      （被处方针对的动作形态）
  对照组 C        命中率 c0     →     命中率 c1      （同期同会话、未被任何处方针对的同口径形态）

  DiD = (t1 - t0) - (c1 - c0)
```

DiD 为负 → 处理组降得比对照组多 → 那多出来的部分才是**与处方相关的净降幅**。

### 2.2 对照组构造规则（可比性是前提）

| 规则 | 做法 | 理由 |
|---|---|---|
| 同窗同期 | 处理组与对照组都用 `[T-300s, T]` / `[T+1s, T+301s]` | 窗口不等长则「有效」是假象 |
| 同会话 | 只在处方所属会话内找对照 | 跨会话的负载、任务类型都不同 |
| 同口径 | 处理组与对照组用**同一套指纹级统计函数**重算 | 口径不一致的对比没有意义 |
| 同类别优先 | 先找同 `category` 的其它动作；找不到再退到同作用域异类别（并在报告中标注口径较弱） | 同类别形态的命中结构最接近 |
| **对照组必须自己会「犯」** | 对照组 before 窗命中数 ≥1，否则剔除 | 零命中的形态提供不了反事实信号 |
| 样本门槛 | 对照组 before/after 各需 ≥5 次调用 | 小样本比率不可靠 |
| **排除污染** | 同窗内被其它处方针对过的形态不得充当对照组 | 被同时处方的形态不能自证清白 |
| 聚合形态不归因 | `large_output` 无单一指纹 → 判 `insufficient_control` | 没有同口径对照就不硬做 |

### 2.3 判定阈值

| 判定 | 条件 | 含义 |
|---|---|---|
| `attributed` | `DiD ≤ -10pp` **且** 处理组自身在下降 | 降幅超出对照漂移，可归因于处方 |
| `not_attributed` | `-10pp < DiD < +10pp` | 观察到的变化与对照漂移无法区分 |
| `contradicted` | `DiD ≥ +10pp` | 对照组降得更多，处方未带来净改善 |
| `insufficient_control` | 无合格对照 | 不拿自己当对照，不下结论 |
| `insufficient_data` | 处理组样本不足 | 沿用 Phase 92 门槛（before ≥3 / after ≥5） |
| `pending` | after 窗未走满 | 等窗口走满再说 |

汇总口径：`净贡献率 = attributed / (attributed + not_attributed + contradicted)`，
并给出可判定样本的平均净差 `avg_did`。

### 2.4 诚实性纪律（严守，否则就是自欺）

| # | 纪律 | 理由 |
|---|---|---|
| 1 | **无随机化 → 只说「与处方相关的净降幅」** | 观察性准实验不是随机 A/B，不能声称因果证明 |
| 2 | **设计偏向低估** | 对照组若同期也在改善，净差会被抵消；宁可判 `not_attributed`，也不虚报贡献 |
| 3 | **对照必须自己会「犯」** | 零命中的对照组没有反事实能力，用它等于拿自己当对照 |
| 4 | **排除污染** | 同窗内被其它处方针对过的形态一律剔除 |
| 5 | **同口径重算** | 处理组与对照组走同一套统计函数，不复用不同口径的数字 |
| 6 | **无对照即不下结论** | 会话只有单一动作形态时判 `insufficient_control` |
| 7 | **样本门槛不下结论** | 处理组沿用 Phase 92 门槛，对照组各窗 ≥5 次调用 |
| 8 | **聚合形态不做归因** | `large_output` 无同口径对照，明确拒绝而非硬凑 |

> **为什么宁可低估**：一个只会说「有效」的本体是自欺；一个会说「这次说不清」的本体才可信。
> 归因率长期偏低，往往说明会话里**缺少可作对照的异质动作**——那才是真正该优化的点。

---

## 三、落地清单

### 后端（Rust）
| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/attribution.rs` | `AttributionResult` / `AttributionSummary`；`attribute_effect_refs` / `attribute_effect` / `compute_attributions` / `attribute_from_storage` / `summarize_attributions` / `sort_attributions`；指纹级统计（与 Phase 92 同口径）；对照组挑选（同类别优先 + 样本量 + 指纹名定序）；双差分判定；11 个单测 |
| `src/audit/eagle/mod.rs` | 新增 `pub mod attribution;` 与 re-export |
| `src/audit/eagle/effect.rs` | `event_ts` 提升为 `pub(crate)` 供归因复用；新增 `load_measured_effects`（只读测量）与 `persist_effects`（写回账本） |
| `src/audit/eagle/efficiency.rs` | `EfficiencyProfile` 新增 `attributions` / `attribution_summary`（`#[serde(default)]`），存储路径自动附带归因结论 |
| **新建** `tests/eagle_attribution.rs` | 端到端：处方降幅超对照 → 可归因；同步下降 → 不可归因；无对照 → 不下结论；画像携带归因结论 |

### 三端一等公民
| 面 | 变更 |
|---|---|
| CLI | **新增** `agent-body audit eagle attribution [--conv-id <id>] [--json]`：净贡献率 KPI + 逐条处理组/对照组/净差 + 口径声明 |
| MCP | **新增** `body_audit_query(view="attribution")`（工具总数维持 43）；`view="efficiency"` 返回体亦携带 `attributions` |
| Web | Eagle 效能画像面板新增「🧭 处方归因（Phase 94：DiD 净贡献）」区：净贡献率 KPI + 处理组/对照组/净差表 + 口径声明 |

### 文档
| 文件 | 变更 |
|---|---|
| `docs/src_doc/roadmap-phase94.md` | 本文件 |
| `ISSUE.md` / `EVOLUTION_GUIDE.md` / `docs/README.md` | Phase 94 小节与活跃路线图指向 |
| `docs/manual/03-cli-reference.md` | `audit eagle attribution` |
| `docs/manual/04-mcp-integration.md` | `body_audit_query` 的 `view="attribution"` |
| `docs/manual/08-web-dashboard.md` | 处方归因面板与口径声明 |
| `user_feedback.md` | REQ-30 |

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | 处理组降、对照组平 → 判 `attributed`，净差为负且超阈值 | 单测 + 集成测试 |
| 2 | 处理组与对照组同步降 → 判 `not_attributed` | 单测 + 集成测试 |
| 3 | 对照组降得更多 → 判 `contradicted` | 单测 |
| 4 | 会话只有单一动作形态 → `insufficient_control`（不拿自己当对照） | 单测 + 集成测试 |
| 5 | 对照组 before 窗零命中 → 剔除该候选 | 单测 |
| 6 | 同窗内其它处方针对过的形态 → 不得充当对照组 | 单测 |
| 7 | `large_output` 聚合形态 → 不归因 | 单测 |
| 8 | after 窗未走满 → `pending` | 单测 |
| 9 | 处理组样本不足 → `insufficient_data` | 单测 + 集成测试 |
| 10 | 汇总口径：净贡献率与平均净差可复算 | 单测 |
| 11 | CLI `audit eagle attribution` 输出净贡献率与逐条归因 | 实机 |
| 12 | MCP `view="attribution"` / Web 面板可见归因结论 | 实机 + e2e |
| 13 | 零新增 SQLite 表（28）/ Cargo 依赖 / MCP 顶层工具（43） | `evolution_manifest.py --check` |
| 14 | 全量测试无回归；生产文件 ≤1000 行；零 panic | `cargo test --workspace` + `make quality-gate` |

---

## 五、实机验证结论

- **CLI 实测**（真实库 + 真实二进制）：处理组 `83.3%(5/6) → 0.0%(0/6)`、
  对照组 `83.3%(5/6) → 83.3%(5/6)`、净差 `-83.3pp` → 判定 `attributed`；
  同一条陈旧处方因 before 窗无样本被判 `insufficient_data`（不下结论）
- **MCP 实测**：`body_audit_query(view="attribution")` 返回同一份结论
  （`attributed=1 / attribution_rate=100.0 / avg_did=-0.83`）
- **Web 实测**：`/api/v1/eagle/efficiency` 携带 `attributions` + `attribution_summary`；
  Playwright 真浏览器截图确认「🧭 处方归因」区块渲染完整（净贡献率 KPI、处理组/对照组/净差表、
  口径声明），0 Console Error
- **Playwright E2E 第 11 步**新增归因区块断言（处方归因 / 净贡献率 / DiD 口径 / 可归因判定），11/11 全绿
- 验证产物（24 条合成事件、1 条合成疗效记录、临时服务）已全部清理

---

## 六、Phase 95 预留

1. **多口径基线**——当前固定 24h 口径；7d/30d 口径的基线与偏差对比留待后续
2. **per-agent 粒度守卫开关**——`token_guard` / `read_ledger` / `distill` / `outline` 仍是全局粒度
3. **随机化对照组**——当前 DiD 为观察性准实验；若要在生产中做严格 A/B，
   需引入「延迟回灌」队列（随机决定延迟 0/24h），代价是延迟组会短期失去处方收益
4. **基线跨 Agent 迁移**——新 Agent 可否继承同类 Agent 的基线（冷启动问题）
5. **归因结果的长期趋势**——单点归因易受噪声影响，需按 Agent 聚合出「本体净贡献」时间序列
