//! 命令语义语法蒸馏画像 (`distill_profiles`)
//!
//! 面向高频研发 CLI 输出的纯函数确定性折叠：
//! - `rg`/`grep` 搜索路径提取（修复 Rust `::` 空段误判为行号的 bug）与 `codegraph explore` 保真摘要；
//! - `git status` 建议噪音剥离、冲突行 100% 保留与二级目录聚类折叠；
//! - `git log` 多行 commit 块折叠为单行 `<sha7> [<date>] <author>: <subject>`；
//! - `pytest` / `jest` / `vitest` / `go test` 噪音与通过进度折叠；
//! - 编译器/Linter 告警按规则码 (`dead_code` / `TS6133` / `clippy::...` / ruff/eslint) 聚类计数。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::hooks::distill::DistillKind;

/// 从 `path:line:...` 风格搜索命中行安全提取文件路径。
///
/// 严格拒绝 Rust `::` 路径（防止 `rest.split(':').next()` 为空串导致空迭代器全真误判）、
/// 缩进源码行、制表符行号源码行（如 `123\tlet _wait = crate::...`）与 Markdown 结构行。
pub(crate) fn extract_search_hit_path(line: &str) -> Option<&str> {
    if line.is_empty() {
        return None;
    }
    if line.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let trimmed = line.trim_end();
    if trimmed.starts_with('#')
        || trimmed.starts_with("```")
        || trimmed.starts_with("**")
        || trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
    {
        return None;
    }
    let (path, rest) = trimmed.split_once(':')?;
    if path.is_empty() || path.ends_with(':') || rest.starts_with(':') {
        return None;
    }
    if path.contains("::")
        || path.chars().any(|c| {
            c.is_whitespace() || matches!(c, '\t' | '=' | '(' | ')' | '{' | '}' | ';' | '<' | '>')
        })
    {
        return None;
    }
    // 要求看起来像真实路径（含 `/` 或含 `.ext` 扩展名）
    let looks_like_path = path.contains('/')
        || path
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext.len() <= 16);
    if !looks_like_path {
        return None;
    }
    let first_seg = rest.split(':').next().unwrap_or("");
    if first_seg.is_empty() || !first_seg.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(path)
}

/// 识别并保真摘要化 `codegraph explore` 输出：
/// 保留标题、`Blast radius` 条目、精简关系与每个源码文件头及关键首行，避免触发误报 Top5。
pub(crate) fn try_distill_codegraph_explore(lines: &[&str], max_lines: usize) -> Option<Vec<String>> {
    let is_codegraph = lines
        .iter()
        .take(5)
        .any(|l| l.trim_start().starts_with("**Exploration:"))
        || (lines.iter().any(|l| l.contains("**Blast radius"))
            && lines.iter().any(|l| l.contains("**Source Code**")));
    if !is_codegraph {
        return None;
    }

    let cap = max_lines.max(16);
    let mut out: Vec<String> = Vec::with_capacity(cap);
    let mut in_relationships = false;
    let mut rel_folded = 0usize;
    let mut in_source = false;
    let mut src_folded = 0usize;
    let mut file_preview_left = 0usize;

    for raw_line in lines {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("**Relationships**") {
            in_relationships = true;
            in_source = false;
            if out.len() < cap.saturating_sub(2) {
                out.push((*raw_line).to_string());
            }
            continue;
        }
        if trimmed.starts_with("**Source Code**") {
            if rel_folded > 0 && out.len() < cap.saturating_sub(1) {
                out.push(format!("... [折叠 {} 行 Relationships 详情]", rel_folded));
                rel_folded = 0;
            }
            in_relationships = false;
            in_source = true;
            if out.len() < cap.saturating_sub(2) {
                out.push((*raw_line).to_string());
            }
            continue;
        }

        if in_relationships {
            if trimmed.starts_with("**") && !trimmed.starts_with("**calls") && !trimmed.starts_with("**references") {
                if out.len() < cap.saturating_sub(2) {
                    out.push((*raw_line).to_string());
                }
            } else if !trimmed.is_empty() {
                rel_folded += 1;
            }
            continue;
        }

        if in_source {
            let is_file_header = trimmed.starts_with("**`") && trimmed.contains("`**");
            if is_file_header {
                if out.len() < cap.saturating_sub(2) {
                    out.push((*raw_line).to_string());
                    file_preview_left = 3;
                } else {
                    src_folded += 1;
                }
            } else if file_preview_left > 0 && !trimmed.is_empty() && !trimmed.starts_with("```") {
                if out.len() < cap.saturating_sub(2) {
                    out.push((*raw_line).to_string());
                    file_preview_left -= 1;
                } else {
                    src_folded += 1;
                }
            } else if !trimmed.is_empty() {
                src_folded += 1;
            }
            continue;
        }

        // 保留 Exploration 标题与 Blast radius 区块
        if out.len() < cap.saturating_sub(2) {
            out.push((*raw_line).to_string());
        } else {
            src_folded += 1;
        }
    }

    if rel_folded > 0 && out.len() < cap {
        out.push(format!("... [折叠 {} 行 Relationships 详情]", rel_folded));
    }
    if src_folded > 0 {
        out.push(format!("... [codegraph explore: 折叠 {} 行源码与细节]", src_folded));
    }
    Some(out)
}

