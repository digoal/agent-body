use anyhow::Result;

use crate::storage::capabilities::unsupported;
use crate::storage::models::*;
use crate::storage::{
    ArtifactRegistryStore, AssetSegmentStore, AuditStore, BenchmarkStore, ContinuityStore,
    CoordinationStore, EventLogStore, FactEdgeLookupStore, MemoryGovernanceStore, MemoryTouchStore,
    MeshStore, SessionChangesStore, VitalsStatsStore,
};

/// 存储提供者核心 SPI 契约 (Storage Provider Service Provider Interface)
/// 支撑多后端适配（SQLite / PostgreSQL / DuckDB），统一规范全文、标量、图与任务流存储接口。
/// 约束（R6-2 T4）：核心方法列表只拆不增；外围领域能力已剥离至 `capabilities.rs` 窄能力 trait。
pub trait StorageProvider:
    EventLogStore
    + AuditStore
    + CoordinationStore
    + MemoryGovernanceStore
    + MemoryTouchStore
    + BenchmarkStore
    + MeshStore
    + ContinuityStore
    + VitalsStatsStore
    + SessionChangesStore
    + AssetSegmentStore
    + ArtifactRegistryStore
    + FactEdgeLookupStore
    + std::any::Any
    + Send
    + Sync
{
    // ─── 生命周期与元数据 ───────────────────────────────────────────────
    fn init(&self) -> Result<()>;
    fn provider_name(&self) -> &'static str;
    fn list_created_at_map(&self, _table: &str) -> Result<std::collections::HashMap<String, String>> {
        unsupported("StorageProvider", "list_created_at_map")
    }

    // ─── Placement Rules ─────────────────────────────────────────────
    fn get_placement_rules(&self) -> Result<Vec<PlacementRule>>;
    fn insert_placement_rule(&self, rule: &PlacementRule) -> Result<()>;

    // ─── Scan Policies ───────────────────────────────────────────────
    fn get_scan_policies(&self) -> Result<Vec<ScanPolicy>>;
    fn upsert_scan_policy(&self, _policy: &ScanPolicy) -> Result<()> {
        unsupported("StorageProvider", "upsert_scan_policy")
    }
    fn delete_scan_policy(&self, _id: &str, _path_pattern: &str) -> Result<()> {
        unsupported("StorageProvider", "delete_scan_policy")
    }

    // ─── Assets ──────────────────────────────────────────────────────
    fn upsert_asset(&self, asset: &AssetRecord) -> Result<()>;
    fn get_asset_by_path(&self, path: &str) -> Result<Option<AssetRecord>>;
    fn search_assets_fts(&self, query: &str, limit: usize) -> Result<Vec<AssetRecord>>;
    fn list_assets(&self, limit: usize) -> Result<Vec<AssetRecord>>;
    fn update_asset_content(&self, _path: &str, _content_text: &str) -> Result<()> {
        unsupported("StorageProvider", "update_asset_content")
    }
    fn get_asset_content(&self, _path: &str) -> Result<Option<String>> {
        unsupported("StorageProvider", "get_asset_content")
    }
    fn search_assets_fuzzy_db(
        &self,
        query: &str,
        limit: usize,
        _use_index: bool,
        scope_path: Option<&str>,
    ) -> Result<Vec<DbFuzzyAssetHit>> {
        let fts = self.search_assets_fts(query, limit)?;
        let out = fts
            .into_iter()
            .filter(|a| scope_path.map(|s| a.path.starts_with(s)).unwrap_or(true))
            .enumerate()
            .map(|(idx, asset)| DbFuzzyAssetHit {
                asset,
                match_mode: "db_fuzzy_scan".to_string(),
                rank_score: 1.0 / (idx as f64 + 1.0),
                matched_line: None,
                matched_snippet: None,
            })
            .collect();
        Ok(out)
    }
    fn search_assets_scalar_db(
        &self,
        filter: &AssetScalarFilter,
        limit: usize,
    ) -> Result<Vec<AssetRecord>> {
        let mut out = Vec::new();
        for asset in self.list_assets(limit.saturating_mul(20).max(5000))? {
            if asset.status != "active" {
                continue;
            }
            if let Some(ref sc) = filter.scope_path {
                if !asset.path.starts_with(sc.as_str()) {
                    continue;
                }
            }
            if let Some(ref at) = filter.asset_type {
                if !asset.asset_type.eq_ignore_ascii_case(at) {
                    continue;
                }
            }
            out.push(asset);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }
    fn search_assets_vector_db(
        &self,
        _query_vec: &[f32],
        _min_sim: f32,
        _limit: usize,
        _scope_path: Option<&str>,
    ) -> Result<Vec<(AssetRecord, f32)>> {
        unsupported("StorageProvider", "search_assets_vector_db")
    }
    fn set_fuzzy_index_enabled(&self, _enabled: bool) -> Result<bool> {
        unsupported("StorageProvider", "set_fuzzy_index_enabled")
    }

    // ─── Active Processes ────────────────────────────────────────────
    fn replace_active_processes(&self, procs: &[ActiveProcessRecord]) -> Result<()>;
    fn list_active_processes(&self) -> Result<Vec<ActiveProcessRecord>>;

    // ─── Memories ────────────────────────────────────────────────────
    fn insert_memory(&self, mem: &MemoryRecord) -> Result<()>;
    fn search_memories_fts(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>>;
    fn search_memories_fuzzy_db(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.search_memories_fts(query, limit)
    }
    fn list_all_active_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>>;
    fn list_all_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.list_all_active_memories(limit)
    }
    fn update_memory_status(&self, memory_id: &str, status: &str) -> Result<usize>;
    fn archive_expired_memories(&self) -> Result<usize> {
        let mut archived = 0usize;
        for memory in self.list_all_memories(100_000)? {
            if memory.status == "active" && memory.is_expired() {
                archived += self.update_memory_status(&memory.id, "archived")?;
            }
        }
        Ok(archived)
    }

    // ─── Changes ─────────────────────────────────────────────────────
    fn record_change(&self, change: &ChangeRecord) -> Result<()>;
    fn list_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>>;

    // ─── Links & Dependencies ────────────────────────────────────────
    fn add_link(&self, link: &LinkRecord) -> Result<()>;
    fn delete_link(&self, id: i64) -> Result<()>;
    fn delete_links_for_target(&self, target_id: &str) -> Result<usize>;
    fn delete_auto_links_for_source(&self, source_id: &str) -> Result<usize>;
    fn update_link_target(&self, source_id: &str, old_target: &str, new_target: &str) -> Result<usize>;
    fn query_links_for_node(&self, node_type: &str, node_id: &str) -> Result<Vec<LinkRecord>>;
    fn query_links_for_prefix(&self, node_type: &str, prefix: &str) -> Result<Vec<LinkRecord>>;
    fn list_all_links(&self, limit: usize) -> Result<Vec<LinkRecord>>;

    // ─── Scan Jobs (断点续扫状态机) ──────────────────────────────────
    fn create_scan_job(&self, job: &ScanJobRecord) -> Result<()>;
    fn update_scan_job(&self, job: &ScanJobRecord) -> Result<()>;
    fn get_scan_job(&self, id: &str) -> Result<Option<ScanJobRecord>>;
    fn list_scan_jobs(&self, limit: usize) -> Result<Vec<ScanJobRecord>>;
    fn get_active_scan_job(&self) -> Result<Option<ScanJobRecord>>;

    // ─── Fact Property Graph (宿主机实体属性图) ──────────────────────
    fn upsert_fact_node(&self, node: &FactNodeRecord) -> Result<()>;
    fn upsert_fact_edge(&self, edge: &FactEdgeRecord) -> Result<()>;
    fn get_fact_node(&self, id: &str) -> Result<Option<FactNodeRecord>>;
    fn find_fact_nodes_by_name(&self, name: &str) -> Result<Vec<FactNodeRecord>>;
    fn traverse_fact_graph(&self, root_id: &str, max_hops: usize) -> Result<SubGraph>;
    fn traverse_fact_graph_filtered(
        &self,
        root_id: &str,
        max_hops: usize,
        min_weight: f32,
        tiers: Option<&[&str]>,
    ) -> Result<SubGraph> {
        let mut sub = self.traverse_fact_graph(root_id, max_hops)?;
        sub.edges.retain(|e| {
            !e.is_quarantined()
                && e.weight >= min_weight
                && tiers
                    .map(|ts| ts.iter().any(|t| *t == e.evidence_tier))
                    .unwrap_or(true)
        });
        let reachable: std::collections::HashSet<String> = {
            let mut adj: std::collections::HashMap<&str, Vec<&str>> =
                std::collections::HashMap::new();
            for e in &sub.edges {
                adj.entry(e.source_id.as_str())
                    .or_default()
                    .push(e.target_id.as_str());
                adj.entry(e.target_id.as_str())
                    .or_default()
                    .push(e.source_id.as_str());
            }
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut queue: std::collections::VecDeque<&str> = std::collections::VecDeque::new();
            seen.insert(root_id.to_string());
            queue.push_back(root_id);
            while let Some(cur) = queue.pop_front() {
                if let Some(neighbors) = adj.get(cur) {
                    for &next in neighbors {
                        if seen.insert(next.to_string()) {
                            queue.push_back(next);
                        }
                    }
                }
            }
            seen
        };
        sub.edges.retain(|e| {
            reachable.contains(e.source_id.as_str()) && reachable.contains(e.target_id.as_str())
        });
        sub.nodes.retain(|n| reachable.contains(n.id.as_str()));
        Ok(sub)
    }
    fn list_all_fact_nodes(&self, limit: usize) -> Result<Vec<FactNodeRecord>>;
    fn list_fact_nodes_by_type(&self, node_type: &str, limit: usize) -> Result<Vec<FactNodeRecord>>;
    fn list_all_fact_edges(&self, limit: usize) -> Result<Vec<FactEdgeRecord>>;
    fn delete_fact_node(&self, _id: &str) -> Result<usize> {
        unsupported("StorageProvider", "delete_fact_node")
    }
    fn delete_fact_edges_by_tier(&self, _tier: &str) -> Result<usize> {
        unsupported("StorageProvider", "delete_fact_edges_by_tier")
    }

    // ─── Embedding Vectors (Phase 29 全链路向量存储) ───────────────────
    fn update_asset_embedding(&self, _path: &str, _embedding: &[f32]) -> Result<()> {
        unsupported("StorageProvider", "update_asset_embedding")
    }
    fn get_asset_embedding(&self, _path: &str) -> Result<Vec<f32>> {
        unsupported("StorageProvider", "get_asset_embedding")
    }
    fn update_fact_node_embedding(&self, _id: &str, _embedding: &[f32]) -> Result<()> {
        unsupported("StorageProvider", "update_fact_node_embedding")
    }
    fn get_fact_node_embedding(&self, _id: &str) -> Result<Vec<f32>> {
        unsupported("StorageProvider", "get_fact_node_embedding")
    }

    // ─── Ecosystem Catalogs & External Service Contacts (Phase 16) ────
    fn upsert_mcp_catalog(&self, rec: &McpCatalogRecord) -> Result<()>;
    fn list_mcp_catalog(&self) -> Result<Vec<McpCatalogRecord>>;
    fn search_mcp_catalog(&self, query: &str, limit: usize) -> Result<Vec<McpCatalogRecord>>;
    fn upsert_skill_catalog(&self, rec: &SkillCatalogRecord) -> Result<()>;
    fn list_skills_catalog(&self) -> Result<Vec<SkillCatalogRecord>>;
    fn search_skills_catalog(&self, query: &str, limit: usize) -> Result<Vec<SkillCatalogRecord>>;
    fn upsert_external_service(&self, rec: &ExternalServiceRecord) -> Result<()>;
    fn list_external_services(&self, category: Option<&str>) -> Result<Vec<ExternalServiceRecord>>;
    fn search_external_services(&self, query: &str, limit: usize) -> Result<Vec<ExternalServiceRecord>>;
}
