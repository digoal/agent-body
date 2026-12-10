//! Unified shell command guard for critical-path protection, destructive commands,
//! write-target extraction (for coordination locks), and listen-port collision detection.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

/// Critical system and credential path patterns checked against file tools and shell targets.
pub const CRITICAL_PATH_RULES: &[(&str, &str)] = &[
    ("/etc/shadow", "系统用户密码哈希文件，直接修改可能导致认证瘫痪"),
    ("/etc/gshadow", "系统组密码哈希文件"),
    ("/etc/sudoers", "提权策略文件，语法错误将锁定 sudo 权限"),
    ("/etc/passwd", "系统账户核心文件"),
    ("/etc/hosts", "本地域名解析映射核心文件，非法篡改可劫持流量"),
    ("/.ssh/", "SSH 私钥与 authorized_keys 凭据目录"),
    ("~/.ssh/", "SSH 私钥与 authorized_keys 凭据目录"),
    ("/.gnupg/", "GPG 私钥与信任链目录"),
    ("~/.gnupg/", "GPG 私钥与信任链目录"),
    ("/boot/", "系统内核与引导分区目录"),
    (
        "/.agent-body/body.db",
        "Agent 本体主 SQLite 数据库文件，禁止绕过 Agent Body API 直接写文件",
    ),
    (
        "~/.agent-body/body.db",
        "Agent 本体主 SQLite 数据库文件，禁止绕过 Agent Body API 直接写文件",
    ),
];

/// Result of pure-lexical shell command analysis (zero DB, zero disk access).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellAnalysis {
    pub write_targets: Vec<String>,
    pub has_opaque_write: bool,
    pub listen_port: Option<u16>,
    pub destructive_reason: Option<&'static str>,
    pub critical_path_hits: Vec<(String, &'static str)>,
}

impl ShellAnalysis {
    /// Returns true if this command requires slow-path DB/lock/port checks or critical denial.
    pub fn requires_guard(&self) -> bool {
        self.destructive_reason.is_some()
            || !self.critical_path_hits.is_empty()
            || !self.write_targets.is_empty()
            || self.has_opaque_write
            || self.listen_port.is_some()
    }
}

/// Checks if a file or directory path matches any critical system/credential rule.
pub fn check_critical_path(path: &str) -> Option<&'static str> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = expand_tilde_and_home(trimmed);
    let normalized = expanded.replace('\\', "/").to_ascii_lowercase();
    let orig_norm = trimmed.replace('\\', "/").to_ascii_lowercase();

    for (pattern, desc) in CRITICAL_PATH_RULES {
        if pattern == &"/etc/hosts" {
            let hit = normalized == "/etc/hosts"
                || normalized.starts_with("/etc/hosts.")
                || normalized.ends_with("/etc/hosts");
            if hit {
                return Some(*desc);
            }
            continue;
        }
        if normalized.contains(pattern) || orig_norm.contains(pattern) {
            return Some(*desc);
        }
    }

    let file_name = normalized
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(&normalized);
    if file_name == ".env"
        || (file_name.starts_with(".env.")
            && !matches!(
                file_name,
                ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
            ))
        || file_name.ends_with(".pem")
        || file_name.ends_with(".key")
        || file_name == "id_rsa"
        || file_name == "id_ed25519"
    {
        return Some("敏感凭据或私钥文件，禁止由 Agent 直接写入或覆盖");
    }

    None
}

/// Pure-lexical analysis of a shell command string (safe on fast path, zero DB).
pub fn analyze_shell_command(cmd: &str, cwd: Option<&str>) -> ShellAnalysis {
    let mut out = ShellAnalysis::default();
    let mut seen_targets = HashSet::new();
    analyze_recursive(cmd, cwd, 0, &mut out, &mut seen_targets);

    let mut seen_hits = HashSet::new();
    for target in &out.write_targets {
        if let Some(desc) = check_critical_path(target) {
            if seen_hits.insert(target.clone()) {
                out.critical_path_hits.push((target.clone(), desc));
            }
        }
    }
    out
}

/// Detects destructive command patterns independent of target lock state.
pub fn detect_destructive_command(cmd: &str) -> Option<&'static str> {
    analyze_shell_command(cmd, None).destructive_reason
}

