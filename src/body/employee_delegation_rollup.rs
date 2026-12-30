//! RFC 33 M2 — 递归委托（Delegation）KPI 穿透聚合与子链风险上卷引擎。
//!
//! 关键防环不变量（CRITICAL ACYCLIC INVARIANT）：
//! - `rollup_delegation_tree` **绝不** 调用 `employee_okr_kpi::collect_employee_risks`；
//! - 所有子孙节点指标仅通过 `compute_employee_kpi` + `summarize_shadow_probation` + `evaluate_effective_autonomy` 计算；
//! - 通过 `visited: BTreeSet<String>` 显式检测委托环（`cycle_detected`）并限制最大深度（`1..=16`）。

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::body::employee_identity::{
    employee_match_identifiers, list_employees, require_employee,
};
use crate::body::employee_kpi_calc::compute_employee_kpi;
use crate::body::employee_lease::{evaluate_effective_autonomy, LeaseStatus};
use crate::body::employee_okr_kpi::RiskItem;
use crate::body::employee_shadow::{summarize_shadow_probation, ShadowReadinessPolicy};
use crate::coordination::delegation::{list_delegations, DelegationContract, DelegationStatus};
use crate::storage::Storage;

pub const DE_DELEGATION_ROLLUP_SCHEMA_VERSION: &str = "agent-body.de_delegation_rollup.v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DelegationChildSummary {
    pub contract_id: String,
    pub child_agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_deid: Option<String>,
    pub depth: usize,
    pub status: String,
    pub kpi_score: Option<f64>,
    pub closed_tickets: usize,
    pub total_tool_calls: usize,
    pub redline_breaches: usize,
    pub rollback_count: usize,
    pub est_tokens_saved: u64,
    pub shadow_policy_breaches: usize,
    pub effective_tier: Option<String>,
    #[serde(default)]
    pub risk_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DelegationRollupReport {
    pub schema_version: String,
    pub root_deid: String,
    pub max_depth: usize,
    pub depth_reached: usize,
    pub cycle_detected: bool,
    pub total_contracts: usize,
    pub total_descendants: usize,
    pub active_contracts: usize,
    pub completed_contracts: usize,
    pub revoked_or_expired_contracts: usize,
    pub total_closed_tickets: usize,
    pub total_tool_calls: usize,
    pub total_redline_breaches: usize,
    pub total_rollback_count: usize,
    pub total_est_tokens_saved: u64,
    #[serde(default)]
    pub propagated_risks: Vec<String>,
    #[serde(default)]
    pub descendants: Vec<DelegationChildSummary>,
    pub generated_at: String,
}

fn build_alias_to_deid_map(storage: &Storage) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Ok(emps) = list_employees(storage, None, None) {
        for emp in emps {
            for id in employee_match_identifiers(&emp) {
                map.insert(id, emp.deid.clone());
            }
        }
    }
    map
}

fn resolve_agent_key(raw: &str, alias_map: &BTreeMap<String, String>) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    alias_map
        .get(&lower)
        .cloned()
        .unwrap_or_else(|| raw.trim().to_string())
}

