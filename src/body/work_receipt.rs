//! 可验篡改防抵赖工单回执 (`work_receipt`) — Wave 4
//!
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零额外 LLM Token；
//! - 复用 `kernel_event_log` 流 (`stream = "work_receipt"`) 与 `hook_telemetry` 流；
//! - 仅保存计数、文件 SHA-256 与审批哈希引用，严禁落盘原始文件内容、命令输出或凭据明文；
//! - 使用规范化 JSON SHA-256 与前序回执链 (`prev_receipt_sha256`) 支撑确定性离线验真。

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use agent_body_sdk::{
    canonical_json_string, sha256_hex as sdk_sha256_hex, EventQueryFilter, KernelEventRecord,
    KERNEL_EVENT_SCHEMA_VERSION,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::body::approval::APPROVAL_STREAM;
use crate::hooks::failure_taxonomy::summarize_failure_taxonomy;
use crate::hooks::idempotency_guard::{IDEMPOTENCY_EVENT_BLOCKED, IDEMPOTENCY_STREAM};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent, HOOK_TELEMETRY_STREAM,
};
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::models::AuditQueryFilter;
use crate::storage::Storage;

pub const WORK_RECEIPT_STREAM: &str = "work_receipt";
pub const WORK_RECEIPT_SCHEMA_VERSION: &str = "agent-body.work_receipt.v1";
pub const WORK_RECEIPT_EVENT_GENERATED: &str = "work_receipt.generated";
pub const TELEMETRY_KIND_WORK_RECEIPT: &str = "work_receipt";
const MAX_FILE_HASH_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallsSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub denied: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkOrderReceipt {
    pub schema_version: String,
    pub receipt_id: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_ref: Option<String>,
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub tool_calls_summary: ToolCallsSummary,
    #[serde(default)]
    pub modified_files_hashes: BTreeMap<String, String>,
    #[serde(default)]
    pub approvals_used: Vec<String>,
    #[serde(default)]
    pub idempotency_blocks: usize,
    #[serde(default)]
    pub failure_classes: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_receipt_sha256: Option<String>,
    pub body_sha256: String,
}

#[derive(Debug, Clone, Default)]
pub struct GenerateWorkReceiptInput {
    pub session_id: String,
    pub ticket_ref: Option<String>,
    pub agent_id: Option<String>,
    pub modified_files: Vec<String>,
    pub brain_client: Option<String>,
    pub generated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkReceiptVerification {
    pub receipt_id: String,
    pub valid: bool,
    pub expected_sha256: String,
    pub actual_sha256: String,
    pub evidence_sha256_valid: bool,
    pub chain_prev_valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_receipt_sha256: Option<String>,
    pub reason: String,
}

/// 计算回执正文的规范 SHA-256（不含 `body_sha256` 字段本身）
pub fn compute_receipt_body_sha256(receipt: &WorkOrderReceipt) -> String {
    let body = json!({
        "agent_id": receipt.agent_id,
        "approvals_used": receipt.approvals_used,
        "failure_classes": receipt.failure_classes,
        "generated_at": receipt.generated_at,
        "idempotency_blocks": receipt.idempotency_blocks,
        "modified_files_hashes": receipt.modified_files_hashes,
        "prev_receipt_sha256": receipt.prev_receipt_sha256,
        "receipt_id": receipt.receipt_id,
        "schema_version": receipt.schema_version,
        "session_id": receipt.session_id,
        "ticket_ref": receipt.ticket_ref,
        "tool_calls_summary": receipt.tool_calls_summary,
    });
    let canonical = canonical_json_string(&body);
    sdk_sha256_hex(canonical.as_bytes())
}

fn hash_file_or_marker(raw_path: &str) -> String {
    let path = Path::new(raw_path.trim());
    if !path.exists() {
        return "missing".to_string();
    }
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return "unreadable".to_string(),
    };
    if !meta.is_file() {
        return "non_file".to_string();
    }
    if meta.len() > MAX_FILE_HASH_BYTES {
        return format!("oversized:{}", meta.len());
    }
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return "unreadable".to_string(),
    };
    let mut buf = Vec::with_capacity(meta.len().min(65_536) as usize);
    if file.read_to_end(&mut buf).is_err() {
        return "unreadable".to_string();
    }
    sdk_sha256_hex(&buf)
}

