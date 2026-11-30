# Phase 95 — 本体净贡献趋势（长期归因聚合 · 时间序列）

> 状态：**已交付**
> 承接：Phase 91（处方回灌）→ Phase 92（疗效度量）→ Phase 93（画像基线）→ Phase 94（DiD 归因）→ 本 Phase 补上**时间维度**

---

## 一、动机（终局推演）

Phase 94 交付了观察性双重差分（DiD）归因：**单条处方**的降幅能否与「会话自身漂移」区分开。闭环至此仍缺最后一环——时间维度。

```text
Phase 92 能回答：某条处方推完后，同一形态的浪费率降了吗？   ✓
Phase 94 能回答：那次降幅是处方的功劳，还是会话自己漂移？   ✓
Phase 95 要回答：过去 N 天，本体累计替 Agent 省了多少？    ← 就是它
```

一个只会说「有效」的本体是自欺；一个说不清「到底省了多少」的本体是没法被信任的。
Phase 95 把「本体帮 Agent 省了多少」从一句口号变成**带口径、带纪律、可复算的数字**。

### 1.1 五个候选方向的拍板

Phase 94 预留了 5 个方向，本 Phase 拍板选 **⑤ 归因结果的长期趋势聚合**：

| 候选 | 拍板 | 理由 |
|---|---|---|
| ① 多口径基线（7d/30d） | 不做 | 是 Phase 93 的口径校准，锦上添花，不产生新价值；长窗口基线更易被季节性污染 |
| ② per-agent 粒度守卫开关 | 不做 | 要改运行时守卫行为（`token_guard`/`read_ledger`/`distill`/`outline`），对在跑的 Agent 有真实风险，与「证明本体价值」弱相关 |
| ③ 随机化对照组（延迟回灌队列） | 不做 | 严谨但代价实打实：延迟组短期失去处方收益；生产上难以向用户解释「故意让你变差」 |
| ④ 基线跨 Agent 迁移 | 不做 | 冷启动窄场景，收益有限 |
| **⑤ 归因结果的长期趋势聚合** | **✅ 本 Phase** | 直接产出项目对外唯一能讲的头条数字；纯只读观测，零风险；复用 Phase 91–94 全部既有数据，零新增 SQLite 表 / Cargo 依赖 / MCP 工具 |

---

## 二、核心设计

### 2.1 口径推导（唯一一处公式，三端共用）

Phase 94 的 DiD：`did = (t1 − t0) − (c1 − c0)`，其中 `t0/t1` 为处理组 before/after 命中率，`c0/c1` 为对照组 before/after 命中率。

**反事实**：若无处方，after 窗处理组命中率应为「自然漂移后」的值 `t_cf = t0 + (c1 − c0) = t1 − did`。

**相对反事实少发生的浪费次数**：

```text
A = treatment_after_calls × (t_cf − t1) = −treatment_after_calls × did
```

**计入规则**（严格沿用 Phase 94 的 verdict，不二次判定）：

| Phase 94 verdict | 计入方式 `contribution_role` | `net_avoided_calls` | 汇总去向 |
|---|---|---|---|
| `attributed`（`did ≤ −10pp`） | `credited` | `A > 0` | 累计**避免** |
| `contradicted`（`did ≥ +10pp`） | `debited` | `A < 0` | 累计**反向超额**（负贡献，不进「避免」） |
| `not_attributed`（`\|did\| < 10pp`） | `excluded` | 0 | 不计入（无法与漂移区分） |
| `insufficient_control` / `insufficient_data` / `pending` | `excluded` | 0 | 不下结论，只计数披露 |

**汇总恒等式**：`累计净额 = 累计避免 − 累计反向超额`；`归因率 = attributed / 可判定`（分母与 Phase 94 完全一致，不可 cherry-pick）。

### 2.2 token 估算（估算，不是账单）

沿用 Phase 90 浪费点 Top-N 的同源口径：

```text
est_tokens_per_call = floor( Σ est_tokens(ev) / calls )      // ev ∈ 处理组指纹 × after 观测窗
    其中 est_tokens(ev) = before_after_delta.est_tokens
                        ?? floor(before_after_delta.out_bytes / 4)
净避免 token = round( A × est_tokens_per_call )
```

无 `est_tokens` 也无 `out_bytes` → `est_tokens_per_call = 0` → token 字段报 **`None`（不可估）**，绝不报 0（否则会被误读成「没省到」）。
部分记录无计量时，累计 token 是**不完整和**——未计入的条数由 `token_unmeasured` 显式披露，不藏在平均值里。

token 统计与 Phase 94 的 DiD 统计**共用同一套事件过滤实现**（`attribution::scoped_events`），保证「处理组/对照组」与「token 口径」不会各说各话。

### 2.3 日桶口径：UTC

