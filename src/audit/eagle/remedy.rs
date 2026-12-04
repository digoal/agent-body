//! Phase 91: Eagle 处方回灌（Remedy Feedback Loop）
//!
//! Phase 90 把「Agent 在烧什么 token」测了出来，但结论停在报表里——**浪费的认知没有回到 Agent**。
//! Phase 91 补上这条回路：
//!
//! ```text
//! 观测(Phase 90 效能画像) → 会话级归因(本模块) → 处方(可执行指令)
//!        → 回灌(rx_cache → PreInvocation 注入) → Agent 行为改变
//!        → 沉淀(memories type=experience) → 下次开工简报召回
//! ```
//!
//! 边界（严守）：
//! - 只做**会话级**浪费归因；agent 级 / 全局级问题仍留在画像层
//! - 处方有字节预算（本体不能自己变成新的上下文浪费源）
//! - 回灌与沉淀均带节流与指纹去重，避免重复注入
//! - 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::storage::models::{AuditEventRecord, AuditQueryFilter, MemoryRecord};
use crate::storage::Storage;

/// 处方文本字节预算（超过则裁剪，避免本体挤占上下文）
pub const REMEDY_MAX_BYTES: usize = 900;
/// 重复调用判定时间窗（秒）——同一目标在该窗口内被再次发起才算浪费
const REPEAT_WINDOW_SECS: i64 = 300;
/// 大输出阈值（字节），对标 Eagle R5
const LARGE_OUTPUT_BYTES: u64 = 16 * 1024;
/// 产生处方所需的最小会话动作事件数（过短的会话不值得开处方）
pub const MIN_SESSION_EVENTS: usize = 4;
/// 触发「重复调用」处方所需的最小重复次数（读类动作）
const MIN_REPEAT_CALLS: u64 = 3;
/// 触发「重复调用」处方所需的最小重复次数（写类动作——反复改同一文件更像失控循环）
const MIN_REPEAT_CALLS_WRITE: u64 = 5;
/// 触发「零命中召回」处方所需的最小次数
const MIN_ZERO_HIT_CALLS: u64 = 2;

/// 动作性质（决定重复阈值与处方方向）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionKind {
    /// 读类：读取、检索、查看
    Read,
    /// 写类：写入、编辑
    Write,
    /// 其他（本体工具调用等）
    Other,
}

/// 判定动作性质
fn action_kind(action: &str) -> ActionKind {
    let lower = action.to_ascii_lowercase();
    if lower.contains("write") || lower.contains("edit") || lower.contains("patch") {
        ActionKind::Write
    } else if lower.contains("read")
        || lower.contains("view")
        || lower.contains("grep")
        || lower.contains("search")
        || lower.contains("glob")
        || lower.contains("find")
        || lower.contains("cat")
    {
        ActionKind::Read
    } else {
        ActionKind::Other
    }
}

/// Phase 91: 判断会话 ID 是否为本体内部占位
///
/// 占位会话（`mcp-live` / `hook-live` / `default` …）不是真实客户端会话，
/// 无对应 rx_cache 通道，**不可回灌**。
pub fn is_placeholder_session(session_id: &str) -> bool {
    let s = session_id.trim();
    if s.is_empty() || s == "default" || s == "system" {
        return true;
    }
    if let Some(prefix) = s.strip_suffix("-live") {
        return !prefix.is_empty()
            && prefix
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '_');
    }
    false
}

/// 单条浪费发现（归因 + 证据 + 可执行处方）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemedyFinding {
    /// 浪费类型：repeat_call / retry_after_failure / zero_hit_recall / large_output
    pub kind: String,
    /// 被处方的动作指纹（`category:action`）；聚合型发现为空串
    pub action_fingerprint: String,
    /// 主要目标（路径 / 端口等）；聚合型发现为空串
    pub target_id: String,
    /// 严重级别：critical / warn / info
    pub severity: String,
    /// 带数字的证据
    pub evidence: String,
    /// 处置处方
    pub prescription: String,
    /// 浪费的 token 估算
    pub waste_tokens: u64,
    /// 浪费的调用次数
    pub wasted_calls: u64,
}

