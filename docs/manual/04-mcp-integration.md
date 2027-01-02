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
    Agent Body-->>Agent: 返回对应档位工具列表与 JSON Schema (core 10 / dev 21 / ops 23 / full 47)
    Agent->>Agent Body: JSON-RPC "tools/call" (body_brief)
    Agent Body->>SQLite: 聚合查询物理感官、规约、海马体与跨大脑接力胶囊
    Agent Body-->>Agent: 返回结果内容文本
```

- **通信方式**: Stdio（标准输入/输出），按换行符（`\n`）分隔 JSON-RPC 报文；
- **启动命令**: `agent-body mcp`；
- **零外部端口依赖**: 不占用本地 TCP 端口，物理级进程隔离，随 Agent 会话启停。

---

## 2. 客户端配置指南

### 2.1 客户端配置文件位置总览

不同客户端的 MCP 配置挂载路径如下（安装 `init` 时也会在终端打印对应客户端的接入片段；请确保 `~/.local/bin` 已加入客户端进程的 `PATH`）：

| 客户端 | 配置文件路径 / 接入方式 | 卸载时对应清理位置 |
|---|---|---|
| **Claude Code** | `~/.claude.json`、`<repo>/.mcp.json` 或直接运行 `claude mcp add agent-body -- agent-body mcp` | `~/.claude.json` / `<repo>/.mcp.json` |
| **Claude Desktop** | Linux: `~/.config/Claude/claude_desktop_config.json` / macOS: `~/Library/Application Support/Claude/claude_desktop_config.json` | 同左 |
| **Codex** | `~/.codex/config.toml` | `~/.codex/config.toml` |
| **Cursor** | `~/.cursor/mcp.json`（或 Cursor Settings -> Features -> MCP Servers） | `~/.cursor/mcp.json` |
| **Antigravity (`agy`)** | `~/.gemini/config/mcp_config.json` (CLI) / `~/.gemini/antigravity/mcp_config.json` (IDE) | `~/.gemini/config/mcp_config.json` (CLI) / `~/.gemini/antigravity/mcp_config.json` (IDE) |
| **Hermes** | Hermes MCP 配置（`agent-body init --client hermes` 自动打印片段） | 移除对应 `mcpServers.agent-body` 条目 |

### 2.2 Claude Desktop / JSON 客户端通用配置
在对应客户端 JSON 配置文件中添加以下片段（Codex TOML 片段由 `agent-body init --client codex` 自动打印；对于不继承交互式 `PATH` 的 GUI 客户端，建议直接填入 `init` 输出中的绝对路径如 `~/.local/bin/agent-body`）：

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

### 2.3 MCP 档位 × 工具 × 关键参数权威矩阵

通过 `agent-body init --profile <core|dev|ops|full>` 或 `~/.agent-body/config.toml` 的 `[runtime].mcp_profile` 切换暴露给大脑的 MCP 工具面（以下以实测 `tools/list` 为准）：

| 档位 (`mcp_profile`) | 工具数 | `body_state` 可用 `action` | `include_receipt` (`body_brief` / `body_memory_search`) | 记忆退役 / 历史追溯 (`retire_id` / `history_id`) |
|---|---|---|---|---|
| **`core`（默认，别名 `minimal`）** | **10**（`tools` 数组 **`4,024 B`**，含 `47/47` 标准 `annotations`，无 `annotations` 时 `3,589 B`；较 `full` `71,028 B` 省 **`94.3%`**） | `7` 个：`manifest`, `vitals`, `envelope`, `handoff_save`（必填 `goal_summary`，兼容别名 `goal`）, `handoff_resume`, `heal`, `locks`（配合 `lock_action`: `list`/`check`/`acquire`/`renew`/`release`；`core` 精简保留 `23` 个常用参数，含 `scope`, `holder_agent`, `fencing_token`, `approval_token`） | ✅ **已内置可用** | 请用 CLI：`agent-body memory audit --retire-id <ID>`（追溯用 `--history-id <ID>`） |
| **`dev`** | **21**（`tools` 数组 **`30,739 B`**，含 `annotations`，`9 eager / 12 deferred`；较 `full` 省 **`56.7%`**） | `78` 个（`DEV_BODY_STATE_ACTIONS`，经 4 个领域工具暴露，`tools/list` 隐藏巨型 `body_state`）：在 `core` 基础上开放 `evolution_{obs,snapshot}`、`feature_scorecard`、`sovereign_ledger`、`fact_*`、`memory_{quarantine,demoted,conflicts,override,detail,quality,boost,downweight,govern}`、`skill_*`、`artifacts_*`/`artifact_*`、`session_*`、`anti_entropy_*`、`asset_segments`、`sessions`、`tool_stats`、`dashboard`，以及 `undo_*`/`preflight_edit`/`taint_*`/`task_*`/`work_receipt_*`/`idempotency_list`/`approval_*`/`saga_*`/`change_window_status`、`role_{list,recall}`、`issue_{candidates,draft,mark}`、`emp_card`（注：`shift_dispatch`/`shift_complete` 与 RFC 40 的 `emp_self_retro`/`emp_retro_commit`/`emp_exec_summary`/`emp_hr_funnel` 仅在 `ops`/`full` 开放；屏蔽 `memory_demote`, `memory_restore`, `runtime_mode`, `peers`, `perf_*`, `audit_pending_intents`, `memory_trust_update` 等运维动作） | ✅ **可用** | 请用 CLI：`agent-body memory audit`（或切至 `full`） |
| **`ops`** | **23**（`tools` 数组 **`34,093 B`**，含 `annotations`，`9 eager / 14 deferred`，较 `full` 省 **`52.0%`**） | `105` 个（与 `full` 共享 `ALL_BODY_STATE_ACTIONS`，经 4 个领域工具暴露，`tools/list` 隐藏 `body_state`）：覆盖全部 `dev` 动作，并额外开放 `peers`, `runtime_mode`, `runtime_status`, `ab_report`, `ab_compare`, `metrics`, `statements`, `perf_*`/`delete_*`, `memory_trust_update`, `memory_demote`, `memory_restore`, `audit_pending_intents`、`shift_dispatch`/`shift_complete` 与 RFC 40 四动作（`emp_self_retro`, `emp_retro_commit`, `emp_exec_summary`, `emp_hr_funnel`） | ✅ **可用** | 请用 CLI：`agent-body memory audit`（或切至 `full`） |
| **`full`** | **47**（`tools` 数组 **`71,028 B`**（`gw_full` 聚合代理视图 `70,230 B`），含 `47/47` 标准 `annotations`，`9 eager / 38 deferred`；`body_state` 已标注 `defer_loading: true`） | `105` 个（`ALL_BODY_STATE_ACTIONS`，同 `ops`；同时保留历史 `body_state` 与 4 个领域工具） | ✅ **可用** | ✅ **唯一暴露 `body_memory_audit` 工具**（参数含 `retire_id` / `history_id` / `expected_version` 等） |

> **`core` 档位（别名 `minimal`）10 个核心工具清单**：`body_brief`、`body_placement_suggest`、`body_asset_search`、`body_memory_add`、`body_memory_search`、`body_port_check`、`body_links_impact`、`body_fact_query`、`body_hook_pre`、`body_state`。

<details>
<summary><b>可复现 `tools/list` 体积实测命令（先执行 `agent-body init --profile core`）</b></summary>

```bash
printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"check","version":"1.0"}}}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' \
  | agent-body mcp \
  | python3 -c 'import json,sys; line=[l for l in sys.stdin if "\"id\":2" in l or "\"id\": 2" in l][0].strip(); r=json.loads(line); res=r["result"]; ts=res["tools"]; d=lambda o:len(json.dumps(o,separators=(",",":"),ensure_ascii=False).encode()); arr=[t["inputSchema"] for t in ts]; s=sum(d(t["inputSchema"]) for t in ts); print(f"count={len(ts)} tools={d(ts)}B result={d(res)}B resp={len(line.encode())}B inputSchema_arr={d(arr)}B inputSchema_sum={s}B")'
