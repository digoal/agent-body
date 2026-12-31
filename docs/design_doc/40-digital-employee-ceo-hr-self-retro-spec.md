# RFC 40: 数字员工三角色闭环演进规范（CEO 经营账 / HR 人才漏斗与 PIP / 数字员工证据化自省）

- **状态**: Accepted / Implementing
- **日期**: 2027-01-01
- **关联 RFC**: RFC 32（DEID/KPI/OKR/Fleet）、RFC 33（Shadow/Lease/A2A-Lite）、RFC 34（Goal-Outcome/Monthly Retro/360 Review）、RFC 35（HR Adapter & IM Cards）、RFC 38（OIDC/SoD/IM Gateway/HA）、RFC 39（FDE Delivery Workbench）

---

## 1. 第一性原理与三角色诉求

数字员工在企业生产环境中是**受预算约束、有组织编制、对业务结果负责、且能持续变强的生产要素**。本 RFC 围绕三类核心角色补齐现有 RFC 32–34 之间的结构性断层：

| 角色 | 核心决策问题 | 边界内交付 | 反失真红线 |
| --- | --- | --- | --- |
| **企业 CEO** | 花掉的 Token/算力换回多少业务结果？战略目标达成如何？风险敞口与集中度在哪里？ | 单位经济账（ROI/单票成本/人时估值，参数透明可配置）、按 `team_goal_ref` 聚合的公司目标汇总、高危租约/集中度/PIP/未核实自省风险敞口雷达 | 不做成重型财务 ERP；显式标注 `assumptions` 估值假设，所有分子分母回溯至真实收据与遥测 |
| **企业 HR** | 员工处在入职→实习→转正→在岗→PIP→退役的哪一阶段？谁卡在转正？PIP 是否真达标？考评是否公平？ | 5 阶段人才漏斗与停留天数/精确阻断原因、结构化 PIP 辅导整改计划（`de_hr_pip_plan`）与零 Token 自动达标验真、360 覆盖率与校准漂移、换脑归因对比 | 不搞强迫分布（`forced_ranking_disabled: true`）；PIP 达标仅产出 HITL 建议，绝不绕过 SoD 自动改回 `active` |
| **数字员工自己** | 上一班干得如何？哪里被拦截/打回/踩红线？根因模式是什么？下一班承诺有没有真的兑现？ | 零 Token **证据化自省包**（KPI 增量、OKR 置信灯、带 `evidence_id` 的摩擦账本、高频根因聚类）、强制证据锚定的自省落账（`de_self_retro`）、`body_brief` 紧凑下班承诺注入（`<= 240 B`）、下周期客观履约核验 | 绝不允许无证据“写小作文自我感动”；无真实 `evidence_id` 支撑的声明显式计入 `unverified_claims_count` |

---

## 2. 硬红线与零架构膨胀约束

- `0` 新增 SQLite 表（维持 33 张，所有新增持久化状态写入既有 `kernel_event_log`）
- `0` 新增 Core Storage SPI 方法（维持 66+13）
- `0` 新增顶层 `src/lib.rs` 模块（维持 27）
- `0` 新增顶层 MCP 工具（维持 47，`core=10` 冻结且 `< 4096 B`；`dev`/`ops` `body_handoff`/`body_state` schema 严格 `<= 4075 B`）
- `0` 新增顶层 CLI 分组（维持 34，扩展 `body emp`）
- `0` 新增第三方 Cargo 依赖；`contrib/` 维持 13；`src/hooks/shell_guard*.rs` 零改动
- 生产代码 `0` `.unwrap()` / `.expect()` / `let _ =`；所有生产 `.rs` 文件严格 `<= 1,000` 行

---

## 3. 新增 `kernel_event_log` 事件流协议

