//! 确定性命令输出流式蒸馏引擎 (`OutputDistiller`)
//!
//! 为 `agent-body distill` 及 `TokenGuardEngine` 复合命令包装提供零 LLM 调用、
//! 100% 退出码保真与无损落盘可追溯的输出压缩能力。

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

const DEFAULT_MAX_LOG_FILES: usize = 200;

/// 解析用于 Hook 改写的 `agent-body` 可执行文件路径，优先环境变量，其次当前 `agent-body` 二进制绝对路径
pub(crate) fn resolve_distill_bin() -> String {
    if let Some(custom) = std::env::var("AGENT_BODY_DISTILL_BIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return custom;
    }
    if let Ok(exe) = std::env::current_exe() {
        let is_agent_body = exe
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == "agent-body" || n == "agent-body.exe");
        if is_agent_body {
            let s = exe.to_string_lossy();
            if s.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.' | b':' | b'\\')
            }) {
                return s.into_owned();
            }
            return format!("'{}'", s.replace('\'', "'\\''"));
        }
    }
    "agent-body".to_string()
}

/// 命令输出蒸馏分类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistillKind {
    Auto,
    BuildTest,
    GitDiff,
    SearchList,
    HttpFetch,
    Generic,
}

impl DistillKind {
    /// 从用户输入字符串宽松解析蒸馏分类
    pub fn from_str_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "build" | "test" | "build_test" | "build-test" => Self::BuildTest,
            "git" | "diff" | "git_diff" | "git-diff" => Self::GitDiff,
            "search" | "list" | "search_list" | "search-list" => Self::SearchList,
            "http" | "fetch" | "http_fetch" | "http-fetch" => Self::HttpFetch,
            "generic" => Self::Generic,
            _ => Self::Auto,
        }
    }

    /// 返回规范化分类标识字符串
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::BuildTest => "build_test",
            Self::GitDiff => "git_diff",
            Self::SearchList => "search_list",
            Self::HttpFetch => "http_fetch",
            Self::Generic => "generic",
        }
    }

    /// 根据命令行内容自动推断输出类型
    pub fn detect_from_command(cmd: &str) -> Self {
        let lower = cmd.to_ascii_lowercase();
        if contains_any(
            &lower,
            &[
                "cargo test",
                "cargo nextest",
                "cargo build",
                "cargo check",
                "cargo clippy",
                "pytest",
                "go test",
                "npm test",
                "pnpm test",
                "yarn test",
                "vitest",
                "jest",
                "tsc",
                "eslint",
                "ruff",
                "golangci-lint",
                "make ",
            ],
        ) || lower.trim() == "make"
        {
            return Self::BuildTest;
        }
        if contains_any(&lower, &["git diff", "git show", "git log", "git status"]) {
            return Self::GitDiff;
        }
        if contains_any(
            &lower,
            &[
                "rg ",
                "grep ",
                "egrep ",
                "fgrep ",
                "find ",
                "fd ",
                "ls ",
                "codegraph explore",
            ],
        ) || matches!(lower.trim(), "rg" | "find" | "fd" | "ls")
        {
            return Self::SearchList;
        }
        if contains_any(&lower, &["curl ", "wget "]) {
            return Self::HttpFetch;
        }
        Self::Generic
    }
}

fn contains_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| hay.contains(n))
}

/// 蒸馏处理结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistillOutput {
    pub text: String,
    pub distilled: bool,
    pub raw_bytes: usize,
    pub raw_lines: usize,
    pub out_bytes: usize,
    pub out_lines: usize,
    pub kind: DistillKind,
}

