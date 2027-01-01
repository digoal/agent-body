//! 命令输出行分类、分策略蒸馏与 UTF-8 安全字节截断（从 `hooks/distill.rs` 拆分）。

use std::collections::{HashMap, HashSet};

pub(super) fn is_build_progress_line(line: &str) -> bool {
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

pub(super) fn is_passing_test_line(line: &str) -> bool {
    let t = line.trim();
    ((t.starts_with("test ") || t.starts_with("test_")) && t.ends_with("... ok"))
        || t.starts_with("--- PASS:")
        || t.starts_with("PASS ")
        || t.ends_with(" PASSED")
        || crate::hooks::distill_profiles::is_runner_passing_line(line)
}

pub(super) fn is_build_summary_line(line: &str) -> bool {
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

pub(super) fn is_failure_anchor(line: &str) -> bool {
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

pub(super) fn distill_build_test(lines: &[&str], exit_code: i32, max_lines: usize) -> Vec<String> {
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

pub(super) fn distill_git_diff(lines: &[&str], max_lines: usize) -> Vec<String> {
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

pub(super) fn distill_search_list(lines: &[&str], max_lines: usize) -> Vec<String> {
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

pub(super) fn distill_head_tail_with_anchors(lines: &[&str], max_lines: usize) -> Vec<String> {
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

pub(super) fn distill_head_tail(lines: &[&str], max_lines: usize) -> Vec<String> {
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

pub(super) fn cap_bytes_utf8(text: &str, max_bytes: usize) -> String {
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
pub(super) fn cap_bytes_tail_utf8(text: &str, max_bytes: usize) -> String {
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
pub(super) fn cap_bytes_head_tail_utf8(text: &str, max_bytes: usize) -> String {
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

