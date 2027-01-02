mod audit;
mod bench_feedback;
mod body;
mod body_awaken;
mod body_emp;
mod body_emp_persona;
mod body_emp_review;
mod body_enterprise;
mod body_guardrails;
mod body_role;
mod body_telemetry;

use anyhow::Result;
use agent_body::config::Config;
use agent_body::storage::Storage;
use crate::cli_args::Commands;

pub fn handle_governance(cmd: Commands, cfg: &Config, storage: Storage) -> Result<()> {
    match cmd {
        Commands::Bench { action } => bench_feedback::handle_bench(action, cfg, storage),
        Commands::Feedback { action } => bench_feedback::handle_feedback(action, cfg, storage),
        Commands::Audit { action } => audit::handle_audit(action, cfg, storage),
        Commands::Body { action } => body::handle_body(action, cfg, storage),
        _ => unreachable!(),
    }
}
