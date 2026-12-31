//! 数字员工 A2A-Lite 名片与值班交接闭环 (`employee_shift`)
//!
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零额外 LLM Token；
//! - 复用 `kernel_event_log` 流 (`stream = "de_shift_envelope"`) 与既有
//!   `employee_lease`、`task_claim`、`delegation_contract`、`work_receipt` 闭环；
//! - 名片 (`agent-body.agent_card.v1`) 严格脱敏，绝不暴露私钥、Token 或明文凭据；
//! - 统一发出 `kind = "shift_handover_chain"` 零 Token 遥测。

use std::sync::Arc;

use agent_body_sdk::{
    canonical_json_string, sha256_hex, EventQueryFilter, KernelEventRecord,
    KERNEL_EVENT_SCHEMA_VERSION,
};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::body::employee_identity::{
    find_promoted_role_pack_sha, require_employee, EmployeeLifecycle,
};
use crate::body::employee_lease::evaluate_effective_autonomy;
use crate::body::work_receipt::{
    generate_work_receipt, verify_work_receipt, GenerateWorkReceiptInput, WorkOrderReceipt,
    WorkReceiptVerification,
};
use crate::config::Config;
use crate::coordination::delegation::{
    complete_delegation_at, issue_delegation, DelegationIssueRequest,
};
use crate::coordination::task_claim::AtomicTaskClaimRegistry;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::redactor::SecretRedactor;
use crate::storage::Storage;

pub const DE_SHIFT_STREAM: &str = "de_shift_envelope";
pub const AGENT_CARD_SCHEMA_VERSION: &str = "agent-body.agent_card.v1";
pub const SHIFT_ENVELOPE_SCHEMA_VERSION: &str = "agent-body.de_shift.v1";
pub const EVENT_SHIFT_DISPATCHED: &str = "shift.dispatched";
pub const EVENT_SHIFT_COMPLETED: &str = "shift.completed";
pub const TELEMETRY_KIND_SHIFT_CHAIN: &str = "shift_handover_chain";
const MAX_DETAIL_BYTES: usize = 240;

fn redact_field(raw: &str, max_bytes: usize) -> String {
    let cleaned = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(cleaned.trim(), max_bytes)
}

fn emit_shift_telemetry(storage: &Storage, action_kind: &str, outcome: &str, detail: &str) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_SHIFT_CHAIN.to_string(),
        brain_client: "body".to_string(),
        tool_name: "employee_shift".to_string(),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCardLeaseStatus {
    pub effective_tier: String,
    pub configured_tier: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub remaining_secs: i64,
}

