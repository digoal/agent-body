# 30. 数字员工 Wave 5：企业级执行治理与反虚胖止血规格

> **状态**：Draft（Stage 1 规格定锚） · **版本基线**：`v1.5.1`（HEAD `a067f84`） · **日期**：2026-12-29（Asia/Shanghai）
> **适用范围**：旗舰版 `src/`（`feedback` / `hooks` / `body` / `coordination` / `api` / `cli_handlers` / `web`）、`docs/design_doc/`、`docs/src_doc/` 与 `scripts/` 门禁；**不触碰** `kernel/`、`contrib/`、`distributions/` 与 HTML 演说文件。
> **核心判断**：在 `v1.5.1`（`a067f84`）基线上，RFC 28 已将 `body_state` 拆解为 4 个域工具（`body_handoff`、`body_governance`、`body_fact_write`、`body_ops_state`），使顶层 MCP 工具稳定在 `47` 个（`core` 档严格冻结于 `10` 工具 / `7` `body_state` actions / `< 4096 B`）。但活体宿主机 `agent-body body evolution --features` 暴露出两个结构性矛盾：**① Layer 0 记分卡失真与噪音债务**（`harmful=3`：`aopcc_recovery`、`budget_guard`、`failure_taxonomy`，外加 `work_receipt` 长期 `0/10`）；**② 企业级长任务执行控制面仍有 5 项原语缺口**（时序与单调最小权限、变更窗口与 HITL 审批队列、Saga/Savepoint LIFO 生命周期、租约围栏与跨 Agent 委托契约、`Idempotency-Key` `IN_PROGRESS` 在途锁与回放）。Wave 5（RFC 30）坚持**“先止血校准、再补齐原语、零结构膨胀”**：在 `+0` 新表（维持 `33`）、`+0` 顶层模块（维持 `27`）、`+0` SPI（维持 `66 core + 13 narrow`）、`+0` 顶层 MCP 工具（维持 `47`）、`+0` 顶层 CLI 组（维持 `34`）的硬约束下完成闭环，并将 `FEATURE_CATALOG` 从 `18` 项扩充至 `22` 项。

---

## 一、数字员工视角需求提案与现网记分卡锚定

### 1.1 现网活体记分卡基线（`a067f84`）

以下基线全部取自宿主机活体账本 `agent-body body evolution --features`：

- **总体分布**：`proven=7 | neutral=0 | vaporware=0 | harmful=3 | insufficient_data=5 | uninstrumented=3 | slow_drift_alerts=0`
- **`proven`（7 项）**：`distill`（74/50）、`read_ledger`（129/50）、`token_guard`（505/40）、`handoff_verify`（26/20）、`undo_checkpoint`（15/10）、`loop_breaker`（15/15）、`verify_gate`（201/20）
- **`harmful`（3 项 · Layer 0 P0 止血对象）**：
  1. **`aopcc_recovery`（52/30，主指标 98.1%，净收益 -15,918 tok）**：存在三重测量失真——① **2x 时间窗错位**（`eval_aopcc_recovery` 统计 `2026-12-28T03:13:42Z` 起的 52 条遥测，而 `injected_tokens_for` 回扫 7 天 `prescription_injections.jsonl` 至 `2026-12-25`，汇总 100 行 / 15,918 tok；对齐至 `>= first_telem` 后实为 53 行 / 9,113 tok，折合 171.9 tok/触发）；② **`record_injection`/`classify_injection_source` 整块缓存误归因**；③ **98.1% 主指标自证循环**（`AgentHookEngine::post_tool_call_with_error` 在写入遥测的同一时间戳写入 `AuditEvent(category="hook_post_recovery", outcome="recovered")`，在 `delta-t = 0s` 处自匹配）。
  2. **`budget_guard`（128/15，主指标 2.4%，反指标 97.6%，净收益 -9,509 tok）**：超 100% 阈值后**无收敛上限地每 20 次调用无限发射 `("budget_ask", "exceeded")`**（120 条 `budget_ask` vs 8 条 `budget_warn`）；从不发射收敛/重置遥测；`eval_budget_guard` 将所有未匹配 `budget_ask` 同时计入 `bad` 与 `denom`，且仅按时间戳关联、缺少 `session_id` 作用域隔离。
  3. **`failure_taxonomy`（88/20，主指标 65.9%，反指标 `other` 占比 34.1% / `30` 条）**：`is_readonly_search_command` 未识别被 `agent-body distill ... --shell 'rg ...'` 包裹的 0 匹配 `exit=1`；缺少 `VerificationFail`（`make: ***`、`test result: failed`、`panicked at`、`failures:`、`code_hygiene`、`quality-gate`）与 `edit_file` 目标失配（`target content not found`、`no edits were applied`、`multiple occurrences`、`overlapping`、`old_string not found`）规则；`bridge_tool.rs` 在 `OptimisticFailureDiagnoser::diagnose` 之前以 `error_code = None` 调用了 `record_classified_failure_with_storage`。
