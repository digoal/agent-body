use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{arg_bool, arg_str, arg_usize, pretty_json, McpToolRegistry};

impl McpToolRegistry {
    pub(super) fn call_body_tool(&self, name: &str, args: &Value) -> Option<Result<String>> {
        if !matches!(
            name,
            "body_demo_scenario"
                | "body_benchmark"
                | "body_feedback"
                | "body_audit_query"
                | "body_state"
                | "body_handoff"
                | "body_governance"
                | "body_fact_write"
                | "body_ops_state"
        ) {
            return None;
        }
        Some(self.call_body_tool_inner(name, args))
    }

    fn call_body_tool_inner(&self, name: &str, args: &Value) -> Result<String> {
        match name {
            "body_demo_scenario" => {
                use crate::demo::DemoEngine;
                let action = arg_str(args, "action").unwrap_or("list");
                match action {
                    "run" => {
                        let id = arg_str(args, "scenario_id").unwrap_or("scene-1");
                        pretty_json(&DemoEngine::run_scenario(self.storage.provider().clone(), id)?)
                    }
                    "roi" => pretty_json(&DemoEngine::compute_roi(self.storage.provider().as_ref())?),
                    "reset" => {
                        let cleaned = DemoEngine::reset_sandbox(self.storage.provider().as_ref())?;
                        pretty_json(&json!({ "cleaned": cleaned }))
                    }
                    "parity" => {
                        let tools = self.list_tools();
                        pretty_json(&json!({
                            "total_mcp_tools": tools.len(),
                            "tools": tools.iter().filter_map(|t| t.get("name").and_then(|v| v.as_str())).collect::<Vec<_>>(),
                        }))
                    }
                    "list" => pretty_json(&DemoEngine::list_scenarios()),
                    other => bail!("未知 body_demo_scenario action: {}", other),
                }
            }

            "body_benchmark" => {
                use crate::benchmark::ledger::EffectivenessLedger;
                use crate::benchmark::provenance::ProvenanceRule;
                use crate::benchmark::report::{
                    render_csv_report, render_markdown_report, BenchmarkReportPayload,
                };
                use crate::benchmark::workloads::list_workload_specs;
                use crate::benchmark::BenchmarkEngine;

                let action = arg_str(args, "action").unwrap_or("report");
                match action {
                    "workloads" => pretty_json(&json!({
                        "workloads": list_workload_specs(),
                        "provenance_rules": ProvenanceRule::list_all(),
                    })),
                    "run" => {
                        let suite = arg_str(args, "suite").unwrap_or("full");
                        let save = arg_bool(args, "save", true);
                        let report = BenchmarkEngine::run_suite(
                            self.storage.provider().clone(),
                            suite,
                            save,
                            None,
                        )?;
                        if !report.sla_passed || !report.quality_non_degraded {
                            bail!(
                                "Benchmark gate failed: sla_passed={}, quality_non_degraded={}",
                                report.sla_passed,
                                report.quality_non_degraded
                            );
                        }
                        pretty_json(&report)
                    }
                    "report" => {
                        let format = arg_str(args, "format").unwrap_or("json");
                        let rec_opt = match arg_str(args, "run_id") {
                            Some(id) => self.storage.get_benchmark_run(id)?,
                            None => self.storage.list_benchmark_runs(1)?.into_iter().next(),
                        };
                        let Some(rec) = rec_opt else {
                            return pretty_json(&json!({
                                "status": "empty",
                                "message": "尚无基准评测记录，请先执行 body_benchmark(action='run')"
                            }));
                        };
                        let payload = BenchmarkReportPayload::from_record(&rec);
                        match format {
                            "markdown" => render_markdown_report(&payload),
                            "csv" => render_csv_report(&payload),
                            _ => pretty_json(&payload),
                        }
                    }
                    "ledger" => {
                        let window = arg_str(args, "window").unwrap_or("7d");
                        let tool_filter = arg_str(args, "tool_filter");
                        let limit = arg_usize(args, "limit", 20);
                        pretty_json(&self.storage.query_effectiveness_ledger(window, tool_filter, limit)?)
                    }
                    "compare" => {
                        let a_id = arg_str(args, "run_a").unwrap_or("");
                        let b_id = arg_str(args, "run_b").unwrap_or("");
                        let Some(a) = self.storage.get_benchmark_run(a_id)? else {
                            bail!("未找到基准批次 run_a: {}", a_id);
                        };
                        let Some(b) = self.storage.get_benchmark_run(b_id)? else {
                            bail!("未找到基准批次 run_b: {}", b_id);
                        };
                        pretty_json(&EffectivenessLedger::compare_runs(&a, &b))
                    }
                    "export" => {
                        let format = arg_str(args, "format").unwrap_or("markdown");
                        let Some(rec) = self.storage.list_benchmark_runs(1)?.into_iter().next() else {
                            bail!("尚无基准评测记录可导出");
                        };
                        let payload = BenchmarkReportPayload::from_record(&rec);
                        match format {
                            "csv" => render_csv_report(&payload),
                            "json" => pretty_json(&payload),
                            _ => render_markdown_report(&payload),
                        }
                    }
                    "reset" => {
                        let cleaned = BenchmarkEngine::reset_sandbox(self.storage.provider().as_ref())?;
                        pretty_json(&json!({ "cleaned": cleaned }))
                    }
                    "competitors" => {
                        let track = arg_str(args, "track").unwrap_or("all");
                        let results = crate::benchmark::competitors::run_competitor_track(
                            self.storage.provider().clone(),
                            track,
                        )?;
                        let matrix = crate::benchmark::competitors::build_competitor_capability_matrix();
                        pretty_json(&json!({
                            "spec_version": crate::benchmark::BENCHMARK_SPEC_VERSION,
                            "results": results,
                            "capability_matrix": matrix,
                        }))
                    }
                    other => bail!("未知 benchmark action: {}", other),
                }
            }

            "body_feedback" => {
                let action = arg_str(args, "action").unwrap_or("list");
                let fb_opt = crate::feedback::FeedbackEngine::find_existing_feedback_path();
                match action {
                    "list" => {
                        let (path_label, items) = match fb_opt.as_deref() {
                            Some(fb_path) => (
                                fb_path.to_string_lossy().to_string(),
                                crate::feedback::FeedbackEngine::list_items(fb_path)?,
                            ),
                            None => (
                                "storage:audit_events".to_string(),
                                crate::feedback::FeedbackEngine::list_items_from_storage(
                                    &self.storage,
                                    200,
                                )?,
                            ),
                        };
                        pretty_json(&json!({
                            "path": path_label,
                            "count": items.len(),
                            "items": items
                        }))
                    }
                    "add" => {
                        let category = arg_str(args, "category").unwrap_or("CON");
                        let priority = arg_str(args, "priority").unwrap_or("P1");
                        let title = arg_str(args, "title").unwrap_or("");
                        let evidence = arg_str(args, "evidence").unwrap_or("");
                        let target = arg_str(args, "target").unwrap_or("");
                        let item = match fb_opt.as_deref() {
                            Some(fb_path) => crate::feedback::FeedbackEngine::add_item(
                                fb_path, category, priority, title, evidence, target,
                            )?,
                            None => crate::feedback::FeedbackEngine::record_item_to_storage(
                                &self.storage,
                                category,
                                priority,
                                title,
                                evidence,
                                target,
                            )?,
                        };
                        pretty_json(&item)
                    }
                    "sync" => {
                        let (path_label, added) = match fb_opt.as_deref() {
                            Some(fb_path) => (
                                fb_path.to_string_lossy().to_string(),
                                crate::feedback::FeedbackEngine::sync_verified_to_memories(
                                    fb_path,
                                    &self.storage,
                                )?,
                            ),
                            None => ("storage:audit_events".to_string(), 0),
                        };
                        pretty_json(&json!({
                            "synced_to_memories": added,
                            "path": path_label
                        }))
                    }
                    "reconcile" => pretty_json(&crate::feedback::probes::FreshnessReconciler::reconcile(&self.storage)?),
                    "probes" => {
                        let probe_fb_path = fb_opt.unwrap_or_else(
                            crate::feedback::FeedbackEngine::default_feedback_path,
                        );
                        let rep = crate::feedback::probes::SelfEvolutionProbeEngine::run_probes(
                            &self.storage,
                            &probe_fb_path,
                            arg_bool(args, "auto_heal", true),
                            arg_bool(args, "auto_feedback", false),
                        )?;
                        pretty_json(&rep)
                    }
                    other => bail!("未知 feedback action: {}", other),
                }
            }

            "body_audit_query" => {
                use crate::storage::duckdb_analytics::{AnalyticsProvider, DuckDbAnalyticsEngine};
                use crate::storage::models::AuditQueryFilter;

                let action = arg_str(args, "action").unwrap_or("query");
                match action {
                    "summary" => {
                        let window = arg_str(args, "window").unwrap_or("7d");
                        let days = arg_usize(args, "days", 7);
                        let summary = self.storage.audit_domain_summary(window)?;
                        let olap = DuckDbAnalyticsEngine::from_synced_audit_events(self.storage.provider().clone())
                            .and_then(|eng| eng.audit_analytics_summary(days))
                            .ok();
                        pretty_json(&json!({ "summary": summary, "olap": olap }))
                    }
                    "trace" => {
                        let trace_id = arg_str(args, "trace_id").unwrap_or("");
                        if trace_id.trim().is_empty() {
                            bail!("action=trace 必须提供 trace_id");
                        }
                        let rows = self.storage.query_audit_events(&AuditQueryFilter {
                            trace_id: Some(trace_id.to_string()),
                            limit: arg_usize(args, "limit", 100),
                            ..Default::default()
                        })?;
                        pretty_json(&json!({
                            "trace_id": trace_id,
                            "count": rows.len(),
                            "events": rows,
                        }))
                    }
                    "evolve" => {
                        let fb_path = crate::feedback::FeedbackEngine::find_existing_feedback_path();
                        pretty_json(&crate::audit::AuditEvolutionAnalyzer::run_evolution_cycle(
                            &self.storage,
                            fb_path.as_deref(),
                            arg_bool(args, "auto_feedback", false),
                            3,
                        )?)
                    }
                    "export" => {
                        let default_out = crate::config::Config::load_effective_or_default()
                            .effective_temp_dir()
                            .join("audit_events_export.parquet");
                        let default_out_str = default_out.to_string_lossy().to_string();
                        let out_path = arg_str(args, "output_path").unwrap_or(&default_out_str);
                        let engine = DuckDbAnalyticsEngine::from_synced_audit_events(self.storage.provider().clone())?;
                        pretty_json(&engine.export_to_parquet("audit_events", out_path)?)
                    }
                    "query" | "list" => {
                        let opt = |k| arg_str(args, k).map(str::to_string);
                        let filter = AuditQueryFilter {
                            domain: opt("domain"),
                            actor_kind: opt("actor_kind"),
                            category: opt("category"),
                            action: opt("filter_action"),
                            outcome: opt("outcome"),
                            trace_id: opt("trace_id"),
                            session_id: opt("session_id"),
                            target_contains: opt("target_contains"),
                            window: Some(arg_str(args, "window").unwrap_or("7d").to_string()),
                            limit: arg_usize(args, "limit", 30),
                        };
                        let rows = self.storage.query_audit_events(&filter)?;
                        pretty_json(&json!({ "count": rows.len(), "events": rows }))
                    }
                    other => bail!("未知 body_audit_query action: {}", other),
                }
            }

            "body_state" | "body_handoff" | "body_governance" | "body_fact_write"
            | "body_ops_state" => self.handle_body_state(args),

            _ => bail!("Unknown tool: {}", name),
        }
    }
}
