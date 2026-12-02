# Agent Body — 官方使用手册：第 8 章 Web UI 2.0 全景交互指挥舱

> 版本: v1.1.0 (Web UI 2.0 · Phase 64 · Agent 本体中枢版)  
> 技术架构: Tokio 异步内嵌 HTTP 引擎 (`parity_api/*` + `assets/{index.html,style.css,js/*.js}`) · 原生 Canvas 力导向交互拓扑 · 9 大工作台 · 白天工程蓝图 / 夜间深空双主题 · 单二进制 100% 离线自包含 · 零外部 CDN

---

## 1. 概述与九大核心工作台

**Web UI 2.0** 是 **Agent Body（Agent 本体）** 提供的轻量级浏览器全景指挥舱，所有 HTML/CSS/JS/Canvas 渲染引擎均编译内嵌于单二进制中，零外部 CDN/Node.js 依赖：

1. **🕸️ 宿主机事实拓扑图谱 (Host Reality Topology)**：
   - 100% 源自 `/proc` 进程、监听端口、Systemd 服务、Cron 任务、`fact_nodes`/`fact_edges` 属性图与 `links` 依赖边；
   - 支持滚轮缩放、画布平移、节点拖拽、类型过滤开关、关键词搜索高亮、点击节点查看物理元数据，并支持一键触发 **3 跳爆炸半径子图推演**（`/api/v1/topology/impact`）。
2. **📡 运行时事实雷达 (Runtime Facts Radar)**：
   - 分 5 个页签实时透视：监听端口表、去噪后的活跃任务进程（自动过滤线程与系统底噪并关联端口）、Systemd & Cron 自动化拓扑、Git 工程仓库（含 `CodeGraph Ready` 标记）与本地 CLI 工具能力。
3. **🔒 多 Agent 协作锁与死锁雷达 (Coordination & WFG)**：
   - 实时监控活跃锁与剩余 TTL 进度条（支持可选 Bearer Token 的持有者匹配释放；force 默认关闭且当前 PDP 拒绝强制释放）、`lock_wait_queue` 等待队列、Wait-For Graph (WFG) 死锁环路自检结果及锁审计历史。
4. **🧭 生态防爆路由器 (Ecosystem & Context Budget Router)**：
   - 浏览已纳管的 MCP Server、120+ SKILL 目录与脱敏后的外部服务通讯录；
   - 内置交互式 **Context Budget Router 演练沙盒**，输入任务意图与 Token 预算即可实时预览 Top-K 召回清单与节省 Token 百分比。
5. **📐 规约 · 记忆 · 变更审计与 Mesh (Governance & Mesh)**：
   - 集中展示 `body_brief` 自适应简报组装（含 AOPCC 乐观直通租约）、8 大放置规则推导与自演化、跨会话记忆（写入/RRF 混合检索/衰减与矛盾审计）、DuckDB 变更热力图/趋势/导出、宿主 GC/会话结清 `dry-run` 预览、`MeshEnvelope v1.0` 联邦图谱/对话/沙盒收件箱与 **`43/43`** 黑白屏同步矩阵。
6. **🎬 路演演示剧场 (Roadshow Live Demo Theater · Phase 22 / Phase 25 / Phase 45 升级)**：
   - 顶部提供「脑体分离 · Agent 本体 —— 比较优势的终极工程形态」导览与宿主机商业价值 ROI 实时账单（Context Token 节省率、工具/资产/图谱规模、`43/43` 对齐认证）；
   - 采用 **三层渐进式故事舞台**：第 1 层展示每幕「💡 一句话生活比喻 (`analogy`)」「🎯 核心用意 (`intent_summary`)」、3 张核心收益数字卡 (`hero_metrics`) 与演讲者 30 秒提词卡；第 2 层左右分屏对比「盲人 Agent 三步翻车故事线」vs「7 套真引擎驱动的专属可视化组件」（含第 7 幕「换脑不失忆 · 跨大脑 1ms 本体接力」）；第 3 层提供默认收起的 `<details>` 技术专家原始 JSON 核验抽屉；
   - 支持 8 秒/幕自动巡航（`Space` 暂停 / `←→` 切幕）、演讲者大屏模式与一键无痕重置 `demo:*` 沙盒；
   - 左侧内置 `/deck`（[presentation/agent-body-deck.html](../../presentation/agent-body-deck.html)，25 页深度技术交流版）与 `/presentation`（[presentation/presentation.html](../../presentation/presentation.html)，17 页对外路演版）离线 PPT 直达入口（Decks-as-Code 生成，全套 6 讲 30 分钟专题见 [presentation/index.html](../../presentation/index.html)），页脚内置全局「⌨️ 黑屏命令镜像器」实时回显等价 CLI 与 MCP JSON-RPC。
7. **📊 实证基准、竞品对标与自进化探针 (Empirical Benchmark v4.1 & Feedback · Phase 27~78)**：
   - **轨道 A — A/B 对照基准跑批**：支持一键运行 `full` / `competitors` / `macro` / `micro` / `dq` / 单项负载（`W1`~`W22`，含 `W19` 多模态与 Know-How 回填、`W20` PG 事务记忆、`W21` 睡眠整理与旁路帕累托、`W22` 旁路快权重三门禁/定向遗忘与回滚），同机实时比对 Without Agent Body 裸奔基线 vs With Agent Body 真引擎的 Token 节省率、延迟加速比、四维上下文质量净胜（$\Delta Q$）、有效信息密度倍数、6 大微基准 SLA（`M1`~`M6`）与 12 项质量、睡眠整理与快权重血缘门禁（`DQ1`~`DQ12`），每批生成 **SHA-256 防篡改指纹**；
   - **轨道 B — 生产效能存证账本**：按 `24h` / `7d` / `30d` / `all` 时间窗展示日常每一次 MCP/CLI/Web/Hook 调用自动记账的 `PR-01`~`PR-16` 归因收益与溯源流水；
   - **轨道 C — 热门竞品对标 & 使用反馈/自进化面板 (`body_feedback`)**：同屏展示 `COMP-C1~C4` 竞品对比与 12 维源码能力矩阵，并直接驱动 `user_feedback.md` 列表、五点对比探针（`P1~P5`）、信息新鲜度对账（`reconcile`）与已验证反馈沉淀入记忆（`sync`），与 43 个原生 MCP 工具及 CLI 保持 **43/43 (100%)** 双向同步。
8. **📜 双域行为审计与自进化工作台 (Dual-Domain Audit & Self-Evolution · Phase 43)**：
   - 支持按 `IN_AGENT` / `OUT_OF_AGENT` 双域过滤审计流水、`trace_id` 因果链路钻取、DuckDB OLAP 聚合视图、一键触发审计自进化（AOPCC 租约滑窗升降级 + Placement/Feedback 反哺）与 Parquet/CSV 导出，同步回显等价 `agent-body audit` CLI 与 `body_audit_query` MCP 请求体。
9. **🧬 本体中枢与稳态工作台 (Agent Embodiment Center · Phase 44~64)**：
   - 展示确定性 `body_id`、六大生理器官实时自省、五维生命体征雷达与一键 `L1_AUTONOMIC` 稳态自愈、`L0~L3` 四级自治权限包络表、跨大脑 `ContinuityCapsule (<=300 tok)` 接力保存/恢复表单、内生 Wait Events (18/18) + `/proc/self` + AWR 快照黄金基线差分/报告库（含 `delete_snapshot` / `delete_awr_report`）、`ADDM` `L1` 自调优、多本体 `/api/v1/mesh/body_manifest` 联邦名片视图，以及 **Phase 58/63 三态运行模式（`bypass`/`shadow_ab`/`body_only`）、MCP Schema 减税档位（`core`/`dev`/`ops`/`full`）与 Shadow A/B 证伪自愈（`H1~H5`）交互控制台**；
   - 拓扑/资产雷达同步支持按 `modality`、`asset_type`、`kv_filter`（如 `schema_version=2.0`）、`fuzzy`、`include_links` 过滤 Omni-RRF 召回，并支持一键触发 `--extract-knowhow` / `--backfill-multimodal` 扫描。

