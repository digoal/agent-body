# Agent Body 扩展功能最佳实践（Best Practices）

这里沉淀 **Agent Body 扩展机制的实战范本**：每一篇都坚持“代码真实落盘、环境真实跑通、数据真实实测、图解清晰直观、步骤可复现”，既方便开发者和数据库厂商照着抄作业，也适合直接用于技术社区和公众号传播。

## 目录索引

| 编号 | 主题 | 核心价值 | 对应实现 |
| --- | --- | --- | --- |
| [01](01-database-extension-seekdb.md) | **数据库层扩展最佳实践：把 OceanBase SeekDB 接入 Agent Body 事务海马体** | 用单引擎收敛事务双时态账本、墓碑擦除、中文全文检索（`ik`）与 HNSW 向量检索（`vsag`），附真实环境压测数据与**任意数据库厂商 6 步接入蓝图** | [`contrib/mem_seekdb/`](../../contrib/mem_seekdb/) · [`src/memory/adapters/seekdb.rs`](../../src/memory/adapters/seekdb.rs) |
| [02](02-pg-tx-multi-tenant-isolation.md) | **`ext-mem-pg-tx` 多租户隔离实战：堵住接缝漏水，再用 PostgreSQL 18 `FORCE RLS` 焊死底线** | 拆解六层纵深防线、SQLite 镜像污染与容灾 Fail-Open 两个真实接缝事故，附 PG 18.6 四租户 8 线程同键并发实测与开箱即用幂等脚本 `mem_pg_tx--rls-hardening.sql` | [`contrib/mem_pg_tx/`](../../contrib/mem_pg_tx/) · [`mem_pg_tx--rls-hardening.sql`](../../contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql) · [`tests/pg_tx_memory_integration.rs`](../../tests/pg_tx_memory_integration.rs) |
| [03](03-graph-knowledge-network-extension.md) | **图谱与知识网络层扩展最佳实践：把嵌入式 openCypher 图引擎 `Relate` 无痛接进 Agent Body** | 拆解“真相源在关系库、加速在 `dlopen` ABI v2 图引擎”双轨架构、三层证据衰减、只读 Cypher 护栏、`statement_timeout` 熔断自愈与**任意图数据库 6 步接入蓝图** | [`contrib/graph_relate/`](../../contrib/graph_relate/) · [`src/links/relate_bridge.rs`](../../src/links/relate_bridge.rs) · [`src/links/impact.rs`](../../src/links/impact.rs) |

## 阅读与复现约定

- **图表规范**：所有示意图均以独立 SVG 文件存于 [`svg/`](svg/) 子目录，采用浅底高对比配色，确保 GitHub、VS Code、静态站与公众号排版导出都清晰可读。
- **实证原则**：文中性能数据、版本号与命令输出均来自本机真实启动的数据库实例，并附完整硬件环境与复现脚本；凡未实测的指标绝不脑补。
- **开发规约**：新增任何扩展都遵循「微内核零侵入 + 标准五件套 + `ext_*__` 表前缀隔离 + 16 类一等公民对齐 + `make quality-gate` 全绿」，详见根目录 [`EVOLUTION_GUIDE.md`](../../EVOLUTION_GUIDE.md)。

## 后续规划

- `04`：跨协议与多 Agent 联邦扩展最佳实践（自定义 `BodyExtension` + `MeshEnvelope`）
- `05`：分析型 OLAP 与成本审计扩展最佳实践（DuckDB / ClickHouse 方向）
