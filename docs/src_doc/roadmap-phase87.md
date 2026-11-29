# Phase 87 规划 — 活跃会话实时可视化 (Active Session Live View · ISSUE #61)

> 状态：**✅ 核心已落地（2026-11-29）**。上游依赖：Phase 85 `agent_id` 稳定标识、Phase 86 `EagleEvent` 统一会话事件模型。

---

## 0. 需求原文与拆解

> 61. WEB UI 中增加 Agent 使用 agent-body 的实时可视化，只显示当前在线的 Agent 及 SubAgent；
> 如果可以的话应该拿到 Agent 的唯一标识 + 会话 ID + SubAgent ID，然后可视化地显示 Agent 的活跃会话，以及调用 agent-body 的串流要显示出来。
> 当然了，该功能的一等公民也都要对齐。
> 我的思路来自于数据库的活跃会话视图。先可视化活跃会话。
> 未来还可考虑会话统计，这个可参考数据库的 perfinsight 设计。
> 活跃会话可视化的元数据可参考 `pg_stat_statements` 的设计或 Oracle `v$session`。
> 关键是可视化，要形象、美观、解释性强。

| 关键词 | 解读 | 对应设计锚点 |
|---|---|---|
| **当前在线的 Agent 及 SubAgent** | 只看"活"的：当前 body 进程服务期内 hook/Mcp 有调用的会话 | 心跳 + 最近 N 秒内有事件即为 active |
| **唯一标识 + 会话 ID + SubAgent ID** | Phase 85 `agent_id`、`session_id`、`parent_session_id`（subagent 感知） | 从审计事件、`AuditEventRecord` 中读取 |
| **调用 agent-body 的串流** | MCP 工具调用流、Hook 注入流 —— 类似 `SHOW PROCESSLIST` + 实时事件流 | SSE 长连接推送最新审计事件 |
| **数据库活跃会话视图** | 类比 `pg_stat_activity` / `v$session`：每行一个会话，列出状态、当前动作、等待事件、耗时 | `ActiveSessionRow` 数据模型 |
| **pg_stat_statements / perfinsight** | 未来演进（Phase 88+）：会话统计聚合、慢工具 Top-N、跨会话 P95 趋势 | 本 Phase 预留接口，不实施 |
| **形象、美观、解释性强** | Web UI 卡片/表格 + 颜色编码 + 工具图标 + 实时刷新动画 | 前端纯静态 HTML+JS，嵌入 `index.html` |

---

## 1. 终局推演与 GAP

**终局**：打开 agent-body Web UI（`http://localhost:8765`），首页有一块"活跃会话"面板——就像 DBA 盯着 `pg_stat_activity` 那一眼：

- 一行一个会话（包含 SubAgent），列出 `agent_id`、`session_id`、客户端类型、当前正在干什么（最后一条审计事件）、已持续多久、调用了多少次 MCP/Hook、当前 Token 水位。
- 颜色编码：绿色=空闲等待、橙色=工具调用中、红色=连续错误或高水位警告。
- 实时：页面无需手动刷新，后端 SSE 推送增量事件，前端追加到对应会话行的"串流日志"里。
- SubAgent 树：有父子层级关系（`parent_session_id`），可折叠展开，就像进程树。

**现状资产（已实测，不是纸面）**

| 资产 | 现状 | Phase 87 可用度 |
|---|---|---|
| `AuditEventRecord` | SQLite `audit_events` 表，每次 MCP/Hook 调用实时写入，含 `session_id`、`actor_kind`、`source_channel`、`action`、`outcome`、`elapsed_us`、`created_at` | ✅ 高，主数据源 |
| `agent_id` (Phase 85) | `agt-<16hex>` 派生式稳定 ID，经所有 Hook/MCP 入口注入审计事件 | ✅ 高，会话归属 |
| `EagleEvent` (Phase 86) | 统一事件模型，含 `kind`/`ok`/`est_tokens`/`context_tokens`/`elapsed_us` | ✅ 中，可复用解析逻辑 |
| `GET /api/v1/status` | 已有 `active_processes_count` / `active_locks_count` / `memory_items_count` | ✅ 可扩展 |
| `ActiveProcessRecord` | PID、command、listening_ports、cpu_pct、mem_bytes | ✅ 可关联展示 |
| **SSE / WebSocket** | 现有 Web Server 是纯同步 HTTP；**无流式推送能力** | ❌ 缺口，需实现 SSE |
| **`parent_session_id`** | 现有 `audit_events` 无父会话字段 | ❌ 缺口，需约定注入方式 |
| **"活跃"判定** | 无在线/离线判定逻辑 | ❌ 缺口，需定义心跳窗口 |
| **前端 UI 组件** | `index.html` 现有拓扑图、内存查看等静态页面，无实时面板 | ⚠️ 需扩展 |

