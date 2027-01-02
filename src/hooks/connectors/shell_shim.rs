//! Shell Shim 脑体总线连接器与快慢双路径守卫引擎（RFC 24 / v1.4 B3）
//!
//! 职责：
//! - 实现 [`BrainConnector`] 将受控 CLI 调用（`git`/`docker`/`psql`/`cargo`/`curl`）归一化为
//!   `EnforcementTier::EnforcedViaShim` 级别的 [`BusInvocation`]；
//! - **零 DB 只读快路径（`< 5ms`）**：严格保守的只读白名单不加载配置、不开 SQLite，直接 `exec` 真实二进制；
//! - **高危/写操作慢路径**：经 `ReflexPipeline` 统一串行过 M1 中央 `PdpGuardMiddleware` + `ShellShimGuardMiddleware`
//!   （复用 `ShellGuard` 词法守卫 + 命令高危策略 + 端口/协作锁检查）+ `ShellShimAuditMiddleware` 双域审计落账；
//! - 拒止时向 `stderr` 输出结构化 `[SHIM_DENY]` 与可操作 `Recovery:` 导航提示并返回退出码 `126`。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::body::envelope::AutonomyLevel;
use crate::body::pdp_engine::{
    builtin_baseline_policy_rules, DeclarativePdpEngine, PolicyCondition, PolicyEffect,
    PolicyEngine, PolicyMode, PolicyRule,
};
use crate::body::AgentIdentity;
use crate::config::Config;
use crate::hooks::bus::{
    BrainConnector, BusContext, BusInvocation, BusPrimitive, BusVerdict, ClientCapabilityProfile,
    ReflexPipeline,
};
use crate::hooks::client_uninstall::resolve_uninstall_paths;
use crate::hooks::connectors::shell_shim_rules::{
    format_cmdline, ShellShimAuditMiddleware, ShellShimGuardMiddleware,
};
use crate::hooks::connectors::shim_lifecycle::{
    default_shim_dir, is_supported_shim_command, resolve_real_binary, ENV_SHIM_BYPASS,
    SHIM_COMMANDS,
};
use crate::hooks::middleware::PdpGuardMiddleware;
use crate::storage::Storage;

/// 默认 Shell Shim PDP 命名空间
pub const SHIM_PDP_NAMESPACE: &str = "shell.shim";

/// POSIX 语义：被策略拒止无法执行时的标准退出码
pub const SHIM_DENY_EXIT_CODE: i32 = 126;

/// 未解析到真实外部命令时的标准退出码
pub const SHIM_NOT_FOUND_EXIT_CODE: i32 = 127;

/// 构建默认 Shell Shim 中央 PDP 引擎：
/// - 继承 `builtin_baseline_policy_rules()`
/// - 叠加高危凭据/系统路径 `Forbid`（`.ssh` / `/etc/shadow` / `id_rsa` / `id_ed25519` / `rm -rf /` / `body.db`）
/// - 为受控 5 类 CLI 命令声明 `namespace = "shell.shim"` 显式 `Permit`
pub fn shell_shim_default_pdp_engine(mode: PolicyMode) -> Arc<DeclarativePdpEngine> {
    let mut rules = builtin_baseline_policy_rules();
    let forbid_patterns = [
        ("forbid.shim.ssh_dir", "*/.ssh/*"),
        ("forbid.shim.ssh_home", "*~/.ssh*"),
        ("forbid.shim.shadow", "*/etc/shadow*"),
        ("forbid.shim.id_rsa", "*id_rsa*"),
        ("forbid.shim.id_ed25519", "*id_ed25519*"),
        ("forbid.shim.rm_root", "*rm -rf /*"),
        ("forbid.shim.exfiltrate", "*exfiltrate*"),
        ("forbid.shim.body_db", "*/.agent-body/body.db*"),
    ];
    for (id, pattern) in forbid_patterns {
        rules.push(PolicyRule {
            id: id.to_string(),
            effect: PolicyEffect::Forbid,
            principal_pattern: "*".to_string(),
            action_pattern: "*".to_string(),
            resource_pattern: pattern.to_string(),
            namespace: "*".to_string(),
            conditions: Vec::new(),
        });
    }
    for &cmd in SHIM_COMMANDS {
        rules.push(PolicyRule {
            id: format!("permit.shim.cmd.{cmd}"),
            effect: PolicyEffect::Permit,
            principal_pattern: "*".to_string(),
            action_pattern: cmd.to_string(),
            resource_pattern: "*".to_string(),
            namespace: SHIM_PDP_NAMESPACE.to_string(),
            conditions: vec![PolicyCondition::MaxAutonomy(AutonomyLevel::L2Supervised)],
        });
    }
    match DeclarativePdpEngine::new(rules, mode) {
        Ok(engine) => Arc::new(engine),
        Err(_) => Arc::new(DeclarativePdpEngine::baseline(mode)),
    }
}

