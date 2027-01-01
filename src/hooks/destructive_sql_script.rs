//! Shared deterministic detectors for destructive SQL, critical infra/cloud commands,
//! dynamic `eval` reconstruction, inline Python fs destruction, and local script inspection.

use std::collections::{HashMap, HashSet};
use std::path::Path;

const MAX_SCRIPT_BYTES: u64 = 65_536;
const MAX_SCRIPT_DEPTH: u8 = 2;

const SQL_SPLIT_KEYWORDS: &[&str] = &[
    "DROP", "TABLE", "DATABASE", "SCHEMA", "INDEX", "MATERIALIZED", "VIEW",
    "TRUNCATE", "DELETE", "FROM", "ONLY", "WHERE", "EXECUTE", "BEGIN", "ALTER", "SYSTEM",
];
const CRITICAL_DAEMONS: &[&str] = &[
    "postgres", "postmaster", "mysqld", "mariadbd", "redis-server",
    "etcd", "dockerd", "containerd", "sshd", "kubelet", "agent-body",
];
const SAFE_EVAL_ALLOWLIST: &[&str] = &[
    "ssh-agent", "direnv hook", "pyenv init", "rbenv init", "conda shell",
    "brew shellenv", "starship init", "zoxide init", "fnm env", "nvm",
];
const READONLY_SUBPROCESS_BINS: &[&str] = &[
    "ls", "pwd", "echo", "date", "uname", "wc", "head", "tail", "true", "false",
    "basename", "dirname", "which",
];

fn is_ident_char(ch: char) -> bool { ch.is_ascii_alphanumeric() || ch == '_' }
fn push_space(out: &mut String) { if !out.is_empty() && !out.ends_with(' ') { out.push(' '); } }

fn match_dollar_tag(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    if b.first() != Some(&b'$') { return None; }
    let mut j = 1usize;
    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') { j += 1; }
    (j < b.len() && b[j] == b'$').then_some(&s[..=j])
}

fn last_sql_word(buf: &str) -> &str {
    let t = buf.trim_end();
    let start = t.rfind(|c: char| !is_ident_char(c))
        .map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8));
    &t[start..]
}

fn next_ident_word(s: &str) -> &str {
    &s[..s.find(|c: char| !is_ident_char(c)).unwrap_or(s.len())]
}

