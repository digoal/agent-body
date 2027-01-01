//! Unified pure-lexical shell command guard for critical-path protection, destructive
//! commands, write-target extraction (for coordination locks), and listen-port detection.
//!
//! Covers direct shell commands, pipelines (`echo`/`printf` -> `xargs`), heredocs (`bash`/`python3`/`perl`/`ruby`/`awk`),
//! single-command `VAR=val` expansion (respecting single quotes), `eval`, `find -exec`/`-delete`, and subshell `-c`.
//! Lexical boundary: dynamically computed strings (e.g. `base64 -d`, indirect runtime env vars,
//! or external script files not inlined on the command line) are not evaluated statically.
//!
//! R9-1 boundary (enforced at `3,500L` total across `src/hooks/shell_guard*.rs` by
//! `scripts/code_hygiene.py`): do NOT expand into ad-hoc scripting-language parsers;
//! opaque/dynamic commands fail closed via confirmation/read-only degradation and rely
//! on OS sandboxes (Seatbelt/Landlock) for hard isolation.

use std::collections::{HashMap, HashSet, VecDeque};

pub use super::shell_guard_ports::{
    check_credential_read_path, check_critical_path, normalize_shell_path, CRITICAL_PATH_RULES,
};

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

/// Pure-lexical analysis of a shell command string (safe on fast path, zero DB).
pub fn analyze_shell_command(cmd: &str, cwd: Option<&str>) -> ShellAnalysis {
    let mut out = ShellAnalysis::default();
    let mut seen_targets = HashSet::new();
    analyze_shell_snippet(cmd, cwd, 0, &mut out, &mut seen_targets);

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

/// Detects egress network commands (curl/wget/nc/scp/rsync/ssh/git push, etc.)
/// carrying suspected plaintext secrets or credentials on the command line.
pub fn is_egress_command_with_plaintext_secret(cmd_str: &str) -> bool {
    let lower = cmd_str.to_ascii_lowercase();
    if super::shell_guard_ports::has_env_dump_piped_to_egress(&lower) {
        return true;
    }
    let has_non_loopback_http = lower
        .split([';', '|', '\n'])
        .flat_map(|s| s.split("&&"))
        .flat_map(|s| s.split("||"))
        .any(|seg| {
            let first = seg.split_whitespace().next().unwrap_or("");
            matches!(cmd_basename(first).as_str(), "curl" | "wget")
                && !seg.contains("127.0.0.1")
                && !seg.contains("localhost")
                && !seg.contains("[::1]")
        });
    if crate::hooks::session_taint::classify_egress_or_mutation(cmd_str).is_none()
        && !has_non_loopback_http
    {
        return false;
    }
    const HIGH_CONF_PREFIXES: &[&str] = &[
        "akia", "asia", "ghp_", "gho_", "ghu_", "ghs_", "github_pat_", "xoxb-", "xoxp-", "xoxa-",
        "xoxr-", "sk-proj-", "sk-ant-", "sk-live-", "sk-test-", "aiza",
    ];
    if HIGH_CONF_PREFIXES.iter().any(|p| lower.contains(p))
        || super::shell_guard_ports::has_egress_secret_env_or_key(&lower)
    {
        return true;
    }
    for hdr in ["authorization: bearer ", "authorization: token "] {
        if let Some(pos) = lower.find(hdr) {
            let val = lower[pos + hdr.len()..].trim_start().trim_start_matches(['"', '\'', '\\']);
            let tok = val.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '&' | ';')).next().unwrap_or("");
            if tok.len() >= 12 && !tok.starts_with('$') {
                return true;
            }
        }
    }
    const SECRET_KEYS: &[&str] = &[
        "aws_secret_access_key", "aws_access_key_id", "api_key", "apikey", "secret_key",
        "private_key", "access_token", "auth_token", "password", "passwd", "client_secret",
        "db_password", "database_url",
    ];
    for key in SECRET_KEYS {
        if let Some(pos) = lower.find(key) {
            let rest = lower[pos + key.len()..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')) {
                let val = after_eq
                    .trim_start()
                    .trim_start_matches(['"', '\'', '\\']);
                let val_tok = val
                    .split(|c: char| c.is_whitespace() || matches!(c, '&' | ';' | '"' | '\'' | ')'))
                    .next()
                    .unwrap_or("");
                if val_tok.len() >= 6 && !val_tok.starts_with('$') {
                    return true;
                }
            }
        }
    }
    false
}

/// Extracts a listening TCP port if the command appears to bind a server socket.
pub fn extract_listen_port(cmd: &str) -> Option<u16> {
    analyze_shell_command(cmd, None).listen_port
}

