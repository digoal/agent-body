//! 带外一次性审批令牌 (`PolicyApprovalStore`) — Phase R6-2 / M1 + Wave 4 载荷绑定
//!
//! - 彻底废除 AI 自确认 (`confirm=true`)；L2 高危写操作需由外部/人工签发带外一次性 `approval_token`；
//! - 存储复用现有 `EventLogStore` 的 `policy_approval` 事件流，零新增表、零新增 SPI 方法；
//! - 数据库仅保存令牌 SHA-256 摘要，消费时利用 `event_append` 唯一性检查实现原子防重放；
//! - Wave 4 增强：可选密码学绑定 `payload_sha256`、`bound_agent`、`ticket_ref`、`risk_summary`，
//!   绑定字段校验严格 fail-closed，失配时不消费令牌并产出零 Token `hook_telemetry(kind="approval_binding")`。

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use agent_body_sdk::{canonical_json_string, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};

use crate::benchmark::provenance::sha256_hex;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    HookTelemetryEvent, HOOK_TELEMETRY_SOURCE, HOOK_TELEMETRY_STREAM,
};
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::capabilities::EventLogStore;

pub const APPROVAL_STREAM: &str = "policy_approval";
pub const DEFAULT_APPROVAL_TTL_SECS: i64 = 300;
const MIN_APPROVAL_TTL_SECS: i64 = 5;
const MAX_APPROVAL_TTL_SECS: i64 = 3600;
const MAX_DETAIL_BYTES: usize = 240;

pub const APPROVAL_PAYLOAD_MISMATCH: &str = "APPROVAL_PAYLOAD_MISMATCH";
pub const APPROVAL_AGENT_MISMATCH: &str = "APPROVAL_AGENT_MISMATCH";
pub const TELEMETRY_KIND_APPROVAL_BINDING: &str = "approval_binding";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalTicket {
    pub token_hash: String,
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    pub issued_by: String,
    pub issued_at: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_agent: Option<String>,
}

/// Wave 4 载荷与代理绑定可选项（全部可选，保持向后兼容）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalBindOptions {
    #[serde(default)]
    pub payload_sha256: Option<String>,
    #[serde(default)]
    pub ticket_ref: Option<String>,
    #[serde(default)]
    pub risk_summary: Option<String>,
    #[serde(default)]
    pub bound_agent: Option<String>,
}

impl ApprovalBindOptions {
    pub fn with_payload_sha256(mut self, payload_sha256: impl Into<String>) -> Self {
        self.payload_sha256 = Some(payload_sha256.into());
        self
    }

    pub fn with_ticket_ref(mut self, ticket_ref: impl Into<String>) -> Self {
        self.ticket_ref = Some(ticket_ref.into());
        self
    }

    pub fn with_risk_summary(mut self, risk_summary: impl Into<String>) -> Self {
        self.risk_summary = Some(risk_summary.into());
        self
    }

    pub fn with_bound_agent(mut self, bound_agent: impl Into<String>) -> Self {
        self.bound_agent = Some(bound_agent.into());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssuedApproval {
    pub token: String,
    pub ticket: ApprovalTicket,
}

fn issued_event_id(token_hash: &str) -> String {
    format!("approval:issued:{}", token_hash)
}

fn consumed_event_id(token_hash: &str) -> String {
    format!("approval:consumed:{}", token_hash)
}

fn normalize_opt_str(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn normalize_sha256_opt(val: Option<&str>, validate_format: bool) -> Result<Option<String>> {
    let Some(raw) = normalize_opt_str(val) else {
        return Ok(None);
    };
    let lower = raw.to_ascii_lowercase();
    if validate_format && (lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit())) {
        bail!("approval payload_sha256 必须是 64 位十六进制 SHA-256 摘要");
    }
    Ok(Some(lower))
}

/// 计算动作载荷的规范 SHA-256 摘要（JSON 对象键序无关）
pub fn canonical_payload_sha256(
    action_kind: &str,
    resource: &str,
    params: Option<&Value>,
) -> String {
    let canonical = canonical_json_string(&json!({
        "action_kind": action_kind.trim().to_ascii_lowercase(),
        "params": params.unwrap_or(&Value::Null),
        "resource": resource.trim(),
    }));
    sha256_hex(&canonical)
}

fn emit_approval_telemetry(
    provider: &dyn EventLogStore,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_APPROVAL_BINDING.to_string(),
        brain_client: "policy".to_string(),
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_DETAIL_BYTES),
    };
    let Ok(mut payload) = serde_json::to_value(&ev) else {
        return;
    };
    crate::hooks::telemetry_sink::redact_json_value(&mut payload);
    let Ok(payload_str) = serde_json::to_string(&payload) else {
        return;
    };
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ht-{}-{}", TELEMETRY_KIND_APPROVAL_BINDING, Uuid::new_v4().simple()),
        stream: HOOK_TELEMETRY_STREAM.to_string(),
        event_type: format!("hook.telemetry.{}", TELEMETRY_KIND_APPROVAL_BINDING),
        source_ext: HOOK_TELEMETRY_SOURCE.to_string(),
        entity_id: (!tool_name.trim().is_empty()).then(|| tool_name.to_string()),
        occurred_at: Utc::now().to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    if let Err(err) = provider.event_append(HOOK_TELEMETRY_STREAM, &record) {
        eprintln!("[ApprovalBinding][WARN] 写入审批绑定遥测失败: {}", err);
    }
}

