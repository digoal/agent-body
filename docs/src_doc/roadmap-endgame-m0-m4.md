# Agent Body 终局路线图（M0–M4）

> 状态：**Sprint R4-A SQLite 活体止血落地（`d6378b2` Run `47100933775` `10/10` 全绿），但随后 `e968985`（PG18 `exit 101`）与 `f6bf6a4`（`+1,345` 行非回环 WebUI 改造触发 `ubuntu-latest` `--tests` `exit 101`、取消 `macos-latest` 并跳过 4 平台制品）导致 `main` 远端 CI 连续双红；R5 深剖同步揪出 `backfill_legacy_audit` 每次 `open()` O(N) 双全表扫、`access_count` 只写不读与 macOS `libduckdb-sys` C++ 阻断，且 R4-B 架构减法（0%）、`v1.2.0-rc1` tag/release（0）与真实外部 A/B（0）仍未破零。本轮起强制执行 R5-0（CI 复绿+R4-A 尾伤闭环）→ R5-1（`rc1` Canary+Tier-1 外部 A/B）→ R5-2（R4-B 减法+M1 信任切片）三段锁门推进，继续严冻非门控扩张。**
> 立项日期：2026-12-01（Asia/Shanghai）· 最近校准：2026-12-04（`main@f6bf6a4`，第 5 轮复盘）
> 对应 ISSUE：#65
> 承接：[第 5 轮复盘](../retrospective/2026-12-04-agent-body-r5-post-r4a-ci-regression-and-subtraction-debt-review.md) · [第 4 轮复盘](../retrospective/2026-12-03-agent-body-r4-dogfooding-and-architecture-subtraction-review.md) · [第 3 轮复盘](../retrospective/2026-12-03-agent-body-r3-ci-unblock-and-release-readiness-review.md) · [第 2 轮复盘](../retrospective/2026-12-02-agent-body-r2-canary-and-gap-review.md) · [首轮终局复盘](../retrospective/2026-12-01-agent-body-endgame-review.md)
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
- [ ] **[R5 阻断 P0]** 根治 `main` 远端 CI 连续回退（Run `47132761773` `ubuntu-latest` `--tests` 失败取消 `macos-latest`、`47114328207` PG18 偶发失败），消除 Web 测试（`tests/test_web_dashboard.rs` 等）端口抢占与固定毫秒 sleep 竞态并评估平台矩阵 `fail-fast: false`，恢复连续 2 次全平台绿色与 `Build Release Artifacts`；同步补齐 macOS `libduckdb-sys` C++ SDK 路径诊断指引。

验收：P0 负测全绿；`AGENT_BODY_REQUIRE_PG=1 AGENT_BODY_REQUIRE_RELATE=1 RUST_TEST_THREADS=1 cargo test --workspace --locked` 无 skip；release benchmark 的 SLA 失败能让 CI 红。

### W5–W6：可复现构建与可信发布链

