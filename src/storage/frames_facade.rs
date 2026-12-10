use anyhow::Result;

use crate::storage::models::{
    FactFrameRecord, FrameQueryFilter, GraphMergeLineageRecord, GraphNegCacheRecord,
};
use crate::storage::Storage;

impl Storage {
    pub fn upsert_fact_frame(&self, frame: &FactFrameRecord) -> Result<()> {
        self.provider.upsert_fact_frame(frame)
    }

    pub fn get_fact_frame(&self, frame_id: &str) -> Result<Option<FactFrameRecord>> {
        self.provider.get_fact_frame(frame_id)
    }

    pub fn find_active_frame_by_identity(
        &self,
        identity_key: &str,
    ) -> Result<Option<FactFrameRecord>> {
        self.provider.find_active_frame_by_identity(identity_key)
    }

    pub fn query_fact_frames(&self, filter: &FrameQueryFilter) -> Result<Vec<FactFrameRecord>> {
        self.provider.query_fact_frames(filter)
    }

    pub fn list_all_fact_frames(&self, limit: usize) -> Result<Vec<FactFrameRecord>> {
        self.provider.list_all_fact_frames(limit)
    }

    pub fn supersede_fact_frame(
        &self,
        old_frame_id: &str,
        new_frame_id: &str,
        valid_until: &str,
    ) -> Result<bool> {
        self.provider
            .supersede_fact_frame(old_frame_id, new_frame_id, valid_until)
    }

    pub fn record_fact_frame_feedback(
        &self,
        frame_id: &str,
        hit_delta: i64,
        miss_delta: i64,
        salience_weight: f32,
        status: Option<&str>,
    ) -> Result<bool> {
        self.provider.record_fact_frame_feedback(
            frame_id,
            hit_delta,
            miss_delta,
            salience_weight,
            status,
        )
    }

    pub fn count_entity_frame_degree(&self, entity_id: &str) -> Result<i64> {
        self.provider.count_entity_frame_degree(entity_id)
    }

    pub fn insert_graph_merge_lineage(&self, record: &GraphMergeLineageRecord) -> Result<()> {
        self.provider.insert_graph_merge_lineage(record)
    }

    pub fn list_graph_merge_lineage(&self, limit: usize) -> Result<Vec<GraphMergeLineageRecord>> {
        self.provider.list_graph_merge_lineage(limit)
    }

    pub fn revert_graph_merge_lineage(
        &self,
        merge_id: &str,
        reverted_at: &str,
        reason: &str,
    ) -> Result<bool> {
        self.provider
            .revert_graph_merge_lineage(merge_id, reverted_at, reason)
    }

    pub fn redirect_frame_roles_entity(
        &self,
        from_entity_id: &str,
        to_entity_id: &str,
    ) -> Result<Vec<String>> {
        self.provider
            .redirect_frame_roles_entity(from_entity_id, to_entity_id)
    }

    pub fn restore_frame_roles_entity(
        &self,
        frame_ids: &[String],
        from_entity_id: &str,
        to_entity_id: &str,
    ) -> Result<usize> {
        self.provider
            .restore_frame_roles_entity(frame_ids, from_entity_id, to_entity_id)
    }

    pub fn upsert_graph_neg_cache(&self, record: &GraphNegCacheRecord) -> Result<()> {
        self.provider.upsert_graph_neg_cache(record)
    }

    pub fn has_graph_neg_cache(
        &self,
        pair_hash: &str,
        rule_kind: &str,
        now_iso: &str,
    ) -> Result<bool> {
        self.provider
            .has_graph_neg_cache(pair_hash, rule_kind, now_iso)
    }

    pub fn list_graph_neg_cache(&self, limit: usize) -> Result<Vec<GraphNegCacheRecord>> {
        self.provider.list_graph_neg_cache(limit)
    }
}
