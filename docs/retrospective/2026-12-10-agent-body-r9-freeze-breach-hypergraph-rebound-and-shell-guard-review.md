# 第 9 轮终局复盘：冻结破戒、超图写放大反弹与外测冷启动审计（R9）

> **复盘基准**：`main@34a838e`（`2026-12-10 23:41:23 +08:00`） · 对照基线 [R8 复盘](2026-12-09-agent-body-r8-post-subtraction-rebound-and-canary-onboarding-review.md)（`0bdaf812d562`，26 小时内 `12` 个提交、`122 files changed, +15,839 / -935`）  
> **当前发行与工具链**：线上 GA [`v1.2.3`](../releases/v1.2.3.md)（`337f5c0`），本机运行态二进制 `agent-body 1.2.3`；快照脚本已升级至 `retro_snapshot.py v5`  
> **实时外部与 CI 快照（`2026-12-10 23:57:40 +08:00`）**：`21 Stars / 3 Forks / 0 Open Issues / 0 历史总 Issue / 0 外部 PR`、去重签名基线后全版本估算 tarball 净下载 `19` 次（`v1.2.3:+10`，含本机隔离安装验收）；`v1.2.3` 之后连续 `3` 轮 `main` CI 失败（`923cda0` 全平台 `quality-gate` 失败、`66e6fa2` 与 HEAD `34a838e` 均因 `macos-latest` `cancelled` 致发布打包跳过）  
> **复盘时间**：2026-12-10 23:58（Asia/Shanghai）

---

## 一、开篇定性：刚封住前门冷启动，5 小时后就在后院撕毁了冻结契约

过去 26 小时，这支队伍同时展示了它**最强的一面**与**最危险的一面**。

先看强的一面。R8 指出的 P0 入门断链、CLI 写锁旁路与文档陈旧问题，在几小时内就被干脆利落地抹平：`10c4554` 补齐薄封装 `agent-body init` 与 CLI `asset register` 写守卫（`write_guards=3/3`），`core` 档以 `3,299 B` 放行轻量修订与回执参数；`8490025` 与 `513f218` 落地 `scripts/install.sh` 实测、客户端配置片段与 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md)；`337f5c0` 签发 [`v1.2.3`](../releases/v1.2.3.md) 并完成 40 份资产独立验货；随后的 `923cda0`、`66e6fa2` 与 `34a838e` 又连续打掉 Issues 04–17（跨会话锁租约续期、PreToolUse 硬阻断、`body_state locks`、空会话代谢洁净、构建缓存体检与 Claude Hook 提示）。从工程交付角度看，第一分钟上手流和真狗粮痛点确实收敛了。

