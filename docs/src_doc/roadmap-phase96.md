# Phase 96 — 本体净值账（本体自身开销 vs 本体收益 · 同账对比）

> 状态：**已交付**
> 承接：Phase 90（效能画像）→ Phase 91（处方回灌）→ Phase 92（疗效）→ Phase 93（基线）→ Phase 94（DiD 归因）→ Phase 95（净贡献趋势）→ 本 Phase 补上**成本侧**

---

## 一、动机（终局推演）

Phase 95 交付了「本体累计替 Agent 省了多少」。但对外讲价值时，必然被追问一句：

> 本体自己也很重吧——每次工具调用查库、回灌上下文、跑 hook。**它自己烧了多少？省下的够不够覆盖它自己？**

核查现状（Phase 90~95 全部落地后）：

```text
收益侧：ledger_saved_tokens（Phase 90，规则裸奔基线，偏乐观）
        audited_est_tokens（Phase 90，审计事件实测）
        cumulative_net_avoided_tokens（Phase 95，DiD 实测反推，偏保守）
成本侧：（空）—— 本体自身开销从未被计量
```

Phase 90 已在 `basis_note` 写了「两者量纲不同，**禁止相加**」，但：

1. **收益侧两套口径并存，成本侧一个都没有**——注入 Agent 上下文的 token、本体自身 MCP 调用的输出 token、本体处理延迟，全部未被计量；
2. **没有「本体净亏」的判据**——如果本体开销大于收益，今天的项目**自己不知道**，读者也无从判断；
3. Phase 95 的纪律只说了 token「不可估」时怎么报，没说「省下的」与「花掉的」该怎么**同账**比较。

**终局推演**：一个敢公布自己净值（哪怕是负数）的本体才配被信任；一个只报「省了多少」的本体，读者无法判断这数字是不是自吹。Phase 96 补两件事：**把本体自身开销计量出来**，并在**严格同口径成对**的前提下给出净值。

---

## 二、核心设计

### 2.1 配对规则（代码层物理隔离，禁止跨口径混算）

```text
【口径 A · 保守·实测反推】DiD 净避免 token
   ├─ 成本 ① 注入成本（回灌进 Agent 上下文的处方/告警文本 token）
   └─ ⇒ 处方链自净收益 = A − ①              ← 同为「处方链」口径

【口径 B · 乐观·规则基线】有效性账本 total_tokens_saved
   ├─ 成本 ① 注入成本
   ├─ 成本 ② 本体自身 MCP 调用输出 token（审计事件口径）
   └─ ⇒ 全本体净收益 = B − ① − ②            ← 同为「全本体」口径

【成本 ③ 本体处理延迟】hook 事件 elapsed_us → P95/均值
   └─ 单列展示，**不折算成 token**（无可信换算率），不进入任何净值
```

实现上用两个**物理隔离**的纯函数落地（`net_prescription_chain(A, ①)` / `net_body(B, ①, ②)`），从代码结构上杜绝「A 减 B」「跨口径求和」这类自欺。

### 2.2 注入成本（成本 ①）双口径

| 口径 | 来源 | 优点 | 局限 |
|---|---|---|---|
| **实测** | 新账本 `~/.agent-body/eagle_injections.jsonl`：`pop_rx_cache` 真正消费时追加（conv_id / ts / bytes / tokens） | 真实进入上下文的体积 | 自本 Phase 起才有历史；一条 hint 可能含多条处方 + 告警 |
| **重建** | **按每条处方**回溯其 `pushed_ts` 时刻的回灌文本（截断事件 → 重建 `SessionRemedy` → 仓库自带 `est_tokens` 口径） | 可回溯历史；token 合计与「覆盖处方条数」**同单位**，可复算「平均每条处方注入多少 token」 | 模板变更 / rx_cache 2600B 裁剪 / hint 未消费 → 偏差（方向：偏大 = 高估成本，保守） |

两者**分列披露**；偏差 > 30% 时显式告警。净值计算优先用实测合计，缺失时用重建值并标注口径来源。

### 2.3 本体自身开销（成本 ②③）

