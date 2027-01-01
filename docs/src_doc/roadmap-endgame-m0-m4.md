# Agent Body 终局路线图（M0–M4）

> 状态：**当前基线 `v1.6.0`（`1423339`）→ 推进 Wave 6（RFC 37：[热路径神经化、零 Token 实证闭环与全模块演进](../design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md)）。历史已发布 [`v1.4.0`](../releases/v1.4.0.md)（基准 `Bench v4.1` · `34` 组 CLI · 全工作区 `29` 套件 / `1114` 项测试全绿：`1108 passed / 0 failed / 6 ignored`）；在 `v1.3.0` M0–M4 五阶段闭环基础上，已完成 RFC 24 脑体神经总线 B1/B2/B3、Wave 3 反纸上谈兵、RFC 27 基因包、Wave 5/RFC 32 等基线演进。宿主 `v1.6.0` 实证记分卡：`proven=6 | neutral=0 | vaporware=0 | harmful=4 | insufficient_data=5 | uninstrumented=9 | slow_drift_alerts=2`。**
> 立项日期：2026-12-01（Asia/Shanghai）· 最近校准：2026-12-31（`v1.6.0 -> Wave 6 (RFC 37)` 规格与全模块路线图同步）
> 对应 ISSUE：#65
> 承接：[第 11 轮复盘](../retrospective/2026-12-12-agent-body-r11-release-parity-asset-forgetting-and-claim-review.md) · [第 10 轮复盘](../retrospective/2026-12-11-agent-body-r10-canary-audit-and-freeze-discipline-review.md) · [第 9 轮复盘](../retrospective/2026-12-10-agent-body-r9-freeze-breach-hypergraph-rebound-and-shell-guard-review.md) · [第 8 轮复盘](../retrospective/2026-12-09-agent-body-r8-post-subtraction-rebound-and-canary-onboarding-review.md) · [第 7 轮复盘](../retrospective/2026-12-08-agent-body-r7-post-ga-half-wired-m1-and-market-reality-review.md) · [第 6 轮复盘](../retrospective/2026-12-06-agent-body-r6-r50-ci-recovery-and-pre-release-discipline-review.md) · [第 5 轮复盘](../retrospective/2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md) · [第 4 轮复盘](../retrospective/2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) · [第 3 轮复盘](../retrospective/2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) · [第 2 轮复盘](../retrospective/2026-12-02-agent-body-r2-canary-and-gap-review.md) · [首轮终局复盘](../retrospective/2026-12-01-agent-body-endgame-review.md)
> 定位：Host Control Plane / Agent 本体

## 一、目标与边界

北极星：**质量不下降的前提下，每个可信完成任务的 Token、磁盘、纠错、返工与安全风险全成本持续下降。**

当前主要矛盾不是功能不足，而是工程复杂度、安全正确性和发布可信度跑在产品验证度前面。本路线图停止按器官和 Phase 数量扩面，先交付可复现、可验证、可回滚的 core10 canary，再补信任与记忆，最后生态和多 Agent。

明确不做：

- 不新增 MCP 工具、CLI 顶层命令、Web 工作台；
- 不重写旗舰运行时，不一次性拆完现有 StorageProvider SPI；
- 不自建编排器、IAM、沙箱、通用向量数据库或 SIEM；
- 不把 fast-weight、性能诊断、Eagle、Mesh 全部塞进核心路径；
- 不机械同步所有历史 HTML 和 roadmap；
- 四平台发布链路未稳前，不扩 Windows 和新发行版。

## 二、战略决策

1. **kernel 是未来核心运行时**，旗舰通过 ports/adapters 渐进迁移，不大爆炸重写。
2. **M0 先冻结 core10 与发布底座**；`v1.2.0-rc1` 只定位 canary，M1 P0 未闭环前不宣称“可信生产”。
3. **Phase100.4 拆分**：协议版本、最小兼容矩阵和治理前移 M0/M1；一致性 kit、仓库外插件和完整生态留 M3。
4. **复用既有 ISSUE 台账**：#43（core/profile/A-B）、#47/#48（CI/release）、#52（微内核）、#55（事务记忆）、#57（Token 守卫）、#63（信任收敛）、#64（规范事件/SPI）。残余问题挂 follow-up，不重复立项。
5. **HTML 只做独立维护**：时间盒修复门禁/术语漂移并跑 `verify-decks`，不做视觉改版；核心 PR 不混入 HTML 改动，但发布前 full gate 必须绿。

## 三、阶段依赖

```text
M0 核心冻结与可信 canary
  -> M1 信任、身份、审计与 kernel 垂直切片
  -> M2 记忆可信与上下文代谢
  -> M3 外部生态契约
  -> M4 多 Agent 控制面
```

可并行：HTML 维护、真实任务招募、M1 威胁建模/ADR、M3 适配器原型。发布必须等 M0 全绿；M4 必须等 M1 锁/审计与 M3 协议冻结。

> **阶段门控铁律（第 2 轮复盘强制加锁）**：上一阶段的全部硬退出门真实通过前，冻结下一阶段非紧急功能开发；严禁只建原型/opt-in feature 即在路线图勾选 `[x]`；严禁在单个提交内混写跨里程碑新特性；本地合入前必须运行与 CI 同口径的 `clippy` 与 `cargo-audit`。

| 阶段 | 时间 | 核心交付 | 退出指标 |
|---|---|---|---|
| M0 | 0–8 周 | core10 默认、零假绿 CI、可复现构建、非 root 安装、签名发布链、20 任务基线、rc1 canary | full gate 绿；0 静默 skip；四平台 smoke；安装 <5 分钟；回滚 <5 分钟 |
| M1 | 2–4 月 | 中央 PDP、Capability Scope、AgentId 全链路、L2/L3 FailClosed、审计 outbox、事件 schema v1、Web/RLS/锁修复、kernel 首个垂直切片 | 100% L2/L3 可审计；审计失败可重试/告警；0 假授权；外部审计无高危 |
| M2 | 4–8 月 | MemoryRecord v2、写入/召回屏障、隔离/遗忘、Token Budget、渐进披露、JIT Recall、保留归档 | Token 中位降 ≥30%；关键召回 ≥95%；成功率不降；30 天磁盘增长有界 |
| M3 | 8–12 月 | 完整 Phase100.4：语言无关协议、兼容矩阵、一致性 kit、签名能力包、参考适配器 | ≥1 仓库外插件通过；3 个参考集成；SDK 迁移指南 |
| M4 | 12–24 月 | 配额调度、联邦身份、Mesh 密钥轮换/撤销、跨机租约、租户隔离 | 100 并发 Agent；0 端口/目录冲突；P95 锁 <10ms；审计完整重放 |

## 四、M0：8 周执行计划

### W1–W2：冻结范围与真相基线

- [x] 建立本路线图，更新 `EVOLUTION_GUIDE.md` Tier-0 指针、`ISSUE.md #65`、`docs/src_doc/progress.md`。
- [x] 新增 kernel 战略 ADR，明确“未来核心、渐进迁移”，首个垂直切片候选为审计或协作锁。
- [x] 修复 `presentation/*gemini*.html` 的门禁/术语漂移，仅做文案一致性维护；执行 `make quality-gate && make verify-decks`。
- [x] 默认 MCP profile 从 `full` 改为 `core`，冻结现有 10 工具清单。
- [x] 在 `tools/call` 分发前增加 core allowlist 和越权负测，不能只过滤 `tools/list`。

core10 清单：`body_brief`、`body_fact_query`、`body_asset_search`、`body_placement_suggest`、`body_port_check`、`body_links_impact`、`body_memory_search`、`body_memory_add`、`body_hook_pre`、`body_state`。

验收：Tier-0 指针唯一；full gate 绿；默认 10 工具且 Schema <12KB；full 43 工具显式回退不破。

### W3–W4：P0 止血与 CI 零假绿

