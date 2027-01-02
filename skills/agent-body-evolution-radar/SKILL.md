---
name: agent-body-evolution-radar
description: 基于 agent-body 仓库真实演化锚点（FEATURE_CATALOG、ProductEvolutionEngine、body evolution --features、Prometheus 指标与 Rule #16 反纸上谈兵契约）执行可观测驱动的产品演进巡检与生态对标。适用于评估新特性真实 ROI、排查慢漂移告警、规划下一轮里程碑与开展三轨外部生态调研。
---
# Agent Body 演进雷达与反纸上谈兵巡检 (`agent-body-evolution-radar`)

> **定位**：驻留于 `skills/agent-body-evolution-radar/SKILL.md`。先读本仓库**零额外 Token 的真实观测账本**，再决定保留、调优、降级或回滚，最后才做外部生态三轨调研——绝不用外部概念掩盖内部真实指标缺口。

## 真实仓库锚点（唯一真相源）

| 锚点 | 路径 / 接口 | 用途 |
|---|---|---|
| **特性 KPI 合约目录** | `FEATURE_CATALOG`（`src/feedback/feature_scorecard.rs`） | 登记 Wave 1~6 与 RFC 42 全部 **27 项**核心特性（新增 `#25 reflex_activation_bus`、`#26 shift_handover_chain`、`#27 consciousness_negentropy`；覆盖 `idempotency_guard`、`approval_binding`、`work_receipt`、`failure_taxonomy`、`temporal_policy_guard`、`change_window_guard`、`saga_lifecycle`、`delegation_contract`、`fde_role_pack`、`digital_employee_ops`）及其 `primary_kpi`、`counter_metric`、基线与 `min_sample_size` |
| **记分卡裁决规则** | `src/feedback/feature_scorecard_rules.rs` + `feature_scorecard_wave{4,5,6}.rs` | Rule #16 **6 态裁决枚举**（`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`）、4 态 **`EvolutionAction`**（`keep` / `tune` / `wire` / `demote_or_retire`）、激活率与慢漂移检测；RFC 27 `Proven -> gene-crystallize` 零编译基因结晶闭环 |
| **产品演进引擎** | `ProductEvolutionEngine`（`src/feedback/`） | 聚合终局罗盘 v2（`B1~B4` / `C1~C4` / `A1` / `R1` + `G1~G3` 护栏）、Feature Scorecard 与 `failure_taxonomy_summary` |
| **CLI 巡检入口** | `agent-body body evolution --window 7d --features [--json]` | 一键查看终局断言 + 27 项特性记分卡、激活率、`EvolutionAction` 建议、失败分类汇总与慢漂移告警 |
| **MCP / Web 同源入口** | `body_ops_state(action="feature_scorecard")`（RFC 28 领域拆分工具；兼容 `body_state`）、`GET /api/v1/body/feature-scorecard?window=7d&history=10` | 多端对等读取同一套裁决结果与 `failure_taxonomy_summary` |
| **Prometheus 指标** | `agent_body_feature_verdict_count{verdict="<key>"}`、`agent_body_evolution_slow_drift_alerts` | 持续监控裁决分布与慢漂移告警计数（`src/body/perf/metrics_export.rs`） |
| **自动化覆盖门禁** | `python3 scripts/citizen_sync.py --audit`（`CC-9_feature_scorecard_coverage`） | 校验 `FEATURE_CATALOG` 非空、无重复、覆盖全部 26 项核心 ID、指标齐全且非测试 `src/` 存在遥测发射点 |

## 标准演进工作流

### 1. 先查内账：拉取真实运行态记分卡与 `failure_taxonomy_summary`

先跑本地零 Token 确定性观测，避免在未验证现网效果前盲目引入新功能：

```bash
agent-body body evolution --window 7d --features
agent-body body evolution --window 7d --snapshot --json
python3 scripts/citizen_sync.py --audit   # 核查 CC-9_feature_scorecard_coverage（27 项 + 发射点）
```

