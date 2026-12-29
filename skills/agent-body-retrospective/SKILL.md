---
name: agent-body-retrospective
description: Agent Body 持续治理与多轮复盘技能：基于确定性快照脚本（retro_snapshot.py）执行承诺兑现审计、四视角联合对抗推演、止损红线核查、冷启动校验与反模式排查，校准唯一活跃路线图。
---

# Agent Body 复盘技能（v7）

> 复盘不是复述聊天，也不是工程成果自我表扬，而是**用冷冰冰的证据校准方向**：上一轮承诺到底在**真实生产调用链**（而非仅 `#[cfg(test)]`）闭环了多少？减法之后有没有立刻反弹加码？外部开发者跑前三条命令会不会第一分钟就报错退出？下一阶段先止什么血、再验证什么真实价值？

## Overview

本技能把单次复盘升级为**覆盖发版前、Post-GA 与外部冷启动实测期全生命周期的连续治理闭环**：

1. **确定性事实先于主观阅读**：优先调用 [`skills/agent-body-retrospective/scripts/retro_snapshot.py`](scripts/retro_snapshot.py)（v7）一次性采集 Git 增量、历史复盘变更检测、分目录 LOC 与**双基线减法谷底反弹轨迹（含后老鹰基线 `b01af04`）**、**有效 SPI 总契约（核心 SPI + `capabilities.rs` supertraits）**、**热点膨胀 LOC（`shell_guard` / `hypergraph`）**、`core` vs `full` 动作/参数与近期 M2 参数暴露审计、分层控制面探针、`outreach_version_staleness_warnings` / `release_note_staleness_warnings`、`stop_loss_breaches`（SPI/LOC/shell_guard 止损破防）、`local_runtime_drift`（宿主机二进制版本与 `audit_events` vs `kernel_event_log` 对账偏移）、**文档 CLI 用法对照工作区与最新 Release 标签**、**`workspace.exclude` crate 可构建性**、`config.example.toml` 键漂移、第 7 轮静态探针及 GitHub 真实外部牵引。
2. **承诺兑现审计（Delta Audit）**：第 2 轮起必须逐条核查上一轮路线图承诺是否真正在**默认生产运行路径**闭环，严打“只写库和单测却没有生产入口”的半接线假闭环。
3. **四视角联合对抗审视**：强制以 **CEO / 产品经理 / 架构师 / 开发者** 四个独立视角交叉质证（并覆盖发版后的外部真实信号与净减法兑现），再用**灵性原则（模板不显形）**自然融合成逻辑连绵的结论与概率性判断。
4. **路线图反向校准**：复盘若发现半接线闭环、账本分裂、落日 ADR 逾期或发版后 CI 转红，必须同步重校准唯一活跃路线图，绝不留下一份“队列全 `✅`、里程碑全 `[ ]`、线上带病运行”的幻觉文档。

## Trigger

在以下场景触发：

- 用户要求对 Agent Body 做阶段复盘、多轮回顾、发布前/Post-GA 评审、架构审计或制定下一阶段 Roadmap。
- 用户要求以终为始重新审视定位、产品边界、生态协作、外部市场牵引或是否该收敛/止损。
- 距离上次复盘出现大型提交、里程碑切换、正式发版（RC/GA）、Post-GA CI/供应链回归、净行数膨胀或重大安全/架构争议。

## Non-negotiable Rules

