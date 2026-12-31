use anyhow::Result;

use agent_body::body::employee_review::{
    compute_fleet_calibration, list_performance_reviews, open_performance_review,
    submit_manager_review, submit_peer_review, submit_self_review, OpenReviewInput,
    ReviewCycleKind, ReviewGrade, SelfReviewClaimInput, SubmitManagerReviewInput,
    SubmitPeerReviewInput, SubmitSelfReviewInput,
};
use agent_body::storage::Storage;

use crate::cli_emp_args::EmpCommands;

pub(super) fn handle_body_emp_review(action: EmpCommands, storage: &Storage) -> Result<()> {
    match action {
        EmpCommands::ReviewStart {
            id,
            period,
            cycle_kind,
            peer,
            opened_by,
            json,
        } => {
            let rec = open_performance_review(
                storage,
                &OpenReviewInput {
                    id_or_alias: id,
                    period,
                    cycle_kind: ReviewCycleKind::parse_str(&cycle_kind)?,
                    since: None,
                    until: None,
                    opened_by,
                    invited_peers: peer,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!(
                    "✅ 已开启考评周期: {} ({}) | 冻结客观结果分={:.2} | veto={}",
                    rec.deid,
                    rec.period,
                    rec.frozen_evidence.objective_outcome_score,
                    rec.frozen_evidence.veto_triggered
                );
            }
        }
        EmpCommands::ReviewSelf {
            id,
            period,
            grade,
            claim,
            evidence,
            rca,
            json,
        } => {
            let rec = submit_self_review(
                storage,
                &SubmitSelfReviewInput {
                    id_or_alias: id,
                    period,
                    submitted_by: None,
                    proposed_grade: ReviewGrade::parse_str(&grade)?,
                    claims: vec![SelfReviewClaimInput {
                        summary: claim,
                        evidence_refs: evidence,
                    }],
                    missed_targets_rca: rca,
                    fde_support_requests: Vec::new(),
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else if let Some(sr) = &rec.self_review {
                println!(
                    "✅ 已提交自评: {} ({}) | 建议={} | 已核验={} 未核验={}",
                    rec.deid,
                    rec.period,
                    sr.proposed_grade.as_str(),
                    sr.verified_claim_count,
                    sr.unverified_claim_count
                );
            }
        }
        EmpCommands::ReviewPeer {
            id,
            period,
            reviewer,
            case_ref,
            accuracy,
            sla,
            handoff,
            safety,
            strengths,
            improvements,
            json,
        } => {
            let rec = submit_peer_review(
                storage,
                &SubmitPeerReviewInput {
                    id_or_alias: id,
                    period,
                    reviewer_id: reviewer,
                    reviewer_role: None,
                    evidence_case_ref: case_ref,
                    outcome_accuracy: accuracy,
                    sla_reliability: sla,
                    handoff_clarity: handoff,
                    zero_collateral_damage: safety,
                    strengths,
                    improvements,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else {
                println!(
                    "✅ 已提交横评: {} ({}) | 当前横评均分={:?} (份数={})",
                    rec.deid,
                    rec.period,
                    rec.peer_avg_score,
                    rec.peer_reviews.len()
                );
            }
        }
        EmpCommands::ReviewManager {
            id,
            period,
            manager,
            grade,
            score,
            rationale,
            finalize,
            hitl,
            json,
        } => {
            let rec = submit_manager_review(
                storage,
                &SubmitManagerReviewInput {
                    id_or_alias: id,
                    period,
                    manager_id: manager,
                    manager_score_100: score,
                    final_grade: ReviewGrade::parse_str(&grade)?,
                    rationale,
                    finalize,
                    submit_hitl_proposal: hitl,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec)?);
            } else if let Some(mr) = &rec.manager_review {
                println!(
                    "✅ 已完成主管定级: {} ({}) | 等级={} | 综合分={:.2} | locked={} | hitl={:?}",
                    rec.deid,
                    rec.period,
                    mr.final_grade.as_str(),
                    mr.composite_score,
                    mr.finalized,
                    mr.hitl_request_id
                );
            }
        }
        EmpCommands::ReviewList {
            id,
            period,
            viewer,
            json,
        } => {
            let list = list_performance_reviews(storage, &id, period.as_deref(), Some(&viewer))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else if list.is_empty() {
                println!("（暂无考评记录）");
            } else {
                for r in &list {
                    let grade = r
                        .manager_review
                        .as_ref()
                        .map(|m| m.final_grade.as_str())
                        .unwrap_or("-");
                    println!(
                        "{} period={} status={:?} obj={:.1} peer={:?} grade={} drifts={}",
                        r.deid,
                        r.period,
                        r.status,
                        r.frozen_evidence.objective_outcome_score,
                        r.peer_avg_score,
                        grade,
                        r.drift_alerts.len()
                    );
                }
            }
        }
        EmpCommands::Calibration {
            period,
            rubric,
            rubric_file,
            im_card,
            json,
        } => {
            let summary = compute_fleet_calibration(storage, period.as_deref())?;
            let use_adapter = rubric.is_some() || rubric_file.is_some() || im_card.is_some();
            if !use_adapter {
                if json {
                    println!("{}", serde_json::to_string_pretty(&summary)?);
                } else {
                    println!(
                        "📊 团队绝对结果校准汇总 (period={}, 强制271关闭={}): 总考评={} 已定级={} 分布={:?} 偏差告警={}",
                        summary.period,
                        summary.forced_ranking_disabled,
                        summary.total_reviews,
                        summary.finalized_count,
                        summary.grade_distribution,
                        summary.total_drift_alerts
                    );
                }
            } else {
                let cfg = if let Some(path) = rubric_file.as_deref() {
                    let raw = std::fs::read_to_string(path)?;
                    ext_workforce_hr_adapter::rubric::load_rubric_from_toml(&raw)?
                } else {
                    let rid = rubric.as_deref().unwrap_or("alibaba_375");
                    ext_workforce_hr_adapter::rubric::load_rubric_by_id(rid)?
                };
                let rows: Vec<ext_workforce_hr_adapter::rubric::RubricInputRow> = summary
                    .rows
                    .iter()
                    .map(|r| ext_workforce_hr_adapter::rubric::RubricInputRow {
                        deid: r.deid.clone(),
                        badge: r.badge.clone(),
                        display_name: r.display_name.clone(),
                        role_family: r.role_family.clone(),
                        brain_ref: r.brain_ref.clone(),
                        objective_outcome_score: r.objective_outcome_score,
                        peer_avg_score: r.peer_avg_score,
                        composite_score: r.composite_score,
                        veto_triggered: r.veto_triggered,
                        drift_alert_count: r.drift_alert_count,
                    })
                    .collect();
                let projection = ext_workforce_hr_adapter::rubric::evaluate_calibration_batch(
                    &cfg,
                    &summary.period,
                    &rows,
                );
                let rendered_card = if let Some(ch_raw) = im_card.as_deref() {
                    let ch = ext_workforce_hr_adapter::im_cards::ImChannel::parse_str(ch_raw)?;
                    let secret = std::env::var("AGENT_BODY_IM_WEBHOOK_SECRET").ok();
                    let ts = match ch {
                        ext_workforce_hr_adapter::im_cards::ImChannel::Feishu => {
                            chrono::Utc::now().timestamp()
                        }
                        ext_workforce_hr_adapter::im_cards::ImChannel::DingTalk => {
                            chrono::Utc::now().timestamp_millis()
                        }
                    };
                    Some(ext_workforce_hr_adapter::im_cards::render_calibration_card(
                        ch,
                        &projection,
                        ts,
                        secret.as_deref(),
                    ))
                } else {
                    None
                };
                if json {
                    let mut out = serde_json::json!(summary);
                    if let Some(obj) = out.as_object_mut() {
                        obj.insert("rubric_projection".to_string(), serde_json::json!(projection));
                        if let Some(card) = rendered_card {
                            obj.insert("im_card".to_string(), card);
                        }
                    }
                    println!("{}", serde_json::to_string_pretty(&out)?);
                } else {
                    println!(
                        "📊 团队校准模板映射 [{}] (period={}, 强制271关闭={}): 人数={} 红线封顶={} Goodhart={} 分布={:?}",
                        projection.rubric_id,
                        projection.period,
                        projection.forced_ranking_disabled,
                        projection.total_employees,
                        projection.veto_capped_count,
                        projection.goodhart_penalized_count,
                        projection.grade_distribution
                    );
                    if let Some(card) = rendered_card {
                        println!("{}", serde_json::to_string_pretty(&card)?);
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

pub(super) fn handle_body_emp_shift(
    action: EmpCommands,
    cfg: &agent_body::config::Config,
    storage: &Storage,
) -> Result<()> {
    use agent_body::body::employee_shift::{
        build_employee_agent_card, complete_employee_shift, dispatch_employee_shift,
        ShiftCompleteRequest, ShiftDispatchRequest,
    };
    match action {
        EmpCommands::Card { id, json } => {
            let card = build_employee_agent_card(cfg, storage, &id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&card)?);
            } else {
                println!(
                    "🪪 {} ({}) | lifecycle={} autonomy={} role={} caps={}",
                    card.deid,
                    card.display_name,
                    card.lifecycle,
                    card.autonomy_level,
                    card.role_id.as_deref().unwrap_or("-"),
                    card.capabilities.join(",")
                );
            }
        }
        EmpCommands::ShiftDispatch {
            id,
            task_id,
            ticket,
            summary,
            ttl_secs,
            delegate_to,
            allowed_tools,
            allowed_paths,
            json,
        } => {
            let res = dispatch_employee_shift(
                cfg,
                storage,
                &id,
                &ShiftDispatchRequest {
                    task_id,
                    ticket_ref: ticket,
                    summary,
                    ttl_secs,
                    delegate_to,
                    allowed_tools,
                    allowed_paths,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "✅ 已派发值班任务: {} | deid={} task={} fencing_token={} tier={}",
                    res.shift_id, res.deid, res.task_id, res.fencing_token, res.effective_tier
                );
            }
        }
        EmpCommands::ShiftComplete {
            id,
            task_id,
            fencing_token,
            session_id,
            ticket,
            files,
            contract_id,
            summary,
            json,
        } => {
            let res = complete_employee_shift(
                cfg,
                storage,
                &id,
                &ShiftCompleteRequest {
                    task_id,
                    fencing_token,
                    session_id,
                    ticket_ref: ticket,
                    modified_files: files,
                    contract_id,
                    summary,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "✅ 已完工交接: deid={} task={} token={} receipt={} valid={}",
                    res.deid,
                    res.task_id,
                    res.fencing_token,
                    res.receipt.receipt_id,
                    res.verification.valid
                );
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