- 成本 ②：`category == "tool_call"` 且 `action` 以 `body_` 开头的事件，累加 `est_tokens`（缺失时 `out_bytes / 4` 回退，与 Phase 90 口径一致）。
- 成本 ③：`category` 以 `hook` 开头的事件。**关键诚实性处理**：`elapsed_us == 0` 表示「**未记录耗时**」而非「零耗时」，故延迟统计只取 `elapsed_us > 0` 的事件，并单独披露覆盖率（`body_hook_measured_calls / body_hook_calls`）；覆盖率不足一半时在口径声明中提示。

### 2.4 ROI 定义

```
ROI_处方链 = A ÷ ①            （① > 0 才有意义，否则「不可估」）
ROI_全本体 = B ÷ (① + ②)      （同上）
```

净收益为负 → **如实报负**，并指出最大成本项（① 或 ② 谁更大）作为主因，不粉饰、不截断、不只报有利项。

### 2.5 诚实性纪律（9 条，三端复用同一份 `discipline_notes()`）

1. 收益与成本必须**同口径成对**比较；A / B / 注入账本三套口径不可相加、不可互相替代、不可取平均。
2. 注入成本优先用实测（pop 记账）；历史用重建估计——模板变更 / 缓存裁剪 / 未消费会造成偏差，方向偏保守（高估成本）。
3. 本体自身延迟单列，不折算成 token；未记录耗时的事件不计入延迟统计，覆盖率在口径声明中披露。
4. 规则基线口径的「裸奔基线」是规则假设值，天然偏乐观；DiD 口径是实测反推，天然偏保守——两者不是同一件事。
5. 本体调用输出 token 只是「进入 Agent 上下文的体积」，不等于成本（无价格 / 时间换算，不做业务外推）。
6. 净值为负即如实报负，并指出最大成本项作为主因，不粉饰、不截断、不只报有利项。
7. 注入按**消费时刻**归属、处方按**推送时刻**归属，两者口径不同；报告显式说明采用的注入口径来源。
8. 有效性账本与注入账本均无 Agent 维度 → 净值账为**全局口径**，不做 Agent 拆分（拆一半的口径比不拆更危险）。
9. 本 Phase 为只读观测，数字随新增数据滚动变化，不是不可变审计结论。

---

## 三、落地清单

### 后端（Rust）

| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/roi.rs` | 数据模型（`RoiReport` / `RoiSummary` / `BenefitBreakdown` / `CostBreakdown` / `InjectionCost` / `NetValue`）+ 纯函数（`net_prescription_chain` / `net_body` / `roi_ratio` / `injection_deviation` / `top_cost_item` / `build_roi_from_storage` / `discipline_notes`）+ 12 个单测 |
| `src/hooks/prescription.rs` | 注入账本：`InjectionRecord` / `injections_path`（`AGENT_BODY_EAGLE_INJECTIONS` 可覆盖）/ `record_injection`（**失败只告警，绝不阻断注入主链路**）/ `load_injections` / 压缩；`pop_rx_cache` 真正消费时记账 |
| `src/audit/eagle/mod.rs` | `pub mod roi;` + 导出报告类型（模块数 27 不变） |
| `src/cli_args.rs` | `EagleCommands::Roi { days, json }`（嵌套枚举 → 顶层命令数 31 不变） |
| `src/cli_handlers/governance/audit.rs` | `Roi` arm：收益两口径 / 成本三项 / 净值与 ROI / 判定与最大成本项 / 口径与 9 条纪律 |
| **新建** `src/cli_handlers/governance/eagle.rs` | **预防性拆分**：`audit.rs` 因 Phase 92~96 连续新增 Eagle 子命令涨到 1004 生产行（超 1000 红线），把整棵 Eagle 命令树（Session/Agent/Trend/Diagnose/Efficiency/Remedy/Effect/Attribution/Contribution/Roi）拆成独立模块（806 行），`audit.rs` 回落至 216 行 |
| `src/api/mcp_schemas_ops.rs` | `body_audit_query` 的 `view` enum 追加 `"roi"`（MCP 工具总数仍 43） |
| `src/api/mcp_tools/body_handlers.rs` | 新增 `view=="roi"` 分支，返回同一 `RoiReport` |
| `src/web/server.rs` | 路由新增 `GET /api/v1/eagle/roi`；`handle_eagle_endpoint` 内加 `kind=="roi"` 分支（不新增 handler 函数） |

### 三端一等公民

| 端 | 入口 | 产物 |
|---|---|---|
| CLI | `agent-body audit eagle roi --days 7 [--json]` | 表格（收益两口径 / 成本三项 / 净值 / ROI / 纪律）或 JSON |
| MCP | `body_audit_query(view="roi", days=7)` | `RoiReport` JSON |
| Web | `GET /api/v1/eagle/roi?days=7` + Eagle 效能画像面板 | 「💰 本体净值账」区块（KPI 行 + 收益/成本双栏表 + 纪律折叠区） |

### 前端

| 文件 | 变更 |
|---|---|
| `src/web/assets/js/04_demo_bench_audit.js` | `loadEagleEfficiency()` 并行拉取净值报告；新增 `roiPanel` |
| `src/web/assets/index.html` | 复用 Eagle 卡片工具条的 `#eagle-days`（净值窗口与趋势窗口同源） |
| `src/web/assets/style.css` | 净值正负着色复用 `.c-green` / `.c-red`，无新图表库 |

