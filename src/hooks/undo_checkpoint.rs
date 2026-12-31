//! 工作区微快照与一键撤回 (`undo_checkpoint` · Wave 2 Req 4)
//!
//! 零新 SQLite 表 / 零新 SPI / 零新顶层 MCP 工具：
//! 在 `PreToolUse` 放行 `write_file` / `edit_file` 之前，自动为既有常规非敏感小文件
//! (`<= 2 MiB`) 拍摄内容寻址微快照，保存在 `cfg.effective_temp_dir()/undo_checkpoints/`
//! （Unix 下目录 `0700`、文件 `0600`），滚动保留最近 `MAX_ENTRIES` 条并回收孤儿 blob。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use agent_body_sdk::sha256_hex;
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::body::AutonomyEnvelope;
use crate::config::Config;
use crate::hooks::bridge_helpers::{canonicalize_with_existing_ancestor, is_pre_tool_noise_path};
use crate::hooks::shell_guard::normalize_shell_path;
use crate::hooks::telemetry_sink::record_feature_event_best_effort;

pub const MAX_SNAPSHOT_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 200;
const DEDUP_WINDOW_SECS: i64 = 5;
const INDEX_LOCK_TIMEOUT_SECS: u64 = 2;
const INDEX_LOCK_STALE_SECS: u64 = 30;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoSnapshotEntry {
    pub snapshot_id: String,
    pub created_at_epoch: i64,
    pub created_at_ms: i64,
    pub session_id: String,
    pub tool_name: String,
    pub file_path: String,
    pub blob_sha256: String,
    pub size_bytes: u64,
    #[serde(default = "default_true")]
    pub existed_before: bool,
    #[serde(default)]
    pub group_id: Option<String>,
}

struct UndoIndexLockGuard {
    path: PathBuf,
}

