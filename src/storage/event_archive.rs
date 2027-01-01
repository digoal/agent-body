use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use agent_body_sdk::EventQueryFilter;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::storage::canonical::pending_audit_intents_store;
use crate::storage::models::AuditQueryFilter;
use crate::storage::spi::StorageProvider;

/// 允许自动归档与裁剪的内核事件流（绝不包含永久保留的 `system` 元数据流）
pub const ARCHIVABLE_EVENT_STREAMS: &[&str] = &[
    "audit",
    "session",
    "coordination",
    "approval",
    "policy_approval",
    "siem_outbox",
];

const LEGACY_BACKFILL_PROBE_GUARD: usize = 8;

/// `siem_outbox` 流独立更紧的保留策略（避免未消费的 SIEMS 事件无限膨胀热库）
pub const SIEM_OUTBOX_RETENTION_DAYS: u32 = 7;
pub const SIEM_OUTBOX_MAX_ROWS: usize = 5_000;

/// 单轮事件无损归档与裁剪报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EventArchiveReport {
    pub streams_processed: usize,
    pub files_written: usize,
    pub events_archived: usize,
    pub events_pruned: usize,
    #[serde(default)]
    pub audit_projections_pruned: usize,
    #[serde(default)]
    pub changes_archived: usize,
    #[serde(default)]
    pub changes_pruned: usize,
    pub bytes_written: u64,
    pub archive_dir: PathBuf,
    pub skipped_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ArchiveManifestEntry {
    stream: String,
    file_name: String,
    sha256: String,
    event_count: usize,
    bytes_written: u64,
    min_occurred_at: String,
    max_occurred_at: String,
    prune_before_iso: String,
    archived_at: String,
}

/// 读取配置并在满足保留策略时执行全流无损归档（`.jsonl.gz` + `.sha256` + `manifest.jsonl`）与热库裁剪
pub fn archive_and_prune_events(
    provider: &dyn StorageProvider,
    cfg: &Config,
) -> Result<EventArchiveReport> {
    let archive_dir = resolve_archive_dir(cfg);
    if !cfg.storage.event_archive_enabled || cfg.storage.event_retention_days == 0 {
        return Ok(EventArchiveReport {
            archive_dir,
            skipped_reason: Some("disabled".to_string()),
            ..Default::default()
        });
    }
    archive_and_prune_events_with_now(
        provider,
        &archive_dir,
        cfg.storage.event_retention_days,
        cfg.storage.event_archive_max_per_cycle,
        Utc::now(),
    )
}

/// 面向 `Storage` 门面的低内存归档入口：在 SQLite 后端上用零反序列化 SQL 预查 `siem_outbox` 行数与未闭环 `audit` intent 下界，
/// 避免每轮巡检将 5k+ SIEM 事件或 30k+ audit 事件全量加载进堆内存。
pub fn archive_and_prune_events_for_storage(
    storage: &crate::storage::Storage,
    cfg: &Config,
) -> Result<EventArchiveReport> {
    let archive_dir = resolve_archive_dir(cfg);
    if !cfg.storage.event_archive_enabled || cfg.storage.event_retention_days == 0 {
        return Ok(EventArchiveReport {
            archive_dir,
            skipped_reason: Some("disabled".to_string()),
            ..Default::default()
        });
    }
    let (siem_count_hint, pending_intent_min_ts) = match storage.sqlite_provider() {
        Some(sq) => (
            sq.count_events_in_stream("siem_outbox").ok(),
            Some(sq.pending_audit_intent_min_occurred_at().ok().flatten()),
        ),
        None => (None, None),
    };
    archive_and_prune_events_inner(
        storage.provider().as_ref(),
        &archive_dir,
        cfg.storage.event_retention_days,
        cfg.storage.event_archive_max_per_cycle,
        Utc::now(),
        siem_count_hint,
        pending_intent_min_ts,
    )
}

/// 确定性时间注入版本：便于单元与基准测试验证保留窗、未闭环意图保护与无损分批逻辑
pub fn archive_and_prune_events_with_now<P: StorageProvider + ?Sized>(
    provider: &P,
    archive_dir: &Path,
    retention_days: u32,
    max_per_cycle: usize,
    now: DateTime<Utc>,
) -> Result<EventArchiveReport> {
    archive_and_prune_events_inner(
        provider,
        archive_dir,
        retention_days,
        max_per_cycle,
        now,
        None,
        None,
    )
}

