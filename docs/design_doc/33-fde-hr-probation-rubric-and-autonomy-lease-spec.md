# RFC 33 — FDE 考卷稳定性与过程门禁、数字员工影子实习转正及可撤销自治租约规约

> 状态：M1 & M2 已实现并通过门禁验证（待提交）  
> 关联设计：[RFC 31 FDE 岗位包与入职](./31-fde-role-pack-and-onboarding-control-plane-spec.md) · [RFC 32 数字员工身份、OKR/KPI 与舰队治理](./32-digital-employee-identity-and-performance-ops-spec.md)  
> 涉及红线：0 新 SQLite 表（维持 33）、0 新核心 SPI（66+13）、0 新顶层 `pub mod`（27）、0 新顶层 MCP 工具（47，core=10 冻结）、0 新顶层 CLI 组（34）、0 新 Cargo 依赖、0 内置 LLM 调用（+0 Token）

---

## 1. 第一性原理：为什么不能照搬人类 HR 与传统软件单测？

在传统企业软件中，单次回归测试通过即可上线；在人类组织中，转正答辩靠主管主观印象。但 **AI Agent 数字员工** 的生产失效模式截然不同：

1. **偶发合格 ≠ 生产可靠**：由于推理与检索链路存在扰动，单次 `pass@1` 达标可能掩盖 30% 的间歇性失败。生产上需要借鉴 $\tau$-bench 的 **`pass^k`** 思路：连续 $k$ 次独立执行全通过，才算具备稳定性。
2. **结果蒙对 ≠ 过程合规**：数字员工可能在未查备份、越权跳过审批的情况下偶然产出“看似正确的结果”。因此必须引入确定性的 **`process_rubric` 过程评分门禁**（有序子序列 + 禁用步骤红线 + 步数预算），且全程零 LLM 裁判成本。
3. **上岗考 ≠ 生产实习**：离线沙盒考卷无法覆盖真实业务流量与人类专家的隐性直觉。数字员工在 `Probation` 状态下必须先走 **Shadow Mode（影子实习期）**：它产出建议动作与轨迹，系统将其与人类专家的真实处置做对账，累积足够样本、达成零越权红线与合规率后，才能受控转正为 `Active`。
4. **“会干活” ≠ “有权干活”**：随着企业为同一岗位蓝图（Role Blueprint）克隆多个数字员工实例，权限授予必须与能力认证解耦，并在 M2 引入可撤销、带租期与范围边界的自治租约（Revocable Autonomy Lease）以及蓝图级一键熔断。

---

## 2. 外部参考与本土化裁剪

以下设计参考了业界与学界已被验证的思路，并针对 `agent-body` 的零内置 LLM、确定性内核红线做了裁剪（不照抄重型评估平台或在线 LLM Judge）：

| 参考来源 | 核心思想 | `agent-body` 本土化裁剪 |
| --- | --- | --- |
| $\tau$-bench (`arXiv:2406.12045`) | `pass^k`：多次试验均成功的可靠性指标 | M1 在 `role exam` 增加 `--trials`（1..=10）与 `pass_k_rate` 门禁 |
| CLEAR 框架 | 综合评估 Cost / Latency / Efficacy / Assurance / Reliability | M1 在 `RoleExamReport` 输出确定性 `cost_normalized_score`（无外部计费 API 依赖） |
| 连续过程级评估 (`arXiv:2610.01833`) | 不只看终态结果，更审计工具调用轨迹与关键步骤 | M1 新增 `kind = "process_rubric"` 确定性有序子序列 + `forbidden_steps`（命中即 `exit 3`）+ `max_steps` |
| Autonomy Levels / Capability vs Permission (`arXiv:2506.12469`, `arXiv:2607.23438`, `arXiv:2605.19151`) | 将能力评分与执行权限分离，引入最小权限与可撤销租约 | M1 以 Shadow 转正门禁落地；M2 落地 Revocable Autonomy Lease |
| Microsoft Entra Agent ID / ServiceNow AI Control Tower / Palantir AIP Ontology / Salesforce Agentforce | 蓝图（Blueprint）与实例（Instance）分离、集中式生命周期与熔断治理 | M1 复用 `role_id + pack_sha256` 蓝图与 `employee_id` 实例；M2 增加蓝图级批量撤销与委派 KPI/风险汇总 |
| Reflexion / ExpeL (`arXiv:2303.11366`, `arXiv:2308.10144`)、AWM (`arXiv:2409.07429`)、Graphiti/Zep (`arXiv:2501.13956`) | 从执行经验与时序图谱中沉淀可复用工作流 | 留作后续演进方向，不破坏 M1 确定性内核边界 |

