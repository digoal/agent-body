# 03 — 全量 CLI 命令行实战字典（CLI Reference）

> **章节目标**: 提供 Agent Body 所有命令行子命令、参数选项、使用场景与真实执行输出的标准参考手册。

---

## 1. CLI 命令总览

```bash
agent-body [OPTIONS] <COMMAND>
```

| 顶级子命令 | 简要说明 | 适用场景 |
|---|---|---|
| `init` | 一键冷启动初始化：持久化 MCP 档位（默认 `core`）、建库、预检与可选客户端 Hook | 首次安装冷启动与快速接入 |
| `uninstall` | 可逆卸载：无损剥离托管区块与客户端 Hook，可选 `--purge-data` 清理状态目录 | 安全退回原样与清理残留 |
| `status` | 查看 Agent 本体自身版本、数据库位置、资产/依赖边/进程统计 | 状态巡检与探活 |
| `tui` | 启动终端 ANSI 实时全景看板 | 终端实时运维观测 |
| `brief` | 一键获取宿主系统硬件、活跃任务、最近资产与记忆简报 | Agent 开工首调 |
| `place` | 咨询对象放置规范建议、列出规则或纠偏自演化学习 | 新建文件/工程防乱放 |
| `asset` | 资产分级扫描录入、手动注册、内容/多模态切片 (`segments`) 与全文/语义检索 | 资产盘点与检索 |
| `env` | 硬件规格、活跃动态任务进程、网络端口防撞检测 | 运维排障、资源防撞 |
| `memory` | 跨会话长期记忆写入、混合 RRF 检索、分级降级熔断 (`demote`/`restore`/`demoted`) 与冲突权威覆盖 (`conflicts`/`override`) | 知识与决策沉淀 |
| `mcp` | 启动标准 JSON-RPC 2.0 stdio MCP 服务端（默认 `core` 10 工具，支持 `dev` 21 / `ops` 23 / `full` 47 工具） | 供 Agent 客户端挂载 |
| `daemon` | 启动常驻后台守护主循环 (实时文件监听 + 60s 进程轮询 + 1800s 深度巡检) | 系统服务守护 |
| `links` | 查询 `L1/L2/L3` 分层加权拓扑、导出 Mermaid、推演爆炸半径、断链修复与 CodeGraph 联动 | 改动代码前影响分析 |
| `changes` | 查看自某个时间点以来的宿主环境变更历史 | 开工前了解环境变动 |
| `close` | 会话完工结算、清理临时测试资产、归档沉淀长期记忆 | 会话结束自洁 |
| `gc` | 安全清理白名单临时目录过期文件与诊断孤儿进程 | 宿主环境自洁 |
| `fact` | 只读查询物理事实图谱；`fact manual` 提供资产/切片/节点/边手工收工录入 | 零幻觉客观事实探查与维护 |
| `storage` | 查看当前存储后端并执行 SQLite/PG/DuckDB 热迁移或分析副本同步 | 多引擎存储管理与迁移 |
| `coordination` | 管理跨 Agent 资源协作锁、等待队列唤醒与 WFG 死锁检测 | 多 Agent 防踩踏协同 |
| `preflight` | 运行时环境与系统依赖完整性预检（支持 `--json`） | 部署前与 CI/CD 校验 |
| `web` | 启动内嵌 Web UI 2.0 昼夜蓝图可视化大屏与 REST/SSE 服务 | 浏览器监控与路演 |
| `hooks` | 触发 AOPCC Pre/Post Hook 门禁（含 `<2ms` 碰壁自愈）与生成客户端钩子 | 客户端工作流集成 |
| `shim` | opt-in 零残留 Shell Shim 边界垫片管理（`install`/`status`/`uninstall`，托管 `git`/`docker`/`psql`/`cargo`/`curl`） | 无原生 Hook 客户端的命令级硬拦截 |
| `distill` | 零 DB 确定性命令输出蒸馏器（保留退出码与失败栈，压缩长日志） | 节省大命令输出 Token |
| `analytics` | 基于 DuckDB 列存统计变更热力图、趋势与 Parquet/CSV 导出 | 宿主时序聚合分析 |
| `mcp-catalog` | 扫描与路由宿主机客户端已纳管 MCP Server（密钥脱敏） | 生态目录管理 |
| `skill` | 扫描与按 Token 预算路由 SKILL；含冷库真唤醒 (`audit`/`vault-park`/`vault-restore`/`wake`/`unstage`)、多 Agent 4D 资产防重 (`artifacts`/`collisions`/`check-create`/`promote-canonical`) 与零编译四槽位基因包治理 (`gene-validate`/`gene-install`/`gene-scorecard`/`gene-crystallize`) | 防止上下文爆炸、多 Agent 防重与领域基因包演进 |
| `service` | 管理外部可用服务通讯录与轻量健康探活 | 外部服务目录治理 |
| `mesh` | 轻量多机联邦 `MeshEnvelope v1.0`：跨机图谱、HMAC 签名对话与沙盒文件投递 | 多机集群联动 |
| `platform` | 跨平台原生探针查看本机硬件、端口与自动化任务 | Linux/macOS/Windows 探测 |
| `demo` | 真引擎路演场景演示、ROI 核算与 47 工具黑白屏对齐自检 | 产品路演与一致性验证 |
| `bench` | 运行 `v4.1` 实证 Benchmark（`W1~W22` / `M1~M6` / `DQ1~DQ12` / `COMP-C1~C4`）与 `PR-01~16` 账本 | 实证效能评测与回归对比 |
| `feedback` | `user_feedback.md` 双向管理、`reconcile` 对账、`P1~P5` 探针与 `anti-entropy` 6D 反熵增巡检修复 | 反馈闭环与自进化体检 |
| `audit` | 双域全链路行为审计 (`IN_AGENT` + `OUT_OF_AGENT`)、DuckDB OLAP 与自进化 | 行为溯源与数据驱动进化 |
| `body` | Agent 本体中枢：`manifest` / `vitals` / `envelope` / `handoff` / `resume` / `heal` / `peers` / `perf-*` / `evolution` / `session` (临时实证资源账本与回收) | 跨大脑连续性、稳态治理、性能诊断、自进化体检与资源回收 |

---

## 2. 详细子命令与实操指南

### 2.1 `status` — 系统状态与统计
- **说明**: 显示当前 Agent 本体的基础运行信息与数据库统计。
- **示例**:
  ```bash
  agent-body status
  ```
- **真实输出**:
  ```text
  ╔═══════════════════════════════════════════════════════╗
  ║      Agent Body (Rust 版) — 系统状态          ║
  ╚═══════════════════════════════════════════════════════╝
  版本:           v1.7.2 (<git-commit>, linux/x86_64)
  数据目录:       "<user_home>/.agent-body"
  数据库文件:     "<user_home>/.agent-body/body.db"
  已纳管资产数:   26091
  依赖关系边数:   6407 条
  放置规范规则:   8 条
  分级扫描策略:   10 条
  当前动态进程:   96 个
  ```
  > 注：刚完成 `agent-body init`、尚未启动 `daemon` 或执行扫描前，`当前动态进程` 会显示为 `0 个`。

---

### 2.2 `brief` — 宿主环境开工简报与乐观直通契约
- **说明**: 聚合硬件、动态进程、资产、长期记忆与 **AOPCC 开工乐观直通租约** (`<= 120 tok`)，默认走 `BriefAssembler` 三位一体组装。
- **参数**:
  - `-q, --query <QUERY>`: 任务查询意图关键词
  - `-s, --session-id <ID>`: 会话 ID（用于召回本会话关键决策）
  - `-b, --budget-tokens <N>`: Token 预算上限（默认 1500）
  - `--receipt`: 在简报末尾附加脱敏可校验召回回执（`agent-body.recall_receipt.v1` Markdown 块，含 `query_sha256`、`search_mode`、`fallback_reason` 与 `delivered`/`omitted` 明细）
  - `--legacy`: 兼容旧版极简动态扫描输出
- **示例**:
  ```bash
  agent-body brief
  agent-body brief --query "PostgreSQL 调优" --budget-tokens 1200 --receipt
  ```

---

### 2.3 `place` — 规范放置建议
提供三大子命令：`suggest`、`rules` 与 `learn`。

#### (1) `place suggest`
- **参数**:
  - `-t, --type <TYPE>`: 对象类型（`project`, `script`, `skill`, `note`, `tmp`, `src`）
  - `-n, --name <NAME>`: 对象名称
  - `-i, --intent <INTENT>`: 对象用途与预期生命周期
  - `-s, --security <LEVEL>`: 保密级别（默认 `internal`，可选 `public`, `confidential`, `secret`）
- **示例**:
  ```bash
  agent-body place suggest --type script --name pg_slowlog_analyzer --intent "分析 PG 慢查询日志"
  ```
- **真实输出**:
  ```text
  ╔═══════════════════════════════════════════════════════╗
  ║             Agent Body 对象放置与路径建议                ║
  ╚═══════════════════════════════════════════════════════╝
  推荐目标路径:   "<user_home>/agent-body-workspace/shared_proj/pg_slowlog_analyzer/"
  命中规范规则:   shared_tools
  规则理由:       长期沉淀的可复用脚本与程序库
  命名建议:       推荐命名格式: {name}/
  冲突状态:       ✅ 路径空闲可用
  伴随开发指引:
    * 建立独立子目录，配备 README.md 与入口脚本，严禁硬编码敏感信息
    * 工程规范: 建议在同目录下配备 README.md 说明用途、依赖库及执行示例。
  ```

#### (2) `place rules`
- **说明**: 查看 Agent 本体内置的 8 大宿主机目录放置规范字典。
- **示例**:
  ```bash
  agent-body place rules
  ```

---

### 2.4 `env` — 系统环境与进程管理
提供 `show`, `processes`, `port` 三大子命令。

#### (1) `env show`
- **说明**: 查看 CPU 核心与型号、总内存/已用内存、磁盘分区容量与可用空间。
- **示例**:
  ```bash
  agent-body env show
  ```
- **真实输出**:
  ```text
  === 系统与硬件规格 ===
  OS:       Linux 13 Debian GNU/Linux
  Kernel:   6.12.107+deb13-amd64
  Host:     digoal-home
  CPU:      8 核心 (Intel(R) Core(TM) i7-8550U CPU @ 1.80GHz)
  Memory:   15642 MB 总量 (已用: 3184 MB, 20.4%)
  Disks:
    - /          总计 232.7 GB / 可用 81.1 GB
    - /boot/efi  总计 1.0 GB / 可用 0.9 GB
  ```

#### (2) `env processes`
- **说明**: 智能过滤内核底噪，列出当前由用户或 Agent 运行的普通动态任务进程。
- **示例**:
  ```bash
  agent-body env processes
  ```

#### (3) `env port <PORT>`（防撞预警）
- **参数**:
  - `<PORT>`: 目标网络端口号（1-65535）
  - `-s, --suggest-count <N>`: 若冲突推荐的空闲端口数（默认 3）
- **示例 1（冲突场景）**:
  ```bash
  agent-body env port 22
  ```
  ```json
  {
    "port": 22,
    "status": "OCCUPIED",
    "conflict": {
      "pid": 957,
      "name": "sshd",
      "command": "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups",
      "owner": "root"
    },
    "recommended_free_ports": [1024, 1025, 1026],
    "advice": "⚠️ 端口 22 已被进程 'sshd' (PID: 957, 用户: root) 占用，命令行: sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups。为避免服务冲突与踩踏，建议改用推荐空闲端口: [1024, 1025, 1026]"
  }
  ```
- **示例 2（空闲场景）**:
  ```bash
  agent-body env port 8999
  ```
  ```json
  {
    "port": 8999,
    "status": "FREE",
    "conflict": null,
    "recommended_free_ports": [],
    "advice": "✅ 端口 8999 处于空闲可用状态，可以安全绑定启动服务。"
  }
  ```

---

