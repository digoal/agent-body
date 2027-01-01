//! 零停机 SQLite 冷快照导出（`VACUUM INTO` + 同目录临时文件原子 rename + SHA-256 校验）。

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{params, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::SqliteStorageProvider;

/// 冷快照导出结果摘要
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ColdExportReport {
    pub output_path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub mode: String,
    pub table_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_chain_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_chain_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<PathBuf>,
}

/// 冷快照伴生校验清单（不含源机绝对路径与明文凭据）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ColdExportManifest {
    pub schema_version: u32,
    pub db_sha256: String,
    pub db_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_chain_sha256: Option<String>,
    #[serde(default)]
    pub audit_chain_lines: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_sha256: Option<String>,
    pub exported_at: String,
}

/// 一键冷快照恢复结果报告
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ColdRestoreReport {
    pub target_dir: PathBuf,
    pub db_path: PathBuf,
    pub db_sha256: String,
    pub db_bytes: u64,
    pub integrity_ok: bool,
    pub manifest_verified: bool,
    pub audit_chain_restored: bool,
    pub audit_chain_ok: bool,
    pub audit_chain_entries: usize,
    pub dictionary_restored: bool,
    pub config_relocated: bool,
}

pub fn companion_path(base: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = base.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn atomic_copy_private(src: &Path, dst: &Path) -> Result<(u64, String)> {
    let parent = match dst.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().context("获取当前工作目录失败")?,
    };
    std::fs::create_dir_all(&parent)
        .with_context(|| format!("创建目标目录失败: {:?}", parent))?;
    let file_name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("无效的目标文件名: {:?}", dst))?;
    let tmp_path = parent.join(format!(
        ".{}.restore-tmp-{}",
        file_name,
        uuid::Uuid::new_v4().simple()
    ));

    let copy_res = (|| -> Result<(u64, String)> {
        let mut reader = std::fs::File::open(src)
            .with_context(|| format!("打开源文件失败: {:?}", src))?;
        let mut writer = std::fs::File::create(&tmp_path)
            .with_context(|| format!("创建临时文件失败: {:?}", tmp_path))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 65_536];
        let mut total = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .with_context(|| format!("读取源文件失败: {:?}", src))?;
            if n == 0 {
                break;
            }
            writer
                .write_all(&buf[..n])
                .with_context(|| format!("写入临时文件失败: {:?}", tmp_path))?;
            hasher.update(&buf[..n]);
            total += n as u64;
        }
        writer
            .sync_all()
            .with_context(|| format!("同步临时文件失败: {:?}", tmp_path))?;
        drop(writer);
        let digest = hasher.finalize();
        let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
        Ok((total, hex))
    })();

    let (bytes, sha256) = match copy_res {
        Ok(v) => v,
        Err(err) => {
            remove_temp_best_effort(&tmp_path);
            return Err(err);
        }
    };
    crate::config::restrict_private_permissions(&tmp_path, false);
    if let Err(err) = std::fs::rename(&tmp_path, dst) {
        remove_temp_best_effort(&tmp_path);
        return Err(err).with_context(|| format!("原子重命名失败: {:?} -> {:?}", tmp_path, dst));
    }
    crate::config::restrict_private_permissions(dst, false);
    Ok((bytes, sha256))
}

fn atomic_write_bytes_private(dst: &Path, data: &[u8]) -> Result<()> {
    let parent = match dst.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().context("获取当前工作目录失败")?,
    };
    std::fs::create_dir_all(&parent)?;
    let file_name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("无效的目标文件名: {:?}", dst))?;
    let tmp_path = parent.join(format!(
        ".{}.tmp-{}",
        file_name,
        uuid::Uuid::new_v4().simple()
    ));
    let write_res = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        remove_temp_best_effort(&tmp_path);
        return Err(err);
    }
    crate::config::restrict_private_permissions(&tmp_path, false);
    if let Err(err) = std::fs::rename(&tmp_path, dst) {
        remove_temp_best_effort(&tmp_path);
        return Err(err).with_context(|| format!("原子重命名失败: {:?} -> {:?}", tmp_path, dst));
    }
    crate::config::restrict_private_permissions(dst, false);
    Ok(())
}

fn count_nonempty_lines(path: &Path) -> Result<usize> {
    let file = std::fs::File::open(path)?;
    let reader = BufReader::new(file);
    let mut count = 0usize;
    for line in reader.lines() {
        let l = line?;
        if !l.trim().is_empty() {
            count += 1;
        }
    }
    Ok(count)
}

