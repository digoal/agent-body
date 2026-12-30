# 06 · 检索索引访问方法扩展最佳实践：`IndexAmRoutine`、`OpStrategy` 与 RRF 多路融合召回实战

做 AI 上下文检索，很多人一上来就把所有精力花在“换一个更强的向量模型”或者“加一个更贵的重排器”上。可真到生产环境里跑起来，你会发现最让人头疼的翻车现场往往特别朴素：

用户敲了一个 `shadow ab engine`，代码库里明明躺着 `ShadowAbEngine`，纯词法匹配漏掉了；运维手抖把 `PostgresConnectionPool` 打成 `PostgrsConnectonPool`，精确检索直接返回空；好不容易接了第二家检索引擎做双路召回，一上线发现两边打分尺度根本不在一个维度——BM25 动辄 8.5，余弦相似度永远卡在 0.78，硬加权的结果就是一方彻底淹没另一方。更要命的是，某天向量库网络抖了一下，整个搜索接口跟着一起挂。

从第一性原理看，多路检索从来不是“找一个通吃天下的神仙引擎”，而是解决两个正交问题：**单通道算准局部相关性，微内核负责跨通道去重、归一化与安全兜底。**

PostgreSQL 早在几十年前就把这件事抽象成了教科书级别的 `IndexAmRoutine` + `Operator Strategy Number` 契约——存储引擎不管索引里是 B-Tree、GIN 还是 HNSW，只管认策略号、要代价、拉候选集。Agent Body 把这套抽象原样搬进了微内核：[`kernel/body-sdk/src/routines.rs`](../../kernel/body-sdk/src/routines.rs) 定义 `IndexAmRoutine` 与 `OpStrategy`，[`kernel/body-kernel/src/rrf_executor.rs`](../../kernel/body-kernel/src/rrf_executor.rs) 实现 `RrfMergeExecutor`。

结果很干脆：**无论你明天想接 Elasticsearch、OpenSearch、Meilisearch、Tantivy，还是 Qdrant、Milvus，微内核一行代码不用改，插上就能参与多路融合召回。**

这篇实战把官方纯 Rust 样板 [`contrib/idx_fts_fuzzy/`](../../contrib/idx_fts_fuzzy/) 和微内核融合引擎从头拆透，最后给你一份可以直接照抄的 **6 步标准化接入蓝图**。

---

## 一、核心架构拆解：为什么“策略号 + 代价估算 + RRF”能解耦所有检索引擎？

先看全景图：

![IndexAmRoutine × OpStrategy × RrfMergeExecutor 解耦架构全景](svg/index-am-rrf-architecture.svg)

整条链路把职责切成了三刀，每一刀都卡在清晰的边界上：

### 1. 第一刀：`OpStrategy`（1~5）统一检索语义
在 [`kernel/body-sdk/src/routines.rs`](../../kernel/body-sdk/src/routines.rs) 里，`OpStrategy` 把跨引擎的检索意图收敛成 5 个标准策略号：

| 策略名 | 策略号 | 典型适用引擎 | 语义定位 |
| --- | :---: | --- | --- |
| `OpStrategy::Exact` | `1` | `idx:fts_fuzzy` / ES / Tantivy | 精确匹配、规范化拆词短语匹配 |
| `OpStrategy::Prefix` | `2` | `idx:fts_fuzzy` / Meilisearch / Trie | 前缀补全与标识符渐进搜索 |
| `OpStrategy::Fuzzy` | `3` | `idx:fts_fuzzy` / ES / Meilisearch | 拼写容错、Bigram Jaccard 与编辑距离 |
| `OpStrategy::Vector` | `4` | Qdrant / Milvus / pgvector | 语义向量近邻召回 |
| `OpStrategy::GraphHop` | `5` | `idx:graph_relate` / Neo4j / AGE | 多跳关系与爆炸半径扩散 |

每个索引扩展还可以配套注册 `OperatorRoutine`（比如 `idx_fts_fuzzy` 注册了 `op:fts_exact` 和 `op:fts_fuzzy`），把“算子怎么判真假”和“索引怎么加速扫”统一挂在同一个策略号下。

### 2. 第二刀：`IndexAmRoutine` 把索引生命周期关进标准契约
微内核只通过这 7 个方法跟索引扩展打交道：
- `am_id()` 与 `default_weight()`：声明通道唯一标识与默认融合权重；
- `amcostestimate(&IndexScanDesc) -> IndexCostEstimate`：返回 `available`、`est_latency_us` 与 `est_selectivity`；
- `amgetmulti(&IndexScanDesc, &dyn TableAmRoutine) -> Result<Vec<IndexHit>>`：执行单通道检索，支持把标量过滤和 RLS 谓词一起带下来；
- `aminsert(&EvidenceTuple)`、`amdelete_by_source(&str)`、`amvacuum()`：负责增量入库、按来源清理与碎片整理。

