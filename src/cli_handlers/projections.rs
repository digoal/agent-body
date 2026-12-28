use std::path::PathBuf;

use anyhow::{ensure, Result};

use agent_body::audit::projections;
use agent_body::config::Config;
use agent_body::storage::Storage;

use crate::cli_args::ProjectionCommands;

pub fn handle_projections(
    action: ProjectionCommands,
    cfg: &Config,
    storage: Storage,
) -> Result<()> {
    match action {
        ProjectionCommands::Rebuild {
            projection,
            apply,
            json,
            duckdb_path,
            chain_path,
        } => {
            let selection = projections::ProjectionSelection::parse(&projection)?;
            let duckdb_path = duckdb_path
                .map(PathBuf::from)
                .unwrap_or_else(|| cfg.data_dir.join("body.duckdb"));
            let chain_path = chain_path.map(PathBuf::from).or_else(|| {
                if std::env::var_os("AGENT_BODY_AUDIT_CHAIN").is_some() {
                    None
                } else {
                    Some(cfg.data_dir.join("audit_chain.jsonl"))
                }
            });
            let report = projections::rebuild(
                &storage,
                selection,
                apply,
                Some(&duckdb_path),
                chain_path.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "投影重建{}: 规范事件 {}, SHA256 {}",
                    if report.applied { "完成" } else { "预演" },
                    report.source_events,
                    report.source_sha256
                );
                for item in report.projections {
                    println!(
                        "  - {}: {} ({})",
                        item.kind.as_str(),
                        item.count,
                        item.status
                    );
                }
            }
            Ok(())
        }
        ProjectionCommands::Check {
            projection,
            json,
            duckdb_path,
            chain_path,
        } => {
            let selection = projections::ProjectionSelection::parse(&projection)?;
            let duckdb_path = duckdb_path
                .map(PathBuf::from)
                .unwrap_or_else(|| cfg.data_dir.join("body.duckdb"));
            let chain_path = chain_path.map(PathBuf::from).or_else(|| {
                if std::env::var_os("AGENT_BODY_AUDIT_CHAIN").is_some() {
                    None
                } else {
                    Some(cfg.data_dir.join("audit_chain.jsonl"))
                }
            });
            let report = projections::check(
                &storage,
                selection,
                Some(&duckdb_path),
                chain_path.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "投影检查{}: 规范事件 {}, SHA256 {}",
                    if report.ok { "通过" } else { "失败" },
                    report.source_events,
                    report.source_sha256
                );
                for item in &report.projections {
                    println!(
                        "  - {}: {} (expected={}, actual={}){}",
                        item.kind.as_str(),
                        if item.ok { "ok" } else { "drift" },
                        item.expected_count,
                        item.actual_count,
                        item.first_difference
                            .as_ref()
                            .map(|diff| format!(", {}", diff))
                            .unwrap_or_default()
                    );
                }
                if !report.ok {
                    let only_duckdb_drift = report.projections.iter().any(|item| {
                        item.kind == projections::ProjectionKind::DuckDb && !item.ok
                    }) && report
                        .projections
                        .iter()
                        .filter(|item| item.kind != projections::ProjectionKind::DuckDb)
                        .all(|item| item.ok);
                    if report.projections.iter().any(|item| {
                        item.kind == projections::ProjectionKind::DuckDb
                            && item.first_difference.as_deref() == Some("DuckDB 投影文件不存在")
                    }) {
                        println!(
                            "💡 提示: 如需初始化/补齐 DuckDB 投影请执行 `agent-body storage projections rebuild --apply`；如仅检查 SQLite/JSONL/SIEM 投影，可传 `--projection audit,chain,siem`"
                        );
                    } else if only_duckdb_drift
                        && report
                            .projections
                            .iter()
                            .any(|item| item.kind != projections::ProjectionKind::DuckDb)
                    {
                        println!(
                            "💡 提示: 实时投影 (audit/chain/siem) 已同步，仅离线分析副本 duckdb 滞后；可执行 `agent-body storage sync` 或 `agent-body storage projections rebuild --projection duckdb --apply` 补齐"
                        );
                    }
                }
            }
            ensure!(report.ok, "审计投影与规范日志不一致");
            Ok(())
        }
    }
}
