# `ext-mem-pg-tx` 多租户隔离实战：堵住接缝漏水，再用 PostgreSQL 18 `FORCE RLS` 焊死底线

> **实测日期**：2026-12-29（北京时间）  
> **实测版本**：`agent-body v1.5.1` · PostgreSQL `18.6`（`ext-mem-pg-tx` 标准五件套）  
> **对应代码**：[`contrib/mem_pg_tx/`](../../contrib/mem_pg_tx/) · [`src/memory/adapters/pg_tx.rs`](../../src/memory/adapters/pg_tx.rs) · [`tests/pg_tx_memory_integration.rs`](../../tests/pg_tx_memory_integration.rs) · [CI `pg-integration`](../../.github/workflows/ci.yml)

---

做多租户 AI Agent 记忆系统，很多团队拍胸脯说“我们早隔离了，每条 SQL 都加了 `WHERE tenant_scope = $1`”。

这话听着踏实，一上生产照样出大事。

原因很简单——**绝大多数跨租户泄露，根本不是主库查询忘了写 `WHERE`，而是死在架构的“接缝”上**：

- 数据库层隔离得滴水不漏，结果本地 SQLite 镜像只按 `fact_key` 算主键，异租户写进来直接把宿主租户的镜像覆盖甚至误归档；
- 为了追求高可用开了 `fallback_to_sqlite = true`，PostgreSQL 一闪断，带着 `--tenant-scope tenant_beta` 的请求静默回退去查单机 SQLite，当场把 `tenant_alpha` 的机密吐给了 `tenant_beta`；
- HTTP / REST 扩展接口没挡住调用方自带的 `pg_url` 和 `tenant_scope`，一次参数注入直接跨库 SSRF 或越权查库；
- 多个租户同时写同一热点键 `deploy:pay_db`，要么跨租户互锁拖垮吞吐，要么时间窗截断交错制造出“双活跃脏数据”；
- 更狠的是，万一哪天有人连上数据库跑了条漏写 `WHERE` 的 Ad-hoc SQL，或者某个新同事写了个统计查询没带租户过滤，应用层代码再干净也拦不住。

从第一性原理看，多租户隔离是一道**“木桶问题”**——安全性由最薄弱的那条接缝决定。今天我们就拿 Agent Body 的 [`contrib/mem_pg_tx/`](../../contrib/mem_pg_tx/) 为实战样本，从外到内把**六层纵深防线**、**两个真实踩过的隐蔽接缝**、**PostgreSQL 18.6 真库并发压测**，以及**数据库原生 `FORCE ROW LEVEL SECURITY` 终局保险丝**一次讲透。

---

## 一、先立全景：六层纵深防御，每层只防上一层可能穿透的缝

在 Agent Body 里，`ext-mem-pg-tx` 是一个独立挂载的标准五件套扩展，严格遵循微内核（`kernel/`）零业务污染和 `ext_mem_pg_tx__*` 物理表前缀隔离。它的多租户防线从入口到引擎底盘分成六层：

![Agent Body × ext-mem-pg-tx 六层纵深多租户隔离全景](svg/pg-tx-multi-tenant-6layer-defense.svg)

这六层各有各的边界，缺任何一层都会留下短板：