- **`insufficient_data`（5 项）**：`shell_guard`（8/30）、`procedural_playbook`（19/30）、`preflight_edit`（12/30）、`session_taint`（5/20）、`work_receipt`（0/10）
- **`uninstrumented`（3 项）**：`task_claim`（0/10）、`idempotency_guard`（0/10）、`approval_binding`（0/10）
- **失败分类活体分布（`failure_taxonomy_summary`）**：`env_contract: 16`、`other: 30`、`permission_policy: 1`、`resource_conflict: 5`、`schema_arg_mismatch: 19`、`taint_security: 7`、`verification_fail: 10`。

### 1.2 Layer 0 止血与 REQ-1 ~ REQ-5 需求矩阵

从长期值守的数字员工视角，除优先清理上述 3 项 `harmful` 失真与激活 `work_receipt` 外，进入企业级复杂执行还必须补齐 5 项确定性控制原语：

| 编号 | 需求名称 | 数字员工痛点（真实场景） | 目标原语与归属 | RFC 28 域工具映射（零新增顶层 MCP） |
|---|---|---|---|---|
| **Layer 0** | 3 项 `harmful` 止血 + `work_receipt` 签发闭环 | 记分卡误报迫使人类反复排假警报；收尾没有自动可验回执导致跨会话交接失真 | `feedback/feature_scorecard*`、`hooks/budget_guard`、`hooks/failure_taxonomy`、`body/work_receipt` | 既有 `body_ops_state` / `body_handoff` 语义复用 |
| **REQ-1** | 时序与单调最小权限策略（`temporal_policy_guard`） | 长会话中 Agent 权限只会不断放大或凭历史授权越界；缺乏按任务阶段/时间窗单调收紧机制 | 策略求值扩展（复用 `body/policy` + `hooks/`），仅允许权限**单调不增** | `body_governance`（`22 -> 28` 增量之一） |
| **REQ-2** | 变更窗口与 HITL 审批队列（`change_window_guard`） | 生产/高危变更在冻结窗口被误执行；人工审批分散在同步对话里，无法持久排队、超时失效或事后追溯 | 变更窗口规则 + 持久 HITL 审批队列（复用 `body/approval` + `kernel_event_log`） | `body_governance`（`22 -> 28` 增量之一） |
| **REQ-3** | Saga / Savepoint LIFO 生命周期（`saga_lifecycle`） | 多步有副作用任务中途失败时缺乏统一的 Savepoint 注册与严格 LIFO 逆序补偿执行记录 | 复用 `hooks/undo_checkpoint` + `ecosystem/gene_pack_tx` 的补偿账本与状态机 | `body_handoff`（`9 -> 11` 增量之一） / `body_ops_state` |
| **REQ-4** | 租约围栏与跨 Agent 委托契约（`delegation_contract`） | 多 Agent 委托子任务时缺少带 `fencing_token`、作用域与 TTL 的正式委托契约，易出现过期子 Agent 幽灵写入 | 复用 `coordination/task_claim` + `body/envelope` 单调围栏令牌 | `body_handoff`（`9 -> 11` 增量之一） |
| **REQ-5** | `Idempotency-Key` `IN_PROGRESS` 在途锁与回放 | 并发重试同一非幂等写操作时，仅“事后去重”挡不住双写竞态；客户端超时重试需要安全回放既有结果 | 扩展 `hooks/idempotency_guard`，区分 `IN_PROGRESS` 在途锁、`COMPLETED` 回放与冲突拒绝 | 既有 `body_ops_state`（维持 `39`） |