/// 识别并压缩长 `git status`（常规与 porcelain 格式）。
/// 剥离提示样板，100% 保留分支/领先落后头与所有冲突行，对其余条目按二级目录聚类折叠。
pub(crate) fn try_distill_git_status(lines: &[&str], max_lines: usize) -> Option<Vec<String>> {
    if lines.iter().any(|l| l.starts_with("diff --git ")) {
        return None;
    }

    let has_long_header = lines.iter().take(6).any(|l| {
        let t = l.trim();
        t.starts_with("On branch ")
            || t.starts_with("HEAD detached at ")
            || t.starts_with("Not currently on any branch")
    });
    let has_long_section = lines.iter().any(|l| {
        let t = l.trim();
        t.starts_with("Changes not staged for commit:")
            || t.starts_with("Changes to be committed:")
            || t.starts_with("Untracked files:")
            || t.starts_with("Unmerged paths:")
    });

    let non_empty: Vec<&str> = lines.iter().copied().filter(|l| !l.trim().is_empty()).collect();
    if non_empty.is_empty() {
        return None;
    }
    let porcelain_hits = non_empty.iter().filter(|l| parse_porcelain_entry(l).is_some()).count();
    let is_porcelain = porcelain_hits >= 4 && porcelain_hits * 4 >= non_empty.len() * 3;
    if !(has_long_header && has_long_section) && !is_porcelain {
        return None;
    }

    let mut headers: Vec<String> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();
    let mut entries: Vec<(String, String, String)> = Vec::new(); // (status_tag, path, raw_line)
    let mut section = "";

    for raw in lines {
        let t = raw.trim();
        if t.is_empty() || is_git_advice_line(t) {
            continue;
        }
        if is_porcelain {
            if let Some((status, path)) = parse_porcelain_entry(raw) {
                if is_porcelain_conflict(status) {
                    conflicts.push((*raw).to_string());
                } else {
                    entries.push((status.trim().to_string(), path.to_string(), (*raw).to_string()));
                }
            } else if t.starts_with("## ") {
                headers.push((*raw).to_string());
            }
            continue;
        }
        if t.starts_with("On branch ")
            || t.starts_with("HEAD detached at ")
            || t.starts_with("Your branch is ")
            || t.starts_with("All conflicts fixed")
            || t.starts_with("You have unmerged paths")
        {
            headers.push((*raw).to_string());
            continue;
        }
        if t.starts_with("Unmerged paths:") {
            section = "conflict";
            headers.push((*raw).to_string());
            continue;
        }
        if t.starts_with("Changes to be committed:") {
            section = "staged";
            continue;
        }
        if t.starts_with("Changes not staged for commit:") {
            section = "modified";
            continue;
        }
        if t.starts_with("Untracked files:") {
            section = "untracked";
            continue;
        }
        if is_long_conflict_line(t) || section == "conflict" {
            conflicts.push((*raw).to_string());
            continue;
        }
        if let Some((tag, path)) = parse_long_status_entry(t, section) {
            entries.push((tag, path, (*raw).to_string()));
        }
    }

    let mut out: Vec<String> = Vec::new();
    out.extend(headers);
    out.extend(conflicts);

    let sample_cap = (max_lines / 2).clamp(10, 25);
    let kept_n = entries.len().min(sample_cap);
    for (_, _, raw_line) in entries.iter().take(kept_n) {
        out.push(raw_line.clone());
    }

    let remaining = &entries[kept_n..];
    if !remaining.is_empty() {
        let mut dir_counts: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
        for (tag, path, _) in remaining {
            let bucket = dir_cluster_key(path);
            let slot = dir_counts.entry(bucket).or_insert_with(|| (0, BTreeMap::new()));
            slot.0 += 1;
            *slot.1.entry(tag.clone()).or_insert(0) += 1;
        }
        let mut ranked: Vec<(String, usize, BTreeMap<String, usize>)> = dir_counts
            .into_iter()
            .map(|(k, (total, tags))| (k, total, tags))
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let parts: Vec<String> = ranked
            .into_iter()
            .take(8)
            .map(|(dir, cnt, tags)| {
                let tag_desc = tags
                    .into_iter()
                    .map(|(t, n)| format!("{}:{}", t, n))
                    .collect::<Vec<_>>()
                    .join("/");
                format!("{} ({} [{}])", dir, cnt, tag_desc)
            })
            .collect();
        out.push(format!(
            "... [按目录聚类折叠 {} 项变更: {}]",
            remaining.len(),
            parts.join(", ")
        ));
    }

    Some(out)
}

fn is_git_advice_line(t: &str) -> bool {
    t.starts_with("(use \"git add")
        || t.starts_with("(use \"git restore")
        || t.starts_with("(use \"git checkout")
        || t.starts_with("(use \"git rm")
        || t.starts_with("(use \"git merge")
        || t.starts_with("(use \"git push")
        || t.starts_with("(fix conflicts")
        || t.starts_with("no changes added to commit")
}

fn is_porcelain_conflict(status: &str) -> bool {
    matches!(status, "UU" | "AA" | "DD" | "AU" | "UA" | "DU" | "UD")
}