### 3. 第三刀：`RrfMergeExecutor` 把“跨引擎打分不可比”彻底抹平
RRF（Reciprocal Rank Fusion，倒数排名融合）最大的好处是不看各个引擎的绝对分数（BM25 是 12.3 还是向量余弦 0.81 都无所谓），只看**名次**。默认平滑常数 `DEFAULT_RRF_K = 60.0`（见 [`rrf_executor.rs`](../../kernel/body-kernel/src/rrf_executor.rs)）：

```text
rrf_delta = norm_w / (rrf_k + rank_1based)
```

这样一来，只要两个通道都把同一个实体排在前列，它的融合分就会自然抬升；而某一通道的异常高分或量纲漂移，根本没机会劫持全局榜单。

> **适用边界与替代结论**：这套方案最适合**多源异构证据召回**（代码符号 + 文档全文 + 向量语义 + 图谱依赖需要同时参与排序）。如果你的假设变了——比如业务只有单一超大规模全文集群、且已经为特定行业调好了 LTR（Learning to Rank）精排模型——那直接在单个通道内完成精排会更省事，RRF 反而是第二层可选护栏。

---

## 二、深度剖析：`contrib/idx_fts_fuzzy/` 怎么用纯 Rust 打赢精确、拆词与容错？

先看这张融合链路图，上半段是通道内部打分，下半段是微内核融合与安全拦截：

![多策略打分、RRF 权重重归一化与安全二次拦截链路](svg/index-am-scoring-and-rrf-flow.svg)

`contrib/idx_fts_fuzzy/` 是一套标准五件套编译期扩展（[`Cargo.toml`](../../contrib/idx_fts_fuzzy/Cargo.toml)、[`idx_fts_fuzzy.control.toml`](../../contrib/idx_fts_fuzzy/idx_fts_fuzzy.control.toml)、[`sql/idx_fts_fuzzy--0.1.0.sql`](../../contrib/idx_fts_fuzzy/sql/idx_fts_fuzzy--0.1.0.sql)、[`src/lib.rs`](../../contrib/idx_fts_fuzzy/src/lib.rs)、[`tests/regress.rs`](../../contrib/idx_fts_fuzzy/tests/regress.rs)），零外部 C 依赖，入口用 `body_module_magic!()` 声明 ABI。

### 1. 标识符感知拆词：别再把 `ShadowAbEngine` 当成一个词
[`src/scoring.rs`](../../contrib/idx_fts_fuzzy/src/scoring.rs) 里的 `split_identifier_terms()` 同时处理驼峰边界（`aB`、`0B`、`ABc` 三类切点）、蛇形/连字符（`_` / `-`）以及 CJK 字符（单字 + 相邻二元组合）。

所以：
- `ShadowAbEngine` → `["shadow", "ab", "engine"]` → `"shadow ab engine"`
- `shadow_ab_engine` → `["shadow", "ab", "engine"]` → `"shadow ab engine"`

哪怕开发者搜的是空格分隔的自然词，也能直接命中驼峰命名实体。

### 2. 分层打分与有界容错：算得准，还不怕短词误命中
`score_document()` 按策略逐级叠加得分，并把命中依据写进 `reasoning_path`（方便事后审计为什么这条排第一）：
- **基础层（全策略共享）**：原串大小写无关包含 `+2.0`（`exact_substr`），拆词短语包含 `+1.5`（`split_phrase`），再叠加标准 **Okapi BM25**（`k1 = 1.2, b = 0.75`）；
- **前缀层（`strategy_num == 2`）**：按查询词命中前缀的比例叠加 `+0.8 × ratio`（`prefix`）；
- **模糊层（`strategy_num >= 3`）**：
  - 字符 Bigram Jaccard 相似度 `>= 0.30` 时，叠加 `+0.9 × jaccard`（`bigram_jaccard`）；另外 `FtsFuzzyOperator::evaluate` 的独立判定阈值更严格，要求 `>= 0.40`；
  - 有界 Levenshtein 编辑距离（`bounded_levenshtein`）：每行计算时只要 `row_min > max_dist` 立刻提前剪枝返回 `None`；容差策略 `edit_tolerance_for_len` 严格卡死：**词长 `< 4` 不允许编辑距离容错，`4~5` 容差 `1`，`>= 6` 容差 `2`**。这直接避免了短词（如 `id`、`db`、`io`）一错拼就把不相干单词全捞进来。

