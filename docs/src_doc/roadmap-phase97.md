# Phase 97 — 随机化对照组（严格 A/B · 因果校准）

> 状态：**已交付**
> 承接：Phase 90（效能画像）→ Phase 91（处方回灌）→ Phase 92（疗效）→ Phase 93（基线）→ Phase 94（DiD 归因）→ Phase 95（净贡献趋势）→ Phase 96（净值账）→ 本 Phase 把**相关升级为因果**

---

## 一、动机（终局推演）

Phase 96 交付了「本体净值账」（收益 vs 自身开销，同口径成对），但收益侧唯一可信口径 **A（DiD 实测反推）** 建立在 Phase 94 的观察性准实验之上。Phase 94 的纪律第 1 条写得很直白：

> **无随机化**——这是观察性准实验，不是随机 A/B；结论只能表述为「与处方相关的净降幅」，不能表述为「处方导致的降幅」。

也就是说：Phase 95 的头条数字（累计净贡献 token）、Phase 96 的 ROI，都只是**相关**，不是**因果**。项目现在缺的不是「又一套统计口径」，而是**把相关升级成因果的那一步**。

更具体地说，Phase 94 的对照组是**按确定性规则挑出来的替身**（`src/audit/eagle/attribution.rs:425-467`）：同会话、同窗同期、同类别优先、样本量最大、指纹名定序——它**不是随机分配的**。两个不可消除的风险：

1. **选择偏差**：开了处方的会话本身就是「更浪费」的会话（浪费才会触发处方），DiD 只能抵消**时间漂移**，抵消不了**会话选择**；
2. **假阳性无从量化**：从来没有人量过「如果根本没有处方，这个估计器会报出多大的降幅」。

Phase 95 当时明确记录了「不做」的理由（`docs/src_doc/roadmap-phase95.md:29`）：

> ③ 随机化对照组（延迟回灌队列） | 不做 | 严谨但代价实打实：延迟组短期失去处方收益；生产上难以向用户解释「故意让你变差」

**Phase 97 必须正面回应这条否决理由，而不是绕开它。** 回应方式是把它从「剥夺」改成「延迟」：延迟臂的处方**照常生成、照常沉淀经验**，只是**延后投递**；到期必投，投不出去记 `expired` 并如实披露，绝不静默丢弃。代价从「故意让你变差一天」降级为「这一轮晚一点拿到指引」。

**终局推演**：一个能说「我替你省了 X」的本体，和一个能说「我替你省了 X，**而且我用随机实验证明了它**」的本体，是两个物种。后者才有资格谈 ROI。本 Phase 交付的是**因果证据链**：随机分组 → 延迟投递 → 随机化 DiD → 与观察性估计的偏差校准。

---

## 二、核心设计

### 2.1 随机化分组（确定性、可复算、无自欺）

```text
分配单元 = 会话（conv_id）——同会话所有处方同组
score    = sha256(salt | conv_id) → [0, 100)     ← 只由 salt 与 conv_id 决定
arm      = control  当 score < control_pct       ← 延迟臂
         = treatment 否则                        ← 立即臂
```

| 决策 | 理由 |
|---|---|
| **确定性哈希**而非随机数 | 同一会话永远同组；改 `control_pct` 只是移动阈值，**不重排历史分组**（历史可复算） |
| **会话级**而非处方级 | 避免「同会话一半延迟一半立即」的组内混合污染 |
| **salt 可换** | `token_guard_eagle_ab_salt`（默认 `v1`）→ 想开新一轮实验换 salt；**不同盐的记录不混池** |
| **默认关闭** | 开启即代表知情同意（延迟臂短期内拿不到指引） |

### 2.2 延迟投递（不剥夺，只推迟）

