//! 数字员工唯一身份注册与生命周期引擎 (`employee_identity` — RFC 32 M1)
//!
//! 严守零膨胀与零外部依赖红线：
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零新增 MCP 工具、零内置 LLM 调用；
//! - 复用 `kernel_event_log(stream = "de_identity")` 与 `hook_telemetry(kind = "digital_employee_ops")`；
//! - Ed25519 私钥种子仅在本地内存用于派生不可变公钥，绝不写入事件流或日志；
//! - 所有用户输入展示名、原因等均经过 `SecretRedactor::redact_preserving_newlines` 脱敏。

use std::collections::{BTreeMap, BTreeSet};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::ecosystem::role_pack::FDE_ROLE_LIFECYCLE_STREAM;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DE_IDENTITY_STREAM: &str = "de_identity";
pub const DE_IDENTITY_SCHEMA_VERSION: &str = "agent-body.de_identity.v1";
pub const TELEMETRY_KIND_DIGITAL_EMPLOYEE: &str = "digital_employee_ops";

pub const EVENT_EMP_REGISTERED: &str = "emp.registered";
pub const EVENT_EMP_BRAIN_CHANGED: &str = "emp.brain_changed";
pub const EVENT_EMP_ROLE_SWITCHED: &str = "emp.role_switched";
pub const EVENT_EMP_LIFECYCLE_CHANGED: &str = "emp.lifecycle_changed";
pub const EVENT_EMP_ALIAS_BOUND: &str = "emp.alias_bound";

const MAX_TEXT_BYTES: usize = 240;
const MAX_TELEMETRY_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmployeeLifecycle {
    Probation,
    Active,
    PipRestricted,
    Retired,
}