1. **证据先于叙事**：所有事实性结论必须落到源码 `file:line`、测试、CI 日志、Git 历史、真实活体数据库聚合统计或权威外部来源。
2. **区分事实、推断、判断**：正文清晰区分“已验证事实”“机制推断”和“概率性判断（含前提假设、适用边界与反证条件）”，绝不把未完成的 CI/测试或单测想象成生产闭环。
3. **不被 HTML 干扰**：严禁把 `presentation/*.html` 作为架构或功能已闭环的证据。
4. **复盘不夹带实现**：复盘任务只修改复盘脚本/技能、复盘档案、文档索引与路线图基线；**严禁在复盘中顺手修改 `src/`、`kernel/`、`contrib/`、`distributions/` 或 `Cargo.toml`/`Cargo.lock` 产品代码**。
5. **历史复盘不可篡改（含断链处理边界）**：每轮复盘必须写新文件 `docs/retrospective/YYYY-MM-DD-<slug>.md`（同日加 `-02`），显式引用上一轮复盘文件，绝不覆盖或修改历史复盘正文——即使历史复盘曾引用的代码路径后来被物理删除，也**禁止回头删改旧复盘**（应由链接校验器豁免历史归档，或在新一轮复盘中统一标注历史引用已失效）。
6. **灵性原则（模板不显形）**：下方结构与四视角是分析骨架，写成文章时必须逻辑衔接自然、口语化且惜字如金，不要机械照搬空洞模板词或生硬问答框。
7. **安全与隐私**：禁止泄露任何 Token/密钥/真实敏感路径；安全缺陷只说明攻击面、受影响路径与收敛方向，不构造可直接利用载荷。
8. **双基线减法审计与 5 分钟冷启动实测**：减法审计不仅看起止总差值，还必须核查**区间谷底反弹量（`rebound_from_min_lines`）**，防止先删一万行再暗中涨回几千行；对 `README.md` / `INSTALL.md` / `docs/eval/*.md` / `docs/manual/*.md` 中面向外部开发者的每一条 `agent-body <子命令> [参数]`，必须同时对照**工作区源码**与**用户实际装到的最新 Release 标签**校验存在性（二级子命令与长参数一并查），杜绝第一分钟即报错的“幽灵命令”和“文档跑在二进制前面”。
9. **Release 口径优先于工作区口径**：外部用户装到的是 latest Release，不是 `main`。判断“文档是否可用”一律以 Release 标签的 CLI 面为准；工作区新增命令要么随版发出，要么在文档标注最低版本。下结论前先 `git rev-parse <tag>` 确认标签指向的 commit——tag 可能晚于被测 commit，不能凭印象断言“Release 缺某个修复”。
10. **解耦不等于删除**：移出默认 workspace 的 crate 必须仍可单独构建（自带空 `[workspace]`）并纳入可选校验目标，否则按“静默腐烂”记账，不算减法成果。
11. **并发与失败路径必须实操**：凡文档承诺“单消费者接管 / Fail-Closed / 一次性”的语义，必须构造并发或故障场景（同一工作区两个会话、文件被删、客户端 `PATH` 里没有二进制）复现，不以单会话 happy path 推断。
12. **复测脚本有效性**：回归历史 issue 时先确认脚本的调用上下文（cwd、隔离 `HOME`、协议序列）与真实用户一致；因上下文失效得出的“已修复 / 仍存在”结论一律作废重跑。
13. **删除被拒不绕过**：验证环境清理命令被安全检查拒绝时，不拆分、不改写、不换工具重试，改用非删除方案并如实报告残留，由用户决定是否删除。

## Workflow

### Step 0: 划定基线与验收口径

- 确认本轮复盘对象（全盘 / Post-GA 体检 / 某阶段开关）、对比起点（上一轮复盘基线 commit）和核心决策问题（发补丁热修 / 执行落日减法 / 止损收敛）。
- 若用户未给验收标准，先自建验收口径：至少回答“上轮哪些承诺真闭环、哪些属半接线或失真、发版后外部与供应链真相如何、当前主要矛盾是什么、下阶段严格门控排期是什么”。

### Step 1: 先跑确定性事实快照（禁止盲扫）

在逐个文件读源码之前，先执行仓库内置确定性快照脚本（v7）：

```bash
python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github
```

