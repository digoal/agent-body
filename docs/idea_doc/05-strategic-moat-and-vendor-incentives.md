# 战略推演：三象限护城河、商业激励二分与 27 模块终局裁决

> **定位**：总设计师视角的终局推演（第一性原理 × 商业激励二分 × 物理硬限 × 诚实实测）  
> **日期**：2026-12-20（Asia/Shanghai）  
> **关联工程实现**：[`src/hooks/sovereign_ledger.rs`](../../src/hooks/sovereign_ledger.rs) · [`src/hooks/token_audit.rs`](../../src/hooks/token_audit.rs) · [`src/hooks/token_audit_helpers.rs`](../../src/hooks/token_audit_helpers.rs) · [`src/hooks/token_audit_clients.rs`](../../src/hooks/token_audit_clients.rs) · [`src/web/assets/js/03_locks_eco_gov.js`](../../src/web/assets/js/03_locks_eco_gov.js)  
> **前置思想**：[04-agent-body-philosophy.md](04-agent-body-philosophy.md) · [why-agent-needs-agent-body.md](../markdown/why-agent-needs-agent-body.md) · [product-boundaries-and-governance.md](../src_doc/product-boundaries-and-governance.md)

---

## 一、第一性原理提问：未来什么会归零，什么会越来越贵？

做长期基础设施，最怕两件事：
1. **和模型/IDE 厂商拼“他们顺手就会做掉”的功能** —— 每一次客户端大版本升级都在帮我们归零；
2. **用粗糙口号误判商业激励** —— 把“订阅制厂商其实急着自己做的单端省 Token”错当成永久护城河，从而在真正硬骨头上投入不足。

把 `agent-body` 的 **27 个顶层模块、61 个 `body_state` 原生 action 与 9 大活体治理能力** 放到时间轴上，用**「能力演进 × 商业激励二分 × 物理边界」**三把刀切开：

```mermaid
flowchart TB
    subgraph QA["象限 A · 厂商终将内化（过渡杠杆 / 借势不内卷）"]
        A1["单端自动 Compact / 输出折叠 / 防重读<br/>（固定订阅 COGS 压迫 18~24 月 >80% 内化）"]
        A2["冷/热工具与 SKILL 惰性加载<br/>（主流 IDE 逐步内置延迟描述注入）"]
        A3["厂商云端专属记忆（强锁定体验）"]
        A4["单仓库静态搜索 & 静态规则文件"]
    end

    subgraph QB["象限 B · 商业激励冲突（永久护城河 #1 · 主权与独立裁判）"]
        B1["真·跨厂商热切换 & 本地记忆/规则零锁定主权"]
        B2["跨大脑加权成本对比与路由主权（1.0x/1.25x/0.1x）"]
        B3["API 按量计费场景的独立防浪费审计"]
        B4["第三方记忆问责 / 熔断 / Shadow A-B 证伪"]
        B5["本地离线零上传隐私防火墙（SecretRedactor）"]
    end

    subgraph QC["象限 C · 单一 Agent 物理硬限（永久护城河 #2 · 跨进程物理控制面）"]
        C1["概率 LLM 非分离性 → 环外确定性能力代理<br/>（诚实区分 os_pretool_hook vs soft_rules_only）"]
        C2["跨异构 Agent / 跨进程并发锁与 4D 碰撞仲裁"]
        C3["超 Git 宿主机因果时间线 & 物理资源回收<br/>（IN_AGENT vs OUT_OF_AGENT / 端口 / 进程 / DB / 容器）"]
        C4["跨仓库 × OS 单元爆炸半径 & 跨机 Mesh 联邦"]
    end

    QB --> VALUE["最大不可替代价值公式<br/>跨大脑零锁定主权 × 独立防浪费账本 × 跨进程物理控制面"]
    QC --> VALUE
```

> **核心修正判断（含概率与边界）**：未来 18~24 个月，不仅单端静态搜索与规则会商品化，**在固定订阅席位（Claude Max / ChatGPT Pro / Cursor Pro）的 COGS 成本压力下，单客户端省 Token 能力（自动 Compact、输出截断折叠、惰性技能描述加载）有 `>80%` 概率被厂商原生内化**。它们在今天仍是极有价值的“过渡杠杆”，但**绝不是永久护城河**。真正的永久护城河集中在 **B（削弱锁定、跨厂商比价路由、第三方独立裁判、离线脱敏）× C（概率非分离的环外门禁、跨进程仲裁、超 Git 宿主机因果控制面）**。

