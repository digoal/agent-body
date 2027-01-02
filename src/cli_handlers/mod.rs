pub mod asset_links;
pub mod core;
pub mod fact_manual;
pub(crate) mod gateway_config;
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

fn env_confirmed() -> bool {
    std::env::var("AGENT_BODY_CONFIRM")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

fn enforce_cli_policy(
    cmd: &Commands,
    policy: &agent_body::body::PolicyConfig,
) -> Result<()> {
    let (action, target, dry_run, confirmed) = match cmd {
        Commands::Coordination { action: CoordinationCommands::Release { force: true, lock_id, lock_id_pos, resource_id, .. } } => {
            ("lock_force_release", lock_id.clone().or_else(|| lock_id_pos.clone()).or_else(|| resource_id.clone()), false, true)
        }
        Commands::Mesh { action: MeshCommands::TransferSend { file, .. } } => {
            ("mesh_transfer_send", Some(file.clone()), false, env_confirmed())
        }
        Commands::Mesh { action: MeshCommands::TransferAccept { dest_dir, .. } } => {
            ("mesh_transfer_accept", Some(dest_dir.clone()), false, env_confirmed())
        }
        Commands::Close { clean_temp: true, dry_run: false, .. } => {
            ("session_close_clean", None, false, env_confirmed())
        }
        Commands::Links { action: LinksCommands::Audit { fix: true } } => {
            ("links_audit_fix", None, false, true)
        }
        Commands::Links { action: LinksCommands::Repair { apply: true } } => {
            ("link_repair_apply", None, false, true)
        }
        Commands::Gc { apply: true, tmp_dir, .. } => {
            ("env_gc", tmp_dir.as_ref().map(|path| path.to_string_lossy().to_string()), false, true)
        }
        Commands::Body { action: BodyCommands::PerfDelete { id, .. } } => {
            ("perf_delete", Some(id.clone()), false, env_confirmed())
        }
        Commands::Storage { action: StorageCommands::Migrate { to_url, .. } } => {
            ("storage_migrate", to_url.clone(), false, env_confirmed())
        }
        Commands::Storage { action: StorageCommands::Projections { action: ProjectionCommands::Rebuild { apply: true, .. } } } => {
            ("projection_rebuild", None, false, true)
        }
        Commands::Uninstall { purge_data: true, dry_run: false, .. } => {
            ("uninstall_purge", None, false, true)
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
        confirmed,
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

    #[test]
    fn cli_policy_aud034_guards_destructive_and_confirmation_actions() {
        let uninstall = Commands::Uninstall {
            client: "all".to_string(),
            out_dir: None,
            purge_data: true,
            dry_run: false,
            json: false,
        };
        let migrate = Commands::Storage {
            action: StorageCommands::Migrate {
                from: "sqlite".to_string(),
                from_url: None,
                to: "postgres".to_string(),
                to_url: None,
            },
        };
        let rebuild = Commands::Storage {
            action: StorageCommands::Projections {
                action: ProjectionCommands::Rebuild {
                    projection: "all".to_string(),
                    apply: true,
                    json: false,
                    duckdb_path: None,
                    chain_path: None,
                },
            },
        };

        let default_pol = agent_body::body::PolicyConfig::default();
        assert!(enforce_cli_policy(&uninstall, &default_pol).is_ok());
        assert!(enforce_cli_policy(&migrate, &default_pol).is_ok());
        assert!(enforce_cli_policy(&rebuild, &default_pol).is_ok());

        let frozen_pol = agent_body::body::PolicyConfig {
            admin_frozen: true,
            ..Default::default()
        };
        assert!(enforce_cli_policy(&uninstall, &frozen_pol).is_err());
        assert!(enforce_cli_policy(&migrate, &frozen_pol).is_err());
        assert!(enforce_cli_policy(&rebuild, &frozen_pol).is_err());

        let narrow_pol = agent_body::body::PolicyConfig {
            allowed_actions: vec!["brief".to_string()],
            ..Default::default()
        };
        assert!(enforce_cli_policy(&uninstall, &narrow_pol).is_err());
        assert!(enforce_cli_policy(&migrate, &narrow_pol).is_err());
        assert!(enforce_cli_policy(&rebuild, &narrow_pol).is_err());

        let migrate_l3 = Commands::Storage {
            action: StorageCommands::Migrate {
                from: "sqlite".to_string(),
                from_url: None,
                to: "postgres".to_string(),
                to_url: Some("/etc/shadow".to_string()),
            },
        };
        assert!(enforce_cli_policy(&migrate_l3, &default_pol).is_err());

        let prev_confirm = std::env::var_os("AGENT_BODY_CONFIRM");
        std::env::remove_var("AGENT_BODY_CONFIRM");
        let accept_pol = agent_body::body::PolicyConfig {
            allowed_actions: vec!["mesh_transfer_accept".to_string()],
            ..Default::default()
        };
        let accept_cmd = Commands::Mesh {
            action: MeshCommands::TransferAccept {
                transfer_id: "tx-1".to_string(),
                dest_dir: "/tmp/out".to_string(),
            },
        };
        let accept_res = enforce_cli_policy(&accept_cmd, &accept_pol);
        if let Some(v) = prev_confirm {
            std::env::set_var("AGENT_BODY_CONFIRM", v);
        }
        assert!(accept_res.is_err());

        let release_pol = agent_body::body::PolicyConfig {
            allowed_actions: vec!["lock_force_release".to_string()],
            ..Default::default()
        };
        let release_cmd = Commands::Coordination {
            action: CoordinationCommands::Release {
                force: true,
                lock_id: None,
                lock_id_pos: None,
                resource_type: None,
                resource_id: Some("lock-1".to_string()),
                holder_agent: None,
            },
        };
        assert!(enforce_cli_policy(&release_cmd, &release_pol).is_ok());
    }

    #[test]
    fn cli_policy_blocks_close_clean_temp_and_links_audit_fix() {
        let close_clean = Commands::Close {
            session_id: "sess-1".to_string(),
            clean_temp: true,
            dry_run: false,
            handoff_goal: None,
            from_brain: None,
            next_steps: vec![],
            active_files: vec![],
            workspace_root: None,
        };
        let close_dry = Commands::Close {
            session_id: "sess-1".to_string(),
            clean_temp: true,
            dry_run: true,
            handoff_goal: None,
            from_brain: None,
            next_steps: vec![],
            active_files: vec![],
            workspace_root: None,
        };
        let close_no_clean = Commands::Close {
            session_id: "sess-1".to_string(),
            clean_temp: false,
            dry_run: false,
            handoff_goal: None,
            from_brain: None,
            next_steps: vec![],
            active_files: vec![],
            workspace_root: None,
        };
        let links_fix = Commands::Links {
            action: LinksCommands::Audit { fix: true },
        };
        let links_ro = Commands::Links {
            action: LinksCommands::Audit { fix: false },
        };

        let default_pol = agent_body::body::PolicyConfig::default();
        assert!(enforce_cli_policy(&close_clean, &default_pol).is_err());
        assert!(enforce_cli_policy(&close_dry, &default_pol).is_ok());
        assert!(enforce_cli_policy(&close_no_clean, &default_pol).is_ok());
        // `links_audit_fix` is L1_AUTONOMIC: allowed under default policy, blocked under L0_READONLY / frozen / narrow allowlist
        assert!(enforce_cli_policy(&links_fix, &default_pol).is_ok());
        assert!(enforce_cli_policy(&links_ro, &default_pol).is_ok());

        let readonly_pol = agent_body::body::PolicyConfig {
            allowed_actions: vec!["links_audit_fix".to_string(), "session_close_clean".to_string()],
            max_autonomy: "L0_READONLY".to_string(),
            ..Default::default()
        };
        assert!(enforce_cli_policy(&links_fix, &readonly_pol).is_err());
        assert!(enforce_cli_policy(&close_clean, &readonly_pol).is_err());

        let frozen_pol = agent_body::body::PolicyConfig {
            admin_frozen: true,
            ..Default::default()
        };
        assert!(enforce_cli_policy(&links_fix, &frozen_pol).is_err());
    }
}
