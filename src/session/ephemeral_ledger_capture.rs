use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use sha2::{Digest, Sha256};
use sysinfo::{Pid, ProcessRefreshKind, RefreshKind, System};

use super::{
    default_ledger_dir, default_temp_allowlist_roots, expand_tilde,
    load_session_resources, looks_like_temp_path, register_resource_in_dir,
    sanitize_session_id, RegisterResourceInput, ResourceAuditItem, ResourceDisposition,
    ResourceKind, ResourceStatus, SessionResidueAuditReport, StaleLedgerSummary,
};

fn extract_port_from_cmd(cmd: &str) -> Option<u16> {
    let tokens: Vec<&str> = cmd.split_whitespace().collect();
    for (idx, tok) in tokens.iter().enumerate() {
        if (*tok == "--port" || *tok == "-p") && idx + 1 < tokens.len() {
            let next = tokens[idx + 1];
            if let Some((host, _container)) = next.split_once(':') {
                if let Ok(p) = host.trim_matches('"').parse::<u16>() {
                    return Some(p);
                }
            } else if let Ok(p) = next.trim_matches('"').parse::<u16>() {
                return Some(p);
            }
        } else if let Some(rest) = tok.strip_prefix("--port=") {
            if let Ok(p) = rest.trim_matches('"').parse::<u16>() {
                return Some(p);
            }
        }
    }
    None
}

fn extract_git_clone_dest(cmd: &str, cwd: Option<&str>) -> Option<String> {
    let tokens: Vec<&str> = cmd.split_whitespace().collect();
    let pos = tokens
        .windows(2)
        .position(|w| w[0].ends_with("git") && w[1] == "clone")?;
    let mut non_flags: Vec<&str> = Vec::new();
    let mut skip_next = false;
    for tok in &tokens[pos + 2..] {
        if skip_next {
            skip_next = false;
            continue;
        }
        if *tok == "&&" || *tok == ";" || *tok == "|" || *tok == "||" {
            break;
        }
        if matches!(*tok, "-b" | "--branch" | "--depth" | "-o" | "--origin" | "-c") {
            skip_next = true;
            continue;
        }
        if tok.starts_with('-') {
            continue;
        }
        non_flags.push(tok.trim_matches('"').trim_matches('\''));
    }
    let repo = non_flags.first()?;
    let dest = if let Some(explicit) = non_flags.get(1) {
        expand_tilde(explicit)
    } else {
        let name = repo
            .rsplit('/')
            .next()
            .unwrap_or("repo")
            .trim_end_matches(".git");
        let base = cwd.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join(name)
    };
    if dest.is_relative() {
        if let Some(base) = cwd {
            return Some(PathBuf::from(base).join(dest).to_string_lossy().to_string());
        }
    }
    Some(dest.to_string_lossy().to_string())
}

fn extract_docker_container(cmd: &str) -> Option<(String, Option<u16>)> {
    let tokens: Vec<&str> = cmd.split_whitespace().collect();
    let pos = tokens
        .windows(2)
        .position(|w| w[0].ends_with("docker") && w[1] == "run")?;
    let tail = &tokens[pos + 2..];
    let mut name: Option<String> = None;
    let mut is_detached = false;
    let mut is_rm = false;
    let mut idx = 0;
    while idx < tail.len() {
        let tok = tail[idx];
        if tok == "&&" || tok == ";" || tok == "|" {
            break;
        }
        if tok == "-d" || tok == "--detach" {
            is_detached = true;
        } else if tok == "--rm" {
            is_rm = true;
        } else if tok == "--name" && idx + 1 < tail.len() {
            name = Some(tail[idx + 1].trim_matches('"').trim_matches('\'').to_string());
            idx += 1;
        } else if let Some(rest) = tok.strip_prefix("--name=") {
            name = Some(rest.trim_matches('"').trim_matches('\'').to_string());
        }
        idx += 1;
    }
    if !is_detached && is_rm && name.is_none() {
        return None;
    }
    let cid = name.unwrap_or_else(|| {
        let mut h = Sha256::new();
        h.update(cmd.as_bytes());
        format!("docker-{}", super::hex_prefix(&h.finalize(), 8))
    });
    Some((cid, extract_port_from_cmd(cmd)))
}

