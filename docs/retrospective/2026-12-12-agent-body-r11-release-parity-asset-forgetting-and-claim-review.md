# 第 11 轮终局复盘：减法兑现之后的"可验证性"欠账——Release 口径、资产遗忘、接管仲裁与守卫失联（R11）

> 基线：`main@7f34b01`（2026-12-12 00:31:50 +0800）· 上一轮：[R10](2026-12-11-agent-body-r10-canary-audit-and-freeze-discipline-review.md)（2026-12-11 23:35，基线 `280cd89`）· 事实快照：[`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) v7（2026-12-12 08:38 CST，含 `--github`）· 第 7 轮找茬草稿：`~/new/work/agent-body-issues-20261212/`（5 条，**未提交 GitHub**）

## 一、开篇定性：12 小时里工程侧把 R10-3 做完了，产品侧"用户装到的那个二进制"一步没动

R10 之后只有一个提交 `7f34b01`（68 files，`+734 / -7,259`），它一次做了三件事：把 R10-3 的架构减法提前兑现（实验性双时态超图物理摘除，`hypergraph = 0L`；四棵 Rust 树 `163,005L → 157,955L`；有效 SPI `134 → 118`；`shell_guard` `3,423L → 3,329L`）、补上 R10-E 要的只读记忆摘要 `memory digest`（0 新表 / 0 新 SPI / 0 新 MCP）、把 9 个企业 `contrib` crate 与 3 套发行版移出默认 workspace。远端 [`CI Run 48826094884`](https://github.com/digoal/agent-body/actions/runs/48826094884)（`7f34b01`）10 个必过 Job 全绿、`Relate` 按预期跳过，`stop_loss_breaches = 0`。按 R10 的口径，这是一次干净的减法。

但同一时刻，外部用户装到的仍是 `v1.2.6`（`568bfdc`，HEAD 领先 2 个提交），而 `CANARY-30D.md` 与 `OUTREACH-KIT.md` 已经在让读者运行 `memory digest`——文档跑到了二进制前面。外部牵引没有任何变化：25 stars / 5 forks / 0 issue / 0 外部 Canary / 估算净下载 27 次，距 `2027-01-08` 止损窗口剩 27 天。

我的判断（概率性，前提是创始人本人发出定向邀请）：到期凑齐 3 位合格 Canary 的概率约 20%–30%；若外推帖继续不发，低于 5%。过去 9 轮复盘里，"外部破冰"是唯一一件从未被工程动作推进的事——它需要的是人，不是代码。

这一轮真正的新发现是：**减法之后，"减法能不能被验证"成了新的欠账**。9 个 contrib crate 被移出 workspace 却没有自己的 `[workspace]`，任何命令都构建不了（`cargo metadata exit=101`）；资产索引只有写入与标记、没有注销路径；自动胶囊没有接管仲裁；守卫找不到二进制时静默放行。5 条新 issue 没有一条是"功能不够多"，全部是"控制面的不变量没闭合"。

## 二、R10 → R11 承诺兑现审计（Delta Audit）

| R10 承诺 | 真实状态（v7 快照 / 实操） | 定性 |
|---|---|---|
| `R10-1` ① 发版说明与外推口径对齐 | `release_note_staleness_warnings = []`、`outreach_version_staleness_warnings = []` | 真闭环 |
| `R10-1` ② 宿主机 `storage compact` 观察回收 | 已执行（`254.96 → 251.92 MiB`）；活体库 08:35 为 `260.17 MiB`（含本次会话 hook 事件） | 已执行，结论为负（见 Issue-C） |
| `R10-1` ③ 本机二进制同步 | `version_mismatch = False`（`agent-body 1.2.6`） | 真闭环 |
| `R10-1` 余项：`v1.2.6` 外推帖 | 未发出 | 未闭环（待创始人，结转 `R11-3`） |
| `R10-2` 零 SPI 记忆摘要 + `>= 3` 外部 Canary | `memory digest` 已实现，7 项数字与 SQL 真值 7/7 一致；外部 Canary `0/3` | 工程闭环 / 市场未闭环 |
| `R10-3` 超图摘除、SPI 回调、`shell_guard` 收敛 | 全部达标（`0L` / `118` / `3,329L`）；251 条命令新旧二进制黑盒差分 0 差异（`deny 134 / other 111 / allow 6`） | 真闭环 |
| `R10-3` 企业扩展"按需验证" | 9 个 contrib crate 不可构建，`make check-extensions` 只覆盖 3 套发行版 | 半闭环（→ Issue 44） |
| Issue-A 版本口径错位 | 旧形态已闭环；新形态出现：文档超前于 Release | 复发（→ Issue 42） |
| Issue-B `core` 档参数分裂 | [`CANARY-RECRUITMENT.md:49`](../eval/CANARY-RECRUITMENT.md#L49) 已写明 `body_state` 修订动作归属 `dev/full` | 真闭环（文档口径） |
| Issue-C `body.db` 体积 | 根因查明：资产索引无注销路径，`compact` 在活体副本上只回收 `1.25 MiB`（`0.49%`） | 未闭环（→ Issue 40） |
| Issue-D `Track 3 uncached -19.29%` | 不变 | 未闭环 |
| Issue-E 人类可读价值账本 | `memory digest` 已实现但未随版发出 | 半闭环（→ Issue 42a） |
| 决策 1（`v1.2.5` 孤立 tag） | 已按方案 A 在 `docs/releases/README.md` 标注；`unreleased_tags = [v1.2.5]` 属预期 | 闭环 |

R10 的结论"减法必须配冻结，冻结必须配止损线，止损线必须有人执行"在 12 小时后得到验证：红线这次没破。新的教训是另一半——**减法必须配可验证性**：被移出默认构建的代码，要么仍能单独构建并被可选门禁覆盖，要么就不该留在仓库里。

## 三、资深 Agent 用户找茬：第 7 轮 5 条 Issue

门槛与前几轮相同：可重跑脚本 + 源码行号 + 历史复盘查重，全部实操复现。

| 编号 | 严重度 | 问题 | 与 R10 的关系 | 证据脚本 |
|---|---|---|---|---|
| [40](file:///root/new/work/agent-body-issues-20261212/40-asset-index-has-no-forget-path.md) | P1 | 资产索引只增不减：无守护进程时删除的文件仍 `active` 并被 `asset search` 召回；资产表 `169.66 MiB`（占活体副本 `66.6%`）`storage compact` 零回收；CLI 无注销入口 | Issue-C 的根因 | `repro/42-asset-no-reclaim.py`、`repro/41-live-copy-digest-compact.py` |
| [41](file:///root/new/work/agent-body-issues-20261212/41-auto-capsule-no-arbitration-for-concurrent-sessions.md) | P2 | 同一工作区两个会话都拿到同一条自动胶囊（各 281 字符），第二个会话首条消息只得到 `{}`；HEAD 与 v1.2.6 Release 均成立 | 立项痛点"多 Agent 并发"未覆盖自动注入路径 | `repro/43-capsule-concurrent-sessions.sh` |
| [42](file:///root/new/work/agent-body-issues-20261212/42-docs-ahead-of-shipped-binary.md) | P2 | 文档与用户装到的二进制不一致：`memory digest` 在 v1.2.6 上 `exit=2`（2 处）；README 与手册 7 处幽灵子命令/参数；`config.example.toml` 仍教已删除的配置键 | Issue-A 的新形态、Issue-E 未发版 | `repro/44-release-ghost-command.py`、`repro/47-doc-ghost-cli.py` |
| [43](file:///root/new/work/agent-body-issues-20261212/43-issue-19-fix-incomplete-missing-binary-fails-open.md) | P2 | hook 命令找不到二进制时 `exit=127` 放行（`rm -rf /etc` 不被阻断），生成的 `settings.json` 未声明 `onFailure: "block"` | 第 3 轮 #19 的漏网子场景 | `repro/45-hook-missing-binary.sh` |
| [44](file:///root/new/work/agent-body-issues-20261212/44-excluded-contrib-crates-are-unbuildable.md) | P2 | 9 个 contrib crate（`6,377L`）移出 workspace 却无独立 `[workspace]`、未纳入 `make check-extensions`，任何命令都构建不了 | R10-3 的半闭环 | `repro/46-contrib-unbuildable.sh` |

历史回归：第 3–6 轮 Issue 18–39 在 HEAD 上全部不再复现；唯一例外是 19 的 C 段（找不到二进制），已并入 43。回归中发现两个方法论问题并已写进 SKILL v7：39 号旧脚本从脚本目录调用 MCP 导致结论失真（须在仓库目录内复测）；v1.2.6 的 tag 晚于第 6 轮修复的提交（`568bfdc` 在 `a8af540` 之后），不能凭印象断言"Release 缺修复"。

查过但不提：`shell_guard` 重构的黑盒差分 0/251；`memory digest` 数字 7/7；WAL `4.09 MiB` 未计入摘要体积；`compact` 一次性显示"增长"是 WAL 落盘时机；活体库审计对账 `23,150 == 23,150`；4 张超图遗留表为有意保留；活体库 `missing` 行占 `1.2 MiB` 现状无害（根因并入 40）。

## 四、以终为始：终局没变，但"控制面的四个不变量"第一次可以被完整检验

终局假设没变：Agent 会成为 GDP 的主要生产力，Agent 的数量远多于人，每个 Agent 的寿命远长于单次会话，并且几十个 Agent 会在同一台宿主机上同时活着。在这个前提下，Agent 需要的不是更强的模型，而是一个中立的"宿主机控制面"：管磁盘、Token、记忆、锁、交接与审计。agent-body 的定位就是这一层——不造 Agent、不造模型、不做编排器、不做 IAM、不做沙箱、不做通用向量库，只做所有 Agent 框架都缺、且必须中立于任何模型厂商的那一层。开源的理由也在这里：控制面一旦被某家框架私有，标准就会跟着框架走。MCP 与 hooks 是它和生态协作的接口，`core` 10 工具是默认最小面，`dev/full`、发行版与扩展是可选面。

这一轮把它收成四个不变量来检验，因为终局里控制面的价值就是这四条：

| 不变量 | 终局要求 | 本轮证据 | 判定 |
|---|---|---|---|
| 可回收 | 宿主机磁盘有界 | 资产索引 `169.66 MiB`（`66.6%`）只增不减，`compact` 回收 `0.49%` | 未闭合（40） |
| 可遗忘 | 记忆与索引会过期、会注销 | 记忆有归档与淘汰；资产索引只有 `missing` 标记、没有注销 | 未闭合（40） |
| 可仲裁 | 同一资源同一时刻只有一个大脑 | 协作锁有仲裁；自动胶囊注入无仲裁 | 未闭合（41） |
| 可证明 | 用户看到的、装到的、跑起来的与文档一致 | 文档 ≠ Release；守卫起不来时放行；9 个 crate 不可构建 | 未闭合（42 / 43 / 44） |

产品边界这一轮守住了：没有一条 issue 是"功能不够多"。

同类产品与论文借智（3 条，全部转化为 0 新表 / 0 新 SPI 的方案，不照搬外部数据模型）：

1. **Claude Code hooks 的 `onFailure`**（[官方文档](https://code.claude.com/docs/en/hooks.md)，v2.1.295+）：hook 失败时动作是否继续是可声明的。agent-body 的 `init` 模板只写 `command` 与 `timeout`，于是"找不到二进制"（`exit 127`）落入非阻断错误。转化：模板写入 `current_exe()` 绝对路径，`PreToolUse` 加 `"onFailure": "block"`；旧版客户端忽略该字段时由绝对路径兜底。
2. **Git 的"先标记不可达、宽限期后回收"（[`git gc --prune`](https://git-scm.com/docs/git-gc)）与消息队列的"单消费者 claim"（[SQS visibility timeout](https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-visibility-timeout.html)）**：前者对应资产索引——`assets` 已有 `status='missing'`，缺的是差集删除与保留期回收；后者对应自动胶囊——`SessionStart` 用 `O_EXCL` 标记文件做 claim，首条 `UserPromptSubmit` 把 claim 转成 `resumed`，同时保留 #37 的"零轮会话不丢胶囊"。
3. **把 Agent 记忆当数据库看**（[arXiv:2605.26252](https://arxiv.org/abs/2605.26252)，2026-05）：论文把长期记忆的失败模式归为四类——无管制增长、缺语义修订、容量驱动的遗忘、只读检索——并主张遗忘是一等操作而不是容量触发的副作用。只取这一条：资产索引的"遗忘"由 `scan` 的差集显式执行，而不是等库满了再想办法。论文的 GEM 数据模型与算子不采纳（冻结期 0 新表）。同方向的 [arXiv:2601.18642](https://arxiv.org/abs/2601.18642)（FadeMem，2026-01）主张差异化衰减，对应到 agent-body 只是"`missing` 行按保留期回收"，不引入衰减函数。

## 五、四角色联合质询

**CEO**：工程债 12 小时还了 `5,050` 行，市场债一分没还。R10-3 是内部能做的最后一件事，做完之后剩下的每一件事都需要外部的人。转轨不是失败：把"Agent 宿主机控制面"从"给所有人"收窄到"给自己和极小团队"，先成为一个每天都在用的工具，比继续维护 0 用户的 `157,955L` 更接近终局。

**产品经理**：外部用户的前 5 分钟现在是：装 `v1.2.6` → 按文档第 3 步跑 `memory digest` → 报错。第一分钟就在消耗信任。文档是产品的一部分，Release 口径才是产品。价值账本做出来了却没发版，等于没做。5 条 issue 里 3 条（40 / 41 / 43）是"承诺与实际不符"，不是功能缺失。

**架构师**：减法本身没问题，问题是减法之后的可验证性。9 个 crate 不可构建，就是没有门禁的代码；LOC 不是唯一指标，"可构建、可测试、可发布"才是。资产索引只增不减是架构缺口：任何存储系统都要有 delete 与 vacuum，`assets` 有 `missing` 却没有 purge。SPI `118`、`shell_guard` `3,329L`、差分 0/251 说明"减法 + 等价重构"的方法有效，应当固化成门禁而不是靠自觉。

**开发者**：同一次提交改了二进制、文档和 workspace，却没有发版；CI 全绿，但用户装到的没变。hook 失联放行是 #19 的漏网场景，模板生成器需要一条"绝对路径 + 失败即阻断"的不变量。`make citizen-audit` 的 `CC-2` 只查"结构体字段是否出现在示例里"，不查"示例里的键是否还存在"，所以 `hypergraph_projection_enabled` 能一直留在 `config.example.toml`。

本轮新增 3 条反模式（SKILL v7 第 17–19 条）：文档跑在二进制前面；只增不减的索引与静默失效；解耦即腐烂。

## 六、终局 GAP 矩阵与主要矛盾

| 终局要求 | 现状证据 | GAP | 杠杆 | 门控指标 |
|---|---|---|---|---|
| 每个 Agent 宿主机磁盘有界 | 活体库 `260.17 MiB`，资产索引 `169.66 MiB` 只增不减 | 索引没有注销路径 | `scan` 差集删除，或 `missing` + 保留期回收 | 删除文件后 `asset search` 0 命中；同一副本连跑两次 `compact` 收敛 |
| 多 Agent 不双脑 | 同工作区两会话都注入同一胶囊，第二会话首条消息 `{}` | 自动注入路径无仲裁点 | 两阶段 claim | `43` 号脚本第 2、4 步 |
| 装上就有护栏 | 二进制不在 `PATH` → `exit 127` 放行；模板 `onFailure` 出现 0 次 | 守卫起不来时 Fail-Closed 不成立 | 绝对路径 + `onFailure: "block"` | `45` 号脚本 3 条验收 |
| 用户装到的与文档一致 | Release 无 `memory digest`；7 处幽灵写法；1 个陈旧配置键 | 工作区与 Release 之间无门禁 | 发版 + 快照 v7 | 4 项清单归零 |
| 仓库里每行代码可验证 | 9 个 contrib crate 任何命令都构建不了 | 解耦后无校验路径 | 空 `[workspace]` + `check-extensions` | `46` 号脚本 12 行全 `exit=0` |
| 外部真实使用 | 25 stars / 0 issue / 0 Canary / 剩 27 天 | 9 轮复盘 0 外部 | 创始人外推 + 中点预演 | `>= 3` 位合格 Canary |

主要矛盾：工程可验证性（内部可做）已接近完成，市场可验证性（需要外部的人）仍为 0。前者继续投入的边际收益在下降，后者的时钟只剩 27 天。

## 七、严格门控的下一阶段 Roadmap（`R11-1` → `R11-2` → `R11-3`）与止损红线

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准 |
|---|---|---|---|
| **R11-T1** | **R11-1（48h · 让"文档 = 用户装到的二进制"）** | ① 修 42b/c：`README.md:202`、`docs/manual/03-cli-reference.md:522/523/685/686`、`07-troubleshooting.md:110/122`、`09-hooks-integration.md:34`、`config.example.toml:53/238/259`；② 修 44：9 个 contrib crate 各加空 `[workspace]` 并纳入 `make check-extensions`（或按决策 2 执行方案 B）；③ 打 `v1.2.7`，[`CANARY-RECRUITMENT.md:3`](../eval/CANARY-RECRUITMENT.md#L3) 改 `v1.2.7`；④ 快照 v7 门禁上线 | `working_tree_cli_ghost_commands`、`working_tree_cli_ghost_subcommands`、`doc_cli_unknown_flags`、`release_cli_ghost_commands` 均为 `[]`，`config_example_unknown_keys == []`，`excluded_crates_unbuildable == []`；`46`、`47` 号脚本全绿；`v1.2.7` Release CI 全绿 |
| **R11-T2** | **R11-2（至 `2026-12-26` · 四个不变量的最小修复）** | ① 40 资产注销：`scan` 差集删除（推荐）或 `missing` + 保留期；② 41 胶囊两阶段 claim；③ 43 hook 绝对路径 + `onFailure: "block"`。全部 0 新表 / 0 新 SPI / 0 新 MCP 工具 / 0 新顶层命令 | `42`、`43`、`45` 号脚本验收标准全过；`round7_probes` 中 `asset_store_deletes_asset_rows`（或 `asset_cli_has_remove_variant`）、`capsule_injection_has_workspace_claim`、`claude_hook_template_declares_on_failure`、`claude_hook_template_uses_absolute_path` 为 `true`；18–39 回归结论不变；`src/` 净增 `<= +600L` |
| **R11-T3** | **R11-3（至 `2027-01-08` · 外部破冰与 Go/Pivot）** | ① 创始人按 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 以 `v1.2.7` 口径外推；② `2026-12-22` 中点预演（决策 3）；③ `canary_feedback_tally.py` 统计 | `external_canary_issues >= 3`；否则触发红线 ⑤ 转轨收缩 |

### R11 五条硬止损红线

1. **冻结线**：至 `2027-01-08`，除 `R11-T2` 三项修复外，0 新表、0 新 SPI、0 新 MCP 工具、0 新顶层 CLI 命令（`memory digest` 是最后一个）。
2. **SPI 线**：`effective_spi_methods_total <= 130`（现 `118`，余量 12）。
3. **`shell_guard` 线**：`<= 3,400L`（现 `3,329L`）；251 条黑盒差分 0 差异已证明等价重构可行，不再新增静态解析行。
4. **体积线**：资产索引必须可回收——40 落地后，同一活体副本连跑两次 `storage compact` 应收敛到同一体积。
5. **外测线**：`2027-01-08` 时 `external_canary_issues < 3` 即正式收窄为个人与极小团队工作站控制面。

## 八、待创始人拍板的 3 个关键决策

### 决策 1：`v1.2.7` 怎么发？

- **方案 A（推荐）**：先修 42b/c 与 44（纯文档 + 9 行 `[workspace]` + 一个 Makefile 列表），与 `7f34b01` 一起打 `v1.2.7`。理由：让"文档 = 用户装到的二进制"；`7f34b01` 的 CI 已全绿；修复不含产品 Rust 逻辑。
- **方案 B**：只把 `memory digest` 从两份外推文档里拿掉，回退到 `v1.2.6` 口径，等下次功能发版一起走。代价：R10-E 的价值账本在 Canary 窗口内对外不可用。
- **方案 C**：现在就发 `v1.2.7`，文档问题留到下个提交。代价：发出去的版本仍带着 7 处错文档和 9 个不可构建 crate，42 / 44 要等 `v1.2.8`。

### 决策 2：9 个 contrib crate（`6,377L`）的去留？

- **方案 A（推荐，48h 内）**：补空 `[workspace]` 并纳入 `make check-extensions`，恢复"默认不构建、可选验证"。
- **方案 B**：`2026-12-22` 预演后若外部仍为 0，物理删除并清理 `docs/` 与 `EVOLUTION_GUIDE.md` 引用，净减 `6,377L`。
- **方案 C**：移到独立仓库，主仓只留链接。维护成本最高，外部用户为 0 时不划算。

### 决策 3：外测止损判据要不要加中点预演？

- **方案 A（推荐）**：维持 `2027-01-08` `< 3` 即转轨的红线，增加 `2026-12-22`（T-17）中点预演：届时若外部真实安装仍为 0，提前执行转轨准备（决策 2 方案 B、冻结 `kernel/` 增量、文档改个人工作站口径），到期直接切换，不临时赶工。
- **方案 B**：维持原判据，不加预演。
- **方案 C**：放宽为"任意 1 条真实外部反馈"。不推荐——`0/3` 正是过去 9 轮没有动作的原因。

## 九、实操验证账本、精确信源与代码索引

### 验证账本（2026-12-12 CST）

- `retro_snapshot.py --markdown --github`（v7）：exit 0；`--json` exit 0。
- 快照关键值：`effective_spi_methods_total = 118`、`shell_guard = 3,329L`、`hypergraph = 0L`、Rust 4 树 `157,955L`（`src 130,969` / `kernel 11,207` / `contrib 13,393` / `distributions 2,386`）、`stop_loss_breaches = []`、文档 CLI 用法扫描 `223` 条、工作区幽灵子命令 `2` / 幽灵参数 `5`、Release 幽灵命令 `2`、被排除 crate `12` 个（不可构建 `9`）、`config.example.toml` 未知键 `1`、`round7_probes` 5 项全 `false`。
- 活体库（只读）：`260.17 MiB`，`audit_events == kernel_event_log(stream='audit')` 为 `23,150 == 23,150`，活跃记忆 `15` / 归档 `1,658`。宿主机状态目录全程只读，写操作只在隔离 `HOME` 与活体副本上进行。
- GitHub（08:38）：`25 stars / 5 forks / 0 issue / 0 外部 PR / 0 外部 Canary`，latest GA `v1.2.6`（`568bfdc`），`unreleased_tags = [v1.2.5]`，HEAD CI `success`。
- 门禁：`make evolution-check`（`0 drift`）、`make citizen-audit`（`CC-1..CC-8 PASS`）、`make verify-tooling`（`29/29 OK`）、`make quality-gate`（全绿，exit 0）。
- 本轮仓库改动仅限复盘脚本与技能、复盘档案、文档索引与路线图；无产品 Rust 代码变更，无历史复盘文件变更。
- 验证残留：`~/new/work/agent-body-issues-20261212/repro/runs/`（约 `537M`）与空目录 `/root/.ab-probe-help`（`4.0K`），确认不再需要后可删除。

### 精确信源

- Claude Code hooks（含 `onFailure` 与非阻断错误语义）：<https://code.claude.com/docs/en/hooks.md>（2026-12-12 00:50 取回）
- Git `git gc --prune`：<https://git-scm.com/docs/git-gc>
- Amazon SQS visibility timeout：<https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-visibility-timeout.html>
- arXiv:2605.26252《Is Agent Memory a Database? Rethinking Data Foundations for Long-Term AI Agent Memory》：<https://arxiv.org/abs/2605.26252>
- arXiv:2601.18642《FadeMem: Biologically-Inspired Forgetting for Efficient Agent Memory》：<https://arxiv.org/abs/2601.18642>
- GitHub 仓库状态经 `api.github.com` 实时采集（见快照第 6 节）。

### 代码索引

- 资产无注销：[`assets.rs:407-445`](../../src/storage/sqlite_provider/assets.rs#L407-L445)（upsert 只更新、不删除）、[`assets_search.rs:368`](../../src/storage/sqlite_provider/assets_search.rs#L368)（只查 `active`）、[`ops.rs:18-51`](../../src/cli_handlers/ops.rs#L18-L51)（compact 不含资产回收）
- 胶囊无仲裁：[`session_context.rs:203-340`](../../src/hooks/session_context.rs#L203-L340)、[`bridge.rs:211-229`](../../src/hooks/bridge.rs#L211-L229)、[`bridge.rs:775-801`](../../src/hooks/bridge.rs#L775-L801)
- Release 口径：[`cli_subcommands.rs:734`](../../src/cli_subcommands.rs#L734)（`MemoryCommands::Digest`）、[`CANARY-30D.md:39-40`](../eval/CANARY-30D.md#L39-L40)、[`OUTREACH-KIT.md:41`](../eval/OUTREACH-KIT.md#L41)
- hook 模板：[`client_gen.rs`](../../src/hooks/client_gen.rs)（无 `onFailure`、无 `current_exe()`）
- 被排除 crate：[`Cargo.toml:68-83`](../../Cargo.toml#L68-L83)、[`Makefile:215-219`](../../Makefile#L215-L219)
