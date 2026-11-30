//! Phase 98: 机制级随机化闸门（Hook 热路径接线）
//!
//! 把「决策类机制」的随机化裁决接进 hook bridge：延迟臂在 `deliver_at` 前
//! **搁置**该机制（但仍记录本可节省的字节 → 本体反事实估算），
//! 立即臂与未参与实验的会话行为与关闭实验时完全一致。

use serde_json::Value;

use crate::config::Config;
use crate::hooks::mech_experiment::{gate, record_intervention, Gate, Mechanism};
use crate::hooks::read_ledger::ReadLedgerDecision;
use crate::hooks::token_audit::ESTIMATED_BYTES_PER_LINE;
use crate::hooks::token_guard::TokenGuardDecision;

/// Phase 98: 机制级随机化闸门——按会话分组决定机制本次是否生效
///
/// 延迟臂在 `deliver_at` 前**搁置**该机制（但仍记录本可节省的字节 → 反事实估算）；
/// 立即臂与未参与实验的会话行为与关闭实验时完全一致。
pub fn apply_gate(
    payload: &Value,
    decision: TokenGuardDecision,
    cfg: &Config,
) -> TokenGuardDecision {
    let (mech, saved, target, kind) = match &decision {
        TokenGuardDecision::Pass => return decision,
        TokenGuardDecision::Deny {
            mechanism,
            estimated_saved_bytes,
            target,
            ..
        } => (
            *mechanism,
            *estimated_saved_bytes,
            target.clone(),
            "deny",
        ),
        TokenGuardDecision::Overwrite {
            mechanism,
            estimated_saved_bytes,
            target,
            ..
        } => (
            *mechanism,
            *estimated_saved_bytes,
            target.clone(),
            "overwrite",
        ),
    };
    let Some(mechanism) = Mechanism::parse(mech) else {
        return decision;
    };
    let conv_id = payload
        .get("conversationId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if conv_id.trim().is_empty() {
        return decision;
    }
    let agent_id = crate::hooks::bridge_clients::payload_agent_identity(payload).agent_id;
    let now = chrono::Utc::now().timestamp();
    match gate(conv_id, &agent_id, mechanism, cfg, now) {
        Gate::NotInExperiment => decision,
        Gate::Deferred { .. } => {
            record_intervention(
                conv_id,
                &agent_id,
                mechanism,
                kind,
                saved,
                false,
                &target,
                now,
            );
            TokenGuardDecision::Pass
        }
        Gate::Active => {
            record_intervention(
                conv_id,
                &agent_id,
                mechanism,
                kind,
                saved,
                true,
                &target,
                now,
            );
            decision
        }
    }
}

/// Phase 98: 读账本机制的随机化闸门
///
/// 读账本的产物是「重复读 / 重叠盲翻页拦截」，同样属决策类机制——
/// 延迟臂搁置拦截，但账本照常记账（状态必须与真实发生的事实一致）。
pub fn apply_ledger_gate(
    payload: &Value,
    decision: ReadLedgerDecision,
    cfg: &Config,
) -> ReadLedgerDecision {
    let (saved_lines, kind, target) = match &decision {
        ReadLedgerDecision::DenyDuplicate { saved_lines, .. } => {
            (*saved_lines, "deny", String::new())
        }
        ReadLedgerDecision::TrimOverlap { saved_lines, .. } => {
            (*saved_lines, "trim", String::new())
        }
        _ => return decision,
    };
    let conv_id = payload
        .get("conversationId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if conv_id.trim().is_empty() {
        return decision;
    }
    let agent_id = crate::hooks::bridge_clients::payload_agent_identity(payload).agent_id;
    let now = chrono::Utc::now().timestamp();
    match gate(
        conv_id,
        &agent_id,
        Mechanism::ReadLedger,
        cfg,
        now,
    ) {
        Gate::NotInExperiment => decision,
        Gate::Deferred { .. } => {
            record_intervention(
                conv_id,
                &agent_id,
                Mechanism::ReadLedger,
                kind,
                saved_lines as u64 * ESTIMATED_BYTES_PER_LINE,
                false,
                &target,
                now,
            );
            ReadLedgerDecision::Pass
        }
        Gate::Active => {
            record_intervention(
                conv_id,
                &agent_id,
                Mechanism::ReadLedger,
                kind,
                saved_lines as u64 * ESTIMATED_BYTES_PER_LINE,
                true,
                &target,
                now,
            );
            decision
        }
    }
}