fn extract_shell_temp_targets(cmd: &str, allowlist_roots: &[PathBuf]) -> Vec<String> {
    let mut found = Vec::new();
    let mut push_if_temp = |raw: &str| {
        let path_part = raw.trim_matches('"').trim_matches('\'').trim_start_matches('>').trim();
        if path_part.is_empty() || path_part == "/dev/null" {
            return;
        }
        if looks_like_temp_path(path_part, allowlist_roots)
            && !found.iter().any(|x| x == path_part)
        {
            found.push(expand_tilde(path_part).to_string_lossy().to_string());
        }
    };

    let tokens: Vec<&str> = cmd.split_whitespace().collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let clean = tok.trim_matches('"').trim_matches('\'');
        let is_simple_write_target =
            (idx > 0 && matches!(tokens[idx - 1], ">" | ">>" | "tee" | "touch" | "mkdir"))
                || clean.starts_with('>');
        if is_simple_write_target {
            push_if_temp(clean);
        }
    }

    // 对 cp / mv 按 shell 分隔符拆分，仅提取目标路径（绝不将源路径登记为可删除临时文件）
    let mut segment: Vec<&str> = Vec::new();
    let flush_cp_mv = |seg: &[&str], push: &mut dyn FnMut(&str)| {
        let Some(first) = seg.first() else {
            return;
        };
        let cmd_name = first.trim_matches('"').trim_matches('\'');
        if !matches!(cmd_name, "cp" | "mv") {
            return;
        }
        let mut target_dir: Option<&str> = None;
        let mut positionals: Vec<&str> = Vec::new();
        let mut i = 1usize;
        let mut after_double_dash = false;
        while i < seg.len() {
            let tok = seg[i];
            if !after_double_dash && tok == "--" {
                after_double_dash = true;
                i += 1;
                continue;
            }
            if !after_double_dash && (tok == "-t" || tok == "--target-directory") {
                if let Some(dir) = seg.get(i + 1) {
                    target_dir = Some(dir);
                    i += 2;
                    continue;
                }
            } else if !after_double_dash {
                if let Some(rest) = tok.strip_prefix("--target-directory=") {
                    target_dir = Some(rest);
                    i += 1;
                    continue;
                }
                if tok.starts_with('-') && tok != "-" {
                    i += 1;
                    continue;
                }
            }
            if matches!(tok, ">" | ">>") {
                break;
            }
            positionals.push(tok);
            i += 1;
        }
        if let Some(dir) = target_dir {
            push(dir);
        } else if positionals.len() >= 2 {
            if let Some(dst) = positionals.last() {
                push(dst);
            }
        }
    };

    for tok in tokens {
        if matches!(tok, "&&" | "||" | ";" | "|") {
            flush_cp_mv(&segment, &mut push_if_temp);
            segment.clear();
        } else if let Some(stripped) = tok.strip_suffix(';') {
            if !stripped.is_empty() {
                segment.push(stripped);
            }
            flush_cp_mv(&segment, &mut push_if_temp);
            segment.clear();
        } else {
            segment.push(tok);
        }
    }
    flush_cp_mv(&segment, &mut push_if_temp);

    found
}

/// 从 `PostToolUse` 旁路自动识别并登记临时资源（best-effort，绝不阻塞/报错）。
pub fn capture_from_post_tool(
    tool_name: &str,
    args: &serde_json::Value,
    session_id: &str,
    cwd: Option<&str>,
) -> usize {
    capture_from_post_tool_in_dir(
        tool_name,
        args,
        session_id,
        cwd,
        &default_ledger_dir(),
        &default_temp_allowlist_roots(),
    )
}