1. **L1 · 协议入口防注入与 SSRF（`P0-20`）**：在 [`contrib/mem_pg_tx/src/lib.rs`](../../contrib/mem_pg_tx/src/lib.rs) 的 `MemPgTxStatusProc` 和 `MemPgTxQueryProc` 里，严禁调用方通过请求参数覆盖宿主机配置的 `pg_url`；如果调用方显式传入 `tenant_scope` 且与宿主配置的 `configured_scope` 不一致，直接拒绝并返回非 `200` 状态码。
2. **L2 · CLI / MCP 显式租户 Fail-Closed**：在 [`src/cli_handlers/memory_core.rs`](../../src/cli_handlers/memory_core.rs) 和 [`src/api/mcp_tools/memory_gov_handlers.rs`](../../src/api/mcp_tools/memory_gov_handlers.rs) 中，只要请求显式携带了 `tenant_scope`，系统就绝不允许在后端不可达或发生 `fallback_active` 时静默退回单库 SQLite。
3. **L3 · 宿主 SQLite 本地镜像围栏**：在 [`src/memory/adapters/pg_tx.rs`](../../src/memory/adapters/pg_tx.rs) 中，写入本地 SQLite 镜像与执行墓碑归档前，必须校验 `effective_scope == self.config.tenant_scope`，彻底切断异租户污染宿主镜像的路径。
4. **L4 · PG 事务级锁定与唯一约束**：在 [`contrib/mem_pg_tx/src/engine.rs`](../../contrib/mem_pg_tx/src/engine.rs) 中，用 `pg_advisory_xact_lock(hashtextextended($1 || '|' || $2 || '|' || $3, 0))` 按 `(body_id, tenant_scope, fact_key)` 三元组做亚毫秒级提交期微序列化，配合免 `btree_gist` 的 Partial Unique Index 兜底活跃唯一性。
5. **L5 · 双时态四表全链路隔离**：[`contrib/mem_pg_tx/src/schema.rs`](../../contrib/mem_pg_tx/src/schema.rs) 中的核心四表（`events` / `segments` / `compaction_jobs` / `fast_weight_snapshots`）以及睡眠整理（[`sleep_compactor.rs`](../../contrib/mem_pg_tx/src/sleep_compactor.rs)）和墓碑擦除（`tombstone_fact`）全链路绑定 `tenant_scope`，读路径统一走 `RepeatableRead` 一致性快照。
6. **L6 · 数据库引擎物理保险丝（生产推荐叠加）**：对于多团队共享同一个 PostgreSQL 实例的强隔离场景，用非超管角色（`NOSUPERUSER NOBYPASSRLS`）配合 PG 原生 `FORCE ROW LEVEL SECURITY` + 事务级 `SET LOCAL app.tenant_scope`，哪怕业务 SQL 彻底漏写 `WHERE`，库底也只会吐出 **0 行**。

> **状态说明**：L1–L5 已随 `agent-body v1.5.1` 默认生效并纳入 CI 真实 PostgreSQL 18 回归；L6 是面向多团队共享实例的 DBA 加固配方（下文第五节附完整 SQL 与真库实证）。

---

## 二、解剖生产最容易踩爆的两个隐蔽接缝

写教程最怕只讲“正确做法”。真正值钱的，是把曾经差点咬到人的坑摊开在桌面上看：

![生产最隐蔽的两个「接缝串租户」事故对比](svg/pg-tx-mirror-and-failclosed-pitfalls.svg)

### 接缝 A：本地 SQLite 镜像的覆写与误归档

`PgTxMemoryAdapter` 为了离线可读和加速本地检索，允许配置 `mirror_writes_to_sqlite = true`，把写穿到 PG 的记忆同步一份到本地 SQLite。早期的镜像键 `pgtx_mirror_memory_id(fact_key)` 只依赖 `fact_key`，不含 `tenant_scope`。

于是只要同一个适配器实例服务了异租户请求（例如宿主配置 `tenant_alpha`，但某次调用传入 `tenant_scope = "tenant_beta"` 且使用相同的 `fact_key = "shared:mirror_key"`）：

- PostgreSQL 里确实老老实实分成了两条互不干扰的记录；
- 可本地 SQLite 镜像里，`tenant_beta` 的内容直接把 `tenant_alpha` 覆写了；
- 更要命的是，当 `tenant_beta` 调用 `tombstone_fact` 撤回自己的记忆时，还会顺手把宿主 `tenant_alpha` 在 SQLite 里的镜像标记成 `archived`！

现在的防线非常干脆——在 [`src/memory/adapters/pg_tx.rs`](../../src/memory/adapters/pg_tx.rs) 的写入镜像和墓碑归档两处同时加一道硬围栏：

```rust
let effective_scope = if sanitized.tenant_scope.trim().is_empty() {
    self.config.tenant_scope.as_str()
} else {
    sanitized.tenant_scope.trim()
};

if self.config.mirror_writes_to_sqlite && effective_scope == self.config.tenant_scope {
    // 只有真正属于宿主 tenant_scope 的事件，才允许写入或归档本地 SQLite 镜像
    ...
}
```

### 接缝 B：`fallback_to_sqlite = true` 引发的 Fail-Open 灾难

“数据库抖动时自动降级到本地 SQLite”听上去是个好设计，但它有一个**隐蔽的前提假设**：当前处于单租户本地模式。

