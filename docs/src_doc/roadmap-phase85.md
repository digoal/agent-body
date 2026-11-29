# Phase 85 演进路线与交付台账（ISSUE #59：Agent 唯一标识 · 行为可追溯 · 责任挂钩）

> 状态：**核心已落地**（85.1~85.5），85.3 中记忆/变更/Mesh 报文的身份接入列为后续。来源：[ISSUE.md](../../ISSUE.md) 第 59 条。拍板结果：方案 A（派生式稳定 ID）、本期只做哈希链（签名留开关）、接受加列——实施时进一步简化为**不加列**，见下。
> 约束沿用 Phase 84：不新增顶层模块（27）、不新增 MCP 工具（43）、不新增顶级 CLI（31）、0 新增外部依赖；新增 SQLite 表须在拍板时单独批准。

## 1. 终局与 GAP

**终局**：每个 Agent 数字员工都有**唯一、可验证、跨会话稳定**的标识。它的每一次行为（工具调用、文件写入、锁、记忆写入、Mesh 交接）都带这个标识落账，事后能还原「谁、在什么授权下、做了什么」，责任才能挂到人或组织上。

| 现状（代码事实） | GAP |
|---|---|
| `src/body/manifest.rs::compute_body_id()` 只标识**宿主机本体**（hostname + machine-id 哈希） | 没有**Agent 级**身份。同一宿主上的多个 Agent（AGY/Claude/Cursor/Codex/Hermes）无法区分 |
| `coordination` 里 `holder_agent` / `waiting_agent` 是调用方自报字符串 | 可伪造、可重名，跨会话不稳定 |
| `audit` 只有 `IN_AGENT` / `OUT_OF_AGENT` 域，`changes` 表按路径记账 | 行为记录缺少 `agent_id`，无法按 Agent 追溯 |
| `mesh/auth.rs` 做本体间鉴权 | 只到本体粒度，不到 Agent 粒度 |
| 记忆、资产的写入者无结构化归属 | 无法追责，也无法做归属过滤 |

## 2. 产品边界（核心判断）

**本体该做**（基础设施层，确定性、零 LLM）：
1. **标识的签发与登记**：稳定的 `agent_id`，加上 `body_id`、`client`、`profile` 等元数据。
2. **标识的贯穿与落账**：Hook / MCP / CLI / Web 所有入口把 `agent_id` 写进审计、锁、记忆、变更、Mesh 报文。
3. **可追溯查询**：按 `agent_id` 回放时间线、统计行为。
4. **防篡改的证据链**：行为账本做哈希链（append-only），事后可校验。

**本体不该做**（交给协作方）：

| 不做 | 原因 | 如何协作 |
|---|---|---|
| 真人/组织身份认证、IAM、SSO | 属于企业身份产品的领域 | 只接收并存储外部签发的 `principal`（责任主体）引用，如 OIDC `sub`，不做认证 |
| 权限策略引擎（谁能调什么工具） | 属于网关/策略产品 | 导出带 `agent_id` 的审计事件，由策略产品消费；本体只做事后记录和已有 Hook 前置守卫 |
| 法律意义的责任认定、合规报告 | 属于 GRC 产品 | 提供可校验的证据包（JSONL + 哈希链）导出 |
| 编排、Agent 市场、凭证保管 | 与已声明的「不替代编排框架」一致 | 通过 Mesh 和 `agent-ecosystem-integration-protocol.md` 对接 |

一句话：**本体负责「身份证 + 行车记录仪」，不负责「公安局 + 法院」。**

## 3. 标识设计（三个方案）

| 方案 | 做法 | 优点 | 缺点 |
|---|---|---|---|
| **A（推荐）** 派生式稳定 ID + 可选签名 | `agent_id = hash(body_id ‖ client ‖ profile ‖ 工作区根)`，格式 `agt-<16hex>`。本体持有 ed25519 密钥，可对关键事件签名 | 零配置、跨会话稳定、对 Hook 无侵入；签名是增量能力 | 同客户端同工作区的多个实例视为同一 Agent，需靠 `session_id` 区分 |
| B 显式注册制 | `agent-body agent register --name` 签发 UUID，客户端配置里写死 | 语义清晰，可对应具体「员工」 | 要用户手动操作，漏注册就是匿名；与「乐观直通」理念冲突 |
| C 全靠外部 IAM | 本体只透传外部 token | 最薄 | 离线场景无标识，违背本体的单机自洽 |

**推荐 A，并预留 B 的覆盖入口**：配置里可显式写 `agent_id` 或 `principal` 覆盖派生值。理由：符合「零配置、确定性」，兼容已落地的多客户端 Hook 矩阵。

标识分层：`principal`（责任主体，外部给）→ `agent_id`（数字员工，稳定）→ `session_id`（一次运行，临时）。

## 4. 分阶段实施（均支持断点续传，一阶段一提交）

