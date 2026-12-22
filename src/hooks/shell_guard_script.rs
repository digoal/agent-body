//! Inline script (`python -c`, `node -e`, `perl -e/-pi`, `ruby -e`, `awk`) write-target
//! analyzer for [`super::shell_guard`].
//!
//! Uses lightweight lexical scanning rather than a naive substring check:
//! - Python `open(path, mode)` distinguishes read modes (`'r'`, `'rb'`, `'rt'`, omitted)
//!   from write modes (`'w'`, `'a'`, `'x'`, `'+'`, or `mode=...`), eliminating read-only false blocks.
//! - Python `pathlib.Path(path).read_text()` vs `.write_text()`/`.write_bytes()`/`.unlink()`/`.open(...)`
//!   tracks method semantics and simple `var = "..."` / `p = Path("...")` bindings.

use std::collections::{HashMap, HashSet};

use super::shell_guard::{analyze_resolved_tokens, push_target, ShellAnalysis, ShellToken};

pub(super) fn extract_inline_script_writes(
    cmd_bin: &str,
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    depth: usize,
) {
    let mut perl_in_place = false;
    let mut script_snippets: Vec<String> = Vec::new();
    let mut positional: Vec<&str> = Vec::new();
    let mut saw_inline_flag = false;

    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if cmd_bin == "perl"
            && (t == "-i"
                || t.starts_with("-i")
                || t == "--in-place"
                || (t.starts_with('-') && !t.starts_with("--") && t.contains('i')))
        {
            perl_in_place = true;
            if t.contains('e') || t.contains('E') {
                if let Some(code) = args.get(i + 1) {
                    script_snippets.push(code.text.clone());
                    saw_inline_flag = true;
                    i += 2;
                    continue;
                }
            }
        } else if matches!(t, "-c" | "-e" | "-E" | "--eval") {
            if let Some(code) = args.get(i + 1) {
                script_snippets.push(code.text.clone());
                saw_inline_flag = true;
                i += 2;
                continue;
            }
        } else if let Some(code) = t.strip_prefix("-c").or_else(|| t.strip_prefix("-e")).or_else(|| t.strip_prefix("-E")).or_else(|| t.strip_prefix("--eval=")) {
            if !code.is_empty() {
                script_snippets.push(code.to_string());
                saw_inline_flag = true;
            }
        } else if matches!(t, "-m" | "-W" | "-I" | "-r" | "--require") {
            i += 2;
            continue;
        } else if !t.starts_with('-') {
            positional.push(t);
        }
        i += 1;
    }

    if perl_in_place {
        let skip = if saw_inline_flag { 0 } else { 1 };
        for file_arg in positional.iter().skip(skip) {
            if *file_arg != "-" {
                push_target(file_arg, cwd, out, seen_targets);
            }
        }
        out.has_opaque_write = true;
    }

    for snippet in &script_snippets {
        analyze_inline_script_code(cmd_bin, snippet, cwd, out, seen_targets, depth);
    }
}

pub(super) fn extract_awk_write_targets(
    args: &[&ShellToken],
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut saw_prog_file = false;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-F" | "-v" | "--field-separator" | "--assign") {
            i += 2;
        } else if matches!(t, "-f" | "--file") {
            saw_prog_file = true;
            i += 2;
        } else if t.starts_with("-f") || t.starts_with("--file=") {
            saw_prog_file = true;
            i += 1;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            if !saw_prog_file {
                analyze_awk_program(t, cwd, out, seen_targets);
            }
            break;
        }
    }
}

