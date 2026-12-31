//! RFC 33 M2 — 可撤销自治租约（Autonomy Lease）与蓝图→实例批量熔断引擎。
//!
//! 关键设计保证：
//! 1. 零表膨胀：复用 `kernel_event_log`，流名 `de_autonomy_lease`，事件 `emp.lease_granted` / `emp.lease_revoked` / `role.blueprint_revoked`；
//! 2. 零内置 LLM：租约签发、过期/漂移判定、蓝图批量熔断均为纯确定性逻辑（`+0 Token`）；
//! 3. Fail-Closed：任何租约失效（过期、撤销、岗位/pack_sha256 漂移）一律回落至 `L0_OBSERVE`；
//! 4. 全文本脱敏：备注、原因、签发人、工单号经 `SecretRedactor::redact_preserving_newlines` 脱敏。

use std::collections::BTreeMap;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::body::employee_identity::{
    emit_employee_telemetry, find_promoted_role_pack_sha, list_employees, require_employee,
    transition_employee_lifecycle, DigitalEmployeeProfile, EmployeeLifecycle,
};
use crate::body::employee_okr_kpi::RiskItem;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_LEASE_STREAM: &str = "de_autonomy_lease";
pub const DE_LEASE_SCHEMA_VERSION: &str = "agent-body.de_lease.v1";
pub const EVENT_EMP_LEASE_GRANTED: &str = "emp.lease_granted";
pub const EVENT_EMP_LEASE_REVOKED: &str = "emp.lease_revoked";
pub const EVENT_ROLE_BLUEPRINT_REVOKED: &str = "role.blueprint_revoked";

pub const MIN_LEASE_TTL_SECS: i64 = 60;
pub const MAX_LEASE_TTL_SECS: i64 = 2_592_000; // 30 天
pub const DEFAULT_LEASE_TTL_SECS: i64 = 86_400; // 24 小时
const MAX_NOTE_BYTES: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseStatus {
    Active,
    Expired,
    Revoked,
    PackDrift,
}

