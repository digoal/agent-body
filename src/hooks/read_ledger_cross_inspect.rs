//! 跨会话 `ReadLedger` 摘要缓存巡检、4 元组新鲜度校验、失效原因分类统计、定向裁剪与回放模拟
//!
//! 自 `read_ledger_cross.rs` 拆分，保持单文件生产代码 `<= 1000` 行卫生规约。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::hooks::read_ledger_cross::{
    compute_file_hash64, index_path, infer_workspace_root, insert_unique_sorted,
    is_eligible_cross_session_probe, load_index, now_epoch_secs, save_index_atomic,
    CrossSessionDigestEntry, CROSS_SESSION_HEAD_MAX_LINES, CROSS_SESSION_HEAD_MIN_LINES,
    CROSS_SESSION_HEAD_TARGET_BYTES, CROSS_SESSION_MIN_BYTES, CROSS_SESSION_MIN_LINES,
    CROSS_SESSION_MIN_NET_SAVED_BYTES, CROSS_SESSION_TTL_SECS, EST_CROSS_SESSION_DIGEST_BYTES,
    MAX_CROSS_SESSION_ENTRIES,
};
use crate::hooks::read_ledger_helpers::meta_version;
use crate::hooks::replay_bench_helpers::ReadOutputLayout;

/// 跨会话摘要按物理失效原因分类统计
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CrossSessionStaleBreakdown {
    pub modified_on_disk: usize,
    pub missing_on_disk: usize,
    pub ttl_expired: usize,
}

impl CrossSessionStaleBreakdown {
    pub fn record(&mut self, status: &str) {
        match status {
            "modified_on_disk" => self.modified_on_disk += 1,
            "missing_on_disk" => self.missing_on_disk += 1,
            "ttl_expired" => self.ttl_expired += 1,
            _ => {}
        }
    }

    /// 校验并归一化按失效原因筛选/裁剪参数
    pub fn parse_reason_filter(raw: Option<&str>) -> std::io::Result<Option<&'static str>> {
        let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "all" | "stale" => Ok(None),
            "modified_on_disk" => Ok(Some("modified_on_disk")),
            "missing_on_disk" => Ok(Some("missing_on_disk")),
            "ttl_expired" => Ok(Some("ttl_expired")),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "unsupported stale reason '{}': expected modified_on_disk, missing_on_disk, or ttl_expired",
                    trimmed
                ),
            )),
        }
    }
}

/// 按共享工作区聚合的摘要缓存统计
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CrossSessionWorkspaceStats {
    pub workspace_root: String,
    pub total_entries: usize,
    pub fresh_entries: usize,
    pub stale_entries: usize,
    #[serde(default)]
    pub stale_by_reason: CrossSessionStaleBreakdown,
    pub multi_client_shared_entries: usize,
    pub reuse_hits: usize,
    pub cross_client_reuse_hits: usize,
    pub net_saved_bytes: u64,
    pub observed_clients: Vec<String>,
}

/// 按客户端聚合的摘要缓存参与统计
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CrossSessionClientStats {
    pub client: String,
    pub participating_entries: usize,
    pub last_writer_entries: usize,
    pub reuse_hits_attributed: usize,
}

/// CLI / WebUI / 诊断用的跨会话摘要索引快照
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CrossSessionLedgerSummary {
    pub index_path: String,
    #[serde(default)]
    pub max_entries: usize,
    #[serde(default)]
    pub ttl_secs: u64,
    pub total_entries: usize,
    #[serde(default)]
    pub fresh_entries: usize,
    #[serde(default)]
    pub stale_entries: usize,
    #[serde(default)]
    pub stale_by_reason: CrossSessionStaleBreakdown,
    #[serde(default)]
    pub multi_client_shared_entries: usize,
    pub total_reuse_hits: usize,
    #[serde(default)]
    pub cross_client_reuse_hits: usize,
    #[serde(default)]
    pub total_net_saved_bytes: u64,
    #[serde(default)]
    pub by_workspace: Vec<CrossSessionWorkspaceStats>,
    #[serde(default)]
    pub by_client: Vec<CrossSessionClientStats>,
    pub entries: Vec<CrossSessionDigestEntry>,
}

