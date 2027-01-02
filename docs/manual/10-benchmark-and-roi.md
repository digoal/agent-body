# 10 — 实证 Benchmark 对照评测与生产效能存证账本

> 对应规约：[README.md 规约 #18](../../README.md) · 架构规格：[10-benchmark-spec.md](../design_doc/10-benchmark-spec.md) · 当前标准：**`Benchmark v4.1`**

---

## 一、为什么需要三轨实证体系？

AI 基础设施最容易陷入“自说自话”的宣传陷阱：写死几个漂亮的百分比，却拿不出同机对照数据和日常流水凭证。**Agent Body（Agent 本体）** 通过 **三轨实证闭环** 确保每一项收益都 100% 有据可查：

1. **轨道 A — 实验室可复现 A/B 对照基准 (`BenchmarkEngine`)**：
   - 在同一宿主机上真实运行 **Without Agent Body（裸奔等价命令/遍历/绑定碰撞）** 与 **With Agent Body（Agent 本体引擎）**；
   - 覆盖 **22 大标准宿主业务负载（`W1`~`W22`）**、**6 大内核微基准 SLA（`M1`~`M6`）** 与 **12 大现网数据、性能快照诊断、Shadow A/B、双时态睡眠整理与快权重血缘门禁（`DQ1`~`DQ12`）**，全量满足「既省 Token × 上下文质量不降反升」帕累托双门禁；
   - 每次跑批输出带宿主机指纹与 **SHA-256 防篡改签名** 的报告并落库 `benchmark_runs`。
2. **轨道 B — 生产运行态效能存证账本 (`EffectivenessLedger`)**：
   - 日常每一次 MCP/CLI/Web/Hook 调用与分级扫描都会以 `<100 μs` 极低开销自动记账至 `effectiveness_ledger`；
   - 每笔收益绑定确定性推导规则 **`PR-01` ~ `PR-16`** 与可读溯源依据 `evidence_summary`，随时可反算核验。
3. **轨道 C — 热门开源竞品横向同机对标 (`COMP-C1` ~ `COMP-C4`)**：
   - 在记忆（Mem0/Letta/PowerContext/Shodh-Memory）、上下文数据库（OpenViking）、Agent 文件系统（AgentFS）与宿主探针（`rg`+`psutil`+`ss`+`git`）四大开源赛道同机实跑对比，严格区分 `LIVE_BENCHMARKED` 与 `ARCH_VERIFIED`。

---

## 二、CLI 快速实操（`agent-body bench`）

```bash
# 1. 查看 22 大标准负载与 PR-01~16 推导规则字典
agent-body bench workloads

# 2. 在当前宿主机真机跑批（W1~W22 + M1~M6 + DQ1~DQ12 + COMP-C1~C4）并落库存证
agent-body bench run --suite full --save true

# 3. 单独运行竞品横向对标
agent-body bench competitors --track all

# 4. 查看最近一次实证报告（Markdown 表格 + SHA-256 存证指纹）
agent-body bench report

# 5. 审计过去 7 天的生产效能存证账本（按 PR 规则聚合 + 逐笔明细）
agent-body bench ledger --window 7d --limit 20

# 6. 跨版本 / 跨批次性能与 Token 节省回归对比
agent-body bench compare <run_a_id> <run_b_id>

# 7. 导出可发表 Markdown / JSON / CSV 报告
agent-body bench export --format markdown --out /tmp/agent-body-bench.md

# 8. 清理 bench:* 隔离测试沙盒记录
agent-body bench reset
```

---

## 三、原生 MCP 工具：`body_benchmark`

```json
{
  "name": "body_benchmark",
  "arguments": {
    "action": "run",
    "suite": "full",
    "save": true
  }
}
```

支持 `action`: `"workloads" | "run" | "report" | "ledger" | "compare" | "export" | "reset" | "competitors"`，与 CLI 和 Web UI「📊 实证基准与账本」工作台保持 **47/47 (100%)** 双向同步。

---

## 四、Benchmark 标准 v2.0 演进（Phase 31）

- **`spec_version = "2.0"`**：兼容读取 `v1.0` 历史评测批次，`compare_runs` 自动标注口径版本变化；
- **几何平均加速比（Geomean）+ 分组加速比**：主指标采用几何平均加速比，并独立展示 `Query/Guard` 子集加速比；
- **新增 D6 认知质量与准确率维度**：
  - `W9`（`hybrid_semantic_recall`）：混合语义检索 `Recall@5 >= 90%`；
  - `W10`（`link_precision_regression`）：`CON-02` 模板/占位符/`.json` 抗假阳性抽取 `Precision >= 95%`；
  - `DQ1 ~ DQ3`（宿主机数据质量门禁）：资产描述覆盖率 `>= 99%`、本地向量覆盖率 `>= 95%`、依赖拓扑非假阳性健康度 `>= 85%`。
- **全渠道 `PR-01 ~ PR-10` 生产账本**：覆盖 MCP、CLI（`brief`/`search`/`fact`/`links audit`/`feedback`）与 Web REST API。

---

## 五、Benchmark 标准 `v3.0 ~ v4.1` 演进（Phase 35 ~ 78）

- **`v3.0` 横向竞品轨道 C (`COMP-C1 ~ COMP-C4`)**：引入长期记忆、上下文数据库、AgentFS 与宿主机 CLI 探针四大开源赛道同场实跑，区分 `LIVE_BENCHMARKED` 与 `ARCH_VERIFIED`。
- **`v3.1` 帕累托质量双门禁**：为全部 `W1 ~ W11` 与 `COMP-C1 ~ COMP-C4` 实装四维上下文质量评分（$Q = 40\% R_{\text{fact}} + 30\% P_{\text{signal}} + 20\% A_{\text{action}} + 10\% S_{\text{safety}}$）与有效信息密度倍数（`Facts / 1k Tokens`），确保“既省 Token 又提质量”。
- **`v3.2` 物理健康度与等价口径校准**：`DQ3` 与 `LinkAuditor` 物理断链口径 100% 拉齐，`W10` 扩充 Rust 测试/`#[cfg(test)]` 与 `.md` 示例抗误报门禁，并校准 `COMP-C4` 等价进程/代码检索采集口径。
- **`v3.4` 分层加权图谱与 Mesh 安全协同门禁（Phase 40 ~ 41）**：新增 `W13`（`L2` 上卷 + `L3` 向量隐式语义发现与加权衰减爆炸半径）、`W14`（`MeshEnvelope v1.0` HMAC 防重放与沙盒收件箱投递）与 `DQ6`（现网工程图谱连通度与分层边健康度门禁）。
- **`v3.5` AOPCC 并发回路门禁（Phase 42 · ISSUE #25）**：新增 `W15`（`optimistic_vs_pessimistic_execution_loop`：同场对比全悲观前置查询 vs 裸奔盲猜 vs AOPCC 乐观直通+碰壁秒级自愈，考核整轮对话税 `rounds_saved` 与 100% 事实恢复）与 `PR-11`（乐观直通租约命中与 `<2ms` 自愈处方存证规则）。
- **`v3.6` 双域行为审计与自进化飞轮门禁（Phase 43 · ISSUE #26）**：新增 `W16`（`dual_domain_audit_and_lease_self_evolution`：验证 `IN_AGENT` 脱敏防泄露、`Watcher` 60s 折叠 10→1、`OUT_OF_AGENT` 守护巡检留痕与 AOPCC 租约滑窗升降级）、`DQ7`（`audit_completeness_and_redaction_hygiene`）与 `PR-12`（`AuditDrivenSelfEvolution`）。
- **`v3.7` Agent 本体连续性与五维稳态门禁（Phase 44 · ISSUE #27）**：新增 `W17`（`cross_brain_continuity_and_body_proprioception`：验证大脑 A→B `<=300 tok` 脱敏抗投毒接力胶囊、6 器官 `BodyManifest` 与 `L3_FORBIDDEN` 包络拦截，确保 `rounds_saved >= 2` 与 `+ΔQ > 0`）、`DQ8`（`body_homeostasis_and_envelope_hygiene`：校验五维稳态评分、零泄露及 `/etc/shadow` 拦截率 100%）与 `PR-13`（`CrossBrainContinuitySaved`）。
- **`v3.8` 内生 Wait Events、性能快照基线与瓶颈自调优门禁（Phase 50~54 · ISSUE #32, #38）**：新增 `W18`（`run_w18_perf_and_self_diagnostics`：验证 18/18 WaitEvent 全埋点采集、性能快照/黄金基线差分与 `DIAG` `L1` 自调优）、`M6`（`wait_event_probe_latency` 亚微秒无锁探针微基准）、`DQ9`（`telemetry_perf_and_storage_integrity` 现网内核水位与 18/18 埋点覆盖检查）与 `PR-14`（`Pr14PerfDiagnosticsSaved`）。
- **`v3.9` 多模态纯 Rust 元数据/Know-How 回填与 Shadow A/B 证伪自愈门禁（Phase 63 · `v1.1.0`）**：新增 **`W19` (`multimodal_metadata_and_knowhow_backfill`)**（验证纯 Rust 多模态 L1A `schema_version=2.0` 与 `Omni-RRF` 在弱向量下的跨文档 Know-How 召回，要求帕累托净胜）及 **`DQ10` (`shadow_ab_falsification_and_zero_panic_probe`)**（验证多模态扫描/回填零 Panic、`Shadow A/B` 帮倒忙率监控与 `H1~H5` 自主自愈健康度）。
- **`v4.0` PG 事务海马体 MVCC + 空闲期睡眠整理与自动旁路（Phase 76~77）**：新增 **`W20` (`pg_tx_mvcc_concurrency_and_write_through`)**、**`W21` (`sleep_time_compaction_and_bypass_pareto`)**（实测压缩 `3.73×`、`Fact Recall = 100%`、探索型高熵查询自动旁路 0 退化）、**`DQ11` (`bitemporal_sleep_compaction_purity`)** 与 **`PR-15` (`SleepCompactedTokens`)** 睡眠省 Token 存证规则。
- **`v4.1` 方案 B 旁路快权重血缘控制面、三门禁与定向遗忘（Phase 78）**：新增 **`W22` (`fast_weight_lineage_gates_and_unlearn_rollback`)**（实测三门禁原子切换、3 类故障注入 100% 拦截回退、`selective_unlearn` 与 `tx_epoch` 回滚及 `ContinuityCapsule v2` 热挂，Token `320→48`）、**`DQ12` (`fast_weight_lineage_integrity`)** 血缘锚定质量检查与 **`PR-16` (`FastWeightCompactedAndUnlearned`)** 存证规则（PG 18.6 1,000,003 事件实测 `search_tx P99 = 4.42 ms`、`lineage P99 = 1.94 ms`、回滚 `24 ms`）。

---

## 六、真实客户端端到端双指标对照与 v1.3 / v1.4 运行时 SLA

为避免把实验室微基准误读为全场景收益，本节将真实客户端端到端 A/B 与 `Bench v4.1` 微负载的适用边界分开呈现：

| 评测口径 | 场景特征 | 实测结果 | 适用边界说明 |
|---|---|---|---|
| **Track 3（真实客户端）** | 跨会话重复任务、需复用历史上下文与宿主事实 | **`-47.28%`** (`cache_inclusive`) / **`-19.29%`** (`uncached`) | 体现长期记忆、放置/拓扑复用与 Schema 减税的真实端到端净收益 |
| **Track 1（真实客户端）** | 单轮冷任务、无跨会话记忆复用需求 | **`+1.11%`** | 冷启动少量固定上下文税属正常现象，不应宣称“所有单轮任务都省 Token” |
| **Bench `v4.1`（实验室微负载）** | `W1~W22` 等价裸奔 vs Agent 本体定向查询/护栏 | **`-99.23%`** | 衡量单点原语与防撞机制的理论上限，**不等同于**整段多轮对话总账单降幅 |

### `v1.3.0 / v1.4.0` 运行时关键 SLA 汇总

- **M1 中央安全控制面（PDP / IFC / TrajectoryGuard）**：debug `P50=7µs / P99=28µs / MAX=54µs`（`< 500µs` SLA）；联合 `P99=59.83µs`；对抗套件 `tests/m1_security_adversarial.rs` **42/42 拦截（0.00% ASR）**。
- **M2 `MemoryRecord v2` 检索与重编译屏障**：`tests/m2_memory_v2_eval.rs` **`P95=2.408ms`**（`< 15ms` SLA）。
- **M4 双轨控制面与多机联邦**：`vqueue` 在线 **`P99 jitter -8.87%`**（`< 15%` SLA）；双宿主 12 Agent **0 脑裂**（200/200 唯一 `ab-<8-hex>`）。
- **B2 MCP Gateway（RFC 24）**：SHA-256 供应链钉扎 Fail-Closed + 递归注入扫描 + PDP/IFC + 蒸馏 + 双域审计，本地回环额外延迟 **`P99 < 2ms`**。
- **B3 Opt-In Shell Shim（RFC 24）**：保守只读白名单快路径零 DB、实测 **`p50=1µs / p99=21µs`**（`< 5ms` SLA）。

---

## 七、离线合成基准 × 线上终局罗盘 v2（`evolution_obs` / `v2_endgame`）

离线合成基准（`W1~W22`、`DQ1~DQ12`）验证的是受控条件下“机制本身是否按设计工作”，却无法回答一个更残酷的问题：**在真实宿主机上长期运行后，哪些护城河真正兑现、哪些反指标正在悄悄反噬？** 为此，`agent-body` 在 **0 新增 SQLite 表（33）/ 0 新增 SPI（66 核心）/ 0 新增顶层 MCP 工具（43）** 约束下，将运行时遥测持久化与 **终局罗盘 v2 (`v2_endgame`)** 观测闭环接入 `kernel_event_log`（旧版历史快照标记为 `v1_claims`，跨模型差分置 `model_changed: true` 并附 `comparison_note` 以抑制误报回归）：

1. **遥测持久化（`hook_telemetry` stream）**：`src/hooks/telemetry_sink.rs` 将 `distill` / `read_ledger` / `token_guard` / `prescription` 运行时数据以 best-effort、测试隔离方式落库（绝不在 `SessionStart` 写 SQLite）；同时 `classify_injection_source` 扩展识别 7 类注入来源，消除 `"unknown"` 注入税漏账。`backfill_multimodal_assets` 已升级为 SQLite path-only 快路径，避免 `feedback reconcile` 误加载大体积 `content_text` + `desc_kv`。
2. **4 大加权支柱与 10 项终局护城河断言（`v2_endgame`）**：`ProductEvolutionEngine`（`src/feedback/product_evolution{,_moats,_ops}.rs`）输出 4 类战略演进决策队列（**`FIX_DEBT`** / **`ACTIVATE`** / **`INVEST`** / **`SUNSET`**；暗象限 B/C → `ACTIVATE`，暗或 `< 5%` ROI 象限 A → `SUNSET`）、失败聚类（`FailureCluster`）与 CLI/MCP 采纳度矩阵：

| 支柱 / 权重 | 断言 ID | 核验焦点 |
|---|---|---|
| **象限 B · 跨大脑主权与独立裁判 (`quadrant_b`, 35%)** | `B1_CROSS_BRAIN_SOVEREIGNTY` | 异构 AI 大脑间真实胶囊接力续传 |
| | `B2_INDEPENDENT_EFF_LEDGER` | 跨客户端统一计量 `EFF_UNITS`、缓存命中与 SKILL 泄漏税 |
| | `B3_MEMORY_AND_LIVE_FALSIFICATION` | 记忆复用/冲突率，并区分被动 live `ab_shadow` 与手动 `ab_compare` |
| | `B4_LOCAL_PRIVACY_FIREWALL` | 记忆与审计增量零未脱敏高置信密钥泄漏 |
| **象限 C · 跨进程物理控制面 (`quadrant_c`, 40%)** | `C1_OUT_OF_BAND_GUARD` | 带外 OS Hook/Shim 拦截风险与浪费动作（`G3` 未触发） |
| | `C2_PHYSICAL_HOST_CAUSALITY` | `IN_AGENT`/`OUT_OF_AGENT` 物理因果与稳态/抗熵增分 |
| | `C3_MULTI_AGENT_COORDINATION` | 跨进程互斥协作锁、GC 回收与 Mesh 协同通道 |
| | `C4_AOPCC_TRUE_RECOVERY` | 剔除正常 TDD 编译/测试退出后的真实环境恢复与 120s 下一跳成功率 |
| **象限 A · 过渡杠杆与减法罗盘 (`quadrant_a`, 15%)** | `A1_TRANSITIONAL_TOKEN_ROI` | 净省大于注入税；边际增益 `< 5%` 标记 `SUNSET` 减法候选 |
| **底盘卫生与基准门槛 (`base_floor`, 10%)** | `R1_BENCHMARK_AND_RUNTIME_FLOOR` | `full` 基准 SLA 与 Web/Daemon 稳定；`Miss` 触发总分 **`-10.0`** 扣罚 |

3. **Layer 0 反指标护栏（`G1..G3`）**：`G1_KV_CACHE_WRITE_SPIKE`（KV Cache 写入飙升）、`G2_OVER_DISTILL_FALLBACK`（过度蒸馏回退）、`G3_FALSE_BLOCK_OVERRIDE`（误拦绕过）。任一护栏触发（`guardrails_tripped > 0`）即把 `overall_verdict` 封顶为 `"degraded"` 并向决策队列插入 `P0 FIX_DEBT`。
4. **纵向趋势与三端入口**：`BackgroundScheduler::run_inspection_cycle()` 步骤 `7.8` 每 6 小时自动将快照写入 `kernel_event_log`（stream `"evolution_obs"`、`event_type = "evolution.scorecard.snapshot"`）；对外保持 1:1:1 同源（`agent-body body evolution` / `body_state(action="evolution_obs"|"evolution_snapshot")` / `GET /api/v1/body/evolution` & `POST /api/v1/body/evolution/snapshot`），并暴露 **6 项 Prometheus 指标**：
   - `agent_body_product_evolution_readiness_score`
   - `agent_body_product_evolution_claims{status="pass|partial|miss|insufficient_data"}`
   - `agent_body_product_evolution_recovery_hit_rate`
   - `agent_body_product_evolution_open_signals{priority="P0|P1|P2"}`
   - `agent_body_product_evolution_pillar_score{pillar="quadrant_b|quadrant_c|quadrant_a|base_floor"}`
   - `agent_body_product_evolution_guardrails_tripped`

> **升级前 `v1_claims` 现网基线证伪样例（`~/.agent-body/body.db`，2026-12-27）**：旧 `v1_claims` 口径下 `hook_post_recovery` 为 `95` 恢复 / `175` 失败（**`35.2%`** 恢复率，其中 `70` 起未恢复 `edit_file` target 不匹配）；`memories` 活跃 `36` 条仅 `3` 条被复用（**`8.3%`**），`8` 条带 `contradiction_refs`（**`22.2%`** 冲突率）；`body_checkpoints` 共 `275` 条（`145` 同脑续接、`8` 跨脑 AGY↔Claude、`110` `superseded` = **`40.0%`**）；`ab_shadow` 仅 `9` 样本（诚实标 `insufficient_data`）；`effectiveness_ledger` 仅 `3` 行 `hook` 记录，而 `tmp/distill/` 留存 `200` 个临时文件（`3.63 MB`）、`prescription_injections.jsonl` 达 `849` 行且存在 `"unknown"` 漏标。这正是促使我们升级为 `v2_endgame`（去噪 TDD 退出、加权战略象限与 Layer 0 护栏）的直接证据。

---

## 八、Wave 3/4/5/6 反虚胖 Feature Scorecard（27 项合约 × 6 态裁决 × 4 态演进动作）

在宏观 `v2_endgame` 罗盘之外，Wave 3/4/5/6、RFC 31 M3、RFC 32 M2/M3（同步覆盖 `hitl_propose` 与 `report_sweep`）与 RFC 37 将每一项面向数字员工干预的原子特性纳入 **`FEATURE_CATALOG`（27 项合约，`src/feedback/feature_scorecard{,_wave4,_wave5,_wave6}.rs`）**，通过零额外 LLM Token 的本地确定性评分防止“只写埋点不兑现”：

- **27 项登记特征**：`distill`, `read_ledger`, `token_guard`, `shell_guard`, `aopcc_recovery`, `handoff_verify`, `procedural_playbook`, `preflight_edit`, `undo_checkpoint`, `session_taint`, `loop_breaker`, `verify_gate`, `budget_guard`, `task_claim`, `idempotency_guard`, `approval_binding`, `work_receipt`, `failure_taxonomy`, `temporal_policy_guard`, `change_window_guard`, `saga_lifecycle`, `delegation_contract`, `fde_role_pack`, `digital_employee_ops`, `reflex_activation_bus`, `shift_handover_chain`, `consciousness_negentropy`（RFC 42 意识觉醒与自动逆熵，#27）；
- **6 态裁决枚举**（严格对齐 Rust 实现）：`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`；
- **4 态演进动作（`EvolutionAction`）与激活率**：对每项特征确定性映射 `keep`（稳态保留）/ `tune`（降噪或参数校准）/ `wire`（补齐热路径接线或扩大样本）/ `demote_or_retire`（降级或退役），并同步统计特征**激活率**（已触发有效遥测的特征占比，消除“器官已建、神经未通”的纸面繁荣）；
- **O(1) 失败分类汇总**：同步输出 `failure_taxonomy_summary`，帮助定位误拦、重试与参数漂移瓶颈；
- **CI 门禁锁死**：`scripts/citizen_sync.py` 的 `CC-9_feature_scorecard_coverage` 强制核验全部 27 项特征定义与非测试 `src/` 遥测发射端（Emitter-Evaluator Parity）。