impl LeaseStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::PackDrift => "pack_drift",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GrantLeaseInput {
    pub tier: String,
    #[serde(default)]
    pub ttl_secs: i64,
    #[serde(default)]
    pub scope_note: Option<String>,
    #[serde(default)]
    pub granted_by: Option<String>,
    #[serde(default)]
    pub ticket: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomyLeaseRecord {
    pub schema_version: String,
    pub lease_id: String,
    pub deid: String,
    pub tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_sha256: Option<String>,
    pub granted_at: String,
    pub expires_at: String,
    pub ttl_secs: i64,
    pub granted_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default)]
    pub scope_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomyLeaseView {
    pub lease: AutonomyLeaseRecord,
    pub status: LeaseStatus,
    pub effective_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_reason: Option<String>,
    pub remaining_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveLeaseDecision {
    pub schema_version: String,
    pub deid: String,
    pub lifecycle: String,
    pub configured_tier: String,
    pub effective_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_lease: Option<AutonomyLeaseView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_lease: Option<AutonomyLeaseView>,
    #[serde(default)]
    pub leases: Vec<AutonomyLeaseView>,
    pub evaluated_at: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlueprintRevokeInput {
    pub role_id: String,
    #[serde(default)]
    pub pack_sha256: Option<String>,
    #[serde(default)]
    pub tenant_filter: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub ticket: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub demote_to_pip: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintRevokeInstanceItem {
    pub deid: String,
    pub badge: String,
    pub tenant: String,
    pub lifecycle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_pack_sha256: Option<String>,
    #[serde(default)]
    pub active_lease_ids: Vec<String>,
    pub revoked_lease_count: usize,
    pub demoted_to_pip: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintRevokeReport {
    pub schema_version: String,
    pub role_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_filter: Option<String>,
    pub dry_run: bool,
    pub demote_to_pip: bool,
    pub matched_count: usize,
    pub revoked_lease_count: usize,
    pub demoted_count: usize,
    #[serde(default)]
    pub affected_instances: Vec<BlueprintRevokeInstanceItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    pub executed_at: String,
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn redact_cap(raw: &str, max_bytes: usize) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(redacted.trim(), max_bytes)
}

fn normalize_lease_tier(raw: &str) -> Result<&'static str> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "L0" | "L0_OBSERVE" => Ok("L0_OBSERVE"),
        "L1" | "L1_AUTONOMIC" => Ok("L1_AUTONOMIC"),
        "L2" | "L2_SUPERVISED" => Ok("L2_SUPERVISED"),
        "L3" | "L3_FORBIDDEN" => bail!("禁止签发 L3_FORBIDDEN 自治租约（硬红线不可授权）"),
        other => bail!(
            "无效的自治租约等级 '{other}'，合法值: L0_OBSERVE | L1_AUTONOMIC | L2_SUPERVISED"
        ),
    }
}

fn append_lease_event(
    storage: &Storage,
    entity_id: &str,
    event_type: &str,
    occurred_at: &str,
    payload: Value,
) -> Result<String> {
    let payload_str = serde_json::to_string(&payload).context("序列化自治租约事件失败")?;
    let event_id = format!("lse-ev-{}", Uuid::new_v4().simple());
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: event_id.clone(),
        stream: DE_LEASE_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(entity_id.to_string()),
        occurred_at: occurred_at.to_string(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(DE_LEASE_STREAM, &record)
        .context("写入 de_autonomy_lease 事件流失败")?;
    Ok(event_id)
}

fn replay_employee_leases(storage: &Storage, deid: &str) -> Result<Vec<AutonomyLeaseRecord>> {
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(DE_LEASE_STREAM.to_string()),
            limit: 5000,
            ..Default::default()
        })
        .unwrap_or_default();

    let mut ordered_ids: Vec<String> = Vec::new();
    let mut by_id: BTreeMap<String, AutonomyLeaseRecord> = BTreeMap::new();

    for ev in events {
        if ev.entity_id.as_deref() != Some(deid) {
            continue;
        }
        match ev.event_type.as_str() {
            EVENT_EMP_LEASE_GRANTED => {
                if let Ok(rec) = serde_json::from_value::<AutonomyLeaseRecord>(ev.payload) {
                    if !by_id.contains_key(&rec.lease_id) {
                        ordered_ids.push(rec.lease_id.clone());
                    }
                    by_id.insert(rec.lease_id.clone(), rec);
                }
            }
            EVENT_EMP_LEASE_REVOKED => {
                let Some(lid) = ev.payload.get("lease_id").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(rec) = by_id.get_mut(lid) {
                    rec.revoked_at = ev
                        .payload
                        .get("revoked_at")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| Some(ev.occurred_at.clone()));
                    rec.revoked_by = ev
                        .payload
                        .get("revoked_by")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    rec.revoke_reason = ev
                        .payload
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
            }
            _ => {}
        }
    }

    // 最新的租约排在前面
    let mut out = Vec::with_capacity(ordered_ids.len());
    for lid in ordered_ids.into_iter().rev() {
        if let Some(rec) = by_id.remove(&lid) {
            out.push(rec);
        }
    }
    Ok(out)
}

fn evaluate_lease_view(
    rec: AutonomyLeaseRecord,
    profile: &DigitalEmployeeProfile,
    now: DateTime<Utc>,
) -> AutonomyLeaseView {
    let expires_dt = DateTime::parse_from_rfc3339(&rec.expires_at)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now);
    let remaining_secs = (expires_dt - now).num_seconds();

    if rec.revoked_at.is_some() {
        return AutonomyLeaseView {
            lease: rec,
            status: LeaseStatus::Revoked,
            effective_tier: "L0_OBSERVE".to_string(),
            drift_reason: None,
            remaining_secs: 0,
        };
    }

    if now >= expires_dt {
        return AutonomyLeaseView {
            lease: rec,
            status: LeaseStatus::Expired,
            effective_tier: "L0_OBSERVE".to_string(),
            drift_reason: None,
            remaining_secs: 0,
        };
    }

    let current_role_id = profile.current_role.as_ref().map(|r| r.role_id.as_str());
    let current_pack_sha = profile
        .current_role
        .as_ref()
        .and_then(|r| r.pack_sha256.as_deref());

    if rec.role_id.as_deref() != current_role_id {
        let reason = format!(
            "岗位变更导致租约漂移: lease_role={:?} != current_role={:?}",
            rec.role_id, current_role_id
        );
        return AutonomyLeaseView {
            lease: rec,
            status: LeaseStatus::PackDrift,
            effective_tier: "L0_OBSERVE".to_string(),
            drift_reason: Some(reason),
            remaining_secs: remaining_secs.max(0),
        };
    }

    if rec.pack_sha256.as_deref() != current_pack_sha {
        let reason = format!(
            "Role-Pack SHA256 变更导致租约漂移: lease_sha={:?} != current_sha={:?}",
            rec.pack_sha256, current_pack_sha
        );
        return AutonomyLeaseView {
            lease: rec,
            status: LeaseStatus::PackDrift,
            effective_tier: "L0_OBSERVE".to_string(),
            drift_reason: Some(reason),
            remaining_secs: remaining_secs.max(0),
        };
    }

    let effective_tier = rec.tier.clone();
    AutonomyLeaseView {
        lease: rec,
        status: LeaseStatus::Active,
        effective_tier,
        drift_reason: None,
        remaining_secs: remaining_secs.max(0),
    }
}