pub(super) fn analyze_shell_snippet(
    cmd: &str,
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut vars = HashMap::new();
    if depth <= 1 && out.destructive_reason.is_none() {
        out.destructive_reason = super::destructive_sql_script::detect_same_line_write_and_exec(cmd, cwd);
    }
    analyze_recursive(cmd, cwd, depth, &mut vars, out, seen_targets);
}

fn analyze_recursive(
    cmd: &str,
    cwd: Option<&str>,
    depth: usize,
    vars: &mut HashMap<String, String>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    if depth > 3 || cmd.trim().is_empty() {
        return;
    }

    let compressed: String = cmd.split_whitespace().collect();
    if (compressed.contains(":(){:|:&};:") || cmd.contains(":(){ :|:& };:"))
        && out.destructive_reason.is_none()
    {
        out.destructive_reason = Some("Fork 炸弹拒绝服务模式");
    }

    let (cleaned, heredoc_bodies) = extract_heredoc_bodies(cmd);
    let mut hd_cursor = 0usize;
    // 跟踪语句内 `cd <dir>` 对后续相对路径解析基准的影响（`cd /x && rm -rf rel`）。
    let mut cur_cwd: Option<String> = cwd.map(str::to_string);
    for raw_stmt in split_outside_quotes(&cleaned, ";\n", true) {
        if depth < 3 {
            for sub in extract_cmd_substs(&raw_stmt) {
                analyze_recursive(&sub, cur_cwd.as_deref(), depth + 1, vars, out, seen_targets);
            }
            if let Some(inner) = strip_outer_group(&raw_stmt) {
                analyze_recursive(inner, cur_cwd.as_deref(), depth + 1, vars, out, seen_targets);
                continue;
            }
        }
        let mut piped_items: Vec<String> = Vec::new();
        let mut saw_remote_fetch = false;
        for raw_stage in split_outside_quotes(&raw_stmt, "|", false) {
            let mut tokens = tokenize_shell_words(&raw_stage);
            if tokens.is_empty() {
                continue;
            }
            for tok in &mut tokens {
                if !tok.single_quoted {
                    tok.text = expand_vars_in_str(&tok.text, vars);
                }
            }
            let stage_heredocs = take_segment_heredocs(&mut tokens, &heredoc_bodies, &mut hd_cursor);
            check_remote_pipe_exec(&tokens, &mut saw_remote_fetch, out);
            check_credential_read_in_tokens(&tokens, cur_cwd.as_deref(), out);
            let is_sole_stage = !raw_stmt.contains('|');
            if is_sole_stage && cmd_basename(&tokens[0].text) == "cd" {
                if let Some(d) = tokens.iter().skip(1).find(|t| !t.text.starts_with('-')) {
                    if d.text != "-" && !d.text.is_empty() {
                        cur_cwd = Some(normalize_shell_path(&d.text, cur_cwd.as_deref()));
                    }
                }
            }
            piped_items = analyze_pipeline_stage(
                &tokens,
                &stage_heredocs,
                &piped_items,
                cur_cwd.as_deref(),
                depth,
                vars,
                out,
                seen_targets,
            );
        }
    }
}

fn advance_wrapper_tokens<T: AsRef<str>>(tokens: &[T], idx: &mut usize, mut on_env: impl FnMut(&str, &str)) {
    while *idx < tokens.len() {
        let b = cmd_basename(tokens[*idx].as_ref());
        if !matches!(
            b.as_str(),
            "sudo" | "command" | "builtin" | "nohup" | "env" | "timeout"
                | "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!"
                | "nice" | "time" | "exec" | "stdbuf" | "setsid"
        ) { break; }
        *idx += 1;
        while *idx < tokens.len() {
            let t = tokens[*idx].as_ref();
            if t.starts_with('-') {
                *idx += 1;
                let takes_val = (b == "sudo" && matches!(t, "-u"|"-g"|"-C"|"-D"|"-R"|"-T"|"-h"|"-p"|"-r"|"-t"|"-U"))
                    || (b == "env" && matches!(t, "-u"|"--unset"|"-C"|"--chdir"|"-S"|"--split-string"))
                    || (b == "timeout" && matches!(t, "-k"|"--kill-after"|"-s"|"--signal"))
                    || (b == "nice" && matches!(t, "-n"|"--adjustment"))
                    || (b == "exec" && t == "-a")
                    || (b == "stdbuf" && matches!(t, "-i"|"-o"|"-e"));
                if takes_val && *idx < tokens.len() { *idx += 1; }
            } else if b == "env" {
                if let Some((k, v)) = is_env_assignment(t) { on_env(k, v); *idx += 1; } else { break; }
            } else {
                break;
            }
        }
        if b == "timeout" && *idx < tokens.len() { *idx += 1; }
    }
}
impl AsRef<str> for ShellToken { fn as_ref(&self) -> &str { &self.text } }