### 3.1 `stream = "de_self_retro"`
- `event_type = "self_retro.committed"`
- 负载包含：`retro_id`、`deid`、`window`、`committed_at`、`what_went_well`、`what_went_wrong`、`verified_evidence_refs`、`unverified_evidence_refs`、`unverified_claims_count`、`root_causes`、`next_shift_commitments`（硬上限 3 条、单条 `<= 160` 字节，全字段经 `SecretRedactor` 脱敏）、`baseline_category_counts`。
- **防幻觉硬校验**：内核核对提交的 `evidence_refs` 是否存在于当前窗口 `build_self_retro_packet` 合法集合或该员工关联 `kernel_event_log.event_id`；不匹配项进入 `unverified_evidence_refs`；若 `what_went_wrong` 非空但 `verified_evidence_refs` 为空，亦计入 `unverified_claims_count`。

### 3.2 `stream = "de_hr_pip_plan"`
- `event_type = "pip.created"`: 记录 `pip_id`、`deid`、`owner`、`reason`、`target_min_kpi`、`require_zero_redlines`、`min_closed_tickets`、`min_followup_improved`、`created_at`、`due_at`。
- `event_type = "pip.closed"`: 记录 `pip_id`、`deid`、`status`（`closed_passed` / `closed_extended` / `closed_retired`）、`closed_at`、`close_note`。
- **SoD 保护**：`get_active_pip_evaluation` 全部条件达标时仅返回 `criteria_met = true` 与 `recommended_action = "propose_hitl_restore_active"`，绝不自动修改 `EmployeeLifecycle`。

---

## 4. 零 Token 可观测指标与进化闭环

通过 `hook_telemetry` 零额外 Token 采集，由 `/metrics` 导出以下 Prometheus Counter：

| 指标名 | 标签 | 遥测 `kind` | 业务判据 |
| --- | --- | --- | --- |
| `agent_body_emp_self_retro_total` | `outcome` (`verified` / `unverified_claims`) | `emp_self_retro` | 追踪数字员工自省频率与幻觉占比 |
| `agent_body_emp_commitment_followup_total` | `status` (`improved` / `flat` / `regressed` / `pending_data`) | `emp_commitment_followup` | **核心防纸上谈兵指标**：衡量下班承诺是否真正降低了目标摩擦类 |
| `agent_body_emp_pip_plan_total` | `action` (`created` / `closed_passed` / `closed_extended` / `closed_retired`) | `emp_hr_pip` | 追踪 HR PIP 发起与达标结案转化 |
| `agent_body_emp_exec_brief_total` | `outcome` (`ok`) | `emp_exec_brief` | 追踪 CEO 经营经济账调用活跃度 |

---

## 5. 一等公民 C01–C16 对齐矩阵

- **Core 模块**（`src/body/`）：`employee_self_retro.rs`、`employee_exec.rs`、`employee_hr_ops.rs`
- **CLI**（`body emp`）：`exec-summary`、`hr-funnel`、`pip-start`、`pip-status`、`pip-close`、`self-retro`、`retro-commit`、`retro-list`
- **MCP**（`workforce_handlers.rs`，挂接 `body_handoff` / `body_state`）：`emp_self_retro`、`emp_retro_commit`、`emp_exec_summary`、`emp_hr_funnel` + `body_brief` 紧凑下班承诺注入（`<= 240 B`）
- **REST & PDP**（`/api/v1/body/employees/...`）：
  - `GET /exec-summary`
  - `GET /hr-funnel`
  - `GET /self-retro-fleet`
  - `GET /{id}/self-retro`
  - `POST /{id}/self-retro`
  - `GET /{id}/pip`
  - `POST /{id}/pip`
  - `POST /{id}/pip/close`
- **WebUI**（`#view-workforce` + `src/web/assets/js/16_workforce_personas.js`）：
  - 4 视角切换栏（`all` 默认向后兼容 | `ceo` 经营驾驶舱 | `hr` 人才与绩效台 | `self` 数字员工自省档案）
  - 员工详情第 6 个 Tab `self-retro`（自我复盘证据包、历史承诺履约、PIP 创建/达标验真/结案）
- **端到端验证**：`tests/digital_employee_ceo_hr_self_e2e.rs`（套件 `60 -> 61`）+ `scripts/verify_webui_e2e.py` + `make quality-gate` + `make verify-decks`
