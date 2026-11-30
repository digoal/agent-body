# Phase 93 — 画像快照基线与劣化告警（Profile Baseline & Degradation Alert）

> 状态：**已交付**
> 承接：Phase 91（处方回灌闭环）+ Phase 92（疗效度量）→ 本 Phase 补上整条链路的**时间维度**

---

## 一、动机（终局推演）

Phase 90~92 完成的是「单点闭环」：

| Phase | 回答的问题 | 时间维度 |
|---|---|---|
| 90 效能画像 | Agent **此刻**烧了什么 | ❌ 只有现在 |
| 91 处方回灌 | 浪费结论怎么回到 Agent 上下文 | ❌ 只有现在 |
| 92 疗效度量 | 处方之后浪费是否真的下降 | ⚠️ 只有「处方前后」两个点 |

但**画像会漂移**：昨天健康的 Agent，今天可能开始重复调用、烧 token、失败率上升。
没有基线，这些劣化**不会触发任何告警**——因为画像本身缺少「与谁比」的参照系。

对照数据库世界：Oracle **AWR / perfinsight** 的核心不是快照本身，而是
**基线（Baseline）**——把「表现良好时的状态」存下来，之后拿当前状态与之对比，
找出显著偏差（degradation）。

所以 Phase 93 做三件事：

1. **Agent 级画像快照**：按固定口径周期落盘，形成时间序列
2. **基线偏差分析**：当前画像 vs 历史快照中位数基线 → 逐指标偏差
3. **劣化告警回灌**：劣化结论与处方一起送回 Agent 上下文（复用 Phase 91 的 rx_cache 通道）

---

## 二、核心设计

### 2.1 口径与快照

| 项 | 取值 | 理由 |
|---|---|---|
| 快照口径窗口 | 固定 `24h` 滚动窗口 | 口径必须一致才可比；多口径基线留待后续 |
| 快照时间桶 | 1 小时（`snapshot_id = sha256(agent｜window｜bucket)`） | 同桶重复采集只更新同一条，天然幂等 |
| 快照账本 | `~/.agent-body/eagle_snapshots.jsonl` | JSONL 同 `audit_chain.jsonl` 惯例，零新增 SQLite 表 |
| 采集触发 | Hook `post_tool` 扫描（60s 节流）+ CLI `--capture` | 会话活跃才有画像；CLI 供人工补采 |
| 作用域 | 同 Agent 独立桶；`all` 为全量聚合口径（与 Agent 桶**严格隔离**） | 与效能画像的 `agent_id` 过滤一致；跨口径混合会产生系统性误报 |

### 2.2 基线构造

- **基线 = 历史快照各指标的**中位数**（不是最优值）**
  挑最好的一份当基线会系统性夸大劣化；中位数更保守、更抗离群。
- 候选范围：同口径窗口 + **同作用域严格匹配** + 回溯窗（7 天）+ 排除当前快照
  （跨作用域混合会系统性误报：某 Agent 大量调用本体 → 全局聚合值抬高，
  而基线取自从不调用本体的 Agent 快照 → 误判「本体依赖度劣化」。故每次采集同源落**两条**快照：
  当前作用域一条 + 全量口径一条。）
- 候选数 < 3 → `insufficient_baseline`，**不下结论**

### 2.3 判定（双闸门）

```
退化判定 = 相对变化率达标  且  绝对变化量达标
```

| 指标 | 方向 | 相对阈值 | 绝对阈值 |
|---|---|---|---|
| 浪费调用占比 `wasted_ratio` | 越低越好 | ≥1.3x（warn）/ ≥2.0x（critical） | ≥0.02 |
| 动作重复率 `repeat_ratio` | 越低越好 | 同上 | ≥0.02 |
| 调用失败率 `failed_ratio` | 越低越好 | 同上 | ≥0.02 |
| 召回零命中率 `zero_hit_rate` | 越低越好 | 同上 | ≥0.05 |
| 单事件 token 成本 `avg_tokens_per_event` | 越低越好 | 同上 | ≥20 tok |
| 本体依赖度 `body_dependence` | 越高越好 | ≤1/1.3（warn）/ ≤1/2.0（critical） | ≥0.02 |

**双闸门是防噪关键**：0.1% → 0.25% 是 2.5x 相对变化，但绝对变化仅 0.0015，
是噪声而非劣化——只过相对闸门必然误报。

总判定：`degraded`（任一指标劣化）→ `improved`（无劣化且有改善）→ `stable`。

### 2.4 诚实性纪律（严守，否则就是自欺）

| # | 纪律 | 理由 |
|---|---|---|
| 1 | **基线取中位数而非最优** | 挑最好的一份会系统性夸大劣化 |
| 2 | **双闸门判定** | 只看相对变化率必然被小基数噪声淹没 |
| 3 | **当前样本不足不下结论** | 事件数 <20 时偏差是噪声，判 `insufficient_data` |
| 4 | **基线样本不足不下结论** | 快照 <3 份时无从判断，判 `insufficient_baseline` |
| 5 | **同口径才可比** | 不同 Agent / 不同窗口长度的快照不参与同一基线 |
| 6 | **滚动窗口基线偏保守** | 基线与当前窗口相互重叠 → 偏差只会**低估**劣化，不会高估 |
| 7 | **只报现象不报因果** | 「相对基线劣化」是观测结论，不是归因结论 |
| 8 | **不下结论即不告警** | 样本不足时 `alerts` 必为空——本体不做噪音源 |

> **基线冷启动（固有成本，明说）**：快照按小时桶积累，需 ≥3 个小时桶才出结论——
> 这是基线对比的固有成本（AWR 同理，默认快照间隔 1 小时）。宁可晚说，也不瞎说。

