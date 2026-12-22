use anyhow::{bail, Result};
use duckdb::{params, types::Type, Connection, ToSql};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord};

use super::DuckDbStorageProvider;
use crate::storage::EventLogStore;

fn normalized_event(stream: &str, event: &KernelEventRecord) -> KernelEventRecord {
    let mut event = event.clone();
    if event.stream.is_empty() {
        event.stream = stream.to_string();
    }
    event
}

fn insert_event(conn: &Connection, event: &KernelEventRecord, ignore_conflict: bool) -> Result<usize> {
    event.validate().map_err(anyhow::Error::msg)?;
    let payload_json = serde_json::to_string(&event.payload)?;
    let action_json = event
        .action
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let action_id = event.action.as_ref().map(|action| action.action_id.as_str());
    let conflict = if ignore_conflict {
        "ON CONFLICT (event_id) DO NOTHING"
    } else {
        ""
    };
    Ok(conn.execute(
        &format!(
            "INSERT INTO kernel_event_log (
                event_id, stream, event_type, source_ext, entity_id, occurred_at,
                payload_json, evidence_sha256, action_id, action_json, schema_version
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) {conflict}"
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
    )?)
}

fn map_event_row(row: &duckdb::Row<'_>) -> duckdb::Result<KernelEventRecord> {
    let payload_raw: String = row.get(6)?;
    let payload = serde_json::from_str(&payload_raw).map_err(|e| {
        duckdb::Error::FromSqlConversionFailure(6, Type::Text, Box::new(e))
    })?;
    let action_raw: Option<String> = row.get(9)?;
    let action = action_raw
        .map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|e| duckdb::Error::FromSqlConversionFailure(9, Type::Text, Box::new(e)))
        })
        .transpose()?;
    let schema_version: u32 = row.get(10)?;
    if schema_version != agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION {
        return Err(duckdb::Error::FromSqlConversionFailure(
            10,
            Type::Int,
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
    let mut stmt = conn.prepare(
        "SELECT event_id, stream, event_type, source_ext, entity_id, occurred_at,
                payload_json, evidence_sha256, action_id, action_json, schema_version
         FROM kernel_event_log WHERE event_id = ?1",
    )?;
    let mut rows = stmt.query([event_id])?;
    Ok(rows.next()?.map(map_event_row).transpose()?)
}

impl EventLogStore for DuckDbStorageProvider {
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
        let mut dyn_params: Vec<Box<dyn ToSql>> = Vec::new();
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
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res = (|| -> Result<usize> {
            let mut deleted = 0usize;
            for id in &candidate_ids {
                deleted += conn.execute("DELETE FROM kernel_event_log WHERE event_id = ?1", [id])?;
            }
            Ok(deleted)
        })();
        match res {
            Ok(deleted) => {
                conn.execute_batch("COMMIT;")?;
                Ok(deleted)
            }
            Err(e) => {
                if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] 规范事件清理回滚失败: {}", rb_err);
                }
                Err(e)
            }
        }
    }

    fn event_replace_stream(
        &self,
        stream: &str,
        source_ext: &str,
        events: &[KernelEventRecord],
    ) -> Result<usize> {
        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let result = (|| {
            conn.execute(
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
                insert_event(&conn, &normalized_event(stream, event), false)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(events.len())
            }
            Err(e) => {
                if let Err(rb_err) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] 规范事件替换回滚失败: {}", rb_err);
                }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};

    #[test]
    fn test_aud012_duckdb_event_query_and_prune_offset_aware() {
        let provider = DuckDbStorageProvider::open_in_memory().expect("open duckdb");
        let make = |id: &str, occurred_at: &str| KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: id.to_string(),
            stream: "audit".to_string(),
            event_type: "audit.hook".to_string(),
            source_ext: "core".to_string(),
            entity_id: None,
            occurred_at: occurred_at.to_string(),
            payload: serde_json::json!({}),
            evidence_sha256: "0000000000000000000000000000000000000000000000000000000000000000"
                .to_string(),
            action: None,
        };
        provider
            .event_append("audit", &make("d-tz", "2026-12-10T01:00:00+08:00"))
            .expect("append tz");
        provider
            .event_append("audit", &make("d-mid", "2026-12-09T18:00:00.250Z"))
            .expect("append mid");
        let hits = provider
            .event_query(&EventQueryFilter {
                stream: Some("audit".to_string()),
                since_iso: Some("2026-12-09T17:30:00Z".to_string()),
                until_iso: Some("2026-12-09T18:30:00Z".to_string()),
                limit: 1,
                ..Default::default()
            })
            .expect("query");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event_id, "d-mid");
        let pruned = provider
            .event_prune_before("audit", "2026-12-09T17:30:00Z")
            .expect("prune");
        assert_eq!(pruned, 1);
        assert!(provider.event_get("d-tz").expect("get").is_none());
    }
}
