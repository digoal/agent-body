# 26. 数字员工 Wave 4：企业级工作流与反虚胖校准规格

> **状态**：Draft → Stage 1A 实施中 · **版本基线**：`v1.4.3`（HEAD `0a93dbc`） · **日期**：2026-12-27（Asia/Shanghai）
> **适用范围**：旗舰版 `src/`（`feedback` / `hooks` / `coordination` / `api` / `body` / `cli_handlers` / `web`）、`docs/design_doc/` 与 `scripts/` 门禁；**不触碰** `kernel/`、`contrib/`、`distributions/` 与 HTML 演说文件。
> **核心判断**：Wave 3 已把 14 项反纸上谈兵特征记分卡（`FEATURE_CATALOG`）与零 Token `hook_telemetry` 基础设施落盘，但宿主机实测暴露出三类真实债务：**① 记分卡词表与分母漂移导致误报 `harmful`**（如 `undo_checkpoint` 真实回滚 `9/9` 却被算成 `28.6%`）；**② 4 项核心能力处于 `uninstrumented`**（含已有 219 次注入的 `aopcc_recovery`）；**③ 跨会话 `read_ledger_cross` 强行截断新会话显式有界切片，制造额外工具往返**。Wave 4 的路径是**先校准真值与修 UX 债务，再在不突破冻结红线（+0 表 / +0 SPI / +0 MCP / +0 CLI 组）的前提下补齐企业级工作流 4 项原语**（`idempotency_guard`、`approval_binding`、`work_receipt`、`failure_taxonomy`）。

---

## 一、活体宿主机取证（Wave 4 需求锚点）

以下数据均采集自本宿主机活体账本（`agent-body body evolution --features` 与 `kernel_event_log` 实查）：

- **记分卡现状**：`proven=1 | neutral=0 | vaporware=0 | harmful=2 | insufficient_data=7 | uninstrumented=4 | slow_drift_alerts=0`。
- **`kernel_event_log` 流分布**（JSON 列为 `payload_json`）：
  `audit` (28,021) · `siem_outbox` (20,176) · `session` (1,679) · `hook_telemetry` (597) · `coordination` (12) · `evolution_obs` (5) · `system` (1)。
- **处方注入账本分布**（`~/.agent-body/prescription_injections.jsonl`）：
  `watermark` (371 次 / 32,649 tok) · `outline` (288 次 / 49,292 tok) · `aopcc_recovery` (219 次 / 27,365 tok) · `read_ledger` (65 次 / 26,744 tok) · `unknown` (27 次 / 8,884 tok) · `loop_breaker` (1 次 / 88 tok)。

### 已核实的 6 项精确校准与体验债务

| # | 问题 | 活体证据 | 根因 |
|---|---|---|---|
| D-1 | `undo_checkpoint` 误报 `harmful`（28.6%） | 真实回滚 `9/9`（`rollback_group/restored=3`、`rollback_restore/restored=3`、`rollback_new_file/deleted_new_file=3`），误混入 12 条 `dry_run`（`rollback_restore/dry_run=6`、`rollback_group/dry_run=3`、`rollback_new_file/dry_run=3`） | 评估器未剔除 `dry_run`/`preview`，且未将 `deleted_new_file` 计为成功 |
| D-2 | 4 项特征 `uninstrumented`（0 `hook_telemetry`） | `shell_guard`、`aopcc_recovery`（虽有 219 次注入 / 27,365 tok）、`procedural_playbook`、`task_claim` | 缺统一 `hook_telemetry` 探针，或发射端与评估端未接通 |
| D-3 | 5 项发射-评估词表/分母漂移 | ① `handoff_verify` 发射 `active`(1)/`likely_completed`(1) → 0%；② `preflight_edit` 发射 `pre_edit_hint`/`hint_injected`(1) → 0%；③ `budget_guard` 发射 `budget_warn`/`warn`(3)、`budget_ask`/`exceeded`(3) → 主 0% / 反 50%；④ `session_taint` 发射 `mark_failed_output`/`tainted`(3)、`clear`/`cleared`(3)、`pre_write_escalate`/`ask`(3) → 分母含全部 9 条仅 33.3%；⑤ `read_ledger` 发射 `outline_hint`/`injected`(110) 与 `deny_duplicate`/`denied`(2, 816B) → 未匹配 `injected`/`denied`，显示 1.8% / `-29,859` net tok | 发射字符串与 `feature_scorecard_rules.rs` 判定集合未统一；跨会话复用未回填 `saved_bytes` |
| D-4 | `prescription_injections` 存在 `unknown` 盲区 | 27 次 / 8,884 est_tokens 落入 `"unknown"` | `classify_injection_source` 漏登记部分既有提示前缀（如协作锁临期、污点护栏、工具预检、降级告警等） |
| D-5 | `read_ledger_cross` 新会话有界切片误截断 | 调用方显式请求 `EndLine=400` 读取 207L 文档或 778L `.rs` 文件时被强截断至 19–45L | 门槛过低（`16KB` / `200L` / `300L` 宽探测），把正常有界切片误判为无切片整读，迫使额外工具往返 |
| D-6 | 旧 Skill 裁决术语漂移（交由 Subagent 4 修复） | `skills/agent-body-developer/SKILL.md:63` 与 `skills/agent-body-evolution-radar/SKILL.md:14` 仍写旧术语 `KEEP/TUNE/DEGRADE/ROLLBACK/INSUFFICIENT_DATA/NO_BASELINE` | 未随 Wave 3 代码 6 态裁决枚举（`Proven`/`Neutral`/`Vaporware`/`Harmful`/`InsufficientData`/`Uninstrumented`）同步更新 |

