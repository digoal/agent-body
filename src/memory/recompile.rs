//! Explicit `memory recompile` barrier (`MemoryRecompiler`).
//!
//! Guarantees zero stale echo after mutations/edits/retires by:
//! 1. Rebuilding the SQLite `memories_fts` projection (when backed by SQLite, 0 new SPI methods);
//! 2. Computing a deterministic SHA-256 digest over all active memories (including `updated_at`
//!    when readable from SQLite, plus `id`, `content`, `summary`, `tags`, `status`, `trust_level`);
//! 3. Advancing a monotonic `recompile_epoch` counter (0 new DB tables).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::storage::models::MemoryRecord;
use crate::storage::Storage;

const MAX_RECOMPILE_SCAN: usize = 50_000;

static RECOMPILE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Receipt returned by an explicit `MemoryRecompiler::recompile` barrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecompileReceipt {
    pub recompile_epoch: u64,
    pub active_memories: usize,
    pub capsule_digest_sha256: String,
    pub workspace: Option<String>,
    pub recompiled_at: String,
    pub fts_rebuilt: bool,
}

pub struct MemoryRecompiler;

impl MemoryRecompiler {
    /// Returns the current monotonic in-process recompile epoch.
    pub fn current_epoch() -> u64 {
        RECOMPILE_EPOCH.load(Ordering::SeqCst)
    }

    /// Executes the explicit memory recompile barrier against `storage`.
    pub fn recompile(storage: &Storage, workspace: Option<&str>) -> Result<RecompileReceipt> {
        let normalized_ws = workspace
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let (fts_rebuilt, updated_at_map) = rebuild_fts_and_read_updated_at(storage)?;

        let active = storage.list_all_active_memories(MAX_RECOMPILE_SCAN)?;
        let (active_memories, capsule_digest_sha256) =
            compute_active_digest(&active, &updated_at_map, normalized_ws.as_deref());

        let recompile_epoch = RECOMPILE_EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(RecompileReceipt {
            recompile_epoch,
            active_memories,
            capsule_digest_sha256,
            workspace: normalized_ws,
            recompiled_at: chrono::Utc::now().to_rfc3339(),
            fts_rebuilt,
        })
    }

    /// Recomputes the current digest without advancing `recompile_epoch` or rebuilding FTS.
    pub fn verify_digest_matches(storage: &Storage, receipt: &RecompileReceipt) -> Result<bool> {
        let updated_at_map = read_sqlite_updated_at_map(storage);
        let active = storage.list_all_active_memories(MAX_RECOMPILE_SCAN)?;
        let (count, digest) =
            compute_active_digest(&active, &updated_at_map, receipt.workspace.as_deref());
        Ok(count == receipt.active_memories && digest == receipt.capsule_digest_sha256)
    }
}

fn rebuild_fts_and_read_updated_at(
    storage: &Storage,
) -> Result<(bool, BTreeMap<String, String>)> {
    let Some(sqlite) = storage.sqlite_provider() else {
        return Ok((false, BTreeMap::new()));
    };
    let conn_arc = sqlite.conn();
    let conn = conn_arc
        .lock()
        .map_err(|_| anyhow::anyhow!("failed to acquire SQLite connection lock for recompile"))?;

    let has_fts: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='memories_fts'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let fts_rebuilt = if has_fts > 0 {
        conn.execute("INSERT INTO memories_fts(memories_fts) VALUES('rebuild')", [])?;
        true
    } else {
        false
    };

    let mut updated_at_map = BTreeMap::new();
    if let Ok(mut stmt) = conn.prepare("SELECT id, COALESCE(updated_at, '') FROM memories WHERE status = 'active'") {
        if let Ok(rows) = stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let ts: String = r.get(1)?;
            Ok((id, ts))
        }) {
            for row in rows.flatten() {
                updated_at_map.insert(row.0, row.1);
            }
        }
    }

    Ok((fts_rebuilt, updated_at_map))
}

fn read_sqlite_updated_at_map(storage: &Storage) -> BTreeMap<String, String> {
    let Some(sqlite) = storage.sqlite_provider() else {
        return BTreeMap::new();
    };
    let conn_arc = sqlite.conn();
    let Ok(conn) = conn_arc.lock() else {
        return BTreeMap::new();
    };
    let mut updated_at_map = BTreeMap::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT id, COALESCE(updated_at, '') FROM memories WHERE status = 'active'")
    {
        if let Ok(rows) = stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let ts: String = r.get(1)?;
            Ok((id, ts))
        }) {
            for row in rows.flatten() {
                updated_at_map.insert(row.0, row.1);
            }
        }
    }
    updated_at_map
}

