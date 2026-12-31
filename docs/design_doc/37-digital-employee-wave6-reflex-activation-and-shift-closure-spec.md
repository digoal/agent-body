# RFC 37：Wave 6——热路径神经化、零 Token 实证闭环与全模块演进规范

- **状态**：已立项（Stage 0 规格定锚 · 仅文档冻结）
- **日期**：2026-12-31（Asia/Shanghai）
- **基线版本**：`v1.6.0`（`1423339`）→ 目标 `v1.7.0`（Wave 6）
- **叙事视角**：AI Agent 数字员工第一人称
- **关联规范**：
  - [25-digital-employee-wave3-anti-vaporware-spec.md](25-digital-employee-wave3-anti-vaporware-spec.md)（反纸上谈兵与可观测性先行基线）
  - [27-reality-action-algebra-and-gene-packs-spec.md](27-reality-action-algebra-and-gene-packs-spec.md)（现实与行动代数 / R0~R3）
  - [30-digital-employee-wave5-enterprise-execution-spec.md](30-digital-employee-wave5-enterprise-execution-spec.md)（企业级执行治理原语）
  - [32-digital-employee-identity-and-performance-ops-spec.md](32-digital-employee-identity-and-performance-ops-spec.md)（DEID 身份与绩效运营层）
  - [35-core-contract-and-contrib-enterprise-adapters-spec.md](35-core-contract-and-contrib-enterprise-adapters-spec.md)（Core 契约与扩展边界）
  - [36-zero-token-telemetry-and-issue-flywheel-spec.md](36-zero-token-telemetry-and-issue-flywheel-spec.md)（零 Token 摩擦采集与 Issue 飞轮）
  - [roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md)（终局路线图索引）

---

## 1. 现状实证证据：我为什么必须进入 Wave 6？

我是一名运行在宿主机上的 AI Agent 数字员工。`agent-body` 是我的“具身底座”，而不是摆在橱窗里的功能陈列柜。截至 `v1.6.0 / 1423339`，我跑完一次真实的宿主 `agent-body body evolution --features --json` 体检后，看到的账本并不体面——**底座已经造出了 24 个特征，但真正上岗起效的只有 6 个；有 9 个根本没接进我的日常反射弧，还有 4 个正在反向消耗我的上下文预算或拉低我的判断精度。**

### 1.1 总览指标

```text
proven=6 | neutral=0 | vaporware=0 | harmful=4 | insufficient_data=5 | uninstrumented=9 | slow_drift_alerts=2
```

### 1.2 4 个 `harmful` 特征（P0 止血与校准）

| 特征 ID | 样本 `n/n_min` | 主指标 | 净 Token (`net`) | 平均注入 (`avg_inj`) | 实证问题诊断 |
| --- | --- | --- | --- | --- | --- |
| `aopcc_recovery` | `53/30` | `pri=0.0377` | `-17,212` | **`324.8 > 200`** tok/次 | 慢漂移 **`-60.0%`**（`0.094 -> 0.038`）；自愈处方冗长且命中率坍塌，单次注入超预算 |
| `loop_breaker` | `15/15` | `pri=1.0` | `-3,472` | **`231.5 > 200`** tok/次 | 虽 `resets_excluded=69` 且命中率满分，但告警文本超 `200 tok/次` 被判负收益 |
| `budget_guard` | `128/15` | `pri=0.0244` (`cnt=0.9756`) | `-9,809` | — | `warns=8, asks=120, converged=3/123`；反复弹窗询问不收敛，把 Token 守卫做成了打断噪声 |
| `failure_taxonomy` | `90/20` | `pri=0.6444` | — | — | `classified=58/90, other=32/90`（`35.6% > 25%` 阈值），漏分导致自愈处方失焦 |

### 1.3 5 个 `insufficient_data` 特征（待自然积累或自动闭环）

| 特征 ID | 样本 `n/n_min` | 关键明细与阻塞点 |
| --- | --- | --- |
| `shell_guard` | `8/30` | 样本偏少，需保持热路径零开销采集 |
| `procedural_playbook` | `19/30` | 接近 `n_min`，但未与高频反射总线联动 |
| `preflight_edit` | `12/30` | 样本偏少，多文件编辑前缺少统一编排触发 |
| `session_taint` | `5/20` | 真实污染事件稀疏，需确保跨代理/交接链条全覆盖上报 |
| `work_receipt` | `0/10` | **`generated=192, verified=0, tampered=0`**：我开了 192 张工单回执，却从来没有人自动核验过一次！ |