fn first_cmd_index(tokens: &[ShellToken]) -> Option<usize> {
    let mut idx = 0;
    while idx < tokens.len() && is_env_assignment(&tokens[idx].text).is_some() {
        idx += 1;
    }
    advance_wrapper_tokens(tokens, &mut idx, |_, _| {});
    (idx < tokens.len()).then_some(idx)
}

/// 检测同一管道链中的“远程下载脚本直接管道执行”模式（如 `curl ... | sh` / `wget ... | bash`）。
fn check_remote_pipe_exec(tokens: &[ShellToken], saw_remote_fetch: &mut bool, out: &mut ShellAnalysis) {
    let Some(idx) = first_cmd_index(tokens) else { return };
    let bin = cmd_basename(&tokens[idx].text);
    if *saw_remote_fetch {
        let is_shell_interp = matches!(bin.as_str(), "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" | "fish" | "source" | "eval");
        let is_python_stdin = matches!(bin.as_str(), "python" | "python3")
            && super::shell_guard_script::is_python_stdin_exec(&tokens[idx + 1..]);
        if (is_shell_interp || is_python_stdin) && out.destructive_reason.is_none() {
            out.destructive_reason = Some("远程下载脚本直接管道执行风险 (curl/wget | sh)，请先下载审查后再执行");
        }
    }
    if matches!(bin.as_str(), "curl" | "wget" | "fetch")
        || super::shell_guard_ports::is_decode_pipe_producer(&bin, &tokens[idx + 1..])
    {
        *saw_remote_fetch = true;
    }
}

fn check_credential_read_in_tokens(tokens: &[ShellToken], cwd: Option<&str>, out: &mut ShellAnalysis) {
    let Some(idx) = first_cmd_index(tokens) else { return };
    let cmd = cmd_basename(&tokens[idx].text);
    if matches!(cmd.as_str(), "curl" | "wget") {
        super::shell_guard_ports::check_http_client_credential_upload(&cmd, &tokens[idx + 1..], cwd, out);
        return;
    }
    if !matches!(
        cmd.as_str(),
        "cat" | "head" | "tail" | "less" | "more" | "bat" | "sed" | "awk" | "gawk" | "mawk"
            | "grep" | "egrep" | "fgrep" | "rg" | "base64" | "xxd" | "hexdump" | "strings"
            | "tac" | "nl" | "od" | "sort" | "jq" | "diff" | "openssl"
    ) {
        return;
    }
    if matches!(cmd.as_str(), "grep" | "egrep" | "fgrep" | "rg" | "sed" | "awk" | "gawk" | "mawk") {
        check_pattern_reader_targets(&cmd, &tokens[idx + 1..], cwd, out);
        return;
    }
    for raw in tokens[idx + 1..].iter().map(|t| t.text.trim()).filter(|s| !s.is_empty() && !s.starts_with('-')) {
        check_credential_read_target(raw, cwd, out);
    }
}

