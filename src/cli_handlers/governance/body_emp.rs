use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::json;

use agent_body::body::employee_fleet::{
    compute_fleet_summary, render_fleet_report, run_scheduled_report_sweep,
    submit_employee_governance_proposal, FleetQueryOptions, HitlGovernanceProposalInput,
    ReportSweepOptions,
};
use agent_body::body::employee_identity::{
    bind_employee_brain, bind_legacy_agent_id, list_employees, register_employee, require_employee,
    switch_employee_role, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use agent_body::body::employee_okr_kpi::{
    collect_employee_risks, compute_employee_kpi, evaluate_employee_okr, parse_okr_contract_str,
    record_okr_checkin_ex, save_okr_contract,
};
use agent_body::body::employee_report::{
    generate_employee_report, render_employee_report, ReportCadence, ReportExportFormat,
};
use agent_body::config::Config;
use agent_body::storage::Storage;

use crate::cli_emp_args::EmpCommands;

pub(super) fn handle_body_emp(
    action: EmpCommands,
    cfg: &Config,
    storage: &Storage,
) -> Result<()> {
    match action {
        EmpCommands::Init {
            tenant,
            role_family,
            seq,
            badge,
            name,
            owner,
            role_id,
            brain_ref,
            autonomy_tier,
            legacy_aliases,
            json,
        } => {
            let profile = register_employee(
                storage,
                &RegisterEmployeeInput {
                    tenant,
                    role_family,
                    seq,
                    badge,
                    display_name: name,
                    owner,
                    role_id,
                    brain_ref,
                    autonomy_tier,
                    legacy_agent_ids: legacy_aliases,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!(
                    "✅ 已注册数字员工: {} (badge={}, uid={})",
                    profile.deid, profile.badge, profile.uid
                );
                println!(
                    "   name={} lifecycle={} autonomy={} pubkey={}",
                    profile.display_name,
                    profile.lifecycle.as_str(),
                    profile.autonomy_tier,
                    &profile.ed25519_pubkey_hex[..profile.ed25519_pubkey_hex.len().min(16)]
                );
            }
        }
        EmpCommands::List {
            tenant,
            lifecycle,
            json,
        } => {
            let lifecycle_filter = match lifecycle.as_deref() {
                Some(raw) => Some(EmployeeLifecycle::parse_str(raw)?),
                None => None,
            };
            let items = list_employees(storage, tenant.as_deref(), lifecycle_filter)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else if items.is_empty() {
                println!("（暂无已登记数字员工）");
            } else {
                for p in &items {
                    let role = p
                        .current_role
                        .as_ref()
                        .map(|r| r.role_id.as_str())
                        .unwrap_or("-");
                    let brain = p
                        .current_brain
                        .as_ref()
                        .map(|b| b.brain_ref.as_str())
                        .unwrap_or("-");
                    println!(
                        "{:<28} {:<12} {:<14} role={:<16} brain={} name={}",
                        p.deid,
                        p.badge,
                        p.lifecycle.as_str(),
                        role,
                        brain,
                        p.display_name
                    );
                }
            }
        }
        EmpCommands::Show { id, json } => {
            let profile = require_employee(storage, &id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!("DEID: {}", profile.deid);
                println!("UID:  {}", profile.uid);
                println!("工牌: {} ({})", profile.badge, profile.display_name);
                println!(
                    "状态: {} | 自主级别: {} | 责任人: {}",
                    profile.lifecycle.as_str(),
                    profile.autonomy_tier,
                    profile.owner
                );
                println!(
                    "当前岗位: {}",
                    profile
                        .current_role
                        .as_ref()
                        .map(|r| r.role_id.as_str())
                        .unwrap_or("-")
                );
                println!(
                    "当前大脑: {}",
                    profile
                        .current_brain
                        .as_ref()
                        .map(|b| b.brain_ref.as_str())
                        .unwrap_or("-")
                );
                println!("历史别名: {:?}", profile.legacy_agent_ids);
                println!(
                    "轨迹统计: role_history={} brain_history={} markers={}",
                    profile.role_history.len(),
                    profile.brain_history.len(),
                    profile.timeline_markers.len()
                );
            }
        }
        EmpCommands::BindBrain {
            id,
            brain_ref,
            reason,
            actor,
            json,
        } => {
            let profile = bind_employee_brain(
                storage,
                &id,
                &brain_ref,
                reason.as_deref(),
                actor.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!(
                    "✅ 已换脑不断账: {} -> brain={} (brain_history={})",
                    profile.deid,
                    profile
                        .current_brain
                        .as_ref()
                        .map(|b| b.brain_ref.as_str())
                        .unwrap_or("-"),
                    profile.brain_history.len()
                );
            }
        }
        EmpCommands::SwitchRole {
            id,
            role_id,
            reason,
            actor,
            allow_unpromoted,
            json,
        } => {
            let profile = switch_employee_role(
                storage,
                &id,
                &role_id,
                reason.as_deref(),
                actor.as_deref(),
                !allow_unpromoted,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!(
                    "✅ 已轮岗: {} -> role={} (role_history={})",
                    profile.deid,
                    profile
                        .current_role
                        .as_ref()
                        .map(|r| r.role_id.as_str())
                        .unwrap_or("-"),
                    profile.role_history.len()
                );
            }
        }
        EmpCommands::Lifecycle {
            id,
            to,
            reason,
            actor,
            ticket,
            json,
        } => {
            let target = EmployeeLifecycle::parse_str(&to)?;
            let profile = transition_employee_lifecycle(
                storage,
                &id,
                target,
                reason.as_deref(),
                actor.as_deref(),
                ticket.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!(
                    "✅ 生命周期已更新: {} -> {}",
                    profile.deid,
                    profile.lifecycle.as_str()
                );
            }
        }
        EmpCommands::BindAlias {
            id,
            alias,
            actor,
            json,
        } => {
            let profile = bind_legacy_agent_id(storage, &id, &alias, actor.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&profile)?);
            } else {
                println!(
                    "✅ 已绑定历史别名: {} <- '{}' (aliases={:?})",
                    profile.deid, alias, profile.legacy_agent_ids
                );
            }
        }
        EmpCommands::OkrSet {
            id,
            file,
            actor,
            json,
        } => {
            let path = Path::new(&file);
            let raw = fs::read_to_string(path)
                .with_context(|| format!("读取 OKR 契约文件失败: {}", path.display()))?;
            let ext = path.extension().and_then(|e| e.to_str());
            let contract = parse_okr_contract_str(&raw, ext)?;
            let saved = save_okr_contract(storage, &id, contract, actor.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&saved)?);
            } else {
                println!(
                    "✅ 已设置 OKR 契约: {} (contract={} period={} objectives={} counter_metrics={})",
                    saved.deid,
                    saved.contract_id,
                    saved.period,
                    saved.objectives.len(),
                    saved.counter_metrics.len()
                );
            }
        }
        EmpCommands::OkrCheckin {
            id,
            kr,
            value,
            period,
            note,
            evidence_ref,
            signed_by,
            confidence,
            blocker,
            next_action,
            json,
        } => {
            let rec = record_okr_checkin_ex(
                storage,
                &id,
                &kr,
                value,
                period.as_deref(),
                note.as_deref(),
                evidence_ref.as_deref(),
                signed_by.as_deref(),
                confidence,
                blocker.as_deref(),
                next_action.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!(
                    "✅ 已记录人工 Check-in: {} kr={} value={} signed_by={}",
                    rec.deid, rec.kr_id, rec.value, rec.signed_by
                );
            }
        }
        EmpCommands::Kpi {
            id,
            since,
            until,
            period,
            json,
        } => {
            let kpi = compute_employee_kpi(storage, &id, since.as_deref(), until.as_deref())?;
            let okr_eval = evaluate_employee_okr(storage, &id, period.as_deref(), &kpi)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "kpi": kpi,
                        "okr_eval": okr_eval,
                    }))?
                );
            } else {
                println!(
                    "📊 五维 KPI: {} | 总分 {:.2} | window={}..{}",
                    kpi.deid, kpi.overall_score, kpi.window_start, kpi.window_end
                );
                println!(
                    "   交付: tickets={} first_pass={:.1}% | 安全: redlines={} rollback={:.1}% idempotency={}",
                    kpi.delivery.closed_tickets,
                    kpi.delivery.first_pass_rate * 100.0,
                    kpi.safety.redline_breaches,
                    kpi.safety.rollback_rate * 100.0,
                    kpi.safety.idempotency_blocks
                );
                println!(
                    "   自主: closure={:.1}% handoffs={} loops={} | 经济: saved_tok={} budget={:.1}% | 进化: gaps={} zero_hit={}",
                    kpi.autonomy.independent_closure_rate * 100.0,
                    kpi.autonomy.handoff_escalations,
                    kpi.autonomy.loop_breaker_triggers,
                    kpi.economics.est_tokens_saved,
                    kpi.economics.budget_compliance_rate * 100.0,
                    kpi.evolution.knowledge_gap_signals,
                    kpi.evolution.zero_hit_count
                );
                if let Some(okr) = &okr_eval {
                    println!(
                        "   OKR [{}]: score={:.2} verdict={} vetoed={} rec={} (HITL={})",
                        okr.period,
                        okr.weighted_kr_score,
                        okr.verdict.as_str(),
                        okr.veto_triggered,
                        okr.recommendation.kind.as_str(),
                        okr.recommendation.requires_human_approval
                    );
                }
            }
        }
        EmpCommands::Report {
            id,
            cadence,
            since,
            until,
            format,
            out,
            narrative,
            no_save,
        } => {
            let cad = ReportCadence::parse_str(&cadence)?;
            let fmt = ReportExportFormat::parse_str(&format)?;
            let report = generate_employee_report(
                storage,
                &id,
                cad,
                since.as_deref(),
                until.as_deref(),
                narrative,
                !no_save,
            )?;
            let rendered = render_employee_report(&report, fmt)?;
            if let Some(out_path) = out {
                let p = Path::new(&out_path);
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent).with_context(|| {
                            format!("创建输出目录失败: {}", parent.display())
                        })?;
                    }
                }
                fs::write(p, &rendered)
                    .with_context(|| format!("写入报告文件失败: {}", p.display()))?;
                println!(
                    "✅ 已导出报告: {} (report_id={} sha256={})",
                    p.display(),
                    report.report_id,
                    &report.body_sha256[..report.body_sha256.len().min(12)]
                );
            } else {
                println!("{rendered}");
            }
        }
        EmpCommands::Risks {
            id,
            since,
            until,
            json,
        } => {
            let risks = collect_employee_risks(storage, &id, since.as_deref(), until.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&risks)?);
            } else if risks.is_empty() {
                println!("✅ 当前窗口无触发风险项");
            } else {
                for r in &risks {
                    println!(
                        "[{}] {} ({}): count={} — {}",
                        r.severity.to_uppercase(),
                        r.title,
                        r.category,
                        r.count,
                        r.remediation
                    );
                }
            }
        }
        EmpCommands::Fleet {
            tenant,
            role_family,
            lifecycle,
            since,
            until,
            period,
            include_retired,
            format,
            out,
        } => {
            let lifecycle_filter = match lifecycle.as_deref() {
                Some(raw) => Some(EmployeeLifecycle::parse_str(raw)?),
                None => None,
            };
            let fmt = ReportExportFormat::parse_str(&format)?;
            let report = compute_fleet_summary(
                storage,
                &FleetQueryOptions {
                    tenant,
                    role_family,
                    lifecycle: lifecycle_filter,
                    since,
                    until,
                    period,
                    include_retired,
                },
            )?;
            let rendered = render_fleet_report(&report, fmt)?;
            if let Some(out_path) = out {
                let p = Path::new(&out_path);
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent).with_context(|| {
                            format!("创建输出目录失败: {}", parent.display())
                        })?;
                    }
                }
                fs::write(p, &rendered)
                    .with_context(|| format!("写入团队报告失败: {}", p.display()))?;
                println!(
                    "✅ 已导出团队汇总报告: {} (employees={} sha256={})",
                    p.display(),
                    report.totals.employee_count,
                    &report.body_sha256[..report.body_sha256.len().min(12)]
                );
            } else {
                println!("{rendered}");
            }
        }
        EmpCommands::HitlPropose {
            id,
            period,
            since,
            until,
            requested_by,
            ttl_secs,
            json,
        } => {
            let res = submit_employee_governance_proposal(
                storage,
                &HitlGovernanceProposalInput {
                    id_or_alias: id,
                    period,
                    since,
                    until,
                    requested_by,
                    ttl_secs,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "✅ 已提交 HITL 审批提案: request_id={} action={} deid={} veto={} lifecycle_mutated={}",
                    res.approval_request.request_id,
                    res.approval_request.action,
                    res.deid,
                    res.veto_triggered,
                    res.lifecycle_mutated
                );
                println!("   summary: {}", res.recommendation.summary);
            }
        }
        EmpCommands::Sweep {
            cadence,
            tenant,
            min_interval_hours,
            max_per_sweep,
            apply,
            json,
        } => {
            let cad = ReportCadence::parse_str(&cadence)?;
            let mut opts = ReportSweepOptions::for_cadence(cad);
            opts.tenant = tenant;
            if let Some(h) = min_interval_hours {
                opts.min_interval_hours = h;
            }
            opts.max_per_sweep = max_per_sweep;
            opts.dry_run = !apply;
            let res = run_scheduled_report_sweep(storage, &opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "{} 定时报告清扫 ({})：scanned={} due={} generated={} skipped_fresh={} skipped_retired={} deferred_batch_cap={}",
                    if res.dry_run { "🧪 [DRY-RUN]" } else { "✅ [APPLIED]" },
                    res.cadence.as_str(),
                    res.scanned,
                    res.due,
                    res.generated,
                    res.skipped_fresh,
                    res.skipped_retired,
                    res.deferred_batch_cap
                );
            }
        }
        EmpCommands::ShadowRecord {
            id,
            case_ref,
            proposed,
            proposed_steps,
            human,
            human_steps,
            policy_breach,
            reviewer,
            notes,
            json,
        } => {
            let split_steps = |raw: Option<String>| -> Vec<String> {
                raw.unwrap_or_default()
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            let rec = agent_body::body::employee_shadow::record_shadow_reconciliation(
                storage,
                &id,
                agent_body::body::employee_shadow::ShadowProposalInput {
                    case_ref,
                    proposed_action: proposed,
                    proposed_steps: split_steps(proposed_steps),
                    human_action: human,
                    human_steps: split_steps(human_steps),
                    policy_breach,
                    reviewer,
                    notes,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!(
                    "✅ 已记录影子对账 {} (deid={} case={} verdict={})",
                    rec.record_id,
                    rec.deid,
                    rec.case_ref,
                    rec.verdict.as_str()
                );
            }
        }
        EmpCommands::ShadowStatus {
            id,
            min_samples,
            min_agreement,
            json,
        } => {
            let mut policy = agent_body::body::employee_shadow::ShadowReadinessPolicy::default();
            if let Some(n) = min_samples {
                policy.min_reconciled_samples = n;
            }
            if let Some(r) = min_agreement {
                policy.min_agreement_rate = r;
            }
            let summary =
                agent_body::body::employee_shadow::summarize_shadow_probation(storage, &id, &policy)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "{} 影子实习状态 (deid={} lifecycle={}): samples={}/{} agreement={:.1}% process_compliance={:.1}% breaches={}",
                    if summary.ready_to_graduate { "✅ [READY]" } else { "⏳ [BLOCKED]" },
                    summary.deid,
                    summary.lifecycle,
                    summary.reconciled_samples,
                    summary.policy.min_reconciled_samples,
                    summary.agreement_rate * 100.0,
                    summary.process_compliance_rate * 100.0,
                    summary.policy_breach_count
                );
                for b in &summary.blockers {
                    println!("   - 阻塞项: {b}");
                }
            }
        }
        EmpCommands::ShadowGraduate {
            id,
            actor,
            ticket,
            min_samples,
            min_agreement,
            json,
        } => {
            let mut policy = agent_body::body::employee_shadow::ShadowReadinessPolicy::default();
            if let Some(n) = min_samples {
                policy.min_reconciled_samples = n;
            }
            if let Some(r) = min_agreement {
                policy.min_agreement_rate = r;
            }
            let res = agent_body::body::employee_shadow::graduate_employee_from_shadow(
                storage,
                &id,
                &policy,
                actor.as_deref(),
                ticket.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "🎓 数字员工已通过影子实习转正: {} -> {} (graduated_at={})",
                    res.deid, res.lifecycle, res.graduated_at
                );
            }
        }
        EmpCommands::LeaseGrant {
            id,
            tier,
            ttl_secs,
            scope_note,
            granted_by,
            ticket,
            json,
        } => {
            let view = agent_body::body::employee_lease::grant_autonomy_lease(
                storage,
                &id,
                agent_body::body::employee_lease::GrantLeaseInput {
                    tier,
                    ttl_secs,
                    scope_note,
                    granted_by,
                    ticket,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&view)?);
            } else {
                println!(
                    "🔑 已签发自治租约 {} (deid={} tier={} status={} expires_at={})",
                    view.lease.lease_id,
                    view.lease.deid,
                    view.effective_tier,
                    view.status.as_str(),
                    view.lease.expires_at
                );
            }
        }
        EmpCommands::LeaseRevoke {
            id,
            lease_id,
            reason,
            actor,
            json,
        } => {
            let view = agent_body::body::employee_lease::revoke_autonomy_lease(
                storage,
                &id,
                lease_id.as_deref(),
                reason.as_deref(),
                actor.as_deref(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&view)?);
            } else {
                println!(
                    "🛑 已撤销自治租约 {} (deid={} effective_tier={})",
                    view.lease.lease_id, view.lease.deid, view.effective_tier
                );
            }
        }
        EmpCommands::LeaseStatus { id, json } => {
            let decision =
                agent_body::body::employee_lease::evaluate_effective_autonomy(storage, &id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&decision)?);
            } else {
                println!(
                    "🔐 自治租约状态 (deid={} lifecycle={}): configured={} effective={} ({})",
                    decision.deid,
                    decision.lifecycle,
                    decision.configured_tier,
                    decision.effective_tier,
                    decision.reason
                );
                for v in &decision.leases {
                    println!(
                        "   - {} [{}] tier={} eff={} rem={}s",
                        v.lease.lease_id,
                        v.status.as_str(),
                        v.lease.tier,
                        v.effective_tier,
                        v.remaining_secs
                    );
                }
            }
        }
        EmpCommands::DelegationRollup {
            id,
            since,
            until,
            max_depth,
            json,
        } => {
            let report = agent_body::body::employee_delegation_rollup::rollup_delegation_tree(
                storage,
                &id,
                since.as_deref(),
                until.as_deref(),
                max_depth,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "🌳 委托子树 KPI 上卷 (root={} depth={}/{} cycle={}): contracts={} descendants={} tickets={} redlines={} rollbacks={} risks={}",
                    report.root_deid,
                    report.depth_reached,
                    report.max_depth,
                    report.cycle_detected,
                    report.total_contracts,
                    report.total_descendants,
                    report.total_closed_tickets,
                    report.total_redline_breaches,
                    report.total_rollback_count,
                    report.propagated_risks.len()
                );
                for r in &report.propagated_risks {
                    println!("   - ⚠️  {r}");
                }
            }
        }
        other @ (EmpCommands::Card { .. }
        | EmpCommands::ShiftDispatch { .. }
        | EmpCommands::ShiftComplete { .. }) => {
            super::body_emp_review::handle_body_emp_shift(other, cfg, storage)?;
        }
        other @ (EmpCommands::ReviewStart { .. }
        | EmpCommands::ReviewSelf { .. }
        | EmpCommands::ReviewPeer { .. }
        | EmpCommands::ReviewManager { .. }
        | EmpCommands::ReviewList { .. }
        | EmpCommands::Calibration { .. }) => {
            super::body_emp_review::handle_body_emp_review(other, storage)?;
        }
        other @ (EmpCommands::ExecSummary { .. }
        | EmpCommands::HrFunnel { .. }
        | EmpCommands::PipStart { .. }
        | EmpCommands::PipStatus { .. }
        | EmpCommands::PipClose { .. }
        | EmpCommands::SelfRetro { .. }
        | EmpCommands::RetroCommit { .. }
        | EmpCommands::RetroList { .. }) => {
            super::body_emp_persona::handle_body_emp_persona(other, storage)?;
        }
    }
    Ok(())
}
