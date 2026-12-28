//! 跨大脑接力胶囊两阶段原子租约仲裁 (`claim / lease / confirm / release`)
//!
//! - 保持 `SessionStart` SQLite 严格只读（`body_checkpoints.status == "active"`，对齐 #37/#41）；
//! - 所有租约写入均在独立锁文件互斥下经“临时文件写完 + `rename` 原子发布”，消除 0 字节竞争与解析失败覆写脑裂；
//! - 默认租约有效期 15 分钟（`AGENT_BODY_CAPSULE_CLAIM_LEASE_SECS` 可配，封顶 24 小时），支持同会话续租与过期原子接管；
//! - 供 Hook (`session_context`) 与直接通道 (`ContinuityManager`: MCP / CLI / WebUI) 共享同一份租约事实源。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::storage::Storage;

/// 默认两阶段接力胶囊租约有效期（15 分钟）
pub const DEFAULT_CAPSULE_CLAIM_LEASE_SECS: i64 = 900;

const LOCK_MAX_RETRIES: u32 = 60;
const LOCK_RETRY_MILLIS: u64 = 2;

/// 接力胶囊租约记录（落盘于 `<data_dir>/tmp/ab_claim_cp_<id>.json`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapsuleClaimRecord {
    pub session_id: String,
    pub client: String,
    pub claimed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<String>,
}

/// 读取胶囊租约有效期（秒），默认 `900s`，允许范围为 `1..=86_400`。
pub fn capsule_claim_lease_secs() -> i64 {
    std::env::var("AGENT_BODY_CAPSULE_CLAIM_LEASE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&s| s > 0)
        .map(|s| s.clamp(1, 86_400))
        .unwrap_or(DEFAULT_CAPSULE_CLAIM_LEASE_SECS)
}

/// 将会话 ID 或胶囊 ID 清洗为安全文件名 token。
pub fn sanitize_capsule_fs_token(raw: &str) -> String {
    let safe_id: String = raw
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
    if safe_id.is_empty() {
        "default".to_string()
    } else {
        safe_id
    }
}

/// 计算指定数据目录下接力胶囊租约文件路径。
pub fn capsule_claim_path_in_dir(data_dir: &Path, checkpoint_id: &str) -> PathBuf {
    let safe_cp = sanitize_capsule_fs_token(checkpoint_id);
    data_dir
        .join("tmp")
        .join(format!("ab_claim_cp_{}.json", safe_cp))
}

fn capsule_claim_lock_path_in_dir(data_dir: &Path, checkpoint_id: &str) -> PathBuf {
    let safe_cp = sanitize_capsule_fs_token(checkpoint_id);
    data_dir
        .join("tmp")
        .join(format!("ab_claim_cp_{}.lock", safe_cp))
}

/// 从 `Storage` 推导对应的数据目录（SQLite `:memory:` 返回 `None`，绝不误触宿主 `~/.agent-body`）。
pub fn resolve_storage_data_dir(storage: &Storage) -> Option<PathBuf> {
    if let Some(sp) = storage.sqlite_provider() {
        let conn = sp.conn();
        let guard = conn.lock().ok()?;
        let path = guard.path()?;
        if path.is_empty() {
            return None;
        }
        return Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
    }
    Some(crate::config::Config::load_effective_or_default().data_dir)
}

/// 判断租约是否已过期（优先比较 `lease_expires_at`，兼容缺少该字段的历史租约记录）。
pub fn is_claim_expired(
    rec: &CapsuleClaimRecord,
    now: DateTime<Utc>,
    fallback_lease_secs: i64,
) -> bool {
    if let Some(ref exp_raw) = rec.lease_expires_at {
        if let Ok(exp_dt) = DateTime::parse_from_rfc3339(exp_raw) {
            return now >= exp_dt.with_timezone(&Utc);
        }
    }
    if let Ok(claimed_dt) = DateTime::parse_from_rfc3339(&rec.claimed_at) {
        return now
            .signed_duration_since(claimed_dt.with_timezone(&Utc))
            .num_seconds()
            >= fallback_lease_secs.max(1);
    }
    true
}

/// 无锁读取指定胶囊当前有效的未过期租约（原子 `rename` 发布确保读者不会读到半写入或 0 字节文件）。
pub fn inspect_active_claim_in_dir(
    data_dir: &Path,
    checkpoint_id: &str,
    now: DateTime<Utc>,
    fallback_lease_secs: i64,
) -> Option<CapsuleClaimRecord> {
    let path = capsule_claim_path_in_dir(data_dir, checkpoint_id);
    let raw = fs::read_to_string(path).ok()?;
    let rec = serde_json::from_str::<CapsuleClaimRecord>(&raw).ok()?;
    if is_claim_expired(&rec, now, fallback_lease_secs) {
        None
    } else {
        Some(rec)
    }
}

struct ClaimLockGuard(fs::File);

impl Drop for ClaimLockGuard {
    fn drop(&mut self) {
        if let Err(err) = self.0.unlock() {
            eprintln!("[CapsuleLease][WARN] 释放胶囊租约文件锁失败: {}", err);
        }
    }
}

fn acquire_claim_lock(lock_path: &Path) -> Option<ClaimLockGuard> {
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(lock_path).ok()?;
    for _ in 0..LOCK_MAX_RETRIES {
        match file.try_lock() {
            Ok(()) => return Some(ClaimLockGuard(file)),
            Err(std::fs::TryLockError::WouldBlock) => {
                thread::sleep(StdDuration::from_millis(LOCK_RETRY_MILLIS));
            }
            Err(std::fs::TryLockError::Error(_)) => return None,
        }
    }
    None
}

fn write_claim_atomic(
    tmp_dir: &Path,
    checkpoint_id: &str,
    claim_path: &Path,
    rec: &CapsuleClaimRecord,
) -> std::io::Result<()> {
    let safe_cp = sanitize_capsule_fs_token(checkpoint_id);
    let staging_path = tmp_dir.join(format!(
        ".ab_claim_stage_{}_{}.tmp",
        safe_cp,
        Uuid::new_v4().simple()
    ));
    let json_bytes = serde_json::to_vec(rec)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&staging_path)?;
        f.write_all(&json_bytes)?;
        f.flush()?;
        drop(f);
        fs::rename(&staging_path, claim_path)
    })();
    if write_res.is_err() {
        if let Err(rm_err) = fs::remove_file(&staging_path) {
            if rm_err.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[CapsuleLease][WARN] 清理暂存租约文件失败: {}", rm_err);
            }
        }
    }
    write_res
}