---

## 三、落地清单

### 后端（Rust）
| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/snapshot.rs` | `ProfileSnapshot` / `MetricDeviation` / `ProfileAlert` / `BaselineReport`；快照账本读写与压缩；中位数基线构造；双闸门偏差判定；告警渲染与指纹；10 个单测 |
| `src/audit/eagle/mod.rs` | 新增 `pub mod snapshot;` 与 re-export |
| `src/audit/eagle/efficiency.rs` | `EfficiencyProfile` 新增 `baseline`（`#[serde(default)]`）；存储路径自动附带基线报告 |
| `src/hooks/remedy_feedback.rs` | `apply_remedy` 编排：采集快照 → 判基线 → 告警与处方合并回灌；`RemedyState` 新增 `last_alert_fingerprint`（告警去重）；`RemedyOutcome` 新增 `baseline_verdict` / `alerts` / `alerts_pushed`；**占位会话直接短路**；**节流时间无条件回写**（修：无浪费会话此前每次工具调用都重新查库） |
| **新建** `tests/eagle_baseline.rs` | 端到端：快照落账 → 基线不足不下结论 → 劣化告警注入 Agent 上下文 → 样本不足不告警 → 占位会话不注入 |

### 三端一等公民
| 面 | 变更 |
|---|---|
| CLI | **新增** `agent-body audit eagle baseline [--agent-id <id>] [--capture] [--json]`：判定 + 理由 + 逐指标偏差 + 告警清单 + 口径声明 |
| MCP | **新增** `body_audit_query(view="baseline")`（工具总数维持 43）；`view="efficiency"` 返回体亦携带 `baseline` |
| Web | Eagle 效能画像面板新增「📉 画像基线与劣化告警」区：判定 KPI + 逐指标偏差表 + 告警卡片 + 口径声明 |

### 文档
| 文件 | 变更 |
|---|---|
| `docs/src_doc/roadmap-phase93.md` | 本文件 |
| `ISSUE.md` / `EVOLUTION_GUIDE.md` / `docs/README.md` | Phase 93 小节与活跃路线图指向 |
| `docs/manual/03-cli-reference.md` | `audit eagle baseline` |
| `docs/manual/04-mcp-integration.md` | `body_audit_query` 的 `view="baseline"` |
| `docs/manual/08-web-dashboard.md` | 画像基线面板与口径声明 |
| `user_feedback.md` | REQ-29 |

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | 快照账本按 `snapshot_id` 幂等（同桶覆盖） | 单测 |
| 2 | 基线不足（<3 份）→ 不下结论、不告警 | 单测 + 集成测试 |
| 3 | 当前样本不足（<20 事件）→ 不下结论、不告警 | 单测 + 集成测试 |
| 4 | 劣化指标产生告警，且带证据与处方 | 单测 + 集成测试 |
| 5 | 相对变化达标但绝对变化不达标 → 不判劣化（防噪） | 单测 |
| 6 | 基线取中位数而非最优 | 单测 |
| 7 | 「越高越好」指标（本体依赖度）下降判劣化 | 单测 |
| 8 | 候选作用域：同 Agent / 跨 Agent（all）两种 | 单测 |
| 9 | 劣化告警进入 Agent 下一轮上下文（rx_cache → PreInvocation） | 集成测试 + 实机 |
| 10 | 占位会话不开处方、不注告警 | 集成测试 |
| 11 | CLI `audit eagle baseline` 输出判定/偏差/告警 | 实机 |
| 12 | MCP `view="baseline"` / Web 面板可见基线报告 | 实机 + e2e |
| 13 | 零新增 SQLite 表（28）/ Cargo 依赖 / MCP 顶层工具（43） | `evolution_manifest.py --check` |
| 14 | 全量测试无回归；生产文件 ≤1000 行；零 panic | `cargo test --workspace` + `make quality-gate` |

---

## 五、实机验证结论

- **自动采集已生效**：真实会话的 Hook `post_tool` 扫描自动把 Agent 级画像写入
  `~/.agent-body/eagle_snapshots.jsonl`（小时桶幂等，无需人工干预）
- **劣化判定与回灌闭环打通**（真实 Agent `agt-550c3f2f501ad150`）：
  - 基线（3 份健康历史快照中位数）vs 当前 24h 画像 → 判定 `degraded`
  - 劣化指标：动作重复率 27.0%（基线 0）、浪费调用占比 27.0%（基线 0）
  - 告警文本经 `rx_cache` 通道由 `PreInvocation` 注入 Agent 上下文，实测返回：
    `📉 [画像劣化·critical] 动作重复率 当前 27.0%（基线 0，无相对倍数）`
- **三端一致**：CLI `audit eagle baseline`、MCP `body_audit_query(view="baseline")`、
  Web `/api/v1/eagle/efficiency` 均返回同一份基线报告（判定 `degraded` / 2 条告警）
- Playwright E2E 第 11 步新增画像基线区块断言（基线判定 / 基线候选快照 / 口径声明），全绿

---

## 六、Phase 94 预留

1. **多口径基线**——当前固定 24h 口径；7d/30d 口径的基线与偏差对比留待后续
2. **per-agent 粒度守卫开关**——`token_guard` / `read_ledger` / `distill` / `outline` 仍是全局粒度
3. **对照组设计（shadow A/B）**——要回答「本体到底贡献了多少降幅」，需把「处方的作用」与「Agent 自身调整」分开
4. **基线跨 Agent 迁移**——新 Agent 可否继承同类 Agent 的基线（冷启动问题）
