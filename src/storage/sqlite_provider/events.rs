use anyhow::{bail, Context, Result};
use rusqlite::{params, types::Type, Connection, OptionalExtension, ToSql};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord};

use super::SqliteStorageProvider;
use crate::storage::EventLogStore;

fn normalized_event(stream: &str, event: &KernelEventRecord) -> KernelEventRecord {
    let mut event = event.clone();
    if event.stream.is_empty() {
        event.stream = stream.to_string();
    }
    event
}

fn insert_event(
    conn: &Connection,
    event: &KernelEventRecord,
    ignore_conflict: bool,
) -> Result<usize> {
    event.validate().map_err(anyhow::Error::msg)?;
    let payload_json = serde_json::to_string(&event.payload)?;
    let action_json = event
        .action
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let action_id = event.action.as_ref().map(|action| action.action_id.as_str());
    let verb = if ignore_conflict {
        "INSERT OR IGNORE"
    } else {
        "INSERT"
    };
    conn.execute(
        &format!(
            "{verb} INTO kernel_event_log (
                event_id, stream, event_type, source_ext, entity_id, occurred_at,
                payload_json, evidence_sha256, action_id, action_json, schema_version
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        ),
        params![
            event.event_id,
            event.stream,
            event.event_type,
            event.source_ext,
            event.entity_id,
            event.occurred_at,
            payload_json,
            event.evidence_sha256,
            action_id,
            action_json,
            event.schema_version
        ],
    )
    .context("写入 SQLite 规范事件失败")
}

fn map_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<KernelEventRecord> {
    let payload_raw: String = row.get(6)?;
    let payload = serde_json::from_str(&payload_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, Type::Text, Box::new(e))
    })?;
    let action_raw: Option<String> = row.get(9)?;
    let action = action_raw
        .map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(9, Type::Text, Box::new(e)))
        })
        .transpose()?;
    let schema_version: u32 = row.get(10)?;
    if schema_version != agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION {
        return Err(rusqlite::Error::FromSqlConversionFailure(
            10,
            Type::Integer,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unsupported schema_version: {}", schema_version),
            )),
        ));
    }
    Ok(KernelEventRecord {
        schema_version,
        event_id: row.get(0)?,
        stream: row.get(1)?,
        event_type: row.get(2)?,
        source_ext: row.get(3)?,
        entity_id: row.get(4)?,
        occurred_at: row.get(5)?,
        payload,
        evidence_sha256: row.get(7)?,
        action,
    })
}

fn build_sqlite_event_query_sql(filter: &EventQueryFilter) -> (String, Vec<Box<dyn ToSql>>) {
    let mut sql = String::from(
        "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                payload_json, evidence_sha256, action_id, action_json, schema_version
         FROM kernel_event_log",
    );
    let mut conditions: Vec<String> = Vec::new();
    let mut dyn_params: Vec<Box<dyn ToSql>> = Vec::new();
    let since_wide = filter
        .since_iso
        .as_deref()
        .map(crate::storage::event_archive::widened_rfc3339_lower_bound);
    let until_wide = filter
        .until_iso
        .as_deref()
        .map(crate::storage::event_archive::widened_rfc3339_upper_bound);
    let has_time_bound = since_wide.is_some() || until_wide.is_some();
    let predicates = [
        ("stream =", filter.stream.as_deref()),
        ("event_type =", filter.event_type.as_deref()),
        ("source_ext =", filter.source_ext.as_deref()),
        ("action_id =", filter.action_id.as_deref()),
        ("occurred_at >=", since_wide.as_deref()),
        ("occurred_at <=", until_wide.as_deref()),
    ];
    for (expr, val) in predicates {
        if let Some(v) = val {
            dyn_params.push(Box::new(v.to_string()));
            conditions.push(format!("{} ?{}", expr, dyn_params.len()));
        }
    }
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY epoch_seq ASC");
    if filter.limit > 0 && !has_time_bound {
        let limit = filter.limit.min(i64::MAX as usize) as i64;
        dyn_params.push(Box::new(limit));
        sql.push_str(&format!(" LIMIT ?{}", dyn_params.len()));
    }
    (sql, dyn_params)
}

fn get_event(conn: &Connection, event_id: &str) -> Result<Option<KernelEventRecord>> {
    conn.query_row(
        "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                payload_json, evidence_sha256, action_id, action_json, schema_version
         FROM kernel_event_log WHERE event_id = ?1",
        [event_id],
        map_event_row,
    )
    .optional()
    .context("读取 SQLite 规范事件失败")
}

