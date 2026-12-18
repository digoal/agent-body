use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::Path;

use anyhow::Result;
use uuid::Uuid;

use crate::audit::chain;
use crate::storage::models::AuditEventRecord;

pub fn rebuild(path: &Path, records: &[AuditEventRecord]) -> Result<usize> {
    let records = records
        .iter()
        .filter(|rec| rec.domain == "IN_AGENT")
        .collect::<Vec<_>>();
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temp_path = parent.join(format!(".audit_chain_rebuild_{}", Uuid::new_v4()));
    drop(OpenOptions::new().write(true).create_new(true).open(&temp_path)?);
    let result: Result<usize> = (|| -> Result<usize> {
        for rec in &records {
            chain::append_record(&temp_path, rec)?;
        }
        let file = OpenOptions::new().write(true).open(&temp_path)?;
        file.sync_all()?;
        drop(file);
        if let Err(first_error) = fs::rename(&temp_path, path) {
            if !path.exists() {
                return Err(first_error.into());
            }
            let backup_path = parent.join(format!(".audit_chain_backup_{}", Uuid::new_v4()));
            fs::rename(path, &backup_path)?;
            if let Err(second_error) = fs::rename(&temp_path, path) {
                if let Err(restore_err) = fs::rename(&backup_path, path) {
                    eprintln!("[AuditChain] 恢复备份文件失败: {}", restore_err);
                }
                return Err(second_error.into());
            }
            if let Err(rm_err) = fs::remove_file(&backup_path) {
                if rm_err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("[AuditChain] 清理备份文件失败: {}", rm_err);
                }
            }
        }
        Ok(records.len())
    })();
    if let Err(e) = result {
        if let Err(cleanup_error) = fs::remove_file(&temp_path) {
            if cleanup_error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[AuditChain] 清理重建临时文件失败: {}", cleanup_error);
            }
        }
        return Err(e);
    }
    Ok(records.len())
}

pub fn check(path: &Path, records: &[AuditEventRecord]) -> Result<(usize, Option<String>)> {
    let expected = records
        .iter()
        .filter(|rec| rec.domain == "IN_AGENT")
        .map(|rec| (rec.event_id.clone(), rec))
        .collect::<BTreeMap<_, _>>();
    let verify = chain::verify(path)?;
    if !verify.ok {
        return Ok((
            verify.total as usize,
            Some(format!(
                "JSONL 链校验失败: seq={:?}, {}",
                verify.broken_at, verify.reason
            )),
        ));
    }
    let entries = chain::read_entries(path, None)?;
    if entries.len() != expected.len() {
        return Ok((
            entries.len(),
            Some(format!(
                "JSONL 链事件数量不一致: expected={}, actual={}",
                expected.len(),
                entries.len()
            )),
        ));
    }
    let mut seen = BTreeMap::new();
    for entry in &entries {
        if seen.insert(entry.event_id.as_str(), ()).is_some() {
            return Ok((
                entries.len(),
                Some(format!("JSONL 链存在重复事件: {}", entry.event_id)),
            ));
        }
        match expected.get(&entry.event_id) {
            None => {
                return Ok((
                    entries.len(),
                    Some(format!("JSONL 链存在多余事件: {}", entry.event_id)),
                ))
            }
            Some(rec) if !chain::entry_matches_record(entry, rec) => {
                return Ok((
                    entries.len(),
                    Some(format!("JSONL 链事件内容不一致: {}", entry.event_id)),
                ))
            }
            _ => {}
        }
    }
    Ok((entries.len(), None))
}
