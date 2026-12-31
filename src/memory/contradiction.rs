use std::collections::{BTreeMap, BTreeSet};

/// Rule-based contradiction category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContradictionKind {
    ConfigValueConflict,
    PolarityConflict,
}

/// Result returned when two memory statements conflict deterministically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContradictionMatch {
    pub reason: String,
    pub shared_anchors: Vec<String>,
    pub kind: ContradictionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PolaritySign {
    Negative,
    Positive,
}

#[derive(Debug, Clone)]
pub(super) struct PolarityHit {
    pub(super) sign: PolaritySign,
    pub(super) term: String,
    pub(super) byte_idx: usize,
}

use super::contradiction_clause::has_disjoint_env_scope;

/// Detect a deterministic contradiction between two memory texts.
///
/// Designed for zero-LLM write-time and audit-time verification with strict
/// anti-false-positive guards (disjoint prod/dev scopes, negation prefixes,
/// port intersection checks, and shared topic anchor gates).
pub fn detect_contradiction(text_a: &str, text_b: &str) -> Option<String> {
    detect_contradiction_match(text_a, text_b).map(|m| m.reason)
}

/// Detailed contradiction detection returning conflict kind and shared anchors.
pub fn detect_contradiction_match(text_a: &str, text_b: &str) -> Option<ContradictionMatch> {
    let a = text_a.trim();
    let b = text_b.trim();
    if a.is_empty() || b.is_empty() || a == b {
        return None;
    }

    // Sleep summaries aggregate heterogeneous logs across topics/sessions, so they
    // are not declarative policy rules and must not trigger contradiction alarms.
    if a.starts_with("[sleep_summary:") || b.starts_with("[sleep_summary:") {
        return None;
    }
    // Episodic [Error->Fix] records capture historical debugging incidents rather
    // than mutually exclusive global invariants.
    if a.starts_with("[Error->Fix]") && b.starts_with("[Error->Fix]") {
        return None;
    }

    // Disjoint deployment scopes (e.g. prod vs dev/test) describe separate environments,
    // not mutually exclusive rules for the same scope.
    if has_disjoint_env_scope(a, b) {
        return None;
    }

    // Extract anchors early so Rule A can also confirm topic relevance when needed.
    let anchors_a = extract_strong_anchors(a);
    let anchors_b = extract_strong_anchors(b);
    let shared_strong: Vec<String> = anchors_a.intersection(&anchors_b).cloned().collect();

    let bigrams_a = extract_cjk_content_bigrams(a);
    let bigrams_b = extract_cjk_content_bigrams(b);
    let shared_bigrams: Vec<String> = bigrams_a.intersection(&bigrams_b).cloned().collect();

    // Rule A: Explicit key=value / port / config parameter value disagreement.
    if let Some(m) = detect_config_value_conflict(a, b, &shared_strong, &shared_bigrams) {
        return Some(m);
    }

    // Rule B: Exclusive polarity opposition grounded by shared topic anchors.
    detect_polarity_conflict(a, b, &shared_strong, &shared_bigrams)
}

/// Extract high-signal search anchors (identifiers, ports/numbers, CJK chunks) for
/// bounded candidate recall prior to running `detect_contradiction_match`.
pub fn extract_search_anchors(content: &str) -> Vec<String> {
    let mut anchors = Vec::new();
    let mut seen = BTreeSet::new();

    for (k, vals) in extract_kv_pairs(content) {
        if k != "port" && seen.insert(k.clone()) {
            anchors.push(k);
        }
        for v in vals {
            if is_significant_value_anchor(&v) && seen.insert(v.clone()) {
                anchors.push(v);
            }
        }
    }

    for token in extract_strong_anchors(content) {
        if seen.insert(token.clone()) {
            anchors.push(token);
        }
    }

    for chunk in extract_cjk_search_chunks(content) {
        if seen.insert(chunk.clone()) {
            anchors.push(chunk);
        }
    }

    anchors.truncate(8);
    anchors
}

fn detect_config_value_conflict(
    a: &str,
    b: &str,
    shared_strong: &[String],
    shared_bigrams: &[String],
) -> Option<ContradictionMatch> {
    let kv_a = extract_kv_pairs(a);
    let kv_b = extract_kv_pairs(b);
    if kv_a.is_empty() || kv_b.is_empty() {
        return None;
    }

    for (key, vals_a) in &kv_a {
        let Some(vals_b) = kv_b.get(key) else {
            continue;
        };
        if vals_a.is_empty() || vals_b.is_empty() {
            continue;
        }
        // If any assigned value matches between both statements, treat as compatible/refinement.
        if vals_a.iter().any(|va| vals_b.contains(va)) {
            continue;
        }
        // Generic `port` key requires either multi-char service/component context overlap
        // or neither side mentioning a distinct named service.
        if key == "port" && !shared_ports_scope_compatible(a, b, shared_strong, shared_bigrams) {
            continue;
        }
        for va in vals_a {
            for vb in vals_b {
                if va == vb {
                    continue;
                }
                if mentions_transition_between(a, va, vb) || mentions_transition_between(b, va, vb)
                {
                    continue;
                }
                let mut shared = vec![key.clone()];
                shared.extend(shared_strong.iter().take(3).cloned());
                return Some(ContradictionMatch {
                    reason: format!(
                        "配置参数冲突: {} ({} vs {})",
                        key, va, vb
                    ),
                    shared_anchors: shared,
                    kind: ContradictionKind::ConfigValueConflict,
                });
            }
        }
    }
    None
}

