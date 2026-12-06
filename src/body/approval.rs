//! 带外一次性审批令牌 (`PolicyApprovalStore`) — Phase R6-2 / M1 信任垂直切片
//!
//! - 彻底废除 AI 自确认 (`confirm=true`)；L2 高危写操作需由外部/人工签发带外一次性 `approval_token`；
//! - 存储复用现有 `EventLogStore` 的 `policy_approval` 事件流，零新增表、零新增 SPI 方法；
//! - 数据库仅保存令牌 SHA-256 摘要，消费时利用 `event_append` 唯一性检查实现原子防重放。

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use agent_body_sdk::KernelEventRecord;

use crate::benchmark::provenance::sha256_hex;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::capabilities::EventLogStore;

pub const APPROVAL_STREAM: &str = "policy_approval";
pub const DEFAULT_APPROVAL_TTL_SECS: i64 = 300;
const MIN_APPROVAL_TTL_SECS: i64 = 5;
const MAX_APPROVAL_TTL_SECS: i64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalTicket {
    pub token_hash: String,
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    pub issued_by: String,
    pub issued_at: String,
    pub expires_at: String,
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

fn issue_with_exact_ttl(
    provider: &dyn EventLogStore,
    action: &str,
    target: Option<&str>,
    issued_by: &str,
    ttl_secs: i64,
) -> Result<IssuedApproval> {
    let norm_action = action.trim().to_ascii_lowercase();
    if norm_action.is_empty() {
        bail!("approval action 不能为空");
    }
    let issuer = issued_by.trim();
    if issuer.is_empty() {
        bail!("approval issued_by 不能为空");
    }
    let now = Utc::now();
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
    };
    let payload = serde_json::to_value(&ticket)?;
    let event = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: issued_event_id(&token_hash),
        stream: APPROVAL_STREAM.to_string(),
        event_type: "policy.approval.issued".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(norm_action),
        occurred_at: issued_at,
        payload,
        evidence_sha256: token_hash,
        action: None,
    };
    provider
        .event_append(APPROVAL_STREAM, &event)
        .context("持久化带外审批签发记录失败")?;
    Ok(IssuedApproval {
        token: raw_token,
        ticket,
    })
}

/// 签发一次性带外审批令牌（仅将 SHA-256 哈希落盘至 `policy_approval` 流）
pub fn issue_approval_token(
    provider: &dyn EventLogStore,
    action: &str,
    target: Option<&str>,
    issued_by: &str,
    ttl_secs: i64,
) -> Result<IssuedApproval> {
    let bounded_ttl = ttl_secs.clamp(MIN_APPROVAL_TTL_SECS, MAX_APPROVAL_TTL_SECS);
    issue_with_exact_ttl(provider, action, target, issued_by, bounded_ttl)
}

/// 校验并原子消费一次性带外审批令牌；任一维度不匹配或重放均拒绝
pub fn consume_approval_token(
    provider: &dyn EventLogStore,
    raw_token: &str,
    expected_action: &str,
    expected_target: Option<&str>,
    consumer: &str,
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

    let expires_at = DateTime::parse_from_rfc3339(&ticket.expires_at)
        .context("解析审批令牌过期时间失败")?
        .with_timezone(&Utc);
    if Utc::now() > expires_at {
        bail!("审批令牌已过期 ({})", ticket.expires_at);
    }

    let consumed_id = consumed_event_id(&token_hash);
    if provider.event_get(&consumed_id)?.is_some() {
        bail!("审批令牌已消费，禁止重放");
    }

    let now_str = Utc::now().to_rfc3339();
    let consume_payload = serde_json::json!({
        "token_hash": token_hash,
        "action": ticket.action,
        "target": normalize_opt_str(expected_target),
        "consumed_by": if consumer.trim().is_empty() { "agent" } else { consumer.trim() },
        "consumed_at": now_str,
        "consume_nonce": Uuid::new_v4().to_string(),
    });
    let consume_event = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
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

    Ok(ticket)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;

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
        let issued = issue_approval_token(
            store.as_ref(),
            "env_gc",
            Some("/tmp/gc-dir"),
            "operator:digoal",
            120,
        )
        .expect("issue token");

        assert!(consume_approval_token(
            store.as_ref(),
            &issued.token,
            "runtime_mode_update",
            Some("/tmp/gc-dir"),
            "agt-test",
        )
        .is_err());
        assert!(consume_approval_token(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/other-dir"),
            "agt-test",
        )
        .is_err());
        // Bound token still unused after mismatched attempts; valid call succeeds.
        assert!(consume_approval_token(
            store.as_ref(),
            &issued.token,
            "env_gc",
            Some("/tmp/gc-dir"),
            "agt-test",
        )
        .is_ok());

        // Unbound target token matches any target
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

        // Expired token rejected
        let expired = issue_with_exact_ttl(store.as_ref(), "env_gc", None, "op", -10)
            .expect("issue expired");
        let err = consume_approval_token(store.as_ref(), &expired.token, "env_gc", None, "agt-test")
            .expect_err("expired must fail");
        assert!(err.to_string().contains("已过期"));
    }
}
