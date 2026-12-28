# 27 — 现实与行动代数（Reality & Action Algebra）及零编译四槽位基因包规格说明书（RFC 27）

> **状态**：Active Implementation · **版本基线**：`v1.4.3+` · **日期**：2026-12-28（Asia/Shanghai）
> **关联规格**：[20-plugin-microkernel-architecture-spec.md](20-plugin-microkernel-architecture-spec.md) · [24-brain-body-bus-and-connectors-spec.md](24-brain-body-bus-and-connectors-spec.md) · [25-digital-employee-wave3-anti-vaporware-spec.md](25-digital-employee-wave3-anti-vaporware-spec.md) · [26-digital-employee-wave4-enterprise-workflow-spec.md](26-digital-employee-wave4-enterprise-workflow-spec.md) · [adr-contrib-distributions-freeze.md](adr-contrib-distributions-freeze.md)

---

## 一、第一性原理：从数据库内核法则到数字员工“现实与行动代数”

### 1.1 PostgreSQL 与 DuckDB 病毒式传播的真正底牌

PostgreSQL 与 DuckDB 之所以能跨越数十年技术周期在企业生根并形成自发裂变，并非仅仅因为“开放了插件接口”，而是因为它们在各自赛道提供了任何应用层代码都无法自行拼凑的**底层确定性不变量**：

1. **PostgreSQL 的底牌 —— 事务一致性收敛脊椎（Transactional Convergence Spine）**：
   `PostGIS`、`pgvector`、外部数据包装器（FDW）与全文索引之所以愿意生长在 PostgreSQL 之上，是因为它们一旦挂载进内核，就自动继承了同一套 **MVCC 快照隔离 + WAL 崩溃恢复 + ACID 原子提交**。开发者无需自己重写事务管理器，就能让向量、空间对象与业务账本在同一笔事务中原子共进退。
2. **DuckDB 的底牌 —— 零搬运原地联邦计算（In-Situ Zero-Copy Federation）**：
   DuckDB 不强迫企业先做半年数据迁移，而是作为进程内单文件引擎直接 `ATTACH` 散落在 Parquet、CSV、S3、SQLite 与 PostgreSQL 中的异构现实，先在客户现场跑起第一条跨源 `JOIN`，再用极低试错摩擦实现组织内自底向上的病毒式渗透。

### 1.2 AI 数字员工赛道的核心缺失：未提交行动鸿沟（The Uncommitted Action Gap）

今天企业引入 AI Agent 数字员工（DBA、SRE、研发、SecOps、FinOps）时，面临的根本障碍不再是“大模型不够聪明”或“缺少调 API 的 MCP 工具”，而是**概率大脑与不可逆企业现实之间的确定性断层**：

- **Skill（Markdown 提示词）是软约束**：上下文一长就会注意力衰减，无法在生产变更前提供数学级拦截与可验证回执；
- **MCP 是无状态 RPC 管道**：每个 MCP Server 都是一座盲人摸象的孤岛——数据库 MCP 看不到宿主机连接池配置与上游微服务依赖，K8s MCP 不知道某次变更刚被标记为会话污点（`session_taint`）；
- **物理与业务现实没有天然 `ROLLBACK`**：删错一张核心表、发出一笔重复退款、在高峰期跑出一条无 `CONCURRENTLY` 的大表建索引语句，无法靠提示词“撤回”。

因此，`agent-body` 在数字员工赛道的终极内核价值，不是做“又一个 Agent 编排框架”或“工具大杂烩”，而是成为**企业现实与数字员工大脑之间的确定性运行时内核（Deterministic Reality & Action Algebra Kernel）**，提供三大不可替代原语：