impl EmployeeLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Probation => "probation",
            Self::Active => "active",
            Self::PipRestricted => "pip_restricted",
            Self::Retired => "retired",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "probation" => Ok(Self::Probation),
            "active" => Ok(Self::Active),
            "pip_restricted" | "pip" => Ok(Self::PipRestricted),
            "retired" => Ok(Self::Retired),
            other => bail!(
                "无效的数字员工生命周期状态 '{other}'，合法值: probation | active | pip_restricted | retired"
            ),
        }
    }

    /// 严格生命周期状态机（`retired` 为终态不可逆）
    pub fn can_transition_to(self, next: Self) -> bool {
        if self == Self::Retired {
            return false;
        }
        if self == next {
            return false;
        }
        match self {
            Self::Probation => matches!(next, Self::Active | Self::PipRestricted | Self::Retired),
            Self::Active => matches!(next, Self::PipRestricted | Self::Retired),
            Self::PipRestricted => matches!(next, Self::Active | Self::Retired),
            Self::Retired => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrainBinding {
    pub brain_ref: String,
    pub client: String,
    pub model: String,
    pub bound_at: String,
    pub bound_by: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleEmployment {
    pub role_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_sha256: Option<String>,
    pub assigned_at: String,
    pub switched_by: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineMarker {
    pub marker_type: String,
    pub occurred_at: String,
    pub summary: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigitalEmployeeProfile {
    pub schema_version: String,
    pub deid: String,
    pub uid: String,
    pub badge: String,
    pub display_name: String,
    pub tenant: String,
    pub role_family: String,
    pub ed25519_pubkey_hex: String,
    pub lifecycle: EmployeeLifecycle,
    pub autonomy_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_role: Option<RoleEmployment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_brain: Option<BrainBinding>,
    #[serde(default)]
    pub legacy_agent_ids: Vec<String>,
    #[serde(default)]
    pub role_history: Vec<RoleEmployment>,
    #[serde(default)]
    pub brain_history: Vec<BrainBinding>,
    #[serde(default)]
    pub timeline_markers: Vec<TimelineMarker>,
    #[serde(default)]
    pub owner: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct RegisterEmployeeInput {
    pub tenant: String,
    pub role_family: String,
    pub seq: Option<String>,
    pub badge: Option<String>,
    pub display_name: String,
    pub owner: Option<String>,
    pub role_id: Option<String>,
    pub brain_ref: Option<String>,
    pub autonomy_tier: Option<String>,
    pub legacy_agent_ids: Vec<String>,
}

fn sanitize_text(raw: &str, max_bytes: usize) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(raw.trim());
    truncate_utf8_bytes(redacted.trim(), max_bytes)
}

fn validate_slug(raw: &str, label: &str) -> Result<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        bail!("{label} 不能为空");
    }
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        bail!("{label} 不能为空");
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        bail!("{label} '{raw}' 必须以小写字母或数字开头");
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        bail!("{label} '{raw}' 仅允许小写字母、数字、连字符(-)与下划线(_)");
    }
    if s.len() > 64 {
        bail!("{label} 长度不得超过 64 字符");
    }
    Ok(s)
}

fn split_brain_ref(raw: &str) -> Result<(String, String, String)> {
    let cleaned = sanitize_text(raw, 120);
    if cleaned.is_empty() {
        bail!("brain_ref 不能为空（格式如 claude-code:sonnet-4）");
    }
    let (client, model) = if let Some((c, m)) = cleaned.split_once(':') {
        let ct = c.trim().to_ascii_lowercase();
        let mt = m.trim().to_string();
        if ct.is_empty() || mt.is_empty() {
            bail!("brain_ref '{raw}' 格式无效，应为 <client>:<model>");
        }
        (ct, mt)
    } else {
        (cleaned.to_ascii_lowercase(), "default".to_string())
    };
    Ok((cleaned, client, model))
}

fn hex_encode_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn derive_ephemeral_ed25519_pubkey_hex(deid: &str) -> String {
    let material = format!("deid-key|{deid}|{}|{}", Uuid::new_v4(), Uuid::new_v4());
    let digest = Sha256::digest(material.as_bytes());
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&digest[..32]);
    let signing_key = SigningKey::from_bytes(&seed);
    hex_encode_bytes(signing_key.verifying_key().as_bytes())
}

fn compute_immutable_uid(tenant: &str, created_at: &str, pubkey_hex: &str) -> String {
    let digest = sha256_hex(&format!("{tenant}|{created_at}|{pubkey_hex}"));
    let prefix: String = digest.chars().take(32).collect();
    format!("uid-{prefix}")
}

fn derive_default_badge(role_family: &str, seq: &str) -> String {
    let family_code: String = role_family
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(8)
        .collect();
    let code = if family_code.is_empty() {
        "GEN".to_string()
    } else {
        family_code
    };
    format!("EMP-{code}-{seq}")
}

fn append_identity_event(
    storage: &Storage,
    deid: &str,
    event_type: &str,
    occurred_at: &str,
    payload: Value,
) -> Result<()> {
    let payload_str = serde_json::to_string(&payload).context("序列化 DEID 身份事件失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("deid-{}-{}", event_type, Uuid::new_v4().simple()),
        stream: DE_IDENTITY_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(deid.to_string()),
        occurred_at: occurred_at.to_string(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(DE_IDENTITY_STREAM, &record)
        .context("写入 de_identity 事件流失败")
}

/// 零 Token 遥测发射器（供 `digital_employee_ops` 观测使用）
pub fn emit_employee_telemetry(
    storage: &Storage,
    action_kind: &str,
    outcome: &str,
    deid: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_DIGITAL_EMPLOYEE.to_string(),
        brain_client: "agent-body".to_string(),
        tool_name: format!("emp:{deid}"),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: sanitize_text(detail, MAX_TELEMETRY_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

pub(crate) fn find_promoted_role_pack_sha(storage: &Storage, role_id: &str) -> Result<Option<String>> {
    let filter = EventQueryFilter {
        stream: Some(FDE_ROLE_LIFECYCLE_STREAM.to_string()),
        event_type: Some("role_promoted".to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = storage
        .provider()
        .event_query(&filter)
        .context("查询 fde_role_lifecycle 晋升记录失败")?;
    let mut latest_sha: Option<String> = None;
    for ev in events {
        let ev_role = ev
            .payload
            .get("role_id")
            .and_then(Value::as_str)
            .or(ev.entity_id.as_deref());
        if ev_role == Some(role_id) {
            let sha = ev
                .payload
                .get("pack_sha256")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_default();
            latest_sha = Some(sha);
        }
    }
    Ok(latest_sha)
}

fn replay_all_profiles(storage: &Storage) -> Result<BTreeMap<String, DigitalEmployeeProfile>> {
    let filter = EventQueryFilter {
        stream: Some(DE_IDENTITY_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    };
    let events = storage
        .provider()
        .event_query(&filter)
        .context("查询 de_identity 事件流失败")?;
    let mut profiles: BTreeMap<String, DigitalEmployeeProfile> = BTreeMap::new();

    for ev in events {
        match ev.event_type.as_str() {
            EVENT_EMP_REGISTERED => {
                if let Ok(profile) =
                    serde_json::from_value::<DigitalEmployeeProfile>(ev.payload.clone())
                {
                    profiles.insert(profile.deid.clone(), profile);
                }
            }
            EVENT_EMP_BRAIN_CHANGED => {
                let Some(deid) = ev
                    .payload
                    .get("deid")
                    .and_then(Value::as_str)
                    .or(ev.entity_id.as_deref())
                else {
                    continue;
                };
                let Some(profile) = profiles.get_mut(deid) else {
                    continue;
                };
                if let Some(binding_val) = ev.payload.get("binding") {
                    if let Ok(binding) = serde_json::from_value::<BrainBinding>(binding_val.clone())
                    {
                        let prev = profile
                            .current_brain
                            .as_ref()
                            .map(|b| b.brain_ref.as_str())
                            .unwrap_or("none");
                        let summary = format!("换脑: {prev} -> {}", binding.brain_ref);
                        profile.timeline_markers.push(TimelineMarker {
                            marker_type: "brain_changed".to_string(),
                            occurred_at: binding.bound_at.clone(),
                            summary,
                            detail: binding.reason.clone(),
                        });
                        profile.updated_at = binding.bound_at.clone();
                        profile.brain_history.push(binding.clone());
                        profile.current_brain = Some(binding);
                    }
                }
            }
            EVENT_EMP_ROLE_SWITCHED => {
                let Some(deid) = ev
                    .payload
                    .get("deid")
                    .and_then(Value::as_str)
                    .or(ev.entity_id.as_deref())
                else {
                    continue;
                };
                let Some(profile) = profiles.get_mut(deid) else {
                    continue;
                };
                if let Some(role_val) = ev.payload.get("employment") {
                    if let Ok(emp) = serde_json::from_value::<RoleEmployment>(role_val.clone()) {
                        let prev = profile
                            .current_role
                            .as_ref()
                            .map(|r| r.role_id.as_str())
                            .unwrap_or("none");
                        let summary = format!("岗位变更: {prev} -> {}", emp.role_id);
                        profile.timeline_markers.push(TimelineMarker {
                            marker_type: "role_switched".to_string(),
                            occurred_at: emp.assigned_at.clone(),
                            summary,
                            detail: emp.reason.clone(),
                        });
                        profile.updated_at = emp.assigned_at.clone();
                        profile.role_history.push(emp.clone());
                        profile.current_role = Some(emp);
                    }
                }
            }
            EVENT_EMP_LIFECYCLE_CHANGED => {
                let Some(deid) = ev
                    .payload
                    .get("deid")
                    .and_then(Value::as_str)
                    .or(ev.entity_id.as_deref())
                else {
                    continue;
                };
                let Some(profile) = profiles.get_mut(deid) else {
                    continue;
                };
                if let Some(new_state) = ev
                    .payload
                    .get("to_state")
                    .and_then(Value::as_str)
                    .and_then(|s| EmployeeLifecycle::parse_str(s).ok())
                {
                    let from_state = profile.lifecycle;
                    let reason = ev
                        .payload
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    profile.lifecycle = new_state;
                    profile.updated_at = ev.occurred_at.clone();
                    profile.timeline_markers.push(TimelineMarker {
                        marker_type: "lifecycle_changed".to_string(),
                        occurred_at: ev.occurred_at.clone(),
                        summary: format!(
                            "生命周期: {} -> {}",
                            from_state.as_str(),
                            new_state.as_str()
                        ),
                        detail: reason,
                    });
                }
            }
            EVENT_EMP_ALIAS_BOUND => {
                let Some(deid) = ev
                    .payload
                    .get("deid")
                    .and_then(Value::as_str)
                    .or(ev.entity_id.as_deref())
                else {
                    continue;
                };
                let Some(profile) = profiles.get_mut(deid) else {
                    continue;
                };
                if let Some(alias) = ev.payload.get("legacy_agent_id").and_then(Value::as_str) {
                    let trimmed = alias.trim().to_string();
                    if !trimmed.is_empty()
                        && !profile
                            .legacy_agent_ids
                            .iter()
                            .any(|x| x.eq_ignore_ascii_case(&trimmed))
                    {
                        profile.legacy_agent_ids.push(trimmed);
                        profile.updated_at = ev.occurred_at.clone();
                    }
                }
            }
            _ => {}
        }
    }

    Ok(profiles)
}

/// 注册新数字员工并生成不可变 Ed25519 公钥与 `uid`
pub fn register_employee(
    storage: &Storage,
    input: &RegisterEmployeeInput,
) -> Result<DigitalEmployeeProfile> {
    let tenant = validate_slug(&input.tenant, "tenant")?;
    let role_family = validate_slug(&input.role_family, "role_family")?;
    let display_name = sanitize_text(&input.display_name, MAX_TEXT_BYTES);
    if display_name.is_empty() {
        bail!("display_name 不能为空");
    }

    let existing = replay_all_profiles(storage)?;
    let seq = if let Some(raw_seq) = input.seq.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !raw_seq.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            bail!("seq '{raw_seq}' 仅允许字母、数字与连字符(-)");
        }
        raw_seq.to_ascii_lowercase()
    } else {
        let prefix = format!("deid:{tenant}:{role_family}:");
        let count = existing.keys().filter(|k| k.starts_with(&prefix)).count();
        format!("{:03}", count + 1)
    };
    let deid = format!("deid:{tenant}:{role_family}:{seq}");
    if existing.contains_key(&deid) {
        bail!("数字员工 DEID 已存在: {deid}");
    }

    let badge = input
        .badge
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| sanitize_text(s, 64))
        .unwrap_or_else(|| derive_default_badge(&role_family, &seq));
    if existing.values().any(|p| {
        p.tenant.eq_ignore_ascii_case(&tenant) && p.badge.eq_ignore_ascii_case(&badge)
    }) {
        bail!("租户 '{tenant}' 下工牌 badge '{badge}' 已被占用");
    }

    let owner = input
        .owner
        .as_deref()
        .map(|s| sanitize_text(s, 120))
        .unwrap_or_default();
    let autonomy_tier = input
        .autonomy_tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "L2_SUPERVISED".to_string());

    let now = Utc::now().to_rfc3339();
    let ed25519_pubkey_hex = derive_ephemeral_ed25519_pubkey_hex(&deid);
    let uid = compute_immutable_uid(&tenant, &now, &ed25519_pubkey_hex);

    let mut role_history = Vec::new();
    let current_role = if let Some(role_id) = input
        .role_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pack_sha256 = find_promoted_role_pack_sha(storage, role_id)?;
        let emp = RoleEmployment {
            role_id: role_id.to_string(),
            pack_sha256,
            assigned_at: now.clone(),
            switched_by: if owner.is_empty() {
                "system".to_string()
            } else {
                owner.clone()
            },
            reason: "初始入职聘用".to_string(),
        };
        role_history.push(emp.clone());
        Some(emp)
    } else {
        None
    };

    let mut brain_history = Vec::new();
    let current_brain = if let Some(raw_brain) = input
        .brain_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (brain_ref, client, model) = split_brain_ref(raw_brain)?;
        let binding = BrainBinding {
            brain_ref,
            client,
            model,
            bound_at: now.clone(),
            bound_by: if owner.is_empty() {
                "system".to_string()
            } else {
                owner.clone()
            },
            reason: "初始绑定大脑".to_string(),
        };
        brain_history.push(binding.clone());
        Some(binding)
    } else {
        None
    };

    let mut legacy_agent_ids = Vec::new();
    for raw in &input.legacy_agent_ids {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty()
            && !legacy_agent_ids
                .iter()
                .any(|x: &String| x.eq_ignore_ascii_case(&trimmed))
        {
            legacy_agent_ids.push(trimmed);
        }
    }

    let profile = DigitalEmployeeProfile {
        schema_version: DE_IDENTITY_SCHEMA_VERSION.to_string(),
        deid: deid.clone(),
        uid,
        badge: badge.clone(),
        display_name,
        tenant,
        role_family,
        ed25519_pubkey_hex,
        lifecycle: EmployeeLifecycle::Probation,
        autonomy_tier,
        current_role,
        current_brain,
        legacy_agent_ids,
        role_history,
        brain_history,
        timeline_markers: vec![TimelineMarker {
            marker_type: "registered".to_string(),
            occurred_at: now.clone(),
            summary: format!("注册入职 ({badge})"),
            detail: "初始状态: probation".to_string(),
        }],
        owner,
        created_at: now.clone(),
        updated_at: now.clone(),
    };

    let payload = serde_json::to_value(&profile).context("序列化数字员工档案失败")?;
    append_identity_event(storage, &deid, EVENT_EMP_REGISTERED, &now, payload)?;
    emit_employee_telemetry(
        storage,
        "register",
        "registered",
        &deid,
        &format!("badge={badge} tenant={}", profile.tenant),
    );
    Ok(profile)
}

/// 查询全部数字员工（按 `deid` 升序）
pub fn list_employees(
    storage: &Storage,
    tenant_filter: Option<&str>,
    lifecycle_filter: Option<EmployeeLifecycle>,
) -> Result<Vec<DigitalEmployeeProfile>> {
    let profiles = replay_all_profiles(storage)?;
    let tenant_norm = tenant_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let list = profiles
        .into_values()
        .filter(|p| {
            tenant_norm
                .as_deref()
                .map(|t| p.tenant.eq_ignore_ascii_case(t))
                .unwrap_or(true)
        })
        .filter(|p| lifecycle_filter.map(|lc| p.lifecycle == lc).unwrap_or(true))
        .collect();
    Ok(list)
}

/// 支持按 `deid` / `uid` / `badge` / `legacy_agent_ids`（忽略大小写）精确解析数字员工
pub fn get_employee(storage: &Storage, query: &str) -> Result<Option<DigitalEmployeeProfile>> {
    let needle = query.trim();
    if needle.is_empty() {
        return Ok(None);
    }
    let profiles = replay_all_profiles(storage)?;
    if let Some(exact) = profiles.get(needle) {
        return Ok(Some(exact.clone()));
    }
    let found = profiles.into_values().find(|p| {
        p.deid.eq_ignore_ascii_case(needle)
            || p.uid.eq_ignore_ascii_case(needle)
            || p.badge.eq_ignore_ascii_case(needle)
            || p.legacy_agent_ids
                .iter()
                .any(|a| a.eq_ignore_ascii_case(needle))
    });
    Ok(found)
}

pub fn require_employee(storage: &Storage, id_or_alias: &str) -> Result<DigitalEmployeeProfile> {
    get_employee(storage, id_or_alias)?
        .ok_or_else(|| anyhow::anyhow!("未找到数字员工: {id_or_alias}"))
}

/// 换脑不断账：切换 `brain_ref` 并保持 `deid`/`uid` 恒定
pub fn bind_employee_brain(
    storage: &Storage,
    id_or_alias: &str,
    brain_ref: &str,
    reason: Option<&str>,
    actor: Option<&str>,
) -> Result<DigitalEmployeeProfile> {
    let profile = require_employee(storage, id_or_alias)?;
    if profile.lifecycle == EmployeeLifecycle::Retired {
        bail!("数字员工 {} 已下线 (retired)，禁止更换大脑", profile.deid);
    }
    let (cleaned_ref, client, model) = split_brain_ref(brain_ref)?;
    let now = Utc::now().to_rfc3339();
    let binding = BrainBinding {
        brain_ref: cleaned_ref.clone(),
        client,
        model,
        bound_at: now.clone(),
        bound_by: actor
            .map(|s| sanitize_text(s, 80))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "operator".to_string()),
        reason: reason
            .map(|s| sanitize_text(s, MAX_TEXT_BYTES))
            .unwrap_or_default(),
    };
    append_identity_event(
        storage,
        &profile.deid,
        EVENT_EMP_BRAIN_CHANGED,
        &now,
        json!({
            "deid": profile.deid,
            "binding": binding,
        }),
    )?;
    emit_employee_telemetry(
        storage,
        "bind_brain",
        "changed",
        &profile.deid,
        &format!("brain_ref={cleaned_ref}"),
    );
    require_employee(storage, &profile.deid)
}

/// 岗位聘用与轮岗（默认核验 RFC 31 `role_promoted` 记录）
pub fn switch_employee_role(
    storage: &Storage,
    id_or_alias: &str,
    role_id: &str,
    reason: Option<&str>,
    actor: Option<&str>,
    require_promoted: bool,
) -> Result<DigitalEmployeeProfile> {
    let profile = require_employee(storage, id_or_alias)?;
    if profile.lifecycle == EmployeeLifecycle::Retired {
        bail!("数字员工 {} 已下线 (retired)，禁止轮岗", profile.deid);
    }
    let rid = role_id.trim();
    if rid.is_empty() {
        bail!("role_id 不能为空");
    }
    let pack_sha = find_promoted_role_pack_sha(storage, rid)?;
    if require_promoted && pack_sha.is_none() {
        bail!(
            "岗位 '{rid}' 尚未通过考卷并晋升（fde_role_lifecycle 无 role_promoted 记录）；如需预演请显式开启 allow_unpromoted"
        );
    }
    let now = Utc::now().to_rfc3339();
    let employment = RoleEmployment {
        role_id: rid.to_string(),
        pack_sha256: pack_sha,
        assigned_at: now.clone(),
        switched_by: actor
            .map(|s| sanitize_text(s, 80))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "operator".to_string()),
        reason: reason
            .map(|s| sanitize_text(s, MAX_TEXT_BYTES))
            .unwrap_or_default(),
    };
    append_identity_event(
        storage,
        &profile.deid,
        EVENT_EMP_ROLE_SWITCHED,
        &now,
        json!({
            "deid": profile.deid,
            "employment": employment,
        }),
    )?;
    emit_employee_telemetry(
        storage,
        "switch_role",
        "switched",
        &profile.deid,
        &format!("role_id={rid}"),
    );
    require_employee(storage, &profile.deid)
}

