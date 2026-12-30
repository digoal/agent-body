# docs/manual/09-hooks-integration.md — Agent Body HOOK 机制与自动化接入指南

> **版本**: v1.6.0 (Phase 14 ~ 100 + M0–M4 + RFC 24/28/29 脑体神经总线 · 支持 Antigravity / Claude Code `.claude/settings.local.json` / Cursor / Codex / Hermes / Git + `hooks bridge` + `mcp --gateway` + opt-in `shim`)  
> **适用对象**: 所有接入 Agent Body 的智能体框架、定时脚本与宿主运维体系

---

## 一、为什么需要 HOOK 驱动接入？

传统模式下，Agent 必须**主观记得**在行动前调用 `body_port_check` 或行动后调用 `body_memory_add`。
这种被动 MCP 调用的主要弊端：
1. **模型遗忘与幻觉**：长对话或高负载下，模型经常忘记调用辅助工具；
2. **缺乏原子保障**：文件产出后如果没有手动注册，宿主机资产索引就会脱节；
3. **协同成本高**：每个会话都需要注入繁琐的 Prompt 提示。

**HOOK 模式（Phase 42 已升级 AOPCC 悲观-乐观自适应并发控制）**将Agent 本体能力深度内嵌进宿主与会话执行回路：
- **开工阶段（SessionStart / `body_brief`）**：签发 MVCC **乐观直通契约 (`Optimistic Leases`)**（`<= 120 tok`），允许高置信可逆操作（如本机 `psql -p 5432`、`<workspace>/tmp/` 沙盒与已装 CLI）免除回路前置查询税；
- **执行前（Pre-Hook）**：通过 `ConcurrencyPolicyClassifier` 划分 `OPTIMISTIC` / `CAUTIOUS_CAS` / `PESSIMISTIC_LOCK`，对端口 `bind`、高危系统路径、破坏性命令与多 Agent 锁冲突执行强制悲观前置排查，并对乐观客户端动作零阻塞放行；
- **执行后（Post-Hook）**：成功写操作自动登记资产索引与拓扑；当乐观执行报错（`Connection refused` / `password authentication failed` / `command not found` / `Address already in use`）时，`OptimisticFailureDiagnoser` 在毫秒级（纯内存诊断 `< 2 ms`，含 `/proc` 端口反查约 `10~25 ms`）内反查宿主机真实端口/工具/服务并注入自愈处方，同时触发对应乐观租约置信度降级；
- **守护端（EventBus）**：跨平台 OS 文件监听（Linux `inotify` / macOS `FSEvents` / Windows `ReadDirectoryChangesW`）与用户态事件由异步总线快速广播（延迟 < 1ms），按规则触发外部脚本或 Webhook。

---

## 二、事件总线与规则配置 (`config.toml`)

在 `~/.agent-body/config.toml` 中配置 `[[hooks]]`：

```toml
# 示例 1: 本地脚本响应
[[hooks]]
event = "on_file_created"
filter = { path_prefix = "$HOME/workspace", extensions = [".md"] }
action = "exec"
command = "agent-body asset scan {path}"

# 示例 2: 外部 Webhook 推送
[[hooks]]
event = "on_memory_added"
filter = { tags_contain = ["decision", "architecture"] }
action = "webhook"
url = "http://127.0.0.1:9000/webhook/notify"
timeout_ms = 3000
```

### 支持事件列表
| 事件标识 | 触发时机 | 典型载荷字段 |
|---|---|---|
| `on_file_created` | inotify / Agent 产出新物理文件 | `path`, `source`, `timestamp` |
| `on_file_modified` | 物理文件被修改 | `path`, `source`, `timestamp` |
| `on_file_deleted` | 物理文件被删除 | `path`, `source`, `timestamp` |
| `on_asset_registered` | 资产成功建档登记 | `path`, `object_type`, `owner` |
| `on_memory_added` | 长期记忆写入成功 | `memory_id`, `memory_type`, `tags` |
| `on_lock_acquired` | 协作锁成功持有 | `resource_type`, `resource_id`, `holder_agent` |
| `on_lock_released` | 协作锁释放或失效 | `resource_type`, `resource_id` |

---

## 三、Post-Hook 全自动回写引擎 (AutoSyncEngine)

当 Agent 通过 `write_file` / `edit_file` 或相关工具产出物理文件后，`AutoSyncEngine` 在后置链路执行一体化原子回写：

