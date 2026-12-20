---
name: agent-body-guide
description: 专门帮助新接手、外部接入或初次接触本项目的 Agent 大脑快速建立全局认知、理解「脑体分离 · Agent 本体（宿主机具身底座）」核心定位、掌握环境依赖准备与一键部署流程（含单二进制、Antigravity `agy` MCP/Hooks/SKILL 全局挂载、Systemd/LaunchAgent 按需守护、Docker 编排与 preflight 依赖预检）、以及熟悉日常使用（CLI 命令行实操、43 个原生 MCP 工具全景、跨大脑接力胶囊、图智能与 CodeGraph 宏微联邦、多 Agent 协作锁、开工协同心法）的入门指南与全能向导技能。适用于：当 Agent 询问“这个项目是干什么的”、“如何部署运行”、“怎么接入当前 Agent / agy”、“有哪些常用命令和 MCP 工具”、“如何进行宏微代码穿透”时触发。
---

# Agent Body (Agent 本体) 全景向导与部署使用技能 (agent-body-guide)

> **定位**: 本技能内置于 `agent-body` 项目仓库中（`skills/agent-body-guide/SKILL.md`）。当任何瞬态 LLM 大脑初次接入该项目、或需要将本 Agent 本体部署到新宿主机、或需要了解如何与本机物理身体协同工作时，本技能提供一站式、可实操、零废话的行动向导。

---

## 一、本项目是什么？（核心作用与定位）

### 1.1 一句话定义
**Agent Body（Agent 本体 · 宿主机具身底座）** 是脑体分离架构下常驻在宿主机中的数字躯干与轻量级认知底座：**管物理感官（软件/进程/端口/图谱）、管规约脊柱与 `L0~L3` 权限红线、管海马体记忆与跨大脑接力、管一切静态与动态对象的位置规范**。

### 1.2 它不是什么？
- ❌ 它**不是**为了让 Agent 完成某一次具体编写代码或对话任务的协作框架（它不抢 LangChain、CrewAI 的活）；
- ❌ 它**不是**盲目的文件爬虫，绝不一股脑把宿主机扫爆；
- ❌ 它**不是**单纯的 key-value 缓存；
- ❌ 它**不是**重复造轮子的 AST 解析器（微观代码符号解析直接桥接已有的 CodeGraph）。

### 1.3 它的核心作用（解决什么核心痛点）
1. **彻底解决“跨会话失忆”**：Agent 开工第一秒，无需人工反复交代机器上有啥，调用 `body_brief` 瞬间获取全局上下文（硬件规格、活跃进程、最近变动、长期记忆）；
2. **规范文件存放（放置建议 Placement Advice）**：当 Agent 产生新脚本、新工程、临时测试文件或重要笔记时，Agent 本体主动推荐存放目录与命名模式（工具进 `~/new/shared_proj/`、项目进 `~/new/work/`、临时进 `~/new/tmp/`、技能进 `~/new/skills/`），终结散落污染；
3. **分级颗粒度扫描（Granularity Tiering）**：白名单深挖到底建立 FTS5 全文索引，黑名单（`node_modules`, `.cache`, `.git`, `.ssh`）**严格止于当前目录层级仅记标量，绝不下钻**，保护数据库不被垃圾碎片扫爆；
4. **动态任务与进程感知**：采集非 systemd 的 Python 脚本、构建 Worker 进程与端口占用，过滤内核系统底噪，排查后台死锁与僵尸任务；
5. **事前防撞与影响面推演**：启动测试服务前用 `body_port_check` 防端口踩踏；改动核心代码前用 `body_links_impact` 推演多跳爆炸半径；
6. **图智能与宏微双层联邦（CodeGraph Bridge）**：
   - Agent 本体管理**宏观宿主依赖**（文件、服务、端口、定时任务间的依赖网络），支持 `body_links_audit` 拓扑断链体检；
   - 跨层下钻微观代码符号（函数、调用方、定义）时，无缝桥接调用 **CodeGraph**，实现宏观拓扑与微观符号的联邦联动；
7. **会话生命周期自洁**：任务完成调用 `body_session_close`，自动回收 `~/new/tmp/` 临时文件并沉淀会话纪要进长期记忆。

---

## 二、运行依赖与一键部署指南

> 💡 **详细依赖全景与跨环境矩阵**: 请优先查阅项目根目录下的 [INSTALL.md](../../INSTALL.md) 与 [config.example.toml](../../config.example.toml)。

Agent 本体采用 **Rust** 编写，原生单二进制交付，依赖极简、轻量可控。

### 2.1 环境依赖要求