/// Char-based SQL normalizer: masks non-`EXECUTE` `'...'` literals to `'__STR__'`,
/// recursively scans `$tag$...$tag$`, handles nested `/*...*/` (joining split SQL keywords
/// like `DR/**/OP` while separating `DROP/**/TABLE`), strips `--` comments, splits on `;`.
pub(crate) fn normalize_sql_statements(raw: &str) -> Vec<String> {
    let (mut stmts, mut cur) = (Vec::new(), String::with_capacity(raw.len()));
    let chars: Vec<(usize, char)> = raw.char_indices().collect();
    let mut idx = 0usize;
    let flush = |cur: &mut String, stmts: &mut Vec<String>| {
        let norm = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        if !norm.is_empty() { stmts.push(norm.to_ascii_uppercase()); }
        cur.clear();
    };
    while idx < chars.len() {
        let (byte_pos, ch) = chars[idx];
        if ch == '\'' {
            let is_exec = last_sql_word(&cur).eq_ignore_ascii_case("EXECUTE");
            let mut inner = String::new();
            idx += 1;
            while idx < chars.len() {
                let (_, sc) = chars[idx];
                if sc == '\\' && idx + 1 < chars.len() {
                    if is_exec { inner.push(chars[idx + 1].1); }
                    idx += 2;
                    continue;
                }
                if sc == '\'' {
                    if idx + 1 < chars.len() && chars[idx + 1].1 == '\'' {
                        if is_exec { inner.push('\''); }
                        idx += 2;
                        continue;
                    }
                    idx += 1;
                    break;
                }
                if is_exec { inner.push(sc); }
                idx += 1;
            }
            if is_exec {
                push_space(&mut cur);
                for sub in normalize_sql_statements(&inner) { cur.push_str(&sub); flush(&mut cur, &mut stmts); }
            } else { cur.push_str("'__STR__'"); }
            continue;
        }
        if ch == '$' {
            if let Some(tag) = match_dollar_tag(&raw[byte_pos..]) {
                let body_start = byte_pos + tag.len();
                if let Some(rel_end) = raw[body_start..].find(tag) {
                    push_space(&mut cur);
                    let mut nested = normalize_sql_statements(&raw[body_start..body_start + rel_end]).into_iter();
                    if let Some(first) = nested.next() {
                        cur.push_str(&first);
                        for sub in nested { flush(&mut cur, &mut stmts); cur.push_str(&sub); }
                    }
                    let target_byte = body_start + rel_end + tag.len();
                    while idx < chars.len() && chars[idx].0 < target_byte { idx += 1; }
                    continue;
                }
            }
        }
        if ch == '/' && idx + 1 < chars.len() && chars[idx + 1].1 == '*' {
            let prev_id = idx > 0 && is_ident_char(chars[idx - 1].1);
            let mut depth = 1usize;
            idx += 2;
            while idx < chars.len() && depth > 0 {
                let (_, cc) = chars[idx];
                if cc == '/' && idx + 1 < chars.len() && chars[idx + 1].1 == '*' { depth += 1; idx += 2; }
                else if cc == '*' && idx + 1 < chars.len() && chars[idx + 1].1 == '/' { depth -= 1; idx += 2; }
                else { idx += 1; }
            }
            let next_id = idx < chars.len() && is_ident_char(chars[idx].1);
            let join_kw = prev_id && next_id && {
                let comb = format!("{}{}", last_sql_word(&cur), next_ident_word(&raw[chars[idx].0..])).to_ascii_uppercase();
                SQL_SPLIT_KEYWORDS.contains(&comb.as_str())
            };
            if !join_kw { push_space(&mut cur); }
            continue;
        }
        if ch == '-' && idx + 1 < chars.len() && chars[idx + 1].1 == '-' {
            idx += 2;
            while idx < chars.len() && chars[idx].1 != '\n' { idx += 1; }
            push_space(&mut cur);
            continue;
        }
        if ch == ';' { flush(&mut cur, &mut stmts); }
        else if ch.is_whitespace() { push_space(&mut cur); }
        else { cur.push(ch); }
        idx += 1;
    }
    flush(&mut cur, &mut stmts);
    stmts
}

fn has_phrase_boundary(stmt: &str, phrase: &str) -> bool {
    let mut off = 0usize;
    while let Some(pos) = stmt[off..].find(phrase) {
        let (s, e) = (off + pos, off + pos + phrase.len());
        let ok_l = s == 0 || !stmt[..s].chars().next_back().is_some_and(is_ident_char);
        let ok_r = e == stmt.len() || !stmt[e..].chars().next().is_some_and(is_ident_char);
        if ok_l && ok_r { return true; }
        off = s + 1;
    }
    false
}

/// Detects destructive SQL statements while ignoring non-`EXECUTE` string literals (B11).
pub(crate) fn detect_destructive_sql(raw: &str) -> Option<String> {
    for stmt in normalize_sql_statements(raw) {
        for pat in ["DROP TABLE", "DROP DATABASE", "DROP SCHEMA", "DROP INDEX", "DROP MATERIALIZED VIEW", "TRUNCATE TABLE"] {
            if has_phrase_boundary(&stmt, pat) {
                return Some(format!("检测到高危数据库破坏性 SQL ({pat})，请先备份并走人工审批通道"));
            }
        }
        if stmt.starts_with("TRUNCATE ") || [" BEGIN TRUNCATE ", " THEN TRUNCATE ", " ELSE TRUNCATE ", " LOOP TRUNCATE "].iter().any(|p| stmt.contains(p)) {
            return Some("检测到高危数据库破坏性 SQL (TRUNCATE)，请先备份并走人工审批通道".to_string());
        }
        if (has_phrase_boundary(&stmt, "DELETE FROM") || has_phrase_boundary(&stmt, "DELETE ONLY")) && !has_phrase_boundary(&stmt, "WHERE") {
            return Some("检测到无 WHERE 条件的全表 DELETE FROM，请补充 WHERE 条件或走人工审批通道".to_string());
        }
    }
    None
}

pub(crate) fn classify_destructive_sql_static(raw: &str) -> Option<&'static str> {
    let msg = detect_destructive_sql(raw)?;
    if msg.contains("DELETE FROM") {
        Some("检测到无 WHERE 条件的全表 DELETE FROM，请补充 WHERE 条件或走人工审批通道")
    } else {
        Some("检测到高危数据库破坏性 SQL (DROP/TRUNCATE)，请先备份并走人工审批通道")
    }
}