/// A2A-Lite `agent-body.agent_card.v1` 数字员工能力名片（严格脱敏）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmployeeAgentCard {
    pub schema_version: String,
    pub deid: String,
    pub uid: String,
    pub badge: String,
    pub display_name: String,
    pub tenant: String,
    pub role_family: String,
    pub lifecycle: String,
    pub owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_ref: Option<String>,
    pub ed25519_pubkey_hex: String,
    pub autonomy_level: String,
    pub capabilities: Vec<String>,
    pub lease_status: AgentCardLeaseStatus,
    pub generated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShiftDispatchRequest {
    pub task_id: String,
    #[serde(default)]
    pub ticket_ref: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub ttl_secs: Option<u64>,
    #[serde(default)]
    pub delegate_to: Option<String>,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShiftDispatchResult {
    pub schema_version: String,
    pub shift_id: String,
    pub deid: String,
    pub task_id: String,
    pub fencing_token: u64,
    pub effective_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_contract_id: Option<String>,
    pub dispatched_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShiftCompleteRequest {
    pub task_id: String,
    pub fencing_token: u64,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub ticket_ref: Option<String>,
    #[serde(default)]
    pub modified_files: Vec<String>,
    #[serde(default)]
    pub contract_id: Option<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShiftCompleteResult {
    pub schema_version: String,
    pub deid: String,
    pub task_id: String,
    pub fencing_token: u64,
    pub receipt: WorkOrderReceipt,
    pub verification: WorkReceiptVerification,
    pub completed_at: String,
}

fn derive_capabilities(lifecycle: EmployeeLifecycle, effective_tier: &str, role_id: Option<&str>) -> Vec<String> {
    let mut caps = vec!["a2a.card.v1".to_string(), "shift.handover.v1".to_string()];
    if lifecycle == EmployeeLifecycle::Retired {
        return caps;
    }
    caps.push("observe.read".to_string());
    if role_id.is_some() {
        caps.push("role_pack.bound".to_string());
    }
    match effective_tier {
        "L1_AUTONOMIC" => {
            caps.push("autonomic.reversible_write".to_string());
            caps.push("work_receipt.sign".to_string());
        }
        "L2_SUPERVISED" => {
            caps.push("autonomic.reversible_write".to_string());
            caps.push("supervised.execute".to_string());
            caps.push("work_receipt.sign".to_string());
        }
        _ => {}
    }
    caps
}

fn append_shift_event(
    storage: &Storage,
    event_type: &str,
    entity_id: &str,
    payload: Value,
    now_rfc3339: &str,
) -> Result<()> {
    let canonical = canonical_json_string(&payload);
    let evidence_sha256 = sha256_hex(canonical.as_bytes());
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("shift-{}", Uuid::new_v4().simple()),
        stream: DE_SHIFT_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: "body.employee_shift".to_string(),
        entity_id: Some(entity_id.to_string()),
        payload,
        evidence_sha256,
        occurred_at: now_rfc3339.to_string(),
        action: None,
    };
    storage
        .provider()
        .event_append(DE_SHIFT_STREAM, &record)
        .context("写入 de_shift_envelope 事件流失败")?;
    Ok(())
}

fn next_fencing_token(storage: &Storage, task_id: &str) -> u64 {
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(crate::coordination::task_claim::TASK_CLAIM_EVENT_STREAM.to_string()),
            limit: 100_000,
            ..Default::default()
        })
        .unwrap_or_default();
    let mut highest: u64 = 0;
    for ev in events {
        let ev_task = ev
            .payload
            .get("task_id")
            .and_then(Value::as_str)
            .or(ev.entity_id.as_deref());
        if ev_task != Some(task_id) {
            continue;
        }
        if let Some(tok) = ev.payload.get("fencing_token").and_then(Value::as_u64) {
            if tok > highest {
                highest = tok;
            }
        }
    }
    highest.saturating_add(1)
}

/// 构建 A2A-Lite `agent-body.agent_card.v1` JSON 名片（严格脱敏）
pub fn build_employee_agent_card(
    _cfg: &Config,
    storage: &Storage,
    employee_id: &str,
) -> Result<EmployeeAgentCard> {
    let profile = require_employee(storage, employee_id)?;
    let lease_decision = evaluate_effective_autonomy(storage, &profile.deid)?;
    let lease_status = match lease_decision.active_lease.as_ref() {
        Some(active) => AgentCardLeaseStatus {
            effective_tier: lease_decision.effective_tier.clone(),
            configured_tier: lease_decision.configured_tier.clone(),
            status: format!("{:?}", active.status).to_ascii_lowercase(),
            lease_id: Some(active.lease.lease_id.clone()),
            expires_at: Some(active.lease.expires_at.clone()),
            remaining_secs: active.remaining_secs,
        },
        None => AgentCardLeaseStatus {
            effective_tier: lease_decision.effective_tier.clone(),
            configured_tier: lease_decision.configured_tier.clone(),
            status: lease_decision
                .latest_lease
                .as_ref()
                .map(|l| format!("{:?}", l.status).to_ascii_lowercase())
                .unwrap_or_else(|| "none".to_string()),
            lease_id: lease_decision
                .latest_lease
                .as_ref()
                .map(|l| l.lease.lease_id.clone()),
            expires_at: lease_decision
                .latest_lease
                .as_ref()
                .map(|l| l.lease.expires_at.clone()),
            remaining_secs: 0,
        },
    };
    let role_id = profile.current_role.as_ref().map(|r| redact_field(&r.role_id, 80));
    let pack_sha256 = profile
        .current_role
        .as_ref()
        .and_then(|r| r.pack_sha256.clone())
        .map(|s| redact_field(&s, 80));
    let brain_ref = profile
        .current_brain
        .as_ref()
        .map(|b| redact_field(&b.brain_ref, 120));
    let capabilities = derive_capabilities(
        profile.lifecycle,
        &lease_decision.effective_tier,
        role_id.as_deref(),
    );
    let card = EmployeeAgentCard {
        schema_version: AGENT_CARD_SCHEMA_VERSION.to_string(),
        deid: profile.deid.clone(),
        uid: profile.uid.clone(),
        badge: redact_field(&profile.badge, 64),
        display_name: redact_field(&profile.display_name, 120),
        tenant: redact_field(&profile.tenant, 64),
        role_family: redact_field(&profile.role_family, 64),
        lifecycle: profile.lifecycle.as_str().to_string(),
        owner: redact_field(&profile.owner, 120),
        role_id,
        pack_sha256,
        brain_ref,
        ed25519_pubkey_hex: profile.ed25519_pubkey_hex.clone(),
        autonomy_level: lease_decision.effective_tier.clone(),
        capabilities,
        lease_status,
        generated_at: Utc::now().to_rfc3339(),
    };
    emit_shift_telemetry(
        storage,
        "card",
        "ok",
        &format!("deid={};tier={}", card.deid, card.autonomy_level),
    );
    Ok(card)
}