/// 仅清理已失效跨会话摘要条目的统计结果
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CrossSessionPruneResult {
    pub index_path: String,
    pub dry_run: bool,
    #[serde(default)]
    pub reason_filter: Option<String>,
    pub scanned_entries: usize,
    pub removed_entries: usize,
    #[serde(default)]
    pub removed_by_reason: CrossSessionStaleBreakdown,
    pub remaining_entries: usize,
    pub removed_paths: Vec<String>,
}

/// 实时物理 4 元组 (`mtime_secs`, `mtime_nanos`, `size`, `content_hash64`) 与 TTL 新鲜度校验
pub(crate) fn evaluate_entry_freshness(
    entry: &CrossSessionDigestEntry,
    now_secs: u64,
) -> &'static str {
    if now_secs.saturating_sub(entry.updated_at_secs) > CROSS_SESSION_TTL_SECS {
        return "ttl_expired";
    }
    let path = Path::new(&entry.path);
    let Ok(meta) = fs::metadata(path) else {
        return "missing_on_disk";
    };
    let (mtime_secs, mtime_nanos, size) = meta_version(&meta);
    if mtime_secs == entry.mtime_secs
        && mtime_nanos == entry.mtime_nanos
        && size == entry.size
        && compute_file_hash64(path, size) == Some(entry.content_hash64)
    {
        "fresh"
    } else {
        "modified_on_disk"
    }
}

