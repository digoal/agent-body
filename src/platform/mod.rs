//! 跨平台原生探测抽象层 (Phase 18.1)
//!
//! 统一 `PlatformProbe` Trait 屏蔽 Linux (`/proc` + systemd) / macOS (`lsof` + launchd) /
//! Windows (`netstat` + `tasklist` + `schtasks`) 的宿主机事实采集差异。
//!
//! 设计要点：
//! - 所有输出解析函数（`parse_*`）是无副作用的纯函数，**在所有平台均参与编译**，
//!   便于用真实样本 fixture 在 Linux CI 上验证 macOS / Windows 解析逻辑；
//! - 探针选择采用运行时 `std::env::consts::OS`，避免 `cfg` 导致跨平台代码腐烂；
//! - 严格只读：只执行系统自带的只读查询命令，零捏造（规约 #5）。

pub mod linux;
pub mod macos;
pub mod windows;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use crate::fact::process_net::ListeningPortFact;

/// 自动化服务单元事实（跨平台统一视图）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlatformServiceFact {
    /// 服务/任务名称（systemd unit / launchd Label / Windows 计划任务路径）
    pub name: String,
    /// 启动命令或程序（若可解析）
    pub command: String,
    /// 类别: "systemd" | "launchd" | "schtasks"
    pub kind: String,
    /// 来源（单元文件路径或查询命令）
    pub source: String,
}

/// 平台探针统一接口
pub trait PlatformProbe: Send + Sync {
    /// 平台标识: "linux" | "macos" | "windows"
    fn name(&self) -> &'static str;
    /// 枚举全系统 TCP LISTEN 端口及其进程事实
    fn listening_ports(&self) -> Result<Vec<ListeningPortFact>>;
    /// 枚举自动化服务/计划任务
    fn services(&self) -> Result<Vec<PlatformServiceFact>>;
}

/// 根据运行时 OS 选择当前平台探针
pub fn current_probe() -> Box<dyn PlatformProbe> {
    probe_for_os(std::env::consts::OS)
}

/// 在 Linux glibc 环境下调优守护进程分配器策略：
/// - `M_ARENA_MAX = 2`：抑制多线程/周期线程导致的 64 MiB arena 堆积；
/// - `M_MMAP_THRESHOLD = 128 KiB`：大临时缓冲直接 `mmap`/`munmap` 即时归还内核；
/// - `M_TRIM_THRESHOLD = 128 KiB`：更积极收缩主堆顶部空闲页。
///
/// 非 glibc libc 或其他平台下为空操作并返回 `false`。
pub fn configure_glibc_allocator_for_daemon() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn mallopt(param: i32, value: i32) -> i32;
        }
        const M_TRIM_THRESHOLD: i32 = -1;
        const M_MMAP_THRESHOLD: i32 = -3;
        const M_ARENA_MAX: i32 = -8;
        const THRESHOLD_BYTES: i32 = 131_072;
        // SAFETY: glibc `mallopt` is documented as safe to call at daemon startup
        // before spawning worker threads; integer tuning parameters have no pointer preconditions.
        unsafe {
            mallopt(M_ARENA_MAX, 2) != 0
                && mallopt(M_MMAP_THRESHOLD, THRESHOLD_BYTES) != 0
                && mallopt(M_TRIM_THRESHOLD, THRESHOLD_BYTES) != 0
        }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        false
    }
}

/// 在 Linux glibc 环境下调用 `malloc_trim(0)` 主动向内核归还空闲堆内存页；
/// 其他平台或非 glibc libc 下为空操作并返回 `false`。
pub fn trim_glibc_heap() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc `malloc_trim(0)` is thread-safe with no pointer preconditions;
        // passing `0` requests returning free top-of-heap arena pages to the OS kernel.
        unsafe { malloc_trim(0) != 0 }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        false
    }
}