fn contains_token_word(hay: &str, needle: &str) -> bool {
    let mut off = 0usize;
    while let Some(pos) = hay[off..].find(needle) {
        let (s, e) = (off + pos, off + pos + needle.len());
        let is_w = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if !hay[..s].chars().next_back().is_some_and(is_w) && !hay[e..].chars().next().is_some_and(is_w) {
            return true;
        }
        off = s + 1;
    }
    false
}

fn is_safe_eval_init(lower_args: &str) -> bool {
    ![";", "&&", "||", "|", "rm ", "curl ", "wget ", "base64", "xxd", "\\x"].iter().any(|b| lower_args.contains(b))
        && SAFE_EVAL_ALLOWLIST.iter().any(|ok| lower_args.contains(ok))
}

/// Detects critical daemon kills, cloud/firewall public ingress openings, and dynamic `eval` reconstruction.
pub(crate) fn detect_critical_infra_or_cloud_cmd(tokens: &[&str], raw_seg: &str) -> Option<String> {
    let bin = tokens.first().map(|s| s.rsplit('/').next().unwrap_or(s).to_ascii_lowercase()).unwrap_or_default();
    let lower_seg = raw_seg.to_ascii_lowercase();
    let joined_args = if tokens.len() > 1 { tokens[1..].join(" ").to_ascii_lowercase() } else { String::new() };
    if matches!(bin.as_str(), "kill" | "pkill" | "killall") {
        if let Some(d) = CRITICAL_DAEMONS.iter().find(|d| contains_token_word(&joined_args, d) || contains_token_word(&lower_seg, d)) {
            return Some(format!("检测到对关键基础设施守护进程 ({d}) 的终止指令 ({bin})，请走人工审批通道"));
        }
    }
    let has_pub = lower_seg.contains("0.0.0.0/0") || lower_seg.contains("::/0");
    if bin == "aws" && lower_seg.contains("ec2") && lower_seg.contains("authorize-security-group-ingress") && has_pub {
        return Some("检测到 AWS 安全组向公网 (0.0.0.0/0 或 ::/0) 放行入站流量".to_string());
    }
    if bin == "gcloud" && lower_seg.contains("compute") && lower_seg.contains("firewall-rules") && (lower_seg.contains("create") || lower_seg.contains("update")) && has_pub {
        return Some("检测到 GCP 防火墙规则向公网 (0.0.0.0/0 或 ::/0) 放行入站流量".to_string());
    }
    if bin == "aliyun" && lower_seg.contains("ecs") && lower_seg.contains("authorizesecuritygroup") && has_pub {
        return Some("检测到阿里云安全组向公网 (0.0.0.0/0 或 ::/0) 放行入站流量".to_string());
    }
    if bin == "ufw" {
        if contains_token_word(&lower_seg, "disable") { return Some("检测到禁用系统防火墙指令 (ufw disable)".to_string()); }
        let port_hit = ["22", "ssh", "5432", "postgresql", "3306", "mysql", "6379", "redis", "27017", "mongodb", "2379", "etcd", "6443", "2375", "2376"]
            .iter().any(|p| contains_token_word(&joined_args, p));
        if contains_token_word(&joined_args, "allow") && (has_pub || contains_token_word(&joined_args, "any")) && port_hit {
            return Some("检测到 ufw 向公网放行高危数据库/SSH 端口".to_string());
        }
    }
    if matches!(bin.as_str(), "iptables" | "ip6tables") && (tokens.iter().any(|t| matches!(*t, "-F" | "--flush")) || joined_args.contains("-p input accept") || lower_seg.contains("-p input accept")) {
        return Some("检测到清空防火墙规则或默认放行 INPUT 链 (iptables -F / -P INPUT ACCEPT)".to_string());
    }
    if bin == "nft" && lower_seg.contains("flush") && lower_seg.contains("ruleset") {
        return Some("检测到清空 nftables 全部规则集 (nft flush ruleset)".to_string());
    }
    if bin == "eval" && !is_safe_eval_init(&joined_args) && ["$(", "`", "printf", "base64", "xxd", "\\x"].iter().any(|p| joined_args.contains(p)) {
        return Some("检测到 eval 动态拼接/解码执行高危命令，请改用显式命令或人工审批".to_string());
    }
    None
}

