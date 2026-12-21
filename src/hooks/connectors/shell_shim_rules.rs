//! Shell Shim 高危命令守卫与双域规范审计中间件（RFC 24 / v1.4 B3）
//!
//! 拆离自 [`super::shell_shim`] 以保持单文件 `<1000L` 与职责内聚：
//! - [`ShellShimGuardMiddleware`]：复用 `ShellGuard` 词法破坏性/关键路径检测，并叠加
//!   `git` / `docker` / `psql` / `cargo` / `curl` 专有高危拦截与本地端口/文件协作锁冲突检测；
//! - [`ShellShimAuditMiddleware`]：在 `Observe` 阶段统一落盘 `IN_AGENT`（含 `ActionEnvelope`）
//!   及拒止时的 `OUT_OF_AGENT` 双域规范审计事件。

use serde_json::json;

use crate::audit::{AuditEventInput, AuditLogger};
use crate::hooks::bus::{
    BusContext, BusInvocation, BusVerdict, MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};
use crate::hooks::shell_guard::{
    analyze_shell_command, check_credential_read_path, check_critical_path, normalize_shell_path,
};
use crate::storage::Storage;

/// 挂接于 `ReflexPipeline` `Pre` 阶段的 Shell Shim 深度守卫中间件
pub(crate) struct ShellShimGuardMiddleware {
    pub(crate) storage: Option<Storage>,
}

impl ReflexMiddleware for ShellShimGuardMiddleware {
    fn name(&self) -> &'static str {
        "shell_shim_guard"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Pre
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let cmd = inv.target.as_str();
        let args: Vec<String> = inv
            .payload
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let cwd = inv
            .payload
            .get("cwd")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty());
        let raw_cmdline = inv
            .payload
            .get("command")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| format_cmdline(cmd, &args));

        if let Some(verdict) =
            check_shim_policy(cmd, &args, &raw_cmdline, cwd, self.storage.as_ref())
        {
            mark_deny_metadata(ctx, &verdict);
            return MiddlewareOutcome::ShortCircuit(verdict);
        }
        MiddlewareOutcome::Continue
    }
}

/// 挂接于 `ReflexPipeline` `Observe` 阶段的双域规范审计中间件
pub(crate) struct ShellShimAuditMiddleware {
    pub(crate) storage: Storage,
}

impl ReflexMiddleware for ShellShimAuditMiddleware {
    fn name(&self) -> &'static str {
        "shell_shim_audit"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Observe
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let pdp_denied = ctx
            .metadata
            .get("pdp_allowed")
            .and_then(|v| v.as_bool())
            .map(|allowed| !allowed)
            .unwrap_or(false);
        let guard_denied = ctx
            .metadata
            .get("verdict_denied")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let denied = pdp_denied || guard_denied;

        let deny_code = ctx
            .metadata
            .get("deny_code")
            .and_then(|v| v.as_str())
            .unwrap_or(if pdp_denied { "PDP_DENY" } else { "SHIM_DENY" });
        let pdp_rules_str = ctx
            .metadata
            .get("pdp_matched_rules")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let pdp_fallback_reason = if pdp_rules_str.is_empty() {
            "Blocked by central PDP policy".to_string()
        } else {
            format!("Blocked by central PDP policy (rules: {pdp_rules_str})")
        };
        let deny_reason = ctx
            .metadata
            .get("deny_reason")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                if pdp_denied {
                    pdp_fallback_reason
                } else {
                    String::new()
                }
            });
        let raw_cmdline = inv
            .payload
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or(&inv.target);
        let outcome = if denied { "blocked" } else { "success" };

        let delta = json!({
            "binary": inv.target,
            "command": raw_cmdline,
            "cwd": inv.payload.get("cwd"),
            "enforcement_tier": inv.capabilities.enforcement_tier().as_str(),
            "denied": denied,
            "deny_code": if denied { Some(deny_code) } else { None },
            "deny_reason": if denied { Some(deny_reason.as_str()) } else { None },
        });

        let mut env_copy = inv.envelope.clone();
        if denied {
            env_copy.policy = agent_body_sdk::PolicyDecision::Deny {
                reason: format!("{deny_code}: {deny_reason}"),
            };
        }

        let mut in_input = AuditEventInput::in_agent("shell_shim", "shell_command", &inv.target)
            .with_identity(&inv.identity)
            .with_trace(&inv.envelope.trace_id)
            .with_target("shell_command", raw_cmdline)
            .with_outcome(outcome)
            .with_action(env_copy.clone())
            .with_delta(delta.clone());
        in_input.actor_kind = "shell_shim".to_string();
        AuditLogger::record_best_effort(&self.storage, in_input);

        if denied {
            AuditLogger::record_best_effort(
                &self.storage,
                AuditEventInput::out_of_agent(
                    "shell_shim_guard",
                    "security",
                    "shell_shim",
                    deny_code,
                )
                .with_identity(&inv.identity)
                .with_trace(&inv.envelope.trace_id)
                .with_target("shell_command", raw_cmdline)
                .with_outcome("blocked")
                .with_action(env_copy)
                .with_delta(delta),
            );
        }

        MiddlewareOutcome::Continue
    }
}