fn is_long_conflict_line(t: &str) -> bool {
    t.starts_with("both modified:")
        || t.starts_with("both added:")
        || t.starts_with("both deleted:")
        || t.starts_with("deleted by us:")
        || t.starts_with("deleted by them:")
        || t.starts_with("added by us:")
        || t.starts_with("added by them:")
}

fn parse_porcelain_entry(raw: &str) -> Option<(&str, &str)> {
    let bytes = raw.as_bytes();
    if bytes.len() < 4 || bytes[2] != b' ' {
        return None;
    }
    let valid_flag = |b: u8| matches!(b, b' ' | b'M' | b'A' | b'D' | b'R' | b'C' | b'U' | b'T' | b'?');
    if !valid_flag(bytes[0]) || !valid_flag(bytes[1]) || (bytes[0] == b' ' && bytes[1] == b' ') {
        return None;
    }
    let path = raw[3..].trim();
    if path.is_empty() {
        return None;
    }
    let clean_path = path.rsplit(" -> ").next().unwrap_or(path).trim();
    Some((&raw[..2], clean_path))
}

fn parse_long_status_entry(t: &str, section: &str) -> Option<(String, String)> {
    for (prefix, tag) in [
        ("modified:", "M"),
        ("new file:", "A"),
        ("deleted:", "D"),
        ("renamed:", "R"),
        ("copied:", "C"),
        ("typechange:", "T"),
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            let p = rest.trim().rsplit(" -> ").next().unwrap_or(rest.trim());
            return Some((tag.to_string(), p.to_string()));
        }
    }
    if section == "untracked" && !t.starts_with('(') {
        return Some(("??".to_string(), t.to_string()));
    }
    None
}

fn dir_cluster_key(path: &str) -> String {
    let norm = path.trim_matches('"').replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    match parts.len() {
        0 => ".".to_string(),
        1 => "./*".to_string(),
        2 => format!("{}/*", parts[0]),
        _ => format!("{}/{}/*", parts[0], parts[1]),
    }
}

/// 识别并折叠多行 `git log`（无 `diff --git ` 补丁）为单行提交摘要。
pub(crate) fn try_distill_git_log(lines: &[&str], max_lines: usize) -> Option<Vec<String>> {
    if lines.iter().any(|l| l.starts_with("diff --git ")) {
        return None;
    }
    let commit_count = lines.iter().filter(|l| is_git_commit_header(l)).count();
    if commit_count < 3 {
        return None;
    }

    let mut entries: Vec<String> = Vec::with_capacity(commit_count);
    let mut cur_sha = String::new();
    let mut cur_author = String::new();
    let mut cur_date = String::new();
    let mut cur_subject = String::new();
    let mut saw_blank_after_meta = false;

    let flush = |entries: &mut Vec<String>,
                 sha: &mut String,
                 author: &mut String,
                 date: &mut String,
                 subject: &mut String| {
        if sha.is_empty() {
            return;
        }
        let sha7: String = sha.chars().take(7).collect();
        let subj = if subject.is_empty() {
            "(no subject)".to_string()
        } else {
            subject.chars().take(100).collect()
        };
        if !date.is_empty() && !author.is_empty() {
            entries.push(format!("{} [{}] {}: {}", sha7, date, author, subj));
        } else if !author.is_empty() {
            entries.push(format!("{} {}: {}", sha7, author, subj));
        } else {
            entries.push(format!("{} {}", sha7, subj));
        }
        sha.clear();
        author.clear();
        date.clear();
        subject.clear();
    };

    for raw in lines {
        let t = raw.trim();
        if is_git_commit_header(raw) {
            flush(&mut entries, &mut cur_sha, &mut cur_author, &mut cur_date, &mut cur_subject);
            cur_sha = t
                .strip_prefix("commit ")
                .unwrap_or("")
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string();
            saw_blank_after_meta = false;
            continue;
        }
        if cur_sha.is_empty() {
            continue;
        }
        if let Some(rest) = raw.strip_prefix("Author:") {
            let a = rest.trim();
            cur_author = a.split('<').next().unwrap_or(a).trim().to_string();
            continue;
        }
        if let Some(rest) = raw.strip_prefix("Date:") {
            cur_date = shorten_git_date(rest.trim());
            continue;
        }
        if raw.starts_with("Merge:") {
            continue;
        }
        if t.is_empty() {
            saw_blank_after_meta = true;
            continue;
        }
        if saw_blank_after_meta && cur_subject.is_empty() {
            cur_subject = t.to_string();
        }
    }
    flush(&mut entries, &mut cur_sha, &mut cur_author, &mut cur_date, &mut cur_subject);

    let keep_cap = max_lines.saturating_sub(2).max(3);
    let mut out: Vec<String> = entries.iter().take(keep_cap).cloned().collect();
    if entries.len() > keep_cap {
        out.push(format!("... [折叠其余 {} 条历史提交]", entries.len() - keep_cap));
    }
    Some(out)
}

fn is_git_commit_header(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("commit ") else {
        return false;
    };
    let sha = rest.split_whitespace().next().unwrap_or("");
    sha.len() >= 7 && sha.chars().all(|c| c.is_ascii_hexdigit())
}

