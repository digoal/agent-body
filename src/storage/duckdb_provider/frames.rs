use std::collections::{HashMap, HashSet};

use anyhow::Result;
use duckdb::{params, types::Value, OptionalExt};

use super::DuckDbStorageProvider;
use crate::storage::models::{
    FactFrameRecord, FactFrameRoleRecord, FrameQueryFilter, GraphMergeLineageRecord,
    GraphNegCacheRecord,
};

fn build_duck_frame_from_row(row: &duckdb::Row<'_>) -> duckdb::Result<FactFrameRecord> {
    let literals_raw: String = row.get(4)?;
    let mem_ids_raw: String = row.get(6)?;
    let confidence_f64: f64 = row.get(13)?;
    let salience_f64: f64 = row.get(14)?;
    let indexable_int: i32 = row.get(17)?;
    let literals = serde_json::from_str(&literals_raw).unwrap_or_else(|_| serde_json::json!({}));
    let source_memory_ids: Vec<String> = serde_json::from_str(&mem_ids_raw).unwrap_or_default();
    Ok(FactFrameRecord {
        frame_id: row.get(0)?,
        frame_kind: row.get(1)?,
        predicate: row.get(2)?,
        identity_key: row.get(3)?,
        roles: Vec::new(),
        literals,
        source_memory_id: row.get(5)?,
        source_memory_ids,
        source_span: row.get(7)?,
        evidence_count: row.get(8)?,
        status: row.get(9)?,
        valid_from: row.get(10)?,
        valid_until: row.get(11)?,
        superseded_by: row.get(12)?,
        confidence: confidence_f64 as f32,
        salience_weight: salience_f64 as f32,
        hit_count: row.get(15)?,
        miss_count: row.get(16)?,
        indexable: indexable_int != 0,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn attach_duck_roles(
    conn: &duckdb::Connection,
    frames: &mut [FactFrameRecord],
) -> Result<()> {
    if frames.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = frames.iter().map(|f| f.frame_id.clone()).collect();
    let mut map: HashMap<String, Vec<FactFrameRoleRecord>> = HashMap::new();
    for chunk in ids.chunks(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{}", i))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT frame_id, role_name, entity_id, role_seq
             FROM fact_frame_roles
             WHERE frame_id IN ({})
             ORDER BY role_seq ASC, role_name ASC, entity_id ASC",
            placeholders
        );
        let mut stmt = conn.prepare(&sql)?;
        let vals: Vec<Value> = chunk.iter().map(|s| Value::Text(s.clone())).collect();
        let rows = stmt.query_map(duckdb::params_from_iter(vals), |row| {
            Ok((
                row.get::<_, String>(0)?,
                FactFrameRoleRecord {
                    role_name: row.get(1)?,
                    entity_id: row.get(2)?,
                    role_seq: row.get(3)?,
                },
            ))
        })?;
        for r in rows {
            let (fid, role) = r?;
            map.entry(fid).or_default().push(role);
        }
    }
    for f in frames.iter_mut() {
        if let Some(roles) = map.remove(&f.frame_id) {
            f.roles = roles;
        }
    }
    Ok(())
}

impl crate::storage::FactFrameStore for DuckDbStorageProvider {
    fn upsert_fact_frame(&self, frame: &FactFrameRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let created = frame.created_at.as_deref().unwrap_or(&now);
        let updated = frame.updated_at.as_deref().unwrap_or(&now);
        let literals_str = serde_json::to_string(&frame.literals)?;
        let mut mem_ids = frame.source_memory_ids.clone();
        if !frame.source_memory_id.is_empty()
            && !mem_ids.iter().any(|id| id == &frame.source_memory_id)
        {
            mem_ids.push(frame.source_memory_id.clone());
        }
        mem_ids.sort();
        mem_ids.dedup();
        let mem_ids_str = serde_json::to_string(&mem_ids)?;
        let indexable_int: i32 = if frame.indexable { 1 } else { 0 };

        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<()> = (|| {
            let updated_rows = conn.execute(
                "UPDATE fact_frames
                 SET frame_kind = ?2, predicate = ?3, identity_key = ?4, literals_json = ?5,
                     source_memory_id = ?6, source_memory_ids_json = ?7, source_span = ?8,
                     evidence_count = ?9, status = ?10, valid_from = ?11, valid_until = ?12,
                     superseded_by = ?13, confidence = ?14, salience_weight = ?15,
                     hit_count = ?16, miss_count = ?17, indexable = ?18, updated_at = ?19
                 WHERE frame_id = ?1",
                params![
                    frame.frame_id,
                    frame.frame_kind,
                    frame.predicate,
                    frame.identity_key,
                    literals_str,
                    frame.source_memory_id,
                    mem_ids_str,
                    frame.source_span,
                    frame.evidence_count,
                    frame.status,
                    frame.valid_from,
                    frame.valid_until,
                    frame.superseded_by,
                    frame.confidence as f64,
                    frame.salience_weight as f64,
                    frame.hit_count,
                    frame.miss_count,
                    indexable_int,
                    updated,
                ],
            )?;
            if updated_rows == 0 {
                conn.execute(
                    "INSERT INTO fact_frames (
                        frame_id, frame_kind, predicate, identity_key, literals_json,
                        source_memory_id, source_memory_ids_json, source_span, evidence_count,
                        status, valid_from, valid_until, superseded_by,
                        confidence, salience_weight, hit_count, miss_count, indexable,
                        created_at, updated_at
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5,
                        ?6, ?7, ?8, ?9,
                        ?10, ?11, ?12, ?13,
                        ?14, ?15, ?16, ?17, ?18,
                        ?19, ?20
                     )",
                    params![
                        frame.frame_id,
                        frame.frame_kind,
                        frame.predicate,
                        frame.identity_key,
                        literals_str,
                        frame.source_memory_id,
                        mem_ids_str,
                        frame.source_span,
                        frame.evidence_count,
                        frame.status,
                        frame.valid_from,
                        frame.valid_until,
                        frame.superseded_by,
                        frame.confidence as f64,
                        frame.salience_weight as f64,
                        frame.hit_count,
                        frame.miss_count,
                        indexable_int,
                        created,
                        updated,
                    ],
                )?;
            }

            conn.execute(
                "DELETE FROM fact_frame_roles WHERE frame_id = ?1",
                params![frame.frame_id],
            )?;
            let mut seen_roles: HashSet<(String, String)> = HashSet::new();
            for role in &frame.roles {
                let key = (role.role_name.clone(), role.entity_id.clone());
                if !seen_roles.insert(key) {
                    continue;
                }
                conn.execute(
                    "INSERT INTO fact_frame_roles (frame_id, role_name, entity_id, role_seq)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![frame.frame_id, role.role_name, role.entity_id, role.role_seq],
                )?;
            }
            Ok(())
        })();

        match res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] upsert_fact_frame ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }

    fn get_fact_frame(&self, frame_id: &str) -> Result<Option<FactFrameRecord>> {
        let conn = self.lock_conn()?;
        let row_opt = conn
            .query_row(
                "SELECT frame_id, frame_kind, predicate, identity_key, literals_json,
                        source_memory_id, source_memory_ids_json, source_span, evidence_count,
                        status, valid_from, valid_until, superseded_by,
                        confidence, salience_weight, hit_count, miss_count, indexable,
                        created_at, updated_at
                 FROM fact_frames WHERE frame_id = ?1",
                params![frame_id],
                build_duck_frame_from_row,
            )
            .optional()?;
        let Some(frame) = row_opt else {
            return Ok(None);
        };
        let mut vec_one = vec![frame];
        attach_duck_roles(&conn, &mut vec_one)?;
        Ok(vec_one.into_iter().next())
    }

    fn find_active_frame_by_identity(
        &self,
        identity_key: &str,
    ) -> Result<Option<FactFrameRecord>> {
        let conn = self.lock_conn()?;
        let row_opt = conn
            .query_row(
                "SELECT frame_id, frame_kind, predicate, identity_key, literals_json,
                        source_memory_id, source_memory_ids_json, source_span, evidence_count,
                        status, valid_from, valid_until, superseded_by,
                        confidence, salience_weight, hit_count, miss_count, indexable,
                        created_at, updated_at
                 FROM fact_frames
                 WHERE identity_key = ?1 AND status = 'active'
                 ORDER BY updated_at DESC, created_at DESC
                 LIMIT 1",
                params![identity_key],
                build_duck_frame_from_row,
            )
            .optional()?;
        let Some(frame) = row_opt else {
            return Ok(None);
        };
        let mut vec_one = vec![frame];
        attach_duck_roles(&conn, &mut vec_one)?;
        Ok(vec_one.into_iter().next())
    }

    fn query_fact_frames(&self, filter: &FrameQueryFilter) -> Result<Vec<FactFrameRecord>> {
        let conn = self.lock_conn()?;
        let mut sql = String::from(
            "SELECT f.frame_id, f.frame_kind, f.predicate, f.identity_key, f.literals_json,
                    f.source_memory_id, f.source_memory_ids_json, f.source_span, f.evidence_count,
                    f.status, f.valid_from, f.valid_until, f.superseded_by,
                    f.confidence, f.salience_weight, f.hit_count, f.miss_count, f.indexable,
                    f.created_at, f.updated_at
             FROM fact_frames f WHERE 1=1",
        );
        let mut bind_vals: Vec<Value> = Vec::new();
        let mut idx = 1usize;

        if let Some(ref pred) = filter.predicate {
            sql.push_str(&format!(" AND f.predicate = ?{}", idx));
            bind_vals.push(Value::Text(pred.clone()));
            idx += 1;
        }
        if let Some(ref kind) = filter.frame_kind {
            sql.push_str(&format!(" AND f.frame_kind = ?{}", idx));
            bind_vals.push(Value::Text(kind.clone()));
            idx += 1;
        }
        if let Some(ref st) = filter.status {
            sql.push_str(&format!(" AND f.status = ?{}", idx));
            bind_vals.push(Value::Text(st.clone()));
            idx += 1;
        }
        if let Some(ref mem_id) = filter.source_memory_id {
            sql.push_str(&format!(" AND f.source_memory_id = ?{}", idx));
            bind_vals.push(Value::Text(mem_id.clone()));
            idx += 1;
        }
        if filter.only_indexable {
            sql.push_str(" AND f.indexable = 1");
        }
        if !filter.entity_ids.is_empty() {
            let mut phs = Vec::with_capacity(filter.entity_ids.len());
            for eid in &filter.entity_ids {
                phs.push(format!("?{}", idx));
                bind_vals.push(Value::Text(eid.clone()));
                idx += 1;
            }
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM fact_frame_roles r WHERE r.frame_id = f.frame_id AND r.entity_id IN ({}))",
                phs.join(", ")
            ));
        }

        let limit = if filter.limit == 0 { 100 } else { filter.limit };
        sql.push_str(&format!(
            " ORDER BY f.salience_weight DESC, f.confidence DESC, f.updated_at DESC LIMIT ?{}",
            idx
        ));
        bind_vals.push(Value::BigInt(limit as i64));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(duckdb::params_from_iter(bind_vals), build_duck_frame_from_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        attach_duck_roles(&conn, &mut out)?;
        Ok(out)
    }

    fn list_all_fact_frames(&self, limit: usize) -> Result<Vec<FactFrameRecord>> {
        let conn = self.lock_conn()?;
        let lim = if limit == 0 { 10_000 } else { limit } as i64;
        let mut stmt = conn.prepare(
            "SELECT frame_id, frame_kind, predicate, identity_key, literals_json,
                    source_memory_id, source_memory_ids_json, source_span, evidence_count,
                    status, valid_from, valid_until, superseded_by,
                    confidence, salience_weight, hit_count, miss_count, indexable,
                    created_at, updated_at
             FROM fact_frames
             ORDER BY created_at ASC, frame_id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![lim], build_duck_frame_from_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        attach_duck_roles(&conn, &mut out)?;
        Ok(out)
    }

    fn supersede_fact_frame(
        &self,
        old_frame_id: &str,
        new_frame_id: &str,
        valid_until: &str,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let updated = conn.execute(
            "UPDATE fact_frames
             SET status = 'superseded',
                 valid_until = ?2,
                 superseded_by = ?3,
                 updated_at = ?4
             WHERE frame_id = ?1 AND status = 'active'",
            params![old_frame_id, valid_until, new_frame_id, now],
        )?;
        Ok(updated > 0)
    }

    fn record_fact_frame_feedback(
        &self,
        frame_id: &str,
        hit_delta: i64,
        miss_delta: i64,
        salience_weight: f32,
        status: Option<&str>,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        let updated = conn.execute(
            "UPDATE fact_frames
             SET hit_count = hit_count + ?2,
                 miss_count = miss_count + ?3,
                 salience_weight = ?4,
                 status = COALESCE(?5, status),
                 updated_at = ?6
             WHERE frame_id = ?1",
            params![
                frame_id,
                hit_delta,
                miss_delta,
                salience_weight as f64,
                status,
                now
            ],
        )?;
        Ok(updated > 0)
    }

    fn count_entity_frame_degree(&self, entity_id: &str) -> Result<i64> {
        let conn = self.lock_conn()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(DISTINCT r.frame_id)
             FROM fact_frame_roles r
             JOIN fact_frames f ON r.frame_id = f.frame_id
             WHERE r.entity_id = ?1 AND f.status = 'active'",
            params![entity_id],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    fn insert_graph_merge_lineage(&self, record: &GraphMergeLineageRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let affected_str = serde_json::to_string(&record.affected_frames)?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<()> = (|| {
            let updated = conn.execute(
                "UPDATE graph_merge_lineage
                 SET canonical_entity_id = ?2, absorbed_entity_id = ?3,
                     affected_frames_json = ?4, evidence_score = ?5,
                     merged_at = ?6, reverted_at = ?7, revert_reason = ?8
                 WHERE merge_id = ?1",
                params![
                    record.merge_id,
                    record.canonical_entity_id,
                    record.absorbed_entity_id,
                    affected_str,
                    record.evidence_score as f64,
                    record.merged_at,
                    record.reverted_at,
                    record.revert_reason,
                ],
            )?;
            if updated == 0 {
                conn.execute(
                    "INSERT INTO graph_merge_lineage (
                        merge_id, canonical_entity_id, absorbed_entity_id,
                        affected_frames_json, evidence_score, merged_at,
                        reverted_at, revert_reason
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        record.merge_id,
                        record.canonical_entity_id,
                        record.absorbed_entity_id,
                        affected_str,
                        record.evidence_score as f64,
                        record.merged_at,
                        record.reverted_at,
                        record.revert_reason,
                    ],
                )?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] insert_graph_merge_lineage ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }

    fn list_graph_merge_lineage(&self, limit: usize) -> Result<Vec<GraphMergeLineageRecord>> {
        let conn = self.lock_conn()?;
        let lim = if limit == 0 { 1000 } else { limit } as i64;
        let mut stmt = conn.prepare(
            "SELECT merge_id, canonical_entity_id, absorbed_entity_id,
                    affected_frames_json, evidence_score, merged_at,
                    reverted_at, revert_reason
             FROM graph_merge_lineage
             ORDER BY merged_at DESC, merge_id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![lim], |row| {
            let affected_raw: String = row.get(3)?;
            let affected_frames: Vec<String> =
                serde_json::from_str(&affected_raw).unwrap_or_default();
            let score_f64: f64 = row.get(4)?;
            Ok(GraphMergeLineageRecord {
                merge_id: row.get(0)?,
                canonical_entity_id: row.get(1)?,
                absorbed_entity_id: row.get(2)?,
                affected_frames,
                evidence_score: score_f64 as f32,
                merged_at: row.get(5)?,
                reverted_at: row.get(6)?,
                revert_reason: row.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn revert_graph_merge_lineage(
        &self,
        merge_id: &str,
        reverted_at: &str,
        reason: &str,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let updated = conn.execute(
            "UPDATE graph_merge_lineage
             SET reverted_at = ?2, revert_reason = ?3
             WHERE merge_id = ?1 AND reverted_at IS NULL",
            params![merge_id, reverted_at, reason],
        )?;
        Ok(updated > 0)
    }

    fn redirect_frame_roles_entity(
        &self,
        from_entity_id: &str,
        to_entity_id: &str,
    ) -> Result<Vec<String>> {
        if from_entity_id == to_entity_id {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<Vec<String>> = (|| {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT frame_id FROM fact_frame_roles WHERE entity_id = ?1 ORDER BY frame_id ASC",
            )?;
            let rows = stmt.query_map(params![from_entity_id], |r| r.get::<_, String>(0))?;
            let mut frame_ids = Vec::new();
            for r in rows {
                frame_ids.push(r?);
            }
            drop(stmt);
            if frame_ids.is_empty() {
                return Ok(frame_ids);
            }
            conn.execute(
                "DELETE FROM fact_frame_roles
                 WHERE entity_id = ?1
                   AND EXISTS (
                       SELECT 1 FROM fact_frame_roles existing
                       WHERE existing.frame_id = fact_frame_roles.frame_id
                         AND existing.role_name = fact_frame_roles.role_name
                         AND existing.entity_id = ?2
                   )",
                params![from_entity_id, to_entity_id],
            )?;
            conn.execute(
                "UPDATE fact_frame_roles SET entity_id = ?2 WHERE entity_id = ?1",
                params![from_entity_id, to_entity_id],
            )?;
            Ok(frame_ids)
        })();
        match res {
            Ok(fids) => {
                conn.execute_batch("COMMIT;")?;
                Ok(fids)
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] redirect_frame_roles_entity ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }

    fn restore_frame_roles_entity(
        &self,
        frame_ids: &[String],
        from_entity_id: &str,
        to_entity_id: &str,
    ) -> Result<usize> {
        if frame_ids.is_empty() || from_entity_id == to_entity_id {
            return Ok(0);
        }
        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<usize> = (|| {
            let mut restored = 0usize;
            for chunk in frame_ids.chunks(200) {
                let placeholders = (3..=chunk.len() + 2)
                    .map(|i| format!("?{}", i))
                    .collect::<Vec<_>>()
                    .join(", ");
                let del_sql = format!(
                    "DELETE FROM fact_frame_roles
                     WHERE entity_id = ?1
                       AND frame_id IN ({})
                       AND EXISTS (
                           SELECT 1 FROM fact_frame_roles existing
                           WHERE existing.frame_id = fact_frame_roles.frame_id
                             AND existing.role_name = fact_frame_roles.role_name
                             AND existing.entity_id = ?2
                       )",
                    placeholders
                );
                let mut del_vals = vec![
                    Value::Text(from_entity_id.to_string()),
                    Value::Text(to_entity_id.to_string()),
                ];
                for fid in chunk {
                    del_vals.push(Value::Text(fid.clone()));
                }
                conn.execute(&del_sql, duckdb::params_from_iter(del_vals))?;

                let upd_sql = format!(
                    "UPDATE fact_frame_roles
                     SET entity_id = ?2
                     WHERE entity_id = ?1 AND frame_id IN ({})",
                    placeholders
                );
                let mut upd_vals = vec![
                    Value::Text(from_entity_id.to_string()),
                    Value::Text(to_entity_id.to_string()),
                ];
                for fid in chunk {
                    upd_vals.push(Value::Text(fid.clone()));
                }
                restored += conn.execute(&upd_sql, duckdb::params_from_iter(upd_vals))?;
            }
            Ok(restored)
        })();
        match res {
            Ok(n) => {
                conn.execute_batch("COMMIT;")?;
                Ok(n)
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] restore_frame_roles_entity ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }

    fn upsert_graph_neg_cache(&self, record: &GraphNegCacheRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN TRANSACTION;")?;
        let res: Result<()> = (|| {
            let updated = conn.execute(
                "UPDATE graph_neg_cache
                 SET rule_kind = ?2, decided_at = ?3, expires_at = ?4
                 WHERE pair_hash = ?1",
                params![
                    record.pair_hash,
                    record.rule_kind,
                    record.decided_at,
                    record.expires_at,
                ],
            )?;
            if updated == 0 {
                conn.execute(
                    "INSERT INTO graph_neg_cache (pair_hash, rule_kind, decided_at, expires_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        record.pair_hash,
                        record.rule_kind,
                        record.decided_at,
                        record.expires_at,
                    ],
                )?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("COMMIT;")?;
                Ok(())
            }
            Err(e) => {
                if let Err(rb) = conn.execute_batch("ROLLBACK;") {
                    eprintln!("[DuckDB][WARN] upsert_graph_neg_cache ROLLBACK 失败: {}", rb);
                }
                Err(e)
            }
        }
    }

    fn has_graph_neg_cache(
        &self,
        pair_hash: &str,
        rule_kind: &str,
        now_iso: &str,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let cnt: i64 = conn.query_row(
            "SELECT COUNT(*) FROM graph_neg_cache
             WHERE pair_hash = ?1 AND rule_kind = ?2
               AND (expires_at IS NULL OR expires_at = '' OR expires_at > ?3)",
            params![pair_hash, rule_kind, now_iso],
            |r| r.get(0),
        )?;
        Ok(cnt > 0)
    }

    fn list_graph_neg_cache(&self, limit: usize) -> Result<Vec<GraphNegCacheRecord>> {
        let conn = self.lock_conn()?;
        let lim = if limit == 0 { 1000 } else { limit } as i64;
        let mut stmt = conn.prepare(
            "SELECT pair_hash, rule_kind, decided_at, expires_at
             FROM graph_neg_cache
             ORDER BY decided_at DESC, pair_hash ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![lim], |row| {
            Ok(GraphNegCacheRecord {
                pair_hash: row.get(0)?,
                rule_kind: row.get(1)?,
                decided_at: row.get(2)?,
                expires_at: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}
