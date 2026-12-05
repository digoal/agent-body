# 04 — Agent 接入与 MCP 协议指南（MCP Integration）

> **章节目标**: 指导 AI Agent 大脑（如 Claude Desktop、Cursor、Antigravity、Codex 等）通过标准 Model Context Protocol (MCP) 原生挂载并接入 **Agent 本体（Agent Body）**。

---

## 1. MCP 协议工作模式

Agent Body 原生内置了轻量级、无依赖的 JSON-RPC 2.0 stdio 服务端。

```mermaid
sequenceDiagram
    participant Agent as "瞬态大脑 (Claude / Cursor / AGY)"
    participant Agent Body as "agent-body mcp (Agent 本体 stdio 进程)"
    participant SQLite as "body.db"

    Agent->>Agent Body: JSON-RPC "initialize"
    Agent Body-->>Agent: capabilities (tools: true), serverInfo
    Agent->>Agent Body: JSON-RPC "tools/list"
    Agent Body-->>Agent: 返回 43 个原生工具列表与 JSON Schema
    Agent->>Agent Body: JSON-RPC "tools/call" (body_brief)
    Agent Body->>SQLite: 聚合查询物理感官、规约、海马体与跨大脑接力胶囊
    Agent Body-->>Agent: 返回结果内容文本
```

- **通信方式**: Stdio（标准输入/输出），按换行符（`\n`）分隔 JSON-RPC 报文；
- **启动命令**: `agent-body mcp`；
- **零外部端口依赖**: 不占用本地 TCP 端口，物理级进程隔离，随 Agent 会话启停。

---

## 2. 客户端配置指南

