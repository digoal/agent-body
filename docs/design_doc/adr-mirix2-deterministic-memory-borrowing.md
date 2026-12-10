# ADR: 借鉴 MIRIX-2.0 的确定性记忆增强边界（Post-Canary 候选）

> 状态：Deferred（R8 冻结期 0 代码改动；仅作 Post-Canary M2 候选储备）
> 日期：2026-12-10
> 对应 ISSUE：`#55` / `#57` / `#65`（[ISSUE.md](../../ISSUE.md)）
> 关联路线图：[Endgame Roadmap M0–M4](../src_doc/roadmap-endgame-m0-m4.md#m2记忆可信与上下文代谢重点收窄验证边界承认价值锁定在跨轮重复上下文而非通用单次冷任务)
> 参考论文：*MIRIX-2.0: Multi-Agent Memory System*（Wei-Chieh Huang 等，2026-11-09，`arXiv:2611.12068`，开源仓库 `https://github.com/Mirix-AI/MIRIX`）

## 背景

### 1. 第一性原理定位差异

`agent-body` 当前围绕工程与多轮跨会话上下文治理收敛（[v1.2.0 GA 汇总](../eval/v1.2.0-ga-summary.md)、[Track 3 uncached 差距分析](../eval/track3-uncached-gap-analysis.md)）：
- 跨轮核心控制面采用 `ContinuityCapsule <= 300 tok`（默认预算显著小于 `body_brief` `1500` / `body_memory_search` `1200` / `body_asset_search` `1200`）；
- Track 3（`n=48`）在 `cache_inclusive` 口径达到 `-47.28%` token、`96/96` scoped memory 命中与 `0` decoy leaks，但在 `uncached` 口径整体仅 `-19.29%`（Claude `-27.36%`、Gemini `-26.36%`）；
- 现有 `src/memory/` 已在 0 新表、0 新 SPI、43 MCP 工具零膨胀前提下落地 [`hybrid.rs`](../../src/memory/hybrid.rs)、[`jit_pack.rs`](../../src/memory/jit_pack.rs)、[`receipt.rs`](../../src/memory/receipt.rs)、[`revision.rs`](../../src/memory/revision.rs)、[`contradiction.rs`](../../src/memory/contradiction.rs)、[`admission.rs`](../../src/memory/admission.rs)、[`sleep_compaction.rs`](../../src/memory/sleep_compaction.rs)。

MIRIX-2.0 的定位则是长程多模态个人记忆系统：以 `S_u^t = (P_u^t, G_u^t)` 分离持久化原生记忆库 `P_u^t`（Core / Episodic / Semantic / Procedural / Resource / Knowledge Vault 六类）与有界、保留溯源的超图索引 `G_u^t = (A_u, F_u, E_u)`（Neo4j 承载），并以 `Dream(P_u, G_u; \Delta_u) = (P_u, \widetilde{G}_u)` 在永不改写 `P_u` 原文的前提下离线合并索引。

### 2. 论文收益与代价核查

| 维度 | 论文公开实证数据 | 对 agent-body 的边界启示 |
| --- | --- | --- |
| 记忆召回上限 | LoCoMo：`85.7%` (M0) -> `88.4%` (M1) -> `91.4%` (M2)；LongMemEval-S：`58.8%` (M0) -> `70.0%` (M1) -> `72.6%` (M2，较最强基线 `+14.3`) | 高准确率主要来自“结构化事实索引 + 按查询意图切换预算 + 溯源回填”，而不止靠更大上下文 |
| 程序性/经验复用 | MetaClaw-Bench：`49.2%`（对比 MetaClaw skill library 基线 `44.0%`）；ALFWorld/WebShop 取得最优均值成功率 | 仅当经验文本通过原话引用校验与作用域约束时，程序性记忆才具备净收益 |
| 写入与推理代价 | M1 文档写入耗时较 M0 慢 `3.8x~4.0x`；DetectiveQA Answer tokens 达 `1.16M`（HyperMem 为 `0.35M`）；ALFWorld test tokens 居同类记忆方法最高；第 5 节 Limitations 明确指出消融按模块组叠加（未逐一拆解单模块净贡献）且未单列用户记忆写入 token 成本 | 直接搬运 Neo4j + LLM 图谱抽取/重排/夜间 LLM 合成，会反向击穿 `agent-body` `Track 3 uncached` 的 token 经济性与极简栈契约 |

结论：**不搬运 LLM-heavy 组件与重基础设施，仅提炼其中 4 项零 LLM / 纯确定性机制，先冻结储备，待外部 Canary 窗口收敛后按门禁评估解冻**。

## 决策

在 R8 收敛期与外部 Canary 截止日（`2027-01-08`）前，**严格保持 0 代码、0 Schema、0 新表、0 新 MCP 工具变更**。仅将以下 4 项确定性机制记为 Post-Canary M2 候选：

### 候选 1：查询算子分类与确定性 Token/Row 预算路由

- **论文来源**（Section 2.4 / Appendix A.3）：按查询语义区分 `single`、`temporal`、`intersection`、`list-union`、`count` 5 类算子并分配固定行预算（如 `single` 为 `6` 条基础 + `4` 条引用回填，递进至 `count` 为 `8` 条基础 + `12` 条引用回填）。
- **映射模块**：[`jit_pack.rs`](../../src/memory/jit_pack.rs)、[`hybrid.rs`](../../src/memory/hybrid.rs)。
- **确定性落点**：基于规则/词法判断查询类型（单事实、时间区间、实体交集、集合枚举、计数），对单点 factual 查询收紧 `jit_pack` 注入上限与 `limit`，直接压低 `Track 3 uncached` 单轮固定注入开销。

### 候选 2：Anchor / Hub 抑制与多信号融合打分

- **论文来源**（Section 2.4 / Appendix A.3）：节点检索打分 `s_A = s_vec + s_exact + s_lex + s_pred + s_spec - s_hub`，显式惩罚连接过宽的高频泛化节点（hub penalty），并与特定性信号相加。
- **映射模块**：[`hybrid.rs`](../../src/memory/hybrid.rs)、[`mod.rs`](../../src/memory/mod.rs)。
- **确定性落点**：在现有向量/FTS/RRF 融合之外，引入纯局部统计的度数惩罚或高频低区分度词项惩罚（`-s_hub`）与精确符号/路径匹配加成（`s_exact`），无需图数据库即可抑制“高频万金油记忆”挤占 Top-K。

### 候选 3：双轨语义/情景去重标识与 `P_u` 只读派生不变量

- **论文来源**（Section 2.3 Eq. 6–8 / Section 2.5 / Appendix A.3）：
  - 区分**语义事实**（`H(u, p, \sigma(f))`，同主体同断言跨时间去重）与**情景事实**（`H(u, p, \sigma(f), \chi(f))`，缺省显式时间时退回不可变 `memory_id`，仅同日近邻复述折叠）；
  - AutoDream 对受控安全实体集合 `T_safe = {person, organization, location, object, concept}`（明确排除 `event` / `date` / `content` / `method` / `other`）执行有界配对合并（每周期中间 `80`、终合并 `120` + 修复 `60`），仅用满足交换律的无损操作（Union / Sum / Max）并维护负决策缓存 `\mathcal{N}`，且严格保持原文存储 `P_u` 不可变。
- **映射模块**：[`admission.rs`](../../src/memory/admission.rs)、[`sleep_compaction.rs`](../../src/memory/sleep_compaction.rs)、[`revision.rs`](../../src/memory/revision.rs)、[`contradiction.rs`](../../src/memory/contradiction.rs)。
- **确定性落点**：继续巩固 `P_u`（[`revision.rs`](../../src/memory/revision.rs) 原文链与 `outdated` 历史保留）与索引派生层边界；`SleepTimeCompactor` 增加周期配对上限、`T_safe` 白名单约束与已知不可合并对缓存，防止无界扫库与语义误合并。

### 候选 4：程序性/经验规则的逐字引文校验门禁

- **论文来源**（Section 2.5 / Appendix A.6）：生成或晋升程序性记忆/经验片段时，强制校验其引用片段是否在源 transcript/experience 中作为精确子串出现（exact substring occurrence），杜绝幻觉总结混入高权重策略库。
- **映射模块**：[`admission.rs`](../../src/memory/admission.rs)、[`receipt.rs`](../../src/memory/receipt.rs)。
- **确定性落点**：在无 LLM 准入门控中增加确定性证据子串/路径校验，与现有 `RecallReceipt` 脱敏溯源回执对齐，增强抗投毒与可审计性。

## 非目标

明确**不引入**以下高复杂度 / 高开销设计：
1. **不引入独立图数据库（Neo4j / 嵌入式图库）或同步 LLM 超图抽取管线**：避免写入延迟膨胀 `3.8x~4.0x` 与维护第 4 套存储后端；
2. **不引入查询期 LLM 改写 / 答案精炼循环 / 夜间 LLM AutoDream 合成**：防止出现类似 DetectiveQA `1.16M` tokens 的推理成本膨胀；
3. **不拆改现有 6 类主体模型或新增 MCP 工具 / SQL 表**：当前 `body_state` `core` 档与 `43` MCP 工具冻结不变，[`continuity.rs`](../../src/body/continuity.rs) 的 `ContinuityCapsule <= 300 tok` 契约不受影响。

## 验收与复查

解冻本 ADR 任一候选项前，须同时满足以下 Go/No-Go 门禁（缺一不可）：
1. **时间窗口门禁**：`v1.2.3` 已正式签名发布并完成公开资产验收，当前严格处于至 `2027-01-08` 的外部 Canary 观察期，Canary 结束且基线验收完成后方可立项排期；
2. **性能与 Token 净收益门禁**：任一候选项进入实施前，须通过 Track 3 `uncached` 基准对比（目标将其由 `-19.29%` 推进至 `<= -30%` 且维持 `0` decoy leaks），并实测写入 P95 延迟增量不超过基线 `+15%`；
3. **架构不变量门禁**：坚持 0 新表、0 新 SPI、0 新外部运行时依赖、`core` 档 MCP schema 零膨胀，优先从最轻量的 **候选 1 + 候选 2** 做单点基准消融（不打包叠加以免重蹈“分组消融无法归因”覆辙）。
