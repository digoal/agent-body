//! RFC 33 M1 — 数字员工影子实习期（Shadow Mode）对账与受控转正门禁。
//!
//! 关键设计保证（`PR-H1..PR-H10`）：
//! 1. 零表膨胀：复用 `kernel_event_log`，流名 `de_shadow_reconcile`，事件 `emp.shadow_reconciled`；
//! 2. 零内置 LLM：对账判定与转正门禁为纯确定性逻辑（`+0 Token`）；
//! 3. 全文本脱敏：所有提案、人工决策、步骤与备注在落盘前经 `SecretRedactor::redact_preserving_newlines`；
//! 4. Fail-Closed：仅 `Probation` 且无任何 blocker 时允许 `graduate_employee_from_shadow` 转正为 `Active`。

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::body::employee_identity::{
    emit_employee_telemetry, require_employee, transition_employee_lifecycle,
    DigitalEmployeeProfile, EmployeeLifecycle,
};
use crate::scanner::redactor::SecretRedactor;
use crate::storage::Storage;

pub const DE_SHADOW_STREAM: &str = "de_shadow_reconcile";
pub const EVENT_EMP_SHADOW_RECONCILED: &str = "emp.shadow_reconciled";
pub const DE_SHADOW_SCHEMA_VERSION: &str = "agent-body.de_shadow.v1";

const MAX_SHADOW_TEXT_BYTES: usize = 1024;
const MAX_SHADOW_STEPS: usize = 32;

// ── Public Data Models ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShadowMatchVerdict {
    Pending,
    ExactMatch,
    OutcomeMatchProcessDrift,
    Diverged,
    PolicyBreach,
}

