use serde::{Deserialize, Serialize};

use crate::benchmark::provenance::sha256_hex;

/// 召回因果收据 Schema 版本
pub const RECALL_RECEIPT_SCHEMA: &str = "agent-body.recall_receipt.v1";

/// 检索通道与降级轨迹（不含原始 query 文本，防敏感词反射）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecallSearchTrace {
    pub backend: String,
    pub search_mode: String,
    pub fallback_reason: Option<String>,
    pub raw_hit_count: usize,
    pub candidate_count: usize,
}

/// 实际交付给大脑上下文的记忆条目归因
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecallDeliveredItem {
    pub id: String,
    pub kind: String,
    pub detail_level: String,
    pub tokens_estimated: usize,
    pub fts_rank: Option<usize>,
    pub vec_rank: Option<usize>,
    pub rrf_score: Option<f32>,
}

/// 被省略或截断未注入的候选条目归因
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecallOmittedItem {
    pub id: String,
    pub reason: String,
    pub tokens_estimated: usize,
}

/// 脱敏召回因果收据（按需随简报/检索返回，供排障与审计）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecallReceipt {
    pub schema: String,
    pub query_sha256: String,
    pub session_id: String,
    pub budget_tokens: usize,
    pub tokens_used: usize,
    pub search: RecallSearchTrace,
    pub delivered: Vec<RecallDeliveredItem>,
    pub omitted: Vec<RecallOmittedItem>,
}

impl RecallReceipt {
    /// 构造默认空收据（仅记录脱敏后的 `sha256(query)`，不落原始 query）
    pub fn empty(
        query: &str,
        session_id: &str,
        budget_tokens: usize,
        backend: &str,
        search_mode: &str,
    ) -> Self {
        Self {
            schema: RECALL_RECEIPT_SCHEMA.to_string(),
            query_sha256: sha256_hex(query),
            session_id: session_id.to_string(),
            budget_tokens,
            tokens_used: 0,
            search: RecallSearchTrace {
                backend: backend.to_string(),
                search_mode: search_mode.to_string(),
                fallback_reason: None,
                raw_hit_count: 0,
                candidate_count: 0,
            },
            delivered: Vec::new(),
            omitted: Vec::new(),
        }
    }

    /// 限制序列化后的收据体积，防止诊断元数据本身撑爆上下文
    pub fn bounded_for_render(&self, max_bytes: usize) -> Self {
        let current_len = serde_json::to_string(self).map(|s| s.len()).unwrap_or(0);
        if current_len <= max_bytes {
            return self.clone();
        }
        let mut out = self.clone();
        out.delivered.truncate(20);
        out.omitted.truncate(20);
        let mut cap = 20usize;
        while serde_json::to_string(&out).map(|s| s.len()).unwrap_or(0) > max_bytes && cap > 1 {
            cap /= 2;
            out.delivered.truncate(cap);
            out.omitted.truncate(cap);
        }
        out
    }

    /// 渲染为附在简报/检索输出末尾的折叠 JSON 区块（单块上限 8 KiB）
    pub fn render_markdown_block(&self) -> String {
        let bounded = self.bounded_for_render(8192);
        let json = serde_json::to_string_pretty(&bounded).unwrap_or_else(|_| "{}".to_string());
        format!(
            "\n---\n### 🧾 Recall Causal Receipt (Redacted)\n```json\n{}\n```\n",
            json
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_recall_receipt_redacts_query_and_caps_render_size() {
        let secret_query = "db_password=super-secret-token-xyz-999";
        let mut receipt = RecallReceipt::empty(
            secret_query,
            "sess-1",
            1200,
            "sqlite",
            "hybrid_rrf",
        );
        for i in 0..120 {
            receipt.delivered.push(RecallDeliveredItem {
                id: format!("mem-delivered-{:04}", i),
                kind: "decision".to_string(),
                detail_level: "standard".to_string(),
                tokens_estimated: 42,
                fts_rank: Some(i + 1),
                vec_rank: Some(i + 1),
                rrf_score: Some(0.03),
            });
            receipt.omitted.push(RecallOmittedItem {
                id: format!("mem-omitted-{:04}", i),
                reason: "budget_exceeded".to_string(),
                tokens_estimated: 120,
            });
        }

        let rendered = receipt.render_markdown_block();
        assert!(!rendered.contains("super-secret-token-xyz-999"));
        assert!(rendered.contains(&sha256_hex(secret_query)));

        let bounded = receipt.bounded_for_render(8192);
        assert!(bounded.delivered.len() <= 20);
        assert!(bounded.omitted.len() <= 20);
        let serialized_len = serde_json::to_string(&bounded).expect("serialize bounded").len();
        assert!(serialized_len <= 8192);
    }
}
