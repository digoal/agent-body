//! Feature-gated deterministic fault injection hooks for `agent-body-kernel`.
//!
//! When compiled without `--features fault-injection`, every function compiles
//! to a zero-cost no-op so production builds carry zero runtime overhead.

/// Fault point fired inside a write transaction right before commit.
pub const FAULT_TX_WRITE_BEFORE_COMMIT: &str = "tx_write_before_commit";

/// Fault point fired after lease conflict checks and before lease persistence.
pub const FAULT_LOCK_ACQUIRE_AFTER_CHECK: &str = "lock_acquire_after_check";

/// Fault point fired midway through a projection or migration marker update.
pub const FAULT_PROJECTION_UPDATE_MIDWAY: &str = "projection_update_midway";

/// Fault point fired inside the canonical audit journal before durable append/fsync.
pub const FAULT_AUDIT_JOURNAL_BEFORE_FSYNC: &str = "audit_journal_before_fsync";

/// All canonical deterministic fault point names supported by `body-kernel`.
pub const ALL_FAULT_POINTS: &[&str] = &[
    FAULT_TX_WRITE_BEFORE_COMMIT,
    FAULT_LOCK_ACQUIRE_AFTER_CHECK,
    FAULT_PROJECTION_UPDATE_MIDWAY,
    FAULT_AUDIT_JOURNAL_BEFORE_FSYNC,
];

#[cfg(feature = "fault-injection")]
mod imp {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};

    fn registry() -> &'static Mutex<BTreeMap<String, usize>> {
        static REGISTRY: OnceLock<Mutex<BTreeMap<String, usize>>> = OnceLock::new();
        REGISTRY.get_or_init(|| Mutex::new(BTreeMap::new()))
    }

    /// Arm a named fault point to fire once on its next evaluation.
    pub fn arm_fault(point: &str) {
        arm_fault_times(point, 1);
    }

    /// Arm a named fault point to fire `times` consecutive evaluations.
    pub fn arm_fault_times(point: &str, times: usize) {
        let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
        if times == 0 {
            guard.remove(point);
        } else {
            guard.insert(point.to_string(), times);
        }
    }

    /// Remove all currently armed fault points.
    pub fn clear_faults() {
        let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
    }

    /// Return remaining hit count for a named fault point.
    pub fn armed_fault_count(point: &str) -> usize {
        let guard = registry().lock().unwrap_or_else(|e| e.into_inner());
        guard.get(point).copied().unwrap_or(0)
    }

    /// Consume one hit if `point` is armed and return a deterministic fault error.
    pub fn maybe_inject_fault(point: &str) -> anyhow::Result<()> {
        let hit = {
            let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
            match guard.get_mut(point) {
                Some(remaining) if *remaining > 0 => {
                    *remaining -= 1;
                    let left = *remaining;
                    if left == 0 {
                        guard.remove(point);
                    }
                    true
                }
                _ => false,
            }
        };
        if hit {
            anyhow::bail!("deterministic fault injected at '{point}'");
        }
        Ok(())
    }
}

#[cfg(not(feature = "fault-injection"))]
mod imp {
    #[inline(always)]
    pub fn arm_fault(_point: &str) {}

    #[inline(always)]
    pub fn arm_fault_times(_point: &str, _times: usize) {}

    #[inline(always)]
    pub fn clear_faults() {}

    #[inline(always)]
    pub fn armed_fault_count(_point: &str) -> usize {
        0
    }

    #[inline(always)]
    pub fn maybe_inject_fault(_point: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

pub use imp::{arm_fault, arm_fault_times, armed_fault_count, clear_faults, maybe_inject_fault};
