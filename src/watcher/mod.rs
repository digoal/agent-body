pub mod drift_conflict;
pub mod handler;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;
use std::time::Duration;
use anyhow::{Context, Result};
use notify::{Config as NotifyConfig, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChangeKind {
    Created,
    Modified,
    Deleted,
}

#[derive(Debug, Clone)]
pub struct FileChangeEvent {
    pub path: PathBuf,
    pub kind: FileChangeKind,
}

struct WatcherState {
    watcher: RecommendedWatcher,
    watched_dirs: HashSet<PathBuf>,
}

pub struct FileWatcher {
    state: std::sync::Mutex<WatcherState>,
    rx: Receiver<notify::Result<Event>>,
    ignore_patterns: Vec<String>,
    rescan_dirty: Arc<AtomicBool>,
    dropped_events: Arc<AtomicU64>,
    watch_cap_hit: bool,
    watched_dir_count: usize,
    top_subtrees: Vec<(PathBuf, usize)>,
}

const MAX_WATCHED_DIRS: usize = 4096;
const WATCH_EVENT_QUEUE_CAP: usize = 4096;

impl FileWatcher {
    /// 创建文件监听器并绑定待监听目录（使用配置中的 `assets.ignore_patterns` 剪枝黑名单目录）
    pub fn new(watch_paths: &[PathBuf]) -> Result<Self> {
        let cfg = crate::config::Config::load_effective_or_default();
        Self::with_ignore_patterns(watch_paths, &cfg.assets.ignore_patterns)
    }

    /// 创建带显式忽略模式列表的文件监听器
    pub fn with_ignore_patterns(watch_paths: &[PathBuf], ignore_patterns: &[String]) -> Result<Self> {
        Self::with_ignore_patterns_and_cap(watch_paths, ignore_patterns, MAX_WATCHED_DIRS)
    }

    fn with_ignore_patterns_and_cap(
        watch_paths: &[PathBuf],
        ignore_patterns: &[String],
        max_dirs: usize,
    ) -> Result<Self> {
        let (tx, rx) = sync_channel(WATCH_EVENT_QUEUE_CAP);
        let rescan_dirty = Arc::new(AtomicBool::new(false));
        let dropped_events = Arc::new(AtomicU64::new(0));
        let dirty_cb = Arc::clone(&rescan_dirty);
        let dropped_cb = Arc::clone(&dropped_events);
        let event_handler = move |res: notify::Result<Event>| {
            if let Err(std::sync::mpsc::TrySendError::Full(_)) = tx.try_send(res) {
                dropped_cb.fetch_add(1, Ordering::Relaxed);
                dirty_cb.store(true, Ordering::Release);
                eprintln!("[Watcher][WARN] 事件队列已满，已标记 rescan_dirty 等待补偿重扫");
            }
        };

        let mut watcher = RecommendedWatcher::new(event_handler, NotifyConfig::default().with_poll_interval(Duration::from_millis(500)))
            .context("创建 inotify Watcher 失败")?;

        let mut watched_dirs = HashSet::new();
        let (watch_cap_hit, watched_dir_count, top_subtrees) = watch_initial_paths(
            &mut watcher,
            &mut watched_dirs,
            watch_paths,
            ignore_patterns,
            max_dirs,
        )?;

        Ok(Self {
            state: std::sync::Mutex::new(WatcherState {
                watcher,
                watched_dirs,
            }),
            rx,
            ignore_patterns: ignore_patterns.to_vec(),
            rescan_dirty,
            dropped_events,
            watch_cap_hit,
            watched_dir_count,
            top_subtrees,
        })
    }

    /// 返回启动初始化时是否因达到监听目录上限而截断了部分子目录
    pub fn watch_cap_hit(&self) -> bool {
        self.watch_cap_hit
    }

    /// 返回启动初始化实际挂载监听的目录总数
    pub fn watched_dir_count(&self) -> usize {
        self.watched_dir_count
    }

    /// 返回占用监听配额最多的 Top-N 一级子树 `(path, dir_count)`（按降序排列）
    pub fn top_watched_subtrees(&self, limit: usize) -> Vec<(PathBuf, usize)> {
        self.top_subtrees.iter().take(limit).cloned().collect()
    }

    /// 消费并重置脏重扫标记（队列溢出或监听目录触顶时置位）
    pub fn take_rescan_dirty(&self) -> bool {
        self.rescan_dirty.swap(false, Ordering::AcqRel)
    }

    /// 返回累计因队列满丢弃的事件数量
    pub fn dropped_events_count(&self) -> u64 {
        self.dropped_events.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn mark_rescan_dirty_for_test(&self) {
        self.rescan_dirty.store(true, Ordering::Release);
    }

    /// 尝试拉取一组防抖后的变更事件 (非阻塞)
    pub fn poll_events(&self) -> Vec<FileChangeEvent> {
        let _wait = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoInotifyPoll);
        let mut events = Vec::new();

        while let Ok(res) = self.rx.try_recv() {
            if let Ok(event) = res {
                let kind = match event.kind {
                    EventKind::Create(_) => FileChangeKind::Created,
                    EventKind::Modify(_) => FileChangeKind::Modified,
                    EventKind::Remove(_) => FileChangeKind::Deleted,
                    _ => continue,
                };

                for path in event.paths {
                    // 忽略隐藏文件、临时交换文件、黑名单及配置 ignore_patterns
                    if should_ignore_path_with(&path, &self.ignore_patterns) {
                        continue;
                    }
                    // 若新出现非黑名单子目录（Created 或 macOS FSEvents 合并/原子改名导致的未监听 Modified），动态补挂非递归监听并补偿扫描竞争窗口内已落盘的子文件；目录删除时卸载监听句柄
                    if path.is_dir() && matches!(kind, FileChangeKind::Created | FileChangeKind::Modified) {
                        let mut should_attach = kind == FileChangeKind::Created;
                        if let Ok(mut st) = self.state.lock() {
                            if !should_attach {
                                should_attach = !st.watched_dirs.contains(&normalize_watch_key(&path));
                            }
                            if should_attach {
                                let WatcherState { watcher, watched_dirs } = &mut *st;
                                match watch_dir_pruned(watcher, watched_dirs, &path, &self.ignore_patterns, 256) {
                                    Ok((_, true)) => {
                                        self.rescan_dirty.store(true, Ordering::Release);
                                    }
                                    Ok((_, false)) => {}
                                    Err(e) => {
                                        eprintln!("[Watcher][WARN] 动态补挂子目录监听失败 ({:?}): {}", path, e);
                                    }
                                }
                            }
                        }
                        if should_attach {
                            for child in collect_created_children(&path, &self.ignore_patterns, 512) {
                                events.push(FileChangeEvent {
                                    path: child,
                                    kind: FileChangeKind::Created,
                                });
                            }
                        }
                    } else if kind == FileChangeKind::Deleted {
                        if let Ok(mut st) = self.state.lock() {
                            st.watched_dirs.remove(&normalize_watch_key(&path));
                            st.watched_dirs.remove(&path);
                            if let Err(e) = st.watcher.unwatch(&path) {
                                if !matches!(e.kind, notify::ErrorKind::WatchNotFound) {
                                    eprintln!("[Watcher][WARN] 取消目录监听失败 ({:?}): {}", path, e);
                                }
                            }
                        }
                    }
                    events.push(FileChangeEvent { path, kind: kind.clone() });
                }
            }
        }

        // 简易防抖: 同一路径保留最新事件
        dedup_events(events)
    }
}

fn collect_created_children(dir: &Path, ignore_patterns: &[String], max_files: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if should_ignore_path_with(&p, ignore_patterns) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if out.len() < max_files {
                out.push(p);
            } else {
                return out;
            }
        }
    }
    out
}

