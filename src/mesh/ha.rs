//! 多节点 HA 控制面租约协调器 (RFC 38 Wave 3)
//!
//! - 零新增 Cargo 依赖、零新增 SQLite 表、零新增 Storage SPI 方法。
//! - 租约后端优先级:
//!   1. 原子文件 CAS (`shared_lease_file`，使用 `O_CREAT|O_EXCL` 锁文件 + 临时文件 + fsync + `rename`)；
//!   2. Storage `coordination_locks` 回退（`resource_type = "cluster_lease"`，覆盖 SQLite / DuckDB / PostgreSQL）。
//! - 单调 `fencing_epoch`: 每次新节点当选时递增；旧 Leader 写请求通过 `verify_leader_fence()` 立即拦截返回 `409 Conflict`。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::HaConfig;
use crate::storage::{CoordinationLock, LockSessionScope, StorageProvider};
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

// ─────────────────────────── 全局原子 Prometheus 指标 ───────────────────────────

static METRIC_CLUSTER_ROLE: AtomicI64 = AtomicI64::new(2); // 0=Follower, 1=Leader, 2=Standalone
static METRIC_FENCING_EPOCH: AtomicU64 = AtomicU64::new(0);
static METRIC_FORWARD_FORWARDED: AtomicU64 = AtomicU64::new(0);
static METRIC_FORWARD_REJECTED: AtomicU64 = AtomicU64::new(0);
static METRIC_FORWARD_FAILED: AtomicU64 = AtomicU64::new(0);

pub fn record_cluster_state_metrics(role: ClusterRole, fencing_epoch: u64) {
    METRIC_CLUSTER_ROLE.store(role.gauge_value(), Ordering::Relaxed);
    METRIC_FENCING_EPOCH.store(fencing_epoch, Ordering::Relaxed);
}

