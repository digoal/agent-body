use anyhow::{bail, Context, Result};
use rusqlite::{params, types::Type, Connection, OptionalExtension};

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
        let limit = filter.limit.min(i64::MAX as usize) as i64;
        let mut stmt = conn.prepare(
            "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                    payload_json, evidence_sha256, action_id, action_json, schema_version
             FROM kernel_event_log
             WHERE (?1 IS NULL OR stream = ?1)
               AND (?2 IS NULL OR event_type = ?2)
               AND (?3 IS NULL OR source_ext = ?3)
               AND (?4 IS NULL OR action_id = ?4)
               AND (?5 IS NULL OR occurred_at >= ?5)
               AND (?6 IS NULL OR occurred_at <= ?6)
             ORDER BY epoch_seq ASC
             LIMIT CASE WHEN ?7 > 0 THEN ?7 ELSE -1 END",
        )?;
        let rows = stmt.query_map(
            params![
                filter.stream.as_deref(),
                filter.event_type.as_deref(),
                filter.source_ext.as_deref(),
                filter.action_id.as_deref(),
                filter.since_iso.as_deref(),
                filter.until_iso.as_deref(),
                limit
            ],
            map_event_row,
        )?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(anyhow::Error::from)
    }

    fn event_prune_before(&self, stream: &str, before_iso: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        Ok(conn.execute(
            "DELETE FROM kernel_event_log WHERE stream = ?1 AND occurred_at < ?2",
            params![stream, before_iso],
        )?)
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
