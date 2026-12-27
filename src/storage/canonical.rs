use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use agent_body_sdk::{ActionEnvelope, EventQueryFilter, KernelEventRecord};

use crate::storage::capabilities::{AuditStore, EventLogStore};
use crate::storage::models::{AuditEventRecord, AuditQueryFilter};
use crate::storage::StorageProvider;

pub const CANONICAL_AUDIT_SOURCE: &str = "agent_body";
pub const CANONICAL_AUDIT_SCHEMA_VERSION: u32 = 1;
pub const AUDIT_COMPLETION_MAX_RETRIES: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditOutboxEntry {
    pub record: AuditEventRecord,
    pub action: ActionEnvelope,
    pub failed_at: String,
    pub last_error: String,
}

pub fn default_audit_outbox_path() -> PathBuf {
    if let Ok(custom) = std::env::var("AGENT_BODY_AUDIT_OUTBOX_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    crate::config::home_dir()
        .join(".agent-body")
        .join("audit-outbox.jsonl")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalAuditOrigin {
    Live,
    LegacyBackfill,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalAuditPayload {
    pub schema_version: u32,
    pub origin: CanonicalAuditOrigin,
    pub audit_record: AuditEventRecord,
    pub action_envelope: Option<ActionEnvelope>,
}

impl CanonicalAuditPayload {
    pub fn new(
        audit_record: AuditEventRecord,
        action_envelope: Option<ActionEnvelope>,
        origin: CanonicalAuditOrigin,
    ) -> Self {
        Self {
            schema_version: CANONICAL_AUDIT_SCHEMA_VERSION,
            origin,
            audit_record,
            action_envelope,
        }
    }
}

pub fn audit_event_to_kernel_event(
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
    origin: CanonicalAuditOrigin,
) -> Result<KernelEventRecord> {
    if let Some(action) = action {
        action.validate().map_err(anyhow::Error::msg)?;
        if action.trace_id != rec.trace_id {
            bail!("action trace_id 与审计记录 trace_id 不一致");
        }
    }
    let payload = CanonicalAuditPayload::new(rec.clone(), action.cloned(), origin);
    Ok(KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: rec.event_id.clone(),
        stream: "audit".to_string(),
        event_type: format!("audit.{}", rec.domain.to_ascii_lowercase()),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(rec.event_id.clone()),
        occurred_at: rec.created_at.clone(),
        payload: serde_json::to_value(payload)?,
        evidence_sha256: rec.evidence_sha256.clone(),
        action: action.cloned(),
    })
}

pub fn record_audit_event(
    provider: &dyn StorageProvider,
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
) -> Result<()> {
    record_audit_event_store(provider, rec, action)
}

pub fn record_audit_event_store<P: EventLogStore + ?Sized>(
    provider: &P,
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
) -> Result<()> {
    let event = audit_event_to_kernel_event(rec, action, CanonicalAuditOrigin::Live)?;
    provider.event_append("audit", &event)
}

/// 预写规范审计 `intent`（FailClosed：写入失败必须返回 Err 物理阻断 L2/L3 动作执行）
pub fn record_audit_intent(
    provider: &dyn StorageProvider,
    rec: &AuditEventRecord,
    action: &ActionEnvelope,
) -> Result<()> {
    record_audit_intent_store(provider, rec, action)
}

pub fn record_audit_intent_store<P: EventLogStore + ?Sized>(
    provider: &P,
    rec: &AuditEventRecord,
    action: &ActionEnvelope,
) -> Result<()> {
    if rec.outcome != "intent" {
        bail!("record_audit_intent 要求 AuditEventRecord.outcome == \"intent\"");
    }
    record_audit_event_store(provider, rec, Some(action))
        .context("L2/L3 规范审计 intent 预写失败")
}

fn acquire_outbox_file_lock(outbox_path: &Path) -> Result<std::fs::File> {
    if let Some(parent) = outbox_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建审计 outbox 目录失败: {}", parent.display()))?;
    }
    let mut lock_os = outbox_path.as_os_str().to_os_string();
    lock_os.push(".lock");
    let lock_path = std::path::PathBuf::from(lock_os);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .with_context(|| format!("打开审计 outbox 锁文件失败: {}", lock_path.display()))?;
    file.lock()
        .with_context(|| format!("获取审计 outbox 文件锁失败: {}", lock_path.display()))?;
    Ok(file)
}

fn spill_audit_outbox(outbox_path: &Path, entry: &AuditOutboxEntry) -> Result<()> {
    let _guard = OUTBOX_FLUSH_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _file_lock = acquire_outbox_file_lock(outbox_path)?;
    if let Some(parent) = outbox_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建审计 outbox 目录失败: {}", parent.display()))?;
    }
    let line = serde_json::to_string(entry)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(outbox_path)
        .with_context(|| format!("打开审计 outbox 失败: {}", outbox_path.display()))?;
    writeln!(file, "{}", line)?;
    file.sync_data()?;
    Ok(())
}