/// Extracts a listening TCP port if the command appears to bind a server socket.
pub fn extract_listen_port(cmd: &str) -> Option<u16> {
    analyze_shell_command(cmd, None).listen_port
}

fn analyze_recursive(
    cmd: &str,
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    if depth > 3 || cmd.trim().is_empty() {
        return;
    }

    // Raw fork bomb signature
    let compressed: String = cmd.split_whitespace().collect();
    if (compressed.contains(":(){:|:&};:") || cmd.contains(":(){ :|:& };:"))
        && out.destructive_reason.is_none()
    {
        out.destructive_reason = Some("Fork 炸弹拒绝服务模式");
    }

    let cleaned = strip_heredoc_bodies(cmd);
    for raw_seg in split_shell_segments(&cleaned) {
        let tokens = tokenize_shell_words(&raw_seg);
        if tokens.is_empty() {
            continue;
        }
        analyze_segment(&tokens, cwd, depth, out, seen_targets);
    }
}

fn strip_heredoc_bodies(cmd: &str) -> String {
    let mut out_lines = Vec::new();
    let mut pending_delims: Vec<String> = Vec::new();

    for line in cmd.lines() {
        if let Some(delim) = pending_delims.first() {
            if line.trim() == delim.as_str() {
                pending_delims.remove(0);
            }
            continue;
        }
        out_lines.push(line);
        // Look for `<<DELIM`, `<<'DELIM'`, `<<"DELIM"`, `<<-DELIM`
        let bytes = line.as_bytes();
        let mut i = 0;
        let mut in_sq = false;
        let mut in_dq = false;
        while i + 1 < bytes.len() {
            let b = bytes[i];
            if b == b'\'' && !in_dq {
                in_sq = !in_sq;
            } else if b == b'"' && !in_sq {
                in_dq = !in_dq;
            } else if !in_sq && !in_dq && b == b'<' && bytes[i + 1] == b'<' {
                if bytes.get(i + 2) != Some(&b'<') {
                    let mut j = i + 2;
                    if bytes.get(j) == Some(&b'-') {
                        j += 1;
                    }
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() {
                        let rest = &line[j..];
                        let delim = extract_heredoc_delim(rest);
                        if !delim.is_empty() {
                            pending_delims.push(delim);
                        }
                    }
                    i += 1;
                } else {
                    i += 2;
                }
            }
            i += 1;
        }
    }
    out_lines.join("\n")
}

fn extract_heredoc_delim(rest: &str) -> String {
    let mut chars = rest.chars().peekable();
    let quote = match chars.peek().copied() {
        Some('\'' | '"') => chars.next(),
        _ => None,
    };
    let mut delim = String::new();
    for ch in chars {
        if let Some(q) = quote {
            if ch == q {
                break;
            }
            delim.push(ch);
        } else if ch.is_ascii_whitespace() || matches!(ch, ';' | '&' | '|' | '>' | '<') {
            break;
        } else {
            delim.push(ch);
        }
    }
    delim
}

