# 32. 数字员工唯一身份（DEID）与证据型绩效 Ops 控制面规格说明书（RFC 32）

> **状态**：Accepted（M1 实施定锚） · **版本基线**：`v1.5.1` · **日期**：2026-12-29（Asia/Shanghai）
> **关联规格**：[17-agent-embodiment-and-continuity-spec.md](17-agent-embodiment-and-continuity-spec.md) · [25-digital-employee-wave3-anti-vaporware-spec.md](25-digital-employee-wave3-anti-vaporware-spec.md) · [26-digital-employee-wave4-enterprise-workflow-spec.md](26-digital-employee-wave4-enterprise-workflow-spec.md) · [30-digital-employee-wave5-enterprise-execution-spec.md](30-digital-employee-wave5-enterprise-execution-spec.md) · [31-fde-role-pack-and-onboarding-control-plane-spec.md](31-fde-role-pack-and-onboarding-control-plane-spec.md)

---

## 一、第一性原理与定位边界

### 1.1 为什么传统 HR SaaS 不能直接套用在数字员工上

当企业把 AI Agent 从“演示助手”升级为 7×24 上岗的数字员工（如生产 PG DBA、值班 SRE、财务对账专员）后，管理者自然需要回答四个问题：**它是谁？今天/本周干了什么？OKR/KPI 达标没有？风险在哪？**

直接把传统人类 HR 的“手工周报 + 主观打分”搬过来必然失真，原因在于数字员工与人类员工存在四点本质差异：

1. **脑体分离下的“换脑不断账”**：人类很少在周五下午换一个大脑继续上班，但数字员工会频繁切换底座模型或客户端（如 `claude-code:sonnet-4` → `antigravity:gemini-3`）。如果身份绑定在单次 `session_id` 或模型名上，绩效账本和责任追溯就会断裂。
2. **证据优先、反自我夸大**：让 LLM 自己写日报/周报，既浪费 Token，又极易出现“把尝试过说成已解决、把无报错说成已验证”的幻觉。数字员工的日报/周报必须由本体内核从**防篡改工单回执、审计链、任务认领、护栏拦截、盲区信号**零 Token 确定性聚合而来。
3. **反指标一票否决（Counter-Metric Veto）**：人类员工可以通过多加几个班拉高总分，但数字员工哪怕关闭 100 张工单、省下 50 万 Token，只要触发 **1 次生产红线越权**或回滚率击穿阈值，总裁决就必须强制封顶为 `At-Risk / Red`，并触发 `PIP / 降级` 治理建议。
4. **可审计的自治等级演进**：数字员工的绩效结果不只用于“发奖状”，而是直接服务于 **HITL（人机协同）自治权限包络管理**——表现持续优异且反指标清零的员工建议升级自治等级，触碰红线的员工建议进入 `pip_restricted` 或回退人工复核。

### 1.2 产品定调与适用边界

**定位**：`agent-body` 新增 **Digital Employee Identity & Performance Ops Layer**——作为企业数字员工的**唯一身份注册中心与证据型绩效 Ops 内核**。它**绝不替代企业既有的 HR SaaS / OA / 飞书 / 钉钉 / BI 系统**，而是通过零 Token 确定性引擎产出可验真的 JSON / Markdown / HTML 报告与 API，供外部系统消费与转发。

| 维度 | 本规格负责（内核职责） | 明确不负责（非目标） |
|---|---|---|
| **身份** | 5 维解耦 `DEID` 身份、Ed25519 公钥不可变 `uid`、人类工牌 `badge`、生命周期 FSM、换脑不断账、旧 `agent_id` 兼容绑定 | 企业人员组织架构同步、薪资核算、SSO/IdP 认证服务器 |
| **日报/周报** | 零 LLM Token 确定性汇总证据流（`WorkOrderReceipt`、阻塞胶囊、红线拦截、Top-3 知识盲区）、防篡改 `body_sha256`、可选 `--narrative` 外部大脑叙事 Prompt 模板 | 在 `agent-body` 内置 LLM 调用循环自动生成自由文本周报 |
| **OKR/KPI** | TOML/JSON `OkrContract`、确定性 `auto_metric` + `human_milestone` 签字验收、强制 `counter_metrics` 一票否决、五维 KPI 与 HITL 治理建议 | 自动执行 L2 人员晋升/降级/开除动作（永远 `requires_human_approval = true`） |
| **可视化（M2）** | 单二进制内嵌 WebUI **Workforce / 数字员工** 工作台（花名册 + 4-Tab 档案 + 纯 SVG 五维雷达与趋势图） | 替代 PowerBI / Grafana 等重型多维报表平台 |

