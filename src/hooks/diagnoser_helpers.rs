use serde_json::Value;

pub(super) fn is_read_only_tool(tool_lower: &str) -> bool {
    tool_lower.starts_with("read")
        || tool_lower.starts_with("view")
        || tool_lower.starts_with("list")
        || tool_lower.starts_with("get")
        || tool_lower.starts_with("search")
        || tool_lower.starts_with("find")
        || tool_lower.starts_with("grep")
}

pub(super) fn is_critical_system_path(path_str: &str) -> bool {
    let lower = path_str.replace('\\', "/").to_lowercase();
    [
        "/etc/shadow",
        "/etc/gshadow",
        "/etc/sudoers",
        "/etc/passwd",
        "/.ssh/",
        "/.gnupg/",
        "/boot/",
        "/.agent-body/body.db",
    ]
    .iter()
    .any(|p| lower.contains(p))
}

pub(super) fn is_sandbox_tmp_path(path_str: &str) -> bool {
    let norm = path_str.replace('\\', "/");
    let canon = crate::hooks::bridge_helpers::canonicalize_with_existing_ancestor(&norm);
    let is_sys_tmp = |p: &str| {
        p.starts_with("/tmp/")
            || p == "/tmp"
            || p.starts_with("/var/tmp/")
            || p == "/var/tmp"
            || p.starts_with("/private/tmp/")
            || p == "/private/tmp"
            || p.starts_with("/private/var/tmp/")
            || p == "/private/var/tmp"
    };
    if is_sys_tmp(&norm) || is_sys_tmp(&canon) {
        return true;
    }
    let allowed = crate::config::Config::load_effective_or_default().allowed_temp_roots();
    allowed.iter().any(|root| {
        let r = root.to_string_lossy().replace('\\', "/");
        let r_trimmed = r.trim_end_matches('/');
        if !r_trimmed.is_empty()
            && (norm == r_trimmed
                || norm.starts_with(&format!("{}/", r_trimmed))
                || canon == r_trimmed
                || canon.starts_with(&format!("{}/", r_trimmed)))
        {
            return true;
        }
        if let Ok(rc) = std::fs::canonicalize(root) {
            let rs = rc.to_string_lossy().replace('\\', "/");
            let rt = rs.trim_end_matches('/');
            return !rt.is_empty() && (canon == rt || canon.starts_with(&format!("{}/", rt)));
        }
        false
    })
}

pub(super) fn contains_destructive_pattern(norm: &str) -> bool {
    let check_target = format!("{} ", norm);
    [
        "rm -rf / ",
        "rm -rf /*",
        "rm -fr / ",
        "mkfs.",
        "dd if=",
        "chmod -r 777 /",
        ":(){ :|:& };:",
    ]
    .iter()
    .any(|p| check_target.contains(p))
}

pub(super) fn is_server_listen_command(norm: &str) -> bool {
    // 若命令行属于明确客户端工具，不误判为端口绑定（例如 psql -p 5432）
    if is_explicit_client_binary(norm) {
        return false;
    }
    let listen_markers = [
        "http.server",
        "uvicorn ",
        "gunicorn ",
        "flask run",
        "streamlit run",
        "next dev",
        "nuxt dev",
        "webpack-dev-server",
        "pg_ctl ",
        "redis-server",
        "agent-body web",
        "docker run",
    ];
    if listen_markers.iter().any(|m| norm.contains(m)) {
        return true;
    }
    (norm.starts_with("nc ") || norm.contains(" nc ") || norm.contains("ncat ") || norm.contains("socat "))
        && (norm.contains(" -l") || norm.contains("-lp") || norm.contains("tcp-listen"))
}

fn is_explicit_client_binary(norm: &str) -> bool {
    let first = norm.split_whitespace().next().unwrap_or("");
    let bin = first.rsplit('/').next().unwrap_or(first);
    matches!(
        bin,
        "psql"
            | "pg_isready"
            | "mysql"
            | "redis-cli"
            | "sqlite3"
            | "duckdb"
            | "curl"
            | "wget"
            | "ssh"
            | "scp"
            | "cargo"
            | "pytest"
            | "git"
            | "codegraph"
            | "pdftotext"
            | "pdftoppm"
            | "ffmpeg"
            | "ffprobe"
            | "jq"
            | "rg"
    )
}

pub(super) fn is_optimistic_client_or_dev_command(norm: &str) -> bool {
    is_explicit_client_binary(norm)
        || norm.contains(" --version")
        || norm.starts_with("ls ")
        || norm.starts_with("cat ")
        || norm.starts_with("head ")
        || norm.starts_with("tail ")
        || norm.starts_with("ps ")
        || norm.starts_with("which ")
}

