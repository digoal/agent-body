# Agent Body 主动出击工具包（`R9-2` 外推实战资产）

> **目的**：停止“把公告挂在 GitHub 上被动等反馈”，围绕 **`2027-01-08` 门控（`>= 3` 位独立外部开发者完成 `>= 5` 天真实留存回执）**，直接提供可复制、可开播、可私聊、可投递的五件套触达物料（推荐直接体验已统一对齐预编译包与 `main` 的 **`v1.4.2`**，包含 RFC 24 脑体神经总线、MCP Gateway 与 `[[gateway.secret_bindings]]`、Opt-In Shell Shim、SQLite `fact_key` 写穿 superseded、混合检索 2-Hop 稀疏 PPR 与 `Stop` 接力胶囊口语/状态问询过滤，详见 [`v1.4.2.md`](../releases/v1.4.2.md)）。  
> **事实红线**：本文 68 组 A/B 基线数据严格取自仓内可复现归档 [`v1.2.0-ga-summary.md`](v1.2.0-ga-summary.md)、[`track3-uncached-gap-analysis.md`](track3-uncached-gap-analysis.md) 与 [`v1.2.2.md`](../releases/v1.2.2.md)，`v1.2.4`–`v1.2.6` 冷启动合并、工作区隔离、可逆卸载与自动接力能力分别以 [`v1.2.4.md`](../releases/v1.2.4.md) 与 [`v1.2.6.md`](../releases/v1.2.6.md) 实测为准，绝不虚构外部案例或夸大 `uncached` 指标。

---

## 一、公众号 / 掘金 / V2EX 实证长文成稿

### 我给 Claude Code 装了个 Rust“物理身体”：68 组真实 A/B 实测，哪些场景真省 47% Token、哪些场景完全白搭？

用 Claude Code、Cursor、Codex 连续写过两周以上代码的人，大概率都踩过同几个坑。

昨天跟 Claude Code 聊了半天理清的架构边界和踩坑结论，今天新开一个会话或者切到 Cursor，它全忘了，又从零 `grep` 一遍；两个终端的 Agent 并发干活，同时改一个目录互相覆盖，或者其中一个起测试服务直接 `bind` 撞崩已经占用的端口；往上下文里塞了一堆“记忆”和工具 Schema，刚启动光系统提示词就烧掉几万 Token，最后因为召回错乱反而变蠢。

这几个月我一直在琢磨这件事。后来我想明白：**大模型本身只是瞬态大脑，换一个会话或换一个客户端就失忆；Agent 在宿主机上真正缺的，是一个常驻本机的物理身体**。

