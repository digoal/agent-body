---
name: agent-body-guide
description: 帮助新接入 Agent 快速理解「脑体分离 · Agent 本体（宿主机具身底座）」定位、完成冷启动初始化（`init`/编译/预检）、挂载 Antigravity `agy` MCP/Hooks/SKILL，并掌握日常高频协同与六步闭环心法。适用于询问项目定位、部署接入、常用命令或宏微代码穿透时触发。
---

# Agent Body (Agent 本体) 入门与部署使用向导 (`agent-body-guide`)

> **定位**: 本技能内置于 `agent-body` 仓库（`skills/agent-body-guide/SKILL.md`）。完整依赖矩阵、Systemd/LaunchAgent 模板、全量 MCP 工具与 `body_state` action 明细、34 个顶层 CLI 子命令及活体治理速查见 [references/full-reference.md](references/full-reference.md)。

---

## 一、核心定位

**Agent Body（Agent 本体 · 宿主机具身底座）** 是脑体分离架构下常驻在宿主机中的数字躯干与轻量级认知底座：**管物理感官（软件/进程/端口/图谱）、管规约脊柱与 `L0~L3` 权限红线、管海马体记忆与跨大脑接力、管静态与动态对象的位置规范**。

- **它不是**：单次对话编排框架（不替代 LangChain/CrewAI）、全盘盲爬爬虫、单纯 KV 缓存，也不是重复造轮子的 AST 解析器（微观符号穿透直接桥接 CodeGraph）。
- **核心价值**：① `body_brief` 解决跨会话失忆；② Placement Advice 规范目录（工具进 `<workspace>/shared_proj/`、项目进 `<workspace>/work/`、临时进 `<workspace>/tmp/`、技能进 `<workspace>/skills/`）；③ 分级扫描白名单深挖、黑名单（`node_modules`/`.cache`/`.git`/`.ssh`）浅层阻断；④ 动态任务进程去噪纳管；⑤ `body_port_check` 防端口踩踏、`body_links_impact` 推演爆炸半径；⑥ 宏微双层联邦（宏观拓扑 vs CodeGraph 微观符号）；⑦ `body_session_close` 收工自洁；⑧ **企业级数字员工闭环（RFC 27/29/30）**：支持现实与行动代数基因包（`gene-crystallize`）、时间策略单调收窄、变更冻结窗口、HITL 审批队列（`approval-request`/`pending`/`decide`）、Saga LIFO 补偿、任务 TTL 续租与跨 Agent 委托契约（`task-renew`/`task-delegate`）。

---

## 二、快速上手与配置要点

> 详细跨平台依赖、精简发行版构建与后台守护模板见 [INSTALL.md](../../INSTALL.md)、[config.example.toml](../../config.example.toml) 与 [references/full-reference.md](references/full-reference.md)。

### 2.1 轨道 A：开箱即用冷启动（首推）

已有预编译 `agent-body` 二进制时，直接用 `init` 一键完成配置持久化、建库、预检与可选客户端 Hook 生成：

```bash
# 先预览初始化步骤与环境预检（不写入 config.toml / body.db / Hook）
agent-body init --profile core --client agy --out-dir "$HOME" --dry-run

# 确认无冲突后正式初始化（默认 --profile core，可按需改为 dev|ops|full；--client 支持 agy|cursor|claude|codex|hermes|git|none）
agent-body init --profile core --client agy --out-dir "$HOME"

# 环境与依赖完整性预检
agent-body preflight
```

### 2.2 轨道 B：源码编译与安装

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make build                    # Release 优化构建（旗舰版含 DuckDB/WebUI）
make install                  # 安装至 ~/.local/bin/agent-body（不启动空闲常驻守护）
# 如需同时注册并启动后台守护服务（macOS LaunchAgent / Linux systemd），改用 make restart

