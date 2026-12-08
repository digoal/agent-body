# Agent Body 第七轮终局复盘：GA 破冰之后，半接线 M1 假闭环、供应链红灯与零外部牵引的冷酷体检

> **基线快照**：`main@4c08d31`（`2026-12-07 18:05:13 +0800`，较第 6 轮基线 [`b26f49a`](2026-12-06-agent-body-r6-r50-ci-recovery-and-pre-release-discipline-review.md) 推进 14 个 commit，`126 files changed, +10,636 / -1,499`）
> **正式版本**：[`v1.2.0`](https://github.com/digoal/agent-body/releases/tag/v1.2.0) GA 已于 `2026-12-07 17:37 CST`（`09:37:33Z`）发布；`v1.2.0-rc1` 于 `2026-12-06 08:57 CST` 发布
> **实时外部信号（`2026-12-08T15:11+08:00`）**：`18 stars`（较 R6 `+1`） / `3 forks`（`+0`） / `0 open issues`（`+0`） / `2 releases` / **`HEAD` CI `Run 47796662129` 红灯**（`Supply-Chain Security Audit (RustSec)` 失败）
> **承接历史档案**：[首轮终局复盘](2026-12-01-agent-body-endgame-review.md) → [R2](2026-12-02-agent-body-r2-canary-and-gap-review.md) → [R3](2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) → [R4](2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) → [R5](2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md) → [R6](2026-12-06-agent-body-r6-r50-ci-recovery-and-pre-release-discipline-review.md)

---

## 一、开篇定性：发布诅咒终于打破，但真正决定生死的三大深水区刚浮出水面

把过去两天的推进放在整条时间线上看，R6 末期下的那道“72 小时零重构硬锁”确实起效了。连续困住项目六轮的「发布回避症」被正面击穿：先是 `5de0e95` 补齐社区三件套并由 Release Run `47590366631` 推出 40 份资产的 `v1.2.0-rc1`，紧接着 `3d5b453` 在次日拿下 `CI Run 47777795390`（attempt 2）与 `Release Run 47777820598`（attempt 2），把非预发布的 `v1.2.0` GA 签名二进制、Cosign keyless 证明、SLSA provenance 与 353 组件 CycloneDX SBOM 送上了 GitHub Release。与此同时，R4–R6 悬了三轮未交账的 Linux 宿主机狗粮大库，这次终于在真机上收到了实打实的回执——`~/.agent-body/body.db` 从 R4 的 `536.35 MiB` 硬生生压到了 **`218.66 MiB`（`-59.23%`）**，22,060 条资产 100% 落入二进制小端 `blob`，`assets_trigram_fts_data` 从 `152.37 MiB` 跌到 `17.94 MiB`（`-88.2%`），`memories` 的 `contradiction_refs` 冲突隔离也在活体库里跑出了 3 条真实存证记录。

但正因为真的把门踹开发出去了，第 7 轮复盘必须换一套更冷酷的标尺。发版以前，只要 CI 绿了、单测过了、Release 包推上去了就算胜利；发版以后，唯一作数的标尺只剩三个问题：**外部用户拿起来能不能直接用、会不会踩坑？供应链出新 CVE 时主干和已发版本反应多快？代码是在越收越瘦还是借着收口之名继续长胖？**

沿着这三把尺子深挖 `b26f49a..4c08d31` 这 14 个提交，事实并不像“T1–T7 全 ✅、v1.2.0 GA 上线”那么体面。项目当下真正的**主要矛盾**已经发生转移：**表面上 M0 已结项、GA 已发布、T4/T5/T6/T7 全部标绿；实际上却同时存在“M1 安全防线半接线假闭环 + Post-GA 供应链立即转红 + 4 棵 Rust 树净增 +7,347 行 + 外部 0 Issue/0 第三方反馈”的四重背离。**

先摆最硬的四条实证：
1. **L2 安全审批在生产被“无生产者死锁”砖死**：`bd64ee9` 在 `src/body/policy.rs:215-229` 正式废除了 `confirm=true` 自证确认，强制要求一次性 `approval_token`；可全仓 `src/`、`kernel/`、`contrib/`、`distributions/` 搜遍非测试生产代码，签发函数 `issue_approval_token`（`src/body/approval.rs:106`）的**生产调用者等于 `0`**（7 处调用全在 `#[cfg(test)]`）。也就是说，一个真实用户装上 `v1.2.0` 之后，根本没有任何 CLI、Web 或 daemon 入口可以签出一枚 `approval_token`。
2. **写前 Outbox 有去无回、协作锁跨进程依然碰撞且无人检验**：`src/storage/canonical.rs:201-205` 写了 `audit-outbox.jsonl` 溢出与 `flush_audit_outbox` 重放函数，但全仓生产调用者同样等于 **`0`**（唯一调用在单测 `canonical.rs:685`）；`src/coordination/mod.rs:104-166` 的 `fencing_token` 靠进程内 `static NEXT_FENCING_TOKEN: AtomicU64` 递增，多进程并发获取锁依然碰撞且非事务原子，同时 `src/coordination/` 之外全仓生产代码的下游 `fencing_token` 校验者也等于 **`0`**。
3. **发版当日 `main` 就被 RustSec 击穿，且 `v1.2.0` GA 带洞运行**：`3d5b453` 的 CI 在 `2026-12-07 09:04Z` 通过 RustSec 后仅过 **14 分钟**，`rustsec/advisory-db` 提交 `c3bc49d`（`09:18Z`）发布了针对 `serde_json` 的 **`RUSTSEC-2026-0650`**（要求 `>= 1.0.157`，当晚 `b5747e8` 又补第二条 `serde_json` 公告）。`Cargo.lock` 仍锁定 `serde_json = 1.0.154`，导致 `v1.2.0` 在 `09:37Z` 带伤出货，随后只改了 `dba-sentinel` 与文档的 `4c08d31` 在 `CI Run 47796662129`（`18:05 CST`）当场被 `Supply-Chain Security Audit (RustSec)` 拦截红灯，4 平台构建制品全部跳过。
4. **“真减法”在整体上仍未发生**：14 个提交跨度内，`src/`、`kernel/`、`contrib/`、`distributions/` 四棵树合计从 `146,079` 行（`334` 文件）长到了 **`153,426` 行（`340` 文件）**，净增 **`+7,347` 行（`+5.03%`）**。曾写进 ADR 冻结的 `distributions/dba-sentinel/` 在 `4c08d31` 又加了 `+125` 行，还差点拖黄 GA 首次尝试；触及 T7 落日线却拿不出净收益证明的 `src/audit/eagle/`（`10,423` 行）依然完好地躺着占体重；而双轨另一侧 `src/body/kernel_runtime.rs` 仍然只有 **16 行生产代码**，连 `T5` 的审计 Outbox 都绕过它重新手写了一套平行实现。

站在 `2026-12-08`，按第一性原理与当前事实给未来 90 天划三条可检验的概率区间：

- **路径一（45%–55% 概率）：收敛为“小而硬核的开源宿主控制面（≥5 名真实外部高频用户 + 净代码转负）”**。前提假设是本周内（72 小时）发出 `v1.2.1` 修掉 `serde_json` 与三处半接线，三周内按 ADR 物理剥离 `src/audit/eagle/`（至少拿掉 ~1 万行），并将脱敏可复现评测搬进仓库 `docs/eval/` 配合 30 天外部 Canary 招募拿到真实第三方反馈。反证边界：只要上述任意一步拖延两周以上，或 30 天外部试用继续挂零，该概率立即跌破 `25%`。
- **路径二（40%–50% 概率）：滑回“架构自洽但无人维护的创始人单机重型工作台”**。只要团队继续沉迷“内部先重构漂亮再去找用户”，就会在 15 万行四层壳子（3 个发行版 + 11 个 contrib + 28 个 kernel 文件）上独自打转。值得注意的是，如果外部压根不需要这些重型壳子，早点承认它是“创始人高效率私人内核”并裁掉平台外壳反而体面，总比挂着开放生态招牌自说自话健康。
- **路径三（>70% 概率触发首小时弃坑风险，若不发 `v1.2.1`）**：当前只要外部开发者真按文档启用 `v1.2.0` 的高风险拦截策略，一脚就会踩进 L2 `approval_token` 无法签发的死胡同；在 CI 上提 PR 则迎面撞上 `RUSTSEC-2026-0650` 红灯。因此 **72 小时内必须发 `v1.2.1` 止血**，没有任何讨价还价空间。

---

## 二、R6 → R7 承诺兑现审计（Delta Audit）：从 `b26f49a` 到 `4c08d31`

把 R6 路线图队列里的 `T1–T7` 一字排开对照代码实底和实时运行态，不能再用一个笼统的“✅ 完成”糊弄过去，必须拆成**真闭环、半接线假闭环、口号与架构漂移**三类定性：

| 任务 | 路线图声称 | 实证定性 | 事实依据与硬缝 |
|---|---|---|---|
| **T1–T2（R6-1 社区基线与 RC/GA 发版）** | `✅` 已闭环 | **阶段真闭环，但 Post-GA 立即带洞转红** | `5de0e95` 补齐三社区文件；`v1.2.0-rc1`（`47590366631`）与 `v1.2.0` GA（`47777795390` + `47777820598`，40 资产、2× build SHA-256 `IDENTICAL`、`<5s` 升降级回滚）实打实交付。但 `4c08d31` 因 `RUSTSEC-2026-0650`（`serde_json 1.0.154`）在 `CI Run 47796662129` 红灯，`v1.2.0` GA 亦受该 DoS 漏洞影响。 |
| **Linux 宿主机 `body.db` 瘦身（M2 历史欠账）** | R6 仍挂 `[ ]` 缺回执 | **本轮真闭环** | 本次直接只读核验本机运行态：`/root/.local/bin/agent-body` 已升 `1.2.0`，`~/.agent-body/body.db` 从 R4 的 **`536.35 MiB` 降至 `218.66 MiB`（`-59.23%`）**；`22,060` 条资产（`21,315` active）`100%` 转为小端二进制 `blob`（`63.59 MiB`，较 R4 `226.78 MiB` 降 `72.0%`）；`assets_trigram_fts_data` 从 `152.37 MiB` 降至 `17.94 MiB`（`-88.2%`）；`audit_events == kernel_event_log(audit) == 17,381` 严格 `1:1`；`audit_chain.jsonl` 已按策略完成 `14M` 归档轮转+`623K` 活跃切分。 |
| **T3 / M1 信任垂直切片（`bd64ee9`）** | `T5 ✅` | **半接线假闭环（核心安全控制有单测无生产链路）** | `policy.rs:215-229` 废除 `confirm=true`、`locks_api.rs` 统一配置、`mesh/security.rs` 加基本内网/元数据保护皆有单测；但 `issue_approval_token` **0 生产调用者**导致 L2 生产不可用；`policy.rs:234-300` 分类仍是仅 11 个 `Some` 分支的窄匹配，漏掉 `body_asset_register`/`body_asset_scan`/`body_lock_acquire`/`body_state(handoff_save|heal)`；`NEXT_FENCING_TOKEN` 进程内 `AtomicU64` + **0 下游校验者**；`mesh/security.rs:100-108` 对 DNS 解析错误静默放行且未防 DNS 重绑定。 |
| **T4 架构减法（`645274a`）** | `✅` 净减 `534` 行 | **局部有效但全局失血 + 纪律越界** | 单个提交内确实删 `contrib/gov_placement/`（`-625L`）、`StorageProvider` SPI 从 `82→64`（拆出 `BenchmarkStore`/`MeshStore`/`ContinuityStore`）、`body_state` `core` 切回 `6` 动作、HTML 通过 `--include-decks` 脱钩。但拉通 `b26f49a..4c08d31` 4 棵 Rust 树净增 **`+7,347L`**；被 `adr-contrib-distributions-freeze.md` 冻结的 `distributions/dba-sentinel/` 在 `4c08d31` 又加 `+125L`；`645274a` 还反向修改了 R4/R5 两份历史复盘正文以消死链。 |
| **T5 写前审计与 Outbox（`bd64ee9`）** | `✅` 切 `body-kernel` Outbox | **路线图叙事失真 + 无消费者死信箱** | `src/api/mcp_tools/mod.rs:158-209` 确实用 `call_tool_with_write_ahead_audit` 替换了 L2/L3 的旧直记，但完全**没有**调用 `body-kernel` / `kernel_runtime.rs`（后者仍停在 `16` 生产行、`kernel-runtime` 默认关闭），反而在 `src/storage/canonical.rs` 另起 291 行平行 WAL+Outbox；更致命的是 `flush_audit_outbox` 全仓 **0 生产调用者**，`audit-outbox.jsonl` 溢出后永无后台巡检回放。 |
| **T6 记忆下推、矛盾隔离与 Eagle 冻结（`04f0256`、`7deafb6`）** | `✅` | **底层真闭环，但落日债到期未清** | `MemoryGovernanceStore` SQL 下推彻底消灭 `list_all_memories(100_000)`（全仓归 `0`）；`contradiction.rs` + 写/巡检双向隔离在线上活体库真实跑出了 `3` 条含 `contradiction_refs` 记录，活跃记忆 `access_count` 累计 `9`、归档 `1,329` 条向量清空 `0 B`；`token_guard_eagle_remedy_enabled` 默认已改 `false`。但 `src/hooks/prescription.rs:142-220` 仍把全部 hook 注入塞进名字误导的 `eagle_injections.jsonl`，且 `adr-eagle-adjudication.md` 的 R6-3 落日撤除条件现已触发却未动手。 |
| **T7 外部 A/B 双口径验证（`6eecd4d`、`3d5b453`）** | `✅` 双口径存证 | **诚实暴露未全过线，且仓库外单机黑盒** | Track 3（`agy`, `n=48`）成功率 `100%`、轮次 `-33.33%`、`cache_inclusive -47.28%` 过线，但 **`uncached` 合并中位 `-19.29%` 未达 `-30%` 门限**（Claude `-27.36%` / Gemini `-26.36%` 均未跨线）；Track 1（10 题单模型 `n=20`）`uncached +1.11%` 过关而 `cache_inclusive +5.92%` 突破 `+5%` 守卫；Track 2 `-2.22%` 失败。更要命的是全部评测 JSON/MD 仅停留在创始人 macOS `~/.agent-body/eval/real_tasks`，仓库 `docs/eval/` 为 `0`，Linux 本机也是 `False`，外部复现零入口。 |

这张表一摊开，很多“奇怪的现象”一下全解释通了：**为什么路线图第 6 节写着 `T4/T5/T6/T7 ✅`，第 5 节的 M1/M2 却还有 6 个 `[ ]` 在那里互相打架？** 因为每完成一次局部实现就忙着在队列里盖章 `✅`，却没人回头用生产调用链与净代码账把 M1/M2 真正对齐——这就是典型“账本分裂”。

---

## 三、以终为始校准：当仓库只有 18 个 Star、0 个 Issue 时，产品边界该往哪收？

回到创始第一性原理：当初做 Agent Body，是要替 Agent 管住磁盘爆炸、上下文膨胀、多任务写坏文件与记忆腐烂——就像刚进大厂的新人急需一套清晰底座来避免踩坑，而不是先给新人塞进一套 15 万行包含三大发行版、十一个外部扩展与一套默认关闭还占一万行代码的“自研小帝国”。

发版 `v1.2.0` GA 是一面照妖镜。技术上，单机内核的“瘦身与召回代谢”能力已经在宿主狗粮库上得到强验证（`536 MiB → 218 MiB`、归档压缩率、`SessionStart` 热召回）；但在产品与生态面，GitHub 实时指标几乎没有骗人的空间——**`18 stars / 3 forks / 0 open issues / 0 外部 PR / 0 第三方 Canary 报告`**。如果一个项目写到 `153,426` 行 Rust 代码、维护四平台签名流水线，却还没有**一个**外部真人走完安装并提出第一个有效反馈，那么继续闭门规划 M3 外部插件市场、继续养着 `11,207` 行零生产接入的 `kernel/` 与 `2,386` 行甚至在冻结期还能自发长肉的 `distributions/`，就是在用纯粹的工程惯性替代市场验证。

因此，从今天起，产品边界和终局路线必须收紧为三条硬准则：

1. **先打通单兵与最小团队的“真闭环极简内核”，再谈平台**：一个控制面如果连 L2 审批怎么签发、Outbox 怎么回放、多进程锁怎么互不踩踏都没有对真人跑通，就不配叫“企业级多发行版宿主平台”。先把核心单二进制做到 **0 安全死锁、0 已知 CVE、`core10` 极其克制、真减法瘦下至少 1 万行历史死重**。
2. **落日条款必须有牙齿**：`adr-eagle-adjudication.md` 既然写明了 R6-3 T7 验证后拿不出 Eagle 净收益证据就在 `v1.3.0` 剥离，而事实证明没有 Eagle 的 Track 3 反而更好、Track 1 开着更差，那就必须在 R7-2 物理拔除 `src/audit/eagle/`，把“冻结但永久保留”变成真正的减法。
3. **以 30 天外部 Canary 为分水岭决定终局形态**：不拿外部虚名绑架自己。未来 30 天主动把可一键体验与可复现评测搬进仓库，面向真实 Linux/macOS 开发者做冷启动招募；如果 30 天能跑出 `≥3` 名真实外部高频使用者并把问题暴露出来，继续按开源宿主控制面往 M3 推进；如果依然只有创始人自己在用，就体面承认现状，冻结重型平台壳子（剥离 `kernel/`、`contrib/`、`distributions/` 到独立存档仓），专注于打磨极简高胜率个人宿主工作台——哪种收敛都比“一边没外部用户一边扛 15 万行多发行版包袱”高明十倍。

---

## 四、四角色联合对抗深剖与 10 大反模式审计

### 1. CEO 视角：打破发版心魔后，别再拿“内部重构勤奋”逃避外部验证

CEO 最关心两笔账：投入产出比与外部牵引真伪。过去两天团队终于把 `v1.2.0-rc1` 和 `v1.2.0` GA 推出了门，这说明执行力并不差；可一旦发完版，关注点立刻又缩回内部补 `dba-sentinel` 的测试用例、`v1.2.0.md` 里对已知缺陷轻描淡写（第 91 行甚至把已经写入 `bd64ee9` 的去自证确认写成“留待 M1/R6-2 未实现”，把发布说明和代码历史写拧了），而仓库外部依然是 `0 open issues`。更值得警惕的是 Post-GA 响应窗口：`RUSTSEC-2026-0650` 在 `v1.2.0` 发布同日引爆并把 `main@4c08d31` 打红，项目没有任何自动告警把 `v1.2.1` 安全补丁摆上最优先队列。对外部世界而言，一个刚刚挂出 `v1.2.0` 正式版徽章却主干红灯、高危审批功能实际没入口的项目，留给首批好奇试用者的只有挫败感。接下来唯一算得上商业/开源进展的硬指标，不是再写出几个内部 Trait，而是 **`v1.2.1` 全绿上线 + 让 3 个以上陌生开发者的终端跑出真实 Feedback**。

### 2. 产品经理视角：核心价值在狗粮里验证过，可对外体验与评测信任链全断着

从用户视角拆 `agent-body`，它最真实有效的痛点解决其实是“磁盘与上下文代谢”——在宿主机跑了这轮 compact 实测后，`body.db` 砍掉近六成空间、`assets` 全转紧凑 BLOB、Trigram 索引瘦身 `88%`、记忆隔离和冷启动胶囊也能在多轮任务里压掉 `33%` 回合数与 `47%` cache-inclusive 开销。这些是真家伙。可产品打包到用户手里时，体验却出了三处明显断层：第一，**门禁规则对操作者失明**——默认禁用 `confirm=true` 是为了安全，但 CLI 和 WebUI 没给任何人发 `approval_token` 的界面与子命令，用户碰到需要二次确认的写操作只能面对报错干瞪眼；第二，**核心/扩展心智没完全收齐**——`core` profile 的确把 `body_state` enum 压到了 `6` 个动作，但 `dev`/`ops`/`full` 切过去依然是一整坨 `23` 个枚举 / `41` 个参数的万能开关（`src/api/mcp_schemas_ops.rs`），内部逻辑里甚至还混着 25 个匹配分支；第三，**评测数据只留在创始人的 Mac 上**——`docs/releases/v1.2.0.md` 写了详尽的 `n=48` 与 `n=20` 数据，但仓库里根本没有 `docs/eval/` 脱敏摘要和一键重跑说明，第三方看客除了“相信作者笔记”，没法自己复核。顺便提一个今天在真机现场亲眼踩中的细节狗粮：本机 `cargo` 装在 `/root/.cargo/bin` 而不在默认 PATH 时，Agent Body 自身的 `PreInvocation` AOPCC 钩子居然被误触发，还向工具提示建议用 `rg` 去替代执行 `cargo`——这种“小毛刺平时自己会绕过去，新人第一次撞上就会怀疑工具脑子有病”，必须收进体验清单。

### 3. 架构师视角：SPI 与下推有真功夫，但整体正陷入“加法伪装成减法”

客观讲，`StorageProvider` 从 82 个方法拆出 3 个窄 trait 降到 `64`、删 `contrib/gov_placement` 砍 625 行、以及 `MemoryGovernanceStore` SQL 下推拔掉 2 次 `100_000` 全表扫描，这三刀砍在七寸上，代码结构确实干净了一截。可拉远看全局，“总账”却欺骗了直觉：**4 棵 Rust 树从 `146,079` 行净涨到 `153,426` 行（`+7,347L`）**。涨在哪里？看两处最刺眼的地方就知道：一处是 `T5` 审计双轨，路线图写“切入 `body-kernel` Outbox”，实际代码却觉得接 `kernel_runtime.rs`（至今维持 16 行空桥）太麻烦，直接回身在旗舰 `src/storage/canonical.rs` 新建了一套 291 行的 WAL+Outbox；另一处是“冻结不冻手”和“落日不落刀”，`distributions/` 已发 ADR 冻结却在 `4c08d31` 加了 125 行，`src/audit/eagle/` 明明已经用实验与 ADR 判了死缓却还保留 `16` 个文件、`10,423` 行代码原地晒太阳（连普通 hook 注入记录都还落在 `~/.agent-body/eagle_injections.jsonl` 这个早该拆掉的文件名里）。**不删除代码的“冻结”，在工程实践里几乎必然会在下两个版本演变成新的技术债寄生源。**

### 4. 开发者视角：用 `rg` 顺着调用链一追，三处安全防线都是“半截桥”

顺着安全与持久化代码一行行向下看，最容易在代码评审时被大量 `#[cfg(test)]` 麻痹的正是这几处：
- **断点一（`src/body/approval.rs:106` ↔ `src/body/policy.rs:215-229`）**：`policy.rs` 在运行时检查 `args.get("approval_token")`，不通过就拒绝且吐槽一句“已废除 confirm=true 自确认”；单测在 `approval.rs`、`policy.rs:422`、`locks_api.rs:499`、`mcp.rs:1190,1279` 跑得热火朝天。但整个二进制里没有一条正常执行流调用 `issue_approval_token`。
- **断点二（`src/body/policy.rs:234-300`）**：`classify_mcp_action` 只覆盖了 11 个 `Some` 分支，`body_asset_register`、`body_asset_scan`、`body_lock_acquire`、常规写入类的 `body_memory_add`、`body_state(handoff_save|heal)` 全掉进 `_ => None`，直接归类成 `L0Observe / allowed=true` 放行。
- **断点三（`src/storage/canonical.rs:150-205`）**：L2/L3 审计完结写入失败后会落盘 `audit-outbox.jsonl`（同时留下一条 `pending` intent），函数 `flush_audit_outbox` 与 `flush_audit_outbox_store` 就写在下面，可 daemon 循环、CLI 命令、Web 管理接口**无一处调用**，导致系统越是遇到数据库锁忙需要兜底时，越会把死信永久遗忘在磁盘角落。
- **断点四（`src/coordination/mod.rs:104-166`）**：虽然 `seed_fencing_token()` 在引擎初始化时会扫一次锁和历史事件并 `fetch_max`，避免“每次重启固定从 1 开始”，但它终究把序号锁在单进程内存全局静态变量 `NEXT_FENCING_TOKEN` 里。当用户一边挂着 `agent-body daemon` 或 MCP Server，一边手敲另一条 `agent-body lock` CLI 命令，两个独立进程各自持有独立的内存计数器同时 `try_acquire` 完全可能撞出相同的 `fencing_token`；退一步讲，哪怕序号单调了，当前 `src/coordination/` 以外生产路径上读取并强制比对 `fencing_token` 的地方还是 **`0`**，连带着防脑裂护栏还停在“只发牌、不验牌”状态。
- **断点五（`src/mesh/security.rs:9-30, 100-108`）**：已经堵住 `169.254/16` 元数据地址、链路本地和广播，但 `validate_url` 对 `to_socket_addrs` 解析失败直接跳过检查（`if let Ok`），且存在 DNS 检查与 HTTP 建连之间的 TOCTOU 重绑定时间窗；同时对回环/内网网段当前未设限制，若配置误开放则会扩大横向风险（虽然对显式 LAN `[mesh].peers` 有现实兼容性诉求，仍应在绑定 `peers` 白名单与固定解析 IP 上收紧）。
- **断点六（`Cargo.lock` 与 `CI Run 47796662129`）**：`Cargo.lock` 锁死 `serde_json 1.0.154`，被 `2026-12-07T09:18:22Z` 发布的 `RUSTSEC-2026-0650`（`patched >= 1.0.157`）命中，直接打断 `4c08d31` 发布构建链路。

### 5. 10 大反模式审计对照表

| # | 反模式 | 本轮现状 | 精确证据 |
|---|---|---|---|
| 1 | **勾选漂移** | **FAIL** | 路线图队列标 `T4/T5/T6/T7 ✅`，但 M1 仍留 `[ ]` 且描述停在 R5，`T5` 宣称切 `body-kernel` 实则绕过 |
| 2 | **跳级扩张** | **WARN** | 主体在 R6-1 守住了硬锁，但未先清完 M1 半接线即把 `v1.2.0` 推出，随后 `4c08d31` 又往冻结的 `dba-sentinel` 补功能 |
| 3 | **God-Tool 膨胀** | **WARN（收敛一半）** | `core` profile 实测已将 `body_state` 锁死在 `6` 动作且 `audit_pending_intents` 默认可用；但 `dev`/`full` 仍开放 `23` 枚举/`41` 参数/`25` 匹配分支 |
| 4 | **SPI 与代码双膨胀** | **MIXED（SPI 过，总行数 FAIL）** | SPI `82→64` 真瘦身；但 4 棵 Rust 树总代码 `146,079 → 153,426`（**`+7,347L`**），冻结的 `distributions/` 反而 `+125L` |
| 5 | **自证式审批** | **PASS（已废除）** | `src/body/policy.rs:223-228` 已拒绝 `confirm=true`（`retro_snapshot` v3 误报探针已同步修正） |
| 6 | **无生产者的防御层** | **PASS（已闭环）** | `MemoryGovernanceStore` 消除 `100_000` 全扫，线上库已实测命中 `3` 条含 `contradiction_refs` 记录与 `access_count` 更新 |
| 7 | **自嗨评测** | **PASS（结构已修，待补全矩阵）** | 外部任务占 `17/20`，双口径实测真实诚披露了 `uncached -19.29%` 未达标与 Track 1 `+5.92%` 超守卫 |
| 8 | **假绿门禁** | **FAIL（Post-GA CI 转红）** | `4c08d31` 在远端被 `RustSec` 击穿红灯；本机缺少 `cargo-audit` 无法在提交前提前拦截 |
| 9 | **无生产者/无消费者/无校验者假闭环** | **FAIL（本轮 P0 核心发现）** | `issue_approval_token` 0 生产调用；`flush_audit_outbox` 0 生产调用；`NEXT_FENCING_TOKEN` 内存 `AtomicU64` + 0 下游校验者 |
| 10 | **账本分裂、单机黑盒评测与历史篡改** | **FAIL** | 队列 `✅` vs 里程碑 `[ ]` 分裂、`v1.2.0.md:91` 矛盾、`repo_tracked_eval_artifacts = 0`、`645274a` 修改 R4/R5 两份历史复盘 |

### 6. 问题分级总账（P0 / P1 / P2）

| 级别 | 编号与问题 | 精确位置 / 证据 | 影响范围 |
|---|---|---|---|
| **P0** | **P0-1**：Post-GA 供应链漏洞致 `main` 红灯且 `v1.2.0` 受影响 | `Cargo.lock` (`serde_json 1.0.154`)；`RUSTSEC-2026-0650`（`>=1.0.157`）+ `b5747e8`；`CI Run 47796662129` | 远端发布产物停摆；所有公开使用 `v1.2.0` 的 JSON 解析路径暴露栈溢出 DoS 风险 |
| **P0** | **P0-2**：`issue_approval_token` 零生产生产者致 L2 砖死 | `src/body/approval.rs:106`（0 prod callers）；`src/body/policy.rs:215-229` | 真实用户无法在 CLI/Web 获得一次性令牌，所有需要审批的高风险 MCP 动作无法放行 |
| **P0** | **P0-3**：`flush_audit_outbox` 零生产消费者 | `src/storage/canonical.rs:150-205`（0 prod callers） | 数据库繁忙时溢出的 L2/L3 审计完成事件永留 `audit-outbox.jsonl`，pending intent 长期悬空 |
| **P0** | **P0-4**：`fencing_token` 跨进程碰撞且零下游校验 | `src/coordination/mod.rs:104-166`；`src/` 其余模块 0 引用 | 并发 CLI/MCP 进程可发相同递增号，且受锁写路径并不检验旧租约是否过期 |
| **P1** | **P1-1**：绕过 `body-kernel` 平行实现 + Rust 总代码净增 `+7,347L` | `src/api/mcp_tools/mod.rs:158-209` vs `src/body/kernel_runtime.rs`（16L）；4 棵树 `153,426L` | 架构继续双轨背离，后续维护和编译开销持续走高；`dba-sentinel` 在冻结期仍加码 `+125L` |
| **P1** | **P1-2**：`src/audit/eagle/` 触及 T7 落日线却未物理剥离 | `docs/design_doc/adr-eagle-adjudication.md:31-32`；`src/audit/eagle/`（`10,423L`）；`src/hooks/prescription.rs:142-220` | 占去整仓 ~6.8% 代码体量却无净降本收益证据；非 Eagle 注入仍误写进 `eagle_injections.jsonl` |
| **P1** | **P1-3**：`policy.rs` 窄分类遗漏与 `dev` profile `body_state` 宽暴露 | `src/body/policy.rs:234-300`（11 个 `Some` 分支）；`src/api/mcp_schemas.rs:54-59` | 资产写入、普通记忆写入、非 force 解锁与部分 state 变更直接落入 `L0Observe` 放行 |
| **P1** | **P1-4**：零外部用户验证 + 评测黑盒留单机 | GitHub `18 stars / 0 issues`；`docs/eval/` tracked `= 0` | 缺少真实外部反馈闭环；`v1.2.0.md` 评测结论无法被仓库拉取者直接复查 |
| **P1** | **P1-5**：路线图分裂、`v1.2.0.md` 矛盾与历史复盘被改 | `roadmap-endgame-m0-m4.md:105-118 vs 154-160`；`docs/releases/v1.2.0.md:91`；`645274a` 改 R4/R5 | 削弱档案审计公信力，造成团队对真实完成度的错判 |
| **P2** | **P2-1**：Mesh DNS 解析忽略报错与 TOCTOU；本机 Hook 误触边界 | `src/mesh/security.rs:100-108`；本机实测缺 PATH 时 `cargo` 触发 Hook 误指 `rg` | 特定网络场景存在重绑定隐患；宿主环境缺工具路径时提示噪音干扰 |

---

## 五、终局 GAP 矩阵与下阶段严格门禁路线图（R7-1 → R7-2 → R7-3）

| 维度 | 当前现状（`main@4c08d31`） | 终局目标 | 当前核心 GAP |
|---|---|---|---|
| **安全与可靠性闭环（M1）** | `policy` 有架子无令牌生产者、Outbox 有溢出无消费者、`fencing_token` 有发号无跨进程原子和验牌 | 任意 L2/L3 动作可安全审批、可故障恢复、并发写防脑裂且无已知高危 CVE | 差 **3 处真实生产链路闭合 + `serde_json` 补丁** |
| **代码体量与双轨健康度** | `153,426L`（较 R6 `+7,347L`），`eagle/` 占 `10.4k`、`kernel/` `11.2k` 闲置平行 | 单核锐利收敛（`<125k` 行），无僵尸扩展和并行影子实现 | 差 **物理剥离 `eagle/` 与 `kernel/`/`distributions/` 终局裁决** |
| **上下文代谢与实测净值（M2）** | Linux 活体库真瘦到 `218.66 MiB`；Track 3 `cache_inclusive -47.28%`、`uncached -19.29%` | 外部跨会话 & 多轮任务 `uncached` 也稳定过 `-30%`，仓库内公开可复核 | 差 **Turn-1 基线压榨与 `docs/eval/` 公开可复现制品** |
| **外部市场与生态采用** | `18 stars / 0 open issues / 0 第三方试用` | 真实用户自驱动反馈闭环，跑通最小公共生态 | 差 **30 天真外部 Canary 招募与 0 阻断开箱体验** |

基于上面这套 GAP，下一阶段只走严格的三段门控，不跨级、不幻想：

### 第一阶段：R7-1（72 小时紧急止血与全绿热修 → 发布 `v1.2.1`）
- **明确目标**：只修 P0-1 ~ P0-4 与文档事实冲突，绝不混入新特性或大重构。
- **具体交付**：
  1. 升级 `Cargo.lock` 中 `serde_json` 至已修复 `RUSTSEC-2026-0650` 及 12-07 晚间新公告的最小安全版本，消除远端 RustSec 红灯。
  2. 为 `issue_approval_token` 补上真实操作者入口（如 `agent-body policy approve` CLI 与受控本地 Web API 端点），打通“拦截报错 → 操作者签发令牌 → MCP 带令牌重试成功”端到端集成测试。
  3. 将 `flush_audit_outbox` 接入 `daemon` 定时轮询和 `agent-body audit flush` 显式 CLI 入口，补齐进程异常落盘后的自动回放集成测试。
  4. 将 `fencing_token` 从进程内 `static AtomicU64` 改为跨进程共享的持久化单调序列（SQLite/PG/DuckDB 原子分配），并在核心受锁文件/资产写入口补齐至少一层 `fencing_token` 过期拦截校验。
  5. 修正 `docs/releases/v1.2.0.md` 第 91 行与代码事实不符的陈述，打出签名补丁版 **`v1.2.1`**。
- **硬退出门（Exit Gate R7-1）**：`v1.2.1` 在 GitHub Actions `CI`（含 RustSec、4 平台）与 `Release` 全绿上线；`retro_snapshot.py` v3 探针显示 `approval_token_prod_callers >= 1`、`audit_outbox_prod_flush_callers >= 1`、`fencing_token_uses_process_local_atomic == False` 且 `fencing_token_downstream_enforcers >= 1`。

### 第二阶段：R7-2（2–3 周 · 真减法兑现 + 外部 Canary 冷启动）
- **前置门禁**：R7-1 未全部绿灯前，禁止开始。
- **具体交付**：
  1. **落实落日条款**：依据 `adr-eagle-adjudication.md`，物理删除 `src/audit/eagle/`（`-10,423L`）及对应死配置/端点，重命名并解耦 `prescription.rs` 中误导的 `eagle_injections.jsonl`。
  2. **封堵残余安全与暴露缝**：补全 `policy.rs` 对资产/普通记忆写入/锁获取与 state 写动作的分类；收紧 `dev` profile 下 `body_state` 暴露动作集；修复 `mesh/security.rs` DNS 错误静默跳过问题。
  3. **评测出柜进仓库**：将脱敏后的 Track 1/2/3 汇总报告、配置参数与一键复跑清单提交至 `docs/eval/`，彻底告别单机黑盒数据。
  4. **30 天外部 Canary 招募**：向真实外部 Linux/macOS 开发者发布 `v1.2.1` 轻量体验路径与标准化反馈收集模板，停止任何内部新增大工程。
- **硬退出门（Exit Gate R7-2）**：4 棵 Rust 树总行数较 R7（`153,426L`）**净降至少 `8,000` 行**；`docs/eval/` 受 Git 跟踪；30 天内获得 **≥3 名非创始人真实用户的实操 Issue / Canary 报告 / PR**。

### 第三阶段：R7-3（M2 完整闭合与双轨终局裁决 → 候选 `v1.3.0`）
- **前置门禁**：必须同时通过 R7-1 与 R7-2 Exit Gate，**否则触发止损红线**。
- **具体交付**：对 `kernel/`（`11,207L`）与 3 个冻结 `distributions/`（`2,386L`）二选一拍板（要么用 `body-kernel` 真正替代 `canonical.rs` 跑通单轨，要么正式归档剥离）；围绕 Turn-1 基数压低固定系统开销，补齐 `20 × 2 × 2 × 3` 完整矩阵并在 Track 3 真正跨过 `uncached ≤ -30%` 门禁，合格后再开启 M3 生态契约。

### 三条不可妥协的止损红线
1. **`v1.2.1` 止血前严禁合入任何新特性**：安全漏洞与三处半接线一天不闭环，新代码一概冻结。
2. **外部冷启动零响应即刻收敛定位**：若 R7-2 结束且投入公开招募后外部有效真实反馈仍为 `0`，立刻放弃“开放多发行版开源平台”包袱，把 `kernel/`、`contrib/` 与 `distributions/` 归档迁出，把主仓精简成极低维护成本的个人宿主高胜率内核。
3. **净膨胀即触发冻结**：此后任何周期若再出现“号称做减法却净增 Rust 行数”或“路线图队列与里程碑分裂”，立即停下所有功能开发，开启强制删代码窗口。

---

## 六、实证验证账本、待拍板事项与下轮复盘触发条件

### 本轮实操与环境核验台账（`2026-12-08` UTC+8）

1. **确定性事实快照 v3（`retro_snapshot.py --markdown --github`）**：
   - `2026-12-08T15:11+08:00` 实时采集 `main@4c08d31`，精准检出：Rust 4 棵树 `340` 文件 / `153,426` 行（`src 126,440`、`src/audit/eagle 10,423`、`kernel 11,207`、`contrib 13,393`、`distributions 2,386`）；`issue_approval_token` 生产调用 `0`；`flush_audit_outbox` 生产调用 `0`；`NEXT_FENCING_TOKEN` 内存原子 `True` 且下游校验 `0`；`mcp_l2_uses_body_kernel = False`；`historical_retro_mutations` 捕获 R4/R5 被改；远端 GitHub `stars=18, forks=3, open_issues=0, releases=2`，`HEAD` 提交 `4c08d31` `CI Run 47796662129` 失败作业 `Supply-Chain Security Audit (RustSec)`。
2. **Linux 宿主机活体狗粮库只读审计（`~/.agent-body/body.db`，脱敏聚合统计）**：
   - 本地安装二进制 `/root/.local/bin/agent-body` 为 `agent-body 1.2.0`；`body.db` 为 `55,977` 页（约 **`218.66 MiB`**，`freelist=67`），较 R4 同机 `536.35 MiB` 实降 **`59.23%`**；
   - `assets` 共 `22,060` 条（`21,315` active），向量已 `100%` 转为小端二进制 `blob`（`63.59 MiB`），`assets_trigram_fts_data` 降至 `17.94 MiB`；
   - `memories` 活跃 `17` 条（`high=3, medium=3, low=11`，`SUM(access_count)=9, MAX=3`，`3` 条真实带 `contradiction_refs` 隔离记录）+ 归档 `1,329` 条（`embedding` 总长 `0 B`）；
   - `audit_events`（`17,381`）与 `kernel_event_log WHERE stream='audit'`（`17,381`）精确 `1:1` 齐平；`audit_chain.jsonl` 已顺畅轮转为 `14M` 归档与 `623K` 活跃段；`~/.agent-body/eval/real_tasks` 在 Linux 上不存在。
3. **工具链与门禁边界披露**：
   - `make quality-gate`（`23m52s`，`PATH` 补入 `/root/.cargo/bin`）于 `2026-12-08 15:28 CST` 全绿退出（覆盖 `citizen-audit` `CC-1..CC-8 PASS`、`ArchBoundary` 0 跨层污染、`code_hygiene` PASS、`cargo rustc --lib/--bin -D warnings`、`cargo check/clippy --locked --workspace --all-targets -- -D warnings` 与 `tests/real_tasks` `17/17 OK`）；
   - 修改全部复盘与路线图文档后，复验 `make evolution-check`（`0 drift`）、`make citizen-audit`（`8/8 PASS`）、`make verify-tooling`（`17/17 OK`）与 `retro_snapshot.py --markdown --github`（`roadmap_consistency.warnings = []`）；
   - **明确边界**：本机 Linux 未安装 `cargo-audit`，远端供应链漏洞核查依托 GitHub Actions `Run 47796662129` 注解与 `rustsec/advisory-db` 官方仓库 `c3bc49d`/`b5747e8` + 本仓 `Cargo.lock` 交叉核验（确认 `serde_json = 1.0.154`，受 `RUSTSEC-2026-0650` 影响）。

### 需要创始人拍板的 3 个关键决策

1. **`v1.2.1` 72 小时热修范围**：
   - *方案 A*：只升 `serde_json` 修 RustSec 红灯发 `v1.2.1`。（最省事，但 `v1.2.1` 依旧在生产把 L2 审批砖死、Outbox 永不回放）
   - *方案 B（推荐）*：**`serde_json` 漏洞升级 + 三处半接线闭环（`policy approve` 生产入口 + daemon/CLI `outbox flush` + DB 持久化单调 `fencing_token` 与最小校验）联合打包进 `v1.2.1`**。（理由：一次性让用户拿到真正“安全可用、CI 全绿”的补丁版本，不重复透支发版信誉）
   - *方案 C*：把删除 `src/audit/eagle/` 一并塞进热修。（不推荐：改动波及 8 个审计端点和 Web/测试，易把 72 小时安全响应拖延到数周）
2. **`src/audit/eagle/`（`10,423L`）去留**：
   - *方案 A（推荐）*：**按 `adr-eagle-adjudication.md` 落日条款在 R7-2 直接从主干物理删除**，历史版本依靠 `v1.2.1` git tag 留存。（理由：用真实减法把 R4/R6 的决定落到地上，直接拿回 `~10.4k` 行净瘦身空间）
   - *方案 B*：继续以 `false` 冻在主仓。（不推荐：等于让 ADR 变成废纸，继续拖累编译和理解负担）
   - *方案 C*：拆成独立外置 crate。（不推荐：目前没有外部用户请求 Eagle，只会多出一个没人维护的孤儿仓库）
3. **`kernel/`（`11,207L`）与 3 个冻结 `distributions/`（`2,386L`）终局裁决**：
   - *方案 A*：R7-3 由 `body-kernel` 真替换 `canonical.rs` 实现单轨运行，同步清退 `distributions/`。
   - *方案 B（推荐——若 R7-2 30 天外部有效反馈 < 3）*：**将 `kernel/`、9 个冻结 `contrib/` 及 3 个冻结 `distributions/` 整体剥离归档至独立仓库/归档分支**，主仓彻底收敛为 `<120k` 行单核二进制。（理由：在没有多发行版外部买单者前，保住敏捷度与控制面纯度远比维护庞大的理论架构划算）
   - *方案 C*：继续无限期保持当前“双轨 + 冻结目录偶尔补代码”状态。（明确否决）

### 第 8 轮复盘（R8）触发条件
- R7-1 `v1.2.1` 发布完成且全绿（正常里程碑检查点）；或
- R7-2 30 天外部 Canary 招募到期（无论达标还是触发收敛止损）；或
- 任何阶段再次出现 RustSec CI 红灯超过 48 小时未修复、或代码净行数再次反向膨胀超过 `+1,000` 行。

---

## 七、精确信源与代码索引

- **发行版与 CI/供应链**：[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)、[`Cargo.lock`](../../Cargo.lock)（`serde_json 1.0.154`）、[`docs/releases/v1.2.0.md`](../releases/v1.2.0.md)、[`v1.2.0` Release](https://github.com/digoal/agent-body/releases/tag/v1.2.0)、GitHub Actions Runs `47590366631` / `47777795390` / `47777820598` / `47796662129`、`rustsec/advisory-db` 提交 `c3bc49d` / `b5747e8`。
- **M1 半接线与安全边界源码**：[`src/body/approval.rs`](../../src/body/approval.rs#L106)、[`src/body/policy.rs`](../../src/body/policy.rs#L215-L300)、[`src/storage/canonical.rs`](../../src/storage/canonical.rs#L150-L205)、[`src/coordination/mod.rs`](../../src/coordination/mod.rs#L104-L166)、[`src/mesh/security.rs`](../../src/mesh/security.rs#L9-L108)、[`src/api/mcp_tools/mod.rs`](../../src/api/mcp_tools/mod.rs#L158-L209)、[`src/body/kernel_runtime.rs`](../../src/body/kernel_runtime.rs)。
- **M2 / 减法 / ADR 与约束面**：[`src/api/mcp_schemas.rs`](../../src/api/mcp_schemas.rs#L45-L153)、[`src/api/mcp_tools/body_handlers.rs`](../../src/api/mcp_tools/body_handlers.rs#L589-L610)、[`src/memory/mod.rs`](../../src/memory/mod.rs#L202-L215)、[`src/hooks/prescription.rs`](../../src/hooks/prescription.rs#L142-L220)、[`docs/design_doc/adr-eagle-adjudication.md`](../design_doc/adr-eagle-adjudication.md)、[`docs/design_doc/adr-contrib-distributions-freeze.md`](../design_doc/adr-contrib-distributions-freeze.md)、[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)。
