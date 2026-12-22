use super::DuckDbStorageProvider;
use anyhow::{Result};
use duckdb::params;
use crate::storage::models::*;

impl DuckDbStorageProvider {
    pub(super) fn impl_insert_coordination_lock(&self, lock: &CoordinationLock) -> Result<bool> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<bool> = (|| {
            // 1. 清理该资源已过期的锁
            conn.execute(
                "DELETE FROM coordination_locks
                 WHERE resource_type = ?1 AND resource_id = ?2
                   AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) <= try_cast(?3 AS TIMESTAMPTZ), expires_at <= ?3)",
                params![lock.resource_type, lock.resource_id, now],
            )?;

            // 2. 检查有效冲突
            let mut stmt = conn.prepare(
                "SELECT lock_id, scope, holder_agent, metadata FROM coordination_locks
                 WHERE resource_type = ?1 AND resource_id = ?2
                   AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?3 AS TIMESTAMPTZ), expires_at > ?3)"
            )?;
            let mut rows = stmt.query(params![lock.resource_type, lock.resource_id, now])?;

            let mut same_owner_old_ids: Vec<String> = Vec::new();
            while let Some(row) = rows.next()? {
                let existing_lock_id: String = row.get(0)?;
                let existing_scope: String = row.get(1)?;
                let existing_holder: String = row.get(2)?;
                let existing_meta_raw: Option<String> = row.get(3)?;
                let existing_meta = existing_meta_raw
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());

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
            drop(rows);
            drop(stmt);
            for old_id in &same_owner_old_ids {
                conn.execute(
                    "DELETE FROM coordination_locks WHERE lock_id = ?1",
                    params![old_id],
                )?;
            }

            if matches!(lock.resource_type.as_str(), "file" | "directory") {
                let mut hierarchy_stmt = conn.prepare(
                    "SELECT resource_type, resource_id, holder_agent, scope, metadata FROM coordination_locks
                     WHERE resource_type IN ('file', 'directory')
                       AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?1 AS TIMESTAMPTZ), expires_at > ?1)",
                )?;
                let mut hierarchy_rows = hierarchy_stmt.query(params![now])?;
                while let Some(row) = hierarchy_rows.next()? {
                    let existing_type: String = row.get(0)?;
                    let existing_path: String = row.get(1)?;
                    let existing_holder: String = row.get(2)?;
                    let existing_scope: String = row.get(3)?;
                    let existing_meta_raw: Option<String> = row.get(4)?;
                    let existing_meta = existing_meta_raw
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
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
            let existing_by_id: Option<(String, String, String, Option<String>, bool)> = conn
                .query_row(
                    "SELECT resource_type, resource_id, holder_agent, metadata,
                            COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?2 AS TIMESTAMPTZ), expires_at > ?2)
                     FROM coordination_locks WHERE lock_id = ?1",
                    params![lock.lock_id, now],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .ok();
            if let Some((ex_rt, ex_rid, ex_holder, ex_meta_raw, is_active)) = existing_by_id {
                if is_active {
                    let ex_meta = ex_meta_raw
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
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
                    conn.execute(
                        "DELETE FROM coordination_locks WHERE lock_id = ?1",
                        params![lock.lock_id],
                    )?;
                }
            }

            // 4. 插入新锁
            let metadata_str = lock
                .metadata
                .as_ref()
                .map(|m| serde_json::to_string(m).unwrap_or_else(|_| "{}".to_string()))
                .unwrap_or_else(|| "{}".to_string());

            let pid_i64 = lock.holder_pid.map(|p| p as i64);

            conn.execute(
                "INSERT INTO coordination_locks (lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(lock_id) DO UPDATE SET
                    expires_at = excluded.expires_at,
                    metadata = excluded.metadata,
                    scope = excluded.scope,
                    holder_pid = excluded.holder_pid",
                params![
                    lock.lock_id,
                    lock.resource_type,
                    lock.resource_id,
                    lock.scope,
                    lock.holder_agent,
                    pid_i64,
                    lock.acquired_at,
                    lock.expires_at,
                    metadata_str,
                ],
            )?;
            Ok(true)
        })();
        match res {
            Ok(true) => {
                conn.execute_batch("COMMIT;")?;
                Ok(true)
            }
            Ok(false) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] insert_coordination_lock conflict ROLLBACK 失败: {}", rb);
                }
                Ok(false)
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] insert_coordination_lock err ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }


    pub(super) fn impl_delete_coordination_lock(&self, lock_id: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM coordination_locks WHERE lock_id = ?1", params![lock_id])?;
        Ok(affected > 0)
    }

    pub(super) fn impl_update_coordination_lock_metadata(
        &self,
        lock_id: &str,
        metadata: &serde_json::Value,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let meta_str = serde_json::to_string(metadata)?;
        let affected = conn.execute(
            "UPDATE coordination_locks SET metadata = ?1 WHERE lock_id = ?2",
            params![meta_str, lock_id],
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
        let conn = self.lock_conn()?;
        let meta_str = metadata.map(serde_json::to_string).transpose()?;
        let now = chrono::Utc::now().to_rfc3339();
        let affected = conn.execute(
            "UPDATE coordination_locks SET expires_at = ?1, metadata = COALESCE(?2, metadata)
             WHERE lock_id = ?3 AND holder_agent = ?4
               AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?5 AS TIMESTAMPTZ), expires_at > ?5)",
            params![expires_at, meta_str, lock_id, holder_agent, now],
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
        let conn = self.lock_conn()?;
        let meta_str = metadata.map(serde_json::to_string).transpose()?;
        let now = chrono::Utc::now().to_rfc3339();
        let affected = match expected_session_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => conn.execute(
                "UPDATE coordination_locks SET expires_at = ?1, metadata = COALESCE(?2, metadata)
                 WHERE lock_id = ?3 AND holder_agent = ?4
                   AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?5 AS TIMESTAMPTZ), expires_at > ?5)
                   AND json_extract_string(metadata, '$.session_id') = ?6",
                params![expires_at, meta_str, lock_id, holder_agent, now, sid],
            )?,
            None => conn.execute(
                "UPDATE coordination_locks SET expires_at = ?1, metadata = COALESCE(?2, metadata)
                 WHERE lock_id = ?3 AND holder_agent = ?4
                   AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?5 AS TIMESTAMPTZ), expires_at > ?5)
                   AND COALESCE(json_extract_string(metadata, '$.session_id'), '') = ''",
                params![expires_at, meta_str, lock_id, holder_agent, now],
            )?,
        };
        Ok(affected > 0)
    }

    pub(super) fn impl_delete_coordination_lock_if_holder(
        &self,
        lock_id: &str,
        holder_agent: &str,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM coordination_locks WHERE lock_id = ?1 AND holder_agent = ?2",
            params![lock_id, holder_agent],
        )?;
        Ok(affected > 0)
    }

    pub(super) fn impl_delete_coordination_lock_if_holder_and_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = match expected_session_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => conn.execute(
                "DELETE FROM coordination_locks
                 WHERE lock_id = ?1 AND holder_agent = ?2
                   AND json_extract_string(metadata, '$.session_id') = ?3",
                params![lock_id, holder_agent, sid],
            )?,
            None => conn.execute(
                "DELETE FROM coordination_locks
                 WHERE lock_id = ?1 AND holder_agent = ?2
                   AND COALESCE(json_extract_string(metadata, '$.session_id'), '') = ''",
                params![lock_id, holder_agent],
            )?,
        };
        Ok(affected > 0)
    }


    pub(super) fn impl_get_coordination_lock(&self, resource_type: &str, resource_id: &str) -> Result<Option<CoordinationLock>> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let mut stmt = conn.prepare(
            "SELECT lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata
             FROM coordination_locks
             WHERE resource_type = ?1 AND resource_id = ?2
               AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?3 AS TIMESTAMPTZ), expires_at > ?3)
             ORDER BY acquired_at DESC LIMIT 1"
        )?;
        let mut rows = stmt.query(params![resource_type, resource_id, now])?;
        if let Some(row) = rows.next()? {
            let meta_str: String = row.get(8)?;
            let metadata = serde_json::from_str(&meta_str).ok();
            let pid_i64: Option<i64> = row.get(5)?;
            Ok(Some(CoordinationLock {
                lock_id: row.get(0)?,
                resource_type: row.get(1)?,
                resource_id: row.get(2)?,
                scope: row.get(3)?,
                holder_agent: row.get(4)?,
                holder_pid: pid_i64.map(|p| p as u32),
                acquired_at: row.get(6)?,
                expires_at: row.get(7)?,
                metadata,
            }))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_list_coordination_locks(&self, resource_type: Option<&str>) -> Result<Vec<CoordinationLock>> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let sql = match resource_type {
            Some(_) => "SELECT lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata
                        FROM coordination_locks
                        WHERE resource_type = ?1
                          AND COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?2 AS TIMESTAMPTZ), expires_at > ?2)
                        ORDER BY acquired_at DESC",
            None => "SELECT lock_id, resource_type, resource_id, scope, holder_agent, holder_pid, acquired_at, expires_at, metadata
                     FROM coordination_locks
                     WHERE COALESCE(try_cast(expires_at AS TIMESTAMPTZ) > try_cast(?1 AS TIMESTAMPTZ), expires_at > ?1)
                     ORDER BY acquired_at DESC",
        };
        let mut stmt = conn.prepare(sql)?;
        let mut rows = match resource_type {
            Some(rt) => stmt.query(params![rt, now])?,
            None => stmt.query(params![now])?,
        };

        let mut list = Vec::new();
        while let Some(row) = rows.next()? {
            let meta_str: String = row.get(8)?;
            let metadata = serde_json::from_str(&meta_str).ok();
            let pid_i64: Option<i64> = row.get(5)?;
            list.push(CoordinationLock {
                lock_id: row.get(0)?,
                resource_type: row.get(1)?,
                resource_id: row.get(2)?,
                scope: row.get(3)?,
                holder_agent: row.get(4)?,
                holder_pid: pid_i64.map(|p| p as u32),
                acquired_at: row.get(6)?,
                expires_at: row.get(7)?,
                metadata,
            });
        }
        Ok(list)
    }


    pub(super) fn impl_gc_expired_coordination_locks(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let count = conn.execute(
            "DELETE FROM coordination_locks
             WHERE COALESCE(try_cast(expires_at AS TIMESTAMPTZ) <= try_cast(?1 AS TIMESTAMPTZ), expires_at <= ?1)",
            params![now],
        )?;
        Ok(count)
    }


    pub(super) fn impl_count_expired_coordination_locks(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM coordination_locks
             WHERE COALESCE(try_cast(expires_at AS TIMESTAMPTZ) <= try_cast(?1 AS TIMESTAMPTZ), expires_at <= ?1)",
            params![now],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }


    pub(super) fn impl_enqueue_lock_wait(&self, entry: &LockWaitEntry) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO lock_wait_queue (wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                entry.wait_id, entry.resource_type, entry.resource_id, entry.scope,
                entry.waiting_agent, entry.priority, entry.enqueued_at, entry.timeout_at, entry.status
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_lock_wait_queue(&self, resource_type: Option<&str>, resource_id: Option<&str>) -> Result<Vec<LockWaitEntry>> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let mut res = Vec::new();
        match (resource_type, resource_id) {
            (Some(rt), Some(rid)) => {
                let mut stmt = conn.prepare(
                    "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                     FROM lock_wait_queue
                     WHERE resource_type = ?1 AND resource_id = ?2 AND status IN ('waiting','notified')
                       AND COALESCE(try_cast(timeout_at AS TIMESTAMPTZ) > try_cast(?3 AS TIMESTAMPTZ), timeout_at > ?3)
                     ORDER BY priority ASC, enqueued_at ASC"
                )?;
                let rows = stmt.query_map(params![rt, rid, now], Self::map_wait_row)?;
                for r in rows { res.push(r?); }
            }
            (Some(rt), None) => {
                let mut stmt = conn.prepare(
                    "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                     FROM lock_wait_queue
                     WHERE resource_type = ?1 AND status IN ('waiting','notified')
                       AND COALESCE(try_cast(timeout_at AS TIMESTAMPTZ) > try_cast(?2 AS TIMESTAMPTZ), timeout_at > ?2)
                     ORDER BY priority ASC, enqueued_at ASC"
                )?;
                let rows = stmt.query_map(params![rt, now], Self::map_wait_row)?;
                for r in rows { res.push(r?); }
            }
            _ => {
                let mut stmt = conn.prepare(
                    "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                     FROM lock_wait_queue
                     WHERE status IN ('waiting','notified')
                       AND COALESCE(try_cast(timeout_at AS TIMESTAMPTZ) > try_cast(?1 AS TIMESTAMPTZ), timeout_at > ?1)
                     ORDER BY priority ASC, enqueued_at ASC"
                )?;
                let rows = stmt.query_map(params![now], Self::map_wait_row)?;
                for r in rows { res.push(r?); }
            }
        }
        Ok(res)
    }


    pub(super) fn impl_pop_next_lock_waiter(&self, resource_type: &str, resource_id: &str) -> Result<Option<LockWaitEntry>> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<Option<LockWaitEntry>> = (|| {
            let mut stmt = conn.prepare(
                "SELECT wait_id, resource_type, resource_id, scope, waiting_agent, priority, enqueued_at, timeout_at, status
                 FROM lock_wait_queue
                 WHERE resource_type = ?1 AND resource_id = ?2 AND status = 'waiting'
                   AND COALESCE(try_cast(timeout_at AS TIMESTAMPTZ) > try_cast(?3 AS TIMESTAMPTZ), timeout_at > ?3)
                 ORDER BY priority ASC, enqueued_at ASC LIMIT 1"
            )?;
            let mut rows = stmt.query_map(params![resource_type, resource_id, now], Self::map_wait_row)?;
            if let Some(first) = rows.next() {
                let mut item = first?;
                drop(rows);
                drop(stmt);
                let affected = conn.execute(
                    "UPDATE lock_wait_queue SET status = 'notified' WHERE wait_id = ?1 AND status = 'waiting'",
                    params![item.wait_id],
                )?;
                if affected > 0 {
                    item.status = "notified".to_string();
                    Ok(Some(item))
                } else {
                    Ok(None)
                }
            } else {
                Ok(None)
            }
        })();
        match res {
            Ok(v) => {
                conn.execute_batch("COMMIT;")?;
                Ok(v)
            }
            Err(e) => {
                let _rb = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }


    pub(super) fn impl_update_lock_wait_status(&self, wait_id: &str, status: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE lock_wait_queue SET status = ?1 WHERE wait_id = ?2",
            params![status, wait_id],
        )?;
        Ok(affected > 0)
    }


    pub(super) fn impl_gc_expired_lock_waits(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now_dt = chrono::Utc::now();
        let now = now_dt.to_rfc3339();
        let affected = conn.execute(
            "UPDATE lock_wait_queue SET status = 'expired'
             WHERE status IN ('waiting','notified')
               AND COALESCE(try_cast(timeout_at AS TIMESTAMPTZ) <= try_cast(?1 AS TIMESTAMPTZ), timeout_at <= ?1)",
            params![now],
        )?;
        let cutoff = (now_dt - chrono::Duration::hours(24)).to_rfc3339();
        let _ = conn.execute(
            "DELETE FROM lock_wait_queue
             WHERE status IN ('expired','cancelled','granted')
               AND COALESCE(try_cast(COALESCE(timeout_at, enqueued_at) AS TIMESTAMPTZ) < try_cast(?1 AS TIMESTAMPTZ), COALESCE(timeout_at, enqueued_at) < ?1)",
            params![cutoff],
        );
        Ok(affected)
    }

    pub(super) fn impl_next_fencing_token(&self) -> Result<u64> {
        let conn = self.lock_conn()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS coordination_fencing_counter (
                id INTEGER PRIMARY KEY,
                last_token BIGINT NOT NULL
            );",
        )?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res = (|| -> Result<u64> {
            let existing: Option<i64> = {
                let mut stmt = conn.prepare(
                    "SELECT last_token FROM coordination_fencing_counter WHERE id = 1",
                )?;
                let mut rows = stmt.query([])?;
                match rows.next()? {
                    Some(r) => Some(r.get(0)?),
                    None => None,
                }
            };
            let next_val = if let Some(prev) = existing {
                let next = u64::try_from(prev.max(0)).unwrap_or(0).saturating_add(1).max(1);
                conn.execute(
                    "UPDATE coordination_fencing_counter SET last_token = ?1 WHERE id = 1",
                    params![i64::try_from(next).unwrap_or(i64::MAX)],
                )?;
                next
            } else {
                // 首次建表时同时扫描现存锁 metadata 与 kernel_event_log.payload_json 中的最大 fencing_token，
                // 避免锁 GC 之后计数器回退。
                let mut max_seen = 0u64;
                {
                    let mut stmt = conn.prepare(
                        "SELECT metadata FROM coordination_locks WHERE metadata IS NOT NULL",
                    )?;
                    let mut rows = stmt.query([])?;
                    while let Some(row) = rows.next()? {
                        let meta_opt: Option<String> = row.get(0)?;
                        if let Some(tok) = meta_opt
                            .as_deref()
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                            .and_then(|v| v.get("fencing_token").and_then(|x| x.as_u64()))
                        {
                            max_seen = max_seen.max(tok);
                        }
                    }
                }
                let has_event_log: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM information_schema.tables WHERE table_name = 'kernel_event_log'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if has_event_log > 0 {
                    let mut stmt = conn.prepare(
                        "SELECT payload_json FROM kernel_event_log
                         WHERE payload_json IS NOT NULL AND payload_json LIKE '%fencing_token%'",
                    )?;
                    let mut rows = stmt.query([])?;
                    while let Some(row) = rows.next()? {
                        let payload_opt: Option<String> = row.get(0)?;
                        if let Some(tok) = payload_opt
                            .as_deref()
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                            .and_then(|v| v.get("fencing_token").and_then(|x| x.as_u64()))
                        {
                            max_seen = max_seen.max(tok);
                        }
                    }
                }
                let next = max_seen.saturating_add(1).max(1);
                conn.execute(
                    "INSERT INTO coordination_fencing_counter (id, last_token) VALUES (1, ?1)",
                    params![i64::try_from(next).unwrap_or(i64::MAX)],
                )?;
                next
            };
            Ok(next_val)
        })();
        match res {
            Ok(v) => {
                conn.execute_batch("COMMIT;")?;
                Ok(v)
            }
            Err(e) => {
                let _rb = conn.execute_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

}

impl crate::storage::CoordinationStore for DuckDbStorageProvider {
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
