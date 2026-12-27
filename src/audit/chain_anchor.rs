//! 审计链归档 SHA-256 锚点清单（`*.anchors.jsonl`）
//!
//! 在超限归档文件被删除前，流式计算整文件 SHA-256 并记录首尾条目元数据，
//! 落盘且 flush/sync 成功后再允许调用方删除原归档文件，防止静默丢锚。

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::chain::ChainEntry;

/// 被裁剪归档文件的持久化 SHA-256 锚点记录。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChainArchiveAnchor {
    pub archive_file: String,
    pub sha256: String,
    pub first_seq: u64,
    pub last_seq: u64,
    pub last_hash: String,
    pub entry_count: u64,
    pub archived_at: String,
}

pub(crate) fn anchors_file_name(stem: &str) -> String {
    format!("{}.anchors.jsonl", stem)
}

pub(crate) fn anchors_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(anchors_file_name(stem))
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// 单遍流式计算归档文件完整 SHA-256，并提取首尾有效 `ChainEntry` 元数据。
pub(crate) fn compute_archive_anchor(archive_path: &Path) -> Result<ChainArchiveAnchor> {
    let file = fs::File::open(archive_path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();
    let mut line = Vec::new();
    let mut first_seq: Option<u64> = None;
    let mut last_seq = 0u64;
    let mut last_hash = String::new();
    let mut entry_count = 0u64;

    loop {
        line.clear();
        let bytes_read = reader.read_until(b'\n', &mut line)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&line);
        let trimmed = trim_ascii_whitespace(&line);
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_slice::<ChainEntry>(trimmed) {
            if first_seq.is_none() {
                first_seq = Some(entry.seq);
            }
            last_seq = entry.seq;
            last_hash = entry.hash;
            entry_count += 1;
        }
    }

    let archive_file = archive_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| archive_path.to_string_lossy().into_owned());

    Ok(ChainArchiveAnchor {
        archive_file,
        sha256: hex_digest(&hasher.finalize()),
        first_seq: first_seq.unwrap_or(0),
        last_seq,
        last_hash,
        entry_count,
        archived_at: chrono::Utc::now().to_rfc3339(),
    })
}

fn trim_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = bytes.split_first() {
        if b.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&b, rest)) = bytes.split_last() {
        if b.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

/// 将归档锚点以 JSONL 追加写入 `<stem>.anchors.jsonl`，并确保 `flush` 与 `sync_data` 完成后返回。
pub(crate) fn persist_archive_anchor(
    dir: &Path,
    stem: &str,
    archive_path: &Path,
) -> Result<ChainArchiveAnchor> {
    let anchor = compute_archive_anchor(archive_path)?;
    let out_path = anchors_path(dir, stem);
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&out_path)?;
    writeln!(file, "{}", serde_json::to_string(&anchor)?)?;
    file.flush()?;
    file.sync_data()?;
    Ok(anchor)
}

/// 裁剪超出 `max_archives` 的最老归档；仅在锚点写入并 sync 成功后才删除原归档文件。
pub(crate) fn prune_old_chain_archives(dir: &Path, stem: &str, ext: &str, max_archives: usize) {
    let prefix = format!("{}.", stem);
    let suffix = format!(".{}", ext);
    let active_name = format!("{}.{}", stem, ext);
    let anchors_name = anchors_file_name(stem);
    let Ok(entries) = fs::read_dir(dir) else {
        return;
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
    if archives.len() <= max_archives {
        return;
    }
    archives.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_path) in archives.into_iter().skip(max_archives) {
        if let Err(err) = persist_archive_anchor(dir, stem, &old_path) {
            eprintln!(
                "[AuditChain] 写入归档锚点失败，已保留原归档 ({}): {}",
                old_path.display(),
                err
            );
            continue;
        }
        if let Err(err) = fs::remove_file(&old_path) {
            eprintln!(
                "[AuditChain] 清理超限历史账本归档失败 ({}): {}",
                old_path.display(),
                err
            );
        }
    }
}
