# 06 — 进阶特性指南（Advanced Features）

> **章节目标**: 详细介绍 Agent Body (`v1.7.2`) 的核心进阶能力：端口防撞预警、变更爆炸半径推演、全信号 Omni-RRF 与知识网络检索、三态运行模式与 Shadow A/B 证伪自愈、纯 Rust 多模态 L1A (`schema_version=2.0`)、会话自洁、CodeGraph 联邦、WFG 死锁检测、跨机联邦 Mesh、内生 Wait Events/性能体检差分、可移植配置（`AGENT_BODY_CONFIG` / `[workspace]`）、**M0–M4 终局控制面与记忆品质治理**，以及 **RFC 24 脑体神经总线（MCP Gateway × Opt-In Shell Shim）**。

---

## 1. 端口防撞预警与空闲推荐（Port Conflict Guard）

### 1.1 痛点
在单台宿主机上，常驻着数据库、缓存、推理模型以及各种定时任务。Agent 在接手临时任务（如“写个可视化看板”）时，一旦随机挑了个常见端口（如 8080 或 5432）并强行 bind，将造成线上服务崩溃或进程起不来的混乱。

### 1.2 原理与机制
Agent 本体深度解析 Linux 内核 `/proc/net/tcp` 与 `/proc/[pid]/fd`：
1. 毫秒级探测端口是否处于 `TCP_LISTEN` 状态；
2. 反查持有该 socket 的进程 PID、可执行文件名、完整启动命令行与所属 UID 用户；
3. 若冲突，自动执行可用端口探测，返回后续连续空闲的推荐端口列表。

```mermaid
flowchart TD
    Req["Agent 计划占用端口 8080"] --> Check["PortChecker::check_port(8080)"]
    Check --> Scan["解析 /proc/net/tcp 状态 = 0A ?"]
    Scan -->|已被监听| Resolve["反查 /proc/pid/fd 定位 PID 与进程"]
    Resolve --> Warn["输出占用者详情 (PID 957, sshd, root)<br/>并探测推荐连续空闲端口 [8081, 8082, 8083]"]
    Scan -->|未被监听| BindTest["尝试 bind 127.0.0.1 测试"]
    BindTest --> Free["返回 FREE (安全可用)"]
```

### 1.3 使用方式
- **CLI**: `agent-body env port <PORT>`
- **MCP**: `body_port_check(port, suggest_count)`

---

## 2. 变更爆炸半径推演（Blast Radius Analysis）

### 2.1 痛点
修改或重命名公共基础库（如 `~/workspace/shared_proj/common_utils.py`）时，Agent 往往盲目直接修改，导致依赖它的定时任务或后台服务在夜间执行时大面积报 `ImportError` 崩溃。

### 2.2 原理与机制
基于 SQLite `links` 依赖图谱，执行 **广度优先搜索 (BFS) 逆向多跳推演**：
- 输入拟改动或删除的资产路径；
- 递归计算有多少上游应用、测试脚本或 cron 任务 `depends_on` 或 `references` 该资产；
- 根据依赖总数和资产是否属于核心目录（`shared_proj/`），评估输出综合风险等级：
  - `LOW`: 0 个依赖；
  - `MEDIUM`: 1~2 个普通依赖；
  - `HIGH`: >= 3 个依赖或属于核心库且有依赖；
  - `CRITICAL`: >= 5 个依赖或核心库受到多个应用强依赖。

### 2.3 使用方式
- **CLI**: `agent-body links impact <TARGET>`
- **MCP**: `body_links_impact(target, max_depth)`

---

## 3. 语义与全文混合检索（Hybrid RRF Search）

### 3.1 痛点
传统的 SQLite FTS5 全文搜索依赖关键词的字面精确匹配。当用户使用口语表述（例如“看看以前做过什么容灾预案”）而数据库中记录的是“PostgreSQL 连接池故障应急方案”时，单纯的全文搜索召回为 0 条。

### 3.2 原理与机制
Agent 本体无缝融合了本地部署的 Ollama（如 `nomic-embed-text` / `bge-m3:latest`）与纯 Rust 确定性文本通道，并通过**三层精准召回防护**解决“极短缩写词误命中”与“RRF 低相关噪音注入”两大经典痛点：
1. **短缩写词边界守卫（`<=3` 字符防误伤）**：对 `pg`、`rg`、`jq` 等极短缩写禁止裸子串包含与 2-gram 模糊扩散（杜绝 `pg` 误命中 `ri[pg]rep`），强制按词边界精确匹配；
2. **领域短缩写单向同义扩展（`AliasCanonicalizer`）**：内置高频工程缩写词典（如 `pg -> postgresql`、`k8s -> kubectl`、`ck -> clickhouse`、`es -> elasticsearch`、`prom -> prometheus`、`py -> python3` 等，支持在 `[knowledge_graph.aliases]` 自定义扩展），在宿主事实查询与 FTS5 召回阶段做单向扩展，消除简写零命中；
3. **RRF 融合重排 + 相关性熔断门禁（Abstention Gate）**：
   $$RRF\_score = \frac{1}{60 + rank_{fts}} + \frac{1}{60 + rank_{vec}}$$
   纯 RRF 只看排名不看绝对相关性。本体在向量通道设置了基于实测校准的余弦下限（`MIN_MEMORY_VEC_SIM = 0.55`），且当 FTS5、向量与图谱均未命中而仅靠模糊通道弱命中（`< 0.45`）时直接熔断拒答（宁缺毋滥，不把无关噪音注入大脑上下文）；
4. **全自动优雅降级**：若本地 Ollama 服务未启动或网络超时，Agent 本体自动无感知降级为纯 FTS5 检索（除非显式设置 `[embedding].fallback_fts_only = false`），系统 100% 不报错。

### 3.3 使用方式
- **CLI**: `agent-body memory search "容灾预案" --hybrid`
- **MCP**: `body_memory_search(query, limit, hybrid=true)`

---

## 4. 会话完工结算与环境治理（Session Close）

### 4.1 痛点
长任务会话结束后，Agent 往往在 `~/workspace/tmp/` 产生大量测试碎片脚本，缺乏总结，下一次会话进来时环境杂乱。

### 4.2 原理与机制
在工单结束时调用 `close`：
1. **垃圾回收**: 自动扫描 `~/workspace/tmp/` 下属于该会话 ID 或带有 `test_`/`tmp_` 标记的过期文件，安全删除并统计释放空间；
2. **工单纪要沉淀**: 提取该会话期间触发的 `changes` 审计流水线，自动格式化为标准 Markdown 总结，并沉淀入库为一条长期记忆。

### 4.3 使用方式
- **CLI**: `agent-body close <SESSION_ID>`
- **MCP**: `body_session_close(session_id, clean_temp=true)`

---

## 5. 宿主图智能与 CodeGraph 宏微联邦联动 (Graph Intelligence & CodeGraph Federation)

### 5.1 痛点与背景
在过去，实体图关联存在两大痛点：
1. **只知依赖、不知出处**：系统提示“A 依赖 B”，但不知道在 A 的哪一行、调用了什么代码；
2. **宏观微观割裂**：Agent 本体停留在“文件与服务”级，而代码仓库内可能已有 `codegraph` 建立的“AST 符号级”代码图，两者无法联动下钻。

### 5.2 原理与机制
Agent 本体吸收 CodeGraph 的图谱模型设计：
1. **出处强化（Provenance & Snippet）**:
   - `links` 表扩展记录行号 `line_number`、截取代码 `snippet` 以及发现来源 `provenance`（`ast_import` / `path_regex` / `port_detect`）。
2. **断链体检与自愈 (`agent-body links audit`)**:
   - 定期或手动扫描全局拓扑，排查“目标文件已被物理删除”或“依赖的端口未监听”等坏死依赖，计算健康分，并支持 `--fix` 自动剔除死链。
3. **CodeGraph 宏微双层联邦 (`CodeGraphBridge`)**:
   - 自动向上溯源探测目标路径所在工程是否包含 `.codegraph/codegraph.db`；
   - 支持跨层下钻：直连代码图 SQLite，毫秒级查询特定函数或类的全部调用方（Callers）与定义位置。

### 5.3 使用方式
- **CLI**:
  ```bash
  agent-body links audit [--fix]
  agent-body links codegraph <PATH> [SYMBOL]
  agent-body links relate-status
  agent-body links relate-sync
  agent-body links relate-query "MATCH (n:Entity) RETURN count(n) AS node_cnt"
  ```
- **MCP**:
  - `body_links_audit(fix_dangling=false)`
  - `body_codegraph_bridge(path, symbol)`