fn emit_receipt_telemetry(
    storage: &Storage,
    brain_client: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_WORK_RECEIPT.to_string(),
        brain_client: if brain_client.trim().is_empty() {
            "body".to_string()
        } else {
            brain_client.trim().to_string()
        },
        tool_name: "work_receipt".to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

/// 计算 RFC 2104 HMAC-SHA256 十六进制签名（复用既有 `sha2::Sha256`，零新增依赖）
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let mut h = Sha256::new();
        h.update(key);
        let digest = h.finalize();
        k_block[..digest.len()].copy_from_slice(&digest);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let out = outer.finalize();
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// 使用 HMAC-SHA256 对回执规范正文摘要进行签名
pub fn sign_receipt_hmac(receipt: &WorkOrderReceipt, key: &[u8]) -> String {
    let body_hash = compute_receipt_body_sha256(receipt);
    hmac_sha256_hex(key, body_hash.as_bytes())
}

/// 常量时间校验回执 HMAC-SHA256 签名
pub fn verify_receipt_hmac(receipt: &WorkOrderReceipt, key: &[u8], signature_hex: &str) -> bool {
    let expected = sign_receipt_hmac(receipt, key);
    let a = expected.as_bytes();
    let b = signature_hex.trim().to_ascii_lowercase();
    let b_bytes = b.as_bytes();
    if a.len() != b_bytes.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b_bytes.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn parse_rfc3339_ts(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.timestamp())
}

fn event_matches_session(
    ev: &KernelEventRecord,
    session_id: &str,
    window: Option<(i64, i64)>,
) -> bool {
    let sid = session_id.trim();
    if let Some(ev_sid) = ev.payload.get("session_id").and_then(Value::as_str) {
        let trimmed = ev_sid.trim();
        if !trimmed.is_empty() {
            return trimmed == sid;
        }
    }
    if let Some(detail) = ev.payload.get("detail").and_then(Value::as_str) {
        let short_sid: String = sid.chars().take(12).collect();
        if let Some(pos) = detail.find("sid=") {
            let tag: String = detail[pos + 4..]
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != ',' && *c != ';')
                .collect();
            if !tag.is_empty() {
                return tag == sid || tag == short_sid;
            }
        }
        if let Some(pos) = detail.find("session=") {
            let tag: String = detail[pos + 8..]
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != ',' && *c != ';')
                .collect();
            if !tag.is_empty() {
                return tag == sid;
            }
        }
    }
    if let (Some((min_ts, max_ts)), Some(ts)) = (window, parse_rfc3339_ts(&ev.occurred_at)) {
        return ts >= min_ts && ts <= max_ts;
    }
    false
}