### 3. 代价估算与生命周期
- `amcostestimate()`：空查询直接返回 `available = false`；非空时返回 `est_latency_us: 120`，`Exact` 选择率估 `0.08`，其它策略估 `0.25`。
- `aminsert()` / `amdelete_by_source()` / `amvacuum()`：用 `RwLock<BTreeMap<(String, String), CachedDoc>>` 维护进程内文档词表缓存，按 `source_ext` 或 `entity_id` 精确删除，`amvacuum()` 剔除空词条或空 ID 的无效条目。
- 私有状态表：迁移脚本 [`sql/idx_fts_fuzzy--0.1.0.sql`](../../contrib/idx_fts_fuzzy/sql/idx_fts_fuzzy--0.1.0.sql) 只创建带前缀的 `ext_idx_fts_fuzzy__terms` 及其索引 `ext_idx_fts_fuzzy__idx_term`，微内核的 `exec_scoped_migration` 沙盒确保扩展绝不会越界碰系统表或其它扩展的表。

---

## 三、关键护栏：通道挂了怎么办？权限变了怎么办？

写检索最怕“平时很炫，出事漏数据”。`RrfMergeExecutor::execute_scan()` 在融合前后焊死了四道硬护栏：

1. **严格 Fail-Closed 准入**：请求进入后先跑 `PlannerRewriteHook`。如果返回 `PlanRewriteVerdict::Reject` 直接阻断；如果调用方显式传了 `allowed_channels: Some(vec![])`，或者 Hook 把 `plan.channels` 清空了，**一律返回 0 命中，绝不退化成“放行全部通道”**。
2. **掉线自动摘除与权重重归一化**：每个候选通道都先过 `amcostestimate(scan)`。凡是 `available == false`、权重 `<= 0` 或非有限浮点数的通道，统一记入 `dropped_channels`，剩余活跃通道按 `norm_w = raw_w / Σ(active_w)` 重归一化。比如源码单测里 `ch_offline`（0.5）掉线后，`ch_lexical`（0.3）和 `ch_graph`（0.2）自动变成 `0.6` 与 `0.4`，不会因为一个通道挂了就把总分腰斩或让接口报错。
3. **稳定去重与可解释排序**：按 `(entity_type, entity_id)` 合并多路命中，保留所有 `matched_channels`、`channel_scores` 与 `reasoning_paths`；排序先按 `rrf_score` 降序，同分按 `entity_id` 升序兜底，杜绝榜单抖动。
4. **回表 + RLS 二次校验 + `TupleRedactHook` 出站脱敏**：即使某个第三方索引通道自己忘了过滤或缓存脏了，只要微内核发现缺少 `tuple` 就会按 `rls_filter` 回表 `entity_get`，并再次用 `pred.matches_tuple(t)` 核验；随后在 `Outbound` 方向强制执行 `TupleRedactHook`——返回 `Redacted` 标脏 `tuple.redacted = true`，返回 `Blocked` 直接剔除并递增 `blocked_count`。

---

## 四、本机真实测试与基准实证

先看实测数据看板（全部为本机 debug 模式实跑结果，未编造任何未测的 release QPS 指标）：

![本机实测数据看板](svg/index-am-empirical-benchmark.svg)

**宿主机环境**：8 vCPU / 15 GiB RAM（无 Swap）/ Linux `6.12.107+deb13-amd64` / `debug` profile（`unoptimized + debuginfo`）。

### 1. 可复现命令与真实输出片段

```bash
# 0. 宿主机信息
nproc && free -h && uname -r

# 1. 扩展官方回归（ext-idx-fts-fuzzy）
export PATH="$HOME/.cargo/bin:$PATH"
time RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/idx_fts_fuzzy/Cargo.toml -- --nocapture

# 2. 微内核回归（含 rrf_executor 两项核心测试）
time RUST_TEST_THREADS=1 cargo test --locked --manifest-path kernel/body-kernel/Cargo.toml -- --nocapture

# 3. 主仓对照回归（突破 5000 行截断、CJK 零噪声与 shadow_ab_compare）
time cargo test --locked --test superset_search_regression -- --nocapture
```

真实输出摘要：

| 套件 | 命令口径 | 通过/总数 | 用例耗时 | 端到端 `real` | 关键验证点 |
| --- | --- | :---: | :---: | :---: | --- |
| `ext-idx-fts-fuzzy` | `contrib/idx_fts_fuzzy/Cargo.toml` | `2 / 2` | `0.06s` | `0.334s` | 驼峰拆词、Exact/Fuzzy 算子、安装迁移、`ShadowAbEngine` / `shadow ab engine` / `PostgrsConnectonPool` RRF 召回 |
| `agent-body-kernel` | `kernel/body-kernel/Cargo.toml` | `43 / 43` | `0.41s` 合计 | `0.736s` | `rrf_renormalizes_weights_and_enforces_rls_and_redaction`、`rrf_empty_allowed_channels_or_cleared_plan_fails_closed` 全绿 |
| `superset_search_regression` | 主仓对照口径 | `3 / 3` | `2.19s` | `2.470s` | `test_shadow_ab_compare_detailed_superset_and_backfill`、`test_superset_over_grep_exact_private_fn_cjk_and_zero_noise`、`test_search_breaks_5000_row_truncation_limit_and_excludes_missing` |