pub(super) fn analyze_inline_script_code(
    cmd_bin: &str,
    code: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 3 || code.trim().is_empty() {
        return;
    }
    match cmd_bin {
        "python" | "python3" | "python2" => analyze_python_code(code, cwd, out, seen_targets, depth),
        "node" | "nodejs" | "bun" | "deno" => analyze_node_code(code, cwd, out, seen_targets, depth),
        "perl" => analyze_perl_code(code, cwd, out, seen_targets, depth),
        "ruby" => analyze_ruby_code(code, cwd, out, seen_targets, depth),
        "awk" | "gawk" | "mawk" => analyze_awk_program(code, cwd, out, seen_targets),
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenModeKind {
    ReadOnly,
    Write,
    Unknown,
}

fn parse_open_mode(args: &[&str], vars: &HashMap<String, String>) -> OpenModeKind {
    let mut pos_idx = 0usize;
    let mut mode_expr: Option<&str> = None;
    let mut kw_mode: Option<&str> = None;
    for raw in args {
        let trimmed = raw.trim();
        if let Some((k, v)) = split_top_level_kwarg(trimmed) {
            if k == "mode" {
                kw_mode = Some(v);
            }
        } else {
            if pos_idx == 1 {
                mode_expr = Some(trimmed);
            }
            pos_idx += 1;
        }
    }
    match kw_mode.or(mode_expr) {
        None => OpenModeKind::ReadOnly,
        Some(expr) => match resolve_str_expr(expr, vars) {
            Some(mode) if mode.contains('w') || mode.contains('a') || mode.contains('x') || mode.contains('+') => {
                OpenModeKind::Write
            }
            Some(_) => OpenModeKind::ReadOnly,
            None => OpenModeKind::Unknown,
        },
    }
}

fn scan_call_arg_indices(
    code: &str,
    rules: &[(&str, &[usize], bool)],
    vars: &HashMap<String, String>,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    for &(func, indices, allow_dot) in rules {
        for idx in find_call_sites(code, func, allow_dot, false) {
            if let Some(inner) = extract_paren_body(&code[idx + func.len()..]) {
                out.has_opaque_write = true;
                let args = split_top_level_args(inner);
                for &ai in indices {
                    if let Some(p) = args.get(ai).and_then(|a| resolve_str_expr(a, vars)) {
                        push_target(&p, cwd, out, seen_targets);
                    }
                }
            }
        }
    }
}

fn scan_nested_shell_calls(
    code: &str,
    funcs: &[(&str, bool)],
    vars: &HashMap<String, String>,
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    for &(func, allow_dot) in funcs {
        for idx in find_call_sites(code, func, allow_dot, false) {
            if let Some(inner) = extract_paren_body(&code[idx + func.len()..]) {
                let args = split_top_level_args(inner);
                if let Some(cmd_str) = args.first().and_then(|a| resolve_str_expr(a, vars)) {
                    super::shell_guard::analyze_shell_snippet(&cmd_str, cwd, depth + 1, out, seen_targets);
                }
            }
        }
    }
}

fn analyze_python_code(
    code: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    depth: usize,
) {
    let (str_vars, path_vars) = collect_vars(code);

    for idx in find_call_sites(code, "open", false, false) {
        if let Some(inner) = extract_paren_body(&code[idx + 4..]) {
            let args = split_top_level_args(inner);
            if parse_open_mode(&args, &str_vars) != OpenModeKind::ReadOnly {
                out.has_opaque_write = true;
                if let Some(p) = args.first().and_then(|a| resolve_str_expr(a, &str_vars)) {
                    push_target(&p, cwd, out, seen_targets);
                }
            } else if let Some(p) = args.first().and_then(|a| resolve_str_expr(a, &str_vars)) {
                super::shell_guard::check_credential_read_target(&p, cwd, out);
            }
        }
    }

    for idx in find_call_sites(code, "Path", true, false) {
        if let Some((inner, tail)) = extract_paren_body_with_tail(&code[idx + 4..]) {
            let target = split_top_level_args(inner)
                .first()
                .and_then(|a| resolve_str_expr(a, &str_vars));
            if let Some((method, m_inner)) = parse_chained_method(tail) {
                handle_path_method(target.as_deref(), &method, m_inner, &str_vars, cwd, out, seen_targets);
            }
        }
    }

    for (var_name, path_val) in &path_vars {
        for idx in find_call_sites(code, var_name, false, true) {
            if let Some((method, m_inner)) = parse_chained_method(&code[idx + var_name.len()..]) {
                handle_path_method(Some(path_val), &method, m_inner, &str_vars, cwd, out, seen_targets);
            }
        }
    }

    const PY_MUTATIONS: &[(&str, &[usize], bool)] = &[
        ("os.remove", &[0], false),
        ("os.unlink", &[0], false),
        ("os.rmdir", &[0], false),
        ("os.rename", &[0, 1], false),
        ("os.replace", &[0, 1], false),
        ("shutil.rmtree", &[0], false),
        ("shutil.move", &[0, 1], false),
        ("shutil.copy", &[1], false),
        ("shutil.copyfile", &[1], false),
        ("shutil.copy2", &[1], false),
    ];
    scan_call_arg_indices(code, PY_MUTATIONS, &str_vars, cwd, out, seen_targets);
    scan_nested_shell_calls(
        code,
        &[
            ("os.system", false),
            ("subprocess.run", false),
            ("subprocess.call", false),
            ("subprocess.Popen", false),
        ],
        &str_vars,
        cwd,
        depth,
        out,
        seen_targets,
    );
}

fn handle_path_method(
    path: Option<&str>,
    method: &str,
    method_inner: &str,
    vars: &HashMap<String, String>,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    match method {
        "open" => {
            let mut open_args = vec![""];
            open_args.extend(split_top_level_args(method_inner));
            if parse_open_mode(&open_args, vars) != OpenModeKind::ReadOnly {
                out.has_opaque_write = true;
                if let Some(p) = path {
                    push_target(p, cwd, out, seen_targets);
                }
            } else if let Some(p) = path {
                super::shell_guard::check_credential_read_target(p, cwd, out);
            }
        }
        "read_text" | "read_bytes" => {
            if let Some(p) = path {
                super::shell_guard::check_credential_read_target(p, cwd, out);
            }
        }
        "rename" | "replace" => {
            out.has_opaque_write = true;
            if let Some(p) = path {
                push_target(p, cwd, out, seen_targets);
            }
            if let Some(dst) = split_top_level_args(method_inner)
                .first()
                .and_then(|a| resolve_str_expr(a, vars))
            {
                push_target(&dst, cwd, out, seen_targets);
            }
        }
        "write_text" | "write_bytes" | "unlink" | "rmdir" | "touch" | "mkdir" | "chmod"
        | "symlink_to" | "hardlink_to" => {
            out.has_opaque_write = true;
            if let Some(p) = path {
                push_target(p, cwd, out, seen_targets);
            }
        }
        _ => {}
    }
}

fn analyze_node_code(
    code: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    depth: usize,
) {
    let (str_vars, _) = collect_vars(code);
    const NODE_MUTATIONS: &[(&str, &[usize], bool)] = &[
        ("writeFileSync", &[0], true),
        ("writeFile", &[0], true),
        ("appendFileSync", &[0], true),
        ("appendFile", &[0], true),
        ("unlinkSync", &[0], true),
        ("unlink", &[0], true),
        ("rmSync", &[0], true),
        ("rmdirSync", &[0], true),
        ("renameSync", &[0, 1], true),
        ("copyFileSync", &[1], true),
    ];
    scan_call_arg_indices(code, NODE_MUTATIONS, &str_vars, cwd, out, seen_targets);
    scan_nested_shell_calls(
        code,
        &[("execSync", true), ("exec", true)],
        &str_vars,
        cwd,
        depth,
        out,
        seen_targets,
    );
}

fn analyze_perl_code(
    code: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    depth: usize,
) {
    for stmt in split_outside_quotes(code, ";\n") {
        let trimmed = stmt.trim();
        if let Some(rest) = strip_keyword_call(trimmed, "open") {
            let parts = split_top_level_args(rest);
            if parts.len() >= 3 {
                let mode = unquote_literal(parts[1]).unwrap_or_default();
                if mode.starts_with('>') || mode.contains("+>") || mode.contains("+<") {
                    out.has_opaque_write = true;
                    if let Some(p) = unquote_literal(parts[2]) {
                        push_target(&p, cwd, out, seen_targets);
                    }
                }
            } else if parts.len() == 2 {
                if let Some(spec) = unquote_literal(parts[1]) {
                    if let Some(path) = spec.strip_prefix(">>").or_else(|| spec.strip_prefix('>')) {
                        let clean = path.trim();
                        if !clean.is_empty() {
                            out.has_opaque_write = true;
                            push_target(clean, cwd, out, seen_targets);
                        }
                    }
                }
            }
        } else if let Some(rest) = strip_keyword_call(trimmed, "unlink") {
            out.has_opaque_write = true;
            for part in split_top_level_args(rest) {
                if let Some(p) = unquote_literal(part) {
                    push_target(&p, cwd, out, seen_targets);
                }
            }
        } else if let Some(rest) = strip_keyword_call(trimmed, "system") {
            let parts = split_top_level_args(rest);
            if parts.len() == 1 {
                if let Some(cmd_str) = unquote_literal(parts[0]) {
                    super::shell_guard::analyze_shell_snippet(&cmd_str, cwd, depth + 1, out, seen_targets);
                }
            }
        }
    }
}

fn analyze_ruby_code(
    code: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
    depth: usize,
) {
    let (str_vars, _) = collect_vars(code);
    for (func, needs_mode) in [
        ("File.write", false),
        ("File.open", true),
        ("File.delete", false),
        ("File.unlink", false),
        ("FileUtils.rm_rf", false),
        ("FileUtils.rm_f", false),
        ("FileUtils.rm", false),
    ] {
        for idx in find_call_sites(code, func, true, false) {
            if let Some(inner) = extract_paren_body(&code[idx + func.len()..]) {
                let args = split_top_level_args(inner);
                let is_write = !needs_mode || parse_open_mode(&args, &str_vars) != OpenModeKind::ReadOnly;
                if is_write {
                    out.has_opaque_write = true;
                    if let Some(p) = args.first().and_then(|a| resolve_str_expr(a, &str_vars)) {
                        push_target(&p, cwd, out, seen_targets);
                    }
                }
            }
        }
    }
    scan_nested_shell_calls(code, &[("system", false)], &str_vars, cwd, depth, out, seen_targets);
}

fn analyze_awk_program(
    prog: &str,
    cwd: Option<&str>,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let (str_vars, _) = collect_vars(prog);
    for stmt in split_outside_quotes(prog, ";\n{}") {
        let lower = stmt.to_ascii_lowercase();
        if !contains_word(&lower, "print") && !contains_word(&lower, "printf") {
            continue;
        }
        if let Some(target_expr) = find_awk_redirect_target(stmt) {
            out.has_opaque_write = true;
            if let Some(p) = resolve_str_expr(target_expr.trim(), &str_vars) {
                push_target(&p, cwd, out, seen_targets);
            }
        }
    }
}

fn collect_vars(code: &str) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut str_vars = HashMap::new();
    let mut path_vars = HashMap::new();
    for stmt in split_outside_quotes(code, ";\n{}") {
        let trimmed = stmt.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((lhs, rhs)) = split_simple_assignment(trimmed) {
            if let Some(lit) = unquote_literal(rhs) {
                str_vars.insert(lhs.to_string(), lit);
            } else if let Some(inner) = rhs.strip_prefix("Path").and_then(extract_paren_body) {
                if let Some(p) = split_top_level_args(inner)
                    .first()
                    .and_then(|a| resolve_str_expr(a, &str_vars))
                {
                    path_vars.insert(lhs.to_string(), p);
                }
            }
        }
    }
    (str_vars, path_vars)
}

fn advance_quote(bytes: &[u8], i: usize, quote: &mut Option<u8>, esc: &mut bool) -> bool {
    let b = bytes[i];
    if *esc {
        *esc = false;
        return true;
    }
    if let Some(q) = *quote {
        if b == b'\\' {
            *esc = true;
        } else if b == q {
            *quote = None;
        }
        return true;
    }
    if b == b'"' || b == b'\'' {
        *quote = Some(b);
        return true;
    }
    false
}

fn split_outside_quotes<'a>(s: &'a str, seps: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let (mut quote, mut esc) = (None, false);
    for i in 0..bytes.len() {
        if !advance_quote(bytes, i, &mut quote, &mut esc) && seps.as_bytes().contains(&bytes[i]) {
            out.push(&s[start..i]);
            start = i + 1;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn find_awk_redirect_target(stmt: &str) -> Option<&str> {
    let bytes = stmt.as_bytes();
    let (mut quote, mut esc) = (None, false);
    let mut i = 0usize;
    while i < bytes.len() {
        if !advance_quote(bytes, i, &mut quote, &mut esc) && bytes[i] == b'>' {
            if bytes.get(i + 1) == Some(&b'=') {
                i += 2;
                continue;
            }
            let skip = if bytes.get(i + 1) == Some(&b'>') { 2 } else { 1 };
            let candidate = stmt[i + skip..].trim();
            if !candidate.is_empty() {
                return Some(candidate);
            }
        }
        i += 1;
    }
    None
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let mut off = 0usize;
    while let Some(pos) = haystack[off..].find(word) {
        let start = off + pos;
        let end = start + word.len();
        let before_ok = !haystack[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_ok = !haystack[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if before_ok && after_ok {
            return true;
        }
        off = end;
    }
    false
}

fn find_call_sites(
    code: &str,
    name: &str,
    allow_dot_prefix: bool,
    allow_method_dot: bool,
) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = code.as_bytes();
    let nlen = name.len();
    let (mut quote, mut esc) = (None, false);
    let mut i = 0usize;
    while i < bytes.len() {
        if advance_quote(bytes, i, &mut quote, &mut esc) {
            i += 1;
            continue;
        }
        if bytes[i] == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + nlen < bytes.len() && code.is_char_boundary(i) && code[i..].starts_with(name) {
            let before_ok = i == 0 || {
                let p = bytes[i - 1];
                if p == b'.' { allow_dot_prefix } else { !(p.is_ascii_alphanumeric() || p == b'_') }
            };
            if before_ok {
                let mut k = i + nlen;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if bytes.get(k).is_some_and(|b| *b == b'(' || (allow_method_dot && *b == b'.')) {
                    hits.push(i);
                }
            }
        }
        i += 1;
    }
    hits
}

fn extract_paren_body(s: &str) -> Option<&str> {
    extract_paren_body_with_tail(s).map(|(inner, _)| inner)
}

fn extract_paren_body_with_tail(s: &str) -> Option<(&str, &str)> {
    let rest = s.trim_start();
    if !rest.starts_with('(') {
        return None;
    }
    let bytes = rest.as_bytes();
    let (mut depth, mut quote, mut esc) = (0usize, None, false);
    for i in 0..bytes.len() {
        if advance_quote(bytes, i, &mut quote, &mut esc) {
            continue;
        }
        if bytes[i] == b'(' {
            depth += 1;
        } else if bytes[i] == b')' {
            depth -= 1;
            if depth == 0 {
                return Some((&rest[1..i], &rest[i + 1..]));
            }
        }
    }
    None
}

fn parse_chained_method(tail: &str) -> Option<(String, &str)> {
    let after_dot = tail.trim_start().strip_prefix('.')?.trim_start();
    let len = after_dot
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if len == 0 {
        return None;
    }
    let inner = extract_paren_body(&after_dot[len..])?;
    Some((after_dot[..len].to_string(), inner))
}

fn split_top_level_args(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let (mut start, mut depth, mut quote, mut esc) = (0usize, 0usize, None, false);
    for i in 0..bytes.len() {
        if advance_quote(bytes, i, &mut quote, &mut esc) {
            continue;
        }
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                let part = s[start..i].trim();
                if !part.is_empty() {
                    out.push(part);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn split_top_level_kwarg(expr: &str) -> Option<(&str, &str)> {
    let bytes = expr.as_bytes();
    let (mut depth, mut quote, mut esc) = (0usize, None, false);
    for i in 0..bytes.len() {
        if advance_quote(bytes, i, &mut quote, &mut esc) {
            continue;
        }
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'=' if depth == 0 => {
                if bytes.get(i + 1) == Some(&b'=') {
                    return None;
                }
                let k = expr[..i].trim();
                if !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
                    return Some((k, expr[i + 1..].trim()));
                }
                return None;
            }
            _ => {}
        }
    }
    None
}

fn split_simple_assignment(stmt: &str) -> Option<(&str, &str)> {
    let eq = stmt.find('=')?;
    if stmt[eq + 1..].starts_with('=') {
        return None;
    }
    let lhs = stmt[..eq].trim();
    if lhs.is_empty() || !lhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    Some((lhs, stmt[eq + 1..].trim()))
}

fn unquote_literal(expr: &str) -> Option<String> {
    let e = expr.trim();
    let e = e.strip_prefix('r').filter(|s| s.starts_with('\'') || s.starts_with('"')).unwrap_or(e);
    if e.len() >= 2 {
        let (first, last) = (e.as_bytes()[0], e.as_bytes()[e.len() - 1]);
        if (first == b'\'' || first == b'"') && last == first {
            return Some(e[1..e.len() - 1].to_string());
        }
    }
    None
}

fn resolve_str_expr(expr: &str, vars: &HashMap<String, String>) -> Option<String> {
    let e = expr.trim();
    if let Some(lit) = unquote_literal(e) {
        return Some(lit);
    }
    if e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return vars.get(e).cloned();
    }
    None
}

fn strip_keyword_call<'a>(stmt: &'a str, kw: &str) -> Option<&'a str> {
    let rest = stmt.strip_prefix(kw)?;
    let trimmed = rest.trim_start();
    if trimmed.starts_with('(') {
        return extract_paren_body(trimmed);
    }
    rest.chars().next().is_some_and(|c| c.is_ascii_whitespace()).then_some(trimmed)
}

/// Returns true only when `python` / `python3` executes stdin (`python3`, `python3 -`, `python3 -u -`).
pub(super) fn is_python_stdin_exec(args: &[ShellToken]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "-" { return true; }
        if matches!(t, "-c" | "-m" | "-V" | "--version" | "-h" | "--help") || t.starts_with("-c") || t.starts_with("-m") {
            return false;
        }
        i += if matches!(t, "-W" | "-X" | "--check-hash-based-pycs") { 2 } else if t.starts_with('-') { 1 } else { return false };
    }
    true
}

pub(super) fn collect_piped_items(cmd_bin: &str, args: &[&ShellToken]) -> Vec<String> {
    let mut items = Vec::new();
    match cmd_bin {
        "echo" => {
            let mut skipping_flags = true;
            for a in args {
                let t = a.text.as_str();
                if skipping_flags
                    && t.starts_with('-')
                    && t.len() > 1
                    && t[1..].bytes().all(|b| matches!(b, b'n' | b'e' | b'E'))
                {
                    continue;
                }
                skipping_flags = false;
                items.extend(t.split_whitespace().map(str::to_string));
            }
        }
        "printf" if args.len() >= 2 => {
            for a in &args[1..] {
                items.extend(a.text.split_whitespace().map(str::to_string));
            }
        }
        _ => {}
    }
    items
}

pub(super) fn dispatch_xargs(
    args: &[&ShellToken],
    piped_items: &[String],
    cwd: Option<&str>,
    depth: usize,
    out: &mut ShellAnalysis,
    seen_targets: &mut HashSet<String>,
) {
    let mut replace_str: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if t == "-I" {
            replace_str = args.get(i + 1).map(|s| s.text.as_str());
            i += 2;
        } else if let Some(r) = t.strip_prefix("-I").filter(|s| !s.is_empty()) {
            replace_str = Some(r);
            i += 1;
        } else if let Some(r) = t.strip_prefix("--replace=") {
            replace_str = Some(r);
            i += 1;
        } else if t == "--replace" {
            replace_str = Some("{}");
            i += 1;
        } else if matches!(
            t,
            "-n" | "-L" | "-P" | "-s" | "-a" | "-d" | "-E" | "-e"
                | "--max-args" | "--max-lines" | "--max-procs" | "--max-chars"
                | "--arg-file" | "--delimiter" | "--eof"
        ) {
            i += 2;
        } else if t.starts_with('-') {
            i += 1;
        } else {
            break;
        }
    }

    let inner_template: Vec<&str> = if i < args.len() {
        args[i..].iter().map(|s| s.text.as_str()).collect()
    } else {
        vec!["echo"]
    };
    let run_tokens = |storage: Vec<ShellToken>, out: &mut ShellAnalysis, seen: &mut HashSet<String>| {
        let refs: Vec<&ShellToken> = storage.iter().collect();
        analyze_resolved_tokens(&refs, cwd, depth + 1, out, seen);
    };

    if piped_items.is_empty() {
        run_tokens(inner_template.iter().map(|s| ShellToken::new_unquoted((*s).to_string())).collect(), out, seen_targets);
    } else if let Some(repl) = replace_str {
        for item in piped_items {
            run_tokens(inner_template.iter().map(|s| ShellToken::new_unquoted(s.replace(repl, item))).collect(), out, seen_targets);
        }
    } else {
        let mut storage: Vec<ShellToken> = inner_template.iter().map(|s| ShellToken::new_unquoted((*s).to_string())).collect();
        storage.extend(piped_items.iter().cloned().map(ShellToken::new_unquoted));
        run_tokens(storage, out, seen_targets);
    }
}

