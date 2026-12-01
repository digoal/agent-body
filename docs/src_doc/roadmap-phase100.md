# Phase 100 — 统一动作信封、规范事件日志与窄能力 SPI

> 状态：**100.1 已完成，100.2+ 待实施**
> 立项日期：2026-12-01（Asia/Shanghai）
> 承接：Phase 99 信任收敛与运行时正确性基线
> 对应 ISSUE：#64
> 战略目标：把“一次动作”的 identity、capability、policy、idempotency、fencing 与 trace 归一为单一契约，再让审计、会话、SIEM、JSONL、DuckDB 等外部账本成为可重建投影，最终拆分旗舰胖 `StorageProvider` 并收敛到微内核 ports/adapters。

---

## 一、终局反推与本期边界

Phase 99 解决了“动作能不能越过红线”和“锁、重启、暴露面是否正确”。Phase 100 解决更上游的问题：**同一动作在不同入口、不同账本、不同后端之间缺乏唯一身份与统一语义**。

终局形态：

1. 每个动作都有唯一 `ActionEnvelope`，跨 MCP / CLI / HTTP / Hook / FDW / BgWorker 一致；
2. 内核先写规范事件日志，SIEM、JSONL、DuckDB、Web 只是投影；
3. 投影丢失可从规范日志重建，审计不再依赖各实现各自记账；
4. 旗舰通过窄能力 SPI 依赖内核，而不是反向绑定具体存储；
5. 第三方扩展依协议版本、一致性测试 kit 与兼容矩阵协作。

本期明确不做：

- 不新增 MCP 工具、CLI 顶层命令、Web 工作台；
- 不新增 Cargo 依赖；
- 不重写旗舰运行时；
- 不一次性拆完 96 方法 `StorageProvider`；
- 不修改 `presentation/`。

---

## 二、串行里程碑

### Phase 100.1 — 统一 ActionEnvelope 与内核规范审计事件日志

**目标**：让内核每次 proc / FDW / BgWorker / HTTP 审计都携带统一动作信封，并先落规范事件日志，再扇出审计 Hook。

**动作**：

- 在 `body-sdk` 新增 `ActionEnvelope` 与 `PolicyDecision`；
- 信封字段覆盖 `action_id`、`capability`、`caller`、`trace_id`、`policy`、`autonomy_level`、`aopcc_mode`、`idempotency_key`、`fence_token`、`parent_action_id`；
- `FunctionCallInfo`、`KernelServices`、`ProbeContext`、`AuditEnvelope`、`KernelEventRecord` 以可选字段保持线协议兼容；
- proc 派发在 auth / access / AOPCC / guard / redact 各阶段更新策略裁决；
- FDW、BgWorker、HTTP health/catalog/parity 审计同步携带动作信封；
- 注册内置 `CanonicalAuditJournal`，将审计信封写入 `kernel_event_log(stream="audit")`；
- `EventQueryFilter` 支持按 `action_id` 检索；
- SQLite 老库无损补齐 `action_id` / `action_json` 列与索引；
- SIEM outbox 继承原始 `ActionEnvelope`，保持投影可关联。

**验收**：

- proc 成功与 L3 拒绝均产生规范审计事件；
- 事件中的 `trace_id`、`capability`、`caller`、`policy` 与实际派发一致；
- 老库历史事件仍可读取，新事件 ActionEnvelope 可完整往返；
- `body-sdk` 与 `body-kernel` 定向测试全绿。

### Phase 100.2 — 窄能力 SPI 与静默空实现清理

**目标**：把旗舰 96 方法胖 SPI 按能力域拆分，先抽离事件日志、审计、协作锁等高频契约。

**动作**：

- 定义 `EventLogStore`、`AuditStore`、`CoordinationStore` 等窄 Trait；
- `StorageProvider` 通过组合或超 Trait 保持兼容，新增实现不必承担全域方法；
- 将 29 个静默空默认实现改为显式 `Unsupported` 或真实能力声明；
- 为 SQLite / PG / DuckDB 建窄能力契约测试。

**验收**：

- 新扩展可实现单一能力而不实现 96 方法；
- 不支持的能力返回明确错误，不再静默成功；
- 现有三后端行为与老库迁移零回归。

### Phase 100.3 — 旗舰 ports/adapters 与可重建投影

**目标**：旗舰审计、会话、协作链路通过窄端口接入内核规范日志。

**动作**：

- 审计先写规范事件，再投影 JSONL / DuckDB / SIEM；
- 增加投影重建命令与一致性校验；
- 会话生命周期事件纳入规范日志；
- 保留现有 43 MCP / 31 CLI / Web 交互，仅替换内部实现。

**验收**：

- 删除投影后可从规范日志重建；
- 审计链、SIEM、Web 统计结果一致；
- 全量测试与 WebUI E2E 全绿。

### Phase 100.4 — 外部生态契约与开源治理

**目标**：让第三方扩展可按稳定契约开发、验证与发布。

**动作**：

- 协议版本与兼容矩阵；
- 扩展一致性测试 kit；
- 第三方扩展示例；
- `CONTRIBUTING`、`SECURITY`、RFC/ADR 与漏洞响应流程。

**验收**：

- 至少一个仓库外模板扩展可通过契约测试；
- SDK 主版本升级有明确迁移指南；
- 安全报告与发布流程可复现。

---

## 三、Phase 99 PostgreSQL 真机补验

本地 PostgreSQL 19rc1 已启动，使用 `AGENT_BODY_REQUIRE_PG=1` 强制运行 `tests/pg_tx_memory_integration.rs`：

- 4 passed / 0 failed / 0 ignored；
- 16 线程 × 5 = 80 tx 并发写：丢写 0、`valid_range` 重叠 0；
- 200 事实解耦段检索：P50 4.15ms / P99 5.52ms（SLA < 20ms）；
- 临时测试库 RAII 清理，无残留。

---

## 四、质量门禁与一等公民同步

每个子阶段完成后串行执行：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make citizen-impact
make quality-gate
RUST_TEST_THREADS=1 make test
```

涉及内核事件 Schema 时追加：

```bash
cargo test -p agent-body-sdk
cargo test -p agent-body-kernel --test action_envelope
cargo test -p ext-hook-audit-siem
cargo test -p ext-probe-linux-ops
```

收口同步：

- `ISSUE.md` #64；
- `EVOLUTION_GUIDE.md` 活跃路线指针与 Manifest；
- `docs/src_doc/progress.md`；
- `docs/design_doc/21-observability-and-telemetry-spec.md`；
- 仅在公开能力或指标变化时更新 README 与发布说明；
- 不修改 `presentation/`。

---

## 五、交付结果

- 全工作区：**711 passed / 0 failed / 1 ignored**（PG 真机强制运行）；
- `body-sdk`：7 passed；
- `body-kernel` 新增 `action_envelope` 集成测试：3 passed；
- 老库 `kernel_event_log` 无损补列与历史事件读取回归通过；
- 未新增 MCP 工具、CLI 顶层命令、Web 工作台、Cargo 依赖；
- 未修改 `presentation/`。

## 六、断点续传检查表

- [x] Phase 100 路线图落盘；
- [x] 100.1 ActionEnvelope 与 PolicyDecision；
- [x] 100.1 proc / FDW / BgWorker / HTTP 审计接入；
- [x] 100.1 CanonicalAuditJournal 与 action_id 检索；
- [x] 100.1 SQLite 老库无损迁移；
- [x] 100.1 全量质量门禁与测试；
- [ ] 100.2 窄能力 SPI；
- [ ] 100.3 旗舰 ports/adapters；
- [ ] 100.4 外部生态契约与开源治理。
