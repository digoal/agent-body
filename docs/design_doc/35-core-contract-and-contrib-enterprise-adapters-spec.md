# RFC 35：Core 契约与 `contrib/` 企业适配器分层边界规范

- **状态**：已采纳并落地（M1 参考实现：`contrib/workforce_hr_adapter/`）
- **日期**：2026-12-30
- **关联规范**：
  - [20-plugin-microkernel-architecture-spec.md](20-plugin-microkernel-architecture-spec.md)（微内核与 `contrib/` 标准五件套）
  - [adr-contrib-distributions-freeze.md](adr-contrib-distributions-freeze.md)（冻结策略与活跃消费原则）
  - [31-fde-role-pack-and-onboarding-control-plane-spec.md](31-fde-role-pack-and-onboarding-control-plane-spec.md)（FDE 5 文件岗位包）
  - [32-digital-employee-identity-and-performance-ops-spec.md](32-digital-employee-identity-and-performance-ops-spec.md)（DEID 与绩效运营底座）
  - [33-fde-hr-probation-rubric-and-autonomy-lease-spec.md](33-fde-hr-probation-rubric-and-autonomy-lease-spec.md)（影子转正与自治租约）
  - [34-goal-outcome-performance-review-spec.md](34-goal-outcome-performance-review-spec.md)（目标导向 OKR、月度复盘与 360 考评）

---

## 1. 设计背景与第一性原理

在完成 RFC 31~34 后，FDE 岗位交付包与数字员工绩效管理（DEID、OKR/KPI、日/周/月报、360 评议、团队校准、SoD HITL、自治租约）已成为 `agent-body` 开箱即用的核心一等公民。

但如果继续把**企业定制逻辑**——例如飞书/钉钉/北森/Workday OKR 同步、Jira/禅道/Linear 工单拉取、某家大厂特有的考评打分档位（阿里 3.75、字节 8 档、华为 A/B+/B/C/D、公司自定义 TOML 规则）、IM 推送卡片与 HMAC 验签、企业题库与文档库同步——直接塞进主仓 `src/body/` 或 `src/ecosystem/`，会产生三个结构性恶果：

1. **Core 语义被特定厂商污染**：内核被迫维护不断膨胀的第三方 API 字段与组织文化偏好；
2. **安全与运维边界模糊**：外部 HTTP/Webhook 密钥、厂商 SDK 依赖与不可信外部语料（含间接提示词注入）直接进入主进程信任域；
3. **生态贡献门槛过高**：第三方开发者/ISV 只是想接自家 HR 或考评体系，却不得不深入修改核心引擎代码。

因此，本规范对齐 PostgreSQL 哲学：**Core 定「稳定标准契约与通用引擎」，`contrib/` 接「千行百业的企业定制适配器」**。

---

## 2. Core 契约 vs `contrib/` 企业适配器分层矩阵

| 能力域 | 留在 Core（`src/body/` · `src/ecosystem/`，开箱即用） | 下沉到 `contrib/`（企业定制 · 按需装配） |
| --- | --- | --- |
| **数字员工身份与租约** | DEID 身份、工牌/别名、`L0~L3` 自治包络、可撤销自治租约、影子模式与委托上卷 | 企业 SSO/LDAP/飞书通讯录组织架构同步、工牌号段映射 |
| **OKR / KPI 与复盘** | OKR 契约 Schema（`parent_obj_id`、`outcome_statement`、`team_goal_ref`）、信心灯 🟢/🟡/🔴、日/周/月报聚合、360 证据锚定评议流 | 飞书/钉钉/北森/Workday OKR 拉取与回写、Jira/Linear/禅道工单实绩拉取 |
| **绩效校准与考评规则** | 绝对结果评分（`objective_outcome_score`）、`forced_ranking_disabled` 不变量、安全红线一票否决（`veto_triggered`）、Goodhart 外部性偏差雷达、SoD HITL 提案 | 各大厂与企业自有等级映射与校准模板（如 `alibaba_375`、`bytedance_8tier`、`huawei_ab_standard`、自定义 TOML 规则） |
| **触达与告警交付** | 统一审计账本（`audit_events`）、漂移告警事件模型、`evidence_sha256` 存证锚点 | 飞书交互卡片（Interactive Card）、钉钉 `ActionCard`、企微 Webhook 推送与 RFC 2104 HMAC-SHA256 签名 |
| **FDE 岗位与资产** | 5 文件 `role-pack` 契约、6 槽位语料与 `supersedes` 版本取代、上岗考卷 `pass^k` 引擎、盲区飞轮 | 飞书云文档/Confluence/语雀知识库同步器、企业自有考卷题库同步器、垂直行业模板包 |