> **RFC 28 域工具配额对齐**：Wave 5 将 `body_handoff` 由 `9 -> 11`、`body_governance` 由 `22 -> 28`，`body_fact_write` 维持 `11`、`body_ops_state` 维持 `39`；`body_state` 总动作数由 `81 -> 89`（`DEV`：`60 -> 68`，`CORE`：`7` 严格冻结）。

---

## 二、外部产品 / 开源 / 论文借鉴与重设计

Wave 5 遵循“脑体分离（大脑推理、本体确定性治理）”原则，仅借鉴成熟工程思想，**不引入外部运行时依赖、不新增数据库表、不新增顶层模块**：

| 外部参考思想 | 借鉴核心思想 | 避免照搬的陷阱 | 在 `agent-body` 零新增表 / 零新增顶层模块约束下的重设计 |
|---|---|---|---|
| **AWS Bedrock AgentCore + Cedar / Progent 单调最小权限** | 将策略裁决与推理上下文解耦，声明式策略默认拒绝，且子阶段/派生调用只能收窄、不能扩张权限 | 避免引入完整 Cedar 引擎、外部策略服务或复杂云 IAM 同步延迟 | 在 `body/policy` 内实现纯确定性、无 I/O 的 **Monotonic Attenuation** 策略校验（时间窗 + 阶段作用域 + 动作级别），策略状态与拒绝遥测落盘 `kernel_event_log(stream=hook_telemetry)`，0 新表 |
| **Temporal Durable HITL / MCP Elicitation** | 高风险操作通过持久化状态机进入人工审批挂起队列（`pending -> approved / rejected / expired`），不依赖会话长连接保活 | 避免引入 Temporal Cluster/Worker 或阻塞式长轮询把 CLI/MCP 进程卡死 | 复用 `body/approval` 与 `kernel_event_log(stream=policy_approval)` 实现轻量异步 HITL 审批队列与变更窗口冻结检查，到期自动失效，与 `canonical_payload_sha256` 强绑定 |
| **Saga / Savepoint LIFO 补偿** | 多步副作用操作登记可逆 Savepoint，任一步失败按注册逆序（LIFO）执行补偿并记录每步补偿结果 | 避免建设分布式两阶段提交（2PC）协调器或假装所有外部副作用都 100% 可回滚 | 复用 `hooks/undo_checkpoint`（本地文件）与 `ecosystem/gene_pack_tx`（外部命令逆操作计划），在事件流中维护 `saga_open -> savepoint -> commit / compensate_lifo / compensated / failed` 状态机，显式区分确定性回滚与人工介入边界 |
| **A2A Agent Cards & Task State Machine / Chubby Lease Fencing** | 跨 Agent 协作具备声明式能力契约、规范任务状态机，并用单调递增 `fencing_token` 拒绝过期持有者的迟到写入 | 避免在本地控制面实现重型跨机共识集群、gRPC 全家桶或复杂服务发现 | 复用 `coordination/task_claim` 既有持久单调 `fencing_token` 与 `body/envelope`，在委托交接时签发有界 TTL + 子作用域 + `fencing_token` 的轻量 `DelegationContract`，任何旧代次写入一律确定性拒绝 |
| **IETF Idempotency-Key `IN_PROGRESS` 规范** | 对非幂等请求用 `IN_PROGRESS` 状态锁定在途并发，完成后缓存规范响应摘要供重试安全回放，同键异参直接报错 | 避免依赖 Redis/Memcached 等外部内存中间件，也不落盘大体积敏感响应正文 | 扩展 `hooks/idempotency_guard`：基于原子文件锁与 `kernel_event_log(stream=idempotency_guard)` 记录 `key = sha256(session_or_scope + tool + canonical_args)`、状态（`IN_PROGRESS` / `COMPLETED`）及脱敏回执摘要，防止双写与同键异参碰撞 |
| **OpenTelemetry GenAI Semantic Conventions + 6 态反纸上谈兵判定** | 统一语义化遥测属性（`session_id`、动作类型、结果、耗时、Token 成本），让可观测指标可聚合、可对比 | 避免盲目堆砌高基数标签、自证式指标闭环或依赖额外 LLM 打分导致成本失控 | 严格沿用 `kernel_event_log(stream=hook_telemetry)` 与原子 JSONL 账本，强制对齐事件窗与 `session_id` 作用域，以 `FeatureVerdict` 6 态确定性规则（`Proven`/`Neutral`/`Vaporware`/`Harmful`/`InsufficientData`/`Uninstrumented`）裁决，0 额外 LLM Token |