1. **跨孤岛因果世界图谱（World Graph Causal JOIN）**：原地连接既有第三方 MCP、宿主机进程/端口/配置与代码图谱，把散装工具输出实时投影为可做多跳爆炸半径推演（Blast-Radius JOIN）的统一因果图谱；
2. **四级现实事务代数（4-Tier Reality Agent-ACID：`R0` ~ `R3`）**：把所有作用于企业现实的数字员工动作纳入“快照只读 → 影子预演 → 前置快照与 Saga 补偿 → 载荷绑定不可逆审批”四级确定性状态机；
3. **跨大脑主权连续性与反纸上谈兵达尔文进化（Sovereign Continuity & Darwinian Gene Packs）**：业务专家无需写 Rust 重新编译内核，只需用零编译声明式**基因包（`gene_pack.toml`）**挂载领域拓扑、事务护栏、逆向补偿与验真回执；所有基因包强制接受零额外 LLM Token 的 6 态记分卡裁决（`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`），把真正挡住事故的 `Proven` 基因结晶（`crystallize`）为跨团队复用的数字员工资产。

```mermaid
flowchart LR
    B["瞬态概率大脑<br/>(Claude / Codex / Gemini / Cursor)"] --> GW["Agent Body 脑体网关 & 现实事务内核<br/>(McpGateway + RealityTransactionEngine)"]
    GP["零编译四槽位基因包<br/>(gene_pack.toml · SHA-256 钉扎)"] --> GW
    GW -->|"R0 快照 / R1 影子预演<br/>R2 Saga 补偿 / R3 绑定审批"| UP["既有第三方与企业内部 MCP<br/>(DB / K8s / Git / Cloud / Ticketing)"]
    UP -->|"Slot 1: GatewayGraphProjector<br/>(SecretRedactor 脱敏)"| WG["统一因果世界图谱<br/>(fact_nodes + fact_edges)"]
    GW -->|"Slot 4: OutcomeVerifier"| WR["防篡改工单回执链<br/>(WorkOrderReceipt SHA-256)"]
    GW -->|"0 Token 遥测流"| SC["达尔文 6 态记分卡<br/>(Proven -> Crystallize 裂变导出)"]
```

---

## 二、硬冻结红线与零膨胀架构不变量（H-1 ~ H-10）

为确保微内核极简与现网 `v1.4.3` 工程资产零退化，RFC 27 的全部实现严格受以下 10 条硬不变量约束：

| 编号 | 架构红线 | 约束值与校验门禁 |
|---|---|---|
| **H-1** | 顶层模块零膨胀 | `src/lib.rs` 维持 **27 个**顶层 `pub mod`（`+0`），新能力内聚于 `src/ecosystem/`、`src/api/` 与 `src/feedback/` 子模块（`make evolution-check`）。 |
| **H-2** | 存储表结构零膨胀 | SQLite 维持 **33 张表**（`+0`）：外部现实投影复用 `fact_nodes` / `fact_edges`（严格遵守合法 `CHECK` 枚举），Saga 补偿计划与基因包遥测复用 `kernel_event_log`（`make evolution-check`）。 |
| **H-3** | 核心 SPI 零膨胀 | `StorageProvider` 核心方法维持 **66 个**（`+0`），窄能力 Trait 数维持不变（`make evolution-check`）。 |
| **H-4** | 原生 MCP 与 `core` 档位冻结 | 原生顶层 MCP 工具维持 **43 个**（`+0`）；`core` 档位严格锁定 **10 工具 / 7 `body_state` action / Schema < 4 KiB**。 |
| **H-5** | 顶层 CLI 命令组冻结 | `Commands` 顶层枚举维持 **34 组**（`+0`），基因包校验、记分卡与结晶导出挂载于既有 `agent-body skill` 子命令组。 |
| **H-6** | 冻结扩展与发行版边界 | 严格遵守 [adr-contrib-distributions-freeze.md](adr-contrib-distributions-freeze.md)，不触碰已冻结的 9 套 `contrib/` 与 3 套 `distributions/`（`make arch-check`）。 |
| **H-7** | 生产代码零 Panic 与卫生门禁 | 非测试代码 `0` `.unwrap()` / `.expect()`（`make lint-panic`）、`0` 新增静默 `let _ =`、单文件生产代码 `<= 1,000L`、`0` `CARGO_MANIFEST_DIR`、原生命名门禁 `0` 违规（`make lint-hygiene`）。 |
| **H-8** | 全链路脱敏与防注入 | 所有经 `GatewayGraphProjector` 写入图谱的字段、Saga 上下文与审计摘要强制经由 `SecretRedactor` 擦除敏感凭据，严禁明文密钥落盘。 |
| **H-9** | 内置记分卡零回退 + 动态扩展 | 内置 `FEATURE_CATALOG` 保持 **18 项**核心契约与 `CC-9` 门禁 100% 全绿；基因包评估通过 `GenePackScorecardEngine` 复用同一 6 态裁决代数动态计算。 |
| **H-10** | 默认路径零开销向后兼容 | 未挂载基因包时，`McpGatewayServer` 保持原有供应链准入、PDP/IFC、幂等守卫与蒸馏路径 100% 行为等价。 |

