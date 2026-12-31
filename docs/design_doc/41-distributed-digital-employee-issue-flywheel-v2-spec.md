# RFC 41: 分布式数字员工零 Token 自进化 Issue 飞轮 2.0 架构规格书

> **状态**: 已采纳并实施（Option A 全栈闭环）  
> **前置基线**: [RFC 36: 零 Token 遥测与 Issue 飞轮](36-zero-token-telemetry-and-issue-flywheel-spec.md)、[RFC 39: FDE 交付工作台](39-fde-delivery-workbench-and-plugin-spi-spec.md)、[RFC 40: 数字员工三视角闭环](40-digital-employee-ceo-hr-self-retro-spec.md)  
> **核心原则**: 热路径 **0 日常 LLM Token**、外发 **Fail-Closed 二次验毒**、跨机指纹 **`ab-fp:<12hex>` 去重**、**0 新 SQLite 表 / 0 新 Storage SPI / 0 新顶层 MCP 工具 / 0 新顶层 CLI 组**。

---

## 1. 背景与 GAP 复盘

RFC 36 建立了 `ab-fp:<12hex>` 跨机指纹与 L0/L1/L2 脱敏骨架，但在真实宿主机生产实测中暴露出 6 个结构性断层：

1. **分类粒度与分母缺失**：原有 6 分类把 `FeatureVerdict::Harmful` 误标为 `perf_regression (1x)`，缺少 `prescription_miss` 与 `retro_recurring_friction`，且无调用分母（survivor bias）。
2. **热路径埋点覆盖窄**：`record_friction_signal_best_effort` 仅覆盖 2 个调用点，遗漏 CLI 参数错误、MCP Gateway 报错及 60s 内“参数报错→重试成功”契约歧义键差对。
3. **无本地冷却与静默账本**：同一指纹每次扫描反复刷屏，缺少 `muted` / `reported_cooldown` 与跨版本 `[Regression]` 状态机。
4. **MCP 与 CLI 数据源分叉**：`body_governance(action="issue_candidates")` 仍调用旧 `ProductEvolutionEngine::evaluate`，缺失 `ab-fp:<12hex>`、`IssuePrivacyAudit` 与 `gh_dedup_command`。
5. **模型润色隔离与外发二次门禁缺失**：缺乏受限 `<= 2 KiB` 的模型润色包、`validate_outbound_markdown` 二次隐私验毒及默认 `--dry-run` 的受控提单路由（`create_new` / `comment_plus_one` / `create_regression` / `cooldown_skip`）。
6. **人类透明度与自观测缺失**：缺少 REST/WebUI 面板以及防纸上谈兵的 `clean_actionable_candidate_rate`、`post_upgrade_fingerprint_decay_rate` 与 Prometheus 计数器。

---

## 2. 三平面架构设计

```mermaid
flowchart LR
    P1["Plane 1: 热路径零 Token 采集<br/>8 类硬摩擦 + 分母计数 + 60s 契约歧义键差"] --> P2["Plane 2: 隔离低 Token 润色<br/>&lt;=2KiB LlmEnrichmentBundle<br/>+ Rust 二次 Fail-Closed 验毒"]
    P2 --> P3["Plane 3: 冷却账本与人工门禁<br/>kernel_event_log(issue_flywheel_state)<br/>+ gh ab-fp 查重路由 (默认 dry-run)"]
```

- **Plane 1（热路径 · 0 LLM Token）**：复用 `audit_events`、`kernel_event_log`（`hook_telemetry`、`fde_gap_signal`、`de_self_retro`）与 `feedback_items`；CLI 解析失败仅抽取子命令与 `--flag` 骨架（剥离值），MCP 错误仅抽取顶层 JSON Key 名（零 Value）。
- **Plane 2（隔离润色 · 可选低 Token）**：`issue-draft --llm-bundle` 生成 `<= 2 KiB` 的 `LlmEnrichmentBundle`（静态仓内模块映射提示，严禁本机绝对路径与原始 DB/源码），润色后提交前必须通过 `validate_outbound_markdown` 二次验毒与 `<!-- ab-fp:<12hex> -->` 完整性校验。
- **Plane 3（去重与提交门禁 · Fail-Closed）**：复用 `kernel_event_log(stream = "issue_flywheel_state")` 记录 `reported` / `commented_plus_one` / `muted` / `reset`；`issue-submit` 默认 `--dry-run`（`confirm = false`），必须显式 `--confirm`（HTTP PDP 归类 `L2_SUPERVISED`）方可执行外发 `gh`。

---

## 3. 8 类零 Token 信号分类与分母公式