/// 清洗 ANSI 转义序列与 `\r` 进度条覆盖行
pub fn strip_ansi_and_progress(raw: &str) -> String {
    let mut no_ansi = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == 0x1B {
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                i += 2;
                while i < bytes.len() {
                    let b = bytes[i];
                    i += 1;
                    if (0x40..=0x7E).contains(&b) {
                        break;
                    }
                }
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            i += 1;
            continue;
        }
        // 安全消费合法 UTF-8 字符
        if let Some(ch) = raw[i..].chars().next() {
            no_ansi.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    let had_trailing_nl = no_ansi.ends_with('\n');
    let mut out_lines: Vec<&str> = Vec::new();
    for line in no_ansi.split('\n') {
        if line.contains('\r') {
            let last_non_empty = line
                .split('\r')
                .rev()
                .find(|seg| !seg.trim().is_empty())
                .unwrap_or("");
            out_lines.push(last_non_empty);
        } else {
            out_lines.push(line);
        }
    }

    // `split('\n')` 在末尾为 `\n` 时会多一个空尾元素，还原语义避免虚增空行
    if had_trailing_nl && out_lines.last() == Some(&"") {
        out_lines.pop();
    }

    let mut joined = out_lines.join("\n");
    if had_trailing_nl && !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// 纯函数确定性命令输出蒸馏
pub fn distill_output(
    raw: &str,
    kind: DistillKind,
    exit_code: i32,
    max_lines: usize,
    max_bytes: usize,
) -> DistillOutput {
    let max_lines = max_lines.max(12);
    let max_bytes = max_bytes.max(512);
    let resolved_kind = if kind == DistillKind::Auto {
        DistillKind::Generic
    } else {
        kind
    };

    let cleaned = strip_ansi_and_progress(raw);
    let lines: Vec<&str> = cleaned.lines().collect();
    let raw_lines = lines.len();
    let raw_bytes = raw.len();

    let exceeds_hard_cap = raw_lines > max_lines || cleaned.len() > max_bytes;
    let effective_max_lines = if exceeds_hard_cap {
        max_lines
    } else if let Some(adapt_lines) = crate::hooks::distill_profiles::adaptive_effective_max_lines(
        resolved_kind,
        &lines,
        cleaned.len(),
        max_lines,
    ) {
        adapt_lines
    } else {
        return DistillOutput {
            out_bytes: cleaned.len(),
            out_lines: raw_lines,
            text: cleaned,
            distilled: false,
            raw_bytes,
            raw_lines,
            kind: resolved_kind,
        };
    };

    let has_critical_anchor = matches!(
        resolved_kind,
        DistillKind::HttpFetch | DistillKind::Generic | DistillKind::Auto
    ) && (exit_code != 0
        || crate::hooks::distill_profiles::has_critical_log_anchor(&lines));
    let distilled_lines = match resolved_kind {
        DistillKind::BuildTest => distill_build_test(&lines, exit_code, effective_max_lines),
        DistillKind::GitDiff => distill_git_diff(&lines, effective_max_lines),
        DistillKind::SearchList => distill_search_list(&lines, effective_max_lines),
        DistillKind::HttpFetch | DistillKind::Generic | DistillKind::Auto => {
            if has_critical_anchor {
                distill_head_tail_with_anchors(&lines, effective_max_lines)
            } else {
                distill_head_tail(&lines, effective_max_lines)
            }
        }
    };

    let joined_distilled = distilled_lines.join("\n");
    let mut final_text = match resolved_kind {
        DistillKind::BuildTest if exit_code == 0 => cap_bytes_tail_utf8(&joined_distilled, max_bytes),
        DistillKind::HttpFetch | DistillKind::Generic | DistillKind::Auto if has_critical_anchor => {
            crate::hooks::distill_profiles::cap_bytes_preserving_anchors(
                &joined_distilled,
                max_bytes,
                is_failure_anchor,
            )
        }
        DistillKind::HttpFetch | DistillKind::Generic | DistillKind::Auto => {
            cap_bytes_head_tail_utf8(&joined_distilled, max_bytes)
        }
        _ => cap_bytes_utf8(&joined_distilled, max_bytes),
    };
    if !final_text.ends_with('\n') && !final_text.is_empty() {
        final_text.push('\n');
    }

    let out_lines = final_text.lines().count();
    let out_bytes = final_text.len();

    // 若蒸馏后文本并未比原文更短且原文未超字节上限，或净收益不足（避免低 ROI 落盘+footer 倒挂），直接透传原文
    let saved_bytes = cleaned.len().saturating_sub(out_bytes);
    let low_roi_near_cap = cleaned.len() >= 2048
        && cleaned.len() <= max_bytes.saturating_mul(3) / 2
        && (saved_bytes < 512 || saved_bytes.saturating_mul(100) < cleaned.len().saturating_mul(15));
    if (out_bytes >= cleaned.len() && cleaned.len() <= max_bytes)
        || low_roi_near_cap
        || (!exceeds_hard_cap
            && !crate::hooks::distill_profiles::meets_adaptive_distill_roi(
                cleaned.len(),
                raw_lines,
                out_bytes,
                out_lines,
            ))
    {
        return DistillOutput {
            out_bytes: cleaned.len(),
            out_lines: raw_lines,
            text: cleaned,
            distilled: false,
            raw_bytes,
            raw_lines,
            kind: resolved_kind,
        };
    }

    DistillOutput {
        text: final_text,
        distilled: true,
        raw_bytes,
        raw_lines,
        out_bytes,
        out_lines,
        kind: resolved_kind,
    }
}

fn is_build_progress_line(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("Compiling ")
        || t.starts_with("Downloading ")
        || t.starts_with("Downloaded ")
        || t.starts_with("Fetching ")
        || t.starts_with("Updating ")
        || t.starts_with("Checking ")
        || t.starts_with("Blocking waiting ")
        || t.starts_with("Locking ")
        || t.starts_with("Fresh ")
        || crate::hooks::distill_profiles::is_runner_boilerplate_line(line)
}

fn is_passing_test_line(line: &str) -> bool {
    let t = line.trim();
    ((t.starts_with("test ") || t.starts_with("test_")) && t.ends_with("... ok"))
        || t.starts_with("--- PASS:")
        || t.starts_with("PASS ")
        || t.ends_with(" PASSED")
        || crate::hooks::distill_profiles::is_runner_passing_line(line)
}

fn is_build_summary_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("test result:")
        || t.starts_with("Finished ")
        || t.starts_with("Running ")
        || t.starts_with("running ")
        || t.starts_with("Doc-tests ")
        || t.starts_with("✅")
        || t.starts_with("❌")
        || (t.contains("passed") && t.contains("failed"))
        || t.starts_with("warning:")
        || (t.starts_with("Ran ") && t.contains(" test"))
        || t == "OK"
        || t.starts_with("OK (")
        || (t.starts_with("====") && t.ends_with("===="))
        || t.starts_with("ok\t")
        || t.starts_with("ok  ")
        || t.starts_with("Test Suites:")
        || t.starts_with("Tests:")
        || crate::hooks::distill_profiles::is_runner_summary_line(line)
}

fn is_failure_anchor(line: &str) -> bool {
    let t = line.trim();
    let lower = t.to_ascii_lowercase();
    t.contains("FAILED")
        || t.contains("panicked at")
        || lower.starts_with("error[")
        || lower.starts_with("error:")
        || lower.starts_with("[error]")
        || lower.starts_with("fatal:")
        || lower.starts_with("[fatal]")
        || lower.starts_with("critical:")
        || lower.starts_with("[critical]")
        || t.contains("assertion")
        || t == "failures:"
        || t.starts_with("---- ")
        || t.contains("Error:")
        || lower.contains(" error:")
        || lower.contains("[error]")
        || lower.contains("fatal:")
        || lower.contains("[fatal]")
        || lower.contains("critical:")
        || lower.contains("[critical]")
        || t.contains("PANIC")
        || t.contains("Traceback (most recent call last)")
        || t.contains("exit status")
        || crate::hooks::distill_profiles::is_runner_failure_anchor(line)
}

fn distill_build_test(lines: &[&str], exit_code: i32, max_lines: usize) -> Vec<String> {
    let mut compiled_folded = 0usize;
    let mut passed_folded = 0usize;

    if exit_code != 0 {
        let mut keep = vec![false; lines.len()];
        for (idx, line) in lines.iter().enumerate() {
            if is_build_progress_line(line) {
                compiled_folded += 1;
                continue;
            }
            if is_passing_test_line(line) {
                passed_folded += 1;
                continue;
            }
            if is_failure_anchor(line) || is_build_summary_line(line) {
                let start = idx.saturating_sub(2);
                let end = (idx + 3).min(lines.len());
                for slot in &mut keep[start..end] {
                    *slot = true;
                }
            }
        }

        let mut kept: Vec<String> = Vec::new();
        if compiled_folded > 0 || passed_folded > 0 {
            kept.push(format!(
                "... [build_test: 折叠 {} 条编译进度行, {} 条通过用例行]",
                compiled_folded, passed_folded
            ));
        }
        for (idx, line) in lines.iter().enumerate() {
            if keep[idx] && !is_build_progress_line(line) && !is_passing_test_line(line) {
                kept.push((*line).to_string());
            }
        }
        if kept.len() <= 1 {
            return distill_head_tail(lines, max_lines);
        }
        let clustered = crate::hooks::distill_profiles::cluster_repeated_diagnostics(&kept, exit_code);
        if clustered.len() > max_lines {
            let refs: Vec<&str> = clustered.iter().map(|s| s.as_str()).collect();
            return distill_head_tail(&refs, max_lines);
        }
        return clustered;
    }

    // exit_code == 0：折叠编译进度和逐行通过项，保留关键汇总、去重 warning 与尾部窗口
    let mut warnings_seen: HashSet<&str> = HashSet::new();
    let mut kept: Vec<String> = Vec::new();
    let mut other_lines: Vec<&str> = Vec::new();

    for line in lines {
        if is_build_progress_line(line) {
            compiled_folded += 1;
            continue;
        }
        if is_passing_test_line(line) {
            passed_folded += 1;
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("warning:") {
            if warnings_seen.len() < 20 && warnings_seen.insert(trimmed) {
                kept.push((*line).to_string());
            }
            continue;
        }
        if is_build_summary_line(line) {
            kept.push((*line).to_string());
        } else {
            other_lines.push(line);
        }
    }

    let mut out: Vec<String> = Vec::new();
    if compiled_folded > 0 || passed_folded > 0 {
        out.push(format!(
            "... [build_test: 已折叠 {} 条编译进度行, {} 条通过用例行]",
            compiled_folded, passed_folded
        ));
    }

    let other_cap = if kept.is_empty() { 40 } else { 20 };
    let budget_for_other = max_lines
        .saturating_sub(out.len() + kept.len() + 2)
        .min(other_cap);
    if other_lines.len() <= budget_for_other {
        for l in other_lines {
            out.push(l.to_string());
        }
    } else if budget_for_other > 0 {
        let skipped = other_lines.len() - budget_for_other;
        out.push(format!("... [省略 {} 条中间输出行] ...", skipped));
        for l in &other_lines[other_lines.len() - budget_for_other..] {
            out.push((*l).to_string());
        }
    }

    out.extend(crate::hooks::distill_profiles::cluster_repeated_diagnostics(&kept, exit_code));
    if out.len() > max_lines {
        let refs: Vec<&str> = out.iter().map(|s| s.as_str()).collect();
        return distill_head_tail(&refs, max_lines);
    }
    out
}

fn distill_git_diff(lines: &[&str], max_lines: usize) -> Vec<String> {
    if let Some(status_out) = crate::hooks::distill_profiles::try_distill_git_status(lines, max_lines) {
        return status_out;
    }
    if let Some(log_out) = crate::hooks::distill_profiles::try_distill_git_log(lines, max_lines) {
        return log_out;
    }
    let mut out: Vec<String> = Vec::new();
    let mut file_hunk_lines = 0usize;
    let mut file_folded = 0usize;
    let per_file_cap = 20usize;

    for line in lines {
        let is_header = line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("commit ")
            || line.starts_with("Author:")
            || line.starts_with("Date:");

        if is_header {
            if file_folded > 0 {
                out.push(format!("... [当前文件折叠 {} 行 diff] ...", file_folded));
                file_folded = 0;
            }
            if line.starts_with("diff --git ") {
                file_hunk_lines = 0;
            }
            out.push((*line).to_string());
        } else if file_hunk_lines < per_file_cap {
            file_hunk_lines += 1;
            out.push((*line).to_string());
        } else {
            file_folded += 1;
        }

        if out.len() >= max_lines.saturating_sub(2) {
            break;
        }
    }

    if file_folded > 0 {
        out.push(format!("... [当前文件折叠 {} 行 diff] ...", file_folded));
    }
    if out.len() < lines.len() && out.len() <= max_lines {
        let omitted = lines.len().saturating_sub(out.len());
        if omitted > 0 && out.len() < max_lines {
            out.push(format!("... [git_diff 共计 {} 行，已按文件限流折叠] ...", lines.len()));
        }
    }
    out
}

fn distill_search_list(lines: &[&str], max_lines: usize) -> Vec<String> {
    if let Some(cg_out) =
        crate::hooks::distill_profiles::try_distill_codegraph_explore(lines, max_lines)
    {
        return cg_out;
    }
    let head_cap = max_lines.saturating_sub(10).max(10).min(lines.len());
    let mut out: Vec<String> = lines[..head_cap].iter().map(|s| (*s).to_string()).collect();

    if head_cap >= lines.len() {
        return out;
    }

    let tail = &lines[head_cap..];
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for line in tail {
        if let Some(path) = crate::hooks::distill_profiles::extract_search_hit_path(line) {
            *counts.entry(path).or_insert(0) += 1;
        }
    }

    out.push(format!("... [省略后续 {} 行匹配] ...", tail.len()));
    if !counts.is_empty() {
        let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let summary: Vec<String> = ranked
            .into_iter()
            .take(5)
            .map(|(p, c)| format!("{} ({})", p, c))
            .collect();
        out.push(format!("... [折叠命中的高频文件 Top5: {}]", summary.join(", ")));
    }
    out
}

fn distill_head_tail_with_anchors(lines: &[&str], max_lines: usize) -> Vec<String> {
    if lines.len() <= max_lines {
        return lines.iter().map(|s| (*s).to_string()).collect();
    }
    let anchor_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| is_failure_anchor(l).then_some(i))
        .take(20)
        .collect();
    if anchor_indices.is_empty() {
        return distill_head_tail(lines, max_lines);
    }
    let usable = max_lines.saturating_sub(2).max(4);
    let anchor_budget = anchor_indices.len().min((usable / 3).max(1));
    let remaining = usable.saturating_sub(anchor_budget);
    let head_n = (remaining * 50) / 100;
    let tail_n = remaining.saturating_sub(head_n);
    let tail_start = lines.len().saturating_sub(tail_n);

    let mut out: Vec<String> = Vec::with_capacity(max_lines);
    for l in &lines[..head_n] {
        out.push((*l).to_string());
    }
    let mid_anchors: Vec<usize> = anchor_indices
        .into_iter()
        .filter(|&i| i >= head_n && i < tail_start)
        .take(anchor_budget)
        .collect();
    if !mid_anchors.is_empty() {
        out.push(format!(
            "... [保留中间 {} 条错误锚点行] ...",
            mid_anchors.len()
        ));
        for idx in mid_anchors {
            out.push(lines[idx].to_string());
        }
    } else {
        let skipped = tail_start.saturating_sub(head_n);
        out.push(format!("... [省略 {} 行] ...", skipped));
    }
    if tail_n > 0 {
        for l in &lines[tail_start..] {
            out.push((*l).to_string());
        }
    }
    out
}

fn distill_head_tail(lines: &[&str], max_lines: usize) -> Vec<String> {
    if lines.len() <= max_lines {
        return lines.iter().map(|s| (*s).to_string()).collect();
    }
    let usable = max_lines.saturating_sub(1).max(2);
    let head_n = (usable * 60) / 100;
    let tail_n = usable.saturating_sub(head_n);
    let skipped = lines.len().saturating_sub(head_n + tail_n);

    let mut out: Vec<String> = Vec::with_capacity(max_lines);
    for l in &lines[..head_n] {
        out.push((*l).to_string());
    }
    out.push(format!("... [省略 {} 行] ...", skipped));
    if tail_n > 0 {
        for l in &lines[lines.len() - tail_n..] {
            out.push((*l).to_string());
        }
    }
    out
}

fn cap_bytes_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = 0usize;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if next > max_bytes {
            break;
        }
        end = next;
    }
    if let Some(last_nl) = text[..end].rfind('\n') {
        if last_nl > end / 2 {
            return text[..last_nl].to_string();
        }
    }
    text[..end].to_string()
}

