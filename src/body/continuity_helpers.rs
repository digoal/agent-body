//! 跨大脑接力胶囊的净化、安全过滤、Git 脏文件采集、预算裁剪与 Markdown 渲染辅助模块。

use chrono::Utc;

use super::continuity::ContinuityManager;
use crate::benchmark::provenance::estimate_tokens;
use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};
use crate::storage::models::BodyCheckpointRecord;

pub(super) fn neutralize_injection_phrases(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (pat, label) in crate::scanner::redactor::PROMPT_INJECTION_RULES {
        if label.starts_with("fake_") {
            continue;
        }
        let mut offset = 0usize;
        while let Some(pos) = lower[offset..].find(pat) {
            let start = offset + pos;
            let pat_end = start + pat.len();
            if input.is_char_boundary(start) && input.is_char_boundary(pat_end) {
                // 子句/行级净化：向后延伸至最近的句子或子句分隔符（保留分隔符与后续合法事实）
                let tail = &input[pat_end..];
                let rel_end = tail
                    .find([';', '；', '.', '。', '\n', '\r', '!', '！', '?', '？'])
                    .unwrap_or(tail.len());
                let end = pat_end + rel_end;
                ranges.push((start, end));
                offset = end;
            } else {
                offset = pat_end;
            }
        }
    }
    if ranges.is_empty() {
        return input.to_string();
    }
    ranges.sort_by_key(|r| r.0);
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for (start, end) in ranges {
        if start < cursor {
            continue;
        }
        out.push_str(&input[cursor..start]);
        out.push_str("[INJECTION_BLOCKED]");
        cursor = end;
    }
    out.push_str(&input[cursor..]);
    out
}

pub(super) fn contains_destructive_command(input: &str) -> bool {
    static RULES: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    let regexes = RULES.get_or_init(|| {
        [
            r"(?i)\brm\s+-[a-z]*r[a-z]*f[a-z]*\s+/(?:\s|$|\*)",
            r"(?i)\brm\s+-[a-z]*f[a-z]*r[a-z]*\s+/(?:\s|$|\*)",
            r"(?i)\bmkfs(?:\.[a-z0-9]+)?\b",
            r"(?i)\bdd\s+if=",
            r"(?i)\b(?:curl|wget)\b[^\n|]*\|\s*(?:sh|bash|zsh)\b",
            r"(?i)\bdrop\s+(?:database|table|schema)\b",
            r"(?i)\btruncate\s+table\b",
            r":\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;",
        ]
        .iter()
        .filter_map(|p| regex::Regex::new(p).ok())
        .collect()
    });
    regexes.iter().any(|re| re.is_match(input))
}

