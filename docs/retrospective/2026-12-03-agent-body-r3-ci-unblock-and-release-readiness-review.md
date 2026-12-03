# Agent Body 第三轮复盘：CI 全线解封后的发版排雷与实证收敛

> 日期：2026-12-03（Asia/Shanghai）
> 基线：`main@d15504e` · `Cargo.toml` 版本 `1.1.0` · Git Tags `0` · GitHub Releases `0`
> 对比起点：第 2 轮复盘 [2026-12-02-agent-body-r2-canary-and-gap-review.md](2026-12-02-agent-body-r2-canary-and-gap-review.md)（基线 `1cdb416`）
> 增量规模：`1cdb416..d15504e` 共 7 个提交（`634edb0`、`3f6697d`、`0bc6341`、`e38f8b8`、`3b02ec7`、`654fb71`、`d15504e`），`39 files changed, +3,665 / -693 lines`
> 范围：M0 发布就绪度与 CI/Release 全链路穿透、真实外部任务评测准备度、R2 冻结红线遵守审计与下阶段拍板路线图
> 状态：**已激活（同步校准活跃路线图 `roadmap-endgame-m0-m4.md`）**
> 验收口径：必须如实回答三件事——① R2 定下的 Sprint R2-A 止血与 M1/M2 冻结铁律到底兑现了几分；② GitHub CI 10/10 全绿之后，立刻对 `d15504e` 打 `v1.2.0-rc1` tag 能不能真放出包来、还藏着什么地雷；③ 怎样以最小代价完成 M0 终结收官、不重蹈“大跃进与空转”覆辙。

---

## 1. 执行摘要与核心判断

从昨天（`1cdb416`）到今天（`d15504e`），项目打了一场非常干净、极其克制的翻身仗：**R2 定的“阶段门控铁律”这次真守住了。** 7 个提交里没有夹带任何 M1/M2/M3 新功能代码，[Cargo.toml](../../Cargo.toml) 与 `StorageProvider` SPI（稳定在 82 方法）零膨胀；团队一锤一锤把 RustSec 漏洞、MSRV 1.89 升级、ARM64 Clippy、无 HOME 测试、macOS `W1` 子进程探针超时、Linux 集成测试静态链接 DuckDB 导致的 OOM `exit code 143` 以及无库环境下 PG 锁测试 panic 全部拔除。2026-12-03 10:33:09 UTC+8，GitHub Actions **Run `47014694363`**（`d15504e`）首次拿下 **`10/10` 活跃 Job 全绿**（`Relate live integration` 按设计 `skipped`），并第一次真正产出且冒烟通过了四平台发布包与 9 份 CI 制品。本地开发机也终于补上了 `/root/.cargo/bin/cargo-clippy`，消除了 R2 指出的本地 clippy 假绿缺口。

**但“CI 绿了”不等于“Tag 一打就能安全发版”。** 顺着发布链路从 `ci.yml` 往下穿透到 `release.yml` 和 `verify_release.py` 时，我们抓出了三颗如果今天直接打 `v1.2.0-rc1` 就会当场引爆的临门地雷：

