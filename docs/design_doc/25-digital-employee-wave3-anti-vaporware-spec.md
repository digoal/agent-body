# 25. 数字员工 Wave 3：反纸上谈兵（Anti-Vaporware）规格与演进路线图

> **状态**：Implemented in `7ffe340`（Wave 4 校准与企业级工作流演进见 [26-digital-employee-wave4-enterprise-workflow-spec.md](26-digital-employee-wave4-enterprise-workflow-spec.md)） · **版本基线**：`v1.4.3` · **日期**：2026-12-27（Asia/Shanghai）
> **适用范围**：旗舰版 `src/`（`feedback` / `hooks` / `body/perf` / `coordination` / `env` / `api` / `cli_handlers` / `web`）与 `scripts/` 门禁；**不触碰** `kernel/`、`contrib/`、`distributions/` 与 HTML 演说文件。
> **核心判断**：Wave 1/2 已把一批面向“数字员工可靠性”的 Hook 机制落盘，但当前主要矛盾不是缺新功能，而是**缺运行时归因、存在半接通断链、且无法用确定性数据证伪无效能力**。Wave 3 的主线是先修断链、先装零 Token 探针，再让每个能力接受 6 态裁决（`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`），用实证而非主观印象驱动留存、修复或淘汰。

---

## 一、第一性原理与外部灵感边界

把 Agent 当作长期值守的数字员工，真正的损失往往不在于单次问答失误，而在于三类慢性失血：
1. **静默空转**：机制上线后无人知道它是否被调用、调用后是否改善了下一跳结果，或是否仅增加注入 Token 税。
2. **局部断链**：慢路径接通而快路径未接通、部分工具名漏映射、跨端渲染丢弃提示，使设计意图在热路径失效。
3. **无护栏失控**：污染会话继续写持久化路径、同一失败命令反复重试、改完源码未验证就提交、长任务超预算无刹车。

因此，Wave 3 把“可观测先行”确立为 **Rule #16**：任何面向 Agent 行为干预的能力，必须同时定义 Primary KPI、Counter-Metric、Baseline、零 Token 采集源、归因窗口和裁决阈值；缺一即判定为 `Uninstrumented`，不得宣称“已生效”。

> [!NOTE]
> 本文提及的外部思路——Letta / Mem0 / Zep（记忆分层与状态持久化）、ReMe / Mem^p / CODESKILL（过程性记忆与技能沉淀）、CaMeL IFC（信息流控制与污点追踪）、worktree / lease（并发任务租约与隔离）——均为**设计思路借鉴（未在本仓库逐条核验外部 URL，已按 agent-body 定位重新设计）**。本文不引用未经本仓核验的外部指标或链接，所有数值锚点均来自本仓源码与确定性门禁实测。

---

## 二、数字员工视角需求清单（REQ-DE-01..08）

### REQ-DE-01：反纸上谈兵特征记分卡与慢漂移检测
- 在 `src/feedback/` 建立 `FEATURE_CATALOG`（14 个特征，见第四节）与 `FeatureScorecard` 评估器，输出 6 态裁决：`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`。
- 裁决必须同时考量主指标收益、反向指标护栏与注入 Token 成本净算（`net_benefit = saved_tokens - injected_tokens`），拒绝只统计“触发次数”的虚荣指标。
- **慢漂移检测**：读取最近 5 次 `scoring_model == "v2_endgame"` 的 `evolution_obs` 快照，取总分与各特征 Primary KPI 中位数作为参照；当**总分下跌 ≥ 5.0** 或**任一特征 KPI 相对中位数下跌 ≥ 10%** 时触发 `slow_drift` 告警，并在报告中标记退化来源（若处于 `Proven`，暂降为待复核 `Neutral`）。