---

## 三、可观测先行矩阵（`FEATURE_CATALOG` `18 -> 22`）

遵循 Rule #16（可观测先行），Wave 5 在 `src/feedback/feature_scorecard.rs` 的 `FEATURE_CATALOG` 中保留原有 18 项契约（#1–#18）并新增 4 项企业级执行特征（#19–#22）：

### 3.1 新增 4 项特征契约（#19 ~ #22）

| # | Feature ID | 归属模块 | 验证层级 | `n_min` | Primary KPI（基线 → 目标） | Counter-Metric（红线） | 零 Token 采集源 | 精确遥测词表（`action_kind` / `outcome`） |
|---:|---|---|---|---:|---|---|---|---|
| **19** | `temporal_policy_guard` | `body/policy` + `hooks/` | `DeterministicVerified` | 15 | 越权扩张/超时窗执行拦截率 `>= 99%`（基线 `0.85` → 目标 `0.99`） | 合法窗口内收窄策略误拒率 `<= 5%`（红线 `0.05`） | `kernel_event_log(stream=hook_telemetry)`（`kind=temporal_policy_guard`）+ `audit_events` | `window_check`/`allow`\|`denied`、`attenuation_check`/`attenuated`\|`escalation_blocked`、`policy_eval`/`false_deny` |
| **20** | `change_window_guard` | `body/approval` + `body/policy` | `DeterministicVerified` | 10 | 冻结窗口拦截与 HITL 审批队列合规放行率 `>= 99%`（基线 `0.80` → 目标 `0.99`） | 未审批强行绕过或过期令牌放行率 `= 0%`（红线 `0.00`） | `kernel_event_log(stream=policy_approval)` + `hook_telemetry(kind=change_window_guard)` | `freeze_check`/`blocked`\|`allowed`、`hitl_enqueue`/`queued`、`hitl_resolve`/`approved`\|`rejected`\|`expired`、`bypass_attempt`/`denied` |
| **21** | `saga_lifecycle` | `hooks/undo_checkpoint` + `ecosystem/gene_pack_tx` | `DeterministicVerified` | 10 | 失败事务按 LIFO 逆序完整补偿率 `>= 95%`（基线 `0.60` → 目标 `0.95`） | 补偿顺序错乱/遗漏或孤儿未决 Saga 率 `<= 5%`（红线 `0.05`） | `kernel_event_log(stream=hook_telemetry)`（`kind=saga_lifecycle`）+ `reality_saga` 账本 | `saga_begin`/`opened`、`savepoint_push`/`recorded`、`saga_commit`/`committed`、`compensate_step`/`ok`\|`failed`、`saga_close`/`compensated`\|`aborted` |
| **22** | `delegation_contract` | `coordination/task_claim` + `body/envelope` | `DeterministicVerified` | 10 | 过期 `fencing_token` 或越界委托写入拒绝率 `= 100%`（基线 `0.85` → 目标 `1.00`） | 合法委托任务误拒或 TTL 超时未回收孤儿率 `<= 5%`（红线 `0.05`） | `kernel_event_log(stream=task_claim)` + `hook_telemetry(kind=delegation_contract)` | `delegate_issue`/`issued`、`delegate_accept`/`accepted`、`fencing_check`/`ok`\|`stale_rejected`、`scope_check`/`scope_denied`、`delegate_close`/`completed`\|`expired` |