仓库既有惯例即 UTC（审计事件 `created_at` 为 UTC RFC3339；疗效账本 `pushed_at` 为 `DateTime<Utc>`；Phase 86 `TrendBucket.date` 亦取 UTC 日期），故日桶以 **UTC 00:00** 为界，并在纪律与 `basis_note` 中显式声明「本地 UTC+8 时，本地 08:00 前的处方落在前一个 UTC 日」。

### 2.4 趋势方向

```
按可判定处方（时间升序）对半切分，奇数时多出的 1 条归前半段
rate = Σ net_avoided_calls / Σ decidable
任一侧 decidable < 2  → "insufficient_data"
delta = rate_后 − rate_前
delta ≥ +0.5 次/处方 → "improving"    delta ≤ −0.5 → "weakening"    其余 → "flat"
```

日级方向用「本桶 vs 上一桶」，两侧门槛同上 → 单日多数落在「样本不足」，**头条趋势看窗口级**。

### 2.5 诚实性纪律（10 条，三端复用同一份 `discipline_notes()`）

1. 累计避免次数是各处方 300s 观测窗内估计之和，同会话相邻窗可能重复计量（逐条打 `overlapping_window` 标记）。
2. 净避免次数由 DiD 净差反推（`A = −after 基数 × 净差`），是估计值，不是实测浪费计数。
3. DiD 无随机化，是观察性准实验，设计偏向**低估**归因：对照组同期若也在改善，净差会被抵消。
4. 反向归因（contradicted）按负贡献计入净额，既不丢弃也不计入「避免」。
5. 无对照 / 样本不足 / after 窗未走满者一律不下结论，只计数披露。
6. 避免 token 是「单次调用平均 token 成本 × 避免次数」的估算；无计量时报「不可估」，不报 0；部分记录无计量时累计值是不完整和，未计入条数会被披露。
7. 日桶以 UTC 00:00 为界，与宿主本地时区可能跨日错位。
8. 累计净贡献是「相对同期对照形态」的净增量，不等于「总浪费归零」，也不等于 Agent 整体效率提升。
9. 触发扫描上限时结果是部分聚合而非全量，显式给出被截断的处方数与会话数。
10. 本 Phase 为只读观测，数字随新增处方滚动变化，不是不可变审计结论。

### 2.6 规模上限（超限显式披露，绝不静默截断）

| 上限 | 值 | 行为 |
|---|---|---|
| `MAX_WINDOW_DAYS` | 90 | `--days` / MCP `days` / Web `days` 统一 clamp |
| `MAX_EFFECTS_SCANNED` | 5000 | 按 `pushed_ts` 倒序取最近 N 条，`truncated=true` + 精确条数 |
| `MAX_SESSIONS_SCANNED` | 500 | 超出即停，`truncated_sessions` 披露 |
| `MAX_RECORDS` | 500 | 仅截断 `records` 明细，**聚合值基于全量** |

每个会话只查一次审计事件（按 `conv_id` 分组后批量加载），同一份事件同时供 DiD 归因与 token 成本估算复用。

---

## 三、落地清单

### 后端（Rust）

| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/contribution.rs` | 数据模型（`ContributionRecord` / `DailyContribution` / `AgentContribution` / `ContributionSummary` / `ContributionReport`）+ 纯函数（`day_key` / `estimate_record` / `bucket_by_day` / `aggregate_by_agent` / `summarize` / `classify_trend` / `mark_overlaps` / `discipline_notes` / `build_report`）+ 存储入口（`build_report_from_storage` / `build_report_from_effects`）+ 16 个单测 |
| `src/audit/eagle/attribution.rs` | 抽出 `pub(crate) fn scoped_events(...)` 作为 Phase 94/95 共用的**唯一**事件过滤实现；新增 `pub(crate) fn fingerprint_token_stats(...)` 与 `event_est_tokens(...)` |
| `src/audit/eagle/mod.rs` | `pub mod contribution;` + 导出报告类型（模块数 27 不变） |
| `src/cli_args.rs` | `EagleCommands::Contribution { agent_id, days, json }`（嵌套枚举 → 顶层命令数 31 不变） |
| `src/cli_handlers/governance/audit.rs` | `Contribution` arm：KPI 头行 + 日度表 + Agent 表 + 口径行 + 10 条纪律；`--json` 直出 `ContributionReport` |
| `src/api/mcp_schemas_ops.rs` | `body_audit_query` 的 `view` enum 追加 `"contribution"`（MCP 工具总数仍 43）；`days` 补口径说明 |
| `src/api/mcp_tools/body_handlers.rs` | 新增 `view=="contribution"` 分支，返回同一 `ContributionReport` |
| `src/web/server.rs` | 路由新增 `GET /api/v1/eagle/contribution`；`handle_eagle_endpoint` 内加 `kind=="contribution"` 分支（不新增 handler 函数） |

### 三端一等公民

| 端 | 入口 | 产物 |
|---|---|---|
| CLI | `agent-body audit eagle contribution --days 7 [--json]` | 表格（累计净额 / 日度曲线 / Agent 维度 / 纪律清单）或 JSON |
| MCP | `body_audit_query(view="contribution", days=7)` | `ContributionReport` JSON |
| Web | `GET /api/v1/eagle/contribution?days=7` + Eagle 效能画像面板 | 「📈 本体净贡献趋势」区块 |

三端共用**同一份** `ContributionReport` 结构与同一套聚合纯函数，杜绝口径漂移。

### 前端

| 文件 | 变更 |
|---|---|
| `src/web/assets/js/04_demo_bench_audit.js` | `loadEagleEfficiency()` 并行拉取贡献报告；新增 `contributionPanel`（KPI 行 + 日度表 + Agent 表 + 纪律折叠区） |
| `src/web/assets/index.html` | Eagle 卡片工具条加 `#eagle-days`（天数输入 1~90） |
| `src/web/assets/style.css` | `.contrib-bar`（日度量级条，纯 CSS，无图表库） |

