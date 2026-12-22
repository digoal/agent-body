//! `Session Read Ledger` 确定性纯函数辅助集
//!
//! 负责 Transcript CHECKPOINT 增量扫描、路径词法归一化、区间归并、重叠裁剪计算、
//! 文件版本号读取、未读关键符号导航拼接与旧账本目录清理。

use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::hooks::bridge_clients::BridgeClient;
use crate::hooks::outline::extract_file_outline;

const TRANSCRIPT_SCAN_TAIL_BYTES: u64 = 4 * 1024 * 1024;
const OVERLAP_CONTEXT_LINES: usize = 5;
const MIN_OVERLAP_LINES_TO_TRIM: usize = 40;
const MIN_UNCOVERED_LINES_TO_TRIM: usize = 10;
const MIN_SAVED_LINES_TO_TRIM: usize = 30;
pub(crate) const DEFAULT_IMPLICIT_READ_MAX_LINES: usize = 800;
pub(crate) const DEFAULT_IMPLICIT_READ_MAX_BYTES: usize = 46_080;

const BINARY_OR_MEDIA_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "pdf", "mp3", "mp4", "wav", "ogg",
    "webm", "mov", "avi", "zip", "tar", "gz", "xz", "7z", "db", "sqlite", "duckdb",
];

pub(crate) struct TranscriptScanDelta {
    pub found_checkpoint: bool,
    pub failed_steps: Vec<u64>,
    pub new_offset: u64,
}

