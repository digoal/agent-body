//! Shell command write-target and listen-port extractors for [`super::shell_guard`].

use std::collections::HashSet;

use super::shell_guard::{
    analyze_resolved_tokens, check_block_dev_redir, check_critical_path, normalize_shell_path,
    push_target, ShellAnalysis, ShellToken,
};

pub(super) fn extract_segment_write_targets(
    cmd_bin: &str,
    args: &[&ShellToken],
    cwd: Option<&str>,
    depth: usize,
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
                if matches!(cmd_bin, "cp" | "install") {
                    for src in &positional {
                        super::shell_guard::check_credential_read_target(src, cwd, out);
                    }
                }
            } else if let Some((dst, srcs)) = positional.split_last() {
                push_target(dst, cwd, out, seen_targets);
                if matches!(cmd_bin, "cp" | "install") {
                    for src in srcs {
                        super::shell_guard::check_credential_read_target(src, cwd, out);
                    }
                }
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
            extract_download_write_targets(cmd_bin, args, cwd, out, seen_targets);
        }
        "rsync" => {
            extract_rsync_write_targets(args, cwd, out, seen_targets);
        }
        "patch" => {
            extract_patch_write_targets(args, cwd, out, seen_targets);
        }
        "tar" => {
            extract_tar_write_targets(args, cwd, out, seen_targets);
        }
        "unzip" => {
            extract_unzip_write_targets(args, cwd, out, seen_targets);
        }
        "find" => {
            extract_find_actions(args, cwd, depth, out, seen_targets);
        }
        "awk" | "gawk" | "mawk" => {
            super::shell_guard_script::extract_awk_write_targets(args, cwd, out, seen_targets);
        }
        "python" | "python3" | "python2" | "node" | "nodejs" | "bun" | "deno" | "perl" | "ruby" => {
            super::shell_guard_script::extract_inline_script_writes(
                cmd_bin,
                args,
                cwd,
                out,
                seen_targets,
                depth,
            );
        }
        _ => {}
    }
}

fn extract_download_write_targets(
    cmd_bin: &str,
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut dir_prefix: Option<String> = None;
    let mut explicit_output = false;
    let mut stdout_output = false;
    let mut spider = false;
    let mut first_url: Option<&str> = None;
    let mut i = 0;

    let record_out = |dst: &str, dir: Option<&str>, stdout: &mut bool, out: &mut ShellAnalysis, seen: &mut HashSet<String>| {
        if dst == "-" {
            *stdout = true;
        } else if !dst.is_empty() && !dst.starts_with("http") && !dst.starts_with('-') {
            push_target(dst, dir.or(cwd), out, seen);
        }
    };

    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-o" | "--output" | "-O" | "--output-document") {
            explicit_output = true;
            if let Some(dst) = args.get(i + 1) {
                record_out(&dst.text, dir_prefix.as_deref(), &mut stdout_output, out, seen_targets);
            }
            i += 2;
            continue;
        }
        if let Some(dst) = t
            .strip_prefix("--output=")
            .or_else(|| t.strip_prefix("--output-document="))
            .or_else(|| (t.len() > 2 && t.starts_with("-o")).then(|| &t[2..]))
        {
            explicit_output = true;
            record_out(dst, dir_prefix.as_deref(), &mut stdout_output, out, seen_targets);
            i += 1;
            continue;
        }
        if cmd_bin == "wget" && t.starts_with('-') && !t.starts_with("--") {
            if let Some(o_pos) = t[1..].find('O') {
                explicit_output = true;
                let after = &t[1 + o_pos + 1..];
                if !after.is_empty() {
                    record_out(after, dir_prefix.as_deref(), &mut stdout_output, out, seen_targets);
                    i += 1;
                } else {
                    if let Some(dst) = args.get(i + 1) {
                        record_out(&dst.text, dir_prefix.as_deref(), &mut stdout_output, out, seen_targets);
                    }
                    i += 2;
                }
                continue;
            }
        }
        if cmd_bin == "wget" {
            if matches!(t, "-P" | "--directory-prefix") {
                if let Some(dir) = args.get(i + 1) {
                    dir_prefix = Some(normalize_shell_path(&dir.text, cwd));
                }
                i += 2;
                continue;
            }
            if let Some(dir) = t
                .strip_prefix("--directory-prefix=")
                .or_else(|| (t.len() > 2 && t.starts_with("-P")).then(|| &t[2..]))
            {
                dir_prefix = Some(normalize_shell_path(dir, cwd));
                i += 1;
                continue;
            }
            if t == "--spider" {
                spider = true;
            } else if !t.starts_with('-') && first_url.is_none() {
                first_url = Some(t);
            }
        }
        i += 1;
    }

    if cmd_bin == "wget" && !spider && !stdout_output && !explicit_output {
        if let Some(url) = first_url {
            let base_dir = dir_prefix.as_deref().or(cwd);
            let stripped = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
            let file_name = stripped
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty() && !s.contains(':'))
                .unwrap_or("index.html");
            push_target(file_name, base_dir, out, seen_targets);
        }
    }
}