pub fn record_write_forward_metric(outcome: &str) {
    match outcome {
        "forwarded" => {
            METRIC_FORWARD_FORWARDED.fetch_add(1, Ordering::Relaxed);
        }
        "rejected" => {
            METRIC_FORWARD_REJECTED.fetch_add(1, Ordering::Relaxed);
        }
        _ => {
            METRIC_FORWARD_FAILED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// 读取 HA Prometheus 指标快照 `(role_gauge, fencing_epoch, forward_counts)`
pub fn ha_metrics_snapshot() -> (i64, u64, [(&'static str, u64); 3]) {
    (
        METRIC_CLUSTER_ROLE.load(Ordering::Relaxed),
        METRIC_FENCING_EPOCH.load(Ordering::Relaxed),
        [
            ("forwarded", METRIC_FORWARD_FORWARDED.load(Ordering::Relaxed)),
            ("rejected", METRIC_FORWARD_REJECTED.load(Ordering::Relaxed)),
            ("failed", METRIC_FORWARD_FAILED.load(Ordering::Relaxed)),
        ],
    )
}

// ─────────────────────────── 数据模型 ───────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClusterRole {
    Standalone,
    Leader,
    Follower,
}

impl ClusterRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClusterRole::Standalone => "standalone",
            ClusterRole::Leader => "leader",
            ClusterRole::Follower => "follower",
        }
    }

    /// Prometheus gauge 编码: `0` = Follower, `1` = Leader, `2` = Standalone
    pub fn gauge_value(&self) -> i64 {
        match self {
            ClusterRole::Follower => 0,
            ClusterRole::Leader => 1,
            ClusterRole::Standalone => 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClusterLeaseRecord {
    pub cluster_id: String,
    pub leader_id: String,
    pub advertise_url: String,
    pub fencing_epoch: u64,
    pub acquired_at_ms: i64,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterStatusSnapshot {
    pub node_id: String,
    pub cluster_id: String,
    pub role: ClusterRole,
    pub fencing_epoch: u64,
    pub leader_id: String,
    pub leader_url: String,
    pub lease_expires_at_ms: i64,
    pub backend: String,
}

const LEASE_LOCK_RESOURCE_TYPE: &str = "cluster_lease";
const LOCK_STALE_MS: u64 = 5_000;
const LOCK_RETRY_TIMEOUT_MS: u64 = 3_000;
pub const HEADER_HA_FORWARDED: &str = "X-Body-Ha-Forwarded";
pub const HEADER_FORWARDED_TO: &str = "X-Body-Forwarded-To";
pub const HEADER_CLUSTER_ROLE: &str = "X-Body-Cluster-Role";
pub const HEADER_FENCING_EPOCH: &str = "X-Body-Fencing-Epoch";

#[derive(Debug, Clone)]
struct CachedState {
    role: ClusterRole,
    fencing_epoch: u64,
    leader_id: String,
    leader_url: String,
    lease_expires_at_ms: i64,
    cooldown_until_ms: i64,
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn sanitize_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(anyhow!("leader advertise_url is empty"));
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(anyhow!("leader advertise_url contains CRLF"));
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(anyhow!("leader advertise_url must start with http:// or https://"));
    }
    Ok(trimmed.to_string())
}

// ─────────────────────────── 文件锁 RAII Guard ───────────────────────────

struct FileLockGuard {
    lock_path: PathBuf,
}

impl FileLockGuard {
    fn acquire(lease_path: &Path) -> Result<Self> {
        if let Some(parent) = lease_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("create lease dir {}", parent.display()))?;
            }
        }
        let lock_path = lease_path.with_extension("lock");
        let deadline = Instant::now() + Duration::from_millis(LOCK_RETRY_TIMEOUT_MS);

        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut f) => {
                    let stamp = format!("{}:{}", std::process::id(), now_ms());
                    if let Err(e) = f.write_all(stamp.as_bytes()) {
                        if let Err(rm_err) = fs::remove_file(&lock_path) {
                            eprintln!("[HA][WARN] remove lock after write error failed: {rm_err}");
                        }
                        return Err(e.into());
                    }
                    return Ok(Self { lock_path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = fs::metadata(&lock_path) {
                        if let Ok(modified) = meta.modified() {
                            if modified.elapsed().unwrap_or_default()
                                > Duration::from_millis(LOCK_STALE_MS)
                            {
                                if let Err(rm_err) = fs::remove_file(&lock_path) {
                                    if rm_err.kind() != std::io::ErrorKind::NotFound {
                                        eprintln!("[HA][WARN] stale lock cleanup failed: {rm_err}");
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err(anyhow!(
                            "timed out acquiring lease file lock {}",
                            lock_path.display()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.lock_path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[HA][WARN] release lease lock failed: {e}");
            }
        }
    }
}

fn read_lease_file(path: &Path) -> Result<Option<ClusterLeaseRecord>> {
    match File::open(path) {
        Ok(mut f) => {
            let mut buf = String::new();
            f.read_to_string(&mut buf)?;
            if buf.trim().is_empty() {
                return Ok(None);
            }
            let rec: ClusterLeaseRecord = serde_json::from_str(&buf)
                .with_context(|| format!("parse lease file {}", path.display()))?;
            Ok(Some(rec))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write_lease_file_atomic(path: &Path, rec: &ClusterLeaseRecord) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("lease"),
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = parent.join(tmp_name);
    let payload = serde_json::to_vec(rec)?;
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        f.write_all(&payload)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, path).with_context(|| {
        format!(
            "atomic rename {} -> {}",
            tmp_path.display(),
            path.display()
        )
    })?;
    Ok(())
}

// ─────────────────────────── HaCoordinator ───────────────────────────

pub struct HaCoordinator {
    config: HaConfig,
    node_id: String,
    storage: Arc<dyn StorageProvider>,
    lease_file: Option<PathBuf>,
    state: RwLock<CachedState>,
    http_client: reqwest::Client,
}

impl HaCoordinator {
    pub fn new(config: HaConfig, node_id: String, storage: Arc<dyn StorageProvider>) -> Self {
        let lease_file = if config.shared_lease_file.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(config.shared_lease_file.trim()))
        };
        let initial_role = if config.enabled {
            ClusterRole::Follower
        } else {
            ClusterRole::Standalone
        };
        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_millis(5_000))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let state = CachedState {
            role: initial_role,
            fencing_epoch: 0,
            leader_id: if config.enabled {
                String::new()
            } else {
                node_id.clone()
            },
            leader_url: if config.enabled {
                String::new()
            } else {
                config.advertise_url.clone()
            },
            lease_expires_at_ms: 0,
            cooldown_until_ms: 0,
        };

        Self {
            config,
            node_id,
            storage,
            lease_file,
            state: RwLock::new(state),
            http_client,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn config(&self) -> &HaConfig {
        &self.config
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    pub fn backend_name(&self) -> &'static str {
        if !self.config.enabled {
            "standalone"
        } else if self.lease_file.is_some() {
            "file_cas"
        } else {
            "storage_lease"
        }
    }

    fn read_cached(&self) -> CachedState {
        self.state
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    fn write_cached(&self, next: CachedState) -> ClusterStatusSnapshot {
        record_cluster_state_metrics(next.role, next.fencing_epoch);
        let snap = ClusterStatusSnapshot {
            node_id: self.node_id.clone(),
            cluster_id: self.config.cluster_id.clone(),
            role: next.role,
            fencing_epoch: next.fencing_epoch,
            leader_id: next.leader_id.clone(),
            leader_url: next.leader_url.clone(),
            lease_expires_at_ms: next.lease_expires_at_ms,
            backend: self.backend_name().to_string(),
        };
        match self.state.write() {
            Ok(mut g) => *g = next,
            Err(e) => *e.into_inner() = next,
        }
        snap
    }

    pub fn status_snapshot(&self) -> ClusterStatusSnapshot {
        let cur = self.read_cached();
        ClusterStatusSnapshot {
            node_id: self.node_id.clone(),
            cluster_id: self.config.cluster_id.clone(),
            role: cur.role,
            fencing_epoch: cur.fencing_epoch,
            leader_id: cur.leader_id,
            leader_url: cur.leader_url,
            lease_expires_at_ms: cur.lease_expires_at_ms,
            backend: self.backend_name().to_string(),
        }
    }

    fn ttl_ms(&self) -> i64 {
        self.config.lease_ttl_secs.max(1).saturating_mul(1_000) as i64
    }

    fn read_lease_from_storage(&self) -> Result<Option<ClusterLeaseRecord>> {
        let lock = self
            .storage
            .get_coordination_lock(LEASE_LOCK_RESOURCE_TYPE, &self.config.cluster_id)?;
        let Some(lock) = lock else {
            return Ok(None);
        };
        let Some(meta) = lock.metadata else {
            return Ok(None);
        };
        let rec: ClusterLeaseRecord = serde_json::from_value(meta)?;
        Ok(Some(rec))
    }

    fn write_lease_to_storage(&self, rec: &ClusterLeaseRecord) -> Result<()> {
        let lock_id = format!("cluster-lease:{}", self.config.cluster_id);
        // Keep the backing SQL row alive slightly past logical expiry so `fencing_epoch`
        // remains readable for strictly monotonic `epoch + 1` takeover after step-down.
        let sql_expires_ms = rec.expires_at_ms.max(now_ms().saturating_add(3_600_000));
        let expires_dt = DateTime::<Utc>::from_timestamp_millis(sql_expires_ms)
            .unwrap_or_else(Utc::now);
        let meta = serde_json::to_value(rec)?;
        let renewed = self.storage.renew_coordination_lock_for_session(
            &lock_id,
            &rec.leader_id,
            None,
            &expires_dt.to_rfc3339(),
            Some(&meta),
        )?;
        if renewed {
            return Ok(());
        }
        if let Err(e) = self.storage.delete_coordination_lock(&lock_id) {
            eprintln!("[HA][WARN] delete previous storage lease failed: {e}");
        }
        let lock = CoordinationLock {
            lock_id,
            resource_type: LEASE_LOCK_RESOURCE_TYPE.to_string(),
            resource_id: self.config.cluster_id.clone(),
            scope: "exclusive".to_string(),
            holder_agent: rec.leader_id.clone(),
            holder_pid: Some(std::process::id()),
            acquired_at: Utc::now().to_rfc3339(),
            expires_at: expires_dt.to_rfc3339(),
            metadata: Some(meta),
        };
        let inserted = self.storage.insert_coordination_lock(&lock)?;
        if !inserted {
            return Err(anyhow!("failed to persist cluster lease in storage backend"));
        }
        Ok(())
    }

    /// 执行一次选主/续租 tick，返回更新后的集群快照
    pub fn tick_election(&self) -> Result<ClusterStatusSnapshot> {
        if !self.config.enabled {
            return Ok(self.write_cached(CachedState {
                role: ClusterRole::Standalone,
                fencing_epoch: 0,
                leader_id: self.node_id.clone(),
                leader_url: self.config.advertise_url.clone(),
                lease_expires_at_ms: 0,
                cooldown_until_ms: 0,
            }));
        }

        let now = now_ms();
        let ttl = self.ttl_ms();

        let in_cooldown = self.read_cached().cooldown_until_ms > now;

        if let Some(path) = self.lease_file.as_deref() {
            let _guard = FileLockGuard::acquire(path)?;
            let existing = read_lease_file(path)?;
            if in_cooldown && existing.as_ref().map(|r| r.expires_at_ms <= now).unwrap_or(true) {
                return Ok(self.status_snapshot());
            }
            let next_rec = self.decide_next_lease(existing, now, ttl);
            let is_leader = next_rec.leader_id == self.node_id && !self.has_endpoint_mismatch(&next_rec);
            if is_leader {
                write_lease_file_atomic(path, &next_rec)?;
            }
            let role = if is_leader {
                ClusterRole::Leader
            } else {
                ClusterRole::Follower
            };
            return Ok(self.write_cached(CachedState {
                role,
                fencing_epoch: next_rec.fencing_epoch,
                leader_id: next_rec.leader_id,
                leader_url: next_rec.advertise_url,
                lease_expires_at_ms: next_rec.expires_at_ms,
                cooldown_until_ms: 0,
            }));
        }

        let existing = self.read_lease_from_storage()?;
        if in_cooldown && existing.as_ref().map(|r| r.expires_at_ms <= now).unwrap_or(true) {
            return Ok(self.status_snapshot());
        }
        let next_rec = self.decide_next_lease(existing, now, ttl);
        let is_leader = next_rec.leader_id == self.node_id && !self.has_endpoint_mismatch(&next_rec);
        if is_leader {
            self.write_lease_to_storage(&next_rec)?;
        }
        let role = if is_leader {
            ClusterRole::Leader
        } else {
            ClusterRole::Follower
        };
        Ok(self.write_cached(CachedState {
            role,
            fencing_epoch: next_rec.fencing_epoch,
            leader_id: next_rec.leader_id,
            leader_url: next_rec.advertise_url,
            lease_expires_at_ms: next_rec.expires_at_ms,
            cooldown_until_ms: 0,
        }))
    }

    fn has_endpoint_mismatch(&self, rec: &ClusterLeaseRecord) -> bool {
        !rec.advertise_url.is_empty()
            && !self.config.advertise_url.is_empty()
            && rec.advertise_url != self.config.advertise_url
    }

    fn decide_next_lease(
        &self,
        existing: Option<ClusterLeaseRecord>,
        now: i64,
        ttl: i64,
    ) -> ClusterLeaseRecord {
        match existing {
            Some(cur) if cur.expires_at_ms > now && cur.leader_id == self.node_id => {
                if self.has_endpoint_mismatch(&cur) {
                    eprintln!(
                        "[HA][WARN] 检测到相同 node_id 但不同 advertise_url 的活跃租约，拒绝双主覆盖 (node_id={}, cur_url={}, self_url={})",
                        self.node_id, cur.advertise_url, self.config.advertise_url
                    );
                    return cur;
                }
                // 本节点仍是有效 Leader：原地续租，不递增 fencing_epoch
                ClusterLeaseRecord {
                    cluster_id: self.config.cluster_id.clone(),
                    leader_id: self.node_id.clone(),
                    advertise_url: self.config.advertise_url.clone(),
                    fencing_epoch: cur.fencing_epoch,
                    acquired_at_ms: cur.acquired_at_ms,
                    expires_at_ms: now.saturating_add(ttl),
                }
            }
            Some(cur) if cur.expires_at_ms > now => {
                // 其他节点持有有效租约：保持 Follower 并记录其地址
                cur
            }
            Some(cur) => {
                // 租约已过期（或被主动释放）：接管并单调递增 fencing_epoch
                ClusterLeaseRecord {
                    cluster_id: self.config.cluster_id.clone(),
                    leader_id: self.node_id.clone(),
                    advertise_url: self.config.advertise_url.clone(),
                    fencing_epoch: cur.fencing_epoch.saturating_add(1),
                    acquired_at_ms: now,
                    expires_at_ms: now.saturating_add(ttl),
                }
            }
            None => {
                // 首次无租约：以 epoch = 1 当选 Leader
                ClusterLeaseRecord {
                    cluster_id: self.config.cluster_id.clone(),
                    leader_id: self.node_id.clone(),
                    advertise_url: self.config.advertise_url.clone(),
                    fencing_epoch: 1,
                    acquired_at_ms: now,
                    expires_at_ms: now.saturating_add(ttl),
                }
            }
        }
    }

    /// 写请求执行前二次校验当前节点是否仍为该 epoch 的有效 Leader。
    /// 返回 `Ok(epoch)` 表示放行；`Err(current_epoch)` 表示已被 fence（调用方返回 409）。
    pub fn verify_leader_fence(&self) -> std::result::Result<u64, u64> {
        if !self.config.enabled {
            return Ok(0);
        }
        let cached = self.read_cached();
        if cached.role != ClusterRole::Leader {
            return Err(cached.fencing_epoch);
        }
        let now = now_ms();
        let current = if let Some(path) = self.lease_file.as_deref() {
            read_lease_file(path).ok().flatten()
        } else {
            self.read_lease_from_storage().ok().flatten()
        };
        match current {
            Some(rec)
                if rec.leader_id == self.node_id
                    && rec.fencing_epoch == cached.fencing_epoch
                    && rec.expires_at_ms > now
                    && !self.has_endpoint_mismatch(&rec) =>
            {
                Ok(cached.fencing_epoch)
            }
            Some(rec) => {
                let stale_epoch = rec.fencing_epoch;
                self.write_cached(CachedState {
                    role: ClusterRole::Follower,
                    fencing_epoch: rec.fencing_epoch,
                    leader_id: rec.leader_id,
                    leader_url: rec.advertise_url,
                    lease_expires_at_ms: rec.expires_at_ms,
                    cooldown_until_ms: 0,
                });
                Err(stale_epoch)
            }
            None => Err(cached.fencing_epoch),
        }
    }

    /// 主动让出 Leader 租约（立即过期，保留 `fencing_epoch` 供继任者 `+1` 升代）
    pub fn step_down(&self) -> Result<ClusterStatusSnapshot> {
        if !self.config.enabled {
            return Ok(self.status_snapshot());
        }
        let now = now_ms();
        let expired_ts = now.saturating_sub(1);
        let cooldown_until_ms = now.saturating_add(
            self.config.heartbeat_interval_secs.max(1).saturating_mul(2_000) as i64,
        );

        if let Some(path) = self.lease_file.as_deref() {
            let _guard = FileLockGuard::acquire(path)?;
            let existing = read_lease_file(path)?;
            let epoch = existing.as_ref().map(|r| r.fencing_epoch).unwrap_or(0);
            let rec = ClusterLeaseRecord {
                cluster_id: self.config.cluster_id.clone(),
                leader_id: String::new(),
                advertise_url: String::new(),
                fencing_epoch: epoch,
                acquired_at_ms: now,
                expires_at_ms: expired_ts,
            };
            write_lease_file_atomic(path, &rec)?;
            return Ok(self.write_cached(CachedState {
                role: ClusterRole::Follower,
                fencing_epoch: epoch,
                leader_id: String::new(),
                leader_url: String::new(),
                lease_expires_at_ms: expired_ts,
                cooldown_until_ms,
            }));
        }

        let existing = self.read_lease_from_storage()?;
        let epoch = existing.as_ref().map(|r| r.fencing_epoch).unwrap_or(0);
        let rec = ClusterLeaseRecord {
            cluster_id: self.config.cluster_id.clone(),
            leader_id: String::new(),
            advertise_url: String::new(),
            fencing_epoch: epoch,
            acquired_at_ms: now,
            expires_at_ms: expired_ts,
        };
        let lock_id = format!("cluster-lease:{}", self.config.cluster_id);
        if let Err(e) = self.storage.delete_coordination_lock_scoped(
            &lock_id,
            &self.node_id,
            LockSessionScope::Any,
        ) {
            eprintln!("[HA][WARN] step_down delete storage lease failed: {e}");
        }
        self.write_lease_to_storage(&rec)?;
        Ok(self.write_cached(CachedState {
            role: ClusterRole::Follower,
            fencing_epoch: epoch,
            leader_id: String::new(),
            leader_url: String::new(),
            lease_expires_at_ms: expired_ts,
            cooldown_until_ms,
        }))
    }

    /// 启动后台心跳选主任务；丢弃/发送 `true` 到返回的 sender 即可优雅停止
    pub fn spawn_heartbeat(self: &Arc<Self>) -> tokio::sync::watch::Sender<bool> {
        let (tx, mut rx) = tokio::sync::watch::channel(false);
        if !self.config.enabled {
            return tx;
        }
        let coord = Arc::clone(self);
        let interval_secs = self.config.heartbeat_interval_secs.max(1);
        tokio::spawn(async move {
            let period = Duration::from_secs(interval_secs);
            let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let c = Arc::clone(&coord);
                        let res = tokio::task::spawn_blocking(move || c.tick_election()).await;
                        if let Ok(Err(e)) = res {
                            eprintln!("[HA][WARN] heartbeat tick_election failed: {e}");
                        }
                    }
                    changed = rx.changed() => {
                        if changed.is_err() || *rx.borrow() {
                            break;
                        }
                    }
                }
            }
        });
        tx
    }

    pub fn should_guard_write(req: &HttpRequest) -> bool {
        if !matches!(req.method, Method::Post | Method::Put | Method::Delete) {
            return false;
        }
        if req.path == "/api/v1/cluster/step-down" {
            return false;
        }
        if req.path.starts_with("/api/v1/connectors/im/callback/") {
            return false;
        }
        if Self::is_already_forwarded(req) {
            return false;
        }
        true
    }

    pub fn is_already_forwarded(req: &HttpRequest) -> bool {
        req.headers
            .get(&HEADER_HA_FORWARDED.to_ascii_lowercase())
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
    }

    pub fn apply_cluster_headers(&self, resp: &mut HttpResponse) {
        if !self.config.enabled {
            return;
        }
        let snap = self.status_snapshot();
        resp.headers
            .insert(HEADER_CLUSTER_ROLE.to_string(), snap.role.as_str().to_string());
        resp.headers
            .insert(HEADER_FENCING_EPOCH.to_string(), snap.fencing_epoch.to_string());
    }

    /// 透明转发写请求至 Leader 节点
    pub async fn forward_write_request(
        &self,
        req: &HttpRequest,
        leader_url: &str,
        leader_id: &str,
    ) -> HttpResponse {
        let base = match sanitize_url(leader_url) {
            Ok(u) => u,
            Err(e) => {
                record_write_forward_metric("failed");
                return WebResponse::error(
                    StatusCode(502, "Bad Gateway"),
                    &format!("HA forward failed: invalid leader_url ({e})"),
                );
            }
        };
        let mut target = format!("{base}{}", req.path);
        if !req.query_params.is_empty() {
            let qs: Vec<String> = req
                .query_params
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        urlencoding::encode(k),
                        urlencoding::encode(v)
                    )
                })
                .collect();
            target.push('?');
            target.push_str(&qs.join("&"));
        }

        let method = match req.method {
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Delete => reqwest::Method::DELETE,
            _ => reqwest::Method::POST,
        };
        let mut builder = self
            .http_client
            .request(method, &target)
            .header(HEADER_HA_FORWARDED, "1");
        if let Some(auth) = req.headers.get("authorization") {
            builder = builder.header("authorization", auth);
        }
        if let Some(ct) = req.headers.get("content-type") {
            builder = builder.header("content-type", ct);
        } else if !req.body.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        if !req.body.is_empty() {
            builder = builder.body(req.body.clone());
        }

        match builder.send().await {
            Ok(upstream) => {
                let code = upstream.status().as_u16();
                let reason = upstream.status().canonical_reason().unwrap_or("OK");
                let ct = upstream
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/json")
                    .to_string();
                let body = upstream.bytes().await.unwrap_or_default().to_vec();
                record_write_forward_metric("forwarded");
                let mut resp = HttpResponse::new(StatusCode(code, reason));
                resp.body = body;
                resp.headers.insert("Content-Type".to_string(), ct);
                resp.headers
                    .insert(HEADER_FORWARDED_TO.to_string(), leader_id.to_string());
                self.apply_cluster_headers(&mut resp);
                resp
            }
            Err(e) => {
                record_write_forward_metric("failed");
                let mut resp = WebResponse::error(
                    StatusCode(502, "Bad Gateway"),
                    &format!("HA forward to leader {leader_id} failed: {e}"),
                );
                self.apply_cluster_headers(&mut resp);
                resp
            }
        }
    }

    // ─────────────────────────── 内置探针与管理路由 ───────────────────────────

    pub fn handle_healthz(&self) -> HttpResponse {
        let snap = self.status_snapshot();
        let mut resp = HttpResponse::json(
            StatusCode::OK,
            &serde_json::json!({
                "status": "ok",
                "storage": "ok",
                "role": snap.role.as_str(),
                "fencing_epoch": snap.fencing_epoch,
            }),
        );
        self.apply_cluster_headers(&mut resp);
        resp
    }

    pub fn handle_readyz(&self, req: &HttpRequest) -> HttpResponse {
        let snap = self.status_snapshot();
        let wants_leader = req
            .query_params
            .get("role")
            .map(|r| r.eq_ignore_ascii_case("leader"))
            .unwrap_or(false);
        let ready = !wants_leader || matches!(snap.role, ClusterRole::Leader | ClusterRole::Standalone);
        let status = if ready {
            StatusCode::OK
        } else {
            StatusCode(503, "Service Unavailable")
        };
        let mut resp = HttpResponse::json(
            status,
            &serde_json::json!({
                "ready": ready,
                "storage": "ok",
                "role": snap.role.as_str(),
                "fencing_epoch": snap.fencing_epoch,
                "leader_id": snap.leader_id,
            }),
        );
        self.apply_cluster_headers(&mut resp);
        resp
    }

    pub fn handle_cluster_status(&self) -> HttpResponse {
        let snap = self.status_snapshot();
        let mut resp = HttpResponse::json(StatusCode::OK, &snap);
        self.apply_cluster_headers(&mut resp);
        resp
    }

    pub fn handle_cluster_step_down(&self) -> HttpResponse {
        match self.step_down() {
            Ok(snap) => {
                let mut resp = HttpResponse::json(StatusCode::OK, &snap);
                self.apply_cluster_headers(&mut resp);
                resp
            }
            Err(e) => {
                let mut resp = WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("step-down failed: {e}"),
                );
                self.apply_cluster_headers(&mut resp);
                resp
            }
        }
    }
}

fn sanitize_endpoint_token(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    without_scheme
        .split('/')
        .next()
        .unwrap_or(without_scheme)
        .trim()
        .to_string()
}

/// 若配置了 `ha.enabled == true`，从 `MeshConfig`、可选监听端点提示与默认主机名构建 `HaCoordinator`
pub fn build_ha_coordinator_with_endpoint(
    mesh: &crate::config::MeshConfig,
    bind_hint: Option<&str>,
    storage: Arc<dyn StorageProvider>,
) -> Arc<HaCoordinator> {
    let node_id = mesh
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let host = sysinfo::System::host_name().unwrap_or_else(|| "unknown-node".to_string());
            if mesh.ha.enabled {
                let ep = Some(sanitize_endpoint_token(mesh.ha.advertise_url.as_str()))
                    .filter(|s| !s.is_empty() && !s.ends_with(":0"))
                    .or_else(|| {
                        bind_hint
                            .map(sanitize_endpoint_token)
                            .filter(|s| !s.is_empty() && !s.ends_with(":0"))
                    });
                match ep {
                    Some(endpoint) => format!("{host}@{endpoint}"),
                    None => format!("{host}-pid{}", std::process::id()),
                }
            } else {
                host
            }
        });
    Arc::new(HaCoordinator::new(mesh.ha.clone(), node_id, storage))
}

