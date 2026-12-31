//! MCP 数字员工名片、值班交接、岗位包与进化候选处理器。
//!
//! 映射关系（挂接于 `body_handoff` / `body_governance` / `body_state`）：
//! - `emp_card`         -> `build_employee_agent_card`
//! - `shift_dispatch`   -> `dispatch_employee_shift`
//! - `shift_complete`   -> `complete_employee_shift`
//! - `emp_self_retro`   -> `build_self_retro_packet`
//! - `emp_retro_commit` -> `commit_self_retro`
//! - `emp_exec_summary` -> `build_exec_summary`
//! - `emp_hr_funnel`    -> `build_hr_funnel_report`
//! - `role_list`        -> `list_roles_projection`
//! - `role_recall`      -> `recall_for_role`
//! - `issue_candidates` -> `IssueFlywheelEngine::collect_candidates` + `ProductEvolutionEngine::evaluate` (`action_counts` 兼容)
//! - `issue_draft`      -> `IssueFlywheelEngine::build_draft` (含 `<=2KiB` 隔离润色包)
//! - `issue_mark`       -> `record_issue_mark` (`kernel_event_log/issue_flywheel_state`)

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use crate::body::employee_exec::{build_exec_summary, ExecEconomicsAssumptions};
use crate::body::employee_hr_ops::build_hr_funnel_report;
use crate::body::employee_self_retro::{
    build_self_retro_packet, commit_self_retro, CommitmentDraft, SelfRetroCommitInput,
};
use crate::body::employee_shift::{
    build_employee_agent_card, complete_employee_shift, dispatch_employee_shift,
    ShiftCompleteRequest, ShiftDispatchRequest,
};
use crate::config::Config;
use crate::ecosystem::role_pack_ops::recall_for_role;
use crate::ecosystem::role_pack_studio::list_roles_projection;
use crate::feedback::issue_flywheel::{
    record_issue_mark, IssueCandidatesOptions, IssueDraftOptions, IssueFlywheelEngine,
    IssueLedgerEntry, IssueMarkStatus, PrivacyTier, DEFAULT_GITHUB_REPO, DEFAULT_ISSUE_COOLDOWN_DAYS,
};
use crate::feedback::product_evolution::ProductEvolutionEngine;
use crate::storage::Storage;

use super::{arg_bool, arg_str_any_trimmed, arg_str_trimmed, arg_u64, arg_usize, pretty_json};