fn feed_field(hasher: &mut Sha256, val: &str) {
    hasher.update((val.len() as u64).to_le_bytes());
    hasher.update(val.as_bytes());
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Computes a deterministic SHA-256 capsule digest over active memories.
pub fn compute_active_digest(
    memories: &[MemoryRecord],
    updated_at_map: &BTreeMap<String, String>,
    workspace: Option<&str>,
) -> (usize, String) {
    let mut active: Vec<&MemoryRecord> = memories
        .iter()
        .filter(|m| m.status == "active")
        .collect();
    active.sort_by(|a, b| a.id.cmp(&b.id));

    let mut hasher = Sha256::new();
    feed_field(&mut hasher, "agent-body-memory-recompile-v2");
    feed_field(&mut hasher, workspace.unwrap_or(""));
    hasher.update((active.len() as u64).to_le_bytes());

    for m in &active {
        let updated_at = updated_at_map
            .get(&m.id)
            .map(String::as_str)
            .unwrap_or("");
        feed_field(&mut hasher, &m.id);
        feed_field(&mut hasher, updated_at);
        feed_field(&mut hasher, &m.memory_type);
        feed_field(&mut hasher, &m.status);
        feed_field(&mut hasher, &m.trust_level);
        feed_field(&mut hasher, &m.content);
        feed_field(&mut hasher, m.summary.as_deref().unwrap_or(""));
        feed_field(&mut hasher, m.last_verified_at.as_deref().unwrap_or(""));
        feed_field(&mut hasher, m.expires_at.as_deref().unwrap_or(""));
        hasher.update(m.weight.to_bits().to_le_bytes());
        hasher.update(m.confidence.to_bits().to_le_bytes());
        hasher.update([u8::from(m.pinned)]);
        hasher.update(m.demote_count.to_le_bytes());

        let mut sorted_tags: Vec<&str> = m.tags.iter().map(String::as_str).collect();
        sorted_tags.sort_unstable();
        hasher.update((sorted_tags.len() as u64).to_le_bytes());
        for tag in sorted_tags {
            feed_field(&mut hasher, tag);
        }

        let mut sorted_refs: Vec<&str> = m.contradiction_refs.iter().map(String::as_str).collect();
        sorted_refs.sort_unstable();
        hasher.update((sorted_refs.len() as u64).to_le_bytes());
        for r in sorted_refs {
            feed_field(&mut hasher, r);
        }
    }

    let digest = hasher.finalize();
    (active.len(), bytes_to_hex(&digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_mem(id: &str, content: &str) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(),
            memory_type: "fact".to_string(),
            content: content.to_string(),
            summary: None,
            source_agent: Some("test".to_string()),
            source_session: None,
            tags: vec!["layer:fact_edge".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "test".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    #[test]
    fn test_recompile_epoch_and_digest_change_on_mutation() {
        let storage = Storage::open_in_memory().expect("open");
        storage.insert_memory(&mk_mem("m1", "pg port is 5432")).expect("insert m1");

        let r1 = MemoryRecompiler::recompile(&storage, Some("ws-eval")).expect("r1");
        assert!(r1.fts_rebuilt);
        assert_eq!(r1.active_memories, 1);
        assert_eq!(r1.capsule_digest_sha256.len(), 64);
        assert!(MemoryRecompiler::verify_digest_matches(&storage, &r1).expect("verify"));

        storage.insert_memory(&mk_mem("m1", "pg port is 5433")).expect("update m1");
        let r2 = MemoryRecompiler::recompile(&storage, Some("ws-eval")).expect("r2");
        assert!(r2.recompile_epoch > r1.recompile_epoch);
        assert_ne!(r2.capsule_digest_sha256, r1.capsule_digest_sha256);

        storage.update_memory_status("m1", "outdated").expect("retire m1");
        let r3 = MemoryRecompiler::recompile(&storage, Some("ws-eval")).expect("r3");
        assert!(r3.recompile_epoch > r2.recompile_epoch);
        assert_eq!(r3.active_memories, 0);
        assert_ne!(r3.capsule_digest_sha256, r2.capsule_digest_sha256);
    }
}
