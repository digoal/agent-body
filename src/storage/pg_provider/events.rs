use anyhow::{bail, Context, Result};
use postgres::{Client, GenericClient, Row};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord};

use super::PgStorageProvider;
use crate::storage::EventLogStore;

fn normalized_event(stream: &str, event: &KernelEventRecord) -> KernelEventRecord {
    let mut event = event.clone();
    if event.stream.is_empty() {
        event.stream = stream.to_string();
    }
    event
}

fn insert_event<T: GenericClient>(
    client: &mut T,
    event: &KernelEventRecord,
    ignore_conflict: bool,
) -> Result<u64> {
    event.validate().map_err(anyhow::Error::msg)?;
    let payload = serde_json::to_value(&event.payload)?;
    let action_json = event
        .action
        .as_ref()
        .map(serde_json::to_value)
        .transpose()?;
    let action_id = event.action.as_ref().map(|action| action.action_id.as_str());
    let conflict = if ignore_conflict {
        "ON CONFLICT (event_id) DO NOTHING"
    } else {
        ""
    };
    client
        .execute(
            &format!(
                "INSERT INTO kernel_event_log (
                    event_id, stream, event_type, source_ext, entity_id, occurred_at,
                    payload_json, evidence_sha256, action_id, action_json, schema_version
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) {conflict}"
            ),
            &[
                &event.event_id,
                &event.stream,
                &event.event_type,
                &event.source_ext,
                &event.entity_id,
                &event.occurred_at,
                &payload,
                &event.evidence_sha256,
                &action_id,
                &action_json,
                &(event.schema_version as i32),
            ],
        )
        .context("写入 PostgreSQL 规范事件失败")
}

fn map_event_row(row: &Row) -> Result<KernelEventRecord> {
    let action_json: Option<serde_json::Value> = row.get(9);
    let action = action_json
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| anyhow::anyhow!("解析 PostgreSQL 规范事件 action 失败: {}", e))?;
    let event = KernelEventRecord {
        schema_version: row.get::<_, i32>(10) as u32,
        event_id: row.get::<_, String>(0),
        stream: row.get::<_, String>(1),
        event_type: row.get::<_, String>(2),
        source_ext: row.get::<_, String>(3),
        entity_id: row.get::<_, Option<String>>(4),
        occurred_at: row.get::<_, String>(5),
        payload: row.get::<_, serde_json::Value>(6),
        evidence_sha256: row.get::<_, String>(7),
        action,
    };
    event.validate().map_err(anyhow::Error::msg)?;
    Ok(event)
}

fn get_event(client: &mut Client, event_id: &str) -> Result<Option<KernelEventRecord>> {
    let rows = client.query(
        "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                payload_json, evidence_sha256, action_id, action_json, schema_version
         FROM kernel_event_log WHERE event_id = $1",
        &[&event_id],
    )?;
    Ok(rows.first().map(map_event_row).transpose()?)
}

impl EventLogStore for PgStorageProvider {
    fn event_append(&self, stream: &str, event: &KernelEventRecord) -> Result<()> {
        event.validate().map_err(anyhow::Error::msg)?;
        let mut client = self.lock_client()?;
        let event = normalized_event(stream, event);
        let inserted = insert_event(&mut *client, &event, true)?;
        if inserted == 0 {
            let existing = get_event(&mut *client, &event.event_id)?
                .ok_or_else(|| anyhow::anyhow!("规范事件写入冲突且无法读取: {}", event.event_id))?;
            if existing != event {
                bail!("规范事件 event_id 内容冲突: {}", event.event_id);
            }
        }
        Ok(())
    }

    fn event_get(&self, event_id: &str) -> Result<Option<KernelEventRecord>> {
        let mut client = self.lock_client()?;
        get_event(&mut *client, event_id)
    }

    fn event_query(&self, filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
        let mut client = self.lock_client()?;
        let limit = filter.limit.min(i32::MAX as usize) as i32;
        let rows = client.query(
            "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                    payload_json, evidence_sha256, action_id, action_json, schema_version
             FROM kernel_event_log
             WHERE ($1::text IS NULL OR stream = $1)
               AND ($2::text IS NULL OR event_type = $2)
               AND ($3::text IS NULL OR source_ext = $3)
               AND ($4::text IS NULL OR action_id = $4)
               AND ($5::text IS NULL OR occurred_at >= $5)
               AND ($6::text IS NULL OR occurred_at <= $6)
             ORDER BY epoch_seq ASC
             LIMIT CASE WHEN $7 > 0 THEN $7 ELSE NULL END",
            &[
                &filter.stream.as_deref(),
                &filter.event_type.as_deref(),
                &filter.source_ext.as_deref(),
                &filter.action_id.as_deref(),
                &filter.since_iso.as_deref(),
                &filter.until_iso.as_deref(),
                &limit,
            ],
        )?;
        rows.iter().map(map_event_row).collect()
    }

    fn event_prune_before(&self, stream: &str, before_iso: &str) -> Result<usize> {
        let mut client = self.lock_client()?;
        Ok(client.execute(
            "DELETE FROM kernel_event_log WHERE stream = $1 AND occurred_at < $2",
            &[&stream, &before_iso],
        )? as usize)
    }

    fn event_replace_stream(
        &self,
        stream: &str,
        source_ext: &str,
        events: &[KernelEventRecord],
    ) -> Result<usize> {
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        tx.execute(
            "DELETE FROM kernel_event_log WHERE stream = $1 AND source_ext = $2",
            &[&stream, &source_ext],
        )?;
        for event in events {
            if !event.stream.is_empty() && event.stream != stream {
                bail!("规范事件 stream 与替换目标不一致: {}", event.event_id);
            }
            if event.source_ext != source_ext {
                bail!("规范事件 source_ext 与替换目标不一致: {}", event.event_id);
            }
            insert_event(&mut tx, &normalized_event(stream, event), false)?;
        }
        tx.commit()?;
        Ok(events.len())
    }
}