### 2.5 `memory` — 跨会话长期记忆
提供 `add`、`search`、`audit`、`digest`、`demote`、`restore`、`demoted`、`conflicts`、`override`、`detail`、`quality`、`boost`、`downweight`、`govern`、`recompile` 共 15 个子命令。

#### (1) `memory add`
- **参数**:
  - `-t, --type <TYPE>`: 类型（`decision`, `task`, `experience`, `preference`, `fact`, `note`）
  - `-c, --content <TEXT>`: 记忆正文
  - `-s, --summary <TEXT>`: 一句话摘要
  - `--fact-key <KEY>`: 可选逻辑事实键（启用 `pg_tx` 时自动触发双时态写穿覆盖旧版）
  - `--evidence-tier <TIER>`: 可选证据分层（`L1_EXPLICIT` / `L2_STRUCTURAL` / `L3_SEMANTIC`）
  - `--expected-epoch <N>`: 可选严格乐观锁 CAS 期望 `tx_epoch`（不匹配即返回 `MVCC_EPOCH_CONFLICT`）
  - `--supersedes <ID>`: 可选轻量修订声明，指定被替代的既有活跃记忆 ID（写 `(memory, new_id) --supersedes--> (memory, old_id)` 边、将旧记忆置为 `outdated`、新版本号 `+1` 且免自身误报矛盾隔离）
  - `--expected-version <N>`: 可选轻量 CAS 期望版本号（配合 `--supersedes` 使用，冲突时返回 `MEMORY_VERSION_CONFLICT`）
  - `--evidence <REF>`: 可重复传入证据引用（如 `memory:<id>` / `asset:<id>` / `file:<path>` / `service:<id>` / `change:<id>` / URL），持久化 `evidence:<ref>` 标签与 `references` 关系边
  - `--expires-at <DATETIME>`: 可选记忆过期时间（RFC3339 或 `YYYY-MM-DD HH:MM:SS`，到期后自动失效）
- **示例**:
  ```bash
  agent-body memory add -c "决定选用 Rust 编写核心守护进程" -s "选型决策" --fact-key "arch:daemon_lang" --evidence-tier L1_EXPLICIT
  agent-body memory add -c "端口统一迁移至 9090" --supersedes mem-old --expected-version 1 --evidence file:src/web/server.rs
  ```

#### (2) `memory search`
- **参数**:
  - `<QUERY>`: 搜索关键词或语义描述
  - `-l, --limit <N>`: 限制返回条数（默认 10）
  - `--hybrid[=true|false]`: 是否启用 Ollama 向量 + FTS5 混合 RRF 检索（默认为 true；关闭请显式传 `--hybrid=false`，不可用空格）
  - `--as-of-epoch <N>`: 可选双时态逻辑纪元时间旅行回放（仅查询 `tx_epoch <= N` 视图）
  - `--include-history`: 是否包含已覆盖的历史双时态事件版本
  - `--receipt`: 在输出末尾附加脱敏可校验召回回执（`agent-body.recall_receipt.v1`，含 `query_sha256`、`search_mode`/`fallback_reason` 与 `omitted` 预算裁剪追踪）
  - **排序说明**: RRF 分数会综合访问计数（`access_count`）热度加权与时间衰减权重，因此连续执行相同查询时，每次命中写回 `access_count` 后分数小幅上升属预期行为（与是否传 `--receipt` 无关）。
- **示例**:
  ```bash
  agent-body memory search "Rust 选型" --hybrid --receipt
  agent-body memory search "pg_port" --as-of-epoch 12 --include-history
  ```
- **真实输出**:
  ```text
  记忆搜索结果 (混合模式 RRF, 共 1 条):
    - [decision] 决定选用 Rust 1.89+ 与 SQLite 编写 Agent Body 核心进程 [RRF: 0.0164] (ID: mem-82ecbb7b-6e9d-4ab2-bf6a-d596561299a6)
  ```

#### (3) `memory digest`
- **说明**: 在当前目录生成人类可读的只读记忆摘要账本 `.agent-body/memory-digest.md`（0 新表 / 0 新 SPI，建议加入 `.gitignore`）。
- **示例**:
  ```bash
  agent-body memory digest
  ```

---

### 2.6 `links` — 关联依赖、分层图谱与爆炸半径
提供 `query`, `graph`, `impact`, `audit`, `repair`, `codegraph`, `relate-status`, `relate-sync`, `relate-query` 九大子命令，支持 **`L1_EXPLICIT` / `L2_STRUCTURAL` / `L3_SEMANTIC`** 多维证据分层有向加权图谱与可选 Relate FFI 嵌入式图库。

#### (1) `links query <ID>`（分层属性图查询）
- **参数**:
  - `-t, --type <TYPE>`: 实体类型（`asset`, `service`, `project`, `tool`, `memory`）
  - `--max-hops <N>`: 属性图谱遍历最大跳数（默认 `2`）
  - `--min-weight <W>`: 最低边权重过滤（`0.0~1.0`，默认 `0.0`）
  - `--include-semantic <true|false>`: 是否包含 `L3_SEMANTIC` 隐式语义边（默认 `true`）
- **示例**:
  ```bash
  agent-body links query -t project project:agent-body --max-hops 2 --min-weight 0.5
  ```

#### (2) `links graph`
- **说明**: 输出 Mermaid 格式的实体拓扑关系图。
- **参数**:
  - `-l, --limit <N>`: 输出边数上限（默认 `20`）
  - `--discover-semantic`: 导出前触发 `L2` 结构上卷与 `L3` 语义关系挖掘
- **示例**:
  ```bash
  agent-body links graph
  agent-body links graph --discover-semantic --limit 30
  ```

#### (3) `links impact <TARGET>`（加权衰减爆炸半径推演）
- **说明**: 融合文件 `links` 与属性图 `fact_edges`，按跳数衰减系数 `0.8^(hop-1)` 与边权重计算影响范围，默认以 `L1+L2` 为强影响基准。
- **参数**:
  - `-m, --max-depth <N>`: 依赖多跳推演最大深度（默认 `3`）
  - `--min-weight <W>`: 最低有效权重阈值（默认 `0.50`）
  - `--include-semantic`: 是否包含 `L3_SEMANTIC` 隐式语义边
- **示例**:
  ```bash
  agent-body links impact ~/workspace/shared_proj/test.py
  agent-body links impact project:agent-body --include-semantic --min-weight 0.35
  ```

#### (4) `links audit`（断链与幽灵依赖体检）
- **说明**: 主动扫描全局依赖拓扑中的断链与悬空引用（目标文件不存在、依赖服务离线），输出健康评分与修复建议。
- **参数**:
  - `--fix`: 自动清理已确认失效的文件依赖死链。
- **示例**:
  ```bash
  agent-body links audit
  agent-body links audit --fix
  ```

#### (5) `links codegraph <PATH> [SYMBOL]`（CodeGraph 宏微联邦联动）
- **说明**: 跨层联动局部工程内的 CodeGraph 代码图。在不传递 SYMBOL 时输出项目代码图概览；传递 SYMBOL 时输出函数/符号级代码调用方列表（包含文件路径与行号）。
- **示例**:
  ```bash
  agent-body links codegraph <workspace>/src/my-repo
  agent-body links codegraph <workspace>/src/my-repo StorageProvider
  ```

#### (6) `links repair`（断链智能修复与重定向推演）
- **说明**: 基于文件名相似度、Git 历史与代码指纹定位已迁移/重命名的断链目标，生成 diff 修复补丁，并支持一键替换修复。
- **参数**:
  - `--apply`: 自动修改源文件并更新关联表。
- **示例**:
  ```bash
  agent-body links repair
  agent-body links repair --apply
  ```

#### (7) `links relate-status / relate-sync / relate-query`（Relate 嵌入式图引擎 FFI）
- **说明**: 探测 Relate 嵌入式图引擎（`librelate_ffi.so`）可用性与图库统计、将主存储资产与关联图谱增量同步至 `graph.rl`，以及执行 openCypher 查询（默认只读护栏）。
- **参数**:
  - `--db <PATH>`: 可选 Relate 图库路径（默认使用配置中的 `graph.rl`）
  - `--lib <PATH>`: 可选显式 `librelate_ffi.so` 路径
  - `relate-query <CYPHER> [--allow-write] [--max-rows 200]`: 执行 openCypher 查询，`--allow-write` 显式允许写操作（默认只读）。
- **示例**:
  ```bash
  agent-body links relate-status
  agent-body links relate-sync
  agent-body links relate-query "MATCH (n) RETURN count(n)" --max-rows 50
  ```

---

### 2.7 `changes` — 宿主环境变更回溯
- **参数**:
  - `-s, --since <TIMESTAMP>`: 起始时间戳（ISO 8601，如 `2026-11-15T00:00:00`）
  - `-l, --limit <N>`: 返回条数（默认 20）
- **示例**:
  ```bash
  agent-body changes
  ```

---

### 2.8 `close` — 会话完工结算与垃圾回收
- **参数**:
  - `<SESSION_ID>`: 当前会话 ID
  - `--clean-temp`: 是否清理 `temp_dir`（默认 `~/agent-body-workspace/tmp`）下临时文件（默认 true）
- **示例**:
  ```bash
  agent-body close session-20261115-demo
  ```
- **真实输出**:
  ```json
  {
    "session_id": "session-20261115-demo",
    "cleaned_files_count": 4,
    "freed_bytes": 9201,
    "cleaned_paths": [
      "~/workspace/tmp/test_truncation.py",
      "~/workspace/tmp/test_zoom.sh",
      "~/workspace/tmp/test_todo_lifecycle.py",
      "~/workspace/tmp/test_atomic.py"
    ],
    "changes_summary": "### 宿主环境变更回溯 (Changes Summary)\n\n> 最近记录数: `0`\n\n*(期间环境平稳，未检测到任何资产或服务变动)*\n",
    "saved_memory_id": "mem-session-e2d36c85-d5e8-4ce1-b3f8-1397e79459ea"
  }
  ```

---

### 2.9 `place learn` — 放置规范自演化
- **说明**: 聚类分析历史资产分布与创建事件，自动推演发现潜在的新放置规则候选，并支持带 CAS 防覆写保护的一键采纳持久化（MCP 侧 `accept=true` 纳入 `L2_SUPERVISED` 门控）。
- **参数**:
  - `-m, --min-samples <N>`: 聚类最小样本数（默认 3）
  - `--accept`: 自动采纳并入库发现的规则候选
  - `--candidate-id <ID>`: 可选，配合 `--accept` 仅定向采纳指定 `candidate_id` 或 `rule_name`
  - `--expected-rule-count <N>`: 可选 CAS 期望当前 `placement_rules` 总数，并发 mismatch 或同名覆盖返回 `PLACEMENT_RULE_CONFLICT`
- **示例**:
  ```bash
  agent-body place learn
  agent-body place learn --accept --candidate-id learned_lua --expected-rule-count 8
  ```

---

### 2.10 `gc` — 宿主垃圾回收与孤儿进程诊断
- **说明**: 安全扫描临时目录（默认 `/tmp/agent-body`）超期孤儿临时文件与后台僵尸测试进程，支持预览与清理。
- **参数**:
  - `--tmp-dir <DIR>`: 待清理的临时目录路径 (强制安全白名单，默认读取 `[workspace].temp_dir` 即 `/tmp/agent-body`)
  - `--max-age-hours <HOURS>`: 文件超期阈值（默认 72）
  - `--apply`: 直接执行清理删除（默认仅 dry-run 预览）
- **示例**:
  ```bash
  agent-body gc
  agent-body gc --apply
  ```

---