---

## 二、外部灵感与脑体分离重设计边界

Wave 4 借鉴以下成熟工程思想，但全部按 `agent-body`“脑体分离（大脑推理、本体确定性治理）+ 零新表/零额外 LLM Token”原则重新设计，**不照搬外部实现、不引入外部依赖、不引用未在本仓核验的外部 URL**：

| 外部思想 | 借鉴核心 | agent-body 重设计边界（绝不越界） |
|---|---|---|
| Runtime Tool Firewall | 在工具调用边界做确定性策略裁决、参数归一化与风险拦截 | 复用 `src/hooks/` 与 `src/api/hooks.rs` 既有守卫链；`shell_guard*.rs` 保持 `<= 3,500` 行，不外挂代理进程或新增网络监听端口 |
| IETF Idempotency-Key | 对非幂等写操作/命令绑定稳定幂等键，拦截重试导致的重复副作用 | 设计为特征 #15 `idempotency_guard`：基于 `session_id + tool_name + canonical_args_sha256` 确定性去重，状态复用既有 `kernel_event_log` 与会话文件，**0 新表** |
| Contextual Cryptographic Approval Binding | 审批授权必须密码学绑定到具体动作载荷、目标路径与时效窗，防止“一次放行、篡改复用” | 设计为特征 #16 `approval_binding`：以 `SHA-256(action + target + args_canonical + scope + expires_at)` 生成绑定令牌，载荷变更即失效；不引入外部 KMS/CA 依赖 |
| Immutable Execution Receipts | 关键执行产出可审计、可哈希复验的执行回执，记录输入指纹、动作、退出码与产物摘要 | 设计为特征 #17 `work_receipt`：基于 `kernel_event_log` 链式摘要与现有 `evidence_sha256` 生成确定性回执，仅存哈希与元数据，严禁落盘明文凭据或文件正文 |
| Procedural Memory / Episode Reflection | 从失败-修复闭环中沉淀结构化经验并在相似前置场景低成本召回 | 强化既有 `procedural_playbook`，打通快慢路径遥测与 180s 下一跳验证，杜绝“只写入不检验” |
| AgentFail / Failure Taxonomy | 对 Agent 故障进行稳定枚举分类，替代散落的自由文本报错，支撑定向自愈与复发统计 | 设计为特征 #18 `failure_taxonomy`：纯确定性正则/退出码/结构化规则归类，零 LLM 调用，复用 `diagnoser` 与 `kernel_event_log` |
| OpenTelemetry GenAI Agent SLOs | 以 SLI/SLO（成功率、延迟、重试率、成本净收益、护栏覆盖率）度量长期值守可靠性 | 复用既有 `hook_telemetry`、`evolution_obs` 与 Prometheus `/metrics` 指标面，保持单事件 `<= 1 KiB` 与确定性阈值裁决 |

---

## 三、`FEATURE_CATALOG` 18 项契约总表（Rule #16）

> **说明**：#1–#14 为 Wave 3 既有运行目录（Wave 4 Stage 1 保持代码 `FEATURE_CATALOG.len() == 14` 不变，仅校准词表、补齐遥测与修复 Bug）；#15–#18 为 Wave 4 规划扩展项，待后续 Stage 3（Subagent 3）接入 `FEATURE_CATALOG` 与对应实现模块。

