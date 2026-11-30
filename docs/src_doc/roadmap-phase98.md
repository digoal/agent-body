# Phase 98 — 随机化覆盖扩面（机制级随机实验 · 通用框架 + 3 组机制接入）

> 状态：**已交付**
> 承接：Phase 90（效能画像）→ 91（处方回灌）→ 92（疗效）→ 93（基线）→ 94（DiD 归因）→ 95（净贡献趋势）→ 96（净值账）→ 97（随机化对照组）→ 本 Phase 把**随机化从「一条机制」扩到「一组机制」**

---

## 一、动机（终局推演）

Phase 97 交付了「处方是否真的让 Agent 少浪费」的因果证据链，但它的诚实性纪律第 9 条
（`docs/src_doc/roadmap-phase97.md:118`）写明了自己的边界：

> 随机化只覆盖 **Eagle 会话级处方**；水位档位、ReadLedger 骨架、AOPCC 自愈不参与随机化。

后果很直接：Phase 96「本体净值账」的收益侧有**三套**口径，其中

- 口径 A（DiD 实测反推）——只覆盖处方链，是唯一因果化的；
- 口径 B（规则裸奔基线）——覆盖全部机制，但 `baseline_tokens` 是 `PR-01~PR-16` 规则**假设**的裸奔值
  （`src/benchmark/ledger.rs:62` / `src/benchmark/provenance.rs:33`）→ **天然偏乐观**。

也就是说，对外那句「本体净收益 X tok、ROI Y%」目前只有**一条机制**拿得出因果证据，
其余机制仍停留在「本体自己估的」。而本体的节流能力恰恰主要不在处方上——
**Token 守卫 / 输出蒸馏 / 重复读拦截**才是每天真正在省 token 的三个机制。

**终局推演**：一个能说「我替你省了 X」的本体，和一个能说「我替你省了 X，
**而且我对每一个省 token 的机制都用随机实验证明过**」的本体，是两个物种。
后者才谈得上 ROI，也才谈得上「本体自己是不是净亏」。

本 Phase 交付的是**机制级因果证据链**：会话级确定性分组 → 会话级机制闸门 →
结局窗实测输出 token → 随机化 ATE → 与本体反事实估算做偏差校准 → 标签打乱安慰剂。

---

## 二、核心设计

### 2.1 机制分组：3 个随机化单元，而非 4 个独立机制

探查确认机制间存在**嵌套与寄生依赖**：

```
guard(噪音 deny / 大文件切片 / 搜索限流) ──产生 upstream_overwrite──> outline(寄生，仅切片时才有导览)
      └─ run_command 分支内嵌套 distill（仅复合命令才走 distill）
read_ledger ──消费 upstream_overwrite──> TrimOverlap 子效应（无切片则无重叠裁剪）
```

若 outline / read_ledger 各自独立随机，臂间会互相污染（对照臂关掉 guard 后 outline 根本不产生）。
**因此按耦合分组**：

| 随机化单元 | 含机制 | 理由 |
|:--|:--|:--|
| `guard` | token_guard 主体 + **outline 连带** | outline 寄生于切片产物，必须同臂 |
| `distill` | 命令输出蒸馏 | 位于 `evaluate_command` 内，但判定独立于读链路 |
| `read_ledger` | 重复读 / 子集读拦截 | 独立生效；「重叠裁剪」子效应依赖 guard → 单列披露 |

> 本 Phase 只接入上表三组。`watermark` 与 `AOPCC 自愈` **不做**（理由见 §七）。

### 2.2 两种「延迟」语义必须分开

Phase 97 的 defer 队列只能表达「文本晚到」，而本体节流机制产出的是**同步改写或阻断**：

| 机制类型 | 产物 | 对照臂语义 | 实现 |
|:--|:--|:--|:--|
| 文本类（水位提示 / AOPCC 处方） | rx 信箱注入文本 | 晚点到达 | 复用 Phase 97 的 defer 队列（本 Phase 不新增文本类机制） |
| **决策类**（guard / distill / read_ledger） | 同步 `deny` / `overwrite` | **本会话该机制不生效** | **新增会话级机制闸门** |