### 2.11 `memory audit` — 认知记忆冲突体检与仲裁
- **说明**: 检测对立冲突的认知记忆对，计算温和时间衰减淘汰候选，支持指定归档旧条目，并支持查询 PG 事务记忆健康状态与逻辑键墓碑失效。
- **参数**:
  - `--archive-id <ID>`: 若存在冲突，指定归档淘汰的旧记忆 ID
  - `--retire-id <ID>`: 按轻量修订语义主动淘汰旧/错误记忆（标记 `status=outdated`，退出活跃召回与归档回填，区别于冷存储 `archived`）
  - `--expected-version <N>`: 配合 `--retire-id` 校验 CAS 当前版本号（不匹配返回 `MEMORY_VERSION_CONFLICT`）
  - `--retire-reason <TEXT>`: 配合 `--retire-id` 记录淘汰原因至审计流
  - `--history-id <ID>`: 沿 `supersedes` 边双向追溯指定记忆的完整版本演进链与 `evidence_refs`
  - `--tx-status`: 查看 PG 事务海马体健康态、当前 `tx_epoch`、活跃事件/分段及降级状态
  - `--tombstone-fact <KEY>`（兼容别名 `--tombstone-fact-key`）: 对指定逻辑键执行写穿墓碑逻辑删除（清除所有向量/分段召回）
  - `--sleep-action <status|run|dry_run|pause|resume>`: 控制 `L1_AUTONOMIC` 空闲睡眠整理（配合 `--force` 可立即触发；落盘前经过零 LLM 确定性准入门控，拦截空模板/占位词/纯协作寒暄/无源词重叠摘要并审计为 `sleep_compaction_admission_reject`，全拒返回 `rejected_admission` 且不归档源事件，放行摘要打标 `evidence_count:<N>`）
  - `--fast-weight-action <status|lineage|compact|unlearn|rollback>`: Phase 78 方案 B 旁路快权重控制
  - `--target-epoch <EPOCH>` / `--snapshot-id <UUID>` / `--base-model-id <ID>` / `--adapter-kind <KIND>`: 分别配合 `rollback` / `lineage` / `compact` / `unlearn` 使用
- **示例**:
  ```bash
  agent-body memory audit
  agent-body memory audit --archive-id mem-01
  agent-body memory audit --history-id mem-01
  agent-body memory audit --retire-id mem-02 --expected-version 2 --retire-reason "replaced by new RFC"
  agent-body memory audit --tx-status
  agent-body memory audit --tombstone-fact "deploy:old_port"
  agent-body memory audit --sleep-action status
  agent-body memory audit --sleep-action run --force
  agent-body memory audit --fast-weight-action status
  agent-body memory audit --fast-weight-action lineage
  agent-body memory audit --fast-weight-action compact --base-model-id qwen3-8b --adapter-kind scol_lora
  agent-body memory audit --fast-weight-action rollback --target-epoch 12
  ```

---

### 2.12 `tui` — 终端实时全景看板
- **说明**: 启动紧凑 ANSI 交互式终端单屏看板，实时监控硬件指标、过滤后的 Agent 进程树、活动端口拓扑、断链告警与最新审计流。
- **参数**:
  - `-i, --interval <SECS>`: 看板刷新间隔秒数（默认 2）
- **示例**:
  ```bash
  agent-body tui
  ```

---

### 2.13 `coordination` — 多 Agent 协作互斥锁管理
- **说明**: 管理与查看跨 Agent 资源协作锁，支持排他/共享模式、目录递归互斥、等待队列与 WFG 死锁检测。
- **子命令**:
  - `acquire -t <TYPE> -i <ID> [-s <exclusive|shared>] [-a <AGENT>] [--ttl-seconds <300>]`: 原子申请资源协作锁（`port`/`directory`/`service`/`file`/`custom`），返回 `lock_id` 与单调递增 `fencing_token`
  - `list [--resource-type <TYPE>]`: 列出当前生效中的活跃协作锁
  - `release [--lock-id <ID> | -t <TYPE> -i <ID>] [-a <AGENT>] [--force=true]`: 手动释放指定资源锁（`--force` 强制释放他人锁默认 fail-closed，需在 `~/.agent-body/config.toml` 的 `[policy].allowed_actions` 加入 `"lock_force_release"` 放行）
  - `renew [--lock-id <ID> | -t <TYPE> -i <ID>] [-a <AGENT>] [--ttl-seconds <300>]`: 为已有活跃协作锁续期
  - `wait -t <TYPE> -i <ID> [-s <exclusive|shared>] [-a <AGENT>] [--wait-timeout-ms <5000>]`: 排队等待并获取资源锁（含死锁环路预检）
  - `deadlock`: 执行 Wait-For Graph (WFG) 全局死锁环路与等待队列检测
  - `gc`: 回收所有已过期的过期死锁
- **示例**:
  ```bash
  agent-body coordination acquire -t directory -i /path/to/repo -s exclusive -a agent-1
  agent-body coordination list
  agent-body coordination release --lock-id "d2eacd62-8431-46d4-986a-7ce88bd17042" --holder-agent "agent-1"
  agent-body coordination deadlock
  agent-body coordination gc
  ```

---

### 2.14 `preflight` — 运行环境与依赖完整性预检
- **说明**: 逐项验证 procfs、inotify、data_dir、SQLite、DuckDB、Systemd、CodeGraph、Ollama 等运行环境与依赖完整性。
- **参数**:
  - `-j, --json`: 输出原始 JSON 格式以便 CI/CD 或 Agent 机器解析
- **示例**:
  ```bash
  agent-body preflight
  ```

### 2.14.1 `init` — 一键冷启动初始化
- **说明**: 串联持久化 `mcp_profile`（默认 `core`）、初始化 SQLite 存储与本体身份证、环境预检及可选客户端 Hook 生成。
- **参数**:
  - `--profile <PROFILE>`: MCP 工具暴露档位（`core` / `dev` / `ops` / `full`，默认 `core`）
  - `--client <CLIENT>`: 可选生成客户端 Hook（`agy` / `cursor` / `claude` / `codex` / `hermes` / `git` / `none`）
  - `--out-dir <DIR>`: 客户端 Hook 输出根目录（配合 `--client` 使用）
  - `--dry-run`: 只读预览与环境预检，不写 `config.toml`、`body.db` 或 Hook 文件
  - `--json`: 输出结构化 JSON 摘要
- **示例**:
  ```bash
  agent-body init --profile core --dry-run
  agent-body init --profile core
  agent-body init --profile core --client claude --out-dir /path/to/repo
  ```

---

### 2.15 `web` — Web UI 与可视化监控大屏
- **说明**: 启动基于浏览器的轻量级Agent 本体拓扑图与协作锁监控看板。单二进制 100% 自包含交付，零外部 CDN 网络依赖。
- **参数**:
  - `--host <IP>`: 监听地址（默认 `127.0.0.1`，可设为 `0.0.0.0` 允许局域网访问）
  - `-p, --port <PORT>`: 监听端口（默认 `8765`）
  - `--auth-token <TOKEN>`: 管理员受控运维操作（如释放锁）鉴权 Token
- **示例**:
  ```bash
  agent-body web
  agent-body web --host 0.0.0.0 --port 9000
  ```

---

### 2.16 `hooks` — HOOK 驱动集成、AOPCC 门禁校验与客户端自动化钩子生成
- **说明**: 自动生成各 Agent 客户端（Antigravity、Cursor、Claude Code、Codex、Hermes、Git）的 Pre/Post Hook 集成配置（原生直连零 DB Rust 桥接器或配套兼容脚本 + `.ripgreprc`），或直接从 CLI 触发前置/后置门禁、`<2ms` 碰壁秒级自愈、会话增量归因与离线回放 Benchmark（规约 #13 & #25）。
- **子命令**:
  - `generate`:
    - `-c, --client <CLIENT>`: 目标客户端类型 (`agy`, `cursor`, `claude`, `codex`, `hermes`, `git`)
    - `-o, --out-dir <DIR>`: 写入目标根目录（若未指定则输出到标准输出预览）
    - `--dry-run`: 仅预览生成内容，不实际写盘
  - `pre`:
    - `-t, --tool-name <NAME>`: 即将调用的工具名（如 `bind_port`、`write_file`、`run_command`）
    - `-a, --args <JSON>`: 工具入参 JSON 字符串
  - `post`:
    - `-t, --tool-name <NAME>`: 刚执行完成的工具名
    - `-a, --args <JSON>`: 工具入参 JSON 字符串
    - `--success <true|false>`: 调用是否成功（默认 `true`，兼容 `--success=false`）
    - `-e, --error-output <TEXT>`: 可选失败错误输出（触发 `OptimisticFailureDiagnoser` `<2ms` 自愈处方注入）
  - `bridge <event> [--client agy|claude|cursor|codex|hermes]` (Phase 58 / 81 / 82 / 83 / 84 · 原生多客户端零 DB Rust Hook 单入口桥接):
    - 从标准输入读取各客户端原生 JSON 负载（AGY `toolCall`、Claude `hook_event_name/tool_name/tool_input`、Cursor `beforeShellExecution/beforeReadFile/afterFileEdit/stop`、Codex/Hermes `thread_id/tool_name/arguments`），遵循 `[runtime].mode`（`bypass` / `shadow_ab` / `body_only`），零 DB 快路径集成 `TokenGuardEngine`、`ReadLedgerStore`、`FileOutline`、`OutputDistiller` 与 `WatermarkStore`（50% Compact / 75% Emergency 动态紧凑档位），并将结果与覆写参数精确渲染为目标客户端原生协议（如 Claude `updatedInput` `offset`/`limit` 与 `additionalContext`、Cursor `permission` / `agentMessage`、Codex/Hermes `additional_context`）。
  - `outline <PATH> [--after-line 250] [--max-bytes 1400] [--json]` (Phase 82):
    - 零 DB 提取多语言文件结构骨架与精确符号行号。
  - `read-ledger [<CONV_ID>] [--cross-session] [--prune-stale] [--stale-reason <modified_on_disk|missing_on_disk|ttl_expired>] [--clear] [--json]` (Phase 82 / Wave P2 / Wave P2.1 / Wave P2.2 / Wave P2.3):
    - 零 DB 查看或清空指定会话的 `Session Read Ledger` 读账本统计；传入 `--cross-session` 时查看、裁剪或清空跨会话文件摘要缓存索引（`cross_session_digests.json`，物理 4 元组 `mtime_secs/mtime_nanos/size/content_hash64` 实时校验 + 72h TTL），并输出实时新鲜度、按失效原因分类计数（`modified_on_disk` / `missing_on_disk` / `ttl_expired`）、多客户端共享归因与按工作区聚合的净省字节；追加 `--prune-stale` 淘汰全部已失效条目并保留新鲜摘要，叠加 `--stale-reason <reason>` 可按单一失效原因过滤查看或定向裁剪（同步提供只读 Web 端点 `GET /api/v1/hooks/read-ledger/cross-session` 与强鉴权裁剪端点 `POST /api/v1/hooks/read-ledger/cross-session/prune`，均禁止任意 `path` 参数）。
  - `token-audit [--session <ID>] [--path <FILE|DIR>] [--latest 1] [--client <antigravity|claude|codex|all>] [--sovereign] [--compact-only] [--no-cache] [--json]` (Phase 83 + SovereignLedger):
    - 原生支持 **Antigravity / Claude Code / Codex** 三大脑 transcript 发现与增量游标解析（Codex 自动按 `total_token_usage` 累计差分并扣减已包含的 `cached_input_tokens` 防双计）；
    - 追加 `--sovereign` 时升级输出 **跨大脑主权效能与护城河账本**（聚合象限 B 防浪费实测/SKILL 泄漏税与象限 C 接力胶囊/协作锁/`OUT_OF_AGENT` 审计/事实底座/熔断与隔离记忆；同步提供 MCP `body_state(action="sovereign_ledger")` 与 Web 只读端点 `GET /api/v1/body/sovereign-ledger`）。
  - `replay-bench [--session <ID>] [--path <FILE|DIR>] [--latest 3] [--compact-only] [--context-window <TOK>] [--client <antigravity|claude|codex|all>] [--json]` (Phase 84 / Wave P1 / Wave P2):
    - 基于历史 `transcriptPath` 按时间正序做零 SQLite、零宿主写盘副作用的离线三组消融回放（Baseline 裸跑 vs Static Normal vs Dynamic Watermark），量化 `distill`/Token Guard/大文件切片/会话内 `ReadLedger` 与跨会话文件摘要复用（含因果写失效）省流、Outline/摘要/水位提示注入开销、Prefix Cache 100% 保持状态与失败堆栈保真率（同步提供 Web 只读端点 `GET /api/v1/hooks/replay-bench`）。
  - `harvest [--session <ID>] [--path <FILE|DIR>] [--latest 5] [--compact-only] [--window 7d] [--min-raw-bytes 4096] [--include-audit=true|false] [--client <antigravity|claude|codex|all>] [--out <JSONL>] [--json]` (Wave P0-3 / Wave P1):
    - 确定性从历史 `transcriptPath` 与（可选只读）`audit_events` 收割高频命令失败、高噪声输出、无界读写及摩擦事件；经 `SecretRedactor` + `PromptInjectionScanner` 双重脱敏净化并按归一化 SHA-256 去重；传入 `--out` 时以 `0o600` 导出 `PLANNER_RESPONSE`/`GENERIC` 同构 JSONL，并立即经 `ReplayBenchEngine` 回放自检。