fn shared_ports_scope_compatible(
    a: &str,
    b: &str,
    shared_strong: &[String],
    shared_bigrams: &[String],
) -> bool {
    let has_topic_overlap = shared_strong
        .iter()
        .any(|t| !t.chars().all(|c| c.is_ascii_digit()))
        || !shared_bigrams.is_empty();
    if has_topic_overlap {
        return true;
    }
    // If no non-numeric anchor overlaps and both sides carry distinct service identifiers,
    // they likely configure different services on different ports.
    let ids_a: BTreeSet<String> = extract_service_tokens(a);
    let ids_b: BTreeSet<String> = extract_service_tokens(b);
    ids_a.is_empty() || ids_b.is_empty() || ids_a.intersection(&ids_b).next().is_some()
}

fn extract_service_tokens(text: &str) -> BTreeSet<String> {
    extract_strong_anchors(text)
        .into_iter()
        .filter(|t| {
            t.len() >= 3
                && !t.chars().all(|c| c.is_ascii_digit())
                && !matches!(t.as_str(), "port" | "http" | "tcp" | "localhost")
        })
        .collect()
}

fn mentions_transition_between(text: &str, val_a: &str, val_b: &str) -> bool {
    let lower = text.to_lowercase();
    let has_marker = [
        "改为",
        "迁移",
        "升级为",
        "切换为",
        "替换为",
        "switched to",
        "migrated from",
        "changed from",
        "instead of",
        "formerly",
    ]
    .iter()
    .any(|m| lower.contains(m));
    if !has_marker {
        return false;
    }
    lower.contains(&val_a.to_lowercase()) && lower.contains(&val_b.to_lowercase())
}

fn detect_polarity_conflict(
    a: &str,
    b: &str,
    shared_strong: &[String],
    shared_bigrams: &[String],
) -> Option<ContradictionMatch> {
    // At least one strong shared anchor (port/id/path) OR >= 2 shared non-env CJK content bigrams
    // is required to prevent random matches (e.g. sharing only "开发环境").
    if super::contradiction_clause::has_disjoint_role_scope(a, b) {
        return None;
    }
    let non_env_bg_count = shared_bigrams
        .iter()
        .filter(|bg| !super::contradiction_clause::is_env_scope_bigram(bg))
        .count();
    let anchor_grounded = !shared_strong.is_empty() || non_env_bg_count >= 2;
    if !anchor_grounded {
        return None;
    }

    // If both texts name explicit ports and share none of those ports, do not trigger a polarity conflict
    // solely because both mention "port" + generic words like "service".
    let ports_a = extract_explicit_ports(a);
    let ports_b = extract_explicit_ports(b);
    if !ports_a.is_empty() && !ports_b.is_empty() && ports_a.is_disjoint(&ports_b) {
        return None;
    }

    let (pol_a, pol_b) = match (extract_polarity(a), extract_polarity(b)) {
        (Some(pa), Some(pb)) => (pa, pb),
        _ => {
            return super::contradiction_clause::detect_clause_pair_conflict(
                a,
                b,
                shared_strong,
                shared_bigrams,
            );
        }
    };
    if pol_a.sign == pol_b.sign {
        return super::contradiction_clause::detect_clause_pair_conflict(
            a,
            b,
            shared_strong,
            shared_bigrams,
        );
    }

    // Clause-level grounding guard: when either statement spans multiple clauses,
    // require the clauses containing the opposing polarity terms to share at least
    // one strong anchor or CJK content bigram so unrelated obligations/rejections
    // in long notes that happen to cite the same slogan do not false-quarantine.
    let clause_a = extract_clause_at(a, pol_a.byte_idx);
    let clause_b = extract_clause_at(b, pol_b.byte_idx);
    if clause_a.len() < a.len() || clause_b.len() < b.len() {
        let ca_strong = extract_strong_anchors(clause_a);
        let cb_strong = extract_strong_anchors(clause_b);
        let ca_bg = extract_cjk_content_bigrams(clause_a);
        let cb_bg = extract_cjk_content_bigrams(clause_b);
        let ca_ports = extract_explicit_ports(clause_a);
        let cb_ports = extract_explicit_ports(clause_b);
        if !ca_ports.is_empty() && !cb_ports.is_empty() && ca_ports.is_disjoint(&cb_ports) {
            return None;
        }
        // Reject when one clause explicitly targets a port while the other has no shared strong anchor
        // (e.g. "禁止再连接 5432" vs "必须启用 TLS 加密连接").
        if (ca_ports.is_empty() != cb_ports.is_empty()) && ca_strong.is_disjoint(&cb_strong) {
            return None;
        }
        let clause_overlap = !ca_strong.is_disjoint(&cb_strong) || !ca_bg.is_disjoint(&cb_bg);
        if !clause_overlap {
            return None;
        }
    }

    let mut anchors: Vec<String> = Vec::new();
    for item in shared_strong.iter().chain(shared_bigrams.iter()) {
        if !anchors.contains(item) {
            anchors.push(item.clone());
        }
        if anchors.len() >= 5 {
            break;
        }
    }

    let (neg_term, pos_term) = if pol_a.sign == PolaritySign::Negative {
        (&pol_a.term, &pol_b.term)
    } else {
        (&pol_b.term, &pol_a.term)
    };

    Some(ContradictionMatch {
        reason: format!(
            "语义对立冲突 ({} vs {}; 共同锚点: {})",
            neg_term,
            pos_term,
            anchors.join(", ")
        ),
        shared_anchors: anchors,
        kind: ContradictionKind::PolarityConflict,
    })
}