### 1.1 ☀️ 白天工程蓝图（默认） / 🌙 夜间深空双色调切换 (Phase 25+)
- 顶栏右侧提供 `#btn-theme-toggle` 一键昼夜主题切换（非输入焦点时可按快捷键 **`T`** 瞬间切换，状态自动持久化至 `localStorage`）；
- **白天模式（默认）**采用暖纸工程蓝图色系（`#F6F4EF` 暖纸底 + 纯白 `#FFFFFF` 卡片 + `#1F5D6E` 深蓝图青 + `#C25E32` 暖陶橙 + `#21735C` 松林绿），久看护眼；**夜间模式**采用深空指挥舱高对比暗色系；切换瞬间 Canvas 拓扑图节点描边、文字底衬、连边与选中外环自动同步重绘；
- 端口防撞、Pre-Hook、放置推导、DuckDB 热力图与趋势、宿主 GC 等交互结果默认展示可视化摘要卡片与进度条，原始 JSON 收纳在可折叠 `<details>` 抽屉中。

---

## 2. 快速启动与配置

```bash
# 1. 前台启动 (默认 127.0.0.1:8765)
agent-body web

# 2. 自定义监听地址、端口与管理鉴权 Token
agent-body web --host 0.0.0.0 --port 8765 --auth-token "my-admin-token"
```

在 `~/.agent-body/config.toml` 中配置 `[web]` 节点后，`agent-body daemon` 将自动拉起 Web 控制台，并通过 `EventBus` 将 `FileWatcher` 与后台巡检事件实时推流至右侧 SSE 事件栏：

```toml
[web]
enabled = true
host = "0.0.0.0"
port = 8765
auth_token = "secret123" # 写端点必需；未配置时所有写请求返回 403
```

---

## 3. RESTful API 参考规范

| 请求方法 | 路径 | 功能说明 | 鉴权要求 |
|:---:|:---|:---|:---:|
| `GET` | `/api/v1/health` | 探活与基础运行健康度检查 | 开放 |
| `GET` | `/api/v1/overview` | 宿主机硬件、事实图谱、协作锁与生态全局 KPI 概览 | 开放 |
| `GET` | `/api/v1/topology` | 宿主机全景真实事实拓扑图谱 (Nodes & Edges，含 `L1/L2/L3`) | 开放 |
| `GET` | `/api/v1/topology/impact?target=<id>` | 指定实体或路径的 3 跳加权衰减爆炸半径上下游子图 | 开放 |
| `GET` | `/api/v1/facts` | 监听端口、去噪进程、Systemd/Cron、工程仓库与 CLI 工具能力 | 开放 |
| `GET` | `/api/v1/locks` | 当前所有生效中的活跃协作锁矩阵 | 开放 |
| `GET` | `/api/v1/locks/wait-queue` | 协作锁等待队列 (`lock_wait_queue`) | 开放 |
| `GET` | `/api/v1/locks/deadlocks` | WFG 死锁环路检测报告 | 开放 |
| `GET` | `/api/v1/locks/history` | 最近锁生命周期与协调审计历史 | 开放 |
| `POST` | `/api/v1/locks/release` | 按持有者匹配释放指定资源锁（force 默认拒绝） | Bearer Token |
| `GET` | `/api/v1/ecosystem?q=<kw>` | MCP Server、SKILL 目录与外部服务通讯录清单 | 开放 |
| `GET` | `/api/v1/ecosystem/route?intent=<q>&budget=600` | Context 防爆路由器演练与 Token 节省估算 | 开放 |
| `GET` | `/api/v1/governance?q=<kw>` | 放置规则、扫描策略、长期记忆、变更审计流与 Preflight 预检 | 开放 |
| `GET` | `/api/v1/memories/audit` | 认知记忆体检（`tx_status` / `sleep_action=status` / `fast_weight_action=status,lineage` 只读探测） | 开放 |
| `POST` | `/api/v1/memories/audit` | 记忆归档、墓碑写穿（`tombstone_fact_key`）、M2 睡眠整理与 M3 旁路快权重控制（`fast_weight_action=compact/unlearn/rollback`） | Bearer Token |
| `GET` | `/api/v1/mesh/status` / `/api/v1/mesh/query` | 本机跨平台探针、Peer Mesh 状态与联邦动作查询 | 开放 |
| `GET` | `/api/v1/mesh/ping` / `facts` / `locks` / `graph` / `body_manifest` | 节点间图谱、事实与本体名片联邦端点（带 `MeshEnvelope` 校验） | Token / HMAC |
| `POST` | `/api/v1/mesh/dialogue` / `transfer` | `MeshEnvelope v1.0` HMAC 签名防重放对话与 `<=10MB` 沙盒投递 | HMAC-SHA256 |
| `GET` | `/api/v1/parity/matrix` | 黑白屏 43 工具 100% 映射对齐自检矩阵 | 开放 |
| `GET` | `/api/v1/audit/events` / `summary` / `trace/:id` / `olap` | 双域审计流水查询、时间窗统计、因果链钻取与 DuckDB OLAP 聚合 | 开放 |
| `POST` | `/api/v1/audit/evolve` / `export` | 手动触发审计驱动自进化飞轮与 Parquet/CSV 安全导出 | Bearer Token |
| `GET` | `/api/v1/body/manifest` / `vitals` / `envelope` / `checkpoints` / `peers` / `perf/awr` | 本体六器官自省、五维稳态分、L0~L3 权限矩阵、胶囊历史、对等节点名片与 AWR 报告 | 开放 |
| `GET` | `/api/v1/body/runtime-mode` / `ab-report?window=7d` | 读取当前三态运行模式（`mode`/`mcp_profile`/`shadow_primary`）与 Shadow A/B 证伪/自愈统计 | 开放 |
| `POST` | `/api/v1/body/runtime-mode` / `ab-compare` | 切换三态运行模式与 MCP 减税档位；实时跑一次 Shadow A/B 对比并返回 `H1~H5` 自愈计数 | Bearer Token |
| `GET` | `/api/v1/assets/search?q=<kw>&kv_filter=...` | 全信号 Omni-RRF 检索纳管资产（支持 `modality`/`asset_type`/`kv_filter`/`graph_hops`/`fuzzy`/`include_links`） | 开放 |
| `POST` | `/api/v1/assets/scan` | 触发指定目录白黑名单扫描（支持 `extract_knowhow`/`backfill_multimodal`/`enrich_with_ollama`） | Bearer Token |
| `POST` | `/api/v1/links/repair` | 执行拓扑断链修复预览；写操作统一鉴权 | Bearer Token |
| `POST` | `/api/v1/body/handoff` / `resume` / `heal` / `perf/snapshot` / `perf/awr` / `perf/tune` / `perf/delete` | 保存/恢复接力胶囊、`L1` 自愈、抓取/对比 AWR 快照、ADDM 调优与删除报告/快照 | Bearer Token |
| `GET` | `/api/v1/demo/scenarios` / `/api/v1/demo/roi` | 7 大路演剧目列表与实时 ROI 商业价值核算 | 开放 |
| `POST` | `/api/v1/demo/run` / `/api/v1/demo/reset` | 真引擎实跑指定路演剧目与一键重置 `demo:*` 沙盒 | Bearer Token |
| `GET` | `/api/v1/benchmark/workloads` | 获取 22 大标准 A/B 负载 (`W1~W22`) 与 `PR-01~16` 规则字典 | 开放 |
| `POST` | `/api/v1/benchmark/run` | 真机运行 `full` / `competitors` / `macro` / `micro` / `dq` / `W1~W22` 基准 | Bearer Token |
| `GET` | `/api/v1/benchmark/report` | 查询指定或最近批次报告及历史列表（含 SHA-256 指纹） | 开放 |
| `GET` | `/api/v1/benchmark/ledger` | 审计指定时间窗内的生产效能存证账本流水 | 开放 |
| `GET` | `/api/v1/benchmark/compare` | 对比两个批次（`run_a` vs `run_b`）的回归差异 | 开放 |
| `GET` | `/api/v1/benchmark/competitors` | 运行或查看 `COMP-C1~C4` 热门开源竞品横向对标与 12 维矩阵 | 开放 |
| `POST` | `/api/v1/benchmark/reset` | 清理 `bench:*` 隔离沙盒记录 | Bearer Token |
| `GET` | `/api/v1/feedback` | 列出 `user_feedback.md` 实际使用反馈总账条目 | 开放 |
| `POST` | `/api/v1/feedback` | 触发反馈追加 (`add`)、同步入记忆 (`sync`)、对账 (`reconcile`) 与 `P1~P5` 探针 (`probes`) | Bearer Token |
| `GET` | `/deck` / `/presentation` | 内嵌离线版路演与架构演示 PPT | 开放 |
| `GET` | `/metrics` / `/api/v1/metrics` | Prometheus / OpenMetrics 0.0.4 实时指标暴露（含 18 种 `WaitEventId` 单调累计直方图、RSS/FD/WAL、协作锁与 24h 审计） | 开放 |
| `GET` | `/api/v1/stream` | Server-Sent Events (SSE) 实时事件推流 | 开放 |

