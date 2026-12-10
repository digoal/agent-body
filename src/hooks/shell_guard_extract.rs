//! Shell command write-target and listen-port extractors for [`super::shell_guard`].

use std::collections::HashSet;

use super::shell_guard::{
    check_block_dev_redir, check_critical_path, normalize_shell_path, push_target, ShellAnalysis,
    ShellToken,
};

pub(super) fn extract_segment_write_targets(
    cmd_bin: &str,
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    match cmd_bin {
        "sed" => {
            let mut in_place = false;
            let mut has_script_flag = false;
            let mut positional = Vec::new();
            let mut i = 0;
            while i < args.len() {
                let t = args[i].text.as_str();
                if t == "--in-place"
                    || t.starts_with("--in-place=")
                    || t == "-i"
                    || t.starts_with("-i")
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains('i'))
                {
                    in_place = true;
                } else if matches!(t, "-e" | "-f" | "--expression" | "--file") {
                    has_script_flag = true;
                    i += 1; // skip script/expression argument
                } else if t.starts_with("-e")
                    || t.starts_with("--expression=")
                    || t.starts_with("-f")
                    || t.starts_with("--file=")
                {
                    has_script_flag = true;
                } else if !t.starts_with('-') {
                    positional.push(t);
                }
                i += 1;
            }
            if in_place {
                let files = if !has_script_flag && positional.len() >= 2 {
                    &positional[1..]
                } else {
                    &positional[..]
                };
                for f in files {
                    push_target(f, cwd, out, seen_targets);
                }
            }
        }
        "rm" | "rmdir" | "unlink" | "shred" | "touch" | "mkdir" | "tee" => {
            for a in args {
                let t = a.text.as_str();
                if t == "--" || t.starts_with('-') {
                    continue;
                }
                push_target(t, cwd, out, seen_targets);
            }
        }
        "truncate" => {
            let mut i = 0;
            while i < args.len() {
                let t = args[i].text.as_str();
                if matches!(t, "-s" | "--size" | "-r" | "--reference") {
                    i += 2;
                    continue;
                }
                if t.starts_with('-') {
                    i += 1;
                    continue;
                }
                push_target(t, cwd, out, seen_targets);
                i += 1;
            }
        }
        "chmod" | "chown" | "chgrp" => {
            let mut has_ref = false;
            let mut positional = Vec::new();
            for a in args {
                let t = a.text.as_str();
                if t.starts_with("--reference=") {
                    has_ref = true;
                } else if !t.starts_with('-') {
                    positional.push(t);
                }
            }
            let targets = if !has_ref && positional.len() >= 2 {
                &positional[1..]
            } else {
                &positional[..]
            };
            for p in targets {
                push_target(p, cwd, out, seen_targets);
            }
        }
        "mv" => {
            for a in args {
                let t = a.text.as_str();
                if matches!(t, "-t" | "--target-directory") {
                    continue;
                }
                if let Some(dir) = t.strip_prefix("--target-directory=") {
                    push_target(dir, cwd, out, seen_targets);
                    continue;
                }
                if !t.starts_with('-') {
                    push_target(t, cwd, out, seen_targets);
                }
            }
        }
        "cp" | "install" | "ln" => {
            let mut target_dir: Option<&str> = None;
            let mut positional = Vec::new();
            let mut i = 0;
            while i < args.len() {
                let t = args[i].text.as_str();
                if matches!(t, "-t" | "--target-directory") {
                    if let Some(d) = args.get(i + 1) {
                        target_dir = Some(&d.text);
                    }
                    i += 2;
                    continue;
                }
                if let Some(d) = t.strip_prefix("--target-directory=") {
                    target_dir = Some(d);
                } else if !t.starts_with('-') {
                    positional.push(t);
                }
                i += 1;
            }
            if let Some(dir) = target_dir {
                push_target(dir, cwd, out, seen_targets);
            } else if let Some(dst) = positional.last() {
                push_target(dst, cwd, out, seen_targets);
            }
        }
        "dd" => {
            for a in args {
                if let Some(dst) = a.text.strip_prefix("of=") {
                    check_block_dev_redir(dst, out);
                    push_target(dst, cwd, out, seen_targets);
                }
            }
        }
        "sqlite3" => {
            let mut positional = Vec::new();
            for a in args {
                if !a.text.starts_with('-') {
                    positional.push(a.text.as_str());
                }
            }
            if let Some(db_path) = positional.first() {
                let rest = positional[1..].join(" ").to_ascii_lowercase();
                let mutating_sql = [
                    "drop ",
                    "delete ",
                    "update ",
                    "insert ",
                    "alter ",
                    "replace ",
                    "create ",
                    "vacuum",
                    ".import",
                    "attach ",
                    "pragma writable_schema",
                ]
                .iter()
                .any(|kw| rest.contains(kw));
                let interactive_critical =
                    positional.len() <= 1 && check_critical_path(db_path).is_some();
                if mutating_sql || interactive_critical {
                    push_target(db_path, cwd, out, seen_targets);
                }
            }
        }
        "git" => {
            extract_git_write_targets(args, cwd, out, seen_targets);
        }
        "curl" | "wget" => {
            let mut i = 0;
            while i < args.len() {
                let t = args[i].text.as_str();
                if matches!(t, "-o" | "--output" | "-O" | "--output-document") {
                    if let Some(dst) = args.get(i + 1) {
                        if !dst.text.starts_with("http") && !dst.text.starts_with('-') {
                            push_target(&dst.text, cwd, out, seen_targets);
                        }
                    }
                    i += 2;
                    continue;
                }
                i += 1;
            }
        }
        "python" | "python3" | "python2" | "node" | "perl" | "ruby" => {
            extract_inline_script_writes(args, cwd, out, seen_targets);
        }
        _ => {}
    }
}