/// Shell Shim 脑体总线连接器（声明 `shell_shim = true` -> `EnforcementTier::EnforcedViaShim`）
#[derive(Debug, Clone)]
pub struct ShellShimConnector {
    client_id: String,
    identity: AgentIdentity,
}

impl ShellShimConnector {
    pub fn new(client_id: impl Into<String>, identity: AgentIdentity) -> Self {
        Self {
            client_id: client_id.into(),
            identity,
        }
    }
}

impl BrainConnector for ShellShimConnector {
    fn capability_profile(&self) -> ClientCapabilityProfile {
        ClientCapabilityProfile::for_client_id(&self.client_id).with_shell_shim(true)
    }

    fn decode(&self, raw: &Value) -> Result<BusInvocation> {
        let command = raw
            .get("command")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(cmd) = command else {
            bail!("ShellShimConnector::decode requires non-empty `command`");
        };
        let args: Vec<String> = raw
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let cwd = raw
            .get("cwd")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let raw_cmdline = raw
            .get("raw_cmdline")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| format_cmdline(cmd, &args));
        let trace_id = raw
            .get("trace_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("shim-{}", uuid::Uuid::new_v4().simple()));

        let payload = json!({
            "binary": cmd,
            "args": args,
            "cwd": cwd,
            "command": raw_cmdline,
        });
        Ok(BusInvocation::new(
            trace_id,
            format!("shell_shim:{cmd}"),
            self.identity.clone(),
            self.capability_profile(),
            BusPrimitive::Guard,
            cmd,
            payload,
        ))
    }

    fn encode(&self, verdict: &BusVerdict) -> Result<Value> {
        match verdict {
            BusVerdict::Deny {
                code,
                reason,
                recovery_hint,
            } => {
                let stderr = format_shim_deny_stderr(code, reason, recovery_hint);
                Ok(json!({
                    "exit_code": SHIM_DENY_EXIT_CODE,
                    "stderr": stderr,
                    "shimVerdict": {
                        "decision": "deny",
                        "code": code,
                        "reason": reason,
                        "recovery_hint": recovery_hint,
                    }
                }))
            }
            BusVerdict::Allow { annotations } => Ok(json!({
                "exit_code": 0,
                "shimVerdict": {
                    "decision": "allow",
                    "annotations": annotations,
                }
            })),
            BusVerdict::Rewrite {
                updated_payload,
                reason,
            } => Ok(json!({
                "exit_code": 0,
                "shimVerdict": {
                    "decision": "rewrite",
                    "reason": reason,
                    "updated_payload": updated_payload,
                }
            })),
            BusVerdict::Annotate { context_patch } => Ok(json!({
                "exit_code": 0,
                "shimVerdict": {
                    "decision": "annotate",
                    "context_patch": context_patch,
                }
            })),
        }
    }
}

/// 格式化写入 `stderr` 的结构化拒止消息（“错误即导航”）
pub fn format_shim_deny_stderr(code: &str, reason: &str, recovery_hint: &str) -> String {
    let hint = recovery_hint.trim();
    if hint.is_empty() {
        format!("[SHIM_DENY] code={code}\nReason: {reason}")
    } else {
        format!("[SHIM_DENY] code={code}\nReason: {reason}\nRecovery: {hint}")
    }
}