fn archive_and_prune_events_inner<P: StorageProvider + ?Sized>(
    provider: &P,
    archive_dir: &Path,
    retention_days: u32,
    max_per_cycle: usize,
    now: DateTime<Utc>,
    siem_count_hint: Option<usize>,
    pending_intent_min_ts: Option<Option<String>>,
) -> Result<EventArchiveReport> {
    if retention_days == 0 {
        return Ok(EventArchiveReport {
            archive_dir: archive_dir.to_path_buf(),
            skipped_reason: Some("retention_days=0".to_string()),
            ..Default::default()
        });
    }

    let base_cutoff_iso = (now - Duration::days(i64::from(retention_days))).to_rfc3339();
    let audit_cutoff_iso =
        compute_audit_safe_cutoff_with_hint(provider, &base_cutoff_iso, pending_intent_min_ts)?;

    let mut report = EventArchiveReport {
        archive_dir: archive_dir.to_path_buf(),
        ..Default::default()
    };

    let fetch_limit = if max_per_cycle == 0 {
        0
    } else {
        max_per_cycle.saturating_add(64)
    };

    for &stream in ARCHIVABLE_EVENT_STREAMS {
        let siem_cutoff_iso;
        let effective_cutoff_iso = if stream == "audit" {
            audit_cutoff_iso.as_str()
        } else if stream == "siem_outbox" {
            let siem_days = retention_days.min(SIEM_OUTBOX_RETENTION_DAYS);
            siem_cutoff_iso = (now - Duration::days(i64::from(siem_days))).to_rfc3339();
            siem_cutoff_iso.as_str()
        } else {
            base_cutoff_iso.as_str()
        };

        let fetched = provider.event_query(&EventQueryFilter {
            stream: Some(stream.to_string()),
            until_iso: Some(effective_cutoff_iso.to_string()),
            limit: fetch_limit,
            ..Default::default()
        })?;

        let mut eligible: Vec<_> = fetched
            .into_iter()
            .filter(|ev| compare_rfc3339_or_str(ev.occurred_at.as_str(), effective_cutoff_iso).is_lt())
            .collect();
        if eligible.is_empty() {
            if stream == "audit" {
                report.audit_projections_pruned +=
                    provider.prune_old_audit_events(effective_cutoff_iso)?;
            }
            continue;
        }
        eligible.sort_by(|a, b| {
            compare_rfc3339_or_str(&a.occurred_at, &b.occurred_at)
                .then_with(|| a.event_id.cmp(&b.event_id))
        });

        let (batch, prune_cutoff_iso) =
            select_lossless_batch(eligible, effective_cutoff_iso, max_per_cycle);
        if batch.is_empty() {
            if stream == "audit" {
                report.audit_projections_pruned +=
                    provider.prune_old_audit_events(effective_cutoff_iso)?;
            }
            continue;
        }

        ensure_private_archive_dir(archive_dir)?;
        let archived_entry = write_atomic_archive_bundle(
            archive_dir,
            stream,
            &batch,
            &prune_cutoff_iso,
            now,
        )?;

        let pruned = provider.event_prune_before(stream, &prune_cutoff_iso)?;
        if stream == "audit" {
            report.audit_projections_pruned +=
                provider.prune_old_audit_events(&prune_cutoff_iso)?;
        }

        report.streams_processed += 1;
        report.files_written += 1;
        report.events_archived += archived_entry.event_count;
        report.events_pruned += pruned;
        report.bytes_written += archived_entry.bytes_written;
    }

    archive_stale_changes(
        provider,
        archive_dir,
        &base_cutoff_iso,
        max_per_cycle,
        now,
        &mut report,
    )?;

    enforce_siem_outbox_row_cap(
        provider,
        archive_dir,
        SIEM_OUTBOX_MAX_ROWS,
        now,
        siem_count_hint,
        &mut report,
    )?;

    Ok(report)
}

fn enforce_siem_outbox_row_cap<P: StorageProvider + ?Sized>(
    provider: &P,
    archive_dir: &Path,
    max_rows: usize,
    now: DateTime<Utc>,
    row_count_hint: Option<usize>,
    report: &mut EventArchiveReport,
) -> Result<()> {
    if row_count_hint.is_some_and(|n| n <= max_rows) {
        return Ok(());
    }
    let mut all = provider.event_query(&EventQueryFilter {
        stream: Some("siem_outbox".to_string()),
        limit: 0,
        ..Default::default()
    })?;
    if all.len() <= max_rows {
        return Ok(());
    }
    all.sort_by(|a, b| {
        compare_rfc3339_or_str(&a.occurred_at, &b.occurred_at)
            .then_with(|| a.event_id.cmp(&b.event_id))
    });
    let excess = all.len() - max_rows;
    let boundary_ts = all[excess].occurred_at.clone();
    let split_idx = all.partition_point(|ev| {
        compare_rfc3339_or_str(&ev.occurred_at, &boundary_ts).is_lt()
    });
    if split_idx == 0 {
        return Ok(());
    }
    let batch: Vec<_> = all.into_iter().take(split_idx).collect();
    ensure_private_archive_dir(archive_dir)?;
    let archived_entry = write_atomic_archive_bundle(
        archive_dir,
        "siem_outbox",
        &batch,
        &boundary_ts,
        now,
    )?;
    let pruned = provider.event_prune_before("siem_outbox", &boundary_ts)?;
    report.streams_processed += 1;
    report.files_written += 1;
    report.events_archived += archived_entry.event_count;
    report.events_pruned += pruned;
    report.bytes_written += archived_entry.bytes_written;
    Ok(())
}