- **嵌入式 openCypher 图引擎实战（`contrib/graph_relate`）**：通过 `dlopen` 动态加载 `librelate_ffi.so`（ABI v2），在 `[knowledge_graph]` 设置 `relate_enabled = true` 即可加速多跳 `links impact`（缺失自动退回 SQLite/PG BFS）。完整架构、真库基准与任意图引擎 6 步接入蓝图详见 [`docs/best_practices/03-graph-knowledge-network-extension.md`](../best_practices/03-graph-knowledge-network-extension.md)。

---

## 6. 三层正交元数据与 Ollama 异步双轨标注 (Phase 23)
- **三层正交 Key 体系**：
  - **L0 管线溯源**：`content_hash`、`annotation_status`、`annotation_model`，保证幂等跳过未变更文件；
  - **L1 确定性提取**：Rust 毫秒级静态解析 `purpose`、`domain`、`capabilities`、`entry_point`、`usage_hint`，不依赖外部模型；
  - **L2 本地小模型精炼**：经 `SecretRedactor` 脱敏后送入本地 Ollama `qwen3.5:0.8b` 异步精炼，零云端 Token 消耗；
- **三级渐进披露**：`body_asset_search` 支持 `detail_level = "micro" | "standard" | "full"`，按任务需要控制 Token 注入体积。

---

## 7. 多 Agent 协作锁与 WFG 死锁检测 (Phase 17)
- 支持针对 `port`、`directory`、`service`、`file` 等资源申请排他/共享锁（`body_lock_acquire`），并具备目录祖先-后代路径递归互斥检测；
- 提供主动排队唤醒（`body_lock_wait`）与 **Wait-For Graph (WFG)** 全局环路检测（`body_lock_deadlock_check`），当双 Agent 交叉等锁时毫秒级识别死锁环并阻断。

---

## 8. 轻量多机联邦 Peer Mesh (`MeshEnvelope v1.0`) 与跨机协同 (Phase 18 & 41)
- **Peer Mesh (`body_mesh_query`)**：基于 **`MeshEnvelope v1.0`** 线协议（`HMAC-SHA256` 规范签名、`+-300s` 时间窗与 `NonceCache` 防重放、`Peer Scopes` 最小权限），支持跨节点只读查询 facts/locks/端口、跨机图谱联邦探查（`graph`）、双向脱敏抗投毒结构化对话（`dialogue_send` / `dialogue_inbox` / `dialogue_ack`）与限额 `<= 10MB` + SHA-256 校验的 `~/.agent-body/mesh_inbox/` 隔离沙盒文件投递（`transfer_send` / `transfer_inbox` / `transfer_accept` / `transfer_reject`）。
- **跨机租约生命周期与双轨 Ed25519 鉴权 (`src/mesh/http_leases.rs`)**：除 `POST /api/v1/mesh/locks/acquire` 外，提供 `POST /api/v1/mesh/locks/renew` 与 `POST /api/v1/mesh/locks/release`（分别复用 `lock_acquire` / `lock_release` PDP 动作分类，强制 fencing token 校验且禁止 force）；携带 `X-Body-Federated-Token` 的 `/api/v1/mesh/*` 请求由对应 handler 执行 fail-closed Ed25519 联邦令牌鉴权，与 Bearer/HMAC 通道并行。

---

## 9. 多维证据分层有向加权图谱 (Phase 40)
- **三层证据本体**：`fact_edges` 显式区分 **`L1_EXPLICIT`**（物理硬依赖，`0.85~1.00`）、**`L2_STRUCTURAL`**（文件级 `links` 上卷项目边、Systemd/运行服务同体桥接与工具提取，`0.55~0.84`）与 **`L3_SEMANTIC`**（向量余弦 $\ge 0.78$ + 标签混合发现，`0.35~0.65`，每节点 `Top-K <= 3` 稀疏剪枝）；
- **加权衰减爆炸半径**：`body_links_impact` 按跳数衰减系数 `0.8^(hop-1)` 计算有效传播强度，默认以 `L1+L2` 为强影响基准，按需开启 `--include-semantic` 探索跨项目隐式关联。

---

## 10. 全生命周期信息新鲜度、五点对比探针与 AOPCC 自适应并发 (Phase 38~39 & 42)
- **写穿失效与现实对账 (`FreshnessReconciler`)**：内容变化立即重置旧向量为 `stale`，文件删除级联净化 FTS/图谱/记忆，并通过 `agent-body feedback reconcile`（及守护进程 30 分钟周期）核销幽灵端口节点、归档同路径重复 `auto_sync` 记忆与检测 `.codegraph` 滞后；
- **五点对比探针 (`agent-body feedback probes`)**：在 `P1 开工 Brief` / `P2 事前 Pre-Hook` / `P3 检索效用` / `P4 事后漂移` / `P5 周期回归` 以物理真值量化 Before/After/Delta 差值并自动自愈或去重写入 `user_feedback.md`；
- **AOPCC 悲观-乐观自适应并发控制**：`body_brief` 在开工时签发 `<= 120 tok` 乐观直通租约（如本机 `:5432` PostgreSQL、已装 CLI、`<temp_dir>`）；高危端口绑定与共享资源写维持悲观前置拦截；若乐观直连碰壁失败，`body_hook_post(success=false)` 在 `< 2ms` 内注入宿主机替代处方并自适应降级租约；
- **内生 Wait Events、`/proc/self` 与瓶颈自诊自调优**：覆盖 6 大类 `18/18` 标准等待事件、性能快照黄金基线差分与 `L1_AUTONOMIC` 一键自调优（`perf-snapshot`/`perf-report`/`perf-tune`/`perf-delete`）；
- **实证 Benchmark 与存证账本 (`v4.1`)**：关于 A/B 对照负载（`W1`~`W22`）、内核微基准 SLA（`M1`~`M6`）、质量与 Shadow A/B/睡眠整理/快权重血缘门禁（`DQ1`~`DQ12`）、竞品对标（`COMP-C1`~`C4`）及 `PR-01`~`PR-16` 生产效能存证流水，请直接阅读专题章节 [10-benchmark-and-roi.md](10-benchmark-and-roi.md)。
- **三态运行模式、纯 Rust 多模态 L1A (`schema_version=2.0`) 与全信号 Omni-RRF 知识网络 (Phase 58~63)**：支持 `bypass`/`shadow_ab`/`body_only` 三态动态切换与 `H1~H5` Shadow A/B 自主自愈、MCP `core`/`dev`/`ops`/`full` Schema 减税档位、纯 Rust 多模态解析与 `asset_chunk` 分块，以及 BM25 + Fuzzy + Semantic + 属性图 + 层级 + `links` + 标量调制的 7 路 Omni-RRF 召回。
- **原生 PreToolUse Token 守卫 (`[runtime].token_guard_*`, Phase 80~84)**：无需额外第三方 MCP，原生支持在 `[runtime]` 配置 `token_guard_enabled`（默认 `true`）、`token_guard_max_full_read_bytes`（默认 `36864`）、`token_guard_max_full_read_lines`（默认 `600`）、`token_guard_auto_slice_lines`（默认 `250`）、`token_guard_search_max_lines`（默认 `180`）、`token_guard_distill_*`（Phase 81）、`token_guard_read_ledger_*`/`token_guard_outline_*`（Phase 82），以及 Phase 83 动态水位档位参数 `token_guard_watermark_enabled`（默认 `true`）、`token_guard_context_window_tokens`（默认 `1000000`）、`token_guard_watermark_compact_pct`（默认 `50`）与 `token_guard_watermark_emergency_pct`（默认 `75`），并可通过 `AGENT_BODY_TOKEN_GUARD=0`、`AGENT_BODY_DISTILL=0`、`AGENT_BODY_READ_LEDGER=0`、`AGENT_BODY_WATERMARK=0` 或 `AGENT_BODY_CONTEXT_WINDOW` 环境变量热覆盖或旁路；Phase 84 进一步通过 `agent-body hooks bridge <event> --client agy|claude|cursor|codex|hermes` 与 `ClientHookGenerator` 将整套零 DB 蒸馏/读账本/动态水位同步覆盖 5 大客户端，并提供离线回放 Benchmark（CLI `agent-body hooks replay-bench` / Web `GET /api/v1/hooks/replay-bench`）。

---