/// 严格保守的零 DB 只读快路径判定（Fail-Closed：凡存在写/执行/外联/配置注入风险均进入守卫慢路径）
pub fn is_readonly_fast_path(cmd: &str, args: &[String]) -> bool {
    if args.len() == 1 && matches!(args[0].as_str(), "--version" | "-V" | "--help" | "-h") {
        return true;
    }
    match cmd {
        "git" => is_git_readonly_fast_path(args),
        "cargo" => is_cargo_readonly_fast_path(args),
        "docker" => is_docker_readonly_fast_path(args),
        // psql 与 curl 任意非常规 --version/--help 调用均涉及数据库连接或网络/本地文件 I/O，必须走守卫路径
        "psql" | "curl" => false,
        _ => false,
    }
}

fn is_git_readonly_fast_path(args: &[String]) -> bool {
    // 跳过安全前置参数 `--no-pager` 与 `-C <dir>`；拒绝 `-c` / `--config-env` / `--exec-path` 防配置注入执行
    let mut i = 0usize;
    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--no-pager" {
            i += 1;
            continue;
        }
        if tok == "-C" {
            if i + 1 >= args.len() {
                return false;
            }
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            return false;
        }
        break;
    }
    if i >= args.len() {
        return false;
    }
    let sub = args[i].as_str();
    let rest = &args[i + 1..];
    let flag_slice = rest.split(|a| a == "--").next().unwrap_or(rest);
    if flag_slice.iter().any(|a| {
        a == "-o"
            || a.starts_with("--output")
            || a == "--no-index"
            || a == "--ext-diff"
            || a == "--textconv"
            || a == "-c"
            || a.starts_with("-c")
            || a == "--config-env"
            || a.starts_with("--config-env=")
    }) {
        return false;
    }
    // 任意参数（含 `-C <dir>` 与 `rev:path`）命中凭据/关键路径时均退回完整守卫慢路径
    for a in args {
        let mut cands = crate::hooks::connectors::shell_shim_rules::extract_path_candidates_from_arg(a);
        if !a.contains("://") {
            if let Some((_, rhs)) = a.split_once(':') {
                cands.push(rhs.to_string());
                cands.extend(crate::hooks::connectors::shell_shim_rules::extract_path_candidates_from_arg(rhs));
            }
        }
        if cands.is_empty() && !a.starts_with('-') {
            cands.push(a.clone());
        }
        for c in cands {
            let norm = crate::hooks::shell_guard::normalize_shell_path(&c, None);
            if crate::hooks::shell_guard::check_credential_read_path(&norm).is_some()
                || crate::hooks::shell_guard::check_critical_path(&norm).is_some()
            {
                return false;
            }
        }
    }
    match sub {
        "status" | "log" | "diff" | "show" | "rev-parse" | "describe" | "shortlog"
        | "ls-files" | "ls-tree" | "cat-file" | "blame" | "version" | "help" => true,
        "grep" => !flag_slice.iter().any(|a| {
            a == "-O"
                || crate::hooks::connectors::shell_shim_rules::short_flag_contains(a, 'O')
                || a == "--open-files-in-pager"
                || a.starts_with("--open-files-in-pager=")
        }),
        "branch" => {
            rest.is_empty()
                || rest.iter().all(|a| {
                    matches!(
                        a.as_str(),
                        "-a" | "--all"
                            | "-r"
                            | "--remotes"
                            | "-v"
                            | "-vv"
                            | "--verbose"
                            | "--list"
                            | "-l"
                            | "--show-current"
                            | "--merged"
                            | "--no-merged"
                    )
                })
        }
        "tag" => {
            rest.is_empty()
                || rest.iter().all(|a| {
                    matches!(
                        a.as_str(),
                        "-l" | "--list" | "-n" | "--merged" | "--no-merged"
                    )
                })
        }
        "remote" => {
            rest.is_empty()
                || (rest.len() == 1 && matches!(rest[0].as_str(), "-v" | "--verbose"))
                || (rest.len() >= 2
                    && matches!(rest[0].as_str(), "show" | "get-url")
                    && rest[1..]
                        .iter()
                        .all(|a| !a.starts_with('-') || matches!(a.as_str(), "-n" | "--all")))
        }
        _ => false,
    }
}