```mermaid
flowchart TD
    A["Agent 执行 write_file / edit_file"] --> B["body_hook_post 调用"]
    B --> C{"白黑名单深度法则过滤<br/>(is_blacklisted)"}
    C -- "命中黑名单 (node_modules/.git/target等)" --> D["阻断入库并记录原因"]
    C -- "白名单/安全目录" --> E["自动资产注册 (upsert_asset)"]
    E --> F{"文件类型评估 (ext in md/toml/json/skill)"}
    F -- "代码/非知识文件" --> H["宏观拓扑节点刷新 (upsert_fact_node)"]
    F -- "知识/配置文档" --> G{"重要性规则评分门禁<br/>(RuleBasedImportanceScorer)"}
    G -- "is_noise = true (低价值/临时缓存)" --> H
    G -- "is_noise = false (高价值)" --> I["自动提炼首部摘要<br/>沉淀为 note 长期记忆"]
    I --> H
    H --> J["完成一体化回写，输出 AutoSyncResult"]
```

### 核心特性与用户态三道实时屏障（诚实说明）
> **不是 Linux eBPF / 内核层拦截**：eBPF 强依赖 Linux root/`CAP_BPF` 且不支持 macOS。`agent-body` 采用跨平台、零特权的**用户态三道确定性实时屏障**保障资产索引与 `ReadLedger` 新鲜度：
> 1. **同步有界 `PostToolUse` Write-Through (`src/hooks/write_through.rs`)**：`write_file`/`edit_file` 返回前默认同步失效 `ReadLedger` 并调用 `AutoSyncEngine::sync_file_output` 刷新 `assets`、`content_text` 与 `asset_segments`（单文件默认上限 `4 MiB`，超大文件标记 `stale_pending` 并回退异步补齐；紧急逃生门：`AGENT_BODY_ASYNC_POST_SYNC=1`）；`run_command` 通过确定性词法提取 `>`/`>>`/`tee`/`rm`/`mv`/`cp`/`touch`/`sed -i`/`git checkout -- <path>`/`truncate` 目标路径，同步刷新存在文件并将已删文件标记为 `missing`（清理旧切片）；
> 2. **OS 文件系统监听（`notify` crate）**：常驻 daemon 下通过 Linux `inotify` / macOS `FSEvents` / Windows `ReadDirectoryChangesW`（300ms 防抖）捕获进程外磁盘变更；
> 3. **读时 `stat` 新鲜度校验屏障 (`src/scanner/asset_search/stat_barrier.rs`)**：`AssetSearchEngine` 返回 Top-K 命中前执行微秒级 `fs::metadata` 核验（存在性 / `size` / `mtime`），绕过 Hook 的外部修改就地刷新 DB 与返回片段，已删本地文件立即标记 `missing` 并剔除过期命中。

1. **0 LLM 开销的摘要提取**：严格遵守设计规约 #2，不调用外部大模型做文本摘要，纯粹通过高效的结构化切分提炼关键信息；
2. **多层入库门禁**：结合 `RuleBasedImportanceScorer`（规约 #4），拦截缓存、构建产物等底噪干扰；
3. **宏观拓扑自动建链**：产出文件即时建立 `FactNodeRecord`（类型为 `file`），自动融入全局属性图，变更记录落入 `changes` 表；
4. **全链路零 Panic**：依据规约 #12，存储或分词异常均受防护并返回安全结果，不影响宿主调用主链路。

---

## 四、Agent 客户端 Hook 自动生成器 (`hooks generate`)

为了让各种主流 Agent 客户端快速接入Agent 本体协同体系，agent-body 提供了客户端 Hook 生成器：

### 1. CLI 命令行生成
```bash
# 生成 Antigravity 规约 (默认预览 Dry-Run)
agent-body hooks generate --client agy --dry-run

# 直接落地到当前工作区
agent-body hooks generate --client agy --out-dir .

# 为 Git 仓库生成 post-commit 钩子 (自动赋予 0o755 可执行权限)
agent-body hooks generate --client git --out-dir .

# 生成 Cursor 规则文件 (.cursorrules)
agent-body hooks generate --client cursor --out-dir .

# 生成 Claude Code 规范文件 (CLAUDE.md)
agent-body hooks generate --client claude --out-dir .
```