// ── Public Operations ─────────────────────────────────────────────────────────

/// 签发一条与当前岗位及 `pack_sha256` 强绑定的限时可撤销自治租约
pub fn grant_autonomy_lease(
    storage: &Storage,
    id_or_alias: &str,
    input: GrantLeaseInput,
) -> Result<AutonomyLeaseView> {
    let profile = require_employee(storage, id_or_alias)?;
    if profile.lifecycle == EmployeeLifecycle::Retired {
        bail!("数字员工 {} 已下线 (retired)，禁止签发自治租约", profile.deid);
    }
    let tier = normalize_lease_tier(&input.tier)?;
    if tier != "L0_OBSERVE" {
        if let Some(role) = profile.current_role.as_ref() {
            if find_promoted_role_pack_sha(storage, &role.role_id)?.is_none() {
                bail!(
                    "岗位包 '{}' 尚未通过 role promote 上岗验收，禁止签发 {} 租约（仅允许 L0_OBSERVE）",
                    role.role_id,
                    tier
                );
            }
        }
    }
    if tier == "L1_AUTONOMIC"
        && matches!(
            profile.lifecycle,
            EmployeeLifecycle::Probation | EmployeeLifecycle::PipRestricted
        )
    {
        bail!(
            "数字员工 {} 当前处于 {} 状态，禁止签发 L1_AUTONOMIC 租约（仅允许 L0_OBSERVE 或 L2_SUPERVISED）",
            profile.deid,
            profile.lifecycle.as_str()
        );
    }

    let raw_ttl = if input.ttl_secs <= 0 {
        DEFAULT_LEASE_TTL_SECS
    } else {
        input.ttl_secs
    };
    let ttl_secs = raw_ttl.clamp(MIN_LEASE_TTL_SECS, MAX_LEASE_TTL_SECS);
    let now = Utc::now();
    let expires = now + Duration::seconds(ttl_secs);

    let granted_by = input
        .granted_by
        .as_deref()
        .map(|s| redact_cap(s, 80))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "operator".to_string());
    let ticket = input
        .ticket
        .as_deref()
        .map(|s| redact_cap(s, 80))
        .filter(|s| !s.is_empty());
    let scope_note = input
        .scope_note
        .as_deref()
        .map(|s| redact_cap(s, MAX_NOTE_BYTES))
        .unwrap_or_default();

    let lease_id = format!("lse_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let record = AutonomyLeaseRecord {
        schema_version: DE_LEASE_SCHEMA_VERSION.to_string(),
        lease_id: lease_id.clone(),
        deid: profile.deid.clone(),
        tier: tier.to_string(),
        role_id: profile.current_role.as_ref().map(|r| r.role_id.clone()),
        pack_sha256: profile
            .current_role
            .as_ref()
            .and_then(|r| r.pack_sha256.clone()),
        granted_at: now.to_rfc3339(),
        expires_at: expires.to_rfc3339(),
        ttl_secs,
        granted_by,
        ticket,
        scope_note,
        revoked_at: None,
        revoked_by: None,
        revoke_reason: None,
    };

    let payload = serde_json::to_value(&record).context("编码自治租约记录失败")?;
    append_lease_event(
        storage,
        &profile.deid,
        EVENT_EMP_LEASE_GRANTED,
        &record.granted_at,
        payload,
    )?;
    emit_employee_telemetry(
        storage,
        "lease_grant",
        tier,
        &profile.deid,
        &format!("lease_id={lease_id} ttl_secs={ttl_secs}"),
    );

    Ok(evaluate_lease_view(record, &profile, now))
}

