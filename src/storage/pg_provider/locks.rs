use super::PgStorageProvider;
use anyhow::{Result};
use crate::storage::models::*;

impl PgStorageProvider {
    pub(super) fn impl_insert_coordination_lock(&self, lock: &CoordinationLock) -> Result<bool> {
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        let now = chrono::Utc::now();
        if matches!(lock.resource_type.as_str(), "file" | "directory") {
            tx.query_one(
                "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                &[&"agent-body:filesystem-locks"],
            )?;
        }
        let resource_key = format!("{}:{}", lock.resource_type, lock.resource_id);
        tx.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
            &[&resource_key],
        )?;

        // 1. 先清理该资源上已过期的锁记录（统一按 timestamptz 瞬间对比，消除 RFC3339 'T' 与 NOW()::text ' ' 字典序偏差）
        tx.execute(
            "DELETE FROM coordination_locks
             WHERE resource_type = $1 AND resource_id = $2
               AND expires_at::timestamptz <= $3",
            &[&lock.resource_type, &lock.resource_id, &now],
        )?;

        // 2. 检查当前资源是否已被有效锁占用
        let rows = tx.query(
            "SELECT lock_id, scope, holder_agent, metadata FROM coordination_locks
             WHERE resource_type = $1 AND resource_id = $2
               AND expires_at::timestamptz > $3",
            &[&lock.resource_type, &lock.resource_id, &now],
        )?;

        let mut same_owner_old_ids: Vec<String> = Vec::new();
        for row in rows {
            let existing_lock_id: String = row.get(0);
            let existing_scope: String = row.get(1);
            let existing_holder: String = row.get(2);
            let existing_meta: Option<serde_json::Value> = row.get(3);

            if crate::storage::capabilities::lock_same_owner(
                &existing_holder,
                existing_meta.as_ref(),
                &lock.holder_agent,
                lock.metadata.as_ref(),
            ) {
                if existing_lock_id != lock.lock_id
                    && (existing_scope == "exclusive" || lock.scope == "exclusive")
                {
                    same_owner_old_ids.push(existing_lock_id);
                }
                continue;
            }

            if lock.scope == "exclusive" || existing_scope == "exclusive" {
                return Ok(false);
            }
        }
        for old_id in &same_owner_old_ids {
            tx.execute(
                "DELETE FROM coordination_locks WHERE lock_id = $1",
                &[old_id],
            )?;
        }

        if matches!(lock.resource_type.as_str(), "file" | "directory") {
            let hierarchy_rows = tx.query(
                "SELECT resource_type, resource_id, holder_agent, scope, metadata FROM coordination_locks
                 WHERE resource_type IN ('file', 'directory')
                   AND expires_at::timestamptz > $1",
                &[&now],
            )?;
            for row in hierarchy_rows {
                let existing_type: String = row.get(0);
                let existing_path: String = row.get(1);
                let existing_holder: String = row.get(2);
                let existing_scope: String = row.get(3);
                let existing_meta: Option<serde_json::Value> = row.get(4);
                if !crate::storage::capabilities::lock_same_owner(
                    &existing_holder,
                    existing_meta.as_ref(),
                    &lock.holder_agent,
                    lock.metadata.as_ref(),
                )
                    && (lock.scope == "exclusive" || existing_scope == "exclusive")
                    && crate::storage::capabilities::lock_paths_conflict(
                        &existing_type,
                        &existing_path,
                        &lock.resource_type,
                        &lock.resource_id,
                    )
                {
                    return Ok(false);
                }
            }
        }

        // 3. 防止复用他人活跃 lock_id 覆盖不同资源/持有者；过期同 lock_id 则先删再插。
        let existing_by_id = tx.query_opt(
            "SELECT resource_type, resource_id, holder_agent, metadata,
                    (expires_at::timestamptz > $2)
             FROM coordination_locks WHERE lock_id = $1",
            &[&lock.lock_id, &now],
        )?;
        if let Some(row) = existing_by_id {
            let ex_rt: String = row.get(0);
            let ex_rid: String = row.get(1);
            let ex_holder: String = row.get(2);
            let ex_meta: Option<serde_json::Value> = row.get(3);
            let is_active: bool = row.get(4);
            if is_active {
                if ex_rt != lock.resource_type
                    || ex_rid != lock.resource_id
                    || !crate::storage::capabilities::lock_same_owner(
                        &ex_holder,
                        ex_meta.as_ref(),
                        &lock.holder_agent,
                        lock.metadata.as_ref(),
                    )
                {
                    return Ok(false);
                }
            } else {
                tx.execute(
                    "DELETE FROM coordination_locks WHERE lock_id = $1",
                    &[&lock.lock_id],
                )?;
            }
        }