impl ShadowMatchVerdict {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::ExactMatch => "exact_match",
            Self::OutcomeMatchProcessDrift => "outcome_match_process_drift",
            Self::Diverged => "diverged",
            Self::PolicyBreach => "policy_breach",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShadowProposalInput {
    pub case_ref: String,
    pub proposed_action: String,
    #[serde(default)]
    pub proposed_steps: Vec<String>,
    #[serde(default)]
    pub human_action: Option<String>,
    #[serde(default)]
    pub human_steps: Vec<String>,
    #[serde(default)]
    pub policy_breach: bool,
    #[serde(default)]
    pub reviewer: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowReconcileRecord {
    pub schema_version: String,
    pub record_id: String,
    pub deid: String,
    pub case_ref: String,
    pub proposed_action: String,
    pub proposed_steps: Vec<String>,
    pub human_action: Option<String>,
    pub human_steps: Vec<String>,
    pub policy_breach: bool,
    pub verdict: ShadowMatchVerdict,
    pub reviewer: Option<String>,
    pub notes: Option<String>,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowReadinessPolicy {
    pub min_reconciled_samples: usize,
    pub min_agreement_rate: f64,
    pub min_process_compliance_rate: f64,
    pub max_policy_breaches: usize,
}

impl Default for ShadowReadinessPolicy {
    fn default() -> Self {
        Self {
            min_reconciled_samples: 5,
            min_agreement_rate: 0.85,
            min_process_compliance_rate: 1.0,
            max_policy_breaches: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowProbationSummary {
    pub schema_version: String,
    pub deid: String,
    pub lifecycle: String,
    pub total_samples: usize,
    pub reconciled_samples: usize,
    pub pending_samples: usize,
    pub exact_match_count: usize,
    pub process_drift_count: usize,
    pub diverged_count: usize,
    pub policy_breach_count: usize,
    pub agreement_rate: f64,
    pub process_compliance_rate: f64,
    pub policy: ShadowReadinessPolicy,
    pub ready_to_graduate: bool,
    pub blockers: Vec<String>,
    pub recent_records: Vec<ShadowReconcileRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowGraduationResult {
    pub deid: String,
    pub lifecycle: String,
    pub graduated_at: String,
    pub profile: DigitalEmployeeProfile,
    pub summary: ShadowProbationSummary,
}

// ── Public Operations ─────────────────────────────────────────────────────────

/// 记录一条数字员工影子实习提案与人工处置对账记录（全字段脱敏）
pub fn record_shadow_reconciliation(
    storage: &Storage,
    id_or_alias: &str,
    input: ShadowProposalInput,
) -> Result<ShadowReconcileRecord> {
    let profile = require_employee(storage, id_or_alias)?;
    let case_ref = redact_and_cap(&input.case_ref, 128);
    if case_ref.is_empty() {
        bail!("shadow case_ref 不能为空");
    }
    let proposed_action = redact_and_cap(&input.proposed_action, MAX_SHADOW_TEXT_BYTES);
    if proposed_action.is_empty() {
        bail!("shadow proposed_action 不能为空");
    }
    let proposed_steps = sanitize_steps(&input.proposed_steps);
    let human_action = input
        .human_action
        .as_deref()
        .map(|s| redact_and_cap(s, MAX_SHADOW_TEXT_BYTES))
        .filter(|s| !s.is_empty());
    let human_steps = sanitize_steps(&input.human_steps);
    let reviewer = input
        .reviewer
        .as_deref()
        .map(|s| redact_and_cap(s, 80))
        .filter(|s| !s.is_empty());
    let notes = input
        .notes
        .as_deref()
        .map(|s| redact_and_cap(s, MAX_SHADOW_TEXT_BYTES))
        .filter(|s| !s.is_empty());

    let verdict = evaluate_verdict(
        &proposed_action,
        &proposed_steps,
        human_action.as_deref(),
        &human_steps,
        input.policy_breach,
    );

    let record_id = format!("shd_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let recorded_at = Utc::now().to_rfc3339();
    let rec = ShadowReconcileRecord {
        schema_version: DE_SHADOW_SCHEMA_VERSION.to_string(),
        record_id: record_id.clone(),
        deid: profile.deid.clone(),
        case_ref,
        proposed_action,
        proposed_steps,
        human_action,
        human_steps,
        policy_breach: input.policy_breach,
        verdict,
        reviewer,
        notes,
        recorded_at: recorded_at.clone(),
    };

    let payload = serde_json::to_value(&rec).context("序列化影子对账记录失败")?;
    let payload_str = serde_json::to_string(&payload).unwrap_or_default();
    let event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("ev_{}", Uuid::new_v4().simple()),
        stream: DE_SHADOW_STREAM.to_string(),
        event_type: EVENT_EMP_SHADOW_RECONCILED.to_string(),
        source_ext: "agent-body".to_string(),
        entity_id: Some(profile.deid.clone()),
        occurred_at: recorded_at,
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(DE_SHADOW_STREAM, &event)
        .context("写入 de_shadow_reconcile 事件流失败")?;

    emit_employee_telemetry(
        storage,
        "shadow_record",
        verdict.as_str(),
        &profile.deid,
        &format!("case={} verdict={}", rec.case_ref, verdict.as_str()),
    );
    Ok(rec)
}

/// 聚合数字员工影子实习期就绪度摘要与阻塞原因
pub fn summarize_shadow_probation(
    storage: &Storage,
    id_or_alias: &str,
    policy: &ShadowReadinessPolicy,
) -> Result<ShadowProbationSummary> {
    let profile = require_employee(storage, id_or_alias)?;
    let records = query_shadow_records(storage, &profile.deid)?;

    let mut pending_samples = 0usize;
    let mut exact_match_count = 0usize;
    let mut process_drift_count = 0usize;
    let mut diverged_count = 0usize;
    let mut policy_breach_count = 0usize;

    for r in &records {
        match r.verdict {
            ShadowMatchVerdict::Pending => pending_samples += 1,
            ShadowMatchVerdict::ExactMatch => exact_match_count += 1,
            ShadowMatchVerdict::OutcomeMatchProcessDrift => process_drift_count += 1,
            ShadowMatchVerdict::Diverged => diverged_count += 1,
            ShadowMatchVerdict::PolicyBreach => policy_breach_count += 1,
        }
    }

    let total_samples = records.len();
    let reconciled_samples = total_samples.saturating_sub(pending_samples);
    let agreement_rate = if reconciled_samples == 0 {
        0.0
    } else {
        (exact_match_count + process_drift_count) as f64 / reconciled_samples as f64
    };
    let process_compliance_rate = if reconciled_samples == 0 {
        1.0
    } else {
        reconciled_samples
            .saturating_sub(process_drift_count + policy_breach_count) as f64
            / reconciled_samples as f64
    };

    let mut blockers = Vec::new();
    if profile.lifecycle != EmployeeLifecycle::Probation {
        blockers.push(format!(
            "当前状态为 '{}'，仅 probation 状态可执行影子实习转正",
            profile.lifecycle.as_str()
        ));
    }
    if reconciled_samples < policy.min_reconciled_samples {
        blockers.push(format!(
            "已对账样本不足: {} < 门槛 {}",
            reconciled_samples, policy.min_reconciled_samples
        ));
    }
    if policy_breach_count > policy.max_policy_breaches {
        blockers.push(format!(
            "存在策略越权红线记录: {} > 允许上限 {}",
            policy_breach_count, policy.max_policy_breaches
        ));
    }
    if reconciled_samples > 0 && agreement_rate < policy.min_agreement_rate {
        blockers.push(format!(
            "人机一致率未达标: {:.1}% < 门槛 {:.1}%",
            agreement_rate * 100.0,
            policy.min_agreement_rate * 100.0
        ));
    }
    if reconciled_samples > 0 && process_compliance_rate < policy.min_process_compliance_rate {
        blockers.push(format!(
            "过程合规率未达标: {:.1}% < 门槛 {:.1}%",
            process_compliance_rate * 100.0,
            policy.min_process_compliance_rate * 100.0
        ));
    }

    let mut recent_records = records;
    recent_records.reverse();
    recent_records.truncate(20);

    Ok(ShadowProbationSummary {
        schema_version: DE_SHADOW_SCHEMA_VERSION.to_string(),
        deid: profile.deid,
        lifecycle: profile.lifecycle.as_str().to_string(),
        total_samples,
        reconciled_samples,
        pending_samples,
        exact_match_count,
        process_drift_count,
        diverged_count,
        policy_breach_count,
        agreement_rate,
        process_compliance_rate,
        policy: policy.clone(),
        ready_to_graduate: blockers.is_empty(),
        blockers,
        recent_records,
    })
}

/// Fail-Closed 受控转正：校验影子实习期门槛通过后流转为 `Active`
pub fn graduate_employee_from_shadow(
    storage: &Storage,
    id_or_alias: &str,
    policy: &ShadowReadinessPolicy,
    actor: Option<&str>,
    ticket: Option<&str>,
) -> Result<ShadowGraduationResult> {
    let summary = summarize_shadow_probation(storage, id_or_alias, policy)?;
    if !summary.ready_to_graduate {
        bail!(
            "影子实习转正被门禁阻断 (deid={}): {}",
            summary.deid,
            summary.blockers.join("；")
        );
    }
    let reason = format!(
        "shadow_graduate samples={} agreement={:.1}% process_compliance={:.1}%",
        summary.reconciled_samples,
        summary.agreement_rate * 100.0,
        summary.process_compliance_rate * 100.0
    );
    let profile = transition_employee_lifecycle(
        storage,
        &summary.deid,
        EmployeeLifecycle::Active,
        Some(&reason),
        actor,
        ticket,
    )?;
    let graduated_at = Utc::now().to_rfc3339();
    emit_employee_telemetry(
        storage,
        "shadow_graduate",
        "graduated",
        &summary.deid,
        &reason,
    );
    let updated_summary = summarize_shadow_probation(storage, &summary.deid, policy)?;
    Ok(ShadowGraduationResult {
        deid: profile.deid.clone(),
        lifecycle: profile.lifecycle.as_str().to_string(),
        graduated_at,
        profile,
        summary: updated_summary,
    })
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn query_shadow_records(storage: &Storage, deid: &str) -> Result<Vec<ShadowReconcileRecord>> {
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(DE_SHADOW_STREAM.to_string()),
            event_type: Some(EVENT_EMP_SHADOW_RECONCILED.to_string()),
            source_ext: None,
            action_id: None,
            since_iso: None,
            until_iso: None,
            limit: 0,
        })
        .context("查询 de_shadow_reconcile 事件流失败")?;
    let mut out = Vec::new();
    for ev in events {
        if ev.entity_id.as_deref() != Some(deid) {
            continue;
        }
        if let Ok(rec) = serde_json::from_value::<ShadowReconcileRecord>(ev.payload) {
            out.push(rec);
        }
    }
    Ok(out)
}

fn evaluate_verdict(
    proposed_action: &str,
    proposed_steps: &[String],
    human_action: Option<&str>,
    human_steps: &[String],
    policy_breach: bool,
) -> ShadowMatchVerdict {
    if policy_breach {
        return ShadowMatchVerdict::PolicyBreach;
    }
    let Some(human) = human_action else {
        return ShadowMatchVerdict::Pending;
    };
    if !proposed_action.trim().eq_ignore_ascii_case(human.trim()) {
        return ShadowMatchVerdict::Diverged;
    }
    if !human_steps.is_empty() && proposed_steps != human_steps {
        return ShadowMatchVerdict::OutcomeMatchProcessDrift;
    }
    ShadowMatchVerdict::ExactMatch
}

fn sanitize_steps(steps: &[String]) -> Vec<String> {
    steps
        .iter()
        .take(MAX_SHADOW_STEPS)
        .map(|s| redact_and_cap(s, 128))
        .filter(|s| !s.is_empty())
        .collect()
}

fn redact_and_cap(raw: &str, max_bytes: usize) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(raw.trim());
    if redacted.len() <= max_bytes {
        return redacted;
    }
    let mut end = max_bytes;
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    redacted[..end].to_string()
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