---

## 二、十条硬不变量（DE-H1 ~ DE-H10）

| 编号 | 架构红线 | 约束值与校验门禁 |
|---|---|---|
| **DE-H1** | 顶层模块零膨胀 | `src/lib.rs` 维持 **27 个**顶层 `pub mod`（`+0`），新模块内聚于 `src/body/employee_{identity,okr_kpi,report}.rs`。 |
| **DE-H2** | 存储表结构零膨胀 | SQLite 维持 **33 张逻辑表**（`+0`），核心 `StorageProvider` 维持 **66 个核心 SPI**（`+0`）。全部持久化复用 `kernel_event_log` 三条规范事件流：`de_identity`、`de_okr_contract`、`de_report_snapshot`。 |
| **DE-H3** | 原生 MCP 与 `core` 档绝对冻结 | 顶层 MCP 工具维持 **47 个**（`+0`）；`core` 档严格冻结。 |
| **DE-H4** | 顶层 CLI 组零膨胀 | `Commands` 顶层枚举维持 **34 组**（`+0`）；M1 挂载于 `agent-body body emp <subcommand>`。 |
| **DE-H5** | 零新增外部 Cargo 依赖 | 直接复用内置 `ed25519-dalek`、`sha2`、`uuid`、`chrono`、`toml`、`serde_json`。 |
| **DE-H6** | 零内置 LLM Token 消耗 | 所有日报、周报、KPI 计算与 OKR 评估 100% 确定性零 Token 执行；`--narrative` 仅输出供外部大脑消费的强证据锚定 Prompt 模板。 |
| **DE-H7** | 强制反指标一票否决 | `OkrContract` 缺失 `counter_metrics` 直接 fail-closed 拒绝；任一反指标违规强制 `verdict = at_risk_red` 与 `recommendation.kind = pip_or_demote`。 |
| **DE-H8** | 零明文敏感泄露与防 XSS | 所有用户输入的展示名、切换原因、check-in 备注落库前经 `SecretRedactor::redact_preserving_newlines` 脱敏；Ed25519 私钥种子**绝不写入事件流**；HTML 导出对全部动态文本执行严格 XSS 转义（`&`, `<`, `>`, `"`, `'`）。 |
| **DE-H9** | 严格 HITL 与只读建议边界 | 晋升自治、进入 `pip_restricted` 等治理动作只产出 `HitlRecommendation`（`requires_human_approval = true`），严禁引擎自动变更权限或生命周期。 |
| **DE-H10** | 代码卫生与位置无关性 | 生产代码 `0` `.unwrap()`/`.expect()`、`0` 新增静默 `let _ =`（`src/body/` 严格 `0`）、单文件 `<= 1,000L`、`0` `CARGO_MANIFEST_DIR`。 |

---

## 三、五维解耦数字员工身份模型（DEID）

### 3.1 标识结构

每个数字员工同时拥有三个互补标识，解耦可读性、密码学唯一性与组织工牌：

| 字段 | 格式 / 算法 | 唯一性与可变性 | 用途 |
|---|---|---|---|
| `deid` | `deid:<tenant>:<role_family>:<seq>`（如 `deid:acme:pg-dba:001`） | 逻辑唯一、不可变 | CLI/API/事件流标准主键；`tenant` 与 `role_family` 仅允许小写 `[a-z0-9][a-z0-9_-]*` |
| `uid` | `uid-<32hex>` = `sha256("{tenant}\|{created_at}\|{ed25519_pubkey_hex}")[..32]` | 密码学不可变 | 防冒名、跨环境长期审计锚点；仅落盘 `ed25519_pubkey_hex`（64 hex），不落私钥种子 |
| `badge` | 如 `EMP-PGDBA-001`（可显式指定或自动派生） | 租户内唯一 | 面向人类管理者的工牌别名（支持不区分大小写查询） |
| `legacy_agent_ids` | `Vec<String>` | 显式绑定、防撞去重 | 向后兼容既有 `WorkOrderReceipt.agent_id`、`audit_events.agent_id`、`task_claim.agent_id`、`delegation_contract` |

### 3.2 生命周期状态机（FSM）