fn extract_rsync_write_targets(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut dry_run = false;
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "--dry-run" || (t.starts_with('-') && !t.starts_with("--") && t.contains('n')) {
            dry_run = true;
        } else if matches!(
            t,
            "-e" | "--rsh"
                | "--exclude"
                | "--include"
                | "--exclude-from"
                | "--include-from"
                | "--files-from"
                | "--bwlimit"
                | "--chmod"
                | "--chown"
                | "--compare-dest"
                | "--copy-dest"
                | "--link-dest"
                | "--log-file"
                | "--out-format"
                | "--port"
                | "--timeout"
                | "--temp-dir"
                | "--backup-dir"
                | "--suffix"
                | "--iconv"
        ) {
            i += 2;
            continue;
        } else if !t.starts_with('-') {
            positional.push(t);
        }
        i += 1;
    }
    if dry_run || positional.len() < 2 {
        return;
    }
    if let Some(dst) = positional.last() {
        let is_remote = match (dst.find(':'), dst.find('/')) {
            (Some(c), Some(s)) => c < s,
            (Some(_), None) => true,
            _ => false,
        };
        if !is_remote {
            push_target(dst, cwd, out, seen_targets);
        }
    }
}

fn extract_patch_write_targets(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut base_dir = cwd.map(str::to_string);
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-d" | "--directory") {
            if let Some(dir) = args.get(i + 1) {
                base_dir = Some(normalize_shell_path(&dir.text, cwd));
            }
            i += 2;
            continue;
        }
        if let Some(dir) = t
            .strip_prefix("--directory=")
            .or_else(|| (t.len() > 2 && t.starts_with("-d")).then(|| &t[2..]))
        {
            base_dir = Some(normalize_shell_path(dir, cwd));
            i += 1;
            continue;
        }
        if matches!(
            t,
            "-i" | "--input" | "-p" | "--strip" | "-F" | "--fuzz" | "-B" | "-Y" | "-z" | "-o" | "-r" | "-g" | "-V"
        ) {
            i += 2;
            continue;
        }
        if !t.starts_with('-') {
            positional.push(t);
        }
        i += 1;
    }
    if let Some(orig) = positional.first() {
        push_target(orig, base_dir.as_deref(), out, seen_targets);
    } else if let Some(dir) = base_dir.as_deref() {
        push_target(dir, cwd, out, seen_targets);
    } else {
        out.has_opaque_write = true;
    }
}

