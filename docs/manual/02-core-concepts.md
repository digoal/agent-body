# 02 — 核心理念与设计哲学（Core Concepts）

> **章节目标**: 深入阐述 Agent Body 作为「脑体分离 · Agent 本体（宿主机具身底座）」的底层心智模型（其中外置辅助工具隐喻是其功能侧面），重点掌握白黑名单颗粒度分级、放置建议哲学、跨大脑连续性与动态进程感知法则。

---

## 1. 为什么需要「Agent 本体」（宿主具身底座）？

在本地常驻运行 AI Agent 的工作流中，各类大模型（LLM）只是可热切换的瞬态大脑，开发者和 Agent 在宿主机上面临着三大结构性痛点：

```mermaid
graph TD
    P1["痛点 1: 跨会话/换脑失忆<br/>(换个窗口或模型就不知道机器上有什么)"] --> S["Agent Body<br/>(脑体分离 · Agent 本体)"]
    P2["痛点 2: 文件无序散落<br/>(代码/脚本/临时测试满天飞)"] --> S
    P3["痛点 3: 暴力扫描扫爆磁盘<br/>(盲目递归索引导致死机/泄密)"] --> S

    S --> C1["本体感觉与海马体<br/>(Brief / Memory / 接力胶囊)"]
    S --> C2["规约脊柱与反射弧<br/>(Placement / AOPCC / L0~L3)"]
    S --> C3["分级颗粒度感官<br/>(Granularity Tiering)"]
```

Agent 本体的核心定位：**它不是为了让 Agent 做好某一次任务的调度编排框架，也不是人类私人助理，而是让任意接入的 AI Agent 大脑拥有持久宿主机身体、感知物理全貌与保持跨大脑连续性的具身底座。**

---

## 2. 核心机制一：放置建议法则（Placement Advice）

在过去，Agent 在接到用户“写个脚本排查日志”或“临时起个 demo”的需求时，往往随意在当前目录甚至根目录创建文件，导致宿主机环境迅速劣化。

Agent 本体引入了 **放置建议机制（Placement Engine）**：
- 任何文件和对象产生前，优先向Agent 本体咨询；
- 内置针对工程、脚本、笔记、临时文件、技能等对象的推荐规范路径、命名模式与安全指引：

| 规则名称 | 对象类型 | 推荐基准路径 | 命名建议模式 | 伴随治理要求 |
|---|---|---|---|---|
| `shared_tools` | script / 工具 | `~/workspace/shared_proj/` | `{name}/` | 独立子目录，配备 README.md 与入口脚本，禁止硬编码敏感密码 |
| `work_projects` | project / 常规工作 | `~/workspace/work/` | `{name}/` | 每个工程独立版本控制，优先采用设计文档闭环验证 |
| `ai_skills` | skill / 智能体技能 | `~/workspace/skills/` | `{name}/` | 必须包含标准 SKILL.md，保障被高频调用的稳定性 |
| `open_source_src`| src / 开源浅克隆 | `~/workspace/src/` | `{name}/` | 克隆后进入根目录优先使用 `codegraph init` 生成代码地图 |
| `notes_and_lists`| note / 知识笔记 | `~/workspace/note/` | `{name}.md` | 好记性不如烂笔头，用于跨周期翻阅沉淀 |
| `temp_files` | tmp / 临时测试 | `~/workspace/tmp/` | `{name}` | 明确生命周期，会话完工时通过 `close` 一键自洁回收 |

---

## 3. 核心机制二：白黑名单与分级颗粒度扫描（Granularity Tiering）

传统桌面搜索工具或 RAG 引擎的致命缺陷是“一视同仁”：一旦开启目录扫描，就会盲目递归进 `node_modules`、`.cache`、`.git` 等海量小文件目录，不仅导致磁盘 I/O 飙升，而且会把 SQLite 数据库打爆几百兆甚至几 GB，还极易将 `.ssh` 密钥泄露。

Agent 本体从第一性原理出发，确立了 **三级颗粒度扫描体系**：

```mermaid
flowchart TD
    Path["扫描目标路径"] --> Check{"策略匹配<br/>(scan_policies)"}
    Check -->|白名单策略| Deep["Deep (深度到底)<br/>~/workspace/work/**<br/>递归解析所有文件/目录<br/>生成结构化元数据 + FTS5 全文索引"]
    Check -->|黑名单策略| Shallow["Shallow (浅层阻断)<br/>**/node_modules/**, **/.cache/**, ~/.ssh/**<br/>★ 仅记录当前目录实体本身标量<br/>★ 严禁下钻！跳过全部子目录与子文件"]
    Check -->|受限策略| Restrict["Restricted (受限浅探)<br/>~/workspace/src/**<br/>仅扫描顶层入口与 README.md"]
```

- **白名单（Deep）**：对核心工作区与沉淀库，递归扫描到底，提取大小、行数、标签并同步生成 FTS5 全文索引；
- **黑名单（Shallow）**：**敲门但不进屋**。Agent 本体会在资产表中记录“存在一个名为 `node_modules` 的目录”，记录其基本属性，但在文件系统遍历器层面直接调用 `it.skip_current_dir()`，**100% 杜绝解析任何子文件**；
- **受限区（Restricted）**：对浅克隆的庞大开源项目，只建顶层索引，不消耗过多存储。