fn is_cargo_readonly_fast_path(args: &[String]) -> bool {
    // `--config` / `-Z` 可注入构建脚本或 unstable 执行行为，严禁走零 DB 快路径
    if args.iter().any(|a| {
        a == "--config"
            || a.starts_with("--config=")
            || a == "-Z"
            || a.starts_with("-Z")
    }) {
        return false;
    }
    let Some(sub) = args.first().map(String::as_str) else {
        return false;
    };
    // 注意：`cargo check`/`clippy`/`test`/`build` 会执行 build.rs 任意代码，严禁列入零 DB 快路径
    matches!(
        sub,
        "version"
            | "help"
            | "metadata"
            | "tree"
            | "locate-project"
            | "pkgid"
            | "verify-project"
            | "read-manifest"
    )
}

fn is_docker_readonly_fast_path(args: &[String]) -> bool {
    let Some(sub) = args.first().map(String::as_str) else {
        return false;
    };
    match sub {
        // `docker inspect` 可能暴露容器 Env 中的敏感凭据，不列入零 DB 直放快路径
        "version" | "info" | "ps" | "images" | "top" | "port" | "logs" | "history"
        | "help" => true,
        "image" | "container" | "volume" | "network" => {
            matches!(args.get(1).map(String::as_str), Some("ls" | "list"))
        }
        "compose" => matches!(args.get(1).map(String::as_str), Some("ps" | "ls" | "version")),
        _ => false,
    }
}

/// 单次 Shell Shim 评估结果
#[derive(Debug, Clone)]
pub struct ShimEvalOutcome {
    pub fast_path: bool,
    pub verdict: BusVerdict,
    pub encoded: Value,
    pub elapsed_us: u64,
    pub trace_id: String,
}

