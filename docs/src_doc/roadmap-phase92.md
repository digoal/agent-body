# Phase 92 — 处方疗效度量（Remedy Effect Measurement）

> 状态：**已交付**
> 承接：Phase 91（处方回灌闭环）→ 本 Phase 补上「闭环是否真的有效」的最后一段验证

---

## 一、动机（终局推演）

Phase 91 完成了 `观测 → 归因 → 处方 → 回灌` 的完整链路。但**链路存在 ≠ 链路有效**。

处方写进了 Agent 的上下文，Agent 到底采纳没有？浪费形态真的下降了吗？
没有度量，这套机制就只是「看起来成立」——本体的自愈能力会退化成一块昂贵的屏幕。

对照数据库世界：`pg_stat_statements` 告诉你慢查询在哪，但 Oracle 真正回答
「我改完索引之后真的变快了吗」靠的是 **AWR 基线对比**——**基线是效果的前置条件，不是附属品**。

所以 Phase 92 做两件事：

1. **疗效度量（核心）**：处方回灌后，同一会话同一浪费形态的命中率是否下降
2. **画像基线（L3 perfinsight 化，铺垫）**：把「效果」这件事的度量口径先立起来

---

## 二、核心设计

### 2.1 度量模型（前后对比，**非严格 A/B**）

```text
处方推送时刻 T
  before 窗 [T-300s, T]   ──┐
                            ├── 同一浪费形态的「命中率」对比
  after  窗 [T+1s, T+301s] ──┘
```

**为什么要分窗口而不是看累计**：累计口径下，长会话天然有更多重复机会，命中率不具可比性。

### 2.2 诚实性纪律（严守，否则就是自欺）

| # | 纪律 | 理由 |
|---|---|---|
| 1 | **对齐观测窗**——before 与 after 均为 300s 跨度 | 窗口不等长时，短 after 窗天然显得「有效」 |
| 2 | **边界秒归属 before** | 处方正是基于「截至推送时刻（含）」的事件算出来的；把同秒事件排除会让基线凭空失真 |
| 3 | **after 窗必须走满**（`now ≥ T+301s`）才下结论 | 拿截断窗口对比完整窗口 = 系统性偏差 |
| 4 | **样本门槛**：after 基数 <5 或 before 基数 <3 → `insufficient_data` | 绝不把「没数据」当成「有效」 |
| 5 | **before 窗无样本 → `insufficient_data`** | 浪费形态在推送时已不活跃，疗效本就不可判定 |
| 6 | **会话结束即无结论** | 会话提前结束只会得到「数据不足」，不会被当成「有效」 |
| 7 | **无对照组、无随机化** | 结论只在「同会话 + 同动作 + 同浪费形态」内成立，字段与文档显式标注 |

### 2.3 判定规则

| 判定 | 条件 |
|---|---|
| `effective` | after 命中率 ≤ before 命中率 × 0.7（下降 ≥30%） |
| `improved` | after 命中率 < before 命中率（但未达有效线） |
| `ineffective` | after 命中率 ≈ before 命中率（持平） |
| `worsened` | after 命中率 ≥ before 命中率 × 1.3（上升 ≥30%） |
| `insufficient_data` | before 无样本，或任一窗样本不足 |
| `pending` | after 窗未走满 |

### 2.4 分形态指标

| 处方类型 | 分母 | 分子 |
|---|---|---|
| `repeat_call` | 该动作指纹的调用数 | 窗口内被再次发起的次数（同目标） |
| `retry_after_failure` | 该动作指纹的调用数 | 失败后被原样重试的次数 |
| `zero_hit_recall` | 记忆召回次数 | 零命中次数 |
| `large_output` | 全部 Agent 动作数 | 输出 ≥16KB 的次数 |

---

## 三、落地清单

