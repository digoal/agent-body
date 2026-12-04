# Agent Body 第五轮复盘（R5）：R4-A 后 CI 回退、活体尾伤与减法零兑现复盘

> 复盘时间：2026-12-04 17:36 CST（Asia/Shanghai）
> 复盘对象：`agent-body` @ `main`（`f6bf6a4`，`v1.2.0-rc1` 预发布基线；本机 macOS 现装 `~/.local/bin/agent-body 1.1.0`）
> 前序基线：[R1 首轮终局复盘](2026-12-01-agent-body-endgame-review.md) · [R2 Canary 受阻与双轨割裂](2026-12-02-agent-body-r2-canary-and-gap-review.md) · [R3 发版排雷与 CI 全绿](2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) · [R4 活体狗粮深剖与双轨裁决](2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md)
> 唯一活跃路线图：[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)

---

## 一、先看核心判断：能打硬仗的止血手，为什么五轮仍困在“零发版、零外部 A/B”的自我循环？

第四轮复盘之后，团队在 6 个小时内交出了一份很见功力的成绩单：`d6378b2`（Sprint R4-A）把 SQLite 二进制 `f32` 向量、Trigram 三列瘦身、`auto_sync` 改写 `changes`、`v6` 老库信任升阶、`audit_chain` 降噪轮转和 `tmp/remedy` 封顶一次落地，并且跑出了 GitHub Actions Run `47100933775` 的 **10/10 全绿**（包含四平台制品）。这证明工程执行力不是问题。

真正的问题出在**止血刚结束不到 5 个小时的节奏失守**。先是 `e968985` 追加顶层 CLI 子命令 `agent-body storage compact`，紧接着 `f6bf6a4` 一次性砸入 **13 个文件、`+1,345/-110` 行**（比 R4-A 整个止血 PR 还大），去做非回环 WebUI SSE/同源鉴权与 Playwright 门禁加固。结果代价立竿见影：

1. **远端 CI 连续两轮打回红灯**：Run `47114328207`（`e968985`）在必填 `PostgreSQL 18` 集成测试以 `exit code 101` 翻车；HEAD 的 Run `47132761773`（`f6bf6a4`）在 `ubuntu-latest` 工作区集成测试（`--tests`）同样以 `exit code 101` 翻车，直接触发默认 `fail-fast` 取消 `macos-latest`，四平台 `Build Release Artifacts` 再次被跳过。
2. **R4-B 架构减法完全停在 0%**：创始人拍板的 `contrib/gov_placement` 孤儿清理、9 个扩展与 3 个瘦发行版冻结、`StorageProvider`（82 方法）拆瘦身、旗舰 L2/L3 切流 `body-kernel` Outbox、废除 `policy.rs:150` 自证 `confirm` 确认，全部为零推进。
3. **R4-A 自身留下 4 条隐性尾伤**：把“静默断流”修成了“每次 `Storage::open()` 执行 O(N) 双全表扫描”；`access_count` 只在 SQLite 读路径加写锁自增，但 `MemoryRecord` 没加该字段、`lifecycle.rs:91` 仍写死 `0`；SQLite 之外的 PG/DuckDB 没有同步修复；Linux 活体库实测压降回执尚未入账。
4. **外围真实验证依然是三个零**：`0` tags、`0` GitHub releases、`0` 份真实外部任务 A/B 账本（`~/.agent-body/eval/real_tasks` 不存在）。

### 第一性原理推演、边界与 90 天概率判断

按北极星目标反推：**价值闭环 =（外部可验证产物 + 真实外部任务全成本数据）÷ 自身复杂度**。目前分母上的 `f6bf6a4` Web 体验打磨把分子挡在了 CI 门外，导致连续五轮复盘都只在库内做自检和重构。

- **判断成立的边界与假设**：本复盘基于 `2026-12-04 17:31–17:32 CST` 实盘采样的仓库源码、GitHub REST API 元数据与本机 macOS 实测门禁；受限于 GitHub API 无认证 token 无法拉取失败 Job 的 raw log，对 `ubuntu-latest` `--tests` 具体失败用例的归因仅止步于代码竞态高嫌疑点定位（已显式标注为推断），未越界编造日志文本；R4 所测的 `536.35 MiB` 活体数据库位于 Linux 开发机，本机 macOS 的 `~/.local/bin/agent-body` 仍为 `1.1.0`。
- **假设变化时的修正结论**：若 GitHub Actions 页面显示 Run `47132761773` `ubuntu-latest` 失败源自宿主临时网络/容器抖动而非代码竞态，则 R5-0 排障成本会从“修改测试端口与异步等待”缩减为“修复 `fail-fast` 与单点重试观察”，整体周期可提前 1–2 天；但若 PG18 与 Web `--tests` 均属异步竞态，则必须优先消灭测试脆弱性再谈发版。
- **概率判断**：
  - 若不在当前强行刹停非门控改造，而继续顺手做 WebUI/新子命令或急着在修好 CI 前强推 R4-B 大手术：未来 90 天内陷入**“每次快发版就插队加料 -> CI 打红 -> 再修再加料”永久预发布循环**的概率预计为 **75%–85%**。
  - 若严格按 **R5-0（1–2 天 CI 复绿 + R4-A 尾伤闭环）-> R5-1（打 `v1.2.0-rc1` tag + 跑首批 5 题 Tier-1 外部真实配对 A/B）-> R5-2（落地 R4-B 减法 + M1 信任垂直切片）** 三段锁门推进：在 30 天内打破“三零僵局”并建立外部复利的概率可提升至 **75%–85%**。