### REQ-DE-02：零额外 Token 运行时遥测采集与注入归因
- 严格复用既有存储与日志面，**0 新增数据库表**：
  - `kernel_event_log` 既有/扩展流：`hook_telemetry`、`evolution_obs`、`task_claim`
  - `audit_events`（双域审计表，保持与 `kernel_event_log(stream="audit")` 等值）
  - `~/.agent-body/prescription_injections.jsonl`（处方注入与下一跳结果配对锚点）
- `HookTelemetryEvent`（`src/hooks/telemetry_sink.rs`）通过 `kind` 字段与 `event_type = "hook.telemetry.<kind>"` 扩展采集，不破坏已有 JSON 字段与反序列化兼容性；新增 kind 覆盖：`undo_checkpoint`、`preflight_edit`、`procedural_playbook`、`session_taint`、`handoff_verify`、`loop_breaker`、`verify_gate`、`budget_guard`、`task_claim`。
- 补齐 `classify_injection_source`（`src/hooks/prescription.rs:179`）标签，消除新提示落入 `"unknown"` 导致归因盲区；目标是将未识别注入占比压至 `< 5%`。
- 采集与裁决全链路 100% 确定性本地计算，**零 LLM Token 消耗**；单事件载荷控制在 1 KiB 以内，严禁记录明文命令或文件正文（仅存哈希、分类码、字节数与状态）。

### REQ-DE-03：Wave 1/2 已知缺陷修复
逐项修复已核实的断链与可靠性缺陷，且每项必须配套独立回归测试：
1. **CLI fast path 死代码 `lookup_pre_command_host_tip`**：当前仅在慢路径 `handle_pre_tool_with_storage`（`src/hooks/bridge_tool.rs:561`）调用，`try_pre_tool_fast` 未触发。需明确 fast/slow 分流语义并让高置信 host tip 在适用路径真实生效。
2. **`apply_patch` 工具映射一致性**：`src/hooks/bridge_tool.rs:599,725` 已纳入部分 post-tool 匹配，但需逐一核查并对齐 `pre_tool`、`preflight_edit`、`undo_checkpoint`、`session_taint`、`verify_gate` 全链路工具名归一化，避免经 `apply_patch` 的编辑绕过预检、快照与验证账本。
3. **`outline.rs` / `read_ledger_cross.rs` `fn fn` 重复关键字**：`src/hooks/read_ledger_cross.rs:408` 拼接 `format!("L{} {} {}", item.line, item.kind, item.label)`，而 `src/hooks/outline.rs` 的 `label` 已包含源码 `fn ` 前缀，导致输出 `L12 fn fn foo()`。修复格式化去重并补断言。
4. **AGY `native_render.rs` `rx_cache` 协议核查**：`src/hooks/connectors/native_render.rs:18-27` 在 `BridgeClient::Agy` 下直接提前返回 `canonical.clone()`，跳过 `pop_rx_cache`（目前仅在 `bridge_lifecycle.rs:169` 的 `PreInvocation` 消费）。需实测验证 AGY `PreToolUse` 返回 `allow` 时能否携带 `additionalContext`；若不支持，明确以 `deferred_inject` 标记降级至下一次 `PreInvocation`，不得静默丢弃提示。
5. **`undo_checkpoint` 并发安全、新建文件回滚与 GC**：补齐索引文件锁与临时文件原子 `rename`、记录 `existed_before`（支持回滚时删除原本不存在的新建文件）与 `group_id`（支持多文件成组回滚），并在 `env/gc` 接入过期快照与悬空索引回收。
6. **记忆/过程经验线性扫描改 FTS**：消除热路径对活跃记忆或过程剧本（`procedural_playbook`）的无索引全表扫描，优先复用既有 FTS5 索引与内存前缀过滤（0 新表、0 新 SPI）。