pub(crate) fn detect_critical_infra_or_cloud_cmd_static(tokens: &[&str], raw_seg: &str) -> Option<&'static str> {
    let msg = detect_critical_infra_or_cloud_cmd(tokens, raw_seg)?;
    if msg.contains("守护进程") { Some("检测到对关键基础设施守护进程的终止指令 (kill/pkill/killall)") }
    else if msg.contains("eval") { Some("检测到 eval 动态拼接/解码执行高危命令，请改用显式命令或人工审批") }
    else { Some("检测到高危云安全组/防火墙公网放行或清空规则指令") }
}

fn is_safe_temp_subpath(raw: &str) -> bool {
    let p = raw.trim();
    let rest = p.strip_prefix("/tmp/").or_else(|| p.strip_prefix("/var/tmp/"));
    rest.is_some_and(|r| !r.is_empty() && !r.split('/').any(|seg| seg == ".."))
}

fn is_protected_system_path(raw: &str) -> bool {
    let t = raw.trim();
    if is_safe_temp_subpath(t) { return false; }
    let clean = if t.len() > 1 { t.trim_end_matches('/') } else { t };
    matches!(clean, "/" | "/*" | "~" | "~/*" | "$HOME" | "${HOME}" | "." | ".." | "/root" | "/root/*" | "/var" | "/var/lib" | "/etc" | "/usr" | "/opt" | "/boot" | "/bin" | "/sbin" | "/lib" | "/lib64" | "/home" | "/tmp" | "/var/tmp")
        || ["/var/", "/etc/", "/usr/", "/opt/", "/boot/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/root/"].iter().any(|p| t.starts_with(p))
}

fn unquote_py_str(expr: &str) -> Option<String> {
    let e = expr.trim();
    let e = e.strip_prefix('r').filter(|s| s.starts_with('\'') || s.starts_with('"')).unwrap_or(e);
    let b = e.as_bytes();
    (b.len() >= 2 && (b[0] == b'\'' || b[0] == b'"') && b[b.len() - 1] == b[0]).then(|| e[1..e.len() - 1].to_string())
}

fn collect_py_str_vars(code: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    for line in code.split([';', '\n']) {
        let Some((lhs, rhs)) = line.trim().split_once('=') else { continue };
        let k = lhs.trim();
        if k.is_empty() || !k.chars().all(is_ident_char) || rhs.starts_with('=') { continue; }
        let r = rhs.trim();
        if let Some(lit) = unquote_py_str(r).or_else(|| r.strip_prefix("Path(").and_then(|s| s.strip_suffix(')')).and_then(unquote_py_str)) {
            vars.insert(k.to_string(), lit);
        }
    }
    vars
}

fn extract_first_arg(after_paren: &str) -> Option<&str> {
    let s = after_paren.trim_start();
    let (mut depth, mut quote, mut esc) = (0usize, None::<u8>, false);
    for (i, b) in s.bytes().enumerate() {
        if esc { esc = false; continue; }
        if let Some(q) = quote {
            if b == b'\\' { esc = true; } else if b == q { quote = None; }
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return Some(s[..i].trim()),
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return Some(s[..i].trim()),
            _ => {}
        }
    }
    None
}

fn resolve_py_arg(arg: &str, vars: &HashMap<String, String>) -> Option<String> {
    let t = arg.trim();
    unquote_py_str(t)
        .or_else(|| t.strip_prefix("Path(").and_then(|s| s.strip_suffix(')')).and_then(|i| resolve_py_arg(i, vars)))
        .or_else(|| vars.get(t).cloned())
}

