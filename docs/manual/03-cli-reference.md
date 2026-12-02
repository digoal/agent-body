# 03 — 全量 CLI 命令行实战字典（CLI Reference）

> **章节目标**: 提供 Agent Body 所有命令行子命令、参数选项、使用场景与真实执行输出的标准参考手册。

---

## 1. CLI 命令总览

```bash
agent-body [OPTIONS] <COMMAND>
```

| 顶级子命令 | 简要说明 | 适用场景 |
|---|---|---|
| `status` | 查看Agent 本体自身版本、数据库位置、资产/依赖边/进程统计 | 状态巡检与探活 |
| `tui` | 启动终端 ANSI 实时全景看板 | 终端实时运维观测 |
| `brief` | 一键获取宿主系统硬件、活跃任务、最近资产与记忆简报 | Agent 开工首调 |
| `place` | 咨询对象放置规范建议、列出规则或纠偏自演化学习 | 新建文件/工程防乱放 |
| `asset` | 资产分级扫描录入、手动注册与全文/语义检索 | 资产盘点与检索 |
| `env` | 硬件规格、活跃动态任务进程、网络端口防撞检测 | 运维排障、资源防撞 |
| `memory` | 跨会话长期记忆写入、混合 RRF 检索与矛盾仲裁审计 | 知识与决策沉淀 |
| `mcp` | 启动标准 JSON-RPC 2.0 stdio MCP 服务端（43 工具） | 供 Agent 客户端挂载 |
| `daemon` | 启动常驻后台守护主循环 (实时文件监听 + 60s 进程轮询 + 1800s 深度巡检) | 系统服务守护 |
| `links` | 查询 `L1/L2/L3` 分层加权拓扑、导出 Mermaid、推演爆炸半径、断链修复与 CodeGraph 联动 | 改动代码前影响分析 |
| `changes` | 查看自某个时间点以来的宿主环境变更历史 | 开工前了解环境变动 |
| `close` | 会话完工结算、清理临时测试资产、归档沉淀长期记忆 | 会话结束自洁 |
| `gc` | 安全清理白名单临时目录过期文件与诊断孤儿进程 | 宿主环境自洁 |
| `fact` | 只读查询宿主机物理事实图谱（工具能力/进程端口/自动化/资料） | 零幻觉客观事实探查 |
| `storage` | 查看当前存储后端并执行 SQLite/PG/DuckDB 热迁移或分析副本同步 | 多引擎存储管理与迁移 |
| `coordination` | 管理跨 Agent 资源协作锁、等待队列唤醒与 WFG 死锁检测 | 多 Agent 防踩踏协同 |
| `preflight` | 运行时环境与系统依赖完整性预检（支持 `--json`） | 部署前与 CI/CD 校验 |
| `web` | 启动内嵌 Web UI 2.0 昼夜蓝图可视化大屏与 REST/SSE 服务 | 浏览器监控与路演 |
| `hooks` | 触发 AOPCC Pre/Post Hook 门禁（含 `<2ms` 碰壁自愈）与生成客户端钩子 | 客户端工作流集成 |
| `analytics` | 基于 DuckDB 列存统计变更热力图、趋势与 Parquet/CSV 导出 | 宿主时序聚合分析 |
| `mcp-catalog` | 扫描与路由宿主机客户端已纳管 MCP Server（密钥脱敏） | 生态目录管理 |
| `skill` | 扫描 120+ SKILL 目录并按 Token 预算防爆路由 Top-K | 防止大模型上下文爆炸 |
| `service` | 管理外部可用服务通讯录与轻量健康探活 | 外部服务目录治理 |
| `mesh` | 轻量多机联邦 `MeshEnvelope v1.0`：跨机图谱、HMAC 签名对话与沙盒文件投递 | 多机集群联动 |
| `platform` | 跨平台原生探针查看本机硬件、端口与自动化任务 | Linux/macOS/Windows 探测 |
| `demo` | 真引擎路演场景演示、ROI 核算与 43 工具黑白屏对齐自检 | 产品路演与一致性验证 |
| `bench` | 运行 `v4.1` 实证 Benchmark（`W1~W22` / `M1~M6` / `DQ1~DQ12` / `COMP-C1~C4`）与 `PR-01~16` 账本 | 实证效能评测与回归对比 |
| `feedback` | `user_feedback.md` 双向管理、`reconcile` 新鲜度对账与 `P1~P5` 五点自进化探针 | 反馈闭环与自进化体检 |
| `audit` | 双域全链路行为审计 (`IN_AGENT` + `OUT_OF_AGENT`)、DuckDB OLAP 与自进化 | 行为溯源与数据驱动进化 |
| `body` | Agent 本体中枢：`manifest` / `vitals` / `envelope` / `handoff` / `resume` / `heal` / `peers` / `perf-*` | 跨大脑连续性、稳态治理与 AWR 诊断 |

---

## 2. 详细子命令与实操指南

### 2.1 `status` — 系统状态与统计
- **说明**: 显示当前Agent 本体的基础运行信息与数据库统计。
- **示例**:
  ```bash
  agent-body status
  ```
