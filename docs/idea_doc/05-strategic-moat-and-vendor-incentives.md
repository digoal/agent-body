# 战略推演：三象限护城河与厂商商业激励冲突

> **定位**：总设计师视角的终局推演（第一性原理 × 激励相容 × 物理硬限）  
> **日期**：2026-12-20（Asia/Shanghai）  
> **关联工程实现**：[`src/hooks/sovereign_ledger.rs`](../../src/hooks/sovereign_ledger.rs) · [`src/hooks/token_audit.rs`](../../src/hooks/token_audit.rs) · [`src/hooks/token_audit_clients.rs`](../../src/hooks/token_audit_clients.rs)  
> **前置思想**：[04-agent-body-philosophy.md](04-agent-body-philosophy.md) · [why-agent-needs-agent-body.md](../markdown/why-agent-needs-agent-body.md) · [product-boundaries-and-governance.md](../src_doc/product-boundaries-and-governance.md)

---

## 一、第一性原理提问：未来什么会归零，什么会越来越贵？

做长期基础设施，最怕两件事：
1. **和模型厂商拼“他们顺手就会做掉”的功能** —— 每一次客户端大版本升级都在帮我们归零；
2. **不敢直面“厂商不想做、或单个 Agent 软件物理上做不到”的真硬骨头** —— 错过最大杠杆。

把 `agent-body` 的 **27 个核心模块、61 个 `body_state` 原生 action 与 9 大活体治理能力** 放到时间轴上，用**「能力演进 × 商业激励 × 物理边界」**三把刀切开，会得到一张极清晰的三象限战略地图：

```mermaid
flowchart TB
    subgraph QA["象限 A · 厂商未来会自己解决（主动克制 / 做减法）"]
        A1["单客户端文件读缓存 & 自动 Compact"]
        A2["厂商云端专属记忆（强锁定体验）"]
        A3["单仓库静态符号搜索 & 基础工具重试"]
        A4["单客户端静态规则文件（CLAUDE.md / .cursorrules）"]
    end

    subgraph QB["象限 B · 损害厂商商业利益，他们不愿解决（护城河 #1）"]
        B1["真·跨厂商大脑热切换 & 记忆主权（零锁定）"]
        B2["激进省 Token & 跨厂商独立废料审计"]
        B3["本地 0-Token 确定性执行替代 API 轮次"]
        B4["第三方问责与记忆熔断 / Shadow A-B 反水"]
        B5["本地离线隐私防火墙（SecretRedactor + L3_FORBIDDEN）"]
    end

    subgraph QC["象限 C · 单一 Agent 软件物理硬限（护城河 #2）"]
        C1["跨异构 Agent / 跨进程并发控制（锁/WFG/端口/4D防撞）"]
        C2["Agent 之外物理漂移感知 & 宿主机常驻（inotify/FSEvents）"]
        C3["概率 LLM 环外确定性 Fail-Closed 门禁（L0~L3/OOB令牌）"]
        C4["跨仓库 × OS 单元（Systemd/Cron/端口）爆炸半径 & 跨机 Mesh"]
    end

    QB --> VALUE["最大不可替代价值公式<br/>跨大脑零锁定主权 × 独立防浪费账本 × 跨进程物理控制面"]
    QC --> VALUE
```

> **核心判断（带适用边界）**：未来 2~3 年，凡是**提高单客户端单次体验、且不损害 Token 收入与生态锁定**的能力（象限 A），模型/IDE 厂商大概率会原生内化（置信度高）。但凡**会削弱 ARPU、降低迁移成本、或需要跨进程驻留宿主机控制面**的能力（象限 B & C），厂商要么激励不相容“不愿做”，要么架构受限“做不到”。

---

## 二、三象限全景拆解与工程收敛映射

### 象限 A：未来 Agent / 模型厂商自己会解决的（→ **克制、不内卷、随时可减**）

