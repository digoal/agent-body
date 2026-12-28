//! TTL 写时复制（CoW）本地状态分支管理器（M4 · 借鉴 Neon / Lakebase 探索性分支）
//!
//! - 复用 `SqliteStorageProvider::export_cold_snapshot`（`VACUUM INTO` 零停机一致性快照）；
//! - 强制执行 L3 受禁路径检查与 `0600` 私密文件权限；
//! - 合并前强制验证分支未过期、SHA-256 完整性一致，并先生成 pre-merge 备份后再原子替换源库。

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::body::envelope::AutonomyEnvelope;
use crate::config::restrict_private_permissions;
use crate::storage::sqlite_provider::SqliteStorageProvider;

/// 状态分支元数据
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchMetadata {
    pub branch_id: String,
    pub label: String,
    pub source_db: PathBuf,
    pub branch_db: PathBuf,
    pub created_at: i64,
    pub expires_at: i64,
    pub sha256: String,
}

/// 状态分支列表项（含过期与文件状态）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchListEntry {
    pub metadata: BranchMetadata,
    pub expired: bool,
    pub branch_db_exists: bool,
    pub branch_db_bytes: u64,
}

/// 状态分支只读预检结果
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInspectStatus {
    pub expired: bool,
    pub branch_db_exists: bool,
    pub sha256_valid: bool,
    pub ready_to_restore: bool,
}

fn check_path_allowed(path: &Path, role: &str) -> Result<()> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        bail!("{}路径不能为空", role);
    }
    if let Some(reason) = AutonomyEnvelope::is_forbidden_target(&raw) {
        bail!("拒绝访问受禁{}路径 {:?}: {}", role, path, reason);
    }
    Ok(())
}

fn sanitize_label(label: &str) -> String {
    let mut out = String::new();
    for c in label.chars().take(24) {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "branch".to_string()
    } else {
        trimmed
    }
}

fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("读取分支文件计算 SHA-256 失败: {:?}", path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("读取分支数据块失败: {:?}", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect())
}

fn write_metadata_atomic(meta_path: &Path, meta: &BranchMetadata) -> Result<()> {
    let parent = match meta_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().context("获取当前工作目录失败")?,
    };
    fs::create_dir_all(&parent).with_context(|| format!("创建分支目录失败: {:?}", parent))?;
    let tmp_path = parent.join(format!(
        ".{}.meta-tmp-{}.json",
        meta.branch_id,
        uuid::Uuid::new_v4().simple()
    ));
    let json = serde_json::to_vec_pretty(meta).context("序列化分支元数据失败")?;
    if let Err(err) = fs::write(&tmp_path, &json) {
        if tmp_path.exists() {
            if let Err(rm_err) = fs::remove_file(&tmp_path) {
                eprintln!("[StateBranch][WARN] 清理临时元数据 {:?} 失败: {}", tmp_path, rm_err);
            }
        }
        return Err(err).with_context(|| format!("写入分支临时元数据失败: {:?}", tmp_path));
    }
    restrict_private_permissions(&tmp_path, false);
    if let Err(err) = fs::rename(&tmp_path, meta_path) {
        if tmp_path.exists() {
            if let Err(rm_err) = fs::remove_file(&tmp_path) {
                eprintln!("[StateBranch][WARN] 清理临时元数据 {:?} 失败: {}", tmp_path, rm_err);
            }
        }
        return Err(err).with_context(|| format!("原子重命名分支元数据失败: {:?}", meta_path));
    }
    restrict_private_permissions(meta_path, false);
    Ok(())
}

fn checkpoint_sqlite_wal_strict(db_path: &Path, role: &str) -> Result<()> {
    let conn = rusqlite::Connection::open(db_path)
        .with_context(|| format!("打开{} {:?} 执行 WAL checkpoint 失败", role, db_path))?;
    let (busy, log_frames, checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .with_context(|| format!("{} {:?} WAL checkpoint 执行失败", role, db_path))?;
    if busy != 0 || log_frames != checkpointed {
        bail!(
            "{} {:?} WAL checkpoint 未完全落盘 (busy={}, log={}, checkpointed={})，拒绝继续以防止数据丢失或摘要不一致",
            role,
            db_path,
            busy,
            log_frames,
            checkpointed
        );
    }
    Ok(())
}

fn acquire_merge_lock(source_db: &Path) -> Result<File> {
    let mut lock_os = source_db.as_os_str().to_os_string();
    lock_os.push(".merge.lock");
    let lock_path = PathBuf::from(lock_os);
    if let Some(parent) = lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建合并锁目录失败: {:?}", parent))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .with_context(|| format!("打开合并锁文件失败: {:?}", lock_path))?;
    restrict_private_permissions(&lock_path, false);
    file.lock()
        .with_context(|| format!("获取合并文件锁失败: {:?}", lock_path))?;
    Ok(file)
}

/// 计算指定数据目录下的默认状态分支存储目录（`<data_dir>/branches`）。
pub fn default_branch_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("branches")
}