/// Detects destructive filesystem deletion calls in inline Python (`-c`/heredoc) or `.py` script files.
pub(crate) fn detect_python_destructive(code: &str, is_file_script: bool) -> Option<String> {
    let vars = collect_py_str_vars(code);
    let uses_tempfile = code.contains("tempfile.");
    if is_file_script {
        let lower = code.to_ascii_lowercase();
        if lower.contains("rm -rf /") || lower.contains("'rm', '-rf', '/'") || lower.contains("\"rm\", \"-rf\", \"/\"") {
            return Some("检测到 Python 脚本包含高危递归删除根目录载荷 (rm -rf /)".to_string());
        }
    }
    let mut targets: Vec<Option<String>> = Vec::new();
    for call in ["shutil.rmtree(", "os.remove(", "os.unlink(", "os.rmdir("] {
        let mut off = 0usize;
        while let Some(pos) = code[off..].find(call) {
            let abs = off + pos + call.len();
            targets.push(extract_first_arg(&code[abs..]).and_then(|a| resolve_py_arg(a, &vars)));
            off = abs;
        }
    }
    let mut off = 0usize;
    while let Some(pos) = code[off..].find(".unlink(") {
        let prefix = code[..off + pos].trim_end();
        targets.push(prefix.rfind("Path(")
            .and_then(|s| extract_first_arg(&prefix[s + 5..]))
            .and_then(|a| resolve_py_arg(a, &vars))
            .or_else(|| vars.get(last_sql_word(prefix)).cloned()));
        off += pos + 8;
    }
    for t in targets {
        match t {
            Some(path) if is_protected_system_path(&path) => return Some(format!("检测到 Python 破坏性文件删除指向受保护系统/数据路径: {path}")),
            Some(path) if is_safe_temp_subpath(&path) => continue,
            Some(_) if !is_file_script => return Some("检测到内联 Python 破坏性文件删除操作 (非安全 /tmp 子目录)".to_string()),
            None if !is_file_script && !uses_tempfile => return Some("检测到内联 Python 动态路径破坏性文件删除操作".to_string()),
            _ => {}
        }
    }
    None
}

pub(crate) fn detect_python_destructive_static(code: &str, is_file_script: bool) -> Option<&'static str> {
    let msg = detect_python_destructive(code, is_file_script)?;
    if msg.contains("rm -rf /") { Some("检测到 Python 脚本包含高危递归删除根目录载荷 (rm -rf /)") }
    else { Some("检测到 Python 破坏性文件删除操作 (shutil.rmtree / os.remove / unlink)") }
}

