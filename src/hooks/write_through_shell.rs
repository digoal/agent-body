//! 确定性 Shell 写命令目标路径提取器（供同步实时 Write-Through 使用）
//!
//! 独立于 `shell_guard*.rs`（避免触碰其行数封顶门禁），安全解析常见写/改/删/移命令：
//! `>`、`>>`、`>|`、`1>`、`2>`、`&>`、`tee`、`rm`、`mv`、`cp`、`touch`、`sed -i`、`git checkout -- <path>`、`truncate`。
//! 正确处理单双引号、转义、相对路径（相对 `cwd` / `cd` 链）并过滤 `/dev/null`、`/dev/stdout`、
//! `/dev/stderr`、标志参数 `-*`、未展开变量与通配符。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::hooks::read_ledger_helpers::normalize_path;

pub(crate) fn extract_shell_command_str(args: &serde_json::Value) -> &str {
    args.get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(String),
    RedirectOut,
    Sep { updates_cwd: bool },
}

fn tokenize_shell(input: &str) -> Vec<Tok> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut has_word = false;

    let flush = |cur: &mut String, has_word: &mut bool, tokens: &mut Vec<Tok>| {
        if *has_word {
            tokens.push(Tok::Word(std::mem::take(cur)));
            *has_word = false;
        }
    };

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' => {
                flush(&mut cur, &mut has_word, &mut tokens);
                i += 1;
            }
            b'\n' | b';' => {
                flush(&mut cur, &mut has_word, &mut tokens);
                tokens.push(Tok::Sep { updates_cwd: true });
                i += 1;
            }
            b'|' => {
                flush(&mut cur, &mut has_word, &mut tokens);
                if i + 1 < len && bytes[i + 1] == b'|' {
                    tokens.push(Tok::Sep { updates_cwd: true });
                    i += 2;
                } else {
                    tokens.push(Tok::Sep { updates_cwd: false });
                    i += 1;
                }
            }
            b'&' => {
                flush(&mut cur, &mut has_word, &mut tokens);
                if i + 1 < len && bytes[i + 1] == b'&' {
                    tokens.push(Tok::Sep { updates_cwd: true });
                    i += 2;
                } else if i + 1 < len && bytes[i + 1] == b'>' {
                    i += if i + 2 < len && bytes[i + 2] == b'>' { 3 } else { 2 };
                    tokens.push(Tok::RedirectOut);
                } else {
                    tokens.push(Tok::Sep { updates_cwd: false });
                    i += 1;
                }
            }
            b'>' => {
                if has_word && (cur == "1" || cur == "2") {
                    cur.clear();
                    has_word = false;
                } else {
                    flush(&mut cur, &mut has_word, &mut tokens);
                }
                if i + 1 < len && bytes[i + 1] == b'&' {
                    i += 2;
                    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'-') {
                        i += 1;
                    }
                } else {
                    i += 1;
                    if i < len && (bytes[i] == b'>' || bytes[i] == b'|') {
                        i += 1;
                    }
                    tokens.push(Tok::RedirectOut);
                }
            }
            b'\'' => {
                has_word = true;
                i += 1;
                while i < len && bytes[i] != b'\'' {
                    let ch = input[i..].chars().next().unwrap_or(' ');
                    cur.push(ch);
                    i += ch.len_utf8();
                }
                if i < len {
                    i += 1;
                }
            }
            b'"' => {
                has_word = true;
                i += 1;
                while i < len && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < len {
                        let next = input[i + 1..].chars().next().unwrap_or(' ');
                        if matches!(next, '"' | '\\' | '$' | '`') {
                            cur.push(next);
                        } else {
                            cur.push('\\');
                            cur.push(next);
                        }
                        i += 1 + next.len_utf8();
                    } else {
                        let ch = input[i..].chars().next().unwrap_or(' ');
                        cur.push(ch);
                        i += ch.len_utf8();
                    }
                }
                if i < len {
                    i += 1;
                }
            }
            b'\\' => {
                if i + 1 < len {
                    has_word = true;
                    let next = input[i + 1..].chars().next().unwrap_or(' ');
                    cur.push(next);
                    i += 1 + next.len_utf8();
                } else {
                    i += 1;
                }
            }
            b'<' => {
                flush(&mut cur, &mut has_word, &mut tokens);
                i += 1;
                while i < len && bytes[i] == b'<' {
                    i += 1;
                }
            }
            _ => {
                has_word = true;
                let ch = input[i..].chars().next().unwrap_or(' ');
                cur.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    flush(&mut cur, &mut has_word, &mut tokens);
    tokens
}