pub fn capture_from_post_tool_in_dir(
    tool_name: &str,
    args: &serde_json::Value,
    session_id: &str,
    cwd: Option<&str>,
    ledger_dir: &Path,
    allowlist_roots: &[PathBuf],
) -> usize {
    if sanitize_session_id(session_id).is_err() {
        return 0;
    }
    let lower = tool_name.trim().to_ascii_lowercase();
    let mut recorded = 0usize;

    if matches!(
        lower.as_str(),
        "write_file" | "edit_file" | "write" | "edit" | "multiedit"
    ) {
        let raw_path = args
            .get("Path")
            .or_else(|| args.get("path"))
            .or_else(|| args.get("file_path"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if !raw_path.is_empty() && looks_like_temp_path(raw_path, allowlist_roots) {
            let abs = expand_tilde(raw_path).to_string_lossy().to_string();
            if register_resource_in_dir(
                ledger_dir,
                RegisterResourceInput {
                    session_id: session_id.to_string(),
                    kind: ResourceKind::TempFile,
                    disposition: Some(ResourceDisposition::Ephemeral),
                    id: None,
                    path: Some(abs),
                    pid: None,
                    port: None,
                    command: None,
                    container_id: None,
                    purpose: format!("PostToolUse({}) 写入临时文件", tool_name),
                },
            )
            .is_ok()
            {
                recorded += 1;
            }
        }
        return recorded;
    }

    if matches!(lower.as_str(), "run_command" | "bash" | "exec") {
        let cmd = args
            .get("CommandLine")
            .or_else(|| args.get("command"))
            .or_else(|| args.get("cmd"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if cmd.is_empty() {
            return 0;
        }
        if let Some(dest) = extract_git_clone_dest(cmd, cwd) {
            if looks_like_temp_path(&dest, allowlist_roots)
                && register_resource_in_dir(
                    ledger_dir,
                    RegisterResourceInput {
                        session_id: session_id.to_string(),
                        kind: ResourceKind::TempClone,
                        disposition: Some(ResourceDisposition::Ephemeral),
                        id: None,
                        path: Some(dest),
                        pid: None,
                        port: None,
                        command: Some(cmd.to_string()),
                        container_id: None,
                        purpose: "PostToolUse git clone 临时仓库".to_string(),
                    },
                )
                .is_ok()
            {
                recorded += 1;
            }
        }
        if let Some((cid, port)) = extract_docker_container(cmd) {
            if register_resource_in_dir(
                ledger_dir,
                RegisterResourceInput {
                    session_id: session_id.to_string(),
                    kind: ResourceKind::DockerContainer,
                    disposition: Some(ResourceDisposition::Ephemeral),
                    id: None,
                    path: None,
                    pid: None,
                    port,
                    command: Some(cmd.to_string()),
                    container_id: Some(cid),
                    purpose: "PostToolUse docker run 实证容器".to_string(),
                },
            )
            .is_ok()
            {
                recorded += 1;
            }
        }
        let is_bg = cmd.trim_end().ends_with('&')
            || cmd.starts_with("nohup ")
            || cmd.starts_with("setsid ");
        if is_bg
            && register_resource_in_dir(
                ledger_dir,
                RegisterResourceInput {
                    session_id: session_id.to_string(),
                    kind: ResourceKind::VerifyProcess,
                    disposition: Some(ResourceDisposition::Ephemeral),
                    id: None,
                    path: None,
                    pid: None,
                    port: extract_port_from_cmd(cmd),
                    command: Some(cmd.to_string()),
                    container_id: None,
                    purpose: "PostToolUse 后台实证进程".to_string(),
                },
            )
            .is_ok()
        {
            recorded += 1;
        }
        for tmp_target in extract_shell_temp_targets(cmd, allowlist_roots) {
            if register_resource_in_dir(
                ledger_dir,
                RegisterResourceInput {
                    session_id: session_id.to_string(),
                    kind: ResourceKind::TempFile,
                    disposition: Some(ResourceDisposition::Ephemeral),
                    id: None,
                    path: Some(tmp_target),
                    pid: None,
                    port: None,
                    command: Some(cmd.to_string()),
                    container_id: None,
                    purpose: "PostToolUse shell 写入临时文件".to_string(),
                },
            )
            .is_ok()
            {
                recorded += 1;
            }
        }
    }
    recorded
}

pub(super) fn check_pid_status(pid: u32, expected_cmd: Option<&str>) -> (bool, Option<bool>) {
    if pid == 0 {
        return (false, None);
    }
    let expected_tok = expected_cmd
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|exp| {
            exp.split_whitespace()
                .next()
                .unwrap_or("")
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        });
    if let Some(cmdline) = crate::platform::process_cmdline(pid) {
        let live_cmd = cmdline.to_ascii_lowercase();
        let matches = expected_tok
            .as_deref()
            .map(|tok| tok.is_empty() || live_cmd.contains(tok));
        return (true, matches);
    }
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::new()),
    );
    let target = Pid::from_u32(pid);
    sys.refresh_process(target);
    let Some(proc_info) = sys.process(target) else {
        return (false, None);
    };
    let live_cmd = proc_info.cmd().join(" ").to_ascii_lowercase();
    let live_name = proc_info.name().to_ascii_lowercase();
    let matches = expected_tok
        .as_deref()
        .map(|tok| tok.is_empty() || live_cmd.contains(tok) || live_name.contains(tok));
    (true, matches)
}

fn is_port_listening(port: u16) -> Option<bool> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    Some(TcpStream::connect_timeout(&addr, Duration::from_millis(20)).is_ok())
}

fn check_docker_running(container_id: &str) -> Option<bool> {
    if cfg!(test) {
        return None;
    }
    let out = Command::new("docker")
        .args(["inspect", "-f", "{{.State.Running}}", container_id])
        .output()
        .ok()?;
    if !out.status.success() {
        return Some(false);
    }
    Some(String::from_utf8_lossy(&out.stdout).trim() == "true")
}

