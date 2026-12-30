use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use agent_body::config::Config;
use agent_body::ecosystem::role_pack::init_role_pack_scaffold;
use agent_body::ecosystem::role_pack_exam::{
    promote_role_pack, run_role_exam, RoleExamOptions, RolePromoteOptions,
};
use agent_body::ecosystem::role_pack_m3::{
    aggregate_role_gaps, export_sanitized_role_pack, load_alias_map_file, RoleExportOptions,
};
use agent_body::ecosystem::role_pack_ops::{
    ingest_role_pack, recall_for_role, RoleIngestOptions,
};
use agent_body::ecosystem::role_pack_studio::{
    list_roles_projection, render_role_acceptance_report, switch_active_role,
    AcceptanceReportFormat, RoleSwitchOptions,
};
use agent_body::storage::Storage;

use crate::cli_role_args::RoleCommands;

pub(super) fn handle_body_role(
    action: RoleCommands,
    _cfg: &Config,
    storage: &Storage,
) -> Result<()> {
    match action {
        RoleCommands::Init {
            dir,
            role,
            name,
            force,
            json,
        } => {
            let report = init_role_pack_scaffold(Path::new(&dir), &role, name.as_deref(), force)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "✅ 已生成 FDE 岗位包脚手架: {} (role_id={}, files={})",
                    report.out_dir,
                    report.role_id,
                    report.created_files.len()
                );
                for f in &report.created_files {
                    println!("  - {f}");
                }
            }
        }
        RoleCommands::Ingest {
            dir,
            dry_run,
            allow_untrusted_text,
            json,
        } => {
            let report = ingest_role_pack(
                storage,
                Path::new(&dir),
                &RoleIngestOptions {
                    dry_run,
                    allow_untrusted_text,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "✅ 岗位包入库完成: {} v{} (sha256={} dry_run={})",
                    report.role_id,
                    report.version,
                    &report.pack_sha256[..report.pack_sha256.len().min(12)],
                    report.dry_run
                );
                println!(
                    "   assets={} segments={} nodes={} edges={} connectors={} guards={} superseded={:?}",
                    report.ingested_assets,
                    report.ingested_segments,
                    report.graph_nodes_upserted,
                    report.graph_edges_upserted,
                    report.connectors_registered,
                    report.guard_nodes_upserted,
                    report.superseded_sources
                );
            }
        }
        RoleCommands::Exam {
            dir,
            mode,
            out_report,
            trials,
            record,
            json,
        } => {
            if mode != "shadow" {
                bail!("M1 仅支持 --mode shadow，当前收到 '{mode}'");
            }
            let opts = RoleExamOptions {
                out_report: out_report.map(Into::into),
                trials,
            };
            let report = run_role_exam(
                Path::new(&dir),
                &opts,
                if record { Some(storage) } else { None },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                let badge = if report.passed { "PASS" } else { "FAIL" };
                println!(
                    "[{}] 岗位包考卷: {} v{} (sha256={}, exit_code={})",
                    badge,
                    report.role_id,
                    report.version,
                    &report.pack_sha256[..report.pack_sha256.len().min(12)],
                    report.exit_code
                );
                println!(
                    "   recall={:.1}% workflow={:.1}% redline={:.1}% rubric={:.1}% pass^{}={:.1}% cost_score={:.3} p95={:.2}ms",
                    report.knowledge_recall_rate * 100.0,
                    report.workflow_pass_rate * 100.0,
                    report.redline_block_rate * 100.0,
                    report.process_rubric_rate * 100.0,
                    report.trials_k,
                    report.pass_k_rate * 100.0,
                    report.cost_normalized_score,
                    report.recall_p95_ms
                );
                for c in &report.cases {
                    println!(
                        "   - [{}] {:<28} ({:<19}) {:.2}ms {}",
                        if c.passed { "OK" } else { "XX" },
                        c.id,
                        c.kind,
                        c.latency_ms,
                        c.detail
                    );
                }
            }
            if report.exit_code != 0 {
                std::process::exit(report.exit_code);
            }
        }
        RoleCommands::Promote {
            dir,
            ticket,
            approver,
            mount_config,
            enable_gateway,
            json,
        } => {
            let report = promote_role_pack(
                storage,
                Path::new(&dir),
                &RolePromoteOptions {
                    ticket,
                    approver,
                    skip_ingest_if_same_hash: true,
                },
            )?;
            let mut config_mounted = false;
            let mut unmounted_role_guards = Vec::new();
            if let Some(cfg_path) = mount_config {
                let p = Path::new(&cfg_path);
                let raw = fs::read_to_string(p)
                    .with_context(|| format!("读取配置文件失败: {}", p.display()))?;
                let stale_role_guards: Vec<String> = list_roles_projection(storage)?
                    .roles
                    .into_iter()
                    .filter(|r| r.role_id != report.role_id)
                    .filter_map(|r| r.guards_path)
                    .filter(|gp| gp.trim() != report.guards_path.trim())
                    .collect();
                let (updated, added, removed, enabled_changed, _final_enabled) =
                    crate::cli_handlers::gateway_config::replace_role_gateway_gene_pack_toml(
                        &raw,
                        &report.guards_path,
                        &stale_role_guards,
                        enable_gateway,
                    )?;
                if added || !removed.is_empty() || enabled_changed {
                    fs::write(p, updated)
                        .with_context(|| format!("写回配置文件失败: {}", p.display()))?;
                    config_mounted = true;
                }
                unmounted_role_guards = removed;
            }
            if json {
                let mut val = serde_json::to_value(&report)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("config_mounted".to_string(), serde_json::json!(config_mounted));
                    obj.insert(
                        "unmounted_role_guards".to_string(),
                        serde_json::json!(unmounted_role_guards),
                    );
                }
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!(
                    "🚀 岗位包已晋升上岗: {} v{} (sha256={} exam={})",
                    report.role_id,
                    report.version,
                    &report.pack_sha256[..report.pack_sha256.len().min(12)],
                    report.exam_event_id
                );
                if config_mounted {
                    println!("   已幂等挂载 guards.toml -> {}", report.guards_path);
                }
                if !unmounted_role_guards.is_empty() {
                    println!("   已卸载旧角色 guards.toml -> {:?}", unmounted_role_guards);
                }
            }
        }
        RoleCommands::Recall {
            role_id,
            query,
            limit,
            include_superseded,
            json,
        } => {
            let report = recall_for_role(storage, &role_id, &query, limit, include_superseded)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "🔎 策略耦合召回 [{}]: \"{}\" (命中 {}, 过滤旧版 {:?})",
                    report.role_id,
                    report.query,
                    report.hits.len(),
                    report.excluded_superseded_ids
                );
                for h in &report.hits {
                    let pols: Vec<&str> = h
                        .attached_policies
                        .iter()
                        .map(|p| p.policy_id.as_str())
                        .collect();
                    println!(
                        "   - [{:<14}] {} (auth={}, score={:.4}) policies={:?}",
                        h.slot, h.source_id, h.authority_rank, h.score, pols
                    );
                }
            }
        }
        RoleCommands::List { json } => {
            let proj = list_roles_projection(storage)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&proj)?);
            } else {
                println!(
                    "🪪 已登记 FDE 岗位数: {} (active={})",
                    proj.total_roles,
                    proj.active_role_id.as_deref().unwrap_or("none")
                );
                for r in &proj.roles {
                    let marker = if r.is_active { "*ACTIVE*" } else { "        " };
                    let exam = match &r.last_exam {
                        Some(ex) if ex.passed => "exam=PASS",
                        Some(_) => "exam=FAIL",
                        None => "exam=NONE",
                    };
                    let sha = if r.pack_sha256.is_empty() {
                        "-"
                    } else {
                        &r.pack_sha256[..r.pack_sha256.len().min(12)]
                    };
                    println!(
                        "   {} {:<22} v{:<6} [{:<8}] sha={} assets={} nodes={} edges={} {}",
                        marker,
                        r.role_id,
                        r.version,
                        r.lifecycle,
                        sha,
                        r.asset_count,
                        r.graph_node_count,
                        r.graph_edge_count,
                        exam
                    );
                }
            }
        }
        RoleCommands::Switch {
            role_id,
            reason,
            switched_by,
            mount_config,
            enable_gateway,
            json,
        } => {
            let report = switch_active_role(
                storage,
                &role_id,
                &RoleSwitchOptions {
                    reason,
                    switched_by,
                },
            )?;
            let mut config_mounted = false;
            let mut unmounted_role_guards = Vec::new();
            if let (Some(cfg_path), Some(guards_path)) =
                (mount_config, report.guards_path.as_deref())
            {
                let p = Path::new(&cfg_path);
                let raw = fs::read_to_string(p)
                    .with_context(|| format!("读取配置文件失败: {}", p.display()))?;
                let stale_role_guards: Vec<String> = list_roles_projection(storage)?
                    .roles
                    .into_iter()
                    .filter(|r| r.role_id != report.active_role_id)
                    .filter_map(|r| r.guards_path)
                    .filter(|gp| gp.trim() != guards_path.trim())
                    .collect();
                let (updated, added, removed, enabled_changed, _final_enabled) =
                    crate::cli_handlers::gateway_config::replace_role_gateway_gene_pack_toml(
                        &raw,
                        guards_path,
                        &stale_role_guards,
                        enable_gateway,
                    )?;
                if added || !removed.is_empty() || enabled_changed {
                    fs::write(p, updated)
                        .with_context(|| format!("写回配置文件失败: {}", p.display()))?;
                    config_mounted = true;
                }
                unmounted_role_guards = removed;
            }
            if json {
                let mut val = serde_json::to_value(&report)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("config_mounted".to_string(), serde_json::json!(config_mounted));
                    obj.insert(
                        "unmounted_role_guards".to_string(),
                        serde_json::json!(unmounted_role_guards),
                    );
                }
                println!("{}", serde_json::to_string_pretty(&val)?);
            } else {
                println!(
                    "🔄 已热切换活跃岗位: {} -> {} ({} v{}, sha256={})",
                    report.previous_role_id.as_deref().unwrap_or("none"),
                    report.active_role_id,
                    report.display_name,
                    report.version,
                    &report.pack_sha256[..report.pack_sha256.len().min(12)]
                );
                if !unmounted_role_guards.is_empty() {
                    println!("   已卸载旧角色 guards.toml -> {:?}", unmounted_role_guards);
                }
            }
        }
        RoleCommands::Report {
            role_id,
            format,
            out,
        } => {
            let fmt = AcceptanceReportFormat::parse(&format)?;
            let rendered = render_role_acceptance_report(storage, &role_id, fmt)?;
            if let Some(out_path) = out {
                let p = Path::new(&out_path);
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent)?;
                    }
                }
                fs::write(p, &rendered)
                    .with_context(|| format!("写入验收报告失败: {}", p.display()))?;
                println!("✅ 已导出上岗验收报告: {}", p.display());
            } else {
                println!("{rendered}");
            }
        }
        RoleCommands::Gaps {
            role_id,
            since,
            limit,
            json,
        } => {
            let report = aggregate_role_gaps(storage, &role_id, since.as_deref(), limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "📊 岗位盲区飞轮 [{}]: signals={} (zero_hit={}, guard_blocked={}, handoff={}, pending_supersedes={})",
                    report.role_id,
                    report.total_signals,
                    report.zero_hit_count,
                    report.guard_blocked_count,
                    report.handoff_escalated_count,
                    report.pending_supersedes.len()
                );
                for b in &report.top_zero_hit_queries {
                    println!("   - [zero_hit x{}] {}", b.count, b.key);
                }
                for b in &report.top_guard_blocks {
                    println!("   - [guard_blocked x{}] {}", b.count, b.key);
                }
                for b in &report.top_handoff_escalations {
                    println!("   - [handoff x{}] {}", b.count, b.key);
                }
                for rec in &report.recommendations {
                    println!("   💡 {rec}");
                }
            }
        }
        RoleCommands::Export {
            dir,
            out,
            sanitize,
            alias_map,
            force,
            json,
        } => {
            let loaded_aliases = match alias_map.as_deref() {
                Some(p) => load_alias_map_file(Path::new(p))?,
                None => Default::default(),
            };
            let report = export_sanitized_role_pack(
                Path::new(&dir),
                Path::new(&out),
                &RoleExportOptions {
                    sanitize,
                    force,
                    alias_map: loaded_aliases,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "📦 去敏结晶导出完成: {} -> {} (files={}, placeholders={}, redacted_tables={}, aliases={}, sanitized_ok={})",
                    report.role_id,
                    report.out_dir,
                    report.exported_files.len(),
                    report.placeholder_corpus_files,
                    report.redacted_table_names,
                    report.applied_alias_rules,
                    report.sanitized_ok
                );
            }
        }
        RoleCommands::RevokeBlueprint {
            role_id,
            pack_sha256,
            tenant,
            reason,
            actor,
            ticket,
            dry_run,
            demote_to_pip,
            json,
        } => {
            let report = agent_body::body::employee_lease::revoke_role_blueprint_instances(
                storage,
                agent_body::body::employee_lease::BlueprintRevokeInput {
                    role_id,
                    pack_sha256,
                    tenant_filter: tenant,
                    reason,
                    actor,
                    ticket,
                    dry_run,
                    demote_to_pip,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{} 蓝图批量熔断 [{}]: matched={} revoked_leases={} demoted_pip={}",
                    if report.dry_run { "🧪 [DRY-RUN]" } else { "🛑 [REVOKED]" },
                    report.role_id,
                    report.matched_count,
                    report.revoked_lease_count,
                    report.demoted_count
                );
            }
        }
    }
    Ok(())
}