### REQ-DE-04：会话污点 v2（`session_taint`）
设计思路借鉴 CaMeL IFC（未在本仓库逐条核验外部 URL，已按 agent-body 定位重新设计）：
- 支持 `clear_session_taint`（显式人工/受控解除接口），每次解除必须写入双域审计与 `hook_telemetry(kind="session_taint")` 事件，严禁无痕清空。
- **持久化敏感路径写入升级**：被污染会话写入持久化配置或自动化执行路径（如 shell 启动脚本、CI 工作流、Hook 配置、git hooks、systemd/LaunchAgent plist 等）时，自动升级为 `ask`（必要时结合策略 `deny`）。
- **失败命令输出污点**：命令失败时的错误输出若携带外部不可信文本特征（如 curl/fetch/issue/网页内容回显），同样计入污点观察面，堵住“只染成功不染失败”的绕过口。
- 全生命周期状态变迁（标记、升级、拦截、解除、复发）均上报审计与遥测。

### REQ-DE-05：循环熔断器（`loop_breaker`）
- 新建 `src/hooks/loop_breaker.rs`（独立模块化文件，**0 新增行**至 `shell_guard*.rs`），基于会话内滚动窗口检测两类空转模式：
  1. **同失败命令重复**：同一归一化命令签名连续或窗口内失败达到 **3 次**。
  2. **编辑震荡**：针对同一目标文件在相近哈希或 edit→fail→edit 间反复震荡达到 **4 次**。
- 触发时返回 `decision: "ask"`，提示文案统一前缀 **`[agent-body 循环熔断]`**，明确给出触发签名、次数与建议换策略方向。
- 单测使用注入时钟，禁止 `sleep`；触发与放行后 60s 内是否强行重跑同命令写入 `hook_telemetry(kind="loop_breaker")`。

### REQ-DE-06：验证门禁（`verify_gate`）
- 新建 `src/hooks/verify_gate.rs`，维护会话级脏源码文件账本：发生源码编辑时登记对应文件哈希，观察到覆盖范围匹配的构建/测试命令以 `exit_code == 0` 完成时清零。
- 在 `git commit`、`git push` 或会话 `Stop` 检查点发现仍有未验证脏源码时触发干预，支持配置模式 `off | warn | strict`，**默认 `warn`**。
- 提示/拦截文案统一前缀 **`[agent-body 验证门禁]`**。
- 若某特征在实测中“忽略并继续 commit”比例持续过高，由 `feature_scorecard` 标记噪声并建议降级或改进检测粒度。

### REQ-DE-07：预算护栏（`budget_guard`）
- 新建 `src/hooks/budget_guard.rs`，按会话累计估算 Token/字节/步数消耗与配置预算对比：
  - 达到 **80%** 预算阈值：触发 `warn` 提醒收束范围、避免无效探索。
  - 达到 **100%** 预算阈值：触发 `ask`，要求确认继续或先输出断点交接胶囊。
- 提示/拦截文案统一前缀 **`[agent-body 预算护栏]`**。
- 若 `PreToolUse` 的当前客户端不支持 `allow` 携带 `additionalContext`，80% `warn` 降级至下一轮 `PreInvocation` 并标注 `deferred_inject`。

### REQ-DE-08：多端对等与一等公民 / SKILLS 进化
- **多端对等**：在不突破 `core` profile 冻结红线（10 工具 / 7 个 `body_state` action / schema `<4KiB`）的前提下，将 Wave 3 所需的只读查询与受控操作（如特征记分卡、污点状态/解除、验证账本、`task_claim` 租约查询/认领/释放）仅扩展至 `body_state` 的 `DEV` / `ALL` profile，并同步 CLI 与 Web REST/UI（0 新增顶层 MCP 工具、0 新增顶层 CLI 组）。
- **一等公民与门禁对齐**：在 `scripts/citizen_sync.py` 新增 **`CC-9_feature_scorecard_coverage`**，校验 `FEATURE_CATALOG` 中每个条目均具备完整 KPI/Counter-Metric/采集源定义且无断链；修复既有文档漂移（表数口径统一为 33、`body_state` action 数口径、版本号硬编码、`EVOLUTION_GUIDE` / `README.md` / `skills/` 登记同步）。
- **Rule #16 可观测先行**：写入 `skills/` 与开发规范门禁——新增干预类能力前必须先完成 `FEATURE_CATALOG` 注册与 `hook_telemetry` 埋点。