/// 尾保真 UTF-8 字节截断：当构建/测试通过需要按 `max_bytes` 限流时，优先保留末尾汇总结论（如 `Ran N tests` / `OK`）
fn cap_bytes_tail_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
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
    text[start..].to_string()
}

/// 首尾均衡 UTF-8 字节截断：适用于复合命令/`http_fetch`/`generic`，在预算受限时同时保留头部与尾部关键结论
fn cap_bytes_head_tail_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let marker = "\n... [按字节预算省略中间内容] ...\n";
    if max_bytes <= marker.len() + 64 {
        return cap_bytes_utf8(text, max_bytes);
    }
    let avail = max_bytes - marker.len();
    let head_budget = (avail * 55) / 100;
    let tail_budget = avail.saturating_sub(head_budget);

    let mut head_end = 0usize;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if next > head_budget {
            break;
        }
        head_end = next;
    }
    if let Some(last_nl) = text[..head_end].rfind('\n') {
        if last_nl > head_end / 2 {
            head_end = last_nl;
        }
    }

    let mut tail_start = text.len().saturating_sub(tail_budget);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if tail_start <= head_end {
        return cap_bytes_utf8(text, max_bytes);
    }
    if tail_start > 0 && text.as_bytes().get(tail_start - 1) != Some(&b'\n') {
        if let Some(rel_nl) = text[tail_start..].find('\n') {
            let candidate = tail_start + rel_nl + 1;
            if candidate < text.len() {
                tail_start = candidate;
            }
        }
    }

    let combined = format!("{}{}{}", &text[..head_end], marker, &text[tail_start..]);
    if combined.len() <= max_bytes {
        combined
    } else {
        cap_bytes_utf8(&combined, max_bytes)
    }
}

