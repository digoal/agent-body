# Phase 89 — 活跃会话实时视图：会话维度 Top-N 排行 + 实时洞察诊断

**状态**：✅ 核心已落地（2026-11-30）
**前置**：Phase 87 Active Session Live View · Phase 88 pg_stat_statements 慢工具 Top-N

---

## 一、动机与终局推演

Phase 87 解决了「**谁在跑**」（`pg_stat_activity` 视角），Phase 88 解决了「**工具/Agent 维度谁慢**」（`pg_stat_statements` 视角），但两者都留下了同一个缺口：

> **会话维度仍然只是一张平铺的卡片列表——没有排名，没有结论。**

用户反馈原话：*「webui 中活跃会话实时视图只是列出了信息，没有 top-N 没有洞察」*。

数据库世界里，`pg_stat_activity` 只回答"谁在跑"，而 AWR / perfinsight 才回答"谁跑得慢、哪里在出错、现在该做什么"。Agent Body 要走到终局，实时视图必须补上第三块拼图：

1. **排行（Top-N）**：把平铺列表变成可比对的榜单——谁最慢、谁最忙、哪里在报错、谁卡住了、谁在烧上下文；
2. **洞察（Insight）**：从统计指标里**确定性推导**结论，并给出可执行的处置处方（而非让模型临场发挥）；
3. **健康分（Health Score）**：一个公开可复算的总体体检分，扣分项逐条列出。

设计原则沿用 `src/audit/eagle/rules.rs` 的 R1~R7 风格（`rule_id` / `severity` / `title` / `evidence` / `prescription`）与三项公开评分风格（`formula` + `deductions`）：**结论必须可复算、可审计、无 LLM-as-judge**。

---

## 二、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | `SessionDashboard` 含 5 个排行榜 + 洞察列表 + 健康分 | `test_build_session_dashboard_end_to_end` |
| 2 | 排行五维度榜首取值正确 | `test_rankings_pick_correct_leader_per_dim` |
| 3 | 洞察规则 S1~S8 各自可触发、且不误报 | `test_insight_s1~s8` 共 8 个测试 |
| 4 | 健康分公式与扣分明细可复算 | `test_health_score_deductions_are_reproducible` |
| 5 | `GET /api/v1/sessions/dashboard` 返回 200 且结构完整 | Playwright E2E 第 10 步 |
| 6 | SSE snapshot 携带 dashboard，且每 ~5s 推送一次更新（**零新增 SQL**） | `src/web/session_api.rs` + E2E |
| 7 | Web UI 顶部渲染 KPI 行 + 排行维度 Tab + 洞察卡片 | Playwright 真浏览器 |
| 8 | CLI `agent-body body dashboard` 表格 + `--json` 双模式 | 手工执行 |
| 9 | MCP `body_state action="dashboard"` 可用 | schema enum 含 `dashboard` + handler 分支 |
| 10 | 零新增 SQLite 表 / Cargo 依赖 / MCP 工具（维持 43） | `evolution_manifest.py --check` |
| 11 | 存量 architecture drift 归零（`docs/README.md` 活跃路线图指向） | `evolution_manifest.py --check` 0 drift |
| 12 | 全量测试无回归；生产文件均 ≤1000 行 | `cargo test --workspace`（401 passed / 0 failed，基线 386 → +15）+ `make lint-hygiene` |

---

## 三、核心设计

### 3.1 数据结构（`src/web/session_insights.rs`）

```rust
pub struct SessionRankEntry {   // 排行条目（一个会话在某维度上的排名）
    pub rank: u32,
    pub session_id: String,
    pub agent_id: String,
    pub client: String,
    pub status: String,          // active | idle | error
    pub metric_value: f64,       // 该维度主指标
    pub metric_label: String,    // "P95 耗时" / "事件数" / "失败数" / "静默时长" / "Token 估算"
    pub event_count: u64,
    pub mcp_calls: u64,
    pub error_count: u64,
    pub p95_elapsed_ms: f64,
    pub est_tokens: u64,
    pub idle_secs: u64,          // Phase 89 新增：距最近事件的静默时长
    pub elapsed_secs: u64,
    pub slowest_tool: Option<String>,
    pub watermark: String,
}

pub struct SessionRankBoard {    // 单维度 Top-N 榜单
    pub dim: String,             // slowest | busiest | errors | stalled | tokens
    pub label: String,
    pub metric_unit: String,
    pub entries: Vec<SessionRankEntry>,
}

pub struct SessionInsight {      // 对齐 eagle::Finding
    pub rule_id: String,         // S0 ~ S8
    pub severity: String,        // critical | warn | info
    pub title: String,
    pub evidence: String,        // 带数字的证据
    pub prescription: String,    // 处置处方
    pub scope: String,           // session | agent | tool | global
    pub refs: Vec<String>,
}

pub struct SessionHealthScore {  // 对齐 eagle::ScoreBreakdown
    pub score: u8,
    pub formula: String,
    pub deductions: Vec<String>,
}

pub struct SessionDashboard {
    pub window_secs: u64,
    pub generated_at: String,
    pub total_sessions: u64,
    pub active_sessions: u64,
    pub idle_sessions: u64,
    pub error_sessions: u64,
    pub stalled_sessions: u64,
    pub total_events: u64,
    pub total_errors: u64,
    pub health: SessionHealthScore,
    pub rankings: Vec<SessionRankBoard>,
    pub insights: Vec<SessionInsight>,
}
```