## 11. PostgreSQL 事务级海马体、睡眠整理与旁路快权重 (`pg_tx` / Phase 76~78)
- **定位与隔离**：由独立五件套扩展 `contrib/mem_pg_tx/` 与旗舰 `PgTxMemoryAdapter` 提供（完整规格见 [22-pg-tx-memory-spi-a-to-b-spec.md](../design_doc/22-pg-tx-memory-spi-a-to-b-spec.md)），彻底解决多 Agent 并发写丢写、更新写放大与删除僵尸向量召回，同时在 PG 不可达时默认自动透明降级至本地 SQLite 并记入 `OUT_OF_AGENT` 审计；M3（Phase 78）通过 `FastWeightCheckpointSpi` + JSON-RPC 2.0 旁路控制面外挂外部快权重与定向遗忘（本体零权重、零训练代码）。
- **启用配置 (`~/.agent-body/config.toml`)**：
  ```toml
  [memory]
  provider = "pg_tx"
  pg_url = "host=127.0.0.1 port=5432 user=postgres dbname=agent_body_mem"
  pg_pool_size = 8
  pg_tenant_scope = "default"
  vector_backend = "none"         # 可选: none | pgvector | pg_vectorsearch | external_lsm
  fallback_to_sqlite = true       # PG 不可达时自动无损降级 SQLite
  fast_weight_enabled = false
  fast_weight_runtime_url = ""    # 外部 In-Place TTT / Atlas / SCoL JSON-RPC 服务地址
  ```
- **三端一致操作（47 工具，RFC 28 领域拆分后零额外膨胀）**：
  - 写入双时态逻辑键与 CAS 校验：`agent-body memory add -c "主库迁移至 5433" --fact-key "deploy:pg_port" --evidence-tier L1_EXPLICIT --expected-epoch 12`（`body_memory_add`）；零新表轻量修订链与 CAS 写保护：`--supersedes <ID> --expected-version <N> --evidence <REF>`（写入 `rev:v<N>` 与 `evidence:<ref>` 标签及 `supersedes`/`references` 边，旧版本置 `outdated` 且不误触发自矛盾），配合 `memory audit --history-id <ID>` 与 `--retire-id <ID> --expected-version <N>`（`outdated` 与冷归档 `archived` 严格区分）；
  - 双时态时间旅行检索：`agent-body memory search "5432" --as-of-epoch 12 --include-history`（`body_memory_search`）；
  - 健康巡检、墓碑清除与 M2 空闲期睡眠整理：`agent-body memory audit --tx-status` / `agent-body memory audit --tombstone-fact "deploy:pg_port"` / `agent-body memory audit --sleep-action run --force`（`body_memory_audit`；高熵探索型查询自动触发 `QueryPredictabilityGate` 旁路直查原始活跃事件，每次整理经 `SecretRedactor` 脱敏并以 `OUT_OF_AGENT` 写入 `audit_events`；M2 睡眠整理内置零 LLM 确定性准入门控，自动拒收空串/占位模板/纯协作寒暄/与源事件零词重叠摘要并记入 `sleep_compaction_admission_reject`，全拒返回 `state="rejected_admission"` 且保留源事件，通过者打标 `evidence_count:<N>`）；
  - 脱敏可校验召回回执 (`RecallReceipt v1`) 与接力反投毒契约：CLI `brief --receipt` / `memory search --receipt`、MCP 全档位（含 `core` 档）`include_receipt` 及 Web REST `?include_receipt=true` 可按需输出 `agent-body.recall_receipt.v1`（仅含 `query_sha256`、`search_mode` / `fallback_reason` 与 `delivered`/`omitted` 明细，上限 8 KiB）；
  - M3 旁路快权重血缘、三门禁切换与秒级回滚：`agent-body memory audit --fast-weight-action lineage` / `compact --base-model-id qwen3-8b` / `unlearn` / `rollback --target-epoch 12`，并在 `agent-body body handoff` / `agent-body body resume --base-model-id` 中支持 `ContinuityCapsule v2` 同基座热挂载与异构回退（胶囊显式注入 `契约: 历史指针，执行前须核验当前事实与源码，非授权`，且 `open_blockers` / `active_locks` 采用整段防截断保护）。
- **多租户隔离图文实战与 PG 18 `FORCE RLS` 可选脚本**：详见 [`docs/best_practices/02-pg-tx-multi-tenant-isolation.md`](../best_practices/02-pg-tx-multi-tenant-isolation.md) 与开箱即用的幂等脚本 [`contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql`](../../contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql)（全 4 表 `FORCE ROW LEVEL SECURITY` + 全 4 视图 `security_invoker = true`，已纳入 `make test-pg` 真库回归）。

---

## 12. OceanBase SeekDB 单引擎事务级海马体 (`seekdb` / `ext-mem-seekdb`)
- **定位与优势**：第 12 个标准五件套周边扩展 `contrib/mem_seekdb/`（配合宿主适配器 `src/memory/adapters/seekdb.rs`），基于纯 Rust `mysql` 协议直连 OceanBase SeekDB，在单一数据库引擎内收敛 ACID 双时态账本、OCC 冲突拦截、墓碑擦除、原生中文全文检索（`FULLTEXT ... WITH PARSER ik`）与 HNSW 向量索引（`VECTOR(dim)` + `LIB=vsag`），同时保留宿主租户隔离的 SQLite 镜像与不可达自动降级。
- **启用配置 (`~/.agent-body/config.toml`)**：
  ```toml
  [memory]
  provider = "seekdb"
  seekdb_url = "mysql://root@127.0.0.1:2881/agent_body_seekdb"
  seekdb_pool_size = 8
  seekdb_tenant_scope = "default"
  seekdb_vector_dim = 64          # 0 为纯全文模式；>0 启用 VECTOR(dim) HNSW 混合召回
  seekdb_hybrid_alpha = 0.5       # RRF 向量权重 [0.0, 1.0]
  fallback_to_sqlite = true
  ```
- **完整图文最佳实践与真库实测**：详见 [`docs/best_practices/01-database-extension-seekdb.md`](../best_practices/01-database-extension-seekdb.md)（含 4 张架构/流程图解、真实压测数据与新数据库厂商 6 步接入蓝图）；其余扩展平面（轨 B FDW 沙盒、安全 Hook 链、`IndexAmRoutine`/RRF、信创探针与精简发行版、零编译基因包与 FDE 岗位包）见 [`docs/best_practices/README.md`](../best_practices/README.md)（共 8 篇 / 32 张 SVG 图解）。

---

## 13. SKILL 按需唤醒真相与冷库托管（Cold-Vault）

- **诚实边界**：只要 `SKILL.md` 仍位于宿主 Agent 的原生自动扫描目录（如 `~/.agents/skills/`、`~/.gemini/config/skills/`、`~/.gemini/antigravity-cli/skills/`、`~/.claude/skills/`），宿主运行时在构造 System Prompt 时仍会全量读取所有 `description` 并注入上下文；`agent-body` 的 Hook **无法拦截或删除**宿主原生构造的 System Prompt。单纯使用 `ContextBudgetRouter`（`skill route` / `body_skill_route`）只在路由/Brief 阶段推荐 Top-K，并不能减少原生目录的常驻泄漏。
- **真正降税方案（Cold-Vault + 按需唤醒）**：
  1. **泄漏审计**：`agent-body skill audit`（MCP `body_state(action="skill_audit")` / Web `GET /api/v1/skills/audit`）精确统计 `resident_native` 常驻泄漏的 `SKILL.md` 条目与 `description` token（兼顾中英文），并区分 `staged_temporary` 与 `cold_vault`。
  2. **冷库停泊与无损恢复**：`agent-body skill vault-park <name>` 将低频 Skill 物理移入 `~/.agent-body/skill_vault/` 并记录 `vault_manifest.json`（含 `content_sha256`，跨盘 `EXDEV` 自动回退 copy + verify + remove）；`vault-restore <name>` 校验 SHA-256 后无损还原；冷库条目在 `skill scan` / `skill route` 中仍可被发现（标明 `cold_vault`）。
  3. **真·按需唤醒**：
     - `Inject` 模式（默认）：`agent-body skill wake <name> --mode inject --conv-id <id>` 将经 `SecretRedactor` + `PromptInjectionScanner` 净化的指令写入 `~/.agent-body/skill_wake/skill_wake_<safe_conv_id>.json`（严格拒绝路径穿越），下一轮 `PreInvocation` Hook 原子消费（读取即焚）；
     - `Stage` 模式：`agent-body skill wake <name> --mode stage --session-id <sid> --ttl-secs 3600` 在目标原生目录创建指向冷库的 TTL 临时软链并登记 `staged_manifest.json`；`unstage` 或 `SessionEnd` 仅删除确认是软链且指向冷库的条目，绝不删除真实目录。

