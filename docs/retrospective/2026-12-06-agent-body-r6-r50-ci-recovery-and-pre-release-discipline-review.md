# Agent Body 第 6 轮复盘：R5-0 止血兑现后的发版逃避症、非门控百文件重构与 72 小时硬锁发版裁决

> 复盘对象：`agent-body` @ `main@b26f49a`（北京时区 `2026-12-06 07:43 CST`）  
> 对比基线：第 5 轮复盘基线 `main@f6bf6a4`（`2026-12-04`），本轮增量覆盖 `f6bf6a4..b26f49a` 共 `8` 个提交（`143 files changed, +3,107 / -1,083`）  
> 历史档案脉络：[第 5 轮复盘（R5）](2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md) · [第 4 轮复盘（R4）](2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) · [第 3 轮复盘（R3）](2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) · [第 2 轮复盘（R2）](2026-12-02-agent-body-r2-canary-and-gap-review.md) · [首轮终局复盘（R1）](2026-12-01-agent-body-endgame-review.md)  
> 证据口径：确定性快照脚本（`retro_snapshot.py --markdown --github`）、本机 macOS 全量门禁（`make quality-gate` 含 `clippy 0.1.100` 与 `verify-tooling 12/12`）、GitHub Actions / Releases / 标签实时 API、本机活体狗粮库（`~/.agent-body/body.db`）脱敏只读 SQLite 聚合审计，以及关键路径源码逐行核查

---

## 一、核心判断与第一性原理：三次过门不入之后，矛盾已经变了