**GAP 汇总**

1. **服务端**：缺少 SSE 长连接推送机制（增量审计事件流）。
2. **数据模型**：`AuditEventRecord` 缺少 `parent_session_id`；无活跃会话聚合视图 API。
3. **业务逻辑**：无"活跃会话"判定（心跳窗口 + 离线清退）。
4. **前端**：缺少实时面板、会话行卡片、颜色编码、SubAgent 树组件。

---

## 2. 产品边界

| 做（Phase 87） | 不做（边界） | 不做部分如何处理 |
|---|---|---|
| 实时活跃会话面板（SSE 推送） | WebSocket 双向通信 | SSE 单向推送已足够；双向留给未来 |
| `ActiveSessionRow` 聚合视图 API `GET /api/v1/sessions/active` | 修改审计事件写入路径 | `parent_session_id` 以 JSON `before_after_delta` 携带，不改表结构 |
| SubAgent 父子树（前端可折叠） | 跨机多 body 汇聚 | 本机视角，跨机由 Mesh 层处理 |
| 颜色编码、工具图标、水位指示器 | 完整 perfinsight 统计（慢工具 Top-N、P95 趋势） | Phase 88+ 实现 |
| 一等公民对齐（CLI `body sessions active`、MCP `body_state action=sessions`） | 新增第 44 个 MCP 工具 | 复用 `body_state` action 参数 |
| `agent-body body sessions active` CLI 子命令 | 修改 `agent_id` 派生逻辑 | 沿用 Phase 85 现有实现 |

---

## 3. 方案对比

### 3.1 SSE 推送方案

| 方案 | 做法 | 优 | 劣 |
|---|---|---|---|
| A 轮询（前端每 2s 拉一次） | `GET /api/v1/sessions/active` 返回快照 | 实现最简，零改 HTTP 层 | 有 2s 延迟感，大量并发轮询压 SQLite |
| **B SSE 长连接（推荐）** | `GET /api/v1/sessions/stream` 返回 `text/event-stream`，服务端每隔 500ms 检查新事件推送 | 实时感强，连接少 | 现有同步 HTTP Server 需支持分块传输 |
| C WebSocket | 全双工 | 过度设计 | 实现复杂，依赖 async runtime |

**推荐 B**：用 HTTP chunked + `text/event-stream`，同步循环写 `data: {json}\n\n`，客户端断开时服务端自动退出写循环，改动量可控。

### 3.2 活跃会话判定

| 方案 | 做法 | 推荐 |
|---|---|---|
| A 时间窗口 | 最近 60s 内有审计事件的 `session_id` 视为 active | ✅ 推荐，简单可靠 |
| B 心跳信号 | Agent 侧周期写入 keep-alive 事件 | 需改 Hook 侧，成本高 |

取 **A**：`SELECT DISTINCT session_id FROM audit_events WHERE created_at >= now()-60s`，窗口可配置（`[web] active_session_ttl_secs`）。

### 3.3 `parent_session_id` 注入

**不改 `audit_events` 表结构**（符合零膨胀约束）：

- `before_after_delta` JSON 中约定写入 `{"parent_session_id": "xxx"}`（已有 `agent_id` 的先例）。
- `SessionRow` 聚合时从最近一条 delta 中解析 `parent_session_id`；无则为根会话。
- SubAgent 感知：Antigravity 在触发 `invoke_subagent` 时 `session_id` 已不同，`parent_session_id` 即调用方的 `session_id`，由 PreInvocation Hook 注入。

### 3.4 前端实现

- **不引入新 JS 框架**：纯原生 JS + CSS，嵌入现有 `src/web/assets/` 下的 `index.html` 和 `style.css`。
- 新增 `src/web/assets/js/active_sessions.js`（约 200 行）：EventSource 连接、DOM 渲染、颜色逻辑。
- 卡片布局：每个根会话一张卡片，SubAgent 缩进嵌套，类似 `htop` 进程树。

---

## 4. 详细设计

### 4.1 数据模型：`ActiveSessionRow`

```text
ActiveSessionRow {
  agent_id:          String,         // Phase 85 agt-<16hex>
  session_id:        String,         // 当前会话
  parent_session_id: Option<String>, // SubAgent 时有值
  client:            String,         // agy / claude / cursor / codex / hermes
  status:            SessionStatus,  // Active | Idle | Error
  current_action:    String,         // 最后一条审计事件的 action 字段
  current_tool:      Option<String>, // 若在工具调用中：工具名
  source_channel:    String,         // mcp / hook / cli / web
  started_at:        String,         // 会话第一条事件时间（ISO-8601）
  last_event_at:     String,         // 最后一条事件时间
  elapsed_secs:      u64,            // 距第一条事件已过秒数
  event_count:       u64,            // 本活跃窗口内事件数
  mcp_calls:         u64,            // source_channel=mcp 的调用数
  hook_calls:        u64,            // source_channel=hook 的调用数
  error_count:       u64,            // outcome!=success 的次数
  est_tokens:        u64,            // 本会话 est_tokens 累计（从 Eagle 派生）
  watermark:         WatermarkLevel, // Normal / Compact / Emergency（来自 token_audit）
}

SessionStatus ∈ { Active, Idle, Error }
WatermarkLevel ∈ { Normal, Compact, Emergency, Unknown }
```