### 文档

| 文件 | 变更 |
|---|---|
| `docs/src_doc/roadmap-phase96.md` | 本文件 |
| `ISSUE.md` | 问题 61 下追加 `Phase 96` 小节 |
| `EVOLUTION_GUIDE.md` | MANIFEST 锚点 `verified_tests` 更新；§4.3 套数；集成矩阵 += `tests/eagle_roi.rs`；活跃路线图指向 phase96 |
| `docs/README.md` | 活跃路线图指向 phase96 |
| `docs/manual/03-cli-reference.md` | `audit eagle roi` + MCP view 列表补 `roi` |
| `docs/manual/04-mcp-integration.md` | `body_audit_query(view="roi")` |
| `docs/manual/08-web-dashboard.md` | Phase 96 段（端点 / 字段表 / 面板 / CLI / MCP / 三套口径不可相加的警示） |
| `docs/src_doc/development.md` | tests 目录树 += `eagle_roi.rs` |
| `user_feedback.md` | `REQ-32` |
| `README.md` / 发行说明 / `why-agent-needs-agent-body.md` | 测试数更新 |

### 测试

| 文件 | 变更 |
|---|---|
| `src/audit/eagle/roi.rs` (`mod tests`) | 12 个单测：同口径成对 / 无收益不可估 / 反向计入 / 负净值如实报 / 成本为 0 不可估 / 偏差告警阈值 / 最大成本项 / 纪律条数 / 窗口映射 / P95 边界 / JSON 键稳定 |
| **新建** `tests/eagle_roi.rs` | 7 个集成测：端到端净值三件套 / 注入记账不阻断 pop / 重建口径回溯 / 窗口过滤 / 空数据不下结论 / 负净值如实报 / JSON 键稳定 |
| `scripts/verify_webui_e2e.py` | 第 13 步「本体净值账」：注入有效性账本 + 注入账本 + 本体调用事件 → 断言净值面板渲染（收益两口径 / 成本三项 / 净值与 ROI / 纪律）+ 0 Console/JS/HTTP 错误；步数 12 → 13 |

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | 新模块存在且生产切片 ≤1000 行 | `make lint-hygiene` |
| 2 | 收益与成本**成对同口径**，代码层物理隔离 | 单测 + 集成测 |
| 3 | 跨口径禁止相加：报告显式声明三套口径不可相加 | 单测 `discipline_*` |
| 4 | 注入双口径分列 + 偏差超阈值告警 | 单测 + 集成测 |
| 5 | 延迟单列、不折算 token，且**区分「未计量」与「零耗时」** | 单测 + 实机 |
| 6 | 净值可为负，为负时如实报负并指出最大成本项 | 单测 `net_body_negative_is_reported_as_is` |
| 7 | 本体调用口径精确（不混入 Agent 自身工具调用） | 单测 + 集成测 |
| 8 | 注入记账不阻断注入主链路 | 集成测 `test_injection_ledger_write_does_not_block_pop` |
| 9 | 三端口径同源：CLI `--json` == MCP == Web 响应 | 实机三端比对 |
| 10 | CLI 表格 + `--json` 双模式可跑 | 手工执行 |
| 11 | MCP `view="roi"` 可用，工具总数仍 43 | schema + handler + manifest |
| 12 | Web 面板渲染净值表 + 口径声明，0 Console/JS/HTTP 错误 | Playwright E2E 第 13 步 |
| 13 | 零新增 SQLite 表（28）/ Cargo 依赖 / MCP 工具（43）/ 顶层 CLI 命令（31）/ 模块（27） | `evolution_manifest.py --check` 0 drift |
| 14 | 全量测试无回归，生产文件均 ≤1000 行 | `cargo test --workspace` + `make quality-gate` |

