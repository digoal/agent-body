# 03 · 图谱与知识网络层扩展最佳实践：把嵌入式 openCypher 图引擎 `Relate` 无痛接进 Agent Body

做 Agent 生产落地久了，你会发现一个很反直觉的事实：**上下文检索翻车，往往不是向量不准，而是关系断了。**

比如你想让 AI 数字员工改一段公共配置，或者下线一个老服务。向量检索能给你找出一堆“字面/语义相似”的文档，全文检索能帮你搜到几个关键词出现的文件，但它们几乎都答不上来那个真正要命的问题——**动了这个节点，两跳、三跳之外有哪些 API 服务和夜间 Cron 任务会跟着炸？**

换句话说，语义解决“像不像”，图谱解决“连没连”。

今天这篇实战，我们就把 Agent Body 的图谱扩展样板 [`contrib/graph_relate/`](../../contrib/graph_relate/) 从头拆透：它怎么在不绑死重型外部图数据库、不给主二进制增加任何 C/C++ 编译依赖的前提下，通过 `dlopen` 把 `librelate_ffi.so`（ABI v2）变成开箱即用的多跳推演加速器，并在库缺失时无缝退回 SQLite/PG。文末还会给你一套**任意图引擎（Kuzu、Neo4j、Apache AGE、DuckPGQ、NebulaGraph）都能直接照抄的 6 步接入蓝图**。

---

## 一、先想清楚第一性原理：为什么不直接强绑一个图数据库？

很多团队做知识网络，第一步就上个独立的重型图集群。结果没过两个月就会撞上三座大山：

1. **部署税太高**：个人开发者或边缘节点只想跑一个轻巧的 `agent-body` 二进制，为了查几百上千个资产依赖，还要额外养一个 JVM 图服务和一套备份链路，性价比极低。
2. **真相源分裂**：资产扫描、依赖提取、事实记忆的权威账本本来就在 SQLite/PG 里。一旦把图库当成第二真相源，双写一致性和孤儿边清理会立刻变成新的故障源。
3. **故障半径放大**：如果主流程强依赖图数据库进程，图库一升级、一 OOM，整个 Agent 的变更影响分析跟着罢工。

所以 Agent Body 在微内核设计上做了一个非常克制的双轨取舍：

> **关系库（SQLite / PostgreSQL）永远是唯一真相源；嵌入式图引擎只做“可随时重建、缺失可自动降级”的多跳读加速层。**

这也直接回答了适用边界：**如果你的资产规模在万级节点以内、追求零运维成本与单机毫秒级多跳推演，`ext-graph-relate` 这种 `dlopen` 嵌入式方案就是甜点区**；如果未来假设变了——比如你要跨几十台宿主机做亿级边分布式图计算、或者需要 CDC 毫秒级实时流同步——再按文末蓝图切换独立图库扩展也不迟。

---

## 二、架构拆解：`contrib/graph_relate/` 怎么做到微内核零侵入？

看这张全景图，整个链路非常干净：

![ext-graph-relate 双轨架构全景](svg/graph-relate-extension-architecture.svg)

它严格遵循 Agent Body 的微内核防腐规约，核心只有四层：

### 1. 宿主真相源与隔离门禁（`src/links/relate_bridge.rs`）
`RelateGraphBridge::sync_from_storage()` 负责把宿主库里的三类数据收敛成统一的 `Entity` 节点与 `RELATES` 有向加权边：
- `assets` 表：只同步 `status = 'active'` 的活跃资产（已删除或归档资产不会混进图里）；
- `links` 表：显式硬依赖边，默认标为 `L1_EXPLICIT`；
- `fact_nodes` / `fact_edges` 表：带证据等级（`L1_EXPLICIT` / `L2_STRUCTURAL` / `L3_SEMANTIC`）的属性图谱，且**同步前强制检查 `fe.is_quarantined()`，自动跳过被隔离的可疑边**。

每次全量同步都在显式事务内提交并返回单调 `bookmark`（例如 `relate:2`）。这意味着就算 `graph.rl` 文件整个被删掉，一条 `agent-body links relate-sync` 就能无损重建。

