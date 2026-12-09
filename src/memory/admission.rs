use std::collections::HashSet;

/// 睡眠摘要零 LLM 准入门控结论（防御“空总结 / 占位模板 / 纯协调寒暄 / 无证据幻觉摘要”写入长期记忆）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionVerdict {
    pub accepted: bool,
    pub reasons: Vec<&'static str>,
}

const PLACEHOLDER_SUBSTRINGS: &[&str] = &[
    "lorem ipsum",
    "<placeholder>",
    "[placeholder]",
    "待补充",
    "待填写",
    "暂无内容",
    "none recorded",
];

const PLACEHOLDER_TOKENS: &[&str] = &["tbd", "todo", "n/a", "placeholder"];

const CHATTER_ASCII_WORDS: &[&str] = &[
    "ok", "okay", "roger", "lgtm", "ping", "pong", "thanks", "thank", "you", "done", "ack",
    "noted", "hi", "hello", "hey", "bye", "yes", "no", "sure", "cool", "nice", "got", "it",
    "copy", "thx", "ty",
];

const CHATTER_CJK_PHRASES: &[&str] = &[
    "收到谢谢",
    "收到",
    "好的",
    "谢谢",
    "明白",
    "辛苦了",
    "辛苦",
    "知道了",
    "了解",
    "完成",
    "同意",
    "你好",
    "在吗",
    "没问题",
];

const FRAMING_ASCII_WORDS: &[&str] = &[
    "sleep", "summary", "topic", "cluster", "events", "event", "facts", "fact", "items",
    "item", "notes", "note",
];

const FRAMING_CJK_PHRASES: &[&str] = &[
    "跨会话主题汇总",
    "核心事实",
    "主题摘要",
    "共条",
    "条目",
    "摘要",
    "总结",
    "主题",
    "归纳",
    "保留",
    "事实",
    "关键",
];

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0xF900..=0xFAFF
    )
}

/// 剥离 `[主题: ...]` / `[sleep_summary:...]` 等聚类装帧前缀，避免仅凭主题标签伪造正文语义
fn strip_topic_framing(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let mut s = line.trim();
        for prefix in ["[主题:", "[sleep_summary:"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                if let Some(pos) = rest.find(']') {
                    s = rest[pos + 1..].trim();
                }
            }
        }
        // 剥离项目符号和序号前缀（如 "1. "、"- "）
        let s = s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-' || c == '*' || c == ' ');
        if !s.is_empty() {
            out.push_str(s);
            out.push('\n');
        }
    }
    out
}

fn contains_placeholder_template(lower: &str) -> bool {
    if PLACEHOLDER_SUBSTRINGS.iter().any(|p| lower.contains(p)) {
        return true;
    }
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '/') {
        if PLACEHOLDER_TOKENS.contains(&tok) {
            return true;
        }
    }
    false
}

fn has_only_coordination_chatter(body: &str) -> bool {
    let mut stripped = body.to_ascii_lowercase();
    for phrase in FRAMING_CJK_PHRASES {
        stripped = stripped.replace(phrase, " ");
    }

    let mut matched_chatter = false;
    let mut cjk_buf = stripped.clone();
    for phrase in CHATTER_CJK_PHRASES {
        if cjk_buf.contains(phrase) {
            matched_chatter = true;
            cjk_buf = cjk_buf.replace(phrase, " ");
        }
    }

    // 检查剩余汉字片段：只要存在成对的非寒暄汉字，就说明带有实质内容
    let cjk_runs: Vec<Vec<char>> = cjk_buf
        .chars()
        .collect::<Vec<_>>()
        .split(|c| !is_cjk(*c))
        .filter(|run| !run.is_empty())
        .map(|s| s.to_vec())
        .collect();
    for run in cjk_runs {
        if run.len() >= 2 {
            return false;
        }
    }

    // 检查 ASCII 单词：合法编号如 t-19、candidate-0001 或技术术语均视为非寒暄信息
    for raw_tok in cjk_buf.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_') {
        let tok = raw_tok.trim_matches(|c: char| c == '-' || c == '_');
        if tok.is_empty() {
            continue;
        }
        if tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if CHATTER_ASCII_WORDS.contains(&tok) {
            matched_chatter = true;
            continue;
        }
        if FRAMING_ASCII_WORDS.contains(&tok) {
            continue;
        }
        if tok.len() >= 2 {
            return false;
        }
    }

    matched_chatter
}

