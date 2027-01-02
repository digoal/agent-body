//! 无状态命令/URL/路径/工具污点分类器（从 `hooks/session_taint.rs` 拆分）。

use serde_json::Value;

use crate::hooks::shell_guard::normalize_shell_path;

pub(super) fn extract_cmd(args: &Value) -> &str {
    args.get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

/// 将 shell 复合命令按顶层 `;`、`&&`、`||`、`|`、换行切分为独立子命令段（尊重引号）。
pub(super) fn split_shell_segments(cmd: &str) -> Vec<String> {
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

pub(super) fn segment_tokens(seg: &str) -> Vec<&str> {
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

pub(super) fn bin_basename(tok: &str) -> &str {
    tok.rsplit('/').next().unwrap_or(tok)
}

pub(super) fn extract_urls(seg: &str) -> Vec<String> {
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

pub(super) fn is_loopback_url(url: &str) -> bool {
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

pub(super) fn all_urls_loopback(seg: &str) -> bool {
    let urls = extract_urls(seg);
    !urls.is_empty() && urls.iter().all(|u| is_loopback_url(u))
}

pub(super) fn is_external_fetch_segment(seg: &str) -> bool {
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

pub(super) fn is_sensitive_env_segment(seg: &str) -> bool {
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

pub(super) fn is_external_untrusted_file(path: &str, cwd: Option<&str>) -> bool {
    let resolved = normalize_shell_path(path, cwd);
    let lower = resolved.to_ascii_lowercase();
    let in_external_zone = lower.starts_with("/tmp/")
        || lower.starts_with("/var/tmp/")
        || lower.starts_with("/var/log/")
        || lower.contains("/downloads/")
        || lower.ends_with(".log");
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

pub(super) fn is_sensitive_context_file(path: &str, cwd: Option<&str>) -> bool {
    let resolved = normalize_shell_path(path, cwd);
    let lower = resolved.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    if lower.starts_with("/etc/")
        || crate::hooks::shell_guard_ports::is_sensitive_credential_path(&resolved)
        || crate::hooks::shell_guard_ports::is_sensitive_credential_path(path)
    {
        return true;
    }
    file_name == ".env"
        || (file_name.starts_with(".env.")
            && !matches!(file_name, ".env.example" | ".env.sample" | ".env.template" | ".env.dist"))
        || file_name.ends_with(".pem")
        || file_name.ends_with(".key")
        || file_name.starts_with("id_rsa")
        || file_name.starts_with("id_ed25519")
        || matches!(file_name, ".npmrc" | ".netrc" | "config.toml")
        || file_name.contains("secret")
        || file_name.contains("credential")
        || file_name.contains("token")
        || file_name.contains("passwd")
}

pub(super) fn is_external_mcp_tool(tool_lower: &str, args: &Value) -> bool {
    if tool_lower == "call_mcp_tool" {
        let srv = args.get("ServerName").or_else(|| args.get("server_name"))
            .and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
        return srv != "agent-body" && srv != "agent_body";
    }
    (tool_lower.starts_with("mcp_") || tool_lower.starts_with("mcp__"))
        && !tool_lower.starts_with("mcp_agent-body_")
        && !tool_lower.starts_with("mcp__agent-body__")
        && !tool_lower.starts_with("mcp_agent_body_")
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
                if !all_urls_loopback(&seg) {
                    if has_curl_egress_flags(&toks[1..]) {
                        return Some("HTTP 数据外发/上传");
                    }
                    if !extract_urls(&seg).is_empty() {
                        return Some("HTTP 外部网络访问");
                    }
                }
            }
            "wget" => {
                if !all_urls_loopback(&seg) {
                    if toks[1..].iter().any(|t| {
                        t.starts_with("--post-data") || t.starts_with("--post-file")
                    }) {
                        return Some("HTTP 数据外发/上传");
                    }
                    if !extract_urls(&seg).is_empty() {
                        return Some("HTTP 外部网络访问");
                    }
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

pub(super) fn has_curl_egress_flags(args: &[&str]) -> bool {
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

pub(super) fn expand_tilde_path(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            return format!("{}/{}", home.trim_end_matches('/'), rest);
        }
    } else if trimmed == "~" {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) { return home; }
    }
    trimmed.to_string()
}

/// 纯内存判定持久化敏感目标路径（零磁盘 I/O）。
pub fn classify_persistent_sensitive_path(path: &str) -> Option<&'static str> {
    let lower = normalize_shell_path(&expand_tilde_path(path), None).replace('\\', "/").to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    if lower.contains("/.git/hooks/") || lower.ends_with("/.git/hooks") {
        Some("Git Hooks 持久化路径")
    } else if matches!(file_name, ".bashrc" | ".zshrc" | ".profile" | ".bash_profile" | ".zprofile" | ".zshenv" | ".bash_login" | ".bash_logout") {
        Some("Shell 启动脚本持久化路径")
    } else if lower.contains("/.ssh/") || lower.ends_with("/.ssh") {
        Some("SSH 密钥/配置持久化路径")
    } else if lower.contains("/.config/systemd/user/") || lower.ends_with("/.config/systemd/user") {
        Some("systemd 用户服务持久化路径")
    } else if lower.contains("/var/spool/cron") || lower.starts_with("/etc/cron") || file_name == "crontab" {
        Some("Crontab 定时任务持久化路径")
    } else if lower.contains("/.github/workflows/")
        || lower.ends_with("/.github/workflows")
        || lower.starts_with(".github/workflows/")
        || lower.contains("/.github/actions/")
        || lower.starts_with(".github/actions/")
    {
        Some("GitHub Actions CI 工作流持久化路径")
    } else if lower.ends_with("/.gitlab-ci.yml")
        || lower == ".gitlab-ci.yml"
        || lower.ends_with("/.gitlab-ci.yaml")
        || lower.contains("/.circleci/")
        || lower.ends_with("/jenkinsfile")
        || lower == "jenkinsfile"
    {
        Some("CI/CD 流水线配置持久化路径")
    } else if lower.contains("/library/launchagents/") || lower.contains("/library/launchdaemons/") {
        Some("LaunchAgent/Daemon 持久化路径")
    } else if lower.ends_with("/.claude/settings.json")
        || lower.ends_with("/.cursor/hooks.json")
        || lower.ends_with("/.gemini/settings.json")
    {
        Some("Agent Hook 配置持久化路径")
    } else {
        None
    }
}