/// 校验人类审批人/签发人身份（职责分离 SoD 与反 Agent 冒充 Fail-Closed）。
///
/// 拒绝：空值、常见 Agent/自动化身份（精确与前缀/后缀匹配）、以及与 `requester` 或 `bound_agent` 相同的自审。
pub fn validate_human_approver_identity(
    actor: &str,
    requester: Option<&str>,
    bound_agent: Option<&str>,
) -> Result<()> {
    let trimmed = actor.trim();
    if trimmed.is_empty() {
        bail!("职责分离(SoD)阻断: 审批人/签发人身份不能为空");
    }
    let lower = trimmed.to_ascii_lowercase();

    if let Some(req_by) = requester.map(str::trim).filter(|s| !s.is_empty()) {
        if lower == req_by.to_ascii_lowercase() {
            bail!(
                "职责分离(SoD)阻断: 申请人 '{}' 不可审批自身提交的请求",
                trimmed
            );
        }
    }
    if let Some(agent_id) = bound_agent.map(str::trim).filter(|s| !s.is_empty()) {
        if lower == agent_id.to_ascii_lowercase() {
            bail!(
                "职责分离(SoD)阻断: 绑定代理 '{}' 不可自签发审批令牌",
                trimmed
            );
        }
    }

    const FORBIDDEN_EXACT: &[&str] = &[
        "agent",
        "cli-agent",
        "mcp-agent",
        "subagent",
        "claude",
        "claude-code",
        "gemini",
        "codex",
        "cursor",
        "antigravity",
        "agy",
        "bot",
        "daemon",
        "hook",
        "system",
        "anonymous",
        "unknown",
    ];
    const FORBIDDEN_PREFIXES: &[&str] = &[
        "agent-",
        "subagent-",
        "bot-",
        "mcp-",
        "claude-",
        "gemini-",
        "codex-",
    ];
    const FORBIDDEN_SUFFIXES: &[&str] = &["-agent", "-subagent", "-bot"];

    let is_machine = FORBIDDEN_EXACT.contains(&lower.as_str())
        || FORBIDDEN_PREFIXES.iter().any(|p| lower.starts_with(p))
        || FORBIDDEN_SUFFIXES.iter().any(|s| lower.ends_with(s));
    if is_machine {
        bail!(
            "职责分离(SoD)阻断: 禁止以 Agent/自动化身份 '{}' 签发或放行审批",
            trimmed
        );
    }
    Ok(())
}

fn issue_with_exact_ttl_bound(
    provider: &dyn EventLogStore,
    action: &str,
    target: Option<&str>,
    issued_by: &str,
    ttl_secs: i64,
    bind: &ApprovalBindOptions,
    now: DateTime<Utc>,
) -> Result<IssuedApproval> {
    let norm_action = action.trim().to_ascii_lowercase();
    if norm_action.is_empty() {
        bail!("approval action 不能为空");
    }
    let issuer = issued_by.trim();
    if issuer.is_empty() {
        bail!("approval issued_by 不能为空");
    }
    validate_human_approver_identity(issuer, None, bind.bound_agent.as_deref())?;
    let payload_sha256 = normalize_sha256_opt(bind.payload_sha256.as_deref(), true)?;
    let ticket_ref = normalize_opt_str(bind.ticket_ref.as_deref());
    let risk_summary = normalize_opt_str(bind.risk_summary.as_deref());
    let bound_agent = normalize_opt_str(bind.bound_agent.as_deref());

    let expires_at = (now + Duration::seconds(ttl_secs)).to_rfc3339();
    let issued_at = now.to_rfc3339();

    let raw_token = format!("ab_appr_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let token_hash = sha256_hex(&raw_token);
    let ticket = ApprovalTicket {
        token_hash: token_hash.clone(),
        action: norm_action.clone(),
        target: normalize_opt_str(target),
        issued_by: issuer.to_string(),
        issued_at: issued_at.clone(),
        expires_at,
        payload_sha256: payload_sha256.clone(),
        ticket_ref: ticket_ref.clone(),
        risk_summary,
        bound_agent: bound_agent.clone(),
    };
    let payload = serde_json::to_value(&ticket)?;
    let event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: issued_event_id(&token_hash),
        stream: APPROVAL_STREAM.to_string(),
        event_type: "policy.approval.issued".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(norm_action.clone()),
        occurred_at: issued_at,
        payload,
        evidence_sha256: token_hash,
        action: None,
    };
    provider
        .event_append(APPROVAL_STREAM, &event)
        .context("持久化带外审批签发记录失败")?;

    let is_bound = payload_sha256.is_some() || bound_agent.is_some();
    emit_approval_telemetry(
        provider,
        &norm_action,
        if is_bound { "issue_bound" } else { "issue_unbound" },
        "issued",
        &format!(
            "bound_payload={} bound_agent={} ticket_ref={}",
            payload_sha256.is_some(),
            bound_agent.is_some(),
            ticket_ref.as_deref().unwrap_or("none")
        ),
    );
    Ok(IssuedApproval {
        token: raw_token,
        ticket,
    })
}