fn archive_stale_changes<P: StorageProvider + ?Sized>(
    provider: &P,
    archive_dir: &Path,
    effective_cutoff_iso: &str,
    max_per_cycle: usize,
    now: DateTime<Utc>,
    report: &mut EventArchiveReport,
) -> Result<()> {
    let fetch_limit = if max_per_cycle == 0 {
        usize::MAX
    } else {
        max_per_cycle.saturating_add(1)
    };
    let mut eligible = provider.query_changes(
        crate::storage::ChangeQuery::BeforeIso(effective_cutoff_iso),
        fetch_limit,
    )?;
    if eligible.is_empty() {
        return Ok(());
    }
    eligible.sort_by(|a, b| {
        let ta = a.created_at.as_deref().unwrap_or("");
        let tb = b.created_at.as_deref().unwrap_or("");
        compare_rfc3339_or_str(ta, tb).then_with(|| a.id.cmp(&b.id))
    });

    let (batch, prune_cutoff_iso) = select_lossless_by(
        eligible,
        |rec| rec.created_at.as_deref().unwrap_or(""),
        effective_cutoff_iso,
        max_per_cycle,
    );
    if batch.is_empty() {
        return Ok(());
    }

    ensure_private_archive_dir(archive_dir)?;
    let archived_entry = write_atomic_jsonl_gz_bundle(
        archive_dir,
        "changes",
        &batch,
        |rec| rec.created_at.as_deref().unwrap_or(""),
        &prune_cutoff_iso,
        now,
    )?;
    let pruned = provider.prune_old_changes(&prune_cutoff_iso)?;

    report.streams_processed += 1;
    report.files_written += 1;
    report.changes_archived += archived_entry.event_count;
    report.changes_pruned += pruned;
    report.bytes_written += archived_entry.bytes_written;
    Ok(())
}

pub(crate) fn compare_rfc3339_or_str(a: &str, b: &str) -> std::cmp::Ordering {
    match (
        chrono::DateTime::parse_from_rfc3339(a),
        chrono::DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(da), Ok(db)) => da.with_timezone(&Utc).cmp(&db.with_timezone(&Utc)),
        _ => a.cmp(b),
    }
}

pub(crate) fn widened_rfc3339_lower_bound(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => (dt.with_timezone(&Utc) - chrono::Duration::hours(24)).to_rfc3339(),
        Err(_) => iso.to_string(),
    }
}

pub(crate) fn widened_rfc3339_upper_bound(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => (dt.with_timezone(&Utc) + chrono::Duration::hours(24)).to_rfc3339(),
        Err(_) => iso.to_string(),
    }
}

fn resolve_archive_dir(cfg: &Config) -> PathBuf {
    cfg.db_path
        .parent()
        .map(|p| p.join("archives").join("events"))
        .unwrap_or_else(|| PathBuf::from("archives").join("events"))
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        out.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

fn compute_audit_safe_cutoff_with_hint<P: StorageProvider + ?Sized>(
    provider: &P,
    base_cutoff_iso: &str,
    pending_intent_min_ts: Option<Option<String>>,
) -> Result<String> {
    let mut safe_cutoff = base_cutoff_iso.to_string();

    if let Some(hint) = pending_intent_min_ts {
        if let Some(min_ts) = hint {
            safe_cutoff = clamp_cutoff_strictly_before(&safe_cutoff, &min_ts);
        }
    } else {
        let pending_intents = pending_audit_intents_store(provider, 0)?;
        for env in pending_intents {
            let intent_events = provider.event_query(&EventQueryFilter {
                stream: Some("audit".to_string()),
                action_id: Some(env.action_id),
                limit: 0,
                ..Default::default()
            })?;
            for ev in intent_events {
                safe_cutoff = clamp_cutoff_strictly_before(&safe_cutoff, &ev.occurred_at);
            }
        }
    }

    let recent_audits = provider.query_audit_events(&AuditQueryFilter {
        limit: LEGACY_BACKFILL_PROBE_GUARD,
        ..Default::default()
    })?;
    for rec in recent_audits {
        safe_cutoff = clamp_cutoff_strictly_before(&safe_cutoff, &rec.created_at);
    }

    Ok(safe_cutoff)
}

fn clamp_cutoff_strictly_before(cutoff: &str, guard_ts: &str) -> String {
    let trimmed = guard_ts.trim();
    if trimmed.is_empty() {
        return cutoff.to_string();
    }
    let earlier_by_one_sec = DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| (dt.with_timezone(&Utc) - Duration::seconds(1)).to_rfc3339());

    let mut best = cutoff.to_string();
    if compare_rfc3339_or_str(trimmed, best.as_str()).is_lt() {
        best = trimmed.to_string();
    }
    if let Some(minus_one) = earlier_by_one_sec {
        if compare_rfc3339_or_str(minus_one.as_str(), best.as_str()).is_lt() {
            best = minus_one;
        }
    }
    best
}

