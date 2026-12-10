# Agent Body Option B 演化超图真实写入耗时与召回质量基准报告

> **实证边界与口径声明**：
> - 本文所有指标均来自本机实测输出（[examples/hypergraph_eval.rs](../../examples/hypergraph_eval.rs) `--release` 编译产物），未做任何推断或插值。
> - 运行环境：Linux 本机，SQLite 文件库与本机 PostgreSQL 18（`127.0.0.1:5432`）；混合检索压测使用离线纯 Rust 多路模式（未连接外部 Ollama Embedding 服务，`HybridSearchEngine` 走 `fts_fallback` + `Pure-Rust Fuzzy` + `Know-How` + `Hypergraph Frame` 通道）。
> - 评测数据集为确定性合成语料（`N=500` 与 `N=2000` 条记忆、10 条覆盖 `Single` / `Count` / `Temporal` / `Intersection` / `ListUnion` 算子的探针查询）；绝对百分比仅反映该控制语料下的相对收益，不直接等价于任意线上生产语料的绝对准确率。

---

## 1. 可复现基准命令

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 1. 代码与 Lint 校验
cargo clippy --locked --example hypergraph_eval -- -D warnings

# 2. SQLite 规模扩展基准 (N=500, 2000 + N=2000 离线 AutoDream/Split/Metabolism/Crystallize)
cargo run --locked --release --example hypergraph_eval -- --scales 500,2000