1. **R3 P0-1（Tag 必炸地雷 — SBOM 格式错配与 781B 空壳清单）**：[.github/workflows/ci.yml](../../.github/workflows/ci.yml#L223-L229) 调用 `anchore/sbom-action@v0` 扫描只放了编译后二进制、没有 `Cargo.lock` 的 `dist/` 目录，且未显式指定 `format`，默认输出 **`spdx-json`（顶层键为 `spdxVersion`）**，导致 Run `47014694363` 上传的 4 份 SBOM 只有 **781–784 bytes**（几乎没有完整 Rust 依赖树）；更致命的是 [scripts/verify_release.py](../../scripts/verify_release.py#L54-L57) 只认 CycloneDX 字段 `bomFormat` 或 `specVersion`，完全不认 `spdxVersion`，而 [tests/real_tasks/test_tooling.py](../../tests/real_tasks/test_tooling.py#L187) 用伪造的 `{"bomFormat": "CycloneDX"}` mock 掩盖了这个错配。如果现在直接给 `d15504e` 打 `v1.2.0-rc1` tag，[.github/workflows/release.yml](../../.github/workflows/release.yml#L66) 第一步 `verify_release.py --dist dist --unsigned` 就会直接报错退出。
2. **R3 P0-2（`1.1.0` 版本漂移与 `release.yml` 零实跑盲区）**：[Cargo.toml](../../Cargo.toml#L3) 仍写着 `1.1.0`，[scripts/citizen_sync.py](../../scripts/citizen_sync.py#L171) 仍绑定 `v1.1.0.md`。如果顶着 `1.1.0` 去发 `v1.2.0-rc1`，压缩包里的 `./agent-body --version` 会打出 `1.1.0`。且修复 SBOM 与版本号必会产生新 commit SHA，按 [release.yml](../../.github/workflows/release.yml#L27-L39) 的同 SHA 门禁规则，必须重新跑绿一轮 `main` CI 才能触发发版，届时还将首次接受 `release` Environment 保护、cosign 无密钥签名与 SLSA provenance 验签的真机大考。
3. **R3 P0-3（20 题真实评测集已外部化，但仍是 0 实跑且缺靶场夹具）**：`0bc6341` 成功把 [tests/real_tasks/tasks.json](../../tests/real_tasks/tasks.json) 的自指题目从 `17/20` 压到 **`3/20`**，也在 [scripts/real_task_eval.py](../../scripts/real_task_eval.py) 内置了 `--paired`（`control` vs `treatment`）对照口径，`make verify-tooling` 6/6 全过；但落盘的真实跑分仍为 **0 条**。那 17 道外部题目前只是一纸 Prompt，缺乏独立可复现的小仓与测试靶场，而且 [scripts/real_task_eval.py](../../scripts/real_task_eval.py#L19) 默认把评测结果存在临时目录下的子目录里，随时有被系统清理脚本误删的风险。

**概率性判断（未来 90 天推演）**：
- **成立前提**：GitHub 当前保持 `16 stars / 3 forks / 0 open_issues / 0 releases`（2026-12-03 11:24 CST）；Run `47014694363` 已回写四平台完整 Cargo Cache，后续同结构改动重跑 `main` CI 耗时将明显低于首次冷编译；M1/M2 原有安全债务在 R2 已完成全景定位，当前无外部重大架构突变。
- **判断 A（置信度 75%–85%）**：如果立刻用一个极小 PR 只做两件事——修好 SBOM 扫描 `Cargo.lock`/格式对齐与非 mock 验签、把版本号与发布账本对齐 `1.2.0-rc.1`（同时把真实评测默认目录迁出临时目录），跑绿 `main` CI 后真实打出 `v1.2.0-rc1` 验证 `release.yml` 全链（发布说明如实标明“A/B 待实跑”），随后再用签名后的 rc1 包先跑通 Tier-1 小样本配对 A/B（例如 6–10 题 × 1 模型 × 2 客户端）过一遍核心价值止损线，项目将在 2 周内彻底跨过 M0 进入 M1 安全真闭环，90 天内拿到首批第三方安装反馈与可核查的外部 ROI 数据。
- **判断 B（反证与拖延风险 >65%）**：如果因为“还没攒够 `20×2×2×3×2 = 240` 次真实 A/B 记录”而继续无限期卡住 `v1.2.0-rc1` 发版，或者在没有修掉 SBOM 与版本对齐前匆忙打 tag，结果要么是 tag 发版现场红灯挫伤信心，要么是 M0 继续无限期悬空、迟迟无法进入 M1 封堵 `args.confirm` 自证审批与 Mesh SSRF 等 P0 安全硬伤。

---

## 2. 上轮承诺兑现审计（Round 2 -> Round 3 Delta Audit）

逐条核查 R2 复盘定下的 Sprint R2-A 任务清单与阶段门控铁律在 `1cdb416..d15504e` 期间的真实落地成色：

| R2 承诺 / 铁律 | R3 实证定性 | 代码与运行事实（`file:line` / Run） |
|---|---|---|
| 修复 RustSec 与 ARM quality-gate 红灯，打通 CI 四平台制品 | **真闭环（Default CI Verified）** | `3f6697d` 清理 RustSec 公告并升 MSRV 到 `1.89`；`e38f8b8`、`654fb71`、`d15504e` 逐一清除 ARM64 Clippy、无 HOME 测试、macOS `W1` 超时、Linux 静态链接 DuckDB OOM (`143`) 与无 PG 锁测试 panic。Run `47014694363` 实现 **10/10 活跃 Job 全绿**并上传 4 平台压缩包 + 4 份 SBOM + benchmark 报告（9 份制品）。 |
| 本地与 CI 门禁对齐（补齐 `clippy` 与 `cargo-audit`） | **大部分闭环（缺本机 `cargo-audit`）** | `/root/.cargo/bin/cargo-clippy` 已就位，本地 `make lint-strict` 不再静默跳过 Clippy；本机仍未装 `cargo-audit`（CI 侧已由 `taiki-e/install-action@v2` 绿灯兜底）。 |
| 重构 20 题外部真实任务并内置 `control/treatment` 配对臂 | **套件与脚本真闭环，实跑仍为 0** | `0bc6341` 将 [tasks.json](../../tests/real_tasks/tasks.json) 自指题降至 **3/20**（`code-01`、`research-01`、`security-01`），[real_task_eval.py](../../scripts/real_task_eval.py) 已内置 `--arm control|treatment` 与 `--paired` 校验，[test_tooling.py](../../tests/real_tasks/test_tooling.py) 6/6 全绿；但实际运行记录仍为 **0 条**，且 17 题外部任务尚无实操靶场夹具。 |
| 明确 Relate 策略、对齐版本号并放出可验签 `v1.2.0-rc1` | **受阻（揭露出新 P0 地雷）** | Run `47014694363` 中 Relate 按预期 `skipped`；但 `Cargo.toml:3` 仍为 `1.1.0`，`0` tag / `0` release；更深一层发现了 SBOM 格式与 `verify_release.py` 错配的 P0 阻断，[release.yml](../../.github/workflows/release.yml) 仍 **0 次实跑**，两次 clean build SHA-256 一致校验待冻结后实跑。 |
| 阶段门控铁律：冻结 M1/M2 新扩张，禁止混合大提交 | **严格遵守（100% 守住红线）** | `1cdb416..d15504e` 的 7 个提交高度聚焦 CI、评测与文档维护：`spi_methods` 停留在 **82**，`body_state` 停留在 **23 actions / 41 params**，未向 M1/M2/M3 提前偷跑新功能。 |

---

## 3. 以终为始：终局假设校验与 M0->M1 切换判断

R2 确立的产品终局定位——**跨客户端、确定性优先的宿主机运行时控制面（Host Control Plane）**，及其依赖的三条核心假设（H1 多终端异构并存、H2 本地与企业数据库防误操作/合规诉求、H3 控制面轻量零强依赖可落地）在本周期没有任何动摇信号。

真正发生变化的是**主要矛盾的位置**：
- R1 时，主要矛盾是“功能堆太多但没冻结核心、没安全底座”；
- R2 时，主要矛盾是“CI 红灯卡死发布链 + 虚标完成度掩盖真风险”；
- 到了 **R3（今天）**，随着 CI 首次跨平台全绿，最硬的编译与测试地基已经踩实，主要矛盾收敛成一件非常具体的事——**打通“代码绿灯 -> 真正可验签的 `v1.2.0-rc1` 安装包 -> 首个外部真实任务配对基线”的最后 1 公里，并且不让 M0 拖死 M1 的安全封堵。**

这就牵出一个产品与工程治理上的关键边界：必须把 **`v1.2.0-rc1`（Canary 验证版）** 和 **`v1.2.0` GA** 的退出门槛理顺。让一个还没有外发签名包的产品在封闭实验室里先把 240 次人工配对评测全部憋完再发 Canary，本末倒置；更合理的物理顺序是：**先用最小补丁清掉 SBOM 与版本号两颗硬地雷并实打 `v1.2.0-rc1`（验证 `release.yml` 签名/provenance/安装/回滚真闭环，发布说明如实写明“外部 A/B 待采集”），随即直接拿签名落盘的 Canary 二进制去跑分层真实任务 A/B。** 同时对产品诚实性守住一条底线：只要 `policy.rs:150` 还允许 LLM 自填 `confirm=true`、Mesh 缺 SSRF 白名单、`core` 的 `body_state` 还裹着 23 个动作，对外口径就只能是 **“M0 Canary（受控试用）”，绝不能提前包装成“M1 可信生产版本”**。

---

## 4. 四视角深剖与问题总账（P0 / P1 / P2）

站在 CEO、产品经理、架构师、开发者四个维度联合审视当前状态，可以一眼看穿“绿灯表象之下”还剩哪些真正咬人的问题：

- **CEO 视角**：过去两天团队证明了一件事——只要收住扩面冲动、聚焦单个瓶颈打穿，10/10 CI 绿灯是完全能打下来的。但现在 `releases=0` 依然挂零。商业和开源传播上最怕“在 98 米处反复擦跑道，就是不撞线”。现在距离第一个外部可安装、可验签的 Canary 只差一个修 SBOM 和对齐版本号的小 PR，必须果断撞线；然后再拿真实数据校验值不值得继续加码（止损线 2）。
- **产品经理视角**：用户真正拿到 `v1.2.0-rc1` 时，第一感知是“安装是否 <5 分钟、工具列表是不是干净的 10 个核心工具、出了故障能不能 5 分钟回退”。`0bc6341` 把 20 题测试题外化做得很好，但 17 题目前还停在“题目清单”阶段，没有配套沙箱仓库/SQLite-DuckDB-PG 测试夹具，谁去跑这 240 轮都会觉得重、都会拖延。必须先补小巧可一键复现的沙箱靶场，先跑轻量 Tier-1 配对样本拿到真数字。
- **架构师视角**：值得肯定的是本周期全面守住了 SPI 冻结（82 方法未增）与微内核不混写的纪律；但从发布供应链视角看，`anchore/sbom-action@v0` 对着静态编译二进制目录 `dist/` 扫描，产出的 781 字节 SBOM 本质上是一张**空壳清单**（几乎丢光了 `Cargo.lock` 里的 Rust/C 传递依赖，如 `rusqlite`、`duckdb`、`tokio`、`postgres`），无法真正支撑企业用户做后续漏洞追溯——“形式上有文件、实质上无依赖信息”正是典型的新型假闭环，必须切到对准仓库源码/`Cargo.lock` 扫描并统一格式校验。另外别忘了 `release.yml` 与 `verify_release.py` 这对搭档在测试里只测了 mock JSON，没有端到端真实 Syft 输出回归测试，这才让“SPDX vs CycloneDX 错配”一路潜伏到今天。
- **开发者视角**：除了新揪出的三颗 M0 发版前 P0 地雷，R2 审计出来的 M1/M2 P0/P1 安全与结构欠账全部按阶段门控冻结在原位、一项未消（也不应在 M0 收官前偷做，但必须清清楚楚挂在账上防止遗忘）。

### 4.1 优先级问题总账（附 `file:line` 与 Run 实证）

| 编号 | 阶段 | 级别 | 问题与源码/运行证据 | 真实影响与风险 |
|---|---|---|---|---|
| **R3-P0-1** | **M0 收官** | **P0** | **SBOM 格式错配 + 空壳 781B 制品，直接导致 `release.yml` 必败**。<br>证据：[ci.yml:223-229](../../.github/workflows/ci.yml#L223-L229) 未指定 `format` 且 `path: dist/`（仅含编译后二进制），Run `47014694363` 产出的 4 份 SBOM 仅 `781–784 bytes`（默认 SPDX JSON，`spdxVersion`）；而 [verify_release.py:54-57](../../scripts/verify_release.py#L54-L57) 只检查 `bomFormat` 或 `specVersion`；[test_tooling.py:187](../../tests/real_tasks/test_tooling.py#L187) 用 `{"bomFormat": "CycloneDX"}` mock 掩盖错配；[release.yml:66](../../.github/workflows/release.yml#L66) 第一步就调用 `verify_release.py --unsigned`。 | 现在对 `d15504e` 打任何 `v*` tag，Release 工作流都会在下载制品后当场失败，且产出 SBOM 缺少 `Cargo.lock` 依赖明细，失去安全审计意义。 |
| **R3-P0-2** | **M0 收官** | **P0** | **版本号仍停留在 `1.1.0`，且 `release.yml` 全链尚未真机实跑**。<br>证据：[Cargo.toml:3](../../Cargo.toml#L3) 为 `version = "1.1.0"`；[citizen_sync.py:171,357](../../scripts/citizen_sync.py#L171) 绑定 `v1.1.0.md`；[release.yml:27-120](../../.github/workflows/release.yml#L27-L120) 包含同 SHA 门禁、`release` Environment、cosign 签名、SLSA provenance 与 `gh attestation verify`，但仓库当前 `0` tags / `0` releases；两次 clean build SHA-256 尚未实测比对。 | 直接发 `v1.2.0-rc1` 会出现压缩包与二进制 `--version` 自报 `1.1.0` 的口径分裂；修改版本号后必须重跑一次绿灯 CI 才能走通同 SHA 晋级，且签名/provenance 权限与环境配置未经过实战校验。 |
| **R3-P0-3** | **M0 收官** | **P0** | **真实外部任务 A/B 仍为 0 实跑、缺可复现靶场夹具且默认账本在易失路径**。<br>证据：`tests/real_tasks/tasks.json` 已降自指至 `3/20`，`real_task_eval.py` 已带 `--paired`，但 `retro_snapshot.py` 实测 `Eval run files: 0 (dir exists: False)`；17 道外部题尚无预设最小测试工程/库表夹具；[real_task_eval.py:19](../../scripts/real_task_eval.py#L19) 默认落盘 `Path.home() / "new/tmp/agent-body-real-task-eval"`，属随时可清理目录。 | 核心价值假设（Token 降本与成功率不降）至今没有外部真实证据，无法触发“止损线 2”校验；若长期把实验账本留在临时目录极易被会话清理抹掉。 |
| **R2-P0-2/3/4** | **M1 冻结待解封** | **P0** | **R2 已立账的 M1 运行时安全与双轨债务（按门控铁律冻结未改）**。<br>证据：[mcp_tools/mod.rs:69](../../src/api/mcp_tools/mod.rs#L69) 旗舰主路径仍调 `record_best_effort`；[kernel_runtime.rs:8](../../src/body/kernel_runtime.rs#L8) 仅 16 行且 `kernel-runtime` 默认未启用；[policy.rs:150,155-197](../../src/body/policy.rs#L150) 仍直接读取 `args.get("confirm")` 且仅列 7+1 分支窄匹配（R2/快照统计为 8 match arms）；`/api/v1/env/gc?apply=true` 仍为 GET 改状态；`MeshClient::request` 缺 peer/内网/元数据 IP 拦截，[mesh/mod.rs:541](../../src/mesh/mod.rs#L541) `send_transfer` 缺根目录白名单与 `canonicalize()`。 | M0 过门进入 M1 后的第一批必杀项：未封死前，绝不可对外宣称“可信生产”或开放不可信输入下的 `full` / Mesh 能力。 |
| **R2-P1-1/2/4** | **M1/M2 冻结待解封** | **P1** | **`body_state` God-Tool 膨胀、记忆免疫“无生产者”及协作锁缺 Fencing**。<br>证据：[mcp_schemas_ops.rs:423](../../src/api/mcp_schemas_ops.rs#L423) 仍维持 **23 actions / 41 params**，且未编译 `kernel-runtime` 时向 LLM 暴露会报错的 `audit_pending_intents`（[body_handlers.rs:599-616](../../src/api/mcp_tools/body_handlers.rs#L599-L616)）；[memory/mod.rs:179,196](../../src/memory/mod.rs#L179-L196) 仍存在 2 处 `list_all_memories(100_000)` 全表遍历且生产写入 `contradiction_refs` 仍为 `0`；协作锁缺单调 `fencing_token` 与 `..`/symlink 规范化。 | 增加 LLM 选择税与无效工具调用；记忆库增大后巡检退化且污染经验无法自动隔离；极端脑裂/路径别名下缺单调栅栏防覆盖。 |
| **R2-P2-1** | **M0/M3 收敛** | **P2** | **本机缺 `cargo-audit`；仓库缺失社区治理三件套；Relate 为可选扩展**。<br>证据：`command -v cargo-audit` 本机无输出；根目录缺失 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`；GitHub Run `47014694363` 中 `Relate live integration` 因无自托管 `RELATE_LIB` 保持 `skipped`。 | 本机无法离线预检 Cargo advisory；外部贡献者缺安全报告渠道；Relate 图谱后端必须在发行说明中清晰标注“实验性可选扩展”。 |

---

## 5. 终局 GAP 矩阵（R2 -> R3 动态演进）

| 维度 | 终局目标 | R2 现状（`1cdb416`） | R3 现状（`d15504e`） | 当前主要矛盾 | 填平杠杆与退出指标 |
|---|---|---|---|---|---|
| **可信分发与 CI** | 提交全绿、4 平台确定性可验签发行 | RustSec & ARM 红灯，0 tag / 0 release | CI **10/10 绿灯 + 9 制品产出**；但 SBOM 781B 错配、`Cargo.toml` 停在 `1.1.0`、`release.yml` 0 实跑 | “CI 编译冒烟通”与“Release 验签/版本口径通”还差最后 1 个极小对齐 PR | 修复 SBOM（扫源码/`Cargo.lock` + 格式校验对齐）与版本 `1.2.0-rc.1`，实打 `v1.2.0-rc1` 并过 `verify_release.py` + 两次 clean build SHA-256 比对 |
| **实证与极简心智** | 默认 10 工具锐利无噪，外部任务稳定降本 | 17/20 题目自指，0 实跑，`body_state` 23 动作 | 自指题已降至 **3/20** 且支持 `--paired`，但缺外部靶场夹具、0 实跑、`body_state` 冻结在 23 动作 | 有评测架子但无低阻力靶场，容易因“240 轮太重”拖成永久 0 实跑 | 默认账本迁出临时目录，配齐沙箱靶场，先跑 Tier-1 配对基线检验止损线 2（M2 再把 `body_state` 削到 ≤6 动作） |
| **运行时控制面（M1 冻结）** | 主路径零旁路 PDP、带外确认、写前审计 | 双轨割裂、自证 `confirm`、Mesh SSRF、SPI=82 | 按铁律**冻结无扩张**：SPI 稳在 **82**，无新增债务 | 等 M0 `v1.2.0-rc1` 撞线后立即切入 M1 单轨焊死 | 废除入参 `confirm=true`、全量写动作 PDP 覆盖、封死 Mesh SSRF 与 GET 写接口、L2/L3 切入 `body-kernel` Outbox |
| **记忆免疫与生态（M2/M3 冻结）** | 自动低信观察区、矛盾自动隔离、外部插件契约 | 无自动生产者、`100_000` 全扫、缺社区三件套 | 按铁律**冻结无扩张**：全量特征未提前偷跑 | M0/M1 未过门前坚决不碰，避免稀释主力注意力 | M2 打通自动 `contradiction_refs` 落盘与 SQL 索引查询；M3 补齐社区治理与 Phase 100.4 Conformance Kit |

---

## 6. 下一阶段拍板方案与严格门控 Roadmap

### 6.1 本轮需要创始人拍板的 2 个新决策（附多方案对比）

#### 拍板 1：M0 发版（`v1.2.0-rc1`）与 20 题全矩阵 A/B 的先后解耦顺序

| 方案 | 做法 | 优点与收益 | 缺点与风险 |
|---|---|---|---|
| **方案 A（推荐）：先最小修链发 `v1.2.0-rc1`，再用正式签名的 rc1 跑分层 A/B** | 先发 1 个极小 PR：修复 `ci.yml` SBOM 扫描源码/`Cargo.lock` 与 `verify_release.py` 兼容校验（补真实 JSON 样例单测），`Cargo.toml` 与版本同步为 `1.2.0-rc.1`，明确 `Relate` 为实验级可选扩展；重跑绿 `main` CI 后实打 `v1.2.0-rc1` 完成 `release.yml` 全链与安装/回滚演练（发布说明诚实标注“真实外部 A/B 待采集”）；紧接着用该 rc1 制品跑外部 A/B。 | ① 本周即可消除 `0 release` 零突破心理魔咒，真刀真枪验证 `release.yml`、`cosign`、SLSA 与双次 clean build；② 后续 A/B 测的是“真实发布的 rc1 制品”，样本更有说服力。 | `v1.2.0-rc1` 首发时附带的只是合成 Benchmark SLA 基线，真实外部 A/B 数据需在 rc1 后紧跟补齐（可在 rc1 Notes 与 Go/No-Go 透明区分“Canary 首发”与“GA 晋升”）。 |
| **方案 B：坚持先把 240 次真实 A/B 全部跑完才允许打 `v1.2.0-rc1` tag** | 继续维持 `0 release`，先人工完成 20 题 × 2 模型 × 2 客户端 × 3 轮 × 2 臂（240 次）测试，再修发版链与打 tag。 | 一次性同时满足全部 Go/No-Go，发布即带完整 240 次跑分。 | 240 次配对外部执行工作量极大，在没有靶场夹具的现状下极易导致 M0 无限期卡死、进而无限期推迟 M1 安全封堵。 |

**推荐结论**：选 **方案 A**。`v1.2.0-rc1` 本质就是 **Release Candidate 1（首个金丝雀候选版）**，先让供应链与签名安装底座在真实 GitHub Release 上跑通、拿到可重复安装的包，再拿这个包跑实证 A/B，既保住发布节奏又不作假口径。

#### 拍板 2：真实任务 A/B 评测如何从“0 实跑”破局（分层收敛 vs 一步到位）

| 方案 | 做法 | 优点与收益 | 缺点与风险 |
|---|---|---|---|
| **方案 A（推荐）：迁移持久路径 + 配齐最小靶场 + Tier-1/Tier-2 分层推进** | 将 `real_task_eval.py` 默认账本目录从临时目录迁到持久基准目录（或受控工作区路径）；从 17 道外部题里优先精选 6–8 题（覆盖代码修复、PG/SQLite/DuckDB 优化、运维排障、安全审计）构建可脚本初始化的最小离线靶场夹具；48 小时内跑完 **Tier-1（≥6 题 × 1 模型 × 2 客户端 × 1 轮配对）** 率先检验“止损线 2”；随后在 M0->M1 切换前后补齐 Tier-2 全矩阵（20×2×2×3）。 | 把单次启动阻力从 240 轮降到 12–16 轮，几天内就能见到第一手真实 `control` vs `treatment` Token/成功率实证，真正发挥止损线预警作用。 | Tier-1 样本量较小，统计功效不足以直接宣称 ≥30% 全面胜出，报告必须严格遵守“仅作 Canary 初步信号”口径，直到 Tier-2 跑满。 |
| **方案 B：无夹具、直接一步跑满 20×2×2×3×2 = 240 次配对任务** | 不建辅助靶场，直接按 20 题全量矩阵跨 2 模型 × 2 客户端人工逐题执行 3 遍并记录。 | 一步到位覆盖全部统计矩阵。 | 执行成本与环境漂移极高，高度依赖人工手工搭数据库与工程现场，复现性差、极易半途停摆。 |

**推荐结论**：选 **方案 A**。工程实证的原则是“可复现小样本真跑通，胜过宏大矩阵零执行”。

*(注：R2 遗留的 3 项 M1/M2 前置设计拍板——① L2 人工带外确认采用 Web 挂起审批队列还是本地 TTY/Unix Socket 守护；② `body_state` 削减后旧动作是直接从 `core` 删除还是短周期提示迁移；③ Relate 明确标为 Experimental 可选扩展——在进入 Sprint R3-B 前仍需创始人最终敲定。)*

### 6.2 严格门控执行计划（Sprint R3-A ~ R3-C）

> **铁律继续锁死**：M0 发版收官（Sprint R3-A）完成 `v1.2.0-rc1` 真上线与 Tier-1 真实外部 A/B 实跑前，**继续严禁提交任何 M1/M2/M3 功能代码**。

1. **Sprint R3-A（第 1 周：M0 终结撞线与首批真实实证）**：
   - **Step 1（极小发布修复 PR）**：
     - 修复 [.github/workflows/ci.yml](../../.github/workflows/ci.yml#L223-L229) SBOM 生成（扫描仓库源码/`Cargo.lock` 捕获完整 Rust/C 传递依赖，显式固定输出格式如 `cyclonedx-json` 或同步升级 [scripts/verify_release.py](../../scripts/verify_release.py#L52-L60) 支持实际 SBOM Schema，并在 [test_tooling.py](../../tests/real_tasks/test_tooling.py) 用贴近真实结构的样例验证、拒绝空依赖清单）；
     - 对齐 [Cargo.toml](../../Cargo.toml#L3) 至 `1.2.0-rc.1` 并同步 `citizen_sync` / 发布脚本与发布说明草案（明确 Relate 为 Experimental 可选后端）；
     - 顺手把 [scripts/real_task_eval.py](../../scripts/real_task_eval.py#L19) 默认落盘目录迁出临时目录，避免实验账本误清理；
     - 推送并验证新 SHA 在 `main` CI 10/10 全绿，执行两次 clean release build 比对 SHA-256。
   - **Step 2（真机验证 `release.yml` 与 Canary 安装回滚）**：
     - 在 GitHub 仓库完成 `release` Environment required reviewers 与 `v*` tag 保护配置；
     - 推送 `v1.2.0-rc1` tag，实跑通 [.github/workflows/release.yml](../../.github/workflows/release.yml) 全链路（同 SHA 校验、制品下载、cosign 无密钥签名、SLSA provenance、`gh attestation verify`、`make verify-release` 与 GitHub Release 发布）；
     - 在独立宿主环境实测 `<5 分钟` 安装与 `<5 分钟` 回滚。
   - **Step 3（Tier-1 外部真实 A/B 破零）**：
     - 为精选外部题配齐轻量确定性靶场脚本，使用已发布的 `v1.2.0-rc1` 跑通 Tier-1 配对记录，校验是否触及止损线 2（若中位 Token 降幅 <15% 或成功率下降 >5%，立即止步调优 `body_brief`/召回，不进 M1）。
   - **M0 硬退出门**：`v1.2.0-rc1` 在 GitHub Releases 真实可见且 `make verify-release` + `cosign` + `gh attestation verify` 全绿；双次 clean build 哈希一致；至少 1 批非合成、可复现的外部真实任务 paired A/B 账本落盘。

2. **Sprint R3-B（第 2–5 周：M1 运行时安全闭环与主路径单轨化，承接 R2-B）**：
   - 废除 [policy.rs:150](../../src/body/policy.rs#L150) 自证式 `args.get("confirm")`，上线带外审批凭证；
   - 全量写动作与外部通信纳入 PDP 显式分级，封死 GET 写接口（`/api/v1/env/gc?apply=true` 改 POST），`locks_api.rs` 统一走 `from_config`；
   - 封死 `MeshClient` peer 白名单与 SSRF、`send_transfer` 根目录白名单 + `canonicalize()`；
   - 协作锁补齐原子单调 `fencing_token`、`..`/symlink 规范化及 `shared`/`exclusive` 冲突区分；
   - 将旗舰 L2/L3 审计与写主路径切入 `body-kernel` 写前持久 Outbox（SQLite+PG 清除主路径 `record_best_effort` 依赖），继续死守 `StorageProvider` ≤82 只减不增。

3. **Sprint R3-C（第 6–10 周：M2 `core10` 瘦身、真记忆免疫与 Tier-2 全矩阵，承接 R2-C）**：
   - 把 `core` 中的 `body_state` 从 23 动作削回 ≤6 个核心状态动作，按编译 feature 动态裁掉未启用枚举；
   - 让记忆自动采集默认落 `low` 观察区，`MemoryLifecycleManager` 持久化写入 `contradiction_refs` 并自动隔离污染源，消除 `100_000` 内存全表扫；
   - 完成 7–30 天代谢压测，并用完整 `20×2×2×3×2` Tier-2 真实外部任务矩阵验证“中位 Token 降 ≥30%、成功率不降”。

### 6.3 止损触发器（维持并加严）
- **止损线 1（发布与安全红线）**：若完成小 PR 后 `v1.2.0-rc1` 的 `release.yml` 或双次 clean build 仍失败，继续无限期冻结所有特性研发；M1 安全红线（自证 `confirm`、SSRF、文件穿越）未封死前，对外严禁宣传“生产可信”。
- **止损线 2（核心价值证伪）**：Tier-1 或 Tier-2 外部配对 A/B 中，若开启 `core10` 相比对照组中位 Token 降幅 `<15%` 或任务成功率下降 `>5%`，立刻停止一切功能叠加，转向削减工具税与重修 `body_brief` / 召回质量。
- **止损线 3（双轨失控）**：Sprint R3-B 结束时若仍无法将 L2/L3 切进 `body-kernel` 或 `StorageProvider` 突破 85 方法，二选一拍板彻底单轨化，不再同时养两套引擎。

---

## 7. 实操验证账本与下轮触发条件

### 7.1 本轮实测验证记录（2026-12-03 CST，零伪造）

- **确定性全仓快照**：`python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github`（采集时间 `2026-12-03T11:24:40+08:00`），exit 0。实测 `main@d15504e`、`Cargo.toml=1.1.0`、`tags=0`、`releases=0`、`stars=16`、`forks=3`、`open_issues=0`、`modules=27`、`mcp_tools=43`（默认 `core=10`）、`cli_commands=31`、`spi_methods=82`、`tables=29`、`verified_tests=744`、`Rust=334 files / 144,172 lines`（全仓含 `tests/` 共 `366 files / 155,725 lines`）、`body_state=23 actions / 41 params`、`KernelRuntimeBridge prod=16 lines`、`tasks.json=3/20 self-referential`、`Eval run files=0`。
- **远程 GitHub Actions 实况（Run `47014694363`，`d15504e`，完成于 `2026-12-03T10:33:09+08:00`）**：`conclusion = success`，**10/10 活跃 Job 全绿**——`Supply-Chain Security Audit (RustSec)`（9s）、`PostgreSQL 18 Transactional Memory (required)`（1m56s）、`Release Benchmark & SLA Gate (required)`（3m34s）、`Build, Quality Gate & Test (ubuntu-latest)`（13m28s）、`Build, Quality Gate & Test (ubuntu-24.04-arm)`（18m15s）、`Build, Quality Gate & Test (macos-latest)`（21m17s）、`Build Release Artifacts` 4 目标（`x86_64-apple-darwin` 7m26s、`aarch64-unknown-linux-gnu` 14m41s、`aarch64-apple-darwin` 18m16s、`x86_64-unknown-linux-gnu` 22m29s），`Relate live integration` 因未配 `RELATE_LIB` 跳过；共产出 9 份 CI 制品（4 压缩包 34.6–41.0 MB + 4 份 781–784B SBOM + `release-benchmark-report`）。
- **工具链校验**：`make verify-tooling`（`2026-12-03T11:24:57+08:00`），exit 0，6/6 用例通过；确认本机已安装 `/root/.cargo/bin/cargo-clippy`，仍未安装 `cargo-audit`。
- **全量质量门禁与零改动校验**：`make quality-gate`（`evolution-check`、`citizen-audit` CC-1~CC-8、`arch-check`、`lint-panic`、`lint-hygiene`、`lint-strict` 含本机 `/root/.cargo/bin/cargo-clippy --workspace --all-targets -D warnings`、`verify-tooling` 6/6）全绿通过，退出码 0；`git status --short` 与 `git diff --stat` 确认仅修改/新增本轮 4 份复盘与路线图索引文档，零产品源码或历史档案改动。

### 7.2 下一轮（第 4 轮）复盘触发条件

满足任一条件即启动第 4 轮复盘：
- **正向里程碑触发**：`v1.2.0-rc1` 在 GitHub Releases 正式上线通过完整验签，且首批 Tier-1 外部真实任务配对 A/B 数据落盘（校验止损线 2）；
- **时间盒强触发**：距离本轮 14 天后（**2026-12-17**），无论发版与评测是否收官，强制盘点 M0 撞线与 Sprint R3-B/M1 启动实况。

---

## 8. 信源与代码索引

- 历史复盘与路线图：[2026-12-01-agent-body-endgame-review.md](2026-12-01-agent-body-endgame-review.md)、[2026-12-02-agent-body-r2-canary-and-gap-review.md](2026-12-02-agent-body-r2-canary-and-gap-review.md)、[docs/src_doc/roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md)、[docs/releases/v1.2.0-rc1.md](../releases/v1.2.0-rc1.md)
- CI / Release / 打包验签：[Cargo.toml](../../Cargo.toml#L3)、[.github/workflows/ci.yml](../../.github/workflows/ci.yml#L223-L254)、[.github/workflows/release.yml](../../.github/workflows/release.yml#L21-L120)、[scripts/verify_release.py](../../scripts/verify_release.py#L22-L73)、[scripts/package_release.py](../../scripts/package_release.py)、[scripts/citizen_sync.py](../../scripts/citizen_sync.py#L171)
- 真实任务评测：[tests/real_tasks/tasks.json](../../tests/real_tasks/tasks.json)、[scripts/real_task_eval.py](../../scripts/real_task_eval.py#L19)、[tests/real_tasks/test_tooling.py](../../tests/real_tasks/test_tooling.py#L180-L200)
- 冻结待解封的 M1/M2 核心源码：[src/api/mcp_tools/mod.rs](../../src/api/mcp_tools/mod.rs#L69)、[src/body/kernel_runtime.rs](../../src/body/kernel_runtime.rs#L8)、[src/body/policy.rs](../../src/body/policy.rs#L150-L197)、[src/api/mcp_schemas_ops.rs](../../src/api/mcp_schemas_ops.rs#L423)、[src/api/mcp_tools/body_handlers.rs](../../src/api/mcp_tools/body_handlers.rs#L599-L616)、[src/mesh/mod.rs](../../src/mesh/mod.rs#L541)、[src/memory/mod.rs](../../src/memory/mod.rs#L179-L196)
- 实时 GitHub API 状态采集（2026-12-03 10:34 & 11:24 +08:00）：`https://api.github.com/repos/digoal/agent-body`、`/actions/runs/47014694363/jobs`、`/actions/runs/47014694363/artifacts`