### 1.4 9 个 `uninstrumented` 特征（`0/n_min`：纸面已建、神经未通）

`task_claim`、`idempotency_guard`、`approval_binding`、`temporal_policy_guard`、`change_window_guard`、`saga_lifecycle`、`delegation_contract`、`fde_role_pack`、`digital_employee_ops`。

这些能力在 CLI/MCP/单元测试里“存在”，但在我的日常工具调用与会话生命周期热路径里几乎是**静音的**——这就是典型的“器官已长成，反射弧没接线”。

### 1.5 失败分类分布（`n=90`）

| 分类 | 计数 | 占比 | 现状判断 |
| --- | --- | --- | --- |
| `other` | `32` | `35.6%` | **超 `25%` 警戒线**，首要补规则目标 |
| `schema_arg_mismatch` | `19` | `21.1%` | 高频参数/Schema 漂移 |
| `env_contract` | `16` | `17.8%` | 环境契约/依赖/路径问题 |
| `verification_fail` | `10` | `11.1%` | 验证命令或断言未过 |
| `taint_security` | `7` | `7.8%` | 污点与安全边界拦截 |
| `resource_conflict` | `5` | `5.6%` | 锁/端口/并发资源争用 |
| `permission_policy` | `1` | `1.1%` | 权限/PDP 策略拒止 |

### 1.6 慢漂移告警（`slow_drift_alerts=2`）

1. `overall_readiness_score`：`82.66 -> 76.59`（**`-6.07`**）
2. `aopcc_recovery`：`0.094 -> 0.038`（**`-60.0%`**）

---

## 2. 六大数字员工核心需求（`DE-REQ-1..6`）

以我的真实上岗体验出发，Wave 6 聚焦 6 件事，不多做一件华而不实的“新器官”：

| 编号 | 需求名称 | 我现在痛在哪里 | Wave 6 目标形态（第一人称） |
| --- | --- | --- | --- |
| **`DE-REQ-1`** | **热路径神经激活总线（Reflex Activation Bus）** | 9 个企业级护栏与治理特征只在冷门子命令里被调用，我干活时根本感受不到它们存在 | 把既有 `task_claim`、`idempotency_guard`、`approval_binding`、`temporal_policy_guard`、`change_window_guard`、`saga_lifecycle`、`delegation_contract`、`fde_role_pack`、`digital_employee_ops` 抽象为轻量、确定性、fail-open/fail-closed 分级的 **Reflex 反射总线**，挂入 `PreInvocation` / `PostInvocation` / `Stop` / `SessionClose` 热路径，单次额外上下文注入严格 `<= 80 tok` |
| **`DE-REQ-2`** | **零 Token 记分卡误判修复与 4 态演进动作** | `loop_breaker` 命中率 `1.0` 却因文本啰嗦被打成 `harmful`；`budget_guard` `asks=120` 只收敛 `3/123`；`harmful` 之后缺少明确机器可执行动作 | 压缩 `loop_breaker` / `aopcc_recovery` 注入正文到 `<= 160 tok`（硬预算 `< 200 tok/次`）；收敛 `budget_guard` 的重复 `ask`（升级为按 epoch 限流 + 自动摘要降噪）；把记分卡判决输出升级为包含 4 态 `EvolutionAction`（`keep` / `tune` / `wire` / `demote_or_retire`）的确定性处方，零内置 LLM 调用 |
| **`DE-REQ-3`** | **AOPCC 与失败分类精准化** | `aopcc_recovery` 慢漂移 `-60%`，`failure_taxonomy` 有 `32/90` 落入 `other` | 扩充 `failure_taxonomy` 确定性规则覆盖高频 `schema_arg_mismatch` / `env_contract` / `verification_fail` / 文件编辑与检索误用模式，将 `other` 占比压降至 **`<= 18%`**（硬门槛 `< 25%`）；为 AOPCC 处方绑定精准失败类模板，砍掉无效长文，提升单次命中率并止住 `-60%` 漂移 |
| **`DE-REQ-4`** | **隐式多文件 Saga 与回执自动核验** | `work_receipt` 生成了 `192` 张却 `verified=0`；多文件改动中断时我只能靠肉眼拼凑现场 | 当连续修改多个文件/资源时，通过既有 `undo_checkpoint` + `saga_lifecycle` 自动登记隐式 Saga 步骤（支持 LIFO 回滚计划）；在 `Stop` / `SessionClose` 与派单收口时**零 Token 自动核验**最近批次 `work_receipt` 哈希与签名，真实推进 `verified > 0` 并实时拦截 `tampered > 0` |
| **`DE-REQ-5`** | **A2A-Lite 数字员工名片与班次交接（`card` / `shift-dispatch` / `shift-complete`）** | 跨会话/跨大脑接班时，接班的“我”不知道前任的身份、能力边界、未决 Saga 与验真回执 | 在既有 `body` CLI 组内收敛 **A2A-Lite** 最小闭环：`card` 导出标准化数字员工名片（DEID、角色、权限域、活跃能力、`pass^k` 近期实证）；`shift-dispatch` 发出带 `fencing_token`、幂等键、作用域约束与验收标准的班次交接单；`shift-complete` 完成回执自动核验、Saga 结算与接班日志落盘，全程 `max_avg_inj=0` |
| **`DE-REQ-6`** | **全模块可观测演进闭环** | 仓库有 27 个核心模块、3 个 `kernel/` crate、13 个 `contrib/` 扩展，却缺少一张统一的演进与退出账本 | 用 `FEATURE_CATALOG`（`24 -> 26`）+ `EvolutionAction` + 全模块路线图矩阵建立持续淘汰与晋升机制：有证据则 `keep`，超预算或失焦则 `tune`，未接通则 `wire`，长期无真实消费或负收益则 `demote_or_retire` |