/// 写入规范审计 completion：最多重试 3 次，仍失败时持久化溢流至 JSONL outbox 供补偿重放
pub fn record_audit_completion_with_outbox(
    provider: &dyn StorageProvider,
    rec: &AuditEventRecord,
    action: &ActionEnvelope,
    outbox_path: &Path,
) -> Result<bool> {
    record_audit_completion_with_outbox_store(provider, rec, action, outbox_path)
}

pub fn record_audit_completion_with_outbox_store<P: EventLogStore + ?Sized>(
    provider: &P,
    rec: &AuditEventRecord,
    action: &ActionEnvelope,
    outbox_path: &Path,
) -> Result<bool> {
    if rec.outcome == "intent" {
        bail!("completion 审计记录 outcome 不能为 \"intent\"");
    }
    let event = audit_event_to_kernel_event(rec, Some(action), CanonicalAuditOrigin::Live)?;
    let mut last_err = None;
    for attempt in 0..AUDIT_COMPLETION_MAX_RETRIES {
        match provider.event_append("audit", &event) {
            Ok(()) => return Ok(true),
            Err(err) => {
                last_err = Some(err);
                if attempt + 1 < AUDIT_COMPLETION_MAX_RETRIES {
                    std::thread::sleep(Duration::from_millis(5 * (attempt as u64 + 1)));
                }
            }
        }
    }
    let err_msg = last_err
        .map(|e| e.to_string())
        .unwrap_or_else(|| "unknown error".to_string());
    let entry = AuditOutboxEntry {
        record: rec.clone(),
        action: action.clone(),
        failed_at: chrono::Utc::now().to_rfc3339(),
        last_error: err_msg.clone(),
    };
    spill_audit_outbox(outbox_path, &entry)?;
    eprintln!(
        "[Audit][WARN] completion 审计写入重试 {} 次仍失败，已溢流落盘至 {}: {}",
        AUDIT_COMPLETION_MAX_RETRIES,
        outbox_path.display(),
        err_msg
    );
    Ok(false)
}

/// 扫描并重放 JSONL outbox 中积压的 completion 审计事件
pub fn flush_audit_outbox(provider: &dyn StorageProvider, outbox_path: &Path) -> Result<usize> {
    flush_audit_outbox_store(provider, outbox_path)
}

