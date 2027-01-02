//! Phase 91: 处方注入通道（Prescription Injection Channel）
//!
//! Agent 客户端在两轮之间需要「上一轮的体检结论」。本模块是这条通道的**唯一写入/读取方**：
//!
//! ```text
//! 写入方：Eagle 效能画像（会话级浪费归因）、ReadLedger 大纲导览、Watermark 档位切换、
//!         AOPCC 自愈处方
//! 读取方：PreInvocation（agy）、PreToolUse/PostToolUse（claude / cursor / codex / hermes）
//! 载体：  ~/.agent-body/tmp/agy_rx_<conversationId>.txt
//! ```
//!
//! 关键性质：**一轮一消费**——读取即删除，因此处方永远只影响「紧接着的下一轮」，
//! 不会在上下文里长期堆积（本体自己不能成为新的上下文浪费源）。

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 处方缓存的最大字节预算（与水位导览、自愈处方共享）
pub const MAX_RX_CACHE_BYTES: usize = 2600;

/// 导航类提示（`read_ledger` / `outline`）单轮最大字节预算，避免并行读取叠加吞噬上下文
const MAX_NAV_RX_BYTES: usize = 900;

/// AOPCC 自愈处方单轮最大字节预算（同类仅保留最新 1 条，避免多条错误叠加挤占上下文）
const MAX_AOPCC_RX_BYTES: usize = 320;

/// 会话级 Pending AOPCC 自愈跟踪窗口（秒），与 scorecard NEXT_HOP_WINDOW_SECS 对齐
pub const AOPCC_PENDING_TTL_SECS: i64 = 180;

/// 按会话 ID 计算处方缓存路径
pub fn rx_cache_path_for_conv(conv_id: &str) -> PathBuf {
    let safe_id: String = conv_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let final_id = if safe_id.is_empty() {
        "default".to_string()
    } else {
        safe_id
    };
    if let Ok(dir) = std::env::var("AGENT_BODY_RX_CACHE_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(format!("agy_rx_{}.txt", final_id));
        }
    }
    if is_test_binary() {
        return std::env::temp_dir()
            .join("agent-body-test-rx")
            .join(format!("agy_rx_{}_{}.txt", std::process::id(), final_id));
    }
    crate::config::effective_data_dir()
        .join("tmp")
        .join(format!("agy_rx_{}.txt", final_id))
}

/// 写入会话处方缓存（下一轮注入）
///
/// 返回是否真正写入（内容重复或预算不足时返回 false）。
pub fn push_rx_hint(conv_id: &str, hint: &str) -> bool {
    let trimmed = hint.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = rx_cache_path_for_conv(conv_id);
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("[Prescription][WARN] 创建处方缓存目录失败 ({:?}): {}", parent, e);
            return false;
        }
    }
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let existing_trimmed = existing.trim();
    if existing_trimmed.contains(trimmed) {
        return false;
    }
    let src_kind = classify_injection_source(trimmed);
    let is_nav = matches!(src_kind, "read_ledger" | "outline");
    let is_aopcc = src_kind == "aopcc_recovery";
    let base_existing = if is_aopcc {
        existing_trimmed
            .split("\n\n")
            .map(str::trim)
            .filter(|seg| !seg.is_empty() && classify_injection_source(seg) != "aopcc_recovery")
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        existing_trimmed.to_string()
    };
    let existing_ref = base_existing.as_str();
    let incoming = if is_aopcc {
        truncate_utf8_bytes(trimmed, MAX_AOPCC_RX_BYTES)
    } else {
        trimmed.to_string()
    };
    let incoming_ref = incoming.as_str();
    let has_nav = existing_ref.contains("[agent-body 文件骨架导览]")
        || existing_ref.contains("[agent-body 跨会话 ReadLedger")
        || existing_ref.contains("[agent-body ReadLedger");
    if is_nav && has_nav && existing_ref.len() >= MAX_NAV_RX_BYTES {
        return false;
    }
    let effective_limit = if is_nav {
        let nav_cap = MAX_NAV_RX_BYTES.min(MAX_RX_CACHE_BYTES);
        if existing_ref.is_empty() || has_nav {
            nav_cap
        } else {
            existing_ref
                .len()
                .saturating_add(2)
                .saturating_add(nav_cap)
                .min(MAX_RX_CACHE_BYTES)
        }
    } else {
        MAX_RX_CACHE_BYTES
    };
    let combined = if existing_ref.is_empty() {
        truncate_utf8_bytes(incoming_ref, effective_limit)
    } else {
        let remaining = effective_limit.saturating_sub(existing_ref.len() + 2);
        if remaining < 120 {
            return false;
        }
        let clipped = truncate_utf8_bytes(incoming_ref, remaining);
        format!("{}\n\n{}", existing_ref, clipped)
    };
    if let Err(e) = fs::write(&path, combined) {
        eprintln!("[Prescription][WARN] 写入处方缓存失败 ({:?}): {}", path, e);
        return false;
    }
    true
}

/// 取出并删除会话处方缓存（读取即消费）
pub fn pop_rx_cache(payload: &Value) -> Option<String> {
    let conv_id = payload
        .get("conversationId")
        .and_then(|v| v.as_str())
        .unwrap_or("default");
    let path = rx_cache_path_for_conv(conv_id);
    if !path.exists() {
        return None;
    }
    let hint = fs::read_to_string(&path).unwrap_or_default();
    if let Err(e) = fs::remove_file(&path) {
        eprintln!("[Prescription][WARN] 清理处方缓存失败 ({:?}): {}", path, e);
    }
    let trimmed = hint.trim();
    if trimmed.is_empty() {
        None
    } else {
        // Phase 96: 真正进入 Agent 上下文的体积——本体自身开销的**实测**口径
        record_injection(conv_id, trimmed);
        Some(trimmed.to_string())
    }
}

