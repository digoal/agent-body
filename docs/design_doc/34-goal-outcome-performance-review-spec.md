# RFC 34：目标导向 & 结果导向的数字员工全周期绩效管理规格

- **状态**：已立项并进入实现（M1 核心引擎 + M2 WebUI 绩效工作台）
- **定位**：在 RFC 32（数字员工唯一身份 DEID、五维 KPI、OKR 反指标、日报/周报、团队治理）与 RFC 33（影子实习期、过程门禁 `pass^k`、可撤销自治租约、递归委托上卷）之上，补齐**“目标对齐 → 过程跟踪 → 月度复盘 → 三位一体考评（自评 / 横评 / 主管评）→ 绝对结果校准与治理联动”**闭环。
- **核心原则**：**目标导向，结果导向**；零新增 SQLite 表、零新增 Storage SPI 方法、零内置 LLM（严格脑体分离，所有事实与核验由本体确定性完成）。

---

## 1. 第一性原理：数字员工绩效管理 ≠ 照搬人类 HR

| 环节 | 人类大厂常见做法 | 照搬给数字员工的风险 | RFC 34 原生设计 |
| :--- | :--- | :--- | :--- |
| **OKR 定义** | 自上而下对齐 + 季度复盘 | 孤立 JSON 契约，无上级目标挂靠与信心变化 | `team_goal_ref` + `parent_obj_id` + `outcome_statement` + 周度 `confidence (0~1)` 红黄绿灯 + `counter_metrics` 一票否决 |
| **过程跟踪** | 日报 / 周报 / 月度复盘 | 仅日/周遥测 dump，缺少月度归因与下月纠偏 | 四级节奏：`daily`（日清）→ `weekly`（周结）→ `monthly`（月度跟踪复盘：周趋势、高频盲区、换脑前后归因、行动项）→ 周期考评 |
| **自评** | 写成果小作文 | LLM 最擅长写漂亮话、合理化失误 | **证据锚定自评**：每条 `OutcomeClaim` 必须绑定真实 `receipt_id` / `kr_id`；未命中直接标 `unverified_claim` |
| **横评 (360)** | 同事互评 | 商业互吹、无关方乱打分 | **交互门控盲评横评**：严禁自评冒充横评，必选合作案例 `evidence_case_ref`，4 维结果 Rubric（1~5 分），定级前盲评隔离 |
| **主管评 & 校准** | 强行 271 淘汰 + 调薪 | 全达标强行打 C 是反智的；AI 不吃画饼 | **绝对结果基线 + 同岗/同大脑参考分位**（`forced_ranking_disabled: true`）；反指标/红线违约 Fail-Closed 封顶 `C/D`；定级直连租约/配额/FDE 补课/PIP/换脑 A/B 提案（HITL） |

---

## 2. OKR 目标对齐与信心指数增强

在 `kernel_event_log(stream = "de_okr_contract")` 上保持 100% 向后兼容：
- `OkrContract`：新增可选 `team_goal_ref`、`status`（默认 `"active"`，支持 `draft | active | reviewing | closed`）；
- `ObjectiveSpec`：新增可选 `parent_obj_id`（挂靠团队/岗位上级目标）、`outcome_statement`（清晰定义预期结果）；
- `OkrCheckinRecord`：新增可选 `confidence (0.0..=1.0)`、`blocker_category`（如 `knowledge_gap | tool_missing | upstream_blocked | brain_limitation`）、`next_action`；
- `KeyResultEval`：自动带出最新 `confidence` 与 `confidence_light`（`>=0.7 => green`, `>=0.4 => yellow`, `<0.4 => red`）。

---

## 3. 四级节奏：新增月度跟踪复盘 (`monthly`)

- `ReportCadence::Monthly`（别名 `month` / `retro`，默认回看 `30d` / `720h`）；
- `MonthlyRetroSummary`（`src/body/employee_monthly.rs`）：
  - `outcome_headline`：当月 OKR 与 KPI 核心结果一句话结论；
  - `weekly_trend`：当月内历次 `weekly` 快照趋势点；
  - `recurring_gaps`：高频知识盲区聚类；
  - `brain_attribution`：若当月 `profile.brain_history` 发生换脑，自动切分前后两个时间窗对比 `before_score`、`after_score`、`score_delta`；
  - `next_month_actions`：基于未达标 KR、低信心灯、风险与盲区生成的下月结果导向行动清单。