---

## 三、四级现实事务代数（4-Tier Reality Agent-ACID：`R0` ~ `R3`）

`RealityTransactionEngine` 将每一次工具调用视为对外部现实世界的一次状态跃迁请求 $T: S \rightarrow S'$，按不可逆程度与爆炸半径划分为四个正交事务等级：

| 等级 | 枚举标识 | 现实世界物理语义 | 内核强制不变量（Fail-Closed） |
|---|---|---|---|
| **R0** | `r0_snapshot` | **只读观测与快照采集**（如 `SELECT`、拓扑枚举、`kubectl get`、日志查询） | 允许乐观直通；输出载荷可触发 Slot 1 `sense_projectors` 实时刷新 `World Graph`。 |
| **R1** | `r1_shadow_dry_run` | **可预演的低风险受控写动作**（需先看执行计划/Diff 再落锤） | 调用写动作前，除非本次调用自身显式处于 `dry_run=true` 或匹配预演豁免模式，否则当前会话必须已登记同目标有效 `R1` 预演证据（如先执行过 `EXPLAIN` / `plan`），否则拒绝并返回确定性预演处方。 |
| **R2** | `r2_saga_compensate` | **具备确定性逆操作的业务写变更**（如参数调整、可回滚发布、带主键条件单行变更） | 命中规则若要求 `require_saga`，必须绑定合法 Slot 3 `CompensatorContract` 且提取出全部必填逆向参数（如目标对象标识、回滚前值或备份句柄），在执行前将补偿契约写入 `kernel_event_log(stream="reality_saga")` 后方可放行。 |
| **R3** | `r3_bound_irreversible` | **高爆炸半径或物理不可逆动作**（如 `DROP/TRUNCATE`、无 `WHERE` 全表 `UPDATE/DELETE`、生产高峰锁表 DDL） | ① 若规则为 `deny`（绝对红线，如无条件全表删除），无条件硬阻断并注入安全改写处方；② 若规则为 `require_bound_approval`，先检查 `session_taint`（污点会话直接熔断拒绝），再强制校验并原子消费绑定了当前 `canonical_payload_sha256` 的一次性带外 `approval_token`，同时联动 `idempotency_guard` 防重复提交。 |

---

## 四、零编译四槽位领域基因包契约（`gene_pack.toml`）

基因包以纯声明式 TOML 文件交付，无需 Rust 编译环境即可被单二进制 `agent-body` 加载、做 SHA-256 完整性度量并挂载至网关或本地评估器。

### 4.1 顶层结构与四槽位 Schema

