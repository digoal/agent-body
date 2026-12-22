# 24 · 脑体神经总线与多面连接器架构规格（Brain-Body Bus & Connectors RFC · 方案 B / v1.4.0）

> **状态**：`Implemented · v1.4.0`（B1 `941e0a4` / B2 `1a68207` / B3 `b38d99a` 全部合入并验证）
> **基线版本**：`agent-body v1.4.0`（`27` 顶层模块 · `43` 原生 MCP 工具 / `body_state` `66` actions · `34` CLI 命令 · `66` 核心方法 + `13` 窄能力 SPI · `37` 张 SQLite 逻辑表 · `3` 微内核 Crate + `11` `contrib/` 标准五件套 + `3` 精简发行版 · `29` 套 / `1114` 全工作区测试）
> **实证指标**：Gateway `minimal` 10 核心前门工具 `3,589 B`（+ 上游 `defer_loading: true`） · MCP Gateway 回环额外延迟 **P99 `< 2ms`** · Shell Shim 只读快路径 **`p50=1µs / p99=21µs`** (`< 5ms` SLA) · 零新增外部 Cargo 依赖 · 全工作区 `1108 passed / 0 failed / 6 ignored`
> **前置规格**：[05-architecture.md](05-architecture.md) · [06-api-spec.md](06-api-spec.md) · [11-security-spec.md](11-security-spec.md) · [20-plugin-microkernel-architecture-spec.md](20-plugin-microkernel-architecture-spec.md)

---

## 一、第一性原理与现状主要矛盾

### 1.1 强制 / 被动拦截面全谱系

`Hook`、`MCP`、`SOUL.md` 只是大模型“愿意配合”时的应用层入口。从模型产生意图到宿主机物理状态落地，一共存在 **5 层拦截面**，按确定性（强制力）从高到低排列如下：

| 层级 | 触发 / 拦截机制 | 强制力 | 模型感知 | 典型职责与定位 |
| :--- | :--- | :--- | :--- | :--- |
| **L0 · OS 与执行环境层** | PATH Shim / 受控 Shell Wrapper（`git`/`docker`/`psql`/`cargo`/`curl` 薄垫片） | **100% 强制** | 无感知 | 兜底缺少原生 Hook 的 `soft_rules_only` 客户端，守住防撞、审计与输出蒸馏底线 |
| **L0 · OS 内核策略层** | Landlock (Linux) / Seatbelt (macOS) / FUSE 虚拟只读投影 | **100% 强制** | 报错时感知 | 操作系统级硬禁止越权删改与凭据外泄（本期仅保留边界接口，不自研重型容器沙箱） |
| **L1 · 协议代理层** | **MCP Gateway（聚合代理）** | **100% 强制（全工具）** | 透明 | **最高杠杆**：接管第三方 MCP 流量，让中央 PDP、IFC 污点保险库、供应链钉扎与输出蒸馏覆盖 100% 工具调用 |
| **L1 · 模型流量层** | Local LLM API Proxy（`ANTHROPIC_BASE_URL` / `OPENAI_BASE_URL`） | **100% 强制（全流量）** | 完全透明 | 可选高阶能力：请求侧 DLP 脱敏与精确 Token/Cache 计账，响应侧拦截/改写 `tool_use`（受限于部分 IDE 不可代理） |
| **L2 · 客户端与工具链原生面** | Native Hook（`PreToolUse`/`PostToolUse`/`SessionStart`/`Stop`）、**LSP 虚拟诊断**、Git Hooks、MCP `Resources`/`Prompts` 与“错误即导航” | **中~强被动** | 被动触发 | 借力模型 RL 训练对编译诊断/结构化报错的高遵从度，降低对全局提示词的依赖 |
| **L3 · 认知与上下文层** | Path-Scoped Rules（按 glob 触发）、SKILL、仓库路标、`SOUL.md` | **弱（概率性）** | 主动阅读 | 仅承载偏好指引与按需路由，严禁单独承载安全红线 |
| **L4 · 宿主机旁路层** | `inotify`/`FSEvents`、`/proc`、Transcript 旁路监听 | **被动观测** | 无感知 | 零侵扰维持物理真相与事后对账，不能事前阻断 |

### 1.2 当前源码实证的三大主要矛盾

对照 `v1.3.0` 现网源码（零猜测）：