一旦系统进入多租户模式、调用方显式指定了 `--tenant-scope tenant_beta`，此时如果 PG 断了却允许 `fallback_to_sqlite = true` 悄悄回退去查单库 SQLite，查出来的全都是宿主 `tenant_alpha` 的本地记录。**用安全底线去换可用性，在多租户架构里是彻头彻尾的本末倒置。**

因此在 CLI（[`src/cli_handlers/memory_core.rs`](../../src/cli_handlers/memory_core.rs)）和 MCP（[`src/api/mcp_tools/memory_gov_handlers.rs`](../../src/api/mcp_tools/memory_gov_handlers.rs)）两处入口，现在都立下了 **Fail-Closed 铁律**：

- 不带 `tenant_scope` 的单机/宿主默认请求：PG 不可达时继续透明降级 SQLite（退出码 `0`），保住开发体验；
- 显式传入 `tenant_scope` 的多租户请求：如果当前未启用事务后端、连接失败、或 `snap.fallback_active == true`，**直接阻断并返回非零退出码 `1`**，宁可报错停摆，绝不静默串号。

---

## 三、高并发写穿：同 `fact_key` 跨租户并行，同租户零重叠

很多开发者担心：“加了锁之后，多租户并发写同一热点配置键（比如 `deploy:pay_db`）会不会互相卡死？”

看一眼 [`contrib/mem_pg_tx/src/engine.rs`](../../contrib/mem_pg_tx/src/engine.rs) 的事务设计就明白了：

![同 fact_key 跨租户并发写穿与双时态零重叠机制](svg/pg-tx-concurrent-isolation-flow.svg)

关键在三个细节：

1. **三元组哈希咨询锁（绝不跨租户互锁）**：
   ```sql
   SELECT pg_advisory_xact_lock(hashtextextended($1 || '|' || $2 || '|' || $3, 0));
   -- 参数依次为: body_id, tenant_scope, fact_key
   ```
   锁只在**提交期持亚毫秒级**（绝不跨 LLM 推理持长锁）。`tenant_alpha` 和 `tenant_beta` 即使同时狂写完全相同的 `fact_key`，也会落进不同的锁槽，100% 并行推进。
2. **Partial Unique Index 免扩展兜底**：
   ```sql
   CREATE UNIQUE INDEX IF NOT EXISTS idx_ext_mem_pg_tx_active_fact_unique
       ON ext_mem_pg_tx__events (body_id, tenant_scope, fact_key)
       WHERE upper_inf(valid_range) AND embedding_status <> 'tombstoned';
   ```
   不需要超级用户权限安装 `btree_gist`，纯原生 PostgreSQL 索引就能从物理上保证：**同一租户、同一逻辑键在当前有效窗内永远最多只有 1 条活跃记录**。
3. **写穿截断旧窗 + 检索段原子失效**：新版本写入的同一事务内，旧事件的 `valid_range` 被精准截断为 `[lower, GREATEST(clock_timestamp(), lower + 1us))`，同时 `ext_mem_pg_tx__segments` 的旧检索段置 `is_deleted = TRUE`（GIN 部分索引 `WHERE NOT is_deleted` 直接剔除）。墓碑擦除（`tombstone_fact`）同样按 `(body_id, tenant_scope, fact_key)` 精确限定，擦空 `tenant_alpha` 时 `tenant_beta` / `gamma` / `delta` 纹丝不动。

---

## 四、PostgreSQL 18.6 真库实证与一键复现

所有数据和结论全部来自本机真实启动的 **PostgreSQL 18.6** 实例（硬件：**8 vCPU / 15 GiB RAM / Linux 6.12.107+deb13-amd64**，连接池 `pool_size = 8`，`vector_backend = none`），绝无纸上谈兵。

![PostgreSQL 18.6 多租户并发与隔离实测基准](svg/pg-tx-mt-empirical-benchmark.svg)

### 1. 一键复现全量 PG 18.6 多租户回归

仓库已经把真库多租户回归固化为 `make test-pg`（同时也挂载在 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) 的 `pg-integration` 流水线中，每次 PR 都在真实 PG 容器里强制执行）：

```bash
make test-pg
```

本次实测输出摘要（全绿，且测试库通过 `Drop` 自动清理零残留）：

