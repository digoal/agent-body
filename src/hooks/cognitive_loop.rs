use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::scanner::redactor::SecretRedactor;
use crate::storage::models::MemoryRecord;
use crate::storage::Storage;

const PENDING_TTL_SECS: i64 = 1800;
const MAX_PENDING_FAILURES: usize = 5;
const MAX_RECALLED_HASHES: usize = 16;
const MAX_INJECTED_IDS: usize = 32;
const MAX_RECALL_ITEMS: usize = 2;
/// 召回相关性门槛：prompt 与记忆至少共享的“非泛化”词数。
const MIN_DISTINCT_MATCHES: usize = 2;
/// 候选集内文档频率超过该比例的词视为泛化词（IDF≈0），不参与打分。
const GENERIC_TOKEN_DF_RATIO: f64 = 0.5;
const GENERIC_TOKEN_MIN_CANDIDATES: usize = 4;
const MAX_RECALL_CHARS: usize = 900;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingFailure {
    cmd_sig: String,
    cmd_preview: String,
    err_summary: String,
    edited_files: Vec<String>,
    recorded_at_epoch: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SessionCognitiveState {
    pending_failures: Vec<PendingFailure>,
    recalled_prompt_hashes: Vec<String>,
    injected_memory_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PromptRecallRequest {
    pub conv_id: String,
    pub cwd: Option<String>,
    pub prompt: String,
    pub prompt_hash: String,
}

fn sanitize_slug(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('_');
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.chars().take(80).collect()
    }
}

fn state_file_path(cfg: &Config, conv_id: &str) -> PathBuf {
    cfg.data_dir
        .join("runtime_state")
        .join("cognitive_loop")
        .join(format!("{}.json", sanitize_slug(conv_id)))
}

fn load_state(cfg: &Config, conv_id: &str) -> SessionCognitiveState {
    let path = state_file_path(cfg, conv_id);
    let Ok(raw) = fs::read_to_string(&path) else {
        return SessionCognitiveState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_state(cfg: &Config, conv_id: &str, state: &SessionCognitiveState) {
    let path = state_file_path(cfg, conv_id);
    if let Some(parent) = path.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            eprintln!("[CognitiveLoop][WARN] 创建状态目录失败: {}", err);
            return;
        }
    }
    match serde_json::to_string(state) {
        Ok(json) => {
            if let Err(err) = fs::write(&path, json) {
                eprintln!("[CognitiveLoop][WARN] 写入状态文件失败: {}", err);
            }
        }
        Err(err) => {
            eprintln!("[CognitiveLoop][WARN] 序列化状态失败: {}", err);
        }
    }
}

pub(crate) fn clear_session_cognitive_state(cfg: &Config, payload: &Value) {
    let conv_id = extract_conv_id(payload);
    if conv_id.is_empty() {
        return;
    }
    let path = state_file_path(cfg, &conv_id);
    if path.exists() {
        if let Err(err) = fs::remove_file(&path) {
            eprintln!("[CognitiveLoop][WARN] 清理会话状态失败: {}", err);
        }
    }
}

fn extract_conv_id(payload: &Value) -> String {
    payload
        .get("conversationId")
        .or_else(|| payload.get("sessionId"))
        .or_else(|| payload.get("session_id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

fn sha256_prefix16(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        hex.push_str(&format!("{:02x}", byte));
    }
    hex
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn is_trivial_command_base(base: &str) -> bool {
    matches!(
        base,
        "" | "ls"
            | "ll"
            | "cat"
            | "head"
            | "tail"
            | "less"
            | "more"
            | "bat"
            | "grep"
            | "egrep"
            | "fgrep"
            | "rg"
            | "find"
            | "fd"
            | "which"
            | "whereis"
            | "type"
            | "pwd"
            | "echo"
            | "printf"
            | "cd"
            | "true"
            | "false"
            | "sleep"
            | "wc"
            | "sort"
            | "uniq"
            | "diff"
            | "sed"
            | "awk"
            | "jq"
    )
}

fn last_shell_segment(cmd: &str) -> &str {
    let mut best = cmd.trim();
    for sep in ["&&", "||", ";"] {
        if let Some((_, tail)) = best.rsplit_once(sep) {
            let t = tail.trim();
            if !t.is_empty() {
                best = t;
            }
        }
    }
    best
}

/// 将命令归一为稳定的“主命令+核心子命令”签名，用于关联失败与后续修复验证。
pub(crate) fn normalize_command_signature(cmd: &str) -> String {
    let seg = last_shell_segment(cmd);
    let mut words = Vec::new();
    let mut skip_next = false;

    for raw in seg.split_whitespace() {
        let tok = raw.trim_matches(|c| c == '"' || c == '\'');
        if tok.is_empty() {
            continue;
        }
        if skip_next {
            skip_next = false;
            continue;
        }
        if words.is_empty() {
            if tok == "env" || tok == "sudo" || tok == "time" {
                continue;
            }
            if tok == "-u" || tok == "-C" {
                skip_next = true;
                continue;
            }
            if tok.starts_with('-') || (tok.contains('=') && !tok.starts_with('-')) {
                continue;
            }
            let base = Path::new(tok)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(tok)
                .to_ascii_lowercase();
            if is_trivial_command_base(&base) {
                return String::new();
            }
            words.push(base);
            continue;
        }
        if tok == "-p" || tok == "-C" || tok == "--manifest-path" {
            skip_next = true;
            continue;
        }
        if tok.starts_with('-') || tok.contains('=') {
            continue;
        }
        let cleaned = Path::new(tok)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(tok)
            .to_ascii_lowercase();
        if !cleaned.is_empty() {
            words.push(cleaned);
        }
        if words.len() >= 2 {
            break;
        }
    }

    words.join(" ")
}

fn is_shell_wrapper_metadata(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("---") || trimmed.chars().all(|c| c == '-') {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("duration:")
        || low.starts_with("command exited with code")
        || low.starts_with("command output:")
        || low.starts_with("exit code:")
        || low.starts_with("running:")
}

fn summarize_error_text(err_text: &str) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(err_text);
    let content_lines: Vec<&str> = redacted
        .lines()
        .map(str::trim)
        .filter(|line| !is_shell_wrapper_metadata(line))
        .collect();
    let chosen = content_lines
        .iter()
        .copied()
        .find(|line| {
            let low = line.to_ascii_lowercase();
            low.contains("error")
                || low.contains("failed")
                || low.contains("panic")
                || low.contains("exception")
                || low.contains("traceback")
                || low.contains("denied")
                || low.contains("not found")
        })
        .or_else(|| content_lines.first().copied())
        .unwrap_or("command failed");
    truncate_chars(&SecretRedactor::redact_single_line(chosen), 200)
}

fn now_epoch() -> i64 {
    chrono::Utc::now().timestamp()
}

fn prune_pending(pending: &mut Vec<PendingFailure>, now: i64) {
    pending.retain(|p| now.saturating_sub(p.recorded_at_epoch) <= PENDING_TTL_SECS);
}

/// P1-1 第一步：记录非平凡命令失败，等待后续编辑+重试通过时自动蒸馏。
pub(crate) fn record_command_failure(
    cfg: &Config,
    conv_id: &str,
    cmd: &str,
    err_text: &str,
) {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() || err_text.trim().is_empty() {
        return;
    }
    let cmd_sig = normalize_command_signature(cmd);
    if cmd_sig.is_empty() {
        return;
    }
    let now = now_epoch();
    let mut state = load_state(cfg, conv_id);
    prune_pending(&mut state.pending_failures, now);
    state.pending_failures.retain(|p| p.cmd_sig != cmd_sig);

    let cmd_preview = truncate_chars(&SecretRedactor::redact_single_line(cmd), 140);
    let err_summary = summarize_error_text(err_text);
    state.pending_failures.push(PendingFailure {
        cmd_sig,
        cmd_preview,
        err_summary,
        edited_files: Vec::new(),
        recorded_at_epoch: now,
    });
    if state.pending_failures.len() > MAX_PENDING_FAILURES {
        let excess = state.pending_failures.len() - MAX_PENDING_FAILURES;
        state.pending_failures.drain(0..excess);
    }
    save_state(cfg, conv_id, &state);
}

fn normalize_short_path(path: &str) -> String {
    let clean = SecretRedactor::redact_single_line(path.trim());
    let parts: Vec<&str> = clean
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() <= 3 {
        clean
    } else {
        parts[parts.len() - 3..].join("/")
    }
}

/// P1-1 第二步：当会话编辑文件时，将其关联到当前挂起的失败命令。
pub(crate) fn note_file_edited_for_pending_failures(cfg: &Config, conv_id: &str, file_path: &str) {
    let conv_id = conv_id.trim();
    let file_path = file_path.trim();
    if conv_id.is_empty() || file_path.is_empty() {
        return;
    }
    let path = state_file_path(cfg, conv_id);
    if !path.is_file() {
        return;
    }
    let mut state = load_state(cfg, conv_id);
    let now = now_epoch();
    prune_pending(&mut state.pending_failures, now);
    if state.pending_failures.is_empty() {
        save_state(cfg, conv_id, &state);
        return;
    }
    let short_path = normalize_short_path(file_path);
    for pending in &mut state.pending_failures {
        if !pending.edited_files.contains(&short_path) && pending.edited_files.len() < 5 {
            pending.edited_files.push(short_path.clone());
        }
    }
    save_state(cfg, conv_id, &state);
}

/// 快速文件预检：判断是否需要打开 SQLite 执行 Error→Fix 蒸馏。
pub(crate) fn has_matching_pending_failure(cfg: &Config, conv_id: &str, cmd: &str) -> bool {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return false;
    }
    let cmd_sig = normalize_command_signature(cmd);
    if cmd_sig.is_empty() {
        return false;
    }
    let path = state_file_path(cfg, conv_id);
    if !path.is_file() {
        return false;
    }
    let now = now_epoch();
    let state = load_state(cfg, conv_id);
    state.pending_failures.iter().any(|p| {
        p.cmd_sig == cmd_sig
            && !p.edited_files.is_empty()
            && now.saturating_sub(p.recorded_at_epoch) <= PENDING_TTL_SECS
    })
}

pub(crate) fn derive_workspace_slug(cwd: Option<&str>) -> String {
    let raw = cwd
        .and_then(|p| Path::new(p).file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("workspace");
    sanitize_slug(&raw.to_ascii_lowercase())
}

/// P1-1 第三步：当修改文件后命令再次执行成功时，幂等沉淀 active 经验记忆。
pub(crate) fn distill_resolved_failure(
    cfg: &Config,
    storage: &Storage,
    conv_id: &str,
    cmd: &str,
    cwd: Option<&str>,
) -> Option<String> {
    let conv_id = conv_id.trim();
    if conv_id.is_empty() {
        return None;
    }
    let cmd_sig = normalize_command_signature(cmd);
    if cmd_sig.is_empty() {
        return None;
    }
    let now = now_epoch();
    let mut state = load_state(cfg, conv_id);
    prune_pending(&mut state.pending_failures, now);
    let pos = state
        .pending_failures
        .iter()
        .position(|p| p.cmd_sig == cmd_sig && !p.edited_files.is_empty())?;
    let resolved = state.pending_failures.remove(pos);
    save_state(cfg, conv_id, &state);

    let mut files = resolved.edited_files.clone();
    files.sort();
    let slug = derive_workspace_slug(cwd);
    let mem_key = format!("{}\n{}\n{}", slug, resolved.cmd_sig, files.join(","));
    let mem_id = format!("mem-errfix-{}", sha256_prefix16(&mem_key));

    let raw_content = format!(
        "[Error->Fix] 命令 `{}`（预览 `{}`）曾失败：{}；在修改 `{}` 后重新验证通过。",
        resolved.cmd_sig,
        resolved.cmd_preview,
        resolved.err_summary,
        files.join(", ")
    );
    let content = SecretRedactor::redact_preserving_newlines(&raw_content);
    let summary = truncate_chars(
        &format!(
            "`{}` 报错修复：改 `{}` 后通过（原错：{}）",
            resolved.cmd_sig,
            files.join(", "),
            resolved.err_summary
        ),
        180,
    );

    let mut tags = vec![
        "auto_error_fix".to_string(),
        format!("scope:workspace:{}", slug),
        format!("cmd:{}", resolved.cmd_sig.replace(' ', "_")),
    ];
    for file in &files {
        if let Some(base) = Path::new(file).file_name().and_then(|s| s.to_str()) {
            let tag = format!("file:{}", sanitize_slug(&base.to_ascii_lowercase()));
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        // 绑定物理证据锚点 `evidence:<abs_path>`，供 FreshnessReconciler 自动检测失活/漂移
        let candidate = Path::new(file);
        let abs_path = if candidate.is_absolute() {
            Some(candidate.to_path_buf())
        } else {
            cwd.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|root| Path::new(root).join(candidate))
        };
        if let Some(abs) = abs_path {
            let ev_tag = format!("evidence:{}", abs.display());
            if !tags.contains(&ev_tag) {
                tags.push(ev_tag);
            }
        }
    }

    let record = MemoryRecord {
        id: mem_id.clone(),
        memory_type: "experience".to_string(),
        content,
        summary: Some(summary),
        source_agent: Some("hooks_cognitive_loop".to_string()),
        source_session: Some(conv_id.to_string()),
        tags,
        weight: 0.78,
        pinned: false,
        status: "active".to_string(),
        embedding: Vec::new(),
        provenance: "auto_error_fix".to_string(),
        confidence: 0.85,
        trust_level: "medium".to_string(),
        expires_at: None,
        last_verified_at: Some(chrono::Local::now().to_rfc3339()),
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
    };

    match storage.insert_memory(&record) {
        Ok(()) => Some(mem_id),
        Err(err) => {
            eprintln!("[CognitiveLoop][WARN] 写入 Error->Fix 记忆失败: {}", err);
            None
        }
    }
}

fn extract_prompt_text(payload: &Value) -> Option<String> {
    for key in ["lastUserInput", "prompt", "userPrompt", "user_prompt"] {
        if let Some(txt) = payload.get(key).and_then(|v| v.as_str()) {
            let trimmed = txt.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn is_low_signal_prompt(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "ok" | "yes" | "no" | "y" | "n" | "hi" | "hello" | "thanks" | "thank you" | "commit"
            | "push" | "continue" | "go" | "done" | "b" | "1" | "2" | "3" | "继续" | "好的"
            | "收到" | "谢谢" | "确认" | "开始"
    ) {
        return true;
    }
    let cjk_count = trimmed.chars().filter(|c| *c as u32 >= 0x4E00).count();
    let ascii_word_count = trimmed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .filter(|w| w.len() >= 2)
        .count();
    cjk_count < 4 && ascii_word_count < 2
}

fn collect_tokens(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for raw in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-') {
        let low = raw.trim_matches(|c| c == '_' || c == '-').to_ascii_lowercase();
        if low.len() >= 3
            && !matches!(
                low.as_str(),
                "the" | "and" | "for" | "with" | "this" | "that" | "from" | "into" | "have"
                    | "will" | "what" | "when" | "where" | "how" | "why" | "please" | "help"
            )
        {
            out.insert(low.clone());
        }
        // 保留以下划线/连字符分隔的含数字短标识（如 模块_07_服务端口 中的 "07"、"v2"），
        // 避免在同模板事实库中被 DF 过滤后丢失唯一辨识锚点。
        for sub in low.split(['_', '-']) {
            if sub.len() >= 2 && sub.chars().any(|c| c.is_ascii_digit()) {
                out.insert(sub.to_string());
            }
        }
    }
    // 补充连续中文 2-gram 词片以便中文提问也可命中中文经验记忆
    let cjk: Vec<char> = text
        .chars()
        .filter(|c| (*c as u32) >= 0x4E00 && (*c as u32) <= 0x9FFF)
        .collect();
    for win in cjk.windows(2) {
        let mut s = String::with_capacity(6);
        s.push(win[0]);
        s.push(win[1]);
        out.insert(s);
    }
    out
}

/// 判断 token 是否在 haystack 中出现；对短 ASCII/数字标识启用边界校验，避免 "07" 误中 "10007"。
fn haystack_contains_token(hay: &str, tok: &str) -> bool {
    if !tok.is_ascii() || !tok.chars().any(|c| c.is_ascii_digit()) || tok.len() >= 5 {
        return hay.contains(tok);
    }
    let bytes = hay.as_bytes();
    let tbytes = tok.as_bytes();
    if tbytes.is_empty() || bytes.len() < tbytes.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = hay[start..].find(tok) {
        let idx = start + rel;
        let end = idx + tbytes.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn is_rare_numeric_anchor(tok: &str) -> bool {
    tok.len() >= 2 && tok.is_ascii() && tok.chars().any(|c| c.is_ascii_digit())
}

/// P1-2 前置零 DB 门控：仅在首轮用户调用 (`invocationNum == 0`) 且提示词具备检索信号时放行。
pub(crate) fn should_attempt_prompt_recall(cfg: &Config, payload: &Value) -> Option<PromptRecallRequest> {
    let invocation_num = payload
        .get("invocationNum")
        .or_else(|| payload.get("invocation_num"))
        .and_then(|v| v.as_u64());
    if invocation_num != Some(0) {
        return None;
    }
    let prompt = extract_prompt_text(payload)?;
    if is_low_signal_prompt(&prompt) {
        return None;
    }
    let conv_id = {
        let raw = extract_conv_id(payload);
        if raw.is_empty() {
            "ephemeral".to_string()
        } else {
            raw
        }
    };
    let prompt_hash = sha256_prefix16(&prompt.to_ascii_lowercase());
    let state = load_state(cfg, &conv_id);
    if state.recalled_prompt_hashes.contains(&prompt_hash) {
        return None;
    }
    let cwd = payload
        .get("cwd")
        .or_else(|| payload.get("workspacePath"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Some(PromptRecallRequest {
        conv_id,
        cwd,
        prompt,
        prompt_hash,
    })
}

fn score_memory_candidate(
    mem: &MemoryRecord,
    prompt_tokens: &HashSet<String>,
    raw_prompt_tokens: &HashSet<String>,
    rare_anchor_tokens: &HashSet<String>,
    workspace_tag: &str,
) -> f64 {
    if !mem.is_recallable() || mem.status != "active" {
        return 0.0;
    }
    if mem.source_agent.as_deref() == Some("session_close") && !mem.pinned && mem.weight < 0.85 {
        return 0.0;
    }
    let hay = format!(
        "{} {} {}",
        mem.content,
        mem.summary.as_deref().unwrap_or(""),
        mem.tags.join(" ")
    )
    .to_ascii_lowercase();

    let mut matched = 0usize;
    let mut rare_anchor_hit = false;
    for tok in prompt_tokens {
        if haystack_contains_token(&hay, tok) {
            matched += 1;
            if rare_anchor_tokens.contains(tok) {
                rare_anchor_hit = true;
            }
        }
    }
    let mut bonus = 0.0;
    // 单词命中（尤其是 agent-body/core 这类高频词）不足以构成相关性证据，须至少 2 个不同词命中；
    // 例外：同模板事实库中共享上下文词已被 DF 过滤时，允许“稀缺含数字锚点（如 07/v2）+ ≥2 个原始上下文词重合”。
    if matched < MIN_DISTINCT_MATCHES {
        if !(matched == 1 && rare_anchor_hit) {
            return 0.0;
        }
        let raw_overlap = raw_prompt_tokens
            .iter()
            .filter(|tok| haystack_contains_token(&hay, tok))
            .count();
        if raw_overlap < 2 {
            return 0.0;
        }
        bonus += 0.6 + (raw_overlap.min(4) as f64) * 0.1;
    }

    let mut score = matched as f64 * 1.2 + bonus + (mem.weight as f64).clamp(0.0, 1.5);
    if mem.tags.iter().any(|t| t == workspace_tag) {
        score += 1.0;
    }
    if mem.provenance == "auto_error_fix"
        || matches!(
            mem.memory_type.as_str(),
            "experience" | "decision" | "pitfall" | "convention"
        )
    {
        score += 0.6;
    }
    if mem.pinned {
        score += 0.5;
    }
    score
}

/// P1-2：按用户首轮意图召回高信噪比 active 记忆（至多 2 条、总计 <= 900 字符）并去重记录。
pub(crate) fn recall_memories_for_prompt(
    cfg: &Config,
    storage: &Storage,
    req: &PromptRecallRequest,
) -> Option<String> {
    let mut state = load_state(cfg, &req.conv_id);
    if state.recalled_prompt_hashes.contains(&req.prompt_hash) {
        return None;
    }

    let raw_prompt_tokens = collect_tokens(&req.prompt);
    if raw_prompt_tokens.is_empty() {
        return None;
    }
    let workspace_tag = format!("scope:workspace:{}", derive_workspace_slug(req.cwd.as_deref()));

    let mut fts_terms: Vec<&str> = raw_prompt_tokens
        .iter()
        .filter(|t| t.is_ascii())
        .map(|s| s.as_str())
        .take(6)
        .collect();
    fts_terms.sort();
    let mut candidates: Vec<MemoryRecord> = Vec::new();
    let mut seen_ids = HashSet::new();

    if !fts_terms.is_empty() {
        let query = fts_terms.join(" OR ");
        if let Ok(rows) = storage.search_memories_fts(&query, 12) {
            for r in rows {
                if seen_ids.insert(r.id.clone()) {
                    candidates.push(r);
                }
            }
        }
    }
    let mut recency_rank: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    if let Ok(active_rows) = storage.list_all_active_memories(120) {
        for (idx, r) in active_rows.into_iter().enumerate() {
            recency_rank.entry(r.id.clone()).or_insert(idx);
            if seen_ids.insert(r.id.clone()) {
                candidates.push(r);
            }
        }
    }

    // 剔除候选集内的泛化高频词，避免 `agent-body`/`core` 之类单词撑起相关度；
    // 同时识别低 DF 的含数字短标识（如 `07`/`12`/`v2`）作为同模板库的稀缺强锚点。
    let mut rare_anchor_tokens: HashSet<String> = HashSet::new();
    let prompt_tokens: HashSet<String> = if candidates.len() >= GENERIC_TOKEN_MIN_CANDIDATES {
        let n = candidates.len() as f64;
        let hays: Vec<String> = candidates
            .iter()
            .map(|m| {
                format!(
                    "{} {} {}",
                    m.content,
                    m.summary.as_deref().unwrap_or(""),
                    m.tags.join(" ")
                )
                .to_ascii_lowercase()
            })
            .collect();
        let mut kept = HashSet::new();
        for t in &raw_prompt_tokens {
            let df = hays
                .iter()
                .filter(|h| haystack_contains_token(h, t.as_str()))
                .count() as f64;
            let ratio = df / n;
            if ratio <= GENERIC_TOKEN_DF_RATIO {
                kept.insert(t.clone());
                if is_rare_numeric_anchor(t) && ratio <= 0.2 {
                    rare_anchor_tokens.insert(t.clone());
                }
            }
        }
        kept
    } else {
        raw_prompt_tokens.clone()
    };

    let mut scored: Vec<(f64, MemoryRecord)> = candidates
        .into_iter()
        .filter(|m| !state.injected_memory_ids.contains(&m.id))
        .filter_map(|m| {
            let s = score_memory_candidate(
                &m,
                &prompt_tokens,
                &raw_prompt_tokens,
                &rare_anchor_tokens,
                &workspace_tag,
            );
            if s >= 1.8 {
                Some((s, m))
            } else {
                None
            }
        })
        .collect();

    // 同分时优先召回 updated_at 更新的记忆（recency_rank 越小越新），避免 FTS 顺序让旧事实压过新事实。
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let ra = recency_rank.get(&a.1.id).copied().unwrap_or(usize::MAX);
                let rb = recency_rank.get(&b.1.id).copied().unwrap_or(usize::MAX);
                ra.cmp(&rb)
            })
    });

    state.recalled_prompt_hashes.push(req.prompt_hash.clone());
    if state.recalled_prompt_hashes.len() > MAX_RECALLED_HASHES {
        let excess = state.recalled_prompt_hashes.len() - MAX_RECALLED_HASHES;
        state.recalled_prompt_hashes.drain(0..excess);
    }

    if scored.is_empty() {
        save_state(cfg, &req.conv_id, &state);
        return None;
    }

    let mut lines = vec!["[AgentBody 相关历史经验 (PreInvocation)]".to_string()];
    let mut total_chars = lines[0].chars().count();

    for (_, mem) in scored.into_iter().take(MAX_RECALL_ITEMS) {
        let snippet_src = mem.summary.as_deref().unwrap_or(&mem.content);
        let cleaned = SecretRedactor::redact_single_line(snippet_src);
        let line = format!("- [{}] {}", mem.memory_type, truncate_chars(&cleaned, 360));
        let line_len = line.chars().count() + 1;
        if total_chars + line_len > MAX_RECALL_CHARS {
            break;
        }
        total_chars += line_len;
        lines.push(line);
        if !state.injected_memory_ids.contains(&mem.id) {
            state.injected_memory_ids.push(mem.id);
        }
    }

    if state.injected_memory_ids.len() > MAX_INJECTED_IDS {
        let excess = state.injected_memory_ids.len() - MAX_INJECTED_IDS;
        state.injected_memory_ids.drain(0..excess);
    }
    save_state(cfg, &req.conv_id, &state);

    if lines.len() <= 1 {
        None
    } else {
        Some(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    fn test_cfg(dir: &TempDir) -> Config {
        Config {
            data_dir: dir.path().to_path_buf(),
            ..Default::default()
        }
    }

    #[test]
    fn test_normalize_command_signature_filters_trivial_and_flags() {
        assert_eq!(normalize_command_signature("ls -la /tmp"), "");
        assert_eq!(normalize_command_signature("grep -n foo src/lib.rs"), "");
        assert_eq!(
            normalize_command_signature("CXXFLAGS=\"-O2\" cargo test --locked --test shell_guard_regression"),
            "cargo test"
        );
        assert_eq!(
            normalize_command_signature("cd /tmp/ws && python3 -u scripts/check.py --fix"),
            "python3 check.py"
        );
    }

    #[test]
    fn test_p1_1_error_edit_fix_lifecycle_distills_redacted_idempotent_memory() {
        let dir = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&dir);
        let storage = Storage::open_in_memory().expect("sqlite");
        let conv = "conv-errfix-1";

        record_command_failure(
            &cfg,
            conv,
            "cargo test --locked --lib preflight",
            "error[E0308]: mismatched types with token=sk-proj-SecretToken1234567890",
        );
        // 尚未修改文件时，不触发蒸馏
        assert!(!has_matching_pending_failure(&cfg, conv, "cargo test --locked"));

        note_file_edited_for_pending_failures(&cfg, conv, "/Users/demo/proj/src/preflight/mod.rs");
        assert!(has_matching_pending_failure(&cfg, conv, "cargo test --locked"));

        let mem_id = distill_resolved_failure(
            &cfg,
            &storage,
            conv,
            "cargo test --locked --lib preflight",
            Some("/Users/demo/proj"),
        )
        .expect("should distill memory");

        assert!(mem_id.starts_with("mem-errfix-"));
        let mem = storage
            .get_memory_by_id(&mem_id)
            .expect("query")
            .expect("stored");
        assert_eq!(mem.status, "active");
        assert_eq!(mem.memory_type, "experience");
        assert_eq!(mem.provenance, "auto_error_fix");
        assert!(!mem.content.contains("SecretToken1234567890"));
        // 消费后再次重试同名命令不再重复命中
        assert!(!has_matching_pending_failure(&cfg, conv, "cargo test --locked"));
    }

    #[test]
    fn test_p1_2_pre_invocation_strict_gate_and_bounded_recall() {
        let dir = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&dir);
        let storage = Storage::open_in_memory().expect("sqlite");

        // 无 invocationNum 或 invocationNum > 0 严禁放行（零 DB 不变量）
        assert!(should_attempt_prompt_recall(
            &cfg,
            &json!({"conversationId": "c1", "lastUserInput": "修复 cargo test preflight 失败问题"})
        )
        .is_none());
        assert!(should_attempt_prompt_recall(
            &cfg,
            &json!({"conversationId": "c1", "invocationNum": 1, "lastUserInput": "修复 cargo test preflight 失败问题"})
        )
        .is_none());
        // 过短闲聊不召回
        assert!(should_attempt_prompt_recall(
            &cfg,
            &json!({"conversationId": "c1", "invocationNum": 0, "lastUserInput": "commit"})
        )
        .is_none());

        storage
            .insert_memory(&MemoryRecord {
                id: "mem-exp-1".to_string(),
                memory_type: "experience".to_string(),
                content: "在 cargo test preflight 检查中，hooks.json 漂移会引起超时".to_string(),
                summary: Some("preflight 检查需校验 hooks.json 绝对路径与 timeout".to_string()),
                source_agent: Some("hooks_cognitive_loop".to_string()),
                source_session: Some("prev".to_string()),
                tags: vec!["scope:workspace:proj".to_string(), "auto_error_fix".to_string()],
                weight: 0.85,
                pinned: false,
                status: "active".to_string(),
                embedding: vec![],
                provenance: "auto_error_fix".to_string(),
                confidence: 0.9,
                trust_level: "medium".to_string(),
                expires_at: None,
                last_verified_at: None,
                contradiction_refs: vec![],
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
            })
            .expect("insert");

        let payload = json!({
            "conversationId": "c1",
            "invocationNum": 0,
            "cwd": "/tmp/proj",
            "lastUserInput": "请排查 preflight hooks.json 配置检查与 cargo test 报错"
        });
        let req = should_attempt_prompt_recall(&cfg, &payload).expect("should recall on turn 0");
        let pushed = recall_memories_for_prompt(&cfg, &storage, &req).expect("should match");
        assert!(pushed.chars().count() <= MAX_RECALL_CHARS);
        assert!(pushed.contains("hooks.json"));

        // 同一提示词同会话去重，不再重复召回
        assert!(should_attempt_prompt_recall(&cfg, &payload).is_none());
    }

    #[test]
    fn test_recall_silent_on_single_generic_token_overlap() {
        let dir = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&dir);
        let storage = Storage::open_in_memory().expect("sqlite");
        for i in 0..5 {
            storage
                .insert_memory(&MemoryRecord {
                    id: format!("mem-g-{i}"),
                    memory_type: "decision".to_string(),
                    content: format!("agent-body 选型决策 {i}：采用方案甲"),
                    summary: None,
                    source_agent: Some("manual".to_string()),
                    source_session: Some("prev".to_string()),
                    tags: vec![],
                    weight: 0.9,
                    pinned: false,
                    status: "active".to_string(),
                    embedding: vec![],
                    provenance: "manual".to_string(),
                    confidence: 0.9,
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: vec![],
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                })
                .expect("insert");
        }
        let payload = json!({
            "conversationId": "c-silent",
            "invocationNum": 0,
            "cwd": "/tmp/proj",
            "lastUserInput": "please check agent-body core profile benchmark numbers"
        });
        let req = should_attempt_prompt_recall(&cfg, &payload).expect("gate open");
        // 仅共享泛化词 agent-body：必须沉默
        assert!(recall_memories_for_prompt(&cfg, &storage, &req).is_none());
    }

    #[test]
    fn test_recall_prefers_newer_memory_on_score_tie() {
        let dir = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&dir);
        let storage = Storage::open_in_memory().expect("sqlite");
        for (id, secret) in [("mem-old", "KX-OLD111"), ("mem-new", "KX-NEW222")] {
            storage
                .insert_memory(&MemoryRecord {
                    id: id.to_string(),
                    memory_type: "fact".to_string(),
                    content: format!("本项目发布暗号是 {secret}"),
                    summary: None,
                    source_agent: Some("manual".to_string()),
                    source_session: Some("prev".to_string()),
                    tags: vec![],
                    weight: 0.9,
                    pinned: false,
                    status: "active".to_string(),
                    embedding: vec![],
                    provenance: "manual".to_string(),
                    confidence: 0.9,
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: vec![],
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                })
                .expect("insert");
            // 确保 updated_at 严格递增
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let payload = json!({
            "conversationId": "c-recency",
            "invocationNum": 0,
            "cwd": "/tmp/proj",
            "lastUserInput": "请问本项目的发布暗号是什么"
        });
        let req = should_attempt_prompt_recall(&cfg, &payload).expect("gate open");
        let pushed = recall_memories_for_prompt(&cfg, &storage, &req).expect("should match");
        let pos_new = pushed.find("KX-NEW222").expect("new secret included");
        let pos_old = pushed.find("KX-OLD111").unwrap_or(usize::MAX);
        assert!(pos_new < pos_old, "newer memory must rank ahead of older on tie: {pushed}");
    }

    #[test]
    fn test_recall_rare_numeric_anchor_in_homogeneous_corpus() {
        let dir = TempDir::new().expect("tempdir");
        let cfg = test_cfg(&dir);
        let storage = Storage::open_in_memory().expect("sqlite");
        for i in 0..60 {
            let port = if i == 7 { 20005 } else { 10000 + i };
            storage
                .insert_memory(&MemoryRecord {
                    id: format!("mem-mod-{i:02}"),
                    memory_type: "fact".to_string(),
                    content: format!("模块_{i:02}_服务端口是 {port}"),
                    summary: None,
                    source_agent: Some("manual".to_string()),
                    source_session: Some("prev".to_string()),
                    tags: vec![],
                    weight: 0.75,
                    pinned: false,
                    status: "active".to_string(),
                    embedding: vec![],
                    provenance: "manual".to_string(),
                    confidence: 0.9,
                    trust_level: "medium".to_string(),
                    expires_at: None,
                    last_verified_at: None,
                    contradiction_refs: vec![],
                    access_count: 0,
                    last_accessed_at: None,
                    demote_count: 0,
                    demote_reason: None,
                    demoted_at: None,
                })
                .expect("insert");
        }
        // "07" 必须精准命中 模块_07（20005），不得误撞含 "10007" 的其他条目
        let payload = json!({
            "conversationId": "c-mod-07",
            "invocationNum": 0,
            "cwd": "/tmp/proj",
            "lastUserInput": "模块_07_服务端口是什么？"
        });
        let req = should_attempt_prompt_recall(&cfg, &payload).expect("gate open");
        let pushed = recall_memories_for_prompt(&cfg, &storage, &req).expect("should match 07");
        assert!(pushed.contains("20005"), "expected 20005 in {pushed}");
        assert!(!pushed.contains("10007"), "must not collide with 10007: {pushed}");
        // 无相关编号的闲聊在同模板库下依然必须沉默
        let chatter = json!({
            "conversationId": "c-chatter-homo",
            "invocationNum": 0,
            "cwd": "/tmp/proj",
            "lastUserInput": "今天天气怎么样"
        });
        let creq = should_attempt_prompt_recall(&cfg, &chatter).expect("gate open");
        assert!(recall_memories_for_prompt(&cfg, &storage, &creq).is_none());
        // 验证短数字边界匹配工具本身
        assert!(haystack_contains_token("模块_07_服务端口是 20005", "07"));
        assert!(!haystack_contains_token("模块_00_服务端口是 10007", "07"));
    }

    #[test]
    fn test_summarize_error_text_skips_agy_wrapper_metadata() {
        let raw = "Duration: 2m2s\nCommand exited with code 101\nCommand output:\nerror[E0425]: cannot find value foo";
        assert_eq!(
            summarize_error_text(raw),
            "error[E0425]: cannot find value foo"
        );

        let no_kw = "Running: cargo check\n---\nDuration: 3s\nExit code: 1\nmissing config key bar";
        assert_eq!(summarize_error_text(no_kw), "missing config key bar");

        let only_meta = "Duration: 1s\nCommand exited with code 2\n---";
        assert_eq!(summarize_error_text(only_meta), "command failed");
    }
}