/// 注入账本最大行数（超出后压缩，只保留最近 N 条）
const INJECTION_LEDGER_MAX_LINES: usize = 50_000;

/// 单条注入记录（Phase 96：本体自身上下文开销的实测口径）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InjectionRecord {
    /// 会话 ID
    pub conv_id: String,
    /// 注入时刻（ISO 8601）
    pub injected_at: String,
    /// 注入时刻（Unix 秒）
    pub injected_ts: i64,
    /// 注入文本字节数
    pub bytes: u64,
    /// 注入文本 token 估算
    pub est_tokens: u64,
    /// Phase 98: 提示来源（`remedy` / `outline` / `watermark` / `aopcc_recovery` / `unknown`）
    ///
    /// 老账本行没有此字段——必须 `serde(default)`，否则整本历史账本读不出来。
    #[serde(default)]
    pub source: String,
}

/// 注入账本路径：`~/.agent-body/prescription_injections.jsonl`
///
/// 可用 `AGENT_BODY_PRESCRIPTION_INJECTIONS` 覆盖（测试与多实例隔离）。
pub fn injections_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_PRESCRIPTION_INJECTIONS") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    crate::config::effective_data_dir().join("prescription_injections.jsonl")
}

/// 判定可执行文件路径是否属于 Cargo 测试二进制（兼容 `target/*/deps/` 与 `target/*/build/*/out/`）
pub(crate) fn is_test_exe_path(path: &str) -> bool {
    path.contains("/deps/")
        || path.contains("\\deps\\")
        || (path.contains("/build/") && path.contains("/out/"))
        || (path.contains("\\build\\") && path.contains("\\out\\"))
}

/// 是否运行在测试二进制中（编译期 `cfg!(test)` 或可执行文件位于 Cargo 测试目录）
pub(crate) fn is_test_binary() -> bool {
    cfg!(test)
        || std::env::current_exe()
            .map(|p| is_test_exe_path(&p.to_string_lossy()))
            .unwrap_or(false)
}

/// 按注入文本判定来源（Phase 98：四类提示此前混在同一账本、无法区分）
///
/// 依据各机制既有的文本标记判定——与 `token_audit_helpers` 的识别口径一致。
pub fn classify_injection_source(hint: &str) -> &'static str {
    if hint.contains("[agent-body 文件骨架导览]") {
        "outline"
    } else if hint.contains("[agent-body 水位档位切换:") {
        "watermark"
    } else if hint.contains("[agent-body AOPCC 自愈处方") {
        "aopcc_recovery"
    } else if hint.contains("[agent-body 效能处方]") {
        "remedy"
    } else if hint.contains("[agent-body 跨会话 ReadLedger")
        || hint.contains("[agent-body ReadLedger")
    {
        "read_ledger"
    } else if hint.contains("[agent-body Token 护栏")
        || hint.contains("[agent-body 命令改写")
        || hint.contains("[agent-body TokenGuard")
    {
        "token_guard"
    } else if hint.contains("[agent-body 跨大脑接力")
        || hint.contains("[agent-body 接力胶囊")
        || hint.contains("[Agent Body 接力胶囊")
    {
        "handoff_capsule"
    } else if hint.contains("[编辑前风险感知]")
        || hint.contains("[agent-body 编辑前风险感知]")
    {
        "preflight_edit"
    } else if hint.contains("[宿主经验提示 |")
        || hint.contains("[agent-body 宿主经验提示")
    {
        "procedural_playbook"
    } else if hint.contains("[agent-body 循环熔断]") {
        "loop_breaker"
    } else if hint.contains("[agent-body 验证门禁]") {
        "verify_gate"
    } else if hint.contains("[agent-body 预算护栏]") {
        "budget_guard"
    } else if hint.contains("[历史接力已收口]") {
        "handoff_verify"
    } else if hint.contains("[agent-body 污点护栏]")
        || hint.contains("[agent-body CaMeL 污点")
        || hint.contains("[agent-body CaMeL 高危污点")
    {
        "session_taint"
    } else if hint.contains("[协作锁临期]") {
        "coordination_lock"
    } else if hint.contains("[agent-body 工具预检]") {
        "tool_preflight"
    } else if hint.contains("[agent-body 降级告警]") {
        "degraded_mode"
    } else if hint.contains("[Agent Body 自动开工简报]") {
        "brief"
    } else if hint.contains("[agent-body 风险预警]") {
        "risk_warning"
    } else if hint.contains("[agent-body 阻断]") {
        "guard_block"
    } else if hint.contains("[RolePack:") || hint.contains("ROLE_PACK_REDLINE") {
        "role_pack"
    } else if hint.contains("TEMPORAL_POLICY")
        || hint.contains("CHANGE_WINDOW")
        || hint.contains("[agent-body 变更窗口")
        || hint.contains("[agent-body 反射总线")
        || hint.contains("[agent-body 幂等")
    {
        "reflex_bus"
    } else {
        "unknown"
    }
}

/// 将 `\n\n` 拼接的复合处方文本拆分为 `(source, segment)` 列表，避免多源缓存整块误归因到单一来源。
pub fn split_injection_segments(hint: &str) -> Vec<(&'static str, &str)> {
    let segs: Vec<(&'static str, &str)> = hint
        .split("\n\n")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| (classify_injection_source(s), s))
        .collect();
    if segs.is_empty() {
        let trimmed = hint.trim();
        if trimmed.is_empty() {
            Vec::new()
        } else {
            vec![(classify_injection_source(trimmed), trimmed)]
        }
    } else {
        segs
    }
}