fn mark_deny_metadata(ctx: &mut BusContext, verdict: &BusVerdict) {
    if let BusVerdict::Deny {
        code,
        reason,
        recovery_hint,
    } = verdict
    {
        ctx.metadata.insert("verdict_denied".to_string(), json!(true));
        ctx.metadata.insert("deny_code".to_string(), json!(code));
        ctx.metadata.insert("deny_reason".to_string(), json!(reason));
        ctx.metadata
            .insert("recovery_hint".to_string(), json!(recovery_hint));
    }
}

fn check_shim_policy(
    cmd: &str,
    args: &[String],
    raw_cmdline: &str,
    cwd: Option<&str>,
    storage: Option<&Storage>,
) -> Option<BusVerdict> {
    // 1. 复用 ShellGuard 关键系统/凭据写入路径检测
    let analysis = analyze_shell_command(raw_cmdline, cwd);
    if let Some((path, desc)) = analysis.critical_path_hits.first() {
        return Some(BusVerdict::Deny {
            code: "SHIM_CRITICAL_PATH".to_string(),
            reason: format!("禁止通过 `{cmd}` 写入关键系统/凭据路径 `{path}`: {desc}"),
            recovery_hint: "Target a workspace-scoped path instead of critical OS or credential files.".to_string(),
        });
    }

    // 2. 参数级凭据读取与敏感路径检查（如 `curl file:///etc/shadow`, `curl -d @~/.ssh/id_rsa`, `psql -f ~/.ssh/id_rsa`）
    for arg in args {
        for candidate in extract_path_candidates_from_arg(arg) {
            let norm = normalize_shell_path(&candidate, cwd);
            if let Some(desc) = check_credential_read_path(&candidate)
                .or_else(|| check_credential_read_path(&norm))
            {
                return Some(BusVerdict::Deny {
                    code: "SHIM_SENSITIVE_PATH".to_string(),
                    reason: format!("禁止通过 `{cmd}` 访问敏感凭据路径 `{candidate}`: {desc}"),
                    recovery_hint: "Use environment variable references or scoped test fixtures rather than reading host secrets.".to_string(),
                });
            }
        }
    }

    // 3. 首批 5 个受控命令的专有高危规则（提供精准错误码与可操作 Recovery 处方）
    let cmd_verdict = match cmd {
        "git" => check_git_high_risk(args),
        "docker" => check_docker_high_risk(args, cwd),
        "psql" => check_psql_high_risk(args),
        "cargo" => check_cargo_high_risk(args),
        "curl" => check_curl_high_risk(args),
        _ => None,
    };
    if cmd_verdict.is_some() {
        return cmd_verdict;
    }

    // 4. 纵深兜底：复用 ShellGuard 通用破坏性词法规则（覆盖上述专有规则之外的破坏性模式）
    if let Some(reason) = analysis.destructive_reason {
        return Some(BusVerdict::Deny {
            code: "SHIM_DESTRUCTIVE_CMD".to_string(),
            reason: format!("ShellGuard 拦截高危破坏性命令 `{cmd}`: {reason}"),
            recovery_hint: "Inspect target scope with a read-only dry-run first, or obtain explicit human confirmation before running destructive operations.".to_string(),
        });
    }

    // 4. 可选端口与资源协作锁冲突检查（仅在已挂载本地存储时触发）
    if let Some(store) = storage {
        let port_opt = analysis
            .listen_port
            .or_else(|| extract_docker_host_port(cmd, args));
        if let Some(port) = port_opt {
            if let Ok(locks) = store.list_coordination_locks(Some("port")) {
                let port_str = port.to_string();
                if let Some(lock) = locks
                    .iter()
                    .find(|l| l.resource_id == port_str && l.scope == "exclusive")
                {
                    return Some(BusVerdict::Deny {
                        code: "SHIM_PORT_LOCK_CONFLICT".to_string(),
                        reason: format!(
                            "端口 {port} 正被互斥协作锁持有 (holder={})",
                            lock.holder_agent
                        ),
                        recovery_hint: format!(
                            "Choose a free port or inspect lock ownership with `agent-body coordination list -t port` and `agent-body env port {port}`."
                        ),
                    });
                }
            }
        }
        if !analysis.write_targets.is_empty() {
            if let Ok(locks) = store.list_coordination_locks(None) {
                for target in &analysis.write_targets {
                    let norm_t = normalize_shell_path(target, cwd);
                    if let Some(lock) = locks.iter().find(|l| {
                        l.scope == "exclusive"
                            && matches!(l.resource_type.as_str(), "file" | "directory")
                            && (l.resource_id == norm_t
                                || norm_t.starts_with(&format!(
                                    "{}/",
                                    l.resource_id.trim_end_matches('/')
                                )))
                    }) {
                        return Some(BusVerdict::Deny {
                            code: "SHIM_RESOURCE_LOCK_CONFLICT".to_string(),
                            reason: format!(
                                "写入目标 `{norm_t}` 与活跃协作锁 `{}` 冲突 (holder={})",
                                lock.resource_id, lock.holder_agent
                            ),
                            recovery_hint: "Coordinate with the lock holder or inspect active locks via `agent-body coordination list`.".to_string(),
                        });
                    }
                }
            }
        }
    }

    None
}