---

## 三、零 Token 可观测性与归因协议

### 3.1 数据面（纯复用，0 新表）

| 数据面 | 作用 | 关键约束 |
|---|---|---|
| `kernel_event_log` (`stream="hook_telemetry"`) | 记录 14 个特征的触发、决策、耗时、字节/估算 Token 与结果 | 单事件 ≤ 1 KiB；测试二进制默认隔离（`is_test_binary()`） |
| `kernel_event_log` (`stream="evolution_obs"`) | 保存 `v2_endgame` 纵向快照与 slow-drift 参照序列 | 仅 additive 字段，兼容历史 `v1_claims` / `v2_endgame` 快照 |
| `kernel_event_log` (`stream="task_claim"`) | `AtomicTaskClaimRegistry` 认领/续期/释放/超时事件 | 复用既有流，配对核算孤儿认领率 |
| `audit_events` | 记录 `clear_session_taint`、高危拦截与策略变更审计 | 保持与 `kernel_event_log(stream="audit")` 1:1 等值 |
| `~/.agent-body/prescription_injections.jsonl` | 记录每次提示注入来源、字节数、时间与会话 ID | 仅在非测试环境写活体路径；`classify_injection_source` 零大面积 `unknown` |

### 3.2 归因窗口与成本净算协议

1. **Next-hop 归因窗口（180s）**：对注入或干预事件（`distill`、`read_ledger`、`aopcc_recovery`、`procedural_playbook`、`preflight_edit`、`handoff_verify`、`verify_gate`、`budget_guard`），向后检索同一 `session_id` 在 **180 秒** 内的下一跳同类操作结果（成功、重试、完整重读或忽略）。
2. **Override 归因窗口（60s）**：对阻断/警示类干预（`shell_guard`、`session_taint`、`loop_breaker`、`token_guard`），向后检索 **60 秒** 内针对同一目标哈希或命令签名的强制覆盖/绕过重跑。
3. **注入 Token 成本净算**：
   `net_tokens = estimated_saved_tokens - estimated_injected_tokens`
   其中估算统一沿用 `token_audit_helpers::estimate_tokens` 确定性口径。任何声称省流的特征，若 `net_tokens <= 0` 或注入税过高，不得判为 `Proven`。
4. **诚实边界**：在未进行随机化分组的日常使用中，观测结果仅代表相关性，报表必须标注 `observational`；仅确定性哈希/状态配对（`undo_checkpoint`、`task_claim`、`handoff_verify` 事实核验）可标注为 `deterministic_verified`。

---

## 四、可观测先行：`FEATURE_CATALOG` 14 特征合约表

> 说明：以下 14 个 `feature_id` 为 Stage 1A `FEATURE_CATALOG` 与 `CC-9_feature_scorecard_coverage` 的精确唯一清单。阈值首版为待校准基线，集满 `n_min` 后按实测分布校准一次并记录于 `evolution_obs`。