重点检查 v7 高信号字段：
- `git.historical_retro_mutations` 与 `manifest_and_loc`：不仅看单轮净增减，更看相对后老鹰谷底（`post_eagle_floor@b01af04`）与本轮谷底的双重反弹量（`rebound_from_post_eagle_floor` / `rebound_from_min_lines`）、`effective_spi_methods_total`（`spi_methods` + `capabilities.rs` supertrait 方法总和，防隐形 SPI 绕过），以及热点模块 LOC（`hotspots.shell_guard_lines`、`hotspots.hypergraph_lines`）；
- `stop_loss_breaches` 与 `local_runtime_drift`：核查是否击穿 `effective_spi <= 130`、`shell_guard <= 3500`、冻结期 `rebound <= +500L` 等红线；核查宿主机 `agent-body --version` 是否滞后于仓库版本，以及 `body.db` 中 `audit_events` 与 `kernel_event_log` 是否出现行数分裂；
- `mcp_surface`：`core_hides_recent_m2_params` 是否暴露出“默认 `core` 档屏蔽了刚发版的新增治理解药参数”的体验割裂，以及 `body_state_core_param_count` 是否突破简洁预算；
- `runtime_parity` 分层控制探针：`fencing_token_write_guards` vs `fencing_token_release_validators` vs `fencing_token_cli_asset_register_guarded`、`sleep_compaction_prod_callers`、`approval_token_prod_callers`、`audit_outbox_prod_flush_callers`；
- `eval_and_governance` v7 新增：`working_tree_cli_ghost_commands` / `working_tree_cli_ghost_subcommands` / `doc_cli_unknown_flags`（文档用法对照工作区，已含 `docs/manual`）、`latest_release_tag` / `release_cli_ghost_commands` / `release_behind_head_commits`（文档对照最新 Release）、`workspace_excluded_crates` / `excluded_crates_unbuildable` / `excluded_crates_not_in_check_extensions`、`config_example_unknown_keys`、`round7_probes`（资产注销路径、胶囊工作区 claim、hook 模板 fail-closed）；任何非空清单都要逐条实操复核，脚本只负责检出，不负责定性；
- `eval_and_governance` 与 `github`：`onboarding_cli_ghost_commands`、`release_note_staleness_warnings`、`outreach_version_staleness_warnings`、`roadmap_consistency.warnings`、`adr_contradictions`、`canary_days_remaining`，以及 `external_issues_all_time` / `external_prs_all_time` / 分版本 `organic_downloads_est`、`unreleased_tags`、`latest_completed_ci_run` 与 `post_release_failed_ci_runs_count`；
- **活体治理 9 大新特性与门禁实证检查**：逐项核查真实生产调用链（非仅 `#[cfg(test)]`）是否覆盖错误记忆降级熔断、`asset_segments` 切片、SKILL 冷库托管唤醒、三道同步写穿屏障、4D 资产碰撞防重、临时环境回收账本、6D 反熵增三端对等、事实层手工录入（`07_fact_manual.js`）与冲突记忆原子覆盖（`08_memory_override.js`）；同步审查 `src/web/policy_guard.rs` 是否拦截全部写路由及 `GET /api/v1/ecosystem/artifacts?sync=true|1|yes`、文档是否诚实区分 WebUI+REST 与仅 REST 入口，以及 PG 回归是否以 `AGENT_BODY_REQUIRE_PG=1` fail-closed 执行（避免将 `[SKIP][PG]` 误计为实测通过）。

### Step 2: 承诺兑现与生产闭环审计（第 2 轮起必做）

拿着 Step 1 的基线与增量统计，对比**上一轮复盘文档**与**唯一活跃路线图**（`docs/src_doc/roadmap-endgame-m0-m4.md`），把上一轮每一项承诺和“明确不做”分类定性为五档之一：

- **真闭环（Production End-to-End Verified）**：默认构建、默认配置与真实生产入口均已闭环且有负测保护。
- **半接线/假闭环（Half-Wired / Test-Only Loop）**：功能或防御逻辑与 `#[cfg(test)]` 齐全，但生产链路缺失生产者、消费者或下游校验者（例如有签发函数却无任何 CLI/Web 调用者，或有写前 Outbox 却无后台自动 flush）。
- **仅原型/单轨（Prototype / Feature-Gated Only）**：代码在 `kernel/` 或 opt-in feature 中存在，旗舰却另写平行实现或仍走旧路径。
- **未闭环/受阻（Blocked / Open）**：有硬退出门未过（例如 Post-GA RustSec 红灯、A/B 核心口径未达 `-30%`、外部试用为零）。
- **违反非目标/纪律漂移（Scope or Discipline Drift）**：冻结目录继续加码、逾期不执行落日 ADR、或反向修改历史复盘文件。

### Step 3: 四视角联合对抗审视、资深 Canary 用户找茬与 19 大反模式排查

围绕命中怀疑点的高信号源码、CI 日志、真实活体库与 GitHub API 状态，以四个独立视角做严格质证：

