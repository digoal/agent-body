use std::sync::Arc;

use anyhow::{bail, Result};
use chrono::Utc;

use agent_body::body::approval::{
    decide_approval, list_pending_approvals, request_approval, ApprovalQueueInput,
    ApprovalRequestStatus,
};
use agent_body::config::Config;
use agent_body::coordination::delegation::{issue_delegation, DelegationIssueRequest};
use agent_body::coordination::task_claim::AtomicTaskClaimRegistry;
use agent_body::ecosystem::saga_lifecycle::{execute_registered_saga_compensation, list_sagas};
use agent_body::hooks::change_window::{evaluate_change_window_at, parse_freeze_windows_checked};
use agent_body::storage::Storage;

use crate::cli_args::BodyCommands;

pub(super) fn try_handle_body_enterprise(
    action: BodyCommands,
    cfg: &Config,
    storage: &Storage,
) -> Result<Option<BodyCommands>> {
    match action {
        BodyCommands::ApprovalRequest(args) => {
            let req = request_approval(
                storage.provider().as_ref(),
                &ApprovalQueueInput {
                    action: args.action,
                    target: args.target,
                    requested_by: args.requested_by,
                    reason: args.reason,
                    payload_sha256: args.payload_sha256,
                    ttl_secs: args.ttl_secs,
                },
            )?;
            print_value(&serde_json::to_value(req)?, args.json, "approval requested")?;
            Ok(None)
        }
        BodyCommands::ApprovalPending(args) => {
            let items = list_pending_approvals(storage.provider().as_ref());
            let val = serde_json::json!({ "count": items.len(), "requests": items });
            print_value(&val, args.json, "pending approvals")?;
            Ok(None)
        }
        BodyCommands::ApprovalDecide(args) => {
            let env_session = std::env::var("AGENT_BODY_SESSION_ID")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
            let env_agent_caller = std::env::var("AGENT_BODY_CALLER_KIND")
                .map(|v| v.trim().eq_ignore_ascii_case("agent"))
                .unwrap_or(false);
            if env_session || env_agent_caller {
                bail!(
                    "安全红线拦截：检测到 Agent 会话环境 (AGENT_BODY_SESSION_ID / AGENT_BODY_CALLER_KIND=agent)，禁止在 Agent 进程内执行审批裁决"
                );
            }
            let decision = parse_decision(&args.decision)?;
            let actor = args.decided_by.trim();
            if actor.is_empty() {
                bail!("--decided-by 不能为空（需显式指定裁决人标识）");
            }
            let req = decide_approval(
                storage.provider().as_ref(),
                &args.request_id,
                decision,
                actor,
                args.note.as_deref(),
            )?;
            print_value(&serde_json::to_value(req)?, args.json, "approval decided")?;
            Ok(None)
        }
        BodyCommands::ApprovalDispatch(args) => {
            let channel = ext_workforce_hr_adapter::im_gateway::GatewayChannel::parse(&args.channel)?;
            let summary = agent_body::web::im_gateway::build_approval_card_summary(
                storage.provider().as_ref(),
                &cfg.web.im_gateway,
                channel,
                &args.approval_id,
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            let rt = tokio::runtime::Runtime::new()?;
            let res = rt
                .block_on(agent_body::web::im_gateway::dispatch_approval_to_channel(
                    &cfg.web.im_gateway,
                    channel,
                    &summary,
                    args.webhook_url.as_deref(),
                ))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            print_value(&res, args.json, "approval dispatched")?;
            Ok(None)
        }
        BodyCommands::SagaList(args) => {
            let sagas = list_sagas(storage, args.session_id.as_deref());
            let val = serde_json::json!({ "count": sagas.len(), "sagas": sagas });
            print_value(&val, args.json, "sagas")?;
            Ok(None)
        }
        BodyCommands::SagaCompensate(args) => {
            let res = execute_registered_saga_compensation(storage, &args.saga_id, &args.client)?;
            print_value(&serde_json::to_value(res)?, args.json, "saga compensated")?;
            Ok(None)
        }
        BodyCommands::TaskRenew(args) => {
            let reg = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone()))?;
            let claim = reg.renew_with_ttl(
                &args.task_id,
                &args.agent_id,
                args.fencing_token,
                args.ttl_secs,
            )?;
            print_value(&serde_json::to_value(claim)?, args.json, "task renewed")?;
            Ok(None)
        }
        BodyCommands::TaskDelegate(args) => {
            let contract = issue_delegation(
                storage,
                &DelegationIssueRequest {
                    parent_contract_id: args.parent_contract_id,
                    parent_agent: args.parent_agent,
                    child_agent: args.child_agent,
                    allowed_tools: args.allowed_tools,
                    allowed_paths: args.allowed_paths,
                    acceptance_criteria: args.acceptance_criteria,
                    ttl_secs: args.ttl_secs,
                },
                "cli",
            )?;
            print_value(&serde_json::to_value(contract)?, args.json, "task delegated")?;
            Ok(None)
        }
        BodyCommands::ChangeWindowStatus(args) => {
            let specs = if args.windows.is_empty() {
                &cfg.runtime.change_freeze_windows
            } else {
                &args.windows
            };
            let (parsed, invalid) = parse_freeze_windows_checked(specs);
            let decision = if !invalid.is_empty() {
                serde_json::json!({
                    "action": "block",
                    "frozen": true,
                    "matched_window": invalid.first(),
                    "reason": format!("blocked (fail-closed): invalid change freeze window spec(s): {}", invalid.join(", ")),
                })
            } else {
                serde_json::to_value(evaluate_change_window_at(&parsed, Utc::now()))?
            };
            let val = serde_json::json!({
                "configured_windows": specs,
                "parsed_count": parsed.len(),
                "invalid_windows": invalid,
                "decision": decision,
            });
            print_value(&val, args.json, "change window status")?;
            if !invalid.is_empty() {
                bail!(
                    "检测到非法变更冻结窗口规则 (fail-closed): {}",
                    invalid.join(", ")
                );
            }
            Ok(None)
        }
        other => Ok(Some(other)),
    }
}

fn parse_decision(raw: &str) -> Result<ApprovalRequestStatus> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "approved" | "approve" => Ok(ApprovalRequestStatus::Approved),
        "rejected" | "reject" => Ok(ApprovalRequestStatus::Rejected),
        "revoked" | "revoke" => Ok(ApprovalRequestStatus::Revoked),
        other => bail!("无效审批裁决: {other}（仅支持 approved|rejected|revoked）"),
    }
}

fn print_value(val: &serde_json::Value, json: bool, label: &str) -> Result<()> {
    let pretty = serde_json::to_string_pretty(val)?;
    if json {
        println!("{pretty}");
    } else {
        println!("[agent-body] {label}:\n{pretty}");
    }
    Ok(())
}
