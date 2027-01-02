//! 审计哈希链证据账本 (`audit_chain.jsonl` · Phase 85 / ISSUE #59)
//!
//! Append-Only JSONL，与存储后端无关（SQLite / PG / DuckDB 通用），仅记录 `IN_AGENT` 域事件。
//! 每行：`hash = sha256(prev | seq | event_id | agent_id | session_id | principal | action | target | outcome | evidence_sha256)`，
//! 首行 `prev = "GENESIS"`。任何一行被改动、删除或重排，`verify` 都会指出首个断点。
//!
//! 跨进程（Hook 每次调用都是独立进程）用 OS 建议锁 (`File::try_lock`) 串行化追加。

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::benchmark::provenance::sha256_hex;
use crate::storage::models::AuditEventRecord;

use super::chain_anchor::prune_old_chain_archives;
pub use super::chain_anchor::ChainArchiveAnchor;

pub const GENESIS: &str = "GENESIS";
const DEFAULT_MAX_CHAIN_BYTES: u64 = 10 * 1024 * 1024;
const MAX_CHAIN_ARCHIVES: usize = 5;

#[cfg(test)]
std::thread_local! {
    static TEST_MAX_CHAIN_BYTES_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn max_chain_bytes() -> u64 {
    #[cfg(test)]
    if let Some(v) = TEST_MAX_CHAIN_BYTES_OVERRIDE.with(|c| c.get()) {
        return v;
    }
    std::env::var("AGENT_BODY_AUDIT_CHAIN_MAX_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(DEFAULT_MAX_CHAIN_BYTES)
}

fn list_chain_archives(path: &Path) -> Vec<(String, PathBuf)> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("audit_chain");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("jsonl");
    let prefix = format!("{}.", stem);
    let suffix = format!(".{}", ext);
    let active_name = format!("{}.{}", stem, ext);
    let anchors_name = super::chain_anchor::anchors_file_name(stem);
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut archives: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|ent| {
            let p = ent.path();
            if !p.is_file() {
                return None;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name != active_name
                && name != anchors_name
                && name.starts_with(&prefix)
                && name.ends_with(&suffix)
            {
                Some((name, p))
            } else {
                None
            }
        })
        .collect();
    archives.sort_by(|a, b| a.0.cmp(&b.0));
    archives
}

fn read_latest_archive_anchor(path: &Path) -> Result<Option<(u64, String, String)>> {
    for (name, arc_path) in list_chain_archives(path).into_iter().rev() {
        if let Some(tail) = read_last_chain_entry(&arc_path)? {
            return Ok(Some((tail.seq, tail.hash, name)));
        }
    }
    Ok(None)
}

fn rotate_chain_if_needed(path: &Path) -> Result<Option<(u64, String, String)>> {
    let max_bytes = max_chain_bytes();
    let Ok(meta) = fs::metadata(path) else {
        return Ok(None);
    };
    if meta.len() < max_bytes {
        return Ok(None);
    }
    let Some(parent) = path.parent() else {
        return Ok(None);
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("audit_chain");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("jsonl");
    let tail = read_last_chain_entry(path)?;
    let ts_ms = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    for idx in 0u32..1000 {
        let archive_name = format!("{}.{:015}.{}.{}", stem, ts_ms, idx, ext);
        let candidate = parent.join(&archive_name);
        if !candidate.exists() {
            fs::rename(path, &candidate)?;
            prune_old_chain_archives(parent, stem, ext, MAX_CHAIN_ARCHIVES);
            return Ok(tail.map(|e| (e.seq, e.hash, archive_name)));
        }
    }
    anyhow::bail!("审计链归档命名冲突: {}", path.display())
}

/// 判定事件是否应进入强防篡改 `audit_chain.jsonl`（过滤高频只读/心跳成功噪音，保留高风险与失败事件）。
pub fn should_record_in_chain(rec: &AuditEventRecord) -> bool {
    if rec.domain != "IN_AGENT" {
        return false;
    }
    if rec.outcome != "success" {
        return true;
    }
    !matches!(
        (rec.category.as_str(), rec.action.as_str()),
        ("hook_pre_guard", "read_file")
            | ("perf", "perf_snapshot")
            | ("perf_awr", "perf_snapshot")
            | ("memory_op", "pg_tx_append")
            | ("memory_op", "seekdb_append")
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChainEntry {
    pub seq: u64,
    pub ts: String,
    pub event_id: String,
    pub agent_id: String,
    pub session_id: String,
    pub principal: String,
    pub action: String,
    pub target: String,
    pub outcome: String,
    pub evidence_sha256: String,
    pub prev: String,
    pub hash: String,
    /// ed25519 签名（hex，对 `hash` 的 32 字节摘要签名）；未启用签名时缺省，不参与 `hash` 计算
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
    /// 签名公钥（hex，32 字节）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pubkey: Option<String>,
    /// 若本条目为轮转后新文件的首条，记录被轮转归档的前序文件名（参与 hash 计算，防截断伪造）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated_from: Option<String>,
}

impl ChainEntry {
    fn compute_hash(&self) -> String {
        let fields: [&str; 10] = [
            &self.prev,
            &self.ts,
            &self.event_id,
            &self.agent_id,
            &self.session_id,
            &self.principal,
            &self.action,
            &self.target,
            &self.outcome,
            &self.evidence_sha256,
        ];
        let mut canonical = format!("seq={};", self.seq);
        for f in fields {
            canonical.push_str(&format!("{}:{};", f.len(), f));
        }
        if let Some(ref prev_file) = self.rotated_from {
            canonical.push_str(&format!("rotated_from={}:{};", prev_file.len(), prev_file));
        }
        sha256_hex(&canonical)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerifyReport {
    pub path: String,
    pub total: u64,
    pub ok: bool,
    /// 首个断点的 `seq`（行号从 1 起）；链完整则为 `None`
    pub broken_at: Option<u64>,
    pub reason: String,
    /// 带有效签名的条目数
    #[serde(default)]
    pub signed: u64,
}

/// 校验选项
#[derive(Debug, Clone, Default)]
pub struct VerifyOpts {
    /// 要求每条都带有效签名（防“重算整链并剥离签名”）
    pub require_signed: bool,
    /// 钉住信任公钥（hex）；不钉则只校验“签名与条目内嵌公钥自洽”
    pub trusted_pubkey: Option<String>,
}

// ───────── ed25519 签名（Phase 85 · identity.sign）─────────

/// 签名密钥文件：`AGENT_BODY_AUDIT_KEY` > `<chain_dir>/audit_signing.key` > `<default_data_dir>/audit_signing.key`（hex 种子，0600）
pub fn key_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_AUDIT_KEY") {
        if !p.trim().is_empty() {
            return PathBuf::from(p.trim());
        }
    }
    crate::config::effective_data_dir().join("audit_signing.key")
}

/// 根据目标账本路径解析密钥文件：环境变量优先，其次使用账本同目录 `audit_signing.key`。
pub fn key_path_for_chain(chain_path: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_AUDIT_KEY") {
        if !p.trim().is_empty() {
            return PathBuf::from(p.trim());
        }
    }
    if let Some(parent) = chain_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        return parent.join("audit_signing.key");
    }
    crate::config::effective_data_dir().join("audit_signing.key")
}

fn random_seed() -> [u8; 32] {
    use std::io::Read;
    let mut seed = [0u8; 32];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        if f.read_exact(&mut seed).is_ok() {
            return seed;
        }
    }
    // 回退：两个 UUIDv4（getrandom 来源）
    seed[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    seed[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    seed
}

fn hex_encode(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// 载入签名密钥；`create=true` 时不存在则生成并以 0600 落盘
pub fn load_signing_key(path: &Path, create: bool) -> Result<Option<ed25519_dalek::SigningKey>> {
    if path.exists() {
        let raw = fs::read_to_string(path)?;
        let bytes = hex_decode(&raw).filter(|b| b.len() == 32);
        let bytes = bytes.ok_or_else(|| anyhow::anyhow!("签名密钥文件格式无效: {}", path.display()))?;
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&bytes);
        return Ok(Some(ed25519_dalek::SigningKey::from_bytes(&seed)));
    }
    if !create {
        return Ok(None);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seed = random_seed();
    {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path)?;
        writeln!(f, "{}", hex_encode(&seed))?;
    }
    Ok(Some(ed25519_dalek::SigningKey::from_bytes(&seed)))
}

/// 公钥 hex
pub fn pubkey_hex(key: &ed25519_dalek::SigningKey) -> String {
    hex_encode(key.verifying_key().as_bytes())
}

/// 是否启用签名：环境 `AGENT_BODY_AUDIT_SIGN`(1/0) 优先；生产构建默认启用（`true`）；
/// 单元测试下未显式设置环境变量则关闭。
pub fn signing_enabled() -> bool {
    if let Ok(v) = std::env::var("AGENT_BODY_AUDIT_SIGN") {
        let lower = v.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "0" | "false" | "off" | "no") {
            return false;
        }
        return matches!(lower.as_str(), "1" | "true" | "on" | "yes");
    }
    !cfg!(test)
}

fn verify_sig(e: &ChainEntry) -> std::result::Result<bool, &'static str> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let (Some(sig), Some(pk)) = (&e.sig, &e.pubkey) else {
        return Ok(false);
    };
    let pk_b = hex_decode(pk).filter(|b| b.len() == 32).ok_or("公钥格式无效")?;
    let sig_b = hex_decode(sig).filter(|b| b.len() == 64).ok_or("签名格式无效")?;
    let mut pk_a = [0u8; 32];
    pk_a.copy_from_slice(&pk_b);
    let mut sig_a = [0u8; 64];
    sig_a.copy_from_slice(&sig_b);
    let vk = VerifyingKey::from_bytes(&pk_a).map_err(|_| "公钥无效")?;
    vk.verify(e.hash.as_bytes(), &Signature::from_bytes(&sig_a))
        .map_err(|_| "签名校验失败")?;
    Ok(true)
}