| 能力维度 | 厂商为何一定会做 | `agent-body` 治理态度 | 实证/现状锚点 |
|---|---|---|---|
| 单客户端文件读缓存 & 自动 Compact | 改善自身延迟与长会话完成率，不削弱锁定 | 只做可卸载的外部守卫，不造封闭 IDE 缓存 | Track 1 单轮冷启动 `uncached +1.11%` 警示：冷前缀税不能盲目叠加 |
| 厂商云端专属记忆 | 记忆越多，用户迁移成本越高，越利于续费 | 绝不造封闭云端记忆，只提供可导出/可插拔 `MemoryProvider SPI` | SQLite / PG / Mem0 / Letta / PowerContext 开放门面 |
| 单仓库静态搜索 & 基础重试 | 与代码模型体验直接正相关 | 只通过 `codegraph_explore` 做联邦桥接，不重复造 AST IDE | `src/fact/codegraph.rs` 宏微穿透 |
| 单客户端静态规则文件 | `CLAUDE.md` / `.cursorrules` 是低成本刚需 | 仅保持薄模板生成，把核心重心放在动态图谱与规则演化 | `hooks generate` 薄接入 |

**前提假设**：若未来某开源客户端完全开放本地 Hook 与跨厂商状态协议，象限 A 中对应补丁层可直接下线（减法优先原则）。

### 象限 B：损害模型/Agent 厂商商业利益，他们不愿解决的（→ **护城河 #1 · 主权与独立审计**）

从激励相容（Incentive Compatibility）看，卖 Token 与卖订阅席位的厂商存在结构性利益冲突：

| 冲突点 | 厂商真实激励 | `agent-body` 对应不可替代模块 |
|---|---|---|
| **1. 跨厂商热切换与记忆主权** | 希望把记忆/规则/工作流锁在自家云端，抬高迁移门槛 | `ContinuityCapsule v2` (`body_checkpoints`) + 多大脑同口径审计（Antigravity / Claude Code / Codex） |
| **2. 激进省 Token 与废料审计** | 输入/输出 Token 是直接营收；厂商不会主动暴露“每轮白烧多少常驻描述税、哪些客户端缓存命中率低” | `distill` 实测压缩、`ReadLedger` 防重读、`TokenGuard` 截断、`Outline` 骨架导览、`skill_vault` 冷库与泄漏审计 |
| **3. 本地 0-Token 确定性执行** | 能让大模型多跑一轮推理，就多收一轮费用 | 确定性 CLI/脚本、`placement_suggest`、`port_check`、`links_impact`、`sovereign_ledger` 全走亚毫秒本地 Rust |
| **4. 第三方问责与记忆熔断** | 厂商只做“让你觉得它更聪明”的展示，很少主动给记忆贴“已证伪/已降级/混杂反转”标签 | `memory_demote` / `memory_quarantine` / `memory_override` / `fact_edge_feedback` + `Shadow A/B H1~H5` 分层检验 |
| **5. 本地离线隐私防火墙** | 厂商更倾向引导全量代码与日志上云分析 | `SecretRedactor` 全链路脱敏 + `L3_FORBIDDEN` 痛觉红线 + 默认回环绑定 |

**假设变化时的替代结论**：如果未来计费模式从“按 Token / 席位锁定”彻底转向“开源模型完全免费 + 仅按最终任务成果付费”，厂商会减轻对省 Token 的抵触；但**跨厂商零锁定主权**与**第三方独立问责审计**依然不会由利益相关方自己裁判。

### 象限 C：单一 Agent 软件物理硬限，肯定解决不了的（→ **护城河 #2 · 跨进程物理控制面**）

这不是“愿不愿意”，而是**进程边界与概率计算模型的客观硬限**：

| 物理硬限 | 为什么单个 Agent 软件做不到 | `agent-body` 对应不可替代模块 |
|---|---|---|
| **1. 跨异构 Agent / 跨进程并发控制** | Claude Code 不知道 Codex 与 Antigravity 正在改哪个目录、占哪个端口、启动了哪个临时容器 | `coordination_locks`（`fencing_token`）、WFG 死锁消解、端口防撞、4D 资产碰撞检测（`artifact_check_create`） |
| **2. Agent 之外物理漂移感知与常驻存在** | 会话结束进程即退；宿主机手动改文件、systemd 重启、cron 报错均发生在 Agent 视野之外 | `Daemon` + `inotify/FSEvents` Watcher、写穿失效（`write_through`）、`OUT_OF_AGENT` 审计投影、6D 反熵增巡检 |
| **3. 概率 LLM 环外确定性 Fail-Closed 门禁** | 让同一个概率模型“自律不执行危险命令/不伪造审批”，在数学上不可靠 | `body_hook_pre` 环外 PDP（`L0~L3`）、`shell_guard`、带外一次性 `approval_token`、`SessionEnd` 实证资源回收 |
| **4. 跨仓库 × OS 单元爆炸半径 & 跨机 Mesh** | 单仓库 Agent 看不见下游哪条 systemd unit / cron / 监听端口依赖当前脚本，更无法跨宿主机传递小产物与锁 | 宿主事实图谱（`L1/L2/L3`）× CodeGraph 宏微联邦、`MeshEnvelope v1.0` 跨机联邦 |