pub(super) fn extract_polarity(text: &str) -> Option<PolarityHit> {
    let lower = text.to_lowercase();

    // Order from longest/most-specific phrases to shorter keywords.
    const CJK_RULES: &[(&str, PolaritySign)] = &[
        ("严禁", PolaritySign::Negative),
        ("禁止", PolaritySign::Negative),
        ("禁用", PolaritySign::Negative),
        ("绝不", PolaritySign::Negative),
        ("决不", PolaritySign::Negative),
        ("不要使用", PolaritySign::Negative),
        ("必须使用", PolaritySign::Positive),
        ("全面迁移到", PolaritySign::Positive),
        ("仍为主库", PolaritySign::Positive),
        ("继续使用", PolaritySign::Positive),
        ("不得", PolaritySign::Negative),
        ("不要", PolaritySign::Negative),
        ("不能", PolaritySign::Negative),
        ("切勿", PolaritySign::Negative),
        ("弃用", PolaritySign::Negative),
        ("废弃", PolaritySign::Negative),
        ("放弃", PolaritySign::Negative),
        ("不支持", PolaritySign::Negative),
        ("拒绝", PolaritySign::Negative),
        ("避免", PolaritySign::Negative),
        ("移除", PolaritySign::Negative),
        ("取消", PolaritySign::Negative),
        ("关闭", PolaritySign::Negative),
        ("允许", PolaritySign::Positive),
        ("启用", PolaritySign::Positive),
        ("开启", PolaritySign::Positive),
        ("支持", PolaritySign::Positive),
        ("必须", PolaritySign::Positive),
        ("应该", PolaritySign::Positive),
        ("需要", PolaritySign::Positive),
        ("采用", PolaritySign::Positive),
        ("保留", PolaritySign::Positive),
        ("默认使用", PolaritySign::Positive),
        ("默认采用", PolaritySign::Positive),
        ("优先使用", PolaritySign::Positive),
        ("固定使用", PolaritySign::Positive),
        ("统一使用", PolaritySign::Positive),
        ("一律使用", PolaritySign::Positive),
        ("推荐", PolaritySign::Positive),
    ];

    const ASCII_RULES: &[(&str, PolaritySign)] = &[
        ("do not use", PolaritySign::Negative),
        ("don't use", PolaritySign::Negative),
        ("must not", PolaritySign::Negative),
        ("should not", PolaritySign::Negative),
        ("use by default", PolaritySign::Positive),
        ("default to", PolaritySign::Positive),
        ("forbidden", PolaritySign::Negative),
        ("forbid", PolaritySign::Negative),
        ("prohibit", PolaritySign::Negative),
        ("disabled", PolaritySign::Negative),
        ("disable", PolaritySign::Negative),
        ("reject", PolaritySign::Negative),
        ("avoid", PolaritySign::Negative),
        ("never", PolaritySign::Negative),
        ("allowed", PolaritySign::Positive),
        ("allow", PolaritySign::Positive),
        ("permit", PolaritySign::Positive),
        ("enabled", PolaritySign::Positive),
        ("enable", PolaritySign::Positive),
        ("prefer", PolaritySign::Positive),
        ("always", PolaritySign::Positive),
        ("must", PolaritySign::Positive),
        ("require", PolaritySign::Positive),
    ];

    let mut neg_hit: Option<(usize, String)> = None;
    let mut pos_hit: Option<(usize, String)> = None;

    for (kw, base_sign) in CJK_RULES {
        if let Some(byte_idx) = lower.find(kw) {
            let effective = if *base_sign == PolaritySign::Positive && has_negation_prefix(&lower, byte_idx)
            {
                PolaritySign::Negative
            } else {
                *base_sign
            };
            match effective {
                PolaritySign::Negative if neg_hit.is_none() => {
                    neg_hit = Some((byte_idx, slice_with_neg_prefix(&lower, byte_idx, kw)));
                }
                PolaritySign::Positive if pos_hit.is_none() => {
                    pos_hit = Some((byte_idx, (*kw).to_string()));
                }
                _ => {}
            }
        }
    }

    for (kw, base_sign) in ASCII_RULES {
        if let Some(byte_idx) = find_ascii_word(&lower, kw) {
            let effective = if *base_sign == PolaritySign::Positive && has_negation_prefix(&lower, byte_idx)
            {
                PolaritySign::Negative
            } else {
                *base_sign
            };
            match effective {
                PolaritySign::Negative if neg_hit.is_none() => {
                    neg_hit = Some((byte_idx, slice_with_neg_prefix(&lower, byte_idx, kw)));
                }
                PolaritySign::Positive if pos_hit.is_none() => {
                    pos_hit = Some((byte_idx, (*kw).to_string()));
                }
                _ => {}
            }
        }
    }

    // If a prohibition modifier governs an action verb in the same clause (e.g. "禁止在...开启..."),
    // the clause's polarity is Negative; if separated by a clause boundary/contrast marker, treat as mixed.
    match (neg_hit, pos_hit) {
        (Some((idx, n)), None) => Some(PolarityHit {
            sign: PolaritySign::Negative,
            term: n,
            byte_idx: idx,
        }),
        (None, Some((idx, p))) => Some(PolarityHit {
            sign: PolaritySign::Positive,
            term: p,
            byte_idx: idx,
        }),
        (Some((neg_idx, n)), Some((pos_idx, _))) if neg_idx < pos_idx => {
            let span = lower.get(neg_idx..pos_idx).unwrap_or("");
            let has_clause_break = [
                "，", ",", "；", ";", "。", ".", "但", "不过", "除非", "except", "however",
                "unless",
            ]
            .iter()
            .any(|sep| span.contains(sep));
            if has_clause_break {
                None
            } else {
                Some(PolarityHit {
                    sign: PolaritySign::Negative,
                    term: n,
                    byte_idx: neg_idx,
                })
            }
        }
        (Some((neg_idx, n)), Some((pos_idx, p))) if pos_idx < neg_idx => {
            let span = lower.get(pos_idx..neg_idx).unwrap_or("");
            let has_clause_break = [
                "，", ",", "；", ";", "。", ".", "但", "不过", "除非", "except", "however",
                "unless",
            ]
            .iter()
            .any(|sep| span.contains(sep));
            if !has_clause_break && super::contradiction_clause::is_deontic_modal(&p) {
                Some(PolarityHit {
                    sign: PolaritySign::Negative,
                    term: n,
                    byte_idx: neg_idx,
                })
            } else {
                None
            }
        }
        (Some(_), Some(_)) | (None, None) => None,
    }
}