fn shorten_git_date(raw: &str) -> String {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() >= 5 && parts[4].chars().all(|c| c.is_ascii_digit()) {
        // 如 "Sat Dec 26 16:52:00 2026 +0800" -> "2026 Dec 26"
        return format!("{} {} {}", parts[4], parts[1], parts[2]);
    }
    parts.into_iter().take(3).collect::<Vec<_>>().join(" ")
}

/// 识别多测试框架（pytest / jest / vitest / go test）可折叠噪音行
pub(crate) fn is_runner_boilerplate_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("collecting ...")
        || t.starts_with("platform ")
        || t.starts_with("rootdir:")
        || t.starts_with("plugins:")
        || t.starts_with("cachedir:")
        || t.starts_with("configfile:")
        || (t.starts_with("?   ") && t.contains("[no test files]"))
}

/// 识别多测试框架（pytest 点进度 / jest / vitest / go test）单行通过项
pub(crate) fn is_runner_passing_line(line: &str) -> bool {
    let t = line.trim();
    if t.starts_with("ok\t") || t.starts_with("ok  ") {
        return true;
    }
    // pytest 点进度行：例如 `tests/test_a.py ....s.. [ 42%]`
    if let (Some(open_idx), Some(close_idx)) = (t.rfind('['), t.rfind("%]")) {
        if open_idx < close_idx && t.ends_with("%]") {
            let head = t[..open_idx].trim();
            if let Some((path, dots)) = head.rsplit_once(' ') {
                if (path.contains(".py") || path.contains("test"))
                    && !dots.is_empty()
                    && dots
                        .chars()
                        .all(|c| matches!(c, '.' | 's' | 'x' | 'X' | 'w'))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// 补充 pytest / jest / vitest / go test 失败锚点（绝不折叠）
pub(crate) fn is_runner_failure_anchor(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("--- FAIL:")
        || t.starts_with("● ")
        || t.starts_with("E   ")
        || t.starts_with("AssertionError")
        || t.starts_with("FAIL\t")
        || t.starts_with("FAIL ")
        || t.contains("short test summary info")
}

/// 补充多框架汇总行
pub(crate) fn is_runner_summary_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("FAIL\t")
        || t.contains("short test summary info")
        || t.starts_with("Snapshots:")
        || t.starts_with("Time:")
        || (t.starts_with("collected ") && t.contains(" item"))
}

/// 提取编译器/Linter 告警规则码（Rust `#[warn(code)]` / `warning[code]` / TS `TS\d{4}` / 括号规则码）
pub(crate) fn extract_diagnostic_rule_code(line: &str) -> Option<String> {
    let t = line.trim();
    let lower = t.to_ascii_lowercase();
    let is_warn = lower.starts_with("warning")
        || lower.contains(" warning ")
        || lower.contains(" warning:")
        || t.contains("#[warn(")
        || t.contains("TS")
        || lower.contains("eslint");
    if !is_warn {
        return None;
    }

    if let Some(pos) = t.find("#[warn(") {
        let rest = &t[pos + 7..];
        let code: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        if !code.is_empty() {
            return Some(code);
        }
    }
    if let Some(pos) = t.find("warning[") {
        let rest = &t[pos + 8..];
        if let Some(end) = rest.find(']') {
            let code = rest[..end].trim();
            if !code.is_empty() && code.len() <= 32 {
                return Some(code.to_string());
            }
        }
    }
    if let Some(pos) = t.find(" TS") {
        let rest = &t[pos + 3..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() == 4 {
            return Some(format!("TS{}", digits));
        }
    }
    if let Some(start) = t.rfind('(') {
        if let Some(end_rel) = t[start..].find(')') {
            let inside = t[start + 1..start + end_rel].trim();
            if inside.len() >= 3
                && inside.len() <= 40
                && inside
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | ':' | '@'))
                && (inside.contains('-') || inside.contains('_') || inside.contains('/'))
            {
                return Some(inside.to_string());
            }
        }
    }
    // 末尾 eslint/ruff 风格规则码，如 `src/a.ts:12:5 warning Unused var no-unused-vars`
    if let Some(last) = t.split_whitespace().last() {
        let clean = last.trim_matches(|c: char| matches!(c, '`' | '[' | ']' | ','));
        let is_ruff = clean.len() >= 2
            && clean.len() <= 6
            && clean.as_bytes()[0].is_ascii_uppercase()
            && clean[1..].chars().all(|c| c.is_ascii_digit());
        let is_eslint = clean.contains('-')
            && clean.len() >= 5
            && clean.len() <= 40
            && clean
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '/'));
        if is_ruff || is_eslint {
            return Some(clean.to_string());
        }
    }
    None
}

