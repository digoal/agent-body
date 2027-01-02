//! 旗舰版 Prometheus / OpenMetrics 0.0.4 文本指标导出器（零外部重型依赖）

use std::collections::BTreeMap;
use std::fmt::{Arguments, Write as _};

use super::wait_events::{
    KernelSelfTelemetry, WaitEventRegistry, LATENCY_BUCKET_BOUNDS_US,
};
use crate::body::vitals::HomeostasisVitalsEngine;
use crate::storage::StorageProvider;

fn escape_label(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[derive(Default)]
struct TelemetryRollupCounts {
    reflex: BTreeMap<String, u64>,
    shift: BTreeMap<String, u64>,
    self_retro: BTreeMap<String, u64>,
    commitment_followup: BTreeMap<String, u64>,
    pip_plan: BTreeMap<String, u64>,
    exec_brief: BTreeMap<String, u64>,
}

fn inc_label(map: &mut BTreeMap<String, u64>, raw: &str) {
    let key = raw.trim().to_ascii_lowercase();
    let slot = map.entry(key).or_insert(0);
    *slot = slot.saturating_add(1);
}

/// 从 `hook_telemetry` 事件流零成本聚合 Wave 6 反射总线、交接班链路与 RFC 40 数字员工三角色计数
fn collect_wave6_telemetry_counts(storage: &dyn StorageProvider) -> TelemetryRollupCounts {
    let mut counts = TelemetryRollupCounts::default();
    let filter = crate::storage::EventQueryFilter {
        stream: Some(crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM.to_string()),
        limit: 5000,
        ..Default::default()
    };
    let Ok(records) = storage.event_query(&filter) else {
        return counts;
    };
    for rec in records {
        let kind = rec.payload.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "reflex_activation_bus" => {
                let raw = rec
                    .payload
                    .get("outcome")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| rec.payload.get("action_kind").and_then(|v| v.as_str()))
                    .unwrap_or("unknown");
                inc_label(&mut counts.reflex, raw);
            }
            "shift_handover_chain" => {
                let raw = rec
                    .payload
                    .get("action_kind")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| rec.payload.get("outcome").and_then(|v| v.as_str()))
                    .unwrap_or("unknown");
                inc_label(&mut counts.shift, raw);
            }
            "emp_self_retro" => {
                let raw = rec
                    .payload
                    .get("outcome")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("unknown");
                inc_label(&mut counts.self_retro, raw);
            }
            "emp_commitment_followup" => {
                let raw = rec
                    .payload
                    .get("outcome")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("unknown");
                inc_label(&mut counts.commitment_followup, raw);
            }
            "emp_hr_pip" => {
                let raw = rec
                    .payload
                    .get("action_kind")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| rec.payload.get("outcome").and_then(|v| v.as_str()))
                    .unwrap_or("unknown");
                inc_label(&mut counts.pip_plan, raw);
            }
            "emp_exec_brief" => {
                let raw = rec
                    .payload
                    .get("outcome")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("ok");
                inc_label(&mut counts.exec_brief, raw);
            }
            _ => {}
        }
    }
    counts
}

#[inline]
fn append_line(out: &mut String, args: Arguments<'_>) {
    if out.write_fmt(args).is_err() {
        out.clear();
    }
    out.push('\n');
}