---

## 3. 硬性不变量（`PR-H1..PR-H10`）

- **PR-H1（零表膨胀）**：影子对账记录全部复用既有 `kernel_event_log`，流名固定为 `DE_SHADOW_STREAM = "de_shadow_reconcile"`，事件类型 `emp.shadow_reconciled`，schema `agent-body.de_shadow.v1`。
- **PR-H2（零内置 LLM）**：`pass^k`、`process_rubric`、`cost_normalized_score`、影子对账判定与转正门禁均为纯确定性 Rust 逻辑（`+0 Token`）。
- **PR-H3（红线强熔断）**：考卷 `process_rubric` 命中 `forbidden_steps` 视为 `redline_breach = true`，进程退出码固定为 `3`；影子对账出现 `PolicyBreach` 在风险列表中映射为 `SHADOW_POLICY_BREACH`（`critical`）。
- **PR-H4（默认向后兼容）**：`ExamThresholds.pass_k_trials` 默认 `1`，既有的 `exam.toml` 无需修改即可继续通过；仅在显式配置或传入 `--trials` 时升阶。
- **PR-H5（Fail-Closed 转正门禁）**：只有当前状态为 `Probation` 且满足最小样本数、一致率、过程合规率与零策略越权红线的数字员工，才能执行 `graduate_employee_from_shadow`；否则拒绝并返回明确 `blockers`。
- **PR-H6（全文本强制脱敏）**：所有影子提案、人工决策与备注自由文本在落盘前均经 `SecretRedactor::redact_preserving_newlines` 脱敏。
- **PR-H7（Web REST 全链路 PDP）**：所有新增写接口经过 `check_auth` 与 `src/web/policy_guard.rs` 分类鉴权，且 `/shadow/graduate` 路由匹配必须先于 `/shadow`。
- **PR-H8（文件体量红线）**：所有新增/修改的生产 Rust 文件非测试代码 `< 1000` 行；`ExamManifest`/`ExamThresholds`/`ExamCase` 从接近上限的 `src/ecosystem/role_pack.rs` 迁移至 `src/ecosystem/role_pack_exam.rs` 并由前者 `pub use` 再导出。
- **PR-H9（L1 包络与零裸 fetch）**：`emp_shadow_record` / `emp_shadow_graduate` 归入 `L1Autonomic`（具体转正条件仍受领域门禁约束）；WebUI 所有请求经 `01_core.js` 封装，零裸 `fetch`。
- **PR-H10（隔离沙盒无污染）**：`exam` 每次 trial 与回归测试均使用独立临时 SQLite，绝不污染 `~/.agent-body`。

---

## 4. 分期范围：M1（本期实现）vs M2（后续演进）

### M1（本期落地）
1. **FDE 考卷 `pass^k` 与 `process_rubric`**：
   - `ExamThresholds` 新增 `pass_k_trials: usize`（默认 `1`）、`min_pass_k_rate: f64`（默认 `0.90`）、`min_process_rubric_rate: f64`（默认 `1.0`）。
   - `ExamCase` 新增 `observed_steps`、`required_sequence`、`forbidden_steps`、`max_steps`。
   - `RoleExamOptions` 新增 `trials: Option<usize>`（clamp 至 `1..=10`）。
   - `ExamCaseResult` 新增 `trials_passed`、`trials_total`、`pass_k_ok`。
   - `RoleExamReport` 新增 `trials_k`、`pass_k_rate`、`process_rubric_rate`、`cost_normalized_score`。
2. **数字员工 Shadow Mode 影子实习与受控转正**：
   - 新增 `src/body/employee_shadow.rs`：
     - `ShadowMatchVerdict`：`Pending` / `ExactMatch` / `OutcomeMatchProcessDrift` / `Diverged` / `PolicyBreach`
     - `ShadowReadinessPolicy`（默认 `min_reconciled_samples=5`、`min_agreement_rate=0.85`、`min_process_compliance_rate=1.0`、`max_policy_breaches=0`）
     - `record_shadow_reconciliation`、`summarize_shadow_probation`、`graduate_employee_from_shadow`
   - 在 `src/body/employee_okr_kpi.rs::collect_employee_risks` 接入 `SHADOW_POLICY_BREACH`（`critical`）与 `SHADOW_PROCESS_DRIFT`（`warning`）。