/// 追加一条注入记录（失败只告警，**绝不阻断注入主链路**）
pub fn record_injection(conv_id: &str, hint: &str) {
    // 测试二进制默认**不写生产账本**——否则一次 `cargo test` 就会污染用户的真实数据；
    // 显式设置 `AGENT_BODY_PRESCRIPTION_INJECTIONS` 时以显式路径为准（测试可自行断言账本内容）。
    if std::env::var_os("AGENT_BODY_PRESCRIPTION_INJECTIONS").is_none() && is_test_binary() {
        return;
    }
    let segments = split_injection_segments(hint);
    if segments.is_empty() {
        return;
    }
    let now = chrono::Utc::now();
    let injected_at = now.to_rfc3339();
    let injected_ts = now.timestamp();
    let mut lines = Vec::with_capacity(segments.len());
    for (src, seg) in segments {
        let rec = InjectionRecord {
            conv_id: conv_id.to_string(),
            injected_at: injected_at.clone(),
            injected_ts,
            bytes: seg.len() as u64,
            est_tokens: crate::benchmark::provenance::estimate_tokens(seg).max(0) as u64,
            source: src.to_string(),
        };
        if let Ok(line) = serde_json::to_string(&rec) {
            lines.push(line);
        } else {
            eprintln!("[Prescription][WARN] 序列化注入记录失败");
        }
    }
    if lines.is_empty() {
        return;
    }
    let path = injections_path();
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("[Prescription][WARN] 创建注入账本目录失败 ({:?}): {}", parent, e);
            return;
        }
    }
    let mut payload = String::new();
    for line in &lines {
        payload.push_str(line);
        payload.push('\n');
    }
    let appended = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&path)?;
        f.write_all(payload.as_bytes())?;
        Ok(())
    })();
    if let Err(e) = appended {
        eprintln!("[Prescription][WARN] 追加注入账本失败 ({:?}): {}", path, e);
        return;
    }
    if count_injection_lines(&path) > INJECTION_LEDGER_MAX_LINES {
        compact_injections(&path);
    }
}

/// 读取注入账本
pub fn load_injections() -> Vec<InjectionRecord> {
    load_injections_at(&injections_path())
}

/// 读取指定路径的注入账本
pub fn load_injections_at(path: &std::path::Path) -> Vec<InjectionRecord> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .flat_map(|l| {
            let t = l.trim();
            if t.is_empty() {
                Vec::new()
            } else if let Ok(rec) = serde_json::from_str::<InjectionRecord>(t) {
                vec![rec]
            } else {
                serde_json::Deserializer::from_str(t)
                    .into_iter::<InjectionRecord>()
                    .flatten()
                    .collect()
            }
        })
        .collect()
}

/// 统计注入账本行数
fn count_injection_lines(path: &std::path::Path) -> usize {
    fs::read_to_string(path)
        .map(|raw| raw.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

/// 压缩注入账本：只保留最近 `INJECTION_LEDGER_MAX_LINES` 条（同目录临时文件 + 原子 rename，避免并发撕裂行）
fn compact_injections(path: &std::path::Path) {
    let records = load_injections_at(path);
    let start = records.len().saturating_sub(INJECTION_LEDGER_MAX_LINES);
    let mut buf = String::new();
    for rec in records.iter().skip(start) {
        if let Ok(line) = serde_json::to_string(rec) {
            buf.push_str(&line);
            buf.push('\n');
        }
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "prescription_injections.jsonl".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!("{}.tmp.{}.{}", file_name, std::process::id(), nanos));
    if let Err(e) = fs::write(&tmp_path, buf) {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            if rm_err.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[Prescription][WARN] 清理临时文件失败 ({:?}): {}", tmp_path, rm_err);
            }
        }
        eprintln!("[Prescription][WARN] 写入压缩临时文件失败 ({:?}): {}", tmp_path, e);
        return;
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            if rm_err.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[Prescription][WARN] 清理临时文件失败 ({:?}): {}", tmp_path, rm_err);
            }
        }
        eprintln!("[Prescription][WARN] 原子替换注入账本失败 ({:?}): {}", path, e);
    }
}

/// 按字节截断字符串（保证 UTF-8 字符边界）
pub fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let slice = &s[..end];
    if let Some(pos) = slice.rfind('\n') {
        if pos > 0 {
            return slice[..pos].to_string();
        }
    }
    slice.to_string()
}

/// 精简 AOPCC 自愈处方文本（保留前缀以便归类，仅附首条建议动作并截断至 `MAX_AOPCC_RX_BYTES`）
pub fn format_compact_aopcc_hint(
    failure_kind: &str,
    root_cause: &str,
    recovery_actions: &[String],
) -> String {
    let cause = root_cause.trim();
    let hint = match recovery_actions.first().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(action) => format!(
            "[agent-body AOPCC 自愈处方 | {}] {} | 建议: {}",
            failure_kind, cause, action
        ),
        None => format!("[agent-body AOPCC 自愈处方 | {}] {}", failure_kind, cause),
    };
    truncate_utf8_bytes(&hint, MAX_AOPCC_RX_BYTES)
}

/// 归一化工具族名称，用于同会话 Pending AOPCC 闭环匹配
pub fn normalize_aopcc_tool_family(tool_name: &str) -> String {
    let lower = tool_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "run_command" | "bash" | "shell" | "exec" | "execute_command" => "run_command".to_string(),
        "write_file"
        | "edit_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "apply_patch" => "file_edit".to_string(),
        _ => lower,
    }
}

/// 单条会话级 Pending AOPCC 自愈跟踪记录
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAopccEntry {
    pub tool_family: String,
    pub failure_kind: String,
    pub target: String,
    pub prescribed_at: i64,
    #[serde(default)]
    pub repeat_count: u32,
}

