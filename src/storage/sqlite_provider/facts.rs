use super::SqliteStorageProvider;
use crate::storage::spi::StorageProvider;
use anyhow::{Result};
use rusqlite::params;
use crate::storage::models::*;

impl SqliteStorageProvider {
    pub(super) fn impl_add_link(&self, link: &LinkRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO links (source_type, source_id, target_type, target_id, relation, confidence, auto_discovered, line_number, snippet, provenance)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(source_type, source_id, target_type, target_id, relation) DO UPDATE SET
                confidence = excluded.confidence,
                line_number = excluded.line_number,
                snippet = excluded.snippet,
                provenance = excluded.provenance",
            params![
                link.source_type,
                link.source_id,
                link.target_type,
                link.target_id,
                link.relation,
                link.confidence,
                link.auto_discovered as i32,
                link.line_number,
                link.snippet,
                link.provenance.as_deref().unwrap_or("static_scan"),
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_delete_link(&self, id: i64) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM links WHERE id = ?1", params![id])?;
        Ok(())
    }


    pub(super) fn impl_delete_links_for_target(&self, target_id: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let count = conn.execute("DELETE FROM links WHERE target_id = ?1", params![target_id])?;
        Ok(count)
    }


    pub(super) fn impl_delete_auto_links_for_source(&self, source_id: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let count = conn.execute(
            "DELETE FROM links WHERE source_id = ?1 AND auto_discovered = 1",
            params![source_id],
        )?;
        Ok(count)
    }


    pub(super) fn impl_update_link_target(&self, source_id: &str, old_target: &str, new_target: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let count = conn.execute(
            "UPDATE links SET target_id = ?3 WHERE source_id = ?1 AND target_id = ?2",
            params![source_id, old_target, new_target],
        )?;
        Ok(count)
    }


    fn row_to_link_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<LinkRecord> {
        let auto_disc: i32 = row.get(7)?;
        Ok(LinkRecord {
            id: Some(row.get(0)?),
            source_type: row.get(1)?,
            source_id: row.get(2)?,
            target_type: row.get(3)?,
            target_id: row.get(4)?,
            relation: row.get(5)?,
            confidence: row.get(6)?,
            auto_discovered: auto_disc != 0,
            line_number: row.get(8)?,
            snippet: row.get(9)?,
            provenance: row.get(10)?,
            created_at: Some(row.get(11)?),
        })
    }

    pub(super) fn impl_query_links_for_node(&self, node_type: &str, node_id: &str) -> Result<Vec<LinkRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_type, source_id, target_type, target_id, relation, confidence, auto_discovered, line_number, snippet, provenance, created_at
             FROM links
             WHERE (source_type = ?1 AND source_id = ?2) OR (target_type = ?1 AND target_id = ?2)
             ORDER BY created_at DESC"
        )?;

        let rows = stmt
            .query_map(params![node_type, node_id], Self::row_to_link_record)?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    pub(super) fn impl_query_links_for_prefix(&self, node_type: &str, prefix: &str) -> Result<Vec<LinkRecord>> {
        let base = prefix.trim_end_matches('/');
        if base.is_empty() {
            return Ok(Vec::new());
        }
        let dir_prefix = format!("{}/", base);
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_type, source_id, target_type, target_id, relation, confidence, auto_discovered, line_number, snippet, provenance, created_at
             FROM links
             WHERE (source_type = ?1 AND substr(source_id, 1, length(?2)) = ?2)
                OR (target_type = ?1 AND substr(target_id, 1, length(?2)) = ?2)
             ORDER BY created_at DESC"
        )?;