「延迟而非剥夺」原则保留：延迟臂的机制在 `assigned_ts + defer_seconds` 后**自动恢复生效**；
会话先结束则记 `expired` 并如实披露（沿用 Phase 97 纪律第 2 条），不补投到别的会话。

### 2.3 分组（确定性、可复算、无自欺）

```text
分配单元 = 会话（conv_id）——同会话同机制同组
score    = sha256(salt | mechanism | conv_id) → [0, 100)
arm      = control  当 score < control_pct       ← 延迟臂
         = treatment 否则                        ← 立即臂
```

| 决策 | 理由 |
|:--|:--|
| **确定性哈希**而非随机数 | 同一会话永远同组；改 `control_pct` 只移动阈值，**不重排历史分组** |
| **会话级**而非干预级 | 避免「同会话一半延迟一半立即」的组内混合污染 |
| **按机制独立盐** | 盐 = `{salt}|{mechanism}`，不同机制**臂间独立**；否则 guard 与 distill 共臂会互相污染 |
| **默认关闭** | 开启即代表知情同意（延迟臂短期内拿不到该机制的节流效果） |

> 分组函数**零改动复用** Phase 97 的 `experiment::assignment_score` / `assign_arm`
> ——它们本就只吃 `(conv_id, salt, pct)`，与 Eagle 无耦合。

### 2.4 效果量（outcome）：结局窗内该机制所辖动作的**实际输出 token**

- 来源：客户端 transcript（AGY `~/.gemini/antigravity-cli/brain/<conv>/.system_generated/logs/transcript_full.jsonl`）。
  已实测确认记录**带 `created_at`（ISO8601）**，`PLANNER_RESPONSE.tool_calls` 维护工具名 FIFO 队列，
  紧随其后的 `GENERIC` 记录即该次工具调用的输出正文（与 `src/hooks/token_audit_helpers.rs:306` 同款归因逻辑）。
- **新增独立只读扫描器**（`mechanism_experiment::scan_outcome_tokens`）：窗口
  `[assigned_ts, assigned_ts + 300s]`（复用 `effect::EFFECT_WINDOW_SECS`）。
  **不改**现有增量缓存机制（增量缓存无法回答任意时间窗）。
- token 换算与既有口径一致：`bytes / 4`（同 `attribution::event_est_tokens`）。
- 窗口外或 transcript 缺失 → 该会话 outcome **不可估**（`None`），**不拿 0 充数**。

**符号约定**：本 Phase 的 ATE 为 **正值 = 机制省下的 token**，与 Phase 97 处方 ATE（负值更好）相反。
口径声明必须写明，避免误读。

### 2.5 三个数 + 偏差校准

| # | 指标 | 口径 | 真值 |
|:--|:--|:--|:--|
| ① | **随机化 ATE** | `mean(outcome｜control) − mean(outcome｜treatment)` | 真实因果效应 |
| ①' | **干净对比** | 仅用「其它机制均在立即臂」的会话（隔离机制间耦合） | 同上，样本更少 |
| ② | **本体反事实估算** | 立即臂已生效干预的「本可节省字节」（**会话级均值**，与 ① 同尺度） | 本体自估（偏乐观） |
| ③ | **安慰剂** | **标签打乱重算**（固定 200 轮）的 \|ATE\| 分布 | 应 ≈ 0；真实效应应显著超出 |
| — | **偏差** | ② − ① | **量化「本体自估比因果效应高估/低估了多少」** |

> ①②③ 三套口径**不可相加**（沿用 Phase 96 的口径物理隔离纪律）；偏差只作对照，**不进净值公式**。

### 2.6 计量：机制账本（零 DB，快路径可写）

`~/.agent-body/mech_interventions.jsonl`（env `AGENT_BODY_MECH_INTERVENTIONS`），每次干预一行：
`mechanism / conv_id / agent_id / arm / ts / decision / estimated_saved_bytes / applied / target`。