| # | Feature ID | 归属模块 | 流 / 数据源 | 验证层级 | `n_min` | Primary KPI | Counter-Metric | 零 Token 采集方式 |
|---|---|---|---|---|---:|---|---|---|
| 1 | `distill` | `hooks/distill` | `hook_telemetry(kind=distill)` | `Observational` | 50 | 压缩比 >= 60% 且无 180s 完整重读 | 180s 内完整重读兜底率 <= 20% | distill CLI 自动上报字节与退出码 |
| 2 | `read_ledger` | `hooks/read_ledger*` | `hook_telemetry(kind=read_ledger)` + `prescription_injections` | `Observational` | 50 | 重复读拦截/切片建议/导览命中率 >= 30%（区分省流截断与零节省导览） | 180s 内提示后整文件重读率 <= 30% | `bridge_tool` 按 `cross_session_reuse`/`truncated` 与 `outline_hint`/`injected` 分流上报并回填 `saved_bytes` |
| 3 | `token_guard` | `hooks/token_guard` | `hook_telemetry(kind=token_guard)` | `Observational` | 40 | 高噪命令改写估算 Token 降幅 >= 20% | 60s 内同命令绕过重跑率 <= 20% | `bridge_tool` 改写/拦截上报 |
| 4 | `shell_guard` | `hooks/shell_guard*` + `api/hooks` | `hook_telemetry(kind=shell_guard)` + `audit_events` | `Observational` | 30 | 高危命令命中后改道/放弃率 >= 60% | 60s 内同目标 override 率 <= 15% | `AgentHookEngine::pre_tool_call_with_subagent` 阻断/告警上报（`shell_guard*.rs` +0 行） |
| 5 | `aopcc_recovery` | `hooks/cognitive_loop` + `hooks/prescription` + `api/hooks` | `hook_telemetry(kind=aopcc_recovery\|prescription)` + `prescription_injections` | `Observational` | 30 | 处方注入后 180s 下一跳成功率 >= 50% | 180s 内同错误签名连续失败率 <= 40% | `AgentHookEngine::post_tool_call_with_error` 命中处方时上报 `outcome="prescribed"`（由 180s audit 核验真实恢复） |
| 6 | `handoff_verify` | `hooks/handoff_verify` | `hook_telemetry(kind=handoff_verify)` | `DeterministicVerified` | 20 | 接力胶囊事实核验覆盖率 >= 70% | 失实胶囊事实被直接采纳率 <= 5% | `session_start` git 确定性比对上报 `active`/`likely_completed`/`fresh` |
| 7 | `procedural_playbook` | `hooks/procedural_playbook` | `hook_telemetry(kind=procedural_playbook)` + `prescription_injections` | `Observational` | 30 | 命中剧本后一次通过率 >= 60% | 180s 内忽略提示并失败率 <= 40% | `lookup_dynamic_playbook`（`hit`）与快/慢 `lookup_pre_command_host_tip*`（`hint_injected`） |
| 8 | `preflight_edit` | `hooks/preflight_edit` | `hook_telemetry(kind=preflight_edit)` | `Observational` | 30 | 预检告警/风险感知命中率 >= 15% | 告警后编辑仍失败或误报放弃率 <= 30% | `preflight_edit` / `lookup_pre_edit_reactive_hint` 上报 `hint_injected`/`clean`/`ok`/冲突 |
| 9 | `undo_checkpoint` | `hooks/undo_checkpoint` | `hook_telemetry(kind=undo_checkpoint)` | `DeterministicVerified` | 10 | 真实回滚请求 SHA-256 完整还原率 >= 99%（含新建文件删除 `deleted_new_file`，剔除 `dry_run`） | 回滚不一致或索引损坏率 = 0% | `undo_checkpoint` 真实回滚与校验上报 |
| 10 | `session_taint` | `hooks/session_taint` | `hook_telemetry(kind=session_taint)` + `audit_events` | `Observational` | 20 | 污点拦截执行率 >= 95%（分母仅计拦截检查，排除 `mark`/`clear`） | `clear` 后 180s 内复发率 <= 10% | `session_taint` 全生命周期上报 |
| 11 | `loop_breaker` | `hooks/loop_breaker` | `hook_telemetry(kind=loop_breaker)` | `Observational` | 15 | 触发熔断后策略切换/终止率 >= 60% | 60s 内强制重跑同失败命令率 <= 25% | `loop_breaker` 触发与放行上报 |
| 12 | `verify_gate` | `hooks/verify_gate` | `hook_telemetry(kind=verify_gate)` | `Observational` | 20 | 触发门禁后补跑测试至 `exit=0` 率 >= 40% | 忽略告警直接 commit/push 率 <= 80% | `verify_gate` 脏文件与提交拦截上报 |
| 13 | `budget_guard` | `hooks/budget_guard` | `hook_telemetry(kind=budget_guard)` | `Observational` | 15 | 80% 告警后未升级至 100% 收敛率 >= 60% | 告警后升级为 `exceeded`/超支率 <= 40% | `budget_guard` 区分 `budget_warn`/`warn` 与 `budget_ask`/`exceeded` |
| 14 | `task_claim` | `coordination/task_claim` | `kernel_event_log(stream=task_claim)` + `hook_telemetry(kind=task_claim)` | `DeterministicVerified` | 10 | 并发认领冲突正确拒绝率 = 100% | 孤儿认领超时未释放率 <= 5% | `AtomicTaskClaimRegistry` 持久化流 + 冲突拒绝/认领/释放 `hook_telemetry` |
| 15 | `idempotency_guard` *(Wave 4)* | `hooks/idempotency_guard`（规划） | `hook_telemetry(kind=idempotency_guard)` + `kernel_event_log(stream=hook_telemetry)` | `DeterministicVerified` | 15 | 重复副作用写操作/命令拦截率 >= 99% | 合法新操作误判重复率 <= 1% | 基于 `session + tool + canonical_args_sha256` 幂等窗口去重上报 |
| 16 | `approval_binding` *(Wave 4)* | `hooks/approval_binding`（规划） | `hook_telemetry(kind=approval_binding)` + `audit_events` | `DeterministicVerified` | 10 | 篡改参数/过期审批令牌拒绝率 = 100% | 合法已绑定审批误拒率 <= 1% | SHA-256 载荷+目标+时效绑定校验上报 |
| 17 | `work_receipt` *(Wave 4)* | `hooks/work_receipt`（规划） | `hook_telemetry(kind=work_receipt)` + `kernel_event_log(stream=audit)` | `DeterministicVerified` | 20 | 关键写操作/任务执行回执完整性与哈希一致率 = 100% | 缺失回执或哈希链断裂率 = 0% | 仅存指纹与摘要的确定性链式回执上报 |
| 18 | `failure_taxonomy` *(Wave 4)* | `hooks/failure_taxonomy`（规划） | `hook_telemetry(kind=failure_taxonomy)` + `kernel_event_log(stream=audit)` | `Observational` | 30 | 失败事件稳定归类覆盖率 >= 85%（`unknown` <= 15%） | 误分类导致处方无效/重失败率 <= 25% | 纯确定性规则/退出码映射上报，0 LLM Token |