---

## 4. 核心机制三：动态任务与非守护进程感知（Active Processes）

以往的运维工具（如 `systemctl status`）只能查看通过 systemd 纳管的系统级服务（如 PostgreSQL、Redis）。但 Agent 真正关心的往往是：
- 刚才后台起了一个 Python 训练脚本，还在跑吗？
- 为什么系统 load 突然飙高？是不是某个 cron 被卡死在无限循环了？
- 本地起了一个测试 HTTP 服务，到底监听在哪个端口？

Agent 本体直接深入 Linux 内核 `/proc` 文件系统与 `sysinfo`：
1. **智能过滤底噪**：自动过滤内核工作线程（`kthreadd` 系列）与 systemd 内部调度进程；
2. **提取动态任务元数据**：精准采集由用户或 Agent 会话启动的 Python 脚本、构建 Worker、Ollama 推理服务等；
3. **纳管运行时指标**：记录 PID、完整启动命令、CPU 占用率、物理内存大小、占用端口与启动时间，帮助 Agent 进行排障与资源防撞。

---

## 5. 核心机制四：关联图谱与生命周期自洁

1. **依赖关联（Links Engine）**：
   通过静态语法与文本分析，自动建立代码文件与代码文件、脚本与后台服务之间的依赖连线（如 `app.py` -> `depends_on` -> `postgresql:5432`），并支持一键导出 Mermaid 架构拓扑图；
2. **开工回溯与完工自洁（Changes & Session Close）**：
   - Agent **开工时**：调用 `changes since`，查看上次离线以来宿主机发生的所有新增、删除与修改；
   - Agent **完工时**：调用 `close <session_id>`，自动清理临时测试垃圾，将工单总结自动沉淀为一条长期记忆。

---

## 6. 核心机制五：微内核 (`kernel/`) 与周边 (`contrib/`) 分离及四大发行版

借鉴 PostgreSQL `src/backend/` + `contrib/` 插件体系，项目自 Phase 70~73 起落地了微内核与独立周边分离架构（详述见 [20-plugin-microkernel-architecture-spec.md](../design_doc/20-plugin-microkernel-architecture-spec.md)）：

- **`kernel/` 纯机制微内核**：仅包含 `body-sdk` / `body-protocol` / `body-kernel` 3 个核心 crate（8 张 `body_cat_*` 目录表 + 6 大开放 Routine + 7 大 Lifecycle Hook + 只读 `ObservabilityProvider` + `OutOfProcessFdwAdapter` 轨 B 沙盒），严格 0 业务/行业/观测协议词污染；
- **`contrib/` 独立周边扩展**：12 个遵循标准五件套与 `ext_<id>__*` 前缀隔离的插件模块按需挂载（含 `obs_telemetry` 可观测导出、`mem_pg_tx` PG 事务海马体、`mem_seekdb` OceanBase SeekDB 事务海马体与 `graph_relate` 嵌入式 openCypher 图谱）；
- **四大发行版谱系 (`distributions/`)**：在保留个人旗舰全功能版 `agent-body` 作为主线活跃版的同时，`distributions/` 下保留了 3 款零 C++/DuckDB 依赖的 **Maintenance-Only 冻结参考发行版**：`agent-body-kernel-minimal`（`3.9M`）、`agent-body-probe`（`6.7M` 政务云 AIOps 探针）与 `agent-body-dba`（`6.4M` 数据库专项哨兵）。

---

## 7. 核心机制六：全栈工业级可观测闭环 (Phase 74 · ISSUE #53)

详见 [21-observability-and-telemetry-spec.md](../design_doc/21-observability-and-telemetry-spec.md)：
- **全链路单一 `trace_id` & W3C `traceparent`**：从 HTTP/MCP/CLI 入口到内核审计 `AuditEnvelope`、`SlowOpRing` 与 SIEM RFC 5424 日志保持同一 `trace_id` 贯通；
- **标准 Prometheus / OpenMetrics 0.0.4**：旗舰版暴露 `GET /metrics`（18 种 `WaitEventId` 单调累计直方图 + RSS/FD/SQLite WAL + 活跃锁 + 24h 审计），精简发行版内置 `obs_telemetry` 提供 `metrics` / `diagnose` (`OBS-01~05`)；
- **结构化 JSONL 日志**：设置 `AGENT_BODY_LOG_FORMAT=json` 可零入侵切换守护进程与 Web 日志为单行 JSONL。

---

## 8. 活体治理与自愈免疫架构设计（Living Governance & Self-Healing）

随着多 Agent 长期驻留运行，系统真正面对的敌人不再是“冷启动能不能搜到”，而是 **信息熵增、记忆毒化、上下文隐性泄漏与资源空转**。围绕这四个第一性原理问题，Agent Body 补齐了 9 大活体治理能力：