### 后端（Rust）
| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/effect.rs` | `RemedyEffect` / `EffectSummary`；`before_window` / `after_window`；`window_stats`（分形态指标）；`build_pending_effect` / `measure_effect` / `measure_effect_refs`；账本读写（`~/.agent-body/eagle_effects.jsonl`，append + 阈值压缩，JSONL 同 `audit_chain.jsonl` 惯例）；9 个单测 |
| `src/audit/eagle/mod.rs` | 新增 `pub mod effect;` 与 re-export |
| `src/audit/eagle/efficiency.rs` | `EfficiencyProfile` 新增 `effects` / `effect_summary`；`compute_effects()` **只读就地重算**（不写账本，视图永远是当前真相） |
| `src/audit/eagle/remedy.rs` | `RemedyFinding` 新增 `action_fingerprint` / `target_id` 结构化字段（不再从证据串反解）；新增 `load_session_events` |
| `src/hooks/remedy_feedback.rs` | `apply_remedy` 记录疗效基线（before 窗）；`measure_and_persist` 在会话活跃时滚动测量；`RemedyOutcome` 新增 `memory_status`（`persisted` / `already_persisted` / `below_threshold`） |
| **新建** `tests/eagle_remedy_effect.rs` | 端到端集成：处方生成 → 回灌 → 记忆沉淀 → 疗效基线记录；占位会话不开处方 |

### 三端一等公民
| 面 | 变更 |
|---|---|
| CLI | **新增** `audit eagle effect [--conv-id <id>] [--json]`：疗效明细 + 可判定有效率汇总 |
| MCP | `body_audit_query(view="efficiency")` 返回体自动携带 `effects` / `effect_summary`（零工具增量，维持 43 工具） |
| Web | Eagle 效能画像面板新增「🧪 处方疗效」区：有效率 KPI + 判定分布 + 明细表（before/after 命中与基数 + 判定说明 + 口径声明） |

### 文档
| 文件 | 变更 |
|---|---|
| `docs/src_doc/roadmap-phase92.md` | 本文件 |
| `ISSUE.md` / `EVOLUTION_GUIDE.md` / `docs/README.md` | Phase 92 小节与活跃路线图指向 |
| `docs/manual/03-cli-reference.md` | `audit eagle effect` |
| `docs/manual/04-mcp-integration.md` | `body_audit_query` 的 `effects` / `effect_summary` 字段 |
| `docs/manual/08-web-dashboard.md` | 处方疗效面板与口径声明 |
| `user_feedback.md` | REQ-28 |

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | `RemedyEffect` 含 before/after 基线、判定与说明 | 单测 |
| 2 | 重复/恶化/无效/有效四类判定各自可触发 | 单测 |
| 3 | after 窗未走满不下结论 | 单测 |
| 4 | 样本不足 / before 无样本 → `insufficient_data` | 单测 |
| 5 | 账本按 `effect_id` 去重（幂等追加 + 压缩） | 单测 |
| 6 | `effect_id` 确定性（同输入同 ID） | 单测 |
| 7 | 端到端：处方 → 回灌 → 记忆沉淀 → 疗效基线 | 集成测试 |
| 8 | 占位会话不开处方 | 集成测试 |
| 9 | CLI `audit eagle effect` 输出汇总与明细 | 实机 |
| 10 | MCP / Web 三端可见 `effects` / `effect_summary` | 实机 + e2e |
| 11 | 零新增 SQLite 表（28）/ Cargo 依赖 / MCP 工具（43） | `evolution_manifest.py --check` |
| 12 | 全量测试无回归；生产文件 ≤1000 行；零 panic | `cargo test --workspace` + `make quality-gate` |

---

## 五、实机验证结论

- 真实会话 `68ce4931-…` 开出处方后，疗效账本落一条 `pending` 记录：
  `kind=repeat_call`、`action_fingerprint=hook_pre_guard:edit_file`、`baseline_calls=0`
  （该会话的浪费形态发生在推送前数小时，before 窗已无样本 → 诚实判为**不可判定**，而非伪造结论）
- CLI `audit eagle effect` 输出：`记录 1 条 | 有效 0 | 改善 0 | 无效 0 | 恶化 0 | 数据不足 0 | 待测 1 | 可判定有效率 0.0%`
- Web 面板渲染「🧪 处方疗效」区 + 口径声明（前后对比非 A/B、样本不足一律不下结论）
- Playwright E2E 第 11 步新增疗效区块断言，全绿

---

## 六、Phase 93 预留

1. **L3 画像快照基线（perfinsight 完整化）**——当前只有「处方级」before/after，缺 Agent 级周期性画像快照与基线偏差（劣化告警）
2. **per-agent 粒度守卫开关**——`token_guard` / `read_ledger` / `distill` / `outline` 仍是全局粒度
3. **对照组设计**——若要回答「本体到底贡献了多少降幅」，需要影子对照（shadow A/B），把「处方的作用」与「Agent 自身调整」区分开
