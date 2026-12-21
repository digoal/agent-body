# Agent Body — Agent 本体（宿主机具身底座）

> **脑体分离架构**：大语言模型与客户端是可随时切换的**瞬态大脑**，本项目是永驻物理宿主机的 **Agent 本体（Agent Embodiment Substrate）**。  
> **六大生理器官 × 单二进制交付**：感官与知识网络 · 小脑 AOPCC 反射 · 海马体与跨大脑连续性 · 规约脊柱与 `L0~L3` 包络 · 性能稳态代谢与自进化 · 多体联邦 Mesh。

[![Version](https://img.shields.io/badge/Version-v1.4.0-245A6B.svg)](docs/releases/v1.4.0.md)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B_%7C_1.99-BE653B.svg)](https://www.rust-lang.org/)
[![Tests](https://img.shields.io/badge/Workspace_Tests-1051_Passed-2F7A66.svg)](docs/src_doc/development.md)
[![Parity](https://img.shields.io/badge/MCP%2FCLI%2FWeb_Parity-43%2F43-1E4B5A.svg)](docs/manual/04-mcp-integration.md)
[![SQLite](https://img.shields.io/badge/SQLite-FTS5_Bundled-2F7A66.svg)](https://sqlite.org/)
[![MCP](https://img.shields.io/badge/Protocol-MCP_stdio-6B4C9A.svg)](https://modelcontextprotocol.io/)
[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**快速直达**：[系列演讲总览（6 讲 × 30 分钟专题 + 总览版）](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/index.html) · [深度技术演讲 PPT](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/agent-body-deck.html) · [对外路演 PPT](https://htmlpreview.github.io/?https://github.com/digoal/agent-body/blob/main/presentation/presentation.html) · [生产安装手册](INSTALL.md) · [零重扫演进活地图](EVOLUTION_GUIDE.md) · [30 天外部 Canary 外测](docs/eval/CANARY-30D.md) · [可复现评测归档](docs/eval/README.md)

---

## 30 秒看懂与一行命令上手

写给每天重度用 **Claude Code / Cursor / Codex / Antigravity** 的开发者——把你的跨会话交接、目录互斥锁、端口防撞与可追溯记忆，装进一个无外部服务依赖的本地 Rust 单二进制（Linux 旗舰版仅需常见系统库 `libstdc++6`）。

```bash
# 1. 下载签名 Release + SHA-256 校验安装到 ~/.local/bin（Linux/macOS x86_64 & arm64）
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh

# 2. 源码版 / 最新版一键初始化默认轻量档位（10 个核心 MCP 工具，净 inputSchema 2,817 B / tools 数组 3,589 B / tools/list 3,633 B）并打印客户端 MCP 配置片段
agent-body init --profile core --client claude   # 支持: claude | cursor | codex | agy | hermes | git（追加 --out-dir . 可在当前仓库生成 Hook）
# （10 个核心 MCP 工具，净 inputSchema 2,817 B / tools 数组 3,589 B / tools/list 完整响应 3,633 B）
```

**先说清适不适合你（来自仓内 68 组配对 A/B 实测，详见 [v1.2.0-ga-summary.md](docs/eval/v1.2.0-ga-summary.md)）**：

| 你的真实工作流 | 实测结果（不画饼） | 结论 |
|---|---|---|
| **隔夜续做同一仓库（`Track 3`，单客户端 `agy` CLI 实测 `n=48`；跨客户端切换为设计目标、欢迎实测）** | `cache_inclusive` 总 Token **`-47.28%`**、轮次 **`-33.33%`**（`6 -> 4` 轮）、跨库串扰 **`0`** | ✅ 强烈推荐接入 `core` 档与接力胶囊 |
| **仅看新生成 Token（`Track 3 uncached`）** | pooled **`-19.29%`**（Claude `-27.36%` / Gemini `-26.36%`），距 `-30%` 尚差 2.6–10.7 个百分点 | 🔬 公开剖析中，见 [track3-uncached-gap-analysis.md](docs/eval/track3-uncached-gap-analysis.md) |
| **单次冷启动一次性问答（`Track 1`）** | `uncached` **`+1.11%`**（仅持平冷启动税） | ❌ 一次性杂题不要装它指望省钱 |

> 🚀 **正在招募 3–5 位外部开发者参与 30 天实测（`2027-01-08` 公开复盘）**：5 分钟零宿主机破坏接入，哪怕第二天弃用也可以把真实槽点提给 [Canary Feedback](.github/ISSUE_TEMPLATE/canary_feedback.yml)（详见 [CANARY-RECRUITMENT.md](docs/eval/CANARY-RECRUITMENT.md)）。

---

## 为什么需要 Agent 本体？

市面上已有大量聚焦“对话摘要”或“外部向量记忆”的项目，但它们没有解决 AI Agent 在真实宿主机干活时更底层的断层：**LLM 只有临时大脑皮层，却没有常驻宿主机的物理身体（无本体感觉、无痛觉反射、无跨大脑连续性）**。

| 孤魂 Agent 的典型翻车现场 | 接入 Agent 本体后的确定性护航 |
|---|---|
| 不知道机器上已有 `pdftotext` 或源码仓库，反复 `pip install` / 重新克隆编译 | **宿主机事实感官 × 精准召回防护**：直接查询工具能力（`<=3` 字符词边界守卫 + `pg`/`k8s`/`ck` 短缩写单向词典防误命中）、进程/端口、Systemd/Cron、Git 仓库与 Know-How 知识网络 |
| 启动服务直接 `bind :8080` 撞崩线上进程；多 Agent 并发改同目录互相覆盖 | **小脑反射 × 协作锁**：`body_port_check` 毫秒防撞 + 祖先/后代目录互斥锁 + WFG 死锁环路检测 |
| 改动一个公共脚本，无意击穿下游 3 个 Systemd 服务和定时任务 | **宏微联邦爆炸半径**：`L1/L2/L3` 有向加权图谱多跳推演 + 桥接 `CodeGraph` 穿透函数级调用链 |
| 每次都要事前查表多走一整轮 LLM 对话税，或改文件后旧向量/旧记忆长期僵尸驻留 | **AOPCC 自适应并发 × 写穿保鲜**：开工签发乐观直通租约，碰壁后诊断内核 `< 2ms` 反查注入处方（含同步审计落库 MCP 端到端约 `3–9ms`）；改删即写穿失效 |
| 新建脚本随手乱丢污染工作区；换一个 LLM 客户端会话就彻底失忆 | **规约脊柱 × 海马体接力**：8 大规范放置自演化 + `<= 300 tok` 脱敏抗投毒跨大脑接力胶囊 |

> 💡 **产品边界与三层命名兼容（递弱代偿红线）**：本项目专为 **AI Agent 大脑** 提供宿主机具身底座，**绝不**内置主战 LLM ReAct 规划循环，**不替代** LangGraph/CrewAI 编排框架、Docker/gVisor 沙箱、Vault 密钥库、通用 OLTP 数据库或企业级 SIEM。对外叙事全面统一为「Agent 本体」，同时工程标识（`agent-body`、`body_*` 43 个原生 MCP 工具、`~/.agent-body/`）100% 向后兼容（详见 [04-agent-body-philosophy.md](docs/idea_doc/04-agent-body-philosophy.md) 与 [17-agent-embodiment-and-continuity-spec.md](docs/design_doc/17-agent-embodiment-and-continuity-spec.md)）。

---

## 全景分层架构与脑体闭环

![Agent Body 全景分层架构](docs/markdown/svg/architecture.svg)

```mermaid
flowchart LR
    BRAIN["瞬态大脑 (Antigravity / Claude Code / Cursor / Codex / CLI)"]
    subgraph BODY["Agent 本体 (agent-body · 单二进制具身底座)"]
        direction TB
        S["感官与知识网络<br/>(分级扫盘 / 多模态 L1A / Omni-RRF / L1~L3 图谱)"]
        C["小脑与规约脊柱<br/>(AOPCC 乐观租约 / 悲观防撞 / 放置自演化 / L0~L3)"]
        H["海马体与社会协同<br/>(FTS5+向量 RRF / 跨脑胶囊 / WFG 协作锁 / Mesh v1.0)"]
        E["免疫稳态与自进化<br/>(双域审计 / 18 Wait Events 性能体检 / P1~P5 探针 / Schema 自愈)"]
    end
    HOST["物理宿主机 & 微观符号<br/>(/proc · inotify · Systemd · Cron · CodeGraph)"]

    BRAIN <-->|"43 MCP / 34 CLI / Hooks / Web :8765"| BODY
    BODY <-->|"零幻觉只读采集 & L0~L3 受控反射"| HOST
    E -.->|"租约校准 / 写穿重建 / 规则沉淀"| C
    E -.->|"幽灵剪枝 / 记忆归档 / 反馈闭环"| S
```

---

## 核心实证与真机实跑示例 (Execution-Verified)

### 1. 工程与实证关键指标（`v1.4.0` 基线参考）

| 维度 | 实测指标 | 校验入口 |
|---|---|---|
| **架构规模与纯度** | 旗舰 `27` 顶层模块 · `43` MCP（`body_state` `66` actions） / `34` CLI / Web `1:1:1` 对齐 · `66` 核心 SPI + `13` 窄能力 SPI / `37` SQLite 表 · 微内核 `3` crates + `11` `contrib/` 五件套 + `3` 精简发行版 | `make evolution-check` / `make arch-check` |
| **帕累托实证基准 (`v4.1`)** | `W1~W22` A/B 负载 + `M1~M6` 微基准 + `DQ1~DQ12` 质量门禁 + `COMP-C1~C4` 竞品对标 + `PR-01~16` 账本；放置 `~30 μs`、3 跳图遍历 `~120 μs`、FTS5 `~250 μs`、Token 节省 `99%+` 且质量净升 | `agent-body bench run --suite full` |
| **代码质量与自愈硬化** | **1051 项全工作区测试**（`29` 套集成套件，`1045 passed / 0 failed / 6 ignored`，含根包、微内核 `kernel`/`protocol`/`sdk`/`dba`、`contrib` 与 `distributions`）· `0` `unwrap`/`expect` · `0` `>1000L` 文件 · `2/15` 静默 `let _ =` · `18/18` `WaitEventId` · 事务式老库无损 Schema 自愈与 FTS5 重建 | `make quality-gate && make test` |
| **端到端无头视觉验真** | Playwright 14 大 WebUI 工作台 + 7 幕真引擎路演 + 老库热迁移 E2E 回归（`verify-webui`）+ 17 份演说 HTML 零溢出/零重叠验真（`verify-decks`） | `make verify-webui` / `make verify-decks` |

### 2. 真实 CLI 执行输出（实跑输出示例）

<details open>
<summary><b>展开查看真实执行输出：本体六器官自省 / 五维稳态 / 规范放置 / 端口防撞</b></summary>

```text
$ agent-body body manifest
🧬 Agent 本体身份证: body-54f9ef0a9a203852 (digoal-home, linux / x86_64)
📦 活跃接力胶囊: 0 | 六大器官状态:
  - sensory      [ready] 感官与本体感觉 (Fact Graph & Assets)
  - cerebellum   [ready] 小脑与条件反射 (AOPCC & Hooks)
  - hippocampus  [ready] 海马体与连续性 (Memory & ContinuityCapsule)
  - spine        [ready] 规约脊柱 (Placement & AutonomyEnvelope)
  - metabolism   [ready] 代谢免疫与自稳态 (Dual-Domain Audit & Freshness)
  - social       [ready] 社会协同 (Coordination Locks & Mesh)

$ agent-body body vitals
🩺 五维本体生命体征 [body-54f9ef0a9a203852]: 综合稳态分 99.9/100 (healthy)
  - 感官清晰度      (25%): 100.0 [healthy] 资产 2000 条 · 节点 402 · 边 938
  - 反射灵敏度      (20%):  99.3 [healthy] 24h 反射样本 297 条 (命中 295 / 碰壁 2)
  - 海马体纯净度     (20%): 100.0 [healthy] 记忆 32 条 · 活跃胶囊 0 个
  - 代谢健康度      (20%): 100.0 [healthy] 最高磁盘使用率 83.2% · 过期锁 0 个
  - 免疫可溯度      (15%): 100.0 [healthy] 抽检最近 200 条双域审计流水

$ agent-body place suggest --type script --name sec_fetcher --intent "抓取美股财报"
推荐目标路径:   "<workspace>/shared_proj/sec_fetcher/"
命中规范规则:   shared_tools (长期沉淀的可复用脚本与程序库)
冲突状态:       ✅ 路径空闲可用

$ agent-body env port 8765
{
  "port": 8765,
  "status": "FREE",
  "conflict": null,
  "recommended_free_ports": [],
  "advice": "✅ 端口 8765 处于空闲可用状态，可以安全绑定启动服务。"
}
```

</details>

---

## 三象限护城河与跨大脑主权账本（总设计师视角）

把能力按**「技术演进 × 厂商激励 × 物理边界」**切开（详见 [05-strategic-moat-and-vendor-incentives.md](docs/idea_doc/05-strategic-moat-and-vendor-incentives.md)）：

| 象限 | 核心判断 | `agent-body` 策略与锚点 |
|---|---|---|
| **象限 A · 厂商未来会解决** | 单客户端自动 Compact/输出折叠、冷热技能惰性加载（固定订阅 COGS 压迫厂商 18~24 个月内 `>80%` 概率内化）、云端锁定记忆、单仓库静态搜索与静态规则 | **借势不内卷 / 过渡杠杆可卸载**（不盲目叠加冷前缀税，见 Track 1 `+1.11%`） |
| **象限 B · 商业激励冲突（永久护城河 #1）** | 跨厂商热切换与记忆主权、跨大脑 `1.0x/1.25x/0.1x` 加权成本对比与路由、API 按量场景防浪费审计、第三方记忆问责/熔断/Shadow A-B 证伪、离线零上传隐私脱敏 | **护城河 #1**：独立防浪费与零锁定账本（`SovereignLedger`/`skill_vault`/`SecretRedactor`） |
| **象限 C · 单一 Agent 物理硬限（永久护城河 #2）** | 概率 LLM 非分离性要求的环外确定性能力代理（诚实区分 `os_pretool_hook` 与 `soft_rules_only`）、跨进程锁与端口防撞、超 Git 的 `OUT_OF_AGENT` 因果时间线与物理回收、精确 `COUNT(*)` 宿主图谱 & Mesh | **护城河 #2**：驻留宿主机的跨进程物理控制面（`fencing_token`/`L0~L3`/Watcher） |

```bash
# 一键同口径审计 Antigravity / Claude Code / Codex 三大脑护城河账本（0 新表 / 0 新 MCP 工具）
agent-body hooks token-audit --client all --latest 12 --sovereign
# 等价 MCP: body_state(action="sovereign_ledger") | WebUI: 治理 → Hooks 运维（GET /api/v1/body/sovereign-ledger）
```

---

## 活体治理九大核心特色（Living Governance & Self-Healing）

不只“能存能搜”，更让宿主机本体在长期多 Agent 协作中**越用越准、越用越干净**：

| 特色能力 | 核心机制 | 主要入口（CLI / MCP `body_state`） |
|---|---|---|
| **1. 错误记忆分级降级与熔断** | `memories` 新增 `demote_count`/`demote_reason`/`demoted_at`；全检索通道过滤，支持 `restore` 平反恢复 | `memory demote\|restore\|demoted` / `memory_demote\|restore\|demoted` |
| **2. 内容级与多模态语义切片** | `asset_segments` + `asset_segments_fts` 双表；纯 Rust 解析 `.docx/.xlsx/.pptx`/PDF/字幕/PNG `tEXt` + 可选 Ollama L2 | `asset segments` / `asset_segments` + `body_asset_search` |
| **3. SKILL 冷库真按需唤醒** | 诚实量化原生目录常驻泄漏；物理停泊 `~/.agent-body/skill_vault/`，`wake` 支持 `inject` 一次注入 / `stage` TTL 软链 | `skill audit\|vault-park\|vault-restore\|wake\|unstage` / `skill_*` |
| **4. 用户态三道同步写穿屏障** | 非 eBPF、零 root 特权、无异步竞态：Hook 内联写穿 + Shell 写重定向追踪 + 读时 `stat` 兜底 | `hooks pre\|post` / `body_hook_pre\|post`（自动生效） |
| **5. 多 Agent 资产 4D 碰撞防重** | `agent_artifacts` 统一注册表；同名异源 / SHA-256 / 描述 Jaccard / 端口路径 4 维碰撞预检与权威归正 | `skill artifacts\|collisions\|check-create\|promote-canonical` / `artifact*` |
| **6. 实证环境账本与笔记停服** | `~/.agent-body/session_resources/<id>.jsonl` 记账；`dry-run` 预览 + `--apply` 白名单回收；`reusable_env` 先写 `~/new/note/` 再停服 | `body session resources\|register-resource\|reclaim` / `session_*` |
| **7. 活元数据 6D 反熵增自纠错** | `AntiEntropyEngine` 六维扫描（漂移/孤儿切片/悬空边/过期锁/陈旧记忆/技能漂移）与幂等自愈，CLI/MCP/Web 全对等 | `feedback anti-entropy [--repair]` / `anti_entropy_report\|repair` |
| **8. 事实层三端手工收工录入** | Assets / Segments / `fact_nodes` / `fact_edges` 统一 `merge` 录入 + `fencing_token` 防脑裂（1:1:1 同源） | `fact manual asset\|segment\|node\|edge` / 9 个 `fact_*` |
| **9. 矛盾/修订记忆原子权威覆盖** | Append-Only 不可变血缘；`keep_existing` 前向克隆防成环、`replace_with_new` N→1 覆盖 + 孤儿 `contradiction_refs` 自动清扫 | `memory conflicts\|override` / `memory_conflicts\|override` |

---

## 四大发行版谱系（旗舰全功能 × 零 C++ 微内核精简版）

借鉴 PostgreSQL `src/backend/` + `contrib/` 架构哲学，本项目实现了纯机制微内核（`kernel/`）与 11 个标准五件套周边扩展（`contrib/`，含 `obs_telemetry` 可观测导出、`mem_pg_tx` PG 事务海马体与 `graph_relate` 嵌入式 openCypher 图谱；维护态冻结边界见 [adr-contrib-distributions-freeze.md](docs/design_doc/adr-contrib-distributions-freeze.md)）的物理隔离，按场景交付四款产物（详见 [20-plugin-microkernel-architecture-spec.md](docs/design_doc/20-plugin-microkernel-architecture-spec.md) 与 [21-observability-and-telemetry-spec.md](docs/design_doc/21-observability-and-telemetry-spec.md)）：

| 发行版 | 二进制名 | 体积参考 | 运行依赖 | 核心能力与适用场景 |
|---|---|---|---|---|
| **个人旗舰版** | `agent-body` | 全功能单二进制 | SQLite + DuckDB (`libstdc++6`) + Web UI | 43 MCP + 34 CLI + 昼夜 10 大工作台 Web UI + 7 幕路演 + Benchmark v4.1 + `/metrics` + W3C Trace |
| **政务云 AIOps 探针** | `agent-body-probe` | `~6.7 MB` | **纯 Rust（零 DuckDB / 零 C++）** | Linux/JVM/Nginx 只读采集、mTLS/RLS、合规脱敏、SIEM、CMDB 轨 B 沙盒与 `obs_telemetry` (`metrics`/`diagnose`) |
| **DBA 专项哨兵** | `agent-body-dba` | `~6.4 MB` | **纯 Rust（零 DuckDB / 零 C++）** | PostgreSQL / 达梦 / 人大金仓实例与参数诊断、脱敏合规与 `OBS-01~05` 自诊断 |
| **纯微内核最小版** | `agent-body-kernel-minimal` | `~3.9 MB` | **纯 Rust（`0` `contrib`）** | 8 张 `body_cat_*` 目录表 + 7 Hook + 6 Routine + 轨 B 沙盒最小防腐验证基座 |

---

## 快速上手 (Quick Start)

> 💡 **完整生产部署、跨平台依赖矩阵、Docker（含 `--target probe` 极简镜像）与 Systemd 托管**：详见 [INSTALL.md](INSTALL.md)。

### 1. 编译安装（旗舰版与零 C++ 精简版）

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 方式 A：编译安装全功能旗舰版（自动初始化 ~/.agent-body/body.db 并执行事务式 Schema 自愈）
make build && make install
export PATH="$HOME/.local/bin:$PATH"
agent-body preflight && agent-body status

# 方式 B：按需编译零 DuckDB / 零 C++ 运行时精简发行版并自检（各发行版独立于根 workspace）
cargo build --locked --release --manifest-path distributions/kernel-minimal/Cargo.toml
cargo build --locked --release --manifest-path distributions/aiops-probe/Cargo.toml
cargo build --locked --release --manifest-path distributions/dba-sentinel/Cargo.toml
./distributions/aiops-probe/target/release/agent-body-probe self-check && ./distributions/dba-sentinel/target/release/agent-body-dba self-check
./distributions/aiops-probe/target/release/agent-body-probe metrics | head -n 20
./distributions/aiops-probe/target/release/agent-body-probe diagnose
```

### 2. 日常高频 CLI 工作流

```bash
# 1. 开工获取硬件、活跃任务、最近资产、长期记忆与 AOPCC 乐观直通租约
agent-body brief

# 2. 写新脚本/建项目前先问规范放置路径，终结工作区散落污染
agent-body place suggest --type script --name sec_fetcher --intent "抓取美股财报"

# 3. 启动服务前探测端口冲突（支持自动推荐连续空闲端口）
agent-body env port 8080

# 4. 修改公共模块前推演 L1/L2/L3 多跳爆炸半径，或穿透 CodeGraph 查微观函数调用方
agent-body links impact <workspace>/shared_proj/demo.py
agent-body links codegraph <repo-root> StorageProvider

# 5. 跨会话混合检索历史决策与排障经验（FTS5 + CJK 回退 + 本地向量 RRF）
agent-body memory search "数据库连接池故障应急" --hybrid

# 6. 查看本体六器官状态、五维稳态与 Prometheus / OpenMetrics 指标
agent-body body manifest && agent-body body vitals
agent-body body metrics --format prometheus | head -n 20

# 7. 启动单二进制 Web 2.0 监控大屏（10 大工作台 / 昼夜双主题 / SSE / 7 幕真引擎路演 / 默认 :8765）
agent-body web --port 8765

# 8. 会话完工自洁（清理临时测试文件并沉淀工单纪要进长期记忆）
agent-body close session-20261128-01 --clean-temp

# 9. 如需可逆卸载并清理受管 Hook / 状态目录（切勿直接删目录残留 Hook）
agent-body uninstall --out-dir . --purge-data --dry-run
```

### 3. AI Agent MCP 原生挂载（支持 `core` 减税档位）

在 Claude Code、Claude Desktop、Codex、Cursor 或 Antigravity 的 MCP 配置中挂载（可执行 `agent-body init --profile core` 一键初始化并打印配置片段，各客户端配置文件路径与档位矩阵见 [04-mcp-integration.md](docs/manual/04-mcp-integration.md)；默认 `core` 仅暴露 10 个核心工具且 Schema `< 4 KB`（`tools` 数组 `3,589 B` / 完整响应实测 `3,633 B`），已内置 `include_receipt` 与 `body_memory_add` 的 `supersedes_id` / `expected_version`，立省 `~92%` Schema Context 税；如需记忆退役与历史追溯，可直接在 CLI 使用 `agent-body memory audit --retire-id <ID>` / `--history-id <ID>`，或将 `mcp_profile` 设为 `"full"` 调用 `body_memory_audit`；配合 `agent-body hooks generate --client agy --out-dir ~` 即可开箱获得 `token_optimizer.py` + `.ripgreprc` 原生 Token 守卫）：

```json
{
  "mcpServers": {
    "agent-body": {
      "command": "agent-body",
      "args": ["mcp"]
    }
  }
}
```

### 4. 质量门禁与全栈验证

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make quality-gate                 # 7 项确定性门禁 (evolution / citizen-audit / arch / panic / hygiene / strict / tooling)
RUST_TEST_THREADS=1 make test     # 全工作区 1051 项单元/集成/契约/迁移/MCP/Web E2E 测试
make verify-webui                 # Playwright 14 大 WebUI 工作台 + 7 幕路演 + 老库无损迁移 E2E 验真
make verify-decks                 # Playwright 17 份演说 HTML 视觉与快捷键全检
```

---

## 双引擎自进化体系 (Self-Evolution Flywheel)

Agent Body 将“运行时自我保鲜纠偏”与“工程迭代零重扫演进”打通为双引擎闭环：

- **运行时自进化（Runtime Self-Evolution）**：
  - **写穿保鲜与无损自愈**：`FreshnessReconciler` 周期对账物理磁盘、`/proc` 端口与 `.codegraph/`，自动重置变更向量与剪枝幽灵节点；[schema_reconcile.rs](src/storage/sqlite_provider/schema_reconcile.rs) 启动即完成老库事务式列改名/补列、FTS5 脱同步自动重建与 SQLite WAL `64MB` 有界控容（详见 [13-freshness-and-self-evolution-spec.md](docs/design_doc/13-freshness-and-self-evolution-spec.md)）。
  - **五点探针 × 双域审计 × Shadow A/B 证伪**：`P1~P5` 探针与 `IN_AGENT`/`OUT_OF_AGENT` 双域审计流驱动 AOPCC 乐观租约滑窗升降级与 `PlacementLearner` 目录聚类演化；三态 `[runtime]` 支持 `shadow_ab` 真实世界对照与 `H1~H5` 自动写穿自愈，异常证据自动去重入账 [user_feedback.md](user_feedback.md)（详见 [16-dual-domain-audit-and-self-evolution-spec.md](docs/design_doc/16-dual-domain-audit-and-self-evolution-spec.md)）。
- **工程态自进化（Engineering Self-Evolution · O(1) 一等公民传导）**：
  - 任何战略、架构或源码变更就像公司下发指令，必须高效、精准穿透到全仓毛细血管而不漏一处。新会话遵循 [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md) 的 **Tier-0 零重扫协议**，编码后执行 `make citizen-impact`（基于 `git diff` O(1) 列出受影响的 16 类一等公民毛细血管与最小验证命令，告别全仓盲扫），提交前由 7 项确定性门禁（含 `evolution-check` 与 `citizen-audit` 8 项动态交叉审计）自动守卫配置、测试、Rustdoc、CLI help、手册、发版说明、演说 HTML 与技术长文零漂移。

---

## Phase 99：信任收敛与运行时正确性基线

在不新增 MCP 工具、CLI 顶层命令、Web 工作台与 Cargo 依赖的前提下，完成一轮面向终局的基础收敛：

- **执行边界**：L3 高危路径与破坏性命令在主 Hook 稳定 `deny`，客户端桥接故障时 fail-closed；
- **并发正确性**：SQLite `BEGIN IMMEDIATE`、PostgreSQL 资源级 advisory xact lock、排他资源部分唯一索引与老库重复锁无损收敛；
- **内核持续性**：持久化扩展同版本幂等重装、版本升级显式走 `Upgraded` 路径；
- **暴露面**：非回环 API 读与 SSE 统一鉴权，Mesh 配置 Scope 后强制绑定来源节点；
- **可验证性**：PG 18 集成测试进入 CI 强制作业，probe 退出前显式 flush SIEM outbox；
- **回归基线**：全工作区 **711 项测试全绿**，六重质量门禁零漂移。

详见 [roadmap-phase99.md](docs/src_doc/roadmap-phase99.md)。

---

## Phase 100.1：统一动作信封与规范审计事件日志

- **ActionEnvelope**：一次动作统一携带身份、能力、策略、幂等键、fencing 与 trace；
- **规范日志优先**：proc / FDW / BgWorker / HTTP 审计先写 `kernel_event_log(stream="audit")`，SIEM 等作为投影；
- **可关联检索**：支持按 `action_id` 精确回放，SQLite 老库无损补列；
- **回归基线**：全工作区 **711 项测试全绿**，PostgreSQL 真机补验 4/4 通过。

详见 [roadmap-phase100.md](docs/src_doc/roadmap-phase100.md)。

---

## Phase 100.2：窄能力 SPI 与静默空实现清理

- **能力拆分**：`StorageProvider` 直接继承 `EventLogStore` / `AuditStore` / `CoordinationStore`，核心方法从 96 收敛为 81；
- **规范类型复用**：`EventLogStore` 使用 `body-sdk` 的 `KernelEventRecord` / `EventQueryFilter`，Phase 100.2 阶段旗舰三端明确返回 `Unsupported`，Phase 100.3 已完成适配；
- **失败显性化**：29 个静默空默认实现全部清理，保留 6 个有真实语义的 fallback；
- **契约门禁**：SQLite / DuckDB / PostgreSQL 窄能力契约进入自动化与 CI 强制作业；
- **回归基线**：全工作区 **716 项测试全绿**。

详见 [roadmap-phase100.md](docs/src_doc/roadmap-phase100.md)。

---

## Phase 100.3：旗舰 ports/adapters 与可重建投影

- **规范源落地**：SQLite / PostgreSQL / DuckDB 三端实现 `EventLogStore`，老库自动回填历史审计，跨库迁移保留规范事件流；
- **canonical-first**：旗舰审计先写版本化 `kernel_event_log`，再投影 `audit_events`、JSONL 链、SIEM outbox 与 DuckDB；
- **可重建、可验真**：新增 `storage projections rebuild|check`，支持删除投影后重建、幂等重放与首个差异定位；
- **生命周期入账**：会话 started/closed 与协作锁、等待队列、GC 事件进入规范日志；
- **边界不变**：43 MCP、33 顶层 CLI、现有 Web 交互与 `presentation/` 均保持不变；
- **回归基线**：Phase 100.3 历史基线；当前 `v1.4.0` 全工作区 **1051 项测试**（实测 `1045 passed / 0 failed / 6 ignored`；5 项 release benchmark 与 1 项 doctest 按门禁忽略）。

详见 [roadmap-phase100.md](docs/src_doc/roadmap-phase100.md)。

---

## `v1.4.0` 里程碑：RFC 24 脑体神经总线、MCP Gateway 与 Opt-In Shell Shim

在零新增外部 Cargo 依赖、维持 `43` 个原生 MCP 工具（`body_state` `66` actions）与 `37` 张 SQLite 表的前提下，`v1.4.0` 按 [RFC 24](docs/design_doc/24-brain-body-bus-and-connectors-spec.md) 分三阶段完成脑体协作面升级，详见 [docs/releases/v1.4.0.md](docs/releases/v1.4.0.md)：

- **B1 · 脑体神经总线（`941e0a4`）**：`src/hooks/bus/{mod,pipeline,types}.rs` 收敛 4 条正交原语（`SENSE`/`GUARD`/`COMMIT`/`GOVERN`）与 `ReflexPipeline`；声明式 `ClientCapabilityProfile` 与 3 级 `EnforcementTier` 覆盖 6 家客户端（`antigravity`/`claude`/`cursor`/`codex`/`hermes`/`git`），落地 `src/hooks/connectors/{mod,native,native_render}.rs` 与 `src/hooks/middleware/{mod,capability_audit,pdp_guard}.rs` 并拆瘦 `bridge_clients.rs` / `client_gen.rs`。
- **B2 · MCP Gateway 与认知面收敛（`1a68207`）**：新增 `agent-body mcp --gateway`（`src/hooks/connectors/mcp_gateway.rs`、`src/api/mcp_gateway.rs`、`src/hooks/middleware/{ifc_guard,trajectory_distill}.rs`），支持 SHA-256 供应链钉扎 Fail-Closed、递归注入/不可见 Unicode 扫描、PDP/IFC、脱敏蒸馏、`TrajectoryGuard` 与双域审计（本地回环额外延迟 **P99 `< 2ms`**）；新增 `minimal` **4 工具**认知档位（`< 6KB`）。
- **B3 · Opt-In Shell Shim 与诚实分级（`b38d99a`）**：新增第 **34** 组顶层 CLI `agent-body shim {install,status,uninstall}`（`src/hooks/connectors/{shim_lifecycle,shell_shim,shell_shim_rules}.rs`），单二进制 `argv[0]` 硬/软链分发（`git`/`docker`/`psql`/`cargo`/`curl`），零 DB 启停、零改写 shell rc、100% 无残留卸载；只读快路径实测 **`p50=1µs / p99=21µs`**（`< 5ms` SLA），`SovereignLedgerEngine` 诚实分级 `os_pretool_hook` / `enforced_via_shim` / `soft_rules_only`。

---

## `v1.3.0` 里程碑：M0–M4 终局闭环与记忆品质治理

在维持 `43` 个原生 MCP 工具、`33` 组顶层 CLI 与零新增外部 Cargo 依赖的前提下，`v1.3.0` 完成 M0–M4 五阶段工程化收口、记忆血缘/品质治理工作台及 CLI 分层瘦身。详见 [docs/releases/v1.3.0.md](docs/releases/v1.3.0.md) 与 [roadmap-endgame-m0-m4.md](docs/src_doc/roadmap-endgame-m0-m4.md)，kernel 战略见 [ADR](docs/design_doc/adr-kernel-runtime.md)。

- **记忆血缘与品质治理（`dc0aaa6`）**：CLI `memory detail|quality|boost|downweight|govern`、MCP `body_state` 5 项动作（共 **66** actions）、Web REST `GET/POST /api/v1/memories/{detail,quality,boost,downweight,govern}` 与 `09_memory_governance.js` 独立面板。
- **M0 核心收敛（`d34f35f`）**：`ColdExportReport` 离线一致性快照导出（`src/storage/sqlite_provider/cold_export.rs`）、非核心工具 `"defer_loading": true`（`core10 < 12KB`）、`kernel/body-kernel/src/fault_injection.rs`、`scripts/real_task_eval.py` 与 `skills/agent-body-evolution-radar/SKILL.md`（C15）。
- **M1 中央安全控制面（`c164dab`）**：中央 PDP（`src/body/pdp_engine.rs`，debug P50=7µs / P99=28µs / MAX=54µs < 500µs SLA）、双标签 IFC Taint Vault（`secret_ref` 零明文）、`trajectory_guard.rs`（联合 P99=59.83µs），`tests/m1_security_adversarial.rs` **42/42 拦截（0.00% ASR）**。
- **M2 `MemoryRecord v2` 与预算信封（`cee6f42`）**：`taxonomy.rs` 只读守卫、`memory recompile` 显式重编译屏障、`surprise.rs` 惊喜门禁、纯 Rust 稀疏 `ppr.rs` 与 UTF-8 字符边界安全预算信封，`tests/m2_memory_v2_eval.rs` **P95=2.408ms (<15ms SLA)**。
- **M3 供应链安全与合规套件（`f547f2d`）**：`supply_chain.rs` + `plugin_security.rs` 递归投毒与不可见 Unicode 扫描、SHA-256 能力钉扎 **Fail-Closed**、`input_examples`（≤5）、`kernel/body-kernel/src/conformance.rs` 与 `tests/m3_conformance_kit.rs`。
- **M4 双轨控制面与联邦（`2e198b8`）**：双轨 `vqueue.rs`（在线 **P99 jitter -8.87% < 15% SLA**）、原子 `task_claim.rs`（租约 + Fencing Token，双宿主 12 Agent **0 脑裂**、200/200 唯一 `ab-<8-hex>`）、Ed25519 联邦（`federation.rs`）、TTL CoW `state_branch.rs` 与 `tests/m4_control_plane_stress.rs`。

---

## 演进路线：PostgreSQL SPI 事务级海马体（Phase 76 ~ 78）

在不打破「脑体分离」与「递弱代偿防膨胀」红线（**绝不内置大模型推理/训练循环、绝不将 GB 级权重存进 PG 堆表、严禁跨推理持 2PL 长锁**）的前提下，项目基于 [22-pg-tx-memory-spi-a-to-b-spec.md](docs/design_doc/22-pg-tx-memory-spi-a-to-b-spec.md) 与 [roadmap-phase76-78.md](docs/src_doc/roadmap-phase76-78.md)，以第 11 个独立周边扩展 `contrib/mem_pg_tx/` + 旗舰无侵入适配（SQLite 透明降级、43 工具零膨胀）三阶段推进**方案 A → 方案 B** 事务级记忆原型：

| 里程碑 | 核心目标 | 量化硬验收门禁与实测 | 状态 |
|---|---|---|:---:|
| **Phase 76 (M1 · 方案 A 事务底座)** | 落地 `TxMemoryProvider` / `PgTxMemoryAdapter`（连接池 + 同键 `pg_advisory_xact_lock` 写穿 + `REPEATABLE READ READ ONLY` 快照读 + LSM 解耦检索段与墓碑过滤 + SQLite 降级）并贯通 AOPCC 租约与 `ContinuityCapsule` | PG 18.6 真机实测 16 线程 × 5 并发写（80 tx）丢写率 **`0%`** · `search_tx` **`P50 = 3.28 ms` / `P99 = 4.34 ms`** (`< 20 ms`) · 僵尸召回率 **`0%`** · `W20` 基准全绿 | ✅ 已完成 |
| **Phase 77 (M2 · 方案 A 满血形态)** | 在 `L1_AUTONOMIC` 守护挂载空闲期 `SleepTimeCompactor` 与 STC 显著性评分（`SalienceScorer`），叠加低可预测查询自动旁路门禁（`QueryPredictabilityGate`）、三端 `sleep_action`/`force` 与 `OUT_OF_AGENT` 脱敏审计 | PG 18.6 真机实测压缩比 **`3.73×`** (`272→73 tok`) · 保留事实 **`100% (6/6)`** · 热路径 **`P50 = 5.19 ms` / `P99 = 10.65 ms`** (`< 20 ms`) · Bench `v4.0` (`W21`/`DQ11`/`PR-15`) 全绿 | ✅ 已完成 |
| **Phase 78 (M3 · 方案 B 快慢权重闭环)** | 落地 `FastWeightCheckpointSpi` + JSON-RPC 2.0 旁路控制面（零推理/权重进本体）、`fast_weight_snapshots` 血缘、三门禁原子切换、`selective_unlearn`、epoch 回滚与 `ContinuityCapsule v2` 热挂 | PG 18.6 **1,000,003 事件**实测 **`search_tx P50 = 2.66 ms` / `P99 = 4.42 ms`** (`< 20 ms`) · `lineage P99 = 1.94 ms` · 回滚 **`24 ms`** · 3 类故障 `100%` 拦截 · Bench `v4.1` (`W22` `320→48 tok`/`DQ12`/`PR-16`) 全绿 | ✅ 已完成 |

---

## 文档全景导航

### 1. 思想起源与角色视角指南

| 类别 | 推荐入口 | 核心价值 |
|---|---|---|
| **思想哲学 (`docs/idea_doc/`)** | [00-comparative-advantage-origin.md](docs/idea_doc/00-comparative-advantage-origin.md) · [03-modular-body-architecture.md](docs/idea_doc/03-modular-body-architecture.md) · [04-agent-body-philosophy.md](docs/idea_doc/04-agent-body-philosophy.md) | 比较优势缘起 → 三位一体内核 → 「脑体分离 · Agent 本体」第一性原理 |
| **角色指南 (`docs/arch/`)** | [01-for-architects.md](docs/arch/01-for-architects.md)（架构师） · [02-for-developers.md](docs/arch/02-for-developers.md)（开发者） · [03-for-users.md](docs/arch/03-for-users.md)（用户与 Agent） | 存储 SPI/锁算法/NFR、27 模块与 4 大 How-To、作业六部曲与 FAQ |
| **演进与交付 (`docs/src_doc/`)** | [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md) · [roadmap-phase98.md](docs/src_doc/roadmap-phase98.md) · [roadmap-phase86.md](docs/src_doc/roadmap-phase86.md) · [roadmap-phase85.md](docs/src_doc/roadmap-phase85.md) · [roadmap-phase84.md](docs/src_doc/roadmap-phase84.md) · [development.md](docs/src_doc/development.md) · [progress.md](docs/src_doc/progress.md) · [product-boundaries-and-governance.md](docs/src_doc/product-boundaries-and-governance.md) | 零重扫活地图、Phase 84~98 路线图、29 套 Rust + 3 套 Python 测试、全阶段里程碑与治理边界 |

### 2. 官方使用手册（[`docs/manual/`](docs/manual/README.md) · 10 卷）

- [01-getting-started.md](docs/manual/01-getting-started.md) 快速上手与编译部署 · [02-core-concepts.md](docs/manual/02-core-concepts.md) 核心理念与黑白名单分级扫描 · [03-cli-reference.md](docs/manual/03-cli-reference.md) 全量 34 组 CLI 实战字典 · [04-mcp-integration.md](docs/manual/04-mcp-integration.md) 43 个原生 MCP 工具接入 · [05-daemon-and-watcher.md](docs/manual/05-daemon-and-watcher.md) 常驻守护与 `inotify` 防抖
- [06-advanced-features.md](docs/manual/06-advanced-features.md) 端口防撞/断链修复/WFG 死锁/GC/TUI · [07-troubleshooting.md](docs/manual/07-troubleshooting.md) 排障 FAQ · [08-web-dashboard.md](docs/manual/08-web-dashboard.md) Web UI 2.0 昼夜蓝图与 10 工作台 · [09-hooks-integration.md](docs/manual/09-hooks-integration.md) Hook 驱动引擎与 Pipeline · [10-benchmark-and-roi.md](docs/manual/10-benchmark-and-roi.md) 实证 Benchmark v4.1 与 `PR-01~16` 存证账本

### 3. 核心架构与技术规格说明书（[`docs/design_doc/`](docs/design_doc/)）

| 领域 | 规格文档 |
|---|---|
| **基础架构与接口** | [03-feature-spec.md](docs/design_doc/03-feature-spec.md) 功能规格 · [05-architecture.md](docs/design_doc/05-architecture.md) 分层架构 · [06-api-spec.md](docs/design_doc/06-api-spec.md) API/MCP 契约 · [07-data-model.md](docs/design_doc/07-data-model.md) 37 SQLite 逻辑表（31 基础 + 6 FTS5 虚拟）模型 · [09-modular-roadmap.md](docs/design_doc/09-modular-roadmap.md) 模块化路线 |
| **安全、并发与图谱联邦** | [11-security-spec.md](docs/design_doc/11-security-spec.md) 五层纵深安全与抗投毒 · [14-graph-intelligence-and-mesh-protocol-spec.md](docs/design_doc/14-graph-intelligence-and-mesh-protocol-spec.md) `L1~L3` 图谱与 `MeshEnvelope v1.0` · [15-adaptive-optimistic-pessimistic-concurrency-spec.md](docs/design_doc/15-adaptive-optimistic-pessimistic-concurrency-spec.md) AOPCC 乐观-悲观自适应并发 · [19-knowledge-network-and-graph-recall-spec.md](docs/design_doc/19-knowledge-network-and-graph-recall-spec.md) 行业 Know-How 知识网络与 Omni-RRF |
| **本体稳态、审计与自进化** | [13-freshness-and-self-evolution-spec.md](docs/design_doc/13-freshness-and-self-evolution-spec.md) 新鲜度对账、Schema 自愈与 `P1~P5` 探针 · [16-dual-domain-audit-and-self-evolution-spec.md](docs/design_doc/16-dual-domain-audit-and-self-evolution-spec.md) 双域全链路审计与数据驱动自进化 · [17-agent-embodiment-and-continuity-spec.md](docs/design_doc/17-agent-embodiment-and-continuity-spec.md) 本体身份证、跨脑接力与 `L0~L3` 包络 · [18-wait-events-and-awr-perf-diagnostics-spec.md](docs/design_doc/18-wait-events-and-awr-perf-diagnostics-spec.md) 18 等待事件与内生性能体检 |
| **实证评测、微内核、可观测与事务记忆** | [10-benchmark-spec.md](docs/design_doc/10-benchmark-spec.md) 实证基准 v4.1 与效能账本 · [12-competitor-benchmark-spec.md](docs/design_doc/12-competitor-benchmark-spec.md) 四赛道竞品同机对标 · [20-plugin-microkernel-architecture-spec.md](docs/design_doc/20-plugin-microkernel-architecture-spec.md) 纯微内核 `kernel/` 与 `contrib/` 插件体系 · [21-observability-and-telemetry-spec.md](docs/design_doc/21-observability-and-telemetry-spec.md) 全栈可观测闭环（`/metrics` + W3C Trace + `OBS-01~05`） · [22-pg-tx-memory-spi-a-to-b-spec.md](docs/design_doc/22-pg-tx-memory-spi-a-to-b-spec.md) PostgreSQL SPI 事务级海马体（方案 A → 方案 B） · [23-superset-search-and-db-fuzzy-spec.md](docs/design_doc/23-superset-search-and-db-fuzzy-spec.md) 超集检索 × DB 模糊索引 × 真基线 A/B · [24-brain-body-bus-and-connectors-spec.md](docs/design_doc/24-brain-body-bus-and-connectors-spec.md) 脑体神经总线与多面连接器 RFC（MCP Gateway × Shell Shim × 声明式能力矩阵） |

---

## 项目结构

- `src/` : 旗舰版 Rust 核心源码（27 个顶层模块，全量 `<1000L` 模块化）
- `kernel/` : 纯机制微内核底座（3 crates：`body-sdk` / `body-protocol` / `body-kernel`，0 业务词污染）
- `contrib/` : 独立周边扩展插件目录（11 个标准五件套模块，含 `obs_telemetry` 可观测导出、`mem_pg_tx` PG 事务海马体与 `graph_relate` 嵌入式 openCypher 图谱）
- `distributions/` : 零 C++/DuckDB 精简发行版组装入口（`kernel-minimal` / `aiops-probe` / `dba-sentinel`）
- `tests/` : 29 个 Rust 集成 + 3 个 Python 工具自动化测试套件（含契约、MCP Gateway、Shell Shim、PG 18 百万事件/并发与睡眠整理压测、老库迁移回归、43 工具 MCP 与 Web 全栈 E2E，1051 项 Rust 测试）
- `scripts/` : 工程门禁与自动化工具集（`evolution_manifest.py`、`citizen_sync.py` 16 类一等公民增量路由与交叉审计、`code_hygiene.py`、`arch_boundary_check.py`、Playwright `verify_webui_e2e.py` / `verify_presentations.py`、4 套演说生成器与向量回填）
- `skills/` : 项目内置 AI Agent 技能包（`agent-body-developer` / `agent-body-doc-writer` / `agent-body-guide` / `agent-body-citizen-align` / `agent-body-retrospective` / `agent-body-evolution-radar`）
- `presentation/` : 单文件零依赖浅色工程蓝图 HTML 演讲体系（`index.html` + 路演版 + 深度技术版 + `01~06` 六讲专题）
- `docs/` : 统一文档中心（详见 [docs/README.md](docs/README.md)）
  - `docs/arch/` : 面向架构师、开发者、用户的三视角全景指南
  - `docs/design_doc/` : 24 份闭环架构设计与技术规格说明书
  - `docs/idea_doc/` : 比较优势起源与脑体分离哲学沉淀
  - `docs/manual/` : 10 卷官方使用手册（`01~10` + `README.md` 索引）
  - `docs/markdown/` : 对外技术长文与矢量 SVG 图表（`docs/markdown/svg/`）
  - `docs/releases/` : 版本发版说明（`v0.1.0` ~ `v1.4.0`）
  - `docs/retrospective/` : 每次项目复盘的结论、证据、GAP、决策与 Roadmap 档案
  - `docs/src_doc/` : 开发指南、边界治理、活跃演进路线图、进度总表与历史归档 (`archive/`)
- `paper/` : 面向国际顶会（OSDI / SIGMOD / SIGIR / ICSE / USENIX Security）的 `1+4` 系统论文矩阵与确定性矢量图表库（详见 [paper/README.md](paper/README.md)）
- 根目录核心文件：
  - `README.md` : 项目总览、脑体分离全景架构、实跑验证输出、四大发行版选型、快速上手、项目结构与 28 条顶层设计规约
  - `INSTALL.md` : 生产安装部署手册（多发行版系统依赖矩阵、Docker 容器化、Systemd 常驻托管与故障排查）
  - `EVOLUTION_GUIDE.md` : 零重扫项目演进活地图（机器校验架构锚点、双引擎自进化架构、10 大演进场景 O(1) 变更触点矩阵与 27 模块坐标表）
  - `ISSUE.md` : 未来演进路线与待探讨议题（Roadmap & Open Issues）总账，记录历史落盘状态与后续探索方向
  - `user_feedback.md` : 主理人与 Agent 现网使用体验、痛点与自进化探针上报总账（与 `body_feedback` 双向同步）
  - `Cargo.toml` : Rust Workspace 元数据、生产依赖清单与 Release 编译优化配置
  - `Cargo.lock` : Rust 依赖树精确版本锁定文件，保障跨环境确定性可复现构建
  - `build.rs` : Rust 编译期构建脚本，负责注入 Git Commit Hash、构建时间与目标平台信息至 `--version`
  - `Makefile` : 一键构建、7 项质量门禁（`quality-gate` 含 `citizen-audit`）、`citizen-impact`、1051 项测试（`test`）、WebUI 与演说 Playwright 验真（`verify-webui` / `verify-decks`）、热重启与开源镜像同步入口
  - `Dockerfile` : 多阶段轻量容器镜像构建文件（含旗舰镜像与零 `libstdc++6` 的 `--target probe` 极简探针镜像）
  - `docker-compose.yml` : 本地及生产容器化一键编排配置（数据卷挂载、端口映射、健康检查与环境变量模板）
  - `config.example.toml` : 带完整参数注释的 `~/.agent-body/config.toml` 配置模板（存储后端、三态运行模式、扫描策略、安全鉴权、Web/Mesh 与 Ollama 配置）
  - `.gitignore` : Git 版本控制忽略清单（排除 `target/` 构建产物、本地缓存、临时数据与敏感文件）
  - `.dockerignore` : Docker 构建上下文排除清单（排除 `target/`、`.git/`、`.codegraph/` 等大目录以加速镜像构建）
  - `LICENSE` : 本项目开源许可协议全文（Apache License 2.0）
  - `CONTRIBUTING.md` : 开源贡献指南（架构红线、本地开发环境、PR 提交流程与 `make quality-gate` / `make test` 必过门禁）
  - `SECURITY.md` : 安全漏洞私密披露流程、受支持版本矩阵、非 root 安全模型与签名发版校验说明
  - `CODE_OF_CONDUCT.md` : 开源社区行为准则（基于 Contributor Covenant v2.1）

---

## 核心设计原则与顶层规约（28 条架构不变量）

### 一、产品定位与脑体边界（#1 ~ #3）

1. **脑体分离与本体定位准则**：LLM/客户端是瞬态大脑皮层，本项目是永驻物理宿主机的 Agent 本体；核心消费者始终是 AI Agent，所有接口以极低认知负载、零幻觉提取、语义自解释为第一标准。
2. **递弱代偿防膨胀红线**：专注宿主机具身稳态的原子/分子能力。明确不内置主战 LLM ReAct 规划循环与模型训练/微调循环，不将 GB 级模型权重作为裸 BLOB 存入堆表，不替代编排框架、容器沙箱、密钥托管、通用 OLTP、Raft 共识、Rsync 同步或通用 SIEM，坚守纯微内核 `kernel/` 与周边 `contrib/` 物理隔离。
3. **大脑无关性与跨大脑连续性**：任何符合 MCP / Hook / CLI 协议的大脑均可无缝接入同一本体，通过 `<= 300 tok` 脱敏接力胶囊实现“换脑不失忆”，演进为面向智能体时代的下一代 OS 原生具身底座。

### 二、数据治理与分级感知（#4 ~ #7）

4. **摄入取舍、双流防洪折叠与用户态三道实时屏障**：事实、记忆与变更流严格按重要性过滤；对 `inotify`/`FSEvents` 同路径 60 秒内高频保存做内存防抖折叠，并将底层 I/O 流水（`changes`）与双域治理账本（`audit_events`）物理分离。Write-Through 失效采用跨平台、无 root 依赖的**用户态三道实时屏障**（**非** Linux eBPF/内核拦截）：① 同步有界 `PostToolUse` Write-Through（含 `run_command` 写/改/删/移目标路径提取，保留 `AGENT_BODY_ASYNC_POST_SYNC=1` 回退开关）；② OS 文件系统监听（`inotify`/`FSEvents`/`ReadDirectoryChangesW`）；③ 读时 `stat` 新鲜度校验屏障。
5. **实事求是、零捏造与图谱三层证据**：所有事实源自宿主机真实物理状态；关系边强制标注 `L1_EXPLICIT`（物理硬依赖）、`L2_STRUCTURAL`（结构上卷）或 `L3_SEMANTIC`（语义近邻），严禁语义相似伪装物理硬依赖。
6. **颗粒度分级与白黑名单深度法则**：白名单目录深度递归入库全文与语义；黑名单目录（`node_modules/`、`.cache/`、`.git/`、`.ssh/`）仅记录当前目录实体本身，严禁下钻或入库子文件；受限目录仅索引入口与 README。
7. **动态进程底噪过滤**：仅纳管 Agent 任务、脚本、构建 Worker 与测试服务，内核线程及基础系统进程由白名单与启发式规则过滤，并全链路脱敏命令行参数。

### 三、自治权限、性能与依赖贯通（#8 ~ #10）

8. **四级自治包络（`L0~L3`）与自治留痕红线**：严格划分 `L0_OBSERVE`（只读）、`L1_AUTONOMIC`（可逆稳态反射）、`L2_SUPERVISED`（宿主写操作默认 `dry-run` 或强鉴权）与 `L3_FORBIDDEN`（绝对痛觉禁区）；本体在 Agent 之外执行的任何清理、修复、对账与规则演化必须 100% 记入脱敏审计账本（含 `before_after_delta`）。
9. **亚毫秒极速与堆内存自收敛**：核心只读与决策 API 保持微秒/毫秒级（放置 `~30 μs`、3 跳图 `~120 μs`、FTS5 `~250 μs`、冷简报 `< 15 ms`）；CLI/MCP `< 15 MB`，全功能守护 `< 90 MB`、空闲 CPU `< 0.5%`，大批量巡检后触发 SQLite `PRAGMA shrink_memory`、WAL `TRUNCATE` 与 `malloc_trim(0)` 控容。
10. **运行依赖四层贯通**：任何运行假设与外部依赖必须同步贯通 **代码 × 配置 × 文档 × SKILL** 四层，并由 `agent-body preflight` 启动预检兜底，缺失可选组件时优雅降级。

### 四、工业级工程、测试与同步门禁（#11 ~ #17）

11. **全量 16 类一等公民平权、O(1) 战略传导与发版对账**：源码注释/Rustdoc、四层测试、CLI `--help`、MCP/Web、配置与部署模板、Schema/迁移、Benchmark/PR 账本、门禁与 CI、演进地图/CodeGraph、设计规格与边界、ISSUE/反馈/路线图、开发/安装/架构指南、10 卷手册、`README.md`、发版说明、内置 `SKILL` 及演说 HTML/长文/SVG **全部视为一等公民**。变更须经 `make citizen-impact` 分级传导，提交前通过 `make citizen-audit` 与发版校验（二进制 `git_hash == HEAD` 且 `DQ5 >= 98%`）。
12. **零 Panic 铁律**：生产代码路径严禁出现 `.unwrap()` 与 `.expect()`，统一以 `anyhow::Result` / `thiserror` 向上冒泡并受 `make lint-panic` 强制门禁守护。
13. **测试驱动、无损自愈与七重确定性门禁**：新增特性或表结构变更必须同步补齐测试与无损迁移回归（`tests/schema_migration_regression.rs`、`tests/storage_spi_contract.rs`、`tests/canonical_projection_integration.rs`、`tests/pg_tx_memory_integration.rs`、`tests/sleep_compaction_integration.rs`、`tests/fast_weight_m3_integration.rs`、`tests/mcp_gateway_integration.rs`、`tests/shell_shim_integration.rs`、`tests/mcp_all_tools_e2e.rs`、`tests/web_full_e2e.rs`）；任何提交前须通过 `make quality-gate`（`evolution-check` + `citizen-audit` + `arch-check` + `lint-panic` + `lint-hygiene` + `lint-strict` + `verify-tooling`）与 `RUST_TEST_THREADS=1 make test`（1051 项），前端/演说改动须追加通过 `make verify-webui` 与 `make verify-decks`。
14. **断点续传与零碎片追踪**：大型演进在活跃 `docs/src_doc/roadmap-phase*.md` 维护原子检查点，收口同步更新 [docs/src_doc/progress.md](docs/src_doc/progress.md) 与 [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md) 的 `Tier-0` 指针，确保任意中断可瞬间续传。
15. **宏微联邦与不重复造轮子**：Agent 本体负责宏观拓扑与文件依赖上卷，微观 AST/符号调用通过 `CodeGraphBridge` 桥接 CodeGraph；长期记忆通过开放 SPI 兼容内置 SQLite、Phase 76~78 已全量落地的 PostgreSQL 事务海马体方案 A→B 闭环（`contrib/mem_pg_tx/` + `kernel/body-sdk/src/fast_weight.rs`，详见 [22-pg-tx-memory-spi-a-to-b-spec.md](docs/design_doc/22-pg-tx-memory-spi-a-to-b-spec.md)）及 Mem0 / Letta / PowerContext，一切快权重前向计算与后台神经合并留在旁路模型运行时。
16. **黑白屏动作级 1:1:1 双向同步**：43 个原生 MCP 工具、34 组 CLI 命令、Web REST API 与 10 大工作台按子动作粒度严格对齐（新能力优先以 `action` 子模式内聚防 Context 膨胀），由 `/api/v1/parity/matrix` 与自动化契约测试守卫 100% 一致。
17. **真引擎路演与 Decks-as-Code 代码化演说**：Web 端 7 幕路演与黑屏 `body_demo_scenario` 同源且运行在 `demo:*` 沙盒；所有演说 HTML 均由确定性 Python 引擎（`scripts/deck_engine.py` + `scripts/deck_visuals.py` + `scripts/build_*.py`）动态读取架构快照生成，严禁手工打补丁，并经 `make verify-decks` Playwright 无头验真。

### 五、实证基准、安全防御与演进地图（#18 ~ #20）

18. **帕累托双门禁与双账本实证（Bench `v4.1`）**：所有效能宣称必须通过可复现 A/B 负载（`W1~W22` + `M1~M6` + `DQ1~DQ12` + `COMP-C1~C4`）与生产效能存证账本（`effectiveness_ledger` `PR-01~16`）双轨验证，强制满足 `Q_body >= Q_baseline` 且关键事实 100% 命中，严禁丢事实换压缩率。
19. **五层纵深安全、全链路脱敏与抗投毒**：采集、记忆、审计、Mesh 对话与模型输入全链路经 `SecretRedactor` 脱敏与 `PromptInjectionScanner` 清洗；Hook 命令强制 POSIX 转义、DuckDB 导出白名单沙盒化；Web/Mesh 默认回环且全写端点受 `auth_token` 保护；本地目录/库保持 `0700`/`0600` 最小权限（详见 [11-security-spec.md](docs/design_doc/11-security-spec.md)）。
20. **零重扫演进地图、根目录自文档化与竞品对标**：新会话仅读 `EVOLUTION_GUIDE.md` + 最新路线图并用 `make evolution-check` + `.codegraph/` 定位改点；根目录核心文件变动必须在本文「项目结构」逐项登记；横向竞品严格区分实跑 `LIVE_BENCHMARKED` 与源码核实 `ARCH_VERIFIED`。

### 六、新鲜度、图谱联邦、并发审计与代码卫生（#21 ~ #28）

21. **全生命周期保鲜、写穿失效与事务式 Schema 自愈**：文件内容变化即写穿置 `embedding_status="stale"` 清旧向量并刷新依赖边；物理删除后 FTS 强制 `status='active'` 零僵尸召回并级联清理图谱与重复 `auto_sync` 记忆；启动时自动运行 `schema_reconcile.rs` 无损兼容历史老库列改名与 FTS5 脱同步重建（详见 [13-freshness-and-self-evolution-spec.md](docs/design_doc/13-freshness-and-self-evolution-spec.md)）。
22. **五点探针与审计驱动闭环自进化**：在 `SessionStart`/`PreToolUse`/`InFlight`/`PostToolUse`/`Periodic` 部署 `P1~P5` 对比探针，叠加 `audit_events` 滑动窗口经验统计与 `ShadowAbEngine` `H1~H5` 自愈，任何优化均以 Before/After/Delta 数字佐证并自动去重同步至 [user_feedback.md](user_feedback.md)。
23. **多维证据分层与加权衰减爆炸半径**：`L1_EXPLICIT`（`0.85~1.00`）、`L2_STRUCTURAL`（`0.55~0.84`）、`L3_SEMANTIC`（`0.35~0.65`，每节点 `Top-K <= 3` 稀疏剪枝）；爆炸半径按 `S = prod(w_e * 0.8^(hop-1))` 衰减推演。
24. **零信任 Mesh 线协议与沙盒收件箱**：跨机协同强制采用 `MeshEnvelope v1.0`（`HMAC-SHA256` + `+-300s` 时间窗 + `NonceCache` 防重放 + 最小 Scope）；文件传输限额 `<= 10MB` 校验 SHA-256 并隔离落盘 `~/.agent-body/mesh_inbox/`（`0600`）待显式审批（详见 [14-graph-intelligence-and-mesh-protocol-spec.md](docs/design_doc/14-graph-intelligence-and-mesh-protocol-spec.md)）。
25. **AOPCC 乐观-悲观自适应并发与秒级碰壁自愈**：只读/客户端直连/已授权工具消费开工乐观租约（`P_valid >= 0.90`）零前置查询直行，省去整轮 LLM 对话税；高危写/端口 bind/共享锁坚守 `PESSIMISTIC_LOCK`；乐观碰壁由 `body_hook_post(success=false)` 诊断内核 `< 2ms` 反查宿主机注入替代处方（含同步审计落库 MCP 端到端约 `3–9ms`）（详见 [15-adaptive-optimistic-pessimistic-concurrency-spec.md](docs/design_doc/15-adaptive-optimistic-pessimistic-concurrency-spec.md)）。
26. **双域全链路行为审计与因果存证**：全量覆盖 `IN_AGENT`（Brief/Hook/MCP/CLI/Web/Mesh）与 `OUT_OF_AGENT`（Daemon/Watcher/GC/LinkRepair/Reconciler/Learner），每条 `audit_events` 携带 `trace_id`、`before_after_delta`（`<= 4KB` 脱敏）与 `evidence_sha256`，`< 80 μs` 非阻塞落盘并支持 DuckDB OLAP 与安全导出（详见 [16-dual-domain-audit-and-self-evolution-spec.md](docs/design_doc/16-dual-domain-audit-and-self-evolution-spec.md)）。
27. **五维稳态自治、内生性能体检与全栈可观测**：聚合五维生命体征（`0~100`）；内置 `< 100 ns` 无锁 18 等待事件直方图、`/proc/self` 探针、性能快照黄金基线差分与瓶颈自诊 `L1` 自调优；全栈暴露 Prometheus `/metrics`、W3C `traceparent`、`AGENT_BODY_LOG_FORMAT=json` 与 `contrib/obs_telemetry` `OBS-01~05` 自诊断（详见 [18-wait-events-and-awr-perf-diagnostics-spec.md](docs/design_doc/18-wait-events-and-awr-perf-diagnostics-spec.md) 与 [21-observability-and-telemetry-spec.md](docs/design_doc/21-observability-and-telemetry-spec.md)）。
28. **位置无关交付、`<1000L` 模块化与错误可观测性**：生产路径 `0` 处 `env!("CARGO_MANIFEST_DIR")` 及宿主机硬编码，单二进制搬移任意目录 100% 通过全量基准；所有生产 `.rs` 文件严格 `< 1,000` 行；核心自治、微内核与周边路径静默 `let _ =` 严格受控（全仓预算 `<= 15`，当前实测 `3/15`）。

---

## 开源协议

本项目采用 [Apache-2.0](LICENSE) 开源许可证。
