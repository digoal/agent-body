# Agent Body — Agent 本体（宿主机具身底座）

> **AI 模型是可随时切换的瞬态大脑，Agent Body 是宿主机上永不失忆、防误操作、可审计、可验收的物理身体。**  
> **六大生理器官 + 第七涌现中枢 × 单二进制交付**：感官与知识网络 · 小脑 AOPCC 反射 · 海马体与跨大脑连续性 · 规约脊柱与 `L0~L3` 包络 · 性能稳态与安全控制面 · 多体联邦 Mesh，外加由它们涌现出的**第七中枢「意识觉醒 · 自动逆熵」**（RFC 42，默认 0 后台 Token）——让 AI 安全接入企业业务流程（工单 / CMDB / CI-CD / 数据库 / 研发运维），把对话模型变成**可上岗、可交接、可撤回、可追责、可验收**的 Agent 数字员工。

[![Version](https://img.shields.io/badge/Version-v1.7.2-245A6B.svg)](docs/releases/v1.7.2.md)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-BE653B.svg)](https://www.rust-lang.org/)
[![Tests](https://img.shields.io/badge/Workspace_Tests-1840_Total-2F7A66.svg)](docs/src_doc/development.md)
[![Parity](https://img.shields.io/badge/MCP%2FCLI%2FWeb_Parity-47%2F47-1E4B5A.svg)](docs/manual/04-mcp-integration.md)
[![SQLite](https://img.shields.io/badge/SQLite-FTS5_Bundled-2F7A66.svg)](https://sqlite.org/)
[![MCP](https://img.shields.io/badge/Protocol-MCP_stdio_%7C_Gateway-6B4C9A.svg)](docs/manual/04-mcp-integration.md)
[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**快速直达**：[赛道定位与竞品对比](docs/markdown/agent-body-landscape-and-advantages.md) · [系列演讲总览（7 讲专题，含第 07 讲意识觉醒）](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/index.html) · [深度技术演讲](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/agent-body-deck.html) · [对外路演 PPT](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/presentation.html) · [安装手册](INSTALL.md) · [零重扫演进活地图](EVOLUTION_GUIDE.md) · [30 天 Canary 外测](docs/eval/CANARY-30D.md) · [评测归档](docs/eval/README.md)

---

## 30 秒看懂：你会在哪 5 个真实场景立刻用上它

写给每天重度使用 **Claude Code / Cursor / Codex / Antigravity / Hermes** 的开发者——无需外部数据库或常驻依赖，一个本地 Rust 单二进制（旗舰版 Linux 仅需系统库 `libstdc++6`）解决真实研发宿主机上的五大顽疾：

| 真实开发场景（痛点） | Agent 本体怎么帮你兜底 | 典型入口与实测效果 |
|---|---|---|
| **1. 隔夜复工 / 换脑不再从零摸黑** | 跨客户端共享 `<=300 tok` 脱敏接力胶囊 + 双通道混合记忆检索（FTS5 + 可选向量 RRF）+ 品质治理（`boost`/`downweight`/`govern`/`recompile`） | `agent-body brief` · `Track 3` 跨会话总 Token **`-47.28%`**、轮次 **`-33.33%`** |
| **2. 怕删库、泄密、乱改或被三方 MCP 注入** | 中央 PDP（`P99=28µs`）+ IFC 污点保险库（`secret_ref` 零明文）+ `TrajectoryGuard`（**`42/42` 对抗 0% ASR**）；三方 MCP 可经 **`mcp --gateway`** 统一钉扎与注入扫描；软规则客户端可选装 **`shim install`** | `agent-body mcp --gateway`（回环 **`P99 < 2ms`**）· `agent-body shim install`（快路径 **`p50=1µs / p99=21µs`**） |
| **3. Token 被大仓库目录和几十个 SKILL 烧光** | 三层防爆护栏：Hook 噪音蒸馏 + MCP 按需档位（默认 `core` 仅 10 工具 / `4,024 B`，含 `annotations`）+ **SKILL 无损冷库**（量化常驻税 → 物理停泊 → 按需唤醒） | `agent-body skill audit` → `vault-park` → `wake`（随时 `vault-restore`） |
| **4. 改一行代码怕牵连未知服务 / 端口撞车** | 物理感官（文件/进程/端口/多模态切片）+ `L1~L3` 依赖图谱与爆炸半径 + CodeGraph 函数级符号穿透 + **零 eBPF 用户态三道同步写穿屏障** | `agent-body env port 8080` · `agent-body links impact <path>` |
| **5. 多 Agent 并行干活互相踩踏** | 目录/端口互斥租约 + WFG 死锁消解 + 联邦节点状态（默认运行时）；内核 SDK / 压测原语另含双轨 `VQueue`（抖动 `-8.87%`）、原子 CAS `task_claim`（12 Agent 零脑裂）与 TTL CoW 分支 | `agent-body web --port 8765`（**12 大顶层视图 / 16 大功能工作台** + 7 幕剧场） |

### 先说清边界：它适合谁，不适合谁？

以下数据来自仓内 **68 组配对真机 A/B 实测**（详见 [v1.2.0-ga-summary.md](docs/eval/v1.2.0-ga-summary.md)），**严格区分**真实端到端账单与单操作微基准，绝不画饼：

| 评测口径 / 工作流 | 实测结果 | 坦诚结论 |
|---|---|---|
| **真实端到端 · 隔夜续做同一仓库（`Track 3`，`n=48`）** | `cache_inclusive` 总 Token **`-47.28%`** · 轮次 **`-33.33%`** (`6→4`) · 跨库串扰 **`0`** | ✅ 强烈推荐接入 `core` 档与接力胶囊 |
| **真实端到端 · `agy` `core` 跨会话探索（`n=3`，2026-12-25）** | 续做 1 次即回本：S2 输入 **`-21.9%`** · S2 耗时 **`-44.7%`** · 总输入 **`-6.4%`**；极短空问答稳态固定开销约 **`+1.3k`** | ✅ 适合跨会话续做，详见 [agy-core-ab-2026-12-25.md](docs/eval/agy-core-ab-2026-12-25.md) |
| **真实端到端 · 仅看新生成 Token（`Track 3 uncached`）** | pooled **`-19.29%`**（Claude `-27.36%` / Gemini `-26.36%`），距 `-30%` 尚差差距 | 🔬 公开复盘中，见 [track3-uncached-gap-analysis.md](docs/eval/track3-uncached-gap-analysis.md) |
| **真实端到端 · 首次冷启动一次性问答（`Track 1`）** | `uncached` **`+1.11%`**（基本持平冷启动税） | ❌ 一次性杂题不要装它指望省钱 |
| **微基准 · 单操作检索/防爆压缩（`Bench v4.1` `W1~W22`）** | 探索操作压缩 **`-99.23%`** · 放置 `~30 μs` · 3 跳图 `~120 μs` · FTS5 `~250 μs` | 📏 仅代表单次检索/防爆压缩，不等于整会话账单 |

> 🚀 **正在招募 3–5 位外部开发者参与 30 天实测（`2027-01-08` 公开复盘）**：5 分钟无损接入，真实槽点直投 [Canary Feedback](.github/ISSUE_TEMPLATE/canary_feedback.yml)（详见 [CANARY-RECRUITMENT.md](docs/eval/CANARY-RECRUITMENT.md)）。

---

## 企业业务流程接入：AI Agent 数字员工落地的 6 大确定性优势

当企业把 AI 从“聊天助手”推进到工单处理、CMDB 变更、数据库诊断、CI/CD 研发运维等真实业务流程时，瓶颈往往不是模型不够聪明，而是**缺乏宿主机侧的确定性执行底座**。Agent Body 以 0 新增外部依赖的单二进制形态，补齐数字员工上岗所需的 6 个硬约束：

| 企业落地顽疾 | Agent Body 确定性机制 | 可核验入口与边界 |
|---|---|---|
| **跨班次、跨模型失忆与脏经验传导** | `<=300 tok` 脱敏接力胶囊（`session_close` / `handoff_verify` 核验）+ 混合检索 + Append-Only 冲突权威覆盖 + 记忆品质分级治理（`golden`/`healthy`/`cooling`/`low`） | `agent-body brief` · `memory quality\|govern\|override` · `Track 3` 跨会话总 Token **`-47.28%`** |
| **接入企业工具链与三方 MCP 怕泄密、怕注入** | `mcp --gateway` 统一托管外部企业 MCP，SHA-256 能力钉扎 **Fail-Closed** + 递归注入扫描 + `[[gateway.secret_bindings]]` 零明文凭据句柄注入 + **CaMeL 会话污点 v2**（染污会话写持久化路径或外发强制提级 `ask`，显式 `taint-clear` 须审计留痕） | `agent-body mcp --gateway`（回环 **`P99 < 2ms`**）· `body taint-status\|taint-clear` · 对抗 **`42/42` (0% ASR)** |
| **业务变更前盲操作、改坏难撤回** | `preflight-edit` 单次合成返回协作锁、影响面爆炸半径与历史踩坑记忆；`undo_checkpoint` v2 写前自动落盘 `<=2 MiB` 微快照（`0700/0600`），支持单文件与 `group_id` 多文件成组原子回滚（记录 `existed_before` 兼容删新建文件，默认 `dry_run=true`） | `agent-body body preflight-edit <path>` · `body undo-list` · `body undo-rollback --group-id <id> --apply` |
| **无人值守跑飞（死循环 / 未验证提交 / 超预算）** | 三道运行期护栏独立于主模型：`loop_breaker` 阻断同失败命令（3 次）或编辑震荡（4 次）；`verify_gate` 在 `git commit`/`push` 或 Stop 时校验脏源码（默认 `warn`，文案 `[agent-body 验证门禁]`）；`budget_guard` 在 80% 预警、100% 请求人工确认（`[agent-body 预算护栏]`） | 自动随 Hook 生效 · `config.toml` 配置阈值与模式（`off\|warn\|strict`） |
| **多数字员工并发撞车与责任无法追溯** | `task_claim` 原子任务认领（带单调 `fencing_token`，双宿主 12 Agent **0 脑裂**、`200/200` 唯一 `ab-<8-hex>`）+ 协作锁/WFG 死锁雷达 + 中央 PDP（`L0~L3`，`P99=28µs`）+ `L1/L2` 双域不可抵赖审计 + 可选 `shim` OS 命令快路径 | `agent-body body task-claim\|task-release\|task-list` · `agent-body shim install`（**`p50=1µs / p99=21µs`**） |
| **装了不知道有没有用（ROI 难以向管理层证伪）** | **反纸上谈兵 27 项特征记分卡（`FEATURE_CATALOG`）** + Wave 4/5/6 企业业务流程与数字员工闭环：FDE 角色包 + `pass^k` + Shadow 转正 → A2A-Lite 名片与班次交接（`card` / `shift-dispatch` / `shift-complete`）→ **零 Token 热路径反射总线（`reflex_bus`）** → **`SessionStart` 回执自动验签** → OKR/360/HR Adapter，**0 额外 LLM Token** 输出 6 态裁决（`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`）、4 态 **`EvolutionAction`**（`keep`/`tune`/`wire`/`demote_or_retire`）、激活率与慢漂移告警 | `agent-body body evolution --features` · `body emp {card,shift-dispatch,shift-complete}` · `body receipt` · `body approval-pending` · `body saga-list` · `body change-window-status` · `GET /api/v1/body/{feature-scorecard,receipts,idempotency,approvals/pending,sagas,change-window,delegations}` |

### 企业业务流程分层与边界声明（严守“递弱代偿”）

| 层次 | 谁来负责 | 说明 |
|---|---|---|
| **业务编排与审批流** | 企业既有 **BPM / ITSM / LangGraph / Dify / CrewAI** | Agent Body **不替代** 业务工作流编排器或主战 ReAct 循环 |
| **密钥托管与运行隔离** | 企业既有 **Vault / KMS / Docker / gVisor** | Agent Body 仅做句柄引用（`secret_ref` / `[[gateway.secret_bindings]]`）与命令门禁，**不替代** 密钥库或容器沙箱 |
| **宿主机感知与数字员工控制面** | **Agent Body（本仓库）** | 负责感官事实图谱、跨脑连续性、MCP Gateway 守门、变更前哨/微快照撤回、防跑飞三护栏、热路径反射总线（`reflex_bus`）、FDE 岗位包/`pass^k`/Shadow、A2A-Lite 名片与班次交接（`card`/`shift-dispatch`/`shift-complete`）、`SessionStart` 回执自动验签、OKR/360/HR 适配器、双域审计与 **27 特征** `EvolutionAction` ROI 记分卡 |
| **企业主数据与日志中心** | 企业既有 **OLTP 数据库 / SIEM** | `contrib/` 仅提供按需冻结参考桥接（如 `hook_auth_mtls_rbac` / `hook_gov_compliance` / `hook_audit_siem` / `fdw_cmdb_ticket`），不取代企业 SIEM 或 OLTP |

> 注：以上机制均已在 `v1.7.2` 源码与自动化测试中核验；真实生产收益遵循“先观测、后裁决”原则，日常未分组观测样本在记分卡中诚实标注 `observational`（详见 [25-digital-employee-wave3-anti-vaporware-spec.md](docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md) 与 [26-digital-employee-wave4-enterprise-workflow-spec.md](docs/design_doc/26-digital-employee-wave4-enterprise-workflow-spec.md)）。

---

## 3 分钟上手 (Quick Start)

> 💡 完整生产部署、跨平台依赖矩阵、Docker（含 `--target probe`）与 Systemd/LaunchAgent 托管见 [INSTALL.md](INSTALL.md)。

### 第 1 步：一键安装

```bash
# 方式 A：下载签名 Release（预编译包）+ SHA-256 校验安装到 ~/.local/bin（Linux/macOS x86_64 & arm64）
# 注：默认会隐式执行 `agent-body init --profile core` 并创建 `~/.agent-body/`（仅装二进制加 `-s -- --no-init`；国内加速可在 sh 前传 `AGENT_BODY_MIRROR=https://gh-proxy.com/`）
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"

# 方式 B：从源码编译安装旗舰版（`v1.7.2`，需 Rust 1.89+ / CMake / gcc；macOS 自动适配 SDK）
make build && make install
```

### 第 2 步：按客户端初始化

```bash
# 初始化 ~/.agent-body/ 并打印目标客户端 MCP 配置片段
# --client 支持: claude | cursor | codex | agy | hermes | git（加 --out-dir . 可在当前仓库生成 Hook）
agent-body init --client claude --profile core
```

**MCP 工具档位选型表**（`agent-body mcp --profile <core|dev|ops|full>`，与 `src/api/mcp_schemas.rs` 严格一致）：

| 档位 | 原生工具数 | `tools/list` 体积 | `body_state` 可用 action | 适用场景 |
|---|---:|---:|---:|---|
| **`core`（默认；兼容别名 `minimal`）** | **10** | **`4,024 B`**（含 `annotations`，较 `full` `71,028 B` 省 **`94.3%`**；无 `annotations` `3,589 B`） | `7` | 日常编码首选，低上下文税 + 内置召回回执与修订链 |
| **`dev`** | **21** | **`30,739 B`**（省 **`56.7%`**） | **`78`** | 重度研发：开放手工事实录入、SKILL 冷库、4D 防重、记忆品质治理、反熵增、主权账本与 Wave 3/4 护栏/回执/幂等/记分卡（经 4 个领域工具暴露） |
| **`ops`** | **23** | **`34,093 B`**（省 **`52.0%`**） | **`105`** | 平台运维：额外开放三态模式、Shadow A/B、性能体检、节点联邦与信任管理（经 4 个领域工具暴露） |
| **`full`** | **47** | `69.4 KB` (`71,028 B`，`gw_full=70,230 B`) | **`105`** | 完整能力：额外暴露 `body_memory_audit` 等全量工具 |

**跨客户端执行力三档诚实分级**（绝不虚报边界强度，`SovereignLedger` 实时审计）：

| 执行力等级 | 代表客户端 / 方式 | 实际能拦住什么 |
|---|---|---|
| **`os_pretool_hook`（强拦截）** | Antigravity / Claude Code / Cursor 原生 Hook | 工具执行前硬拦截高危写/删/端口冲突、注入替代处方并同步写穿 |
| **`enforced_via_shim`（可选垫片拦截）** | Codex 等无原生 PreToolUse Hook 客户端 + `agent-body shim install` | 拦截 `git`/`docker`/`psql`/`cargo`/`curl` 高危命令（退出码 `126` + `Recovery:`），零 DB、零改 shell rc |
| **`soft_rules_only`（软规则指引）** | 未启用 Hook 也未装 Shim 的会话 | 仅依赖规则提示词与 MCP 主动查询，主权账本如实标注不冒充硬拦截 |

### 第 3 步：按需启用高级护栏与指挥舱

```bash
# A. 纳管第三方 MCP（在 ~/.agent-body/config.toml 配置 [gateway] 与 [[gateway.upstreams]]）
agent-body mcp --gateway --gateway-profile minimal   # 默认 10 核心前门 + 上游 defer_loading + SHA-256 钉扎 Fail-Closed

# B. 为无原生 Hook 的客户端选装 Opt-In 边界垫片（绝不改写 ~/.zshrc / 全局 PATH，可无残留卸载）
agent-body shim install --dry-run
agent-body shim install
export PATH="$HOME/.agent-body/shims:$PATH" && agent-body shim status   # 仅对当前会话或目标客户端启动环境生效

# C. 启动单二进制 Web 2.0 指挥舱（12 大顶层视图 / 16 大功能工作台 + 8 幕离线剧场）
agent-body web --port 8765
```

<details>
<summary><b>展开查看日常高频 CLI 与 MCP JSON 配置片段</b></summary>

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

```bash
agent-body brief                                                                 # 开工简报与 AOPCC 乐观租约
agent-body place suggest --type script --name pg_slowlog_analyzer --intent "分析数据库慢查询日志"
agent-body env port 8080                                                         # 端口防撞检测与推荐
agent-body links impact <workspace>/shared_proj/demo.py                          # L1~L3 爆炸半径
agent-body links codegraph <repo-root> StorageProvider                           # 微观函数调用链穿透
agent-body memory search "数据库连接池故障应急" --hybrid --receipt                 # 双通道 RRF + 脱敏回执
agent-body skill audit && agent-body skill vault-park <SKILL>                    # SKILL 冷库减负
agent-body hooks token-audit --client all --latest 12 --sovereign                # 跨大脑主权效能账本
agent-body close session-20261221-01 --clean-temp                                # 完工结清与记忆归档
agent-body uninstall --out-dir . --purge-data --dry-run                          # 可逆卸载预览
```

```text
$ agent-body body vitals
🩺 五维本体生命体征 [body-54f9ef0a9a203852]: 综合稳态分 99.9/100 (healthy)
  - 感官清晰度      (25%): 100.0 [healthy] 资产 2000 条 · 节点 402 · 边 938
  - 反射灵敏度      (20%):  99.3 [healthy] 24h 反射样本 297 条 (命中 295 / 碰壁 2)
  - 海马体纯净度    (20%): 100.0 [healthy] 记忆 32 条 · 活跃胶囊 0 个
  - 代谢健康度      (20%): 100.0 [healthy] 最高磁盘使用率 83.2% · 过期锁 0 个
  - 免疫可溯度      (15%): 100.0 [healthy] 抽检最近 200 条双域审计流水
```

</details>

---

## 旗舰特性：第七涌现中枢 · 意识觉醒，自动逆熵（RFC 42 v3.0）

> **人脑里那个喃喃自语的声音，不是谁在说话，而是系统在跨时间连续对账。** Agent 本体要学的不是“每小时刷存在感”，而是**静息潜伏、失调分诊、连续内观、预测可证伪、不对自己撒谎**。

![意识觉醒 · 自动逆熵 v3.0：连续内观线程 × 主动推断假设 × 全通道逆熵闭环](docs/markdown/svg/consciousness-dmn-negentropy.svg)

六个生理器官各自产生躯体信号（记忆冲突、反熵缺陷、稳态惩罚、工具摩擦、跨类型记忆交汇）。第七中枢不新增器官、不新增表、不内置任何 LLM SDK，而是将**三网耦合模型（DMN × SN × CEN, Menon 2011）**、**全局工作空间点火（Baars 1988; Dehaene & Changeux 2011）**、**主动推断与预测加工（Friston 2010; Clark 2013）**及**连续内言（Alderson-Day & Fernyhough 2015）**工程同构进微内核：平时 0-Token 聚合自由能 **$F(t)$**，自动回查前向假设并执行内感受闭环；越过变构稳态阈值 $\theta_{\text{eff}}(t)$ 才由突显网络（SN）分诊，水合 **`<= 4 KiB` 带标签脱敏证据卡（`SomaticContextCard.tags`）** 与 **`<= 1 KiB` 连续内观线程（`IntrospectionThreadSummary`）** 交由外置大脑推理，最终经**传出副本核验**沉淀为真逆熵结晶并签发**可证伪前向谓词**。

| 你关心的 | 答案 |
|---|---|
| **多烧 Token 吗？** | 默认 `morning_epiphany` 模式 **0 后台 LLM 调用**（可选 `auto_dispatch_in_daemon = false` 显式放行）；点火仅把含可执行 `impulse_id` 的 **≤280 B** 通道化顿悟搭在下一次 `body_brief` 上 |
| **内观会不会“每次醒来都失忆”？** | **连续内观线程 (`<= 1 KiB`)**：跨脉冲自动携带 `thread_continuity_id`、前置结晶摘要、待验假设与近期证伪惊奇，连贯推进长期演化 |
| **结晶会不会变成无法证伪的鸡汤？** | **主动推断可证伪假设**：每条结晶签发 4 类 0-Token 确定性谓词（`zero_conflicts:` / `memory_pair_unlinked:` / `no_friction_recurrence:` / `free_energy_below:`）；违背立即判 `falsified` 并注入 **`+18.0` 认识论惊奇**与 `hyp:<id>` 锚点 |
| **账本诚实吗？摩擦与灵性噪声怎么治？** | 热力学账本将 **Tier-0 ΔF 与结晶 ΔF 诚实拆账**并输出预测命中率；已结案 `retro:*`/`gap:*` 不再虚占摩擦张力；涌现引擎剔除自动摘要/CI 噪音并按 14 天结晶去重 |
| **阈值怎么自适应？怎么防误杀正交记忆？** | 近 7 天反刍每条 **+4.0 脱敏抬高门槛**（封顶 `+12.0`）；零反刍且高收益结晶与已证实假设合计 ≥2 时下调 **`-3.0 / -6.0` 适度增敏**；冲突支持同键归档清孤儿与 `coexist:A:B` 正交无损解绑 |

```bash
agent-body body awaken status --json          # F(t)、三网态、θ_eff、诚实 ΔF 拆账、假设账本与连续内观线程
agent-body body awaken pulse --dry-run true   # 一次 0-Token 脉动 + 前向假设核验 + 内感受隐式闭环演练
agent-body body awaken drivers                # v3.0 外置驱动清单与恒定时间 SHA-256 验签状态
agent-body demo run scene-8                   # 第 8 幕：带标签水合 + coexist 解绑 + 可证伪假设签发与核验
```

- **多端一致**：CLI `body awaken *`（含 `--prediction`）· MCP `body_ops_state` 的 `awaken_{status,pulse,run,settle}` · REST `/api/v1/body/awaken/*` · WebUI 顶栏徽标与 `#view-body` 三网耦合 + 假设账本 + 内观线程 + 交互结算工作台 · Prometheus 5 项计数器 · Scorecard `#27`。
- **深入阅读**：[思想：那个声音是谁](docs/idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md) · [设计规约 v3.0](docs/design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md) · [最佳实践](docs/best_practices/10-consciousness-awakening-and-negentropy.md) · [第 07 讲交互演说](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/07-consciousness-awakening-and-negentropy.html)。
- **边界声明**：不宣称产生主观意识体验（Qualia），只复现 DMN-SN-CEN 三网耦合、变构稳态、连续内观与主动推断可证伪闭环的功能同构；门禁保证“无真实锚点与无自由能压降的念头进不了长期记忆”，不代替领域专家对业务真值的终审。

---

## 全景分层架构与脑体闭环

![Agent Body 全景分层架构](docs/markdown/svg/architecture.svg)

```mermaid
flowchart LR
    BRAIN["瞬态大脑 (Claude Code / Cursor / Codex / Antigravity / Hermes)"]
    subgraph BODY["Agent 本体 (agent-body · 单二进制具身底座)"]
        direction TB
        S["感官与知识网络<br/>(分级扫盘 / 多模态切片 / Omni-RRF / L1~L3 图谱)"]
        C["小脑与安全控制面<br/>(AOPCC / Central PDP / IFC / TrajectoryGuard / Bus)"]
        H["海马体与多体协同<br/>(Memory v2 / 跨脑胶囊 / WFG / VQueue / CAS / Mesh)"]
        E["免疫稳态与自进化<br/>(双域审计 / 18 Wait Events / Shadow A-B / 6D 反熵增)"]
    end
    HOST["物理宿主机 & 微观符号<br/>(/proc · inotify/FSEvents · Systemd · Cron · CodeGraph)"]

    BRAIN <-->|"47 MCP / Gateway / 34 CLI / Shim / Web :8765"| BODY
    BODY <-->|"零幻觉只读采集 & L0~L3 受控反射"| HOST
    E -.->|"租约校准 / 写穿重建 / 品质治理"| C
    E -.->|"幽灵剪枝 / 记忆归档 / 反馈闭环"| S
```

> **产品边界红线**：本项目专注于宿主机具身底座，**绝不**内置主战 LLM ReAct 规划循环，**不替代** LangGraph/CrewAI 编排框架、Docker/gVisor 沙箱、Vault 密钥库、通用 OLTP 数据库或企业级 SIEM（详见 [04-agent-body-philosophy.md](docs/idea_doc/04-agent-body-philosophy.md) 与 [product-boundaries-and-governance.md](docs/src_doc/product-boundaries-and-governance.md)）。对外叙事统一为「Agent 本体」，工程标识（`agent-body`、`body_*`、`~/.agent-body/`）100% 向后兼容。

---

## 赛道定位、竞品全景与核心优势（硬实力 × 软优势）

`agent-body` 所在的赛道不是「又一个对话记忆库」，而是目前开源生态最稀缺的 **「宿主机具身底座 & 数字员工控制面（Host-Resident Embodiment & Digital Employee Control Plane）」**。它位于模型/编排层（Claude / LangGraph）之下、强隔离沙箱/底座（E2B / Docker / Vault / OLTP）之上，与多数记忆中间件存在局部交集，但与网关、沙箱和编排框架天然互补。

![Agent 基础设施赛道定位与竞品四象限图](docs/markdown/svg/competitive-quadrant.svg)

| 对比维度 | **Agent Body (`v1.7.2`)** | 记忆/上下文引擎（Mem0 / Letta / Zep / Cognee / OpenViking） | MCP 网关平台（ToolHive / Docker MCP） | 语义护栏 / 云沙箱（NeMo Guardrails / E2B） | 原生助手记忆 / 本地 VFS（IDE 内置 / Beads / AgentFS） |
|---|---|---|---|---|---|
| **交付与依赖** | **Rust 单二进制 · 0 外部依赖**（SQLite FTS5 内嵌；可选 PG / DuckDB / SeekDB） | Python/TS/Go；通常需向量库、PG 或图库（Neo4j / FalkorDB） | Go；依赖容器运行时（Docker / K8s） | Python SDK 或云端 MicroVM 集群 | 贴身零配置或 SQLite VFS |
| **物理感官与并发** | **原生 `/proc` · 端口防撞 · WFG 死锁 · 零 eBPF 写穿屏障 · CAS 零脑裂** | 无（面向对话与文档认知层） | 无 | 无 | 弱（AgentFS 侧重文件审计） |
| **环外安全与治理** | **PDP `P99=28µs` · 对抗 `42/42 (0% ASR)` · CaMeL v2 · `Gateway P99<2ms` · `Shim 1µs`** | 无环外工具硬拦截 | 工具级 RBAC / 容器签名隔离（**互补**） | 对话语义防火墙 / MicroVM 强隔离（**互补**） | 无 |
| **企业落地闭环** | **幂等 / 载荷绑定审批 / Saga / HMAC 回执 / FDE 岗位包 / DEID & OKR** | Zep/Graphiti 双时态强，无审批/HR 体系 | 企业 OTel/RBAC 强，无审批/HR 体系 | 无 | 无 |
| **软优势：可扩展性** | **PG 级四层扩展**：零编译包 → 轨 B 沙盒 → **`13` 个 `contrib/` 插件** → `3` 款精简发行版 | 偏单仓 SDK / 固定管线，定制多需改主干 | 强于 K8s CRD 编排 | 规则/沙箱模板可扩展 | 扩展面较窄 |
| **软优势：中立与协议** | **Apache-2.0 · 商业中立独立裁判 · 6 态反虚胖度量（敢披露短板）** | 多为 Apache-2.0（OpenViking 为 **AGPL-3.0**） | Apache-2.0 / MIT | Apache-2.0 | 单端强绑定 / 开源协议各异 |

**除了硬实力，真正拉开 3–5 年代差的是软优势**：① **PG 级四层可扩展生态**（不改主干即可接入数据库、图谱、安全链与零编译行业岗位包，配套 [10 篇最佳实践与 37 张 SVG](docs/best_practices/README.md)）；② **商业中立与独立裁判位**（不卖 Token、不绑单一厂商）；③ **反虚胖诚实度量文化**（`FEATURE_CATALOG` 敢标 `Vaporware`，公开披露 `Track 1 +1.11%` 冷启动税）；④ **递弱代偿与极简可组合性**；⑤ **FDE × 企业 HR 组织语言落地力**（RFC 31/32）；⑥ **16 类一等公民零漂移工程纪律**；⑦ **Apache-2.0 无传染风险与默认离线隐私主权**。

> [阅读完整宏观定位与多维度竞品分析长文（含双象限图、12 维硬实力表与 7 大软优势深度拆解）→](docs/markdown/agent-body-landscape-and-advantages.md)

---

## 核心能力全景（按用户价值组织）

### 1. 活体治理与记忆质量（越用越准，越用越干净）

| 能力 | 解决什么问题 | 典型入口（CLI / MCP `body_state`） |
|---|---|---|
| **记忆血缘与品质治理（v1.3）** | 区分 `golden`/`healthy`/`cooling`/`low`，支持加权、软降权、衰减归档与显式 FTS5 重编译屏障 | `memory detail\|quality\|boost\|downweight\|govern\|recompile` |
| **错误记忆分级降级与熔断** | 错误召回可软降级或硬熔断，全通道零召回，随时 `restore` 平反 | `memory demote\|restore\|demoted` |
| **矛盾记忆原子权威覆盖** | Append-Only 不可变血缘 DAG；`keep_existing` 防成环、`replace_with_new` N→1 原子覆盖 | `memory conflicts\|override` |
| **多模态内容切片与手工收工录入** | 纯 Rust 提取 `.docx/.xlsx/.pptx`/PDF/字幕/PNG `tEXt` + 可选 Ollama L2；Assets/Segments/Nodes/Edges `merge` 录入与 `fencing_token` | `asset segments` · `fact manual` / **10 个 `fact_*` action** |
| **SKILL 冷库真按需唤醒** | 量化热目录常驻描述税；物理停泊 `~/.agent-body/skill_vault/`，支持 `inject` / TTL `stage` 与无损还原 | `skill audit\|vault-park\|wake\|unstage\|vault-restore` |
| **用户态三道同步写穿屏障** | 零 eBPF、零 root 特权：Hook 内联写穿 + Shell 写重定向追踪 + 读时 `stat` 兜底 | 自动生效（`hooks pre\|post`） |
| **4D 资产防重 · 环境回收 · 6D 反熵增** | 防止多 Agent 重复造轮子；会话资源账本 `dry-run` 预览与白名单回收（`reusable_env` 先写 `<workspace>/note/` 再停服）；六维元数据巡检自愈 | `skill collisions\|check-create` · `body session reclaim` · `feedback anti-entropy` |

### 2. 安全控制面与跨客户端总线（v1.3 M1/M3 + v1.4 RFC 24）

- **中央策略与防泄密**：中央 PDP（`src/body/pdp_engine.rs`，debug `P50=7µs / P99=28µs < 500µs` SLA）、双标签 IFC 污点保险库（`secret_ref` 零明文）、`TrajectoryGuard` 轨迹防环（联合 `P99=59.83µs`），对抗回归测试 **`42/42` 拦截（`0.00% ASR`）**；
- **供应链验真**：递归提示词注入/不可见 Unicode 扫描 + SHA-256 能力钉扎 **Fail-Closed** + `input_examples`（≤5）+ `ConformanceKit` 跨发行版验真；
- **脑体神经总线（RFC 24）**：统一 `SENSE`/`GUARD`/`COMMIT`/`GOVERN` 四原语与 `ReflexPipeline`，以声明式能力矩阵覆盖 6 家客户端（`antigravity`/`claude`/`cursor`/`codex`/`hermes`/`git`）；
- **MCP Gateway 聚合代理**：通过 `agent-body mcp --gateway [--gateway-profile minimal|full]` 纳管第三方 stdio MCP（配置于 `config.toml` `[gateway]` / `[[gateway.upstreams]]`，并通过 `[[gateway.secret_bindings]]` 以环境变量名零明文绑定 IFC `BoundarySecretVault`），串联钉扎 Fail-Closed、注入扫描、PDP/IFC、脱敏蒸馏、`TrajectoryGuard` 与双域审计（回环额外延迟 **`P99 < 2ms`**）；
- **Opt-In Shell Shim**：第 **34** 组顶层 CLI `agent-body shim {install,status,uninstall}` 提供单二进制 `argv[0]` 垫片（`git`/`docker`/`psql`/`cargo`/`curl`），零 DB 启停、零改写 shell rc、100% 无残留卸载，保守只读快路径实测 **`p50=1µs / p99=21µs`**。

### 3. 多 Agent 控制面与可观测性

- **双轨调度与零脑裂联邦**：目录/端口互斥租约、WFG 死锁消解、联邦节点状态、原子 CAS `task_claim`（`body task-claim|task-release|task-list`，双宿主 12 Agent **0 脑裂**、`200/200` 唯一 `ab-<8-hex>`）与 TTL CoW 状态分支（`body branches`）已接入默认运行时；双轨 `VQueue`（高压 **P99 抖动 `-8.87% < 15%` SLA**）与 Ed25519 联邦令牌校验当前作为内核 Rust SDK / 压测验证原语交付（供嵌入式编排器与演进接入）；
- **内生性能与全栈可观测**：18 种 `<100ns` 等待事件直方图、性能快照黄金基线差分、Prometheus `/metrics`、W3C `traceparent` / `X-Trace-Id` 与 `AGENT_BODY_LOG_FORMAT=json`；
- **双引擎自进化**：运行时由 `FreshnessReconciler` + [schema_reconcile.rs](src/storage/sqlite_provider/schema_reconcile.rs)（老库无损迁移）+ `ShadowAbEngine` `H1~H5` + **终局罗盘 v2 (`evolution_obs` / `v2_endgame`)**（B/C/A/R1 10 项护城河断言 + Layer 0 `G1~G3` 反指标护栏 + `FIX_DEBT`/`ACTIVATE`/`INVEST`/`SUNSET` 决策队列 + 6 项 Prometheus 指标）护航；工程态由 [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md) + `make citizen-impact` / `make citizen-audit` 驱动 16 类一等公民 O(1) 同步。

### 4. 三象限护城河视角

| 象限 | 核心判断 | `agent-body` 策略 |
|---|---|---|
| **象限 A · 厂商未来会解决** | 单客户端自动 Compact、惰性加载、云端锁定记忆、单仓库静态搜索 | **借势不内卷**（不盲目叠加冷前缀税，见 Track 1 `+1.11%`） |
| **象限 B · 商业激励冲突（护城河 #1）** | 跨厂商热切换与记忆主权、跨大脑防浪费账本、第三方记忆问责熔断、离线脱敏 | `SovereignLedger` / `skill_vault` / `SecretRedactor` |
| **象限 C · 单一 Agent 物理硬限（护城河 #2）** | 环外 Fail-Closed 门禁、跨进程互斥锁与端口防撞、超 Git 因果时间线与物理回收、Mesh 联邦 | `fencing_token` / `L0~L3` / PDP / `Watcher` |

---

## 实证指标与质量门禁（`v1.7.2` 基线）

| 维度 | 实测指标 | 校验入口 |
|---|---|---|
| **规模与纯度** | `27` 顶层模块 · `47` MCP（`core=10` 冻结 / `dev=21` / `ops=23` / `full=47`；`body_state` `7/78/105/105` actions 已拆分为 4 领域工具并保留 Thin Facade） / `34` CLI / Web `1:1:1` 对齐 · `66` 核心 SPI + `13` 窄 SPI / `33` SQLite 表（27 实表 + 6 FTS5 虚表）· 微内核 `3` crates + `13` `contrib/`（`4` workspace 活跃实装 + `9` 微内核 SPI 参考骨架） | `make evolution-check` / `make arch-check` |
| **测试与门禁** | **1848 项全工作区静态 `#[test]` 基线**（`72` 套 `tests/*.rs` 集成套件）· `0` `unwrap`/`expect` · 生产代码 **`0` `>1000L` 文件**（剥离 `#[cfg(test)]` 统计）· `18/18` `WaitEventId` | `make quality-gate && make test` |
| **控制面 SLA（v1.3 / v1.4）** | PDP `P99=28µs` · 对抗 **`42/42` (0% ASR)** · 稀疏 PPR `P95=2.408ms` · `VQueue` 抖动 **`-8.87%`** · Gateway **`P99 < 2ms`** · Shim 快路径 **`p50=1µs / p99=21µs`** | `cargo test --test m1_security_adversarial` 等 |
| **Bench `v4.1` & 视觉验真** | `W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4` + `PR-01~16` · Playwright WebUI **12 视图 / 16 工作台**与 18 份演说 HTML 零溢出/零重叠 | `make verify-webui` / `make verify-decks` |

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make quality-gate                 # 9 项确定性门禁 (含 evolution / citizen-audit / arch / panic / hygiene / strict / tooling)
RUST_TEST_THREADS=1 make test     # 全工作区 1848 项静态测试基线
make verify-webui                 # Playwright WebUI 12 视图 / 16 工作台 + 8 幕剧场 + 老库迁移 E2E
make verify-decks                 # Playwright 演说 HTML 视觉与快捷键全检
```

---

## 版本演进亮点（`v1.2 → v1.3 → v1.4 → v1.5 → v1.6`）

- **`v1.7.2` — 方案 C 硬稳态收敛版（R11 冻结）**：清理 `REQ-07` 诚实性缺陷（`awaken_drivers` `LIVE=1` 失败报错非 0 退出与真实 Token 上报、`consciousness_verify` 孤立 `mem:*` 关联验真与 `tokens=0` 量纲修复、PG/SeekDB 回归显式 `[SKIPPED]`、`aiops-probe` 移除硬编码令牌、`/deck` 404 动态数据目录），全仓对齐 `DC-01`~`DC-18` 与升级三大 SSOT 门禁脚本。详见 [docs/releases/v1.7.2.md](docs/releases/v1.7.2.md)。
- **`v1.7.0`（Wave 6–9）— 生产实证加固与单机收口版**：汇总 RFC 37–41（热路径反射总线与班次交接、OIDC/SSO + IM 双向审批 + 多节点 HA、FDE 5 阶段交付工作台与 `fde_plugin.v1`、CEO/HR/Self 三视角闭环、分布式 Issue 飞轮 v2）、Wave 7（13 项 G1/G2 止血）、Wave 8（G3/G4/G5 脱敏瘦身/冷备恢复/诚实 ROI/`47/47` MCP `annotations`）及 Wave 9 单机收口（朴素 `memory add` IP/实体冲突自动检出、高危未验证破坏性经验零 Token 风险标注、`/healthz` & `/readyz` SQLite 真探活 `503`、僵尸锁本机 PID 安全回收、全新 `init` 默认 Ed25519 签名、`links/mod.rs` 拆解 `990L→355L`、`shell_guard*.rs` 去重瘦身 `3497L→2991L`）。详见 [docs/releases/v1.7.0.md](docs/releases/v1.7.0.md)。
- **`v1.6.0`（RFC 30–36）— Wave 5、SeekDB/PG-TX 多租户加固、FDE 岗位包、数字员工运营与零 Token Issue 飞轮**：① 交付 **`contrib/mem_seekdb`**、PG-TX `FORCE RLS` 多租户加固与 **`docs/best_practices/` 01–09**；② 交付 **RFC 31 M1–M3 FDE 岗位包控制面**（`body role *`、WebUI Onboarding Studio / Gaps Flywheel、`--sanitize [--alias-map]` Fail-Closed 导出）与 **RFC 32–35 数字员工全栈**（DEID/OKR/KPI/360/影子实习租约及第 13 个周边扩展 **`contrib/workforce_hr_adapter`**）；③ 交付 **RFC 36 零 Token 硬摩擦采集与 GitHub Issue 飞轮**（`body issue-candidates` / `body issue-draft`、`ab-fp:<12hex>`、L0/L1/L2 Fail-Closed 隐私校验与 `skills/agent-body-issue-reporter/`）；④ 后续 **Wave 6 / RFC 37** 上线零 Token 热路径反射总线（`reflex_bus`）、A2A-Lite 名片与班次交接（`card`/`shift-dispatch`/`shift-complete`）、`SessionStart` 回执自动验签与 26 项特征记分卡 `EvolutionAction`，以及 **RFC 38** 企业连接器 v2.0（OIDC/SSO + 飞书/钉钉/Slack 双向 IM 审批网关 + 多节点 HA 主备选举）、**RFC 39** FDE 5 阶段交付工作台及 `fde_plugin.v1` 外置插件与 **RFC 40** 数字员工 CEO/HR/Self 三视角闭环（ROI 经济账 / HR 5 阶段人才漏斗与 SoD 安全 PIP / 零 Token 证据锚定自省与 `body_brief` 承诺履约，以及 **RFC 41** 分布式数字员工零 Token 自进化 Issue 飞轮 2.0，以及后续 **Wave 7** 可信底盘止血加固（13 项 G1/G2 修复）与 **Wave 8** 企业生产就绪版（G3 统一脱敏/存储瘦身/冷备恢复/插件隔离 + G4 诚实 CEO ROI/HR PIP/飞轮 v2 分母 + G5 MCP/REST/WebUI 契约与 `47/47` `annotations`），共 **72 套集成套件**）；⑤ 完成全栈审计 P0–P2 加固及 **macOS CI** FSEvents 规范化与导出目录符号链接祖先重叠校验修复。详见 [docs/releases/v1.6.0.md](docs/releases/v1.6.0.md)。
- **`v1.5.1` Wave 5（RFC 30）— 企业级执行治理与反虚胖止血**：在 **0 新表（`33`）/ 0 新顶层模块（`27`）/ 0 新 SPI（`66+13`）/ 0 新顶层 MCP（`47`，`core=10` / `7` actions / `3,589 B < 4 KiB` 冻结）/ 0 新顶层 CLI（`34`）** 约束下，完成：① Layer 0 止血校准（`aopcc_recovery`、`budget_guard`、`failure_taxonomy` 与 `work_receipt` 会话作用域、RFC 2104 `hmac_sha256`、`work_receipt_auto_on_close`）；② 新增 4 项 `FEATURE_CATALOG` 特征（`18 → 22`：`#19 temporal_policy_guard`、`#20 change_window_guard`、`#21 saga_lifecycle`、`#22 delegation_contract`）；③ RFC 28 领域工具扩充且每项紧凑 JSON `<= 4,014 B`（`body_handoff` `11a` / `2,844 B`、`body_governance` `dev=24a / ops=28a` / `3,612 B · 3,950 B`、`body_fact_write` `11a` / `3,929 B · 4,014 B`、`body_ops_state` `dev=22a / ops=39a` / `2,682 B · 3,853 B`）；④ 新增 8 个 `BodyCommands`（`approval-request`、`approval-pending`、`approval-decide`、`saga-list`、`saga-compensate`、`task-renew`、`task-delegate`、`change-window-status`）与 Web API（`GET /api/v1/body/{approvals/pending,sagas,change-window,delegations}`、`POST /api/v1/body/approvals/{request,decide}`）。详见 [30-digital-employee-wave5-enterprise-execution-spec.md](docs/design_doc/30-digital-employee-wave5-enterprise-execution-spec.md)。
- **`v1.5.1` 数字员工全栈审计加固补丁（Batch 1~3）**：① 安全与契约红线——`hooks bridge pre_tool` 对齐外发凭据拦截、`body_fact_write` 补齐 `label`/`name`/`description`/`fencing_token`（纯 Schema `<= 4,014 B` / wire `<= 4,035 B`）、`daemon` 全量 JSONL 日志、共享中文 Prompt Injection 规则、`body receipt --verify*` 篡改非零退出；② 检索/矛盾/污点/配置收敛——`fact` `"automation"` 路由收紧、CaMeL 持久化敏感路径覆盖 CI workflows / LaunchAgents / 客户端 hook 配置、`AGENT_BODY_HOME` 数据目录回退、`full` 档位 `body_state` 标记 `defer_loading: true`（`9 eager + 38 deferred`）、矛盾检测正向/复合禁止与反误报环境/主从角色护栏、离线 `--hybrid=false` Damerau 拼写容错、`pg_tx` SQLite 降级 `include_history`/`fact_key`/`L3_SQLITE_FALLBACK` 与 `links audit` 0 边诚实 `no_edges`；③ `evolution_manifest.py` 动态拦截过时工具数/Parity/档位计数并清零全仓文档漂移。详见 [docs/releases/v1.5.1.md](docs/releases/v1.5.1.md)。
- **`v1.5.0` RFC 28 Phase 2 — `body_state` 4 领域内聚拆分与兼容转发层**：将 `body_state` 的 81 个 action 按职责互斥拆分为 `body_handoff`（9a）、`body_governance`（22a）、`body_fact_write`（11a）与 `body_ops_state`（39a）4 个高内聚领域 MCP 工具（`dev=21` / `ops=23` / `full=47`，每领域紧凑 JSON 均 `<= 3,966 B`），冻结 `core` 档位（10 工具 / `3,589 B < 4 KiB`）；保留 `body_state` 非破坏 Thin Facade 并仅在标准 MCP `result._meta.deprecated` 注入迁移提示（不篡改 `content[0].text`），PDP 与 `parity_api` 47/47 完全对齐。详见 [docs/releases/v1.5.0.md](docs/releases/v1.5.0.md) 与 [28-body-state-schema-slimming-rfc.md](docs/design_doc/28-body-state-schema-slimming-rfc.md)。
- **`v1.4.3` RFC 27 — 现实与行动代数及零编译四槽位基因包（`Reality FDW × R0~R3 Agent-ACID`）**：支持 `agent-body skill gene-install` 一键安装/校验领域基因包；在 **0 新建表（`33`）/ 0 新核心 SPI（`66`）/ 0 新顶层 MCP 工具（`43`）/ 0 新 CLI 组（`34`）/ 0 新外部依赖** 约束下，汲取 PostgreSQL 事务收敛脊柱与 DuckDB 原位联邦思想，推出无需 Rust 编译的声明式四槽位基因包契约（`gene_pack.toml`）：① **`Reality FDW`** 将任意上游 MCP JSON 输出经脱敏投影为 `World Graph` 因果节点与边并自动缝合宿主资产；② **`R0~R3` 四级现实事务引擎** 强制 `R1` 同会话预演存证（如 `EXPLAIN`）、`R2` 确定性逆命令 Saga 补偿计划落盘与 `R3` 会话污点熔断 + `canonical_payload_sha256` 载荷绑定审批；③ **`OutcomeVerifier` + `WorkOrderReceipt`** 校验执行结果并锚定防篡改回执；④ **扩展达尔文 6 态记分卡**（`skill gene-{validate,scorecard,crystallize}`）拒绝无实证 `Vaporware` 结晶传播，随仓附带 `examples/gene_packs/pg-dba/` 标杆包。详见 [27-reality-action-algebra-and-gene-packs-spec.md](docs/design_doc/27-reality-action-algebra-and-gene-packs-spec.md)。
- **`v1.4.3` Wave 4 — 企业级工作流与反虚胖校准（RFC 26）**：在 **0 新建表（`33`）/ 0 新核心 SPI（`66`）/ 0 新顶层 MCP 工具（`43`）/ 0 新 CLI 组（`34`）/ `core` 档位冻结（`10` 工具 / `7` action）** 约束下，先校准 Wave 3 记分卡发射-评估词表与分母（剔除 `undo_checkpoint` `dry_run`、拆分 `read_ledger` 真实省流截断 vs 零节省导览、校准 `handoff_verify`/`preflight_edit`/`session_taint`/`budget_guard` 并补齐 4 路缺失遥测；`read_ledger_cross` 放行新会话显式有界切片 `<=400L`），再补齐 4 项企业级数字员工原语——**`idempotency_guard`**（写操作幂等去重）、**`approval_binding`**（`payload_sha256` / `ticket_ref` / `bound_agent` / `risk_summary` 载荷绑定审批）、**`work_receipt`**（SHA-256 链式防篡改工单回执，零明文落盘）与 **`failure_taxonomy`**（零 Token 确定性故障分类，暴露 `failure_taxonomy_summary`）；`FEATURE_CATALOG` 扩展至 **18 项**（`CC-9` 增加非测试 `src/` 遥测发射点校验），`body_state` `DEV=60` / `ALL=81`（新增 `work_receipt_{generate,verify,list}`、`idempotency_list`），新增 `body receipt` / `body idempotency-list` 与只读 `GET /api/v1/body/{receipts,idempotency}`。详见 [26-digital-employee-wave4-enterprise-workflow-spec.md](docs/design_doc/26-digital-employee-wave4-enterprise-workflow-spec.md)。
- **`v1.4.3` Wave 3 — 反纸上谈兵与数字员工护栏（RFC 25）**：在 **0 新建表（`33`）/ 0 新核心 SPI（`66`）/ 0 新顶层 MCP 工具（`43`）/ `core` 档位冻结（`10` 工具 / `7` action）** 约束下落地 Rule #16（可观测先行）与 14 项 `FEATURE_CATALOG` 特征记分卡（6 态确定性裁决 + 最近 5 次 `v2_endgame` 快照慢漂移检测）；上线会话污点 v2、循环熔断器（`[agent-body 循环熔断]`）、验证门禁（`[agent-body 验证门禁]`，默认 `warn`）、预算护栏（`[agent-body 预算护栏]`），并扩展多端对等入口与 Prometheus 指标 `agent_body_feature_verdict_count{verdict}` / `agent_body_evolution_slow_drift_alerts`。详见 [25-digital-employee-wave3-anti-vaporware-spec.md](docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md)。
- **`v1.4.0` — 脑体神经总线（RFC 24）**：在不新增外部依赖的前提下收敛 `SENSE`/`GUARD`/`COMMIT`/`GOVERN` 四原语与 6 客户端能力矩阵；上线 `agent-body mcp --gateway`（SHA-256 钉扎 Fail-Closed、注入扫描、PDP/IFC、蒸馏审计，`P99 < 2ms`）与第 34 组 CLI `agent-body shim`（opt-in 零残留薄垫片，`p50=1µs / p99=21µs`）及 `SovereignLedger` 三档诚实分级。详见 [docs/releases/v1.4.0.md](docs/releases/v1.4.0.md)。
- **`v1.3.0` — M0–M4 终局闭环与记忆品质治理**：落地中央 PDP/IFC/`TrajectoryGuard`（42/42 对抗拦截）、`MemoryRecord v2` 血缘品质治理与 `memory recompile`、供应链 SHA-256 钉扎与 `ConformanceKit`、双轨 `VQueue` / 原子 CAS `task_claim` / Ed25519 联邦 / TTL CoW 分支，以及 `ColdExportReport` 离线快照。详见 [docs/releases/v1.3.0.md](docs/releases/v1.3.0.md) 与 [roadmap-endgame-m0-m4.md](docs/src_doc/roadmap-endgame-m0-m4.md)。
- **`v1.2.x` & 历史里程碑**：完成活体治理九大能力、PG 事务级海马体（`contrib/mem_pg_tx/`，100 万事件流实测 `search_tx P99 = 4.42 ms`）、Phase 99/100 信任收敛与规范审计事件流（`canonical-first` 可重建投影）。完整历史脉络见 [docs/releases/README.md](docs/releases/README.md) 与 [docs/src_doc/progress.md](docs/src_doc/progress.md)。

---

## 微内核扩展与冻结参考发行版（Maintenance-Only）

主航道始终是面向 AI 研发宿主机的旗舰版 `agent-body` 及 4 套活跃扩展（`contrib/mem_pg_tx`、`contrib/mem_seekdb`、`contrib/graph_relate`、`contrib/workforce_hr_adapter`）。同时，仓内保留了遵循 PostgreSQL `contrib/` 隔离哲学的纯微内核（`kernel/`）与其余 9 套行业扩展、以及 3 款 **架构减法冻结参考发行版（Maintenance-Only Reference）**（冻结边界见 [adr-contrib-distributions-freeze.md](docs/design_doc/adr-contrib-distributions-freeze.md) 与 [20-plugin-microkernel-architecture-spec.md](docs/design_doc/20-plugin-microkernel-architecture-spec.md)）：

| 发行版 | 定位状态 | 运行依赖 / 体积参考 | 说明与构建方式 |
|---|---|---|---|
| **`agent-body`** | 🟢 **主航道（推荐）** | SQLite + DuckDB (`libstdc++6`) + Web UI | 个人/团队研发全功能单二进制（`make build && make install`） |
| **`agent-body-probe`** | ⚪ 冻结参考（Maintenance-Only） | 纯 Rust 零 C++ (`~6.7 MB`) | 政务云 AIOps 只读探针参考实现（`--manifest-path distributions/aiops-probe/Cargo.toml`） |
| **`agent-body-dba`** | ⚪ 冻结参考（Maintenance-Only） | 纯 Rust 零 C++ (`~6.4 MB`) | DBA 诊断哨兵参考实现（`--manifest-path distributions/dba-sentinel/Cargo.toml`） |
| **`agent-body-kernel-minimal`** | ⚪ 冻结参考（Maintenance-Only） | 纯 Rust `0` `contrib` (`~3.9 MB`) | 纯微内核防腐验证基座（`--manifest-path distributions/kernel-minimal/Cargo.toml`） |

> 独立扩展与冻结发行版校验入口：`make check-extensions`（切勿在根 workspace 直接传 `-p agent-body-probe`）。

---

## 文档全景导航

### 1. 思想起源与角色视角指南

| 类别 | 推荐入口 | 核心价值 |
|---|---|---|
| **思想哲学 (`docs/idea_doc/`)** | [00-comparative-advantage-origin.md](docs/idea_doc/00-comparative-advantage-origin.md) · [03-modular-body-architecture.md](docs/idea_doc/03-modular-body-architecture.md) · [04-agent-body-philosophy.md](docs/idea_doc/04-agent-body-philosophy.md) · [06-consciousness-awakening-and-negentropy-philosophy.md](docs/idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md) | 比较优势缘起 → 三位一体内核 → 「脑体分离 · Agent 本体」第一性原理 → 意识觉醒与自动逆熵 |
| **角色指南 (`docs/arch/`)** | [01-for-architects.md](docs/arch/01-for-architects.md)（架构师） · [02-for-developers.md](docs/arch/02-for-developers.md)（开发者） · [03-for-users.md](docs/arch/03-for-users.md)（用户与 Agent） | 存储 SPI/锁算法/NFR、27 模块与扩展 How-To、日常场景与作业六部曲 |
| **演进与交付 (`docs/src_doc/`)** | [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md) · [roadmap-endgame-m0-m4.md](docs/src_doc/roadmap-endgame-m0-m4.md) · [development.md](docs/src_doc/development.md) · [progress.md](docs/src_doc/progress.md) · [product-boundaries-and-governance.md](docs/src_doc/product-boundaries-and-governance.md) | 零重扫活地图、活跃路线图、测试矩阵、进度总账与治理边界 |

### 2. 官方使用手册（[`docs/manual/`](docs/manual/README.md) · 10 卷）

- [01-getting-started.md](docs/manual/01-getting-started.md) 快速上手与部署 · [02-core-concepts.md](docs/manual/02-core-concepts.md) 核心理念与分级扫描 · [03-cli-reference.md](docs/manual/03-cli-reference.md) 全量 34 组 CLI 字典 · [04-mcp-integration.md](docs/manual/04-mcp-integration.md) 47 原生 MCP 与 Gateway · [05-daemon-and-watcher.md](docs/manual/05-daemon-and-watcher.md) 常驻守护与监听
- [06-advanced-features.md](docs/manual/06-advanced-features.md) 进阶治理与防撞 · [07-troubleshooting.md](docs/manual/07-troubleshooting.md) 排障 FAQ · [08-web-dashboard.md](docs/manual/08-web-dashboard.md) Web UI 12 视图/16 工作台 · [09-hooks-integration.md](docs/manual/09-hooks-integration.md) Hook 驱动引擎 · [10-benchmark-and-roi.md](docs/manual/10-benchmark-and-roi.md) Bench v4.1 与效能账本

### 3. 核心架构与技术规格说明书（[`docs/design_doc/`](docs/design_doc/)）

| 领域 | 规格文档 |
|---|---|
| **基础架构与接口** | [03-feature-spec.md](docs/design_doc/03-feature-spec.md) · [05-architecture.md](docs/design_doc/05-architecture.md) · [06-api-spec.md](docs/design_doc/06-api-spec.md) · [07-data-model.md](docs/design_doc/07-data-model.md) · [09-modular-roadmap.md](docs/design_doc/09-modular-roadmap.md) |
| **安全、并发与图谱联邦** | [11-security-spec.md](docs/design_doc/11-security-spec.md) · [14-graph-intelligence-and-mesh-protocol-spec.md](docs/design_doc/14-graph-intelligence-and-mesh-protocol-spec.md) · [15-adaptive-optimistic-pessimistic-concurrency-spec.md](docs/design_doc/15-adaptive-optimistic-pessimistic-concurrency-spec.md) · [19-knowledge-network-and-graph-recall-spec.md](docs/design_doc/19-knowledge-network-and-graph-recall-spec.md) |
| **本体稳态、审计与自进化** | [13-freshness-and-self-evolution-spec.md](docs/design_doc/13-freshness-and-self-evolution-spec.md) · [16-dual-domain-audit-and-self-evolution-spec.md](docs/design_doc/16-dual-domain-audit-and-self-evolution-spec.md) · [17-agent-embodiment-and-continuity-spec.md](docs/design_doc/17-agent-embodiment-and-continuity-spec.md) · [18-wait-events-and-awr-perf-diagnostics-spec.md](docs/design_doc/18-wait-events-and-awr-perf-diagnostics-spec.md) · [42-consciousness-awakening-and-autonomous-negentropy-spec.md](docs/design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md) |
| **评测、微内核、可观测与总线** | [10-benchmark-spec.md](docs/design_doc/10-benchmark-spec.md) · [12-competitor-benchmark-spec.md](docs/design_doc/12-competitor-benchmark-spec.md) · [20-plugin-microkernel-architecture-spec.md](docs/design_doc/20-plugin-microkernel-architecture-spec.md) · [21-observability-and-telemetry-spec.md](docs/design_doc/21-observability-and-telemetry-spec.md) · [22-pg-tx-memory-spi-a-to-b-spec.md](docs/design_doc/22-pg-tx-memory-spi-a-to-b-spec.md) · [23-superset-search-and-db-fuzzy-spec.md](docs/design_doc/23-superset-search-and-db-fuzzy-spec.md) · [24-brain-body-bus-and-connectors-spec.md](docs/design_doc/24-brain-body-bus-and-connectors-spec.md) · [25-digital-employee-wave3-anti-vaporware-spec.md](docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md) · [26-digital-employee-wave4-enterprise-workflow-spec.md](docs/design_doc/26-digital-employee-wave4-enterprise-workflow-spec.md) · [27-reality-action-algebra-and-gene-packs-spec.md](docs/design_doc/27-reality-action-algebra-and-gene-packs-spec.md) · [28-body-state-schema-slimming-rfc.md](docs/design_doc/28-body-state-schema-slimming-rfc.md) · [29-sessions-envelope-unification.md](docs/design_doc/29-sessions-envelope-unification.md) · [30-digital-employee-wave5-enterprise-execution-spec.md](docs/design_doc/30-digital-employee-wave5-enterprise-execution-spec.md) · [31-fde-role-pack-and-onboarding-control-plane-spec.md](docs/design_doc/31-fde-role-pack-and-onboarding-control-plane-spec.md) · [32-digital-employee-identity-and-performance-ops-spec.md](docs/design_doc/32-digital-employee-identity-and-performance-ops-spec.md) · [33-fde-hr-probation-rubric-and-autonomy-lease-spec.md](docs/design_doc/33-fde-hr-probation-rubric-and-autonomy-lease-spec.md) · [34-goal-outcome-performance-review-spec.md](docs/design_doc/34-goal-outcome-performance-review-spec.md) · [35-core-contract-and-contrib-enterprise-adapters-spec.md](docs/design_doc/35-core-contract-and-contrib-enterprise-adapters-spec.md) · [36-zero-token-telemetry-and-issue-flywheel-spec.md](docs/design_doc/36-zero-token-telemetry-and-issue-flywheel-spec.md) · [37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md](docs/design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md) · [38-enterprise-connectors-v2-ha-oidc-im-spec.md](docs/design_doc/38-enterprise-connectors-v2-ha-oidc-im-spec.md) · [39-fde-delivery-workbench-and-plugin-spi-spec.md](docs/design_doc/39-fde-delivery-workbench-and-plugin-spi-spec.md) · [40-digital-employee-ceo-hr-self-retro-spec.md](docs/design_doc/40-digital-employee-ceo-hr-self-retro-spec.md) · [41-distributed-digital-employee-issue-flywheel-v2-spec.md](docs/design_doc/41-distributed-digital-employee-issue-flywheel-v2-spec.md) |

---

## 项目结构

- `src/` : 旗舰版 Rust 核心源码（27 个顶层模块，全量 `<1000L` 模块化）
- `kernel/` : 纯机制微内核底座（3 crates：`body-sdk` / `body-protocol` / `body-kernel`，0 业务词污染）
- `contrib/` : 独立周边扩展插件目录（13 个标准五件套模块：workspace 活跃实装插件 `graph_relate` / `mem_pg_tx` / `mem_seekdb` / `workforce_hr_adapter`，其余 9 个参考骨架扩展（`contrib/*`） 为微内核 SPI 参考骨架，经 `make check-extensions` 独立编译校验）
- `distributions/` : 零 C++/DuckDB 内存参考发行版组装入口（`kernel-minimal` / `aiops-probe` / `dba-sentinel`，经 `make check-extensions` 独立编译校验）
- `tests/` : 72 个 Rust 集成 + 3 个 Python 工具自动化测试套件（含契约、MCP Gateway、Shell Shim、PG 18 并发与睡眠整理压测、SeekDB 双时态混合检索与降级回归、老库迁移回归、47 工具 MCP 与 Web 全栈 E2E、Wave 3/4/5/6 数字员工与企业级执行治理回归、RFC 27 零编译基因包与现实代数集成验证、RFC 31 M1/M2/M3 FDE 岗位包控制面、交付台压测、盲区飞轮与去敏导出回归、RFC 32 M1/M2/M3 数字员工 DEID 身份、OKR/KPI/日报周报、WebUI Workforce、舰队总览、跨脑 A/B、HITL 提案、定时巡检、RFC 33 M1/M2 影子实习与自治租约、RFC 34 目标导向 OKR 信心指数/月度复盘/360 考评校准、RFC 35 `contrib/workforce_hr_adapter` 校准模板/Track-B FDW/飞书钉钉 HMAC 签名卡片及 `FEATURE_CATALOG` #24 回归、RFC 36 零 Token 硬摩擦采集与 GitHub Issue 飞轮隐私 fail-closed 回归、RFC 37 Wave 6 热路径反射总线、A2A-Lite 名片/班次交接、回执自动验签与 26 项 `EvolutionAction` 记分卡回归、真实二进制 `approval-decide` SoD / `budget_guard` / `token_guard` 黑盒 CLI E2E，以及 RFC 38 企业连接器 v2.0 `oidc_sso_auth_e2e` / `im_approval_gateway_e2e` / `cluster_ha_failover_e2e` 与 RFC 39 FDE 5 阶段交付工作台及 `fde_plugin.v1` 插件 `fde_delivery_workbench_e2e`、RFC 40 数字员工 CEO/HR/Self 三视角闭环 `digital_employee_ceo_hr_self_e2e`、RFC 41 全栈 Issue 自进化飞轮 v2 `issue_flywheel_v2_e2e` 及 Wave 7 可信底盘止血加固 `wave7_shell_and_taint_hardening` / `wave7_governance_and_auth_hardening` / `wave7_runtime_resilience_hardening` 及 Wave 8 企业生产就绪版 `wave8_privacy_storage_and_plugin` / `wave8_economics_hr_and_flywheel` / `wave8_contracts_mcp_rest_and_ux` 集成回归）
- `examples/gene_packs/` : 零编译四槽位领域基因包示例（含 `pg-dba` 标杆包与 3 条命令上手指南）
- `scripts/` : 工程门禁与自动化工具集（`evolution_manifest.py`、`citizen_sync.py`、`code_hygiene.py`、`arch_boundary_check.py`、Playwright `verify_webui_e2e.py` / `verify_presentations.py`、演说生成器与向量回填）
- `skills/` : 项目内置 AI Agent 技能包（`agent-body-developer` / `agent-body-doc-writer` / `agent-body-guide` / `agent-body-citizen-align` / `agent-body-retrospective` / `agent-body-evolution-radar` / `fde-onboarder` / `agent-body-issue-reporter`）
- `presentation/` : 单文件零依赖浅色工程蓝图 HTML 演讲体系（`index.html` + 路演版 + 深度技术版 + `01~07` 七讲专题，第 07 讲为 RFC 42 意识觉醒）
- `docs/` : 统一文档中心（详见 [docs/README.md](docs/README.md)）
  - `docs/arch/` : 面向架构师、开发者、用户的三视角全景指南
  - `docs/best_practices/` : 10 篇全栈扩展功能实战最佳实践与 37 张 SVG 图解（[目录总览](docs/best_practices/README.md)：覆盖 [SeekDB](docs/best_practices/01-database-extension-seekdb.md)、[PG 18 `FORCE RLS`](docs/best_practices/02-pg-tx-multi-tenant-isolation.md)、[Relate 图谱](docs/best_practices/03-graph-knowledge-network-extension.md)、[轨 B FDW 沙盒](docs/best_practices/04-out-of-process-fdw-sandbox-extension.md)、[零信任 Hook 链](docs/best_practices/05-security-compliance-hook-chain-extension.md)、[IndexAM 与 RRF](docs/best_practices/06-index-am-and-rrf-retrieval-extension.md)、[探针/可观测/精简发行版](docs/best_practices/07-infra-probes-observability-and-custom-distro.md)、[零编译基因包与 FDE 岗位包](docs/best_practices/08-zero-compile-gene-and-role-packs-extension.md)、[Core 契约 × 企业 HR/OKR/IM 适配器](docs/best_practices/09-core-contract-and-workforce-hr-contrib-adapter.md)、[意识觉醒与自动逆熵](docs/best_practices/10-consciousness-awakening-and-negentropy.md)）
  - `docs/design_doc/` : 42 份闭环架构设计与技术规格说明书
  - `docs/idea_doc/` : 比较优势起源与脑体分离哲学沉淀
  - `docs/manual/` : 10 卷官方使用手册（`01~10` + `README.md` 索引）
  - `docs/markdown/` : 对外技术长文与矢量 SVG 图表（含 [赛道定位与竞品全景](docs/markdown/agent-body-landscape-and-advantages.md) · [脑体分离长文](docs/markdown/why-agent-needs-agent-body.md) · `docs/markdown/svg/`）
  - `docs/releases/` : 版本发版说明（`v0.1.0` ~ `v1.7.2`）
  - `docs/retrospective/` : 每次项目复盘的结论、证据、GAP、决策与 Roadmap 档案
  - `docs/src_doc/` : 开发指南、边界治理、活跃演进路线图、进度总表与历史归档 (`archive/`)
- `paper/` : 面向国际顶会（OSDI / SIGMOD / SIGIR / ICSE / USENIX Security）的 `1+4` 系统论文矩阵与确定性矢量图表库（详见 [paper/README.md](paper/README.md)）
- 根目录核心文件：
  - `README.md` : 项目总览、场景化价值、3 分钟上手、实证双口径、项目结构与核心设计不变量
  - `INSTALL.md` : 生产安装部署手册（多发行版系统依赖矩阵、Docker 容器化、Systemd/LaunchAgent 托管与故障排查）
  - `EVOLUTION_GUIDE.md` : 零重扫项目演进活地图（机器校验架构锚点、双引擎自进化架构、变更触点矩阵与 27 模块坐标表）
  - `ISSUE.md` : 未来演进路线与待探讨议题（Roadmap & Open Issues）总账
  - `user_feedback.md` : 主理人与 Agent 现网使用体验、痛点与自进化探针上报总账（与 `body_feedback` 双向同步）
  - `Cargo.toml` : Rust Workspace 元数据、生产依赖清单与 Release 编译优化配置
  - `Cargo.lock` : Rust 依赖树精确版本锁定文件，保障跨环境确定性可复现构建
  - `build.rs` : Rust 编译期构建脚本，负责注入 Git Commit Hash、构建时间与目标平台信息至 `--version`
  - `Makefile` : 一键构建、9 项质量门禁（`quality-gate`）、`citizen-impact`、1848 项静态测试基线、WebUI 与演说 Playwright 验真、热重启与开源镜像同步入口
  - `Dockerfile` : 多阶段轻量容器镜像构建文件（含旗舰镜像与零 `libstdc++6` 的 `--target probe` 极简探针镜像）
  - `docker-compose.yml` : 本地及生产容器化一键编排配置
  - `config.example.toml` : `~/.agent-body/config.toml` 配置模板（存储后端、三态模式、Gateway 上游钉扎、扫描策略、安全鉴权、Web/Mesh 与 Ollama 配置）
  - `.gitignore` : Git 版本控制忽略清单
  - `.dockerignore` : Docker 构建上下文排除清单
  - `LICENSE` : Apache License 2.0 开源许可协议全文
  - `CONTRIBUTING.md` : 开源贡献指南（架构红线、本地开发环境、PR 提交流程与必过门禁）
  - `SECURITY.md` : 安全漏洞私密披露流程、受支持版本矩阵与签名发版校验说明
  - `CODE_OF_CONDUCT.md` : 开源社区行为准则（基于 Contributor Covenant v2.1）

---

## 核心设计原则（核心不变量摘要）

1. **脑体分离与递弱代偿边界**：LLM/客户端是瞬态大脑，Agent Body 是宿主机具身底座；不内置主战 ReAct 循环、模型训练或 GB 级权重堆表，不替代编排框架、容器沙箱、密钥库、通用 OLTP 或 SIEM。
2. **诚实度量与三档执行力分级**：严格区分真实端到端 A/B 与单操作微基准；严格区分 `os_pretool_hook`、`enforced_via_shim` 与 `soft_rules_only`，绝不虚报控制力。
3. **用户态零特权实时保鲜**：通过 Hook 内联写穿 + Shell 重定向追踪 + 读时 `stat` 兜底配合 OS 文件监听实现无 eBPF 写穿失效；`L1_EXPLICIT`/`L2_STRUCTURAL`/`L3_SEMANTIC` 证据分层，严禁语义近邻伪装物理硬依赖。
4. **四级自治与双域因果审计**：`L0_OBSERVE` / `L1_AUTONOMIC` / `L2_SUPERVISED` / `L3_FORBIDDEN`；`IN_AGENT` 与 `OUT_OF_AGENT` 双域全量脱敏落盘，canonical-first 写入 `kernel_event_log` 并支持投影重建。
5. **零 Panic 与生产代码 `<=1000L` 模块化**：生产代码禁用 `.unwrap()`/`.expect()`，剥离 `#[cfg(test)]` 后生产 `.rs` 严格 `<=1000` 行（`0` 个超限文件），关键门禁（`evolution-check`、`citizen-audit`、`arch-check`、`lint-panic`、`lint-hygiene`、`lint-strict`、`verify-tooling` 等 9 项）与 Playwright 视觉回归守护零漂移。
6. **Decks-as-Code 与 16 类一等公民平权**：所有演说 HTML 由 `scripts/` 确定性 Python 引擎生成，严禁手工修补；任何演进变更通过 `make citizen-impact` 定向传导至代码、测试、手册、发版说明与演说文稿。

---

## 开源协议

本项目采用 [Apache-2.0](LICENSE) 开源许可证。