/// 会话级处方（可回灌给 Agent）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRemedy {
    /// 会话 ID（等于客户端 conversationId）
    pub conv_id: String,
    /// Agent ID
    pub agent_id: String,
    /// 最高严重级别
    pub severity: String,
    /// 浪费发现明细
    pub findings: Vec<RemedyFinding>,
    /// 渲染后的中文处方（可直接注入上下文）
    pub rendered: String,
    /// 处方 token 估算
    pub est_tokens: u64,
    /// 处方指纹（用于去重：同一指纹不重复回灌、不重复沉淀）
    pub fingerprint: String,
}

/// 严重级别排序权重（越小越严重）
pub(crate) fn severity_rank(severity: &str) -> u8 {
    match severity {
        "critical" => 0,
        "warn" => 1,
        _ => 2,
    }
}

/// 解析 ISO 8601 时间戳为 Unix 秒
fn event_ts(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|d| d.timestamp())
}

/// 截断为不超过 `max_bytes` 字节的合法 UTF-8 前缀
fn clip_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// 动作性质对应的重复阈值
fn min_repeat_calls(kind: ActionKind) -> u64 {
    match kind {
        ActionKind::Write => MIN_REPEAT_CALLS_WRITE,
        _ => MIN_REPEAT_CALLS,
    }
}

/// 升级为 critical 的重复次数阈值
fn critical_repeat_calls(kind: ActionKind) -> u64 {
    match kind {
        // 写类一旦触到阈值即是失控循环（反复改写同一文件）
        ActionKind::Write => MIN_REPEAT_CALLS_WRITE,
        _ => 8,
    }
}

/// 按动作性质给出的处置处方
fn prescription_for(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Read => {
            "同一目标被反复读入是纯浪费：先用本体索引检索（body_asset_search）定位，或按行切片读取；确需重读时先确认前一次结果是否已被覆盖"
        }
        ActionKind::Write => {
            "同一文件被反复改写，通常说明上一次改动未生效或目标未达成：先读回当前内容确认状态再改；连续改写同一文件应停下来重新规划，而不是继续重试"
        }
        ActionKind::Other => {
            "同一目标被反复调用：先确认上一次调用是否已生效（本体调用多为幂等，重复调用只会白烧 token）"
        }
    }
}

/// 目标级动作累加器
struct TargetAcc {
    fingerprint: String,
    target_id: String,
    kind: ActionKind,
    timestamps: Vec<i64>,
    failures: u64,
    est_tokens: u64,
}

/// 指纹级浪费累加器
struct FpWaste {
    /// 各目标的重复次数（目标 ID → 重复次数）
    targets: BTreeMap<String, u64>,
    /// 动作性质
    kind: ActionKind,
    /// 该指纹的总调用次数
    calls: u64,
    /// 浪费 token 估算
    waste_tokens: u64,
}

/// Phase 91: 构建会话级处方
///
/// - `events`：审计事件（可含多个会话，按 `conv_id` 过滤）
/// - `conv_id`：目标会话 ID（空串表示不过滤）
///
/// 无可行动浪费时返回 `None`——**本体不制造噪音**。
pub fn build_session_remedy(
    events: &[AuditEventRecord],
    conv_id: &str,
) -> Option<SessionRemedy> {
    let refs: Vec<&AuditEventRecord> = events.iter().collect();
    build_session_remedy_refs(&refs, conv_id)
}