/// 默认账本路径：`AGENT_BODY_AUDIT_CHAIN` > `<default_data_dir>/audit_chain.jsonl`；
/// 单元测试（`cfg!(test)`）下未显式指定环境变量则禁用，避免污染宿主账本。
pub fn default_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("AGENT_BODY_AUDIT_CHAIN") {
        let p = p.trim();
        if p.eq_ignore_ascii_case("off") || p.is_empty() {
            return None;
        }
        return Some(PathBuf::from(p));
    }
    if cfg!(test) {
        return None;
    }
    Some(crate::config::effective_data_dir().join("audit_chain.jsonl"))
}

/// 审计链文件锁争用原子统计快照。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditChainLockStats {
    pub acquires: u64,
    pub total_wait_us: u64,
    pub max_wait_us: u64,
    pub timeouts: u64,
}

static LOCK_ACQUIRES: AtomicU64 = AtomicU64::new(0);
static LOCK_TOTAL_WAIT_US: AtomicU64 = AtomicU64::new(0);
static LOCK_MAX_WAIT_US: AtomicU64 = AtomicU64::new(0);
static LOCK_TIMEOUTS: AtomicU64 = AtomicU64::new(0);

/// 读取进程内累计的审计链文件锁争用统计。
pub fn chain_lock_stats() -> AuditChainLockStats {
    AuditChainLockStats {
        acquires: LOCK_ACQUIRES.load(Ordering::Relaxed),
        total_wait_us: LOCK_TOTAL_WAIT_US.load(Ordering::Relaxed),
        max_wait_us: LOCK_MAX_WAIT_US.load(Ordering::Relaxed),
        timeouts: LOCK_TIMEOUTS.load(Ordering::Relaxed),
    }
}

