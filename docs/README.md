# Agent Body 文档中心 (`docs/`)

本目录统一收拢项目全部文档资产（Phase 47 / ISSUE #29 规整），保持根目录精简聚焦于代码、脚本、技能与演讲入口。

| 子目录 | 定位与内容 | 推荐入口 |
|---|---|---|
| [`docs/arch/`](arch/) | 面向架构师、开发者、终端用户的三视角全景架构说明 | [01-for-architects.md](arch/01-for-architects.md) · [02-for-developers.md](arch/02-for-developers.md) · [03-for-users.md](arch/03-for-users.md) |
| [`docs/manual/`](manual/) | 官方分卷使用手册（安装、概念、CLI、MCP、Web、Benchmark、运维） | [manual/README.md](manual/README.md) |
| [`docs/idea_doc/`](idea_doc/) | 第一性原理与产品思想演进（从比较优势到脑体分离 Agent 本体） | [04-agent-body-philosophy.md](idea_doc/04-agent-body-philosophy.md) |
| [`docs/design_doc/`](design_doc/) | 详细技术设计与规格说明（API、Benchmark、安全、图谱、Mesh、AOPCC、审计、本体、插件微内核、全栈可观测、PG 事务海马体） | [adr-kernel-runtime.md](design_doc/adr-kernel-runtime.md) · [adr-mirix2-deterministic-memory-borrowing.md](design_doc/adr-mirix2-deterministic-memory-borrowing.md) · [20-plugin-microkernel-architecture-spec.md](design_doc/20-plugin-microkernel-architecture-spec.md) · [21-observability-and-telemetry-spec.md](design_doc/21-observability-and-telemetry-spec.md) · [22-pg-tx-memory-spi-a-to-b-spec.md](design_doc/22-pg-tx-memory-spi-a-to-b-spec.md) · [23-superset-search-and-db-fuzzy-spec.md](design_doc/23-superset-search-and-db-fuzzy-spec.md) |
| [`docs/src_doc/`](src_doc/) | 开发指南、产品边界治理、唯一活跃路线图（`roadmap-endgame-m0-m4.md`）、Phase 实现台账、历史归档 (`archive/`) 与进度追踪 | [roadmap-endgame-m0-m4.md](src_doc/roadmap-endgame-m0-m4.md) · [progress.md](src_doc/progress.md) · [roadmap-phase99.md](src_doc/roadmap-phase99.md) · [roadmap-phase100.md](src_doc/roadmap-phase100.md) |
| [`docs/releases/`](releases/) | 版本发布说明（Release Notes） | [v1.2.3.md](releases/v1.2.3.md) · [v1.2.2.md](releases/v1.2.2.md) · [v1.2.1.md](releases/v1.2.1.md) · [v1.2.0.md](releases/v1.2.0.md) · [v1.2.0-rc1.md](releases/v1.2.0-rc1.md) · [v1.1.0.md](releases/v1.1.0.md) · [v1.0.0.md](releases/v1.0.0.md) · [releases/](releases/README.md) |
| [`docs/eval/`](eval/) | 可复现评测归档、双口径真实现场基线与 30 天外部 Canary 外测协议 | [eval/README.md](eval/README.md) · [v1.2.0-ga-summary.md](eval/v1.2.0-ga-summary.md) · [CANARY-30D.md](eval/CANARY-30D.md) |
| [`docs/retrospective/`](retrospective/) | 每次项目复盘的结论、证据、GAP、决策与 Roadmap 档案 | [retrospective/README.md](retrospective/README.md) · [2026-12-09-r8](retrospective/2026-12-09-agent-body-r8-post-subtraction-rebound-and-canary-onboarding-review.md) · [2026-12-08-r7](retrospective/2026-12-08-agent-body-r7-post-ga-half-wired-m1-and-market-reality-review.md) · [2026-12-06-r6](retrospective/2026-12-06-agent-body-r6-r50-ci-recovery-and-pre-release-discipline-review.md) · [2026-12-04-r5](retrospective/2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md) · [2026-12-03-r4](retrospective/2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) · [2026-12-03-r3](retrospective/2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) · [2026-12-02-r2](retrospective/2026-12-02-agent-body-r2-canary-and-gap-review.md) · [2026-12-01-r1](retrospective/2026-12-01-agent-body-endgame-review.md) |
| [`docs/markdown/`](markdown/) | 面向公众的技术传播长文与配套 SVG 图解 | [markdown/](markdown/) |

> 根目录核心入口：[README.md](../README.md) · [EVOLUTION_GUIDE.md](../EVOLUTION_GUIDE.md) · [INSTALL.md](../INSTALL.md) · [ISSUE.md](../ISSUE.md) · [presentation/index.html](../presentation/index.html)