- [x] 增加 `rust-version = 1.89`（从 `1.82` 升级以消除 `rusqlite`/`libsqlite3-sys` 安全漏洞），CI/开发命令统一 `--locked`；`build.rs` 改用 `SOURCE_DATE_EPOCH`/提交时间。
- [x] systemd 改用户级非 root，补 `NoNewPrivileges`、`ProtectSystem` 等最小权限加固；安装手册同步。
- [x] release 增加同 SHA CI 成功校验与 `release` environment；只晋升已测试 artifact，不重新构建。
- [x] release 工作流生成 SBOM、keyless 签名、SLSA provenance、SHA-256，并包含四平台解包冒烟（含 macOS Intel）。
- [x] 新增 `make verify-release`，统一校验资产包、SBOM、签名文件与 smoke 结果。
- [x] **[R3 阻断 P0]** 修复 CI SBOM 生成与验签错配（[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) `Stage Cargo manifests for SBOM` 改扫独立 manifest 目录并输出 `cyclonedx-json` 完整依赖树，[`scripts/verify_release.py`](../../scripts/verify_release.py) 强制校验非空 components/packages），并将 [`Cargo.toml`](../../Cargo.toml#L3) / `schema.sql` / `index.html` / `INSTALL.md` 版本对齐至 `1.2.0-rc1`（`5d6e1aa` + GitHub Actions Run `47031916338` `10/10` 活跃 Job 全绿、5 份干净制品、0 空壳 SBOM、四平台 `--unsigned` 验签通过）。
- [ ] 在 GitHub CI/Release 实跑 4/4 平台签名与 provenance 校验（Run `47031916338` 与 `47100933775` 已完成 4/4 平台解包冒烟与无签名 SBOM 验签，`release.yml` cosign/SLSA 待 **R5-0** 恢复 CI 绿灯后于 **R5-1** 实打 `v1.2.0-rc1` tag 实跑）。
- [ ] 最终代码冻结后执行两次 clean release build 并比对 SHA-256。

验收：两次 clean build 哈希一致；失败 CI 不能发版；校验签名和 provenance 通过；4/4 平台 smoke；安装 <5 分钟。

### W7–W8：真实任务基线与 rc1 Go/No-Go

- [x] 新增 `tests/real_tasks/` 与 `scripts/real_task_eval.py`，固定 20 个任务与 2 模型 × 2 客户端 × 3 次复跑矩阵门禁（第 2 轮审计发现 17/20 题为仓库自指题且缺配对臂）。
- [x] **[R2 新增]** 重构 `tests/real_tasks/tasks.json`（自检题已降至 3/20，新增 17 题外部独立工程/DBA/研究任务），并在 `scripts/real_task_eval.py` 内置 `arm=control|treatment` 配对对比（`tests/real_tasks/test_tooling.py` 6/6 通过）。
- [ ] 记录成功率、Token、延迟、磁盘、人工纠错、返工、回滚；预注册非劣界值，样本不足只报基线。（**[R3 校准 → R5-1 执行]** `5d6e1aa` 已将默认评测账本迁至持久化路径 `~/.agent-body/eval/real_tasks` 且 `test_tooling.py` 9/9 通过，但截至 R5 真实跑测目录仍为空 `0` 份；**R5-1** 优先补齐首批 5 题 Tier-1 外部任务最小沙箱夹具并产出实跑配对基线，GA 前扩齐 20×2×2×3 全矩阵）。
- [ ] 发布 `v1.2.0-rc1` canary，完成安装、升级、回滚演练（同步补齐 `CONTRIBUTING.md`/`SECURITY.md`/`CODE_OF_CONDUCT.md` 社区治理最低基线与 `release` Environment 保护）；[发布说明草案](../releases/v1.2.0-rc1.md)已建立，待 **R5-0** CI 复绿后由 **R5-1** 立即落地。
- [ ] Go/No-Go：full gate、CI 4/4 全绿、签名验签通过、20 外部任务真实配对基线、回滚 <5 分钟全部满足才晋升；否则延期并触发止损冻结。

## 五、M1–M4 工作包

### M1：信任与身份契约（第 2 轮重校准：底座代码已在 `074ed44` 起步，但旗舰默认主路径与安全边界尚未真正闭环，故重新打开未达标项）

- [ ] **中央 PDP 全量覆盖与去自证确认**（已实现 `[policy]` 配置与 `classify_mcp_high_risk` 7 条规则、CLI/Web 审计身份域与 `HookChain` 原型；**未闭环**：废除 `policy.rs:150` 直接采信 `args.get("confirm")` 的自证确认，改为带外一次性审批凭证；将窄黑名单改为全量写操作/外部通信显式分级；补齐 `body_state` 写动作/`body_mesh_query`/`body_memory_add`/`body_session_close` 与全部 HTTP 写端点；将 `/api/v1/env/gc?apply=true` 改为 POST；`locks_api.rs` 统一走 `from_config`）。
- [ ] **Mesh SSRF、文件根白名单与协作锁强不变量**（已实现事务锁与条件删除；**未闭环**：`MeshClient::request` 补齐 peer 白名单与内网/元数据 IP 拒绝，`send_transfer` 补根目录白名单与 `canonicalize()`；`LockResult::Granted` 增加单调 `fencing_token`，规范化 `..`/symlink，层级冲突区分 `shared` 与 `exclusive`）。
- [ ] **旗舰 L2/L3 审计与写入主路径 FailClosed 单轨化**（已实现 `body-kernel` 写前 Outbox 与 60 秒 watchdog 原型，R4-A [`audit/chain.rs`](../../src/audit/chain.rs) 已踢除 `read_file`/`perf_snapshot`/`pg_tx_append` 成功态高频噪音并补齐 10 MiB/5 归档轮转；**未闭环**：① 旗舰 [`mcp_tools/mod.rs:69`](../../src/api/mcp_tools/mod.rs#L69) 仍在调用 `AuditLogger::record_best_effort`，`KernelRuntimeBridge` 仅 16 行生产代码且默认未启用，需在 **R5-2** 将 L2/L3 主路径切入 kernel Outbox；② **[R5-0 P0 尾伤]** R4-A 修复 `kernel_event_log` 断流时删掉了 [`canonical.rs:111-154`](../../src/storage/canonical.rs#L111-L154) 早退逻辑，导致每次 [`SqliteStorageProvider::open()`](../../src/storage/sqlite_provider/mod.rs#L37) -> [`assets.rs:187`](../../src/storage/sqlite_provider/assets.rs#L187) 全量拉取两表进 `HashSet`，须立即改为基于水位游标的 O(1) 增量追补）。
- [x] `ActionEnvelope` / `KernelEventRecord` additive 增加 `schema_version=1`，四套事件表老行回填，程序化写入/存储读取/JSON 反序列化拒绝未知版本。
- [x] 传播 `AllowWithRls` 谓词；无法约束的 Exec/Write 默认拒绝，纯目录/parity 元数据端点保持可读。
- [ ] **冻结并收敛 `StorageProvider` SPI + 架构减法与双轨收口**（截至 R5 **进度 0%**，统一排入 **R5-2**）：`spi.rs` 仍为 82 方法（硬冻结只拆不增并剥离 `Mesh`/`Bench`/`Perf` 等子 trait）；维持 R4 裁决保留 [`Cargo.toml:58`](../../Cargo.toml#L58) `duckdb` 强制依赖，但需回应 **R5 macOS `libduckdb-sys@1.20000.2` `<memory>` 编译阻断新反证**（R5-0 补 SDK 诊断指引 + 预编译优先 + 设定 30 天内 ≥2 次阻断则二审转 opt-in 的触发阀）；清理 0 消费者孤儿 `contrib/gov_placement`、冻结未接入旗舰的 9 个 `contrib/` 与 3 个瘦发行版，继续冻结 10,417 行 `src/audit/eagle/` 直至 **R5-1** 外部 A/B 证伪或证实。

### M2：记忆可信与上下文代谢（M0/M1 硬退出门通过前冻结功能扩张；R5-0 优先收口 R4-A 尾伤）

- [x] MemoryRecord v2 additive 增加 `provenance/confidence/trust_level/expires_at/last_verified_at/contradiction_refs`；老记录默认 unknown/low trust；三端 Schema/迁移与契约测试已落地。
- [ ] **写入可信分级与自动化矛盾隔离闭环 + [R4-A → R5-0 尾伤收口]**（R4-A `d6378b2` 已在 SQLite 落地 [`auto_sync.rs:160-200`](../../src/hooks/auto_sync.rs#L160-L200) 改写 `changes` 与 [`schema_reconcile.rs:449-486`](../../src/storage/sqlite_provider/schema_reconcile.rs#L449-L486) v6 老库高价值记忆升阶至 `medium`；**未闭环**：① [`sqlite_provider/memory.rs:158,186,303-320`](../../src/storage/sqlite_provider/memory.rs#L303-L320) 虽写入 `access_count`，但 [`models.rs:91-116`](../../src/storage/models.rs#L91-L116) 缺该字段、[`lifecycle.rs:91`](../../src/memory/lifecycle.rs#L91) 仍写死 `0`、[`hybrid.rs`](../../src/memory/hybrid.rs) 向量命中与 PG/DuckDB 未接通（纯读白白加写锁），需在 **R5-0** 闭环；② PG/DuckDB 缺老库信任继承对齐；③ `MemoryManager` 仍有 2 处 `list_all_memories(100_000)` 全表扫且生产 `contradiction_refs` 写入点为 0）。
- [x] 隔离区管理与过期遗忘手工/巡检接口：`body_state(action="memory_quarantine")`、`memory_trust_update` 与 `body_memory_add(expires_at)` 到期原子归档已落地。
- [ ] **[R2 新增 → R5-2 执行] 拆解 `body_state` God-Tool 瘦身 `core10`**：截至 R5 仍为 `23` 动作 / `41` 参数，且 `audit_pending_intents` 在默认构建下直接报错，需削回 ≤6 个基础动作。
- [ ] **[R4-A → R5-0 验收闭环] 活体存储瘦身与长期保留归档**（`d6378b2`/`f5cf04d`/`e968985` 已在 SQLite 落地小端 `f32` BLOB 双兼容、归档清向量、3 列 `assets_trigram_fts`、`tmp/remedy/` 64 文件封顶、`lock_wait_queue` 24h 清理与 `storage compact` CLI；**未闭环**：尚无 Linux 536 MiB 活体库实跑 `storage compact` 的前后压缩体积台账，且 PG/DuckDB 仍为 JSON 文本向量，须在 **R5-0** 补录实测压降 ≥65% 回执）。
- [ ] Token Budget、渐进工具披露、JIT Recall、事件归档/压缩；外部真实任务配对 A/B 验证达标（Token 中位降 ≥30%，成功率不降）。

### M3：生态契约

- [ ] 落地完整 Phase100.4：协议版本、兼容矩阵、一致性 kit、签名能力包、仓库外示例插件。
- [ ] 提供 3 个参考集成与 SDK 迁移指南；不做插件市场。

### M4：多 Agent 控制面

- [ ] 资源调度、配额、联邦身份、Mesh 密钥轮换/撤销、跨机租约、租户隔离。
- [ ] 以 100 并发 Agent、0 冲突、P95 锁 <10ms、审计完整重放为验收。

## 六、可执行任务规划（M0 基础已落地 + R5 当前三段推进队列）

### M0 第一批 10 个基础任务（底座已落实，未完成项已转入 R5 队列跟踪）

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

### R5 当前三段门控执行队列（Sprint R5-0 → R5-1 → R5-2）

> 止损红线：① **R5-0 未连续 2 次绿灯前，禁止合入任何非修 CI/非修 R4-A 尾伤功能 PR**；② **T7 首批外部 A/B 实测入账前，禁止解锁 M2 新特性或修改 `src/audit/eagle/` 业务逻辑**；③ **三阶段严禁在同一提交内混写**。

| 编号 | 所属阶段 | 任务与精确范围 | 退出验收标准 |
|---|---|---|---|
| **T1** | **R5-0（1–2天）** | 根治 `ubuntu-latest` `--tests` 与 PG18 脆弱性；消除 `tests/test_web_dashboard.rs`/`web_full_e2e.rs` bind-drop+固定 sleep 竞态，评估 CI 矩阵 `fail-fast: false` | Web 测试循环 20 次 `0` 失败；远端 `main` CI 连续 2 次全绿并产齐 4 平台制品 |
| **T2** | **R5-0（1–2天）** | 修复 [`canonical.rs:111-154`](../../src/storage/canonical.rs#L111-L154) `backfill_legacy_audit` 每次 `open()` O(N) 双全表扫，改为水位游标增量对账 | 1.6 万行+ DB 二次打开 O(1) 判空返回，混跑新增行仍可自动增量追补 |
| **T3** | **R5-0（1–2天）** | 闭环 `access_count`（`models.rs`+`lifecycle.rs:91`+`hybrid.rs`+PG/DuckDB，防纯读加写锁放大）并在 Linux 活体库实跑 `storage compact` 入账压缩结果 | `lifecycle` 单测覆盖热度加减分；Linux 活体库压降 ≥65% 数据写入 R6 基线 |
| **T4** | **R5-0（1–2天）** | 补全 macOS `libduckdb-sys` C++ SDK 诊断报错提示与构建说明（维持 R4 裁决 1，设 30 天 ≥2 次阻断二审触发阀）；修 `retro_snapshot.py` macOS SSL 回退 `curl` | macOS SDK 诊断清晰且 `retro_snapshot.py --github` 无 SSL 报错 |
| **T5** | **R5-1（3–5天）** | 补齐开源社区最低治理文件：`CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md` | 仓库根目录三文件就位，构建/门禁与漏洞上报通道完整 |
| **T6** | **R5-1（3–5天）** | 打通首个真实 canary：`release` environment 审查与 `v*` 保护确认后实打 `v1.2.0-rc1` tag，跑通 `release.yml` 签名/SLSA/SBOM 与 `<5m` 安装回滚演练 | `make verify-release` 带签名模式全绿，安装与回滚耗时实测 `<5 分钟` |
| **T7** | **R5-1（3–5天）** | 跑完 Tier-1 首批 5 题外部独立任务配对 A/B（沙箱夹具 + `control` vs `treatment` 真机运行）并落盘 `~/.agent-body/eval/real_tasks` | `~/.agent-body/eval/real_tasks` 存证 5 题×真模型配对原始记录与成本摘要 |
| **T8** | **R5-2（2–3周）** | 兑现 R4-B 架构减法：删 `contrib/gov_placement`、冻结 9 `contrib/`+3 发行版、拆分 `spi.rs` 辅助 trait、`body_state` 削回 ≤6 动作 | `arch-check` & `evolution-check` 更新清单零漂移，默认编译与 MCP 门面显式瘦身 |
| **T9** | **R5-2（2–3周）** | 兑现 M1 安全信任垂直切片：废除 `policy.rs:150` `args.get("confirm")` 自证确认；将 `mcp_tools/mod.rs:69` L2/L3 动作默认切入 `body-kernel` Outbox | 负测拒绝 AI 自传 `confirm: true`；模拟审计落盘失败时阻断 L2/L3 执行并可恢复无丢账 |

## 七、30 / 60 / 90 天

- **30 天**：完成 W1–W4；full gate 绿、core10 默认、CI 无 skip、P0 止血完成。
- **60 天**：完成 W5–W8；可复现构建、非 root 安装、签名发布链、20 任务基线、rc1 Go/No-Go。
- **90 天**：进入 M1；完成 PDP 威胁模型、事件 schema v1、审计 outbox、锁/Web/RLS 修复、kernel 垂直切片 ADR 与首个契约测试。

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