/// 派发数字员工值班任务：校验租约 -> 申请 `task_claim`（fencing_token）-> 可选委托契约 -> 写入 `shift.dispatched`
pub fn dispatch_employee_shift(
    cfg: &Config,
    storage: &Storage,
    employee_id: &str,
    req: &ShiftDispatchRequest,
) -> Result<ShiftDispatchResult> {
    let task_id = req.task_id.trim();
    if task_id.is_empty() {
        bail!("task_id 不能为空");
    }
    let profile = require_employee(storage, employee_id)?;
    if profile.lifecycle != EmployeeLifecycle::Active {
        emit_shift_telemetry(
            storage,
            "dispatch",
            "rejected",
            &format!(
                "deid={};task={task_id};reason=lifecycle_not_active:{}",
                profile.deid,
                profile.lifecycle.as_str()
            ),
        );
        bail!(
            "SHIFT_DISPATCH_DENIED: employee `{}` lifecycle is `{}` (must be `active`)",
            profile.deid,
            profile.lifecycle.as_str()
        );
    }
    if let Some(role) = profile.current_role.as_ref() {
        if find_promoted_role_pack_sha(storage, &role.role_id)?.is_none() {
            emit_shift_telemetry(
                storage,
                "dispatch",
                "rejected",
                &format!(
                    "deid={};task={task_id};reason=role_not_promoted:{}",
                    profile.deid, role.role_id
                ),
            );
            bail!(
                "SHIFT_DISPATCH_DENIED: 岗位包 '{}' 尚未通过 role promote 上岗验收",
                role.role_id
            );
        }
    }
    let lease = evaluate_effective_autonomy(storage, &profile.deid)?;
    if lease.effective_tier == "L0_OBSERVE" {
        emit_shift_telemetry(
            storage,
            "dispatch",
            "rejected",
            &format!(
                "deid={};task={task_id};reason=lease_denied:{}",
                profile.deid, lease.effective_tier
            ),
        );
        bail!(
            "SHIFT_DISPATCH_DENIED: employee `{}` effective tier is `{}` (lifecycle={})",
            profile.deid,
            lease.effective_tier,
            profile.lifecycle.as_str()
        );
    }

    let registry = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone()))
        .context("打开 task_claim 持久化注册表失败")?;
    let token = next_fencing_token(storage, task_id);
    let ttl_secs = req
        .ttl_secs
        .unwrap_or(cfg.runtime.task_claim_default_ttl_secs)
        .max(1);
    let claim = match registry.claim_with_ttl(task_id, &profile.deid, token, ttl_secs) {
        Ok(c) => c,
        Err(err) => {
            emit_shift_telemetry(
                storage,
                "dispatch",
                "rejected",
                &format!("deid={};task={task_id};err={err}", profile.deid),
            );
            return Err(anyhow::anyhow!("SHIFT_CLAIM_REJECTED: {err}"));
        }
    };

    let mut delegation_contract_id: Option<String> = None;
    if let Some(delegate_to) = req
        .delegate_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let del_req = DelegationIssueRequest {
            parent_contract_id: None,
            parent_agent: profile.deid.clone(),
            child_agent: delegate_to.to_string(),
            allowed_tools: req.allowed_tools.clone(),
            allowed_paths: req.allowed_paths.clone(),
            acceptance_criteria: redact_field(&req.summary, 200),
            ttl_secs,
        };
        let contract = issue_delegation(storage, &del_req, "employee_shift")?;
        delegation_contract_id = Some(contract.contract_id);
    }

    let shift_id = format!("shift-{}", Uuid::new_v4().simple());
    let dispatched_at = Utc::now().to_rfc3339();
    let payload = json!({
        "schema_version": SHIFT_ENVELOPE_SCHEMA_VERSION,
        "shift_id": shift_id,
        "deid": profile.deid,
        "task_id": task_id,
        "fencing_token": claim.fencing_token,
        "effective_tier": lease.effective_tier,
        "ticket_ref": req.ticket_ref,
        "summary": redact_field(&req.summary, 240),
        "delegation_contract_id": delegation_contract_id,
        "dispatched_at": dispatched_at,
    });
    append_shift_event(storage, EVENT_SHIFT_DISPATCHED, task_id, payload, &dispatched_at)?;
    emit_shift_telemetry(
        storage,
        "dispatch",
        "ok",
        &format!(
            "deid={};task={task_id};token={}",
            profile.deid, claim.fencing_token
        ),
    );
    Ok(ShiftDispatchResult {
        schema_version: SHIFT_ENVELOPE_SCHEMA_VERSION.to_string(),
        shift_id,
        deid: profile.deid,
        task_id: task_id.to_string(),
        fencing_token: claim.fencing_token,
        effective_tier: lease.effective_tier,
        ticket_ref: req.ticket_ref.clone(),
        delegation_contract_id,
        dispatched_at,
    })
}