/// 若配置了 `ha.enabled == true`，从 `MeshConfig` 与默认主机名构建 `HaCoordinator`
pub fn build_ha_coordinator(
    mesh: &crate::config::MeshConfig,
    storage: Arc<dyn StorageProvider>,
) -> Arc<HaCoordinator> {
    build_ha_coordinator_with_endpoint(mesh, None, storage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite_provider::SqliteStorageProvider;

    fn make_storage() -> (tempfile::TempDir, Arc<dyn StorageProvider>) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = dir.path().join("ha_test.db");
        let st = SqliteStorageProvider::open(&db).expect("sqlite");
        (dir, Arc::new(st))
    }

    #[test]
    fn standalone_mode_reports_standalone() {
        let (_dir, st) = make_storage();
        let ha = HaCoordinator::new(HaConfig::default(), "node-solo".to_string(), st);
        let snap = ha.tick_election().expect("tick");
        assert_eq!(snap.role, ClusterRole::Standalone);
        assert_eq!(snap.role.gauge_value(), 2);
        assert_eq!(ha.verify_leader_fence(), Ok(0));
    }

    #[test]
    fn file_cas_election_renewal_step_down_and_fencing() {
        let (dir, st1) = make_storage();
        let (_dir2, st2) = make_storage();
        let lease_path = dir.path().join("cluster.lease").display().to_string();

        let cfg1 = HaConfig {
            enabled: true,
            cluster_id: "test-cluster".to_string(),
            lease_ttl_secs: 10,
            heartbeat_interval_secs: 1,
            standby_write_policy: "forward".to_string(),
            shared_lease_file: lease_path.clone(),
            advertise_url: "http://127.0.0.1:19001".to_string(),
        };
        let mut cfg2 = cfg1.clone();
        cfg2.advertise_url = "http://127.0.0.1:19002".to_string();

        let n1 = HaCoordinator::new(cfg1, "node-a".to_string(), st1);
        let n2 = HaCoordinator::new(cfg2, "node-b".to_string(), st2);

        let s1 = n1.tick_election().expect("n1 elect");
        assert_eq!(s1.role, ClusterRole::Leader);
        assert_eq!(s1.fencing_epoch, 1);

        let s2 = n2.tick_election().expect("n2 elect");
        assert_eq!(s2.role, ClusterRole::Follower);
        assert_eq!(s2.leader_id, "node-a");
        assert_eq!(s2.fencing_epoch, 1);

        // Renewal keeps epoch == 1
        let s1_renew = n1.tick_election().expect("n1 renew");
        assert_eq!(s1_renew.role, ClusterRole::Leader);
        assert_eq!(s1_renew.fencing_epoch, 1);
        assert_eq!(n1.verify_leader_fence(), Ok(1));

        // Step down lets node-b acquire epoch == 2
        let s1_down = n1.step_down().expect("n1 step_down");
        assert_eq!(s1_down.role, ClusterRole::Follower);

        let s2_take = n2.tick_election().expect("n2 takeover");
        assert_eq!(s2_take.role, ClusterRole::Leader);
        assert_eq!(s2_take.fencing_epoch, 2);

        // Stale fencing check fails
        assert!(n1.verify_leader_fence().is_err());
    }

    #[test]
    fn storage_lease_fallback_works_without_file() {
        let (_dir, st) = make_storage();
        let cfg = HaConfig {
            enabled: true,
            cluster_id: "kv-cluster".to_string(),
            lease_ttl_secs: 10,
            heartbeat_interval_secs: 1,
            standby_write_policy: "reject".to_string(),
            shared_lease_file: String::new(),
            advertise_url: "http://127.0.0.1:19003".to_string(),
        };
        let n1 = HaCoordinator::new(cfg.clone(), "node-1".to_string(), st.clone());
        let n2 = HaCoordinator::new(cfg, "node-2".to_string(), st);

        let s1 = n1.tick_election().expect("n1");
        assert_eq!(s1.role, ClusterRole::Leader);
        assert_eq!(s1.fencing_epoch, 1);
        assert_eq!(s1.backend, "storage_lease");

        let s2 = n2.tick_election().expect("n2");
        assert_eq!(s2.role, ClusterRole::Follower);
        assert_eq!(s2.leader_id, "node-1");

        n1.step_down().expect("step_down");
        let s2_new = n2.tick_election().expect("takeover");
        assert_eq!(s2_new.role, ClusterRole::Leader);
        assert_eq!(s2_new.fencing_epoch, 2);
    }
}