> 💡 **安全与可观测说明**：所有写端点（包括回环地址）都必须配置 `[web].auth_token` 并携带 `Authorization: Bearer <token>`，否则返回 403；不可信 Origin 返回 403；带 Body 的写请求必须使用 `application/json`，否则返回 415。所有 HTTP 响应头默认透传/生成 `X-Trace-Id` 与 W3C `traceparent`，设置 `AGENT_BODY_LOG_FORMAT=json` 可启用单行 JSONL 结构化日志输出。

---

## 活跃会话实时视图（Active Session Live View · Phase 87）

Web 驾驶舱左侧导航「**活跃会话实时视图**」灵感来自 PostgreSQL `pg_stat_activity`，用于实时观测当前 TTL 窗口（默认 60s）内在线的 Agent 与 SubAgent 会话：

- **SSE 实时推送**：`GET /api/v1/sessions/stream?ttl_secs=60&limit=50` 每 500ms 增量 diff 推送 `snapshot` / `delta` / `gone` 事件；离线降级/快照接口为 `GET /api/v1/sessions/active`。
- **父子会话树与状态着色**：主会话与 SubAgent（通过 `parent_session_id` 识别）自动缩进成树；绿色表示活跃（`active`）、灰色表示空闲（`idle`）、红色高亮表示最近 10s 存在失败/拦截事件（`error`）。
- **调用流与水位徽章**：每张会话卡片展示 `agent_id`、`session_id`、`client`、`elapsed_secs`、MCP/Hook 计数、上下文水位（`Normal`/`Compact`/`Emergency`/`Unknown`）以及可折叠的最近 20 条调用流日志。
- **一等公民对齐**：
  - CLI：`agent-body body sessions [--ttl-secs 60] [--limit 50] [--json]`
  - MCP：`body_state(action="sessions", ttl_secs=60, limit=50)`（不新增 MCP 工具数，保持 43 个）


## Phase 88：慢工具 Top-N 与跨 Agent P95 趋势（pg_stat_statements 风格）

在 Phase 87 活跃会话视图的基础上，Phase 88 引入了 **pg_stat_statements 风格**的工具级性能分析面板，对标 PostgreSQL 的慢查询统计，让 Agent 执行路径的性能瓶颈一眼可见。

### 新增 HTTP 端点

```
GET /api/v1/sessions/statements
  ?window_secs=3600   # 统计窗口（秒），默认 3600
  &top_n=10           # 返回最慢 Top-N 工具，默认 10
  &buckets=8          # 趋势时间桶数，默认 8
  &sort_by=p95        # 排序字段：p95 | total | calls | errors
```

返回 JSON 结构 `SessionStatementsReport`：

| 字段 | 说明 |
|---|---|
| `generated_at` | 报告生成时间（ISO 8601） |
| `window_secs` | 统计窗口 |
| `top_tools` | `ToolStatRow[]` — 慢工具 Top-N |
| `agent_trends` | `AgentP95Trend[]` — 跨 Agent P95 时序趋势 |

**ToolStatRow 字段**：`tool_key`（`category:tool_name`）、`calls`、`errors`、`p50_ms`、`p95_ms`、`p99_ms`、`total_ms`、`stddev_ms`、`last_seen`

**AgentP95Trend 字段**：`agent_id`、`buckets`（时间分桶 P95 数组）、`trend_direction`（`improving` / `degrading` / `stable` / `insufficient_data`）

### ActiveSessionRow 新增字段

| 字段 | 说明 |
|---|---|
| `p95_elapsed_ms` | 该会话窗口内工具调用耗时 P95（毫秒） |
| `slowest_tool` | 最慢工具名称 |
| `slowest_tool_ms` | 最慢工具单次耗时（毫秒） |

### Web UI

活跃会话视图底部新增两个卡片区：

1. **慢工具 Top-N 表格**（`#statements-tools-table`）：展示 `tool_key`、调用次数、错误数、P50/P95/P99 延迟、总耗时；支持窗口时长和排序字段切换。
2. **跨 Agent P95 趋势卡片**（`#agent-trend-grid`）：每个 Agent 一张卡片，含 SVG Sparkline + 趋势徽章（`improving 📉` / `degrading 📈` / `stable ➡️` / `—`）。

### CLI

```bash
# 表格模式（默认）
agent-body body statements --window-secs 3600 --top-n 10 --sort-by p95

# JSON 输出（供脚本消费）
agent-body body statements --window-secs 7200 --top-n 5 --buckets 12 --json
```

### MCP

`body_state` 工具新增 `action="statements"` 分支，支持参数：

| 参数 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `window_secs` | integer | 3600 | 统计窗口（秒） |
| `top_n` | integer | 10 | 慢工具 Top-N 数量 |
| `buckets` | integer | 8 | 趋势时间桶数 |
| `sort_by` | string | `"p95"` | 排序字段 |

> [!NOTE] 本 Phase 零新增 SQLite 表（维持 28 张）、零新增 Cargo 依赖、MCP 工具数仍为 43。

## Phase 89：会话维度 Top-N 排行 + 实时洞察诊断（perfinsight 风格）

Phase 87 解决「谁在跑」、Phase 88 解决「工具/Agent 维度谁慢」，但活跃会话视图本身仍是一张**平铺的卡片列表**——没有排名、没有结论。Phase 89 补上第三块拼图：**会话维度排行** + **确定性洞察** + **可复算健康分**，对标 Oracle AWR / perfinsight。

### 新增 HTTP 端点

```
GET /api/v1/sessions/dashboard
  ?ttl_secs=60   # 统计窗口（秒），默认 60
  &limit=50      # 纳入统计的会话上限，默认 50
  &top_n=5       # 每个维度榜单条数，默认 5
```

返回 JSON 结构 `SessionDashboard`：

| 字段 | 说明 |
|---|---|
| `window_secs` / `generated_at` | 统计窗口 / 生成时间 |
| `total_sessions` / `active_sessions` / `idle_sessions` / `error_sessions` / `stalled_sessions` | 会话状态分布 |
| `total_events` / `total_errors` | 窗口内事件与失败总数 |
| `health` | `SessionHealthScore`：`score`（0~100）、`formula`（计分公式）、`deductions[]`（实际扣分明细） |
| `rankings` | `SessionRankBoard[]` — 5 个维度的 Top-N 榜单 |
| `insights` | `SessionInsight[]` — 洞察结论列表 |

**SessionRankEntry 字段**：`rank`、`session_id`、`agent_id`、`client`、`status`、`metric_value`、`metric_label`、`event_count`、`mcp_calls`、`error_count`、`p95_elapsed_ms`、`est_tokens`、`idle_secs`、`elapsed_secs`、`slowest_tool`、`watermark`

**SessionInsight 字段**：`rule_id`（S0~S8）、`severity`（`critical` / `warn` / `info`）、`title`、`evidence`（带数字的证据）、`prescription`（处置处方）、`scope`、`refs[]`

### 排行维度