fn distill_log_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("AGENT_BODY_TMP_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("distill");
        }
    }
    let cfg = crate::config::Config::load_effective_or_default();
    let default_tmp = crate::config::Config::default().workspace.temp_dir;
    if cfg.workspace.temp_dir != default_tmp
        || std::env::var("AGENT_BODY_CONFIG")
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    {
        return cfg.effective_temp_dir().join("distill");
    }
    crate::config::default_data_dir().join("tmp").join("distill")
}

fn persist_full_output(raw: &str, cmd_hint: &str) -> Option<PathBuf> {
    let dir = distill_log_dir();
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("[Distill][WARN] 创建落盘目录失败 ({:?}): {}", dir, e);
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)) {
            eprintln!("[Distill][WARN] 设置落盘目录 0700 权限失败 ({:?}): {}", dir, e);
        }
    }
    prune_old_distill_logs(&dir, DEFAULT_MAX_LOG_FILES);

    let redacted = crate::scanner::metadata::SecretRedactor::redact_preserving_newlines(raw);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let hash = fnv1a_32(cmd_hint.as_bytes());
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let file_path = dir.join(format!("distill_{}_{:08x}_{}.log", ts, hash, nonce));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = match opts.open(&file_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("[Distill][WARN] 创建无损日志失败 ({:?}): {}", file_path, e);
            return None;
        }
    };
    if let Err(e) = file.write_all(redacted.as_bytes()) {
        eprintln!("[Distill][WARN] 写入无损日志失败 ({:?}): {}", file_path, e);
        return None;
    }
    Some(file_path)
}