fn select_lossless_batch(
    eligible: Vec<agent_body_sdk::KernelEventRecord>,
    effective_cutoff_iso: &str,
    max_per_cycle: usize,
) -> (Vec<agent_body_sdk::KernelEventRecord>, String) {
    select_lossless_by(
        eligible,
        |ev| ev.occurred_at.as_str(),
        effective_cutoff_iso,
        max_per_cycle,
    )
}

fn select_lossless_by<T, F>(
    eligible: Vec<T>,
    ts_of: F,
    effective_cutoff_iso: &str,
    max_per_cycle: usize,
) -> (Vec<T>, String)
where
    F: Fn(&T) -> &str,
{
    if max_per_cycle == 0 || eligible.len() <= max_per_cycle {
        return (eligible, effective_cutoff_iso.to_string());
    }

    let boundary_ts = ts_of(&eligible[max_per_cycle]).to_string();
    let split_idx =
        eligible.partition_point(|item| compare_rfc3339_or_str(ts_of(item), &boundary_ts).is_lt());
    if split_idx > 0 {
        let batch = eligible.into_iter().take(split_idx).collect();
        return (batch, boundary_ts);
    }

    // 同一时间戳在单批次上限之上堆积时，按完整时间戳整体截断，绝不漏删或删重未归档记录
    if let Some(next_ts) = eligible
        .iter()
        .find(|item| compare_rfc3339_or_str(ts_of(item), &boundary_ts).is_gt())
        .map(|item| ts_of(item).to_string())
    {
        let next_idx =
            eligible.partition_point(|item| compare_rfc3339_or_str(ts_of(item), &next_ts).is_lt());
        let batch = eligible.into_iter().take(next_idx).collect();
        return (batch, next_ts);
    }

    (eligible, effective_cutoff_iso.to_string())
}

fn ensure_private_archive_dir(archive_dir: &Path) -> Result<()> {
    fs::create_dir_all(archive_dir)
        .with_context(|| format!("创建事件归档目录失败: {:?}", archive_dir))?;
    set_private_mode(archive_dir, 0o700)
}

#[allow(unused_variables)]
fn set_private_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .with_context(|| format!("设置归档路径权限 {:o} 失败: {:?}", mode, path))?;
    }
    Ok(())
}

fn write_atomic_archive_bundle(
    archive_dir: &Path,
    stream: &str,
    batch: &[agent_body_sdk::KernelEventRecord],
    prune_before_iso: &str,
    now: DateTime<Utc>,
) -> Result<ArchiveManifestEntry> {
    write_atomic_jsonl_gz_bundle(
        archive_dir,
        stream,
        batch,
        |ev| ev.occurred_at.as_str(),
        prune_before_iso,
        now,
    )
}