- **真实输出**:
  ```text
  ╔═══════════════════════════════════════════════════════╗
  ║      Agent Body (Rust 版) — 系统状态          ║
  ╚═══════════════════════════════════════════════════════╝
  版本:           v1.1.0 (<git-commit>, linux/x86_64)
  数据目录:       "<user_home>/.agent-body"
  数据库文件:     "<user_home>/.agent-body/body.db"
  已纳管资产数:   26091
  依赖关系边数:   6407 条
  放置规范规则:   8 条
  分级扫描策略:   12 条
  当前动态进程:   96 个
  ```

---

### 2.2 `brief` — 宿主环境开工简报与乐观直通契约
- **说明**: 聚合硬件、动态进程、资产、长期记忆与 **AOPCC 开工乐观直通租约** (`<= 120 tok`)，默认走 `BriefAssembler` 三位一体组装。
- **参数**:
  - `-q, --query <QUERY>`: 任务查询意图关键词
  - `-s, --session-id <ID>`: 会话 ID（用于召回本会话关键决策）
  - `-b, --budget-tokens <N>`: Token 预算上限（默认 1500）
  - `--legacy`: 兼容旧版极简动态扫描输出
- **示例**:
  ```bash
  agent-body brief
  agent-body brief --query "PostgreSQL 调优" --budget-tokens 1200
  ```

---

### 2.3 `place` — 规范放置建议
提供两大子命令：`suggest` 与 `rules`。

#### (1) `place suggest`
- **参数**:
  - `-t, --type <TYPE>`: 对象类型（`project`, `script`, `skill`, `note`, `tmp`, `src`）
  - `-n, --name <NAME>`: 对象名称
  - `-i, --intent <INTENT>`: 对象用途与预期生命周期
  - `-s, --security <LEVEL>`: 保密级别（默认 `internal`，可选 `public`, `confidential`, `secret`）
- **示例**:
  ```bash
  agent-body place suggest --type script --name sec_scanner --intent "抓取美股财报"
  ```
- **真实输出**:
  ```text
  ╔═══════════════════════════════════════════════════════╗
  ║             Agent Body 对象放置与路径建议                ║
  ╚═══════════════════════════════════════════════════════╝
  推荐目标路径:   "/root/new/shared_proj/sec_scanner/"
  命中规范规则:   shared_tools
  规则理由:       长期沉淀的可复用脚本与程序库
  命名建议:       推荐命名格式: {name}/
  冲突状态:       ✅ 路径空闲可用
  伴随开发指引:
    * 建立独立子目录，配备 README.md 与入口脚本，严禁硬编码敏感信息
    * 工程规范: 建议在同目录下配备 README.md 说明用途、依赖库及执行示例。
  ```

#### (2) `place rules`
- **说明**: 查看Agent 本体内置的 8 大宿主机目录放置规范字典。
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
    "recommended_free_ports": [23, 24, 25],
    "advice": "⚠️ 端口 22 已被进程 'sshd' (PID: 957, 用户: root) 占用，命令行: sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups。为避免服务冲突与踩踏，建议改用推荐空闲端口: [23, 24, 25]"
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
提供 `add` 与 `search` 子命令。

#### (1) `memory add`
- **参数**:
  - `-t, --type <TYPE>`: 类型（`decision`, `task`, `experience`, `preference`, `fact`, `note`）
  - `-c, --content <TEXT>`: 记忆正文
  - `-s, --summary <TEXT>`: 一句话摘要
  - `--fact-key <KEY>`: 可选逻辑事实键（启用 `pg_tx` 时自动触发双时态写穿覆盖旧版）
  - `--evidence-tier <TIER>`: 可选证据分层（`L1_EXPLICIT` / `L2_STRUCTURAL` / `L3_SEMANTIC`）
  - `--expected-epoch <N>`: 可选严格乐观锁 CAS 期望 `tx_epoch`（不匹配即返回 `MVCC_EPOCH_CONFLICT`）
- **示例**:
  ```bash
  agent-body memory add -c "决定选用 Rust 编写核心守护进程" -s "选型决策" --fact-key "arch:daemon_lang" --evidence-tier L1_EXPLICIT
  ```

#### (2) `memory search`
- **参数**:
  - `<QUERY>`: 搜索关键词或语义描述
  - `-l, --limit <N>`: 限制返回条数（默认 10）
  - `--hybrid`: 是否启用 Ollama 向量 + FTS5 混合 RRF 检索（默认为 true）
  - `--as-of-epoch <N>`: 可选双时态逻辑纪元时间旅行回放（仅查询 `tx_epoch <= N` 视图）
  - `--include-history`: 是否包含已覆盖的历史双时态事件版本
- **示例**:
  ```bash
  agent-body memory search "Rust 选型" --hybrid
  agent-body memory search "pg_port" --as-of-epoch 12 --include-history
  ```
- **真实输出**:
  ```text
  记忆搜索结果 (混合模式 RRF, 共 1 条):
    - [decision] 决定选用 Rust 1.99 与 SQLite 编写 Agent Body 核心进程 [RRF: 0.0164] (ID: mem-82ecbb7b-6e9d-4ab2-bf6a-d596561299a6)
  ```

---

### 2.6 `links` — 关联依赖、分层图谱与爆炸半径
提供 `query`, `graph`, `impact`, `audit`, `repair`, `codegraph` 六大子命令，支持 **`L1_EXPLICIT` / `L2_STRUCTURAL` / `L3_SEMANTIC`** 多维证据分层有向加权图谱。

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
  agent-body links impact /root/new/shared_proj/test.py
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