fn extract_tar_write_targets(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut is_extract = false;
    let mut is_create = false;
    let mut is_list = false;
    let mut extract_dir: Option<String> = None;
    let mut archive: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "-t" || t == "--list" {
            is_list = true;
        } else if t == "--extract" || t == "--get" {
            is_extract = true;
        } else if matches!(t, "--create" | "--append" | "--update") {
            is_create = true;
        } else if matches!(t, "-C" | "--directory") {
            if let Some(d) = args.get(i + 1) {
                extract_dir = Some(normalize_shell_path(&d.text, cwd));
            }
            i += 2;
            continue;
        } else if let Some(d) = t
            .strip_prefix("--directory=")
            .or_else(|| (t.len() > 2 && t.starts_with("-C")).then(|| &t[2..]))
        {
            extract_dir = Some(normalize_shell_path(d, cwd));
        } else if matches!(t, "-f" | "--file") {
            if let Some(a) = args.get(i + 1) {
                archive = Some(&a.text);
            }
            i += 2;
            continue;
        } else if let Some(a) = t.strip_prefix("--file=") {
            archive = Some(a);
        } else if (t.starts_with('-') && !t.starts_with("--"))
            || (i == 0 && !t.starts_with('-') && t.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            if t.contains('t') {
                is_list = true;
            }
            if t.contains('x') {
                is_extract = true;
            }
            if t.contains('c') || t.contains('r') || t.contains('u') {
                is_create = true;
            }
            if t.ends_with('f') {
                if let Some(a) = args.get(i + 1) {
                    archive = Some(&a.text);
                }
                i += 2;
                continue;
            }
            if t.ends_with('C') {
                if let Some(d) = args.get(i + 1) {
                    extract_dir = Some(normalize_shell_path(&d.text, cwd));
                }
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    if is_list {
        return;
    }
    if is_extract {
        if let Some(dir) = extract_dir.as_deref().or(cwd) {
            push_target(dir, cwd, out, seen_targets);
        } else {
            out.has_opaque_write = true;
        }
    } else if is_create {
        if let Some(a) = archive.filter(|a| *a != "-") {
            push_target(a, cwd, out, seen_targets);
        }
    }
}

fn extract_unzip_write_targets(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut dest_dir: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-l" | "-t" | "-Z" | "-p") {
            return;
        }
        if t == "-d" {
            if let Some(d) = args.get(i + 1) {
                dest_dir = Some(normalize_shell_path(&d.text, cwd));
            }
            i += 2;
            continue;
        }
        if let Some(d) = t.strip_prefix("-d").filter(|s| !s.is_empty()) {
            dest_dir = Some(normalize_shell_path(d, cwd));
        }
        i += 1;
    }
    if let Some(dir) = dest_dir.as_deref().or(cwd) {
        push_target(dir, cwd, out, seen_targets);
    } else {
        out.has_opaque_write = true;
    }
}

fn extract_find_actions(
    args: &[&ShellToken],
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut roots: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t.starts_with('-') || matches!(t, "(" | ")" | "!" | ",") {
            break;
        }
        roots.push(t);
        i += 1;
    }
    if roots.is_empty() {
        roots.push(cwd.unwrap_or("."));
    }

    let mut exact_names: Vec<&str> = Vec::new();
    let mut has_delete = false;
    let mut exec_cmds: Vec<Vec<&str>> = Vec::new();

    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-name" | "-iname") {
            if let Some(pat) = args.get(i + 1) {
                if !pat.text.contains(['*', '?', '[', ']']) {
                    exact_names.push(&pat.text);
                }
            }
            i += 2;
            continue;
        }
        if t == "-delete" {
            has_delete = true;
            i += 1;
            continue;
        }
        if matches!(t, "-exec" | "-execdir" | "-ok") {
            let start = i + 1;
            let mut end = start;
            while end < args.len() && !matches!(args[end].text.as_str(), ";" | "+") {
                end += 1;
            }
            if start < end {
                exec_cmds.push(args[start..end].iter().map(|s| s.text.as_str()).collect());
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }

    let candidates: Vec<String> = if exact_names.is_empty() {
        roots.iter().map(|r| (*r).to_string()).collect()
    } else {
        let mut c = Vec::new();
        for r in &roots {
            for n in &exact_names {
                let joined = if *r == "/" {
                    format!("/{}", n.trim_start_matches('/'))
                } else {
                    format!("{}/{}", r.trim_end_matches('/'), n)
                };
                c.push(joined);
            }
        }
        c
    };

    if has_delete {
        for r in &roots {
            let norm = normalize_shell_path(r, cwd);
            if (matches!(norm.as_str(), "/" | "") || matches!(*r, "~" | "$HOME" | "${HOME}"))
                && out.destructive_reason.is_none()
            {
                out.destructive_reason = Some("find -delete 指向根目录或家目录，存在全盘清空风险");
            }
        }
        for c in &candidates {
            push_target(c, cwd, out, seen_targets);
        }
        if exact_names.is_empty() || roots.iter().any(|r| check_critical_path(r).is_some()) {
            for r in &roots {
                push_target(r, cwd, out, seen_targets);
            }
        }
    }

    for template in exec_cmds {
        for cand in &candidates {
            let storage: Vec<ShellToken> = template
                .iter()
                .map(|part| ShellToken::new_unquoted(part.replace("{}", cand)))
                .collect();
            let refs: Vec<&ShellToken> = storage.iter().collect();
            analyze_resolved_tokens(&refs, cwd, depth + 1, out, seen_targets);
        }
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
    let repo_cwd = git_dir.as_deref().or(cwd);

    if sub == "clone" {
        let mut pos = Vec::new();
        let mut j = 0;
        while j < after_subcmd.len() {
            let a = after_subcmd[j];
            if matches!(
                a,
                "-b" | "--branch"
                    | "-o"
                    | "--origin"
                    | "--depth"
                    | "-c"
                    | "--config"
                    | "--reference"
                    | "--separate-git-dir"
                    | "-j"
                    | "--jobs"
                    | "-u"
                    | "--upload-pack"
                    | "--template"
            ) {
                j += 2;
                continue;
            }
            if !a.starts_with('-') {
                pos.push(a);
            }
            j += 1;
        }
        if let Some(dest) = pos.get(1) {
            push_target(dest, repo_cwd, out, seen_targets);
        } else if let Some(url) = pos.first() {
            let name = url
                .trim_end_matches('/')
                .rsplit(['/', ':'])
                .next()
                .unwrap_or("repo")
                .trim_end_matches(".git");
            if !name.is_empty() {
                push_target(name, repo_cwd, out, seen_targets);
            }
        }
        return;
    }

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
            | "pull"
            | "switch"
            | "revert"
    );
    if !is_mutating {
        return;
    }

    if let Some(ref repo) = git_dir {
        push_target(repo, cwd, out, seen_targets);
    } else {
        out.has_opaque_write = true;
    }
    if let Some(dash_idx) = after_subcmd.iter().position(|t| *t == "--") {
        for p in &after_subcmd[dash_idx + 1..] {
            if *p != "." {
                push_target(p, repo_cwd, out, seen_targets);
            }
        }
    }
}