- **为什么不用 `audit_events`**：bridge 零 DB 快路径（真实客户端主路径，`src/hooks/bridge.rs`）
  **完全不写审计**，token_guard 在主路径下没有任何审计痕迹。改快路径写 DB 会破坏「零 DB 快路径」承诺，
  故采用与 `read_ledger` 相同的**本地 JSONL** 模式。
- 分配状态另存于 `~/.agent-body/tmp/mech/<conv>__<mech>.json`（每个会话每个机制一个文件）——
  **热路径 O(1) 读**，不做全账本扫描。
- 沿用 Phase 97 的**测试二进制守卫**（`src/hooks/prescription.rs::is_test_binary`），
  测试默认不写生产账本。

### 2.7 顺带治理：画像快照账本按来源打标

Phase 97 遗留（`roadmap-phase97.md:247-248`）：生产 `~/.agent-body/eagle_snapshots.jsonl`
的**历史混合行未清理**（真实会话 + 测试行无法逐行区分，污染会抬高基线、削弱劣化告警）。

本 Phase 的处置：

1. `ProfileSnapshot` 增 `source: String`（**`#[serde(default)]`** —— 加字段若不设默认值，
   `serde_json::from_str` 遇未知字段会失败，历史账本整本读不出来）；
2. 新写入的快照按来源打标：`test`（测试二进制）/ `runtime`（真实运行时）；
3. 基线构造**排除** `source == "test"` 的行；
4. 历史未打标行（`source` 为空）**保留参与基线**，但计数如实披露——不冒充已清理；
5. **定位并修复生产账本的测试泄漏源**（`tests/hooks_integration.rs` 未隔离快照账本路径，
   每次跑批往生产基线账本追加 2 行）——实测证据与修复见 §6.4。

---

## 三、落地清单

### 后端（Rust）

| 文件 | 变更 |
|:--|:--|
| **新建** `src/hooks/mech_experiment.rs` | `Mechanism{Guard,Distill,ReadLedger}`；`mechanism_arm` / `mechanism_salt` / `gate`（会话级机制闸门）；分配状态读写（`~/.agent-body/tmp/mech/`）+ 干预账本（`~/.agent-body/mech_interventions.jsonl`）+ 测试二进制守卫；8 个单测 |
| **新建** `src/audit/eagle/mechanism_experiment.rs` | 结局窗 transcript 只读扫描器；会话级 outcome 聚合；**复用** `experiment.rs` 的 `summarize_arm` / `ate_estimate` / `bias_estimate`（零新统计代码）；三估计器 + 偏差 + 标签打乱安慰剂 + 干净对比分层；**窗外干预单列计数**；判定与 12 条纪律；7 个单测 |
| `src/hooks/token_guard.rs` | `TokenGuardDecision::Deny/Overwrite` 增 `mechanism` 标签与 `estimated_saved_bytes`（反事实估算）；新增 `estimate_prefix_bytes`（首屏切片字节估算，**按行精确停靠**、上限 2MB） |
| `src/hooks/bridge.rs` | 新增 `apply_mech_gate` / `apply_mech_gate_ledger`：决策产生后、**应用前**过闸门；延迟臂搁置决策但记录潜在节省 |
| `src/hooks/prescription.rs` | `InjectionRecord` 增 `source: String`（`#[serde(default)]`）；新增 `classify_injection_source`（按文本标记区分 outline / watermark / aopcc_recovery / eagle_remedy）；`is_test_binary` 提升为 `pub(crate)` 复用 |
| `src/audit/eagle/snapshot.rs` | `ProfileSnapshot` 增 `source`（`#[serde(default)]`）；基线排除 `source="test"`；新增 `source_census` 披露历史未打标行数 |
| `src/audit/eagle/experiment.rs` | `discipline_notes()` 第 9 条改写（已扩面 + 明确未覆盖项）；`DeltaMode` / `session_level_means` 提升可见性供复用 |
| `src/config/types.rs` + `defaults.rs` + `config.example.toml` | 新增 5 项：`token_guard_mech_ab_enabled`(false)、`token_guard_mech_ab_control_pct`(50)、`token_guard_mech_ab_defer_seconds`(600)、`token_guard_mech_ab_salt`("v1")、`token_guard_mech_ab_mechanisms`("guard,distill,read_ledger") |
| `src/cli_args.rs` + **新建** `src/cli_handlers/governance/eagle_mechanism.rs` + `governance/eagle.rs` | `EagleCommands::Mechanism { days, mechanism, json }` → `agent-body audit eagle mechanism`（顶层命令数 31 不变） |
| `src/api/mcp_schemas_ops.rs` + `src/api/mcp_tools/body_handlers.rs` | `body_audit_query(view="mechanism")` + `mechanism` 参数（工具总数 43 不变） |
| `src/web/server.rs` + `src/web/assets/js/04_demo_bench_audit.js` | `GET /api/v1/eagle/mechanism` + 鹰眼面板「🎲 机制随机实验」区（KPI / 分组样本表 / 偏差校准表 / 纪律折叠区），原生 JS + 零新依赖 |

