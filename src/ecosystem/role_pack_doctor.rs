//! RFC 39 Wave 1: FDE 岗位包连接器与五文件契约活体体检（`role doctor`）。
//!
//! 职责边界：
//! - 校验 5 文件 `role-pack/` 契约（`role.toml`、`corpus.toml`、`connectors.toml`、`guards.toml`、`exam.toml`）
//! - 扫描契约与语料中的未解析 `{{PLACEHOLDER}}` 占位符
//! - 校验全部连接器零明文密钥、凭据环境变量存在性（绝不回显变量值）、URL 协议合法性与只读/受控写策略一致性
//! - 可选执行 500ms 超时 TCP 连通性探活并记录延迟
//! - 零 Token 遥测写入 `hook_telemetry(kind="fde_role_pack")` 与 `agent_body_fde_doctor_runs_total`

use std::collections::BTreeSet;
use std::fs;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::body::capsule_lease::resolve_storage_data_dir;
use crate::body::AutonomyEnvelope;
use crate::ecosystem::role_pack::{
    has_secret_leak, normalize_lf, resolve_corpus_files, sha256_hex, ConnectorsManifest,
    CorpusManifest, RolePackBundle,
};
use crate::ecosystem::role_pack_m3::emit_fde_role_telemetry;
use crate::storage::Storage;

const REQUIRED_MANIFESTS: [&str; 5] = [
    "role.toml",
    "corpus.toml",
    "connectors.toml",
    "guards.toml",
    "exam.toml",
];

const TCP_PROBE_TIMEOUT_MS: u64 = 500;
const DOCTOR_OUTCOMES: [&str; 3] = ["ok", "blocked", "error"];
static FDE_DOCTOR_RUNS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn record_doctor_metric(outcome: &str) {
    let idx = match outcome {
        "ok" => 0,
        "blocked" => 1,
        _ => 2,
    };
    FDE_DOCTOR_RUNS[idx].fetch_add(1, Ordering::Relaxed);
}

/// Prometheus 导出用 `agent_body_fde_doctor_runs_total{outcome}` 原子计数快照。
pub fn fde_doctor_metrics_snapshot() -> Vec<(&'static str, u64)> {
    DOCTOR_OUTCOMES
        .iter()
        .enumerate()
        .map(|(i, label)| (*label, FDE_DOCTOR_RUNS[i].load(Ordering::Relaxed)))
        .collect()
}

/// 单项契约或环境就绪检查结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorCheckItem {
    pub id: String,
    pub status: String,
    pub detail: String,
}

/// 单个连接器体检结果（绝不回显环境变量值或密钥内容）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorCheckItem {
    pub kind: String,
    pub name: String,
    pub mode: String,
    pub endpoint: String,
    pub auth_env_var: Option<String>,
    pub env_present: bool,
    pub secret_clean: bool,
    pub scheme_ok: bool,
    pub policy_consistent: bool,
    pub tcp_checked: bool,
    pub tcp_reachable: Option<bool>,
    pub tcp_latency_ms: Option<u64>,
    pub issues: Vec<String>,
}

/// `role doctor` 完整体检报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleDoctorReport {
    pub role_id: String,
    pub pack_dir: String,
    pub pack_sha256: String,
    pub overall_ok: bool,
    pub readiness_checks: Vec<DoctorCheckItem>,
    pub connector_checks: Vec<ConnectorCheckItem>,
    pub unresolved_placeholders: Vec<String>,
    pub warnings: Vec<String>,
    pub blockers: Vec<String>,
    pub checked_at: String,
}

