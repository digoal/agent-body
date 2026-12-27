use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use chrono::Utc;

use crate::scanner::metadata::SecretRedactor;
use super::{
    append_entry, audit_session_residue, check_pid_status, default_ledger_dir,
    default_note_dir, default_temp_allowlist_roots, is_strictly_inside_allowlist,
    load_session_resources, register_resource, sanitize_session_id, slugify,
    EphemeralResourceEntry, ReclaimActionItem, RegisterResourceInput,
    ResourceDisposition, ResourceKind, ResourceStatus, SessionReclaimReport,
};

fn send_sigterm_safe(pid: u32) -> Result<String> {
    crate::platform::terminate_pid_graceful(pid)
}

fn is_valid_container_id(cid: &str) -> bool {
    !cid.is_empty()
        && !cid.starts_with('-')
        && cid.len() <= 128
        && cid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn stop_container_best_effort(cid: &str) -> String {
    if !is_valid_container_id(cid) {
        return format!("停容器跳过：非法 container_id `{}`", cid);
    }
    match Command::new("docker").args(["stop", cid]).output() {
        Ok(out) if out.status.success() => format!("已停止容器 {}", cid),
        Ok(out) => format!(
            "停容器降级跳过 ({}): {}",
            cid,
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(err) => format!("Docker 不可用（降级跳过 {}）: {}", cid, err),
    }
}

fn write_reusable_env_note(note_dir: &Path, entry: &EphemeralResourceEntry) -> Result<PathBuf> {
    fs::create_dir_all(note_dir)
        .with_context(|| format!("创建备忘笔记目录失败: {:?}", note_dir))?;
    let date = Utc::now().format("%Y%m%d").to_string();
    let slug = slugify(&entry.purpose);
    let cleaned_id: String = entry
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let short_id = if cleaned_id.is_empty() {
        "00000000".to_string()
    } else if cleaned_id.len() > 8 {
        cleaned_id[cleaned_id.len() - 8..].to_string()
    } else {
        cleaned_id
    };
    let stem = format!("env-{}-{}-{}", slug, date, short_id);
    let purpose = SecretRedactor::redact(&entry.purpose);
    let cmd = entry
        .command
        .as_deref()
        .map(SecretRedactor::redact)
        .unwrap_or_else(|| "-".to_string());
    let path_str = entry
        .path
        .as_deref()
        .map(SecretRedactor::redact)
        .unwrap_or_else(|| "-".to_string());
    let container_str = entry
        .container_id
        .as_deref()
        .map(SecretRedactor::redact)
        .unwrap_or_else(|| "-".to_string());
    let port_str = entry
        .port
        .map(|p| p.to_string())
        .unwrap_or_else(|| "-".to_string());
    let pid_str = entry
        .pid
        .map(|p| p.to_string())
        .unwrap_or_else(|| "-".to_string());
    let body = format!(
        "# 可复用实证环境备忘：{purpose}\n\n\
- **会话 ID**: `{sid}`\n\
- **资源 ID**: `{rid}`\n\
- **归档时间**: {ts}\n\
- **状态**: `parked_with_note`（已记录备忘并停服防空转）\n\n\
## 物料清单与位置\n\n\
- **路径**: `{path}`\n\
- **监听端口**: `{port}`\n\
- **原进程 PID**: `{pid}`\n\
- **容器 ID**: `{container}`\n\n\
## 启动 / 复用命令（已脱敏）\n\n\
```bash\n{cmd}\n```\n",
        purpose = purpose,
        sid = entry.session_id,
        rid = entry.id,
        ts = Utc::now().to_rfc3339(),
        path = path_str,
        port = port_str,
        pid = pid_str,
        container = container_str,
        cmd = cmd,
    );
    let mut written_path: Option<PathBuf> = None;
    for seq in 1..=1000usize {
        let filename = if seq == 1 {
            format!("{}.md", stem)
        } else {
            format!("{}-{}.md", stem, seq)
        };
        let candidate = note_dir.join(filename);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(body.as_bytes())
                    .with_context(|| format!("写入备忘笔记失败: {:?}", candidate))?;
                written_path = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e).with_context(|| format!("创建备忘笔记失败: {:?}", candidate));
            }
        }
    }
    written_path.ok_or_else(|| anyhow::anyhow!("备忘笔记同名碰撞超过 1000 次: {}", stem))
}