---

## 四、零 Token 采集协议与 6 态裁决校准规范

### 4.1 6 态裁决枚举（单一事实源）

唯一规范枚举位于 `src/feedback/feature_scorecard.rs`（`FeatureVerdict`）：

1. **`Uninstrumented`**：`telemetry_events == 0`。
2. **`InsufficientData`**：`telemetry_events > 0 && sample_size < min_sample_size`。
3. **`Harmful`**：`sample_size >= min_sample_size` 且满足任一：反指标突破红线（`counter > redline`）、宣称省流特征 `net_tokens < 0`、或主指标较基线退化 `> 5pp`。
4. **`Proven`**：`sample_size >= min_sample_size`、`primary >= target`、`counter <= redline`、且（对宣称省流类）`net_tokens > 0`。
5. **`Vaporware`**：`sample_size >= min_sample_size`、`trigger_count > 0`、`primary < target` 且 `primary - baseline <= 0.02`。
6. **`Neutral`**：其余 `sample_size >= min_sample_size` 情形（含慢漂移复核暂降）。

> **已知文档漂移**：`skills/agent-body-developer/SKILL.md:63` 与 `skills/agent-body-evolution-radar/SKILL.md:14` 仍使用历史名词 `KEEP/TUNE/DEGRADE/ROLLBACK/INSUFFICIENT_DATA/NO_BASELINE`。本步不动技能文件，登记交由 Subagent 4 统一对齐上述 6 态裁决枚举。