/// 撤销指定租约（若 `lease_id` 为空则撤销该员工最新一条仍有效的租约）
pub fn revoke_autonomy_lease(
    storage: &Storage,
    id_or_alias: &str,
    lease_id: Option<&str>,
    reason: Option<&str>,
    actor: Option<&str>,
) -> Result<AutonomyLeaseView> {
    let profile = require_employee(storage, id_or_alias)?;
    let leases = replay_employee_leases(storage, &profile.deid)?;
    let now = Utc::now();

    let target = if let Some(lid) = lease_id.map(str::trim).filter(|s| !s.is_empty()) {
        leases
            .into_iter()
            .find(|l| l.lease_id == lid)
            .ok_or_else(|| anyhow::anyhow!("数字员工 {} 不存在租约 {}", profile.deid, lid))?
    } else {
        leases
            .into_iter()
            .find(|l| l.revoked_at.is_none())
            .ok_or_else(|| anyhow::anyhow!("数字员工 {} 当前无待撤销租约", profile.deid))?
    };

    let clean_reason = reason
        .map(|s| redact_cap(s, MAX_NOTE_BYTES))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "manual revoke".to_string());
    let clean_actor = actor
        .map(|s| redact_cap(s, 80))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "operator".to_string());
    let revoked_at = now.to_rfc3339();

    append_lease_event(
        storage,
        &profile.deid,
        EVENT_EMP_LEASE_REVOKED,
        &revoked_at,
        json!({
            "lease_id": target.lease_id,
            "deid": profile.deid,
            "revoked_at": revoked_at,
            "revoked_by": clean_actor,
            "reason": clean_reason,
        }),
    )?;
    emit_employee_telemetry(
        storage,
        "lease_revoke",
        "revoked",
        &profile.deid,
        &format!("lease_id={}", target.lease_id),
    );

    let mut updated = target;
    updated.revoked_at = Some(revoked_at);
    updated.revoked_by = Some(clean_actor);
    updated.revoke_reason = Some(clean_reason);
    Ok(evaluate_lease_view(updated, &profile, now))
}

