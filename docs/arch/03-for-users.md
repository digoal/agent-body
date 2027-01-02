# Agent Body — Agent 本体实操指南 (面向用户与瞬态大脑)

> **目标受众**：人类主理人、系统运维管理员、以及接入宿主机干活的各类 AI Agent 大脑（Antigravity / Claude Code / Cursor / Codex）  
> **核心体验**：脑体分离 · 本体感觉零幻觉 · 换脑不失忆 · 稳态自愈 · 极简开箱即用

---

## 一、心智模型：脑体分离下的「Agent 本体」

在没有 **Agent 本体** 之前，大模型客户端（LLM）就像只有临时大脑皮层、却没有物理身体的孤魂：换个窗口就失忆、不知端口谁在用、不知公用库放在哪、不知改动配置会不会搞垮后台服务。

**Agent Body** 就是驻留在物理宿主机上的 **Agent 本体（Agent Embodiment Substrate）**（统筹本体的**感官盘点能力**与**防撞稳态能力**）：
- **感官与本体感觉**：对系统底层（进程、端口、systemd、定时任务、文件拓扑）**了如指掌**；
- **脊柱与反射弧**：对主人习惯（脚本/项目/临时文件规范）与痛觉红线（`L0~L3` 权限包络）**条件反射式拦截**；
- **海马体与连续性**：为换脑/换客户端交接提供 `<300 tok` **跨大脑接力胶囊**，实现换脑不失忆；
- **社会协同**：多大脑共享同一宿主机时通过协作锁与 WFG 死锁检测维持秩序。

```mermaid
graph LR
    User["人类主理人"] -->|下达任务| Brain["瞬态大脑 LLM (Antigravity / Claude Code / Cursor)"]
    Brain <-->|"MCP 47 工具 / Hooks / 接力胶囊"| Body["Agent 本体 (agent-body 宿主机具身底座)"]
    Body <-->|"零幻觉物理感知 & L0~L3 稳态代谢"| Host["物理宿主机 (进程/端口/资产/Systemd)"]
```

---

## 二、典型工作流六部曲（Agent 闭环作业 SOP）

无论你是人类手动通过 CLI 运维，还是 AI Agent 自动化作业，遵循以下标准闭环流程可确保系统稳定与资产规整：

```mermaid
flowchart TD
    S1["第 1 步: 开工对齐 (agent-body brief)<br>获取硬件规格、活跃任务、长期经验简报"] --> S2["第 2 步: 问询放置 (place suggest)<br>写脚本/建项目前，先问Agent 本体放哪个规范目录"]
    S2 --> S3["第 3 步: 端口防撞 (env port)<br>启动 Web/API 服务前，探测端口是否已被占用"]
    S3 --> S4["第 4 步: 依赖推演 (links impact)<br>修改公共代码或配置前，推演多跳爆炸半径"]
    S4 --> S5["第 5 步: 协作加锁 (coordination lock)<br>独占端口或写入共享目录前，申请协作互斥锁"]
    S5 --> S6["第 6 步: 完工结清 (close & gc)<br>会话结束，清理 /tmp 垃圾并沉淀总结至长期记忆"]
```

### 1. 开工对齐与领取乐观租约：`agent-body brief`
一键获取宿主机当前客观规格、最近修改过的资产、活跃服务、历史排障经验，以及 **⚡ AOPCC 乐观直通契约 (`Optimistic Leases`)**（如本机 `:5432` PostgreSQL、已就绪 CLI 与 `<temp_dir>` 沙盒），允许低风险可逆操作免前置查询直接执行（失败时由 `PostToolUse` `<2ms` 注入替代处方）：
```bash
agent-body brief
```

### 2. 问询放置：`agent-body place suggest`
准备写一个 PostgreSQL 慢查询日志分析脚本？绝不随手乱丢在当前工作区：
```bash
agent-body place suggest --type script --name pg_slowlog_analyzer --intent "分析数据库慢查询日志"
```
> **本体返回**：建议放置在 `<workspace_base>/shared_proj/pg_slowlog_analyzer/`，临时数据丢 `<temp_dir>`。

### 3. 端口防撞：`agent-body env port`
准备启动一个测试 API 服务？先看 8080 是否被已有生产进程占用：
```bash
agent-body env port 8080
```
> **Agent 本体返回**：8080 已被 PID `18493` (`uvicorn`) 占用！推荐改用空闲端口 `8081` 或 `8082`。