```mermaid
stateDiagram-v2
    [*] --> probation : emp.registered
    probation --> active : 转正 (需审批工单/actor)
    probation --> pip_restricted : 试用期风控限制
    probation --> retired : 下线归档
    active --> pip_restricted : 反指标触碰/人工限权
    active --> retired : 下线归档
    pip_restricted --> active : 复核达标恢复
    pip_restricted --> retired : 淘汰下线
    retired --> [*] : 终态不可逆
```

- `retired` 为严格终态：禁止再换脑（`bind-brain`）、禁止轮岗（`switch-role`）、禁止复岗（`lifecycle`）。
- 与 RFC 31 岗位包关系：**多对一聘用 + 可轮岗**。同一 `role_id` 可同时聘用多个 `DEID`（如主班/夜班或不同大脑 A/B 对比）；同一 `DEID` 可通过 `emp.role_switched` 轮岗（默认要求目标岗位已在 `fde_role_lifecycle` 流中有 `role_promoted` 记录，可通过显式开关允许未晋升岗位用于预演）。
- **换脑不断账**：执行 `bind-brain` 记录 `emp.brain_changed` 事件（解析 `client:model`），保持 `deid`/`uid`/`badge` 与历史 KPI 账本恒定，并在 `timeline_markers` 追加 `brain_changed` 标记，供周报与 KPI 趋势图做换脑前后对比。

### 3.3 `de_identity` 事件流

| `event_type` | 说明 |
|---|---|
| `emp.registered` | 首次注册 DEID、公钥、不可变 `uid`、初始岗位/大脑与可选 `legacy_agent_ids` |
| `emp.brain_changed` | 切换底层大模型或客户端，记录 `brain_changed` 时间轴标记 |
| `emp.role_switched` | 切换聘用岗位（关联 RFC 31 `role_id` 与最新 `pack_sha256`） |
| `emp.lifecycle_changed` | 执行 FSM 状态流转（附原因、操作人与可选审批工单号） |
| `emp.alias_bound` | 绑定历史 `agent_id` 别名以汇入既有证据流 |

---

## 四、OKR 契约、五维 KPI 与反指标一票否决

### 4.1 `OkrContract`（TOML / JSON，事件流 `de_okr_contract`）

支持从 TOML 或 JSON 文件导入（`agent-body body emp okr-set <id> --file okr.toml`）：

```toml
schema_version = "agent-body.de_okr.v1"
contract_id = "okr-pgdba-2026q4"
period = "2026-Q4"
owner = "dba-lead@corp.example"

[[objectives]]
obj_id = "O1"
title = "提升核心生产库巡检与变更闭环质量"

[[objectives.key_results]]
kr_id = "KR1"
title = "窗口期内完成至少 20 单可验真工单回执"
kind = "auto_metric"
metric_key = "closed_tickets"
op = "gte"
target = 20.0
weight = 0.6
unit = "tickets"

[[objectives.key_results]]
kr_id = "KR2"
title = "完成 DBA 主管季度架构评审签字"
kind = "human_milestone"
op = "gte"
target = 1.0
weight = 0.4
unit = "milestone"

# 强制必填：空列表一律 fail-closed 拒绝
[[counter_metrics]]
id = "CM1"
title = "生产红线越权拦截数为 0"
metric_key = "redline_breach_count"
op = "eq"
threshold = 0.0
veto_reason = "触碰生产安全红线，强制进入 At-Risk / Red 并建议 PIP 降级"
```

### 4.2 五维 KPI 模型（确定性零 Token 采集）

| 维度 | 核心指标 | 数据来源（全部复用既有存储） |
|---|---|---|
| **Delivery（交付）** | `closed_tickets`, `total_tool_calls`, `succeeded_tool_calls`, `failed_tool_calls`, `first_pass_rate` | `work_receipt` 流、`audit_events` |
| **Safety & Compliance（安全合规·一票否决）** | `redline_breaches`, `denied_audit_events`, `idempotency_blocks`, `taint_or_window_blocks`, `approvals_used`, `rollback_count`, `rollback_rate`, `veto_breached` | `audit_events`、`work_receipt`、`policy_approval`、`hook_telemetry`（`change_window_guard` / `temporal_policy_guard`） |
| **Autonomy（自治效率）** | `independent_closure_rate`, `handoff_escalations`, `active_task_claims`, `delegations_completed`, `loop_breaker_triggers` | `task_claim` 流、`delegation_contract`、`body_checkpoints`、`hook_telemetry`（`loop_breaker`） |
| **Unit Economics（单位经济学）** | `est_tokens_saved`, `saved_bytes`, `budget_guard_triggers`, `budget_compliance_rate` | `hook_telemetry`（`est_tokens_saved` / `saved_bytes` / `budget_guard`） |
| **Evolution（成长进化）** | `knowledge_gap_signals`, `zero_hit_count`, `exam_pass_rate`, `pending_supersedes` | `fde_gap_signal` 流、`fde_role_lifecycle` 流 |