- `contrib/mem_pg_tx/tests/regress.rs`：**7 passed / 0 failed**（`0.97s`）
  - 含 `test_p0_20_proc_rejects_caller_pg_url_and_cross_tenant_scope`（HTTP Proc 防 SSRF 与越权）
  - 含 `pg_tx_live_multi_tenant_engine_isolation`（双租户同键独立演进、CAS 冲突、时间旅行、墓碑隔离、8 线程并发写零重叠）
  - 含 `pg_tx_live_extension_http_proc_multi_tenant_isolation`（真实微内核 HTTP Proc 端到端跨租户隔离）
- `tests/pg_tx_memory_integration.rs`：**5 passed / 0 failed**（`7.38s`）
  - 含 `pg_tx_live_multi_tenant_adapter_cli_mcp_and_mirror_isolation`（适配器 SQLite 镜像围栏 + CLI + MCP stdio 全链路隔离与 Fail-Closed）
  - 含 `pg_tx_live_pg18_16thread_mvcc_stress_and_p99`：**`16 线程 × 5 并发写 (80 tx) = 1238.0 ms`，OCC 自动重试 `0` 次，丢失更新 `0`，`valid_range` 重叠 `0`，200 事实检索 `P50 = 6.90 ms / P99 = 9.46 ms`**

### 2. 四租户 8 线程同热点键并发基准原始数据

在独立临时库 `ab_bp02_bench` 上，直接调用 `ext_mem_pg_tx::PgTxEngine` 实测（测完已自动 `DROP DATABASE` + `DROP ROLE` 清理）：

| 实测项 | 样本量 | Min | P50 | P95 | P99 | Avg | 核心校验结果 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 首次建表与索引/视图初始化 | 1 | — | — | — | — | `26.87 ms` | 4 表 + 索引 + 4 逻辑视图 |
| 单租户顺序写穿追加 | 50 | `5.23 ms` | `15.43 ms` | `16.44 ms` | `19.16 ms` | `13.94 ms` | `tenant_alpha` 写入 50 个独立键 |
| 4 租户 × 8 线程同键并发写 | 200 | `11.68 ms` | `15.30 ms` | `32.70 ms` | `42.36 ms` | `18.66 ms` | 总耗时 **`487.68 ms`**（**`410.11 ops/s`**），OCC 重试 **`0`**，重叠 **`0`**，各租户 `total=50, active=1` |
| 多租户活跃检索 | 50 | `1.62 ms` | `2.01 ms` | `2.94 ms` | `3.81 ms` | `2.14 ms` | 跨租户泄露 **`0`** |
| 双时态快照回放（`as_of_epoch`） | 50 | `2.16 ms` | `2.39 ms` | `2.65 ms` | `2.92 ms` | `2.41 ms` | 精确还原历史版本，泄露 **`0`** |
| 含历史版本检索（`include_history`） | 50 | `2.88 ms` | `3.17 ms` | `5.27 ms` | `5.39 ms` | `3.38 ms` | 严格返回本租户 50 条，泄露 **`0`** |
| 过时 CAS 冲突拦截 | 1 | — | — | — | — | `1.33 ms` | 精准返回 `MVCC_EPOCH_CONFLICT` |
| 单租户墓碑擦除（`tombstone_fact`） | 1 | — | — | — | — | `7.94 ms` | 擦除 `alpha` 50 行，**`alpha_zombie=0`**，其余 3 租户均 **`alive=1`** |

同一轮实测还验证了不可达 PG（`127.0.0.1:19991`，`fallback_to_sqlite = true`）下的 CLI 行为差异：

- **不带 `--tenant-scope`**：`exit code = 0`（`36.27 ms`），透明回退本地 SQLite；
- **显式带 `--tenant-scope tenant_beta`**：**`exit code = 1`**（`34.29 ms`），日志明确阻断：
  `Error: tenant_scope 多租户隔离要求连通 PostgreSQL/SeekDB 事务记忆后端 (memory.provider="pg_tx"|"seekdb")，当前检测到后端回退，拒绝静默降级至 SQLite`

**客观边界说明**：上述基准为本机单实例热样本（`N=50~200`）的功能与并发正确性实测，不包含跨机房网络 RTT 与百万级历史表的磁盘 I/O；如果你的业务历史表超过千万行，建议按 `tenant_scope` 与时间做分区归档，并单独复测 `GIN` 检索段延迟。

---

## 五、终局防线：用 PostgreSQL 18 原生 `FORCE RLS` 焊死最后一道门