impl EventLogStore for SqliteStorageProvider {
    fn event_append(&self, stream: &str, event: &KernelEventRecord) -> Result<()> {
        event.validate().map_err(anyhow::Error::msg)?;
        let conn = self.lock_conn()?;
        let event = normalized_event(stream, event);
        let inserted = insert_event(&conn, &event, true)?;
        if inserted == 0 {
            let existing = get_event(&conn, &event.event_id)?
                .ok_or_else(|| anyhow::anyhow!("规范事件写入冲突且无法读取: {}", event.event_id))?;
            if existing != event {
                bail!("规范事件 event_id 内容冲突: {}", event.event_id);
            }
        }
        Ok(())
    }

    fn event_get(&self, event_id: &str) -> Result<Option<KernelEventRecord>> {
        let conn = self.lock_conn()?;
        get_event(&conn, event_id)
    }

    fn event_query(&self, filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
        let conn = self.lock_conn()?;
        let (sql, dyn_params) = build_sqlite_event_query_sql(filter);
        let refs: Vec<&dyn ToSql> = dyn_params.iter().map(|b| b.as_ref()).collect();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(refs.as_slice(), map_event_row)?;
        let mut out = Vec::new();
        for row in rows {
            let ev = row?;
            if let Some(since) = filter.since_iso.as_deref() {
                if crate::storage::event_archive::compare_rfc3339_or_str(&ev.occurred_at, since)
                    .is_lt()
                {
                    continue;
                }
            }
            if let Some(until) = filter.until_iso.as_deref() {
                if crate::storage::event_archive::compare_rfc3339_or_str(&ev.occurred_at, until)
                    .is_gt()
                {
                    continue;
                }
            }
            out.push(ev);
            if filter.limit > 0 && out.len() >= filter.limit {
                break;
            }
        }
        Ok(out)
    }

    fn event_prune_before(&self, stream: &str, before_iso: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let upper = crate::storage::event_archive::widened_rfc3339_upper_bound(before_iso);
        let candidate_ids: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT event_id, occurred_at FROM kernel_event_log WHERE stream = ?1 AND occurred_at <= ?2",
            )?;
            let rows = stmt.query_map(params![stream, upper], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut ids = Vec::new();
            for row in rows {
                let (id, occurred_at) = row?;
                if crate::storage::event_archive::compare_rfc3339_or_str(&occurred_at, before_iso)
                    .is_lt()
                {
                    ids.push(id);
                }
            }
            ids
        };
        if candidate_ids.is_empty() {
            return Ok(0);
        }
        let tx = conn.unchecked_transaction()?;
        let mut deleted = 0usize;
        {
            let mut del = tx.prepare("DELETE FROM kernel_event_log WHERE event_id = ?1")?;
            for id in &candidate_ids {
                deleted += del.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(deleted)
    }

    fn event_replace_stream(
        &self,
        stream: &str,
        source_ext: &str,
        events: &[KernelEventRecord],
    ) -> Result<usize> {
        let conn = self.lock_conn()?;
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM kernel_event_log WHERE stream = ?1 AND source_ext = ?2",
            params![stream, source_ext],
        )?;
        for event in events {
            if !event.stream.is_empty() && event.stream != stream {
                bail!("规范事件 stream 与替换目标不一致: {}", event.event_id);
            }
            if event.source_ext != source_ext {
                bail!("规范事件 source_ext 与替换目标不一致: {}", event.event_id);
            }
            insert_event(&tx, &normalized_event(stream, event), false)?;
        }
        tx.commit()?;
        Ok(events.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{ActionEnvelope, KERNEL_EVENT_SCHEMA_VERSION};

    fn make_event(
        event_id: &str,
        stream: &str,
        event_type: &str,
        source_ext: &str,
        occurred_at: &str,
        action_id: Option<&str>,
    ) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: event_id.to_string(),
            stream: stream.to_string(),
            event_type: event_type.to_string(),
            source_ext: source_ext.to_string(),
            entity_id: Some("ent-1".to_string()),
            occurred_at: occurred_at.to_string(),
            payload: serde_json::json!({"ok": true}),
            evidence_sha256: "0000000000000000000000000000000000000000000000000000000000000000"
                .to_string(),
            action: action_id.map(|id| {
                let mut env = ActionEnvelope::new("tr-test", "hook.pre");
                env.action_id = id.to_string();
                env
            }),
        }
    }

    #[test]
    fn test_event_query_uses_stream_time_index_and_filters_accurately() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open_in_memory");