/// 完成数字员工值班任务：校验 fencing_token -> 生成并自动验签 work_receipt -> 释放 claim -> 写入 `shift.completed`
pub fn complete_employee_shift(
    _cfg: &Config,
    storage: &Storage,
    employee_id: &str,
    req: &ShiftCompleteRequest,
) -> Result<ShiftCompleteResult> {
    let task_id = req.task_id.trim();
    if task_id.is_empty() {
        bail!("task_id 不能为空");
    }
    let profile = require_employee(storage, employee_id)?;
    let registry = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone()))
        .context("打开 task_claim 持久化注册表失败")?;

    // 先校验并释放 claim：陈旧/不匹配 fencing_token 立即拒绝并记账 reject_stale
    if let Err(err) = registry.release(task_id, &profile.deid, req.fencing_token) {
        emit_shift_telemetry(
            storage,
            "reject_stale",
            "rejected",
            &format!(
                "deid={};task={task_id};token={};err={err}",
                profile.deid, req.fencing_token
            ),
        );
        return Err(anyhow::anyhow!("SHIFT_FENCING_REJECTED: {err}"));
    }

    let session_id = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(task_id);
    let receipt = generate_work_receipt(
        storage,
        &GenerateWorkReceiptInput {
            session_id: session_id.to_string(),
            ticket_ref: req.ticket_ref.clone(),
            agent_id: Some(profile.deid.clone()),
            modified_files: req.modified_files.clone(),
            brain_client: Some("employee_shift".to_string()),
            generated_at: None,
        },
    )?;
    let verification = verify_work_receipt(storage, &receipt.receipt_id)?;

    if let Some(cid) = req
        .contract_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Err(err) = complete_delegation_at(
            storage,
            cid,
            &redact_field(&req.summary, 180),
            "employee_shift",
            Utc::now().timestamp(),
        ) {
            eprintln!("[EmployeeShift][WARN] 完成关联委托契约失败 ({cid}): {err}");
        }
    }

    let completed_at = Utc::now().to_rfc3339();
    let payload = json!({
        "schema_version": SHIFT_ENVELOPE_SCHEMA_VERSION,
        "deid": profile.deid,
        "task_id": task_id,
        "fencing_token": req.fencing_token,
        "receipt_id": receipt.receipt_id,
        "receipt_valid": verification.valid,
        "summary": redact_field(&req.summary, 240),
        "completed_at": completed_at,
    });
    append_shift_event(storage, EVENT_SHIFT_COMPLETED, task_id, payload, &completed_at)?;
    emit_shift_telemetry(
        storage,
        "complete",
        "ok",
        &format!(
            "deid={};task={task_id};token={};receipt={}",
            profile.deid, req.fencing_token, receipt.receipt_id
        ),
    );
    Ok(ShiftCompleteResult {
        schema_version: SHIFT_ENVELOPE_SCHEMA_VERSION.to_string(),
        deid: profile.deid,
        task_id: task_id.to_string(),
        fencing_token: req.fencing_token,
        receipt,
        verification,
        completed_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::employee_identity::{register_employee, RegisterEmployeeInput};
    use crate::body::employee_lease::{grant_autonomy_lease, GrantLeaseInput};
    use crate::hooks::telemetry_sink::load_recent_hook_telemetry_events;

    fn setup_storage_and_employee() -> (tempfile::TempDir, Config, Storage, String) {
        let dir = match tempfile::TempDir::new() {
            Ok(d) => d,
            Err(e) => panic!("tempdir failed: {e}"),
        };
        let db_path = dir.path().join("body.db");
        let storage = match Storage::open(&db_path) {
            Ok(s) => s,
            Err(e) => panic!("open storage failed: {e}"),
        };
        let cfg = Config::default();
        let profile = match register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".to_string(),
                role_family: "dba".to_string(),
                display_name: "Alice sk-1234567890abcdefghij".to_string(),
                owner: Some("ops-lead".to_string()),
                autonomy_tier: Some("L2_SUPERVISED".to_string()),
                ..Default::default()
            },
        ) {
            Ok(p) => p,
            Err(e) => panic!("register_employee failed: {e}"),
        };
        if let Err(e) = crate::body::employee_identity::transition_employee_lifecycle(
            &storage,
            &profile.deid,
            EmployeeLifecycle::Active,
            Some("shift test active"),
            Some("admin"),
            None,
        ) {
            panic!("transition_employee_lifecycle failed: {e}");
        }
        if let Err(e) = grant_autonomy_lease(
            &storage,
            &profile.deid,
            GrantLeaseInput {
                tier: "L2_SUPERVISED".to_string(),
                ttl_secs: 3600,
                scope_note: Some("shift test".to_string()),
                granted_by: Some("admin".to_string()),
                ticket: Some("CHG-1".to_string()),
            },
        ) {
            panic!("grant lease failed: {e}");
        }
        (dir, cfg, storage, profile.deid)
    }

    #[test]
    fn card_redacts_secrets_and_emits_telemetry() {
        let (_dir, cfg, storage, deid) = setup_storage_and_employee();
        let card = match build_employee_agent_card(&cfg, &storage, &deid) {
            Ok(c) => c,
            Err(e) => panic!("card failed: {e}"),
        };
        assert_eq!(card.schema_version, AGENT_CARD_SCHEMA_VERSION);
        assert_eq!(card.deid, deid);
        assert!(!card.display_name.contains("sk-1234567890abcdefghij"));
        assert_eq!(card.autonomy_level, "L2_SUPERVISED");
        let events = load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_SHIFT_CHAIN), None, 20);
        assert!(events
            .iter()
            .any(|e| e.event.kind == TELEMETRY_KIND_SHIFT_CHAIN && e.event.action_kind == "card"));
    }

    #[test]
    fn dispatch_rejects_stale_fencing_and_completes_with_verified_receipt() {
        let (dir, cfg, storage, deid) = setup_storage_and_employee();
        let edited_file = dir.path().join("work.txt");
        if let Err(e) = std::fs::write(&edited_file, b"shift deliverable") {
            panic!("write file failed: {e}");
        }

        let dispatch = match dispatch_employee_shift(
            &cfg,
            &storage,
            &deid,
            &ShiftDispatchRequest {
                task_id: "task-shift-1".to_string(),
                ticket_ref: Some("INC-42".to_string()),
                summary: "Run nightly vacuum check".to_string(),
                ttl_secs: Some(300),
                ..Default::default()
            },
        ) {
            Ok(d) => d,
            Err(e) => panic!("dispatch failed: {e}"),
        };
        assert!(dispatch.fencing_token >= 1);

        // Stale fencing token must be rejected
        let stale_err = complete_employee_shift(
            &cfg,
            &storage,
            &deid,
            &ShiftCompleteRequest {
                task_id: "task-shift-1".to_string(),
                fencing_token: dispatch.fencing_token + 99,
                ..Default::default()
            },
        );
        assert!(stale_err.is_err());

        // Valid fencing token succeeds and generates verified work receipt
        let done = match complete_employee_shift(
            &cfg,
            &storage,
            &deid,
            &ShiftCompleteRequest {
                task_id: "task-shift-1".to_string(),
                fencing_token: dispatch.fencing_token,
                ticket_ref: Some("INC-42".to_string()),
                modified_files: vec![edited_file.to_string_lossy().to_string()],
                summary: "Completed".to_string(),
                ..Default::default()
            },
        ) {
            Ok(r) => r,
            Err(e) => panic!("complete failed: {e}"),
        };
        assert!(done.verification.valid);

        let events = load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_SHIFT_CHAIN), None, 50);
        assert!(events
            .iter()
            .any(|e| e.event.kind == TELEMETRY_KIND_SHIFT_CHAIN && e.event.action_kind == "dispatch"));
        assert!(events
            .iter()
            .any(|e| e.event.kind == TELEMETRY_KIND_SHIFT_CHAIN && e.event.action_kind == "reject_stale"));
        assert!(events
            .iter()
            .any(|e| e.event.kind == TELEMETRY_KIND_SHIFT_CHAIN && e.event.action_kind == "complete"));
    }

    #[test]
    fn dispatch_rejects_probation_employee() {
        let dir = match tempfile::TempDir::new() {
            Ok(d) => d,
            Err(e) => panic!("tempdir failed: {e}"),
        };
        let storage = match Storage::open(&dir.path().join("body.db")) {
            Ok(s) => s,
            Err(e) => panic!("open storage failed: {e}"),
        };
        let cfg = Config::default();
        let profile = match register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".to_string(),
                role_family: "dba".to_string(),
                display_name: "Probation Bot".to_string(),
                ..Default::default()
            },
        ) {
            Ok(p) => p,
            Err(e) => panic!("register_employee failed: {e}"),
        };
        if let Err(e) = grant_autonomy_lease(
            &storage,
            &profile.deid,
            GrantLeaseInput {
                tier: "L2_SUPERVISED".to_string(),
                ttl_secs: 3600,
                ..Default::default()
            },
        ) {
            panic!("grant lease failed: {e}");
        }
        let err = dispatch_employee_shift(
            &cfg,
            &storage,
            &profile.deid,
            &ShiftDispatchRequest {
                task_id: "task-prob-1".to_string(),
                summary: "should fail".to_string(),
                ..Default::default()
            },
        );
        assert!(err.is_err(), "probation employee must not be dispatched");
        let msg = err.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(msg.contains("probation"), "unexpected err: {msg}");
    }

    #[test]
    fn grant_lease_and_dispatch_reject_unpromoted_role() {
        let dir = match tempfile::TempDir::new() {
            Ok(d) => d,
            Err(e) => panic!("tempdir failed: {e}"),
        };
        let storage = match Storage::open(&dir.path().join("body.db")) {
            Ok(s) => s,
            Err(e) => panic!("open storage failed: {e}"),
        };
        let cfg = Config::default();
        let profile = match register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".to_string(),
                role_family: "dba".to_string(),
                display_name: "Unpromoted Role Bot".to_string(),
                role_id: Some("unpromoted-role-x".to_string()),
                ..Default::default()
            },
        ) {
            Ok(p) => p,
            Err(e) => panic!("register_employee failed: {e}"),
        };
        if let Err(e) = crate::body::employee_identity::transition_employee_lifecycle(
            &storage,
            &profile.deid,
            EmployeeLifecycle::Active,
            Some("active for gate test"),
            Some("admin"),
            None,
        ) {
            panic!("activate failed: {e}");
        }

        // 1. grant_autonomy_lease(L2_SUPERVISED) rejects unpromoted role
        let lease_err = grant_autonomy_lease(
            &storage,
            &profile.deid,
            GrantLeaseInput {
                tier: "L2_SUPERVISED".to_string(),
                ttl_secs: 3600,
                ..Default::default()
            },
        );
        assert!(lease_err.is_err(), "unpromoted role must reject L2 lease");
        let lease_msg = lease_err.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            lease_msg.contains("尚未通过 role promote 上岗验收"),
            "unexpected lease err: {lease_msg}"
        );

        // 2. dispatch_employee_shift rejects unpromoted role
        let shift_err = dispatch_employee_shift(
            &cfg,
            &storage,
            &profile.deid,
            &ShiftDispatchRequest {
                task_id: "task-unpromoted-1".to_string(),
                summary: "should fail".to_string(),
                ..Default::default()
            },
        );
        assert!(shift_err.is_err(), "unpromoted role must reject shift dispatch");
        let shift_msg = shift_err.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            shift_msg.contains("尚未通过 role promote 上岗验收"),
            "unexpected shift err: {shift_msg}"
        );
    }
}