/// 聚合 18 种 `WaitEventId` 直方图、进程资源画像、活跃协作锁与 24h 审计汇总并渲染 OpenMetrics 0.0.4 文本
pub fn render_flagship_prometheus_metrics(storage: &dyn StorageProvider, uptime_secs: f64) -> String {
    let mut out = String::with_capacity(8192);

    append_line(&mut out, format_args!("# HELP agent_body_uptime_seconds Agent Body Web/Daemon uptime in seconds."));
    append_line(&mut out, format_args!("# TYPE agent_body_uptime_seconds gauge"));
    append_line(&mut out, format_args!("agent_body_uptime_seconds {:.6}", uptime_secs.max(0.0)));

    let cfg_db = crate::config::Config::load_effective_or_default().db_path;
    let db_arg = cfg_db.exists().then_some(cfg_db.as_path());
    let telemetry = KernelSelfTelemetry::collect(db_arg);
    append_line(&mut out, format_args!("# HELP agent_body_process_rss_bytes Resident set size of agent-body process in bytes."));
    append_line(&mut out, format_args!("# TYPE agent_body_process_rss_bytes gauge"));
    append_line(&mut out, format_args!("agent_body_process_rss_bytes {}", telemetry.rss_kb.saturating_mul(1024)));

    append_line(&mut out, format_args!("# HELP agent_body_process_hwm_bytes Peak resident set size high-water mark in bytes."));
    append_line(&mut out, format_args!("# TYPE agent_body_process_hwm_bytes gauge"));
    append_line(&mut out, format_args!("agent_body_process_hwm_bytes {}", telemetry.hwm_kb.saturating_mul(1024)));

    append_line(&mut out, format_args!("# HELP agent_body_process_open_fds Open file descriptors of current process."));
    append_line(&mut out, format_args!("# TYPE agent_body_process_open_fds gauge"));
    append_line(&mut out, format_args!("agent_body_process_open_fds {}", telemetry.open_fds));

    append_line(&mut out, format_args!("# HELP agent_body_sqlite_db_bytes Primary SQLite database file size in bytes."));
    append_line(&mut out, format_args!("# TYPE agent_body_sqlite_db_bytes gauge"));
    append_line(&mut out, format_args!("agent_body_sqlite_db_bytes {}", telemetry.sqlite_db_bytes));

    append_line(&mut out, format_args!("# HELP agent_body_sqlite_wal_bytes Primary SQLite WAL file size in bytes."));
    append_line(&mut out, format_args!("# TYPE agent_body_sqlite_wal_bytes gauge"));
    append_line(&mut out, format_args!("agent_body_sqlite_wal_bytes {}", telemetry.sqlite_wal_bytes));

    let active_locks = storage.list_coordination_locks(None).map(|v| v.len()).unwrap_or(0);
    append_line(&mut out, format_args!("# HELP agent_body_coordination_locks_active Currently held multi-agent coordination locks."));
    append_line(&mut out, format_args!("# TYPE agent_body_coordination_locks_active gauge"));
    append_line(&mut out, format_args!("agent_body_coordination_locks_active {active_locks}"));

    let vitals = HomeostasisVitalsEngine::assess_provider(storage);
    append_line(&mut out, format_args!("# HELP agent_body_homeostasis_score Five-dimension body homeostasis score (0-100)."));
    append_line(&mut out, format_args!("# TYPE agent_body_homeostasis_score gauge"));
    append_line(&mut out, format_args!("agent_body_homeostasis_score {:.2}", vitals.overall_score));

    let evo = crate::feedback::product_evolution::ProductEvolutionEngine::metrics_summary_provider(storage);
    append_line(&mut out, format_args!("# HELP agent_body_product_evolution_readiness_score Overall product self-evolution readiness score (0-100)."));
    append_line(&mut out, format_args!("# TYPE agent_body_product_evolution_readiness_score gauge"));
    append_line(&mut out, format_args!("agent_body_product_evolution_readiness_score {:.2}", evo.readiness_score));

    append_line(&mut out, format_args!("# HELP agent_body_product_evolution_claims Product self-evolution claim counts by status."));
    append_line(&mut out, format_args!("# TYPE agent_body_product_evolution_claims gauge"));
    append_line(&mut out, format_args!("agent_body_product_evolution_claims{{status=\"pass\"}} {}", evo.pass_claims));
    append_line(&mut out, format_args!("agent_body_product_evolution_claims{{status=\"partial\"}} {}", evo.partial_claims));
    append_line(&mut out, format_args!("agent_body_product_evolution_claims{{status=\"miss\"}} {}", evo.miss_claims));
    append_line(&mut out, format_args!("agent_body_product_evolution_claims{{status=\"insufficient_data\"}} {}", evo.insufficient_claims));

    append_line(&mut out, format_args!("# HELP agent_body_product_evolution_recovery_hit_rate AOPCC hook recovery hit rate (0-1)."));
    append_line(&mut out, format_args!("# TYPE agent_body_product_evolution_recovery_hit_rate gauge"));
    append_line(&mut out, format_args!("agent_body_product_evolution_recovery_hit_rate {:.4}", evo.recovery_hit_rate));

    append_line(&mut out, format_args!("# HELP agent_body_product_evolution_open_signals Open product self-evolution signals by priority."));
    append_line(&mut out, format_args!("# TYPE agent_body_product_evolution_open_signals gauge"));
    append_line(&mut out, format_args!("agent_body_product_evolution_open_signals{{priority=\"P0\"}} {}", evo.p0_signals));
    append_line(&mut out, format_args!("agent_body_product_evolution_open_signals{{priority=\"P1\"}} {}", evo.p1_signals));
    append_line(&mut out, format_args!("agent_body_product_evolution_open_signals{{priority=\"P2\"}} {}", evo.p2_signals));

    append_line(&mut out, format_args!("# HELP agent_body_product_evolution_pillar_score Product self-evolution v2 pillar score (0-100) by strategic quadrant."));
    append_line(&mut out, format_args!("# TYPE agent_body_product_evolution_pillar_score gauge"));
    append_line(&mut out, format_args!("agent_body_product_evolution_pillar_score{{pillar=\"quadrant_b\"}} {:.2}", evo.quadrant_b_score));
    append_line(&mut out, format_args!("agent_body_product_evolution_pillar_score{{pillar=\"quadrant_c\"}} {:.2}", evo.quadrant_c_score));
    append_line(&mut out, format_args!("agent_body_product_evolution_pillar_score{{pillar=\"quadrant_a\"}} {:.2}", evo.quadrant_a_score));
    append_line(&mut out, format_args!("agent_body_product_evolution_pillar_score{{pillar=\"base_floor\"}} {:.2}", evo.base_floor_score));

    append_line(&mut out, format_args!("# HELP agent_body_product_evolution_guardrails_tripped Number of tripped Layer-0 counter-metric guardrails."));
    append_line(&mut out, format_args!("# TYPE agent_body_product_evolution_guardrails_tripped gauge"));
    append_line(&mut out, format_args!("agent_body_product_evolution_guardrails_tripped {}", evo.guardrails_tripped));

    append_line(&mut out, format_args!("# HELP agent_body_feature_verdict_count Feature scorecard counts by anti-vaporware verdict."));
    append_line(&mut out, format_args!("# TYPE agent_body_feature_verdict_count gauge"));
    let mut total_features = 0usize;
    let mut uninstrumented_features = 0usize;
    for verdict in crate::feedback::feature_scorecard::FeatureVerdict::ALL {
        let key = verdict.as_str();
        let count = evo.feature_verdicts.get(key).copied().unwrap_or(0);
        total_features = total_features.saturating_add(count);
        if key == "uninstrumented" {
            uninstrumented_features = count;
        }
        append_line(&mut out, format_args!("agent_body_feature_verdict_count{{verdict=\"{key}\"}} {count}"));
    }

    let active_features = total_features.saturating_sub(uninstrumented_features);
    let activation_rate = if total_features == 0 {
        0.0
    } else {
        active_features as f64 / total_features as f64
    };
    append_line(&mut out, format_args!("# HELP agent_body_feature_activation_rate Fraction of tracked feature scorecards with active telemetry (0-1)."));
    append_line(&mut out, format_args!("# TYPE agent_body_feature_activation_rate gauge"));
    append_line(&mut out, format_args!("agent_body_feature_activation_rate {activation_rate:.4}"));

    let counts = collect_wave6_telemetry_counts(storage);
    let reflex_counts = counts.reflex;
    let shift_counts = counts.shift;
    append_line(&mut out, format_args!("# HELP agent_body_reflex_bus_events_total Cumulative reflex activation bus telemetry events by decision."));
    append_line(&mut out, format_args!("# TYPE agent_body_reflex_bus_events_total counter"));
    if reflex_counts.is_empty() {
        append_line(&mut out, format_args!("agent_body_reflex_bus_events_total{{decision=\"none\"}} 0"));
    } else {
        for (decision, count) in reflex_counts {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_reflex_bus_events_total{{decision=\"{}\"}} {count}",
                    escape_label(&decision)
                ),
            );
        }
    }

    append_line(&mut out, format_args!("# HELP agent_body_employee_shifts_total Cumulative digital employee shift handover telemetry events by status."));
    append_line(&mut out, format_args!("# TYPE agent_body_employee_shifts_total counter"));
    if shift_counts.is_empty() {
        append_line(&mut out, format_args!("agent_body_employee_shifts_total{{status=\"none\"}} 0"));
    } else {
        for (status, count) in shift_counts {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_employee_shifts_total{{status=\"{}\"}} {count}",
                    escape_label(&status)
                ),
            );
        }
    }

    append_line(&mut out, format_args!("# HELP agent_body_emp_self_retro_total Cumulative digital employee self-retrospective commits by outcome."));
    append_line(&mut out, format_args!("# TYPE agent_body_emp_self_retro_total counter"));
    if counts.self_retro.is_empty() {
        append_line(&mut out, format_args!("agent_body_emp_self_retro_total{{outcome=\"none\"}} 0"));
    } else {
        for (outcome, count) in counts.self_retro {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_emp_self_retro_total{{outcome=\"{}\"}} {count}",
                    escape_label(&outcome)
                ),
            );
        }
    }

    append_line(&mut out, format_args!("# HELP agent_body_emp_commitment_followup_total Cumulative self-retrospective commitment follow-up evaluations by status."));
    append_line(&mut out, format_args!("# TYPE agent_body_emp_commitment_followup_total counter"));
    if counts.commitment_followup.is_empty() {
        append_line(&mut out, format_args!("agent_body_emp_commitment_followup_total{{status=\"none\"}} 0"));
    } else {
        for (status, count) in counts.commitment_followup {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_emp_commitment_followup_total{{status=\"{}\"}} {count}",
                    escape_label(&status)
                ),
            );
        }
    }

    append_line(&mut out, format_args!("# HELP agent_body_emp_pip_plan_total Cumulative HR PIP plan lifecycle events by action."));
    append_line(&mut out, format_args!("# TYPE agent_body_emp_pip_plan_total counter"));
    if counts.pip_plan.is_empty() {
        append_line(&mut out, format_args!("agent_body_emp_pip_plan_total{{action=\"none\"}} 0"));
    } else {
        for (action, count) in counts.pip_plan {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_emp_pip_plan_total{{action=\"{}\"}} {count}",
                    escape_label(&action)
                ),
            );
        }
    }

    append_line(&mut out, format_args!("# HELP agent_body_emp_exec_brief_total Cumulative CEO executive economics summary queries by outcome."));
    append_line(&mut out, format_args!("# TYPE agent_body_emp_exec_brief_total counter"));
    if counts.exec_brief.is_empty() {
        append_line(&mut out, format_args!("agent_body_emp_exec_brief_total{{outcome=\"none\"}} 0"));
    } else {
        for (outcome, count) in counts.exec_brief {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_emp_exec_brief_total{{outcome=\"{}\"}} {count}",
                    escape_label(&outcome)
                ),
            );
        }
    }

    let oidc_counts = crate::web::oidc::oidc_auth_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_oidc_auth_total Cumulative OIDC/SSO authentication and authorization outcomes."));
    append_line(&mut out, format_args!("# TYPE agent_body_oidc_auth_total counter"));
    if oidc_counts.is_empty() {
        append_line(&mut out, format_args!("agent_body_oidc_auth_total{{method=\"none\",result=\"ok\"}} 0"));
    } else {
        for (method, result, count) in oidc_counts {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_oidc_auth_total{{method=\"{}\",result=\"{}\"}} {count}",
                    escape_label(method),
                    escape_label(result)
                ),
            );
        }
    }

    let im_dispatch = crate::web::im_gateway::im_gateway_dispatch_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_im_gateway_dispatch_total Cumulative outbound IM approval card dispatch outcomes."));
    append_line(&mut out, format_args!("# TYPE agent_body_im_gateway_dispatch_total counter"));
    if im_dispatch.is_empty() {
        append_line(&mut out, format_args!("agent_body_im_gateway_dispatch_total{{channel=\"none\",outcome=\"idle\"}} 0"));
    } else {
        for (ch, outcome, count) in im_dispatch {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_im_gateway_dispatch_total{{channel=\"{}\",outcome=\"{}\"}} {count}",
                    escape_label(ch),
                    escape_label(outcome)
                ),
            );
        }
    }

    let im_cb = crate::web::im_gateway::im_callback_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_im_callback_total Cumulative inbound IM approval callback verification and decision outcomes."));
    append_line(&mut out, format_args!("# TYPE agent_body_im_callback_total counter"));
    if im_cb.is_empty() {
        append_line(&mut out, format_args!("agent_body_im_callback_total{{channel=\"none\",result=\"idle\"}} 0"));
    } else {
        for (ch, result, count) in im_cb {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_im_callback_total{{channel=\"{}\",result=\"{}\"}} {count}",
                    escape_label(ch),
                    escape_label(result)
                ),
            );
        }
    }

    let (ha_role_gauge, ha_epoch, ha_forwards) = crate::mesh::ha::ha_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_cluster_role Current HA cluster role gauge (0=follower, 1=leader, 2=standalone)."));
    append_line(&mut out, format_args!("# TYPE agent_body_cluster_role gauge"));
    append_line(&mut out, format_args!("agent_body_cluster_role {ha_role_gauge}"));
    append_line(&mut out, format_args!("# HELP agent_body_cluster_fencing_epoch Current monotonic HA leader fencing epoch."));
    append_line(&mut out, format_args!("# TYPE agent_body_cluster_fencing_epoch gauge"));
    append_line(&mut out, format_args!("agent_body_cluster_fencing_epoch {ha_epoch}"));
    append_line(&mut out, format_args!("# HELP agent_body_cluster_write_forward_total Cumulative standby write forwarding outcomes."));
    append_line(&mut out, format_args!("# TYPE agent_body_cluster_write_forward_total counter"));
    for (outcome, count) in ha_forwards {
        append_line(
            &mut out,
            format_args!(
                "agent_body_cluster_write_forward_total{{outcome=\"{}\"}} {count}",
                escape_label(outcome)
            ),
        );
    }

    let fde_doctor = crate::ecosystem::role_pack_doctor::fde_doctor_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_fde_doctor_runs_total Cumulative FDE role pack doctor checks."));
    append_line(&mut out, format_args!("# TYPE agent_body_fde_doctor_runs_total counter"));
    for (outcome, count) in fde_doctor {
        append_line(
            &mut out,
            format_args!(
                "agent_body_fde_doctor_runs_total{{outcome=\"{}\"}} {count}",
                escape_label(outcome)
            ),
        );
    }

    let (c_ignitions, c_crystals, c_ruminations, c_tokens) =
        crate::body::consciousness::consciousness_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_consciousness_ignitions_total Cumulative RFC 42 DMN global workspace ignitions."));
    append_line(&mut out, format_args!("# TYPE agent_body_consciousness_ignitions_total counter"));
    append_line(&mut out, format_args!("agent_body_consciousness_ignitions_total {c_ignitions}"));
    append_line(&mut out, format_args!("# HELP agent_body_consciousness_crystals_settled_total Cumulative verified negentropy crystals settled."));
    append_line(&mut out, format_args!("# TYPE agent_body_consciousness_crystals_settled_total counter"));
    append_line(&mut out, format_args!("agent_body_consciousness_crystals_settled_total {c_crystals}"));
    append_line(&mut out, format_args!("# HELP agent_body_consciousness_rumination_blocked_total Cumulative rumination/injection attempts quarantined or cooldown-suppressed."));
    append_line(&mut out, format_args!("# TYPE agent_body_consciousness_rumination_blocked_total counter"));
    append_line(&mut out, format_args!("agent_body_consciousness_rumination_blocked_total {c_ruminations}"));
    append_line(&mut out, format_args!("# HELP agent_body_consciousness_tokens_spent_total Cumulative tokens recorded by external awaken drivers or monologue settlements."));
    append_line(&mut out, format_args!("# TYPE agent_body_consciousness_tokens_spent_total counter"));
    append_line(&mut out, format_args!("agent_body_consciousness_tokens_spent_total {c_tokens}"));

    let (drv_ok, drv_rejected, drv_err) =
        crate::body::awaken_driver::awaken_driver_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_awaken_driver_runs_total Cumulative external awaken_driver.v1 executions by outcome."));
    append_line(&mut out, format_args!("# TYPE agent_body_awaken_driver_runs_total counter"));
    append_line(&mut out, format_args!("agent_body_awaken_driver_runs_total{{outcome=\"ok\"}} {drv_ok}"));
    append_line(&mut out, format_args!("agent_body_awaken_driver_runs_total{{outcome=\"rejected\"}} {drv_rejected}"));
    append_line(&mut out, format_args!("agent_body_awaken_driver_runs_total{{outcome=\"error\"}} {drv_err}"));

    let fde_gap = crate::ecosystem::role_pack_workbench::fde_gap_promotions_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_fde_gap_promotions_total Cumulative FDE gap-to-patch promotions."));
    append_line(&mut out, format_args!("# TYPE agent_body_fde_gap_promotions_total counter"));
    for (target_kind, outcome, count) in fde_gap {
        append_line(
            &mut out,
            format_args!(
                "agent_body_fde_gap_promotions_total{{target_kind=\"{}\",outcome=\"{}\"}} {count}",
                escape_label(target_kind),
                escape_label(outcome)
            ),
        );
    }

    let fde_clone = crate::ecosystem::role_pack_workbench::fde_clone_runs_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_fde_clone_runs_total Cumulative FDE cross-customer role pack clones."));
    append_line(&mut out, format_args!("# TYPE agent_body_fde_clone_runs_total counter"));
    for (outcome, count) in fde_clone {
        append_line(
            &mut out,
            format_args!(
                "agent_body_fde_clone_runs_total{{outcome=\"{}\"}} {count}",
                escape_label(outcome)
            ),
        );
    }

    let fde_plugin = crate::ecosystem::role_pack_plugin::fde_plugin_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_fde_plugin_runs_total Cumulative FDE external plugin executions."));
    append_line(&mut out, format_args!("# TYPE agent_body_fde_plugin_runs_total counter"));
    for (kind, outcome, count) in fde_plugin {
        append_line(
            &mut out,
            format_args!(
                "agent_body_fde_plugin_runs_total{{kind=\"{}\",outcome=\"{}\"}} {count}",
                escape_label(kind),
                escape_label(outcome)
            ),
        );
    }

    let issue_cands = crate::feedback::issue_flywheel::issue_candidates_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_issue_candidates_total Cumulative issue flywheel candidates emitted by category and severity."));
    append_line(&mut out, format_args!("# TYPE agent_body_issue_candidates_total counter"));
    if issue_cands.is_empty() {
        append_line(&mut out, format_args!("agent_body_issue_candidates_total{{category=\"none\",severity=\"none\"}} 0"));
    } else {
        for (category, severity, count) in issue_cands {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_issue_candidates_total{{category=\"{}\",severity=\"{}\"}} {count}",
                    escape_label(&category),
                    escape_label(&severity)
                ),
            );
        }
    }

    let issue_subs = crate::feedback::issue_flywheel::issue_submissions_metrics_snapshot();
    append_line(&mut out, format_args!("# HELP agent_body_issue_submissions_total Cumulative issue flywheel submission/validation actions."));
    append_line(&mut out, format_args!("# TYPE agent_body_issue_submissions_total counter"));
    if issue_subs.is_empty() {
        append_line(&mut out, format_args!("agent_body_issue_submissions_total{{action=\"none\",outcome=\"none\"}} 0"));
    } else {
        for (action, outcome, count) in issue_subs {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_issue_submissions_total{{action=\"{}\",outcome=\"{}\"}} {count}",
                    escape_label(&action),
                    escape_label(&outcome)
                ),
            );
        }
    }

    append_line(&mut out, format_args!("# HELP agent_body_evolution_slow_drift_alerts Number of active slow-drift alerts against recent v2_endgame snapshots."));
    append_line(&mut out, format_args!("# TYPE agent_body_evolution_slow_drift_alerts gauge"));
    append_line(&mut out, format_args!("agent_body_evolution_slow_drift_alerts {}", evo.slow_drift_alerts));

    let audit_sum = storage.audit_domain_summary("24h").unwrap_or_default();
    let mut by_domain_outcome: BTreeMap<(String, String), usize> = BTreeMap::new();
    for item in &audit_sum.breakdown {
        let key = (item.domain.clone(), item.outcome.clone());
        let entry = by_domain_outcome.entry(key).or_insert(0);
        *entry = entry.saturating_add(item.event_count);
    }
    append_line(&mut out, format_args!("# HELP agent_body_audit_events_24h Audit events aggregated over trailing 24 hours."));
    append_line(&mut out, format_args!("# TYPE agent_body_audit_events_24h gauge"));
    if by_domain_outcome.is_empty() {
        append_line(
            &mut out,
            format_args!(
                "agent_body_audit_events_24h{{domain=\"ALL\",outcome=\"total\"}} {}",
                audit_sum.total_events
            ),
        );
    } else {
        for ((domain, outcome), count) in by_domain_outcome {
            append_line(
                &mut out,
                format_args!(
                    "agent_body_audit_events_24h{{domain=\"{}\",outcome=\"{}\"}} {}",
                    escape_label(&domain),
                    escape_label(&outcome),
                    count
                ),
            );
        }
    }

    let waits = WaitEventRegistry::snapshot_all();
    append_line(&mut out, format_args!("# HELP agent_body_wait_event_duration_seconds Cumulative wait event duration histogram across 18 WaitEventId slots."));
    append_line(&mut out, format_args!("# TYPE agent_body_wait_event_duration_seconds histogram"));
    for w in waits {
        let wc = escape_label(&w.wait_class);
        let ev = escape_label(&w.event_name);
        let mut cumulative = 0u64;
        for (idx, count) in w.histogram_buckets.iter().enumerate() {
            cumulative = cumulative.saturating_add(*count);
            let le = match LATENCY_BUCKET_BOUNDS_US[idx] {
                100 => "0.0001".to_string(),
                500 => "0.0005".to_string(),
                2_000 => "0.002".to_string(),
                10_000 => "0.01".to_string(),
                50_000 => "0.05".to_string(),
                250_000 => "0.25".to_string(),
                1_000_000 => "1".to_string(),
                u64::MAX => "+Inf".to_string(),
                other => format!("{:.6}", other as f64 / 1_000_000.0),
            };
            append_line(
                &mut out,
                format_args!(
                    "agent_body_wait_event_duration_seconds_bucket{{wait_class=\"{wc}\",event=\"{ev}\",le=\"{le}\"}} {cumulative}"
                ),
            );
        }
        append_line(
            &mut out,
            format_args!(
                "agent_body_wait_event_duration_seconds_sum{{wait_class=\"{wc}\",event=\"{ev}\"}} {:.6}",
                w.total_us as f64 / 1_000_000.0
            ),
        );
        append_line(
            &mut out,
            format_args!(
                "agent_body_wait_event_duration_seconds_count{{wait_class=\"{wc}\",event=\"{ev}\"}} {}",
                w.calls
            ),
        );
    }

    out
}