---

## 二、商业激励二分与物理边界深拆

### 1. 象限 A vs 象限 B 的关键修正：API 按量计费 ≠ 固定订阅席位

过去的粗放表述常说“厂商卖 Token，所以绝不省 Token”。这只说对了一半：

| 商业模式 | 厂商面对单客户端省 Token 的真实激励 | 推演结论与时间窗 | `agent-body` 应对策略 |
|---|---|---|---|
| **纯 API 按量计费**（pay-per-token） | 输入/输出 Token 直接等于营收；只要客户不因爆账单流失，厂商缺乏主动暴露“缓存写惩罚 / 废料字节 / 常驻描述税”的动力 | **持续冲突**（尤其跨厂商比价与废料审计） | 保留 `SovereignLedger` 独立横向账本，显式剥离 `cache_creation_tokens` 并按 `1.0x / 1.25x / 0.1x` 输出 `EFF_UNITS` |
| **固定订阅席位**（Claude Max / ChatGPT Pro / Cursor Pro） | 用户付固定月费，多烧一轮 Token 全是厂商 **COGS 成本**；厂商**极度渴望**减少冗余上下文、自动压缩历史、延迟加载冷工具 | **18~24 个月 `>80%` 概率原生内化** | 把 `distill` / `ReadLedger` / `TokenGuard` / `skill_vault` 定位为**可卸载的过渡杠杆**，不造封闭 IDE 缓存，随时随客户端升级优雅做减法 |

**前提假设发生变化时的替代结论**：
- 若未来主流生态全面转向“开源模型本地免费 + 仅按最终任务成果计费”，象限 B 中“API 省 Token”冲突会显著弱化；
- 但 **跨厂商热切换零锁定主权**、**第三方独立问责审计（记忆熔断 / 混杂反转 / 不自己当裁判）**、**离线零上传隐私脱敏** 三条永久支柱依然坚如磐石。

### 2. 象限 B 永久护城河清单（→ **护城河 #1 · 主权与独立裁判**）

1. **跨厂商热切换与本地资产零锁定主权**：`ContinuityCapsule v2` (`body_checkpoints`) + 多大脑同口径日志解析（Antigravity / Claude Code / Codex）+ 可导出 SQLite / PG / DuckDB 开放存储。
2. **跨大脑加权成本对比与路由主权**：独立核算 `IN_TOK (1.0x)` / `CACHE_WR (1.25x)` / `CACHE_RD (0.1x)` 得到归一化 `EFF_UNITS`（非账单美元，仅作跨客户端相对效率基准），辅助按任务特征路由到缓存效率更优的大脑。
3. **第三方独立问责、记忆熔断与证伪**：利益相关方不会主动给自家记忆贴“已证伪/已隔离/Simpson 混杂反转”标签；`memory_demote` / `memory_quarantine` / `memory_override` / `fact_edge_feedback` + `Shadow A/B H1~H5` 提供环外裁判。
4. **本地离线零上传隐私防火墙**：`SecretRedactor` 全链路脱敏 + `L3_FORBIDDEN` 痛觉红线 + 默认回环绑定 + 非授权 HTTP 禁用任意 `path` 读取。

### 3. 象限 C 物理硬限深拆（→ **护城河 #2 · 跨进程物理控制面**）

这不只是“厂商愿不愿意”，而是**计算模型与操作系统的客观硬限**：

1. **概率 LLM 天然的指令/数据非分离性 → 环外确定性能力代理（Capability Broker）**：
   - 在 Transformer 的统一上下文空间里，“系统指令”与“不可信文件/网页/工具输出”共享同一概率注意力流；让概率模型“靠 Prompt 自律不越权、不执行危险命令、不伪造审批”，在数学上无法实现 Fail-Closed。
   - **必须存在进程外、确定性、非 LLM 的能力代理**（`body_hook_pre` / `policy_guard` / `shell_guard` / 带外一次性 `approval_token`）。
   - **诚实分级（拒绝虚报控制力）**：`SovereignLedger` 明确区分 `enforcement_tier`：
     - `os_pretool_hook`（`antigravity` / `claude`）：具备 OS 级 `PreToolUse` 硬拦截能力；
     - `soft_rules_only`（`codex`）：当前缺乏原生 OS 级 `PreToolUse` 阻断钩子，仅属软规则引导，绝不混称“已硬拦”。