| 环节 | 做法 | 落点 |
|---|---|---|
| 冻结 | 分配为 control 时，**原样冻结**注入文本（treatment 与 control 文本逐字节相同，只有时点不同） | `~/.agent-body/tmp/defer/<conv>__<delivery>.json`（**一投递一文件**，避免读改写竞态） |
| 到期 | `deliver_at = assigned_ts + defer_seconds`；**下限强制** `> EFFECT_WINDOW_SECS(300)`（默认 600s） | 复用 `src/audit/eagle/effect.rs:36` 的窗口常量 |
| 投递 | `pop_rx_cache`（Rust 侧唯一注入口）**在 `path.exists()` 早退之前**检查同会话到期项 → `push_rx_hint` 写入 rx 信箱 → 随后被正常消费 | `src/hooks/prescription.rs:90-111` |
| 过期 | 会话已结束 / 长期不活跃 → 记 `expired`，如实披露，**不补投到别的会话**（跨会话会污染） | AB 账本状态机 |

> ⚠️ 投递顺序必须「**先 flush 再 pop**」：`pop_rx_cache` 在 rx 信箱不存在时会**早退返回 None**（`prescription.rs:96-98`），若把 flush 放在早退之后，延迟处方将永远投不出去。

**已知边界（全部写进报告）**：

- 非 AGY 客户端在 `pre_tool`/`post_tool` 也会消费 rx 信箱（`src/hooks/bridge_clients.rs:300-304`）；Python 伴生 hook 脚本有独立实现（`src/hooks/client_templates.rs:412-456`），**绕过 Rust 记账** → 延迟投递只对 Rust 侧生效。
- 2600B 是**共享预算**（处方 + 骨架导览 + 水位提示 + AOPCC 处方同文件，`prescription.rs:23`）→ 到期投递可能被挤掉，记 `budget_rejected`；两臂的**平均投递字节数**并列披露。
- 经验记忆沉淀（`persist_experience`）两侧**一致且未延迟** → 延迟臂可能在**下一次会话**经开工简报间接获得指引，故结论只限同会话结局窗。

### 2.3 两组同口径测量（零新统计代码）

**全部数值都来自 `attribution::attribute_effect_refs`（`src/audit/eagle/attribution.rs:328`）一个函数**——它内部用 `scoped_events` + `fingerprint_stats` 算完 before/after 两窗的命中率，产出 `AttributionResult`。本 Phase **不新写任何统计代码**，只做分组与汇总。

```text
treatment_before_hits / treatment_before_calls     ← 第 384-387 行填充
treatment_after_hits  / treatment_after_calls      ← 第 384-387 行填充
did_estimate                                        ← 第 493-500 行（DiD）
```

> 关键事实：`treatment_*` 四个字段在对照组构造**之前**就被填充，所以即使 verdict 为 `insufficient_control`，处理组口径的 Δ 仍然拿得到 → 随机化 ATE 不依赖「凑齐 Phase 94 式的替代指纹」。
> 但 `pending` / 聚合口径 / kind 不支持这三条早退路径的 `treatment_*` 全为 0，必须靠判定与样本门槛过滤，否则会以 `0.0 − 0.0 = 0.0` **静默稀释**效应量。

**时间戳对齐**：AB 记录的 `assigned_ts` 与 `eagle_effects.jsonl` 的 `pushed_ts` 取**同一时刻**（`apply_remedy` 里的 `state.last_scan_ts`）→ 两臂窗口与 Phase 94 的 before/after 窗逐秒对齐，② 可与 Phase 94 的数字直接对照。

### 2.4 统计单元 = 随机化单元（会话）

随机化发生在**会话**级，但一个会话可能开出多条处方，且处理本身会改变后续处方的产生数量。若按「处方条数」平均，同一会话的多条记录彼此相关，且两臂的记录数会系统性不同 → **聚类错配 + 选择偏倚**。

因此**主分析单元固定为会话**：先在会话内平均，再在臂间比较。臂间的**差分流失率**（可判定记录占比）单列披露，供判断可比性。

### 2.5 三个数（一个实验，三条结论）