fn extract_clause_at(text: &str, approx_byte_idx: usize) -> &str {
    let idx = approx_byte_idx.min(text.len());
    let mut safe_idx = idx;
    while safe_idx > 0 && !text.is_char_boundary(safe_idx) {
        safe_idx -= 1;
    }
    let is_sep = |c: char| matches!(c, '，' | ',' | '；' | ';' | '。' | '！' | '!' | '？' | '?' | '\n');
    let mut start = text[..safe_idx]
        .rfind(is_sep)
        .map(|i| i + text[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    let mut end = text[safe_idx..]
        .find(is_sep)
        .map(|rel| safe_idx + rel)
        .unwrap_or(text.len());

    // 进一步按中文/英文强转折/并列连词细分，避免“固定使用 PG 5433 且必须启用 TLS”被视作同一子句。
    for conn in ["并且", "但是", "而且", "且", "但"] {
        if let Some(rel) = text[start..safe_idx].rfind(conn) {
            let cand = start + rel + conn.len();
            if cand <= safe_idx && text.is_char_boundary(cand) {
                start = cand;
            }
        }
        if let Some(rel) = text[safe_idx..end].find(conn) {
            let cand = safe_idx + rel;
            if cand > safe_idx && text.is_char_boundary(cand) {
                end = cand;
            }
        }
    }
    text[start..end].trim()
}

fn has_negation_prefix(text: &str, byte_idx: usize) -> bool {
    let prefix = &text[..byte_idx];
    let trimmed = prefix.trim_end();
    if let Some(last_ch) = trimmed.chars().next_back() {
        if matches!(last_ch, '不' | '未' | '非' | '别' | '勿' | '无') {
            return true;
        }
    }
    let lower_trimmed = trimmed.to_ascii_lowercase();
    ["not", "no", "never", "don't", "do not", "should not", "must not", "cannot", "can't"]
        .iter()
        .any(|neg| {
            lower_trimmed == *neg
                || lower_trimmed
                    .strip_suffix(neg)
                    .is_some_and(|rest| rest.chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric()))
        })
}

fn slice_with_neg_prefix(text: &str, byte_idx: usize, kw: &str) -> String {
    let prefix = &text[..byte_idx];
    if let Some(last_ch) = prefix.chars().next_back() {
        if matches!(last_ch, '不' | '未' | '非' | '别' | '勿' | '无') {
            return format!("{last_ch}{kw}");
        }
    }
    kw.to_string()
}

pub(super) fn find_ascii_word(lower_text: &str, word: &str) -> Option<usize> {
    let mut start = 0usize;
    while let Some(rel) = lower_text[start..].find(word) {
        let abs = start + rel;
        let end = abs + word.len();
        let left_ok = abs == 0
            || !lower_text[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let right_ok = end == lower_text.len()
            || !lower_text[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if left_ok && right_ok {
            return Some(abs);
        }
        start = abs + 1;
    }
    None
}



fn extract_kv_pairs(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();

    let polarity = extract_polarity(text);

    // 1. Explicit ports ("端口 8000", "端口: 8000", "port 8000", "port=8000", "port: 8000")
    // Only treat prose port references as config assignments when not framed as a permission/prohibition statement.
    if polarity.is_none() {
        for port in extract_explicit_ports(text) {
            map.entry("port".to_string()).or_default().push(port);
        }
    }

    // 2. Explicit ASCII key=value / key: value pairs (ignoring URL schemes and timestamps).
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'=' || bytes[i] == b':' {
            // Skip URL `://`
            if bytes[i] == b':' && text[i..].starts_with("://") {
                i += 3;
                continue;
            }
            if let Some((raw_key, raw_val, next_i)) = extract_ascii_kv_at(text, i) {
                let norm_key = raw_key.to_ascii_lowercase();
                let norm_val = normalize_config_value(&raw_val);
                let skip_negated_port = norm_key == "port"
                    && polarity.as_ref().is_some_and(|p| p.sign == PolaritySign::Negative);
                if !is_ignored_kv_key(&norm_key) && !norm_val.is_empty() && !skip_negated_port {
                    let vals = map.entry(norm_key).or_default();
                    if !vals.contains(&norm_val) {
                        vals.push(norm_val);
                    }
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }

    // 3. Common CJK configuration keys ("超时时间: 5s", "默认分支=main", "数据库: postgresql")
    const CJK_KEYS: &[(&str, &str)] = &[
        ("超时时间", "timeout"),
        ("超时", "timeout"),
        ("最大连接数", "max_connections"),
        ("连接池", "pool_size"),
        ("默认端口", "port"),
        ("监听端口", "port"),
        ("端口", "port"),
        ("默认数据库", "database"),
        ("数据库", "database"),
        ("默认分支", "default_branch"),
        ("日志级别", "log_level"),
    ];
    for (cjk_key, norm_key) in CJK_KEYS {
        let mut start = 0usize;
        while let Some(rel) = text[start..].find(cjk_key) {
            let after_idx = start + rel + cjk_key.len();
            let rest = text[after_idx..].trim_start();
            let rest_after_sep = rest
                .strip_prefix(':')
                .or_else(|| rest.strip_prefix('：'))
                .or_else(|| rest.strip_prefix('='));
            if let Some(after_sep) = rest_after_sep {
                let token: String = after_sep
                    .trim_start()
                    .chars()
                    .take_while(|c| {
                        !c.is_whitespace() && !matches!(c, '，' | '。' | '；' | ',' | ';')
                    })
                    .collect();
                let val = normalize_config_value(&token);
                if !val.is_empty() {
                    let vals = map.entry((*norm_key).to_string()).or_default();
                    if !vals.contains(&val) {
                        vals.push(val);
                    }
                }
            }
            start = after_idx;
        }
    }

    map
}

fn extract_ascii_kv_at(text: &str, sep_idx: usize) -> Option<(String, String, usize)> {
    let before = text[..sep_idx].trim_end();
    let key_rev: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .collect();
    let key: String = key_rev.chars().rev().collect();
    if key.len() < 2
        || key.len() > 48
        || !key.chars().any(|c| c.is_ascii_alphabetic())
        || key.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }

    // Ensure key starts on token boundary
    let key_start = before.len().saturating_sub(key.len());
    if key_start > 0 {
        let prev = before[..key_start].chars().next_back()?;
        if prev.is_ascii_alphanumeric() || matches!(prev, '_' | '-' | '.') {
            return None;
        }
    }

    let after = &text[sep_idx + 1..];
    // For `:`, require separator space or simple value token (skip prose sentences after spaces).
    let trimmed_after = after.trim_start();
    if trimmed_after.is_empty() {
        return None;
    }
    let val: String = trimmed_after
        .chars()
        .take_while(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':')
        })
        .take(64)
        .collect();
    if val.is_empty() {
        return None;
    }
    // Reject `http://` or RFC3339 date-time prefixes
    if val.starts_with("//") {
        return None;
    }
    let consumed = (after.len() - trimmed_after.len()) + val.len();
    Some((key, val, sep_idx + 1 + consumed))
}

fn is_ignored_kv_key(norm_key: &str) -> bool {
    matches!(
        norm_key,
        "http"
            | "https"
            | "ftp"
            | "ws"
            | "wss"
            | "file"
            | "id"
            | "note"
            | "warning"
            | "todo"
            | "tip"
            | "duration"
            | "elapsed"
            | "elapsed_ms"
            | "elapsed_us"
            | "latency"
            | "exit_code"
            | "code"
            | "count"
            | "total"
            | "lines"
            | "bytes"
            | "size"
            | "offset"
            | "timestamp"
            | "time"
            | "date"
            | "dry_run"
            | "session"
            | "pid"
            | "preview"
            | "command"
            | "output"
            | "result"
            | "reason"
            | "phase"
            | "error"
            | "err"
    ) || norm_key.starts_with("t") && norm_key.len() == 3 && norm_key[1..].chars().all(|c| c.is_ascii_digit())
}

fn normalize_config_value(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';' | '.' | ')' | '('))
        .to_ascii_lowercase()
}

