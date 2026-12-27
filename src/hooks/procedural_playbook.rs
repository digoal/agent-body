//! 海马体 → 小脑动态程序性记忆桥接 (`procedural_playbook`)
//!
//! 零新表 / 零新 SPI / 零新 MCP 工具：
//! 1. 失败兜底 (`lookup_dynamic_playbook`)：当静态 AOPCC 规则未命中时，从 `active` 状态的
//!    `auto_error_fix` / `procedural_playbook` 记忆中按 `cmd:<sig>` + 错误词元重合度检索，
//!    自动过滤 `evidence_drifted` / 过期记忆，命中后调用 `storage.touch_memories_accessed`
//!    形成真实复用闭环 (`B3 mem_reuse` + `C4 AOPCC`)。
//! 2. 执行前轻提示 (`lookup_pre_command_host_tip`)：按工作区 + `cmd:<sig>` + 高置信度
//!    （`>= 0.70`）在单会话内最多提示 1 次历史排障经验，避免重复踩坑与上下文刷屏。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::config::Config;
use crate::hooks::cognitive_loop::{derive_workspace_slug, normalize_command_signature};
use crate::hooks::diagnoser::FailureRecoveryPrescription;
use crate::storage::models::MemoryRecord;
use crate::storage::Storage;

const MAX_ACTIVE_CANDIDATES: usize = 150;
const MIN_PRE_TIP_CONFIDENCE: f32 = 0.70;
const MAX_SEEN_KEYS_PER_SESSION: usize = 64;

const STOPWORDS: &[&str] = &[
    "error", "failed", "failure", "command", "exited", "status", "code", "with", "from", "that",
    "this", "into", "when", "have", "been", "were", "your", "path", "file", "line", "info",
    "warn", "debug", "true", "false", "none", "some", "cargo", "test", "make", "bash", "exit",
];

fn extract_cmd(args: &Value) -> &str {
    args.get("command")
        .or_else(|| args.get("CommandLine"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
}

fn is_live_playbook_memory(rec: &MemoryRecord, now: DateTime<Utc>) -> bool {
    if rec.status != "active" {
        return false;
    }
    if rec.tags.iter().any(|t| t == "evidence_drifted") {
        return false;
    }
    if let Some(exp) = rec.expires_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(exp_dt) = DateTime::parse_from_rfc3339(exp) {
            if exp_dt.with_timezone(&Utc) <= now {
                return false;
            }
        }
    }
    rec.tags
        .iter()
        .any(|t| t == "auto_error_fix" || t == "procedural_playbook")
}

fn cmd_tag_for(cmd_sig: &str) -> String {
    format!("cmd:{}", cmd_sig.replace(' ', "_"))
}

fn is_high_signal_error_code(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    bytes.len() == 5
        && (bytes[0] == b'e' || bytes[0] == b'E')
        && bytes[1..].iter().all(|b| b.is_ascii_digit())
}

fn extract_error_tokens(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for raw in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
        let tok = raw.trim_matches(|c: char| c == '-' || c == '_').to_ascii_lowercase();
        if tok.len() < 4 || STOPWORDS.contains(&tok.as_str()) {
            continue;
        }
        if tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        out.insert(tok);
    }
    out
}

fn overlap_metrics(err_lower: &str, err_tokens: &HashSet<String>, mem: &MemoryRecord) -> (usize, bool) {
    let haystack = format!(
        "{}\n{}",
        mem.summary.as_deref().unwrap_or(""),
        mem.content
    )
    .to_ascii_lowercase();
    let mem_tokens = extract_error_tokens(&haystack);
    let mut common = 0usize;
    let mut has_strong_code = false;
    for tok in err_tokens {
        if mem_tokens.contains(tok) {
            common += 1;
            if is_high_signal_error_code(tok) {
                has_strong_code = true;
            }
        }
    }
    let phrase_hit = [
        "permission denied",
        "no such file",
        "address already in use",
        "connection refused",
        "out of memory",
        "broken pipe",
    ]
    .iter()
    .any(|p| err_lower.contains(p) && haystack.contains(p));
    (common, has_strong_code || phrase_hit)
}