### 测试

| 文件 | 变更 |
|:--|:--|
| **新建** `tests/mechanism_experiment.rs` | 端到端 8 例：分组确定性 + 按机制独立盐 / 对照臂延迟 → 到期自动生效 / 立即臂立即生效 / 干预账本往返与隔离 / 结局窗扫描（含窗口外不可估）/ 报告字段稳定 / 实验关闭时行为不变 |
| `tests/hooks_integration.rs` | **补齐生产账本隔离**（快照 / 疗效 / 注入三账本 + `env_lock`）——此前该文件的 bridge `post_tool` 用例每次跑批往生产画像账本追加 2 行（见 §6.4 定位过程） |
| `src/hooks/mech_experiment.rs`（单测） | 机制解析、延迟下限、机制盐独立、臂稳定性、关闭即不参与、清单筛选 |
| `src/audit/eagle/mechanism_experiment.rs`（单测） | 百分位、token 换算、空报告判定、JSON 键稳定、窗口与机制作用域、干净分层、安慰剂可复算、**窗外干预单列** |

### 文档

`docs/src_doc/roadmap-phase98.md`（本文件）· `ISSUE.md`（第 62 条）· `user_feedback.md`（REQ-34）·
`EVOLUTION_GUIDE.md` · `docs/README.md` · `docs/manual/{03-cli-reference,04-mcp-integration,08-web-dashboard}.md` ·
`docs/src_doc/development.md` · `README.md` · `config.example.toml` · `scripts/verify_webui_e2e.py`（第 15 步）·
**新建** `scripts/verify_mech_gate_e2e.py`（机制闸门实机端到端验证脚本，37 项断言）

> **不新增 Benchmark 编号**：机制级随机实验是**生产随机实验**而非确定性负载，
> 其结论随样本滚动变化、不具备 Benchmark 的可复算 SLA 语义；
> 若强行编号会与 `W1~W22` / `DQ1~DQ12` / `PR-01~16` 的「确定性负载 + 硬门禁」契约冲突，
> 且会连带 `evolution_manifest.py` 的 4 处计数漂移。故本 Phase **不新增 W/DQ/PR 编号**，
> `BENCHMARK_SPEC_VERSION` 维持 `v4.1`。

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|:--|:--|:--|
| 1 | 新模块存在且生产文件 ≤1000 行 | `make lint-hygiene` |
| 2 | 分组确定性可复算；按机制独立盐；跨机制臂相互独立 | 单测 + 集成测 |
| 3 | 对照臂机制在 `deliver_at` 前**不生效**，到期自动恢复（延迟非剥夺） | 集成测 |
| 4 | 延迟时长强制 > 结局窗（程序下限） | 单测 |
| 5 | **零新统计代码**：ATE / 偏差 / 会话级聚合全部复用 `experiment.rs` 现有函数 | 代码走查 + 单测 |
| 6 | 三个数 + 干净对比齐备并给出偏差 | 单测 + 集成测 |
| 7 | 治疗落地用机制账本核实；窗外记录单列，主估计不做选择性排除 | 单测 |
| 8 | 实验默认关闭；关闭时运行时行为与 Phase 97 完全一致 | 集成测 |
| 9 | 快路径仍零 DB（机制账本为本地 JSONL）；生产账本测试残留为 0 | 账本自查 + 回归 |
| 10 | 注入账本 `source` 可区分四类提示；旧行仍可解析 | 单测 |
| 11 | 快照账本来源打标生效；历史未打标行数如实披露；旧行仍可解析 | 单测 + 账本自查 |
| 12 | CLI 表格 + `--json` 双模式可跑 | 手工执行 |
| 13 | MCP `view="mechanism"` 可用，工具总数仍 43 | schema + handler + manifest |
| 14 | Web 面板渲染 + 口径声明，0 Console/JS/HTTP 错误 | Playwright 第 15 步 |
| 15 | 零新增 SQLite 表(28)/Cargo 依赖/MCP 工具(43)/顶层 CLI(31)/模块(27) | `evolution_manifest.py --check` 0 drift |
| 16 | 全量测试无回归；生产文件均 ≤1000 行 | `cargo test --workspace` + `make quality-gate` |

