# RFC 38: Enterprise Connectors v2.0 — External OIDC/SSO, Bidirectional IM Approval Gateway & Multi-Node HA Control Plane

- **Status**: Approved (Option A — Zero New Cargo Crates)
- **Date**: 2026-12-31 (Beijing Time)
- **Predecessors**: [RFC 35 Core Contract & Contrib Enterprise Adapters](35-core-contract-and-contrib-enterprise-adapters-spec.md), [09-modular-roadmap.md](09-modular-roadmap.md)
- **Scope**: Wave 0 (Spec) → Wave 1 (OIDC/SSO + SoD Binding) → Wave 2 (Feishu/DingTalk/Slack Bidirectional Approval Gateway) → Wave 3 (Multi-Node HA Control Plane) → Wave 4 (Docs, Decks & Full Quality Gate)

---

## 1. 第一性原理边界与架构约束

企业级部署的核心矛盾不是“堆砌更多第三方 SDK”，而是**在不破坏 Core 纯净度与零漂移门禁的前提下，补齐身份可信、审批闭环、控制面高可用三项最小充分条件**。

| 维度 | Core (`src/`) | Contrib (`contrib/workforce_hr_adapter/`) | 明确不做 |
| :--- | :--- | :--- | :--- |
| **外部 OIDC/SSO** | 标准 OIDC 验证、RBAC 角色映射、SoD `decided_by` 强绑定、TTL 缓存与 Prometheus 指标 | 不耦合 | 不引入新 JWT/RSA Cargo crate；离线 RS256 JWKS 明确列为可选边界 |
| **IM 双向审批网关** | 出站派发控制、回调验签入口、重放拦截（`NonceReplayCache`）、白名单、SoD 复用、审计与 ack | 飞书/钉钉/Slack 卡片渲染、平台签名校验与回调载荷解析（纯 Rust RFC 2104 HMAC-SHA256） | 不新增 `contrib/` 目录；不把平台字段泄漏进 `kernel/` |
| **多节点 HA 控制面** | 租约协调器（原子文件 CAS + PG 租约适配 + `body_kv` 回退）、单调 `fencing_epoch`、备节点写转发/拒绝、健康探针 | 不耦合 | 不引入 Raft/etcd/Consul 重型依赖 |

### 硬性门禁红线（Option A）

1. **0 新增第三方 Cargo crates**（复用现有 `tokio`、`reqwest`、`ed25519-dalek`、`sha2`、`serde`/`serde_json`、`chrono`、`uuid`、`urlencoding`、`postgres`）。
2. **0 新增 SQLite 表**（保持 33）、**0 新增 Storage SPI**（66 + 13）、**0 新增顶层 `src/lib.rs` 模块**（27）、**0 新增顶层 MCP 工具**（47）、**0 新增顶层 CLI 组**（34）。
3. `contrib/` 目录数量保持 **13**（扩展现有活跃包 `contrib/workforce_hr_adapter`）；`kernel/` 保持 100% 厂商无关。
4. `src/hooks/shell_guard*.rs` 保持不动（不突破行数红线）。
5. 生产代码 **0 `.unwrap()`/`.expect()`**，静默 `let _ =` 计数不得超过仓库红线（`<= 15`），单个生产源文件 `<= 1,000` 行。
6. `src/config/types.rs` 新增的每一个 `pub` 配置字段必须在同波次同步写入 `config.example.toml`（满足 `CC-2_config_struct_vs_example_toml` 门禁）。

---

## 2. 威胁模型与密码学不变量

### 2.1 Wave 1: External OIDC / SSO + Cryptographic SoD Binding