### 3.2 既有 18 项特征目录核对（#1 ~ #18，保持 ID 100% 兼容）

| # | Feature ID | 当前状态（`a067f84`） | Wave 5 动作 |
|---:|---|---|---|
| 1 | `distill` | `proven`（74/50） | 保持 |
| 2 | `read_ledger` | `proven`（129/50） | 保持 |
| 3 | `token_guard` | `proven`（505/40） | 保持 |
| 4 | `shell_guard` | `insufficient_data`（8/30） | 保持观测累积（`shell_guard*.rs` +0L） |
| 5 | `aopcc_recovery` | `harmful`（52/30，98.1%，-15,918 tok） | **Layer 0 精确修复**（见 §4.1） |
| 6 | `handoff_verify` | `proven`（26/20） | 保持 |
| 7 | `procedural_playbook` | `insufficient_data`（19/30） | 保持观测累积 |
| 8 | `preflight_edit` | `insufficient_data`（12/30） | 保持观测累积 |
| 9 | `undo_checkpoint` | `proven`（15/10） | 作为 REQ-3 Saga 底座复用 |
| 10 | `session_taint` | `insufficient_data`（5/20） | 保持观测累积 |
| 11 | `loop_breaker` | `proven`（15/15） | 保持 |
| 12 | `verify_gate` | `proven`（201/20） | 保持 |
| 13 | `budget_guard` | `harmful`（128/15，2.4%/97.6%，-9,509 tok） | **Layer 0 精确修复**（见 §4.2） |
| 14 | `task_claim` | `uninstrumented`（0/10） | 随 REQ-4 委托契约打通实测事件 |
| 15 | `idempotency_guard` | `uninstrumented`（0/10） | 随 REQ-5 `IN_PROGRESS` 在途锁打通实测事件 |
| 16 | `approval_binding` | `uninstrumented`（0/10） | 随 REQ-2 变更窗口与 HITL 队列打通实测事件 |
| 17 | `work_receipt` | `insufficient_data`（0/10） | **Layer 0 修复**（见 §4.4，自动签发+HMAC） |
| 18 | `failure_taxonomy` | `harmful`（88/20，65.9%/34.1% `other`） | **Layer 0 精确修复**（见 §4.3） |

### 3.3 零额外 Token 采集与 6 态裁决规则

1. **零 Token 采集通道**：所有特征遥测统一写入 `kernel_event_log(stream=hook_telemetry)` 或既有原子 JSONL 账本（单条载荷 `<= 1 KiB`，严禁写入文件正文、明文凭据或整段 stderr），评估器为纯 Rust 确定性聚合，**0 LLM 调用**。
2. **作用域与时间窗强制对齐**：涉及成本扣减的 `injected_tokens_for` 必须按 `ts >= first_telemetry_ts` 与 `session_id` 双重对齐，杜绝跨窗口虚高扣税；涉及下一跳恢复的匹配必须排除同一 `post_tool_call` 自写的审计事件。
3. **6 态裁决沿用单一事实源**（`FeatureVerdict`）：
   - `Uninstrumented`：`telemetry_events == 0`
   - `InsufficientData`：`telemetry_events > 0 && sample_size < min_sample_size`
   - `Harmful`：`sample_size >= min_sample_size` 且满足（`counter > redline` 或省流特征 `net_tokens < 0` 或主指标较基线退化 `> 5pp`）
   - `Proven`：`sample_size >= min_sample_size` 且 `primary >= target`、`counter <= redline`（省流类另须 `net_tokens > 0`）
   - `Vaporware`：`sample_size >= min_sample_size`、`trigger_count > 0`、`primary < target` 且 `primary - baseline <= 0.02`
   - `Neutral`：其余 `sample_size >= min_sample_size` 情形。