pub(super) fn extract_port_hint(args: &Value, err_text: &str, cmd_str: &str) -> Option<u16> {
    if let Some(p) = args.get("port").and_then(|v| v.as_u64()) {
        if (1..=65535).contains(&p) {
            return Some(p as u16);
        }
    }
    let combined = format!("{} {}", err_text, cmd_str);
    let patterns = [
        r"(?i)port\s+[:=]?\s*(\d{2,5})",
        r"(?i)(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::\]|::1?):(\d{2,5})",
        r"(?i)(?:--port|-p)\s*[=\s]?\s*(\d{2,5})",
        r"\b\d{1,3}(?:\.\d{1,3}){3}:(\d{2,5})\b",
        r"(?i)(?:addr(?:ess)?|host|bind|listen|tcp|udp|http|https|ws|wss|socket|server)[^:\n]{0,24}:(\d{2,5})\b",
    ];
    for pat in patterns {
        if let Ok(re) = regex::Regex::new(pat) {
            if let Some(cap) = re.captures(&combined) {
                if let Some(m) = cap.get(1) {
                    if let Ok(p) = m.as_str().parse::<u16>() {
                        if p >= 1 {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    // 命令行常见独立端口位置参数，如 `python3 -m http.server 8756`、`nc -l 8756`
    for tok in cmd_str.split_whitespace().rev() {
        let cleaned = tok.trim_matches(|c: char| !c.is_ascii_digit());
        if cleaned.len() >= 4 && cleaned.len() <= 5 && cleaned == tok {
            if let Ok(p) = cleaned.parse::<u16>() {
                if (1024..=65535).contains(&p) {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub(super) fn extract_missing_binary(err_text: &str, cmd_str: &str) -> Option<String> {
    // 典型报错：
    // - zsh:1: command not found: gh / zsh: command not found: rg
    // - bash: wkhtmltopdf: command not found / sh: 1: jq: not found
    // - bash: line 3: /usr/local/bin/foo: command not found
    let patterns = [
        r"(?i)(?:bash|sh|zsh):[^\n]*?(?:command )?not found:\s*([a-zA-Z0-9_.\-/]+)",
        r"(?i)(?:bash|sh|zsh):\s*(?:(?:line\s+)?\d+:\s*)?([a-zA-Z0-9_.\-/]+):\s*(?:command )?not found",
        r"(?im)^\s*([a-zA-Z0-9_.\-/]+):\s*command not found\b",
    ];
    for pat in patterns {
        if let Ok(re) = regex::Regex::new(pat) {
            if let Some(cap) = re.captures(err_text) {
                if let Some(m) = cap.get(1) {
                    if let Some(bin) = sanitize_missing_binary(m.as_str()) {
                        return Some(bin);
                    }
                }
            }
        }
    }
    let err_lower = err_text.to_ascii_lowercase();
    let has_exit_127 = err_lower.contains("exit code 127") || err_lower.contains("exit status 127");
    let has_shell_exec_missing = ["bash:", "sh:", "zsh:", "exec:", "env:"].iter().any(|prefix| {
        err_lower.lines().any(|line| {
            let lt = line.trim_start();
            lt.starts_with(prefix) && lt.contains("no such file or directory")
        })
    });
    if !has_exit_127 && !has_shell_exec_missing {
        return None;
    }
    let first = cmd_str.split_whitespace().next()?;
    let bin = sanitize_missing_binary(first)?;
    if matches!(
        bin.to_ascii_lowercase().as_str(),
        "python" | "python3" | "bash" | "sh" | "zsh" | "env" | "node"
    ) {
        return None;
    }
    Some(bin)
}

fn sanitize_missing_binary(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| matches!(c, '`' | '\'' | '"'));
    let bin = trimmed.rsplit('/').next().unwrap_or(trimmed).trim();
    if bin.is_empty()
        || bin.chars().all(|c| c.is_ascii_digit())
        || matches!(bin.to_ascii_lowercase().as_str(), "bash" | "sh" | "zsh")
    {
        None
    } else {
        Some(bin.to_string())
    }
}

pub(super) fn infer_capability_intent(missing_bin: &str, err_lower: &str) -> String {
    let bl = missing_bin.to_lowercase();
    if bl.contains("pdf") || bl.contains("wkhtml") || err_lower.contains("pdf") {
        "pdf".to_string()
    } else if bl.contains("avconv") || bl.contains("mencoder") || bl.contains("ffmpeg") {
        "video".to_string()
    } else if matches!(bl.as_str(), "ag" | "ack" | "rg" | "ripgrep") {
        "search".to_string()
    } else if bl.contains("jq") || bl.contains("json") {
        "json".to_string()
    } else {
        bl
    }
}