impl UndoIndexLockGuard {
    fn acquire(cfg: &Config) -> Result<Self> {
        let root = root_dir(cfg);
        fs::create_dir_all(&root)
            .with_context(|| format!("创建 undo 根目录失败: {}", root.display()))?;
        set_owner_only_perms(&root, true);
        let lock_path = root.join(".index.lock");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(INDEX_LOCK_TIMEOUT_SECS);
        loop {
            match fs::OpenOptions::new().write(true).create_new(true).open(&lock_path) {
                Ok(_) => return Ok(Self { path: lock_path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = fs::metadata(&lock_path) {
                        if let Ok(modified) = meta.modified() {
                            if modified.elapsed().map(|d| d.as_secs() > INDEX_LOCK_STALE_SECS).unwrap_or(false) {
                                if let Err(rm_err) = fs::remove_file(&lock_path) {
                                    if rm_err.kind() != std::io::ErrorKind::NotFound {
                                        eprintln!("[UndoCheckpoint][WARN] 清理陈旧索引锁失败 ({}): {}", lock_path.display(), rm_err);
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    if std::time::Instant::now() >= deadline {
                        bail!("undo 索引繁忙（锁超时）: {}", lock_path.display());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(e) => return Err(e).with_context(|| format!("获取 undo 索引锁失败: {}", lock_path.display())),
            }
        }
    }
}

impl Drop for UndoIndexLockGuard {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[UndoCheckpoint][WARN] 释放索引锁失败 ({}): {}", self.path.display(), e);
            }
        }
    }
}

#[cfg(unix)]
fn set_owner_only_perms(path: &Path, is_dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if is_dir { 0o700 } else { 0o600 };
    if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        eprintln!(
            "[UndoCheckpoint][WARN] 设置权限失败 ({}): {}",
            path.display(),
            e
        );
    }
}

#[cfg(not(unix))]
fn set_owner_only_perms(_path: &Path, _is_dir: bool) {}

fn root_dir(cfg: &Config) -> PathBuf {
    cfg.effective_temp_dir().join("undo_checkpoints")
}

fn blobs_dir(cfg: &Config) -> PathBuf {
    root_dir(cfg).join("blobs")
}

fn index_path(cfg: &Config) -> PathBuf {
    root_dir(cfg).join("index.json")
}

fn ensure_layout(cfg: &Config) -> Result<(PathBuf, PathBuf)> {
    let root = root_dir(cfg);
    let blobs = blobs_dir(cfg);
    fs::create_dir_all(&root)
        .with_context(|| format!("创建 undo 根目录失败: {}", root.display()))?;
    set_owner_only_perms(&root, true);
    fs::create_dir_all(&blobs)
        .with_context(|| format!("创建 undo blob 目录失败: {}", blobs.display()))?;
    set_owner_only_perms(&blobs, true);
    Ok((root, blobs))
}

fn atomic_write_private(target: &Path, data: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| anyhow::anyhow!("目标路径缺少父目录: {}", target.display()))?;
    let nonce = Utc::now().timestamp_nanos_opt().unwrap_or_else(|| Utc::now().timestamp_millis());
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(".{file_name}.tmp.{}.{nonce}", std::process::id()));
    fs::write(&tmp, data)
        .with_context(|| format!("写入临时文件失败: {}", tmp.display()))?;
    set_owner_only_perms(&tmp, false);
    if let Err(rename_err) = fs::rename(&tmp, target) {
        if let Err(rm_err) = fs::remove_file(&tmp) {
            eprintln!(
                "[UndoCheckpoint][WARN] 清理临时文件失败 ({}): {}",
                tmp.display(),
                rm_err
            );
        }
        return Err(rename_err).with_context(|| {
            format!(
                "原子替换失败 ({} -> {})",
                tmp.display(),
                target.display()
            )
        });
    }
    Ok(())
}

fn restore_file_atomic(target: &Path, data: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| anyhow::anyhow!("目标文件缺少父目录: {}", target.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("确保父目录存在失败: {}", parent.display()))?;
    let nonce = Utc::now().timestamp_nanos_opt().unwrap_or_else(|| Utc::now().timestamp_millis());
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("restore");
    let tmp = parent.join(format!(".{file_name}.undo_tmp.{}.{nonce}", std::process::id()));
    let existing_perms = fs::metadata(target).ok().map(|m| m.permissions());
    fs::write(&tmp, data)
        .with_context(|| format!("写入恢复临时文件失败: {}", tmp.display()))?;
    if let Some(perms) = existing_perms {
        if let Err(e) = fs::set_permissions(&tmp, perms) {
            eprintln!(
                "[UndoCheckpoint][WARN] 还原文件权限失败 ({}): {}",
                tmp.display(),
                e
            );
        }
    }
    if let Err(rename_err) = fs::rename(&tmp, target) {
        if let Err(rm_err) = fs::remove_file(&tmp) {
            eprintln!(
                "[UndoCheckpoint][WARN] 清理恢复临时文件失败 ({}): {}",
                tmp.display(),
                rm_err
            );
        }
        fs::write(target, data)
            .with_context(|| format!("回退直接写入失败 ({}；rename 原因: {})", target.display(), rename_err))?;
    }
    Ok(())
}

fn load_index(cfg: &Config) -> Vec<UndoSnapshotEntry> {
    let path = index_path(cfg);
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Vec<UndoSnapshotEntry>>(&raw) {
            Ok(entries) => entries,
            Err(e) => {
                eprintln!(
                    "[UndoCheckpoint][WARN] 解析索引失败 ({}): {}",
                    path.display(),
                    e
                );
                Vec::new()
            }
        },
        Err(_) => Vec::new(),
    }
}

fn save_index_and_gc(cfg: &Config, entries: &mut Vec<UndoSnapshotEntry>) -> Result<()> {
    if entries.len() > MAX_ENTRIES {
        let drop_n = entries.len() - MAX_ENTRIES;
        entries.drain(0..drop_n);
    }
    let payload = serde_json::to_vec(entries).context("序列化 undo 索引失败")?;
    atomic_write_private(&index_path(cfg), &payload)?;

    let live_blobs: HashSet<&str> = entries
        .iter()
        .filter(|e| e.existed_before && !e.blob_sha256.is_empty())
        .map(|e| e.blob_sha256.as_str())
        .collect();
    let blobs = blobs_dir(cfg);
    if let Ok(read_dir) = fs::read_dir(&blobs) {
        for item in read_dir.flatten() {
            let p = item.path();
            if p.extension().and_then(|s| s.to_str()) != Some("blob") {
                continue;
            }
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if !live_blobs.contains(stem) {
                    if let Err(e) = fs::remove_file(&p) {
                        eprintln!(
                            "[UndoCheckpoint][WARN] 清理孤儿 blob 失败 ({}): {}",
                            p.display(),
                            e
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn resolve_candidate_path(path: &str, cwd: Option<&str>) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized = normalize_shell_path(trimmed, cwd);
    if normalized.is_empty() {
        trimmed.to_string()
    } else {
        normalized
    }
}

fn file_sha256_and_size(path: &Path) -> Option<(String, u64)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    if meta.len() > MAX_SNAPSHOT_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some((sha256_hex(&bytes), meta.len()))
}

fn capture_internal(
    cfg: &Config,
    session_id: &str,
    path: &str,
    cwd: Option<&str>,
    tool_name: &str,
    allow_dedup: bool,
    group_id: Option<&str>,
) -> Option<UndoSnapshotEntry> {
    let resolved_lex = resolve_candidate_path(path, cwd);
    if resolved_lex.is_empty() {
        return None;
    }
    if AutonomyEnvelope::is_forbidden_target(&resolved_lex).is_some()
        || is_pre_tool_noise_path(&resolved_lex)
    {
        return None;
    }
    let lex_path = Path::new(&resolved_lex);
    let (existed_before, resolved_canon, bytes_opt) = match fs::symlink_metadata(lex_path) {
        Ok(meta) => {
            // 跳过符号链接、非常规文件与超大文件
            if !meta.file_type().is_file() {
                return None;
            }
            if meta.len() > MAX_SNAPSHOT_BYTES {
                eprintln!(
                    "[agent-body][undo] 跳过超大文件快照 (>{}B): {} ({} bytes)",
                    MAX_SNAPSHOT_BYTES,
                    lex_path.display(),
                    meta.len()
                );
                return None;
            }
            let canon = canonicalize_with_existing_ancestor(&resolved_lex);
            if AutonomyEnvelope::is_forbidden_target(&canon).is_some()
                || is_pre_tool_noise_path(&canon)
            {
                return None;
            }
            let bytes = match fs::read(lex_path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!(
                        "[UndoCheckpoint][WARN] 读取待快照文件失败 ({}): {}",
                        lex_path.display(),
                        e
                    );
                    return None;
                }
            };
            (true, canon, Some(bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // 备份动作不应登记不存在的新文件
            if tool_name.trim() == "undo_rollback_backup" {
                return None;
            }
            let canon = canonicalize_with_existing_ancestor(&resolved_lex);
            if AutonomyEnvelope::is_forbidden_target(&canon).is_some()
                || is_pre_tool_noise_path(&canon)
            {
                return None;
            }
            (false, canon, None)
        }
        Err(_) => return None,
    };

    let (digest, size_bytes) = match &bytes_opt {
        Some(bytes) => (sha256_hex(bytes), bytes.len() as u64),
        None => (String::new(), 0u64),
    };
    let now = Utc::now();
    let now_epoch = now.timestamp();
    let now_ms = now.timestamp_millis();

    let (_, blobs) = match ensure_layout(cfg) {
        Ok(paths) => paths,
        Err(e) => {
            eprintln!("[UndoCheckpoint][WARN] {e}");
            return None;
        }
    };

    let _lock = match UndoIndexLockGuard::acquire(cfg) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("[UndoCheckpoint][WARN] {e}");
            return None;
        }
    };

    let mut entries = load_index(cfg);
    if allow_dedup {
        if let Some(prev) = entries.iter().rev().find(|e| e.file_path == resolved_canon) {
            if prev.existed_before == existed_before
                && prev.blob_sha256 == digest
                && prev.group_id.as_deref() == group_id
                && (now_epoch - prev.created_at_epoch).abs() <= DEDUP_WINDOW_SECS
            {
                return Some(prev.clone());
            }
        }
    }

    if let Some(bytes) = &bytes_opt {
        let blob_path = blobs.join(format!("{digest}.blob"));
        if !blob_path.exists() {
            if let Err(e) = atomic_write_private(&blob_path, bytes) {
                eprintln!("[UndoCheckpoint][WARN] 写入 blob 失败: {e}");
                return None;
            }
        }
    }

    let sha8: String = if digest.is_empty() {
        "newfile0".to_string()
    } else {
        digest.chars().take(8).collect()
    };
    let mut snapshot_id = format!("undo-{now_ms}-{sha8}");
    if entries.iter().any(|e| e.snapshot_id == snapshot_id) {
        snapshot_id = format!("undo-{now_ms}-{}-{sha8}", entries.len() + 1);
    }

    let entry = UndoSnapshotEntry {
        snapshot_id: snapshot_id.clone(),
        created_at_epoch: now_epoch,
        created_at_ms: now_ms,
        session_id: session_id.trim().to_string(),
        tool_name: tool_name.trim().to_string(),
        file_path: resolved_canon,
        blob_sha256: digest,
        size_bytes,
        existed_before,
        group_id: group_id.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
    };
    entries.push(entry.clone());
    if let Err(e) = save_index_and_gc(cfg, &mut entries) {
        eprintln!("[UndoCheckpoint][WARN] 更新索引失败: {e}");
        return None;
    }
    record_feature_event_best_effort(
        "undo_checkpoint",
        "hooks",
        tool_name,
        "capture",
        if existed_before { "captured" } else { "captured_new_file" },
        &format!("id={snapshot_id};existed_before={existed_before};size={size_bytes}"),
    );
    Some(entry)
}

/// 在 `PreToolUse` 放行 `write_file`/`edit_file` 前自动拍摄轻量微快照。
/// 既有文件保存内容寻址 blob，新建文件登记 `existed_before = false` 以便回滚删除；
/// 符号链接、敏感路径、噪音路径与 `> 2 MiB` 文件静默跳过并返回 `None`。
pub fn capture_pre_write_snapshot(
    cfg: &Config,
    session_id: &str,
    path: &str,
    cwd: Option<&str>,
    tool_name: &str,
) -> Option<UndoSnapshotEntry> {
    capture_internal(cfg, session_id, path, cwd, tool_name, true, None)
}

/// 带 `group_id` 的微快照捕获接口（供多文件成组回滚使用）。
pub fn capture_pre_write_snapshot_with_group(
    cfg: &Config,
    session_id: &str,
    path: &str,
    cwd: Option<&str>,
    tool_name: &str,
    group_id: Option<&str>,
) -> Option<UndoSnapshotEntry> {
    capture_internal(cfg, session_id, path, cwd, tool_name, true, group_id)
}

/// 从 Hook payload 提取显式 `group_id`/`turn_id`/`batch_id`，或按 60s 时间桶派生会话级 `group_id` 后捕获微快照。
pub fn capture_pre_write_snapshot_for_payload(
    cfg: &Config,
    session_id: &str,
    path: &str,
    cwd: Option<&str>,
    tool_name: &str,
    payload: &Value,
) -> Option<UndoSnapshotEntry> {
    let explicit_group = payload
        .get("group_id")
        .or_else(|| payload.get("turn_id"))
        .or_else(|| payload.get("batch_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let derived_group = explicit_group.unwrap_or_else(|| {
        let bucket = Utc::now().timestamp() / 60;
        let sid_part = if session_id.trim().is_empty() {
            "default"
        } else {
            session_id.trim()
        };
        format!("turn-{sid_part}-{bucket}")
    });
    capture_pre_write_snapshot_with_group(cfg, session_id, path, cwd, tool_name, Some(&derived_group))
}

/// 查询当前微快照清单（按时间倒序），并实时计算与当前磁盘文件的差异标记。
pub fn list_snapshots(
    cfg: &Config,
    session_id: Option<&str>,
    path_filter: Option<&str>,
    limit: usize,
) -> Result<Value> {
    let eff_limit = limit.clamp(1, MAX_ENTRIES);
    let sid_filter = session_id.map(str::trim).filter(|s| !s.is_empty());
    let path_norm = path_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|p| {
            let lex = resolve_candidate_path(p, None);
            canonicalize_with_existing_ancestor(&lex)
        });

    let all = load_index(cfg);
    let mut items = Vec::new();
    for entry in all.iter().rev() {
        if let Some(sid) = sid_filter {
            if entry.session_id != sid {
                continue;
            }
        }
        if let Some(ref pf) = path_norm {
            if entry.file_path != *pf && !entry.file_path.contains(pf.as_str()) {
                continue;
            }
        }
        let disk_info = file_sha256_and_size(Path::new(&entry.file_path));
        let current_exists = Path::new(&entry.file_path).exists();
        let current_differs = if !entry.existed_before {
            current_exists
        } else {
            match &disk_info {
                Some((cur_sha, _)) => cur_sha != &entry.blob_sha256,
                None => current_exists,
            }
        };
        items.push(json!({
            "snapshot_id": entry.snapshot_id,
            "created_at_epoch": entry.created_at_epoch,
            "session_id": entry.session_id,
            "tool_name": entry.tool_name,
            "file_path": entry.file_path,
            "blob_sha256": entry.blob_sha256,
            "size_bytes": entry.size_bytes,
            "existed_before": entry.existed_before,
            "group_id": entry.group_id,
            "current_exists": current_exists,
            "current_differs": current_differs,
        }));
        if items.len() >= eff_limit {
            break;
        }
    }

    Ok(json!({
        "total_stored": all.len(),
        "returned": items.len(),
        "max_entries": MAX_ENTRIES,
        "max_snapshot_bytes": MAX_SNAPSHOT_BYTES,
        "snapshots": items,
    }))
}

/// 预览或执行指定 `snapshot_id` 的文件回滚。
/// `dry_run=false` 时会先对当前磁盘文件拍摄 `undo_rollback_backup` 备份，确保回滚自身可逆。
pub fn rollback_snapshot(cfg: &Config, snapshot_id: &str, dry_run: bool) -> Result<Value> {
    let target_id = snapshot_id.trim();
    if target_id.is_empty() {
        bail!("undo_rollback 必须提供有效的 snapshot_id");
    }
    let entries = load_index(cfg);
    let entry = entries
        .iter()
        .find(|e| e.snapshot_id == target_id)
        .ok_or_else(|| anyhow::anyhow!("未找到 undo 快照: {target_id}"))?;

    if let Some(reason) = AutonomyEnvelope::is_forbidden_target(&entry.file_path) {
        bail!("禁止回滚 L3 敏感/禁区路径 `{}`: {}", entry.file_path, reason);
    }

    let target_path = Path::new(&entry.file_path);
    let current_meta = fs::symlink_metadata(target_path).ok();
    let current_exists = current_meta.is_some();
    let current_bytes = current_meta.as_ref().map(|m| m.len());

    // 新建文件回滚：原文件不存在时按安全规则仅删除常规文件（拒绝符号链接/目录/敏感路径）
    if !entry.existed_before {
        if let Some(meta) = &current_meta {
            if !meta.file_type().is_file() {
                bail!(
                    "拒绝删除非常规文件或符号链接以回滚新建快照 `{}`",
                    entry.file_path
                );
            }
        }
        if dry_run {
            record_feature_event_best_effort(
                "undo_checkpoint",
                "hooks",
                "undo_rollback",
                "rollback_new_file",
                "dry_run",
                &format!("id={};would_change={current_exists}", entry.snapshot_id),
            );
            return Ok(json!({
                "dry_run": true,
                "restored": false,
                "action": "delete_new_file",
                "existed_before": false,
                "snapshot_id": entry.snapshot_id,
                "file_path": entry.file_path,
                "current_exists": current_exists,
                "current_bytes": current_bytes,
                "would_change": current_exists,
            }));
        }
        let backup_snapshot_id = if current_exists {
            capture_internal(
                cfg,
                &entry.session_id,
                &entry.file_path,
                None,
                "undo_rollback_backup",
                false,
                None,
            )
            .map(|b| b.snapshot_id)
        } else {
            None
        };
        let mut deleted = false;
        if current_exists {
            fs::remove_file(target_path)
                .with_context(|| format!("删除新建文件以回滚失败: {}", target_path.display()))?;
            deleted = true;
        }
        record_feature_event_best_effort(
            "undo_checkpoint",
            "hooks",
            "undo_rollback",
            "rollback_new_file",
            if deleted { "deleted_new_file" } else { "noop_missing" },
            &format!("id={};deleted={deleted}", entry.snapshot_id),
        );
        return Ok(json!({
            "dry_run": false,
            "restored": true,
            "action": "delete_new_file",
            "existed_before": false,
            "deleted": deleted,
            "snapshot_id": entry.snapshot_id,
            "file_path": entry.file_path,
            "backup_snapshot_id": backup_snapshot_id,
        }));
    }

    let blob_path = blobs_dir(cfg).join(format!("{}.blob", entry.blob_sha256));
    let blob_bytes = fs::read(&blob_path)
        .with_context(|| format!("读取快照 blob 失败: {}", blob_path.display()))?;
    let actual_sha = sha256_hex(&blob_bytes);
    if actual_sha != entry.blob_sha256 {
        record_feature_event_best_effort(
            "undo_checkpoint",
            "hooks",
            "undo_rollback",
            "rollback_restore",
            "integrity_error",
            &format!("id={}", entry.snapshot_id),
        );
        bail!(
            "快照完整性校验失败 (snapshot_id={target_id}): expected={}, actual={}",
            entry.blob_sha256,
            actual_sha
        );
    }

    let would_change = match file_sha256_and_size(target_path) {
        Some((cur_sha, _)) => cur_sha != entry.blob_sha256,
        None => true,
    };

    if dry_run {
        record_feature_event_best_effort(
            "undo_checkpoint",
            "hooks",
            "undo_rollback",
            "rollback_restore",
            "dry_run",
            &format!("id={};would_change={would_change}", entry.snapshot_id),
        );
        return Ok(json!({
            "dry_run": true,
            "restored": false,
            "existed_before": true,
            "snapshot_id": entry.snapshot_id,
            "file_path": entry.file_path,
            "snapshot_bytes": blob_bytes.len(),
            "current_exists": current_exists,
            "current_bytes": current_bytes,
            "would_change": would_change,
            "blob_sha256": entry.blob_sha256,
        }));
    }

    let backup_snapshot_id = if current_exists && would_change {
        capture_internal(
            cfg,
            &entry.session_id,
            &entry.file_path,
            None,
            "undo_rollback_backup",
            false,
            None,
        )
        .map(|b| b.snapshot_id)
    } else {
        None
    };

    restore_file_atomic(target_path, &blob_bytes)?;
    record_feature_event_best_effort(
        "undo_checkpoint",
        "hooks",
        "undo_rollback",
        "rollback_restore",
        "restored",
        &format!("id={};bytes={}", entry.snapshot_id, blob_bytes.len()),
    );

    Ok(json!({
        "dry_run": false,
        "restored": true,
        "existed_before": true,
        "snapshot_id": entry.snapshot_id,
        "file_path": entry.file_path,
        "restored_bytes": blob_bytes.len(),
        "blob_sha256": entry.blob_sha256,
        "backup_snapshot_id": backup_snapshot_id,
    }))
}

/// 成组回滚同一 `group_id` 下的全部微快照（逆序回滚），支持 `dry_run` 预览。
pub fn rollback_group(cfg: &Config, group_id: &str, dry_run: bool) -> Result<Value> {
    let target_group = group_id.trim();
    if target_group.is_empty() {
        bail!("rollback_group 必须提供有效的 group_id");
    }
    let entries = load_index(cfg);
    let ids: Vec<String> = entries
        .iter()
        .rev()
        .filter(|e| e.group_id.as_deref() == Some(target_group))
        .map(|e| e.snapshot_id.clone())
        .collect();
    if ids.is_empty() {
        bail!("未找到 group_id 对应的 undo 快照: {target_group}");
    }
    let mut results = Vec::with_capacity(ids.len());
    for id in &ids {
        results.push(rollback_snapshot(cfg, id, dry_run)?);
    }
    record_feature_event_best_effort(
        "undo_checkpoint",
        "hooks",
        "undo_rollback_group",
        "rollback_group",
        if dry_run { "dry_run" } else { "restored" },
        &format!("group={target_group};count={}", ids.len()),
    );
    Ok(json!({
        "dry_run": dry_run,
        "group_id": target_group,
        "snapshot_count": ids.len(),
        "results": results,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn test_cfg(tmp: &TempDir) -> Config {
        let mut cfg = Config::default();
        cfg.workspace.temp_dir = tmp.path().join("tmp");
        cfg
    }

    #[test]
    fn skips_sensitive_and_oversized_files_and_tracks_new_file() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);

        // 不存在文件（新建）登记 existed_before = false
        let missing = tmp.path().join("new_file.rs");
        let new_snap = capture_pre_write_snapshot(
            &cfg,
            "sess-1",
            &missing.to_string_lossy(),
            None,
            "write_file",
        )
        .expect("capture new file intent");
        assert!(!new_snap.existed_before);
        assert!(new_snap.blob_sha256.is_empty());

        // 模拟写入新建文件后回滚删除
        fs::write(&missing, "pub fn created() {}\n").expect("create file");
        let preview = rollback_snapshot(&cfg, &new_snap.snapshot_id, true).expect("preview");
        assert_eq!(preview["action"], "delete_new_file");
        assert_eq!(preview["would_change"], true);
        assert!(missing.exists());

        let applied = rollback_snapshot(&cfg, &new_snap.snapshot_id, false).expect("delete");
        assert_eq!(applied["deleted"], true);
        assert!(!missing.exists());

        // 敏感路径跳过
        let env_file = tmp.path().join(".env");
        fs::write(&env_file, "SECRET=123\n").expect("write env");
        assert!(capture_pre_write_snapshot(
            &cfg,
            "sess-1",
            &env_file.to_string_lossy(),
            None,
            "edit_file"
        )
        .is_none());

        // 超大文件 (> 2 MiB) 跳过
        let big = tmp.path().join("big.bin");
        fs::write(&big, vec![b'a'; (MAX_SNAPSHOT_BYTES + 1) as usize]).expect("write big");
        assert!(capture_pre_write_snapshot(
            &cfg,
            "sess-1",
            &big.to_string_lossy(),
            None,
            "edit_file"
        )
        .is_none());
    }

    #[test]
    fn rollback_group_and_legacy_index_compat() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);

        let f_existing = tmp.path().join("a.rs");
        let f_new = tmp.path().join("b.rs");
        fs::write(&f_existing, "v1\n").expect("write a");

        capture_pre_write_snapshot_with_group(
            &cfg,
            "sess-g",
            &f_existing.to_string_lossy(),
            None,
            "edit_file",
            Some("grp-1"),
        )
        .expect("snap a");
        capture_pre_write_snapshot_with_group(
            &cfg,
            "sess-g",
            &f_new.to_string_lossy(),
            None,
            "write_file",
            Some("grp-1"),
        )
        .expect("snap b");

        fs::write(&f_existing, "v2\n").expect("modify a");
        fs::write(&f_new, "created\n").expect("create b");

        let dry = rollback_group(&cfg, "grp-1", true).expect("dry group");
        assert_eq!(dry["snapshot_count"], 2);
        assert_eq!(fs::read_to_string(&f_existing).expect("read a"), "v2\n");
        assert!(f_new.exists());

        let done = rollback_group(&cfg, "grp-1", false).expect("apply group");
        assert_eq!(done["snapshot_count"], 2);
        assert_eq!(fs::read_to_string(&f_existing).expect("read a"), "v1\n");
        assert!(!f_new.exists());

        // 兼容旧索引 JSON（无 existed_before / group_id 字段）
        let legacy_json = r#"[{"snapshot_id":"legacy-1","created_at_epoch":1,"created_at_ms":1000,"session_id":"s","tool_name":"edit_file","file_path":"/tmp/x.rs","blob_sha256":"abc","size_bytes":3}]"#;
        let parsed: Vec<UndoSnapshotEntry> =
            serde_json::from_str(legacy_json).expect("legacy deserialize");
        assert!(parsed[0].existed_before);
        assert!(parsed[0].group_id.is_none());
    }

    #[test]
    fn capture_dedup_list_and_reversible_rollback() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let file = tmp.path().join("demo.rs");
        fs::write(&file, "fn main() { println!(\"v1\"); }\n").expect("write v1");

        let s1 = capture_pre_write_snapshot(
            &cfg,
            "sess-a",
            &file.to_string_lossy(),
            None,
            "edit_file",
        )
        .expect("capture v1");
        // 同内容 5s 内去重复用同一快照
        let s1_dup = capture_pre_write_snapshot(
            &cfg,
            "sess-a",
            &file.to_string_lossy(),
            None,
            "edit_file",
        )
        .expect("dedup v1");
        assert_eq!(s1.snapshot_id, s1_dup.snapshot_id);

        // 修改为 v2
        fs::write(&file, "fn main() { println!(\"v2\"); }\n").expect("write v2");

        let list = list_snapshots(&cfg, Some("sess-a"), Some(&file.to_string_lossy()), 10)
            .expect("list snapshots");
        assert_eq!(list["returned"], 1);
        assert_eq!(list["snapshots"][0]["current_differs"], true);

        // dry-run 预览不修改文件
        let preview = rollback_snapshot(&cfg, &s1.snapshot_id, true).expect("dry-run rollback");
        assert_eq!(preview["dry_run"], true);
        assert_eq!(preview["would_change"], true);
        assert!(fs::read_to_string(&file).expect("read").contains("v2"));

        // 真实回滚到 v1，并自动生成 v2 备份快照
        let restored = rollback_snapshot(&cfg, &s1.snapshot_id, false).expect("apply rollback");
        assert_eq!(restored["restored"], true);
        assert!(fs::read_to_string(&file).expect("read").contains("v1"));
        let backup_id = restored["backup_snapshot_id"]
            .as_str()
            .expect("backup_snapshot_id")
            .to_string();

        // 再回滚备份快照可回到 v2
        let re_restored = rollback_snapshot(&cfg, &backup_id, false).expect("restore backup");
        assert_eq!(re_restored["restored"], true);
        assert!(fs::read_to_string(&file).expect("read").contains("v2"));
    }

    #[test]
    fn ring_buffer_evicts_oldest_and_gcs_orphan_blobs() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let file = tmp.path().join("loop.txt");
        let mut first_sha = String::new();
        for i in 0..(MAX_ENTRIES + 5) {
            fs::write(&file, format!("content-revision-{i}\n")).expect("write");
            let entry = capture_pre_write_snapshot(
                &cfg,
                "sess-gc",
                &file.to_string_lossy(),
                None,
                "edit_file",
            )
            .expect("capture");
            if i == 0 {
                first_sha = entry.blob_sha256;
            }
        }
        let entries = load_index(&cfg);
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert!(!blobs_dir(&cfg).join(format!("{first_sha}.blob")).exists());
    }