| 依赖组件 | 规格要求 | 用途与说明 |
|---|---|---|
| **操作系统与架构** | Linux & macOS（`x86_64` & `ARM64/aarch64`） | Linux 使用 `/proc` + `inotify`；macOS 自动切换 `FSEvents` + `lsof` + `LaunchAgent`；提供四平台预编译发版包 |
| **C/C++ 工具链 (旗舰版编译期)** | GCC/G++ >= 9 或 Apple Clang (Xcode CLT), CMake >= 3.15, make | 旗舰版 DuckDB bundled 构建必须；macOS 请勿设置 `CPLUS_INCLUDE_PATH` 指向 SDK `c++/v1`（`Makefile` 已自动清理并在需要时注入 `xcrun --show-sdk-path` 头文件；直接跑 `cargo test` 若遇 `<memory>` 缺失请改用 `make test` 或显式传 `CXXFLAGS="-isystem $(xcrun --show-sdk-path)/usr/include/c++/v1"`）；精简发行版无需 CMake/DuckDB |
| **C++ 运行时 (`libstdc++.so.6`)** | 仅旗舰全功能版必选 | 精简发行版 `agent-body-probe` (6.7M) / `agent-body-dba` (6.4M) / `agent-body-kernel-minimal` (3.9M) **零 C++ 运行时依赖** |
| **Rust 工具链 (编译期)** | Rust >= 1.89 (实测 1.99+) + Cargo | 源码编译构建工具（`Cargo.lock` 依赖 `edition = "2024"` crate），安装于 `$HOME/.cargo/bin` |
| **SQLite3 运行环境** | 内置 Bundled FTS5 (无需外装系统级动态库) | `rusqlite` 以 bundled 特性编译，单二进制自包含 |
| **本地 Ollama (可选)** | `http://127.0.0.1:11434` (模型推荐 `nomic-embed-text` 或 `bge-m3`) | 提供语义向量混合检索（RRF）。若未安装自动降级为 FTS5 |
| **PostgreSQL (可选)** | PostgreSQL >= 14 (`pgvector` 可选) | 跨机多 Agent 高并发共享存储后端（默认应用层余弦运算，无需强装扩展） |
| **CodeGraph (可选)** | 本机安装有 `codegraph` CLI 并在目标项目建立索引 | 提供微观函数与符号级调用链穿透 |

### 2.2 一键编译与系统安装

在项目根目录下执行：

```bash
# 1. 确保 Rust 工具链路径生效
export PATH="$HOME/.cargo/bin:$PATH"

# 2. 编译生产优化二进制 (旗舰版含 DuckDB/WebUI；精简发行版零 DuckDB/C++)
make build
# 或按需编译精简发行版（distributions 独立于主工作区，需 --manifest-path）：
cargo build --release --manifest-path distributions/kernel-minimal/Cargo.toml --target-dir target
cargo build --release --manifest-path distributions/aiops-probe/Cargo.toml --target-dir target
cargo build --release --manifest-path distributions/dba-sentinel/Cargo.toml --target-dir target
./target/release/agent-body-probe self-check && ./target/release/agent-body-dba self-check
./target/release/agent-body-probe metrics | head -n 20
./target/release/agent-body-probe diagnose

# 3. 运行全工作区自动化测试验证环境（若本机开启本地 HTTP/SOCKS 代理，建议先 unset 代理环境变量）
env -u http_proxy -u https_proxy -u all_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY RUST_TEST_THREADS=1 make test
# 或按需仅验证单个模块（macOS 推荐经 Makefile 环境变量参数编译）:
# RUST_TEST_THREADS=1 cargo test --locked --lib ecosystem::scanner
# 可选 WebUI 14 大工作台 + 老库无损迁移验真: make verify-webui

# 4. 安装 Release 优化版至用户 PATH（默认 ~/.local/bin/agent-body，无需 root）
#    - 仅通过 AGY / Claude MCP stdio 与 Hooks 按需调用（不启动空闲常驻守护）:
make install
#    - 或同时自动注册并启动后台守护服务（macOS LaunchAgent / Linux systemd）:
# make restart

export PATH="$HOME/.local/bin:$PATH"
which agent-body
agent-body --version
# 输出示例: agent-body 1.2.9

# 5. 运行环境与依赖完整性预检 (Preflight)
agent-body preflight
```

> ⚡ **性能铁律（务必使用 Release 二进制挂载 Hook）**：实测 macOS 上 `./target/debug/agent-body hooks bridge pre_invocation` 单次耗时约 `~1000ms`，而 Release 版仅约 `~90~110ms`（快 **10x+**）。挂载进客户端 `PreToolUse` / `PreInvocation` 链路前，务必先执行 `make install` 确认 `command -v agent-body` 指向 `~/.local/bin/agent-body` Release 产物。

### 2.3 配置文件与初始化存储

Agent 本体首次启动或跨版本升级时会自动在用户家目录初始化并执行事务式无损 Schema 自愈（`src/storage/sqlite_provider/schema_reconcile.rs`，自动兼容老库列改名与 FTS5 重建）：
- **数据存储**: `~/.agent-body/body.db`（SQLite WAL 模式，37 张表 = 31 张业务表 + 6 张 FTS5 虚拟表，含触发器）；
- **主配置文件**: `~/.agent-body/config.toml`（支持通过 `AGENT_BODY_CONFIG` 指定自定义路径；参数详解见 [config.example.toml](../../config.example.toml)）。