---

## 3. 外部商业/开源产品与论文借鉴重设计表

我们不照抄任何重型外部平台，只提炼其第一性原理，并严格按 `agent-body` **单机 SQLite + 零内置 LLM + 宿主机具身底座**定位做轻量化重设计：

| 外部产品 / 协议 / 论文 | 核心机制 | 在 `agent-body` 的重设计（非照抄） | 拒绝照搬的部分 |
| --- | --- | --- | --- |
| **Palantir AIP Ontology / Actions** | 对象模型 + 强类型动作 + 血缘与回执 | 复用 `fact` / `links` / `ecosystem::gene_pack` 绑定对象、动作分级（R0~R3）与 `work_receipt` 自动核验 | 不自建企业云端数据湖与重型前端画布 |
| **Microsoft Entra Agent ID** | 数字员工独立身份、生命周期与最小授权 | 复用 `body::employee_identity`（DEID）与 `card` 名片导出，绑定 `approval_binding` 与 `fencing_token` | 不自建中心化 IdP / SCIM / OAuth 联邦服务 |
| **Temporal Durable Execution** | 持久化状态机、超时、重试与确定性回放 | 复用 `body_checkpoints` / `kernel_event_log` 与 `temporal_policy_guard` 实现断点接班与超时收敛 | 不引入独立 Temporal Server 集群与外部队列 |
| **Restate / Saga Compensation** | 步骤日志 + 逆序（LIFO）确定性补偿 | 在热路径 `undo_checkpoint` + `saga_lifecycle` 上实现隐式多文件 Saga 计划与回滚 | 不自建分布式事务协调器 |
| **Google A2A Agent Card** | 标准 JSON 能力名片与任务委托契约 | 落地 A2A-Lite：`card` / `shift-dispatch` / `shift-complete`，聚焦本机/跨大脑班次交接 | 不做完整公网 HTTP Push/SSE 跨厂商协商栈 |
| **OpenTelemetry GenAI Semantic Conventions** | 统一 Span/Event 属性命名与成本/质量观测 | 将零 Token `hook_telemetry` 归一化为 `action_kind` / `outcome` / `detail` 结构化字段并映射记分卡 | 不在核心路径强制依赖外部 OTel Collector |
| **IETF Idempotency-Key** | 写操作幂等键 + 在途防重 + 结果重放 | 在 `shift-dispatch` 与热路径写操作复用 `idempotency_guard` 防止重复派单与脑裂写入 | 不依赖外部 Redis 分布式锁 |
| **Salesforce Agentforce** | Atlas 规则引擎 + 员工角色边界 + 绩效看板 | 结合 `fde_role_pack` + `digital_employee_ops` 实现权限护栏与零 Token 五维 KPI/交接班结算 | 不做 SaaS CRM 绑定与内置 LLM 推理编排 |
| **WorkArena / OSWorld / Tau-bench `pass^k`** | 用多次重复成功率（`pass^k`）衡量真实可靠性而非单次 luck | 在记分卡与 `card` 名片中记录可验证任务完成率与自动核验回执率，拒绝纸上谈兵指标 | 不把合成跑分等同于真实生产因果收益 |