#### (4) `links codegraph <PATH> [SYMBOL]`（CodeGraph 宏微联邦联动）
- **说明**: 跨层联动局部工程内的 CodeGraph 代码图。在不传递 SYMBOL 时输出项目代码图概览；传递 SYMBOL 时输出函数/符号级代码调用方列表（包含文件路径与行号）。
- **示例**:
  ```bash
  agent-body links codegraph /root/new/src/hk2
  agent-body links codegraph /root/new/src/hk2 interactive
  ```

#### (5) `links repair`（断链智能修复与重定向推演）
- **说明**: 基于文件名相似度、Git 历史与代码指纹定位已迁移/重命名的断链目标，生成 diff 修复补丁，并支持一键替换修复。
- **参数**:
  - `--apply`: 自动修改源文件并更新关联表。
- **示例**:
  ```bash
  agent-body links repair
  agent-body links repair --apply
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
  - `--clean-temp`: 是否清理 `/root/new/tmp/` 下临时文件（默认 true）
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
      "/root/new/tmp/test_truncation.py",
      "/root/new/tmp/test_zoom.sh",
      "/root/new/tmp/test_todo_lifecycle.py",
      "/root/new/tmp/test_atomic.py"
    ],
    "changes_summary": "### 宿主环境变更回溯 (Changes Summary)\n\n> 最近记录数: `0`\n\n*(期间环境平稳，未检测到任何资产或服务变动)*\n",
    "saved_memory_id": "mem-session-e2d36c85-d5e8-4ce1-b3f8-1397e79459ea"
  }
  ```

---

### 2.9 `place learn` — 放置规范自演化
- **说明**: 聚类分析历史资产分布与创建事件，自动推演发现潜在的新放置规则候选，并支持一键采纳持久化。
- **参数**:
  - `-m, --min-samples <N>`: 聚类最小样本数（默认 3）
  - `--accept`: 自动采纳并入库所有发现的规则候选
- **示例**:
  ```bash
  agent-body place learn
  agent-body place learn --accept
  ```

---

### 2.10 `gc` — 宿主垃圾回收与孤儿进程诊断
- **说明**: 安全扫描 `/root/new/tmp/` 超期孤儿临时文件与后台僵尸测试进程，支持预览与清理。
- **参数**:
  - `--tmp-dir <DIR>`: 待清理的临时目录路径 (强制安全白名单，默认 `/root/new/tmp`)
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
  - `--tx-status`: 查看 PG 事务海马体健康态、当前 `tx_epoch`、活跃事件/分段及降级状态
  - `--tombstone-fact-key <KEY>`: 对指定逻辑键执行写穿墓碑逻辑删除（清除所有向量/分段召回）
  - `--sleep-action <status|run|dry_run|pause|resume>`: 控制 `L1_AUTONOMIC` 空闲睡眠整理（配合 `--force` 可立即触发）
  - `--fast-weight-action <status|lineage|compact|unlearn|rollback>`: Phase 78 方案 B 旁路快权重控制
  - `--target-epoch <EPOCH>` / `--snapshot-id <UUID>` / `--base-model-id <ID>` / `--adapter-kind <KIND>`: 分别配合 `rollback` / `lineage` / `compact` / `unlearn` 使用
- **示例**:
  ```bash
  agent-body memory audit
  agent-body memory audit --archive-id mem-01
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
- **说明**: 管理与查看跨 Agent 资源互斥锁，支持排他/共享模式、目录递归互斥与超时死锁强制解除。
- **子命令**:
  - `list`: 列出当前生效中的活跃协作锁 (`--resource-type <TYPE>`)
  - `release --lock-id <ID>`: 手动释放指定资源锁
  - `gc`: 回收所有已超期的过期死锁
- **示例**:
  ```bash
  agent-body coordination list
  agent-body coordination release --lock-id "lock-port-8080" --holder-agent "agent-1"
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
  - `read-ledger <CONV_ID> [--clear] [--json]` (Phase 82):
    - 零 DB 查看或清空指定会话的 `Session Read Ledger` 读账本统计。
  - `token-audit [--session <ID>] [--path <FILE|DIR>] [--latest 1] [--compact-only] [--no-cache] [--json]` (Phase 83):
    - 基于 `transcriptPath`（自动优先读取未截断 `transcript_full.jsonl`）按字节游标增量归因各工具输出字节、估算 Token、`distill` 精确实测省流、`ReadLedger` 拦截与当前动态水位档位（同步提供 Web 只读端点 `GET /api/v1/hooks/token-audit`）。
  - `replay-bench [--session <ID>] [--path <FILE|DIR>] [--latest 3] [--compact-only] [--context-window <TOK>] [--json]` (Phase 84):
    - 基于历史 `transcriptPath` 做零 SQLite、零宿主写盘副作用的离线三组消融回放（Baseline 裸跑 vs Static Normal vs Dynamic Watermark），量化 `distill`/Token Guard/大文件切片/`ReadLedger` 省流、Outline/水位提示注入开销、Prefix Cache 100% 保持状态与失败堆栈保真率（同步提供 Web 只读端点 `GET /api/v1/hooks/replay-bench`）。