        let rows = stmt
            .query_map(params![node_type, dir_prefix], Self::row_to_link_record)?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_list_all_links(&self, limit: usize) -> Result<Vec<LinkRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_type, source_id, target_type, target_id, relation, confidence, auto_discovered, line_number, snippet, provenance, created_at
             FROM links
             ORDER BY created_at DESC
             LIMIT ?1"
        )?;

        let rows = stmt.query_map(params![limit as i64], |row| {
            let auto_disc: i32 = row.get(7)?;
            Ok(LinkRecord {
                id: Some(row.get(0)?),
                source_type: row.get(1)?,
                source_id: row.get(2)?,
                target_type: row.get(3)?,
                target_id: row.get(4)?,
                relation: row.get(5)?,
                confidence: row.get(6)?,
                auto_discovered: auto_disc != 0,
                line_number: row.get(8)?,
                snippet: row.get(9)?,
                provenance: row.get(10)?,
                created_at: Some(row.get(11)?),
            })
        })?.collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }


    pub(super) fn impl_upsert_fact_node(&self, node: &FactNodeRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let props_str = serde_json::to_string(&node.properties)?;
        conn.execute(
            "INSERT INTO fact_nodes (id, node_type, name, label, properties, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
             ON CONFLICT(id) DO UPDATE SET
                node_type = excluded.node_type,
                name = excluded.name,
                label = excluded.label,
                properties = excluded.properties,
                updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')",
            params![node.id, node.node_type, node.name, node.label, props_str],
        )?;
        Ok(())
    }


    pub(super) fn impl_upsert_fact_edge(&self, edge: &FactEdgeRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let effective = if edge.has_explicit_epistemic_metadata() {
            edge.clone()
        } else {
            let mut stmt = conn.prepare(
                "SELECT properties, confidence, evidence_tier, weight, direction_kind
                 FROM fact_edges
                 WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3
                 LIMIT 1",
            )?;
            let mut rows = stmt.query(params![edge.source_id, edge.target_id, edge.relation])?;
            if let Some(row) = rows.next()? {
                let props_str: String = row.get(0)?;
                let existing = FactEdgeRecord {
                    id: None,
                    source_id: edge.source_id.clone(),
                    target_id: edge.target_id.clone(),
                    relation: edge.relation.clone(),
                    properties: serde_json::from_str(&props_str)
                        .unwrap_or_else(|_| serde_json::json!({})),
                    confidence: row.get(1)?,
                    evidence_tier: row.get(2)?,
                    weight: row.get(3)?,
                    direction_kind: row.get(4)?,
                    updated_at: None,
                };
                FactEdgeRecord::merge_with_existing_epistemic(&existing, edge)
            } else {
                edge.clone()
            }
        };
        let props_str = serde_json::to_string(&effective.properties)?;
        conn.execute(
            "INSERT INTO fact_edges (source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
             ON CONFLICT(source_id, target_id, relation) DO UPDATE SET
                properties = excluded.properties,
                confidence = excluded.confidence,
                evidence_tier = excluded.evidence_tier,
                weight = excluded.weight,
                direction_kind = excluded.direction_kind,
                updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now')",
            params![
                effective.source_id,
                effective.target_id,
                effective.relation,
                props_str,
                effective.confidence,
                effective.evidence_tier,
                effective.weight,
                effective.direction_kind,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_fact_node(&self, id: &str) -> Result<Option<FactNodeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, node_type, name, label, properties, updated_at FROM fact_nodes WHERE id = ?1"
        )?;

        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            let props_str: String = row.get(4)?;
            let properties: serde_json::Value = serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
            Ok(Some(FactNodeRecord {
                id: row.get(0)?,
                node_type: row.get(1)?,
                name: row.get(2)?,
                label: row.get(3)?,
                properties,
                updated_at: row.get(5)?,
            }))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_find_fact_nodes_by_name(&self, name: &str) -> Result<Vec<FactNodeRecord>> {
        let conn = self.lock_conn()?;
        let mut results = Vec::new();
        let mut seen = std::collections::HashSet::new();

        // 先走 idx_fact_nodes_name 等值/大小写无关前缀命中，避免高基数全表 LIKE 退化
        let mut exact_stmt = conn.prepare(
            "SELECT id, node_type, name, label, properties, updated_at FROM fact_nodes
             WHERE name = ?1 LIMIT 24"
        )?;
        let exact_rows = exact_stmt.query_map(params![name], |row| {
            let props_str: String = row.get(4)?;
            let properties: serde_json::Value = serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
            Ok(FactNodeRecord {
                id: row.get(0)?,
                node_type: row.get(1)?,
                name: row.get(2)?,
                label: row.get(3)?,
                properties,
                updated_at: row.get(5)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;
        for n in exact_rows {
            if seen.insert(n.id.clone()) {
                results.push(n);
            }
        }

        if results.len() < 24 {
            let rem = (36usize.saturating_sub(results.len())).max(12) as i64;
            let mut stmt = conn.prepare(
                "SELECT id, node_type, name, label, properties, updated_at FROM fact_nodes 
                 WHERE name LIKE ?1 OR label LIKE ?1 LIMIT ?2"
            )?;
            let pattern = format!("%{}%", name);
            let nodes = stmt.query_map(params![pattern, rem], |row| {
                let props_str: String = row.get(4)?;
                let properties: serde_json::Value = serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
                Ok(FactNodeRecord {
                    id: row.get(0)?,
                    node_type: row.get(1)?,
                    name: row.get(2)?,
                    label: row.get(3)?,
                    properties,
                    updated_at: row.get(5)?,
                })
            })?.collect::<Result<Vec<_>, _>>()?;
            for n in nodes {
                if seen.insert(n.id.clone()) {
                    results.push(n);
                }
            }
        }

        Ok(results)
    }


    pub(super) fn impl_traverse_fact_graph(&self, root_id: &str, max_hops: usize) -> Result<SubGraph> {
        let root = match self.get_fact_node(root_id)? {
            Some(r) => r,
            None => return Ok(SubGraph::default()),
        };

        let conn = self.lock_conn()?;
        let mut visited_node_ids = std::collections::HashSet::new();
        visited_node_ids.insert(root_id.to_string());

        let mut current_frontier = vec![root_id.to_string()];
        let mut collected_edges = Vec::new();
        let mut edge_stmt = conn.prepare(
            "SELECT id, source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at
             FROM fact_edges
             WHERE source_id = ?1 OR target_id = ?1
             ORDER BY weight DESC, confidence DESC
             LIMIT 128"
        )?;

        for _ in 0..max_hops {
            if current_frontier.is_empty() || visited_node_ids.len() >= 384 {
                break;
            }
            let mut next_frontier = Vec::new();

            for node_id in &current_frontier {
                if visited_node_ids.len() >= 384 {
                    break;
                }
                let edges = edge_stmt.query_map(params![node_id], |row| {
                    let props_str: String = row.get(4)?;
                    let props = serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
                    Ok(FactEdgeRecord {
                        id: Some(row.get(0)?),
                        source_id: row.get(1)?,
                        target_id: row.get(2)?,
                        relation: row.get(3)?,
                        properties: props,
                        confidence: row.get(5)?,
                        evidence_tier: row.get(6)?,
                        weight: row.get(7)?,
                        direction_kind: row.get(8)?,
                        updated_at: row.get(9)?,
                    })
                })?.collect::<Result<Vec<_>, _>>()?;

                for e in edges {
                    let other_id = if &e.source_id == node_id {
                        &e.target_id
                    } else {
                        &e.source_id
                    };

                    if visited_node_ids.len() < 384 && !visited_node_ids.contains(other_id) {
                        visited_node_ids.insert(other_id.clone());
                        next_frontier.push(other_id.clone());
                    }
                    if !collected_edges.iter().any(|existing: &FactEdgeRecord| {
                        existing.source_id == e.source_id && existing.target_id == e.target_id && existing.relation == e.relation
                    }) {
                        collected_edges.push(e);
                    }
                }
            }
            current_frontier = next_frontier;
        }

        let mut collected_nodes = Vec::new();
        let mut node_stmt = conn.prepare(
            "SELECT id, node_type, name, label, properties, updated_at FROM fact_nodes WHERE id = ?1"
        )?;
        for nid in &visited_node_ids {
            let mut rows = node_stmt.query(params![nid])?;
            if let Some(row) = rows.next()? {
                let props_str: String = row.get(4)?;
                let properties: serde_json::Value = serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
                collected_nodes.push(FactNodeRecord {
                    id: row.get(0)?,
                    node_type: row.get(1)?,
                    name: row.get(2)?,
                    label: row.get(3)?,
                    properties,
                    updated_at: row.get(5)?,
                });
            }
        }

        Ok(SubGraph {
            root_node: Some(root),
            nodes: collected_nodes,
            edges: collected_edges,
        })
    }


    fn row_to_fact_node_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<FactNodeRecord> {
        let props_str: String = row.get(4)?;
        let properties: serde_json::Value =
            serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
        Ok(FactNodeRecord {
            id: row.get(0)?,
            node_type: row.get(1)?,
            name: row.get(2)?,
            label: row.get(3)?,
            properties,
            updated_at: row.get(5)?,
        })
    }

    pub(super) fn impl_list_all_fact_nodes(&self, limit: usize) -> Result<Vec<FactNodeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, node_type, name, label, properties, updated_at FROM fact_nodes ORDER BY id LIMIT ?1"
        )?;
        let nodes = stmt
            .query_map(params![limit as i64], Self::row_to_fact_node_record)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(nodes)
    }

    pub(super) fn impl_list_fact_nodes_by_type(&self, node_type: &str, limit: usize) -> Result<Vec<FactNodeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, node_type, name, label, properties, updated_at FROM fact_nodes WHERE node_type = ?1 ORDER BY id LIMIT ?2"
        )?;
        let nodes = stmt
            .query_map(params![node_type, limit as i64], Self::row_to_fact_node_record)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(nodes)
    }


    pub(super) fn impl_list_all_fact_edges(&self, limit: usize) -> Result<Vec<FactEdgeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at FROM fact_edges ORDER BY id LIMIT ?1"
        )?;
        let edges = stmt.query_map(params![limit as i64], |row| {
            let props_str: String = row.get(4)?;
            let properties: serde_json::Value = serde_json::from_str(&props_str).unwrap_or(serde_json::json!({}));
            Ok(FactEdgeRecord {
                id: Some(row.get(0)?),
                source_id: row.get(1)?,
                target_id: row.get(2)?,
                relation: row.get(3)?,
                properties,
                confidence: row.get(5)?,
                evidence_tier: row.get(6)?,
                weight: row.get(7)?,
                direction_kind: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;
        Ok(edges)
    }


    pub(super) fn impl_delete_fact_node(&self, id: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM fact_edges WHERE source_id = ?1 OR target_id = ?1",
            params![id],
        )?;
        let affected = conn.execute("DELETE FROM fact_nodes WHERE id = ?1", params![id])?;
        Ok(affected)
    }


    pub(super) fn impl_delete_fact_edges_by_tier(&self, tier: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM fact_edges WHERE evidence_tier = ?1",
            params![tier],
        )?;
        Ok(affected)
    }

    /// 精确删除单条事实图谱边（不扩大 StorageProvider 66 方法契约）
    pub fn delete_fact_edge(
        &self,
        source_id: &str,
        target_id: &str,
        relation: &str,
    ) -> Result<usize> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM fact_edges WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3",
            params![source_id, target_id, relation],
        )?;
        Ok(affected)
    }

    /// 按可选端点与关系过滤查询事实图谱边（不扩大 StorageProvider 66 方法契约）
    pub fn list_fact_edges(
        &self,
        relation: Option<&str>,
        source_id: Option<&str>,
        target_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<FactEdgeRecord>> {
        let conn = self.lock_conn()?;
        let mut clauses: Vec<String> = Vec::new();
        let mut param_vals: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(rel) = relation.map(str::trim).filter(|s| !s.is_empty()) {
            param_vals.push(Box::new(rel.to_string()));
            clauses.push(format!("relation = ?{}", param_vals.len()));
        }
        if let Some(src) = source_id.map(str::trim).filter(|s| !s.is_empty()) {
            param_vals.push(Box::new(src.to_string()));
            clauses.push(format!("source_id = ?{}", param_vals.len()));
        }
        if let Some(dst) = target_id.map(str::trim).filter(|s| !s.is_empty()) {
            param_vals.push(Box::new(dst.to_string()));
            clauses.push(format!("target_id = ?{}", param_vals.len()));
        }

        let clamped_limit = limit.clamp(1, 500) as i64;
        param_vals.push(Box::new(clamped_limit));
        let limit_idx = param_vals.len();

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT id, source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at
             FROM fact_edges {} ORDER BY updated_at DESC, id DESC LIMIT ?{}",
            where_sql, limit_idx
        );

        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = param_vals.iter().map(|b| b.as_ref()).collect();
        let edges = stmt
            .query_map(refs.as_slice(), |row| {
                let props_str: String = row.get(4)?;
                let properties: serde_json::Value =
                    serde_json::from_str(&props_str).unwrap_or_else(|_| serde_json::json!({}));
                Ok(FactEdgeRecord {
                    id: Some(row.get(0)?),
                    source_id: row.get(1)?,
                    target_id: row.get(2)?,
                    relation: row.get(3)?,
                    properties,
                    confidence: row.get(5)?,
                    evidence_tier: row.get(6)?,
                    weight: row.get(7)?,
                    direction_kind: row.get(8)?,
                    updated_at: row.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(edges)
    }


    pub(super) fn impl_update_fact_node_embedding(&self, id: &str, embedding: &[f32]) -> Result<()> {
        let conn = self.lock_conn()?;
        let emb_blob = super::encode_embedding_blob(embedding);
        conn.execute(
            "UPDATE fact_nodes SET embedding = ?1, updated_at = strftime('%Y-%m-%dT%H:%M:%f+00:00','now') WHERE id = ?2",
            params![emb_blob, id],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_fact_node_embedding(&self, id: &str) -> Result<Vec<f32>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT embedding FROM fact_nodes WHERE id = ?1")?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(super::decode_embedding_value(row.get_ref(0)?))
        } else {
            Ok(Vec::new())
        }
    }

    // ─── Multi-Agent Coordination Locks (多 Agent 协作锁) ────────────

}

impl crate::storage::VitalsStatsStore for SqliteStorageProvider {
    fn vitals_snapshot_stats(&self) -> Result<(crate::storage::AssetVitalsStats, crate::storage::FactGraphCounts)> {
        let conn = self.lock_conn()?;
        let (total, with_desc): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN description IS NOT NULL AND TRIM(description) <> '' THEN 1 ELSE 0 END), 0) FROM assets",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let (total_nodes, total_edges, project_nodes, connected_project_nodes): (i64, i64, i64, i64) = conn.query_row(
            "SELECT
                (SELECT COUNT(*) FROM fact_nodes),
                (SELECT COUNT(*) FROM fact_edges),
                (SELECT COUNT(*) FROM fact_nodes WHERE node_type = 'project'),
                (SELECT COUNT(*) FROM fact_nodes n WHERE n.node_type = 'project' AND EXISTS (SELECT 1 FROM fact_edges e WHERE e.source_id = n.id OR e.target_id = n.id))",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        Ok((
            crate::storage::AssetVitalsStats {
                total_assets: total.max(0) as usize,
                assets_with_description: with_desc.max(0) as usize,
            },
            crate::storage::FactGraphCounts {
                total_nodes: total_nodes.max(0) as usize,
                total_edges: total_edges.max(0) as usize,
                project_nodes: project_nodes.max(0) as usize,
                connected_project_nodes: connected_project_nodes.max(0) as usize,
            },
        ))
    }
}