/// 签发带载荷/代理可选绑定的一次性带外审批令牌
pub fn issue_approval_token_bound(
    provider: &dyn EventLogStore,
    action: &str,
    target: Option<&str>,
    issued_by: &str,
    ttl_secs: i64,
    bind: &ApprovalBindOptions,
) -> Result<IssuedApproval> {
    let bounded_ttl = ttl_secs.clamp(MIN_APPROVAL_TTL_SECS, MAX_APPROVAL_TTL_SECS);
    issue_with_exact_ttl_bound(provider, action, target, issued_by, bounded_ttl, bind, Utc::now())
}

/// 签发一次性带外审批令牌（向后兼容无绑定包装器；仅将 SHA-256 哈希落盘至 `policy_approval` 流）
pub fn issue_approval_token(
    provider: &dyn EventLogStore,
    action: &str,
    target: Option<&str>,
    issued_by: &str,
    ttl_secs: i64,
) -> Result<IssuedApproval> {
    issue_approval_token_bound(
        provider,
        action,
        target,
        issued_by,
        ttl_secs,
        &ApprovalBindOptions::default(),
    )
}

/// 在指定时刻 `now` 校验并原子消费带绑定的一次性审批令牌（失配时不消费令牌）
pub fn consume_approval_token_bound_at(
    provider: &dyn EventLogStore,
    raw_token: &str,
    expected_action: &str,
    expected_target: Option<&str>,
    consumer: &str,
    expected_payload_sha256: Option<&str>,
    now: DateTime<Utc>,
) -> Result<ApprovalTicket> {
    let trimmed = raw_token.trim();
    if trimmed.is_empty() {
        bail!("approval_token 不能为空");
    }
    let norm_expected_action = expected_action.trim().to_ascii_lowercase();
    if norm_expected_action.is_empty() {
        bail!("expected_action 不能为空");
    }

    let token_hash = sha256_hex(trimmed);
    let issued_event = provider
        .event_get(&issued_event_id(&token_hash))?
        .ok_or_else(|| anyhow::anyhow!("审批令牌无效或不存在"))?;
    if issued_event.stream != APPROVAL_STREAM {
        bail!("审批令牌事件流非法");
    }
    let ticket: ApprovalTicket = serde_json::from_value(issued_event.payload)
        .context("解析审批令牌票据失败")?;

    if ticket.action != norm_expected_action {
        bail!(
            "审批令牌动作不匹配: token='{}', request='{}'",
            ticket.action,
            norm_expected_action
        );
    }

    if let Some(bound_target) = normalize_opt_str(ticket.target.as_deref()) {
        let req_target = normalize_opt_str(expected_target);
        if req_target.as_deref() != Some(bound_target.as_str()) {
            bail!(
                "审批令牌目标不匹配: token='{}', request='{}'",
                bound_target,
                req_target.unwrap_or_default()
            );
        }
    }

    // Fail-closed 载荷摘要绑定校验（失配时不消费令牌）
    if let Some(bound_hash) = normalize_sha256_opt(ticket.payload_sha256.as_deref(), false)? {
        let req_hash = normalize_sha256_opt(expected_payload_sha256, false)?;
        if req_hash.as_deref() != Some(bound_hash.as_str()) {
            emit_approval_telemetry(
                provider,
                &ticket.action,
                "verify_payload",
                "mismatch",
                &format!(
                    "expected={} actual={}",
                    &bound_hash[..12.min(bound_hash.len())],
                    req_hash
                        .as_deref()
                        .map(|h| &h[..12.min(h.len())])
                        .unwrap_or("missing")
                ),
            );
            bail!(
                "{APPROVAL_PAYLOAD_MISMATCH}: 审批令牌载荷摘要不匹配或缺失 (token='{}', request='{}')",
                &bound_hash[..12.min(bound_hash.len())],
                req_hash
                    .as_deref()
                    .map(|h| &h[..12.min(h.len())])
                    .unwrap_or("missing")
            );
        }
    }

    // Fail-closed 调用代理绑定校验（失配时不消费令牌）
    if let Some(bound_agent) = normalize_opt_str(ticket.bound_agent.as_deref()) {
        let req_agent = consumer.trim();
        if req_agent.is_empty() || req_agent != bound_agent {
            emit_approval_telemetry(
                provider,
                &ticket.action,
                "verify_agent",
                "mismatch",
                &format!(
                    "bound_agent={bound_agent} actual={}",
                    if req_agent.is_empty() { "missing" } else { req_agent }
                ),
            );
            bail!(
                "{APPROVAL_AGENT_MISMATCH}: 审批令牌绑定代理不匹配 (token='{}', request='{}')",
                bound_agent,
                if req_agent.is_empty() { "missing" } else { req_agent }
            );
        }
    }

    let expires_at = DateTime::parse_from_rfc3339(&ticket.expires_at)
        .context("解析审批令牌过期时间失败")?
        .with_timezone(&Utc);
    if now > expires_at {
        emit_approval_telemetry(
            provider,
            &ticket.action,
            "verify_expiry",
            "expired",
            &format!("expires_at={}", ticket.expires_at),
        );
        bail!("审批令牌已过期 ({})", ticket.expires_at);
    }

    let consumed_id = consumed_event_id(&token_hash);
    if provider.event_get(&consumed_id)?.is_some() {
        emit_approval_telemetry(
            provider,
            &ticket.action,
            "verify_replay",
            "replayed",
            "token already consumed",
        );
        bail!("审批令牌已消费，禁止重放");
    }

    let now_str = now.to_rfc3339();
    let consume_payload = json!({
        "token_hash": token_hash,
        "action": ticket.action,
        "target": normalize_opt_str(expected_target),
        "consumed_by": if consumer.trim().is_empty() { "agent" } else { consumer.trim() },
        "consumed_at": now_str,
        "consume_nonce": Uuid::new_v4().to_string(),
        "payload_sha256": ticket.payload_sha256,
        "ticket_ref": ticket.ticket_ref,
        "bound_agent": ticket.bound_agent,
    });
    let consume_event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: consumed_id,
        stream: APPROVAL_STREAM.to_string(),
        event_type: "policy.approval.consumed".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(ticket.action.clone()),
        occurred_at: now_str,
        payload: consume_payload,
        evidence_sha256: ticket.token_hash.clone(),
        action: None,
    };
    provider
        .event_append(APPROVAL_STREAM, &consume_event)
        .map_err(|_| anyhow::anyhow!("审批令牌已消费或并发冲突，禁止重放"))?;

    let is_bound = ticket.payload_sha256.is_some() || ticket.bound_agent.is_some();
    emit_approval_telemetry(
        provider,
        &ticket.action,
        if is_bound { "consume_verified" } else { "consume_unbound" },
        "ok",
        &format!(
            "bound_payload={} bound_agent={} ticket_ref={}",
            ticket.payload_sha256.is_some(),
            ticket.bound_agent.is_some(),
            ticket.ticket_ref.as_deref().unwrap_or("none")
        ),
    );
    Ok(ticket)
}