pub(super) fn extract_explicit_ports(text: &str) -> BTreeSet<String> {
    let mut ports = BTreeSet::new();
    let lower = text.to_lowercase();

    for marker in ["端口", "port", "listen"] {
        let mut pos = 0usize;
        while let Some(rel) = lower[pos..].find(marker) {
            let abs = pos + rel;
            let after_idx = abs + marker.len();
            let rest = &lower[after_idx..];
            // Scan at most 16 bytes after marker for `:`, `=`, spaces, and a 2-5 digit port
            let window: String = rest.chars().take(16).collect();
            let mut digits = String::new();
            let mut started = false;
            for ch in window.chars() {
                if ch.is_ascii_digit() {
                    started = true;
                    digits.push(ch);
                } else if started {
                    break;
                } else if !matches!(ch, ':' | '：' | '=' | ' ' | '\t' | '为') {
                    // Unrelated text between keyword and number (except simple connectors)
                    if !ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            if let Ok(port_num) = digits.parse::<u32>() {
                if (80..=65535).contains(&port_num) {
                    ports.insert(digits);
                }
            }
            pos = after_idx;
        }
    }
    ports
}

pub(super) fn extract_strong_anchors(text: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let lower = text.to_lowercase();
    let mut current = String::new();

    for ch in lower.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/' | '.') {
            current.push(ch);
        } else if !current.is_empty() {
            let trimmed = current.trim_matches(|c| matches!(c, '.' | '-' | '/'));
            if is_strong_ascii_anchor(trimmed) {
                set.insert(trimmed.to_string());
            }
            current.clear();
        }
    }
    set
}