static OUTBOX_FLUSH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn flush_audit_outbox_store<P: EventLogStore + ?Sized>(
    provider: &P,
    outbox_path: &Path,
) -> Result<usize> {
    let _guard = OUTBOX_FLUSH_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _file_lock = acquire_outbox_file_lock(outbox_path)?;
    if !outbox_path.exists() {
        return Ok(0);
    }
    let raw = fs::read_to_string(outbox_path)
        .with_context(|| format!("读取审计 outbox 失败: {}", outbox_path.display()))?;
    let mut replayed = 0usize;
    let mut remaining = Vec::new();
    let mut quarantined = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<AuditOutboxEntry>(trimmed) else {
            quarantined.push(trimmed.to_string());
            continue;
        };
        let Ok(event) = audit_event_to_kernel_event(
            &entry.record,
            Some(&entry.action),
            CanonicalAuditOrigin::Live,
        ) else {
            quarantined.push(trimmed.to_string());
            continue;
        };
        match provider.event_append("audit", &event) {
            Ok(()) => replayed += 1,
            Err(_) => remaining.push(trimmed.to_string()),
        }
    }
    if !quarantined.is_empty() {
        let quarantine_path = outbox_path.with_extension("quarantine.jsonl");
        let mut qfile = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&quarantine_path)?;
        for bad in &quarantined {
            writeln!(qfile, "{bad}")?;
        }
        qfile.sync_data()?;
    }
    if remaining.is_empty() {
        if let Err(err) = fs::remove_file(outbox_path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                return Err(err.into());
            }
        }
    } else {
        let tmp_path = outbox_path.with_extension("jsonl.tmp");
        let content = format!("{}\n", remaining.join("\n"));
        let mut tmp_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)?;
        tmp_file.write_all(content.as_bytes())?;
        tmp_file.sync_data()?;
        drop(tmp_file);
        fs::rename(&tmp_path, outbox_path)?;
    }
    Ok(replayed)
}

pub fn decode_audit_event(event: &KernelEventRecord) -> Result<Option<CanonicalAuditPayload>> {
    if event.source_ext != CANONICAL_AUDIT_SOURCE {
        return Ok(None);
    }
    event.validate().map_err(anyhow::Error::msg)?;
    let payload: CanonicalAuditPayload = serde_json::from_value(event.payload.clone())
        .context("解析旗舰规范审计事件载荷失败")?;
    if payload.schema_version != CANONICAL_AUDIT_SCHEMA_VERSION {
        bail!(
            "不支持的旗舰规范审计载荷版本: {}",
            payload.schema_version
        );
    }
    Ok(Some(payload))
}