/// 校验并原子消费带载荷/代理绑定的一次性带外审批令牌（任一维度不匹配或重放均拒绝）
pub fn consume_approval_token_bound(
    provider: &dyn EventLogStore,
    raw_token: &str,
    expected_action: &str,
    expected_target: Option<&str>,
    consumer: &str,
    expected_payload_sha256: Option<&str>,
) -> Result<ApprovalTicket> {
    consume_approval_token_bound_at(
        provider,
        raw_token,
        expected_action,
        expected_target,
        consumer,
        expected_payload_sha256,
        Utc::now(),
    )
}

/// 校验并原子消费一次性带外审批令牌（向后兼容包装器；载荷绑定票据会 fail-closed 拒绝）
pub fn consume_approval_token(
    provider: &dyn EventLogStore,
    raw_token: &str,
    expected_action: &str,
    expected_target: Option<&str>,
    consumer: &str,
) -> Result<ApprovalTicket> {
    consume_approval_token_bound(
        provider,
        raw_token,
        expected_action,
        expected_target,
        consumer,
        None,
    )
}

// =========================================================================
// Wave 5 (RFC 30 REQ-2): 异步持久 HITL 审批队列
// 复用 `policy_approval` 事件流，零新增 SQLite 表。
// =========================================================================

pub const TELEMETRY_KIND_CHANGE_WINDOW: &str = "change_window_guard";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRequestStatus {
    Pending,
    Approved,
    Rejected,
    Revoked,
    Expired,
}

impl ApprovalRequestStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Revoked => "revoked",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub request_id: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub requested_by: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_sha256: Option<String>,
    pub status: ApprovalRequestStatus,
    pub created_at: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalQueueInput {
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    pub requested_by: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub payload_sha256: Option<String>,
    #[serde(default = "default_queue_ttl_secs")]
    pub ttl_secs: i64,
}

fn default_queue_ttl_secs() -> i64 {
    DEFAULT_APPROVAL_TTL_SECS
}