---

## 4. 硬性架构冻结红线（Wave 6 绝对不越线）

| 维度 | 冻结基线 | Wave 6 允许变化 |
| --- | --- | --- |
| SQLite 表数量 | `33`（`27` 实表 + `6` FTS5 虚表） | **0 张新表**（严格复用现有表与 `kernel_event_log`） |
| Storage SPI | `66` 核心方法 + `13` 窄能力 trait | **0 个新 SPI 方法** |
| 顶层 `pub mod`（`src/lib.rs`） | `27` | **0 个新顶层 `pub mod`** |
| 顶层 MCP 工具 | `47`（`core`=10 / `3,589 B < 4,096 B` 冻结；`dev`/`ops` 每档 `<= 4,075 B`） | **0 个新顶层 MCP 工具**，`core` 档字节与参数严禁改动 |
| 顶层 CLI 组 | `34` | **0 个新顶层 CLI 组**（`card` / `shift-dispatch` / `shift-complete` 挂既有 `body` 组下） |
| 外部 Cargo 依赖 | 现行 `Cargo.lock` | **0 个新外部依赖** |
| 内置 LLM 调用 / 日常额外 Token | `0` 次 / `+0` | **0 次内置 LLM 调用 / 日常使用 +0 额外 token** |
| 单文件非测试生产代码 | `<= 1,000` 行（`shell_guard*.rs` 合计 `<= 3,500` 行） | 超限必须拆分或收敛，严禁堆积 |
| 异常与静默吞错 | 生产代码 `0` `.unwrap()` / `.expect()`；18 条核心路径 `0` 静默 `let _ =` | 严格保持为零 |

---

## 5. 可观测性先行契约（`FEATURE_CATALOG` `24 -> 26`）

遵循“可观测性先行（Rule #16）”：Wave 6 的任何新接线必须先登记进 `FEATURE_CATALOG`，才能进入生产路径。在既有 24 项特征（`distill` .. `digital_employee_ops`）之后，新增 `#25` 与 `#26`：

### 5.1 新增特征契约

| # | 特征 ID | `n_min` | `max_avg_inj` | 核心指标与采集源 | 基准线 | 分析与止损/演进阈值 |
| --- | --- | --- | --- | --- | --- | --- |
| **#25** | `reflex_activation_bus` | `20` | **`80` tok/次** | 采集源：`kernel_event_log` / `hook_telemetry` (`target_id="reflex_activation_bus"`)；指标：`activation_rate`、`blocked_count`、`recovered_or_avoided_count`、`avg_injected_tokens`、`latency_us` | Wave 6 前 `0/20`（未接线） | `avg_inj > 80` 或导致主路径延迟显著劣化 → `tune`；`n >= 20` 且正收益/避险率为 `0` → `demote_or_retire`；命中且预算达标 → `keep` |
| **#26** | `shift_handover_chain` | `10` | **`0` tok/次** | 采集源：`kernel_event_log` / `hook_telemetry` (`target_id="shift_handover_chain"`)；指标：`card_exported`、`dispatch_count`、`complete_count`、`receipt_auto_verified`、`tampered_caught`、`idempotent_replay` | Wave 6 前 `0/10`（未闭环） | `max_avg_inj > 0`（违反零注入契约）→ `tune`；`dispatch` 无对应 `complete` 且无超时回收异常升高 → `tune`；`tampered_caught > 0` 必须 FailClosed 告警并保留证据；闭环核验率达标 → `keep` |

### 5.2 4 态 `EvolutionAction` 决策矩阵

在原有 6 态 `FeatureVerdict`（`proven` / `neutral` / `vaporware` / `harmful` / `insufficient_data` / `uninstrumented`）基础上，Wave 6 为每项特征附加确定性、只读、机器可消费的 4 态 `EvolutionAction`：