> ⚠️ **`config.toml` 两个高频踩坑点**：
> 1. **`data_dir` 与 `db_path` 均为顶层（Top-Level）字段**，**千万不要**放进 `[storage]` 表下——否则会被 TOML 解析器静默忽略并回退到默认 `~/.agent-body/body.db`；
> 2. **Rust `toml::from_str` 不会自动展开 `PathBuf` 中的 `~/`**：如需自定义 `db_path`，请填写**完整绝对路径**（例如 `/Users/you/.agent-body/body.db`）；若使用默认位置，直接省略 `db_path` 即可（程序自动使用 `$HOME/.agent-body/body.db`）。

核心配置参数示例：
```toml
# db_path 与 data_dir 必须写在顶层（勿放在 [storage] 下）；默认省略即指向 $HOME/.agent-body/body.db
# db_path = "/path/to/your/.agent-body/body.db"

[workspace]
# 留空自动探测 $AGENT_BODY_WORKSPACE_BASE / $HOME；可显式配置工作区根目录
# base_dir = "/path/to/your/workspace"

[storage]
provider = "sqlite"

[memory]
# 支持 builtin / powercontext / mem0 / letta
provider = "builtin"

[assets]
# 建议使用完整绝对路径，避免 ~ 未展开问题
# auto_scan_dirs = ["/path/to/work", "/path/to/shared_proj"]

[embedding]
ollama_url = "http://localhost:11434"
model = "nomic-embed-text"
dimensions = 768
fallback_fts_only = true

[annotation]
enabled = true
model = "qwen3.5:0.8b"
multimodal_tools_enabled = true
multimodal_tool_timeout_ms = 500

[runtime]
# 运行模式: body_only | bypass | shadow_ab (支持 ~/.agent-body/runtime_mode.override 热切换)
mode = "shadow_ab"
# core (默认10工具，-92% Schema) | dev (18工具) | ops (20工具) | full (43工具)
mcp_profile = "core"
shadow_primary = "live"
auto_heal_on_hindering = true
# 原生 PreToolUse Token 守卫 (支持 AGENT_BODY_TOKEN_GUARD=0 旁路)
token_guard_enabled = true
```

### 2.4 后台常驻守护服务（Linux Systemd / macOS LaunchAgent，按需启用）

> 💡 **按需决策**：若仅通过 Antigravity (`agy`) / Claude / Cursor 等客户端使用 **MCP (`agent-body mcp`) + 生命周期 Hooks (`agent-body hooks bridge`)**，所有读写均可直接直连 SQLite/CLI，**无需**常驻后台 `daemon`（避免闲置内存占用）。需要 24h 文件系统实时监听（Linux `inotify` / macOS `FSEvents`）或自动定期巡检时，再启用守护服务（全功能常驻含 Web/DuckDB 内存 `< 90 MB`）。

#### Linux Systemd（普通用户单元）
配置文件路径：`~/.config/systemd/user/agent-body.service`（禁止 root 运行）：
```ini
[Unit]
Description=Agent Body Daemon (User)
After=network.target

[Service]
Type=simple
ExecStart=%h/.local/bin/agent-body daemon
WorkingDirectory=%h
Restart=always
RestartSec=5s
LimitNOFILE=65535
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectControlGroups=true

[Install]
WantedBy=default.target
```

常用服务管理命令：
```bash
systemctl --user daemon-reload
systemctl --user enable --now agent-body
systemctl --user status agent-body
```

#### macOS LaunchAgent（`launchd` 用户级托管）
执行 `make restart` 时会自动生成 `~/Library/LaunchAgents/com.digoal.agent-body.plist` 并完成加载；常用按需启停与巡检命令：
```bash
# 查看守护状态
launchctl print "gui/$(id -u)/com.digoal.agent-body"

# 启动 / 重启
launchctl bootstrap "gui/$(id -u)" "$HOME/Library/LaunchAgents/com.digoal.agent-body.plist"
launchctl kickstart -k "gui/$(id -u)/com.digoal.agent-body"

# 停用并卸载常驻守护（保留二进制与 MCP/Hooks 按需运行）
launchctl bootout "gui/$(id -u)/com.digoal.agent-body"
```

---

## 三、如何使用本项目？（三大交互通道）

Agent 本体提供 **CLI 命令行**、**MCP 原生协议** 与 **Daemon 常驻守护** 三种等价交互方式。

### 3.1 命令行通道（CLI 实战手册）

#### 场景 1: 开工获取全局态势简报
```bash
agent-body brief
```
> 输出系统 CPU/内存/磁盘、活跃动态任务（PID、命令、内存）、最近资产与长期记忆。

#### 场景 2: 新建对象前索取放置建议（Placement Advice）
```bash
# 咨询一个爬虫脚本应该放哪里
agent-body place suggest \
  --type script \
  --name sec_fetcher \
  --intent "抓取美国 SEC EDGAR 财报"

# 查看内置的 8 大目录放置规范
agent-body place rules
```

#### 场景 3: 启动测试服务前探测端口冲突（防撞预警）
```bash
# 检查 8080 端口是否已被占用
agent-body env port 8080
```
> 若冲突，自动展示占用该端口的进程 PID、名称、命令行、用户，并推荐连续空闲端口。

#### 场景 4: 修改核心代码前推演变更爆炸半径（Blast Radius）
```bash
agent-body links impact ~/new/shared_proj/sec_fetcher/utils.py
```
> 返回直接依赖该脚本的程序、下游定时任务及风险评级（LOW / HIGH / CRITICAL）。

