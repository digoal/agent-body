use anyhow::Result;

use agent_body::body::employee_exec::{build_exec_summary, ExecEconomicsAssumptions};
use agent_body::body::employee_hr_ops::{
    build_hr_funnel_report, close_pip_plan, create_pip_plan, get_active_pip_evaluation,
    list_pip_plans, PipPlanCreateInput,
};
use agent_body::body::employee_self_retro::{
    build_self_retro_packet, commit_self_retro, list_self_retros, CommitmentDraft,
    SelfRetroCommitInput,
};
use agent_body::storage::Storage;

use crate::cli_emp_args::EmpCommands;

fn parse_commitment_draft(raw: &str) -> CommitmentDraft {
    if let Some((cat, rule)) = raw.split_once(':') {
        let category = cat.trim();
        let text = rule.trim();
        if !category.is_empty() && !text.is_empty() {
            return CommitmentDraft {
                target_category: category.to_string(),
                rule_text: text.to_string(),
            };
        }
    }
    CommitmentDraft {
        target_category: "general".to_string(),
        rule_text: raw.trim().to_string(),
    }
}

pub(super) fn handle_body_emp_persona(action: EmpCommands, storage: &Storage) -> Result<()> {
    match action {
        EmpCommands::ExecSummary {
            window,
            hour_rate,
            mins_per_ticket,
            usd_per_1m_tokens,
            json,
        } => {
            let report = build_exec_summary(
                storage,
                &window,
                Some(ExecEconomicsAssumptions {
                    human_hour_rate_usd: hour_rate,
                    est_human_mins_per_ticket: mins_per_ticket,
                    usd_per_1m_tokens,
                }),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "👔 CEO 经营摘要 (window={}): employees={}/{} tickets={} net_roi=${:.2} ({:.2}x) cost/ticket=${:.2}",
                    report.window,
                    report.active_employees,
                    report.total_employees,
                    report.total_closed_tickets,
                    report.net_roi_usd,
                    report.roi_multiple,
                    report.cost_per_ticket_usd
                );
                println!(
                    "   风险敞口: high_autonomy={} expiring_24h={} vetoed_or_pip={} ({:.1}%) top_brain={} ({:.1}%) pending_hitl={} unverified_retro={}",
                    report.risk_exposure.active_high_autonomy_count,
                    report.risk_exposure.expiring_leases_24h,
                    report.risk_exposure.vetoed_or_pip_count,
                    report.risk_exposure.vetoed_or_pip_ratio * 100.0,
                    report.risk_exposure.single_brain_top_ref,
                    report.risk_exposure.single_brain_concentration_pct,
                    report.risk_exposure.pending_hitl_count,
                    report.risk_exposure.unverified_self_retro_count
                );
                for rec in &report.top_recommendations {
                    println!("   - {rec}");
                }
            }
        }
        EmpCommands::HrFunnel { window, json } => {
            let report = build_hr_funnel_report(storage, &window)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "🧑‍💼 HR 人才漏斗 (window={}): total={} review_coverage={:.1}% active_pip={} pip_ready={} calibration_alerts={}",
                    report.window,
                    report.total_employees,
                    report.review_coverage_pct,
                    report.active_pip_count,
                    report.pip_ready_count,
                    report.calibration_alert_count
                );
                for s in &report.stages {
                    println!("   - [{}] {}: {}", s.stage, s.label, s.count);
                }
            }
        }
        EmpCommands::PipStart {
            id,
            owner,
            reason,
            target_kpi,
            require_zero_redlines,
            min_tickets,
            min_followup_improved,
            due_days,
            json,
        } => {
            let plan = create_pip_plan(
                storage,
                &id,
                &PipPlanCreateInput {
                    owner,
                    reason,
                    target_min_kpi: target_kpi,
                    require_zero_redlines,
                    min_closed_tickets: min_tickets,
                    min_followup_improved,
                    due_days,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            } else {
                println!(
                    "✅ 已创建 PIP 计划: {} (deid={}, due_at={}, target_kpi>={:.1})",
                    plan.pip_id, plan.deid, plan.due_at, plan.target_min_kpi
                );
            }
        }
        EmpCommands::PipStatus { id, window, json } => {
            let active = get_active_pip_evaluation(storage, &id, &window)?;
            let history = list_pip_plans(storage, &id)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "active": active,
                        "history": history,
                    }))?
                );
            } else if let Some(eval) = active {
                println!(
                    "📋 PIP 评估 {}: criteria_met={} action={} kpi={:.1} redlines={} tickets={} improved_followups={}",
                    eval.plan.pip_id,
                    eval.criteria_met,
                    eval.recommended_action,
                    eval.current_kpi,
                    eval.current_redlines,
                    eval.current_closed_tickets,
                    eval.current_followup_improved
                );
                for b in &eval.blockers {
                    println!("   - 阻断: {b}");
                }
            } else {
                println!("（当前无进行中的 PIP 计划，历史记录 {} 条）", history.len());
            }
        }
        EmpCommands::PipClose {
            id,
            pip_id,
            outcome,
            note,
            json,
        } => {
            let plan = close_pip_plan(storage, &id, &pip_id, &outcome, &note)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            } else {
                println!(
                    "✅ 已结案 PIP 计划: {} (deid={}, status={})",
                    plan.pip_id, plan.deid, plan.status
                );
            }
        }
        EmpCommands::SelfRetro { id, window, json } => {
            let packet = build_self_retro_packet(storage, &id, &window)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&packet)?);
            } else {
                println!(
                    "🪞 数字员工自省证据包 {} (window={}): kpi={:.1} vetoed={} red_kr={} evidences={} clusters={} active_commitments={}",
                    packet.deid,
                    packet.window,
                    packet.kpi_overall,
                    packet.okr_vetoed,
                    packet.red_kr_count,
                    packet.evidence_ledger.len(),
                    packet.root_cause_clusters.len(),
                    packet.active_commitments.len()
                );
                for c in &packet.root_cause_clusters {
                    println!("   - 根因聚类 [{}]: {} 次 ({})", c.category, c.count, c.suggested_focus);
                }
                for f in &packet.commitment_followups {
                    println!(
                        "   - 承诺履约 [{}]: {} -> {} ({})",
                        f.status, f.baseline_count, f.current_count, f.rule_text
                    );
                }
            }
        }
        EmpCommands::RetroCommit {
            id,
            window,
            well,
            wrong,
            evidence_refs,
            root_causes,
            commits,
            json,
        } => {
            let input = SelfRetroCommitInput {
                window,
                what_went_well: well,
                what_went_wrong: wrong,
                evidence_refs,
                root_causes,
                next_shift_commitments: commits
                    .iter()
                    .map(|raw| parse_commitment_draft(raw))
                    .collect(),
            };
            let rec = commit_self_retro(storage, &id, &input)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!(
                    "✅ 已落账自我复盘 {}: verified_refs={} unverified_refs={} unverified_claims={} commitments={}",
                    rec.retro_id,
                    rec.verified_evidence_refs.len(),
                    rec.unverified_evidence_refs.len(),
                    rec.unverified_claims_count,
                    rec.next_shift_commitments.len()
                );
            }
        }
        EmpCommands::RetroList { id, limit, json } => {
            let items = list_self_retros(storage, &id, limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else if items.is_empty() {
                println!("（暂无自我复盘记录）");
            } else {
                for rec in &items {
                    println!(
                        "{} {} verified={} unverified={} commitments={}",
                        rec.committed_at,
                        rec.retro_id,
                        rec.verified_evidence_refs.len(),
                        rec.unverified_claims_count,
                        rec.next_shift_commitments.len()
                    );
                }
            }
        }
        _ => {}
    }
    Ok(())
}