/// 从文本中提取全部 `{{PLACEHOLDER}}` 占位符键名（无新正则依赖，纯字节扫描）。
pub fn scan_placeholders(input: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            let start = i + 2;
            let mut j = start;
            let mut valid = false;
            while j + 1 < bytes.len() {
                if bytes[j] == b'\n' || bytes[j] == b'\r' {
                    break;
                }
                if bytes[j] == b'}' && bytes[j + 1] == b'}' {
                    valid = true;
                    break;
                }
                j += 1;
            }
            if valid && j > start {
                let token = input[start..j].trim();
                let is_clean_key = !token.is_empty()
                    && token.len() <= 64
                    && token
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
                if is_clean_key {
                    found.insert(token.to_string());
                    i = j + 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    found.into_iter().collect()
}

fn validate_safe_role_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if !(2..=64).contains(&trimmed.len()) {
        bail!("role_id 长度必须在 2..=64 个字符之间");
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("role_id 仅允许 ASCII 字母、数字、'-' 与 '_'");
    }
    Ok(trimmed.to_string())
}

/// 将 CLI/API 传入的 `target`（目录路径或 `role_id`）解析为岗位包目录（与 WebUI 同源）。
pub fn resolve_role_pack_target(storage: &Storage, target: &str) -> Result<PathBuf> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        bail!("doctor 目标不能为空");
    }
    let candidate = Path::new(trimmed);
    let looks_like_path = trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || candidate.join("role.toml").exists()
        || candidate.is_dir();

    if looks_like_path {
        if let Some(reason) = AutonomyEnvelope::is_forbidden_target(trimmed) {
            bail!("禁止访问受保护路径: {reason}");
        }
        if !candidate.exists() {
            bail!("岗位包目录不存在: {trimmed}");
        }
        if !candidate.is_dir() {
            bail!("目标路径不是目录: {trimmed}");
        }
        return candidate
            .canonicalize()
            .with_context(|| format!("规范化岗位包目录失败: {trimmed}"));
    }

    let role_id = validate_safe_role_id(trimmed)?;
    let Some(data_dir) = resolve_storage_data_dir(storage) else {
        bail!("当前存储实例为内存数据库（无持久化 data_dir），请直接传入岗位包目录路径");
    };
    let root = data_dir.join("role_packs");
    let resolved = root.join(&role_id);
    if !resolved.starts_with(&root) {
        bail!("目标岗位包路径越界");
    }
    if !resolved.is_dir() {
        bail!(
            "未找到受管岗位包 '{}'（预期路径: {}）",
            role_id,
            resolved.display()
        );
    }
    resolved
        .canonicalize()
        .with_context(|| format!("规范化受管岗位包目录失败: {}", resolved.display()))
}

fn check_endpoint_scheme(endpoint: &str, allow_empty: bool) -> bool {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return allow_empty;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    if rest.trim().is_empty() {
        return false;
    }
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http"
            | "https"
            | "postgres"
            | "postgresql"
            | "mysql"
            | "sqlite"
            | "redis"
            | "rediss"
            | "ws"
            | "wss"
            | "tcp"
            | "mcp"
            | "stdio"
            | "unix"
    )
}

fn parse_host_port(endpoint: &str) -> Option<(String, u16)> {
    let trimmed = endpoint.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    let scheme_lc = scheme.to_ascii_lowercase();
    if matches!(scheme_lc.as_str(), "sqlite" | "stdio" | "unix") {
        return None;
    }
    let after_auth = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
    let authority = after_auth
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if authority.is_empty() {
        return None;
    }
    if let Some(bracket_rest) = authority.strip_prefix('[') {
        let (host, tail) = bracket_rest.split_once(']')?;
        let port = if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else {
            default_port_for_scheme(&scheme_lc)?
        };
        return Some((host.to_string(), port));
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        let port = port_str.parse::<u16>().ok()?;
        if host.is_empty() {
            return None;
        }
        return Some((host.to_string(), port));
    }
    let port = default_port_for_scheme(&scheme_lc)?;
    Some((authority.to_string(), port))
}

fn default_port_for_scheme(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "postgres" | "postgresql" => Some(5432),
        "mysql" => Some(3306),
        "redis" | "rediss" => Some(6379),
        _ => None,
    }
}

fn probe_tcp(host: &str, port: u16) -> (bool, u64) {
    let start = Instant::now();
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return (false, start.elapsed().as_millis() as u64);
    };
    let timeout = Duration::from_millis(TCP_PROBE_TIMEOUT_MS);
    for addr in addrs {
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return (true, start.elapsed().as_millis() as u64);
        }
    }
    (false, start.elapsed().as_millis() as u64)
}