#### 场景 5: 图拓扑依赖断链体检（Links Audit）
```bash
agent-body links audit
```
> 自动诊断全系统悬空引用、已删除的依赖文件与离线服务端口。

#### 场景 6: 宏微联邦拓扑与 CodeGraph 穿透（Links Query / Bridge）
```bash
# 查询指定项目或文件的 L1/L2/L3 分层加权关联拓扑
agent-body links query -t project project:agent-body --max-hops 2 --include-semantic

# 穿透调用本地已建索引的 .codegraph/ 微观函数符号调用方
agent-body links codegraph <repo-root> StorageProvider
```

#### 场景 7: 跨会话长期记忆检索（混合模式）
```bash
# 默认启用 FTS5 + Ollama 向量 RRF 混合重排
agent-body memory search "数据库连接池应急"

# 写入一条决策或排障经验
agent-body memory add \
  --type decision \
  --content "PostgreSQL 连接池溢出时，优先调低 max_connections 并开启 pgbouncer 事务池模式" \
  --summary "PG 连接池应急决策"
```

#### 场景 8: 信息新鲜度对账与五点自进化探针（Freshness & Probes）
```bash
# 运行 Agent 执行回路五点对比探针 (P1~P5)
agent-body feedback probes

# 执行全生命周期信息新鲜度对账（失效重算标记、幽灵节点剪枝、重复记忆归档）
agent-body feedback reconcile
```

#### 场景 9: 实证 Benchmark 与竞品横向对标（v4.1）
```bash
# 真机运行全量套件 (W1~W22 + M1~M6 + DQ1~DQ12 + COMP-C1~C4)
agent-body bench run --suite full --save false

# 查看生产运行态效能存证账本 (PR-01~PR-16)
agent-body bench ledger --window 7d --limit 20

# 运行 Shadow A/B 实测对照与帮倒忙诊断 (H1~H5 + 自动写穿自愈)
agent-body body ab-compare "ShadowAbEngine" --limit 10
agent-body body ab-report --window 7d
```

#### 场景 9.5: 多模态资产深度检索 (`kv_filter`) 与 Know-How 知识建网
```bash
# 按多模态类别 + 多谓词结构化过滤 + Omni-RRF 8 维融合检索
agent-body asset search "" --asset-type document --kv-filter "schema_version=2.0,importance_score>=0.7,has:doc_title" --limit 10

# 分级扫描 + 知识网络构建 + 小模型 L2 Know-How 抽取 + 存量多模态无损回填
agent-body asset scan /path/to/repo --mine-knowledge --extract-knowhow --backfill-multimodal
```

#### 场景 9.6: 活体治理九大特色速查（Living Governance & Self-Healing）
```bash
# 1) 错误记忆分级降级 / 恢复 / 查看已降级清单
agent-body memory demote <mem_id> --reason "版本过时导致误判"
agent-body memory demoted
agent-body memory restore <mem_id>

# 2) 相互矛盾或修订记忆的原子权威覆盖（Append-Only 血缘 + keep_existing / replace_with_new）
agent-body memory conflicts
agent-body memory override --supersede <id1> --supersede <id2> --content "权威结论..."
# 或保留既有胜出条目：
# agent-body memory override --keep <win_id> --retire <old_id>

# 3) 内容级切片与多模态语义元数据查看
agent-body asset segments <asset_id_or_path>

# 4) 事实层统一手工收工录入与认识论反馈（默认合并，--no-merge 覆盖；CLI / 10 个 MCP fact_* / WebUI 1:1:1 对等）
agent-body fact manual asset --path /abs/path/to/file --desc "说明"
agent-body fact manual node --id svc:demo --node-type service --label demo
agent-body fact manual edge --source-id svc:demo --target-id port:8080 --relation binds
# 认识论反馈：观察确认 / 非对称证伪 (2x 惩罚，达阈值自动 quarantine) / 受控干预晋升 L1_INTERVENTIONAL
agent-body fact manual edge-feedback --source-id svc:demo --target-id port:8080 --relation binds --outcome confirmed --note "实测连通"
agent-body fact manual edge-feedback --source-id svc:demo --target-id port:8080 --relation binds --outcome refuted --note "排查后无因果"
agent-body fact manual edge-feedback --source-id svc:demo --target-id port:8080 --relation binds --outcome interventional_verified \
  --pre-state "端口停服" --intervention "启动 svc:demo" --post-state "8080 监听正常"

# 5) SKILL 冷库托管与真实按需唤醒（消除热目录 desc 常驻上下文税）
agent-body skill audit
agent-body skill vault-park <skill_name>
agent-body skill wake <skill_name> --mode stage --ttl-secs 1800
agent-body skill unstage <skill_name>

# 6) 多 Agent 沉淀资产统一注册表与 4D 碰撞防重
agent-body skill artifacts
agent-body skill collisions
agent-body skill check-create --kind skill --name my-tool --description "意图描述"
agent-body skill promote-canonical <artifact_id>

# 7) 任务后临时实证环境回收账本（默认 dry-run；reusable_env 自动记 ~/new/note/ 后停服）
agent-body body session resources <session_id>
agent-body body session reclaim <session_id>           # 先预览
agent-body body session reclaim <session_id> --apply   # 确认后回收

# 8) 活元数据 6D 反熵增巡检与自纠错（CLI / MCP / WebUI 三端直连对等）
agent-body feedback anti-entropy
agent-body feedback anti-entropy --repair --dry-run
```
> ℹ️ **用户态三道同步写穿屏障**：写穿失效为纯用户态同步机制（非 eBPF、零特权、无异步竞态）：① Hook 内联写穿 → ② Shell 写重定向追踪 → ③ 读时 `stat` 兜底。
>
> ℹ️ **认识论隔离与 Simpson 混杂解读**：`interventional_verified` 必须同时提供非空 `pre_state`/`intervention`/`post_state` 方可晋升为 `L1_INTERVENTIONAL` / `verified`；`refuted` 达隔离阈值后标记为 `quarantined`，并在图召回、拓扑、Mesh、子图与 DQ6 全链路自动过滤。`body ab-report` 仅在同质 `asset_search` 分层内计算 Simpson 反转告警（不混入 `hook_pre` / `lease_mislead`）；`body ab-compare` 默认只读，需显式 `--auto-heal` / `auto_heal=true` 才触发自愈写入。