### 2. 标准五件套与零编译依赖 `dlopen`（`contrib/graph_relate/`）
- `Cargo.toml`、`graph_relate.control.toml`、`sql/graph_relate--0.1.0.sql`、`src/lib.rs`（调用 `body_module_magic!()`）、`tests/regress.rs` 齐全；
- **编译期零 C/C++ 库链接**：通过运行期 `dlopen` + `dlsym` 按优先级探测 `显式 lib_path → 环境变量 RELATE_LIB → /usr/local/lib/librelate_ffi.so → /usr/lib`，并校验 **ABI v2**；
- 找不到 `.so` 时直接返回 `available: false` 的探测结构，连编译和启动都不会报错。

### 3. 统一索引接口：`IndexAmRoutine`（`idx:graph_relate`）
图引擎在微内核里注册了一个标准索引访问方法 `idx:graph_relate`：
- 当查询算子是 `OpStrategy::GraphHop` 时，直接下推 1..2 跳变长路径 openCypher，按 `1.0 / hops` 计分；
- 同时也实现了 `aminsert`、`amdelete_by_source` 与 `amvacuum`（触发引擎 `checkpoint`），让微内核无需知道背后到底是 `Relate` 还是别的图库。

### 4. 三个只读 `ProcRoutine` + 防覆写安全红线（`L0Observe`）
扩展一次性自动派生出 CLI 与 REST（`/api/v1/graph/relate/*`）三端一致的三个只读算子：
- `ext_graph_relate_status`：探测动态库 ABI、节点数与边数；
- `ext_graph_relate_query`：带静态只读护栏的 openCypher 查询；
- `ext_graph_relate_impact`：多跳爆炸半径推演。

更关键的是，这三个 Proc 都焊死了一条安全底线：**严禁调用方通过请求参数覆写宿主机配置的 `db_path` 或 `lib_path`**，从根上堵住任意路径探测与越权挂载外部动态库的风险（见回归测试 `test_p0_01_proc_rejects_caller_db_and_lib_path_override_and_blocks_cypher_call`）。

---

## 三、多跳推演、安全护栏与优雅降级：为什么它敢上生产？

先看流程图，把运行时的每一道开关看清楚：

![多跳爆炸半径推演、安全护栏与优雅降级链路](svg/graph-relate-impact-and-fallback-flow.svg)

### 1. 证据分级与跳数衰减：别让“弱相似”误报为“高危”
变更前风险评估（`ImpactAnalyzer::analyze_impact_weighted`）默认只纳入强依赖边（`min_weight = 0.50`，对应 `L1_EXPLICIT` 与 `L2_STRUCTURAL`），并按跳数指数衰减计算有效影响力：

```text
effective_score = Π(edge.weight) × 0.8^(hop - 1)
```

拿刚才真机冒烟的 3 节点拓扑算一笔账：
- `svc:demo_api` 直接依赖 `proj:demo_core`（权重 `0.95`，`depth = 1`）：`0.95 × 0.8^0 = 0.95`；
- `cron:demo_etl` 调用 `svc:demo_api`（权重 `0.80`，`depth = 2`）：`0.95 × 0.80 × 0.8^1 = 0.608`。

只有当你明确想探索“跨项目隐式关联”时，才手动开启 `include_semantic = true` 把 `L3_SEMANTIC` 边纳进来。这样既保住召回深度，又避免弱关联噪音把核心资产的风险等级虚抬成 `CRITICAL`。

### 2. 三重就绪判定 + 透明 BFS 降级
每次调用 `analyze_impact_weighted`，引擎会按顺序检查三件事：
1. `relate_enabled == true`；
2. 持久化图文件（如 `graph.rl`）已存在；
3. `dlopen` 加载 ABI v2 成功且查询返回非空结果。

只要任意一环不满足，调用立刻透明退回 SQLite / PG 原生 BFS。业务侧拿到的 JSON 结构体一模一样，唯一区别是 summary 里会坦诚标注 `[engine: relate-ffi]` 还是原生路径。