### 2. MCP 自动化接入 (`body_hook_generate`)
在 Agent 首次连接到宿主机时，可通过 MCP 工具一键自举规则：
```json
{
  "name": "body_hook_generate",
  "arguments": {
    "client": "agy",
    "out_dir": "$HOME/workspace/my-project",
    "dry_run": false
  }
}
```

### 3. 原生 `hooks bridge`、`TokenGuardEngine` 与三态运行模式旁路 (Phase 58 / 80)
对于支持 stdin/stdout Hook JSON 协议的客户端（Antigravity / Claude Code / Codex / Hermes），可直接将回调指向原生二进制命令 `agent-body hooks bridge`：
- 读取标准输入 `{ "hook_event_name", "tool_name", "tool_input", "tool_response" }`（支持 AGY `toolCall.args`/`toolCall.arguments` + `toolResponse`/`tool_response`/`toolResult` 与 Claude/Cursor/Codex/Hermes 标准格式；`tool_response` 支持纯文本或对象，失败判定识别 `isError`/`is_error: true` 或非零 `exitCode`/`exit_code`，错误文本提取顺序为 `stderr` / `error` / `content` / `output` / `stdout`）；`session_start`/`stop` 优先按 stdin 中的 `cwd`/`workspace_roots` 匹配所属项目胶囊与跨会话记忆，若 stdin 省略则自动回退到当前进程工作目录 (`current_dir`)；
- 自动遵循 `[runtime].mode` 与 `AGENT_BODY_MODE` 环境变量覆盖：`bypass` 模式下直接零阻塞透传放行；`shadow_ab` 模式下同步采集对比样本并落库 `audit_events` (`category="ab_shadow"`)；`body_only`（默认）执行完整 AOPCC 前/后置检查、`<2ms` 碰壁自愈处方注入（注：Claude/Cursor/Codex/Hermes 在 `post_tool` 当场返回自愈上下文；AGY 由 `post_tool` 缓存处方并返回 `{}`，随后在紧邻的 `pre_invocation` 通过 `injectSteps` 注入）与 **Phase 80 原生 Token 守卫**。
- **`PreToolUse` 破坏性命令拦截范围（`Bash`，实测清单；仅列这些，其余一律放行）**：
  - 拦截（`deny`）：`curl|wget … | sh/bash/sudo bash`（含 `bash -c "…|sh"`）、对根目录/`~`/`$HOME`/`/*` 的递归强制删除（`rm -rf`/`rm -fr`）、`git push -f`/`--force`、`chmod -R 777 /`、`mkfs*`、Fork 炸弹、高危 SQL 破坏语句（`DROP DATABASE` / `DROP TABLE` / `TRUNCATE`），以及 `v1.5.1` 与 `shell_guard` 对齐的外发凭据/密钥文件命令（`egress secret` 拦截）；
  - CaMeL 污点会话提级（`ask`）：会话被污点标记后，写入持久化敏感路径（含 `.github/workflows/`、`.github/actions/`、`.gitlab-ci.yml/.yaml`、`.circleci/`、`jenkinsfile`、macOS `LaunchAgents/LaunchDaemons`、`.claude/settings.json`、`.cursor/hooks.json`、`.gemini/settings.json` 等）或外发敏感信息时强制提级为 `ask`；
  - **不拦截**：`rm -rf ./build` 等项目内普通删除、先下载再执行（`curl -o f && sh f`）。这些默认由客户端自身的权限确认或 L2 `approval_token` 兜底；若希望在进程边界强制拦截 `git reset --hard`、`git clean -f`、`git branch -D` 及 `psql` 的 `ALTER SYSTEM` 等破坏性命令，可按需启用下文 `v1.4.0` opt-in `agent-body shim install`。