| # | 指标 | 口径 | 真值 |
|---|---|---|---|
| ① | **随机化 ATE** = mean(Δ_处理) − mean(Δ_对照) | 因果：随机分组保证无选择偏差 | 真实效应 |
| ② | **观察性 DiD 估计** = mean(did on treatment 臂) | 相关：Phase 94 同款估计器 | 未知（可能偏） |
| ③ | **安慰剂估计** = mean(did on control 臂) | 假阳性探针：对照组真实效应 = 0 | **应为 0** |

- **偏差校准**：`bias = ② − ①`（②③ 必须与 ① 同子集、同 siblings 来源，否则不可比）；
- **治疗落地核实**：treatment 臂的真实治疗起点 = 该会话在投递时刻之后的首条注入记录（`eagle_injections.jsonl` 的 `injected_ts`）。落地在结局窗外的记录 → 单列 `onset_outside_window`；
- **主估计不做选择性排除**（避免「按治疗是否生效来筛样本」的自欺）；另给「落地已核实」子集作为**次要**估计。

### 2.6 判定（沿用 Phase 94 阈值 10pp）

| 判定 | 条件 |
|---|---|
| `causal_confirmed` | ATE ≤ −10pp **且** treatment 臂会话级 mean(Δ) < 0 |
| `not_attributed` | −10pp < ATE < +10pp |
| `contradicted` | ATE ≥ +10pp |
| `insufficient_data` | 任一臂可判定会话 < 5 / 尚无实验记录 |

### 2.7 诚实性纪律（10 条，三端复用同一份 `discipline_notes()`）

1. **随机化只保证分组无偏**，不保证样本有代表性；结论只在被随机化的会话范围内成立。
2. **延迟组不是「不给处方」，是「晚给」**：到期必投；投不出去记 `expired` 并披露，不补投到别的会话。**实践代价**：会话通常在延迟时长内结束，故延迟在实践中常表现为「这一轮不给指引」——这是实验开启的真实代价，由 `control_pct` 调节比例。
3. **延迟时长必须 > 结局窗**（程序强制下限），否则处理在窗口内提前落地、窗口被污染。
4. **估计量是「窗口内有无处方」的效应**；经验记忆沉淀两侧一致未延迟，延迟臂可能在下一会话间接获得指引，故结论只限同会话结局窗。
5. **对照组就是安慰剂**：真实效应为 0，观察性估计在其上的偏离即假阳性信号，必须单列披露。
6. **观察性估计与随机化 ATE 两个都报**，并给出差值（偏差）；不得只报对自己有利的那个数。
7. **治疗落地在结局窗外的记录单列**，主估计不做选择性排除；次要估计给出「落地已核实」子集。
8. 样本不足、结局窗未走满、会话事件缺失的记录**一律不下结论**；两臂的可判定占比（差分流失）必须对照看。
9. 随机化只覆盖 **Eagle 会话级处方**；水位档位、ReadLedger 骨架、AOPCC 自愈不参与随机化。
10. 数字随新增数据滚动变化，**不是不可变审计结论**；实验**默认关闭**，开启即代表知情同意。实验开启期间，Phase 94/95/96 的处方样本只含处理臂，跨期数字不可直接比较。

---

## 三、落地清单

### 后端（Rust）

| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/experiment.rs` | `AbAssignment` / `AbRecord` / `ArmStats` / `ExperimentSummary` / `ExperimentReport`；`assign_arm` / `summarize_arm` / `ate_estimate` / `bias_estimate` / `discipline_notes` / `build_experiment_from_storage`；AB 账本读写（`~/.agent-body/eagle_ab.jsonl`，env `AGENT_BODY_EAGLE_AB`）；15 个单测 |
| **新建** `src/hooks/ab_experiment.rs` | 运行时侧：`session_arm` / `defer_seconds` / `build_assignments` / `defer_delivery` / `flush_due` / `pending_for_conv` / `record_assignments`；延迟队列目录 `~/.agent-body/tmp/defer/`（env `AGENT_BODY_DEFER_DIR`）；7 个单测 |
| **新建** `src/cli_handlers/governance/eagle_experiment.rs` | `audit eagle experiment` 的表格输出（自 `eagle.rs` 拆出，防 1000 行红线） |
| `src/hooks/prescription.rs` | `pop_rx_cache` 在早退**之前**调用 `flush_due` |
| `src/hooks/remedy_feedback.rs` | `apply_remedy_with(cfg)` 新签名；按臂投递或延迟；延迟臂**不写**疗效账本；`RemedyOutcome` 新增 `ab_arm` |
| `src/hooks/mod.rs` / `src/audit/eagle/mod.rs` | 模块注册与 re-export（顶层模块数 27 不变） |
| `src/config/types.rs` + `defaults.rs` + `config.example.toml` | 新增 4 项：`token_guard_eagle_ab_enabled`(**默认 false**)、`token_guard_eagle_ab_control_pct`(50)、`token_guard_eagle_ab_defer_seconds`(600)、`token_guard_eagle_ab_salt`("v1") |
| `src/cli_args.rs` | `EagleCommands::Experiment { days, json }`（顶层命令数 31 不变） |
| `src/api/mcp_schemas_ops.rs` / `body_handlers.rs` | `body_audit_query(view="experiment")`（工具总数仍 43） |
| `src/web/server.rs` | `GET /api/v1/eagle/experiment` + `kind=="experiment"` 分支 |
| `src/web/assets/js/04_demo_bench_audit.js` | 并行拉取 + `experimentPanel`（三个数 KPI / 分组样本表 / 偏差校准表 / 纪律折叠区） |
| `src/audit/eagle/roi.rs` | 收益 A 只含立即臂样本的**口径断层披露**（实验开启时追加到 `basis_note`） |

### 配套治理

| 文件 | 变更 |
|---|---|
| `tests/eagle_remedy_effect.rs` / `tests/eagle_baseline.rs` / `src/hooks/remedy_feedback.rs`（单测） | 注入账本隔离到临时文件，**停止污染生产 `~/.agent-body/eagle_injections.jsonl`** |
| `~/.agent-body/eagle_injections.jsonl` | 清理 12 行测试残留（1,790 tok），并复核 Phase 96 净值账 |

### 测试

| 文件 | 变更 |
|---|---|
| `src/audit/eagle/experiment.rs`（单测） | 分配确定性 / 改阈值不重排 / 换盐换分组 / 会话级聚合 / 差分流失披露 / ATE 与偏差 / 三种判定 / 账本往返 / 纪律条数 / JSON 键稳定 |
| `src/hooks/ab_experiment.rs`（单测） | 延迟下限强制 / 分组稳定 / 立即臂已投 / 延迟臂延后 / 空指纹跳过 / 投递 ID 确定性 / 安全化 |
| **新建** `tests/eagle_experiment.rs` | 端到端：ATE 为负 + 安慰剂≈0 / 延迟臂不进疗效账本 / 实验关闭行为不变 / 到期必投 / JSON 键稳定（5 例） |
| `scripts/verify_webui_e2e.py` | 新增第 14 步「随机化对照组」：`seed_experiment_sessions` + `seed_experiment_ledger` + 面板断言；步数 13 → 14 |

### 文档

`docs/src_doc/roadmap-phase97.md`（本文件）· `ISSUE.md` · `EVOLUTION_GUIDE.md` · `docs/README.md` ·
`docs/manual/03-cli-reference.md` · `docs/manual/04-mcp-integration.md` · `docs/manual/08-web-dashboard.md` ·
`docs/src_doc/development.md` · `user_feedback.md` · `README.md` · `docs/releases/*` ·
`docs/markdown/why-agent-needs-agent-body.md` · `docs/src_doc/product-manual.md` · `Makefile`

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | 新模块存在且生产切片 ≤1000 行 | `make lint-hygiene` |
| 2 | 随机分配确定性且可复算；改 `control_pct` 不重排历史分组 | 单测 |
| 3 | 分组单元 = 会话，同会话所有处方同组 | 单测 |
| 4 | 延迟组不是剥夺：到期必投，投不出去记 `expired` 并披露 | 单测 + 集成测 |
| 5 | 延迟时长强制 > 结局窗（程序下限），报告披露实际时长 | 单测 |
| 6 | 两组数值全部来自 `attribute_effect_refs` 一个函数，零新统计代码 | 代码走查 + 单测 |
| 7 | 观察性估计与随机化 ATE 两个都报，并给出差值 | 单测 + 集成测 |
| 8 | 对照组充当安慰剂，单列披露 | 单测 + 集成测 |
| 9 | 治疗落地用注入账本核实；窗外记录单列，主估计不选择性排除 | 单测 |
| 10 | 延迟臂**不进**疗效账本，不污染 Phase 92/94/95/96 | 集成测 |
| 11 | 实验默认关闭；关闭时运行时行为与 Phase 96 完全一致 | 集成测 |
| 12 | CLI 表格 + `--json` 双模式可跑 | 手工执行 |
| 13 | MCP `view="experiment"` 可用，工具总数仍 43 | schema + handler + manifest |
| 14 | Web 面板渲染 + 口径声明，0 Console/JS/HTTP 错误 | Playwright 第 14 步 |
| 15 | 零新增 SQLite 表（28）/ Cargo 依赖 / MCP 工具（43）/ 顶层 CLI（31）/ 模块（27） | `evolution_manifest.py --check` 0 drift |
| 16 | 全量测试无回归，生产文件均 ≤1000 行 | `cargo test --workspace` + `make quality-gate` |
| 17 | 生产注入账本测试残留被清理，后续测试不再污染 | 账本自查 + 回归 |

---

## 五、实机验证结论

### 5.1 门禁与测试

| 项 | 结果 |
|---|---|
| `cargo test --workspace` | `678 passed / 0 failed / 1 ignored`（基线 651，Phase 97 新增 27 项 = 22 单测 + 5 集成测） |
| `make quality-gate` | ✅ 全部质量门禁检查通过（evolution-check 0 drift · citizen-audit CC-1~CC-7 全 PASS · arch-check kernel 纯净 / 0 跨层依赖 · lint-panic 零 unwrap/expect · lint-hygiene 静默 `let _ =` 0/15、`>1000L` 0 个、WaitEventId 18/18 · lint-strict 零警告） |
| `python3 scripts/evolution_manifest.py --check` | `✅ 0 drift`（27 模块 / 43 MCP 工具 / 96 SPI / 28 SQLite 表 —— 零新增） |
| `python3 scripts/citizen_sync.py --audit` | CC-1~CC-7 全 PASS |
| 生产文件 ≤1000 行 | 0 个超限（`src/audit/eagle/experiment.rs` 823 行 / `src/hooks/ab_experiment.rs` 312 行 / `src/cli_handlers/governance/eagle_experiment.rs` 80 行） |
| 零 `unwrap`/`expect` / 零静默 `let _ =` | PASS |

### 5.2 三端同源（隔离环境 + 真实二进制）

隔离环境（临时 DB + 临时账本）+ 真实二进制，场景为「6 个立即臂会话（处方后不再重复同一文件）+ 6 个延迟臂会话（无处方，浪费继续）」：

```text
① 随机化因果效应 ATE        = -83.3pp
② 观察性 DiD 估计（相关）   = -83.3pp
③ 安慰剂估计（延迟臂）      = +0.0pp      ← 真实效应为 0，估计器未报假阳性
偏差（② − ①，同子集）      = +0.0pp
次要估计（治疗落地已核实）  = -83.3pp
判定                        = causal_confirmed 🟢
立即臂 会话/分配/可判定     = 6/6/6（100.0%）
延迟臂 会话/分配/可判定     = 6/6/6（100.0%）
```

**三端逐字段一致**：CLI `audit eagle experiment --json` == MCP `body_audit_query(view="experiment")` == Web `GET /api/v1/eagle/experiment?days=7`（`scope` / `basis_note` / `summary` 三个数与两臂统计 / `discipline` 条数 / `records` 条数全部相等）。

> 该场景刻意构造为「观察性估计恰好无偏」（② = ①，偏差 +0.0pp），说明**偏差校准机制本身可用**；真实场景下的偏差要等实验积累足够样本后才有意义——这正是本 Phase 默认关闭实验、拒绝预填结论的原因。

### 5.3 生产库实机状态

生产库（真实 `~/.agent-body/body.db`）当前状态——**实验默认关闭，数字全部报「不可估」而非 0**：

```text
立即臂 会话 0 / 延迟臂 会话 0
① ATE: 不可估   ② 观察性 DiD: 不可估   ③ 安慰剂: 不可估   偏差: 不可估
⏳ 窗口内尚无实验分配记录：随机化对照组默认关闭，需在配置中开启
   token_guard_eagle_ab_enabled 后自然积累（账本已有历史记录则说明该窗口内无样本）
```

开启方式见 `docs/manual/08-web-dashboard.md`「如何开启实验」；首个可判定估计需每臂各 ≥5 个会话。

### 5.4 配套治理（Phase 96 遗留污染清理）

核查 Phase 96 遗留问题时发现：**生产注入账本 `~/.agent-body/eagle_injections.jsonl` 的 12 行全部是测试残留**（`test-*` / `*-multi-*` / `eagle-*-test-*` / `hermes-int-1` 等合成 conv_id，共 1,790 tok），会使成本 ① 偏高、ROI 被压低（方向保守但仍是污染）。

本 Phase 一并修复：

1. **清理**：生产账本归零（备份在 `/tmp`，本次交付后删除）；
2. **防复发（三层）**：
   - `src/hooks/prescription.rs::record_injection` 新增**测试二进制守卫**——`cargo test` 的可执行文件位于 `target/*/deps/` 下，默认**不写生产账本**（显式设置 `AGENT_BODY_EAGLE_INJECTIONS` 时以显式路径为准，测试可自行断言账本内容）；
   - `tests/eagle_remedy_effect.rs` / `tests/eagle_baseline.rs` 把注入账本隔离到临时文件；
   - `tests/eagle_experiment.rs` 全部 5 例隔离注入账本 + 延迟队列目录 + 配置，并清理回灌信箱残留。
3. **顺带发现并修复画像快照账本的同类污染**：`tests/eagle_remedy_effect.rs`、`tests/eagle_experiment.rs` 与 `src/hooks/remedy_feedback.rs` 单测调用 `apply_remedy` 会触发画像采集 → 写入生产 `eagle_snapshots.jsonl`（Phase 93 的基线账本，**污染会抬高基线、削弱劣化告警**）。已一并隔离到临时文件。
   > 生产快照账本中已有的历史混合行**未做清理**——该账本同时含真实会话（宿主 daemon 常驻采集）与测试行，无法逐行区分；贸然删除会连带删掉真实基线。已如实记录，待后续用「按来源打标」的方式治理。
4. **实测复核**：完整 `cargo test --workspace`（678 项）跑完后，生产 `eagle_injections.jsonl` 仍为 **0 字节** → 守卫生效。

> 顺带修正既有计数漂移（门禁不查但会误导人）：`docs/src_doc/development.md` 的「21 个 / 452 项」→ 27 个 / 678 项；`README.md` 的「23 套件」→ 27 套件。

---

## 六、Phase 98 预留

1. **随机化覆盖扩面**——把水位档位、ReadLedger 骨架、AOPCC 自愈也纳入随机化通道
2. **per-agent 粒度守卫开关**——`token_guard`/`read_ledger`/`distill`/`outline` 改为按 Agent 生效
3. **多口径基线**——7d/30d 口径基线与偏差对比
4. **基线跨 Agent 迁移**——新 Agent 冷启动继承同类 Agent 基线
5. **净贡献的业务换算**——token → 成本/时间的可解释换算（须有可信换算率，不得凭空假设）
6. **净值账的 Agent 维度**——需给疗效账本与注入账本补 Agent 维度（属表结构变更，单独评估）
7. **重复计量去重**——现结构下「同会话同指纹 pending 守卫」已使 after 窗天然不重叠，优先级最低