### 85.1 标识模型与派生（基础）
- 触点：`src/body/`（新增 `agent_identity.rs`，不新增顶层模块）、`src/config/` 增加 `[identity]` 配置（`agent_id`、`principal`、`sign` 开关）。
- 验收：同输入多次派生一致；换 `client` 或工作区则不同；配置覆盖优先；单测覆盖。

### 85.2 入口贯穿
- 触点：`src/hooks/bridge.rs` 与 `bridge_clients.rs`（`--client` 已有，直接作为身份输入）、MCP 调用层、CLI、Web 写端点。
- 做法：所有入口解析出 `AgentIdentity` 上下文，向下传递，不改变对外协议字段，只在内部带上。
- 验收：5 个客户端的 Hook 事件都能解析出 `agent_id`；零 DB 快路径不退化（沿用 Phase 83/84 的延迟基线）。

### 85.3 落账：审计、锁、记忆、变更、Mesh
- 触点：`src/audit/`（事件增加 `agent_id` / `session_id` / `principal`）、`src/coordination/lock_registry.rs`（`holder_agent` 改用 `agent_id`）、`src/memory/`（来源字段）、`src/changes/`、`src/mesh/protocol.rs`（报文携带 `agent_id`）。
- 存储：优先向已有表**加列**（`ALTER TABLE ... ADD COLUMN`，带迁移与默认值 `anonymous`），不新建表。
- 验收：三个存储后端（SQLite / PG / DuckDB）行为一致；旧库自动迁移；历史记录标为 `anonymous` 而不丢。

### 85.4 防篡改证据链
- 做法：审计事件追加 `prev_hash` / `hash`（SHA-256，仓库已有的哈希能力优先复用）；可选 ed25519 签名，仅在 `identity.sign = true` 时启用。
- 触点：`src/audit/`；新增校验命令放在现有 `audit` 子命令下（`audit verify`），不增加顶级命令。
- 验收：人为改动一行账本，`audit verify` 能指出断点位置；不开签名时开销可忽略。

### 85.5 可追溯查询与导出
- 触点：`audit` 子命令下加 `--agent` 过滤和 `trace` 视图；Web 只读端点 `GET /api/v1/agents/{id}/trace`；导出 JSONL 证据包，供外部合规/策略产品消费。
- 验收：给定 `agent_id` 能得到按时间排序的完整行为链，含锁、写入、记忆、Mesh 交接；导出文件能被独立脚本校验哈希链。

### 85.6 文档与协作协议
- 更新 `agent-ecosystem-integration-protocol.md`：说明 `principal` 引用、导出格式、与 IAM / 策略 / GRC 产品的对接点。
- 补 `docs/manual/` 与 `README.md`、`ISSUE.md` 第 59 条的落地标记。

## 5. 与 ISSUE #60（鹰眼）的关系

#60 要做行为分析，它的**数据底座**就是本阶段的 `agent_id` 贯穿加行为账本。因此 #59 应先于 #60，且 85.3 的字段设计要为 #60 留好维度（session、client、tool、MCP/A2A 来源）。

## 6. 风险与验收总表

| 风险 | 应对 |
|---|---|
| 给热路径加身份解析拖慢 Hook | 身份在进程内缓存，快路径不查库；回归 `replay-bench` 对比延迟 |
| 加列迁移破坏旧库 | 迁移幂等，加默认值；先在备份库实测 |
| 哈希链在并发写入下断链 | 单写者序列化追加，或按 `agent_id` 分链 |
| 隐私：`principal` 含敏感信息 | 只存引用，输出时掩码 |
| 范围蔓延成 IAM | 以第 2 节「不做」清单为红线，评审时逐条对照 |

**总验收**：
1. 任一审计事件都能回答「哪个 agent_id / 哪个 session / 哪个 principal」。
2. `audit verify` 能检出任何篡改。
3. 5 个客户端、3 个存储后端全部通过。
4. 模块、MCP 工具、顶级 CLI 数量不变。
5. `cargo test` 全绿，文档同步。

## 7. 交付台账（实际落地）

| 子项 | 状态 | 代码触点 | 验证 |
|---|---|---|---|
| 85.1 标识模型 | ✅ | `src/body/agent_identity.rs`（`AgentIdentity` / `IdentityConfig` / `derive_agent_id`）、`Config.identity` | 5 个单测：稳定、按 client/profile/工作区/本体区分、配置覆盖、作用域嵌套 |
| 85.2 入口贯穿 | ✅ Hook / MCP；⏳ Web 写端点、CLI | `bridge_clients::attach_agent_identity`、`bridge.rs`、`api/mcp.rs`（`initialize.clientInfo.name`） | `hooks::` 61 项 + 新增用例全绿；真实 `hooks bridge --client claude` 实跑落账 |
| 85.3 落账 | ✅ 审计 / 锁默认持有者；⏳ 记忆、变更、Mesh | `AuditEventInput::with_identity` + 线程级 `IdentityScope`；`infra_handlers.rs` 锁默认 `holder_agent = agent_id` | `identity_tests` 通过；所有 `in_agent` 调用点零改动自动带身份 |
| 85.4 哈希链 | ✅ | `src/audit/chain.rs`（`audit_chain.jsonl`） | 篡改/删行定位、6 线程并发 30 条链完整、真实篡改后 `audit verify` 退出码 2 |
| 85.5 追溯与导出 | ✅ | `audit verify` / `audit agent [--export]`、`GET /api/v1/audit/agent-trace`、`GET /api/v1/audit/chain/verify` | `export_pack` 单测 + 真实 CLI 实跑 |