/// 读取环境变量 `AGENT_BODY_WORK_RECEIPT_AUTO_ON_CLOSE`（Stage 3 接通 `Config::work_receipt_auto_on_close` 前的过渡开关）
pub fn work_receipt_auto_on_close_env() -> bool {
    matches!(
        std::env::var("AGENT_BODY_WORK_RECEIPT_AUTO_ON_CLOSE")
            .ok()
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// 会话关闭时 best-effort 自动签发工单回执（`enabled=false` 时零副作用返回 `None`）
pub fn auto_generate_session_receipt_best_effort(
    storage: &Storage,
    session_id: &str,
    enabled: bool,
) -> Option<WorkOrderReceipt> {
    if !enabled {
        return None;
    }
    let sid = session_id.trim();
    if sid.is_empty() {
        return None;
    }
    let input = GenerateWorkReceiptInput {
        session_id: sid.to_string(),
        brain_client: Some("session_close".to_string()),
        ..Default::default()
    };
    match generate_work_receipt(storage, &input) {
        Ok(rcpt) => Some(rcpt),
        Err(err) => {
            eprintln!("[WorkReceipt][WARN] 会话关闭自动签发回执失败 (session={sid}): {err}");
            None
        }
    }
}

fn collect_tool_calls_summary(storage: &Storage, session_id: &str) -> (ToolCallsSummary, Option<(i64, i64)>) {
    let filter = AuditQueryFilter {
        session_id: (!session_id.trim().is_empty()).then(|| session_id.trim().to_string()),
        limit: 1000,
        ..Default::default()
    };
    let events = match storage.query_audit_events(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[WorkReceipt][WARN] 查询审计事件失败: {}", err);
            return (ToolCallsSummary::default(), None);
        }
    };
    let mut summary = ToolCallsSummary {
        total: events.len(),
        ..Default::default()
    };
    let mut min_ts: Option<i64> = None;
    let mut max_ts: Option<i64> = None;
    for ev in &events {
        if let Some(ts) = parse_rfc3339_ts(&ev.created_at) {
            min_ts = Some(min_ts.map_or(ts, |m| m.min(ts)));
            max_ts = Some(max_ts.map_or(ts, |m| m.max(ts)));
        }
        match ev.outcome.to_ascii_lowercase().as_str() {
            "success" | "ok" | "allow" | "allowed" | "recovered" | "verified" => {
                summary.succeeded += 1;
            }
            "deny" | "denied" | "blocked" => {
                summary.denied += 1;
            }
            "error" | "failed" | "fail" | "timeout" => {
                summary.failed += 1;
            }
            _ => {}
        }
    }
    let window = min_ts.zip(max_ts);
    (summary, window)
}

fn collect_approvals_used(storage: &Storage, session_id: &str, window: Option<(i64, i64)>) -> Vec<String> {
    let filter = EventQueryFilter {
        stream: Some(APPROVAL_STREAM.to_string()),
        limit: 500,
        ..Default::default()
    };
    let events = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[WorkReceipt][WARN] 查询审批流失败: {}", err);
            return Vec::new();
        }
    };
    let mut refs = Vec::new();
    for ev in events {
        if !ev.event_id.starts_with("approval:consumed:") {
            continue;
        }
        if !event_matches_session(&ev, session_id, window) {
            continue;
        }
        let hash = ev
            .payload
            .get("token_hash")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| ev.event_id.trim_start_matches("approval:consumed:").to_string());
        if !hash.is_empty() && !refs.contains(&hash) {
            refs.push(hash);
        }
    }
    refs
}

fn collect_idempotency_blocks(storage: &Storage, session_id: &str, window: Option<(i64, i64)>) -> usize {
    let filter = EventQueryFilter {
        stream: Some(IDEMPOTENCY_STREAM.to_string()),
        event_type: Some(IDEMPOTENCY_EVENT_BLOCKED.to_string()),
        limit: 0,
        ..Default::default()
    };
    match storage.provider().event_query(&filter) {
        Ok(list) => list
            .iter()
            .filter(|ev| event_matches_session(ev, session_id, window))
            .count(),
        Err(err) => {
            eprintln!("[WorkReceipt][WARN] 查询幂等拦截流失败: {}", err);
            0
        }
    }
}

fn collect_failure_classes(storage: &Storage, session_id: &str, window: Option<(i64, i64)>) -> BTreeMap<String, usize> {
    let filter = EventQueryFilter {
        stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
        event_type: Some("hook.telemetry.failure_taxonomy".to_string()),
        limit: 1000,
        ..Default::default()
    };
    match storage.provider().event_query(&filter) {
        Ok(list) => {
            let scoped: Vec<KernelEventRecord> = list
                .into_iter()
                .filter(|ev| event_matches_session(ev, session_id, window))
                .collect();
            summarize_failure_taxonomy(&scoped)
        }
        Err(err) => {
            eprintln!("[WorkReceipt][WARN] 查询故障分类流失败: {}", err);
            BTreeMap::new()
        }
    }
}

fn latest_receipt_hash(storage: &Storage) -> Option<String> {
    list_work_receipts(storage, 1)
        .into_iter()
        .next()
        .map(|r| r.body_sha256)
}

