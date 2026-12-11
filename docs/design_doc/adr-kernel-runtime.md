# ADR：kernel 作为未来核心运行时，旗舰渐进迁移

> 状态：**Accepted**
> 日期：2026-12-01（Asia/Shanghai）
> 对应 ISSUE：#65 / #52 / #64
> 关联路线图：[roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md)

## 背景

仓库已经拥有 `kernel/body-sdk`、`kernel/body-protocol`、`kernel/body-kernel` 三个纯机制 crate，并组装出精简发行版。但旗舰根包当前只依赖 `body-sdk` 和两个 contrib，没有依赖 `body-kernel` / `body-protocol`，微内核尚未成为旗舰运行时。

这导致两个并行事实：文档把微内核描述为未来核心，代码却仍由旗舰直接承担策略、审计、协作和存储适配。继续模糊会放大复杂度，突然全量迁移则会带来不可控回归。

## 决策

1. **kernel 定为未来核心运行时**，不是实验参考实现。
2. **旗舰渐进迁移**：通过 `kernel-runtime` feature 和 ports/adapters 接入，不大爆炸重写。
3. **先切一个垂直切片**：优先选择审计写入或协作锁其中之一，建立旧 adapter / kernel adapter 双实现契约测试。
4. **契约先行**：先冻结 `ActionEnvelope`、`PolicyDecision`、`KernelEventRecord` 的最小版本契约；外层 `schema_version=1` 已落地，旧 JSON 缺字段按 v1 读取，未知版本拒绝。
5. **回滚可控**：迁移期保留旧 adapter；feature 关闭即回退，Schema 只做 additive 变更。

## 首个垂直切片

候选顺序：

1. **审计写入**：验证 ActionEnvelope、规范事件日志、outbox、投影重建和错误策略，价值高且边界清晰。
2. **协作锁**：验证原子 CAS、 fencing、层次资源冲突和跨进程语义，正确性收益高但迁移面更宽。

首个切片必须满足：

- MCP/CLI/HTTP 至少一个入口经 kernel 产生或读取同一 ActionEnvelope 与审计契约；
- 旧 adapter 与 kernel adapter 对同一输入产生等价 Contract；
- 故障注入下无静默丢审计、无假授权；
- `make arch-check` 与定向契约测试通过；
- 关闭 feature 可回退到旧实现。

当前首个切片为审计读路径：旗舰通过 `kernel-runtime` feature 打开同一 SQLite 规范库，`body_state(action="audit_pending_intents")` 经 `KernelRuntime` 读取 pending intent；默认 feature 关闭时旧实现不变。kernel 内部已补齐 canonical audit write-ahead outbox：completion/error 先持久化原事件再 append，追加失败按 audit-pending 返回业务成功；watchdog 按原 `event_id` 直接查询、重放并去重，不重执业务。

## 后果

### 正面

- 统一身份、策略、审计和事件契约，减少旗舰重复实现；
- 第三方扩展可依赖稳定 SDK，而不是绑定旗舰内部模块；
- 微内核、contrib、发行版与旗舰形成单一架构叙事。

### 代价

- 迁移期存在双实现和 feature 分支，短期维护成本上升；
- 事件版本与 canonical audit outbox 已补，后续仍需扩大故障注入与跨入口契约测试；
- 现有 StorageProvider SPI 仍会存在一段时间，但不再继续扩大。

## 非目标

- 不在本 ADR 中一次性拆完 SPI；
- 不把业务器官迁入 kernel；
- 不新增 MCP 工具、CLI 顶层命令或 Web 工作台；
- 不修改 `presentation/` 视觉与叙事结构。

## 验收与复查

- M1 首个垂直切片契约测试通过；
- 旗舰至少一个入口真实运行在 kernel adapter 上；
- 旧 adapter 保留且可回滚；
- M1 退出时复查是否需要扩大迁移范围，不提前承诺全量迁移日期。

## R7-2 诚实复查与单轨裁决（2026-12-08）

截至 R7-2（v1.2.1 之后）按事实核对微内核边界与旗舰主路径现状：

- `kernel/body-protocol`、`kernel/body-sdk`、`kernel/body-kernel` 与 `distributions/`、`contrib/` 维持纯净单向隔离（由 `make arch-check` 门禁持续校验）。
- 旗舰 `src/api/mcp_tools/`、`src/web/` 与 `src/cli_handlers/` 的 L2/L3 治理主路径当前直接运行在旗舰 PDP（`PolicyDecisionPoint`）、写前脱敏持久化意图队列（`AuditOutbox` + `flush_audit_outbox`）及跨进程持久化单调 `fencing_token` 之上，不经 `KernelRuntimeBridge` 二次代理。
- **M1/M2 单轨裁决**：保留这一诚实的单轨执行边界，不在文档中宣称不存在的“全量桥接已完成”；把旗舰存储/治理向微内核 SPI 收敛推迟至 M3（仅当外部插件与发行版消费者证明抽象收益大于维护成本时再行迁移）。

## R10-3 架构减法与企业扩展解耦裁决（2026-12-12 · 方案 A）

- 第十轮复盘（R10-3）核实：`distributions/*`（`kernel-minimal`、`aiops-probe`、`dba-sentinel`，合计 `2,386L`）与 9 个未在旗舰主包运行态默认激活的 `contrib/*`（`probe_linux_ops`、`idx_fts_fuzzy`、`obs_telemetry`、`probe_db_engines`、`probe_jvm_middleware`、`hook_audit_siem`、`fdw_cmdb_ticket`、`hook_auth_mtls_rbac`、`hook_gov_compliance`，合计 `6,377L`）虽是通往企业生产与专业场景的远期资产，但长期打包在主仓默认 `workspace` 与主 `CI` 中会持续推高编译与发布成本。
- **裁决（方案 A：保留资产 + Workspace/CI 解耦）**：
  1. 完整保留 `distributions/*`（3 套精简发行版）与上述 9 个企业 `contrib/*` 源码目录，作为通往生产级 Agent 基础设施的按需扩展能力；
  2. 在根 [`Cargo.toml`](../../Cargo.toml) `[workspace]` 中仅保留主仓活跃成员 `[".", "kernel/*", "contrib/mem_pg_tx", "contrib/graph_relate"]`，通过 `exclude` 将上述 9 个 `contrib/*` 与 `distributions/*` 从默认编译与主 CI 中解耦（主 CI 收敛为单旗舰二进制 `agent-body`），并在 [`Makefile`](../../Makefile) 提供按需验证目标 `make check-extensions`；
  3. 仅物理移除零真实价值且造成读/写 P95 退化的实验性双时态超图（`FactFrameStore` 16 个 SPI 方法，保留旧库 4 张兼容表），并将 `shell_guard*.rs` 等价重构收敛至 `3,329L`。