pub(crate) fn scan_transcript_delta(
    tp: &Path,
    old_offset: u64,
    len: u64,
) -> TranscriptScanDelta {
    let Ok(mut f) = File::open(tp) else {
        return TranscriptScanDelta {
            found_checkpoint: false,
            failed_steps: Vec::new(),
            new_offset: old_offset,
        };
    };
    let delta = len.saturating_sub(old_offset);
    let (scan_start, skip_first_partial) = if delta > TRANSCRIPT_SCAN_TAIL_BYTES {
        (len - TRANSCRIPT_SCAN_TAIL_BYTES, true)
    } else {
        (old_offset, false)
    };
    if f.seek(SeekFrom::Start(scan_start)).is_err() {
        return TranscriptScanDelta {
            found_checkpoint: false,
            failed_steps: Vec::new(),
            new_offset: old_offset,
        };
    }
    let mut reader = BufReader::new(f);
    let mut found = false;
    let mut failed_steps = Vec::new();
    let mut consumed = scan_start;
    let mut first = true;
    let mut buf = String::new();
    loop {
        buf.clear();
        let Ok(n) = reader.read_line(&mut buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        consumed += n as u64;
        if first && skip_first_partial {
            first = false;
            continue;
        }
        first = false;
        let maybe_compact = buf.contains("\"CHECKPOINT\"")
            || buf.contains("compact_boundary")
            || buf.contains("isCompactSummary");
        let maybe_error = buf.contains("\"ERROR\"") || buf.contains("\"error\"");
        if !maybe_compact && !maybe_error {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(buf.trim()) {
            let is_ag_checkpoint = v.get("type").and_then(|t| t.as_str()) == Some("CHECKPOINT");
            let is_claude_compact = v.get("subtype").and_then(|t| t.as_str()) == Some("compact_boundary")
                || v.get("type").and_then(|t| t.as_str()) == Some("compact_boundary")
                || v.get("isCompactSummary").and_then(|b| b.as_bool()) == Some(true);
            if is_ag_checkpoint || is_claude_compact {
                found = true;
            }
            let is_status_error = v
                .get("status")
                .and_then(|s| s.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("error"));
            if is_status_error {
                if let Some(step) = v
                    .get("step_index")
                    .or_else(|| v.get("step"))
                    .and_then(|n| n.as_u64())
                {
                    failed_steps.push(step);
                }
            }
        }
    }
    TranscriptScanDelta {
        found_checkpoint: found,
        failed_steps,
        new_offset: consumed.min(len),
    }
}

pub(crate) const ACTIVE_SESSION_PROTECT_SECS: u64 = 24 * 3600;
pub(crate) const MAX_TOTAL_LEDGER_FILES: usize = 2000;

pub(crate) fn session_group_key(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    match stem.split_once("__agent_") {
        Some((conv, _)) => conv.to_string(),
        None => stem.to_string(),
    }
}

pub(crate) fn prune_old_ledgers(dir: &Path, keep_max: usize) {
    prune_old_ledgers_with_now(dir, keep_max, MAX_TOTAL_LEDGER_FILES, SystemTime::now());
}

pub(crate) fn prune_old_ledgers_with_now(
    dir: &Path,
    keep_max_sessions: usize,
    max_total_files: usize,
    now: SystemTime,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut grouped: std::collections::HashMap<String, Vec<(SystemTime, PathBuf)>> =
        std::collections::HashMap::new();
    for path in entries
        .filter_map(|res| res.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("jsonl"))
    {
        let mtime = path
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        grouped
            .entry(session_group_key(&path))
            .or_default()
            .push((mtime, path));
    }

    let mut total_groups = grouped.len();
    let mut expired_groups: Vec<(SystemTime, Vec<(SystemTime, PathBuf)>)> = Vec::new();
    let mut kept_files: Vec<(SystemTime, PathBuf)> = Vec::new();

    for (_key, files) in grouped {
        let newest = files
            .iter()
            .map(|(t, _)| *t)
            .max()
            .unwrap_or(UNIX_EPOCH);
        let is_active = now
            .duration_since(newest)
            .map(|d| d.as_secs() < ACTIVE_SESSION_PROTECT_SECS)
            .unwrap_or(true);
        if is_active {
            kept_files.extend(files);
        } else {
            expired_groups.push((newest, files));
        }
    }

    expired_groups.sort_by_key(|(newest, _)| *newest);
    for (_, files) in expired_groups {
        if keep_max_sessions > 0 && total_groups >= keep_max_sessions {
            for (_, path) in files {
                if let Err(e) = fs::remove_file(&path) {
                    eprintln!("[ReadLedger][WARN] 淘汰旧账本失败 ({:?}): {}", path, e);
                }
            }
            total_groups = total_groups.saturating_sub(1);
        } else {
            kept_files.extend(files);
        }
    }

    if max_total_files > 0 && kept_files.len() >= max_total_files {
        kept_files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let remove_count = kept_files
            .len()
            .saturating_sub(max_total_files.saturating_sub(1));
        for (_, path) in kept_files.into_iter().take(remove_count) {
            if let Err(e) = fs::remove_file(&path) {
                eprintln!("[ReadLedger][WARN] 淘汰超限账本失败 ({:?}): {}", path, e);
            }
        }
    }
}

pub(crate) fn sanitize_conv_id(conv_id: &str) -> String {
    let safe: String = conv_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if safe.is_empty() {
        "default".to_string()
    } else {
        safe
    }
}

pub(crate) fn is_read_ledger_env_disabled() -> bool {
    for key in [
        "AGENT_BODY_READ_LEDGER",
        "AGENT_BODY_TOKEN_GUARD",
        "AGY_TOKEN_OPTIMIZER",
    ] {
        if let Ok(val) = env::var(key) {
            let norm = val.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "0" | "off" | "false" | "no") {
                return true;
            }
        }
    }
    false
}

pub(crate) fn has_byte_offset(args: &Value) -> bool {
    args.get("ByteOffset")
        .or_else(|| args.get("byte_offset"))
        .and_then(|v| v.as_i64())
        .map(|n| n > 0)
        .unwrap_or(false)
}

pub(crate) fn extract_read_path(args: &Value) -> Option<&str> {
    args.get("Path")
        .or_else(|| args.get("AbsolutePath"))
        .or_else(|| args.get("path"))
        .or_else(|| args.get("file_path"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn normalize_path(raw: &str, cwd: Option<&str>) -> String {
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        let home = env::var("HOME")
            .or_else(|_| env::var("USERPROFILE"))
            .unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home).join(rest)
    } else {
        let p = Path::new(raw);
        if p.is_absolute() {
            p.to_path_buf()
        } else if let Some(base) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
            Path::new(base).join(p)
        } else {
            p.to_path_buf()
        }
    };

    let mut clean = PathBuf::new();
    for comp in expanded.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }
    clean.to_string_lossy().to_string()
}

pub(crate) fn is_binary_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| BINARY_OR_MEDIA_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub(crate) fn meta_version(meta: &fs::Metadata) -> (u64, u32, u64) {
    let size = meta.len();
    match meta.modified().and_then(|t| {
        t.duration_since(UNIX_EPOCH)
            .map_err(std::io::Error::other)
    }) {
        Ok(dur) => (dur.as_secs(), dur.subsec_nanos(), size),
        Err(_) => (0, 0, size),
    }
}

fn count_file_lines(path: &Path) -> Option<usize> {
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 64 * 1024];
    let mut total_bytes = 0usize;
    let mut newlines = 0usize;
    let mut last_byte = None;
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        total_bytes += n;
        newlines += buf[..n].iter().filter(|&&b| b == b'\n').count();
        last_byte = Some(buf[n - 1]);
    }
    if total_bytes == 0 {
        return Some(1);
    }
    if last_byte == Some(b'\n') {
        Some(newlines.max(1))
    } else {
        Some(newlines + 1)
    }
}