### 3. 双通道防打爆：只读词法护栏 + `statement_timeout` 熔断自愈
把图查询接口开放给 AI Agent，最大的风险不是它查错了，而是它**手滑生成一条 `DETACH DELETE` 或一条没有边界的笛卡尔积把宿主机打满**。`contrib/graph_relate/` 做了两道硬护栏：
- **词法级 `ensure_readonly_cypher`**：先剥离 `/* ... */`、`// ...` 注释和字符串字面量，再校验起始子句与禁写关键字。这样既不会误杀 `MATCH (n {label: 'MERGE DELETE'})`，又能精准拦截 `CREATE`、`MERGE`、`SET`、`DETACH DELETE`、`REMOVE`、`DROP INDEX`、`LOAD CSV` 等 7 类危险语句；
- **`statement_timeout` 中止与连接恢复**：底层执行超时后不会让连接进入“中毒不可用”状态，下一条正常查询立刻恢复响应。

### 4. 坦诚说清当前边界
别只听好话，下面这三条局限上线前心里必须有数：
- **快照同步而非实时 CDC**：当前 `relate-sync` 是全量快照同步，如果你刚改完 `fact_edges` 没执行同步，图引擎里看到的还是上一份快照；
- **关系类型有白名单校验**：通过 `fact manual edge` 录入边时，仅允许 `depends_on`、`calls`、`scheduled_by`、`reads`、`writes` 等内置语义边，拼错（比如写成 `triggers`）会被校验层直接拒绝；
- **嵌入式单库模型**：适合单机/团队级资产图，不适合高并发多节点分布式图写入。

---

## 四、本机真库实测与可复现步骤（零编造，全真实输出）

![librelate_ffi.so ABI v2 本机真库实测看板](svg/graph-relate-empirical-benchmark.svg)

### 1. 实测环境
- **宿主机**：8 vCPU / 15 GiB RAM / Linux `6.12.107+deb13-amd64`
- **图引擎动态库**：`/usr/local/lib/librelate_ffi.so`（**ABI v2**）
- **构建模式**：`debug` 未开启 release 优化（生产 release 模式延迟还会更低）

### 2. 官方真库回归（4/4 通过）
```bash
AGENT_BODY_REQUIRE_RELATE=1 RUST_TEST_THREADS=1 cargo test --locked -p ext-graph-relate --test regress -- --nocapture
```
实测输出：
```text
running 4 tests
test test_library_candidate_resolution_and_missing_fallback ... ok
test test_p0_01_proc_rejects_caller_db_and_lib_path_override_and_blocks_cypher_call ... ok
test test_readonly_cypher_guard_rejects_mutations_and_allows_reads ... ok
test test_relate_engine_full_lifecycle_and_kernel_extension ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s
```

### 3. 120 节点 × 300 边真实基准采样（20 轮预热后）