### 4.2 服务端端点

#### 快照端点（无状态）
```
GET /api/v1/sessions/active?ttl_secs=60&limit=50
→ { sessions: [ActiveSessionRow], generated_at, body_id }
```

#### SSE 流端点
```
GET /api/v1/sessions/stream
→ Content-Type: text/event-stream

event: snapshot
data: { sessions: [...], ts: "..." }

event: delta
data: { session_id: "...", patch: { last_event_at, current_action, ... } }

event: gone
data: { session_id: "..." }   // 超过 TTL 离线
```

流的写入逻辑（服务端）：
1. 建立连接时，立即发一次 `snapshot` 全量。
2. 每 500ms 重新查询 `audit_events`，计算增量 diff：
   - 新会话 → `snapshot`（追加行）
   - 已有会话有新事件 → `delta`
   - 超过 TTL 无事件 → `gone`
3. 写入失败（客户端断开）时 break，释放线程。

#### MCP 复用（`body_state`）
```
body_state action=sessions
→ { active_sessions: [ActiveSessionRow] }  // 增加到 body_state 的输出字段
```

#### CLI 子命令
```
agent-body body sessions active [--ttl 60] [--json]
agent-body body sessions active --watch   // 类似 watch -n1，每秒刷新
```

### 4.3 颜色编码规则（前端）

| 条件 | 颜色 | 说明 |
|---|---|---|
| `status=Active` + `watermark=Normal` | 🟢 绿色 | 正常工作中 |
| `status=Active` + `watermark=Compact` | 🟡 橙黄 | Token 趋紧，注意 |
| `status=Active` + `watermark=Emergency` | 🔴 红色 | Token 告急 |
| `status=Idle`（无活跃工具调用） | ⚪ 灰色 | 等待下一条指令 |
| `error_count >= 3` | 🔴 红色边框 | 连续错误告警 |
| SubAgent | 缩进 + 淡色背景 | 层级感 |

### 4.4 前端串流日志（Call Stream）

每个会话卡片可展开"串流日志"区域，实时追加：

```
[14:32:01] 🔧 tool:run_command  ✅  2.3s
[14:32:03] 🧠 mcp:body_memory_search  ✅  45ms  hits=3
[14:32:08] 🔧 tool:write_file  ✅  1.1s
[14:32:09] 🔗 hook:PostInvocation  ✅  12ms
```

图标映射：
- `llm_turn` → 💬
- `tool` → 🔧
- `mcp` → 🧠
- `hook` → 🔗
- `a2a` → 🤝
- `memory_recall` → 📖

### 4.5 一等公民对齐清单

| 维度 | 落地内容 |
|---|---|
| **MCP** | `body_state(action="sessions")` 返回 `active_sessions` 字段（零新增工具） |
| **CLI** | `agent-body body sessions active [--json] [--watch]` |
| **Web API** | `GET /api/v1/sessions/active`（快照）+ `GET /api/v1/sessions/stream`（SSE） |
| **Web UI** | `index.html` 新增"活跃会话"Tab，调用 SSE 流 |
| **测试** | `src/web/tests.rs` 增加 `test_active_sessions_snapshot` + `test_session_ttl_eviction` |
| **手册** | `docs/manual/` 对应卷新增"活跃会话视图"小节 |
| **evolution_manifest.py** | 注册新端点 `GET /api/v1/sessions/active`、`/api/v1/sessions/stream`，确认工具数量不变 |

---

## 5. 实施路线图（三里程碑）

### M1 · 数据与 API（约 1~2 天）

**目标**：后端能返回正确的活跃会话快照，单测通过。

- [ ] `src/web/sessions.rs`：`ActiveSessionRow`、`SessionStatus`、`WatermarkLevel`；`build_active_sessions(storage, ttl_secs)` 函数（查 `audit_events`，聚合字段）。
- [ ] `GET /api/v1/sessions/active` 路由注册，`src/web/server.rs` 增加分发逻辑。
- [ ] `body_state` action 枚举扩展 `sessions`，返回 `active_sessions` 字段（`src/mcp/body_state.rs`）。
- [ ] `agent-body body sessions active` CLI 子命令（`src/cli/body_cmd.rs`）。
- [ ] 单测：`test_active_sessions_snapshot`、`test_session_ttl_eviction`（插 mock 审计事件验查询）。
- [ ] `parent_session_id` 注入协议文档化（`docs/src_doc/active-session-parent-convention.md`）。

