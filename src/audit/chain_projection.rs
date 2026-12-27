use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::path::Path;

use anyhow::Result;
use uuid::Uuid;

use crate::audit::chain;
use crate::storage::models::AuditEventRecord;

pub fn rebuild(path: &Path, records: &[AuditEventRecord]) -> Result<usize> {
    let records = records
        .iter()
        .filter(|rec| chain::should_record_in_chain(rec))
        .collect::<Vec<_>>();
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temp_path = parent.join(format!(".audit_chain_rebuild_{}", Uuid::new_v4()));
    drop(OpenOptions::new().write(true).create_new(true).open(&temp_path)?);
    let result: Result<usize> = (|| -> Result<usize> {
        let written = chain::write_rebuilt_chain(&temp_path, &records)?;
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
        Ok(written)
    })();
    if let Err(e) = result {
        if let Err(cleanup_error) = fs::remove_file(&temp_path) {
            if cleanup_error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[AuditChain] 清理重建临时文件失败: {}", cleanup_error);
            }
        }
        return Err(e);
    }
    result
}

fn load_active_lineage_entries(path: &Path) -> Result<(Vec<chain::ChainEntry>, Option<String>)> {
    if !path.exists() {
        let verify = chain::verify(path)?;
        if !verify.ok {
            return Ok((
                Vec::new(),
                Some(format!(
                    "JSONL 链校验失败: seq={:?}, {}",
                    verify.broken_at, verify.reason
                )),
            ));
        }
        return Ok((Vec::new(), None));
    }
    let mut segments = Vec::new();
    let mut visited = BTreeSet::new();
    let mut current = path.to_path_buf();
    loop {
        if !visited.insert(current.clone()) {
            return Ok((
                Vec::new(),
                Some(format!("JSONL 链轮转归档存在循环引用: {}", current.display())),
            ));
        }
        let entries = chain::read_entries(&current, None)?;
        let rotated_from = entries.first().and_then(|e| e.rotated_from.clone());
        segments.push((current.clone(), entries));
        let Some(prev_name) = rotated_from else {
            break;
        };
        if !chain::is_safe_archive_filename(&prev_name) {
            return Ok((
                Vec::new(),
                Some(format!("JSONL 链轮转归档文件名非法: {}", prev_name)),
            ));
        }
        let parent = current
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let prev_path = parent.join(&prev_name);
        if !prev_path.exists() {
            return Ok((
                Vec::new(),
                Some(format!("JSONL 链缺失前序轮转归档: {}", prev_name)),
            ));
        }
        current = prev_path;
    }
    segments.reverse();
    let mut all_entries = Vec::new();
    for (seg_path, seg_entries) in segments {
        let verify = chain::verify(&seg_path)?;
        if !verify.ok {
            return Ok((
                all_entries,
                Some(format!(
                    "JSONL 链校验失败: seq={:?}, {}",
                    verify.broken_at, verify.reason
                )),
            ));
        }
        all_entries.extend(seg_entries);
    }
    Ok((all_entries, None))
}

pub fn check(path: &Path, records: &[AuditEventRecord]) -> Result<(usize, Option<String>)> {
    let expected = records
        .iter()
        .filter(|rec| chain::should_record_in_chain(rec))
        .map(|rec| (rec.event_id.clone(), rec))
        .collect::<BTreeMap<_, _>>();
    let (entries, err) = load_active_lineage_entries(path)?;
    if let Some(reason) = err {
        return Ok((entries.len(), Some(reason)));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn make_record(event_id: &str, category: &str, action: &str, outcome: &str) -> AuditEventRecord {
        AuditEventRecord {
            event_id: event_id.to_string(),
            trace_id: format!("trace-{event_id}"),
            session_id: "sess-chain-proj".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "cli_user".to_string(),
            actor_id: "agent-test".to_string(),
            source_channel: "cli".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "file".to_string(),
            target_id: "target".to_string(),
            concurrency_mode: Some("L1_AUTONOMIC".to_string()),
            outcome: outcome.to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 1000,
            evidence_sha256: "abc".to_string(),
            created_at: "2026-12-27T01:00:00Z".to_string(),
        }
    }

    #[test]
    fn rebuild_and_check_filter_noisy_events_and_deduplicate() {
        let dir = tempdir().unwrap();
        let chain_path = dir.path().join("audit_chain.jsonl");
        let r_noise_read = make_record("ev-noise-1", "hook_pre_guard", "read_file", "success");
        let r_noise_perf = make_record("ev-noise-2", "perf", "perf_snapshot", "success");
        let r_blocked_read = make_record("ev-blocked-read", "hook_pre_guard", "read_file", "blocked");
        let r_edit = make_record("ev-edit", "tool", "edit_file", "success");
        let records = vec![
            r_noise_read,
            r_noise_perf,
            r_blocked_read.clone(),
            r_edit.clone(),
            r_edit,
        ];
        let written = rebuild(&chain_path, &records).unwrap();
        assert_eq!(written, 2);
        let (checked, err) = check(&chain_path, &records).unwrap();
        assert_eq!(checked, 2);
        assert!(err.is_none(), "{err:?}");
    }

    #[test]
    fn check_walks_active_rotated_from_lineage() {
        let dir = tempdir().unwrap();
        let seg_archive = dir.path().join("rot_chain.000000000000001.0.jsonl");
        let active_path = dir.path().join("rot_chain.jsonl");
        let r1 = make_record("ev-1", "tool", "edit_file", "success");
        let r2 = make_record("ev-2", "tool", "edit_file", "success");
        chain::append_record(&seg_archive, &r1).unwrap();
        // rot_chain.jsonl does not exist yet: append_record auto-links rotated_from to seg_archive
        let appended = chain::append_record(&active_path, &r2).unwrap().unwrap();
        assert_eq!(
            appended.rotated_from.as_deref(),
            Some("rot_chain.000000000000001.0.jsonl")
        );
        let (count, err) = check(&active_path, &[r1.clone(), r2.clone()]).unwrap();
        assert_eq!(count, 2);
        assert!(err.is_none(), "{err:?}");

        // Removing the referenced archive must report lineage mismatch
        std::fs::remove_file(&seg_archive).unwrap();
        let (_, missing_err) = check(&active_path, &[r1, r2]).unwrap();
        assert!(
            missing_err
                .as_deref()
                .unwrap_or_default()
                .contains("缺失前序轮转归档"),
            "{missing_err:?}"
        );
    }
}