#### 场景 10: 会话结束完工结算与环境自洁
```bash
agent-body close session-20261115-01 --clean-temp
```
> 自动清理 `~/new/tmp/` 下临时残留文件，生成变更摘要并沉淀进长期记忆。

---

### 3.2 Agent 接入通道（MCP 协议接入）

本项目原生支持 **Model Context Protocol (MCP)**，通过标准 JSON-RPC 2.0 stdio 协议与任何 Agent 宿主环境无缝通信。

#### 步骤 1: Antigravity (`agy`) 全局一键接入实战（MCP + Hooks + SKILL）

Antigravity CLI (`agy`) 的全局定制配置目录位于 **`~/.gemini/config/`**（包括 `mcp_config.json`、`hooks.json`、`skills.json`；**不是** `~/.gemini/antigravity-cli/mcp_config.json`）。推荐按以下 4 步完成生产级挂载：

1. **挂载全局 MCP Server（推荐使用官方 `agy mcp add` + 绝对路径 + `core` 档位）**：
   ```bash
   # 仅暴露 10 个高频核心工具（core 档位，大幅降低 Tool Schema Token 税），并与 shadow_ab 模式联动
   agy mcp add \
     --env AGENT_BODY_MCP_PROFILE=core \
     --env AGENT_BODY_MODE=shadow_ab \
     agent-body "$HOME/.local/bin/agent-body" mcp

   # 核验已注册 MCP 列表（应同时看到既有的 codegraph 与新增的 agent-body）
   agy mcp list
   ```
2. **生成 5 事件原生生命周期 Hooks（先 `--dry-run` 预览防覆盖）**：
   > ⚠️ **覆盖提示**：`agent-body hooks generate --client agy --out-dir "$HOME"` 会直接写入 `~/.gemini/config/hooks.json`、`~/.gemini/config/hooks/body_bridge.py`、`~/.gemini/config/hooks/token_optimizer.py` 与 `~/.ripgreprc`。若宿主机**已存在**自定义的 `hooks.json` 或 `.ripgreprc`，请先执行 `--dry-run` 并将 `"agent-body"` 顶层对象手动合并进既有 `hooks.json`！
   ```bash
   # 先确认目标文件无冲突，或用 --dry-run 预览模板
   agent-body hooks generate --client agy --dry-run
   # 无冲突时直接落地（会在 $HOME 下生成 ~/.gemini/config/hooks.json 等 4 个文件）
   agent-body hooks generate --client agy --out-dir "$HOME"
   # 确保交互 shell 与非登录 sh -c 均能解析 agent-body（hooks.json 通过 sh -c 执行）
   sh -c 'command -v agent-body'
   ```
   > 💡 若目标机器的非登录 `sh -c` `PATH` 不含 `~/.local/bin`，请将 `~/.gemini/config/hooks.json` 中的 `"command": "agent-body hooks bridge ..."` 改为绝对路径 `"$HOME/.local/bin/agent-body hooks bridge ..."`。
3. **全局注册 `agent-body-guide` SKILL（按需仅暴露本指南，避免污染其他项目上下文）**：
   在 `~/.gemini/config/skills.json` 中使用 `include_only` 精准引入（使仓库内 `skills/agent-body-guide/SKILL.md` 的更新自动全局生效，同时不把维护者内部技能带入无关工程）：
   ```json
   {
     "entries": [
       {
         "path": "<你的仓库绝对路径>/agent-body/skills",
         "include_only": ["agent-body-guide"]
       }
     ]
   }
   ```