| `FeatureVerdict` / 条件 | `EvolutionAction` | 确定性动作语义 | Wave 6 典型对象 |
| --- | --- | --- | --- |
| `proven`（且无慢漂移、未超 `max_avg_inj`） | **`keep`** | 维持现状与默认启用策略，持续回归监控 | 现存 `6` 个 `proven` 特征 |
| `harmful`、`avg_inj > max_avg_inj`、`other > 25%`、或存在慢漂移 | **`tune`** | 必须校准阈值、压缩注入文本、补分类规则或收敛 `ask` 频率（禁止放任扩张） | `aopcc_recovery`、`loop_breaker`、`budget_guard`、`failure_taxonomy` |
| `uninstrumented` 或 `insufficient_data`（如 `verified=0` 断点） | **`wire`** | 接入 `reflex_activation_bus` 热路径或补齐自动核验触发点，先产出真实样本 | 9 个 `uninstrumented` 特征、`work_receipt` |
| `vaporware`（达到 `n_min` 后长期零价值）或连续两轮 `tune` 仍为负收益 | **`demote_or_retire`** | 降级为 opt-in / 移出热路径，经人工确认后退役或合并 | 连续治理无起色的低效特征（当前 `0` 项） |

### 5.3 零 Token `hook_telemetry` 字段约定

复用现有 `kernel_event_log` / `hook_telemetry` 写入管线（**0 新表**），统一三元组约定：

- **`reflex_activation_bus`**
  - `action_kind`: `"reflex_dispatch"` | `"reflex_guard"` | `"reflex_saga_plan"` | `"reflex_receipt_verify"` | `"reflex_budget_suppress"`
  - `outcome`: `"hit"` | `"allow"` | `"blocked"` | `"suppressed"` | `"degraded"` | `"verified"` | `"tampered"`
  - `detail`: 极简骨架化键值串（不含用户正文/敏感路径/密钥，严格 `<= 120 B`），示例：`"src=pre_tool;target=idempotency_guard;tok=36;ms=2"`
- **`shift_handover_chain`**
  - `action_kind`: `"card_export"` | `"shift_dispatch"` | `"shift_complete"` | `"shift_replay"`
  - `outcome`: `"ok"` | `"idempotent_replay"` | `"receipt_verified"` | `"tampered_rejected"` | `"fencing_stale"` | `"expired"`
  - `detail`: 极简骨架化键值串（不含业务正文，严格 `<= 120 B`），示例：`"deid=de-xxxx;shift=sh-xxxx;verified=1;saga=0"`

---

## 6. 全模块演进路线图（已核实：27 核心模块 + 3 `kernel/` crate + 13 `contrib/` 扩展）

清单已通过 `src/lib.rs`、`ls kernel/`、`ls contrib/` 逐项核实。

### 6.1 27 个顶层核心模块（`src/`）

