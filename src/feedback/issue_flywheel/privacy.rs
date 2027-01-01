//! RFC 36 隐私骨架化、跨机稳定指纹与外发 fail-closed 校验

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::PrivacyCounts;

use crate::benchmark::provenance::sha256_hex;
use crate::config::home_dir;
use crate::feedback::evolution_collector::mask_sensitive_paths;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_feature_event_best_effort, record_hook_telemetry_with_storage_best_effort,
    HookTelemetryEvent,
};
use crate::scanner::metadata::SecretRedactor;
use crate::storage::Storage;

fn candidate_metrics_store() -> &'static Mutex<BTreeMap<(String, String), u64>> {
    static STORE: OnceLock<Mutex<BTreeMap<(String, String), u64>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn submission_metrics_store() -> &'static Mutex<BTreeMap<(String, String), u64>> {
    static STORE: OnceLock<Mutex<BTreeMap<(String, String), u64>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub fn record_candidate_metric(category: &str, severity: &str, count: u64) {
    if count == 0 {
        return;
    }
    if let Ok(mut guard) = candidate_metrics_store().lock() {
        *guard
            .entry((category.to_string(), severity.to_string()))
            .or_insert(0) += count;
    }
}

pub fn issue_candidates_metrics_snapshot() -> Vec<(String, String, u64)> {
    candidate_metrics_store()
        .lock()
        .map(|g| {
            g.iter()
                .map(|((cat, sev), cnt)| (cat.clone(), sev.clone(), *cnt))
                .collect()
        })
        .unwrap_or_default()
}

pub fn record_submission_metric(action: &str, outcome: &str) {
    if let Ok(mut guard) = submission_metrics_store().lock() {
        *guard
            .entry((action.to_string(), outcome.to_string()))
            .or_insert(0) += 1;
    }
}

pub fn issue_submissions_metrics_snapshot() -> Vec<(String, String, u64)> {
    submission_metrics_store()
        .lock()
        .map(|g| {
            g.iter()
                .map(|((act, out), cnt)| (act.clone(), out.clone(), *cnt))
                .collect()
        })
        .unwrap_or_default()
}

pub fn outbound_privacy_block_count() -> u64 {
    submission_metrics_store()
        .lock()
        .map(|g| {
            g.iter()
                .filter(|((_, out), _)| out == "privacy_blocked")
                .map(|(_, cnt)| *cnt)
                .sum()
        })
        .unwrap_or(0)
}

const MAX_EVIDENCE_BYTES: usize = 180;
const MAX_NORMALIZED_KEY_CHARS: usize = 64;

/// 提取 `major.minor` 作为跨补丁版本聚合键（如 `1.5.1` -> `1.5`）
pub fn extract_minor_version(version: &str) -> String {
    let clean = version.trim().trim_start_matches('v');
    let mut parts = clean.split('.');
    match (parts.next(), parts.next()) {
        (Some(maj), Some(min)) if !maj.is_empty() && !min.is_empty() => format!("{maj}.{min}"),
        _ => "0.0".to_string(),
    }
}

/// 计算跨机稳定去重指纹：`ab-fp:<12hex>`
pub fn compute_cross_host_fingerprint(
    category: &str,
    component: &str,
    normalized_key: &str,
    version: &str,
) -> String {
    let minor = extract_minor_version(version);
    let material = format!(
        "v1|{}|{}|{}|{}",
        category.trim().to_ascii_lowercase(),
        component.trim().to_ascii_lowercase(),
        normalized_key.trim().to_ascii_lowercase(),
        minor
    );
    let digest = sha256_hex(&material);
    let short = &digest[..12.min(digest.len())];
    format!("ab-fp:{short}")
}

/// 将错误摘要归一化为跨主机稳定的短键（移除路径/IP/邮箱/UUID/数字/引号字面量）
pub fn skeletonize_error_code(raw: &str) -> String {
    let (masked, _) = skeletonize_text_unbounded(raw, None, &[]);
    let mut out = String::with_capacity(MAX_NORMALIZED_KEY_CHARS);
    let mut prev_sep = false;
    let mut chars = masked.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::from("<");
            while let Some(&nc) = chars.peek() {
                chars.next();
                tag.push(nc);
                if nc == '>' || tag.len() >= 16 {
                    break;
                }
            }
            for tc in tag.to_ascii_lowercase().chars() {
                out.push(tc);
            }
            prev_sep = false;
            continue;
        }
        if ch.is_ascii_digit() {
            while let Some(&nc) = chars.peek() {
                if nc.is_ascii_digit() {
                    chars.next();
                } else {
                    break;
                }
            }
            out.push_str("<n>");
            prev_sep = false;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let q = ch;
            let mut found_end = false;
            for nc in chars.by_ref() {
                if nc == q {
                    found_end = true;
                    break;
                }
            }
            if found_end {
                out.push_str("<s>");
                prev_sep = false;
                continue;
            }
        }
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
        if out.len() >= MAX_NORMALIZED_KEY_CHARS {
            break;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "generic".to_string()
    } else if trimmed.len() > MAX_NORMALIZED_KEY_CHARS {
        truncate_utf8_bytes(trimmed, MAX_NORMALIZED_KEY_CHARS).to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_private_or_loopback_ipv4(token: &str) -> bool {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    let mut octs = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        match p.parse::<u8>() {
            Ok(v) => octs[i] = v,
            Err(_) => return false,
        }
    }
    matches!(
        octs,
        [10, _, _, _]
            | [127, _, _, _]
            | [192, 168, _, _]
            | [172, 16..=31, _, _]
            | [169, 254, _, _]
    )
}

