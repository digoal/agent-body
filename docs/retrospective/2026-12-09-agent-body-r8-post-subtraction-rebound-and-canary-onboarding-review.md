# 第 8 轮终局复盘：减法反弹警报、入门断链与外部 Canary 冷启动校准（R8）

> **复盘基准**：`main@0bdaf81`（2026-12-09 21:43:50 +08:00） · 对比基线 `R7`（`4c08d31`，共 `14` 个提交，`137 files changed, +7403/-18688`）
> **当前发行与快照版本**：`v1.2.2`（Tag `1e5b54b`，发布包签名与 SBOM 全齐，本机安装二进制 `agent-body 1.2.2`） · 快照脚本 `retro_snapshot.py v4`
> **前序承接**：[R7 Post-GA 半接线与市场现实复盘](2026-12-08-agent-body-r7-post-ga-half-wired-m1-and-market-reality-review.md)
> **复盘时间**：2026-12-09 21:55（Asia/Shanghai）

---

## 一、基线判断与概率推演：工程执行力满分，但外部冷启动尚未过第一关

R7 之后约 30 小时内的工程执行速度堪称凶猛：团队先在 48 小时红线内完成 `R7-1` 供应链止血与 `v1.2.1`（`2f78c60`）发版，修复了 `RUSTSEC-2026-0650` 并补全了 `issue_approval_token`、`flush_audit_outbox` 与持久化 `fencing_token`；随后紧接着兑现了 `R7-T4` 物理删除 `src/audit/eagle`（`b01af04`，一口气砍掉 `18,262` 行仓库代码，将四棵 Rust 树总行数压到阶段谷底 `140,982L`），完成 `R7-T3` M1 收口、公开可复核的 `docs/eval/` 评测档案并推送 `v1.2.2`（`1e5b54b`）。

但如果摘掉“自我感动滤镜”，拿 **确定性事实快照 v4**、**本机运行库** 和 **GitHub 实时外部信号** 做冷酷对账，本轮复盘得出三个刺耳却必须正视的核心定性：