fn is_strong_ascii_anchor(token: &str) -> bool {
    if token.len() < 3 {
        return false;
    }
    if token.chars().all(|c| c.is_ascii_digit()) {
        // Accept 3-5 digit numbers like ports (8000, 5432, 3000) or HTTP status codes.
        return (3..=5).contains(&token.len());
    }
    !matches!(
        token,
        "the"
            | "and"
            | "for"
            | "with"
            | "from"
            | "that"
            | "this"
            | "use"
            | "using"
            | "used"
            | "must"
            | "not"
            | "allow"
            | "allowed"
            | "forbid"
            | "forbidden"
            | "enable"
            | "enabled"
            | "disable"
            | "disabled"
            | "avoid"
            | "prefer"
            | "never"
            | "always"
            | "service"
            | "local"
            | "true"
            | "false"
    )
}

fn is_significant_value_anchor(val: &str) -> bool {
    val.len() >= 2 && !matches!(val, "0" | "1" | "on" | "off" | "yes" | "no")
}

pub(super) fn extract_cjk_content_bigrams(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut run: Vec<char> = Vec::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if is_cjk_char(ch) {
            run.push(ch);
        } else if !run.is_empty() {
            for win in run.windows(2) {
                let bg: String = win.iter().collect();
                if !is_cjk_stop_bigram(&bg) {
                    out.insert(bg);
                }
            }
            run.clear();
        }
    }
    out
}

fn extract_cjk_search_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut run = String::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if is_cjk_char(ch) {
            run.push(ch);
        } else if !run.is_empty() {
            let trimmed = strip_polarity_noise(&run);
            if trimmed.chars().count() >= 2 {
                let clipped: String = trimmed.chars().take(6).collect();
                chunks.push(clipped);
            }
            run.clear();
        }
    }
    chunks
}