fn mark_status(
    ledger_dir: &Path,
    entry: &EphemeralResourceEntry,
    status: ResourceStatus,
) -> Result<()> {
    let mut updated = entry.clone();
    updated.status = status;
    updated.updated_at = Utc::now().to_rfc3339();
    append_entry(ledger_dir, &updated)
}

fn resolve_with_existing_prefix(path: &Path) -> Result<PathBuf> {
    let mut cur = path.to_path_buf();
    let mut suffix = Vec::new();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        if !cur.pop() {
            break;
        }
    }
    let mut resolved = fs::canonicalize(&cur).unwrap_or(cur);
    for comp in suffix.into_iter().rev() {
        resolved.push(comp);
    }
    Ok(resolved)
}

fn validate_safe_note_dir(note_dir: &Path) -> Result<PathBuf> {
    use std::path::Component;
    if note_dir.as_os_str().is_empty() || !note_dir.is_absolute() {
        bail!("note_dir 必须是有效的绝对路径: {}", note_dir.display());
    }
    if note_dir.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!("note_dir 禁止包含 `..` 路径穿越段: {}", note_dir.display());
    }
    if let Ok(meta) = fs::symlink_metadata(note_dir) {
        if meta.file_type().is_symlink() {
            bail!("note_dir 禁止为符号链接: {}", note_dir.display());
        }
    }
    let resolved = resolve_with_existing_prefix(note_dir)?;
    let canon_note_base = resolve_with_existing_prefix(&default_note_dir())?;
    let in_default_note_dir = resolved == canon_note_base || resolved.starts_with(&canon_note_base);
    let temp_roots = default_temp_allowlist_roots();
    let in_temp_root = temp_roots.iter().any(|root| {
        let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        resolved.starts_with(&canon_root) && resolved != canon_root
    });
    if !in_default_note_dir && !in_temp_root {
        bail!(
            "note_dir 超出允许的备忘目录范围（仅允许 default_note_dir 或受控临时目录）: {}",
            note_dir.display()
        );
    }
    // 禁止允许根目录下任意已存在中间子路径为符号链接
    let anchor = if in_default_note_dir {
        Some(canon_note_base)
    } else {
        temp_roots
            .iter()
            .map(|root| fs::canonicalize(root).unwrap_or_else(|_| root.clone()))
            .find(|r| resolved.starts_with(r) && resolved != *r)
    };
    if let Some(base) = anchor {
        if let Ok(rel) = resolved.strip_prefix(&base) {
            let mut probe = base.clone();
            for comp in rel.components() {
                probe.push(comp);
                if let Ok(meta) = fs::symlink_metadata(&probe) {
                    if meta.file_type().is_symlink() {
                        bail!("note_dir 路径包含符号链接子项: {}", probe.display());
                    }
                }
            }
        }
    }
    Ok(resolved)
}

