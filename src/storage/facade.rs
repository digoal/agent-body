use super::*;

impl Storage {

    // ─── Placement Rules ─────────────────────────────────────────────

    pub fn get_placement_rules(&self) -> Result<Vec<PlacementRule>> {
        self.provider.get_placement_rules()
    }

    pub fn insert_placement_rule(&self, rule: &PlacementRule) -> Result<()> {
        self.provider.insert_placement_rule(rule)
    }

    // ─── Scan Policies ───────────────────────────────────────────────

    pub fn get_scan_policies(&self) -> Result<Vec<ScanPolicy>> {
        self.provider.get_scan_policies()
    }

    pub fn upsert_scan_policy(&self, policy: &ScanPolicy) -> Result<()> {
        self.provider.upsert_scan_policy(policy)
    }

    pub fn delete_scan_policy(&self, id: &str, path_pattern: &str) -> Result<()> {
        self.provider.delete_scan_policy(id, path_pattern)
    }

    // ─── Assets ──────────────────────────────────────────────────────

    pub fn upsert_asset(&self, asset: &AssetRecord) -> Result<()> {
        self.provider.upsert_asset(asset)?;
        if let Some(ref bus) = self.event_bus {
            let _delivered = bus.emit(crate::hooks::BodyEvent::AssetRegistered {
                path: asset.path.clone(),
                object_type: asset.asset_type.clone(),
                owner: asset.owner.clone(),
                security_level: asset.security_level.clone(),
                timestamp: chrono::Local::now().to_rfc3339(),
            });
        }
        Ok(())
    }

    pub fn get_asset_by_path(&self, path: &str) -> Result<Option<AssetRecord>> {
        self.provider.get_asset_by_path(path)
    }

    pub fn search_assets_fts(&self, query: &str, limit: usize) -> Result<Vec<AssetRecord>> {
        self.provider.search_assets_fts(query, limit)
    }

    pub fn list_assets(&self, limit: usize) -> Result<Vec<AssetRecord>> {
        self.provider.list_assets(limit)
    }

    pub fn update_asset_content(&self, path: &str, content_text: &str) -> Result<()> {
        self.provider.update_asset_content(path, content_text)
    }

    pub fn get_asset_content(&self, path: &str) -> Result<Option<String>> {
        self.provider.get_asset_content(path)
    }

    pub fn search_assets_fuzzy_db(
        &self,
        query: &str,
        limit: usize,
        use_index: bool,
        scope_path: Option<&str>,
    ) -> Result<Vec<DbFuzzyAssetHit>> {
        self.provider.search_assets_fuzzy_db(query, limit, use_index, scope_path)
    }

    pub fn search_assets_scalar_db(
        &self,
        filter: &AssetScalarFilter,
        limit: usize,
    ) -> Result<Vec<AssetRecord>> {
        self.provider.search_assets_scalar_db(filter, limit)
    }

    pub fn search_assets_vector_db(
        &self,
        query_vec: &[f32],
        min_sim: f32,
        limit: usize,
        scope_path: Option<&str>,
    ) -> Result<Vec<(AssetRecord, f32)>> {
        self.provider.search_assets_vector_db(query_vec, min_sim, limit, scope_path)
    }

    pub fn set_fuzzy_index_enabled(&self, enabled: bool) -> Result<bool> {
        self.provider.set_fuzzy_index_enabled(enabled)
    }

    // ─── Active Processes ────────────────────────────────────────────

    pub fn replace_active_processes(&self, procs: &[ActiveProcessRecord]) -> Result<()> {
        self.provider.replace_active_processes(procs)
    }

    pub fn list_active_processes(&self) -> Result<Vec<ActiveProcessRecord>> {
        self.provider.list_active_processes()
    }

    // ─── Memories ────────────────────────────────────────────────────

    pub fn insert_memory(&self, mem: &MemoryRecord) -> Result<()> {
        self.provider.insert_memory(mem)?;
        if let Some(ref bus) = self.event_bus {
            let _delivered = bus.emit(crate::hooks::BodyEvent::MemoryAdded {
                memory_id: mem.id.clone(),
                memory_type: mem.memory_type.clone(),
                summary: mem.summary.clone(),
                tags: mem.tags.clone(),
                timestamp: chrono::Local::now().to_rfc3339(),
            });
        }
        Ok(())
    }