/// 按规则码对重复告警行做聚类折叠：每个规则码最多保留前 2 条真实位置与文本，
/// 其余折叠为一条计数汇总；当 `exit_code != 0` 时对所有错误行与失败锚点 100% 透传。
pub(crate) fn cluster_repeated_diagnostics(lines: &[String], exit_code: i32) -> Vec<String> {
    let mut seen_counts: HashMap<String, usize> = HashMap::new();
    let mut folded_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());

    for line in lines {
        let lower = line.trim().to_ascii_lowercase();
        let is_error = exit_code != 0
            && (lower.starts_with("error")
                || lower.contains("error[")
                || line.contains("FAILED")
                || line.contains("panicked at")
                || is_runner_failure_anchor(line));
        if is_error {
            out.push(line.clone());
            continue;
        }
        if let Some(code) = extract_diagnostic_rule_code(line) {
            let count = seen_counts.entry(code.clone()).or_insert(0);
            *count += 1;
            if *count <= 2 {
                out.push(line.clone());
            } else {
                *folded_counts.entry(code).or_insert(0) += 1;
            }
            continue;
        }
        out.push(line.clone());
    }

    if !folded_counts.is_empty() {
        let total: usize = folded_counts.values().sum();
        let mut ranked: Vec<(String, usize)> = folded_counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let summary: Vec<String> = ranked
            .into_iter()
            .take(8)
            .map(|(code, n)| format!("{} (x{})", code, n))
            .collect();
        out.push(format!(
            "... [按规则聚类折叠 {} 条重复告警: {}]",
            total,
            summary.join(", ")
        ));
    }

    out
}

fn is_codegraph_explore_output(lines: &[&str]) -> bool {
    lines
        .iter()
        .take(5)
        .any(|l| l.trim_start().starts_with("**Exploration:"))
        || (lines.iter().any(|l| l.contains("**Blast radius"))
            && lines.iter().any(|l| l.contains("**Source Code**")))
}

fn is_git_status_output(lines: &[&str]) -> bool {
    if lines.iter().any(|l| l.starts_with("diff --git ")) {
        return false;
    }
    let has_long_header = lines.iter().take(6).any(|l| {
        let t = l.trim();
        t.starts_with("On branch ")
            || t.starts_with("HEAD detached at ")
            || t.starts_with("Not currently on any branch")
    });
    let has_long_section = lines.iter().any(|l| {
        let t = l.trim();
        t.starts_with("Changes not staged for commit:")
            || t.starts_with("Changes to be committed:")
            || t.starts_with("Untracked files:")
            || t.starts_with("Unmerged paths:")
    });
    if has_long_header && has_long_section {
        return true;
    }
    let non_empty: Vec<&str> = lines.iter().copied().filter(|l| !l.trim().is_empty()).collect();
    if non_empty.is_empty() {
        return false;
    }
    let porcelain_hits = non_empty.iter().filter(|l| parse_porcelain_entry(l).is_some()).count();
    porcelain_hits >= 4 && porcelain_hits * 4 >= non_empty.len() * 3
}

fn is_git_log_output(lines: &[&str]) -> bool {
    if lines.iter().any(|l| l.starts_with("diff --git ")) {
        return false;
    }
    lines.iter().filter(|l| is_git_commit_header(l)).count() >= 3
}

fn is_adaptive_build_noise_line(line: &str) -> bool {
    let t = line.trim_start();
    let trimmed = t.trim_end();
    t.starts_with("Compiling ")
        || t.starts_with("Downloading ")
        || t.starts_with("Downloaded ")
        || t.starts_with("Fetching ")
        || t.starts_with("Updating ")
        || t.starts_with("Checking ")
        || t.starts_with("Blocking waiting ")
        || t.starts_with("Locking ")
        || t.starts_with("Fresh ")
        || ((trimmed.starts_with("test ") || trimmed.starts_with("test_"))
            && trimmed.ends_with("... ok"))
        || trimmed.starts_with("--- PASS:")
        || trimmed.starts_with("PASS ")
        || trimmed.ends_with(" PASSED")
        || is_runner_boilerplate_line(line)
        || is_runner_passing_line(line)
        || extract_diagnostic_rule_code(line).is_some()
}

/// 中等窗口（`20..=max_lines` 行且 `900..=max_bytes` 字节）自适应语义蒸馏激活判断。
///
/// - `BuildTest`：当高噪行（编译进度、通过用例、runner 样板或重复规则告警）>= 10 且占比 >= 35% 时，
///   保留原始 `max_lines` 上限仅做无损语义折叠与规则聚类（零非噪行截断）。
/// - `GitDiff`：仅针对 `git status` / `git log` 开启中等窗口折叠，绝不碰中小型原始代码 diff 补丁。
/// - `SearchList`：跳过 `codegraph explore`，仅在 `>= 45` 行且单/少文件高度聚集时开启折叠。
/// - 其余非结构化类型直接返回 `None`。
pub(crate) fn adaptive_effective_max_lines(
    kind: DistillKind,
    lines: &[&str],
    cleaned_len: usize,
    max_lines: usize,
) -> Option<usize> {
    if lines.len() < 20 || cleaned_len < 900 {
        return None;
    }
    match kind {
        DistillKind::BuildTest => {
            let noise_hits = lines
                .iter()
                .filter(|l| is_adaptive_build_noise_line(l))
                .count();
            if noise_hits >= 10 && noise_hits.saturating_mul(100) >= lines.len().saturating_mul(35) {
                Some(max_lines)
            } else {
                None
            }
        }
        DistillKind::GitDiff => {
            if is_git_status_output(lines) || is_git_log_output(lines) {
                Some((lines.len() / 2).clamp(20, max_lines))
            } else {
                None
            }
        }
        DistillKind::SearchList => {
            if is_codegraph_explore_output(lines) || lines.len() < 45 {
                return None;
            }
            let mut hit_count = 0usize;
            let mut unique_files: HashSet<&str> = HashSet::new();
            for l in lines {
                if let Some(p) = extract_search_hit_path(l) {
                    hit_count += 1;
                    unique_files.insert(p);
                }
            }
            let uf = unique_files.len();
            if hit_count.saturating_mul(100) >= lines.len().saturating_mul(70)
                && uf > 0
                && hit_count >= uf.saturating_mul(6)
            {
                Some((lines.len() / 2).clamp(24, max_lines))
            } else {
                None
            }
        }
        DistillKind::HttpFetch | DistillKind::Generic | DistillKind::Auto => None,
    }
}

