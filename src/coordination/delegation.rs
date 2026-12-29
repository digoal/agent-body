//! 跨 Agent 委托契约（RFC 30 REQ-4 / `#22 delegation_contract`）
//!
//! - 父 -> 子作用域严格单调收窄（`allowed_tools` 子集 + `allowed_paths` 前缀收窄 + TTL 受限）；
//! - 携带单调 `fencing_token`，过期或旧代次写入一律确定性拒绝；
//! - 复用 `kernel_event_log(stream="task_claim")` 与 `hook_telemetry(kind="delegation_contract")`，
//!   零新增 SQLite 表、零额外 LLM Token。

use std::collections::BTreeMap;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const DELEGATION_STREAM: &str = "task_claim";
pub const TELEMETRY_KIND_DELEGATION_CONTRACT: &str = "delegation_contract";
const MAX_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationStatus {
    Issued,
    Accepted,
    Completed,
    Revoked,
    Expired,
}

impl DelegationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Issued => "issued",
            Self::Accepted => "accepted",
            Self::Completed => "completed",
            Self::Revoked => "revoked",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationContract {
    pub contract_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_contract_id: Option<String>,
    pub parent_agent: String,
    pub child_agent: String,
    pub fencing_token: u64,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub acceptance_criteria: String,
    pub ttl_secs: u64,
    pub issued_at: i64,
    pub expires_at: i64,
    pub status: DelegationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegationIssueRequest {
    #[serde(default)]
    pub parent_contract_id: Option<String>,
    pub parent_agent: String,
    pub child_agent: String,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub acceptance_criteria: String,
    pub ttl_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationCheckDecision {
    Ok,
    StaleRejected,
    ScopeDenied,
    Expired,
}

impl DelegationCheckDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::StaleRejected => "stale_rejected",
            Self::ScopeDenied => "scope_denied",
            Self::Expired => "expired",
        }
    }
}

