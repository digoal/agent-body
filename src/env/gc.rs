use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use serde::{Deserialize, Serialize};
use anyhow::{bail, Result};
use sysinfo::{ProcessRefreshKind, RefreshKind, System};
use walkdir::WalkDir;

/// Wave 3 Hook 状态子目录默认保留期：7 天（168 小时）
pub const DEFAULT_STATE_DIR_MAX_AGE_HOURS: u64 = 7 * 24;

/// 受管 Hook 状态子目录清单（位于 `cfg.effective_temp_dir()` 下）
pub const HOOK_STATE_SUBDIRS: &[&str] = &[
    "undo_checkpoints",
    "session_taint",
    "pre_tip_seen",
    "preflight_hints",
    "loop_breaker",
    "verify_gate",
    "budget_guard",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateDirGcReport {
    pub dirs_scanned: Vec<String>,
    pub candidate_files_count: usize,
    pub candidate_bytes_reclaimed: u64,
    pub deleted_files_count: usize,
    pub deleted_bytes_reclaimed: u64,
    pub pruned_undo_entries: usize,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TmpFileCandidate {
    pub path: String,
    pub size_bytes: u64,
    pub age_hours: f64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrphanProcessCandidate {
    pub pid: u32,
    pub name: String,
    pub command: String,
    pub memory_mb: u64,
    pub running_secs: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildCacheCandidate {
    pub path: String,
    pub kind: String,
    pub size_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostGcReport {
    pub tmp_dir_scanned: String,
    pub candidate_files_count: usize,
    pub candidate_bytes_reclaimed: u64,
    pub deleted_files_count: usize,
    pub deleted_bytes_reclaimed: u64,
    pub tmp_files: Vec<TmpFileCandidate>,
    pub orphan_processes: Vec<OrphanProcessCandidate>,
    #[serde(default)]
    pub build_caches: Vec<BuildCacheCandidate>,
    #[serde(default)]
    pub stale_session_ledgers: Vec<crate::session::ephemeral_ledger::StaleLedgerSummary>,
    pub dry_run: bool,
}

fn canonicalize_gc_target(path: &Path) -> Result<std::path::PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Ok(canon);
    }
    let mut cur = path;
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !cur.exists() {
        if std::fs::symlink_metadata(cur)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false)
        {
            bail!(
                "安全红线阻断: GC 目标路径包含失效符号链接祖先: {}",
                path.display()
            );
        }
        let Some(name) = cur.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    if cur.as_os_str().is_empty() {
        return Ok(path.to_path_buf());
    }
    let Ok(mut canon) = std::fs::canonicalize(cur) else {
        return Ok(path.to_path_buf());
    };
    for comp in tail.into_iter().rev() {
        canon.push(comp);
    }
    Ok(canon)
}

fn validate_gc_target_dir(tmp_dir: &Path) -> Result<String> {
    // 安全红线校验: 严禁将非临时目录或符号链接作为 GC 目标（按路径组件严格匹配并拒绝 '..'）
    let tmp_str = tmp_dir.to_string_lossy().to_string();
    if let Ok(meta) = std::fs::symlink_metadata(tmp_dir) {
        if meta.file_type().is_symlink() {
            bail!(
                "安全红线阻断: GC 目标路径禁止为符号链接: {}",
                tmp_str
            );
        }
    }
    let has_unsafe_parent = tmp_dir
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    let path_has_tmp_component = |p: &std::path::Path| {
        p.components().any(|c| {
            if let std::path::Component::Normal(os) = c {
                let low = os.to_string_lossy().to_lowercase();
                low == "tmp"
                    || low == "temp"
                    || low == "tmp_test"
                    || low.starts_with("tmp-")
                    || low.starts_with("tmp_")
                    || low.starts_with(".tmp")
            } else {
                false
            }
        })
    };
    let is_valid_tmp_component = path_has_tmp_component(tmp_dir);
    let os_tmp = std::env::temp_dir();
    let os_tmp_canon = canonicalize_gc_target(&os_tmp).unwrap_or_else(|_| os_tmp.clone());
    let tmp_canon = canonicalize_gc_target(tmp_dir)?;
    let is_system_temp_root = tmp_dir == os_tmp
        || tmp_canon == os_tmp_canon
        || matches!(
            tmp_canon.to_string_lossy().as_ref(),
            "/tmp" | "/var/tmp" | "/private/tmp" | "/private/var/tmp"
        );
    let is_under_os_temp_dir = (tmp_dir.starts_with(&os_tmp) && tmp_dir != os_tmp)
        || (tmp_canon.starts_with(&os_tmp_canon) && tmp_canon != os_tmp_canon);
    let canon_valid = path_has_tmp_component(&tmp_canon)
        || (tmp_canon.starts_with(&os_tmp_canon) && tmp_canon != os_tmp_canon);
    if has_unsafe_parent
        || is_system_temp_root
        || (!is_valid_tmp_component && !is_under_os_temp_dir)
        || !canon_valid
    {
        bail!(
            "安全红线阻断: GC 目标路径禁止指向系统全局临时根目录（/tmp、/var/tmp 等），必须位于独立受管临时子目录且禁止 '..': {}",
            tmp_str
        );
    }
    Ok(tmp_str)
}

pub struct HostGarbageCollector;

impl HostGarbageCollector {
    /// 清理 7 个 Hook 状态子目录中 `mtime` 超过 `max_age_hours`（默认 7 天 / 168h）的文件，
    /// 并同步裁剪 `undo_checkpoints/index.json` 中过期或悬空记录。
    pub fn gc_hook_state_dirs(
        state_root: &Path,
        max_age_hours: u64,
        dry_run: bool,
    ) -> Result<StateDirGcReport> {
        Self::gc_hook_state_dirs_at(state_root, max_age_hours, dry_run, SystemTime::now())
    }

    pub(crate) fn gc_hook_state_dirs_at(
        state_root: &Path,
        max_age_hours: u64,
        dry_run: bool,
        now: SystemTime,
    ) -> Result<StateDirGcReport> {
        validate_gc_target_dir(state_root)?;
        let max_age = Duration::from_secs(max_age_hours.saturating_mul(3600));
        let now_epoch = now
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let max_age_secs = max_age.as_secs() as i64;
        let mut report = StateDirGcReport {
            dry_run,
            ..Default::default()
        };

        for sub in HOOK_STATE_SUBDIRS {
            let sub_dir = state_root.join(sub);
            if !sub_dir.is_dir() {
                continue;
            }
            if fs::symlink_metadata(&sub_dir)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(true)
            {
                continue;
            }
            report.dirs_scanned.push((*sub).to_string());

            if *sub == "undo_checkpoints" {
                Self::gc_undo_checkpoints_dir(
                    &sub_dir,
                    max_age,
                    max_age_secs,
                    now,
                    now_epoch,
                    dry_run,
                    &mut report,
                );
                continue;
            }

            for entry in WalkDir::new(&sub_dir)
                .min_depth(1)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if entry.path_is_symlink() {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let mtime = meta.modified().unwrap_or(now);
                let elapsed = now.duration_since(mtime).unwrap_or(Duration::ZERO);
                if elapsed < max_age {
                    continue;
                }
                let size = meta.len();
                report.candidate_files_count += 1;
                report.candidate_bytes_reclaimed += size;
                if !dry_run && fs::remove_file(path).is_ok() {
                    report.deleted_files_count += 1;
                    report.deleted_bytes_reclaimed += size;
                }
            }
        }
        Ok(report)
    }

    fn gc_undo_checkpoints_dir(
        undo_dir: &Path,
        max_age: Duration,
        max_age_secs: i64,
        now: SystemTime,
        now_epoch: i64,
        dry_run: bool,
        report: &mut StateDirGcReport,
    ) {
        let index_file = undo_dir.join("index.json");
        let blobs_dir = undo_dir.join("blobs");
        let mut live_blobs = HashSet::new();
        let mut entries_opt: Option<Vec<crate::hooks::undo_checkpoint::UndoSnapshotEntry>> =
            fs::read_to_string(&index_file)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok());

        if let Some(entries) = &mut entries_opt {
            let before = entries.len();
            entries.retain(|e| {
                let age_secs = now_epoch.saturating_sub(e.created_at_epoch);
                if age_secs >= max_age_secs {
                    return false;
                }
                if e.existed_before && !e.blob_sha256.is_empty() {
                    let blob_path = blobs_dir.join(format!("{}.blob", e.blob_sha256));
                    if !blob_path.is_file() {
                        return false;
                    }
                    live_blobs.insert(e.blob_sha256.clone());
                }
                true
            });
            let pruned = before.saturating_sub(entries.len());
            report.pruned_undo_entries += pruned;
            if pruned > 0 && !dry_run {
                if let Ok(payload) = serde_json::to_vec(entries) {
                    let tmp = undo_dir.join(format!(".index.json.gc.tmp.{}", std::process::id()));
                    if fs::write(&tmp, payload).is_ok() {
                        if let Err(e) = fs::rename(&tmp, &index_file) {
                            eprintln!("[GC][WARN] 原子更新 undo 索引失败: {}", e);
                            if let Err(rm_err) = fs::remove_file(&tmp) {
                                if rm_err.kind() != std::io::ErrorKind::NotFound {
                                    eprintln!("[GC][WARN] 清理临时 undo 索引失败: {}", rm_err);
                                }
                            }
                        }
                    }
                }
            }
        }

        for entry in WalkDir::new(undo_dir)
            .min_depth(1)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if entry.path_is_symlink() {
                continue;
            }
            let path = entry.path();
            if path == index_file {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let is_live_blob = path.extension().and_then(|s| s.to_str()) == Some("blob")
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| live_blobs.contains(stem));
            if is_live_blob {
                continue;
            }
            let mtime = meta.modified().unwrap_or(now);
            let elapsed = now.duration_since(mtime).unwrap_or(Duration::ZERO);
            if elapsed < max_age {
                continue;
            }
            let size = meta.len();
            report.candidate_files_count += 1;
            report.candidate_bytes_reclaimed += size;
            if !dry_run && fs::remove_file(path).is_ok() {
                report.deleted_files_count += 1;
                report.deleted_bytes_reclaimed += size;
            }
        }
    }

    /// 执行宿主垃圾回收（安全清理 /root/new/tmp/ 超期文件与诊断孤儿进程）
    pub fn run_gc(
        tmp_dir: &Path,
        max_age_hours: u64,
        dry_run: bool,
    ) -> Result<HostGcReport> {
        Self::run_gc_with_cache_dirs(tmp_dir, max_age_hours, dry_run, None)
    }

    /// Execute host GC while optionally overriding build-cache roots
    /// (e.g. `Some(&[])` for isolated in-memory benchmarks).
    pub fn run_gc_with_cache_dirs(
        tmp_dir: &Path,
        max_age_hours: u64,
        dry_run: bool,
        cache_roots: Option<&[std::path::PathBuf]>,
    ) -> Result<HostGcReport> {
        let tmp_str = validate_gc_target_dir(tmp_dir)?;

        let now = SystemTime::now();
        let max_age = Duration::from_secs(max_age_hours.saturating_mul(3600));

        let mut candidate_files = Vec::new();
        let mut candidate_bytes = 0u64;
        let mut deleted_files_count = 0usize;
        let mut deleted_bytes_reclaimed = 0u64;

        if tmp_dir.exists() {
            for entry in WalkDir::new(tmp_dir)
                .min_depth(1)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                let path = entry.path();
                // 忽略当前目录本身
                if path == tmp_dir {
                    continue;
                }

                if let Ok(metadata) = entry.metadata() {
                    let is_dir = metadata.is_dir();
                    let size = if is_dir { 0 } else { metadata.len() };

                    let mtime = metadata.modified().unwrap_or(now);
                    let elapsed = now.duration_since(mtime).unwrap_or(Duration::ZERO);

                    if elapsed >= max_age {
                        let age_hours = elapsed.as_secs_f64() / 3600.0;
                        candidate_files.push(TmpFileCandidate {
                            path: path.to_string_lossy().to_string(),
                            size_bytes: size,
                            age_hours,
                            is_dir,
                        });
                        candidate_bytes += size;

                        if !dry_run && !is_dir
                            && fs::remove_file(path).is_ok() {
                                deleted_files_count += 1;
                                deleted_bytes_reclaimed += size;
                            }
                    }
                }
            }

            // 清理空的超期子目录 (仅在真实执行且目录为空时)
            if !dry_run {
                for cand in candidate_files.iter().rev() {
                    if cand.is_dir {
                        if let Err(e) = fs::remove_dir(Path::new(&cand.path)) {
                            if e.kind() != std::io::ErrorKind::DirectoryNotEmpty {
                                eprintln!("[GC][WARN] 清理空目录 {:?} 失败: {}", cand.path, e);
                            }
                        }
                    }
                }
            }
        }

        // 诊断孤儿进程 (PPID == 1 或 PPID 不在活跃列表中的 Agent Worker)
        let orphan_processes = Self::diagnose_orphan_processes();
        // 只读巡检工作区与镜像仓库中的冗余构建缓存（target/、node_modules/），绝不自动删除
        let scan_dirs = match cache_roots {
            Some(roots) => roots.to_vec(),
            None if cfg!(test)
                && std::env::var_os("AGENT_BODY_CONFIG").is_none()
                && std::env::var_os("AGENT_BODY_WORKSPACE_BASE").is_none() =>
            {
                Vec::new()
            }
            None => crate::config::Config::load_effective_or_default().effective_build_cache_scan_dirs(),
        };
        let scan_refs: Vec<&Path> = scan_dirs.iter().map(|p| p.as_path()).collect();
        let build_caches = Self::scan_redundant_build_caches(&scan_refs);
        let stale_session_ledgers = if cfg!(test)
            && std::env::var_os("AGENT_BODY_CONFIG").is_none()
            && std::env::var_os("AGENT_BODY_DATA_DIR").is_none()
        {
            Vec::new()
        } else {
            let ledger_dir = crate::session::ephemeral_ledger::default_ledger_dir();
            crate::session::ephemeral_ledger::scan_stale_ledgers(&ledger_dir, max_age_hours)
        };

        let candidate_files_count = candidate_files.len();
        Ok(HostGcReport {
            tmp_dir_scanned: tmp_str,
            candidate_files_count,
            candidate_bytes_reclaimed: candidate_bytes,
            deleted_files_count,
            deleted_bytes_reclaimed,
            tmp_files: candidate_files,
            orphan_processes,
            build_caches,
            stale_session_ledgers,
            dry_run,
        })
    }

    /// 带双域审计留痕的宿主垃圾回收（记录清理前后清单、字节数与 dry_run/apply 状态）
    pub fn run_gc_audited(
        storage: &crate::storage::Storage,
        tmp_dir: &Path,
        max_age_hours: u64,
        dry_run: bool,
    ) -> Result<HostGcReport> {
        Self::run_gc_audited_with_cache_dirs(storage, tmp_dir, max_age_hours, dry_run, None)
    }

    /// Audited host GC with optional build-cache root override (e.g. `Some(&[])` in benchmarks).
    pub fn run_gc_audited_with_cache_dirs(
        storage: &crate::storage::Storage,
        tmp_dir: &Path,
        max_age_hours: u64,
        dry_run: bool,
        cache_roots: Option<&[std::path::PathBuf]>,
    ) -> Result<HostGcReport> {
        let t0 = std::time::Instant::now();
        let rep = Self::run_gc_with_cache_dirs(tmp_dir, max_age_hours, dry_run, cache_roots)?;
        let sample_paths: Vec<&str> = rep.tmp_files.iter().take(20).map(|f| f.path.as_str()).collect();
        crate::audit::AuditLogger::record_best_effort(
            storage,
            crate::audit::AuditEventInput::out_of_agent(
                "governance_engine",
                "gc",
                "host_gc",
                if dry_run { "gc_dry_run" } else { "gc_apply" },
            )
            .with_target("dir", rep.tmp_dir_scanned.clone())
            .with_outcome(if dry_run { "dry_run" } else { "success" })
            .with_elapsed_us(t0.elapsed().as_micros() as i64)
            .with_delta(serde_json::json!({
                "candidate_files_count": rep.candidate_files_count,
                "candidate_bytes_reclaimed": rep.candidate_bytes_reclaimed,
                "deleted_files_count": rep.deleted_files_count,
                "deleted_bytes_reclaimed": rep.deleted_bytes_reclaimed,
                "sample_paths": sample_paths,
            })),
        );
        Ok(rep)
    }

    /// 只读巡检给定根目录下各子项目的冗余构建缓存（target/、node_modules/），去重并按体积降序返回建议
    pub fn scan_redundant_build_caches(roots: &[&Path]) -> Vec<BuildCacheCandidate> {
        let mut seen_caches = std::collections::HashSet::new();
        let mut results = Vec::new();
        for root in roots {
            if !root.exists() || !root.is_dir() {
                continue;
            }
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    let proj = entry.path();
                    if !proj.is_dir() {
                        continue;
                    }
                    for (sub_name, kind) in [("target", "rust_target"), ("node_modules", "node_modules")] {
                        let cache_dir = proj.join(sub_name);
                        if cache_dir.is_dir() {
                            let canonical =
                                fs::canonicalize(&cache_dir).unwrap_or_else(|_| cache_dir.clone());
                            if !seen_caches.insert(canonical) {
                                continue;
                            }
                            let bytes: u64 = WalkDir::new(&cache_dir)
                                .max_depth(6)
                                .into_iter()
                                .filter_map(|e| e.ok())
                                .filter_map(|e| e.metadata().ok())
                                .filter(|m| m.is_file())
                                .map(|m| m.len())
                                .sum();
                            results.push(BuildCacheCandidate {
                                path: cache_dir.to_string_lossy().to_string(),
                                kind: kind.to_string(),
                                size_mb: bytes / (1024 * 1024),
                            });
                        }
                    }
                }
            }
        }
        results.sort_by(|a, b| b.size_mb.cmp(&a.size_mb).then_with(|| a.path.cmp(&b.path)));
        results
    }

    /// 诊断宿主机孤儿/失控测试与 Worker 进程
    pub fn diagnose_orphan_processes() -> Vec<OrphanProcessCandidate> {
        let mut sys = System::new_with_specifics(
            RefreshKind::new().with_processes(ProcessRefreshKind::everything()),
        );
        sys.refresh_processes();

        let mut orphans = Vec::new();
        let agent_keywords = ["python", "node", "pytest", "cargo", "worker", "runner"];

        for (pid, proc_) in sys.processes() {
            let cmd_line = proc_.cmd().join(" ");
            let cmd_lower = cmd_line.to_lowercase();
            let proc_name = proc_.name().to_lowercase();

            // 仅审查 Agent 相关的脚本或构建测试进程
            let is_agent_process = agent_keywords.iter().any(|kw| {
                cmd_lower.contains(kw) || proc_name.contains(kw)
            });

            if !is_agent_process {
                continue;
            }

            // 孤儿判定: 父进程 PID 为 1 (已被 systemd/init 托管接管) 或父进程已不存在
            let parent_pid_opt = proc_.parent();
            let is_orphan = match parent_pid_opt {
                None => true,
                Some(ppid) => ppid.as_u32() == 1,
            };

            // 运行时间超过 3 小时 (10800s) 的孤儿 Worker
            let run_time_secs = proc_.run_time();
            if is_orphan && run_time_secs > 10800 {
                let memory_mb = proc_.memory() / (1024 * 1024);
                let redacted_cmd = crate::scanner::metadata::SecretRedactor::redact(&cmd_line);
                orphans.push(OrphanProcessCandidate {
                    pid: pid.as_u32(),
                    name: proc_.name().to_string(),
                    command: redacted_cmd,
                    memory_mb,
                    running_secs: run_time_secs,
                    reason: "父进程已退出(PPID=1)且长周期挂起无应答".to_string(),
                });
            }
        }

        orphans
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_gc_safety_check_blocks_dangerous_path() {
        let res = HostGarbageCollector::run_gc(Path::new("/root/new/work"), 24, true);
        assert!(res.is_err());
        let templates_res = HostGarbageCollector::run_gc(Path::new("/etc/templates"), 24, true);
        assert!(templates_res.is_err(), "/etc/templates 绝不能被 contains('temp') 放行");
        let traversal_res = HostGarbageCollector::run_gc(Path::new("/tmp/../etc"), 24, true);
        assert!(traversal_res.is_err(), "包含 '..' 的路径必须被安全红线拦截");
    }

    #[test]
    fn test_gc_tmp_files_dry_run_and_cleanup() -> Result<()> {
        let dir = tempdir()?;
        let tmp_sub = dir.path().join("tmp_test_area");
        fs::create_dir_all(&tmp_sub)?;

        let old_file = tmp_sub.join("expired_data.log");
        let fresh_file = tmp_sub.join("fresh_data.log");

        fs::write(&old_file, "old log content to be cleaned")?;
        fs::write(&fresh_file, "fresh log content")?;

        // 1. Dry run 测试 (0 小时判定为超期)
        let rep_dry = HostGarbageCollector::run_gc(&tmp_sub, 0, true)?;
        assert_eq!(rep_dry.candidate_files_count, 2);
        assert_eq!(rep_dry.deleted_files_count, 0);
        assert!(old_file.exists());
        assert!(fresh_file.exists());

        // 2. Real run 测试
        let rep_real = HostGarbageCollector::run_gc(&tmp_sub, 0, false)?;
        assert_eq!(rep_real.deleted_files_count, 2);
        assert!(!old_file.exists());
        assert!(!fresh_file.exists());

        Ok(())
    }

    #[test]
    fn test_gc_allows_nonexistent_managed_subdir_under_os_temp_dir() -> Result<()> {
        let subdir = std::env::temp_dir().join(format!(
            "agent-body-gc-nonexistent-{}",
            uuid::Uuid::new_v4()
        ));
        assert!(!subdir.exists());

        let rep = HostGarbageCollector::run_gc(&subdir, 72, true)?;
        assert_eq!(rep.candidate_files_count, 0);

        let nested = subdir.join("nested");
        let rep_nested = HostGarbageCollector::run_gc(&nested, 72, true)?;
        assert_eq!(rep_nested.candidate_files_count, 0);

        let root_res = HostGarbageCollector::run_gc(&std::env::temp_dir(), 72, true);
        assert!(root_res.is_err(), "系统全局临时根目录必须继续被安全红线拦截");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn test_gc_hook_state_dirs_7d_dry_run_and_apply() -> Result<()> {
        let dir = tempdir()?;
        let state_root = dir.path().join("tmp_state_root");
        for sub in HOOK_STATE_SUBDIRS {
            fs::create_dir_all(state_root.join(sub))?;
            fs::write(state_root.join(sub).join("state.json"), "{\"ok\":true}")?;
        }
        // Prepare undo_checkpoints with one expired entry + blob and one fresh entry + blob
        let blobs = state_root.join("undo_checkpoints").join("blobs");
        fs::create_dir_all(&blobs)?;
        let old_sha = "11111111";
        let fresh_sha = "22222222";
        fs::write(blobs.join(format!("{old_sha}.blob")), b"old-content")?;
        fs::write(blobs.join(format!("{fresh_sha}.blob")), b"fresh-content")?;
        let now = SystemTime::now();
        let now_epoch = now.duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let old_epoch = now_epoch - (8 * 24 * 3600);
        let entries = vec![
            crate::hooks::undo_checkpoint::UndoSnapshotEntry {
                snapshot_id: "old-1".into(),
                created_at_epoch: old_epoch,
                created_at_ms: old_epoch * 1000,
                session_id: "s1".into(),
                tool_name: "edit_file".into(),
                file_path: "/tmp/a.rs".into(),
                blob_sha256: old_sha.into(),
                size_bytes: 11,
                existed_before: true,
                group_id: None,
            },
            crate::hooks::undo_checkpoint::UndoSnapshotEntry {
                snapshot_id: "fresh-1".into(),
                created_at_epoch: now_epoch - 60,
                created_at_ms: (now_epoch - 60) * 1000,
                session_id: "s1".into(),
                tool_name: "edit_file".into(),
                file_path: "/tmp/b.rs".into(),
                blob_sha256: fresh_sha.into(),
                size_bytes: 13,
                existed_before: true,
                group_id: None,
            },
        ];
        fs::write(
            state_root.join("undo_checkpoints").join("index.json"),
            serde_json::to_vec(&entries)?,
        )?;

        // Simulate 8 days elapsed using deterministic future clock (zero sleep)
        let eight_days_later = now + Duration::from_secs(8 * 24 * 3600);
        // Set fresh entry close to eight_days_later so it remains live
        let mut adjusted = entries;
        let future_epoch = eight_days_later.duration_since(UNIX_EPOCH)?.as_secs() as i64;
        adjusted[1].created_at_epoch = future_epoch - 60;
        fs::write(
            state_root.join("undo_checkpoints").join("index.json"),
            serde_json::to_vec(&adjusted)?,
        )?;

        let dry = HostGarbageCollector::gc_hook_state_dirs_at(
            &state_root,
            DEFAULT_STATE_DIR_MAX_AGE_HOURS,
            true,
            eight_days_later,
        )?;
        assert_eq!(dry.dirs_scanned.len(), 7);
        assert!(dry.candidate_files_count >= 7);
        assert_eq!(dry.deleted_files_count, 0);
        assert_eq!(dry.pruned_undo_entries, 1);
        assert!(blobs.join(format!("{old_sha}.blob")).exists());

        let applied = HostGarbageCollector::gc_hook_state_dirs_at(
            &state_root,
            DEFAULT_STATE_DIR_MAX_AGE_HOURS,
            false,
            eight_days_later,
        )?;
        assert!(applied.deleted_files_count >= 7);
        assert!(!blobs.join(format!("{old_sha}.blob")).exists());
        assert!(blobs.join(format!("{fresh_sha}.blob")).exists());
        let after_raw = fs::read_to_string(state_root.join("undo_checkpoints").join("index.json"))?;
        let after_entries: Vec<crate::hooks::undo_checkpoint::UndoSnapshotEntry> =
            serde_json::from_str(&after_raw)?;
        assert_eq!(after_entries.len(), 1);
        assert_eq!(after_entries[0].snapshot_id, "fresh-1");
        Ok(())
    }

    #[test]
    fn test_gc_blocks_nonexistent_subdir_under_symlink_escape() -> Result<()> {
        let dir = tempdir()?;
        let esc_etc = dir.path().join("esc_etc");
        std::os::unix::fs::symlink("/etc", &esc_etc)?;
        let res_etc = HostGarbageCollector::run_gc(&esc_etc.join("nonexistent_sub"), 24, true);
        assert!(
            res_etc.is_err(),
            "指向 /etc 的符号链接下不存在子目录必须被安全红线拦截"
        );

        let dangling_esc = dir.path().join("dangling_esc");
        std::os::unix::fs::symlink("/etc/definitely_nonexistent_gc_target_xyz", &dangling_esc)?;
        let res_dangling = HostGarbageCollector::run_gc(&dangling_esc.join("child"), 24, true);
        assert!(
            res_dangling.is_err(),
            "失效符号链接祖先下的子目录必须被安全红线拦截"
        );
        Ok(())
    }
}