```toml
schema_version = "agent-body.gene-pack.v1"

[pack]
id = "pg-dba"
name = "PostgreSQL Production DBA Digital Employee Gene Pack"
version = "1.0.0"
domain = "database.postgresql"
author = "agent-body"
description = "零编译 PostgreSQL 生产变更现实投影、R0-R3 事务护栏、Saga 回滚契约与回执验真基因包"
upstreams = ["postgres"]

[scorecard]
primary_kpi = "guarded_hazard_prevention_and_verified_commit_rate"
counter_metric = "override_or_post_verify_failure_rate"
baseline = 0.70
min_sample_size = 5
primary_threshold = 0.80
max_counter_metric = 0.15

# Slot 1: Reality FDW — 将上游 MCP JSON 输出零代码投影入 World Graph (fact_nodes + fact_edges)
[[sense_projectors]]
id = "project_table_topology"
upstream = "postgres"
tool = "inspect_schema"
items_path = "tables"
node_type = "service"               # 严格对齐 schema.sql fact_nodes CHECK 枚举
domain_kind = "db_table"            # 细分领域语义写入 properties.domain_kind 与规范 ID
id_field = "table_name"
label_field = "table_name"
property_fields = ["schema", "estimated_rows", "has_primary_key"]
edge_relation = "depends_on"        # 严格对齐 schema.sql fact_edges CHECK 枚举
edge_target_field = "referenced_service"
edge_target_node_type = "service"
evidence_tier = "L1_EXPLICIT"

# Slot 2: Domain Transaction Guard — 识别危险模式并执行 R0-R3 现实事务裁决
[[domain_guards]]
id = "deny_unfiltered_delete_or_update"
upstream = "postgres"
tools = ["execute_sql", "apply_migration"]
arg_field = "sql"
pattern = "(?is)^\\s*(?:DELETE\\s+FROM|UPDATE)\\s+[A-Za-z0-9_.\"']+\\s*(?:SET\\s+[^;]+?)?;?\\s*$"
negative_pattern = "(?is)\\bWHERE\\b"
tier = "r3_bound_irreversible"
verdict = "deny"
reason = "检测到无 WHERE 过滤条件的全表 UPDATE/DELETE 高危语句"
prescription = "请显式补充主键或精确 WHERE 过滤条件，并先执行 SELECT COUNT(*) / EXPLAIN 核验影响行数。"

# Slot 3: Deterministic Saga Compensator — 为 R2 可逆变更预置确定性回滚契约
[[compensators]]
id = "index_create_concurrently_rollback"
inverse_tool = "execute_sql"
required_arg_fields = ["index_name"]
inverse_template = "DROP INDEX CONCURRENTLY IF EXISTS {{index_name}};"
max_window_secs = 3600

# Slot 4: Outcome Verifier — 后置不变量验真并联动 WorkOrderReceipt
[[outcome_verifiers]]
id = "sql_exec_no_fatal_error"
upstream = "postgres"
tools = ["execute_sql", "apply_migration"]
forbidden_substrings = ["ERROR:", "FATAL:", "deadlock detected"]
required_substrings = []
emit_work_receipt = true
```

### 4.2 World Graph 枚举对齐与规范实体命名

为严格满足 **H-2（零新增表、零改 `schema.sql` `CHECK` 约束）**：
- `sense_projectors.node_type` 校验器仅接受 `fact_nodes` 现网合法类型：`project`、`tool`、`port`、`service`、`cron`、`file`、`authoritative_site`、`section`、`domain_term`、`knowhow`；
- `sense_projectors.edge_relation` 校验器仅接受 `fact_edges` 现网合法关系：`depends_on`、`listens_on`、`scheduled_by`、`reads`、`writes`、`part_of`、`calls`、`contains`、`uses_tool`、`runs_as`、`documented_by`、`semantically_related`、`mentions`、`co_occurs_with`、`causes`、`mitigates`、`contrasts_with`、`applies_when`、`supersedes`；
- 投影生成的节点 ID 统一采用确定性命名空间 `fdw:<pack_id>:<domain_kind>:<sanitized_key>`，并将 `pack_id`、`upstream`、`tool`、`domain_kind` 与脱敏后的提取属性序列化进 `properties` JSON，从而直接无缝接入既有 `body_fact_query` 与 `body_links_impact` 多跳爆炸半径引擎。

