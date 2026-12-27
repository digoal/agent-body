use std::collections::HashMap;
use std::net::{TcpListener, SocketAddrV4, Ipv4Addr};
use serde::{Deserialize, Serialize};
use anyhow::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessConflict {
    pub pid: u32,
    pub name: String,
    pub command: String,
    pub owner: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortCheckResult {
    pub port: u16,
    pub status: String, // "OCCUPIED" | "FREE"
    pub conflict: Option<ProcessConflict>,
    pub recommended_free_ports: Vec<u16>,
    pub advice: String,
}

pub struct PortChecker;

impl PortChecker {
    /// 检查指定端口是否已被占用，并查询占用进程与推荐可用端口
    pub fn check_port(port: u16, suggest_count: usize) -> Result<PortCheckResult> {
        if port == 0 {
            anyhow::bail!("端口号必须在 1..=65535 范围内（端口 0 仅用于 OS 临时分配）");
        }
        // 全平台统一经 PlatformProbe 获取监听端口（Linux 下复用 ProcessNetTopology::scan_listening_ports_procfs）
        let listening = crate::platform::current_probe().listening_ports()?;
        let mut occupied_ports: HashMap<u16, (u32, u64)> = HashMap::with_capacity(listening.len());
        let mut matched_fact = None;
        for f in listening {
            occupied_ports.insert(f.port, (f.pid.unwrap_or(0), f.inode));
            if f.port == port && matched_fact.is_none() {
                matched_fact = Some(f);
            }
        }

        if let Some(fact) = matched_fact {
            let conflict_info = fact.pid.filter(|&pid| pid > 0).map(|pid| {
                let name = fact.process_name.clone().unwrap_or_else(|| "unknown".to_string());
                let raw_cmd = fact.command.clone().unwrap_or_else(|| name.clone());
                let redacted = crate::scanner::metadata::SecretRedactor::redact(&raw_cmd)
                    .trim()
                    .to_string();
                ProcessConflict {
                    pid,
                    name: name.clone(),
                    command: if redacted.is_empty() { name } else { redacted },
                    owner: fact.user.clone().unwrap_or_else(|| "system".to_string()),
                }
            });
            let free_ports = Self::find_next_free_ports(port.saturating_add(1).max(1024), suggest_count, &occupied_ports);

            let advice = if let Some(ref p) = conflict_info {
                let compact_cmd = Self::summarize_command_for_advice(&p.command);
                format!(
                    "⚠️ 端口 {} 已被进程 '{}' (PID: {}, 用户: {}) 占用，命令行: {}。为避免服务冲突与踩踏，建议改用推荐空闲端口: {:?}",
                    port, p.name, p.pid, p.owner, compact_cmd, free_ports
                )
            } else {
                format!(
                    "⚠️ 端口 {} 当前处于 LISTEN 状态 (inode: {})。建议改用推荐空闲端口: {:?}",
                    port, fact.inode, free_ports
                )
            };

            Ok(PortCheckResult {
                port,
                status: "OCCUPIED".to_string(),
                conflict: conflict_info,
                recommended_free_ports: free_ports,
                advice,
            })
        } else {
            // 端口当前未见 LISTEN，尝试直接 bind 探测是否可直接使用
            let is_bindable = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), port)).is_ok();
            if is_bindable {
                Ok(PortCheckResult {
                    port,
                    status: "FREE".to_string(),
                    conflict: None,
                    recommended_free_ports: vec![],
                    advice: format!("✅ 端口 {} 处于空闲可用状态，可以安全绑定启动服务。", port),
                })
            } else {
                let free_ports = Self::find_next_free_ports(port.saturating_add(1).max(1024), suggest_count, &occupied_ports);
                Ok(PortCheckResult {
                    port,
                    status: "OCCUPIED".to_string(),
                    conflict: None,
                    recommended_free_ports: free_ports.clone(),
                    advice: format!("⚠️ 端口 {} 无法直接绑定 (可能处于 TIME_WAIT 或特殊权限受限)。建议改用推荐空闲端口: {:?}", port, free_ports),
                })
            }
        }
    }

    /// 将长多行命令行压缩为单行并在 120 字符处安全截断，避免 `advice` 可读性劣化
    fn summarize_command_for_advice(cmd: &str) -> String {
        let normalized: String = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
        const MAX_CHARS: usize = 120;
        let mut chars = normalized.chars();
        let prefix: String = chars.by_ref().take(MAX_CHARS).collect();
        if chars.next().is_some() {
            format!("{}...", prefix)
        } else {
            prefix
        }
    }

    /// 从起始端口开始，寻找接下来的 n 个连续可用空闲端口（65535 时安全回绕至 10000 起）
    pub fn find_next_free_ports(start_port: u16, count: usize, occupied: &HashMap<u16, (u32, u64)>) -> Vec<u16> {
        let mut result = Vec::new();
        let mut curr = if start_port == u16::MAX && occupied.contains_key(&u16::MAX) {
            10000
        } else {
            start_port.max(1)
        };

        let mut steps = 0usize;
        while result.len() < count && steps < 65535 {
            if !occupied.contains_key(&curr)
                && TcpListener::bind(SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), curr)).is_ok()
            {
                result.push(curr);
            }
            if curr == u16::MAX {
                curr = 10000;
            } else {
                curr += 1;
            }
            steps += 1;
        }

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_check_port_free_and_occupied() {
        // 绑定一个动态临时端口
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let local_port = listener.local_addr().unwrap().port();

        // 探测该端口，应该报 OCCUPIED
        let res = PortChecker::check_port(local_port, 3).expect("check_port");
        assert_eq!(res.status, "OCCUPIED");
        assert!(!res.recommended_free_ports.is_empty());

        // 释放该端口并稍候给内核释放 socket 时间
        drop(listener);
        std::thread::sleep(std::time::Duration::from_millis(20));

        // 再次探测，应该为 FREE
        let res_free = PortChecker::check_port(local_port, 3).expect("check_port free");
        assert_eq!(res_free.status, "FREE");
    }

    #[test]
    fn test_find_next_free_ports_wraps_safely_at_65535() {
        let mut occupied = HashMap::new();
        occupied.insert(u16::MAX, (1234, 9999));
        let free = PortChecker::find_next_free_ports(u16::MAX, 2, &occupied);
        assert_eq!(free.len(), 2);
        assert!(free.iter().all(|&p| p >= 10000));
    }

    #[test]
    fn test_check_port_rejects_zero() {
        let err = PortChecker::check_port(0, 3).expect_err("port 0 should be rejected");
        assert!(err.to_string().contains("1..=65535"));
    }

    #[test]
    fn test_summarize_command_for_advice_truncates_multiline() {
        let long_cmd = "python3 -c '\nimport time\n" .to_string() + &"x".repeat(150) + "\n'";
        let summary = PortChecker::summarize_command_for_advice(&long_cmd);
        assert!(!summary.contains('\n'));
        assert!(summary.ends_with("..."));
        assert!(summary.chars().count() <= 123);
    }
}
