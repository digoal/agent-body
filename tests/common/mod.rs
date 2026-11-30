//! 集成测试共享工具。
//!
//! `AGENT_BODY_*` 环境变量是进程级全局状态，而 `cargo test` 默认在同一测试
//! 二进制内用多线程并行执行用例。Eagle 系列集成测试会把这些变量指向各自
//! 的临时账本，并行时互相覆盖 → 读到别人的文件、断言随机失败。
//!
//! 这个互斥锁把「改环境变量 + 跑被测逻辑 + 清理环境变量」整段串行化。
//! 每个测试二进制是独立进程，因此锁天然只在本进程内生效。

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