/// 生成并持久化可验篡改工单回执（仅存哈希与计数，零原始正文/凭据）
pub fn generate_work_receipt(
    storage: &Storage,
    input: &GenerateWorkReceiptInput,
) -> Result<WorkOrderReceipt> {
    let session_id = if input.session_id.trim().is_empty() {
        "session-default".to_string()
    } else {
        input.session_id.trim().to_string()
    };
    let ticket_ref = input
        .ticket_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let agent_id = input
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let generated_at = input
        .generated_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let brain_client = input
        .brain_client
        .as_deref()
        .unwrap_or("body");

    let mut modified_files_hashes = BTreeMap::new();
    for raw_path in &input.modified_files {
        let p = raw_path.trim();
        if !p.is_empty() {
            modified_files_hashes.insert(p.to_string(), hash_file_or_marker(p));
        }
    }

    let prev_receipt_sha256 = latest_receipt_hash(storage);
    let receipt_id = format!("rcpt-{}", &Uuid::new_v4().simple().to_string()[..16]);

    let (tool_calls_summary, session_window) = collect_tool_calls_summary(storage, &session_id);
    let mut receipt = WorkOrderReceipt {
        schema_version: WORK_RECEIPT_SCHEMA_VERSION.to_string(),
        receipt_id: receipt_id.clone(),
        session_id: session_id.clone(),
        ticket_ref,
        generated_at: generated_at.clone(),
        agent_id,
        tool_calls_summary,
        modified_files_hashes,
        approvals_used: collect_approvals_used(storage, &session_id, session_window),
        idempotency_blocks: collect_idempotency_blocks(storage, &session_id, session_window),
        failure_classes: collect_failure_classes(storage, &session_id, session_window),
        prev_receipt_sha256,
        body_sha256: String::new(),
    };
    receipt.body_sha256 = compute_receipt_body_sha256(&receipt);

    let payload = serde_json::to_value(&receipt).context("序列化工单回执失败")?;
    let event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("work-receipt:{receipt_id}"),
        stream: WORK_RECEIPT_STREAM.to_string(),
        event_type: WORK_RECEIPT_EVENT_GENERATED.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(receipt_id.clone()),
        occurred_at: generated_at,
        payload,
        evidence_sha256: receipt.body_sha256.clone(),
        action: None,
    };
    storage
        .provider()
        .event_append(WORK_RECEIPT_STREAM, &event)
        .context("持久化工单回执至 kernel_event_log 失败")?;

    emit_receipt_telemetry(
        storage,
        brain_client,
        "generate",
        "generated",
        &format!(
            "receipt_id={receipt_id} session={} files={}",
            session_id,
            receipt.modified_files_hashes.len()
        ),
    );
    Ok(receipt)
}