fn extract_recovery_actions(mem: &MemoryRecord) -> Vec<String> {
    let mut actions = Vec::new();
    let file_hints: Vec<String> = mem
        .tags
        .iter()
        .filter_map(|t| t.strip_prefix("evidence:").or_else(|| t.strip_prefix("file:")))
        .filter(|s| !s.is_empty())
        .take(3)
        .map(|s| s.to_string())
        .collect();
    if !file_hints.is_empty() {
        actions.push(format!("优先检查历史修复文件: {}", file_hints.join(", ")));
    }
    if let Some(summary) = mem.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        actions.push(format!("历史有效经验: {}", truncate_chars(summary, 140)));
    } else if !mem.content.trim().is_empty() {
        actions.push(format!(
            "历史有效经验: {}",
            truncate_chars(mem.content.trim(), 140)
        ));
    }
    actions.push(format!(
        "可调用 `body_memory_search` 查看完整记录 `{}` 并确认当前环境是否一致",
        mem.id
    ));
    actions.truncate(3);
    actions
}

/// 当静态 AOPCC 规则未命中时，从历史 `auto_error_fix` / `procedural_playbook` 记忆中动态召回修复处方。
pub(crate) fn lookup_dynamic_playbook(
    storage: &Storage,
    _tool_name: &str,
    args: &Value,
    err_lower: &str,
    combined_err: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let cmd = extract_cmd(args);
    if cmd.is_empty() {
        return None;
    }
    let cmd_sig = normalize_command_signature(cmd);
    if cmd_sig.is_empty() {
        return None;
    }
    let cmd_tag = cmd_tag_for(&cmd_sig);
    let err_tokens = extract_error_tokens(combined_err);
    if err_tokens.is_empty() {
        return None;
    }

    let now = Utc::now();
    let active = storage.list_all_active_memories(MAX_ACTIVE_CANDIDATES).ok()?;
    let mut best: Option<(usize, u32, i64, MemoryRecord)> = None;

    for rec in active {
        if !is_live_playbook_memory(&rec, now) {
            continue;
        }
        if !rec.tags.iter().any(|t| t == &cmd_tag) {
            continue;
        }
        let (common, strong_hit) = overlap_metrics(err_lower, &err_tokens, &rec);
        if common < 2 && !strong_hit {
            continue;
        }
        let conf_score = (rec.confidence.clamp(0.0, 1.0) * 1000.0) as u32;
        let rank = (common + usize::from(strong_hit) * 2, conf_score, rec.access_count);
        let replace = match &best {
            None => true,
            Some((b_ov, b_cf, b_acc, _)) => rank > (*b_ov, *b_cf, *b_acc),
        };
        if replace {
            best = Some((rank.0, rank.1, rank.2, rec));
        }
    }

    let (_, _, _, matched) = best?;
    if let Err(e) = storage.touch_memories_accessed(&[matched.id.as_str()]) {
        eprintln!(
            "[ProceduralPlaybook][WARN] 更新记忆复用计数失败 (id={}): {}",
            matched.id, e
        );
    }

    let summary = matched
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| matched.content.trim());

    Some(FailureRecoveryPrescription {
        failure_kind: "DYNAMIC_PROCEDURAL_PLAYBOOK".to_string(),
        target: format!("playbook:{}", matched.id),
        root_cause: format!(
            "命中历史已验证排障经验 `{}`（命令族 `{}`）：{}",
            matched.id,
            cmd_sig,
            truncate_chars(summary, 120)
        ),
        recovery_actions: extract_recovery_actions(&matched),
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn is_trivial_readonly_cmd(cmd_sig: &str) -> bool {
    let first = cmd_sig.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "ls" | "pwd" | "echo" | "cat" | "head" | "tail" | "wc" | "rg" | "grep" | "which" | "env"
    ) || cmd_sig == "git status"
        || cmd_sig == "git log"
        || cmd_sig == "git diff"
}

fn seen_cache_path(cfg: &Config, conv_id: &str) -> PathBuf {
    let safe: String = conv_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let dir = cfg.effective_temp_dir().join("pre_tip_seen");
    dir.join(format!("{safe}.json"))
}

fn mark_tip_seen_once(cfg: &Config, conv_id: &str, cmd_sig: &str) -> bool {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return true;
    }
    let path = seen_cache_path(cfg, conv_id);
    let mut seen: Vec<String> = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default();
    if seen.iter().any(|s| s == cmd_sig) {
        return false;
    }
    seen.push(cmd_sig.to_string());
    if seen.len() > MAX_SEEN_KEYS_PER_SESSION {
        let drop_n = seen.len() - MAX_SEEN_KEYS_PER_SESSION;
        seen.drain(0..drop_n);
    }
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!(
                "[ProceduralPlaybook][WARN] 创建提示去重目录失败 ({}): {}",
                parent.display(),
                e
            );
            return true;
        }
    }
    if let Ok(json) = serde_json::to_string(&seen) {
        if let Err(e) = fs::write(&path, json) {
            eprintln!(
                "[ProceduralPlaybook][WARN] 写入提示去重缓存失败 ({}): {}",
                path.display(),
                e
            );
        }
    }
    true
}