/// 严格校验并执行生命周期 FSM 状态流转
pub fn transition_employee_lifecycle(
    storage: &Storage,
    id_or_alias: &str,
    target: EmployeeLifecycle,
    reason: Option<&str>,
    actor: Option<&str>,
    ticket: Option<&str>,
) -> Result<DigitalEmployeeProfile> {
    let profile = require_employee(storage, id_or_alias)?;
    if !profile.lifecycle.can_transition_to(target) {
        bail!(
            "非法生命周期流转: {} -> {} (deid={})",
            profile.lifecycle.as_str(),
            target.as_str(),
            profile.deid
        );
    }
    let now = Utc::now().to_rfc3339();
    let clean_reason = reason
        .map(|s| sanitize_text(s, MAX_TEXT_BYTES))
        .unwrap_or_default();
    let clean_actor = actor
        .map(|s| sanitize_text(s, 80))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "operator".to_string());
    let clean_ticket = ticket
        .map(|s| sanitize_text(s, 80))
        .filter(|s| !s.is_empty());

    append_identity_event(
        storage,
        &profile.deid,
        EVENT_EMP_LIFECYCLE_CHANGED,
        &now,
        json!({
            "deid": profile.deid,
            "from_state": profile.lifecycle.as_str(),
            "to_state": target.as_str(),
            "reason": clean_reason,
            "actor": clean_actor,
            "ticket": clean_ticket,
        }),
    )?;
    emit_employee_telemetry(
        storage,
        "lifecycle",
        target.as_str(),
        &profile.deid,
        &format!("{}->{}", profile.lifecycle.as_str(), target.as_str()),
    );
    require_employee(storage, &profile.deid)
}

