use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::scanner::metadata::SecretRedactor;
use crate::storage::Storage;

/// 单条活跃记忆的脱敏摘要项（只读投影）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DigestMemoryItem {
    pub id: String,
    pub memory_type: String,
    pub trust_level: String,
    pub access_count: i64,
    pub pinned: bool,
    pub summary: String,
    pub last_accessed_at: Option<String>,
}

/// `.agent-body/memory-digest.md` 只读摘要投影报告（0 新表 / 0 新 SPI）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDigestReport {
    pub generated_at: String,
    pub total_memories: usize,
    pub active_count: usize,
    pub archived_count: usize,
    pub outdated_count: usize,
    pub quarantined_count: usize,
    pub total_access_hits: i64,
    pub audit_total_7d: usize,
    pub audit_blocked_7d: usize,
    pub audit_recovered_7d: usize,
    pub db_size_bytes: Option<u64>,
    #[serde(default)]
    pub compacted_summary_count: usize,
    #[serde(default)]
    pub quality_golden_count: usize,
    #[serde(default)]
    pub quality_healthy_count: usize,
    #[serde(default)]
    pub quality_cooling_count: usize,
    #[serde(default)]
    pub quality_low_count: usize,
    pub top_memories: Vec<DigestMemoryItem>,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn is_memory_expired(expires_at: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> bool {
    let Some(raw) = expires_at.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&chrono::Utc) <= now)
        .unwrap_or(false)
}

/// 基于现有只读存储接口构建人类可读记忆摘要（0 新表 / 0 新 SPI）
pub fn build_memory_digest(
    storage: &Storage,
    db_path: Option<&Path>,
    limit: usize,
) -> Result<MemoryDigestReport> {
    let all_memories = storage.list_all_memories(10_000)?;
    let now = chrono::Utc::now();
    let mut active = Vec::new();
    let mut archived_count = 0usize;
    let mut outdated_count = 0usize;
    let mut total_access_hits = 0i64;
    let mut fallback_quarantined = 0usize;

    for m in &all_memories {
        total_access_hits = total_access_hits.saturating_add(m.access_count.max(0));
        match m.status.as_str() {
            "active" => {
                if is_memory_expired(m.expires_at.as_deref(), now) {
                    archived_count += 1;
                    continue;
                }
                if !m.is_recallable() || m.tags.iter().any(|t| t == "quarantined") {
                    fallback_quarantined += 1;
                    continue;
                }
                active.push(m);
            }
            "archived" => archived_count += 1,
            "outdated" => outdated_count += 1,
            _ => {}
        }
    }

    let quarantined_count = storage
        .list_quarantined_memories(1_000, None)
        .map(|rows| rows.len())
        .unwrap_or(fallback_quarantined);

    active.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.access_count.cmp(&a.access_count))
            .then_with(|| {
                b.confidence
                    .partial_cmp(&a.confidence)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.id.cmp(&b.id))
    });

    let active_count = active.len();
    let take_n = limit.clamp(1, 50);
    let top_memories = active
        .into_iter()
        .take(take_n)
        .map(|m| {
            let raw = m
                .summary
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&m.content);
            let redacted = SecretRedactor::redact_single_line(raw);
            DigestMemoryItem {
                id: m.id.clone(),
                memory_type: m.memory_type.clone(),
                trust_level: m.trust_level.clone(),
                access_count: m.access_count,
                pinned: m.pinned,
                summary: truncate_chars(&redacted, 100),
                last_accessed_at: m.last_accessed_at.clone(),
            }
        })
        .collect();

    let audit_summary = storage.audit_domain_summary("7d").unwrap_or_default();
    let db_size_bytes = db_path
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|meta| meta.len());

    let quality_rep = crate::memory::quality::evaluate_memory_quality(storage, None, None, 10).ok();
    let (compacted_summary_count, quality_golden_count, quality_healthy_count, quality_cooling_count, quality_low_count) =
        match quality_rep {
            Some(q) => (
                q.compacted_summary_count,
                q.tier_counts.golden,
                q.tier_counts.healthy,
                q.tier_counts.cooling,
                q.tier_counts.low,
            ),
            None => (0, 0, 0, 0, 0),
        };

    Ok(MemoryDigestReport {
        generated_at: chrono::Local::now().to_rfc3339(),
        total_memories: all_memories.len(),
        active_count,
        archived_count,
        outdated_count,
        quarantined_count,
        total_access_hits,
        audit_total_7d: audit_summary.total_events,
        audit_blocked_7d: audit_summary.failed_or_blocked_count,
        audit_recovered_7d: audit_summary.recovered_count,
        db_size_bytes,
        compacted_summary_count,
        quality_golden_count,
        quality_healthy_count,
        quality_cooling_count,
        quality_low_count,
        top_memories,
    })
}