    pub fn search_memories_fts(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.provider.search_memories_fts(query, limit)
    }

    pub fn search_memories_fuzzy_db(&self, query: &str, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.provider.search_memories_fuzzy_db(query, limit)
    }

    pub fn touch_memories_accessed(&self, ids: &[&str]) -> Result<usize> {
        self.provider.touch_memories_accessed(ids)
    }

    pub fn get_memory_by_id(&self, id: &str) -> Result<Option<MemoryRecord>> {
        self.provider.get_memory_by_id(id)
    }

    pub fn list_quarantined_memories(
        &self,
        limit: usize,
        query: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        self.provider.list_quarantined_memories(limit, query)
    }

    pub fn list_all_active_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.provider.list_all_active_memories(limit)
    }

    pub fn list_all_memories(&self, limit: usize) -> Result<Vec<MemoryRecord>> {
        self.provider.list_all_memories(limit)
    }

    pub fn update_memory_status(&self, memory_id: &str, status: &str) -> Result<usize> {
        self.provider.update_memory_status(memory_id, status)
    }

    pub fn archive_expired_memories(&self) -> Result<usize> {
        self.provider.archive_expired_memories()
    }

    // ─── Changes ─────────────────────────────────────────────────────

    pub fn record_change(&self, change: &ChangeRecord) -> Result<()> {
        let mut sanitized = change.clone();
        sanitized.description = change
            .description
            .as_deref()
            .map(crate::scanner::metadata::SecretRedactor::redact_single_line);
        sanitized.details = crate::scanner::metadata::SecretRedactor::redact_json_value(&change.details);
        // Phase 85/Issue 14: 变更记录挂上环境身份与来源会话（details.agent_id + source_session）
        if let Some(id) = crate::body::agent_identity::current() {
            let sid = id.session_id.trim();
            if sanitized
                .source_session
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
                && !sid.is_empty()
            {
                sanitized.source_session = Some(sid.to_string());
            }
            if let Some(obj) = sanitized.details.as_object_mut() {
                obj.entry("agent_id").or_insert(serde_json::json!(id.agent_id));
            } else if sanitized.details.is_null() {
                sanitized.details = serde_json::json!({ "agent_id": id.agent_id });
            }
        }
        self.provider.record_change(&sanitized)
    }

    pub fn list_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>> {
        self.provider.list_changes(limit)
    }

    /// 按来源会话检索变更记录（空或空白 session_id 返回空列表，防止跨会话串台）
    pub fn list_changes_by_session(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<ChangeRecord>> {
        let sid = session_id.trim();
        if sid.is_empty() {
            return Ok(Vec::new());
        }
        self.provider.query_changes(ChangeQuery::BySession(sid), limit)
    }

    pub fn list_changes_before(&self, before_iso: &str, limit: usize) -> Result<Vec<ChangeRecord>> {
        self.provider.query_changes(ChangeQuery::BeforeIso(before_iso), limit)
    }

    pub fn list_changes_since(&self, since_iso: &str, limit: usize) -> Result<Vec<ChangeRecord>> {
        self.provider.query_changes(ChangeQuery::SinceIso(since_iso), limit)
    }

    pub fn prune_old_changes(&self, before_iso: &str) -> Result<usize> {
        self.provider.prune_old_changes(before_iso)
    }

    /// 跨 SQLite/PG/DuckDB 三端按精确路径或目录前缀注销资产（同步清理 asset_segments，不扩大 SPI 契约）
    pub fn delete_assets_by_path_or_prefix(
        &self,
        target: &str,
        prefix_mode: bool,
    ) -> Result<usize> {
        if let Some(sp) = self.sqlite.as_ref() {
            return sp.delete_assets_by_path_or_prefix(target, prefix_mode);
        }
        let any_ref: &dyn std::any::Any = self.provider.as_ref();
        if let Some(sp) = any_ref.downcast_ref::<SqliteStorageProvider>() {
            return sp.delete_assets_by_path_or_prefix(target, prefix_mode);
        }
        if let Some(pg) = any_ref.downcast_ref::<PgStorageProvider>() {
            return pg.delete_assets_by_path_or_prefix(target, prefix_mode);
        }
        if let Some(duck) = any_ref.downcast_ref::<DuckDbStorageProvider>() {
            return duck.delete_assets_by_path_or_prefix(target, prefix_mode);
        }
        anyhow::bail!(
            "delete_assets_by_path_or_prefix is not supported for storage provider '{}'",
            self.provider_name()
        )
    }

    /// 跨 SQLite/PG/DuckDB 三端剪枝指定根目录下磁盘已不存在的资产（同步清理 asset_segments，不扩大 SPI 契约）
    pub fn prune_missing_assets_under_root(
        &self,
        root: &str,
        keep_missing: bool,
    ) -> Result<usize> {
        if let Some(sp) = self.sqlite.as_ref() {
            return sp.prune_missing_assets_under_root(root, keep_missing);
        }
        let any_ref: &dyn std::any::Any = self.provider.as_ref();
        if let Some(sp) = any_ref.downcast_ref::<SqliteStorageProvider>() {
            return sp.prune_missing_assets_under_root(root, keep_missing);
        }
        if let Some(pg) = any_ref.downcast_ref::<PgStorageProvider>() {
            return pg.prune_missing_assets_under_root(root, keep_missing);
        }
        if let Some(duck) = any_ref.downcast_ref::<DuckDbStorageProvider>() {
            return duck.prune_missing_assets_under_root(root, keep_missing);
        }
        anyhow::bail!(
            "prune_missing_assets_under_root is not supported for storage provider '{}'",
            self.provider_name()
        )
    }

    /// 跨三端直接归档内容包含指定子串的 active 记忆（消除调用方全量 500 条缓存扫描盲区，不扩大 SPI 契约）
    pub fn archive_active_memories_containing(&self, needle: &str) -> Result<usize> {
        let needle = needle.trim();
        if needle.is_empty() {
            return Ok(0);
        }
        if let Some(sp) = self.sqlite.as_ref() {
            return sp.archive_active_memories_containing(needle);
        }
        let any_ref: &dyn std::any::Any = self.provider.as_ref();
        if let Some(sp) = any_ref.downcast_ref::<SqliteStorageProvider>() {
            return sp.archive_active_memories_containing(needle);
        }
        if let Some(pg) = any_ref.downcast_ref::<PgStorageProvider>() {
            return pg.archive_active_memories_containing(needle);
        }
        if let Some(duck) = any_ref.downcast_ref::<DuckDbStorageProvider>() {
            return duck.archive_active_memories_containing(needle);
        }
        let memories = self.list_all_active_memories(100_000)?;
        let mut archived = 0usize;
        for mem in memories {
            if mem.content.contains(needle) {
                archived += self.update_memory_status(&mem.id, "archived")?;
            }
        }
        Ok(archived)
    }

    // ─── Asset Segments (需求 2: 内容级切片与多模态语义元数据) ────────

    pub fn replace_asset_segments(
        &self,
        asset_path: &str,
        segments: &[AssetSegmentRecord],
    ) -> Result<usize> {
        self.provider.replace_asset_segments(asset_path, segments)
    }

    pub fn list_asset_segments(
        &self,
        asset_path: &str,
        limit: usize,
    ) -> Result<Vec<AssetSegmentRecord>> {
        self.provider.list_asset_segments(asset_path, limit)
    }

    pub fn search_asset_segments_fts(
        &self,
        query: &str,
        limit: usize,
        scope_path: Option<&str>,
    ) -> Result<Vec<AssetSegmentHit>> {
        self.provider
            .search_asset_segments_fts(query, limit, scope_path)
    }

    pub fn delete_asset_segments_for_path(&self, asset_path: &str) -> Result<usize> {
        self.provider.delete_asset_segments_for_path(asset_path)
    }

    // ─── Multi-Agent Artifacts (需求 5: 统一资产注册表与碰撞防重) ────

    pub fn upsert_agent_artifact(&self, rec: &AgentArtifactRecord) -> Result<()> {
        self.provider.upsert_agent_artifact(rec)
    }

    pub fn list_agent_artifacts(
        &self,
        artifact_kind: Option<&str>,
        status: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AgentArtifactRecord>> {
        self.provider
            .list_agent_artifacts(artifact_kind, status, limit)
    }

    pub fn get_agent_artifact(&self, id: &str) -> Result<Option<AgentArtifactRecord>> {
        self.provider.get_agent_artifact(id)
    }

    pub fn set_agent_artifact_canonical_state(
        &self,
        id: &str,
        is_canonical: bool,
        status: &str,
        metadata_json: &serde_json::Value,
    ) -> Result<bool> {
        self.provider
            .set_agent_artifact_canonical_state(id, is_canonical, status, metadata_json)
    }

    pub fn mark_missing_agent_artifacts_not_in(
        &self,
        source_agent: &str,
        active_ids: &[String],
    ) -> Result<usize> {
        self.provider
            .mark_missing_agent_artifacts_not_in(source_agent, active_ids)
    }

    // ─── Links & Dependencies ────────────────────────────────────────

    pub fn add_link(&self, link: &LinkRecord) -> Result<()> {
        self.provider.add_link(link)
    }

    pub fn delete_link(&self, id: i64) -> Result<()> {
        self.provider.delete_link(id)
    }

    pub fn delete_links_for_target(&self, target_id: &str) -> Result<usize> {
        self.provider.delete_links_for_target(target_id)
    }

    pub fn delete_auto_links_for_source(&self, source_id: &str) -> Result<usize> {
        self.provider.delete_auto_links_for_source(source_id)
    }

    pub fn update_link_target(&self, source_id: &str, old_target: &str, new_target: &str) -> Result<usize> {
        self.provider.update_link_target(source_id, old_target, new_target)
    }

    pub fn query_links_for_node(&self, node_type: &str, node_id: &str) -> Result<Vec<LinkRecord>> {
        self.provider.query_links_for_node(node_type, node_id)
    }

    pub fn query_links_for_prefix(&self, node_type: &str, prefix: &str) -> Result<Vec<LinkRecord>> {
        self.provider.query_links_for_prefix(node_type, prefix)
    }

    pub fn list_all_links(&self, limit: usize) -> Result<Vec<LinkRecord>> {
        self.provider.list_all_links(limit)
    }

    // ─── Scan Jobs ───────────────────────────────────────────────────

    pub fn create_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        self.provider.create_scan_job(job)
    }

    pub fn update_scan_job(&self, job: &ScanJobRecord) -> Result<()> {
        self.provider.update_scan_job(job)
    }

    pub fn get_scan_job(&self, id: &str) -> Result<Option<ScanJobRecord>> {
        self.provider.get_scan_job(id)
    }

    pub fn list_scan_jobs(&self, limit: usize) -> Result<Vec<ScanJobRecord>> {
        self.provider.list_scan_jobs(limit)
    }

    pub fn get_active_scan_job(&self) -> Result<Option<ScanJobRecord>> {
        self.provider.get_active_scan_job()
    }

    // ─── Fact Property Graph ──────────────────────────────────────────

    pub fn upsert_fact_node(&self, node: &FactNodeRecord) -> Result<()> {
        self.provider.upsert_fact_node(node)
    }

    pub fn upsert_fact_edge(&self, edge: &FactEdgeRecord) -> Result<()> {
        self.provider.upsert_fact_edge(edge)
    }

    pub fn get_fact_edge(
        &self,
        source_id: &str,
        target_id: &str,
        relation: &str,
    ) -> Result<Option<FactEdgeRecord>> {
        self.provider.get_fact_edge(source_id, target_id, relation)
    }

    pub fn get_fact_node(&self, id: &str) -> Result<Option<FactNodeRecord>> {
        self.provider.get_fact_node(id)
    }

    pub fn find_fact_nodes_by_name(&self, name: &str) -> Result<Vec<FactNodeRecord>> {
        self.provider.find_fact_nodes_by_name(name)
    }

    pub fn traverse_fact_graph(&self, root_id: &str, max_hops: usize) -> Result<SubGraph> {
        self.provider.traverse_fact_graph(root_id, max_hops)
    }

    pub fn traverse_fact_graph_filtered(
        &self,
        root_id: &str,
        max_hops: usize,
        min_weight: f32,
        tiers: Option<&[&str]>,
    ) -> Result<SubGraph> {
        self.provider
            .traverse_fact_graph_filtered(root_id, max_hops, min_weight, tiers)
    }

    pub fn list_all_fact_nodes(&self, limit: usize) -> Result<Vec<FactNodeRecord>> {
        self.provider.list_all_fact_nodes(limit)
    }

    pub fn list_fact_nodes_by_type(&self, node_type: &str, limit: usize) -> Result<Vec<FactNodeRecord>> {
        self.provider.list_fact_nodes_by_type(node_type, limit)
    }

    pub fn list_all_fact_edges(&self, limit: usize) -> Result<Vec<FactEdgeRecord>> {
        self.provider.list_all_fact_edges(limit)
    }

    pub fn delete_fact_node(&self, id: &str) -> Result<usize> {
        self.provider.delete_fact_node(id)
    }

    pub fn delete_fact_edges_by_tier(&self, tier: &str) -> Result<usize> {
        self.provider.delete_fact_edges_by_tier(tier)
    }

    /// 精确删除单条事实图谱边（跨 SQLite/PG/DuckDB 三端同源，不扩大 StorageProvider 66 方法契约）
    pub fn delete_fact_edge(
        &self,
        source_id: &str,
        target_id: &str,
        relation: &str,
    ) -> Result<usize> {
        if let Some(sp) = self.sqlite.as_ref() {
            return sp.delete_fact_edge(source_id, target_id, relation);
        }
        let any_ref: &dyn std::any::Any = self.provider.as_ref();
        if let Some(sp) = any_ref.downcast_ref::<SqliteStorageProvider>() {
            return sp.delete_fact_edge(source_id, target_id, relation);
        }
        if let Some(pg) = any_ref.downcast_ref::<PgStorageProvider>() {
            return pg.delete_fact_edge(source_id, target_id, relation);
        }
        if let Some(duck) = any_ref.downcast_ref::<DuckDbStorageProvider>() {
            return duck.delete_fact_edge(source_id, target_id, relation);
        }
        anyhow::bail!(
            "delete_fact_edge is not supported for storage provider '{}'",
            self.provider_name()
        )
    }

    // ─── Mesh Dialogues & Transfers (Phase 41) ───────────────────────

    pub fn insert_mesh_dialogue(&self, rec: &MeshDialogueRecord) -> Result<()> {
        self.provider.insert_mesh_dialogue(rec)
    }

    pub fn list_mesh_dialogues(&self, limit: usize) -> Result<Vec<MeshDialogueRecord>> {
        self.provider.list_mesh_dialogues(limit)
    }

    pub fn update_mesh_dialogue_status(&self, dialogue_id: &str, status: &str) -> Result<bool> {
        self.provider.update_mesh_dialogue_status(dialogue_id, status)
    }

    pub fn insert_mesh_transfer(&self, rec: &MeshTransferRecord) -> Result<()> {
        self.provider.insert_mesh_transfer(rec)
    }

    pub fn list_mesh_transfers(&self, limit: usize) -> Result<Vec<MeshTransferRecord>> {
        self.provider.list_mesh_transfers(limit)
    }

    pub fn update_mesh_transfer_status(
        &self,
        transfer_id: &str,
        status: &str,
        accepted_path: Option<&str>,
    ) -> Result<bool> {
        self.provider
            .update_mesh_transfer_status(transfer_id, status, accepted_path)
    }

    // ─── Embedding Vectors (Phase 29) ────────────────────────────────

    pub fn update_asset_embedding(&self, path: &str, embedding: &[f32]) -> Result<()> {
        self.provider.update_asset_embedding(path, embedding)
    }

    pub fn get_asset_embedding(&self, path: &str) -> Result<Vec<f32>> {
        self.provider.get_asset_embedding(path)
    }

    pub fn update_fact_node_embedding(&self, id: &str, embedding: &[f32]) -> Result<()> {
        self.provider.update_fact_node_embedding(id, embedding)
    }

    pub fn get_fact_node_embedding(&self, id: &str) -> Result<Vec<f32>> {
        self.provider.get_fact_node_embedding(id)
    }

    // ─── Multi-Agent Coordination Locks ──────────────────────────────

    pub fn insert_coordination_lock(&self, lock: &CoordinationLock) -> Result<bool> {
        self.provider.insert_coordination_lock(lock)
    }

    pub fn delete_coordination_lock(&self, lock_id: &str) -> Result<bool> {
        self.provider.delete_coordination_lock(lock_id)
    }

    pub fn delete_coordination_lock_if_holder(
        &self,
        lock_id: &str,
        holder_agent: &str,
    ) -> Result<bool> {
        self.provider.delete_coordination_lock_scoped(lock_id, holder_agent, LockSessionScope::Any)
    }

    pub fn delete_coordination_lock_if_holder_and_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
    ) -> Result<bool> {
        self.provider.delete_coordination_lock_scoped(
            lock_id,
            holder_agent,
            LockSessionScope::Require(expected_session_id),
        )
    }

    pub fn renew_coordination_lock_for_session(
        &self,
        lock_id: &str,
        holder_agent: &str,
        expected_session_id: Option<&str>,
        expires_at: &str,
        metadata: Option<&serde_json::Value>,
    ) -> Result<bool> {
        self.provider.renew_coordination_lock_for_session(
            lock_id,
            holder_agent,
            expected_session_id,
            expires_at,
            metadata,
        )
    }

    pub fn get_coordination_lock(&self, resource_type: &str, resource_id: &str) -> Result<Option<CoordinationLock>> {
        self.provider.get_coordination_lock(resource_type, resource_id)
    }

    pub fn list_coordination_locks(&self, resource_type: Option<&str>) -> Result<Vec<CoordinationLock>> {
        self.provider.list_coordination_locks(resource_type)
    }

    pub fn gc_expired_coordination_locks(&self) -> Result<usize> {
        self.provider.gc_expired_coordination_locks()
    }

    pub fn count_expired_coordination_locks(&self) -> Result<usize> {
        self.provider.count_expired_coordination_locks()
    }

    pub fn update_coordination_lock_metadata(
        &self,
        lock_id: &str,
        metadata: &serde_json::Value,
    ) -> Result<bool> {
        self.provider.update_coordination_lock_metadata(lock_id, metadata)
    }

    // ─── Phase 16: Ecosystem Catalogs & External Service Contacts ────
    pub fn upsert_mcp_catalog(&self, rec: &McpCatalogRecord) -> Result<()> {
        self.provider.upsert_mcp_catalog(rec)
    }

    pub fn list_mcp_catalog(&self) -> Result<Vec<McpCatalogRecord>> {
        self.provider.list_mcp_catalog()
    }

    pub fn search_mcp_catalog(&self, query: &str, limit: usize) -> Result<Vec<McpCatalogRecord>> {
        self.provider.search_mcp_catalog(query, limit)
    }

    pub fn upsert_skill_catalog(&self, rec: &SkillCatalogRecord) -> Result<()> {
        self.provider.upsert_skill_catalog(rec)
    }

    pub fn list_skills_catalog(&self) -> Result<Vec<SkillCatalogRecord>> {
        self.provider.list_skills_catalog()
    }

    pub fn search_skills_catalog(&self, query: &str, limit: usize) -> Result<Vec<SkillCatalogRecord>> {
        self.provider.search_skills_catalog(query, limit)
    }

    pub fn upsert_external_service(&self, rec: &ExternalServiceRecord) -> Result<()> {
        self.provider.upsert_external_service(rec)
    }

    pub fn list_external_services(&self, category: Option<&str>) -> Result<Vec<ExternalServiceRecord>> {
        self.provider.list_external_services(category)
    }

    pub fn search_external_services(&self, query: &str, limit: usize) -> Result<Vec<ExternalServiceRecord>> {
        self.provider.search_external_services(query, limit)
    }

    // ─── Phase 17: Lock Wait Queue ─────────────────────────────────────
    pub fn enqueue_lock_wait(&self, entry: &LockWaitEntry) -> Result<()> {
        self.provider.enqueue_lock_wait(entry)
    }

    pub fn list_lock_wait_queue(&self, resource_type: Option<&str>, resource_id: Option<&str>) -> Result<Vec<LockWaitEntry>> {
        self.provider.list_lock_wait_queue(resource_type, resource_id)
    }

    pub fn pop_next_lock_waiter(&self, resource_type: &str, resource_id: &str) -> Result<Option<LockWaitEntry>> {
        self.provider.pop_next_lock_waiter(resource_type, resource_id)
    }

    pub fn update_lock_wait_status(&self, wait_id: &str, status: &str) -> Result<bool> {
        self.provider.update_lock_wait_status(wait_id, status)
    }

    pub fn gc_expired_lock_waits(&self) -> Result<usize> {
        self.provider.gc_expired_lock_waits()
    }

    pub fn next_fencing_token(&self) -> Result<u64> {
        self.provider.next_fencing_token()
    }

    // ─── Phase 27: Empirical Benchmark & Effectiveness Ledger ─────────
    pub fn insert_benchmark_run(&self, run: &BenchmarkRunRecord) -> Result<()> {
        self.provider.insert_benchmark_run(run)
    }

    pub fn get_benchmark_run(&self, run_id: &str) -> Result<Option<BenchmarkRunRecord>> {
        self.provider.get_benchmark_run(run_id)
    }

    pub fn list_benchmark_runs(&self, limit: usize) -> Result<Vec<BenchmarkRunRecord>> {
        self.provider.list_benchmark_runs(limit, false)
    }

    pub fn list_all_benchmark_runs(&self, limit: usize) -> Result<Vec<BenchmarkRunRecord>> {
        self.provider.list_benchmark_runs(limit, true)
    }

    pub fn delete_benchmark_run(&self, run_id: &str) -> Result<bool> {
        self.provider.delete_benchmark_run(run_id)
    }

    pub fn insert_effectiveness_event(&self, event: &EffectivenessLedgerRecord) -> Result<()> {
        self.provider.insert_effectiveness_event(event)
    }

    pub fn query_effectiveness_ledger(&self, window: &str, tool_filter: Option<&str>, limit: usize) -> Result<EffectivenessSummary> {
        self.provider.query_effectiveness_ledger(window, tool_filter, limit)
    }

    pub fn delete_bench_sandbox_records(&self) -> Result<usize> {
        self.provider.delete_bench_sandbox_records()
    }

    // ─── Phase 43: Dual-Domain Behavioral Audit Events ──────────────
    pub fn insert_audit_event(&self, rec: &AuditEventRecord) -> Result<()> {
        self.provider.insert_audit_event(rec)
    }

    pub fn query_audit_events(&self, filter: &AuditQueryFilter) -> Result<Vec<AuditEventRecord>> {
        self.provider.query_audit_events(filter)
    }

    pub fn audit_domain_summary(&self, window: &str) -> Result<AuditDomainSummary> {
        self.provider.audit_domain_summary(window)
    }

    pub fn prune_old_audit_events(&self, before_iso: &str) -> Result<usize> {
        self.provider.prune_old_audit_events(before_iso)
    }

    pub fn insert_body_checkpoint(&self, rec: &BodyCheckpointRecord) -> Result<()> {
        self.provider.insert_body_checkpoint(rec)
    }

    pub fn get_latest_active_body_checkpoint(&self, body_id: &str) -> Result<Option<BodyCheckpointRecord>> {
        self.provider.get_latest_body_checkpoint(body_id, None, "active")
    }

    pub fn get_latest_body_checkpoint_for_workspace(
        &self,
        body_id: &str,
        workspace_root: &str,
        status: &str,
    ) -> Result<Option<BodyCheckpointRecord>> {
        self.provider
            .get_latest_body_checkpoint(body_id, Some(workspace_root), status)
    }

    pub fn list_body_checkpoints(&self, status_filter: Option<&str>, limit: usize) -> Result<Vec<BodyCheckpointRecord>> {
        self.provider.list_body_checkpoints(status_filter, limit)
    }

    pub fn mark_body_checkpoint_resumed(&self, checkpoint_id: &str, by_brain: &str, resumed_at: &str) -> Result<bool> {
        self.provider.mark_body_checkpoint_resumed(checkpoint_id, by_brain, resumed_at)
    }

    pub fn vitals_snapshot_stats(&self) -> Result<(AssetVitalsStats, FactGraphCounts)> {
        self.provider.vitals_snapshot_stats()
    }

    pub fn asset_vitals_stats(&self) -> Result<AssetVitalsStats> {
        Ok(self.provider.vitals_snapshot_stats()?.0)
    }

    pub fn fact_graph_counts(&self) -> Result<FactGraphCounts> {
        Ok(self.provider.vitals_snapshot_stats()?.1)
    }
}