```

`core` 档预期输出：`count=10 tools=4024B`（含标准 `annotations` 字段；严格 `< 4096 B`）。

</details>

### 2.4 MCP Gateway 聚合代理模式（`agent-body mcp --gateway`）

当你同时挂载多个外部 MCP Server（如数据库、代码图谱、云厂商工具）时，可把它们收敛到单入口 **`agent-body mcp --gateway`**：

- **真实 CLI 参数**：`agent-body mcp --gateway [--gateway-profile <minimal|full>]`（也可叠加 `--profile <core|dev|ops|full>` 控制原生工具档位）；
- **Gateway `minimal` vs `full`**：`minimal` 暴露 **10 个 `core` 核心前门工具**（`4,024 B`，含 `annotations`），并对上游扩展工具标记 `defer_loading: true` 以提示客户端按需披露；`full` 在未显式指定 `--profile` 时默认同时将原生工具面提升为 `full`（**47** 工具）；上游工具仍可经 `tools/call` 正常路由并完整经过 Gateway 中间件（Central PDP、IFC 脱敏蒸馏、`TrajectoryGuard` 与双域审计；蒸馏截断后会将脱敏原文落盘并在末尾追加 `full: <path>` 指针）；
- **上游、Pinning 与蒸馏均在 `~/.agent-body/config.toml` 配置**（不存在 `--upstream` / `--upstream-config` / `--pin-file` 等 CLI 参数）：

```toml
[gateway]
enabled = true               # 默认 false；或通过 `agent-body skill gene-install <PATH> --enable-gateway` 自动开启
pin_policy = "fail_closed"   # "fail_closed" | "warn"
timeout_ms = 15000
distill_max_lines = 120
distill_max_bytes = 16384
# 可选挂载 RFC 27 零编译四槽位领域基因包（Reality FDW 因果图谱投影 + R0~R3 四级现实事务守卫 + 达尔文记分卡遥测）
gene_pack_paths = []         # 例如 ["examples/gene_packs/pg-dba/gene_pack.toml"]

