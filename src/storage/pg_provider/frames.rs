use std::collections::{HashMap, HashSet};

use anyhow::Result;
use postgres::types::ToSql;

use super::PgStorageProvider;
use crate::storage::models::{
    FactFrameRecord, FactFrameRoleRecord, FrameQueryFilter, GraphMergeLineageRecord,
    GraphNegCacheRecord,
};

fn build_pg_frame_from_row(row: &postgres::Row) -> FactFrameRecord {
    let literals_raw: String = row.get(4);
    let mem_ids_raw: String = row.get(6);
    let indexable_int: i32 = row.get(17);
    let literals = serde_json::from_str(&literals_raw).unwrap_or_else(|_| serde_json::json!({}));
    let source_memory_ids: Vec<String> = serde_json::from_str(&mem_ids_raw).unwrap_or_default();
    FactFrameRecord {
        frame_id: row.get(0),
        frame_kind: row.get(1),
        predicate: row.get(2),
        identity_key: row.get(3),
        roles: Vec::new(),
        literals,
        source_memory_id: row.get(5),
        source_memory_ids,
        source_span: row.get(7),
        evidence_count: row.get(8),
        status: row.get(9),
        valid_from: row.get(10),
        valid_until: row.get(11),
        superseded_by: row.get(12),
        confidence: row.get(13),
        salience_weight: row.get(14),
        hit_count: row.get(15),
        miss_count: row.get(16),
        indexable: indexable_int != 0,
        created_at: row.get(18),
        updated_at: row.get(19),
    }
}

fn attach_pg_roles(
    client: &mut postgres::Client,
    frames: &mut [FactFrameRecord],
) -> Result<()> {
    if frames.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = frames.iter().map(|f| f.frame_id.clone()).collect();
    let rows = client.query(
        "SELECT frame_id, role_name, entity_id, role_seq
         FROM fact_frame_roles
         WHERE frame_id = ANY($1)
         ORDER BY role_seq ASC, role_name ASC, entity_id ASC",
        &[&ids],
    )?;
    let mut map: HashMap<String, Vec<FactFrameRoleRecord>> = HashMap::new();
    for r in rows {
        let fid: String = r.get(0);
        map.entry(fid).or_default().push(FactFrameRoleRecord {
            role_name: r.get(1),
            entity_id: r.get(2),
            role_seq: r.get(3),
        });
    }
    for f in frames.iter_mut() {
        if let Some(roles) = map.remove(&f.frame_id) {
            f.roles = roles;
        }
    }
    Ok(())
}

impl crate::storage::FactFrameStore for PgStorageProvider {
    fn upsert_fact_frame(&self, frame: &FactFrameRecord) -> Result<()> {
        let mut client = self.lock_client()?;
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

        let mut tx = client.transaction()?;
        tx.execute(
            "INSERT INTO fact_frames (
                frame_id, frame_kind, predicate, identity_key, literals_json,
                source_memory_id, source_memory_ids_json, source_span, evidence_count,
                status, valid_from, valid_until, superseded_by,
                confidence, salience_weight, hit_count, miss_count, indexable,
                created_at, updated_at
             ) VALUES (
                $1, $2, $3, $4, $5,
                $6, $7, $8, $9,
                $10, $11, $12, $13,
                $14, $15, $16, $17, $18,
                $19, $20
             )
             ON CONFLICT(frame_id) DO UPDATE SET
                frame_kind = EXCLUDED.frame_kind,
                predicate = EXCLUDED.predicate,
                identity_key = EXCLUDED.identity_key,
                literals_json = EXCLUDED.literals_json,
                source_memory_id = EXCLUDED.source_memory_id,
                source_memory_ids_json = EXCLUDED.source_memory_ids_json,
                source_span = EXCLUDED.source_span,
                evidence_count = EXCLUDED.evidence_count,
                status = EXCLUDED.status,
                valid_from = EXCLUDED.valid_from,
                valid_until = EXCLUDED.valid_until,
                superseded_by = EXCLUDED.superseded_by,
                confidence = EXCLUDED.confidence,
                salience_weight = EXCLUDED.salience_weight,
                hit_count = EXCLUDED.hit_count,
                miss_count = EXCLUDED.miss_count,
                indexable = EXCLUDED.indexable,
                updated_at = EXCLUDED.updated_at",
            &[
                &frame.frame_id,
                &frame.frame_kind,
                &frame.predicate,
                &frame.identity_key,
                &literals_str,
                &frame.source_memory_id,
                &mem_ids_str,
                &frame.source_span,
                &frame.evidence_count,
                &frame.status,
                &frame.valid_from,
                &frame.valid_until,
                &frame.superseded_by,
                &frame.confidence,
                &frame.salience_weight,
                &frame.hit_count,
                &frame.miss_count,
                &indexable_int,
                &created,
                &updated,
            ],
        )?;

