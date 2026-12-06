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

## 执行计划

- 唯一活跃路线图：[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)（已随第 6 轮复盘重校准）。
- kernel 战略决策：[`docs/design_doc/adr-kernel-runtime.md`](../design_doc/adr-kernel-runtime.md)。

## 使用方式

- 触发复盘任务时，使用项目内置 Skill（v2）：[`skills/agent-body-retrospective/SKILL.md`](../../skills/agent-body-retrospective/SKILL.md)。
- 每次复盘前先运行确定性事实快照脚本采集基线与增量证据：`python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github`。
- 新会话按需读取本目录，禁止无目的全量扫描历史复盘；严禁修改历史复盘正文。
- 每次复盘完成后更新本索引与 [`docs/README.md`](../README.md)。