---

## 五、诚实性纪律（12 条，三端复用同一份 `discipline_notes()`）

1. 随机化只保证分组无偏，不保证样本有代表性；结论只在被随机化的会话范围内成立，不外推。
2. 延迟臂不是「关掉机制」，是「晚点生效」：到期必生效；会话先结束记 `expired` 并披露，不补投。
3. 延迟时长强制大于结局窗（程序下限），否则机制会在结局窗内提前生效、窗口被污染。
4. 机制间耦合未消除：outline 寄生于 guard 的切片产物（二者同臂）；read_ledger 的重叠裁剪子效应依赖 guard 切片。
5. 反馈回路偏保守：延迟臂上下文膨胀会触发水位升档并收紧其它预算，部分抵消关停机制的效果 → 因果效应**偏向低估**。
6. outcome 依赖客户端 transcript：缺失时该会话「不可估」，不拿 0 充数；可判定率单列披露。
7. 符号约定：本报告 ATE 为「正值 = 机制省下的 token」，与 Phase 97 处方 ATE（负值更好）相反。
8. ① 随机化 ATE、② 本体反事实估算、③ 安慰剂三套口径不可相加；偏差仅作对照，不进净值公式。
9. 安慰剂为标签打乱重算，非真随机对照；真实效应未显著超出安慰剂分布时判「不可归因」。
10. 机制级随机化只在具备会话标识的 hook bridge 路径生效；MCP `body_hook_pre` 无会话标识，不参与分组。
11. 实验默认关闭，开启即代表知情同意；关闭时运行时行为与未开实验完全一致。
12. 数字随新增数据滚动变化，不是不可变审计结论。

---

## 六、实机验证结论

### 6.1 编译与质量门禁

| 项 | 结果 |
|:--|:--|
| `cargo check --workspace --all-targets` | ✅ 0 error / 0 warning |
| `make evolution-check` | ✅ 0 drift（27 模块 / 43 MCP 工具 / 96 SPI / 28 SQLite 表 / Bench v4.1 不变） |
| `make citizen-audit` | ✅ CC-1~CC-7 全 PASS |
| `make lint-hygiene` | ✅ 0 个 >1000L 生产文件；静默 `let _ =` 0 处 |
| `make arch-check` | ✅ kernel 纯净 / 0 跨层依赖 |
| `make lint-panic` | ✅ 生产代码零 `unwrap`/`expect` |
| `cargo test --workspace` | ✅ **701 项全绿**（0 failed / 0 ignored），其中新增 8 项端到端集成测试 + 15 项单测 |

### 6.2 机制闸门实机端到端验证（合成场景，真实二进制 + 真实账本）

验证脚本：隔离临时目录 + 独立配置 + `AGENT_BODY_MECH_DIR` / `AGENT_BODY_MECH_INTERVENTIONS` 指向临时路径，
真实调用 `agent-body hooks bridge pre_tool --client agy` 走完整 hook 主路径。**37 项断言全绿**：