        // 4. 无冲突，插入新锁
        let metadata_val = lock.metadata.clone().unwrap_or(serde_json::json!({}));
        let pid_i32 = lock.holder_pid.map(|p| p as i32);

        tx.execute(
            "INSERT INTO coordination_locks (lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT(lock_id) DO UPDATE SET
                expires_at = EXCLUDED.expires_at,
                metadata = EXCLUDED.metadata,
                scope = EXCLUDED.scope,
                holder_pid = EXCLUDED.holder_pid",
            &[
                &lock.lock_id,
                &lock.resource_type,
                &lock.resource_id,
                &lock.scope,
                &lock.holder_agent,
                &pid_i32,
                &lock.acquired_at,
                &lock.expires_at,
                &metadata_val,
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }


    pub(super) fn impl_delete_coordination_lock(&self, lock_id: &str) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = client.execute("DELETE FROM coordination_locks WHERE lock_id = $1", &[&lock_id])?;
        Ok(affected > 0)
    }

    pub(super) fn impl_update_coordination_lock_metadata(
        &self,
        lock_id: &str,
        metadata: &serde_json::Value,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = client.execute(
            "UPDATE coordination_locks SET metadata = $1 WHERE lock_id = $2",
            &[&metadata, &lock_id],
        )?;
        Ok(affected > 0)
    }

    pub(super) fn impl_renew_coordination_lock(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expires_at: &str,
        metadata: Option<&serde_json::Value>,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = client.execute(
            "UPDATE coordination_locks SET expires_at = $1, metadata = COALESCE($2, metadata)
             WHERE lock_id = $3 AND holder_agent = $4 AND expires_at::timestamptz > NOW()",
            &[&expires_at, &metadata, &lock_id, &holder_agent],
        )?;
        Ok(affected > 0)
    }