fn parse_str_vec(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn dispatch_workforce_action(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Option<Result<String>> {
    let res = match action {
        "emp_card" => handle_emp_card(storage, args),
        "shift_dispatch" => handle_shift_dispatch(storage, args),
        "shift_complete" => handle_shift_complete(storage, args),
        "emp_self_retro" => handle_emp_self_retro(storage, args),
        "emp_retro_commit" => handle_emp_retro_commit(storage, args),
        "emp_exec_summary" => handle_emp_exec_summary(storage, args),
        "emp_hr_funnel" => handle_emp_hr_funnel(storage, args),
        "role_list" => handle_role_list(storage),
        "role_recall" => handle_role_recall(storage, args),
        "issue_candidates" => handle_issue_candidates(storage, args),
        "issue_draft" => handle_issue_draft(storage, args),
        "issue_mark" => handle_issue_mark(storage, args),
        _ => return None,
    };
    Some(res)
}

fn handle_emp_card(storage: &Storage, args: &Value) -> Result<String> {
    let Some(employee_id) = arg_str_any_trimmed(args, &["employee_id", "deid", "target"]) else {
        bail!("action=emp_card 缺少必填参数 employee_id");
    };
    let cfg = Config::load_effective_or_default();
    let card = build_employee_agent_card(&cfg, storage, employee_id)?;
    pretty_json(&card)
}

fn handle_shift_dispatch(storage: &Storage, args: &Value) -> Result<String> {
    let Some(employee_id) = arg_str_any_trimmed(args, &["employee_id", "deid", "target"]) else {
        bail!("action=shift_dispatch 缺少必填参数 employee_id");
    };
    let Some(task_id) = arg_str_trimmed(args, "task_id") else {
        bail!("action=shift_dispatch 缺少必填参数 task_id");
    };
    let req = ShiftDispatchRequest {
        task_id: task_id.to_string(),
        ticket_ref: arg_str_trimmed(args, "ticket_ref").map(str::to_string),
        summary: arg_str_any_trimmed(args, &["summary", "goal_summary", "note"])
            .unwrap_or("")
            .to_string(),
        ttl_secs: args.get("ttl_secs").and_then(|v| v.as_u64()),
        delegate_to: arg_str_any_trimmed(args, &["delegate_to", "child_agent"]).map(str::to_string),
        allowed_tools: parse_str_vec(args, "allowed_tools"),
        allowed_paths: parse_str_vec(args, "allowed_paths"),
    };
    let cfg = Config::load_effective_or_default();
    let result = dispatch_employee_shift(&cfg, storage, employee_id, &req)?;
    pretty_json(&result)
}

fn handle_shift_complete(storage: &Storage, args: &Value) -> Result<String> {
    let Some(employee_id) = arg_str_any_trimmed(args, &["employee_id", "deid", "target"]) else {
        bail!("action=shift_complete 缺少必填参数 employee_id");
    };
    let Some(task_id) = arg_str_trimmed(args, "task_id") else {
        bail!("action=shift_complete 缺少必填参数 task_id");
    };
    let fencing_token = arg_u64(args, "fencing_token", 0);
    if fencing_token == 0 {
        bail!("action=shift_complete 缺少必填参数 fencing_token（必须 >= 1）");
    }
    let req = ShiftCompleteRequest {
        task_id: task_id.to_string(),
        fencing_token,
        session_id: arg_str_trimmed(args, "session_id").map(str::to_string),
        ticket_ref: arg_str_trimmed(args, "ticket_ref").map(str::to_string),
        modified_files: parse_str_vec(args, "modified_files"),
        contract_id: arg_str_any_trimmed(args, &["contract_id", "parent_contract_id"])
            .map(str::to_string),
        summary: arg_str_any_trimmed(args, &["summary", "note"])
            .unwrap_or("")
            .to_string(),
    };
    let cfg = Config::load_effective_or_default();
    let result = complete_employee_shift(&cfg, storage, employee_id, &req)?;
    pretty_json(&result)
}

fn handle_emp_self_retro(storage: &Storage, args: &Value) -> Result<String> {
    let Some(employee_id) = arg_str_any_trimmed(args, &["employee_id", "deid", "target"]) else {
        bail!("action=emp_self_retro 缺少必填参数 employee_id");
    };
    let window = arg_str_trimmed(args, "window").unwrap_or("7d");
    let packet = build_self_retro_packet(storage, employee_id, window)?;
    pretty_json(&packet)
}

fn parse_commitment_drafts(args: &Value) -> Vec<CommitmentDraft> {
    let Some(arr) = args.get("next_shift_commitments").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            if let Some(obj) = item.as_object() {
                let target_category = obj
                    .get("target_category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("general")
                    .to_string();
                let rule_text = obj
                    .get("rule_text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if rule_text.is_empty() {
                    None
                } else {
                    Some(CommitmentDraft {
                        target_category,
                        rule_text,
                    })
                }
            } else if let Some(raw) = item.as_str() {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if let Some((cat, rule)) = trimmed.split_once(':') {
                    Some(CommitmentDraft {
                        target_category: cat.trim().to_string(),
                        rule_text: rule.trim().to_string(),
                    })
                } else {
                    Some(CommitmentDraft {
                        target_category: "general".to_string(),
                        rule_text: trimmed.to_string(),
                    })
                }
            } else {
                None
            }
        })
        .collect()
}

fn handle_emp_retro_commit(storage: &Storage, args: &Value) -> Result<String> {
    let Some(employee_id) = arg_str_any_trimmed(args, &["employee_id", "deid", "target"]) else {
        bail!("action=emp_retro_commit 缺少必填参数 employee_id");
    };
    let window = arg_str_trimmed(args, "window").unwrap_or("7d").to_string();
    let input = SelfRetroCommitInput {
        window,
        what_went_well: parse_str_vec(args, "what_went_well"),
        what_went_wrong: parse_str_vec(args, "what_went_wrong"),
        evidence_refs: parse_str_vec(args, "evidence_refs"),
        root_causes: parse_str_vec(args, "root_causes"),
        next_shift_commitments: parse_commitment_drafts(args),
    };
    let rec = commit_self_retro(storage, employee_id, &input)?;
    pretty_json(&rec)
}

fn handle_emp_exec_summary(storage: &Storage, args: &Value) -> Result<String> {
    let window = arg_str_trimmed(args, "window").unwrap_or("7d");
    let defaults = ExecEconomicsAssumptions::default();
    let assumptions = ExecEconomicsAssumptions {
        human_hour_rate_usd: args
            .get("human_hour_rate_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(defaults.human_hour_rate_usd),
        est_human_mins_per_ticket: args
            .get("est_human_mins_per_ticket")
            .and_then(|v| v.as_f64())
            .unwrap_or(defaults.est_human_mins_per_ticket),
        usd_per_1m_tokens: args
            .get("usd_per_1m_tokens")
            .and_then(|v| v.as_f64())
            .unwrap_or(defaults.usd_per_1m_tokens),
    };
    let report = build_exec_summary(storage, window, Some(assumptions))?;
    pretty_json(&report)
}

fn handle_emp_hr_funnel(storage: &Storage, args: &Value) -> Result<String> {
    let window = arg_str_trimmed(args, "window").unwrap_or("7d");
    let report = build_hr_funnel_report(storage, window)?;
    pretty_json(&report)
}

fn handle_role_list(storage: &Storage) -> Result<String> {
    let projection = list_roles_projection(storage)?;
    pretty_json(&projection)
}

fn handle_role_recall(storage: &Storage, args: &Value) -> Result<String> {
    let Some(role_id) = arg_str_any_trimmed(args, &["role_id", "target"]) else {
        bail!("action=role_recall 缺少必填参数 role_id（或 target）");
    };
    let query = arg_str_any_trimmed(args, &["query", "content"]).unwrap_or("");
    let limit = arg_usize(args, "limit", 10).clamp(1, 100);
    let include_superseded = arg_bool(args, "include_superseded", false);
    let report = recall_for_role(storage, role_id, query, limit, include_superseded)?;
    pretty_json(&report)
}

fn handle_issue_candidates(storage: &Storage, args: &Value) -> Result<String> {
    let window = arg_str_trimmed(args, "window").unwrap_or("14d");
    let limit = arg_usize(args, "limit", 50).clamp(1, 200);
    let history = arg_usize(args, "history", 10).clamp(1, 100);
    let min_count = arg_usize(args, "min_count", 1).max(1);
    let tier = arg_str_trimmed(args, "tier")
        .and_then(PrivacyTier::parse_str)
        .unwrap_or(PrivacyTier::L1);
    let category_filter = arg_str_trimmed(args, "category").map(str::to_string);
    let repo = arg_str_trimmed(args, "repo")
        .unwrap_or(DEFAULT_GITHUB_REPO)
        .to_string();
    let include_reported = arg_bool(args, "include_reported", false);

    let cfg = Config::load_effective_or_default();
    let flywheel = IssueFlywheelEngine::collect_candidates(
        storage,
        &cfg,
        &IssueCandidatesOptions {
            window: window.to_string(),
            min_count,
            tier,
            category_filter,
            repo,
            include_reported,
        },
    )?;

    let report = ProductEvolutionEngine::evaluate(storage, window, history);
    let mut action_counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in &report.adoption.items {
        *action_counts
            .entry(item.recommended_action.clone())
            .or_insert(0) += 1;
    }

    let total_candidates = flywheel.candidates.len();
    let candidates: Vec<_> = flywheel.candidates.into_iter().take(limit).collect();

    pretty_json(&json!({
        "schema_version": flywheel.schema_version,
        "flywheel_version": flywheel.flywheel_version,
        "window": flywheel.window,
        "generated_at": flywheel.generated_at,
        "min_count": flywheel.min_count,
        "privacy_tier": flywheel.privacy_tier,
        "zero_token_guarantee": flywheel.zero_token_guarantee,
        "privacy_audit": flywheel.privacy_audit,
        "suppressed_below_threshold": flywheel.suppressed_below_threshold,
        "suppressed_cooldown_or_muted": flywheel.suppressed_cooldown_or_muted,
        "self_observability": flywheel.self_observability,
        "action_counts": action_counts,
        "total_candidates": total_candidates,
        "candidates": candidates,
        "signals_count": report.signals.len(),
        "signals": report.signals.iter().take(limit).collect::<Vec<_>>(),
    }))
}

fn handle_issue_draft(storage: &Storage, args: &Value) -> Result<String> {
    let window = arg_str_trimmed(args, "window").unwrap_or("14d").to_string();
    let min_count = arg_usize(args, "min_count", 1).max(1);
    let fingerprint = arg_str_any_trimmed(args, &["fingerprint", "target"]).map(str::to_string);
    let repo = arg_str_trimmed(args, "repo")
        .unwrap_or(DEFAULT_GITHUB_REPO)
        .to_string();
    let include_llm_bundle = arg_bool(args, "llm_bundle", true);
    let include_reported = arg_bool(args, "include_reported", true);
    let cfg = Config::load_effective_or_default();
    let draft = IssueFlywheelEngine::build_draft(
        storage,
        &cfg,
        &IssueDraftOptions {
            window,
            min_count,
            fingerprint,
            repo,
            out_path: None,
            include_llm_bundle,
            include_reported,
        },
    )?;
    pretty_json(&draft)
}

fn handle_issue_mark(storage: &Storage, args: &Value) -> Result<String> {
    let Some(fingerprint) = arg_str_any_trimmed(args, &["fingerprint", "target"]) else {
        bail!("action=issue_mark 缺少必填参数 fingerprint（或 target）");
    };
    let Some(raw_status) = arg_str_any_trimmed(args, &["decision", "status"]) else {
        bail!("action=issue_mark 缺少必填参数 decision/status（reported | commented_plus_one | muted | reset）");
    };
    let status = IssueMarkStatus::parse_str(raw_status).ok_or_else(|| {
        anyhow::anyhow!(
            "非法状态 '{}': 仅支持 reported | commented_plus_one | muted | reset",
            raw_status
        )
    })?;
    let note = arg_str_any_trimmed(args, &["note", "reason", "content"]).unwrap_or("");
    let issue_number = args.get("issue_number").and_then(|v| v.as_u64());
    let issue_url = arg_str_trimmed(args, "issue_url").map(str::to_string);
    let cooldown_days = args
        .get("cooldown_days")
        .and_then(|v| v.as_i64())
        .unwrap_or(DEFAULT_ISSUE_COOLDOWN_DAYS);
    let entry = IssueLedgerEntry::new(
        fingerprint,
        status,
        env!("CARGO_PKG_VERSION"),
        issue_number,
        issue_url,
        note,
        cooldown_days,
    );
    let saved = record_issue_mark(storage, entry)?;
    pretty_json(&saved)
}