fn mask_urls(input: &str) -> (String, usize) {
    let schemes = [
        "postgres://",
        "postgresql://",
        "mysql://",
        "redis://",
        "mongodb://",
        "https://",
        "http://",
    ];
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut count = 0usize;
    while !rest.is_empty() {
        let earliest = schemes
            .iter()
            .filter_map(|s| rest.to_ascii_lowercase().find(s).map(|idx| (idx, s.len())))
            .min_by_key(|(idx, _)| *idx);
        let Some((idx, _)) = earliest else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let end = after
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '}' | '>' | ',' | ';')
            })
            .unwrap_or(after.len());
        out.push_str("<URL>");
        count += 1;
        rest = &after[end..];
    }
    (out, count)
}

fn mask_emails(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut word = String::new();
    let flush = |w: &mut String, o: &mut String, c: &mut usize| {
        if w.is_empty() {
            return;
        }
        if looks_like_email(w) {
            o.push_str("<EMAIL>");
            *c += 1;
        } else {
            o.push_str(w);
        }
        w.clear();
    };
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-' | '@') {
            word.push(ch);
        } else {
            flush(&mut word, &mut out, &mut count);
            out.push(ch);
        }
    }
    flush(&mut word, &mut out, &mut count);
    (out, count)
}

fn looks_like_email(token: &str) -> bool {
    let mut parts = token.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

fn mask_private_ips(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut token = String::new();
    let flush = |t: &mut String, o: &mut String, c: &mut usize| {
        if t.is_empty() {
            return;
        }
        if is_private_or_loopback_ipv4(t) {
            o.push_str("<IP>");
            *c += 1;
        } else {
            o.push_str(t);
        }
        t.clear();
    };
    for ch in input.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            token.push(ch);
        } else {
            flush(&mut token, &mut out, &mut count);
            out.push(ch);
        }
    }
    flush(&mut token, &mut out, &mut count);
    (out, count)
}

fn mask_residual_abs_paths(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    for (idx, chunk) in input.split_inclusive(char::is_whitespace).enumerate() {
        let _ = idx;
        let trimmed = chunk.trim_end();
        let ws = &chunk[trimmed.len()..];
        let is_unix_abs = (trimmed.starts_with("/home/")
            || trimmed.starts_with("/Users/")
            || trimmed.starts_with("/root/")
            || trimmed.starts_with("/tmp/")
            || trimmed.starts_with("/var/")
            || trimmed.starts_with("/etc/")
            || trimmed.starts_with("/opt/"))
            && trimmed.len() > 5;
        let is_win_abs = trimmed.len() > 4
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/');
        if is_unix_abs || is_win_abs {
            out.push_str("<PATH>");
            count += 1;
        } else {
            out.push_str(trimmed);
        }
        out.push_str(ws);
    }
    (out, count)
}

pub fn skeletonize_text_unbounded(
    raw: &str,
    home: Option<&Path>,
    workspaces: &[PathBuf],
) -> (String, PrivacyCounts) {
    let mut counts = PrivacyCounts::default();
    let redacted = SecretRedactor::redact_preserving_newlines(raw);
    if redacted != raw {
        counts.secret_redactions += 1;
    }
    let (after_urls, u_hits) = mask_urls(&redacted);
    counts.url_masks += u_hits;
    let (after_paths, p_hits) = mask_sensitive_paths(&after_urls, home, workspaces);
    counts.path_masks += p_hits;
    let (after_abs, abs_hits) = mask_residual_abs_paths(&after_paths);
    counts.path_masks += abs_hits;
    let (after_emails, e_hits) = mask_emails(&after_abs);
    counts.email_masks += e_hits;
    let (after_ips, ip_hits) = mask_private_ips(&after_emails);
    counts.private_ip_masks += ip_hits;
    let (after_pii, pii_stats) = crate::scanner::redactor::redact_enterprise_pii(&after_ips);
    counts.phone_masks += pii_stats.phones;
    counts.ticket_masks += pii_stats.tickets;
    counts.path_masks += pii_stats.paths;
    (after_pii, counts)
}

/// 确定性骨架化与多级脱敏（<= 180 字节）
pub fn skeletonize_text(
    raw: &str,
    home: Option<&Path>,
    workspaces: &[PathBuf],
) -> (String, PrivacyCounts) {
    let (s, counts) = skeletonize_text_unbounded(raw, home, workspaces);
    let single_line = s.replace(['\r', '\n'], " ");
    let compact = single_line.split_whitespace().collect::<Vec<_>>().join(" ");
    let bounded = if compact.len() > MAX_EVIDENCE_BYTES {
        truncate_utf8_bytes(&compact, MAX_EVIDENCE_BYTES).to_string()
    } else {
        compact
    };
    (bounded, counts)
}