struct LockGuard(fs::File);

impl Drop for LockGuard {
    fn drop(&mut self) {
        if let Err(err) = self.0.unlock() {
            eprintln!("[AuditChain] 释放文件锁失败: {}", err);
        }
    }
}

fn acquire_lock(path: &Path) -> Result<LockGuard> {
    let lock = path.with_extension("lock");
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(&lock)?;
    let wait_start = Instant::now();
    for _ in 0..500 {
        match file.try_lock() {
            Ok(()) => {
                let wait_us = wait_start.elapsed().as_micros().min(u64::MAX as u128) as u64;
                LOCK_ACQUIRES.fetch_add(1, Ordering::Relaxed);
                LOCK_TOTAL_WAIT_US.fetch_add(wait_us, Ordering::Relaxed);
                LOCK_MAX_WAIT_US.fetch_max(wait_us, Ordering::Relaxed);
                return Ok(LockGuard(file));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
        }
    }
    let wait_us = wait_start.elapsed().as_micros().min(u64::MAX as u128) as u64;
    LOCK_TOTAL_WAIT_US.fetch_add(wait_us, Ordering::Relaxed);
    LOCK_MAX_WAIT_US.fetch_max(wait_us, Ordering::Relaxed);
    LOCK_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
    anyhow::bail!("审计链锁获取超时: {}", lock.display())
}

/// 从审计链文件末尾反向读取最后一条有效 `ChainEntry`（O(1) 尾部窗口寻道，避免全文件扫描）。
fn read_last_chain_entry(path: &Path) -> Result<Option<ChainEntry>> {
    if !path.exists() {
        return Ok(None);
    }
    let mut f = fs::File::open(path)?;
    let file_len = f.metadata()?.len();
    if file_len == 0 {
        return Ok(None);
    }
    let mut window: u64 = 8192;
    loop {
        let start = file_len.saturating_sub(window);
        let to_read = (file_len - start) as usize;
        f.seek(SeekFrom::Start(start))?;
        let mut buf = vec![0u8; to_read];
        f.read_exact(&mut buf)?;
        let lossy = String::from_utf8_lossy(&buf);
        let slice = if start > 0 {
            match lossy.find('\n') {
                Some(nl) => &lossy[nl + 1..],
                None => {
                    window = window.saturating_mul(2);
                    continue;
                }
            }
        } else {
            lossy.as_ref()
        };
        if let Some(entry) = slice
            .lines()
            .rev()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .find_map(|l| serde_json::from_str::<ChainEntry>(l).ok())
        {
            return Ok(Some(entry));
        }
        if start == 0 {
            return Ok(None);
        }
        window = window.saturating_mul(2);
    }
}

fn scan_append_state(path: &Path, event_id: &str) -> Result<(Option<ChainEntry>, Option<ChainEntry>)> {
    if !path.exists() {
        return Ok((None, None));
    }
    let content = fs::read_to_string(path)?;
    let event_id_marker = format!("\"event_id\":\"{event_id}\"");
    let mut existing = None;
    let mut last_line = None;
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if existing.is_none() && trimmed.contains(&event_id_marker) {
            if let Ok(entry) = serde_json::from_str::<ChainEntry>(trimmed) {
                if entry.event_id == event_id {
                    existing = Some(entry);
                }
            }
        }
        last_line = Some(trimmed);
    }
    let last = match last_line {
        Some(line) => serde_json::from_str::<ChainEntry>(line).ok().or_else(|| {
            content
                .lines()
                .rev()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .find_map(|l| serde_json::from_str::<ChainEntry>(l).ok())
        }),
        None => None,
    };
    Ok((existing, last))
}