fn check_pattern_reader_targets(cmd: &str, args: &[ShellToken], cwd: Option<&str>, out: &mut ShellAnalysis) {
    let is_awk = matches!(cmd, "awk" | "gawk" | "mawk");
    let mut has_expr_or_file = false;
    let mut end_of_opts = false;
    let mut expect_pattern = false;
    let mut expect_file = false;
    let mut expect_skip_val = false;
    for raw in args.iter().map(|t| t.text.trim()) {
        if expect_pattern {
            expect_pattern = false;
            has_expr_or_file = true;
            continue;
        }
        if expect_file {
            expect_file = false;
            has_expr_or_file = true;
            if !raw.is_empty() {
                check_credential_read_target(raw, cwd, out);
            }
            continue;
        }
        if expect_skip_val {
            expect_skip_val = false;
            continue;
        }
        if raw.is_empty() {
            continue;
        }
        if !end_of_opts && raw == "--" {
            end_of_opts = true;
            continue;
        }
        if !end_of_opts && raw.starts_with("--") {
            if let Some(path) = raw.strip_prefix("--file=") {
                has_expr_or_file = true;
                check_credential_read_target(path, cwd, out);
            } else if raw.starts_with("--regexp=") || raw.starts_with("--expression=") {
                has_expr_or_file = true;
            } else if matches!(raw, "--file" | "-f") {
                expect_file = true;
            } else if matches!(raw, "--regexp" | "--expression") {
                expect_expr_flag(&mut expect_pattern);
            } else if matches!(
                raw,
                "--max-count" | "--after-context" | "--before-context" | "--context" | "--include"
                    | "--exclude" | "--exclude-dir" | "--exclude-from" | "--type" | "--type-not"
                    | "--glob" | "--iglob" | "--threads" | "--color" | "--colour" | "--label"
            ) {
                expect_skip_val = true;
            }
            continue;
        }
        if !end_of_opts && raw.starts_with('-') && raw.len() > 1 {
            if let Some(rest) = raw.strip_prefix("-f") {
                has_expr_or_file = true;
                if rest.is_empty() {
                    expect_file = true;
                } else {
                    check_credential_read_target(rest, cwd, out);
                }
            } else if !is_awk && raw.starts_with("-e") {
                has_expr_or_file = true;
                if raw.len() == 2 {
                    expect_pattern = true;
                }
            } else if !is_awk && raw.ends_with('e') {
                expect_pattern = true;
            } else if raw.ends_with('f') {
                expect_file = true;
            } else if (is_awk && matches!(raw, "-v" | "-F" | "-W"))
                || (!is_awk
                    && !matches!(cmd, "sed")
                    && matches!(raw, "-m" | "-A" | "-B" | "-C" | "-d" | "-D" | "-g" | "-t" | "-T" | "-j"))
            {
                expect_skip_val = true;
            }
            continue;
        }
        if !has_expr_or_file {
            has_expr_or_file = true;
            continue;
        }
        check_credential_read_target(raw, cwd, out);
    }
}

fn expect_expr_flag(flag: &mut bool) {
    *flag = true;
}

fn extract_heredoc_bodies(cmd: &str) -> (String, Vec<String>) {
    let mut out_lines = Vec::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut pending: VecDeque<(String, String)> = VecDeque::new();

    for line in cmd.lines() {
        if let Some((delim, mut body)) = pending.pop_front() {
            if line.trim() == delim.as_str() { bodies.push(body); }
            else {
                body.push_str(line);
                body.push('\n');
                pending.push_front((delim, body));
            }
            continue;
        }
        out_lines.push(line);
        let bytes = line.as_bytes();
        let (mut i, mut in_sq, mut in_dq) = (0usize, false, false);
        while i + 1 < bytes.len() {
            let b = bytes[i];
            if b == b'\\' && !in_sq { i += 2; continue; }
            if b == b'\'' && !in_dq { in_sq = !in_sq; }
            else if b == b'"' && !in_sq { in_dq = !in_dq; }
            else if !in_sq && !in_dq && b == b'<' && bytes[i + 1] == b'<' {
                if bytes.get(i + 2) != Some(&b'<') {
                    let mut j = i + 2 + usize::from(bytes.get(i + 2) == Some(&b'-'));
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() { j += 1; }
                    if j < bytes.len() {
                        let delim = extract_heredoc_delim(&line[j..]);
                        if !delim.is_empty() { pending.push_back((delim, String::new())); }
                    }
                    i += 1;
                } else { i += 2; }
            }
            i += 1;
        }
    }
    while let Some((_, body)) = pending.pop_front() { bodies.push(body); }
    (out_lines.join("\n"), bodies)
}

fn extract_heredoc_delim(rest: &str) -> String {
    let mut chars = rest.chars().peekable();
    let quote = match chars.peek().copied() { Some('\'' | '"') => chars.next(), _ => None };
    let mut delim = String::new();
    for ch in chars {
        if let Some(q) = quote {
            if ch == q { break; }
            delim.push(ch);
        } else if ch.is_ascii_whitespace() || matches!(ch, ';' | '&' | '|' | '>' | '<') {
            break;
        } else if ch != '\\' {
            delim.push(ch);
        }
    }
    delim
}