1. **N 客户端 × M 接入面点对点耦合**：[src/hooks/](../../src/hooks/) 已膨胀至 `38` 个文件（~2.2MB）；[src/hooks/bridge_clients.rs](../../src/hooks/bridge_clients.rs)（总计 `1100` 行，含测试）与 [src/hooks/client_gen.rs](../../src/hooks/client_gen.rs)（总计 `1007` 行，含测试）把 `Agy / Claude / Cursor / Codex / Hermes / Git` 硬编码枚举并逐家适配。同时 `ReadLedger`、`ShellGuard`、`Distill`、`SovereignLedger`、`TokenAudit` 等与 Hook 无关的通用反射中间件全部混居在 `src/hooks/` 下。
2. **管得住自己，管不住邻居（旁路盲区）**：当前 [src/api/mcp.rs](../../src/api/mcp.rs) 的 `McpServer` 只是众多平级 MCP 中的一个。大脑调用其他第三方 MCP 工具，或运行在缺乏原生 `PreToolUse` 的 `soft_rules_only` 客户端时，[src/body/pdp_engine.rs](../../src/body/pdp_engine.rs) 中央 PDP 与 IFC 污点保险库存在旁路风险。
3. **模型认知面与机器控制面混同**：对外 `1:1:1` 同源暴露 `43` MCP 工具（含 `body_state` `66` actions）、`34` CLI 与 Web Parity API，对程序治理与人类运维极为清晰，但对瞬态大模型而言，菜单越庞大、决策熵越高；应通过 Gateway 聚合与 `minimal` profile（10 个 `core` 前门 + 上游 `defer_loading`）将“主动调用”进一步下沉为“被动拦截 + 错即导引”。

---

## 二、目标架构：三层解耦 × 四条正交原语（Brain-Body Bus）

类比 **OS Syscall + VFS + Envoy Filter Chain**，在不破坏既有协议兼容的前提下，将脑体协作面收敛为 **三层解耦、四条正交原语**：

```mermaid
flowchart TD
    subgraph Brains["异构大脑层 (Brains / Clients)"]
        B1["Claude Code / AGY / Cursor"]
        B2["Codex / Hermes / Soft-Rules 客户端"]
        B3["自研 Agent SDK / CLI 脚本"]
    end

    subgraph Connectors["① 接入适配层 (src/hooks/connectors/ · 声明式能力矩阵)"]
        C1["NativeHook Connector (已有 5 家无损迁移)"]
        C2["MCP Gateway Connector (新增 · 代理第三方 MCP)"]
        C3["Shell Shim Connector (新增 · opt-in 薄垫片)"]
        C4["Optional: LSP Bridge / LLM Proxy / Soft Rules"]
    end

    subgraph Bus["② 脑体协同协议层 (Brain-Body Bus · ActionEnvelope + 4 原语)"]
        ABI["统一内部契约 (ActionEnvelope / AgentIdentity / ClientCapabilityProfile)"]
        MW["ReflexMiddleware 流水线 (PDP -> IFC -> Trajectory -> Shell -> ReadLedger -> Distill -> WriteThrough -> Audit)"]
        P_SENSE["SENSE (感知 / 召回)"]
        P_GUARD["GUARD (反射 / 裁决)"]
        P_COMMIT["COMMIT (落盘 / 写穿)"]
        P_GOVERN["GOVERN (观测 / 进化)"]
        ABI --> MW
        MW --> P_SENSE
        MW --> P_GUARD
        MW --> P_COMMIT
        MW --> P_GOVERN
    end

    subgraph Base["③ 微内核与存储底座 (已有 · 零破坏复用)"]
        K["kernel/ (3 crates · 纯机制 / 0 业务污染)"]
        S["66 核心方法 + 13 窄能力 SPI / 37 SQLite 表"]
    end

    Brains --> Connectors
    Connectors --> ABI
    P_SENSE --> Base
    P_GUARD --> Base
    P_COMMIT --> Base
    P_GOVERN --> Base
    K --- S
```

### 2.1 精确 Rust Trait 与类型边界（复用现有内核类型）

直接复用现有 [agent_body_sdk::ActionEnvelope](../../kernel/body-sdk/src/types.rs)、[crate::body::AgentIdentity](../../src/body/agent_identity.rs) 与 [crate::body::pdp_engine](../../src/body/pdp_engine.rs)，不另起第二套信封：