fn is_ignored_dir_with(path: &Path, name: &str, ignore_patterns: &[String]) -> bool {
    matches!(
        name,
        "target"
            | ".git"
            | ".agent-body"
            | ".state"
            | "__pycache__"
            | ".codegraph"
            | ".venv"
            | "venv"
            | "node_modules"
            | ".cache"
            | "site-packages"
            | "dist-packages"
            | "dist"
            | "build"
            | ".next"
            | ".nuxt"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".tox"
            | ".cargo"
            | ".npm"
            | ".yarn"
            | "pg_wal"
            | "pg_xact"
            | "pg_stat"
            | "pg_subtrans"
            | "pg_multixact"
    ) || name.ends_with("_wheel_extract")
        || name.ends_with(".whl.extract")
        || crate::scanner::importance::is_python_venv_dir(path)
        || ignore_patterns
            .iter()
            .any(|pat| crate::scanner::importance::path_matches_ignore_pattern(path, pat))
}

fn normalize_watch_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn format_top_subtrees(top: &[(PathBuf, usize)], limit: usize) -> String {
    top.iter()
        .take(limit)
        .map(|(p, c)| format!("{}={}", p.display(), c))
        .collect::<Vec<_>>()
        .join(", ")
}

fn subtree_bucket(root: &Path, dir: &Path) -> PathBuf {
    let Ok(rel) = dir.strip_prefix(root) else {
        return root.to_path_buf();
    };
    match rel.components().next() {
        Some(first) => root.join(first.as_os_str()),
        None => root.to_path_buf(),
    }
}