| 验证项 | 实测结果 |
|:--|:--|
| 分组确定性可复算 | 立即臂 `e2e-conv-0` / 延迟臂 `e2e-conv-2`，Python 侧独立算 `sha256(salt\|机制\|会话)` 与运行时一致 |
| 立即臂机制生效 | 返回 `{"decision":"allow","overwrite":{"StartLine":1,"EndLine":250}}`（大文件自动切片） |
| 延迟臂机制被搁置 | 返回 `{"decision":"allow"}`——**无 overwrite**（放行而非 deny，不阻断 Agent 动作） |
| 延迟时长程序下限 | 配置写 `60s`，实际落盘 `360s` = 结局窗 300s + 60s ✅ |
| 分配状态落盘 | `<会话>__guard.json`，臂别 / 状态位（`delivered` / `deferred`）均正确 |
| 干预账本记账 | 立即臂 `applied=true`；延迟臂 `applied=false` 且**仍记录本可节省字节 194,500 B**（反事实数据源不断链） |
| **延迟而非剥夺** | 把 `deliver_at` 推到已到期后重跑 → 守卫**自动恢复生效**，状态位翻为 `delivered` |
| 实验关闭零副作用 | 守卫照常切片；**不写分配状态、不写干预账本**（目录与文件均不存在） |
| CLI 双模式 | 表格模式与 `--json` 均退出码 0；JSON 顶层 6 键齐备；纪律条数 = 12 |
| 生产账本零污染 | 验证结束后 `~/.agent-body/mech_interventions.jsonl` 与 `~/.agent-body/tmp/mech/` **均不存在** |

### 6.3 三端一致性

| 端 | 验证方式 | 结果 |
|:--|:--|:--|
| CLI | `agent-body audit eagle mechanism [--days] [--mechanism] [--json]` | ✅ 表格 + JSON 双模式可跑 |
| MCP | 真实 stdio JSON-RPC 往返 `tools/list` + `tools/call(body_audit_query, view="mechanism")` | ✅ 工具总数 **43** 不变；`view` 枚举含 `mechanism`；`mechanism` 参数枚举 `guard/distill/read_ledger`；返回体 6 顶层键 + 12 条纪律 |
| Web | `scripts/verify_webui_e2e.py` Playwright 真浏览器 | ✅ **第 15/15 步全绿**（0 Console Error / 0 JS Error / 0 HTTP 4xx-5xx） |

### 6.4 配套治理：画像快照账本的来源打标 + 测试残留清零

Phase 97 遗留（`roadmap-phase97.md:247-248`）：生产 `~/.agent-body/eagle_snapshots.jsonl`
的**历史混合行未清理**（真实会话 + 测试行无法逐行区分，污染会抬高基线、削弱劣化告警）。

本 Phase 的处置与实测：

| 处置 | 实测结果 |
|:--|:--|
| `ProfileSnapshot` 增 `source`（`#[serde(default)]`，旧行仍可解析） | ✅ 旧账本整本可读，无一行解析失败 |
| 新写入按来源打标（`test` / `runtime`） | ✅ 生效 |
| 基线构造**排除** `source == "test"` 的行 | ✅ 测试行不再抬高基线 |
| 历史未打标行保留参与基线 + 如实披露计数 | ✅ 85 行未打标行保留（无法逐行区分真实/测试，不冒充已清理） |
| **可证明的测试残留清零** | 原 89 行 → 剔除 `source=test` 的 **4 行** → 保留 85 行；备份在 `~/new/note/eagle_snapshots_backup_phase98_20261201.jsonl`（治理备忘：`~/new/note/agent-body画像快照账本治理备忘.md`） |
| **泄漏源定位并修复** | 见下 |

**泄漏源定位（实机二分，非推测）**：把生产账本移走 → 逐个测试二进制单独跑 → 复查账本是否被重建：

| 测试二进制 | 结果 |
|:--|:--|
| `mcp_all_tools_e2e` / `cli_e2e` / `audit_integration` | ✅ 干净 |
| **`hooks_integration`** | ❌ 每次跑批往生产账本追加 2 行 |