/// 在指定时间点评估数字员工的生效自治等级（Fail-Closed 至 `L0_OBSERVE`）
pub fn evaluate_effective_autonomy_at(
    storage: &Storage,
    id_or_alias: &str,
    now: DateTime<Utc>,
) -> Result<EffectiveLeaseDecision> {
    let profile = require_employee(storage, id_or_alias)?;
    let raw_leases = replay_employee_leases(storage, &profile.deid)?;
    let views: Vec<AutonomyLeaseView> = raw_leases
        .into_iter()
        .map(|rec| evaluate_lease_view(rec, &profile, now))
        .collect();

    let latest_lease = views.first().cloned();
    let active_lease = views.iter().find(|v| v.status == LeaseStatus::Active).cloned();

    let (effective_tier, reason) = if profile.lifecycle == EmployeeLifecycle::Retired {
        ("L0_OBSERVE".to_string(), "员工已下线 (retired)，强制锁定 L0_OBSERVE".to_string())
    } else if let Some(ref active) = active_lease {
        (
            active.effective_tier.clone(),
            format!("命中有效自治租约 {} (剩余 {}s)", active.lease.lease_id, active.remaining_secs),
        )
    } else if let Some(ref latest) = latest_lease {
        let msg = match latest.status {
            LeaseStatus::PackDrift => format!(
                "租约 {} 发生漂移，Fail-Closed 回落至 L0_OBSERVE",
                latest.lease.lease_id
            ),
            LeaseStatus::Revoked => format!(
                "租约 {} 已撤销，Fail-Closed 回落至 L0_OBSERVE",
                latest.lease.lease_id
            ),
            LeaseStatus::Expired => format!(
                "租约 {} 已过期，Fail-Closed 回落至 L0_OBSERVE",
                latest.lease.lease_id
            ),
            LeaseStatus::Active => format!("命中有效自治租约 {}", latest.lease.lease_id),
        };
        ("L0_OBSERVE".to_string(), msg)
    } else {
        (
            "L0_OBSERVE".to_string(),
            "未签发自治租约，Fail-Closed 默认回落至 L0_OBSERVE".to_string(),
        )
    };

    Ok(EffectiveLeaseDecision {
        schema_version: DE_LEASE_SCHEMA_VERSION.to_string(),
        deid: profile.deid,
        lifecycle: profile.lifecycle.as_str().to_string(),
        configured_tier: profile.autonomy_tier,
        effective_tier,
        active_lease,
        latest_lease,
        leases: views,
        evaluated_at: now.to_rfc3339(),
        reason,
    })
}

pub fn evaluate_effective_autonomy(
    storage: &Storage,
    id_or_alias: &str,
) -> Result<EffectiveLeaseDecision> {
    evaluate_effective_autonomy_at(storage, id_or_alias, Utc::now())
}

