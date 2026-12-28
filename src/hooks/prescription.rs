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
const MAX_AOPCC_RX_BYTES: usize = 600;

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
            .join(format!("agy_rx_{}.txt", final_id));
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".agent-body")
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
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".agent-body")
        .join("prescription_injections.jsonl")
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
    } else {
        "unknown"
    }
}

/// 追加一条注入记录（失败只告警，**绝不阻断注入主链路**）
pub fn record_injection(conv_id: &str, hint: &str) {
    // 测试二进制默认**不写生产账本**——否则一次 `cargo test` 就会污染用户的真实数据；
    // 显式设置 `AGENT_BODY_PRESCRIPTION_INJECTIONS` 时以显式路径为准（测试可自行断言账本内容）。
    if std::env::var_os("AGENT_BODY_PRESCRIPTION_INJECTIONS").is_none() && is_test_binary() {
        return;
    }
    let now = chrono::Utc::now();
    let rec = InjectionRecord {
        conv_id: conv_id.to_string(),
        injected_at: now.to_rfc3339(),
        injected_ts: now.timestamp(),
        bytes: hint.len() as u64,
        est_tokens: crate::benchmark::provenance::estimate_tokens(hint).max(0) as u64,
        source: classify_injection_source(hint).to_string(),
    };
    let Ok(line) = serde_json::to_string(&rec) else {
        eprintln!("[Prescription][WARN] 序列化注入记录失败");
        return;
    };
    let path = injections_path();
    if let Some(parent) = path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("[Prescription][WARN] 创建注入账本目录失败 ({:?}): {}", parent, e);
            return;
        }
    }
    let appended = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&path)?;
        writeln!(f, "{}", line)?;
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
        .filter_map(|l| {
            let t = l.trim();
            if t.is_empty() {
                None
            } else {
                serde_json::from_str::<InjectionRecord>(t).ok()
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

/// 压缩注入账本：只保留最近 `INJECTION_LEDGER_MAX_LINES` 条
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
    if let Err(e) = fs::write(path, buf) {
        eprintln!("[Prescription][WARN] 压缩注入账本失败 ({:?}): {}", path, e);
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
}