/// 分级回收指定会话的 `active` 资源（默认 `dry_run = true`）。
pub fn reclaim_session_with_options(
    ledger_dir: &Path,
    session_id: &str,
    dry_run: bool,
    note_dir: Option<&Path>,
    allowlist_roots: &[PathBuf],
) -> Result<SessionReclaimReport> {
    let safe_sid = sanitize_session_id(session_id)?;
    let entries = load_session_resources(ledger_dir, &safe_sid)?;
    let resolved_note_dir = match note_dir {
        Some(nd) => validate_safe_note_dir(nd)?,
        None => default_note_dir(),
    };
    let mut items = Vec::new();
    let mut processed_count = 0usize;
    let mut cleaned_count = 0usize;
    let mut parked_count = 0usize;
    let mut skipped_count = 0usize;

    for e in entries {
        if e.status != ResourceStatus::Active {
            continue;
        }
        processed_count += 1;
        let target = e
            .path
            .clone()
            .or_else(|| e.container_id.clone())
            .or_else(|| e.pid.map(|p| format!("pid:{}", p)))
            .unwrap_or_else(|| e.id.clone());

        if e.disposition == ResourceDisposition::ReusableEnv {
            let trimmed_cid = e
                .container_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if dry_run {
                let mut reason =
                    "dry-run：将生成脱敏备忘笔记并优雅停止对应服务进程".to_string();
                if let Some(cid) = trimmed_cid {
                    if is_valid_container_id(cid) {
                        reason.push_str(&format!("，并停止容器 `{}`", cid));
                    } else {
                        reason.push_str(&format!("（检测到非法容器 ID `{}`，将跳过停容器）", cid));
                    }
                }
                items.push(ReclaimActionItem {
                    id: e.id,
                    kind: e.kind,
                    disposition: e.disposition,
                    target,
                    action: "would_park_with_note".to_string(),
                    outcome: "dry_run".to_string(),
                    note_path: Some(resolved_note_dir.to_string_lossy().to_string()),
                    reason,
                });
                continue;
            }
            let note_path = write_reusable_env_note(&resolved_note_dir, &e)?;
            let mut note_reason = format!("已写入脱敏备忘笔记: {}", note_path.display());
            if let Some(pid) = e.pid {
                let (alive, matched) = check_pid_status(pid, e.command.as_deref());
                if alive && matched != Some(false) {
                    match send_sigterm_safe(pid) {
                        Ok(msg) => note_reason.push_str(&format!("; {}", msg)),
                        Err(err) => note_reason.push_str(&format!("; 停服跳过: {}", err)),
                    }
                } else if alive {
                    note_reason.push_str("; PID 复用保护：命令行不匹配，未发信号");
                }
            }
            if let Some(cid) = trimmed_cid {
                note_reason.push_str(&format!("; {}", stop_container_best_effort(cid)));
            }
            mark_status(ledger_dir, &e, ResourceStatus::ParkedWithNote)?;
            parked_count += 1;
            items.push(ReclaimActionItem {
                id: e.id,
                kind: e.kind,
                disposition: e.disposition,
                target,
                action: "park_with_note".to_string(),
                outcome: "parked_with_note".to_string(),
                note_path: Some(note_path.to_string_lossy().to_string()),
                reason: note_reason,
            });
            continue;
        }

        match e.kind {
            ResourceKind::TempFile | ResourceKind::TempClone => {
                let raw_path = e.path.as_deref().unwrap_or("");
                if raw_path.is_empty() {
                    skipped_count += 1;
                    if !dry_run {
                        mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                    }
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "skip_missing_path".to_string(),
                        outcome: "skipped".to_string(),
                        note_path: None,
                        reason: "条目缺少路径，拒绝猜测删除".to_string(),
                    });
                    continue;
                }
                let path_obj = Path::new(raw_path);
                let canon_opt = is_strictly_inside_allowlist(path_obj, allowlist_roots)?;
                let Some(canon_path) = canon_opt else {
                    skipped_count += 1;
                    if !dry_run {
                        mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                    }
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "skip_outside_allowlist".to_string(),
                        outcome: "skipped".to_string(),
                        note_path: None,
                        reason: "安全护栏拒绝：路径不在临时根目录白名单内或等于根目录本身".to_string(),
                    });
                    continue;
                };
                if dry_run {
                    let act = if canon_path.is_dir() {
                        "would_remove_dir"
                    } else {
                        "would_remove_file"
                    };
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target: canon_path.to_string_lossy().to_string(),
                        action: act.to_string(),
                        outcome: "dry_run".to_string(),
                        note_path: None,
                        reason: "dry-run：路径位于白名单内，--apply 将执行清理".to_string(),
                    });
                } else {
                    let reason = if !canon_path.exists() {
                        "路径已不存在，标记为 cleaned".to_string()
                    } else if canon_path.is_dir() {
                        fs::remove_dir_all(&canon_path)
                            .with_context(|| format!("删除临时目录失败: {:?}", canon_path))?;
                        "已安全删除白名单内临时目录".to_string()
                    } else {
                        fs::remove_file(&canon_path)
                            .with_context(|| format!("删除临时文件失败: {:?}", canon_path))?;
                        "已安全删除白名单内临时文件".to_string()
                    };
                    mark_status(ledger_dir, &e, ResourceStatus::Cleaned)?;
                    cleaned_count += 1;
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target: canon_path.to_string_lossy().to_string(),
                        action: "remove_temp_path".to_string(),
                        outcome: "cleaned".to_string(),
                        note_path: None,
                        reason,
                    });
                }
            }
            ResourceKind::VerifyProcess => {
                let Some(pid) = e.pid else {
                    skipped_count += 1;
                    if !dry_run {
                        mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                    }
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "skip_no_pid".to_string(),
                        outcome: "skipped".to_string(),
                        note_path: None,
                        reason: "未记录 PID，安全跳过".to_string(),
                    });
                    continue;
                };
                let (alive, matched) = check_pid_status(pid, e.command.as_deref());
                if !alive {
                    if !dry_run {
                        mark_status(ledger_dir, &e, ResourceStatus::Cleaned)?;
                        cleaned_count += 1;
                    }
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: if dry_run { "would_mark_gone" } else { "mark_gone" }.to_string(),
                        outcome: if dry_run { "dry_run" } else { "cleaned" }.to_string(),
                        note_path: None,
                        reason: format!("pid={} 已退出", pid),
                    });
                } else if matched == Some(false) {
                    skipped_count += 1;
                    if !dry_run {
                        mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                    }
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "skip_pid_mismatch".to_string(),
                        outcome: "skipped".to_string(),
                        note_path: None,
                        reason: format!("PID 复用保护：pid={} 当前命令行与登记特征不一致", pid),
                    });
                } else if dry_run {
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "would_sigterm_pid".to_string(),
                        outcome: "dry_run".to_string(),
                        note_path: None,
                        reason: format!("dry-run：将向 pid={} 发送 SIGTERM", pid),
                    });
                } else {
                    let msg = send_sigterm_safe(pid)?;
                    mark_status(ledger_dir, &e, ResourceStatus::Cleaned)?;
                    cleaned_count += 1;
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "sigterm_pid".to_string(),
                        outcome: "cleaned".to_string(),
                        note_path: None,
                        reason: msg,
                    });
                }
            }
            ResourceKind::DockerContainer => {
                let cid = e.container_id.as_deref().map(str::trim).unwrap_or("");
                if cid.is_empty() || !is_valid_container_id(cid) {
                    skipped_count += 1;
                    if !dry_run {
                        mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                    }
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: if cid.is_empty() {
                            "skip_no_container"
                        } else {
                            "skip_invalid_container"
                        }
                        .to_string(),
                        outcome: "skipped".to_string(),
                        note_path: None,
                        reason: if cid.is_empty() {
                            "缺少 container_id，安全跳过".to_string()
                        } else {
                            format!("非法 container_id `{}`，拒绝执行 docker stop", cid)
                        },
                    });
                } else if dry_run {
                    items.push(ReclaimActionItem {
                        id: e.id,
                        kind: e.kind,
                        disposition: e.disposition,
                        target,
                        action: "would_docker_stop".to_string(),
                        outcome: "dry_run".to_string(),
                        note_path: None,
                        reason: format!("dry-run：将尝试 `docker stop {}`", cid),
                    });
                } else {
                    match Command::new("docker").args(["stop", cid]).output() {
                        Ok(out) if out.status.success() => {
                            mark_status(ledger_dir, &e, ResourceStatus::Cleaned)?;
                            cleaned_count += 1;
                            items.push(ReclaimActionItem {
                                id: e.id,
                                kind: e.kind,
                                disposition: e.disposition,
                                target,
                                action: "docker_stop".to_string(),
                                outcome: "cleaned".to_string(),
                                note_path: None,
                                reason: format!("已停止容器 {}", cid),
                            });
                        }
                        Ok(out) => {
                            skipped_count += 1;
                            mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                            items.push(ReclaimActionItem {
                                id: e.id,
                                kind: e.kind,
                                disposition: e.disposition,
                                target,
                                action: "docker_stop_failed".to_string(),
                                outcome: "skipped".to_string(),
                                note_path: None,
                                reason: format!(
                                    "docker stop 失败（降级跳过）: {}",
                                    String::from_utf8_lossy(&out.stderr).trim()
                                ),
                            });
                        }
                        Err(err) => {
                            skipped_count += 1;
                            mark_status(ledger_dir, &e, ResourceStatus::Skipped)?;
                            items.push(ReclaimActionItem {
                                id: e.id,
                                kind: e.kind,
                                disposition: e.disposition,
                                target,
                                action: "docker_unavailable".to_string(),
                                outcome: "skipped".to_string(),
                                note_path: None,
                                reason: format!("Docker 不可用（降级跳过）: {}", err),
                            });
                        }
                    }
                }
            }
            ResourceKind::ReusableEnv => {
                // handled above via disposition
            }
        }
    }

    Ok(SessionReclaimReport {
        session_id: safe_sid,
        dry_run,
        processed_count,
        cleaned_count,
        parked_count,
        skipped_count,
        items,
    })
}