    #[test]
    fn payload_helper_groups_sequential_writes_for_atomic_rollback() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let f1 = tmp.path().join("a.txt");
        let f2 = tmp.path().join("b.txt");
        fs::write(&f1, "a-v1\n").expect("write a");
        fs::write(&f2, "b-v1\n").expect("write b");

        let payload = serde_json::json!({});
        let s1 = capture_pre_write_snapshot_for_payload(
            &cfg,
            "sess-grp",
            &f1.to_string_lossy(),
            None,
            "edit_file",
            &payload,
        )
        .expect("snap a");
        let s2 = capture_pre_write_snapshot_for_payload(
            &cfg,
            "sess-grp",
            &f2.to_string_lossy(),
            None,
            "edit_file",
            &payload,
        )
        .expect("snap b");
        let g1 = s1.group_id.expect("group id 1");
        let g2 = s2.group_id.expect("group id 2");
        assert_eq!(g1, g2, "sequential writes in same session bucket must share group_id");

        fs::write(&f1, "a-v2\n").expect("overwrite a");
        fs::write(&f2, "b-v2\n").expect("overwrite b");
        let rb = rollback_group(&cfg, &g1, false).expect("rollback group");
        assert_eq!(rb["snapshot_count"], 2);
        assert_eq!(fs::read_to_string(&f1).expect("read a"), "a-v1\n");
        assert_eq!(fs::read_to_string(&f2).expect("read b"), "b-v1\n");
    }
}