### 文档

| 文件 | 变更 |
|---|---|
| `docs/src_doc/roadmap-phase95.md` | 本文件 |
| `ISSUE.md` | 问题 61 下追加 `Phase 95` 小节 |
| `EVOLUTION_GUIDE.md` | MANIFEST 锚点 `verified_tests` 更新；§4.3 测试套件数；集成矩阵 += `tests/eagle_contribution.rs`；活跃路线图指向 phase95 |
| `docs/README.md` | 活跃路线图指向 phase95 |
| `docs/manual/03-cli-reference.md` | `audit eagle contribution` + MCP view 列表 |
| `docs/manual/04-mcp-integration.md` | `body_audit_query(view="contribution")` |
| `docs/manual/08-web-dashboard.md` | Phase 95 段（端点 / 字段表 / 面板 / CLI / MCP） |
| `docs/src_doc/development.md` | tests 目录树 += `eagle_contribution.rs` |
| `user_feedback.md` | `REQ-31` |
| `README.md` / 发行说明 / `why-agent-needs-agent-body.md` | 测试数 605 → 632 |

### 测试

| 文件 | 变更 |
|---|---|
| `src/audit/eagle/contribution.rs` (`mod tests`) | 16 个单测：避免次数推导 / 代数等价式 / 反向计负 / 排除规则 / token 不可估 / UTC 日键 / 分桶 / Agent 占比 / 净额恒等式 / 趋势四态 / epsilon 阈值 / 重叠标记 / 纪律条数 / 截断披露 / token 未计量条数披露 |
| **新建** `tests/eagle_contribution.rs` | 11 个集成测：跨 UTC 日分桶 / 避免次数实测值 / 反向计负 / 无对照不下结论 / 空账本空报告 / 趋势方向 / Agent 聚合与过滤 / token 不可估 / 窗口过滤 / JSON 键稳定性 / 账本入口 |
| `scripts/verify_webui_e2e.py` | 第 12 步「本体净贡献趋势」：注入跨 2 个 UTC 日、4 个会话、3 个 Agent 的处方场景 → 断言 KPI / 日度表 / Agent 维度 / 纪律清单，且日度桶 ≥ 2；步数 11 → 12 |

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | 新模块存在且生产切片 ≤1000 行 | `make lint-hygiene` |
| 2 | 净避免次数可复算：`A = after_基数 × (−DiD)`，等价式 `A = after_基数 ×(t0+对照变化) − after_命中` 成立 | 单测 `algebraic_identity_matches_counterfactual` |
| 3 | 反向归因计入**负**贡献，绝不混入「避免」 | 单测 + 集成测 |
| 4 | 无对照 / 样本不足 / after 窗未走满 → 不下结论，只计数披露 | 单测 `excluded_verdicts_contribute_nothing` |
| 5 | 日桶以 UTC 00:00 为界，跨 UTC 日正确分桶 | 单测 `day_key_is_utc` + 集成测 |
| 6 | 趋势方向四态可判定 | 单测 `classify_trend_four_verdicts` |
| 7 | token 无计量时报「不可估」（`None`），绝不报 0 | 单测 + 集成测 |
| 8 | 汇总恒等式 `净额 = 避免 − 反向超额` 成立 | 单测 `summary_net_equals_gross_minus_excess` |
| 9 | 观测窗重叠逐条打标并在汇总披露 | 单测 `mark_overlaps_flags_same_session_same_fingerprint` |
| 10 | 触发扫描上限时显式披露截断条数 | 单测 `report_discloses_truncation_and_stable_keys` |
| 11 | 三端口径同源：CLI `--json` == MCP 返回 == Web 响应 | 实机三端比对 |
| 12 | CLI `audit eagle contribution` 表格 + `--json` 双模式可跑 | 手工执行 |
| 13 | MCP `body_audit_query(view="contribution")` 可用，工具总数仍 43 | schema + handler + manifest |
| 14 | Web 面板渲染 KPI + 日度表 + Agent 表 + 纪律清单，0 Console/JS/HTTP 错误 | Playwright E2E 第 12 步 |
| 15 | 零新增 SQLite 表（28）/ Cargo 依赖 / MCP 工具（43）/ 顶层 CLI 命令（31）/ 模块（27） | `evolution_manifest.py --check` 0 drift |
| 16 | 全量测试无回归，生产文件均 ≤1000 行 | `cargo test --workspace` + `make quality-gate` |