fn emit_hitl_telemetry(
    provider: &dyn EventLogStore,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_CHANGE_WINDOW.to_string(),
        brain_client: "approval_queue".to_string(),
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_DETAIL_BYTES),
    };
    let Ok(mut payload) = serde_json::to_value(&ev) else {
        return;
    };
    crate::hooks::telemetry_sink::redact_json_value(&mut payload);
    let Ok(payload_str) = serde_json::to_string(&payload) else {
        return;
    };
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ht-{}-{}", TELEMETRY_KIND_CHANGE_WINDOW, Uuid::new_v4().simple()),
        stream: HOOK_TELEMETRY_STREAM.to_string(),
        event_type: format!("hook.telemetry.{}", TELEMETRY_KIND_CHANGE_WINDOW),
        source_ext: HOOK_TELEMETRY_SOURCE.to_string(),
        entity_id: (!tool_name.trim().is_empty())
            .then(|| crate::scanner::redactor::SecretRedactor::redact_preserving_newlines(tool_name)),
        occurred_at: Utc::now().to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    if let Err(err) = provider.event_append(HOOK_TELEMETRY_STREAM, &record) {
        eprintln!("[HitlApproval][WARN] 写入 HITL 审批遥测失败: {}", err);
    }
}

fn append_hitl_event(
    provider: &dyn EventLogStore,
    request_id: &str,
    event_type: &str,
    payload: Value,
    now: DateTime<Utc>,
) -> Result<()> {
    let payload_str = serde_json::to_string(&payload).context("编码 HITL 审批事件失败")?;
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("hitl-{}-{}", request_id, Uuid::new_v4().simple()),
        stream: APPROVAL_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(request_id.to_string()),
        occurred_at: now.to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    provider
        .event_append(APPROVAL_STREAM, &rec)
        .context("写入 HITL 审批队列事件失败")
}

/// 在注入时间下创建并入队一条待人工审批请求。
pub fn request_approval_at(
    provider: &dyn EventLogStore,
    input: &ApprovalQueueInput,
    now: DateTime<Utc>,
) -> Result<ApprovalRequest> {
    let action = input.action.trim().to_ascii_lowercase();
    if action.is_empty() {
        bail!("approval request action 不能为空");
    }
    let requested_by = input.requested_by.trim();
    if requested_by.is_empty() {
        bail!("approval request requested_by 不能为空");
    }
    let ttl = input.ttl_secs.clamp(MIN_APPROVAL_TTL_SECS, MAX_APPROVAL_TTL_SECS);
    let payload_sha256 = normalize_sha256_opt(input.payload_sha256.as_deref(), true)?;
    let req = ApprovalRequest {
        request_id: format!("apr-{}", Uuid::new_v4().simple()),
        action: action.clone(),
        target: normalize_opt_str(input.target.as_deref()),
        requested_by: requested_by.to_string(),
        reason: truncate_utf8_bytes(input.reason.trim(), MAX_DETAIL_BYTES),
        payload_sha256,
        status: ApprovalRequestStatus::Pending,
        created_at: now.to_rfc3339(),
        expires_at: (now + Duration::seconds(ttl)).to_rfc3339(),
        decided_by: None,
        decided_at: None,
        decision_note: None,
    };
    append_hitl_event(
        provider,
        &req.request_id,
        "approval.request.queued",
        serde_json::to_value(&req).context("序列化 ApprovalRequest 失败")?,
        now,
    )?;
    emit_hitl_telemetry(
        provider,
        &action,
        "hitl_enqueue",
        "queued",
        &format!("req={} ttl={ttl}", req.request_id),
    );
    Ok(req)
}

pub fn request_approval(
    provider: &dyn EventLogStore,
    input: &ApprovalQueueInput,
) -> Result<ApprovalRequest> {
    request_approval_at(provider, input, Utc::now())
}

