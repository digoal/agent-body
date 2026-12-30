# Agent Body — Release Notes

本目录存放每个版本的发布说明，每个版本一个文件，滚动发布。

| 版本 | 发布日期 | 核心里程碑 | MCP 工具 | 测试数 |
|:---:|:---:|:---|:---:|:---:|
| [v0.1.0](v0.1.0.md) | 2026-11-15 | 工程骨架、配置/存储/放置/扫描/环境五大核心模块 | — | — |
| [v0.2.0](v0.2.0.md) | 2026-11-15 | MCP Server、Daemon Watcher、依赖链、混合检索、会话管理 | 14 | — |
| [v0.3.0](v0.3.0.md) | 2026-11-15 | 宿主自治生态、CodeGraph 联邦、TUI 看板、系统实装 | 22 | 40 |
| [v0.3.1](v0.3.1.md) | 2026-11-18 | 三位一体架构、三存储引擎、DuckDB 分析、多 Agent 协作锁 | 31 | 137 |
| [v0.3.2](v0.3.2.md) | 2026-11-18 | 运行依赖显式化与可移植部署 (preflight / config 模板 / INSTALL.md / 四层贯通) | 31 | 140 |
| [v0.4.0](v0.4.0.md) | 2026-11-19 | Web UI 2.0 昼夜蓝图、40 工具 100% 同步、Ollama 三层元数据、数据治理硬化与双轨实证 Benchmark | 40 | 202 |
| [**v1.0.0 GA**](v1.0.0.md) | **2026-11-23** | **脑体分离 Agent 本体完整体：43 工具 · 88 SPI · 18 等待事件/性能体检 · AOPCC · 3 层图谱 · Mesh v1.0 · 双域审计 · Benchmark v3.8 · >1500L=0 模块化 · 320+ 全测全绿** | **43** | **320+** |
| [**v1.1.0**](v1.1.0.md) | **2026-12-01** | **Phase 58~99 完整体：三态 `shadow_ab` · Know-How & Omni-RRF · 超集检索 × DB 模糊 · 微内核 3+12+3 · PG 18 事务海马体方案 A→B · 原生 PreToolUse Token Guard · Eagle 效能画像/处方/DiD 归因/净值账/机制级随机实验 · 四平台发版 (`Linux/macOS × x86_64/ARM64`) · Bench v4.1 (`W1~W22`, `DQ1~DQ12`, `PR-01~16`) · 16 类一等公民 CC-1~CC-8 对齐 · Phase 99 信任收敛与运行时正确性基线 · Phase 100.1 ActionEnvelope 与规范审计事件日志 · Phase 100.2 窄能力 SPI · Phase 100.3 旗舰规范源与可重建投影** | **43** | **721** |
| [v1.2.0-rc1](v1.2.0-rc1.md) | 2026-12-06 | M0 canary：core10 默认、P0 止血、CI 零假绿、可复现构建、非 root 部署、SBOM/签名/provenance 发布链 | 43（默认暴露 10） | 744 |
| [**v1.2.0 GA**](v1.2.0.md) | **2026-12-07** | **M0 + M1 内置信任切片 + M2 记忆代谢：R6-1/2/3 全量收口、OOB 审批、WAL+Outbox、`MemoryRecord v2`、Token Guard / 作用域热水合与跨会话评测** | **43（默认暴露 10）** | **832** |
| [**v1.2.1**](v1.2.1.md) | **2026-12-08** | **安全与 M1 闭环补丁版：升级 `serde_json 1.0.157` 修复 `RUSTSEC-2026-0650`；补齐 `approval_token` 带外签发、`AuditOutbox` 生产排空与跨进程持久 `fencing_token` 下游校验；修复 macOS `/tmp` 符号链接 CI 单测兼容与 `OBS-04` 抖动容忍** | **43（默认暴露 10）** | **846** |
| [**v1.2.2**](v1.2.2.md) | **2026-12-09** | **R7-2 架构减法 × M1 Fail-Closed × R7-T5 外测与零膨胀记忆治理版：物理删除 `src/audit/eagle/`（`eagle_rs_loc=0`）；补齐 M1 写/锁/资产策略分级、`mesh/security.rs` DNS fail-closed、`Dev` profile 收窄与单轨 ADR；合入胶囊抗投毒契约、全端脱敏 `RecallReceipt v1`、零 LLM 睡眠门控、`placement_rule_apply` L2 防撞与零新表轻量记忆修订链（`supersedes_id`/`expected_version` CAS/`outdated` 退场），保持 0 新表/0 新 SPI/43 MCP 工具；发布 `docs/eval/` 归档与 `CANARY-30D` 外测启动包** | **43（默认暴露 10）** | **687** |
| [**v1.2.3**](v1.2.3.md) | **2026-12-10** | **外部试用冷启动、CLI 围栏闭环与发布稳定性补丁版：新增 POSIX Fail-Closed 安装脚本 `scripts/install.sh` 与 `agent-body init --client` 即插即用 MCP 片段；补齐 CLI `asset register` `fencing_token` 防脑裂护卫（`3/3` 闭环）与 `core` 档 M2 轻量参数（`3,299 B < 3,500 B`）；修复 `canary_feedback.yml` 模板校验、强化 CI PR `concurrency` 保护并上线外推物料包 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md)** | **43（默认暴露 10）** | **—** |
| [**v1.2.4**](v1.2.4.md) | **2026-12-11** | **R9-1 热路径止血 × Canary 盲测与第 3 轮 Issue 18–21 闭环 × macOS CI 修复版：实验性双时态超图降级为 opt-in 默认关闭、修复旧库迁移与 W18 60s TTL；闭合 FTS5 多词回退、镜像安装、单消费者恢复与 4 项 P2 UX；完成 `init`/`hooks generate` 非破坏合并（Issue 18）、WAL 快路径与 Fail-Safe 降级（Issue 19）、Stop 自动接力胶囊与 `CLAUDE.md` 指引（Issue 20）、协作锁过期预警与临期提醒（Issue 21）** | **43（默认暴露 10）** | **583（`560 lib + 23 专项回归`）** |
| [**v1.2.5**](v1.2.5.md) | **2026-12-11** | **（内部过渡标签 `206e5e5`，无独立 Release，全部能力已合入 GA `v1.2.6`）第 4 轮盲测 Issue 22–26 闭环：接力胶囊 `workspace_root` 隔离、`Stop` 意图拆解、`ReadLedger` 隔离、`storage compact` 裁剪 `audit_events`、`OUTREACH-KIT.md` `< 3.5 KB` 对齐** | **43（默认暴露 10）** | **608（`567 lib + 41 集成`）** |
| [**v1.2.6**](v1.2.6.md) | **2026-12-11** | **第 5 轮外部用户审计 Issue 27–34 闭环补丁版：SQLite/PG/DuckDB 三后端按工作区直接检索接力胶囊并补齐 7 天自动过期与路径变体/子目录锚点对齐（Issue 27/30）；Claude `SessionStart` 区分 `compact` 只读注入与 `startup` 消费、`body resume` 按工作区隔离（Issue 28）；同会话子代理协作锁触发 `ask` 预警点名双方而非跨会话 `deny`（Issue 29）；`read_ledger` 按会话组 24h 活跃窗口防误淘汰并设 2000 紧急上限（Issue 31）；`storage compact` 无损归档 `.jsonl.gz` 并裁剪过期 `changes` 行（Issue 32）；新增 `agent-body uninstall` 可逆卸载与未初始化/清除后 Bridge 零写盘透传守卫（Issue 33）；修正客户端模板 CLI 幽灵命令并新增自动回归守卫（Issue 34）** | **43（默认暴露 10）** | **760（工作区 77 目标全测）** |
| [**v1.2.7**](v1.2.7.md) | **2026-12-12** | **（内部过渡标签 `f0d7ecc`，无独立 Release，全部能力已合并至 `v1.2.8`）R10 减法落地 × `memory digest` × 文档/扩展对齐（Issue #42、#44）** | **43（默认暴露 10）** | **760+** |
| [**v1.2.8**](v1.2.8.md) | **2026-12-12** | **R10 减法落地 × `memory digest` × 第 8 轮外部盲测（Issue #45–#55）全闭环版：合并 `v1.2.7` 全部特性（`hypergraph=0L`、`memory digest`、`contrib` 独立构建）；修复外测冷启动 `PATH`/MCP 接入缺口（#46）、可逆卸载与删二进制恢复指引（#47）、外部数据诚实度校准（#48）、四档位 MCP 工具权威矩阵对齐（#49）、`canary_feedback` Issue 主通道与脚本 A/B 闭环（#50）、CLI 幽灵命令/子命令清理（#52/#53）、`SECURITY.md`/Cosign/SLSA 对齐（#54）及跨文档版本与工作台/路演口径统一（#55）；升级 `test_tooling.py` 与 `retro_snapshot.py` 自动化防漂移门禁** | **43（默认暴露 10）** | **760+** |
| [**v1.2.9**](v1.2.9.md) | **2026-12-14** | **R9 外部反馈（#57–#67）× Canary-30D 多轮盲测闭环 × 跨平台 CI 稳定性补丁版（Bench v4.1）：修复自定义 `data_dir` 自动联动 `db_path`、拒绝空白 `memory add`、`init --out-dir` 未传 `--client` 警告与 `install.sh` 下载卡顿检测；补齐 `--version` 提交哈希、`shell_guard` 拦截边界与 Codex 接入文档、精简发行版 `--no-default-features` 编译说明；修复 macOS/Linux 软链接路径规范化单测及并发环境变量竞态；合入认识论边反馈（`L1_INTERVENTIONAL`/`quarantined`）与 Simpson 分层监测及全对齐审计 P0/P1 修复** | **43（默认暴露 10）** | **1029** |
| [**v1.3.0**](v1.3.0.md) | **2026-12-21** | **M0–M4 终局工程全量交付 × 记忆谱系钻取与质量治理里程碑版（Bench v4.1 · 0 新外部 Cargo 依赖）：合入摘要-细节谱系钻取与 `boost`/`downweight`/`evict`/`govern` 三端 1:1:1 治理（含 WebUI `09_memory_governance.js`）；M0 `storage cold-export`、`defer_loading` 渐进披露、内核故障注入与 `evolution-radar` 技能；M1 Central PDP（debug P99=28µs）、内核不变量、IFC Taint Vault（`secret_ref` 零明文）、TrajectoryGuard（联合 P99=59.83µs）与 42/42 对抗拦截（0.00% ASR）；M2 `MemoryRecord v2` 认知分层、`memory recompile`、惊喜门禁、本地稀疏 PPR 与 UTF-8 字节预算（P95=2.408ms < 15ms）；M3 供应链投毒扫描、SHA-256 能力钉扎 Fail-Closed、`input_examples` 与 ConformanceKit；M4 双轨 `VQueue` 隔离（在线 P99 抖动 -8.87%）、原子认领 `task_claim`（12 Agent 零脑裂）、Ed25519 联邦令牌与 TTL CoW 状态分支；CLI 模块瘦身（全仓 `>1000L` 生产文件 = 0）** | **43（默认暴露 10）** | **1029** |
| [**v1.4.0**](v1.4.0.md) | **2026-12-24** | **RFC 24 脑体神经总线与多面连接器里程碑版（`9613b44` · 已发布 Release · B1 总线抽象 × B2 MCP Gateway × B3 Opt-In Shell Shim · Bench v4.1 · 0 新外部 Cargo 依赖）：落地 `Brain-Body Bus` 四正交原语与 6 家客户端声明式画像；上线 `agent-body mcp --gateway`（SHA-256 钉扎 Fail-Closed + PDP + IFC + 脱敏蒸馏 + `TrajectoryGuard` + 双域审计，P99 `<2ms`）与第 34 组 CLI `agent-body shim {install,status,uninstall}`（只读快路径 `p50=1µs/p99=21µs`）及 `SovereignLedger` 三档诚实分级** | **43（默认 core/minimal 10）** | **1114** |
| [**v1.4.1**](v1.4.1.md) | **2026-12-26** | **发行后安全/记忆/连续性加固与 v2.0–v4.0 全量实测闭环版（`5b0e8b7` · 已发布 Release · Bench v4.1 · 0 新外部 Cargo 依赖）：`shell_guard` AWS/SQL 拦截（对抗 `42/42`、`0.00% ASR`、`p99=28.70µs`）、`PreInvocation` 召回门控与 FTS5 时效排序、同主体事实自动 superseded、稀缺数值锚点与非 git `workspace_root` 边界修复、`DEPLOY_ENV=prod\|sandbox` 与 `WEB_HOST/WEB_PORT` 覆盖；完成 `34/34` CLI、`17/17` 演说 HTML Playwright、`M-04` `n=4` 配对中位 **`-17.0%`** 全闭环验收** | **43（默认 core/minimal 10）** | **1167** |
| [**v1.4.2**](v1.4.2.md) | **2026-12-26** | **Canary 招募对齐 × 方案 C 全量落地版（Bench v4.1 · 0 新外部 Cargo 依赖）：`Stop` 接力胶囊口语/状态问询过滤、SQLite `fact_key` 写穿 superseded 与三端 Fail-Closed 统一、`[[gateway.secret_bindings]]` 零明文凭据保险箱、混合检索 2-Hop 稀疏 PPR（跳过 `quarantined` 边）与 24h 幽灵资产 GC 接线；全面同步 `README`/`INSTALL`/Canary 招募物料与演说 HTML SSoT，消除预编译包与 `main` 版本落差** | **43（默认 core/minimal 10）** | **1172** |
| [**v1.4.3**](v1.4.3.md) | **2026-12-28** | **Wave P0/P1 语义蒸馏自适应 × Wave 3/4 数字员工护栏与企业原语 × RFC 27 零编译基因包现实代数版（Bench v4.1 · 0 新外部 Cargo 依赖）：上线语义分型蒸馏画像与中窗口自适应 ROI 门控、`BriefAssembler` KV-Cache 前缀稳态、`hooks harvest` 与 `AGY / Claude / Codex` 跨会话回放基准；落地 18 项 `FEATURE_CATALOG` 反纸上谈兵记分卡与幂等/绑定审批/工单回执/故障分类原语；推出 `gene_pack.toml` 四槽位零编译基因包（`Reality FDW` 图谱投影、`R0~R3` 四级现实事务与 Saga 补偿、`skill gene-{validate,scorecard,crystallize}` 达尔文记分卡及 `pg-dba` 标杆包）** | **43（默认 core/minimal 10）** | **1416** |
| [**v1.5.0**](v1.5.0.md) | **2026-12-28** | **RFC 28 Phase 2 — `body_state` 4 领域内聚拆分里程碑版（Bench v4.1 · 0 新外部 Cargo 依赖）：将 81 个 action 互斥拆分为 `body_handoff`/`body_governance`/`body_fact_write`/`body_ops_state` 4 个领域 MCP 工具（`dev=21` / `ops=23` / `full=47`，每领域紧凑 JSON 均 `<= 3,966 B`），冻结 `core`（10 工具 / `3,589 B < 4 KiB`），保留 `body_state` 非破坏 Thin Facade 并仅在标准 MCP `result._meta.deprecated` 注入迁移提示；PDP 与 `parity_api` 47/47 完全对齐** | **47（默认 core/minimal 10）** | **1416** |
| [**v1.5.1**](v1.5.1.md) | **2026-12-29** | **main 分支数字员工全栈审计加固补丁版（Bench v4.1 · 0 新外部 Cargo 依赖）：Batch 1 修复 `hooks bridge` 外发凭据拦截、`body_fact_write` 4 字段补齐（wire `<= 4,035 B`）、`daemon` 全量 JSONL 日志、共享中文注入规则与 `body receipt --verify*` 退出码；Batch 2 收敛 `fact` 自动化路由、CaMeL 持久化敏感路径扩面、`AGENT_BODY_HOME` 回退、`full` 档位 `body_state` `defer_loading:true`、矛盾检测反误报护栏、离线拼写容错、`pg_tx` SQLite 降级对齐与 `links audit` 0 边诚实状态；Batch 3 升级 `evolution_manifest.py` 漂移守卫并清零全仓文档/脚本漂移** | **47（默认 core/minimal 10）** | **1536** |

## 版本编号规则

- **Major (X.0.0)**: 架构级变更，接口不兼容
- **Minor (0.X.0)**: 新功能模块，向后兼容
- **Patch (0.0.X)**: Bug 修复、性能优化、文档改进

## 如何添加新版本

1. 在本目录创建 `vX.Y.Z.md`
2. 更新本 `README.md` 表格
3. 在 Git 打 tag: `git tag -a vX.Y.Z -m "Release vX.Y.Z"`
4. 更新 `Cargo.toml` 中的 `version`