fn emit_delegation_telemetry(
    storage: &Storage,
    brain_client: &str,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_DELEGATION_CONTRACT.to_string(),
        brain_client: brain_client.to_string(),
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
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

fn append_delegation_event(
    storage: &Storage,
    contract_id: &str,
    event_type: &str,
    payload: serde_json::Value,
    now_epoch: i64,
) -> Result<()> {
    let occurred_at = DateTime::<Utc>::from_timestamp(now_epoch, 0)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();
    let payload_str = serde_json::to_string(&payload).context("编码委托事件失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("dlg-{}-{}", contract_id, Uuid::new_v4().simple()),
        stream: DELEGATION_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(contract_id.to_string()),
        occurred_at,
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(DELEGATION_STREAM, &record)
        .context("写入 delegation 事件流失败")
}

fn path_within(child: &str, parent: &str) -> bool {
    let c = child.trim().trim_end_matches('/');
    let p = parent.trim().trim_end_matches('/');
    if p.is_empty() || p == "*" {
        return true;
    }
    c == p || c.starts_with(&format!("{p}/"))
}

fn next_fencing_token(storage: &Storage) -> u64 {
    let max_seen = list_delegations(storage)
        .into_iter()
        .map(|c| c.fencing_token)
        .max()
        .unwrap_or(0);
    max_seen.saturating_add(1)
}

/// 签发委托契约（支持注入 `now_epoch` 便于确定性测试）。
pub fn issue_delegation_at(
    storage: &Storage,
    req: &DelegationIssueRequest,
    brain_client: &str,
    now_epoch: i64,
) -> Result<DelegationContract> {
    if req.parent_agent.trim().is_empty() || req.child_agent.trim().is_empty() {
        bail!("parent_agent 和 child_agent 不能为空");
    }
    let ttl = req.ttl_secs.max(1);
    let mut expires_at = now_epoch.saturating_add(ttl as i64);

    if let Some(ref pid) = req.parent_contract_id {
        let parent = get_delegation(storage, pid)
            .with_context(|| format!("父委托契约不存在: {pid}"))?;
        if parent.status == DelegationStatus::Revoked || parent.status == DelegationStatus::Expired {
            bail!("父委托契约已失效 ({})", parent.status.as_str());
        }
        if now_epoch >= parent.expires_at {
            bail!("父委托契约已过期");
        }
        if !parent.allowed_tools.is_empty() {
            for t in &req.allowed_tools {
                if !parent.allowed_tools.iter().any(|pt| pt == t || pt == "*") {
                    bail!("子委托工具 `{t}` 超出父委托 allowed_tools");
                }
            }
        }
        if !parent.allowed_paths.is_empty() {
            for p in &req.allowed_paths {
                if !parent.allowed_paths.iter().any(|pp| path_within(p, pp)) {
                    bail!("子委托路径 `{p}` 超出父委托 allowed_paths");
                }
            }
        }
        expires_at = expires_at.min(parent.expires_at);
    }

    let fencing_token = next_fencing_token(storage);
    let contract = DelegationContract {
        contract_id: format!("dlg-{}", Uuid::new_v4().simple()),
        parent_contract_id: req.parent_contract_id.clone(),
        parent_agent: req.parent_agent.trim().to_string(),
        child_agent: req.child_agent.trim().to_string(),
        fencing_token,
        allowed_tools: req.allowed_tools.clone(),
        allowed_paths: req.allowed_paths.clone(),
        acceptance_criteria: req.acceptance_criteria.trim().to_string(),
        ttl_secs: ttl,
        issued_at: now_epoch,
        expires_at,
        status: DelegationStatus::Issued,
        summary: None,
    };
    append_delegation_event(
        storage,
        &contract.contract_id,
        "delegation.issued",
        serde_json::to_value(&contract).context("序列化 DelegationContract 失败")?,
        now_epoch,
    )?;
    emit_delegation_telemetry(
        storage,
        brain_client,
        &contract.child_agent,
        "delegate_issue",
        "issued",
        &format!(
            "cid={} fence={} ttl={ttl}",
            contract.contract_id, contract.fencing_token
        ),
    );
    Ok(contract)
}

pub fn issue_delegation(
    storage: &Storage,
    req: &DelegationIssueRequest,
    brain_client: &str,
) -> Result<DelegationContract> {
    issue_delegation_at(storage, req, brain_client, Utc::now().timestamp())
}

/// 子 Agent 接受委托契约。
pub fn accept_delegation_at(
    storage: &Storage,
    contract_id: &str,
    child_agent: &str,
    brain_client: &str,
    now_epoch: i64,
) -> Result<DelegationContract> {
    let mut c = get_delegation(storage, contract_id)
        .with_context(|| format!("委托契约不存在: {contract_id}"))?;
    if c.child_agent != child_agent.trim() {
        bail!("child_agent 与委托契约不匹配");
    }
    if now_epoch >= c.expires_at {
        bail!("委托契约已过期");
    }
    if c.status != DelegationStatus::Issued {
        bail!("委托契约当前状态不可接受: {}", c.status.as_str());
    }
    c.status = DelegationStatus::Accepted;
    append_delegation_event(
        storage,
        contract_id,
        "delegation.accepted",
        serde_json::json!({ "contract_id": contract_id, "status": "accepted" }),
        now_epoch,
    )?;
    emit_delegation_telemetry(
        storage,
        brain_client,
        &c.child_agent,
        "delegate_accept",
        "accepted",
        &format!("cid={contract_id} fence={}", c.fencing_token),
    );
    Ok(c)
}

/// 校验某次子 Agent 工具/路径访问是否满足围栏令牌与作用域约束。
pub fn check_delegation_access_at(
    storage: &Storage,
    contract_id: &str,
    fencing_token: u64,
    tool: &str,
    path: Option<&str>,
    brain_client: &str,
    now_epoch: i64,
) -> DelegationCheckDecision {
    let Some(c) = get_delegation(storage, contract_id) else {
        emit_delegation_telemetry(
            storage,
            brain_client,
            tool,
            "fencing_check",
            "stale_rejected",
            &format!("missing contract={contract_id}"),
        );
        return DelegationCheckDecision::StaleRejected;
    };
    if c.status == DelegationStatus::Revoked
        || c.status == DelegationStatus::Expired
        || c.status == DelegationStatus::Completed
        || now_epoch >= c.expires_at
    {
        emit_delegation_telemetry(
            storage,
            brain_client,
            tool,
            "fencing_check",
            "stale_rejected",
            &format!("cid={contract_id} status={} expired={}", c.status.as_str(), now_epoch >= c.expires_at),
        );
        return if now_epoch >= c.expires_at {
            DelegationCheckDecision::Expired
        } else {
            DelegationCheckDecision::StaleRejected
        };
    }
    if fencing_token != c.fencing_token {
        emit_delegation_telemetry(
            storage,
            brain_client,
            tool,
            "fencing_check",
            "stale_rejected",
            &format!("cid={contract_id} got={fencing_token} expected={}", c.fencing_token),
        );
        return DelegationCheckDecision::StaleRejected;
    }
    if !c.allowed_tools.is_empty() && !c.allowed_tools.iter().any(|t| t == tool || t == "*") {
        emit_delegation_telemetry(
            storage,
            brain_client,
            tool,
            "scope_check",
            "scope_denied",
            &format!("cid={contract_id} tool={tool} not allowed"),
        );
        return DelegationCheckDecision::ScopeDenied;
    }
    if let Some(p) = path {
        if !c.allowed_paths.is_empty() && !c.allowed_paths.iter().any(|ap| path_within(p, ap)) {
            emit_delegation_telemetry(
                storage,
                brain_client,
                tool,
                "scope_check",
                "scope_denied",
                &format!("cid={contract_id} path={p} not allowed"),
            );
            return DelegationCheckDecision::ScopeDenied;
        }
    }
    emit_delegation_telemetry(
        storage,
        brain_client,
        tool,
        "fencing_check",
        "ok",
        &format!("cid={contract_id} fence={fencing_token}"),
    );
    DelegationCheckDecision::Ok
}

pub fn complete_delegation_at(
    storage: &Storage,
    contract_id: &str,
    summary: &str,
    brain_client: &str,
    now_epoch: i64,
) -> Result<DelegationContract> {
    let mut c = get_delegation(storage, contract_id)
        .with_context(|| format!("委托契约不存在: {contract_id}"))?;
    c.status = DelegationStatus::Completed;
    c.summary = Some(truncate_utf8_bytes(summary.trim(), MAX_DETAIL_BYTES));
    append_delegation_event(
        storage,
        contract_id,
        "delegation.completed",
        serde_json::json!({
            "contract_id": contract_id,
            "status": "completed",
            "summary": &c.summary,
        }),
        now_epoch,
    )?;
    emit_delegation_telemetry(
        storage,
        brain_client,
        &c.child_agent,
        "delegate_close",
        "completed",
        &format!("cid={contract_id}"),
    );
    Ok(c)
}

pub fn revoke_delegation_at(
    storage: &Storage,
    contract_id: &str,
    reason: &str,
    brain_client: &str,
    now_epoch: i64,
) -> Result<DelegationContract> {
    let mut c = get_delegation(storage, contract_id)
        .with_context(|| format!("委托契约不存在: {contract_id}"))?;
    c.status = DelegationStatus::Revoked;
    c.summary = Some(truncate_utf8_bytes(reason.trim(), MAX_DETAIL_BYTES));
    append_delegation_event(
        storage,
        contract_id,
        "delegation.revoked",
        serde_json::json!({
            "contract_id": contract_id,
            "status": "revoked",
            "summary": &c.summary,
        }),
        now_epoch,
    )?;
    emit_delegation_telemetry(
        storage,
        brain_client,
        &c.child_agent,
        "delegate_close",
        "expired",
        &format!("cid={contract_id} revoked"),
    );
    Ok(c)
}

/// 回收所有已超期但仍处于 `Issued`/`Accepted` 状态的委托契约。
pub fn reap_expired_delegations_at(
    storage: &Storage,
    brain_client: &str,
    now_epoch: i64,
) -> Result<Vec<String>> {
    let mut reaped = Vec::new();
    for c in list_delegations(storage) {
        if matches!(c.status, DelegationStatus::Issued | DelegationStatus::Accepted)
            && now_epoch >= c.expires_at
        {
            append_delegation_event(
                storage,
                &c.contract_id,
                "delegation.expired",
                serde_json::json!({ "contract_id": &c.contract_id, "status": "expired" }),
                now_epoch,
            )?;
            emit_delegation_telemetry(
                storage,
                brain_client,
                &c.child_agent,
                "delegate_close",
                "expired",
                &format!("cid={} ttl_reaped", c.contract_id),
            );
            reaped.push(c.contract_id);
        }
    }
    Ok(reaped)
}

pub fn list_delegations(storage: &Storage) -> Vec<DelegationContract> {
    let filter = EventQueryFilter {
        stream: Some(DELEGATION_STREAM.to_string()),
        limit: 1000,
        ..Default::default()
    };
    let events = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[Delegation][WARN] 查询委托契约事件流失败: {}", err);
            return Vec::new();
        }
    };
    let mut map: BTreeMap<String, DelegationContract> = BTreeMap::new();
    for ev in events.into_iter() {
        match ev.event_type.as_str() {
            "delegation.issued" => {
                if let Ok(c) = serde_json::from_value::<DelegationContract>(ev.payload) {
                    map.insert(c.contract_id.clone(), c);
                }
            }
            "delegation.accepted" | "delegation.completed" | "delegation.revoked" | "delegation.expired" => {
                if let (Some(id), Some(st)) = (
                    ev.payload.get("contract_id").and_then(|v| v.as_str()),
                    ev.payload.get("status").and_then(|v| v.as_str()),
                ) {
                    if let Some(c) = map.get_mut(id) {
                        c.status = match st {
                            "accepted" => DelegationStatus::Accepted,
                            "completed" => DelegationStatus::Completed,
                            "revoked" => DelegationStatus::Revoked,
                            "expired" => DelegationStatus::Expired,
                            _ => c.status,
                        };
                        if let Some(sum) = ev.payload.get("summary").and_then(|v| v.as_str()) {
                            c.summary = Some(sum.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    map.into_values().collect()
}

pub fn get_delegation(storage: &Storage, contract_id: &str) -> Option<DelegationContract> {
    list_delegations(storage)
        .into_iter()
        .find(|c| c.contract_id == contract_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegation_enforces_narrowing_fencing_and_ttl_reap() {
        let storage = Storage::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let t0 = 1_700_000_000;
        let parent = issue_delegation_at(
            &storage,
            &DelegationIssueRequest {
                parent_contract_id: None,
                parent_agent: "root".into(),
                child_agent: "worker-a".into(),
                allowed_tools: vec!["read_file".into(), "edit_file".into()],
                allowed_paths: vec!["src/".into()],
                acceptance_criteria: "tests green".into(),
                ttl_secs: 600,
            },
            "test",
            t0,
        )
        .unwrap_or_else(|e| panic!("{e}"));

        // 扩权必须被拒
        let bad = issue_delegation_at(
            &storage,
            &DelegationIssueRequest {
                parent_contract_id: Some(parent.contract_id.clone()),
                parent_agent: "worker-a".into(),
                child_agent: "worker-b".into(),
                allowed_tools: vec!["run_command".into()],
                allowed_paths: vec!["src/hooks".into()],
                acceptance_criteria: "".into(),
                ttl_secs: 100,
            },
            "test",
            t0 + 10,
        );
        assert!(bad.is_err());

        // 合法收窄成功且 TTL 受父契约约束
        let child = issue_delegation_at(
            &storage,
            &DelegationIssueRequest {
                parent_contract_id: Some(parent.contract_id.clone()),
                parent_agent: "worker-a".into(),
                child_agent: "worker-b".into(),
                allowed_tools: vec!["read_file".into()],
                allowed_paths: vec!["src/hooks".into()],
                acceptance_criteria: "review".into(),
                ttl_secs: 9999,
            },
            "test",
            t0 + 10,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(child.expires_at, parent.expires_at);
        assert!(child.fencing_token > parent.fencing_token);

        assert_eq!(
            check_delegation_access_at(&storage, &child.contract_id, child.fencing_token, "read_file", Some("src/hooks/a.rs"), "test", t0 + 20),
            DelegationCheckDecision::Ok
        );
        assert_eq!(
            check_delegation_access_at(&storage, &child.contract_id, child.fencing_token - 1, "read_file", Some("src/hooks/a.rs"), "test", t0 + 20),
            DelegationCheckDecision::StaleRejected
        );
        assert_eq!(
            check_delegation_access_at(&storage, &child.contract_id, child.fencing_token, "read_file", Some("docs/a.md"), "test", t0 + 20),
            DelegationCheckDecision::ScopeDenied
        );

        let reaped = reap_expired_delegations_at(&storage, "test", t0 + 700)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(reaped.len(), 2);
    }
}