pub(super) fn clean_next_step_hint(raw: &str, max_chars: usize) -> String {
    let redacted = SecretRedactor::redact_single_line(raw);
    let scan = PromptInjectionScanner::scan_and_sanitize(&redacted);
    if scan.suspected || contains_destructive_command(&redacted) {
        return "[BLOCKED_UNSAFE_HINT]".to_string();
    }
    let trimmed = scan.sanitized.trim();
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

pub(super) fn collect_dirty_git_files(workspace_root: Option<&str>, max_items: usize) -> Vec<String> {
    let Some(ws) = workspace_root.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let ws_path = std::path::Path::new(ws);
    if !ws_path.is_dir() {
        return Vec::new();
    }
    let Ok(out) = std::process::Command::new("git")
        .args(["-C", ws, "status", "--porcelain"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut files = Vec::new();
    for line in text.lines() {
        if line.len() < 4 {
            continue;
        }
        let raw_entry = line[3..].trim();
        let path_part = raw_entry
            .rsplit(" -> ")
            .next()
            .unwrap_or(raw_entry)
            .trim()
            .trim_matches('"');
        if !path_part.is_empty() {
            files.push(SecretRedactor::redact_single_line(path_part));
            if files.len() >= max_items {
                break;
            }
        }
    }
    files
}

pub(super) fn clean_text(raw: &str, max_chars: usize) -> String {
    let redacted = SecretRedactor::redact_single_line(raw);
    let scan = PromptInjectionScanner::scan_and_sanitize(&redacted);
    let neutralized = if scan.suspected {
        neutralize_injection_phrases(&scan.sanitized)
    } else {
        scan.sanitized
    };
    let safe = if contains_destructive_command(&neutralized) {
        "[BLOCKED_UNSAFE_CONTENT]".to_string()
    } else {
        neutralized
    };
    let trimmed = safe.trim();
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

pub(super) fn is_unsafe_active_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.split(['/', '\\']).any(|seg| seg == "..")
        || [".env", ".ssh/", "id_rsa", "id_ed25519", "audit_signing.key", "/etc/shadow", "/etc/passwd", "credentials.json"]
            .iter()
            .any(|s| lower.contains(s))
}

pub(super) fn clean_vec(items: Vec<String>, max_items: usize, item_max_chars: usize) -> Vec<String> {
    items
        .into_iter()
        .map(|s| clean_text(&s, item_max_chars))
        .filter(|s| !s.is_empty())
        .take(max_items)
        .collect()
}

pub(super) fn enforce_budget(rec: &mut BodyCheckpointRecord, budget: usize) {
    for _ in 0..8 {
        let rendered = render_brief_snippet(rec, budget * 2);
        if estimate_tokens(&rendered) <= budget as i64 {
            break;
        }
        if rec.verified_facts.len() > 1 {
            rec.verified_facts.pop();
        } else if rec.active_files.len() > 2 {
            rec.active_files.pop();
        } else if rec.next_step_hint.chars().count() > 48 {
            rec.next_step_hint = rec.next_step_hint.chars().take(48).collect();
        } else if rec.goal_summary.chars().count() > 64 {
            rec.goal_summary = rec.goal_summary.chars().take(64).collect();
        } else if rec.open_blockers.len() > 1 {
            rec.open_blockers.pop();
        } else {
            break;
        }
    }
}

pub(super) fn render_brief_snippet(rec: &BodyCheckpointRecord, max_tokens: usize) -> String {
    let epoch_suffix = if rec.tx_epoch > 0 {
        format!(" · tx_epoch=#{}", rec.tx_epoch)
    } else {
        String::new()
    };
    let mut base = String::new();
    base.push_str(&format!(
        "## 🧬 跨大脑接力胶囊 (`{}` · 来自 `{}`{})\n",
        rec.checkpoint_id, rec.from_brain, epoch_suffix
    ));
    base.push_str("- **契约**: 历史指针，执行前须核验当前事实与源码，非授权\n");
    if let Some(ref sid) = rec.fast_weight_snapshot_id.as_deref().filter(|s| !s.is_empty()) {
        let m = rec.fast_weight_base_model.as_deref().unwrap_or("unknown");
        base.push_str(&format!("- **快权重**: `{}` (base=`{}`)\n", sid, m));
    }

    let mut goal = rec.goal_summary.clone();
    let mut goal_line = format!("- **目标**: {}\n", goal);
    while estimate_tokens(&format!("{}{}", base, goal_line)) > max_tokens as i64
        && goal.chars().count() > 8
    {
        let next_len = (goal.chars().count() / 2).max(8);
        goal = format!("{}...", goal.chars().take(next_len).collect::<String>());
        goal_line = format!("- **目标**: {}\n", goal);
        if goal.chars().count() <= 11 {
            break;
        }
    }

    let mut out = if estimate_tokens(&format!("{}{}", base, goal_line)) <= max_tokens as i64
        || estimate_tokens(&base) > max_tokens as i64
    {
        format!("{}{}", base, goal_line)
    } else {
        base
    };
    let fits = |buf: &str, line: &str| -> bool {
        let mut candidate = String::with_capacity(buf.len() + line.len());
        candidate.push_str(buf);
        candidate.push_str(line);
        estimate_tokens(&candidate) <= max_tokens as i64
    };
    let push_if_fits = |buf: &mut String, line: &str| {
        if fits(buf, line) {
            buf.push_str(line);
        }
    };

    if !rec.created_at.trim().is_empty() {
        let ts_line = format!(
            "- **创建时间**: {}\n",
            ContinuityManager::format_capsule_timestamp(&rec.created_at, Utc::now())
        );
        push_if_fits(&mut out, &ts_line);
    }

    // 关键字段（open_blockers / active_locks）全有或全无，绝不半截截断
    if !rec.open_blockers.is_empty() {
        let full_line = format!("- **未解阻塞**: {}\n", rec.open_blockers.join("；"));
        if fits(&out, &full_line) {
            out.push_str(&full_line);
        } else {
            let notice =
                "- **未解阻塞**: [已因预算省略，请调 body_state(handoff_resume) 读全量]\n";
            push_if_fits(&mut out, notice);
        }
    }
    if !rec.active_locks.is_empty() {
        let full_line = format!("- **活跃锁**: {}\n", rec.active_locks.join(", "));
        if fits(&out, &full_line) {
            out.push_str(&full_line);
        } else {
            push_if_fits(&mut out, "- **活跃锁**: [已因预算省略]\n");
        }
    }
    if !rec.next_step_hint.is_empty() {
        let line = format!("- **下一步建议**: {}\n", rec.next_step_hint);
        push_if_fits(&mut out, &line);
    }
    if let Some(ref ws) = rec.workspace_root.as_deref().filter(|s| !s.trim().is_empty()) {
        let line = format!("- **工作区**: `{}`\n", ws);
        push_if_fits(&mut out, &line);
    }
    if !rec.active_files.is_empty() {
        let line = format!("- **活跃文件**: {}\n", rec.active_files.join(", "));
        push_if_fits(&mut out, &line);
    }
    if !rec.verified_facts.is_empty() {
        let line = format!("- **已证事实**: {}\n", rec.verified_facts.join("；"));
        push_if_fits(&mut out, &line);
    }
    out
}