### 与规划的偏差（有意为之）

1. **不给 `audit_events` 加列**。表内已有 `actor_id` / `session_id`：`actor_id` 改填 `agent_id`，`principal` 与 `client` 写入 `before_after_delta`（键 `agent_principal` / `agent_client`）。这样不必同时改 SQLite / PG / DuckDB 三个后端与 DuckDB 17 列同步，也没有迁移风险。代价：按 `agent_id` 的 SQL 过滤暂无专用索引，追溯走链账本。
2. **哈希链独立成 JSONL 账本**，不放进数据库表：与后端无关，导出即证据。默认路径 `~/.agent-body/audit_chain.jsonl`，`AGENT_BODY_AUDIT_CHAIN=<path|off>` 覆盖；单元测试下默认关闭，避免污染宿主账本。
3. **Web 路由用查询参数**（`agent-trace?agent_id=`），与现有精确路径匹配的路由风格一致。
4. 仅 `IN_AGENT` 域入链。

### 已知边界与后续

- 派生 ID 对「同客户端 + 同 profile + 同工作区」的多个实例视为同一 Agent，实例级区分靠 `session_id`。
- 链账本防的是**事后篡改**：能同时重写整条链的攻击者不在防护范围内；需要更强保证时启用 `identity.sign`（ed25519，本期未实现）或把链头哈希定期锚定到外部系统。
- 待办：记忆写入者、`changes`、Mesh 报文携带 `agent_id`；Web 写端点与 CLI 的身份作用域；`identity.sign`。
- 产品边界不变：不做 IAM、策略引擎、合规认定，仅导出证据包给外部产品。

### 复现

```bash
cargo build
export AGENT_BODY_AUDIT_CHAIN=/root/new/tmp/p85/chain.jsonl
echo '{"session_id":"s1","cwd":"/repo","tool_name":"Bash","tool_input":{"command":"cat ~/.ssh/id_rsa"}}' \
  | ./target/debug/agent-body hooks bridge pre_tool --client claude
./target/debug/agent-body audit agent            # 列出行为链
./target/debug/agent-body audit agent --agent-id agt-xxxx --export /root/new/tmp/p85/pack.json
./target/debug/agent-body audit verify           # 完整=0，断裂=2
```

## 85.3 补充落地(记忆写入)
- `MemoryStore::insert_sanitized_record`:调用方未显式给 `source_agent` 时,自动取环境身份 `agent_id`(`add` / `add_filtered` 均生效)。显式值保持不变。
- `changes`:`Storage::record_change` 将 `agent_id` 写入 `details.agent_id`(不改表结构,已有同名键不覆盖)。
- Mesh:`MeshEnvelope::build_signed` 在 `from_agent` 为空时回落到环境 `agent_id`。
- CLI(`main.rs`,client=`cli`)与 Web(`route_request_arc_with_policy`,client=`web`,配置进程级缓存)入口进入 identity scope。实测 CLI 事件的 `agent_id` 为 `agt-…`,不再是通用的 `agent`。
- 仍未做:Mesh 路径无专门单测。

## 85.7 ed25519 签名(已落地)
- 经用户批准的唯一破例依赖:`ed25519-dalek 2`(`default-features=false, features=[std, fast]`)。
- `ChainEntry` 新增可选 `sig`/`pubkey`(hex,不进 hash),对条目 `hash` 签名;`VerifyReport.signed` 统计有效签名数。
- 开关:`identity.sign` 或 `AGENT_BODY_AUDIT_SIGN`;密钥 `~/.agent-body/audit_signing.key`(0600,首次自动生成,种子取自 `/dev/urandom`)。
- `audit verify --require-signed / --pubkey <hex>`;缺签名、公钥不符、签名无效均报断点。
- 验证:chain 单测 7 个通过(含“重算整链但无私钥→签名失效”、“剥离签名仅在 require 时被抓”);实跑 hook→verify 2/2 签名有效,错误公钥与改行均 exit 2。
- 局限:`require-signed` 与公钥钉扎需用户主动使用;私钥与账本同机,主机失陷则签名失去意义(需外部锚定,留作后续)。