### 4.2 发射-评估词表精确对齐表

| 特征 | 发射端 `action_kind` / `outcome` | 评估端校准规则 |
|---|---|---|
| `undo_checkpoint` | `rollback_restore`/`restored`、`rollback_group`/`restored`、`rollback_new_file`/`deleted_new_file`；预览为 `*/dry_run` | 存在真实回滚时排除 `dry_run`/`preview` 分母；`deleted_new_file` 计为成功 |
| `read_ledger` | `cross_session_reuse`/`truncated`（带 `saved_bytes`）、`deny_duplicate`/`denied`（带 `saved_bytes`）、`trim_overlap`/`hit`（带 `saved_bytes`）、`outline_hint`/`injected`（`0B`） | `hits` 匹配 `injected`/`denied`/`truncated`；`rationale` 单独拆出 `saving_hits` 与 `info_outline_hints`；`net_tokens` 维持严格真实扣除 |
| `handoff_verify` | `git_verify`/`active`、`git_verify`/`likely_completed` | `ok_outcomes` 增加 `active`/`likely_completed`/`fresh`；`bad_outcomes` 增加 `stale`/`drifted` |
| `preflight_edit` | `pre_edit_hint`/`hint_injected`、`preflight_check`/`clean`\|`ok` | `ok_outcomes` 增加 `hint_injected`/`clean`/`ok` |
| `procedural_playbook` | `dynamic_playbook`/`hit`、`pre_command_tip_cached`/`hint_injected`、`pre_command_tip`/`hint_injected` | `ok_outcomes` 增加 `hint_injected` |
| `session_taint` | `mark_failed_output`/`tainted`、`clear`/`cleared`、`pre_write_escalate`/`ask`、`pre_command_escalate`/`ask` | 主指标分母限定于拦截检查（排除 `mark`/`clear`）；`clear` 保留用于 180s 复发反指标分母 |
| `budget_guard` | `budget_warn`/`warn`、`budget_ask`/`exceeded` | 独立 `eval_budget_guard`：区分警告与超限升级；未在 180s 内升级至 `budget_ask`/`exceeded` 的警告计为收敛，反之计为升级/超支 |
| `shell_guard` | `shell_guard_deny`/`blocked`、`shell_guard_warn`/`warn` | 与既有 `eval_shell_guard`（`blocked`/`deny`/`ask`/`warn`/`hit`）100% 对齐 |
| `aopcc_recovery` | `aopcc_recovery`/`prescribed`（`detail` 携 `target`） | 仅由 180s next-hop 审计 `success`/`recovered` 判定真实恢复，避免自嗨式 `self_ok=100%` |
| `task_claim` | `claim`/`claimed`、`renew`/`ok`、`release`/`released`、`claim_conflict`/`conflict_rejected`、`release_conflict`/`conflict_rejected` + 流事件 `task_claim.conflict` | 精确对齐 `eval_task_claim` 冲突拒绝率与孤儿认领率 |

---

## 五、逐模块演进路线图（M0 → M3）

| 模块 | M0 现状校准（本步 / Stage 1） | M1 补齐闭环（Stage 2） | M2 企业级原语（Stage 3） | M3 长周期自治与晋升（Stage 4） |
|---|---|---|---|---|
| `feedback/feature_scorecard*` | 校准 6 项词表/分母与 `eval_budget_guard` | 接通 4 路新增遥测后活体复评 | 接入 #15–#18 契约与 CC-9 门禁 | 冻结实测基线与周期慢漂移治理 |
| `hooks/read_ledger_cross` | 放行显式有界切片（`<= 400L`）与适中文件（`< 500L && < 32KB`），回填 `saved_bytes` | 统计新会话免截断与实际节省分布 | 结合客户端 `Read` 特征细化导览粒度 | 按真实 `net_tokens` 淘汰低收益策略 |
| `hooks/prescription` | 扩充 `classify_injection_source` 消除确定性 `unknown` | 观测 `unknown` 占比压至 `< 5%` | 统一回执与审批提示标准前缀 | 自动审计注入税预算超限来源 |
| `api/hooks` & `coordination/task_claim` | 补齐 `shell_guard`、`aopcc_recovery`、`task_claim` 零 Token 遥测 | 校验多端并发认领与冲突拒绝指标 | 接入 `approval_binding` 与 `work_receipt` | 对接企业审计导出与 SLA 看板 |
| `hooks/idempotency_guard` *(新)* | 规格冻结键格式与窗口 | 仅做影子观察记录重复率 | 启用写操作/高危命令幂等拦截 | 晋升 `Proven` 并支持按策略豁免 |
| `hooks/approval_binding` *(新)* | 规格冻结 SHA-256 绑定字段 | 接入人工确认 `ask` 场景测试 | 强制参数变更或过期即重新确认 | 与 SIEM / 审计回执联动核验 |
| `hooks/work_receipt` *(新)* | 规格冻结链式摘要载荷 | 仅记录写操作/任务摘要 | 与 `handoff_verify` 联动校验交付物 | 支撑跨会话/跨代理可验证交接 |
| `hooks/failure_taxonomy` *(新)* | 规格冻结稳定枚举分类 | 离线回放活体报错校准覆盖率 | 与 `aopcc_recovery` 联动按类派发处方 | 统计 Top 复发类驱动架构根治 |
| `skills/` & `citizen_sync` | 登记 D-6 旧术语漂移 | Subagent 4 统一 6 态裁决术语 | `CC-9` 扩展校验 18 项契约完整性 | Rule #16 纳入发布前必过门禁 |