应用层的五道防线已经很扎实了，但如果从**数据库专家**的视角看，只要业务代码和 DBA 共享同一个高权限账号、或者未来某个新功能手滑写了一条漏加 `WHERE tenant_scope = $1` 的查询，依然存在理论上的单点失守风险。

怎么选？一张表划清边界：

| 场景规模与合规等级 | 推荐隔离方案 | 核心防什么 | 代价与注意点 |
| --- | --- | --- | --- |
| **个人 / 单团队 / 轻多项目** | 默认 L1–L5 应用层六层中的前五层 | 接缝污染、降级越权、并发脏写 | 零额外运维，开箱即用 |
| **多团队共享 PG 实例 / 防新代码漏写 `WHERE`** | **L1–L5 + PostgreSQL `FORCE RLS`（L6）** | 漏写过滤条件、直连裸查、伪造租户写入 | 业务账号须 `NOSUPERUSER NOBYPASSRLS`，事务内必须用 `SET LOCAL` |
| **金融 / 强监管 / 物理拆账与独立备份** | **独立 Schema 或独立 Database** | 噪音邻居、误操作波及面、合规物理审计 | 连接池与迁移脚本复杂度上升 |

仓库已内置开箱即用的幂等可选加固脚本 [`contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql`](../../contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql)（同时在 Rust 中导出为 `ext_mem_pg_tx::PG_TX_RLS_HARDENING_SQL`，覆盖全部 4 张 `ext_mem_pg_tx__*` 物理表的 `ENABLE` + `FORCE ROW LEVEL SECURITY` 与全部 4 个兼容视图的 `security_invoker = true`，并已纳入 `make test-pg` 真库回归）。

DBA 先创建无超管、无绕过 RLS 特权的业务角色并授予最小权限，再一键执行即可（脚本完全幂等，可重复执行）：

```bash
psql "$PG_URL" -v ON_ERROR_STOP=1 -f contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql
```

脚本核心策略片段如下（完整授权与回滚参考见脚本文件头注释）：

```sql
-- 1. 创建无超管、无绕过 RLS 特权的业务角色
CREATE ROLE ab_rls_demo_user LOGIN NOSUPERUSER NOBYPASSRLS PASSWORD '<强密码>';
GRANT USAGE ON SCHEMA public TO ab_rls_demo_user;
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE
    ext_mem_pg_tx__events,
    ext_mem_pg_tx__segments,
    ext_mem_pg_tx__fast_weight_snapshots,
    ext_mem_pg_tx__compaction_jobs
    TO ab_rls_demo_user;
GRANT SELECT ON agent_memory_events, agent_memory_segments, fast_weight_snapshots, compaction_jobs TO ab_rls_demo_user;
GRANT USAGE, SELECT ON SEQUENCE ext_mem_pg_tx__epoch_seq TO ab_rls_demo_user;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO ab_rls_demo_user;

-- 2. 主账本启用并强制 RLS（即使表 Owner 也受约束）
ALTER TABLE ext_mem_pg_tx__events ENABLE ROW LEVEL SECURITY;
ALTER TABLE ext_mem_pg_tx__events FORCE ROW LEVEL SECURITY;
CREATE POLICY p_ext_mem_pg_tx_events_tenant_isolation ON ext_mem_pg_tx__events
    USING (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''))
    WITH CHECK (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''));

-- 3. 检索段表关联主表同步启用 FORCE RLS（fast_weight_snapshots / compaction_jobs 同理）
ALTER TABLE ext_mem_pg_tx__segments ENABLE ROW LEVEL SECURITY;
ALTER TABLE ext_mem_pg_tx__segments FORCE ROW LEVEL SECURITY;
CREATE POLICY p_ext_mem_pg_tx_segments_tenant_isolation ON ext_mem_pg_tx__segments
    USING (EXISTS (
        SELECT 1 FROM ext_mem_pg_tx__events e
        WHERE e.event_id = ext_mem_pg_tx__segments.event_id
          AND e.tenant_scope = NULLIF(current_setting('app.tenant_scope', true), '')
    ))
    WITH CHECK (EXISTS (
        SELECT 1 FROM ext_mem_pg_tx__events e
        WHERE e.event_id = ext_mem_pg_tx__segments.event_id
          AND e.tenant_scope = NULLIF(current_setting('app.tenant_scope', true), '')
    ));

-- 4. PG 15+ 兼容逻辑视图强制按调用方身份触发 RLS
ALTER VIEW agent_memory_events SET (security_invoker = true);
ALTER VIEW agent_memory_segments SET (security_invoker = true);
ALTER VIEW fast_weight_snapshots SET (security_invoker = true);
ALTER VIEW compaction_jobs SET (security_invoker = true);
```

