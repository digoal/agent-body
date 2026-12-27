use std::sync::Arc;

use anyhow::{bail, Result};
use agent_body::config::Config;
use agent_body::coordination::task_claim::AtomicTaskClaimRegistry;
use agent_body::storage::Storage;
use crate::cli_args::BodyCommands;

pub(super) fn try_handle_body_guardrails(
    action: BodyCommands,
    cfg: &Config,
    storage: &Storage,
) -> Result<Option<BodyCommands>> {
    match action {
        BodyCommands::UndoList {
            session_id,
            path,
            limit,
            json,
        } => {
            let res = agent_body::hooks::undo_checkpoint::list_snapshots(
                cfg,
                session_id.as_deref(),
                path.as_deref(),
                limit,
            )?;
            print_value(&res, json, "undo snapshots")?;
            Ok(None)
        }
        BodyCommands::UndoRollback {
            snapshot_id,
            group_id,
            dry_run,
            apply,
            json,
        } => {
            let eff_dry_run = if apply { false } else { dry_run };
            let res = if let Some(gid) = group_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                agent_body::hooks::undo_checkpoint::rollback_group(cfg, gid, eff_dry_run)?
            } else if let Some(sid) = snapshot_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                agent_body::hooks::undo_checkpoint::rollback_snapshot(cfg, sid, eff_dry_run)?
            } else {
                bail!("undo-rollback 必须提供 --snapshot-id 或 --group-id");
            };
            print_value(&res, json, "undo rollback")?;
            Ok(None)
        }
        BodyCommands::PreflightEdit {
            path,
            session_id,
            limit,
            json,
        } => {
            let cwd = std::env::current_dir()
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            let res = agent_body::hooks::preflight_edit::run_preflight_edit(
                cfg,
                storage,
                &path,
                cwd.as_deref(),
                session_id.as_deref(),
                limit,
            )?;
            print_value(&res, json, "preflight edit")?;
            Ok(None)
        }
        BodyCommands::TaintStatus { session_id, json } => {
            let res = agent_body::hooks::session_taint::inspect_taint_status(
                cfg,
                session_id.as_deref(),
            )?;
            print_value(&res, json, "taint status")?;
            Ok(None)
        }
        BodyCommands::TaintClear { session_id, json } => {
            let res = agent_body::hooks::session_taint::clear_session_taint(cfg, &session_id)?;
            print_value(&serde_json::to_value(res)?, json, "taint clear")?;
            Ok(None)
        }
        BodyCommands::TaskClaim {
            task_id,
            agent_id,
            fencing_token,
            json,
        } => {
            let reg = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone()))?;
            let claim = reg.claim(&task_id, &agent_id, fencing_token)?;
            print_value(&serde_json::to_value(claim)?, json, "task claimed")?;
            Ok(None)
        }
        BodyCommands::TaskRelease {
            task_id,
            agent_id,
            fencing_token,
            json,
        } => {
            let reg = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone()))?;
            let released = reg.release(&task_id, &agent_id, fencing_token)?;
            print_value(&serde_json::to_value(released)?, json, "task released")?;
            Ok(None)
        }
        BodyCommands::TaskList { json } => {
            let reg = AtomicTaskClaimRegistry::open_persistent(Arc::new(storage.clone()))?;
            let active = reg.list_active();
            let val = serde_json::json!({ "count": active.len(), "tasks": active });
            print_value(&val, json, "active tasks")?;
            Ok(None)
        }
        other => Ok(Some(other)),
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