        tx.execute(
            "DELETE FROM fact_frame_roles WHERE frame_id = $1",
            &[&frame.frame_id],
        )?;
        let mut seen_roles: HashSet<(String, String)> = HashSet::new();
        for role in &frame.roles {
            let key = (role.role_name.clone(), role.entity_id.clone());
            if !seen_roles.insert(key) {
                continue;
            }
            tx.execute(
                "INSERT INTO fact_frame_roles (frame_id, role_name, entity_id, role_seq)
                 VALUES ($1, $2, $3, $4)",
                &[&frame.frame_id, &role.role_name, &role.entity_id, &role.role_seq],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn get_fact_frame(&self, frame_id: &str) -> Result<Option<FactFrameRecord>> {
        let mut client = self.lock_client()?;
        let row_opt = client.query_opt(
            "SELECT frame_id, frame_kind, predicate, identity_key, literals_json,
                    source_memory_id, source_memory_ids_json, source_span, evidence_count,
                    status, valid_from, valid_until, superseded_by,
                    confidence, salience_weight, hit_count, miss_count, indexable,
                    created_at, updated_at
             FROM fact_frames WHERE frame_id = $1",
            &[&frame_id],
        )?;
        let Some(row) = row_opt else {
            return Ok(None);
        };
        let mut vec_one = vec![build_pg_frame_from_row(&row)];
        attach_pg_roles(&mut client, &mut vec_one)?;
        Ok(vec_one.into_iter().next())
    }

    fn find_active_frame_by_identity(
        &self,
        identity_key: &str,
    ) -> Result<Option<FactFrameRecord>> {
        let mut client = self.lock_client()?;
        let row_opt = client.query_opt(
            "SELECT frame_id, frame_kind, predicate, identity_key, literals_json,
                    source_memory_id, source_memory_ids_json, source_span, evidence_count,
                    status, valid_from, valid_until, superseded_by,
                    confidence, salience_weight, hit_count, miss_count, indexable,
                    created_at, updated_at
             FROM fact_frames
             WHERE identity_key = $1 AND status = 'active'
             ORDER BY updated_at DESC, created_at DESC
             LIMIT 1",
            &[&identity_key],
        )?;
        let Some(row) = row_opt else {
            return Ok(None);
        };
        let mut vec_one = vec![build_pg_frame_from_row(&row)];
        attach_pg_roles(&mut client, &mut vec_one)?;
        Ok(vec_one.into_iter().next())
    }

    fn query_fact_frames(&self, filter: &FrameQueryFilter) -> Result<Vec<FactFrameRecord>> {
        let mut client = self.lock_client()?;
        let mut sql = String::from(
            "SELECT f.frame_id, f.frame_kind, f.predicate, f.identity_key, f.literals_json,
                    f.source_memory_id, f.source_memory_ids_json, f.source_span, f.evidence_count,
                    f.status, f.valid_from, f.valid_until, f.superseded_by,
                    f.confidence, f.salience_weight, f.hit_count, f.miss_count, f.indexable,
                    f.created_at, f.updated_at
             FROM fact_frames f WHERE 1=1",
        );
        let mut params_box: Vec<Box<dyn ToSql + Sync>> = Vec::new();
        let mut idx = 1usize;

        if let Some(ref pred) = filter.predicate {
            sql.push_str(&format!(" AND f.predicate = ${}", idx));
            params_box.push(Box::new(pred.clone()));
            idx += 1;
        }
        if let Some(ref kind) = filter.frame_kind {
            sql.push_str(&format!(" AND f.frame_kind = ${}", idx));
            params_box.push(Box::new(kind.clone()));
            idx += 1;
        }
        if let Some(ref st) = filter.status {
            sql.push_str(&format!(" AND f.status = ${}", idx));
            params_box.push(Box::new(st.clone()));
            idx += 1;
        }
        if let Some(ref mem_id) = filter.source_memory_id {
            sql.push_str(&format!(" AND f.source_memory_id = ${}", idx));
            params_box.push(Box::new(mem_id.clone()));
            idx += 1;
        }
        if filter.only_indexable {
            sql.push_str(" AND f.indexable = 1");
        }
        if !filter.entity_ids.is_empty() {
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM fact_frame_roles r WHERE r.frame_id = f.frame_id AND r.entity_id = ANY(${}))",
                idx
            ));
            params_box.push(Box::new(filter.entity_ids.clone()));
            idx += 1;
        }

        let limit = if filter.limit == 0 { 100 } else { filter.limit } as i64;
        sql.push_str(&format!(
            " ORDER BY f.salience_weight DESC, f.confidence DESC, f.updated_at DESC LIMIT ${}",
            idx
        ));
        params_box.push(Box::new(limit));