fn extract_git_write_targets(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut git_dir = cwd.map(str::to_string);
    let mut i = 0;
    let mut subcmd: Option<&str> = None;
    let mut after_subcmd = Vec::new();

    while i < args.len() {
        let t = args[i].text.as_str();
        if subcmd.is_none() {
            if t == "-C" {
                if let Some(dir) = args.get(i + 1) {
                    git_dir = Some(normalize_shell_path(&dir.text, cwd));
                }
                i += 2;
                continue;
            }
            if let Some(dir) = t.strip_prefix("-C") {
                git_dir = Some(normalize_shell_path(dir, cwd));
                i += 1;
                continue;
            }
            if t.starts_with('-') {
                i += 1;
                continue;
            }
            subcmd = Some(t);
        } else {
            after_subcmd.push(t);
        }
        i += 1;
    }

    let Some(sub) = subcmd else {
        return;
    };
    let is_mutating = matches!(
        sub,
        "checkout"
            | "restore"
            | "reset"
            | "clean"
            | "rm"
            | "mv"
            | "apply"
            | "am"
            | "merge"
            | "rebase"
            | "cherry-pick"
            | "stash"
            | "commit"
    );
    if !is_mutating {
        return;
    }

    if let Some(ref repo) = git_dir {
        push_target(repo, cwd, out, seen_targets);
    } else {
        out.has_opaque_write = true;
    }
    let repo_cwd = git_dir.as_deref().or(cwd);
    if let Some(dash_idx) = after_subcmd.iter().position(|t| *t == "--") {
        for p in &after_subcmd[dash_idx + 1..] {
            if *p != "." {
                push_target(p, repo_cwd, out, seen_targets);
            }
        }
    }
}

fn extract_inline_script_writes(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut inline_code: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-c" | "-e" | "--eval") {
            if let Some(code) = args.get(i + 1) {
                inline_code = Some(&code.text);
                break;
            }
        }
        i += 1;
    }
    let Some(code) = inline_code else {
        return;
    };

    let lower = code.to_ascii_lowercase();
    let has_write_api = [
        "open(",
        "write_text",
        "write_bytes",
        "writefilesync",
        "writefile(",
        "appendfilesync",
        "unlink",
        "rmtree",
        "os.remove",
        "rmsync",
        "os.rename",
        "shutil.move",
    ]
    .iter()
    .any(|kw| lower.contains(kw));
    if !has_write_api {
        return;
    }

    // Only treat open(...) without read-only intent if write indicators or non-'r' mode are present.
    let extracted_any = extract_quoted_call_paths(code, cwd, out, seen_targets);
    let appears_read_only_open = !extracted_any
        && lower.contains("open(")
        && !["write", "\"w\"", "'w'", "\"a\"", "'a'", "\"x\"", "'x'", "unlink", "remove", "rmtree"]
            .iter()
            .any(|m| lower.contains(m));
    if !appears_read_only_open {
        out.has_opaque_write = true;
    }
}

fn extract_quoted_call_paths(
    code: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) -> bool {
    let mut found = false;
    let write_markers = [
        "open(",
        "Path(",
        "writeFileSync(",
        "writeFile(",
        "appendFileSync(",
        "unlinkSync(",
        "rmSync(",
        "rmtree(",
        "os.remove(",
        "os.unlink(",
    ];
    for marker in write_markers {
        let mut start = 0;
        while let Some(pos) = code[start..].find(marker) {
            let after = &code[start + pos + marker.len()..];
            if let Some(path) = first_quoted_literal(after) {
                if !path.is_empty() && !matches!(path.as_str(), "w" | "a" | "x" | "r" | "wb" | "rb") {
                    push_target(&path, cwd, out, seen_targets);
                    found = true;
                }
            }
            start += pos + marker.len();
        }
    }
    found
}