type WatchInitialStats = (bool, usize, Vec<(PathBuf, usize)>);

fn watch_initial_paths(
    watcher: &mut RecommendedWatcher,
    watched_dirs: &mut HashSet<PathBuf>,
    watch_paths: &[PathBuf],
    ignore_patterns: &[String],
    max_dirs: usize,
) -> Result<WatchInitialStats> {
    let mut watched_count = 0usize;
    let mut watch_cap_hit = false;
    let mut counts: HashMap<PathBuf, usize> = HashMap::new();
    for p in watch_paths {
        if !p.exists() {
            continue;
        }
        if watched_count >= max_dirs {
            watch_cap_hit = true;
            break;
        }
        let (added, hit_cap) = watch_dir_pruned_counted(
            watcher,
            watched_dirs,
            p,
            ignore_patterns,
            max_dirs - watched_count,
            Some(&mut counts),
            max_dirs,
        )?;
        watched_count += added;
        if hit_cap {
            watch_cap_hit = true;
        }
    }
    let mut top_subtrees: Vec<(PathBuf, usize)> = counts.into_iter().collect();
    top_subtrees.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top_subtrees.truncate(10);
    if watch_cap_hit && !top_subtrees.is_empty() {
        eprintln!(
            "[Watcher][WARN] 监听配额 Top5 子树占用: {}",
            format_top_subtrees(&top_subtrees, 5)
        );
    }
    Ok((watch_cap_hit, watched_count, top_subtrees))
}

fn watch_dir_pruned(
    watcher: &mut RecommendedWatcher,
    watched_dirs: &mut HashSet<PathBuf>,
    root: &Path,
    ignore_patterns: &[String],
    budget: usize,
) -> Result<(usize, bool)> {
    watch_dir_pruned_counted(
        watcher,
        watched_dirs,
        root,
        ignore_patterns,
        budget,
        None,
        MAX_WATCHED_DIRS,
    )
}

fn watch_dir_pruned_counted(
    watcher: &mut RecommendedWatcher,
    watched_dirs: &mut HashSet<PathBuf>,
    root: &Path,
    ignore_patterns: &[String],
    budget: usize,
    mut subtree_counts: Option<&mut HashMap<PathBuf, usize>>,
    cap_label: usize,
) -> Result<(usize, bool)> {
    let mut watched = 0usize;
    let mut hit_cap = false;
    let mut queue = VecDeque::new();
    queue.push_back(root.to_path_buf());
    while let Some(dir) = queue.pop_front() {
        if watched >= budget {
            hit_cap = true;
            eprintln!(
                "[Watcher][WARN] 达到监听目录上限 ({})，已截断后续子目录（超出部分由周期性巡检覆盖）",
                cap_label
            );
            break;
        }
        if let Some(name) = dir.file_name().and_then(|s| s.to_str()) {
            if is_ignored_dir_with(&dir, name, ignore_patterns) {
                continue;
            }
        }
        if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
            eprintln!("[Watcher][WARN] 监听目录失败 ({:?}): {}", dir, e);
        } else {
            watched_dirs.insert(normalize_watch_key(&dir));
            watched += 1;
            if let Some(ref mut map) = subtree_counts {
                let bucket = subtree_bucket(root, &dir);
                *map.entry(bucket).or_insert(0) += 1;
            }
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() && !p.is_symlink() {
                    if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                        if !is_ignored_dir_with(&p, name, ignore_patterns) {
                            queue.push_back(p);
                        }
                    }
                }
            }
        }
    }
    Ok((watched, hit_cap))
}

fn should_ignore_path_with(path: &Path, ignore_patterns: &[String]) -> bool {
    let s = path.to_string_lossy();
    if s.ends_with('~')
        || s.ends_with(".tmp")
        || s.ends_with(".swp")
        || s.ends_with(".swx")
        || s.ends_with(".swo")
        || s.ends_with(".log")
        || s.ends_with(".pyc")
        || s.ends_with(".pyo")
    {
        return true;
    }
    if s.contains("/target/")
        || s.contains("/.git/")
        || s.contains("/.agent-body/")
        || s.contains("/.state/")
        || s.contains("/__pycache__/")
        || s.contains("/.codegraph/")
        || s.contains("/.venv/")
        || s.contains("/node_modules/")
    {
        return true;
    }
    ignore_patterns
        .iter()
        .any(|pat| crate::scanner::importance::path_matches_ignore_pattern(path, pat))
}