fn relocate_target_config_if_needed(target_dir: &Path, target_db: &Path) -> Result<bool> {
    let cfg_path = target_dir.join("config.toml");
    if !cfg_path.is_file() {
        return Ok(false);
    }
    let raw = std::fs::read_to_string(&cfg_path)
        .with_context(|| format!("读取目标 config.toml 失败: {:?}", cfg_path))?;
    let mut val: toml::Value = toml::from_str(&raw)
        .with_context(|| format!("解析目标 config.toml 失败: {:?}", cfg_path))?;
    let Some(tbl) = val.as_table_mut() else {
        return Ok(false);
    };
    let expected_dir = target_dir.to_string_lossy().to_string();
    let expected_db = target_db.to_string_lossy().to_string();
    let mut changed = false;
    if let Some(v) = tbl.get("data_dir").and_then(|v| v.as_str()) {
        if v != expected_dir {
            tbl.insert("data_dir".to_string(), toml::Value::String(expected_dir));
            changed = true;
        }
    }
    if let Some(v) = tbl.get("db_path").and_then(|v| v.as_str()) {
        if v != expected_db {
            tbl.insert("db_path".to_string(), toml::Value::String(expected_db));
            changed = true;
        }
    }
    if changed {
        let serialized = toml::to_string_pretty(&val)?;
        atomic_write_bytes_private(&cfg_path, serialized.as_bytes())?;
    }
    Ok(changed)
}

/// 校验冷快照及其伴生校验清单并原子恢复到 `target_dir`。
pub fn restore_cold_snapshot(input: &Path, target_dir: &Path) -> Result<ColdRestoreReport> {
    if !input.is_file() {
        bail!("冷快照文件不存在或非普通文件: {:?}", input);
    }
    let db_bytes = std::fs::metadata(input)
        .with_context(|| format!("读取冷快照体积失败: {:?}", input))?
        .len();
    let db_sha256 = compute_file_sha256(input)?;

    let manifest_path = companion_path(input, ".manifest.json");
    let manifest: Option<ColdExportManifest> = if manifest_path.is_file() {
        let raw = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("读取冷快照 manifest 失败: {:?}", manifest_path))?;
        let parsed: ColdExportManifest = serde_json::from_str(&raw)
            .with_context(|| format!("解析冷快照 manifest 失败: {:?}", manifest_path))?;
        if parsed.db_sha256 != db_sha256 {
            bail!(
                "冷快照 SHA-256 校验失败: manifest={}, actual={}",
                parsed.db_sha256,
                db_sha256
            );
        }
        Some(parsed)
    } else {
        None
    };

    let src_chain = companion_path(input, ".audit_chain.jsonl");
    if src_chain.is_file() {
        if let Some(expected) = manifest.as_ref().and_then(|m| m.audit_chain_sha256.as_deref()) {
            let actual = compute_file_sha256(&src_chain)?;
            if actual != expected {
                bail!(
                    "伴生 audit_chain.jsonl SHA-256 校验失败: manifest={}, actual={}",
                    expected,
                    actual
                );
            }
        }
    }

    let src_dict = companion_path(input, ".dictionary.toml");
    if src_dict.is_file() {
        if let Some(expected) = manifest.as_ref().and_then(|m| m.dictionary_sha256.as_deref()) {
            let actual = compute_file_sha256(&src_dict)?;
            if actual != expected {
                bail!(
                    "伴生 dictionary.toml SHA-256 校验失败: manifest={}, actual={}",
                    expected,
                    actual
                );
            }
        }
    }

    // 只读打开快照校验 SQLite 完整性
    let ro_conn = rusqlite::Connection::open_with_flags(
        input,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("只读打开冷快照失败: {:?}", input))?;
    let integrity: String = ro_conn
        .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
        .with_context(|| format!("执行 PRAGMA integrity_check 失败: {:?}", input))?;
    drop(ro_conn);
    if !integrity.eq_ignore_ascii_case("ok") {
        bail!("冷快照 SQLite 完整性校验失败: {}", integrity);
    }

    std::fs::create_dir_all(target_dir)
        .with_context(|| format!("创建恢复目标目录失败: {:?}", target_dir))?;
    let target_db = target_dir.join("body.db");
    let wal_path = companion_path(&target_db, "-wal");
    let shm_path = companion_path(&target_db, "-shm");
    remove_temp_best_effort(&wal_path);
    remove_temp_best_effort(&shm_path);

    let (_, restored_db_sha) = atomic_copy_private(input, &target_db)?;
    remove_temp_best_effort(&wal_path);
    remove_temp_best_effort(&shm_path);

    let (audit_chain_restored, audit_chain_ok, audit_chain_entries) = if src_chain.is_file() {
        let dst_chain = target_dir.join("audit_chain.jsonl");
        atomic_copy_private(&src_chain, &dst_chain)?;
        let report = crate::audit::chain::verify(&dst_chain)
            .with_context(|| format!("校验恢复后的 audit_chain.jsonl 失败: {:?}", dst_chain))?;
        if !report.ok {
            bail!(
                "恢复后的 audit_chain.jsonl 哈希链校验失败: broken_at={:?}, reason={}",
                report.broken_at,
                report.reason
            );
        }
        (true, report.ok, report.total as usize)
    } else {
        (false, true, 0)
    };

    let dictionary_restored = if src_dict.is_file() {
        let dst_dict = target_dir.join("dictionary.toml");
        atomic_copy_private(&src_dict, &dst_dict)?;
        true
    } else {
        false
    };

    let config_relocated = relocate_target_config_if_needed(target_dir, &target_db)?;

    Ok(ColdRestoreReport {
        target_dir: target_dir.to_path_buf(),
        db_path: target_db,
        db_sha256: restored_db_sha,
        db_bytes,
        integrity_ok: true,
        manifest_verified: manifest.is_some(),
        audit_chain_restored,
        audit_chain_ok,
        audit_chain_entries,
        dictionary_restored,
        config_relocated,
    })
}