```rust
use agent_body_sdk::ActionEnvelope;
use crate::body::AgentIdentity;

/// 声明式客户端物理拦截能力矩阵（取代按客户端名硬编码分支）
#[derive(Debug, Clone, Default)]
pub struct ClientCapabilityProfile {
    pub client_id: String,
    pub native_hook: bool,     // PreToolUse/PostToolUse/SessionStart/Stop
    pub mcp_gateway: bool,     // 是否经由 agent-body mcp --gateway 接入
    pub shell_shim: bool,      // 是否启用 ~/.agent-body/shims/ 薄垫片
    pub git_hook: bool,        // 是否挂载 Git Hooks
    pub lsp_bridge: bool,      // 预留：是否接收 LSP 虚拟诊断
    pub llm_proxy: bool,       // 预留：是否经由本地 LLM API Proxy
    pub soft_rules_only: bool, // 兜底标记：仅具备提示词/SKILL 弱约束
}

impl ClientCapabilityProfile {
    /// 诚实分级：用于 SovereignLedgerEngine 区分真实强制力
    pub fn enforcement_tier(&self) -> EnforcementTier {
        if self.native_hook || self.mcp_gateway || self.llm_proxy {
            EnforcementTier::ActiveEnforced
        } else if self.shell_shim || self.git_hook {
            EnforcementTier::EnforcedViaShim
        } else {
            EnforcementTier::SoftRulesOnly
        }
    }
}

/// 统一总线调用请求（任意 Connector 归一化后的唯一输入）
pub struct BusInvocation {
    pub envelope: ActionEnvelope,
    pub identity: AgentIdentity,
    pub capabilities: ClientCapabilityProfile,
    pub primitive: BusPrimitive,       // Sense | Guard | Commit | Govern
    pub target: String,                // 工具名 / 命令 / 路径 / 上游 MCP 命名空间
    pub payload: serde_json::Value,
}

/// 统一总线裁决结果（回译给各 Connector 原生协议）
pub enum BusVerdict {
    Allow { annotations: Vec<String> },
    Rewrite { updated_payload: serde_json::Value, reason: String },
    Deny { code: String, reason: String, recovery_hint: String }, // 错误即导航
    Annotate { context_patch: String },
}

/// ① 接入适配层契约：只负责协议翻译与能力声明，不含业务裁决逻辑
pub trait BrainConnector: Send + Sync {
    fn capability_profile(&self) -> ClientCapabilityProfile;
    fn decode(&self, raw: &serde_json::Value) -> anyhow::Result<BusInvocation>;
    fn encode(&self, verdict: &BusVerdict) -> anyhow::Result<serde_json::Value>;
}

/// ② 反射中间件契约：与客户端和传输协议彻底解耦
pub trait ReflexMiddleware: Send + Sync {
    fn name(&self) -> &'static str;
    fn phase(&self) -> MiddlewarePhase; // Pre | Post | Observe
    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome;
}
```

### 2.2 四条正交原语（收敛散落入口）

| 原语 | 语义边界 | 映射现有核心能力 |
| :--- | :--- | :--- |
| **`SENSE`** | 物理感知与受控召回 | `body_brief`、宿主现实图谱、`asset_search`、`MemoryRecord v2` 检索与稀疏 PPR、`defer_loading` 路由 |
| **`GUARD`** | 事前反射与硬裁决 | M1 中央 PDP（`PolicyMode::Enforce/LogOnly`）、IFC 污点保险库、`TrajectoryGuard`、`ShellGuard`、`ReadLedger`、`supply_chain.rs` 钉扎 |
| **`COMMIT`** | 状态落盘与写穿同步 | `WriteThrough`、`AutoSync`、协作锁与 `task_claim` 原子 CAS、TTL `state_branch.rs` CoW、跨大脑接力胶囊 |
| **`GOVERN`** | 观测审计与自进化 | 双域规范审计日志、`SovereignLedgerEngine`、`Distill` 输出蒸馏、记忆品质治理（`detail/quality/boost/downweight/govern`） |

### 2.3 中间件执行顺序（确定性管线）

所有入口（NativeHook / MCP Gateway / Shell Shim）进入总线后，按固定偏序走同一条 `ReflexMiddleware` 管线：

1. **Pre 阶段（阻断优先）**：`PdpGuard` → `IfcVault` → `TrajectoryGuard` → `ShellGuard` → `ReadLedger`
2. **Post 阶段（保鲜降噪）**：`IfcOutputScrub` → `Distill` → `WriteThrough`
3. **Observe 阶段（零阻断记账）**：`DualAudit` → `SovereignLedger` → `WaitEvents / Observability`

---

## 三、核心高杠杆 Connector 规格

### 3.1 MCP Gateway Connector（最高杠杆）