/// 递归汇总指定数字员工的委托子树 KPI 与风险（防环 + 无递归风险回环）
pub fn rollup_delegation_tree(
    storage: &Storage,
    id_or_alias: &str,
    since: Option<&str>,
    until: Option<&str>,
    max_depth: usize,
) -> Result<DelegationRollupReport> {
    let root = require_employee(storage, id_or_alias)?;
    let depth_limit = max_depth.clamp(1, 16);
    let alias_map = build_alias_to_deid_map(storage);
    let all_contracts = list_delegations(storage);

    // 按规范化 parent_agent (deid 或原始 agent_id) 索引
    let mut by_parent: BTreeMap<String, Vec<&DelegationContract>> = BTreeMap::new();
    for c in &all_contracts {
        let pkey = resolve_agent_key(&c.parent_agent, &alias_map);
        by_parent.entry(pkey).or_default().push(c);
    }

    let mut visited: BTreeSet<String> = BTreeSet::new();
    visited.insert(root.deid.clone());

    let mut descendants: Vec<DelegationChildSummary> = Vec::new();
    let mut propagated_risks: Vec<String> = Vec::new();
    let mut cycle_detected = false;
    let mut depth_reached = 0usize;
    let mut active_contracts = 0usize;
    let mut completed_contracts = 0usize;
    let mut revoked_or_expired_contracts = 0usize;

    let mut total_closed_tickets = 0usize;
    let mut total_tool_calls = 0usize;
    let mut total_redline_breaches = 0usize;
    let mut total_rollback_count = 0usize;
    let mut total_est_tokens_saved = 0u64;

    // 显式栈 DFS: (parent_key, current_depth)
    let mut stack: Vec<(String, usize)> = vec![(root.deid.clone(), 0)];
    let mut seen_contracts: BTreeSet<String> = BTreeSet::new();

    while let Some((parent_key, cur_depth)) = stack.pop() {
        if cur_depth >= depth_limit {
            continue;
        }
        let Some(children) = by_parent.get(&parent_key) else {
            continue;
        };
        for c in children {
            if !seen_contracts.insert(c.contract_id.clone()) {
                continue;
            }
            let next_depth = cur_depth + 1;
            depth_reached = depth_reached.max(next_depth);

            match c.status {
                DelegationStatus::Issued | DelegationStatus::Accepted => active_contracts += 1,
                DelegationStatus::Completed => completed_contracts += 1,
                DelegationStatus::Revoked | DelegationStatus::Expired => {
                    revoked_or_expired_contracts += 1;
                }
            }

            let child_canonical = resolve_agent_key(&c.child_agent, &alias_map);
            let child_deid = alias_map
                .get(&c.child_agent.trim().to_ascii_lowercase())
                .cloned();

            let mut kpi_score = None;
            let mut closed_tickets = 0usize;
            let mut tool_calls = 0usize;
            let mut redline_breaches = 0usize;
            let mut rollback_count = 0usize;
            let mut est_tokens_saved = 0u64;
            let mut shadow_policy_breaches = 0usize;
            let mut effective_tier = None;
            let mut risk_reasons = Vec::new();

            if matches!(c.status, DelegationStatus::Revoked | DelegationStatus::Expired) {
                let reason = format!(
                    "委托 {} 状态异常 ({})",
                    c.contract_id,
                    c.status.as_str()
                );
                risk_reasons.push(reason.clone());
                propagated_risks.push(reason);
            }

            if let Some(ref cdeid) = child_deid {
                if let Ok(kpi) = compute_employee_kpi(storage, cdeid, since, until) {
                    kpi_score = Some(kpi.overall_score);
                    closed_tickets = kpi.delivery.closed_tickets;
                    tool_calls = kpi.delivery.total_tool_calls;
                    redline_breaches = kpi.safety.redline_breaches;
                    rollback_count = kpi.safety.rollback_count;
                    est_tokens_saved = kpi.economics.est_tokens_saved;

                    total_closed_tickets += closed_tickets;
                    total_tool_calls += tool_calls;
                    total_redline_breaches += redline_breaches;
                    total_rollback_count += rollback_count;
                    total_est_tokens_saved += est_tokens_saved;

                    if redline_breaches > 0 {
                        let reason = format!(
                            "子员工 {} 出现 {} 次红线违规",
                            cdeid, redline_breaches
                        );
                        risk_reasons.push(reason.clone());
                        propagated_risks.push(reason);
                    }
                    if rollback_count > 0 {
                        let reason = format!(
                            "子员工 {} 出现 {} 次回滚",
                            cdeid, rollback_count
                        );
                        risk_reasons.push(reason.clone());
                        propagated_risks.push(reason);
                    }
                }

                if let Ok(shadow) = summarize_shadow_probation(
                    storage,
                    cdeid,
                    &ShadowReadinessPolicy::default(),
                ) {
                    shadow_policy_breaches = shadow.policy_breach_count;
                    if shadow_policy_breaches > 0 {
                        let reason = format!(
                            "子员工 {} 影子实习存在 {} 次策略越权",
                            cdeid, shadow_policy_breaches
                        );
                        risk_reasons.push(reason.clone());
                        propagated_risks.push(reason);
                    }
                }

                if let Ok(decision) = evaluate_effective_autonomy(storage, cdeid) {
                    effective_tier = Some(decision.effective_tier.clone());
                    if decision
                        .leases
                        .iter()
                        .any(|v| v.status == LeaseStatus::PackDrift)
                    {
                        let reason = format!("子员工 {} 自治租约发生漂移", cdeid);
                        risk_reasons.push(reason.clone());
                        propagated_risks.push(reason);
                    }
                }
            }

            descendants.push(DelegationChildSummary {
                contract_id: c.contract_id.clone(),
                child_agent: c.child_agent.clone(),
                child_deid,
                depth: next_depth,
                status: c.status.as_str().to_string(),
                kpi_score,
                closed_tickets,
                total_tool_calls: tool_calls,
                redline_breaches,
                rollback_count,
                est_tokens_saved,
                shadow_policy_breaches,
                effective_tier,
                risk_reasons,
            });

            if visited.contains(&child_canonical) {
                cycle_detected = true;
                propagated_risks.push(format!(
                    "检测到委托循环依赖: {} -> {}",
                    parent_key, child_canonical
                ));
            } else {
                visited.insert(child_canonical.clone());
                stack.push((child_canonical, next_depth));
            }
        }
    }

    let total_contracts = descendants.len();
    let unique_descendants: BTreeSet<String> = descendants
        .iter()
        .map(|d| {
            d.child_deid
                .clone()
                .unwrap_or_else(|| d.child_agent.clone())
        })
        .collect();

    Ok(DelegationRollupReport {
        schema_version: DE_DELEGATION_ROLLUP_SCHEMA_VERSION.to_string(),
        root_deid: root.deid,
        max_depth: depth_limit,
        depth_reached,
        cycle_detected,
        total_contracts,
        total_descendants: unique_descendants.len(),
        active_contracts,
        completed_contracts,
        revoked_or_expired_contracts,
        total_closed_tickets,
        total_tool_calls,
        total_redline_breaches,
        total_rollback_count,
        total_est_tokens_saved,
        propagated_risks,
        descendants,
        generated_at: Utc::now().to_rfc3339(),
    })
}

/// 仅向风险列表追加 `DELEGATION_CHILD_RISK`（绝不反向调用 `collect_employee_risks`）
pub fn append_delegation_rollup_risks(
    storage: &Storage,
    deid: &str,
    risks: &mut Vec<RiskItem>,
) {
    if let Ok(rollup) = rollup_delegation_tree(storage, deid, None, None, 8) {
        if !rollup.propagated_risks.is_empty() {
            let severity = if rollup.total_redline_breaches > 0 || rollup.cycle_detected {
                "high"
            } else {
                "warning"
            };
            risks.push(RiskItem {
                severity: severity.to_string(),
                category: "DELEGATION_CHILD_RISK".to_string(),
                title: "下级委托子链存在上卷风险信号".to_string(),
                count: rollup.propagated_risks.len(),
                evidence_ref: Some(format!("emp:{deid}:delegation-rollup")),
                remediation: "检查下级委托契约、子员工红线违规或租约漂移并及时收窄作用域".to_string(),
            });
        }
    }
}