fn check_export_target_allowed(output: &Path, source_db: Option<&Path>) -> Result<()> {
    let raw = output.to_string_lossy();
    if raw.trim().is_empty() {
        bail!("冷快照输出路径不能为空");
    }
    if let Some(reason) = crate::body::envelope::AutonomyEnvelope::is_forbidden_target(&raw) {
        bail!("拒绝导出冷快照到受禁路径 {:?}: {}", output, reason);
    }
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            let candidate = match output.file_name() {
                Some(name) => canon_parent.join(name),
                None => canon_parent,
            };
            let cand_str = candidate.to_string_lossy();
            if let Some(reason) =
                crate::body::envelope::AutonomyEnvelope::is_forbidden_target(&cand_str)
            {
                bail!("拒绝导出冷快照到受禁规范化路径 {:?}: {}", candidate, reason);
            }
            if let Some(src) = source_db {
                if let Ok(canon_src) = std::fs::canonicalize(src) {
                    if candidate == canon_src {
                        bail!("拒绝将冷快照直接覆盖当前活跃源数据库 {:?}", canon_src);
                    }
                }
            }
        }
    }
    if output.exists() {
        if let Ok(canon_out) = std::fs::canonicalize(output) {
            let out_str = canon_out.to_string_lossy();
            if let Some(reason) =
                crate::body::envelope::AutonomyEnvelope::is_forbidden_target(&out_str)
            {
                bail!("拒绝覆盖受禁目标路径 {:?}: {}", canon_out, reason);
            }
            if let Some(src) = source_db {
                if let Ok(canon_src) = std::fs::canonicalize(src) {
                    if canon_out == canon_src {
                        bail!("拒绝将冷快照直接覆盖当前活跃源数据库 {:?}", canon_src);
                    }
                }
            }
        }
    }
    Ok(())
}

fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("读取冷快照计算 SHA-256 失败: {:?}", path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("读取冷快照数据块失败: {:?}", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{:02x}", b)).collect())
}

fn remove_temp_best_effort(path: &Path) {
    if path.exists() {
        if let Err(err) = std::fs::remove_file(path) {
            eprintln!("[SQLite][WARN] 清理冷快照临时文件 {:?} 失败: {}", path, err);
        }
    }
}

impl SqliteStorageProvider {
    /// 使用 SQLite `VACUUM INTO` 导出零停机、事务一致的独立冷快照，并通过同目录临时文件原子重命名落盘。
    pub fn export_cold_snapshot(
        &self,
        output: &Path,
        source_db: Option<&Path>,
    ) -> Result<ColdExportReport> {
        check_export_target_allowed(output, source_db)?;

        let parent = match output.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(p) => p.to_path_buf(),
            None => std::env::current_dir().context("获取当前工作目录失败")?,
        };
        std::fs::create_dir_all(&parent)
            .with_context(|| format!("创建冷快照目录失败: {:?}", parent))?;
        let file_name = output
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("无效的冷快照文件名: {:?}", output))?;
        let tmp_path = parent.join(format!(
            ".{}.cold-tmp-{}.sqlite",
            file_name,
            uuid::Uuid::new_v4().simple()
        ));
        let tmp_str = tmp_path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("冷快照临时路径非有效 UTF-8: {:?}", tmp_path))?;

        let table_count = {
            let conn = self.lock_conn()?;
            if let Err(err) = conn.execute("VACUUM INTO ?1", params![tmp_str]) {
                remove_temp_best_effort(&tmp_path);
                return Err(err).with_context(|| format!("执行 SQLite VACUUM INTO 失败: {:?}", tmp_path));
            }
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
            .max(0) as usize
        };

        let bytes = match std::fs::metadata(&tmp_path) {
            Ok(meta) => meta.len(),
            Err(err) => {
                remove_temp_best_effort(&tmp_path);
                return Err(err).with_context(|| format!("读取冷快照体积失败: {:?}", tmp_path));
            }
        };
        let sha256 = match compute_file_sha256(&tmp_path) {
            Ok(hash) => hash,
            Err(err) => {
                remove_temp_best_effort(&tmp_path);
                return Err(err);
            }
        };

        crate::config::restrict_private_permissions(&tmp_path, false);
        if let Err(err) = std::fs::rename(&tmp_path, output) {
            remove_temp_best_effort(&tmp_path);
            return Err(err).with_context(|| {
                format!("原子重命名冷快照失败: {:?} -> {:?}", tmp_path, output)
            });
        }
        crate::config::restrict_private_permissions(output, false);

        let source_dir = source_db.and_then(|p| p.parent());
        let (audit_chain_path, audit_chain_sha256, audit_chain_lines) = match source_dir
            .map(|d| d.join("audit_chain.jsonl"))
            .filter(|p| p.is_file())
        {
            Some(src_chain) => {
                let dst_chain = companion_path(output, ".audit_chain.jsonl");
                let (_, chain_sha) = atomic_copy_private(&src_chain, &dst_chain)?;
                let lines = count_nonempty_lines(&dst_chain)?;
                (Some(dst_chain), Some(chain_sha), lines)
            }
            None => (None, None, 0),
        };

        let dictionary_sha256 = match source_dir
            .map(|d| d.join("dictionary.toml"))
            .filter(|p| p.is_file())
        {
            Some(src_dict) => {
                let dst_dict = companion_path(output, ".dictionary.toml");
                let (_, dict_sha) = atomic_copy_private(&src_dict, &dst_dict)?;
                Some(dict_sha)
            }
            None => None,
        };

        let manifest = ColdExportManifest {
            schema_version: 1,
            db_sha256: sha256.clone(),
            db_bytes: bytes,
            audit_chain_sha256: audit_chain_sha256.clone(),
            audit_chain_lines,
            dictionary_sha256,
            exported_at: chrono::Utc::now().to_rfc3339(),
        };
        let manifest_path = companion_path(output, ".manifest.json");
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .context("序列化冷快照 manifest.json 失败")?;
        atomic_write_bytes_private(&manifest_path, &manifest_bytes)?;

        Ok(ColdExportReport {
            output_path: output.to_path_buf(),
            bytes,
            sha256,
            mode: "cold_backup".to_string(),
            table_count,
            audit_chain_path,
            audit_chain_sha256,
            manifest_path: Some(manifest_path),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::MemoryRecord;
    use crate::storage::spi::StorageProvider;

    #[test]
    fn cold_export_creates_consistent_standalone_snapshot() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("live.sqlite");
        let out_db = tmp.path().join("backups/snapshot.sqlite");

        let provider = SqliteStorageProvider::open(&src_db).expect("open live db");
        let mem = MemoryRecord {
            id: "mem-cold-1".to_string(),
            memory_type: "decision".to_string(),
            content: "cold snapshot consistency check".to_string(),
            summary: Some("cold export test".to_string()),
            source_agent: Some("test-agent".to_string()),
            source_session: Some("sess-1".to_string()),
            tags: vec!["snapshot".to_string()],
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
        };
        provider.insert_memory(&mem).expect("insert memory");

        let report = provider
            .export_cold_snapshot(&out_db, Some(&src_db))
            .expect("cold export");
        assert_eq!(report.mode, "cold_backup");
        assert_eq!(report.output_path, out_db);
        assert!(report.bytes > 0);
        assert_eq!(report.sha256.len(), 64);
        assert!(report.table_count >= 30);

        let verify_conn = rusqlite::Connection::open(&out_db).expect("open snapshot");
        let live_conn = rusqlite::Connection::open(&src_db).expect("open live for compare");
        let snap_rows: i64 = verify_conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .expect("snap count");
        let live_rows: i64 = live_conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .expect("live count");
        assert_eq!(snap_rows, live_rows);
        assert_eq!(snap_rows, 1);

        let recomputed = compute_file_sha256(&out_db).expect("recompute sha");
        assert_eq!(report.sha256, recomputed);
    }

    #[test]
    fn cold_export_blocks_l3_forbidden_and_source_overwrite() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src_db = tmp.path().join("live.sqlite");
        let provider = SqliteStorageProvider::open(&src_db).expect("open live db");

        let ssh_target = PathBuf::from("/home/user/.ssh/backup.sqlite");
        let err = provider
            .export_cold_snapshot(&ssh_target, Some(&src_db))
            .expect_err("must block L3 target");
        assert!(err.to_string().contains("受禁"));

        let self_err = provider
            .export_cold_snapshot(&src_db, Some(&src_db))
            .expect_err("must block self overwrite");
        assert!(self_err.to_string().contains("覆盖"));
    }
}