---

## 五、实机验证结论

- **CLI 实测**（真实库 + 真实二进制，真实有效性账本）：
  收益 B `1,174,784 tok`（109 次记账调用）· 成本 ① 注入 `192 tok`（重建口径，1 条处方）·
  成本 ② 本体调用输出 `10,217 tok`（16 次调用）· 成本 ③ 延迟 `P95 41,089us`（**仅 1/2781 个 hook 事件有耗时计量**，已显式披露覆盖率）
  → **全本体净收益 +1,164,375 tok · ROI 11286.2%**；处方链自净收益「不可估」（口径 A 无可判定处方 → 不拿 0 充数）
- **两处诚实性修正（实机暴露后改的）**：
  ① **延迟口径区分「未计量」与「零耗时」**——初版把 `elapsed_us == 0` 当作 0 耗时，得出「P95 0us」的假象；改为只统计 `elapsed_us > 0` 的样本并单独披露覆盖率（实机 1/2781）。
  ② **注入双口径偏差只在两边都有对象时可比**——窗口内无处方记录时「重建 = 0」是**无适用对象**（注入多来自非处方通道）而非与实测分歧；改为不报偏差、并在口径声明中写明原因，避免误报告警。
- **MCP / Web 实测**：与 CLI `--json` **逐字段一致**（隔离环境构造「收益 5000 tok + 注入 300 tok + 本体调用 200 tok + hook 延迟 1500us」场景 → 净收益 +4500 tok · ROI 1000%）
- **Playwright E2E 第 13 步**：12 → 13 步全绿（0 Console / 0 JS / 0 HTTP 4xx-5xx）
- **质量门禁**：全工作区 **651 项测试 / 0 失败**（+19：12 单测 + 7 集成测；基线 632）· 六重门禁全绿 · evolution manifest **0 drift**（27 模块 / 43 MCP 工具 / 96 SPI / 28 表不变）· 零新增依赖/SQLite 表/MCP 工具/顶层 CLI 命令 · 零 panic · `>1000L` 文件 0 个（拆分后 `audit.rs` 216 行 / 新 `eagle.rs` 806 行）
- **生产环境零污染**：真实库无合成事件、有效性账本无合成记录；注入账本中的记录均为**真实**回灌（线上 daemon 的 PreInjection 消费），非测试数据

---

## 六、Phase 97 预留

1. **随机化对照组**——「延迟 24h 后照常回灌」的严格 A/B（当前 DiD 为观察性准实验，偏向低估）
2. **per-agent 粒度守卫开关**——`token_guard`/`read_ledger`/`distill`/`outline` 改为按 Agent 生效
3. **多口径基线**——7d/30d 口径基线与偏差对比
4. **基线跨 Agent 迁移**——新 Agent 冷启动继承同类 Agent 基线
5. **净贡献的业务换算**——token → 成本/时间的可解释换算（须有可信换算率，不得凭空假设）
6. **重复计量去重**——现结构下「同会话同指纹 pending 守卫」已使 after 窗天然不重叠，优先级降为最低
7. **净值账的 Agent 维度**——需要有效性账本与注入账本补 Agent 维度（属表结构变更，单独评估）
