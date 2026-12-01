# Phase 99 — 信任收敛与运行时正确性基线

> 状态：**已完成**
> 立项日期：2026-12-01（Asia/Shanghai）
> 承接：Phase 98 机制级随机实验
> 对应 ISSUE：#63
> 战略目标：在不扩张 MCP 工具、CLI 顶层命令、Web 工作台与 Cargo 依赖的前提下，先收敛 Agent Body 的信任边界与运行时正确性，为后续“单一内核 + 规范事件日志 + 窄能力 SPI + 外部生态契约”打好可验证基座。

---

## 一、终局反推与本期边界

Phase 98 证明了本体可以严谨地量化自身收益，但终局 Agent 本体还需要更底层的能力：

1. 高风险动作必须在执行边界不可绕过，而不是依赖客户端是否执行 `ask`；
2. 多 Agent 协作锁必须跨进程原子，并能为后续 fencing 留出正确接缝；
3. 微内核必须可持久化重启，不能只在内存演示中成立；
4. Web、SSE、Mesh 与探针的暴露面必须和身份模型一致；
5. 审计、会话、SIEM 与效能分析必须共享可关联的事件真相，而不是多套账本各自为政。

本期只解决前四项中可直接验证的 P0/P1，不推进大重构：

- 不新增 MCP 工具；
- 不新增 CLI 顶层命令；
- 不新增 Web 工作台；
- 不新增 Cargo 依赖；
- 不重写旗舰运行时；
- 不修改现有数据库业务语义，除协作锁唯一约束与兼容迁移外。

---

## 二、串行里程碑

### Phase 99.1 — 高风险动作 fail-closed 收敛

**目标**：让 L3 安全红线在主 Hook 与客户端桥接层形成不可绕过的执行语义。

**动作**：

- `AgentHookEngine` 对 L3 高危路径返回 `allowed=false`，不再只建议；
- 客户端桥接在命令失败、超时、输出解析失败时按高风险上下文 fail-closed；
- 修复 `~/.agent-body/` 等 noise 路径在 critical 检查前被放行的旁路；
- 保留只读探测与低风险建议行为，避免把本体变成不可用护栏；
- 增加高危路径、正常路径、桥接异常路径回归。

**验收**：

- `/etc/shadow`、`~/.ssh/`、`.env` 等高风险写操作稳定返回 deny；
- 普通项目文件读写不受影响；
- 桥接异常不再默认放行高风险动作；
- `cargo test --test hooks_integration` 全绿。

### Phase 99.2 — 跨进程协作锁原子化

**目标**：消除“先查后插”跨进程竞态，保证同一资源排他锁最多一个持有者。

**动作**：

- 为 `coordination_locks(resource_type, resource_id)` 增加唯一约束；
- SQLite 锁获取改为单事务 `BEGIN IMMEDIATE`；
- 共享锁与排他锁冲突规则保持在事务内判断；
- 为老库增加无损唯一索引自愈；历史重复锁按最新有效记录收敛；
- 增加真实双进程/双连接竞争测试，而不只测试共享内存 Provider。

**验收**：

- 两个独立 SQLite 连接并发竞争同一排他资源，恰好一个成功；
- 共享锁仍可并发；
- 老库升级后重复锁不导致启动失败；
- `schema_migration_regression` 与 `coordination_integration` 全绿。

### Phase 99.3 — 微内核持久化重启幂等

**目标**：已安装扩展在持久化内核重启后可重复安装，不触发非法状态跃迁。

**动作**：

- 扩展安装前读取当前状态；
- 对 `Enabled/Installed/Verified` 的兼容重装走幂等同步路径；
- 对版本或 control hash 变化走显式升级路径；
- 增加持久化文件二次启动回归。

**验收**：

- 同一持久库连续启动两次均成功；
- 扩展目录与运行时注册项不重复；
- 非法状态跃迁仍被拒绝；
- `kernel/body-kernel` 与 `kernel-minimal` 测试全绿。

### Phase 99.4 — Web/SSE 敏感读鉴权收敛