/// 生成与 `/metrics` 同源的结构化 JSON 遥测快照（供 CLI `--format json` 与 MCP `body_state(action="metrics")` 共用）
pub fn flagship_metrics_json_value(storage: &dyn StorageProvider, uptime_secs: f64) -> serde_json::Value {
    let cfg_db = crate::config::Config::load_effective_or_default().db_path;
    let db_arg = cfg_db.exists().then_some(cfg_db.as_path());
    let telemetry = KernelSelfTelemetry::collect(db_arg);
    let wait_events = WaitEventRegistry::snapshot_all();
    let active_locks = storage.list_coordination_locks(None).map(|v| v.len()).unwrap_or(0);
    let vitals = HomeostasisVitalsEngine::assess_provider(storage);
    let evo = crate::feedback::product_evolution::ProductEvolutionEngine::metrics_summary_provider(storage);
    let audit_sum = storage.audit_domain_summary("24h").unwrap_or_default();
    serde_json::json!({
        "format": "json",
        "uptime_secs": uptime_secs.max(0.0),
        "homeostasis_score": vitals.overall_score,
        "homeostasis_status": vitals.status,
        "active_locks": active_locks,
        "audit_24h": audit_sum,
        "kernel_telemetry": telemetry,
        "wait_events": wait_events,
        "product_evolution": evo,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::wait_events::{WaitEventId, WAIT_EVENT_COUNT};
    use crate::storage::{SqliteStorageProvider, StorageProvider};

    #[test]
    fn flagship_prometheus_exports_18_wait_events_with_monotonic_buckets() {
        WaitEventRegistry::record_us(WaitEventId::IoSqliteRead, 45);
        WaitEventRegistry::record_us(WaitEventId::IoSqliteRead, 1_500);
        WaitEventRegistry::record_us(WaitEventId::CpuBriefAssemble, 80_000);

        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite mem");
        storage.init().expect("init");

        let txt = render_flagship_prometheus_metrics(&storage, 12.5);
        assert!(txt.contains("# TYPE agent_body_wait_event_duration_seconds histogram"));
        assert!(txt.contains("agent_body_uptime_seconds 12.500000"));
        assert!(txt.contains("agent_body_homeostasis_score "));
        assert!(txt.contains("agent_body_product_evolution_readiness_score "));
        assert!(txt.contains("agent_body_product_evolution_claims{status=\"pass\"} "));
        assert!(txt.contains("agent_body_product_evolution_claims{status=\"partial\"} "));
        assert!(txt.contains("agent_body_product_evolution_claims{status=\"miss\"} "));
        assert!(txt.contains("agent_body_product_evolution_claims{status=\"insufficient_data\"} "));
        assert!(txt.contains("agent_body_product_evolution_recovery_hit_rate "));
        assert!(txt.contains("agent_body_product_evolution_open_signals{priority=\"P0\"} "));
        assert!(txt.contains("agent_body_product_evolution_open_signals{priority=\"P1\"} "));
        assert!(txt.contains("agent_body_product_evolution_open_signals{priority=\"P2\"} "));
        assert!(txt.contains("agent_body_product_evolution_pillar_score{pillar=\"quadrant_b\"} "));
        assert!(txt.contains("agent_body_product_evolution_pillar_score{pillar=\"quadrant_c\"} "));
        assert!(txt.contains("agent_body_product_evolution_pillar_score{pillar=\"quadrant_a\"} "));
        assert!(txt.contains("agent_body_product_evolution_pillar_score{pillar=\"base_floor\"} "));
        assert!(txt.contains("agent_body_product_evolution_guardrails_tripped "));
        for verdict in ["proven", "neutral", "vaporware", "harmful", "insufficient_data", "uninstrumented"] {
            assert!(
                txt.contains(&format!("agent_body_feature_verdict_count{{verdict=\"{verdict}\"}} ")),
                "missing feature verdict metric {verdict}"
            );
        }
        assert!(txt.contains("agent_body_evolution_slow_drift_alerts "));
        assert!(txt.contains("agent_body_feature_activation_rate "));
        assert!(txt.contains("# TYPE agent_body_reflex_bus_events_total counter"));
        assert!(txt.contains("agent_body_reflex_bus_events_total{"));
        assert!(txt.contains("# TYPE agent_body_employee_shifts_total counter"));
        assert!(txt.contains("agent_body_employee_shifts_total{"));

        for ev in WaitEventId::ALL {
            assert!(
                txt.contains(&format!("event=\"{}\"", ev.event_name())),
                "missing wait event {}",
                ev.event_name()
            );
        }

        let mut bucket_series: std::collections::BTreeMap<String, Vec<(String, u64)>> =
            std::collections::BTreeMap::new();
        let mut count_series: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        for line in txt.lines() {
            if let Some(rest) = line.strip_prefix("agent_body_wait_event_duration_seconds_bucket{") {
                let (labels, val_raw) = rest.rsplit_once("} ").expect("bucket line");
                let val: u64 = val_raw.trim().parse().expect("u64");
                let (key, le) = labels
                    .rsplit_once(",le=\"")
                    .map(|(k, l)| (k.to_string(), l.trim_end_matches('"').to_string()))
                    .expect("le");
                bucket_series.entry(key).or_default().push((le, val));
            } else if let Some(rest) =
                line.strip_prefix("agent_body_wait_event_duration_seconds_count{")
            {
                let (labels, val_raw) = rest.rsplit_once("} ").expect("count line");
                let val: u64 = val_raw.trim().parse().expect("u64");
                count_series.insert(labels.to_string(), val);
            }
        }
        assert_eq!(bucket_series.len(), WAIT_EVENT_COUNT);
        for (series, rows) in &bucket_series {
            assert_eq!(rows.len(), 8);
            let mut prev = 0u64;
            for (_, v) in rows {
                assert!(*v >= prev, "non-monotonic bucket for {series}");
                prev = *v;
            }
            assert_eq!(rows.last().map(|r| (r.0.as_str(), r.1)), Some(("+Inf", count_series[series])));
        }
    }
}