/// 自适应中等窗口 ROI 门槛：净省须明显跑赢 ~160 B 蒸馏尾标开销，杜绝低收益/负收益截断。
pub(crate) fn meets_adaptive_distill_roi(
    cleaned_len: usize,
    raw_lines: usize,
    out_bytes: usize,
    out_lines: usize,
) -> bool {
    cleaned_len.saturating_sub(out_bytes) >= 320
        && out_bytes.saturating_mul(100) <= cleaned_len.saturating_mul(78)
        && raw_lines.saturating_sub(out_lines) >= 8
}

/// 判断日志行是否包含高危故障锚点（供 `auto`/`generic` 在 `exit_code == 0` 时也触发保真蒸馏）
pub(crate) fn has_critical_log_anchor(lines: &[&str]) -> bool {
    const MARKERS: [&str; 8] = [
        "[FATAL]",
        "FATAL:",
        "PANIC",
        "panicked at",
        "Segmentation fault",
        "CRITICAL",
        "ERROR:",
        "Out of memory",
    ];
    lines
        .iter()
        .any(|line| MARKERS.iter().any(|m| line.contains(m)))
}

fn utf8_prefix_at_line(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = 0usize;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if next > max_bytes {
            break;
        }
        end = next;
    }
    if let Some(nl) = text[..end].rfind('\n') {
        if nl > end / 2 {
            return &text[..nl];
        }
    }
    &text[..end]
}

fn utf8_suffix_at_line(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    if start > 0 && text.as_bytes().get(start - 1) != Some(&b'\n') {
        if let Some(rel_nl) = text[start..].find('\n') {
            let candidate = start + rel_nl + 1;
            if candidate < text.len() {
                start = candidate;
            }
        }
    }
    &text[start..]
}