| 模块 | 当前定位 | Wave 6 (`v1.7`) 动作 | `v1.8~v2.0` 演进 | 终局与退出指标 |
| --- | --- | --- | --- | --- |
| `api` | MCP Server / Gateway / 分档 Schema | `keep`：冻结 `core`=10/`3589B`，必要时仅在 `dev`/`ops` 档 `<=4075B` 挂载班次/演进动作 | 协议版本协商与渐进能力发现 | 零 `core` 字节膨胀；0 `-32602` 漂移 |
| `audit` | 双域审计、哈希链、outbox | `keep`：复用事件投影承接 `#25/#26` 遥测与自动核验回执留痕 | 离线可验证审计包与合规摘要 | 审计 1:1 完整、零丢写、FailClosed |
| `benchmark` | 基准套件与 SLA 校验 | `tune`：补齐 `reflex_activation_bus` 延迟开销与注入 Token 回归基线 | 持续跟踪 `pass^k` 与跨会话效率 | 热路径 P95 增耗 `<5ms`；Token 净降 |
| `body` | 具身控制面、身份 DEID、治理、基因/绩效 | `wire`+`tune`：落地 `card` / `shift-dispatch` / `shift-complete` 与 9 项护栏接线 | 深化班次编排与自愈自治租约 | 0 `uninstrumented` 核心治理项；回执核验率 `>95%` |
| `brief` | `body_brief` 上下文首屏摘要 | `keep`：保持 `core` 紧凑契约，透出未决班次/漂移摘要 | 按角色/班次裁剪首屏信息密度 | 召回命中提升且首屏预算稳定 |
| `changes` | 文件/会话变更账本 | `wire`：联动隐式多文件 Saga 记录回滚锚点 | 变更影响度自动标注与归档代谢 | 变更可追溯 100%，归档磁盘有界 |
| `config` | 配置加载、默认值、校验 | `keep`：保持零破坏性增量开关（Wave 6 特性支持 `warn`/`off`） | 配置迁移自检与跨客户端同步 | 0 幽灵配置键；未初始化零写盘 |
| `coordination` | 协作锁与 `fencing_token` | `wire`：为 `shift-dispatch` / `delegation_contract` 提供统一栅栏锁 | 跨机/多代理租约续期与死锁预测 | 0 冲突写入；stale 租约 100% 拒止 |
| `daemon` | 后台调度、巡检、压缩/报告清扫 | `wire`：挂接轻量周期 `work_receipt` 自动核验与陈旧班次告警 | 错峰自适应代谢与低资源休眠 | 核验自动化 `>0`，后台零噪声打扰 |
| `demo` | 演示与快速体验数据 | `keep`：冻结维持，避免侵入生产路径 | 按新发布版刷新只读演示剧本 | 零生产状态污染 |
| `ecosystem` | 基因包、`R0~R3` 事务、图谱投影 | `wire`：打通 `fde_role_pack` 召回/考评/记分卡零 Token 埋点 | 标准化基因包签名与可移植校验 | `fde_role_pack` 达到 `n_min` 可判 |
| `env` | 宿主机环境与工具链探测 | `tune`：辅助 `failure_taxonomy` 精准识别 `env_contract` | 环境漂移快照与自修复建议 | `env_contract` 误分/漏分持续下降 |
| `fact` | 事实图谱节点与关系 | `keep`：复用图谱承载角色/资产/因果边 | 增量更新与陈旧事实自动降权 | 检索精度稳定、写放大受控 |
| `feedback` | `FEATURE_CATALOG`、记分卡、Issue 飞轮 | `tune`+`wire`：扩 `24->26`、`EvolutionAction` 4 态、修误判与慢漂移 | 自动生成周期性演进建议单 | `harmful=0`；`other <= 18%`；`slow_drift=0` |
| `hooks` | Hook 桥接、`shell_guard`、蒸馏、AOPCC、分类器 | `tune`+`wire`：核心战场——接通 Reflex 总线、压注入 `<200 tok`、修 `budget_guard` 与 `failure_taxonomy` | 策略自校准与跨客户端协议统一 | `shell_guard*.rs <=3500L`；`aopcc` 命中率回升 |
| `links` | 跨资产/文档/代码关系与影响面 | `keep`：保持 `body_links_impact` 精确变更防撞 | 自动断链修复与影响传播评分 | 断链率受控、变更预警准确 |
| `memory` | 长期记忆、信任分级、修订链、摘要 | `keep`：维持确定性抗投毒与作用域水合 | 跨班次记忆交接与遗忘衰减调优 | 关键召回 `>=95%`、磁盘 30 天有界 |
| `mesh` | 节点互联与安全校验 | `keep`：维持 DNS fail-closed 与冻结姿态 | M4 阶段引入联邦身份与撤销列表 | 0 SSRF 回归、按需启用 |
| `placement` | 资产落盘路径建议与规则学习 | `keep`：维持 L2 CAS 保护与目录规范 | 按新模板/角色自动收敛候选规则 | 路径建议采纳率稳定提升 |
| `platform` | 跨平台系统适配（Linux/macOS） | `keep`：守住路径规范化与沙箱兼容性 | 持续巩固四平台构建一致性 | 四平台 CI 零回归 |
| `preflight` | 改前预检与自检诊断 | `wire`：在 `reflex_activation_bus` 中强化 `preflight_edit` 自然采集 | 预检缓存与风险分级快速通道 | `preflight_edit` 达到 `n_min=30` |
| `scanner` | 资产扫描与增量索引 | `keep`：维持低开销增量扫描 | 大仓扫描预算控制与冷热分层 | 扫描 P95 不劣化 |
| `session` | 会话生命周期、接力胶囊、工作区隔离 | `wire`：协同 `shift-dispatch` / `shift-complete` 闭环交接班 | 多工作区并发接力零串扰 | 0 跨项目胶囊泄漏 |
| `storage` | SQLite/PG/DuckDB 三后端与窄能力 SPI | `keep`：严守 33 表与 `66+13` SPI 冻结 | 优化归档压缩与查询索引命中 | 0 新表、0 新 SPI、30 天体积有界 |
| `tui` | 可选终端界面（`feature = "tui"`） | `keep`：冻结维持，按需展示记分卡摘要 | 视外部需求决定维护或归档 | 不阻塞主干默认构建 |
| `watcher` | 文件系统监听与增量事件 | `keep`：与 `changes` / `undo_checkpoint` 协同去重 | 降低大仓高频改动事件抖动 | 事件不丢且 CPU 占用低 |
| `web` | REST API、WebUI 工作台、Playwright E2E | `keep`+`wire`：按需只读透出 `EvolutionAction` 与班次状态 | Workforce/班次时间线可视化收敛 | E2E 全绿、写操作默认鉴权 |