- **Codex 接线说明**：`agent-body init --client codex --out-dir .` 仅生成 `AGENTS.md`、`.codex/hooks/body_codex_bridge.py` 与 MCP TOML 片段，**不会**替你在 Codex 配置中注册 Hook；MCP 需手工写入 `~/.codex/config.toml`，Hook 是否被 Codex 加载取决于你的 Codex 版本，目前未做端到端验证。若需为处于 `soft_rules_only` 档位的 Codex 补齐强边界拦截，可按需启用下文 `agent-body shim install`（升级至 `enforced_via_shim`）。
- **输入解析边界**：`pre_tool` 收到非空畸形 JSON **或完全为空的 stdin** 时（非 `bypass` 模式）统一按 Fail-Closed 返回阻断（`decision: "deny"`），详见下文第 4 条边界说明。
- **Phase 80 原生 Token 守卫与 AGY 开箱套件**：
  - `body_hook_pre` / `hooks pre` / `hooks bridge pre_tool` 内置 `TokenGuardEngine`：阻断 `node_modules`/`__pycache__`/`dist`/`build`/Rust `target`（`target/debug`、`target/release` 或同级含 `Cargo.toml`）/锁文件/单行压缩文件的无切片整读（保留 `StartLine`/`EndLine <= 200` 行逃生口），对 `>36KB` 或 `>600` 行大文件返回 `overwrite: {"StartLine": 1, "EndLine": 250}`，为 `rg` / 递归 `grep` / 独立 `find` 自动注入忽略规则与 `180` 行截断上限，并将拦截与改写记录至 `audit_events` (`category="hook_pre_token_guard"`)；支持 `AGENT_BODY_TOKEN_GUARD=0` 一键旁路；
  - `hooks generate --client agy`（及 `body_hook_generate`）同步生成 `.gemini/config/hooks.json`（`"agent-body"` 节直连内置 `TokenGuardEngine` 的原生 `agent-body hooks bridge <event> --client agy`）、`.gemini/config/hooks/body_bridge.py`、`.gemini/config/hooks/token_optimizer.py` 与 `.ripgreprc`。

---

## 五、Session 生命周期自动绑定 (Session Lifecycle)

Agent 会话在执行过程中会自动完成生命周期托管：

1. **自动注册心跳 (`touch_session`)**：
   - Agent 首次调用 Pre/Post Hook 时自动建立会话状态；
   - 记录会话创建时间、工具调用次数与产出资产列表 (`artifacts_produced`)。
2. **超时自动归档结清 (`check_timeout_sessions`)**：
   - 默认 30 分钟无交互的冷会话将触发自动结清；
   - **规约 #8 严格约束**：自动回收触发的临时文件清理默认强制以 `dry-run` 模式运行，生成待清理列表，严禁盲目删除文件；
   - 自动聚合本次会话的变更日志并沉淀到长期记忆。

---

## 六、Webhook / SSE / Unix Socket 主动推送通道

Agent 本体提供三种低延迟主动通知通道，实现宿主与外部监控体系的实时联动：

1. **SSE 实时事件流 (`/api/v1/stream`)**：
   - Web 客户端与外部仪表盘可直接订阅；
   - 包含每 15 秒保活 Ping 与事件自动推流。
2. **HTTP Webhook (`WebhookPusher`)**：
   - 符合规约 #1 的 `BodyResponse<T>` 统一封套；
   - 支持指数退避重试（重试 3 次，间隔 100ms, 200ms, 400ms）。
3. **本地 Unix Domain Socket (`UdsBroadcaster`)**：
   - 面向本地高性能进程，广播延迟 < 0.1ms，轻量零拷贝。

---

## 七、Hook Pipeline 链式编排引擎 (`HookPipelineEngine`)

针对复杂的自动化工作流，Agent 本体支持声明式 Pipeline 编排：

```mermaid
flowchart LR
    E["物理事实事件<br/>(BodyEvent)"] --> H{"防抖哈希去重<br/>(debounce_ms)"}
    H -- "窗口内重复" --> S["记录 SkippedDebounced 审计"]
    H -- "通过" --> S1["Step 1: 条件过滤与命令执行"]
    S1 -- "成功" --> S2["Step 2: 外部 Webhook 投递"]
    S1 -- "失败且 on_failure = abort" --> A["中止后续链路并告警"]
    S2 --> D["持久化记录审计流水 (ChangeRecord)"]
```

### 核心特性
1. **多级步骤串联**：支持顺序执行多步骤动作（本地脚本执行与远程通知）；
2. **可配置失败策略**：`abort`（立即中止后续执行）与 `continue`（容错继续）；
3. **基于事件哈希的防抖去重**：防止高频文件保存触发惊群雪崩；
4. **全链路持久化审计流水**：自动通过 `ChangeRecord` 记录入库，并同步至 DuckDB 分析池。

---

## 八、白黑名单与物理真实安全准则