/// 离线复算工单回执规范 SHA-256 与前序哈希链完整性
pub fn verify_work_receipt(
    storage: &Storage,
    receipt_id: &str,
) -> Result<WorkReceiptVerification> {
    let target_id = receipt_id.trim();
    let filter = EventQueryFilter {
        stream: Some(WORK_RECEIPT_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = storage
        .provider()
        .event_query(&filter)
        .context("查询工单回执流失败")?;
    let Some(idx) = events.iter().position(|ev| {
        ev.entity_id.as_deref() == Some(target_id)
            || ev.payload.get("receipt_id").and_then(Value::as_str) == Some(target_id)
    }) else {
        anyhow::bail!("未找到工单回执: {target_id}");
    };
    let ev = &events[idx];
    let receipt: WorkOrderReceipt = serde_json::from_value(ev.payload.clone())
        .context("工单回执载荷反序列化失败")?;
    let computed = compute_receipt_body_sha256(&receipt);
    let body_valid = computed == receipt.body_sha256;
    let evidence_valid = ev.evidence_sha256.is_empty() || computed == ev.evidence_sha256;
    let chain_prev_valid = match &receipt.prev_receipt_sha256 {
        None => idx == 0,
        Some(prev_hash) => {
            if idx == 0 {
                false
            } else {
                serde_json::from_value::<WorkOrderReceipt>(events[idx - 1].payload.clone())
                    .map(|prev| prev.body_sha256 == *prev_hash)
                    .unwrap_or(false)
            }
        }
    };
    let valid = body_valid && evidence_valid && chain_prev_valid;
    let reason = if valid {
        "ok".to_string()
    } else if !body_valid {
        "body_sha256_mismatch".to_string()
    } else if !evidence_valid {
        "evidence_sha256_mismatch".to_string()
    } else {
        "prev_receipt_chain_broken".to_string()
    };

    emit_receipt_telemetry(
        storage,
        "body",
        "verify",
        if valid { "verified" } else { "tampered" },
        &format!("receipt_id={target_id} reason={reason}"),
    );
    Ok(WorkReceiptVerification {
        receipt_id: receipt.receipt_id,
        valid,
        expected_sha256: receipt.body_sha256,
        actual_sha256: computed,
        evidence_sha256_valid: evidence_valid,
        chain_prev_valid,
        prev_receipt_sha256: receipt.prev_receipt_sha256,
        reason,
    })
}

/// 脱离数据库离线校验导出的工单回执 JSON 文件规范 SHA-256 完整性（不校前序哈希链）
pub fn verify_work_receipt_file(path: &std::path::Path) -> Result<WorkReceiptVerification> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("读取工单回执文件失败: {}", path.display()))?;
    let receipt: WorkOrderReceipt = serde_json::from_str(&raw)
        .with_context(|| format!("解析工单回执 JSON 失败: {}", path.display()))?;
    let computed = compute_receipt_body_sha256(&receipt);
    let body_valid = computed == receipt.body_sha256;
    let reason = if body_valid {
        "ok_offline".to_string()
    } else {
        "body_sha256_mismatch".to_string()
    };
    Ok(WorkReceiptVerification {
        receipt_id: receipt.receipt_id,
        valid: body_valid,
        expected_sha256: receipt.body_sha256,
        actual_sha256: computed,
        evidence_sha256_valid: true,
        chain_prev_valid: true,
        prev_receipt_sha256: receipt.prev_receipt_sha256,
        reason,
    })
}

/// 查询最近工单回执（最新在前）
pub fn list_work_receipts(storage: &Storage, limit: usize) -> Vec<WorkOrderReceipt> {
    let filter = EventQueryFilter {
        stream: Some(WORK_RECEIPT_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[WorkReceipt][WARN] 读取工单回执列表失败: {}", err);
            return Vec::new();
        }
    };
    let mut receipts: Vec<WorkOrderReceipt> = events
        .into_iter()
        .filter_map(|ev| serde_json::from_value::<WorkOrderReceipt>(ev.payload).ok())
        .collect();
    receipts.reverse();
    if limit > 0 && receipts.len() > limit {
        receipts.truncate(limit);
    }
    receipts
}