- **启动形态**：扩展现有 CLI 为 `agent-body mcp --gateway`（默认仍为标准单 Server 模式，零破坏）。
- **配置段（`config.toml`）**：
  ```toml
  [gateway]
  enabled = false
  profile = "minimal" # "minimal" | "full"
  pin_policy = "fail_closed" # 复用 M3 CapabilityPin

  [[gateway.upstreams]]
  name = "codegraph"
  command = "codegraph"
  args = ["serve", "--mcp"]
  trusted_sha256 = "" # 可选显式钉扎，缺失按 pin_policy 处理
  ```
- **核心机制**：
  1. **命名空间聚合**：上游工具统一暴露为 `<upstream>__<tool>`，避免重名冲突并显式携带来源域给 PDP。
  2. **透明安全与供应链接管**：所有上游 `tools/list` 先过 [supply_chain.rs](../../kernel/body-protocol/src/supply_chain.rs) 投毒静态扫描与 SHA-256 钉扎；所有 `tools/call` 先构造 `BusInvocation` 经过 `GUARD`（PDP + IFC + `TrajectoryGuard`），返回结果经过 `Distill` 与敏感脱敏。
  3. **认知面 `minimal` vs `full` profile**：
     - `full`：维持现有 `43` 工具全量直达，保障机器与人类 1:1:1 Parity；
     - `minimal`：面向大模型仅暴露高频核心前门 + `defer_loading` 按需加载工具元数据，其余低频治理动作通过拦截层被动执行与 `BusVerdict::Deny { recovery_hint }` 的**“错误即导航”**引导调用。

### 3.2 轻量 Shell Shim Connector（消灭 `soft_rules_only` 盲区）

- **显式 opt-in 目录**：`~/.agent-body/shims/`，默认不修改用户全局 `PATH`，仅在用户显式启用后按需前置注入。
- **首批受控命令集合**：`git`、`docker`、`psql`、`cargo`、`curl`（薄 Rust 分发或硬链接自 `agent-body` 单二进制，零额外脚本运行时依赖）。
- **快慢双路径预算**：
  - 命中只读白名单（如 `git status` / `cargo --version`）：**零 DB、`< 5ms`** 直接 `exec` 真实命令；
  - 命中高危写/外联/端口/删改操作：构造 `BusInvocation` 过 `ShellGuard` + `PdpEngine` + 端口/锁检查；拒止时向 `stderr` 输出结构化错误与 `recovery_hint` 并返回非零退出码。
- **无痕生命周期**：配套 `agent-body shim {install,status,uninstall}`，确保随时体检与 100% 无残留回滚。
- **诚实计账联动**：[sovereign_ledger.rs](../../src/hooks/sovereign_ledger.rs) 新增分级枚举区分 `os_pretool_hook`、`enforced_via_shim` 与 `soft_rules_only`，绝不虚报覆盖率。

### 3.3 可选高阶扩展面（预留接口，本期不强推）

- **LSP Diagnostics Bridge**：将跨 Agent 文件锁冲突、上游 Cron 依赖与爆炸半径以标准 `textDocument/publishDiagnostics` 推送给 IDE/编码 Agent，借力模型对编译诊断的条件反射高遵从度。
- **Local LLM API Proxy**：仅作为未来独立 opt-in 高阶 Connector 预留，用于在允许自定义 `BASE_URL` 的客户端实现全流量 DLP 与零误差 Token/Cache 账本；绝不演化为模型聚合路由网关。

---

## 四、`src/hooks/` 渐进瘦身与零破坏兼容策略

1. **三层向后兼容承诺**：对外 `agent-body` CLI（`34` 命令）、MCP（`43` 工具 / `body_state` `66` actions）、Web Parity API 与 `~/.agent-body/` 目录布局保持 **100% 兼容**；`src/hooks/mod.rs` 保留全部现有 `pub use` re-export，外部调用零感知。
2. **内部目录重构目标**：
   - `src/hooks/connectors/`：各客户端协议翻译、`ClientCapabilityProfile` 声明与配置生成/卸载（将现有 `bridge_clients.rs` 与 `client_gen.rs` 按职责拆分，单文件严格 `< 800L`）；
   - `src/hooks/middleware/`：传输无关的 `ReflexMiddleware` 实现（逐步迁入 `pdp_guard`、`ifc_guard`、`read_ledger`、`shell_guard`、`distill`、`write_through`）；
   - `src/hooks/bus/`：`BusInvocation`、`BusVerdict`、能力协商器与固定偏序管线执行器。
