# Agent Body 复盘档案

本目录保存每次项目复盘的结论、证据、GAP、决策与 Roadmap。复盘文档是长期决策档案，不是聊天记录。

## 命名规则

- 单次复盘：`YYYY-MM-DD-<slug>.md`
- 同日多次复盘：`YYYY-MM-DD-<slug>-02.md`
- 结论变化时新增文档，并在新文档中引用旧文档；不得覆盖历史复盘。
- 使用英文 kebab-case 文件名，正文使用中文。

## 复盘索引

| 日期 | 复盘主题 | 核心结论 | 文档 |
|---|---|---|---|
| 2026-12-01 | Agent Body 终局反推与首轮项目复盘 | 项目方向正确，但工程复杂度、安全正确性和发布可信度跑在产品验证度前面；下一阶段应冻结核心、补信任、发 release、做真实任务 A/B | [2026-12-01-agent-body-endgame-review.md](2026-12-01-agent-body-endgame-review.md) |
| 2026-12-02 | 第二轮复盘：Canary 发布受阻、双轨割裂与治理再校准 | `074ed44` 修复了 core 默认、Web 鉴权与原子目录锁，但 RustSec/ARM CI 红灯阻断发版、M1 出现虚勾与双轨割裂、`body_state` 胀至 23 动作、评测 17/20 自指；必须冻结扩张、先过 M0 再真闭环 M1 | [2026-12-02-agent-body-r2-canary-and-gap-review.md](2026-12-02-agent-body-r2-canary-and-gap-review.md) |
| 2026-12-03 | 第三轮复盘：CI 全线解封后的发版排雷与实证收敛 | 严格守住 M1/M2 冻结纪律，GitHub CI Run `47014694363`（`d15504e`）首次拿下 10/10 全绿与 4 平台制品；但查出 SBOM 781B 错配、`Cargo.toml 1.1.0` 漂移与外部 A/B 缺夹具 0 实跑三颗发版地雷，需先用最小 PR 修 SBOM+版本后实打 `v1.2.0-rc1` 再跑分层 A/B | [2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md](2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) |
| 2026-12-03 | 第四轮复盘：18 天活体狗粮系统深剖与架构减法双轨裁决 | `5d6e1aa` 与 Run `47031916338` 解封发版链后转向内部体检：发现活体库 536.35 MiB（JSON 向量 5.18× + trigram 152.37 MiB）、`98.8%` 归档与老库 `trust_level='low'` 升级即失忆、`access_count=0`、`kernel_event_log` 因 `canonical:audit:backfill:v1` 早退与混跑自 12-02 静默断流；已拍板保留 `duckdb` 强制依赖并推进 R4-A 活体止血与 R4-B 双轨收敛 | [2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md](2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) |
| 2026-12-04 | 第五轮复盘：R4-A 止血后 CI 回归、历史债复燃与双轨减法零推进裁决 | `d6378b2`（R4-A）拿下 10/10 全绿后，`e968985`（PG18 红灯）与 `f6bf6a4`（`+1,345` 行非回环 WebUI SSE/鉴权致 Ubuntu `--tests` 红灯）导致发布链再度中断；同时查出 `backfill_legacy_audit` 改为每次 `open()` 全表 O(N) 扫库、`access_count` 半闭环且只改 SQLite、macOS 本机 `libduckdb-sys@1.20000.2` 编译断链新反证、R4-B 减法 0% 推进；确立 R5-0（48h 止血恢复 CI）→ R5-1（7 天删旧债、真基准与 RC 发版）→ R5-2（14 天外跑真任务 A/B 淘汰赛）三段门控路线 | [2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md](2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md) |
| 2026-12-06 | 第六轮复盘：R5-0 止血兑现后的发版逃避症、非门控百文件重构与 72 小时硬锁发版裁决 | `a5a67d5`/`f29c22f`/`53a4300`/`724ecc7` 一夜平完 R5-0 四雷并收获连续两轮 `11/11` 全绿与 macOS `make quality-gate` 2m33s 绿灯；但 `v1.2.0-rc1` tag/release（0）、社区三文件（0）与外部 A/B（0）仍未破零，团队反而推进 `b26f49a`（103 文件+9 份 HTML 全局术语重构）三度绕开发版出口并暴露 `hybrid.rs` 热度暗缝；拍板立即实施 R6-1 72 小时零重构硬锁发版与 5 题 Tier-1 外部 A/B，再入 R6-2（R4-B 减法+M1 信任+三端收口）与 R6-3 GA | [2026-12-06-agent-body-r6-r50-ci-recovery-and-pre-release-discipline-review.md](2026-12-06-agent-body-r6-r50-ci-recovery-and-pre-release-discipline-review.md) |
| 2026-12-08 | 第七轮复盘：GA 破冰之后，半接线 M1 假闭环、Post-GA 供应链红灯与零外部牵引体检 | 打破发版心魔并兑现 `v1.2.0` GA 签名发布与 Linux 宿主机库 `536.35→218.66 MiB`（`-59.23%`）实测瘦身、SPI `82→64` 与 SQL 下推；但查明 ① M1 三处半接线假闭环（`issue_approval_token` 与 `flush_audit_outbox` 全仓 `0` 生产调用、`NEXT_FENCING_TOKEN` 内存原子且 `0` 下游校验、`T5` 绕过 `body-kernel`）；② `v1.2.0` 同日遭 `RUSTSEC-2026-0650`（`serde_json 1.0.154`）击穿致 `4c08d31` 红灯；③ 4 棵 Rust 树净增 `+7,347L` 至 `153,426L`（`eagle/` `10,423L` 逾期未剥离）；④ 外部仅 `18 stars / 0 open issues` 且 `docs/eval/` 仓库留白。切换至 R7-1（72h `v1.2.1` 热修）→ R7-2（`eagle/` 物理移除 + 30 天外部 Canary）→ R7-3（双轨裁决或定位收敛） | [2026-12-08-agent-body-r7-post-ga-half-wired-m1-and-market-reality-review.md](2026-12-08-agent-body-r7-post-ga-half-wired-m1-and-market-reality-review.md) |
| 2026-12-11 | 第十轮复盘：资深用户挑刺、冻结期破防与外部破冰真实校准 | `R9-1` 热路径 opt-in 降级与 `v1.2.4`/`v1.2.6` 签名发版相继兑现，但第 4–6 轮内部盲测导致四树 LOC 反弹 `+7,765L` 至 `163,005L`、有效 SPI 破防至 `134 > 130`、`body.db` 回弹至 `254 MiB`（`audit` 流仍 `1:1`）、`v1.2.5/v1.2.6` 发布说明与 `OUTREACH-KIT` 停在旧口径、本机二进制停在 `1.2.3`，且外部 Canary 仍 `0/3`（剩 `28` 天）；以资深 Agent 用户视角对照外测计划列出 5 条真实 Issue，升级复盘 SKILL 与 `retro_snapshot.py` 至 v6，并切换至 `R10-1`（48h 口径对齐与硬冻结）→ `R10-2`（真外推破冰）→ `R10-3`（架构瘦身与 SPI 回调） | [2026-12-11-agent-body-r10-canary-audit-and-freeze-discipline-review.md](2026-12-11-agent-body-r10-canary-audit-and-freeze-discipline-review.md) |
| 2026-12-12 | 第十一轮复盘：减法兑现后的可验证性欠账——Release 口径、资产遗忘、接管仲裁与守卫失联 | `7f34b01` 兑现 R10-3（超图 `0L`、四树 `157,955L`、有效 SPI `118`、`shell_guard` `3,329L`、CI 全绿），但 Release 仍停在 `v1.2.6`、文档已引用未发版的 `memory digest`、9 个 contrib crate 不可构建、资产索引无注销路径、自动胶囊无仲裁、hook 失联放行，外部 Canary 仍 `0/3`（剩 `27` 天）；第 7 轮找茬 5 条（40–44），快照与 SKILL 升至 v7，切换至 `R11-1`（48h 文档=二进制 + `v1.2.7`）→ `R11-2`（四个不变量最小修复）→ `R11-3`（外部破冰与 Go/Pivot） | [2026-12-12-agent-body-r11-release-parity-asset-forgetting-and-claim-review.md](2026-12-12-agent-body-r11-release-parity-asset-forgetting-and-claim-review.md) |
| 2026-12-10 | 第九轮复盘：冻结突破、超图反弹与安全防护边界重审 | `v1.2.3` 正式发版并完成 `R8-T1/T2`（幽灵命令归零、CLI `asset register` 写锁补齐），但随后合入 `Issues 04–17` 与实验性双时态超图 `bdbc297`（`+5,975L`、`+4` 共享域表、`FactFrameStore` 16 方法）导致：① 四棵 Rust 树从 `b01af04` 谷底（`140,982L`）反弹 `+14,258L` 至 `155,240L`，Effective SPI 升至 `130`；② 超图自测写 P95 退化至 `2.63x–2.96x`、`N=2000` 精度增益为 `0` 且 `adr-mirix2` 存在文档脑裂；③ `shell_guard` 膨胀至 `3,380L`、本机 `body.db` `fact_frames=0`、`active memories=16`，`34a838e` 因 `macos-latest cancelled` 成为发版后第 `3` 次 CI 失败；④ 外部仍 `21 stars / 0 历史外部 PR / 0 外部 Issue / 0/3 Canary`。立项 `R9-1` 热路径 opt-in 降级与 CI 复绿、`R9-2` `2027-01-08` 外测破冰、`R9-3` `shell_guard` 收敛与冻结三树/超图去留裁决 | [2026-12-10-agent-body-r9-freeze-breach-hypergraph-rebound-and-shell-guard-review.md](2026-12-10-agent-body-r9-freeze-breach-hypergraph-rebound-and-shell-guard-review.md) |
| 2026-12-09 | 第八轮复盘：减法反弹警报、入门断链与外部 Canary 冷启动校准 | `v1.2.1`（RustSec 修复+审批/Outbox/持久 Fencing 主链路闭环）、`v1.2.2`、`docs/eval/` 及 `b01af04` 物理删 Eagle（`-18,262L` 降至谷底 `140,982L`）相继兑现；但快照 v4 揭露四大现实：① 谷底后 20 小时内又加写特性反弹 `+2,804L` 至 `143,786L` 且冻结三树 `26,986L` 零减法，同时外部仍 `21 stars / 0 历史 Issue / 0 外部 PR`、净下载约 `7` 次；② 外部入门文档 [`CANARY-30D.md:39`](../eval/CANARY-30D.md#L39) 与 [`CANARY-RECRUITMENT.md:37`](../eval/CANARY-RECRUITMENT.md#L37) 均引用二进制里根本不存在的 `agent-body init` 幽灵命令；③ CLI `asset register` 仍未接入 `guard_resource_write_store`，默认 `core` 档隐藏 8 项近期 M2 参数；④ 已发版清单仍滞留待执行条目。切换至 R8-1（修入门断链+封 CLI 锁+停特性反弹）→ R8-2（`2027-01-08` 外测破冰或转轨收缩）→ R8-3（冻结三树落日裁决） | [2026-12-09-agent-body-r8-post-subtraction-rebound-and-canary-onboarding-review.md](2026-12-09-agent-body-r8-post-subtraction-rebound-and-canary-onboarding-review.md) |

## 执行计划

- 唯一活跃路线图：[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)（已随第 11 轮复盘重校准）。
- kernel 战略决策：[`docs/design_doc/adr-kernel-runtime.md`](../design_doc/adr-kernel-runtime.md)。

## 使用方式

- 触发复盘任务时，使用项目内置 Skill（v7，覆盖双谷底反弹、Supertrait Effective SPI、`shell_guard`/超图热点、止损红线破防、外推/发版陈旧、文档 CLI 用法对照工作区与最新 Release、被排除 crate 可构建性、宿主机运行态与审计对账漂移、资深 Canary 用户找茬与 19 大反模式清单）：[`skills/agent-body-retrospective/SKILL.md`](../../skills/agent-body-retrospective/SKILL.md)。
- 每次复盘前先运行确定性事实快照脚本采集基线与增量证据：`python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github`。
- 新会话按需读取本目录，禁止无目的全量扫描历史复盘；严禁修改历史复盘正文。
- 每次复盘完成后更新本索引与 [`docs/README.md`](../README.md)。
