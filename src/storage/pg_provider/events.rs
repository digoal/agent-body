use anyhow::{bail, Context, Result};
use postgres::{types::ToSql, Client, GenericClient, Row};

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
    rows.first().map(map_event_row).transpose()
}

impl EventLogStore for PgStorageProvider {
    fn event_append(&self, stream: &str, event: &KernelEventRecord) -> Result<()> {
        event.validate().map_err(anyhow::Error::msg)?;
        let mut client = self.lock_client()?;
        let event = normalized_event(stream, event);
        let inserted = insert_event(&mut *client, &event, true)?;
        if inserted == 0 {
            let existing = get_event(&mut client, &event.event_id)?
                .ok_or_else(|| anyhow::anyhow!("规范事件写入冲突且无法读取: {}", event.event_id))?;
            if existing != event {
                bail!("规范事件 event_id 内容冲突: {}", event.event_id);
            }
        }
        Ok(())
    }

    fn event_get(&self, event_id: &str) -> Result<Option<KernelEventRecord>> {
        let mut client = self.lock_client()?;
        get_event(&mut client, event_id)
    }

    fn event_query(&self, filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
        let mut client = self.lock_client()?;
        let mut sql = String::from(
            "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                    payload_json, evidence_sha256, action_id, action_json, schema_version
             FROM kernel_event_log",
        );
        let since_wide = filter
            .since_iso
            .as_deref()
            .map(crate::storage::event_archive::widened_rfc3339_lower_bound);
        let until_wide = filter
            .until_iso
            .as_deref()
            .map(crate::storage::event_archive::widened_rfc3339_upper_bound);
        let has_time_bound = since_wide.is_some() || until_wide.is_some();
        let mut conditions: Vec<String> = Vec::new();
        let mut param_refs: Vec<&(dyn ToSql + Sync)> = Vec::new();
        let predicates: [(&str, Option<&String>); 6] = [
            ("stream =", filter.stream.as_ref()),
            ("event_type =", filter.event_type.as_ref()),
            ("source_ext =", filter.source_ext.as_ref()),
            ("action_id =", filter.action_id.as_ref()),
            ("occurred_at >=", since_wide.as_ref()),
            ("occurred_at <=", until_wide.as_ref()),
        ];
        for (expr, val) in predicates {
            if let Some(v) = val {
                param_refs.push(v as &(dyn ToSql + Sync));
                conditions.push(format!("{} ${}", expr, param_refs.len()));
            }
        }
        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        sql.push_str(" ORDER BY epoch_seq ASC");
        let limit_i64 = filter.limit.min(i64::MAX as usize) as i64;
        if filter.limit > 0 && !has_time_bound {
            param_refs.push(&limit_i64 as &(dyn ToSql + Sync));
            sql.push_str(&format!(" LIMIT ${}", param_refs.len()));
        }
        let rows = client.query(&sql, &param_refs)?;
        let mut out = Vec::new();
        for row in &rows {
            let ev = map_event_row(row)?;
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
        let mut client = self.lock_client()?;
        let upper = crate::storage::event_archive::widened_rfc3339_upper_bound(before_iso);
        let rows = client.query(
            "SELECT event_id, occurred_at FROM kernel_event_log WHERE stream = $1 AND occurred_at <= $2",
            &[&stream, &upper],
        )?;
        let mut candidate_ids = Vec::new();
        for row in &rows {
            let id: String = row.get(0);
            let occurred_at: String = row.get(1);
            if crate::storage::event_archive::compare_rfc3339_or_str(&occurred_at, before_iso)
                .is_lt()
            {
                candidate_ids.push(id);
            }
        }
        if candidate_ids.is_empty() {
            return Ok(0);
        }
        let mut tx = client.transaction()?;
        let mut deleted = 0usize;
        for id in &candidate_ids {
            deleted += tx.execute("DELETE FROM kernel_event_log WHERE event_id = $1", &[id])? as usize;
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