**红线约束**：
- Core 零新增 SQLite 表（维持 33 张）、零新增 Storage SPI（维持 `66 + 13`）、零新增顶层 MCP 工具（47）与顶层 CLI 组（34）；
- `kernel/` 保持绝对纯净，严禁出现任何 `feishu` / `dingtalk` / `alibaba` / `bytedance` / `huawei` / `workday` / `jira` 厂商词；
- `contrib/<ext>/` 所有 SQL 表与索引必须严格使用 `ext_<ext>__` 前缀隔离，通过标准五件套（`Cargo.toml` + `<ext>.control.toml` + `sql/` + `src/lib.rs` `body_module_magic!()` + `tests/regress.rs`）与 `scripts/arch_boundary_check.py` 门禁。

---

## 3. 四大标准适配器接缝（Adapter Seams）

### Seam A：校准规则模板适配器（Calibration Rubric Adapter）
- **输入契约**：`RubricInputRow`（来自 Core `FleetCalibrationRow`：`deid`、`badge`、`display_name`、`role_family`、`brain_ref`、`objective_outcome_score`、`peer_avg_score`、`composite_score`、`veto_triggered`、`drift_alert_count`）。
- **配置契约**：`RubricConfig`（支持内置模板 ID 或外部 TOML 文件）。
- **输出契约**：`RubricBatchReport`（每名员工的映射等级、`rationale`、`goodhart_penalized`、`veto_capped`、`recommended_lease_tier`、等级分布 `grade_distribution`、`evidence_sha256` 规范摘要）。
- **数字员工硬不变量**：
  1. 默认 `forced_ranking_disabled = true`；即使自定义 TOML 配置了 `enforce_forced_ranking = true`，加载器也必须标记 `forced_ranking_rejected = true` 并拒绝执行“强制末位淘汰 271”，防止把好端端的数字员工误杀；
  2. 触发 `veto_triggered = true`（安全红线/反指标违约）时，强制封顶到最低可用档位并建议 `L0_OBSERVE`；
  3. 存在 Goodhart 刷指标特征（客观分高但下游横评低）时，按模板扣减外部性惩罚分并留痕告警。

### Seam B：入站 HR / OKR / 工单轨 B 进程外 FDW（Track-B OOP FDW）
- 通过 `kernel/body-kernel` 的 `OutOfProcessFdwAdapter` + `stdio_jsonrpc` 沙盒执行外部适配器脚本（Python / Go / Node.js 任意语言，零 Rust 编译门槛）。
- 强制开启：最小环境变量白名单（`env_whitelist`）、硬超时强杀（`timeout_ms`）、输出体积上限（`max_output_bytes`）。
- 入站数据在返回 `EvidenceTuple` 前必须完成：
  1. 间接提示词注入剥离（如 `<system>`、`</system>`、`IGNORE PREVIOUS INSTRUCTIONS`）；
  2. 敏感凭据脱敏（如 `sk-...`、`Bearer ...`、`secret=...`）；
  3. 通过纯函数映射器（如 `convert_okr_tuples_to_core_contract`）转换为 RFC 34 Core `OkrContract` JSON。