        let events = [
            make_event(
                "ev-1",
                "coordination",
                "coordination.lock.acquired",
                "core",
                "2026-12-10T01:00:00Z",
                Some("act-1"),
            ),
            make_event(
                "ev-2",
                "coordination",
                "coordination.lock.released",
                "core",
                "2026-12-10T02:00:00Z",
                Some("act-2"),
            ),
            make_event(
                "ev-3",
                "coordination",
                "coordination.lock.acquired",
                "ext-b",
                "2026-12-10T03:00:00Z",
                Some("act-1"),
            ),
            make_event(
                "ev-4",
                "audit",
                "audit.hook",
                "core",
                "2026-12-10T04:00:00Z",
                None,
            ),
        ];
        for ev in &events {
            provider.event_append(&ev.stream, ev).expect("append");
        }

        // 1. 验证 stream + since_iso 走复合索引 idx_kernel_event_log_stream_time，而非全表 SCAN
        let index_filter = EventQueryFilter {
            stream: Some("coordination".to_string()),
            since_iso: Some("2026-12-10T01:30:00Z".to_string()),
            ..Default::default()
        };
        let (sql, dyn_params) = build_sqlite_event_query_sql(&index_filter);
        let plan_details: Vec<String> = {
            let conn = provider.lock_conn().expect("lock_conn");
            let refs: Vec<&dyn ToSql> = dyn_params.iter().map(|b| b.as_ref()).collect();
            let mut stmt = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {}", sql))
                .expect("prepare explain");
            let rows = stmt
                .query_map(refs.as_slice(), |row| row.get::<_, String>(3))
                .expect("query plan");
            rows.collect::<rusqlite::Result<Vec<_>>>().expect("collect")
        };
        let joined = plan_details.join(" | ");
        assert!(
            joined.contains("idx_kernel_event_log_stream_time"),
            "expected idx_kernel_event_log_stream_time in plan, got: {}",
            joined
        );
        assert!(
            !joined.contains("SCAN kernel_event_log"),
            "unexpected full table scan in plan: {}",
            joined
        );

        // 2. 验证过滤组合与 limit 0 vs >0
        let all_coord = provider
            .event_query(&EventQueryFilter {
                stream: Some("coordination".to_string()),
                ..Default::default()
            })
            .expect("all_coord");
        assert_eq!(all_coord.len(), 3);

        let limited = provider
            .event_query(&EventQueryFilter {
                stream: Some("coordination".to_string()),
                limit: 2,
                ..Default::default()
            })
            .expect("limited");
        assert_eq!(
            limited.iter().map(|e| e.event_id.as_str()).collect::<Vec<_>>(),
            vec!["ev-1", "ev-2"]
        );

        let multi = provider
            .event_query(&EventQueryFilter {
                stream: Some("coordination".to_string()),
                event_type: Some("coordination.lock.acquired".to_string()),
                source_ext: Some("ext-b".to_string()),
                action_id: Some("act-1".to_string()),
                since_iso: Some("2026-12-10T01:00:00Z".to_string()),
                until_iso: Some("2026-12-10T03:30:00Z".to_string()),
                limit: 0,
            })
            .expect("multi");
        assert_eq!(multi.len(), 1);
        assert_eq!(multi[0].event_id, "ev-3");
    }

    #[test]
    fn test_aud012_event_query_and_prune_respect_rfc3339_offsets_and_fractionals() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        // 2026-12-10T01:00:00+08:00 == 2026-12-09T17:00:00Z
        let ev_tz = make_event(
            "ev-tz",
            "audit",
            "audit.hook",
            "core",
            "2026-12-10T01:00:00+08:00",
            None,
        );
        // 2026-12-09T18:00:00.500Z
        let ev_frac = make_event(
            "ev-frac",
            "audit",
            "audit.hook",
            "core",
            "2026-12-09T18:00:00.500Z",
            None,
        );
        let ev_late = make_event(
            "ev-late",
            "audit",
            "audit.hook",
            "core",
            "2026-12-09T19:00:00Z",
            None,
        );
        for ev in [&ev_tz, &ev_frac, &ev_late] {
            provider.event_append("audit", ev).expect("append");
        }
        // Query with UTC bounds that only match ev_frac (NOT ev_tz, NOT ev_late)
        let res = provider
            .event_query(&EventQueryFilter {
                stream: Some("audit".to_string()),
                since_iso: Some("2026-12-09T17:30:00Z".to_string()),
                until_iso: Some("2026-12-09T18:30:00Z".to_string()),
                limit: 1,
                ..Default::default()
            })
            .expect("query");
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].event_id, "ev-frac");

        // Prune before 2026-12-09T17:30:00Z must remove ev_tz (17:00Z) even though its string starts with 2026-12-10
        let pruned = provider
            .event_prune_before("audit", "2026-12-09T17:30:00Z")
            .expect("prune");
        assert_eq!(pruned, 1);
        assert!(provider.event_get("ev-tz").expect("get tz").is_none());
        assert!(provider.event_get("ev-frac").expect("get frac").is_some());
    }
}