### 4. 依赖推演：`agent-body links impact`
准备重构或改动公共模块？先看谁在依赖它：
```bash
agent-body links impact <workspace_base>/shared_proj/test.py
```
> **Agent 本体返回**：发现 2 个 systemd 服务与 3 个定时任务依赖该文件，盲目修改将引发次生灾害！

### 5. 并发协作锁：`agent-body coordination`
多 Agent 协作防止踩踏，锁定工作目录或通信端口：
```bash
# 查看当前所有活跃的协作互斥锁
agent-body coordination list

# 普通释放：必须匹配持有者；force 默认关闭且当前 PDP 拒绝强制释放
agent-body coordination release --lock-id "lock-port-8080" --holder-agent "agent-1"
```

### 6. 会话完工结清：`agent-body close`
任务完成，一键清理垃圾并归档沉淀：
```bash
agent-body close session-20261118-01 --clean-temp
```

---

## 三、三大接入方式与四大发行版选择

### 0. 按场景选择发行版（`distributions/` 为 Maintenance-Only 冻结参考构建）

| 发行版 | Release 二进制 | 运行依赖 | 定位与快速自检 |
|---|---|---|---|
| **个人旗舰版（活跃主线）** | `agent-body` | SQLite + DuckDB (`libstdc++6`) + Web UI | 开发者日常主力（47 MCP 默认 `core`［别名 `minimal`］10 工具 `4,024 B`、`dev=21` / `ops=23` / `full=47`、`mcp --gateway`、opt-in `shim`、Web 12 视图/16 工作台、`/metrics` + Benchmark v4.1） |
| **政务云 AIOps 探针（冻结参考）** | `agent-body-probe` (`6.7 MB`) | **纯 Rust（零 DuckDB / 零 C++）** | 服务器与政务云只读采集参考构建（`--manifest-path distributions/aiops-probe/Cargo.toml`） |
| **DBA 专项哨兵（冻结参考）** | `agent-body-dba` (`6.4 MB`) | **纯 Rust（零 DuckDB / 零 C++）** | PG / 达梦 / 金仓配置诊断参考构建（`--manifest-path distributions/dba-sentinel/Cargo.toml`） |
| **纯微内核验证版（冻结参考）** | `agent-body-kernel-minimal` (`3.9 MB`) | **纯 Rust（0 `contrib`）** | 微内核目录表与 Hooks 最小验证参考构建（`--manifest-path distributions/kernel-minimal/Cargo.toml`） |

### 方式 1：CLI 命令行终端操作（人类最爱）
适合日常快速巡检、排障与脚本编写：
```bash
agent-body status       # 查看 Agent 本体健康状态（v1.5.0，含 RFC 28 Phase 2 四领域 MCP、记忆治理、RFC 24 mcp --gateway / shim 与 Wave 3/4 数字员工护栏）
agent-body tui          # 启动全屏终端 ANSI 实时看板
agent-body body metrics --format prometheus   # 导出 OpenMetrics 0.0.4 指标
agent-body memory search "数据库连接池排障" --hybrid # 混合检索记忆
```

### 方式 2：AI Agent MCP 原生挂载（智能体首选）
在 Claude Code、Claude Desktop、Codex、Cursor 或 Antigravity 的配置文件中添加（默认 `core` 档位［别名 `minimal`］暴露 10 个核心工具 `4,024 B`，支持切换至 `dev` 21 / `ops` 23 / `full` 47 个工具；如需聚合外部 MCP Server 可使用 `agent-body mcp --gateway --gateway-profile minimal|full` 并在 `config.toml` 配置 `[gateway]` / `[[gateway.upstreams]]`，详见 `docs/manual/04-mcp-integration.md`）：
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

### 方式 3：基于浏览器的 Web 可视化大屏
单二进制内嵌 Web 监控大屏，零外部依赖极速启动：
```bash
agent-body web --port 8765
```
打开浏览器访问 `http://127.0.0.1:8765`，全景观测（支持 `T` 键实时切换「☀️ 白天工程蓝图 / 🌙 夜间深空」双主题）：
- 🌐 宿主机物理拓扑（进程、端口、服务连线图）；
- 🔒 活跃协作锁矩阵、等待队列与 WFG 死锁雷达；
- 🎬 7 幕真引擎路演演示剧场与 📊 实证基准存证账本（等价黑屏 CLI：`agent-body bench`）；
- 📡 内置 `/metrics` OpenMetrics 0.0.4 实时抓取（含 Web 工作台预览面板）与全响应 `X-Trace-Id` / W3C `traceparent` 追踪；
- ⚡ 全链路 SSE 实时事件滚动推流与全局黑屏命令镜像。

