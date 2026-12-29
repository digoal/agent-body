# `pg-dba` — 零编译四槽位 PostgreSQL 生产 DBA 基因包

本目录提供 [RFC 27](../../../docs/design_doc/27-reality-action-algebra-and-gene-packs-spec.md) 的旗舰参考基因包 [`gene_pack.toml`](./gene_pack.toml)：**无需编写一行 Rust 代码、无需重编译二进制**，即可把一个裸第三方 `postgres` MCP Server 升级为具备 **跨界因果图谱联邦（Reality FDW）** 与 **`R0~R3` 现实事务保障（Reality Agent-ACID）** 的生产级数字员工能力包。

---

## 四大原生扩展槽位一览

1. **`[[sense_projectors]]`（Reality FDW 图谱投影）**：拦截 `postgres__inspect_schema` 返回的表结构与下游消费服务清单，经 `SecretRedactor` 全链路脱敏后投影为 `World Graph` 的 `fdw:pg-dba:db_table:<schema.table>` 节点，并自动缝合至宿主机已有的 `service:<name>` / `file:<path>` 节点，使单次图谱多跳遍历同时打通「数据库表 → 微服务进程 → 宿主源码文件」。
2. **`[[domain_guards]]`（`R0~R3` 领域事务护栏）**：
   - **`R3` 确定性硬阻断**：拦截无 `WHERE` 的全表 `UPDATE/DELETE` 与阻塞写流量的非 `CONCURRENTLY` `CREATE INDEX`；
   - **`R3` 密码学载荷绑定审批 + 污点熔断**：对 `DROP TABLE/INDEX/SCHEMA` 与 `TRUNCATE` 强制校验一次性 `canonical_payload_sha256` 绑定 `approval_token`（网关转发前自动剥离该字段），且在会话携带外部不可信污点（`session_taint`）时无条件熔断；
   - **`R2` 确定性 Saga 预写**：对 `CREATE INDEX CONCURRENTLY` 前置提取索引名并向 `kernel_event_log(stream="reality_saga")` 持久化逆向回滚计划；
   - **`R1` 会话内预演门禁**：带 `WHERE` 的生产 `UPDATE/DELETE` 必须先在当前会话对同一目标表执行 `EXPLAIN` 预演存证（`reality_stage`）。
3. **`[[compensators]]`（确定性逆向补偿器）**：自动渲染并脱敏保存 `DROP INDEX CONCURRENTLY IF EXISTS {{index_name}};`。
4. **`[[outcome_verifiers]]`（后置不变量与防篡改工单回执）**：捕获上游静默返回的 `ERROR:` / `FATAL:` / `deadlock detected` / `lock timeout`，自动翻转为失败阻断；验证通过后签发 SHA-256 锚定的 `WorkOrderReceipt`。

---

## 快速上手（3 条命令闭环）

### 1. 静态契约与 SHA-256 指纹校验

```bash
agent-body skill gene-validate examples/gene_packs/pg-dba/gene_pack.toml --json
```

### 2. 挂载至 `~/.agent-body/config.toml`

推荐使用幂等安装命令自动校验并合并至既有 `[gateway]` 表（不会产生重复表头）：

```bash
agent-body skill gene-install examples/gene_packs/pg-dba/gene_pack.toml --enable-gateway
```

> 若选择手动编辑 `~/.agent-body/config.toml`，请**在既有 `[gateway]` 表内原地修改**（切勿在文件末尾重复追加第二个 `[gateway]` 表头，否则会导致 TOML 解析报错）：

```toml
[gateway]
enabled = true
gene_pack_paths = ["/path/to/examples/gene_packs/pg-dba/gene_pack.toml"]
```

### 3. 零 Token 达尔文记分卡评估与一键结晶分发

```bash
# 零额外 LLM Token 评估基因包线上真实拦截/验证表现（6 态反纸上谈兵裁决）
agent-body skill gene-scorecard examples/gene_packs/pg-dba/gene_pack.toml --since 2026-12-01T00:00:00Z --json

# 当裁决达到 Proven 后，导出带溯源 SHA-256 指纹的可分发基因包（未满样本本地调试可加 --allow-unproven）
agent-body skill gene-crystallize examples/gene_packs/pg-dba/gene_pack.toml \
  --source prod-pg-dba --out /tmp/pg-dba.crystallized.toml
```