fn first_quoted_literal(s: &str) -> Option<String> {
    let trimmed = s.trim_start();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut idx = 0;
    // Handle escaped quotes like `\"path\"` or raw `"path"` / `'path'`
    let (quote, escaped_quote) = match chars.first().copied() {
        Some('"') => ('"', false),
        Some('\'') => ('\'', false),
        Some('\\') if matches!(chars.get(1), Some('"' | '\'')) => {
            idx = 1;
            (chars[1], true)
        }
        _ => return None,
    };
    idx += 1;
    let mut val = String::new();
    while idx < chars.len() {
        let ch = chars[idx];
        if escaped_quote && ch == '\\' && chars.get(idx + 1) == Some(&quote) {
            break;
        }
        if !escaped_quote && ch == quote {
            break;
        }
        if ch == '\\' {
            if let Some(next_ch) = chars.get(idx + 1).copied() {
                if !escaped_quote {
                    val.push(next_ch);
                    idx += 2;
                    continue;
                }
            }
        }
        val.push(ch);
        idx += 1;
    }
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

pub(super) fn extract_segment_listen_port(
    cmd_bin: &str,
    args: &[&ShellToken],
    env_port: Option<u16>,
) -> Option<u16> {
    // Explicit non-listening client tools must never trigger server port warnings (e.g. `psql -p 5432`).
    if matches!(
        cmd_bin,
        "ssh"
            | "scp"
            | "sftp"
            | "psql"
            | "pg_isready"
            | "mysql"
            | "mariadb"
            | "sqlite3"
            | "duckdb"
            | "redis-cli"
            | "mongosh"
            | "mongo"
            | "curl"
            | "wget"
            | "http"
            | "ping"
            | "dig"
            | "nslookup"
            | "host"
            | "traceroute"
            | "rg"
            | "grep"
            | "ag"
            | "fd"
            | "find"
            | "ls"
            | "cat"
            | "head"
            | "tail"
            | "sed"
            | "awk"
            | "git"
            | "mkdir"
            | "cp"
            | "mv"
            | "rm"
            | "chmod"
            | "chown"
            | "touch"
            | "kubectl"
            | "helm"
            | "tar"
            | "unzip"
            | "cargo"
            | "pytest"
    ) {
        return None;
    }

    if matches!(cmd_bin, "nc" | "ncat") {
        let has_listen = args
            .iter()
            .any(|a| a.text == "-l" || a.text == "--listen" || a.text.starts_with("-lp"));
        if !has_listen {
            return None;
        }
    }

    // python -m http.server [PORT]
    if let Some(hs_idx) = args.iter().position(|a| a.text == "http.server") {
        for candidate in &args[hs_idx + 1..] {
            if !candidate.text.starts_with('-') {
                if let Some(p) = parse_valid_port(&candidate.text) {
                    return Some(p);
                }
            }
        }
    }

    // docker run -p [ip:]HOST:CONTAINER / podman run -p ...
    let is_container_run = matches!(cmd_bin, "docker" | "podman")
        && args.first().map(|a| a.text.as_str()) == Some("run");
    if is_container_run {
        let mut i = 0;
        while i < args.len() {
            let t = args[i].text.as_str();
            let spec = if matches!(t, "-p" | "--publish") {
                i += 1;
                args.get(i).map(|v| v.text.as_str())
            } else {
                t.strip_prefix("--publish=").or_else(|| t.strip_prefix("-p="))
            };
            if let Some(s) = spec {
                if let Some(p) = parse_docker_publish_host_port(s) {
                    return Some(p);
                }
            }
            i += 1;
        }
        return None;
    }
    if matches!(cmd_bin, "docker" | "podman") {
        return None;
    }

    // Generic port flags: --port N / --port=N / -port N / -port=N / --server.port=N / -Dserver.port=N / -S host:PORT / --listen ...
    for (i, a) in args.iter().enumerate() {
        let t = a.text.as_str();
        for prefix in [
            "--port=",
            "-port=",
            "--server.port=",
            "-Dserver.port=",
            "-p=",
            "--listen=",
            "--bind=",
        ] {
            if let Some(val) = t.strip_prefix(prefix) {
                if let Some(p) = parse_host_or_port(val) {
                    return Some(p);
                }
            }
        }

        if matches!(
            t,
            "--port" | "-port" | "-p" | "-S" | "--listen" | "-l" | "--bind" | "-b"
        ) {
            if let Some(next_tok) = args.get(i + 1) {
                if let Some(p) = parse_host_or_port(&next_tok.text) {
                    return Some(p);
                }
            }
        }
    }

    // `nc -l [host] PORT`
    if matches!(cmd_bin, "nc" | "ncat") {
        for a in args.iter().rev() {
            if !a.text.starts_with('-') {
                if let Some(p) = parse_valid_port(&a.text) {
                    return Some(p);
                }
            }
        }
    }

    env_port
}

fn parse_valid_port(s: &str) -> Option<u16> {
    let trimmed = s.trim().trim_end_matches("/tcp").trim_end_matches("/udp");
    let port = trimmed.parse::<u16>().ok()?;
    if port >= 1 {
        Some(port)
    } else {
        None
    }
}

fn parse_host_or_port(s: &str) -> Option<u16> {
    let tail = s.rsplit(':').next().unwrap_or(s);
    parse_valid_port(tail)
}

fn parse_docker_publish_host_port(spec: &str) -> Option<u16> {
    let clean = spec
        .trim()
        .trim_end_matches("/tcp")
        .trim_end_matches("/udp");
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.len() {
        1 => parse_valid_port(parts[0]),
        2 => parse_valid_port(parts[0]), // HOST:CONTAINER
        3 => parse_valid_port(parts[1]), // IP:HOST:CONTAINER
        _ => None,
    }
}