/// 失败时对同会话 Pending AOPCC 状态的判定结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AopccPendingAction {
    EmitNew,
    SuppressRepeat { repeat_count: u32 },
}

fn aopcc_pending_path_for_conv(conv_id: &str) -> PathBuf {
    let safe_id: String = conv_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let final_id = if safe_id.is_empty() {
        "default".to_string()
    } else {
        safe_id
    };
    if let Ok(dir) = std::env::var("AGENT_BODY_RX_CACHE_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(format!("aopcc_pending_{}.json", final_id));
        }
    }
    if is_test_binary() {
        return std::env::temp_dir()
            .join("agent-body-test-rx")
            .join(format!("aopcc_pending_{}_{}.json", std::process::id(), final_id));
    }
    crate::config::effective_data_dir()
        .join("tmp")
        .join(format!("aopcc_pending_{}.json", final_id))
}

fn load_active_pending_aopcc(path: &std::path::Path, now_ts: i64) -> Vec<PendingAopccEntry> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let parsed: Vec<PendingAopccEntry> = serde_json::from_str(&raw).unwrap_or_default();
    parsed
        .into_iter()
        .filter(|e| now_ts >= e.prescribed_at && (now_ts - e.prescribed_at) <= AOPCC_PENDING_TTL_SECS)
        .collect()
}

fn save_pending_aopcc(path: &std::path::Path, entries: &[PendingAopccEntry]) {
    if entries.is_empty() {
        if path.exists() {
            if let Err(e) = fs::remove_file(path) {
                eprintln!("[Prescription][WARN] 清理 AOPCC pending 文件失败 ({:?}): {}", path, e);
            }
        }
        return;
    }
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("[Prescription][WARN] 创建 AOPCC pending 目录失败 ({:?}): {}", parent, e);
            return;
        }
    }
    if let Ok(json) = serde_json::to_string(entries) {
        if let Err(e) = fs::write(path, json) {
            eprintln!("[Prescription][WARN] 写入 AOPCC pending 文件失败 ({:?}): {}", path, e);
        }
    }
}

/// 记录新处方或抑制 180s 窗口内同 `(conv_id, tool_family, failure_kind)` 的重复处方
pub fn record_or_dedup_pending_aopcc(
    conv_id: &str,
    tool_name: &str,
    failure_kind: &str,
    target: &str,
    now_ts: i64,
) -> AopccPendingAction {
    let path = aopcc_pending_path_for_conv(conv_id);
    let family = normalize_aopcc_tool_family(tool_name);
    let mut entries = load_active_pending_aopcc(&path, now_ts);
    if let Some(existing) = entries
        .iter_mut()
        .find(|e| e.tool_family == family && e.failure_kind == failure_kind)
    {
        existing.repeat_count = existing.repeat_count.saturating_add(1);
        let repeat_count = existing.repeat_count;
        save_pending_aopcc(&path, &entries);
        return AopccPendingAction::SuppressRepeat { repeat_count };
    }
    entries.retain(|e| e.tool_family != family);
    entries.push(PendingAopccEntry {
        tool_family: family,
        failure_kind: failure_kind.to_string(),
        target: target.to_string(),
        prescribed_at: now_ts,
        repeat_count: 0,
    });
    if entries.len() > 8 {
        let drop_n = entries.len() - 8;
        entries.drain(0..drop_n);
    }
    save_pending_aopcc(&path, &entries);
    AopccPendingAction::EmitNew
}

/// 工具成功时核销同 `tool_family` 在 180s 窗口内的 Pending AOPCC 条目
pub fn resolve_pending_aopcc_on_success(
    conv_id: &str,
    tool_name: &str,
    now_ts: i64,
) -> Option<PendingAopccEntry> {
    let path = aopcc_pending_path_for_conv(conv_id);
    if !path.exists() {
        return None;
    }
    let family = normalize_aopcc_tool_family(tool_name);
    let mut entries = load_active_pending_aopcc(&path, now_ts);
    let idx = entries.iter().position(|e| e.tool_family == family);
    let resolved = idx.map(|i| entries.remove(i));
    save_pending_aopcc(&path, &entries);
    resolved
}

fn short_sid(conv_id: &str) -> String {
    let trimmed = conv_id.trim();
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.chars().take(16).collect()
    }
}

/// Hook 桥接层：处理 AOPCC 失败诊断（去重、审计、遥测、精简处方注入）
pub fn handle_bridge_aopcc_failure(
    storage: &crate::storage::Storage,
    conv_id: &str,
    mapped_lower: &str,
    tname: &str,
    concurrency_mode: &str,
    rx: &crate::hooks::FailureRecoveryPrescription,
) -> bool {
    let now_ts = chrono::Utc::now().timestamp();
    let sid = short_sid(conv_id);
    let detail = format!("sid={} kind={} target={}", sid, rx.failure_kind, rx.target);
    match record_or_dedup_pending_aopcc(conv_id, mapped_lower, &rx.failure_kind, &rx.target, now_ts) {
        AopccPendingAction::EmitNew => {
            crate::audit::AuditLogger::record_best_effort(
                storage,
                crate::audit::AuditEventInput::in_agent("hook", "hook_post_recovery", tname)
                    .with_target("tool_target", rx.target.clone())
                    .with_concurrency_mode(concurrency_mode.to_string())
                    .with_outcome("recovered")
                    .with_elapsed_us(rx.elapsed_us as i64)
                    .with_delta(serde_json::json!({
                        "failure_kind": rx.failure_kind,
                        "root_cause": rx.root_cause,
                        "lease_downgraded": rx.lease_downgraded,
                        "recovery_actions": rx.recovery_actions,
                    })),
            );
            crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort(
                storage,
                "aopcc_recovery",
                "hooks",
                tname,
                "aopcc_recovery",
                "prescribed",
                &detail,
            );
            let hint = format_compact_aopcc_hint(&rx.failure_kind, &rx.root_cause, &rx.recovery_actions);
            let rx_conv = if conv_id.trim().is_empty() { "default" } else { conv_id };
            push_rx_hint(rx_conv, &hint);
            true
        }
        AopccPendingAction::SuppressRepeat { repeat_count } => {
            if repeat_count == 1 {
                crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort(
                    storage,
                    "aopcc_recovery",
                    "hooks",
                    tname,
                    "aopcc_recovery",
                    "repeat_fail",
                    &detail,
                );
            }
            false
        }
    }
}

