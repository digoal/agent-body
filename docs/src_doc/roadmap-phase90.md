# Phase 90 — Eagle 效能画像与浪费点归因（Agent 本体的「成本自知」观测面）

**状态**：✅ 核心已落地（2026-11-30）
**前置**：Phase 86 Eagle 鹰眼 · Phase 87/88/89 活跃会话实时视图

---

## 一、终局推演：本体要给 Agent 什么？

Phase 87~89 解决的是「**看得见**」（谁在跑、谁最慢、哪里出错）。但对 agent-body 而言，看板不是终点——
**终局是让 Agent 自己受益：任务执行品质↑、token 消耗↓**。要实现这一点，观测必须从「给人看」升级为「给 Agent 用」。

**第一性原理：Agent 烧 token 的三个根源**

| 根源 | 机理 | 对应观测指标 | 对应处方 |
|---|---|---|---|
| **上下文膨胀** | 读了不该读的进了 context，每轮都要重复携带 | 单次输出字节 / token 估算、上下文水位、蒸馏率 | 大输出蒸馏、按行切片 |
| **重复劳动** | 同一目标反复读、失败反复重试、相似检索反复做 | 动作指纹重复次数、失败重试率、重复率 | ReadLedger 去重、本体索引检索 |
| **无记忆复用** | 每次任务从零开始，教训没沉淀成可召回资产 | 召回次数 / 命中率 / 零命中 | 先写记忆再召回、改用 Live 搜索 |

**Agent 品质低的三个根源**：loop 不收敛 · 上下文被噪声挤占 · 缺中途体检。

**由此得出本体该交付的四层观测面**（前三层对标数据库，第四层是本体独有的）：

| 层 | 数据库对标 | 本体实现 | 状态 |
|---|---|---|---|
| L1 会话态 | `v$session` | 活跃会话 + 状态 + 水位（Phase 87~89） | ✅ 已有 |
| L2 动作态 | `pg_stat_statements` | **动作指纹归因**（calls/errors/耗时/token/重复） | ✅ 本 Phase |
| L3 快照态 | AWR / perfinsight | **效能画像快照 + 基线偏差** | ⏳ Phase 91 预留 |
| L4 处方态 | （数据库没有） | **浪费点 → 可执行处方 → 回灌下一轮** | ✅ 本 Phase 产出处方，⏳ Phase 91 回灌 |

---

## 二、关键发现：三处数据链断点（Phase 90 的真正病因）

动手前先做了现网实测（`~/.agent-body/body.db` 只读查询），发现「只有信息没有洞察」并非 UI 问题，而是**数据链三处断裂**：

| # | 断点 | 现象 | 后果 | 修复 |
|---|---|---|---|---|
| 1 | **审计写入侧从不记录 token/字节** | `before_after_delta` 含 `out_bytes` 的行数 = **0** | Web 活跃会话的 Token 榜、Eagle 的 `total_est_tokens` **恒为 0** | MCP 调用写入侧补 `out_bytes` + `est_tokens`（复用 `benchmark::provenance::estimate_tokens` 统一估算器）；Eagle 适配器改为从 delta 读取 |
| 2 | **category 口径分裂** | 生产写 `category="tool_call"`，而 `web/sessions.rs` 按 `"mcp_call"` 统计 | `mcp_calls` / `hook_calls` **恒为 0**，「调用本体情况」无从观测 | 统一口径判定 `is_body_tool_call()` / `is_hook_event()`，并修正 `current_tool` 取值 |
| 3 | **本体自身行为被当成 Agent 行为** | 守护进程周期性 CLI 调用与 Agent 动作混在同一张表 | 洞察产出「守护进程心跳 = 重复浪费」的**噪音结论** | 引入**三作用域模型**：`action`（Agent 发起）/ `echo`（执行回声）/ `system`（本体自身），后者不进入 loop 分析 |

---

