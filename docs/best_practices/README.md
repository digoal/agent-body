# Agent Body 扩展功能最佳实践（Best Practices）

这里沉淀 **Agent Body 扩展机制的实战百科**：每一篇都坚持“代码真实落盘、环境真实跑通、数据真实实测、图解清晰直观、步骤可复现”，既方便开发者、数据库与中间件厂商照着抄作业，也适合直接用于技术社区和公众号传播。

## 目录索引（`01` ~ `10` 全景覆盖）

| 编号 | 扩展平面 / 主题 | 核心价值 | 对应实现 |
| --- | --- | --- | --- |
| [01](01-database-extension-seekdb.md) | **数据库层：把 OceanBase SeekDB 接入事务海马体** | 用单引擎收敛事务双时态账本、墓碑擦除、中文全文检索（`ik`）与 HNSW 向量检索（`vsag`），附真实压测数据与**任意数据库厂商 6 步接入蓝图** | [`contrib/mem_seekdb/`](../../contrib/mem_seekdb/) · [`src/memory/adapters/seekdb.rs`](../../src/memory/adapters/seekdb.rs) |
| [02](02-pg-tx-multi-tenant-isolation.md) | **多租户安全：`ext-mem-pg-tx` + PostgreSQL 18 `FORCE RLS` 加固** | 拆解六层纵深防线、SQLite 镜像污染与容灾 Fail-Open 事故，附 PG 18.6 四租户 8 线程同键并发实测与幂等脚本 `mem_pg_tx--rls-hardening.sql` | [`contrib/mem_pg_tx/`](../../contrib/mem_pg_tx/) · [`mem_pg_tx--rls-hardening.sql`](../../contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql) · [`tests/pg_tx_memory_integration.rs`](../../tests/pg_tx_memory_integration.rs) |
| [03](03-graph-knowledge-network-extension.md) | **图谱与知识网络：嵌入式 openCypher 图引擎 `Relate` 无痛接入** | 拆解“真相源在关系库、加速在 `dlopen` ABI v2 图引擎”双轨架构、三层证据衰减、只读 Cypher 护栏、超时熔断自愈与**任意图数据库 6 步蓝图** | [`contrib/graph_relate/`](../../contrib/graph_relate/) · [`src/links/relate_bridge.rs`](../../src/links/relate_bridge.rs) · [`src/links/impact.rs`](../../src/links/impact.rs) |
| [04](04-out-of-process-fdw-sandbox-extension.md) | **轨 B 进程外 FDW 沙盒：零 Rust 门槛接入 CMDB / 工单 / 飞书 / Jira** | 拆解 `FdwRoutine` + `body-protocol` JSON-RPC 2.0 + `oop_sandbox.rs`（白名单隔离/超时强杀/Fail-Closed），实测 50 轮冷启动延迟与 **多语言 6 步蓝图** | [`contrib/fdw_cmdb_ticket/`](../../contrib/fdw_cmdb_ticket/) · [`oop_sandbox.rs`](../../kernel/body-kernel/src/oop_sandbox.rs) · [`body-protocol`](../../kernel/body-protocol/src/lib.rs) |
| [05](05-security-compliance-hook-chain-extension.md) | **零信任安全与合规拦截：`HookChain` 焊入 mTLS/RBAC、PII 脱敏与 SIEM** | 拆解 7 大 Hook 插槽与 `FailClosed`/`FailOpen` 分级铁律、Java `-D`/PII 双相脱敏、RingBuffer 背压封顶与 **IAM / 脱敏网关 / SIEM 6 步蓝图** | [`contrib/hook_auth_mtls_rbac/`](../../contrib/hook_auth_mtls_rbac/) · [`contrib/hook_gov_compliance/`](../../contrib/hook_gov_compliance/) · [`contrib/hook_audit_siem/`](../../contrib/hook_audit_siem/) |
| [06](06-index-am-and-rrf-retrieval-extension.md) | **检索索引访问方法：`IndexAmRoutine`、`OpStrategy` 与 RRF 多路融合** | 拆解驼峰/蛇形拆词、BM25、Bigram Jaccard、有界 Levenshtein、`amcostestimate` 与 RRF 融合，附 **ES / OpenSearch / Tantivy / Qdrant / Milvus 6 步蓝图** | [`contrib/idx_fts_fuzzy/`](../../contrib/idx_fts_fuzzy/) · [`rrf_executor.rs`](../../kernel/body-kernel/src/rrf_executor.rs) |
| [07](07-infra-probes-observability-and-custom-distro.md) | **基础设施探针、可观测诊断与零 C++ 精简发行版裁剪组装** | 实测 `probe_linux_ops` / `probe_db_engines` / `probe_jvm_middleware` / `obs_telemetry` 与 **3 套瘦身 92%+ 发行版**（零 `libstdc++6` / 零 `duckdb`）与 **信创/AIOps 6 步蓝图** | [`contrib/probe_linux_ops/`](../../contrib/probe_linux_ops/) · [`contrib/probe_db_engines/`](../../contrib/probe_db_engines/) · [`contrib/obs_telemetry/`](../../contrib/obs_telemetry/) · [`distributions/`](../../distributions/) |
| [08](08-zero-compile-gene-and-role-packs-extension.md) | **零编译扩展双杀：基因包（RFC 27）× FDE 岗位包（RFC 31）× MCP 安全套壳** | 无需一行 Rust 代码即可把任意 MCP Server 升级为带 `R0~R3` 事务、Saga 补偿与防篡改回执的生产能力包，附三层选型决策树与 **零代码 6 步发布蓝图** | [`examples/gene_packs/pg-dba/`](../../examples/gene_packs/pg-dba/) · [`examples/role_packs/`](../../examples/role_packs/) |
| [09](09-core-contract-and-workforce-hr-contrib-adapter.md) | **Core 契约 × `contrib/` 企业适配器：大厂绩效模板与飞书/钉钉 OKR** | 拆解 RFC 35 四大标准接缝、禁用强制 271 与红线封顶、零依赖 Python 3 轨 B FDW 净化、纯 Rust RFC 2104 HMAC 签名卡片，附本机实测延迟与 **企业 HR/IM 6 步接入蓝图** | [`contrib/workforce_hr_adapter/`](../../contrib/workforce_hr_adapter/) · [`tests/workforce_hr_adapter_integration.rs`](../../tests/workforce_hr_adapter_integration.rs) |
| [10](10-consciousness-awakening-and-negentropy.md) | **意识觉醒与自动逆熵（RFC 42）：第七涌现中枢** | 从 0 Token 起步的四档模式、F(t) 自由能点火、`awaken_driver.v1` 外置驱动 SHA-256 钉扎、伴随放电验真与 72h 反刍隔离；全部输出来自本机真实运行 | `src/body/{consciousness,consciousness_verify,awaken_driver}.rs` · `examples/awaken_drivers/` |