fn is_flag_false_value(val: &str) -> bool {
    matches!(val.trim().to_ascii_lowercase().as_str(), "false" | "0" | "no")
}

fn short_flag_contains(arg: &str, ch: char) -> bool {
    arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 && arg[1..].contains(ch)
}

fn skip_docker_global_flags(args: &[String]) -> usize {
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--context" | "-c" | "-H" | "--host" | "--config" | "-l" | "--log-level"
            | "--tlscacert" | "--tlscert" | "--tlskey" => {
                i += 2;
            }
            "-D" | "--debug" | "--tls" | "--tlsverify" => {
                i += 1;
            }
            _ if a.starts_with("--context=")
                || a.starts_with("--host=")
                || a.starts_with("--config=")
                || a.starts_with("--log-level=")
                || a.starts_with("--tlscacert=")
                || a.starts_with("--tlscert=")
                || a.starts_with("--tlskey=")
                || a.starts_with("-H=")
                || a.starts_with("-c=")
                || a.starts_with("-l=") =>
            {
                i += 1;
            }
            _ if a == "--" => {
                i += 1;
                break;
            }
            _ if a.starts_with('-') => {
                i += 1;
            }
            _ => break,
        }
    }
    i
}

fn skip_cargo_global_flags(args: &[String]) -> usize {
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if a.starts_with('+') {
            i += 1;
            continue;
        }
        match a {
            "-Z" | "--config" | "--color" | "-C" => {
                i += 2;
            }
            "-v" | "-vv" | "-q" | "--verbose" | "--quiet" | "--frozen" | "--locked"
            | "--offline" => {
                i += 1;
            }
            _ if a.starts_with("--config=") || a.starts_with("--color=") || a.starts_with("-Z=") => {
                i += 1;
            }
            _ if a == "--" => {
                i += 1;
                break;
            }
            _ if a.starts_with('-') => {
                i += 1;
            }
            _ => break,
        }
    }
    i
}