1. **零捏造原则**：事件总线仅发射物理存在的客观事件；
2. **白黑名单深度法则**：黑名单目录（如 `node_modules`、`.git`、`target`）内的文件变化会被 HookDispatcher 自动阻断，绝不下发外部动作；
3. **非阻塞异步机制**：所有总线广播与钩子分发均在独立 Tokio 任务中异步运行，保障毫秒级系统开销。
4. **`hooks bridge pre_tool` 输入边界与客户端差异**：
   - 遇到**非空畸形 JSON** 时（非 `bypass` 模式）直接 Fail-Closed 返回 `deny` 阻断；
   - 遇到**空 stdin** 时同样按 Fail-Closed 返回 `deny` 阻断；
   - Claude Code 的 `.claude/settings.local.json` 为写/执行 matcher 显式声明了 `onFailure: "block"`（进程异常崩溃时由客户端兜底拦截），而 AGY 的 `.gemini/config/hooks.json` 当前未包含该字段，Fail-Closed 主要由 `agent-body hooks bridge pre_tool` 进程内校验承担。

---

## 九、微内核 7 大生命周期 Hook 插槽（`kernel/` · Phase 70~74）

在微内核版及精简发行版（`aiops-probe` / `dba-sentinel` / `kernel-minimal`）中，所有扩展遵循统一 `FailClosed`（安全失败即拒止）与 `FailOpen`（旁路审计不阻断）分级策略挂入 7 大插槽：
1. `ClientAuthHook` (`FailClosed`)：HTTP Bearer Token、mTLS 证书 CN 映射与强制读鉴权；
2. `ObjectAccessHook` (`FailClosed`)：按 `caller` / `tenant_id` 下推 RLS 行级过滤谓词；
3. `PlannerRewriteHook` (`FailOpen`)：改写或驳回高危 FDW/检索扫描计划；
4. `ExecutorStartHook` (`FailClosed`)：AOPCC 权限校验与高危操作二次确认拦截；
5. `ExecutorEndHook` (`FailOpen`)：算子失败捕获并注入诊断与自愈处方；
6. `TupleRedactHook` (`FailClosed`)：入站防注入清洗 + 出站凭据/PII 脱敏；
7. `EmitAuditHook` (`FailOpen`)：复用同一 `trace_id` 将双域 `AuditEnvelope` 送入 SIEM / 审计存储（`trace_id` 与微内核 `SlowOpRing`、RFC 5424 100% 贯通）。

---

## 跨大脑 Token 归因与主权护城河账本 (`token-audit --sovereign`)

`TokenAuditAnalyzer` 原生发现并按字节游标增量解析三大异构大脑客户端日志：

- **Antigravity**：`~/.gemini/antigravity-cli/brain/<conv_id>/.system_generated/logs/transcript[_full].jsonl`
- **Claude Code**：`~/.claude/projects/<slug>/<session_id>.jsonl`（解析 `message.model`、独立剥离 `cache_creation_input_tokens` 不折入基础输入、`tool_use`/`tool_result`）
- **Codex**：`~/.codex/sessions/**/*.jsonl`（按 `total_token_usage` 累计差分防重计，并扣减已含的 `cached_input_tokens`）

```bash
# 单大脑或全大脑同口径审计
agent-body hooks token-audit --client all --latest 12 --sovereign
agent-body hooks token-audit --client codex --latest 5 --json
```

**关键诚实口径字段（`sovereign_ledger` v1）**：
- `total_cache_creation_tokens` / `cache_write_pct`：独立核算 Claude Code 等客户端的缓存写入惩罚，不再混入 `total_input_tokens`；
- `effective_input_cost_units`（`EFF_UNITS`）：统一加权输入成本单位 = `1.0 × IN_TOK + 1.25 × CACHE_WR + 0.1 × CACHE_RD`（用于跨大脑归一化对比，不等同厂商实际美元账单）；
- `enforcement_tier` & `control_plane_status`（`CTRL`）：区分具备原生 OS 级 Hook 的 `os_pretool_hook`（`antigravity`/`claude`）、通过 opt-in Shell Shim 纳管的 `enforced_via_shim`（`brains_enforced_via_shim`）与仅软规则引导的 `soft_rules_only`（如未启用 Shim 的 `codex`），并按真实拦截/蒸馏/胶囊信号标注 `active_enforced` vs `read_only_log`（绝不虚报“已接入”）；
- `cross_brain_handoff_count` / `resumed_checkpoint_count`：严格区分同源恢复与真正的异构大脑接力闭环，宿主机资产与事实图节点/边计数直接走数据库精确 `SELECT COUNT(*)`（消除旧版 5,000/10,000 截断）。

