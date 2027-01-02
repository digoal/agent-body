//! `TokenGuardEngine` Shell 命令守卫与输出蒸馏包装子模块 (`run_command` / `bash` / `exec`)。

use std::env;
use std::path::Path;

use serde_json::{json, Value};

use crate::hooks::distill::DistillKind;
use crate::hooks::token_guard::{TokenGuardDecision, TokenGuardPolicy, MECH_DISTILL, MECH_GUARD};

const GREP_EXCLUDE_ARGS: &str = "--exclude-dir=node_modules --exclude-dir=__pycache__ --exclude-dir=dist --exclude-dir=build --exclude-dir=target --exclude-dir=.git --exclude-dir=.venv --exclude-dir=.next --exclude-dir=.cache --exclude-dir=.codegraph";

fn has_complex_shell_ops(cmd: &str, allow_pipe: bool) -> bool {
    let basic = ["\n", ";", "&&", "||", "&", ">", "<", "$(", "`"];
    if basic.iter().any(|op| cmd.contains(op)) {
        return true;
    }
    !allow_pipe && cmd.contains('|')
}

fn awk_cap_pipe(max_lines: usize) -> String {
    format!(
        " | awk 'NR<={0}{{print}} END{{if(NR>{0}) printf \"... [token-optimizer: truncated %d extra lines, narrow query or path]\\n\", NR-{0}}}'",
        max_lines
    )
}

fn starts_with_word(cmd: &str, word: &str) -> bool {
    if let Some(rest) = cmd.strip_prefix(word) {
        rest.is_empty() || rest.starts_with(char::is_whitespace)
    } else {
        false
    }
}

fn has_token(cmd: &str, candidates: &[&str]) -> bool {
    cmd.split_whitespace()
        .any(|tok| candidates.contains(&tok))
}

fn is_recursive_grep_cmd(cmd: &str) -> bool {
    cmd.split_whitespace().skip(1).any(|tok| {
        tok == "--recursive"
            || (tok.starts_with('-')
                && !tok.starts_with("--")
                && (tok.contains('r') || tok.contains('R')))
    })
}

fn has_shallow_maxdepth(cmd: &str) -> bool {
    let tokens: Vec<&str> = cmd.split_whitespace().collect();
    for pair in tokens.windows(2) {
        if pair[0] == "-maxdepth" && matches!(pair[1], "0" | "1" | "2") {
            return true;
        }
    }
    false
}

fn ripgreprc_exists() -> bool {
    if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return Path::new(trimmed).join(".ripgreprc").exists();
        }
    }
    false
}

fn is_distill_env_disabled() -> bool {
    if let Ok(val) = env::var("AGENT_BODY_DISTILL") {
        let norm = val.trim().to_ascii_lowercase();
        if matches!(norm.as_str(), "0" | "off" | "false" | "no") {
            return true;
        }
    }
    false
}

fn is_daemon_invocation(args: &Value) -> bool {
    args.get("IsDaemon").and_then(|v| v.as_bool()) == Some(true)
}

pub(super) fn should_skip_distill(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    if lower.contains("agent-body distill") || lower.contains("agent-body hooks") {
        return true;
    }
    if cmd.contains("<<") || cmd.contains('\n') {
        return true;
    }
    let trimmed = cmd.trim_end();
    if trimmed.ends_with('&') && !trimmed.ends_with("&&") {
        let bytes = trimmed.as_bytes();
        let before = if bytes.len() >= 2 { bytes[bytes.len() - 2] } else { b' ' };
        if before.is_ascii_whitespace() {
            return true;
        }
    }
    for tok in cmd.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, ';' | '&' | '|'));
        if matches!(
            clean,
            "vim" | "vi" | "nano" | "less" | "more" | "top" | "htop" | "tmux"
        ) {
            return true;
        }
    }
    false
}

fn strip_leading_env_assignments(segment: &str) -> &str {
    let mut cur = segment.trim_start();
    loop {
        let Some(first) = cur.split_whitespace().next() else {
            return "";
        };
        if let Some((k, _)) = first.split_once('=') {
            if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                cur = cur[first.len()..].trim_start();
                continue;
            }
        }
        return cur;
    }
}