2. **超 Git 的宿主机因果时间线与物理资源回收**：
   - Git 只能看到受版本控制的源码 diff，完全看不见**运行时物理世界**：监听端口、后台进程、Systemd/LaunchAgent/Cron、SQLite/DuckDB/PG 数据库状态、临时容器、手动修改配置。
   - `Daemon` + `inotify/FSEvents` Watcher + 同步写穿屏障 + `OUT_OF_AGENT` 审计投影 + `SessionResources`（`reusable_env` 先沉淀 `~/new/note/` 再停服）构成了单一仓库/单会话 Agent 永远无法独自感知和回收的物理因果时间线。
3. **跨异构 Agent / 跨进程并发控制与 4D 防撞**：
   - `coordination_locks`（`fencing_token`）、WFG 死锁消解、端口防撞、4D 资产碰撞检测（`artifact_check_create`）。
4. **跨仓库 × OS 单元爆炸半径 & 跨机 Mesh 联邦**：
   - 宿主事实图谱（`L1/L2/L3`）× CodeGraph 宏微联邦、`MeshEnvelope v1.0` HMAC 签名跨机传递。

---

## 三、27 模块 × 三象限架构判决矩阵

对照 [`src/lib.rs`](../../src/lib.rs) 全部 **27 个顶层模块**，明确每一块的象限归属与资源倾斜策略（`重投深挖` / `薄适配克制` / `冻结观察` / `减法候选`）：