| 测试项 | 规模 / 参数 | 实测结果 | 备注 |
| --- | --- | --- | --- |
| 动态库探测 `probe_library` | 默认候选链 | `available=true`, **ABI v2** | 命中 `/usr/local/lib/librelate_ffi.so` |
| 全量持久化 `sync_graph` | 120 节点 / 300 边 | **133.25 ms**（wall 134.53 ms） | 落盘体积 **212 KiB**（`217,088 B`），`bookmark="relate:2"` |
| 冷重开 `open()` | 持久化目录重开 | **1.87 ms** | 120 节点 / 300 边完整恢复 |
| `analyze_impact` | `depth=1`, `L1+L2`, `min_w=0.50` | **P50 = 1.23 ms** / Avg = 1.30 ms | 10 命中（d1=10） |
| `analyze_impact` | `depth=2`, `L1+L2`, `min_w=0.50` | **P50 = 5.97 ms** / Avg = 6.01 ms | 81 命中（d1=10, d2=71） |
| `analyze_impact` | `depth=3`, `L1+L2`, `min_w=0.50` | **P50 = 11.64 ms** / Avg = 11.83 ms | 107 命中（d1=10, d2=71, d3=26） |
| `analyze_impact` | `depth=3`, 含 `L3`, `min_w=0.35` | **P50 = 17.11 ms** / Avg = 17.89 ms | 119 命中（d1=19, d2=90, d3=10） |
| `shortest_path` | 3 跳 `cron:job_060` → `proj:core_pg` | **P50 = 0.14 ms** / Avg = 0.19 ms | 命中最短路径 |
| `GraphHop` 1..2 跳 Cypher | `LIMIT 20` | **P50 = 0.39 ms** / Avg = 0.39 ms | 对应 `idx:graph_relate` 召回查询 |
| 只读护栏 `ensure_readonly_cypher` | 1 注释伪装读 + 7 危险写 | 读放行 **`true`** / 写拦截 **`7/7`** | 覆盖 `CREATE/MERGE/SET/DETACH DELETE/REMOVE/DROP INDEX/LOAD CSV` |
| `statement_timeout = 1 ms` 自愈 | 50k×50k 笛卡尔积 → `RETURN 1` | **`1.68 ms`** 中止 → **`0.19 ms`** 恢复 | 连接未中毒，立即可用 |

### 4. 一键可复现 CLI 端到端实操
在你的 `~/.agent-body/config.toml`（或临时隔离的 `AGENT_BODY_HOME`）启用配置：

```toml
[knowledge_graph]
relate_enabled = true
relate_timeout_ms = 5000
relate_max_rows = 100
relate_fallback_to_sqlite = true
```

依次执行以下 6 条命令即可完整复现（本次冒烟实测全部跑通）：

```bash
# 1. 初始化并探测图引擎
agent-body init
agent-body links relate-status

# 2. 写入三节点两边的最小拓扑（注意边类型须在内置白名单内）
agent-body fact manual node --id "proj:demo_core" --node-type project --name "demo_core" --label "Demo Core DB"
agent-body fact manual node --id "svc:demo_api" --node-type service --name "demo_api" --label "Demo API Service"
agent-body fact manual node --id "cron:demo_etl" --node-type cron --name "demo_etl" --label "Demo ETL Cron"
agent-body fact manual edge --source-id "svc:demo_api" --target-id "proj:demo_core" --relation depends_on --evidence-tier L1_EXPLICIT --weight 0.95
agent-body fact manual edge --source-id "cron:demo_etl" --target-id "svc:demo_api" --relation calls --evidence-tier L2_STRUCTURAL --weight 0.80

# 3. 同步至 graph.rl（本次实测 117.25 ms, bookmark="relate:2"）
agent-body links relate-sync

# 4. 只读 openCypher 查询（本次实测 0.70 ms, node_cnt=3）
agent-body links relate-query "MATCH (n:Entity) RETURN count(n) AS node_cnt"

# 5. 验证只读护栏拦截写语句（预期非零退出）
agent-body links relate-query "CREATE (x:Evil {id:'1'})"
# 实测输出: Error: 只读 Cypher 护栏拒绝非只读起始子句: CREATE

# 6. 多跳爆炸半径推演（自动走 [engine: relate-ffi] 并联动探测 .codegraph/）
agent-body links impact "proj:demo_core"
```

第 6 步真机输出片段（注意 `0.95 × 0.80 × 0.8 = 0.608` 精确命中衰减公式）：

```json
{
  "target": "proj:demo_core",
  "risk_level": "MEDIUM",
  "direct_dependents": [
    { "node_id": "svc:demo_api", "relation": "depends_on", "depth": 1, "weight": 0.95, "effective_score": 0.95, "evidence_tier": "L1_EXPLICIT" }
  ],
  "indirect_dependents": [
    { "node_id": "cron:demo_etl", "relation": "calls", "depth": 2, "weight": 0.8, "effective_score": 0.608, "evidence_tier": "L2_STRUCTURAL" }
  ],
  "total_dependents_count": 2,
  "has_codegraph": true,
  "codegraph_db": ".codegraph/codegraph.db"
}
```