3. **工程硬红线**：
   - 优先 **0 新增外部 Cargo 依赖**（若 B2/B3 需新依赖须单独 ADR 评审）；
   - 生产代码 **0 `.unwrap()` / `.expect()`**；
   - 生产 Rust 单文件 **0 `> 1000L`**；
   - `kernel/` 保持纯净，**0 业务词污染**。

---

## 五、`v1.4.0` 三阶段串行路线图与验收标准

按“先抽象解耦、再打最高杠杆、最后兜底盲区”串行推进，每阶段独立过门禁、独立提交：

| 阶段 | 核心交付 | 量化验收标准 |
| :--- | :--- | :--- |
| **B1 · 总线抽象与 `hooks/` 解耦** | ✅ `941e0a4`：落地 `src/hooks/bus/{mod,pipeline,types}.rs`（4 原语 + `ReflexPipeline`）、`ClientCapabilityProfile`、`src/hooks/connectors/{mod,native,native_render}.rs` 与 `src/hooks/middleware/{mod,capability_audit,pdp_guard}.rs`；拆瘦 `bridge_clients.rs` / `client_gen.rs` | 既有测试全绿；新增能力矩阵协商单测；`make quality-gate` 全部 PASS（0 drift、0 `unwrap`/`expect`、`>1000L` = 0） |
| **B2 · MCP Gateway 与认知面收敛** | ✅ `1a68207`：落地 `agent-body mcp --gateway [--gateway-profile <minimal\|full>]`（上游配置于 `config.toml` `[gateway]` / `[[gateway.upstreams]]`）、`src/hooks/connectors/mcp_gateway.rs`、`src/api/mcp_gateway.rs`、`src/hooks/middleware/{ifc_guard,trajectory_distill}.rs`、SHA-256 钉扎 Fail-Closed + PDP/IFC + 蒸馏 + 审计、Gateway `minimal`（10 个 `core` 前门 `3,589 B` + 上游 `defer_loading: true`） | `tests/mcp_gateway_integration.rs` 全绿：100% 覆盖 PDP/IFC/钉扎 Fail-Closed 与双域审计；本地回环额外延迟 **P99 `< 2ms`** |
| **B3 · Shell Shim 与 `soft_rules_only` 闭环** | ✅ `b38d99a`：落地 `src/hooks/connectors/{shim_lifecycle,shell_shim,shell_shim_rules}.rs`、第 34 组 CLI `agent-body shim {install,status,uninstall}`、`SovereignLedger` 诚实分级 `os_pretool_hook` / `enforced_via_shim` / `soft_rules_only` | `tests/shell_shim_integration.rs` 全绿：零 DB 启停、无残留卸载、只读快路径 **`p50=1µs / p99=21µs`** (`< 5ms` SLA) |

---

## 六、递弱代偿边界红线、失败策略与假设校验

### 6.1 Do / Don't 边界红线

| 坚决做（护城河） | 坚决不做（防膨胀） |
| :--- | :--- |
| 透明协同、安全裁决（PDP/IFC）、供应链钉扎、输出蒸馏与双域审计 | 不做模型聚合路由网关（LiteLLM 类产品） |
| 轻量单二进制 opt-in Shell Shim 与 MCP Gateway | 不替代重型容器/VM 沙箱或 Kubernetes 编排 |
| 统一内部 ABI（`ActionEnvelope` + 4 原语），向后兼容 | 不内置主战 LLM ReAct 循环，不替代外部 Agent 编排器 |

### 6.2 Fail-Closed vs Fail-Open 失败策略

- **Fail-Closed（安全不变量）**：M1 中央 PDP 裁决、IFC 污点防泄密、M3 供应链 SHA-256 钉扎校验失败或异常时，一律拒绝放行并返回结构化 `recovery_hint`。
- **Fail-Open + 审计告警（增强型副作用）**：可选输出蒸馏（`Distill`）、非阻断遥测、旁路提示注解异常时放行原调用，同时写入规范审计告警事件，避免因辅助功能抖动中断研发工作流。

### 6.3 关键前提假设与演进备选

- **假设 1（高概率，>75%）**：未来 18~24 个月各家客户端 Hook 规范仍碎片化，但 **MCP 协议**与 **Shell 执行面**保持稳定，因此优先投资 **MCP Gateway + Shell Shim + 内部统一总线** 是反脆弱路径。
- **假设变化时的结论**：若行业后续收敛出统一 Harness 协议（如 ACP），本架构只需新增 1 个 `AcpConnector` 接入 `Brain-Body Bus`，`ReflexMiddleware`、微内核与 `66 + 13` 存储 SPI 均无需返工。