对应三端同源入口：
- **MCP**：`body_state(action="sovereign_ledger", client="all", latest=12)`（开放于 `dev`/`ops`/`full`，不膨胀 `core` 档位）
- **Web REST & UI**：WebUI 治理 → Hooks 运维独立卡片（`#btn-hooks-sovereign-ledger`）调用 `GET /api/v1/body/sovereign-ledger?client=&latest=`；同时支持 `GET /api/v1/hooks/token-audit?client=&sovereign=1`（HTTP 端点禁用任意 `path` 参数并强制 `no_cache=true`）

---

## RFC 24 脑体神经总线与 Opt-In Shell Shim (`v1.4.0`)

- **B1 · Brain-Body Bus & 连接器矩阵**：`src/hooks/bus/{mod,pipeline,types}.rs` 将回调统一收敛为 4 条正交原语（`SENSE`/`GUARD`/`COMMIT`/`GOVERN`）与 `ReflexPipeline`；声明式 `ClientCapabilityProfile` 与 3 级 `EnforcementTier` 覆盖 6 家客户端（`antigravity`/`claude`/`cursor`/`codex`/`hermes`/`git`）。
- **B2 · MCP Gateway**：`agent-body mcp --gateway` 接管第三方 MCP 工具流量，实施 SHA-256 钉扎 Fail-Closed、递归注入扫描、PDP/IFC、脱敏蒸馏与双域审计（回环 P99 `< 2ms`）；`--gateway-profile minimal` 仅暴露 10 个 `core` 前置工具（`3,589 B`）并将上游标为 `defer_loading: true`。
- **B3 · Opt-In Shell Shim**：为缺乏原生 `PreToolUse` Hook 的 `soft_rules_only` 客户端提供边界兜底，零 DB 启停、绝不修改 `~/.zshrc` / `~/.bashrc` / 全局 `PATH`，卸载 100% 无残留：

```bash
agent-body shim install [--commands git,docker,psql,cargo,curl] [--dir <DIR>] [--dry-run] [--json]
agent-body shim status [--dir <DIR>] [--json]
agent-body shim uninstall [--dir <DIR>] [--dry-run] [--json]
```

默认目录为 `~/.agent-body/shims/`（按 `argv[0]` 硬/软链分发至单二进制 `agent-body`）；保守只读白名单快路径零 DB、进程内决策实测 **`p50=1µs / p99=21µs`**（`< 5ms` SLA，端到端含子进程拉起约 `~3.5ms`），慢路径经 `ReflexPipeline` 裁决（拦截返回 exit `126`、`[SHIM_DENY]` + `Recovery:` 结构化提示、协调锁防撞与双域审计）。

---

## Wave 3 数字员工护栏与 AGY `rx_cache` 延迟注入

### 1. 四类护栏注入前缀

Hook 桥接器在检测到异常模式时，按模块注入以下标准化前缀提示（供 Agent 与排障日志统一识别）：

| 护栏模块 | 源码位置 | 提示前缀 | 核心作用 |
|---|---|---|---|
| **会话污点 v2** | `src/hooks/session_taint.rs` | `[agent-body 污点护栏]` | 追踪外部不可信输入污染传播，拦截或提示高危越权操作；可通过 `body taint-status` / `body taint-clear` 查看或清除 |
| **循环熔断** | `src/hooks/loop_breaker.rs` | `[agent-body 循环熔断]` | 识别相同命令或同一文件的重复无效重试，超过阈值触发熔断提醒 |
| **验证门禁** | `src/hooks/verify_gate.rs` | `[agent-body 验证门禁]` | 在任务收尾/关键变更后检查是否执行验证动作，支持 `off` / `warn` / `strict` 三档 |
| **预算护栏** | `src/hooks/budget_guard.rs` | `[agent-body 预算护栏]` | 限制单会话工具调用上限与连续失败次数，防失控烧钱与死循环 |

### 2. 配置项（`config.toml` / `config.example.toml`）

```toml
loop_breaker_enabled = true
loop_breaker_cmd_threshold = 3
loop_breaker_edit_threshold = 4

# 验证门禁模式：off | warn | strict
verify_gate_mode = "warn"

budget_guard_enabled = true
budget_max_tool_calls = 200
budget_max_consecutive_failures = 8
```