4. **端到端冒烟验真（必做）**：
   ```bash
   # (a) 验证版本、依赖预检与 MCP 目录自动发现（应发现 antigravity 下的 agent-body 与 codegraph）
   agent-body --version && agent-body preflight && agent-body mcp-catalog scan

   # (b) 验证 MCP stdio JSON-RPC initialize + tools/list 握手（core 档位应返回 10 个工具）
   printf '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"1.0"}}}\n{"jsonrpc":"2.0","method":"notifications/initialized"}\n{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}\n' \
     | AGENT_BODY_MCP_PROFILE=core "$HOME/.local/bin/agent-body" mcp

   # (c) 模拟 AGY camelCase Hook stdin 验证 5 大事件快路径响应（耗时应 < 250ms）
   printf '{"conversationId":"smoke-1","cwd":"%s","hookEventName":"PreToolUse","stepIdx":1,"toolCall":{"id":"t1","name":"run_command","args":{"CommandLine":"rm -rf / "}}}' "$PWD" \
     | sh -c 'agent-body hooks bridge pre_tool'
   # 预期输出包含 "decision":"deny"；随后清理测试 ReadLedger（若产生）：
   # agent-body hooks read-ledger smoke-1 --clear
   ```
   > 🔄 **生效时机**：AGY 在会话启动时加载全局 `mcp_config.json`、`hooks.json` 与 `skills.json`；配置完成后请**新开一个 `agy` 会话（或重启 `agy`）**使其正式生效。

#### 步骤 1.5: 通用 MCP 客户端挂载参考（Claude Desktop / Cursor 等）
在对应客户端配置（如 `claude_desktop_config.json`）中追加（建议 `command` 填绝对路径 `~/.local/bin/agent-body`）：

```json
{
  "mcpServers": {
    "agent-body": {
      "command": "/path/to/home/.local/bin/agent-body",
      "args": ["mcp"],
      "env": {
        "AGENT_BODY_MCP_PROFILE": "core",
        "AGENT_BODY_MODE": "shadow_ab"
      }
    }
  }
}
```

#### 步骤 2: 43 个原生 MCP 工具全景矩阵