**目标**：非回环绑定时不因 GET 或 SSE 绕过敏感数据鉴权。

**动作**：

- 统一识别记忆、审计、检查点、Eagle、会话等敏感 GET；
- SSE 在建立流前验证 Token；
- 保持回环默认体验与 CORS 策略不变；
- 增加非回环策略路由测试。

**验收**：

- 非回环无 Token 访问敏感 GET/SSE 返回 401/403；
- 合法 Token 正常访问；
- `web_full_e2e` 全绿。

### Phase 99.5 — Mesh Scope 强制绑定来源

**目标**：Mesh 只读接口不能通过省略来源头绕过 `peer_scopes`。

**动作**：

- 配置了 `peer_scopes` 时，缺失来源标识默认拒绝；
- 客户端请求携带可验证来源字段；
- 保持未配置 Scope 的本地兼容模式；
- 增加缺失来源与越权 Scope 回归。

**验收**：

- 已配置 Scope 的节点缺失来源返回 403；
- 越权 Scope 返回 403；
- 合法 Scope 正常；
- `mesh_integration` 全绿。

### Phase 99.6 — 审计与 CI 可信性补强

**目标**：让关键路径“真的被测试、真的被记录”。

**动作**：

- CI 增加 PostgreSQL 服务，PG 集成测试在 CI 中强制运行；
- 为 probe 发行版启动 SIEM worker，或明确标记为手动 flush；
- 为审计链增加 OUT_OF_AGENT 覆盖与外部锚定扩展点；
- 规范事件日志与投影拆分进入 Phase 100 设计，不在本期大改。

**验收**：

- CI 中 PG 测试不再静默 skip；
- probe 退出前审计可 flush；
- 关键 P0 路径有自动化回归。

---

## 三、后续 Phase 100+ 预留

1. **统一 ActionEnvelope**：身份、能力、策略、幂等键、fencing、trace 一次归一；
2. **规范事件日志 + 可重建投影**：SQLite/PG/DuckDB/JSONL/SIEM 都成为投影；
3. **窄能力 SPI**：拆分胖 `StorageProvider`，移除静默空实现；
4. **旗舰内核化**：通过 ports/adapters 将旗舰收敛到 `body-sdk`/`body-kernel` 契约；
5. **外部生态契约**：协议版本、一致性测试 kit、第三方扩展示例、兼容矩阵；
6. **开源治理**：CONTRIBUTING、SECURITY、RFC/ADR、发布与漏洞响应流程。

---

## 四、质量门禁与一等公民同步

每个子阶段完成后串行执行：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make citizen-impact
make quality-gate
RUST_TEST_THREADS=1 make test
```

涉及 Schema 时追加：

```bash
cargo test --test schema_migration_regression
cargo test --test storage_spi_contract
```

涉及 Web/Mesh 时追加：

```bash
cargo test --test web_full_e2e
cargo test --test mesh_integration
make verify-webui
```

收口同步：

- `ISSUE.md` #63；
- `EVOLUTION_GUIDE.md` 活跃路线指针；
- `docs/src_doc/progress.md`；
- `README.md` 仅在公开能力或指标变化时更新；
- 不修改 `presentation/`。

---

## 五、交付结果

- 全工作区：**706 passed / 0 failed / 1 ignored**；
- `make quality-gate`：六重门禁全部通过；
- `agent-body-probe self-check`：通过，SIEM flush 水线落盘；
- 未新增 MCP 工具、CLI 顶层命令、Web 工作台、Cargo 依赖或 SQLite 业务表；
- 未修改 `presentation/`。

## 六、断点续传检查表

- [x] Phase 99 路线图落盘；
- [x] 99.1 高风险动作 fail-closed；
- [x] 99.2 跨进程协作锁原子化；
- [x] 99.3 微内核持久化重启幂等；
- [x] 99.4 Web/SSE 敏感读鉴权；
- [x] 99.5 Mesh Scope 强制来源；
- [x] 99.6 审计与 CI 可信性补强；
- [x] 全量质量门禁与测试（706 passed / 1 ignored）；
- [x] 进度总表与演进地图同步。