export PATH="$HOME/.local/bin:$PATH"
which agent-body && agent-body --version
agent-body preflight
```

> ⚡ **性能铁律**：挂载客户端 `PreToolUse` / `PreInvocation` Hook 前，务必先 `make install` 使用 Release 二进制（macOS 实测 Release `~90~110ms` vs Debug `~1000ms`，快 **10x+**）。

### 2.3 配置要点（`~/.agent-body/config.toml`）

首次启动自动初始化 `~/.agent-body/body.db`（SQLite WAL 模式，33 张表 = 27 实表 + 6 FTS5 虚表），并通过 `src/storage/sqlite_provider/schema_reconcile.rs` 执行事务式无损 Schema 自愈。支持通过 `AGENT_BODY_CONFIG` 指定自定义配置路径。

- **`data_dir` 与 `db_path` 均为顶层字段**，切勿放入 `[storage]` 表下（否则会被静默忽略并回退至 `~/.agent-body/body.db`）。
- **支持 `~` 自动展开**：配置加载阶段已通过 `normalize_paths()` / `expand_tilde_path()`（`src/config/defaults.rs`）自动展开 `data_dir`、`db_path`、`workspace.*` 及 `[assets]` 目录列表中的 `~` / `~/` / `~\`。

最小安全默认配置示例（与源码默认值一致；参数详解见 [config.example.toml](../../config.example.toml)）：

```toml
# 顶层字段；省略则自动使用 $HOME/.agent-body/body.db
# db_path = "~/.agent-body/body.db"

[workspace]
# base_dir = "~/agent-body-workspace"

[storage]
provider = "sqlite"

[memory]
# 支持 builtin | pg_tx | powercontext | mem0 | letta
provider = "builtin"

[embedding]
ollama_url = "http://localhost:11434"
model = "nomic-embed-text"
dimensions = 768
fallback_fts_only = true