/// 第 2 层 CLI / WebUI 检查：只读导出跨会话摘要缓存快照（零磁盘写副作用）
pub(crate) fn inspect_cross_session(base_dir: &Path) -> CrossSessionLedgerSummary {
    let p = index_path(base_dir);
    let idx = load_index(base_dir);
    let now_secs = now_epoch_secs();
    let mut ws_memo: HashMap<PathBuf, String> = HashMap::new();
    let mut ws_map: BTreeMap<String, CrossSessionWorkspaceStats> = BTreeMap::new();
    let mut client_map: BTreeMap<String, CrossSessionClientStats> = BTreeMap::new();

    let mut entries: Vec<CrossSessionDigestEntry> = idx.entries.into_values().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.updated_at_secs));

    let (mut fresh_entries, mut stale_entries, mut multi_client_shared_entries) =
        (0usize, 0usize, 0usize);
    let mut stale_by_reason = CrossSessionStaleBreakdown::default();
    let (mut total_reuse_hits, mut cross_client_reuse_hits, mut total_net_saved_bytes) =
        (0usize, 0usize, 0u64);

    for e in &mut entries {
        if e.observed_clients.is_empty() && !e.last_client.trim().is_empty() {
            insert_unique_sorted(&mut e.observed_clients, &e.last_client);
        }
        if e.workspace_root.trim().is_empty() {
            e.workspace_root = infer_workspace_root(Path::new(&e.path), &mut ws_memo);
        }
        let status = evaluate_entry_freshness(e, now_secs);
        e.freshness_status = status.to_string();
        let is_fresh = status == "fresh";
        let is_multi = e.observed_clients.len() >= 2;
        if is_fresh {
            fresh_entries += 1;
        } else {
            stale_entries += 1;
            stale_by_reason.record(status);
        }
        if is_multi {
            multi_client_shared_entries += 1;
        }
        total_reuse_hits = total_reuse_hits.saturating_add(e.reuse_hits);
        cross_client_reuse_hits = cross_client_reuse_hits.saturating_add(e.cross_client_reuse_hits);
        total_net_saved_bytes = total_net_saved_bytes.saturating_add(e.cumulative_net_saved_bytes);

        let ws = ws_map
            .entry(e.workspace_root.clone())
            .or_insert_with(|| CrossSessionWorkspaceStats {
                workspace_root: e.workspace_root.clone(),
                ..Default::default()
            });
        ws.total_entries += 1;
        if is_fresh {
            ws.fresh_entries += 1;
        } else {
            ws.stale_entries += 1;
            ws.stale_by_reason.record(status);
        }
        if is_multi {
            ws.multi_client_shared_entries += 1;
        }
        ws.reuse_hits = ws.reuse_hits.saturating_add(e.reuse_hits);
        ws.cross_client_reuse_hits =
            ws.cross_client_reuse_hits.saturating_add(e.cross_client_reuse_hits);
        ws.net_saved_bytes = ws.net_saved_bytes.saturating_add(e.cumulative_net_saved_bytes);
        for c in &e.observed_clients {
            insert_unique_sorted(&mut ws.observed_clients, c);
        }

        for c in &e.observed_clients {
            client_map
                .entry(c.clone())
                .or_insert_with(|| CrossSessionClientStats {
                    client: c.clone(),
                    ..Default::default()
                })
                .participating_entries += 1;
        }
        if !e.last_client.trim().is_empty() {
            let cs = client_map
                .entry(e.last_client.clone())
                .or_insert_with(|| CrossSessionClientStats {
                    client: e.last_client.clone(),
                    ..Default::default()
                });
            cs.last_writer_entries += 1;
            cs.reuse_hits_attributed = cs.reuse_hits_attributed.saturating_add(e.reuse_hits);
        }
    }

    let mut by_workspace: Vec<_> = ws_map.into_values().collect();
    by_workspace.sort_by(|a, b| {
        b.net_saved_bytes
            .cmp(&a.net_saved_bytes)
            .then_with(|| b.total_entries.cmp(&a.total_entries))
            .then_with(|| a.workspace_root.cmp(&b.workspace_root))
    });
    let mut by_client: Vec<_> = client_map.into_values().collect();
    by_client.sort_by(|a, b| {
        b.participating_entries
            .cmp(&a.participating_entries)
            .then_with(|| a.client.cmp(&b.client))
    });

    CrossSessionLedgerSummary {
        index_path: p.to_string_lossy().to_string(),
        max_entries: MAX_CROSS_SESSION_ENTRIES,
        ttl_secs: CROSS_SESSION_TTL_SECS,
        total_entries: entries.len(),
        fresh_entries,
        stale_entries,
        stale_by_reason,
        multi_client_shared_entries,
        total_reuse_hits,
        cross_client_reuse_hits,
        total_net_saved_bytes,
        by_workspace,
        by_client,
        entries,
    }
}

/// 第 2 层 CLI / WebUI 清理：仅淘汰全部已失效条目，保留新鲜摘要
pub(crate) fn prune_stale_cross_session(
    base_dir: &Path,
    dry_run: bool,
) -> std::io::Result<CrossSessionPruneResult> {
    prune_stale_cross_session_by_reason(base_dir, dry_run, None)
}

/// 第 2 层 CLI / WebUI 定向清理：淘汰全部失效或指定失效原因的条目，保留新鲜摘要
pub(crate) fn prune_stale_cross_session_by_reason(
    base_dir: &Path,
    dry_run: bool,
    reason_filter: Option<&str>,
) -> std::io::Result<CrossSessionPruneResult> {
    let target_reason = CrossSessionStaleBreakdown::parse_reason_filter(reason_filter)?;
    let p = index_path(base_dir);
    let mut idx = load_index(base_dir);
    let now_secs = now_epoch_secs();
    let scanned_entries = idx.entries.len();
    let mut removed_by_reason = CrossSessionStaleBreakdown::default();
    let mut removed_paths: Vec<String> = Vec::new();
    for (k, e) in &idx.entries {
        let status = evaluate_entry_freshness(e, now_secs);
        if status != "fresh" && target_reason.is_none_or(|r| r == status) {
            removed_by_reason.record(status);
            removed_paths.push(k.clone());
        }
    }
    removed_paths.sort();
    if !dry_run && !removed_paths.is_empty() {
        for k in &removed_paths {
            idx.entries.remove(k);
        }
        save_index_atomic(base_dir, &idx)?;
    }
    let removed_entries = removed_paths.len();
    Ok(CrossSessionPruneResult {
        index_path: p.to_string_lossy().to_string(),
        dry_run,
        reason_filter: target_reason.map(str::to_string),
        scanned_entries,
        removed_entries,
        removed_by_reason,
        remaining_entries: scanned_entries.saturating_sub(removed_entries),
        removed_paths,
    })
}