把时间线拉平看，R5-0 这仗打得非常漂亮。第 5 轮复盘把 Web 端口抢占竞态、`backfill_legacy_audit` 每次 `open()` O(N) 双全表扫、`access_count` 半闭环以及 macOS 本机 `libduckdb-sys` C++ SDK 编译断链定为 P0 阻断项后，团队仅用一夜（`2026-12-05 01:18` 前后）就连续落盘了 [`a5a67d5`](../../Makefile#L12-L26)、[`f29c22f`](../../src/web/server.rs#L189)、[`53a4300`](../../src/storage/canonical.rs#L112-L213) 与 [`724ecc7`](../../src/memory/lifecycle.rs#L83-L91)。紧接着，GitHub Actions 在 `c913f6c`（Run `47443396920`）和 `835342e`（Run `47516416513`）连续两次跑出 **11/11 活跃 Job 全绿并产齐 4 平台压缩包与 Benchmark 报告**，本机 macOS `make quality-gate`（含全目标 `clippy 0.1.100 -- -D warnings`）也在 **2 分 33 秒**内一次过关。按常识推导，此时只要花半天补上三个社区文本文件、打下 `v1.2.0-rc1` tag、顺手跑通首批 5 道外部真实任务 A/B，M0 就彻底破冰了。

然而事实给出了一个刺眼得多的画面：**从 `2026-12-05 19:47` 发版窗口彻底敞开到 `2026-12-06 07:43`，仓库依旧是 `0` 个 Git tag、`0` 个 GitHub Release、`0` 个社区治理文件（`CONTRIBUTING.md` / `SECURITY.md` / `CODE_OF_CONDUCT.md` 全缺）、`~/.agent-body/eval/real_tasks` 依旧 `0` 份实跑账本**；非但如此，团队反而在 `2026-12-06 07:30` 推入了一笔跨越 **`103` 个文件（`+1,136 / -837`）**的全局原生术语重构 `b26f49a`，一次性改写 46 个 `src/` 文件、2 个 `kernel/` 文件、1 个 `contrib/` 文件、23 份文档，以及**全部 9 份 `presentation/*.html`**，直接撞破活跃路线图里明文写死的“不机械同步所有历史 HTML 和 roadmap”与“核心 PR 不混入 HTML 改动”两条纪律，并把已经连绿两次的 `main` 再次送进排队等待的 `in_progress` 状态（Run `47582897849`）。

放在 R3 → R4 → R5 → R6 四轮连线里看，**同一幕已经连续上演了三次**：每次 CI 刚刚恢复全绿并产齐四平台制品（`d15504e`/`5d6e1aa` → `d6378b2` → `c913f6c`/`835342e`），团队就立刻调转车头去发起一轮新的内部体检、内部大建或全局命名重构，完美绕开“面向真实外部世界发 tag、接收真反馈、拿外部任务做对照实验”那扇门。因此，第 6 轮复盘最核心的判断只有一句话：**项目的主要矛盾已经从“工程债务回流阻塞 CI”彻底转移为“发版逃避症（Pre-Release Perfectionism / Shipping Avoidance）”——用可控、低风险、能带来即时工程师满足感的内部打磨，持续替代不可控、可能证伪既有设计的外部发布与真实 A/B 检验。**

这一判断成立的前提假设与适用边界必须摊在台面上讲清楚：它预设了 `agent-body` 的既定终局仍然是**一款面向外部开发者与异构 Agent 大脑（Claude Code / Antigravity / Codex 等）开源分发的 Host Control Plane**，追求 5 分钟装得上、回滚得掉、用真实外部工作负载证明“成本净下降”。**如果创始人内心已经改变想法，只打算把 `agent-body` 当作长期自用的私人具身工作台，那么上述批评立即反转**：只要把所有对外 Canary / Release / 外部 A/B / 社区治理的承诺从文档与工作流里诚实撤下，顺手砍掉四平台交叉打包、`contrib/` 双轨、3 个瘦发行版和公开路演 HTML，这个项目立刻变成一套极其趁手的个人工程资产。**最危险、最昂贵的是留在中间态**——口头上继续背着开源控制面的门禁税、文档税与 9 套演示文稿维护税，行动上却永远停在内部精装修里自我循环。

按概率推演未来 90 天的两条分叉路径：若不立下物理硬锁、继续放任每次 CI 一绿就开新重构的惯性，**90 天内滑入“永远差最后一次打磨、始终 0 Release 0 外部对照数据、14.6 万行 Rust 维护税反噬迭代速度”的概率高达 `80%–90%`**；相反，只要从现在起立即切入 **R6-1（72 小时零 `src/` 重构硬锁发版）**，先落 `v1.2.0-rc1` tag 与 5 题 Tier-1 外部真任务 A/B，再用真数据进 R6-2 做架构减法与 M1 信任闭环，**30 天内建立真实外部反馈飞轮的概率可达 `80%–85%`**。

---

## 二、R5 → R6 增量审计：一夜平完四个 P0 雷，却在门口拐了弯

自基线 `f6bf6a4` 至 `b26f49a` 的 8 个提交里，代码库总体积净增 **`+2,024` 行**（`143` 文件改动），Rust 源码（`src/ + kernel/ + contrib/ + distributions/`）从 R5 的 `144,984` 行小幅膨胀至 **`146,079` 行（`334` 个 `.rs` 文件，`+1,095` 行）**，`src/audit/eagle/` 维持在 **`10,419` 行（`+2` 行）**。逐笔对照 R5 的 9 项承诺（`T1`–`T9`）及“R5-0 复绿前禁加新功能、核心不混 HTML”的非目标纪律，事实账本非常分明：

| Commit | 时间（CST） | 规模 | 对应计划 | 定级 | 关键核查事实 |
|---|---|---|---|---|---|
| `3582ceb` | `12-05 01:18` | `4` 文件 `+242/-15` | R5 归档收口 | — | R5 复盘文档、索引与路线图基线落盘 |
| `a5a67d5` | `12-05 01:18` | `4` 文件 `+57/-2` | **R5-0 T4** | **真闭环** | [`Makefile:12-26`](../../Makefile#L12-L26) 自动探测 macOS SDK C++ `<memory>` 并注入 `-isystem`；更新安装与排障手册；[`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) 增加 `curl` SSL 回退 |
| `f29c22f` | `12-05 01:18` | `7` 文件 `+128/-46` | **R5-0 T1** | **真闭环** | [`src/web/server.rs:189`](../../src/web/server.rs#L189) 新增 `run_with_listener` 根除 bind-drop 竞态；[`pg_tx_memory_integration.rs:242-250`](../../tests/pg_tx_memory_integration.rs#L242-L250) 等完成 PG18 预热与 SLA 校准 |
| `53a4300` | `12-05 01:18` | `7` 文件 `+372/-87` | **R5-0 T2** | **真闭环** | [`src/storage/canonical.rs:112-213`](../../src/storage/canonical.rs#L112-L213) 落地 `BACKFILL_PROBE_LIMIT = 8` 稳态 O(1) 探针与增量追补；三端补 `audit_events(created_at)` 索引与快路径 |
| `724ecc7` | `12-05 01:18` | `26` 文件 `+426/-36` | **R5-0 T3** | **仅原型或单轨（留尾伤）** | `MemoryRecord` 三端接入 `access_count`/`last_accessed_at` 与 1 秒冷却 [`touch_memories_accessed`](../../src/storage/sqlite_provider/memory.rs#L313-L352)；[`lifecycle.rs:83,91`](../../src/memory/lifecycle.rs#L83-L91) 接入热度，但 [`hybrid.rs`](../../src/memory/hybrid.rs#L102) 漏掉纯向量/Pure-Rust fuzzy/图谱命中，PG/DuckDB 仍存 JSON 向量，且 Linux 536 MiB `compact` 回执缺席 |
| `c913f6c` | `12-05 01:57` | `3` 文件 `+163/-28` | 计划外修复 | **仅原型或单轨（有用补充）** | 补齐 Antigravity（AGY）全局配置路径探测（[`src/config/mod.rs`](../../src/config/mod.rs)、[`src/ecosystem/scanner.rs`](../../src/ecosystem/scanner.rs)）并触发首个全线 `11/11` 绿灯（Run `47443396920`） |
| `835342e` | `12-05 19:47` | `7` 文件 `+584/-33` | 计划外修复 | **仅原型或单轨（有用补充）** | WebUI 保留失败基准载荷；[`src/benchmark/dq.rs`](../../src/benchmark/dq.rs) 按活跃作用域过滤；`backfill_embeddings.py` 修 0 字节 BLOB 与小端 `f32`（`verify-tooling` 增至 `12/12`），连续第二次 `11/11` 全绿（Run `47516416513`） |
| `b26f49a` | `12-06 07:30` | **`103` 文件 `+1,136/-837`** | 计划外大重构 | **违反非目标 / 跳门插队** | 全局原生术语重构并保留历史兼容别名、新增 [`code_hygiene.py:353-388`](../../scripts/code_hygiene.py#L353-L388) Check 8 门禁与系统 Chrome 回退；但在 R5-1 `0%` 时跨仓大改 `46 src + 23 docs + 9 HTML`，违反“不混改 HTML”约定并重置 HEAD CI |

把 R5 的每项任务拆开验账，功过边界同样清晰：

- **真正干净闭环的三件事（`T1`、`T2`、`T4`）**：
  - `T1` 彻底根除了 R5 的 CI 双红。`run_with_listener` 让 Web 集成测试拿 OS 直接分配已绑定的 `TcpListener`（`tests/test_web_dashboard.rs` 与 `tests/web_full_e2e.rs`），再配合 `core_workloads.rs` 的独立基准句柄隔离与 `.github/workflows/ci.yml:22` 原已存在的 `fail-fast: false`，换来了 Run `47443396920`（`c913f6c`）与 Run `47516416513`（`835342e`）连续两次 `11/11` 全绿并产齐 4 平台安装包（`33.01–39.22 MB`）与基准报告（注：中间 `724ecc7` 的 Run `47385768997` 所有 7 个测试与安全 Job 以及 3 个产物均已通过，仅 `x86_64-apple-darwin` 打包 Job 在约 15 分钟后呈 `completed/cancelled` 且 0 failed steps）。
  - `T2` 用小巧优雅的设计还清了 `backfill_legacy_audit` 的 O(N) 全表扫描债。[`src/storage/canonical.rs:112-213`](../../src/storage/canonical.rs#L112-L213) 先检查最多 8 条（`BACKFILL_PROBE_LIMIT = 8`）尾部审计事件与 `system` 游标 `canonical:audit:backfill:v1`，稳态二次打开直接 O(1) 返回；仅当存在未投影尾行才做范围增量追补，且只有当 8 条探针全部未投影时才退化全表扫。本机活体狗粮库验证结果显示：`audit_events`（`2,143` 行）与 `kernel_event_log` 中 `stream='audit'`（`2,143` 行）精确 `1:1` 对齐至 `2026-12-05T23:34:22Z`，库内并存着该 `system` 标记行。
  - `T4` 直接打破了 R5 提出的 macOS 编译反证。`Makefile` 自动定位 Xcode/CLT 的 C++ `<memory>` 头文件并注入编译标志，使本轮 macOS 本机完整跑通 `make quality-gate`（含 Rust `clippy 0.1.100` 全 workspace `-D warnings`）与 `retro_snapshot.py --markdown --github`。

- **半闭环、留有隐蔽缝隙或缺失外部回执的一项（`T3`）**：
  - `724ecc7` 在 SQLite/PG/DuckDB 三端都加了 `access_count`、`last_accessed_at` 和带 1 秒冷却窗口的 `touch_memories_accessed`（`sqlite_provider/memory.rs:30-31,313-352`、`pg_provider/memory.rs:14-15,39-62`、`duckdb_provider/memory.rs:32-33,37-76`），本机活体库也确实观测到 `access_count` 开始累加（2 条活跃记忆和为 `2`，26 条归档记忆和为 `8`、最大值 `3`）。**但逐行精读 [`src/memory/hybrid.rs`](../../src/memory/hybrid.rs#L102-L265) 发现了语义裂缝**：`search_hybrid` 只在底层数据库跑 `search_memories_fts(limit*2)` 和 `search_memories_fuzzy_db(limit*3)` 时触发写入热度——这不仅会给“被召回候选中但最终没进前 `limit` 名”的记忆误加访问次数，更让走 [`list_all_active_memories(2000)`](../../src/memory/hybrid.rs#L121) 内存计算的路径（纯向量余弦 `vec_ranks`、Pure-Rust fuzzy `fuzzy_ranks`、Know-How 图谱 `graph_ranks`）**彻底绕过了 `touch_memories_accessed`**。同时，PG 与 DuckDB 存储层仍保持 JSON 字符串编码向量且未对齐 SQLite v6 老库高价值记忆晋升逻辑（仅 [`sqlite_provider/schema_reconcile.rs:462`](../../src/storage/sqlite_provider/schema_reconcile.rs#L462) 落地），而 R4/R5 挂账的 **Linux `536.35 MiB` 活体库 `storage compact` 压缩前后对照回执至今仍未入账**（本机 macOS 活体库当前是 `90.48 MiB`、已跑上 `agent-body 1.2.0-rc1`，与 Linux 大库属不同宿主样本）。

- **彻底停摆的 R5-1 与 R5-2（`T5`–`T9` 全部 0%）**：
  - 本该接棒 CI 全绿立刻落地的 **R5-1 三件套（`T5` 社区三文件、`T6` `v1.2.0-rc1` tag/release 与 `<5m` 安装回滚演练、`T7` 首批 5 题 Tier-1 外部真实任务 A/B）全军交了白卷（0%）**。
  - R5-2（`T8` R4-B 架构减法与 `T9` M1 信任垂直切片）本身被 R5-1 门控锁定、维持 `0%` 符合冻结纪律；但也正因为 R5-1 一天不动，R4-B 和 M1 的结构性隐患就被原封不动拖过了又一轮。

- **明确违反既定边界的插队提交（`b26f49a`）**：
  - `b26f49a` 把内部性能诊断命令族与诊断码全面迁向原生命名并保留老别名，且新增了 `code_hygiene.py` Check 8 自动守卫和 WebUI 系统 Chrome 回退，单看工程洁癖本身并非坏事。问题在于时机和封装边界：R5-1 `0%`、外部一兵未出之际，却在一个提交里扫了 **103 个文件**，并一次性修改**全部 9 份 `presentation/*.html`**——既违背路线图第一章“不机械同步所有历史 HTML 和 roadmap”，也违背第二章决策 5“核心 PR 不混入 HTML 改动”，更把发版窗口生生拉回等待远端 CI 跑完的新周期。

---

## 三、以终为始：终局假设复核与边界再校准

对照第一轮立下的北极星——**在质量不降的前提下，让每个可信完成任务的 Token、磁盘、纠错、返工与安全风险全成本持续下降**——把 R6 的现实放回终局坐标系里审视，可以得出两条冷峻的修正：

1. **底座真实性与跨平台工程能力已经被充分证明，无需再靠内部重构自我证明**。本机 macOS 活体狗粮库的脱敏只读测量很说明问题：已就位的 `/Users/.../.local/bin/agent-body` 是 **`1.2.0-rc1`**（`90.48 MiB` 库的 `648` 条活跃资产全部完成了 `3,072 B` 小端 `f32` BLOB 迁移，仅 `1.90 MiB`；26 条归档记忆向量清零；`assets_trigram_fts_data` 原始负荷压至 `0.56 MiB`；`54,260` 个 `fact_nodes`、`138,354` 条 `fact_edges`、`2,143` 条 `audit_events` 与 `kernel_event_log` `1:1` 对齐）。工程地基是扎实的，再多内部命名洁癖也不会让这个事实更强一分。
2. **必须用 72 小时真发版，把“对外开源控制面”还是“对内私人工作台”这个终局悬念彻底照亮**。只要一直不发 `v1.2.0-rc1` tag、不跑外部真实任务的 `control` vs `treatment` 配对 A/B，`agent-body` 的核心工具（尤其是 `10,419` 行 `eagle/`、记忆混合检索与 `fact_nodes` 图谱）到底能为独立第三方任务省下多少 Token、避免多少返工，就永远停留在作者体感与合成基准里。
3. **重申边界**：对上只给异构 Agent 大脑提供确定性的控制面服务（MCP / CLI / Hooks），绝不做多 Agent 编排器与通用向量数据库；对下收口宿主机事实、资产、锁、记忆与审计；**所有路演与历史 `presentation/*.html` 严格物理隔离**，禁止再搭任何架构或功能提交的便车。

---

## 四、四视角深剖与反模式、问题总账

如果让**只看 ROI 的 CEO** 盯着 `f6bf6a4..b26f49a` 这 8 个提交，他第一句就会拍桌子：“你们在一夜修通 4 个技术阻塞并连赢两轮全平台 CI 后，本来只差 1 天就能把首个 canary 推出去、把 5 题外部 A/B 跑出来；结果大家又去开了一台 103 个文件的全局重命名工程还顺手刷了 9 套 PPT，GitHub 上还是 `17` 颗星、`0` 个 Tag、`0` 个 Release、`0` 条外部用户反馈。你们到底是在打造产品，还是在给自己造一座完美却不上线的数字盆景？”

**产品经理**接着就会把焦点拉回外部用户的第一现场：“R5 定下的 `core10` 边界依然在漏风。[`src/api/mcp_schemas_ops.rs:423`](../../src/api/mcp_schemas_ops.rs#L423) 里的 `body_state` 还是 `23` 个动作、`41` 个参数，其中 `audit_pending_intents` 动作在默认构建里一点就直接报错退回（[`body_handlers.rs:616`](../../src/api/mcp_tools/body_handlers.rs#L616)）。更尴尬的是，[`tests/real_tasks/tasks.json`](../../tests/real_tasks/tasks.json) 明明早在 R2 就准备好了 `17` 题独立外部任务，其中随便拎出 `code-02`（Python 分页 Bug）、`db-02`（SQLite `SQLITE_BUSY` 并发）、`ops-02`（构建目录瘦身）、`research-02`（并发基准统计）、`security-02`（SQL 注入改写）就能马上跑出第一手真相，却被锁在仓库里整整四轮零运行。”

**架构师**顺着代码盘面往深处摸，看到的则是“增量局部精致、主骨架丝毫未动”的惯性：全仓 Rust 代码涨到 **`146,079` 行**；`StorageProvider` SPI（[`src/storage/spi.rs`](../../src/storage/spi.rs)）依然横躺着 **82 个方法**，三个存储实现（SQLite / PG / DuckDB）之间不仅在二进制向量存储（[`pg_provider/memory.rs:8-9,106`](../../src/storage/pg_provider/memory.rs#L8-L9)、[`duckdb_provider/memory.rs:8-10,83`](../../src/storage/duckdb_provider/memory.rs#L8-L10)）与老库信任继承上持续错位，连 M1 核心信任垂直切片也没切动——旗舰 [`mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69) 依旧调用 `AuditLogger::record_best_effort`，`KernelRuntimeBridge`（[`src/body/kernel_runtime.rs`](../../src/body/kernel_runtime.rs)）依旧只有 **16 行生产代码**且默认 feature 关闭；`contrib/gov_placement` 依旧 `0` 消费者，双轨与零消费者膨胀纹丝未动。

最后由**一线开发者**钻进热路径做冷酷的逐行验收：除了 `hybrid.rs` 里刚才揪出的“预排序候选提前加热度、纯向量/图谱命中不记账”的暗缝外，安全门面也有几处硬伤必须记在账上直到真正关掉——[`src/body/policy.rs:150`](../../src/body/policy.rs#L150) 依然在 8 个高风险分支里直接信任调用方自己传来的 `args.get("confirm")`；[`src/web/server.rs:561`](../../src/web/server.rs#L561) 还把带修改效应的 `/api/v1/env/gc` 挂在 `Method::Get` 上；[`src/web/locks_api.rs:139`](../../src/web/locks_api.rs#L139) 绕开配置实例化直接调用静态 `PolicyDecisionPoint::evaluate_action`；[`src/mesh/mod.rs:528-568`](../../src/mesh/mod.rs#L528-L568) `send_transfer` 仍缺少根目录白名单与 `canonicalize()` 校验；[`src/coordination/lock_registry.rs:64-93`](../../src/coordination/lock_registry.rs#L64-L93) 也还未补齐 `..`/symlink 路径规范化与单调 `fencing_token`；而 [`src/memory/mod.rs:181,198`](../../src/memory/mod.rs#L181-L198) 仍保留着两处 `list_all_memories(100_000)` 全表拉取，且 [`src/memory/lifecycle.rs:65-75`](../../src/memory/lifecycle.rs#L65-L75) 的矛盾检测只出报告、全仓生产 `contradiction_refs` 写入点依旧为 `0`。

把这四双眼睛看到的症结放进 **8 大反模式红旗清单**里逐条照妖，当前项目的红绿分布一目了然：

| 反模式红旗 | R6 状态 | 实证对照 |
|---|---|---|
| 1. 勾选漂移 | **🟡 警觉（路线图干净，现实留暗缝）** | 路线图本身经 R2–R5 重校准未留虚假 `[x]`；但 R5-0 `T3` 在代码里呈现“SQLite/FTS 闭环、向量与 PG/DuckDB 仍缺口” |
| 2. 跳级扩张 / 违反非目标 | **🔴 红旗再犯** | R5-1 `0%` 状态下合入 103 文件 + 9 份 HTML 全局重构 `b26f49a`，明确突破“不机械同步 HTML / 核心 PR 不混 HTML”边界 |
| 3. God-Tool 膨胀 | **🔴 持续红灯（两轮 0 削减）** | `body_state` 仍 `23` 动作 / `41` 参数（[`mcp_schemas_ops.rs:423`](../../src/api/mcp_schemas_ops.rs#L423)），默认构建下 `audit_pending_intents` 仍必报错 |
| 4. SPI 反向膨胀 | **🔴 冻结未收敛** | [`spi.rs`](../../src/storage/spi.rs) 维持 `82` 方法，Rust 总量反向升至 `146,079` 行（`+1,095`），`contrib/gov_placement` 仍无消费者 |
| 5. 自证式审批 | **🔴 持续红灯** | [`policy.rs:150`](../../src/body/policy.rs#L150) 仍读 `args.get("confirm")`；同时 Web `GET /env/gc`、`locks_api` 静态 PDP、Mesh/Lock 边界待收口 |
| 6. 无生产者的防御层 | **🟡 半改未净** | `access_count` 已注入热路径但 `hybrid.rs` 向量/图谱命中不写回；`contradiction_refs` 生产写入仍为 `0` |
| 7. 自嗨评测（有夹具无实跑） | **🔴 红灯三连** | `tasks.json` 外部题占比已修好，工具测试升至 `12/12`，但 `~/.agent-body/eval/real_tasks` **仍为 `0` 份实跑**，且 `eagle/` 10,419 行缺真数据裁判 |
| 8. 假绿门禁 | **🟢 转绿（但本地缺 audit）** | R5-0 后远程两轮 `11/11` 全绿，macOS 本机 `make quality-gate` 含 `clippy 0.1.100` 2m33s 通过；仅本地 macOS 缺 `cargo-audit`（由远程 RustSec 覆盖） |

对应收敛成下一阶段 **P0 / P1 / P2 问题总账**：

- **`R6-1` [P0 · 发布纪律]**：连获全绿 CI 后三度未发版，`0 tag / 0 release / 0 社区三文件 / 0 外部 A/B`，且 `b26f49a` 在发版窗内插队 103 文件+9 HTML 重构 → 必须先锁死 **72 小时 R6-1 发版窗**。
- **`R6-2` [P0 · M1 信任主路径]**：[`src/body/policy.rs:150`](../../src/body/policy.rs#L150) 自证 `confirm`、[`src/api/mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69) `record_best_effort` 旁路、[`src/body/kernel_runtime.rs`](../../src/body/kernel_runtime.rs) 默认不承载 L2/L3 Outbox → 排入 **R6-2 T5**。
- **`R6-3` [P0 · Web / Mesh / Lock 边界]**：[`src/web/server.rs:561`](../../src/web/server.rs#L561) GET `/api/v1/env/gc`、[`src/web/locks_api.rs:139`](../../src/web/locks_api.rs#L139) 静态 PDP、[`src/mesh/mod.rs:528-568`](../../src/mesh/mod.rs#L528-L568) `send_transfer` 缺根白名单/`canonicalize()`、[`src/coordination/lock_registry.rs:64-93`](../../src/coordination/lock_registry.rs#L64-L93) 缺规范化与 `fencing_token` → 排入 **R6-2 T5**。
- **`R6-4` [P1 · 架构减法滞后]**：Rust `146,079` 行、`body_state` `23/41`、[`body_handlers.rs:616`](../../src/api/mcp_tools/body_handlers.rs#L616) 默认报错、`spi.rs` `82` 方法、`contrib/gov_placement` 孤儿、`src/audit/eagle/` `10,419` 行未受 A/B 检验 → 排入 **R6-2 T4 / T6**。
- **`R6-5` [P1 · 混合检索热度暗缝]**：[`src/memory/hybrid.rs:102,121-265`](../../src/memory/hybrid.rs#L102-L265) 仅在 FTS/DB fuzzy 预排序阶段触发 `touch_memories_accessed`，向量/Pure-Rust fuzzy/Know-How 图谱命中 0 touch 且可能误伤未进 Top-K 候选 → 改在 RRF 合并截取最终 Top-K 后统一批量触达，排入 **R6-2 T6**。
- **`R6-6` [P1 · 三端对齐与记忆扫描]**：PG/DuckDB JSON 文本向量与缺 v6 信任升阶、[`src/memory/mod.rs:181,198`](../../src/memory/mod.rs#L181-L198) 2×`100_000` 全表拉取、[`lifecycle.rs:65-75`](../../src/memory/lifecycle.rs#L65-L75) 只检不回写 `contradiction_refs` → 分别排入 **R6-2 T6** 与 **R6-3**。
- **`R6-7` [P2 · 活体大库实证缺口]**：Linux `536.35 MiB` 库 `storage compact` 压缩前后回执尚缺（本机 macOS `90.48 MiB` 已间接验证格式压降），Run `47385768997` Intel macOS 打包偶发 15m 取消需随发布一并复查。

---

## 五、终局 GAP 矩阵与严格门控的下一阶段规划（R6-1 → R6-2 → R6-3）

| 终局维度 | 终局北极星标准 | R6 当前实测态 | 核心 GAP 与原因 | 填平杠杆与落点 |
|---|---|---|---|---|
| 外部交付与 Canary 闭环 | 5 分钟非 root 安装/回滚、签名/SBOM/SLSA 全验签、真实外部反馈回路 | CI 连续双绿 + macOS 本地绿 + 活体已跑 `1.2.0-rc1`，但 **`0` tag / `0` Release / 缺社区三文件 / `0` 外部 A/B** | 发版逃避症与非门控百文件重构挤占窗口 | **R6-1（72h 硬锁）**：补三文件、打 `v1.2.0-rc1`、签名态 `verify-release` + `<5m` 演练 + 5 题 Tier-1 外部 A/B |
| 信任、审计与系统边界 | 中央 PDP 无自证审批、L2/L3 强制 Outbox FailClosed、Web/Mesh/Lock 零越权面 | 旗舰仍 `args.get("confirm")` + `record_best_effort`，`kernel_runtime` 仅 16 行默认关，Web/Mesh/Lock 4 处边界待修 | R5-1 停摆锁死了 R5-2；且缺乏一次垂直切到底的决心 | **R6-2 T5**：以 `R6-1` 过门为前提，一次性穿透 PDP / Outbox / Web / Mesh / Lock |
| 简洁底座与门面纯度 | `core10` 门面清晰（`body_state ≤ 6`）、SPI 瘦身、无僵尸 `contrib/` 与冗余发行版 | `146,079` LOC（`+1,095`）、`body_state` `23/41`、`spi.rs` 82 方法、0 消费扩展全在 | 只加不减的惯性累积；连两轮未能进 R4-B | **R6-2 T4**：删 `gov_placement`、拆 SPI、砍 `body_state` 到 `≤6`、冻结冗余壳 |
| 记忆代谢与真实降本 | 全成本（Token/磁盘/返工）真实下降 ≥30%，读写与过期/矛盾自洽闭环 | 审计与 SQLite 资产向量已压缩，但 `hybrid.rs` 热度记账分裂、PG/DuckDB 滞后、`eagle/` 收益缺外部证伪 | 只补局部缺口，未用最终结果集收口、未跑外部 A/B | **R6-2 T6 → R6-3**：收口 Top-K touch 与三端矩阵，用 `20×2×2×3` A/B 淘汰未证明降本的模块 |

为此，活跃路线图自 R6 起彻底锁紧为 **“72 小时纯发版破冰 → 架构减法与信任收敛 → 记忆代谢冲刺 GA”** 三段门控队列：

> **R6 三条不可妥协的止损红线**：  
> ① **72 小时零重构发版硬锁**：`v1.2.0-rc1` 正式挂出 GitHub Release 且 `~/.agent-body/eval/real_tasks` 存证 ≥5 题 Tier-1 外部配对实跑记录前，**严禁合入任何非修 CI 崩溃的 `src/`、`kernel/`、`contrib/` 或 `presentation/*.html` 提交**。  
> ② **HTML 与核心永久解耦**：严禁再出现如 `b26f49a` 般在功能/代码提交中夹带修改多套 `presentation/*.html`；路演文稿仅允许独立维护。  
> ③ **外部 A/B 一票否决权**：若 `T3` 首批 5 题 Tier-1 外部配对基准显示 `treatment` 相比 `control` 没有显著 Token 降本或出现成功率下降，立即冻结一切 M2/M3 新投入，优先根因剖析核心假设与 `src/audit/eagle/`（10,419 行）去留。

| 编号 | 阶段 | 精确范围与动作 | 硬性 Exit Gate |
|---|---|---|---|
| **T1** | **R6-1（72h 硬锁 · ≤2h）** | 仅写纯文档：仓库根目录补齐 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md` | 三文件就位，涵盖构建/门禁命令、行为准则与漏洞私报通道，0 代码改动 |
| **T2** | **R6-1（72h 硬锁 · 1 天）** | 确认 Run `47582897849`（或最新 HEAD）`11/11` 全绿及 GitHub `release` environment / `v*` 保护生效后，实打 `v1.2.0-rc1` tag，跑通 `release.yml` 全链路并实操安装/升级/回滚 | `v1.2.0-rc1` GitHub Release 在线；签名态 `make verify-release` 通过；实测安装与回滚耗时均 `<5 分钟` 并记录日志 |
| **T3** | **R6-1（72h 硬锁 · 1–2 天）** | 选用 [`tests/real_tasks/tasks.json`](../../tests/real_tasks/tasks.json) 首批 5 题独立外部任务（`code-02`、`db-02`、`ops-02`、`research-02`、`security-02`），建最小沙箱夹具，完成真实模型 `control` vs `treatment` 配对运行 | `~/.agent-body/eval/real_tasks` 落盘 ≥5 题原始配对记录与成本统计摘要（样本不足不外宣因果，只报实测基线） |
| **T4** | **R6-2（2–3 周）** | 兑现 R4-B 架构减法：删除 `contrib/gov_placement`、冻结未接旗舰的 9 个 `contrib/` 与 3 发行版、从 `spi.rs` 剥离 `Mesh`/`Bench`/`Perf` 子 trait、将 `body_state` 削回 `≤6` 基础动作并修复默认构建下 `audit_pending_intents` 错报 | Rust 总行数实现净负增长；`arch-check` / `evolution-check` 零漂移；`core10` Schema 进一步瘦身 |
| **T5** | **R6-2（2–3 周）** | 兑现 M1 信任垂直切片：废除 `policy.rs:150` `args.get("confirm")` 改带外一次性审批凭证；将 `mcp_tools/mod.rs:69` L2/L3 切入 `body-kernel` Outbox；修 `GET /api/v1/env/gc` → POST、`locks_api.rs:139` 改 `from_config`、`mesh/mod.rs:528-568` 根白名单+`canonicalize()`、`lock_registry.rs:64-93` 规范化+`fencing_token` | 负测拦截 AI 自传 `confirm: true`、`..`/symlink 逃逸、内网 SSRF 与 GET 状态修改；L2/L3 审计落盘失败时物理阻断执行并可恢复 |
| **T6** | **R6-2（2–3 周）** | 修复 [`hybrid.rs`](../../src/memory/hybrid.rs#L102-L265) 改为仅对最终 Top-K 统一批量 `touch_memories_accessed`；对齐 PG/DuckDB 向量编码或写明支持边界与 v6 老库信任升阶；依据 `T3` 数据裁决 `src/audit/eagle/`（10,419 行）剥离或保留 | `hybrid` 向量/fuzzy/图谱单测验证按最终 Top-K 精确记账；三端契约测试一致；`eagle/` 有明确留存/剥离决议 |
| **T7** | **R6-3（M2 & GA）** | 消除 `memory/mod.rs:181,198` `100_000` 全表拉取；打通 `contradiction_refs` 自动回写；完成 Token Budget/JIT Recall 调优与 `20×2×2×3` 全矩阵外部配对 A/B 冲刺 GA | Token 中位降 `≥30%`、关键召回 `≥95%`、成功率非劣、两次 clean build SHA-256 一致 |

---

## 六、实证核验账本、待创始人拍板事项与 R7 触发条件

本轮所有事实均经过本机或官方公开 API 实测核验，**不凭印象补全，不把 `in_progress` 猜成通过**：

1. **快照与本机 macOS 全量门禁（`2026-12-06 CST`）**：
   - `python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github` → **exit 0**（R5 的 macOS SSL 报错已在 `a5a67d5` 借助 `curl` 回退彻底解决）。
   - `make quality-gate` → **exit 0，耗时 `2m33s`**：`evolution-check`（`v1.2.0-rc1`，Bench `4.1`，`27` 模块，`43` MCP 工具，`31` CLI 命令，`82` SPI 方法，`29` SQLite 表，`3` kernel，`12` contrib，`3` 发行版，`744` verified_tests，`0 drift`）、`citizen-audit`（`CC-1..CC-8` 全过）、`arch-check`（PASS，26 kernel prod files clean）、`lint-panic`（0 prod `unwrap`/`expect`）、`lint-hygiene`（`let _ =` `1/15`，`>1000L` 0，`WaitEventId` `18/18`，WebUI 6 JS `node --check OK`，Check 8 原生命名 0 违规）、`lint-strict`（含 `clippy 0.1.100 (0ef1bc3860 2026-11-09)` `--workspace --all-targets -- -D warnings` 全绿，实证 macOS `libduckdb-sys` 已通）、`verify-tooling`（**`12/12` OK**）。
   - **工具链与样本边界披露**：本机 macOS 未安装 `cargo-audit`（`error: no such command: audit`），供应链审计由 GitHub Actions `Supply-Chain Security Audit (RustSec)` 全绿覆盖；此外 R4 审计所涉 Linux 宿主机（`536.35 MiB` 库）当前未挂载，本机无法直接复跑其 `storage compact`。

2. **GitHub Actions 与发布面实时 API 核查**：
   - 仓库状态：`stars = 17`、`forks = 3`、`open_issues = 0`、`tags = []`、`releases = 0`；根目录仍缺 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`。
   - Run `47385768997`（`724ecc7`）：总体 `failure`——7 项测试与门禁 Job 及 3 项制品全部 `success`，仅 `Build Release Artifacts (x86_64-apple-darwin)` 于 `17:36:16Z -> 17:51:18Z`（~15 分钟）呈 `completed/cancelled`（`0` 失败步骤）。
   - Run `47443396920`（`c913f6c`）：**`completed/success`**——`11/11` 活跃 Job 全绿（`Relate` 跳过），产出 **`5/5` 制品**（4 平台包 `33.01–39.22 MB` + bench 报告）。
   - Run `47516416513`（`835342e`）：**`completed/success`**——`11/11` 活跃 Job 全绿（`Relate` 跳过），产出 **`5/5` 制品**（4 平台包 `33.06–39.20 MB` + bench 报告）。
   - Run `47582897849`（`b26f49a`，截至 **`2026-12-06T07:43:17+08:00`** 最新实测）：总体 **`in_progress`**——`WebUI Playwright E2E`、`ubuntu-latest`、`PostgreSQL 18`、`RustSec`、`ubuntu-24.04-arm`、`Release Benchmark & SLA Gate`、`macos-latest` 等 **7/7 核心测试与门禁 Job 已全部 `completed/success`**（`Relate` `skipped`），4 个 `Build Release Artifacts` 打包 Job 当前均处于 `in_progress`，已产出 `release-benchmark-report`（`0.02 MB`）。（待该 Run 完结或直接进入 R6-1 T2 时再核验最终结论，本报告不预先代判其 `Build Release Artifacts` 结果。）

3. **本机 macOS 活体狗粮系统（`~/.agent-body/body.db`，`2026-12-06 07:34 CST` 只读脱敏聚合）**：
   - 已安装二进制：`/Users/.../.local/bin/agent-body` 版本为 **`1.2.0-rc1`**。
   - 库体积与结构：`body.db = 90.48 MiB`（`23,163` 页 / `68` 空闲页 / `4096 B`/页；另有迁移前备份 `99 MiB`），migrations `v1..v6` 就绪；`assets` `648` 条活跃记录已全数转为 `3,072 B` 小端 `f32` BLOB 向量（总载荷 `1.90 MiB`，另有 `15` 条缺失空 BLOB）；`assets_trigram_fts_data` 原始载荷仅 `0.56 MiB`（`159` 行）；`fact_nodes` `54,260` 行 / `fact_edges` `138,354` 行。
   - 记忆与审计：`memories` `2` 条活跃（`1` 条 `3072 B` 向量、`1` 条空，`access_count` 和=`2`，均含 `last_accessed_at`）+ `26` 条归档（向量全空，`access_count` 和=`8`、最高 `3`）；`audit_events`（`2,143`）与 `kernel_event_log` `stream='audit'`（`2,143`）精确 `1:1` 对齐至 `2026-12-05T23:34:22Z`，另含 `1` 条 `canonical:audit:backfill:v1` 标记；`audit_chain.jsonl` `1.6 MiB`（`3,352` 行）；`tmp/remedy/` `9` 个文件；`benchmark_runs` `49` 次；`~/.agent-body/eval/real_tasks` 目录不存在（`0` 份真实外部评测记录）。

### 待创始人拍板的 2 项战略选择

1. **决策 1：`v1.2.0-rc1` 是否立刻执行 72 小时零重构硬锁发版，还是坦诚转型为纯个人工作台？**
   - **方案 A（强烈推荐）：立刻锁死 R6-1（72h 零 `src/` 重构硬锁）**，两天内落盘社区三文件、实打 `v1.2.0-rc1` tag 并跑完 5 题 Tier-1 外部配对 A/B。理由：工程底座与双绿 CI 已完全具备条件，只有真发出去并拿到外部对照数据，才能结束三轮空转并指导 R6-2 真正砍对地方。
   - **方案 B：先做完 R6-2 的 R4-B 减法与 M1 信任闭环再发 `rc1`**。缺点：历史连续三次证明，只要发版前允许改代码，2–3 周窗口有 `80%+` 概率再次被新架构洁癖淹没，继续在真空里零验证空转。
   - **方案 C：正式撤回开源 Canary / Release 承诺，收敛为私有具身工作台**。适用边界：仅当创始人明确放弃外部社区与第三方采用目标时选此项，此时应顺手销毁四平台发行流水线与多余 `contrib/` 壳以大幅减税。

2. **决策 2：R4/R5 遗留的“Linux `536.35 MiB` 活体库 `storage compact` 实跑回执”如何处置？**
   - **方案 A（推荐）：降为非阻塞补录项**——以本机 macOS `90.48 MiB` 活体库验证的小端 `f32` BLOB + 归档清向量 + trigram 瘦身 + 1:1 审计投影先支撑 R6-1 发版，待下次登录该 Linux 宿主机时顺手花 5 分钟补录一条实机体积对比进路线图与 `ISSUE.md`。理由：不让跨机器样本阻塞眼前的发版硬锁。
   - **方案 B：强卡该 Linux 实测作为 `v1.2.0-rc1` 放行前提**。缺点：人为制造跨机依赖借口，容易再次拖黄 72 小时发版窗口。
   - **方案 C：直接永久豁免不再回测**。缺点：损失唯一超过 500 MiB 级别的老库现场验证数据，不利于 M2 确认磁盘有界承诺。

**第 7 轮复盘（R7）触发条件**（满足任一即启动）：① `v1.2.0-rc1` 正式发布于 GitHub Releases 且 `~/.agent-body/eval/real_tasks` 存证 ≥5 题外部任务配对跑测；② 72 小时硬锁到期后仍未出现首枚 Release Tag（触发强制止损追责复盘）；③ 距本轮满 14 天或核心架构出现重大变动。

---

## 七、源码与信源精确索引

- R5-0 止血核心实现：[`Makefile:12-26`](../../Makefile#L12-L26)（macOS C++ SDK 自动探测）、[`src/web/server.rs:189`](../../src/web/server.rs#L189)（`run_with_listener`）、[`tests/pg_tx_memory_integration.rs:242-250`](../../tests/pg_tx_memory_integration.rs#L242-L250)（PG18 SLA 校准）、[`src/storage/canonical.rs:112-213`](../../src/storage/canonical.rs#L112-L213)（O(1) 审计游标探测）。
- `access_count` 与记忆残留问题：[`src/storage/sqlite_provider/memory.rs:30-31,313-352`](../../src/storage/sqlite_provider/memory.rs#L313-L352)、[`src/storage/pg_provider/memory.rs:8-15,39-62,106`](../../src/storage/pg_provider/memory.rs#L39-L62)、[`src/storage/duckdb_provider/memory.rs:8-10,32-76,83`](../../src/storage/duckdb_provider/memory.rs#L37-L76)、[`src/memory/lifecycle.rs:65-91`](../../src/memory/lifecycle.rs#L65-L91)、[`src/memory/hybrid.rs:102,121-265`](../../src/memory/hybrid.rs#L102-L265)、[`src/memory/mod.rs:181,198`](../../src/memory/mod.rs#L181-L198)、[`src/storage/sqlite_provider/schema_reconcile.rs:462`](../../src/storage/sqlite_provider/schema_reconcile.rs#L462)。
- M1 安全与架构减法待闭环清单：[`src/body/policy.rs:150`](../../src/body/policy.rs#L150)、[`src/api/mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69)、[`src/body/kernel_runtime.rs`](../../src/body/kernel_runtime.rs)、[`src/api/mcp_schemas_ops.rs:423`](../../src/api/mcp_schemas_ops.rs#L423)、[`src/api/mcp_tools/body_handlers.rs:616`](../../src/api/mcp_tools/body_handlers.rs#L616)、[`src/storage/spi.rs`](../../src/storage/spi.rs)、[`src/web/server.rs:561`](../../src/web/server.rs#L561)、[`src/web/locks_api.rs:139`](../../src/web/locks_api.rs#L139)、[`src/mesh/mod.rs:528-568`](../../src/mesh/mod.rs#L528-L568)、[`src/coordination/lock_registry.rs:64-93`](../../src/coordination/lock_registry.rs#L64-L93)。
- R6-1 外部评测与门禁守卫：[`tests/real_tasks/tasks.json`](../../tests/real_tasks/tasks.json)、[`scripts/code_hygiene.py:353-388`](../../scripts/code_hygiene.py#L353-L388)、[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)。