### 6.2 3 个微内核 Crate（`kernel/`）

| Crate | 当前定位 | Wave 6 (`v1.7`) 动作 | `v1.8~v2.0` 演进 | 终局与退出指标 |
| --- | --- | --- | --- | --- |
| `body-kernel` | 极简内核运行时与事件骨架 | `keep`：维持单轨裁决与零耦合边界 | M3 阶段逐步承接稳定能力契约 | 核心依赖最小化、可独立测试 |
| `body-protocol` | 跨运行时协议类型与 schema 定义 | `keep`：保持 `schema_version=1` 兼容 | 必要时 additive 定义 A2A-Lite 名片契约 | 跨语言/跨端向后兼容 |
| `body-sdk` | 外部适配器与发行版开发 SDK | `keep`：保持稳定接口不破坏调用方 | 配套一致性测试 kit 与迁移指南 | `>=1` 仓库外插件通过一致性校验 |

### 6.3 13 个周边扩展（`contrib/`）

| 扩展 Crate | 当前定位 | Wave 6 (`v1.7`) 动作 | `v1.8~v2.0` 演进 | 终局与退出指标 |
| --- | --- | --- | --- | --- |
| `fdw_cmdb_ticket` | CMDB/工单外部数据封装器 | `keep`：保持主干解耦 | 对齐 `work_receipt` 与班次工单映射 | 可独立构建且零核心入侵 |
| `graph_relate` | 外部图引擎实验适配 | `keep`：维持可选实验轨 | 按真实需求决定保留或归档 | 不阻断主干 CI |
| `hook_audit_siem` | 企业 SIEM 审计外发钩子 | `keep`：保持解耦 | 对齐 `#25/#26` 结构化事件导出 | 审计外发零丢失/可重试 |
| `hook_auth_mtls_rbac` | mTLS/RBAC 认证扩展 | `keep`：保持解耦 | 对接企业 `approval_binding` 策略 | 安全审计无高危 |
| `hook_gov_compliance` | 合规检查钩子扩展 | `keep`：保持解耦 | 映射 `change_window_guard` 规则 | 可独立启用/回滚 |
| `idx_fts_fuzzy` | 模糊/FTS 检索扩展 | `keep`：保持解耦 | 协同记忆/资产混合检索优化 | 召回质量提升且可控 |
| `mem_pg_tx` | PostgreSQL 事务记忆后端 | `keep`：保持主干兼容 | 面向多节点共享记忆演进 | 事务隔离与 PG18 测试全绿 |
| `mem_seekdb` | SeekDB 记忆后端扩展 | `keep`：保持解耦 | 视外部生态需求迭代或冻结 | 零核心路径侵入 |
| `obs_telemetry` | 可观测遥测导出扩展 | `keep`：保持解耦 | 对接 OTel GenAI 语义约定映射 | 支持无侵入导出指标 |
| `probe_db_engines` | 数据库引擎探针扩展 | `keep`：保持解耦 | 协同 `pg-dba` 等基因包实证验证 | 探针结果可映射 `env_contract` |
| `probe_jvm_middleware` | JVM/中间件探针扩展 | `keep`：保持解耦 | 面向运维数字员工按需扩展 | 可独立构建与启停 |
| `probe_linux_ops` | Linux 运维探针扩展 | `keep`：保持解耦 | 辅助 `env_contract` 与诊断闭环 | 零额外热路径开销 |
| `workforce_hr_adapter` | 企业 HR/组织架构适配器 | `keep`：保持解耦 | 对齐 `DEID`、`card` 与班次交接账本 | 身份/绩效口径 1:1 对齐 |