/// Hook 桥接层：工具成功时核销同工具族 Pending AOPCC 并写入诚实 `recovered` 遥测
pub fn handle_bridge_aopcc_success(
    storage: &crate::storage::Storage,
    conv_id: &str,
    mapped_lower: &str,
    tname: &str,
) -> bool {
    let now_ts = chrono::Utc::now().timestamp();
    let Some(entry) = resolve_pending_aopcc_on_success(conv_id, mapped_lower, now_ts) else {
        return false;
    };
    let sid = short_sid(conv_id);
    let detail = format!("sid={} kind={} target={}", sid, entry.failure_kind, entry.target);
    crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort(
        storage,
        "aopcc_recovery",
        "hooks",
        tname,
        "aopcc_recovery",
        "recovered",
        &detail,
    );
    true
}

const AOPCC_PENDING_STATE_SUBDIR: &str = "aopcc_pending_state";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PrescriptionPendingState {
    sid: String,
    failure_code: String,
    tool_name: String,
    tool_family: String,
    marked_at_epoch: i64,
}

fn pending_state_path(cfg: &crate::config::Config, sid: &str, tool_family: &str) -> PathBuf {
    let clean = |s: &str| -> String {
        let out: String = s
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .take(48)
            .collect();
        if out.is_empty() {
            "default".to_string()
        } else {
            out
        }
    };
    cfg.effective_temp_dir()
        .join(AOPCC_PENDING_STATE_SUBDIR)
        .join(format!("{}__{}.json", clean(sid), clean(tool_family)))
}

/// 在 `cfg.effective_temp_dir()/aopcc_pending_state/` 原子写入待决恢复状态（TTL 180s）
pub fn mark_prescription_pending(
    cfg: &crate::config::Config,
    sid: &str,
    failure_code: &str,
    tool_name: &str,
) {
    let sid_trim = sid.trim();
    if sid_trim.is_empty() {
        return;
    }
    let family = normalize_aopcc_tool_family(tool_name);
    let path = pending_state_path(cfg, sid_trim, &family);
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(e) = fs::create_dir_all(parent) {
        eprintln!("[Prescription][WARN] 创建 aopcc_pending_state 目录失败 ({:?}): {}", parent, e);
        return;
    }
    let state = PrescriptionPendingState {
        sid: sid_trim.to_string(),
        failure_code: failure_code.trim().to_string(),
        tool_name: tool_name.trim().to_string(),
        tool_family: family,
        marked_at_epoch: chrono::Utc::now().timestamp(),
    };
    let Ok(json) = serde_json::to_string(&state) else {
        return;
    };
    let tmp_path = path.with_extension(format!("tmp.{}", std::process::id()));
    if let Err(e) = fs::write(&tmp_path, json) {
        eprintln!("[Prescription][WARN] 写入 aopcc_pending_state 临时文件失败 ({:?}): {}", tmp_path, e);
        return;
    }
    if let Err(e) = fs::rename(&tmp_path, &path) {
        eprintln!("[Prescription][WARN] 原子替换 aopcc_pending_state 失败 ({:?}): {}", path, e);
        if tmp_path.exists() {
            if let Err(re) = fs::remove_file(&tmp_path) {
                eprintln!("[Prescription][WARN] 清理临时文件失败 ({:?}): {}", tmp_path, re);
            }
        }
    }
}