/// 绑定历史 `agent_id` 别名（防撞去重）
pub fn bind_legacy_agent_id(
    storage: &Storage,
    id_or_alias: &str,
    legacy_agent_id: &str,
    actor: Option<&str>,
) -> Result<DigitalEmployeeProfile> {
    let profile = require_employee(storage, id_or_alias)?;
    let alias = sanitize_text(legacy_agent_id, 120);
    if alias.is_empty() {
        bail!("legacy_agent_id 不能为空");
    }
    let all = replay_all_profiles(storage)?;
    for other in all.values() {
        if other.deid == profile.deid {
            continue;
        }
        if other.deid.eq_ignore_ascii_case(&alias)
            || other.badge.eq_ignore_ascii_case(&alias)
            || other
                .legacy_agent_ids
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&alias))
        {
            bail!("别名 '{alias}' 已被数字员工 {} 占用", other.deid);
        }
    }
    if profile
        .legacy_agent_ids
        .iter()
        .any(|x| x.eq_ignore_ascii_case(&alias))
    {
        return Ok(profile);
    }
    let now = Utc::now().to_rfc3339();
    append_identity_event(
        storage,
        &profile.deid,
        EVENT_EMP_ALIAS_BOUND,
        &now,
        json!({
            "deid": profile.deid,
            "legacy_agent_id": alias,
            "actor": actor
                .map(|s| sanitize_text(s, 80))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "operator".to_string()),
        }),
    )?;
    emit_employee_telemetry(storage, "bind_alias", "bound", &profile.deid, &alias);
    require_employee(storage, &profile.deid)
}