pub fn reclaim_session(
    session_id: &str,
    dry_run: bool,
    note_dir: Option<&Path>,
    allowlist_roots: Option<&[PathBuf]>,
) -> Result<SessionReclaimReport> {
    let owned_defaults;
    let roots = match allowlist_roots {
        Some(r) => r,
        None => {
            owned_defaults = default_temp_allowlist_roots();
            &owned_defaults
        }
    };
    reclaim_session_with_options(&default_ledger_dir(), session_id, dry_run, note_dir, roots)
}


/// 供 `body/policy.rs` 复用的 `body_state` 会话临时资源策略分类。
pub fn classify_body_state_ephemeral_action(
    state_action: &str,
    args: &serde_json::Value,
) -> Option<(String, Option<String>, bool)> {
    let target = crate::body::policy::pick_non_empty_str(
        args,
        &["path", "note_dir", "target", "session_id"],
    );
    match state_action {
        "session_resources" => Some(("session_resources".to_string(), target, true)),
        "session_register_resource" => {
            Some(("session_register_resource".to_string(), target, false))
        }
        "session_reclaim" => {
            let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
            let dry_run = !apply
                && args
                    .get("dry_run")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
            Some(("session_reclaim".to_string(), target, dry_run))
        }
        _ => None,
    }
}