---

## 六、硬约束不变量清单

| # | 硬约束项 | 当前基线 | Wave 4 上限 / 要求 |
|---|---|---|---|
| H-1 | SQLite 数据库表数量 | 33 | **+0**（严格保持 33 表，复用 `kernel_event_log` 流） |
| H-2 | 存储 SPI 方法 | 66 core + 13 narrow | **+0** |
| H-3 | 顶层 MCP 工具 | 43 | **+0** |
| H-4 | `core` profile 冻结 | 10 工具 / 7 `body_state` actions | **完全冻结** |
| H-5 | 顶层 CLI 命令组 | 34 | **+0** |
| H-6 | `shell_guard*.rs` 总行数 | 3,062 | **<= 3,500**（本步 **+0 行**） |
| H-7 | 单个生产 `.rs` 文件行数 | 0 个 `> 1,000L` | 严格 **< 1,000 生产行** |
| H-8 | 生产代码 `.unwrap()` / `.expect()` | 0 | **0** |
| H-9 | 生产代码静默 `let _ =` | 8 / 15 | **0 新增**（保持 `<= 8`） |
| H-10 | 采集/分类/评分 LLM Token 消耗 | 0 | **0**（100% 确定性本地计算） |
| H-11 | 测试隔离与时间窗 | `is_test_binary()` + 注入时间戳 | 严禁污染 `~/.agent-body/`；严禁 `sleep` |

---

## 七、验证命令、验收标准与回滚准则

### 7.1 验证命令

```bash
# 1. 核心单元测试（记分卡校准、跨会话 ReadLedger、剧本、任务认领、注入分类）
cargo test --locked --lib feature_scorecard read_ledger_cross procedural_playbook task_claim prescription

# 2. 卫生与冻结红线门禁
python3 scripts/code_hygiene.py --check

# 3. 变更范围审计
git status && git diff --stat
```

### 7.2 验收标准
1. `docs/design_doc/26-*.md` 落盘且全部活体取证数字可追溯、无未核验外部 URL。
2. 6 项记分卡词表/分母校准全部通过单测覆盖：`undo_checkpoint`（排除 `dry_run` + `deleted_new_file`）、`read_ledger`（匹配 `injected`/`denied`/`truncated` 并区分 `saving_hits` vs `info_outline_hints`）、`handoff_verify`、`preflight_edit`、`procedural_playbook`、`session_taint`、`budget_guard`。
3. 4 路缺失零 Token 遥测埋点（`shell_guard`、`aopcc_recovery`、`procedural_playbook`、`task_claim`）全部就位且与评估端词表严格匹配。
4. `read_ledger_cross` 不再截断新会话显式有界切片（`<= 400L`）与适中文件（`< 500L && < 32,768B`），真实压缩时回填 `saved_bytes`。
5. 全部硬约束 H-1..H-11 满足。

### 7.3 回滚准则
- 本步改动均为向后兼容的词表校准、只读遥测埋点与过激截断阈值放宽，**0 schema 变更、0 接口破坏**；
- 若某特征上线后出现误报或噪音升高，可通过既有配置开关降级或直接回退对应单文件提交（`git revert`），无需迁移数据库或清理用户账本。

## 八、Wave 4.1 活体真 Harmful 治理记录（2026-12-27）