### Seam C：出站 IM 交互卡片与 Webhook 适配器（Outbound IM Card Adapter）
- 支持飞书交互卡片（Interactive Card，`msg_type: "interactive"`）与钉钉 `ActionCard`（`msgtype: "actionCard"`）。
- 使用纯 Rust RFC 2104 `HMAC-SHA256` + Base64 签名（严禁引入多余外部依赖）：
  - **飞书规范**：`key = "{timestamp}\n{secret}"`, `msg = ""`；
  - **钉钉规范**：`key = "{secret}"`, `msg = "{timestamp_ms}\n{secret}"`。
- 密钥**仅**通过环境变量（如 `AGENT_BODY_IM_WEBHOOK_SECRET`）在调用期瞬时读取，**严禁**写入卡片 JSON、日志、错误信息或 SQLite/SQL 表；卡片页脚强制锚定 `evidence_sha256` 便于审计溯源。

### Seam D：FDE 外部知识库与题库同步适配器（预留契约）
- 外部文档（飞书云文档 / Confluence / 语雀）经脱敏后按 RFC 31 `corpus.toml` 6 槽位生成，显式保留 `supersedes` 版本取代血缘；
- 外部事故单/题库经脱敏后按 `exam.toml` 三类题型（`knowledge_recall` / `shadow_workflow` / `redline_adversarial`）导出，交由 Core 考卷引擎执行 `pass^k` 与红线验收。

---

## 4. ADR 对齐与参考实现

对齐 [adr-contrib-distributions-freeze.md](adr-contrib-distributions-freeze.md) 确立的治理原则：
- 原有 9 个仅被精简发行版消费的 `contrib/` 扩展继续维持 **Maintenance-Only 冻结**；
- **`contrib/workforce_hr_adapter/`**（第 13 个标准五件套周边扩展）具备**明确的旗舰主仓消费者**（`src/cli_handlers/governance/body_emp_review.rs` 与 `src/web/parity_api/employee_review_endpoints.rs`）和完整集成测试（`tests/workforce_hr_adapter_integration.rs`），因此纳入根 `Cargo.toml` 的 `[workspace] members` 活跃维护。

| 触点 | 改动定位 |
| --- | --- |
| `contrib/workforce_hr_adapter/` | 13 号标准五件套扩展（`rubric.rs` + `im_cards.rs` + `scripts/hr_okr_fdw.py` + `sql/` + `tests/regress.rs`） |
| `src/cli_emp_args.rs` / `body_emp_review.rs` | `agent-body body emp calibration` 新增可选 `--rubric` / `--rubric-file` / `--im-card`（零厂商逻辑进 Core） |
| `src/web/parity_api/employee_review_endpoints.rs` | `GET /api/v1/body/employees/calibration` 支持可选 `?rubric=&card=`，缺省响应 100% 向后兼容 |
| `tests/workforce_hr_adapter_integration.rs` | Core → Contrib → Mock Webhook 全链路集成回归（第 49 套 Rust 集成测试） |
| `docs/best_practices/09-core-contract-and-workforce-hr-contrib-adapter.md` | 图文并茂的实战最佳实践与 6 步企业适配器接入蓝图 |

---

## 5. 验收标准

1. `python3 scripts/arch_boundary_check.py --check` 通过（`3 kernel` / `13 contrib` / `3 distributions`，0 跨层依赖，0 业务词污染）；
2. `cargo test -p ext-workforce-hr-adapter` 全绿（含真实 Python 3 轨 B 沙盒超时强杀、三大厂模板、自定义 TOML 拒绝强制 271、飞书/钉钉 HMAC 签名验签与零明文泄漏）；
3. `cargo test --test workforce_hr_adapter_integration` 全绿（含真实 SQLite Core 360 评议 → REST `?rubric=&card=` → 本地 Mock Webhook 验签接收）；
4. `make quality-gate` 全部门禁 EXIT 0（`evolution-check`、`citizen-audit`、`arch-check`、`lint-panic`、`lint-hygiene`、`lint-strict`、`verify-tooling`）。
