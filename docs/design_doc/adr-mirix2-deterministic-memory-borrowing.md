# ADR: 借鉴 MIRIX-2.0 的确定性记忆与进化超图架构（Experimental / Opt-in Only）

> 状态：Experimental / Opt-in Only（Option B 已入库，经 R9-1 默认关闭热路径降级为显式 opt-in）
> 日期：2026-12-10（R9-1 修订：2026-12-11）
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

结论：**不搬运 LLM-heavy 组件与重基础设施；仅提炼 4 项零 LLM / 纯确定性机制，且任何超图热路径接入必须在独立基准通过前保持默认关闭（opt-in）**。

## 决策与实证止血（Option B 已入库，R9-1 降级为默认关闭 opt-in）

`bdbc297` 在 `agent-body` 原生三存储底座（SQLite / PostgreSQL / DuckDB）内实施了 **Option B（库内 N 元双时态可进化超图）**，随后在 [hypergraph-option-b-bench.md](../eval/hypergraph-option-b-bench.md) 的自测基准中暴露显著写放大与检索退化：**SQLite 默认写入 P95 退化至 `2.63x–2.65x`、PG18 写入 P95 退化至 `2.96x`（`+15.347 ms`）、PG18 检索 P95 从 `38.73 ms` 升至 `144.34 ms`（`3.7x` 退化），而 `N=2000` 规模下 `Hybrid + Hypergraph` 相对 `Hybrid Baseline` 的 `Top-1 / R@5 / MRR` 为 `80% / 100% / 0.900`（零准确度增量）**。

因此经第 9 轮复盘（R9-1）裁决，立即收敛热路径行为，维持“基础设施可显式评估、默认热路径零回归税”：

1. **R9-1 显式 Opt-in 门控（默认关闭）**：
   - `MemoryManager`（[`src/memory/mod.rs`](../../src/memory/mod.rs)）、`HybridSearchEngine`（[`src/memory/hybrid.rs`](../../src/memory/hybrid.rs)）与后台周期整理（[`src/daemon/scheduler.rs`](../../src/daemon/scheduler.rs)）统一受 `[memory].hypergraph_projection_enabled`（默认 `false`）与 `AGENT_BODY_HYPERGRAPH_ENABLED` 控制；默认关闭时完全跳过 `project_memory_to_frames`、`recall_frames_for_query` 及后台 AutoDream；
   - 既有 CLI / Web 显式超图端点与测试例保留可调用，供离线消融与评估使用。
2. **三端已落地 Schema 与能力边界**：
   - `fact_frames`、`fact_frame_roles`、`graph_merge_lineage`、`graph_neg_cache` 4 张共享域表保留在 [`schema.sql`](../../src/storage/schema.sql)、[`pg_schema.sql`](../../src/storage/pg_schema.sql) 与 [`duckdb_schema.sql`](../../src/storage/duckdb_schema.sql)（及 `StorageMigrator` 步骤 16）；
   - [`FactFrameStore`](../../src/storage/capabilities.rs)（16 个方法）通过 [`frames_facade.rs`](../../src/storage/frames_facade.rs) 暴露并维持 `43` 个 MCP 工具零新增，但明确锁定 `effective_spi_methods_total <= 130` 上限禁止继续扩张。
3. **零 LLM 确定性超图进化引擎（[`src/fact/frame_evolution/`](../../src/fact/frame_evolution/mod.rs)）**：
   - 双轨发生身份键（情景无日期按 `source_memory_id` 防塌缩，同日归并；语义按 `(kind, predicate, sorted_roles)` 可交换合并）；
   - 隐私门禁（`vault`/`secret`/`private` 等标签写为 `indexable=false`，排除召回）、程序性精确子串引文门禁（未命中原文直接 `quarantined`）及单值谓词写时退位；
   - 5 类查询算子预算封顶（`10~20` 行）+ 枢纽实体对数度数惩罚 + `Count` 算子对 `planned=true` 降权；
   - 增量 AutoDream（`T_safe` 实体白名单 + 可逆实体合并/回滚拆分 + `graph_neg_cache`）、命中/错失代谢衰减与成功母题晶化；
   - Fail-Soft 接入 [`src/memory/mod.rs`](../../src/memory/mod.rs)、[`src/memory/hybrid.rs`](../../src/memory/hybrid.rs) 与 [`src/daemon/scheduler.rs`](../../src/daemon/scheduler.rs)，严格保障 `memories` 原文底表只读不可篡改。

下面保留原 4 项确定性设计参考：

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
3. **不拆改现有 6 类主体模型、不新增 MCP 工具且不扩展默认上下文面**：当前 `body_state` `core` 档与 `43` MCP 工具受控封顶，[`continuity.rs`](../../src/body/continuity.rs) 的 `ContinuityCapsule <= 300 tok` 契约不受影响；现有 Option B 4 张超图域表与 16 个 `FactFrameStore` 方法隔离为 opt-in 储备，默认关闭。

## 验收与复查

将 `[memory].hypergraph_projection_enabled` 从默认 `false` 转正为默认 `true` 前，须同时满足以下 Go/No-Go 门禁（缺一不可；否则于 `R9-3` 触发下线或物理裁撤评估）：
1. **外部 Canary 时间窗口门禁**：`2027-01-08` 外部 Canary 窗口收官且完成基础冷启动转化基线评审；
2. **性能与 Token 净收益门禁**：通过 Track 3 `uncached` 独立基准对比（从 `-19.29%` 推进至 `<= -30%` 且维持 `0` decoy leaks），实测 SQLite/PG18 写入 P95 增量 `<= +15%` 且检索 P95 无明显退化；
3. **架构与 SPI 封顶门禁**：维持 `0` 新外部运行时依赖、`core` 档 MCP schema 零膨胀、且不再推高 `effective_spi_methods_total`（封顶 `130`）；单点优化优先以最小代价消融验证，不再盲目打包叠加。