---

## 五、实机验证结论

隔离环境（临时 DB + 临时疗效账本）+ 真实二进制，场景为**跨 2 个 UTC 日、4 个会话、3 个 Agent** 的合成处方
（前 2 条处理组不降/对照组大幅下降 → 反向归因；后 2 条处理组不再重复/对照组持平 → 可归因；另含 1 条当天处方）：

- **CLI 实测**：`处方 5 | 可判定 5 | 可归因 3 | 不可归因 0 | 反向 2 | 归因率 60.0%`；
  累计**避免 15.0 次** · **反向超额 10.0 次** · **净额 +5.0 次**；token「**不可估（无 token 计量）**」——按纪律报不可估而非 0，并附「其中 5 条无 token 计量，未计入」；
  趋势 **🟢 增强**（后半段 +5.00 次/处方 vs 前半段 −1.67，差 +6.67，门槛 ±0.50）
- **日度曲线**（UTC 00:00 为界）：`2026-11-28` 2 条 / 净避免 **−10.0**（2 条反向）
  → `2026-11-29` 2 条 / 净避免 **+10.0**（2 条可归因）
  → `2026-11-30` 1 条 / 净避免 **+5.0**（可归因）；单日方向按门槛如实判「样本不足」，不硬凑
- **Agent 维度**：`v-agent-b` 净额 +10.0 / 份额 **66.67%**；`v-agent-a` 净额 −5.0 / 份额 **−33.33%**
  ——反向 Agent 的负份额被如实呈现，没有被藏进「平均数」
- **MCP 实测**：`body_audit_query(view="contribution", days=30)` 与 CLI `--json` **逐字段一致**
- **Web 实测**：`GET /api/v1/eagle/contribution?days=30` 与 CLI `--json` **逐字段一致**（比对脚本剔除 `generated_at` 后全等）
- **视觉校验**：Playwright 真浏览器截图确认「📈 本体净贡献趋势」区渲染完整——KPI 行（累计净贡献 5.0 次 / 净避免 5,120 tok / 归因率 60.0% / 可判定 5 / 趋势「增强」）、按 UTC 日的净避免曲线（含量级条，正绿负红）、Agent 维度表（含负份额 −33.3%）、诚实性纪律折叠区（10 条）
- **Playwright E2E 第 12 步**：断言「累计净贡献（次）/ 净避免 token / 归因率 / 净避免次数 / 日期 (UTC) / Agent 维度 / 诚实性纪律」齐备且**日度桶 ≥ 2**（跨 UTC 日分桶生效）→ **12/12 全绿**（0 Console / 0 JS / 0 HTTP 4xx-5xx）
- **质量门禁**：全工作区 **632 项测试 / 0 失败**（+27：16 单测 + 11 集成测；基线 605）· 六重门禁全绿 · evolution manifest **0 drift**（27 模块 / 43 MCP 工具 / 96 SPI / 28 表不变）· 零新增依赖/SQLite 表/MCP 工具/顶层 CLI 命令 · 零 panic · `>1000L` 文件 0 个
- 验证产物（临时 DB、合成事件、合成疗效账本、临时 Web/MCP 进程、截图与日志）已全部清理；**生产环境零污染**（真实疗效账本仍 2 条合法记录、真实库无 Phase 95 合成行）

---

## 六、Phase 96 预留

1. **重复计量去重**——同会话同指纹重叠窗的合并口径（需与 Phase 94 对齐）
2. **随机化对照组**——「延迟回灌」队列，严格 A/B（代价：延迟组短期失去收益）
3. **per-agent 粒度守卫开关**——`token_guard`/`read_ledger`/`distill`/`outline` 改为按 Agent 生效
4. **多口径基线**——7d/30d 口径基线与偏差对比
5. **基线跨 Agent 迁移**——新 Agent 冷启动时继承同类 Agent 基线
6. **净贡献的业务换算**——把「省下的调用次数」映射到可解释的成本口径（须谨慎，避免过度外推）