| 分类 | 默认严重度 | 采集来源 | 隐私约束 |
| --- | :---: | --- | --- |
| `self_fault` | `P0` | `audit_events` 失败 + `G1/G2` 护栏 + MCP Gateway 非参数错误 | 脱敏骨架 `<= 180B` |
| `guard_fp` | `P1` | `hook_pre_guard` blocked 后 60s 同 target 成功 + `guard_fp` 遥测 | 仅组件/动作骨架 |
| `prescription_miss` | `P1` | `aopcc_miss` 未转绿 + `failure_taxonomy:other` 高频未归类失败 | 无业务参数值 |
| `waste_signal` | `P1/P2` | `distill_reread`、`recall_waste`、检索后 60s 回退原生查找 | 仅路径脱敏骨架 |
| `dx_contract_ambiguity` | `P2` | CLI arg 骨架错误、MCP 参数错误、60s Fail-then-Succeed Key 差对 | 仅 Key 名，零 Value |
| `perf_regression` | `P0/P1` | 慢路径 `>= 100ms`、慢漂移告警、Shadow A/B 回归/陈旧命中 | 仅数值摘要 |
| `feature_harmful_or_dead` | `P1/P2` | `FeatureVerdict::Harmful` / `Vaporware` / `demote_or_retire` 达样本门禁 | 真实 `sample_size` 计数 |
| `retro_recurring_friction` | `P2` | RFC 40 `de_self_retro` 退化类别 + RFC 39 `fde_gap_signal` 跨角色种类聚合 + 开放 `feedback_items` | **仅类别与计数，零 `rule_text`/查询词/客户 `role_id`** |

**分母消除幸存者偏差**：

$$\text{friction\_rate\_bps} = \min\left(10000, \left\lfloor \frac{\text{occurrences} \times 10000}{\max(\text{component\_calls}, \text{occurrences}, 1)} \right\rfloor\right)$$

**兼容别名过滤**：`--category dx_friction` 兼容匹配 `dx_contract_ambiguity`；`--category capability_gap` 兼容匹配 `retro_recurring_friction` 与 `feature_harmful_or_dead`。

---

## 4. 冷却账本与跨版本回归状态机

状态持久化于 `kernel_event_log(stream = "issue_flywheel_state")`，零新增表：

- `none` / `reset` → `new`
- `muted` → `muted`（默认列表抑制，`--include-reported` 可见）
- `reported` / `commented_plus_one`：
  - 若 `current_semver > reported_semver` → `regression`（自动重现并触发 `[Regression]` 路由）
  - 否则若未超出 `cooldown_days`（默认 14 天）→ `reported_cooldown`（默认抑制，防重复刷屏）
  - 否则 → `new`

**`gh` 查重路由（`lookup_existing_gh_issues`）**：
1. 存在 OPEN 匹配且本地处于同版本冷却期 → `cooldown_skip`
2. 存在 OPEN 匹配且不在冷却期 → `comment_plus_one`
3. 仅存在 CLOSED 匹配 → `create_regression`（自动加 `[Regression]` 前缀并附前单号）
4. 无匹配 → `create_new`

---

## 5. 反纸上谈兵自观测指标与 Prometheus 导出

在 `IssueCandidatesReport.self_observability` 与 `/metrics` 中输出：

- `clean_actionable_candidate_rate`：可行动晋级候选 / 原始聚合桶总数
- `post_upgrade_fingerprint_decay_rate`：旧版本已提报指纹在新版本不再复发的比例
- `outbound_privacy_block_count`（反指标）：二次外发隐私门禁拦截次数
- `cooldown_or_muted_suppressed_count`（反指标）：冷却/静默去重抑制次数
- Prometheus 计数器：
  - `agent_body_issue_candidates_total{category,severity}`
  - `agent_body_issue_submissions_total{action,outcome}`

---

## 6. 微内核预算与接口对等总览

- **SQLite 表**: `33 = 27 + 6 FTS5`（`+0`）
- **Storage SPI**: `66 + 13`（`+0`）
- **顶层 `src/lib.rs` 模块**: `27`（`+0`）
- **顶层 MCP 工具**: `47`（`+0`，`core` 冻结 `< 4096 B`）
- **MCP `body_governance`**: `33 -> 35` actions（新增 `issue_draft`, `issue_mark`，对齐 `issue_candidates`；`dev/ops <= 4075 B`）
- **CLI `agent-body body`**: 新增 `issue-mark`、`issue-submit`，增强 `issue-candidates --include-reported` 与 `issue-draft --llm-bundle`
- **REST & PDP**: `/api/v1/body/issues/{candidates,draft,mark,submit}`（`submit` 带 `confirm=true` 归类 `L2_SUPERVISED`）
- **WebUI**: `#body-issue-flywheel-card`（`src/web/assets/js/17_issue_flywheel.js`）
- **验收测试**: `tests/issue_flywheel_v2_e2e.rs` + `scripts/verify_webui_e2e.py` `[18/18]`