pub fn load_canonical_audit_events(
    provider: &dyn StorageProvider,
) -> Result<Vec<CanonicalAuditPayload>> {
    let events = provider.event_query(&EventQueryFilter {
        stream: Some("audit".to_string()),
        source_ext: Some(CANONICAL_AUDIT_SOURCE.to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        if let Some(payload) = decode_audit_event(&event)? {
            out.push(payload);
        }
    }
    Ok(out)
}

/// 从规范审计流恢复尚未完成 completion 的 L2/L3 intent（默认构建可用，无需 kernel-runtime feature）
pub fn pending_audit_intents(
    provider: &dyn StorageProvider,
    limit: usize,
) -> Result<Vec<ActionEnvelope>> {
    pending_audit_intents_store(provider, limit)
}

pub fn pending_audit_intents_store<P: EventLogStore + ?Sized>(
    provider: &P,
    limit: usize,
) -> Result<Vec<ActionEnvelope>> {
    let events = provider.event_query(&EventQueryFilter {
        stream: Some("audit".to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut pending = std::collections::BTreeMap::new();
    let mut completed = std::collections::HashSet::new();
    for event in events {
        let Some(action) = event.action else {
            continue;
        };
        let outcome = event
            .payload
            .get("outcome")
            .and_then(|v| v.as_str())
            .or_else(|| {
                event
                    .payload
                    .get("audit_record")
                    .and_then(|r| r.get("outcome"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("");
        if outcome == "intent" {
            pending.insert(action.action_id.clone(), action);
        } else {
            completed.insert(action.action_id.clone());
        }
    }
    let mut out = pending
        .into_iter()
        .filter_map(|(action_id, action)| (!completed.contains(&action_id)).then_some(action))
        .collect::<Vec<_>>();
    if limit > 0 {
        out.truncate(limit);
    }
    Ok(out)
}

const MARKER_EVENT_ID: &str = "canonical:audit:backfill:v1";
const BACKFILL_PROBE_LIMIT: usize = 8;

fn write_backfill_marker<P: EventLogStore + ?Sized>(
    provider: &P,
    legacy_events: usize,
    last_appended: usize,
) -> Result<()> {
    let marker = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: MARKER_EVENT_ID.to_string(),
        stream: "system".to_string(),
        event_type: "canonical.audit.backfill".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: None,
        occurred_at: chrono::Utc::now().to_rfc3339(),
        payload: serde_json::json!({
            "schema_version": CANONICAL_AUDIT_SCHEMA_VERSION,
            "legacy_events": legacy_events,
            "last_appended": last_appended,
        }),
        evidence_sha256: String::new(),
        action: None,
    };
    provider.event_replace_stream("system", CANONICAL_AUDIT_SOURCE, &[marker])?;
    Ok(())
}

pub fn backfill_legacy_audit(provider: &dyn StorageProvider) -> Result<usize> {
    backfill_legacy_audit_impl(provider)
}

pub(crate) fn backfill_legacy_audit_impl<P: AuditStore + EventLogStore + ?Sized>(
    provider: &P,
) -> Result<usize> {
    if let Some(marker) = provider.event_get(MARKER_EVENT_ID)? {
        let tail = provider.query_audit_events(&AuditQueryFilter {
            limit: BACKFILL_PROBE_LIMIT,
            ..Default::default()
        })?;
        if tail.is_empty() {
            return Ok(0);
        }

        let mut missing_rev = Vec::new();
        for rec in &tail {
            if provider.event_get(&rec.event_id)?.is_none() {
                missing_rev.push(rec);
            }
        }
        if missing_rev.is_empty() {
            return Ok(0);
        }

        // Fast-path incremental catchup when newer events appeared after marker
        // without scanning the entire audit_events / kernel_event_log tables.
        // Fall back to full scan if all probe rows are unprojected and more rows may exist.
        let need_full_scan =
            missing_rev.len() == tail.len() && tail.len() >= BACKFILL_PROBE_LIMIT;
        if !need_full_scan {
            let mut appended = 0usize;
            for rec in missing_rev.into_iter().rev() {
                let event =
                    audit_event_to_kernel_event(rec, None, CanonicalAuditOrigin::LegacyBackfill)?;
                provider.event_append("audit", &event)?;
                appended += 1;
            }
            let prev_total = marker
                .payload
                .get("legacy_events")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            write_backfill_marker(provider, prev_total.saturating_add(appended), appended)?;
            return Ok(appended);
        }
    }

    let audits = provider.list_all_audit_events()?;
    let existing = provider.event_query(&EventQueryFilter {
        stream: Some("audit".to_string()),
        source_ext: Some(CANONICAL_AUDIT_SOURCE.to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut seen = existing
        .into_iter()
        .map(|event| event.event_id)
        .collect::<std::collections::HashSet<_>>();
    let mut appended = 0usize;
    for rec in &audits {
        if !seen.insert(rec.event_id.clone()) {
            continue;
        }
        let event = audit_event_to_kernel_event(rec, None, CanonicalAuditOrigin::LegacyBackfill)?;
        provider.event_append("audit", &event)?;
        appended += 1;
    }
    if appended > 0 || provider.event_get(MARKER_EVENT_ID)?.is_none() {
        write_backfill_marker(provider, audits.len(), appended)?;
    }
    Ok(appended)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanonicalProjectionDigestReport {
    pub canonical_count: usize,
    pub projection_count: usize,
    pub missing_in_projection: usize,
    pub missing_in_canonical: usize,
    pub canonical_sha256: String,
    pub projection_sha256: String,
    pub in_sync: bool,
}

fn canonical_audit_fingerprint(rec: &AuditEventRecord) -> String {
    // 仅选取两边完全同源、不随自增 ID 或 JSON/时间格式漂移的 7 个确定性字段，
    // 经 JSON 数组序列化避免 target_id 等自由文本中的分隔符碰撞。
    serde_json::to_string(&[
        rec.evidence_sha256.as_str(),
        rec.domain.as_str(),
        rec.category.as_str(),
        rec.action.as_str(),
        rec.target_type.as_str(),
        rec.target_id.as_str(),
        rec.outcome.as_str(),
    ])
    .unwrap_or_else(|_| rec.evidence_sha256.clone())
}

fn multiset_sha256(counts: &std::collections::BTreeMap<String, usize>) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    for (fp, count) in counts {
        hasher.update(fp.as_bytes());
        hasher.update(b"\t");
        hasher.update(count.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 只读对账 `kernel_event_log` 规范审计流与 `audit_events` 投影表的多重集 SHA-256 摘要。
///
/// - `limit == 0`：全量对账（投影侧复用既有 `list_all_audit_events()`，规避 `query_audit_events`
///   默认 `50` 与上限 `100_000` 截断）；
/// - `limit > 0`：按 `created_at DESC`（同刻按 `event_id DESC`）对称截取两边最近
///   `limit.min(100_000)` 条，避免单边截断制造假漂移。
pub fn reconcile_audit_projection_digest(
    provider: &dyn StorageProvider,
    limit: usize,
) -> Result<CanonicalProjectionDigestReport> {
    let mut canonical_payloads = load_canonical_audit_events(provider)?;
    let projection_records = if limit == 0 {
        provider.list_all_audit_events()?
    } else {
        let effective_limit = limit.min(100_000);
        canonical_payloads.sort_by(|a, b| {
            b.audit_record
                .created_at
                .cmp(&a.audit_record.created_at)
                .then_with(|| b.audit_record.event_id.cmp(&a.audit_record.event_id))
        });
        canonical_payloads.truncate(effective_limit);
        provider.query_audit_events(&AuditQueryFilter {
            limit: effective_limit,
            ..Default::default()
        })?
    };

    let mut canonical_counts = std::collections::BTreeMap::new();
    for payload in &canonical_payloads {
        *canonical_counts
            .entry(canonical_audit_fingerprint(&payload.audit_record))
            .or_insert(0usize) += 1;
    }

    let mut projection_counts = std::collections::BTreeMap::new();
    for rec in &projection_records {
        *projection_counts
            .entry(canonical_audit_fingerprint(rec))
            .or_insert(0usize) += 1;
    }

    let mut missing_in_projection = 0usize;
    let mut missing_in_canonical = 0usize;
    for (fp, c_count) in &canonical_counts {
        let p_count = projection_counts.get(fp).copied().unwrap_or(0);
        missing_in_projection += c_count.saturating_sub(p_count);
    }
    for (fp, p_count) in &projection_counts {
        let c_count = canonical_counts.get(fp).copied().unwrap_or(0);
        missing_in_canonical += p_count.saturating_sub(c_count);
    }

    let canonical_sha256 = multiset_sha256(&canonical_counts);
    let projection_sha256 = multiset_sha256(&projection_counts);
    let in_sync = missing_in_projection == 0
        && missing_in_canonical == 0
        && canonical_sha256 == projection_sha256;

    Ok(CanonicalProjectionDigestReport {
        canonical_count: canonical_payloads.len(),
        projection_count: projection_records.len(),
        missing_in_projection,
        missing_in_canonical,
        canonical_sha256,
        projection_sha256,
        in_sync,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;

    struct CountingAuditEventSpy {
        audits: Vec<AuditEventRecord>,
        events: Mutex<HashMap<String, KernelEventRecord>>,
        list_all_calls: AtomicUsize,
        event_query_calls: AtomicUsize,
        query_audit_calls: AtomicUsize,
        event_get_calls: AtomicUsize,
    }

    impl CountingAuditEventSpy {
        fn new(audits: Vec<AuditEventRecord>) -> Self {
            Self {
                audits,
                events: Mutex::new(HashMap::new()),
                list_all_calls: AtomicUsize::new(0),
                event_query_calls: AtomicUsize::new(0),
                query_audit_calls: AtomicUsize::new(0),
                event_get_calls: AtomicUsize::new(0),
            }
        }

        fn reset_counts(&self) {
            self.list_all_calls.store(0, Ordering::SeqCst);
            self.event_query_calls.store(0, Ordering::SeqCst);
            self.query_audit_calls.store(0, Ordering::SeqCst);
            self.event_get_calls.store(0, Ordering::SeqCst);
        }
    }

    impl AuditStore for CountingAuditEventSpy {
        fn query_audit_events(&self, filter: &AuditQueryFilter) -> Result<Vec<AuditEventRecord>> {
            self.query_audit_calls.fetch_add(1, Ordering::SeqCst);
            let mut rows = self.audits.clone();
            rows.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            let lim = if filter.limit == 0 { 50 } else { filter.limit };
            rows.truncate(lim);
            Ok(rows)
        }

        fn list_all_audit_events(&self) -> Result<Vec<AuditEventRecord>> {
            self.list_all_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.audits.clone())
        }
    }

    impl EventLogStore for CountingAuditEventSpy {
        fn event_append(&self, _stream: &str, event: &KernelEventRecord) -> Result<()> {
            self.events
                .lock()
                .expect("lock")
                .insert(event.event_id.clone(), event.clone());
            Ok(())
        }

        fn event_get(&self, event_id: &str) -> Result<Option<KernelEventRecord>> {
            self.event_get_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.events.lock().expect("lock").get(event_id).cloned())
        }

        fn event_query(&self, _filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
            self.event_query_calls.fetch_add(1, Ordering::SeqCst);
            let events = self.events.lock().expect("lock");
            Ok(events
                .values()
                .filter(|e| e.stream == "audit" && e.source_ext == CANONICAL_AUDIT_SOURCE)
                .cloned()
                .collect())
        }

        fn event_replace_stream(
            &self,
            _stream: &str,
            _source_ext: &str,
            events: &[KernelEventRecord],
        ) -> Result<usize> {
            let mut map = self.events.lock().expect("lock");
            for ev in events {
                map.insert(ev.event_id.clone(), ev.clone());
            }
            Ok(events.len())
        }
    }

    fn sample_audit(id: &str, ts: &str) -> AuditEventRecord {
        AuditEventRecord {
            event_id: id.to_string(),
            trace_id: format!("trace-{id}"),
            session_id: "sess-1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "cli_user".to_string(),
            actor_id: "tester".to_string(),
            source_channel: "cli".to_string(),
            category: "asset_op".to_string(),
            action: "scan".to_string(),
            target_type: "file".to_string(),
            target_id: format!("/tmp/{id}"),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 10,
            evidence_sha256: "0".repeat(64),
            created_at: ts.to_string(),
        }
    }

    #[test]
    fn test_backfill_legacy_audit_o1_steady_state_and_gap_recovery() {
        let mut spy = CountingAuditEventSpy::new(vec![
            sample_audit("a1", "2026-12-04T00:00:01+00:00"),
            sample_audit("a2", "2026-12-04T00:00:02+00:00"),
            sample_audit("a3", "2026-12-04T00:00:03+00:00"),
        ]);

        // Initial cold run (no marker): falls back to full scan and seeds marker.
        assert_eq!(backfill_legacy_audit_impl(&spy).expect("cold backfill"), 3);
        assert_eq!(spy.list_all_calls.load(Ordering::SeqCst), 1);
        assert_eq!(spy.event_query_calls.load(Ordering::SeqCst), 1);

        // Steady-state rerun: must stay O(1) with 0 full-table scans.
        spy.reset_counts();
        assert_eq!(backfill_legacy_audit_impl(&spy).expect("steady backfill"), 0);
        assert_eq!(spy.list_all_calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.event_query_calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.query_audit_calls.load(Ordering::SeqCst), 1);
        assert_eq!(spy.event_get_calls.load(Ordering::SeqCst), 4); // 1 marker + 3 tail rows

        // Gap recovery: insert a new legacy row without canonical event while marker exists.
        spy.audits.push(sample_audit("a4", "2026-12-04T00:00:04+00:00"));
        spy.reset_counts();
        assert_eq!(backfill_legacy_audit_impl(&spy).expect("gap backfill"), 1);
        assert_eq!(spy.list_all_calls.load(Ordering::SeqCst), 0);
        assert_eq!(spy.event_query_calls.load(Ordering::SeqCst), 0);
        assert!(spy
            .event_get("a4")
            .expect("get")
            .is_some());
    }

    struct FlakyAuditStore {
        fail_intent: std::sync::atomic::AtomicBool,
        fail_completion: std::sync::atomic::AtomicBool,
        appended: Mutex<Vec<KernelEventRecord>>,
    }

    impl FlakyAuditStore {
        fn new(fail_intent: bool, fail_completion: bool) -> Self {
            Self {
                fail_intent: std::sync::atomic::AtomicBool::new(fail_intent),
                fail_completion: std::sync::atomic::AtomicBool::new(fail_completion),
                appended: Mutex::new(Vec::new()),
            }
        }
    }

    impl EventLogStore for FlakyAuditStore {
        fn event_append(&self, _stream: &str, event: &KernelEventRecord) -> Result<()> {
            let outcome = event
                .payload
                .get("audit_record")
                .and_then(|r| r.get("outcome"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if outcome == "intent" && self.fail_intent.load(Ordering::SeqCst) {
                bail!("simulated intent failure");
            }
            if outcome != "intent" && self.fail_completion.load(Ordering::SeqCst) {
                bail!("simulated completion failure");
            }
            self.appended.lock().expect("lock").push(event.clone());
            Ok(())
        }

        fn event_get(&self, event_id: &str) -> Result<Option<KernelEventRecord>> {
            Ok(self
                .appended
                .lock()
                .expect("lock")
                .iter()
                .find(|e| e.event_id == event_id)
                .cloned())
        }

        fn event_query(&self, _filter: &EventQueryFilter) -> Result<Vec<KernelEventRecord>> {
            Ok(self.appended.lock().expect("lock").clone())
        }

        fn event_replace_stream(
            &self,
            _stream: &str,
            _source_ext: &str,
            events: &[KernelEventRecord],
        ) -> Result<usize> {
            Ok(events.len())
        }
    }

    #[test]
    fn fail_closed_intent_blocks_and_completion_spills_to_outbox() {
        let trace_id = "trace-failclosed-1";
        let action = ActionEnvelope::new(trace_id, "mcp:test:env_gc");
        let intent_rec = AuditEventRecord {
            outcome: "intent".to_string(),
            ..sample_audit("aud-intent-1", "2026-12-06T00:00:01+00:00")
        };
        let intent_rec = AuditEventRecord {
            trace_id: trace_id.to_string(),
            ..intent_rec
        };

        // 1. Intent write failure must fail-closed before handler runs.
        let store_fail_intent = FlakyAuditStore::new(true, false);
        let err = record_audit_intent_store(&store_fail_intent, &intent_rec, &action);
        assert!(err.is_err());
        assert!(store_fail_intent.appended.lock().expect("lock").is_empty());

        // 2. Intent succeeds, completion fails 3x -> spills to JSONL outbox; intent stays pending.
        let tmp = tempfile::tempdir().expect("tempdir");
        let outbox = tmp.path().join("audit-outbox.jsonl");
        let store_fail_comp = FlakyAuditStore::new(false, true);
        record_audit_intent_store(&store_fail_comp, &intent_rec, &action).expect("intent ok");
        let comp_rec = AuditEventRecord {
            trace_id: trace_id.to_string(),
            outcome: "success".to_string(),
            ..sample_audit("aud-comp-1", "2026-12-06T00:00:02+00:00")
        };
        let wrote_inline = record_audit_completion_with_outbox_store(
            &store_fail_comp,
            &comp_rec,
            &action,
            &outbox,
        )
        .expect("outbox spill succeeds");
        assert!(!wrote_inline);
        assert!(outbox.exists());
        assert_eq!(
            pending_audit_intents_store(&store_fail_comp, 10)
                .expect("pending")
                .len(),
            1
        );

        // 3. Recovery: flush_audit_outbox replays completion & clears pending intent.
        store_fail_comp.fail_completion.store(false, Ordering::SeqCst);
        let replayed = flush_audit_outbox_store(&store_fail_comp, &outbox).expect("flush");
        assert_eq!(replayed, 1);
        assert!(!outbox.exists());
        assert_eq!(
            pending_audit_intents_store(&store_fail_comp, 10)
                .expect("pending after flush")
                .len(),
            0
        );
    }

    #[test]
    fn test_reconcile_audit_projection_digest_in_sync_after_dual_write() {
        use crate::audit::{AuditEventInput, AuditLogger};
        use crate::storage::Storage;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        for i in 0..3 {
            let input = AuditEventInput::in_agent("mcp", "asset_op", format!("scan_{i}"))
                .with_session("sess-reconcile-sync")
                .with_target("file", format!("/tmp/reconcile-{i}.rs"))
                .with_outcome("success")
                .with_delta(serde_json::json!({ "idx": i }))
                .with_elapsed_us(10 + i as i64);
            let emitted = AuditLogger::record(&storage, input).expect("audit record");
            assert!(emitted.is_some());
        }

        let full = reconcile_audit_projection_digest(storage.provider().as_ref(), 0)
            .expect("full reconcile");
        assert!(full.in_sync);
        assert_eq!(full.canonical_count, 3);
        assert_eq!(full.projection_count, 3);
        assert_eq!(full.missing_in_projection, 0);
        assert_eq!(full.missing_in_canonical, 0);
        assert_eq!(full.canonical_sha256.len(), 64);
        assert_eq!(full.canonical_sha256, full.projection_sha256);

        let windowed = reconcile_audit_projection_digest(storage.provider().as_ref(), 2)
            .expect("windowed reconcile");
        assert!(windowed.in_sync);
        assert_eq!(windowed.canonical_count, 2);
        assert_eq!(windowed.projection_count, 2);
        assert_eq!(windowed.missing_in_projection, 0);
        assert_eq!(windowed.missing_in_canonical, 0);
        assert_eq!(windowed.canonical_sha256, windowed.projection_sha256);
    }

    #[test]
    fn test_reconcile_audit_projection_digest_detects_missing_in_canonical() {
        use crate::audit::{AuditEventInput, AuditLogger};
        use crate::storage::Storage;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let base = AuditEventInput::in_agent("cli", "asset_op", "scan_base")
            .with_session("sess-reconcile-proj-only")
            .with_target("file", "/tmp/base.rs")
            .with_outcome("success");
        AuditLogger::record(&storage, base)
            .expect("record base")
            .expect("emitted");

        // 绕过 kernel_event_log 仅写 audit_events 投影表
        let extra = sample_audit("aud-proj-only-1", "2026-12-27T08:00:00+00:00");
        storage
            .insert_audit_event(&extra)
            .expect("insert projection only");

        let report = reconcile_audit_projection_digest(storage.provider().as_ref(), 0)
            .expect("reconcile");
        assert!(!report.in_sync);
        assert_eq!(report.canonical_count, 1);
        assert_eq!(report.projection_count, 2);
        assert_eq!(report.missing_in_canonical, 1);
        assert_eq!(report.missing_in_projection, 0);
        assert_ne!(report.canonical_sha256, report.projection_sha256);
    }

    #[test]
    fn test_reconcile_audit_projection_digest_detects_missing_in_projection() {
        use crate::audit::{AuditEventInput, AuditLogger};
        use crate::storage::Storage;

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let base = AuditEventInput::in_agent("cli", "asset_op", "scan_base")
            .with_session("sess-reconcile-canon-only")
            .with_target("file", "/tmp/base.rs")
            .with_outcome("success");
        AuditLogger::record(&storage, base)
            .expect("record base")
            .expect("emitted");

        // 仅写 kernel_event_log 规范事件流，不写 audit_events 投影表
        let extra = sample_audit("aud-canon-only-1", "2026-12-27T08:00:01+00:00");
        record_audit_event(storage.provider().as_ref(), &extra, None)
            .expect("append canonical only");

        let report = reconcile_audit_projection_digest(storage.provider().as_ref(), 0)
            .expect("reconcile");
        assert!(!report.in_sync);
        assert_eq!(report.canonical_count, 2);
        assert_eq!(report.projection_count, 1);
        assert_eq!(report.missing_in_projection, 1);
        assert_eq!(report.missing_in_canonical, 0);
        assert_ne!(report.canonical_sha256, report.projection_sha256);
    }
}