        let param_refs: Vec<&(dyn ToSql + Sync)> =
            params_box.iter().map(|b| b.as_ref()).collect();
        let rows = client.query(&sql, &param_refs)?;
        let mut out: Vec<FactFrameRecord> = rows.iter().map(build_pg_frame_from_row).collect();
        attach_pg_roles(&mut client, &mut out)?;
        Ok(out)
    }

    fn list_all_fact_frames(&self, limit: usize) -> Result<Vec<FactFrameRecord>> {
        let mut client = self.lock_client()?;
        let lim = if limit == 0 { 10_000 } else { limit } as i64;
        let rows = client.query(
            "SELECT frame_id, frame_kind, predicate, identity_key, literals_json,
                    source_memory_id, source_memory_ids_json, source_span, evidence_count,
                    status, valid_from, valid_until, superseded_by,
                    confidence, salience_weight, hit_count, miss_count, indexable,
                    created_at, updated_at
             FROM fact_frames
             ORDER BY created_at ASC, frame_id ASC
             LIMIT $1",
            &[&lim],
        )?;
        let mut out: Vec<FactFrameRecord> = rows.iter().map(build_pg_frame_from_row).collect();
        attach_pg_roles(&mut client, &mut out)?;
        Ok(out)
    }

    fn supersede_fact_frame(
        &self,
        old_frame_id: &str,
        new_frame_id: &str,
        valid_until: &str,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now().to_rfc3339();
        let updated = client.execute(
            "UPDATE fact_frames
             SET status = 'superseded',
                 valid_until = $2,
                 superseded_by = $3,
                 updated_at = $4
             WHERE frame_id = $1 AND status = 'active'",
            &[&old_frame_id, &valid_until, &new_frame_id, &now],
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
        let mut client = self.lock_client()?;
        let now = chrono::Utc::now().to_rfc3339();
        let updated = client.execute(
            "UPDATE fact_frames
             SET hit_count = hit_count + $2,
                 miss_count = miss_count + $3,
                 salience_weight = $4,
                 status = COALESCE($5, status),
                 updated_at = $6
             WHERE frame_id = $1",
            &[
                &frame_id,
                &hit_delta,
                &miss_delta,
                &salience_weight,
                &status,
                &now,
            ],
        )?;
        Ok(updated > 0)
    }

    fn count_entity_frame_degree(&self, entity_id: &str) -> Result<i64> {
        let mut client = self.lock_client()?;
        let row = client.query_one(
            "SELECT COUNT(DISTINCT r.frame_id)
             FROM fact_frame_roles r
             JOIN fact_frames f ON r.frame_id = f.frame_id
             WHERE r.entity_id = $1 AND f.status = 'active'",
            &[&entity_id],
        )?;
        Ok(row.get(0))
    }

    fn insert_graph_merge_lineage(&self, record: &GraphMergeLineageRecord) -> Result<()> {
        let mut client = self.lock_client()?;
        let affected_str = serde_json::to_string(&record.affected_frames)?;
        client.execute(
            "INSERT INTO graph_merge_lineage (
                merge_id, canonical_entity_id, absorbed_entity_id,
                affected_frames_json, evidence_score, merged_at,
                reverted_at, revert_reason
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT(merge_id) DO UPDATE SET
                canonical_entity_id = EXCLUDED.canonical_entity_id,
                absorbed_entity_id = EXCLUDED.absorbed_entity_id,
                affected_frames_json = EXCLUDED.affected_frames_json,
                evidence_score = EXCLUDED.evidence_score,
                merged_at = EXCLUDED.merged_at,
                reverted_at = EXCLUDED.reverted_at,
                revert_reason = EXCLUDED.revert_reason",
            &[
                &record.merge_id,
                &record.canonical_entity_id,
                &record.absorbed_entity_id,
                &affected_str,
                &record.evidence_score,
                &record.merged_at,
                &record.reverted_at,
                &record.revert_reason,
            ],
        )?;
        Ok(())
    }

    fn list_graph_merge_lineage(&self, limit: usize) -> Result<Vec<GraphMergeLineageRecord>> {
        let mut client = self.lock_client()?;
        let lim = if limit == 0 { 1000 } else { limit } as i64;
        let rows = client.query(
            "SELECT merge_id, canonical_entity_id, absorbed_entity_id,
                    affected_frames_json, evidence_score, merged_at,
                    reverted_at, revert_reason
             FROM graph_merge_lineage
             ORDER BY merged_at DESC, merge_id ASC
             LIMIT $1",
            &[&lim],
        )?;
        let out = rows
            .into_iter()
            .map(|row| {
                let affected_raw: String = row.get(3);
                let affected_frames: Vec<String> =
                    serde_json::from_str(&affected_raw).unwrap_or_default();
                GraphMergeLineageRecord {
                    merge_id: row.get(0),
                    canonical_entity_id: row.get(1),
                    absorbed_entity_id: row.get(2),
                    affected_frames,
                    evidence_score: row.get(4),
                    merged_at: row.get(5),
                    reverted_at: row.get(6),
                    revert_reason: row.get(7),
                }
            })
            .collect();
        Ok(out)
    }

    fn revert_graph_merge_lineage(
        &self,
        merge_id: &str,
        reverted_at: &str,
        reason: &str,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let updated = client.execute(
            "UPDATE graph_merge_lineage
             SET reverted_at = $2, revert_reason = $3
             WHERE merge_id = $1 AND reverted_at IS NULL",
            &[&merge_id, &reverted_at, &reason],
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
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        let rows = tx.query(
            "SELECT DISTINCT frame_id FROM fact_frame_roles WHERE entity_id = $1 ORDER BY frame_id ASC",
            &[&from_entity_id],
        )?;
        let frame_ids: Vec<String> = rows.into_iter().map(|r| r.get(0)).collect();
        if frame_ids.is_empty() {
            tx.commit()?;
            return Ok(frame_ids);
        }
        tx.execute(
            "DELETE FROM fact_frame_roles target
             WHERE target.entity_id = $1
               AND EXISTS (
                   SELECT 1 FROM fact_frame_roles existing
                   WHERE existing.frame_id = target.frame_id
                     AND existing.role_name = target.role_name
                     AND existing.entity_id = $2
               )",
            &[&from_entity_id, &to_entity_id],
        )?;
        tx.execute(
            "UPDATE fact_frame_roles SET entity_id = $2 WHERE entity_id = $1",
            &[&from_entity_id, &to_entity_id],
        )?;
        tx.commit()?;
        Ok(frame_ids)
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
        let mut client = self.lock_client()?;
        let mut tx = client.transaction()?;
        let fids: Vec<String> = frame_ids.to_vec();
        tx.execute(
            "DELETE FROM fact_frame_roles target
             WHERE target.entity_id = $1
               AND target.frame_id = ANY($3)
               AND EXISTS (
                   SELECT 1 FROM fact_frame_roles existing
                   WHERE existing.frame_id = target.frame_id
                     AND existing.role_name = target.role_name
                     AND existing.entity_id = $2
               )",
            &[&from_entity_id, &to_entity_id, &fids],
        )?;
        let updated = tx.execute(
            "UPDATE fact_frame_roles
             SET entity_id = $2
             WHERE entity_id = $1 AND frame_id = ANY($3)",
            &[&from_entity_id, &to_entity_id, &fids],
        )?;
        tx.commit()?;
        Ok(updated as usize)
    }

    fn upsert_graph_neg_cache(&self, record: &GraphNegCacheRecord) -> Result<()> {
        let mut client = self.lock_client()?;
        client.execute(
            "INSERT INTO graph_neg_cache (pair_hash, rule_kind, decided_at, expires_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT(pair_hash) DO UPDATE SET
                rule_kind = EXCLUDED.rule_kind,
                decided_at = EXCLUDED.decided_at,
                expires_at = EXCLUDED.expires_at",
            &[
                &record.pair_hash,
                &record.rule_kind,
                &record.decided_at,
                &record.expires_at,
            ],
        )?;
        Ok(())
    }

    fn has_graph_neg_cache(
        &self,
        pair_hash: &str,
        rule_kind: &str,
        now_iso: &str,
    ) -> Result<bool> {
        let mut client = self.lock_client()?;
        let row = client.query_one(
            "SELECT COUNT(*) FROM graph_neg_cache
             WHERE pair_hash = $1 AND rule_kind = $2
               AND (expires_at IS NULL OR expires_at = '' OR expires_at > $3)",
            &[&pair_hash, &rule_kind, &now_iso],
        )?;
        let cnt: i64 = row.get(0);
        Ok(cnt > 0)
    }

    fn list_graph_neg_cache(&self, limit: usize) -> Result<Vec<GraphNegCacheRecord>> {
        let mut client = self.lock_client()?;
        let lim = if limit == 0 { 1000 } else { limit } as i64;
        let rows = client.query(
            "SELECT pair_hash, rule_kind, decided_at, expires_at
             FROM graph_neg_cache
             ORDER BY decided_at DESC, pair_hash ASC
             LIMIT $1",
            &[&lim],
        )?;
        let out = rows
            .into_iter()
            .map(|row| GraphNegCacheRecord {
                pair_hash: row.get(0),
                rule_kind: row.get(1),
                decided_at: row.get(2),
                expires_at: row.get(3),
            })
            .collect();
        Ok(out)
    }
}