fn dedup_events(events: Vec<FileChangeEvent>) -> Vec<FileChangeEvent> {
    use std::collections::HashMap;
    let mut map = HashMap::new();
    for e in events {
        map.insert(e.path.clone(), e);
    }
    map.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use std::fs::File;
    use std::io::Write;
    use std::thread::sleep;

    #[test]
    fn test_file_watcher_create() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().canonicalize().unwrap_or_else(|_| dir.path().to_path_buf());

        let watcher = FileWatcher::new(std::slice::from_ref(&path)).expect("new watcher");

        // 创建一个文件触发事件
        let file_path = path.join("test_watch.txt");
        let mut f = File::create(&file_path).expect("create file");
        writeln!(f, "hello watcher").expect("write");
        drop(f);

        // 等待 inotify/FSEvents 事件捕获
        sleep(Duration::from_millis(800));

        let events = watcher.poll_events();
        assert!(!events.is_empty(), "必须能捕获到文件创建/修改事件");
        assert!(events.iter().any(|e| {
            let ev_p = e.path.canonicalize().unwrap_or_else(|_| e.path.clone());
            ev_p == file_path || e.path == file_path
        }));
    }

    #[test]
    fn test_watcher_rescan_dirty_flag_and_prune_cap() {
        let dir = tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("a")).unwrap();
        std::fs::create_dir_all(dir.path().join("b")).unwrap();
        std::fs::create_dir_all(dir.path().join("c")).unwrap();

        let (tx, _rx) = sync_channel(16);
        let mut raw_watcher = RecommendedWatcher::new(
            move |res| {
                let _ = tx.try_send(res);
            },
            NotifyConfig::default().with_poll_interval(Duration::from_millis(500)),
        )
        .expect("raw watcher");
        let mut watched_dirs = HashSet::new();
        let (watched, hit_cap) =
            watch_dir_pruned(&mut raw_watcher, &mut watched_dirs, dir.path(), &[], 2).unwrap();
        assert_eq!(watched, 2);
        assert!(hit_cap, "目录数量超过 budget 时必须标记 hit_cap");

        let watcher = FileWatcher::with_ignore_patterns(&[dir.path().to_path_buf()], &[]).unwrap();
        assert!(!watcher.watch_cap_hit());
        assert!(!watcher.take_rescan_dirty());
        watcher.mark_rescan_dirty_for_test();
        assert!(watcher.take_rescan_dirty(), "首次消费应返回 true");
        assert!(!watcher.take_rescan_dirty(), "二次消费应已清零");
        assert_eq!(watcher.dropped_events_count(), 0);
    }

    #[test]
    fn test_startup_watch_cap_sets_flag_without_rescan_dirty() {
        let dir = tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("a")).unwrap();
        std::fs::create_dir_all(dir.path().join("b")).unwrap();
        std::fs::create_dir_all(dir.path().join("c")).unwrap();

        let watcher =
            FileWatcher::with_ignore_patterns_and_cap(&[dir.path().to_path_buf()], &[], 2).unwrap();
        assert!(watcher.watch_cap_hit(), "启动触顶必须置位 watch_cap_hit");
        assert!(
            !watcher.take_rescan_dirty(),
            "启动触顶不得触发 rescan_dirty 补偿重扫风暴"
        );
        watcher.mark_rescan_dirty_for_test();
        assert!(watcher.take_rescan_dirty(), "运行时脏标记首次消费应返回 true");
        assert!(!watcher.take_rescan_dirty(), "运行时脏标记二次消费应已清零");
    }

    #[test]
    fn test_runtime_created_nested_subdir_child_is_captured() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path().canonicalize().unwrap_or_else(|_| dir.path().to_path_buf());
        let watcher = FileWatcher::with_ignore_patterns(std::slice::from_ref(&root), &[]).unwrap();
        #[cfg(target_os = "macos")]
        std::thread::sleep(Duration::from_millis(200));

        let nested = root.join("sub").join("deep");
        std::fs::create_dir_all(&nested).unwrap();
        let child = nested.join("app.py");
        std::fs::write(&child, "print('hello')\n").unwrap();

        let mut captured = false;
        let deadline = std::time::Instant::now() + Duration::from_millis(5000);
        while std::time::Instant::now() < deadline {
            let events = watcher.poll_events();
            if events.iter().any(|ev| {
                let ev_p = ev.path.canonicalize().unwrap_or_else(|_| ev.path.clone());
                ev_p == child || ev.path == child
            }) {
                captured = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(captured, "runtime-created nested child {} should be captured", child.display());
    }

    #[test]
    fn test_runtime_renamed_nested_subdir_child_is_captured() {
        let watched_root = tempdir().expect("watched tempdir");
        let root = watched_root
            .path()
            .canonicalize()
            .unwrap_or_else(|_| watched_root.path().to_path_buf());
        let staging_root = tempdir().expect("staging tempdir");
        let staging_dir = staging_root.path().join("moved_dir");
        std::fs::create_dir_all(staging_dir.join("deep")).unwrap();
        std::fs::write(staging_dir.join("deep").join("moved.py"), "print('moved')\n").unwrap();

        let watcher = FileWatcher::with_ignore_patterns(std::slice::from_ref(&root), &[]).unwrap();
        #[cfg(target_os = "macos")]
        std::thread::sleep(Duration::from_millis(200));

        let target_dir = root.join("moved_dir");
        std::fs::rename(&staging_dir, &target_dir).unwrap();
        let expected = target_dir.join("deep").join("moved.py");

        let mut captured = false;
        let deadline = std::time::Instant::now() + Duration::from_millis(5000);
        while std::time::Instant::now() < deadline {
            let events = watcher.poll_events();
            if events.iter().any(|ev| {
                let ev_p = ev.path.canonicalize().unwrap_or_else(|_| ev.path.clone());
                ev_p == expected || ev.path == expected
            }) {
                captured = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(captured, "renamed nested child {} should be captured", expected.display());
    }

    #[test]
    fn test_watcher_prunes_custom_venv_site_packages_wheel_and_pg_wal() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path().canonicalize().unwrap_or_else(|_| dir.path().to_path_buf());

        let venv = root.join("h2venv");
        std::fs::create_dir_all(venv.join("lib").join("site-packages").join("pkg")).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();

        std::fs::create_dir_all(root.join("pkg_wheel_extract").join("sub")).unwrap();
        std::fs::create_dir_all(root.join("pgdata").join("pg_wal").join("archive")).unwrap();
        std::fs::create_dir_all(root.join("real_proj").join("src")).unwrap();

        let watcher = FileWatcher::with_ignore_patterns(std::slice::from_ref(&root), &[]).unwrap();
        let st = watcher.state.lock().unwrap();
        assert!(st.watched_dirs.contains(&root));
        assert!(st.watched_dirs.contains(&root.join("real_proj")));
        assert!(st.watched_dirs.contains(&root.join("real_proj").join("src")));
        assert!(st.watched_dirs.contains(&root.join("pgdata")));
        assert!(
            !st.watched_dirs.contains(&venv),
            "custom pyvenv.cfg venv must be pruned"
        );
        assert!(
            !st.watched_dirs.contains(&root.join("pkg_wheel_extract")),
            "_wheel_extract dir must be pruned"
        );
        assert!(
            !st.watched_dirs.contains(&root.join("pgdata").join("pg_wal")),
            "pg_wal dir must be pruned"
        );
        drop(st);
        assert_eq!(watcher.watched_dir_count(), 4);
    }

    #[test]
    fn test_watcher_bfs_fairness_and_top_subtrees() {
        let dir = tempdir().expect("tempdir");
        let root = dir.path().canonicalize().unwrap_or_else(|_| dir.path().to_path_buf());

        // One deep tree under `deep_proj` + two shallow siblings `sib_a` and `sib_b`.
        let mut cur = root.join("deep_proj");
        for i in 0..6 {
            cur = cur.join(format!("lvl_{}", i));
            std::fs::create_dir_all(&cur).unwrap();
        }
        std::fs::create_dir_all(root.join("sib_a")).unwrap();
        std::fs::create_dir_all(root.join("sib_b")).unwrap();

        let watcher =
            FileWatcher::with_ignore_patterns_and_cap(std::slice::from_ref(&root), &[], 5).unwrap();
        assert!(watcher.watch_cap_hit());
        assert_eq!(watcher.watched_dir_count(), 5);
        let st = watcher.state.lock().unwrap();
        assert!(st.watched_dirs.contains(&root));
        assert!(st.watched_dirs.contains(&root.join("sib_a")), "BFS must watch shallow sibling sib_a");
        assert!(st.watched_dirs.contains(&root.join("sib_b")), "BFS must watch shallow sibling sib_b");
        assert!(st.watched_dirs.contains(&root.join("deep_proj")), "BFS must watch deep_proj root");
        drop(st);
        let top = watcher.top_watched_subtrees(5);
        assert!(!top.is_empty());
        assert_eq!(top.iter().map(|(_, c)| *c).sum::<usize>(), 5);
    }
}