**实测结果**（用 `ab_rls_demo_user` 执行**不带任何 `WHERE` 条件**的裸查）：

```text
-- 场景 1：未设置 app.tenant_scope 直接裸查（天然 Fail-Closed）
RLS_UNSET_ROWS=0

-- 场景 2：事务内 SET LOCAL app.tenant_scope = 'tenant_alpha'
RLS_ALPHA_VIEW: tenant_alpha|100        -- 50 条顺序写 + 50 条热点写

-- 场景 3：同一会话中在 tenant_alpha 事务内尝试伪造写入 tenant_beta
RLS_CROSS_INSERT_BLOCKED: db error      -- 引擎直接拒收

-- 场景 4：事务内 SET LOCAL app.tenant_scope = 'tenant_beta'
RLS_BETA_VIEW: tenant_beta|50
RLS_BETA_ACTIVE_SEGMENTS=1              -- segments 检索段同步只见本租户活跃行
```

> **连接池铁律（非常重要）**：在 PgBouncer 事务级连接池或 Rust 内部 `PgConnPool` 下，设置租户上下文**必须写在事务内部并使用 `SET LOCAL app.tenant_scope = '...'`**，严禁使用会话级 `SET app.tenant_scope = '...'`。否则连接归还连接池后，下一个租户复用这条连接时就会继承上一个租户的上下文——这就又把 RLS 变成了新的接缝漏洞。另外，`ext_mem_pg_tx__events` 的兼容只读视图 `agent_memory_events` 如果也要开放给非超管角色，PG 15+ 建议显式声明 `WITH (security_invoker = true)`，确保视图按调用方身份触发 RLS。

---

## 六、上线前 7 条多租户隔离 PR 自检清单

下次无论改的是 `ext-mem-pg-tx`、`ext-mem-seekdb` 还是你自己的新数据库扩展，上线前逐条打勾，能避开 95% 的事故：

1. **入口不信参**：所有 HTTP / RPC Proc 严禁允许调用方覆盖数据库连接串（`pg_url`），跨租户切换必须显式鉴权或拒绝。
2. **显式租户必 Fail-Closed**：只要请求显式携带 `tenant_scope`，后端不可达或发生 `fallback_active` 时必须返回非零错误，严禁静默降级至本地单库 SQLite。
3. **本地缓存/镜像带租户围栏**：写入或墓碑归档本地镜像前，必须校验 `effective_scope == host.tenant_scope`（或者把 `tenant_scope` 哈希编入主键）。
4. **锁键包含租户维**：`pg_advisory_xact_lock` 与活跃唯一索引必须把 `tenant_scope` 放进键元组，防止跨租户互锁和误覆盖。
5. **墓碑与压缩不越界**：`tombstone_fact`、历史回放 `as_of_epoch`、睡眠整理 `sleep_compactor` 与快权重快照查询全链路绑定 `tenant_scope`。
6. **真库回归进 CI**：不要只靠 SQLite Mock 测多租户，必须像 `make test-pg` 一样在真实 PG 容器里跑通共享 `body_id` / 共享 `fact_key` / 并发写 / 墓碑互不干扰。
7. **共享实例必配 `FORCE RLS`**：多团队共用 PG 时，业务角色去超管、执行仓库内置 [`contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql`](../../contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql)（全 4 表 `FORCE ROW LEVEL SECURITY` + 全 4 视图 `security_invoker = true`），事务内严格使用 `SET LOCAL`。

---

## 延伸阅读

- [Agent Body 扩展最佳实践目录](README.md)
- [01 · 把 OceanBase SeekDB 接入 Agent Body：单引擎事务记忆实战与数据库扩展蓝图](01-database-extension-seekdb.md)
- [PG 事务级海马体设计规格（22-pg-tx-memory-spi-a-to-b-spec.md）](../design_doc/22-pg-tx-memory-spi-a-to-b-spec.md)
- [PostgreSQL 官方文档：Row Security Policies](https://www.postgresql.org/docs/18/ddl-rowsecurity.html)
- [开发者演进活地图（EVOLUTION_GUIDE.md）](../../EVOLUTION_GUIDE.md)