| # | Feature ID | 归属模块 | Primary KPI | Counter-Metric | Baseline 定义 | 零 Token 采集源 | `n_min` | 归因窗口与成本净算 |
|---|---|---|---|---|---|---|---|---|
| 1 | `distill` | `hooks/distill` | 压缩比 ≥ 60% 且后续无完整重读 | 180s 内完整重读兜底率 ≤ 20% | 同类命令未蒸馏或历史平均原始输出字节 | `hook_telemetry(kind="distill")` | 50 | 180s next-hop；`saved_bytes - distill_overhead_bytes` |
| 2 | `read_ledger` | `hooks/read_ledger*` | 重复读拦截/切片建议命中率 ≥ 30% | 180s 内提示后仍整文件重读率 ≤ 30% | 启用提示前/首次读取同文件重复读比率 | `hook_telemetry(kind="read_ledger")` + `prescription_injections` | 50 | 180s next-hop；`avoided_read_tokens - hint_tokens` |
| 3 | `token_guard` | `hooks/token_guard` | 高噪命令改写后估算 Token 降幅 ≥ 20% | 60s 内同命令绕过/重跑率 ≤ 20% | 改写前原始输出估算 vs 改写后估算 | `hook_telemetry(kind="token_guard")` | 40 | 60s override；`saved_tokens - rewrite_hint_tokens` |
| 4 | `shell_guard` | `hooks/shell_guard*` | 高危命令命中后改道/放弃率 ≥ 60% | 60s 内同目标 override 率 ≤ 15% | 同会话无阻断危险命令分布（观测基准） | `hook_telemetry(kind="shell_guard")` + `audit_events` | 30 | 60s override；仅安全门控，计入误杀/覆盖成本 |
| 5 | `aopcc_recovery` | `hooks/cognitive_loop` + `hooks/prescription` | 处方注入后 180s 下一跳成功率 ≥ 50% | 180s 内同错误签名连续失败率 ≤ 40% | 同错误签名未命中处方的历史自愈率 | `prescription_injections.jsonl` + `hook_telemetry` | 30 | 180s next-hop；`avoided_retry_tokens - rx_tokens` |
| 6 | `handoff_verify` | `hooks/handoff_verify` | 接力胶囊“已证事实”核验覆盖率 ≥ 70% | 失实胶囊事实被直接采纳率 ≤ 5% | 当前 git HEAD/dirty/文件存在性确定性快照 | `hook_telemetry(kind="handoff_verify")` | 20 | 180s next-hop（确定性比对）；`capsule_tokens` 计入成本 |
| 7 | `procedural_playbook` | `hooks/procedural_playbook` | 命中剧本后任务/命令一次通过率提升 ≥ +10pp | 180s 内忽略提示并走失败路径率 ≤ 40% | 同命令/任务签名未命中剧本历史通过率 | `hook_telemetry(kind="procedural_playbook")` + `prescription_injections` | 30 | 180s next-hop；`avoided_retry_tokens - tip_tokens` |
| 8 | `preflight_edit` | `hooks/preflight_edit` | 预检告警阻止无效/冲突编辑比例 ≥ 15% | 告警后编辑仍失败或误报放弃率 ≤ 30% | 无预检告警的同类型编辑成功率 | `hook_telemetry(kind="preflight_edit")` | 30 | 180s next-hop；`avoided_rework_tokens - hint_tokens` |
| 9 | `undo_checkpoint` | `hooks/undo_checkpoint` | 回滚请求 SHA-256 完整还原率 ≥ 99%（含新建文件删除） | 回滚后内容不一致或索引损坏次数 = 0 | 编辑前文件快照哈希与存在性标记 `existed_before` | `hook_telemetry(kind="undo_checkpoint")` | 10 | 确定性哈希核验；磁盘占用与回滚耗时入成本 |
| 10 | `session_taint` | `hooks/session_taint` | 污染会话敏感写入/外发拦截率 ≥ 95% | `clear_session_taint` 后 180s 内复发率 ≤ 10% | 污点标记会话的高危动作总数与放行分布 | `hook_telemetry(kind="session_taint")` + `audit_events` | 20 | 60s override + 180s 复发窗；计入误报 `ask` 成本 |
| 11 | `loop_breaker` | `hooks/loop_breaker` | 触发 `[agent-body 循环熔断]` 后策略切换/终止率 ≥ 60% | 60s 内强制重跑同失败命令率 ≤ 25% | 触发前连续失败步数与 Token 消耗速率 | `hook_telemetry(kind="loop_breaker")` | 15 | 60s override + 180s next-hop；`avoided_loop_tokens - prompt_tokens` |
| 12 | `verify_gate` | `hooks/verify_gate` | 触发 `[agent-body 验证门禁]` 后补跑测试至 `exit=0` 率 ≥ 40% | 忽略告警直接 commit/push 率 ≤ 80%（>80% 判噪声） | 未经验证直接提交的历史比率 | `hook_telemetry(kind="verify_gate")` | 20 | 180s next-hop；`avoided_broken_commit - hint_tokens` |
| 13 | `budget_guard` | `hooks/budget_guard` | 80% 告警后会话收敛（≤ 120% 预算）率 ≥ 60% | 告警后无收敛且持续超支率 ≤ 40% | 同类会话无护栏消耗基线 | `hook_telemetry(kind="budget_guard")` | 15 | 180s next-hop / 会话结束结算；`overrun_saved - hint_tokens` |
| 14 | `task_claim` | `coordination/task_claim` | 并发认领冲突正确拒绝率 = 100% | 孤儿认领（超时未释放）率 ≤ 5% | 认领/续期/释放事件确定性配对 | `kernel_event_log(stream="task_claim")` + `hook_telemetry(kind="task_claim")` | 10 | 确定性租约配对；延迟与冲突拒绝数入成本 |