fn prune_old_distill_logs(dir: &Path, max_files: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|ent| {
            let path = ent.path();
            if path.is_file() {
                let name = ent.file_name().to_string_lossy().to_string();
                Some((name, path))
            } else {
                None
            }
        })
        .collect();
    if files.len() < max_files {
        return;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let to_remove = files.len().saturating_sub(max_files.saturating_sub(1));
    for (_, path) in files.into_iter().take(to_remove) {
        if let Err(e) = fs::remove_file(&path) {
            eprintln!("[Distill][WARN] 清理旧落盘日志失败 ({:?}): {}", path, e);
        }
    }
}

fn fnv1a_32(data: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in data {
        hash ^= b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// 执行命令并对超阈值输出执行确定性蒸馏 + 无损落盘，100% 透传原始退出码
pub fn run_distill_cli(
    kind_str: &str,
    max_lines: usize,
    max_bytes: usize,
    shell: Option<&str>,
    cmd: &[String],
) -> Result<i32> {
    let (mut command, cmd_label) = if let Some(sh) = shell.filter(|s| !s.trim().is_empty()) {
        let mut c = Command::new("bash");
        c.arg("-c").arg(sh);
        (c, sh.to_string())
    } else if !cmd.is_empty() {
        let mut c = Command::new(&cmd[0]);
        if cmd.len() > 1 {
            c.args(&cmd[1..]);
        }
        (c, cmd.join(" "))
    } else {
        anyhow::bail!("请通过 --shell <命令> 或尾随位置参数提供需要执行的命令");
    };

    let output = command
        .output()
        .with_context(|| format!("执行命令失败: {}", cmd_label))?;

    let exit_code = output.status.code().unwrap_or(1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut combined = String::with_capacity(stdout.len() + stderr.len() + 2);
    combined.push_str(&stdout);
    if !stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&stderr);
    }

    let parsed_kind = DistillKind::from_str_loose(kind_str);
    let effective_kind = if parsed_kind == DistillKind::Auto {
        DistillKind::detect_from_command(&cmd_label)
    } else {
        parsed_kind
    };

    let res = distill_output(&combined, effective_kind, exit_code, max_lines, max_bytes);

    if !res.distilled {
        if !res.text.is_empty() {
            print!("{}", res.text);
        }
        return Ok(exit_code);
    }

    let log_path_disp = persist_full_output(&combined, &cmd_label)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "(persist_failed)".to_string());
    let saved_pct = (res.out_bytes * 100)
        .checked_div(res.raw_bytes)
        .map_or(0, |pct| {
            let raw_saved = 100usize.saturating_sub(pct);
            if res.out_bytes > 0 && raw_saved >= 100 {
                99
            } else {
                raw_saved
            }
        });

    print!("{}", res.text);
    println!(
        "[agent-body distill: {}B ({}L) -> {}B ({}L), -{}% | kind={} | exit={} | full: {}]",
        res.raw_bytes,
        res.raw_lines,
        res.out_bytes,
        res.out_lines,
        saved_pct,
        res.kind.as_str(),
        exit_code,
        log_path_disp
    );
    crate::hooks::telemetry_sink::record_distill_best_effort(
        res.kind.as_str(),
        res.raw_bytes as u64,
        res.out_bytes as u64,
        Some(exit_code),
        "compressed",
        &cmd_label,
    );

    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_small_output_passes_through_without_distill() {
        let raw = "line 1\nline 2\nok\n";
        let res = distill_output(raw, DistillKind::BuildTest, 0, 120, 6144);
        assert!(!res.distilled);
        assert_eq!(res.text, raw);
    }

    #[test]
    fn test_strip_ansi_and_progress_bars() {
        let raw = "\x1b[32mOK\x1b[0m\r\n  10% foo\r  100% done\nnext\n";
        let cleaned = strip_ansi_and_progress(raw);
        assert!(!cleaned.contains("\x1b["));
        assert!(!cleaned.contains("10% foo"));
        assert!(cleaned.contains("100% done"));
        assert!(cleaned.contains("OK"));
    }

    #[test]
    fn test_build_test_success_folds_compiling_and_passing_tests() {
        let mut lines = Vec::new();
        for i in 0..80 {
            lines.push(format!("   Compiling crate_{} v0.1.0", i));
        }
        for i in 0..120 {
            lines.push(format!("test module::tests::case_{} ... ok", i));
        }
        lines.push("test result: ok. 120 passed; 0 failed; 0 ignored".to_string());
        lines.push("Finished `test` profile in 4.2s".to_string());
        let raw = lines.join("\n");

        let res = distill_output(&raw, DistillKind::BuildTest, 0, 60, 4096);
        assert!(res.distilled);
        assert!(res.text.contains("test result: ok. 120 passed"));
        assert!(res.text.contains("已折叠 80 条编译进度行, 120 条通过用例行"));
        assert!(res.out_bytes * 10 < res.raw_bytes * 3, "压缩比应 > 70%");
    }

    #[test]
    fn test_build_test_failure_preserves_panic_and_assertion_context() {
        let mut lines = Vec::new();
        for i in 0..150 {
            lines.push(format!("test ok_case_{} ... ok", i));
        }
        lines.push("test broken_case ... FAILED".to_string());
        lines.push("thread 'broken_case' panicked at src/foo.rs:42:9:".to_string());
        lines.push("assertion `left == right` failed".to_string());
        lines.push("  left: 1".to_string());
        lines.push(" right: 2".to_string());
        lines.push("test result: FAILED. 150 passed; 1 failed".to_string());
        let raw = lines.join("\n");

        let res = distill_output(&raw, DistillKind::BuildTest, 101, 60, 4096);
        assert!(res.distilled);
        assert!(res.text.contains("broken_case ... FAILED"));
        assert!(res.text.contains("panicked at src/foo.rs:42:9"));
        assert!(res.text.contains("assertion `left == right` failed"));
    }

    #[test]
    fn test_search_list_summarizes_top_files() {
        let mut lines = Vec::new();
        for i in 1..=160 {
            let file = if i % 2 == 0 { "src/a.rs" } else { "src/b.rs" };
            lines.push(format!("{}:{}:fn match_{}()", file, i, i));
        }
        let raw = lines.join("\n");

        let res = distill_output(&raw, DistillKind::SearchList, 0, 40, 4096);
        assert!(res.distilled);
        assert!(res.text.contains("高频文件 Top5"));
        assert!(res.text.contains("src/a.rs"));
    }

    #[test]
    fn test_git_diff_folds_excess_hunk_lines() {
        let mut lines = vec![
            "diff --git a/src/foo.rs b/src/foo.rs".to_string(),
            "--- a/src/foo.rs".to_string(),
            "+++ b/src/foo.rs".to_string(),
        ];
        for i in 0..100 {
            lines.push(format!("+let line_{} = {};", i, i));
        }
        let raw = lines.join("\n");

        let res = distill_output(&raw, DistillKind::GitDiff, 0, 50, 4096);
        assert!(res.distilled);
        assert!(res.text.contains("diff --git a/src/foo.rs b/src/foo.rs"));
        assert!(res.text.contains("折叠"));
    }

    #[test]
    fn test_run_distill_cli_preserves_nonzero_exit_code() {
        let code = run_distill_cli("auto", 80, 4096, Some("echo fail_line; exit 7"), &[])
            .expect("run_distill_cli should execute");
        assert_eq!(code, 7);
    }

    #[test]
    fn test_build_test_exit_zero_preserves_python_unittest_tail_under_byte_cap() {
        let mut lines = Vec::new();
        for i in 0..1500 {
            lines.push(format!(
                "[AUDIT] order=case_{:04} subtotal_cents=1041 tax_cents=50 net_cents=1060 currency=USD status=RECORDED pipeline_stage=settlement_31 shard=p2",
                i
            ));
        }
        for i in 1..=40 {
            lines.push(format!(
                "test_{:02}_case (test_billing.BillingServiceTests.test_{:02}_case) ... ok",
                i, i
            ));
        }
        lines.push("----------------------------------------------------------------------".to_string());
        lines.push("Ran 40 tests in 0.004s".to_string());
        lines.push("OK".to_string());
        let raw = lines.join("\n");

        let res = distill_output(&raw, DistillKind::BuildTest, 0, 120, 6144);
        assert!(res.distilled);
        assert!(res.out_bytes <= 6144);
        assert!(res.out_bytes < 4000, "unexpectedly large output: {}", res.out_bytes);
        assert!(res.text.contains("已折叠 0 条编译进度行, 40 条通过用例行"));
        assert!(res.text.contains("Ran 40 tests in 0.004s"));
        assert!(res.text.lines().any(|l| l.trim() == "OK"));
    }

    #[test]
    fn test_cap_bytes_tail_utf8_preserves_tail_and_utf8_boundary() {
        let mut lines = Vec::new();
        for i in 0..80 {
            lines.push(format!("第{:03}条中文审计日志：校验流水线节点状态正常", i));
        }
        lines.push("Ran 40 tests in 0.004s".to_string());
        lines.push("OK".to_string());
        let raw = lines.join("\n");

        let capped = cap_bytes_tail_utf8(&raw, 512);
        assert!(capped.len() <= 512);
        assert!(capped.contains("Ran 40 tests in 0.004s"));
        assert!(capped.lines().any(|l| l.trim() == "OK"));
    }

    #[test]
    fn test_http_fetch_compound_output_preserves_head_and_tail_under_byte_cap() {
        let mut lines = vec!["HEADER_START_MARKER: claude-help-usage".to_string()];
        for i in 0..90 {
            lines.push(format!(
                "  --option-{:03}  Long description line about CLI flags and 中文帮助文档 padding padding",
                i
            ));
        }
        lines.push("---CI---".to_string());
        lines.push("47724920794 d9c737a completed success CI".to_string());
        let raw = lines.join("\n");

        let res = distill_output(&raw, DistillKind::HttpFetch, 0, 80, 1024);
        assert!(res.distilled);
        assert!(res.out_bytes <= 1024);
        assert!(res.text.contains("HEADER_START_MARKER: claude-help-usage"));
        assert!(res.text.contains("---CI---"));
        assert!(res.text.contains("47724920794 d9c737a completed success CI"));
    }

    #[test]
    fn test_distill_short_output_passes_through_when_marker_would_inflate_bytes() {
        let raw = (1..=20)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let res = distill_output(&raw, DistillKind::SearchList, 0, 5, 512);
        assert!(!res.distilled, "蒸馏后字节数反增时应直接透传原文");
        assert_eq!(res.out_bytes, raw.len());
        assert_eq!(res.out_lines, 20);
        assert_eq!(res.text, raw);
    }

    #[test]
    fn test_generic_nonzero_preserves_uppercase_error_anchor_and_honors_tmp_env() {
        let mut lines: Vec<String> = (1..=40).map(|i| format!("info line {}", i)).collect();
        lines[20] = "ERROR: connection refused on port 5432".to_string();
        let raw = lines.join("\n");
        let res = distill_output(&raw, DistillKind::Generic, 1, 16, 4096);
        assert!(res.distilled);
        assert!(
            res.text.contains("ERROR: connection refused on port 5432"),
            "uppercase ERROR anchor missing: {}",
            res.text
        );
        assert!(is_failure_anchor("[ERROR] boom"));
        assert!(is_failure_anchor("FATAL: out of memory"));
        assert!(is_failure_anchor("CRITICAL: corrupted state"));

        let prev = std::env::var("AGENT_BODY_TMP_DIR").ok();
        std::env::set_var("AGENT_BODY_TMP_DIR", "/tmp/ab-distill-env-test");
        let resolved = distill_log_dir();
        if let Some(v) = prev {
            std::env::set_var("AGENT_BODY_TMP_DIR", v);
        } else {
            std::env::remove_var("AGENT_BODY_TMP_DIR");
        }
        assert_eq!(
            resolved,
            PathBuf::from("/tmp/ab-distill-env-test").join("distill")
        );
    }

    #[test]
    fn test_persist_full_output_redacts_secrets_and_sets_0600_mode() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let prev = std::env::var("AGENT_BODY_TMP_DIR").ok();
        std::env::set_var("AGENT_BODY_TMP_DIR", tmp.path());
        let saved = persist_full_output(
            "api_key=sk-proj-1234567890abcdefghijklmnop\nline ok\n",
            "curl-test",
        )
        .expect("persist_full_output");
        if let Some(v) = prev {
            std::env::set_var("AGENT_BODY_TMP_DIR", v);
        } else {
            std::env::remove_var("AGENT_BODY_TMP_DIR");
        }
        let body = fs::read_to_string(&saved).expect("read saved log");
        assert!(!body.contains("sk-proj-1234567890abcdefghijklmnop"));
        assert!(body.contains("line ok"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = fs::metadata(&saved).expect("meta").permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600);
            let dir_mode = fs::metadata(saved.parent().unwrap())
                .expect("dir meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
        }
    }

    #[test]
    fn test_distill_low_roi_near_cap_passes_through_without_wrapper() {
        // ~12.8KB output just over 12KB max_bytes where savings < 15% should pass through untouched
        let line = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi\n";
        let raw = line.repeat(175); // ~12,775 bytes
        let res = distill_output(&raw, DistillKind::Generic, 0, 160, 12_288);
        assert!(
            !res.distilled,
            "low-ROI output near cap should pass through untouched (raw={}, out={})",
            res.raw_bytes,
            res.out_bytes
        );
        assert_eq!(res.text, raw);
    }

    #[test]
    fn test_cap_bytes_tail_utf8_preserves_full_first_line() {
        let prefix = "0123456789abcdef\n".repeat(4);
        let target = "FATAL: database connection refused\n";
        let raw = format!("{}{}", prefix, target);
        // Pick a budget that lands strictly inside `prefix` before `target`.
        let budget = target.len() + 10;
        let sliced = cap_bytes_tail_utf8(&raw, budget);
        assert!(
            sliced.contains("FATAL: database connection refused"),
            "target line must remain intact, got: {:?}",
            sliced
        );
        let first_line = sliced.lines().next().unwrap_or("");
        assert!(
            first_line == "FATAL: database connection refused" || first_line.is_empty(),
            "partial prefix line should be skipped on tail slice, got: {:?}",
            first_line
        );
    }
}