```
┌────────────────────────────────────────────────────────────────────────┐
│  🌐 Agent Body 监控大屏控制台 (http://127.0.0.1:8765)           │
├───────────────────────────────────┬────────────────────────────────────┤
│ 事实图谱拓扑视图 (Canvas 力导向图)│ 活跃多 Agent 协作锁矩阵            │
│  [进程] -> :8080 [端口]           │  • port:8080 (Exclusive, 45s TTL)  │
│  [服务] -> agent-body.service     │  • dir:/work (Shared, 120s TTL)    │
│  [资产] -> shared_proj/           │                                    │
│                                   │ ⚡ 实时 SSE 事件推流                │
│                                   │  [18:20] Agent-A 申请加锁成功      │
└───────────────────────────────────┴────────────────────────────────────┘
```

---

## 四、活体治理日常实操速查（九大新特色）

除日常六部曲外，当长期使用 Agent 本体时，以下常用命令帮你保持记忆新鲜、上下文轻量、宿主机整洁：

```bash
# 1. 错误记忆降级 / 恢复 / 查看已降级列表
agent-body memory demote <id> --reason "旧版本建议已失效"
agent-body memory demoted
agent-body memory restore <id>

# 2. 冲突或修订记忆的原子权威覆盖
agent-body memory conflicts
agent-body memory override --supersede <id1> --supersede <id2> --content "权威结论..."
# 若保留既有条目：agent-body memory override --keep <win_id> --retire <old_id>

# 3. 查看文档/多模态文件的内容级语义切片
agent-body asset segments <path>

# 4. 收工手工录入事实元数据（默认合并，--no-merge 覆盖）
agent-body fact manual asset --path /abs/path/to/file --desc "用途说明"
agent-body fact manual node --id svc:demo --node-type service --label demo
agent-body fact manual edge --source-id svc:demo --target-id port:8080 --relation binds

# 5. SKILL 冷库托管与真实按需唤醒（省常驻上下文税）
agent-body skill audit
agent-body skill vault-park <skill_name>
agent-body skill wake <skill_name> --mode stage --ttl-secs 1800
agent-body skill unstage <skill_name>

# 6. 多 Agent 资产 4D 碰撞防重
agent-body skill artifacts
agent-body skill collisions
agent-body skill check-create --kind skill --name my-tool --description "意图描述"
agent-body skill promote-canonical <artifact_id>

# 7. 任务后临时实证环境回收（默认预览，确认加 --apply；reusable_env 自动写 <workspace>/note/ 后停服）
agent-body body session resources <session_id>
agent-body body session reclaim <session_id>
agent-body body session reclaim <session_id> --apply

# 8. 6D 反熵增巡检与自纠错
agent-body feedback anti-entropy
agent-body feedback anti-entropy --repair --dry-run

# 9. 日常高价值护栏与记忆品质治理（v1.3 / v1.4）
agent-body shim install --commands git,docker,psql,cargo,curl   # 可选单会话安全垫片，不改 ~/.zshrc
agent-body memory quality                                       # 查看记忆品质分层 (golden/healthy/cooling/low)
agent-body memory govern                                        # 默认 dry-run 衰减与归档预览，确认加 --apply
```

> [!TIP] 写穿失效由纯用户态三道同步屏障保障（Hook 内联写穿 + Shell 写重定向追踪 + 读时 `stat` 兜底），无需 eBPF 或 root 权限。

---

## 五、企业业务流程与 AI 数字员工执勤闭环（SOP v2）

把 AI Agent 接入工单、CMDB、CI/CD、数据库巡检等企业业务流程时，推荐按以下 6 步标准化执勤闭环运行，实现“可交接、不撞车、可撤回、防跑飞、可追责、可验收”：