### 6 态裁决阈值公式

按以下确定性优先级逐条判定（先匹配者胜出）：

1. **`Uninstrumented`**：源码路径存在，但观测窗口内 `telemetry_events == 0` 且无有效采集源注册。
2. **`InsufficientData`**：已采集埋点，但 `sample_size < n_min`。
3. **`Harmful`**：`sample_size >= n_min` 且满足任一条件：`counter_metric > redline`、`net_tokens < 0`（对宣称省流类特征）、或相对基线结果显著恶化（`primary - baseline < -0.05`）。
4. **`Proven`**：`sample_size >= n_min`、`primary >= target`、`counter_metric <= redline`，且（对省流类特征）`net_tokens > 0`。
5. **`Vaporware`**：`sample_size >= n_min`、`trigger_count > 0`（常态触发），且 `primary < target` 并且 `primary - baseline <= 0.02`（无正向增益）。
6. **`Neutral`**：其余 `sample_size >= n_min` 情形（位于噪声带 `±5%` 内或正向但未达 `target`）。

> 慢漂移叠加规则：当 `v2_endgame` 最近 5 次快照中位数触发 `score_delta <= -5.0` 或某特征 `primary_kpi_rel_delta <= -10%` 时，在记分卡标记 `slow_drift = true`，并将 `Proven` 临时标为待复核 `Neutral`（不修改原始观测值）。

---

## 五、分析与进化闭环

记分卡裁决结果直接接入既有 `ProductEvolutionEngine` 决策队列（复用 `src/feedback/product_evolution_moats.rs` 现有动作语义）：

- **`Harmful` → P0 `FIX_DEBT`**：进入最高优先级修复队列，产出包含反指标证据与建议降级为 `warn`/`off` 的处方。**系统禁止静默自动关停功能**，降级/修复需人工确认。
- **`Vaporware` → P2 `SUNSET` / `ACTIVATE`**：对高触发低收益能力标记 `SUNSET`（评估收敛/移除或重做）；对具备明确护城河定位但尚未打通热路径的能力标记 `ACTIVATE`（补齐接通后再复评）。
- **Prometheus 指标导出**（`src/body/perf/metrics_export.rs`，与既有 `agent_body_product_evolution_*` 同源）：
  - `agent_body_feature_verdict_count{verdict="<proven|neutral|vaporware|harmful|insufficient_data|uninstrumented>"}`（gauge）
  - `agent_body_evolution_slow_drift_alerts`（gauge，当前触发慢漂移告警的项数）
- **CLI 消费入口**：在既有 `agent-body body evolution` 命令下新增 **`--features`** 参数（0 新增顶层 CLI 组），输出 14 特征记分卡、归因窗口统计、Token 净收益、慢漂移标记与 JSON 视图（配合既有 `--json`）。

---

## 六、逐模块演进路线图（M0 → M3）