---

## 4. 三位一体绩效考评与校准引擎 (`src/body/employee_review.rs`)

复用 `kernel_event_log(stream = "de_perf_review")`，事件流：
- `review.opened`：开启周期并**冻结客观证据底座**（`FrozenEvidenceSnapshot` + `evidence_sha256`）；
- `review.self_submitted`：提交证据锚定自评，确定性核验 `valid_receipt_ids` / `valid_kr_ids`，统计 `unverified_claim_count`；
- `review.peer_submitted`：提交交互门控横评（拒绝自评、拒绝空案例、`1..=5` 严格校验、4 维 Rubric）；
- `review.manager_submitted`：主管评议与定级（`S / A / B / C / D`），可按 `finalize = true` 锁定周期并可选提交 HITL 治理提案。

### 4.1 客观结果分与综合建议分公式
- **客观结果分 `objective_outcome_score`**：
  - 有 OKR：`0.70 * (weighted_kr_score * 100) + 0.30 * kpi_overall_score`
  - 无 OKR：`0.55 * delivery_score + 0.25 * safety_score + 0.20 * autonomy_score`
- **综合结果建议分 `composite_score`**：
  - 有横评：`0.60 * objective_outcome_score + 0.20 * peer_avg_score + 0.20 * manager_score`
  - 无横评：`0.75 * objective_outcome_score + 0.25 * manager_score`（并标记 `peer_review_missing: true`）

### 4.2 三方偏差雷达（Calibration Drift Alerts）
- `self_inflation_risk`：`self_score_100 - objective_outcome_score >= 15.0` 或 `unverified_claim_count > 0`；
- `goodhart_externality_risk`：`objective_outcome_score >= 80.0` 且 `peer_avg_score < 65.0`（指标好看但伤害下游）；
- `metric_misalignment_risk`：`objective_outcome_score < 65.0` 且 `peer_avg_score >= 82.0`（OKR 指标口径失真）。

### 4.3 反指标 / 红线硬封顶（Fail-Closed）
- 若 `frozen_evidence.veto_triggered || frozen_evidence.redline_breaches > 0`：禁止评为 `S` 或 `A`；
- 若 `frozen_evidence.redline_breaches >= 2`：同时禁止评为 `B`，最高仅可定级 `C` 或 `D`。

### 4.4 定级与工程治理联动（HITL）
| 等级 | 分值基准 | 治理动作建议 |
| :--- | :--- | :--- |
| `S` (标杆) | 95 | 建议升级自治租约 / 扩配额 / 沉淀标杆案例 |
| `A` (优秀) | 85 | 建议续签或稳步提升自治租约 |
| `B` (达标) | 75 | 维持当前自治租约并跟进下月行动项 |
| `C` (待改进) | 60 | 收紧租约 TTL / 降级至 `L2_SUPERVISED` + 触发 FDE 补课重考 |
| `D` (不合格) | 40 | 建议进入 `pip_restricted` + 切回影子观察 / 发起换脑 A/B / 退役 |

---

## 5. REST API 与 CLI 契约

- `GET  /api/v1/body/employees/calibration?period=`
- `GET  /api/v1/body/employees/:id/reviews?period=&viewer=`（`viewer=employee|peer|manager`，未定级前支持盲评掩码）
- `POST /api/v1/body/employees/:id/reviews`（开启考评周期并冻结证据）
- `POST /api/v1/body/employees/:id/reviews/self`（提交证据锚定自评）
- `POST /api/v1/body/employees/:id/reviews/peer`（提交交互门控横评）
- `POST /api/v1/body/employees/:id/reviews/manager`（主管定级、校准与可选 HITL 提案）
- CLI：`body emp okr-checkin`（新增 `--confidence`、`--blocker`、`--next-action`）、`body emp report/sweep --cadence monthly`、`body emp review-start|review-self|review-peer|review-manager|review-list|calibration`。
- 安全门禁：所有 POST 路由强制 `check_auth` 与 `src/web/policy_guard.rs` PDP 评估。