| dim | 排序依据 | 回答的问题 |
|---|---|---|
| `slowest` | 会话 P95 耗时 | 谁跑得慢 |
| `busiest` | 事件数 | 谁最忙 |
| `errors` | 失败/阻断数 | 哪里在报错 |
| `stalled` | 距最近事件的静默时长 | 谁卡住了 / 疑似僵尸 |
| `tokens` | 估算 Token | 谁在烧上下文 |

### 洞察规则

| ID | 标题 | 触发条件 | severity |
|---|---|---|---|
| S0 | 当前窗口无活跃会话 | 窗口内无任何会话 | info |
| S1 | 会话停滞疑似阻塞 | 静默时长 ≥ `max(30s, 窗口/2)` | warn |
| S2 | 单工具耗时高度集中 | 单工具占总耗时 ≥ 40% 且总耗时 ≥ 200ms | warn |
| S3 | 错误集中于某 Agent | 某 Agent 错误率 ≥ 30% 且错误数 ≥ 3 | critical |
| S4 | 上下文水位告警 | 存在 Emergency 水位会话（Compact ≥ 2 降级为 warn） | critical |
| S5 | 延迟趋势恶化 | Agent 后半段 P95 较前半段恶化 ≥ 15%（样本 ≥ 6 且绝对劣化 ≥ 10ms，避免毫秒级抖动误报） | warn |
| S6 | SubAgent 扇出 | 单父会话挂载 ≥ 3 个子会话 | info |
| S7 | 长时会话持续运行 | 运行时长 ≥ 1800s 且事件数 ≥ 20 | info |
| S8 | 会话吞吐偏低 | 事件数 ≥ 5 且平均事件间隔 ≥ 10s | info |

> [!TIP] 全部结论由确定性规则与统计指标推导（无 LLM-as-judge），阈值集中在 `SessionInsightThresholds`，可一处调整全局生效。

### Web UI

活跃会话视图**顶部**新增「🏆 会话排行 Top-N & 💡 实时洞察」面板：

1. **KPI 行**：会话总数 / 活跃 / 错误会话 / 停滞会话 / 健康分（悬停显示计分公式与扣分明细）/ 洞察条数；
2. **排行表**（`#dashboard-rank-box`）：维度 Tab 切换（最慢 / 最忙 / 错误 / 停滞 / Token），列出名次、会话与 Agent、客户端、主指标、事件数、失败数、P95、静默时长、水位；
3. **洞察卡片**（`#dashboard-insights-box`）：每条含规则徽章（S3/critical 红、S1/warn 橙、S6/info 蓝）、标题、**证据**、**处方**与关联实体徽章；
4. 底部「查看会话仪表盘完整 JSON」抽屉，供专家复核。

实时性：SSE `snapshot` 消息内直接附带仪表盘，其后每约 5s 推送一条 `{"type":"dashboard"}` 消息，**复用同一批审计事件、不产生额外查询**；SSE 不可用时前端降级为 5s 轮询 `/api/v1/sessions/dashboard`。

### CLI

```bash
# 表格模式（默认）：健康分 + 5 个榜单 + 洞察清单
agent-body body dashboard --ttl-secs 60 --top-n 5

# JSON 输出（供脚本/Agent 消费）
agent-body body dashboard --ttl-secs 300 --top-n 10 --json
```

### MCP

`body_state` 工具新增 `action="dashboard"` 分支，支持参数：

| 参数 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `ttl_secs` | integer | 60 | 统计窗口（秒） |
| `limit` | integer | 50 | 纳入统计的会话上限 |
| `top_n` | integer | 5 | 每个维度榜单条数 |

> [!NOTE] 本 Phase 零新增 SQLite 表（维持 28 张）、零新增 Cargo 依赖、MCP 工具数仍为 43；且仪表盘复用 SSE 已拉取的审计事件，**不新增 SQL 查询**。

## Phase 90：Eagle 效能画像与浪费点归因（Agent 本体的「成本自知」观测面）

Phase 87~89 解决「**看得见**」，Phase 90 解决「**看得懂 + 怎么改**」：把鹰眼从行为诊断扩展为**效能画像**——Token 账、任务 Loop 画像、Context 质量、本体依赖度，并用 `pg_stat_statements` 风格把开销**归因到具体动作指纹**，最终产出**带处置处方的浪费点 Top-N**。

### 新增 HTTP 端点

```
GET /api/v1/eagle/efficiency
  ?window=7d      # 统计窗口 24h|7d|30d|all
  &agent_id=<ID>  # 按 Agent 过滤（缺省全量）
  &top_n=10       # 动作指纹 / 浪费点条数
```

返回 `EfficiencyProfile`：`active_sessions`（当前活跃会话摘要，v$session 对标）、`token`（双口径 Token 账）、`loop_profile`（Loop 画像）、`context`（Context 质量）、`body`（本体依赖）、`fingerprints`（动作指纹 Top-N）、`waste_points`（浪费点 Top-N，含 `evidence` 与 `prescription`）、`prescriptions`（去重处方）。

> [!IMPORTANT] **Token 口径纪律**：审计事件口径（`audited_out_bytes` / `audited_est_tokens`，真实输出体量）与有效性账本口径（`ledger_baseline_tokens` / `ledger_body_tokens` / `ledger_saved_tokens`，baseline 为规则假设值）**量纲不同，禁止相加**，`basis_note` 字段已显式声明。

### 三作用域模型（关键口径）

| scope | 含义 | 归入 |
|---|---|---|
| `action` | Agent 发起的动作（工具调用、前置守卫、召回、LLM 轮次） | Loop 画像与重复判定 |
| `echo` | 执行回声（后置守卫等完成回执） | 计入开销，不计入重复判定 |
| `system` | 本体自身 / 外围（守护巡检、CLI、Web、治理任务） | 排除出 Agent 行为分析 |

> [!TIP] 没有这层区分，守护进程的周期性 CLI 心跳会被误判成「Agent 重复劳动」，产出噪音洞察。

### 浪费点规则

| kind | 触发 | severity |
|---|---|---|
| `repeat_call` | 同一会话同一目标在 300s 窗口内被再次发起 | critical（≥3 次）/ warn |
| `retry_after_failure` | 同一目标失败后在时间窗内被重试 | critical |
| `zero_hit_recall` | 记忆召回零命中 ≥ 2 次 | warn |
| `large_output` | 单次工具输出 ≥ 16KB | warn |
| `slow_fingerprint` | 动作指纹 P95 耗时 ≥ 5s | warn |
| `low_body_dependence` | Agent 动作 ≥ 20 且本体调用占比 < 15% | info |

### Web UI

「双域审计与进化」视图的 **Eagle 鹰眼** 面板新增「🧮 效能画像」按钮，点击后渲染：KPI 行（Agent 动作事件 / 动作重复率 / 本体依赖度 / 本体节省 token / 浪费点数 / 失败重试）+ 双口径 Token 账卡 + Context 质量卡 + **当前活跃会话表**（状态 / 会话 / Agent / 客户端 / 当前动作 / 事件 / 失败 / 静默 / P95）+ **浪费点与处置处方卡**（红/橙/蓝分级）+ **动作指纹 Top-N 表**（calls / errors / P95 / token / 重复）+ 完整 JSON 抽屉。

### CLI

```bash
agent-body audit eagle efficiency --window 7d --top-n 10
agent-body audit eagle efficiency --agent-id agt-xxxx --window 24h --json
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "efficiency", "window": "7d", "top_n": 10}}
```

> [!NOTE] 零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 43）；只读聚合，不写表、不改配置、不阻断动作。

---

## Phase 91：会话级效能处方（把浪费结论送回 Agent 上下文）

Phase 90 解决「**看得懂 + 怎么改**」，Phase 91 解决「**改了没有**」——结论停在报表里，Agent 自己看不见，浪费形态无法自我纠正。

对标 Oracle **ADDM**：不只是发现问题，还要把发现翻译成**可执行建议**并落到执行路径上。agent-body 的落点就是 Agent 的下一轮上下文。

### 数据流