- [x] MCP 高风险能力默认拒绝：未授权文件外发、force 解锁、配置修改；完整 PDP 留 M1。
- [x] Web 写操作默认 token、拒绝不可信 Origin、JSON 校验 `Content-Type`、`/links/repair` 改为 POST。
- [x] 协作锁修复 shared→exclusive 失败不得返回 `Granted`；release 改条件删除；祖先/后代冲突进入同一事务。
- [x] 统一 PG helper，所有 live 测试识别 `AGENT_BODY_REQUIRE_PG`；CI 强制 PG，Relate 在配置 `RELATE_LIB` 时强制，缺依赖直接失败。
- [x] benchmark 改用 release 模式；SLA 失败在 CLI/MCP/Web 均非零/错误退出；CI 保存性能制品。
- [x] **[R2 阻断 P0]** 修复 `Cargo.lock` RustSec 漏洞告警与 `ubuntu-24.04-arm` CI quality-gate 失败（对齐本地 `clippy` 与 `cargo-audit`），使 GitHub Actions 四平台 `release-artifacts` 真正变绿；明确 `Relate live integration` 在公有 CI 中的实验级可选策略。（已实证：Run `47014694363` @ `d15504e` 实现 10/10 活跃 Job 全绿与 4 平台 `release-artifacts` 产出，RustSec 0 漏洞，本机已补齐 `/root/.cargo/bin/cargo-clippy`）
- [x] **[R5 阻断 P0]** 根治 `main` 远端 CI 连续回退并恢复 macOS 本机完整编译门禁（已实证：`f29c22f` 通过 [`run_with_listener`](../../src/web/server.rs#L189) 消除 Web 测试 bind-drop 与固定 sleep 竞态并校准 PG18 预热 SLA，`.github/workflows/ci.yml:22` 保持 `fail-fast: false`；`a5a67d5` 在 [`Makefile:12-26`](../../Makefile#L12-L26) 自动探测 macOS SDK C++ 路径并修好 `retro_snapshot.py` SSL 回退；GitHub Actions Runs `47443396920` & `47516416513` 连续两次 `11/11` 全绿并产齐 4 平台制品，本机 macOS `make quality-gate` 含 `clippy 0.1.100` 2 分 33 秒全过；HEAD Run `47582897849` 截至 `2026-12-06T07:43 CST` 7/7 测试与门禁均已 `success`，4 平台打包进行中）。

验收：P0 负测全绿；`AGENT_BODY_REQUIRE_PG=1 AGENT_BODY_REQUIRE_RELATE=1 RUST_TEST_THREADS=1 cargo test --workspace --locked` 无 skip；release benchmark 的 SLA 失败能让 CI 红。

### W5–W6：可复现构建与可信发布链

- [x] 增加 `rust-version = 1.89`（从 `1.82` 升级以消除 `rusqlite`/`libsqlite3-sys` 安全漏洞），CI/开发命令统一 `--locked`；`build.rs` 改用 `SOURCE_DATE_EPOCH`/提交时间。
- [x] systemd 改用户级非 root，补 `NoNewPrivileges`、`ProtectSystem` 等最小权限加固；安装手册同步。
- [x] release 增加同 SHA CI 成功校验与 `release` environment；只晋升已测试 artifact，不重新构建。
- [x] release 工作流生成 SBOM、keyless 签名、SLSA provenance、SHA-256，并包含四平台解包冒烟（含 macOS Intel）。
- [x] 新增 `make verify-release`，统一校验资产包、SBOM、签名文件与 smoke 结果。
- [x] **[R3 阻断 P0]** 修复 CI SBOM 生成与验签错配（[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) `Stage Cargo manifests for SBOM` 改扫独立 manifest 目录并输出 `cyclonedx-json` 完整依赖树，[`scripts/verify_release.py`](../../scripts/verify_release.py) 强制校验非空 components/packages），并将 [`Cargo.toml`](../../Cargo.toml#L3) / `schema.sql` / `index.html` / `INSTALL.md` 版本对齐至 `1.2.0-rc1`（`5d6e1aa` + GitHub Actions Run `47031916338` `10/10` 活跃 Job 全绿、5 份干净制品、0 空壳 SBOM、四平台 `--unsigned` 验签通过）。
- [x] 在 GitHub CI/Release 实跑 4/4 平台签名与 provenance 校验（已实证：`main@5de0e95` CI Run `47587193078` `11/11` 活跃 Job 全绿 → tag `v1.2.0-rc1` 触发 Release Run `47590366631` 于 `2026-12-06T00:57:02Z` 全绿，Cosign keyless 验签、SLSA build provenance 校验与 40 份资产发布全部通过；本机拉取公开 Release 全量 40 资产执行 `make verify-release` 4/4 通过，并在隔离环境中完成 `agent-body-macos-x86_64.tar.gz` 解包 `--version`/`body manifest`/`preflight` 冒烟，exit 0）。
- [x] 最终代码冻结后执行两次 clean release build 并比对 SHA-256。 *(2026-12-07 实证：`SOURCE_DATE_EPOCH=1796617294` 2× clean build + `package_release.py` 校验 `agent-body` 二进制 `3523c2a74788d6f277185b204c91dbbb4e8d4f6a91d558a71a0fd83d4ea21cbb` 与 `.tar.gz` `9c750f334700599e92d7fe6d8700e2e678ab65621ea586b2339746a072e6fdb7` `PARITY=IDENTICAL`)*

验收：两次 clean build 哈希一致；失败 CI 不能发版；校验签名和 provenance 通过；4/4 平台 smoke；安装 <5 分钟。

### W7–W8：真实任务基线与 rc1 Go/No-Go

- [x] 新增 `tests/real_tasks/` 与 `scripts/real_task_eval.py`，固定 20 个任务与 2 模型 × 2 客户端 × 3 次复跑矩阵门禁（第 2 轮审计发现 17/20 题为仓库自指题且缺配对臂）。
- [x] **[R2 新增]** 重构 `tests/real_tasks/tasks.json`（自检题已降至 3/20，新增 17 题外部独立工程/DBA/研究任务），并在 `scripts/real_task_eval.py` 内置 `arm=control|treatment` 配对对比（`tests/real_tasks/test_tooling.py` 6/6 通过）。
- [~] 记录成功率、Token、延迟、磁盘、人工纠错、返工、回滚；预注册非劣界值，样本不足只报基线。（**[R6-1 实测落地 Tier-1]** `835342e` 已将 `test_tooling.py` 扩至 `12/12`；R6-1 已对 `code-02`、`db-02`、`ops-02`、`research-02`、`security-02` 完成 `1 模型 × 1 客户端 × 1 轮次` 共 10 次真实无头配对运行并持久化至 `~/.agent-body/eval/real_tasks`：`control` 与 `treatment` 成功率均为 `100%`（5/5），但 `treatment` 中位总 Token 反增 `+7.67%`（`33,134 → 35,675`，主要源于 1-turn 冷启动 `input_tokens` `+2.8k~+4.5k` 固定开销，4/5 题 `output_tokens` 下降），触发**止损红线 #3**，暂缓扩张 M2/M3 并待 R6-2 优化 Schema/渐进披露后再扩跑 `20×2×2×3` 全矩阵）。
- [x] 发布 `v1.2.0-rc1` canary，完成安装、升级、回滚演练（同步补齐 `CONTRIBUTING.md`/`SECURITY.md`/`CODE_OF_CONDUCT.md` 社区治理最低基线与 `release` Environment 保护）；[发布说明草案](../releases/v1.2.0-rc1.md)与社区三文件已正式上线，[`v1.2.0-rc1`](https://github.com/digoal/agent-body/releases/tag/v1.2.0-rc1) Prerelease 已由 Release Run `47590366631` 发布（40 资产），本机 `make verify-release` 4/4 与 `macos-x86_64` 解包冒烟均通过，非 root 沙箱安装/升级/回滚总耗时 **`4.788s`**（`<5m` 达标）；注 GitHub 仓库 Web UI 侧 `release` environment required reviewers 与 `v*` tag 保护待仓库主手工确认。
- [x] Go/No-Go：full gate、CI 4/4 全绿、签名验签通过、20 外部任务真实配对基线、回滚 <5 分钟全部满足才晋升；否则延期并触发止损冻结。 *(2026-12-07 已完成 `v1.2.0` GA 发布与本机验签：`quality-gate` / `832` 单测 / 2× 构建一致性 / `2.91s` 回滚 / Bench v4.1 / `CI Run 47777795390` 4/4 制品 / `Release Run 47777820598` Cosign + SLSA 验签 / 本机 `make verify-release` 4/4 全绿；真实任务如实披露 Track 3 `n=48` `cache_inclusive -47.28%` 过线、`pooled uncached -19.29%`，Track 1 10 题因单模型配额限制在单模型完测 `n=20`、`uncached +1.11%`)*

## 五、M1–M4 工作包

### M1：信任与身份契约（R7 实证重校准：R6 虽已落大量基础设施与负测，但 `retro_snapshot.py v3` 揭示“底座造好但旗舰/生产主路径半接通”结构债，故按真实生产态重新标定）

- [x] **中央 PDP 全量覆盖与 `approval_token` 生产闭环（`R7-2` **R7-T3** 收口）**（`R7-1` 已接通 CLI `agent-body body approve` 与 Web `POST /api/v1/policy/approve` 受控带外签发/消费端到端闭环，[`policy.rs`](../../src/body/policy.rs#L205-L245) 拒绝 `confirm` 自证；`R7-2` 已补齐 [`classify_mcp_action`](../../src/body/policy.rs#L240-L332) 对 `body_asset_register` / `body_memory_add` / `body_lock_*` / `body_mesh_query(acquire)` / `body_state` 写动作显式分级与 `L1`/`L2`/`L3` scope 覆写校验、[`envelope.rs`](../../src/body/envelope.rs#L210-L234) `L1` 注册，并将 `Dev` profile `body_state` 收紧至 10 动作）。
- [ ] **Mesh SSRF、文件根白名单与协作锁强不变量**（`R7-1` 已移除 [`coordination/mod.rs`](../../src/coordination/mod.rs) 进程内 `AtomicU64`，三端存储层落盘跨进程持久单调 `next_fencing_token()`，MCP `body_lock_release`/Web `/api/v1/locks/release` 与 MCP/Web 资产登记已接入下游校验与 `guard_resource_write_store`；`R7-2` 已将 [`mesh/security.rs`](../../src/mesh/security.rs#L100-L115) 非 `localhost` DNS 解析改为 fail-closed；`R8-1` 已补齐 CLI [`asset_links.rs`](../../src/cli_handlers/asset_links.rs#L157-L185) `AssetCommands::Register` `--fencing-token` / `--holder-agent` 与 `guard_resource_write_store` 闭环，实现 MCP+Web+CLI `write_guards=3/3`；**余项**：独立第三方安全审计留待外部安全审查）。
- [x] **旗舰 L2/L3 审计与写入主路径 FailClosed 单轨化（`R7-2` **R7-T3** 诚实裁决收口）**（`R7-1` 已在 `BackgroundScheduler::run_inspection_cycle`、CLI `agent-body audit flush-outbox` 与 Web `POST /api/v1/audit/outbox/flush` 接通 `flush_audit_outbox` 生产排空与 intent 结算；`R7-2` 已在 [adr-kernel-runtime.md](../design_doc/adr-kernel-runtime.md#r7-2-诚实复查与单轨裁决2026-12-08) 完成单轨裁决：旗舰主路径直接运行在旗舰 PDP、`AuditOutbox` 与持久 `fencing_token` 之上不走假桥接，旗舰向微内核 SPI 收敛推迟至 M3）。
- [x] `ActionEnvelope` / `KernelEventRecord` additive 增加 `schema_version=1`，四套事件表老行回填，程序化写入/存储读取/JSON 反序列化拒绝未知版本。
- [x] 传播 `AllowWithRls` 谓词；无法约束的 Exec/Write 默认拒绝，纯目录/parity 元数据端点保持可读。
- [x] **冻结并收敛 `StorageProvider` SPI + 架构减法（R6-2 阶段收口，R7-2 重启物理删除）**：R6-2 Slice 1 已默认将 `body_state` 的 `core` profile 压至 `6` 动作（`full` 仍保留 `23` 动作 / `41` 参数）、Slice 4 删除 `contrib/gov_placement/`（`-625` 行）、剥离 [`capabilities.rs`](../../src/storage/capabilities.rs) 窄能力 SPI 并以 `--include-decks` 解耦 HTML 门禁；**R11 复核**：`src/audit/eagle/` 已于 `b01af04` 物理删除；截至 `7f34b01` 四棵 Rust 树 `331` 文件 / `157,955` 行，9 个企业 `contrib` crate（`6,377L`）与 3 套发行版（`2,386L`）已移出默认 workspace，但其中 9 个 contrib crate 尚不能单独构建（转 `R11-T1`②）。

### M2：记忆可信与上下文代谢（重点收窄验证边界：承认价值锁定在“跨轮重复上下文”，而非通用单次冷任务）

- [x] MemoryRecord v2 additive 增加 `provenance/confidence/trust_level/expires_at/last_verified_at/contradiction_refs`；老记录默认 unknown/low trust；三端 Schema/迁移与契约测试已落地。
- [x] **写入可信分级与自动化矛盾隔离闭环 + `hybrid`/三端收口**（R4-A/R5-0/R6-2/R6-3 已落地三端 `touch_memories_accessed`、`hybrid.rs` Top-K 触达、`MemoryGovernanceStore` 下推与 `contradiction.rs` 规则驱动写时/巡检隔离；`memory_prod_nonempty_contradiction_writers = 5` 非测试路径已生效）。
- [x] 隔离区管理与过期遗忘手工/巡检接口：`body_state(action="memory_quarantine")`、`memory_trust_update` 与 `body_memory_add(expires_at)` 到期原子归档已落地。
- [x] **`body_state` `core` profile 默认收敛至 `6` 动作（保留全量开关备检）**：[`mcp_schemas.rs`](../../src/api/mcp_schemas.rs) 默认 `core` profile 已把 `body_state` 收缩至 `6` 动作；[`body_handlers.rs`](../../src/api/mcp_tools/body_handlers.rs) 中 `audit_pending_intents` 已可直接运行，[`mcp_schemas_ops.rs`](../../src/api/mcp_schemas_ops.rs) 的 `full` profile 仍保留 `23` 动作 / `41` 参数，后续视 M1/M2 收敛决定是否彻底拆删 `full` 遗留动作。
- [x] **活体存储瘦身、向量二进制紧凑化与长期保留归档（R6 收口）**：SQLite/PG/DuckDB 三端已完成 `f32le:` BLOB 紧凑编码对齐、归档清向量与 `storage compact` CLI，`30` 天归档演练确认热库 `7,500 -> 1,750` + `5,750` `.jsonl.gz` 无损有界收敛。
- [x] **确定性抗投毒、可校验召回回执与零 LLM 睡眠准入门控（PowerContext 借智边界内落位）**：已完成 `ContinuityCapsule v2` 历史指针非授权契约声明与 `open_blockers`/`active_locks` 整段防截断保护；跨 JIT Pack / RRF 混合检索 / CLI `--receipt` / MCP 非 `core` 档 `include_receipt` / Web REST `?include_receipt=true` 打通脱敏 `RecallReceipt`（`agent-body.recall_receipt.v1`，`query_sha256` + `search_mode`/`fallback_reason` + `delivered`/`omitted`，上限 8 KiB）；`SleepTimeCompactor` 新增零 LLM 确定性准入门控（拒收审计 `sleep_compaction_admission_reject`，全拒返回 `rejected_admission`，放行打标 `evidence_count:<N>`），保持 0 新表 / 0 新 SPI / 43 MCP 工具零膨胀。
- [x] **放置规则应用 L2 治理与轻量记忆修订链（P1-b + P2）**：已完成 `body_placement_learn` (`accept=true`) 归类为 `L2_SUPERVISED` (`placement_rule_apply`) 及 `apply_candidate_checked` CAS (`expected_rule_count`) / 重复路径防撞（`PLACEMENT_RULE_CONFLICT`）；新增 `src/memory/revision.rs` 复用现有 `memories`/`links` 表落地轻量记忆修订链（`supersedes_id`、`rev:v<N>`、`supersedes`/`references` 边、`evidence_refs`、`retire_memory` 标记 `status='outdated'`、前驱 `expected_version` CAS 校验 `MEMORY_VERSION_CONFLICT` 与双向 `get_memory_history`），并在保持 0 新表 / 0 新 SPI / 43 MCP 工具 / `core` 档参数冻结不变下完成 MCP（非 `core`）、CLI、Web REST 与 WebUI 1:1:1 闭环。
- [x] **实验性双时态超图去留裁决：R10-3 已物理摘除**（关联 ISSUE `#55` / `#57` / `#65`，详见 [adr-mirix2-deterministic-memory-borrowing.md](../design_doc/adr-mirix2-deterministic-memory-borrowing.md) 与 [hypergraph-option-b-bench.md](../eval/hypergraph-option-b-bench.md)）：`bdbc297` 合入的实验性双时态超图（`+4` 共享域表、`FactFrameStore` `16` 个方法、`5,975L` 代码）自测写 P95 退化至 `2.63x–2.96x`、PG18 读 P95 `38.73ms -> 144.34ms` 且 `N=2000` 精度零增益；`R9-1` 先降级为显式 opt-in，`7f34b01`（R10-3）已物理移除实现、三端 `frames.rs`、WebUI/CLI 与测试，仅保留旧库 4 张兼容表；`hypergraph_lines = 0`、`effective_spi_methods_total = 118 <= 130`。
- [ ] **Token Budget、渐进工具披露、JIT Recall 与外部真实任务 A/B（R7 诚实校准：跨轮场景达标，单次冷任务未成立）**：[`v1.2.0.md`](../releases/v1.2.0.md) GA 基线实证 Track 3（跨轮重复上下文，`repeat=3, n=48`）`cache_inclusive -47.28%` 达标、但 `uncached -19.29%` 未单口径破 `-30%`，而 Track 1（10 题 `n=20` 单模型一次完成）为 `uncached +1.11%` / `cache_inclusive +5.92%`；**R7-T5** 将收窄定位并面向外部真实开发者验证 `Track 3` 开箱收益。

### M3：生态契约

- [ ] 落地完整 Phase100.4：协议版本、兼容矩阵、一致性 kit、签名能力包、仓库外示例插件。
- [ ] 提供 3 个参考集成与 SDK 迁移指南；不做插件市场。

### M4：多 Agent 控制面

- [ ] 资源调度、配额、联邦身份、Mesh 密钥轮换/撤销、跨机租约、租户隔离。
- [ ] 以 100 并发 Agent、0 冲突、P95 锁 <10ms、审计完整重放为验收。

## 六、可执行任务规划（M0 基础已落地 + R11 当前三段推进队列）

### M0 第一批 10 个基础任务（底座已落实，历史基准存档）

| # | 任务 | 验收条件 | 复用/映射 |
|---|---|---|---|
| 1 | 建立 M0–M4 唯一活跃路线图 | Tier-0 指针唯一；Phase76–78 消歧；100.4 拆分明确 | 新 #65，承接 #64 |
| 2 | HTML 门禁漂移维护 | full gate 与 decks 全绿，无静默豁免 | #54 follow-up |
| 3 | 默认 core10 + 调用侧 allowlist | 默认 10 工具、<12KB；越权 call 被拒；full 可回退 | #43 follow-up |
| 4 | CI 零静默 skip | PG/Relate 必跑；全 target 必填；缺依赖失败 | #47/#63 follow-up |
| 5 | Release benchmark 真实性 | debug 阈值移出 CI；SLA 失败非零退出 | #47 follow-up |
| 6 | 可复现锁定构建 + 非 root 安装 | 双 build 哈希一致；用户级 systemd；安装 <5 分钟 | #47/#48 follow-up |
| 7 | CI 绑定的签名发布链 | 失败 CI 不能发版；SBOM/签名/provenance 齐全 | #48 follow-up |
| 8 | P0 止血：Web/锁/MCP 高风险 | 回环写鉴权、Origin/Content-Type、repair POST、锁无假授权 | #63 follow-up |
| 9 | 事件 schema v1 + 审计 outbox | 老事件兼容；L2/L3 审计失败可重试/告警 | #64 follow-up |
| 10 | 20 任务外部评测 harness | 固定套件、3 次复跑、全成本账本、非劣判定 | #43 follow-up |

### R11 当前三段门控执行队列（R11-1 → R11-2 → R11-3）

> 止损红线：① **冻结线**（至 `2027-01-08`，除 `R11-T2` 三项修复外 0 新表、0 新 SPI、0 新 MCP 工具、0 新顶层 CLI 命令）；② **SPI 线**（`effective_spi_methods_total <= 130`，现 `118`）；③ **`shell_guard` 线**（`<= 3,400L`，现 `3,329L`，251 条黑盒差分 0 差异）；④ **体积线**（资产索引必须可回收：同一活体副本连跑两次 `storage compact` 应收敛）；⑤ **外测线**（`2027-01-08` 时 `external_canary_issues < 3` 即收窄为个人与极小团队工作站控制面）。

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准 |
|---|---|---|---|
| **R11-T1** | **R11-1（48h · 让“文档 = 用户装到的二进制”）** | ① 修 42b/c：`README.md:202`、`docs/manual/03-cli-reference.md:522/523/685/686`、`07-troubleshooting.md:110/122`、`09-hooks-integration.md:34`、`config.example.toml:53/238/259`；② 修 44：9 个 contrib crate 各加空 `[workspace]` 并纳入 `make check-extensions`（或按 R11 决策 2 执行物理删除）；③ 打 `v1.2.7`，[`CANARY-RECRUITMENT.md:3`](../eval/CANARY-RECRUITMENT.md#L3) 改 `v1.2.7`；④ 快照 v7 门禁上线 | `working_tree_cli_ghost_commands`、`working_tree_cli_ghost_subcommands`、`doc_cli_unknown_flags`、`release_cli_ghost_commands` 均为 `[]`，`config_example_unknown_keys == []`，`excluded_crates_unbuildable == []`；`46`、`47` 号复现脚本全绿；`v1.2.7` Release CI 全绿 |
| **R11-T2** | **R11-2（至 `2026-12-26` · 四个不变量的最小修复）** | ① 40 资产注销：`scan` 差集删除（推荐）或 `missing` + 保留期回收；② 41 胶囊两阶段 claim；③ 43 hook 绝对路径 + `onFailure: "block"`。全部 0 新表 / 0 新 SPI / 0 新 MCP 工具 / 0 新顶层命令 | `42`、`43`、`45` 号复现脚本验收标准全过；`round7_probes` 中 `asset_store_deletes_asset_rows`（或 `asset_cli_has_remove_variant`）、`capsule_injection_has_workspace_claim`、`claude_hook_template_declares_on_failure`、`claude_hook_template_uses_absolute_path` 为 `true`；18–39 回归结论不变；`src/` 净增 `<= +600L` |
| **R11-T3** | **R11-3（至 `2027-01-08` · 外部破冰与 Go/Pivot）** | ① 创始人按 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 以 `v1.2.7` 口径外推；② `2026-12-22` 中点预演（外部真实安装仍为 0 即提前执行转轨准备）；③ [`canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py) 统计 | `external_canary_issues >= 3`；否则触发红线 ⑤ 转轨收缩 |

<details>
<summary>归档：R10 三段门控执行队列回执（R10-T1/T3 技术收口，R10-T2 市场项结转 R11-T3）</summary>

> R11 复核：`R10-T1` 余项（外推帖）与 `R10-T2` 的外部 Canary 统计结转 `R11-T3`；`R10-T3` 的企业扩展解耦留下 9 个不可构建 crate，转 `R11-T1`②。

> 止损红线：① **绝对冻结线**（`2027-01-08` 前除外部 Canary P0/P1 修复与审计对账止血外，0 新表、0 新 SPI、`shell_guard` 0 新增静态解析行）；② **SPI 回调线**（`R10-3` 必须把 `effective_spi_methods_total` 从 `134` 压回 `<= 130`）；③ **本机狗粮同步线**（每次 GA 发版后 24 小时内同步升级宿主机 `agent-body` 二进制并核查 `body.db`）；④ **`2027-01-08` 外测止损转轨**（到期 `external_canary_issues < 3` 即正式收窄为个人与极小团队工作站轻量控制面）。

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准 |
|---|---|---|---|
| **R10-T1（技术收口 ✅，待创始人外推发帖）** | **R10-1（48h · 口径对齐与硬冻结）** | ① 已刷新 [`v1.2.5.md`](../releases/v1.2.5.md)、[`v1.2.6.md`](../releases/v1.2.6.md)、[`README.md`](../releases/README.md)（标注 `v1.2.5` 为 `206e5e5` 内部过渡标签）、[`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 与 [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md)；② 已执行宿主机 `agent-body storage compact`（`254.96 MiB -> 251.92 MiB`）并升级 `/root/.local/bin/agent-body` 至 `v1.2.6`；③ 余项：创始人对外发出 `v1.2.6` 外推帖 | `release_note_staleness_warnings == []`、`outreach_version_staleness_warnings == []`、本机 `version_mismatch == False`、`audit_kernel_parity_delta == 0`、`v1.2.6` 外推帖发出 |
| **R10-T2（工程能力 ✅，待外部 Canary >= 3）** | **R10-2（至 `2027-01-08` · 外部破冰与零 SPI 透明化）** | ① 已实现只读零 SPI 记忆摘要投影 [`src/memory/digest.rs`](../../src/memory/digest.rs)（`agent-body memory digest`，0 新表 / 0 新 SPI / 0 新 MCP）并同步 [`CANARY-30D.md`](../eval/CANARY-30D.md) 与 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md)；② 待创始人外推招募并统计 `>= 3` 位独立外部 Canary 真实反馈（到期未达标按红线 ④ 转轨收缩） | `canary_feedback_tally.py` 统计到 `>= 3` 位独立外部 Canary 完成 `>= 5` 天真实使用与反馈；否则到期触发红线 ④ 转轨收缩 |
| **R10-T3 ✅** | **R10-3（架构瘦身、超图摘除与企业扩展解耦 · 方案 A）** | ① 物理移除实验性双时态超图实现（`frame_evolution/`、`frames_facade.rs`、三端 `frames.rs`、`FactFrameStore` 16 个 SPI 方法、WebUI/CLI/示例与测试，保留旧库 4 张超图兼容表）；② 保留 `distributions/*`（3 套发行版）及 9 个企业 `contrib/*` 资产，通过根 `Cargo.toml` `exclude` 与各发行版 `[workspace]` 从默认编译与主 CI 解耦（主 CI 收敛为单旗舰二进制 `agent-body`，并提供 `make check-extensions` 按需编译验证）；③ 等价重构 `src/hooks/shell_guard*.rs` 至 `3,329L`（原 `3,423L`） | 已实证兑现：`hypergraph = 0L`、Rust 4 树 `163,005L -> 157,955L`（`-5,050L`，其中解耦的 `9 contrib + 3 distributions` 共 `8,763L` 不纳入默认 workspace 与主 CI，活跃主干+微内核 `149,192L`）、`effective_spi_methods_total = 118 <= 130`、`shell_guard_lines = 3,329L < 3,400L`、`Stop-loss breaches = 0` |

<details>
<summary>归档：R9 三段门控执行队列回执（R9-T1 ✅，R9-T2/T3/T4 结转 R10）</summary>

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准 |
|---|---|---|---|
| **R9-T1 ✅** | **R9-1（72h · 热路径止血与 CI 复绿）** | ① 在 [`memory/mod.rs`](../../src/memory/mod.rs#L290-L299) 与 [`memory/hybrid.rs`](../../src/memory/hybrid.rs#L231-L238) 为双时态超图写入投影与查询召回增加显式 opt-in 门控（默认关闭），并修订 [`adr-mirix2-deterministic-memory-borrowing.md`](../design_doc/adr-mirix2-deterministic-memory-borrowing.md) 状态与止损门禁消除脑裂；② 修复 `macos-latest` 软链测试差异与 SQLite WAL 快路径规范审计回填问题（`6f24671`）使四平台 CI 复绿；③ 完成公开 `v1.2.4` 发版与第 3 轮 Issue 18–21 全量闭环 | 已实证兑现：`f89acba` + `6f24671` 后 [`CI Run 48721417550`](https://github.com/digoal/agent-body/actions/runs/48721417550) `11/11` 活跃 Job 全绿（含 `macos-latest`）、[`Release Run 48726236204`](https://github.com/digoal/agent-body/actions/runs/48726236204) 全绿、`adr_contradictions == []`、`v1.2.4` 公开包 SHA-256 隔离验货通过 |
| **R9-T2** | **R9-2（至 `2027-01-08` · 真实外部冷启动破冰 → 结转 `R10-T2`）** | 结转 `R8-T3`，停止向默认热路径塞入未验证学术模型，利用 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 与 `v1.2.3`/`v1.2.4` 定向招募 3~5 位独立外部开发者完成 5 分钟 `agent-body init --profile core` 冷启动与 7 天真实任务留存测试，用 [`canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py) 收口原始反馈与开源指标 | `Qualified External Testers >= 3`、至少 `3` 份非预设场景真实反馈或外部 Issue 落档；`2027-01-08` 未达标即触发红线 ④ 战略收窄 |
| **R9-T3** | **R9-2/R9-3（2 周 · `shell_guard` 边界收敛与记忆唤醒激活 → 结转 `R10-T2/T3`）** | ① 将 `shell_guard` 收敛为声明式命令规则表并明确“结构化 Hook 防误伤 + OS/沙箱最小权限兜底”产品边界，严防继续向正则解析黑洞膨胀；② 在不新增表/不新增 SPI 前提下验证既有 `memories` 主动衰减、反腐败淘汰与跨会话命中激活（排查本机 `active sum_access=35` 复用偏低原因），并沉淀可公开复现的 Track 3 对比基线 | `shell_guard_lines <= 3,500L`（净缩减并结构化）、本机/对照评测 `active` 记忆命中率提升与负样本（`contradictions`）拦截可测量 |
| **R9-T4** | **R9-3（30~60 天 · 冻结三树与超图去留裁决 → 结转 `R10-T3`）** | 结转 `R8-T4`，对不走默认热路径的 `kernel/`（`11,207L`）、`contrib/`（`13,393L`）、`distributions/`（`2,386L`）及实验性超图 `frame_evolution` + 三端 `frames.rs`（`5,975L`）共计 `32,961L` 出具单向去留 ADR（独立可选 crate / 移除热路径 / 物理归档或删除） | 至少裁决并落地 `2` 棵冻结树及超图去留结论，净减 `>= 8,000L` 非默认热路径代码债务且 `effective_spi_methods_total` 回落 |

</details>

<details>
<summary>归档：R8 三段门控执行队列回执（R8-T1/T2 ✅，R8-T3/T4 结转 R9）</summary>

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准 |
|---|---|---|---|
| **R8-T1 ✅** | **R8-1（72h · P0 入门修补与三端锁对齐）** | ① 在 [`cli_args.rs`](../../src/cli_args.rs) / [`ops.rs`](../../src/cli_handlers/ops.rs#L665-L765) 落地薄封装 `agent-body init`（支持 `--profile`/`--client`/`--out-dir`/`--dry-run`/`--json`，零新表/零新 SPI）消除 [`CANARY-30D.md`](../eval/CANARY-30D.md#L39) 与 [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md#L37) 幽灵命令；② 为 [`asset_links.rs`](../../src/cli_handlers/asset_links.rs#L157-L185) `AssetCommands::Register` 接入 `guard_resource_write_store` 并新增 E2E 负测；③ 清理 [`v1.2.1.md`](../releases/v1.2.1.md) / [`v1.2.2.md`](../releases/v1.2.2.md) 过时 `待执行` 条目 | `onboarding_cli_ghost_commands == 0`、`fencing_token_cli_asset_register_guarded == true`（`write_guards=3`）、`release_note_staleness_warnings == 0`、隔离黑盒 `agent-body init --profile core` 冷启动实跑通过 |
| **R8-T2 ✅** | **R8-1（1 周 · Core 体验边界校准）** | 在 [`mcp_schemas.rs`](../../src/api/mcp_schemas.rs#L105-L195) 向 `core` 档放行 `body_brief.include_receipt`、`body_memory_search.include_receipt`、`body_memory_add.supersedes_id` 与 `body_memory_add.expected_version`（同时剔除静态 `"default"` 保持整套 Schema `3,299 B < 3,500 B`），并在 `README.md` / `INSTALL.md` / [`CANARY-30D.md`](../eval/CANARY-30D.md) / [`CANARY-RECRUITMENT.md`](../eval/CANARY-RECRUITMENT.md) 显式界定 `body_state` 修订历史动作归属 `--profile dev` | `core` Schema 实测 `3,299 B < 3,500 B`，`core_hides_recent_m2_params` 仅保留 `body_state.*` 并与文档边界完全一致 |
| **R8-T3** | **R8-2（至 `2027-01-08` · 真实外部冷启动 → 已结转 `R9-T2`）** | 暂停内部脚本堆砌，定向邀约 3~5 位独立外部开发者完成 5 分钟真机接入与 7 天留存实测，使用 [`canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py) 汇总原始踩坑与公开评价 | 至少 `3` 个独立外部用户 Issue/反馈落档并给出非预设场景评价；若 `< 3` 则触发转轨收缩 |
| **R8-T4** | **R8-3（30~60 天 · 冻结三树落日裁决 → 已结转 `R9-T4`）** | 针对不走默认热路径的 `kernel/`（`11,207L`）、`contrib/`（`13,393L`）、`distributions/`（`2,386L`）共计 `26,986L` 下达单向去留 ADR（吸纳进核心 / 剥离拆仓 / 物理清除） | 至少裁决并闭环 `2` 棵冻结树，净减 `>= 8,000L` 非默认热路径债务代码 |

</details>

<details>
<summary>归档：R7 三段门控执行队列回执（R7-T1..R7-T4 已兑现，R7-T5 转入 R8-T1 / R8-T3）</summary>

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准（R7 口径 · R8 复核附注） |
|---|---|---|---|
| **R7-T1 ✅** | **R7-1（48h 止血 · P0）** | 升级 `Cargo.lock` 中 `serde_json` 至 `1.0.157` 修复 `RUSTSEC-2026-0650` 并补 `P0-2..P0-4` 生产接线 | 已发布 `v1.2.1`（`2f78c60`），RustSec CI 绿灯 |
| **R7-T2 ✅** | **R7-1（48h 止血 · P0）** | 修正 `v1.2.0.md` 已知限制 4 措辞与路线图回执对齐 | R8 补充查实 `v1.2.1.md`/`v1.2.2.md` 遗留过时 `待执行`，已交 `R8-T1` 清理 |
| **R7-T3 ✅** | **R7-2（2 周 · M1 真闭环）** | [`adr-kernel-runtime.md`](../design_doc/adr-kernel-runtime.md) 单轨裁决 + [`policy.rs`](../../src/body/policy.rs)/[`envelope.rs`](../../src/body/envelope.rs) + [`mesh/security.rs`](../../src/mesh/security.rs) fail-closed DNS + `Dev` Profile 收窄 | `855c896` 合入且全测通过；CLI `asset register` 写守卫漏网另转 `R8-T1` |
| **R7-T4 ✅** | **R7-2（2 周 · 物理减法）** | 物理删除 `src/audit/eagle/`、Eagle CLI、A/B 死脚手架与 7 套测试 | `b01af04` 删除 `18,262L`（`eagle_rs_loc=0`），但随后 `f88da75`+`f1ef9a6` 反弹 `+2,804L` |
| **R7-T5 ↪️（转 R8）** | **R7-3（30 天 · 市场外测）** | 发布 `docs/eval/`（`b7ed46d`）与招募套（`4470d76`）并统计外部反馈 | 因 `CANARY-30D.md:39` 含失效 `agent-body init` 且外部仍为 `0`，转 `R8-T1` + `R8-T3` |

</details>

<details>
<summary>归档：R6 三段门控执行队列回执（T1–T7 已于 `v1.2.0` 发版节点结算，其中 T5 部分主路径在 R7 复验重开）</summary>

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准（R6 原口径 · R7 附注修正） |
|---|---|---|---|
| **T1** ✅ | R6-1 | 根目录补齐 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md` | `[x]` 三文件就位并登记 `README.md`；`quality-gate` 与 `verify-tooling` 通过 |
| **T2** ✅ | R6-1 | `v1.2.0-rc1` tag 跑通 `release.yml` 与安装/回滚 | `[x]` `v1.2.0-rc1` 40 份签名资产与本机 `make verify-release` 通过 |
| **T3** ✅（止损#3） | R6-1 | Tier-1 首批 5 题（`code-02`、`db-02`、`ops-02`、`research-02`、`security-02`）最小沙箱 A/B | `[x]` `5/5` 通过，`treatment` 中位总 Token `+7.67%` 触发止损 #3 |
| **T4** ✅ | R6-2 | 架构减法：`body_state` core=6、删 `contrib/gov_placement/`（`-625L`）、冻结 ADR、SPI `82→64` | `[x]` 当期全仓 Rust 净减 `534` 行（注：R7 时点含后合入代码回弹至 `153,426` 行） |
| **T5** ⚠️（R7 复验重开） | R6-2 | 废 `confirm`、L2/L3 审计与 `KernelRuntimeBridge`、`fencing_token`、`SSRF/symlink` | `[ ]` 底座/负测已落，但 R7 `retro_snapshot` 查实 `approval_token_prod_callers=0`、`audit_outbox_prod_flush_callers=0`、`fencing_token_downstream_enforcers=0`，已转 **R7-T3** 真接通 |
| **T6** ✅ | R6-2 | `hybrid.rs` Top-K 批量触达 + PG/DuckDB 对齐 + [adr-eagle-adjudication.md](../design_doc/adr-eagle-adjudication.md) | `[x]` Slice 3 落地并冻结 `eagle/`；物理删除（`-10,423L`）转 **R7-T4** 执行 |
| **T7** ✅ | R6-3 | `MemoryGovernanceStore` 下推 + `contradiction_refs` 自动隔离 + `real_task_eval` 双指标门禁 | `[x]` `test_tooling.py` `17/17 OK`；`Track 3` `cache_inclusive -47.28%` / `uncached -19.29%`、`Track 1` `uncached +1.11%` |

</details>

## 七、30 / 60 / 90 天（`2026-12-12` R11 校准）

- **30 天（至 `2027-01-08` · 可验证性收口与外测破冰期）**：48 小时内完成 `R11-T1`（文档与 Release 对齐、修被排除 crate、打 `v1.2.7`）；`2026-12-26` 前完成 `R11-T2`（资产注销、胶囊仲裁、hook 失联阻断）；其余时间全部留给 `R11-T3` 外部破冰，`2026-12-22` 做中点预演，到期未达标按红线 ⑤ 转轨为个人与极小团队工作站控制面。
- **60 天（至 `2027-02-08` · 转轨执行或 Go 后收敛期）**：若转轨，物理删除 9 个企业 `contrib` crate、冻结 `kernel/` 增量、文档改个人工作站口径；若 Go（`>= 3` 位合格 Canary），只做 Canary 反馈的 P0/P1 修复并复测 `Track 3 uncached`。
- **90 天（至 `2027-03-10` · 终局聚焦与 M2/M3 分流）**：依据前 60 天结论定轨——走公共套件线则补独立安全审计与实证评测后再评估 M3；走工作站线则永久锁定轻量 Core + MCP/Hooks + Memory 主航道。

## 八、验证与回滚

### 当前验证记录

- `make verify-tooling`：真实任务完整矩阵、Token 非劣判定、确定性打包、发布资产校验与 CI run 绑定 4 项测试通过。
- `make quality-gate`：通过（确定性门禁全绿）。
- `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1 cargo test --locked --workspace`：744 passed / 0 failed / 6 ignored（5 项 release benchmark 与 1 项 doctest）。
- `make verify-decks`：16/16 HTML 通过，0 渲染错误、0 溢出、0 SVG 重叠、快捷键全通过。
- `make verify-webui`：14 大工作台与老库迁移 E2E 通过，0 Console Error / 0 JS Error / 0 HTTP 4xx-5xx；协作锁 UI 改为持有者匹配释放，与 PDP 默认拒绝 force 保持一致。
- core10 定向测试、MCP 全工具 E2E、Web Dashboard E2E、协作锁集成：通过。
- `AGENT_BODY_REQUIRE_PG=1`：`pg_tx_memory_integration`、PG 窄能力契约、`canonical_projection_integration`、`fast_weight_m3_integration`、`sleep_compaction_integration`、`coordination_integration` 全部通过。
- `cargo test --release --test benchmarks -- --ignored`：通过。
- `agent-body bench run --suite full`：`sla_passed=true`、`quality_non_degraded=true`。
- 审计链追加热路径：从“每次完整解析两遍 JSONL”改为“单次扫描、仅解析重复命中与链头”，W4 `pre_hook` 从约 575ms 降至约 151ms，完整 Benchmark 恢复全绿。
- 确定性打包：`scripts/package_release.py` 固定 tar 元数据与 gzip mtime；相同二进制内容、不同文件 mtime 生成相同 SHA-256。release 工作流只下载并晋升 CI 四平台制品，不重新构建。
- 非 root 安装：Makefile 默认安装到 `~/.local/bin/agent-body`，systemd/LaunchAgent 与当前安装文档均使用用户级路径。
- 真实任务评测脚本：20 任务清单与 2 模型 × 2 客户端 × 3 轮次完整矩阵门禁通过；缺样、重复轮次或非法指标返回非零；Token 中位降 ≥30% 与成功率非劣判定通过合成账本验证，真实模型/客户端记录尚未采集。
- M1 事件契约：`schema_version=1` 默认/拒绝未知版本、四套事件表老行回填、SQLite/PG/DuckDB 契约与规范投影回归通过。
- M1 RLS：读路径携带谓词，Exec/Write 与无法应用 RLS 的内核 HTTP 端点默认拒绝。
- M1 审计：L2 intent 失败阻断执行、completion 采用 write-ahead outbox 与 audit-pending 语义、空证据哈希补算、pending intent 恢复查询通过；watchdog 直接按事件 ID 重放、崩溃后清理无重复事件，SQLite/Memory 追加幂等与冲突拒绝通过，kernel 16 项单测与 10 项集成测试通过。
- M1 PDP：`[policy]` Capability Scope、自治上限与 L2 `confirm` 语义接入 MCP/CLI/HTTP，高风险动作默认 fail-closed；HTTP 策略拒绝写入带 AgentId 的审计，CLI 锁释放默认 `--force=false`。
- M1 kernel 切片：`kernel-runtime` feature 审计读路径通过，默认构建保持旧实现。
- M2 记忆契约：MemoryRecord v2 三端 Schema/迁移/mapper、生产写入来源、过期/低信任/矛盾引用召回屏障与 SQLite/PG/DuckDB 契约测试通过；隔离区列表、可信度提升/矛盾解除、召回 Token 预算与旗舰库 542 项测试通过。
- M2 过期保留：`body_memory_add(expires_at)` 写入与非法时间戳拒绝、RFC3339 规范化（含小写 `t/z`）、core10 Schema <12KB、SQLite/PG/DuckDB 原子过期归档及幂等契约通过；后台巡检报告新增 `expired_memories_archived`。
- M1 事件契约补强：`event_replace_stream` 同样拒绝未知 schema version 且回滚保留原流；ActionEnvelope 与 KernelEventRecord 使用各自版本常量。
- 发布治理待办：需在 GitHub 仓库设置中为 `release` environment 配置 required reviewers，并保护 `v*` tag；代码工作流已引用该 environment，但不能替代仓库侧权限配置。
- 第 3 轮远端 CI 全绿实证（`2026-12-03T10:33:09+08:00`）：GitHub Actions Run `47014694363`（`main@d15504e`）`10/10` 活跃 Job 全绿（`RustSec`、`PostgreSQL 18`、`Release Benchmark & SLA Gate`、`ubuntu-latest`、`ubuntu-24.04-arm`、`macos-latest` 与 `Build Release Artifacts` 四平台全部 `success`，`Relate` 按预期 `skipped`），产出 9 份制品（4 平台压缩包 34.6–41.0 MB + 4 份 SBOM + benchmark 报告）；同时排查确认 CI SBOM 仅 781–784B（SPDX JSON）且与 `verify_release.py`（CycloneDX）错配、待修复。
- 第 3 轮复盘本地复检（`2026-12-03` CST）：`retro_snapshot.py --markdown --github` exit 0，`make quality-gate`（含 `evolution-check`、`citizen-audit` CC-1~CC-8、`arch-check`、`lint-panic`、`lint-hygiene`、`lint-strict` 与 `/root/.cargo/bin/cargo-clippy --workspace --all-targets -D warnings`、`verify-tooling` 6/6）全绿通过。
- R3-A 发版修补与远端全绿闭环（`5d6e1aa`，`2026-12-03 12:00:06–12:24:46 CST`）：GitHub Actions Run `47031916338` `10/10` 活跃 Job 再次全绿（`Relate` 实验轨按预期跳过），产出 5 份干净制品（4 平台包 34.62–40.99 MB + benchmark 报告，0 重复空壳 SBOM）；CycloneDX SBOM 生成/非空校验、`1.2.0-rc1` 全仓对齐、持久化外部评测账本路径（`~/.agent-body/eval/real_tasks`）与 `test_tooling.py`（`9/9`）全部验证通过。
- 第 4 轮活体狗粮与仓库审计基线（`2026-12-03 16:48 CST`，`main@5d6e1aa`）：只读审计 `~/.agent-body/`（18 天运行态，脱敏聚合统计）确认 `body.db = 536.35 MiB`（JSON 向量 `226.78 MiB` + `assets_trigram_fts_data` `152.37 MiB`）、`memories` `98.76%` 归档（`1,270/1,286`）与全量 `trust_level='low'` / `SUM(access_count)=0`、`kernel_event_log` 自 `2026-12-02T00:44:23Z` 静默断流、`audit_chain.jsonl` `13.73 MiB`（`28,846` 行）；全仓 `227,785` 行核验双轨零重叠（旗舰仅用 `2/12` `contrib/`，微内核发行版用 `9/12`，`ext-gov-placement` `0` 消费者）、三存储后端 `12,280` 行（`StorageProvider` `82` 方法、`duckdb` 默认捆绑）与 `src/audit/eagle/` `10,417` 行（活体 `eagle_effects.jsonl` 仅 `4` 行）。
- 第 5 轮远端 CI 与增量核查实证（`2026-12-04 17:31–17:32 CST`，`main@f6bf6a4`）：R4 后新增 5 commits（`472b5b0`、`d6378b2` R4-A、`f5cf04d` `gc --apply`、`e968985` `storage compact`、`f6bf6a4` 非回环 WebUI+Playwright CI）；Run `47100933775`（`d6378b2`）`10/10` 全绿，但 Run `47114328207`（`e968985`）在必填 `PostgreSQL 18` 集成测试以 `exit code 101` 失败，Run `47132761773`（`f6bf6a4`）在 `ubuntu-latest` 工作区 `--tests` 以 `exit code 101` 失败并触发 `macos-latest` 取消、`Build Release Artifacts` 跳过（同提交 `arm64`/PG18/Bench/RustSec/Playwright E2E 通过）；GitHub 现状 `17` stars / `3` forks / `0` open issues / `0` tags / `0` releases / 缺 3 个社区治理文件，`~/.agent-body/eval/real_tasks` 不存在（`0` 份真实 A/B 账本）。
- 第 5 轮本机 macOS 实测门禁记录（`2026-12-04 CST`，`main@f6bf6a4`）：`retro_snapshot.py --markdown` exit 0（`--github` 在 macOS Python 缺系统根证书触发 SSL 校验失败，改用 `curl` 成功采集）；`make evolution-check`（`0 drift`）、`make citizen-audit`（`CC-1..CC-8 PASS`）、`make arch-check`（PASS）、`make lint-panic`（`0` unwrap/expect）、`make lint-hygiene`（PASS，6 JS 文件 `node --check OK`）与 `make verify-tooling`（`9/9` OK）全部通过；但 `make quality-gate` 在 `lint-strict` 阶段以 `exit 101` 失败于 `libduckdb-sys@1.20000.2` C++ 编译报错（Apple CLT `-mmacosx-version-min=26.2` 下提示 `fatal error: 'memory' file not found` / `'type_traits'` / `'bitset'`）。
- 第 6 轮远端 CI 与增量核查实证（`2026-12-06 07:43 CST`，`main@b26f49a`）：R5 后新增 `8` 提交（`3582ceb`、`a5a67d5`、`f29c22f`、`53a4300`、`724ecc7`、`c913f6c`、`835342e`、`b26f49a`，`143 files, +3,107/-1,083`）；Run `47385768997`（`724ecc7`）7 项测试与门禁及 3 项制品全绿、仅 `x86_64-apple-darwin` 打包呈 `completed/cancelled`（`0` 失败步骤）；Run `47443396920`（`c913f6c`）与 Run `47516416513`（`835342e`）连续两轮 **`11/11` 活跃 Job 全绿 + `5/5` 制品**；HEAD Run `47582897849`（`b26f49a`，103 文件+9 HTML 全局重构）截至 `2026-12-06T07:43:17+08:00` 呈 `in_progress`（7/7 测试与门禁已 `success`、`Relate` `skipped`、4 平台打包进行中）；GitHub 现状仍为 `17` stars / `3` forks / `0` open issues / `0` tags / `0` releases / 缺 3 个社区治理文件，`~/.agent-body/eval/real_tasks` 不存在（`0` 份真实 A/B）。
- 第 6 轮本机 macOS 全量门禁与活体库复检（`2026-12-06 CST`，`main@b26f49a`）：`retro_snapshot.py --markdown --github` exit 0；`make quality-gate` **`2m33s` 全绿退出**（`evolution-check` `0 drift`、`citizen-audit` PASS、`arch-check` PASS、`lint-panic` PASS、`lint-hygiene` 含 Check 8 原生命名 0 违规 PASS、`lint-strict` 含 `clippy 0.1.100` 全目标 `-D warnings` PASS、`verify-tooling` `12/12` OK），注本机未装 `cargo-audit`（由 CI RustSec 覆盖）；只读审计 `~/.agent-body/body.db` 确认本机已跑 `agent-body 1.2.0-rc1`、`body.db = 90.48 MiB`、`assets` `648` 条全小端 `f32` BLOB（`1.90 MiB`）、`memories` 活跃 `2` / 归档 `26`（`access_count` 累计已生效且归档向量全空）、`assets_trigram_fts_data` 原始载荷 `0.56 MiB`、`fact_nodes` `54,260` / `fact_edges` `138,354`、`audit_events (2,143) == kernel_event_log stream='audit' (2,143)` 精确 `1:1` 对齐。
- R6-1 社区基线、`<5m` 非 root 演练与 Tier-1 5 题外部配对 A/B 实测回执（`2026-12-06 08:16 CST`）：① GitHub Actions Run `47582897849`（`b26f49a`）已于 `2026-12-06T00:02:40Z` 呈 `completed / success`（`11/11` 活跃 Job 全绿、`5` 份制品）；② 新增根文件 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md` 并登记 `README.md`，保持 `0` 处 `src/`/`kernel/`/`contrib/`/`distributions/`/`presentation/` 修改；③ 独立沙箱非 root 安装（`2.145s`）→ 原子升级（`1.313s`）→ SHA-256 校验回滚（`1.251s`）→ 清理（`0.078s`）总耗时 **`4.788s`**（`<300s` 通过）；④ Tier-1 5 题（`code-02`/`db-02`/`ops-02`/`research-02`/`security-02`，`agy` + `gemini-4-hydrogen-medium` × 1 轮，共 10 次无头执行）落盘 `~/.agent-body/eval/real_tasks`：`control` vs `treatment` 成功率均为 **`100%` (5/5)**；`control` 中位 Token `33,134`（总 `166,131`，P50 `38.50s`），`treatment` 中位 Token `35,675`（总 `180,419`，P50 `40.38s`），中位差 **`+7.67%`**（4/5 题输出 Token 下降，但 1-turn 冷启动 `input_tokens` 增加 `+806 ~ +4,556` 拉高总量），`scripts/real_task_eval.py report` 诚实判定 `paired canary failed gate (blocked)`，按止损红线 #3 要求在 R6-2 先优化冷启动 Schema/Hook 注入开销。
- R6-1 `v1.2.0-rc1` 正式签名发版与本地全量验签回执（`2026-12-06 08:57–09:19 CST`）：① `main@5de0e95`（社区三文件提交）触发 CI Run `47587193078` 于 `2026-12-06T00:47:40Z` 完成 `11/11` 活跃 Job 全绿与 `5` 份制品打包；② 推送 `v1.2.0-rc1` tag 触发 Release Run `47590366631`（`https://github.com/digoal/agent-body/actions/runs/47590366631`），Job 1 `Verify CI for tagged commit` 与 Job 2 `Promote verified release artifacts` Steps 1–11（Cosign keyless 签名与验签、SLSA build provenance 证明与校验、CycloneDX v1.6 SBOM、Release 发布）于 `2026-12-06T00:57:02Z` 全绿完成；③ GitHub Release [`v1.2.0-rc1`](https://github.com/digoal/agent-body/releases/tag/v1.2.0-rc1)（prerelease）共发布 **40 个资产**（4 平台 × `tar.gz`/`sha256`/`sbom.json`/`smoke.json` + 对应 `.sig`/`.pem`）：`linux-arm64`（`bc85a4cf...49434a0`，CycloneDX `354` components）、`linux-x86_64`（`a7c82aa5...75fbe89d`，`354` components）、`macos-arm64`（`36a5ae04...0fd769d3`，`354` components）、`macos-x86_64`（`6297f8c4...993f4415`，`354` components），4 平台 `.smoke.json` 均为 `smoke_passed: true`；④ 本机从公开 Release 下载全量 40 个资产执行 `make verify-release` 4/4 通过，并在隔离目录解包 `agent-body-macos-x86_64.tar.gz` 实测 `agent-body --version`（`1.2.0-rc1`）、`agent-body body manifest` 与 `agent-body preflight` 全部 exit 0 通过后彻底清理临时目录（注本机未装 `cosign`，加密签名与 SLSA provenance 校验已由 Release Run `47590366631` Steps 8–9 在 GitHub Runner 实跑通过）。
- R6-3 Slice 2B Phase 1 & Phase 2 实测与根因复盘回执（`2026-12-07 CST`）：① **Phase 1 复现构建与隔离基准全绿**：2 次干净 `--locked --release` 构建 + [`package_release.py`](../../scripts/package_release.py) `--target x86_64-apple-darwin` 字节级一致（`PARITY=IDENTICAL`，`agent-body` `49513d451e3fd488dd85ca244af9beaa7769d41bbd8532c2f5db1dba664ec394`、`agent-body-macos-x86_64.tar.gz` `882c586f0926ccec952d2b92d70312d2bcb100967d42d12f4ef29e5d566a8c06`）；隔离 `agent-body bench run --suite full` 通过（`sla_passed=true`、`quality_non_degraded=true`、`22/22 recall=100.0%`、`98864→4672` `-95.27%`、`d6_quality_score=99.9`）；Tier-1 账本 `~/.agent-body/eval/real_tasks/r6-3-canary`（`10/10 PASS`）按 [`real_task_eval.py`](../../scripts/real_task_eval.py) `--paired --track cold_start` 复判通过（`34,144→35,311`，`+3.42% ≤ 5%`、`passed=true`）。② **Phase 2 工程与 Track 2 高噪外部配对 A/B**：在 [`token_guard.rs`](../../src/hooks/token_guard.rs) 落地有界命令零开销透传、在 [`real_task_eval.py`](../../scripts/real_task_eval.py) 落地 `--track {default,cold_start,long_horizon}` 双轨门禁并新增 [`track2_long_horizon.json`](../../tests/real_tasks/track2_long_horizon.json)（4 题单会话高噪任务 `lh-01`..`lh-04` × 2 模型 `gemini-4-hydrogen-medium`/`claude-sonnet-5-5-medium` × `agy` × 1 轮 = 16 次运行，账本 `~/.agent-body/eval/real_tasks/r6-3-track2/`、报告 `~/.agent-body/eval/real_tasks/reports/r6-3-track2-{report.json,summary.md}`）。结果 `16/16 PASS`（成功率 `1.0` 非劣），但 `control` 中位 `31,089.5`（总量 `231,695`、`latency_ms_p50=20,073`）vs `treatment` 中位 `31,412.5`（总量 `231,886`、`latency_ms_p50=23,607`），净降幅 `-1.04%`（即 `+1.04%`），`long_horizon` 门禁诚实判定 `passed=false`（`blocked`，Gemini `lh-01` `-9.91%` / `lh-02` `-11.79%` / `lh-03` `+9.07%` / `lh-04` `+7.18%`，Claude `lh-01` `+8.80%` / `lh-02` `-5.88%` / `lh-03` `+4.37%` / `lh-04` `+6.22%`）。③ **4 项转录级实证根因**：`BUG-1` [`distill.rs`](../../src/hooks/distill.rs) `distill_build_test` 在 `exit_code == 0` 时未折叠 Python `unittest` 且头部 `cap_bytes_utf8` 截断砍掉末尾 `Ran N tests / OK`，迫使 Gemini 4/4 多跑 1–2 轮 `tail`/`make test >/dev/null`（额外 `+2,110~+5,572` tokens）；`BUG-2` `token_guard` 重写多行 `sed\nmake test` 触发 AGY hook 提示并引发 Claude 额外核验一轮；结构天花板 `agy` 内置 `4,120B` 截断与 Turn-1 `14.3K–21.1K` 固定系统提示词地板（占总量 `55%–85%`）；Claude 自主 `| tail`/`| grep -v` 过滤由有界透传按预期放行。④ **已同步修复与待决项**：已修复 `BUG-1`（`cap_bytes_tail_utf8` 尾保真截断 + `unittest`/`pytest`/`go`/`jest` 汇总识别 + `distill` 单测 13/13）与 `BUG-2`（跳过含 `\n` 多行脚本 + `token_guard` 单测 6/6、`hooks_integration` 8/8），全局 `~/.gemini/config/{hooks,mcp_config}.json` 哈希完好（临时目录已清理）；修复后重跑与 Track 3 跨会话评估已转入 Phase 3 执行闭环。
- R6-3 Slice 2B Phase 3 跨会话 Track 3 与 Track 2 v2 复测回执（`2026-12-07 CST`）：① **根因修复与 Track 3 工程基线**：在 [`bridge.rs`](../../src/hooks/bridge.rs) 将 `handle_session_start` 胶囊摘要窗口从 `240` 字符放宽至 `cp.token_budget.clamp(120, 300) * 4 >= 500` 字符并新增单测 `test_session_start_preserves_full_300_token_capsule_facts`（`lib bridge` `14/14` 通过）；在 [`token_guard.rs`](../../src/hooks/token_guard.rs) 扩展 `wrap_with_distill` 优先读取 `AGENT_BODY_DISTILL_BIN`（`token_guard` `6/6`、`code_hygiene` 0 个 `>1000L` 文件）；在 [`real_task_eval.py`](../../scripts/real_task_eval.py) 注册 `cross_session` 轨道（`≥30%` + 非劣）、新增 [`track3_cross_session.json`](../../tests/real_tasks/track3_cross_session.json)（`cs-01`..`cs-04`）并在 [`test_tooling.py`](../../tests/real_tasks/test_tooling.py) 通过 `16/16` 工具单测。② **1-shot 端到端冒烟验证**（`f8dafae6-c7b6-4977-a650-a7c246b4e752`）：独立隔离数据库完成 `agy` 无头全链路验证，`SessionStart` 注入 `SMOKE_ARCH_MARKER_42`、`body_memory_search` 命中隔离记忆 `SMOKE_MEM_MARKER_99`、宿主机 `~/.agent-body/body.db` 保持 `0` 污染、`distill` 完整保留 `Ran 2 tests in 0.000s / OK`（`-84%`）。③ **Track 3 (`cross_session`) 16 次真实配对 A/B**（账本 `~/.agent-body/eval/real_tasks/r6-3-track3/`、报告 `r6-3-track3-{report.json,summary.md}`）：`16/16 PASS`（成功率 `1.0` 非劣）、`8/8` 命中 `SessionStart` 胶囊、`0/8` 调用 MCP；中位 Token 从 `33,023.5` 降至 `27,662.5`（**`-16.23%`**、总量 `274,682→226,550` `-17.52%`；Gemini 净降 **`-20.11%`** / cache **`-42.40%`**，峰值 `cs-03 -26.47%` 且 `read_file` 从 `20` 降至 `8`；Claude 总量降 **`-13.37%`**，峰值 `cs-02 -22.23%`），因未达 `-30%` 门限诚实判定 `passed=false`。④ **Track 2 v2 (`r6-3-track2-v2`) 修复后复测**（账本 `~/.agent-body/eval/real_tasks/r6-3-track2-v2/`、报告 `r6-3-track2-v2-{report.json,summary.md}`）：`16/16 PASS`，中位 Token 从 `25,807.0` 降至 `25,234.0`（**`-2.22%`**、`disk_bytes_median -4,125 B`）；Gemini 侧 `-6.55%` / cache `-19.98%`、`lh-03` 由 `+9.07%` 翻正至 `-5.97%`、全组 `0/8 distill_tail` 实证 `BUG-1`/`BUG-2` 修复彻底生效；Claude 侧因 `lh-01`（`distill_logs=0`）首轮自发正则差异及 `lh-04` 参数差异呈 `+5.52%` 波动，门禁诚实判定 `passed=false`。⑤ **宿主机零污染与配置防漂移核验**：全部临时工作区清理完毕，`~/.gemini/config/{hooks,mcp_config}.json` SHA-256 与基线严格一致，宿主机 `~/.agent-body/body.db` 未写入任何评测标记。
- R6-3 Slice 2B Phase 4 作用域热记忆水合与生产规模大仓 Track 3 v2 (`r6-3-track3-v2`) 回执（`2026-12-07 08:35 CST`）：① **架构实现**：新增 [`session_context.rs`](../../src/hooks/session_context.rs)（接入 [`hooks/mod.rs`](../../src/hooks/mod.rs) 与 [`bridge.rs`](../../src/hooks/bridge.rs) `handle_session_start`），在每次 `SessionStart` 协同交付接力胶囊与作用域匹配的 Top-K 持久化记忆（`is_recallable()` 门禁、FTS5 + 活跃列表融合、秘钥脱敏/提示注入清洗、`jit_pack` `≤320` tokens / 总长 `≤2600` chars 打包、实际交付后 `touch_memories_accessed` 写回；无关工作目录严格零注入），`lib session_context`（`6/6`）、`lib bridge`（`14/14`）、`hooks_integration`（`8/8`）及 `code_hygiene.py` 全绿。② **双场景 E2E 冒烟验证**：Warm 会话（`7d390134-c7d7-41fc-89cf-d53f1b255c93`）在 `SYSTEM_MESSAGE` 精准注入胶囊与 2 条同域记忆（`access_count=1`）并屏蔽无关海洋学记忆（`access_count=0`）；Cold 会话（`852f1350-49b2-4705-a0aa-86b7f62502b7`）对无关目录 `cold-fresh-task` 保持零注入（`cold_zero_injection=true`）。③ **Track 3 v2 174–184 文件生产级多模块仓 16 次真实配对 A/B**（`cs-01` `174` / `cs-02` `184` / `cs-03` `184` / `cs-04` `178` 文件，`0` 条 `# BUG` 注释、含高噪通过单测与 `tests/` SHA-256 防篡改校验；账本 `~/.agent-body/eval/real_tasks/r6-3-track3-v2/`、报告 `r6-3-track3-v2-{report.json,summary.md}`）：`16/16 coverage_ok=true`、`16/16 tests_untouched=True`、Treatment **`8/8 (100%)` 同时触发 `capsule=True` + `hydrated_mem=True` (`touched_mem=4`)**；`8/8` 配对全线录得双指标下降（回合 `55→40` `-27.3%`）：非缓存中位 Token 从 `36,097.0` 降至 `29,432.5`（**`-18.46%`**、均值 `36,666.2→27,942.5` `-23.79%`；`gemini-4-hydrogen-medium` `4/4→4/4` `-19.42%`、`distill=9`；`claude-sonnet-5-5-medium` 非缓存中位 `-34.17%`），含缓存总上下文中位从 `164,322.5` 降至 `106,525.5`（**`-35.17%`**，Claude `-38.54%` / Gemini `-29.68%`）；但因首轮 `agy` 固定 ~13K–15K 冷启动提示词地板限制及 `cs-04` Claude treatment 在 BSD `sed -i` 报错后第 3 轮触发 `agy_rc=3` 中止（致成功率 `8/8→7/8` `87.5%`），[`real_task_eval.py`](../../scripts/real_task_eval.py) 诚实判定 `passed=false`。④ **清理与完整性收口**：临时目录清理完成，`~/.gemini/config/{hooks,mcp_config}.json` SHA-256 与基线严格一致，宿主机 `~/.agent-body/body.db` 零污染。
- R6-3 Slice 2B Phase 5 Live Hook 修复与本地开发态 `claude-code` (`claude-dev-3p`, dev-only) 跨客户端实测回执（`2026-12-07 10:35 CST`）：① **Live Hook 与协议缺陷修复**：修复 [`diagnoser.rs`](../../src/hooks/diagnoser.rs)（`extract_missing_binary`/`sanitize_missing_binary` 避免 `zsh:1:` 误抓数字，3 单测全过）、[`bridge_helpers.rs`](../../src/hooks/bridge_helpers.rs)（`exitCode==0 && !is_error` 跳过关键词误报，1 单测通过）、[`distill.rs`](../../src/hooks/distill.rs)（`HttpFetch`/`Generic`/`Auto` UTF-8 字节上限截断，14 单测通过）及 [`bridge_clients.rs`](../../src/hooks/bridge_clients.rs)（`normalize_claude_fields` 非错误态 `stderr` 不再强置 `exitCode=1`，16 单测与 8 集成全过）。② **2-shot 隔离 `claude` CLI (`2.1.220`) 协议冒烟**（仅本地开发校验，不写入仓代码或 CI）：`CLAUDE_SMOKE_ALL_PASS=True`（Warm 注入胶囊与 2 条同域记忆 `access_count=1`、屏蔽无关海洋学记忆、`Read` 切片 L1~60 + 骨架、`make test` 蒸馏 `6020B→987B -84%`、`PostToolUse` `{}` 零误报；Cold `SessionStart` `{}` 零泄漏）。③ **同口径 174–184 文件大仓 Track 3 v2 配对重跑**（账本 `~/.agent-body/eval/real_tasks/r6-3-track3-v2-claude/`、报告 `r6-3-track3-v2-claude-{report.json,summary.md}`）：`coverage_ok=true`、`8/8 tests_untouched=True`、Control/Treatment 成功率均 **`4/4 (100%)`**、`4/4` 命中胶囊与 `touched_mem=4`（`0` 跨域误触）；非缓存中位 `12,729.0→10,570.0`（**`-16.96%`**，mean **`-24.02%`**，73,411→55,777）、含缓存总上下文中位 `379,800.0→226,678.5`（**`-40.32%`**，mean **`-35.24%`**）、回合 `20.5→13.5`（**`-34.15%`**，80→54）、延迟中位 `65,326.5ms→39,537.0ms`（**`-39.48%`**）；因 Turn-1 前缀缓存命中差异与 14–20 回合短窗地板，[`real_task_eval.py`](../../scripts/real_task_eval.py) 非缓存门禁诚实判定 `passed=false`。④ **清理与防漂移核验**：临时评测目录已清理，`~/.claude/settings.json` 与 `~/.gemini/config/{hooks,mcp_config}.json` SHA-256 与基线严格一致，宿主机 `~/.agent-body/body.db` 零测试记忆/胶囊残留。
- R6-3 Slice 2B Phase 6 双指标门禁收口与跨客户端 Track 3 v3 验收回执（`2026-12-07 12:10 CST`）：① **双指标门禁与防作弊加固**：[`real_task_eval.py`](../../scripts/real_task_eval.py) 新增 `--token-metric {uncached,cache_inclusive}`（默认保持 `uncached` 向后兼容）及 `--cache-read-tokens`/`--cache-creation-tokens`/`--input-tokens`/`--output-tokens`/`--turns`/`--turn1-input-tokens` 遥测记录，`cache_inclusive` 模式下强制校验每条被测运行均显式记录 `cache_read_tokens`（否则 `cache_coverage_ok=false`、`passed=false` 并返回退出码 `2`）；[`test_tooling.py`](../../tests/real_tasks/test_tooling.py) 新增 `test_dual_metric_cache_inclusive_and_workflow_telemetry`，`17/17` 单元测试全绿。② **主客户端 `agy` Track 3 v3（`r6-3-track3-v3-agy`，`cs-01..cs-04` × 2 模型 × Control/Treatment，n=16）双口径全过**：`coverage_ok=true`、`cache_coverage_ok=true`、`16/16` 成功且 `tests_untouched=true`；`cache_inclusive` 中位 `134,542.5→78,992.0`（**`-41.29%`**，`passed=true`，总量 `1,061,300→672,349`），`uncached` 中位 `35,604.0→22,393.5`（**`-37.10%`**，`passed=true`，总量 `245,728→184,349`），回合 `6.0→4.0`（**`-33.33%`**，总计 `48→34`），延迟 `29,816.5ms→25,832.0ms`（**`-13.36%`**），Treatment `8/8` 命中胶囊与 `touched_mem=4`（`32/32` 同域记忆、`0` 跨域误触、`0` MCP 调用）；报告已落盘 `~/.agent-body/eval/real_tasks/reports/r6-3-track3-v3-agy-{uncached-report.json,cache-inclusive-report.json,summary.md}`。③ **本地开发态 `claude-code` (`claude-dev-3p`, dev-only, 零凭据与供应商信息暴露) Track 3 v3（`r6-3-track3-v3-claude`，n=8）**：`coverage_ok=true`、`cache_coverage_ok=true`、`8/8` 成功（`100%`）；严格默认口径 `--token-metric uncached` 中位 `19,617.5→12,672.5`（**`-35.40%`**，`passed=true`，总量 `82,073→58,318`），回合 `16.5→11.5`（**`-30.30%`**，总计 `64→48`），延迟 `38,671.5ms→35,201.5ms`（**`-8.97%`**），`4/4` 命中胶囊与 `touched_mem=4`（`16/16` 同域记忆、`0` 误触）；同时如实披露 v3 `--token-metric cache_inclusive` 中位 `264,741.5→210,190.5`（`-20.61%`，`passed=false`，总量/均值 `-29.55%` `1,160,685→817,714`；`cs-01/cs-03/cs-04` 分别为 `-38.67%/-30.41%/-43.57%`，`cs-02` 单次波动 `+1.17%` 同为 15 回合；同二进制 v2 为 `-40.32%`）；报告已落盘 `~/.agent-body/eval/real_tasks/reports/r6-3-track3-v3-claude-{uncached-report.json,cache-inclusive-report.json,summary.md}`。④ **清理与宿主机完整性核验**：临时评测目录 `<tmp>/agent-body-t7-eval` 已删除，`~/.gemini/config/{hooks,mcp_config}.json` SHA-256 与预检基线完全一致（`~/.claude/settings.json` 仅在用户并发活跃会话期间于 `12:06:46` 外部变更，评测脚本以 `--settings` 临时隔离运行且零写入），宿主机 `~/.agent-body/body.db` 零 `cp-cs-*`/`mem-cs*`/`decoy-cs*` 残留，全仓 `make quality-gate` 通过。
- v1.2.0 GA 预发布全量压舱与工程门禁复核回执（2026-12-07 CST）：
  - 版本号与构建确定性：全库由 `1.2.0-rc1` 对齐为 `1.2.0`，`SOURCE_DATE_EPOCH=1796617294` 两次独立 `cargo clean && make build` 与 [`package_release.py`](../../scripts/package_release.py) 产物 SHA-256 完全一致（`BIN=3523c2a74788d6f277185b204c91dbbb4e8d4f6a91d558a71a0fd83d4ea21cbb`、`TAR=9c750f334700599e92d7fe6d8700e2e678ab65621ea586b2339746a072e6fdb7`）。
  - 工程门禁与端到端校验：`NO_PROXY=127.0.0.1,localhost CARGO_BUILD_JOBS=2 make test` 实测 `83 suites / 832 passed / 0 failed / 6 ignored`（并记录宿主机导出代理需清代理跑回环测试的已知限制）；`make quality-gate`、`make verify-decks`（`17/17`）与 `make verify-webui`（`16/16`）全绿。
  - 稳定性演练与 Benchmark：30 天存储代谢演练（`7,500` 事件无损守恒，热库稳定于 `1,750` 条、DB 尺寸收敛至 `1,658,880 B`）、沙盒升级/回滚往返 `2,911.6 ms`（`<5m` SLA）、Bench v4.1 全量 `2,382.9 ms`（D1 `-95.26%`, D6 `99.9`, 信息密度 `87.9x`）全部通过。
  - 真实外部任务双口径对照：Track 3 `repeat=3`（`n=48`）成功率 `24/24`（`100%`）、轮次 `-33.33%`、延迟 `-22.44%`，`cache_inclusive` 中位 `-47.28%`（过线）vs `uncached` 合并 `-19.29%`（分模型 `-27.36%` / `-26.36%`，因双峰池化与 Turn-1 固定提示基数未过 `-30%` 线）；Track 1 10 题单模型完测（`n=20`，另一模型受 159h 配额限制保留 `code-01` 对照归档），`100%` 成功率且 `uncached +1.11%`（守卫内）、`cache_inclusive +5.92%`。详见 [`v1.2.0.md`](../releases/v1.2.0.md)。
- `v1.2.0` GA 正式签名发版、全量资产本地验签与 `dba-sentinel` `OBS-04` 防抖修复回执（`2026-12-07 17:46–18:02 CST`）：
  - ① **远端正式发版闭环**：`3d5b453` 触发的 `CI Run 47777795390`（`attempt 2`）于 `2026-12-07T09:04:33Z` 达成 `11/11` 活跃 Job 全绿与 `5` 份制品输出（首次 `attempt 1` `ubuntu-latest` 失败定位为 `distributions/dba-sentinel/src/lib.rs:213` 在共享虚机新建库时偶发单次 `Kernel::CatalogWrite 347.7ms` 触发 `OBS-04` `warn`）；随即重跑的 `Release Run 47777820598`（`attempt 2`）于 `2026-12-07T09:37:35Z` 全绿完成 Cosign keyless 签名与验签、SLSA build provenance 校验及 [`v1.2.0`](https://github.com/digoal/agent-body/releases/tag/v1.2.0)（`prerelease=false`，40 份资产）上线。
  - ② **本机公开资产独立验货**：从公开 Release 下载全量 40 份资产执行 `make verify-release` 4/4 通过（`linux-arm64` `44f1ae3e...7af42b`、`linux-x86_64` `08962785...652e9d65`、`macos-arm64` `cfbb5f2a...ac4c945`、`macos-x86_64` `2b6e76d3...0c53068`，CycloneDX 均为 `353` components，`smoke_passed=True`），并在隔离目录解包 `agent-body-macos-x86_64.tar.gz` 实测 `agent-body --version`（`agent-body 1.2.0`）、`body manifest` 与 `preflight` 全 exit `0` 通过后彻底清理临时目录。
  - ③ **`dba-sentinel` `OBS-04` 防抖根治**：在 [`distributions/dba-sentinel/src/lib.rs`](../../distributions/dba-sentinel/src/lib.rs) 新增 `is_self_check_diagnose_ok()`（要求零 `error/timeout/denied/siem_dropped`，并容忍共享虚机偶发 I/O 延迟导致的纯 `OBS-04` `warn`）并在 [`distributions/dba-sentinel/tests/dba_e2e.rs`](../../distributions/dba-sentinel/tests/dba_e2e.rs) 对齐校验，新增 4 项单测与 E2E 全通。
- 第 7 轮 Post-GA 诚实盘点与门禁核验回执（`2026-12-08 15:04–15:28 CST`，`main@4c08d31`）：① [`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) v3 实测确认 Rust 4 棵树共 `340` 文件 / `153,426` 行（`b26f49a → 4c08d31` 净增 `+7,347` 行）、`issue_approval_token` 生产调用 `0`、`flush_audit_outbox` 生产调用 `0`、`fencing_token` 下游校验 `0`、`mcp_l2_uses_body_kernel=False`、`roadmap_consistency.warnings=[]`、远端 `HEAD` CI Run `47796662129` 失败于 `Supply-Chain Security Audit (RustSec)`（`Cargo.lock` `serde_json 1.0.154` 命中 `RUSTSEC-2026-0650`）；② 本机 Linux 宿主机只读审计确认 `~/.agent-body/body.db` 从 `536.35 MiB` 瘦身至 `218.66 MiB`（`-59.23%`）、`22,060` 资产 `100%` 小端 BLOB、FTS 索引降至 `17.94 MiB`、3 条 `contradiction_refs` 隔离存证与 `17,381` 条审计 `1:1` 对齐；③ 本地 `make quality-gate`（`23m52s` 全绿，含 `citizen-audit` `CC-1..CC-8 PASS`、`ArchBoundary`、`code_hygiene`、`cargo rustc --lib/--bin -D warnings`、`cargo check/clippy --locked --workspace --all-targets -- -D warnings` 与 `tests/real_tasks` `17/17 OK`）全部通过。
- 第 8 轮复盘实证与快照 v4 核验回执（`2026-12-09 21:54 CST`，`main@0bdaf81`）：① [`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) v4 实测确认 `v1.2.1`（`2f78c60`）与 `v1.2.2`（`1e5b54b`）均已发布且 CI/Release 全绿；四棵 Rust 树从 `4c08d31`（`153,426L`）随 `b01af04` 删除 Eagle 降至 `140,982L`，但 20 小时内由 `f88da75`+`f1ef9a6` 反弹至 `143,786L`（谷底反弹 `+2,804L` 触红线），冻结三树 `kernel/contrib/distributions` 仍为 `26,986L`（`18.8%`）；② 分层控制探针揭露 MCP/Web 写与释放端各 `2` 处真实 Fencing 校验（共 `4` 处，v3 粗匹配为 `44`），而 CLI `AssetCommands::Register`（[`asset_links.rs:157-178`](../../src/cli_handlers/asset_links.rs#L157-L178)）仍无写锁守卫；`SleepCompactionOrchestrator` 已真接通 `4` 端 `24` 处；`core` 档隐藏 `8` 项 M2 参数；[`CANARY-30D.md:39`](../eval/CANARY-30D.md#L39) 与 [`CANARY-RECRUITMENT.md:37`](../eval/CANARY-RECRUITMENT.md#L37) 存在失效命令 `agent-body init`（实测 `agent-body 1.2.2` 直接报错退出）；③ 本机活体库 `228.72 MiB`（`22,119` 资产 / `16` 活跃 + `1,435` 归档记忆 / `18,633 == 18,633` 审计 1:1）；GitHub 实时 `21 Stars / 3 Forks / 0 历史总 Issue / 0 外部 PR`、扣 `.sig` 基线后 tarball 净下载约 `7` 次；`0bdaf81` CI Run `48315675838` 于 `21:54:45+08:00` 尚在 `in_progress`（Linux/RustSec/PG18/Bench/Playwright 已 `success`，ARM/macOS 运行中）；`make verify-tooling` `21/21 OK`。
- Sprint R8-1 收口与黑盒冷启动核验回执（`2026-12-09 22:14 CST`）：① **`R8-T1` 入门修补与三端写锁闭合**：新增薄封装 `Commands::Init`（`cli_commands=32`，[`ops.rs`](../../src/cli_handlers/ops.rs) `handle_init`，[`main.rs`](../../src/main.rs) 在 `Config::load_or_default` 前分流保证 `--dry-run` 零写盘）；在 [`cli_subcommands.rs`](../../src/cli_subcommands.rs) 与 [`asset_links.rs`](../../src/cli_handlers/asset_links.rs#L157-L185) 接入 `--fencing-token` / `--holder-agent` 与 `guard_resource_write_store`；清理 [`v1.2.1.md`](../releases/v1.2.1.md#L76) 与 [`v1.2.2.md`](../releases/v1.2.2.md#L85) 滞留清单；② **`R8-T2` `core` 档轻量参数对齐**：[`mcp_schemas.rs`](../../src/api/mcp_schemas.rs#L105-L195) 放行 `body_brief.include_receipt`、`body_memory_search.include_receipt`、`body_memory_add.supersedes_id`、`body_memory_add.expected_version`（同步在 `compact_core_schema` 移除静态 `"default"`），全套 `core` Schema 实测 `3,299 B`（严格 `< 3,500 B`），`body_state` 修订历史动作在手册/招募页明确标注归属 `--profile dev`；③ **实跑与门禁全绿**：`cargo test --locked --lib api::mcp_schemas`（`2/2`）、`cargo test --locked --test cli_e2e`（`7/7`，含 `test_cli_init_cold_start_and_dry_run` 与 `test_cli_asset_register_fencing_token_guard`）、`cargo test --locked --test coordination_integration`（`15/15`）、`cargo clippy --locked --workspace --all-targets -- -D warnings`、`cargo build --locked --release`、独立空 `HOME` 隔离黑盒冷启动（`--version` + `init --profile core --dry-run` + `init --profile core` + `body manifest`，测后已删临时目录）、`retro_snapshot.py v4`（`onboarding_cli_ghost_commands=0`、`fencing_token_cli_asset_register_guarded=True`、`write_guards=3`、`release_note_staleness_warnings=0`、`split_brain_warnings=0`、`rebound=+219L < 1000L`）、`make evolution-check`、`make citizen-audit`、`make verify-tooling`（`21/21`）与 `python3 scripts/code_hygiene.py` 全部通过。
- `v1.2.3` 正式签名发版、公开资产验货与外测基线回执（`2026-12-10 15:05 CST`）：① **远端 CI/Release 全绿**：`main@337f5c0` 触发 [`CI Run 48471085040`](https://github.com/digoal/agent-body/actions/runs/48471085040)（`11/11` 活跃 Job `success`，`Relate` 按预期 `skipped`）与 [`Release Run 48475387612`](https://github.com/digoal/agent-body/actions/runs/48475387612)（`2/2` Job `success`），[`v1.2.3`](https://github.com/digoal/agent-body/releases/tag/v1.2.3) 正式上线 `40` 份签名资产；② **独立资产与隔离安装验收**：本地拉取全量 `40` 份公开资产（`152,635,093 B`）执行 `make verify-release` `4/4` 通过（四平台 CycloneDX SBOM 均为 `353` components、`smoke_passed=true`），独立隔离 `HOME` 实跑在线 `--dry-run` 与 `scripts/install.sh --version v1.2.3 --profile core --client claude`（含代理下载总耗时 `299.30s`），`--version`（`agent-body 1.2.3`）、`preflight`（`16 PASS / 0 FAIL`）、`body manifest` 与 `canary_feedback_tally.py draft`（无本机路径泄漏）全通过后彻底清理临时目录；③ **外部 Canary 基线（`R8-T3`）**：[`canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py) 实测 `Verdict: IN_PROGRESS`、`Qualified External Testers: 0 / 3`、距离 `2027-01-08` 窗口剩余 `29` 天（估算外部净 tarball 下载 `18` 次），全仓维持 R8 零功能反弹冻结姿态。
- 第 9 轮复盘（`2026-12-10 23:57 CST` · [`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) v5 + 只读实库探针 + GitHub API）：① **代码与 SPI 反弹**：`main@34a838e` 四棵 Rust 树共 `335` 文件 `155,240L`（较 R8 `+11,454L`，较 `b01af04` `+14,258L`），其中实验超图占 `5,975L`、[`shell_guard.rs`](../../src/hooks/shell_guard.rs) 等 4 文件占 `3,380L`、Effective SPI 升至 `130`（core `66` + `capabilities.rs` `11` traits / `64` methods）；② **自测性能与 ADR 脑裂**：[`hypergraph-option-b-bench.md`](../eval/hypergraph-option-b-bench.md) 实测写 P95 SQLite `2.63x–2.65x`、PG18 `2.96x`、PG18 读 P95 `38.73ms -> 144.34ms` 且 `N=2000` 精度零提升；③ **CI 与实库真值**：`Run 48583589528` (`34a838e`) 因 `macos-latest cancelled` 整体 `failure`（发版后第 `3` 次 CI 失败），本机 `~/.agent-body/body.db`（`241.54 MiB`）中 `fact_frames=0`、`active memories=16`（`sum_access=35`），外部 `stars=21 / 外部 PR=0 / 外部 Issue=0`、累计下载 `66`（估算独立净下载 `18`）。已立项 `R9-1` 热路径降级止血与 CI 复绿。
- `v1.2.4` 本地发布准备、盲测与第 3 轮 Issue 18–21 收口（`2026-12-11`）：① **热路径与稳定性止血（`f89acba` / `8e9c787` / `ecca1d8`）**：实验性双时态超图降级为 opt-in 默认关闭、修复旧库 `idx_changes_session` 迁移顺序与 W18 宿主机编译缓存 `60s TTL`；② **Canary 盲测与 macOS CI 修复（`f126bc1` / `958bc24` / `aed4a3f`）**：完成 Canary 一手盲测全闭环与其余 `4` 项 P2 UX 打磨（UTC/ISO 时间、`file:`/`path:` 前缀保留、`brief` 质量分明细、`body_state` 路由提示 `< 3,500 B`），并修复 `src/api/mcp.rs` macOS `/tmp` -> `/private/tmp` 软链断言；③ **第 3 轮 Issue 18–21 全闭环**：落地 [`client_merge.rs`](../../src/hooks/client_merge.rs) 非破坏性配置合并与 `--force-overwrite` 备份策略、SQLite WAL 就绪快路径与 `bridge` Fail-Safe 降级、`Stop` 自动写入接力胶囊与 Claude `CLAUDE.md` 指引补全，以及基于既有 `coordination` 事件流（零新增 SPI）的过期锁 `ask` 预警与临期续期提醒；④ **本地发版验证**：[`v1.2.4.md`](../releases/v1.2.4.md) 与全仓 `1.2.4` 版本对齐已完成，本地 Release 编译、`560` 单元测试、`23` 专项回归、Issue 18–21 复现脚本、`clippy`、`make quality-gate` 与 `retro_snapshot.py` 均在最终编辑后验证通过，待仓库主推送 `main` 并待四平台 CI 全绿后打标 `v1.2.4`。
- `v1.2.4`（`6f24671`）正式签名发版、第三轮盲测归档闭环与公开安装包隔离验货回执（`2026-12-11 14:33 CST`）：① **WAL 回填修复与远端全绿发版**：`6f24671` 在 [`assets.rs`](../../src/storage/sqlite_provider/assets.rs) WAL 快路径释放互斥锁后补齐 O(1) `backfill_legacy_audit`（写锁忙锁降级跳过），修复 `legacy_audit_events_are_backfilled_once` 后 `561` lib + `3` main + 全部 `23` 个集成测试二进制 `0 failed`、`clippy` 与 `code_hygiene.py` 通过；GitHub [`CI Run 48721417550`](https://github.com/digoal/agent-body/actions/runs/48721417550)（`11/11` 活跃 Job 全绿）与 [`Release Run 48726236204`](https://github.com/digoal/agent-body/actions/runs/48726236204) 全绿发布 [`v1.2.4`](https://github.com/digoal/agent-body/releases/tag/v1.2.4)；② **Issue 18–21 外部脚本全量复测归档**：`repro/18..21` 在 `v1.2.4@6f24671` release 二进制上全部验证闭环（7 文件用户标记全保留、`BEGIN IMMEDIATE` 写锁及 `timeout=3` 下均正常 `deny`、`Stop` 自动写入 `body_checkpoints=1` 且 `CLAUDE.md` 含核心动作指引、过期锁返回 `ask` 预警）；③ **公开安装包隔离冷启动验货**：在独立隔离目录执行 `scripts/install.sh --version v1.2.4 --no-init`（SHA-256 `f85cf2dc14a2781c92e3bf58ef58eda650eacab45c3bfa741fab64e37832a023` 校验通过），实测 `agent-body 1.2.4`、`preflight`、`init --profile core --client claude --out-dir .`（Schema `3485 B`，已有 `CLAUDE.md` 无损保留并合并）与 `body manifest` 全通后清理临时目录。
- `v1.2.5` 第 4 轮外部盲测 Issue 22–26 闭环补丁与本地准备（`2026-12-11`）：① **Issue 23（工作区严格隔离）**：`body_checkpoints` 与三后端 Schema/迁移补齐 `workspace_root`，`SessionStart` 按 `workspace_roots_match` 严格筛选当前工作区胶囊，拒绝无工作区旧胶囊跨项目注入；② **Issue 22（Stop 语义提取、确定性 Upsert 与 SessionEnd 收口）**：过滤 `isMeta`/`isCompactSummary`/`system`/XML 标签/单 token 斜杠命令/短口语应答并支持 `256KB -> 4MB -> head` 自适应扫描，优先提取 `lastAssistantMessage` 并按句末边界（`…`）≤155 字截断；`Stop` 跳过流水账记忆写入并复用确定性 `cp-auto-<sha256>` 原位更新，新增 Claude `SessionEnd` Hook 在退出时自动释放会话锁；③ **Issue 24（子代理 ReadLedger 隔离）**：按 `(conversation_id, agent_id)` 隔离读账本避免子代理首读误拦，写入失效广播同步清除同会话主/子账本，并补全子代理快照；④ **Issue 25（`audit_events` 保留裁剪）**：在 `archive_and_prune_events_with_now` 联动调用 `prune_old_audit_events`（含已无待归档 `kernel_event_log` 时的兜底裁剪），保持最新 8 条回填探针守卫；⑤ **Issue 26（外推口径统一）**：统一 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md) 为 `< 3.5 KB`（实测 `3,485 B`），[`v1.2.5.md`](../releases/v1.2.5.md) 记录本地完整测试、Issue 18–25 复现脚本与门禁验货证据。
- `v1.2.6` 第 5 轮外部审计 Issue 27–34 闭环补丁与本地准备（`2026-12-11`）：① **Issue 27 / Issue 30（工作区隔离下沉存储层与 7 天 TTL）**：为 `ContinuityStore` 新增 `get_latest_body_checkpoint_for_workspace`（SQLite/PG/DuckDB 三后端 `resolve_workspace_root` 锚点解析 + 规范路径匹配），`SessionStart`/`body_brief`/`body resume` 绕过历史全库窗口直接检索当前工作区最新活跃胶囊，自动胶囊按 `DEFAULT_AUTO_CAPSULE_TTL_DAYS = 7` 淘汰，同会话旧胶囊自动 `superseded`；② **Issue 28（Claude `SessionStart` 语义区分）**：`compact` 触发 `SessionStart` 时改走只读预览，不触发消费；`startup` 维持消费型接力闭环，`body resume` 严格限定当前工作区并提示他区可恢复胶囊 ID；③ **Issue 29（同会话子代理协作锁降级预警）**：`CoordinationManager` 与三后端补充 `subagent_id` 持久化字段，同会话子代理间资源争用下发 `ask` 决策显式点名持锁方与请求方，主代理透传，跨会话维持 `deny`；④ **Issue 31（`read_ledger` 按会话组活跃保护）**：按会话组聚合 24 小时活跃窗口保护同会话关联子代理账本，并增设全局 `2000` 紧急总上限避免边界积压；⑤ **Issue 32（`storage compact` 无损归档裁剪 `changes`）**：新增 `SessionChangesStore::{list_changes_before, prune_old_changes}` 与三后端实现，`storage compact` 将过期 `changes` 压缩归档为 `.jsonl.gz` 后裁剪旧行并打印 `changes_pruned`；⑥ **Issue 33（可逆卸载与未初始化/清除后零写盘透传）**：新增 `agent-body uninstall [--client ...] [--out-dir .] [--purge-data]` 精确清理受管 Hook/块标记并保留用户自定义内容，同步强化 `hooks bridge` 对 `config.toml` 不存在的宿主直接协议透传、严禁复活 `~/.agent-body/`，并刷新 [`docs/eval/`](../eval/CANARY-30D.md) 卸载指引；⑦ **Issue 34（模板幽灵命令清理与自动守卫）**：将 [`client_gen.rs`](../../src/hooks/client_gen.rs) 中失效的 `agent-body lock acquire`/`locks list` 修正为 `agent-body coordination acquire`/`coordination list` 并补全 `SessionEnd` 事件，在 [`test_tooling.py`](../../tests/real_tasks/test_tooling.py) 新增 `test_client_template_cli_commands_exist` 校验。
- **R10-1 → R10-2 → R10-3 架构减法、企业扩展解耦与零 SPI 透明化执行回执（`2026-12-12 CST` · 方案 A）**：① **R10-1 收口**：宿主机执行 `agent-body storage compact`（`254.96 MiB -> 251.92 MiB`），[`docs/releases/README.md`](../releases/README.md) 标注 `v1.2.5` 为 `206e5e5` 内部过渡标签（外部发帖与 `>= 3` Canary 招募待创始人完成）；② **R10-2 零 SPI 记忆摘要投影**：新增 [`src/memory/digest.rs`](../../src/memory/digest.rs) 与 `agent-body memory digest`（0 新表 / 0 新 SPI / 0 新 MCP），实测输出并同步 [`CANARY-30D.md`](../eval/CANARY-30D.md) 与 [`OUTREACH-KIT.md`](../eval/OUTREACH-KIT.md)；③ **R10-3 物理摘除超图与企业扩展解耦（方案 A）**：物理移除实验性双时态超图及 `FactFrameStore`（16 个 SPI 方法，保留旧库 4 张超图兼容表），完整恢复并保留 `distributions/*`（3 套发行版 `2,386L`）与 9 个企业 `contrib/*`（`6,377L`），通过根 [`Cargo.toml`](../../Cargo.toml) `exclude` 从默认 `workspace` 与主 [`ci.yml`](../../.github/workflows/ci.yml)（收敛为单旗舰二进制）解耦，并在 [`Makefile`](../../Makefile) 新增 `make check-extensions` 按需编译；等价重构 [`shell_guard*.rs`](../../src/hooks/shell_guard.rs) 至 `3,329L`（`hooks::shell_guard` `10/10` 通过）；④ **全门禁与快照验真**：`make evolution-check`（`0 drift`）、`make citizen-audit`（`CC-1..CC-8 PASS`）、`make check-extensions`（3 套解耦发行版全过）、`make quality-gate`、`cargo test --locked --workspace` 与 Release 重建安装 `/root/.local/bin/agent-body`（`agent-body 1.2.6`）全部通过；[`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) v6 实测 `hypergraph = 0L`、Rust 4 树共 `157,955L`（`src=130,969L`、`kernel=11,207L`、`contrib=13,393L`、`distributions=2,386L`，活跃主干+微内核 `149,192L`）、`effective_spi_methods_total = 118 <= 130`、`shell_guard = 3,329L`、`Stop-loss breaches: 0`。

- **R11 复盘实证与快照 v7 核验回执（`2026-12-12 CST` · `main@7f34b01`）**：① [`retro_snapshot.py`](../../skills/agent-body-retrospective/scripts/retro_snapshot.py) v7 实测 `hypergraph = 0L`、四棵 Rust 树 `157,955L`（`src 130,969` / `kernel 11,207` / `contrib 13,393` / `distributions 2,386`）、`effective_spi_methods_total = 118`、`shell_guard = 3,329L`、`stop_loss_breaches = []`；文档 CLI 用法扫描 `223` 条，检出工作区幽灵子命令 `2` / 幽灵参数 `5`、Release 幽灵命令 `2`（`memory digest`）、不可构建的被排除 crate `9` 个、`config.example.toml` 未知键 `1` 个；② 远端 [`CI Run 48826094884`](https://github.com/digoal/agent-body/actions/runs/48826094884)（`7f34b01`）10 个必过 Job 全绿、`Relate` 按预期 `skipped`；GitHub `25 stars / 5 forks / 0 issue / 0 外部 Canary`；③ 活体库只读核验 `260.17 MiB`、`audit_events == kernel_event_log(stream='audit')` 为 `23,150 == 23,150`；④ 本地 `make evolution-check`（`0 drift`）、`make citizen-audit`（`CC-1..CC-8 PASS`）、`make verify-tooling`（`29/29 OK`）与 `make quality-gate` 全绿；⑤ 第 7 轮资深用户找茬 5 条（40–44）草稿在 `~/new/work/agent-body-issues-20261212/`，未提交 GitHub。

- **RFC 39 FDE 5 阶段交付工作台与 `fde_plugin.v1` 外置插件收口（`2026-12-31 CST`）**：在 **0 新表（`33`）/ 0 新顶层模块（`27`）/ 0 新核心 SPI（`66+13`）/ 0 新顶层 MCP 工具（`47`）/ 0 新顶层 CLI 组（`34`）** 红线下完成 Wave 1–4 闭环：① 新增 `body role {doctor,diff,gap-promote,clone,plugin-list,plugin-run}` 6 个子命令与 `examples/fde_plugins/{doc_parser,pg_schema_introspector,ticket_to_exam_importer}` 3 套参考插件（SHA-256 钉扎、超时封顶与 Fail-Closed 双重消毒）；② 上线 WebUI 第 15 个 JS 模块 `15_fde_workbench.js`（5 阶段交付工作台）；③ 修复 `role_pack_plugin.rs` `apply_outputs_to_pack_dir` 对 `redline_adversarial` 缺失 `upstream`/`tool_name` 的安全默认填充；④ 新增集成套件 `tests/fde_delivery_workbench_e2e.rs`（全仓 **`60`** 套 Rust 集成测试）并完成 C01–C16 文档/Skill/演说对齐与门禁验收。

现有门禁：

```bash
make quality-gate
make citizen-audit
make verify-decks
RUST_TEST_THREADS=1 cargo test --locked --workspace
AGENT_BODY_REQUIRE_PG=1 AGENT_BODY_REQUIRE_RELATE=1 RUST_TEST_THREADS=1 cargo test --locked --workspace
cargo build --locked --release
./target/release/agent-body bench run --suite full
```

M0 新增门禁：

```bash
make verify-release
python3 scripts/real_task_eval.py --tasks 20 --models 2 --clients 2 --repeat 3
```

回滚原则：

- kernel 迁移使用 feature + adapter 双实现，异常关闭 feature 回滚；
- 事件与 MemoryRecord schema 只做 additive 变更，先升级 reader 再 writer；
- 发布只晋升已测试 artifact，不重建；资产不可覆盖；
- 20 任务样本有限，只作 canary 基线，不把合成场景或相关关系表述为真实因果收益。


---

## 九、Wave 3：数字员工反纸上谈兵（`2026-12-27` 立项 · Stage 0 规格）

> 规格全文：[`25-digital-employee-wave3-anti-vaporware-spec.md`](../design_doc/25-digital-employee-wave3-anti-vaporware-spec.md)。
> 硬约束：0 新表（33）、0 新 SPI（66 core + 13 narrow）、0 新顶层 MCP（43，`core` 10 工具 / 7 `body_state` actions / `<4KiB` 冻结）、0 新顶层 CLI（34）、`shell_guard*.rs` ≤3500L（现 3062L）、生产单文件 ≤1000L、0 `.unwrap`/`.expect`、`let _ =` ≤15（核心自治目录 0）、不改 HTML deck。

| 里程碑 | 核心目标 | 关键交付与退出门 |
|---|---|---|
| **M0 基线** | 规格与门禁对齐 | 完成 REQ-DE-01..08、`FEATURE_CATALOG`（14 特征）与 6 态裁决公式；确立 Rule #16 可观测先行 |
| **M1 闭环** | 修断链 + 埋点 + 新护栏接线 | 修 `lookup_pre_command_host_tip` fast path、`apply_patch` 映射、`fn fn`、`rx_cache` AGY 协议核查、`undo_checkpoint` 锁/新建回滚/GC、FTS 检索；落地 `session_taint` v2、`loop_breaker`、`verify_gate`、`budget_guard` 与 `task_claim` 三端接线 |
| **M2 自适应** | 判决与慢漂移上线 | `agent-body body evolution --features` 输出 14 特征记分卡与 5 快照慢漂移检测；导出 `agent_body_feature_verdict_count{verdict}` 与 `agent_body_evolution_slow_drift_alerts`；`CC-9_feature_scorecard_coverage` 上线 |
| **M3 淘汰/晋升** | 实证驱动留存与收敛 | `Harmful` → P0 `FIX_DEBT`、`Vaporware` → P2 `SUNSET`/`ACTIVATE`；基于 `n_min` 实测校准阈值，仅人工确认降级/淘汰 |

回滚原则：全部仅 additive 变更；新护栏支持配置降级为 `warn`/`off`（`verify_gate` 默认 `warn`）；判决只读输出，不自动关停功能；遥测异常静默降级不阻断 Hook。

---

## 十、RFC 27：现实与行动代数及零编译四槽位基因包（`2026-12-28` 已完成）

> 规格全文：[`27-reality-action-algebra-and-gene-packs-spec.md`](../design_doc/27-reality-action-algebra-and-gene-packs-spec.md)。
> 硬约束达成：0 新表（33）、0 新 SPI（66 core + 13 narrow）、0 新顶层 MCP（43，`core` 10 工具 / 7 `body_state` actions / `<4KiB` 冻结）、0 新顶层 CLI（34）、0 新外部依赖、生产单文件 `<1000L`、0 `.unwrap`/`.expect`。

| 里程碑 | 核心目标 | 交付产物与实测验收 | 状态 |
|---|---|---|---|
| **R27-1 规格定锚** | 确立三大核心价值与四槽位 `gene_pack.toml` 契约 | 交付 RFC 27 规格书（`World Graph Causal JOIN` × `R0~R3 Reality Agent-ACID` × `Brain-Body Sovereign Continuity`）与 `AC-1~AC-6` 验收红线 | ✅ **已完成** |
| **R27-2 事务引擎** | 四槽位解析、指纹与 `R0~R3` 现实事务守卫 | `src/ecosystem/gene_pack.rs` + `src/ecosystem/gene_pack_tx.rs`：`R1` 预演存证（`reality_stage`）、`R2` 确定性逆命令 Saga 计划（`reality_saga`）、`R3` 会话污点熔断 + `canonical_payload_sha256` 载荷绑定审批消费、`OutcomeVerifier` + `WorkOrderReceipt` 回执锚定 | ✅ **已完成** |
| **R27-3 投影与记分卡** | `Reality FDW` 因果图谱投影与达尔文 6 态记分卡 | `src/ecosystem/graph_projector.rs` + `src/feedback/gene_pack_scorecard.rs`；打通 `McpGatewayServer`（`[gateway].gene_pack_paths`）与 `agent-body skill gene-{validate,scorecard,crystallize}`（支持未初始化零写盘离线校验） | ✅ **已完成** |
| **R27-4 标杆自举** | `pg-dba` 标杆基因包与全工作区回归 | 交付 `examples/gene_packs/pg-dba/` 与 `tests/gene_pack_reality_algebra_integration.rs`（`AC-1~AC-6` 全通），全工作区 **36 套集成套件 / 1416 项测试（`1410 passed / 0 failed / 6 ignored`）** 全绿 | ✅ **已完成** |

---

## 十一、Wave 5（RFC 30）：企业级执行治理与反虚胖止血（`2026-12-29` 立项 · Stage 1 规格定锚）

> 规格全文：[`30-digital-employee-wave5-enterprise-execution-spec.md`](../design_doc/30-digital-employee-wave5-enterprise-execution-spec.md)。
> 基线：`v1.5.1`（`a067f84`）；硬约束：0 新表（33）、0 新顶层模块（27）、0 新 SPI（66 core + 13 narrow）、0 新顶层 MCP（47，`core` 10 工具 / 7 `body_state` actions / `< 4096 B` 冻结）、0 新顶层 CLI（34）、RFC 28 域工具每项 `<= 4075 B`（`body_handoff` `9→11`、`body_governance` `22→28`、`body_fact_write` `11`、`body_ops_state` `39`）、`shell_guard*.rs` +0L、生产单文件 `< 1000L`、0 `.unwrap`/`.expect`、0 `CARGO_MANIFEST_DIR`、`18/18` `WaitEventId`、`TempDir` 测试隔离。

| 里程碑 | 核心目标 | 关键交付与退出门 | 状态 |
|---|---|---|---|
| **W5-M0 规格定锚** | 完成 RFC 30 规格与 `FEATURE_CATALOG`（`18 → 22`）契约冻结 | 锚定现网活体记分卡（`proven=7 \| harmful=3 \| insufficient_data=5 \| uninstrumented=3`），明确 Layer 0 止血与 REQ-1~REQ-5 外部借鉴重设计及 `AC-1~AC-8` | 🔄 **进行中** |
| **W5-M1 Layer 0 止血** | 根治 3 个 `harmful` 失真并闭环 `work_receipt` | `aopcc_recovery` 时间窗对齐 + `<= 480 B` + 切断 `delta-t=0s` 自证；`budget_guard` `MAX_ASK_EMITS_PER_EPOCH=3` + `sid=<short>`；`failure_taxonomy` 补 `distill --shell 'rg'` / 测试 / `edit_file` 规则并修 `bridge_tool.rs` 顺序；`work_receipt` `hmac_sha256` + `work_receipt_auto_on_close` | ⏳ 待实施 |
| **W5-M2 企业原语接线** | 落地 REQ-1~REQ-5 与 #19–#22 零 Token 遥测 | 接入 `temporal_policy_guard`、`change_window_guard`（HITL 审批队列）、`saga_lifecycle`（LIFO 补偿）、`delegation_contract`（`fencing_token` + TTL）与 `idempotency_guard`（`IN_PROGRESS` 在途锁回放），完成 `1:1:1` CLI/MCP/Web 对齐 | ⏳ 待实施 |
| **W5-M3 实证与结晶** | 活体记分卡晋升与门禁全绿 | `FEATURE_CATALOG` 22 项纳入 `CC-9`；`citizen_sync` 与 `make quality-gate` `7/7` 全绿；实测收敛 `harmful=0` 并按达尔文 6 态裁决驱动模板/策略结晶 | ⏳ 待实施 |

---

## 十二、RFC 32：数字员工唯一身份与绩效运营层（`2026-12-29` M1 已落地）

> 规格全文：[`32-digital-employee-identity-and-performance-ops-spec.md`](../design_doc/32-digital-employee-identity-and-performance-ops-spec.md)。
> 硬约束达成：0 新表（33）、0 新顶层模块（27）、0 新 SPI（66 core + 13 narrow）、0 新顶层 MCP（47）、0 新顶层 CLI（34）、0 新外部依赖、生产单文件 `<1000L`、0 `.unwrap`/`.expect`、0 `let _ =`（`src/body/`）。

| 里程碑 | 核心目标 | 交付产物与实测验收 | 状态 |
|---|---|---|---|
| **R32-M1 核心闭环** | 五维 DEID 身份 + 严格 FSM + 换脑不断账 + 强制反指标 OKR + 零 Token 五维 KPI 与日报/周报 | `src/body/employee_{identity,kpi_calc,okr_kpi,report}.rs` + `agent-body body emp`（12 子命令）+ `tests/digital_employee_identity_and_ops_integration.rs`（5 用例端到端含 XSS 防护与 `role_promoted` 校验） | ✅ **已完成** |
| **R32-M2 可视化工作台** | WebUI Workforce 视图 + `/api/v1/body/employees/*` REST + 纯 SVG 五维雷达/趋势图 + `FEATURE_CATALOG` #24 + Playwright E2E | `src/web/parity_api/employee_endpoints.rs` + `src/web/assets/js/11_workforce.js` + `src/web/policy_guard.rs` + `FEATURE_CATALOG` #24 `digital_employee_ops` + `tests/digital_employee_m2_workforce_webui.rs`（3 用例）+ Playwright E2E `[15/15]` | ✅ **已完成** |
| **R32-M3 团队治理与闭环** | 团队聚合 + 安全优先榜单 + 跨大脑 A/B + HITL 审批提案桥接 + 幂等错峰定时报告清扫 | `src/body/employee_fleet.rs` + `src/web/assets/js/12_workforce_fleet.js` + `src/daemon/scheduler.rs`（opt-in）+ `body emp fleet\|hitl-propose\|sweep` + `tests/digital_employee_m3_fleet_and_governance.rs`（3 用例）+ Playwright E2E `[16/16]` | ✅ **已完成** |

---

## 六、Wave 6（RFC 37）：全模块演进路线图索引与里程碑检查点

> 规格全文：[`37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md`](../design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md)。
> 基线：`v1.6.0`（`1423339`）→ 目标 `v1.7.0`；硬约束：0 新表（33）、0 新 SPI（66+13）、0 新顶层 `pub mod`（27）、0 新顶层 MCP 工具（47，`core`=10/`3,589 B` 冻结，`dev`/`ops <= 4,075 B`）、0 新顶层 CLI 组（34）、0 新外部依赖、0 内置 LLM 调用 / +0 日常额外 token、单文件生产代码 `<= 1,000L`。

### 全模块演进路线图索引

完整逐模块演进矩阵（`模块/Crate | 当前定位 | Wave 6 (v1.7) 动作 | v1.8~v2.0 演进 | 终局与退出指标`）维护于 RFC 37 第 6 节：

- **27 个顶层核心模块（`src/`）**：详见 [RFC 37 §6.1](../design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md#61-27-个顶层核心模块src)（重点 `tune`/`wire`：`hooks`、`feedback`、`body`、`coordination`、`preflight`、`session`、`changes`、`daemon`、`ecosystem`、`benchmark`、`env`、`web`；其余 `keep`）。
- **3 个微内核 Crate（`kernel/`）**：详见 [RFC 37 §6.2](../design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md#62-3-个微内核-cratekernel)（`body-kernel`、`body-protocol`、`body-sdk`）。
- **13 个周边扩展（`contrib/`）**：详见 [RFC 37 §6.3](../design_doc/37-digital-employee-wave6-reflex-activation-and-shift-closure-spec.md#63-13-个周边扩展contrib)（保持与主干解耦演进，按需对接 `#25/#26` 遥测、`DEID`、`work_receipt` 与基因包）。
- **3 套精简发行版（`distributions/`）**：`aiops-probe`、`dba-sentinel`、`kernel-minimal`（Wave 6 维持冻结解耦姿态）。

### Wave 6 里程碑检查点（`M-W6.1 ~ M-W6.4`）

| 里程碑 | 核心目标 | 关键交付与退出门 | 状态 |
| --- | --- | --- | --- |
| **M-W6.1 可观测性与规格定锚** | 冻结 RFC 37、`FEATURE_CATALOG` `24 -> 26` 与 4 态 `EvolutionAction` | 完成 `#25 reflex_activation_bus` (`n_min=20, max_avg_inj=80`)、`#26 shift_handover_chain` (`n_min=10, max_avg_inj=0`) 契约及 `keep/tune/wire/demote_or_retire` 矩阵；零表/零 SPI/零新工具 | 🔄 **进行中**（规格已落盘） |
| **M-W6.2 4 项 `harmful` 止血与误判修复** | 压降注入预算、收敛 `budget_guard`、补齐 `failure_taxonomy` | `aopcc_recovery` & `loop_breaker` 注入 `< 200 tok/次`；`budget_guard` 重复 `ask` 按 epoch 限流收敛；`failure_taxonomy` `other <= 18%`（硬门 `< 25%`）；止住 `aopcc_recovery` `-60%` 慢漂移 | ⏳ 待实施 |
| **M-W6.3 热路径神经总线与 Saga/回执闭环** | 接通 9 个 `uninstrumented` 特征并实现 `work_receipt` 自动核验 | `reflex_activation_bus` 接入 `PreInvocation` / `PostInvocation` / `Stop` / `SessionClose`；多文件编辑登记隐式 Saga；自动核验推进 `verified > 0` 并 100% 拦截篡改 | ⏳ 待实施 |
| **M-W6.4 A2A-Lite 班次交接与全量验收** | 落地 `card` / `shift-dispatch` / `shift-complete` 与回归测试 | 在既有 `body` CLI 组内闭环名片导出、幂等派单、栅栏锁校验与回执结算（`max_avg_inj=0`）；`tests/rfc37_wave6_reflex_and_shift_closure.rs` 与 `make quality-gate` 全绿 | ⏳ 待实施 |

---

## 十三、Wave 7（方案 A）：可信底盘紧急止血包（`2027-01-01` 启动 · 13 项修复）

> 来源：基于 `main@318e32e` 全栈盲测实证审计（G1 安全硬门禁 + G2 运行时与状态完整性紧急止血）。
> 硬约束：0 新表（33）、0 新顶层 MCP 工具（47，`core` 冻结，`dev`/`ops <= 4075 B`）、0 新顶层 CLI 组（34）、单文件生产代码 `<= 1000L`、`src/hooks/shell_guard*.rs` 总行数 `<= 3500L`（当前 `3472L`）、生产零 `.unwrap`/`.expect`、核心目录零 `let _ =`、零宿主机外层 Hook 触发审批字面量。

| 检查点 | 覆盖缺陷 | 关键交付与退出门 | 状态 |
|---|---|---|---|
| **W7-A1 安全边界与污点阻断加固** | `P0-3`（`shell_guard` 7 类漏拦 + `B11`/`X1` 误杀 + `shim` SQL 对齐）、`P0-4`（CaMeL 外部 MCP/日志/凭据污点源 + 双标签硬 `deny`） | 新建 `src/hooks/destructive_sql_script.rs` (545L)；最小委托接入 `shell_guard*.rs` (**3497/3500L**) / `shell_shim_net_sql.rs`；加固 `session_taint.rs` (947L prod) + `bridge_tool.rs`；`wave7_shell_and_taint_hardening` (5/5)、`shell_guard_*` (30/30)、`shell_shim_integration` (6/6)、`lib` (14/14) 及 `code_hygiene.py` 全绿 | ✅ 已完成 |
| **W7-A2 企业治理与鉴权防伪加固** | `P0-1`（Saga 真实补偿 / Fail-Closed）、`P0-5`（审批 SoD 与防 Agent 伪造）、`G1-P1a`（PG 报错脱敏 + 5s 超时）、`G1-P1b`（IM 白名单前置防投毒）、`G1-P1c`（REST 严格 `Bearer `） | 加固 `saga_lifecycle.rs`、`body_enterprise.rs`、`body.rs`、`body_state_handlers.rs`、`approval.rs` (939L)、`enterprise_endpoints.rs`、`parity_api/mod.rs`、`server.rs`、`connection.rs`、`im_gateway.rs`、`pg_provider/mod.rs`；`wave7_governance_and_auth_hardening` (8/8)、`cli_approval_and_guards_e2e` (3/3)、`web_full_e2e` (10/10)、`test_web_dashboard` (3/3)、`oidc_sso_auth_e2e` (1/1)、`lib` (19/19) 及 `code_hygiene.py` 全绿 | ✅ 已完成 |
| **W7-A3 HA、守护、蒸馏、审计与存储并发加固** | `P0-2`（HA 同机双主修复 + Daemon 心跳）、`G2-P1a`（Daemon 单实例 `flock`）、`G2-P1b`（`distill --kind auto` 保锚点）、`G2-P1c`（`audit verify` 缺失 Fail-Closed）、`G2-P1d`（SQLite 未来版本拒降级）、`G2-P1e`（`extract_fact_subject` 消误冲突） | 加固 `ha.rs` (958L)、`ops.rs`、`daemon/mod.rs`、`distill.rs` (970L)、`distill_profiles.rs`、`audit/chain.rs`、`sqlite_provider/{mod,schema_reconcile}.rs`、`memory/mod.rs`；`wave7_runtime_resilience_hardening` (7/7)、`cluster_ha_failover_e2e` (1/1)、`schema_migration_regression` (20/20)、`wave2_storage_lock_regressions` (6/6)、`lib` (199/199) 及 `code_hygiene.py` 全绿 | ✅ 已完成 |
| **W7-A4 一等公民同步、全门禁验收与实证复测** | 16 类一等公民同步、`quality-gate`、`cargo test --workspace`、`verify_webui_e2e`、`verify-decks`、`release` 编译与 `/root/new/tmp/ab_wave7_verify` 实证复测 | 全量工作区 **`65` 套件 / `1694` 用例 (`1688 passed / 0 failed / 6 ignored`)**；`make quality-gate` 100% 全绿（`shell_guard*.rs 3497/3500L`、`let _ = 11/15`、`clippy -D warnings` 0 警告、`check-distributions 3/3`、`verify-doc-flags 20/370/671`）；`verify-decks 17/17` 全绿；`verify_webui_e2e.py --mode both` `18/18` × 2 全绿；`cargo build --locked --release` 通过；`target/release/agent-body` 沙箱实证 **12/12 项现场复测通过**（含 P0-5 集成套件 `8/8` + `3/3`），临时产物与残留进程清零 | ✅ 已完成 |

---

## 十四、Wave 8（方案 B）：企业生产就绪版 — 脱敏瘦身、诚实账本与全栈契约收敛（`2027-01-01` 启动 · G3 + G4 + G5）

> 来源：基于 `agent_body_production_empirical_audit_v2.md` §5.1–5.2（方案 B：G3 统一脱敏/1.75GB 瘦身/完整冷备恢复/插件卫生/SeekDB Fail-Closed/Handoff 实证化 + G4 CEO ROI/HR PIP/Issue Flywheel v2 去水分 + G5 MCP/REST/WebUI 契约与确定性小缺陷）。
> 硬约束：0 新表（`33 = 27 + 6 FTS5`）、0 新顶层 MCP 工具（`47`，`core < 4096 B`，4 领域工具 `dev`/`ops <= 4075 B`）、0 新顶层 CLI 组（`34`，仅既有 `storage` 子命令增加 `restore`）、单文件生产代码 `<= 1000L`、`shell_guard*.rs <= 3500L`、`let _ = <= 15`、生产零新增 `.unwrap`/`.expect`、不回滚 Wave 7 改动、不执行 `git commit`/`push`。

| 检查点 | 覆盖缺陷 | 关键交付与退出门 | 状态 |
|---|---|---|---|
| **W8-B1 统一脱敏、存储瘦身、冷备恢复与插件卫生 (G3)** | G3-1 手机号/工单号/绝对路径/客户代号统一脱敏；G3-2 移除重复索引 + `siem_outbox` 裁剪 + 临时目录忽略 + `storage compact`；G3-3 `storage export` 伴随审计链与 `storage restore`；G3-4 `fde_plugin.v1` `env_clear` + 只读守卫；G3-5 SeekDB/PG `fallback_to_sqlite=false` Fail-Closed；G3-6 `body handoff` Git 脏文件实证与危险提示拦截 | `src/scanner/redactor.rs`、`src/ecosystem/role_pack_sanitize.rs`、`src/feedback/issue_flywheel/privacy.rs`、`src/storage/schema.sql`、`schema_reconcile.rs`、`event_archive.rs`、`cold_export.rs`、`ops_storage.rs`、`role_pack_plugin.rs`、`memory_core.rs`、`continuity.rs` + `tests/wave8_privacy_storage_and_plugin.rs` (6/6)、`fde_role_pack_m3_flywheel_and_scorecard` (8/8)、`schema_migration_regression` (20/20)、`storage_spi_contract` (10/10)、相关 `lib` 测试 (44/44) 与 `code_hygiene.py` 全绿 | ✅ 已完成 |
| **W8-B2 诚实经营账本、HR PIP 闭环与 Issue 飞轮 v2 (G4)** | G4-1 CEO ROI 区分实测/估算、扣除复核/返工开销、0 工具空工单禁算虚高 ROI；G4-2 HR `pip-start` 自动联动 `pip_restricted` + `vetoed_or_pip_count` + `pip-status` 影子红线 + 空库覆盖率诚实；G4-3 RFC 41 `signals_v2` 全局分母修复 + 预期安全拦截豁免 + `/metrics` 空指标族与有界聚合 | `src/body/employee_exec.rs`、`employee_hr_ops.rs`、`src/feedback/issue_flywheel/{signals_v2,mod}.rs`、`src/body/perf/metrics_export.rs`、`src/web/assets/js/16_workforce_personas.js` + `tests/wave8_economics_hr_and_flywheel.rs` (4/4)、相关 `lib` 测试 (13/13) 与 `code_hygiene.py` 全绿 | ✅ 已完成 |
| **W8-B3 MCP/REST/WebUI 契约与确定性修复 (G5)** | G5-1 `approval_request` 参数映射/TTL、`body_session_close({})` 默认安全预览、`47/47` MCP `annotations`（独立 `mcp_annotations.rs`）、Gateway 蒸馏落盘指针、`body_fact_query` 延迟；G5-2 REST 错误信封统一 + 兼容别名 + 严格 CSP 响应头（外部 `/theme-init.js`） + WebUI 空库 `0×401` + `1280×800` 顶栏不截断 + HITL 四要素与二次确认；G5-3 `links audit` 与 `src/links/mod.rs` 写入侧裸相对断链检出 + `role diff` SOP 正文 + `role doctor` 退出码 | `src/api/mcp_annotations.rs`、`mcp_schemas.rs`、`body_state_handlers.rs`、`infra_handlers.rs`、`policy.rs`、`trajectory_distill.rs`、`src/web/http.rs`、`server.rs`、`assets/{mod.rs,index.html,style.css}`、`12_workforce_fleet.js`、`17_issue_flywheel.js`、`03_locks_eco_gov.js`、`src/links/{mod,audit}.rs`、`role_pack_workbench.rs` + `mcp_all_tools_e2e` (9/9)、`wave8_contracts_mcp_rest_and_ux` (5/5，移除掩盖性回退断言)、`web_full_e2e` (10/10)、`mcp_schemas` (8/8)、`links::tests` (10/10)；实测 wire UTF-8 字节：`core=4024 B < 4096 B`，`dev`/`ops` 4 领域工具 max `3913 B`/`4063 B <= 4075 B` | ✅ 已完成 |
| **W8-B4 一等公民同步、胶片重编、全门禁与沙盒实证** | C01–C16 文档同步、`Dockerfile` `--locked`/产物拷贝、动态演说胶片重编、`quality-gate`、`cargo test --workspace`、`check-extensions`、`verify_webui_e2e --mode both`、`release` 编译与 `/root/new/tmp/ab_wave8_verify` 12 项黑盒复测（复测实证并修复 `src/links/mod.rs:196` 裸相对断链漏采 bug） | `make quality-gate` 全绿（含 `lint-strict`、`verify-tooling`、`distributions` 3/3）、`cargo test --workspace` 93 suites / 1710 tests（修复 `sovereign_ledger.rs` 断言后 1704 passed / 0 failed / 6 ignored；`links/mod.rs` 修复后复跑 `links::tests` 10/10、`wave8_contracts_mcp_rest_and_ux` 5/5、`lint-strict`、`code_hygiene` 全绿）、`make check-extensions` 全绿、`make verify-decks` 17/17 PASS、`verify_webui_e2e --mode both` 18/18×2 零 Console/JS/HTTP 报错、`cargo build --locked --release` + `/root/new/tmp/ab_wave8_verify` 12/12 黑盒实证 PASS、临时产物与残留进程清零 | ✅ 已完成 |

---

## 十五、Wave 9（单机收口 + 结构减压 + `v1.7.0` 封版 · `2027-01-01`）

> 硬约束：0 新表（`33`）、0 新核心 SPI（`66`）、0 新顶层 MCP 工具（`47`）、0 新顶层 CLI 组（`34`）、单文件生产代码 `<= 1000L`、`shell_guard*.rs <= 3500L`（实测 `2991L`）、`let _ = <= 15`（`11/15`）、生产代码零新增 `.unwrap()`/`.expect()`。

| 检查点 | 关键交付 | 验证证据 | 状态 |
|---|---|---|---|
| **W9-1 记忆冲突检出与高危经验风险标注** | `contradiction.rs` 增补 CJK/英文运维主实体赋值与 IPv4 冲突检测（保留跨环境/主从/迁移句防误报）；`intake.rs` 新增零 Token `detect_unverified_destructive_patterns`（含同子句禁令豁免）；无 `evidence_refs` 自动打标 `risk:unverified_destructive`、`trust_level="low"`、封顶 `0.45`、审计 `memory.risk.flagged`、`memory add`/`search` 显式告警 | `cargo test --lib memory::` (`134/134`)、`wave9_memory_conflict_and_risk_guard` (`6/6`) | ✅ 已完成 |
| **W9-2 运行时真探活、僵尸锁回收与默认签名 `init`** | `Storage::health_probe()` SQLite `SELECT 1` 接入 `/healthz` & `/readyz`（失败返回 HTTP `503` + `"storage":"error"`）；`platform` 新增 `is_pid_alive`/`local_hostname`，`coordination` 自动注入 `holder_host`、安全回收本地僵尸锁（严禁误回收远端锁）并新增 `reap_zombie_locks()`；全新 `init` 默认写入 `[identity] sign = true` 并预初始化签名密钥；`continuity.rs` 为 `active_files` 补齐轻量不安全路径提示 | `coordination::` (`33/33`)、`web::` (`77/77`)、`wave9_runtime_probes_locks_and_signing` (`8/8`) | ✅ 已完成 |
| **W9-3 结构拆解与卫生减压** | `src/links/mod.rs` 拆解出 `src/links/extract.rs`（`mod.rs` 生产代码 `990L → 355L`，消除 7 处重复 `LinkRecord` 构建）；`src/hooks/shell_guard*.rs` 真实去重表驱动瘦身 **`3497L → 2993L`**（净减 `504L`，零改名、零规则削弱），迁出 29L pub 单测至 `tests/shell_guard_ports_unit.rs` | `code_hygiene.py --check` & `--lint-panic` PASS、`links::` (`25/25`)、`hooks::` (`293/293`)、`wave7_shell_and_taint_hardening` (`5/5`)、`wave8_contracts_mcp_rest_and_ux` (`5/5`)、`shell_guard_*` (`31/31`) | ✅ 已完成 |
| **W9-4 `v1.7.0` 封版、全门禁与宿主机升级压缩** | 版本号升至 `1.7.0`、新建 `docs/releases/v1.7.0.md`、重建演说包、全门禁与 Release 沙盒黑盒实测、宿主机冷备 + `/usr/local/bin/agent-body` 原子升级 + `storage compact` 真实压缩 | `make quality-gate` / `check-extensions` / `verify-decks` (`17/17`) / `verify_webui_e2e --mode both` (`18/18×2`) 全绿；`cargo test --locked --workspace` **96 套 / 1724 例（`1718 passed / 0 failed / 6 ignored`）**；沙盒 5 项全过；宿主机 `body.db` 压缩 `1673.85 → 1544.62 MiB`（回收 `135,499,776 B` / `59.305s`），`/healthz` `200` + `"storage":"ok"`，`audit verify` 完整（`10205` 条），RSS `110.8M`（峰 `113.6M`） | ✅ 已完成 |