**验收门禁 M1**：
```bash
agent-body body sessions active --json | jq '.[] | {agent_id, session_id, status}'
# 至少显示当前正在运行的会话；单测全绿。
```

### M2 · SSE 推送（约 1 天）

**目标**：Web UI 能接收实时增量事件。

- [ ] `src/web/http.rs` / `server.rs`：增加 `chunked + text/event-stream` 写循环支持；实现 `handle_sessions_stream`（500ms 轮询 diff → 推 `snapshot/delta/gone`）。
- [ ] `GET /api/v1/sessions/stream` 路由。
- [ ] 集成测试（命令行 `curl -N http://localhost:8765/api/v1/sessions/stream`，5s 内收到 `snapshot` 事件）。

**验收门禁 M2**：
```bash
curl -s -N -H "X-Body-Token: $(agent-body config show | jq -r .web.token)" \
  http://localhost:8765/api/v1/sessions/stream &
# 在另一个终端触发一次 body_memory_search，观察 SSE 流出现 delta 事件。
```

### M3 · 前端面板 + 一等公民完整对齐（约 1~2 天）

**目标**：Web UI 活跃会话 Tab 上线，全部一等公民对齐，手册更新。

- [ ] `src/web/assets/js/active_sessions.js`：EventSource 连接、`ActiveSession` 状态管理、DOM 卡片渲染、颜色规则、SubAgent 折叠树、串流日志区域。
- [ ] `src/web/assets/index.html`：新增"Sessions"Tab，引入 `active_sessions.js`。
- [ ] `src/web/assets/style.css`：会话卡片、颜色编码、串流日志样式。
- [ ] `docs/manual/` 新增"活跃会话视图"小节（截图 or ASCII 图示）。
- [ ] `scripts/evolution_manifest.py`：Check 注册新端点、确认 MCP 工具数不变、确认无孤立模块。
- [ ] CI：`cargo test`（含新单测）+ `evolution_manifest.py` 全绿。

**验收门禁 M3**：
1. 浏览器打开 `http://localhost:8765`，Sessions Tab 能看到活跃会话卡片（有 `agent_id`）。
2. 触发一次 MCP 工具调用，5s 内卡片串流日志追加新行，无手动刷新。
3. 60s 无调用，卡片自动消失（`gone` 事件）。
4. `agent-body body sessions active` CLI 输出与 Web API 数据一致。
5. `body_state(action="sessions")` MCP 返回 `active_sessions` 非空。
6. 所有单测 + `evolution_manifest.py` 全绿。

---

## 6. 不变约束（严守）

| 约束 | 说明 |
|---|---|
| **MCP 工具数 43 不变** | `body_state` action 扩展，不新增工具 |
| **不改 `audit_events` 表结构** | `parent_session_id` 通过 `before_after_delta` JSON 携带 |
| **不引入新 Cargo 依赖** | SSE 用 HTTP chunked，纯同步实现；前端纯原生 JS |
| **`kernel/` 零 PG / 零 async 依赖** | 活跃会话聚合在 `src/web/` 层，不下沉 kernel |
| **只读端点** | `/api/v1/sessions/*` 全部 GET，无写入 |

---

## 7. 未来演进（Phase 88+，本 Phase 预留接口不实施）

| 功能 | 对标参考 | 预留点 |
|---|---|---|
| 会话统计 / 慢工具 Top-N | `pg_stat_statements` | `GET /api/v1/sessions/stats` 路由占位 |
| 历史会话回放 | Oracle AWR | `EagleEvent` 已有完整历史，可直接聚合 |
| 跨 Agent 对比面板 | perfinsight 多维 | `agent_id` 已是分组 key |
| 告警通知（水位超阈值推送） | PG `pg_notify` | SSE 流增加 `alert` event type |
| Agent 健康评分实时展示 | — | `EagleEvent` 评分已有，接入 SessionRow |

---

## 8. 参考资料

- Phase 85 roadmap：`docs/src_doc/roadmap-phase85.md`（`agent_id` 派生）
- Phase 86 roadmap：`docs/src_doc/roadmap-phase86.md`（`EagleEvent` 模型）
- Phase 83 roadmap：`docs/src_doc/roadmap-phase83.md`（token_audit 水位引擎）
- `src/audit/eagle/mod.rs`：`EagleEvent`、`EagleKind`、`normalize_agent_id`
- `src/storage/models.rs`：`AuditEventRecord`、`ActiveProcessRecord`
- `src/web/server.rs`：现有路由分发结构
- 类比：PostgreSQL `pg_stat_activity`、Oracle `v$session`、`pg_stat_statements`