fn fold_approval_requests(
    provider: &dyn EventLogStore,
    now: DateTime<Utc>,
) -> Vec<ApprovalRequest> {
    let filter = agent_body_sdk::EventQueryFilter {
        stream: Some(APPROVAL_STREAM.to_string()),
        limit: 1000,
        ..Default::default()
    };
    let events = match provider.event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[HitlApproval][WARN] 查询审批队列失败: {}", err);
            return Vec::new();
        }
    };
    let mut map: std::collections::BTreeMap<String, ApprovalRequest> =
        std::collections::BTreeMap::new();
    for ev in events.into_iter() {
        match ev.event_type.as_str() {
            "approval.request.queued" => {
                if let Ok(req) = serde_json::from_value::<ApprovalRequest>(ev.payload) {
                    map.insert(req.request_id.clone(), req);
                }
            }
            "approval.request.decided" => {
                if let (Some(id), Some(st)) = (
                    ev.payload.get("request_id").and_then(|v| v.as_str()),
                    ev.payload.get("status").and_then(|v| v.as_str()),
                ) {
                    if let Some(req) = map.get_mut(id) {
                        req.status = match st {
                            "approved" => ApprovalRequestStatus::Approved,
                            "rejected" => ApprovalRequestStatus::Rejected,
                            "revoked" => ApprovalRequestStatus::Revoked,
                            "expired" => ApprovalRequestStatus::Expired,
                            _ => req.status,
                        };
                        req.decided_by = ev
                            .payload
                            .get("decided_by")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        req.decided_at = ev
                            .payload
                            .get("decided_at")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        req.decision_note = ev
                            .payload
                            .get("decision_note")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<ApprovalRequest> = map.into_values().collect();
    for req in &mut out {
        if req.status == ApprovalRequestStatus::Pending {
            if let Ok(exp) = DateTime::parse_from_rfc3339(&req.expires_at) {
                if now >= exp.with_timezone(&Utc) {
                    req.status = ApprovalRequestStatus::Expired;
                }
            }
        }
    }
    out
}

/// 列出当前仍处于 `Pending` 且未过期的审批请求。
pub fn list_pending_approvals_at(
    provider: &dyn EventLogStore,
    now: DateTime<Utc>,
) -> Vec<ApprovalRequest> {
    fold_approval_requests(provider, now)
        .into_iter()
        .filter(|r| r.status == ApprovalRequestStatus::Pending)
        .collect()
}

pub fn list_pending_approvals(provider: &dyn EventLogStore) -> Vec<ApprovalRequest> {
    list_pending_approvals_at(provider, Utc::now())
}

/// 裁决一条审批请求（`pending -> approved | rejected | revoked | expired`）。
pub fn decide_approval_at(
    provider: &dyn EventLogStore,
    request_id: &str,
    decision: ApprovalRequestStatus,
    decided_by: &str,
    note: Option<&str>,
    now: DateTime<Utc>,
) -> Result<ApprovalRequest> {
    if decision == ApprovalRequestStatus::Pending {
        bail!("不可将审批请求回退至 pending 状态");
    }
    let actor = decided_by.trim();
    if actor.is_empty() {
        bail!("decided_by 不能为空");
    }
    let mut req = fold_approval_requests(provider, now)
        .into_iter()
        .find(|r| r.request_id == request_id)
        .with_context(|| format!("未找到审批请求: {request_id}"))?;

    if req.status == ApprovalRequestStatus::Expired && decision == ApprovalRequestStatus::Approved {
        emit_hitl_telemetry(
            provider,
            &req.action,
            "hitl_resolve",
            "expired",
            &format!("req={request_id} approve_after_expiry"),
        );
        bail!("审批请求已过期，拒绝放行");
    }
    if req.status != ApprovalRequestStatus::Pending
        && !(req.status == ApprovalRequestStatus::Approved
            && decision == ApprovalRequestStatus::Revoked)
    {
        bail!(
            "非法审批状态迁移: {} -> {}",
            req.status.as_str(),
            decision.as_str()
        );
    }

    if decision == ApprovalRequestStatus::Approved {
        if let Err(err) = validate_human_approver_identity(actor, Some(&req.requested_by), None) {
            emit_hitl_telemetry(
                provider,
                &req.action,
                "hitl_resolve",
                "rejected_sod",
                &format!("req={request_id} blocked_actor={actor}"),
            );
            return Err(anyhow::anyhow!("{}（请求 {}）", err, req.request_id));
        }
    }

    req.status = decision;
    req.decided_by = Some(actor.to_string());
    req.decided_at = Some(now.to_rfc3339());
    req.decision_note = note.map(|n| truncate_utf8_bytes(n.trim(), MAX_DETAIL_BYTES));

    append_hitl_event(
        provider,
        &req.request_id,
        "approval.request.decided",
        json!({
            "request_id": &req.request_id,
            "status": decision.as_str(),
            "decided_by": &req.decided_by,
            "decided_at": &req.decided_at,
            "decision_note": &req.decision_note,
        }),
        now,
    )?;
    let telemetry_outcome = match decision {
        ApprovalRequestStatus::Approved => "approved",
        ApprovalRequestStatus::Rejected => "rejected",
        ApprovalRequestStatus::Revoked | ApprovalRequestStatus::Expired => "expired",
        ApprovalRequestStatus::Pending => "queued",
    };
    emit_hitl_telemetry(
        provider,
        &req.action,
        "hitl_resolve",
        telemetry_outcome,
        &format!("req={request_id} by={actor}"),
    );
    Ok(req)
}

pub fn decide_approval(
    provider: &dyn EventLogStore,
    request_id: &str,
    decision: ApprovalRequestStatus,
    decided_by: &str,
    note: Option<&str>,
) -> Result<ApprovalRequest> {
    decide_approval_at(provider, request_id, decision, decided_by, note, Utc::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::load_recent_hook_telemetry_events;
    use crate::storage::Storage;

    #[test]
    fn rejects_self_approval_sod() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let store = storage.provider();
        let req = request_approval(
            store.as_ref(),
            &ApprovalQueueInput {
                action: "deploy_prod".to_string(),
                target: Some("svc-api".to_string()),
                requested_by: "agent-ops".to_string(),
                reason: "hotfix".to_string(),
                payload_sha256: None,
                ttl_secs: 300,
            },
        )
        .expect("request approval");

        let err = decide_approval(
            store.as_ref(),
            &req.request_id,
            ApprovalRequestStatus::Approved,
            "agent-ops",
            Some("self-lgtm"),
        )
        .expect_err("self-approval must be blocked by SoD");
        assert!(err.to_string().contains("职责分离(SoD)阻断"));

        let err_case = decide_approval(
            store.as_ref(),
            &req.request_id,
            ApprovalRequestStatus::Approved,
            "Agent-Ops",
            Some("case-bypass"),
        )
        .expect_err("case-insensitive self-approval must be blocked by SoD");
        assert!(err_case.to_string().contains("职责分离(SoD)阻断"));

        let pending = list_pending_approvals(store.as_ref());
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].status, ApprovalRequestStatus::Pending);
    }

    #[test]
    fn allows_requester_to_revoke_or_reject_own_request_and_distinct_human_approver() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let store = storage.provider();
        let req1 = request_approval(
            store.as_ref(),
            &ApprovalQueueInput {
                action: "deploy_prod".to_string(),
                target: Some("svc-a".to_string()),
                requested_by: "agent-ops".to_string(),
                reason: "cancel".to_string(),
                payload_sha256: None,
                ttl_secs: 300,
            },
        )
        .expect("req1");
        let revoked = decide_approval(
            store.as_ref(),
            &req1.request_id,
            ApprovalRequestStatus::Revoked,
            "agent-ops",
            Some("withdrawn"),
        )
        .expect("requester may revoke own request");
        assert_eq!(revoked.status, ApprovalRequestStatus::Revoked);

        let req2 = request_approval(
            store.as_ref(),
            &ApprovalQueueInput {
                action: "deploy_prod".to_string(),
                target: Some("svc-b".to_string()),
                requested_by: "agent-ops".to_string(),
                reason: "approve".to_string(),
                payload_sha256: None,
                ttl_secs: 300,
            },
        )
        .expect("req2");
        let approved = decide_approval(
            store.as_ref(),
            &req2.request_id,
            ApprovalRequestStatus::Approved,
            "human-lead",
            Some("lgtm"),
        )
        .expect("distinct human approver succeeds");
        assert_eq!(approved.status, ApprovalRequestStatus::Approved);
    }

    #[test]
    fn issue_and_consume_single_use_and_reject_replay() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let store = storage.provider();
        let issued = issue_approval_token(
            store.as_ref(),
            "memory_trust_update",
            Some("mem-1"),
            "operator:digoal",
            120,
        )
        .expect("issue token");
        assert!(issued.token.starts_with("ab_appr_"));
        assert_ne!(issued.ticket.token_hash, issued.token);

        let ticket = consume_approval_token(
            store.as_ref(),
            &issued.token,
            "memory_trust_update",
            Some("mem-1"),
            "agt-test",
        )
        .expect("first consume succeeds");
        assert_eq!(ticket.issued_by, "operator:digoal");

        let replay = consume_approval_token(
            store.as_ref(),
            &issued.token,
            "memory_trust_update",
            Some("mem-1"),
            "agt-test",
        );
        assert!(replay.is_err());
        assert!(replay
            .unwrap_err()
            .to_string()
            .contains("禁止重放"));
    }

    #[test]
    fn consume_rejects_wrong_action_wrong_target_and_expired_token() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let store = storage.provider();
        let now = Utc::now();
        let issued = issue_with_exact_ttl_bound(
            store.as_ref(),
            "env_gc",
            Some("/tmp/gc-dir"),
            "operator:digoal",
            120,
            &ApprovalBindOptions::default(),
            now,
        )
        .expect("issue token");

        assert!(consume_approval_token_bound_at(
            store.as_ref(),
            &issued.token,
            "runtime_mode_update",
            Some("/tmp/gc-dir"),
            "agt-test",
            None,
            now,
        )
        .is_err());
        assert!(consume_approval_token_bound_at(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/other-dir"),
            "agt-test",
            None,
            now,
        )
        .is_err());
        assert!(consume_approval_token_bound_at(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "agt-test",
            None,
            now,
        )
        .is_ok());

        let unbound = issue_approval_token(store.as_ref(), "lock_force_release", None, "op", 60)
            .expect("issue unbound");
        assert!(consume_approval_token(
            store.as_ref(),
            &unbound.token,
            "lock_force_release",
            Some("lock-123"),
            "agt-test",
        )
        .is_ok());

        // Expired token rejected deterministically via injected clock (no sleep)
        let exp_issued = issue_with_exact_ttl_bound(
            store.as_ref(),
            "env_gc",
            None,
            "op",
            60,
            &ApprovalBindOptions::default(),
            now,
        )
        .expect("issue exp token");
        let err = consume_approval_token_bound_at(
            store.as_ref(),
            &exp_issued.token,
            "env_gc",
            None,
            "agt-test",
            None,
            now + Duration::seconds(61),
        )
        .expect_err("expired must fail");
        assert!(err.to_string().contains("已过期"));
    }

    #[test]
    fn canonical_payload_sha256_is_key_order_invariant() {
        let p1 = json!({ "b": 2, "a": { "y": "v", "x": 1 } });
        let p2 = json!({ "a": { "x": 1, "y": "v" }, "b": 2 });
        let h1 = canonical_payload_sha256("env_gc", "/tmp/a", Some(&p1));
        let h2 = canonical_payload_sha256("ENV_GC", " /tmp/a ", Some(&p2));
        let h3 = canonical_payload_sha256("env_gc", "/tmp/b", Some(&p1));
        assert_eq!(h1.len(), 64);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn bound_approval_fails_closed_on_payload_or_agent_mismatch_without_consuming() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let store = storage.provider();
        let params = json!({ "dry_run": false, "max_age_days": 7 });
        let good_hash = canonical_payload_sha256("env_gc", "/tmp/gc-dir", Some(&params));
        let bad_hash = canonical_payload_sha256(
            "env_gc",
            "/tmp/gc-dir",
            Some(&json!({ "dry_run": false, "max_age_days": 1 })),
        );
        let bind = ApprovalBindOptions::default()
            .with_payload_sha256(good_hash.to_ascii_uppercase())
            .with_bound_agent("agt-ops-1")
            .with_ticket_ref("SEC-2026-042")
            .with_risk_summary("prune stale scratch artifacts older than 7d");

        // Malformed payload_sha256 rejected at issue time
        let bad_bind = ApprovalBindOptions::default().with_payload_sha256("not-a-sha256");
        assert!(issue_approval_token_bound(
            store.as_ref(),
            "env_gc",
            Some("/tmp/gc-dir"),
            "human:digoal",
            120,
            &bad_bind,
        )
        .is_err());

        let issued = issue_approval_token_bound(
            store.as_ref(),
            "env_gc",
            Some("/tmp/gc-dir"),
            "human:digoal",
            120,
            &bind,
        )
        .expect("issue bound");
        assert_eq!(issued.ticket.payload_sha256.as_deref(), Some(good_hash.as_str()));
        assert_eq!(issued.ticket.bound_agent.as_deref(), Some("agt-ops-1"));
        assert_eq!(issued.ticket.ticket_ref.as_deref(), Some("SEC-2026-042"));
        assert_eq!(
            issued.ticket.risk_summary.as_deref(),
            Some("prune stale scratch artifacts older than 7d")
        );

        // Missing payload hash fails closed (legacy unbound consumer cannot bypass!)
        let err = consume_approval_token(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "agt-ops-1",
        )
        .expect_err("missing payload hash must fail closed");
        assert!(err.to_string().contains(APPROVAL_PAYLOAD_MISMATCH));

        // Wrong payload hash fails closed
        let err = consume_approval_token_bound(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "agt-ops-1",
            Some(&bad_hash),
        )
        .expect_err("mismatched payload hash must fail closed");
        assert!(err.to_string().contains(APPROVAL_PAYLOAD_MISMATCH));

        // Wrong agent fails closed
        let err = consume_approval_token_bound(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "agt-rogue",
            Some(&good_hash),
        )
        .expect_err("mismatched agent must fail closed");
        assert!(err.to_string().contains(APPROVAL_AGENT_MISMATCH));

        // Missing agent fails closed
        let err = consume_approval_token_bound(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "   ",
            Some(&good_hash),
        )
        .expect_err("missing agent must fail closed");
        assert!(err.to_string().contains(APPROVAL_AGENT_MISMATCH));

        // Ticket MUST still be unconsumed after failed checks; exact match succeeds once!
        let ticket = consume_approval_token_bound(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "agt-ops-1",
            Some(&good_hash),
        )
        .expect("exact match succeeds");
        assert_eq!(ticket.ticket_ref.as_deref(), Some("SEC-2026-042"));

        // Verify telemetry emitted with exact action_kind / outcome contract
        let telemetry = load_recent_hook_telemetry_events(
            &storage,
            Some(TELEMETRY_KIND_APPROVAL_BINDING),
            None,
            20,
        );
        let pairs: Vec<(&str, &str)> = telemetry
            .iter()
            .map(|t| (t.event.action_kind.as_str(), t.event.outcome.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("issue_bound", "issued"),
                ("verify_payload", "mismatch"),
                ("verify_payload", "mismatch"),
                ("verify_agent", "mismatch"),
                ("verify_agent", "mismatch"),
                ("consume_verified", "ok"),
            ]
        );
    }

    #[test]
    fn legacy_ticket_json_without_wave4_fields_deserializes() {
        let legacy = json!({
            "token_hash": "abc",
            "action": "env_gc",
            "target": "/tmp/x",
            "issued_by": "op",
            "issued_at": "2026-01-01T00:00:00Z",
            "expires_at": "2026-01-01T00:05:00Z"
        });
        let ticket: ApprovalTicket = serde_json::from_value(legacy).expect("legacy deserialize");
        assert!(ticket.payload_sha256.is_none());
        assert!(ticket.ticket_ref.is_none());
        assert!(ticket.risk_summary.is_none());
        assert!(ticket.bound_agent.is_none());
    }
}