- **威胁**：`handle_body_approvals_decide` 原先信任请求体 JSON 中的 `decided_by`，调用方可能伪造审批人绕过职责分离（SoD）或自审自批。
- **不变量**：
  - 当 OIDC 启用且请求通过 OIDC 校验时，生成 `VerifiedPrincipal`（含 `sub`、`email`、`groups`、`role: RbacRole`、`method`）。
  - 审批裁决端点要求 `Approver` 或 `Admin` 角色，且强制将 `decided_by` 绑定为 `principal.effective_actor()`（优先 `email`，否则 `sub`）。若请求体显式携带的 `decided_by` 与之不一致，直接返回 `403 Forbidden` 并记录 `spoof_blocked` 遥测。
  - 支持本地验证（EdDSA JWKS via `ed25519-dalek`、HS256 via RFC 2104 HMAC-SHA256，校验 `iss`/`aud`/`exp`/`nbf` 及 `clock_skew_secs`）与在线回退（RFC 7662 Introspection / UserInfo via `reqwest`，在 Tokio 异步上下文中避免阻塞 runtime panic），按 `sha256(token)` 进行 TTL 缓存。
  - 静态 Bearer Token 仅在 `allow_static_token_fallback = true` 时允许回退，防止弱凭证绕过 SSO。
  - RBAC 分级：`Viewer` < `Operator` < `Approver` < `Admin`。

### 2.2 Wave 2: Feishu / DingTalk / Slack Bidirectional Approval Gateway

- **威胁**：伪造回调、重放旧审批卡片、非授权人员点击审批按钮、出站 webhook URL 注入（CRLF / 非法 scheme）、敏感 secret 泄漏至消息卡片或日志。
- **不变量**：
  - **Fail-closed 验签**：回调路由 `/api/v1/connectors/im/callback/{feishu|dingtalk|slack}` 豁免静态 Bearer Auth，但强制校验对应平台签名（Feishu `url_verification` challenge + `X-Lark-Signature`/HMAC、DingTalk `timestamp`+`sign`、Slack `v0=HMAC-SHA256` 兼容原始 JSON 与 `application/x-www-form-urlencoded` 的 `payload=`）。签名缺失或错误返回 `401 Unauthorized`。
  - **时效与防重放**：校验时间戳偏差 `max_skew_secs`（超窗返回 `401`）；复用 `src/mesh/federation.rs` 的 `NonceReplayCache` 去重（重放返回 `409 Conflict`）。
  - **授权与 SoD**：核对 `approver_allowlist`（非白名单返回 `403 Forbidden`），最终复用 Core `decide_approval` 执行 SoD 自审拦截与双域审计落盘。
  - **出站安全**：仅允许 `http://` / `https://` 且拒绝 CRLF，设置超时，5xx 仅重试一次；渲染卡片与 ack 响应中绝不嵌入明文 secret。

### 2.3 Wave 3: Multi-Node HA Control Plane

- **威胁**：双主脑裂（split-brain）、旧主节点继续接收写请求、备节点静默丢写、故障切换期间状态不一致。
- **不变量**：
  - **单调 Fencing Epoch**：每次租约易主/续租升代递增 `fencing_epoch`（如 `1 -> 2`）。Leader 处理写请求前校验自身 epoch，过期立即返回 `409 Conflict`（stale leader fenced）。
  - **多后端租约抽象**：支持原子文件 CAS 租约（`shared_lease_file`，便于单机双进程 E2E 与共享文件系统部署）、PostgreSQL 租约/advisory lock 适配、`body_kv` 回退。
  - **备节点写策略 (`standby_write_policy`)**：
    - `forward`：透明转发写请求至 Leader（附加 `X-Body-Ha-Forwarded: 1` 与 `X-Body-Forwarded-To: <leader_id>`）。
    - `reject`：返回 `503 Service Unavailable`。
  - **探针与响应头**：提供 `GET /healthz`、`GET /readyz`（`?role=leader` 在 Follower 上返回 `503`，Leader/Standalone 返回 `200`）、`GET /api/v1/cluster/status`、`POST /api/v1/cluster/step-down`，并附加 `X-Body-Cluster-Role` 与 `X-Body-Fencing-Epoch` 响应头。

---

## 3. 零 Token 可观测指标与可证伪验收标准（DoD）

所有指标通过内存原子计数暴露于 Prometheus `/metrics`（零额外 LLM token 消耗）：