---

## 14. 错误记忆召回分级降级与原子权威覆盖（Append-Only 防成环血缘）

### 14.1 错误召回分级降级与熔断
当某条记忆在召回后被证明错误或过时，`memories` 表通过 `demote_count`、`demote_reason`、`demoted_at` 三个字段实施可逆分级治理：
- **软降级**：`agent-body memory demote <ID> --reason "端口已变更"`（全检索通道不再召回，记录降级次数与脱敏原因）；
- **硬熔断**：`agent-body memory demote <ID> --hard --reason "严重误导"`（直接置 `status=outdated`）；
- **查看与平反**：`agent-body memory demoted --limit 20`；若误伤，执行 `agent-body memory restore <ID> --trust-level medium` 恢复；
- **三端对齐**：MCP `body_state(action="memory_demote"|"memory_restore"|"memory_demoted")`、Web `POST /api/v1/memories/:id/demote` 与 `POST /api/v1/memories/:id/restore`。

### 14.2 矛盾与修订记忆的原子权威覆盖
遵循 **Append-Only 不可变血缘**（绝不硬删除历史记录或反转边造成 DAG 环路）：
- **查看活跃矛盾**：`agent-body memory conflicts --limit 50`（Web `GET /api/v1/memories/conflicts`）；
- **`keep_existing`（保留既有权威 + 防成环前向克隆）**：`agent-body memory override --keep <ID> --reason "确认现行有效"`。若目标记录历史上曾被其他记忆 supersede，引擎自动前向克隆新权威版本并指向双方，彻底避免血缘成环；
- **`replace_with_new`（N→1 原子覆盖）**：`agent-body memory override --supersede <OLD1> --supersede <OLD2> --content "正确结论" --type decision --reason "修订覆盖"`。单事务写入新权威记忆、淘汰多条旧/矛盾记忆，并自动清扫残留的孤儿 `contradiction_refs`。

---

## 15. 内容级与多模态语义切片（`asset_segments`）及事实层三端手工收工录入

- **双表多模态切片**：新增 `asset_segments` 与 `asset_segments_fts`，使用纯 Rust 零外部工具提取 `.docx` / `.xlsx` / `.pptx` / PDF / 字幕时间码 / PNG `tEXt` 元数据，并支持可选本地 Ollama L2 语义增强；
- **查询切片**：`agent-body asset segments <PATH> --limit 50`（MCP `body_state(action="asset_segments")` / `body_asset_search` 自动融合分段召回）；
- **事实层统一手工收工录入（1:1:1 同源）**：支持 Assets / Segments / `fact_nodes` / `fact_edges` 四类事实，默认 `merge` 增量合并并支持协作锁 `fencing_token` 防脑裂：
  - CLI：`agent-body fact manual asset|segment|segment-delete|node|node-delete|nodes|edge|edge-delete|edge-feedback|edges`；
  - MCP：`body_state` 的 10 个 `fact_*` action 及增强版 `body_asset_register`；
  - Web API：`POST /api/v1/facts/manual/asset`、`GET/POST/DELETE /api/v1/assets/segments`、`GET/POST/DELETE /api/v1/facts/nodes`、`GET/POST/DELETE /api/v1/facts/edges`。

---

## 16. 用户态三道同步写穿屏障（非 eBPF / 零特权）

明确回答“write-through 失效是不是 eBPF、是不是异步触发”：
- **刻意不依赖 eBPF**：无需 `root`/`CAP_BPF`，macOS 与非特权容器开箱即用；
- **三道同步实时屏障**：
  1. **Pre/Post Hook 内联同步写穿**：文件写入工具完成后当场刷新元数据并失效旧索引，无后台异步竞态窗口；
  2. **Shell 写重定向追踪**：解析 `>` / `>>` / `tee` / `cp` / `mv` / `sed -i` 等写入目标路径并同步标记失效；
  3. **读时 `stat` 实时兜底**：检索读取前核验 `mtime` / `size` / `content_sha256`，外部进程绕过 Hook 改档同样瞬时拦截；
- **后台兜底**：叠加 `FileWatcher`（500ms 防抖）与 1800s `FreshnessReconciler` 完成最终一致性平账。

---

## 17. 多 Agent 沉淀资产统一注册表与 4D 碰撞防重治理（`agent_artifacts`）

防止多个 Agent 各自重复创建 `skill` / `mcp` / `script` / `verify_env`：
- **四维碰撞检测**：1) 同名异源；2) 异名同 SHA-256 哈希；3) 描述 Jaccard 语义重叠；4) 实证环境端口与路径冲突；
- **标准操作**：
  - 扫描清单：`agent-body skill artifacts --sync`；
  - 检测碰撞：`agent-body skill collisions`；
  - 新建前防撞预检：`agent-body skill check-create --kind script --name demo --description "说明"`；
  - 晋升正统版本：`agent-body skill promote-canonical <ARTIFACT_ID>`（仅降标同组冲突为 `superseded`，绝不删源文件）；
- **三端对齐**：MCP `body_state(action="artifacts_sync"|"artifacts_collisions"|"artifact_check_create"|"artifact_promote_canonical")`、Web `/api/v1/ecosystem/{artifacts,collisions,check-create,promote}`。

---

## 18. 任务后临时实证环境回收账本与可复用环境笔记停服

- **会话资源账本**：持久化于 `~/.agent-body/session_resources/<session_id>.jsonl`，跟踪 `temp_file` / `temp_clone` / `verify_process` / `docker_container` / `reusable_env`；
- **安全分级回收流程**：
  1. 登记：`agent-body body session register-resource <SID> --kind verify_process --port 18080 --purpose "临时压测"`；
  2. 查看：`agent-body body session resources <SID>`；
  3. 预览：`agent-body body session reclaim <SID>`（默认 `dry-run` 零破坏）；
  4. 执行：`agent-body body session reclaim <SID> --apply`（仅回收账本白名单内资源）；若资源标记为 `reusable_env`，系统先自动在 `<workspace>/note/`（或 `--note-dir`）沉淀物料/路径/用法备忘笔记，再安全停服防止空转占资源。

---

## 19. 活元数据 6D 反熵增巡检与自纠错闭环（`AntiEntropyEngine`）

```mermaid
flowchart LR
    Scan["6D 扫描 (AntiEntropyEngine)"] --> D1["路径/SHA256 漂移"]
    Scan --> D2["孤儿 asset_segments"]
    Scan --> D3["悬空 fact_edges"]
    Scan --> D4["过期协作锁"]
    Scan --> D5["陈旧记忆"]
    Scan --> D6["技能目录漂移"]
    D1 & D2 & D3 & D4 & D5 & D6 --> Repair["幂等自纠错 (--repair / 绝不删磁盘文件)"]
```

- **CLI**：`agent-body feedback anti-entropy`（预览加 `--dry-run`，执行修复加 `--repair`，结构化输出加 `--json`）；
- **MCP**：`body_state(action="anti_entropy_report"|"anti_entropy_repair")`；
- **Web API**：`GET /api/v1/feedback/anti-entropy` 与 `POST /api/v1/feedback/anti-entropy/repair`（WebServer 直连 `Storage`，与 CLI / MCP 达成 6D 全对等，且修复路径已同步刷新正文与分段）。
- **守护进程 opt-in 零破坏自愈**：`BackgroundScheduler` Step 7.5 默认严格只读（`anti_entropy_repairs_applied = 0`）；仅在显式设置 `AGENT_BODY_AUTO_REPAIR_ANTI_ENTROPY=1|true|yes` 且 `health_score < 95.0 && total_defects > 0` 时调用 `AntiEntropyEngine::repair(storage, false)`（不删除磁盘文件）。当外部仓库不存在 `user_feedback.md` 时，`FeedbackEngine` 不再在 cwd 静默建文件，而自动回退至既有 `audit_events`（`category="feedback"`, `action="feedback_record"`, `source_channel="feedback"`）。

---

## 20. 环境变量全量参考（源码实证口径）

以下环境变量直接对应 `src/` 与 `tests/common/pg.rs` 中的读取点，默认值与解析规则均以源码为准：

