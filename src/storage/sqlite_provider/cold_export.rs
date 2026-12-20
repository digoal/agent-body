//! 零停机 SQLite 冷快照导出（`VACUUM INTO` + 同目录临时文件原子 rename + SHA-256 校验）。

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::params;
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

        Ok(ColdExportReport {
            output_path: output.to_path_buf(),
            bytes,
            sha256,
            mode: "cold_backup".to_string(),
            table_count,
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