/// Phase 91: 构建会话级处方（借用版，避免聚合层拷贝事件）
pub fn build_session_remedy_refs(
    events: &[&AuditEventRecord],
    conv_id: &str,
) -> Option<SessionRemedy> {
    use crate::audit::eagle::efficiency::{scope_of, Scope};

    let scoped: Vec<&AuditEventRecord> = events
        .iter()
        .copied()
        .filter(|ev| conv_id.is_empty() || ev.session_id == conv_id)
        .filter(|ev| scope_of(&ev.category) == Scope::Action)
        .collect();

    if scoped.len() < MIN_SESSION_EVENTS {
        return None;
    }

    // 占位会话没有对应 rx_cache 通道，开不了处方
    let session_id = scoped
        .first()
        .map(|ev| ev.session_id.clone())
        .unwrap_or_default();
    if is_placeholder_session(&session_id) {
        return None;
    }

    let agent_id = scoped
        .first()
        .map(|ev| crate::audit::eagle::normalize_agent_id(ev.actor_id.as_str()))
        .unwrap_or_else(|| crate::audit::eagle::LEGACY_AGENT_ID.to_string());

    // ── 目标级时间线（仅带 target_id 的动作可归因）──
    let mut targets: BTreeMap<String, TargetAcc> = BTreeMap::new();
    let mut zero_hit_calls = 0u64;
    let mut recall_calls = 0u64;
    let mut large_output_calls = 0u64;
    let mut large_output_tokens = 0u64;
    let mut total_failures = 0u64;

    for ev in &scoped {
        let fingerprint = format!("{}:{}", ev.category, ev.action);
        let out_bytes = ev
            .before_after_delta
            .get("out_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let est_tokens = ev
            .before_after_delta
            .get("est_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if ev.outcome == "failed" || ev.outcome == "blocked" {
            total_failures += 1;
        }

        if out_bytes >= LARGE_OUTPUT_BYTES {
            large_output_calls += 1;
            large_output_tokens += est_tokens.max(out_bytes / 4);
        }

        if ev.category == "memory_recall" {
            recall_calls += 1;
            let hits = ev
                .before_after_delta
                .get("hits")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if hits == 0 {
                zero_hit_calls += 1;
            }
        }

        if ev.target_id.is_empty() {
            continue;
        }
        let key = format!("{}||{}", fingerprint, ev.target_id);
        let entry = targets.entry(key).or_insert_with(|| TargetAcc {
            fingerprint: fingerprint.clone(),
            target_id: ev.target_id.clone(),
            kind: action_kind(&ev.action),
            timestamps: Vec::new(),
            failures: 0,
            est_tokens: 0,
        });
        entry.timestamps.push(event_ts(&ev.created_at).unwrap_or(0));
        entry.est_tokens += est_tokens;
        if ev.outcome == "failed" || ev.outcome == "blocked" {
            entry.failures += 1;
        }
    }

    // ── R1 重复调用 / R2 失败后重试 ──
    let mut fp_waste: BTreeMap<String, FpWaste> = BTreeMap::new();
    let mut retry_calls = 0u64;
    let mut retry_by_fp: BTreeMap<String, u64> = BTreeMap::new();

    for acc in targets.values() {
        let calls = acc.timestamps.len() as u64;
        if calls == 0 {
            continue;
        }
        let mut sorted = acc.timestamps.clone();
        sorted.sort_unstable();
        let mut rapid = 0u64;
        for pair in sorted.windows(2) {
            let gap = pair[1] - pair[0];
            if (0..=REPEAT_WINDOW_SECS).contains(&gap) {
                rapid += 1;
            }
        }
        if rapid >= min_repeat_calls(acc.kind) {
            let avg_tokens = acc.est_tokens / calls;
            let entry = fp_waste.entry(acc.fingerprint.clone()).or_insert_with(|| FpWaste {
                targets: BTreeMap::new(),
                kind: acc.kind,
                calls: 0,
                waste_tokens: 0,
            });
            *entry.targets.entry(acc.target_id.clone()).or_insert(0) += rapid;
            entry.calls += calls;
            entry.waste_tokens += rapid.saturating_mul(avg_tokens);
        }
        if acc.failures > 0 && calls >= 2 {
            retry_calls += calls - 1;
            *retry_by_fp.entry(acc.fingerprint.clone()).or_insert(0) += calls - 1;
        }
    }

    let mut findings: Vec<RemedyFinding> = Vec::new();

    // R1 重复调用
    for (fingerprint, waste) in &fp_waste {
        let repeats: u64 = waste.targets.values().sum();
        let top = waste
            .targets
            .iter()
            .max_by_key(|(_, v)| **v)
            .map(|(t, v)| format!("{} ×{}", t, v))
            .unwrap_or_else(|| "多目标".to_string());
        let pct = if waste.calls > 0 {
            (repeats as f64 * 100.0 / waste.calls as f64).round()
        } else {
            0.0
        };
        // 无输出计量通道时不谎报 token 代价
        let cost = if waste.waste_tokens > 0 {
            format!("，浪费约 {} tok", waste.waste_tokens)
        } else {
            "，该通道无输出计量".to_string()
        };
        findings.push(RemedyFinding {
            kind: "repeat_call".to_string(),
            action_fingerprint: fingerprint.clone(),
            target_id: waste
                .targets
                .iter()
                .max_by_key(|(_, v)| **v)
                .map(|(t, _)| t.clone())
                .unwrap_or_default(),
            severity: if repeats >= critical_repeat_calls(waste.kind) {
                "critical"
            } else {
                "warn"
            }
            .to_string(),
            evidence: format!(
                "重复调用 {}（主要目标 {}）：{}s 内重复 {} 次，占该动作 {}%{}",
                fingerprint,
                top,
                REPEAT_WINDOW_SECS,
                repeats,
                pct,
                cost
            ),
            prescription: prescription_for(waste.kind).to_string(),
            waste_tokens: waste.waste_tokens,
            wasted_calls: repeats,
        });
    }

    // R2 失败后原样重试
    let retry_fingerprint = retry_by_fp
        .iter()
        .max_by_key(|(_, v)| **v)
        .map(|(k, _)| k.clone())
        .unwrap_or_default();
    if retry_calls > 0 {
        findings.push(RemedyFinding {
            kind: "retry_after_failure".to_string(),
            action_fingerprint: retry_fingerprint.clone(),
            target_id: String::new(),
            severity: "critical".to_string(),
            evidence: format!(
                "{} 次调用在失败后被原样重试（窗口内共 {} 次失败）",
                retry_calls, total_failures
            ),
            prescription: "先定位失败根因（参数/依赖/端口）再重试；优先使用本体的乐观直通与 AOPCC 自愈处方，避免二次碰壁".to_string(),
            waste_tokens: 0,
            wasted_calls: retry_calls,
        });
    }

    // R3 记忆召回零命中
    if zero_hit_calls >= MIN_ZERO_HIT_CALLS {
        findings.push(RemedyFinding {
            kind: "zero_hit_recall".to_string(),
            action_fingerprint: "memory_recall:body_memory_search".to_string(),
            target_id: String::new(),
            severity: "warn".to_string(),
            evidence: format!(
                "{}/{} 次记忆召回零命中",
                zero_hit_calls, recall_calls
            ),
            prescription: "召回为空时不要重复同义检索：改用 Live 文件搜索或资产检索（body_asset_search）；或先把经验写入记忆再召回".to_string(),
            waste_tokens: 0,
            wasted_calls: zero_hit_calls,
        });
    }

    // R4 大输出挤占上下文
    if large_output_calls > 0 {
        findings.push(RemedyFinding {
            kind: "large_output".to_string(),
            action_fingerprint: String::new(),
            target_id: String::new(),
            severity: "warn".to_string(),
            evidence: format!(
                "{} 次工具输出超过 {}KB，合计约 {} tok",
                large_output_calls,
                LARGE_OUTPUT_BYTES / 1024,
                large_output_tokens
            ),
            prescription: "对大输出启用 distill 蒸馏或按行切片读取，避免整份进入上下文".to_string(),
            waste_tokens: large_output_tokens,
            wasted_calls: large_output_calls,
        });
    }

    if findings.is_empty() {
        return None;
    }

    findings.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| b.waste_tokens.cmp(&a.waste_tokens))
            .then_with(|| a.kind.cmp(&b.kind))
    });

    let severity = findings
        .first()
        .map(|f| f.severity.clone())
        .unwrap_or_else(|| "info".to_string());
    let rendered = render_remedy(conv_id, &findings);
    let est_tokens = crate::benchmark::provenance::estimate_tokens(&rendered).max(0) as u64;
    let fingerprint = crate::benchmark::provenance::sha256_hex(&rendered);

    Some(SessionRemedy {
        conv_id: conv_id.to_string(),
        agent_id,
        severity,
        findings,
        rendered,
        est_tokens,
        fingerprint,
    })
}