### 2.1 Claude Desktop 配置
在 Claude Desktop 配置文件中（Linux: `~/.config/Claude/claude_desktop_config.json` 或 macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`）添加。确保 `~/.local/bin` 已加入客户端进程的 `PATH`：

```json
{
  "mcpServers": {
    "agent-body": {
      "command": "agent-body",
      "args": ["mcp"]
    }
  }
}
```

### 2.2 Cursor 配置
在 Cursor Settings -> Features -> MCP Servers 中新增：
- **Name**: `agent-body`
- **Type**: `command`
- **Command**: `agent-body mcp`

---

## 3. 43 个原生 MCP 工具标准字典

Agent 本体向瞬态大脑暴露 43 个原子级感官、反射、海马体与稳态协同工具：

| MCP 工具名 | 核心功能 | 核心参数说明 |
|---|---|---|
| `body_brief` | 一键获取宿主硬件、活跃任务、资产、记忆简报与 AOPCC 开工乐观直通租约 (`<=120 tok`) | `query`, `session_id`, `budget_tokens` |
| `body_placement_suggest` | 索取新文件/工程的标准存放路径与命名建议 | `object_type`, `name`, `intent`, `security_level` |
| `body_placement_rules` | 查看生效的 8 大目录放置规范 | 无 |
| `body_placement_learn` | 放置规范自演化：聚类挖掘新规则候选与持久化 | `min_samples`, `accept` |
| `body_asset_search` | 全信号 Omni-RRF + 知识网络召回已知纳管资产（支持三级 Token 披露与多模态/KV 过滤） | `query`, `limit`, `detail_level` (`micro`/`standard`/`full`), `asset_type`, `modality`, `kv_filter`, `graph_hops`, `fuzzy`, `include_links` |
| `body_asset_register` | 手动注册一个新资产对象 | `path`, `type`, `owner`, `desc` |
| `body_asset_scan` | 触发指定目录白黑名单分级扫描（含纯 Rust 多模态 L1A 提取、`schema_version=2.0` 回填与可选 Know-How/Ollama 标注） | `path`, `enrich_with_ollama`, `enrich_limit`, `mine_knowledge`, `extract_knowhow`, `backfill_multimodal` |
| `body_env_processes` | 检索当前运行的普通任务进程 (过滤底噪与脱敏 cmdline) | 无 |
| `body_env_show` | 查看系统硬件规格 (CPU/内存/磁盘) | 无 |
| `body_env_gc` | 宿主垃圾回收：安全清理超期临时文件与孤儿进程 | `tmp_dir`, `max_age_hours`, `apply` |
| `body_port_check` | 端口防撞检测与空闲可用端口推荐 | `port`, `suggest_count` |
| `body_memory_add` | 写入跨会话长期记忆（支持 `pg_tx` 双时态写穿与 CAS 纪元校验；内置存储支持 RFC3339 `expires_at`，到期停止召回并由后台归档） | `memory_type`, `content`, `summary`, `tags`, `expires_at`, `fact_key`, `evidence_tier`, `expected_epoch` |
| `body_memory_search` | 语义+全文混合 RRF 检索记忆（支持 `pg_tx` `as_of_epoch` 时间旅行与历史版本） | `query`, `limit`, `hybrid`, `as_of_epoch`, `include_history`, `tenant_scope` |
| `body_memory_audit` | 长期记忆体检：认知矛盾对、衰减淘汰、PG 事务健康 (`tx_status`)、墓碑失效、M2 睡眠整理与 M3 旁路快权重控制 (`fast_weight_action`) | `archive_id`, `tx_status`, `tombstone_fact_key`, `sleep_action`, `force`, `fast_weight_action`, `target_epoch`, `snapshot_id`, `base_model_id` |
| `body_links_query` | 查询实体双向依赖与 `L1/L2/L3` 分层有向加权属性图谱 | `type`, `id`, `max_hops`, `min_weight`, `include_semantic` |
| `body_links_visualize` | 导出当前实体拓扑关系为 Mermaid 架构图 (支持触发 L2/L3 挖掘) | `limit`, `discover_semantic` |
| `body_links_impact` | 变更爆炸半径推演 (加权衰减 BFS，支持 `L1+L2` 基准与可选 `L3` 语义) | `target`, `max_depth`, `min_weight`, `include_semantic` |
| `body_links_audit` | 全局依赖断链审计 (缺失文件/离线端口) | `fix_dangling` |
| `body_links_repair` | 断链智能修复与重定向推演 (生成 patch 或自动应用) | `apply` |
| `body_codegraph_bridge` | CodeGraph 宏微联邦联动与符号调用方下钻 | `path`, `symbol` |
| `body_changes_since` | 查看自指定时间点以来的宿主环境变更历史 | `since`, `limit` |
| `body_session_close` | 会话完工结算与垃圾回收 | `session_id`, `clean_temp` |
| `body_fact_query` | 宿主机客观事实图谱查询 (工具能力/端口/Systemd/Cron/资料) | `query`, `fact_type` |
| `body_hook_pre` | Agent 工作流前置检查钩子 (AOPCC 三态并发路由、端口防撞、协作锁、爆炸半径) | `tool_name`, `args` |
| `body_hook_post` | Agent 工作流后置通知与 AOPCC 自愈钩子 (成功自动建档/刷新拓扑；`success=false` 触发 `<2ms` 碰壁处方注入) | `tool_name`, `args`, `success`, `error_output` |
| `body_hook_generate` | Agent 客户端 Hook 自动生成器 (AGY / Cursor / Claude / Git) | `client`, `out_dir`, `dry_run` |
| `body_lock_acquire` | 获取多 Agent 资源协作互斥锁 (端口/目录/服务/文件) | `resource_type`, `resource_id`, `scope`, `holder_agent`, `ttl_seconds` |
| `body_lock_release` | 释放指定资源协作互斥锁 | `lock_id`, `holder_agent` |
| `body_lock_list` | 列出当前所有活跃的协作互斥锁 | `resource_type` |
| `body_analytics_heatmap` | 宿主变更活跃度热力图与密度聚合分析 (DuckDB) | `days` |
| `body_analytics_trend` | 资产增长趋势与类别分布聚合统计 (DuckDB) | `metric`, `days` |
| `body_analytics_export` | 导出宿主分析数据为 Parquet 列存文件 (DuckDB) | `table`, `output_path` |
| `body_mcp_catalog` | 扫描/列出/路由宿主机已纳管的 MCP Server 与工具摘要 | `action`, `query`, `limit` |
| `body_skill_route` | 扫描 120+ SKILL 目录并按 Token 预算防爆路由推荐 Top-K | `action`, `intent`, `budget_tokens`, `max_skills` |
| `body_service_contact` | 外部可用服务通讯录管理（脱敏登记、查询与健康探活） | `action`, `service_name`, `endpoint`, `auth_env_var` |
| `body_lock_wait` | 排队等待获取协作锁，支持超时与主动唤醒（含死锁拦截） | `resource_type`, `resource_id`, `holder_agent`, `wait_timeout_ms` |
| `body_lock_deadlock_check` | 运行 Wait-For Graph (WFG) 环路检测，诊断多 Agent 死锁 | 无 |
| `body_mesh_query` | `MeshEnvelope v1.0` HMAC 防重放联邦协同：ping/facts/locks/port/acquire/跨机图谱/脱敏对话/<=10MB 沙盒投递 | `action`, `port`, `peer`, `query`, `thread_id`, `intent`, `content`, `file_path`, `transfer_id` |
| `body_demo_scenario` | Web 路演与黑屏同源场景演示引擎（7 大剧目、ROI、43/43 Parity、沙盒重置） | `action`, `scenario_id` |
| `body_benchmark` | 实证 Benchmark v4.1 对照评测（`W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4`）与生产效能账本（`PR-01~16`） | `action`, `suite`, `track`, `save`, `run_id`, `run_a`, `run_b`, `window`, `tool_filter`, `format`, `limit` |
| `body_feedback` | 使用反馈总账 (`user_feedback.md`) 读写沉淀、`reconcile` 信息新鲜度对账与 `P1~P5` 自进化对比探针 | `action`, `category`, `priority`, `title`, `evidence`, `target`, `auto_heal`, `auto_feedback` |
| `body_audit_query` | 双域全链路行为审计 (`IN_AGENT` + `OUT_OF_AGENT`)、因果钻取、DuckDB OLAP 导出与租约滑窗自进化；`view="eagle"` 鹰眼行为诊断，`view="efficiency"` Agent 效能画像与浪费点归因（含 `remedies` 会话级处方数组与 `effects` / `effect_summary` 疗效字段，Phase 91~92），`view="baseline"` Agent 级画像基线与劣化告警（Phase 93：`verdict` / `verdict_reason` / `baseline_candidates` / `deviations` / `alerts` / `basis_note`），`view="attribution"` 处方归因（Phase 94：`summary` 净贡献率 + `attributions` 逐条 DiD 结论，处理组 vs 未受处方对照组），`view="contribution"` 本体净贡献趋势（Phase 95：`summary` 累计净额/归因率/趋势 + `daily` 日度曲线 + `by_agent` Agent 维度 + `records` 逐条明细 + `discipline` 诚实性纪律清单；用 `days` 指定窗口天数 1~90），`view="roi"` 本体净值账（Phase 96：`summary` 收益两口径 / 成本三项 / 净值与 ROI / 判定 + `discipline` 9 条诚实性纪律清单；本体自身开销 vs 本体收益，严格同口径成对），`view="experiment"` 随机化对照组（Phase 97：`summary` 三个数（① 随机化 ATE 因果 / ② 观察性 DiD 相关 / ③ 安慰剂估计）+ 偏差（② − ①）+ 两臂会话级统计与差分流失率 + `discipline` 10 条诚实性纪律清单；真随机分组把「相关」升级为「因果」，实验默认关闭需在配置中开启），`view="mechanism"` 机制级随机实验（Phase 98：`summary` 三个数（① 随机化 ATE 因果，**正值 = 机制省下的 token** / ② 本体反事实估算 / ③ 标签打乱安慰剂）+ 偏差（② − ①）+ 干净对比 + 两臂会话级统计 + `discipline` 12 条诚实性纪律清单；用 `days` 指定窗口天数 1~90、`mechanism` 指定机制 guard/distill/read_ledger；实验默认关闭需在配置中开启） | `action`, `view`, `mode`, `agent_id`, `conv_id`, `mechanism`, `top_n`, `domain`, `actor_kind`, `category`, `outcome`, `trace_id`, `window`, `auto_feedback`, `output_path` |
| `body_state` | Agent 本体中枢：六器官自省 (`manifest`)、五维稳态 (`vitals`)、四级包络 (`envelope`)、跨大脑接力 (`handoff_save`/`handoff_resume` 含 `ContinuityCapsule v2` 热挂)、`L1` 自愈 (`heal`)、多本体发现 (`peers`)、三态运行模式/Shadow A/B (`runtime_status`/`runtime_mode`/`ab_compare`/`ab_report`)、性能体检剖析 (`perf_snapshot`/`perf_report` 兼容 `perf_awr`/`perf_tune`/`delete_snapshot`/`delete_perf_report` 兼容 `delete_awr_report`) 与实时会话观测 (`sessions`/`tool_stats` 兼容 `statements`/`dashboard`) | `action`, `mode`, `mcp_profile`, `shadow_primary`, `query`, `window`, `from_brain`, `session_id`, `goal_summary`, `active_files`, `verified_facts`, `open_blockers`, `next_step_hint`, `checkpoint_id`, `base_model_id`, `fast_weight_snapshot_id`, `check_action`, `target`, `dry_run`, `label`, `set_baseline`, `snap_a`, `snap_b`, `vs_baseline`, `target_id`, `ttl_secs`, `window_secs`, `top_n`, `buckets`, `sort_by`, `limit` |

> [!TIP] **实时会话观测三兄弟**（`body_state` 的 action 分支，不新增工具数，工具总数维持 43）：
>
> | action | 返回 | 用途 |
> |---|---|---|
> | `sessions` | `active_sessions[]` | 当前 TTL 窗口内的活跃/空闲/错误会话实时活动列表 |
> | `tool_stats`（兼容别名 `statements`） | `SessionToolStatsReport` | 工具耗时画像 Top-N + 跨 Agent P95 时序趋势 |
> | `dashboard` | `SessionDashboard` | 会话维度 Top-N 排行 + S0~S8 确定性洞察 + 可复算健康分 |
>
> ```json
> {"name": "body_state", "arguments": {"action": "dashboard", "ttl_secs": 60, "top_n": 5}}
> ```

---

## 4. MCP Stdio 通信协议报文示例

### (1) 初始化握手 (`initialize`)
**请求**:
```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"antigravity","version":"1.0"}}}
```
**响应**:
```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"agent-body","version":"1.1.0"}}}
```

### (2) 工具调用 (`tools/call`) — 放置建议
**请求**:
```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "method": "tools/call",
  "params": {
    "name": "body_placement_suggest",
    "arguments": {
      "type": "script",
      "name": "sec_fetcher",
      "intent": "抓取上市公司财报"
    }
  }
}
```
**响应**:
```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "result": {
    "content": [
      {
        "type": "text",
        "text": "╔═══════════════════════════════════════════════════════╗\n║             Agent Body 对象放置与路径建议                ║\n╚═══════════════════════════════════════════════════════╝\n推荐目标路径:   \"/root/new/shared_proj/sec_fetcher/\"\n命中规范规则:   shared_tools\n..."
      }
    ]
  }
}
```

### (3) 工具调用 (`tools/call`) — 运行实证 Benchmark 与审计账本 (`body_benchmark`)
支持 `action`: `"workloads" | "run" | "report" | "ledger" | "compare" | "export" | "reset" | "competitors"`（默认为 `"report"`）。

**请求（真机跑批全量套件 v4.1）**:
```json
{
  "jsonrpc": "2.0",
  "id": 3,
  "method": "tools/call",
  "params": {
    "name": "body_benchmark",
    "arguments": {
      "action": "run",
      "suite": "full",
      "save": true
    }
  }
}
```

**请求（审计过去 7 天生产效能存证账本）**:
```json
{
  "jsonrpc": "2.0",
  "id": 4,
  "method": "tools/call",
  "params": {
    "name": "body_benchmark",
    "arguments": {
      "action": "ledger",
      "window": "7d",
      "limit": 20
    }
  }
}
```

### (5) 精简发行版 stdio MCP 与 `obs_telemetry` 算子（Phase 70~74）
`agent-body-probe mcp` 与 `agent-body-dba mcp` 基于微内核 `KernelDispatcher` 暴露单点派发工具集（含第 10 个扩展 `contrib/obs_telemetry` 提供的 `body_obs_metrics` 与 `body_obs_diagnose`）；旗舰版可通过已有 `body_state` 的 `action="metrics"` 获取同等 OpenMetrics/JSON 遥测（维持 43 个原生工具零膨胀，第 11 扩展 `contrib/mem_pg_tx` 负责 M1~M3 事务记忆与旁路快权重控制面）：

```json
{
  "jsonrpc": "2.0",
  "id": 6,
  "method": "tools/call",
  "params": {
    "name": "body_state",
    "arguments": {
      "action": "metrics",
      "format": "json"
    }
  }
}
```
- 精简探针版 `agent-body-probe mcp` 内置 `body_obs_metrics`（`obs metrics`）、`body_obs_diagnose`（`obs diagnose`，输出 `OBS-01~05` 异常规则与 W3C `traceparent`）及 `body_aiops_evidence_pack`。
- **MCP Schema 减税与 PreToolUse Token 守卫（Phase 58 / Phase 80）**：默认 `mcp_profile = "core"` 仅暴露并允许调用 10 个核心工具；可设 `"dev"` 使用 18 个高频研发工具（实测较 `full` 43 工具立减 **58.1%** 工具数、约省 **51.6%** Schema 上下文税），或显式设 `"full"` 恢复 43 工具。Profile 同时约束 `tools/list` 与 `tools/call`，越权直调会被拒绝。`body_hook_pre` 原生集成 `TokenGuardEngine`，支持拦截噪音目录/锁文件/单行压缩文本并返回大文件切片及搜索截断 `overwrite`。
支持 `action`: `"list" | "add" | "sync" | "reconcile" | "probes"`（默认为 `"list"`）。

```json
{
  "jsonrpc": "2.0",
  "id": 5,
  "method": "tools/call",
  "params": {
    "name": "body_feedback",
    "arguments": {
      "action": "probes",
      "auto_heal": true,
      "auto_feedback": false
    }
  }
}
```
