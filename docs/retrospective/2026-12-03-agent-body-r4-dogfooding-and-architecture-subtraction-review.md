# Agent Body 第四轮复盘：18 天活体狗粮系统深剖与架构减法双轨裁决

> 复盘时间：2026-12-03 16:48 CST（Asia/Shanghai）
> 复盘对象：`agent-body` @ `main`（`5d6e1aa`，v1.2.0-rc1 预发布版基线；本机现网运行版本：`/usr/local/bin/agent-body 1.1.0`）
> 活体观测范围：`~/.agent-body/`（2026-11-15 至 2026-12-03 连续 18 天真实运行态聚合统计，脱敏零原文暴露）
> 前序基线：[首轮终局复盘（R1）](2026-12-01-agent-body-endgame-review.md) · [第二轮复盘（R2）](2026-12-02-agent-body-r2-canary-and-gap-review.md) · [第三轮复盘（R3）](2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md)
> 唯一活跃路线图：[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)

---

## 先看结论：从“发版工程修路”转回“本体生命体征与架构做减法”

第三轮复盘埋下的发版底座隐患，已经在 `5d6e1aa` 与 GitHub Actions Run `47031916338` 中一次性扫平：CycloneDX SBOM 错配（此前 781B 空壳问题）、`1.2.0-rc1` 多处版本漂移以及外部评测账本留在 `/tmp` 易失路径这三件事全部闭环，`10/10` 活跃 CI Job 绿灯产出 `5` 份干净制品（四平台二进制压缩包 `34.62–40.99 MB` 与 benchmark 报告，`Relate` 实验轨按预期跳过）。

换句话说，**“能不能打包发版”已经不是主要矛盾；真正决定项目未来 90 天生死的，是先把 tag/release 放到一边，直面两个一直被工程仪式感掩盖的内部真相**：

1. **只靠跑 744 个单测根本看不出活体系统的慢性失血。** 在本机连续跑了 18 天真实工作流（`2026-11-15`–`2026-12-03`）的 `~/.agent-body/` 里，单机数据库 `body.db` 已经膨胀到 **`536.35 MiB`**（`137,305` 页），其中向量竟然用 JSON 文本存储、Trigram FTS5 被灌入长文本吃掉 **`152.37 MiB`**；记忆库 **`98.8%`（`1,270 / 1,286`）都是 `archived`**，其中 **`1,006` 条是 `hook:edit_file` 自动刷出来的碎片**，而老库升级 SQL 会把所有历史记忆一键标成 `trust_level='low'`，新版本一上线就会“升级即失忆”；审计三路狂写却出现 **`kernel_event_log` 在 `2026-12-02T00:44:23Z` 静默断流**，把双写吞错演成了现实事故。
2. **我们同时供养着两套互不连通的系统、三套存储后端和一万行零实证收益的控制器。** 全仓 **`227,785`** 行资产里，旗舰单体（`src/` `126,525` 行）只引入了 12 个 `contrib/` 插件中的 **2 个**（`ext-mem-pg-tx`、`ext-graph-relate`），而微内核与瘦发行版（`kernel/` + 3 个 `distributions/`）挂着**另外 9 个**旗舰完全不用的扩展；`contrib/gov_placement`（`696` 行）更是全仓 **0 消费者**的孤儿。同时 `Cargo.toml:58` 把重型 C++ 依赖 `duckdb (bundled)` 写死成默认必填，不仅把每次修改都变成 3 套后端、`82` 个 `StorageProvider` 方法的三重苦役，还直接推高了 Linux CI 编译内存与发布包体积；`src/audit/eagle/` 写了 **`10,417`** 行，活体库里 `eagle_effects.jsonl` 却只有 **`4` 行**。

### 第一性原理与 90 天概率判断

以终局北极星——**“质量不降前提下，每个可信完成任务的 Token、磁盘、纠错、返工与安全风险全成本持续下降”**——倒推：一个 Host Control Plane 如果自己单机半个月就涨出半个 GB 废料、升级先失忆、三份日志互打架、改一个存储字段要维护三种 SQL 方言再拖着两套不相干的发行版代码树，它的**系统自身复杂度斜率已经超过了产品验证收益斜率**。

- **边界与假设**：以下推演基于对当前主干 `5d6e1aa` 与 `~/.agent-body/`（运行 `/usr/local/bin/agent-body 1.1.0`）的实盘观测，暂不包含外部用户尚未提交的 20×2×2×3 真实模型 A/B 账本（该维度仍待下一步外部夹具实跑）。
- **如果只继续堆 M1/M2 新特性而跳过减法与活体止血**：未来 90 天内，升级后狗粮自用信任崩塌、3 倍存储税拖慢每次改动、双轨持续失同步导致工程失速的概率预计在 **70%–80%**。
- **如果按本轮 R4 路径先打两针强心剂（R4-A 活体外科手术 + R4-B 架构减法裁决）**：单机狗粮磁盘预计直接削掉 **70%–80%**、历史记忆免于升级归零、审计主路径恢复确定性、`duckdb` 从默认热路径解绑后编译与产物体积同步瘦身，项目跨过 M0→M1 进入正向复利的概率可提升至 **75%–85%**。

