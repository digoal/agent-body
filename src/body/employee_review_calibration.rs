//! RFC 34 子模块：偏差雷达、治理动作规划与团队绝对结果校准 (`employee_review_calibration`)
//!
//! 从 `employee_review.rs` 拆出，保持所有生产源文件严格 `< 1000L`。

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::body::employee_identity::{list_employees, DigitalEmployeeProfile};
use crate::body::employee_review::{
    load_all_reviews_raw, round2, CalibrationDriftAlert, FrozenEvidenceSnapshot,
    GovernanceActionPlan, PerformanceReviewRecord, ReviewGrade, ReviewStatus, SelfReviewRecord,
};
use crate::storage::Storage;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetCalibrationRow {
    pub deid: String,
    pub badge: String,
    pub display_name: String,
    pub role_family: String,
    pub brain_ref: String,
    pub period: String,
    pub status: ReviewStatus,
    pub objective_outcome_score: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_avg_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_grade: Option<ReviewGrade>,
    pub veto_triggered: bool,
    pub drift_alert_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetCalibrationSummary {
    pub period: String,
    pub forced_ranking_disabled: bool,
    pub evaluation_mode: String,
    pub total_reviews: usize,
    pub finalized_count: usize,
    pub grade_distribution: BTreeMap<String, usize>,
    pub avg_objective_score: f64,
    pub avg_peer_score: Option<f64>,
    pub avg_composite_score: Option<f64>,
    pub total_drift_alerts: usize,
    #[serde(default)]
    pub rows: Vec<FleetCalibrationRow>,
}

pub(crate) fn compute_drift_alerts(
    evidence: &FrozenEvidenceSnapshot,
    self_review: Option<&SelfReviewRecord>,
    peer_avg_score: Option<f64>,
) -> Vec<CalibrationDriftAlert> {
    let mut alerts = Vec::new();
    if let Some(sr) = self_review {
        let delta = round2(sr.proposed_grade.score_100() - evidence.objective_outcome_score);
        if delta >= 15.0 || sr.unverified_claim_count > 0 {
            let msg = if sr.unverified_claim_count > 0 {
                format!(
                    "自评存在 {} 条未核验证据声明，且自评与客观分差值为 {:+.1}",
                    sr.unverified_claim_count, delta
                )
            } else {
                format!(
                    "自评建议分显著高于客观结果分（偏差 {:+.1}），需防自我认知幻觉",
                    delta
                )
            };
            alerts.push(CalibrationDriftAlert {
                code: "self_inflation_risk".to_string(),
                severity: "warning".to_string(),
                message: msg,
                delta: Some(delta),
            });
        }
    }
    if let Some(peer_avg) = peer_avg_score {
        if evidence.objective_outcome_score >= 80.0 && peer_avg < 65.0 {
            alerts.push(CalibrationDriftAlert {
                code: "goodhart_externality_risk".to_string(),
                severity: "high".to_string(),
                message: format!(
                    "客观结果分 {:.1} 偏高但横评均值仅 {:.1}，警惕刷指标坑下游",
                    evidence.objective_outcome_score, peer_avg
                ),
                delta: Some(round2(evidence.objective_outcome_score - peer_avg)),
            });
        } else if evidence.objective_outcome_score < 65.0 && peer_avg >= 82.0 {
            alerts.push(CalibrationDriftAlert {
                code: "metric_misalignment_risk".to_string(),
                severity: "medium".to_string(),
                message: format!(
                    "客观结果分 {:.1} 偏低但横评认可度高达 {:.1}，建议 FDE 校准 OKR 指标口径",
                    evidence.objective_outcome_score, peer_avg
                ),
                delta: Some(round2(peer_avg - evidence.objective_outcome_score)),
            });
        }
    }
    alerts
}

pub(crate) fn build_governance_action_plan(
    grade: ReviewGrade,
    veto_triggered: bool,
    self_review: Option<&SelfReviewRecord>,
) -> GovernanceActionPlan {
    let fde_followups = self_review
        .map(|s| s.fde_support_requests.clone())
        .unwrap_or_default();
    if veto_triggered && matches!(grade, ReviewGrade::C | ReviewGrade::D) {
        return GovernanceActionPlan {
            action_kind: "tighten_lease_and_remediate".to_string(),
            recommended_lease_tier: "L0_OBSERVE".to_string(),
            summary: "因反指标/安全红线违约，建议回退至 L0_OBSERVE 并进入 FDE 补课与复核流程"
                .to_string(),
            fde_followups,
            requires_human_approval: true,
        };
    }
    match grade {
        ReviewGrade::S => GovernanceActionPlan {
            action_kind: "promote_autonomy_and_quota".to_string(),
            recommended_lease_tier: "L1_AUTONOMIC".to_string(),
            summary: "标杆结果达成：建议提交升级自治租约、扩大预算配额并沉淀标杆案例".to_string(),
            fde_followups,
            requires_human_approval: true,
        },
        ReviewGrade::A => GovernanceActionPlan {
            action_kind: "renew_and_expand_scope".to_string(),
            recommended_lease_tier: "L2_SUPERVISED".to_string(),
            summary: "结果优秀：建议续签当前租约并评估逐步扩大授权任务范围".to_string(),
            fde_followups,
            requires_human_approval: true,
        },
        ReviewGrade::B => GovernanceActionPlan {
            action_kind: "maintain_and_track".to_string(),
            recommended_lease_tier: "L2_SUPERVISED".to_string(),
            summary: "结果达标：维持自治等级，跟进下月行动项与持续优化".to_string(),
            fde_followups,
            requires_human_approval: true,
        },
        ReviewGrade::C => GovernanceActionPlan {
            action_kind: "tighten_lease_and_coach".to_string(),
            recommended_lease_tier: "L2_SUPERVISED".to_string(),
            summary: "待改进：建议收紧租约 TTL 并触发 FDE 补课与 pass^k 重考".to_string(),
            fde_followups,
            requires_human_approval: true,
        },
        ReviewGrade::D => GovernanceActionPlan {
            action_kind: "pip_shadow_or_brain_ab".to_string(),
            recommended_lease_tier: "L0_OBSERVE".to_string(),
            summary: "结果不合格：建议进入 pip_restricted、切回影子观察或发起换脑 A/B 实验"
                .to_string(),
            fde_followups,
            requires_human_approval: true,
        },
    }
}

pub fn compute_fleet_calibration(
    storage: &Storage,
    period: Option<&str>,
) -> Result<FleetCalibrationSummary> {
    let emps = list_employees(storage, None, None)?;
    let emp_map: BTreeMap<String, DigitalEmployeeProfile> = emps
        .into_iter()
        .map(|e| (e.deid.to_ascii_lowercase(), e))
        .collect();
    let all = load_all_reviews_raw(storage)?;
    let filter_p = period.map(str::trim).filter(|s| !s.is_empty());

    let mut latest_by_emp: BTreeMap<String, PerformanceReviewRecord> = BTreeMap::new();
    for r in all {
        if let Some(p) = filter_p {
            if !r.period.eq_ignore_ascii_case(p) {
                continue;
            }
        }
        latest_by_emp
            .entry(r.deid.to_ascii_lowercase())
            .or_insert(r);
    }

    let mut grade_distribution: BTreeMap<String, usize> = ["S", "A", "B", "C", "D"]
        .into_iter()
        .map(|g| (g.to_string(), 0usize))
        .collect();
    let mut rows = Vec::new();
    let mut obj_sum = 0.0;
    let mut peer_sum = 0.0;
    let mut peer_cnt = 0usize;
    let mut comp_sum = 0.0;
    let mut comp_cnt = 0usize;
    let mut finalized_count = 0usize;
    let mut total_drift_alerts = 0usize;

    for r in latest_by_emp.into_values() {
        let emp = emp_map.get(&r.deid.to_ascii_lowercase());
        let role_family = emp
            .map(|e| e.role_family.clone())
            .unwrap_or_else(|| "-".to_string());
        let brain_ref = emp
            .and_then(|e| e.current_brain.as_ref().map(|b| b.brain_ref.clone()))
            .unwrap_or_else(|| "-".to_string());
        obj_sum += r.frozen_evidence.objective_outcome_score;
        if let Some(pa) = r.peer_avg_score {
            peer_sum += pa;
            peer_cnt += 1;
        }
        let (comp, grade) = match r.manager_review {
            Some(ref mr) => {
                comp_sum += mr.composite_score;
                comp_cnt += 1;
                if mr.finalized {
                    finalized_count += 1;
                }
                *grade_distribution
                    .entry(mr.final_grade.as_str().to_string())
                    .or_insert(0) += 1;
                (Some(mr.composite_score), Some(mr.final_grade))
            }
            None => (None, None),
        };
        total_drift_alerts += r.drift_alerts.len();
        rows.push(FleetCalibrationRow {
            deid: r.deid,
            badge: r.badge,
            display_name: r.display_name,
            role_family,
            brain_ref,
            period: r.period,
            status: r.status,
            objective_outcome_score: r.frozen_evidence.objective_outcome_score,
            peer_avg_score: r.peer_avg_score,
            composite_score: comp,
            final_grade: grade,
            veto_triggered: r.frozen_evidence.veto_triggered,
            drift_alert_count: r.drift_alerts.len(),
        });
    }

    let total_reviews = rows.len();
    Ok(FleetCalibrationSummary {
        period: filter_p.unwrap_or("latest").to_string(),
        forced_ranking_disabled: true,
        evaluation_mode: "absolute_outcome_rubric_plus_benchmark_percentile".to_string(),
        total_reviews,
        finalized_count,
        grade_distribution,
        avg_objective_score: if total_reviews > 0 {
            round2(obj_sum / total_reviews as f64)
        } else {
            0.0
        },
        avg_peer_score: if peer_cnt > 0 {
            Some(round2(peer_sum / peer_cnt as f64))
        } else {
            None
        },
        avg_composite_score: if comp_cnt > 0 {
            Some(round2(comp_sum / comp_cnt as f64))
        } else {
            None
        },
        total_drift_alerts,
        rows,
    })
}