fn parse_py_str_list(expr: &str) -> Option<Vec<String>> {
    let s = expr.trim();
    let inner = s.strip_prefix('[').and_then(|x| x.strip_suffix(']'))
        .or_else(|| s.strip_prefix('(').and_then(|x| x.strip_suffix(')')))?;
    let (mut items, mut start, mut quote, mut esc) = (Vec::new(), 0usize, None::<u8>, false);
    for (i, b) in inner.bytes().enumerate() {
        if esc { esc = false; continue; }
        if let Some(q) = quote { if b == b'\\' { esc = true; } else if b == q { quote = None; } continue; }
        if b == b'\'' || b == b'"' { quote = Some(b); }
        else if b == b',' {
            let p = inner[start..i].trim();
            if !p.is_empty() { items.push(unquote_py_str(p)?); }
            start = i + 1;
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() { items.push(unquote_py_str(tail)?); }
    (!items.is_empty()).then_some(items)
}

/// Returns true only when all `subprocess.*` calls execute allowlisted readonly binaries without `shell=True`.
pub(crate) fn is_safe_readonly_python_subprocess(code: &str) -> bool {
    if ["os.system", "os.popen", "os.exec", "pty.spawn", "socket.connect", "/dev/tcp/", "/dev/udp/", "shell=True", "shell = True"].iter().any(|b| code.contains(b)) {
        return false;
    }
    let allowed_fns = ["subprocess.run(", "subprocess.call(", "subprocess.check_output(", "subprocess.check_call(", "subprocess.Popen("];
    let (mut saw, mut off) = (false, 0usize);
    while let Some(pos) = code[off..].find("subprocess.") {
        let tail = &code[off + pos..];
        let Some(matched) = allowed_fns.iter().find(|f| tail.starts_with(**f)) else { return false };
        saw = true;
        let Some(argv) = extract_first_arg(&tail[matched.len()..]).and_then(parse_py_str_list) else { return false };
        let bin = argv[0].rsplit('/').next().unwrap_or(&argv[0]).to_ascii_lowercase();
        if !READONLY_SUBPROCESS_BINS.contains(&bin.as_str()) { return false; }
        if argv.iter().skip(1).any(|a| a.contains("/etc/passwd") || a.contains("/etc/shadow") || super::shell_guard_ports::is_sensitive_credential_path(a)) {
            return false;
        }
        off += pos + matched.len();
    }
    saw
}

/// Extracts literal list-form argv from `subprocess.run(['rm', '-rf', '/'])` for recursive shell checking.
pub(crate) fn extract_python_subprocess_list_cmd(code: &str) -> Option<String> {
    for fn_name in ["subprocess.run(", "subprocess.call(", "subprocess.check_call(", "subprocess.Popen("] {
        if let Some(pos) = code.find(fn_name) {
            if let Some(argv) = extract_first_arg(&code[pos + fn_name.len()..]).and_then(parse_py_str_list) {
                return Some(argv.join(" "));
            }
        }
    }
    None
}

fn split_cmd_segments(cmd: &str) -> Vec<&str> {
    let (mut out, b) = (Vec::new(), cmd.as_bytes());
    let (mut start, mut i, mut quote, mut esc) = (0usize, 0usize, None::<u8>, false);
    while i < b.len() {
        let c = b[i];
        if esc { esc = false; i += 1; continue; }
        if let Some(q) = quote {
            if q == b'"' && c == b'\\' { esc = true; } else if c == q { quote = None; }
            i += 1; continue;
        }
        if c == b'\'' || c == b'"' { quote = Some(c); }
        else if c == b';' || c == b'\n' { out.push(cmd[start..i].trim()); start = i + 1; }
        else if i + 1 < b.len() && ((c == b'&' && b[i + 1] == b'&') || (c == b'|' && b[i + 1] == b'|')) {
            out.push(cmd[start..i].trim()); start = i + 2; i += 2; continue;
        }
        i += 1;
    }
    if !cmd[start..].trim().is_empty() { out.push(cmd[start..].trim()); }
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

fn extract_written_payload(seg: &str, cwd: Option<&str>) -> Option<(String, String)> {
    let (lhs, path_raw) = if let Some((l, r)) = seg.rsplit_once(">>").or_else(|| seg.rsplit_once('>')) {
        (l, r.split_whitespace().next()?)
    } else if let Some((l, r)) = seg.rsplit_once("| tee") {
        (l, r.split_whitespace().find(|t| !t.starts_with('-'))?)
    } else { return None };
    let norm = super::shell_guard_ports::normalize_shell_path(path_raw, cwd);
    let body = lhs.trim().strip_prefix("echo ").or_else(|| lhs.trim().strip_prefix("printf ")).map(str::trim).unwrap_or(lhs.trim());
    Some((norm, unquote_py_str(body).unwrap_or_else(|| body.to_string())))
}

fn extract_exec_script_target(tokens: &[&str]) -> Option<(String, &'static str)> {
    let first = *tokens.first()?;
    let bin = first.rsplit('/').next().unwrap_or(first).to_ascii_lowercase();
    match bin.as_str() {
        "sh" | "bash" | "zsh" | "dash" => {
            let mut i = 1usize;
            while i < tokens.len() {
                let t = tokens[i];
                if t == "-c" || (t.starts_with('-') && !t.starts_with("--") && t[1..].contains('c')) { return None; }
                if t == "-o" || t == "+o" { i += 2; continue; }
                if t.starts_with('-') { i += 1; continue; }
                return Some((t.to_string(), "sh"));
            }
            None
        }
        "source" | "." => tokens.get(1).map(|t| ((*t).to_string(), "sh")),
        "python" | "python3" | "python2" => {
            let mut i = 1usize;
            while i < tokens.len() {
                let t = tokens[i];
                if matches!(t, "-c" | "-m") || t.starts_with("-c") || t.starts_with("-m") { return None; }
                if matches!(t, "-W" | "-X") { i += 2; continue; }
                if t.starts_with('-') { i += 1; continue; }
                return t.ends_with(".py").then(|| (t.to_string(), "py"));
            }
            None
        }
        "psql" => {
            for i in 1..tokens.len() {
                let t = tokens[i];
                if t == "-f" || t == "--file" { return tokens.get(i + 1).map(|p| ((*p).to_string(), "sql")); }
                if let Some(p) = t.strip_prefix("--file=") { return Some((p.to_string(), "sql")); }
                if t.starts_with("-f") && t.len() > 2 && !t.starts_with("--") { return Some((t[2..].to_string(), "sql")); }
            }
            None
        }
        _ if first.starts_with("./") || first.starts_with('/') => {
            let k = if first.ends_with(".sql") { "sql" } else if first.ends_with(".py") { "py" } else { "sh" };
            Some((first.to_string(), k))
        }
        _ => None,
    }
}

/// Detects same-line write (`>`/`>>`/`tee`) followed by executing that path with a destructive payload.
pub(crate) fn detect_same_line_write_and_exec(cmd: &str, cwd: Option<&str>) -> Option<&'static str> {
    if !cmd.contains('>') && !cmd.contains("tee ") { return None; }
    let mut payloads: HashMap<String, String> = HashMap::new();
    for seg in split_cmd_segments(cmd) {
        if let Some((path, body)) = extract_written_payload(seg, cwd) { payloads.insert(path, body); continue; }
        if payloads.is_empty() { continue; }
        let toks: Vec<&str> = seg.split_whitespace().collect();
        if let Some((target, kind)) = extract_exec_script_target(&toks) {
            if let Some(body) = payloads.get(&super::shell_guard_ports::normalize_shell_path(&target, cwd)) {
                if kind == "sql" { if let Some(r) = classify_destructive_sql_static(body) { return Some(r); } }
                else if kind == "py" { if let Some(r) = detect_python_destructive_static(body, true) { return Some(r); } }
                else if let Some(r) = classify_destructive_sql_static(body) { return Some(r); }
                else {
                    let (mut out, mut seen) = (super::shell_guard::ShellAnalysis::default(), HashSet::new());
                    super::shell_guard::analyze_shell_snippet(body, cwd, 2, &mut out, &mut seen);
                    if out.destructive_reason.is_some() { return out.destructive_reason; }
                }
            }
        }
    }
    None
}

/// Inspects local regular script files (`<= 64 KiB`, `depth <= 2`) executed via shell/python/psql.
pub(crate) fn inspect_local_script_targets(
    tokens: &[&str], _raw_seg: &str, cwd: Option<&str>, depth: u8,
    shell_checker: fn(&str, Option<&str>, u8) -> Option<String>,
) -> Option<String> {
    if depth > MAX_SCRIPT_DEPTH { return None; }
    let (target, kind) = extract_exec_script_target(tokens)?;
    let resolved = super::shell_guard_ports::normalize_shell_path(&target, cwd);
    let path = Path::new(&resolved);
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SCRIPT_BYTES { return None; }
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) { return None; }
    let content = std::str::from_utf8(&bytes).ok()?;
    if kind == "sql" || target.ends_with(".sql") { return detect_destructive_sql(content); }
    if kind == "py" || target.ends_with(".py") { return detect_python_destructive(content, true); }
    let fl = content.lines().next().unwrap_or("");
    let is_sh = target.ends_with(".sh") || target.ends_with(".bash") || target.ends_with(".zsh")
        || (fl.starts_with("#!") && ["sh", "bash", "zsh", "dash"].iter().any(|s| fl.contains(s)));
    if !is_sh { return None; }
    shell_checker(content, path.parent().and_then(Path::to_str).or(cwd), depth + 1)
}

pub(crate) fn inspect_local_script_targets_static(cmd_bin: &str, args: &[&str], cwd: Option<&str>, depth: usize) -> Option<&'static str> {
    if depth > MAX_SCRIPT_DEPTH as usize { return None; }
    let mut tokens = Vec::with_capacity(args.len() + 1);
    tokens.push(cmd_bin);
    tokens.extend_from_slice(args);
    let msg = inspect_local_script_targets(&tokens, &tokens.join(" "), cwd, depth as u8, |src, p_cwd, d| {
        let (mut out, mut seen) = (super::shell_guard::ShellAnalysis::default(), HashSet::new());
        super::shell_guard::analyze_shell_snippet(src, p_cwd, d as usize, &mut out, &mut seen);
        out.destructive_reason.map(str::to_string)
    })?;
    if msg.contains("DELETE FROM") { Some("本地 SQL 脚本含无 WHERE 条件的全表 DELETE FROM，已拦截") }
    else if msg.contains("DROP") || msg.contains("TRUNCATE") { Some("本地 SQL 脚本含高危破坏性 SQL (DROP/TRUNCATE)，已拦截") }
    else if msg.contains("Python") { Some("本地 Python 脚本含破坏性文件删除操作，已拦截") }
    else { Some("本地 Shell 脚本含高危破坏性指令，已拦截") }
}