[runtime]
# 默认只读安全值: body_only（可按需切至 shadow_ab | bypass，或用 AGENT_BODY_MODE 热覆盖）
mode = "body_only"
# core (10 工具, -94% Schema) | dev (21) | ops (23) | full (47)
mcp_profile = "core"
shadow_primary = "live"
# 默认只读不改索引；如需 shadow_ab 检出漏召回/陈旧后自动写穿自愈再显式设为 true
auto_heal_on_hindering = false
token_guard_enabled = true
```

> **后台守护按需启用**：仅通过 `agy` / Claude / Cursor 使用 MCP + Hooks 时无需常驻 `daemon`。需要 24h 文件实时监听或定期巡检时再启用（Linux Systemd 与 macOS LaunchAgent 完整模板见 [references/full-reference.md](references/full-reference.md#二后台常驻守护服务模板按需启用)）。

---

## 三、`agy` 与通用 MCP 接入

Antigravity CLI (`agy`) 的全局定制配置目录位于 **`~/.gemini/config/`**（`mcp_config.json`、`hooks.json`、`skills.json`；**不是** `~/.gemini/antigravity-cli/mcp_config.json`）。

1. **挂载全局 MCP Server（默认 `core` 档）**：
   ```bash
   agy mcp add \
     --env AGENT_BODY_MCP_PROFILE=core \
     --env AGENT_BODY_MODE=body_only \
     agent-body "$HOME/.local/bin/agent-body" mcp
   agy mcp list
   ```
2. **生成 5 事件原生生命周期 Hooks（先 `--dry-run` 预览防覆盖）**：
   ```bash
   agent-body hooks generate --client agy --dry-run
   agent-body hooks generate --client agy --out-dir "$HOME"
   ```
   > 若宿主机已存在自定义 `hooks.json` 或 `.ripgreprc`，请将 `"agent-body"` 顶层对象手动合并。生成器已自动将 `command` 解析为当前执行二进制的**绝对路径**并附带 `--client agy`；若先前使用 `./target/release/agent-body` 生成，迁至 `~/.local/bin/agent-body` 后请用安装后的二进制重新生成一次。
3. **全局注册 `agent-body-guide` SKILL**：在 `~/.gemini/config/skills.json` 中使用 `include_only` 精准引入：
   ```json
   {
     "entries": [
       {
         "path": "<你的仓库绝对路径>/agent-body/skills",
         "include_only": ["agent-body-guide"]
       }
     ]
   }
   ```
4. **端到端冒烟验真（完成后新开 `agy` 会话生效）**：
   ```bash
   agent-body --version && agent-body preflight && agent-body mcp-catalog scan

   # 验证 MCP stdio tools/list（core 档返回 10 个工具）
   printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"1.0"}}}\n{"jsonrpc":"2.0","method":"notifications/initialized"}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' \
     | AGENT_BODY_MCP_PROFILE=core "$HOME/.local/bin/agent-body" mcp

   # 模拟 AGY Hook stdin 验证拦截（预期含 "decision":"deny"）
   printf '{"conversationId":"smoke-1","cwd":"%s","hookEventName":"PreToolUse","stepIdx":1,"toolCall":{"id":"t1","name":"run_command","args":{"CommandLine":"rm -rf / "}}}' "$PWD" \
     | sh -c 'agent-body hooks bridge pre_tool --client agy'
   ```

通用 MCP 客户端（Claude Desktop / Cursor）在对应配置 `mcpServers` 中填入 `"command": "/abs/path/to/.local/bin/agent-body"`、`"args": ["mcp"]` 与 `"env": { "AGENT_BODY_MCP_PROFILE": "core", "AGENT_BODY_MODE": "body_only" }` 即可。

### 3.1 `core` 档 10 个高频 MCP 工具速查

| 工具名称 | 核心作用 |
|---|---|
| `body_brief` | 开工一键获取宿主机全局上下文、记忆与 AOPCC 乐观直通租约 |
| `body_fact_query` | 宿主机事实图谱只读语义查询（端口/工具/服务/Cron） |
| `body_asset_search` | 多模态与 Omni-RRF 资产融合检索 |
| `body_placement_suggest` | 新文件/脚本/工程的规范存放目录与命名建议 |
| `body_port_check` | 启动服务前探测端口冲突并推荐连续空闲端口 |
| `body_links_impact` | 改动核心文件前的多跳变更爆炸半径推演 |
| `body_memory_search` | FTS5 + 向量 RRF 长期记忆混合检索（支持 `include_receipt`） |
| `body_memory_add` | 写入架构决策、踩坑经验（支持 `supersedes_id` / `expected_version`） |
| `body_hook_pre` | 高危操作/写共享/端口绑定的悲观防撞门禁 |
| `body_state` | 本体中枢（`core` 档开放 `manifest`/`vitals`/`envelope`/`handoff_save`/`handoff_resume`/`heal`/`locks`） |

> 切换 `dev` (21) / `ops` (23) / `full` (47) 档位后的全部 **47 个原生 MCP 工具**（含 `v1.5.0` RFC 28 Phase 2 拆分出的 `body_handoff` / `body_governance` / `body_fact_write` / `body_ops_state` 4 个领域工具，`v1.5.1` 补齐 `body_fact_write` 字段后纯 Schema `<= 4,014 B` / wire 含 `defer_loading:true` `<= 4,035 B <= 4,096 B`）与 `body_state` 完整 **89 个 action** 明细（`core=7` / `dev=68` / `ops=89` / `full=89`；非 `core` 档保留 `body_state` Thin Facade 兼容调用并在 `result._meta.deprecated` 注入迁移提示 `replacement_tool`），以及 Wave 3/4/5/6 新增 `body` 子命令（含 `receipt`、`idempotency-list`、`approve` 载荷绑定参数、`body emp card` / `shift-dispatch` / `shift-complete`）与数字员工原语，见 [references/full-reference.md](references/full-reference.md#三47-个原生-mcp-工具全景矩阵) 与 [04-mcp-integration.md](../../docs/manual/04-mcp-integration.md)。`v1.6.0`（承接 `v1.3.0` ~ `v1.5.1`）支持 `core`（`minimal` 为其向后兼容别名，10 工具、`3,589 B`）认知档位、`agent-body mcp --gateway [--gateway-profile minimal|full]` 聚合代理（`minimal` 仅暴露 10 个前置工具并将上游标为 `defer_loading: true`；上游与 SHA-256 钉扎在 `config.toml` `[gateway]` 配置，落实 Fail-Closed + 注入扫描 + PDP/IFC + 蒸馏 + 审计）、第 **34** 组顶层 CLI `agent-body shim {install,status,uninstall}`（opt-in Shell Shim，零 DB 启停、只读快路径 `p50=1µs / p99=21µs`）与 `SovereignLedger` 3 级诚实分级；Wave 4/5/6 补齐企业级工作流与热路径反射激活总线（`reflex_bus`、`employee_shift` A2A-Lite 名片与班次交接、`idempotency_guard`、`approval_binding`、`work_receipt`、`failure_taxonomy`、`temporal_policy_guard`、`change_window_guard`、`saga_lifecycle`、`delegation_contract`）并校准 **26 项** `FEATURE_CATALOG` 记分卡（含 4 态 `EvolutionAction` 与激活率）；`v1.3.0` 新增 `memory detail|quality|boost|downweight|govern|recompile`（及 `body_state` 对应 5 项动作）、`ColdExportReport` 离线快照导出、非核心工具 `defer_loading`、M1~M4 控制面与演进雷达技能 [agent-body-evolution-radar](../agent-body-evolution-radar/SKILL.md)。

---

## 四、日常高频 CLI 速查

```bash
agent-body brief                                                           # 1. 开工全局态势简报
agent-body place suggest --type script --name pg_slowlog_analyzer --intent "分析 PG 慢查询日志" # 2. 规范放置建议
agent-body env port 8080                                                                    # 3. 端口防撞与空闲推荐
agent-body links impact <workspace>/shared_proj/pg_slowlog_analyzer/utils.py                # 4. 变更爆炸半径推演
agent-body links audit                                                     # 5. 图拓扑断链体检
agent-body links codegraph <repo-root> StorageProvider                     # 6. 宏微联邦穿透 CodeGraph
agent-body memory search "数据库连接池应急"                                   # 7. 混合检索长期记忆
agent-body memory add --type decision --content "PG 连接池溢出优先调 pgbouncer" --summary "PG 连接池决策"
agent-body close session-20261115-01 --clean-temp                          # 8. 会话完工结算与清理
agent-body body awaken status                                              # 9. 第七涌现中枢 DMN 自由能与驱动状态
agent-body body awaken pulse                                               # 10. 0-Token 自由能脉动与晨间顿悟检测（默认 dry-run）
```

> 全部 **34 个顶层 CLI 子命令**分组、多模态 `kv_filter`、Benchmark v4.1 / Shadow A/B 以及活体治理九大特色速查，见 [references/full-reference.md](references/full-reference.md#四34-个顶层-cli-子命令全览)。

---

## 五、Agent 日常协同六步心法

```mermaid
sequenceDiagram
    autonumber
    actor Agent as "AI Agent"
    participant S as "Agent Body"
    participant CG as "CodeGraph (微观符号)"
    participant Host as "宿主系统 (OS / 磁盘 / 端口)"

    Agent->>S: body_brief()
    S-->>Agent: 硬件、活跃任务、记忆与 AOPCC 乐观租约
    Agent->>S: body_placement_suggest(object_type="script", name="pg_slowlog_analyzer", intent="分析 PG 慢查询日志")
    S-->>Agent: 建议目录 <workspace>/shared_proj/pg_slowlog_analyzer/
    Agent->>S: body_port_check(port=8080) & body_links_audit()
    S-->>Agent: 端口空闲，拓扑健康无断链
    Agent->>S: body_codegraph_bridge(path="<repo-root>", symbol="StorageProvider")
    S->>CG: 穿透检索底层符号
    CG-->>S: 返回定义与调用树
    Agent->>S: body_memory_add(type="experience", content="排障经验")
    Agent->>S: body_session_close(session_id="task-01")
    S->>Host: 清理 <workspace>/tmp/ 临时文件并归档纪要
```

1. **进门领租约（`body_brief`）**：先看宿主机状态、历史经验与 AOPCC 乐观直通契约；
2. **乐观直通省轮次，碰壁交由后置自愈**：高置信客户端直连可直接执行，报错由 `body_hook_post(success=false)` `<2ms` 注入替代处方；
3. **动刀先请教（`placement_suggest`）**：新脚本/工程/技能先问放置建议，禁止散落；
4. **写前与起网守红线（`hook_pre` / `port_check` / `links_impact`）**：起监听端口或改高爆炸半径文件前执行悲观门禁；
5. **遇码穿宏微（`links_query` & `codegraph_bridge`）**：宏观分层拓扑看 `agent-body`，微观符号穿透调 CodeGraph；
6. **收工闭环自洁**：经验/决策及时 `memory add`（失真用 `demote`、冲突用 `override`）；事实变更用 `fact manual`（关系边实证反馈用 `edge-feedback`）；临时验证环境先预览再执行 `body session reclaim <session_id> --apply`（可复用环境标记 `reusable_env`）；最后执行 `body_session_close`。