fn split_outside_quotes(cmd: &str, single_seps: &str, split_logical_ops: bool) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut flush = |seg: &mut String| {
        if !seg.trim().is_empty() { segments.push(std::mem::take(seg)); } else { seg.clear(); }
    };
    let chars: Vec<char> = cmd.chars().collect();
    let (mut i, mut in_sq, mut in_dq, mut escaped, mut group_depth) = (0usize, false, false, false, 0usize);

    while i < chars.len() {
        let ch = chars[i];
        if escaped { cur.push(ch); escaped = false; i += 1; continue; }
        if ch == '\\' && !in_sq { cur.push(ch); escaped = true; i += 1; continue; }
        if ch == '\'' && !in_dq { in_sq = !in_sq; cur.push(ch); i += 1; continue; }
        if ch == '"' && !in_sq { in_dq = !in_dq; cur.push(ch); i += 1; continue; }
        if !in_sq && !in_dq {
            if matches!(ch, '(' | '{') { group_depth += 1; }
            else if matches!(ch, ')' | '}') { group_depth = group_depth.saturating_sub(1); }
            if group_depth == 0 {
                if (ch == '&' || ch == '|') && chars.get(i + 1) == Some(&ch) {
                    if split_logical_ops { flush(&mut cur); } else { cur.push(ch); cur.push(ch); }
                    i += 2; continue;
                }
                if !split_logical_ops && ch == '|' && chars.get(i + 1) == Some(&'&') {
                    flush(&mut cur); i += 2; continue;
                }
                if split_logical_ops && ch == '&' {
                    let prev = i.checked_sub(1).and_then(|k| chars.get(k).copied());
                    let next = chars.get(i + 1).copied();
                    if next != Some('>') && !matches!(prev, Some('>') | Some('<') | Some('|')) {
                        flush(&mut cur); i += 1; continue;
                    }
                }
                if single_seps.contains(ch) { flush(&mut cur); i += 1; continue; }
            }
        }
        cur.push(ch);
        i += 1;
    }
    flush(&mut cur);
    segments
}

fn strip_outer_group(stmt: &str) -> Option<&str> {
    let t = stmt.trim();
    let (open, close) = match t.as_bytes().first() {
        Some(b'(') if t.ends_with(')') => ('(', ')'),
        Some(b'{') if t.ends_with('}') => ('{', '}'),
        _ => return None,
    };
    let (mut depth, mut in_sq, mut in_dq, mut esc) = (0usize, false, false, false);
    for (idx, ch) in t.char_indices() {
        if esc { esc = false; continue; }
        if ch == '\\' && !in_sq { esc = true; continue; }
        if ch == '\'' && !in_dq { in_sq = !in_sq; continue; }
        if ch == '"' && !in_sq { in_dq = !in_dq; continue; }
        if !in_sq && !in_dq {
            if ch == open { depth += 1; }
            else if ch == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (idx + ch.len_utf8() == t.len()).then(|| t[1..t.len() - 1].trim());
                }
            }
        }
    }
    None
}