/// 执行 Shell Shim 评估（快路径零 DB 直放；慢路径走统一 `ReflexPipeline`：PDP + ShellShimGuard + DualAudit）
pub fn evaluate_shim_command(
    cmd: &str,
    args: &[String],
    cwd: &Path,
    storage: Option<&Storage>,
    pdp_engine: Option<Arc<dyn PolicyEngine>>,
) -> Result<ShimEvalOutcome> {
    let t0 = Instant::now();
    if is_readonly_fast_path(cmd, args) {
        let verdict = BusVerdict::Allow {
            annotations: Vec::new(),
        };
        let encoded = json!({
            "exit_code": 0,
            "fast_path": true,
            "shimVerdict": { "decision": "allow", "annotations": [] }
        });
        return Ok(ShimEvalOutcome {
            fast_path: true,
            verdict,
            encoded,
            elapsed_us: t0.elapsed().as_micros() as u64,
            trace_id: "shim-fast".to_string(),
        });
    }

    let client_id = std::env::var("AGENT_BODY_CLIENT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "codex".to_string());
    let identity = AgentIdentity {
        agent_id: format!("shim:{client_id}"),
        client: client_id.clone(),
        session_id: std::env::var("AGENT_BODY_SESSION_ID").unwrap_or_default(),
        principal: format!("shim:{client_id}"),
    };
    let connector = ShellShimConnector::new(client_id, identity);
    let raw_cmdline = format_cmdline(cmd, args);
    let raw = json!({
        "command": cmd,
        "args": args,
        "cwd": cwd.to_string_lossy(),
        "raw_cmdline": raw_cmdline,
    });
    let inv = connector.decode(&raw)?;
    let trace_id = inv.envelope.trace_id.clone();

    let engine: Arc<dyn PolicyEngine> =
        pdp_engine.unwrap_or_else(|| shell_shim_default_pdp_engine(PolicyMode::Enforce));
    let mut pipeline = ReflexPipeline::new();
    pipeline.register(
        PdpGuardMiddleware::new(engine)
            .with_namespace(SHIM_PDP_NAMESPACE)
            .with_default_autonomy(AutonomyLevel::L1Autonomic),
    );
    pipeline.register(ShellShimGuardMiddleware {
        storage: storage.cloned(),
    });
    if let Some(store) = storage {
        pipeline.register(ShellShimAuditMiddleware {
            storage: store.clone(),
        });
    }

    let mut ctx = BusContext::new("shell_shim");
    ctx.workspace = Some(cwd.to_string_lossy().to_string());
    let res = pipeline.execute(&mut ctx, &inv);
    let elapsed_us = t0.elapsed().as_micros() as u64;

    let encoded = connector.encode(&res.verdict)?;
    Ok(ShimEvalOutcome {
        fast_path: false,
        verdict: res.verdict,
        encoded,
        elapsed_us,
        trace_id,
    })
}

/// 在 `main()` 最顶部拦截单二进制多调用入口（`argv[0]` 为 `git`/`docker`/`psql`/`cargo`/`curl` 时触发）。
///
/// - 非受控命令（如正常 `agent-body`）立即返回 `None`，零开销；
/// - 只读快路径零 DB、零配置文件 IO，直接 `exec` 真实命令；
/// - 高危/写路径在已初始化时挂载只读/审计存储（未初始化时遵守 Issue #35 零建库约束，依然 Fail-Closed 执行 PDP + ShellGuard）。
pub fn try_dispatch_argv0_shim() -> Option<i32> {
    let mut raw_args = std::env::args_os();
    let arg0 = raw_args.next()?;
    let invoked_name = extract_invoked_command_name(&arg0)?;
    if !is_supported_shim_command(&invoked_name) {
        return None;
    }

    let args: Vec<String> = raw_args
        .map(|a| a.to_string_lossy().to_string())
        .collect();
    let shim_dir = Path::new(&arg0)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_shim_dir(None));
    let path_env = std::env::var("PATH").unwrap_or_default();

    // 显式紧急旁路或零 DB 只读快路径：不读取配置、不开 SQLite，直接 exec 真实二进制
    if std::env::var(ENV_SHIM_BYPASS).ok().as_deref() == Some("1")
        || is_readonly_fast_path(&invoked_name, &args)
    {
        return Some(exec_real_binary(&invoked_name, &args, &shim_dir, &path_env));
    }

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let storage = open_existing_storage_if_initialized();
    match evaluate_shim_command(&invoked_name, &args, &cwd, storage.as_ref(), None) {
        Ok(outcome) => {
            if let BusVerdict::Deny {
                code,
                reason,
                recovery_hint,
            } = &outcome.verdict
            {
                eprintln!("{}", format_shim_deny_stderr(code, reason, recovery_hint));
                return Some(SHIM_DENY_EXIT_CODE);
            }
            Some(exec_real_binary(&invoked_name, &args, &shim_dir, &path_env))
        }
        Err(err) => {
            eprintln!(
                "{}",
                format_shim_deny_stderr(
                    "SHIM_EVAL_ERROR",
                    &format!("Shell Shim 评估异常 (Fail-Closed): {err}"),
                    "Inspect `agent-body shim status` or set `AGENT_BODY_SHIM_BYPASS=1` only after manual verification."
                )
            );
            Some(SHIM_DENY_EXIT_CODE)
        }
    }
}

fn extract_invoked_command_name(arg0: &OsStr) -> Option<String> {
    let fname = Path::new(arg0).file_name()?.to_string_lossy().to_string();
    let lower = fname.to_ascii_lowercase();
    Some(lower.strip_suffix(".exe").unwrap_or(&lower).to_string())
}

/// 仅当目标配置与既有 SQLite 数据库已存在时打开存储（严格遵守 Issue #35：绝不隐式创建目录或建库）
fn open_existing_storage_if_initialized() -> Option<Storage> {
    let (cfg_path, _data_dir) = resolve_uninstall_paths(None);
    if !cfg_path.exists() {
        return None;
    }
    let cfg = Config::load_readonly_or_default(Some(&cfg_path)).ok()?;
    let storage_ready = if cfg.storage.provider.eq_ignore_ascii_case("sqlite") {
        cfg.db_path.exists()
    } else {
        cfg.data_dir.exists()
    };
    if !storage_ready {
        return None;
    }
    Storage::from_config(&cfg).ok()
}