---

## 三、最大价值公式与本次落地：`SovereignLedgerEngine`

基于上述推演，Agent 本体的核心价值公式不是“比别人多一个工具”，而是乘积结构（任一项归零，护城河塌缩）：

> **不可替代价值 = 跨大脑零锁定主权 × 独立防浪费账本 × 跨进程物理控制面**

为了把战略判断变成**每天可观测、可验收、零捏造的确定性证据**，本项目落地了 **「跨大脑主权效能与护城河账本（`sovereign_ledger`）」**：

- **零新增负担**：`0` 新建 DB 表、`0` 新建 SPI 方法、`0` 新增顶层 MCP 工具（总数保持 `43`，`core` 档维持 `10` 工具 / `7` `body_state` actions `< 3,600 B`）、`0` 新建顶层 CLI 命令。
- **原生三大脑同口径解析**（[`src/hooks/token_audit_clients.rs`](../../src/hooks/token_audit_clients.rs)）：
  - **Antigravity**：`~/.gemini/antigravity-cli/brain/<conv_id>/.system_generated/logs/transcript[_full].jsonl`
  - **Claude Code**：`~/.claude/projects/<slug>/<session_id>.jsonl`（含 `model`、`cache_creation_input_tokens`、`tool_use`/`tool_result` 块数组）
  - **Codex**：`~/.codex/sessions/**/*.jsonl`（按 `total_token_usage` 累计差分防重复计数，扣减已包含的 `cached_input_tokens` 防双计）
- **三端 1:1:1 同源入口**：
  - **CLI**：`agent-body hooks token-audit --client <antigravity|claude|codex|all> --latest 12 --sovereign [--json]`
  - **MCP**：`body_state(action="sovereign_ledger", client=..., latest=...)`（开放于 `dev`/`ops`/`full`，不膨胀 `core`）
  - **Web REST**：`GET /api/v1/body/sovereign-ledger?client=&latest=` 及 `GET /api/v1/hooks/token-audit?client=&sovereign=1`

### 真机实测样本（2026-12-20，本机 `--latest 12 --sovereign`）

| 大脑 | 采样会话 | 轮次 | 输入 Token | 缓存读取 Token | PrefixCache 命中率 | 工具输出字节 | `distill` 实测省流 | Hook 拦截 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `antigravity` | 4 | 1,339 | 18,891,285 | 105,387,970 | 84.8% | 9,795,760 B | 127,174 B (10 次) | 2 |
| `claude` | 4 | 5 | 93,266 | 65,436 | 41.2% | 0 B | 0 B | 0 |
| `codex` | 4 | 26 | 188,372 | 1,086,208 | 85.2% | 210,657 B | 0 B | 0 |

- **象限 B 实证信号**：`SKILL` 原生常驻 `68` 个，每轮白烧约 `9,022 tok` 描述前缀（冷库停泊 `0` 个）；`ReadLedger` 拦截 `2` 次（按 `48B/行` 估算省 `~8,736 B`）。
- **象限 C 实证信号**：跨大脑接力胶囊 `126` 条；近 `24h` 物理审计共 `1,356` 条（`IN_AGENT` `1,101` / `OUT_OF_AGENT` **`255`** / 阻断失败 `16`）；宿主机事实底座含资产 `823`、事实节点 `5,000`、边 `10,000`。

---

## 四、给未来总设计师的三条迭代纪律

1. **减法优先于加法**：每季度用三象限复核 27 个模块——若某个象限 A 功能已被主流客户端原生覆盖且无跨大脑差异优势，优先下线或默认关闭。
2. **账本必须独立且诚实**：区分**实测字节/计数**（`distill`、拦截次数、物理审计、`SKILL` 扫描）与**估算口径**（`ReadLedger` `48B/行`），严禁为了“好看”掺水或隐去冷前缀税。
3. **重兵投入 B × C 交叉带**：跨异构大脑的接力稳定性、防浪费审计、环外 Fail-Closed 审批、跨进程物理漂移与多机联邦，是模型厂商既不想做也做不到的终局领地。