```bash
# 1. 上岗接班：拉取宿主机事实与 <=300 tok 跨脑/跨班次接力胶囊
agent-body brief

# 2. 原子领单：多数字员工并发接单防重做（带单调 fencing_token）
agent-body body task-claim ticket-2026-042 --agent-id worker-a --fencing-token 1
agent-body body task-list

# 3. 变更前哨：1 次合并检查协作锁、影响面爆炸半径与历史避坑记忆
agent-body body preflight-edit ./src/service.rs --session-id sess-042

# 4. 护栏下执行：自动触发写前微快照 (undo_checkpoint v2)、CaMeL 污点 v2、loop_breaker 与 budget_guard
agent-body body undo-list --session-id sess-042
agent-body body undo-rollback --group-id grp-042              # 默认 dry-run 预览 diff；确认后加 --apply（单文件用 --snapshot-id）
agent-body body taint-status --session-id sess-042            # 如有污点提级，人工核验后执行 taint-clear（写入双域审计）

# 5. 提交前与收口：verify_gate 自动提醒未验证脏源码（默认 warn，文案 [agent-body 验证门禁]），完成后释放任务并生成交接胶囊
agent-body body task-release ticket-2026-042 --agent-id worker-a --fencing-token 1
agent-body close sess-042 --clean-temp

# 6. 交付回执、幂等核查与载荷绑定审批（Wave 4 企业级工作流闭环）
agent-body body receipt --session-id sess-042 --ticket-ref ticket-2026-042 --file ./src/service.rs
agent-body body receipt --verify <RECEIPT_ID>
agent-body body idempotency-list --limit 20
agent-body body approve --action lock_force_release --target port:8080 --payload-sha256 <SHA> --ticket-ref ticket-2026-042 --bound-agent worker-a --risk-summary "释放僵尸锁"

# 7. 零 Token ROI 验收：查看 26 项核心特征记分卡、失败分类与慢漂移告警（MCP: body_state dev/full；Web: /api/v1/body/feature-scorecard）
agent-body body evolution --features
```

> [!IMPORTANT]
> **边界与档位说明**：`core` 档位（默认 10 工具 / `7` action / `4,024 B`，含 `annotations`）保持冻结不膨胀；上述 `preflight_edit` / `undo_*` / `taint_*` / `task_*` / `work_receipt_*` / `idempotency_list` / `feature_scorecard` 的 MCP `body_state` 接口开放于 `dev`（78 action）/ `ops`（105 action）/ `full`（105 action）档位，CLI 与只读 Web REST 端点同步对等。若接入外部企业 MCP，推荐通过 `agent-body mcp --gateway` 启用 SHA-256 钉扎与 `[[gateway.secret_bindings]]` 零明文句柄注入。

---

## 六、常见问题速查表 (FAQ)

| 疑问 / 现象 | 根因解释 | 快速解决指引 |
|:---|:---|:---|
| **执行命令报 `agent-body: command not found`** | `~/.local/bin` 或编译产物 `target/release/` 未加入系统 PATH | 预编译安装用户执行 `export PATH="$HOME/.local/bin:$PATH"`（并写入 `~/.bashrc` / `~/.zshrc`）；源码编译用户可执行 `export PATH="<workspace>/target/release:$PATH"` 或 `make install` |
| **端口已被占用，本体如何处理？** | 内核 `/proc/net/tcp` 扫描到绑定记录 | `agent-body env port <PORT>` 会直接列出占用者的 PID、进程名及推荐的备选端口 |
| **多 Agent 并发操作报 `CONFLICT` 锁冲突** | 另一 Agent 持有该资源排他锁或祖先目录排他锁 | 等待持锁 Agent 释放或租约到期；持有者可用 `coordination release --holder-agent` 正常释放，force 默认关闭 |
| **Web 监控大屏在外部机器打不开** | 默认仅监听本地安全地址 `127.0.0.1` | 启动时添加 `--host 0.0.0.0` 并配置 `AGENT_BODY_WEB_TOKEN`（或 `[web].auth_token`）允许跨网络访问与写操作：`AGENT_BODY_WEB_TOKEN=<token> agent-body web --host 0.0.0.0`（未配置 Token 时所有写端点与 `/api/v1/env/gc` 将 Fail-Closed 返回 `403`） |
| **数据存放在哪里？如何备份？** | 默认全部持久化在 `~/.agent-body/` 目录下 | 备份 `~/.agent-body/body.db` 文件或通过 `agent-body storage migrate` 导出 |