fn extract_int_arg(v: &Value, keys: &[&str]) -> Option<usize> {
    for k in keys {
        if let Some(n) = v.get(*k).and_then(|x| x.as_i64()) {
            if n >= 1 {
                return Some(n as usize);
            }
        }
    }
    None
}

fn compute_capped_implicit_end(path: &Path, start: usize, total_lines: usize) -> usize {
    let max_by_lines = start
        .saturating_add(DEFAULT_IMPLICIT_READ_MAX_LINES.saturating_sub(1))
        .min(total_lines)
        .max(start);
    let Ok(file) = File::open(path) else {
        return max_by_lines;
    };
    let mut reader = BufReader::new(file);
    let mut line_buf = Vec::new();
    let mut line_no = 0usize;
    let mut bytes_acc = 0usize;
    let mut last_line_in_cap = start;

    loop {
        line_buf.clear();
        match reader.read_until(b'\n', &mut line_buf) {
            Ok(0) => break,
            Ok(n) => {
                line_no += 1;
                if line_no < start {
                    continue;
                }
                if line_no > max_by_lines {
                    break;
                }
                if line_no > start && bytes_acc.saturating_add(n) > DEFAULT_IMPLICIT_READ_MAX_BYTES {
                    break;
                }
                bytes_acc = bytes_acc.saturating_add(n);
                last_line_in_cap = line_no;
                if line_no == max_by_lines {
                    break;
                }
            }
            Err(_) => return max_by_lines,
        }
    }
    last_line_in_cap.min(total_lines).max(start)
}

pub(crate) fn resolve_effective_range(
    path: &Path,
    args: &Value,
    upstream_overwrite: Option<&Value>,
) -> Option<(usize, usize, usize)> {
    let total_lines = count_file_lines(path)?;
    if let Some(ow) = upstream_overwrite {
        if let (Some(s), Some(e)) = (
            extract_int_arg(ow, &["StartLine", "start_line"]),
            extract_int_arg(ow, &["EndLine", "end_line"]),
        ) {
            return Some((s, e.min(total_lines).max(s), total_lines));
        }
    }
    let start = extract_int_arg(args, &["StartLine", "start_line", "offset"])
        .unwrap_or(1)
        .min(total_lines);
    let end = if let Some(e) = extract_int_arg(args, &["EndLine", "end_line"]) {
        e.min(total_lines).max(start)
    } else if let Some(limit) = extract_int_arg(args, &["limit"]) {
        start.saturating_add(limit).saturating_sub(1).min(total_lines)
    } else {
        compute_capped_implicit_end(path, start, total_lines)
    };
    Some((start, end, total_lines))
}