fn extract_grounding_tokens(text: &str) -> HashSet<String> {
    let lower = text.to_ascii_lowercase();
    let mut tokens = HashSet::new();

    for raw in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_') {
        let tok = raw.trim_matches(|c: char| c == '-' || c == '_');
        if tok.len() >= 3 && !FRAMING_ASCII_WORDS.contains(&tok) {
            tokens.insert(tok.to_string());
        }
    }

    let mut cjk_run: Vec<char> = Vec::new();
    for ch in lower.chars() {
        if is_cjk(ch) {
            cjk_run.push(ch);
        } else if !cjk_run.is_empty() {
            for win in cjk_run.windows(2) {
                let bg: String = win.iter().collect();
                if !FRAMING_CJK_PHRASES.iter().any(|p| p.contains(&bg)) {
                    tokens.insert(bg);
                }
            }
            cjk_run.clear();
        }
    }
    if cjk_run.len() >= 2 {
        for win in cjk_run.windows(2) {
            let bg: String = win.iter().collect();
            if !FRAMING_CJK_PHRASES.iter().any(|p| p.contains(&bg)) {
                tokens.insert(bg);
            }
        }
    }

    tokens
}

/// 零 LLM 确定性准入门控：检查睡眠摘要是否满足最基本的信息密度、非模板、非纯寒暄与源码接地要求
pub fn evaluate_sleep_summary_admission(
    summary_text: &str,
    source_texts: &[&str],
) -> AdmissionVerdict {
    let trimmed = summary_text.trim();
    let mut reasons = Vec::new();

    if trimmed.chars().count() < 24 {
        reasons.push("empty_or_too_short");
    }

    let lower = trimmed.to_ascii_lowercase();
    if contains_placeholder_template(&lower) {
        reasons.push("placeholder_template_detected");
    }

    let body = strip_topic_framing(trimmed);
    let chatter_target = if body.trim().is_empty() {
        trimmed
    } else {
        body.as_str()
    };
    if has_only_coordination_chatter(chatter_target) {
        reasons.push("coordination_chatter_only");
    }

    if !source_texts.is_empty() && !trimmed.is_empty() {
        let mut src_tokens = HashSet::new();
        for src in source_texts {
            src_tokens.extend(extract_grounding_tokens(src));
        }
        let sum_tokens = extract_grounding_tokens(chatter_target);
        if !src_tokens.is_empty() && !sum_tokens.iter().any(|t| src_tokens.contains(t)) {
            reasons.push("ungrounded_no_source_overlap");
        }
    }

    AdmissionVerdict {
        accepted: reasons.is_empty(),
        reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_admission_blocks_empty_placeholder_chatter_and_ungrounded() {
        let short = evaluate_sleep_summary_admission("too short", &["PostgreSQL MVCC tuning"]);
        assert!(!short.accepted);
        assert!(short.reasons.contains(&"empty_or_too_short"));

        let placeholder = evaluate_sleep_summary_admission(
            "[主题: pg] 核心结论：TODO 待补充数据库调优参数细节",
            &["PostgreSQL wal_level tuning details and benchmarks"],
        );
        assert!(!placeholder.accepted);
        assert!(placeholder
            .reasons
            .contains(&"placeholder_template_detected"));

        let chatter = evaluate_sleep_summary_admission(
            "[主题: chat] 1. ok roger thanks 收到 好的 谢谢 ping pong",
            &["ok roger thanks 收到 好的 谢谢 ping pong"],
        );
        assert!(!chatter.accepted);
        assert!(chatter.reasons.contains(&"coordination_chatter_only"));

        let ungrounded = evaluate_sleep_summary_admission(
            "Mars atmosphere terraform orbital mechanics report verified yesterday",
            &["PostgreSQL shared_buffers and checkpoint_completion_target configuration"],
        );
        assert!(!ungrounded.accepted);
        assert!(ungrounded
            .reasons
            .contains(&"ungrounded_no_source_overlap"));
    }

    #[test]
    fn test_admission_accepts_grounded_summary_and_legitimate_ids() {
        let summary =
            "[主题: pg_wal] 保留 T-19 与 candidate-0001 的 wal_level=replica 及 checkpoint_timeout=15min 配置决策";
        let sources = &[
            "T-19 confirmed wal_level=replica works for physical standby",
            "candidate-0001 verified checkpoint_timeout=15min reduces IO spikes",
        ];
        let verdict = evaluate_sleep_summary_admission(summary, sources);
        assert!(verdict.accepted, "unexpected reasons: {:?}", verdict.reasons);
    }
}