fn record_principal(rec: &AuditEventRecord) -> String {
    rec.before_after_delta
        .get("agent_principal")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

pub(crate) fn entry_matches_record(entry: &ChainEntry, rec: &AuditEventRecord) -> bool {
    entry.ts == rec.created_at
        && entry.agent_id == rec.actor_id
        && entry.session_id == rec.session_id
        && entry.principal == record_principal(rec)
        && entry.action == format!("{}:{}", rec.category, rec.action)
        && entry.target == rec.target_id
        && entry.outcome == rec.outcome
        && entry.evidence_sha256 == rec.evidence_sha256
}

/// 追加一条 `IN_AGENT` 审计事件到账本；非 `IN_AGENT` 域直接忽略
pub fn append_record(path: &Path, rec: &AuditEventRecord) -> Result<Option<ChainEntry>> {
    let key = if signing_enabled() { load_signing_key(&key_path_for_chain(path), true)? } else { None };
    append_record_signed(path, rec, key.as_ref())
}

/// 追加并（可选）用 ed25519 对条目 `hash` 签名（全文件幂等去重校验）
pub fn append_record_signed(
    path: &Path,
    rec: &AuditEventRecord,
    key: Option<&ed25519_dalek::SigningKey>,
) -> Result<Option<ChainEntry>> {
    append_record_signed_inner(path, rec, key, true)
}

fn append_record_fast(path: &Path, rec: &AuditEventRecord) -> Result<Option<ChainEntry>> {
    let key = if signing_enabled() { load_signing_key(&key_path_for_chain(path), true)? } else { None };
    append_record_signed_inner(path, rec, key.as_ref(), false)
}

fn append_record_signed_inner(
    path: &Path,
    rec: &AuditEventRecord,
    key: Option<&ed25519_dalek::SigningKey>,
    check_duplicate: bool,
) -> Result<Option<ChainEntry>> {
    if rec.domain != "IN_AGENT" {
        return Ok(None);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _guard = acquire_lock(path)?;
    let rotated_anchor = rotate_chain_if_needed(path)?;
    let last = if check_duplicate {
        let (existing, last) = scan_append_state(path, &rec.event_id)?;
        if let Some(existing) = existing {
            if entry_matches_record(&existing, rec) {
                return Ok(Some(existing));
            }
            anyhow::bail!("审计链 event_id 内容冲突: {}", rec.event_id);
        }
        last
    } else {
        read_last_chain_entry(path)?
    };
    let (seq, prev, rotated_from) = match last {
        Some(e) => (e.seq + 1, e.hash, None),
        None => match rotated_anchor {
            Some((prev_seq, prev_hash, arc_name)) => (prev_seq + 1, prev_hash, Some(arc_name)),
            None => match read_latest_archive_anchor(path)? {
                Some((prev_seq, prev_hash, arc_name)) => (prev_seq + 1, prev_hash, Some(arc_name)),
                None => (1, GENESIS.to_string(), None),
            },
        },
    };
    let mut entry = ChainEntry {
        seq,
        ts: rec.created_at.clone(),
        event_id: rec.event_id.clone(),
        agent_id: rec.actor_id.clone(),
        session_id: rec.session_id.clone(),
        principal: record_principal(rec),
        action: format!("{}:{}", rec.category, rec.action),
        target: rec.target_id.clone(),
        outcome: rec.outcome.clone(),
        evidence_sha256: rec.evidence_sha256.clone(),
        prev,
        hash: String::new(),
        sig: None,
        pubkey: None,
        rotated_from,
    };
    entry.hash = entry.compute_hash();
    if let Some(k) = key {
        use ed25519_dalek::Signer;
        entry.sig = Some(hex_encode(&k.sign(entry.hash.as_bytes()).to_bytes()));
        entry.pubkey = Some(pubkey_hex(k));
    }
    let mut open_opts = OpenOptions::new();
    open_opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let mut f = open_opts.open(path)?;
    writeln!(f, "{}", serde_json::to_string(&entry)?)?;
    Ok(Some(entry))
}

fn same_chain_record(a: &AuditEventRecord, b: &AuditEventRecord) -> bool {
    a.created_at == b.created_at
        && a.actor_id == b.actor_id
        && a.session_id == b.session_id
        && record_principal(a) == record_principal(b)
        && a.category == b.category
        && a.action == b.action
        && a.target_id == b.target_id
        && a.outcome == b.outcome
        && a.evidence_sha256 == b.evidence_sha256
}

/// 顺序重建强防篡改审计链（仅写入 `should_record_in_chain` 事件并按 `event_id` 幂等去重，不触发中途轮转）。
pub(crate) fn write_rebuilt_chain(path: &Path, records: &[&AuditEventRecord]) -> Result<usize> {
    let key = if signing_enabled() { load_signing_key(&key_path_for_chain(path), true)? } else { None };
    let mut open_opts = OpenOptions::new();
    open_opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let file = open_opts.open(path)?;
    let mut writer = std::io::BufWriter::new(file);
    let mut seen: std::collections::BTreeMap<&str, &AuditEventRecord> =
        std::collections::BTreeMap::new();
    let mut prev = GENESIS.to_string();
    let mut seq = 1u64;
    for &rec in records {
        if !should_record_in_chain(rec) {
            continue;
        }
        if let Some(&existing) = seen.get(rec.event_id.as_str()) {
            if same_chain_record(existing, rec) {
                continue;
            }
            anyhow::bail!("审计链 event_id 内容冲突: {}", rec.event_id);
        }
        seen.insert(rec.event_id.as_str(), rec);
        let mut entry = ChainEntry {
            seq,
            ts: rec.created_at.clone(),
            event_id: rec.event_id.clone(),
            agent_id: rec.actor_id.clone(),
            session_id: rec.session_id.clone(),
            principal: record_principal(rec),
            action: format!("{}:{}", rec.category, rec.action),
            target: rec.target_id.clone(),
            outcome: rec.outcome.clone(),
            evidence_sha256: rec.evidence_sha256.clone(),
            prev: std::mem::take(&mut prev),
            hash: String::new(),
            sig: None,
            pubkey: None,
            rotated_from: None,
        };
        entry.hash = entry.compute_hash();
        if let Some(ref k) = key {
            use ed25519_dalek::Signer;
            entry.sig = Some(hex_encode(&k.sign(entry.hash.as_bytes()).to_bytes()));
            entry.pubkey = Some(pubkey_hex(k));
        }
        writeln!(writer, "{}", serde_json::to_string(&entry)?)?;
        prev = entry.hash;
        seq += 1;
    }
    writer.flush()?;
    writer.get_ref().sync_all()?;
    Ok((seq - 1) as usize)
}

/// 尽力追加到默认账本，失败只记 stderr，绝不中断主流程
pub fn append_best_effort(rec: &AuditEventRecord) {
    if !should_record_in_chain(rec) {
        return;
    }
    if let Some(p) = default_path() {
        if let Err(e) = append_record_fast(&p, rec) {
            eprintln!("[AuditChain] 追加失败(已降级忽略): {}", e);
        }
    }
}

/// 校验整条链：逐行重算哈希、核对 `prev` 衔接与 `seq` 连续性
pub fn verify(path: &Path) -> Result<VerifyReport> {
    verify_with(path, &VerifyOpts::default())
}

pub(crate) fn is_safe_archive_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name)
}

fn read_first_chain_entry(path: &Path) -> Result<Option<ChainEntry>> {
    if !path.exists() {
        return Ok(None);
    }
    let f = fs::File::open(path)?;
    for line in BufReader::new(f).lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        return Ok(serde_json::from_str::<ChainEntry>(trimmed).ok());
    }
    Ok(None)
}