| 视角 | 必审核心问题 | Post-GA 增量必看点 |
|---|---|---|
| **CEO** | 外部价值到底有没有人用起来？是不是在用“工程与重构勤奋”或“元工具研发”掩盖“市场零牵引”？借鉴竞品时是否围绕宿主机控制面高杠杆转化而非盲目照搬？何时必须止损转向？ | `external_issues_all_time` / `external_prs_all_time` / 分版本 `organic_downloads_est`、`canary_days_remaining`、30 天冷启动验证阈值 |
| **产品经理** | 安全与降本开关上线后，外部开发者前 5 分钟能不能跑通首条入门流、装完 3 分钟能否直观看到省盘/省 Token/防撞价值？竞品可借鉴的透明化体验是否被本土化重塑？ | `onboarding_cli_ghost_commands`、`release_cli_ghost_commands`、`doc_cli_unknown_flags`、`config_example_unknown_keys`、`body_state_core_param_count`、`core_hides_recent_m2_params`、`docs/eval/` 可复现性 |
| **架构师** | 减法有没有在谷底后反弹加码？是否通过 `capabilities.rs` supertrait 绕开 `spi_methods` 红线？默认热路径写/查延迟是否违反自家 ADR 门禁？纯文本正则解析器是否失控膨胀？ | `rebound_from_post_eagle_floor`、`effective_spi_methods_total`、`hotspots.shell_guard_lines` / `hypergraph_lines`、`kernel/contrib/distributions` 冻结树行占比、`excluded_crates_unbuildable`、`round7_probes.asset_*` |
| **开发者** | Post-GA CI 与发布纪律是否真格执行？ADR 文档与代码实现、路线图之间是否存在自相矛盾？各端写入口是否端到端一致？ | `Cargo.lock` 与 `rustsec`、`latest_completed_ci_run` / `post_release_failed_ci_runs_count`、`adr_contradictions`、各端写入口一致性、`round7_probes.capsule_injection_has_workspace_claim` / `claude_hook_template_*` |

**竞品借鉴硬纪律（Peer-Product Borrowing Discipline）**：
- 任何同类产品（记忆系统 / 沙箱 / 多 Agent 协调 / 工具发现）的思路，必须按 **Agent Body 宿主机控制面** 定位重构融入，禁止原样照搬外部重基础设施或研究型全套图谱；
- 优先选择 **0 新表 / 0 新 SPI** 的只读投影与边界协同方案（如人类可读记忆摘要投影、`git worktree` 感知协调、Fail-Closed 交接 OS 沙箱），避免在 3 套存储后端上同时增加表与 trait 维护税；
- 凡涉及写入/检索默认热路径的特性，在实测通过 **写入 P95 增量 `<= +15%`** 与 **真实任务 `Track 3 uncached <= -30%`** 双门禁前，一律默认 `opt-in` 关闭。

同时逐项对照 **19 大反模式红旗清单**（并从 [`docs/eval/CANARY-RECRUITMENT.md`](../../docs/eval/CANARY-RECRUITMENT.md) 与 [`.github/ISSUE_TEMPLATE/canary_feedback.yml`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml) 的**资深外部用户视角**做一次冷启动与多日试用找茬）：