/// 同工具族在 180s TTL 内成功时，清理待决文件并发出零 Token `recovered` 遥测
pub fn resolve_pending_prescription_on_success(
    cfg: &crate::config::Config,
    sid: &str,
    tool_name: &str,
) {
    let sid_trim = sid.trim();
    if sid_trim.is_empty() {
        return;
    }
    let family = normalize_aopcc_tool_family(tool_name);
    let path = pending_state_path(cfg, sid_trim, &family);
    if !path.exists() {
        return;
    }
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[Prescription][WARN] 读取 aopcc_pending_state 失败 ({:?}): {}", path, e);
            return;
        }
    };
    if let Err(e) = fs::remove_file(&path) {
        eprintln!("[Prescription][WARN] 删除 aopcc_pending_state 失败 ({:?}): {}", path, e);
    }
    let Ok(state) = serde_json::from_str::<PrescriptionPendingState>(&raw) else {
        return;
    };
    let now_ts = chrono::Utc::now().timestamp();
    if now_ts < state.marked_at_epoch || (now_ts - state.marked_at_epoch) > AOPCC_PENDING_TTL_SECS {
        return;
    }
    let detail = format!(
        "sid={};code={};tool={}",
        short_sid(sid_trim),
        state.failure_code,
        tool_name.trim()
    );
    crate::hooks::telemetry_sink::record_feature_event_best_effort(
        "aopcc_recovery",
        "hooks",
        tool_name,
        "next_hop_recovery",
        "recovered",
        &detail,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_test_binary_isolates_rx_cache_and_skips_live_injection_ledger() {
        assert!(is_test_binary());
        let p = rx_cache_path_for_conv("test-iso-conv");
        let tmp_prefix = std::env::temp_dir().join("agent-body-test-rx");
        if std::env::var_os("AGENT_BODY_RX_CACHE_DIR").is_none() {
            assert!(
                p.starts_with(&tmp_prefix),
                "expected temp rx cache path, got {:?}",
                p
            );
            assert!(!p.to_string_lossy().contains("/.agent-body/tmp/"));
        }

        if std::env::var_os("AGENT_BODY_PRESCRIPTION_INJECTIONS").is_none() {
            let live_path = injections_path();
            let before = fs::metadata(&live_path).map(|m| m.len()).unwrap_or(0);
            record_injection("test-iso-should-not-write", "[agent-body 效能处方] noop");
            let after = fs::metadata(&live_path).map(|m| m.len()).unwrap_or(0);
            assert_eq!(before, after, "cargo test must not mutate live injection ledger");
        }
    }

    #[test]
    fn test_classify_injection_source_all_markers() {
        let cases = [
            ("[agent-body 文件骨架导览] foo.rs", "outline"),
            ("[agent-body 水位档位切换: compact (55.0%)]", "watermark"),
            ("[agent-body AOPCC 自愈处方 | timeout]", "aopcc_recovery"),
            ("[agent-body 效能处方] 减少整读", "remedy"),
            ("[agent-body 跨会话 ReadLedger 摘要复用] a.rs", "read_ledger"),
            ("[agent-body ReadLedger] 文件 a.rs 已读取", "read_ledger"),
            ("[agent-body Token 护栏] 已裁剪", "token_guard"),
            ("[agent-body 命令改写] 已注入上限", "token_guard"),
            ("[agent-body TokenGuard] blocked", "token_guard"),
            ("[agent-body 跨大脑接力] cp-1", "handoff_capsule"),
            ("[agent-body 接力胶囊] cp-2", "handoff_capsule"),
            ("[Agent Body 接力胶囊] cp-3", "handoff_capsule"),
            ("🧭 [编辑前风险感知] hot_core.rs 下游直接引用 4 处", "preflight_edit"),
            ("[宿主经验提示 | mem-tip-1] 曾解决 `cargo test` 类似故障", "procedural_playbook"),
            ("[agent-body 循环熔断] 连续失败 3 次", "loop_breaker"),
            ("[agent-body 验证门禁] 尚有未验证脏源码", "verify_gate"),
            ("[agent-body 预算护栏] 已消耗 82% 预算", "budget_guard"),
            ("[历史接力已收口] 上一自动胶囊 cp-auto-1 对应改动已收口", "handoff_verify"),
            ("[agent-body 污点护栏] 会话携带污点", "session_taint"),
            ("[agent-body CaMeL 污点提级 | L2_SUPERVISED] 外部输入", "session_taint"),
            ("[agent-body CaMeL 高危污点提级 | L2_SUPERVISED] 双污点", "session_taint"),
            ("⏳ [协作锁临期] lock-1 剩30s", "coordination_lock"),
            ("[agent-body 工具预检] 宿主机 PATH 未安装 fd", "tool_preflight"),
            ("[agent-body 降级告警] 本体存储暂不可用", "degraded_mode"),
            ("[Agent Body 自动开工简报]\nready", "brief"),
            ("完全未知的提示文本", "unknown"),
        ];
        for (hint, expected) in cases {
            assert_eq!(classify_injection_source(hint), expected, "hint={hint}");
        }
    }

    #[test]
    fn test_is_test_exe_path_covers_deps_and_build_out_layouts() {
        assert!(is_test_exe_path(
            "/root/new/src/agent-body/target/debug/deps/wave3_integration-abc123"
        ));
        assert!(is_test_exe_path(
            "C:\\repo\\target\\debug\\deps\\hooks_integration.exe"
        ));
        assert!(is_test_exe_path(
            "/root/new/src/agent-body/target/debug/build/agent-body/1234abcd/out/hooks_integration"
        ));
        assert!(is_test_exe_path(
            "C:\\repo\\target\\debug\\build\\agent-body\\1234abcd\\out\\hooks_integration.exe"
        ));
        assert!(!is_test_exe_path(
            "/root/new/src/agent-body/target/debug/agent-body"
        ));
        assert!(!is_test_exe_path(
            "/root/new/src/agent-body/target/release/agent-body"
        ));
        assert!(!is_test_exe_path("/root/.local/bin/agent-body"));
    }

    #[test]
    fn test_push_rx_hint_caps_nav_bytes_without_blocking_guardrails() {
        let conv = format!("test-nav-cap-{}", std::process::id());
        let path = rx_cache_path_for_conv(&conv);
        let _ = fs::remove_file(&path);

        let nav1 = format!("[agent-body 文件骨架导览] a.rs\n{}", "line_item_1234567890\n".repeat(45));
        assert!(push_rx_hint(&conv, &nav1));
        let after_first = fs::read_to_string(&path).expect("rx after first nav");
        assert!(
            after_first.len() <= MAX_NAV_RX_BYTES,
            "first nav hint must be capped at {}B, got {}B",
            MAX_NAV_RX_BYTES,
            after_first.len()
        );

        let nav2 = format!("[agent-body ReadLedger] b.rs\n{}", "extra_nav_detail_0123\n".repeat(25));
        assert!(!push_rx_hint(&conv, &nav2), "second nav hint must be skipped once nav cap reached");

        let guard = "[agent-body 循环熔断] 连续失败 3 次，请切换排查策略";
        assert!(push_rx_hint(&conv, guard), "guardrail hint must never be blocked by nav cap");
        let after_guard = fs::read_to_string(&path).expect("rx after guard");
        assert!(after_guard.contains(guard));

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_push_rx_hint_replaces_and_caps_aopcc_recovery() {
        let conv = format!("test-aopcc-cap-{}", std::process::id());
        let path = rx_cache_path_for_conv(&conv);
        let _ = fs::remove_file(&path);

        let rx1 = format!("[agent-body AOPCC 自愈处方 | err1] {}", "detail_one_".repeat(80));
        let rx2 = format!("[agent-body AOPCC 自愈处方 | err2] {}", "detail_two_".repeat(80));
        let rx3 = format!("[agent-body AOPCC 自愈处方 | err3] {}", "detail_three_".repeat(80));
        assert!(push_rx_hint(&conv, &rx1));
        assert!(push_rx_hint(&conv, &rx2));
        assert!(push_rx_hint(&conv, &rx3));

        let final_txt = fs::read_to_string(&path).expect("rx after aopcc pushes");
        assert!(
            final_txt.len() <= MAX_AOPCC_RX_BYTES,
            "aopcc hint must be capped at {}B, got {}B",
            MAX_AOPCC_RX_BYTES,
            final_txt.len()
        );
        assert!(final_txt.contains("err3"));
        assert!(!final_txt.contains("err1"));
        assert!(!final_txt.contains("err2"));
        assert_eq!(final_txt.matches("[agent-body AOPCC 自愈处方").count(), 1);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_wave5_split_injection_segments_and_320b_aopcc_cap() {
        assert_eq!(MAX_AOPCC_RX_BYTES, 320);
        let compound = "[agent-body 文件骨架导览] a.rs\n\n[agent-body AOPCC 自愈处方 | timeout] retry\n\n[agent-body 预算护栏] 80%";
        let segs = split_injection_segments(compound);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].0, "outline");
        assert_eq!(segs[1].0, "aopcc_recovery");
        assert_eq!(segs[2].0, "budget_guard");

        // UTF-8 中文安全截断 <= 320B
        let long_cn = format!("[agent-body AOPCC 自愈处方 | err] {}", "中文字段".repeat(80));
        let clipped = truncate_utf8_bytes(&long_cn, MAX_AOPCC_RX_BYTES);
        assert!(clipped.len() <= 320);
        assert!(std::str::from_utf8(clipped.as_bytes()).is_ok());
    }

    #[test]
    fn test_compact_aopcc_hint_keeps_single_action_and_prefix() {
        let actions = vec![
            "先检查 --help 确认子命令参数".to_string(),
            "不要重复猜参数".to_string(),
            "必要时查阅手册".to_string(),
        ];
        let hint = format_compact_aopcc_hint("CLI_USAGE_ERROR", "命令行参数拼写有误", &actions);
        assert_eq!(classify_injection_source(&hint), "aopcc_recovery");
        assert!(hint.contains("建议: 先检查 --help 确认子命令参数"));
        assert!(!hint.contains("不要重复猜参数"));
        assert!(!hint.contains("必要时查阅手册"));
        assert!(hint.len() <= MAX_AOPCC_RX_BYTES);
    }

    #[test]
    fn test_pending_aopcc_dedup_ttl_and_tool_family_resolution() {
        let conv = format!("test-aopcc-pending-{}", std::process::id());
        let p = aopcc_pending_path_for_conv(&conv);
        let _ = fs::remove_file(&p);

        let t0 = 1_700_000_000i64;
        assert_eq!(
            record_or_dedup_pending_aopcc(&conv, "run_command", "CLI_USAGE_ERROR", "cli:usage", t0),
            AopccPendingAction::EmitNew
        );
        assert_eq!(
            record_or_dedup_pending_aopcc(&conv, "bash", "CLI_USAGE_ERROR", "cli:usage", t0 + 15),
            AopccPendingAction::SuppressRepeat { repeat_count: 1 }
        );
        assert_eq!(
            record_or_dedup_pending_aopcc(&conv, "run_command", "CLI_USAGE_ERROR", "cli:usage", t0 + 30),
            AopccPendingAction::SuppressRepeat { repeat_count: 2 }
        );
        // 中间 edit_file 成功不得误消 run_command 的 pending
        assert!(resolve_pending_aopcc_on_success(&conv, "edit_file", t0 + 40).is_none());
        // 同工具族 run_command 成功应核销 pending
        let resolved = resolve_pending_aopcc_on_success(&conv, "run_command", t0 + 60)
            .expect("should resolve run_command pending");
        assert_eq!(resolved.failure_kind, "CLI_USAGE_ERROR");
        assert_eq!(resolved.repeat_count, 2);
        assert!(!p.exists(), "pending file should be deleted when empty");

        // 超过 180s 后重新发射
        assert_eq!(
            record_or_dedup_pending_aopcc(&conv, "run_command", "SQLITE_SCHEMA", "sqlite:schema_sql", t0),
            AopccPendingAction::EmitNew
        );
        assert_eq!(
            record_or_dedup_pending_aopcc(&conv, "run_command", "SQLITE_SCHEMA", "sqlite:schema_sql", t0 + 181),
            AopccPendingAction::EmitNew
        );
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn test_mark_and_resolve_pending_prescription_atomic_state() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let mut cfg = crate::config::Config::default();
        cfg.workspace.temp_dir = tmp.path().join("tmp");

        mark_prescription_pending(&cfg, "sid-rx-1", "TIMEOUT", "run_command");
        let path = pending_state_path(&cfg, "sid-rx-1", "run_command");
        assert!(path.exists(), "pending state file must be created");

        // Different tool family should not remove run_command pending file
        resolve_pending_prescription_on_success(&cfg, "sid-rx-1", "edit_file");
        assert!(path.exists());

        // Same tool family removes pending file cleanly
        resolve_pending_prescription_on_success(&cfg, "sid-rx-1", "bash");
        assert!(!path.exists(), "pending state file must be removed on recovery");
    }

    #[test]
    fn test_classify_new_emitter_markers_and_recover_concatenated_jsonl() {
        assert_eq!(classify_injection_source("[agent-body 风险预警] 检测到锁冲突"), "risk_warning");
        assert_eq!(classify_injection_source("[agent-body 阻断] 高危操作已拦截"), "guard_block");
        assert_eq!(classify_injection_source("[RolePack:ops v1 | level=L1]"), "role_pack");
        assert_eq!(classify_injection_source("ROLE_PACK_REDLINE: forbidden"), "role_pack");
        assert_eq!(classify_injection_source("TEMPORAL_POLICY: change window frozen"), "reflex_bus");
        assert_eq!(classify_injection_source("CHANGE_WINDOW: maintenance active"), "reflex_bus");
        assert_eq!(classify_injection_source("[agent-body 变更窗口] 冻结中"), "reflex_bus");
        assert_eq!(classify_injection_source("[agent-body 反射总线] 提醒"), "reflex_bus");
        assert_eq!(classify_injection_source("[agent-body 幂等] 重复键"), "reflex_bus");

        let tmp = tempfile::TempDir::new().expect("tempdir");
        let ledger = tmp.path().join("rx.jsonl");
        let r1 = serde_json::json!({"conv_id":"c1","injected_at":"2026-12-30T00:00:00Z","injected_ts":1,"bytes":10,"est_tokens":3,"source":"outline"}).to_string();
        let r2 = serde_json::json!({"conv_id":"c2","injected_at":"2026-12-30T00:00:01Z","injected_ts":2,"bytes":20,"est_tokens":6,"source":"watermark"}).to_string();
        let r3 = serde_json::json!({"conv_id":"c3","injected_at":"2026-12-30T00:00:02Z","injected_ts":3,"bytes":30,"est_tokens":9,"source":"risk_warning"}).to_string();
        fs::write(&ledger, format!("{}{}\n{}\n", r1, r2, r3)).expect("write ledger");
        let loaded = load_injections_at(&ledger);
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].conv_id, "c1");
        assert_eq!(loaded[1].conv_id, "c2");
        assert_eq!(loaded[2].conv_id, "c3");
        assert_eq!(loaded[2].source, "risk_warning");
    }

    #[test]
    fn test_compact_injections_atomic_no_tmp_residue() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let ledger = tmp.path().join("prescription_injections.jsonl");
        let total_valid = INJECTION_LEDGER_MAX_LINES + 50;
        let mut raw = String::new();
        for i in 0..total_valid {
            if i == 10 || i == total_valid / 2 {
                raw.push_str("{\"conv_id\":\"torn-line\n");
            }
            let rec = InjectionRecord {
                conv_id: format!("conv-{}", i),
                injected_at: "2026-12-30T00:00:00Z".to_string(),
                injected_ts: i as i64,
                bytes: 16,
                est_tokens: 4,
                source: "outline".to_string(),
            };
            raw.push_str(&serde_json::to_string(&rec).expect("serialize"));
            raw.push('\n');
        }
        fs::write(&ledger, raw).expect("write raw ledger");

        compact_injections(&ledger);

        let compacted = fs::read_to_string(&ledger).expect("read compacted");
        let lines: Vec<&str> = compacted.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(lines.len(), INJECTION_LEDGER_MAX_LINES);
        for line in &lines {
            let parsed: InjectionRecord =
                serde_json::from_str(line).expect("every compacted line must be valid JSON");
            assert_eq!(parsed.source, "outline");
        }
        let first: InjectionRecord = serde_json::from_str(lines[0]).expect("parse first");
        let last: InjectionRecord =
            serde_json::from_str(lines[lines.len() - 1]).expect("parse last");
        assert_eq!(first.conv_id, "conv-50");
        assert_eq!(last.conv_id, format!("conv-{}", total_valid - 1));

        let tmp_residue: Vec<String> = fs::read_dir(tmp.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| name.contains(".tmp."))
            .collect();
        assert!(tmp_residue.is_empty(), "unexpected tmp residue: {:?}", tmp_residue);
    }

    #[test]
    fn test_classify_injection_source_covers_all_active_hook_prefixes() {
        let cases = [
            ("[agent-body 文件骨架导览] foo.rs", "outline"),
            ("[agent-body 水位档位切换: L1->L2]", "watermark"),
            ("[agent-body AOPCC 自愈处方 | CLI_USAGE_ERROR]", "aopcc_recovery"),
            ("[agent-body 跨会话 ReadLedger] 已读片段", "read_ledger"),
            ("[agent-body 编辑前风险感知] 高关联文件", "preflight_edit"),
            ("[宿主经验提示 | run_command] 建议先检查环境", "procedural_playbook"),
            ("[agent-body 循环熔断] 连续失败", "loop_breaker"),
            ("[agent-body 验证门禁] 请先跑测试", "verify_gate"),
            ("[agent-body 预算护栏] token 临近上限", "budget_guard"),
            ("⏳ [协作锁临期] foo.rs，请及时续期", "coordination_lock"),
            ("[agent-body 污点护栏] 外发提级", "session_taint"),
            ("[agent-body 反射总线] 提醒", "reflex_bus"),
            ("[RolePack:ops v1 | level=L1]", "role_pack"),
            ("[agent-body 风险预警] 检测到锁冲突", "risk_warning"),
            ("[agent-body 阻断] 高危操作已拦截", "guard_block"),
        ];
        for (hint, expected) in cases {
            let actual = classify_injection_source(hint);
            assert_ne!(actual, "unknown", "hint must be attributed: {hint}");
            assert_eq!(actual, expected, "hint={hint}");
        }
    }
}