/// 带选项的链校验（签名要求 / 公钥钉扎）
pub fn verify_with(path: &Path, opts: &VerifyOpts) -> Result<VerifyReport> {
    let display = path.display().to_string();
    if !path.exists() {
        return Ok(VerifyReport {
            path: display,
            total: 0,
            ok: false,
            broken_at: None,
            reason: "审计哈希链账本文件不存在（fail-closed：无法验证完整性）".to_string(),
            signed: 0,
        });
    }
    let f = fs::File::open(path)?;
    let mut prev = GENESIS.to_string();
    let mut expect_seq = 1u64;
    let mut first_entry = true;
    let mut total = 0u64;
    let mut signed = 0u64;
    for (idx, line) in BufReader::new(f).lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        total += 1;
        let broken = |reason: &str| VerifyReport {
            path: display.clone(),
            total,
            ok: false,
            broken_at: Some((idx + 1) as u64),
            reason: reason.to_string(),
            signed,
        };
        let e: ChainEntry = match serde_json::from_str(line.trim()) {
            Ok(e) => e,
            Err(_) => return Ok(broken("行无法解析为链条目")),
        };
        if first_entry {
            first_entry = false;
            if e.seq == 1 {
                if e.prev != GENESIS || e.rotated_from.is_some() {
                    return Ok(broken("首条记录 GENESIS 或 rotated_from 不合法"));
                }
            } else {
                let Some(ref prev_name) = e.rotated_from else {
                    return Ok(broken("seq 不连续（疑似删除或重排）"));
                };
                if e.prev == GENESIS
                    || e.prev.len() != 64
                    || !e.prev.bytes().all(|b| b.is_ascii_hexdigit())
                    || !is_safe_archive_filename(prev_name)
                {
                    return Ok(broken("跨文件轮转锚点不合法"));
                }
                if let Some(prev_path) = path.parent().map(|d| d.join(prev_name)) {
                    if prev_path.exists() {
                        match read_last_chain_entry(&prev_path)? {
                            Some(prev_tail)
                                if prev_tail.seq + 1 == e.seq
                                    && prev_tail.hash == e.prev
                                    && prev_tail.hash == prev_tail.compute_hash() => {}
                            _ => return Ok(broken("跨文件轮转衔接断裂（prev/seq 与前序归档尾节点不匹配或前序尾节点被篡改）")),
                        }
                    }
                }
                expect_seq = e.seq;
                prev = e.prev.clone();
            }
        }
        if e.seq != expect_seq {
            return Ok(broken("seq 不连续（疑似删除或重排）"));
        }
        if e.prev != prev {
            return Ok(broken("prev 与上一条 hash 不衔接"));
        }
        if e.hash != e.compute_hash() {
            return Ok(broken("hash 与内容不符（疑似篡改）"));
        }
        if e.sig.is_some() != e.pubkey.is_some() {
            return Ok(broken("签名与公钥字段不完整（疑似半剥离）"));
        }
        match verify_sig(&e) {
            Ok(true) => {
                if let Some(trusted) = &opts.trusted_pubkey {
                    if e.pubkey.as_deref().map(|p| !p.eq_ignore_ascii_case(trusted.trim())).unwrap_or(true) {
                        return Ok(broken("签名公钥不是钉扎的受信公钥"));
                    }
                }
                signed += 1;
            }
            Ok(false) => {
                if opts.require_signed || opts.trusted_pubkey.is_some() {
                    return Ok(broken("条目缺少签名（要求签名）"));
                }
            }
            Err(msg) => return Ok(broken(msg)),
        }
        prev = e.hash;
        expect_seq += 1;
    }
    Ok(VerifyReport {
        path: display,
        total,
        ok: true,
        broken_at: None,
        reason: if signed == total && total > 0 {
            "链完整，全部条目签名有效".to_string()
        } else if signed > 0 {
            format!("链完整，{}/{} 条带有效签名", signed, total)
        } else {
            "链完整（无签名）".to_string()
        },
        signed,
    })
}

/// 端到端校验所有同目录历史轮转归档及当前活跃链文件，并核验段间 `seq`/`prev` 哈希连续性。
pub fn verify_with_archives(active_path: &Path, opts: &VerifyOpts) -> Result<VerifyReport> {
    let mut segments: Vec<PathBuf> = list_chain_archives(active_path)
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    if active_path.exists() {
        segments.push(active_path.to_path_buf());
    }
    if segments.is_empty() {
        return verify_with(active_path, opts);
    }
    let mut total = 0u64;
    let mut signed = 0u64;
    let mut prev_tail: Option<ChainEntry> = None;
    for seg in &segments {
        let rep = verify_with(seg, opts)?;
        if !rep.ok {
            return Ok(rep);
        }
        if rep.total == 0 {
            continue;
        }
        if let Some(ref pt) = prev_tail {
            match read_first_chain_entry(seg)? {
                Some(first) if first.seq == pt.seq + 1 && first.prev == pt.hash => {}
                _ => {
                    return Ok(VerifyReport {
                        path: seg.display().to_string(),
                        total: total + 1,
                        ok: false,
                        broken_at: Some(1),
                        reason: "归档段间衔接断裂（prev/seq 与上一归档尾节点不匹配）".to_string(),
                        signed,
                    });
                }
            }
        }
        total += rep.total;
        signed += rep.signed;
        prev_tail = read_last_chain_entry(seg)?;
    }
    Ok(VerifyReport {
        path: active_path.display().to_string(),
        total,
        ok: true,
        broken_at: None,
        reason: if signed == total && total > 0 {
            format!("{} 段账本链完整，全部条目签名有效", segments.len())
        } else if signed > 0 {
            format!("{} 段账本链完整，{}/{} 条带有效签名", segments.len(), signed, total)
        } else {
            format!("{} 段账本链完整（无签名）", segments.len())
        },
        signed,
    })
}