> `agent-body-kernel` 43 项构成：单测 `24`（`0.35s`）+ `action_envelope` `5`（`0.03s`）+ `catalog_integration` `5`（`0.03s`）+ `execution_invariants` `8`（`0.00s`）+ `fault_injection` `1`（`0.00s`）。

---

## 五、坦诚说局限：当前 `idx:fts_fuzzy` 不适合干什么？

吹得再好不如先把边界摊在桌面上：

1. **它目前是“扫描 + 内存缓存”样板，不是倒排引擎**：仔细看 [`contrib/idx_fts_fuzzy/src/lib.rs`](../../contrib/idx_fts_fuzzy/src/lib.rs) 的 `amgetmulti()`，它会调用 `am.entity_scan(&filter, scan.rls_filter.as_ref())` 把符合标量过滤的实体拉出来再现场拆词构建 `Bm25Corpus`。万级以内小中规模场景很稳、部署成本为零；但一旦实体涨到十万、百万级，必须在 `amgetmulti()` 里切换成真正读取 `ext_idx_fts_fuzzy__terms` 倒排表或接入 Tantivy / ES / OpenSearch。
2. **CJK 只有单字和相邻二元，没有深度语义**：`flush_cjk_run` 能解决中文关键词与短语匹配，但同义词改写（比如搜“防雪崩”找“熔断降级”）必须交给 `OpStrategy::Vector` 通道（如 Qdrant / Milvus）。
3. **外部集群的 `amcostestimate()` 需要你补熔断**：当前本地样板的 `amcostestimate()` 只判查询是否为空并返回固定 `120 us`。接远程 ES/Qdrant 时，绝不能在每次 `amcostestimate()` 里做阻塞 HTTP ping，否则反而放大尾延迟——正确做法是结合后台健康探测或本地熔断器状态返回 `available: false`。
4. **本次未做 release 吞吐压测**：上面的耗时都是 `debug` profile 下的功能回归时间，不代表生产 `release` 模式的并发 QPS 或 P99。

---

## 六、6 步标准化接入蓝图：照抄就能接 ES / OpenSearch / Meilisearch / Tantivy / Qdrant / Milvus

![第三方检索引擎接入 IndexAmRoutine 的 6 步标准化蓝图](svg/index-am-extension-blueprint.svg)

照着这 6 步走，第三方检索引擎就能无缝并入微内核 RRF 融合：

1. **创建标准五件套**：建 `contrib/idx_<engine>/`，补齐 `Cargo.toml`、`idx_<engine>.control.toml`、`sql/idx_<engine>--0.1.0.sql`、`src/lib.rs`（顶部加 `body_module_magic!()`）和 `tests/regress.rs`。
2. **声明扩展私有状态表**：`table_prefix` 统一用 `ext_idx_<engine>__`，只存同步游标、term 统计或分片元数据；权威事实源永远留在 `TableAmRoutine`。
3. **映射 `OpStrategy` 与操作符**：按引擎强项认领策略号——Elasticsearch / OpenSearch / Meilisearch / Tantivy 主打 `Exact (1)` / `Prefix (2)` / `Fuzzy (3)`，Qdrant / Milvus 主打 `Vector (4)`，必要时配套实现 `OperatorRoutine`。
4. **实现 `amcostestimate()` 优雅降级**：空查询、连接池不可用、熔断打开或超时率超阈值时直接返回 `available = false`，让 `RrfMergeExecutor` 无感摘除并重归一化其它通道。
5. **实现读写与清理生命周期**：`amgetmulti()` 尽量把 `scalar_filters` 与 `rls_filter` 下推到引擎查询 DSL；完整实现 `aminsert()`、`amdelete_by_source()`、`amvacuum()`；记住微内核最后还会做一次 RLS 与 `TupleRedactHook` 二次拦截。
6. **单点注册与端到端 RRF 回归**：在 `BodyExtension::register()` 中调用 `reg.register_index_am(...)`，然后在 `tests/regress.rs` 覆盖三类必测用例：**迁移与正常召回、通道掉线后的权重重归一化、以及 `allowed_channels` 清空时的 Fail-Closed 与脱敏拦截**。