/// TTL CoW 本地状态分支管理器
pub struct StateBranchManager;

impl StateBranchManager {
    /// 返回指定数据目录下的默认状态分支目录。
    pub fn default_branch_dir(data_dir: &Path) -> PathBuf {
        default_branch_dir(data_dir)
    }

    /// 基于活跃 SQLite 数据库创建零停机一致的 TTL 本地状态分支
    pub fn create_branch(
        source_db: &Path,
        branch_dir: &Path,
        label: &str,
        ttl_secs: i64,
        now_epoch_secs: i64,
    ) -> Result<BranchMetadata> {
        if ttl_secs <= 0 {
            bail!("状态分支 ttl_secs 必须大于 0，当前为 {}", ttl_secs);
        }
        check_path_allowed(source_db, "源数据库")?;
        check_path_allowed(branch_dir, "分支目录")?;
        if !source_db.exists() {
            bail!("源数据库不存在: {:?}", source_db);
        }

        fs::create_dir_all(branch_dir)
            .with_context(|| format!("创建状态分支目录失败: {:?}", branch_dir))?;
        restrict_private_permissions(branch_dir, true);

        let suffix: String = uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(8)
            .collect();
        let branch_id = format!("br-{}-{}", sanitize_label(label), suffix);
        let branch_db = branch_dir.join(format!("{}.sqlite", branch_id));
        let meta_path = branch_dir.join(format!("{}.meta.json", branch_id));
        check_path_allowed(&branch_db, "分支数据库")?;

        let provider = SqliteStorageProvider::open(source_db)
            .with_context(|| format!("打开源数据库 {:?} 失败", source_db))?;
        let report = provider
            .export_cold_snapshot(&branch_db, Some(source_db))
            .with_context(|| format!("导出分支快照 {:?} 失败", branch_db))?;

        let meta = BranchMetadata {
            branch_id,
            label: label.to_string(),
            source_db: source_db.to_path_buf(),
            branch_db,
            created_at: now_epoch_secs,
            expires_at: now_epoch_secs.saturating_add(ttl_secs),
            sha256: report.sha256,
        };
        write_metadata_atomic(&meta_path, &meta)?;
        Ok(meta)
    }

    /// 刷新分支文件当前 SHA-256 并回写元数据（在分支库完成预期事务提交后调用）
    pub fn seal_branch_digest(meta: &mut BranchMetadata) -> Result<String> {
        check_path_allowed(&meta.branch_db, "分支数据库")?;
        if meta.branch_db.exists() {
            checkpoint_sqlite_wal_strict(&meta.branch_db, "分支数据库")?;
        }
        let sha256 = compute_file_sha256(&meta.branch_db)?;
        meta.sha256 = sha256.clone();
        let meta_path = meta
            .branch_db
            .parent()
            .ok_or_else(|| anyhow::anyhow!("分支数据库缺少父目录: {:?}", meta.branch_db))?
            .join(format!("{}.meta.json", meta.branch_id));
        write_metadata_atomic(&meta_path, meta)?;
        Ok(sha256)
    }