```text
Eagle 效能画像 → 会话级浪费归因 → 处方（证据 + 行动指令）
      ↓                                        ↓
rx_cache 通道 ←────────────────────  PreInvocation 注入 Agent 上下文
      ↓
memories(type=experience) → 下次开工简报召回
```

**回灌通道不是新建的**：`hooks/bridge.rs::append_rx_cache` → `~/.agent-body/tmp/agy_rx_<conv>.txt` → `PreInvocation` 注入，链路早已就绪；Phase 91 补的是「谁把 Eagle 的结论写进去」。

### 会话级浪费规则

| 类型 | 触发条件 | 处方方向 |
|---|---|---|
| `repeat_call` | 同会话同动作同目标，300s 窗口内重复 ≥3 次（写类 ≥5 次） | 读类→索引检索+按行切片；写类→先读回确认再改 |
| `retry_after_failure` | 同动作同目标失败后被原样重试 | 先定位根因；用乐观直通与 AOPCC 自愈 |
| `zero_hit_recall` | `memory_recall` 命中 0 且 ≥2 次 | 换检索通道；或先写记忆再召回 |
| `large_output` | 单次输出 ≥16KB | 启用 distill 或按行切片 |

> 写类阈值高于读类：反复**读**同一文件是浪费；反复**改**同一文件更像失控循环（合法重构本就会改多次）。
> 无输出计量通道时不谎报「浪费约 0 tok」，改写「该通道无输出计量」。

### Web UI

Eagle 效能画像面板新增 KPI「**会话处方**」计数与「**🔁 会话级处方**」卡片区：每张卡片显示严重级别徽章、会话 ID、Agent、发现条数、token 估算，逐条列出浪费证据与处置处方，并可展开查看**完整回灌文本**（即真正写进 Agent 上下文的那段）。

### CLI

```bash
agent-body audit eagle efficiency --window 7d --top-n 10          # 含「会话级处方」段
agent-body audit eagle remedy --conv-id <conversationId>            # 只看处方
agent-body audit eagle remedy --conv-id <conversationId> --apply    # 回灌 + 沉淀记忆
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "efficiency", "window": "7d", "top_n": 10}}
```

返回体新增 `remedies` 数组（会话级处方：严重级别 / 浪费发现 / 回灌文本 / 指纹 / token 估算）。

### 自动回灌的运行参数

- **触发点**：`post_tool`（动作完成后浪费形态才可见）
- **零 DB 保证**：Hook 进程只读节流状态文件判断是否到期；实际扫描在派生子进程（`agent-body audit eagle remedy --conv-id <id> --apply`）中完成，Hook 侧绝不打开 SQLite
- **节流**：60s/会话，状态落 `~/.agent-body/tmp/remedy/<conv>.json`
- **去重**：处方指纹不变则不重复回灌、不重复沉淀（本体不能自己成为新的上下文浪费源）
- **开关**：`[runtime].token_guard_eagle_remedy_enabled`（默认开启）
- **范围**：只对真实客户端会话开处方；本体占位会话（`mcp-live` / `hook-live` / `default`）无 rx_cache 通道

> [!NOTE] 零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 43 / 28 / 43）。与 Phase 90 的只读画像不同，Phase 91 **有写入行为**（写 rx_cache 与 `memories`），但**不阻断任何动作、不改配置**。

---

## Phase 92：处方疗效（证明闭环真的有效）

Phase 91 打通了 `观测 → 归因 → 处方 → 回灌`，但**链路存在 ≠ 链路有效**。
Phase 92 回答本体最该被问的问题：**处方开出去之后，Agent 的浪费形态真的下降了吗？**

对标 Oracle **AWR 基线对比**——基线是效果的前置条件，不是附属品。

### 度量口径（严守，否则就是自欺）

处方推送时刻 `T`：

| 窗口 | 范围 | 含义 |
|---|---|---|
| before | `[T-300s, T]` | 处方开出的依据（边界秒归属 before） |
| after | `[T+1s, T+301s]` | Agent 收到处方后的表现 |

- **对齐观测窗**——两窗均 300s 跨度，否则短 after 窗天然显得「有效」
- **after 窗必须走满**（`now ≥ T+301s`）才下结论，截断窗口对比完整窗口 = 系统性偏差
- **样本门槛**——after 基数 < 5 或 before 基数 < 3 → 判「数据不足」
- **before 无样本** → 该浪费形态在推送时已不活跃，疗效**不可判定**
- **会话结束即无结论**——会话提前结束只会得到「数据不足」
- **非严格 A/B**——无对照组、无随机化，结论只在同会话 + 同动作 + 同浪费形态内成立

### 判定

| 判定 | 条件 |
|---|---|
| 🟢 有效 | after 命中率 ≤ before × 0.7 |
| 🔵 改善 | after 命中率 < before（未达有效线） |
| 🟠 无效 | 前后持平 |
| 🔴 恶化 | after 命中率 ≥ before × 1.3 |
| ⚪ 数据不足 | 样本不足 / before 无样本 |
| ⏳ 待观测 | after 窗未走满 |

### Web UI

Eagle 效能画像面板新增「🧪 处方疗效（Phase 92：处方是否真的让浪费下降）」区：
有效率 KPI + 有效/改善/无效/恶化/数据不足分布 + 明细表（会话 / 处方类型与动作指纹 / 判定徽章 / before 命中与基数 / after 命中与基数 / 判定说明），
并附**口径声明**（前后对比非严格 A/B；after 窗未走满或样本不足一律判「数据不足」）。

### CLI

```bash
agent-body audit eagle effect                     # 全量疗效 + 有效率汇总
agent-body audit eagle effect --conv-id <conv_id> # 仅看某会话
agent-body audit eagle effect --json              # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "efficiency", "window": "7d", "top_n": 10}}
```

返回体新增 `effects`（疗效明细数组）与 `effect_summary`（有效/改善/无效/恶化/数据不足/待观测计数与可判定有效率）。

> [!NOTE] 疗效账本落 `~/.agent-body/eagle_effects.jsonl`（append + 阈值压缩，同 `audit_chain.jsonl` 惯例），不新增 SQLite 表；只读视图**就地重算**疗效不写账本，账本只在处方推送与会话活跃扫描时写入。零新增 Cargo 依赖 / MCP 顶层工具（维持 43 / 28）。



---

## Phase 93：画像基线与劣化告警（补上整条链路的时间维度）

Phase 90~92 都是「单点闭环」：画像只有「此刻」，疗效只有「处方前后」两个点。
但**画像会漂移**——昨天健康的 Agent，今天可能开始重复调用、烧 token、失败率上升；
没有基线，这些劣化**不会触发任何告警**。

对标 Oracle **AWR / perfinsight**：核心不是快照本身，而是**基线**——
存下「表现良好时的状态」，再与当前状态比出显著偏差。

### 快照口径

| 项 | 取值 |
|---|---|
| 口径窗口 | 固定 `24h` 滚动窗口（口径一致才可比） |
| 时间桶 | 1 小时（`snapshot_id = sha256(agent｜window｜bucket)`，同桶覆盖幂等） |
| 账本 | `~/.agent-body/eagle_snapshots.jsonl`（JSONL，同 `audit_chain.jsonl` 惯例） |
| 采集触发 | Hook `post_tool` 扫描自动采集（60s 节流）+ CLI `--capture` 人工补采 |
| 作用域 | 同 Agent 独立桶；`all` 为全量聚合口径（与 Agent 桶**严格隔离**） |

### 基线与判定

- **基线 = 历史快照各指标的中位数**（不挑最优——挑最好的一份会系统性夸大劣化）
- 候选范围：同口径 + **同作用域严格匹配** + 回溯 7 天，候选 < 3 份 → `insufficient_baseline` **不下结论**
- 每次采集同源落**两条**快照（当前作用域 + 全量口径），保证「全量基线」与「当前全量聚合值」同口径可比
- **双闸门判定**：相对变化率达标（≥1.3x / ≥2.0x）**且**绝对变化量达标
  （比率类 ≥0.02、token 类 ≥20）才算劣化——只过相对闸门必然被小基数噪声淹没