| 波次 | 指标名称 | 标签 | 可证伪 E2E 验收标准 (`tests/*.rs`) |
| :--- | :--- | :--- | :--- |
| **Wave 1** | `agent_body_oidc_auth_total` | `{method,result}` | `tests/oidc_sso_auth_e2e.rs`：Mock IdP + 真实 `WebServer`，覆盖 EdDSA JWKS + `whoami`、HS256 + RBAC 403/200、Introspection/UserInfo + TTL 缓存、伪造 `decided_by` 403 & SoD 自审拦截、过期/错误 `aud`/错误 `iss` 401 |
| **Wave 2** | `agent_body_im_gateway_dispatch_total`<br>`agent_body_im_callback_total` | `{channel,outcome}`<br>`{channel,result}` | `tests/im_approval_gateway_e2e.rs`：Mock webhook 接收端 + 真实 `WebServer`，覆盖三渠道出站派发、Feishu challenge、三渠道合法回调（含 Slack form-encoded）、无效签名 401、过期时间戳 401、重放 409、非白名单 403、SoD 自审拦截 |
| **Wave 3** | `agent_body_cluster_role`<br>`agent_body_cluster_fencing_epoch`<br>`agent_body_cluster_write_forward_total` | `{}`<br>`{}`<br>`{outcome}` | `tests/cluster_ha_failover_e2e.rs`：双真实 `WebServer` 共享 `shared_lease_file`，覆盖 Leader/Follower + `/readyz?role=leader`、写请求透明转发与 `reject` 503、主动 step-down / 租约过期切换（`fencing_epoch` `1 -> 2`，`< 3s`）、旧 Leader 被 fence 409、`/metrics` 指标校验 |

---

## 4. 演进路线与波次拆解

| 波次 | 交付物 | 关键 CLI / API 变化 | 验证门禁 |
| :--- | :--- | :--- | :--- |
| **Wave 0** | 本 RFC 38 设计文档 | — | 文档落盘 |
| **Wave 1** | `src/web/oidc.rs` + config/server/enterprise_endpoints/metrics | `GET /api/v1/auth/whoami` | `cargo test --locked --test oidc_sso_auth_e2e` + `clippy` |
| **Wave 2** | `contrib/workforce_hr_adapter/src/im_gateway.rs` + `src/web/im_gateway.rs` + config/server/metrics | `POST /api/v1/connectors/im/dispatch`、`POST /api/v1/connectors/im/callback/{feishu\|dingtalk\|slack}`、`body approval-dispatch` | `cargo test --locked -p ext-workforce-hr-adapter` + `cargo test --locked --test im_approval_gateway_e2e` + `clippy` |
| **Wave 3** | `src/mesh/ha.rs` + config/server/metrics | `GET /healthz`、`GET /readyz`、`GET /api/v1/cluster/status`、`POST /api/v1/cluster/step-down`、`mesh ha-status`、`mesh ha-step-down` | `cargo test --locked --test cluster_ha_failover_e2e` + `clippy` |
| **Wave 4** | 文档/Roadmap/Deck 同步（集成测试套件数 `56 -> 59`） | — | `make verify-decks` + `cargo test --locked --lib --tests` + `make quality-gate` |

---

## 5. 诚实边界说明（Honest Connector Boundary）

- **OIDC 签名算法**：在零新增 Cargo crate 约束下，本地离线验签支持 **EdDSA (`ed25519-dalek`)** 与 **HS256 (RFC 2104)**；企业 IdP 若仅签发 **RS256/ES256** JWT，需走在线 **RFC 7662 Introspection / UserInfo** 端点（或未来以可选 feature crate 扩展离线 RS256 JWKS）。
- **HA 租约后端**：原子文件 CAS 与 `body_kv` 在无外部依赖环境下可完整实跑；PostgreSQL advisory/table lease 适配器已按同一契约设计并接线，需连接真实 PostgreSQL 实例完成跨主机验证。
- **IM 审批网关**：回调协议与 HMAC 验签按飞书/钉钉/Slack 公开规范实现并以本地 Mock 端点完成端到端实测；生产接入需配置真实公网 HTTPS 回调域名与平台应用凭证环境变量。