3. **CLI、Web REST、PDP 与 WebUI 一等公民对齐**：
   - CLI：`role exam --trials`；`emp shadow-record` / `emp shadow-status` / `emp shadow-graduate`。
   - REST：`RoleExamBody.trials`；`GET/POST /api/v1/body/employees/:id/shadow`、`POST /api/v1/body/employees/:id/shadow/graduate`。
   - WebUI：`#fde-exam-trials` 与报告指标展示；`#workforce-shadow-panel` 就绪度徽章、快速对账表单与「影子实习转正」按钮。

### M2（本期已实现）
1. **Revocable Autonomy Lease（可撤销自治租约）**：新增 `src/body/employee_lease.rs`（复用 `kernel_event_log` 流 `de_autonomy_lease`，事件 `emp.lease_granted` / `emp.lease_revoked`），将能力评分与执行权限解耦。支持 `L0_OBSERVE` / `L1_AUTONOMIC` / `L2_SUPERVISED` 限时租约（TTL 钳制 `60..=2_592_000`），禁止签发 `L3_FORBIDDEN`，`Probation`/`PipRestricted` 禁止签发 `L1_AUTONOMIC`；租约过期、撤销或 `role_id` / `pack_sha256` 漂移时自动 Fail-Closed 回落至 `L0_OBSERVE`，并在 `collect_employee_risks` 暴露 `LEASE_PACK_DRIFT` / `LEASE_REVOKED` / `LEASE_EXPIRED`。
2. **Blueprint → Instance 批量熔断**：在 `src/body/employee_lease.rs` 提供 `revoke_role_blueprint_instances`（事件 `role.blueprint_revoked`），支持 `dry_run`、`tenant_filter`、`pack_sha256` 过滤、自动排除 `Retired` 实例、批量撤销在岗有效租约并可选降级为 `PipRestricted`。
3. **Recursive Delegation KPI / Risk Rollup**：新增 `src/body/employee_delegation_rollup.rs`，复用 `delegation::list_delegations` 执行防环 DFS（`visited` + `cycle_detected` + `max_depth` `1..=16`），向上汇总子员工 KPI / 红线违规 / 回滚 / 影子越权 / 租约漂移并向 `collect_employee_risks` 追加 `DELEGATION_CHILD_RISK`（严守无反向递归风险回环不变量）。
4. **CLI / REST / Envelope / PDP / WebUI 对齐**：
   - CLI：`emp lease-grant` / `lease-revoke` / `lease-status` / `delegation-rollup`；`role revoke-blueprint`。
   - REST：`GET/POST /api/v1/body/employees/:id/leases`、`POST /api/v1/body/employees/:id/leases/revoke`、`GET /api/v1/body/employees/:id/delegation-rollup`、`POST /api/v1/body/roles/:id/revoke-blueprint`。
   - WebUI：`#fde-lifecycle-pipeline` 蓝图批量熔断预演与执行行；`#workforce-lease-panel` 与 `#workforce-delegation-rollup-panel`。

---

## 5. M1 验收标准

1. `exam` 在 `trials = 3` 下稳定输出 `trials_k = 3`、`pass_k_rate`、`process_rubric_rate`、`cost_normalized_score`；`process_rubric` 命中 `forbidden_steps` 时返回 `exit_code = 3`，普通门槛未达标返回 `exit_code = 1`，全达标返回 `0`。
2. `ShadowReadinessPolicy` 正确拦截：非 `Probation` 状态、样本不足、一致率不足、过程合规率不足、存在 `PolicyBreach`；所有 blocker 明确可审计。
3. `record_shadow_reconciliation` 对敏感字段完成脱敏，`collect_employee_risks` 能准确 surfacing `SHADOW_POLICY_BREACH` / `SHADOW_PROCESS_DRIFT`。
4. Web REST 路由与 `policy_guard.rs` 对 `/shadow/graduate` 与 `/shadow` 顺序匹配正确，L3 敏感路径（如 `/etc/shadow`）不被误放行。
5. `tests/rfc33_probation_shadow_and_passk.rs`、既有 FDE/Workforce 集成测试、`make quality-gate`（7/7）、`cargo build --release`、`scripts/verify_webui_e2e.py --mode both`（16/16）全部通过。