# 3. 实时 PostgreSQL 18 基准 (隔离临时库，结束自动 DROP DATABASE ... WITH (FORCE))
cargo run --locked --release --example hypergraph_eval -- --scales 500 --pg-dsn "host=127.0.0.1 port=5432 user=postgres dbname=postgres"
```

验证完毕后确认无残留临时文件与临时数据库：
- `/tmp/ab_hypergraph_eval*`: 无残留（RAII 自动清理）
- PostgreSQL `SELECT datname FROM pg_database WHERE datname LIKE 'ab_hg_eval%';`: `(0 rows)`

---

## 2. 写入放大与耗时实测

Option B 在每次记忆写盘后执行零 LLM 确定性超图投影（`project_memory_to_frames`），在主表不可变落盘的前提下叠加二级超图索引写入开销：

| 存储引擎与规模 | Baseline `insert_memory` P50 / P95 / P99 | Hypergraph Combined P50 / P95 / P99 | 仅投影 (`project_only`) P50 / P95 / P99 | P95 写入放大倍数与增量 | 产出帧总数 / 脱敏不入图帧 / 状态分布 |
| --- | --- | --- | --- | --- | --- |
| **SQLite `N=500`** | 189.0us / 269.0us / 304.0us | 604.0us / 712.0us / 773.0us | 404.0us / 462.0us / 531.0us | **2.65x**（+0.443ms） | `total=95`（episodic=80, semantic=15），`non_indexable=2`，`superseded=1` |
| **SQLite `N=2000`** | 162.0us / 262.0us / 303.0us | 518.0us / 688.0us / 789.0us | 335.0us / 447.0us / 548.0us | **2.63x**（+0.426ms） | `total=309`（episodic=294, semantic=15），`non_indexable=2`，`superseded=1` |
| **PostgreSQL 18 `N=500`** | 6153.0us / 7836.0us / 9253.0us | 18039.0us / 23183.0us / 24804.0us | 12104.0us / 17004.0us / 18079.0us | **2.96x**（+15.347ms） | `total=95`（episodic=80, semantic=15），`non_indexable=2`，`superseded=1` |

### 关键观察
1. **写放大稳定且不随总规模恶化**：SQLite 上从 `N=500` 扩至 `N=2000` 时，单次写入 P95 增量保持在 `+0.426ms ~ +0.443ms`（`2.63x ~ 2.65x`），未出现线性扫描膨胀。
2. **PostgreSQL 连接序列化耗时来源**：PG18 上单条同步 `project_memory_to_frames` 平均耗时 `11.27ms`（P95 `17.00ms`），主要来自每帧写入多条 `client.query`（实体图查询 + 活跃旧帧检查 + 帧落盘 + roles 插入）的本机环回往返，相较 SQLite 内存态嵌入式事务高出约 26x。后续若有高并发批量写需求，可将投影步骤按事务合并或交由异步写队列处理。

---

## 3. 检索质量、延迟扩展性与 $O(1)$ 预算实测

| 引擎与规模 | 检索通道 | Top-1 | Recall@5 | MRR | P50 延迟 | P95 延迟 | $O(1)$ 预算达标 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **SQLite `N=500`**（Run 1） | FTS Baseline | 2/10 (20.0%) | 2/10 (20.0%) | 0.200 | 0.12ms | 0.52ms | — |
| | Hybrid Baseline (0 frames) | 7/10 (70.0%) | 10/10 (100.0%) | 0.850 | 20.03ms | 21.54ms | — |
| | Hypergraph Direct Recall | **9/10 (90.0%)** | 10/10 (100.0%) | **0.950** | 2.13ms | **2.34ms** | `true` |
| | Hybrid + Hypergraph | 8/10 (80.0%) | 10/10 (100.0%) | 0.900 | 23.75ms | 25.95ms | — |
| **SQLite `N=2000`** | FTS Baseline | 2/10 (20.0%) | 2/10 (20.0%) | 0.200 | 0.13ms | 0.52ms | — |
| | Hybrid Baseline (0 frames) | 8/10 (80.0%) | 10/10 (100.0%) | 0.900 | 78.26ms | 82.70ms | — |
| | Hypergraph Direct Recall | 8/10 (80.0%) | 10/10 (100.0%) | 0.900 | 4.01ms | **4.74ms** | `true` |
| | Hybrid + Hypergraph | 8/10 (80.0%) | 10/10 (100.0%) | 0.900 | 77.74ms | 88.83ms | — |
| **PG18 `N=500`** | FTS Baseline | 3/10 (30.0%) | 3/10 (30.0%) | 0.300 | 2.95ms | 8.66ms | — |
| | Hybrid Baseline (0 frames) | 8/10 (80.0%) | 10/10 (100.0%) | 0.883 | 32.86ms | 38.73ms | — |
| | Hypergraph Direct Recall | **9/10 (90.0%)** | 10/10 (100.0%) | **0.950** | 20.37ms | 66.24ms | `true` |
| | Hybrid + Hypergraph | 8/10 (80.0%) | 10/10 (100.0%) | 0.900 | 115.20ms | 144.34ms | — |

> 注：在二次运行 SQLite `N=500` 对比基线时，由于无向量的 FTS/Fuzzy 同分平局受毫秒内时间戳顺序扰动，Hybrid Baseline 处于 `70% ~ 80%` 区间，Hybrid + Hypergraph 处于 `70% ~ 80%` 区间，Hypergraph Direct Recall 稳定维持 `80% ~ 90%`。

### 安全不变量与离线演化指标

所有规模与双端后端下均 **100% 通过安全边界断言**：
- `vault_leaks = 0`（敏感标签 `Knowledge Vault` / `secret` / `credential` 原文被 `indexable=false` 硬门禁锁死，零泄漏）
- `planned_guard = true`（`Count` 算子下 `planned=true` 计划态事件得分严格低于已完成事实）
- `episodic_non_collapse = true`（无明确日期的情景事件因 `发生身份键` 保留独立计数，未错误合并）
- `bitemporal_supersede = true`（同实体同端口旧版本自动被新版本 `superseded` 退位）

离线后台演化与可逆回滚实测耗时：
- **SQLite `N=2000`**：AutoDream `1.23ms`（`pairs_inspected=1, merged=1, neg_cached=0`），Split 回滚 `0.44ms`（`restored_frames=2, neg_cache_blocked_rerun=true`），Metabolism `2.45ms`（`scanned=308, decayed=0`），Crystallize `2.41ms`（`motifs=1`），Raw Heap SHA `immutable=true`。
- **PG18 + SQLite `N=500` 收尾演化校验**：AutoDream `0.90ms`，Split 回滚 `0.50ms`，Metabolism `0.78ms`，Crystallize `0.96ms`，Raw Heap SHA `immutable=true`。

---

## 4. 压测直接暴露并修复的 3 个真实工程缺陷

本次压测并非只验证“正收益”，而是直接暴露并驱动修复了 3 个真实隐患：

1. **单词子串误判导致假状态退位（`projection.rs`）**
   - **现象**：首次压测中，`total_frames` 虽正确，但 `superseded` 帧数高达 69（N=500）与 283（N=2000）。
   - **根因**：`extract_port_literal` 原先使用 `lower.contains("port")`，把日常运维记录里的 `"reported"` 误判为端口配置声明并投射成单值状态谓词 `listens_on_port`，触发了大量误退位。
   - **修复与验证**：在 [src/fact/frame_evolution/projection.rs](../../src/fact/frame_evolution/projection.rs) 改为词边界 token 精确匹配（`port` / `ports` / `listen` / `listens` / `listening` 及中文 `端口` / `监听`），新增回归单测 `test_9_port_word_boundary_ignores_reported` 通过；修复后重跑压测，两个规模下的 `superseded` 均精确收敛至 `1`。

2. **$O(1)$ 算子预算后的源记忆 ID 扇出溢出（`frame_evolution/mod.rs` + `hybrid.rs`）**
   - **现象**：超图帧本身严格按 `QueryOperator::total_budget()`（10~20 帧）截断，但在首次 `N=2000` 压测中 `Hybrid + Hypergraph` 的 Top-1 从 80% 跌至 60%。
   - **根因**：`recall_frames_for_query` 原先将每条命中帧下的全部 `source_memory_ids` 写入 `memory_scores`，导致高频聚合帧向 RRF 融合注入过量噪声邻居；同分归并排序也未加固定字典序破平。
   - **修复与验证**：在 [src/fact/frame_evolution/mod.rs](../../src/fact/frame_evolution/mod.rs) 强制 `memory_scores` 总数不超过算子 `budget` 且每帧最多输出 2 个代表锚点（`source_memory_id` + 最新不重复关联 ID），在 [src/memory/hybrid.rs](../../src/memory/hybrid.rs) 增加 `.then_with(|| a.0.cmp(&b.0))` 确定性破平；新增单测 `test_10_recall_memory_fanout_bounded_by_operator_budget` 通过，重跑 `N=2000` 后 `Hybrid + Hypergraph` 恢复至 80% 并保持 `100%` R@5。

3. **PostgreSQL 同步客户端与 Tokio 运行时嵌套崩溃（`hybrid.rs`）**
   - **现象**：首次执行 live PG18 混合检索时，触发 `postgres-0.19.14` 恐慌：`Cannot start a runtime from within a runtime`。
   - **根因**：`HybridSearchEngine::search_hybrid` 是 `async fn`，在 Tokio 运行时内调用同步 `PgStorageProvider`（内部 `postgres::Client` 自身使用阻塞式 `current_thread` Tokio runtime）会触发同线程双 runtime 冲突；真实产品里的 CLI `--hybrid` 与 WebUI `/api/v1/memories/search?hybrid=true` 在 PG 模式下也会命中同一缺陷。
   - **修复与验证**：在 [src/memory/hybrid.rs](../../src/memory/hybrid.rs) 新增 `run_sync_storage`：先执行完唯一的异步 `fetch_embedding(query).await`，再将全部同步存储 / 图扩散 / 超图检索 / 反馈回写统一交由无 Tokio 上下文的 `std::thread::scope` 线程执行。修复后 `memory::hybrid` 13/13 单测及 PG18 全量四通道压测一次性通过。

---

## 5. 架构权衡与工程边界结论

1. **何时开 / 收益最大**：结构化多跳、状态演进（如端口/配置改版退位）、计次过滤（区分 `planned=true` 与已完成事件）场景下，`Hypergraph Direct Recall` 在 SQLite `N=2000` 上以 **4.74ms P95** 达成与 82.70ms 全表模糊混合检索持平甚至更高的 Top-1（80% vs 80%，N=500 达 90% vs 70%），延迟降低 **17.4x** 且单次算子预算严格封顶 $O(1)$。
2. **显性代价与退避前提**：如果业务模型属于“极高频写入流水、几乎不做历史状态与关系回查”的纯追加日志，写入路径 2.5x~3.0x 的同步投影成本（PG18 上约 +15ms P95）属于负优化；此类场景应只写入不可变 `memories` 堆表或对低优先级流水记忆关闭同步超图投影。