/// 供 `api/mcp_tools/body_handlers.rs` 复用的 `body_state` 会话临时资源分发。
pub fn dispatch_body_state_ephemeral_action(
    action: &str,
    args: &serde_json::Value,
) -> Result<String> {
    let sid = args
        .get("session_id")
        .or_else(|| args.get("target"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("{} 需要 session_id", action))?;
    match action {
        "session_resources" => {
            let entries = load_session_resources(&default_ledger_dir(), sid)?;
            let audit = audit_session_residue(sid)?;
            Ok(serde_json::to_string_pretty(&serde_json::json!({
                "session_id": audit.session_id,
                "resources": entries,
                "audit": audit,
            }))?)
        }
        "session_register_resource" => {
            let kind_raw = args
                .get("resource_kind")
                .or_else(|| args.get("kind"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("session_register_resource 需要 resource_kind"))?;
            let disposition = args
                .get("disposition")
                .and_then(|v| v.as_str())
                .map(ResourceDisposition::parse)
                .transpose()?;
            let entry = register_resource(RegisterResourceInput {
                session_id: sid.to_string(),
                kind: ResourceKind::parse(kind_raw)?,
                disposition,
                id: args.get("resource_id").and_then(|v| v.as_str()).map(str::to_string),
                path: args.get("path").and_then(|v| v.as_str()).map(str::to_string),
                pid: args.get("pid").and_then(|v| v.as_u64()).map(|n| n as u32),
                port: args.get("port").and_then(|v| v.as_u64()).and_then(|n| u16::try_from(n).ok()),
                command: args.get("command").and_then(|v| v.as_str()).map(str::to_string),
                container_id: args.get("container_id").and_then(|v| v.as_str()).map(str::to_string),
                purpose: args.get("purpose").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            })?;
            Ok(serde_json::to_string_pretty(&entry)?)
        }
        "session_reclaim" => {
            let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
            let dry_run = !apply
                && args
                    .get("dry_run")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
            let note_dir = args
                .get("note_dir")
                .and_then(|v| v.as_str())
                .map(PathBuf::from);
            let rep = reclaim_session(sid, dry_run, note_dir.as_deref(), None)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        _ => bail!("未知会话临时资源 action: {}", action),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::capture::*;
    use super::super::audit_session_residue_in_dir;
    use super::super::register_resource_in_dir;
    use tempfile::tempdir;

    #[test]
    fn test_sanitize_session_id_blocks_path_traversal() {
        assert!(sanitize_session_id("sess-123_abc.ok").is_ok());
        for bad in ["", "../etc/passwd", "a/b", "a\\b", ".hidden", "sess\0x", "bad id"] {
            assert!(sanitize_session_id(bad).is_err(), "expected reject for {bad:?}");
        }
    }

    #[test]
    fn test_register_audit_dry_run_and_apply_with_allowlist_guard() -> Result<()> {
        let dir = tempdir()?;
        let ledger_dir = dir.path().join("ledgers");
        let allowed_tmp = dir.path().join("allowed_tmp");
        let outside_src = dir.path().join("workspace_src");
        let note_dir = dir.path().join("notes");
        fs::create_dir_all(&allowed_tmp)?;
        fs::create_dir_all(&outside_src)?;

        let tmp_file = allowed_tmp.join("scratch.log");
        let tmp_clone = allowed_tmp.join("demo_clone");
        let biz_file = outside_src.join("main.rs");
        fs::write(&tmp_file, "temp")?;
        fs::create_dir_all(&tmp_clone)?;
        fs::write(tmp_clone.join("README.md"), "clone")?;
        fs::write(&biz_file, "fn main() {}")?;

        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-a".to_string(),
                kind: ResourceKind::TempFile,
                disposition: None,
                id: None,
                path: Some(tmp_file.to_string_lossy().to_string()),
                pid: None,
                port: None,
                command: None,
                container_id: None,
                purpose: "测试临时文件".to_string(),
            },
        )?;
        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-a".to_string(),
                kind: ResourceKind::TempClone,
                disposition: None,
                id: None,
                path: Some(tmp_clone.to_string_lossy().to_string()),
                pid: None,
                port: None,
                command: None,
                container_id: None,
                purpose: "测试临时克隆".to_string(),
            },
        )?;
        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-a".to_string(),
                kind: ResourceKind::TempFile,
                disposition: None,
                id: None,
                path: Some(biz_file.to_string_lossy().to_string()),
                pid: None,
                port: None,
                command: None,
                container_id: None,
                purpose: "越界业务源码".to_string(),
            },
        )?;

        let audit = audit_session_residue_in_dir(&ledger_dir, "sess-a")?;
        assert_eq!(audit.active_count, 3);
        assert_eq!(audit.live_residue_count, 3);

        let roots = vec![allowed_tmp.clone()];
        let dry = reclaim_session_with_options(&ledger_dir, "sess-a", true, Some(&note_dir), &roots)?;
        assert!(dry.dry_run);
        assert_eq!(dry.cleaned_count, 0);
        assert_eq!(dry.skipped_count, 1);
        assert!(tmp_file.exists());
        assert!(tmp_clone.exists());
        assert!(biz_file.exists());

        let applied = reclaim_session_with_options(&ledger_dir, "sess-a", false, Some(&note_dir), &roots)?;
        assert!(!applied.dry_run);
        assert_eq!(applied.cleaned_count, 2);
        assert_eq!(applied.skipped_count, 1);
        assert!(!tmp_file.exists());
        assert!(!tmp_clone.exists());
        assert!(biz_file.exists(), "白名单外业务源码必须保留");

        let merged = load_session_resources(&ledger_dir, "sess-a")?;
        assert_eq!(merged.iter().filter(|e| e.status == ResourceStatus::Cleaned).count(), 2);
        assert_eq!(merged.iter().filter(|e| e.status == ResourceStatus::Skipped).count(), 1);
        Ok(())
    }

    #[test]
    fn test_reusable_env_parks_with_redacted_note() -> Result<()> {
        let dir = tempdir()?;
        let ledger_dir = dir.path().join("ledgers");
        let note_dir = dir.path().join("notes");
        let allowed_tmp = dir.path().join("allowed_tmp");
        fs::create_dir_all(&allowed_tmp)?;

        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-env".to_string(),
                kind: ResourceKind::ReusableEnv,
                disposition: Some(ResourceDisposition::ReusableEnv),
                id: None,
                path: Some(allowed_tmp.to_string_lossy().to_string()),
                pid: None,
                port: Some(54399),
                command: Some("pg_demo --api-key=sk-1234567890abcdef1234567890".to_string()),
                container_id: None,
                purpose: "PG 实证环境".to_string(),
            },
        )?;

        let rep = reclaim_session_with_options(
            &ledger_dir,
            "sess-env",
            false,
            Some(&note_dir),
            &[allowed_tmp],
        )?;
        assert_eq!(rep.parked_count, 1);
        let note_path = rep.items[0].note_path.as_deref().expect("note path");
        let note_content = fs::read_to_string(note_path)?;
        assert!(note_path.contains("env-") && note_path.ends_with(".md"));
        assert!(!note_content.contains("sk-1234567890abcdef1234567890"));
        assert!(note_content.contains("54399"));

        let merged = load_session_resources(&ledger_dir, "sess-env")?;
        assert_eq!(merged[0].status, ResourceStatus::ParkedWithNote);
        Ok(())
    }

    #[test]
    fn test_capture_from_post_tool_detects_clone_docker_and_temp_write() -> Result<()> {
        let dir = tempdir()?;
        let ledger_dir = dir.path().join("ledgers");
        let allowed_tmp = dir.path().join("tmp_box");
        fs::create_dir_all(&allowed_tmp)?;
        let roots = vec![allowed_tmp.clone()];

        let clone_dest = allowed_tmp.join("repo-x");
        let c1 = capture_from_post_tool_in_dir(
            "run_command",
            &serde_json::json!({
                "CommandLine": format!("git clone https://example.com/a/b.git {}", clone_dest.display())
            }),
            "sess-cap",
            None,
            &ledger_dir,
            &roots,
        );
        assert_eq!(c1, 1);

        let c2 = capture_from_post_tool_in_dir(
            "run_command",
            &serde_json::json!({
                "CommandLine": "docker run -d --name demo-pg -p 15432:5432 postgres:16"
            }),
            "sess-cap",
            None,
            &ledger_dir,
            &roots,
        );
        assert_eq!(c2, 1);

        let tmp_write = allowed_tmp.join("out.txt");
        let c3 = capture_from_post_tool_in_dir(
            "write_file",
            &serde_json::json!({ "Path": tmp_write.to_string_lossy() }),
            "sess-cap",
            None,
            &ledger_dir,
            &roots,
        );
        assert_eq!(c3, 1);

        let entries = load_session_resources(&ledger_dir, "sess-cap")?;
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().any(|e| e.kind == ResourceKind::TempClone));
        assert!(entries.iter().any(|e| e.kind == ResourceKind::DockerContainer && e.port == Some(15432)));
        assert!(entries.iter().any(|e| e.kind == ResourceKind::TempFile));
        Ok(())
    }

    #[test]
    fn test_reclaim_refuses_allowlist_root_itself() -> Result<()> {
        let dir = tempdir()?;
        let ledger_dir = dir.path().join("ledgers");
        let allowed_tmp = dir.path().join("allowed_tmp");
        fs::create_dir_all(&allowed_tmp)?;
        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-root".to_string(),
                kind: ResourceKind::TempClone,
                disposition: None,
                id: None,
                path: Some(allowed_tmp.to_string_lossy().to_string()),
                pid: None,
                port: None,
                command: None,
                container_id: None,
                purpose: "试图删除白名单根目录".to_string(),
            },
        )?;
        let rep = reclaim_session_with_options(
            &ledger_dir,
            "sess-root",
            false,
            None,
            std::slice::from_ref(&allowed_tmp),
        )?;
        assert_eq!(rep.skipped_count, 1);
        assert!(allowed_tmp.exists());
        Ok(())
    }

    #[test]
    fn test_policy_and_envelope_classification_for_session_actions() {
        let r = crate::body::policy::classify_mcp_action(
            "body_state",
            &serde_json::json!({ "action": "session_resources", "session_id": "s1" }),
        )
        .expect("resources classified");
        assert_eq!(r.0, "session_resources");
        assert!(r.2);
        let env_r = crate::body::AutonomyEnvelope::evaluate(&r.0, r.1.as_deref(), r.2);
        assert_eq!(env_r.level, crate::body::AutonomyLevel::L0Observe);
        assert!(env_r.allowed);

        let reg = crate::body::policy::classify_mcp_action(
            "body_state",
            &serde_json::json!({ "action": "session_register_resource", "session_id": "s1" }),
        )
        .expect("register classified");
        assert_eq!(reg.0, "session_register_resource");
        let env_reg = crate::body::AutonomyEnvelope::evaluate(&reg.0, reg.1.as_deref(), reg.2);
        assert_eq!(env_reg.level, crate::body::AutonomyLevel::L1Autonomic);
        assert!(env_reg.allowed);

        let rec_dry = crate::body::policy::classify_mcp_action(
            "body_state",
            &serde_json::json!({ "action": "session_reclaim", "session_id": "s1" }),
        )
        .expect("reclaim dry classified");
        assert!(rec_dry.2);
        let env_dry = crate::body::AutonomyEnvelope::evaluate(&rec_dry.0, rec_dry.1.as_deref(), rec_dry.2);
        assert_eq!(env_dry.level, crate::body::AutonomyLevel::L2Supervised);
        assert!(env_dry.allowed);

        let rec_apply = crate::body::policy::classify_mcp_action(
            "body_state",
            &serde_json::json!({ "action": "session_reclaim", "session_id": "s1", "apply": true }),
        )
        .expect("reclaim apply classified");
        assert!(!rec_apply.2);
        let env_apply =
            crate::body::AutonomyEnvelope::evaluate(&rec_apply.0, rec_apply.1.as_deref(), rec_apply.2);
        assert_eq!(env_apply.level, crate::body::AutonomyLevel::L2Supervised);
        assert!(!env_apply.allowed);
        assert!(env_apply.requires_confirmation);
    }

    #[test]
    fn test_same_day_same_slug_notes_do_not_overwrite() -> Result<()> {
        let dir = tempdir()?;
        let ledger_dir = dir.path().join("ledgers");
        let note_dir = dir.path().join("notes");
        let allowed_tmp = dir.path().join("allowed_tmp");
        fs::create_dir_all(&allowed_tmp)?;

        for (id, port) in [("res-env-aaaa1111", 54401), ("res-env-bbbb2222", 54402)] {
            register_resource_in_dir(
                &ledger_dir,
                RegisterResourceInput {
                    session_id: "sess-dup-note".to_string(),
                    kind: ResourceKind::ReusableEnv,
                    disposition: Some(ResourceDisposition::ReusableEnv),
                    id: Some(id.to_string()),
                    path: Some(allowed_tmp.to_string_lossy().to_string()),
                    pid: None,
                    port: Some(port),
                    command: Some(format!("pg_demo --port {}", port)),
                    container_id: None,
                    purpose: "同日同 slug 实证环境".to_string(),
                },
            )?;
        }

        let rep = reclaim_session_with_options(
            &ledger_dir,
            "sess-dup-note",
            false,
            Some(&note_dir),
            &[allowed_tmp],
        )?;
        assert_eq!(rep.parked_count, 2);
        let p1 = rep.items[0].note_path.as_deref().expect("note path 1");
        let p2 = rep.items[1].note_path.as_deref().expect("note path 2");
        assert_ne!(p1, p2, "同日同 slug 不应覆盖前一份笔记");
        let c1 = fs::read_to_string(p1)?;
        let c2 = fs::read_to_string(p2)?;
        assert!(c1.contains("54401") && !c1.contains("54402"));
        assert!(c2.contains("54402") && !c2.contains("54401"));
        Ok(())
    }

    #[test]
    fn test_reusable_env_container_id_validation_and_dry_run() -> Result<()> {
        assert!(is_valid_container_id("pg-demo_1.0"));
        for bad in ["", "-f", "--all", "pg;rm", "pg id", "pg$(id)"] {
            assert!(!is_valid_container_id(bad), "expected reject for {bad:?}");
        }
        let dir = tempdir()?;
        let ledger_dir = dir.path().join("ledgers");
        let note_dir = dir.path().join("notes");
        let allowed_tmp = dir.path().join("allowed_tmp");
        fs::create_dir_all(&allowed_tmp)?;
        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-cid".to_string(),
                kind: ResourceKind::ReusableEnv,
                disposition: Some(ResourceDisposition::ReusableEnv),
                id: Some("cid-valid".to_string()),
                path: None,
                pid: None,
                port: Some(15433),
                command: None,
                container_id: Some("ab-test-nonexistent-pg".to_string()),
                purpose: "有效容器环境".to_string(),
            },
        )?;
        register_resource_in_dir(
            &ledger_dir,
            RegisterResourceInput {
                session_id: "sess-cid".to_string(),
                kind: ResourceKind::ReusableEnv,
                disposition: Some(ResourceDisposition::ReusableEnv),
                id: Some("cid-bad".to_string()),
                path: None,
                pid: None,
                port: Some(15434),
                command: None,
                container_id: Some("--help;id".to_string()),
                purpose: "非法容器环境".to_string(),
            },
        )?;
        let dry = reclaim_session_with_options(&ledger_dir, "sess-cid", true, Some(&note_dir), std::slice::from_ref(&allowed_tmp))?;
        assert!(dry.items[0].reason.contains("ab-test-nonexistent-pg"));
        assert!(dry.items[1].reason.contains("非法容器 ID"));
        let applied = reclaim_session_with_options(&ledger_dir, "sess-cid", false, Some(&note_dir), &[allowed_tmp])?;
        assert_eq!(applied.parked_count, 2);
        assert!(applied.items[1].reason.contains("非法 container_id"));
        Ok(())
    }

    #[test]
    fn test_check_pid_status_preserves_reuse_protection() {
        let my_pid = std::process::id();
        let (alive, matched) = check_pid_status(my_pid, Some("__unlikely_binary_name_999__"));
        assert!(alive);
        assert_eq!(matched, Some(false));
        let (dead, dead_match) = check_pid_status(0, Some("anything"));
        assert!(!dead);
        assert_eq!(dead_match, None);
    }
}