---

## 五、三把手术刀工程架构与达尔文结晶飞轮

### 5.1 模块边界与职责切分（全量 `< 700L` / 文件）

1. **`src/ecosystem/gene_pack.rs`（基因包契约解析、校验与结晶导出）**：
   - 定义 `GenePackManifest`、`ReversibilityTier`、`GuardVerdictKind`、四大槽位结构体及 `[scorecard]` 契约；
   - 实现 `GenePackManifest::from_toml_str` / `from_path`（含正则预编译校验、SQLite `node_type`/`relation` 白名单校验、引用 `compensator_id` 完整性校验及规范化 SHA-256 指纹计算）；
   - 实现 `crystallize_gene_pack`：将已验证通过的领域护栏与投影规则确定性序列化为带来源溯源元数据的标准 `gene_pack.toml`。
2. **`src/ecosystem/gene_pack_tx.rs`（四级现实事务状态机与 Saga/回执联动）**：
   - 实现 `RealityTransactionEngine`：维护会话级 `R1` 预演证据账本（如 `EXPLAIN` / `dry_run` 通过记录），对每次上游或工具调用执行 `Pre-Flight` 四级裁决（`Allow` / `Deny` 处方 / `R1` 缺预演阻断 / `R2` Saga 补偿计划持久化至 `kernel_event_log` / `R3` `session_taint` 熔断 + `consume_approval_token_bound` 密码学载荷审批消费）；
   - 执行 `Post-Flight` `OutcomeVerifier` 断言校验，按需生成防篡改 `WorkOrderReceipt` 并向 `hook_telemetry` 发射零 Token 遥测事件（`kind = "gene_pack.<pack_id>"`）。
3. **`src/ecosystem/graph_projector.rs`（Gateway-to-Graph 零代码现实投影器）**：
   - 解析上游 MCP 工具结果（兼容 MCP `content[].text` 内嵌 JSON 与结构化 `structuredContent` / 直接 JSON 对象），按 `[[sense_projectors]]` 提取实体与关联边；
   - 强制调用 `SecretRedactor` 清洗所有字符串属性，以 `FactNodeRecord` / `FactEdgeRecord` 幂等 Upsert 至 `Storage`，让任意第三方 MCP 瞬间成为 `World Graph` 的 `Reality FDW`。
4. **`src/feedback/gene_pack_scorecard.rs`（零 Token 基因包达尔文 6 态记分卡）**：
   - 聚合 `kernel_event_log` 中 `hook.telemetry.gene_pack.<pack_id>` 真实运行样本：
     - 有效样本分母（排除 `dry_run_stage` 仅预演底噪）：高危拦截（`guard_blocked`）、审批受控放行且后置验真通过（`verified_commit`）、后置验真失败（`verify_failed`）及人工绕过/误伤（`override_bypass`）；
     - `primary_value = (guard_blocked + verified_commit) / sample_size`；
     - `counter_value = (verify_failed + override_bypass) / sample_size`；
   - 直接复用 `decide_feature_verdict_with_overhead` 输出 `Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented` 裁决及晋升/淘汰建议。
5. **网关与 CLI 对等挂载（零顶层膨胀）**：
   - `McpGatewayServer::with_gene_packs` 及 `GatewayConfig.gene_pack_paths`（默认空数组 `[]`，同步登记 `config.example.toml` 以满足 `CC-2`）：在 `handle_upstream_call` 的 `Pre` 门禁与 `Post` 阶段无缝串联 `RealityTransactionEngine` 与 `GatewayGraphProjector`；
   - 在既有 `agent-body skill` 子命令下扩展 `gene-validate`、`gene-scorecard` 与 `gene-crystallize`（顶层 `Commands` 仍严格保持 34 组）。

