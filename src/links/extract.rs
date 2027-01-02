use anyhow::{Context, Result};
use regex::Regex;

use crate::storage::{models::LinkRecord, Storage};

const PY_STDLIB_AND_3P: &[&str] = &[
    "os", "sys", "json", "time", "re", "math", "io", "argparse", "hashlib", "collections",
    "urllib", "pathlib", "datetime", "subprocess", "logging", "sqlite3", "typing", "functools",
    "itertools", "random", "string", "shutil", "tempfile", "glob", "csv", "traceback", "threading",
    "multiprocessing", "asyncio", "socket", "http", "email", "xml", "html", "unittest",
    "dataclasses", "enum", "abc", "copy", "pprint", "textwrap", "inspect", "importlib", "warnings",
    "contextlib", "concurrent", "queue", "heapq", "bisect", "struct", "codecs", "base64", "hmac",
    "secrets", "uuid", "zlib", "gzip", "tarfile", "zipfile", "signal", "errno", "stat", "fcntl",
    "select", "ssl", "urllib3", "requests", "numpy", "pandas", "scipy", "torch", "pydantic",
    "fastapi", "uvicorn", "flask", "pytest", "yaml", "toml", "dotenv", "rich", "click", "tqdm",
    "httpx", "aiohttp", "bs4", "lxml", "playwright", "selenium", "psycopg2", "psycopg", "duckdb",
    "openai", "anthropic", "PIL", "cv2", "matplotlib", "__future__",
];

const WORKSPACE_MARKERS: &[&str] = &[
    "/work/",
    "/shared_proj/",
    "/src/",
    "/note/",
    "/shared_git/",
    "/skills/",
    "/cron/",
    "/tmp/",
];

const IGNORED_MD_SCHEMES: &[&str] = &[
    "http://",
    "https://",
    "mailto:",
    "data:",
    "file://",
    "javascript:",
    "conversation://",
    "sidecar://",
];

const SERVICE_PORT_RULES: &[(&str, &str, &str)] = &[
    ("5432", "postgresql://", "postgresql:5432"),
    ("11434", "ollama", "ollama:11434"),
    ("6379", "redis://", "redis:6379"),
];

/// 词法规范化路径（消除 `.` 与 `..`，不要求路径已存在）
pub(crate) fn normalize_lexical_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 判断路径是否为动态格式化模板、示例占位符或临时日志路径（避免产生假阳性依赖边）
pub(crate) fn is_non_static_link_target(target: &str, trailing_char: Option<char>) -> bool {
    if target.is_empty() || target.ends_with('_') || target.ends_with('-') {
        return true;
    }
    if trailing_char.is_some_and(|ch| matches!(ch, '%' | '{' | '<' | '$' | '*')) {
        return true;
    }
    let lower = target.to_lowercase();
    if target.contains("...")
        || lower.contains("/xxx")
        || lower.contains("_xxx")
        || lower.contains("placeholder")
        || target.contains("YYYY")
        || target.contains("MM-DD")
        || target.contains('{')
        || target.contains('}')
        || target.contains('<')
        || target.contains('>')
        || target.contains("%s")
        || target.contains("%d")
        || target.contains("%f")
    {
        return true;
    }
    is_ephemeral_or_log_path(target)
}

pub(crate) fn is_ephemeral_or_log_path(target: &str) -> bool {
    const TMP_PREFIXES: &[&str] = &["/tmp/", "/var/tmp/", "/private/tmp/", "/private/var/tmp/"];
    if TMP_PREFIXES.iter().any(|p| target.starts_with(p))
        || target.contains("/_scratch/")
        || target.ends_with(".log")
        || target.ends_with(".tmp")
    {
        return true;
    }
    let norm = crate::hooks::bridge_helpers::canonicalize_with_existing_ancestor(target);
    if TMP_PREFIXES.iter().any(|p| norm.starts_with(p)) {
        return true;
    }
    let allowed = crate::config::Config::load_effective_or_default().allowed_temp_roots();
    allowed.iter().any(|root| {
        let r = root.to_string_lossy().replace('\\', "/");
        let rt = r.trim_end_matches('/');
        if rt.is_empty() {
            return false;
        }
        let prefix = format!("{}/", rt);
        if target.starts_with(&prefix) || norm.starts_with(&prefix) {
            return true;
        }
        if let Ok(canon_root) = std::fs::canonicalize(root) {
            let cr = canon_root.to_string_lossy().replace('\\', "/");
            let crt = cr.trim_end_matches('/');
            return !crt.is_empty() && norm.starts_with(&format!("{}/", crt));
        }
        false
    })
}

