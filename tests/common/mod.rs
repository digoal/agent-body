//! 集成测试共享工具。
//!
//! `AGENT_BODY_*` 环境变量是进程级全局状态，而 `cargo test` 默认在同一测试
//! 二进制内用多线程并行执行用例。Eagle 系列集成测试会把这些变量指向各自
//! 的临时账本，并行时互相覆盖 → 读到别人的文件、断言随机失败。
//!
//! 这个互斥锁把「改环境变量 + 跑被测逻辑 + 清理环境变量」整段串行化。
//! 每个测试二进制是独立进程，因此锁天然只在本进程内生效。

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// 串行化会修改进程级 `AGENT_BODY_*` 环境变量的用例。
///
/// 返回值必须在整个用例期间持有（包括环境变量清理阶段）。
pub fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const ISOLATED_SCALAR_VARS: &[(&str, &str)] = &[("AGENT_BODY_AUDIT_SIGN", "0")];

const ISOLATED_LEDGER_VARS: &[(&str, &str)] = &[
    ("AGENT_BODY_EAGLE_SNAPSHOTS", "eagle_snapshots.jsonl"),
    ("AGENT_BODY_EAGLE_EFFECTS", "eagle_effects.jsonl"),
    ("AGENT_BODY_EAGLE_INJECTIONS", "eagle_injections.jsonl"),
    ("AGENT_BODY_EAGLE_AB", "eagle_ab.jsonl"),
    ("AGENT_BODY_EAGLE_CACHE", "eagle_cache.json"),
    ("AGENT_BODY_DEFER_DIR", "defer"),
    ("AGENT_BODY_MECH_DIR", "mech"),
    ("AGENT_BODY_MECH_INTERVENTIONS", "mech_interventions.jsonl"),
    ("AGENT_BODY_READ_LEDGER", "read_ledger"),
    ("AGENT_BODY_AUDIT_CHAIN", "audit_chain.jsonl"),
    ("AGENT_BODY_TMP_DIR", "tmp"),
];

/// RAII 集成测试隔离夹具：自动持锁并将全部生产 JSONL/目录型账本环境变量
/// 重定向至独立临时目录，Drop 时自动恢复原环境变量，杜绝测试污染 `~/.agent-body/`。
#[allow(dead_code)]
pub struct IsolatedBodyEnv {
    _guard: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    prev: Vec<(&'static str, Option<String>)>,
    prev_scalars: Vec<(&'static str, Option<String>)>,
}

#[allow(dead_code)]
impl IsolatedBodyEnv {
    pub fn new() -> Self {
        let guard = env_lock();
        let dir = tempfile::TempDir::new().expect("create isolated test tempdir");
        let mut prev = Vec::with_capacity(ISOLATED_LEDGER_VARS.len());
        for &(key, rel) in ISOLATED_LEDGER_VARS {
            prev.push((key, std::env::var(key).ok()));
            let target = dir.path().join(rel);
            std::env::set_var(key, &target);
        }
        let mut prev_scalars = Vec::with_capacity(ISOLATED_SCALAR_VARS.len());
        for &(key, value) in ISOLATED_SCALAR_VARS {
            prev_scalars.push((key, std::env::var(key).ok()));
            std::env::set_var(key, value);
        }
        Self {
            _guard: guard,
            dir,
            prev,
            prev_scalars,
        }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for IsolatedBodyEnv {
    fn drop(&mut self) {
        for (key, old) in self.prev.drain(..) {
            match old {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        for (key, old) in self.prev_scalars.drain(..) {
            match old {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }
}