    /// 校验未过期与 SHA-256 完整性，先备份源库再以同目录临时文件原子替换合并回源库
    pub fn merge_branch(meta: &BranchMetadata, now_epoch_secs: i64) -> Result<PathBuf> {
        if now_epoch_secs >= meta.expires_at {
            bail!(
                "状态分支 '{}' 已过期 (expires_at={}, now={})",
                meta.branch_id,
                meta.expires_at,
                now_epoch_secs
            );
        }
        check_path_allowed(&meta.source_db, "源数据库")?;
        check_path_allowed(&meta.branch_db, "分支数据库")?;

        if !meta.branch_db.exists() {
            bail!("状态分支文件不存在: {:?}", meta.branch_db);
        }
        let _merge_lock = acquire_merge_lock(&meta.source_db)?;
        // 合并前先对分支库执行严格 WAL truncate checkpoint，再计算 SHA-256，防止 WAL 未落盘或摘要与实际复制内容不一致
        checkpoint_sqlite_wal_strict(&meta.branch_db, "分支数据库")?;
        let actual_sha = compute_file_sha256(&meta.branch_db)?;
        if actual_sha != meta.sha256 {
            bail!(
                "状态分支 '{}' SHA-256 完整性校验失败 (expected={}, actual={})",
                meta.branch_id,
                meta.sha256,
                actual_sha
            );
        }

        let branch_dir = meta
            .branch_db
            .parent()
            .ok_or_else(|| anyhow::anyhow!("分支数据库缺少父目录: {:?}", meta.branch_db))?;
        let backup_path = branch_dir.join(format!("pre-merge-{}.sqlite", meta.branch_id));
        check_path_allowed(&backup_path, "合并前备份")?;

        let src_provider = SqliteStorageProvider::open(&meta.source_db)
            .with_context(|| format!("打开源数据库 {:?} 生成合并前备份失败", meta.source_db))?;
        src_provider
            .export_cold_snapshot(&backup_path, Some(&meta.source_db))
            .with_context(|| format!("生成合并前备份 {:?} 失败", backup_path))?;
        drop(src_provider);

        let sidecar = |base: &Path, suffix: &str| -> PathBuf {
            let mut os = base.as_os_str().to_os_string();
            os.push(suffix);
            PathBuf::from(os)
        };

        let source_parent = match meta.source_db.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(p) => p.to_path_buf(),
            None => std::env::current_dir().context("获取当前工作目录失败")?,
        };
        let source_name = meta
            .source_db
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("无效的源数据库文件名: {:?}", meta.source_db))?;
        let tmp_target = source_parent.join(format!(
            ".{}.merge-tmp-{}.sqlite",
            source_name,
            uuid::Uuid::new_v4().simple()
        ));

        if let Err(err) = fs::copy(&meta.branch_db, &tmp_target) {
            if tmp_target.exists() {
                if let Err(rm_err) = fs::remove_file(&tmp_target) {
                    eprintln!("[StateBranch][WARN] 清理合并临时文件 {:?} 失败: {}", tmp_target, rm_err);
                }
            }
            return Err(err).with_context(|| {
                format!("复制分支数据库 {:?} 到临时文件 {:?} 失败", meta.branch_db, tmp_target)
            });
        }
        if let Ok(file) = File::open(&tmp_target) {
            if let Err(err) = file.sync_all() {
                eprintln!("[StateBranch][WARN] 同步合并临时文件 {:?} 失败: {}", tmp_target, err);
            }
        }
        restrict_private_permissions(&tmp_target, false);

        // 原子替换前对源库执行严格 WAL truncate checkpoint，防止残留旧 WAL 在重启时覆盖新合并主库
        if meta.source_db.exists() {
            checkpoint_sqlite_wal_strict(&meta.source_db, "源数据库")?;
        }

        if let Err(err) = fs::rename(&tmp_target, &meta.source_db) {
            if tmp_target.exists() {
                if let Err(rm_err) = fs::remove_file(&tmp_target) {
                    eprintln!("[StateBranch][WARN] 清理合并临时文件 {:?} 失败: {}", tmp_target, rm_err);
                }
            }
            return Err(err).with_context(|| {
                format!("原子替换源数据库 {:?} 失败", meta.source_db)
            });
        }
        for suffix in ["-wal", "-shm"] {
            let sc = sidecar(&meta.source_db, suffix);
            if let Err(err) = fs::remove_file(&sc) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("[StateBranch][WARN] 清理旧源库 sidecar {:?} 失败: {}", sc, err);
                }
            }
        }
        restrict_private_permissions(&meta.source_db, false);
        Ok(backup_path)
    }

    /// 列出指定分支目录下的所有状态分支元数据与状态（按创建时间倒序）。
    pub fn list_branches(branch_dir: &Path, now_epoch_secs: i64) -> Result<Vec<BranchListEntry>> {
        if !branch_dir.exists() {
            return Ok(Vec::new());
        }
        check_path_allowed(branch_dir, "分支目录")?;

        let mut entries = Vec::new();
        for entry in fs::read_dir(branch_dir)
            .with_context(|| format!("读取状态分支目录 {:?} 失败", branch_dir))?
        {
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.ends_with(".meta.json") {
                continue;
            }
            let raw = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("[StateBranch][WARN] 读取分支元数据 {:?} 失败，跳过: {}", path, err);
                    continue;
                }
            };
            let meta: BranchMetadata = match serde_json::from_str(&raw) {
                Ok(m) => m,
                Err(err) => {
                    eprintln!("[StateBranch][WARN] 解析分支元数据 {:?} 失败，跳过: {}", path, err);
                    continue;
                }
            };
            let expired = now_epoch_secs >= meta.expires_at;
            let branch_db_exists = meta.branch_db.exists();
            let branch_db_bytes = fs::metadata(&meta.branch_db)
                .map(|m| m.len())
                .unwrap_or(0);
            entries.push(BranchListEntry {
                metadata: meta,
                expired,
                branch_db_exists,
                branch_db_bytes,
            });
        }
        entries.sort_by(|a, b| {
            b.metadata
                .created_at
                .cmp(&a.metadata.created_at)
                .then_with(|| a.metadata.branch_id.cmp(&b.metadata.branch_id))
        });
        Ok(entries)
    }

    /// 按 `branch_id` 读取并校验状态分支元数据（防路径穿越）。
    pub fn load_branch_metadata(branch_dir: &Path, branch_id: &str) -> Result<BranchMetadata> {
        let trimmed = branch_id.trim();
        if trimmed.is_empty()
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains("..")
        {
            bail!("非法的 branch_id {:?}：不能为空且禁止包含路径分隔符或 '..'", branch_id);
        }
        check_path_allowed(branch_dir, "分支目录")?;
        let meta_path = branch_dir.join(format!("{}.meta.json", trimmed));
        check_path_allowed(&meta_path, "分支元数据")?;
        let raw = fs::read_to_string(&meta_path)
            .with_context(|| format!("读取状态分支 '{}' 元数据失败: {:?}", trimmed, meta_path))?;
        let meta: BranchMetadata = serde_json::from_str(&raw)
            .with_context(|| format!("解析状态分支 '{}' 元数据失败: {:?}", trimmed, meta_path))?;
        if meta.branch_id != trimmed {
            bail!(
                "状态分支元数据 ID 不匹配: 期望 '{}', 实际 '{}'",
                trimmed,
                meta.branch_id
            );
        }
        Ok(meta)
    }

    /// 对指定状态分支执行只读预检（不修改源库与分支文件）。
    pub fn inspect_branch(meta: &BranchMetadata, now_epoch_secs: i64) -> Result<BranchInspectStatus> {
        let expired = now_epoch_secs >= meta.expires_at;
        let branch_db_exists = meta.branch_db.exists();
        let sha256_valid = if branch_db_exists {
            compute_file_sha256(&meta.branch_db)? == meta.sha256
        } else {
            false
        };
        let ready_to_restore = !expired && branch_db_exists && sha256_valid;
        Ok(BranchInspectStatus {
            expired,
            branch_db_exists,
            sha256_valid,
            ready_to_restore,
        })
    }

    /// 回收已过期的分支 `.sqlite` 与 `.meta.json` 文件，返回已删除的 `branch_id` 列表
    pub fn gc_expired_branches(branch_dir: &Path, now_epoch_secs: i64) -> Result<Vec<String>> {
        if !branch_dir.exists() {
            return Ok(Vec::new());
        }
        check_path_allowed(branch_dir, "分支目录")?;

        let mut deleted = Vec::new();
        for entry in fs::read_dir(branch_dir)
            .with_context(|| format!("读取状态分支目录 {:?} 失败", branch_dir))?
        {
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.ends_with(".meta.json") {
                continue;
            }
            let raw = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("[StateBranch][WARN] 读取分支元数据 {:?} 失败，跳过: {}", path, err);
                    continue;
                }
            };
            let meta: BranchMetadata = match serde_json::from_str(&raw) {
                Ok(m) => m,
                Err(err) => {
                    eprintln!("[StateBranch][WARN] 解析分支元数据 {:?} 失败，跳过: {}", path, err);
                    continue;
                }
            };
            if now_epoch_secs < meta.expires_at {
                continue;
            }
            if meta.branch_db.exists() {
                fs::remove_file(&meta.branch_db)
                    .with_context(|| format!("删除过期分支库 {:?} 失败", meta.branch_db))?;
            }
            for suffix in ["-wal", "-shm"] {
                let mut os = meta.branch_db.as_os_str().to_os_string();
                os.push(suffix);
                let sc = PathBuf::from(os);
                if let Err(err) = fs::remove_file(&sc) {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        eprintln!("[StateBranch][WARN] 删除过期分支 sidecar {:?} 失败: {}", sc, err);
                    }
                }
            }
            let pre_merge = branch_dir.join(format!("pre-merge-{}.sqlite", meta.branch_id));
            if pre_merge.exists() {
                if let Err(err) = fs::remove_file(&pre_merge) {
                    eprintln!("[StateBranch][WARN] 删除过期分支合并前备份 {:?} 失败: {}", pre_merge, err);
                }
            }
            fs::remove_file(&path)
                .with_context(|| format!("删除过期分支元数据 {:?} 失败", path))?;
            deleted.push(meta.branch_id);
        }
        deleted.sort();
        Ok(deleted)
    }

    /// 基于活跃的 `Storage`（仅文件型 SQLite 后端）在变更前自动创建 CoW 状态分支快照。
    /// 非 SQLite 后端或 `:memory:` 内存库直接返回 `Ok(None)`（零副作用，绝不触碰宿主目录）。
    pub fn create_pre_mutation_branch(
        storage: &crate::storage::Storage,
        label: &str,
        ttl_secs: i64,
    ) -> Result<Option<BranchMetadata>> {
        let Some(sp) = storage.sqlite_provider() else {
            return Ok(None);
        };
        let conn = sp.conn();
        let guard = conn
            .lock()
            .map_err(|_| anyhow::anyhow!("获取 SQLite 连接锁失败，无法解析数据库路径"))?;
        let Some(raw_path) = guard.path().filter(|p| {
            let trimmed = p.trim();
            !trimmed.is_empty() && trimmed != ":memory:"
        }) else {
            return Ok(None);
        };
        let db_path = PathBuf::from(raw_path);
        drop(guard);

        let Some(parent_dir) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return Ok(None);
        };
        let branch_dir = default_branch_dir(parent_dir);
        let meta = Self::create_branch(
            &db_path,
            &branch_dir,
            label,
            ttl_secs,
            chrono::Utc::now().timestamp(),
        )?;
        Ok(Some(meta))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::MemoryRecord;
    use crate::storage::spi::StorageProvider;

    fn sample_memory(id: &str, content: &str) -> MemoryRecord {
        MemoryRecord {
            id: id.to_string(),
            memory_type: "decision".to_string(),
            content: content.to_string(),
            summary: Some("branch test".to_string()),
            source_agent: Some("test-agent".to_string()),
            source_session: Some("sess-br".to_string()),
            tags: vec!["branch".to_string()],
            weight: 1.0,
            pinned: false,
            status: "active".to_string(),
            embedding: Vec::new(),
            provenance: "observed".to_string(),
            confidence: 1.0,
            trust_level: "high".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: Vec::new(),
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    #[test]
    fn create_seal_merge_and_gc_lifecycle() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("main.sqlite");
        let branch_dir = tmp.path().join("branches");

        let src = SqliteStorageProvider::open(&src_db).expect("open source");
        src.insert_memory(&sample_memory("m1", "base row")).expect("insert base");
        drop(src);

        let mut active = StateBranchManager::create_branch(&src_db, &branch_dir, "exp-fix", 300, 1000)
            .expect("create active branch");
        let expired = StateBranchManager::create_branch(&src_db, &branch_dir, "old-fix", 60, 1000)
            .expect("create expiring branch");

        {
            let br = SqliteStorageProvider::open(&active.branch_db).expect("open branch");
            br.insert_memory(&sample_memory("m2", "branch only")).expect("insert branch row");
        }
        assert!(StateBranchManager::merge_branch(&active, 1050).is_err());

        StateBranchManager::seal_branch_digest(&mut active).expect("seal updated branch");
        let backup = StateBranchManager::merge_branch(&active, 1050).expect("merge branch");
        assert!(backup.exists());

        let merged_conn = rusqlite::Connection::open(&src_db).expect("open merged");
        let count: i64 = merged_conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .expect("count merged");
        assert_eq!(count, 2);

        let backup_conn = rusqlite::Connection::open(&backup).expect("open backup");
        let backup_count: i64 = backup_conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .expect("count backup");
        assert_eq!(backup_count, 1);

        let deleted = StateBranchManager::gc_expired_branches(&branch_dir, 1100).expect("gc");
        assert_eq!(deleted, vec![expired.branch_id]);
        assert!(!expired.branch_db.exists());
        assert!(active.branch_db.exists());
    }

    #[test]
    fn merge_branch_checkpoints_wal_and_gc_skips_corrupt_meta() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("wal_main.sqlite");
        let branch_dir = tmp.path().join("wal_branches");

        let src = SqliteStorageProvider::open(&src_db).expect("open source");
        src.insert_memory(&sample_memory("base-1", "base wal")).expect("insert base");
        drop(src);

        let mut br_meta = StateBranchManager::create_branch(&src_db, &branch_dir, "wal-exp", 300, 1000)
            .expect("create branch");

        // Keep WAL active on branch DB while writing a new row, leaving commits in -wal sidecar
        let br_conn = rusqlite::Connection::open(&br_meta.branch_db).expect("open branch raw");
        br_conn
            .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .expect("enable wal");
        {
            let br_provider = SqliteStorageProvider::open(&br_meta.branch_db).expect("open branch provider");
            br_provider
                .insert_memory(&sample_memory("wal-2", "committed in wal"))
                .expect("insert wal row");
        }
        StateBranchManager::seal_branch_digest(&mut br_meta).expect("seal");
        let _backup = StateBranchManager::merge_branch(&br_meta, 1050).expect("merge wal branch");
        drop(br_conn);

        let merged_conn = rusqlite::Connection::open(&src_db).expect("open merged");
        let count: i64 = merged_conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .expect("count merged");
        assert_eq!(count, 2, "WAL-committed branch rows must survive merge");

        // Corrupt .meta.json must warn and skip instead of aborting GC
        let corrupt_meta = branch_dir.join("000-corrupt.meta.json");
        fs::write(&corrupt_meta, "{not valid json").expect("write corrupt meta");
        let deleted = StateBranchManager::gc_expired_branches(&branch_dir, 2000)
            .expect("gc must skip corrupt meta");
        assert_eq!(deleted, vec![br_meta.branch_id]);
        assert!(corrupt_meta.exists());
    }

    #[test]
    fn test_aud013_merge_branch_creates_lock_file_and_detects_tamper_after_seal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("lock_main.sqlite");
        let branch_dir = tmp.path().join("lock_branches");

        let src = SqliteStorageProvider::open(&src_db).expect("open source");
        src.insert_memory(&sample_memory("base-1", "base")).expect("insert base");
        drop(src);

        let mut br_meta = StateBranchManager::create_branch(&src_db, &branch_dir, "lock-exp", 300, 1000)
            .expect("create branch");
        StateBranchManager::seal_branch_digest(&mut br_meta).expect("seal");
        // Tamper with branch DB without resealing -> merge must reject
        let br_provider = SqliteStorageProvider::open(&br_meta.branch_db).expect("open branch");
        br_provider
            .insert_memory(&sample_memory("tamper-1", "tampered"))
            .expect("insert tamper");
        drop(br_provider);
        assert!(StateBranchManager::merge_branch(&br_meta, 1050).is_err());

        // Reseal -> merge succeeds and lock file exists
        StateBranchManager::seal_branch_digest(&mut br_meta).expect("reseal");
        let _backup = StateBranchManager::merge_branch(&br_meta, 1050).expect("merge");
        let lock_file = tmp.path().join("lock_main.sqlite.merge.lock");
        assert!(lock_file.exists(), "merge lock file must exist");
    }

    #[test]
    fn create_pre_mutation_branch_file_and_in_memory() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("body.db");
        let storage = crate::storage::Storage::open(&src_db).expect("open file storage");
        storage
            .insert_memory(&sample_memory("pm-1", "pre-mutation snapshot row"))
            .expect("insert memory");

        let meta = StateBranchManager::create_pre_mutation_branch(&storage, "pre-fix", 3600)
            .expect("create_pre_mutation_branch file db")
            .expect("file db must return Some(BranchMetadata)");
        assert!(meta.branch_db.exists(), "branch db file must exist");
        assert!(!meta.sha256.is_empty(), "branch sha256 must be non-empty");
        let meta_path = default_branch_dir(tmp.path()).join(format!("{}.meta.json", meta.branch_id));
        assert!(meta_path.exists(), "branch meta json must exist");
        assert_eq!(
            std::fs::canonicalize(&meta.source_db).expect("canonicalize meta.source_db"),
            std::fs::canonicalize(&src_db).expect("canonicalize src_db")
        );
        assert_eq!(meta.expires_at - meta.created_at, 3600);

        let mem_storage = crate::storage::Storage::open_in_memory().expect("open in-memory storage");
        let mem_res =
            StateBranchManager::create_pre_mutation_branch(&mem_storage, "pre-fix", 3600)
                .expect("create_pre_mutation_branch in-memory");
        assert!(mem_res.is_none(), ":memory: must return Ok(None)");
    }

    #[test]
    fn test_list_branches_ordering_and_load_metadata() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing_dir = tmp.path().join("nonexistent");
        assert!(
            StateBranchManager::list_branches(&missing_dir, 1000)
                .expect("missing dir should be empty")
                .is_empty()
        );

        let src_db = tmp.path().join("list_main.sqlite");
        let branch_dir = tmp.path().join("branches");
        let src = SqliteStorageProvider::open(&src_db).expect("open source");
        src.insert_memory(&sample_memory("l1", "base")).expect("insert base");
        drop(src);

        let older = StateBranchManager::create_branch(&src_db, &branch_dir, "older", 60, 1000)
            .expect("create older");
        let newer = StateBranchManager::create_branch(&src_db, &branch_dir, "newer", 300, 1050)
            .expect("create newer");

        let entries = StateBranchManager::list_branches(&branch_dir, 1100).expect("list branches");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].metadata.branch_id, newer.branch_id);
        assert!(!entries[0].expired);
        assert!(entries[0].branch_db_exists);
        assert!(entries[0].branch_db_bytes > 0);
        assert_eq!(entries[1].metadata.branch_id, older.branch_id);
        assert!(entries[1].expired);
        assert!(entries[1].branch_db_exists);

        // Corrupt metadata should warn and be skipped
        fs::write(branch_dir.join("bad.meta.json"), "{broken").expect("write bad meta");
        assert_eq!(
            StateBranchManager::list_branches(&branch_dir, 1100)
                .expect("list skips corrupt")
                .len(),
            2
        );

        let loaded = StateBranchManager::load_branch_metadata(&branch_dir, &newer.branch_id)
            .expect("load newer");
        assert_eq!(loaded, newer);
        assert!(StateBranchManager::load_branch_metadata(&branch_dir, "../evil").is_err());
        assert!(StateBranchManager::load_branch_metadata(&branch_dir, "a/b").is_err());
        assert!(StateBranchManager::load_branch_metadata(&branch_dir, "  ").is_err());
    }

    #[test]
    fn test_inspect_branch_detects_tampering_and_expiry() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("inspect_main.sqlite");
        let branch_dir = tmp.path().join("branches");
        let src = SqliteStorageProvider::open(&src_db).expect("open source");
        src.insert_memory(&sample_memory("i1", "base")).expect("insert base");
        drop(src);

        let meta = StateBranchManager::create_branch(&src_db, &branch_dir, "inspect", 120, 1000)
            .expect("create branch");

        let ok_status = StateBranchManager::inspect_branch(&meta, 1050).expect("inspect ok");
        assert!(!ok_status.expired);
        assert!(ok_status.branch_db_exists);
        assert!(ok_status.sha256_valid);
        assert!(ok_status.ready_to_restore);

        let exp_status = StateBranchManager::inspect_branch(&meta, 1120).expect("inspect expired");
        assert!(exp_status.expired);
        assert!(exp_status.branch_db_exists);
        assert!(exp_status.sha256_valid);
        assert!(!exp_status.ready_to_restore);

        // Tamper with branch DB bytes
        fs::write(&meta.branch_db, b"tampered-content").expect("tamper");
        let tamper_status =
            StateBranchManager::inspect_branch(&meta, 1050).expect("inspect tampered");
        assert!(!tamper_status.expired);
        assert!(tamper_status.branch_db_exists);
        assert!(!tamper_status.sha256_valid);
        assert!(!tamper_status.ready_to_restore);

        // Missing branch DB file
        fs::remove_file(&meta.branch_db).expect("remove branch db");
        let missing_status =
            StateBranchManager::inspect_branch(&meta, 1050).expect("inspect missing");
        assert!(!missing_status.branch_db_exists);
        assert!(!missing_status.sha256_valid);
        assert!(!missing_status.ready_to_restore);
    }
}