impl ChainEntry {
    /// 单条条目自校验（不依赖前后文），供独立验证者逐条核对
    pub fn hash_ok(&self) -> bool {
        self.hash == self.compute_hash()
    }
}

/// 证据包：指定 Agent 的条目 + 整链校验结论 + 链头哈希，供外部合规/策略产品消费
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidencePack {
    pub generated_at: String,
    pub agent_id: Option<String>,
    pub entries: Vec<ChainEntry>,
    pub entries_hash_ok: bool,
    pub chain_verify: VerifyReport,
    pub chain_head_hash: String,
}

/// 构建证据包并写入 `out`（JSON）
pub fn export_pack(path: &Path, agent_id: Option<&str>, out: &Path) -> Result<EvidencePack> {
    let entries = read_entries(path, agent_id)?;
    let head = read_entries(path, None)?
        .last()
        .map(|e| e.hash.clone())
        .unwrap_or_else(|| GENESIS.to_string());
    let pack = EvidencePack {
        generated_at: chrono::Utc::now().to_rfc3339(),
        agent_id: agent_id.map(|s| s.to_string()),
        entries_hash_ok: entries.iter().all(|e| e.hash_ok()),
        entries,
        chain_verify: verify(path)?,
        chain_head_hash: head,
    };
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out, serde_json::to_string_pretty(&pack)?)?;
    Ok(pack)
}