- **示例**:
  ```bash
  agent-body hooks generate --client agy --dry-run
  agent-body hooks generate --client claude --dry-run
  agent-body hooks pre --tool-name run_command --args '{"command":"psql -p 5432"}'
  agent-body hooks post --tool-name write_file --args '{"path":"/root/new/work/demo.rs"}'
  agent-body hooks post --tool-name run_command --args '{"command":"psql -p 9999"}' --success=false --error-output "Connection refused"
  echo '{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"Cargo.toml"}}' | agent-body hooks bridge pre_tool --client claude
  agent-body hooks token-audit --latest 3
  agent-body hooks replay-bench --latest 3 --context-window 200000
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
  agent-body analytics export --table assets --output-path /root/new/tmp/assets.parquet
  ```

---

### 2.18 补充子命令速查（1:1 映射补齐）
- `agent-body asset register --path <PATH> --type <TYPE> [--description <DESC>]`：手动向Agent 本体登记单个文件或目录资产（对应 `body_asset_register`）。
- `agent-body asset search <QUERY> [--limit 20] [--detail-level micro|standard|full] [--asset-type <TYPE>] [--modality <MOD>] [--kv-filter key=val] [--graph-hops 1] [--no-fuzzy] [--no-links]`：全信号 Omni-RRF + 知识网络检索纳管资产（对应 `body_asset_search`）。
- `agent-body asset scan <PATH> [--enrich-with-ollama] [--enrich-limit 50] [--mine-knowledge] [--extract-knowhow] [--backfill-multimodal]`：白黑名单分级扫描目录，提取纯 Rust 多模态 L1A v2.0 元数据并可选执行存量回填与原子 Know-How 抽取（对应 `body_asset_scan`）。
- `agent-body coordination acquire -t <TYPE> -i <ID> [-s exclusive|shared] [-a <AGENT>] [--ttl-seconds 300]`：申请资源协作锁（对应 `body_lock_acquire`）。
- `agent-body coordination wait -t <TYPE> -i <ID> [--wait-timeout-ms 5000]`：排队等待并唤醒获取协作锁，内置 WFG 死锁环路拦截（对应 `body_lock_wait`）。
- `agent-body coordination deadlock`：执行 Wait-For Graph 全局死锁与等待队列检测（对应 `body_lock_deadlock_check`）。
- `agent-body close <SESSION_ID> [--dry-run]`：会话结算，增加 `--dry-run` 预览开关（对应 `body_session_close`）。

---

### 2.19 `mcp-catalog` / `skill` / `service` — 生态认知与 Context 防爆路由器 (Phase 16)
- `agent-body mcp-catalog <scan|list|route>`: 扫描宿主机客户端 MCP 配置（强制脱敏密钥）、列清单与按意图检索（对应 `body_mcp_catalog`）。
- `agent-body skill <scan|list|route>`: 扫描宿主机 130+ SKILL 目录，按 `--budget-tokens` 渐进式路由 Top-K SKILL 路径，防止 Context 膨胀（对应 `body_skill_route`，示例：`agent-body skill route "PostgreSQL调优" --budget-tokens 500`）。
- `agent-body service <register|list|query|check|bootstrap>`: 管理外部可用服务通讯录与轻量健康探活（对应 `body_service_contact`）。

---

### 2.20 `platform` / `mesh` — 跨平台原生探针与 `MeshEnvelope v1.0` 联邦协同 (Phase 18 & 41)
- `agent-body platform <info|ports|services>`: 使用运行时 `PlatformProbe`（Linux `/proc`+systemd、macOS `lsof`+launchd、Windows `netstat`+schtasks）查看本机监听端口与自动化任务。
- `agent-body mesh <peers|local|ping|facts|locks|port|acquire|graph|dialogue-send|dialogue-inbox|dialogue-ack|transfer-send|transfer-inbox|transfer-accept|transfer-reject>`: 基于 `MeshEnvelope v1.0`（HMAC-SHA256 签名 + `+-300s` 防重放）支持跨节点只读/租约锁协同、跨机图谱联邦探查（`graph`）、双向脱敏对话（`dialogue-*`）与 `<=10MB` `~/.agent-body/mesh_inbox/` 沙盒投递（`transfer-*`）（对应 `body_mesh_query`）。

---