- 参与比较的 6 项指标：浪费调用占比、动作重复率、调用失败率、召回零命中率、单事件 token 成本、本体依赖度（唯一「越高越好」项）

| 判定 | 含义 |
|---|---|
| 🔴 劣化 | 任一指标相对基线劣化（出告警） |
| 🟢 改善 | 无劣化且至少一项改善 |
| 🟢 稳定 | 全部指标在阈值内 |
| ⚪ 基线不足 | 历史快照 < 3 份 |
| ⚪ 数据不足 | 当前 24h 窗口事件 < 20 条 |

### 诚实性纪律

- 当前样本不足 / 基线样本不足 → **不下结论即不告警**（本体不做噪音源）
- 滚动窗口相互重叠 → 偏差只会**低估**劣化（偏保守），不会高估
- 只报现象不报因果：「相对基线劣化」是观测结论，不是归因结论
- **基线冷启动**：快照按小时桶积累，需 ≥3 个小时桶才出结论（AWR 同理，默认快照间隔 1 小时）——宁可晚说，也不瞎说

### Web UI

Eagle 效能画像面板新增「📉 画像基线与劣化告警（Phase 93：当前画像 vs 历史基线）」区：
基线判定 KPI + 基线候选快照数 + 劣化告警数 + 基线作用域 + 判定理由 +
逐指标偏差表（当前 / 基线 / 倍率 / 判定）+ 告警卡片（证据 + 处方）+ 口径声明。

### CLI

```bash
agent-body audit eagle baseline                        # 只读：当前画像 vs 历史基线
agent-body audit eagle baseline --agent-id <agent_id>  # 按 Agent 过滤
agent-body audit eagle baseline --capture              # 先采集一条快照再出报告
agent-body audit eagle baseline --json                 # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "baseline", "agent_id": "agt-xxx"}}
```

返回 `verdict` / `verdict_reason` / `baseline_method` / `baseline_scope` / `baseline_candidates` /
`current` / `baseline` / `deviations` / `alerts` / `basis_note`；
`view="efficiency"` 的返回体亦携带 `baseline` 字段。

> [!NOTE] 劣化告警与会话级处方合并进同一条 `rx_cache` 通道：会话级处方治「这一轮」，画像劣化告警治「这一个 Agent」。告警集合指纹去重，同一告警不重复注入。零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 28 / 43）。

---

## Phase 94：处方归因分析（DiD 净贡献，补上因果一环）

Phase 92 的诚实性纪律第 5 条写着「**无对照组**——前后对比不是 A/B」。
于是「处方回灌后浪费下降了」只能说明**相关**，回答不了：

> 这个降幅到底是处方带来的，还是 Agent 自己调整 / 会话自然漂移带来的？

「本体到底帮 Agent 省了多少」这个问题，一直只有相关性、没有归因——
而这恰是本项目对外最需要回答的问题。

### DiD 模型

```text
                  before 窗          after 窗
  处理组 T        命中率 t0     →     命中率 t1      （被处方针对的动作形态）
  对照组 C        命中率 c0     →     命中率 c1      （同期同会话、未被任何处方针对的同口径形态）

  DiD = (t1 - t0) - (c1 - c0)
```

### 对照组构造规则

| 规则 | 做法 | 理由 |
|---|---|---|
| 同窗同期 | 处理组与对照组都用 `[T-300s, T]` / `[T+1s, T+301s]` | 窗口不等长则「有效」是假象 |
| 同会话 | 只在处方所属会话内找对照 | 跨会话负载与任务类型都不同 |
| 同口径 | 两组用**同一套指纹级统计函数**重算 | 口径不一致的对比没有意义 |
| 同类别优先 | 先找同 `category` 的其它动作，再退到同作用域异类别（标注口径较弱） | 同类别形态命中结构最接近 |
| 对照必须自己会「犯」 | 对照组 before 窗命中数 ≥1，否则剔除 | 零命中的形态提供不了反事实信号 |
| 样本门槛 | 对照组 before/after 各需 ≥5 次调用 | 小样本比率不可靠 |
| 排除污染 | 同窗内被其它处方针对过的形态不得充当对照组 | 被同时处方的形态不能自证清白 |
| 聚合形态不归因 | `large_output` 无单一指纹 → `insufficient_control` | 没有同口径对照就不硬做 |

### 判定

| 判定 | 条件 | 含义 |
|---|---|---|
| 🟢 可归因 | `DiD ≤ -10pp` 且处理组自身在下降 | 降幅超出对照漂移，可归因于处方 |
| ⚪ 不可归因 | `-10pp < DiD < +10pp` | 变化与对照漂移无法区分 |
| 🔴 反向 | `DiD ≥ +10pp` | 对照组降得更多，处方未带来净改善 |
| 🟠 无对照 | 无合格对照 | 不拿自己当对照，不下结论 |
| ⚪ 数据不足 | 处理组样本不足（before ≥3 / after ≥5） | 沿用 Phase 92 门槛 |
| ⏳ 待观测 | after 窗未走满 | 等窗口走满再说 |

汇总：`净贡献率 = attributed / (attributed + not_attributed + contradicted)`，
并给出可判定样本的平均净差 `avg_did`。

### 诚实性纪律

- **无随机化** → 观察性准实验，只能表述为「与处方相关的净降幅」，不是因果证明
- **设计偏向低估** → 对照组若同期也在改善，净差会被抵消；宁可判「不可归因」也不虚报贡献
- **无对照即不下结论** → 会话只有单一动作形态时判「无对照」
- 归因是**只读**分析：不写账本、不改配置、不阻断动作

### Web UI

Eagle 效能画像面板新增「🧭 处方归因（Phase 94：DiD 净贡献）」区：
处方数 / 可归因 / 不可归因 / 反向 / 无对照 / 净贡献率 KPI +
逐条归因表（会话 Agent / 形态与处理组指纹 / 处理组 before→after / 对照组 before→after / 净差 / 判定 / 说明）+ 口径声明。

### CLI

```bash
agent-body audit eagle attribution                      # 只读：全部处方的归因结论
agent-body audit eagle attribution --conv-id <ID>       # 按会话过滤
agent-body audit eagle attribution --json               # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "attribution"}}
```

返回 `summary`（净贡献率等汇总）+ `attributions`（逐条 DiD 结论）；
`view="efficiency"` 的返回体亦携带 `attributions` / `attribution_summary` 字段。

> [!NOTE] 归因只回答「与处方相关的净降幅」，不回答「本体值多少」——后者需要长期聚合（Phase 95 预留）。零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 28 / 43）。

---

## Phase 95：本体净贡献趋势（长期归因聚合，补上时间维度）

Phase 94 能回答「某条处方的降幅是处方的功劳，还是会话自己漂移」，
但**单点结论回答不了对外最该被回答的那句**：

> 本体到底替 Agent 省了多少？

Phase 95 把逐条 DiD 归因按 **UTC 自然日 / 按 Agent** 聚合成时间序列，
产出「累计净贡献次数 / 累计净贡献 token / 净贡献率 / 窗口趋势」。

### HTTP 端点

```text
GET /api/v1/eagle/contribution?days=7&agent_id=<可选>
```

`days` = 统计窗口天数（1~90，缺省 7）。

### 返回字段

