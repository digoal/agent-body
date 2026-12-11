# 第 10 轮终局复盘：资深用户挑刺、冻结期破防与外部破冰真实校准（R10）

> **复盘基准**：`main@280cd89`（`2026-12-11 23:27:07 +08:00`） · 对照基线 [R9 复盘](2026-12-10-agent-body-r9-freeze-breach-hypergraph-rebound-and-shell-guard-review.md)（`34a838e6327a`，24 小时内 `18` 个提交、`128 files changed, +9,816 / -692`）  
> **当前发行与运行态**：GitHub 最新 GA [`v1.2.6`](../releases/v1.2.6.md)（`568bfdc`），另有未发 Release 标签 `v1.2.5`；本机 `/root/.local/bin/agent-body` 仍停留在 **`1.2.3`**（与仓库 `1.2.6` 错位 `3` 个版本）；快照脚本已升级至 `retro_snapshot.py v6`  
> **实时外部与 CI 快照（`2026-12-11 23:29:15 +08:00`）**：`25 Stars / 5 Forks / 0 Open Issues / 0 历史总 Issue / 0 外部 PR / 0 外部 Canary`；全版本去重估算净下载 `25` 次（`v1.2.6:+0`、`v1.2.4:+2`、`v1.2.3:+14`）；`568bfdc` CI（`48804029507`）与 Release（`48810209321`）全绿，HEAD `280cd89` CI（`48813775500`）排队运行中  
> **复盘时间**：2026-12-11 23:35（Asia/Shanghai）

---

## 一、开篇定性：在“零外部用户”的窗口期，用连续三轮内部盲测打穿了自家止损红线