/// 蓝图 → 实例批量熔断：按 `role_id`（可选 `pack_sha256`、`tenant_filter`）撤销在岗实例有效租约并可选降级 PIP
pub fn revoke_role_blueprint_instances(
    storage: &Storage,
    input: BlueprintRevokeInput,
) -> Result<BlueprintRevokeReport> {
    let role_id = input.role_id.trim();
    if role_id.is_empty() {
        bail!("blueprint revoke role_id 不能为空");
    }
    let pack_filter = input
        .pack_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let tenant_filter = input
        .tenant_filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let reason = input
        .reason
        .as_deref()
        .map(|s| redact_cap(s, MAX_NOTE_BYTES))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("blueprint revoke: {role_id}"));
    let actor = input
        .actor
        .as_deref()
        .map(|s| redact_cap(s, 80))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "operator".to_string());
    let ticket = input
        .ticket
        .as_deref()
        .map(|s| redact_cap(s, 80))
        .filter(|s| !s.is_empty());

    let now = Utc::now();
    let employees = list_employees(storage, tenant_filter.as_deref(), None)?;
    let mut affected = Vec::new();
    let mut total_revoked = 0usize;
    let mut total_demoted = 0usize;

    for emp in employees {
        if emp.lifecycle == EmployeeLifecycle::Retired {
            continue;
        }
        let Some(ref role) = emp.current_role else {
            continue;
        };
        if role.role_id != role_id {
            continue;
        }
        if let Some(ref wanted_sha) = pack_filter {
            if role.pack_sha256.as_deref() != Some(wanted_sha.as_str()) {
                continue;
            }
        }

        let decision = evaluate_effective_autonomy_at(storage, &emp.deid, now)?;
        let active_ids: Vec<String> = decision
            .leases
            .iter()
            .filter(|v| v.status == LeaseStatus::Active)
            .map(|v| v.lease.lease_id.clone())
            .collect();

        let mut revoked_here = 0usize;
        let mut demoted_here = false;
        let mut skipped_reason = None;

        if !input.dry_run {
            for lid in &active_ids {
                revoke_autonomy_lease(storage, &emp.deid, Some(lid), Some(&reason), Some(&actor))?;
                revoked_here += 1;
            }
            if input.demote_to_pip {
                if emp.lifecycle.can_transition_to(EmployeeLifecycle::PipRestricted) {
                    transition_employee_lifecycle(
                        storage,
                        &emp.deid,
                        EmployeeLifecycle::PipRestricted,
                        Some(&reason),
                        Some(&actor),
                        ticket.as_deref(),
                    )?;
                    demoted_here = true;
                } else {
                    skipped_reason = Some(format!(
                        "当前状态 {} 无法再次流转至 pip_restricted",
                        emp.lifecycle.as_str()
                    ));
                }
            }
        } else {
            revoked_here = active_ids.len();
            if input.demote_to_pip && emp.lifecycle.can_transition_to(EmployeeLifecycle::PipRestricted)
            {
                demoted_here = true;
            }
        }

        total_revoked += revoked_here;
        if demoted_here {
            total_demoted += 1;
        }
        affected.push(BlueprintRevokeInstanceItem {
            deid: emp.deid,
            badge: emp.badge,
            tenant: emp.tenant,
            lifecycle: emp.lifecycle.as_str().to_string(),
            matched_pack_sha256: role.pack_sha256.clone(),
            active_lease_ids: active_ids,
            revoked_lease_count: revoked_here,
            demoted_to_pip: demoted_here,
            skipped_reason,
        });
    }

    let executed_at = now.to_rfc3339();
    let event_id = if !input.dry_run {
        let payload = json!({
            "schema_version": DE_LEASE_SCHEMA_VERSION,
            "role_id": role_id,
            "pack_sha256": pack_filter,
            "tenant_filter": tenant_filter,
            "demote_to_pip": input.demote_to_pip,
            "reason": reason,
            "actor": actor,
            "ticket": ticket,
            "matched_count": affected.len(),
            "revoked_lease_count": total_revoked,
            "demoted_count": total_demoted,
            "affected_deids": affected.iter().map(|a| a.deid.as_str()).collect::<Vec<_>>(),
        });
        let ev_id = append_lease_event(
            storage,
            role_id,
            EVENT_ROLE_BLUEPRINT_REVOKED,
            &executed_at,
            payload,
        )?;
        emit_employee_telemetry(
            storage,
            "blueprint_revoke",
            "revoked",
            role_id,
            &format!("matched={} leases={} pip={}", affected.len(), total_revoked, total_demoted),
        );
        Some(ev_id)
    } else {
        None
    };

    Ok(BlueprintRevokeReport {
        schema_version: DE_LEASE_SCHEMA_VERSION.to_string(),
        role_id: role_id.to_string(),
        pack_sha256: pack_filter,
        tenant_filter,
        dry_run: input.dry_run,
        demote_to_pip: input.demote_to_pip,
        matched_count: affected.len(),
        revoked_lease_count: total_revoked,
        demoted_count: total_demoted,
        affected_instances: affected,
        event_id,
        executed_at,
    })
}