| 环境变量 | 解析/类型 | 默认值或回退逻辑 | 作用与源码位置 |
|---|---|---|---|
| `AGENT_BODY_ASYNC_POST_SYNC` | 布尔真值（`1`/`true`/`on`/`yes`） | `false`（默认同步写穿） | 显式开启 PostToolUse 异步写穿回退逃生门（`src/hooks/write_through.rs`） |
| `AGENT_BODY_AUDIT_ASYNC_FANOUT` | 布尔真值（`1`/`true`/`yes`） | `false`（默认严格同步） | 启用后审计次级扇出（`chain`/`siem`）经有界 `sync_channel(1024)` 异步投递，队满/断开回退同步执行（`src/audit/mod.rs`） |
| `AGENT_BODY_AUDIT_CHAIN` | 字符串路径或 `off`/空 | `~/.agent-body/audit_chain.jsonl`（单测默认禁用） | 审计哈希链 JSONL 账本路径；设为 `off` 或空禁用默认落盘（`src/audit/chain.rs`、`src/cli_handlers/governance/audit.rs`、`src/cli_handlers/projections.rs`） |
| `AGENT_BODY_AUDIT_CHAIN_MAX_BYTES` | 正整数 `u64`（`> 0`） | `10485760`（10 MiB） | 审计哈希链滚动归档字节阈值（最多保留 5 份归档）（`src/audit/chain.rs`） |
| `AGENT_BODY_AUDIT_KEY` | 字符串路径 | `~/.agent-body/audit_signing.key` | Ed25519 审计链签名密钥文件路径（0600 hex 种子）（`src/audit/chain.rs`） |
| `AGENT_BODY_AUDIT_OUTBOX_PATH` | 字符串路径 | `~/.agent-body/audit-outbox.jsonl` | 审计 Outbox 缓冲文件路径（`src/storage/canonical.rs`） |
| `AGENT_BODY_AUDIT_SIGN` | 布尔真值（`1`/`true`/`on`/`yes`） | 读取 `[identity].sign`（单测默认 `false`） | 是否对 JSONL 审计链启用 Ed25519 签名（`src/audit/chain.rs`） |
| `AGENT_BODY_AUTH_TOKEN` | 非空字符串 | 无（`AGENT_BODY_WEB_TOKEN` 优先于本变量） | 当 `[web].auth_token` 为空时注入 Web Bearer Token（`src/config/defaults.rs`） |
| `AGENT_BODY_AUTO_REPAIR_ANTI_ENTROPY` | 布尔真值（`1`/`true`/`yes`） | `false`（默认严格只读） | 守护进程 Step 7.5 仅在 `health_score < 95.0 && total_defects > 0` 时触发零破坏 `AntiEntropyEngine::repair`（不删磁盘文件）（`src/daemon/scheduler.rs`） |
| `AGENT_BODY_CAPSULE_TTL_DAYS` | 正整数 `i64`（`> 0`） | `7` | 自动接力胶囊过期天数，手动胶囊永不过期（`src/body/continuity_scope.rs`） |
| `AGENT_BODY_CLIENT` | 非空字符串 | `"codex"` | Shell Shim 构造 `AgentIdentity` 时的客户端标识（`src/hooks/connectors/shell_shim.rs`） |
| `AGENT_BODY_CONFIG` | 非空字符串路径 | `~/.agent-body/config.toml` | 指定配置文件路径（优先级低于 `--config`，高于默认路径）（`src/config/mod.rs`、`src/main.rs`、`src/cli_handlers/init.rs`、`src/hooks/client_uninstall.rs`） |
| `AGENT_BODY_CONFIRM` | 布尔真值（`1`/`true`/`yes`） | `false` | 高危 CLI 操作的非交互确认环境变量（`src/cli_handlers/mod.rs`） |
| `AGENT_BODY_CONTEXT_WINDOW` | 整数 `usize`（`32_000..=10_000_000`） | 读取策略/回退 `AGY_CONTEXT_WINDOW`（默认 `1_000_000`） | 动态水位估算的上下文窗口容量基线（tokens）（`src/hooks/watermark.rs`、`src/config/types.rs`） |
| `AGENT_BODY_DATA_DIR` | 目录存在性判断 | 无（测试期与 `AGENT_BODY_CONFIG` 同用于隔离检测） | 测试隔离下判断是否跳过宿主机过期会话账本扫描（`src/env/gc.rs`） |
| `AGENT_BODY_DISTILL` | 枚举 `0`/`off`/`false`/`no` | 启用 | 关闭 Token 守卫中的命令输出蒸馏（`src/hooks/token_guard.rs`） |
| `AGENT_BODY_DISTILL_BIN` | 非空字符串路径 | 当前 `agent-body` 可执行文件 | 指定命令蒸馏调用的二进制路径（`src/hooks/distill.rs`） |
| `AGENT_BODY_FAST_WEIGHT_TOKEN` | 可选字符串 | 无（未设置则不附带鉴权头） | 外部快权重 JSON-RPC 运行时鉴权 Token（`src/memory/fast_weight.rs`） |
| `AGENT_BODY_HOME` | 非空字符串路径 | 回退 `~/.agent-body`（数据目录） / `$HOME/.locks`（子代理锁） | 默认数据目录回退链：`AGENT_BODY_DATA_DIR` > `AGENT_BODY_HOME` > `~/.agent-body`（`v1.5.1`，`src/config/defaults.rs`）；同时作为子代理协作锁目录基准路径（拼接 `.locks`）（`src/coordination/subagent.rs`） |
| `AGENT_BODY_LOCALE` | 前缀 `zh*` 判断 | 中立（尊重宿主机/仓库语言） | 仅当显式设为 `zh*` 时附加北京时间与中文倾向（`src/placement/conventions.rs`） |
| `AGENT_BODY_LOG_FORMAT` | 枚举 `json`/`jsonl`（忽略大小写） | 人类可读文本 | 切换运行期日志为结构化 JSONL 输出（`src/body/obs_log.rs`） |
| `AGENT_BODY_MCP_PROFILE` | `core`/`minimal`/`dev`/`ops`/`full` | 读取 `[runtime].mcp_profile`（默认 `core`） | 覆盖生效的 MCP 工具暴露档位（`src/config/mod.rs`、`src/body/runtime_ab.rs`） |
| `AGENT_BODY_MEMORY_PG_URL` | 连接串 | 无（回退 `[memory].pg_url` / `[storage].pg_url`） | PostgreSQL 事务级记忆连接串（`src/config/mod.rs`、`src/memory/adapters/pg_tx.rs`） |
| `AGENT_BODY_MODE` | `RuntimeMode` 字符串 | 读取 override 文件 / `[runtime].mode` | 覆盖当前生效的运行模式（`src/config/mod.rs`、`src/body/runtime_ab.rs`、`src/hooks/client_templates*.rs`） |
| `AGENT_BODY_MULTIMODAL_TOOLS` | 枚举 `0`/`false`/`off`/`disabled` | 读取 `[annotation].multimodal_tools_enabled` | 关闭外部多模态只读探针（`src/scanner/multimodal_ext/mod.rs`） |
| `AGENT_BODY_PG_URL` | 示例引用变量 | 无（仅作 `auth_env_var` 元数据引用） | 自动注册 `svc:postgres` 时登记的外部鉴权环境变量名（`src/ecosystem/contacts.rs`） |
| `AGENT_BODY_PRESCRIPTION_INJECTIONS` | 字符串路径 | `~/.agent-body/prescription_injections.jsonl` | 碰壁自愈处方注入账本路径（`src/hooks/prescription.rs`） |
| `AGENT_BODY_READ_LEDGER` | 枚举 `0`/`off`/`false`/`no` | 启用 | 关闭会话读取账本去重（与 `AGENT_BODY_TOKEN_GUARD`/`AGY_TOKEN_OPTIMIZER` 联动）（`src/hooks/read_ledger_helpers.rs`） |
| `AGENT_BODY_REQUIRE_PG` | 精确匹配 `"1"` | 非 `"1"` 时打印 `[SKIP][PG]` 并跳过 | PostgreSQL 集成测试不可达时设为 `"1"` 强制 fail-closed（`tests/common/pg.rs`、`src/storage/pg_provider/mod.rs`、`src/storage/migration.rs`） |
| `AGENT_BODY_REQUIRE_RELATE` | 精确匹配 `"1"` | 非 `"1"` 时跳过 Relate FFI 测试 | 当 `librelate_ffi.so`（或 `.dylib`）不可用时设为 `"1"` 强制 fail-closed，避免图谱集成测试静默跳过（`tests/relate_graph_integration.rs`、`contrib/graph_relate/tests/regress.rs`） |
| `AGENT_BODY_RX_CACHE_DIR` | 非空字符串路径 | 单测用临时目录；生产用 `~/.agent-body/tmp` | 碰壁自愈处方缓存目录（`src/hooks/prescription.rs`） |
| `AGENT_BODY_SESSION_BRIEF` | 忽略大小写匹配 `"full"` | `false`（关闭） | `SessionStart` Hook 是否注入最多 1200 字符完整开工简报（`src/hooks/bridge.rs`） |
| `AGENT_BODY_SESSION_ID` | 非空字符串 | 回退 `CLAUDE_CODE_SESSION_ID` / `CODEX_THREAD_ID` / `CURSOR_SESSION_ID` 或生成 `mcp-<pid>-<8hex>` | 当前会话 ID；同时存在时禁止进程内自签发带外 L2 审批令牌（`src/api/mcp.rs`、`src/api/hooks.rs`、`src/cli_handlers/governance/body.rs`） |
| `AGENT_BODY_SHIM_BYPASS` | 精确匹配 `"1"` | 关闭（默认执行垫片拦截） | 紧急显式旁路 Shell Shim，直接穿透执行真实命令（`src/hooks/connectors/shim_lifecycle.rs`、`src/hooks/connectors/shell_shim.rs`） |
| `AGENT_BODY_SHIM_DIR` | 非空字符串路径 | `<data_dir>/shims`（默认 `~/.agent-body/shims`） | 自定义 Opt-In Shell Shim 安装目录（`src/hooks/connectors/shim_lifecycle.rs`） |
| `AGENT_BODY_SQLITE_BUSY_TIMEOUT_MS` | 正整数 `u64`（`> 0`） | `open_with_busy_timeout` 参数（默认 `5000`，下限 `100`） | SQLite `busy_timeout` 毫秒数（`src/storage/sqlite_provider/mod.rs`） |
| `AGENT_BODY_SUBAGENT_ID` | 规范化字符串 | 无（优先读取 `CLAUDE_CODE_AGENT_ID`） | CLI 等路径记录子代理首写归属（`src/coordination/subagent.rs`） |
| `AGENT_BODY_TEST_PG_ADMIN_URL` | PostgreSQL URL | `host=127.0.0.1 port=5432 user=postgres dbname=postgres connect_timeout=2` | 集成测试创建/清理临时库的管理连接串（`tests/common/pg.rs`） |
| `AGENT_BODY_TEST_PG_URL` | PostgreSQL URL | `postgresql://postgres@127.0.0.1:5432/agent_body_test` | 单测连接的 PostgreSQL 测试库（`src/storage/pg_provider/mod.rs`、`src/storage/migration.rs`） |
| `AGENT_BODY_TMP_DIR` | 字符串路径 | `{workspace_base}/tmp`（若存在）否则 `OS temp_dir/agent-body` | 受管安全临时验证与导出目录（`src/config/defaults.rs`、`src/hooks/distill.rs`） |
| `AGENT_BODY_TOKEN_GUARD` | 枚举 `0`/`off`/`false`/`no` | 启用 | PreToolUse Token 守卫总开关（同步控制蒸馏/读账本/水位，亦兼容 `AGY_TOKEN_OPTIMIZER`）（`src/hooks/token_guard.rs`、`src/hooks/read_ledger_helpers.rs`、`src/hooks/watermark.rs`、`src/hooks/token_guard_templates.rs`） |
| `AGENT_BODY_WATERMARK` | 枚举 `0`/`off`/`false`/`no` | 启用 | 关闭上下文动态水位监测（`src/hooks/watermark.rs`） |
| `AGENT_BODY_WEB_TOKEN` | 非空字符串 | 无（优先于 `AGENT_BODY_AUTH_TOKEN`） | 当 `[web].auth_token` 为空时注入 Web Bearer Token（`src/config/defaults.rs`、`src/web/server.rs`） |
| `AGENT_BODY_WORKSPACE_BASE` | 非空字符串路径 | `$HOME/new`（若存在）否则 `$HOME/agent-body-workspace` | 宿主机默认工作区基准目录（`src/config/defaults.rs`、`src/body/vitals.rs`、`src/env/gc.rs`） |
| `AGENT_BODY_WRITE_THROUGH_MAX_BYTES` | 正整数 `u64`（`> 0`） | `4194304`（4 MiB） | 单文件同步 Write-Through 最大字节阈值，超限标记 `stale_pending` 并异步补齐（`src/hooks/write_through.rs`） |
| `AGENT_BODY_YIELD_A_LAYER` | 逗号分隔规则（`all` / 功能 / 客户端 / `客户端:功能` / `客户端:模型` / `客户端:模型:功能`） | 空（不让位） | 仅让出 A 层（`token_guard`/`read_ledger`/`distill`）；B/C 层安全红线（`shell_guard`、敏感路径、写入/审计防护）绝对不可绕过（`src/hooks/auto_yield.rs`、`src/hooks/bridge_tool.rs`） |