## 三、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | 审计写入侧记录 `out_bytes` / `est_tokens` | MCP 调用后 `before_after_delta` 含两字段 |
| 2 | `mcp_calls` / `hook_calls` 统计口径修正 | `is_body_tool_call()` / `is_hook_event()` 单元测试 |
| 3 | 三作用域模型正确分类 | `test_scope_classification` |
| 4 | 重复判定尊重时间窗（300s）且排除 pre/post 回声 | `test_repeat_detection_respects_time_window`、`test_echo_scope_not_counted_as_repeat` |
| 5 | 本体自身事件不进入 loop 画像 | `test_system_events_excluded_from_loop_profile` |
| 6 | 零命中召回产生浪费点 | `test_zero_hit_recall_produces_waste_point` |
| 7 | 两套 token 口径分列且标注禁止相加 | `test_token_ledger_uses_audited_and_ledger_bases_separately` |
| 8 | CLI `agent-body audit eagle efficiency` 双模式可用 | 手工执行（真实库） |
| 9 | MCP `body_audit_query(view="efficiency")` 可用 | JSON-RPC 实调 |
| 10 | Web `/api/v1/eagle/efficiency` + 面板渲染 | Playwright 真浏览器截图 |
| 11 | 零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（43） | `evolution_manifest.py --check` |
| 12 | 全量测试无回归 | `cargo test --workspace`（410 lib passed / 0 failed，全量套件 exit 0）|

---

## 四、核心设计

### 4.1 数据结构（`src/audit/eagle/efficiency.rs`）

```rust
pub struct EfficiencyProfile {
    pub agent_id: String,
    pub window: String,
    pub generated_at: String,
    pub total_events: u64,      // Agent 动作事件数
    pub system_events: u64,     // 被排除的本体自身/外围事件数
    pub active_sessions: Vec<ActiveSessionBrief>,  // 当前活跃会话（v$session 对标）
    pub token: TokenLedger,     // 两套口径分列
    pub loop_profile: LoopProfile,
    pub context: ContextQuality,
    pub body: BodyDependence,
    pub fingerprints: Vec<ActionFingerprint>,  // pg_stat_statements 风格
    pub waste_points: Vec<WastePoint>,         // 浪费点 Top-N（含处方）
    pub prescriptions: Vec<String>,             // 去重后的可执行处方
}
```

**Token 账口径纪律**（`basis_note` 字段显式声明，**禁止跨口径相加**）：

| 口径 | 字段 | 含义 |
|---|---|---|
| 审计事件口径 | `audited_out_bytes` / `audited_est_tokens` | 真实输出字节 / 统一估算器 token（Phase 90 起写入侧记录） |
| 有效性账本口径 | `ledger_baseline_tokens` / `ledger_body_tokens` / `ledger_saved_tokens` | `effectiveness_ledger`：规则假设的裸奔基线 vs 本体实际输出 vs 差额 |

### 4.2 三作用域模型

```rust
pub enum Scope { Action, Echo, System }

pub fn scope_of(category: &str) -> Scope {
    match category {
        "tool_call" | "mcp_call" | "hook_pre_guard" | "hook_pre_token_guard"
        | "memory_recall" | "llm_turn" | "llm" | "planner_turn" | "skill_read" | "checkpoint"
            => Scope::Action,          // Agent 发起的动作
        "hook_post_exec" | "hook_post_recovery" => Scope::Echo,   // 执行回声
        _ => Scope::System,                                          // 本体自身 / 外围
    }
}
```

### 4.3 浪费点规则（每条 = 归因 + 证据 + 处方）

| kind | 触发 | severity | 处方 |
|---|---|---|---|
| `repeat_call` | 同一会话同一目标在 **300s** 窗口内被再次发起 | critical（≥3 次）/ warn | 改用本体索引检索或按行切片，避免重复载入上下文 |
| `retry_after_failure` | 同一目标失败后在时间窗内被重试 | critical | 先定位失败根因再重试；依赖乐观直通与 AOPCC 自愈处方 |
| `zero_hit_recall` | 记忆召回零命中 ≥ 2 次 | warn | 召回为空时改用 Live 文件搜索 / 资产检索，或先写记忆再召回 |
| `large_output` | 单次工具输出 ≥ 16KB | warn | 启用 distill 蒸馏或按行切片 |
| `slow_fingerprint` | 动作指纹 P95 耗时 ≥ 5s | warn | 下钻慢查询明细，优先优化最慢路径 |
| `low_body_dependence` | Agent 动作 ≥ 20 且本体调用占比 < 15% | info | 检索/记忆/事实类动作优先走本体，既省 token 又能复用资产 |