| 字段 | 含义 |
|---|---|
| `window` / `window_days` | 统计窗口（`7d` / 7 天） |
| `generated_at` | 生成时间（ISO 8601） |
| `summary.total` / `decidable` | 窗口内处方数 / 可判定处方数 |
| `summary.attributed` / `not_attributed` / `contradicted` | 可归因 / 不可归因 / 反向归因 |
| `summary.insufficient_control` / `insufficient_data` / `pending` | 无对照 / 数据不足 / 待观测（只计数，不下结论） |
| `summary.attribution_rate` | 归因率（可归因 ÷ 可判定，%） |
| `summary.cumulative_avoided_calls` | 累计**避免**的浪费次数（估计值） |
| `summary.cumulative_excess_calls` | 累计**反向超额**次数（负贡献） |
| `summary.cumulative_net_avoided_calls` | **累计净贡献次数** = 避免 − 超额 |
| `summary.cumulative_net_avoided_tokens` | 累计净贡献 token 估算（`null` = 无计量，不可估） |
| `summary.token_unmeasured` | 无 token 计量的处方数（其 token 未计入累计值 → 累计值是**不完整和**，条数在此披露） |
| `summary.trend` / `trend_note` | 窗口趋势：`improving` / `weakening` / `flat` / `insufficient_data` + 理由 |
| `summary.overlapping_count` | 观测窗重叠的处方数（重复计量风险） |
| `daily[]` | 日度曲线（UTC 日）：处方数 / 可判定 / 可归因 / 净避免次数 / 净避免 token / 方向 |
| `by_agent[]` | Agent 维度：处方数 / 可判定 / 可归因 / 反向 / 净避免次数 / 净避免 token / 份额 |
| `records[]` | 逐条明细（最多 500 条，聚合值仍基于全量） |
| `truncated` / `truncated_effects` / `truncated_sessions` | 是否触发扫描上限 + 被截断的处方数 / 会话数 |
| `discipline[]` | 10 条诚实性纪律（三端同源复用） |
| `basis_note` | 口径声明（含 UTC 日桶与截断声明） |

### Web UI

Eagle 效能画像面板新增「📈 本体净贡献趋势（Phase 95）」区：
累计净贡献（次）/ 净避免 token / 归因率 / 可判定处方 / 趋势 KPI 行，
按 UTC 日的净避免曲线（含量级条）、Agent 维度表、诚实性纪律折叠区。
工具条新增「统计天数」输入框（1~90，缺省 7）。

### CLI

```bash
agent-body audit eagle contribution --days 7              # 表格：累计净额 + 日度曲线 + Agent 维度 + 纪律清单
agent-body audit eagle contribution --agent-id <ID>       # 按 Agent 过滤
agent-body audit eagle contribution --json                # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "contribution", "days": 7}}
```

> [!NOTE] 口径：`A = −after 基数 × DiD 净差`（相对反事实少发生的浪费次数）；估计值非实测、同会话相邻窗可能重复计量、观察性 DiD 偏向低估、反向照记不丢弃、无对照不下结论、日桶以 UTC 00:00 为界、截断必披露。零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 28 / 43）。

---

## Phase 96：本体净值账（本体自身开销 vs 本体收益 · 同账对比）

Phase 95 交付了「本体累计替 Agent 省了多少」，但对外讲价值必然被追问：

> 本体自己也很重吧——**它自己烧了多少？省下的够不够覆盖它自己？**

核查发现：收益侧已存在**三套**「省了多少」（规则裸奔基线 / 审计事件实测 / DiD 实测反推），而**成本侧一个都没有**——本体自身开销从未被计量，项目自己也不知道本体是不是净亏。

Phase 96 补上成本侧，并在**严格同口径成对**的前提下给出净值。

### HTTP 端点

```text
GET /api/v1/eagle/roi?days=7
```

`days` = 统计窗口天数（1~90，缺省 7）。

### 返回字段

| 字段 | 含义 |
|---|---|
| `scope` | 统计口径：`global`（全局——有效性账本与注入账本均无 Agent 维度） |
| `summary.benefit.did_net_avoided_tokens` | 收益 A：DiD 实测反推净避免 token（**保守**；`null` = 无可判定处方） |
| `summary.benefit.did_decidable` | 收益 A 对应的可判定处方数 |
| `summary.benefit.ledger_saved_tokens` | 收益 B：有效性账本规则裸奔基线节省 token（**乐观**） |
| `summary.benefit.ledger_calls` | 收益 B 的记账调用次数 |
| `summary.cost.injection_tokens` | 成本 ① 注入 Agent 上下文的 token（采用口径下的合计） |
| `summary.cost.body_output_tokens` | 成本 ② 本体自身 MCP 调用输出 token（审计事件口径） |
| `summary.cost.body_output_calls` | 成本 ② 对应的本体调用次数 |
| `summary.cost.body_hook_p95_us` / `body_hook_avg_us` | 成本 ③ 本体处理延迟 P95 / 均值（**单列不折算成 token**） |
| `summary.cost.body_hook_calls` / `body_hook_measured_calls` | 成本 ③ 的 hook 事件总数 / **有耗时计量**的条数（覆盖率） |
| `summary.injection.measured_tokens` / `measured_count` | 注入成本**实测**口径（`pop_rx_cache` 真正消费时记账） |
| `summary.injection.reconstructed_tokens` / `reconstructed_count` | 注入成本**重建**口径（**按每条处方**回溯其推送时刻的回灌文本；token 合计与条数同单位） |
| `summary.injection.adopted` | 采用的口径：`measured` / `reconstructed` / `none` |
| `summary.injection.deviation_pct` / `deviation_alert` | 双口径偏差（%）与是否超阈值（30%） |
| `summary.net.prescription_chain_net_tokens` / `prescription_chain_roi` | 处方链自净收益 = **A − ①** 与 ROI |
| `summary.net.body_net_tokens` / `body_roi` | 全本体净收益 = **B − ① − ②** 与 ROI |
| `summary.net.negative` / `top_cost_item` | 净值是否转负 / 净亏时的最大成本项 |
| `summary.verdict` / `verdict_note` | 总判定：`positive` / `negative` / `neutral` / `insufficient_data` + 说明 |
| `summary.audit_truncated` | 审计事件是否被查询上限截断 |
| `discipline[]` | 9 条诚实性纪律（三端同源复用） |
| `basis_note` | 口径声明（含注入口径来源、延迟覆盖率、截断披露） |

> [!WARNING] **三套口径不可相加、不可互相替代、不可取平均。** A（DiD 实测反推，偏保守）、B（规则裸奔基线，偏乐观）、注入账本（实测/重建）各自成对使用；代码层用两个物理隔离的纯函数落地，从结构上杜绝混算。

### Web UI

Eagle 效能画像面板新增「💰 本体净值账（Phase 96：省了多少 − 自己花了多少？）」区：
全本体净收益 / 处方链自净收益 / 全本体 ROI / 注入成本 / 本体调用输出 / 判定 六项 KPI，
收益表（A、B 两口径）与成本表（注入、本体调用输出、本体处理延迟）双栏布局，
外加注入双口径偏差告警、口径声明与 9 条诚实性纪律折叠区。

### CLI

```bash
agent-body audit eagle roi --days 7              # 表格：收益两口径 / 成本三项 / 净值与 ROI / 纪律清单
agent-body audit eagle roi --json                # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "roi", "days": 7}}
```

> [!NOTE] 延迟口径只统计 `elapsed_us > 0` 的事件——`elapsed_us == 0` 表示「**未记录耗时**」而非「零耗时」，覆盖率在 `basis_note` 中披露。零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 28 / 43）。

---

## Phase 97：随机化对照组（严格 A/B · 因果校准）

### HTTP 端点

```
GET /api/v1/eagle/experiment?days=<N>
```

`days` 缺省 7，范围 1~90（与净值账 / 净贡献趋势同源，共用 Eagle 卡片工具条的 `#eagle-days`）。

### 返回字段