根因：`handle_bridge_with_storage_for_client` 的 `post_tool` 分支会调 `maybe_push_remedy`
→ `capture_baseline` → `capture_from_storage` → `append_snapshot`，
而该路径**只在 `spawn_async_remedy_scan` 上有 `cfg!(test)` 守卫**，直连的 `maybe_push_remedy` 没有；
`tests/hooks_integration.rs::test_phase84_multiclient_bridge_and_replay_bench_integration`
又未隔离快照账本路径 → 测试进程写进了生产基线账本（Phase 97 只隔离了 `tests/eagle_*` 系列，漏了这一个）。

修复：给该用例补齐 `AGENT_BODY_EAGLE_SNAPSHOTS` / `_EFFECTS` / `_INJECTIONS` 三账本隔离
（`common::env_lock()` 串行化），修复后复跑该二进制**生产账本零新增**，已复验。

> 结构性防线（不依赖逐个测试自觉）：即便将来再有测试漏隔离，`source="test"` 的行会被基线构造
> 直接排除，**污染不再影响劣化告警**——这正是打标治理相对「靠人工记得隔离」的增量价值。

### 6.5 已知边界（如实披露）

1. **生产真实因果数据尚未积累**：机制级随机实验**默认关闭**，本 Phase 交付的是「机制可用 + 口径正确 + 可复算」的实验装置；
   真实会话的 ① 随机化 ATE 需要在配置中显式开启实验并积累足够样本后才有意义，
   此前 CLI/Web 一律显示 `insufficient_data`（不拿 0 充数）。
2. **合成场景 ≠ 真实分布**：6.2 的验证证明的是「机制闸门按设计工作」，**不是**「guard 在真实工作负载下省了多少 token」——
   后者必须靠真实随机化样本回答，本 Phase 不做推断。
3. **② 反事实估算的可估面偏窄**：只有 `guard` 的大文件切片能给出非零字节估算；
   `distill` 的覆写与 shell 层 `rg/grep/find` 限流的输出长度**事前不可估**，一律记 0（纪律第 6 条已单列披露）。
   这意味着 ② 偏向只反映 guard，**不能代表三个机制的整体自估**。
4. **read_ledger 的「重叠裁剪」子效应依赖 guard 切片产物**，两者未完全解耦（纪律第 4 条）。
5. **85 行历史未打标快照仍参与基线**：其中可能含 Phase 98 之前的测试行——已无法逐行区分，
   如实保留并披露，**不冒充已清理**（这是本 Phase 唯一未清零的历史污染项）。

### 6.6 复现方式

```bash
# 一键质量门禁
make quality-gate && RUST_TEST_THREADS=1 cargo test --workspace

# 机制闸门实机端到端（37 项断言，隔离临时目录 + 真实二进制 + 真实账本）
python3 scripts/verify_mech_gate_e2e.py

# Web 面板真浏览器回归（第 15 步）
make verify-webui
```

---

## 七、Phase 99 预留（本 Phase 明确不做）

1. **watermark 动态水位**：本体侧只能观测到「提示注入」，**测不到 Agent 是否真的 `/compact`**，
   因果链在提示处断开；若要接入需先补「客户端压缩实况」回传通道。
2. **AOPCC 自愈**：关掉后 Agent 会**重复撞同一堵墙**——这是性能劣化，不是可延迟的「浪费」，
   与延迟臂的伦理前提冲突；若做只能走「诊断照常执行、处方延后投递」。
3. **per-agent 粒度守卫开关**（`token_guard`/`read_ledger`/`distill`/`outline` 改为按 Agent 生效）。
4. **净值账的 Agent 维度**（疗效账本 + 注入账本补 Agent 维度 —— 属表结构变更，单独评估）。
5. **多口径基线**（7d/30d 口径对比）与**基线跨 Agent 迁移**。
6. **净贡献的业务换算**（token → 成本/时间，须有可信换算率，不得凭空假设）。
7. **重复计量去重**（现结构下「同会话同指纹 pending 守卫」已使 after 窗天然不重叠，优先级最低）。