1. **勾选漂移**：Roadmap 标 `[x]` / `✅`，但默认旗舰运行路径仍绕过设计目标或停在旧适配器。
2. **跳级扩张**：前序退出门未过即在同批提交里混写后续里程碑特性。
3. **God-Tool 膨胀**：`core10` 外壳不变，但 `body_state` 复合工具未按 RFC 28 领域拆分（`body_handoff` / `body_governance` / `body_fact_write` / `body_ops_state`，`dev`/`ops` 各自 `<= 4075 B`），或新特性未登记 `FEATURE_CATALOG` 并通过 `agent-body body evolution --features` 健康门禁。
4. **SPI 与代码双膨胀**：宣称减法收口，实测 `src/`/`kernel/`/`contrib/` 总 Rust 行数却净增且冻结目录继续加码。
5. **自证式审批**：PDP 直接采信调用方传入的 `confirm: true` 作为人类确认凭证。
6. **无生产者的防御层**：增加了 `trust_level` / `contradiction_refs` 等隔离字段与召回过滤，但生产写入路径只填默认值。
7. **自嗨评测**：真实任务评测集主要考察仓库自身文档，或缺少成对对照记录。
8. **假绿门禁**：本地缺工具而门禁回退通过，但远程 GitHub CI 红灯阻断制品产出。
9. **无生产者 / 无消费者 / 无校验者假闭环（Half-Wired Controls）**：废弃旧机制并写完新安全/Outbox/锁模块与满屏单测，但生产代码没有任何入口签发审批令牌、没有任何后台任务消费 Outbox、或锁递增序列仅存于进程内 `AtomicU64` 且下游零校验——结果上线后要么能力砖死，要么形同虚设。
10. **路线图账本分裂、单机黑盒评测与历史篡改**：活跃队列全 `✅` 但里程碑节仍保留 `[ ]` 旧叙事、发版说明与真实 commit 矛盾、A/B 评测台账只留在创始人单机目录导致仓库外无法复核，或为了消除断链而直接改写历史复盘文件。
11. **减法后反弹与零用户元工具逃避（Post-Subtraction Rebound & Meta-Tool Escapism）**：一次减法把总行数压到阶段谷底后，在外部真实用户仍为 `0` 时迅速回弹新增数千行竞品灵感特性，随后又继续堆砌“统计 0 条外部反馈的脚本与基准套件”，以高频产出代替市场验证，同时粗粒度字符串探针（如把 struct 字段声明计入强校验者）制造安全全闭环错觉。
12. **幽灵入门命令与发版后陈旧账本（Ghost Onboarding CLI & Post-Release Staleness）**：面向外部 Canary / 安装者的入门手册写了二进制里根本不存在的子命令（如 `agent-body init`），或发版/打 tag 已完成并推送远端，发版文档与路线图顶栏仍滞留 `待执行 / 待 push` 幽灵清单。
13. **隐形 Trait 扩容与复盘基线洗白（Supertrait SPI Circumvention & Baseline Creep）**：把大量存储方法塞进 `capabilities.rs` 等组合 supertrait 保持名义 `spi_methods` 看似平稳，却让每家后端同步背负百余个有效 SPI 方法；同时每轮复盘把 LOC 反弹起点重置为上轮基线，洗白从后老鹰谷底（`b01af04`）以来的累计反弹总量。
14. **无门控热路径写放大与 ADR 内部精神分裂（Unvalidated Hot-Path Write Amplification & ADR Split-Brain）**：在自测基准明确违背自家 ADR 性能门禁（如写入 P95 放大 `2.6x–2.96x` vs 门禁 `<= +15%`）且无 `Track 3 uncached` 真实增益时，仍把同步派生索引默认挂进核心读写热路径；同时在同一份已声明 `Accepted/Implemented` 的 ADR 与路线图里保留“先冻结 / 0 新表 / 0 代码”矛盾段落。
15. **应用层纯文本解析打地鼠膨胀（App-Layer Regex Whack-a-Mole Bloat）**：为追堵 bash/脚本重定向与端口绕过，在应用层不断堆叠数千行词法与正则解析器（如 `shell_guard*.rs`），试图静态解决不可判定的任意 shell 解析问题，而不切换为“动态不可判定命令 Fail-Closed + 对接 OS 沙箱边界”。
16. **盲测闭环内卷与止损红线破防（Blind-Test Patch Spiral & Stop-Loss Breach）**：在外部真实用户仍为 `0/3` 且已宣布“代码冻结、全力外推”的窗口期，仍反复通过内部多轮盲测连续修补数十个内部 Issue 并顺手向 `capabilities.rs` 加方法、向 `src/` 增写数千行代码，直接击穿自定 SPI/LOC 止损红线，甚至顺带破坏 `audit_events == kernel_event_log` 对账、漏发 `unreleased_tags`、连作者本机二进制与外推文档版本号都来不及同步。
17. **文档跑在二进制前面（Docs Ahead of Shipped Binary）**：同一提交里改了二进制能力与对外文档却没发版，而快照只拿工作区二进制比对，于是“文档可用”永远为真、用户装到的 Release 第一分钟报错。能力与文档同提交时，必须同时过 Release 标签这一关。
18. **只增不减的索引与静默失效（Append-Only Index & Silent Fail-Open）**：索引或账本只有写入与标记、没有注销与回收路径，删除源文件后旧条目仍被召回且占满磁盘；或守卫在起不来（`exit 127`）、竞争失败（已被他人接管）时静默放行 / 返回空对象，用户以为有护栏、实际没有。
19. **解耦即腐烂（Decoupled-but-Unbuildable）**：把扩展 crate 移出默认 workspace 却不给独立 `[workspace]`、不纳入任何校验目标；代码仍占仓库，却没有任何命令能编译它，提交说明承诺的“按需验证”并不存在。

