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

## 执行计划

- 首轮复盘已进入执行阶段，唯一活跃路线图：[`docs/src_doc/roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md)。
- kernel 战略决策：[`docs/design_doc/adr-kernel-runtime.md`](../design_doc/adr-kernel-runtime.md)。

## 使用方式

- 触发复盘任务时，使用项目内置 Skill：[`skills/agent-body-retrospective/SKILL.md`](../../skills/agent-body-retrospective/SKILL.md)。
- 新会话按需读取本目录，禁止无目的全量扫描历史复盘。
- 每次复盘完成后更新本索引。
