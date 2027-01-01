//! Saga / Savepoint LIFO 生命周期管理（RFC 30 REQ-3 / `#21 saga_lifecycle`）
//!
//! 从 `src/ecosystem/gene_pack_tx.rs` 拆分而来，保持单文件精简 (`< 500L` prod)。
//! - 复用 `kernel_event_log(stream="reality_saga")` 持久化状态机（零新增 SQLite 表）；
//! - 严格按 LIFO 逆序执行补偿并记录每步补偿结果；
//! - 零 Token 遥测复用 `kernel_event_log(stream="hook_telemetry", kind="saga_lifecycle")`。

use std::collections::BTreeMap;

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const REALITY_SAGA_STREAM: &str = "reality_saga";
pub const TELEMETRY_KIND_SAGA_LIFECYCLE: &str = "saga_lifecycle";
const MAX_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealitySagaPlan {
    pub saga_id: String,
    pub session_id: String,
    pub pack_id: String,
    pub rule_id: String,
    pub compensator_id: String,
    pub upstream: String,
    pub forward_tool: String,
    pub inverse_tool: String,
    pub inverse_command: String,
    pub extracted_params: BTreeMap<String, String>,
    pub max_window_secs: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SagaState {
    Opened,
    Committed,
    Compensating,
    Compensated,
    Aborted,
    Failed,
}

impl SagaState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Opened => "opened",
            Self::Committed => "committed",
            Self::Compensating => "compensating",
            Self::Compensated => "compensated",
            Self::Aborted => "aborted",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SagaStepStatus {
    Recorded,
    Compensated,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SagaStep {
    pub step_id: String,
    pub name: String,
    pub compensator: String,
    #[serde(default)]
    pub undo_command: Vec<String>,
    pub status: SagaStepStatus,
    pub recorded_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compensated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SagaRecord {
    pub saga_id: String,
    pub session_id: String,
    pub label: String,
    pub state: SagaState,
    #[serde(default)]
    pub steps: Vec<SagaStep>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SagaCompensationResult {
    pub saga_id: String,
    pub final_state: SagaState,
    /// 按严格 LIFO 逆序执行的步骤 ID 列表
    pub compensated_order: Vec<String>,
    pub failed_steps: Vec<String>,
}

pub fn emit_saga_telemetry(
    storage: &Storage,
    brain_client: &str,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_SAGA_LIFECYCLE.to_string(),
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

/// 持久化 RFC 27 `RealitySagaPlan`（并同步发射 `saga_begin` 遥测）。
pub fn persist_saga_plan(storage: &Storage, plan: &RealitySagaPlan) -> Result<()> {
    let payload = serde_json::to_value(plan).context("序列化 RealitySagaPlan 失败")?;
    let payload_str = serde_json::to_string(&payload).context("编码 RealitySagaPlan 失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: plan.saga_id.clone(),
        stream: REALITY_SAGA_STREAM.to_string(),
        event_type: "reality.r2.saga_registered".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(plan.session_id.clone()),
        occurred_at: plan.created_at.clone(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(REALITY_SAGA_STREAM, &record)
        .context("写入 reality_saga 事件流失败")?;
    emit_saga_telemetry(
        storage,
        "reality_tx",
        &plan.forward_tool,
        "saga_begin",
        "opened",
        &format!("saga={} pack={} rule={}", plan.saga_id, plan.pack_id, plan.rule_id),
    );
    Ok(())
}

/// 查询指定会话已持久化的 `R2` Saga 补偿计划列表。
pub fn list_saga_plans(storage: &Storage, session_id: Option<&str>) -> Vec<RealitySagaPlan> {
    let filter = EventQueryFilter {
        stream: Some(REALITY_SAGA_STREAM.to_string()),
        limit: 200,
        ..Default::default()
    };
    let events = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[RealitySaga][WARN] 查询 Saga 补偿流失败: {}", err);
            return Vec::new();
        }
    };
    events
        .into_iter()
        .filter_map(|ev| serde_json::from_value::<RealitySagaPlan>(ev.payload).ok())
        .filter(|plan| session_id.is_none_or(|sid| plan.session_id == sid.trim()))
        .collect()
}

fn append_saga_event(
    storage: &Storage,
    saga_id: &str,
    session_id: &str,
    event_type: &str,
    payload: serde_json::Value,
    occurred_at: &str,
) -> Result<()> {
    let payload_str = serde_json::to_string(&payload).context("编码 Saga 事件失败")?;
    let record = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("sg-{}-{}", saga_id, Uuid::new_v4().simple()),
        stream: REALITY_SAGA_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(session_id.to_string()),
        occurred_at: occurred_at.to_string(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(REALITY_SAGA_STREAM, &record)
        .context("写入 Saga 生命周期事件失败")
}

/// 开启一个新 Saga。
pub fn begin_saga(
    storage: &Storage,
    session_id: &str,
    label: &str,
    brain_client: &str,
) -> Result<SagaRecord> {
    let now = Utc::now().to_rfc3339();
    let rec = SagaRecord {
        saga_id: format!("saga-{}", Uuid::new_v4().simple()),
        session_id: session_id.trim().to_string(),
        label: label.trim().to_string(),
        state: SagaState::Opened,
        steps: Vec::new(),
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    append_saga_event(
        storage,
        &rec.saga_id,
        &rec.session_id,
        "saga.lifecycle.opened",
        serde_json::to_value(&rec).context("序列化 SagaRecord 失败")?,
        &now,
    )?;
    emit_saga_telemetry(
        storage,
        brain_client,
        &rec.label,
        "saga_begin",
        "opened",
        &format!("saga={}", rec.saga_id),
    );
    Ok(rec)
}

/// 为指定 Saga 追加一个 Savepoint 步骤。
pub fn record_savepoint(
    storage: &Storage,
    saga_id: &str,
    session_id: &str,
    name: &str,
    compensator: &str,
    undo_command: Vec<String>,
    brain_client: &str,
) -> Result<SagaStep> {
    let now = Utc::now().to_rfc3339();
    let step = SagaStep {
        step_id: format!("sp-{}", Uuid::new_v4().simple()),
        name: name.trim().to_string(),
        compensator: compensator.trim().to_string(),
        undo_command,
        status: SagaStepStatus::Recorded,
        recorded_at: now.clone(),
        compensated_at: None,
        error: None,
    };
    let payload = serde_json::json!({
        "saga_id": saga_id,
        "step": &step,
    });
    append_saga_event(
        storage,
        saga_id,
        session_id,
        "saga.lifecycle.savepoint",
        payload,
        &now,
    )?;
    emit_saga_telemetry(
        storage,
        brain_client,
        &step.name,
        "savepoint_push",
        "recorded",
        &format!("saga={saga_id} step={}", step.step_id),
    );
    Ok(step)
}

/// 提交 Saga（标记为 `Committed`）。
pub fn commit_saga(
    storage: &Storage,
    saga_id: &str,
    session_id: &str,
    brain_client: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    append_saga_event(
        storage,
        saga_id,
        session_id,
        "saga.lifecycle.committed",
        serde_json::json!({ "saga_id": saga_id, "state": "committed", "updated_at": &now }),
        &now,
    )?;
    emit_saga_telemetry(
        storage,
        brain_client,
        saga_id,
        "saga_commit",
        "committed",
        &format!("saga={saga_id}"),
    );
    Ok(())
}

/// 校验并执行已注册单步 Saga 补偿器（内置快照回滚器或受 shell_guard 校验的直调命令）。
fn run_registered_step_compensator(step: &SagaStep) -> Result<()> {
    let comp = step.compensator.trim();
    if let Some(snap_id) = comp
        .strip_prefix("undo_checkpoint:")
        .or_else(|| comp.strip_prefix("snapshot:"))
    {
        let snap_id = snap_id.trim();
        if snap_id.is_empty() {
            anyhow::bail!(
                "Saga 步骤 `{}` 的内置快照补偿器 `{}` 缺少 snapshot_id",
                step.step_id,
                step.compensator
            );
        }
        let cfg = crate::config::Config::load_effective_or_default();
        crate::hooks::undo_checkpoint::rollback_snapshot(&cfg, snap_id, false)
            .with_context(|| format!("回滚快照 `{snap_id}` 失败"))?;
        return Ok(());
    }

    if !step.undo_command.is_empty() {
        let program = step.undo_command[0].trim();
        if program.is_empty() {
            anyhow::bail!(
                "Saga 步骤 `{}` 的 undo_command[0] 为空，拒绝执行",
                step.step_id
            );
        }
        let joined = step.undo_command.join(" ");
        let analysis = crate::hooks::shell_guard::analyze_shell_command(&joined, None);
        if analysis.requires_guard() {
            let reason = analysis
                .destructive_reason
                .map(str::to_string)
                .or_else(|| {
                    analysis
                        .critical_path_hits
                        .first()
                        .map(|(p, r)| format!("critical_path:{p}:{r}"))
                })
                .or_else(|| analysis.has_opaque_write.then(|| "opaque_write".to_string()))
                .or_else(|| analysis.listen_port.map(|p| format!("listen_port:{p}")))
                .or_else(|| {
                    (!analysis.write_targets.is_empty())
                        .then(|| format!("write_targets:{}", analysis.write_targets.join(",")))
                })
                .unwrap_or_else(|| "guarded".to_string());
            anyhow::bail!(
                "Saga 步骤 `{}` 的 undo_command 被 shell_guard 拦截（{reason}）",
                step.step_id
            );
        }
        let out = std::process::Command::new(program)
            .args(&step.undo_command[1..])
            .output()
            .with_context(|| format!("执行 Saga 补偿命令 `{program}` 失败"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            anyhow::bail!(
                "Saga 步骤 `{}` 补偿命令 `{program}` 退出异常 (status={}): {}",
                step.step_id,
                out.status,
                truncate_utf8_bytes(stderr.trim(), MAX_DETAIL_BYTES)
            );
        }
        return Ok(());
    }

    anyhow::bail!(
        "Saga 步骤 `{}` (compensator=`{}`) 未绑定可执行 undo_command 或内置快照回滚器，拒绝伪造成功补偿",
        step.step_id,
        step.compensator
    )
}

/// 按严格 LIFO 逆序执行已注册的 Saga 补偿动作（Fail-Closed）。
/// 任何未绑定可执行补偿器或执行失败的步骤都会被标为 `Failed`，Saga 整体标为 `Aborted`，
/// 遥测发射 `compensate_step`/`failed` 与 `saga_close`/`aborted`，并返回 `Err`。
pub fn execute_registered_saga_compensation(
    storage: &Storage,
    saga_id: &str,
    client: &str,
) -> Result<SagaRecord> {
    let res = execute_saga_compensation(storage, saga_id, client, run_registered_step_compensator)?;
    if !res.failed_steps.is_empty() || res.final_state != SagaState::Compensated {
        anyhow::bail!(
            "Saga `{}` 补偿失败（状态已标记为 {}，失败步骤={}）",
            saga_id,
            res.final_state.as_str(),
            res.failed_steps.join(", ")
        );
    }
    get_saga(storage, saga_id)
        .with_context(|| format!("补偿完成后未能读取 Saga 记录: {saga_id}"))
}

/// 按严格 LIFO 逆序执行指定 Saga 的所有已记录 Savepoint 补偿回调。
pub fn execute_saga_compensation<F>(
    storage: &Storage,
    saga_id: &str,
    brain_client: &str,
    mut run_compensator: F,
) -> Result<SagaCompensationResult>
where
    F: FnMut(&SagaStep) -> Result<()>,
{
    let saga = get_saga(storage, saga_id)
        .with_context(|| format!("未找到 Saga: {saga_id}"))?;
    let mut compensated_order = Vec::new();
    let mut failed_steps = Vec::new();

    // 严格 LIFO：从最后一个已登记步骤逆序遍历
    for step in saga.steps.iter().rev() {
        if step.status == SagaStepStatus::Compensated {
            continue;
        }
        let now = Utc::now().to_rfc3339();
        match run_compensator(step) {
            Ok(()) => {
                compensated_order.push(step.step_id.clone());
                append_saga_event(
                    storage,
                    saga_id,
                    &saga.session_id,
                    "saga.lifecycle.compensated_step",
                    serde_json::json!({
                        "saga_id": saga_id,
                        "step_id": &step.step_id,
                        "status": "compensated",
                        "compensated_at": &now,
                    }),
                    &now,
                )?;
                emit_saga_telemetry(
                    storage,
                    brain_client,
                    &step.name,
                    "compensate_step",
                    "ok",
                    &format!("saga={saga_id} step={}", step.step_id),
                );
            }
            Err(err) => {
                failed_steps.push(step.step_id.clone());
                let err_msg = truncate_utf8_bytes(&err.to_string(), 160);
                append_saga_event(
                    storage,
                    saga_id,
                    &saga.session_id,
                    "saga.lifecycle.compensated_step",
                    serde_json::json!({
                        "saga_id": saga_id,
                        "step_id": &step.step_id,
                        "status": "failed",
                        "error": &err_msg,
                    }),
                    &now,
                )?;
                emit_saga_telemetry(
                    storage,
                    brain_client,
                    &step.name,
                    "compensate_step",
                    "failed",
                    &format!("saga={saga_id} step={} err={err_msg}", step.step_id),
                );
            }
        }
    }

    let final_state = if failed_steps.is_empty() {
        SagaState::Compensated
    } else {
        SagaState::Aborted
    };
    let now = Utc::now().to_rfc3339();
    append_saga_event(
        storage,
        saga_id,
        &saga.session_id,
        "saga.lifecycle.closed",
        serde_json::json!({
            "saga_id": saga_id,
            "state": final_state.as_str(),
            "updated_at": &now,
        }),
        &now,
    )?;
    emit_saga_telemetry(
        storage,
        brain_client,
        saga_id,
        "saga_close",
        final_state.as_str(),
        &format!(
            "saga={saga_id} ok={} failed={}",
            compensated_order.len(),
            failed_steps.len()
        ),
    );
    Ok(SagaCompensationResult {
        saga_id: saga_id.to_string(),
        final_state,
        compensated_order,
        failed_steps,
    })
}

/// 从 `reality_saga` 事件流折叠重建所有 Saga 状态列表。
pub fn list_sagas(storage: &Storage, session_id: Option<&str>) -> Vec<SagaRecord> {
    let filter = EventQueryFilter {
        stream: Some(REALITY_SAGA_STREAM.to_string()),
        limit: 1000,
        ..Default::default()
    };
    let events = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[RealitySaga][WARN] 查询 Saga 事件流失败: {}", err);
            return Vec::new();
        }
    };
    let mut map: BTreeMap<String, SagaRecord> = BTreeMap::new();
    for ev in events.into_iter() {
        match ev.event_type.as_str() {
            "saga.lifecycle.opened" => {
                if let Ok(rec) = serde_json::from_value::<SagaRecord>(ev.payload) {
                    map.insert(rec.saga_id.clone(), rec);
                }
            }
            "saga.lifecycle.savepoint" => {
                if let (Some(id), Some(step_val)) = (
                    ev.payload.get("saga_id").and_then(|v| v.as_str()),
                    ev.payload.get("step"),
                ) {
                    if let (Some(rec), Ok(step)) =
                        (map.get_mut(id), serde_json::from_value::<SagaStep>(step_val.clone()))
                    {
                        rec.steps.push(step);
                        rec.updated_at = ev.occurred_at;
                    }
                }
            }
            "saga.lifecycle.committed" => {
                if let Some(id) = ev.payload.get("saga_id").and_then(|v| v.as_str()) {
                    if let Some(rec) = map.get_mut(id) {
                        rec.state = SagaState::Committed;
                        rec.updated_at = ev.occurred_at;
                    }
                }
            }
            "saga.lifecycle.compensated_step" => {
                if let (Some(id), Some(step_id), Some(status)) = (
                    ev.payload.get("saga_id").and_then(|v| v.as_str()),
                    ev.payload.get("step_id").and_then(|v| v.as_str()),
                    ev.payload.get("status").and_then(|v| v.as_str()),
                ) {
                    if let Some(rec) = map.get_mut(id) {
                        if let Some(step) = rec.steps.iter_mut().find(|s| s.step_id == step_id) {
                            if status == "compensated" {
                                step.status = SagaStepStatus::Compensated;
                                step.compensated_at = Some(ev.occurred_at.clone());
                            } else if status == "failed" {
                                step.status = SagaStepStatus::Failed;
                                step.error = ev
                                    .payload
                                    .get("error")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string);
                            }
                        }
                        rec.updated_at = ev.occurred_at;
                    }
                }
            }
            "saga.lifecycle.closed" => {
                if let (Some(id), Some(st)) = (
                    ev.payload.get("saga_id").and_then(|v| v.as_str()),
                    ev.payload.get("state").and_then(|v| v.as_str()),
                ) {
                    if let Some(rec) = map.get_mut(id) {
                        rec.state = match st {
                            "compensated" => SagaState::Compensated,
                            "aborted" => SagaState::Aborted,
                            "failed" => SagaState::Failed,
                            "committed" => SagaState::Committed,
                            _ => rec.state,
                        };
                        rec.updated_at = ev.occurred_at;
                    }
                }
            }
            _ => {}
        }
    }
    map.into_values()
        .filter(|s| session_id.is_none_or(|sid| s.session_id == sid.trim()))
        .collect()
}

pub fn get_saga(storage: &Storage, saga_id: &str) -> Option<SagaRecord> {
    list_sagas(storage, None)
        .into_iter()
        .find(|s| s.saga_id == saga_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saga_compensation_executes_in_strict_lifo_order() {
        let storage = Storage::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let saga = begin_saga(&storage, "s-lifo", "deploy-batch", "test")
            .unwrap_or_else(|e| panic!("{e}"));
        let sp1 = record_savepoint(&storage, &saga.saga_id, "s-lifo", "step-1", "undo-1", vec![], "test")
            .unwrap_or_else(|e| panic!("{e}"));
        let sp2 = record_savepoint(&storage, &saga.saga_id, "s-lifo", "step-2", "undo-2", vec![], "test")
            .unwrap_or_else(|e| panic!("{e}"));
        let sp3 = record_savepoint(&storage, &saga.saga_id, "s-lifo", "step-3", "undo-3", vec![], "test")
            .unwrap_or_else(|e| panic!("{e}"));

        let mut seen = Vec::new();
        let res = execute_saga_compensation(&storage, &saga.saga_id, "test", |step| {
            seen.push(step.name.clone());
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{e}"));

        assert_eq!(seen, vec!["step-3", "step-2", "step-1"]);
        assert_eq!(res.compensated_order, vec![sp3.step_id, sp2.step_id, sp1.step_id]);
        assert_eq!(res.final_state, SagaState::Compensated);
        let reloaded = get_saga(&storage, &saga.saga_id).unwrap_or_else(|| panic!("missing saga"));
        assert_eq!(reloaded.state, SagaState::Compensated);
    }

    #[test]
    fn saga_compensation_failure_marks_aborted() {
        let storage = Storage::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let saga = begin_saga(&storage, "s-fail", "tx", "test")
            .unwrap_or_else(|e| panic!("{e}"));
        record_savepoint(&storage, &saga.saga_id, "s-fail", "a", "undo-a", vec![], "test")
            .unwrap_or_else(|e| panic!("{e}"));
        record_savepoint(&storage, &saga.saga_id, "s-fail", "b", "undo-b", vec![], "test")
            .unwrap_or_else(|e| panic!("{e}"));

        let res = execute_saga_compensation(&storage, &saga.saga_id, "test", |step| {
            if step.name == "b" {
                anyhow::bail!("rollback failed");
            }
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(res.final_state, SagaState::Aborted);
        assert_eq!(res.failed_steps.len(), 1);
    }
}