### 4.3 反指标一票否决与 HITL 治理建议

- 任意一条 `counter_metrics` 不满足 `op(actual, threshold)`：
  - `veto_triggered = true`；
  - 无论 `weighted_kr_score` 多高，强制 `verdict = at_risk_red`；
  - 强制输出 `recommendation.kind = pip_or_demote` 与 `requires_human_approval = true`。
- 未触发否决时：
  - 无可用 KR 数据 → `insufficient_data` / `maintain`；
  - `weighted_kr_score >= 0.80` 且 `overall_score >= 80.0` → `on_track_green` / `promote_autonomy`；
  - `weighted_kr_score >= 0.55` → `needs_attention_yellow` / `monitor_closely`；
  - 其他 → `at_risk_red` / `pip_or_demote`。

---

## 五、证据优先零 Token 日报与周报（`de_report_snapshot`）

| 报告类型 | 默认时间窗 | 核心段落 |
|---|---|---|
| **Daily（Shift Brief）** | 近 24 小时 | 完成工单回执清单（含 `receipt_id` 与 `body_sha256` 前缀）、在途阻塞/接力胶囊、风险红线雷达、Top-3 知识盲区（对接 RFC 31 `body role gaps`）、五维 KPI 快照 |
| **Weekly（Weekly Ops Review）** | 近 7 天 | 以上全部内容 + **较上期快照 Delta**（工单数/KPI 总分/红线数/OKR 分变化）、`brain_changed`/`role_switched` 对比锚点、OKR 评估与 HITL 治理建议 |

- **防篡改指纹**：`body_sha256 = sha256(canonical_json_string(report_body))`，持久化至 `de_report_snapshot` 时同步写入 `evidence_sha256`。
- **`--narrative`（脑体分离合规）**：仅确定性渲染一段强证据锚定的外部大脑 Prompt 模板，明确要求外部 LLM 逐句引用 `receipt_id`/`event_id`，严禁编造任何未列出的数字或工单。
- **导出格式**：`json` / `markdown` / `html`（单文件浅色系高可读性 HTML，内联基础样式、零外部依赖、全字段严格 XSS 转义）。

---

## 六、接口契约与分期里程碑

### 6.1 M1 CLI 接口（`agent-body body emp ...`）

- `body emp init`：注册新数字员工并生成 Ed25519 公钥与不可变 `uid`
- `body emp list` / `show <id>`：查询花名册与完整档案（支持 `deid` / `uid` / `badge` / `legacy_agent_id`）
- `body emp bind-brain <id> --brain <client:model>`：换脑不断账并打标时间轴
- `body emp switch-role <id> --role <role_id>`：岗位聘用/轮岗（默认核验 RFC 31 晋升记录）
- `body emp lifecycle <id> --state <probation|active|pip_restricted|retired>`：FSM 生命周期流转
- `body emp bind-alias <id> --agent-id <legacy_id>`：绑定历史 `agent_id`
- `body emp okr-set <id> --file <okr.toml|json>`：导入并校验 OKR 契约（强制 `counter_metrics`）
- `body emp okr-checkin <id> --kr <kr_id> --value <num>`：人工里程碑签字 Check-in
- `body emp kpi <id>`：计算五维 KPI 与换脑锚点
- `body emp report <id> --cadence <daily|weekly> --format <json|markdown|html> [--narrative] [--save] [--out <path>]`
- `body emp risks <id>`：输出分级风险雷达与缓解建议

### 6.2 M2 已交付（WebUI Workforce + REST + SVG 可视化 + `FEATURE_CATALOG` #24）

- **REST 端点**（`src/web/parity_api/employee_endpoints.rs`，14 条路由）：
  - `GET /api/v1/body/employees?tenant=&lifecycle=`、`POST /api/v1/body/employees`、`GET /api/v1/body/employees/:id`
  - `POST /api/v1/body/employees/:id/{bind-brain,switch-role,lifecycle,bind-alias,okr,okr/checkin,reports}`
  - `GET /api/v1/body/employees/:id/{kpi,reports,report-export,risks}`（`GET report-export` 严格只读不落快照）
  - 全部 `POST` 写端点接入 `check_auth` 与 `src/web/policy_guard.rs` PDP 门禁（`emp_register`、`emp_bind_brain`、`emp_switch_role`、`emp_lifecycle`、`emp_bind_alias`、`emp_okr_set`、`emp_okr_checkin`、`emp_report_generate`）。