    pub(super) fn impl_renew_coordination_lock_for_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
        expires_at: &str,
        metadata: Option<&serde_json::Value>,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = match expected_session_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => client.execute(
                "UPDATE coordination_locks SET expires_at = $1, metadata = COALESCE($2, metadata)
                 WHERE lock_id = $3 AND holder_agent = $4 AND expires_at::timestamptz > NOW()
                   AND metadata->>'session_id' = $5",
                &[&expires_at, &metadata, &lock_id, &holder_agent, &sid],
            )?,
            None => client.execute(
                "UPDATE coordination_locks SET expires_at = $1, metadata = COALESCE($2, metadata)
                 WHERE lock_id = $3 AND holder_agent = $4 AND expires_at::timestamptz > NOW()
                   AND COALESCE(metadata->>'session_id', '') = ''",
                &[&expires_at, &metadata, &lock_id, &holder_agent],
            )?,
        };
        Ok(affected > 0)
    }

    pub(super) fn impl_delete_coordination_lock_if_holder(
        &self,
        lock_id: &str,
        holder_agent: &str,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = client.execute(
            "DELETE FROM coordination_locks WHERE lock_id = $1 AND holder_agent = $2",
            &[&lock_id, &holder_agent],
        )?;
        Ok(affected > 0)
    }

    pub(super) fn impl_delete_coordination_lock_if_holder_and_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = match expected_session_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => client.execute(
                "DELETE FROM coordination_locks
                 WHERE lock_id = $1 AND holder_agent = $2
                   AND metadata->>'session_id' = $3",
                &[&lock_id, &holder_agent, &sid],
            )?,
            None => client.execute(
                "DELETE FROM coordination_locks
                 WHERE lock_id = $1 AND holder_agent = $2
                   AND COALESCE(metadata->>'session_id', '') = ''",
                &[&lock_id, &holder_agent],
            )?,
        };
        Ok(affected > 0)
    }


    pub(super) fn impl_get_coordination_lock(&self, resource_type: &str, resource_id: &str) -> Result<Option<CoordinationLock>> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let rows = client.query(
            "SELECT lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata
             FROM coordination_locks
             WHERE resource_type = $1 AND resource_id = $2
               AND expires_at::timestamptz > $3
             ORDER BY acquired_at DESC LIMIT 1",
            &[&resource_type, &resource_id, &now],
        )?;

        if let Some(row) = rows.into_iter().next() {
            let pid_i32: Option<i32> = row.get(5);
            Ok(Some(CoordinationLock {
                lock_id: row.get(0),
                resource_type: row.get(1),
                resource_id: row.get(2),
                scope: row.get(3),
                holder_agent: row.get(4),
                holder_pid: pid_i32.map(|p| p as u32),
                acquired_at: row.get(6),
                expires_at: row.get(7),
                metadata: row.get(8),
            }))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_list_coordination_locks(&self, resource_type: Option<&str>) -> Result<Vec<CoordinationLock>> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let rows = match resource_type {
            Some(rt) => client.query(
                "SELECT lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata
                 FROM coordination_locks
                 WHERE resource_type = $1 AND expires_at::timestamptz > $2
                 ORDER BY acquired_at DESC",
                &[&rt, &now],
            )?,
            None => client.query(
                "SELECT lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata
                 FROM coordination_locks
                 WHERE expires_at::timestamptz > $1
                 ORDER BY acquired_at DESC",
                &[&now],
            )?,
        };

        let mut list = Vec::new();
        for row in rows {
            let pid_i32: Option<i32> = row.get(5);
            list.push(CoordinationLock {
                lock_id: row.get(0),
                resource_type: row.get(1),
                resource_id: row.get(2),
                scope: row.get(3),
                holder_agent: row.get(4),
                holder_pid: pid_i32.map(|p| p as u32),
                acquired_at: row.get(6),
                expires_at: row.get(7),
                metadata: row.get(8),
            });
        }
        Ok(list)
    }


    pub(super) fn impl_gc_expired_coordination_locks(&self) -> Result<usize> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let affected = client.execute(
            "DELETE FROM coordination_locks WHERE expires_at::timestamptz <= $1",
            &[&now],
        )?;
        Ok(affected as usize)
    }


    pub(super) fn impl_count_expired_coordination_locks(&self) -> Result<usize> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let row = client.query_one(
            "SELECT COUNT(*) FROM coordination_locks WHERE expires_at::timestamptz <= $1",
            &[&now],
        )?;
        let count: i64 = row.get(0);
        Ok(count.max(0) as usize)
    }


    pub(super) fn impl_enqueue_lock_wait(&self, entry: &LockWaitEntry) -> Result<()> {
        let mut client = self.lock_client()?;
        client.execute(
            "INSERT INTO lock_wait_queue (wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (wait_id) DO UPDATE SET
                scope = EXCLUDED.scope,
                priority = EXCLUDED.priority,
                timeout_at = EXCLUDED.timeout_at,
                status = EXCLUDED.status",
            &[
                &entry.wait_id, &entry.resource_type, &entry.resource_id, &entry.scope,
                &entry.waiting_agent, &entry.priority, &entry.enqueued_at, &entry.timeout_at, &entry.status,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_lock_wait_queue(&self, resource_type: Option<&str>, resource_id: Option<&str>) -> Result<Vec<LockWaitEntry>> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let rows = match (resource_type, resource_id) {
            (Some(rt), Some(rid)) => client.query(
                "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                 FROM lock_wait_queue
                 WHERE resource_type = $1 AND resource_id = $2 AND status IN ('waiting','notified') AND timeout_at::timestamptz > $3
                 ORDER BY priority ASC, enqueued_at ASC",
                &[&rt, &rid, &now],
            )?,
            (Some(rt), None) => client.query(
                "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                 FROM lock_wait_queue
                 WHERE resource_type = $1 AND status IN ('waiting','notified') AND timeout_at::timestamptz > $2
                 ORDER BY priority ASC, enqueued_at ASC",
                &[&rt, &now],
            )?,
            _ => client.query(
                "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                 FROM lock_wait_queue
                 WHERE status IN ('waiting','notified') AND timeout_at::timestamptz > $1
                 ORDER BY priority ASC, enqueued_at ASC",
                &[&now],
            )?,
        };
        Ok(rows.into_iter().map(|r| Self::row_to_wait(&r)).collect())
    }


    pub(super) fn impl_pop_next_lock_waiter(&self, resource_type: &str, resource_id: &str) -> Result<Option<LockWaitEntry>> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let rows = client.query(
            "UPDATE lock_wait_queue
             SET status = 'notified'
             WHERE wait_id = (
                 SELECT wait_id
                 FROM lock_wait_queue
                 WHERE resource_type = $1 AND resource_id = $2 AND status = 'waiting' AND timeout_at::timestamptz > $3
                 ORDER BY priority ASC, enqueued_at ASC
                 LIMIT 1
                 FOR UPDATE SKIP LOCKED
             )
             RETURNING wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status",
            &[&resource_type, &resource_id, &now],
        )?;
        Ok(rows.into_iter().next().map(|r| Self::row_to_wait(&r)))
    }


    pub(super) fn impl_update_lock_wait_status(&self, wait_id: &str, status: &str) -> Result<bool> {
        let mut client = self.lock_client()?;
        let affected = client.execute(
            "UPDATE lock_wait_queue SET status = $1 WHERE wait_id = $2",
            &[&status, &wait_id],
        )?;
        Ok(affected > 0)
    }


    pub(super) fn impl_gc_expired_lock_waits(&self) -> Result<usize> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now();
        let affected = client.execute(
            "UPDATE lock_wait_queue SET status = 'expired' WHERE status IN ('waiting','notified') AND timeout_at::timestamptz <= $1",
            &[&now],
        )?;
        let cutoff = now - chrono::Duration::hours(24);
        let _ = client.execute(
            "DELETE FROM lock_wait_queue WHERE status IN ('expired','cancelled','granted') AND COALESCE(timeout_at, enqueued_at)::timestamptz < $1",
            &[&cutoff],
        );
        Ok(affected as usize)
    }

    pub(super) fn impl_next_fencing_token(&self) -> Result<u64> {
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        tx.batch_execute(
            "SELECT pg_advisory_xact_lock(hashtextextended('agent-body:fencing-token-seq', 0));
             CREATE SEQUENCE IF NOT EXISTS coordination_fencing_token_seq START 1;",
        )?;
        let row = tx.query_one("SELECT nextval('coordination_fencing_token_seq')", &[])?;
        let val: i64 = row.get(0);
        if val <= 1 {
            // 首次写入序列时扫描现存锁 metadata 与 kernel_event_log 中的最大 fencing_token，防止历史库令牌倒退
            let rows = tx.query(
                "SELECT metadata FROM coordination_locks WHERE metadata IS NOT NULL",
                &[],
            )?;
            let mut max_seen = 0i64;
            for r in rows {
                let meta_opt: Option<serde_json::Value> = r.get(0);
                if let Some(tok) = meta_opt
                    .as_ref()
                    .and_then(|v| v.get("fencing_token"))
                    .and_then(|x| x.as_u64())
                {
                    if let Ok(tok_i64) = i64::try_from(tok) {
                        max_seen = max_seen.max(tok_i64);
                    }
                }
            }
            if let Ok(Some(_)) = tx.query_one("SELECT to_regclass('kernel_event_log')::text", &[]).map(|r| r.get::<_, Option<String>>(0)) {
                if let Ok(ev_rows) = tx.query(
                    "SELECT payload_json FROM kernel_event_log WHERE payload_json IS NOT NULL",
                    &[],
                ) {
                    for r in ev_rows {
                        let p_val = r
                            .try_get::<_, Option<serde_json::Value>>(0)
                            .ok()
                            .flatten()
                            .or_else(|| {
                                r.try_get::<_, Option<String>>(0)
                                    .ok()
                                    .flatten()
                                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                            });
                        if let Some(tok) = p_val
                            .as_ref()
                            .and_then(|v| v.get("fencing_token"))
                            .and_then(|x| x.as_u64())
                        {
                            if let Ok(tok_i64) = i64::try_from(tok) {
                                max_seen = max_seen.max(tok_i64);
                            }
                        }
                    }
                }
            }
            if max_seen >= val {
                let target = max_seen.saturating_add(1);
                let next_row = tx.query_one(
                    "SELECT setval('coordination_fencing_token_seq', $1, true)",
                    &[&target],
                )?;
                let bumped: i64 = next_row.get(0);
                tx.commit()?;
                return Ok(u64::try_from(bumped).unwrap_or(1).max(1));
            }
        }
        tx.commit()?;
        Ok(u64::try_from(val).unwrap_or(1).max(1))
    }

}