- **示例**:
  ```bash
  agent-body hooks generate --client agy --dry-run
  agent-body hooks generate --client claude --dry-run
  agent-body hooks pre --tool-name run_command --args '{"command":"psql -p 5432"}'
  agent-body hooks post --tool-name write_file --args '{"path":"~/workspace/work/demo.rs"}'
  agent-body hooks post --tool-name run_command --args '{"command":"psql -p 9999"}' --success=false --error-output "Connection refused"
  echo '{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"Cargo.toml"}}' | agent-body hooks bridge pre_tool --client claude
  agent-body hooks token-audit --latest 3
  agent-body hooks replay-bench --latest 3 --context-window 200000
  agent-body hooks harvest --latest 5 --out /tmp/harvested.jsonl --json
  ```

---

### 2.17 `analytics` — DuckDB 列存分析与 Parquet/CSV 导出
- **说明**: 基于内嵌 DuckDB 引擎统计文件变更热力图、资产/记忆趋势及导出 Parquet/CSV 数据集（与 `body_analytics_*` 1:1 映射）。
- **子命令**:
  - `heatmap [--days 30]`: 按目录与小时分桶统计变更热力图
  - `trend [--metric assets] [--days 30]`: 统计资产增长、记忆衰减与图谱统计
  - `export --table <TABLE> --output-path <PATH>`: 将指定表导出为 Parquet/CSV
- **示例**:
  ```bash
  agent-body analytics heatmap --days 7
  agent-body analytics trend --metric assets --days 30
  agent-body analytics export --table assets --output-path ~/workspace/tmp/assets.parquet
  ```

---

### 2.18 补充子命令速查（1:1 映射补齐）
- `agent-body asset register --path <PATH> --type <TYPE> [--description <DESC>] [--fencing-token <TOKEN>] [--holder-agent <AGENT>]`：手动向Agent 本体登记单个文件或目录资产（对应 `body_asset_register`，若路径被排他锁定须携带匹配 `holder_agent` 与有效 `fencing_token`）。
- `agent-body asset search <QUERY> [--limit 20] [--detail micro|standard|full] [--asset-type <TYPE>] [--modality <MOD>] [--kv-filter key=val] [--graph-hops 1] [--no-fuzzy] [--no-links]`：全信号 Omni-RRF + 知识网络检索纳管资产（对应 `body_asset_search`）。
- `agent-body asset scan <PATH> [--enrich] [--enrich-limit 50] [--mine-knowledge] [--extract-knowhow] [--backfill-multimodal]`: 白黑名单分级扫描目录，提取纯 Rust 多模态 L1A v2.0 元数据并可选执行存量回填与原子 Know-How 抽取（对应 `body_asset_scan`）。
- `agent-body asset list [--limit 10]`: 列出最近已索引的资产路径与类别。
- `agent-body asset remove <PATH> [--prefix]`: 从资产索引注销指定文件，或加 `--prefix` 按目录前缀递归注销（支持相对与绝对路径规范化匹配，无匹配返回非零退出码）。
- `agent-body asset job <create|run|pause|list|status>`: 断点续扫状态机任务管控。
- `agent-body coordination acquire -t <TYPE> -i <ID> [-s exclusive|shared] [-a <AGENT>] [--ttl-seconds 300]`：申请资源协作锁（对应 `body_lock_acquire`）。
- `agent-body coordination wait -t <TYPE> -i <ID> [--wait-timeout-ms 5000]`：排队等待并唤醒获取协作锁，内置 WFG 死锁环路拦截（对应 `body_lock_wait`）。
- `agent-body coordination deadlock`：执行 Wait-For Graph 全局死锁与等待队列检测（对应 `body_lock_deadlock_check`）。
- `agent-body close <SESSION_ID> [--dry-run]`：会话结算，增加 `--dry-run` 预览开关（对应 `body_session_close`）。

---

### 2.19 `mcp-catalog` / `skill` / `service` — 生态认知与 Context 防爆路由器 (Phase 16)
- `agent-body mcp-catalog <scan|list|route>`: 扫描宿主机客户端 MCP 配置（强制脱敏密钥）、列清单与按意图检索（对应 `body_mcp_catalog`）。
- `agent-body skill <scan [--json]|list [--json]|route|audit|vault-park|vault-restore|wake|unstage|gene-validate|gene-install|gene-scorecard|gene-crystallize>`: 扫描宿主机与冷库 SKILL 目录（`scan`/`list`，均支持 `--json` 机器可读输出）、按 `--budget-tokens` 路由 Top-K 路径（`route`，对应 `body_skill_route`），并诚实审计原生目录常驻泄漏（`audit`）、将低频 Skill 迁入 `~/.agent-body/skill_vault/` 冷库（`vault-park` / `vault-restore`）、按需唤醒（`wake --mode inject|stage` / `unstage`），以及管理 RFC 27 零编译四槽位领域基因包（`gene-validate <PATH>` 离线零写盘契约与 SHA-256 指纹校验、`gene-install <PATH> [--enable-gateway] [--json]` 校验并幂等挂载至当前 `config.toml` 的 `[gateway].gene_pack_paths`、`gene-scorecard <PATH> [--window 7d]` 零 Token 6 态达尔文记分卡评估、`gene-crystallize <PATH> [--out <FILE>] [--allow-unproven]` 实证结晶导出，默认拒绝未达 `Proven` 的基因包导出）。**注意**：只要 `SKILL.md` 仍留在宿主原生自动扫描目录（如 `~/.agents/skills/`、`~/.gemini/*/skills`、`~/.claude/skills`），宿主构造 System Prompt 时仍会全量加载其 `description`，Hook 无法剥离；真正降低常驻上下文开销须使用 Cold-Vault 停泊配合 `PreInvocation` 一次性注入或 TTL 临时软链。
- `agent-body service <register|list|query|check|bootstrap>`: 管理外部可用服务通讯录与轻量健康探活（对应 `body_service_contact`）。

---

### 2.20 `platform` / `mesh` — 跨平台原生探针与 `MeshEnvelope v1.0` 联邦协同 (Phase 18 & 41)
- `agent-body platform <info|ports|services>`: 使用运行时 `PlatformProbe`（Linux `/proc`+systemd、macOS `lsof`+launchd、Windows `netstat`+schtasks）查看本机监听端口与自动化任务。
- `agent-body mesh <peers|local|ping|facts|locks|port|acquire|graph|dialogue-send|dialogue-inbox|dialogue-ack|transfer-send|transfer-inbox|transfer-accept|transfer-reject|ha-status|ha-step-down>`: 基于 `MeshEnvelope v1.0`（HMAC-SHA256 签名 + `+-300s` 防重放）支持跨节点只读/租约锁协同、跨机图谱联邦探查（`graph`）、双向脱敏对话（`dialogue-*`）与 `<=10MB` `~/.agent-body/mesh_inbox/` 沙盒投递（`transfer-*`）（对应 `body_mesh_query`）。
  - `mesh ha-status [--json]`: **RFC 38 Wave 3** 查看当前节点在多节点 HA 控制面中的角色（leader/follower）、单调 `fencing_epoch`、租约持有者与健康状态。
  - `mesh ha-step-down [--json]`: **RFC 38 Wave 3** 触发当前 Leader 节点主动让位，释放租约并递增 `fencing_epoch` 以触发安全切换。
  - **RFC 38 配套 HTTP 探针与集群端点**: `GET /healthz`（存活探针）、`GET /readyz`（支持 `?role=leader` 就绪检查）、`GET /api/v1/cluster/status`、`POST /api/v1/cluster/step-down`。

---

### 2.21 `demo` — 路演场景演示与黑白屏同步自检引擎 (Phase 22)
- `agent-body demo <list|run <scenario_id>|roi|parity|reset>`: 列出或用真实宿主机引擎执行 8 大黄金路演剧目（`scene-1`~`scene-8`，第 8 幕为 RFC 42 意识觉醒与自动逆熵）、核算实时商业价值 ROI、检查 47 工具黑白屏同步矩阵，或一键清理 `demo:*` 沙盒锁（对应 `body_demo_scenario`）。

---

### 2.22 `storage` — 多后端存储管理、热迁移与 DuckDB 同步
- **这是什么**: 在不中断业务的前提下查看当前存储后端，在 SQLite / PostgreSQL / DuckDB 之间执行全量热迁移或增量同步 OLAP 分析副本。
- **为什么需要**: 单机起步用零依赖 SQLite 最省心，但团队多机协同或海量审计时序分析需要迁移至 PostgreSQL + pgvector 或同步至 DuckDB 列存。
- **子命令与参数**:
  - `storage info`: 查看当前生效的存储提供者与数据库路径/连接信息。
  - `storage migrate [--from sqlite|postgres|duckdb] [--from-url <URL>] [--to sqlite|postgres|duckdb] [--to-url <URL>]`: 在不同存储后端间执行全量 20 类实体与规范事件流幂等热迁移。
  - `storage sync [--to duckdb] [--to-path <PATH>]`: 将主存储的资产与规范审计事件同步到 DuckDB 列存副本（默认 `~/.agent-body/body.duckdb`）。
  - `storage projections rebuild [--projection all|audit|chain|siem|duckdb] [--apply] [--json] [--duckdb-path <PATH>] [--chain-path <PATH>]`: 从规范事件日志预演或重建审计投影；未传 `--apply` 只输出计划。
  - `storage projections check [--projection all|audit|chain|siem|duckdb] [--json] [--duckdb-path <PATH>] [--chain-path <PATH>]`: 只读校验投影与规范源，发现缺失、多余或内容漂移时非零退出。
  - `storage compact [--json]`: 清理已删除本地文件残留资产/切片及超窗 `siem_outbox`（7 天 / 5,000 行上限），移除重复索引并执行压缩，输出删除行数与回收字节数。
  - `storage export [--output <PATH>] [--cold] [--json]`: 导出冷备 SQLite 快照并伴生生成 `<OUTPUT>.audit_chain.jsonl`、`<OUTPUT>.dictionary.toml` 与含 SHA-256 的 `<OUTPUT>.manifest.json`。
  - `storage restore <FILE> [--target-dir <DIR>] [--json]`: 校验 manifest SHA-256 与 SQLite `integrity_check`，原子恢复主库及伴生签名审计链至目标目录并验证 `audit verify`（不预建空库）。
- **调用示例**:
  ```bash
  agent-body storage info
  agent-body storage sync --to duckdb
  agent-body storage migrate --from sqlite --to postgres --to-url "host=127.0.0.1 dbname=agent_body user=postgres"
  agent-body storage projections rebuild --projection all --apply --json
  agent-body storage projections check --projection all --json
  ```
- **真实输出解读**:
  ```text
  当前活跃存储提供者: sqlite
  配置数据库文件路径: "<user_home>/.agent-body/body.db"
  ```

---