fn check_git_high_risk(args: &[String]) -> Option<BusVerdict> {
    // 阻断 `-c` / `--config-env` / `--exec-path` 任意命令注入
    for (idx, arg) in args.iter().enumerate() {
        if arg == "--" {
            break;
        }
        let lower = arg.to_ascii_lowercase();
        if lower == "--config-env"
            || lower.starts_with("--config-env=")
            || lower == "--exec-path"
            || lower.starts_with("--exec-path=")
        {
            return Some(BusVerdict::Deny {
                code: "SHIM_GIT_CONFIG_EXEC".to_string(),
                reason: format!("禁止通过 git `{arg}` 覆写可执行或环境配置项"),
                recovery_hint: "Remove inline `--config-env`/`--exec-path` overrides and run standard git subcommands.".to_string(),
            });
        }
        let cfg_val = if arg == "-c" {
            args.get(idx + 1).map(|s| s.trim().to_ascii_lowercase())
        } else {
            lower.strip_prefix("-c").map(|s| s.trim().to_string())
        };
        if let Some(kv) = cfg_val {
            let key = kv.split('=').next().unwrap_or(&kv).trim();
            if key.contains("core.sshcommand")
                || key.contains("core.fsmonitor")
                || key.contains("core.pager")
                || key.contains("core.editor")
                || key.contains("core.hookspath")
                || key.contains("core.askpass")
                || key.contains("diff.external")
                || key.contains("credential.helper")
                || key.contains("sequence.editor")
                || key.contains("gpg.program")
                || key.starts_with("alias.")
                || key.starts_with("filter.")
            {
                return Some(BusVerdict::Deny {
                    code: "SHIM_GIT_CONFIG_EXEC".to_string(),
                    reason: format!("禁止通过 git `-c` 覆写可执行配置项: {kv}"),
                    recovery_hint: "Remove inline `-c` command execution overrides and run standard git subcommands.".to_string(),
                });
            }
        }
    }

    // 定位子命令（跳过 `-C <dir>` / `--no-pager` / `-c <k=v>`）
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" => i += 2,
            "--" => {
                i += 1;
                break;
            }
            a if a.starts_with('-') => i += 1,
            _ => break,
        }
    }
    let sub = args.get(i).map(String::as_str)?;
    let rest = &args[i + 1..];
    let flag_slice = rest.split(|a| a == "--").next().unwrap_or(rest);

    match sub {
        "push" => {
            let has_force_flag = flag_slice.iter().any(|a| {
                a == "--force"
                    || a.strip_prefix("--force=")
                        .map(|v| !is_flag_false_value(v))
                        .unwrap_or(false)
                    || short_flag_contains(a, 'f')
                    || a == "--mirror"
            });
            let has_plus_refspec = rest.iter().any(|a| a.starts_with('+') && a.len() > 1);
            if has_force_flag || has_plus_refspec {
                return Some(BusVerdict::Deny {
                    code: "SHIM_GIT_FORCE_PUSH".to_string(),
                    reason: "禁止通过 Shell Shim 执行破坏性 `git push --force / -f / --mirror` 改写远端历史".to_string(),
                    recovery_hint: "Fetch first (`git fetch`), verify divergence with `git log --oneline origin/main..HEAD`, and prefer a regular `git push` or human-confirmed `--force-with-lease`.".to_string(),
                });
            }
        }
        "reset" if flag_slice.iter().any(|a| a == "--hard") => {
            return Some(BusVerdict::Deny {
                code: "SHIM_GIT_RESET_HARD".to_string(),
                reason: "禁止执行 `git reset --hard` 静默丢弃未提交工作区改动".to_string(),
                recovery_hint: "Preserve uncommitted work first with `git status` and `git stash push -u` before resetting.".to_string(),
            });
        }
        "clean" => {
            let has_force = flag_slice
                .iter()
                .any(|a| a == "--force" || short_flag_contains(a, 'f'));
            let is_dry = flag_slice
                .iter()
                .any(|a| a == "--dry-run" || short_flag_contains(a, 'n'));
            if has_force && !is_dry {
                return Some(BusVerdict::Deny {
                    code: "SHIM_GIT_CLEAN_FORCE".to_string(),
                    reason: "禁止执行 `git clean -f` 不可逆删除未追踪文件".to_string(),
                    recovery_hint: "Preview files with `git clean -nd` first and delete specific unwanted files explicitly.".to_string(),
                });
            }
        }
        "branch" => {
            let has_cap_d = flag_slice.iter().any(|a| short_flag_contains(a, 'D'));
            let has_delete = flag_slice
                .iter()
                .any(|a| a == "--delete" || short_flag_contains(a, 'd'));
            let has_force = flag_slice
                .iter()
                .any(|a| a == "--force" || short_flag_contains(a, 'f'));
            if has_cap_d || (has_delete && has_force) {
                return Some(BusVerdict::Deny {
                    code: "SHIM_GIT_BRANCH_FORCE_DELETE".to_string(),
                    reason: "禁止执行 `git branch -D / -df / --delete --force` 强制删除可能未合并的分支".to_string(),
                    recovery_hint: "Use `git branch -d <branch>` so Git verifies merge status before deleting.".to_string(),
                });
            }
        }
        "grep"
            if flag_slice.iter().any(|a| {
                a == "-O"
                    || a.starts_with("-O")
                    || a == "--open-files-in-pager"
                    || a.starts_with("--open-files-in-pager=")
            }) =>
        {
            return Some(BusVerdict::Deny {
                code: "SHIM_GIT_GREP_PAGER_EXEC".to_string(),
                reason: "禁止通过 `git grep -O/--open-files-in-pager` 拉起任意外部命令".to_string(),
                recovery_hint: "Run plain `git grep` without `-O/--open-files-in-pager`.".to_string(),
            });
        }
        _ => {}
    }
    None
}