/// 第 2 层 CLI 清理：移除跨会话摘要缓存文件
pub(crate) fn clear_cross_session(base_dir: &Path) -> std::io::Result<bool> {
    let p = index_path(base_dir);
    if p.exists() {
        fs::remove_file(&p)?;
        return Ok(true);
    }
    Ok(false)
}

#[derive(Debug, Clone)]
struct SimCrossEntry {
    last_scope_key: String,
    #[allow(dead_code)]
    observed_bytes: u64,
}

/// 离线 ReplayBench 共享的跨会话摘要复用模拟器（与线上 `ReadLedger` 共享全部阈值常量）
#[derive(Debug, Default)]
pub(crate) struct SimCrossSessionCache {
    entries: BTreeMap<String, SimCrossEntry>,
}

impl SimCrossSessionCache {
    pub(crate) fn compute_layout_head_end(layout: &ReadOutputLayout) -> Option<usize> {
        let total = layout.end_line;
        if total <= CROSS_SESSION_HEAD_MIN_LINES.saturating_add(5) || layout.start_line != 1 {
            return None;
        }
        let max_cap = CROSS_SESSION_HEAD_MAX_LINES
            .min(total.saturating_sub(1))
            .max(1);
        let min_cap = CROSS_SESSION_HEAD_MIN_LINES.min(max_cap).max(1);
        let mut head_end = min_cap;
        for line in min_cap..=max_cap {
            let bytes = layout.slice_lines_bytes(1, line);
            head_end = line;
            if bytes >= CROSS_SESSION_HEAD_TARGET_BYTES {
                break;
            }
        }
        if head_end < total {
            Some(head_end)
        } else {
            None
        }
    }

    pub(crate) fn try_simulate_reuse(
        &self,
        scope_key: &str,
        norm_path: &str,
        args: &Value,
        layout: &ReadOutputLayout,
        raw_len: u64,
    ) -> Option<(usize, u64, u64)> {
        if raw_len < CROSS_SESSION_MIN_BYTES
            || layout.end_line < CROSS_SESSION_MIN_LINES
            || !is_eligible_cross_session_probe(args, layout.start_line, layout.end_line)
        {
            return None;
        }
        let entry = self.entries.get(norm_path)?;
        if entry.last_scope_key == scope_key {
            return None;
        }
        let head_end = Self::compute_layout_head_end(layout)?;
        let head_bytes = (layout.slice_lines_bytes(1, head_end) as u64).min(raw_len);
        let net_saved =
            raw_len.saturating_sub(head_bytes.saturating_add(EST_CROSS_SESSION_DIGEST_BYTES));
        if net_saved < CROSS_SESSION_MIN_NET_SAVED_BYTES {
            return None;
        }
        Some((head_end, head_bytes, EST_CROSS_SESSION_DIGEST_BYTES))
    }

    pub(crate) fn record_sim_read(&mut self, scope_key: &str, norm_path: &str, raw_len: u64) {
        if raw_len < CROSS_SESSION_MIN_BYTES {
            return;
        }
        self.entries.insert(
            norm_path.to_string(),
            SimCrossEntry {
                last_scope_key: scope_key.to_string(),
                observed_bytes: raw_len,
            },
        );
    }

    pub(crate) fn invalidate(&mut self, norm_path: &str) {
        self.entries.remove(norm_path);
    }
}