/// 向 `collect_employee_risks` 追加租约漂移/撤销/过期与递归委托子链风险
pub fn append_lease_and_delegation_risks(
    storage: &Storage,
    deid: &str,
    risks: &mut Vec<RiskItem>,
) {
    if let Ok(decision) = evaluate_effective_autonomy(storage, deid) {
        let drift_count = decision
            .leases
            .iter()
            .filter(|v| v.status == LeaseStatus::PackDrift)
            .count();
        if drift_count > 0 {
            risks.push(RiskItem {
                severity: "high".to_string(),
                category: "LEASE_PACK_DRIFT".to_string(),
                title: "自治租约与当前岗位/Role-Pack SHA256 发生漂移".to_string(),
                count: drift_count,
                evidence_ref: Some(format!("emp:{deid}:leases")),
                remediation: "已 Fail-Closed 回落至 L0_OBSERVE，请重新评估并签发新租约".to_string(),
            });
        } else if let Some(ref latest) = decision.latest_lease {
            match latest.status {
                LeaseStatus::Revoked => {
                    risks.push(RiskItem {
                        severity: "warning".to_string(),
                        category: "LEASE_REVOKED".to_string(),
                        title: "最新自治租约已被撤销，当前回落至 L0_OBSERVE".to_string(),
                        count: 1,
                        evidence_ref: Some(format!("lease:{}", latest.lease.lease_id)),
                        remediation: "核查撤销原因并在风险闭环后重新签发租约".to_string(),
                    });
                }
                LeaseStatus::Expired => {
                    risks.push(RiskItem {
                        severity: "warning".to_string(),
                        category: "LEASE_EXPIRED".to_string(),
                        title: "最新自治租约已过期，当前回落至 L0_OBSERVE".to_string(),
                        count: 1,
                        evidence_ref: Some(format!("lease:{}", latest.lease.lease_id)),
                        remediation: "按需续签限时自治租约并核验当前 KPI".to_string(),
                    });
                }
                LeaseStatus::Active | LeaseStatus::PackDrift => {}
            }
        }
    }

    crate::body::employee_delegation_rollup::append_delegation_rollup_risks(storage, deid, risks);
}

/// 执行面（MCP Gateway / PreTool / Shell Shim）数字员工租约闸门结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmployeeLeaseGateOutcome {
    Unbound,
    Allow {
        deid: String,
        effective_tier: String,
    },
    Deny {
        code: &'static str,
        deid: String,
        effective_tier: String,
        reason: String,
    },
}

/// 解析当前调用绑定的数字员工标识及是否来自显式环境变量（环境变量绑定不存在时 Fail-Closed）
pub fn resolve_bound_employee_ref(explicit: Option<&str>) -> Option<(String, bool)> {
    for key in ["AGENT_BODY_EMPLOYEE_ID", "AGENT_BODY_DEID"] {
        if let Ok(v) = std::env::var(key) {
            let t = v.trim();
            if !t.is_empty() {
                return Some((t.to_string(), true));
            }
        }
    }
    explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| (s.to_string(), false))
}

/// 在执行面统一校验绑定数字员工的有效自治租约（L0_OBSERVE / revoked / expired / drift 拦截写操作）
pub fn check_bound_employee_lease_gate(
    storage: &Storage,
    explicit: Option<&str>,
    tool_name: &str,
    is_mutating: bool,
) -> EmployeeLeaseGateOutcome {
    let Some((emp_ref, from_env)) = resolve_bound_employee_ref(explicit) else {
        return EmployeeLeaseGateOutcome::Unbound;
    };
    let decision = match evaluate_effective_autonomy(storage, &emp_ref) {
        Ok(d) => d,
        Err(err) => {
            if from_env {
                return EmployeeLeaseGateOutcome::Deny {
                    code: "EMPLOYEE_LEASE_DENY",
                    deid: emp_ref.clone(),
                    effective_tier: "L0_OBSERVE".to_string(),
                    reason: format!(
                        "EMPLOYEE_LEASE_DENY: bound employee `{emp_ref}` failed lease lookup ({err}); blocking mutating tool `{tool_name}`"
                    ),
                };
            }
            return EmployeeLeaseGateOutcome::Unbound;
        }
    };
    if is_mutating && decision.effective_tier == "L0_OBSERVE" {
        return EmployeeLeaseGateOutcome::Deny {
            code: "EMPLOYEE_LEASE_DENY",
            deid: decision.deid.clone(),
            effective_tier: decision.effective_tier.clone(),
            reason: format!(
                "EMPLOYEE_LEASE_DENY: employee `{}` effective tier is L0_OBSERVE ({}); mutating tool `{tool_name}` denied",
                decision.deid, decision.reason
            ),
        };
    }
    EmployeeLeaseGateOutcome::Allow {
        deid: decision.deid,
        effective_tier: decision.effective_tier,
    }
}