/// 原子认领或续租接力胶囊（两阶段 Phase 1: `claim / lease`）。
///
/// - 同 `session_id` 重入（如 `/clear`）自动续租；
/// - 若存在其他会话持有的未过期有效租约，返回 `Err(holder)`（fail-closed 防双大脑脑裂）；
/// - 锁获取超时亦按 fail-closed 返回占位持有者 `concurrent-claim-lock-busy`；
/// - 租约目录只读/不可创建时按既有 Hook 容错降级放行。
pub fn try_claim_capsule_in_dir(
    data_dir: &Path,
    checkpoint_id: &str,
    session_id: &str,
    client_name: &str,
    lease_secs: i64,
) -> std::result::Result<CapsuleClaimRecord, CapsuleClaimRecord> {
    let tmp_dir = data_dir.join("tmp");
    let now = Utc::now();
    let effective_lease = lease_secs.clamp(1, 86_400);
    let rec = CapsuleClaimRecord {
        session_id: session_id.to_string(),
        client: client_name.trim().to_string(),
        claimed_at: now.to_rfc3339(),
        lease_expires_at: Some((now + Duration::seconds(effective_lease)).to_rfc3339()),
    };

    if fs::create_dir_all(&tmp_dir).is_err() {
        return Ok(rec);
    }

    let lock_path = capsule_claim_lock_path_in_dir(data_dir, checkpoint_id);
    let Some(_guard) = acquire_claim_lock(&lock_path) else {
        return Err(CapsuleClaimRecord {
            session_id: "concurrent-claim-lock-busy".to_string(),
            client: "unknown".to_string(),
            claimed_at: now.to_rfc3339(),
            lease_expires_at: Some((now + Duration::seconds(1)).to_rfc3339()),
        });
    };

    let claim_path = capsule_claim_path_in_dir(data_dir, checkpoint_id);
    if claim_path.exists() {
        if let Ok(raw) = fs::read_to_string(&claim_path) {
            if let Ok(existing) = serde_json::from_str::<CapsuleClaimRecord>(&raw) {
                if existing.session_id != session_id
                    && !is_claim_expired(&existing, now, effective_lease)
                {
                    return Err(existing);
                }
            }
        }
    }

    if let Err(err) = write_claim_atomic(&tmp_dir, checkpoint_id, &claim_path, &rec) {
        eprintln!("[CapsuleLease][WARN] 原子写入胶囊租约失败: {}", err);
    }
    Ok(rec)
}