| 模块 | M0 基线（规范/现状对齐） | M1 闭环（修断链/埋点/接线） | M2 自适应（6 态判决/联动） | M3 淘汰/晋升（门禁/长周期治理） |
|---|---|---|---|---|
| `feedback` | 定义 `FEATURE_CATALOG` 14 项与阈值常量 | 聚合 `hook_telemetry` / `evolution_obs` / `task_claim` / `prescription_injections` | 6 态裁决、5 快照慢漂移、`Harmful`/`Vaporware` 入决策队列 | 实测基线冻结、定期复评晋升或落日 |
| `hooks/telemetry_sink` | 盘点既有 `kind` 与写入隔离 | 扩展 9 类 `kind`、载荷 ≤ 1 KiB、脱敏与失败降级 | 输出按 180s/60s 归因窗口聚合视图 | 自动清理超期噪音指标并保底采样完整性 |
| `hooks/undo_checkpoint` | 确认无锁、缺 `existed_before`、无 GC | 加文件锁 + 原子 `rename`、`existed_before` + `group_id` | 支持成组回滚与 100% 哈希核验上报 | 与 `env/gc` 联动回收过期快照 |
| `hooks/preflight_edit` | 核查 `apply_patch` 缺口与无遥测 | 补全全工具名映射与 `hook_telemetry` / 注入标签 | 统计阻止无效编辑率与误报率 | 按判决优化高噪规则或收窄触发条件 |
| `hooks/procedural_playbook` | 确认 `lookup_pre_command_host_tip` 慢路径现状 | 打通 fast path、补 FTS/索引检索避免全表扫描 | 接入 180s 一次通过率对比与 Token 净算 | 低命中剧本自动降权/淘汰 |
| `hooks/handoff_verify` | 梳理胶囊字段与现有事实校验 | 上报核验覆盖率与失实采纳率 | 接入 `session_start` / `stop` 确定性核验 | 失实率超红线阻断直接采纳并提示重核 |
| `hooks/session_taint` | 梳理当前污点标记与阻断路径 | 落地 `clear_session_taint`、持久化敏感路径升级、失败输出污点 | 接入审计与复发率判定（60s override + 180s） | 持续对抗用例回归，零绕过晋升 |
| `hooks/loop_breaker` | 制定 3 次失败 / 4 次震荡阈值 | 新增模块、注入时钟、前缀 `[agent-body 循环熔断]`、`ask` + 遥测 | 统计循环终止率与 60s 强制重跑率 | 校准阈值消除误熔断 |
| `hooks/verify_gate` | 制定 `off\|warn\|strict`（默认 `warn`） | 脏文件账本、`exit=0` 清零、前缀 `[agent-body 验证门禁]` | 监控忽略率（>80% 判噪声）并反馈 | 默认模式评估晋升或规则细化 |
| `hooks/budget_guard` | 制定 80% warn / 100% ask 阈值 | 新增会话预算跟踪与前缀 `[agent-body 预算护栏]` | 评估收敛率与超支率，适配 `deferred_inject` | 按任务类型形成建议预算模板 |
| `coordination/task_claim` | `AtomicTaskClaimRegistry` 已存在但接线不全 | 接入 `body_state` DEV/ALL、CLI 子命令、Web REST 与遥测 | 监控冲突拒绝率 100% 与孤儿认领率 ≤ 5% | 超时自动回收并入多代理稳定面 |
| `env/gc` | 梳理既有保留/裁剪范围 | 接入 `undo_checkpoint` 快照与悬空索引 GC | 报表展示回收字节与孤儿清理数 | 定期健康检查纳入慢漂移观测 |
| `citizen_sync & skills` | 盘点 7 处门禁盲区与文档口径漂移 | 修复 `CC-1`..`CC-8` 口径与 `skills/` 登记漂移 | 新增 `CC-9_feature_scorecard_coverage` | 将 Rule #16 可观测先行固化为 CI 必过门禁 |

---

## 七、硬约束不变量清单

