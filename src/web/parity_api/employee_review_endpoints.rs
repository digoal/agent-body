//! RFC 34: 数字员工三位一体绩效考评与校准 Web REST 端点。
//!
//! - `GET  /api/v1/body/employees/calibration?period=`
//! - `GET  /api/v1/body/employees/:id/reviews?period=&viewer=`
//! - `POST /api/v1/body/employees/:id/reviews`
//! - `POST /api/v1/body/employees/:id/reviews/self`
//! - `POST /api/v1/body/employees/:id/reviews/peer`
//! - `POST /api/v1/body/employees/:id/reviews/manager`

use serde::Deserialize;
use serde_json::json;

use crate::body::employee_review::{
    compute_fleet_calibration, list_performance_reviews, open_performance_review,
    submit_manager_review, submit_peer_review, submit_self_review, OpenReviewInput,
    ReviewCycleKind, ReviewGrade, SelfReviewClaimInput, SubmitManagerReviewInput,
    SubmitPeerReviewInput, SubmitSelfReviewInput,
};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

use super::check_auth;
use super::employee_endpoints::opt_query;

#[derive(Debug, Default, Deserialize)]
struct OpenReviewBody {
    period: String,
    cycle_kind: Option<String>,
    since: Option<String>,
    until: Option<String>,
    opened_by: Option<String>,
    #[serde(default)]
    invited_peers: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SelfClaimBody {
    summary: String,
    #[serde(default)]
    evidence_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SelfReviewBody {
    period: String,
    submitted_by: Option<String>,
    proposed_grade: String,
    #[serde(default)]
    claims: Vec<SelfClaimBody>,
    #[serde(default)]
    missed_targets_rca: String,
    #[serde(default)]
    fde_support_requests: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct PeerReviewBody {
    period: String,
    reviewer_id: String,
    reviewer_role: Option<String>,
    evidence_case_ref: String,
    outcome_accuracy: f64,
    sla_reliability: f64,
    handoff_clarity: f64,
    zero_collateral_damage: f64,
    #[serde(default)]
    strengths: String,
    #[serde(default)]
    improvements: String,
}

#[derive(Debug, Default, Deserialize)]
struct ManagerReviewBody {
    period: String,
    manager_id: String,
    manager_score_100: Option<f64>,
    final_grade: String,
    #[serde(default)]
    rationale: String,
    #[serde(default = "default_true")]
    finalize: bool,
    #[serde(default)]
    submit_hitl_proposal: bool,
}

fn default_true() -> bool {
    true
}

pub(super) fn handle_fleet_calibration(req: &HttpRequest, storage: &Storage) -> HttpResponse {
    let summary = match compute_fleet_calibration(storage, opt_query(req, "period")) {
        Ok(s) => s,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };

    let rubric_q = opt_query(req, "rubric");
    let card_q = opt_query(req, "card");
    if rubric_q.is_none() && card_q.is_none() {
        return WebResponse::success(json!(summary));
    }

    let rubric_id = rubric_q.unwrap_or("alibaba_375");
    let rubric_cfg = match ext_workforce_hr_adapter::rubric::load_rubric_by_id(rubric_id) {
        Ok(cfg) => cfg,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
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
        &rubric_cfg,
        &summary.period,
        &rows,
    );

    let mut payload = json!(summary);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("rubric_projection".to_string(), json!(projection));
        if let Some(card_raw) = card_q {
            let channel = match ext_workforce_hr_adapter::im_cards::ImChannel::parse_str(card_raw) {
                Ok(ch) => ch,
                Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
            };
            let secret = std::env::var("AGENT_BODY_IM_WEBHOOK_SECRET").ok();
            let ts = match channel {
                ext_workforce_hr_adapter::im_cards::ImChannel::Feishu => {
                    chrono::Utc::now().timestamp()
                }
                ext_workforce_hr_adapter::im_cards::ImChannel::DingTalk => {
                    chrono::Utc::now().timestamp_millis()
                }
            };
            let card = ext_workforce_hr_adapter::im_cards::render_calibration_card(
                channel,
                &projection,
                ts,
                secret.as_deref(),
            );
            obj.insert("im_card".to_string(), card);
        }
    }

    WebResponse::success(payload)
}

pub(super) fn handle_reviews_list(
    req: &HttpRequest,
    storage: &Storage,
    emp_id: &str,
) -> HttpResponse {
    match list_performance_reviews(
        storage,
        emp_id,
        opt_query(req, "period"),
        opt_query(req, "viewer"),
    ) {
        Ok(reviews) => WebResponse::success(json!({
            "deid": emp_id,
            "total": reviews.len(),
            "reviews": reviews,
        })),
        Err(e) => WebResponse::error(StatusCode::NOT_FOUND, &e.to_string()),
    }
}

pub(super) fn handle_review_open(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: OpenReviewBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let cycle_kind = match body.cycle_kind.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match ReviewCycleKind::parse_str(raw) {
            Ok(k) => k,
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        },
        _ => ReviewCycleKind::Monthly,
    };
    match open_performance_review(
        storage,
        &OpenReviewInput {
            id_or_alias: emp_id.to_string(),
            period: body.period,
            cycle_kind,
            since: body.since,
            until: body.until,
            opened_by: body.opened_by,
            invited_peers: body.invited_peers,
        },
    ) {
        Ok(rec) => WebResponse::success(json!(rec)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub(super) fn handle_review_self(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: SelfReviewBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let proposed_grade = match ReviewGrade::parse_str(&body.proposed_grade) {
        Ok(g) => g,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    let claims = body
        .claims
        .into_iter()
        .map(|c| SelfReviewClaimInput {
            summary: c.summary,
            evidence_refs: c.evidence_refs,
        })
        .collect();
    match submit_self_review(
        storage,
        &SubmitSelfReviewInput {
            id_or_alias: emp_id.to_string(),
            period: body.period,
            submitted_by: body.submitted_by,
            proposed_grade,
            claims,
            missed_targets_rca: body.missed_targets_rca,
            fde_support_requests: body.fde_support_requests,
        },
    ) {
        Ok(rec) => WebResponse::success(json!(rec)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub(super) fn handle_review_peer(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: PeerReviewBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    match submit_peer_review(
        storage,
        &SubmitPeerReviewInput {
            id_or_alias: emp_id.to_string(),
            period: body.period,
            reviewer_id: body.reviewer_id,
            reviewer_role: body.reviewer_role,
            evidence_case_ref: body.evidence_case_ref,
            outcome_accuracy: body.outcome_accuracy,
            sla_reliability: body.sla_reliability,
            handoff_clarity: body.handoff_clarity,
            zero_collateral_damage: body.zero_collateral_damage,
            strengths: body.strengths,
            improvements: body.improvements,
        },
    ) {
        Ok(rec) => WebResponse::success(json!(rec)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

pub(super) fn handle_review_manager(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    emp_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: ManagerReviewBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let final_grade = match ReviewGrade::parse_str(&body.final_grade) {
        Ok(g) => g,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    match submit_manager_review(
        storage,
        &SubmitManagerReviewInput {
            id_or_alias: emp_id.to_string(),
            period: body.period,
            manager_id: body.manager_id,
            manager_score_100: body.manager_score_100,
            final_grade,
            rationale: body.rationale,
            finalize: body.finalize,
            submit_hitl_proposal: body.submit_hitl_proposal,
        },
    ) {
        Ok(rec) => WebResponse::success(json!(rec)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