pub(crate) fn is_pure_data_file(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".json")
        || lower.ends_with(".jsonl")
        || lower.ends_with(".csv")
        || lower.ends_with(".log")
}

/// 判断是否为显式 Markdown 文件链接 (`[text](/abs/...)`, `[text](file:///abs/...)`, 或相对路径 `[text](./foo.md)` / `(../foo.md)` / `(docs/foo.md)`)
pub(crate) fn is_explicit_markdown_link(snippet: Option<&str>) -> bool {
    snippet.is_some_and(|s| {
        s.contains("](/")
            || s.contains("](file:///")
            || s.contains("](./")
            || s.contains("](../")
            || s.contains(".md)")
            || s.contains(".md#")
    })
}

/// 判断静态抽取出的引用边是否属于测试夹具、注释、UI 占位符或 Markdown 文档示例（避免假断链自污染）
pub(crate) fn is_test_or_example_link(
    source_path: &str,
    target_path: &str,
    snippet: Option<&str>,
) -> bool {
    let in_sys_tmp = source_path.starts_with("/tmp/") || source_path.starts_with("/private/tmp/");
    if !in_sys_tmp
        && (source_path.contains("/tests/")
            || source_path.ends_with("_test.rs")
            || source_path.ends_with("_test.py"))
    {
        return true;
    }

    if let Some(snip) = snippet {
        let trimmed = snip.trim();
        let lower = trimmed.to_lowercase();
        if !in_sys_tmp
            && (trimmed.starts_with("//")
                || trimmed.starts_with("///")
                || trimmed.starts_with("//!")
                || trimmed.starts_with("* "))
        {
            return true;
        }
        if source_path.ends_with(".rs")
            && !in_sys_tmp
            && (lower.contains("placeholder=")
                || lower.contains("assert!")
                || lower.contains("assert_eq!")
                || lower.contains("assert_ne!")
                || lower.contains("expect(")
                || lower.contains("${esc(")
                || lower.contains("broken_ref")
                || lower.contains("repaired_ref")
                || lower.contains("示例")
                || lower.contains("adversarial_")
                || trimmed.starts_with("target_id:"))
        {
            return true;
        }
    }

    if source_path.ends_with(".rs")
        && !in_sys_tmp
        && (source_path.contains("/demo/") || source_path.contains("/benchmark/"))
        && !std::path::Path::new(target_path).exists()
    {
        return true;
    }

    if source_path.ends_with(".md")
        && std::path::Path::new(source_path).exists()
        && !std::path::Path::new(target_path).exists()
        && !crate::links::audit::is_explicit_markdown_link_or_bare_file(snippet)
    {
        return true;
    }

    false
}

fn effective_bases_for_asset(workspace_bases: &[String], asset_path: &str) -> Vec<String> {
    let mut bases = workspace_bases.to_vec();
    let norm = asset_path.replace('\\', "/");
    for marker in WORKSPACE_MARKERS {
        if let Some(idx) = norm.find(marker) {
            let candidate = norm[..idx].trim_end_matches('/').to_string();
            if candidate.starts_with('/') && !candidate.is_empty() && !bases.contains(&candidate) {
                bases.push(candidate);
            }
        }
    }
    bases.sort_by_key(|b| std::cmp::Reverse(b.len()));
    bases.dedup();
    bases
}