fn split_shell_by_ops(cmd: &str, match_single_pipe: bool, match_compound: bool) -> Vec<&str> {
    let mut segments = Vec::new();
    let bytes = cmd.as_bytes();
    let (mut start, mut i, mut in_single, mut in_double) = (0usize, 0usize, false, false);

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && !in_single && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double {
            let is_two = i + 1 < bytes.len()
                && ((b == b'&' && bytes[i + 1] == b'&') || (b == b'|' && bytes[i + 1] == b'|'));
            if is_two {
                if match_compound {
                    segments.push(&cmd[start..i]);
                    i += 2;
                    start = i;
                    continue;
                }
                i += 2;
                continue;
            }
            if (match_compound && matches!(b, b';' | b'\n')) || (match_single_pipe && b == b'|') {
                segments.push(&cmd[start..i]);
                i += 1;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    if start <= cmd.len() {
        segments.push(&cmd[start..]);
    }
    segments
}

fn parse_small_positive_limit(s: &str, max_allowed: usize) -> bool {
    !s.starts_with('+')
        && !s.starts_with('-')
        && s.parse::<usize>().ok().is_some_and(|n| (1..=max_allowed).contains(&n))
}

fn find_flag_value<'a>(
    toks: &[&'a str],
    exact_flags: &[&str],
    eq_prefixes: &[&str],
    short_char: Option<char>,
    allow_bare_dash_digits: bool,
) -> Option<&'a str> {
    for (idx, tok) in toks.iter().enumerate() {
        if exact_flags.contains(tok) {
            return Some(toks.get(idx + 1).copied().unwrap_or(""));
        }
        for pre in eq_prefixes {
            if let Some(v) = tok.strip_prefix(pre) {
                return Some(v);
            }
        }
        if let Some(ch) = short_char {
            if tok.len() > 2 && tok.starts_with('-') && tok.as_bytes().get(1) == Some(&(ch as u8)) {
                let v = &tok[2..];
                if v.chars().all(|c| c.is_ascii_digit()) {
                    return Some(v);
                }
            }
        }
        if allow_bare_dash_digits {
            if let Some(v) = tok.strip_prefix('-') {
                if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn is_pipeline_bounded_tail(clause: &str) -> bool {
    let stages = split_shell_by_ops(clause, true, false);
    if stages.len() < 2 {
        return false;
    }
    let last = stages.last().copied().unwrap_or("").trim();
    if last.is_empty() {
        return false;
    }
    let tail = strip_leading_env_assignments(last);
    if starts_with_word(tail, "wc") {
        return true;
    }
    if !(starts_with_word(tail, "head") || starts_with_word(tail, "tail")) {
        return false;
    }
    let toks: Vec<&str> = tail.split_whitespace().skip(1).collect();
    if toks.iter().any(|t| *t == "-f" || *t == "--follow" || t.starts_with("-F")) {
        return false;
    }
    if let Some(v) = find_flag_value(&toks, &["-n", "--lines"], &["--lines="], Some('n'), true) {
        return parse_small_positive_limit(v, 200);
    }
    if let Some(v) = find_flag_value(&toks, &["-c", "--bytes"], &["--bytes="], Some('c'), false) {
        return parse_small_positive_limit(v, 16384);
    }
    true
}

fn has_small_max_count(seg: &str) -> bool {
    let toks: Vec<&str> = seg.split_whitespace().collect();
    find_flag_value(&toks, &["-m", "--max-count"], &["--max-count="], Some('m'), false)
        .is_some_and(|v| parse_small_positive_limit(v, 100))
}

fn starts_with_subcmd(s: &str, tool: &str, subs: &[&str]) -> bool {
    starts_with_word(s, tool)
        && subs
            .iter()
            .any(|w| starts_with_word(s[tool.len()..].trim_start(), w))
}

fn is_bounded_curl(seg: &str) -> bool {
    let toks: Vec<&str> = seg.split_whitespace().collect();
    let has_null = |flags: &[&str]| {
        toks.windows(2)
            .any(|w| flags.contains(&w[0]) && w[1] == "/dev/null")
    };
    if starts_with_word(seg, "curl") {
        return has_token(seg, &["-I", "--head", "-o/dev/null", "--output=/dev/null"])
            || has_null(&["-o", "--output"]);
    }
    starts_with_word(seg, "wget")
        && (has_token(seg, &["--spider", "-O/dev/null", "--output-document=/dev/null"])
            || has_null(&["-O", "--output-document"]))
}

fn is_bounded_git_subcmd(seg: &str) -> bool {
    if !starts_with_word(seg, "git") || has_token(seg, &["-p", "--patch"]) {
        return false;
    }
    if starts_with_subcmd(seg, "git", &["diff"]) {
        return has_token(seg, &["--stat", "--shortstat", "--numstat", "--name-only", "--name-status"]);
    }
    if starts_with_subcmd(seg, "git", &["show"]) {
        return has_token(seg, &["--stat", "--name-only", "--name-status", "-s", "--no-patch"]);
    }
    if starts_with_subcmd(seg, "git", &["status"]) {
        return !has_token(
            seg,
            &[
                "-v",
                "--verbose",
                "-u",
                "-uall",
                "--untracked-files",
                "--untracked-files=all",
                "--ignored",
            ],
        );
    }
    starts_with_subcmd(seg, "git", &["log"]) && {
        let toks: Vec<&str> = seg.split_whitespace().skip(2).collect();
        find_flag_value(&toks, &["-n", "--max-count"], &["--max-count="], Some('n'), true)
            .is_some_and(|v| parse_small_positive_limit(v, 20))
    }
}

fn detect_distill_target(cmd: &str) -> Option<DistillKind> {
    let is_compound = ["\n", ";", "&&", "||"].iter().any(|op| cmd.contains(op));

    for clause in split_shell_by_ops(cmd, false, true) {
        if is_pipeline_bounded_tail(clause) {
            continue;
        }
        for seg in split_shell_by_ops(clause, true, false) {
            let s = strip_leading_env_assignments(seg);
            if s.is_empty() {
                continue;
            }
            if starts_with_subcmd(s, "cargo", &["test", "nextest", "build", "check", "clippy"])
                || starts_with_word(s, "make")
                || starts_with_word(s, "pytest")
                || starts_with_word(s, "python3 -m pytest")
                || starts_with_word(s, "tsc")
                || starts_with_word(s, "eslint")
                || starts_with_word(s, "ruff")
                || starts_with_word(s, "golangci-lint")
                || starts_with_word(s, "vitest")
                || starts_with_word(s, "jest")
                || starts_with_subcmd(s, "npx", &["tsc", "eslint", "vitest", "jest"])
                || ["go", "npm", "pnpm", "yarn"]
                    .iter()
                    .any(|t| starts_with_subcmd(s, t, &["test"]))
            {
                return Some(DistillKind::BuildTest);
            }
            if starts_with_subcmd(s, "git", &["diff", "show", "log", "status"])
                && !is_bounded_git_subcmd(s)
            {
                return Some(DistillKind::GitDiff);
            }
            if (starts_with_word(s, "curl") || starts_with_word(s, "wget")) && !is_bounded_curl(s) {
                return Some(DistillKind::HttpFetch);
            }
            if starts_with_subcmd(s, "codegraph", &["explore"]) {
                return Some(DistillKind::SearchList);
            }
            if is_compound
                && ["rg", "grep", "egrep", "fgrep", "find"].iter().any(|w| starts_with_word(s, w))
            {
                let bounded_search = has_small_max_count(s)
                    || has_token(s, &["-c", "--count", "-l", "--files-with-matches"])
                    || (starts_with_word(s, "find") && has_shallow_maxdepth(s))
                    || (["grep", "egrep", "fgrep"].iter().any(|w| starts_with_word(s, w))
                        && !is_recursive_grep_cmd(s));
                if !bounded_search {
                    return Some(DistillKind::SearchList);
                }
            }
        }
    }
    None
}

fn shell_single_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

fn wrap_with_distill(cmd: &str, kind: DistillKind, max_lines: usize, max_bytes: usize) -> String {
    let bin = crate::hooks::distill::resolve_distill_bin();
    let cfg_flag = match crate::hooks::client_gen::ClientHookGenerator::resolved_process_config_abs() {
        Some(abs_cfg) => format!(" -c {}", shell_single_quote(&abs_cfg)),
        None => String::new(),
    };
    format!(
        "{}{} distill --kind {} --max-lines {} --max-bytes {} --shell {}",
        bin,
        cfg_flag,
        kind.as_str(),
        max_lines,
        max_bytes,
        shell_single_quote(cmd)
    )
}

/// 将字符串或数组形式的命令参数（如 Codex `["bash", "-lc", "cargo test"]`）
/// 归一化为只读评估用 JSON（绝不用于原地改写客户端 schema）。
pub(crate) fn normalize_command_args_for_eval(args: &Value) -> Value {
    for key in ["CommandLine", "command", "cmd"] {
        if let Some(v) = args.get(key) {
            if v.is_string() {
                return args.clone();
            }
            if let Some(arr) = v.as_array() {
                let parts: Vec<&str> = arr.iter().filter_map(|x| x.as_str()).collect();
                if parts.is_empty() {
                    continue;
                }
                let extracted = if parts.len() >= 3
                    && matches!(parts[1], "-c" | "-lc")
                    && (parts[0].ends_with("bash")
                        || parts[0].ends_with("sh")
                        || parts[0].ends_with("zsh"))
                {
                    parts[2].to_string()
                } else {
                    parts.join(" ")
                };
                return json!({ "command": extracted });
            }
        }
    }
    json!({})
}

pub(super) fn evaluate_command(args: &Value, policy: &TokenGuardPolicy) -> TokenGuardDecision {
    let (cmd_key, cmd) = if let Some(s) = args.get("CommandLine").and_then(|v| v.as_str()) {
        ("CommandLine", s)
    } else if let Some(s) = args.get("command").and_then(|v| v.as_str()) {
        ("command", s)
    } else if let Some(s) = args.get("cmd").and_then(|v| v.as_str()) {
        ("cmd", s)
    } else {
        // 拒绝原地覆写非字符串（如数组）命令字段，防止破坏客户端参数 schema
        return TokenGuardDecision::Pass;
    };
    let stripped = cmd.trim();
    if stripped.is_empty() {
        return TokenGuardDecision::Pass;
    }

    let cap_pipe = awk_cap_pipe(policy.search_max_lines);
    let has_compound = ["\n", ";", "&&", "||"]
        .iter()
        .any(|sep| stripped.contains(sep));
    let cmd_target = || stripped.chars().take(120).collect::<String>();

    if starts_with_word(stripped, "rg") && !has_compound {
        if is_pipeline_bounded_tail(stripped) || has_small_max_count(stripped) {
            return TokenGuardDecision::Pass;
        }
        let mut new_cmd = stripped.to_string();
        let env_has_rc = env::var("RIPGREP_CONFIG_PATH")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !env_has_rc
            && !new_cmd.contains("RIPGREP_CONFIG_PATH")
            && !new_cmd.contains("--no-config")
            && ripgreprc_exists()
        {
            new_cmd = format!("RIPGREP_CONFIG_PATH=\"$HOME/.ripgreprc\" {}", new_cmd);
        }

        let is_simple = !has_complex_shell_ops(stripped, false);
        let has_summary = has_token(
            stripped,
            &["--files", "--count", "-c", "-l", "--files-with-matches", "--json"],
        );
        if is_simple && !has_summary {
            new_cmd.push_str(&cap_pipe);
        }
        if new_cmd != stripped {
            return TokenGuardDecision::overwrite(
                json!({ cmd_key: new_cmd }),
                "已为 `rg` 注入全局忽略配置与输出行数上限。",
                cmd_target(),
                MECH_GUARD,
                0,
            );
        }
        return TokenGuardDecision::Pass;
    }

    let grep_bin = ["grep", "egrep", "fgrep"]
        .iter()
        .copied()
        .find(|b| starts_with_word(stripped, b));
    if let Some(bin) = grep_bin {
        if !has_compound && (is_pipeline_bounded_tail(stripped) || has_small_max_count(stripped)) {
            return TokenGuardDecision::Pass;
        }
        if !has_compound
            && !stripped.contains("$(")
            && !stripped.contains('`')
            && is_recursive_grep_cmd(stripped)
            && !stripped.contains("--exclude-dir")
        {
            let rest = stripped[bin.len()..].trim_start();
            let mut new_cmd = format!("{} {} {}", bin, GREP_EXCLUDE_ARGS, rest);
            let is_simple = !has_complex_shell_ops(stripped, false);
            let has_summary = has_token(stripped, &["-c", "--count", "-l", "--files-with-matches"]);
            if is_simple && !has_summary {
                new_cmd.push_str(&cap_pipe);
            }
            return TokenGuardDecision::overwrite(
                json!({ cmd_key: new_cmd }),
                "已为递归 `grep` 自动注入噪音目录排除与输出行数上限。",
                cmd_target(),
                MECH_GUARD,
                0,
            );
        }
        if !has_compound {
            return TokenGuardDecision::Pass;
        }
    }

    if starts_with_word(stripped, "find") && !has_complex_shell_ops(stripped, false) {
        if has_token(stripped, &["-exec", "-execdir", "-delete", "-ok", "-okdir"])
            || has_shallow_maxdepth(stripped)
        {
            return TokenGuardDecision::Pass;
        }
        return TokenGuardDecision::overwrite(
            json!({ cmd_key: format!("{}{}", stripped, cap_pipe) }),
            "已为独立 `find` 自动追加输出行数上限保护。",
            cmd_target(),
            MECH_GUARD,
            0,
        );
    }

    if policy.distill_enabled
        && !is_distill_env_disabled()
        && !is_daemon_invocation(args)
        && !should_skip_distill(stripped)
    {
        if let Some(kind) = detect_distill_target(stripped) {
            let wrapped = wrap_with_distill(
                stripped,
                kind,
                policy.distill_max_lines,
                policy.distill_max_bytes,
            );
            return TokenGuardDecision::overwrite(
                json!({ cmd_key: wrapped }),
                format!(
                    "已自动包装高噪/复合命令为 `agent-body distill` ({}) 流式输出蒸馏（无损落盘 + 退出码保真）。",
                    kind.as_str()
                ),
                cmd_target(),
                MECH_DISTILL,
                0,
            );
        }
    }

    TokenGuardDecision::Pass
}