/// 保锚点 UTF-8 字节截断：确保 `[FATAL]` / `PANIC` / `ERROR:` 等关键故障行不会在首尾字节裁剪时被静默丢弃
pub(crate) fn cap_bytes_preserving_anchors(
    distilled: &str,
    max_bytes: usize,
    is_anchor: fn(&str) -> bool,
) -> String {
    if distilled.len() <= max_bytes {
        return distilled.to_string();
    }
    let tail_sep = "\n... [省略] ...\n";
    let anchor_sep = "\n... [保留高危故障锚点] ...\n";

    // 先收集去重后的候选锚点（预算上限为 max_bytes * 2 / 5）
    let anchor_budget = max_bytes.saturating_mul(2) / 5;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut anchors: Vec<&str> = Vec::new();
    let mut used_anchor_bytes = 0usize;
    for line in distilled.lines() {
        let t = line.trim();
        if t.is_empty() || !is_anchor(line) || !seen.insert(line) {
            continue;
        }
        let add_len = if anchors.is_empty() {
            line.len()
        } else {
            line.len() + 1
        };
        if used_anchor_bytes + add_len > anchor_budget {
            if anchors.is_empty() && line.len() <= anchor_budget {
                anchors.push(line);
                used_anchor_bytes = line.len();
            }
            continue;
        }
        anchors.push(line);
        used_anchor_bytes += add_len;
    }

    // 若无锚点或预算连分隔符都不足，退回普通首尾截断
    if max_bytes <= tail_sep.len() + 32 {
        return utf8_prefix_at_line(distilled, max_bytes).to_string();
    }
    let avail_no_anchor = max_bytes - tail_sep.len();
    let h0_budget = (avail_no_anchor * 55) / 100;
    let t0_budget = avail_no_anchor.saturating_sub(h0_budget);
    let h0 = utf8_prefix_at_line(distilled, h0_budget);
    let t0 = utf8_suffix_at_line(distilled, t0_budget);
    let missing: Vec<&str> = anchors
        .iter()
        .copied()
        .filter(|a| !h0.lines().any(|l| l == *a) && !t0.lines().any(|l| l == *a))
        .collect();
    if missing.is_empty() {
        let combined = format!("{h0}{tail_sep}{t0}");
        return if combined.len() <= max_bytes {
            combined
        } else {
            utf8_prefix_at_line(&combined, max_bytes).to_string()
        };
    }

    let overhead = anchor_sep.len() + tail_sep.len();
    if max_bytes <= overhead + 16 {
        return utf8_prefix_at_line(distilled, max_bytes).to_string();
    }
    let anchors_block = missing.join("\n");
    let capped_anchors = if anchors_block.len() > anchor_budget {
        utf8_prefix_at_line(&anchors_block, anchor_budget)
    } else {
        anchors_block.as_str()
    };
    let rem = max_bytes.saturating_sub(capped_anchors.len() + overhead);
    let head_budget = (rem * 55) / 100;
    let tail_budget = rem.saturating_sub(head_budget);
    let head = utf8_prefix_at_line(distilled, head_budget);
    let tail = utf8_suffix_at_line(distilled, tail_budget);
    let combined = format!("{head}{anchor_sep}{capped_anchors}{tail_sep}{tail}");
    if combined.len() <= max_bytes {
        combined
    } else {
        utf8_prefix_at_line(&combined, max_bytes).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_search_hit_path_rejects_rust_double_colon() {
        assert_eq!(
            extract_search_hit_path("123\t    let _wait = crate::body::WaitEventGuard::enter();"),
            None
        );
        assert_eq!(
            extract_search_hit_path("let x = foo::bar::baz();"),
            None
        );
        assert_eq!(
            extract_search_hit_path("src/hooks/distill.rs:42:pub fn distill_output("),
            Some("src/hooks/distill.rs")
        );
        assert_eq!(
            extract_search_hit_path("distill.rs:10:hit"),
            Some("distill.rs")
        );
        assert_eq!(extract_search_hit_path("src/main.rs::not_line"), None);
    }

    #[test]
    fn test_git_status_clusters_directories_and_preserves_conflicts() {
        let mut lines = vec![
            "On branch main",
            "Your branch is ahead of 'origin/main' by 1 commit.",
            "Unmerged paths:",
            "  (use \"git add <file>...\" to mark resolution)",
            "\tboth modified:   src/hooks/distill.rs",
            "Changes not staged for commit:",
            "  (use \"git add <file>...\" to update what will be committed)",
        ];
        let owned: Vec<String> = (0..40)
            .map(|i| format!("\tmodified:   src/hooks/mod_{:02}.rs", i))
            .chain((0..15).map(|i| format!("\tmodified:   docs/manual/page_{:02}.md", i)))
            .collect();
        for s in &owned {
            lines.push(s.as_str());
        }
        let out = try_distill_git_status(&lines, 30).expect("should match git status");
        let joined = out.join("\n");
        assert!(joined.contains("On branch main"));
        assert!(joined.contains("both modified:   src/hooks/distill.rs"));
        assert!(!joined.contains("use \"git add"));
        assert!(joined.contains("按目录聚类折叠"), "{}", joined);
        assert!(joined.contains("src/hooks/*"), "{}", joined);
    }

    #[test]
    fn test_git_log_folds_multiline_commits() {
        let raw = "\
commit 1111111abcdef000000000000000000000000000
Author: Alice <alice@example.com>
Date:   Sat Dec 26 10:00:00 2026 +0800

    feat: first change

commit 2222222abcdef000000000000000000000000000
Author: Bob <bob@example.com>
Date:   Sat Dec 26 11:00:00 2026 +0800

    fix: second change

commit 3333333abcdef000000000000000000000000000
Author: Carol <carol@example.com>
Date:   Sat Dec 26 12:00:00 2026 +0800

    docs: third change

commit 4444444abcdef000000000000000000000000000
Author: Dave <dave@example.com>
Date:   Sat Dec 26 13:00:00 2026 +0800

    chore: fourth change
";
        let lines: Vec<&str> = raw.lines().collect();
        let out = try_distill_git_log(&lines, 5).expect("should match git log");
        assert_eq!(out[0], "1111111 [2026 Dec 26] Alice: feat: first change");
        assert_eq!(out[1], "2222222 [2026 Dec 26] Bob: fix: second change");
        assert_eq!(out[2], "3333333 [2026 Dec 26] Carol: docs: third change");
        assert!(out[3].contains("折叠其余 1 条历史提交"));
    }

    #[test]
    fn test_codegraph_explore_profile_avoids_rg_top5() {
        let mut lines = vec![
            "**Exploration: DistillOutput**",
            "",
            "**Blast radius — what depends on these**",
            "- `distill_output` (src/hooks/distill.rs:211) — 3 callers",
            "**Relationships**",
            "- a -> b",
            "- c -> d",
            "- e -> f",
            "**Source Code**",
            "**`src/hooks/distill.rs`**",
        ];
        let body: Vec<String> = (0..50)
            .map(|i| format!("{}\t    let _wait = crate::body::WaitEventGuard::enter();", i))
            .collect();
        for s in &body {
            lines.push(s.as_str());
        }
        let out = try_distill_codegraph_explore(&lines, 20).expect("should match codegraph");
        let joined = out.join("\n");
        assert!(joined.contains("**Exploration: DistillOutput**"));
        assert!(joined.contains("Blast radius"));
        assert!(joined.contains("codegraph explore: 折叠"));
        assert!(!joined.contains("高频文件 Top5"));
    }

    #[test]
    fn test_cluster_repeated_diagnostics_keeps_first_two_and_preserves_errors() {
        let mut lines: Vec<String> = (0..6)
            .map(|i| format!("src/a.ts({i},1): warning TS6133: 'x{i}' is declared but never read."))
            .collect();
        lines.push("error[E0308]: mismatched types".to_string());
        lines.push("warning: unused var #[warn(dead_code)]".to_string());
        lines.push("warning: unused fn #[warn(dead_code)]".to_string());
        lines.push("warning: unused struct #[warn(dead_code)]".to_string());

        let clustered = cluster_repeated_diagnostics(&lines, 1);
        let joined = clustered.join("\n");
        assert!(joined.contains("error[E0308]: mismatched types"));
        assert!(joined.contains("TS6133 (x4)"), "{}", joined);
        assert!(joined.contains("dead_code (x1)"), "{}", joined);
        assert_eq!(
            clustered.iter().filter(|l| l.contains("TS6133:")).count(),
            2
        );
    }

    #[test]
    fn test_runner_helpers_pytest_go_jest() {
        assert!(is_runner_boilerplate_line("collecting ... collected 42 items"));
        assert!(is_runner_boilerplate_line("?   github.com/org/pkg\t[no test files]"));
        assert!(is_runner_passing_line("tests/test_app.py ....s.. [ 42%]"));
        assert!(is_runner_passing_line("ok  \tgithub.com/org/pkg\t0.123s"));
        assert!(is_runner_failure_anchor("--- FAIL: TestFoo (0.01s)"));
        assert!(is_runner_failure_anchor("E   AssertionError: 1 != 2"));
        assert!(is_runner_failure_anchor("● suite › case"));
    }

    #[test]
    fn test_adaptive_build_test_medium_window_folds_noise_and_keeps_failure() {
        use crate::hooks::distill::distill_output;

        let mut lines = Vec::new();
        for i in 0..55 {
            lines.push(format!("test module::tests::passing_case_{:02} ... ok", i));
        }
        lines.push("test module::tests::broken_case ... FAILED".to_string());
        lines.push("thread 'broken_case' panicked at src/lib.rs:99:5:".to_string());
        lines.push("assertion `left == right` failed".to_string());
        lines.push("test result: FAILED. 55 passed; 1 failed".to_string());
        let raw = lines.join("\n");
        assert!(raw.lines().count() <= 120 && raw.len() <= 6144);

        let res = distill_output(&raw, DistillKind::BuildTest, 101, 120, 6144);
        assert!(res.distilled, "medium-window noisy cargo test must activate adaptive distill");
        assert!(res.out_bytes * 2 < res.raw_bytes, "expected >50% compression: {} -> {}", res.raw_bytes, res.out_bytes);
        assert!(res.text.contains("broken_case ... FAILED"));
        assert!(res.text.contains("panicked at src/lib.rs:99:5:"));
        assert!(res.text.contains("assertion `left == right` failed"));
    }

    #[test]
    fn test_adaptive_git_status_vs_git_diff_patch() {
        use crate::hooks::distill::distill_output;

        // 1. Medium dirty git status -> SHOULD activate adaptive distill
        let mut status_lines = vec![
            "On branch main".to_string(),
            "Changes not staged for commit:".to_string(),
            "  (use \"git add <file>...\" to update what will be committed)".to_string(),
        ];
        for i in 0..55 {
            status_lines.push(format!("\tmodified:   src/hooks/worker_module_{:02}.rs", i));
        }
        let status_raw = status_lines.join("\n");
        assert!(status_raw.lines().count() <= 120 && status_raw.len() <= 6144);
        let status_res = distill_output(&status_raw, DistillKind::GitDiff, 0, 120, 6144);
        assert!(status_res.distilled, "medium git status must compress adaptively");
        assert!(status_res.text.contains("On branch main"));
        assert!(status_res.text.contains("按目录聚类折叠"));

        // 2. Medium raw git diff patch -> MUST stay 100% lossless (distilled=false)
        let mut diff_lines = vec![
            "diff --git a/src/foo.rs b/src/foo.rs".to_string(),
            "--- a/src/foo.rs".to_string(),
            "+++ b/src/foo.rs".to_string(),
        ];
        for i in 0..50 {
            diff_lines.push(format!("+let meaningful_value_{i} = compute({i});"));
        }
        let diff_raw = diff_lines.join("\n");
        let diff_res = distill_output(&diff_raw, DistillKind::GitDiff, 0, 120, 6144);
        assert!(!diff_res.distilled, "medium raw git diff patch must remain untouched");
    }

    #[test]
    fn test_adaptive_roi_guard_skips_dense_medium_outputs() {
        use crate::hooks::distill::distill_output;

        let generic_raw = (0..50)
            .map(|i| format!("unique domain telemetry record #{i}: latency={}ms status=active", i * 7))
            .collect::<Vec<_>>()
            .join("\n");
        let gen_res = distill_output(&generic_raw, DistillKind::Generic, 0, 120, 6144);
        assert!(!gen_res.distilled);

        let build_dense_raw = (0..40)
            .map(|i| format!("warning: domain invariant check detail line #{i} requires review"))
            .collect::<Vec<_>>()
            .join("\n");
        let build_res = distill_output(&build_dense_raw, DistillKind::BuildTest, 0, 120, 6144);
        assert!(!build_res.distilled);
    }
}