### 2.21 `demo` — 路演场景演示与黑白屏同步自检引擎 (Phase 22)
- `agent-body demo <list|run <scenario_id>|roi|parity|reset>`: 列出或用真实宿主机引擎执行 7 大黄金路演剧目（`scene-1`~`scene-7`）、核算实时商业价值 ROI、检查 43 工具黑白屏同步矩阵，或一键清理 `demo:*` 沙盒锁（对应 `body_demo_scenario`）。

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

  - **版本 / Commit**: `v1.1.0`
  - **评测套件**: `full` · **总耗时**: `~2s`
  - **报告 SHA-256 存证指纹**: `19e4777aefde296b80bb36e2b1099905442c4f7d3bf797dd3630411113b8bbea`
  - **SLA 总检门禁**: ✅ PASS

  | 指标维度 | 基线 (Without Agent Body) | 本体赋能 (With Agent Body) | 净收益 |
  |---|---:|---:|---:|
  | **Prompt Token 消耗** | 76690 tok | 1381 tok | **-98.20%** (75309 tok saved) |
  | **事前拦截风险数** | - | - | **16 次** |
  | **阻断垃圾噪音文件** | - | - | **379 个** |
  ```
  > 💡 **指标解读**: 当前 Benchmark 已演进至 **`v4.1`**，覆盖 `W1~W22`（含分层图谱 `W13`、Mesh 防重放 `W14`、AOPCC 自适应并发 `W15`、双域审计 `W16`、跨大脑连续性 `W17`、AWR/ADDM 诊断 `W18`、多模态/Know-How 回填 `W19`、PG 事务记忆 MVCC 写穿与透明降级 `W20`、`L1_AUTONOMIC` 空闲期睡眠整理与不可预测查询自动旁路 `W21`、方案 B 快权重血缘门禁/定向遗忘/epoch 回滚与 `Continuity v2` 热挂 `W22`）、6 项微基准（`M1~M6`）、12 项质量/AWR/Shadow A/B/睡眠整理纯净度/快权重血缘门禁（`DQ1~DQ12`）及 `COMP-C1~C4` 竞品同机对标，全量满足「既省 Token × 上下文质量不降反升」帕累托双门禁。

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
- **这是什么**: 查询 `IN_AGENT`（接入调用）与 `OUT_OF_AGENT`（守护巡检/Watcher 60s 折叠/GC/修复/对账）双域审计流水，触发 DuckDB OLAP 聚合与基于审计流的 AOPCC 租约自进化（对应第 42 个 MCP 工具 `body_audit_query`）。
- **子命令与参数**:
  - `summary [--window 24h|7d|30d|all] [--days <N>]`: 查看双域审计事件与拒绝分布统计。
  - `query [--domain IN_AGENT|OUT_OF_AGENT] [--limit <N>]`: 查询脱敏审计事件明细。
  - `evolve`: 基于历史审计流运行 AOPCC 租约自适应阈值自进化。
  - `export --output-path <PATH>`: 导出审计流水 CSV/Parquet 数据集。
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
- **鹰眼行为全景诊断 (Phase 86, ISSUE #60)**:
  - `audit eagle session [--path <FILE>] [--client agy|claude] [--agent-id <ID>] [--json]`: 微观单会话画像（时间线统计、Top 工具、水位曲线、交互边）。
  - `audit eagle agent [--agent-id <ID>] [--client agy|claude] [--latest 10] [--window 30d] [--json]`: 宏观跨会话聚合（按 `agent_id` 汇总；无归属历史数据归入 `legacy`）。
  - `audit eagle trend [--agent-id <ID>] [--latest 10] [--window 30d] [--json]`: 按日趋势（calls / failures / out_bytes / est_tokens）。
  - `audit eagle diagnose [--path <FILE>] [--client ...] [--agent-id <ID>] [--latest 5] [--json]`: 运行 R1~R7 确定性规则并输出 `efficiency` / `stability` / `context_quality` 三项透明评分（公式与扣分项公开）。
  - `audit eagle export --output <FILE> [...]`: 导出标准化 `EagleEvent` JSON（只含元数据与 `ref_hash`，不含会话正文）。
  - `audit eagle efficiency [--agent-id <ID>] [--window 7d] [--top-n 10] [--json]`: **Agent 效能画像与浪费点归因**（Phase 90）：Token 账（审计事件口径与有效性账本口径分列，禁止相加）+ 任务 Loop 画像（动作重复率 / 失败重试 / 本体依赖度）+ Context 质量（召回零命中 / 大输出 / 蒸馏率）+ `pg_stat_statements` 风格动作指纹 Top-N + 浪费点 Top-N（每条含证据与处置处方）。
  - `audit eagle remedy --conv-id <ID> [--apply] [--json]`: **会话级效能处方**（Phase 91）：对指定会话（`conversationId`）做浪费归因，输出带数字证据与面向动作性质的处置处方；`--apply` 会把处方写入既有 `rx_cache` 通道（下一轮 `PreInvocation` 注入 Agent 上下文）并沉淀为 `memories(type=experience)`。本体占位会话（`mcp-live` / `hook-live` / `default`）无回灌通道，不开处方。
  - `audit eagle effect [--conv-id <ID>] [--json]`: **处方疗效度量**（Phase 92）：回答「处方回灌后浪费形态是否真的下降」。按对齐观测窗（before `[T-300s,T]` / after `[T+1s,T+301s]`）比较同一浪费形态的命中率，输出六类判定（有效 / 改善 / 无效 / 恶化 / 数据不足 / 待观测）与**可判定有效率**。口径：前后对比、非严格 A/B（无对照组、无随机化）；after 窗未走满或样本不足一律判「数据不足」，绝不把「没数据」当成「有效」。疗效账本落 `~/.agent-body/eagle_effects.jsonl`。
  - `audit eagle baseline [--agent-id <ID>] [--capture] [--json]`: **Agent 级画像基线与劣化告警**（Phase 93）：把「此刻的画像」与「历史基线」对比，回答「这个 Agent 是变好了还是变差了」。当前画像（固定 `24h` 滚动窗口）与历史快照**各指标中位数**基线逐项比较，输出总判定（劣化 / 改善 / 稳定 / 基线不足 / 数据不足）+ 判定理由 + 逐指标偏差表 + 劣化告警清单（每条带证据与处置处方）。口径纪律：**双闸门**判定（相对变化率 ≥1.3x 且绝对变化量达标才算劣化）、基线快照 <3 份或当前事件 <20 条一律不下结论、滚动窗口相互重叠故偏差偏保守。`--capture` 先采集一条快照再出报告（默认只读）；快照账本落 `~/.agent-body/eagle_snapshots.jsonl`。
  - `audit eagle attribution [--conv-id <ID>] [--json]`: **处方归因分析**（Phase 94）：回答「处方回灌后观察到的降幅，究竟是处方的功劳，还是会话自身漂移」。用**观察性双重差分（DiD）**：处理组 = 被处方针对的动作形态，对照组 = 同期同会话**未被任何处方针对**的同口径形态；`DiD = 处理组变化 − 对照组变化`，净差 ≤ −10pp 判「可归因」。输出总览（处方数 / 可归因 / 不可归因 / 反向 / 无对照 / 数据不足 / 待测 + 净贡献率 + 平均净差）与逐条归因（处理组 before→after、对照组 before→after、净差、判定、说明）。口径纪律：**无随机化**（观察性准实验，结论只表述为「与处方相关的净降幅」）、**设计偏向低估**（宁可判「不可归因」也不虚报贡献）、对照组 before 窗零命中则剔除、同窗内被其它处方针对过的形态排除、聚合口径（`large_output`）无同口径对照不归因。归因是**只读**分析，不写账本。
  - `audit eagle contribution [--agent-id <ID>] [--days <N>] [--json]`: **本体净贡献趋势**（Phase 95）：回答「过去 N 天，本体累计替 Agent 省了多少」。把 Phase 94 的逐条 DiD 归因按 **UTC 自然日 / 按 Agent** 聚合成时间序列，输出：累计**避免**次数、累计**反向超额**次数、**累计净贡献次数**（= 避免 − 超额）、净贡献 token 估算（无计量时报「不可估」而非 0）、归因率、窗口趋势（增强 / 走弱 / 持平 / 样本不足）、按日曲线与 Agent 维度份额。口径公式 `A = −after 基数 × DiD 净差`（与 Phase 94 同一套指纹级统计，`token` 口径与 DiD 口径共用同一事件过滤实现）。纪律：**估计值非实测**、**同会话相邻窗可能重复计量**（逐条打标）、**观察性 DiD 偏向低估**、**反向照记不丢弃**、**无对照不下结论**、**UTC 日桶**、**截断必披露**。`--days` 缺省 7，最大 90。
  - `audit eagle roi [--days <N>] [--json]`: **本体净值账**（Phase 96）：回答「本体自己烧了多少？省下的够不够覆盖它自己？」。输出三段：① **收益**（两套口径并列：A = DiD 实测反推净避免 token，偏保守；B = 有效性账本规则裸奔基线节省 token，偏乐观）；② **成本**（① 注入 Agent 上下文的 token（实测 pop 记账 / 重建估计双口径分列）② 本体自身 MCP 调用输出 token ③ 本体处理延迟 P95/均值——**单列不折算成 token**，且区分「未记录耗时」与「零耗时」）；③ **净值**（处方链自净收益 = A − ①、全本体净收益 = B − ① − ②，附 ROI）。口径纪律：**收益与成本必须同口径成对**（三套口径不可相加 / 不可互相替代）、**净值为负即如实报负**并指出最大成本项、**延迟不换算 token**、**全局口径不做 Agent 拆分**（拆一半比不拆更危险）。
  - `audit eagle experiment [--days <N>] [--json]`: **随机化对照组**（Phase 97）：回答「处方到底是不是**导致**了 Agent 少浪费」。Phase 94 的 DiD 是观察性准实验（对照组是同期同会话的「替身」而非随机分配），本命令用**真随机 A/B** 把相关升级为因果：会话按 `sha256(salt|conv_id)` 确定性分组，延迟臂的处方照常生成、照常沉淀经验，**只是延后投递**（到期必投，投不出去记 `expired` 并披露，不剥夺）。⚠️ 实践代价：会话通常在延迟时长内结束，故延迟常表现为「**这一轮不给指引**」——这是实验开启的真实代价，用 `token_guard_eagle_ab_control_pct` 调节比例。输出：① **随机化 ATE**（因果）② **观察性 DiD 估计**（相关）③ **安慰剂估计**（延迟臂真实效应为 0，应为 0）与**偏差 = ② − ①**（同子集校准），外加两臂会话/分配/可判定数与**差分流失率**、延迟臂投递状态（已投递 / 待投递 / 已过期 / 预算挤掉）、治疗落地核实计数。口径纪律：**随机化只保证分组无偏**（不保证样本有代表性）、**延迟不是剥夺**、**延迟时长必须 > 结局窗**、**对照组即安慰剂**（假阳性必须单列）、**两个数都报不得只报有利的**、**主估计不做选择性排除**、**统计单元 = 随机化单元 = 会话**、**实验默认关闭**（开启即知情同意）。`--days` 缺省 7，最大 90。
  - `audit eagle mechanism [--days <N>] [--mechanism <guard|distill|read_ledger>] [--json]`: **机制级随机实验**（Phase 98）：回答「本体自己省 token 的那三个机制（Token 守卫 / 输出蒸馏 / 重复读拦截）到底省了多少」——Phase 97 的随机化只覆盖 Eagle 处方一条链，机制侧此前只有 `PR-01~PR-16` 规则的**假设裸奔值**（偏乐观）。本命令把随机化扩到机制级：会话按 `sha256(salt|机制|会话)` 确定性分组（各机制**臂间独立**），延迟臂的机制在延迟窗内**不生效**、到期**自动恢复**（决策类机制没有「文本晚到」语义，只能是「本会话不生效」）。输出：① **随机化 ATE**（结局窗内该机制所辖动作的**实际输出 token**，**正值 = 机制省下的 token**，与 Phase 97 符号相反）② **本体反事实估算**（立即臂已生效干预的节省估算）③ **安慰剂**（标签打乱重算 200 轮的 \|ATE\| 分布）与**偏差 = ② − ①**（直接量化「本体自估比因果效应高估/低估了多少」），另给「其它机制均在立即臂」的**干净对比**、两臂可判定率与延迟臂机制状态。口径纪律：**三套口径不可相加**、**outcome 缺失即不可估不拿 0 充数**、**机制间耦合未消除**（outline 随 guard 同臂）、**反馈回路偏保守（效应偏向低估）**、**实验默认关闭**（开启即知情同意）。`--days` 缺省 7，最大 90。
  - Web 只读端点：`GET /api/v1/eagle/session`、`GET /api/v1/eagle/agent`、`GET /api/v1/eagle/diagnose`、`GET /api/v1/eagle/efficiency`、`GET /api/v1/eagle/contribution`（Phase 95 本体净贡献趋势）、`GET /api/v1/eagle/roi`（Phase 96 本体净值账）、`GET /api/v1/eagle/experiment`（Phase 97 随机化对照组）、`GET /api/v1/eagle/mechanism`（Phase 98 机制级随机实验）；MCP `body_audit_query` 支持 `view="eagle"`（`mode=session|agent|diagnose`）、`view="efficiency"`（Agent 效能画像，返回体含 `remedies` 会话处方数组与 `effects` / `effect_summary` 疗效字段）与 `view="baseline"`（Phase 93 画像基线与劣化告警报告）与 `view="attribution"`（Phase 94 处方归因报告：`summary` 净贡献率 + `attributions` 逐条 DiD 结论）与 `view="contribution"`（Phase 95 本体净贡献趋势报告：`summary` 累计净额与趋势 + `daily` 日度曲线 + `by_agent` Agent 维度 + `records` 逐条明细 + `discipline` 诚实性纪律清单；用 `days` 指定窗口天数 1~90）与 `view="roi"`（Phase 96 本体净值账报告：`summary` 收益/成本/净值/判定 + `discipline` 9 条诚实性纪律清单；用 `days` 指定窗口天数 1~90）与 `view="experiment"`（Phase 97 随机化对照组报告：`summary` 三个数（ATE / 观察性 DiD / 安慰剂）+ 偏差 + 两臂统计 + `discipline` 10 条诚实性纪律清单 + `records` 逐条明细；用 `days` 指定窗口天数 1~90）与 `view="mechanism"`（Phase 98 机制级随机实验报告：`summary` 三个数（① 随机化 ATE 因果 / ② 反事实估算 / ③ 安慰剂）+ 偏差（② − ①）+ 干净对比 + 两臂会话级统计 + `discipline` 12 条诚实性纪律清单 + `records` 逐会话明细；用 `days` 指定窗口天数 1~90、`mechanism` 指定机制）。
  - **ed25519 签名**：`identity.sign = true`（或环境变量 `AGENT_BODY_AUDIT_SIGN=1`）后，每条链条目的 `hash` 会被签名并附带公钥（`sig`/`pubkey`，不参与哈希，旧账本仍可校验）。私钥为 `~/.agent-body/audit_signing.key`（0600，`AGENT_BODY_AUDIT_KEY` 可改路径，首次使用自动生成；请自行备份、不要入库）。
  - `audit verify --require-signed` 要求每条带有效签名；`audit verify --pubkey <hex>` 钉扎受信公钥（隐含要求签名）。**只有钉扎公钥或带外保存公钥，才能防住“攻击者重算整链并换成自己的密钥”**。
  - 边界：同一 client+profile+workspace 共享一个 `agent_id`，实例以 `session_id` 区分；签名防的是没有私钥的篡改者，私钥与账本同机泄露则无法防；签名只保证条目事后不被伪造，不保证写入前内容真实。

---

### 2.26 `body` — Agent 本体中枢（六器官自省、五维稳态与跨大脑接力，Phase 44）
- **这是什么**: 面向脑体分离架构的 Agent 本体主控制命令族，提供确定性 `body_id` 自省、五维稳态体检、四级自治包络评估、跨大脑 `<300 tok` 接力胶囊写入/恢复与 `L1_AUTONOMIC` 反射自愈（对应第 43 个 MCP 工具 `body_state`）。
- **子命令与参数**:
  - `manifest [--json]`: 输出 `body_id`、宿主指纹与六大生理器官（感官/小脑/海马体/脊柱/代谢/社会）健康状态。
  - `vitals [--json]`: 计算五维本体生命体征雷达评分（`sensory_clarity` / `reflex_accuracy` / `memory_purity` / `metabolic_health` / `immune_traceability`）。
  - `envelope [--action <ACT>] [--target <PATH>] [--dry-run] [--json]`: 展示 `L0~L3` 策略矩阵或判定特定动作的自治边界。
  - `handoff --goal <TEXT> [--from-brain <NAME>] [--files <CSV>] [--facts <CSV>] [--blockers <CSV>] [--next-step <TEXT>] [--base-model-id <ID>] [--fast-weight-snapshot-id <UUID>]`: 脱敏防投毒后保存 `<=300 tok` 接力胶囊（可选绑定基座模型与活跃快权重快照）。
  - `resume [--by-brain <NAME>] [--checkpoint-id <ID>] [--base-model-id <ID>]`: 恢复最新未消费接力胶囊并标注接替大脑；若提供 `--base-model-id` 且与胶囊绑定的快权重同基座即热挂载（`Attached`），异构或不可达自动优雅回退纯文本胶囊（`Fallback`）。
  - `heal [--json]`: 严格在 `L1_AUTONOMIC` 包络内执行过期锁清理、租约校准与新鲜度对账。
  - `peers [--json]`: 拉取多机 Mesh 节点 `/api/v1/mesh/body_manifest` 本体名片。
  - `perf-snapshot [--label <NAME>] [--set-baseline] [--json]`: 抓取本体内生 6 类 18 种等待事件与 `/proc/self` 内核性能快照（可选设为 `Golden Baseline` 黄金性能基准）。
  - `perf-awr [--snap-a <ID>] [--snap-b <ID>] [--vs-baseline true|false] [--json]`: 生成 AWR 快照/黄金基线差分性能报告与 ADDM 瓶颈诊断处方。
  - `perf-tune [--json]`: 在 `L1_AUTONOMIC` 包络内执行一键性能与内存自优化（`PRAGMA optimize` + `wal_checkpoint` + `shrink_memory` + `malloc_trim(0)`）。
  - `metrics [--format prometheus|json] [--json]`: 导出与 Web `GET /metrics` 同源的 OpenMetrics 0.0.4 或 JSON 格式实时本体指标（含 18 等待事件、RSS/FD/WAL 与 24h 审计汇总）。
  - `perf-delete --kind snapshot|report --id <ID>`: 从 `system_meta` 安全删除指定 AWR 快照或诊断报告（对齐 `body_state` 的 `delete_snapshot`/`delete_awr_report`）。
  - `runtime-status [--json]`: 查看当前生效的三态运行模式（`bypass`/`shadow_ab`/`body_only`）、`AGENT_BODY_MODE` 热覆盖状态、`mcp_profile` 减税档位与 `shadow_primary` 配置。
  - `runtime-mode --mode <bypass|shadow_ab|body_only> [--mcp-profile <core|dev|ops|full>] [--shadow-primary <body|live>] [--persist]`: 切换三态运行模式与 MCP 减税档位（`--persist` 写回 `config.toml`）。
  - `ab-compare <QUERY> [--limit 10] [--window 7d]`: 在当前工作区执行一次实时 Live 文件扫描 vs Body 索引的 Shadow A/B 对照，统计遗漏/陈旧条目与 `H1~H5` 自动自愈数。
  - `ab-report [--window 24h|7d|30d|all] [--json]`: 汇总历史 `category="ab_shadow"` 真实使用数据，计算帮倒忙率、漏召回率与自愈统计。
  - `sessions [--ttl-secs 60] [--limit 50] [--json]`: 活跃会话实时视图（`pg_stat_activity` 风格），逐会话列出 `agent_id` / `session_id` / 父会话 / 客户端 / 当前动作 / 事件与 MCP/Hook 计数 / 错误数 / 上下文水位 / P95 耗时 / 最慢工具（Phase 87）。
  - `statements [--window-secs 3600] [--top-n 10] [--buckets 8] [--sort-by p95|total|calls|errors] [--json]`: `pg_stat_statements` 风格的慢工具 Top-N 与跨 Agent P95 时序趋势（Phase 88）。
  - `dashboard [--ttl-secs 60] [--top-n 5] [--json]`: 会话维度 **Top-N 排行 + 实时洞察 + 健康分**（perfinsight 风格，Phase 89）：5 个维度榜单（最慢 P95 / 最忙调用量 / 错误失败数 / 停滞静默时长 / Token 消耗）+ S0~S8 确定性洞察（证据 + 处置处方）+ 可复算健康分（公式 + 扣分明细）。
- **调用示例**:
  ```bash
  agent-body body manifest
  agent-body body vitals
  agent-body body envelope --action write_file --target /etc/shadow
  agent-body body handoff --from-brain antigravity --goal "完成 PG WAL 调优验证" --next-step "跑 pgbench 对比"
  agent-body body resume --by-brain claude-code
  agent-body body runtime-status
  agent-body body runtime-mode --mode shadow_ab --mcp-profile dev
  agent-body body ab-compare "MultimodalExtractor" --limit 10
  agent-body body ab-report --window 7d
  agent-body body perf-snapshot --label golden-v1 --set-baseline
  agent-body body perf-awr --vs-baseline true
  agent-body body perf-tune
  agent-body body metrics --format prometheus
  agent-body body sessions --ttl-secs 60
  agent-body body statements --window-secs 3600 --sort-by p95
  agent-body body dashboard --ttl-secs 60 --top-n 5
  ```

---

### 2.27 精简发行版 CLI（`agent-body-probe` / `agent-body-dba` / `agent-body-kernel-minimal`）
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