### 3. AGY `rx_cache` 延迟注入（`deferred_inject`）

在 Antigravity (`agy`) 原生 Hook 协议中，`PreToolUse` / `PostToolUse` 阶段不消费 `additionalContext` 字段：
- `src/hooks/connectors/native_render.rs` 对 AGY 的 `PreToolUse` / `PostToolUse` 直接返回 `canonical.clone()`，**不在工具钩子阶段调用 `pop_rx_cache`**；
- 自愈处方与护栏提示保留在 `rx_cache`（状态为 `deferred_inject`），等待下一轮 `PreInvocation`（`src/hooks/bridge_lifecycle.rs`）弹出并通过 `injectSteps` 注入模型上下文，确保不丢失且不破坏工具调用返回值格式。

---

## Wave 4 企业级数字员工闭环与零 Token 遥测对等 (`v1.4.3`)

在 Wave 3 护栏之上，Wave 4（[RFC 26](../design_doc/26-digital-employee-wave4-enterprise-workflow-spec.md)）在不新增 SQLite 表、不新增 SPI、不膨胀 `core` 档位（10 工具 / 7 action）的前提下补齐企业业务工作流四原语：

- **幂等去重守卫（`src/hooks/idempotency_guard.rs`）**：对外部副作用/重试敏感操作记录幂等指纹，拦截重复提交并支持 `agent-body body idempotency-list` / `body_state(action="idempotency_list")` / `GET /api/v1/body/idempotency` 只读核查；
- **参数绑定审批（`approval_binding`）**：`agent-body body approve` 与 `POST /api/v1/policy/approve` 支持可选 `payload_sha256`、`ticket_ref`、`bound_agent`、`risk_summary` 绑死审批对象，防范「批 A 执 B」；
- **防篡改工单回执（`src/body/work_receipt.rs`）**：按会话/工单生成含 SHA-256 指纹的交付回执并支持离线验真（`body receipt --verify <ID>`、`work_receipt_{generate,verify,list}`、`GET /api/v1/body/receipts`）；
- **O(1) 失败分类器（`src/hooks/failure_taxonomy.rs`）**：在零额外 LLM Token 前提下将运行失败归类，聚合输出于 `failure_taxonomy_summary`（同步接入 `body evolution --features` 与 `/api/v1/body/feature-scorecard`）；
- **Emitter-Evaluator Parity 与校准**：修复 `shell_guard` / `aopcc_recovery` / `procedural_playbook` / `task_claim` 4 条缺失遥测埋点，校准 `undo_checkpoint`、`read_ledger`、`handoff_verify`、`preflight_edit`、`session_taint`、`budget_guard` 评分口径，并将 `read_ledger_cross.rs` 收敛为不截断新会话中小文件（`<500L && <32KB`）或显式有界切片读取（`<=400L`）。

---

## Wave 5 企业级执行治理与反虚胖止血 (`v1.5.1`)

Wave 5（[RFC 30](../design_doc/30-digital-employee-wave5-enterprise-execution-spec.md)）在 **0 新表（33）/ 0 新顶层模块（27）/ 0 新核心 SPI（66）/ 0 新顶层 MCP（47，`core=10` 冻结）** 约束下继续强化执行治理：

- **Layer 0 止血事实校准**：收敛 `aopcc_recovery`、`budget_guard` 与 `failure_taxonomy` 信号，为 `work_receipt` 增加会话作用域隔离、RFC 2104 `hmac_sha256` 签名校验以及可选的 `runtime.work_receipt_auto_on_close` 自动签发开关；
- **时序与变更冻结窗口守卫**：`runtime.temporal_policy_enabled` 开启单调最小权限时序守卫，`runtime.change_freeze_windows`（如 `["Mon-Fri 09:00-17:00 UTC:block"]`）在 MCP Gateway 与治理接口上按窗阻断/告警高危变更；
- **租约续期、委派与补偿闭环**：通过 `task_claim_default_ttl_secs`（默认 `300s`）结合 `task-renew` / `task-delegate`、`approval-{request,pending,decide}` 与 `saga-{list,compensate}` 构成完整的跨会话执行契约，并在 `FEATURE_CATALOG`（`18 → 22`）中以 `#19 temporal_policy_guard`、`#20 change_window_guard`、`#21 saga_lifecycle`、`#22 delegation_contract` 接受零 Token 记分卡验真。