### 3.2 排行维度

| dim | 排序依据 | 回答的问题 |
|---|---|---|
| `slowest` | `p95_elapsed_ms` 降序 | 谁跑得慢 |
| `busiest` | `event_count` 降序（同值比 `mcp_calls`） | 谁最忙 |
| `errors` | `error_count` 降序 | 哪里在报错 |
| `stalled` | `idle_secs` 降序 | 谁卡住了 / 疑似僵尸 |
| `tokens` | `est_tokens` 降序 | 谁在烧上下文 |

排序并列时以 `event_count` 与 `session_id` 兜底，保证**同输入同输出**（可复现）。

### 3.3 洞察规则 S0~S8

| ID | 标题 | 触发条件 | severity | 处方要点 |
|---|---|---|---|---|
| S0 | 当前窗口无活跃会话 | 窗口内无任何会话 | info | 确认客户端已接入 MCP/Hook，或放宽统计窗口 |
| S1 | 会话停滞疑似阻塞 | `idle_secs ≥ max(30, 窗口/2)` | warn | 检查最后一步工具是否阻塞或等待外部输入 |
| S2 | 单工具耗时高度集中 | 单工具占总耗时 ≥ 40% 且全局总耗时 ≥ 200ms | warn | 优先优化或替换该工具调用路径 |
| S3 | 错误集中于某 Agent | 某 Agent 错误率 ≥ 30% 且错误数 ≥ 3 | critical | 检查该 Agent 的调用入参与依赖服务可用性 |
| S4 | 上下文水位告警 | Emergency 水位会话 ≥ 1（Compact ≥ 2 降级为 warn） | critical | 立即触发上下文压缩/蒸馏 |
| S5 | 延迟趋势恶化 | Agent 后半段 P95 较前半段恶化 ≥ 15% **且样本 ≥ 6 且绝对劣化 ≥ 10ms** | warn | 对比劣化时刻的变更与依赖版本 |
| S6 | SubAgent 扇出 | 单父会话挂载 ≥ 3 个子会话 | info | 关注扇出带来的上下文膨胀与锁竞争 |
| S7 | 长时会话持续运行 | `elapsed ≥ 1800s` 且事件数 ≥ 20 | info | 长跑任务分段执行并打 checkpoint |
| S8 | 会话吞吐偏低 | 事件数 ≥ 5 且平均事件间隔 ≥ 10s | info | 检查是否在等待人工确认或长耗时网络 |

阈值集中在 `SessionInsightThresholds::default()`，可一处调整、全局生效。

### 3.4 健康分（公开可复算）

```
score = 100
  - min(40, 全局错误率%)
  - min(20, 停滞会话数 × 10)
  - min(20, Emergency 水位数 × 15)
  - min(20, 延迟恶化 Agent 数 × 10)
```

`formula` 字段写死上式，`deductions[]` 逐条列出实际扣分项（前端以 tooltip 呈现）。

### 3.5 低开销设计（关键）

SSE 每 500ms 已经全量拉取一次 `audit_events`。Phase 89 **不新增任何 SQL 查询**：

- `src/web/sessions.rs` 拆出 `fetch_window_events()` + `aggregate_session_rows()` 两层，`build_active_sessions()` 签名保持不变；
- `build_session_dashboard_from_rows()` 直接复用同一批已聚合的会话行与事件；
- SSE 每 10 个 tick（≈5s）才计算一次仪表盘并下发 `{"type":"dashboard"}` 消息，快照消息内也附带一份；
- `GET /api/v1/sessions/dashboard` 仅供 CLI/MCP 与 Web 手动刷新使用。

---

## 四、落地清单