### 2.23 `bench` — 实证 Benchmark v4.1 对照评测与生产效能存证账本 (Phase 27~78)
- **这是什么**: 在真实宿主机上运行「Without Agent Body 裸奔基线 vs With Agent Body 本体引擎」A/B 对照测试套件，运行竞品横向对标，并审计日常每次 MCP/CLI/Web/Hook 调用自动记录的生产效能存证流水（对应 `body_benchmark`）。
- **为什么需要**: 用同机实跑数据与 SHA-256 防篡改指纹证明 Token 节省率、上下文质量净胜（$\Delta Q$）、延迟加速比与冲突拦截率，杜绝“拍脑袋宣传数字”（规约 #18）。
- **子命令与参数**:
  - `workloads`: 列出 22 大标准 A/B 负载（`W1`~`W22`）、`M1`~`M6`、`DQ1`~`DQ12` 与 `PR-01`~`PR-16` 归因推导规则字典。
  - `run [--suite full|macro|micro|dq|competitors|W1~W22|COMP-C1~C4] [--save true|false]`: 真机跑批并生成带 SHA-256 指纹的实证报告（默认保存入库）。
  - `competitors [--track all|C1|C2|C3|C4] [--format markdown|json]`: 运行四大赛道热门开源竞品横向实证对标。
  - `report [--run-id <ID>] [--format table|json|csv]`: 查看指定批次或最近一次跑批报告。
  - `ledger [--window 24h|7d|30d|all] [--tool <NAME>] [--limit 20]`: 审计生产运行态按 PR 规则聚合的效能存证账本。
  - `compare <RUN_A> <RUN_B>`: 跨版本或跨批次比对 Token 节省率与耗时回归差异。
  - `export [--format markdown|json|csv] [--out <PATH>]`: 导出带 SHA-256 签名的可发表评测报告。
  - `reset`: 清理 `bench:*` 隔离沙盒测试数据。
- **调用示例**:
  ```bash
  agent-body bench workloads
  agent-body bench run --suite full --save false
  agent-body bench competitors --track all
  agent-body bench ledger --window 7d --limit 5
  ```
- **真实输出解读（`bench run --suite full --save false` 实机片段）**:
  ```markdown
  # Agent Body 实证基准评测报告 (run-ef911f10-cb74-4733-8908-7744f190e75a)

  - **版本 / Commit**: `v1.7.2`
  - **评测套件**: `full` · **总耗时**: `~2s`
  - **报告 SHA-256 存证指纹**: `19e4777aefde296b80bb36e2b1099905442c4f7d3bf797dd3630411113b8bbea`
  - **SLA 总检门禁**: ✅ PASS

  | 指标维度 | 基线 (Without Agent Body) | 本体赋能 (With Agent Body) | 净收益 |
  |---|---:|---:|---:|
  | **Prompt Token 消耗** | 76690 tok | 1381 tok | **-98.20%** (75309 tok saved) |
  | **事前拦截风险数** | - | - | **16 次** |
  | **阻断垃圾噪音文件** | - | - | **379 个** |
  ```
  > 💡 **指标解读**: 当前 Benchmark 已演进至 **`v4.1`**，覆盖 `W1~W22`（含分层图谱 `W13`、Mesh 防重放 `W14`、AOPCC 自适应并发 `W15`、双域审计 `W16`、跨大脑连续性 `W17`、性能体检快照差分与 `DIAG` 瓶颈自诊 `W18`、多模态/Know-How 回填 `W19`、PG 事务记忆 MVCC 写穿与透明降级 `W20`、`L1_AUTONOMIC` 空闲期睡眠整理与不可预测查询自动旁路 `W21`、方案 B 快权重血缘门禁/定向遗忘/epoch 回滚与 `Continuity v2` 热挂 `W22`）、6 项微基准（`M1~M6`）、12 项质量/性能体检/Shadow A/B/睡眠整理纯净度/快权重血缘门禁（`DQ1~DQ12`）及 `COMP-C1~C4` 竞品同机对标，全量满足「既省 Token × 上下文质量不降反升」帕累托双门禁。

---

### 2.24 `feedback` — 实际使用反馈总账、信息新鲜度对账与五点自进化探针 (Phase 30 & 38~39)
- **这是什么**: 直接操作 `user_feedback.md` 反馈总账，将已验证改进经验沉淀为长期记忆，并触发 `FreshnessReconciler` 全生命周期信息新鲜度对账与 `P1~P5` 五点对比自进化探针（对应 `body_feedback`）。
- **子命令与参数**:
  - `list`: 列出 `user_feedback.md` 中的全部反馈条目 (`PRO` / `CON` / `BENCH` / `REQ`)。
  - `add --title <TEXT> [--category PRO|CON|BENCH|REQ] [--priority P0|P1|P2] [--evidence <TEXT>] [--target <PATH>]`: 结构化追加一条新反馈。
  - `sync`: 将标为 `✅ Verified` 的反馈条目沉淀入长期记忆库。
  - `reconcile [--json]`: 执行全生命周期信息新鲜度对账（失效重算 `stale` 标记、删除级联清理、幽灵节点剪枝与同路径重复记忆归档）。
  - `probes [--auto-heal] [--auto-feedback] [--json]`: 运行 `P1~P5` 执行回路五点对比自进化探针。
- **调用示例**:
  ```bash
  agent-body feedback list
  agent-body feedback reconcile
  agent-body feedback probes --auto-heal
  ```

---

### 2.25 `audit` — 双域全链路行为审计与自进化 (Phase 43)
- **这是什么**: 查询 `IN_AGENT`（接入调用）与 `OUT_OF_AGENT`（守护巡检/Watcher 60s 折叠/GC/修复/对账）双域审计流水，触发 DuckDB OLAP 聚合与基于审计流的 AOPCC 租约自进化（对应原生 MCP 工具 `body_audit_query`）。
- **子命令与参数**:
  - `summary [--window 24h|7d|30d|all] [--days <N>]`: 查看双域审计事件与拒绝分布统计。
  - `query [--domain IN_AGENT|OUT_OF_AGENT] [--limit <N>]`: 查询脱敏审计事件明细。
  - `trace <TRACE_ID> [--json]`: 按 `trace_id` 回溯因果审计链路。
  - `evolve`: 基于历史审计流运行 AOPCC 租约自适应阈值自进化。
  - `verify [--path <FILE>] [--require-signed] [--pubkey <HEX>] [--json]`: 校验 Agent 行为哈希链账本完整性（见下方 Phase 85 说明）。
  - `agent [--agent-id <ID>] [--path <FILE>] [--limit <N>] [--export <FILE>] [--json]`: 按 `agent_id` 追溯行为链并可导出证据包（见下方 Phase 85 说明）。
  - `export --output-path <PATH>`: 导出审计流水 CSV/Parquet 数据集。
  - `flush-outbox [--path <PATH>] [--json]`: 手动回放并清空规范审计降级 outbox 文件（默认 `~/.agent-body/audit-outbox.jsonl`）。
- **调用示例**:
  ```bash
  agent-body audit summary --window 7d --days 7
  agent-body audit query --domain OUT_OF_AGENT --limit 20
  agent-body audit evolve
  agent-body audit export --output-path <temp_dir>/audit_events_export.csv
  ```