/// 释放接力胶囊租约（Phase 2: `confirm` 或空轮 `release`）；`force == false` 时仅允许持有者释放。
pub fn release_capsule_claim_in_dir(
    data_dir: &Path,
    checkpoint_id: &str,
    owner_session_id: Option<&str>,
    force: bool,
) {
    let claim_path = capsule_claim_path_in_dir(data_dir, checkpoint_id);
    if !claim_path.exists() {
        return;
    }
    let lock_path = capsule_claim_lock_path_in_dir(data_dir, checkpoint_id);
    let _guard = acquire_claim_lock(&lock_path);
    if !claim_path.exists() {
        return;
    }
    let may_remove = if force {
        true
    } else if let Some(owner) = owner_session_id {
        match fs::read_to_string(&claim_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<CapsuleClaimRecord>(&raw).ok())
        {
            Some(existing) => existing.session_id == owner,
            None => false,
        }
    } else {
        false
    };
    if may_remove {
        if let Err(err) = fs::remove_file(&claim_path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[CapsuleLease][WARN] 删除胶囊租约失败: {}", err);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use tempfile::tempdir;

    #[test]
    fn concurrent_16_threads_initial_claim_and_expiry_takeover_have_single_winner() {
        let dir = tempdir().unwrap();
        let data_dir = Arc::new(dir.path().to_path_buf());
        let barrier = Arc::new(Barrier::new(16));
        let handles: Vec<_> = (0..16)
            .map(|i| {
                let d = Arc::clone(&data_dir);
                let b = Arc::clone(&barrier);
                thread::spawn(move || {
                    let sid = format!("sess-{i}");
                    b.wait();
                    try_claim_capsule_in_dir(&d, "cp-race-1", &sid, "claude", 60)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let winners = results.iter().filter(|r| r.is_ok()).count();
        let losers = results.iter().filter(|r| r.is_err()).count();
        assert_eq!(winners, 1, "initial claim must have exactly 1 winner");
        assert_eq!(losers, 15, "initial claim must have 15 losers");

        let active = inspect_active_claim_in_dir(&data_dir, "cp-race-1", Utc::now(), 60)
            .expect("active claim must parse cleanly");
        assert!(active.lease_expires_at.is_some());

        // Write an already-expired lease record and contend again with 16 threads
        let expired = CapsuleClaimRecord {
            session_id: "sess-expired".to_string(),
            client: "agy".to_string(),
            claimed_at: (Utc::now() - Duration::seconds(120)).to_rfc3339(),
            lease_expires_at: Some((Utc::now() - Duration::seconds(10)).to_rfc3339()),
        };
        let claim_path = capsule_claim_path_in_dir(&data_dir, "cp-race-1");
        fs::write(&claim_path, serde_json::to_vec(&expired).unwrap()).unwrap();

        let barrier2 = Arc::new(Barrier::new(16));
        let handles2: Vec<_> = (0..16)
            .map(|i| {
                let d = Arc::clone(&data_dir);
                let b = Arc::clone(&barrier2);
                thread::spawn(move || {
                    let sid = format!("takeover-{i}");
                    b.wait();
                    try_claim_capsule_in_dir(&d, "cp-race-1", &sid, "codex", 60)
                })
            })
            .collect();
        let results2: Vec<_> = handles2.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(
            results2.iter().filter(|r| r.is_ok()).count(),
            1,
            "expired-lease takeover must have exactly 1 winner"
        );
        assert_eq!(results2.iter().filter(|r| r.is_err()).count(), 15);
    }

    #[test]
    fn same_session_renews_lease_and_non_owner_cannot_release() {
        let dir = tempdir().unwrap();
        let first = try_claim_capsule_in_dir(dir.path(), "cp-renew", "sess-a", "claude", 60)
            .expect("first claim");
        thread::sleep(StdDuration::from_millis(10));
        let renewed = try_claim_capsule_in_dir(dir.path(), "cp-renew", "sess-a", "claude", 60)
            .expect("same-session renewal");
        assert_eq!(renewed.session_id, "sess-a");
        assert_ne!(first.lease_expires_at, renewed.lease_expires_at);

        // Non-owner release must be ignored
        release_capsule_claim_in_dir(dir.path(), "cp-renew", Some("sess-b"), false);
        assert!(inspect_active_claim_in_dir(dir.path(), "cp-renew", Utc::now(), 60).is_some());

        // Owner release removes lease
        release_capsule_claim_in_dir(dir.path(), "cp-renew", Some("sess-a"), false);
        assert!(inspect_active_claim_in_dir(dir.path(), "cp-renew", Utc::now(), 60).is_none());
    }

    #[test]
    fn cross_brain_two_phase_handoff_agy_to_claude_to_agy() {
        let tmp = tempdir().expect("tempdir");
        let db_path = tmp.path().join("body.db");
        let storage = Storage::open(&db_path).expect("open storage");

        // 1. AGY saves active continuity checkpoint
        let cp = crate::body::continuity::ContinuityManager::save_capsule(
            &storage,
            crate::body::continuity::ContinuityInput {
                from_brain: "antigravity".to_string(),
                session_id: "agy-sess-1".to_string(),
                goal_summary: "Complete Wave N2-B handoff verification".to_string(),
                active_files: vec!["src/body/capsule_lease.rs".to_string()],
                active_locks: vec![],
                verified_facts: vec!["v10 schema clean".to_string()],
                open_blockers: vec![],
                next_step_hint: "Run Claude bridge parity check".to_string(),
                token_budget: Some(300),
                workspace_root: Some(tmp.path().display().to_string()),
            },
        )
        .expect("save AGY capsule");

        let resolved_dir = resolve_storage_data_dir(&storage).expect("resolved data dir");
        assert_eq!(
            fs::canonicalize(&resolved_dir).expect("canonicalize resolved_dir"),
            fs::canonicalize(tmp.path()).expect("canonicalize tmp dir")
        );

        // 2. Claude claims the active capsule lease (Phase 1)
        let claude_claim = try_claim_capsule_in_dir(
            &resolved_dir,
            &cp.checkpoint_id,
            "claude-sess-2",
            "claude-code",
            120,
        )
        .expect("claude claims capsule");
        assert_eq!(claude_claim.client, "claude-code");

        // 3. Competing third brain (Codex) is denied while Claude's lease is live
        let codex_err = try_claim_capsule_in_dir(
            &resolved_dir,
            &cp.checkpoint_id,
            "codex-sess-3",
            "codex",
            120,
        )
        .expect_err("codex must be denied while claude holds lease");
        assert_eq!(codex_err.client, "claude-code");
        assert_eq!(codex_err.session_id, "claude-sess-2");

        // 4. Simulate lease expiry; AGY atomically takes over the lease and confirms/consumes checkpoint
        let expired = CapsuleClaimRecord {
            session_id: claude_claim.session_id,
            client: claude_claim.client,
            claimed_at: (Utc::now() - Duration::seconds(300)).to_rfc3339(),
            lease_expires_at: Some((Utc::now() - Duration::seconds(10)).to_rfc3339()),
        };
        let claim_path = capsule_claim_path_in_dir(&resolved_dir, &cp.checkpoint_id);
        fs::write(&claim_path, serde_json::to_vec(&expired).expect("json")).expect("write expired");

        let agy_takeover = try_claim_capsule_in_dir(
            &resolved_dir,
            &cp.checkpoint_id,
            "agy-sess-4",
            "antigravity",
            120,
        )
        .expect("AGY takes over expired lease");
        assert_eq!(agy_takeover.client, "antigravity");

        let resumed = crate::body::continuity::ContinuityManager::resume_for_brain_in_workspace(
            &storage,
            "antigravity",
            Some(&cp.checkpoint_id),
            None,
            Some(&tmp.path().display().to_string()),
        )
        .expect("resume checkpoint")
        .expect("checkpoint should be returned");
        assert_eq!(resumed.checkpoint.checkpoint_id, cp.checkpoint_id);
        release_capsule_claim_in_dir(&resolved_dir, &cp.checkpoint_id, Some("agy-sess-4"), false);
        assert!(inspect_active_claim_in_dir(&resolved_dir, &cp.checkpoint_id, Utc::now(), 120).is_none());

        // Subsequent active-only resume without explicit checkpoint_id must NOT re-inject consumed capsule
        let again = crate::body::continuity::ContinuityManager::resume_latest_in_workspace(
            &storage,
            "claude-code",
            None,
            Some(&tmp.path().display().to_string()),
        )
        .expect("query latest active");
        assert!(again.is_none(), "consumed capsule must not be re-injected");
    }
}