/// Phase 91: 渲染中文处方文本（受字节预算约束）
fn render_remedy(conv_id: &str, findings: &[RemedyFinding]) -> String {
    let short: String = conv_id.chars().take(12).collect();
    let mut out = format!("🦅 [agent-body 效能处方] 会话 {}\n", short);
    for (i, f) in findings.iter().enumerate() {
        let line = format!(
            "{}. [{}] {}\n   → {}\n",
            i + 1,
            f.severity,
            f.evidence,
            f.prescription
        );
        let remaining = REMEDY_MAX_BYTES.saturating_sub(out.len());
        if remaining < 80 {
            break;
        }
        out.push_str(&clip_utf8(&line, remaining));
    }
    clip_utf8(&out, REMEDY_MAX_BYTES)
}

/// Phase 91: 按会话聚合处方（供效能画像使用）
///
/// 只统计**真实客户端会话**（本体占位会话无 rx_cache 通道，不开处方）。
pub fn build_session_remedies(
    events: &[&AuditEventRecord],
    top_n: usize,
) -> Vec<SessionRemedy> {
    let mut by_session: std::collections::BTreeMap<String, Vec<&AuditEventRecord>> =
        std::collections::BTreeMap::new();
    for ev in events {
        if ev.session_id.is_empty() {
            continue;
        }
        by_session.entry(ev.session_id.clone()).or_default().push(ev);
    }
    let mut remedies: Vec<SessionRemedy> = by_session
        .iter()
        .filter_map(|(sid, evs)| build_session_remedy_refs(evs, sid))
        .collect();
    remedies.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| {
                b.findings.iter().map(|f| f.waste_tokens).sum::<u64>().cmp(
                    &a.findings.iter().map(|f| f.waste_tokens).sum::<u64>(),
                )
            })
            .then_with(|| a.conv_id.cmp(&b.conv_id))
    });
    remedies.truncate(top_n.clamp(1, 100));
    remedies
}