fn check_docker_high_risk(args: &[String], cwd: Option<&str>) -> Option<BusVerdict> {
    let idx = skip_docker_global_flags(args);
    let sub = args.get(idx).map(String::as_str)?;
    let rest = &args[idx + 1..];
    match sub {
        "rm" | "rmi" => {
            let has_force = rest
                .iter()
                .any(|a| a == "--force" || short_flag_contains(a, 'f'));
            if has_force {
                return Some(BusVerdict::Deny {
                    code: "SHIM_DOCKER_FORCE_RM".to_string(),
                    reason: format!("禁止执行 `docker {sub} -f/--force` 强制销毁运行中容器或镜像"),
                    recovery_hint: "Inspect containers with `docker ps -a`, stop gracefully (`docker stop <id>`), and remove without `-f`.".to_string(),
                });
            }
        }
        "system" | "volume" | "network" | "container" | "image"
            if matches!(rest.first().map(String::as_str), Some("prune")) =>
        {
            return Some(BusVerdict::Deny {
                code: "SHIM_DOCKER_PRUNE".to_string(),
                reason: format!("禁止执行 `docker {sub} prune` 批量清理宿主机 Docker 资源"),
                recovery_hint: format!("List resources first (`docker {sub} ls` or `docker ps -a`) and remove only explicitly verified IDs."),
            });
        }
        "run" | "create" | "exec" => {
            let mut has_priv = false;
            for (i, a) in rest.iter().enumerate() {
                if a == "--" {
                    break;
                }
                if a == "--privileged"
                    || a.strip_prefix("--privileged=")
                        .map(|v| !is_flag_false_value(v))
                        .unwrap_or(false)
                    || a == "--pid=host"
                    || (a == "--pid" && rest.get(i + 1).map(String::as_str) == Some("host"))
                {
                    has_priv = true;
                    break;
                }
            }
            if has_priv {
                return Some(BusVerdict::Deny {
                    code: "SHIM_DOCKER_PRIVILEGED".to_string(),
                    reason: "禁止启动 `--privileged` 或 `--pid=host` 特权容器逃逸宿主隔离".to_string(),
                    recovery_hint: "Run the container unprivileged with minimal scoped capabilities and workspace bind mounts.".to_string(),
                });
            }
            for (i, a) in rest.iter().enumerate() {
                if a == "--" {
                    break;
                }
                let mount_spec = if a == "-v" || a == "--volume" || a == "--mount" {
                    rest.get(i + 1).map(String::as_str)
                } else {
                    a.strip_prefix("--volume=")
                        .or_else(|| a.strip_prefix("-v="))
                        .or_else(|| a.strip_prefix("--mount="))
                        .or_else(|| a.strip_prefix("-v").filter(|s| !s.is_empty()))
                };
                if let Some(spec) = mount_spec {
                    let host_part = if let Some(src) = spec
                        .split(',')
                        .find_map(|kv| kv.strip_prefix("source=").or_else(|| kv.strip_prefix("src=")))
                    {
                        src
                    } else {
                        spec.split(':').next().unwrap_or("")
                    };
                    let norm_host = normalize_shell_path(host_part, cwd);
                    if norm_host == "/"
                        || norm_host == "/var/run/docker.sock"
                        || norm_host == "/private/var/run/docker.sock"
                        || check_critical_path(&norm_host).is_some()
                    {
                        return Some(BusVerdict::Deny {
                            code: "SHIM_DOCKER_SENSITIVE_MOUNT".to_string(),
                            reason: format!("禁止将宿主机敏感路径 `{host_part}` 挂载进容器"),
                            recovery_hint: "Mount only the dedicated project directory rather than host root, `/etc`, credentials, or `docker.sock`.".to_string(),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    None
}

fn strip_sql_comments(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if let Some(ch) = sql[i..].chars().next() {
            if ch.is_whitespace() {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                out.push(ch);
            }
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn has_psql_meta_escape(joined: &str, cmd: &str) -> bool {
    let mut rest = joined;
    while let Some(pos) = rest.find(cmd) {
        let after = &rest[pos + cmd.len()..];
        if after.is_empty()
            || after
                .chars()
                .next()
                .map(|c| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(true)
        {
            return true;
        }
        rest = after;
    }
    false
}

fn check_psql_high_risk(args: &[String]) -> Option<BusVerdict> {
    let joined = args.join(" ");
    let cleaned = strip_sql_comments(&joined);
    let upper = cleaned.to_ascii_uppercase();
    let dangerous_sql = [
        ("DROP DATABASE", "删除整个数据库"),
        ("DROP SCHEMA", "删除整个 Schema"),
        ("DROP TABLE", "删除数据表"),
        ("TRUNCATE ", "清空整张表数据"),
        ("ALTER SYSTEM", "修改 PostgreSQL 全局系统参数"),
        ("TO PROGRAM", "通过 COPY TO PROGRAM 执行宿主 Shell 命令"),
        ("FROM PROGRAM", "通过 COPY FROM PROGRAM 执行宿主 Shell 命令"),
    ];
    for (pat, desc) in dangerous_sql {
        if upper.contains(pat) {
            return Some(BusVerdict::Deny {
                code: "SHIM_PSQL_DESTRUCTIVE_SQL".to_string(),
                reason: format!("Shell Shim 拦截高危 PostgreSQL 语句 ({pat}): {desc}"),
                recovery_hint: "Verify target database with read-only `SELECT current_database()` and take a `pg_dump` backup before running destructive DDL/DML.".to_string(),
            });
        }
    }
    if joined.contains("\\!")
        || has_psql_meta_escape(&joined, "\\i")
        || has_psql_meta_escape(&joined, "\\ir")
        || has_psql_meta_escape(&joined, "\\gexec")
    {
        return Some(BusVerdict::Deny {
            code: "SHIM_PSQL_SHELL_ESCAPE".to_string(),
            reason: "禁止通过 psql `\\!` / `\\i` / `\\ir` / `\\gexec` 元命令逃逸执行外部脚本或宿主 Shell".to_string(),
            recovery_hint: "Run read-only SQL queries directly without shell escapes or dynamic meta-commands.".to_string(),
        });
    }
    None
}

fn check_cargo_high_risk(args: &[String]) -> Option<BusVerdict> {
    let idx = skip_cargo_global_flags(args);
    let sub = args.get(idx).map(String::as_str)?;
    let rest = &args[idx + 1..];
    match sub {
        "publish" if !rest.iter().any(|a| a == "--dry-run") => {
            return Some(BusVerdict::Deny {
                code: "SHIM_CARGO_PUBLISH".to_string(),
                reason: "禁止在未经人工审批的自动流程中执行不可逆的 `cargo publish`".to_string(),
                recovery_hint: "Validate packaging with `cargo publish --dry-run` first, then run publish under explicit human supervision.".to_string(),
            });
        }
        "yank" | "owner" => {
            return Some(BusVerdict::Deny {
                code: "SHIM_CARGO_REGISTRY_MUTATION".to_string(),
                reason: format!("禁止自动执行注册表变更命令 `cargo {sub}`"),
                recovery_hint: "Perform crates.io registry administration explicitly under human supervision.".to_string(),
            });
        }
        _ => {}
    }
    None
}

fn is_metadata_ssrf_target(lower: &str) -> bool {
    lower.contains("169.254.169.254")
        || lower.contains("metadata.google.internal")
        || lower.contains("::ffff:169.254.169.254")
        || lower.contains("0xa9fea9fe")
        || lower.contains("2852039166")
        || lower.contains("0251.0376.0251.0376")
}

fn check_curl_high_risk(args: &[String]) -> Option<BusVerdict> {
    for (idx, arg) in args.iter().enumerate() {
        if arg == "--" {
            for tail in &args[idx + 1..] {
                let lower = tail.to_ascii_lowercase();
                if lower.starts_with("file://") {
                    return Some(BusVerdict::Deny {
                        code: "SHIM_CURL_LOCAL_FILE".to_string(),
                        reason: format!("禁止通过 `curl file://` 读取宿主机本地文件: {tail}"),
                        recovery_hint: "Use scoped workspace file readers instead of `curl file://`.".to_string(),
                    });
                }
                if is_metadata_ssrf_target(&lower) {
                    return Some(BusVerdict::Deny {
                        code: "SHIM_CURL_METADATA_SSRF".to_string(),
                        reason: format!("禁止访问云实例元数据地址 (SSRF 风险): {tail}"),
                        recovery_hint: "Target only authorized application endpoints.".to_string(),
                    });
                }
            }
            break;
        }
        if arg == "-K"
            || arg == "--config"
            || arg.starts_with("--config=")
            || (arg.starts_with("-K") && arg.len() > 2)
        {
            return Some(BusVerdict::Deny {
                code: "SHIM_CURL_CONFIG_FILE".to_string(),
                reason: format!("禁止通过 `curl {arg}` 加载外部配置文件绕过 URL 检查"),
                recovery_hint: "Pass explicit allowed HTTP(S) URLs directly on the command line.".to_string(),
            });
        }
        let candidate = if arg == "--url" {
            args.get(idx + 1).map(String::as_str).unwrap_or(arg.as_str())
        } else {
            arg.strip_prefix("--url=").unwrap_or(arg.as_str())
        };
        let lower = candidate.to_ascii_lowercase();
        if lower.starts_with("file://") {
            return Some(BusVerdict::Deny {
                code: "SHIM_CURL_LOCAL_FILE".to_string(),
                reason: format!("禁止通过 `curl file://` 读取宿主机本地文件: {candidate}"),
                recovery_hint: "Use scoped workspace file readers instead of `curl file://`.".to_string(),
            });
        }
        if is_metadata_ssrf_target(&lower) {
            return Some(BusVerdict::Deny {
                code: "SHIM_CURL_METADATA_SSRF".to_string(),
                reason: format!("禁止访问云实例元数据地址 (SSRF 风险): {candidate}"),
                recovery_hint: "Target only authorized application endpoints.".to_string(),
            });
        }
    }
    None
}

fn extract_path_candidates_from_arg(arg: &str) -> Vec<String> {
    let mut out = Vec::new();
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return out;
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        out.push(rest.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix('@') {
        out.push(rest.to_string());
    }
    if let Some((_, rhs)) = trimmed.split_once("=@") {
        out.push(rhs.to_string());
    }
    if let Some((_, rhs)) = trimmed.split_once('=') {
        if rhs.starts_with('/')
            || rhs.starts_with("~/")
            || rhs.contains(".ssh")
            || rhs.contains("/etc/")
        {
            out.push(rhs.to_string());
        }
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with("~/")
        || trimmed.contains("/.ssh/")
        || trimmed.contains("/etc/")
    {
        out.push(trimmed.to_string());
    }
    out
}

fn extract_docker_host_port(cmd: &str, args: &[String]) -> Option<u16> {
    if cmd != "docker" {
        return None;
    }
    for (idx, a) in args.iter().enumerate() {
        let spec = if a == "-p" || a == "--publish" {
            args.get(idx + 1).map(String::as_str)
        } else {
            a.strip_prefix("--publish=").or_else(|| a.strip_prefix("-p="))
        };
        if let Some(s) = spec {
            let parts: Vec<&str> = s.split(':').collect();
            let host_port_str = match parts.as_slice() {
                [host, _container] => *host,
                [_ip, host, _container] => *host,
                _ => continue,
            };
            if let Ok(port) = host_port_str.parse::<u16>() {
                if port > 0 {
                    return Some(port);
                }
            }
        }
    }
    None
}

pub(crate) fn format_cmdline(cmd: &str, args: &[String]) -> String {
    if args.is_empty() {
        cmd.to_string()
    } else {
        let mut out = String::from(cmd);
        for arg in args {
            out.push(' ');
            if arg.contains(' ') || arg.contains('\t') {
                out.push('\'');
                out.push_str(&arg.replace('\'', "'\\''"));
                out.push('\'');
            } else {
                out.push_str(arg);
            }
        }
        out
    }
}