/// 审计会话中仍处于 `active` 状态的资源是否真实残留。
pub fn audit_session_residue_in_dir(
    ledger_dir: &Path,
    session_id: &str,
) -> Result<SessionResidueAuditReport> {
    let safe_sid = sanitize_session_id(session_id)?;
    let entries = load_session_resources(ledger_dir, &safe_sid)?;
    let total_entries = entries.len();
    let mut items = Vec::new();
    let mut active_count = 0usize;
    let mut live_residue_count = 0usize;

    for e in entries {
        if e.status != ResourceStatus::Active {
            continue;
        }
        active_count += 1;
        let path_exists = e.path.as_deref().map(|p| Path::new(p).exists() || fs::symlink_metadata(p).is_ok());
        let (pid_alive, pid_matches_cmd) = match e.pid {
            Some(pid) => {
                let (alive, matched) = check_pid_status(pid, e.command.as_deref());
                (Some(alive), matched)
            }
            None => (None, None),
        };
        let port_listening = e.port.and_then(is_port_listening);
        let container_running = e.container_id.as_deref().and_then(check_docker_running);
        let residue_live = path_exists == Some(true)
            || (pid_alive == Some(true) && pid_matches_cmd != Some(false))
            || port_listening == Some(true)
            || container_running == Some(true);
        if residue_live {
            live_residue_count += 1;
        }
        let mut details = Vec::new();
        if let Some(ex) = path_exists {
            details.push(format!("path_exists={}", ex));
        }
        if let Some(al) = pid_alive {
            details.push(format!("pid_alive={}", al));
        }
        if let Some(m) = pid_matches_cmd {
            details.push(format!("cmd_match={}", m));
        }
        if let Some(pl) = port_listening {
            details.push(format!("port_listening={}", pl));
        }
        if let Some(cr) = container_running {
            details.push(format!("container_running={}", cr));
        }
        items.push(ResourceAuditItem {
            id: e.id,
            kind: e.kind,
            disposition: e.disposition,
            path: e.path,
            pid: e.pid,
            port: e.port,
            container_id: e.container_id,
            path_exists,
            pid_alive,
            pid_matches_cmd,
            port_listening,
            container_running,
            residue_live,
            detail: if details.is_empty() {
                "仅记录命令特征，待人工确认".to_string()
            } else {
                details.join(", ")
            },
        });
    }

    Ok(SessionResidueAuditReport {
        session_id: safe_sid,
        total_entries,
        active_count,
        live_residue_count,
        items,
    })
}

pub fn audit_session_residue(session_id: &str) -> Result<SessionResidueAuditReport> {
    audit_session_residue_in_dir(&default_ledger_dir(), session_id)
}

pub fn format_residue_warning(report: &SessionResidueAuditReport) -> Option<String> {
    if report.active_count == 0 {
        return None;
    }
    Some(format!(
        "会话 [{}] 仍有 {} 条未清理临时资源记录（实测存活残留 {} 条）；可执行 `agent-body body session reclaim {}` 预览或追加 `--apply` 分级回收。",
        report.session_id, report.active_count, report.live_residue_count, report.session_id
    ))
}


/// 扫描超期且仍含 `active` 残留的会话账本（默认只读，供 GC 与调度器使用）。
pub fn scan_stale_ledgers(ledger_dir: &Path, max_age_hours: u64) -> Vec<StaleLedgerSummary> {
    let Ok(rd) = fs::read_dir(ledger_dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }
        let Some(sid) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let age_hours = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|mt| now.duration_since(mt).ok())
            .map(|d| d.as_secs_f64() / 3600.0)
            .unwrap_or(0.0);
        if age_hours < max_age_hours as f64 {
            continue;
        }
        if let Ok(audit) = audit_session_residue_in_dir(ledger_dir, sid) {
            if audit.active_count > 0 {
                out.push(StaleLedgerSummary {
                    session_id: sid.to_string(),
                    ledger_path: path.to_string_lossy().to_string(),
                    age_hours,
                    active_count: audit.active_count,
                    live_residue_count: audit.live_residue_count,
                });
            }
        }
    }
    out.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_shell_temp_targets_ignores_cp_mv_source_paths() {
        let roots = vec![PathBuf::from("/tmp")];
        let targets = extract_shell_temp_targets(
            "cp /tmp/important_source.rs /tmp/copy_dst.rs && mv -f /tmp/src_data.txt /tmp/dst_data.txt",
            &roots,
        );
        assert!(targets.contains(&"/tmp/copy_dst.rs".to_string()));
        assert!(targets.contains(&"/tmp/dst_data.txt".to_string()));
        assert!(!targets.contains(&"/tmp/important_source.rs".to_string()));
        assert!(!targets.contains(&"/tmp/src_data.txt".to_string()));

        let t_targets = extract_shell_temp_targets("cp -t /tmp/out_dir /tmp/real_src.rs", &roots);
        assert_eq!(t_targets, vec!["/tmp/out_dir".to_string()]);
    }
}