/// 在 PreToolUse 放行高频命令前，按工作区 + 命令家族单会话去重提醒 1 次高置信历史排障经验。
pub(crate) fn lookup_pre_command_host_tip(
    cfg: &Config,
    storage: &Storage,
    conv_id: &str,
    cmd: &str,
    cwd: Option<&str>,
) -> Option<String> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    let cmd_sig = normalize_command_signature(cmd);
    if cmd_sig.is_empty() || is_trivial_readonly_cmd(&cmd_sig) {
        return None;
    }

    let cmd_tag = cmd_tag_for(&cmd_sig);
    let ws_tag = cwd
        .and_then(|c| Path::new(c).to_str())
        .map(|s| format!("scope:workspace:{}", derive_workspace_slug(Some(s))));

    let now = Utc::now();
    let active = storage.list_all_active_memories(MAX_ACTIVE_CANDIDATES).ok()?;
    let mut best: Option<(bool, u32, i64, MemoryRecord)> = None;

    for rec in active {
        if rec.confidence < MIN_PRE_TIP_CONFIDENCE || !is_live_playbook_memory(&rec, now) {
            continue;
        }
        if !rec.tags.iter().any(|t| t == &cmd_tag) {
            continue;
        }
        let ws_match = match &ws_tag {
            Some(wt) => rec.tags.iter().any(|t| t == wt),
            None => false,
        };
        let has_ws_scope = rec.tags.iter().any(|t| t.starts_with("scope:workspace:"));
        if has_ws_scope && !ws_match && ws_tag.is_some() {
            continue;
        }
        let rank = (ws_match, (rec.confidence * 1000.0) as u32, rec.access_count);
        let replace = match &best {
            None => true,
            Some((b_ws, b_cf, b_acc, _)) => rank > (*b_ws, *b_cf, *b_acc),
        };
        if replace {
            best = Some((rank.0, rank.1, rank.2, rec));
        }
    }

    let (_, _, _, matched) = best?;
    if !mark_tip_seen_once(cfg, conv_id, &cmd_sig) {
        return None;
    }
    let summary = matched
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| matched.content.trim());
    Some(format!(
        "[宿主经验提示 | {}] 曾解决 `{}` 类似故障：{}",
        matched.id,
        cmd_sig,
        truncate_chars(summary, 110)
    ))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let single_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let cut: String = single_line
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        format!("{}…", cut.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::diagnoser::OptimisticFailureDiagnoser;
    use serde_json::json;
    use tempfile::TempDir;

    fn mk_playbook_mem(id: &str, cmd_sig: &str, summary: &str, content: &str, tags: Vec<&str>) -> MemoryRecord {
        let mut all_tags = vec!["auto_error_fix".to_string(), cmd_tag_for(cmd_sig)];
        all_tags.extend(tags.into_iter().map(|s| s.to_string()));
        MemoryRecord {
            id: id.to_string(),
            memory_type: "experience".to_string(),
            content: content.to_string(),
            summary: Some(summary.to_string()),
            source_agent: Some("hooks_cognitive_loop".to_string()),
            source_session: Some("s-prev".to_string()),
            tags: all_tags,
            weight: 0.8,
            pinned: false,
            status: "active".to_string(),
            embedding: vec![],
            provenance: "auto_error_fix".to_string(),
            confidence: 0.88,
            trust_level: "medium".to_string(),
            expires_at: None,
            last_verified_at: None,
            contradiction_refs: vec![],
            access_count: 0,
            last_accessed_at: None,
            demote_count: 0,
            demote_reason: None,
            demoted_at: None,
        }
    }

    #[test]
    fn test_dynamic_playbook_matches_and_increments_reuse() {
        let storage = Storage::open_in_memory().expect("storage");
        let cmd_sig = normalize_command_signature("cargo test --lib foo");
        storage
            .insert_memory(&mk_playbook_mem(
                "mem-errfix-abc1",
                &cmd_sig,
                "cargo test 报 E0308 mismatched types 时修正返回类型",
                "[Error->Fix] 命令曾失败：error[E0308]: mismatched types in src/lib.rs；修改 src/lib.rs 后通过。",
                vec!["evidence:/tmp/ws/src/lib.rs"],
            ))
            .expect("insert");

        let rx = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &json!({ "command": "cargo test --lib bar" }),
            "error[E0308]: mismatched types expected bool found i32",
        )
        .expect("should match dynamic playbook");
        assert_eq!(rx.failure_kind, "DYNAMIC_PROCEDURAL_PLAYBOOK");
        assert_eq!(rx.target, "playbook:mem-errfix-abc1");
        assert!(rx.recovery_actions.iter().any(|a| a.contains("src/lib.rs")));

        let updated = storage
            .get_memory_by_id("mem-errfix-abc1")
            .expect("get")
            .expect("exists");
        assert!(updated.access_count >= 1, "reuse access_count must increment");
    }

    #[test]
    fn test_drifted_expired_and_unrelated_errors_do_not_match() {
        let storage = Storage::open_in_memory().expect("storage");
        let cmd_sig = normalize_command_signature("cargo test");

        // Drifted memory
        storage
            .insert_memory(&mk_playbook_mem(
                "mem-drifted",
                &cmd_sig,
                "openssl header missing",
                "fatal error openssl/ssl.h missing libssl-dev package",
                vec!["evidence_drifted"],
            ))
            .expect("insert");

        // Expired memory
        let mut expired = mk_playbook_mem(
            "mem-expired",
            &cmd_sig,
            "openssl header missing",
            "fatal error openssl/ssl.h missing libssl-dev package",
            vec![],
        );
        expired.expires_at = Some("2020-01-01T00:00:00Z".to_string());
        storage.insert_memory(&expired).expect("insert");

        assert!(
            OptimisticFailureDiagnoser::diagnose(
                &storage,
                "run_command",
                &json!({ "command": "cargo test" }),
                "fatal error openssl/ssl.h missing libssl-dev package",
            )
            .is_none(),
            "drifted and expired playbooks must not fire"
        );

        // Unrelated error against healthy playbook
        storage
            .insert_memory(&mk_playbook_mem(
                "mem-healthy",
                &cmd_sig,
                "openssl header missing",
                "fatal error openssl/ssl.h missing libssl-dev package",
                vec![],
            ))
            .expect("insert");
        assert!(
            OptimisticFailureDiagnoser::diagnose(
                &storage,
                "run_command",
                &json!({ "command": "cargo test" }),
                "assertion left == right failed in widget_render_spec",
            )
            .is_none(),
            "unrelated error must not false-positive"
        );
    }

    #[test]
    fn test_pre_command_host_tip_deduplicates_per_session() {
        let tmp = TempDir::new().expect("tempdir");
        let mut cfg = Config::default();
        cfg.workspace.temp_dir = tmp.path().to_path_buf();
        let storage = Storage::open_in_memory().expect("storage");
        let ws = tmp.path().to_string_lossy().to_string();
        let slug = derive_workspace_slug(Some(&ws));
        let cmd_sig = normalize_command_signature("cargo test --lib");
        storage
            .insert_memory(&mk_playbook_mem(
                "mem-tip-1",
                &cmd_sig,
                "先 export PATH=$HOME/.cargo/bin:$PATH 再执行 cargo test",
                "[Error->Fix] cargo test 找不到工具链",
                vec![&format!("scope:workspace:{slug}")],
            ))
            .expect("insert");

        let first = lookup_pre_command_host_tip(&cfg, &storage, "conv-tip-1", "cargo test --lib a", Some(&ws));
        assert!(first.as_deref().is_some_and(|s| s.contains("mem-tip-1")));
        let second = lookup_pre_command_host_tip(&cfg, &storage, "conv-tip-1", "cargo test --lib b", Some(&ws));
        assert!(second.is_none(), "same session & cmd_sig must only hint once");
        let other_sess = lookup_pre_command_host_tip(&cfg, &storage, "conv-tip-2", "cargo test --lib c", Some(&ws));
        assert!(other_sess.is_some(), "new session should receive hint once");
    }
}