/// Phase 91: 从存储加载指定会话的审计事件
pub fn load_session_events(storage: &Storage, conv_id: &str) -> Vec<AuditEventRecord> {
    storage
        .query_audit_events(&AuditQueryFilter {
            domain: Some("IN_AGENT".to_string()),
            session_id: Some(conv_id.to_string()),
            limit: 5_000,
            ..Default::default()
        })
        .unwrap_or_default()
}

/// Phase 91: 从存储加载指定会话的处方
pub fn load_session_remedy(storage: &Storage, conv_id: &str) -> Option<SessionRemedy> {
    let rows = load_session_events(storage, conv_id);
    build_session_remedy(&rows, conv_id)
}

/// Phase 91: 把会话处方沉淀为跨会话经验（`memories` type=experience）
///
/// 沉淀门槛：critical 级，或浪费 token ≥ 1000——避免把噪音写进长期记忆。
/// 记忆 ID 由处方指纹派生，重复沉淀是幂等的。
pub fn persist_experience(storage: &Storage, remedy: &SessionRemedy) -> Option<String> {
    if remedy.findings.is_empty() {
        return None;
    }
    let critical = remedy
        .findings
        .iter()
        .any(|f| f.severity == "critical");
    let waste_tokens: u64 = remedy.findings.iter().map(|f| f.waste_tokens).sum();
    if !critical && waste_tokens < 1_000 {
        return None;
    }

    let mut body = format!(
        "Eagle 效能处方（会话 {}，Agent {}）：\n",
        remedy.conv_id, remedy.agent_id
    );
    for f in &remedy.findings {
        body.push_str(&format!(
            "- [{}] 症状：{}；证据：{}；处方：{}\n",
            f.kind, f.evidence, f.evidence, f.prescription
        ));
    }

    let redacted = crate::scanner::metadata::SecretRedactor::redact_preserving_newlines(&body);
    let sanitized = crate::scanner::metadata::PromptInjectionScanner::scan_and_sanitize(&redacted)
        .sanitized;

    let id = format!("mem-eagle-{}", &remedy.fingerprint[..16]);
    let mut tags = vec!["eagle_remedy".to_string()];
    for f in &remedy.findings {
        let tag = format!("eagle_{}", f.kind);
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }

    let record = MemoryRecord {
        provenance: "eagle_remedy".to_string(),
        confidence: 0.7,
        trust_level: "medium".to_string(),
        expires_at: None,
        last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        id: id.clone(),
        memory_type: "experience".to_string(),
        content: sanitized,
        summary: Some(format!(
            "Eagle 效能处方：{}（{} 条浪费发现）",
            remedy.severity,
            remedy.findings.len()
        )),
        source_agent: Some(remedy.agent_id.clone()),
        source_session: Some(remedy.conv_id.clone()),
        tags,
        weight: 0.7,
        pinned: false,
        status: "active".to_string(),
        embedding: Vec::new(),
    };

    storage.insert_memory(&record).ok()?;
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(
        category: &str,
        action: &str,
        target: &str,
        session: &str,
        outcome: &str,
        ts: &str,
        delta: serde_json::Value,
    ) -> AuditEventRecord {
        AuditEventRecord {
            event_id: format!("e-{}-{}", category, action),
            trace_id: "t1".to_string(),
            session_id: session.to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "mcp_client".to_string(),
            actor_id: "agt-test".to_string(),
            source_channel: "mcp".to_string(),
            category: category.to_string(),
            action: action.to_string(),
            target_type: "tool_arg".to_string(),
            target_id: target.to_string(),
            concurrency_mode: None,
            outcome: outcome.to_string(),
            before_after_delta: delta,
            elapsed_us: 100,
            evidence_sha256: "h".to_string(),
            created_at: ts.to_string(),
        }
    }

    fn ts(sec: i64) -> String {
        chrono::DateTime::from_timestamp(sec, 0)
            .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).unwrap_or_default())
            .to_rfc3339()
    }

    #[test]
    fn no_waste_yields_no_remedy() {
        let events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(200), serde_json::json!({})),
        ];
        assert!(build_session_remedy(&events, "s1").is_none());
    }

    #[test]
    fn short_session_yields_no_remedy() {
        let events = vec![ev(
            "tool_call",
            "edit_file",
            "/a.rs",
            "s1",
            "success",
            &ts(100),
            serde_json::json!({}),
        )];
        assert!(build_session_remedy(&events, "s1").is_none());
    }

    #[test]
    fn repeat_call_produces_critical_finding() {
        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "s1", "success", &ts(120), serde_json::json!({})),
        ];
        for i in 0..6 {
            events.push(ev(
                "tool_call",
                "edit_file",
                "/same.rs",
                "s1",
                "success",
                &ts(200 + i * 10),
                serde_json::json!({"est_tokens": 100}),
            ));
        }
        let remedy = build_session_remedy(&events, "s1").expect("remedy");
        assert_eq!(remedy.conv_id, "s1");
        assert_eq!(remedy.agent_id, "agt-test");
        let repeat = remedy
            .findings
            .iter()
            .find(|f| f.kind == "repeat_call")
            .expect("repeat finding");
        assert!(repeat.wasted_calls >= 5);
        assert_eq!(repeat.severity, "critical");
        // 写类动作的处方必须指向「确认状态再改」，而不是读类指引
        assert!(repeat.prescription.contains("读回当前内容"));
        assert!(repeat.evidence.contains("500 tok"));
        assert!(remedy.rendered.contains("效能处方"));
    }

    #[test]
    fn write_repeat_below_threshold_is_ignored() {
        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "s1", "success", &ts(120), serde_json::json!({})),
        ];
        for i in 0..4 {
            events.push(ev(
                "tool_call",
                "edit_file",
                "/same.rs",
                "s1",
                "success",
                &ts(200 + i * 10),
                serde_json::json!({}),
            ));
        }
        let remedy = build_session_remedy(&events, "s1");
        assert!(remedy.map(|r| r.findings.is_empty()).unwrap_or(true));
    }

    #[test]
    fn placeholder_sessions_get_no_remedy() {
        assert!(is_placeholder_session("mcp-live"));
        assert!(is_placeholder_session("hook-live"));
        assert!(is_placeholder_session("cli-live"));
        assert!(is_placeholder_session("default"));
        assert!(is_placeholder_session(""));
        assert!(!is_placeholder_session("68ce4931-4202-422f-a12a-09e221dfc625"));
        assert!(!is_placeholder_session("e2e-1"));

        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "hook-live", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "hook-live", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "hook-live", "success", &ts(120), serde_json::json!({})),
        ];
        for i in 0..6 {
            events.push(ev(
                "tool_call",
                "edit_file",
                "/same.rs",
                "hook-live",
                "success",
                &ts(200 + i * 10),
                serde_json::json!({}),
            ));
        }
        assert!(build_session_remedy(&events, "hook-live").is_none());
    }

    #[test]
    fn unmeasured_token_is_not_reported_as_zero_waste() {
        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "s1", "success", &ts(120), serde_json::json!({})),
        ];
        for i in 0..6 {
            events.push(ev(
                "tool_call",
                "read_file",
                "/same.rs",
                "s1",
                "success",
                &ts(200 + i * 10),
                serde_json::json!({}),
            ));
        }
        let remedy = build_session_remedy(&events, "s1").expect("remedy");
        let repeat = remedy
            .findings
            .iter()
            .find(|f| f.kind == "repeat_call")
            .expect("repeat finding");
        assert_eq!(repeat.waste_tokens, 0);
        assert!(repeat.evidence.contains("无输出计量"));
        assert!(!repeat.evidence.contains("浪费约 0 tok"));
    }

    #[test]
    fn long_gap_is_not_repeat() {
        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "s1", "success", &ts(120), serde_json::json!({})),
        ];
        for i in 0..4 {
            events.push(ev(
                "tool_call",
                "edit_file",
                "/same.rs",
                "s1",
                "success",
                &ts(1000 + i * 3600),
                serde_json::json!({}),
            ));
        }
        let remedy = build_session_remedy(&events, "s1");
        assert!(remedy.map(|r| r.findings.is_empty()).unwrap_or(true));
    }

    #[test]
    fn retry_after_failure_is_detected() {
        let events = vec![
            ev("tool_call", "edit_file", "/x", "s1", "failed", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/y", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/z", "s1", "success", &ts(120), serde_json::json!({})),
            ev("tool_call", "edit_file", "/x", "s1", "success", &ts(130), serde_json::json!({})),
        ];
        let remedy = build_session_remedy(&events, "s1").expect("remedy");
        assert!(remedy
            .findings
            .iter()
            .any(|f| f.kind == "retry_after_failure" && f.severity == "critical"));
    }

    #[test]
    fn zero_hit_recall_and_large_output_detected() {
        let events = vec![
            ev("memory_recall", "body_memory_search", "", "s1", "success", &ts(100), serde_json::json!({"hits": 0})),
            ev("memory_recall", "body_memory_search", "", "s1", "success", &ts(110), serde_json::json!({"hits": 0})),
            ev("tool_call", "read_file", "/big", "s1", "success", &ts(120), serde_json::json!({"out_bytes": 20000, "est_tokens": 5000})),
            ev("tool_call", "x", "/y", "s1", "success", &ts(130), serde_json::json!({})),
        ];
        let remedy = build_session_remedy(&events, "s1").expect("remedy");
        assert!(remedy.findings.iter().any(|f| f.kind == "zero_hit_recall"));
        assert!(remedy.findings.iter().any(|f| f.kind == "large_output"));
    }

    #[test]
    fn rendered_respects_byte_budget() {
        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "s1", "success", &ts(120), serde_json::json!({})),
        ];
        // 3 个不同目标，每个在同一窗口内被调用 6 次 → 每个目标 5 次重复
        for t in 0..3 {
            for i in 0..6 {
                events.push(ev(
                    "tool_call",
                    "edit_file",
                    &format!("/target/{}", t),
                    "s1",
                    "success",
                    &ts(200 + t * 100 + i * 10),
                    serde_json::json!({"est_tokens": 900}),
                ));
            }
        }
        let remedy = build_session_remedy(&events, "s1").expect("remedy");
        assert!(remedy.rendered.len() <= REMEDY_MAX_BYTES);
        assert!(remedy.est_tokens > 0);
        assert_eq!(remedy.fingerprint.len(), 64);
    }

    #[test]
    fn system_scope_events_are_excluded() {
        let events = vec![
            ev("cli_command", "hooks", "", "s1", "success", &ts(100), serde_json::json!({})),
            ev("daemon_cycle", "scan", "", "s1", "success", &ts(110), serde_json::json!({})),
            ev("fs_watch_sync", "sync", "", "s1", "success", &ts(120), serde_json::json!({})),
            ev("web_api", "call", "", "s1", "success", &ts(130), serde_json::json!({})),
        ];
        assert!(build_session_remedy(&events, "s1").is_none());
    }

    #[test]
    fn other_session_events_are_ignored() {
        let mut events = vec![
            ev("tool_call", "read_file", "/a.rs", "s1", "success", &ts(100), serde_json::json!({})),
            ev("tool_call", "read_file", "/b.rs", "s1", "success", &ts(110), serde_json::json!({})),
            ev("tool_call", "read_file", "/c.rs", "s1", "success", &ts(120), serde_json::json!({})),
        ];
        for i in 0..5 {
            events.push(ev(
                "tool_call",
                "edit_file",
                "/same.rs",
                "s2",
                "success",
                &ts(200 + i),
                serde_json::json!({}),
            ));
        }
        assert!(build_session_remedy(&events, "s1").is_none());
    }
}