[[gateway.upstreams]]
name = "codegraph"
command = "codegraph"
args = ["mcp"]
trusted_sha256 = "<optional-sha256>"
env = {}
```

---

## 3. 47 个原生 MCP 工具标准字典

Agent 本体向瞬态大脑暴露 47 个原子级感官、反射、海马体与稳态协同工具（Wave 8 起 **47/47** 全量附带标准 MCP `annotations`；4 个领域拆分工具紧凑 JSON 在 `dev`/`ops` 双档均 `<= 4,042 B <= 4,075 B`：`dev` 下 `body_handoff` `3,052 B`、`body_governance` `3,581 B`、`body_fact_write` `3,892 B`、`body_ops_state` `2,846 B`；`ops` 下依次为 `3,122 B`、`3,945 B`、`4,002 B`、`4,042 B`；`dev` / `ops` 档位的 `tools/list` 隐藏巨型 `body_state` 并保留其 Thin Facade 兼容调用，仅在标准 MCP `result._meta.deprecated` 注入迁移提示 `replacement_tool` 而不修改 `content[0].text`）：

| MCP 工具名 | 核心功能 | 核心参数说明 |
|---|---|---|
| `body_brief` | 一键获取宿主硬件、活跃任务、资产、记忆简报与 AOPCC 开工乐观直通租约 (`<=120 tok`)，支持按需附加脱敏召回回执 (`RecallReceipt`) | `query`, `session_id`, `budget_tokens`, `include_receipt` |
| `body_placement_suggest` | 索取新文件/工程的标准存放路径与命名建议 | `object_type`, `name`, `intent`, `security_level` |
| `body_placement_rules` | 查看生效的 8 大目录放置规范 | 无 |
| `body_placement_learn` | 放置规范自演化：聚类挖掘新规则候选与持久化（`accept=true` 受 `L2_SUPERVISED` 门控并内置同名/CAS 防覆写保护） | `min_samples`, `accept`, `candidate_id`, `expected_rule_count`, `approval_token` |
| `body_asset_search` | 全信号 Omni-RRF + 知识网络召回已知纳管资产（融合 `asset_segments` 内容/多模态切片召回，支持三级 Token 披露与 KV 过滤） | `query`, `limit`, `budget_tokens`, `detail_level` (`micro`/`standard`/`full`), `domain`, `asset_type`, `modality`, `scope_path`, `kv_filter`, `kv_key`, `kv_value`, `graph_hops`, `hybrid`, `fuzzy`, `use_fuzzy_index`, `include_links` |
| `body_asset_register` | 手动注册或合并一个新资产对象（支撑收工手工录入工作台） | `path`, `type`, `owner`, `description`（兼容别名 `desc`）, `usage`, `tags`, `desc_kv`, `scan_tier`, `merge`, `security_level`, `holder_agent`, `fencing_token` |
| `body_asset_scan` | 触发指定目录白黑名单分级扫描（含纯 Rust 多模态 L1A 提取、`schema_version=2.0` 回填与可选 Know-How/Ollama 标注） | `path`, `enrich_with_ollama`, `enrich_limit`, `mine_knowledge`, `extract_knowhow`, `backfill_multimodal` |
| `body_env_processes` | 检索当前运行的普通任务进程 (过滤底噪与脱敏 cmdline) | 无 |
| `body_env_show` | 查看系统硬件规格 (CPU/内存/磁盘) | 无 |
| `body_env_gc` | 宿主垃圾回收：安全清理超期临时文件与孤儿进程 | `tmp_dir`, `max_age_hours`, `apply` |
| `body_port_check` | 端口防撞检测与空闲可用端口推荐 | `port`, `suggest_count` |
| `body_memory_add` | 写入跨会话长期记忆（支持轻量修订链 `supersedes_id`、CAS `expected_version` 与 `evidence_refs` 边，以及 `pg_tx` 双时态写穿与 `expires_at` 过期遗忘；`core` 档保留核心 6 字段；默认 SQLite 长期记忆为宿主机全局共享，严格租户/项目隔离需 `pg_tx` + `tenant_scope`） | `type`（兼容别名 `memory_type`）, `content`, `summary`, `expires_at`, `supersedes_id`, `expected_version`（完整档另含 `evidence_refs`, `fact_key`, `evidence_tier`, `expected_epoch`, `tenant_scope`） |
| `body_memory_search` | 语义+全文混合 RRF 检索记忆（支持 `pg_tx` `as_of_epoch` 时间旅行、历史版本与脱敏召回回执 `RecallReceipt`） | `query`, `limit`, `budget_tokens`, `detail_level`, `hybrid`, `include_receipt`（完整档另含 `as_of_epoch`, `include_history`, `tenant_scope`） |
| `body_memory_audit` | 长期记忆体检：认知矛盾对、衰减淘汰、`retire_id`/`history_id` 修订链追溯与 CAS 淘汰、PG 事务健康 (`tx_status`)、墓碑失效、M2 睡眠整理与 M3 旁路快权重控制 (`fast_weight_action`) | `archive_id`, `retire_id`, `expected_version`, `retire_reason`, `history_id`, `tx_status`, `tombstone_fact_key`, `sleep_action`, `force`, `fast_weight_action`, `target_epoch`, `snapshot_id`, `base_model_id`, `adapter_kind` |
| `body_links_query` | 查询实体双向依赖与 `L1/L2/L3` 分层有向加权属性图谱 | `type`, `id`, `max_hops`, `min_weight`, `include_semantic` |
| `body_links_visualize` | 导出当前实体拓扑关系为 Mermaid 架构图 (支持触发 L2/L3 挖掘) | `limit`, `discover_semantic` |
| `body_links_impact` | 变更爆炸半径推演 (加权衰减 BFS，支持 `L1+L2` 基准与可选 `L3` 语义) | `target`, `max_depth`, `min_weight`, `include_semantic` |
| `body_links_audit` | 全局依赖断链审计 (缺失文件/离线端口) | `fix_dangling` |
| `body_links_repair` | 断链智能修复与重定向推演 (生成 patch 或自动应用) | `apply` |
| `body_codegraph_bridge` | CodeGraph 宏微联邦联动与符号调用方下钻 | `path`, `symbol` |
| `body_changes_since` | 查看自指定时间点以来的宿主环境变更历史 | `since`, `limit` |
| `body_session_close` | 会话完工结算与垃圾回收（默认 `dry_run=true` 安全预览；显式 `clean_temp=true, dry_run=false` 触发 PDP 门禁） | `session_id`, `clean_temp`, `dry_run` |
| `body_fact_query` | 宿主机客观事实图谱查询 (工具能力/端口/Systemd/Cron/资料) | `query`, `fact_type`, `budget_tokens`, `cypher` |
| `body_hook_pre` | Agent 工作流前置检查钩子 (AOPCC 三态并发路由、端口防撞、协作锁、爆炸半径) | `tool_name`, `args`, `holder_agent`, `session_id` |
| `body_hook_post` | Agent 工作流后置通知与 AOPCC 自愈钩子 (成功自动建档/刷新拓扑；`success=false` 触发 `<2ms` 碰壁处方注入) | `tool_name`, `args`, `success`, `error_output` |
| `body_hook_generate` | Agent 客户端 Hook 自动生成器 (AGY / Cursor / Claude / Git) | `client`, `out_dir`, `dry_run`, `force` |
| `body_lock_acquire` | 获取多 Agent 资源协作互斥锁 (端口/目录/服务/文件) | `resource_type`, `resource_id`, `scope`, `holder_agent`, `holder_pid`, `ttl_seconds`, `metadata` |
| `body_lock_release` | 释放指定资源协作互斥锁 | `lock_id`, `holder_agent`, `agent_id`, `resource_type`, `resource_id`, `fencing_token`, `force` |
| `body_lock_list` | 列出当前所有活跃的协作互斥锁 | `resource_type` |
| `body_analytics_heatmap` | 宿主变更活跃度热力图与密度聚合分析 (DuckDB) | `days` |
| `body_analytics_trend` | 资产增长趋势与类别分布聚合统计 (DuckDB) | `metric`, `days` |
| `body_analytics_export` | 导出宿主分析数据为 Parquet 列存文件 (DuckDB) | `table`, `output_path` |
| `body_mcp_catalog` | 扫描/列出/路由宿主机已纳管的 MCP Server 与工具摘要 | `action`, `query`, `limit` |
| `body_skill_route` | 扫描原生与冷库 SKILL 目录并按 Token 预算防爆路由推荐 Top-K（注：不能剥离宿主原生 System Prompt 全量注入，须配合冷库停泊） | `action`, `intent`, `budget_tokens`, `max_skills` |
| `body_service_contact` | 外部可用服务通讯录管理（脱敏登记、查询与健康探活） | `action`, `service_name`, `category`, `endpoint`, `protocol`, `health_endpoint`, `auth_type`, `auth_env_var`, `capabilities`, `usage_example`, `query` |
| `body_lock_wait` | 排队等待获取协作锁，支持超时与主动唤醒（含死锁拦截） | `resource_type`, `resource_id`, `scope`, `holder_agent`, `ttl_seconds`, `wait_timeout_ms`, `priority` |
| `body_lock_deadlock_check` | 运行 Wait-For Graph (WFG) 环路检测，诊断多 Agent 死锁 | 无 |
| `body_mesh_query` | `MeshEnvelope v1.0` HMAC 防重放联邦协同：ping/facts/locks/port/acquire/跨机图谱/脱敏对话/<=10MB 沙盒投递 | `action`, `port`, `peer`, `query`, `hops`, `resource_type`, `resource_id`, `scope`, `holder_agent`, `ttl_seconds`, `thread_id`, `dialogue_id`, `to_agent`, `intent`, `content`, `file_path`, `dest_dir`, `transfer_id` |
| `body_demo_scenario` | Web 路演与黑屏同源场景演示引擎（7 大剧目、ROI、47/47 Parity、沙盒重置） | `action`, `scenario_id` |
| `body_benchmark` | 实证 Benchmark v4.1 对照评测（`W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4`）与生产效能账本（`PR-01~16`） | `action`, `suite`, `track`, `save`, `run_id`, `run_a`, `run_b`, `window`, `tool_filter`, `format`, `limit` |
| `body_feedback` | 使用反馈总账 (`user_feedback.md`) 读写沉淀、`reconcile` 信息新鲜度对账与 `P1~P5` 自进化对比探针 | `action`, `category`, `priority`, `title`, `evidence`, `target`, `auto_heal`, `auto_feedback` |
| `body_audit_query` | 双域全链路行为审计 (`IN_AGENT` + `OUT_OF_AGENT`)、因果钻取、DuckDB OLAP 导出与租约滑窗自进化 | `action`, `domain`, `actor_kind`, `category`, `outcome`, `trace_id`, `session_id`, `target_contains`, `filter_action`, `window`, `days`, `limit`, `auto_feedback`, `output_path` |
| `body_handoff` | **RFC 28 领域工具 1/4（16 个 action）**：跨脑连续性交接、协作锁、任务认领/委派/续期、会话临时资源治理、数字员工名片/班次交接与自我复盘（`dev`/`ops`/`full` 可见，`core` 仅经 `body_state` 的 `handoff_*`/`locks`） | `action`（`handoff_save`/`handoff_resume`/`locks`/`task_*`/`session_*`/`emp_card`/`shift_*`/`emp_self_retro`/`emp_retro_commit`）, `goal_summary`, `lock_action`, `scope`, `holder_agent`, `fencing_token` 等 |
| `body_governance` | **RFC 28 领域工具 2/4（35 个 action）**：记忆治理/降级/冲突覆盖、撤销预检、污点护栏、HITL 审批队列、Saga 补偿、冻结窗、回执与幂等账本、岗位包、Issue 飞轮、CEO/HR 摘要（HITL 审批 `approval_decide` 需配置 `AGENT_BODY_APPROVER_TOKEN` 的独立审批人令牌，详见 08 手册） | `action`, `memory_id`, `approval_id`, `decision`, `approver_token` 等（以 `tools/list` 实测 schema 为准） |
| `body_fact_write` | **RFC 28 领域工具 3/4（11 个 action）**：宿主机事实图谱手工录入与维护（资产、语义切片、节点、边与 `fact_edge_feedback` 干预反馈） | `action`, `path`, `node_id`, `source_id`, `target_id`, `relation`, `outcome` 等 |
| `body_ops_state` | **RFC 28 领域工具 4/4（43 个 action）**：本体清单/稳态/包络、运行模式与 A-B、性能体检、技能冷库、产物防重、反熵增、终局罗盘、DMN 意识觉醒（仅 `dev`/`ops`/`full`；`dev` 下为受限子集） | `action`, `window`, `limit`, `scope_path` 等 |
| `body_state` | Agent 本体中枢（**105 个原生 action**，不膨胀工具总数）：六器官自省、五维稳态、接力胶囊、自愈、协作锁、三态运行模式、性能剖析、会话观测、**终局罗盘 v2 (`evolution_obs`/`evolution_snapshot`，`v2_endgame` 模型，仅 `dev`/`ops`/`full` 开放)、反虚胖 Feature Scorecard (`feature_scorecard`，27 项合约 + `failure_taxonomy_summary`)、Wave 2~5 数字员工闭环 (`undo_*`/`preflight_edit`/`taint_*`/`task_*`/`work_receipt_*`/`idempotency_list`/`approval_*`/`saga_*`/`change_window_status`)、记忆血缘/品质治理 (`memory_detail/quality/boost/downweight/govern`)、跨大脑主权效能账本 (`sovereign_ledger`)、记忆降级/冲突覆盖、多模态切片、SKILL 冷库、多 Agent 资产防重、实证环境回收、6D 反熵增、事实层 10 项手工录入与认识论反馈** | `action` 见下方 105 action 分类字典 |

> [!IMPORTANT] **`body_state` 全量 105 个原生 Action 分类字典**（已严格对齐 `src/api/mcp_schemas.rs` 中 `ALL_BODY_STATE_ACTIONS`，在全量 47 工具中保留 Thin Facade 兼容调用，`core` 冻结为 7 个 action）：
>
> | 领域 | 数量 | Action 清单 |
> |---|---:|---|
> | **本体与稳态 / 接力** | 8 | `manifest`, `vitals`, `envelope`, `handoff_save`, `handoff_resume`, `heal`, `locks`, `peers` |
> | **记忆信任、降级、权威覆盖与品质治理** | 12 | `memory_trust_update`, `memory_quarantine`, `memory_demote`, `memory_restore`, `memory_demoted`, `memory_conflicts`, `memory_override`, `memory_detail`, `memory_quality`, `memory_boost`, `memory_downweight`, `memory_govern` |
> | **审计意图 / 三态模式 / A-B** | 5 | `audit_pending_intents`, `runtime_mode`, `runtime_status`, `ab_report`, `ab_compare` |
> | **性能体检与黄金基线** | 11 | `perf_snapshot`, `perf_report`, `perf_awr`, `perf_snapshots`, `perf_reports`, `perf_delete`, `delete_snapshot`, `delete_perf_report`, `delete_awr_report`, `perf_tune`, `metrics` |
> | **实时会话观测** | 4 | `sessions`, `tool_stats`, `statements`, `dashboard` |
> | **多模态内容切片** | 1 | `asset_segments` |
> | **SKILL 冷库与泄漏审计** | 5 | `skill_audit`, `skill_vault_park`, `skill_vault_restore`, `skill_wake`, `skill_unstage` |
> | **多 Agent 资产 4D 防重** | 4 | `artifacts_sync`, `artifacts_collisions`, `artifact_check_create`, `artifact_promote_canonical` |
> | **会话临时实证资源账本回收** | 3 | `session_resources`, `session_register_resource`, `session_reclaim` |
> | **活元数据 6D 反熵增** | 2 | `anti_entropy_report`, `anti_entropy_repair` |
> | **终局罗盘 v2 (`dev`/`ops`/`full`)** | 2 | `evolution_obs`（`L0Observe` 只读 `v2_endgame` 评分卡：B/C/A/R1 10 项断言 + `G1~G3` 护栏 + 决策队列，参数 `window`, `limit`）, `evolution_snapshot`（`L1Autonomic` 落盘快照至 `kernel_event_log` stream `"evolution_obs"`）；**不包含在 `core` 档**（维持 `core10 = 3,589 B`） |
> | **跨大脑主权效能与护城河账本** | 1 | `sovereign_ledger`（参数：`client`, `latest`；开放于 `dev`/`ops`/`full`） |
> | **Wave 2/3 数字员工运行期护栏与 27 特征记分卡 (`dev`/`ops`/`full`)** | 9 | `undo_list`, `undo_rollback`, `preflight_edit`, `taint_status`, `taint_clear`, `task_claim`, `task_release`, `task_list`, `feature_scorecard` |
> | **RFC 42 意识觉醒与自动逆熵 (`dev`/`ops`/`full`)** | 4 | `awaken_status`, `awaken_pulse`, `awaken_run`, `awaken_settle` |
> | **Wave 4 企业级工作流回执与幂等守卫 (`dev`/`ops`/`full`)** | 4 | `work_receipt_generate`, `work_receipt_verify`, `work_receipt_list`, `idempotency_list` |
> | **Wave 5 企业执行治理：审批队列/Saga/冻结窗口/委派续期 (`dev`/`ops`/`full`)** | 8 | `approval_request`, `approval_pending`, `approval_decide`, `saga_list`, `saga_compensate`, `task_renew`, `task_delegate`, `change_window_status` |
> | **RFC 40 数字员工三视角闭环 (`dev`/`ops`/`full`)** | 4 | `emp_self_retro`, `emp_retro_commit`（经 `body_handoff`），`emp_exec_summary`, `emp_hr_funnel`（经 `body_governance`） |
> | **RFC 41 Issue 自进化飞轮 v2 (`dev`/`ops`/`full`)** | 3 | `issue_candidates`（已对齐 `IssueFlywheelEngine` 并兼容保留 `action_counts`）, `issue_draft`（含 `<= 2 KiB` 隔离润色包）, `issue_mark`（均经 `body_governance` 暴露） |
> | **事实层统一手工收工录入与认识论反馈** | 10 | `fact_asset_upsert`, `fact_segment_upsert`, `fact_segment_delete`, `fact_node_upsert`, `fact_node_delete`, `fact_nodes_list`, `fact_edge_upsert`, `fact_edge_delete`, `fact_edge_feedback`, `fact_edges_list` |
> | **数字员工名片 / 班次交接 / FDE 岗位包 (`emp_card` 于 `dev`/`ops`/`full`；`shift_*` 仅 `ops`/`full`)** | 5 | `emp_card`（经 `body_handoff`）, `shift_dispatch`, `shift_complete`（经 `body_handoff`）, `role_list`, `role_recall`（经 `body_governance`） |
>
> **召回回执说明**：`body_brief` / `body_memory_search` 在全档位（**含默认 `core` 档**）均保持零新增必填项，且可直接传 `"include_receipt": true` 获取脱敏可校验召回回执（`agent-body.recall_receipt.v1`，仅含 `query_sha256`、`search_mode`/`fallback_reason` 与 `delivered`/`omitted` 诊断明细，`<= 8 KiB`）。
>
> **关键新参数说明**：`ab_compare` 支持 `auto_heal`（默认 `false`，查询路径只读；仅显式传 `true` 时触发写穿自愈）；`fact_edge_feedback` 支持 `source_id`, `target_id`, `relation`, `outcome` (`confirmed`/`refuted`/`interventional_verified`), `evidence_weight`, `pre_state`, `intervention`, `post_state`, `note`（`interventional_verified` 要求三要素同时非空）。

---

## 4. MCP Stdio 通信协议报文示例

### (1) 初始化握手 (`initialize`)
**请求**:
```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"antigravity","version":"1.0"}}}
```
**响应**:
```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"agent-body","version":"1.7.0"}}}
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
      "object_type": "script",
      "name": "pg_slowlog_analyzer",
      "intent": "分析数据库慢查询日志"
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
        "text": "╔═══════════════════════════════════════════════════════╗\n║             Agent Body 对象放置与路径建议                ║\n╚═══════════════════════════════════════════════════════╝\n推荐目标路径:   \"<user_home>/agent-body-workspace/shared_proj/pg_slowlog_analyzer/\"\n命中规范规则:   shared_tools\n..."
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