过去 24 小时，项目表面上看战果辉煌：[`R9-1`](../src_doc/roadmap-endgame-m0-m4.md#L157) 干脆利落地把实验性超图拆出默认热路径（`f89acba`），修平 `macos-latest` 与 SQLite WAL 快路径，连发 `v1.2.4` 与 `v1.2.6`，并在内部第 4、第 5、第 6 轮盲测中连续打掉了 Issues #18–#39（工作区胶囊隔离、Claude `compact` 只读续注、同会话子代理锁 `ask` 预警、`storage compact` 裁剪 `changes`、`agent-body uninstall` 防复活等）。

但把视角拉回**以终为始**与**外部市场真相**，一个更刺眼的矛盾正在加速恶化：**R9 刚刚立下“进入 `R9-2` 代码冻结、只修外部 Canary 真实报出的 P0/P1 Bug、有效 SPI 封顶 `130`、净增 `<= +500L`”的军令，不到 24 小时就被自己的内部盲测螺旋全面击穿。**

用 `retro_snapshot.py v6` 拉出来的冷硬数字说话：
- **四棵 Rust 树总量飙升至 `163,005L`**（较 R9 基线 `155,240L` 净增 **`+7,765L`**，超出 `+500L` 冻结配额 **15.5 倍**；较后老鹰谷底 `140,982L@b01af04` 累计反弹 **`+22,023L`**）；
- **有效 SPI 突破 `130` 红线达到 `134`**（[`src/storage/capabilities.rs`](../../src/storage/capabilities.rs#L139-L418) 新增 `4` 个方法，SQLite / PG18 / DuckDB 三后端同步背税）；
- **活体库体积回弹但 `audit` 流 1:1 对账仍成立**：核查本机活体 `~/.agent-body/body.db` 实测 `audit_events == kernel_event_log(stream='audit')` 仍保持 **`22,232 == 22,232`**（此前快照误把 `siem_outbox` `5,934` 行、`session` `392` 行等非审计流计入全表总数导致误报）；但真实体积压力依然存在，库体积从 `v1.2.0` 的 `218.66 MiB` 反弹至 **`254.03 MiB`**（`assets` + 双 FTS 占 `169.51 MiB`，`kernel_event_log` 含 `siem_outbox` 等共 `28,570` 行占 `36.14 MiB`）。
- **外部真实牵引依然为 `0`**：距 `2027-01-08` 仅剩 **28 天**，`external_issues=0`、`external_prs=0`、`external_canary_issues=0`。连 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 都还停留在推广 `v1.2.4`，而 [`docs/releases/v1.2.6.md`](../releases/v1.2.6.md#L3) 还挂着“待推送与打标”。

按第一性原理与概率论推演，未来 28 天（截至 `2027-01-08`）及 90 天走向（前提边界：是否真能在 48 小时内停下内部盲测加码、同步文档/本机版本并把外推帖子发出去）：

| 情景推演（`2026-12-11` 起算） | 30 天末（`2027-01-08`，剩 28 天）概率 | 90 天终局判准与成立边界 | 关键反证 / 翻盘信号 |
|---|---|---|---|
| **A：立即停手加码 + 修平文档/对账并全力外推，转化 `>= 3` 外部 Canary** | **20–25%**（外推窗口已开始流失，且团队仍惯性沉迷内部打磨） | 外部独立 Canary `>= 3`、至少 `3` 人留存 `>= 5` 天、明确验证 `Track 3` 开箱体感 | `v1.2.6` 外推发出 7 天内出现首位非作者 GitHub Issue |
| **B：内部狗食继续进化但外推不足，到期诚实转轨收缩** | **55–65%**（当前最可能路径） | `2027-01-08` 仍 `external_canary_issues < 3`，严格按红线收缩为个人/极小团队可控工作站内核，裁撤三发行版与重型图谱 | `2027-01-08` 前凑齐 3 份独立真实 Canary 回执 |
| **C：盲测螺旋继续推高 SPI/LOC，三后端与 `shell_guard` 拖垮维护效率** | **15–20%** | 有效 SPI 突破 `140+`、`shell_guard` 突破 `3,500L`、`body.db` 体积继续失控 | 未能在 R10-1 锁死 `capabilities.rs` 与 `shell_guard` |

---

## 二、资深 Agent 用户视角“找茬”：对照外测招募计划的 5 条真实 Issue

在盲目提 Issue 之前，先严格对照项目方自己写给外部开发者的 [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md)、[`CANARY-30D.md`](../eval/CANARY-30D.md) 与 [`.github/ISSUE_TEMPLATE/canary_feedback.yml`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml)。作为一名每天在 Claude Code / Antigravity / Cursor 间切换维护复杂仓库的资深 Agent 用户，我们拿 `v1.2.6`（`target/release/agent-body`）做了一轮孤立冷启动实测与仓内/活体库核查——**安装与 `init --profile core --client claude --out-dir .` 确实能在 1 分钟内跑通（Schema `3,485 B`，无幽灵命令）**，但真正按招募计划连续用下去，会撞上以下 **5 个值得正式立案的高信号 Issue**（绝非吹毛求疵）：

1. **[Issue-A · P1] 外推口径、Release Note 与 Tag 全部错位，新用户不知道该装哪个版本**：[`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md#L3) 与 [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md#L3) 仍在引导外部用户安装 `v1.2.4`，但 GitHub 最新 GA 已是 `v1.2.6`；[`docs/releases/v1.2.6.md`](../releases/v1.2.6.md#L3) 与 [`v1.2.5.md`](../releases/v1.2.5.md#L3) 正文仍写“本地发布候选已就绪、待推送与打标”；且 `v1.2.5` 有 Git Tag 无 GitHub Release（`unreleased_tags=[v1.2.5]`）。更讽刺的是，宿主机 `/root/.local/bin/agent-body` 本身都还停在 `1.2.3`。
2. **[Issue-B · P1] `core` 档宣传与 `body_state` 实际暴露参数分裂**：[`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md#L48) 明确告诉用户 `core` 档（10 工具，`< 3.5 KB`）已内置 `include_receipt` 与修订能力，但 `retro_snapshot.py` 实测 `core_hides_recent_m2_params=True`——`body_state` 在 `core` 档隐藏了 `retire_id`、`history_id`、`expected_version`、`include_receipt`（而 `full` 档 `body_state` 已膨胀到 `24` 动作 / `48` 参数 / `31` handler_arms）。资深用户在 `core` 档只挂 `body_state` 时，会遇到文档说支持、工具 Schema 却找不到参数的体验断层。
3. **[Issue-C · P1] `body.db` 体积反弹至 `254 MiB`（`assets` 索引与 `siem_outbox` 膨胀）**：本机长期运行的 `~/.agent-body/body.db` 虽在 `audit` 流仍保持 `audit_events == kernel_event_log(stream='audit')`（`22,232 == 22,232`）1:1 对账，但 `assets` + 双 FTS 索引占 **`169.51 MiB`**、`kernel_event_log`（含 `siem_outbox` `5,934` 行、`session` `392` 行）占 **`36.14 MiB`**，总库从 `v1.2.0` 的 `218.66 MiB` 反弹至 **`254.03 MiB`**。对冲着“宿主机磁盘有界可控”来的资深用户，长期运行后的 `storage compact` 覆盖面仍不够直观。
4. **[Issue-D · P1] `Track 3 uncached` 仍卡在 `-19.29%`，近 18 个提交零优化**：招募公告坦诚 `Track 3 uncached` 未过 `-30%` 红线（受 `body_brief` `1500` + `memory_search` `1200` 首轮输出税拖累），但 `v1.2.4`–`v1.2.6` 全部精力都花在了多轮盲测边界修补上，既没有压低 `Track 3 uncached` 首轮税，仓内 `eval_run_files_count` 也仍为 `0`，外部用户无法一键对照复现。
5. **[Issue-E · P2] 装完 3 分钟缺少“人类可读的价值账本”**：`init --profile core` 后所有跨会话胶囊、隔离记忆、防撞拦截全沉在 `~/.agent-body/body.db` 黑盒里，缺少一个 0 新表的 `.agent-body/memory-digest.md` 单向摘要投影，外测用户在第 1–3 天很难直观感知“它到底帮我省了什么”。

---

## 三、R9 → R10 承诺兑现审计（Delta Audit）

| R9 承诺项 | 本轮结果 | 真实核验依据 |
|---|---|---|
| **R9-T1：超图 opt-in 降级 + ADR 修订 + `v1.2.4` 发版** | **真闭环 ✅** | `f89acba` + `6f24671` 兑现热路径 opt-in 开关，[`CI Run 48721417550`](https://github.com/digoal/agent-body/actions/runs/48721417550) `11/11` 全绿、`adr_contradictions == []`、`v1.2.4` 签名发布 |
| **R9-T2：`2027-01-08` 前冻结 `src/` 新概念与 SPI，全力外推至 `>= 3` Canary** | **严重违约 ❌** | 外部 Canary 仍 **`0/3`**；24h 内却连发 `v1.2.5`/`v1.2.6` 并合入 `18` 笔提交（`+7,765L`），`effective_spi` 从 `130` 涨到 **`134`**，直接击穿止损红线 #1 与 #3 |
| **R9-T3：`shell_guard` 收敛 `<= 3,500L` 与记忆复用率提升** | **临界告警 🟡** | `shell_guard` 涨至 **`3,423L`**（距红线仅余 `77L`）；本机活体库 `active memories=18 (sum_access=66)` vs `archived=1653`，复用率仍偏低 |
| **R9-T4：冻结三树（`26,986L`）与超图（`6,052L`）去留裁决** | **零推进 ⏸️** | `kernel=11,207L`、`contrib=13,393L`、`distributions=2,386L` 一行未删；`hypergraph` 反微涨至 `6,052L`（合计 `33,038L`） |

---

## 四、以终为始与同类产品借智：回到“宿主机控制面”第一性原理

Agent Body 的终局不是“造一个更复杂的记忆学术框架”，而是**当 Agent 成为 GDP 生产主力时，充当宿主机上极薄、确定、零税、防撞、可审计的物理底座**。

把过去 24 小时我们自己踩的坑（SPI 膨胀、正则接近封顶、活体库体积回弹）与业界成熟实践对照，下一步借智必须严守 **0 新表 / 0 新 SPI / 默认 opt-in** 纪律：
1. **借鉴 Letta Context Repositories / `CLAUDE.md` 透明性** → 在不新增任何表和 SPI 的前提下，仅用只读查询输出 `.agent-body/memory-digest.md`（Top 活跃记忆 + 隔离/淘汰因果 + 本周防撞/归档计数），直接解决 Issue-E 的“黑盒感”。
2. **借鉴 Claude Code / Codex 的 OS 内核沙箱边界（Seatbelt / Landlock）** → `shell_guard*.rs` 已 `3,423L`（距 `3,500L` 仅剩 `77L`），必须立刻冻结静态词法扩写，把不可静态判定的动态命令交由 Fail-Closed 人工确认，而非继续堆正则。
3. **借鉴 `git worktree` 多代理生态（Claude Squad / Beads）** → 不抢 Git 的工作区隔离职责，专注占领**跨 worktree 的宿主机共享资源控制面**（端口租约、共享库/构建缓存治理、`body.db` 自身有界代谢）。
4. **借鉴 Anthropic Tool Search 渐进披露** → 严格冻结 `body_state` `core` 边界，把 `body_brief` + `body_memory_search` 的首轮默认输出预算做紧缩对比实验，直击 `Track 3 uncached -30%` 门禁。

---

## 五、四角色联合对抗质询与 16 大反模式总账

- **CEO**：过去 24 小时团队又用“6 轮内部盲测闭环”的勤奋，掩盖了“外部真实用户 0 转化”的焦虑。`v1.2.4` 到 `v1.2.6` 连发三版，但外推物料 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 还写着 `v1.2.4`、连自己机器上的二进制都没升到 `v1.2.6`。从明天起，任何不来自外部真实用户的内部盲测修补一律暂停，把 80% 精力转到真外推与 1 月 8 日 Go/Pivot 裁决。
- **产品经理**：5 条资深用户 Issue 里，最伤留存的是**内外不一致**（`OUTREACH-KIT` 写 `v1.2.4`、release note 写待打标、`core` 档宣传有回执/修订但 `body_state` 隐藏参数、装完看不到省了什么）。先补齐体验一致性，再谈新功能。
- **架构师**：`effective_spi_methods_total=134` 破红线是个危险信号——[`capabilities.rs`](../../src/storage/capabilities.rs#L139-L418) 每加 1 个方法，SQLite/PG18/DuckDB 三端都要跟着改一遍；此外 `assets`+索引已膨胀到 `169.51 MiB`、`kernel_event_log`（含 `siem_outbox`）达 `36.14 MiB`，虽 `audit` 流仍保持 `1:1` 对账，但 `body.db` 总体积必须靠 `storage compact` 收敛。
- **开发者**：正面肯定 `make evolution-check`（`0 drift`）、`make citizen-audit`（CC-1..CC-8 全绿）、`make verify-tooling`（`29/29`）和 `760` 单测全绿，且 `568bfdc` CI & Release 全绿。但本轮新增反模式 **#16（盲测闭环内卷与止损红线破防）** 已明确命中，同时命中 #3（`body_state` full 胀至 `24` 动作/`48` 参数）、#4/#11（LOC 较 R9 `+7,765L`）、#12（`v1.2.5/v1.2.6` release note 陈旧与 `unreleased_tags=[v1.2.5]`）、#13（有效 SPI `134 > 130`）、#15（`shell_guard=3,423L` 逼近封顶）。

| 级别 | 编号与问题 | 精确证据位置 | 影响半径 | 收口去向 |
|---|---|---|---|---|
| **P0** | **外部 Canary 仍 `0/3`（剩 28 天），外推与发行口径分裂** | `retro_snapshot.py v6`：`external_canary_issues=0`；`OUTREACH-KIT` 仍推 `v1.2.4`；`v1.2.5` 有 tag 无 Release；[`v1.2.6.md:3`](../releases/v1.2.6.md#L3) 仍写“待打标”；本机二进制停在 `1.2.3` | 外部冷启动信任受损，直接威胁 `2027-01-08` Go 门槛 | **R10-1（48h 对齐版本/文档/本机并正式外推）** |
| **P0** | **R9 冻结期破防：LOC `+7,765L`、有效 SPI `134 > 130`** | `retro_snapshot.py v6`：`155,240L -> 163,005L`；[`capabilities.rs`](../../src/storage/capabilities.rs#L139-L418) 新增 `4` 方法致 SPI=`134` | 三后端维护税失控，违背自身治理铁律 | **R10-1 硬冻结 + R10-3 压回 `<= 130`** |
| **P1** | **`body.db` 体积反弹至 `254 MiB`（`assets` 索引与 `siem_outbox` 膨胀）** | 活体库 `254.03 MiB`：`assets+FTS=169.51 MiB`，`kernel_event_log=36.14 MiB`（含 `siem_outbox 5,934` 行）；`audit` 流仍 `1:1`（`22,232 == 22,232`） | 削弱宿主机磁盘有界可控体感 | **R10-1/R10-2 执行 `storage compact` 并评估 `siem_outbox`/索引瘦身** |
| **P1** | **`core` 档 `body_state` 隐藏近期 M2 参数且 `full` 膨胀至 48 参数** | `retro_snapshot.py v6`：`core_hides_recent_m2_params=True`；`body_state` full `24` 动作 / `48` 参数 | `core` 档用户体验与文档承诺割裂 | **R10-2 文档口径对齐或轻量收口** |
| **P1** | **`shell_guard` 逼近 `3,500L` 封顶（`3,423L`）与冻土 `33,038L` 未裁决** | `src/hooks/shell_guard*.rs` `3,423L`；`kernel/contrib/distributions` `26,986L` + `hypergraph` `6,052L` | 剩 77L 即触红线；20% 死重树长期白养 | **R10-3 执行冻土裁决与 OS 沙箱交接** |
| **P2** | **`Track 3 uncached` 仍 `-19.29%` 未破 `-30%`，缺 3 分钟可见摘要** | [`track3-uncached-gap-analysis.md`](../eval/track3-uncached-gap-analysis.md)；`local eval run files: 0` | 外部用户难以在 3 天内直观量化收益 | **R10-2 补 `.agent-body/memory-digest.md`（0 SPI）** |

---

## 六、严格门控的下一阶段 Roadmap（`R10-1` → `R10-2` → `R10-3`）与止损红线

| 阶段 | 时间窗 | 精确交付物与硬边界 | 强制退出验收标准（Exit Gate） |
|---|---|---|---|
| **R10-1（48h · 口径对齐与硬冻结）** | **48 小时内** | ① 更新 [`docs/releases/v1.2.5.md`](../releases/v1.2.5.md)、[`v1.2.6.md`](../releases/v1.2.6.md)、[`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 与 [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md) 至 `v1.2.6`（并处理 `v1.2.5` tag/release 解释或归档）；② 升级本机 `/root/.local/bin/agent-body` 至 `v1.2.6`；③ 执行本机 `storage compact` 检查体积收敛；④ **严格冻结 `src/`、`capabilities.rs` 与 `shell_guard*.rs` 新增特性** | 1. `retro_snapshot.py v6` `release_note_staleness_warnings == []` 且 `outreach_version_staleness_warnings == []`<br>2. 本机 `version_mismatch == False` 且 `audit_kernel_parity_delta == 0`<br>3. `v1.2.6` 外推帖正式发出 |
| **R10-2（至 `2027-01-08` · 外部破冰与零 SPI 透明化）** | **R10-1 完结至 `2027-01-08`** | 停止一切内部盲测扩写，仅修外部 Canary 真实报出的 P0/P1 Bug；在 **0 新表 / 0 新 SPI** 前提下，评估补齐 `.agent-body/memory-digest.md` 只读摘要投影与 `Track 3 uncached` 首轮预算调优对照 | [`canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py) 统计到 **`>= 3` 位独立外部 Canary** 完成 `>= 5` 天真实使用与反馈；否则 `2027-01-08` 触发 Pivot 收窄 |
| **R10-3（`2027-01-08` 后 30 天 · 架构瘦身与 SPI 回调）** | **Go/Pivot 裁决后启动** | ① 对 `kernel/`、`contrib/`、`distributions/`（`26,986L`）与实验超图（`6,052L`）执行物理拆删/归档；② 收回 `capabilities.rs` 冗余方法，把 `effective_spi_methods_total` 压回 `<= 130`；③ `shell_guard` 切换为规则表 + Fail-Closed OS 沙箱交接 | 1. 四树 Rust LOC 净减 `>= 10,000L`（压回 `< 153,000L`）<br>2. `effective_spi_methods_total <= 130`<br>3. `shell_guard_lines <= 3,500L` |

### R10 四条硬止损红线
1. **绝对冻结线**：`2027-01-08` 前除外部 Canary P0/P1 修复与审计对账止血外，**0 新表、0 新 SPI、`shell_guard` 0 新增静态解析行**；
2. **SPI 回调线**：R10-3 必须把 `effective_spi_methods_total` 从 `134` 压回 **`<= 130`**；
3. **本机狗粮同步线**：每次 GA 发版后 24 小时内必须同步升级宿主机 `agent-body` 二进制并执行一次 `storage compact` 核查；
4. **`2027-01-08` Go / Pivot 不可延期线**：到期 `external_canary_issues < 3` 即停止“通用多发行版平台”叙事，正式收窄为**个人与极小团队 AI 工作站轻量控制面**。

---

## 七、待创始人拍板的 2 个关键决策

### 决策 1：如何处理 `v1.2.5` 无 Release 的孤立 Tag（`unreleased_tags=[v1.2.5]`）？
- **方案 A（推荐）：保留 Git Tag 历史并在 `docs/releases/v1.2.5.md` 与 `docs/releases/README.md` 明确标注“内部过渡标签，功能已全量合入 GA `v1.2.6`”，不再补发 `v1.2.5` 二进制包**。省去重复打包维护税，外部用户统一对齐 `v1.2.6`。
- **方案 B**：补跑 `v1.2.5` Release workflow。无实际外部用户收益且容易与 `v1.2.6` 混淆，不推荐。

### 决策 2：如何收敛 `body.db` 体积反弹（`254.03 MiB`，`assets+FTS=169.51 MiB`、`siem_outbox=5,934` 行）？
- **方案 A（推荐）：保持 `src/` 冻结，先在宿主机运行现有 `agent-body storage compact` 观察无损归档回收效果，并在 `R10-3` 评估对历史 `assets` 全文/trigram 索引及过期 `siem_outbox` 流做有界策略**。
- **方案 B**：立刻改 `event_archive.rs` 加新裁剪逻辑。违背 `R10-1` 零产品代码冻结铁律，不推荐。

---

## 八、精确信源与代码索引

- 快照与技能：[`skills/agent-body-retrospective/SKILL.md`](../../skills/agent-body-retrospective/SKILL.md)（v6）、[`skills/agent-body-retrospective/scripts/retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py)（v6）
- 外部招募与 Issue 模板：[`docs/eval/CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md)、[`docs/eval/CANARY-30D.md`](../eval/CANARY-30D.md)、[`docs/eval/OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md)、[`.github/ISSUE_TEMPLATE/canary_feedback.yml`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml)
- 关键源码证据：[`src/storage/capabilities.rs`](../../src/storage/capabilities.rs#L139-L418)、[`src/storage/event_archive.rs`](../../src/storage/event_archive.rs#L120-L155)、[`src/hooks/shell_guard.rs`](../../src/hooks/shell_guard.rs)
- 发版与路线图：[`docs/releases/v1.2.5.md`](../releases/v1.2.5.md)、[`docs/releases/v1.2.6.md`](../releases/v1.2.6.md)、[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)