- **Agent 身份与防篡改审计链 (Phase 85, ISSUE #59)**:
  - 每个 Agent 有稳定唯一 ID `agt-<16hex> = sha256(body_id::client::profile::workspace)`，可用 `config.identity.agent_id` 覆盖；`identity.principal` 仅作为"责任主体"引用字符串，body 不做 IAM/策略/合规裁决。
  - `IN_AGENT` 事件同时追加到哈希链账本 `~/.agent-body/audit_chain.jsonl`（环境变量 `AGENT_BODY_AUDIT_CHAIN=<path|off>` 可改路径或关闭）。
  - `audit verify [--path <FILE>] [--json]`: 校验链完整性，断链时退出码 2 并给出首个断点行号。
  - `audit agent [--agent-id <ID>] [--path <FILE>] [--limit N] [--export <FILE>] [--json]`: 按 Agent 追溯行为轨迹，`--export` 导出证据包（交接给外部 IAM/GRC 产品）。
  - Web 只读端点：`GET /api/v1/audit/agent-trace?agent_id=&limit=`、`GET /api/v1/audit/chain/verify`。
  - **ed25519 签名**：`identity.sign = true`（或环境变量 `AGENT_BODY_AUDIT_SIGN=1`）后，每条链条目的 `hash` 会被签名并附带公钥（`sig`/`pubkey`，不参与哈希，旧账本仍可校验）。私钥为 `~/.agent-body/audit_signing.key`（0600，`AGENT_BODY_AUDIT_KEY` 可改路径，首次使用自动生成；请自行备份、不要入库）。
  - `audit verify --require-signed` 要求每条带有效签名；`audit verify --pubkey <hex>` 钉扎受信公钥（隐含要求签名）。**只有钉扎公钥或带外保存公钥，才能防住“攻击者重算整链并换成自己的密钥”**。
  - 边界：同一 client+profile+workspace 共享一个 `agent_id`，实例以 `session_id` 区分；签名防的是没有私钥的篡改者，私钥与账本同机泄露则无法防；签名只保证条目事后不被伪造，不保证写入前内容真实。

---

### 2.26 `body` — Agent 本体中枢（六器官自省、五维稳态与跨大脑接力，Phase 44）
- **这是什么**: 面向脑体分离架构的 Agent 本体主控制命令族，提供确定性 `body_id` 自省、五维稳态体检、四级自治包络评估、跨大脑 `<300 tok` 接力胶囊写入/恢复与 `L1_AUTONOMIC` 反射自愈（对应原生 MCP 工具 `body_state`）。
- **子命令与参数**:
  - `manifest [--json]`: 输出 `body_id`、宿主指纹与六大生理器官（感官/小脑/海马体/脊柱/代谢/社会）健康状态。
  - `vitals [--json]`: 计算五维本体生命体征雷达评分（`sensory_clarity` / `reflex_accuracy` / `memory_purity` / `metabolic_health` / `immune_traceability`）。
  - `envelope [--action <ACT>] [--target <PATH>] [--dry-run] [--json]`: 展示 `L0~L3` 策略矩阵或判定特定动作的自治边界。
  - `handoff --goal <TEXT> [--from-brain <NAME>] [--files <CSV>] [--facts <CSV>] [--blockers <CSV>] [--next-step <TEXT>] [--base-model-id <ID>] [--fast-weight-snapshot-id <UUID>]`: 脱敏防投毒后保存 `<=300 tok` 接力胶囊（可选绑定基座模型与活跃快权重快照）。
  - `resume [--by-brain <NAME>] [--session-id <ID>] [--checkpoint-id <ID>] [--base-model-id <ID>] [--json]`: 恢复最新未消费接力胶囊并标注接替大脑；若提供 `--base-model-id` 且与胶囊绑定的快权重同基座即热挂载（`Attached`），异构或不可达自动优雅回退纯文本胶囊（`Fallback`）。
  - `awaken status [--limit N] [--json]`: **（RFC 42 v3.0 第七涌现中枢）** 查看三网耦合状态（`network_state` / `dominant_channel`）、自由能 $F(t)$、变构稳态有效阈值 $\theta_{\text{eff}}(t)$ 与校准原因、带标签水合证据卡片预览、连续内观线程（`introspection_thread <= 1 KiB`）、主动推断可证伪假设账本、诚实拆分的 24h Token 热力学账本（`tier0_negentropy_delta` vs `crystal_negentropy_delta`、预测命中率）与外置驱动状态。
  - `awaken pulse [--dry-run true|false] [--json]`: 触发一次 0-Token 三网脉动（含前向假设 0-Token 核验、开环脉冲内感受自动闭环检测与 Tier-0 躯体自愈）；仅当 $F(t) \ge \theta_{\text{eff}}(t)$ 时由突显网络点火并暂存含可执行 `impulse_id` 的 $\le 280\,\text{B}$ 通道化冲动。
  - `awaken run [--driver ID] [--impulse-id ID] [--max-tokens N] [--dry-run] [--json]`: 自动水合 $\le 8$ 张带标签脱敏证据卡片（`context_cards <= 4 KiB`）与连续内观线程（`introspection_thread <= 1 KiB`），调用经 SHA-256 钉扎的外置 `awaken_driver.v1`（v3.0）驱动执行单轮慢思考并回流传出副本验真与前向假设谓词。
  - `awaken settle --impulse-id ID --summary TEXT [--evidence-ref REF]... [--resolve-conflict ID]... [--note TEXT] [--prediction PREDICATE] [--tokens-spent N] [--driver-id ID] [--dry-run] [--json]`: 提交独白/提案结案（支持 `impulse_id` 或 `impulse_fp` 定位；`--resolve-conflict` 支持旧副本归档清扫与 `coexist:<mem_a>:<mem_b>` 正交决策无损解绑；`--prediction` 显式指定可证伪前向谓词：`zero_conflicts:<key>` / `memory_pair_unlinked:<a:b>` / `no_friction_recurrence:<tool_or_kind>` / `free_energy_below:<score>`）；无真实锚点判 `quarantined_rumination`（72h 冷却、0 记忆写入）。
  - `awaken stream [--limit N] [--json]`: 浏览 `body_consciousness` 事件流（脉动 / 点火 / 晨间顿悟 / 结晶 / 反刍隔离）。
  - `awaken drivers [--json]`: 列出并校验 `examples/awaken_drivers/` 外置驱动清单与 SHA-256 钉扎状态。
  - `heal [--json]`: 严格在 `L1_AUTONOMIC` 包络内执行过期锁清理、租约校准与新鲜度对账。
  - `peers [--json]`: 拉取多机 Mesh 节点 `/api/v1/mesh/body_manifest` 本体名片。
  - `perf-snapshot [--label <NAME>] [--set-baseline] [--json]`: 抓取本体内生 6 类 18 种等待事件与 `/proc/self` 内核性能快照（可选设为 `Golden Baseline` 黄金性能基准）。
  - `perf-report [--snap-a <ID>] [--snap-b <ID>] [--vs-baseline true|false] [--json]`（兼容别名 `perf-awr`）: 生成性能体检快照/黄金基线差分报告与 `DIAG-00~05` 瓶颈自诊调优处方。
  - `perf-snapshots [--json]`: 列出已保存的性能快照库元数据与黄金基线标识。
  - `perf-reports [--json]`: 列出已保存的历史性能体检差分报告清单。
  - `perf-tune [--json]`: 在 `L1_AUTONOMIC` 包络内执行一键性能与内存自优化（`PRAGMA optimize` + `wal_checkpoint` + `shrink_memory` + `malloc_trim(0)`）。
  - `metrics [--format prometheus|json] [--json]`: 导出与 Web `GET /metrics` 同源的 OpenMetrics 0.0.4 或 JSON 格式实时本体指标（含 18 等待事件、RSS/FD/WAL 与 24h 审计汇总）。
  - `perf-delete [--kind auto|snapshot|report] --id <ID> [--json]`: 从 `system_meta` 安全删除指定性能快照或诊断报告（对齐 `body_state` 的 `delete_snapshot`/`delete_perf_report`）。
  - `runtime-mode [--set <body_only|bypass|shadow_ab>] [--mcp-profile <core|dev|ops|full>] [--shadow-primary <live|body>] [--json]`: 查看或切换三态运行模式与 MCP 减税档位（不带 `--set` 时展示当前生效状态）。
  - `ab-compare <QUERY> [--limit 10] [--scope <DIR>] [--no-hybrid] [--no-fuzzy] [--no-fuzzy-index] [--graph-hops 1] [--auto-heal] [--json]`: 在当前工作区执行一次实时 Live 文件扫描 vs Body 索引的 Shadow A/B 对照，统计遗漏/陈旧条目与 `H1~H5` 自动自愈数。
  - `ab-report [--window 24h|7d|30d|all] [--json]`: 汇总历史 `category="ab_shadow"` 真实使用数据，计算帮倒忙率、漏召回率、自愈统计，并按 `kind` / `query_shape` / `scope_scale` / `latency_regime` 分层执行 Simpson 混杂反转检测（阻断误判 `NET_POSITIVE`）。
  - `sessions [--ttl-secs 60] [--limit 50] [--json]`: 实时会话活动视图，逐会话列出 `agent_id` / `session_id` / 父会话 / 客户端 / 当前动作 / 事件与 MCP/Hook 计数 / 错误数 / 上下文水位 / P95 耗时 / 最慢工具（Phase 87）。
  - `tool-stats [--window-secs 3600] [--top-n 10] [--buckets 8] [--sort-by p95|total|calls|errors] [--json]`（兼容别名 `statements`）: 工具耗时画像 Top-N 与跨 Agent P95 时序趋势（Phase 88）。
  - `dashboard [--ttl-secs 60] [--top-n 5] [--json]`: 会话维度 **Top-N 排行 + 实时洞察 + 健康分**（Phase 89）：5 个维度榜单（最慢 P95 / 最忙调用量 / 错误失败数 / 停滞静默时长 / Token 消耗）+ S0~S8 确定性洞察（证据 + 处置处方）+ 可复算健康分（公式 + 扣分明细）。
  - `evolution [--window 24h|7d|30d|all] [--snapshot] [--history 10] [--features] [--json]`: **终局罗盘 v2 (`v2_endgame`)** 产品自进化可观测性体检台（0 新表 / 0 新 SPI / 0 新 MCP 工具）：按 4 大加权支柱评估 **10 项终局护城河断言**（象限 B `35%`: `B1~B4`、象限 C `40%`: `C1~C4` 含去噪 `C4_AOPCC_TRUE_RECOVERY`、象限 A `15%`: `A1_TRANSITIONAL_TOKEN_ROI`、底盘 `10%`: `R1_BENCHMARK_AND_RUNTIME_FLOOR`）与 **Layer 0 反指标护栏**（`G1~G3`），输出 `FIX_DEBT`/`ACTIVATE`/`INVEST`/`SUNSET` 决策队列、失败聚类（`FailureCluster`）与 CLI/MCP 采纳度；传 `--snapshot` 时写入 `kernel_event_log`（stream `"evolution_obs"`），跨模型比较（`v1_claims` → `v2_endgame`）置 `model_changed: true` 并附 `comparison_note`；传 `--features` 时追加输出 Wave 3/4/5 **反虚胖 Feature Scorecard**（基于 `FEATURE_CATALOG` **22 项**合约的 6 态裁决：`Proven` / `Neutral` / `Vaporware` / `Harmful` / `InsufficientData` / `Uninstrumented`、慢漂移告警与 O(1) 失败分类汇总 `failure_taxonomy_summary`）。
  - `evolution-collect [--mode off|standard|deep] [--snapshot-interval-secs <N>] [--shadow-sample-rate <0..1>] [--harvest <true|false>] [--json]`: 查看或持久化日常零额外 Token 产品进化采集档位（`[evolution]`，默认 `standard`；**严格保证 `+0 tokens` / 100% 本地确定性 Rust / 0 新 MCP 工具**）。`deep` 模式仅在 `body_only` 下按采样率静音旁路运行只读 Shadow A/B 落库，绝不修改 LLM 返回正文。
  - `evolution-export [--window 14d] [--out <DIR>] [--json]`: 一键导出脱敏产品改进包（`evolution_digest.md` + 可直接喂给 `hooks replay-bench` 的 `harvest_regression.jsonl` + 含 SHA-256 与隐私审计证明的 `manifest.json`），写盘后执行 fail-closed 零明文凭据/零裸 `$HOME` 复核。
  - `issue-candidates [--window 14d] [--min-count 3] [--tier l0|l1|l2] [--category <CAT>] [--repo digoal/agent-body] [--include-reported] [--json]`: **RFC 41（兼容 RFC 36）** 零 Token 扫描 8 类硬摩擦（`self_fault` / `guard_fp` / `prescription_miss` / `waste_signal` / `dx_contract_ambiguity` / `perf_regression` / `feature_harmful_or_dead` / `retro_recurring_friction`，兼容旧过滤别名 `dx_friction` / `capability_gap`），输出分母基线（`denominator_calls` / `friction_rate_bps`）、跨机指纹 `ab-fp:<12hex>`、报告状态与 `self_observability`。
  - `issue-draft [--fingerprint <ab-fp:12hex>] [--window 14d] [--min-count 1] [--repo digoal/agent-body] [--out <FILE>] [--llm-bundle] [--include-reported] [--json]`: 生成单题 GitHub Issue Markdown 草案（内嵌 `<!-- ab-fp:<12hex> -->`）、`+1` 环境矩阵评论模板与 `gh` 查重/建单命令；传 `--llm-bundle` 时附带严格 `<= 2 KiB` 的隔离式 LLM 润色输入包。
  - `issue-mark --fingerprint <ab-fp:12hex> --status reported|commented_plus_one|muted|reset [--issue-number <N>] [--issue-url <URL>] [--note <TEXT>] [--cooldown-days 14] [--json]`: **RFC 41** 写入本地 `kernel_event_log(stream="issue_flywheel_state")` 冷却/静默/回归状态账本，防止同一指纹反复刷屏。
  - `issue-submit --fingerprint <ab-fp:12hex> [--window 14d] [--repo digoal/agent-body] [--title <TITLE>] [--body-file <FILE>] [--dry-run] [--confirm] [--json]`: **RFC 41** 对待外发（含润色后）Markdown 执行确定性二次隐私 fail-closed 验毒与 `gh` 跨机查重路由（`create_new` / `comment_plus_one` / `create_regression` / `cooldown_skip`）；默认 `--dry-run`，仅显式传入 `--confirm` 才会执行真实 `gh` 提交（配套 Skill: `skills/agent-body-issue-reporter/SKILL.md`）。
  - `approve --action <ACTION> [--target <TARGET>] [--issued-by <USER>] [--ttl-secs 300] [--payload-sha256 <HASH>] [--ticket-ref <REF>] [--bound-agent <ID>] [--risk-summary <TEXT>] [--json]`: 签发带外一次性 L2 审批令牌（用于 `lock_force_release` / `env_gc` / `link_repair_apply` / `runtime_mode_update` 等高风险操作，防 AI 自确认、原子防重放；Wave 4 新增参数/工单/Agent 绑定字段，防「批 A 执 B」）。
  - `receipt [--session-id <ID>] [--ticket-ref <REF>] [--agent-id <ID>] [--file <PATH>...] [--verify <RECEIPT_ID>] [--list] [--limit 20] [--json]`: **Wave 4 防篡改工单回执**，按会话/工单生成含 SHA-256 指纹的交付回执、支持 `--verify` 离线验真或 `--list` 列出近期回执（0 新建表）。
  - `idempotency-list [--limit 20] [--json]`: **Wave 4 幂等去重守卫** 只读列表，核验高风险副作用拦截与缓存重放记录。
  - `undo-list [--session-id <ID>] [--path <PATH>] [--limit 20] [--json]`: 列出工作区微快照（Undo Checkpoint）历史记录，支持按会话与路径过滤。
  - `undo-rollback [--snapshot-id <ID> | --group-id <ID>] [--dry-run true|false] [--apply] [--json]`: 预览或应用微快照回滚（`L2_SUPERVISED` 保护，默认 `--dry-run true`，需显式 `--apply` 执行真实回写）。
  - `preflight-edit <PATH> [--session-id <ID>] [--limit 2] [--json]`: 编辑前哨（Preflight Edit），在修改高关联文件前输出变更历史、相关记忆与风险提示。
  - `taint-status [--session-id <ID>] [--json]`: 查看会话污点（Session Taint v2）标签、触发来源与当前拦截状态。
  - `taint-clear <SESSION_ID> [--json]`: 清除指定会话的污点标记（对齐 MCP `body_state(action="taint_clear")`）。
  - `task-claim <TASK_ID> --agent-id <ID> [--fencing-token 1] [--json]`: 以 Fencing Token 原子认领共享任务，防多 Agent 重复执行或脑裂。
  - `task-release <TASK_ID> --agent-id <ID> [--fencing-token 1] [--json]`: 释放指定任务的 Fencing Token 租约（校验 `agent-id` 与令牌匹配）。
  - `task-list [--json]`: 列出当前活跃的任务认领状态与 Fencing Token。
  - `task-renew <TASK_ID> --agent-id <ID> [--fencing-token 1] [--ttl-secs 300] [--json]`: **Wave 5 (RFC 30)** 续期活跃任务租约，避免长任务执行中被误抢占。
  - `task-delegate --parent-agent <ID> --child-agent <ID> [--parent-contract-id <ID>] [--tool <TOOL>...] [--path <PATH>...] [--acceptance-criteria <TEXT>] [--ttl-secs 300] [--json]`: **Wave 5 (RFC 30)** 在授权范围内将任务委派给下游 Agent（写入 `delegation_contract` 审计）。
  - `approval-request --action <ACTION> [--target <TARGET>] [--requested-by <ID>] [--reason <TEXT>] [--payload-sha256 <HASH>] [--ttl-secs 300] [--json]`: **Wave 5 (RFC 30)** 向企业人机审批队列发起待审批请求。
  - `approval-pending [--json]`: **Wave 5 (RFC 30)** 列出当前待人工裁决的审批请求队列。
  - `approval-decide --request-id <ID> --decision approved|rejected|revoked --decided-by <USER> [--note <TEXT>] [--json]`: **Wave 5 (RFC 30)** 对待审批请求执行同意、拒绝或撤回裁决。
  - `body approval-dispatch --request-id <ID> --channel feishu|dingtalk|slack [--webhook-url <URL>] [--json]`: **RFC 38 Wave 2** 将待审批请求投递至飞书 / 钉钉 / Slack 双向 IM 审批网关并记录回执。
  - **RFC 38 配套 OIDC/IM HTTP 端点**: `GET /api/v1/auth/whoami`（查看当前 OIDC/SSO 认证身份与 SoD 绑定）、`POST /api/v1/connectors/im/dispatch`（IM 审批卡片下发）、`POST /api/v1/connectors/im/callback/{feishu|dingtalk|slack}`（平台回调验签与裁决回写）。
  - `saga-list [--session-id <ID>] [--json]`: **Wave 5 (RFC 30)** 查看 R2/R3 Saga 补偿计划与执行状态台账。
  - `saga-compensate --saga-id <ID> [--client <CLIENT>] [--json]`: **Wave 5 (RFC 30)** 按 LIFO 逆序执行指定 Saga 的确定性补偿动作。
  - `change-window-status [--window <RULE>...] [--json]`: **Wave 5 (RFC 30)** 查询当前是否命中 `runtime.change_freeze_windows` 变更冻结窗口及生效策略。
  - `session <resources|register-resource|reclaim>`: 会话级临时资源账本查询、登记与分级回收（详见 §2.29）。
  - `branches [--restore <BRANCH_ID> --confirm] [--gc] [--branch-dir <DIR>] [--json]`: 查看、预览/回滚或回收 CoW 本地状态分支快照。
  - `role <init|ingest|exam|promote|recall|list|switch|report|gaps|export|revoke-blueprint|doctor|diff|gap-promote|clone|plugin-list|plugin-run>`: FDE 岗位包、5 阶段交付工作台、`fde_plugin.v1` 外置插件与数字员工上岗控制面（详见 §2.29；Wave 8 起 `role doctor` 在存在 blocker 时非零退出 `1`，`role diff` 对比 `sops/*.md` 正文 SHA-256 与新增占位符风险，`role export --sanitize` 自动脱敏手机号/工单号/敏感路径与客户代号）。
  - `emp <init|list|show|bind-brain|switch-role|lifecycle|bind-alias|okr-set|okr-checkin|kpi|report|risks|fleet|hitl-propose|sweep|calibration|shadow-*|lease-*|delegation-rollup|review-*>`: 数字员工身份档案、OKR/KPI 考核与日报/周报控制面（详见 §2.29）。
- **调用示例**:
  ```bash
  agent-body body manifest
  agent-body body vitals
  agent-body body awaken status --json
  agent-body body awaken pulse --dry-run true
  agent-body body awaken drivers
  agent-body body envelope --action write_file --target /etc/shadow
  agent-body body handoff --from-brain antigravity --goal "完成 PG WAL 调优验证" --next-step "跑 pgbench 对比"
  agent-body body resume --by-brain claude-code
  agent-body body heal --json
  agent-body body peers --json
  agent-body body runtime-mode
  agent-body body runtime-mode --set shadow_ab --mcp-profile dev
  agent-body body ab-compare "MultimodalExtractor" --limit 10
  agent-body body ab-report --window 7d
  agent-body body perf-snapshot --label golden-v1 --set-baseline
  agent-body body perf-snapshots --json
  agent-body body perf-reports --json
  agent-body body perf-report --vs-baseline true
  agent-body body perf-delete --kind snapshot --id <SNAP_ID> --json
  agent-body body perf-tune
  agent-body body metrics --format prometheus
  agent-body body sessions --ttl-secs 60
  agent-body body tool-stats --window-secs 3600 --sort-by p95
  agent-body body dashboard --ttl-secs 60 --top-n 5
  agent-body body branches [--restore <branch_id> --confirm]
  agent-body body evolution --window 7d --history 10
  agent-body body evolution --window 7d --snapshot --json
  agent-body body evolution --window 7d --features
  agent-body body evolution-collect
  agent-body body evolution-collect --mode deep --shadow-sample-rate 0.15
  agent-body body evolution-export --window 14d --json
  agent-body body issue-candidates --window 14d --min-count 3 --tier l1 --json
  agent-body body issue-draft --window 14d --out /tmp/ab-issue-draft.md --json
  agent-body body issue-mark --fingerprint ab-fp:0123456789ab --status muted --note "local env" --json
  agent-body body issue-submit --fingerprint ab-fp:0123456789ab --body-file /tmp/ab-issue-draft.md --json
  agent-body body undo-list --limit 20
  agent-body body undo-rollback --snapshot-id <ID> --dry-run true
  agent-body body preflight-edit README.md
  agent-body body taint-status
  agent-body body taint-clear <SESSION_ID>
  agent-body body task-claim task-001 --agent-id agy-1 --fencing-token 1
  agent-body body task-renew task-001 --agent-id agy-1 --fencing-token 1 --ttl-secs 300 --json
  agent-body body task-delegate --parent-agent agy-1 --child-agent agy-2 --tool body_fact_query --ttl-secs 300 --json
  agent-body body task-list
  agent-body body task-release task-001 --agent-id agy-1 --fencing-token 1
  agent-body body approval-request --action env_gc --target /tmp/demo --requested-by agy-1 --reason "清理过期目录" --json
  agent-body body approval-pending --json
  agent-body body approval-decide --request-id <APR_ID> --decision approved --decided-by ops-lead --json
  agent-body body saga-list --json
  agent-body body saga-compensate --saga-id <SAGA_ID> --client cli --json
  agent-body body change-window-status --json
  agent-body body approve --action env_gc --target /tmp/demo --ticket-ref INC-42 --bound-agent agy-1 --payload-sha256 <sha256> --risk-summary "清理过期测试目录"
  agent-body body receipt --session-id s-100 --ticket-ref INC-42 --agent-id agy-1 --file README.md --json
  agent-body body receipt --verify <RECEIPT_ID> --json
  agent-body body receipt --verify-file <RECEIPT_JSON_PATH> --json
  agent-body body idempotency-list --limit 20 --json
  ```

---

### 2.27 `uninstall` — 可逆无损卸载
- **说明**: 仅剥离 `agent-body` 在项目目录写入的受管标记区块与客户端 Hook 桥接条目（保留用户原有规则与自定义脚本）；可选 `--purge-data` 同步清理 `~/.agent-body/` 状态目录。
- **参数**:
  - `--out-dir <DIR>`: 项目根目录（若曾运行过 `init --out-dir .`）
  - `--purge-data`: 同时删除 `~/.agent-body/` 数据目录
  - `--dry-run`: 仅预览待清理项，不执行实际删除
- **示例**:
  ```bash
  agent-body uninstall --out-dir . --purge-data --dry-run
  agent-body uninstall --out-dir . --purge-data
  ```

---

### 2.28 精简发行版专用子命令（`probe` / `dba` / `kernel-minimal`）
零 C++/DuckDB 依赖的精简发行版共用内核四端派发器，支持以下专用 CLI 子命令：
- **`agent-body-probe`**（政务云 AIOps 探针，装配 8 个 `contrib` 扩展）：
  - `status` / `catalog` / `probe --root <PATH>` / `mcp` / `metrics [--format prometheus|json]` / `diagnose [--limit 20]` / `self-check`
- **`agent-body-dba`**（PG/达梦/人大金仓哨兵，装配 6 个 `contrib` 扩展）：
  - `status` / `catalog` / `probe --db-root <PATH> --os-root <PATH>` / `mcp` / `metrics [--format prometheus|json]` / `diagnose [--limit 20]` / `self-check`
- **`agent-body-kernel-minimal`**（纯微内核，0 `contrib` 扩展）：
  - `self-check`
```bash
agent-body-probe self-check
agent-body-probe metrics --format prometheus | head -n 20
agent-body-probe diagnose --limit 10
agent-body-dba probe --db-root /etc --os-root /proc
```

---

### 2.29 活体治理与自愈免疫新命令速查（`memory` / `asset` / `skill` / `fact manual` / `body session` / `feedback`）

> 以下全部旗标与子命令均已通过最新二进制 `--help` 实机核验。

```bash
# 1) 错误记忆分级降级、硬熔断、列表与平反恢复
agent-body memory demote <ID> --reason "端口已迁移"
agent-body memory demote <ID> --hard --reason "严重误导结论"
agent-body memory demoted --limit 20
agent-body memory restore <ID> --trust-level medium

# 2) 矛盾与修订记忆查询及原子权威覆盖（Append-Only 防成环血缘）
agent-body memory conflicts --limit 50 --json
agent-body memory override --keep <ID> --reason "确认现行有效"
agent-body memory override --supersede <OLD1> --supersede <OLD2> \
  --content "生产主库端口统一为 5433" --type decision --summary "PG 端口修订" --reason "变更完成"

# 3) 内容级与多模态语义切片查询
agent-body asset segments <PATH> --limit 50

# 4) 事实层元数据手工收工录入（asset/segment/segment-delete/node/node-delete/nodes/edge/edge-delete/edges）
agent-body fact manual asset -p /path/to/doc.pdf -t document -d "Q4 压测报告" -u "基线核对" --tags "bench,q4"
agent-body fact manual segment -p /path/to/doc.pdf --modality document --locator "page:3" -s "P99 延迟 4.2ms"
agent-body fact manual node --node-type project --label "agent-body" --summary "宿主机具身底座"
agent-body fact manual edge --source-id <SRC> --target-id <DST> --relation depends_on
agent-body fact manual edge-feedback --source-id <SRC> --target-id <DST> --relation causes --outcome interventional_verified --pre-state "p99=120ms" --intervention "add index" --post-state "p99=18ms"

# 5) SKILL 冷库托管与真实按需唤醒
agent-body skill audit --json
agent-body skill vault-park <SKILL>
agent-body skill wake <SKILL> --mode inject --conv-id <CONV_ID>
agent-body skill wake <SKILL> --mode stage --session-id <SID> --ttl-secs 3600
agent-body skill unstage all
agent-body skill vault-restore <SKILL>

# 6) 多 Agent 沉淀资产统一注册表与 4D 碰撞防重
agent-body skill artifacts --sync --json
agent-body skill collisions --json
agent-body skill check-create --kind script --name pg_slowlog_check --description "数据库慢查询巡检"
agent-body skill promote-canonical <ARTIFACT_ID>

# 7) 任务后临时实证环境与残留资源账本回收（reusable_env 自动写 <workspace>/note/ 后停服，可通过 --note-dir 指定）
agent-body body session register-resource <SID> --kind verify_process --port 18080 --purpose "压测验证"
agent-body body session resources <SID>
agent-body body session reclaim <SID>            # 默认 dry-run 预览
agent-body body session reclaim <SID> --apply    # 白名单安全回收

# 8) 活元数据 6D 反熵增巡检与自纠错（绝不删磁盘文件）
agent-body feedback anti-entropy --json
agent-body feedback anti-entropy --repair --dry-run
agent-body feedback anti-entropy --repair

# 9) v1.3.0 记忆血缘/品质治理与 M2 显式重编译屏障
agent-body memory detail <ID> --json          # 原文/品质剖析/父子血缘下钻
agent-body memory quality --json              # 活跃记忆品质分层 (golden/healthy/cooling/low)
agent-body memory boost <ID>                  # 正向加权高价值记忆
agent-body memory downweight <ID>             # 软降权（保留召回但下沉排序）
agent-body memory govern                      # 品质衰减、冷归档与淘汰治理（默认 dry-run，加 --apply 执行）
agent-body memory recompile --json            # M2 显式重编译屏障（重建 FTS5、推进 epoch、SHA-256 收据）

# 10) v1.4 B3 Opt-In Shell Shim 边界垫片（零 DB 启停，绝不改写 ~/.zshrc 或全局 PATH）
agent-body shim install [--commands git,docker,psql,cargo,curl] [--dir <DIR>] [--dry-run] [--json]
agent-body shim status [--dir <DIR>] [--json]
agent-body shim uninstall [--dir <DIR>] [--dry-run] [--json]

# 11) v1.4 B2 MCP Gateway 聚合代理（上游与钉扎见 config.toml [gateway]）
agent-body mcp --gateway --gateway-profile minimal

# 12) RFC 27 零编译四槽位基因包校验、幂等挂载、6 态达尔文记分卡与实证结晶导出
agent-body skill gene-validate examples/gene_packs/pg-dba/gene_pack.toml --json
agent-body skill gene-install examples/gene_packs/pg-dba/gene_pack.toml --enable-gateway --json
agent-body skill gene-scorecard examples/gene_packs/pg-dba/gene_pack.toml --since 2026-12-01T00:00:00Z --json
agent-body skill gene-crystallize examples/gene_packs/pg-dba/gene_pack.toml --source prod-cluster --out /tmp/pg-dba.crystallized.toml

# 13) RFC 31 FDE 岗位数字员工包（M1 核心闭环 + M2 多角色热切换与验收报告 + M3 盲区飞轮与去敏结晶导出）
agent-body body role init ./my-role-pack --role my-role --name "企业岗位数字员工" [--force] [--json]
agent-body body role ingest ./my-role-pack [--dry-run] [--allow-untrusted-text] [--json]
agent-body body role exam ./my-role-pack [--mode shadow] [--out-report report.json] [--record] [--json]
agent-body body role promote ./my-role-pack [--ticket FDE-001] [--approver lead] [--mount-config config.toml] [--enable-gateway] [--json]
agent-body body role recall <ROLE_ID> "<QUERY>" [--limit 5] [--include-superseded] [--json]
agent-body body role list [--json]
agent-body body role switch <ROLE_ID> [--reason "班次切换"] [--switched-by ops] [--mount-config config.toml] [--enable-gateway] [--json]
agent-body body role report <ROLE_ID> [--format json|markdown|html] [--out ./acceptance.html]
agent-body body role gaps <ROLE_ID> [--since <RFC3339>] [--limit 10] [--json]
agent-body body role export <DIR> --out <OUT_DIR> --sanitize [--alias-map <FILE>] [--force] [--json]
agent-body body role doctor <DIR|ROLE_ID> [--live] [--json]
agent-body body role diff <BASE_DIR> <TARGET_DIR> [--json]
agent-body body role gap-promote --role-id <ROLE_ID> --pack-dir <DIR> --gap-kind <zero_hit|guard_blocked|handoff_escalated> --target <QUERY_OR_ACTION> --patch-kind <exam_case|sop_draft> [--note <TEXT>] [--json]
agent-body body role clone <TEMPLATE_DIR> --out <OUT_DIR> [--bindings <FILE>] [--new-role-id <ROLE_ID>] [--allow-unresolved] [--json]
agent-body body role plugin-list [--plugins-dir <DIR>] [--json]
agent-body body role plugin-run <PLUGIN_ID> --role <ROLE_ID> [--plugins-dir <DIR>] [--params-json <JSON>] [--apply-pack-dir <DIR>] [--no-pin] [--json]

# 14) RFC 32 数字员工 DEID 身份、OKR/KPI 考核与零 Token 工作日报/周报（M1）
agent-body body emp init --tenant acme --role-family pg-dba --name "老王 DBA 值班员" [--seq 001] [--badge EMP-PG-001] [--owner digoal] [--role-id pg-dba-prod] [--brain-ref claude:sonnet-4] [--autonomy-tier L2_SUPERVISED] [--legacy-alias old-bot] [--json]
agent-body body emp list [--tenant acme] [--lifecycle probation|active|pip_restricted|retired] [--json]
agent-body body emp show <DEID|UID|BADGE|ALIAS> [--json]
agent-body body emp bind-brain <ID> --brain-ref gemini:pro-2.5 [--reason "成本优化"] [--actor digoal] [--json]
agent-body body emp switch-role <ID> --role-id pg-dba-prod [--reason "轮岗"] [--actor digoal] [--allow-unpromoted] [--json]
agent-body body emp lifecycle <ID> --to active|pip_restricted|retired [--reason "..."] [--actor digoal] [--ticket HR-001] [--json]
agent-body body emp bind-alias <ID> --alias old-agent-id [--actor digoal] [--json]
agent-body body emp okr-set <ID> --file okr.toml [--actor manager] [--json]
agent-body body emp okr-checkin <ID> --kr KR1 --value 1.0 [--period 2026-Q4] [--note "..."] [--evidence-ref ticket:1] [--signed-by manager] [--json]
agent-body body emp kpi <ID> [--since <RFC3339>] [--until <RFC3339>] [--period 2026-Q4] [--json]
agent-body body emp report <ID> [--cadence daily|weekly] [--since <RFC3339>] [--until <RFC3339>] [--format json|markdown|html] [--narrative] [--no-save] [--out ./weekly.html]
agent-body body emp risks <ID> [--since <RFC3339>] [--until <RFC3339>] [--json]
agent-body body emp fleet [--tenant acme] [--role-family pg-dba] [--lifecycle ...] [--since <RFC3339>] [--until <RFC3339>] [--period 2026-Q4] [--include-retired] [--format json|markdown|html] [--out ./fleet.html]
agent-body body emp hitl-propose <ID> [--period 2026-Q4] [--since <RFC3339>] [--until <RFC3339>] [--requested-by ops-lead] [--ttl-secs 86400] [--json]
agent-body body emp sweep [--cadence daily|weekly] [--tenant acme] [--min-interval-hours 20] [--max-per-sweep 10] [--apply] [--json]
agent-body body emp calibration [--period 2026-Q4] [--rubric alibaba_375|bytedance_8tier|huawei_ab_standard] [--rubric-file custom.toml] [--im-card feishu|dingtalk] [--json]

# 15) RFC 33 影子实习、可撤销自治租约、蓝图熔断与递归委托上卷
agent-body body role revoke-blueprint <ROLE_ID> [--pack-sha256 <SHA>] [--tenant <TENANT>] [--reason <REASON>] [--actor <ACTOR>] [--ticket <TICKET>] [--dry-run] [--demote-to-pip] [--json]
agent-body body emp shadow-record <ID> --case-ref <CASE_REF> --proposed <PROPOSED> [--proposed-steps <STEPS>] [--human <HUMAN>] [--human-steps <STEPS>] [--policy-breach] [--reviewer <REVIEWER>] [--notes <NOTES>] [--json]
agent-body body emp shadow-status <ID> [--min-samples <N>] [--min-agreement <RATE>] [--json]
agent-body body emp shadow-graduate <ID> [--actor <ACTOR>] [--ticket <TICKET>] [--min-samples <N>] [--min-agreement <RATE>] [--json]
agent-body body emp lease-grant <ID> --tier <L0_OBSERVE|L1_AUTONOMIC|L2_SUPERVISED> [--ttl-secs 86400] [--scope-note <NOTE>] [--granted-by <ACTOR>] [--ticket <TICKET>] [--json]
agent-body body emp lease-revoke <ID> [--lease-id <LEASE_ID>] [--reason <REASON>] [--actor <ACTOR>] [--json]
agent-body body emp lease-status <ID> [--json]
agent-body body emp delegation-rollup <ID> [--since <RFC3339>] [--until <RFC3339>] [--max-depth 8] [--json]

# 16) RFC 34 目标导向 OKR 360° 绩效考评与团队校准
# 标准闭环顺序：review-start -> review-self -> review-peer -> review-manager --finalize -> calibration
agent-body body emp review-start <ID> --period <PERIOD> [--cycle-kind monthly|quarterly|probation_end] [--peer <PEER>] [--opened-by <ACTOR>] [--json]
agent-body body emp review-self <ID> --period <PERIOD> --grade <S|A|B|C|D> --claim <CLAIM> [--evidence <EVIDENCE>] [--rca <RCA>] [--json]
agent-body body emp review-peer <ID> --period <PERIOD> --reviewer <REVIEWER> --case-ref <CASE_REF> [--accuracy 4] [--sla 4] [--handoff 4] [--safety 4] [--strengths <TEXT>] [--improvements <TEXT>] [--json]
agent-body body emp review-manager <ID> --period <PERIOD> --manager <MANAGER> --grade <S|A|B|C|D> [--score <SCORE>] [--rationale <TEXT>] [--finalize] [--hitl] [--json]
agent-body body emp review-list <ID> [--period <PERIOD>] [--viewer manager] [--json]

# 17) RFC 37 Wave 6 数字员工 A2A-Lite 能力名片与值班交接闭环
# 标准闭环顺序：card -> shift-dispatch -> shift-complete（校验 fencing_token + 自动验签 work_receipt）
agent-body body emp card <ID> [--json]
agent-body body emp shift-dispatch <ID> --task-id <TASK_ID> [--ticket <TICKET>] [--summary <TEXT>] [--ttl-secs <SECS>] [--delegate-to <TARGET>] [--allow-tool <TOOL>] [--allow-path <PATH>] [--json]
agent-body body emp shift-complete <ID> --task-id <TASK_ID> --fencing-token <TOKEN> [--session-id <SID>] [--ticket <TICKET>] [--file <PATH>] [--contract-id <CID>] [--summary <TEXT>] [--json]

# 18) RFC 40 CEO 经济账、HR 人才漏斗与 PIP、数字员工证据化自省闭环
# 标准闭环顺序：exec-summary / hr-funnel / pip-start -> pip-status -> pip-close / self-retro -> retro-commit -> retro-list
agent-body body emp exec-summary [--window 7d] [--hour-rate 65.0] [--mins-per-ticket 35.0] [--usd-per-1m-tokens 6.0] [--json]
agent-body body emp hr-funnel [--window 7d] [--json]
agent-body body emp pip-start <ID> --owner <OWNER> --reason <REASON> [--target-kpi 75.0] [--require-zero-redlines] [--min-tickets 3] [--min-followup-improved 0] [--due-days 14] [--json]
agent-body body emp pip-status <ID> [--window 14d] [--json]
agent-body body emp pip-close <ID> --pip-id <PIP_ID> --outcome <passed|extended|retired> [--note <NOTE>] [--json]
agent-body body emp self-retro <ID> [--window 7d] [--json]
agent-body body emp retro-commit <ID> [--window 7d] [--well <TEXT>] [--wrong <TEXT>] [--evidence-ref <REF>] [--root-cause <TEXT>] [--commit <CATEGORY:RULE>] [--json]
agent-body body emp retro-list <ID> [--limit 10] [--json]

# 19) SIEM 审计事件外发导出（JSONL / OTLP-JSON 文件或 HTTP/HTTPS Webhook）
agent-body audit siem-export [--format jsonl|otlp-json] [--output <PATH>] [--webhook-url <URL>] [--limit <N>] [--timeout-secs <SECS>]
```