按 `FeatureVerdict` 6 态裁决与 4 态 **`EvolutionAction`**（`keep` / `tune` / `wire` / `demote_or_retire`）分流动作，并关注整体**激活率**（已触发有效遥测的特征占比）：
- **`Proven`**：样本达标（`sample_size >= min_sample_size`）、主指标达标、反指标未破红线（省流类 `net_tokens > 0`），保留并作为后续基线；
- **`Neutral`**：样本达标但暂未达到 `Proven` 且未沦为 `Vaporware`/`Harmful`（含慢漂移触发后待复核降级），调优阈值或继续观察；
- **`Vaporware`**：样本达标、已有触发但主指标未达目标且相对基线提升 `<= 0.02`，停止叠加并复盘设计价值或删除空转逻辑；
- **`Harmful`**：反指标突破红线、省流类 `net_tokens < 0` 或主指标较基线退化 `> 5pp`，优先降级或回滚，严禁叠新功能掩盖问题；
- **`InsufficientData`**：已有遥测事件但 `sample_size < min_sample_size`，如实标注样本不足；
- **`Uninstrumented`**：`telemetry_events == 0`，优先补齐零 Token 遥测发射点并核验发射-评估词表一致性（Emitter-Evaluator Parity），**严禁把无数据解读为“功能有效”**。

同时核查报告中的 `failure_taxonomy_summary`（由 `src/hooks/failure_taxonomy.rs` 纯确定性规则归类，0 LLM Token）：关注 `unknown` 占比（目标 `<= 15%`）与 Top 复发故障类别，优先驱动根因修复而非堆叠新处方。

### 2. 对齐新特性准入门禁（Rule #16）

任何建议新增的特性在立项前必须补齐：
1. `primary_kpi`（衡量核心收益）；
2. `counter_metric`（防止副作用与帮倒忙）；
3. `baseline` 与零额外 Token 采集源（发射端与评估端词表严格一致）；
4. `min_sample_size > 0` 与 6 态裁决枚举（`Proven`/`Neutral`/`Vaporware`/`Harmful`/`InsufficientData`/`Uninstrumented`）；
5. 写入 `FEATURE_CATALOG` 并通过 `CC-9_feature_scorecard_coverage`。

### 3. 三轨外部生态扫描（按需触发）

仅在确认内部主干指标健康或定位明确 GAP 后，再并行扫描三轨：
- **开源项目（Track A）**：运行时、DB 记忆/图谱、durable execution、PDP、MCP 网关与沙盒（记录 Repo URL、版本、架构、可借鉴机制与真实 issue 踩坑）；
- **商业平台（Track B）**：云端 Agent 控制面、MCP 网关与记忆 SaaS（记录官方 URL、能力、已核实定价/限制，未公开一律标注“未披露”）；
- **学术论文（Track C）**：记忆遗忘/整合、形式化安全/IFC、Agent OS/Benchmark（记录作者、会议/年份、URL、量化指标与工程落地缺口）。

### 4. GAP 推演与多方案拍板

- 对照当前基线（以 `make evolution-check` 输出为唯一真相源）与目标里程碑，定位主要矛盾；
- 对关键架构分叉给出 2~3 个对比方案（延迟/内存开销、可验证性、运维风险），明确唯一推荐与**反转触发条件（reversal triggers）**；
- 收尾附显式 **Anti-Pattern Redlines（明确不做清单）**。

## 验收 Checklist

- [ ] 已读取真实 `body evolution --features` 或 `GET /api/v1/body/feature-scorecard` 输出（无数据/样本不足分别标为 `Uninstrumented` / `InsufficientData`）
- [ ] 已核查 `failure_taxonomy_summary` 中 `unknown` 占比与 Top 复发故障分类
- [ ] `CC-9_feature_scorecard_coverage` 通过（27 项契约 + 发射点覆盖 + `EvolutionAction` 与激活率），新建议特性均已给出 `primary_kpi` / `counter_metric` / `min_sample_size`
- [ ] 所有外部项目、产品、论文与价格均附可核验一手 URL，自报基准明确标注“厂商自报”
- [ ] 零“把已有能力包装成新建议”的注水内容，零编造数据