/// 读取某 Agent 的全部链条目（`agent_id` 为空则返回全部），供追溯与证据包导出
pub fn read_entries(path: &Path, agent_id: Option<&str>) -> Result<Vec<ChainEntry>> {
    if !path.exists() {
        return Ok(vec![]);
    }
    let f = fs::File::open(path)?;
    let mut out = Vec::new();
    for line in BufReader::new(f).lines().map_while(|l| l.ok()) {
        if let Ok(e) = serde_json::from_str::<ChainEntry>(line.trim()) {
            if agent_id.map(|a| a == e.agent_id).unwrap_or(true) {
                out.push(e);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditEventInput, AuditLogger};

    fn rec(action: &str, domain_in: bool) -> AuditEventRecord {
        let input = if domain_in {
            AuditEventInput::in_agent("hook", "cat", action).with_actor("agt-1")
        } else {
            AuditEventInput::out_of_agent("daemon_scheduler", "daemon", "cat", action)
        };
        AuditLogger::build_sanitized_record(input)
    }

    #[test]
    fn append_verify_and_tamper_detection() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit_chain.jsonl");
        assert!(!verify(&p).unwrap().ok);
        for i in 0..5 {
            assert!(append_record(&p, &rec(&format!("a{}", i), true)).unwrap().is_some());
        }
        // OUT_OF_AGENT 不入链
        assert!(append_record(&p, &rec("sys", false)).unwrap().is_none());
        let r = verify(&p).unwrap();
        assert!(r.ok && r.total == 5, "{:?}", r);

        // 篡改第 3 行 outcome
        let text = fs::read_to_string(&p).unwrap();
        let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        lines[2] = lines[2].replace("\"outcome\":\"success\"", "\"outcome\":\"failed\"");
        fs::write(&p, lines.join("\n") + "\n").unwrap();
        let r = verify(&p).unwrap();
        assert!(!r.ok);
        assert_eq!(r.broken_at, Some(3));

        // 删除第 2 行 -> seq 断裂
        let mut lines2: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        lines2.remove(1);
        fs::write(&p, lines2.join("\n") + "\n").unwrap();
        let r = verify(&p).unwrap();
        assert!(!r.ok);
        assert_eq!(r.broken_at, Some(2));
    }

    #[test]
    fn append_is_idempotent_and_rejects_conflicting_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit_chain.jsonl");
        let record = rec("same-event", true);
        append_record(&p, &record).unwrap();
        append_record(&p, &record).unwrap();
        assert_eq!(verify(&p).unwrap().total, 1);

        let mut conflict = record;
        conflict.outcome = "failed".to_string();
        assert!(append_record(&p, &conflict).is_err());
        assert_eq!(verify(&p).unwrap().total, 1);
    }

    #[test]
    fn read_entries_filters_by_agent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let mut r = rec("x", true);
        append_record(&p, &r).unwrap();
        r.event_id = "x-2".into();
        r.actor_id = "agt-2".into();
        append_record(&p, &r).unwrap();
        assert_eq!(read_entries(&p, Some("agt-2")).unwrap().len(), 1);
        assert_eq!(read_entries(&p, None).unwrap().len(), 2);
    }

    #[test]
    fn export_pack_contains_agent_entries_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let mut r = rec("x", true);
        append_record(&p, &r).unwrap();
        r.event_id = "x-2".into();
        r.actor_id = "agt-2".into();
        append_record(&p, &r).unwrap();
        let out = dir.path().join("pack/agt-2.json");
        let pack = export_pack(&p, Some("agt-2"), &out).unwrap();
        assert_eq!(pack.entries.len(), 1);
        assert!(pack.entries_hash_ok && pack.chain_verify.ok);
        assert!(out.exists());
        assert_eq!(pack.chain_head_hash, read_entries(&p, None).unwrap()[1].hash);
    }

    #[test]
    fn concurrent_appends_keep_chain_valid() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let handles: Vec<_> = (0..6)
            .map(|t| {
                let p = p.clone();
                thread::spawn(move || {
                    for i in 0..5 {
                        append_record(&p, &rec(&format!("t{}-{}", t, i), true)).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let r = verify(&p).unwrap();
        assert!(r.ok && r.total == 30, "{:?}", r);
    }

    fn key(b: u8) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&[b; 32])
    }

    #[test]
    fn signed_chain_verifies_and_detects_forgery() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let k = key(7);
        for i in 0..3 {
            append_record_signed(&p, &rec(&format!("e{}", i), true), Some(&k)).unwrap();
        }
        let strict = VerifyOpts { require_signed: true, trusted_pubkey: Some(pubkey_hex(&k)) };
        let r = verify_with(&p, &strict).unwrap();
        assert!(r.ok && r.signed == 3, "{:?}", r);
        // 钉扎了别人的公钥 -> 失败
        let other = VerifyOpts { require_signed: true, trusted_pubkey: Some(pubkey_hex(&key(9))) };
        assert!(!verify_with(&p, &other).unwrap().ok);
        // 攻击者改内容并重算整条链哈希，但没有私钥：签名失效
        let txt = std::fs::read_to_string(&p).unwrap();
        let mut lines: Vec<ChainEntry> = txt.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        lines[1].outcome = "tampered".into();
        let mut prev = lines[0].hash.clone();
        for e in lines.iter_mut().skip(1) {
            e.prev = prev.clone();
            e.hash = e.compute_hash();
            prev = e.hash.clone();
        }
        let forged: String = lines.iter().map(|e| serde_json::to_string(e).unwrap() + "\n").collect();
        std::fs::write(&p, forged).unwrap();
        let r = verify_with(&p, &VerifyOpts::default()).unwrap();
        assert!(!r.ok && r.broken_at == Some(2), "{:?}", r);
    }

    #[test]
    fn stripped_signatures_caught_only_when_required() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        append_record_signed(&p, &rec("a", true), Some(&key(3))).unwrap();
        let mut e: ChainEntry = serde_json::from_str(std::fs::read_to_string(&p).unwrap().trim()).unwrap();
        e.sig = None;
        e.pubkey = None;
        std::fs::write(&p, serde_json::to_string(&e).unwrap() + "\n").unwrap();
        assert!(verify(&p).unwrap().ok);
        let strict = VerifyOpts { require_signed: true, trusted_pubkey: None };
        assert!(!verify_with(&p, &strict).unwrap().ok);
    }

    #[test]
    fn key_is_created_once_with_stable_pubkey() {
        let dir = tempfile::tempdir().unwrap();
        let kp = dir.path().join("k.key");
        assert!(load_signing_key(&kp, false).unwrap().is_none());
        let a = load_signing_key(&kp, true).unwrap().unwrap();
        let b = load_signing_key(&kp, true).unwrap().unwrap();
        assert_eq!(pubkey_hex(&a), pubkey_hex(&b));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&kp).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn chain_noise_filter_skips_routine_reads_but_keeps_failures_and_mutations() {
        let read_ok = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("hook", "hook_pre_guard", "read_file"),
        );
        assert!(!should_record_in_chain(&read_ok));

        let read_blocked = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("hook", "hook_pre_guard", "read_file")
                .with_outcome("blocked"),
        );
        assert!(should_record_in_chain(&read_blocked));

        let perf_ok = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("perf", "perf", "perf_snapshot"),
        );
        assert!(!should_record_in_chain(&perf_ok));
        let legacy_awr_ok = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("perf", "perf_awr", "perf_snapshot"),
        );
        assert!(!should_record_in_chain(&legacy_awr_ok));

        let pg_tx_ok = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("mem", "memory_op", "pg_tx_append"),
        );
        assert!(!should_record_in_chain(&pg_tx_ok));

        let edit_ok = AuditLogger::build_sanitized_record(
            AuditEventInput::in_agent("hook", "hook_pre_guard", "edit_file"),
        );
        assert!(should_record_in_chain(&edit_ok));
    }

    #[test]
    fn append_rotates_and_caps_archives_keeping_valid_chains() {
        struct MaxBytesGuard;
        impl Drop for MaxBytesGuard {
            fn drop(&mut self) {
                super::TEST_MAX_CHAIN_BYTES_OVERRIDE.with(|c| c.set(None));
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit_chain.jsonl");
        super::TEST_MAX_CHAIN_BYTES_OVERRIDE.with(|c| c.set(Some(250)));
        let _guard = MaxBytesGuard;
        for i in 0..16 {
            let mut r = rec(&format!("rot-{}", i), true);
            r.event_id = format!("rot-ev-{}", i);
            append_record_signed(&p, &r, None).unwrap();
        }
        drop(_guard);

        let active_verify = verify(&p).unwrap();
        assert!(active_verify.ok, "active rotated chain must verify: {:?}", active_verify);

        let archives: Vec<PathBuf> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|fp| {
                let name = fp.file_name().unwrap().to_string_lossy();
                name.starts_with("audit_chain.")
                    && name != "audit_chain.jsonl"
                    && name != "audit_chain.anchors.jsonl"
                    && name.ends_with(".jsonl")
            })
            .collect();
        assert!(!archives.is_empty(), "size limit should trigger chain rotation");
        assert!(archives.len() <= MAX_CHAIN_ARCHIVES, "archives capped at 5, got {}", archives.len());
        for arc in &archives {
            let vr = verify(arc).unwrap();
            assert!(vr.ok, "archived chain {} must verify: {:?}", arc.display(), vr);
        }
    }

    #[test]
    fn test_read_last_chain_entry_tail_seek_and_verify() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tail_chain.jsonl");
        assert!(read_last_chain_entry(&p).unwrap().is_none());

        fs::write(&p, "").unwrap();
        assert!(read_last_chain_entry(&p).unwrap().is_none());

        // Write > 20KB of entries containing multi-byte UTF-8 Chinese targets to force start > 0 tail seek
        for i in 0..80 {
            let mut r = rec(&format!("tail-{}", i), true);
            r.event_id = format!("tail-ev-{}", i);
            r.target_id = format!("/tmp/测试中文路径_{}_{}.rs", i, "填充内容".repeat(20));
            append_record_signed_inner(&p, &r, None, false).unwrap();
        }
        let file_len = fs::metadata(&p).unwrap().len();
        assert!(file_len > 16384, "file_len={} should exceed 16KB", file_len);

        // Append trailing blank lines
        {
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            writeln!(f).unwrap();
            writeln!(f, "   ").unwrap();
        }

        let last = read_last_chain_entry(&p).unwrap().expect("last entry");
        assert_eq!(last.seq, 80);
        assert_eq!(last.event_id, "tail-ev-79");

        let vr = verify(&p).unwrap();
        assert!(vr.ok, "fast-appended chain must verify cleanly: {:?}", vr);
        assert_eq!(vr.total, 80);
    }

    #[cfg(unix)]
    #[test]
    fn test_audit_chain_file_permissions_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit_chain.jsonl");
        append_record_fast(&p, &rec("perm-1", true)).unwrap();
        let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "audit_chain.jsonl must be created with 0600 permissions");
    }

    #[test]
    fn test_prune_writes_sha256_anchor_before_delete_and_excludes_manifest() {
        use sha2::{Digest, Sha256};

        let dir = tempfile::tempdir().unwrap();
        let total_archives = MAX_CHAIN_ARCHIVES + 2;
        let mut expected_snapshots: Vec<(String, String, u64, u64, String, u64)> = Vec::new();
        let mut global_seq = 1u64;
        let mut prev_hash = GENESIS.to_string();
        let mut prev_arc_name: Option<String> = None;

        for idx in 0..total_archives {
            let name = format!("audit_chain.{:015}.0.jsonl", 1_700_000_000_000u64 + idx as u64);
            let arc_path = dir.path().join(&name);
            let mut content = String::new();
            let first_seq = global_seq;
            let count = 2u64;
            for j in 0..count {
                let mut e = ChainEntry {
                    seq: global_seq,
                    ts: "2026-12-27T07:00:00Z".to_string(),
                    event_id: format!("ev-{}-{}", idx, j),
                    agent_id: "agt-1".to_string(),
                    session_id: "sess-1".to_string(),
                    principal: String::new(),
                    action: "cat:act".to_string(),
                    target: format!("t-{}", global_seq),
                    outcome: "success".to_string(),
                    evidence_sha256: "deadbeef".to_string(),
                    prev: prev_hash.clone(),
                    hash: String::new(),
                    sig: None,
                    pubkey: None,
                    rotated_from: if j == 0 { prev_arc_name.clone() } else { None },
                };
                e.hash = e.compute_hash();
                prev_hash = e.hash.clone();
                content.push_str(&serde_json::to_string(&e).unwrap());
                content.push('\n');
                global_seq += 1;
            }
            prev_arc_name = Some(name.clone());
            fs::write(&arc_path, &content).unwrap();
            let sha_hex: String = Sha256::digest(content.as_bytes())
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect();
            if idx < 2 {
                expected_snapshots.push((
                    name,
                    sha_hex,
                    first_seq,
                    global_seq - 1,
                    prev_hash.clone(),
                    count,
                ));
            }
        }

        prune_old_chain_archives(dir.path(), "audit_chain", "jsonl", MAX_CHAIN_ARCHIVES);

        let anchors_file = dir.path().join("audit_chain.anchors.jsonl");
        assert!(anchors_file.exists(), "anchors manifest must be created");
        let anchors: Vec<ChainArchiveAnchor> = fs::read_to_string(&anchors_file)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(anchors.len(), 2);

        for (name, sha, first_seq, last_seq, last_hash, count) in expected_snapshots {
            assert!(!dir.path().join(&name).exists(), "pruned archive {} should be deleted", name);
            let matched = anchors
                .iter()
                .find(|a| a.archive_file == name)
                .expect("anchor entry for pruned archive");
            assert_eq!(matched.sha256, sha);
            assert_eq!(matched.first_seq, first_seq);
            assert_eq!(matched.last_seq, last_seq);
            assert_eq!(matched.last_hash, last_hash);
            assert_eq!(matched.entry_count, count);
            assert!(!matched.archived_at.is_empty());
        }

        let active = dir.path().join("audit_chain.jsonl");
        let listed = list_chain_archives(&active);
        assert_eq!(listed.len(), MAX_CHAIN_ARCHIVES);
        assert!(listed.iter().all(|(name, _)| name != "audit_chain.anchors.jsonl"));

        let vr = verify_with_archives(&active, &VerifyOpts::default()).unwrap();
        assert!(vr.ok, "verify_with_archives must ignore .anchors.jsonl: {:?}", vr);
    }

    #[test]
    fn test_prune_keeps_archive_when_anchor_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        // Create a directory at the anchors manifest path so opening it as a file fails deterministically.
        fs::create_dir(dir.path().join("audit_chain.anchors.jsonl")).unwrap();

        let total_archives = MAX_CHAIN_ARCHIVES + 1;
        for idx in 0..total_archives {
            let name = format!("audit_chain.{:015}.0.jsonl", 1_700_000_000_000u64 + idx as u64);
            fs::write(dir.path().join(&name), "").unwrap();
        }

        prune_old_chain_archives(dir.path(), "audit_chain", "jsonl", MAX_CHAIN_ARCHIVES);

        let oldest = format!("audit_chain.{:015}.0.jsonl", 1_700_000_000_000u64);
        assert!(
            dir.path().join(&oldest).exists(),
            "oldest archive must be preserved when anchor write fails"
        );
    }

    #[test]
    fn test_chain_lock_stats_increments_on_append() {
        let before = chain_lock_stats();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("lock_stats.jsonl");
        append_record(&p, &rec("lock-stat-1", true)).unwrap();
        let after = chain_lock_stats();
        assert!(
            after.acquires > before.acquires,
            "expected acquires to increase: before={:?}, after={:?}",
            before,
            after
        );
        assert!(after.total_wait_us >= before.total_wait_us);
        assert!(after.max_wait_us >= before.max_wait_us);
    }
}