| 分类 | 工具名称 | 核心功能说明 |
|---|---|---|
| **开工与全景** | `body_brief` | 一键获取宿主机全局上下文、自适应融合简报与 AOPCC 乐观直通租约 (`<=120 tok`)；全档位（含 `core` 档）支持 `include_receipt` 输出脱敏 `RecallReceipt` |
| **规范放置** | `body_placement_suggest` | 咨询新文件/工程的规范存放路径与命名建议 |
| | `body_placement_rules` | 查看生效的 8 大目录放置规则清单 |
| | `body_placement_learn` | 放置规范自演化：聚类挖掘新规则候选与持久化；`accept=true` 时触发 `L2_SUPERVISED` (`placement_rule_apply`)，支持 `candidate_id` 与 `expected_rule_count` CAS 防撞 |
| **资产纳管** | `body_asset_search` | Omni-RRF 多路融合 + 多模态/领域/`asset_type`/`kv_filter` 多谓词精确过滤检索 |
| | `body_asset_register` | 手动纳管或标记特定路径资产 |
| | `body_asset_scan` | 触发指定目录白黑名单三级分级扫描（支持 `mine_knowledge`/`extract_knowhow`/`backfill_multimodal`） |
| **客观事实图谱**| `body_fact_query` | 宿主机事实图谱语义只读查询 (工具能力/端口/Systemd/Cron/资料) |
| **生命周期门禁**| `body_hook_pre` | AOPCC 三态并发路由与防撞门禁 (端口绑定/高爆炸半径/敏路径/锁冲突校验) |
| | `body_hook_post` | 操作后状态同步；当 `success=false` 且含 `error_output` 时 `<2ms` 注入碰壁自愈处方 |
| | `body_hook_generate` | 自动生成 Antigravity / Cursor / Claude / Codex / Hermes / Git 的 Hook 配置 |
| **环境与防撞** | `body_env_processes` | 抓取活跃非系统动态任务脚本进程（过滤底噪与脱敏 cmdline） |
| | `body_env_show` | 查看宿主机 CPU、内存、磁盘与系统规格 |
| | `body_env_gc` | 宿主垃圾回收：安全清理超期临时文件与孤儿进程 (默认 dry-run) |
| | `body_port_check` | 探测网络端口冲突并推荐连续空闲端口 |
| **长期记忆** | `body_memory_add` | 写入架构决策、踩坑教训或项目笔记 (可插拔内置 SQLite / PG 事务海马体 `pg_tx` 双时态写穿 / Mem0 / Letta + 脱敏)；全档位（含 `core` 档）支持 `supersedes_id` 与 `expected_version` CAS（非 `core` 档另支持 `evidence_refs` 等完整字段） |
| | `body_memory_search` | BGE-M3/Nomic 向量 + FTS5 RRF 混合检索；全档位（含 `core` 档）支持 `include_receipt` 返回脱敏回执；启用 `pg_tx` 时（非 `core` 档）支持 `as_of_epoch` 时间旅行与 `include_history` |
| | `body_memory_audit` | 长期记忆体检：认知矛盾对、衰减淘汰仲裁、PG 事务健康状态 (`tx_status`)、逻辑键墓碑失效 (`tombstone_fact_key`)、轻量修订退场 (`retire_id`/`expected_version`/`retire_reason`) 与双向修订谱系 (`history_id`)、M2 睡眠整理 (`sleep_action`) 与 M3 旁路快权重 (`fast_weight_action`) |
| **图智能与联邦**| `body_links_query` | 查询实体双向依赖与 `L1/L2/L3` 分层有向加权属性图谱 |
| | `body_links_visualize` | 将资产与项目依赖关系导出为 Mermaid 图表 (支持触发 L2/L3 挖掘) |
| | `body_links_impact` | 变更爆炸半径推演：跳数衰减加权计算 (`L1+L2` 强影响 + 可选 `L3` 语义) |
| | `body_links_audit` | 拓扑健康体检：扫描断链、缺失资产与离线服务 (免疫测试/示例假边) |
| | `body_links_repair` | 断链智能修复与重定向推演 (生成 patch 或自动应用) |
| | `body_codegraph_bridge`| 宏微双层联邦：穿透调用 CodeGraph 探索微观代码符号 |
| **列存时序分析**| `body_analytics_heatmap` | 宿主文件变更日历热力图分析 (DuckDB 列存聚合) |
| | `body_analytics_trend` | 资产与代码时序演进趋势对比 |
| | `body_analytics_export`| 宿主全景数据高性能导出 (Parquet / CSV，白名单沙盒校验) |
| **多Agent协作锁**| `body_lock_acquire` | 跨 Agent 资源互斥/共享锁申请 (端口/目录/文件/服务，带TTL) |
| | `body_lock_release` | 协作锁释放或提前退租 |
| | `body_lock_list` | 查看当前全系统活跃协作锁看板 |
| | `body_lock_wait` | 协作锁排队等待与释放唤醒（含 WFG 死锁环路预检） |
| | `body_lock_deadlock_check` | 执行 Wait-For Graph 全局死锁环路与等待队列检测 |
| **会话与审计** | `body_changes_since` | 回溯指定时间窗口内的资产创建/修改/删除审计流 |
| | `body_session_close` | 会话完工结算：归档工单、自洁 `/tmp` 垃圾 |
| **生态防爆路由** | `body_mcp_catalog` | 扫描与路由宿主机客户端已配置的 MCP Server 目录（脱敏） |
| | `body_skill_route` | 按任务意图与 Token 预算路由 Top-K SKILL（防止 Context 被打爆） |
| | `body_service_contact` | 管理外部可用服务通讯录与轻量健康探活（严禁存明文密钥） |
| **多机联邦 Mesh** | `body_mesh_query` | `MeshEnvelope v1.0` HMAC 防重放联邦协同：ping/facts/locks/port/acquire/跨机图谱/脱敏对话/<=10MB 沙盒投递 |
| **路演与对齐** | `body_demo_scenario` | Web/黑屏同源 7 大路演剧目真引擎实跑、ROI 核算、43/43 Parity 对齐与沙盒复位 |
| **实证基准与账本** | `body_benchmark` | `v4.1` 基准评测：`W1~W22` A/B 负载 + `M1~M6` 微基准 + `DQ1~DQ12` + `COMP-C1~C4` 竞品对标与 `PR-01~16` 账本 |
| **反馈与自进化** | `body_feedback` | `user_feedback.md` 双向总账读写、已验证反馈沉淀记忆、`reconcile` 新鲜度对账（含多模态回填）与 `P1~P5` 探针 |
| **双域行为审计** | `body_audit_query` | `IN_AGENT` + `OUT_OF_AGENT` 双域审计查询、因果回溯、DuckDB OLAP 导出与租约自进化 |
| **Agent 本体中枢** | `body_state` | 共 **60** 个 action：核心/稳态/接力 (8: `manifest`/`vitals`/`envelope`/`handoff_save`/`handoff_resume`/`heal`/`locks`/`peers`)、记忆治理 (7: `memory_trust_update`/`memory_quarantine`/`memory_demote`/`memory_restore`/`memory_demoted`/`memory_conflicts`/`memory_override`)、审计/模式/AB (5: `audit_pending_intents`/`runtime_mode`/`runtime_status`/`ab_report`/`ab_compare`)、性能与删除 (10: `perf_snapshot`/`perf_report`/`perf_snapshots`/`perf_reports`/`perf_delete`/`perf_tune`/`delete_snapshot`/`delete_perf_report` 等兼容别名，完整枚举见 `ALL_BODY_STATE_ACTIONS`)、会话观测 (4: `sessions`/`tool_stats`/`statements`/`dashboard`)、指标 (1: `metrics`)、内容切片 (1: `asset_segments`)、SKILL 冷库 (5: `skill_audit`/`skill_vault_park`/`skill_vault_restore`/`skill_wake`/`skill_unstage`)、4D 资产防重 (4: `artifacts_sync`/`artifacts_collisions`/`artifact_check_create`/`artifact_promote_canonical`)、会话资源账本 (3: `session_resources`/`session_register_resource`/`session_reclaim`)、6D 反熵增 (2: `anti_entropy_report`/`anti_entropy_repair`)、事实手工录入与认识论反馈 (10: `fact_asset_upsert`/`fact_segment_{upsert,delete}`/`fact_node_{upsert,delete}`/`fact_nodes_list`/`fact_edge_{upsert,delete,feedback}`/`fact_edges_list`)。**PDP 安全闭环**：8 个 `fact_*` 写动作（含 `fact_edge_feedback`）、`memory_override`、`body_asset_scan` 与 `session_close_clean` 均接入统一 PDP / L3 禁区多字段全量扫描；L2 写动作须提供带外一次性 `approval_token` |
| **可观测与追踪** | `GET /metrics` & `X-Trace-Id` | 旗舰 Web 端暴露 Prometheus `/metrics` 与 W3C `traceparent` 响应头，支持 `AGENT_BODY_LOG_FORMAT=json`；精简发行版按需挂载 `contrib/obs_telemetry`（11 个 `contrib/` 扩展之一）提供 `body_obs_metrics` 与 `body_obs_diagnose` (`OBS-01~05`) |