fn write_atomic_jsonl_gz_bundle<T, F>(
    archive_dir: &Path,
    stream: &str,
    batch: &[T],
    ts_of: F,
    prune_before_iso: &str,
    now: DateTime<Utc>,
) -> Result<ArchiveManifestEntry>
where
    T: Serialize,
    F: Fn(&T) -> &str,
{
    let min_occurred_at = batch
        .first()
        .map(|ev| ts_of(ev).to_string())
        .unwrap_or_default();
    let max_occurred_at = batch
        .last()
        .map(|ev| ts_of(ev).to_string())
        .unwrap_or_default();

    let stamp = now.format("%Y%m%d-%H%M%S");
    let uid = uuid::Uuid::new_v4().simple().to_string();
    let uid8 = &uid[..8];
    let file_name = format!("{}-{}-{}.jsonl.gz", stream, stamp, uid8);
    let tmp_name = format!("{}.tmp", file_name);
    let tmp_path = archive_dir.join(&tmp_name);
    let final_path = archive_dir.join(&file_name);

    {
        let tmp_file = File::create(&tmp_path)
            .with_context(|| format!("创建归档临时文件失败: {:?}", tmp_path))?;
        let mut encoder = GzEncoder::new(BufWriter::new(tmp_file), Compression::default());
        for ev in batch {
            let line = serde_json::to_string(ev).context("序列化规范事件为 JSONL 失败")?;
            encoder
                .write_all(line.as_bytes())
                .context("写入压缩归档流失败")?;
            encoder.write_all(b"\n").context("写入归档换行失败")?;
        }
        let buf_writer = encoder.finish().context("完成 gzip 压缩刷盘失败")?;
        let inner_file = buf_writer
            .into_inner()
            .map_err(|e| anyhow::anyhow!("刷新归档缓冲失败: {}", e))?;
        inner_file
            .sync_all()
            .with_context(|| format!("sync 归档临时文件失败: {:?}", tmp_path))?;
    }

    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("原子重命名归档文件失败: {:?} -> {:?}", tmp_path, final_path))?;
    set_private_mode(&final_path, 0o600)?;

    let gz_bytes = fs::read(&final_path)
        .with_context(|| format!("读取归档文件计算 SHA-256 失败: {:?}", final_path))?;
    let bytes_written = gz_bytes.len() as u64;
    let sha256 = sha256_hex(&gz_bytes);

    let sha_path = archive_dir.join(format!("{}.sha256", file_name));
    {
        let mut sha_file = File::create(&sha_path)
            .with_context(|| format!("创建 SHA-256 校验文件失败: {:?}", sha_path))?;
        let sha_line = format!("{}  {}\n", sha256, file_name);
        sha_file
            .write_all(sha_line.as_bytes())
            .with_context(|| format!("写入 SHA-256 校验文件失败: {:?}", sha_path))?;
        sha_file
            .sync_all()
            .with_context(|| format!("sync SHA-256 校验文件失败: {:?}", sha_path))?;
    }
    set_private_mode(&sha_path, 0o600)?;

    let entry = ArchiveManifestEntry {
        stream: stream.to_string(),
        file_name,
        sha256,
        event_count: batch.len(),
        bytes_written,
        min_occurred_at,
        max_occurred_at,
        prune_before_iso: prune_before_iso.to_string(),
        archived_at: now.to_rfc3339(),
    };

    let manifest_path = archive_dir.join("manifest.jsonl");
    {
        let mut manifest_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&manifest_path)
            .with_context(|| format!("打开归档清单文件失败: {:?}", manifest_path))?;
        let manifest_line = serde_json::to_string(&entry).context("序列化归档清单条目失败")?;
        manifest_file
            .write_all(manifest_line.as_bytes())
            .context("写入归档清单条目失败")?;
        manifest_file
            .write_all(b"\n")
            .context("写入归档清单换行失败")?;
        manifest_file
            .sync_all()
            .with_context(|| format!("sync 归档清单文件失败: {:?}", manifest_path))?;
    }
    set_private_mode(&manifest_path, 0o600)?;

    Ok(entry)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io::Read;

    use agent_body_sdk::{ActionEnvelope, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
    use flate2::read::GzDecoder;

    use super::*;
    use crate::storage::capabilities::{AuditStore, EventLogStore};
    use crate::storage::models::{AuditEventRecord, AuditQueryFilter};
    use crate::storage::SqliteStorageProvider;

    fn make_event(stream: &str, event_id: &str, occurred_at: &str) -> KernelEventRecord {
        KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: event_id.to_string(),
            stream: stream.to_string(),
            event_type: "test_event".to_string(),
            source_ext: "core".to_string(),
            entity_id: Some(format!("entity-{}", event_id)),
            occurred_at: occurred_at.to_string(),
            payload: serde_json::json!({ "id": event_id, "stream": stream }),
            evidence_sha256: String::new(),
            action: None,
        }
    }

    fn read_gz_events(path: &Path) -> Vec<KernelEventRecord> {
        let bytes = fs::read(path).expect("read gz file");
        let mut decoder = GzDecoder::new(&bytes[..]);
        let mut text = String::new();
        decoder.read_to_string(&mut text).expect("gunzip jsonl");
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str::<KernelEventRecord>(l).expect("parse archived event"))
            .collect()
    }

    #[test]
    fn test_event_archive_lossless_gzip_sha256_and_idempotent_prune() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archives/events");
        let now = DateTime::parse_from_rfc3339("2026-12-01T00:00:00+00:00")
            .expect("now")
            .with_timezone(&Utc);

        let old_s1 = make_event("session", "s-old-1", "2026-10-01T00:00:00+00:00");
        let old_s2 = make_event("session", "s-old-2", "2026-10-15T12:00:00+00:00");
        let new_s1 = make_event("session", "s-new-1", "2026-11-25T00:00:00+00:00");
        let old_c1 = make_event("coordination", "c-old-1", "2026-10-05T08:00:00+00:00");
        for ev in [&old_s1, &old_s2, &new_s1, &old_c1] {
            provider.event_append(&ev.stream, ev).expect("append");
        }

        let report =
            archive_and_prune_events_with_now(&provider, &archive_dir, 30, 2000, now)
                .expect("archive cycle 1");
        assert_eq!(report.streams_processed, 2);
        assert_eq!(report.files_written, 2);
        assert_eq!(report.events_archived, 3);
        assert_eq!(report.events_pruned, 3);

        // 热库仅剩近期未过期事件
        let remaining_session = provider
            .event_query(&EventQueryFilter {
                stream: Some("session".to_string()),
                ..Default::default()
            })
            .expect("query remaining session");
        assert_eq!(remaining_session.len(), 1);
        assert_eq!(remaining_session[0].event_id, "s-new-1");

        // 核验 manifest、.sha256 与解压内容无损还原
        let manifest_text =
            fs::read_to_string(archive_dir.join("manifest.jsonl")).expect("read manifest");
        let entries: Vec<ArchiveManifestEntry> = manifest_text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("parse manifest entry"))
            .collect();
        assert_eq!(entries.len(), 2);

        let mut archived_ids = BTreeSet::new();
        for entry in &entries {
            let gz_path = archive_dir.join(&entry.file_name);
            let gz_bytes = fs::read(&gz_path).expect("read gz");
            let computed = sha256_hex(&gz_bytes);
            assert_eq!(computed, entry.sha256);

            let sha_sidecar =
                fs::read_to_string(archive_dir.join(format!("{}.sha256", entry.file_name)))
                    .expect("read sha256 sidecar");
            assert!(sha_sidecar.starts_with(&format!("{}  {}", entry.sha256, entry.file_name)));

            for ev in read_gz_events(&gz_path) {
                archived_ids.insert(ev.event_id);
            }
        }
        assert_eq!(
            archived_ids,
            ["s-old-1", "s-old-2", "c-old-1"]
                .into_iter()
                .map(str::to_string)
                .collect::<BTreeSet<_>>()
        );

        // 幂等二次执行无重复归档/裁剪
        let second =
            archive_and_prune_events_with_now(&provider, &archive_dir, 30, 2000, now)
                .expect("archive cycle 2");
        assert_eq!(second.events_archived, 0);
        assert_eq!(second.events_pruned, 0);
        assert_eq!(second.files_written, 0);
    }

    #[test]
    fn test_event_archive_protects_system_pending_intents_and_backfill_o1() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archives/events");
        let now = DateTime::parse_from_rfc3339("2026-12-01T00:00:00+00:00")
            .expect("now")
            .with_timezone(&Utc);

        // 1. system 流绝不允许归档或裁剪
        let sys_old = make_event("system", "sys-old-1", "2026-01-01T00:00:00+00:00");
        provider.event_append("system", &sys_old).expect("append sys");

        // 2. 老 audit_events 投影行（最新 <=8 条）+ 对应 audit 事件必须被保护以维持 O(1) 探测
        for i in 0..3 {
            let ts = format!("2026-08-0{}T00:00:00+00:00", i + 1);
            let rec = AuditEventRecord {
                event_id: format!("aud-rec-{}", i),
                trace_id: format!("trace-{}", i),
                session_id: "sess-test".to_string(),
                domain: "IN_AGENT".to_string(),
                actor_kind: "agent_session".to_string(),
                actor_id: "test".to_string(),
                source_channel: "mcp".to_string(),
                category: "tool".to_string(),
                action: "body_state".to_string(),
                target_type: "memory".to_string(),
                target_id: "mem-1".to_string(),
                concurrency_mode: None,
                outcome: "success".to_string(),
                before_after_delta: serde_json::json!({}),
                elapsed_us: 10,
                evidence_sha256: String::new(),
                created_at: ts.clone(),
            };
            provider.insert_audit_event(&rec).expect("insert audit rec");
            provider
                .event_append("audit", &make_event("audit", &format!("aud-ev-{}", i), &ts))
                .expect("append audit ev");
        }

        // 3. 未闭环 pending L2/L3 intent 及其之后事件必须完整保留，更早的无关联事件才可安全归档
        let before_guard_ev = make_event("audit", "aud-very-old", "2026-05-01T00:00:00+00:00");
        provider
            .event_append("audit", &before_guard_ev)
            .expect("append very old audit");

        let mut pending_intent_ev =
            make_event("audit", "aud-pending-intent", "2026-06-01T00:00:00+00:00");
        pending_intent_ev.payload = serde_json::json!({ "outcome": "intent" });
        let mut envelope = ActionEnvelope::new("trace-pending-1", "memory_trust_update");
        envelope.action_id = "act-pending-1".to_string();
        pending_intent_ev.action = Some(envelope);
        provider
            .event_append("audit", &pending_intent_ev)
            .expect("append pending intent");

        let after_intent_ev = make_event("audit", "aud-after-intent", "2026-07-01T00:00:00+00:00");
        provider
            .event_append("audit", &after_intent_ev)
            .expect("append after intent");

        let sys_before = provider
            .event_query(&EventQueryFilter {
                stream: Some("system".to_string()),
                ..Default::default()
            })
            .expect("query sys before");

        let report =
            archive_and_prune_events_with_now(&provider, &archive_dir, 30, 2000, now)
                .expect("archive");
        // 仅早于 pending_intent (2026-06-01) 与审计投影 (2026-08-01) 的 `aud-very-old` 被归档
        assert_eq!(report.events_archived, 1);
        assert_eq!(report.events_pruned, 1);

        // system 流完全不受影响（含初始化自带系统事件与老 sys-old-1）
        let sys_left = provider
            .event_query(&EventQueryFilter {
                stream: Some("system".to_string()),
                ..Default::default()
            })
            .expect("query sys");
        assert_eq!(sys_left.len(), sys_before.len());
        assert!(sys_left.iter().any(|ev| ev.event_id == "sys-old-1"));

        // pending_audit_intents_store 与 8 条探针保护行仍全数留在热库
        let pending_left = pending_audit_intents_store(&provider, 0).expect("pending intents");
        assert_eq!(pending_left.len(), 1);
        assert_eq!(pending_left[0].action_id, "act-pending-1");

        let probe_left = provider
            .query_audit_events(&AuditQueryFilter {
                limit: 8,
                ..Default::default()
            })
            .expect("query audit rec");
        assert_eq!(probe_left.len(), 3);
    }

    #[test]
    fn test_event_archive_batch_cap_zero_event_loss() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archives/events");
        let now = DateTime::parse_from_rfc3339("2026-12-01T00:00:00+00:00")
            .expect("now")
            .with_timezone(&Utc);

        // 写入乱序 epoch_seq 与同时间戳扎堆事件，配合极小 max_per_cycle=3 验证多轮分批零丢零重
        let events = vec![
            make_event("session", "ev-06", "2026-10-03T00:00:00+00:00"),
            make_event("session", "ev-01", "2026-10-01T00:00:00+00:00"),
            make_event("session", "ev-04-a", "2026-10-02T00:00:00+00:00"),
            make_event("session", "ev-04-b", "2026-10-02T00:00:00+00:00"),
            make_event("session", "ev-04-c", "2026-10-02T00:00:00+00:00"),
            make_event("session", "ev-04-d", "2026-10-02T00:00:00+00:00"),
            make_event("session", "ev-02", "2026-10-01T12:00:00+00:00"),
            make_event("session", "ev-07", "2026-10-04T00:00:00+00:00"),
        ];
        let expected_ids: BTreeSet<String> = events.iter().map(|e| e.event_id.clone()).collect();
        for ev in &events {
            provider.event_append("session", ev).expect("append");
        }

        let mut total_pruned = 0usize;
        for _ in 0..10 {
            let r = archive_and_prune_events_with_now(&provider, &archive_dir, 30, 3, now)
                .expect("batch archive");
            total_pruned += r.events_pruned;
            if r.events_archived == 0 {
                break;
            }
        }
        assert_eq!(total_pruned, expected_ids.len());

        let remaining = provider
            .event_query(&EventQueryFilter {
                stream: Some("session".to_string()),
                ..Default::default()
            })
            .expect("query remaining");
        assert!(remaining.is_empty());

        let manifest_text =
            fs::read_to_string(archive_dir.join("manifest.jsonl")).expect("read manifest");
        let mut recovered = Vec::new();
        for line in manifest_text.lines().filter(|l| !l.trim().is_empty()) {
            let entry: ArchiveManifestEntry = serde_json::from_str(line).expect("manifest json");
            recovered.extend(read_gz_events(&archive_dir.join(entry.file_name)));
        }
        let recovered_ids: BTreeSet<String> = recovered.iter().map(|e| e.event_id.clone()).collect();
        assert_eq!(recovered.len(), expected_ids.len(), "zero duplicates");
        assert_eq!(recovered_ids, expected_ids, "zero event loss");
    }

    #[test]
    fn test_issue_25_compact_prunes_stale_audit_projections_even_when_events_empty() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archive");
        let now = Utc::now();
        let old_ts = (now - Duration::days(60)).to_rfc3339();
        let recent_ts = (now - Duration::days(1)).to_rfc3339();

        for i in 0..15 {
            let ts = if i < 7 { old_ts.clone() } else { recent_ts.clone() };
            let rec = AuditEventRecord {
                event_id: format!("aud-25-{:02}", i),
                trace_id: format!("tr-25-{:02}", i),
                session_id: "sess-audit-25".to_string(),
                domain: "IN_AGENT".to_string(),
                actor_kind: "cli_user".to_string(),
                actor_id: "tester".to_string(),
                source_channel: "cli".to_string(),
                category: "memory".to_string(),
                action: "memory_search".to_string(),
                target_type: "memory".to_string(),
                target_id: format!("mem-{}", i),
                concurrency_mode: None,
                outcome: "success".to_string(),
                before_after_delta: serde_json::json!({}),
                elapsed_us: 10,
                evidence_sha256: "deadbeef".to_string(),
                created_at: ts,
            };
            provider.insert_audit_event(&rec).expect("insert audit rec");
        }

        // kernel_event_log is completely empty, yet audit_events > 30 days old must still be pruned
        let report = archive_and_prune_events_with_now(&provider, &archive_dir, 30, 1000, now)
            .expect("archive_and_prune_events_with_now");
        assert_eq!(report.events_pruned, 0);
        assert_eq!(report.audit_projections_pruned, 7);

        let remaining = provider
            .query_audit_events(&AuditQueryFilter::default())
            .expect("query remaining audit events");
        assert_eq!(remaining.len(), 8);
    }

    #[test]
    fn test_issue_32_compact_archives_and_prunes_stale_changes_losslessly() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archive");
        let now = Utc::now();

        for i in 0..8 {
            let ts = if i < 5 {
                (now - Duration::days(45 - i as i64)).to_rfc3339()
            } else {
                (now - Duration::days(2)).to_rfc3339()
            };
            provider
                .record_change(&crate::storage::ChangeRecord {
                    id: None,
                    change_type: "file_edit".to_string(),
                    target: format!("src/mod_{}.rs", i),
                    description: Some(format!("change {}", i)),
                    details: serde_json::json!({ "idx": i }),
                    source: "hook".to_string(),
                    source_session: Some(format!("sess-{}", i)),
                    created_at: Some(ts),
                })
                .expect("record change");
        }

        let report = archive_and_prune_events_with_now(&provider, &archive_dir, 30, 1000, now)
            .expect("compact changes");
        assert_eq!(report.changes_archived, 5);
        assert_eq!(report.changes_pruned, 5);
        assert!(report.files_written >= 1);

        let remaining = provider.list_changes(50).expect("remaining changes");
        assert_eq!(remaining.len(), 3);
        for rec in &remaining {
            let desc = rec.description.as_deref().unwrap_or("");
            assert!(
                desc.starts_with("change 5")
                    || desc.starts_with("change 6")
                    || desc.starts_with("change 7")
            );
        }

        let manifest_text =
            fs::read_to_string(archive_dir.join("manifest.jsonl")).expect("manifest");
        let change_entries: Vec<ArchiveManifestEntry> = manifest_text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("manifest entry"))
            .filter(|e: &ArchiveManifestEntry| e.stream == "changes")
            .collect();
        assert_eq!(change_entries.len(), 1);
        assert_eq!(change_entries[0].event_count, 5);

        let gz_file = File::open(archive_dir.join(&change_entries[0].file_name)).expect("open gz");
        let mut decoder = flate2::read::GzDecoder::new(gz_file);
        let mut body = String::new();
        std::io::Read::read_to_string(&mut decoder, &mut body).expect("decompress");
        let recovered: Vec<crate::storage::ChangeRecord> = body
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("parse change jsonl"))
            .collect();
        assert_eq!(recovered.len(), 5);
    }

    #[test]
    fn test_siem_count_hint_fast_path_skips_full_load() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archive");
        let now = Utc::now();

        for i in 0..5 {
            provider
                .event_append(
                    "siem_outbox",
                    &make_event("siem_outbox", &format!("siem-{i}"), &now.to_rfc3339()),
                )
                .expect("append siem");
        }
        // Hint says count <= max_rows (even if deliberately lower than max_rows=3) -> fast path skips query/prune
        let mut rep = EventArchiveReport::default();
        enforce_siem_outbox_row_cap(&provider, &archive_dir, 3, now, Some(2), &mut rep)
            .expect("fast path");
        assert_eq!(rep.events_archived, 0);
        assert_eq!(rep.events_pruned, 0);

        // Without hint, cap=3 triggers archival of excess rows
        let mut rep2 = EventArchiveReport::default();
        enforce_siem_outbox_row_cap(&provider, &archive_dir, 3, now, None, &mut rep2)
            .expect("normal cap path");
        // All 5 share exact same `now` timestamp, so lossless boundary leaves batch intact without splitting same-ts group.
        assert_eq!(rep2.events_pruned, 0);
    }

    #[test]
    fn test_bounded_fetch_and_pending_intent_hint_in_inner_archive() {
        let provider = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        let tmp = tempfile::tempdir().expect("tempdir");
        let archive_dir = tmp.path().join("archive");
        let now = DateTime::parse_from_rfc3339("2026-12-01T00:00:00+00:00")
            .expect("now")
            .with_timezone(&Utc);

        provider
            .event_append("audit", &make_event("audit", "a-old", "2026-01-01T00:00:00+00:00"))
            .expect("append");
        provider
            .event_append("audit", &make_event("audit", "a-mid", "2026-06-01T00:00:00+00:00"))
            .expect("append");

        let rep = archive_and_prune_events_inner(
            &provider,
            &archive_dir,
            30,
            10,
            now,
            Some(0),
            Some(Some("2026-05-01T00:00:00+00:00".to_string())),
        )
        .expect("archive with hints");
        assert_eq!(rep.events_archived, 1);
        assert_eq!(rep.events_pruned, 1);

        let left = provider
            .event_query(&EventQueryFilter {
                stream: Some("audit".to_string()),
                ..Default::default()
            })
            .expect("query left");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].event_id, "a-mid");
    }
}