| # | 模块 (`src/*`) | 主要职责 | 主归属象限 | 架构判决 | 理由与约束 |
|---:|---|---|---|---|---|
| 1 | `config` | 配置加载、三态模式、MCP 档位策略 | B × C | **薄适配克制** | 保持零魔法、显式回环安全与环境变量覆盖 |
| 2 | `storage` | 三后端 SPI（SQLite/DuckDB/PG）、精确 `COUNT(*)`、无损迁移 | B × C | **重投深挖** | 本地零锁定数据主权的根基，严控 `0` 随意加表 |
| 3 | `placement` | 8 大放置规则推导与自演化 | A × B | **薄适配克制** | 静态规则部分易被厂商内化；重点保留跨客户端一致规约 |
| 4 | `scanner` | 白黑名单资产扫描、多模态/Know-How 切片、读时 `stat` 屏障 | C (辅 A) | **重投深挖** | 宿主机真实索引与跨格式解析属长周期物理底座 |
| 5 | `env` | CPU/内存/磁盘/进程实时宿主机采集 | C | **薄适配克制** | 稳定底座，按需补充跨平台探测即可 |
| 6 | `memory` | RRF 混合记忆、矛盾覆盖、降级熔断、隔离免疫 | B | **重投深挖** | 零锁定记忆主权与第三方独立问责的核心承载 |
| 7 | `api` | MCP Server（43 工具 / 4 档 Schema）、CLI/Hooks 分发 | B × C | **薄适配克制** | 死守 `core` 10 工具 `< 3,600 B`，零顶层工具膨胀 |
| 8 | `watcher` | OS 文件系统监听（inotify/FSEvents）与 60s 折叠防洪 | C | **重投深挖** | `OUT_OF_AGENT` 物理漂移感知的核心感官 |
| 9 | `daemon` | 常驻守护进程、30m 巡检、自动结清与反熵增 | C | **重投深挖** | 区分“常驻身体”与“瞬态会话大脑”的决定性存在 |
| 10 | `links` | 跨仓库/脚本依赖断链扫描与修复预览 | C | **冻结观察** | 已有稳定 3 跳影响分析，避免演化成重型 IDE 图工具 |
| 11 | `changes` | 物理变更流与 DuckDB 热力图/趋势投影 | C | **重投深挖** | 超 Git 宿主机因果时间线的基础设施 |
| 12 | `session` | 会话心跳、超时归档与 `session_resources` 物理回收 | C | **重投深挖** | 实证环境记账与 `reusable_env` 停服笔记的核心 |
| 13 | `tui` | 终端交互看板 | A | **减法候选** | 与 WebUI 2.0 高度重叠；保持可用不新投功能 |
| 14 | `fact` | 宿主机事实属性图（节点/边/手工事实/CodeGraph 联邦） | C (辅 A) | **重投深挖** | 跨仓库×OS 单元爆炸半径不可替代；AST 检索仅做联邦桥接 |
| 15 | `brief` | 自适应开工简报与 AOPCC 乐观直通租约 | A × B | **薄适配克制** | 严防盲目叠加冷前缀税，持续用 Shadow A/B 验证净收益 |
| 16 | `coordination` | 跨进程锁（`fencing_token`）、WFG 死锁消解、SubAgent 协同 | C | **重投深挖** | 多异构大脑并行写同一宿主机的硬性仲裁器 |
| 17 | `preflight` | 宿主依赖预检与端口/服务健康探测 | C | **薄适配克制** | 保持确定性 0-Token 探测，不臃肿化 |
| 18 | `web` | 内嵌离线 Web UI 2.0 与 REST API（含 SovereignLedger 面板） | B × C | **薄适配克制** | 维持与 CLI/MCP 1:1:1 同源，优先做真数据透视而非装饰 |
| 19 | `hooks` | Pre/Post 环外门禁、`TokenGuard`、`distill`、`SovereignLedger` | B × C (含过渡 A) | **重投深挖** | 环外能力代理与独立防浪费账本主阵地；单端省 Token 组件标明可卸载 |
| 20 | `ecosystem` | SKILL 冷库、4D 碰撞防重、Context 防爆路由 | A × B | **薄适配克制** | `skill_vault` 属过渡杠杆（待客户端内置延迟加载）；4D 防撞长期保留 |
| 21 | `platform` | Linux/macOS/Windows 原生 `PlatformProbe` | C | **薄适配克制** | 仅维护真实宿主机所需跨平台原语 |
| 22 | `mesh` | 轻量 HMAC 跨机联邦（`MeshEnvelope v1.0`） | C | **冻结观察** | 不造 Raft/Gossip，维持轻量按需联邦边界 |
| 23 | `demo` | 7 幕真引擎路演剧场与 ROI 实时核算 | B (传播) | **冻结观察** | 服务于开源传播与自证，不再堆叠新剧目 |
| 24 | `benchmark` | `W1~W22` / `M1~M6` / `DQ1~DQ12` / `COMP-C1~C4` 实证体系 | B | **重投深挖** | 独立第三方问责与防回归的确定性标尺 |
| 25 | `feedback` | `user_feedback.md` 飞轮、6D 反熵增巡检与自纠错 | B × C | **重投深挖** | 让宿主机元数据随时间越用越干净 |
| 26 | `audit` | 双域行为审计（`IN_AGENT` vs `OUT_OF_AGENT`）与 DuckDB OLAP | B × C | **重投深挖** | 不可伪造的因果证据与环外审计底账 |
| 27 | `body` | 本体中枢（6 器官、5 维稳态、`L0~L3`、接力胶囊、WaitEvents） | B × C | **重投深挖** | 零锁定接力与自治边界的总控枢纽 |

> **统计汇总**：`重投深挖` 13 个、`薄适配克制` 10 个、`冻结观察` 3 个、`减法候选` 1 个（`tui`）。战略纪律很清晰——资源集中在 **B × C 交叉带**，对 **A 类过渡组件**保持随时可卸载的清醒。

---

## 四、诚实工程落地：`SovereignLedgerEngine`（0 新表 / 0 新 SPI / 0 新工具）

针对此前版本暴露的 4 个诚实性与工程缺口，本轮已全部闭环：