/// 返回用于归集证据流的小写规范化匹配标识集合
pub fn employee_match_identifiers(profile: &DigitalEmployeeProfile) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    ids.insert(profile.deid.to_ascii_lowercase());
    ids.insert(profile.uid.to_ascii_lowercase());
    ids.insert(profile.badge.to_ascii_lowercase());
    for a in &profile.legacy_agent_ids {
        let t = a.trim().to_ascii_lowercase();
        if !t.is_empty() {
            ids.insert(t);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_binds_brain_switches_lifecycle_and_prevents_collisions() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let p = register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".into(),
                role_family: "pg-dba".into(),
                seq: None,
                badge: None,
                display_name: "DBA 值班一号".into(),
                owner: Some("lead@acme.example".into()),
                role_id: None,
                brain_ref: Some("claude-code:sonnet-4".into()),
                autonomy_tier: Some("L1_AUTONOMIC".into()),
                legacy_agent_ids: vec!["agt-old-01".into()],
            },
        )
        .expect("register");
        assert_eq!(p.deid, "deid:acme:pg-dba:001");
        assert_eq!(p.badge, "EMP-PGDBA-001");
        assert!(p.uid.starts_with("uid-") && p.uid.len() == 36);
        assert_eq!(p.ed25519_pubkey_hex.len(), 64);
        assert_eq!(p.lifecycle, EmployeeLifecycle::Probation);

        // 换脑保持 deid/uid 恒定
        let p2 = bind_employee_brain(
            &storage,
            "emp-pgdba-001",
            "antigravity:gemini-3",
            Some("模型升级"),
            Some("ops"),
        )
        .expect("bind_brain");
        assert_eq!(p2.deid, p.deid);
        assert_eq!(p2.uid, p.uid);
        assert_eq!(
            p2.current_brain.as_ref().map(|b| b.brain_ref.as_str()),
            Some("antigravity:gemini-3")
        );
        assert_eq!(p2.brain_history.len(), 2);
        assert!(p2
            .timeline_markers
            .iter()
            .any(|m| m.marker_type == "brain_changed"));

        // 通过旧别名解析
        let by_alias = require_employee(&storage, "agt-old-01").expect("by alias");
        assert_eq!(by_alias.deid, p.deid);

        // 重复工牌拒绝
        let dup_badge = register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".into(),
                role_family: "pg-dba".into(),
                badge: Some("EMP-PGDBA-001".into()),
                display_name: "重复工牌".into(),
                ..Default::default()
            },
        );
        assert!(dup_badge.is_err());

        // FSM 合法与非法流转
        let p3 = transition_employee_lifecycle(
            &storage,
            &p.deid,
            EmployeeLifecycle::Active,
            Some("转正"),
            Some("hr"),
            Some("TICKET-1"),
        )
        .expect("active");
        assert_eq!(p3.lifecycle, EmployeeLifecycle::Active);
        assert!(transition_employee_lifecycle(
            &storage,
            &p.deid,
            EmployeeLifecycle::Probation,
            None,
            None,
            None
        )
        .is_err());

        let p4 = transition_employee_lifecycle(
            &storage,
            &p.deid,
            EmployeeLifecycle::Retired,
            Some("下线"),
            Some("hr"),
            None,
        )
        .expect("retired");
        assert_eq!(p4.lifecycle, EmployeeLifecycle::Retired);
        assert!(bind_employee_brain(&storage, &p.deid, "cursor:gpt-5", None, None).is_err());
    }
}