---

## 四、现网 3 个 `harmful` 特征与 `work_receipt` 的精确修复设计

### 4.1 `aopcc_recovery`（修复 2x 时间窗错位、整块误归因与 98.1% 自证循环）

- **目标文件**：`src/feedback/feature_scorecard_rules.rs`（`eval_aopcc_recovery`）、`src/hooks/prescription.rs`（`record_injection` / `classify_injection_source`）、`src/api/hooks.rs`（`AgentHookEngine::post_tool_call_with_error`）。
- **根因修复**：
  1. **窗口对齐**：`eval_aopcc_recovery` 计算 `first_telem_ts`（样本中最早的遥测时间戳），调用 `injected_tokens_for` 时显式传入下界 `>= first_telem_ts`，彻底消除 7 天历史账本（100 行 / 15,918 tok）叠加到 1 天遥测窗（52 条，对齐后实为 53 行 / 9,113 tok = 171.9 tok/触发）的 2x 错位。
  2. **按片段归因 + 单条上限**：在 `record_injection` 与 `classify_injection_source` 中按实际处方前缀/片段而非整块缓存文本归因，杜绝无关缓存计入 `aopcc_recovery` 注入税；同时强制**单条 AOPCC 处方上限 `<= 480 B`**，避免提示词膨胀。
  3. **切断自证循环**：`AgentHookEngine::post_tool_call_with_error` 在写入 `hook_telemetry(kind="aopcc_recovery", outcome="prescribed")` 时携带精确 `session_id` / `tool_call_id`，严禁将同时间戳自写的 `AuditEvent(category="hook_post_recovery", outcome="recovered")` 作为下一跳成功依据；评估器仅匹配 **严格晚于处方事件（`delta-t > 0s` 且 `<= 180s`）** 的后续真实工具调用结果。

### 4.2 `budget_guard`（修复无限刷屏、缺收敛遥测与无 `session_id` 关联）

- **目标文件**：`src/hooks/budget_guard.rs`、`src/feedback/feature_scorecard_rules.rs`（`eval_budget_guard`）。
- **根因修复**：
  1. **周期发射硬上限**：引入 **`MAX_ASK_EMITS_PER_EPOCH = 3`**，超 100% 阈值后每个预算纪元最多发射 3 次 `("budget_ask", "exceeded")`，杜绝每 20 次调用无限刷屏（消除现网 120 条 `budget_ask` vs 8 条 `budget_warn` 的噪音风暴）。
  2. **会话作用域标签**：在遥测 `detail` 中强制写入 **`sid=<short>`**（短会话 ID 标签），并在会话预算重置/进入收敛（降速或切换轻操作未再升级）时显式发射收敛遥测事件。
  3. **按会话精准评估**：重写 `eval_budget_guard` 关联逻辑，强制优先按 `sid=<short>`（或 `session_id` 字段）隔离匹配 `budget_warn` → 后续状态，不再把所有未匹配 `budget_ask` 无差别同时塞入 `bad` 与 `denom`。

### 4.3 `failure_taxonomy`（压低 `other: 30 / 34.1%` 至 `<= 25%`）

- **目标文件**：`src/hooks/failure_taxonomy.rs`、`src/cli_handlers/bridge_tool.rs`（或对应 `bridge_tool` 调用点）。
- **根因修复**：
  1. **包裹命令识别**：扩展 `is_readonly_search_command`，解包识别 `agent-body distill ... --shell 'rg ...'` 形态的只读搜索，避免 0 匹配 `exit=1` 被误记为失败或掉入 `other`。
  2. **补齐高频确定性规则**：
     - `VerificationFail` 新增匹配：`make: ***`、`test result: failed`、`panicked at`、`failures:`、`code_hygiene`、`quality-gate`。
     - `edit_file` 目标失配新增匹配：`target content not found`、`no edits were applied`、`multiple occurrences`、`overlapping`、`old_string not found`（归入 `schema_arg_mismatch` 或对应参数失配枚举，不落入 `other`）。
  3. **修正诊断顺序**：在 `bridge_tool.rs` 中先执行 `OptimisticFailureDiagnoser::diagnose` 获取真实 `error_code`/诊断分类，再调用 `record_classified_failure_with_storage`，消除以 `error_code = None` 先行落盘导致的分类盲区。