| 文件 | 变更说明 |
|---|---|
| `src/web/sessions.rs` | 拆出 `fetch_window_events()` / `aggregate_session_rows()`；`ActiveSessionRow` 新增 `idle_secs`、`avg_gap_secs`；共享 helper 提为 `pub(crate)` |
| **新建** `src/web/session_insights.rs` | 6 个对外结构体 + 阈值表 + 排行/洞察/健康分纯函数 + 13 个单元测试 |
| **新建** `src/web/session_api.rs` | 从 `server.rs` 迁入 `handle_sessions_active` / `handle_sessions_statements` / `handle_sessions_stream`（`server.rs` 生产代码已 997 行，逼近 1000 行红线）；新增 `handle_sessions_dashboard`；SSE 附带 dashboard 推送 |
| `src/web/mod.rs` | 新增 `pub mod session_api;` `pub mod session_insights;` |
| `src/web/server.rs` | SSE 分派改指新模块；路由表新增 `/api/v1/sessions/dashboard`（997 → 808 行） |
| `src/cli_args.rs` | 新增 `BodyCommands::Dashboard { ttl_secs, top_n, json }` |
| `src/cli_handlers/governance/body.rs` | 实现 `Dashboard` arm（健康分 + 5 榜 + 洞察，表格/JSON 双模式） |
| `src/api/mcp_tools/body_handlers.rs` | `body_state` 增加 `"dashboard"` arm |
| `src/api/mcp_schemas_ops.rs` | `action` enum 加入 `"dashboard"`；`ttl_secs` / `top_n` 描述同步 |
| `src/web/assets/index.html` | `view-sessions` 顶部新增 Phase 89 面板（KPI 行 / 维度 Tab / 排行表 / 洞察列表 / JSON 抽屉） |
| `src/web/assets/js/06_active_sessions.js` | 新增 `renderDashboard()` 等 8 个函数、SSE `dashboard` 消息处理、Top-N 下拉与降级轮询 |
| `src/web/assets/style.css` | 新增 `.rank-tabs` / `.insight-*` / `.dashboard-section` 等样式；**补齐历史遗留缺失类** `.c-red` / `.badge-danger` / `.muted` / `.mb-6` / `.ml-6` |
| `scripts/verify_webui_e2e.py` | 新增第 10 步「活跃会话实时视图」断言；注入 `audit_events` 种子数据；步骤编号 9 → 10 |
| `docs/src_doc/roadmap-phase89.md` | 本文件 |
| `ISSUE.md` / `EVOLUTION_GUIDE.md` / `docs/README.md` | 问题 61 追加 Phase 89 小节；Tier-0 活跃路线图指向本文件（顺带修复 `docs/README.md` 存量漂移） |
| `docs/manual/08-web-dashboard.md` | 新增 Phase 89 段（HTTP 端点 / 字段 / Web UI / CLI / MCP） |
| `docs/manual/03-cli-reference.md` | 补登 `body dashboard`（并补登此前遗漏的 `body sessions` / `body statements`） |
| `docs/manual/04-mcp-integration.md` | 补登 `body_state action="dashboard"`（并补登 `sessions` / `statements`） |
| `user_feedback.md` | 新增 `REQ-25`「活跃会话实时视图缺 Top-N 与洞察」 |

---

## 五、连带修正的两处真实缺陷

1. **Phase 87 状态判定倒置**：原逻辑为 `secs_since_last < 5 && last.outcome != "success"` 才判为 `Active`，导致**正在成功推进的会话被误判为 `idle`**，绿色活跃态在真实运行中几乎不出现（KPI 常驻"活跃 0"）。改为"5s 内有心跳即活跃"，并补 2 项回归测试（`test_active_session_with_recent_success_is_active` / `test_active_session_without_recent_event_is_idle`）。
2. **窗口外历史事件污染**：底层 provider 仅对 `24h/7d/30d` 下推时间窗口，`60s` 这类窗口不会进入 SQL 条件，因此拉回的事件混有窗口外历史记录。仪表盘对工具/Agent 维度的聚合改为**按时间戳二次过滤**（与 `build_statements_report` 同口径），并补专项测试 `test_dashboard_ignores_events_outside_window`。

---

## 六、关键约束

- **零新增 SQLite 表**（维持 28 张）
- **零新增 Cargo 依赖**、前端零新增 JS 依赖（原生 JS + CSS）
- **MCP 工具数维持 43**（`body_state` 扩展 action，非新工具）
- 所有 Web 端点为只读 `GET`
- 结论全部确定性可复算，**无 LLM-as-judge**，不自动改配置、不写告警记忆
- `evolution_manifest.py --check` 必须 0 drift

---

## 七、Phase 90 预留方向

- 水位告警联动：Emergency 水位自动写入长期告警记忆（Phase 88 已预留）
- Perfinsight 跨 Agent 对比面板（类 Oracle AWR 的跨快照 delta）
- 工具级慢查询 EXPLAIN（`tool_key` → 对应 source code 链接）
- 排行基线对比：本期排行 vs 上一周期排行的位次变化（delta ranking）