/// 将记忆摘要渲染为人类可读 Markdown 文档
pub fn render_memory_digest_markdown(report: &MemoryDigestReport) -> String {
    let mut out = String::new();
    out.push_str("# Agent Body Memory Digest (只读投影)\n\n");
    out.push_str(&format!(
        "> 生成时间: `{}` · 本文件为单向只读摘要（0 新表 / 0 新 SPI），请勿直接作为权威账本编辑。\n\n",
        report.generated_at
    ));

    out.push_str("## 1. 记忆与宿主机健康总览\n\n");
    out.push_str("| 指标 | 数值 |\n|---|---|\n");
    out.push_str(&format!("| 总记忆数 | {} |\n", report.total_memories));
    out.push_str(&format!("| 活跃记忆 (`active`) | {} |\n", report.active_count));
    out.push_str(&format!("| 已归档 (`archived`) | {} |\n", report.archived_count));
    out.push_str(&format!("| 已修订退场 (`outdated`) | {} |\n", report.outdated_count));
    out.push_str(&format!(
        "| 隔离 / 低信任待复核 | {} |\n",
        report.quarantined_count
    ));
    out.push_str(&format!(
        "| 压缩摘要节点 (`sleep-sum-*`) | {} |\n",
        report.compacted_summary_count
    ));
    out.push_str(&format!(
        "| 品质分布 (黄金 / 健康 / 降温 / 低质) | {} / {} / {} / {} |\n",
        report.quality_golden_count,
        report.quality_healthy_count,
        report.quality_cooling_count,
        report.quality_low_count
    ));
    out.push_str(&format!("| 累计召回命中次数 | {} |\n", report.total_access_hits));
    out.push_str(&format!(
        "| 近 7 天审计事件 (阻断 / 自愈) | {} ({} / {}) |\n",
        report.audit_total_7d, report.audit_blocked_7d, report.audit_recovered_7d
    ));
    if let Some(bytes) = report.db_size_bytes {
        let mib = bytes as f64 / (1024.0 * 1024.0);
        out.push_str(&format!("| 数据库文件体积 | {:.2} MiB |\n", mib));
    }

    out.push_str("\n## 2. Top 活跃记忆（脱敏摘要）\n\n");
    if report.top_memories.is_empty() {
        out.push_str("_当前暂无活跃记忆；可在客户端使用 `body_memory_add` 或 `agent-body memory add` 写入。_\n");
    } else {
        out.push_str("| # | 类型 | 信任等级 | 命中 | 置顶 | 摘要 |\n|---|---|---|---:|:---:|---|\n");
        for (idx, item) in report.top_memories.iter().enumerate() {
            let pin_flag = if item.pinned { "📌" } else { "—" };
            let escaped = item.summary.replace('|', "\\|");
            out.push_str(&format!(
                "| {} | `{}` | `{}` | {} | {} | {} |\n",
                idx + 1,
                item.memory_type,
                item.trust_level,
                item.access_count,
                pin_flag,
                escaped
            ));
        }
    }

    out
}

/// 原子写入 `.agent-body/memory-digest.md`
pub fn write_memory_digest_atomic(path: &Path, markdown: &str) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("memory-digest.md"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    std::fs::write(&tmp_path, markdown)?;
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::MemoryRecord;

    #[test]
    fn test_digest_empty_storage_renders_clean_markdown() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("body.db");
        let storage = Storage::open(&db).expect("open sqlite");

        let report = build_memory_digest(&storage, Some(&db), 10).expect("build digest");
        assert_eq!(report.total_memories, 0);
        assert_eq!(report.active_count, 0);
        assert!(report.db_size_bytes.is_some());

        let md = render_memory_digest_markdown(&report);
        assert!(md.contains("Agent Body Memory Digest (只读投影)"));
        assert!(md.contains("当前暂无活跃记忆"));
    }

    #[test]
    fn test_digest_ranks_active_memories_and_writes_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("body.db");
        let storage = Storage::open(&db).expect("open sqlite");

        let m1 = MemoryRecord {
            id: "mem-1".to_string(),
            memory_type: "decision".to_string(),
            content: "Prefer SQLite WAL mode for local workstation".to_string(),
            summary: Some("Prefer SQLite WAL".to_string()),
            source_agent: None,
            source_session: None,
            tags: vec!["sqlite".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "user".to_string(),
            confidence: 0.9,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 12,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        let mut m2 = m1.clone();
        m2.id = "mem-2".to_string();
        m2.summary = Some("Low trust unverified note".to_string());
        m2.trust_level = "low".to_string();
        m2.access_count = 1;

        storage.insert_memory(&m1).expect("insert m1");
        storage.insert_memory(&m2).expect("insert m2");

        let report = build_memory_digest(&storage, Some(&db), 5).expect("build digest");
        assert_eq!(report.total_memories, 2);
        assert_eq!(report.active_count, 1);
        assert_eq!(report.quarantined_count, 1);
        assert_eq!(report.top_memories.len(), 1);
        assert_eq!(report.top_memories[0].id, "mem-1");

        let md = render_memory_digest_markdown(&report);
        let out_path = dir.path().join(".agent-body/memory-digest.md");
        write_memory_digest_atomic(&out_path, &md).expect("write digest");
        let saved = std::fs::read_to_string(&out_path).expect("read digest");
        assert!(saved.contains("Prefer SQLite WAL"));
    }

    #[test]
    fn test_digest_excludes_expired_memories_from_active() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("body.db");
        let storage = Storage::open(&db).expect("open sqlite");

        let active_mem = MemoryRecord {
            id: "mem-active".to_string(),
            memory_type: "note".to_string(),
            content: "Valid note".to_string(),
            summary: Some("Valid note".to_string()),
            source_agent: None,
            source_session: None,
            tags: vec![],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "user".to_string(),
            confidence: 0.9,
            trust_level: "medium".to_string(),
            expires_at: Some("2099-01-01T00:00:00Z".to_string()),
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 1,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        };
        let mut expired_mem = active_mem.clone();
        expired_mem.id = "mem-expired".to_string();
        expired_mem.summary = Some("Expired secret XYZ".to_string());
        expired_mem.expires_at = Some("2020-01-01T00:00:00Z".to_string());

        storage.insert_memory(&active_mem).unwrap();
        storage.insert_memory(&expired_mem).unwrap();

        let report = build_memory_digest(&storage, Some(&db), 10).unwrap();
        assert_eq!(report.total_memories, 2);
        assert_eq!(report.active_count, 1);
        assert_eq!(report.archived_count, 1);
        assert_eq!(report.top_memories.len(), 1);
        assert_eq!(report.top_memories[0].id, "mem-active");
    }
}
