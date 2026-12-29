# 把 OceanBase SeekDB 接入 Agent Body：单引擎事务记忆实战与数据库扩展蓝图

> **实测日期**：2026-12-29（北京时间）  
> **实测版本**：`agent-body v1.5.1` · OceanBase SeekDB `v1.4.1.1`（[`github.com/oceanbase/seekdb`](https://github.com/oceanbase/seekdb)）  
> **对应代码**：[`contrib/mem_seekdb/`](../../contrib/mem_seekdb/) · [`src/memory/adapters/seekdb.rs`](../../src/memory/adapters/seekdb.rs) · [`tests/seekdb_memory_integration.rs`](../../tests/seekdb_memory_integration.rs)

---

做 Agent 生产化，很多人第一反应是拼三套系统：关系库管事实和会话，向量库管语义召回，搜索引擎管关键词精确匹配。Demo 阶段跑得挺欢，一进生产立刻炸出四个绕不开的坑：

1. **双写割裂**：关系库事务提交了，向量库写入超时了，Agent 检索到的世界观永远慢半拍；
2. **僵尸召回**：某条配置已经废弃甚至合规删除了，向量索引里还留着残影，Agent 过两天照样把旧 IP、旧密码策略念出来；
3. **没有时间旅行**：线上排查事故时，你想问“昨天凌晨 2 点切换窗口前，Agent 到底知道什么”，普通 KV 记忆只会把历史直接覆盖掉；
4. **多租户串味**：两个项目共用一套向量集合，少写一个过滤条件，A 租户的部署细节就漏给了 B 租户。

从第一性原理看，这四件事本质上是同一个矛盾：**Agent 的长期记忆同时需要 ACID 事务一致性、双时态历史账本、关键词精准匹配和语义向量召回。把四个必须原子一致的动作拆给三套异构引擎，一致性成本迟早压垮业务。**

这就是我们把 **OceanBase SeekDB** 接进 **Agent Body** 事务海马体的原因——它是一个兼容 MySQL 协议的单引擎 AI 原生数据库，安装包只有 43 MB 左右，原生把 **ACID 事务、`VECTOR(dim)` HNSW 向量索引（`vsag`）和 `FULLTEXT` 中文分词索引（`ik`）** 塞进了同一个数据库进程里。

---

## 一、先看全貌：微内核零侵入的分层接入

Agent Body 的架构铁律是**微内核（`kernel/`）零业务污染**。接入一个新的数据库引擎，绝不是往内核里塞一堆 `if seekdb { ... }`，而是按“微内核契约 + 独立五件套扩展 + 宿主适配器”三层解耦：

![Agent Body × OceanBase SeekDB 分层接入架构](svg/seekdb-extension-architecture.svg)

整条链路非常干净：

- **统一调用面**：无论走 CLI（`agent-body memory add/search/audit`）、MCP（`body_memory_*` / `body_fact_*`）还是 `preflight`，只要配置 `provider = "seekdb"`，路由统一收敛到 `is_tx_provider()`。
- **宿主适配层**（[`src/memory/adapters/seekdb.rs`](../../src/memory/adapters/seekdb.rs)）：负责入库前脱敏（`SecretRedactor`）、提示词注入扫描（`PromptInjectionScanner`）、按 `tenant_scope` 隔离的 SQLite 本地镜像，以及远端数据库抖动时的零崩溃自动降级。
- **周边扩展 Crate**（[`contrib/mem_seekdb/`](../../contrib/mem_seekdb/)）：Agent Body 的第 **12** 个标准五件套模块，只依赖 `agent-body-sdk` 与纯 Rust `mysql v28` 驱动，**零 C/OpenSSL 依赖**，所有私有表严格使用 `ext_mem_seekdb__` 前缀隔离。
- **存储底座（SeekDB）**：三张表搞定全部事务记忆语义——`ext_mem_seekdb__epoch_seq`（租户级单调提交纪元锁）、`ext_mem_seekdb__events`（Append-only 双时态账本与墓碑）和 `ext_mem_seekdb__segments`（`FULLTEXT ik` + `VECTOR(dim) HNSW vsag` 检索段）。

---

## 二、核心机制：单事务写穿 + 原生 RRF 混合召回

很多方案做“混合检索”是在应用层把三套库拼起来。SeekDB 这套扩展的解法是：**一次数据库事务，同时完成纪元定序、账本追加、旧段关闭和新检索段写入；读路径再在同一套引擎里完成 `FULLTEXT (ik)` + `HNSW (vsag)` 的双路召回与 RRF 融合。**

![SeekDB 单事务双时态写穿与原生混合召回链路](svg/seekdb-hybrid-search-flow.svg)

几个决定工程可靠性的细节值得单独拎出来：

1. **OCC 乐观并发防丢写**：写入前携带 `expected_epoch`。如果多个 Agent 并发修改同一 `fact_key`，事务内通过 `epoch_seq ... FOR UPDATE` 原子校验，落后方直接返回 `MVCC_EPOCH_CONFLICT`，杜绝“后写覆盖先写”。
2. **双时态快照回放**：查询带上 `as_of_epoch` 和 `include_history`，引擎直接回放指定历史纪元的账本视图，不破坏当前态索引。
3. **墓碑擦除防复活**：调用 `tombstone_fact` 会在同一个事务里把旧事件标 `tombstoned = 1`、关闭有效时间窗并失效 `segments` 检索段；同时宿主适配层通过 `should_block_sync_resurrection` 拦截双向同步时的旧镜像复活，把僵尸召回率压到 **0%**。
4. **短词兜底**：中文语义与长词走 `MATCH(content, tags_text) AGAINST(... IN NATURAL LANGUAGE MODE)`（`ik` 分词），错误码、端口号、短标识符自动补 `LIKE` 精确子串召回，避免分词切碎导致漏检。

---

## 三、手把手复现：从零跑通真实 SeekDB

所有步骤均已在 Linux x86_64 本机真实跑通，可以直接复制执行。

### 1. 拉取并启动单机 SeekDB v1.4.1.1

从 [OceanBase SeekDB GitHub Releases](https://github.com/oceanbase/seekdb/releases) 下载对应版本的二进制包（本次实测安装包 `45,371,759` 字节，约 `43.2 MB`）：

```bash
mkdir -p /tmp/seekdb-demo/data /tmp/seekdb-demo/redo
curl -fSL -o /tmp/seekdb-demo/seekdb.tar.gz \
  "https://github.com/oceanbase/seekdb/releases/download/v1.4.1%2Bhotfix.1/seekdb-binary-1.4.1.1-linux-x86_64-glibc2.28-20261204T093629Z-sdb5134733b0fd7.tar.gz"
tar -xzf /tmp/seekdb-demo/seekdb.tar.gz -C /tmp/seekdb-demo

ulimit -n 65535 2>/dev/null || true
export LD_LIBRARY_PATH="/tmp/seekdb-demo/lib/seekdb:${LD_LIBRARY_PATH:-}"
/tmp/seekdb-demo/bin/seekdb --nodaemon --port 2881 \
  --base-dir /tmp/seekdb-demo \
  --data-dir /tmp/seekdb-demo/data \
  --redo-dir /tmp/seekdb-demo/redo \
  --parameter datafile_size=1G \
  --parameter log_disk_size=2G \
  --log-level INFO
```

> **踩坑提示**：`--base-dir` 必须指向解压后的根目录（里面包含 `etc/seekdb/ob_system_variable_init.json`），如果指向空目录会报 `ob_server.cpp:959 errcode=-4147` 启动失败。另外建议提前调高 `ulimit -n`。

启动后用标准 MySQL 客户端验证连接与原生能力（本机 1 秒内就绪）：

```bash
mysql -h 127.0.0.1 -P 2881 -u root -e "SELECT VERSION();"
# 输出：5.7.25-OceanBase seekdb-v1.4.1.1
```

### 2. 配置 Agent Body 切换至 SeekDB

在 `~/.agent-body/config.toml`（或通过 `AGENT_BODY_CONFIG` 指定的临时配置文件）中添加：

```toml
[storage]
backend = "sqlite"
sqlite_path = "/tmp/seekdb-demo/agent-body.db"

[memory]
provider = "seekdb"
seekdb_url = "mysql://root@127.0.0.1:2881/agent_body_cli_e2e"
seekdb_pool_size = 4
seekdb_tenant_scope = "demo_alpha"
seekdb_vector_dim = 64        # 0 表示纯全文；>0 启用 VECTOR(dim) HNSW 混合召回
seekdb_hybrid_alpha = 0.5     # RRF 向量权重，范围 [0.0, 1.0]
fallback_to_sqlite = true     # 远端不可达时自动无损降级到本地 SQLite
```

### 3. 跑通写穿、时间旅行与体检

```bash
# 写入 v1
agent-body memory add \
  -c "核心支付库主节点位于 10.0.1.8:2881，切换窗口 02:00" \
  --fact-key "deploy:pay_db" --evidence-tier L1_EXPLICIT
# 输出：✅ 事务级记忆已保存 (SeekDB MVCC): event_id=1, fact_key=deploy:pay_db, tx_epoch=1, retries=0

# 更新为 v2
agent-body memory add \
  -c "核心支付库主节点已迁移至 10.0.2.9:2881，开启 HNSW 混合索引" \
  --fact-key "deploy:pay_db" --evidence-tier L1_EXPLICIT
# 输出：✅ 事务级记忆已保存 (SeekDB MVCC): event_id=2, fact_key=deploy:pay_db, tx_epoch=2, retries=0

# 检索当前态（只返回 v2，零僵尸 v1）
agent-body memory search "支付库 主节点"
# 输出：记忆搜索结果 (事务快照 seekdb_hybrid_fts_hnsw, snapshot_epoch=2, 共 1 条):
#   - [decision|epoch:2|L1_EXPLICIT] 核心支付库主节点已迁移至 10.0.2.9:2881，开启 HNSW 混合索引 (fact_key: deploy:pay_db, status: ready)

# 时间旅行回放 epoch=1（精确还原切换前认知）
agent-body memory search "10.0.1.8" --as-of-epoch 1 --include-history
# 输出：记忆搜索结果 (事务快照 seekdb_bitemporal_snapshot, snapshot_epoch=1, 共 1 条):
#   - [decision|epoch:1|L1_EXPLICIT] 核心支付库主节点位于 10.0.1.8:2881，切换窗口 02:00 (fact_key: deploy:pay_db, status: ready)

# 巡检引擎状态
agent-body memory audit --tx-status
```

状态巡检返回真实的单引擎运行指标（实测节选）：

```json
{
  "provider": "seekdb",
  "connected": true,
  "fallback_active": false,
  "current_epoch": 2,
  "active_events": 1,
  "tombstoned_events": 0,
  "active_segments": 1,
  "deleted_segments": 1,
  "pool_size": 4,
  "vector_backend": "seekdb_hnsw_vsag(64)",
  "server_version": "5.7.25-OceanBase seekdb-v1.4.1.1",
  "detail": "SeekDB 在线 (fts=seekdb_fulltext, vec=seekdb_hnsw_vsag(64), rtt=1.26ms)"
}
```

### 4. 一键运行真库集成回归

```bash
AGENT_BODY_REQUIRE_SEEKDB=1 \
AGENT_BODY_TEST_SEEKDB_URL="mysql://root@127.0.0.1:2881/agent_body_seekdb" \
make test-seekdb
```

本次实测结果：
- `contrib/mem_seekdb`（`tests/regress.rs`）：**2 passed / 0 failed**（`4.80s`）
- `tests/seekdb_memory_integration.rs`：**2 passed / 0 failed**（`0.43s`）

---

## 四、真实环境压测数据（绝不纸上谈兵）

在一台 **8 vCPU / 15 GiB RAM / NVMe / Linux 6.12.107** 开发机上，直连本机 `OceanBase SeekDB v1.4.1.1`（`VECTOR(64)` HNSW `vsag` + `FULLTEXT ik`，连接池 `pool_size = 4`），用 `SeekDbTxEngine` 跑了一组轻量可复现的实测基准：

![OceanBase SeekDB 真实环境实测基准](svg/seekdb-empirical-benchmark.svg)

完整原始数据如下：

| 指标 | 样本量 | Min | P50 | P95 | P99 | Avg | 说明 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 首次建库与索引初始化 | 1 | — | — | — | — | `4,334.99 ms` | 含建库 + 3 表 DDL + `ik` / `vsag` 索引 |
| 单事务写穿追加 | 50 | `19.61 ms` | `26.30 ms` | `37.49 ms` | `83.85 ms` | `28.93 ms` | 含纪元锁 + 账本 + 旧段关闭 + 新段写入 |
| 原生混合召回（RRF） | 50 | `8.67 ms` | `10.31 ms` | `12.34 ms` | `40.82 ms` | `11.05 ms` | `seekdb_hybrid_fts_hnsw`（`ik` + `vsag`） |
| 双时态快照回放 | 50 | `3.55 ms` | `4.06 ms` | `4.54 ms` | `21.81 ms` | `4.46 ms` | `as_of_epoch` 精确历史回放 |
| OCC 冲突检测拦截 | 10 | `4.38 ms` | `4.88 ms` | `5.56 ms` | `5.56 ms` | `4.97 ms` | **10/10（100%）** 精准返回 `MVCC_EPOCH_CONFLICT` |
| 合规墓碑擦除 | 1 | — | — | — | — | `36.31 ms` | 擦除后 **0% 僵尸召回** |
| 跨租户隔离检查 | 1 | — | — | — | — | — | `bench_alpha` → `bench_beta` **0% 泄露** |
| 远端不可达快失败 | 1 | — | — | — | — | `0.17 ms` | 立即触发透明降级至本地 SQLite |

**客观边界说明**：这组数据来自单机 50 条热样本的功能性压测，验证的是单引擎延迟量级与事务正确性，不代表生产百万级向量下的并发吞吐极限。另外，单事务写穿当前 P50 为 `26.30 ms`，如果你的 Agent 是极高频写入场景，生产部署应结合批量写入或本地 SQLite 缓冲；但对于日常记忆沉淀、决策留痕和秒级召回来说，**10 ms 级别的原生混合检索 + 4 ms 级时间旅行**已经非常舒适。

---

## 五、给其他数据库厂商的「标准五件套」6 步接入蓝图

这篇文档更大的意义不是只给 SeekDB 打个广告，而是把 **Agent Body 的数据库扩展样板** 彻底固化下来。无论你想接入 TiDB、Doris、ClickHouse、DuckDB 还是任意国产关系型/多模数据库，都可以照着这张蓝图直接抄作业：

![数据库扩展标准五件套复用蓝图](svg/db-extension-5piece-blueprint.svg)

| 步骤 | 必做清单 | 参考 SeekDB 文件 | 验收门禁 |
| --- | --- | --- | --- |
| **Step 1** | 新建 `contrib/mem_<db>/` 标准五件套并挂入根 `Cargo.toml` | [`contrib/mem_seekdb/`](../../contrib/mem_seekdb/)（`Cargo.toml`、`mem_seekdb.control.toml`、`sql/mem_seekdb--0.1.0.sql`、`src/{lib,schema,engine}.rs`、`tests/regress.rs`） | `body_module_magic!()` + `ext_mem_<db>__*` 表前缀隔离 + `make arch-check` |
| **Step 2** | 实现宿主适配器：双 Trait + 安全脱敏 + 租户镜像 + 降级 | [`src/memory/adapters/seekdb.rs`](../../src/memory/adapters/seekdb.rs) | 严禁 URL 明文落日志；云元数据地址拦截；墓碑防复活；不可达自动回退 SQLite |
| **Step 3** | 注册配置键与校验规则 | `src/config/{types,defaults,mod}.rs` + `config.example.toml` | `provider = "<db>"` 校验完备且支持环境变量覆盖 |
| **Step 4** | 打通统一入口 | `src/cli_handlers/memory_core.rs`、`src/api/mcp_tools/memory_gov_handlers.rs`、`src/preflight/checks.rs`、`src/body/continuity.rs` | CLI / MCP / Preflight / Continuity 全链路复用 `is_tx_provider()` |
| **Step 5** | 真库实证与压测 | [`tests/seekdb_memory_integration.rs`](../../tests/seekdb_memory_integration.rs) + `Makefile`（`test-<db>`） | 覆盖 DDL、写穿、混合召回、时间旅行、OCC 冲突、墓碑 0 僵尸、多租户 0 泄露、断网降级 |
| **Step 6** | 同步 16 类一等公民并全绿收口 | `EVOLUTION_GUIDE.md`、`README.md`、`docs/`、`skills/`、`scripts/evolution_manifest.py` | `make quality-gate` 全部 7 道门禁 + `cargo test --locked --workspace` 全绿 |

---

## 六、怎么选型：SQLite、`pg_tx` 还是 `seekdb`？

没有银弹，选型只看你的主要矛盾：

- **个人开发者 / 单机零运维**：默认 **`sqlite`**（WAL + FTS5）足够轻、零依赖、开箱即用。
- **已有重度 PostgreSQL 基础设施、需要 M2 睡眠整理与 M3 旁路快权重闭环**：优先 **`pg_tx`**（[`contrib/mem_pg_tx/`](../../contrib/mem_pg_tx/)，生态最成熟，已覆盖 PG 18.6 百万事件流实测）。
- **想用 MySQL 协议生态、一个 43 MB 单体二进制同时搞定 ACID 事务 + 中文 `ik` 全文 + 原生 HNSW 向量混合检索**：选 **`seekdb`**（部署成本极低，一套进程省掉“关系库 + 向量库 + 搜索引擎”三套运维）。

---

## 延伸阅读

- [OceanBase SeekDB 官方仓库](https://github.com/oceanbase/seekdb)
- [Agent Body 扩展最佳实践目录](README.md)
- [PG 事务级海马体设计规格（22-pg-tx-memory-spi-a-to-b-spec.md）](../design_doc/22-pg-tx-memory-spi-a-to-b-spec.md)
- [微内核架构规格（20-plugin-microkernel-architecture-spec.md）](../design_doc/20-plugin-microkernel-architecture-spec.md)
- [开发者演进活地图（EVOLUTION_GUIDE.md）](../../EVOLUTION_GUIDE.md)