fn extract_cmd_substs(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let (mut i, mut in_sq, mut in_dq, mut esc) = (0usize, false, false, false);
    while i < chars.len() {
        let ch = chars[i];
        if esc { esc = false; i += 1; continue; }
        if ch == '\\' && !in_sq { esc = true; i += 1; continue; }
        if ch == '\'' && !in_dq { in_sq = !in_sq; i += 1; continue; }
        if ch == '"' && !in_sq { in_dq = !in_dq; i += 1; continue; }
        if !in_sq && ch == '$' && chars.get(i + 1) == Some(&'(') {
            let (mut d, mut j, mut sq, mut dq, mut e) = (1usize, i + 2, false, false, false);
            while j < chars.len() && d > 0 {
                let c = chars[j];
                if e { e = false; }
                else if c == '\\' && !sq { e = true; }
                else if c == '\'' && !dq { sq = !sq; }
                else if c == '"' && !sq { dq = !dq; }
                else if !sq && !dq {
                    if c == '(' { d += 1; } else if c == ')' { d -= 1; }
                }
                j += 1;
            }
            if d == 0 {
                let inner: String = chars[i + 2..j - 1].iter().collect();
                if !inner.trim().is_empty() { out.push(inner); }
                i = j;
                continue;
            }
        } else if !in_sq && ch == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                let inner: String = chars[i + 1..i + 1 + end].iter().collect();
                if !inner.trim().is_empty() { out.push(inner); }
                i = i + 2 + end;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn expand_vars_in_str(input: &str, vars: &HashMap<String, String>) -> String {
    if vars.is_empty() || !input.contains('$') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            if chars[i + 1] == '{' {
                if let Some(rel_end) = chars[i + 2..].iter().position(|c| *c == '}') {
                    let name: String = chars[i + 2..i + 2 + rel_end].iter().collect();
                    if let Some(val) = vars.get(&name) {
                        out.push_str(val);
                        i = i + 2 + rel_end + 1;
                        continue;
                    }
                }
            } else if chars[i + 1].is_ascii_alphabetic() || chars[i + 1] == '_' {
                let mut end = i + 2;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let name: String = chars[i + 1..end].iter().collect();
                if let Some(val) = vars.get(&name) {
                    out.push_str(val);
                    i = end;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn take_segment_heredocs(
    tokens: &mut Vec<ShellToken>,
    heredoc_bodies: &[String],
    cursor: &mut usize,
) -> Vec<String> {
    let mut stage_bodies = Vec::new();
    let mut kept = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        let t = tokens[i].text.as_str();
        if (!tokens[i].quoted && (t == "<<" || t == "<<-"))
            || (!tokens[i].single_quoted
                && t.starts_with("<<")
                && !t.starts_with("<<<")
                && t.len() > 2) {
            if let Some(body) = heredoc_bodies.get(*cursor) {
                stage_bodies.push(body.clone());
            }
            *cursor += 1;
            if t == "<<" || t == "<<-" {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        kept.push(tokens[i].clone());
        i += 1;
    }
    *tokens = kept;
    stage_bodies
}

#[derive(Debug, Clone)]
pub(super) struct ShellToken {
    pub(super) text: String,
    pub(super) quoted: bool,
    pub(super) single_quoted: bool,
}

impl ShellToken {
    pub(super) fn new_unquoted(text: String) -> Self {
        Self { text, quoted: false, single_quoted: false }
    }
}

pub(super) fn tokenize_shell_words(seg: &str) -> Vec<ShellToken> {
    let mut out = Vec::new();
    let mut cur_text = String::new();
    let mut cur_quoted = false;
    let mut saw_sq = false;
    let mut saw_dq_or_unquoted = false;
    let mut in_word = false;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut escaped = false;

    let mut chars = seg.chars().peekable();
    while let Some(ch) = chars.next() {
        if escaped {
            cur_text.push(ch);
            escaped = false;
            in_word = true;
            saw_dq_or_unquoted = true;
            continue;
        }
        if ch == '\\' && !in_sq {
            if chars.peek() == Some(&'\n') {
                chars.next();
                continue;
            }
            if chars.peek() == Some(&'\r') {
                let mut look = chars.clone();
                look.next();
                if look.peek() == Some(&'\n') {
                    chars.next();
                    chars.next();
                    continue;
                }
            }
            escaped = true;
            in_word = true;
            saw_dq_or_unquoted = true;
            continue;
        }
        if ch == '\'' && !in_dq {
            in_sq = !in_sq;
            cur_quoted = true;
            saw_sq = true;
            in_word = true;
            continue;
        }
        if ch == '"' && !in_sq {
            in_dq = !in_dq;
            cur_quoted = true;
            saw_dq_or_unquoted = true;
            in_word = true;
            continue;
        }
        if !in_sq && !in_dq && ch.is_ascii_whitespace() {
            if in_word {
                out.push(ShellToken {
                    text: std::mem::take(&mut cur_text),
                    quoted: cur_quoted,
                    single_quoted: saw_sq && !saw_dq_or_unquoted,
                });
                cur_quoted = false;
                saw_sq = false;
                saw_dq_or_unquoted = false;
                in_word = false;
            }
            continue;
        }
        if in_dq || !in_sq {
            saw_dq_or_unquoted = true;
        }
        cur_text.push(ch);
        in_word = true;
    }
    if in_word {
        out.push(ShellToken {
            text: cur_text,
            quoted: cur_quoted,
            single_quoted: saw_sq && !saw_dq_or_unquoted,
        });
    }
    out
}

pub(super) fn push_target(target: &str, cwd: Option<&str>, out: &mut ShellAnalysis, seen_targets: &mut HashSet<String>) {
    let t = target.trim();
    if t.is_empty() || t == "-" || matches!(t, "/dev/null" | "/dev/stdout" | "/dev/stderr" | "&1" | "&2" | "/dev/stdin") {
        return;
    }
    let normalized = normalize_shell_path(t, cwd);
    if !normalized.is_empty() && seen_targets.insert(normalized.clone()) {
        out.write_targets.push(normalized);
    }
}

enum InlineRedir<'a> {
    FdDup,
    NextToken,
    Target(&'a str),
}

pub(super) fn check_credential_read_target(raw: &str, cwd: Option<&str>, out: &mut ShellAnalysis) {
    super::shell_guard_ports::check_credential_read_target_impl(raw, cwd, out);
}

fn strip_redirections_and_collect<'a>(
    tokens: &'a [ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    here_strings: &mut Vec<String>,
) -> Vec<&'a ShellToken> {
    let mut cmd_tokens = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        if !tok.quoted {
            let t = tok.text.as_str();
            if matches!(t, "<" | "0<" | "<<<") {
                if let Some(next_tok) = tokens.get(i + 1) {
                    if t == "<<<" { here_strings.push(next_tok.text.clone()); }
                    else { check_credential_read_target(&next_tok.text, cwd, out); }
                }
                i += 2; continue;
            }
            if let Some(rest) = t.strip_prefix("<<<") {
                if !rest.is_empty() { here_strings.push(rest.to_string()); }
                i += 1; continue;
            }
            if let Some(rest) = t.strip_prefix("0<")
                .or_else(|| (t.starts_with('<') && !t.starts_with("<<") && !t.starts_with("<(")).then(|| &t[1..]))
            {
                check_credential_read_target(rest, cwd, out);
                i += 1; continue;
            }
            if let Some(redir) = parse_inline_redir(t) {
                match redir {
                    InlineRedir::FdDup => { i += 1; continue; }
                    InlineRedir::NextToken => if let Some(next_tok) = tokens.get(i + 1) {
                        check_block_dev_redir(&next_tok.text, out);
                        push_target(&next_tok.text, cwd, out, seen_targets);
                        i += 2; continue;
                    },
                    InlineRedir::Target(target) => {
                        check_block_dev_redir(target, out);
                        push_target(target, cwd, out, seen_targets);
                        i += 1; continue;
                    }
                }
            }
        }
        cmd_tokens.push(tok);
        i += 1;
    }
    cmd_tokens
}

fn parse_inline_redir(s: &str) -> Option<InlineRedir<'_>> {
    // Check `1>>`, `2>>`, `&>>`, `>>`, `1>|`, `2>|`, `>|`, `1>`, `2>`, `&>`, `>` (avoid `<`, `<<`)
    for op in [
        "1>>", "2>>", "&>>", ">>", "1>|", "2>|", ">|", "1>", "2>", "&>", ">",
    ] {
        if let Some(rest) = s.strip_prefix(op) {
            if rest.is_empty() {
                return Some(InlineRedir::NextToken);
            }
            if rest.starts_with('&') {
                return Some(InlineRedir::FdDup);
            }
            return Some(InlineRedir::Target(rest));
        }
    }
    None
}

pub(super) fn check_block_dev_redir(target: &str, out: &mut ShellAnalysis) {
    const DEV_PREFIXES: &[&str] = &["/dev/sd", "/dev/nvme", "/dev/vd", "/dev/hd", "/dev/disk", "/dev/tcp/", "/dev/udp/"];
    let lower = target.to_ascii_lowercase();
    if DEV_PREFIXES.iter().any(|p| lower.starts_with(p)) && out.destructive_reason.is_none() {
        out.destructive_reason = Some("底层块设备重定向覆盖风险");
    }
}

fn parse_env_port(k: &str, v: &str) -> Option<u16> {
    matches!(k, "PORT" | "SERVER_PORT" | "HTTP_PORT")
        .then(|| v.parse::<u16>().ok().filter(|&p| p >= 1))
        .flatten()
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

#[allow(clippy::too_many_arguments)]
fn analyze_pipeline_stage(
    raw_tokens: &[ShellToken],
    stage_heredocs: &[String],
    piped_items: &[String],
    cwd: Option<&str>,
    depth: usize,
    vars: &mut HashMap<String, String>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) -> Vec<String> {
    let mut here_strings = Vec::new();
    let tokens = strip_redirections_and_collect(raw_tokens, cwd, out, seen_targets, &mut here_strings);
    if tokens.is_empty() {
        return Vec::new();
    }

    let mut idx = 0;
    let mut env_port: Option<u16> = None;
    let mut prefix_assigns: Vec<(&str, &str)> = Vec::new();
    while idx < tokens.len() {
        if let Some((k, v)) = is_env_assignment(&tokens[idx].text) {
            if let Some(p) = parse_env_port(k, v) { env_port = Some(p); }
            prefix_assigns.push((k, v));
            idx += 1;
        } else { break; }
    }
    if idx >= tokens.len() {
        for (k, v) in prefix_assigns {
            vars.insert(k.to_string(), v.to_string());
        }
        return Vec::new();
    }

    let first_bin = cmd_basename(&tokens[idx].text);
    if matches!(first_bin.as_str(), "export" | "local" | "readonly" | "declare") {
        for tok in &tokens[idx + 1..] {
            if let Some((k, v)) = is_env_assignment(&tok.text) {
                vars.insert(k.to_string(), v.to_string());
            }
        }
        return Vec::new();
    }

    for k in idx..tokens.len() {
        let t = tokens[k].text.as_str();
        let split_arg = if matches!(t, "-S" | "--split-string") {
            tokens.get(k + 1).map(|x| x.text.as_str())
        } else {
            t.strip_prefix("--split-string=").or_else(|| t.strip_prefix("-S").filter(|s| !s.is_empty()))
        };
        if let Some(s) = split_arg {
            if k > 0 && matches!(cmd_basename(&tokens[k - 1].text).as_str(), "env")
                || (idx..k).any(|j| cmd_basename(&tokens[j].text) == "env")
            {
                let mut child_vars = vars.clone();
                analyze_recursive(s, cwd, depth + 1, &mut child_vars, out, seen_targets);
            }
        }
    }
    advance_wrapper_tokens(&tokens, &mut idx, |k, v| {
        if let Some(p) = parse_env_port(k, v) { env_port = Some(p); }
    });
    if idx >= tokens.len() {
        return Vec::new();
    }

    let cmd_tokens = &tokens[idx..];
    let cmd_bin = cmd_basename(&cmd_tokens[0].text);
    let args = &cmd_tokens[1..];

    if cmd_bin == "eval" {
        super::shell_guard_extract::check_interpreter_remote_subst(&cmd_bin, args, out);
        let joined: String = args.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
        let mut child_vars = vars.clone();
        analyze_recursive(&joined, cwd, depth + 1, &mut child_vars, out, seen_targets);
        return Vec::new();
    }

    if cmd_bin == "xargs" {
        super::shell_guard_script::dispatch_xargs(args, piped_items, cwd, depth, out, seen_targets);
        return Vec::new();
    }

    for body in stage_heredocs.iter().chain(here_strings.iter()) {
        if matches!(cmd_bin.as_str(), "sh" | "bash" | "zsh" | "dash") {
            let mut child_vars = vars.clone();
            analyze_recursive(body, cwd, depth + 1, &mut child_vars, out, seen_targets);
        } else if matches!(
            cmd_bin.as_str(),
            "python" | "python3" | "python2" | "node" | "nodejs" | "perl" | "ruby" | "awk" | "gawk" | "mawk"
        ) {
            super::shell_guard_script::analyze_inline_script_code(&cmd_bin, body, cwd, out, seen_targets, depth + 1);
        }
    }

    analyze_cmd_with_port(&cmd_tokens[0].text, args, env_port, cwd, depth, out, seen_targets);
    super::shell_guard_script::collect_piped_items(&cmd_bin, args)
}

pub(super) fn analyze_resolved_tokens(
    cmd_tokens: &[&ShellToken],
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    if depth > 3 || cmd_tokens.is_empty() { return; }
    analyze_cmd_with_port(&cmd_tokens[0].text, &cmd_tokens[1..], None, cwd, depth, out, seen_targets);
}

fn analyze_cmd_with_port(
    raw_cmd: &str,
    args: &[&ShellToken],
    env_port: Option<u16>,
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let cmd_bin = cmd_basename(raw_cmd);
    let cmd_bin = cmd_bin.as_str();
    if matches!(cmd_bin, "sh" | "bash" | "zsh" | "dash") {
        if let Some(pos) = args.iter().position(|a| {
            let t = a.text.as_str();
            t.starts_with('-') && !t.starts_with("--") && t[1..].chars().all(|c| c.is_ascii_alphabetic()) && t.contains('c')
        }) {
            if let Some(script) = args.get(pos + 1) {
                analyze_shell_snippet(&script.text, cwd, depth + 1, out, seen_targets);
            }
        }
    }

    if out.destructive_reason.is_none() {
        let arg_strs: Vec<&str> = args.iter().map(|a| a.text.as_str()).collect();
        out.destructive_reason = super::destructive_sql_script::inspect_local_script_targets_static(raw_cmd, &arg_strs, cwd, depth);
    }
    super::shell_guard_extract::check_segment_destructive(cmd_bin, args, out);
    super::shell_guard_extract::extract_segment_write_targets(cmd_bin, args, cwd, depth, out, seen_targets);

    if out.listen_port.is_none() {
        out.listen_port = super::shell_guard_ports::extract_segment_listen_port(cmd_bin, args, env_port);
    }
}

pub(super) fn cmd_basename(raw: &str) -> String {
    raw.rsplit('/').next().unwrap_or(raw).to_ascii_lowercase()
}

// Public-API regression tests live in `tests/shell_guard_regression.rs` to stay within the R9-1 LOC ceiling.