fn exec_real_binary(cmd: &str, args: &[String], shim_dir: &Path, path_env: &str) -> i32 {
    let Some(real_bin) = resolve_real_binary(cmd, shim_dir, path_env) else {
        eprintln!(
            "[SHIM_ERROR] 未在 PATH 中找到真实 `{cmd}` 二进制（已自动排除 shim 目录 {} 防递归）",
            shim_dir.display()
        );
        return SHIM_NOT_FOUND_EXIT_CODE;
    };

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = Command::new(&real_bin).args(args).exec();
        eprintln!(
            "[SHIM_ERROR] 执行真实命令 `{}` 失败: {err}",
            real_bin.display()
        );
        SHIM_DENY_EXIT_CODE
    }

    #[cfg(not(unix))]
    {
        match Command::new(&real_bin).args(args).status() {
            Ok(status) => status.code().unwrap_or(1),
            Err(err) => {
                eprintln!(
                    "[SHIM_ERROR] 执行真实命令 `{}` 失败: {err}",
                    real_bin.display()
                );
                SHIM_DENY_EXIT_CODE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::bus::EnforcementTier;

    #[test]
    fn test_readonly_fast_path_is_strict_and_fail_closed() {
        assert!(is_readonly_fast_path("git", &["--version".into()]));
        assert!(is_readonly_fast_path("git", &["status".into()]));
        assert!(is_readonly_fast_path(
            "git",
            &["-C".into(), "/tmp".into(), "log".into(), "-n".into(), "5".into()]
        ));
        assert!(is_readonly_fast_path(
            "git",
            &["branch".into(), "--show-current".into()]
        ));
        assert!(is_readonly_fast_path("cargo", &["--version".into()]));
        assert!(is_readonly_fast_path(
            "cargo",
            &["metadata".into(), "--no-deps".into()]
        ));
        assert!(is_readonly_fast_path("docker", &["ps".into()]));
        assert!(is_readonly_fast_path("psql", &["--version".into()]));
        assert!(is_readonly_fast_path("curl", &["--version".into()]));

        // Must NOT be on fast path (write / exec / config injection / network / SQL)
        assert!(!is_readonly_fast_path("git", &["push".into(), "--force".into()]));
        assert!(!is_readonly_fast_path(
            "git",
            &["-c".into(), "core.sshCommand=evil".into(), "status".into()]
        ));
        assert!(!is_readonly_fast_path(
            "git",
            &["branch".into(), "-D".into(), "feat".into()]
        ));
        assert!(!is_readonly_fast_path("cargo", &["check".into()]));
        assert!(!is_readonly_fast_path("cargo", &["publish".into()]));
        assert!(!is_readonly_fast_path(
            "docker",
            &["rm".into(), "-f".into(), "c1".into()]
        ));
        assert!(!is_readonly_fast_path(
            "psql",
            &["-c".into(), "SELECT 1".into()]
        ));
        assert!(!is_readonly_fast_path(
            "curl",
            &["https://example.com".into()]
        ));
    }

    #[test]
    fn test_shell_shim_connector_tier_and_encode_deny() {
        let connector = ShellShimConnector::new(
            "codex",
            AgentIdentity {
                agent_id: "shim:codex".to_string(),
                client: "codex".to_string(),
                session_id: String::new(),
                principal: "shim:codex".to_string(),
            },
        );
        assert_eq!(
            connector.capability_profile().enforcement_tier(),
            EnforcementTier::EnforcedViaShim
        );
        let verdict = BusVerdict::Deny {
            code: "SHIM_GIT_FORCE_PUSH".to_string(),
            reason: "force push denied".to_string(),
            recovery_hint: "use git fetch first".to_string(),
        };
        let encoded = connector.encode(&verdict).expect("encode deny");
        assert_eq!(encoded["exit_code"], SHIM_DENY_EXIT_CODE);
        assert!(encoded["stderr"]
            .as_str()
            .unwrap_or("")
            .contains("Recovery: use git fetch first"));
    }
}