---

## 五、举一反三：把任意图数据库接进 Agent Body 的 6 步蓝图

![任意图数据库接入 Agent Body 的 6 步标准化蓝图](svg/graph-extension-blueprint.svg)

如果你手里维护的是 **Kuzu、Neo4j、Apache AGE、DuckPGQ、NebulaGraph 或 Memgraph**，照着下面这 6 步就能高质量接入并对齐全部工程门禁：

1. **建标准五件套**：`contrib/graph_<engine>/` 下放齐 `Cargo.toml`、`graph_<engine>.control.toml`、`sql/`（私有表一律带 `ext_graph_<engine>__` 前缀）、`src/lib.rs`（调用 `body_module_magic!()`）与 `tests/regress.rs`。
2. **解耦驱动与降级**：嵌入式图库优先用 `dlopen` + ABI 版本探测（保持 `agent-body` 主二进制零重型编译依赖）；远程图服务走 Bolt/HTTP/PG 协议。无论哪种，都必须保证不可达时自动回退至 SQLite/PG BFS。
3. **对齐统一图模型与三层证据**：统一投影成 `Entity` 节点 + `RELATES` 有向加权边，完整保留 `weight` 与 `evidence_tier`（`L1_EXPLICIT` / `L2_STRUCTURAL` / `L3_SEMANTIC`），同步前强制跳过 `is_quarantined()` 隔离边。
4. **实现 `IndexAmRoutine`**：注册 `idx:graph_<engine>`，支持 `OpStrategy::GraphHop`（1..2 跳召回）、`amcostestimate`、`aminsert`、`amdelete_by_source` 与 `amvacuum`。
5. **焊死三道安全护栏与 3 个只读 Proc**：提供 `status` / `query` / `impact`（全部 `L0Observe`），实现词法级只读查询拦截、`statement_timeout` 熔断自愈，并严禁调用方覆写宿主机 `db_path` / `lib_path` / 连接串。
6. **真库回归 + 门禁收口**：在 `tests/regress.rs` 覆盖探测、只读拦截、超时恢复、持久化重开、微内核挂载与安全拒收，最后更新 `EVOLUTION_GUIDE.md` 并跑通 `make quality-gate` 全部 7 项门禁。

### 顺手给你一张图引擎选型速查表

| 候选图引擎 | 形态与接入方式 | 最适合什么场景 | 需要提前留意的代价 |
| --- | --- | --- | --- |
| **`Relate`（仓库样板）** | 嵌入式 `dlopen` (`librelate_ffi.so` ABI v2) | 单机/边缘零运维、万级节点毫秒级多跳推演 | 快照同步，需单独安装 `.so` |
| **Kuzu / DuckPGQ** | 嵌入式列存图 / DuckDB 扩展 | 偏分析型聚合、批量路径统计与本地离线审计 | 高频小事务并发写非强项 |
| **Apache AGE** | PostgreSQL 扩展插件 | 团队已用 `ext-mem-pg-tx`，希望记忆与图谱共库同事务 | 需要 PG 实例允许安装扩展，运维归 DBA |
| **Neo4j / Memgraph / NebulaGraph** | 独立服务（Bolt / RPC） | 多团队共享大规模知识网络、百万级以上节点与高并发 | 需独立集群运维与备份，严格守住真相源边界 |

---

## 延伸阅读

- [Agent Body 扩展最佳实践目录](README.md)
- [01 · 把 OceanBase SeekDB 接入 Agent Body：单引擎事务记忆实战与数据库扩展蓝图](01-database-extension-seekdb.md)
- [02 · `ext-mem-pg-tx` 多租户隔离实战：堵住接缝漏水，再用 PostgreSQL 18 `FORCE RLS` 焊死底线](02-pg-tx-multi-tenant-isolation.md)
- [进阶特性手册（06-advanced-features.md）](../manual/06-advanced-features.md)
- [开发者演进活地图（EVOLUTION_GUIDE.md）](../../EVOLUTION_GUIDE.md)