---

## 六、标杆实证：`pg-dba` 基因包与验收标准（AC-1 ~ AC-6）

首款官方零编译标杆基因包落位于 `examples/gene_packs/pg-dba/gene_pack.toml`，面向企业最痛的 PostgreSQL 生产数据库数字员工运维场景，执行以下 6 项确定性可复现验收标准：

- **AC-1（零编译契约校验与 SHA-256 钉扎）**：`GenePackManifest::from_path("examples/gene_packs/pg-dba/gene_pack.toml")` 零编译加载成功，所有 `node_type`、`edge_relation`、正则表达式与 `compensator_id` 引用校验 100% 通过，产出确定性 64 位 SHA-256 摘要；非法 `node_type` 或断裂 `compensator_id` 必须 Fail-Closed 报错。
- **AC-2（Gateway-to-Graph 跨孤岛投影与爆炸半径 JOIN）**：通过挂载了 `pg-dba` 基因包的 `McpGatewayServer` 调用上游 `postgres__inspect_schema`，返回的JSON 拓扑（表、上游业务微服务依赖及模拟混入的连接串密钥）自动经 `SecretRedactor` 脱敏后写入 `fact_nodes` 与 `fact_edges`，且图谱查询可直接检索出跨服务依赖链路，落盘属性中 0 明文密钥残留。
- **AC-3（R3 绝对红线阻断与带外载荷绑定审批 + 污点熔断）**：
  - 无 `WHERE` 条件的 `DELETE FROM orders;` / `UPDATE accounts SET balance = 0;` 以及非并发建索引 `CREATE INDEX idx_orders_user ON orders(user_id);` 被 `pg-dba` 确定性拦截并返回可执行修正处方（如改用 `CREATE INDEX CONCURRENTLY`）；
  - `DROP TABLE` / `TRUNCATE` 触发 `R3` `require_bound_approval`：无令牌拒绝、载荷篡改后令牌失配拒绝（`APPROVAL_PAYLOAD_MISMATCH`）、会话处于 `session_taint` 污染态时即便持令牌也熔断拒绝；仅在会话洁净且携带精确绑定当前 SQL `payload_sha256` 的一次性 `approval_token` 时原子消费放行。
- **AC-4（R1 影子预演门禁与 R2 Saga 逆向补偿持久化）**：
  - 受 `R1` 保护的数据变更语句在未执行同会话 `EXPLAIN` 预演前被阻断提示先跑 `EXPLAIN`；执行 `EXPLAIN` 登记预演证据后再次提交同目标语句顺畅放行；
  - 受 `R2` 保护的 `CREATE INDEX CONCURRENTLY` 放行前，自动在 `kernel_event_log(stream="reality_saga")` 生成包含 `DROP INDEX CONCURRENTLY IF EXISTS ...` 的确定性逆向补偿记录。
- **AC-5（Slot 4 后置验真与防篡改 `WorkOrderReceipt` 回执）**：上游执行成功且通过 `OutcomeVerifier` 后自动生成 SHA-256 链式防篡改 `WorkOrderReceipt`（`verify_work_receipt` 为 `valid=true`）；若上游返回包含 `ERROR:` / `deadlock detected`，`OutcomeVerifier` 判定验真失败并记录负向遥测。
- **AC-6（零 Token 达尔文记分卡裁决与 `crystallize` 结晶闭环）**：
  - 高拦截/高验真通过样本集下 `GenePackScorecardEngine` 裁决 `pg-dba` 为 `Proven`，并可通过 `crystallize_gene_pack` 导出可复现的结晶 `gene_pack.toml`（二次解析校验 100% 等价）；
  - 高验真失败或高频误伤样本集下诚实裁决为 `Harmful`（样本不足时为 `InsufficientData`，零埋点时为 `Uninstrumented`），且全仓 `make quality-gate` 与 `cargo test --locked --workspace` 100% 全绿。