### Step 4: 实证核查与实时状态确认

- 针对高风险发现精读精确的 `file:line`，并用 `grep -rn`（或已安装时用 `rg`）验证全仓生产非测试调用者数。
- 运行低成本确定性校验（`make quality-gate`、`make citizen-audit`、`make evolution-check`、`make verify-tooling`）；若本地缺少 `cargo-audit`/`clippy` 等工具必须如实披露工具链差异。
- 条件允许时检查本机活体数据库只读聚合健康度（库体积、归档清理比例、`contradiction_refs` 实绩、事件对账），但必须屏蔽敏感内容。
- 需要验证“回收 / 摘要 / 压缩”类结论时，用 `file:…?mode=ro` 或 sqlite3 backup API 把活体库复制到隔离目录再跑写操作；绝不在宿主机状态目录上执行 `storage compact`、`uninstall` 等写操作。
- 安全 / 守卫类重构后做新旧二进制黑盒差分：同一批用例分别跑旧 Release 与 HEAD，差异清单比读 diff 更可靠（`0` 差异也要留档）。
- 联网检查时务必标注精确到分钟的北京时间（UTC+8），严禁猜想尚未结束的 CI Job 结果。

### Step 5: 撰写复盘文档与重校准路线图

1. 在 `docs/retrospective/YYYY-MM-DD-<slug>.md` 产出复盘文档（英文 kebab-case 文件名，正文中文）。
2. 同步重校准 **唯一活跃路线图** `docs/src_doc/roadmap-endgame-m0-m4.md`：
   - 彻底清理“队列 `✅` vs 里程碑 `[ ]`”的账本分裂，实事求是更新 M1/M2 已落地部分与新暴露的半接线/供应链阻塞；
   - 启用严格门控的下一阶段执行队列与可停损红线（不过门不解锁后继阶段）；
   - 追加本轮真实验证台账与快照摘录。
3. 更新索引文件：[`docs/retrospective/README.md`](../../docs/retrospective/README.md) 与 [`docs/README.md`](../../docs/README.md)。

### Step 6: 门禁校验与三段式交付

执行并确认全部通过（本技能 `SKILL.md` 受 `scripts/citizen_sync.py` C15 监管，改动后必须运行演化与一等公民门禁）：

```bash
python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github
python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --json >/dev/null
make evolution-check
make citizen-audit
make verify-tooling
make quality-gate
git status --short
git diff --stat
```

确认 `eval_and_governance.roadmap_consistency.warnings` 归零、无任何产品 Rust 代码与历史复盘/HTML 被误改，最终向用户输出精炼中文三段式总结（文件路径 / 做了什么 / 验证结果、核心决策与下一步建议），全部文件引用使用可点击 `file://` 链接。

## Deliverable Outline (灵性组织，禁止机械套壳)

每份第 2 轮及后续复盘文档应自然涵括以下逻辑要素（标题与组织可根据每轮核心矛盾微调，但要素不可缺失）：

1. **基线与核心判断（含概率性判断）**：当前版本/Commit/Post-GA CI 真相、本轮最核心的犀利定性与 90 天胜率/败局推演（写明前提假设与边界）。
2. **上轮承诺兑现审计（Delta Audit）**：逐项对照并区分真闭环 / 半接线假闭环 / 原型或双轨漂移 / 受阻。
3. **以终为始：终局假设校验与产品边界再校准**：结合外部市场反馈校准终局、明确真减法与战略收敛边界。
4. **四视角深剖与问题总账（P0 / P1 / P2）**：融合 CEO/PM/架构师/开发者洞见与反模式清单排查，逐条附 `file:line` 证据与影响半径。
5. **终局 GAP 矩阵与主要矛盾**：现状 -> 终局 -> 主要矛盾 -> 填平杠杆 -> 量化门控指标。
6. **严格门控的下一阶段 Roadmap 与止损线**：阶段时间窗、硬性 Exit Gate（不过门不进入下一阶段）、明确不做的止损红线。
7. **实操验证账本、待拍板事项（多方案+推荐）与下轮复盘触发条件**。
8. **精确信源与代码索引**。