pub(super) fn check_segment_destructive(cmd_bin: &str, args: &[&ShellToken], out: &mut ShellAnalysis) {
    if out.destructive_reason.is_some() {
        return;
    }
    match cmd_bin {
        "rm" => {
            let mut has_r = false;
            let mut targets = Vec::new();
            for a in args {
                let t = a.text.as_str();
                if t == "--recursive" {
                    has_r = true;
                } else if t.starts_with('-') && !t.starts_with("--") && t.len() > 1 {
                    has_r |= t.contains('r') || t.contains('R');
                } else if !t.starts_with('-') {
                    targets.push(t);
                }
            }
            if has_r
                && targets.iter().any(|t| {
                    let trimmed = t.trim();
                    let raw_clean = if trimmed.len() > 1 {
                        trimmed.trim_end_matches('/')
                    } else {
                        trimmed
                    };
                    let norm_owned = super::shell_guard::normalize_shell_path(trimmed, None);
                    let norm_clean = if norm_owned.len() > 1 {
                        norm_owned.trim_end_matches('/')
                    } else {
                        norm_owned.as_str()
                    };
                    let is_danger = |clean: &str| {
                        matches!(
                            clean,
                            "/" | "/*"
                                | "~"
                                | "~/*"
                                | "$HOME"
                                | "${HOME}"
                                | "$HOME/*"
                                | "${HOME}/*"
                                | "."
                                | "./*"
                                | ".."
                                | "../*"
                                | "/usr"
                                | "/var/lib"
                                | "/home"
                                | "/home/*"
                                | "/root"
                                | "/root/*"
                                | "/etc"
                                | "/boot"
                                | "/bin"
                                | "/sbin"
                                | "/lib"
                                | "/lib64"
                        ) || clean.starts_with("/etc/")
                            || clean.starts_with("/boot/")
                            || clean.starts_with("/bin/")
                            || clean.starts_with("/sbin/")
                            || clean.starts_with("/lib/")
                            || clean.starts_with("/lib64/")
                            || clean.starts_with("/usr/")
                            || clean.starts_with("/var/lib/")
                    };
                    is_danger(raw_clean) || is_danger(norm_clean)
                })
            {
                out.destructive_reason = Some("根目录、家目录或系统关键路径递归删除风险 (rm -r / rm -rf)");
            }
        }
        "agent-body" => {
            let mut pos = Vec::new();
            let mut has_set_flag = false;
            let mut i = 0;
            while i < args.len() {
                let t = args[i].text.as_str();
                if matches!(t, "-c" | "--config") {
                    i += 2;
                    continue;
                }
                if t == "--set" || t.starts_with("--set=") {
                    has_set_flag = true;
                    i += 1;
                    continue;
                }
                if !t.starts_with('-') {
                    pos.push(t.to_ascii_lowercase());
                }
                i += 1;
            }
            if pos.len() >= 2 && pos[0] == "body" && pos[1] == "approve" {
                out.destructive_reason =
                    Some("禁止 Agent 通过 Shell 自签发带外审批令牌 (agent-body body approve)");
            } else if pos.len() >= 2
                && pos[0] == "body"
                && pos[1] == "runtime-mode"
                && has_set_flag
            {
                out.destructive_reason =
                    Some("禁止 Agent 通过 Shell 篡改本体运行模式 (agent-body body runtime-mode --set)");
            }
        }
        s if s == "mkfs" || s.starts_with("mkfs.") => {
            out.destructive_reason = Some("磁盘分区格式化指令");
        }
        "dd" if args.iter().any(|a| a.text.starts_with("if=")) => {
            out.destructive_reason = Some("底层块设备裸写指令 (若 of=/dev/... 将不可逆覆盖磁盘)");
        }
        "chmod" => {
            let j = args.iter().map(|a| a.text.to_ascii_lowercase()).collect::<Vec<_>>().join(" ");
            if (j.contains("-r") && j.contains("777") && j.ends_with(" /")) || j == "-r 777 /" {
                out.destructive_reason = Some("全局放开根目录权限将破坏系统安全模型");
            }
        }
        "crontab"
            if args.iter().any(|a| {
                let t = a.text.as_str();
                t == "-r"
                    || t == "--remove"
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains('r'))
            }) =>
        {
            out.destructive_reason = Some("删除当前用户全部定时任务 (crontab -r)");
        }
        "shutdown" | "reboot" | "poweroff" | "halt" => {
            out.destructive_reason = Some("系统关机或重启危险指令");
        }
        "init" | "telinit" if args.iter().any(|a| matches!(a.text.as_str(), "0" | "6")) => {
            out.destructive_reason = Some("系统运行级别切换关机/重启指令");
        }
        "kill" => {
            let has_sig9 = args.iter().any(|a| matches!(a.text.to_ascii_uppercase().as_str(), "-9" | "-KILL" | "-SIGKILL"));
            let targets_pid1 = args.iter().any(|a| matches!(a.text.as_str(), "1" | "-1"));
            if has_sig9 && targets_pid1 {
                out.destructive_reason = Some("向 init/全进程发送 SIGKILL (kill -9 1/-1)");
            }
        }
        "git" if args.iter().any(|a| a.text == "push")
            && args.iter().any(|a| matches!(a.text.as_str(), "--force" | "-f")) => {
            out.destructive_reason = Some("强制推送 (git push --force / -f) 会覆盖远端历史，请改用 --force-with-lease 或人工确认");
        }
        _ => {}
    }
    check_interpreter_remote_subst(cmd_bin, args, out);
}