/// 自动校验最近一条工单回执（SessionStart 静默验真）。
/// - 无回执或验真通过：返回 `None`（0 token）；
/// - 检测到篡改/断链：返回 `< 80 B` 简洁告警，并记录 `shift_handover_chain` 遥测。
pub fn auto_verify_latest_receipt_for_workspace(
    storage: &Storage,
    workspace_hint: Option<&str>,
) -> Option<String> {
    let latest = list_work_receipts(storage, 1).into_iter().next()?;
    let ws = workspace_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");
    let verification = match verify_work_receipt(storage, &latest.receipt_id) {
        Ok(v) => v,
        Err(_) => {
            let ev = HookTelemetryEvent {
                kind: "shift_handover_chain".to_string(),
                brain_client: "session_start".to_string(),
                tool_name: "work_receipt".to_string(),
                action_kind: "receipt_tamper".to_string(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: "warn".to_string(),
                detail: truncate_utf8_bytes(
                    &format!("ws={ws};receipt={};reason=verify_err", latest.receipt_id),
                    MAX_DETAIL_BYTES,
                ),
            };
            record_hook_telemetry_with_storage_best_effort(storage, &ev);
            return Some(truncate_utf8_bytes("[receipt tamper] verify error", 79));
        }
    };
    if verification.valid {
        let ev = HookTelemetryEvent {
            kind: "shift_handover_chain".to_string(),
            brain_client: "session_start".to_string(),
            tool_name: "work_receipt".to_string(),
            action_kind: "receipt_auto_verify".to_string(),
            raw_bytes: 0,
            out_bytes: 0,
            saved_bytes: 0,
            est_tokens_saved: 0,
            exit_code: None,
            outcome: "ok".to_string(),
            detail: truncate_utf8_bytes(
                &format!("ws={ws};receipt={};valid=true", latest.receipt_id),
                MAX_DETAIL_BYTES,
            ),
        };
        record_hook_telemetry_with_storage_best_effort(storage, &ev);
        return None;
    }
    let warn = truncate_utf8_bytes(
        &format!(
            "[receipt tamper] {} {}",
            truncate_utf8_bytes(&latest.receipt_id, 24),
            truncate_utf8_bytes(&verification.reason, 28)
        ),
        79,
    );
    let ev = HookTelemetryEvent {
        kind: "shift_handover_chain".to_string(),
        brain_client: "session_start".to_string(),
        tool_name: "work_receipt".to_string(),
        action_kind: "receipt_tamper".to_string(),
        raw_bytes: 0,
        out_bytes: warn.len() as u64,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: "warn".to_string(),
        detail: truncate_utf8_bytes(
            &format!(
                "ws={ws};receipt={};reason={}",
                latest.receipt_id, verification.reason
            ),
            MAX_DETAIL_BYTES,
        ),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
    Some(warn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::load_recent_hook_telemetry_events;

    #[test]
    fn generates_chains_verifies_and_detects_tampering() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::NamedTempFile::new().expect("temp file");
        std::fs::write(tmp.path(), b"hello-receipt-secret-content").expect("write");
        let path_str = tmp.path().to_string_lossy().to_string();

        let r1 = generate_work_receipt(
            &storage,
            &GenerateWorkReceiptInput {
                session_id: "sess-1".into(),
                ticket_ref: Some("JIRA-101".into()),
                agent_id: Some("agent-alpha".into()),
                modified_files: vec![path_str.clone()],
                brain_client: Some("cli".into()),
                generated_at: Some("2026-12-27T10:00:00Z".into()),
            },
        )
        .expect("r1");
        assert!(r1.prev_receipt_sha256.is_none());
        assert_eq!(r1.schema_version, WORK_RECEIPT_SCHEMA_VERSION);
        assert_eq!(r1.body_sha256.len(), 64);
        let serialized_r1 = serde_json::to_string(&r1).expect("json");
        assert!(!serialized_r1.contains("hello-receipt-secret-content"));
        assert_eq!(
            r1.modified_files_hashes.get(&path_str).map(String::as_str),
            Some(sdk_sha256_hex(b"hello-receipt-secret-content").as_str())
        );

        let r2 = generate_work_receipt(
            &storage,
            &GenerateWorkReceiptInput {
                session_id: "sess-2".into(),
                ticket_ref: Some("JIRA-102".into()),
                agent_id: Some("agent-alpha".into()),
                modified_files: vec![],
                brain_client: Some("cli".into()),
                generated_at: Some("2026-12-27T10:05:00Z".into()),
            },
        )
        .expect("r2");
        assert_eq!(r2.prev_receipt_sha256.as_deref(), Some(r1.body_sha256.as_str()));

        let listed = list_work_receipts(&storage, 10);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].receipt_id, r2.receipt_id);
        assert_eq!(listed[1].receipt_id, r1.receipt_id);

        let v1 = verify_work_receipt(&storage, &r1.receipt_id).expect("verify r1");
        assert!(v1.valid);
        assert!(v1.chain_prev_valid);
        assert!(v1.evidence_sha256_valid);

        let v2 = verify_work_receipt(&storage, &r2.receipt_id).expect("verify r2");
        assert!(v2.valid);
        assert!(v2.chain_prev_valid);

        // Tamper r2 payload directly in SQLite
        let sq = storage.sqlite_provider().expect("sqlite");
        let mut tampered = r2.clone();
        tampered.idempotency_blocks = 999;
        let tampered_json = serde_json::to_string(&tampered).expect("tampered json");
        sq.conn()
            .lock()
            .expect("lock")
            .execute(
                "UPDATE kernel_event_log SET payload_json = ?1 WHERE entity_id = ?2",
                rusqlite::params![tampered_json, r2.receipt_id],
            )
            .expect("tamper update");

        let vt = verify_work_receipt(&storage, &r2.receipt_id).expect("verify tampered");
        assert!(!vt.valid);
        assert_eq!(vt.reason, "body_sha256_mismatch");

        let ht = load_recent_hook_telemetry_events(
            &storage,
            Some(TELEMETRY_KIND_WORK_RECEIPT),
            None,
            20,
        );
        assert_eq!(ht.len(), 5); // 2 generated + 2 verified + 1 tampered
        assert_eq!(ht[4].event.action_kind, "verify");
        assert_eq!(ht[4].event.outcome, "tampered");
    }

    #[test]
    fn verifies_exported_receipt_file_offline_and_detects_tampering() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let receipt = generate_work_receipt(
            &storage,
            &GenerateWorkReceiptInput {
                session_id: "sess-offline".into(),
                ticket_ref: Some("JIRA-202".into()),
                agent_id: Some("agent-beta".into()),
                modified_files: vec![],
                brain_client: Some("cli".into()),
                generated_at: Some("2026-12-28T10:00:00Z".into()),
            },
        )
        .expect("generate");

        let ok_file = tempfile::NamedTempFile::new().expect("ok temp");
        std::fs::write(
            ok_file.path(),
            serde_json::to_string_pretty(&receipt).expect("json"),
        )
        .expect("write ok");
        let v_ok = verify_work_receipt_file(ok_file.path()).expect("verify ok");
        assert!(v_ok.valid);
        assert!(v_ok.chain_prev_valid);
        assert_eq!(v_ok.reason, "ok_offline");

        let mut tampered = receipt.clone();
        tampered.idempotency_blocks += 42;
        let bad_file = tempfile::NamedTempFile::new().expect("bad temp");
        std::fs::write(
            bad_file.path(),
            serde_json::to_string_pretty(&tampered).expect("bad json"),
        )
        .expect("write bad");
        let v_bad = verify_work_receipt_file(bad_file.path()).expect("verify bad");
        assert!(!v_bad.valid);
        assert_eq!(v_bad.reason, "body_sha256_mismatch");
    }

    #[test]
    fn wave5_hmac_sha256_rfc2104_and_session_scoping_and_auto_generate() {
        // RFC 4231 Test Case 2 (HMAC-SHA256("Jefe", "what do ya want for nothing?"))
        let mac = hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            mac,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        let storage = Storage::open_in_memory().expect("open_in_memory");
        // 写入一个属于其他会话的故障分类事件
        crate::hooks::telemetry_sink::record_hook_telemetry_with_storage_best_effort(
            &storage,
            &HookTelemetryEvent {
                kind: "failure_taxonomy".into(),
                brain_client: "cli".into(),
                tool_name: "run_command".into(),
                action_kind: "env_contract".into(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: "classified".into(),
                detail: "sid=other-sess code=ENOENT".into(),
            },
        );
        // 写入一个属于目标会话的故障分类事件
        crate::hooks::telemetry_sink::record_hook_telemetry_with_storage_best_effort(
            &storage,
            &HookTelemetryEvent {
                kind: "failure_taxonomy".into(),
                brain_client: "cli".into(),
                tool_name: "edit_file".into(),
                action_kind: "schema_arg_mismatch".into(),
                raw_bytes: 0,
                out_bytes: 0,
                saved_bytes: 0,
                est_tokens_saved: 0,
                exit_code: None,
                outcome: "classified".into(),
                detail: "sid=target-sess code=mismatch".into(),
            },
        );

        // disabled 时返回 None
        assert!(auto_generate_session_receipt_best_effort(&storage, "target-sess", false).is_none());

        // enabled 时生成回执且仅统计 target-sess 事件
        let rcpt = auto_generate_session_receipt_best_effort(&storage, "target-sess", true)
            .expect("auto receipt");
        assert_eq!(rcpt.failure_classes.get("schema_arg_mismatch").copied(), Some(1));
        assert_eq!(rcpt.failure_classes.get("env_contract"), None);

        let sig = sign_receipt_hmac(&rcpt, b"wave5-secret-key");
        assert!(verify_receipt_hmac(&rcpt, b"wave5-secret-key", &sig));
        assert!(!verify_receipt_hmac(&rcpt, b"wrong-key", &sig));
    }
}