| # | 硬约束项 | 当前基线 | Wave 3 上限 / 要求 |
|---|---|---|---|
| H-1 | 数据库表数量（SQLite） | 33 | **+0**（严格保持 33 表） |
| H-2 | 存储 SPI 方法 | 66 core + 13 narrow | **+0** |
| H-3 | 顶层 MCP 工具 | 43 | **+0** |
| H-4 | `core` profile 冻结 | 10 工具 / 7 `body_state` actions / schema `<4KiB` | **完全冻结**（新动作仅入 DEV/ALL） |
| H-5 | 顶层 CLI 命令组 | 34 | **+0**（新能力走既有命令子命令/参数） |
| H-6 | `shell_guard*.rs` 行数 | 3062 | **≤ 3500**（Wave 3 目标 +0 新增行） |
| H-7 | 单个生产 Rust 文件行数 | 0 个 `>1000L` | **≤ 1000L** |
| H-8 | 生产代码 `.unwrap()` / `.expect()` | 0 | **0** |
| H-9 | 生产代码 `let _ =` 静默吞错 | 8 / 15 | **≤ 15**（核心自治/SQLite 目录必须为 **0**） |
| H-10 | HTML 演说文件 | — | **不改 HTML deck** |

---

## 八、验收标准、风险与回滚策略

### 8.1 验收标准
1. **文档与门禁**：`docs/design_doc/25-*.md`、`docs/README.md`、`docs/src_doc/roadmap-endgame-m0-m4.md` 同步完成；进入实施阶段前补齐根目录 `README.md` 与 `skills/agent-body-developer/SKILL.md` 的 `[Check G]` 登记，使 `python3 scripts/evolution_manifest.py --check` 达到 0 drift。
2. **代码与契约**：Stage 1A/1B/2 完成后，`FEATURE_CATALOG` 精确覆盖上述 14 个 feature ID；`make citizen-audit`（含 `CC-9_feature_scorecard_coverage`）、`make quality-gate`、`cargo test --locked --workspace` 全绿；不变量 H-1..H-10 全部满足。
3. **测试隔离**：所有写 `~/.agent-body/` 的代码必须先检查 `is_test_binary()`，测试期改写独立临时目录；时间窗口逻辑通过注入时钟验证，禁止 `sleep`；并发锁与原子 `rename` 配并发回归测试。
4. **观测真值**：Prometheus `/metrics` 导出 `agent_body_feature_verdict_count{verdict}` 与 `agent_body_evolution_slow_drift_alerts`；`agent-body body evolution --features`（及 `--json`）正常输出 14 项状态与归因摘要；AGY `PreToolUse` `rx_cache` 行为具备实测记录。

### 8.2 主要风险与回滚策略

| 风险 | 影响 | 缓解与回滚策略 |
|---|---|---|
| AGY `PreToolUse` `allow` 不支持携带 `additionalContext` | `warn` 级提示（预算 80%、验证门禁 warn、host tip）可能被客户端丢弃 | 实现期实测协议；不支持则统一降级至下一轮 `PreInvocation` 并打标 `deferred_inject`，`ask`/`deny` 保持原路径 |
| 新护栏（熔断/验证门禁/污点）误报过多影响体验 | 触发高频打扰或强行 override | 均提供 `off | warn | strict` 配置（`verify_gate` 默认 `warn`），可通过配置一键退回 `warn`/`off`，无需回滚二进制 |
| 观测数据无随机化导致误将相关当因果 | 误判 `Proven` 或误杀有效功能 | 报表强制标注 `observational`、要求 `n_min` 与净 Token 核算；裁决仅产出建议，绝不自动关停功能 |
| 遥测写入失败或锁竞争拖慢 Hook 热路径 | Hook 延迟飙升 | `busy_timeout = 250ms`、单事件 ≤ 1 KiB、写入异常仅告警降级不阻断主流程 |
| 增量变更违反冻结红线 | 膨胀表面复杂度 | 每次合入必跑 `evolution_manifest.py --check`、`citizen_sync.py --audit`、`code_hygiene.py`；违反立即回退 |