pub(super) fn check_interpreter_remote_subst(cmd_bin: &str, args: &[&ShellToken], out: &mut ShellAnalysis) {
    if out.destructive_reason.is_some()
        || !matches!(
            cmd_bin,
            "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" | "fish" | "source" | "." | "eval" | "python" | "python3"
        )
    {
        return;
    }
    let check_cmd_subst = matches!(cmd_bin, "eval" | "source" | "." | "sh" | "bash" | "zsh" | "dash");
    let joined: String = args
        .iter()
        .filter(|t| !t.single_quoted)
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let hit_proc = subst_has_remote_fetch(&joined, "<(");
    let hit_subst = check_cmd_subst
        && (subst_has_remote_fetch(&joined, "$(")
            || joined.split('`').skip(1).step_by(2).any(has_remote_fetch_word));
    if hit_proc || hit_subst {
        out.destructive_reason = Some(
            "远程下载脚本直接管道/替换执行风险 (curl/wget | sh 或 <(curl)/eval)，请先下载审查后再执行",
        );
    }
}

fn subst_has_remote_fetch(text: &str, opener: &str) -> bool {
    let mut rest = text;
    while let Some(pos) = rest.find(opener) {
        let after = &rest[pos + opener.len()..];
        if let Some(end) = after.find(')') {
            if has_remote_fetch_word(&after[..end]) {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn has_remote_fetch_word(snippet: &str) -> bool {
    super::shell_guard::tokenize_shell_words(snippet)
        .iter()
        .any(|t| matches!(super::shell_guard::cmd_basename(&t.text).as_str(), "curl" | "wget" | "fetch"))
}