### (4) 工具调用 (`tools/call`) — 使用反馈总账 (`body_feedback`)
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

### (5) 精简发行版 stdio MCP 与 `obs_telemetry` 算子（Phase 70~74）
`agent-body-probe mcp` 与 `agent-body-dba mcp` 基于微内核 `KernelDispatcher` 暴露单点派发工具集（含第 10 个扩展 `contrib/obs_telemetry` 提供的 `body_obs_metrics` 与 `body_obs_diagnose`）；旗舰版可通过已有 `body_state` / `body_ops_state` 的 `action="metrics"` 获取同等 OpenMetrics/JSON 遥测（维持 47 个原生工具零额外膨胀，第 11 扩展 `contrib/mem_pg_tx` 负责 M1~M3 事务记忆与旁路快权重控制面）：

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
- **MCP Schema 减税、按需延迟加载、Gateway 聚合与 PreToolUse Token 守卫（Phase 58 / 80 / v1.3.0~v1.7.0 / Wave 8）**：默认 `mcp_profile = "core"`（`"minimal"` 为其向后兼容别名）仅暴露并允许调用 10 个核心工具（`tools` 数组 **`4,024 B`**，含 `annotations`，较 `full` **`70,578 B`** 立省 **`94.3%`** Schema 上下文税）；可设 `"dev"` (21，含 4 领域工具，`31,255 B`) / `"ops"` (23，含 4 领域工具，`34,744 B`) / `"full"` (47，43 历史 + 4 领域，`9 eager + 38 deferred`，`body_state` 在 `full` 档位亦标记 `defer_loading: true`)。全量 **47/47** 工具在 `tools/list` 中携带标准 MCP `annotations`（`input_examples` 当前仅在内部辅助函数维护，不在 `tools/list` wire 默认注入以保体积预算）。`agent-body mcp --gateway`（支持 `--gateway-profile minimal|full` 与 `--profile core|dev|ops|full`；上游列表、SHA-256 钉扎与脱敏蒸馏通过 `config.toml` 的 `[gateway]` / `[[gateway.upstreams]]` 配置），接管第三方 MCP 工具流量并统一落实 SHA-256 供应链钉扎 Fail-Closed、递归注入/不可见 Unicode 扫描、PDP/IFC、脱敏蒸馏（截断后保留脱敏落盘指针 `full: <path>`）、`TrajectoryGuard` 与双域审计（真实 stdio 回环 + SQLite 审计实测开销约 **`p50 ≈ +1ms`、`p95 ≈ +3.5ms`、`p99 ≈ +13ms`**；`minimal` 仅暴露 10 个 `core` 前置工具并将上游标为 `defer_loading: true`）。Profile 同时约束 `tools/list` 与 `tools/call`，越权直调会被拒绝。`body_hook_pre` 原生集成 `TokenGuardEngine`，支持拦截噪音目录/锁文件/单行压缩文本并返回大文件切片及搜索截断 `overwrite`。

### (6) 事实层手工录入 (`fact_asset_upsert`) 与原子记忆权威覆盖 (`memory_override`)

```json
{
  "jsonrpc": "2.0",
  "id": 7,
  "method": "tools/call",
  "params": {
    "name": "body_state",
    "arguments": {
      "action": "fact_asset_upsert",
      "path": "/Users/demo/project/report.pdf",
      "asset_type": "document",
      "description": "2026 Q4 压测报告",
      "usage": "性能基线核对",
      "tags": "bench,q4",
      "fencing_token": 42,
      "holder_agent": "claude-code"
    }
  }
}
```

```json
{
  "jsonrpc": "2.0",
  "id": 8,
  "method": "tools/call",
  "params": {
    "name": "body_state",
    "arguments": {
      "action": "memory_override",
      "supersede": ["mem-old-1", "mem-old-2"],
      "content": "生产 PostgreSQL 主库监听端口已统一切换至 5433",
      "memory_type": "decision",
      "summary": "PG 主库端口统一为 5433",
      "trust_level": "high",
      "reason": "2026-12 端口变更完成后修订"
    }
  }
}
```
