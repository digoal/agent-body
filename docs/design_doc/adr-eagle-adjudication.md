# ADR: `src/audit/eagle/` 裁决决议（R6-2 T6-3 · Frozen / Opt-in Only）

- **状态**：已采纳（R6-2 Slice 3 / T6-3）
- **日期**：2026-12-06
- **关联路线**：[roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md)

## 1. 背景与客观实证

`src/audit/eagle/` 当前包含 16 个文件、约 10,419 行 Rust 代码（占本体工程显著维护面），并关联 `post_tool` Hook 异步扫描与 `rx_cache` 处方回灌通道。围绕其在真实工作流中的净收益，R4 与 R6-1 T3 留下了如下实证记录：

1. **R4 生产账本活性极低**：18 天真实宿主机运行期间，`~/.agent-body/eagle_effects.jsonl` 仅产出 **4 条**有效疗效记录。
2. **R6-1 T3 Canary 独立外部 A/B 负向信号**：5 道 Tier-1 独立沙箱任务（`code-02`、`db-02`、`ops-02`、`research-02`、`security-02`，共计 10 次真实运行，5/5 通过）中，`treatment` 组中位总 Token **变化 `+7.67%`**，未达 `-30%` 降本门限，触发止损红线 #3。
3. **默认开启的隐性成本**：此前 `[runtime].token_guard_eagle_remedy_enabled` 默认为 `true`，导致每次满足节流窗的 `post_tool` 触发子进程派生（`agent-body audit eagle remedy --conv-id <id> --apply`）并将长处方文本注入下一轮提示词，既增加进程与 I/O 开销，又反向推高 Token 消耗。

## 2. 备选方案评估

| 方案 | 优点 | 缺点 / 风险 | 结论 |
|---|---|---|---|
| **A. 维持默认开启并继续扩展特征** | 零迁移成本 | 与实证数据相悖；持续向默认会话注入未经证明有效的提示词并产生子进程噪声；维护面持续膨胀 | **否决** |
| **B. 冻结模块 + 默认关闭回灌（Opt-in）+ 设 R6-3 日落门槛** | **立即消除默认运行时热路径开销与无故 Token 膨胀**；不破坏既有 CLI/Web 8 个只读审计端点、5 个配置键名及 A/B 对照测试契约，R6-3 可继续用真实数据集验证或清退 | 短期内仍保留 16 个源码文件，待 R6-3 终裁后决定是否删除 | **采纳** |
| **C. 本次直接物理删除 `src/audit/eagle/`** | 代码量立刻减少 ~10k 行 | 需同步改写/剥离 8 个 Web Audit API、CLI 命令、5 个配置项、`04_demo_bench_audit.js` 及 6 套 `eagle_*/mechanism_experiment` 测试，且使 R6-3 无法对 Eagle 处方臂做任何复测归因 | **暂缓（作为 R6-3 日落备选）** |

## 3. 正式决议与执行边界

1. **默认运行态解耦（Opt-in Only）**：
   - 将 `[runtime].token_guard_eagle_remedy_enabled` 默认值由 `true` 改为 **`false`**（同步更新 `src/config/types.rs`、`src/config/defaults.rs`、`config.example.toml`、`docs/manual/08-web-dashboard.md`）。
   - 默认安装与日常宿主 Hook 执行 `post_tool` 时，不再派生 Eagle 处方扫描子进程，也不再向 `rx_cache` 自动注入 `eagle_remedy` 文本或自动沉淀对应记忆。
2. **代码资产冻结契约（Asset Freeze）**：
   - 自本 ADR 生效起，`src/audit/eagle/`（除安全缺陷/编译修复外）**禁止新增检测规则、处方模板、Web API 或配置项**。
   - 既有 CLI 只读诊断（`agent-body audit eagle ...`）、Web 只读工作台及随机化对照实验开关（`token_guard_eagle_remedy_enabled` / `token_guard_eagle_ab_enabled`）予以保留，以支撑 R6-3 完整矩阵复测。
3. **R6-3 / R7-2 日落退出执行（2026-12-08 已物理剥离）**：
   - 在 **R6-3 T7（20 任务 × 2 模型 × 2 客户端 × 3 轮次）** 外部评测完成后，若启用 Eagle 处方相对于关闭臂仍无法证明**统计学显著的净 Token 下降（且不降低任务成功率）**，则在后续周期中将 `src/audit/eagle/` 连同对应 Web Audit API/配置键整体剥离归档。
   - **R7-2 执行落地（R7-T4）**：已正式触发日落条款，在仓库内物理删除 `src/audit/eagle/`（16 文件）、Eagle CLI (`audit eagle *`)、8 个 `/api/v1/eagle/*` Web 端点、WebUI Eagle 面板与 JS、10 个 `token_guard_eagle_*` / `token_guard_mech_ab_*` 配置项，以及 dead A/B scaffolding（`ab_experiment.rs`、`mech_experiment.rs`、`mech_gate.rs`、`remedy_feedback.rs` 与 7 套测试文件），同步将 `src/hooks/prescription.rs` 解耦为通用 `prescription_injections.jsonl`。