/// Fail-closed 外发隐私复检：任意脏特征残留即返回 false
pub fn verify_clean_for_outbound(text: &str, home: Option<&Path>) -> bool {
    if SecretRedactor::redact_preserving_newlines(text) != text {
        return false;
    }
    if let Some(h) = home {
        let hs = h.to_string_lossy();
        if hs.len() > 2 && text.contains(hs.as_ref()) {
            return false;
        }
    }
    if mask_private_ips(text).1 > 0 {
        return false;
    }
    if mask_emails(text).1 > 0 {
        return false;
    }
    let pii = crate::scanner::redactor::detect_enterprise_pii(text);
    pii.phones == 0 && pii.tickets == 0 && pii.paths == 0
}

/// 热路径轻量 0-Token 摩擦发射器（先骨架化再复用 `hook_telemetry`，零新表/测试进程默认跳过）
pub fn record_friction_signal_best_effort(
    kind: &str,
    brain_client: &str,
    component: &str,
    action_kind: &str,
    raw_detail: &str,
) {
    let home = Some(home_dir());
    let (skeleton, _) = skeletonize_text(raw_detail, home.as_deref(), &[]);
    record_feature_event_best_effort(
        kind,
        brain_client,
        component,
        action_kind,
        "observed",
        &skeleton,
    );
}

/// 热路径轻量 0-Token 摩擦发射器（直接写入调用方 `storage`，兼容隔离 E2E 库与多实例）
pub fn record_friction_signal_with_storage_best_effort(
    storage: &Storage,
    friction_kind: &str,
    brain_client: &str,
    component: &str,
    action_kind: &str,
    raw_detail: &str,
) {
    let home = Some(home_dir());
    let (skeleton, _) = skeletonize_text(raw_detail, home.as_deref(), &[]);
    let detail = truncate_utf8_bytes(&format!("kind={friction_kind} {skeleton}"), 220);
    let ev = HookTelemetryEvent {
        kind: "issue_friction".to_string(),
        brain_client: brain_client.to_string(),
        tool_name: component.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: "observed".to_string(),
        detail,
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

/// 抽取 CLI 参数骨架（仅子命令词与 `--flag` 名，零参数值/路径泄漏）
pub fn extract_cli_arg_skeleton(args: &[String]) -> String {
    let start = match args.first().map(String::as_str) {
        Some(a)
            if a == "agent-body"
                || a.contains('/')
                || a.contains('\\')
                || a.ends_with(".exe") =>
        {
            1
        }
        _ => 0,
    };
    let mut subcmds = Vec::new();
    let mut flags = Vec::new();
    let mut seen_flag = false;
    for tok in args.iter().skip(start) {
        if tok == "--" {
            break;
        }
        if let Some(rest) = tok.strip_prefix("--") {
            seen_flag = true;
            let name = rest.split('=').next().unwrap_or(rest);
            let flag_tok = format!("--{name}");
            if !name.is_empty()
                && name.len() <= 32
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                && flags.len() < 8
                && !flags.contains(&flag_tok)
            {
                flags.push(flag_tok);
            }
        } else if tok.starts_with('-') {
            seen_flag = true;
            if tok.len() == 2
                && tok.as_bytes()[1].is_ascii_alphabetic()
                && flags.len() < 8
                && !flags.contains(tok)
            {
                flags.push(tok.clone());
            }
        } else if !seen_flag
            && subcmds.len() < 2
            && !tok.is_empty()
            && tok.len() <= 24
            && tok.as_bytes()[0].is_ascii_lowercase()
            && tok
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            && SecretRedactor::redact_preserving_newlines(tok) == *tok
        {
            subcmds.push(tok.clone());
        }
    }
    let mut parts = subcmds;
    parts.extend(flags);
    if parts.is_empty() {
        "cli_unknown".to_string()
    } else {
        parts.join(" ")
    }
}

/// 抽取 JSON 参数顶层 Key 名骨架（绝不读取任何 Value）
pub fn extract_json_keys_skeleton(val: &serde_json::Value) -> Vec<String> {
    let Some(obj) = val.as_object() else {
        return Vec::new();
    };
    let mut keys: Vec<String> = obj
        .keys()
        .take(24)
        .map(|k| truncate_utf8_bytes(k.trim(), 32).to_string())
        .filter(|k| !k.is_empty())
        .collect();
    keys.sort();
    keys
}

#[cfg(test)]
mod tests {
    use super::extract_cli_arg_skeleton;

    #[test]
    fn wave12_skeleton_keeps_short_flags_and_alnum_subcmds() {
        let args: Vec<String> = ["agent-body", "body", "wave5_cmd", "-n", "10", "--days=14"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(extract_cli_arg_skeleton(&args), "body wave5_cmd -n --days");

        let secret_args: Vec<String> = [
            "agent-body",
            "-h",
            "/etc/passwd",
            "--token=sk-1234567890123456789012",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(extract_cli_arg_skeleton(&secret_args), "-h --token");
    }
}