1. **减法刚见谷底就破戒反弹**：在 `b01af04` 刚把 Rust 四棵树压到 `140,982L` 后仅十余小时，在**外部真实反馈依然为 0** 的前提下，团队又连续提交 `f88da75`（`+1,526/-106`）与 `f1ef9a6`（`+1,698/-79`）引入 `RecallReceipt v1`、`ContinuityCapsule` 契约与修改链治理解药，把四棵 Rust 树拉回 `143,786L`（**谷底净反弹 `+2,804L`**，直接击穿 R7 设定的单周 `+1,000L` 膨胀红线）；紧接着 `0bdaf81` 又新增 `965` 行 Python 测试与汇总脚本去统计 `0` 个外部 Canary Issue——这是典型的**“用造新工具和元基建来逃避零用户焦虑”**。
2. **外部 Canary 第一分钟就会撞墙报错（P0 入门断链）**：作为向外部开发者开放 30 天实测的官方入口，[`docs/eval/CANARY-30D.md`](../eval/CANARY-30D.md#L39) 与 [`docs/eval/CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md#L37) 在“Quick Setup”里白纸黑字指示新手运行 `agent-body init --profile core`；但无论源码 `src/cli_args.rs` 还是已发布的 `agent-body 1.2.2` 二进制，根本不存在 `init` 子命令，直接报错 `error: unrecognized subcommand 'init'` 退出。更割裂的是，即便新手绕过 `init` 启动了默认 `core` 档 MCP，`compact_core_schema` 又把 `v1.2.2` 重点宣传的 `include_receipt` / `supersedes_id` / `expected_version` / `retire_id` / `history_id` 等 **8 项近期 M2 治理参数全部裁剪隐藏**。
3. **市场现实纹丝不动，供应链尚算健康但收尾欠账仍在**：截至 `2026-12-09 21:54 CST`，仓库 GitHub 指标仍停留在 **`21 Stars / 3 Forks / 0 Open Issues / 0 历史总 Issue / 0 外部 PR`**；4 个已发布 Release（`v1.2.0-rc1`、`v1.2.0`、`v1.2.1`、`v1.2.2`）扣除 `.sig` 自动化校验基线下载后的估算真实 tarball 净下载累计仅 **`~7` 次**。CI 方面，`v1.2.2@1e5b54b` 的 CI 与 Release 链均已全绿，HEAD 提交 `0bdaf81` 的 `Run 48315675838` 在 `21:54:45+08:00` 处于 `in_progress`（`ubuntu-latest`、RustSec、PostgreSQL 18、Release Benchmark、WebUI Playwright E2E 均已通过，`ubuntu-24.04-arm` 与 `macos-latest` 仍在运行）。

### 30 天（`2027-01-08` 截止）与 90 天概率性判断

- **前提假设 A（立即纠偏口径）**：`R8-1` 在 48 小时内修掉 `init` 幽灵命令与“5 分钟首跑闭环”，停止在无外部需求下往 `src/` 加新概念，并由创始人亲自通过社群定向邀约 `3~5` 名非创始人开发者完成至少 `3` 份真实环境 Canary 报告（不限好评或吐槽）。
- **前提假设 B（惯性延续口径）**：继续维持当前节奏——内部反复对齐文档、给 `0` 条外部反馈造更多统计/评估脚本、在零真实用户反馈下继续引入学术/竞品启发特性。

| 推演情景 | 30 天窗口末（`2027-01-08`）概率（假设 A / 假设 B） | 90 天终局判定指标与边界 | 反证/翻盘触发信号 |
|---|---|---|---|
| **情景 1：跨过冷启动，形成“工作站+小团队高粘性套件”** | `35%` / `< 8%` | `external_canary_issues >= 5`、至少 `3` 名独立外部用户连续使用 `>= 7` 天、外部归因净 Token 节省与零毁库实证可复现 | 上线简洁真实 3 条命令安装卡后 14 天内出现首例非作者提交的独立排障或 eval 报告 |
| **情景 2：作者自用极佳，但公共开源零外部采用** | `55%` / `72%` | 本机 `body.db` 健康运转（当前 `228.72 MiB`、记忆自动归档 `1,435` 条仅保留 `16` 条高权活跃、审计事件 `18,633 == 18,633` 1:1 零漂移），但 GitHub 外部 PR/Issue 仍 `< 3` | 到 `2027-01-08` 外部 Canary 报告 `< 3` 份，触发 R7-3/R8 止损线：**主动收敛为个人/小团队可控工作站核心，永久冻结外部扩张型抽象** |
| **情景 3：代码与概念重新失控膨胀，被维护税拖垮** | `10%` / `20%` | Rust 总行数重回 `150k+`，`kernel/`/`contrib/`/`distributions/` 长期冻结僵尸代码（`26,986L`）与新版快速特性持续叠加 | 若连续两周未遵守“新增特性必须配对删除等价旧复杂度 ADR”门禁 |

---

## 二、R7 承诺兑现审计（Delta Audit）：从“硬承诺兑现”到“表面闭环下的漏网”

对照 [R7 复盘](2026-12-08-agent-body-r7-post-ga-half-wired-m1-and-market-reality-review.md) 设定的 R7-1 / R7-2 / R7-3 与唯一活跃路线图，逐项核查过去 14 个提交的真实闭环状态：

| R7 承诺项 | 兑现定级 | 源码 / 运行态实证 | 本轮新暴露的残余缝隙 |
|---|---|---|---|
| **R7-T1：RustSec 红灯修复 & `v1.2.1` 发布** | **真闭环 ✅** | `72807e6` 升级并锁定依赖，`2f78c60` 打标发布 `v1.2.1`，`Run 48315675838` `Supply-Chain Security Audit (RustSec)` 实测绿灯 | `docs/releases/v1.2.1.md` 底部勾选清单仍遗留 `- [ ] 待执行：...` 幽灵文本 |
| **R7-T2：半接线补齐（Approval / Outbox / 持久 Fencing）** | **主干闭环 ⚠️ · CLI 存在写旁路** | `issue_approval_token` 已有 `2` 个生产调用点、`flush_audit_outbox` 有 `3` 个生产调度点；进程内 `NEXT_FENCING_TOKEN` 已消除，持久化序列接入 SQLite/DuckDB/PG；MCP `body_asset_register`（[`core_handlers.rs:265`](../../src/api/mcp_tools/core_handlers.rs#L265)）与 Web `/api/v1/assets`（[`core_endpoints.rs:255`](../../src/web/parity_api/core_endpoints.rs#L255)）均调用 `guard_resource_write_store`，MCP/Web 释放均校验 `fencing_token` | **CLI 写旁路未封口**：v3 快照粗粒度统计了 `44` 处 `fencing_token` 文本命中而制造了高覆盖错觉；v4 拆分后实为 `2` 写守卫 + `2` 释放校验，而 CLI `AssetCommands::Register`（[`asset_links.rs:157-178`](../../src/cli_handlers/asset_links.rs#L157-L178)）仍直接写 `storage.upsert_asset(&record)`，**绕过独占文件锁守卫** |
| **R7-T4：按 Eagle ADR 物理切除 `src/audit/eagle`** | **真闭环 ✅** | `b01af04` 删除 61 个文件共 `18,262` 行，`src/audit/eagle` 降为 `0L`，`eagle_default_enabled=false` | 与之相伴的是 `src/` 在紧接着 `20` 小时内反弹 `+2,804L`；且同属落日候选的 `kernel/`（`11,207L`）、`contrib/`（`13,393L`）、`distributions/`（`2,386L`）仍原封不动占总 Rust 代码的 `18.8%` |
| **R7-T3：M1 收口（Fail-Closed DNS & `dev` Profile）** | **真闭环 ✅** | `855c896` 将非 `localhost` DNS 解析改严为 fail-closed，并为 `Dev` 档收窄 `DEV_BODY_STATE_ACTIONS`（`10` 动作） | 无新缺口；M1 唯一未勾选只剩“独立第三方安全审计” |
| **R7-2 / M2 公开评测归档 & 睡眠整理接线** | **部分闭环 ⚠️** | `b7ed46d` 落地 `docs/eval/` 6 份公开可复核档案；`SleepCompactionOrchestrator` 已真正在 `daemon/scheduler.rs:148`、CLI、Web、MCP 4 端 `24` 处接入 | `core` 档（默认向外部推荐的档位）通过 `core_allowed_properties` 隐藏了 `v1.2.2` 刚加入的 8 个高频 M2 治理解药参数；`tests/real_tasks/tasks.json` 的运行态记录仍未留在本地目录（`eval_run_files_count = 0`） |
| **R7-T5：30 天外部 Canary 启动与冷启动验证** | **受阻 🔴** | `4470d76`、`1e5b54b`、`0bdaf81` 补充了招募公告与自动统计脚本 | **入门首条核心命令报错**：[`CANARY-30D.md:39`](../eval/CANARY-30D.md#L39) 与 [`CANARY-RECRUITMENT.md:37`](../eval/CANARY-RECRUITMENT.md#L37) 指示执行 `agent-body init --profile core` 失败；真实外部 Issue / PR 至今为 **`0`** |

---

## 三、以终为始：从“GDP 主力生产力”倒推，为什么现在依然卡在最后一米

回到项目诞生的原点：如果终局是 **Agent 成为数字/物理世界 GDP 的主要生产力**，那么 Agent 本体扮演的不是“锦上添花的插件包”，而是类比于企业里让新员工第 1 天就能合规上岗的 **宿主机数字工作台、组织记忆库、并发交通警察与准入审计官**。

在本机长期狗食法运行下，这套设计的内功已经见效：实测 `~/.agent-body/body.db` 稳定维持在 `228.72 MiB`（纳管 `22,119` 项资产、其中 `21,365` 活跃），记忆系统经过 `SleepCompactionOrchestrator` 代谢后仅保留 `16` 条高权 `active` 记忆（累计命中 `12` 次、含 `2` 条冲突标记），而将 `1,435` 条低价值陈旧记忆沉降为 `archived` 防止上下文污染；`audit_events` 与 `kernel_event_log (stream='audit')` 保持 `18,633 == 18,633` 严格 1:1 对账。**这证明 Agent Body 对创始人本人已经是一套可信赖的生产力操作系统。**

但从“我自己用得极爽”切换到“推动千千万万外部 Agent 落地生产环节”，用**产品正反推**立刻能看清卡点在哪里：

- **正推现状**：创始人本身是极强工程执行者 + 架构洁癖者，看到行业新概念（`RecallReceipt`、`ContinuityCapsule`、多级修订链、Canary 统计）就迅速把它实现成优雅、高测试覆盖率（`744` 测试通过）的 Rust 模块并立刻写进发行说明。
- **反推外部开发者视角**：一个慕名而来的外部研发或独立开发者，点开 `CANARY-RECRUITMENT.md` 或 `CANARY-30D.md`，只需要解决**三个极其朴素的问题**：① 我复制粘贴前 3 条命令，3 分钟内能不能把本体 + MCP + Hook 接进我的 Claude Code / Cursor / Antigravity 而不报错？② 接进去之后，今天干活省了多少 Token、少踩了多少坑，我能不能一眼看见？③ 出错时怎么安全回滚或卸载？
- **合并洞察（核心 Gap）**：当前项目供给侧已经严重“过剩”到了 `L2/L3` 治理细节与 `27` 模块、`43` 工具、`64` SPI、`14.4` 万行 Rust，**但外部需求侧连最基础的“第 1 分钟 `init` 体验与即插即用闭环”都没有走通**。内部“加能力 -> 写文档 -> 造评估工具”的飞轮越转越快，外部“装上 -> 跑通 -> 留下来 -> 提 Issue”的飞轮却还没啮合第一颗齿。

---

## 四、四视角深度交叉质证与 12 大反模式、P0/P1/P2 问题总账

### 4.1 四个角色的核心质证

1. **CEO（商业真需求与止损视角）**：
   过去一天半完成了 `v1.2.1` 和 `v1.2.2` 两次高质量发行，技术纪律令人敬佩；但在商业侧，“先于用户造生态工具”的惯性依然明显——当 GitHub 外部 Issue 和 PR 仍双双挂零、净 tarball 下载估计仅 `~7` 次时，团队花时间写了近千行 `canary_feedback_tally.py` 来为尚未到来的反馈做自动化分类与红绿灯判决。**必须明确：未来 30 天到 `2027-01-08`，任何不能直接促成“前 5 个真实外部开发者成功装上并跑完一周工作”的代码提交，ROI 均为零甚至为负。**
2. **产品经理（5 分钟冷启动与认知一致性视角）**：
   有两个隐形体验炸弹必须立刻拆掉：其一，两份最重要的外部招募与实操指引写了根本不存在的 `agent-body init --profile core`，新用户按文档复制即崩溃；其二，系统默认以省 Token 的 `core` 档运行（只开 `10` 个工具、`body_state` 仅 `6` 动作），但 `core_allowed_properties` 恰好过滤了刚刚在 `v1.2.2` 发版说明和代码里大书特书的 `include_receipt`、`supersedes_id`、`expected_version`、`retire_id`、`history_id`——这意味着默认配置的新用户**根本感知不到 `v1.2.2` 的主推卖点**，要么补全核心必需参数并修正指引切换方式，要么诚实说明边界。
3. **架构师（减法纪律与代码版图视角）**：
   物理切除 Eagle（`-18,262L`）证明我们**有能力动大手术**；但刚跌到 `140,982L` 就一天反弹回 `143,786L`（`+2,804L`），说明缺乏面向仓库级别的“**新增净行与减法配额联动卡点**”。更值得注意的是那 `26,986` 行长期旁置代码：`kernel/`（`11,207L`）、`contrib/`（`13,393L`）、`distributions/`（`2,386L`）占整个 Rust 仓近五分之一，却和旗舰 MCP 生产热路径（`mcp_l2_uses_body_kernel = False`）持续脱钩；此外，`fencing_token` 在旧快照中被粗糙匹配统计成 `44` 处，掩盖了 CLI `asset register` 没有加 `guard_resource_write_store` 的实质旁路。
4. **开发者（工程契约与多端一致性视角）**：
   `cargo` 工程内 `tests/` 与门禁已经足够硬朗（`744` 测、`verify-tooling` 21/21 全过、`evolution-check` 零漂移），但在**产品链路边界**还存在典型“各写各的”惯性：写保护锁在 MCP 和 Web 端都接好了 `guard_resource_write_store`，唯独 CLI `AssetCommands::Register`（[`asset_links.rs:157-178`](../../src/cli_handlers/asset_links.rs#L157-L178)）还在直写数据库；发布流完成后，[`docs/releases/v1.2.1.md`](../releases/v1.2.1.md) 和 [`v1.2.2.md`](../releases/v1.2.2.md) 仍留着发版前的 `- [ ] 待执行` 清单，[`roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md) 顶栏也依然挂着“待推 tag”过时状态——本次已由 `retro_snapshot.py v4` 永久固化为机器审计告警，不再靠人肉眼发现。

### 4.2 12 大反模式排查与 P0 / P1 / P2 问题总账

对照 `SKILL.md` v4 升级后的 **12 大反模式** 扫描，本轮命中 **#4 隐性反弹 / #10 文档陈旧账本 / #11 减法后反弹与零用户元工具逃避 / #12 幽灵入门命令与发版后陈旧账本**，以及部分 **#9 跨入口半旁路（CLI）**，其余 #1/#2/#3/#5/#6/#7/#8 均已受控或处于绿灯状态。具体分级缺陷台账如下：

| 级别 | 编号与问题 | 精确证据位置 | 影响半径 | 收口去向 |
|---|---|---|---|---|
| **P0** | **外部 Canary 入门指令包含幽灵子命令 `agent-body init`** | [`CANARY-30D.md:39`](../eval/CANARY-30D.md#L39)、[`CANARY-RECRUITMENT.md:37`](../eval/CANARY-RECRUITMENT.md#L37)；[`cli_args.rs:15`](../../src/cli_args.rs#L15) 枚举无 `Init`；实测 `agent-body init --profile core` 退出码 `2/1` 报错 | 所有首次按公告冷启动尝试本体的外部用户，第一分钟即流产 | **R8-1** |
| **P0** | **减法后即刻反弹 `+2,804L` 且在外部零反馈期堆砌元工具** | `b01af04`（`140,982L`）-> `f88da75`（`+1,526L`）-> `f1ef9a6`（`+1,698L`）-> `143,786L`，叠加 `0bdaf81`（`+965L` Python 计票器）；同期外部 Issue=`0`、PR=`0` | 触发既有“单周净增超 1,000 行”止损红线；稀释聚焦外部转化的注意力 | **R8-1 冻结 / R8-3** |
| **P1** | **CLI `asset register` 绕过独占协作锁写保护** | MCP [`core_handlers.rs:265`](../../src/api/mcp_tools/core_handlers.rs#L265) 与 Web [`core_endpoints.rs:255`](../../src/web/parity_api/core_endpoints.rs#L255) 均调用 `guard_resource_write_store`；CLI [`asset_links.rs:157-178`](../../src/cli_handlers/asset_links.rs#L157-L178) 直接调用 `storage.upsert_asset(&record)` | 多 Agent 并发时若某一 Agent 通过 CLI 脚本登记/改写资产元数据，可无视活动独占文件锁覆盖写入 | **R8-1** |
| **P1** | **默认 `core` 档隐藏 8 项近期宣传的 M2 治理解药参数** | [`mcp_schemas.rs:105-128,141-178`](../../src/api/mcp_schemas.rs#L105-L178) 过滤了 `body_brief.include_receipt`、`body_memory_search.include_receipt`、`body_memory_add.supersedes_id`/`expected_version`、`body_state.retire_id`/`history_id`/`expected_version`/`include_receipt` | 外部默认使用 `core` 档无法直接使用轻量记忆修订与召回因果收据，文档/体验与默认配置发生预期错位 | **R8-1（文档校准或按需透出轻量参数）** |
| **P1** | **发版说明与路线图停留在“未发布”陈旧幻觉** | [`v1.2.1.md:76`](../releases/v1.2.1.md#L76)、[`v1.2.2.md:85`](../releases/v1.2.2.md#L85) 仍含 `- [ ] 待执行 / 待 push`；路线图顶栏、`## 六`（仍写 R6）及 `## 七`（仍写 M0 W1-W8）三处触发 split-brain | 第三方阅读者分不清当前到底发布到哪一版、M0 究竟结束没有 | **R8 文档同步已在本轮修正路线图，release note 交 R8-1** |
| **P2** | **长期旁置树 `26,986L` 落日期未定（`kernel`/`contrib`/`distributions`）** | `kernel=11,207L` + `contrib=13,393L` + `distributions=2,386L`，占全部 Rust LOC 的 `18.8%`，`mcp_l2_uses_body_kernel = False` | 持续承担双轨升级心智、RustSec 依赖面与未来 `make verify-release` 审计半径 | **R8-3** |

---

## 五、终局 GAP 矩阵与当前主要矛盾

| 终局能力域 | 现状实绩（`v1.2.2`） | 终局要求 | 核心 GAP 与量化卡点 | 填平杠杆（R8） |
|---|---|---|---|---|
| **外部 5 分钟零阻力上岗** | 文档引用失效命令 `agent-body init`；外部 Issue=`0`、PR=`0`、净下载 `~7` | 任意外部开发机 3 条真实命令 5 分钟接通 MCP+Hooks 并看到可观测收益 | 幽灵命令清零（`0`）、外测首通成功率 `100%` | 修正入驻指引 + 增加 `agent-body init` 或纯真命令一键引导流 + 定向招募实测 |
| **端到端一致的并发护栏** | MCP/Web 已闭合 `guard_resource_write_store`，CLI 旁路未封 | 无论经由 MCP、Web 还是 CLI 操作受锁资产均受同构 Fencing 约束 | CLI/Web/MCP 三端写锁覆盖率 `100%` | 为 CLI `asset register` 补接 `guard_resource_write_store` + `--fencing-token` 并配负测 |
| **受控膨胀与架构减法纪律** | Eagle 刚删完 `-13.9kL`，20 小时内反弹 `+2,804L`；旁置三树占 `18.8%` | 净增功能严格受真实用户问题驱动，冻结区按落日裁决出清 | 谷底反弹 `< +500L/双周`（无新增外部 Issue 则硬冻结 `src/` 新特性） | 启动“需求冻结闸 + R8-3 三树去留裁决 ADR” |

**当前主要矛盾**：已不再是“本体内在功能够不够强”（记忆淘汰、1:1 审计、Fencing 核心和跨端 Parity 已经非常扎实），而是**“零摩擦外部首跑转化与功能自发膨胀失控之间的矛盾”**。如果不先用“真命令行 + 极简 5 分钟体验”换回至少 3~5 份真实外人反馈，继续在无人区里增加精妙治理概念，只会让产品离真实世界越来越远。

---

## 六、严格门控的 R8 三段可执行计划与止损红线

> **三条硬红线（任意一条触及立即阻断后继阶段）**：
> 1. **零外部真实需求期功能冻结线**：在 `onboarding_cli_ghost_commands == 0` 且收到至少 **`3` 份外部独立 Canary 报告**（或完成 5 分钟冷启动闭环）前，**严禁在 `src/` 新增任何概念特性或大型 PR**（仅允许 P0/P1 安全/一致性修补、CLI 入门纠偏及减法代码）。
> 2. **谷底反弹熔断线**：以阶段谷底为锚点（由 `retro_snapshot.py v4` 跟踪 `rebound_from_min_lines`），连续双周未经批准的新特性净反弹超过 **`+1,000L`** 即由复盘红牌叫停。
> 3. **`2027-01-08` 外测止损转轨线**：30 天 Canary 窗口到期时，若独立外部使用者/Issue 仍 `< 3` 且缺乏实质贡献者，正式终止“通用大众开源底座”叙事与多平台大发行投入，专注收敛为 **“个人与极小团队零配置工作站代理套件”**，并裁剪 `distributions/` 与多端发行维持成本。

### R8 三段门控队列（Sprint `R8-1` → `R8-2` → `R8-3`）

| 编号 | 所属阶段 | 精确范围 | 严格退出验收标准（Exit Gate） |
|---|---|---|---|
| **R8-T1** | **R8-1（72h · P0 入门修补与三端锁对齐）** | ① 修复 [`CANARY-30D.md`](../eval/CANARY-30D.md) / [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md) 中的 `agent-body init` 幽灵命令（要么在 [`cli_args.rs`](../../src/cli_args.rs) 实现轻量一键 `init` 子命令串联 `preflight` + `hooks generate` + `runtime-mode`，要么全量改为已验证子命令并用安装器 CI 做黑盒真机冷启动测试）；② 为 [`asset_links.rs`](../../src/cli_handlers/asset_links.rs#L157-L178) `AssetCommands::Register` 接入 `guard_resource_write_store` 并增加 CLI 互斥负测；③ 清理 [`v1.2.1.md`](../releases/v1.2.1.md) / [`v1.2.2.md`](../releases/v1.2.2.md) 过时 `待执行` 条目。 | `onboarding_cli_ghost_commands == 0`、`fencing_token_cli_asset_register_guarded == true`、`release_note_staleness_warnings == 0`；一条新容器黑盒冷启动脚本（从下载二进制到 `mcp`/`brief` 返回）实跑通过。 |
| **R8-T2** | **R8-1（1 周 · Core 默认体验与宣发一致性校准）** | 裁决 `core` 档面对 `v1.2.2` M2 参数（`include_receipt`、`supersedes_id`、`retire_id` 等）的策略：要么只给真实用得上的最小参数子集放行并守住 `< 3.5 KB` Core Schema 上限，要么明确标注这些高阶修订参数仅在 `dev` 档启用并补充一行切换指引，消除文档承诺与默认体验割裂。 | `retro_snapshot.py v4` 校验确认或说明闭环，无未披露的默认档隐匿参数。 |
| **R8-T3** | **R8-2（至 `2027-01-08` · 真实外部冷启动验证）** | 停止内部造评/造脚本，面向真实场景完成 `3~5` 个独立外部用户/开发者的 5 分钟冷启动接入实测，记录真实踩坑点（哪怕是安装失败、太复杂或某功能没用），并使用 `canary_feedback_tally.py` 公开汇总决策。 | 至 `2027-01-08` 形成至少 `3` 个真实独立外部用户提交的实证工单或可核查反馈，否则触发红线 3 转轨收缩。 |
| **R8-T4** | **R8-3（30~60 天 · 冻结三树落日裁决）** | 对长期不参与默认热路径的 `kernel/`（`11,207L`）、`contrib/`（`13,393L`）、`distributions/`（`2,386L`）共计 `26,986L` 逐棵下达去留 ADR：决定哪些合并进主库核心、哪些作为独立可选插件拆出主仓或物理清理（参考 Eagle ADR 范式）。 | 至少完成 `2` 棵冻结树的架构去留裁决，目标净卸除 `>= 8,000L` 非默认热路径历史维护债。 |

---

## 七、实操验证账本、待拍板决策与 R9 触发条件

### 7.1 本轮真实核验记录（2026-12-09 21:54 UTC+8）

1. **快照与工具测试**：`python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github`（`v4` schema）运行通过；`make verify-tooling` **21/21 通过（4.135s）**；`make evolution-check`、`make citizen-audit`、`python3 scripts/code_hygiene.py` 均会在最终收尾门禁中逐项过门。
2. **CLI 冷启动证伪实测**：本机已安装 `agent-body 1.2.2` 执行 `agent-body init --profile core` 直接报错：`error: unrecognized subcommand 'init'`，实证 [`CANARY-30D.md:39`](../eval/CANARY-30D.md#L39) 失效。
3. **本机活体库聚合健康度（只读脱敏）**：`~/.agent-body/body.db` 体积 `228.72 MiB`；`assets` 总计 `22,119`（活跃 `21,365`）；`memories` 活跃 `16` 条（`SUM(access_count)=12`，含 `2` 条非空 `contradiction_refs`）、已归档 `1,435` 条（`SUM(access_count)=14`，`0` 冲突）；`audit_events` 与 `kernel_event_log (stream='audit')` 为 `18,633 == 18,633` 精确一致。
4. **GitHub 实时轨迹与 `Run 48315675838` 实况（`2026-12-09T21:54:45+08:00`）**：
   - `21 Stars / 3 Forks / 0 Open Issues / 0 历史总 Issue / 0 外部 PR`；4 个 Release 扣重后估测真实 tarball 净下载 **`~7` 次**（`v1.2.1 linux-x86_64` 超出 `.sig` 基线 `4` 次、`v1.2.0 linux-x86_64` 超出 `3` 次、`v1.2.2` 暂为 `0`）。
   - `v1.2.2@1e5b54b` CI Run `48295395896` 与 Release Run `48293153771` 均 `completed/success`；当前 `HEAD` (`0bdaf81`) 的 Run `48315675838` 仍在 `in_progress`：已完成 `ubuntu-latest`、RustSec、PG18、Release Benchmark、WebUI Playwright E2E（均 `success`）及 `Relate`（`skipped`），`ubuntu-24.04-arm` 与 `macos-latest` 尚待收口。

### 7.2 需 Founder 拍板的 3 个关键选择

1. **`agent-body init` 幽灵命令怎么修？**
   - **方案 A**：只改文档，将 `CANARY-30D.md` 与 `CANARY-RECRUITMENT.md` 替换成现有 `preflight` + `hooks generate` + `runtime-mode` 命令组合（零代码风险，30 分钟可出补丁）。
   - **方案 B（推荐）**：实现一个极薄（`< 120L`）的真实 `agent-body init [--profile core|dev] [--client ...]` 一键向导命令串联这 3 步检查与配置落地，同时改好文档并配合容器冷启动黑盒回归（兼顾“宣传体验一致性”与外部极低门槛，只是必须严控仅限 `cli_handlers` 薄串联且不新增抽象）。
2. **默认 `core` 档隐藏 8 个 M2 治理解药参数怎么裁决？**
   - **方案 A**：保持 `core` 严格 `< 3.5 KB` 与极简 `12` 字段不动，在所有推广和文档中明确告知需要“记忆修订链与召回收据”时切到 `--mcp-profile dev`。
   - **方案 B（推荐）**：评估 `body_memory_add.supersedes_id` 与 `body_brief.include_receipt` 两项零破坏轻量参数放行回 `core` 的字节增量（测算可控在几十字节内），其余写重型参数留给 `dev`/`ops`，让默认用户零切换就能摸到 M2 核心新价值。
3. **`26,986L` 冻结三树何时动刀？**
   - **方案 A**：R8-1/R8-2 期间严格先不动它们，集中 100% 精力攻破“3~5 个外部真实用户实测”，到 `R8-3`（30 天后）视外测转轨结果统一决定“随开源扩张保留升级”还是“随轻量工作站战略收敛直接清理/剥离”。（**推荐方案 A**——先解决外部有没有人用，再决定保留或大刀阔斧卸债，避免在零市场验证期再次陷入高强度内耗重构。）

### 7.3 R9 自动触发条件

满足以下任一条件立即启动 **R9 复盘**：
1. `2027-01-08` 30 天 Canary 窗口截止，执行最终 Go / Pivot（转轨收缩）裁决；
2. 收到首份（或累计 `3` 份）外部独立用户提交的 GitHub Issue / Canary 报告；
3. 任意连续 `7` 天内四棵 Rust 树谷底净反弹再度超过 `+1,000L` 或出现 Post-GA CI 红灯 / RustSec 告警。

---

## 八、精确信源与代码索引

- [`skills/agent-body-retrospective/scripts/retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py)（v4 确定性事实快照）
- [`skills/agent-body-retrospective/SKILL.md`](../../skills/agent-body-retrospective/SKILL.md)（v4 复盘方法论与 12 大反模式）
- [`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)（R8 重校准唯一活跃路线图）
- [`src/cli_args.rs`](../../src/cli_args.rs#L15) & [`src/cli_handlers/asset_links.rs`](../../src/cli_handlers/asset_links.rs#L157-L178)（CLI `Commands` 无 `Init` 及 `AssetCommands::Register` 未接入写锁守卫）
- [`src/api/mcp_tools/core_handlers.rs`](../../src/api/mcp_tools/core_handlers.rs#L265) & [`src/web/parity_api/core_endpoints.rs`](../../src/web/parity_api/core_endpoints.rs#L255)（MCP/Web `guard_resource_write_store` 实装）
- [`src/api/mcp_tools/infra_handlers.rs`](../../src/api/mcp_tools/infra_handlers.rs#L377) & [`src/web/locks_api.rs`](../../src/web/locks_api.rs#L385)（MCP/Web 释放端 `fencing_token` 校验）
- [`src/api/mcp_schemas.rs`](../../src/api/mcp_schemas.rs#L105-L178)（`core_allowed_properties` 与 `compact_core_schema` 裁剪逻辑）
- [`src/daemon/scheduler.rs`](../../src/daemon/scheduler.rs#L148) & [`src/memory/sleep_compaction.rs`](../../src/memory/sleep_compaction.rs)（`SleepCompactionOrchestrator` 4 端生产接入）
- [`docs/eval/CANARY-30D.md`](../eval/CANARY-30D.md#L39)、[`docs/eval/CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md#L37)、[`docs/releases/v1.2.1.md`](../releases/v1.2.1.md#L76)、[`docs/releases/v1.2.2.md`](../releases/v1.2.2.md#L85)（入门幽灵指令与已发布清单陈旧处）
