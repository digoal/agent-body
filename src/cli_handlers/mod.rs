pub mod asset_links;
pub mod core;
pub mod fact_manual;
pub mod governance;
pub mod init;
pub mod memory_core;
pub mod memory_governance;
pub mod memory_override;
pub mod ops;
pub mod ops_storage;
pub mod projections;

use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::*;

fn enforce_cli_policy(
    cmd: &Commands,
    policy: &agent_body::body::PolicyConfig,
) -> Result<()> {
    let (action, target, dry_run) = match cmd {
        Commands::Coordination { action: CoordinationCommands::Release { force: true, lock_id, lock_id_pos, resource_id, .. } } => {
            ("lock_force_release", lock_id.clone().or_else(|| lock_id_pos.clone()).or_else(|| resource_id.clone()), false)
        }
        Commands::Mesh { action: MeshCommands::TransferSend { file, .. } } => {
            ("mesh_transfer_send", Some(file.clone()), false)
        }
        Commands::Mesh { action: MeshCommands::TransferAccept { dest_dir, .. } } => {
            ("mesh_transfer_accept", Some(dest_dir.clone()), false)
        }
        Commands::Links { action: LinksCommands::Repair { apply: true } } => {
            ("link_repair_apply", None, false)
        }
        Commands::Gc { apply: true, tmp_dir, .. } => {
            ("env_gc", tmp_dir.as_ref().map(|path| path.to_string_lossy().to_string()), false)
        }
        Commands::Body { action: BodyCommands::PerfDelete { id, .. } } => {
            ("perf_delete", Some(id.clone()), false)
        }
        // Note: `body runtime-mode` via direct human CLI is an operator emergency bypass
        // (documented in 07-troubleshooting.md) and must work without `[policy].allowed_actions`.
        // MCP `body_state(action="runtime_mode")` remains L2 fail-closed in `PolicyDecisionPoint`.
        _ => return Ok(()),
    };
    let pdp = agent_body::body::PolicyDecisionPoint::from_config(policy)?;
    let decision = pdp.evaluate(&agent_body::body::PolicyRequest {
        action: action.to_string(),
        target,
        dry_run,
        confirmed: true,
    });
    if !decision.allowed {
        anyhow::bail!("policy decision denied for '{}': {}", action, decision.reason);
    }
    Ok(())
}

pub fn dispatch(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    enforce_cli_policy(&cmd, &cfg.policy)?;
    match &cmd {
        Commands::Status
        | Commands::Tui { .. }
        | Commands::Brief { .. }
        | Commands::Place { .. }
        | Commands::Env { .. }
        | Commands::Memory { .. }
        | Commands::Mcp { .. }
        | Commands::Daemon
        | Commands::Changes { .. }
        | Commands::Close { .. }
        | Commands::Gc { .. }
        | Commands::Fact { .. } => core::handle_core(cmd, cfg, storage),
        Commands::Asset { .. }
        | Commands::Links { .. } => asset_links::handle_asset_links(cmd, cfg, storage),
        Commands::Storage { .. }
        | Commands::Init { .. }
        | Commands::Uninstall { .. }
        | Commands::Shim { .. }
        | Commands::Coordination { .. }
        | Commands::Preflight { .. }
        | Commands::Web { .. }
        | Commands::Hooks { .. }
        | Commands::Distill { .. }
        | Commands::Analytics { .. }
        | Commands::McpCatalog { .. }
        | Commands::Skill { .. }
        | Commands::Service { .. }
        | Commands::Mesh { .. }
        | Commands::Platform { .. }
        | Commands::Demo { .. } => ops::handle_ops(cmd, cfg, storage),
        Commands::Bench { .. }
        | Commands::Feedback { .. }
        | Commands::Audit { .. }
        | Commands::Body { .. } => governance::handle_governance(cmd, cfg, storage),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_policy_denies_high_risk_actions() {
        let commands = [
            Commands::Coordination { action: CoordinationCommands::Release {
                force: true,
                lock_id: None,
                lock_id_pos: None,
                resource_type: None,
                resource_id: Some("lock-1".to_string()),
                holder_agent: None,
            } },
            Commands::Mesh { action: MeshCommands::TransferSend {
                peer: "peer-1".to_string(),
                file: "/tmp/secret.txt".to_string(),
                from_agent: "agent-1".to_string(),
            } },
            Commands::Links { action: LinksCommands::Repair { apply: true } },
        ];
        for command in commands {
            assert!(enforce_cli_policy(&command, &Default::default()).is_err());
        }
    }

    #[test]
    fn cli_policy_allows_operator_runtime_mode_switch() {
        let cmd = Commands::Body {
            action: BodyCommands::RuntimeMode {
                set: Some("bypass".to_string()),
                shadow_primary: None,
                mcp_profile: None,
                json: false,
            },
        };
        assert!(enforce_cli_policy(&cmd, &Default::default()).is_ok());
    }

    #[test]
    fn cli_policy_allows_non_force_release_and_dry_run_repair() {
        assert!(enforce_cli_policy(&Commands::Coordination { action: CoordinationCommands::Release {
            force: false,
            lock_id: None,
            lock_id_pos: None,
            resource_type: None,
            resource_id: Some("lock-1".to_string()),
            holder_agent: Some("agent-1".to_string()),
        } }, &Default::default()).is_ok());
        assert!(enforce_cli_policy(&Commands::Links { action: LinksCommands::Repair {
            apply: false
        } }, &Default::default()).is_ok());
    }
}
