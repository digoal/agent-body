//! 会话级临时资源账本追踪与安全分级回收（0 新 DB 表、0 新 SPI 方法）。
//!
//! - 账本落盘：`<ledger_dir>/<safe_session_id>.jsonl`（默认 `~/.agent-body/session_resources/`）。
//! - 最新状态以追加 JSONL 行按 `id` 归并。
//! - 所有写入文本（command / purpose / note）均经过 `SecretRedactor::redact` 脱敏。
//! - 回收默认 `dry_run = true`；真实删除严格校验 canonicalize 路径位于临时根目录白名单内且不等于根目录本身。

#[path = "ephemeral_ledger_capture.rs"]
mod capture;
#[path = "ephemeral_ledger_ops.rs"]
mod ops;

pub use capture::*;
pub use ops::*;

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scanner::metadata::SecretRedactor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    TempFile,
    TempClone,
    VerifyProcess,
    DockerContainer,
    ReusableEnv,
}

impl ResourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TempFile => "temp_file",
            Self::TempClone => "temp_clone",
            Self::VerifyProcess => "verify_process",
            Self::DockerContainer => "docker_container",
            Self::ReusableEnv => "reusable_env",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "temp_file" | "file" => Ok(Self::TempFile),
            "temp_clone" | "clone" => Ok(Self::TempClone),
            "verify_process" | "process" | "proc" => Ok(Self::VerifyProcess),
            "docker_container" | "docker" | "container" => Ok(Self::DockerContainer),
            "reusable_env" | "env" => Ok(Self::ReusableEnv),
            other => bail!("未知临时资源类型: {}", other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceDisposition {
    Ephemeral,
    ReusableEnv,
}

impl ResourceDisposition {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ephemeral" | "temp" | "clean" => Ok(Self::Ephemeral),
            "reusable_env" | "reusable" | "park" => Ok(Self::ReusableEnv),
            other => bail!("未知资源处置策略: {}", other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceStatus {
    Active,
    Cleaned,
    ParkedWithNote,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EphemeralResourceEntry {
    pub id: String,
    pub session_id: String,
    pub kind: ResourceKind,
    pub disposition: ResourceDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    pub purpose: String,
    pub status: ResourceStatus,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterResourceInput {
    pub session_id: String,
    pub kind: ResourceKind,
    #[serde(default)]
    pub disposition: Option<ResourceDisposition>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub container_id: Option<String>,
    #[serde(default)]
    pub purpose: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceAuditItem {
    pub id: String,
    pub kind: ResourceKind,
    pub disposition: ResourceDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    pub path_exists: Option<bool>,
    pub pid_alive: Option<bool>,
    pub pid_matches_cmd: Option<bool>,
    pub port_listening: Option<bool>,
    pub container_running: Option<bool>,
    pub residue_live: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionResidueAuditReport {
    pub session_id: String,
    pub total_entries: usize,
    pub active_count: usize,
    pub live_residue_count: usize,
    pub items: Vec<ResourceAuditItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReclaimActionItem {
    pub id: String,
    pub kind: ResourceKind,
    pub disposition: ResourceDisposition,
    pub target: String,
    pub action: String,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_path: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionReclaimReport {
    pub session_id: String,
    pub dry_run: bool,
    pub processed_count: usize,
    pub cleaned_count: usize,
    pub parked_count: usize,
    pub skipped_count: usize,
    pub items: Vec<ReclaimActionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaleLedgerSummary {
    pub session_id: String,
    pub ledger_path: String,
    pub age_hours: f64,
    pub active_count: usize,
    pub live_residue_count: usize,
}

/// 严格净化 session_id，阻止任何路径穿越与非法文件名字符。
pub fn sanitize_session_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("session_id 不能为空");
    }
    if trimmed.len() > 128 {
        bail!("session_id 长度超出上限 (128): {}", trimmed.len());
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        bail!("session_id 包含非法路径字符（拒绝路径穿越）: {}", trimmed);
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        bail!("session_id 仅允许 ASCII 字母/数字/'-'/'_'/' .': {}", trimmed);
    }
    Ok(trimmed.to_string())
}

pub fn default_ledger_dir() -> PathBuf {
    let base = crate::config::Config::load_effective_or_default().data_dir;
    base.join("session_resources")
}

pub fn default_note_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let candidate = home.join("new").join("note");
        if candidate.exists() || home.join("new").exists() {
            return candidate;
        }
    }
    crate::config::Config::load_effective_or_default()
        .data_dir
        .join("notes")
}

pub fn default_temp_allowlist_roots() -> Vec<PathBuf> {
    let mut raw = vec![
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        std::env::temp_dir(),
        crate::config::Config::load_effective_or_default().effective_temp_dir(),
    ];
    if let Some(tmpdir) = std::env::var_os("TMPDIR").filter(|s| !s.is_empty()) {
        raw.push(PathBuf::from(tmpdir));
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        raw.push(home.join("new").join("tmp"));
        raw.push(crate::config::effective_data_dir().join("tmp"));
    }
    let mut dedup = HashSet::new();
    let mut out = Vec::new();
    for root in raw {
        if root.as_os_str().is_empty() {
            continue;
        }
        let key = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        if dedup.insert(key.clone()) {
            let differs = key != root;
            out.push(root);
            if differs {
                out.push(key);
            }
        }
    }
    out
}

fn ledger_path(ledger_dir: &Path, session_id: &str) -> Result<PathBuf> {
    let safe = sanitize_session_id(session_id)?;
    Ok(ledger_dir.join(format!("{}.jsonl", safe)))
}

pub(super) fn hex_prefix(bytes: &[u8], chars: usize) -> String {
    let mut s = String::with_capacity(chars + 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
        if s.len() >= chars {
            s.truncate(chars);
            break;
        }
    }
    s
}

fn deterministic_id(session_id: &str, kind: ResourceKind, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(session_id.as_bytes());
    hasher.update(b":");
    hasher.update(kind.as_str().as_bytes());
    hasher.update(b":");
    hasher.update(key.as_bytes());
    format!("res-{}", hex_prefix(&hasher.finalize(), 12))
}

pub(super) fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "env".to_string()
    } else {
        trimmed.to_string()
    }
}

fn redact_opt(val: Option<String>) -> Option<String> {
    val.map(|s| SecretRedactor::redact_single_line(&s))
}

struct LedgerLockGuard {
    path: PathBuf,
}

impl LedgerLockGuard {
    fn acquire(ledger_dir: &Path) -> Result<Self> {
        fs::create_dir_all(ledger_dir)
            .with_context(|| format!("创建会话资源账本目录失败: {:?}", ledger_dir))?;
        let path = ledger_dir.join(".ledger.lock");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = fs::metadata(&path) {
                        if let Ok(modified) = meta.modified() {
                            if modified.elapsed().map(|d| d.as_secs() > 30).unwrap_or(false) {
                                if let Err(err) = fs::remove_file(&path) {
                                    if err.kind() != std::io::ErrorKind::NotFound {
                                        eprintln!(
                                            "[EphemeralLedger][WARN] 清理陈旧账本锁失败 ({}): {}",
                                            path.display(),
                                            err
                                        );
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    if std::time::Instant::now() >= deadline {
                        anyhow::bail!("会话资源账本繁忙（锁超时）: {}", path.display());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for LedgerLockGuard {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_file(&self.path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "[EphemeralLedger][WARN] 释放账本锁失败 ({}): {}",
                    self.path.display(),
                    err
                );
            }
        }
    }
}

pub(super) fn append_entry(ledger_dir: &Path, entry: &EphemeralResourceEntry) -> Result<()> {
    let path = ledger_path(ledger_dir, &entry.session_id)?;
    let _lock = LedgerLockGuard::acquire(ledger_dir)?;
    let mut sanitized = entry.clone();
    sanitized.id = SecretRedactor::redact_single_line(&sanitized.id);
    sanitized.path = redact_opt(sanitized.path);
    sanitized.container_id = redact_opt(sanitized.container_id);
    sanitized.command = redact_opt(sanitized.command);
    sanitized.purpose = SecretRedactor::redact_single_line(&sanitized.purpose);
    let line = serde_json::to_string(&sanitized)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("打开会话资源账本失败: {:?}", path))?;
    writeln!(file, "{}", line)?;
    file.flush()?;
    Ok(())
}

/// 读取并按 `id` 归并指定会话的账本条目（保留最早 `created_at` 与最新状态）。
pub fn load_session_resources(
    ledger_dir: &Path,
    session_id: &str,
) -> Result<Vec<EphemeralResourceEntry>> {
    let path = ledger_path(ledger_dir, session_id)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let _lock = LedgerLockGuard::acquire(ledger_dir).ok();
    let file = fs::File::open(&path).with_context(|| format!("读取账本失败: {:?}", path))?;
    let reader = BufReader::new(file);
    let mut order: Vec<String> = Vec::new();
    let mut by_id: HashMap<String, EphemeralResourceEntry> = HashMap::new();
    for (idx, line_res) in reader.lines().enumerate() {
        let Ok(line) = line_res else {
            eprintln!(
                "[EphemeralLedger][WARN] 读取账本行失败 ({}:{}): 行编码异常",
                path.display(),
                idx + 1
            );
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut entry = match serde_json::from_str::<EphemeralResourceEntry>(trimmed) {
            Ok(e) => e,
            Err(err) => {
                eprintln!(
                    "[EphemeralLedger][WARN] 跳过损坏的账本记录 ({}:{}): {}",
                    path.display(),
                    idx + 1,
                    err
                );
                continue;
            }
        };
        if let Some(prev) = by_id.get(&entry.id) {
            entry.created_at = prev.created_at.clone();
        } else {
            order.push(entry.id.clone());
        }
        by_id.insert(entry.id.clone(), entry);
    }
    let mut out = Vec::with_capacity(order.len());
    for id in order {
        if let Some(item) = by_id.remove(&id) {
            out.push(item);
        }
    }
    Ok(out)
}

/// 显式登记会话临时资源或可复用实证环境。
pub fn register_resource_in_dir(
    ledger_dir: &Path,
    input: RegisterResourceInput,
) -> Result<EphemeralResourceEntry> {
    let safe_sid = sanitize_session_id(&input.session_id)?;
    let disposition = input.disposition.unwrap_or(match input.kind {
        ResourceKind::ReusableEnv => ResourceDisposition::ReusableEnv,
        _ => ResourceDisposition::Ephemeral,
    });
    let key = input
        .path
        .as_deref()
        .or(input.container_id.as_deref())
        .or(input.command.as_deref())
        .unwrap_or(&input.purpose);
    let id = input
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| deterministic_id(&safe_sid, input.kind, key));
    let now = Utc::now().to_rfc3339();
    let entry = EphemeralResourceEntry {
        id,
        session_id: safe_sid,
        kind: input.kind,
        disposition,
        path: input.path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        pid: input.pid,
        port: input.port,
        command: input
            .command
            .map(|s| SecretRedactor::redact_single_line(s.trim()))
            .filter(|s| !s.is_empty()),
        container_id: input
            .container_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        purpose: SecretRedactor::redact_single_line(&if input.purpose.trim().is_empty() {
            format!("{} resource", input.kind.as_str())
        } else {
            input.purpose.trim().to_string()
        }),
        status: ResourceStatus::Active,
        created_at: now.clone(),
        updated_at: now,
    };
    append_entry(ledger_dir, &entry)?;
    Ok(entry)
}

pub fn register_resource(input: RegisterResourceInput) -> Result<EphemeralResourceEntry> {
    register_resource_in_dir(&default_ledger_dir(), input)
}

pub(super) fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            return home.join(rest);
        }
    }
    PathBuf::from(raw)
}

pub(super) fn is_strictly_inside_allowlist(raw_path: &Path, allowlist_roots: &[PathBuf]) -> Result<Option<PathBuf>> {
    if raw_path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Ok(None);
    }
    let ledger_root = default_ledger_dir();
    let ledger_canon = fs::canonicalize(&ledger_root).unwrap_or(ledger_root);
    let candidate_canon = match fs::canonicalize(raw_path) {
        Ok(c) => c,
        Err(_) => {
            // 文件尚不存在时逐级向上查找最近已存在祖先目录并规范化，避免多级新建路径或 symlink 绕过
            let mut missing = Vec::new();
            let mut cur = raw_path;
            let mut resolved = None;
            while !cur.as_os_str().is_empty() {
                if let Ok(canon) = fs::canonicalize(cur) {
                    let mut full = canon;
                    for seg in missing.into_iter().rev() {
                        full.push(seg);
                    }
                    resolved = Some(full);
                    break;
                }
                if let Some(name) = cur.file_name() {
                    missing.push(name.to_os_string());
                }
                match cur.parent() {
                    Some(parent) if parent != cur => cur = parent,
                    _ => break,
                }
            }
            match resolved {
                Some(full) => full,
                None => return Ok(None),
            }
        }
    };
    if candidate_canon.starts_with(&ledger_canon) {
        return Ok(None);
    }
    for root in allowlist_roots {
        if let Ok(root_canon) = fs::canonicalize(root) {
            if candidate_canon.starts_with(&root_canon) && candidate_canon != root_canon {
                return Ok(Some(candidate_canon));
            }
        }
    }
    Ok(None)
}

pub(super) fn looks_like_temp_path(raw: &str, allowlist_roots: &[PathBuf]) -> bool {
    let expanded = expand_tilde(raw);
    if is_strictly_inside_allowlist(&expanded, allowlist_roots)
        .ok()
        .flatten()
        .is_some()
    {
        return true;
    }
    let low = raw.to_ascii_lowercase();
    low.starts_with("/tmp/")
        || low.starts_with("/private/tmp/")
        || low.contains("/new/tmp/")
        || low.contains("/.agent-body/tmp/")
        || low.contains("/scratch/")
        || low.starts_with("$tmpdir/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_aud034_append_redacts_all_sensitive_fields_and_skips_corrupt_lines() {
        let dir = std::env::temp_dir().join(format!(
            "ab_ephemeral_ledger_test_{}_{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&dir);
        let secret = "sk-proj-1234567890abcdef1234567890abcdef";
        let entry = EphemeralResourceEntry {
            id: format!("id-{}", secret),
            session_id: "sess-redaction".to_string(),
            kind: ResourceKind::VerifyProcess,
            disposition: ResourceDisposition::Ephemeral,
            path: Some(format!("/tmp/app?token={}", secret)),
            pid: Some(42),
            port: Some(8080),
            command: Some(format!("curl -H 'Authorization: Bearer {}'", secret)),
            container_id: Some(format!("cid-{}", secret)),
            purpose: format!("debug with api_key={}", secret),
            status: ResourceStatus::Active,
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
        };
        append_entry(&dir, &entry).expect("append");

        let path = ledger_path(&dir, "sess-redaction").expect("ledger_path");
        let raw = fs::read_to_string(&path).expect("read raw");
        assert!(!raw.contains(secret), "secret leaked into ledger: {raw}");

        {
            let mut f = OpenOptions::new().append(true).open(&path).expect("open append");
            writeln!(f, "{{not valid json").expect("write corrupt");
        }
        let loaded = load_session_resources(&dir, "sess-redaction").expect("load");
        assert_eq!(loaded.len(), 1);
        assert!(!loaded[0].id.contains(secret));
        assert!(!loaded[0].path.as_deref().unwrap_or("").contains(secret));
        assert!(!loaded[0].container_id.as_deref().unwrap_or("").contains(secret));
        assert!(!loaded[0].command.as_deref().unwrap_or("").contains(secret));
        assert!(!loaded[0].purpose.contains(secret));

        let _ = fs::remove_dir_all(&dir);
    }
}

