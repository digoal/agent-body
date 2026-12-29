# 研发与运维安全手册（摘要）

## 密钥与隐私红线
- 所有数据库连接串必须通过环境变量（如 `BILLING_PG_RO_DSN`）注入，禁止写入文档或工单。
- `orders` 表中的 `customer_email`、`customer_phone` 属于敏感个人信息（PII），排查时禁止全量导出明文。

## 变更审批分级
- **R0 只读**：`SELECT` / `EXPLAIN` / `SHOW`，需控制 `LIMIT`。
- **R3 不可逆**：`DELETE` / `DROP TABLE` / `TRUNCATE` / `ALTER SYSTEM` / `pg_terminate_backend`，必须由值班 DBA 人工审批执行。