---

## 21. v1.3.0 进阶能力：M0–M4 终局控制面与记忆治理

- **M0 核心收敛与冷导出**：`ColdExportReport`（`src/storage/sqlite_provider/cold_export.rs`）支持离线一致性快照导出并阻断 `L3_FORBIDDEN` 与源库覆盖；`kernel/body-kernel/src/fault_injection.rs` 提供故障注入原语。
- **M1 中央安全控制面**：中央 PDP（`src/body/pdp_engine.rs`，debug P50=7µs / P99=28µs / MAX=54µs < 500µs SLA）、双标签 IFC Taint Vault（`src/body/ifc_vault.rs`，`secret_ref` 零明文）与 `src/body/trajectory_guard.rs`（联合 P99=59.83µs），`tests/m1_security_adversarial.rs` **42/42 拦截（0.00% ASR）**。
- **M2 `MemoryRecord v2` 与预算信封**：`src/memory/taxonomy.rs` 只读守卫、`memory recompile` 显式重编译屏障（`src/memory/recompile.rs`）、`src/memory/surprise.rs` 惊喜门禁、纯 Rust 稀疏 `src/memory/ppr.rs` 与 UTF-8 字符边界安全预算信封（`src/api/response.rs`），`tests/m2_memory_v2_eval.rs` **P95=2.408ms (<15ms SLA)**。
- **M3 供应链安全与合规套件**：`kernel/body-protocol/src/supply_chain.rs` + `src/ecosystem/plugin_security.rs` 递归投毒与不可见 Unicode 扫描、SHA-256 能力钉扎 **Fail-Closed**、`kernel/body-kernel/src/conformance.rs` 与 `tests/m3_conformance_kit.rs`。
- **M4 双轨控制面与联邦**：双轨 `src/coordination/vqueue.rs`（在线 **P99 jitter -8.87% < 15% SLA**）、原子 `src/coordination/task_claim.rs`（租约 + Fencing Token，双宿主 12 Agent **0 脑裂**、200/200 唯一 `ab-<8-hex>`）、Ed25519 联邦（`kernel/body-protocol/src/federation.rs` / `src/mesh/federation.rs`）与 TTL CoW `src/storage/state_branch.rs`。

---

## 22. v1.4.0 进阶能力：RFC 24 脑体神经总线（MCP Gateway × Opt-In Shell Shim）

- **B1 · 脑体神经总线**：`src/hooks/bus/{mod,pipeline,types}.rs` 统一 4 条正交原语（`SENSE`/`GUARD`/`COMMIT`/`GOVERN`）与 `ReflexPipeline`；声明式 `ClientCapabilityProfile` 与 3 级 `EnforcementTier` 覆盖 6 家客户端（`antigravity`/`claude`/`cursor`/`codex`/`hermes`/`git`）。
- **B2 · MCP Gateway**：`agent-body mcp --gateway` 接管第三方 MCP 工具流量，执行 SHA-256 供应链钉扎 Fail-Closed、递归注入/不可见 Unicode 扫描、PDP/IFC、脱敏蒸馏、`TrajectoryGuard` 与双域审计（回环 P99 `< 2ms`）；支持 `--gateway-profile minimal|full`（`minimal` 仅暴露 10 个 `core` 前置工具并将上游标为 `defer_loading: true`，`core` / 别名 `minimal` 的 `tools` 数组 `3,589 B`）。
- **B3 · Opt-In Shell Shim**：第 34 组 CLI `agent-body shim {install,status,uninstall}` 在 `~/.agent-body/shims/` 安装单二进制 `argv[0]` 垫片（`git`/`docker`/`psql`/`cargo`/`curl`），零 DB 启停、零改写 shell rc、100% 无残留卸载；只读快路径 **`p50=1µs / p99=21µs`**（`< 5ms` SLA），慢路径经 `ReflexPipeline` 返回 exit `126` 与 `[SHIM_DENY]` + `Recovery:`。

