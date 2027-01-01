use anyhow::Result;
use crate::fact::automation::AutomationTopology;
use crate::fact::process_net::{ListeningPortFact, ProcessNetTopology};
use super::{PlatformProbe, PlatformServiceFact};

/// 读取 Linux `/proc/{pid}/cmdline`，将 `\0` 替换为空格并去除首尾空白。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn process_cmdline(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let raw = std::fs::read(format!("/proc/{}/cmdline", pid)).ok()?;
    let cmd = String::from_utf8_lossy(&raw).replace('\0', " ");
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 探测 Linux PID 是否存活（`/proc/{pid}` 存在且 `/proc/{pid}/stat` 状态字符不是 `'Z'` zombie）。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn is_pid_alive(pid: u32) -> Option<bool> {
    if pid == 0 {
        return Some(false);
    }
    let proc_dir = format!("/proc/{pid}");
    if !std::path::Path::new(&proc_dir).exists() {
        return Some(false);
    }
    let stat_path = format!("/proc/{pid}/stat");
    if let Ok(stat) = std::fs::read_to_string(&stat_path) {
        if let Some(rparen) = stat.rfind(')') {
            let state = stat[rparen + 1..].trim_start().chars().next();
            if state == Some('Z') {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Linux 探针：保留 `/proc` + systemd 微秒级零外依赖实现
pub struct LinuxProbe;

impl PlatformProbe for LinuxProbe {
    fn name(&self) -> &'static str {
        "linux"
    }

    fn listening_ports(&self) -> Result<Vec<ListeningPortFact>> {
        ProcessNetTopology::scan_listening_ports_procfs()
    }

    fn services(&self) -> Result<Vec<PlatformServiceFact>> {
        let units = AutomationTopology::scan_systemd_services()?;
        Ok(units
            .into_iter()
            .map(|u| PlatformServiceFact {
                name: u.service_name,
                command: u.exec_start,
                kind: "systemd".to_string(),
                source: u.unit_file_path,
            })
            .collect())
    }
}