### 4.4 `work_receipt`（隔离测试污染、轻量 HMAC 签名与自动签发闭环）

- **目标文件**：`src/body/work_receipt.rs`、`src/body/handoff.rs`（或会话收尾 Hook 入口）。
- **根因修复**：
  1. **签名加固（零新增依赖）**：复用项目既有 `sha2::Sha256` 实现确定性 **`hmac_sha256`** 回执签名与验真函数（支持密钥缺省/配置回退与规范载荷 SHA-256 链式校验），不引入新 crate。
  2. **收尾自动签发**：支持 **`work_receipt_auto_on_close`**（会话归档/正常关闭时自动签发脱敏工单回执并写入 `kernel_event_log(stream=work_receipt)` 与 `hook_telemetry(kind=work_receipt)`），解决现网 `work_receipt` 长期 `0/10` 无人触发的问题。
  3. **测试隔离**：所有回执签发/验真/篡改检测单测严格使用 `TempDir`，严禁污染宿主机 `~/.agent-body/` 活体账本。

---

## 五、模块演进路线图（M0 → M1 → M2 → M3）

| 归属层 / 模块 | M0 原型与规格定锚 | M1 已埋点与闭环接线 | M2 记分卡实证 `Proven` | M3 自进化 / 结晶沉淀 |
|---|---|---|---|---|
| **Layer 0：`aopcc_recovery`** | 对齐时间窗边界与 `<= 480 B` 处方上限规格 | 修 `eval_aopcc_recovery`、`record_injection` 与 `post_tool_call_with_error` 严格 `delta-t > 0s` 校验 | 宿主机 `>= 30` 样本下 `primary >= 50%`、`counter <= 40%`、`avg_injected <= 200 tok` | 按历史真实恢复率自动淘汰低效处方前缀 |
| **Layer 0：`budget_guard`** | 冻结 `MAX_ASK_EMITS_PER_EPOCH = 3` 与 `sid=<short>` 协议 | 发射收敛/重置遥测，修复 `eval_budget_guard` 会话隔离评估 | `>= 15` 样本下 `primary >= 60%`、`counter <= 40%`，消除无限刷屏 | 按任务复杂度自适应预算档位建议 |
| **Layer 0：`failure_taxonomy`** | 冻结 `distill --shell 'rg'`、测试与 `edit_file` 规则集 | 修 `bridge_tool.rs` 诊断顺序并补全确定性正则 | `>= 20` 样本下非 `other` 覆盖率 `>= 75%`（`other <= 25%`） | Top 复发分类自动联动处方与回归用例建议 |
| **Layer 0：`work_receipt`** | 冻结 `hmac_sha256` 签名格式与 `work_receipt_auto_on_close` | 接入会话关闭自动签发 + `TempDir` 单测隔离 | `>= 10` 样本下验真通过率 `>= 95%`、篡改/断链率 `<= 5%` | 与 `handoff_verify` 联动实现跨会话零信任交接 |
| **REQ-1：`temporal_policy_guard`** | 冻结单调收窄（Monotonic Attenuation）规则结构 | 接入 `body_governance` 域工具与 `hook_telemetry` | `>= 15` 样本下越界拦截率 `>= 99%`、误拒率 `<= 5%` | 按基因包风险画像生成默认阶段权限模板 |
| **REQ-2：`change_window_guard`** | 冻结变更窗口表与持久 HITL 审批队列状态机 | 接入 `body_governance`、`policy_approval` 流与到期自动失效 | `>= 10` 样本下合规率 `>= 99%`、未审批绕过率 `= 0%` | 与 `approval_binding` 联动形成完整企业审批链 |
| **REQ-3：`saga_lifecycle`** | 冻结 Savepoint 注册与 LIFO 补偿状态机 | 接入 `undo_checkpoint` / `gene_pack_tx` 与 `body_handoff` 遥测 | `>= 10` 样本下 LIFO 完整补偿率 `>= 95%`、孤儿率 `<= 5%` | 复杂工作流模板自动结晶可逆补偿步骤 |
| **REQ-4：`delegation_contract`** | 冻结带 `fencing_token` + TTL + 子作用域的委托契约 | 接入 `coordination/task_claim`、`body/envelope` 与 `body_handoff` | `>= 10` 样本下过期/越界拒绝率 `= 100%`、孤儿率 `<= 5%` | 支撑多 Agent 协同场景自动核验与故障回收 |
| **REQ-5：`idempotency_guard`** | 冻结 `IN_PROGRESS` 在途锁与回放摘要协议 | 扩展 `hooks/idempotency_guard` 区分在途锁定、完成回放与异参冲突 | `>= 10` 样本下重复拦截率 `>= 95%`、误判率 `<= 5%` | 全写路径默认幂等护航与低成本重试回放 |