1. **剥离 `cache_creation_tokens` 与归一化 `EFF_UNITS`**：Claude Code 的 `cache_creation_input_tokens` 不再混入 `total_input_tokens`，独立核算 `cache_write_pct` 与 `effective_input_cost_units = 1.0 × IN_TOK + 1.25 × CACHE_WR + 0.1 × CACHE_RD`（明确标注非账单美元）。
2. **诚实区分控制面实装状态与能力档位**：新增 `enforcement_tier`（`os_pretool_hook` vs `soft_rules_only`）与 `control_plane_status`（`active_enforced` vs `read_only_log`），拒绝把仅读到日志的客户端包装成“已受控”。
3. **精确 `SELECT COUNT(*)` 消除截断假象**：直接复用 `VitalsStatsStore::fact_graph_counts()` 与 `asset_vitals_stats()`，彻底告别旧版 `list_all_fact_nodes(5000)` / `list_all_fact_edges(10000)` 截断失真。
4. **严格统计真实跨大脑接力闭环**：接力胶囊拉取上限提升至 `10,000` 并标记 `checkpoints_truncated`；过滤 `superseded` / `expired` / `cancelled` 等非大脑状态哨兵，杜绝把“被新胶囊覆盖的 `superseded` 记录”虚算为跨大脑接力次数。
5. **补齐 WebUI 指挥舱面板（1:1:1 同源）**：
   - **CLI**：`agent-body hooks token-audit --client <antigravity|claude|codex|all> --latest 12 --sovereign [--json]`
   - **MCP**：`body_state(action="sovereign_ledger", client=..., latest=...)`（`dev`/`ops`/`full` 开放，`core` 严格维持 `10` 工具 / `7` actions `< 3,600 B`）
   - **WebUI + REST**：治理 → Hooks 运维独立卡片（`#btn-hooks-sovereign-ledger`，调用 `GET /api/v1/body/sovereign-ledger?client=&latest=`）

### 真机实测样本（2026-12-20，本机 `--latest 12 --sovereign`）

| 大脑 | 采样会话 | 轮次 | `IN_TOK` | `CACHE_WR` | `CACHE_RD` | `HIT%` | `EFF_UNITS` | `DISTILL_SV` | `DENY` | `CTRL` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `antigravity` | 4 | 1,065 | 14,936,874 | 0 | 85,186,316 | 85.1% | 23,455,505.6 | 117,829 B | 2 | `enforced` (`os_pretool_hook`) |
| `claude` | 4 | 5 | 93,266 | 0 | 65,436 | 41.2% | 99,809.6 | 0 B | 0 | `log_only` (`os_pretool_hook`) |
| `codex` | 4 | 26 | 188,372 | 0 | 1,086,208 | 85.2% | 296,992.8 | 0 B | 0 | `log_only` (`soft_rules_only`) |

> **关键真相核查（来自 SQLite 只读核验）**：
> - **象限 B 实证信号**：`SKILL` 原生常驻 `13` 个（每轮约 `~1,776 tok` 描述税），冷库已停泊 `55` 个（省约 `~7,246 tok/轮`）；`distill` 实测省流 `117,829 B`（`8` 次）；`ReadLedger` 拦截 `2` 次（按 `48B/行` 估算 `~8,736 B`）。Claude 最新 4 个会话 JSONL 原始核验 `cache_creation_input_tokens = 0`（非解析遗漏）。
> - **象限 C 实证信号**：
>   - **接力胶囊 `127` 条**（全部来源 `hook:agy:stop`）：其中 `47` 条真实被 `hook:agy:user_prompt` 恢复（同源族 `antigravity`）、`71` 条为 `superseded` 被新胶囊覆盖、`9` 条仍 `active` —— **真实异构跨大脑接力闭环当前为 `0` 次**（本轮修复了误将 `superseded` 计入跨大脑闭环的计数 Bug！）。
>   - **近 `24h` 物理审计 `1,543` 条**：`IN_AGENT` `1,254` / `OUT_OF_AGENT` **`289`** / 阻断失败 `23`。
>   - **宿主机事实底座（精确 `SELECT COUNT(*)`）**：资产 **`823`** | 事实节点 **`54,519`**（旧版截断报 `5,000`，真实规模是其 `10.9x`） | 边 **`138,352`**（旧版截断报 `10,000`，真实规模是其 `13.8x`）。

---

## 五、给未来总设计师的三条迭代纪律

1. **减法优先于加法**：每季度用 27 模块判决矩阵复核一次——象限 A 中一旦被主流客户端原生内化且无跨大脑差异价值的功能，果断下线或默认关闭（优先审视 `tui` 与单端省 Token 补丁）。
2. **账本必须独立、精确且不自欺**：严禁把 `superseded` 当成跨大脑接力、把截断 `5,000/10,000` 当成全量、把 `log_only` 包装成 `enforced`、把 `EFF_UNITS` 当成美元账单；估算口径（如 `ReadLedger 48B/行`）永远显式标注。
3. **重兵压注 B × C 交叉带**：真正的终局领地是**跨异构大脑零锁定热切换（先把真实跨大脑闭环从 `0` 跑到 `>0`！）× 独立第三方问责裁判 × 环外确定性能力代理 × 超 Git 宿主机物理因果控制面**。