## 三层扩展选型速查表

| 你的场景 | 推荐扩展路径 | 开发语言 / 编译要求 | 参考实战 |
| --- | --- | --- | --- |
| 已有 MCP Server 或行业 SOP/考卷，想快速加护栏、回滚与回执 | **零编译 TOML 包**（RFC 27 基因包 / RFC 31 FDE 岗位包） | 纯 TOML / Markdown（0 编译） | [08](08-zero-compile-gene-and-role-packs-extension.md) |
| 对接 Jira、飞书、钉钉、ServiceNow、CMDB 等企业 HTTP/SDK 系统 | **轨 B 进程外 FDW 沙盒**（`stdio_jsonrpc` / `unix_socket`） | Python / Go / Node.js 任意语言 | [04](04-out-of-process-fdw-sandbox-extension.md) · [09](09-core-contract-and-workforce-hr-contrib-adapter.md) |
| 数据库存储引擎、图引擎、安全拦截 Hook、高并发索引 AM、大厂绩效模板与定制精简发行版 | **轨 A `contrib/` 标准五件套**（仅依赖 `agent-body-sdk`） | Rust（隔离编译，微内核零侵入） | [01](01-database-extension-seekdb.md) · [02](02-pg-tx-multi-tenant-isolation.md) · [03](03-graph-knowledge-network-extension.md) · [05](05-security-compliance-hook-chain-extension.md) · [06](06-index-am-and-rrf-retrieval-extension.md) · [07](07-infra-probes-observability-and-custom-distro.md) · [09](09-core-contract-and-workforce-hr-contrib-adapter.md) |

## 阅读与复现约定

- **图表规范**：全部 36 张示意图均以独立 SVG 文件存于 [`svg/`](svg/) 子目录，采用统一浅底高对比工程风配色，经 Playwright 无头 Chromium 校验零渲染错误、零黑底、零越界。
- **实证原则**：文中性能数据、版本号、二进制体积与命令输出均来自本机真实启动的数据库、测试套件与 CLI，并明确注明硬件配置与 `debug`/`release` 构建模式；凡未实测的指标绝不脑补。
- **开发规约**：新增任何扩展均遵循「微内核零侵入 + 标准五件套 + `ext_*__` 表前缀隔离 + 16 类一等公民对齐 + `make quality-gate` 全绿」，详见根目录 [`EVOLUTION_GUIDE.md`](../../EVOLUTION_GUIDE.md)。

## 社区征集方向

- 分析型 OLAP 与成本审计扩展（ClickHouse / StarRocks / Doris / DuckDB 深度实战）
- 跨机联邦与多 Agent 协同协议扩展（自定义 `BodyExtension` + `MeshEnvelope`）
- 第三方向量与搜索引擎原生接入案例（Tantivy / Qdrant / Milvus / Elasticsearch）