---

## 六、硬性架构红线与验收标准（AC-1 ~ AC-8）

| 编号 | 红线 / 验收维度 | 硬性指标 | 验证方式 |
|---|---|---|---|
| **AC-1** | **零架构膨胀（Zero Bloat）** | 维持 **`27` 顶层模块 / `33` SQLite 表 / `66` core + `13` narrow SPI / `47` 顶层 MCP 工具 / `34` 顶层 CLI 组**；`core` MCP profile 严格冻结于 **`10` 工具 / `7` `body_state` actions / `< 4096 B`** | `make arch-check` + `core` schema 字节断言 |
| **AC-2** | **RFC 28 域工具预算** | `body_handoff`（`9 -> 11`）、`body_governance`（`22 -> 28`）、`body_fact_write`（`11`）、`body_ops_state`（`39`）；总 `body_state` actions `81 -> 89`（`DEV` `60 -> 68`，`CORE` `7` 冻结）；**每个域工具 Schema `<= 4075 B`** | 域工具 Schema 字节与动作数单测 |
| **AC-3** | **代码卫生（Code Hygiene）** | 生产代码 **`0` `.unwrap()`/`.expect()` panic**、单文件 **`< 1000L`**、**`shell_guard*.rs` `+0L`**、**`0` `CARGO_MANIFEST_DIR`**、**`18/18` `WaitEventId`** | `make lint-panic` / `make lint-hygiene` / `make lint-strict` |
| **AC-4** | **零额外 LLM Token** | Wave 5 全部 4 项新增原语与 Layer 0 修复的评估/采集/裁决均为纯确定性 Rust 逻辑，**`0` 额外 LLM Token**；单条 AOPCC 处方 `<= 480 B` | 源码审查 + 单测断言 |
| **AC-5** | **测试隔离（`TempDir`）** | 所有新增及修改单元测试/集成测试严格使用 `TempDir` 隔离，严禁写入宿主机 `~/.agent-body/` 活体账本或污染真实 `body.db` | `cargo test` 后检查活体目录与 `git status` |
| **AC-6** | **三端 `1:1:1` 对齐** | Wave 5 新增治理/交接/回执动作在 CLI、MCP（非 `core` 域工具）与 Web REST/UI 保持 `1:1:1` 语义对齐，无幽灵命令或文档漂移 | 契约测试 + `make citizen-audit` |
| **AC-7** | **可观测记分卡闭环** | `FEATURE_CATALOG` 从 `18` 项精确扩展至 **`22` 项**；`CC-9_feature_scorecard_coverage` 校验全覆盖；`aopcc_recovery` / `budget_guard` / `failure_taxonomy` 修复后在回归测试与回放基准中消除误报 | `agent-body body evolution --features` + `make citizen-audit` |
| **AC-8** | **全链路门禁全绿** | `citizen_sync` 与 `make quality-gate` **`7/7` 全绿**，无新增 clippy 告警或测试回退 | `make citizen-audit && make quality-gate` |