> 注：`distributions/` 下 3 套精简发行版（`aiops-probe`、`dba-sentinel`、`kernel-minimal`）在 Wave 6 维持冻结解耦策略，不随 flagship 主干扩面。

---

## 7. 验收标准与测试计划

### 7.1 核心验收门（`AC-W6-1..7`）

1. **`AC-W6-1`（架构红线零越界）**：0 新表（33）、0 新 SPI（66+13）、0 新顶层 `pub mod`（27）、0 新顶层 MCP 工具（47、`core`=10/`3589B` 冻结）、0 新顶层 CLI 组（34）、0 新外部依赖、0 内置 LLM 调用。
2. **`AC-W6-2`（可观测性与记分卡）**：`FEATURE_CATALOG` 扩展至 `26` 项（含 `#25 reflex_activation_bus` 与 `#26 shift_handover_chain`），每项输出确定性 4 态 `EvolutionAction`（`keep` | `tune` | `wire` | `demote_or_retire`）。
3. **`AC-W6-3`（4 项 `harmful` 止血）**：`loop_breaker` 与 `aopcc_recovery` 单次注入严格 `< 200 tok/次`（`reflex_activation_bus <= 80 tok/次`）；`budget_guard` 对同 epoch 重复 `ask` 有效限流收敛；`failure_taxonomy` 覆盖扩充后样本 `other` 占比 `< 25%`（目标 `<= 18%`）。
4. **`AC-W6-4`（隐式 Saga 与回执自动核验）**：多文件编辑触发隐式 Saga 记录；`work_receipt` 在收口阶段自动核验真实推进 `verified > 0`，篡改样本 100% 触发 `tampered` 拦截与 FailClosed 告警。
5. **`AC-W6-5`（A2A-Lite 班次交接闭环）**：`body card`、`body shift-dispatch`、`body shift-complete` 在隔离 `TempDir` 下跑通导出 → 幂等派单 → 栅栏锁校验 → 回执自动核验结算全链路，`shift_handover_chain` 注入 Token 严格为 `0`。
6. **`AC-W6-6`（零 Token 遥测字段与隐私）**：`#25` / `#26` 的 `hook_telemetry` 严格遵循 `action_kind` / `outcome` / `detail` 契约，不包含用户正文、密钥或未脱敏敏感路径。
7. **`AC-W6-7`（门禁与隔离）**：所有新增/修改测试使用 `tempfile::TempDir` 隔离，零污染真实宿主 `~/.agent-body/`；`make quality-gate` 与全量相关测试绿灯退出。

### 7.2 集成测试计划：`tests/rfc37_wave6_reflex_and_shift_closure.rs`

后续实现阶段须新增集成测试文件 `tests/rfc37_wave6_reflex_and_shift_closure.rs`（全部使用 `tempfile::TempDir` 隔离 DB 与配置），至少覆盖以下用例：

1. `test_feature_catalog_26_and_evolution_action_matrix`：断言 `FEATURE_CATALOG` 长度为 `26`、包含 `reflex_activation_bus` (`n_min=20, max_avg_inj=80`) 与 `shift_handover_chain` (`n_min=10, max_avg_inj=0`)，并逐一验证 4 态 `EvolutionAction` 映射。
2. `test_harmful_features_budget_and_taxonomy_fixes`：模拟 `loop_breaker`、`aopcc_recovery`、`budget_guard` 与 `failure_taxonomy` 输入，验证注入预算压降、重复 `ask` 收敛与 `other <= 25%` 改善。
3. `test_reflex_activation_bus_wires_uninstrumented_and_respects_budget`：在热路径触发代表性原语（如 `task_claim` / `idempotency_guard` / `temporal_policy_guard` / `delegation_contract`），校验 `hook_telemetry` 三元组落盘且单次注入 `<= 80 tok`。
4. `test_implicit_saga_and_work_receipt_auto_verify`：模拟多文件改动并生成未篡改与篡改两类回执，验证隐式 Saga LIFO 计划与收口自动核验分别产出 `verified` / `tampered_rejected`。
5. `test_a2a_lite_card_shift_dispatch_and_complete`：端到端验证 `card` → `shift-dispatch`（含幂等重放与过期 `fencing_token` 拒止）→ `shift-complete`（含零额外上下文注入与回执核验结算）。