1. **为什么不用内核 eBPF 做实时写穿失效？**
   内核 eBPF 需要 `root` / `CAP_BPF` 特权，难以在 macOS 与非特权容器里开箱运行。Agent Body 采用**用户态三道同步写穿屏障**：Pre/Post Hook 内联同步写穿失效 + Shell 写重定向路径追踪（`>`/`>>`/`tee`/`cp`/`mv`/`sed -i` 等）+ 读时 `stat`（mtime/size/sha256）兜底，配合后台 `FileWatcher` 与 1800s `FreshnessReconciler` 实现零特权且无异步竞态窗口的一致性保证。
2. **为什么 SKILL 省税必须靠物理冷库而不是“只靠 Hook”？**
   只要 `SKILL.md` 仍躺在宿主原生自动扫描目录里，宿主客户端在拼装 System Prompt 时就会全量加载 `description`，Hook 无法撤回已经塞进提示词的内容。因此必须先用 `skill audit` 诚实量化常驻泄漏，再通过 `~/.agent-body/skill_vault/` 物理停泊，需要时由 `skill wake` 走 `inject`（一次性注入）或 `stage`（TTL 软链 + `SessionEnd` 自动卸载）。
3. **为什么错误记忆与矛盾覆盖必须坚持 Append-Only 血缘？**
   硬删除历史记录会破坏可追溯性，直接把旧版本 `supersedes` 边反转则会在回滚时制造 DAG 环路。因此错误召回采用 `memories.demote_count`/`demote_reason`/`demoted_at` 分级降级与熔断（可 `restore`）；矛盾与修订覆盖提供 `keep_existing`（目标曾被 supersede 时前向克隆防成环）与 `replace_with_new`（N→1 原子写入新权威并淘汰旧节点），同时自动清扫被淘汰节点残留的孤儿 `contradiction_refs`。
4. **为什么事实层要下探到内容切片与手工收工录入？**
   文件级元数据在面对 50 页 PDF、Word、PPT、表格、字幕或带元数据图片时严重失焦。新增 `asset_segments` + `asset_segments_fts` 双表（纯 Rust 提取 + 可选本地 Ollama L2 增强），并开放 Assets / Segments / `fact_nodes` / `fact_edges` 四类事实的 **1:1:1 三端手工收工录入**（`merge` 增量合并 + 协作锁 `fencing_token` 防脑裂）。
5. **如何根治多 Agent 并行越用越乱与临时环境空转？**
   - **`agent_artifacts` 统一注册表**：按同名异源、SHA-256 内容哈希、描述 Jaccard 相似度、端口路径做 **4D 碰撞检测**，新建前 `check-create`，冲突后 `promote-canonical` 归正唯一权威；
   - **`session_resources/<session_id>.jsonl` 会话账本**：临时实证服务与下载代码收工前默认 `dry-run` 预览、`--apply` 白名单回收；标记为 `reusable_env` 的环境自动在 `<workspace>/note/`（可通过 `--note-dir` 指定）沉淀备忘笔记（含物料/位置/用法）后再安全停服；
   - **`AntiEntropyEngine` 6D 反熵增巡检**：持续扫描路径/哈希漂移、孤儿切片、悬空边、过期锁、陈旧记忆与技能目录漂移，提供幂等修复并保持 CLI / MCP / Web 三端 6D 全对等。

---

## 9. 脑体神经总线与三层执行诚实边界（v1.3 ~ v1.4 心智模型）

进入 `v1.3 ~ v1.4`，Agent 本体进一步把“感知、护栏、沉淀、治理”收敛为一套跨客户端统一心智模型：

1. **Brain-Body Bus 四原语**：所有接入层（CLI / MCP / Hooks / Web / Shell Shim）围绕 **`SENSE`（感知） / `GUARD`（门禁） / `COMMIT`（写穿沉淀） / `GOVERN`（反熵治理）** 四个语义原语收敛，避免每加一个功能就膨胀出一套孤立接口。
2. **Central PDP 与 IFC 信息流控制**：高危命令拦截、路径边界与敏感数据流转统一经过中心策略判定点（PDP），`mcp --gateway` 则在代理层叠加工具 Pinning（`fail_closed`/`warn`）与大输出有界蒸馏，减少盲目把巨型日志或不可信定义塞进上下文。
3. **三层执行强度诚实分级**（绝不把“提示词规范”包装成“内核硬阻断”）：
   - `os_pretool_hook`：宿主原生支持 PreTool Hook（如 Claude Code / Antigravity），可在工具执行前真实拦截；
   - `enforced_via_shim`：通过 opt-in Shell Shim（`agent-body shim install`）对单会话 `PATH` 中的 `git`/`docker`/`psql`/`cargo`/`curl` 等做命令级边界守卫，绝不污染全局 `~/.zshrc`；
   - `soft_rules_only`：宿主不支持硬 Hook 时，仅依赖软规约与事后审计，如实披露边界。
4. **记忆品质闭环治理**：在 Append-Only 血缘之上补充活跃品质分层（`golden`/`healthy`/`cooling`/`low`），支持 `memory boost` / `downweight` / `govern`（默认 `dry-run`）与显式重编译屏障 `memory recompile`。