基于 Wave 4 提交 `573b009` 后的宿主机只读记分卡基线（`proven=3 | neutral=1 | vaporware=0 | harmful=2 | insufficient_data=5 | uninstrumented=7`），对两项 `harmful`（`read_ledger` `-34,218` tok、`loop_breaker` `-200` tok）与测试遥测污染完成根因取证并落地四项零 Schema 治理：

1. **封堵集成测试遥测污染源（`src/hooks/prescription.rs`）**：
   - 根因：`is_test_binary()` 仅识别 `/deps/` 与 `\deps\`，遗漏 Cargo 新布局 `target/*/build/*/out/*`，导致集成测试写入宿主机 `~/.agent-body/body.db` 与 `prescription_injections.jsonl`。
   - 治理：抽取 `is_test_exe_path(path)`，同时覆盖 `/deps/`、`\deps\` 与 `(/build/ && /out/)`、`(\build\ && \out\)`，并补单测覆盖发布/安装路径不被误判。
2. **收敛 `read_ledger` 注入膨胀并抬高 ROI 门槛（保持 `token_saving_claim: true`，绝不美化公式）**：
   - 根因：7 天窗口内 `read_ledger` 真实账本均值 `413.1` tok/次（520..2540B），118 次 `outline_hint` 为 0B 净省，仅 2 次 `deny_duplicate` 省 `816B`（`233` est tok），叠加并行 `outline` 提示导致净收益 `-34,218` tok。
   - 治理：
     - `src/hooks/read_ledger_cross.rs`：`MAX_DOC_SUMMARY_BYTES` `220→140`、`MAX_OUTLINE_COMPACT_BYTES` `480→260`、`EST_CROSS_SESSION_DIGEST_BYTES` `520→360`、`CROSS_SESSION_MIN_NET_SAVED_BYTES` `3,072→6,144`（>= 10:1 ROI 门槛）、导览条目 `12→6`，并精简复用提示措辞；
     - `src/hooks/read_ledger.rs`：新增 `READ_LEDGER_AUTO_SLICE_OUTLINE_CAP_BYTES = 640` 与 `READ_LEDGER_OUTLINE_MIN_REMAINING_LINES = 120`，仅在剩余未读行 `> 120` 时注入压缩骨架导览（保留 `TokenGuardPolicy::default().outline_max_bytes = 1400` 兼容既有配置）；
     - `src/hooks/prescription.rs`：新增 `MAX_NAV_RX_BYTES = 900`，单轮内 `read_ledger` / `outline` 导航提示总字节封顶 `900B`，且绝不阻断 `loop_breaker` / `aopcc_recovery` / `watermark` / `preflight_edit` 等安全与自愈护栏。
   - 诚实边界：历史 7 天账本未篡改，因此 `read_ledger` 在新流量积累覆盖历史高开销前仍会如实显示为 `harmful`。
3. **修复非压缩类提示型护栏契约错配与 `loop_breaker` 分母虚胖**：
   - 根因：`loop_breaker`、`aopcc_recovery`、`procedural_playbook`、`preflight_edit`、`verify_gate`、`budget_guard` 属于安全/重试护栏而非字节压缩器，却被错误标记 `token_saving_claim: true`，导致只要注入 1 条提示即必判 `harmful`；且 `eval_loop_breaker` 将常规 `command_reset/ok`（17 条）计入分母，虚抬样本量越过 `n_min=15`（真实 `ask` 触发仅 12 条）。
   - 治理：
     - `src/feedback/feature_scorecard.rs`：`token_saving_claim: true` 严格收敛至 `distill`、`read_ledger`、`token_guard` 三项压缩器；为上述 6 项护栏新增 `max_avg_injected_tokens: 200` 开销红线，通过 `decide_feature_verdict_with_overhead` 确保啰嗦护栏仍会被判 `harmful`；
     - `src/feedback/feature_scorecard_rules.rs`：调用 `decide_feature_verdict_with_overhead` 并在超限时追加原因；`eval_loop_breaker` 排除 `command_reset` / `outcome == "ok"`（保留 `telemetry_events` 全量计数，仅用真实触发计 `sample_size` 与 `trigger_count`）。
4. **硬红线与兼容性**：0 新增 SQLite 表 / 0 新增 SPI / 0 新增顶层 MCP 工具或 CLI 组 / 0 新增 `let _ =` / 不篡改宿主机 `~/.agent-body/body.db` 与 `prescription_injections.jsonl`。