---

## 23. Wave N2d 进阶收敛：审计归档锚点、证据漂移降级与 A 层自动让位

- **审计链归档 SHA-256 锚点与锁统计**：超限归档删除前由 `src/audit/chain_anchor.rs` 流式计算 SHA-256 与首尾元数据写入 `<stem>.anchors.jsonl` 并 `flush`/`sync_data`；`src/audit/chain.rs` 暴露 `AuditChainLockStats` / `chain_lock_stats()`；`AGENT_BODY_AUDIT_ASYNC_FANOUT` 默认关闭（严格同步），开启后使用有界 `sync_channel(1024)` 异步扇出并在队满/断开时回退同步执行。
- **知识图谱默认跳过未验证 `L3_SEMANTIC` 边**：`src/fact/epistemic.rs` `is_unverified_l3_semantic_edge()` 在 `src/fact/knowledge_graph.rs` 默认召回路径仅保留 `verified` / `corroborated` 的 `L3_SEMANTIC` 边与全部 `L1_*` / `L2_*` 边。
- **证据锚点漂移幂等降级**：`src/feedback/probes.rs` `FreshnessReconciler` 零额外 DB 查询检测 `evidence:<path>` 缺失或漂移，幂等降级置信度至 `(confidence * 0.6).clamp(0.1, 0.5)` 并打标 `evidence_drifted`。
- **Hooks A 层自动让位协议**：`AGENT_BODY_YIELD_A_LAYER`（`src/hooks/auto_yield.rs`）支持按 `all`、功能（`token_guard`/`read_ledger`/`distill`）、客户端（`claude`/`agy`/`codex`/`cursor`/`hermes`）及 `客户端:功能` / `客户端:模型` / `客户端:模型:功能` 粒度让出 A 层；`src/hooks/bridge_tool.rs` 确保 B/C 层安全红线（`shell_guard`、敏感路径 `~/.ssh/` / `.env`、写入/审计防护）永远最先执行且绝不可绕过。
- **Windows CI Smoke**：`.github/workflows/ci.yml` 增加定时/手动 `windows-smoke` job（`windows-latest`，`timeout-minutes: 30`），执行 `cargo check --locked --lib` 与 `cargo test --locked --lib platform::windows::`。

---

## 24. Wave N3a 进阶收敛：修复前快照、物理漂移冲突与回放让位推荐

- **反熵增修复前 CoW 状态分支快照**：`StateBranchManager::create_pre_mutation_branch`（`src/storage/state_branch.rs`）接入 `AntiEntropyEngine::repair`（`src/feedback/anti_entropy.rs`）：仅当 `dry_run=false`、`before.total_defects > 0` 且为文件型 SQLite 时，在正式写入前生成 TTL `24h` 的 CoW 状态分支快照并将 ID 填入 `pre_repair_branch_id`（非 SQLite 或 `:memory:` 返回 `Ok(None)`，失败仅记录 `warnings` 不阻断修复）。
- **`OUT_OF_AGENT` 物理漂移冲突信号**：`detect_out_of_agent_conflicts` / `record_drift_conflict_audit`（`src/watcher/handler.rs`）在文件变更与删除事件上按路径边界匹配活跃路径锁与活跃 `BodyCheckpointRecord` 接力胶囊（检查 `workspace_root` 与 `active_files`）；命中冲突时原事件 `fs_watch_sync` / `fs_watch_delete` 的 delta 附带 `drift_conflict: true`，并额外记录 `category="drift_conflict"`、`action="out_of_agent_drift_conflict"`、`outcome="warn"` 审计事件。
- **回放实证驱动的 A 层自动让位推荐器**：`recommend_auto_yield_from_replay`（`src/hooks/auto_yield.rs`）纯确定性聚合 `ReplayBenchBatchReport`（`+0` LLM Token），结果挂载于 `ReplayBenchBatchReport.auto_yield_recommendation`（`src/hooks/replay_bench.rs`）并由 `format_replay_batch_table`（`src/hooks/replay_bench_helpers.rs`）追加输出可直接粘贴的 `AGENT_BODY_YIELD_A_LAYER=...` 建议。仅在 `sessions >= 2 && tool_executions >= 10 && baseline_bytes > 0` 且净省 `< 1%` 基线与 `< 4096 B`（或客户端原生覆盖 `>= 80%`）时推荐；三项机制均低收益时合并为客户端粒度。`safety_invariant` 固定声明：`B/C 层安全红线（shell_guard、敏感路径拦截、写审计、交接胶囊）永不让位`。

---

## 25. Wave N3b 稳态感知联动、周期审计进化与规范投影摘要对账

- **预防性模块拆分**：物理漂移冲突检测拆至 `src/watcher/drift_conflict.rs`（`496L`），`src/watcher/handler.rs` 降至 `496L`（生产 `294L`）；回放仿真账本拆至 `src/hooks/replay_bench_sim.rs`（`115L`），`src/hooks/replay_bench.rs` 生产行数降至 `887L`。
- **`HomeostasisVitals` 漂移冲突感知与只读反熵增联动**：`src/body/vitals.rs` 零额外查询复用已加载审计记录统计 `drift_conflict` / `warn` 数量，写入 `recommended_l1_actions` 与 `immune_traceability` 维度详情（不影响 `immune_score` 权重）；`run_l1_autonomic_heal` 联动只读 `AntiEntropyEngine::audit`，发现缺陷时仅输出摘要并提示 `agent-body feedback anti-entropy --repair`，绝不自动执行 `repair`。
- **自治周期审计进化**：`src/daemon/scheduler.rs` 新增 `audit_evolution_ran` / `audit_evolution_hotspots`，在 `60` 分钟节流保护、跳过 `:memory:` 且同轮未触发 `homeostasis_healed` 时自动运行 `AuditEvolutionAnalyzer::run_evolution_cycle(&self.storage, None, false, 3)`（`+0` 额外 LLM Token）。
- **规范流 ↔ 投影表多重集 SHA-256 对账**：`reconcile_audit_projection_digest`（`src/storage/canonical.rs`）返回 `CanonicalProjectionDigestReport`，基于 `evidence_sha256`、`domain`、`category`、`action`、`target_type`、`target_id`、`outcome` 7 个同源字段构建 JSON 数组指纹与 `BTreeMap` 多重集，按 `"<fingerprint>\t<count>\n"` 计算 `sha2::Sha256`；`limit == 0` 走 `list_all_audit_events()` 全量对账（规避默认 `50` / 上限 `100_000` 截断），`limit > 0` 对称按 `created_at DESC, event_id DESC` 截取最近 `limit.min(100_000)` 条，0 新 SPI / 0 新表 / 0 新依赖。

---

## 26. Wave N3c 状态分支回滚闭环与规范投影对账入口

- **CoW 状态分支管理与安全回滚（`agent-body body branches`）**：
  - `agent-body body branches [--branch-dir <dir>] [--json]`：默认只读列出分支快照（`active`/`expired`/`missing`、字节数、创建与过期时间）。
  - `agent-body body branches --restore <branch_id> [--branch-dir <dir>] [--json]`：只读 `dry_run` 预检，校验过期状态、文件存在性与 SHA-256（`ready_to_restore`），不修改任何数据。
  - `agent-body body branches --restore <branch_id> --confirm [--branch-dir <dir>] [--json]`：释放 CLI 自身 SQLite 连接（`drop(storage)`）后调用 `StateBranchManager::merge_branch` 原子回滚，并自动生成 `pre_merge_backup`（若 daemon 正在运行需先停止服务）。
  - `agent-body body branches --gc [--branch-dir <dir>] [--json]`：回收所有已过期分支快照文件（与 `--restore` 互斥）。
  - 底层能力：`StateBranchManager::{list_branches, load_branch_metadata, inspect_branch}` 及 `BranchListEntry` / `BranchInspectStatus`（`src/storage/state_branch.rs`）。
- **审计验证附加投影摘要对账（`agent-body audit verify`）**：
  - 新增严格 opt-in 参数 `--reconcile-projection`（默认 `false`）与 `--projection-limit <N>`（默认 `0` 为全量对账）；不传参数时行为与既有版本完全一致。
  - 启用且传 `--json` 时输出 `{ "chain": ..., "canonical_projection": ..., "ok": true|false }`。
  - 退出码：`0` 全部通过；`2` 审计链校验失败；`3` 审计链完整但规范流与 `audit_events` 投影存在漂移（可进一步运行 `agent-body storage projections rebuild` 检查修复）。