fn is_valid_write_target_token(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() || t.starts_with('-') || t.starts_with('&') {
        return false;
    }
    if matches!(
        t,
        "/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/stdin" | "/dev/tty" | "/dev/zero"
    ) || t.starts_with("/dev/fd/")
    {
        return false;
    }
    if t.contains('$') || t.contains('`') || t.contains('*') || t.contains('?') {
        return false;
    }
    true
}

fn expand_tilde_and_normalize(raw: &str, cwd: Option<&str>) -> String {
    let expanded = if raw == "~" {
        std::env::var("HOME").unwrap_or_else(|_| raw.to_string())
    } else if let Some(rest) = raw.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            raw.to_string()
        } else {
            format!("{}/{}", home.trim_end_matches('/'), rest)
        }
    } else {
        raw.to_string()
    };
    normalize_path(&expanded, cwd)
}

fn resolve_dir_target(dest_dir: &str, src: &str, cwd: Option<&str>) -> Option<String> {
    let base = Path::new(src).file_name()?.to_str()?;
    let mut joined = PathBuf::from(expand_tilde_and_normalize(dest_dir, cwd));
    joined.push(base);
    Some(joined.to_string_lossy().into_owned())
}

fn is_env_assignment(word: &str) -> bool {
    let Some((k, _)) = word.split_once('=') else {
        return false;
    };
    !k.is_empty()
        && k.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn strip_command_prefixes(words: &[String]) -> &[String] {
    let mut i = 0usize;
    while i < words.len() {
        let w = words[i].as_str();
        if is_env_assignment(w) {
            i += 1;
            continue;
        }
        if matches!(w, "sudo" | "command" | "env") {
            i += 1;
            while i < words.len() && words[i].starts_with('-') {
                i += 1;
            }
            continue;
        }
        break;
    }
    &words[i..]
}

fn extract_positional_with_target_dir(args: &[String]) -> (Option<String>, Vec<String>) {
    let mut target_dir: Option<String> = None;
    let mut pos = Vec::new();
    let mut after_dd = false;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd && (a == "-t" || a == "--target-directory") {
            if let Some(d) = args.get(i + 1) {
                target_dir = Some(d.clone());
                i += 2;
                continue;
            }
        }
        if !after_dd {
            if let Some(d) = a.strip_prefix("--target-directory=") {
                target_dir = Some(d.to_string());
                i += 1;
                continue;
            }
            if a.starts_with('-') && a != "-" {
                i += 1;
                continue;
            }
        }
        pos.push(args[i].clone());
        i += 1;
    }
    (target_dir, pos)
}

fn extract_mv_or_cp_targets(
    args: &[String],
    include_sources: bool,
    cwd: Option<&str>,
    out: &mut Vec<String>,
) {
    let (target_dir, pos) = extract_positional_with_target_dir(args);
    if let Some(dir) = target_dir {
        for src in &pos {
            if include_sources {
                out.push(src.clone());
            }
            if let Some(dst) = resolve_dir_target(&dir, src, cwd) {
                out.push(dst);
            }
        }
        return;
    }
    if pos.len() < 2 {
        return;
    }
    let last = &pos[pos.len() - 1];
    let sources = &pos[..pos.len() - 1];
    let last_norm = expand_tilde_and_normalize(last, cwd);
    let last_is_dir = last.ends_with('/') || Path::new(&last_norm).is_dir();
    if include_sources {
        for src in sources {
            out.push(src.clone());
        }
    }
    if last_is_dir {
        for src in sources {
            if let Some(dst) = resolve_dir_target(last, src, cwd) {
                out.push(dst);
            }
        }
    } else {
        out.push(last.clone());
    }
}