impl crate::storage::SessionChangesStore for SqliteStorageProvider {
    fn query_changes(
        &self,
        query: crate::storage::ChangeQuery<'_>,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        match query {
            crate::storage::ChangeQuery::BySession(sid) => self.impl_list_changes_by_session(sid, limit),
            crate::storage::ChangeQuery::BeforeIso(before_iso) => {
                self.impl_list_changes_before(before_iso, limit)
            }
            crate::storage::ChangeQuery::SinceIso(since_iso) => {
                self.impl_list_changes_since(since_iso, limit)
            }
        }
    }

    fn prune_old_changes(&self, before_iso: &str) -> Result<usize> {
        self.impl_prune_old_changes(before_iso)
    }
}

impl crate::storage::FactEdgeLookupStore for SqliteStorageProvider {
    fn get_fact_edge(
        &self,
        source_id: &str,
        target_id: &str,
        relation: &str,
    ) -> Result<Option<FactEdgeRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_id, target_id, relation, properties, confidence, evidence_tier, weight, direction_kind, updated_at
             FROM fact_edges
             WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3
             LIMIT 1",
        )?;
        let mut rows = stmt.query(params![source_id, target_id, relation])?;
        if let Some(row) = rows.next()? {
            let props_str: String = row.get(4)?;
            let properties: serde_json::Value =
                serde_json::from_str(&props_str).unwrap_or_else(|_| serde_json::json!({}));
            Ok(Some(FactEdgeRecord {
                id: Some(row.get(0)?),
                source_id: row.get(1)?,
                target_id: row.get(2)?,
                relation: row.get(3)?,
                properties,
                confidence: row.get(5)?,
                evidence_tier: row.get(6)?,
                weight: row.get(7)?,
                direction_kind: row.get(8)?,
                updated_at: row.get(9)?,
            }))
        } else {
            Ok(None)
        }
    }
}