### 4.4 低开销

- 画像走 DB 侧审计事件（`IN_AGENT` 域）+ `effectiveness_ledger` 汇总，**不读 transcript 文件**；
- 窗口过滤在应用层二次执行（底层 provider 仅对 `24h/7d/30d/all` 下推时间条件）；
- 只读聚合，不写任何表、不改配置、不阻断动作。

---

## 五、落地清单

| 文件 | 变更说明 |
|---|---|
| `src/audit/eagle/efficiency.rs` | **新建**：6 个对外结构体 + 三作用域模型 + 画像聚合 + 8 个单元测试 |
| `src/audit/eagle/mod.rs` | 注册 `efficiency` 模块 |
| `src/api/mcp_tools/mod.rs` | **补链**：MCP 调用审计写入 `out_bytes` + `est_tokens` |
| `src/audit/eagle/adapters.rs` | 适配器从 delta 读取真实字节/token；Hook 分类扩展到 `hook_pre_token_guard` / `hook_post_recovery` |
| `src/web/sessions.rs` | **口径归一**：`is_body_tool_call()` / `is_hook_event()`；`mcp_calls` / `hook_calls` / `current_tool` 修正 |
| `src/web/server.rs` | 新增只读端点 `GET /api/v1/eagle/efficiency` |
| `src/cli_args.rs` | 新增 `EagleCommands::Efficiency { agent_id, window, top_n, json }` |
| `src/cli_handlers/governance/audit.rs` | 实现 Efficiency arm（Token 账 / Loop / Context / 指纹表 / 浪费点处方 双模式） |
| `src/api/mcp_tools/body_handlers.rs` | `body_audit_query` 新增 `view="efficiency"` 分支 |
| `src/api/mcp_schemas_ops.rs` | `body_audit_query` schema 补 `view` / `agent_id` / `mode` / `top_n`（此前 `view` 未在 schema 中声明） |
| `src/web/assets/index.html` | 鹰眼面板新增「🧮 效能画像」按钮 |
| `src/web/assets/js/04_demo_bench_audit.js` | 新增 `loadEagleEfficiency()`（KPI / 双口径 Token 账 / Context 质量 / 浪费点处方卡 / 动作指纹表 / JSON 抽屉） |
| `docs/src_doc/roadmap-phase90.md` | 本文件 |
| `ISSUE.md` / `EVOLUTION_GUIDE.md` / `docs/README.md` | 问题 61 追加 Phase 90 小节；Tier-0 活跃路线图指向本文件 |
| `docs/manual/08-web-dashboard.md` / `03-cli-reference.md` / `04-mcp-integration.md` | 补登效能画像端点 / CLI / MCP |
| `user_feedback.md` | 新增 `REQ-26`（鹰眼观测面需覆盖 token / loop / 本体依赖） |

---

## 六、关键约束

- 零新增 SQLite 表（28 张不变）、零新增 Cargo 依赖、MCP 顶层工具维持 43
- 结论全部确定性可复算（无 LLM-as-judge），**只读不改**
- 口径分列、显式标注，禁止把不同 token 口径混算
- `evolution_manifest.py --check` 0 drift

---

## 七、Phase 91 预留方向（终局闭环）

1. **处方回灌**：浪费点处方经 `hooks/bridge.rs::append_rx_cache` 注入下一轮上下文（PreInvocation 通道已就绪，缺的是 Eagle → rx_cache 的写入者）；
2. **经验沉淀**：浪费点结论写入 `memories`（`type=experience`，带 `source_agent` + 症状/证据/处方），让 `body_brief` 的记忆段召回；
3. **画像快照与基线偏差**（perfinsight 化）：周期落快照，本期画像 vs 上期画像 vs 同类 Agent 基线，偏离即告警；
4. **per-agent 守卫开关**：现有守卫只有全局布尔 + 环境变量热覆盖，补到 agent 粒度。