pub(crate) fn merge_intervals(raw: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut sorted = raw.to_vec();
    sorted.sort_unstable_by_key(|&(s, e)| (s, e));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(sorted.len());
    for (s, e) in sorted {
        if let Some(last) = merged.last_mut() {
            if s <= last.1.saturating_add(1) {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

pub(crate) fn is_fully_covered(
    covered: &[(usize, usize)],
    req_start: usize,
    req_end: usize,
) -> bool {
    covered
        .iter()
        .any(|&(cs, ce)| cs <= req_start && ce >= req_end)
}

pub(crate) fn compute_overlap_trim(
    covered: &[(usize, usize)],
    req_start: usize,
    req_end: usize,
) -> Option<(usize, usize, usize)> {
    if covered.is_empty() || req_end <= req_start {
        return None;
    }
    let mut uncovered: Vec<(usize, usize)> = Vec::new();
    let mut cur = req_start;
    for &(cs, ce) in covered {
        if ce < cur {
            continue;
        }
        if cs > req_end {
            break;
        }
        if cs > cur {
            uncovered.push((cur, cs - 1));
        }
        if ce >= req_end {
            cur = req_end + 1;
            break;
        }
        cur = ce + 1;
    }
    if cur <= req_end {
        uncovered.push((cur, req_end));
    }
    if uncovered.len() != 1 {
        return None;
    }
    let (us, ue) = uncovered[0];
    let req_len = req_end - req_start + 1;
    let unc_len = ue - us + 1;
    let overlap_lines = req_len.saturating_sub(unc_len);
    if overlap_lines < MIN_OVERLAP_LINES_TO_TRIM || unc_len < MIN_UNCOVERED_LINES_TO_TRIM {
        return None;
    }
    let trim_start = us.saturating_sub(OVERLAP_CONTEXT_LINES).max(req_start);
    let trim_end = ue.saturating_add(OVERLAP_CONTEXT_LINES).min(req_end);
    let trimmed_len = trim_end.saturating_sub(trim_start) + 1;
    let saved_lines = req_len.saturating_sub(trimmed_len);
    if saved_lines < MIN_SAVED_LINES_TO_TRIM {
        return None;
    }
    Some((trim_start, trim_end, saved_lines))
}

pub(crate) fn format_intervals(covered: &[(usize, usize)]) -> String {
    covered
        .iter()
        .map(|(s, e)| format!("L{}~{}", s, e))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn base_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
}

pub(crate) fn build_unread_symbol_nav_for_client(
    path: &Path,
    covered: &[(usize, usize)],
    max_items: usize,
    max_bytes: usize,
    client: BridgeClient,
) -> Option<String> {
    let outline = extract_file_outline(path, 120).ok()?;
    let unread: Vec<String> = outline
        .items
        .into_iter()
        .filter(|it| !covered.iter().any(|&(cs, ce)| it.line >= cs && it.line <= ce))
        .take(max_items)
        .map(|it| format!("- L{} {}", it.line, it.label))
        .collect();
    if unread.is_empty() {
        return None;
    }
    let header = match client {
        BridgeClient::Agy => "未读关键符号导航（可直接按 StartLine/EndLine 跳转）：",
        BridgeClient::Claude => "未读关键符号导航（可直接按 offset/limit 跳转）：",
        BridgeClient::Cursor | BridgeClient::Codex | BridgeClient::Hermes => {
            "未读关键符号导航（可直接按行号区间跳转）："
        }
    };
    let mut out = String::from(header);
    for line in unread {
        if out.len() + line.len() + 1 > max_bytes {
            break;
        }
        out.push('\n');
        out.push_str(&line);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    fn touch_with_mtime(path: &Path, mtime: SystemTime) {
        let f = File::create(path).expect("create ledger file");
        f.set_modified(mtime).expect("set mtime");
    }

    #[test]
    fn test_issue_31_session_grouped_pruning_protects_active_subagent_ledgers() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        let now = UNIX_EPOCH + Duration::from_secs(1_760_000_000);
        let active_ts = now - Duration::from_secs(60);
        let old_ts = now - Duration::from_secs(ACTIVE_SESSION_PROTECT_SECS + 3600);

        // 1 active session with main ledger + 120 subagent ledgers (all recent -> 1 active group)
        touch_with_mtime(&dir.join("active-conv.jsonl"), active_ts);
        for i in 0..120 {
            touch_with_mtime(
                &dir.join(format!("active-conv__agent_sub-{:03}.jsonl", i)),
                active_ts - Duration::from_secs((120 - i) as u64),
            );
        }

        // 120 expired old sessions (each > 24h old)
        for i in 0..120 {
            touch_with_mtime(
                &dir.join(format!("old-conv-{:03}.jsonl", i)),
                old_ts - Duration::from_secs((120 - i) as u64),
            );
        }

        prune_old_ledgers_with_now(dir, 100, MAX_TOTAL_LEDGER_FILES, now);

        // All 121 files of the active session survive completely intact
        assert!(dir.join("active-conv.jsonl").exists());
        for i in 0..120 {
            assert!(
                dir.join(format!("active-conv__agent_sub-{:03}.jsonl", i))
                    .exists(),
                "active subagent ledger {} should be preserved",
                i
            );
        }

        // Expired groups pruned down so remaining session groups == 99 (1 active + 98 newest expired)
        let remaining_old: Vec<_> = (0..120)
            .filter(|i| dir.join(format!("old-conv-{:03}.jsonl", i)).exists())
            .collect();
        assert_eq!(remaining_old.len(), 98);
        assert_eq!(remaining_old[0], 22);
    }

    #[test]
    fn test_issue_31_emergency_total_file_cap_enforced() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        let now = UNIX_EPOCH + Duration::from_secs(1_760_000_000);

        for i in 0..25 {
            touch_with_mtime(
                &dir.join(format!("busy__agent_{:02}.jsonl", i)),
                now - Duration::from_secs((25 - i) as u64),
            );
        }

        prune_old_ledgers_with_now(dir, 100, 15, now);

        let surviving: usize = fs::read_dir(dir)
            .expect("read_dir")
            .filter_map(|r| r.ok())
            .count();
        assert_eq!(surviving, 14);
        assert!(dir.join("busy__agent_24.jsonl").exists());
        assert!(!dir.join("busy__agent_00.jsonl").exists());
    }
}