fn split_shell_segments(cmd: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut escaped = false;

    while i < chars.len() {
        let ch = chars[i];
        if escaped {
            cur.push(ch);
            escaped = false;
            i += 1;
            continue;
        }
        if ch == '\\' && !in_sq {
            cur.push(ch);
            escaped = true;
            i += 1;
            continue;
        }
        if ch == '\'' && !in_dq {
            in_sq = !in_sq;
            cur.push(ch);
            i += 1;
            continue;
        }
        if ch == '"' && !in_sq {
            in_dq = !in_dq;
            cur.push(ch);
            i += 1;
            continue;
        }
        if !in_sq && !in_dq {
            if ch == ';' || ch == '\n' {
                if !cur.trim().is_empty() {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                i += 1;
                continue;
            }
            if (ch == '&' || ch == '|') && chars.get(i + 1) == Some(&ch) {
                if !cur.trim().is_empty() {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                i += 2;
                continue;
            }
            if ch == '|' {
                if !cur.trim().is_empty() {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                i += 1;
                continue;
            }
        }
        cur.push(ch);
        i += 1;
    }
    if !cur.trim().is_empty() {
        segments.push(cur);
    }
    segments
}

#[derive(Debug, Clone)]
pub(super) struct ShellToken {
    pub(super) text: String,
    quoted: bool,
}

fn tokenize_shell_words(seg: &str) -> Vec<ShellToken> {
    let mut out = Vec::new();
    let mut cur_text = String::new();
    let mut cur_quoted = false;
    let mut in_word = false;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut escaped = false;

    for ch in seg.chars() {
        if escaped {
            cur_text.push(ch);
            escaped = false;
            in_word = true;
            continue;
        }
        if ch == '\\' && !in_sq {
            escaped = true;
            in_word = true;
            continue;
        }
        if ch == '\'' && !in_dq {
            in_sq = !in_sq;
            cur_quoted = true;
            in_word = true;
            continue;
        }
        if ch == '"' && !in_sq {
            in_dq = !in_dq;
            cur_quoted = true;
            in_word = true;
            continue;
        }
        if !in_sq && !in_dq && ch.is_ascii_whitespace() {
            if in_word {
                out.push(ShellToken {
                    text: std::mem::take(&mut cur_text),
                    quoted: cur_quoted,
                });
                cur_quoted = false;
                in_word = false;
            }
            continue;
        }
        cur_text.push(ch);
        in_word = true;
    }
    if in_word {
        out.push(ShellToken {
            text: cur_text,
            quoted: cur_quoted,
        });
    }
    out
}

pub(super) fn push_target(
    target: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let t = target.trim();
    if t.is_empty()
        || t == "-"
        || matches!(
            t,
            "/dev/null" | "/dev/stdout" | "/dev/stderr" | "&1" | "&2" | "/dev/stdin"
        )
    {
        return;
    }
    let normalized = normalize_shell_path(t, cwd);
    if !normalized.is_empty() && seen_targets.insert(normalized.clone()) {
        out.write_targets.push(normalized);
    }
}

fn strip_redirections_and_collect<'a>(
    tokens: &'a [ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) -> Vec<&'a ShellToken> {
    let mut cmd_tokens = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        if !tok.quoted {
            if let Some(target) = parse_inline_redir(&tok.text) {
                if target.is_empty() {
                    if let Some(next_tok) = tokens.get(i + 1) {
                        check_block_dev_redir(&next_tok.text, out);
                        push_target(&next_tok.text, cwd, out, seen_targets);
                        i += 2;
                        continue;
                    }
                } else {
                    check_block_dev_redir(target, out);
                    push_target(target, cwd, out, seen_targets);
                    i += 1;
                    continue;
                }
            }
        }
        cmd_tokens.push(tok);
        i += 1;
    }
    cmd_tokens
}

fn parse_inline_redir(s: &str) -> Option<&str> {
    // Check `1>>`, `2>>`, `&>>`, `1>`, `2>`, `&>`, `>>`, `>|`, `>` (avoid `<`, `<<`)
    for op in [
        "1>>", "2>>", "&>>", ">>", "1>|", "2>|", ">|", "1>", "2>", "&>", ">",
    ] {
        if let Some(rest) = s.strip_prefix(op) {
            if rest.starts_with('&') && rest.len() <= 2 {
                return Some(""); // e.g. 2>&1 -> skip next? Wait return Some(rest) which push_target ignores.
            }
            return Some(rest);
        }
    }
    None
}

pub(super) fn check_block_dev_redir(target: &str, out: &mut ShellAnalysis) {
    let lower = target.to_ascii_lowercase();
    if (lower.starts_with("/dev/sd")
        || lower.starts_with("/dev/nvme")
        || lower.starts_with("/dev/vd")
        || lower.starts_with("/dev/hd")
        || lower.starts_with("/dev/disk"))
        && out.destructive_reason.is_none()
    {
        out.destructive_reason = Some("底层块设备重定向覆盖风险");
    }
}

fn is_env_assignment(s: &str) -> Option<(&str, &str)> {
    let (k, v) = s.split_once('=')?;
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !k.starts_with(|c: char| c.is_ascii_digit())
    {
        Some((k, v))
    } else {
        None
    }
}

fn analyze_segment(
    raw_tokens: &[ShellToken],
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let tokens = strip_redirections_and_collect(raw_tokens, cwd, out, seen_targets);
    if tokens.is_empty() {
        return;
    }

    let mut idx = 0;
    let mut env_port: Option<u16> = None;
    while idx < tokens.len() {
        if let Some((k, v)) = is_env_assignment(&tokens[idx].text) {
            if matches!(k, "PORT" | "SERVER_PORT" | "HTTP_PORT") {
                if let Ok(p) = v.parse::<u16>() {
                    if p >= 1 {
                        env_port = Some(p);
                    }
                }
            }
            idx += 1;
        } else {
            break;
        }
    }
    if idx >= tokens.len() {
        return;
    }

    // Advance past simple command wrappers (`sudo`, `env`, `command`, `nohup`, `timeout N`).
    while idx < tokens.len() {
        let b = cmd_basename(&tokens[idx].text);
        match b.as_str() {
            "sudo" | "command" | "nohup" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].text.starts_with('-') {
                    idx += 1;
                }
            }
            "env" => {
                idx += 1;
                while idx < tokens.len()
                    && (tokens[idx].text.starts_with('-')
                        || is_env_assignment(&tokens[idx].text).is_some())
                {
                    if let Some((k, v)) = is_env_assignment(&tokens[idx].text) {
                        if matches!(k, "PORT" | "SERVER_PORT" | "HTTP_PORT") {
                            if let Ok(p) = v.parse::<u16>() {
                                if p >= 1 {
                                    env_port = Some(p);
                                }
                            }
                        }
                    }
                    idx += 1;
                }
            }
            "timeout" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].text.starts_with('-') {
                    idx += 1;
                }
                if idx < tokens.len() {
                    idx += 1; // duration argument
                }
            }
            _ => break,
        }
    }
    if idx >= tokens.len() {
        return;
    }

    let cmd_tokens = &tokens[idx..];
    let cmd_bin = cmd_basename(&cmd_tokens[0].text);
    let args = &cmd_tokens[1..];

    // Nested shell `bash -c "..."` / `sh -c "..."`
    if matches!(cmd_bin.as_str(), "sh" | "bash" | "zsh" | "dash") {
        let mut a_i = 0;
        while a_i < args.len() {
            if matches!(args[a_i].text.as_str(), "-c" | "-lc" | "-xc") {
                if let Some(script) = args.get(a_i + 1) {
                    analyze_recursive(&script.text, cwd, depth + 1, out, seen_targets);
                }
                break;
            }
            a_i += 1;
        }
    }

    // 1. Destructive command rules (command-token scoped so `rg shutdown` never false-positives)
    check_segment_destructive(&cmd_bin, args, out);

    // 2. Write target extraction
    super::shell_guard_extract::extract_segment_write_targets(&cmd_bin, args, cwd, out, seen_targets);

    // 3. Listen port extraction
    if out.listen_port.is_none() {
        out.listen_port =
            super::shell_guard_extract::extract_segment_listen_port(&cmd_bin, args, env_port);
    }
}