struct ConnectorInspectInput<'a> {
    kind: &'a str,
    name: &'a str,
    mode: &'a str,
    endpoint: &'a str,
    auth_env_var: Option<&'a str>,
    secret_fields: Vec<&'a str>,
    allow_empty_endpoint: bool,
    health_endpoint: Option<&'a str>,
}

fn inspect_single_connector(
    input: ConnectorInspectInput<'_>,
    check_live_tcp: bool,
    blockers: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> ConnectorCheckItem {
    let mut issues = Vec::new();
    let secret_clean = !input.secret_fields.iter().any(|s| has_secret_leak(s));
    if !secret_clean {
        let msg = format!(
            "连接器 {}:{} 检测到明文密钥或凭据（严禁写入契约文件）",
            input.kind, input.name
        );
        issues.push(msg.clone());
        blockers.push(msg);
    }

    let auth_env = input
        .auth_env_var
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let env_present = match &auth_env {
        Some(var_name) => {
            let present = std::env::var_os(var_name)
                .map(|v| !v.is_empty())
                .unwrap_or(false);
            if !present {
                let msg = format!(
                    "连接器 {}:{} 缺少环境变量 {}",
                    input.kind, input.name, var_name
                );
                issues.push(msg.clone());
                blockers.push(msg);
            }
            present
        }
        None => true,
    };

    let scheme_ok = check_endpoint_scheme(input.endpoint, input.allow_empty_endpoint);
    if !scheme_ok {
        let msg = format!(
            "连接器 {}:{} endpoint 协议不合法: '{}'",
            input.kind, input.name, input.endpoint
        );
        issues.push(msg.clone());
        blockers.push(msg);
    }

    let mode_norm = input.mode.trim();
    let mut policy_consistent = true;
    if !matches!(mode_norm, "read_only" | "supervised_write") {
        policy_consistent = false;
        let msg = format!(
            "连接器 {}:{} mode 非法: '{}'（仅允许 read_only | supervised_write）",
            input.kind, input.name, mode_norm
        );
        issues.push(msg.clone());
        blockers.push(msg);
    } else if mode_norm == "supervised_write" && auth_env.is_none() {
        warnings.push(format!(
            "连接器 {}:{} 为 supervised_write 但未声明 auth_env_var/dsn_env",
            input.kind, input.name
        ));
    }
    if mode_norm == "supervised_write"
        && input
            .health_endpoint
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
    {
        warnings.push(format!(
            "连接器 {}:{} 为 supervised_write 但未配置 health_endpoint",
            input.kind, input.name
        ));
    }

    let (tcp_checked, tcp_reachable, tcp_latency_ms) = if check_live_tcp && scheme_ok {
        if let Some((host, port)) = parse_host_port(input.endpoint) {
            let (ok, ms) = probe_tcp(&host, port);
            if !ok {
                let msg = format!(
                    "连接器 {}:{} TCP 探活不可达 ({}:{}, timeout={}ms)",
                    input.kind, input.name, host, port, TCP_PROBE_TIMEOUT_MS
                );
                issues.push(msg.clone());
                blockers.push(msg);
            }
            (true, Some(ok), Some(ms))
        } else {
            (false, None, None)
        }
    } else {
        (false, None, None)
    };

    ConnectorCheckItem {
        kind: input.kind.to_string(),
        name: input.name.to_string(),
        mode: mode_norm.to_string(),
        endpoint: input.endpoint.to_string(),
        auth_env_var: auth_env,
        env_present,
        secret_clean,
        scheme_ok,
        policy_consistent,
        tcp_checked,
        tcp_reachable,
        tcp_latency_ms,
        issues,
    }
}

fn fallback_role_id(pack_dir: &Path) -> String {
    let raw = fs::read_to_string(pack_dir.join("role.toml")).unwrap_or_default();
    #[derive(Deserialize)]
    struct MinRole {
        role: MinRoleInner,
    }
    #[derive(Deserialize)]
    struct MinRoleInner {
        id: String,
    }
    toml::from_str::<MinRole>(&raw)
        .map(|m| m.role.id)
        .unwrap_or_else(|_| {
            pack_dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "unknown".to_string())
        })
}