---

## 二、R4 承诺增量审计（`5d6e1aa -> f6bf6a4`）

从 `5d6e1aa` 到 `f6bf6a4` 共新增 **5 commits**（`33 files changed, 2663 insertions(+), 299 deletions(-)`）：`472b5b0`（R4 档案）、`d6378b2`（Sprint R4-A）、`f5cf04d`（`gc --apply` 触发压缩）、`e968985`（新增 `storage compact` 子命令）、`f6bf6a4`（非回环 WebUI SSE/auth 与 Playwright CI 加固）。逐项核对兑现情况：

| R4 承诺项 | 实际推进与代码证据 | 实核落差 / 遗留风险 | 结论 |
|---|---|---|---|
| **R4-A1：向量二进制 `f32` BLOB + 归档清向量** | `d6378b2`、`f5cf04d`、`e968985` 在 SQLite 落地小端 `f32` BLOB 编解码双兼容（[`mod.rs:66-120`](../../src/storage/sqlite_provider/mod.rs#L66-L120)、[`assets.rs`](../../src/storage/sqlite_provider/assets.rs)、[`facts.rs`](../../src/storage/sqlite_provider/facts.rs)、[`memory.rs:36-95`](../../src/storage/sqlite_provider/memory.rs#L36-L95)），接入 `gc --apply` 与 `storage compact` | 仅覆盖 SQLite；PG/DuckDB 仍是 JSON 文本；Linux 活体库 `storage compact` 前后对比体积尚未回填台账 | **部分完成（SQLite 完成，回执与多端待补）** |
| **R4-A2：Trigram 3 列瘦身与重建** | [`schema.sql:152-178`](../../src/storage/schema.sql#L152-L178)、`schema_reconcile.rs:335-380`、`assets_search.rs:228-260` 仅索引 `(path, description, tags)` 并配 LIKE 兜底 | 已通过回归单测，但尚未实测 Linux 活体库重建后 `assets_trigram_fts_data` 实际消肿体积 | **基本完成（待活体数据验收）** |
| **R4-A3：停写 `auto_sync` 记忆、防升级失忆、接通 `access_count`** | [`auto_sync.rs:160-200`](../../src/hooks/auto_sync.rs#L160-L200) 改写 `changes`；`schema_reconcile.rs:449-486` 加 v6 迁移把老库活跃高价值记忆升至 `medium`；`sqlite_provider/memory.rs:158,186,303-320` 更新 `access_count` | **存在两条尾伤**：① `MemoryRecord`（[`models.rs:91-116`](../../src/storage/models.rs#L91-L116)）缺 `access_count`，[`lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) 仍写死 `0`，且 [`hybrid.rs:97-260`](../../src/memory/hybrid.rs#L97-L260) 向量命中与 PG/DuckDB 不更新；② PG/DuckDB 缺 v6 老库信任升阶 | **部分完成（半闭环，需 R5-0 修补）** |
| **R4-A4：`canonical` 增量追补、`audit_chain` 降噪轮转、`tmp/remedy` 封顶** | [`audit/chain.rs:94-119,318-475`](../../src/audit/chain.rs#L94-L119) 过滤高频噪音并加 10 MiB/5 归档轮转；`remedy_feedback.rs` 封顶 64 文件；`locks.rs` 清理超 24h 终态队列；[`canonical.rs:111-154`](../../src/storage/canonical.rs#L111-L154) 去掉早退 | **引出严重性能尾伤**：每次 `SqliteStorageProvider::open()`（[`mod.rs:37`](../../src/storage/sqlite_provider/mod.rs#L37) -> [`assets.rs:187`](../../src/storage/sqlite_provider/assets.rs#L187)）调用 `backfill_legacy_audit`，全量拉取 `audit_events` + `kernel_event_log` 建 `HashSet`，冷启动变成 **O(N) 线性退化** | **完成功能但留 O(N) 性能隐患** |
| **R4-B：清理孤儿、冻结双轨、SPI 拆分、`eagle/` 冻结** | 零提交 | `contrib/gov_placement`（0 消费者）、9 `contrib/` + 3 `distributions/`、`StorageProvider` 82 方法、`kernel_runtime.rs` 16 行、10,417 行 `eagle/` 均原封不动 | **0% 未启动** |
| **M0 范围冻结（不加新 CLI/不插队改 Web）与发版/外部 A/B** | `e968985` 新增 CLI 子命令；`f6bf6a4` 新增 `+1,345` 行非回环 WebUI + Playwright CI 并打红 `main` | `0` tags、`0` releases、`0` 外部 A/B 实跑；社区文件仍缺 `CONTRIBUTING.md`/`SECURITY.md`/`CODE_OF_CONDUCT.md` | **纪律破戒 + 零外部验证** |

---

## 三、远端 CI 回退实况与本机工具链反证

### 3.1 GitHub 远端实盘（API 采样：`2026-12-04T17:32:22+08:00`）

仓库当前公开数据：`stars=17`、`forks=3`、`open_issues=0`、`tags=[]`、`releases=0`、`pushed_at=2026-12-03T14:57:37Z`。最近 3 次 CI Run 清晰记录了“绿完即红”的折返：

| Run ID | Commit | 触发主题 | 整体结论 | 关键 Job 实况 | 影响 |
|---|---|---|---|---|---|
| `47100933775` | `d6378b2` | Sprint R4-A 止血 | **success** | `10/10` 活跃 Job 全绿（`Relate` 跳过），四平台制品全部生成 | 当时具备 `rc1` 发版窗口 |
| `47114328207` | `e968985` | `storage compact` CLI | **failure** | `PostgreSQL 18 Transactional Memory (required)` 在 `Run required PostgreSQL integration tests` 失败（`exit 101`） | 阻断制品构建；同 Job 在 `d6378b2`/`f6bf6a4` 均绿，**暴露 PG 必跑测试存在偶发脆弱性** |
| `47132761773` | `f6bf6a4` | WebUI 非回环 SSE/auth + Playwright CI | **failure** | `Build, Quality Gate & Test (ubuntu-latest)` 在 `Run workspace integration tests (--tests)` 失败（`exit 101`）；`macos-latest` 被 `cancelled`；`arm64`/PG18/Bench/RustSec/Playwright E2E 均 `success` | **HEAD 处阻断发版制品链路** |

> **事实与推断边界说明**：上表 Job 状态、失败步骤名称及 `exit code 101` 均直接取自 GitHub REST API；因当前环境未配置 GitHub token 无法下载 raw job log，尚不能确认 `47132761773` `ubuntu-latest` 的精确失败测试函数名。但结合 `f6bf6a4` 在同提交 `ubuntu-24.04-arm` 通过而仅 `ubuntu-latest` 挂在 `--tests` 的不对称现象，加上我们在 [`tests/test_web_dashboard.rs:467-480,527-541`](../../tests/test_web_dashboard.rs#L467-L480) 读到的代码模式——**先 `bind("127.0.0.1:0")` 再 `drop(listener)` 释放端口让 `WebServer::run()` 重绑，并仅做固定 `50–60ms` 睡眠即开始发起 TCP 连接**——该类端口抢占与固定毫秒等待在 GitHub 共享 x86 runner 高负载波动下极易触发 `ConnectionRefused` 竞态，是 R5-0 排查的头号高嫌疑对象。

### 3.2 本机 macOS 实测门禁与 `duckdb` C++ 阻断新反证（`2026-12-04 CST`）

本机运行确定性门禁与快照脚本（`retro_snapshot.py` 在 `2026-12-04T17:31:10+08:00` 跑通离线维度，`--github` 参数在 macOS 系统 Python 上因缺少根证书报 `SSL: CERTIFICATE_VERIFY_FAILED`，通过 `curl` 绕行取回完整远端数据）：

1. **静态与工具链门禁全绿（6/6）**：
   - `make evolution-check`：`0 drift`（27 模块、43 MCP、31 CLI、82 SPI、29 表、744 verified_tests）；
   - `make citizen-audit`：16 类一等公民 `CC-1..CC-8` 全 PASS；
   - `make arch-check`：微内核架构边界 PASS（3 kernel、12 contrib、3 distributions）；
   - `make lint-panic`：生产代码 `0` 处 `unwrap`/`expect`；
   - `make lint-hygiene`：`let _ =` 1/15、`>1000L` 文件 0、WebUI 6 个 JS 文件 `node --check OK`；
   - `make verify-tooling`：`tests/real_tasks/test_tooling.py` **9/9 OK**。
2. **`make lint-strict` 在本机 macOS 阻断失败（`exit 101`）**：
   - 本机 Xcode CLT 环境为 `/Library/Developer/CommandLineTools`（`MacOSX.sdk`，`clang` 传入 `-mmacosx-version-min=26.2`，且宿主环境带 `CPPFLAGS=-I/usr/local/opt/ruby/include`，即使 [`Makefile:10-11`](../../Makefile#L10-L11) 已 `unexport CPLUS_INCLUDE_PATH`），编译 `libduckdb-sys@1.20000.2` 的 C++ 单元时大量抛出 `fatal error: 'memory' file not found` / `'type_traits' file not found` / `'bitset' file not found`，直接卡死本地 `cargo rustc` 与 `cargo clippy` 门禁。
   - **这条新实证的重要性**：R4 裁决 1 拍板保留 [`Cargo.toml:58`](../../Cargo.toml#L58) `duckdb (bundled)` 作为默认强制依赖，当时重点评估的是 Linux CI 内存 OOM 与二进制体积；本轮在 macOS 宿主实测证明，默认强捆绑重型 C++ 引擎还会把任何宿主 C++ SDK 升级（如 macOS 26.2 SDK 头文件解析变化）直接变成“全仓 Rust 构建与严格告警门禁停摆”，直接威胁 M0“外部贡献者 5 分钟可复现构建与本地跑通 `quality-gate`”的承诺。

---

## 四、深度剖析：活体尾伤、信任硬债与反模式红旗

把商业节奏、产品体感、架构演进与一线开发体验合在同一面镜子里看，现状比单纯的“CI 红了”更清晰：

### 4.1 产品与节奏：Opportunistic Polish 挤占生存门禁
`agent-body` 已经积累了 `144,984` 行 Rust 代码（`334` 文件）与超过 `744` 个测试，但对外生态仍是 `17` stars、`0` open issues、`0` releases、`0` 外部 A/B 实测记录，且仓库连开源协作者最低门槛 [`CONTRIBUTING.md` / `SECURITY.md` / `CODE_OF_CONDUCT.md`] 都没有补齐。`f6bf6a4` 花费上千行把非回环局域网 WebUI（`agentbody.lan`）体验和 Playwright 门禁雕花到极致——这本身质量很高，但在 **M0 最关键的“首个 `v1.2.0-rc1` canary 实发”和“哪怕 5 道外部真实任务配对 A/B”仍为 0** 的节骨眼上，把有限注意力先投给非回环浏览器矩阵而不是闭合 M0 退出门，属于典型的“用高精度工程 polish 推迟接受外部市场检验”。更讽刺的是，默认 MCP `core10` 里的全能入口 `body_state` 依然背着 **`23` 个 action、`41` 个参数**，其中 `audit_pending_intents` 在默认构建下调用还会直接报错，把未收敛的内部器官直接暴露在了极简十件套门面上。

### 4.2 代码与架构：三个一针见血的底层硬伤

1. **`backfill_legacy_audit` 把“静默断流”修成了 O(N) 启动悬崖**
   查看调用链：[`SqliteStorageProvider::open`](../../src/storage/sqlite_provider/mod.rs#L37) -> `init()` -> [`assets.rs:187`](../../src/storage/sqlite_provider/assets.rs#L187) `backfill_legacy_audit(self)` -> [`canonical.rs:111-124`](../../src/storage/canonical.rs#L111-L124)（PG 和 DuckDB 的 `assets.rs` 同样在 `init()` 末尾调用）。R4-A 为了消除 R4 抓到的 `kernel_event_log` 断流问题，直接删掉了早退保护，改成**每次初始化存储都执行 `list_all_audit_events()` + `event_query(stream="audit", limit=0)` 把两张历史大表全部拉入内存构建 `HashSet` 比对**。在持续运行的 1.6 万行以上狗粮库里，这意味着每一次短生命周期的 CLI/Hook 进程冷启动都要吞吐几十 MiB 的双全表扫描，违背北极星的时延与 CPU 预算底线。正确解法是在本地状态表或标记事件中维护增量水位游标（如最后已同步的 `rowid`/时间戳或 `last_synced_id` 边界校验），做到稳态 **O(1)** 判空即返、仅在发现新增差值时追补。

2. **`access_count` 只写不读、写锁反噬与三端不对称**
   R4-A 在 [`sqlite_provider/memory.rs:158,186,303-320`](../../src/storage/sqlite_provider/memory.rs#L303-L320) 补上了 `touch_memories_accessed()`，每次 SQLite FTS 或模糊检索命中都逐行 `UPDATE memories SET access_count = COALESCE(access_count, 0) + 1`。但顺着调用端往下查就会发现这条链只接了一半：
   - 结构体 [`MemoryRecord`](../../src/storage/models.rs#L91-L116) 里至今**没有 `access_count` 字段**；
   - [`src/memory/lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) 计算生命周期衰退得分时依然**硬编码写死 `access_count: 0`**；
   - [`src/memory/hybrid.rs:97-260`](../../src/memory/hybrid.rs#L97-L260) 的向量余弦、图谱扩散与纯 Rust 模糊命中通路完全没有触发递增；PG（[`pg_provider/memory.rs`](../../src/storage/pg_provider/memory.rs)）与 DuckDB（[`duckdb_provider/memory.rs`](../../src/storage/duckdb_provider/memory.rs)）也全未接入。
   结果就是：**检索热路径白白背上了把纯读变成写事务（竞争 `LockSqliteMutex`）的锁代价，生命周期模型却一个字节都没读到**，而且还残留了 `MemoryManager` 两处 `list_all_memories(100_000)` 全表扫和 `0` 处生产矛盾引用（`contradiction_refs`）落盘。

3. **M1 安全主路径“自证合法”与 R4-B 架构税一克未减**
   R4 拍板的减法与 M1 必须闭环的两根安全柱子全在原地踏步：
   - [`src/body/policy.rs:150`](../../src/body/policy.rs#L150) 针对 8 个高危 MCP 动作仍直接读取调用方传入的 `args.get("confirm")`，等于允许不可信 AI Agent 自己在 JSON 参数里填个 `"confirm": true` 就自我批准 L2 高危操作；
   - [`src/api/mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69) 旗舰主路径依然调用 `AuditLogger::record_best_effort`，而与微内核的连接桥 [`src/body/kernel_runtime.rs`](../../src/body/kernel_runtime.rs) 仍停留在 **16 行只读代码**且默认不编译；
   - [`contrib/gov_placement`](../../contrib/gov_placement/Cargo.toml) 这个 0 消费者孤儿还留在 workspace，9 个扩展 + 3 个瘦发行版还在主干并跑，[`spi.rs`](../../src/storage/spi.rs) 仍背着 `82` 个方法等待拆瘦。

### 4.3 八大工程反模式红旗核查表

| 反模式红旗 | 当前判定 | 本轮精确证据与说明 |
|---|---|---|
| 1. 未验证价值先扩核心范围 | **触发红灯** | `f6bf6a4` 在 M0 发版/外部 A/B 为 `0` 时插入 `+1,345` 行非回环 WebUI 改造；`e968985` 新增 CLI 子命令 |
| 2. 文档/口号跑在主路径代码前 | **触发红灯** | `access_count` 写库但 `lifecycle.rs:91` 写死 `0`；`kernel_runtime` 仅 16 行 opt-in 桥；`policy.rs:150` 自证 `confirm` |
| 3. 无真实测试通过即报完成 | **已受控** | 路线图 M0/M1/M2 严格保留未完成复选框（`M0: 19/24`、`M1: 2/6`、`M2: 2/6`），未虚构红转绿 |
| 4. 单提交混写多里程碑或破门 | **触发红灯** | `f6bf6a4` 同时改动 Web auth/SSE、hygiene 脚本、CI 矩阵并打红 `ubuntu-latest` 与取消 `macos-latest` |
| 5. 双写/静默降级无告警 | **部分缓解仍带隐患** | `audit_chain` 已降噪轮转，但旗舰 `mcp_tools/mod.rs:69` 仍用 `record_best_effort` 尚未接 Outbox |
| 6. 把内部测试题当外部产品收益 | **黄灯待闭环** | `tasks.json` 降至 `3/20` 自检且 `test_tooling.py` `9/9` 通过，但真实执行账本仍是 `0` |
| 7. 过度追求形式同步掩盖主矛盾 | **已受控** | R3 起停止机械改 HTML，`evolution-check` 与 `citizen-audit` 均 `0 drift` |
| 8. 无实证先造百万行周边生态 | **触发红灯（减法未兑现）** | R4 已裁决冻结 9 `contrib/` + 3 发行版 + `eagle/`（10.4k 行）并清孤儿，但 R5 核查兑现进度为 `0%` |

---

## 五、R5 问题总账（P0 / P1 / P2）与终局 GAP 矩阵

### 5.1 R5 问题总账

| 编号 | 级别 | 问题与精确落点 | 实测后果与风险 | 明确退出标准 |
|---|---|---|---|---|
| **R5-1** | **P0** | **远端 CI 连续双红，阻断发布制品**<br>Run `47132761773`（`ubuntu-latest` `--tests` exit 101，取消 `macos-latest`）；`47114328207`（PG18 exit 101）；高嫌疑竞态点 [`tests/test_web_dashboard.rs:467-480,527-541`](../../tests/test_web_dashboard.rs#L467-L480) | `main` 连续两次无制品产出，M0 发版与可信门禁彻底堵死 | 根治 Web 测试端口抢占与固定 sleep 竞态、排查 PG18 偶发失败、评估矩阵 `fail-fast: false`，实现连续 2 次 Push `main` CI 10/10 全绿 |
| **R5-2** | **P0** | **`backfill_legacy_audit` 每次 `open()` 执行 O(N) 双全表扫描**<br>[`sqlite_provider/mod.rs:37`](../../src/storage/sqlite_provider/mod.rs#L37) -> [`assets.rs:187`](../../src/storage/sqlite_provider/assets.rs#L187) -> [`canonical.rs:111-124`](../../src/storage/canonical.rs#L111-L124) | 每次短生命周期 CLI/Hook 冷启动全量拉取 `audit_events` + `kernel_event_log` 建 `HashSet`，随活体库线性退化 | 改为水位游标 / 增量计数对账：无新增时 **O(1)** 秒返，有混跑差值时只补差集，保留零断流告警 |
| **R5-3** | **P0** | **M0 外部实证“三零僵局” & 缺社区基线**<br>`tags=[]` / `releases=0` / `~/.agent-body/eval/real_tasks` `0` 份 / 缺 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md` | 第五轮复盘仍停在库内自嗨，无法验证北极星“全成本下降”与外部可安装性 | CI 复绿后即刻实打 `v1.2.0-rc1` tag 跑通四平台签发与 5 分钟回滚演练；补 3 份社区治理文件；跑通 Tier-1 首批 5 题外部独立任务配对 A/B 基线 |
| **R5-4** | **P1** | **`access_count` 只写不读、写锁反噬与三端不对称**<br>[`sqlite_provider/memory.rs:158,186,303-320`](../../src/storage/sqlite_provider/memory.rs#L303-L320) / [`models.rs:91-116`](../../src/storage/models.rs#L91-L116) / [`lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) / [`hybrid.rs:97-260`](../../src/memory/hybrid.rs#L97-L260) | 纯读查询被迫加写锁争抢 `LockSqliteMutex`，`lifecycle` 仍读 `0`；PG/DuckDB 缺向量 BLOB 与 v6 信任迁移；Linux 狗粮库尚未入账压缩效果 | 补齐 `MemoryRecord.access_count` 并接入 `lifecycle`（或改为异步低频聚合写防读锁放大），统一 `hybrid`/PG/DuckDB；回填 Linux 活体库 `storage compact` 压缩前后体积台账 |
| **R5-5** | **P1** | **R4-B 架构减法 0% 兑现 + `body_state` 23 动作未瘦**<br>[`contrib/gov_placement`](../../contrib/gov_placement/Cargo.toml) / 9 `contrib/` + 3 `distributions/` / [`spi.rs`](../../src/storage/spi.rs)（82 方法）/ `body_state`（23 动作/41 参数） | 14.5 万行双轨并存与 82 方法 SPI 持续收割开发与维护税；`core10` 暴露失效的 `audit_pending_intents` | 清除 `gov_placement` 孤儿、冻结 9 扩展+3 发行版进 `experimental`；`spi.rs` 拆出 `Bench`/`AWR`/`Mesh` 辅助 trait；`body_state` 削回 ≤6 个基础动作 |
| **R5-6** | **P1** | **M1 核心安全主路径“自证确认 + best-effort 审计”未切轨**<br>[`policy.rs:150`](../../src/body/policy.rs#L150) / [`mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69) / [`kernel_runtime.rs`](../../src/body/kernel_runtime.rs)（16 行） | AI 可靠 `"confirm": true` 绕过 L2 确认；旗舰主路径仍绕开 `body-kernel` Outbox 写前审计 | 废除入参 `confirm` 改为带外一次性审批凭证；默认启用旗舰 L2/L3 接入 `body-kernel` Outbox 垂直切片，去掉 `record_best_effort` 静默丢账 |
| **R5-7** | **P1** | **macOS 宿主 `libduckdb-sys` C++ 编译阻断（R4 裁决 1 新反证）**<br>[`Cargo.toml:58`](../../Cargo.toml#L58) / [`Makefile:10-11,40`](../../Makefile#L40) | macOS 26.2 SDK 编译 `libduckdb-sys@1.20000.2` 缺 `<memory>`，本机 `cargo rustc`/`clippy` 门禁无法运行（exit 101） | 在尊重 R4 裁决 1 前提下补齐 macOS SDK/CXX 自检与 `INSTALL.md` 排障指引，发布页提供预编译二进制，并预设量化重审触发器（见第六节裁决 2） |
| **R5-8** | **P2** | **M2 剩余全表扫与脚本环境摩擦**<br>`MemoryManager` 2 处 `list_all_memories(100_000)`、0 生产 `contradiction_refs`；`retro_snapshot.py --github` macOS SSL 证书报错 | 大记忆池冷扫线性开销；自动化矛盾隔离未生效；macOS 本地运行快照脚本联网受阻 | 清理 100k 全扫与落盘自动矛盾隔离（M2 阶段）；给 `retro_snapshot.py` 补 `curl`/CA 兜底（非阻塞小修） |

### 5.2 终局 GAP 矩阵

| 终局能力维度 | R5 当前水位 | 终局要求 | GAP | 填平策略与对应里程碑 |
|---|---|---|---|---|
| 交付与构建可信度 | CI `main` 连续双红、macOS `lint-strict` 挂 `duckdb`、0 tag/0 release | 4 平台全绿、失败不发版、签名/SBOM/SLSA 验证、`install/rollback <5m` | **大（M0 阻断）** | **R5-0** 修测试竞态+O(1) 审计追补；**R5-1** 实打 `v1.2.0-rc1` 验证签发/回滚 |
| 真实外部效果证明 | `tasks.json` 外部题就绪但真实运行账本 = `0` 份、`eagle/` 仅 4 行记录 | 20 题外部任务 × 2 模型 × 2 客户端 × 3 轮次配对 A/B（Token 中位降 ≥30%，成功率不降） | **极大（核心缺口）** | **R5-1** 先跑首批 5 题 Tier-1 外部配对样本出基线；GA 前补齐 20 题全矩阵 |
| 控制面安全与架构收敛 | `confirm: true` 自证、`record_best_effort`、SPI 82 方法、双轨 0 收敛 | 100% L2/L3 Outbox 不可抵赖、带外确认、微内核主路径合一 | **大（M1 阻断）** | **R5-2** 执行 R4-B 减法 + M1 信任与 `body-kernel` 审计垂直切片 |
| 记忆代谢与长期健康 | SQLite 已止血 `f32` BLOB/3 列 trigram/`auto_sync`，但 `access_count` 脱节、缺 PG 对齐与压降回执 | 召回率 ≥95%、访问热度闭环、30 天磁盘有界、自动矛盾隔离 | **中（闭环尾伤）** | **R5-0** 收口 `access_count` 与 Linux 活体压降验算；**M2** 落地 Token Budget 与全量清理 |

---

## 六、重校准后的下一阶段 Roadmap 与可执行任务规划

为彻底终结“边加新花样边把 `main` 打红”的内耗，路线图从本轮起强制执行 **三段门控串联推进（R5-0 -> R5-1 -> R5-2）**，上一门不通过绝不开下一门：

| 阶段 | 时间窗口 | 核心目标 | 严格退出硬门（全满足才推进） |
|---|---|---|---|
| **Sprint R5-0（止血复绿期）** | 1–2 天 | 打通 CI 并消除 R4-A 留下的性能/半成品尾伤 | 1. 连续 2 次 `main` CI（含 `ubuntu-latest` / `arm64` / `macos-latest` / `PG18` / `WebUI E2E` / `Bench`）10/10 全绿；<br>2. `backfill_legacy_audit` 恢复稳态 O(1) 冷启动；<br>3. `access_count` 闭环接通至 `MemoryRecord`/`lifecycle.rs` 或避免纯读强锁；<br>4. 记录真实 Linux 活体库 `storage compact` 压缩前后体积。 |
| **Sprint R5-1（破冰发版与实证期）** | 3–5 天 | 打破“0 release + 0 外部 A/B”僵局 | 1. `v1.2.0-rc1` tag 触发 `release.yml` 成功产出四平台签名+provenance+SBOM 制品并实操 `<5m` 安装/回滚；<br>2. 补齐 `CONTRIBUTING.md` / `SECURITY.md` / `CODE_OF_CONDUCT.md`；<br>3. 跑完首批 5 题 Tier-1 外部独立任务配对 A/B（有真模型/客户端 Token 与成功率日志入库）。 |
| **Sprint R5-2（减法兑现与 M1 切流期）** | 2–3 周 | 兑现 R4-B 架构减法与 M1 不可抵赖信任切片 | 1. 删除 `contrib/gov_placement` 孤儿，冻结 9 `contrib/` + 3 发行版，拆瘦 `StorageProvider` 辅助 trait，`body_state` 削回 ≤6 动作；<br>2. 废除 `policy.rs:150` `args.get("confirm")` 自证确认，接入带外确认；<br>3. 旗舰 L2/L3 默认接入 `body-kernel` Outbox（告别 `record_best_effort`）。 |
| **M2 / M3 / M4（门控后置）** | M1 闭环后 | 记忆全量代谢、外部插件契约（Phase100.4 完整版）、多 Agent 联邦调度 | 按 [唯一活跃路线图](../src_doc/roadmap-endgame-m0-m4.md) 既定退出指标逐步解锁。 |

### 可执行任务分解清单（`T1–T9`）

| 编号 | 所属阶段 | 任务与精确改动范围 | 硬验收标准 |
|---|---|---|---|
| **T1** | **R5-0** | **根治 CI `--tests` 与 PG18 脆弱性**：排查 `f6bf6a4` 在 `ubuntu-latest` `--tests` 的 `exit 101`；将 [`tests/test_web_dashboard.rs`](../../tests/test_web_dashboard.rs) 与 [`tests/web_full_e2e.rs`](../../tests/web_full_e2e.rs) 的“先 bind 再 drop + 固定 50ms sleep”改造为直接持有已绑定 `TcpListener` 或主动就绪探测重试；排查 PG18 测试间状态隔离/时序，并在 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) 将 OS 构建矩阵评估改为 `fail-fast: false` 以便独立收集全平台诊断 | 本地循环压测 `test_web_dashboard` & `web_full_e2e` 20 次 `0` 失败；远端 `main` CI 全活跃 Job 连续 2 次绿灯并产齐 4 平台制品 |
| **T2** | **R5-0** | **消除 `backfill_legacy_audit` O(N) 启动扫描**：在 [`canonical.rs:111-154`](../../src/storage/canonical.rs#L111-L154) 利用 `canonical:audit:backfill:v1` 存储最后同步水位/总量游标，每次 `Storage::open()` 先做 O(1) 边界比对，仅在检测到 `audit_events` 新增孤行时执行增量追补 | 1.6 万行以上 SQLite 库二次打开不触发全量表扫，回归单测验证混跑增量仍能自动补齐且无断流 |
| **T3** | **R5-0** | **闭环 `access_count` 并入账 Linux 活体压缩实绩**：[`models.rs:91-116`](../../src/storage/models.rs#L91-L116) 补齐 `access_count`，[`lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) 读取真实值；[`hybrid.rs`](../../src/memory/hybrid.rs) 向量/图谱命中纳入统一去重计数（或批量/延迟刷新减轻读路径锁竞争）；对齐 PG/DuckDB 基础回归并在 Linux 主机运行 `agent-body storage compact` 记下前后体积对比 | `lifecycle` 单测验证高频召回记忆衰减延缓、冷记忆降权；活体 `body.db` 压缩降幅实测达 ≥65% 并回填台账 |
| **T4** | **R5-0** | **macOS `duckdb` 工具链自检 + 复盘脚本小修**：在 `Makefile`/`INSTALL.md` 补充 macOS CLT/Xcode C++ 头文件检测报错提示与配置指引；修复 [`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) 在 macOS Python 缺少根证书时优雅回退 `curl`（并补齐本轮发现的新探针） | macOS 本机有清晰 SDK 诊断指引且 `retro_snapshot.py --github` 正常出数不报 SSL 异常 |
| **T5** | **R5-1** | **补齐开源社区最低治理文件**：新增仓库根目录 `CONTRIBUTING.md`（含本地构建、门禁命令、DuckDB macOS 提示）、`SECURITY.md`（安全上报通道）与 `CODE_OF_CONDUCT.md` | 三份文件落地且内链均有效 |
| **T6** | **R5-1** | **实打 `v1.2.0-rc1` tag 并演练 `<5m` 安装与回滚**：先确认 GitHub `release` environment 审批人规则与 `v*` 保护，再打 tag 跑通 [`release.yml`](../../.github/workflows/release.yml) 产出的签名、SLSA provenance、SBOM 与四平台 smoke，实操从 `1.1.0` 升级至 `rc1` 并回滚 | `make verify-release`（含签名模式）全通过，安装与回滚实测均 `<5 分钟` |
| **T7** | **R5-1** | **跑通 Tier-1 首批 5 题外部独立任务配对 A/B**：选取 `tasks.json` 中 5 道高独立性外部任务（如 DBA 慢查询、脚本迁移、开源项目排障），落实沙箱夹具，完成 `control` vs `treatment` 真机配对执行并落盘至 `~/.agent-body/eval/real_tasks` | `~/.agent-body/eval/real_tasks` 产出可复现真实 JSON/汇总报告，真实 Token/成功率对比写入 R6 基线 |
| **T8** | **R5-2** | **落地 R4-B 架构减法与 `body_state` 拆分**：移除 [`contrib/gov_placement`](../../contrib/gov_placement/Cargo.toml)；9 个扩展+3 发行版迁入/标为 `experimental`；从 [`spi.rs`](../../src/storage/spi.rs) 剥离 `Bench`/`AWR`/`Mesh` 辅助 trait；将 `core10` 的 `body_state` 削至 ≤6 个核心状态查询动作并移出报错的 `audit_pending_intents` | `arch_boundary_check` & `evolution-check` 更新清单零漂移，`core10` Schema 进一步瘦身，工作区默认编译焦点回归单一控制面 |
| **T9** | **R5-2** | **落地 M1 安全信任与 `body-kernel` 审计垂直切片**：废除 [`policy.rs:150`](../../src/body/policy.rs#L150) `args.get("confirm")` 自证逻辑，引入带外一次性审批 token/终端交互凭证；让 [`mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69) 高危 L2/L3 动作真正切换至 `body-kernel` 写前 Outbox 强落盘 | 负测证明 AI 自传 `"confirm": true` 被拒；模拟审计写入失败时 L2/L3 执行被阻断且恢复时无重复、无静默丢账 |

### 三条不可逾越的止损红线

1. **红线 1（发布即冻结纪律）**：**R5-0 未连续 2 次绿灯前，拒绝合入任何非修 CI / 非修 R4-A 尾伤的 PR**（严禁再出现“顺手改 Web/加命令”）。
2. **红线 2（零实测不开大手术）**：**T7 首批外部 A/B 数据未入账前，禁止解锁 M2 新特性，也禁止解冻 `src/audit/eagle/` 新增任何业务逻辑**。
3. **红线 3（单提交单边界）**：R5-0、R5-1、R5-2 严禁在同一 PR 里跨阶段混写；`policy.rs`、`kernel_runtime.rs`、`spi.rs` 各自按独立小 PR 验证推进。

---

## 七、需创始人拍板的两个关键决策

### 决策 1：R5-0 复绿后，如何安排发版与 R4-B 减法的先后序？

- **方案 A（推荐）：先打 `v1.2.0-rc1` + 跑 Tier-1 5 题外部 A/B（R5-1），再进 R4-B 大减法（R5-2）**
  - **收益**：`rc1` 早已定位为“预发布 canary”，`5d6e1aa` 与 `d6378b2` 的 SQLite 止血已经解决真实升级痛点；先花 3–5 天打破“五轮零发版、零外部 A/B”心魔并拿到真实用户/模型基线，后面的 R4-B 架构拆解与 `eagle/` 去留才终于有了外部证据支撑，而不是靠感觉做减法。
  - **代价**：`rc1` 内仍暂时带着 `gov_placement` 与尚未全接通的 `access_count` 优化外围，需在发布说明明确标注 canary 边界（L2/L3 fail-closed 待 M1/R5-2 完结）。
- **方案 B：等 R4-B 减法和 M1 信任切片（R5-2）全做完再打 `v1.2.0-rc1`**
  - **收益**：对外拿出的首个 `rc1` 结构更干净、安全性更高。
  - **代价**：把外部发版和外部 A/B 再推迟 2–4 周，极高概率在半途继续出现新需求插队、连续第 6/7 轮停留在零外部验证。
- **方案 C：直接在 R5-0 后发 `v1.2.0` 正式版（GA）**
  - **风险与否决理由**：当前 `policy.rs:150` 仍可由参数自证 `confirm`、L2 仍走 `record_best_effort`、外部 A/B 为 0，直接标 GA 严重违背“M1 P0 未闭环不宣称可信生产”的既定战略纪律。

> **建议拍板方案 A**：M0 与 R5 的头号敌人是“延迟外部反馈”，先发合规的 `rc1` canary 拿到真刀真枪的数据，再做有据可依的 R5-2 减法，确定性最高。

### 决策 2：面对 macOS `libduckdb-sys` C++ 阻断新反证，是否调整 R4 裁决 1？

- **方案 A（推荐）：尊重并维持 R4 裁决 1（保留 `duckdb` 强制依赖），同步落地工程兜底并预设“量化二审触发器”**
  - **做法**：不立即重构 `Cargo.toml:58`；在 R5-0 补全 macOS CLT/SDK 检测提示与构建环境变量兜底，在发布页强推预编译二进制（消除终端用户本地编译 C++ 需要），同时立下硬触发规矩：**若未来 30 天内因 `libduckdb-sys` C++ 编译再引发任意 ≥2 次 CI 红灯/宿主门禁阻断，或 `duckdb` 相关维护耗时超过全部存储工作量 25%，则自动触发二审转为 `--features duckdb-backend` opt-in。**
  - **利弊**：避免决策朝令夕改破坏工作节奏，保留多源连接器策略定位，同时用清晰量化阀兜住尾部风险。
- **方案 B：依据本次 macOS 失败新反证，立刻推翻 R4 裁决 1 将 `duckdb` 改为 opt-in feature**
  - **利弊**：可立即扫除 macOS 本地 C++ 编译障碍并瘦身默认包；但直接改变刚拍板一天的核心产品依赖定位，且会占用 R5-0/R5-1 宝贵工时去拆分条件编译与 CI 矩阵。

> **建议拍板方案 A**：先修通 CI、切出 `rc1`、跑出外部 A/B，用客观成本计数器监控 DuckDB 问题是否再次阻塞研发，到点按门槛果断切换即可。

---

*历史复盘锚点：本文承接并补充 [R1](2026-12-01-agent-body-endgame-review.md)、[R2](2026-12-02-agent-body-r2-canary-and-gap-review.md)、[R3](2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) 与 [R4](2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) 档案，不覆盖既有结论；所有后续执行对齐 [`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)。*