于是我用 Rust 写了一个单二进制工具，叫 **Agent Body（Agent 本体）**：[github.com/digoal/agent-body](https://github.com/digoal/agent-body)。不内置重型 LLM 编排循环，只把宿主机上最确定性的几样东西收进本机 SQLite + FTS5：隔夜跨客户端交接用的接力胶囊（`<= 300 tokens`）、写前目录与资源互斥锁（带单调递增 `fencing_token`）、端口与进程只读感知，以及带证据版本链和因果回执的长期记忆。

代码写完容易，吹“提效十倍”更容易，但我不吃那套。我们在 `v1.2.0` GA 归档中跑了 **68 次对照 A/B 实测**（单客户端 `agy` CLI；Track 3 双模型 `n=48` + Track 1 单模型 `n=20`；脚本和原始规则全部开源在 [`docs/eval/`](README.md)），今天把真话摊在桌面上讲——**哪些场景真有效，哪些场景完全白搭**。

先说白搭的：**如果你装它是为了“单次一次性问答”省 Token，别装，直接劝退**。

我们在 10 题冷启动对比（`Track 1`，`paired_runs=20`）里测得很清楚：接上本地工具后，`uncached` Token 中位反而多了 **`+1.11%`**（`36,408.5 -> 36,813.5`），含缓存总量多了 **`+5.92%`**。原因很符合第一性原理——一次性杂题根本没有跨会话复用的红利，工具调用本身还要交一笔“冷启动查询税”。甚至我还专门写了一个 `core` 档，把原本 43 个全量工具砍成 10 个核心工具、Schema 压到 `~3.6 KB`（当前实测 `inputSchema` 净 Schema `2,828 B` / `tools_schema` `3,589 B` / MCP `tools/list` 实测 `tools` 数组 `3,589 B`、`result` `3,599 B`、完整响应 `3,633 B`），在 `v1.2.2` 期间狠心删掉了 `12,248` 行过度设计的遗留代码，并在 `v1.2.4`–`v1.2.6` 中连续补齐了非破坏性 `init --out-dir .` 规则合并、`Stop` 自动跨会话接力胶囊、工作区胶囊隔离、同会话子代理防撞与可逆 `uninstall`，把冷启动误伤和上手心智负担压到最低。

那它到底什么时候值回票价？答案只有一类：**跨天、多轮交接、在同一个工程仓库里连续啃硬骨头（`Track 3`）**。

在 4 组跨会话接力任务、Claude 与 Gemini 双模型各跑 3 轮的 `48` 次配对实验里，对照结果一下拉开了：
- 含缓存总 Token（`cache_inclusive`）中位数从 **`131,563` 降到 `69,364.5`**，降幅 **`-47.28%`**（总量从 `320 万` 压到 `196 万`）；
- 中位交互轮次从 **`6.0` 轮降到 `4.0` 轮**（**`-33.33%`**），任务延迟中位数从 `30.5s` 降到 `23.7s`（`-22.44%`）；
- 24 组实验臂成功率 **`24/24`**，不同项目作用域之间的跨库误召回泄漏是 **`0`**。

但即使在这个优势场景里，我也得主动把短板亮出来：如果我们只看“未缓存的新增 Token（`uncached`）”这一条硬口径，目前分模型中位降幅是 **Claude `-27.36%`、Gemini `-26.36%`（pooled `-19.29%`）**，还没稳定击穿我给自己定的 `-30%` 红线。源码级排查发现，问题出在接力胶囊虽然只有 `<= 300 tokens`，但如果 Agent 首轮同时调用了 `1500` 预算的全量简报和 `1200` 预算的记忆搜索，工具返回文本瞬间膨胀，把省下来的两轮对话红利又吃回了一部分。这部分剖析我原封不动挂在了 [`track3-uncached-gap-analysis.md`](track3-uncached-gap-analysis.md)，不调参数刷榜，留给真实外测一起验证。

如果你每天都在用 **Claude Code / Cursor / Codex / Antigravity** 跨天维护真实项目，想亲自试试 30 秒能不能装上、到底好不好用，直接一条命令就行（Linux / macOS `x86_64` 与 `arm64`，自动校验 SHA-256；默认只写 `~/.agent-body/`，零宿主机破坏，不改动项目 Git 工作区）：

```bash
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --profile core --client claude
export PATH="$HOME/.local/bin:$PATH"   # 若提示 agent-body: command not found，请先执行并写入 ~/.bashrc / ~/.zshrc
# 注：以上命令仅安装二进制并初始化全局 ~/.agent-body/；
# 若需在当前仓库启用项目级 Stop 自动接力胶囊与 Hook，请再进入仓库执行：
# agent-body init --profile core --client claude --out-dir .
```

所有状态默认落在 `~/.agent-body/`，可随时运行 `agent-body memory digest` 在当前目录生成只读的 `.agent-body/memory-digest.md`（建议加入 `.gitignore`）查看沉淀的活跃记忆与防撞拦截账本；需要退回原样时运行 `agent-body uninstall --out-dir . --purge-data` 并移除对应客户端 MCP 配置即可（若执行过 `init --out-dir .`，**切勿直接删除二进制或 `~/.agent-body/`**，否则仓库残留的 fail-closed Hook 会阻断工具调用）。

最后定个规矩：**从现在到 `2027-01-08`，我想找 3–5 位真正在维护复杂项目的开发者做 5–30 天真机试用（私聊我还能 1v1 陪跑 10 分钟帮你装好）**。不用写什么八股评测，哪怕你用到第二天因为某处配置反人类直接卸载了，来仓库提个匿名吐槽就是对我最值钱的信号。如果到 `2027-01-08` 连 3 个真实持续用下来的外部用户都凑不齐，我就老老实实停止铺大摊子，把项目彻底收窄成个人工作站小工具。真话和代码都在仓库里，欢迎来挑刺。

---

## 二、90 秒短视频 / 录屏分镜脚本

> 适用渠道：视频号 / B 站 / X（Twitter），**一镜到底分屏演示，不用 PPT 念经**。

| 时间轴 | 画面操作（终端真机录屏） | 旁白核心词（口语化） |
| --- | --- | --- |
| **0:00–0:20** | 干净目录，执行一键安装或 `agent-body init --profile core --client claude --dry-run` 再实装，展示终端打印 `~3.6 KB` `core` 档与 MCP JSON 片段。 | “给 Claude Code 装个持久化身体需要几步？一条命令下好单二进制、校验 SHA-256、直接吐出 `core` 10 工具的 MCP 配置，净 `inputSchema` 只有 2,828 B（`tools` 数组 3,589 B / 完整 `tools/list` 响应 3,633 B）。” |
| **0:20–0:55** | 左侧终端跑 `handoff_resume` 胶囊对比 `control` 从零 `grep`；右侧展示 `agent-body memory search "xxx" --receipt` 返回因果回执与 `supersedes` 修订版本链。 | “昨天聊完的上下文，今天换个窗口不用重扫一遍仓库，300 token 接力胶囊直接续上。68 组实测跨会话总 Token 降了 47%、轮次少三分之一；一次性问答别装，不省钱。” |
| **0:55–1:30** | 两个终端演示：`agent-body coordination acquire -t directory -i /path/to/dir -s exclusive -a demo-a` 后另一侧未持有效 `fencing_token` 执行 `agent-body asset register --path /path/to/dir/demo.txt --type other --fencing-token 0` 当场被拒（若需演示持有效令牌通过，需同时传 `--fencing-token <N> --holder-agent demo-a`；收尾用 `agent-body coordination release --lock-id <LOCK_ID> --holder-agent demo-a` 或位置参数 `<LOCK_ID>` 释放锁）；结尾切回 GitHub 页面指向 `canary_feedback.yml`。 | “多 Agent 并行也不怕改乱目录，没拿到最新 fencing token 直接拦下。零宿主机破坏 `core` 档已开源，欢迎来真实项目试用 5 天，不好用直接来 GitHub Issue 骂我。” |

---

## 三、1v1 熟人 / 技术群低摩擦邀约话术

### 1. 熟人私聊版（微信直接发）
> 哥们，最近看你天天重度用 Claude Code / Cursor 写项目，找你帮个小忙顺便蹭你真实踩坑。我用 Rust 写了个无外部服务依赖的本地底座 `agent-body`（单二进制，默认只写 `~/.agent-body/`，想退回随时跑 `agent-body uninstall --out-dir . --purge-data` 无损卸载），主要治跨会话失忆和双终端并发改乱目录。我不求你写啥正经报告——今晚抽 10 分钟我语音/远程陪你装上 `core` 精简档，你该干嘛干嘛正常用 5 天，第 6 天抽空语音喷我 3 分钟哪里难装、哪里反人类就行，先谢过！

### 2. 技术群公开版（PG / Rust / AI 编程群）
> 给每天切着 Claude Code / Cursor / Codex 续做同一仓库的朋友求 3–5 位真机外测搭子。项目开源在这里：`https://github.com/digoal/agent-body`。先说丑话：**一次性杂题实测多花 `+1.11%` Token，别指望装了就省钱**；目前只推荐给**隔夜续开发/多终端并行**的场景（68 组 `agy` CLI 对照里跨会话 `cache_inclusive` 降 `-47.28%`、轮次少 `-33%`，`uncached` 还在 `-19%~-27%` 攻坚中）。一行命令 `curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --profile core --client claude` 并确保 `export PATH="$HOME/.local/bin:$PATH"` 即可装完全局底座并打印 MCP 配置（如需项目级 Hook 请进仓库追加 `agent-body init --profile core --client claude --out-dir .`），遇到任何卡点哪怕第二天弃用都欢迎提一个匿名 Issue！

### 3. 第 6 天 3 分钟语音回访 3 问清单（创始人手记）
1. **第一分钟卡点**：“装完并接到你的编辑器里花了多久？有没有卡在哪个命令、路径或报错上？”
2. **最爽 vs 最烦瞬间**：“这几天有没有哪一次真的靠它少解释了一遍上下文，或者有哪一次提示词/锁反而烦到你？”
3. **继续留着还是卸载**：“如果今天没有我跟进，你会继续保留它在后台跑，还是直接删掉？为什么？”

---

## 四、英文 `Show HN` / `r/ClaudeAI` 发帖成稿

### Title
**Show HN: Agent Body – A single-binary Rust local memory, fencing lock, and handoff substrate for MCP clients (with honest A/B evals)**

### Post Body
Hi HN / r/ClaudeAI,

If you switch between Claude Code, Cursor, and Codex across multi-day work on the same repository, you probably run into two recurring friction points: every fresh session burns turns re-discovering yesterday's workspace decisions, and concurrent agents happily overwrite the same directory or collide on local ports.

I built **Agent Body** ([github.com/digoal/agent-body](https://github.com/digoal/agent-body)), a single-binary Rust MCP (`stdio`) + CLI + SQLite/FTS5 daemon that lives on your workstation instead of inside your prompt or git working tree (everything stays in `~/.agent-body/`).

To avoid the usual bloated-MCP trap, the default `--profile core` exposes **10 tools (`2,828 B` `inputSchema` / `3,589 B` `tools` array / `3,633 B` compact `tools/list`)** focused on:
- **`<= 300`-token cross-session handoff capsules** (`handoff_save` / `handoff_resume`, plus automatic `Stop` hook capture and workspace isolation in `v1.2.4`–`v1.2.9`)
- **Write fencing & port checks** (`fencing_token` monotonic lock guard + `/proc` port collision checks)
- **Versioned memory with causal receipts** (`supersedes_id`, `expected_version` CAS, and `--receipt` / `include_receipt` showing what was recalled or dropped)
- **Non-destructive client onboarding & clean uninstall**: `init --out-dir .` merges managed markers/hooks without overwriting existing `CLAUDE.md`, `AGENTS.md`, or `.claude/settings.local.json` rules, and `agent-body uninstall --out-dir . --purge-data` cleanly strips only managed blocks/hooks without resurrecting `~/.agent-body/` on stale hook invocations.

**Honest numbers first (68 paired runs archived in `docs/eval/v1.2.0-ga-summary.md`)**:
- **Where it clearly helps (cross-session repo continuity, Track 3, `n=48`, single-client `agy` CLI)**: median `cache_inclusive` tokens dropped **-47.28%** (`131.6k -> 69.4k`), median turns dropped **-33.33%** (`6 -> 4`), median latency **-22.44%**, `0` cross-scope leaks. Cross-client switching is a design goal and not yet benchmarked.
- **Where it does NOT help (one-shot cold prompts, Track 1, `n=20`)**: `uncached` tokens changed by **+1.11%**. Don't install it expecting magic savings on single-turn Q&A.
- **What is still unsolved**: on pure `uncached` (`in+out`) tokens in Track 3, pooled median reduction is **-19.29%** (Claude `-27.36%`, Gemini `-26.36%`), short of my `-30%` bar because uncached tool output (`1200-1500` default budgets on brief/search) eats back part of the saved turns. Root-cause breakdown is documented in `docs/eval/track3-uncached-gap-analysis.md`.

Quick 30-second try (Linux/macOS `x86_64` & `arm64`, SHA-256 verified):
```bash
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --profile core --client claude
```

I recently cut 12k lines of speculative code (`v1.2.2`) to focus purely on real-world ergonomics. I'm running a 30-day external field trial through `2027-01-08` — brutally honest friction reports (even "I uninstalled on day 2 because X broke") are much appreciated via `.github/ISSUE_TEMPLATE/canary_feedback.yml`.

---

## 五、MCP 目录投递物料与 30 天推进节奏表

### 1. `awesome-mcp-servers` / 生态索引 PR 条目
```markdown
- [digoal/agent-body](https://github.com/digoal/agent-body) - Rust single-binary local embodiment substrate for coding agents: `<=300`-token cross-session handoff capsules, monotonic `fencing_token` directory/port collision guards, and SQLite FTS5 hybrid memory (`core` profile: 10 tools, `2,828 B` `inputSchema` / `3,633 B` compact `tools/list`; Linux/macOS).
```

### 2. Smithery / Glama / PulseMCP 元数据卡片
- **Name**: `Agent Body (core)`
- **Transport**: `stdio` (`agent-body mcp`)
- **Homepage / Docs**: `https://github.com/digoal/agent-body` / `docs/eval/CANARY-30D.md`
- **Category**: Developer Tools · Memory & Multi-Agent Coordination
- **Key Differentiator**: Single Rust binary + bundled SQLite FTS5 (no cloud DB or Docker required); monotonic `fencing_token` write locks across CLI/MCP/Web; slim `10`-tool `core` profile (`2,828 B` `inputSchema` / `3,589 B` `tools` array); archived paired A/B evals disclosing both `-47.28%` `cache_inclusive` gains and `+1.11%` one-shot limits.

### 3. 至 `2027-01-08` 周节奏清单
| 阶段 | 核心动作 | 量化检查点 |
| --- | --- | --- |
| **第 1 周（基建与首批熟人）** | 发 1 篇中文实证长文 + 录 90 秒对比视频；1v1 私聊 10–15 位高频使用 Claude/Cursor 的朋友陪跑装机 | 产出 `>= 3` 位完成真实仓库 `init --profile core` 安装并进入第 1 天使用的外测者 |
| **第 2 周（英文渠道与第一批修坑）** | 提 `awesome-mcp-servers` PR + 发 `Show HN` / `r/ClaudeAI`；针对第 1 周踩坑做小步快修 | 回收首批第 6 天语音/Issue 槽点，至少 `>= 1` 位满 5 天并提交有效回执，清零安装与配置摩擦 Bug |
| **第 3–4 周（留存结算与门槛裁决）** | 对满 5 天试用的外部用户收口脱敏 Issue 回执；按 `CANARY-30D.md` 运行 `canary_feedback_tally.py tally --window-end 2027-01-08` | 独立外部真实样本 **`>= 3`** → Go；`< 3` → 触发诚实收窄为个人轻量工作站套件 |