fn compute_manifest_only_sha256(pack_dir: &Path) -> String {
    let mut buf = String::new();
    for name in REQUIRED_MANIFESTS {
        let path = pack_dir.join(name);
        if let Ok(raw) = fs::read_to_string(&path) {
            let norm = normalize_lf(&raw);
            buf.push_str(name);
            buf.push(':');
            buf.push_str(&sha256_hex(norm.as_bytes()));
            buf.push('\n');
        }
    }
    sha256_hex(buf.as_bytes())
}

/// 执行 FDE 岗位包连接器与五文件契约活体体检（Fail-Closed，零额外 LLM Token）。
pub fn run_role_doctor(
    storage: &Storage,
    target: &str,
    check_live_tcp: bool,
) -> Result<RoleDoctorReport> {
    let pack_dir = match resolve_role_pack_target(storage, target) {
        Ok(dir) => dir,
        Err(e) => {
            record_doctor_metric("error");
            emit_fde_role_telemetry(storage, "role_doctor", "error", target, &e.to_string());
            return Err(e);
        }
    };

    let mut readiness_checks = Vec::new();
    let mut connector_checks = Vec::new();
    let mut placeholder_set = BTreeSet::new();
    let mut warnings = Vec::new();
    let mut blockers = Vec::new();

    // 1. 检查 5 文件契约存在性并收集占位符
    for name in REQUIRED_MANIFESTS {
        let path = pack_dir.join(name);
        if path.is_file() {
            match fs::read_to_string(&path) {
                Ok(raw) => {
                    for p in scan_placeholders(&raw) {
                        placeholder_set.insert(p);
                    }
                    readiness_checks.push(DoctorCheckItem {
                        id: format!("manifest:{name}"),
                        status: "ok".to_string(),
                        detail: format!("已存在（{} bytes）", raw.len()),
                    });
                }
                Err(e) => {
                    let msg = format!("读取契约文件 {name} 失败: {e}");
                    blockers.push(msg.clone());
                    readiness_checks.push(DoctorCheckItem {
                        id: format!("manifest:{name}"),
                        status: "error".to_string(),
                        detail: msg,
                    });
                }
            }
        } else {
            let msg = format!("缺少必需契约文件: {name}");
            blockers.push(msg.clone());
            readiness_checks.push(DoctorCheckItem {
                id: format!("manifest:{name}"),
                status: "error".to_string(),
                detail: msg,
            });
        }
    }

    // 2. 尝试完整加载 RolePackBundle 计算指纹与语料占位符
    let (role_id, pack_sha256) = match RolePackBundle::load_from_dir(&pack_dir) {
        Ok(bundle) => {
            readiness_checks.push(DoctorCheckItem {
                id: "bundle:schema".to_string(),
                status: "ok".to_string(),
                detail: "五文件契约 schema 校验通过".to_string(),
            });
            for src in &bundle.corpus.sources {
                if let Ok(files) = resolve_corpus_files(&pack_dir, src) {
                    for f in files {
                        if let Ok(text) = fs::read_to_string(&f) {
                            for p in scan_placeholders(&text) {
                                placeholder_set.insert(p);
                            }
                        }
                    }
                }
            }
            (bundle.role.role.id, bundle.pack_sha256)
        }
        Err(e) => {
            let msg = format!("岗位包契约静态校验未通过: {e:#}");
            blockers.push(msg.clone());
            readiness_checks.push(DoctorCheckItem {
                id: "bundle:schema".to_string(),
                status: "error".to_string(),
                detail: msg,
            });
            if let Ok(raw_corpus) = fs::read_to_string(pack_dir.join("corpus.toml")) {
                if let Ok(corpus) = toml::from_str::<CorpusManifest>(&raw_corpus) {
                    for src in &corpus.sources {
                        if let Ok(files) = resolve_corpus_files(&pack_dir, src) {
                            for f in files {
                                if let Ok(text) = fs::read_to_string(&f) {
                                    for p in scan_placeholders(&text) {
                                        placeholder_set.insert(p);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            (
                fallback_role_id(&pack_dir),
                compute_manifest_only_sha256(&pack_dir),
            )
        }
    };

    // 3. 解析 connectors.toml（跳过 validate 以产出细粒度明文密钥与缺失 env 诊断）
    let connectors_path = pack_dir.join("connectors.toml");
    if let Ok(raw_conn) = fs::read_to_string(&connectors_path) {
        match toml::from_str::<ConnectorsManifest>(&raw_conn) {
            Ok(conn) => {
                for c in &conn.mcp {
                    let mut fields: Vec<&str> = vec![&c.command, &c.endpoint];
                    for a in &c.args {
                        fields.push(a.as_str());
                    }
                    if let Some(ex) = c.usage_example.as_deref() {
                        fields.push(ex);
                    }
                    connector_checks.push(inspect_single_connector(
                        ConnectorInspectInput {
                            kind: "mcp",
                            name: &c.name,
                            mode: &c.mode,
                            endpoint: &c.endpoint,
                            auth_env_var: c.auth_env_var.as_deref(),
                            secret_fields: fields,
                            allow_empty_endpoint: !c.command.trim().is_empty(),
                            health_endpoint: c.health_endpoint.as_deref(),
                        },
                        check_live_tcp,
                        &mut blockers,
                        &mut warnings,
                    ));
                }
                for c in &conn.api {
                    let mut fields: Vec<&str> = vec![&c.endpoint];
                    if let Some(ex) = c.usage_example.as_deref() {
                        fields.push(ex);
                    }
                    connector_checks.push(inspect_single_connector(
                        ConnectorInspectInput {
                            kind: "api",
                            name: &c.name,
                            mode: &c.mode,
                            endpoint: &c.endpoint,
                            auth_env_var: c.auth_env_var.as_deref(),
                            secret_fields: fields,
                            allow_empty_endpoint: false,
                            health_endpoint: c.health_endpoint.as_deref(),
                        },
                        check_live_tcp,
                        &mut blockers,
                        &mut warnings,
                    ));
                }
                for c in &conn.databases {
                    let mut fields: Vec<&str> = vec![&c.endpoint];
                    if let Some(ex) = c.usage_example.as_deref() {
                        fields.push(ex);
                    }
                    connector_checks.push(inspect_single_connector(
                        ConnectorInspectInput {
                            kind: "database",
                            name: &c.name,
                            mode: &c.mode,
                            endpoint: &c.endpoint,
                            auth_env_var: c.dsn_env.as_deref(),
                            secret_fields: fields,
                            allow_empty_endpoint: false,
                            health_endpoint: c.health_endpoint.as_deref(),
                        },
                        check_live_tcp,
                        &mut blockers,
                        &mut warnings,
                    ));
                }
            }
            Err(e) => {
                blockers.push(format!("解析 connectors.toml 失败: {e}"));
            }
        }
    }

    // 4. 占位符门禁
    let unresolved_placeholders: Vec<String> = placeholder_set.into_iter().collect();
    if !unresolved_placeholders.is_empty() {
        let msg = format!(
            "检测到 {} 个未解析占位符: {}",
            unresolved_placeholders.len(),
            unresolved_placeholders
                .iter()
                .map(|k| format!("{{{{{k}}}}}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        blockers.push(msg.clone());
        readiness_checks.push(DoctorCheckItem {
            id: "placeholders:unresolved".to_string(),
            status: "error".to_string(),
            detail: msg,
        });
    } else {
        readiness_checks.push(DoctorCheckItem {
            id: "placeholders:unresolved".to_string(),
            status: "ok".to_string(),
            detail: "无未解析 {{PLACEHOLDER}} 占位符".to_string(),
        });
    }

    let overall_ok = blockers.is_empty();
    let outcome = if overall_ok { "ok" } else { "blocked" };
    record_doctor_metric(outcome);
    emit_fde_role_telemetry(
        storage,
        "role_doctor",
        outcome,
        &role_id,
        &format!(
            "overall_ok={overall_ok} connectors={} blockers={} warnings={} live_tcp={check_live_tcp}",
            connector_checks.len(),
            blockers.len(),
            warnings.len()
        ),
    );

    Ok(RoleDoctorReport {
        role_id,
        pack_dir: pack_dir.display().to_string(),
        pack_sha256,
        overall_ok,
        readiness_checks,
        connector_checks,
        unresolved_placeholders,
        warnings,
        blockers,
        checked_at: Utc::now().to_rfc3339(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecosystem::role_pack::init_role_pack_scaffold;
    use tempfile::TempDir;

    fn open_mem_storage() -> Storage {
        Storage::open_in_memory().expect("open mem storage")
    }

    fn make_clean_pack(dir: &Path) {
        init_role_pack_scaffold(dir, "doc-test-role", Some("体检测试角色"), false)
            .expect("init scaffold");
        fs::write(
            dir.join("connectors.toml"),
            r#"schema_version = "agent-body.role-connectors.v1"

[[api]]
name = "crm_ro"
endpoint = "https://example.invalid/api"
auth_type = "bearer"
auth_env_var = "PATH"
mode = "read_only"
capabilities = "read customers"
"#,
        )
        .expect("write connectors");
    }

    #[test]
    fn doctor_passes_on_clean_pack_with_present_env() {
        let tmp = TempDir::new().expect("tempdir");
        make_clean_pack(tmp.path());
        let storage = open_mem_storage();
        let report =
            run_role_doctor(&storage, tmp.path().to_str().expect("path"), false).expect("doctor");
        assert!(report.overall_ok, "blockers={:?}", report.blockers);
        assert!(report.unresolved_placeholders.is_empty());
        assert_eq!(report.connector_checks.len(), 1);
        assert!(report.connector_checks[0].env_present);
        assert!(report.connector_checks[0].secret_clean);
    }

    #[test]
    fn doctor_blocks_missing_env_var() {
        let tmp = TempDir::new().expect("tempdir");
        make_clean_pack(tmp.path());
        fs::write(
            tmp.path().join("connectors.toml"),
            r#"schema_version = "agent-body.role-connectors.v1"

[[databases]]
name = "orders_pg"
engine = "postgresql"
endpoint = "postgresql://db.example.invalid:5432/orders"
dsn_env = "AGENT_BODY_NONEXISTENT_DOCTOR_DSN_999"
mode = "read_only"
"#,
        )
        .expect("write connectors");
        let storage = open_mem_storage();
        let report =
            run_role_doctor(&storage, tmp.path().to_str().expect("path"), false).expect("doctor");
        assert!(!report.overall_ok);
        assert!(!report.connector_checks[0].env_present);
        assert!(report
            .blockers
            .iter()
            .any(|b| b.contains("AGENT_BODY_NONEXISTENT_DOCTOR_DSN_999")));
    }

    #[test]
    fn doctor_blocks_plaintext_secret_and_placeholders() {
        let tmp = TempDir::new().expect("tempdir");
        make_clean_pack(tmp.path());
        fs::write(
            tmp.path().join("connectors.toml"),
            r#"schema_version = "agent-body.role-connectors.v1"

[[databases]]
name = "bad_pg"
engine = "postgresql"
endpoint = "postgresql://admin:SuperSecretPass@{{DB_HOST}}:5432/prod"
mode = "read_only"
"#,
        )
        .expect("write connectors");
        let storage = open_mem_storage();
        let report =
            run_role_doctor(&storage, tmp.path().to_str().expect("path"), false).expect("doctor");
        assert!(!report.overall_ok);
        assert!(!report.connector_checks[0].secret_clean);
        assert!(report.unresolved_placeholders.contains(&"DB_HOST".to_string()));
        assert!(report.blockers.iter().any(|b| b.contains("明文密钥")));
    }

    #[test]
    fn scan_placeholders_handles_clean_and_nested_braces() {
        let sample = "host={{DB_HOST}} tenant={{TENANT_ID}} json={\"a\":1} repeat={{DB_HOST}}";
        assert_eq!(
            scan_placeholders(sample),
            vec!["DB_HOST".to_string(), "TENANT_ID".to_string()]
        );
    }
}