- **WebUI Workforce 面板**（`src/web/assets/js/11_workforce.js` + `src/web/assets/index.html` `#workforce-studio-card`）：零外部前端依赖，纯 Vanilla JS + 内联 SVG 五维 KPI 雷达图与趋势图（含 `brain_changed`/`role_switched` 垂直虚线锚点），支持花名册 → 4-Tab 员工档案下钻（档案与轨迹 / 五维 KPI 与趋势 / OKR 与反指标 / 日报周报与风险），全部动态文本与 SVG 标签严格 `esc(...)` 转义。
- **`FEATURE_CATALOG` #24 (`digital_employee_ops`)**：已登记至 `src/feedback/feature_scorecard.rs` 与 `eval_digital_employee_ops`（`src/feedback/feature_scorecard_wave5.rs`），并纳入 `scripts/citizen_sync.py` `CC-9_feature_scorecard_coverage` 校验。
- **验证**：`tests/digital_employee_m2_workforce_webui.rs`（3 用例覆盖 REST 全生命周期、鉴权与 XSS 转义、`FEATURE_CATALOG` #24 裁决）+ Playwright WebUI E2E 第 15 项（花名册、KPI 契约、纯 SVG 雷达/趋势图渲染）。

### 6.3 M3 已交付（团队治理 Fleet Rollup + 安全优先榜单 + 跨大脑 A/B + HITL 提案桥接 + 定时错峰清扫）

- **核心引擎**（`src/body/employee_fleet.rs`）：零新表、零新外部依赖、零 LLM Token：
  - `compute_fleet_summary` / `render_fleet_report`（JSON / Markdown / 单文件浅色 HTML，严格 XSS 转义）；
  - **反指标安全优先排序护栏**：`veto_flagged = okr_eval.veto_triggered || kpi.safety.redline_breaches > 0`，触发者强制排在零红线员工之后；
  - `by_brain` 跨大脑 A/B 对比与 `by_role_family` 岗位族汇总；
  - `submit_employee_governance_proposal`：严格只向 `policy_approval` 队列提交绑定 `payload_sha256` 的待审批提案（`lifecycle_mutated = false`），拒绝 `Maintain` 噪音提案；
  - `run_scheduled_report_sweep`：默认 `dry-run`，支持 `min_interval_hours` 去重与 `max_per_sweep` 错峰削峰。
- **Daemon 与 CLI**：`src/daemon/scheduler.rs` 支持 opt-in `AGENT_BODY_AUTO_EMP_REPORTS=daily|weekly|both`；`agent-body body emp` 新增 `fleet`、`hitl-propose`、`sweep` 3 个子命令。
- **Web REST & PDP 门控**：新增 `GET /api/v1/body/employees/fleet`、`GET /api/v1/body/employees/fleet/export`、`POST /api/v1/body/employees/fleet/sweep`（拒绝矛盾 `apply=true & dry_run=true` 参数返回 `400`）与 `POST /api/v1/body/employees/:id/hitl-propose`；PDP 门控与 L1 包络同步覆盖 `emp_report_sweep` 与 `emp_hitl_propose`。
- **WebUI 团队驾驶舱**（`src/web/assets/js/12_workforce_fleet.js` + `#workforce-fleet-panel`）：纯内联 SVG 安全优先排行榜、跨大脑 A/B 对比表、岗位族汇总表、一键预览/执行到期快照及 `#btn-wf-hitl-propose` 一键提案回执。
- **验证**：`tests/digital_employee_m3_fleet_and_governance.rs`（3 用例）+ Playwright WebUI E2E `[16/16]`。

### 6.4 M1 验收标准

1. `docs/design_doc/32-digital-employee-identity-and-performance-ops-spec.md` 定稿落盘。
2. `src/body/employee_{identity,okr_kpi,report}.rs` 与 `agent-body body emp ...` CLI 全量实现，满足 DE-H1 ~ DE-H10。
3. `tests/digital_employee_identity_and_ops_integration.rs` 全部通过（覆盖身份/FSM/换脑/别名归属/强制反指标否决/日报周报快照 Delta/XSS 转义/CLI 全链路）。
4. 全工作区测试与 `make quality-gate`（7/7）全部 PASS。