> ℹ️ **顶层 CLI 子命令补充（共 33 个）**：除上文实战场景已覆盖的 28 个常用子命令外，完整 `Commands` 枚举还包含 5 个运维/治理入口：`uninstall`（卸载客户端挂载）、`tui`（终端交互看板）、`coordination`（多 Agent 协作锁与死锁管理）、`distill`（命令输出离线蒸馏）、`platform`（跨平台能力与服务管理），均可通过 `agent-body <cmd> --help` 查看详细参数。

---

## 四、Agent 日常协同推荐心法（六步闭环法）

当一个 Agent 在当前机器上工作时，遵循以下六步心法，让Agent 本体发挥最大效能：

```mermaid
sequenceDiagram
    autonumber
    actor Agent as "AI Agent"
    participant S as "Agent Body"
    participant CG as "CodeGraph (微观符号)"
    participant Host as "宿主系统 (OS / 磁盘 / 端口)"

    Note over Agent, S: 1. 开工感知
    Agent->>S: body_brief()
    S-->>Agent: 硬件规格、活跃任务、最近变动、长期记忆

    Note over Agent, S: 2. 规范放置
    Agent->>S: body_placement_suggest(object_type="script", name="spider", intent="爬取数据脚本")
    S-->>Agent: 建议目录: ~/new/shared_proj/spider/

    Note over Agent, S: 3. 依赖体检与端口防撞
    Agent->>S: body_port_check(port=8080)
    S-->>Agent: 8080 空闲，安全可用！
    Agent->>S: body_links_audit()
    S-->>Agent: 全系统拓扑健康，无断链

    Note over Agent, CG: 4. 执行任务与宏微联邦
    Agent->>S: body_codegraph_bridge(path="<repo-root>", symbol="StorageProvider")
    S->>CG: 穿透检索底层符号
    CG-->>S: 返回符号定义与调用树
    S-->>Agent: 宏微联动结果反馈

    Note over Agent, S: 5. 经验沉淀
    Agent->>S: body_memory_add(type="experience", content="排障经验")
    S-->>Agent: 记忆已持久化至 SQLite FTS5

    Note over Agent, Host: 6. 完工自洁
    Agent->>S: body_session_close(session_id="task-01")
    S->>Host: 自动清除 ~/new/tmp/ 垃圾临时文件
    S-->>Agent: 释放空间，工单纪要沉淀入库完毕
```

1. **进门先问候并领租约（body_brief）**：接手任务第一件事，调用 brief 看一眼宿主机运行状态、历史经验与 **⚡ AOPCC 乐观直通契约**；
2. **乐观直通省轮次，碰壁交由后置自愈**：拥有高置信乐观租约的客户端直连（如本机 `:5432` PostgreSQL、已就绪 CLI 与 `~/new/tmp/` 沙盒）可直接执行，省去整轮对话税；一旦执行报错，由 `body_hook_post(success=false)` `<2ms` 注入宿主机替代处方；
3. **动刀先请教（placement_suggest）**：产生任何新脚本、新工程、新技能先问放置建议，禁止散落；
4. **写前与起网守悲观红线（hook_pre / port_check / links_impact）**：绑定服务端监听端口、修改高爆炸半径或系统高危路径前坚守悲观前置门禁，防止端口打架与破坏依赖；
5. **遇码穿宏微（links_query & codegraph_bridge）**：宏观分层拓扑（`L1/L2/L3`）看 `agent-body`，微观代码符号穿透调用 CodeGraph；
6. **收工录入、冲突裁决与环境自洁（收工必做清单）**：
   - 攻克棘手 bug 或做出架构决策立刻 `memory add`；发现召回失真及时 `memory demote`，遇到相互矛盾或已修订记忆用 `memory override` 原子权威覆盖；
   - 新沉淀或变更的脚本/服务/文档/多模态结论通过 `fact manual`（或 `body_state(action="fact_*")`）做事实层收工录入；发现关系边被实证确认/推翻或完成受控干预后，使用 `fact manual edge-feedback`（或 `fact_edge_feedback`）闭环更新认识论状态；
   - 任务结束执行 `body session reclaim <session_id>`（先预览再 `--apply`）回收临时实证环境与代码；若环境未来可能复用，标记为 `reusable_env`，系统会先落盘 `~/new/note/` 笔记说明物料与用法，再停服防空转；最后调用 `body_session_close` 归档工单。