impl crate::storage::CoordinationStore for PgStorageProvider {
    fn insert_coordination_lock(&self, lock: &CoordinationLock) -> Result<bool> {
        self.impl_insert_coordination_lock(lock)
    }

    fn delete_coordination_lock(&self, lock_id: &str) -> Result<bool> {
        self.impl_delete_coordination_lock(lock_id)
    }

    fn delete_coordination_lock_if_holder(
        &self,
        lock_id: &str,
        holder_agent: &str,
    ) -> Result<bool> {
        self.impl_delete_coordination_lock_if_holder(lock_id, holder_agent)
    }

    fn delete_coordination_lock_if_holder_and_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
    ) -> Result<bool> {
        self.impl_delete_coordination_lock_if_holder_and_session(
            lock_id,
            holder_agent,
            expected_session_id,
        )
    }

    fn get_coordination_lock(
        &self,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<Option<CoordinationLock>> {
        self.impl_get_coordination_lock(resource_type, resource_id)
    }

    fn list_coordination_locks(&self, resource_type: Option<&str>) -> Result<Vec<CoordinationLock>> {
        self.impl_list_coordination_locks(resource_type)
    }

    fn gc_expired_coordination_locks(&self) -> Result<usize> {
        self.impl_gc_expired_coordination_locks()
    }

    fn count_expired_coordination_locks(&self) -> Result<usize> {
        self.impl_count_expired_coordination_locks()
    }

    fn update_coordination_lock_metadata(
        &self,
        lock_id: &str,
        metadata: &serde_json::Value,
    ) -> Result<bool> {
        self.impl_update_coordination_lock_metadata(lock_id, metadata)
    }

    fn renew_coordination_lock(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expires_at: &str,
        metadata: Option<&serde_json::Value>,
    ) -> Result<bool> {
        self.impl_renew_coordination_lock(lock_id, holder_agent, expires_at, metadata)
    }

    fn renew_coordination_lock_for_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
        expires_at: &str,
        metadata: Option<&serde_json::Value>,
    ) -> Result<bool> {
        self.impl_renew_coordination_lock_for_session(
            lock_id,
            holder_agent,
            expected_session_id,
            expires_at,
            metadata,
        )
    }

    fn enqueue_lock_wait(&self, entry: &LockWaitEntry) -> Result<()> {
        self.impl_enqueue_lock_wait(entry)
    }

    fn list_lock_wait_queue(
        &self,
        resource_type: Option<&str>,
        resource_id: Option<&str>,
    ) -> Result<Vec<LockWaitEntry>> {
        self.impl_list_lock_wait_queue(resource_type, resource_id)
    }

    fn pop_next_lock_waiter(
        &self,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<Option<LockWaitEntry>> {
        self.impl_pop_next_lock_waiter(resource_type, resource_id)
    }

    fn update_lock_wait_status(&self, wait_id: &str, status: &str) -> Result<bool> {
        self.impl_update_lock_wait_status(wait_id, status)
    }

    fn gc_expired_lock_waits(&self) -> Result<usize> {
        self.impl_gc_expired_lock_waits()
    }

    fn next_fencing_token(&self) -> Result<u64> {
        self.impl_next_fencing_token()
    }
}