---

## Part A：活体狗粮系统（`~/.agent-body/`）与 Hooks / 存储 / 记忆 / 审计深剖

> 严守隐私边界：本节所有数据均为只读模式下提取的聚合同计、页大小分布、行计数与代码位置引用，不读取、不打印任何真实记忆文本、具体业务路径或事件载荷明细。

### A1. 536.35 MiB 的磁盘真相：JSON 向量税与 Trigram FTS5 失控

截止 `2026-12-03 16:48 CST`，活体库 `~/.agent-body/body.db` 物理体积 **`562,401,280 B`（`536.35 MiB`）**，由 `137,305` 个 4KB 页组成（`WAL` 模式，`freelist = 489` 页，说明不是碎片空洞，而是实打实的数据和索引页）。用 `dbstat` 按对象拆解，前三大物理户头一口气吃掉了 **`86.39%`（`463.33 / 536.35 MiB`）**：

| SQLite 对象 (`dbstat`) | 占用空间 | 占全库比例 | 规模与表观事实 | 根因定位 |
|---|---:|---:|---|---|
| `assets` 表主体 | `290.31 MiB` | `54.13%` | `22,049` 行（`21,307` active / `742` missing；`21,949` 行落入 `deep` 扫描层级） | [`assets.rs:731`](../../src/storage/sqlite_provider/assets.rs#L731) 等处把浮点向量序列化为 **JSON 文本** |
| `assets_trigram_fts_data` | `152.37 MiB` | `28.41%` | 模糊子串检索倒排表 | [`schema.sql:152-178`](../../src/storage/schema.sql#L152-L178) 把超长 `desc_kv`、`content_text` 全喂给 `trigram` |
| `assets_fts_data` | `20.65 MiB` | `3.85%` | 标准 `unicode61` 全文倒排表 | 同等语义文本量，开销仅为 trigram 的 **1/7.4** |
| `kernel_event_log` | `15.91 MiB` | `2.97%` | `15,392` 行（`body_checkpoints = 0`） | 全量双写 + 无 TTL/归档 + 自 `12-02` 起静默断流 |
| `memories` 表主体 | `13.94 MiB` | `2.60%` | `1,286` 行（`16` active / `1,270` archived） | 同样踩中 JSON 文本向量（单列 `12.05 MiB`）与无归档瘦身 |
| `audit_events` + `idx_audit*` | `12.47 MiB` | `2.33%` | `16,103` 行（表 `6.57 MiB` + 索引 `5.90 MiB`） | 仅增不减，无轮转/留存上限 |

继续向下挖，有两个极其典型、性价比极高的确定性根因：

1. **用 JSON 文本存高维浮点向量（实测 `5.18×` 无谓空间膨胀）**
   - 在 `assets` 表全部 `22,049` 行中，`embedding` 列的 SQLite 类型 **100% 是 `text`**；其中 `21,695` 行非空，平均每条 **`10,378.5 B`**（最大 **`16,057 B`**），单这一列就占 **`225,161,753 B`（`214.73 MiB`）**；`memories` 表的 `embedding` 同样 100% 为 `text`，`1,286` 行再占 **`12,632,661 B`（`12.05 MiB`）**（非空均值 `13,199.6 B`）。
   - 随手抽样一条 768 维向量实测：JSON 字符串格式长 **`15,929 B`**；如果改为小端 `f32` 原生二进制 `BLOB`，只需 `768 × 4 =` **`3,072 B`**（直接压缩 **`5.18×`**）；若存储层用 `f16` 量化更只需 **`1,536 B`**（压缩 **`10.37×`**）。源码落点清清楚楚写在 [`assets.rs:731`](../../src/storage/sqlite_provider/assets.rs#L731)、[`memory.rs:40`](../../src/storage/sqlite_provider/memory.rs#L40) 与 [`facts.rs:424`](../../src/storage/sqlite_provider/facts.rs#L424) 的 `serde_json::to_string(embedding)`。
   - **副作用不只是磁盘**：每次加载记忆或扫描向量都要 `serde_json::from_str` 逐字符解析十几个 KB 的小数字符串，CPU、内存分配与 SQLite 页面缓存全部跟着挨宰。
2. **把长文本全喂给 `assets_trigram_fts`（吃掉 `152.37 MiB`）**
   - 对照 `assets_fts_data`（`20.65 MiB`）与 `assets_trigram_fts_data`（`152.37 MiB`）可以一眼看出荒谬所在：[`schema.sql:152-178`](../../src/storage/schema.sql#L152-L178) 与 [`assets_search.rs:224-241`](../../src/storage/sqlite_provider/assets_search.rs#L224-L241) 把 `(path, description, desc_kv, tags, content_text)` 五列统统塞进 `tokenize='trigram'` 虚拟表。
   - 活体库里 `desc_kv` 累计 **`26,060,856 B`（`24.85 MiB`）**、`content_text` 累计 **`5,817,224 B`（`5.55 MiB`）**、单行 `content_text` 最大达到 **`125,830 B`**。Trigram 会对每一个 3 字符滑动窗口建倒排记录，拿它去索引代码正文和长键值摘要，属于典型的“大炮打蚊子还炸穿自家地板”。Trigram 只需要覆盖 `path`、`tags` 和短 `description`，长正文检索本来就有 `assets_fts`（`unicode61`）。

> 算一笔账：仅 **二进制 `f32` BLOB + Trigram 剥离长字段** 两刀下去，活体 `body.db` 的 `463 MiB` 高占比区就会立减超过 **320 MiB**，而检索召回能力一分不丢。

### A2. 记忆系统的三重慢性病：自动编辑灌水、升级即失忆、`access_count` 死字段

如果说存储膨胀只是“慢性肥胖”，那么活体 `memories` 表的健康度检查已经亮起**产品核心价值层面的红灯**：

- **98.8% 已被归档，`hook:edit_file` 把工作台当记忆库刷**
  活体 `memories` 共 `1,286` 行，其中 **`1,270` 行（`98.76%`）状态为 `archived`**，真正在线可召回的 `active` 仅剩 **`16` 条**，`pinned = 0`，有矛盾引用的行 `= 0`。按 `source_agent` 拆解来源构成：

  | 来源 (`source_agent`) | `archived` 行数 | `active` 行数 | 合计占比 | 诊断 |
  |---|---:|---:|---:|---|
  | `hook:edit_file` | `1,002` | `4` | `78.2%` | 编辑一次文档写一条 `note` 并归档旧版，制造海量僵尸行 |
  | `session_close` | `173` | `3` | `13.7%` | 会话收尾沉淀，多为历史归档项 |
  | `hook:write_file` | `66` | `4` | `5.4%` | 新写文件自动沉淀，同样滚雪球归档 |
  | `user_feedback.md` | **`29`** | **`0`** | `2.3%` | 高价值用户反馈全部落入归档 |
  | `sleep_time_compactor` | `0` | `3` | `0.2%` | 睡眠蒸馏有效，但体量极微弱 |
  | `cli` / 会话 Agent 显式写入 | `0` | `2` | `0.2%` | 真正人工/Agent 主动写入仅 `2` 条 |

  打开 [`src/hooks/auto_sync.rs:161-215`](../../src/hooks/auto_sync.rs#L161-L215)，真相一目了然：只要触发 `.md` / `.toml` / `.json` / `SKILL.md` 的写入或编辑，系统就会调用 `list_all_active_memories(500)` 全量拉取比对，把前一条标记成 `archived`，再插入一条全新的 `MemoryRecord { provenance: "hook:auto_sync", trust_level: "medium", confidence: 0.6, memory_type: "note" }`。每次改动都生成一条 10KB+ 向量行并把前一版本变成带着 10KB 向量的废行永不清理——**把文件变更台账与高纯度海马体长期记忆混为一谈**。

- **隐蔽的 P0“升级即失忆”陷阱**
  查看老库升级迁移逻辑 [`schema_reconcile.rs:203-205`](../../src/storage/sqlite_provider/schema_reconcile.rs#L203-L205)：给旧库补齐 M2 新字段时，`trust_level` 统一填 **`DEFAULT 'low'`**、`provenance` 填 `'unknown'`、`confidence` 填 `0`。实测活体库 `1,286` 条现存记录里，**`100%`（1,286/1,286）全是 `('low', 0.0, 'unknown')`**。
  问题在于：M2 的新查询路径 [`memory.rs:102,133,167`](../../src/storage/sqlite_provider/memory.rs#L102-L167) 全部硬编码了严格过滤门槛 `AND trust_level IN ('medium', 'high')`！
  这意味着：**一旦当前运行着 `1.1.0` 的老用户在升级到 `1.2.0-rc1` 时完成 Schema 自愈，原有 100% 历史记忆会瞬间从默认 FTS / 模糊召回中“蒸发”**；而接下来随便编辑几个 `.md` 文件，`auto_sync.rs` 靠着硬编码的 `trust_level = "medium"` 反而霸占默认召回池——典型的“劣币驱逐良币”。

- **`access_count` 是彻头彻尾的僵尸字段**
  活体库全部 `1,286` 条记忆的 **`SUM(access_count) = 0`**。全仓库检索 `src/` 下所有 `access_count` 引用，一共只有 **3 处**：[`lifecycle.rs:26`](../../src/memory/lifecycle.rs#L26) 结构体定义、[`lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) 硬编码写死 `access_count: 0`，以及 [`schema_reconcile.rs:202`](../../src/storage/sqlite_provider/schema_reconcile.rs#L202) 建列语句。整个源码库中 **0 条 `UPDATE ... access_count`**，所谓基于访问热度判断记忆衰退或提升的机制目前完全没有接通。

### A3. 审计三写膨胀、`kernel_event_log` 静默断流实证与高噪账本

在 18 天活体运行期内，本机积累了 **3 份互不清理、合计超过 `41 MiB`** 的只增审计记录：

1. **`audit_events`（SQLite）**：`16,103` 行（表 `6.57 MiB` + 索引 `5.90 MiB`；`12,055 IN_AGENT` / `4,048 OUT_OF_AGENT`），覆盖 `2026-11-22T05:53:50Z` 至 `2026-12-03T08:48:13Z`。
2. **`kernel_event_log`（SQLite）**：`15,392` 行（`15.91 MiB`，`body_checkpoints = 0`）。
   **最惊险的现场实证与根因定位**：`2026-12-01` 时它还与 `audit_events` 保持逐行镜像（同为 `206` 条）；但自 **`2026-12-02T00:44:23.409Z` 起 `kernel_event_log` 彻底静默停止增长**——`12-02` 当天 `audit_events` 记了 `633` 条，`kernel_event_log` 止步于 `122` 条；`12-03` 截至采样时刻 `audit_events` 又增 `200` 条，`kernel_event_log` **`0` 条**。
   复盘追踪根因如下：活体库中已存在 `canonical:audit:backfill:v1` 标记行（`2026-12-02T00:35:06.116769131+00:00`），且后续仍存在旧版 `1.1.0` 常驻进程向 `audit_events` 单写；而新版 [`canonical.rs:113-115`](../../src/storage/canonical.rs#L113-L115) 只要见 `MARKER_EVENT_ID` 就无条件 `return Ok(0)`，既无法增量追补 `audit_events` 新增行，也没有断流告警。这就是 M1 路线图所警告的“best-effort 双写迟早静默分裂”在生产环境里的活标本。
3. **`audit_chain.jsonl`（磁盘防篡改链）**：[`audit/chain.rs:318-375`](../../src/audit/chain.rs#L318-L375) 已经写到 **`28,846` 行 / `13.73 MiB`**，同样没有任何按体积/时间轮转或归档机制。统计前五大写入源，全是极高频、极低风险的常规动作：
   - `memory_op:pg_tx_append`：**`5,756`** 条
   - `hook_pre_guard:read_file`：**`4,981`** 条（连一次普通 `read_file` 都上哈希防篡改链！）
   - `hook_pre_guard:edit_file`：**`1,609`** 条
   - `hook_pre_guard:write_file`：**`1,366`** 条
   - `perf_awr:perf_snapshot`：**`909`** 条
   单这 5 项就占了全部链条记录的 **50.7%**。把高危 L2/L3 不可抵赖账本和 L0 只读动作混写进同一条每写入都要线性扫描建链头的 JSONL 文件，既拖慢 Hook 延迟（也是此前 W4 热路径飙到 575ms 的历史诱因之一），又让真正的 L2/L3 审计埋在茫茫噪音里。

### A4. `src/hooks/` 真实主力体检与活体 90/10 极度偏态分布

- **精确核查 `src/hooks/`（`16,112` 行，全库第 2 大目录）**：此前直觉容易误以为 `bridge.rs` 是千行生产巨兽，实查后须做事实纠偏——[`bridge.rs`](../../src/hooks/bridge.rs) 全文 `1,459` 行中，生产代码只有 `266` 行，测试代码占了 `1,193` 行；`src/hooks/` 真正厚重的生产主力是 [`token_guard.rs`](../../src/hooks/token_guard.rs)（`881` 生产行 / 总 `1,116` 行）、[`replay_bench.rs`](../../src/hooks/replay_bench.rs)（`874` / `1,016`）、[`token_audit_helpers.rs`](../../src/hooks/token_audit_helpers.rs)（`747` / `747`）、[`diagnoser.rs`](../../src/hooks/diagnoser.rs)（`732` / `827`）、[`read_ledger.rs`](../../src/hooks/read_ledger.rs)（`717` / `1,012`）与 [`distill.rs`](../../src/hooks/distill.rs)（`662` / `765`）。
- **临时文件治理冰火两重天**：值得肯定的是 [`distill.rs:531,548-560`](../../src/hooks/distill.rs#L531-L560) 自带 `prune_old_distill_logs` 滚动淘汰，活体 `tmp/distill/` 稳稳控制在 `44` 个文件 / `1,019.9 KiB`；但旁边的 `tmp/remedy/` 缺乏清理逻辑，已经堆积 **`164`** 个零散文件（外加遗留 `agy_rx_*.txt` 临时文件）。
- **功能使用率呈极端 90/10 偏态**：活体 18 天中，Hooks 守卫、资产检索、记忆与因果台账被高频调用（`effectiveness_ledger` 有 `296` 行，不过列名/历史项里仍残留更名前的旧项目前缀，`config` 表也还留着旧前代命名 `*_version = 0.2.0` 键值）；与此同时，大量高工程成本表几乎零消费：**`mesh_dialogues = 0`、`mesh_transfers = 0`、`coordination_locks = 0`（但孤立残留了 `38` 行 `lock_wait_queue`）、`body_checkpoints = 0`、`ab_evaluations = 1`、`external_services = 1`**。

---

## Part B：架构减法与双轨裁决（微内核 vs 旗舰单体）

### B1. 22.78 万行仓库全貌与“平行演进税”

全仓 9 个核心目录累计 **`227,785` 行**：

| 目录 | 总行数 | 定位 | 结构观察 |
|---|---:|---|---|
| `src/` | `126,525` | 旗舰单体主实现 | `src/storage`（`17,730`）+ `src/web`（含资产 `17,623`，纯 `.rs` `9,208`）+ `src/hooks`（`16,112`）+ `src/audit`（`12,709`）+ `src/benchmark`（`7,761`）五块占了 **58%** |
| `kernel/` | `11,258` | 微内核与 SDK | `body-kernel` `8,683` + `body-sdk` `2,090` + `body-protocol` `485` |
| `contrib/` | `14,643` | 12 个外置扩展 crate | **核心悖论所在地**：绝大多数不进旗舰（见 B2） |
| `distributions/` | `2,377` | 3 个瘦发行版二进制 | `aiops-probe` `978` + `kernel-minimal` `836` + `dba-sentinel` `563` |
| `tests/` | `11,878` | 集成测试与外部评测框架 | 已含 `tests/real_tasks/` |
| `scripts/` | `14,277` | 构建/演进检查/文档对齐脚本 | 包含门禁、公民审计与发布工具链 |
| `docs/` | `25,051` | 手册/设计/路线图/复盘 | 体量庞大但依赖索引与唯一活跃路线图收敛 |
| `presentation/` | `20,039` | 16 份独立 HTML 演说课件 | 纯演说与门禁维护（R3 已解除版本号每轮全量改写） |
| `skills/` | `1,737` | Agent 内置技能包 | 复盘、工作流等固定技能 |

仅 `docs/` + `presentation/` + `skills/` 的非编译治理与传播文本就有 **`46,827` 行**（若加上 `scripts/` 治理脚本更是 **`61,104` 行**，接近核心源码 `src/` 的一半）。

### B2. 两个互不相交的平行世界（Disjoint Dual-World 铁证）

R2 首次点出“微内核与旗舰双轨割裂”，R4 通过解析全仓所有 `Cargo.toml` 依赖边拿到了一刀见血的实证：

- **世界 A（旗舰单体 `agent-body`，`126,525` 行）**
  根 [`Cargo.toml`](../../Cargo.toml) 声明了 Workspace 里的全部 12 个 `contrib/` crate，但旗舰主包实际只引入了 **2 个**：`ext-mem-pg-tx`（`4,244` 行）和 `ext-graph-relate`（`2,844` 行）；这 2 个 crate 反而**没有任何一个瘦发行版使用**。而旗舰与 `body-kernel` 之间的桥 [`src/body/kernel_runtime.rs`](../../src/body/kernel_runtime.rs) 生产代码仅有 **16 行**（总计 64 行含单测），且只读 `pending_audit_intents`，至今锁在默认关闭的 `kernel-runtime` feature 后面，旗舰 `L2/L3` 写主路径零接入。
- **世界 B（微内核 + 3 个瘦发行版）**
  `distributions/aiops-probe`、`distributions/dba-sentinel`、`distributions/kernel-minimal` 消费 `kernel/`（`11,258` 行）与 **另外 9 个 `contrib/` crate**（`fdw_cmdb_ticket` `611`、`hook_audit_siem` `546`、`hook_auth_mtls_rbac` `476`、`hook_gov_compliance` `404`、`idx_fts_fuzzy` `911`、`obs_telemetry` `876`、`probe_db_engines` `871`、`probe_jvm_middleware` `736`、`probe_linux_ops` `1,428`，合计 **`6,859` 行**）——而这 9 个 crate 在旗舰 `agent-body` 里 **0 消费者**！
- **彻底孤儿（0 消费者）**
  [`contrib/gov_placement`](../../contrib/gov_placement/Cargo.toml)（`ext-gov-placement`，`696` 行）：在**整个 Workspace 所有二进制与库中没有任何包依赖它**。

这意味着目前整个 `kernel/` + 9 个 `contrib/` + 3 个 `distributions/` 加起来超过 **两万行代码**，在日常真实狗粮场景和旗舰默认运行链路中**处于“只参与编译和测试、不承担任何生产控制面责任”的悬浮状态**。

### B3. 三存储后端税与默认捆绑 `duckdb` C++ 巨兽

- **`17,730` 行里的三重税收**：`src/storage/` 中，[`sqlite_provider`](../../src/storage/sqlite_provider)（`4,723` 行）+ [`duckdb_provider`](../../src/storage/duckdb_provider)（`3,780` 行）+ [`pg_provider`](../../src/storage/pg_provider)（`3,777` 行）合计 **`12,280` 行**。每给系统加一个表、一列或一个契约（如 R4-A 的 BLOB 向量、M2 信任字段），都要被迫复制三份方言迁移、三份行映射和三份契约测试。
- **默认强制绑定 DuckDB 是 CI 与体积的最大拖油瓶**：[`Cargo.toml:58`](../../Cargo.toml#L58) 把 `duckdb = { version = "1.20000.2", features = ["bundled", "chrono"] }` 设为**非可选默认依赖**。恰恰是它带来了三个重负：① 从源码编译整套 DuckDB C++ 引擎，直接制造了 Linux CI 编译内存爆炸（此前屡次触发退出码 `143` OOM）和 macOS Clang 工具链脆弱性；② 单个跨平台 release 二进制解压/打包高达 `34.62–40.99 MB`，且运行时强拖 `libstdc++.so.6`；③ 而反观活体 `~/.agent-body/` 狗粮实例与默认主路径，实际日常持久化完全依赖 SQLite（+ 可选 PG），DuckDB 几乎只是“为了证明三引擎兼容而在 release 里随身背着的一块 30MB 铁饼”。
- **`StorageProvider` 的 82 方法过载**：[`src/storage/spi.rs`](../../src/storage/spi.rs) 的 `StorageProvider` trait 已累计到 **`82` 个方法**——包含资产扫描/读写、图谱事实、依赖边、记忆、Mesh 对话/文件传输、Benchmark/AB 评估、审计、落盘推荐、环境指纹/GC 等全部混合职责。其中接近 **46%（如 Mesh、A/B 报告、环境 GC、部分高频辅助查询）** 根本不该逼着每个存储后端全量实现。

### B4. 10,417 行 `src/audit/eagle/`：体量占审计模块 82%，现实产出力待验证

`src/audit/` 共 `12,709` 行，仅 [`src/audit/eagle/`](../../src/audit/eagle) 一个子系统就独占 **`10,417` 行（`81.97%`）**。但检查活体 `~/.agent-body/` 18 天真实痕迹：

- `eagle_effects.jsonl`：**`4` 行**
- `eagle_injections.jsonl`：**`28` 行**
- `eagle_snapshots.jsonl`：**`319` 行**

用一个接近 10.5k 行的精密自适应控制子系统，在 18 天高强度编码狗粮下仅仅留下了 4 条效果记录——这证明 `eagle/` 是典型的**“工程设计想象跑在实证之前”**的重型外挂。在外部真实任务 A/B 测试尚未证明它能带来稳定净收益（`Token/质量/安全性`）之前，绝不应该继续往里投研发工时，而应先功能冻结并保留轻量级观测开关。

---

## 问题总账（R4-P0 / R4-P1 / R4-P2）与终局 GAP 矩阵

| 编号 | 级别 | 问题与精确落点 (`file:line` / 活体数据) | 实测后果与影响面 | 验收退出标准 |
|---|---|---|---|---|
| **R4-1** | **P0** | **升级即失忆 + `auto_sync` 垃圾刷屏 + 死字段 `access_count`**<br>[`schema_reconcile.rs:202-205`](../../src/storage/sqlite_provider/schema_reconcile.rs#L202-L205) / [`memory.rs:102,133,167`](../../src/storage/sqlite_provider/memory.rs#L102-L167) / [`auto_sync.rs:161-215`](../../src/hooks/auto_sync.rs#L161-L215) / [`lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) | 老库 100% 记忆迁成 `low`，升级 `1.2.0-rc1` 后默认召回归零；`98.8%` 归档与 `1,006` 条文件编辑垃圾淹没海马体；`SUM(access_count)=0` | 老库高可信/人工源合理继承信任等级；`auto_sync` 不再向 `memories` 狂写文件流水账；召回真实递增 `access_count` |
| **R4-2** | **P0** | **`kernel_event_log` 静默断流 + 审计三写无界 + `read_file` 污染防篡改链**<br>活体库 `2026-12-02T00:44:23Z` 断流 / [`audit/chain.rs:318-375`](../../src/audit/chain.rs#L318-L375) | `kernel_event_log` 漏记 `12-02` 后期及 `12-03` 全部事件；`41+ MiB` 无轮转审计里一半是 `pg_tx_append`/`read_file` 噪音 | 排查并修复 `kernel_event_log` 断流根因；`read_file` 移出强哈希链并设定天数/大小轮转与归档保留 |
| **R4-3** | **P0** | **向量 JSON 文本膨胀 `5.18×` + Trigram FTS5 吞掉 `152.37 MiB`**<br>[`assets.rs:731`](../../src/storage/sqlite_provider/assets.rs#L731) / [`memory.rs:40`](../../src/storage/sqlite_provider/memory.rs#L40) / [`facts.rs:424`](../../src/storage/sqlite_provider/facts.rs#L424) / [`schema.sql:152-178`](../../src/storage/schema.sql#L152-L178) | 半个月单机 `body.db` 涨至 `536.35 MiB`（`embedding` `226.78 MiB` + `trigram` `152.37 MiB` 占 70%+） | 新写入切换小端 `f32` BLOB（读取双兼容 JSON/BLOB）+ 提供迁移压缩路径；`assets_trigram_fts` 移出 `desc_kv`/`content_text`；单机狗粮体积压降 ≥65% |
| **R4-4** | **P1** | **默认捆绑 `duckdb` C++ 巨兽与三存储后端税**<br>[`Cargo.toml:58`](../../Cargo.toml#L58) / `12,280` 行三后端 + [`spi.rs`](../../src/storage/spi.rs) `82` 方法 | 拖累 Linux/macOS CI 内存与编译时间、单包 35–41 MB、每次表改动承三倍工程税 | 裁决并落地 `duckdb` 降级为 opt-in feature；硬冻结 `StorageProvider` 只拆不增，逐步剥离非核心辅助子 trait |
| **R4-5** | **P1** | **双轨平行宇宙割裂 & `ext-gov-placement` 0 消费者孤儿**<br>[`kernel_runtime.rs`](../../src/body/kernel_runtime.rs)（`16` 生产行） / [`contrib/gov_placement`](../../contrib/gov_placement) | 旗舰与 9 个 `contrib/`+3 个发行版完全不相交；`696` 行孤儿无人引用；L2/L3 仍走 `record_best_effort` | 清理 0 消费者孤儿；冻结或划入 `experimental/`，全力打通旗舰 L2/L3 写主路径向 `body-kernel` Outbox 切流 |
| **R4-6** | **P2** | **10.4k 行 `eagle/` 零实证、临时/孤儿表残留、历史遗留命名**<br>[`src/audit/eagle/`](../../src/audit/eagle)（`10,417` 行 vs `4` 效果行）/ `tmp/remedy/`（`164` 文件）/ `lock_wait_queue=38` | 高维护面分散重心；磁盘垃圾与孤儿队列行长期滞留 | 冻结 `eagle/`；复用 `distill.rs` 清理机制管住 `tmp/remedy/`；定时清理孤儿 `lock_wait_queue`；收敛更名前的旧项目前缀键名 |

---

## 手术方案：Sprint R4-A（活体止血）与 Sprint R4-B（架构减法）

### 第一期：Sprint R4-A（活体狗粮外科手术 — 零架构风险、最高体感收益）

1. **Embedding 存储二进制化与混合读迁移**：
   - 将 SQLite `assets.embedding`、`memories.embedding`、`fact_nodes.embedding`（`assets.rs:731`、`memory.rs:40`、`facts.rs:424`）改为优先按小端 `f32` `BLOB` 读写；读取函数先嗅探 SQLite 列类型（`Blob` 按 4 字节解析，`Text` 兼容旧 JSON 反序列化），再提供一键迁移 + `VACUUM` 命令。
   - **同时剥离已归档废行的冗余向量**：`memories` 转为 `archived` 时默认清空 `embedding`（保留文本与元数据即可），直接消除 98.8% 僵尸行背负的 `10 KB/行` 负载。
2. **Trigram FTS5 瘦身**：
   - 修改 [`schema.sql:152-178`](../../src/storage/schema.sql#L152-L178) 与 [`assets_search.rs:224-241`](../../src/storage/sqlite_provider/assets_search.rs#L224-L241)，`assets_trigram_fts` 仅保留 `(path, description, tags)`，彻底踢出 `desc_kv`（`24.85 MiB`）与 `content_text`（`5.55 MiB`）；长文本模糊/词元检索统一走 `assets_fts`（`unicode61`，`20.65 MiB`），通过版本化自愈触发一次性 `DROP + REBUILD`。
3. **记忆可信止血三联**：
   - 修补 `schema_reconcile.rs:205`：老库回填不能盲目一刀切 `trust_level='low'`——对于 `type IN ('decision','rule','preference')` 或明确非自动源记录给予基线升级保留策略（或提供明确的升级重分级 SQL），彻底封死“升级即失忆”。
   - 解耦 `auto_sync.rs:161-215`：文件编辑与变更记录留在 `assets` / `changes` 与结构化拓扑图里，停止每次编辑都向 `memories` 灌水生成 `note`；仅在显式沉淀决策/反馈或会话蒸馏时写入海马体。
   - 接通 `access_count`：在 `memories` 命中的召回出口（FTS / Fuzzy / Vector 召回返回前）批量 `UPDATE memories SET access_count = access_count + 1, last_accessed_at = ...`，让 `lifecycle.rs` 衰减算法拿到真实热度信号。
4. **审计增量追补、防篡改链降噪与临时桶封顶**：
   - 修复 [`canonical.rs:113-115`](../../src/storage/canonical.rs#L113-L115)“见 `canonical:audit:backfill:v1` 即直接 `return Ok(0)`”逻辑：改为增量扫描尚未同步进 `kernel_event_log` 的 `audit_events` 记录并追补，消除双写/混跑导致的静默断流。
   - `audit_chain.jsonl` 默认只记录 **L1 变更 / L2 / L3 / 安全拒绝** 事件，将 `read_file`、`perf_snapshot` 等高频只读动作迁出强链（改为滚动轻量计数或采样），并增加按大小自动归档切分（`AGENT_BODY_AUDIT_CHAIN_MAX_BYTES`，默认 10 MiB，保留 5 个归档）。
   - 把 `distill.rs:548` 的 `prune_old_distill_logs` 模式复用到 `tmp/remedy/`（上限封顶 64 文件）与 `lock_wait_queue` 超时终态行过期清理。

### 第二期：Sprint R4-B（架构减法与双轨收敛 — 已拍板口径）

1. **保留 `duckdb` 强制依赖并严控编译并发**：依创始人裁决 1 拍板，[`Cargo.toml:58`](../../Cargo.toml#L58) 维持 `duckdb` 强制捆绑（依托其多数据源连接器与 OLAP 分析能力），不改造成 opt-in feature；仅通过隔离构建/并行参数（`CARGO_BUILD_JOBS=2` / `RUST_TEST_THREADS=1`）抑制编译期 OOM。
2. **微内核双轨收敛**：清理 0 消费者孤儿 `contrib/gov_placement`；将 9 个旗舰零引用 `contrib/` 与 3 个瘦发行版从主干热点冻结降级（移入独立实验分组或标记 `experimental`），将 100% 内核力气投入到让旗舰 `mcp_tools` / `PolicyEngine` 真正接入 `body-kernel` 写前 Outbox。
3. **`StorageProvider` 拆分与 `eagle/` 冻结**：`spi.rs` `82` 个方法不再追加任何新方法；把 `MeshStore`、`BenchReportStore`、`PerfAwrStore` 从强绑定三后端的 `StorageProvider` 中拆分出来（允许仅 SQLite 实现）；`src/audit/eagle/` 维持静态测试不新增能力，等真实任务配对 A/B 验证过后再论留拆。

---

## 3 个架构裁决与创始人拍板结果（2026-12-03）

### 裁决 1：`duckdb` 后端在旗舰发行版中的定位 → **已采纳方案 B**

| 方案 | 做法 | 收益与代价 | 裁决状态 |
|---|---|---|---|
| **方案 A** | 设为 opt-in Cargo feature（`--features duckdb-backend`），旗舰默认只编 SQLite + PostgreSQL | 编译内存与 CI 时间下降、安装包瘦身，但丧失旗舰开箱即用的多数据源连接器与列存分析能力 | 未采纳 |
| **方案 B（已拍板）** | **维持 `Cargo.toml:58` 强制依赖（保留作为多源数据连接器与分析引擎）** | **保留生态连接器与分析器开箱能力；编译 OOM 通过作业级并发管控兜底，R4-B 聚焦拆分 `StorageProvider` 辅助 trait** | **创始人最终采纳** |
| **方案 C** | 彻底删除 `src/storage/duckdb_provider`（`3,780` 行） | 直接废弃 OLAP/列存适配设计与多数据源能力，不符合产品长期定位 | 否决 |

### 裁决 2：微内核（`kernel/` + `contrib/` + `distributions/`）与旗舰双轨如何收口 → **已采纳方案 A**

| 方案 | 做法 | 收益与代价 | 裁决状态 |
|---|---|---|---|
| **方案 A（已拍板）** | **清除 0 消费者 `contrib/gov_placement`，把 9 个旗舰零引用扩展与 3 个瘦发行版降级冻结为 `experimental/`；把全部核力集中到旗舰 L2/L3 接入 `body-kernel` Outbox** | 保留了真正有价值的微内核底座资产，立刻止损“两世界空转”与认知分散；M1 审计/PDP 垂直切片终于不再停留在 16 行原型 | **创始人最终采纳** |
| **方案 B** | 维持当前 12 个 `contrib/` + 3 个 `distributions/` 与旗舰并行演进 | 继续承受 2.8 万行微内核世界与 12.6 万行旗舰各自演进、永久不交汇的分裂税 | 未采纳 |
| **方案 C** | 冻结旗舰 `src/`、全面大爆炸迁移至 `body-kernel` | 违反“不大爆炸重写”战略，未来半年将没有可 dogfooding 的可用控制面，M0/rc1 全盘作废 | 否决 |

### 裁决 3：`auto_sync` 写记忆机制与 `10,417` 行 `src/audit/eagle/` 去留 → **已采纳方案 A**

| 方案 | 做法 | 收益与代价 | 裁决状态 |
|---|---|---|---|
| **方案 A（已拍板）** | **立刻停掉 `auto_sync.rs` 往 `memories` 写文件编辑流水账（改动留在 `assets`/`changes`），修好老库信任继承与 `access_count`；同时功能冻结 `eagle/`，默认仅做轻量旁路观测，等 20 题外部 A/B 跑完后再裁决保留或裁剪** | 立刻还给狗粮系统一片干净、可召回的高纯度海马体记忆；既不冒进删掉 1 万行已成型代码，也不继续往未经外部证伪的方向烧工时 | **创始人最终采纳** |
| **方案 B** | 保留 `auto_sync` 写 `memories`，仅缩短过期 TTL（如 7 天归档） | 依然用 10KB 向量写放大污染海马体与 FTS 排名，治标不治本 | 未采纳 |
| **方案 C** | 立刻彻底删除 `src/audit/eagle/`（`10,417` 行） | 最彻底的减法，但在当前门禁、基准套件和外部 A/B 夹具尚未定型前直接硬删，回滚成本高于“先冻结+默认旁路” | 未采纳 |

---

## 下一步行动路线（执行 Sprint R4-A → 再推进 R4-B）

1. **已完成创始人裁决**：裁决 1 采纳方案 B（保留 `duckdb` 强制依赖），裁决 2 与裁决 3 均采纳方案 A。
2. **立即推进 Sprint R4-A（活体狗粮止血）**：聚焦二进制 `f32` BLOB 向量与归档清理、3 列 `assets_trigram_fts` 瘦身、历史高质量记忆信任升阶与 `auto_sync` 写 `changes` 解耦 + `access_count` 接通、`canonical` 增量审计追补与 `audit_chain`/`tmp/remedy/` 轮转清理。
3. **验证达标后推进 R4-B 与外部 A/B**：以单机库瘦身工具实测、升级召回回归、审计同步零静默断流与 `make quality-gate` 通过为硬验收指标，再择机执行 R4-B 双轨收敛与 20 题外部任务 A/B 对比。