/// 读取指定 PID 的完整命令行（去除尾部空字符并按空格拼接）；不存在或无权限时返回 `None`。
pub fn process_cmdline(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        linux::process_cmdline(pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos::process_cmdline(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        windows::process_cmdline(pid)
    }
}

/// 检测本地进程 PID 是否存活。
/// - `pid == 0` -> `Some(false)`
/// - Linux: 检查 `/proc/{pid}` 与 `/proc/{pid}/stat`（zombie `'Z'` 视为已死亡 `Some(false)`）
/// - 其他平台: 保守返回 `None`（绝不误回收）
pub fn is_pid_alive(pid: u32) -> Option<bool> {
    if pid == 0 {
        return Some(false);
    }
    #[cfg(target_os = "linux")]
    {
        linux::is_pid_alive(pid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// 获取本地主机名（缓存于 `OnceLock`）：优先 `HOSTNAME` 环境变量，其次 `/etc/hostname`，回退 `"localhost"`。
pub fn local_hostname() -> &'static str {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        if let Ok(h) = std::env::var("HOSTNAME") {
            let trimmed = h.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if let Ok(h) = std::fs::read_to_string("/etc/hostname") {
            let trimmed = h.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        "localhost".to_string()
    })
    .as_str()
}

/// 优雅终止指定进程（Unix 发送 `SIGTERM` 并校验退出状态；非 Unix 显式返回错误）。
pub fn terminate_pid_graceful(pid: u32) -> Result<String> {
    if pid == 0 {
        anyhow::bail!("拒绝向无效 pid=0 发送终止信号");
    }
    #[cfg(unix)]
    {
        let status = std::process::Command::new("/bin/kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .map_err(|e| anyhow::anyhow!("调用 /bin/kill 失败 (pid={}): {}", pid, e))?;
        if status.success() {
            Ok(format!("已发送 SIGTERM 至 pid={}", pid))
        } else {
            anyhow::bail!("SIGTERM 失败 (pid={}, status={})", pid, status)
        }
    }
    #[cfg(not(unix))]
    {
        anyhow::bail!("非 Unix 平台不支持自动 SIGTERM 终止进程 (pid={})", pid)
    }
}

/// 按 OS 标识构造探针（便于测试）
pub fn probe_for_os(os: &str) -> Box<dyn PlatformProbe> {
    match os {
        "macos" => Box::new(macos::MacosProbe),
        "windows" => Box::new(windows::WindowsProbe),
        _ => Box::new(linux::LinuxProbe),
    }
}

/// 判断是否属于常见系统底噪守护进程（跨平台通用名单）
pub fn is_system_daemon_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    const DAEMONS: [&str; 18] = [
        "systemd", "sshd", "chronyd", "dbus-daemon", "rsyslogd", "cupsd", "avahi-daemon",
        "rpcbind", "kernel", "launchd", "mdnsresponder", "rapportd", "controlcenter",
        "svchost", "system", "lsass", "wininit", "services",
    ];
    DAEMONS.iter().any(|d| lower.contains(d))
}

/// 构造一条端口事实（解析器公用）
pub(crate) fn make_port_fact(
    port: u16,
    protocol: &str,
    bind_ip: String,
    pid: Option<u32>,
    process_name: Option<String>,
    user: Option<String>,
) -> ListeningPortFact {
    let is_system = process_name.as_deref().map(is_system_daemon_name).unwrap_or(false);
    ListeningPortFact {
        port,
        protocol: protocol.to_string(),
        bind_ip,
        pid,
        process_name: process_name.clone(),
        command: process_name,
        cwd: None,
        user,
        is_system_daemon: is_system,
        inode: 0,
    }
}

/// 对端口事实按端口排序并去重
pub(crate) fn finalize_ports(mut ports: Vec<ListeningPortFact>) -> Vec<ListeningPortFact> {
    ports.sort_by_key(|p| p.port);
    ports.dedup_by(|a, b| a.port == b.port && a.protocol == b.protocol);
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_probe_selection_by_os() {
        assert_eq!(probe_for_os("linux").name(), "linux");
        assert_eq!(probe_for_os("macos").name(), "macos");
        assert_eq!(probe_for_os("windows").name(), "windows");
        assert_eq!(probe_for_os("freebsd").name(), "linux");
    }

    #[test]
    fn test_current_probe_matches_host() {
        let p = current_probe();
        let expected = match std::env::consts::OS {
            "macos" => "macos",
            "windows" => "windows",
            _ => "linux",
        };
        assert_eq!(p.name(), expected);
    }

    #[test]
    fn test_process_cmdline_and_terminate_pid_contract() {
        assert!(process_cmdline(0).is_none());
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let cmd = process_cmdline(std::process::id()).expect("current pid cmdline");
            assert!(!cmd.trim().is_empty());
        }
        assert!(terminate_pid_graceful(0).is_err());
        #[cfg(not(unix))]
        assert!(terminate_pid_graceful(std::process::id()).is_err());
    }

    #[test]
    fn test_configure_glibc_allocator_for_daemon_no_panic() {
        let configured = configure_glibc_allocator_for_daemon();
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        assert!(configured, "Linux glibc mallopt tuning should succeed");
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        assert!(!configured);
    }
}