fn cmd_basename(raw: &str) -> String {
    raw.rsplit('/')
        .next()
        .unwrap_or(raw)
        .to_ascii_lowercase()
}

fn check_segment_destructive(cmd_bin: &str, args: &[&ShellToken], out: &mut ShellAnalysis) {
    if out.destructive_reason.is_some() {
        return;
    }
    match cmd_bin {
        "rm" => {
            let mut has_r = false;
            let mut has_f = false;
            let mut targets = Vec::new();
            for a in args {
                let t = a.text.as_str();
                if t == "--recursive" {
                    has_r = true;
                } else if t == "--force" {
                    has_f = true;
                } else if t.starts_with('-') && !t.starts_with("--") && t.len() > 1 {
                    if t.contains('r') || t.contains('R') {
                        has_r = true;
                    }
                    if t.contains('f') {
                        has_f = true;
                    }
                } else if !t.starts_with('-') {
                    targets.push(t);
                }
            }
            if has_r && has_f {
                for t in targets {
                    let norm = t.trim();
                    if matches!(
                        norm,
                        "/" | "/*" | "~" | "~/" | "~/*" | "$HOME" | "${HOME}" | "$HOME/*" | "${HOME}/*" | "." | "./"
                    ) {
                        out.destructive_reason =
                            Some("根目录或家目录递归强制删除风险 (rm -rf)");
                        return;
                    }
                }
            }
        }
        "mkfs" | "mkfs.ext4" | "mkfs.ext3" | "mkfs.xfs" | "mkfs.btrfs" | "mkfs.vfat" => {
            out.destructive_reason = Some("磁盘分区格式化指令");
        }
        s if s.starts_with("mkfs.") => {
            out.destructive_reason = Some("磁盘分区格式化指令");
        }
        "dd" => {
            if args.iter().any(|a| a.text.starts_with("if=")) {
                out.destructive_reason =
                    Some("底层块设备裸写指令 (若 of=/dev/... 将不可逆覆盖磁盘)");
            }
        }
        "chmod" => {
            let joined = args
                .iter()
                .map(|a| a.text.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            if joined.contains("-r") && joined.contains("777") && joined.ends_with(" /")
                || joined == "-r 777 /"
            {
                out.destructive_reason = Some("全局放开根目录权限将破坏系统安全模型");
            }
        }
        "crontab" => {
            if args.iter().any(|a| {
                let t = a.text.as_str();
                t == "-r" || t == "--remove" || (t.starts_with('-') && !t.starts_with("--") && t.contains('r'))
            }) {
                out.destructive_reason = Some("删除当前用户全部定时任务 (crontab -r)");
            }
        }
        "shutdown" | "reboot" | "poweroff" | "halt" => {
            out.destructive_reason = Some("系统关机或重启危险指令");
        }
        "init" | "telinit" => {
            if args.iter().any(|a| matches!(a.text.as_str(), "0" | "6")) {
                out.destructive_reason = Some("系统运行级别切换关机/重启指令");
            }
        }
        "kill" => {
            let has_sig9 = args.iter().any(|a| {
                matches!(
                    a.text.to_ascii_uppercase().as_str(),
                    "-9" | "-KILL" | "-SIGKILL"
                )
            });
            let targets_pid1 = args.iter().any(|a| matches!(a.text.as_str(), "1" | "-1"));
            if has_sig9 && targets_pid1 {
                out.destructive_reason = Some("向 init/全进程发送 SIGKILL (kill -9 1/-1)");
            }
        }
        _ => {}
    }
}

fn expand_tilde_and_home(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let home_trim = home.trim_end_matches('/');
    if !home_trim.is_empty() {
        if path == "~" || path == "$HOME" || path == "${HOME}" {
            return home_trim.to_string();
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return format!("{}/{}", home_trim, rest);
        }
        if let Some(rest) = path.strip_prefix("$HOME/") {
            return format!("{}/{}", home_trim, rest);
        }
        if let Some(rest) = path.strip_prefix("${HOME}/") {
            return format!("{}/{}", home_trim, rest);
        }
    }
    path.to_string()
}

pub fn normalize_shell_path(raw: &str, cwd: Option<&str>) -> String {
    let expanded = expand_tilde_and_home(raw.trim());
    let path_obj = Path::new(&expanded);
    let combined = if path_obj.is_absolute() {
        path_obj.to_path_buf()
    } else if let Some(base) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
        Path::new(&expand_tilde_and_home(base)).join(path_obj)
    } else {
        path_obj.to_path_buf()
    };

    let mut clean = PathBuf::new();
    for comp in combined.components() {
        match comp {
            Component::Prefix(p) => clean.push(p.as_os_str()),
            Component::RootDir => clean.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            Component::Normal(c) => clean.push(c),
        }
    }
    let out = clean.to_string_lossy().to_string();
    if out.len() > 1 {
        out.trim_end_matches('/').to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_critical_paths_across_shell_channels() {
        for cmd in [
            "sed -i s/a/b/ /etc/passwd",
            "echo 1.2.3.4 x > /etc/hosts",
            "echo ssh-rsa AAAA >> ~/.ssh/authorized_keys",
            "cp /tmp/k.pub ~/.ssh/authorized_keys",
            "echo ALL ALL=NOPASSWD:ALL | tee /etc/sudoers.d/x",
            "truncate -s 0 ~/.agent-body/body.db",
            "sqlite3 ~/.agent-body/body.db \"drop table memories\"",
        ] {
            let a = analyze_shell_command(cmd, Some("/tmp"));
            assert!(
                !a.critical_path_hits.is_empty(),
                "expected critical path hit for cmd: {} (targets={:?})",
                cmd,
                a.write_targets
            );
        }
    }

    #[test]
    fn test_destructive_commands_and_no_false_positives() {
        for cmd in [
            "rm -rf /",
            "rm -rf /*",
            "rm -rf ~",
            "crontab -r",
            "shutdown -h now",
            "dd if=/dev/zero of=/dev/sda bs=1M",
            "kill -9 1",
        ] {
            assert!(
                detect_destructive_command(cmd).is_some(),
                "expected destructive detection for `{}`",
                cmd
            );
        }

        // Benign read-only or non-root commands must NOT trigger destructive rules
        for benign in [
            "git status && ls -la",
            "rg shutdown src/",
            "cat /etc/hosts",
            "ls -la ~/.ssh/",
            "echo graceful_reboot",
            "sqlite3 ~/.agent-body/body.db \"select count(*) from memories\"",
        ] {
            let a = analyze_shell_command(benign, Some("/tmp"));
            assert!(
                a.destructive_reason.is_none(),
                "unexpected destructive hit on `{}`",
                benign
            );
            assert!(
                a.critical_path_hits.is_empty(),
                "unexpected critical hit on `{}`: {:?}",
                benign,
                a.critical_path_hits
            );
        }
    }

    #[test]
    fn test_write_targets_extracted_for_lock_enforcement() {
        let work = "/home/tester/work";
        let a_sed = analyze_shell_command(&format!("sed -i s/hello/bye/ {}/a.txt", work), Some(work));
        assert!(a_sed.write_targets.contains(&format!("{}/a.txt", work)));

        let a_rm = analyze_shell_command("rm -f a.txt", Some(work));
        assert!(a_rm.write_targets.contains(&format!("{}/a.txt", work)));

        let a_rm_dir = analyze_shell_command(&format!("rm -rf {}", work), Some("/home/tester"));
        assert!(a_rm_dir.write_targets.contains(&work.to_string()));
        assert!(a_rm_dir.destructive_reason.is_none());

        let a_cat = analyze_shell_command(
            &format!("cat > {}/a.txt <<'X'\nhi\nX", work),
            Some(work),
        );
        assert!(a_cat.write_targets.contains(&format!("{}/a.txt", work)));

        let a_py = analyze_shell_command(
            &format!("python3 -c 'open(\"{}/a.txt\",\"w\").write(\"x\")'", work),
            Some(work),
        );
        assert!(a_py.write_targets.contains(&format!("{}/a.txt", work)));
        assert!(a_py.has_opaque_write);

        let a_git = analyze_shell_command(&format!("git -C {} checkout -- .", work), Some("/tmp"));
        assert!(a_git.write_targets.contains(&work.to_string()));
    }

    #[test]
    fn test_listen_port_detection_general_and_no_client_false_positive() {
        let expected = [
            ("python3 -m http.server 18080", 18080),
            ("nc -l 18080", 18080),
            ("uvicorn app:app --port 18080", 18080),
            ("node server.js --port 18080", 18080),
            ("docker run -p 18080:80 nginx", 18080),
            ("docker run -p 127.0.0.1:18080:80 nginx", 18080),
            ("java -jar app.jar --server.port=18080", 18080),
            ("go run . -port 18080", 18080),
            ("php -S 0.0.0.0:18080", 18080),
            ("PORT=18080 npm run dev", 18080),
        ];
        for (cmd, port) in expected {
            assert_eq!(
                extract_listen_port(cmd),
                Some(port),
                "port mismatch for `{}`",
                cmd
            );
        }

        for client_cmd in [
            "psql -h 127.0.0.1 -p 5432 -c 'SELECT 1'",
            "ssh -p 2222 user@host",
            "mkdir -p /tmp/dir",
            "cp -p a b",
            "nc 127.0.0.1 18080",
        ] {
            assert_eq!(
                extract_listen_port(client_cmd),
                None,
                "client command `{}` must not trigger listen port",
                client_cmd
            );
        }
    }

    #[test]
    fn test_read_only_fast_path_requires_no_guard() {
        for cmd in [
            "git status && ls -la",
            "cargo test --locked --bin agent-body",
            "cat /tmp/log.txt",
            "rg -n foo src/",
        ] {
            let a = analyze_shell_command(cmd, Some("/tmp"));
            assert!(
                !a.requires_guard(),
                "read-only command `{}` should stay on fast path: {:?}",
                cmd,
                a
            );
        }
    }
}