fn strip_polarity_noise(run: &str) -> String {
    let mut s = run.to_string();
    for noise in [
        "禁止使用",
        "允许使用",
        "不要使用",
        "必须使用",
        "不能使用",
        "不允许",
        "禁止",
        "允许",
        "启用",
        "禁用",
        "进行",
        "启动",
        "本地",
        "必须",
        "不要",
        "应该",
    ] {
        s = s.replace(noise, "");
    }
    s
}

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

fn is_cjk_stop_bigram(bg: &str) -> bool {
    matches!(
        bg,
        "禁止"
            | "严禁"
            | "允许"
            | "禁用"
            | "启用"
            | "不要"
            | "不能"
            | "必须"
            | "需要"
            | "应该"
            | "可以"
            | "使用"
            | "进行"
            | "启动"
            | "用于"
            | "以及"
            | "或者"
            | "通过"
            | "采用"
            | "放弃"
            | "废弃"
            | "移除"
            | "保留"
            | "关闭"
            | "开启"
            | "拒绝"
            | "接受"
    )
}

pub(crate) fn extract_fact_key_tag(tags: &[String]) -> Option<&str> {
    tags.iter().find_map(|t| {
        t.strip_prefix("fact_key:")
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

pub(crate) fn should_skip_disjoint_fact_key_polarity(
    tags_a: &[String],
    tags_b: &[String],
    reason: &str,
) -> bool {
    if !reason.starts_with("语义对立冲突") {
        return false;
    }
    match (extract_fact_key_tag(tags_a), extract_fact_key_tag(tags_b)) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cjk_port_polarity_conflict_and_preserves_reason_keyword() {
        let a = "禁止使用端口 8000 进行本地开发";
        let b = "允许使用端口 8000 启动测试服务";
        let m = detect_contradiction_match(a, b).expect("should detect contradiction");
        assert_eq!(m.kind, ContradictionKind::PolarityConflict);
        assert!(m.reason.contains("禁止"), "reason was: {}", m.reason);
        assert!(m.shared_anchors.iter().any(|x| x == "8000"));
    }

    #[test]
    fn detects_config_key_value_conflict() {
        let a = "生产数据库连接池配置 pg_pool_max=20，避免连接风暴";
        let b = "更新配置建议 pg_pool_max=100 以提升并发吞吐";
        let m = detect_contradiction_match(a, b).expect("should detect config conflict");
        assert_eq!(m.kind, ContradictionKind::ConfigValueConflict);
        assert!(m.reason.contains("pg_pool_max"));
    }

    #[test]
    fn detects_port_config_value_conflict_same_service() {
        let a = "api-gateway 监听端口: 8080";
        let b = "api-gateway 监听端口: 9090";
        let m = detect_contradiction_match(a, b).expect("should detect port conflict");
        assert_eq!(m.kind, ContradictionKind::ConfigValueConflict);
    }

    #[test]
    fn skips_unrelated_topics_even_with_opposite_polarity() {
        let a = "禁止在 SQL 拼接中使用未转义用户输入";
        let b = "允许在前端组件中使用 CSS Grid 布局";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn skips_disjoint_env_scopes() {
        let a = "生产环境禁止开启 SQL 调试慢日志打印";
        let b = "开发环境允许开启 SQL 调试慢日志打印";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn skips_compatible_refinement_when_no_opposing_polarity() {
        let a = "数据库连接池 pg_pool_max=20";
        let b = "数据库连接池 pg_pool_max=20，且建议开启 idle_timeout=60s";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn handles_negation_prefix_so_double_negation_does_not_conflict() {
        let a = "禁止使用端口 8000 进行本地调试";
        let b = "不允许使用端口 8000 启动临时服务";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn skips_explicit_different_ports_even_with_opposite_polarity() {
        let a = "禁止使用端口 8000 启动网关服务";
        let b = "允许使用端口 9000 启动网关服务";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn skips_self_transition_narrative_referencing_old_and_new_values() {
        let a = "超时配置 timeout=5s";
        let b = "已将 timeout 从 5s 改为 timeout=30s";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn handles_deprecated_and_support_opposites() {
        assert!(detect_contradiction_match(
            "该模块不支持 SQLite FTS3 引擎",
            "该模块默认支持 SQLite FTS3 引擎",
        )
        .is_some());
        assert!(detect_contradiction_match(
            "弃用旧版 HTTPv1 网关代理方案",
            "生产网关推荐采用 HTTPv1 代理方案",
        )
        .is_some());
    }

    #[test]
    fn ignores_url_scheme_colon_in_kv_parser() {
        let a = "文档地址 https://example.com/a/b";
        let b = "镜像地址 https://mirror.example.org/x/y";
        assert!(detect_contradiction_match(a, b).is_none());
    }

    #[test]
    fn extracts_search_anchors_for_cjk_and_ascii_config() {
        let anchors = extract_search_anchors("禁止在 api-gateway 使用端口 8000 进行调试");
        assert!(anchors.iter().any(|a| a == "8000"));
        assert!(anchors.iter().any(|a| a == "api-gateway"));
    }

    #[test]
    fn ignores_runtime_telemetry_kv_fields_like_duration() {
        assert!(detect_contradiction_match("Duration: 2m2s", "Duration: 1m2s").is_none());
        assert!(detect_contradiction_match(
            "cargo test elapsed_ms=120 exit_code=0 lines=40",
            "cargo test elapsed_ms=350 exit_code=1 lines=95",
        )
        .is_none());
    }

    #[test]
    fn skips_sleep_summary_and_pairwise_error_fix_records() {
        assert!(detect_contradiction_match(
            "[sleep_summary:daily] 禁止使用端口 8000 进行测试",
            "[sleep_summary:weekly] 允许使用端口 8000 进行测试",
        )
        .is_none());
        assert!(detect_contradiction_match(
            "[sleep_summary:daily] api-gateway port=8080",
            "api-gateway port=9090",
        )
        .is_none());
        assert!(detect_contradiction_match(
            "[Error->Fix] cargo clippy failed with port=8080 Duration: 2m2s",
            "[Error->Fix] cargo clippy failed with port=9090 Duration: 1m2s",
        )
        .is_none());
    }

    #[test]
    fn still_detects_real_port_and_timeout_config_conflicts() {
        assert!(detect_contradiction_match("api-gateway port=8080", "api-gateway port=9090").is_some());
        assert!(detect_contradiction_match("rpc client timeout=5s", "rpc client timeout=30s").is_some());
    }

    #[test]
    fn skips_multi_clause_cjk_false_positive_with_different_polarity_objects() {
        let wave34 = "坚持 0 新顶层 MCP 工具膨胀，反纸上谈兵，必须先实测再写代码";
        let rfc27 = "同样坚持 0 新顶层 MCP 工具膨胀，反纸上谈兵，拒绝把领域知识硬编码进内核";
        assert!(
            detect_contradiction_match(wave34, rfc27).is_none(),
            "unrelated polarity objects sharing slogans must not trigger contradiction"
        );
        // True same-topic polarity conflict must still be caught.
        assert!(
            detect_contradiction_match("必须开启 WAL 模式", "禁止开启 WAL 模式").is_some(),
            "same-topic WAL polarity conflict must still trigger"
        );
    }

    #[test]
    fn skips_port_ban_vs_tls_requirement_false_positive() {
        let a = "生产主库不再连接端口 5432，禁止再连接 5432";
        let b = "权威裁决：生产主库固定使用 PostgreSQL 17 端口 5433，且必须启用 TLS 加密连接。";
        assert!(
            detect_contradiction_match(a, b).is_none(),
            "forbidding port 5432 and requiring TLS on port 5433 must not conflict"
        );
    }

    #[test]
    fn detects_default_vs_mixed_clause_sqlite_duckdb_and_compound_deontic_negation() {
        let m_a = "定时报表任务默认使用 SQLite 作为本地存储后端。";
        let m_b = "定时报表任务禁止使用 SQLite 作为本地存储后端，必须使用 DuckDB。";
        assert!(
            detect_contradiction_match(m_a, m_b).is_some(),
            "default SQLite vs mixed-clause forbid SQLite must be detected"
        );
        assert!(
            detect_contradiction_match("生产库必须开启 WAL 归档", "生产库必须关闭 WAL 归档").is_some(),
            "compound deontic negation (必须关闭) must conflict with 必须开启"
        );
    }

    #[test]
    fn guards_all_five_d2_false_positive_pairs() {
        let pairs = [
            ("API 监听端口 8080 禁止公网暴露", "监控面板监听端口 9090 允许内网开放"),
            ("开发环境禁止直连生产库", "开发环境允许连接本地 Docker PostgreSQL"),
            ("旧版 v1 接口已废弃禁用", "新版 v2 接口推荐启用"),
            ("分析只读副本禁止执行写入", "主库节点允许执行写入"),
            ("不推荐在热路径使用全表扫描", "禁止在热路径使用无索引排序"),
        ];
        for (a, b) in pairs {
            assert!(
                detect_contradiction_match(a, b).is_none(),
                "false positive on pair: {a} <> {b}"
            );
        }
    }

    #[test]
    fn detects_same_top_level_polarity_mixed_clause_migration_conflict() {
        let a = "全面迁移到 MySQL 8.0，禁用 PostgreSQL";
        let b = "PostgreSQL 仍为主库，绝不切换到 MySQL 8.0";
        assert!(
            detect_contradiction_match(a, b).is_some(),
            "conflicting MySQL/PostgreSQL migration clauses must be detected"
        );
    }
}