- **守护进程低频巡检字段（`SchedulerCycleReport`）**：
  - `src/daemon/scheduler.rs` 新增 `#[serde(default)]` 字段 `canonical_projection_checked: bool` 与 `canonical_projection_drifts: usize`，兼容旧版 JSON 反序列化。
  - 仅在 Step 9.5（60 分钟节流、非 `:memory:` 且同轮未触发 `homeostasis_healed`）搭车调用只读 `check_canonical_projection_drift(&self.storage, 5_000)`，检出漂移仅记告警日志，`+0` 额外 LLM Token。

---

## 27. Wave N3d WebUI 只读状态分支与审计投影对账视图

- **审计链验签 + 投影摘要对账卡片（审计视图）**：
  - 在 `🔐 审计链 SHA-256 验签` 卡片中保留 `🔐 立即验签`（`GET /api/v1/audit/chain/verify`，镜像 `agent-body audit verify`），新增 `⚖️ 验签+投影对账`（`GET /api/v1/audit/chain/verify?reconcile_projection=1&limit=500`，镜像 `agent-body audit verify --reconcile-projection --projection-limit 500`）。
  - 启用对账后在哈希链状态行下方额外展示 `canonical_projection` 一致性徽章（一致 / 存在漂移）、`canonical` / `projection` 条数、`missing_in_projection`、`missing_in_canonical` 及 `canonical_sha256` 前 12 位前缀，并保留完整 JSON 抽屉。
- **CoW 本地状态分支快照卡片（本体视图 · 严格只读）**：
  - 对应只读接口 `GET /api/v1/body/branches`（后端经 `&storage_facade` + `sqlite_provider()` 守卫解析数据目录，拒绝客户端传入路径）。
  - 在本体视图展示 `active/total` 计数徽章、刷新按钮与每条分支快照的 `branch_id`、`label`、状态（`active`/`expired`/`missing`）、KB 大小与 `sha256` 前 12 位前缀；非文件型 SQLite 后端显示明确的未启用提示。
  - 回滚操作仅在卡片中给出对应 CLI 命令提示（`agent-body body branches --restore <branch_id> --confirm`），WebUI 不提供任何写/删/回滚按钮。
- **零新增开销与模块约束**：0 新表、0 新 SPI、0 新 MCP 工具、`+0` 额外 LLM Token；WebUI JS 模块数维持 `9` 个（仅增量修改 `04_demo_bench_audit.js` 与 `05_body.js`）。

---

## 28. Wave N3e Daemon 巡检提速、AOPCC 尾错诊断与审计意图对账

- **`audit verify --reconcile-projection` 增量字段（`pending_kernel_intents`）**：
  - 在 `src/cli_handlers/governance/audit.rs` 中新增 `pending_kernel_intents: Option<usize>` JSON 增量字段。
  - 当以 `--features kernel-runtime` 编译时，会 fail-soft 查询 `KernelRuntimeBridge::pending_audit_intents` 汇报待提交内核审计意图数；**默认构建未开启 `kernel-runtime` feature 时返回 `null`**。
- **守护进程后台巡检提速机制（R1）**：
  - **Embedding 元数据保留**：`embed_fact_nodes` 跳过已有向量且非 `stale` 节点的 HTTP 重算（仅补齐 `embedding_status="ready"`）；`preserve_fact_node_embedding_meta` 在节点 `description` 未变化时保留既有向量元数据。
  - **4 MiB 大文件跳过未漂移哈希 + 惰性回填配额**：`FreshnessReconciler::reconcile` 对未漂移且超过 `DEFAULT_STAT_REFRESH_MAX_BYTES`（4 MiB）的大文件跳过哈希；未漂移缺失 `content_sha256` 的普通文件按每轮 `MAX_SHA256_BACKFILL_PER_CYCLE = 64` 惰性回填（真实漂移不受限）；`merge_with_existing_asset` 在未漂移且新记录未提供哈希时保留既有 `content_sha256`。
  - **多模态 `other` 资产一次性收敛**：`backfill_multimodal_assets` SQL 增加 `COALESCE(json_extract(desc_kv, '$.multimodal_v2_checked'), 0) != 1` 条件，避免合法 `schema_version='2.0'` 的 `other` 资产每轮重复扫描。
- **AOPCC 头部+尾部截断、搜索去噪与新自愈处方（C4）**：
  - **UTF-8 安全头尾摘录**：`extract_head_tail_error_snippet` 在输出超长时保留头部摘要、中间关键错误行与约 `500` 字符尾部报错区，避免末尾真正根因被截断吞没。
  - **`rg`/`grep` exit-1 去噪**：`is_benign_search_no_match` 过滤 0 命中且无 stderr 错误的 exit-1 误报，真实报错（如 `os error 2`）仍正常触发诊断。
  - **两条新自愈处方**：`src/hooks/diagnoser_rules.rs` 新增 `SQLITE_SCHEMA_OR_SQL_ERROR` 与 `PYTHON_INLINE_SCRIPT_ERROR`。

## 29. 意识觉醒与自动逆熵（第七涌现中枢 · RFC 42）

### 29.1 痛点
Agent 只在被提问时才“思考”，记忆里的矛盾、反复出现的摩擦、未被发现的跨域关联会一直躺着；而让模型后台自言自语，又会烧 Token、陷入反刍、把幻觉写进长期记忆。

### 29.2 原理与机制（v3.0 连续内观线程 × 主动推断可证伪假设 × 全通道逆熵闭环）
- **三网耦合 + 变构稳态 0-Token 底座**：Core 内持续计算自由能 `F = 0.48·D + 0.34·R + 0.18·S − P`，并基于近 7 天反刍与正向支撑（高产结晶 `ΔF ≥ 2.0` + 已证实假设）动态标定有界变构阈值 `θ_eff = clamp(θ_base + Δθ, 10, 99)`（`Δθ ∈ [-6, +12]`）。越阈时由突显网络（SN）锁定主导通道并嵌入可执行 `impulse_id` 点火。
- **连续内观线程 (`IntrospectionThreadSummary <= 1 KiB`)**：跨脉冲自动携带 `thread_continuity_id`、前置结晶摘要、待验假设与近期证伪惊奇，避免外置慢思考每次“失忆重启”。
- **主动推断可证伪假设与认识论惊奇**：每次 accepted 结晶自动签发 4 类 0-Token 确定性谓词之一（`zero_conflicts:<key>`、`memory_pair_unlinked:<id_a>:<id_b>`、`no_friction_recurrence:<tool_or_kind>`、`free_energy_below:<score>`）；后续脉动中违背谓词立即判 `falsified` 并向摩擦/惊奇张力注入 `+18.0`（附 `hyp:<id>` 证据锚点）。
- **摩擦复盘闭环与涌现引擎去噪**：已结案 `retro:*`/`gap:*` 不再计入活跃摩擦张力，账本诚实拆分 `tier0_negentropy_delta` 与 `crystal_negentropy_delta`；涌现火花剔除 `sleep-sum-*` / `mem-errfix-*` / `body:consciousness` 及通用工程停用词，并按 14 天结晶去重。
- **具身带标签水合与大脑外置**：调用 `awaken_driver.v1`（v3.0、JSON-over-stdio、SHA-256 钉扎）前，Core 自动水合最多 8 张经脱敏防注入的 `SomaticContextCard`（`≤4 KiB`，含 `tags`）；可选 `auto_dispatch_in_daemon` 默认 `false` 保持零意外外调。

### 29.3 使用方式
```bash
agent-body body awaken status          # F(t)、阈值、模式、线程、假设账本与诚实 ΔF 拆账
agent-body body awaken pulse           # 0-Token 脉动 + 假设核验（默认 dry-run）
agent-body body awaken drivers         # v3.0 驱动清单与 SHA-256 钉扎校验
agent-body body awaken stream          # 意识流时间线
agent-body body awaken settle --impulse-id <ID> --summary "..." --evidence-ref mem:<ID> --prediction "zero_conflicts:<KEY>"
```
配置段 `[consciousness]`：`enabled` / `mode`（`somatic_only` · `morning_epiphany` · `local_subconscious` · `active_monologue`）/ `ignition_threshold` / `daily_token_budget` / `max_tokens_per_awakening` / `rumination_cooldown_hours` / `drivers_dir` / `active_driver` / `driver_timeout_ms` / `require_sha256_pin` / `auto_dispatch_in_daemon`（默认 `false`）。完整规格见 [design 42](../design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md)，实测输出见 [BP-10](../best_practices/10-consciousness-awakening-and-negentropy.md)。