#[cfg(test)]
mod tests {
    use super::super::shell_guard::{analyze_shell_command, check_critical_path};
    use super::*;

    fn analyze_py(code: &str) -> ShellAnalysis {
        let mut out = ShellAnalysis::default();
        let mut seen = HashSet::new();
        analyze_inline_script_code("python3", code, Some("/tmp/ws"), &mut out, &mut seen, 0);
        out
    }

    #[test]
    fn test_python_open_read_only_vs_write() {
        for ro in [
            "open('/etc/passwd').read()",
            "open('data.txt', 'r').read()",
            "open('data.txt', 'rb').read()",
            "open('data.txt', mode='rt').read()",
            "import json; json.load(open('cfg.json'))",
            "from pathlib import Path; Path('notes.md').read_text()",
            "from pathlib import Path; Path('cfg.json').open('r').read()",
        ] {
            let a = analyze_py(ro);
            assert!(
                a.write_targets.is_empty() && !a.has_opaque_write,
                "expected read-only for `{ro}`, got {:?}",
                a
            );
        }

        let w1 = analyze_py("open('/etc/passwd', 'w').write('x')");
        assert!(w1.write_targets.iter().any(|p| p == "/etc/passwd"));
        assert!(check_critical_path("/etc/passwd").is_some());

        let w2 = analyze_py("open('out.txt', 'a').write('x')");
        assert!(w2.write_targets.iter().any(|p| p == "/tmp/ws/out.txt"));

        let w3 = analyze_py("p = '/tmp/ws/v.txt'; open(p, mode='r+').write('x')");
        assert!(w3.write_targets.iter().any(|p| p == "/tmp/ws/v.txt"));

        let w4 = analyze_py("from pathlib import Path; p = Path('p.txt'); p.write_text('hi')");
        assert!(w4.write_targets.iter().any(|p| p == "/tmp/ws/p.txt"));

        let w5 = analyze_py("from pathlib import Path; Path('q.bin').write_bytes(b'1')");
        assert!(w5.write_targets.iter().any(|p| p == "/tmp/ws/q.bin"));
    }

    #[test]
    fn test_awk_and_perl_inline_writes() {
        let awk_res = analyze_shell_command(r#"awk 'BEGIN{print "x" > "/etc/passwd"}'"#, None);
        assert!(awk_res.write_targets.iter().any(|p| p == "/etc/passwd"));
        assert!(!awk_res.critical_path_hits.is_empty());

        let perl_res = analyze_shell_command("perl -pi -e s/a/b/ /etc/hosts", None);
        assert!(perl_res.write_targets.iter().any(|p| p == "/etc/hosts"));
        assert!(!perl_res.critical_path_hits.is_empty());
    }
}