#[allow(clippy::too_many_arguments)]
fn record_link(
    storage: &Storage,
    source_id: &str,
    target_type: &str,
    target_id: String,
    relation: &str,
    confidence: f32,
    line_num: i32,
    snippet: &str,
    provenance: &str,
) {
    let link = LinkRecord {
        id: None,
        source_type: "asset".to_string(),
        source_id: source_id.to_string(),
        target_type: target_type.to_string(),
        target_id,
        relation: relation.to_string(),
        confidence,
        auto_discovered: true,
        line_number: Some(line_num),
        snippet: Some(snippet.to_string()),
        provenance: Some(provenance.to_string()),
        created_at: None,
    };
    if let Err(e) = storage.add_link(&link) {
        eprintln!(
            "[Links][WARN] 写入依赖边失败 ({} -> {}): {}",
            link.source_id, link.target_id, e
        );
    }
}

/// 轻量收集 Shell 脚本顶层简单变量赋值，支持 `SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)` 等自定位写法。
fn collect_shell_vars(asset_path: &str, content: &str) -> std::collections::HashMap<String, String> {
    let mut vars = std::collections::HashMap::new();
    let parent_dir = std::path::Path::new(asset_path)
        .parent()
        .map(|p| normalize_lexical_path(p).to_string_lossy().to_string())
        .unwrap_or_default();
    if !parent_dir.is_empty() {
        vars.insert("PWD".to_string(), parent_dir.clone());
    }
    let assign_re = Regex::new(r#"^(?:(?:export|readonly)\s+)?([A-Za-z_][A-Za-z0-9_]*)=(.*)$"#).ok();
    let Some(re) = assign_re else {
        return vars;
    };
    for raw_line in content.lines() {
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            continue;
        }
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(cap) = re.captures(line) else {
            continue;
        };
        let name = cap[1].to_string();
        let rhs_raw = cap[2].trim();
        // Strip trailing inline comment outside quotes for simple assignments
        let rhs = if (rhs_raw.starts_with('"') && rhs_raw.ends_with('"') && rhs_raw.len() >= 2)
            || (rhs_raw.starts_with('\'') && rhs_raw.ends_with('\'') && rhs_raw.len() >= 2)
        {
            rhs_raw
        } else {
            rhs_raw.split(" #").next().unwrap_or(rhs_raw).trim()
        };
        let is_single_quoted = rhs.starts_with('\'') && rhs.ends_with('\'') && rhs.len() >= 2;
        let inner = if (rhs.starts_with('"') && rhs.ends_with('"') && rhs.len() >= 2)
            || is_single_quoted
        {
            &rhs[1..rhs.len() - 1]
        } else {
            rhs
        };
        let lower_inner = inner.to_ascii_lowercase();
        if lower_inner.contains("dirname")
            && (inner.contains("BASH_SOURCE") || inner.contains("$0"))
            && !parent_dir.is_empty()
        {
            vars.insert(name, parent_dir.clone());
            continue;
        }
        if inner.contains("$(") || inner.contains('`') {
            continue;
        }
        let resolved = if is_single_quoted {
            inner.to_string()
        } else {
            expand_shell_vars(inner, &vars)
        };
        if !resolved.is_empty() && !resolved.contains('$') {
            vars.insert(name, resolved);
        }
    }
    vars
}