| 字段 | 含义 |
|---|---|
| `summary.window_days` | 统计窗口天数 |
| `summary.has_assignments` | 账本中是否存在任何分配记录（区分「实验未开」与「开了但没数据」） |
| `summary.salt` / `other_salt_records` | 本轮随机化盐；**不同盐不混池**，被排除的其他盐记录数 |
| `summary.total_assignments` | 窗口内分配总数 |
| `summary.treatment` / `summary.control` | 立即臂 / 延迟臂统计：`sessions`（**统计单元=会话**）/ `records` / `decidable_records` / `decidable_rate`（**差分流失率**）/ `mean_delta` / `mean_did` / `pending` / `insufficient` / `onset_verified` / `onset_outside_window` / `onset_unknown` / `delivered` / `deferred` / `expired` / `budget_rejected` / `mean_delivered_bytes` |
| `summary.ate` | ① **随机化因果效应** = 处理臂会话级组内变化均值 − 延迟臂均值 |
| `summary.ate_common` | ① 的同子集版本（仅用「观察性 DiD 也算得出」的会话，与 ②③ 同集可比） |
| `summary.observational_did` | ② **观察性 DiD 估计**（Phase 94 同款估计器，相关而非因果） |
| `summary.placebo_did` | ③ **安慰剂估计**（延迟臂真实效应为 0，应为 0；偏离即假阳性） |
| `summary.bias` | **观察性估计的偏差** = ② − ①（同子集） |
| `summary.ate_onset_verified` | 次要估计：仅用「治疗已落地在结局窗内」的记录 |
| `summary.verdict` / `verdict_note` | `causal_confirmed` / `not_attributed` / `contradicted` / `insufficient_data` + 说明 |
| `records[]` | 逐条明细：分配、组内变化、观察性 DiD、判定、治疗落地时刻、生效状态 |
| `discipline[]` | 10 条诚实性纪律（三端同源复用） |
| `basis_note` | 口径声明（窗口锚点、三个数定义、差分流失、落地核实、两臂投递体积、投递状态、盐与排除记录数、口径断层披露） |

> [!WARNING] **①②③ 必须同源同集才可比。** 三个数全部由 `attribution::attribute_effect_refs` **一个函数**重算；②③ 与「偏差」只在「观察性 DiD 也算得出」的**同一子集**上计算（siblings 统一取自 AB 账本，保证两臂的同窗污染排除集合对称）。③ 是**安慰剂**——延迟臂真实效应为 0，它的偏离就是估计器的假阳性幅度，不得当噪声丢弃。

### Web UI

Eagle 效能画像面板新增「🧪 随机化对照组（Phase 97：相关 → 因果 + 观察性偏差校准）」区：
① 随机化因果效应 / ② 观察性 DiD 估计 / ③ 安慰剂估计 / 偏差（② − ①）/ 延迟臂可判定占比 / 判定 六项 KPI，
分组样本表（两臂会话 / 分配 / 可判定）与偏差校准表（三个数 + 偏差 + 次要估计）双栏布局，
外加延迟臂投递状态、口径声明与 10 条诚实性纪律折叠区。

### CLI

```bash
agent-body audit eagle experiment --days 7            # 表格：三个数 / 偏差校准 / 分组样本 / 纪律清单
agent-body audit eagle experiment --json              # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "experiment", "days": 7}}
```

### 如何开启实验

```toml
[runtime]
token_guard_eagle_ab_enabled = true          # 默认 false；开启即代表知情同意
token_guard_eagle_ab_control_pct = 50         # 分入延迟臂的会话比例（%）
token_guard_eagle_ab_defer_seconds = 600      # 延迟投递时长（程序强制下限 = 结局窗 + 60s）
token_guard_eagle_ab_salt = "v1"              # 换盐即换一轮实验，不同盐不混池
```

> [!NOTE] **延迟不是剥夺**：延迟臂的处方照常生成、照常沉淀经验，只是延后投递；到期必投，投不出去记 `expired` 并披露，绝不静默丢弃，也不补投到别的会话。**实践代价**：会话通常在延迟时长（默认 600s）内结束，故延迟在实践中常表现为「这一轮不给指引」——用 `token_guard_eagle_ab_control_pct` 调节比例即可。实验开启期间，Phase 94/95/96 的处方样本**只含立即臂**，跨期数字不可直接比较（净值账 `basis_note` 已显式披露该口径断层）。零新增 SQLite 表 / Cargo 依赖 / MCP 顶层工具（维持 28 / 43）。

---

## Phase 98：机制级随机实验（本体节流机制的因果节省）

### HTTP 端点

```
GET /api/v1/eagle/mechanism?days=<N>&mechanism=<guard|distill|read_ledger>
```

`days` 缺省 7，范围 1~90；`mechanism` 缺省 `guard`。

### 返回字段

| 字段 | 含义 |
|---|---|
| `summary.mechanism` | 本次考察的机制标识 |
| `summary.has_assignments` / `total_sessions` | 窗口内是否存在分配记录 / 会话数 |
| `summary.treatment` / `summary.control` | 立即臂 / 延迟臂：`sessions`（随机化单元=统计单元=会话）/ `decidable_sessions` / `decidable_rate` / `mean_outcome_tokens` / `mean_applied_saved_tokens` / `deferred` / `delivered` / `expired` / `interventions`（窗内干预数）/ `applied_interventions` / `out_of_window_interventions`（窗外干预数，单列披露） |
| `summary.ate_saved_tokens` | ① **随机化因果效应**（token）：延迟臂平均输出 − 立即臂平均输出，**正值 = 机制省下的 token** |
| `summary.ate_clean_saved_tokens` | ①' **干净对比**：仅用「其它机制均在立即臂」的会话（隔离机制间耦合） |
| `summary.counterfactual_saved_tokens` | ② **本体反事实估算**（立即臂已生效干预的节省估算） |
| `summary.bias_tokens` | **偏差 = ② − ①**（正值 = 本体自估高于因果效应） |
| `summary.placebo_ate_mean` / `placebo_ate_p95` | ③ **安慰剂**（标签打乱重算 200 轮）的 \|ATE\| 均值与 95 分位 |
| `summary.exceeds_placebo` | 真实效应是否显著超出安慰剂分布（未超出 → 判「不可归因」） |
| `summary.verdict` / `verdict_note` | `causal_confirmed` / `not_attributed` / `contradicted` / `insufficient_data` + 说明 |
| `records[]` | 逐会话明细：臂、分配/应生效时刻、状态、结局 token、已生效与被搁置的节省字节、窗内干预次数、窗外干预次数 |
| `discipline[]` | 12 条诚实性纪律（三端同源复用） |
| `basis_note` | 口径声明（分组口径、结局量定义、三数定义、不可相加纪律） |

> [!WARNING] **符号与 Phase 97 相反**：本视图的 ATE 为**正值 = 机制省下的 token**（Phase 97 处方 ATE 衡量命中率下降，负值更好）。①②③ 三套口径**不可相加**；偏差仅作对照，不进净值公式。

### Web UI

Eagle 效能画像面板新增「🎲 机制随机实验（Phase 98）」区：① 随机化 ATE / ①' 干净对比 / ② 反事实估算 / ③ 安慰剂 95 分位 / 偏差（② − ①）/ 判定 六项 KPI，
分组样本表与三个数偏差校准表双栏布局，外加延迟臂机制状态、口径声明与 12 条诚实性纪律折叠区。

### CLI

```bash
agent-body audit eagle mechanism --days 7 --mechanism guard   # 表格：三个数 / 偏差校准 / 分组样本 / 纪律清单
agent-body audit eagle mechanism --json                       # 结构化输出
```

### MCP

```json
{"name": "body_audit_query", "arguments": {"view": "mechanism", "days": 7, "mechanism": "guard"}}
```

### 如何开启实验

```toml
[runtime]
token_guard_mech_ab_enabled = true          # 默认 false；开启即代表知情同意
token_guard_mech_ab_control_pct = 50         # 分入延迟臂的会话比例（%）
token_guard_mech_ab_defer_seconds = 600      # 延迟生效时长（程序强制下限 = 结局窗 + 60s）
token_guard_mech_ab_salt = "v1"              # 机制随机化盐（与 Eagle 处方盐独立，不混池）
token_guard_mech_ab_mechanisms = "guard,distill,read_ledger"   # 参与随机化的机制清单
```

> [!NOTE] **延迟不是剥夺**：延迟臂的机制在 `deliver_at` 前**不生效**，到期**自动恢复生效**；会话先结束记 `expired` 并披露。分组按 `sha256(salt|机制|会话)` 决定，各机制**臂间独立**（避免共臂污染）。机制级随机化只在**具备会话标识的 hook bridge 路径**生效（MCP `body_hook_pre` 无会话标识，不参与分组）。`watermark` 与 `AOPCC 自愈` **不参与**（前者因果链断在提示处，后者关掉等于让 Agent 重复撞墙），见 Phase 99 预留。