fn extract_sed_inplace_targets(args: &[String], out: &mut Vec<String>) {
    let mut in_place = false;
    let mut has_expr_or_script_file = false;
    let mut pos = Vec::new();
    let mut after_dd = false;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd && a.starts_with('-') && a != "-" {
            if a == "--in-place" || a.starts_with("--in-place=") {
                in_place = true;
                i += 1;
                continue;
            }
            if a == "-e" || a == "--expression" || a == "-f" || a == "--file" {
                has_expr_or_script_file = true;
                i += 2;
                continue;
            }
            if a.starts_with("--expression=") || a.starts_with("--file=") {
                has_expr_or_script_file = true;
                i += 1;
                continue;
            }
            if a == "-i" {
                in_place = true;
                if args.get(i + 1).is_some_and(|next| next.is_empty()) {
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if a.starts_with("-i") {
                in_place = true;
                i += 1;
                continue;
            }
            if !a.starts_with("--") && a.contains('i') {
                in_place = true;
            }
            i += 1;
            continue;
        }
        pos.push(args[i].clone());
        i += 1;
    }
    if !in_place {
        return;
    }
    let files = if has_expr_or_script_file {
        &pos[..]
    } else if pos.len() >= 2 {
        &pos[1..]
    } else {
        &[]
    };
    for f in files {
        out.push(f.clone());
    }
}

fn extract_git_write_targets(
    args: &[String],
    base_cwd: Option<&str>,
    out: &mut Vec<(String, Option<String>)>,
) {
    let mut git_cwd = base_cwd.map(str::to_string);
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "-C" {
            if let Some(dir) = args.get(i + 1) {
                git_cwd = Some(expand_tilde_and_normalize(dir, git_cwd.as_deref()));
                i += 2;
                continue;
            }
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    let Some(sub) = args.get(i).map(String::as_str) else {
        return;
    };
    if sub != "checkout" && sub != "restore" {
        return;
    }
    let rest = &args[i + 1..];
    if let Some(dd_pos) = rest.iter().position(|t| t == "--") {
        for path in &rest[dd_pos + 1..] {
            out.push((path.clone(), git_cwd.clone()));
        }
    }
}

fn extract_simple_targets(args: &[String], value_flags: &[&str], out: &mut Vec<String>) {
    let mut after_dd = false;
    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd && a.starts_with('-') && a != "-" {
            if value_flags.contains(&a) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
}

/// 确定性提取 Shell 命令可能写/改/删/移的目标文件路径（已归一化且去重）
pub fn extract_shell_write_targets(command: &str, cwd: Option<&str>) -> Vec<String> {
    if command.trim().is_empty() {
        return Vec::new();
    }
    let tokens = tokenize_shell(command);
    let mut effective_cwd: Option<String> = cwd.map(str::to_string);
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    let push_target = |raw: &str,
                       base_cwd: Option<&str>,
                       seen: &mut HashSet<String>,
                       results: &mut Vec<String>| {
        if !is_valid_write_target_token(raw) {
            return;
        }
        let norm = expand_tilde_and_normalize(raw, base_cwd);
        if norm.is_empty() || !is_valid_write_target_token(&norm) {
            return;
        }
        if seen.insert(norm.clone()) {
            results.push(norm);
        }
    };

    let mut seg_words: Vec<String> = Vec::new();
    let mut seg_redirects: Vec<String> = Vec::new();
    let flush_segment = |seg_words: &mut Vec<String>,
                         seg_redirects: &mut Vec<String>,
                         effective_cwd: &mut Option<String>,
                         updates_cwd: bool,
                         seen: &mut HashSet<String>,
                         results: &mut Vec<String>| {
        for r in seg_redirects.drain(..) {
            push_target(&r, effective_cwd.as_deref(), seen, results);
        }
        let words = std::mem::take(seg_words);
        let cmd_slice = strip_command_prefixes(&words);
        let Some(cmd_raw) = cmd_slice.first() else {
            return;
        };
        let cmd_name = Path::new(cmd_raw)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(cmd_raw.as_str());
        let args = &cmd_slice[1..];

        let mut plain_targets = Vec::new();
        match cmd_name {
            "cd" if updates_cwd => {
                if let Some(dir) = args.iter().find(|a| !a.starts_with('-')) {
                    if !dir.contains('$') && !dir.contains('`') && dir != "-" {
                        *effective_cwd =
                            Some(expand_tilde_and_normalize(dir, effective_cwd.as_deref()));
                    }
                }
            }
            "tee" | "rm" => extract_simple_targets(args, &[], &mut plain_targets),
            "mv" => extract_mv_or_cp_targets(
                args,
                true,
                effective_cwd.as_deref(),
                &mut plain_targets,
            ),
            "cp" => extract_mv_or_cp_targets(
                args,
                false,
                effective_cwd.as_deref(),
                &mut plain_targets,
            ),
            "touch" => extract_simple_targets(
                args,
                &["-t", "-d", "-r", "--date", "--reference"],
                &mut plain_targets,
            ),
            "truncate" => extract_simple_targets(
                args,
                &["-s", "-r", "--size", "--reference"],
                &mut plain_targets,
            ),
            "sed" => extract_sed_inplace_targets(args, &mut plain_targets),
            "git" => {
                let mut git_targets = Vec::new();
                extract_git_write_targets(args, effective_cwd.as_deref(), &mut git_targets);
                for (path, g_cwd) in git_targets {
                    push_target(&path, g_cwd.as_deref(), seen, results);
                }
            }
            _ => {}
        }
        for t in plain_targets {
            push_target(&t, effective_cwd.as_deref(), seen, results);
        }
    };

    let mut i = 0usize;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Word(w) => {
                seg_words.push(w.clone());
                i += 1;
            }
            Tok::RedirectOut => {
                if let Some(Tok::Word(target)) = tokens.get(i + 1) {
                    seg_redirects.push(target.clone());
                    i += 2;
                } else {
                    i += 1;
                }
            }
            Tok::Sep { updates_cwd } => {
                flush_segment(
                    &mut seg_words,
                    &mut seg_redirects,
                    &mut effective_cwd,
                    *updates_cwd,
                    &mut seen,
                    &mut results,
                );
                i += 1;
            }
        }
    }
    flush_segment(
        &mut seg_words,
        &mut seg_redirects,
        &mut effective_cwd,
        true,
        &mut seen,
        &mut results,
    );
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_extract_shell_write_targets_comprehensive() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cwd = tmp.path().to_string_lossy().to_string();
        let sub = tmp.path().join("sub");
        fs::create_dir_all(&sub).expect("mkdir sub");

        let join = |rel: &str| tmp.path().join(rel).to_string_lossy().into_owned();

        assert_eq!(
            extract_shell_write_targets(
                "echo hi > a.txt && echo more >> 'b space.txt'",
                Some(&cwd)
            ),
            vec![join("a.txt"), join("b space.txt")]
        );
        assert_eq!(
            extract_shell_write_targets("cat foo | tee c.log d.log > /dev/null 2>&1", Some(&cwd)),
            vec![join("c.log"), join("d.log")]
        );
        assert_eq!(
            extract_shell_write_targets("rm -rf old.txt -- -weird", Some(&cwd)),
            vec![join("old.txt")]
        );
        assert_eq!(
            extract_shell_write_targets("mv src.txt dst.txt", Some(&cwd)),
            vec![join("src.txt"), join("dst.txt")]
        );
        assert_eq!(
            extract_shell_write_targets("cp -a src.txt copied.txt", Some(&cwd)),
            vec![join("copied.txt")]
        );
        assert_eq!(
            extract_shell_write_targets("cp src.txt sub/", Some(&cwd)),
            vec![join("sub/src.txt")]
        );
        assert_eq!(
            extract_shell_write_targets("touch -c stamp.txt && truncate -s 0 empty.log", Some(&cwd)),
            vec![join("stamp.txt"), join("empty.log")]
        );
        assert_eq!(
            extract_shell_write_targets("sed -i '' 's/a/b/g' target.rs", Some(&cwd)),
            vec![join("target.rs")]
        );
        assert_eq!(
            extract_shell_write_targets("sed -i.bak -e 's/a/b/' target2.rs", Some(&cwd)),
            vec![join("target2.rs")]
        );
        assert_eq!(
            extract_shell_write_targets("git checkout -- src/main.rs", Some(&cwd)),
            vec![join("src/main.rs")]
        );
        assert!(
            extract_shell_write_targets("git checkout main", Some(&cwd)).is_empty(),
            "切换分支不应误识别分支名为写目标"
        );
        assert_eq!(
            extract_shell_write_targets("cd sub && echo hi > nested.md", Some(&cwd)),
            vec![join("sub/nested.md")]
        );
        assert_eq!(
            extract_shell_write_targets("git -C sub restore -- restored.rs", Some(&cwd)),
            vec![join("sub/restored.rs")]
        );
        assert!(
            extract_shell_write_targets("echo hi > /dev/stdout 2>/dev/stderr", Some(&cwd))
                .is_empty()
        );
        assert!(
            extract_shell_write_targets("echo hi > $DYNAMIC_OUT *.tmp", Some(&cwd)).is_empty()
        );
    }
}