/// 展开字符串中的 `$VAR` 与 `${VAR}` 引用。
fn expand_shell_vars(input: &str, vars: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            if chars[i + 1] == '{' {
                if let Some(end_rel) = chars[i + 2..].iter().position(|&c| c == '}') {
                    let key: String = chars[i + 2..i + 2 + end_rel].iter().collect();
                    let var_name = key.split([':', '-', '+']).next().unwrap_or(&key);
                    if let Some(val) = vars.get(var_name) {
                        out.push_str(val);
                        i = i + 2 + end_rel + 1;
                        continue;
                    }
                }
            } else if chars[i + 1].is_ascii_alphabetic() || chars[i + 1] == '_' {
                let mut j = i + 1;
                while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let var_name: String = chars[i + 1..j].iter().collect();
                if let Some(val) = vars.get(&var_name) {
                    out.push_str(val);
                    i = j;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 自动分析脚本/代码文件内容中的跨资产引用或服务依赖 (支持精准行号、切片与多语言语法抽取)
pub(super) fn discover_links_from_script(
    storage: &Storage,
    workspace_bases: &[String],
    asset_path: &str,
    content: &str,
) -> Result<usize> {
    let _wait_guard = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::CpuLinkRegex);
    // 测试目录内的集成测试夹具（非 /tmp/ 沙盒）不纳入宿主拓扑图
    if !asset_path.starts_with("/tmp/")
        && (asset_path.contains("/tests/")
            || asset_path.ends_with("_test.rs")
            || asset_path.ends_with("_test.py"))
    {
        return Ok(0);
    }

    let mut count = 0;
    let is_rust = asset_path.ends_with(".rs");
    let is_python = asset_path.ends_with(".py");
    let is_shell = asset_path.ends_with(".sh") || asset_path.ends_with(".bash");
    let is_js = asset_path.ends_with(".js") || asset_path.ends_with(".ts");
    let is_md = asset_path.ends_with(".md");
    let is_data = is_pure_data_file(asset_path);

    let effective_bases = effective_bases_for_asset(workspace_bases, asset_path);
    let base_prefixes: Vec<String> = effective_bases
        .iter()
        .map(|b| format!("{}/", b.trim_end_matches('/')))
        .collect();
    let path_re = if effective_bases.is_empty() {
        None
    } else {
        let escaped: Vec<String> = effective_bases.iter().map(|b| regex::escape(b)).collect();
        let pattern = format!(r#"((?:{})/[a-zA-Z0-9_\-\./]+)"#, escaped.join("|"));
        Some(Regex::new(&pattern).context("编译 path_re 失败")?)
    };
    let py_import_re = Regex::new(r#"^(?:from\s+(\.+[a-zA-Z0-9_\.]*|[a-zA-Z0-9_\.]+)\s+import(?:\s+([a-zA-Z0-9_,\s\*]+))?|import\s+([a-zA-Z0-9_\.]+))"#).context("编译 py_import_re 失败")?;
    let md_link_re = Regex::new(r#"\[[^\]]*\]\(([^)\s]+)\)"#).context("编译 md_link_re 失败")?;
    let sh_source_re = Regex::new(r#"^(?:source|\.)\s+["']?([^"'\s]+)"#).context("编译 sh_source_re 失败")?;
    let sh_exec_re = Regex::new(r#"^(?:bash|sh|python3|python)\s+["']?([^"'\s]+)"#).context("编译 sh_exec_re 失败")?;
    let js_import_re = Regex::new(r#"(?:require\(|from\s+)["']([^"']+)["']"#).context("编译 js_import_re 失败")?;
    let shell_vars = if is_shell {
        collect_shell_vars(asset_path, content)
    } else {
        std::collections::HashMap::new()
    };
    let mut in_fenced_code = false;

    for (line_idx, line) in content.lines().enumerate() {
        let line_num = (line_idx + 1) as i32;
        let trimmed = line.trim();
        if is_md && (trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
            in_fenced_code = !in_fenced_code;
            continue;
        }
        if trimmed.is_empty() || (is_md && in_fenced_code) {
            continue;
        }
        // Rust 源码进入 #[cfg(test)] 单元测试块后立即停止抽取，防止测试字符串假路径污染生产拓扑
        if is_rust && trimmed.starts_with("#[cfg(test)]") {
            break;
        }

        let snippet_str = if trimmed.chars().count() > 120 {
            let s: String = trimmed.chars().take(120).collect();
            format!("{}...", s)
        } else {
            trimmed.to_string()
        };

        // 1. 语法级 Python 模块导入
        if is_python {
            if let Some(cap) = py_import_re.captures(trimmed) {
                let raw_mod = cap.get(1).or_else(|| cap.get(3)).map(|m| m.as_str()).unwrap_or("");
                let imported_sym = cap.get(2).map(|m| m.as_str().trim()).unwrap_or("");
                let top_pkg = raw_mod.split('.').next().unwrap_or("");
                let is_stdlib_or_3p = !raw_mod.starts_with('.') && PY_STDLIB_AND_3P.contains(&top_pkg);
                if !raw_mod.is_empty() && !is_stdlib_or_3p {
                    let first_sym = imported_sym
                        .split(',')
                        .next()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && *s != "*");
                    if let Some(target_id) = resolve_python_import_target_with_sym(
                        asset_path,
                        raw_mod,
                        first_sym,
                        &effective_bases,
                    ) {
                        record_link(storage, asset_path, "asset", target_id, "depends_on", 0.95, line_num, &snippet_str, "ast_import");
                        count += 1;
                    }
                }
            }
        }

        // 2. 语法级 Shell source 或外部脚本调用（含轻量顶层变量展开）
        if is_shell {
            if let Some(cap) = sh_source_re.captures(trimmed).or_else(|| sh_exec_re.captures(trimmed)) {
                let raw_target = cap[1].to_string();
                let expanded = if raw_target.contains('$') {
                    expand_shell_vars(&raw_target, &shell_vars)
                } else {
                    raw_target.clone()
                };
                let was_expanded = expanded != raw_target;
                let script_target = if !expanded.starts_with('/') && !expanded.contains('$') {
                    if let Some(parent) = std::path::Path::new(asset_path).parent() {
                        let candidate = normalize_lexical_path(&parent.join(&expanded));
                        let cand_str = candidate.to_string_lossy().to_string();
                        if candidate.exists() || base_prefixes.iter().any(|p| cand_str.starts_with(p)) {
                            cand_str
                        } else {
                            expanded
                        }
                    } else {
                        expanded
                    }
                } else {
                    normalize_lexical_path(std::path::Path::new(&expanded))
                        .to_string_lossy()
                        .to_string()
                };
                let in_workspace = base_prefixes.iter().any(|p| script_target.starts_with(p));
                if !script_target.contains('$')
                    && (in_workspace
                        || script_target.ends_with(".sh")
                        || script_target.ends_with(".py")
                        || was_expanded)
                {
                    record_link(storage, asset_path, "asset", script_target, "depends_on", 0.95, line_num, &snippet_str, "ast_import");
                    count += 1;
                }
            }
        }

        // 3. 语法级 Node.js / JS import & require
        if is_js {
            if let Some(cap) = js_import_re.captures(trimmed) {
                let js_target = cap[1].to_string();
                if base_prefixes.iter().any(|p| js_target.starts_with(p)) || js_target.starts_with('.') {
                    record_link(storage, asset_path, "asset", js_target, "depends_on", 0.9, line_num, &snippet_str, "ast_import");
                    count += 1;
                }
            }
        }

        // 4. 绝对路径正则探测，严格过滤模板截断、占位符与临时输出路径
        if let Some(ref re) = path_re {
            for m in re.find_iter(line) {
                let matched_path = m.as_str();
                let trailing_char = line[m.end()..].chars().next();
                if is_non_static_link_target(matched_path, trailing_char)
                    || is_test_or_example_link(asset_path, matched_path, Some(&snippet_str))
                    || (is_md && matched_path.ends_with('/') && !std::path::Path::new(matched_path).exists())
                {
                    continue;
                }
                if matched_path != asset_path {
                    record_link(storage, asset_path, "asset", matched_path.to_string(), "references", 0.9, line_num, &snippet_str, "path_regex");
                    count += 1;
                }
            }
        }

        // 4b. Markdown 相对文件链接
        if is_md {
            let mut stripped = String::with_capacity(line.len());
            let mut in_inline_code = false;
            for ch in line.chars() {
                if ch == '`' {
                    in_inline_code = !in_inline_code;
                } else if !in_inline_code {
                    stripped.push(ch);
                }
            }
            if let Some(parent) = std::path::Path::new(asset_path).parent() {
                for cap in md_link_re.captures_iter(&stripped) {
                    let raw_target = cap[1].trim().trim_matches(['<', '>']);
                    let low = raw_target.to_ascii_lowercase();
                    if raw_target.is_empty()
                        || raw_target.starts_with('/')
                        || raw_target.starts_with('#')
                        || raw_target.contains('{')
                        || raw_target.contains('$')
                        || raw_target.contains('<')
                        || IGNORED_MD_SCHEMES.iter().any(|p| low.starts_with(p))
                    {
                        continue;
                    }
                    let path_only = raw_target.split(['#', '?']).next().unwrap_or("").trim();
                    if path_only.is_empty() || path_only.ends_with('/') {
                        continue;
                    }
                    let joined = parent.join(path_only);
                    let resolved = std::fs::canonicalize(&joined)
                        .unwrap_or_else(|_| normalize_lexical_path(&joined));
                    let target_id = resolved.to_string_lossy().to_string();
                    if target_id != asset_path
                        && !is_test_or_example_link(asset_path, &target_id, Some(&snippet_str))
                    {
                        record_link(storage, asset_path, "asset", target_id, "references", 0.92, line_num, &snippet_str, "markdown_link");
                        count += 1;
                    }
                }
            }
        }

        // 5. 常见数据库与网络服务依赖
        let skip_port_detect = is_data
            || is_md
            || asset_path.ends_with("/links/mod.rs")
            || asset_path.ends_with("/links/extract.rs")
            || trimmed.starts_with("target_id:");
        if !skip_port_detect {
            for &(port, uri_hint, svc_id) in SERVICE_PORT_RULES {
                if line.contains(port) || line.contains(uri_hint) {
                    record_link(storage, asset_path, "service", svc_id.to_string(), "depends_on", 0.88, line_num, &snippet_str, "port_detect");
                    count += 1;
                }
            }
        }
    }

    Ok(count)
}

pub(crate) fn resolve_python_import_target_with_sym(
    asset_path: &str,
    mod_name: &str,
    imported_sym: Option<&str>,
    bases: &[String],
) -> Option<String> {
    if mod_name.starts_with('.') {
        let dot_count = mod_name.bytes().take_while(|b| *b == b'.').count();
        let rest = mod_name[dot_count..].replace('.', "/");
        let mut base = std::path::Path::new(asset_path).parent()?;
        for _ in 1..dot_count {
            base = base.parent()?;
        }
        let target_dir = if rest.is_empty() {
            base.to_path_buf()
        } else {
            base.join(&rest)
        };
        let mut cands = Vec::new();
        if !rest.is_empty() {
            cands.push(base.join(format!("{rest}.py")));
            cands.push(target_dir.join("__init__.py"));
        }
        if let Some(sym) = imported_sym {
            cands.push(target_dir.join(format!("{sym}.py")));
            cands.push(target_dir.join(sym).join("__init__.py"));
        }
        for c in &cands {
            if c.exists() {
                let resolved = std::fs::canonicalize(c).unwrap_or_else(|_| c.clone());
                return Some(resolved.to_string_lossy().to_string());
            }
        }
        return cands.first().map(|c| c.to_string_lossy().to_string());
    }
    resolve_python_import_target(asset_path, mod_name, bases)
}

pub(crate) fn resolve_python_import_target(
    asset_path: &str,
    mod_name: &str,
    bases: &[String],
) -> Option<String> {
    let mod_rel = mod_name.replace('.', "/");
    // 1. 优先沿源码路径向上查找同仓库内模块
    if let Some(parent) = std::path::Path::new(asset_path).parent() {
        for ancestor in parent.ancestors().take(6) {
            if ancestor.as_os_str().is_empty() || ancestor == std::path::Path::new("/") {
                break;
            }
            for cand in [
                ancestor.join(format!("{}.py", mod_rel)),
                ancestor.join(&mod_rel).join("__init__.py"),
            ] {
                if cand.exists() {
                    let resolved = std::fs::canonicalize(&cand).unwrap_or(cand);
                    return Some(resolved.to_string_lossy().to_string());
                }
            }
        }
    }
    if mod_name.starts_with("shared_proj") {
        for b in bases {
            for cand in [
                format!("{}/{}.py", b, mod_rel),
                format!("{}/{}", b, mod_rel),
            ] {
                if std::path::Path::new(&cand).exists() {
                    return Some(cand);
                }
            }
        }
        if let Some(first_base) = bases.first() {
            return Some(format!("{}/{}", first_base, mod_rel));
        }
    }
    // 2. 其次检查工作区 shared_proj/ 下是否存在对应模块
    for b in bases {
        for cand in [
            format!("{}/shared_proj/{}.py", b, mod_rel),
            format!("{}/shared_proj/{}", b, mod_rel),
        ] {
            if std::path::Path::new(&cand).exists() {
                return Some(cand);
            }
        }
    }
    None
}