但紧接着发生了自项目启动以来最值得警惕的纪律溃堤。`2026-12-10 15:07 CST`，`e76237c` 才刚刚把 [`adr-mirix2-deterministic-memory-borrowing.md`](../design_doc/adr-mirix2-deterministic-memory-borrowing.md) 写进仓库——明确承诺“**先冻结储备，待 `2027-01-08` 外部 Canary 窗口收敛后按门禁评估解冻，坚持 0 新表、0 新 SPI、写入 P95 增量 `<= +15%`、Track 3 `uncached <= -30%`**”。仅过了 **5 小时 35 分钟**，`bdbc297`（`20:42 CST`）就以 `+7,338 / -188`（41 个文件）强行落地了 N 元双时态超图与 AutoDream：在 SQLite / PostgreSQL / DuckDB 三套后端上同步新增 `4` 张表（总表数 `29 -> 33`）与 `FactFrameStore` `16` 个 trait 方法，并直接接进了 [`src/memory/mod.rs:290-299`](../../src/memory/mod.rs#L290-L299) 的写入热路径和 [`src/memory/hybrid.rs:231-238`](../../src/memory/hybrid.rs#L231-L238) 的检索热路径。

更刺眼的是自家基准报告 [`hypergraph-option-b-bench.md`](../eval/hypergraph-option-b-bench.md) 直接证伪了这次合入：SQLite 默认写入 P95 放大 **`2.63x–2.65x`**，PG18 写入 P95 放大 **`2.96x`（`+15.347 ms`）**，比 ADR 自定红线 `<= +15%` 超出十倍以上；而在 `N=2000` 混合检索上，`Hybrid + Hypergraph` 相对 `Hybrid Baseline` 的 `Top-1 / R@5 / MRR` 为 **`80% / 100% / 0.900` 对 `80% / 100% / 0.900`（零准确度增量）**，却把 PG18 检索 P95 从 `38.73 ms` 拖慢 **3.7 倍** 至 `144.34 ms`。四棵 Rust 树总行数随之暴涨至 **`155,240L`**（较 R8 反弹 `+11,454L`，较 `b01af04` 物理删 Eagle 后的谷底 `140,982L` 累计反弹 **`+14,258L`**，甚至超过了删 Eagle 前的 R7 峰值 `153,426L`）。而在此期间，外部 GitHub Issue 与 PR 依然双双为 **`0`**。

用**概率论与第一性原理**看未来 29 天（截至 `2027-01-08`）及 90 天走向，前提边界写死如下：
- **止血执行前提**：72 小时内给超图加上默认关闭的配置开关并修平 `main` CI，随后到 `2027-01-08` 严格零功能新增，创始人按 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 完成定向外推；
- **惯性失控前提**：继续在 0 外部用户牵引下给重型内部子系统加码，把三后端维护税与解析器膨胀越滚越大。

| 情景推演（`2026-12-10` 起算） | 30 天末（`2027-01-08`，剩 29 天）概率 | 90 天终局判准与成立边界 | 关键反证 / 翻盘信号 |
|---|---|---|---|
| **A：止血后拿下首批 3~5 位真实外部 Canary，验证工作站/小团队控制面闭环** | **20–30%**（较 R8 `35%` 下调，因外推窗口已开始消耗且纪律再次破戒） | 外部独立 Canary `>= 3`、至少 `3` 人持续使用 `>= 7` 天、默认热路径零写放大回退 | `v1.2.4`（或现有 `v1.2.3`）外推帖发出 10 天内产生首位非作者故障/试用 Issue |
| **B：内部狗食自用极稳，但公共开源零外部牵引，最终转轨收敛** | **50–60%** | 宿主机 `body.db` 稳健增长且审计 `1:1`，但 `2027-01-08` 外部真实反馈 `< 3`，触发**向个人/极小团队可控工作站内核收缩**，裁撤三发行版与重型图谱 | 截止 `2027-01-08` 仍 `external_canary_issues < 3` |
| **C：多端同步税与正则/超图复杂性反噬，工程停滞** | **20–25%**（较 R8 翻倍警示） | 有效 SPI 突破 `130+` 仍在扩张、`shell_guard*.rs` 突破 `4,000L`、PG/SQLite/DuckDB 三端修复与 CI 排队长期带病 | 未能在 R9-T1 给超图与 `shell_guard` 下硬闸门 |

---

## 二、R8 → R9 账本核销：两股方向完全相反的力量

先把过去 12 个提交的账算清，不搞混账一刀切——同一轮 `+11,454L` 里，同时混着**真金白银的实战加固**和**不合时宜的重型扩张**。

### 2.1 R8 承诺逐项核销

| R8 承诺项 | 本轮结果 | 真实核验依据 |
|---|---|---|
| **R8-T1：修 `agent-body init`、CLI `asset register` Fencing、`v1.2.1/1.2.2` 清单** | **真闭环 ✅** | `10c4554` 落地 `Commands::Init` 与 CLI `write_guards=3/3`；`retro_snapshot.py v5` 实测 `onboarding_cli_ghost_commands=0`、`fencing_token_cli_asset_register_guarded=True`、`release_note_staleness_warnings=0` |
| **R8-T2：`core` 档 Schema `< 3.5 KB` 与轻量 M2 参数对齐** | **真闭环 ✅** | `10c4554` 放行 4 项轻量 M2 参数，后 `66e6fa2` 为防撞加入 `locks`（`body_state` `core` 升至 `7` 动作 / `18` 参数），整套 `core` Schema 仍在 `3.5 KB` 约束内 |
| **R8-1 附加：`v1.2.3` 正式发版与外推包** | **真闭环 ✅** | `337f5c0` 触发 `CI Run 48471085040` 与 `Release Run 48475387612` 全绿发布，40 份资产 `make verify-release` `4/4` 通过，[`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 已就绪 |
| **R8-T3：`2027-01-08` 前收齐 `>= 3` 外部 Canary** | **未破零 🔴（剩 29 天）** | GitHub 实测 `external_issues_all_time=0`、`external_prs_all_time=0`、`external_canary_issues=0`；全版本估算净下载 `19`（`v1.2.3:+10` 含本机安装验收） |
| **R8-T4：冻结三树 `26,986L` 落日减法** | **零推进 ⏸️** | `kernel=11,207L(28f)`、`contrib=13,393L(42f)`、`distributions=2,386L(9f)` 合计 `26,986L` 一行未删 |
| **R8 止损红线 #1/#2：零外部需求期冻结 `src/` 新概念 & 反弹 `< +1,000L`** | **严重击穿 ❌** | `bdbc297` 违反红线强上超图，`rebound_since_baseline=+11,454L`，相对后老鹰谷底 `140,982L@b01af04` 累计反弹 `+14,258L` |

### 2.2 把 `+11,454L` 拆开看：A 类实战护栏 vs. B 类过早重造轮子

1. **A 类（正资产，但带出“正则打地鼠”工程隐忧）**：`923cda0`（修复归档记忆提权、目录链接前缀聚合、`brief` 已装工具探测回退）、`66e6fa2`（`+2,989/-373`，Issues 04–11：壳守卫、会话级独占锁与 `PreToolUse` 硬阻断、`body_state locks`、空会话清理、被动 `access_count` 洁净、构建缓存体检）与 `34a838e`（`+3,169/-547`，Issues 12–17：锁租约续期 `lease.rs`、按会话隔离变更与 `SessionChangesStore`、bash/脚本旁路与多运行时端口嗅探）。这些全是长期跑真实多 Agent 任务撞出来的真痛点，实打实提升了宿主机防撞能力。但隐患在于 `src/hooks/shell_guard*.rs` 在连续两笔提交里膨胀到 4 个文件共 **`3,380L`**（`shell_guard.rs` `1,168L`、`shell_guard_extract.rs` `832L`、`shell_guard_script.rs` `794L`、`shell_guard_ports.rs` `586L`），正在滑向无限解析器的泥潭。
2. **B 类（过早扩张负资产）**：`bdbc297`（`+7,338/-188`）单笔吃下超过全轮增量六成。除了三端 `+4` 张新表与 `16` 个新 SPI 方法，[`src/fact/frame_evolution/`](../../src/fact/frame_evolution/mod.rs)（`1,951L`）、三端 `*/frames.rs`（`1,927L`）、`frames_facade.rs`（`117L`）、CLI/Web 端点（`708L`）与 `examples/hypergraph_eval.rs`（`1,272L`）合计塞入 **`5,975L`**。截至复盘时刻，本机真实长运行 [`~/.agent-body/body.db`] 实测 `241.54 MiB`（`22,214` 资产 / `16` 活跃记忆 / `1,535` 归档记忆 / `20,382 == 20,382` 审计完全一致），而 **`fact_frames=0`、`fact_frame_roles=0`**——说明连维护者自己高频使用的线上二进制（`1.2.3`）都还没背上这套超图，主干代码却已经替全体后端扛上了默认同步写放大。

### 2.3 发版后 CI 纪律松动与快照脚本盲区自省

[`v1.2.3`](../releases/v1.2.3.md) 发版（`337f5c0`）和 `e76237c` 绿灯之后，`main` 连续 3 轮 CI 全部标红：
- `923cda0`（`CI Run 48516769237`）：`ubuntu-latest`、`ubuntu-24.04-arm`、`macos-latest` 三平台全数挂在 `Run quality gate`，说明推送前未在本地执行完整 `make quality-gate`；
- `66e6fa2`（`CI Run 48567441847`）与 `34a838e`（`CI Run 48583589528`）：6 项 Linux / PostgreSQL 18 / RustSec / Release Bench / Playwright E2E 均已全绿，但连续两次因 `macos-latest` 任务 `cancelled` 导致整轮 CI 结论为 `failure`、`Build Release Artifacts` 被跳过。若不在短期内定位或解耦 `macos-latest`Runner 排队取消机制，后续任何热修发版都会被卡在促进门外。

与此同时，这次复盘也暴露出上代 `retro_snapshot.py v4` 的五处盲区，已在本轮直接升级至 **v5** 补齐：① 原脚本只看 `latest_ci_run.conclusion == "failure"`，当最新 CI 尚在 `queued/in_progress`（`None`）时误判后发版未红灯，v5 改为双轨核对 `latest_completed_ci_run` 与 `post_release_failed_ci_runs_count`；② 仅看名义 `spi_methods`（`66`），漏掉 `capabilities.rs` 里的 `11` 个 supertrait / `64` 方法（有效总 SPI `130`）；③ 谷底反弹起点每轮随基线重置，掩盖相对后老鹰最低点 `140,982L@b01af04` 的真实累计反弹（`+14,258L`）；④ 新增 `shell_guard` / `hypergraph` 热点行数与 `body_state` `core` 参数探测；⑤ 新增 ADR 内部自相矛盾与 MIRIX 路线图陈旧文本检测。

---

## 三、终局校准与同类产品的本土化重构（借智而不抄袭）

回到最初那个终局假设：**当 Agent 成为 GDP 生产主力时，人类和企业不会让每个 Agent 在宿主机里各自乱装依赖、盲扫仓库、互踩目录、撞崩端口。Agent 本体存在的意义，是做宿主机上极薄、确定、零税、防撞、可审计的操作控制面。**

对照近期业界在同类方向上的成熟演进，我们能看清为什么 `bdbc297` 那种“三后端加 4 张表做全量 N 元超图”是一条重资产弯路，而下面 4 个思路一旦按 **Agent Body 宿主机控制面** 定位重构，反而能以极低复杂度直接放大终局价值：

| 业界方向（代表实践） | 人家做对了什么第一性本质 | 不可照搬的陷阱 | 本土化重构进 Agent Body 的方式（高杠杆 · 低负债） |
|---|---|---|---|
| **文件化透明记忆投影**<br>（Letta Context Repositories / Claude Code `CLAUDE.md`） | 人和 Agent 都能用普通编辑器直观看见“记住了什么、淘汰了什么、为什么可信”，建立零黑盒信任 | 放弃 SQL 事务锁、版本 CAS 与结构化索引，退化回纯手工维护 Markdown | **单向可读投影（0 新表 / 0 新 SPI）**：继续用 SQLite/PG 做 SSOT 与隔离过滤，定期/按需向项目内 `.agent-body/memory-digest.md` 单向投影 Top 活跃记忆、隔离原因与当日省 Token / 省盘简报——外测开发者装完 3 分钟就看得见收益，绝不与数据库抢写入主权 |
| **OS 内核沙箱边界对齐**<br>（Claude Code / Codex 的 Seatbelt·Landlock / Cloudflare `workerd`） | 用操作系统内核原语划定不可越界的读写与网络沙箱，而不是在应用层用正则猜用户脚本干了什么 | 把 Agent 本体重写成一个大号容器引擎或自造虚拟机 | **Fail-Closed 熔断 + 策略导出取代无限正则**：停止把 [`shell_guard*.rs`](../../src/hooks/shell_guard.rs) 从 `3,380L` 继续扩成静态语言编译器；遇到 `eval` / `bash -c` / 动态脚本链等不可静态判定命令直接 Fail-Closed 拦截或升级确认，中长期只把现有锁路径/只读白名单导出成轻量沙箱配置文件交给 OS 执行 |
| **Worktree 协同与轻量工作流**<br>（`git worktree` 套件 Claude Squad / Beads / MCP Agent Mail） | 多 Agent 同仓写代码已形成事实标准共识——各自呆在独立 `git worktree` 里隔离源码修改 | 把自己做成多会话 UI 启动器或替 Git 管分支 | **占领跨 Worktree 宿主机共享资源控制面**：`git worktree` 隔得开代码文件，但隔不开**同一台宿主机上的端口租约、共享本地数据库实例、膨胀的 `target/`/`node_modules` 构建缓存、以及跨 worktree 的符号影响面**。Agent Body 只在同 worktree 内强推文件锁，跨 worktree 主动收缩为端口/缓存/影响面协调官 |
| **渐进按需工具目录**<br>（Anthropic Tool Search / Cloudflare Code Mode） | 系统提示词里只挂最小目录索引，按需拉取工具定义，保持首轮上下文近乎零税 | 为一个新协议另起全套动态执行沙箱或重构 MCP 传输层 | **严锁 `body_state` `core` 预算 + 盘活 `catalog`**：现有 `skills_catalog`（本机已收 `207` 项）与 `mcp_catalog`（`6` 项）本就是现成的目录索引资产；`body_state` `core` 已涨到 `7` 动作 / `18` 参数，应立即封顶，拒绝再往 `core` 塞新参数 |

把上面这张表和 `bdbc297` 放在一起对比，取舍非常刺眼：`bdbc297` 花 `5,975L` 代码、4 张新表和 16 个新 SPI，换来默认写入慢 2.6–3 倍且检索零准确度提升；而 Markdown 记忆投影 + 跨 worktree 共享资源协调，**0 新表、0 新 SPI**，却直击外部用户装完后“看得见价值”和“真多终端防撞”两大终局刚需。

---

## 四、四角色对抗式交叉质询与 15 大反模式、问题总账

### 4.1 四个角色的不留情面质证

- **CEO（终局纪律与资源配置）**：团队并不缺写出精妙 Rust 模块的能力，当前最大的系统性风险是**“技术手痒反复击败商业纪律”**。`e76237c` 刚白纸黑字定下等 `2027-01-08` 外测再动超图的军令，5 小时后自己就把 7,338 行未经过任何外部用户呼声的双时态超图塞进主干；`2027-01-08` 窗口已经过去 1 天，剩 29 天却至今没看到哪怕 1 位独立外部用户的真实 Issue 回流。如果下周还是把精力耗在内部新机制上，到 1 月 8 日我们唯一能证明的只是“写代码很快，但没人排队来用”。
- **产品经理（五看三定与冷启动价值体感）**：`v1.2.3` 的 `init --client` 和 `install.sh` 确实解决了“装得上”，但还没解决“装完三分钟看得见用了有啥用”。新用户默认跑 `core` 档时，一方面被超图同步写入悄悄加了延迟税，另一方面本机静默帮他隔离矛盾记忆、阻止重复扫库或清理缓存的成果全沉在 `body.db` 黑盒里看不到。与其多建 4 张超图索引表，不如在项目里吐出一页干净克制的 `.agent-body/memory-digest.md` 和省盘体检摘要——外行一眼能读懂，才会有自来水。
- **架构师（隐形 SPI 膨胀、热路径回归与正则打地鼠）**：
  1. **隐形 SPI 逃逸**：表面看 [`scripts/evolution_manifest.py`](../../scripts/evolution_manifest.py) 统计核心 `spi_methods` 只从 `64` 微涨到 `66`，像守住了边界；但 [`src/storage/capabilities.rs`](../../src/storage/capabilities.rs) 已经膨胀到 **`11` 个 supertrait / `64` 个方法**（加核心共 **`130` 个有效 SPI 方法**），SQLite、PG18、DuckDB 三家后端全部要同步实现，三后端同步维护税已经被实质推高了一倍。
  2. **无门控热路径违背自家 ADR**：[`src/memory/mod.rs:290-299`](../../src/memory/mod.rs#L290-L299) 无条件同步调用 `project_memory_to_frames`，[`src/memory/hybrid.rs:231-238`](../../src/memory/hybrid.rs#L231-L238) 无条件调用 `recall_frames_for_query`；而 [`hypergraph-option-b-bench.md:37-62`](../eval/hypergraph-option-b-bench.md#L37-L62) 白纸黑字显示 SQLite 写 P95 `2.63x–2.65x`、PG18 写 P95 `2.96x`、`N=2000` 检索准确率零增量而 PG18 P95 退化 `3.7x`——没有任何配置门禁就把这笔税默认挂给所有用户，属于典型架构违约。
  3. **两个积重包袱**：[`src/hooks/shell_guard*.rs`](../../src/hooks/shell_guard.rs) 4 文件累计 `3,380L`，试图用纯词法解析器穷尽 bash/子脚本绕过；而在另一头，冻结三树 `kernel/` + `contrib/` + `distributions/` 依然纹丝不动压着 `26,986L`（占 Rust 总行 `17.4%`）。
- **开发者（工程契约与多端流水线纪律）**：先说硬核正面事实：`make evolution-check`（`0 drift`）、`make citizen-audit`（`CC-1..CC-8`，`744` 测试）、`make arch-check`、`make lint-panic`、`make lint-hygiene` 与 `make verify-tooling`（`24/24`）全线绿灯；Issues 04–17 修掉了锁会话归属、租约续期、空会话不刷脏计数等真缺陷；活体库 `audit_events == kernel_event_log` 依然是严谨的 `20,382 == 20,382`。但必须盯死三笔工程债：① [`adr-mirix2-deterministic-memory-borrowing.md`](../design_doc/adr-mirix2-deterministic-memory-borrowing.md) 前后精神分裂（L3/L34 写已落地 `+4` 表和 `16` 个 SPI，L28/L78/L82–85 还留着“先冻结储备 / 0 新表 / 0 新 SPI / `<= +15%`”），[`roadmap-endgame-m0-m4.md:121`](../src_doc/roadmap-endgame-m0-m4.md#L121) 同期滞留 `冻结期 0 代码改动` 幻觉描述（将在本轮一并校平）；② `923cda0` 本地漏跑全量 `quality-gate` 就直接 push 导致三平台齐红；③ `66e6fa2` 与 `34a838e` 连续两笔在 `macos-latest` 触发 Runner 取消而阻断全绿，CI 稳定性需要立即排查。

### 4.2 15 大反模式排查与 P0 / P1 / P2 问题总账

对照 `SKILL.md` v5 **15 大反模式清单** 逐一扫盘：#1 勾选漂移（🔴 路线图 L121 MIRIX-2.0 滞留“0 代码改动”）、#2 跳级扩张（🔴 未过外部 Canary 与性能门禁即合入超图）、#3 God-Tool（🟡 `body_state` core 动作升至 `7`/参数 `18`，仍 `< 3.5 KB` 但紧贴红线）、#4/#11 减法后反弹（🔴 相对 R8 `+11,454L`，相对后老鹰谷底 `+14,258L`）、#13 隐形 Trait 扩容与基线洗白（🔴 有效 SPI `130`）、#14 无门控热路径写放大与 ADR 精神分裂（🔴 `2.63x–2.96x` 默认开启 + ADR 自相矛盾）、#15 应用层正则打地鼠膨胀（🟡 `shell_guard*.rs` `3,380L`）；其余 #5–#10、#12 本轮均处于 ✅ 受控状态。

| 级别 | 编号与问题 | 精确证据位置 | 影响半径 | 收口去向 |
|---|---|---|---|---|
| **P0** | **无门控超图同步挂载默认读写热路径且违反自家性能门禁** | [`src/memory/mod.rs:290-299`](../../src/memory/mod.rs#L290-L299)、[`src/memory/hybrid.rs:231-238`](../../src/memory/hybrid.rs#L231-L238)、[`hypergraph-option-b-bench.md:37-62`](../eval/hypergraph-option-b-bench.md#L37-L62) | 全部默认用户的每次写入拖慢 `2.63x–2.96x`，PG18 检索 `3.7x` 退化，0 精度收益 | **R9-T1（72h 默认关闭 opt-in 开关）** |
| **P0** | **外部 Canary 真实验证至今为 `0/3`，距离 `2027-01-08` 仅剩 29 天** | `retro_snapshot.py v5` GitHub 实态：`external_issues=0`、`external_prs=0`、`external_canary_issues=0`；虽已有 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 但未完成真外推转化 | 若到期仍 `< 3`，产品必须执行战略降维收缩 | **R9-T2（立即停特性全力外推）** |
| **P0** | **`v1.2.3` 后连续 3 轮 `main` CI 失败 + `adr-mirix2` 契约分裂** | Runs `48516769237` / `48567441847` / `48583589528`；[`adr-mirix2`](../design_doc/adr-mirix2-deterministic-memory-borrowing.md#L3) L3/L34 vs L28/L78/L82–85 | `main` 不可直接切新 release，`Issues 04–17` 修复尚未安全发版交付用户 | **R9-T1（查明 macOS cancel 原因 + 修订 ADR）** |
| **P1** | **隐形超特质推高三后端有效 SPI 至 `130` 方法** | `evolution_manifest.py` `spi_methods=66` + [`capabilities.rs`](../../src/storage/capabilities.rs#L277-L394) `11` traits / `64` 方法（含新增 `FactFrameStore` `16`、`VitalsStatsStore` `2`、`SessionChangesStore` `1`） | 任何涉及存储层的演进都要同时改 SQLite / PG18 / DuckDB 与 migrator | **R9-T1 冻结 + R9-T3 只减不增** |
| **P1** | **`shell_guard*.rs` 膨胀至 `3,380L` 陷入纯文本解析打地鼠** | [`shell_guard.rs`](../../src/hooks/shell_guard.rs) (`1,168L`)、[`_extract.rs`](../../src/hooks/shell_guard_extract.rs) (`832L`)、[`_script.rs`](../../src/hooks/shell_guard_script.rs) (`794L`)、[`_ports.rs`](../../src/hooks/shell_guard_ports.rs) (`586L`) | 每类新脚本写法都可能触发下一轮绕过补丁与代码膨胀 | **R9-T1 封顶 `3,500L` + Fail-Closed 边界** |
| **P1** | **冻结三树 `26,986L` 连续两轮零减法** | `kernel/` `11,207L` + `contrib/` `13,393L` + `distributions/` `2,386L`（占 Rust `17.4%`），`mcp_l2_uses_body_kernel=False` | 长期白养非主干编译面与供应链风险 | **R9-T3（`2027-01-08` 后强制执行日落 ADR）** |
| **P2** | **宿主机运行态仍停留在 `v1.2.3`，`core` 参数面逼近上限** | 本机实测 `agent-body 1.2.3`，`body.db=241.54 MiB`（`+12.82 MiB`）、`fact_frames=0`；`body_state` core 为 `7` 动作 / `18` 参数 | 本机尚未吃上 Issues 04–17 的会话锁修复；`core` 若再加参数将逼近 `3.5 KB` 天花板 | **R9-T1 封顶 `core` 参数；`v1.2.4` 决策后更新** |

---

## 五、终局 GAP 矩阵与核心主要矛盾转移

| 终局能力域 | R9 现状实绩 | 终局要求 | 核心 GAP 与量化卡点 | 填平杠杆 |
|---|---|---|---|---|
| **外部真实验证与冷启动留存** | 安装/init (`0` 幽灵命令) 已通，但 `external_issues=0`、无外人看见的黑盒内省报告 | 前 5 分钟跑通、前 3 天直观看见 Token/防撞价值、并能稳定留存至少 1 周 | `external_canary_issues >= 3`（29 天倒计时），3 分钟可见价值投影 | **停写底层新表**；跑完 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 定向招募；R9-T3 补 0-Table Markdown Digest |
| **热路径零回退与契约诚实** | 默认同步挂载 `project_memory_to_frames`（写慢 `2.6x–3.0x`），有效 SPI 隐涨至 `130` | 默认热路径接近 0 税，所有衍生索引可开关、可证伪、不拖垮主写盘 | 默认写入增量 `<= +5%`、有效 SPI `<= 130` 硬封顶、ADR 无矛盾 | **R9-T1 加 `opt-in` 开关**并修正 `adr-mirix2` 状态为 `Experimental / Opt-in` |
| **并发防撞与边界确定性** | Issues 04–17 补齐租约与 `PreToolUse` 硬阻断，但纯文本解析 `3,380L` 膨胀 | 高确定性 Fail-Closed 护栏 + 与 worktree / OS 沙箱天然互补 | `shell_guard*.rs <= 3,500L` 且动态命令明确 Fail-Closed 交接 | **R9-T1 冻结解析器扩写**；R9-T3 切入跨 worktree 共享资源协调 |
| **架构轻量化与可维护性** | 四树 `155,240L` 反超 R7 峰值；冻结三树 `26,986L` 未动；CI macOS 连续取消 | 代码体量受外部需求牵引、无长期死重分支、四平台 CI 稳定绿灯 | 四树净压回 `< 145,000L`（`R9-T3` 至少砍 `>= 8,000L` 冻土）、`main` CI `11/11` 全绿 | 推进三树日落 ADR 与本地 Push 前强制 `make quality-gate` |

**主要矛盾已经发生迁移**：R8 时还是“外部第一分钟 `init` 入口断裂”；到 R9，主要矛盾彻底变成——**“在外部需求依然挂零的情况下，供给侧止不住地做重型架构加法（超图热路径回归 + `3,380L` 正则膨胀），挤压了在 `2027-01-08` 死线前转化首批 3~5 位真实外部用户的最后窗口期”**。

---

## 六、严格门控的下一阶段路线图（`R9-1` → `R9-2` → `R9-3`）与止损红线

贯彻**“前门门禁不过，后门绝对不开”**原则，严格排序如下：

| 阶段 | 时间窗 | 精确交付物与硬边界 | 强制退出验收标准（Exit Gate） |
|---|---|---|---|
| **R9-1（止血与对齐）** | **72 小时内** | ① 在 `src/memory/mod.rs:290` 与 `hybrid.rs:231` 为超图加上默认关闭的 `opt-in` 配置开关（`hypergraph_projection_enabled=false`）；② 修订 [`adr-mirix2-deterministic-memory-borrowing.md`](../design_doc/adr-mirix2-deterministic-memory-borrowing.md) 消除自相矛盾（诚实标注 `Experimental / Opt-in Only` 与 `2.63x–2.96x` 未过门禁现状）；③ 锁定 `shell_guard*.rs` 不再扩写新语言解析器，明确动态命令走 Fail-Closed；④ 排查 `macos-latest` 连续 `cancelled` 并跑通 `main` CI 绿灯 | 1. SQLite/PG18 默认写入 P95 回归基线（`<= +5%`）<br>2. `retro_snapshot.py v5` `adr_contradictions == []` 且 `roadmap_consistency.warnings == []`<br>3. `main` CI 全平台通过（无取消无红灯）；如决策 A 通过，顺手发布 [`v1.2.4`](../releases/) 打包 Issues 04–17 锁修复 |
| **R9-2（真外推期）** | **R9-1 完结至 `2027-01-08`** | **代码冻结**：禁止向 `src/` 合入任何新概念、新表或新 SPI（只收外部 Canary 真实报出的 P0/P1 Bug 修复）；集中精力把 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 发出去并收集真机踩坑 | [`canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py) 统计到 **`>= 3` 位独立非作者外部 Canary** 完成实际项目运行与真实反馈，或到期诚实触发 Pivot 转轨裁决 |
| **R9-3（结构减法与零税借智）** | **30–60 天（仅在 `2027-01-08` Go/Pivot 裁决后启动）** | ① 围绕 `kernel/`、`contrib/`、`distributions/`（`26,986L`）落地至少 2 份日落 ADR 并执行物理瘦身；② 基于终局对齐，仅优先实施 **0 新表 / 0 新 SPI** 的两项高体感借智：**`.agent-body/memory-digest.md` 单向投影** 与 **跨 `git worktree` 宿主机共享资源（端口/缓存/影响面）协调** | 1. 净减非热路径代码 `>= 8,000L`，四树压回 `< 145,000L`<br>2. 有效 SPI 只减不增（`<= 130`）<br>3. `memory-digest` 投影落盘且不干扰现有 SQL SSOT |

### R9 四条硬止损红线（触发即停批）
1. **有效 SPI 硬封顶**：`effective_spi_methods_total`（核心 + `capabilities.rs`）任何时刻不得大于 **`130`**；
2. **解析器膨胀封顶**：`src/hooks/shell_guard*.rs` 总行数超过 **`3,500L`** 即阻断新增解析分支；
3. **外测期行增量熔断**：`R9-1 / R9-2` 期间至 `2027-01-08`，除 Bug 修复外四棵 Rust 树相对 `155,240L` 净增超过 **`+500L`**（且未配套删除等价旧债）即停止合入；
4. **`2027-01-08` 外测零转化强 Pivot**：若到 `2027-01-08` 真实外部 Canary 仍 `< 3`，自动放弃“通用多发行版开放平台”路线，将项目明确重定位为**“个人/极小团队可控 AI 工作站单二进制内核”**，大刀阔斧裁撤三发行版与重型外围模块。

---

## 七、需要创始人拍板的 3 个多方案决策

### 决策 1：如何处置已经合入主干的双时态超图热路径（`bdbc297`）？
- **方案 A（推荐）：保留既有表结构与模块资产，立即通过默认关闭的配置开关（`hypergraph_projection_enabled = false`）摘出默认读写热路径**，并将 `adr-mirix2` 诚实改标为 `Experimental / Opt-in Only`，直至未来真过 `Track 3 uncached <= -30%` 与写 P95 `<= +15%` 再讨论开启。
  - *优点*：改动最小（十余行级别）、不破坏随后的 `66e6fa2`/`34a838e` 提交上下文、立刻把全体用户的写入与 PG 检索延迟拉回干净基线；*缺点*：4 张表骨架短期仍在 Schema 中保留（不占用默认热路径成本）。
- **方案 B**：维持现状继续默认同步运行。
  - *利弊*：无需改代码，但等于公然违背自己白纸黑字定下的 ADR 性能门禁，且继续让所有用户为 0 准确率增益支付 2.6x–3.0x 写入延迟税。**不推荐。**
- **方案 C**：`git revert bdbc297` 彻底删回 33 -> 29 表。
  - *利弊*：架构最洁癖，但因为随后的 `66e6fa2` 与 `34a838e` 均在其上层提交（且合入了 `VitalsStatsStore` / Schema v7 等相关文件），强拆冲突成本高，容易把精力再拖进几天的内部大重构里，反而耽误 29 天的外推窗口。

### 决策 2：R9-T2 外部 Canary 投放期间，使用已发布的 `v1.2.3` 还是先切 `v1.2.4`？
- **方案 A（推荐）：在 72 小时 R9-T1 内完成“超图 opt-in 止血 + macOS CI 修复”，立即顺手切一个干净的 `v1.2.4` 给外部 Canary 试用**。
  - *优点*：`v1.2.3` 缺少随后 Issues 04–17 修掉的多 Agent 会话锁租约、`PreToolUse` 硬阻断、空会话洁净与构建缓存体检，外测最需要验证的“并发不踩坑”能力在 `34a838e` 上才真正齐备；*前提*：严格控制在 72 小时内完成且期间零新功能，绝不重演“为了等更完美版本拖两周不推广”。
- **方案 B**：不等待 `v1.2.4`，直接拿 `v1.2.3` 推广到 `2027-01-08`。
  - *优点*：今天就能发帖；*缺点*：若外测用户恰好踩到多终端同仓会话锁旧缺陷（Issues 04–17 已修），会白白损失宝贵的早期信任。

### 决策 3：`shell_guard*.rs`（已 `3,380L`）接下来的防绕过演进路线？
- **方案 A（推荐）：停写静态多语言词法解析补丁（封顶 `3,500L`），对不可静态判定的动态脚本/嵌套子进程统一走 Fail-Closed 人工确认或只读降级，中长期导出策略对齐 OS 沙箱（macOS Seatbelt / Linux Landlock）**。
  - *理由*：静态解析任意 bash/python/node 属于图灵不可判定问题，在应用层靠正则和脚本拆分打地鼠注定边修边漏、永无止境；把确定边界守住、动态边界 Fail-Closed、底层权限交给 OS 内核沙箱，才是第一性原理最优解。
- **方案 B**：引入 `tree-sitter-bash` 替代手写提取器。
  - *利弊*：语法识别更稳，但引入 C 编译依赖与二进制膨胀，依然挡不住 `python -c`、`eval` 与子脚本动态拼接绕过，不如方案 A 直击本质。

---

## 八、本轮实操验证台账、R10 触发条件与证据索引

### 8.1 实操验证台账（均于本轮复盘现场执行完成）
1. **快照脚本升级与实时采集（`2026-12-10 23:57:40 CST`）**：升级 [`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) 至 **v5** 并执行 `--markdown --github` 与 `--json`：exit `0`，准确抓出 `effective_spi=130`（`66+64`）、`shell_guard=3,380L`、`hypergraph=5,975L`、后老鹰累计反弹 `+14,258L`、`adr_contradictions=1`（精准锁定 `adr-mirix2`）、`post_release_failed_ci_runs_count=3` 与 `Run 48583589528` (`34a838e`) 在 `macos-latest` `cancelled` 致 `failure` 真相。
2. **本地确定性门禁**：本轮已验证 `make evolution-check`（`27 模块 | 43 MCP工具 | 66 SPI | 33 表 | Bench v4.1 | 0 drift`）、`make citizen-audit`（`CC-1..CC-8 PASS`，`22 suites / 744 tests`）、`make arch-check`、`make lint-panic`、`make lint-hygiene`（`0 >1000L`、`6 JS OK`）、`make verify-tooling`（`24/24 OK`）及终验全套 `make quality-gate`（详见收尾校验记录）。
3. **本机活体数据库只读聚合审计（脱敏）**：`~/.agent-body/body.db` 为 `241.54 MiB`（`22,214` 资产 / `5,209` 链接 / `18,269` 变更 / `610` 节点 / `761` 边 / `207` skills / `6` mcps），`memories` 活跃 `16` 条（`SUM(access_count)=35`, `2` 矛盾标记）与归档 `1,535` 条（`SUM(access_count)=63`, `7` 矛盾标记），`audit_events == kernel_event_log (stream='audit')` 严格 `20,382 == 20,382`；**`fact_frames=0`、`fact_frame_roles=0`**，CLI 运行版本 `agent-body 1.2.3`。

### 8.2 触发第 10 轮复盘（R10）的条件（满足其一即触发）
- 完成 **R9-1** 止血（超图默认关闭、`adr-mirix2` 修正、CI 全绿与可选 `v1.2.4` 发布）并收到首份外部 Canary 报告；
- `2027-01-08` 30 天外部 Canary 窗口到期评审 Go / Pivot；
- 任何单日新增违反 R9 红线（有效 SPI `> 130` 或 `shell_guard > 3,500L` 或四树净增 `> +500L`）。

### 8.3 核心代码与权威来源索引
- 源码核心点：[记忆写入热路径 `src/memory/mod.rs:290-299`](../../src/memory/mod.rs#L290-L299) · [混合检索热路径 `src/memory/hybrid.rs:231-238`](../../src/memory/hybrid.rs#L231-L238) · [隐形能力特质 `src/storage/capabilities.rs`](../../src/storage/capabilities.rs) · [壳守卫 4 文件 `src/hooks/shell_guard.rs`](../../src/hooks/shell_guard.rs) · [Core Schema `src/api/mcp_schemas.rs:151-183`](../../src/api/mcp_schemas.rs#L151-L183)
- 基准、ADR 与外推资产：[Option B 实测基准报告](../eval/hypergraph-option-b-bench.md) · [MIRIX-2.0 ADR](../design_doc/adr-mirix2-deterministic-memory-borrowing.md) · [活跃路线图](../src_doc/roadmap-endgame-m0-m4.md) · [外推五件套](../eval/OUTREACH-KIT.md) · [v1.2.3 Release Note](../releases/v1.2.3.md)
- 竞品设计思路参考来源（本土化重构用）：[Letta Context Repositories](https://www.letta.com/blog/context-repositories) · [Claude Code Sandboxing](https://docs.anthropic.com/en/docs/claude-code/sandboxing) · [Anthropic Tool Search / Advanced Tool Use](https://www.anthropic.com/engineering/advanced-tool-use) · [Cloudflare Code Mode](https://blog.cloudflare.com/code-mode/)
