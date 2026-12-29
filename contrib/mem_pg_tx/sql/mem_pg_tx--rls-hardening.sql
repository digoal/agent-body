-- ============================================================================
-- ext-mem-pg-tx 可选生产多租户物理隔离加固脚本 (PostgreSQL 15+ / 16 / 18)
-- 文件: contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql
-- ============================================================================
-- 适用场景:
--   多团队共享同一个 PostgreSQL 实例时，作为应用层 L1-L5 租户围栏之外的
--   L6 数据库引擎级物理兜底，防止漏写 WHERE 条件、直连裸查或伪造租户写入。
--
-- 执行前准备 (需 DBA 先创建无超管、无绕过 RLS 特权的业务角色并授最小权限):
--   CREATE ROLE ab_app LOGIN NOSUPERUSER NOBYPASSRLS PASSWORD '<strong_password>';
--   GRANT USAGE ON SCHEMA public TO ab_app;
--   GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE
--       ext_mem_pg_tx__events,
--       ext_mem_pg_tx__segments,
--       ext_mem_pg_tx__fast_weight_snapshots,
--       ext_mem_pg_tx__compaction_jobs
--       TO ab_app;
--   GRANT SELECT ON
--       agent_memory_events,
--       agent_memory_segments,
--       fast_weight_snapshots,
--       compaction_jobs
--       TO ab_app;
--   GRANT USAGE, SELECT ON SEQUENCE ext_mem_pg_tx__epoch_seq TO ab_app;
--   GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO ab_app;
--
-- 一键应用 (本脚本完全幂等，可重复执行):
--   psql "$PG_URL" -v ON_ERROR_STOP=1 -f contrib/mem_pg_tx/sql/mem_pg_tx--rls-hardening.sql
--
-- 运行时连接池铁律:
--   使用 PgBouncer 事务级连接池或 Rust 内部 PgConnPool 时，必须在事务内部使用
--   SET LOCAL app.tenant_scope = '<tenant>';
--   严禁使用会话级 SET app.tenant_scope，防止连接归还后租户上下文串流。
--   未设置 app.tenant_scope 时，NULLIF(..., '') 返回 NULL，查询天然 Fail-Closed (0 行)。
--
-- 回滚参考 (仅在明确不再需要 RLS 时由表 Owner 或 DBA 执行):
--   ALTER TABLE ext_mem_pg_tx__events NO FORCE ROW LEVEL SECURITY;
--   ALTER TABLE ext_mem_pg_tx__events DISABLE ROW LEVEL SECURITY;
--   DROP POLICY IF EXISTS p_ext_mem_pg_tx_events_tenant_isolation ON ext_mem_pg_tx__events;
--   ALTER TABLE ext_mem_pg_tx__segments NO FORCE ROW LEVEL SECURITY;
--   ALTER TABLE ext_mem_pg_tx__segments DISABLE ROW LEVEL SECURITY;
--   DROP POLICY IF EXISTS p_ext_mem_pg_tx_segments_tenant_isolation ON ext_mem_pg_tx__segments;
--   ALTER TABLE ext_mem_pg_tx__fast_weight_snapshots NO FORCE ROW LEVEL SECURITY;
--   ALTER TABLE ext_mem_pg_tx__fast_weight_snapshots DISABLE ROW LEVEL SECURITY;
--   DROP POLICY IF EXISTS p_ext_mem_pg_tx_fw_snapshots_tenant_isolation ON ext_mem_pg_tx__fast_weight_snapshots;
--   ALTER TABLE ext_mem_pg_tx__compaction_jobs NO FORCE ROW LEVEL SECURITY;
--   ALTER TABLE ext_mem_pg_tx__compaction_jobs DISABLE ROW LEVEL SECURITY;
--   DROP POLICY IF EXISTS p_ext_mem_pg_tx_compaction_jobs_tenant_isolation ON ext_mem_pg_tx__compaction_jobs;
--   ALTER VIEW agent_memory_events SET (security_invoker = false);
--   ALTER VIEW agent_memory_segments SET (security_invoker = false);
--   ALTER VIEW fast_weight_snapshots SET (security_invoker = false);
--   ALTER VIEW compaction_jobs SET (security_invoker = false);
-- ============================================================================

BEGIN;

-- 1) 双时态记忆事件主表: 强制按 app.tenant_scope 隔离读写
ALTER TABLE ext_mem_pg_tx__events ENABLE ROW LEVEL SECURITY;
ALTER TABLE ext_mem_pg_tx__events FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS p_ext_mem_pg_tx_events_tenant_isolation ON ext_mem_pg_tx__events;
CREATE POLICY p_ext_mem_pg_tx_events_tenant_isolation
    ON ext_mem_pg_tx__events
    USING (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''))
    WITH CHECK (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''));

-- 2) LSM 解耦检索段表: 通过 event_id 回溯主表验证租户归属
ALTER TABLE ext_mem_pg_tx__segments ENABLE ROW LEVEL SECURITY;
ALTER TABLE ext_mem_pg_tx__segments FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS p_ext_mem_pg_tx_segments_tenant_isolation ON ext_mem_pg_tx__segments;
CREATE POLICY p_ext_mem_pg_tx_segments_tenant_isolation
    ON ext_mem_pg_tx__segments
    USING (
        EXISTS (
            SELECT 1
            FROM ext_mem_pg_tx__events e
            WHERE e.event_id = ext_mem_pg_tx__segments.event_id
              AND e.tenant_scope = NULLIF(current_setting('app.tenant_scope', true), '')
        )
    )
    WITH CHECK (
        EXISTS (
            SELECT 1
            FROM ext_mem_pg_tx__events e
            WHERE e.event_id = ext_mem_pg_tx__segments.event_id
              AND e.tenant_scope = NULLIF(current_setting('app.tenant_scope', true), '')
        )
    );

-- 3) 租户级快权重快照元数据表: 强制按 app.tenant_scope 隔离读写
ALTER TABLE ext_mem_pg_tx__fast_weight_snapshots ENABLE ROW LEVEL SECURITY;
ALTER TABLE ext_mem_pg_tx__fast_weight_snapshots FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS p_ext_mem_pg_tx_fw_snapshots_tenant_isolation ON ext_mem_pg_tx__fast_weight_snapshots;
CREATE POLICY p_ext_mem_pg_tx_fw_snapshots_tenant_isolation
    ON ext_mem_pg_tx__fast_weight_snapshots
    USING (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''))
    WITH CHECK (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''));

-- 4) 空闲睡眠整理与神经压缩作业表: 强制按 app.tenant_scope 隔离读写
ALTER TABLE ext_mem_pg_tx__compaction_jobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE ext_mem_pg_tx__compaction_jobs FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS p_ext_mem_pg_tx_compaction_jobs_tenant_isolation ON ext_mem_pg_tx__compaction_jobs;
CREATE POLICY p_ext_mem_pg_tx_compaction_jobs_tenant_isolation
    ON ext_mem_pg_tx__compaction_jobs
    USING (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''))
    WITH CHECK (tenant_scope = NULLIF(current_setting('app.tenant_scope', true), ''));

-- 5) PG 15+ 兼容逻辑视图防绕过: 强制按调用方身份触发底层表 RLS
ALTER VIEW agent_memory_events SET (security_invoker = true);
ALTER VIEW agent_memory_segments SET (security_invoker = true);
ALTER VIEW fast_weight_snapshots SET (security_invoker = true);
ALTER VIEW compaction_jobs SET (security_invoker = true);

COMMIT;
