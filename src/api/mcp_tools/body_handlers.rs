use serde_json::Value;
use anyhow::{bail, Result};


use super::McpToolRegistry;

impl McpToolRegistry {
    pub(super) fn call_body_tool(&self, name: &str, args: &Value) -> Option<Result<String>> {
        if !matches!(name, "body_demo_scenario" | "body_benchmark" | "body_feedback" | "body_audit_query" | "body_state") {
            return None;
        }
        Some(self.call_body_tool_inner(name, args))
    }

    fn call_body_tool_inner(&self, name: &str, args: &Value) -> Result<String> {
        match name {
            "body_demo_scenario" => {
                use crate::demo::DemoEngine;
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
                match action {
                    "run" => {
                        let id = args.get("scenario_id").and_then(|v| v.as_str()).unwrap_or("scene-1");
                        let res = DemoEngine::run_scenario(self.storage.provider().clone(), id)?;
                        Ok(serde_json::to_string_pretty(&res)?)
                    }
                    "roi" => {
                        let roi = DemoEngine::compute_roi(self.storage.provider().as_ref())?;
                        Ok(serde_json::to_string_pretty(&roi)?)
                    }
                    "reset" => {
                        let cleaned = DemoEngine::reset_sandbox(self.storage.provider().as_ref())?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({ "cleaned": cleaned }))?)
                    }
                    "parity" => {
                        let tools = self.list_tools();
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "total_mcp_tools": tools.len(),
                            "tools": tools.iter().filter_map(|t| t.get("name").and_then(|v| v.as_str())).collect::<Vec<_>>(),
                        }))?)
                    }
                    _ => Ok(serde_json::to_string_pretty(&DemoEngine::list_scenarios())?),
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

                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("report");
                match action {
                    "workloads" => Ok(serde_json::to_string_pretty(&serde_json::json!({
                        "workloads": list_workload_specs(),
                        "provenance_rules": ProvenanceRule::list_all(),
                    }))?),
                    "run" => {
                        let suite = args.get("suite").and_then(|v| v.as_str()).unwrap_or("full");
                        let save = args.get("save").and_then(|v| v.as_bool()).unwrap_or(true);
                        let report = BenchmarkEngine::run_suite(
                            self.storage.provider().clone(),
                            suite,
                            save,
                            None,
                        )?;
                        if !report.sla_passed || !report.quality_non_degraded {
                            anyhow::bail!(
                                "Benchmark gate failed: sla_passed={}, quality_non_degraded={}",
                                report.sla_passed,
                                report.quality_non_degraded
                            );
                        }
                        Ok(serde_json::to_string_pretty(&report)?)
                    }
                    "report" => {
                        let run_id = args.get("run_id").and_then(|v| v.as_str());
                        let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("json");
                        let rec_opt = if let Some(id) = run_id {
                            self.storage.get_benchmark_run(id)?
                        } else {
                            self.storage.list_benchmark_runs(1)?.into_iter().next()
                        };
                        let Some(rec) = rec_opt else {
                            return Ok(serde_json::to_string_pretty(&serde_json::json!({
                                "status": "empty",
                                "message": "尚无基准评测记录，请先执行 body_benchmark(action='run')"
                            }))?);
                        };
                        let payload = BenchmarkReportPayload::from_record(&rec);
                        match format {
                            "markdown" => render_markdown_report(&payload),
                            "csv" => render_csv_report(&payload),
                            _ => Ok(serde_json::to_string_pretty(&payload)?),
                        }
                    }
                    "ledger" => {
                        let window = args.get("window").and_then(|v| v.as_str()).unwrap_or("7d");
                        let tool_filter = args.get("tool_filter").and_then(|v| v.as_str());
                        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
                        let summary = self.storage.query_effectiveness_ledger(window, tool_filter, limit)?;
                        Ok(serde_json::to_string_pretty(&summary)?)
                    }
                    "compare" => {
                        let a_id = args.get("run_a").and_then(|v| v.as_str()).unwrap_or("");
                        let b_id = args.get("run_b").and_then(|v| v.as_str()).unwrap_or("");
                        let Some(a) = self.storage.get_benchmark_run(a_id)? else {
                            bail!("未找到基准批次 run_a: {}", a_id);
                        };
                        let Some(b) = self.storage.get_benchmark_run(b_id)? else {
                            bail!("未找到基准批次 run_b: {}", b_id);
                        };
                        let diff = EffectivenessLedger::compare_runs(&a, &b);
                        Ok(serde_json::to_string_pretty(&diff)?)
                    }
                    "export" => {
                        let format = args.get("format").and_then(|v| v.as_str()).unwrap_or("markdown");
                        let rec_opt = self.storage.list_benchmark_runs(1)?.into_iter().next();
                        let Some(rec) = rec_opt else {
                            bail!("尚无基准评测记录可导出");
                        };
                        let payload = BenchmarkReportPayload::from_record(&rec);
                        match format {
                            "csv" => render_csv_report(&payload),
                            "json" => Ok(serde_json::to_string_pretty(&payload)?),
                            _ => render_markdown_report(&payload),
                        }
                    }
                    "reset" => {
                        let cleaned = BenchmarkEngine::reset_sandbox(self.storage.provider().as_ref())?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({ "cleaned": cleaned }))?)
                    }
                    "competitors" => {
                        let track = args.get("track").and_then(|v| v.as_str()).unwrap_or("all");
                        let results = crate::benchmark::competitors::run_competitor_track(
                            self.storage.provider().clone(),
                            track,
                        )?;
                        let matrix = crate::benchmark::competitors::build_competitor_capability_matrix();
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "spec_version": crate::benchmark::BENCHMARK_SPEC_VERSION,
                            "results": results,
                            "capability_matrix": matrix,
                        }))?)
                    }
                    other => bail!("未知 benchmark action: {}", other),
                }
            }

            "body_feedback" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
                let fb_path = crate::feedback::FeedbackEngine::default_feedback_path();
                match action {
                    "list" => {
                        let items = crate::feedback::FeedbackEngine::list_items(&fb_path)?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "path": fb_path.to_string_lossy(),
                            "count": items.len(),
                            "items": items
                        }))?)
                    }
                    "add" => {
                        let category = args.get("category").and_then(|v| v.as_str()).unwrap_or("CON");
                        let priority = args.get("priority").and_then(|v| v.as_str()).unwrap_or("P1");
                        let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("");
                        let evidence = args.get("evidence").and_then(|v| v.as_str()).unwrap_or("");
                        let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
                        let item = crate::feedback::FeedbackEngine::add_item(
                            &fb_path, category, priority, title, evidence, target,
                        )?;
                        Ok(serde_json::to_string_pretty(&item)?)
                    }
                    "sync" => {
                        let added = crate::feedback::FeedbackEngine::sync_verified_to_memories(
                            &fb_path,
                            &self.storage,
                        )?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "synced_to_memories": added,
                            "path": fb_path.to_string_lossy()
                        }))?)
                    }
                    "reconcile" => {
                        let rep = crate::feedback::probes::FreshnessReconciler::reconcile(&self.storage)?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "probes" => {
                        let auto_heal = args.get("auto_heal").and_then(|v| v.as_bool()).unwrap_or(true);
                        let auto_feedback = args.get("auto_feedback").and_then(|v| v.as_bool()).unwrap_or(false);
                        let rep = crate::feedback::probes::SelfEvolutionProbeEngine::run_probes(
                            &self.storage,
                            &fb_path,
                            auto_heal,
                            auto_feedback,
                        )?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    other => bail!("未知 feedback action: {}", other),
                }
            }

            "body_audit_query" => {
                use crate::storage::duckdb_analytics::{AnalyticsProvider, DuckDbAnalyticsEngine};
                use crate::storage::models::AuditQueryFilter;

                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("query");
                match action {
                    "summary" => {
                        let window = args.get("window").and_then(|v| v.as_str()).unwrap_or("7d");
                        let days = args.get("days").and_then(|v| v.as_u64()).unwrap_or(7) as usize;
                        let summary = self.storage.audit_domain_summary(window)?;
                        let olap = DuckDbAnalyticsEngine::from_synced_audit_events(self.storage.provider().clone())
                            .and_then(|eng| eng.audit_analytics_summary(days))
                            .ok();
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "summary": summary,
                            "olap": olap,
                        }))?)
                    }
                    "trace" => {
                        let trace_id = args.get("trace_id").and_then(|v| v.as_str()).unwrap_or("");
                        if trace_id.trim().is_empty() {
                            bail!("action=trace 必须提供 trace_id");
                        }
                        let rows = self.storage.query_audit_events(&AuditQueryFilter {
                            trace_id: Some(trace_id.to_string()),
                            limit: args.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize,
                            ..Default::default()
                        })?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "trace_id": trace_id,
                            "count": rows.len(),
                            "events": rows,
                        }))?)
                    }
                    "evolve" => {
                        let auto_fb = args.get("auto_feedback").and_then(|v| v.as_bool()).unwrap_or(false);
                        let fb_path = crate::feedback::FeedbackEngine::default_feedback_path();
                        let rep = crate::audit::AuditEvolutionAnalyzer::run_evolution_cycle(
                            &self.storage,
                            Some(&fb_path),
                            auto_fb,
                            3,
                        )?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "export" => {
                        let default_out = crate::config::Config::load_effective_or_default()
                            .effective_temp_dir()
                            .join("audit_events_export.csv");
                        let default_out_str = default_out.to_string_lossy().to_string();
                        let out_path = args
                            .get("output_path")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&default_out_str);
                        let engine = DuckDbAnalyticsEngine::from_synced_audit_events(self.storage.provider().clone())?;
                        let exp = engine.export_to_parquet("audit_events", out_path)?;
                        Ok(serde_json::to_string_pretty(&exp)?)
                    }
                    _ => {
                        let filter = AuditQueryFilter {
                            domain: args.get("domain").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            actor_kind: args.get("actor_kind").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            category: args.get("category").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            action: args.get("filter_action").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            outcome: args.get("outcome").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            trace_id: args.get("trace_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            target_contains: args.get("target_contains").and_then(|v| v.as_str()).map(|s| s.to_string()),
                            window: Some(args.get("window").and_then(|v| v.as_str()).unwrap_or("7d").to_string()),
                            limit: args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30) as usize,
                        };
                        let rows = self.storage.query_audit_events(&filter)?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "count": rows.len(),
                            "events": rows,
                        }))?)
                    }
                }
            }

            "body_state" => {
                use crate::body::{
                    AutonomyEnvelope, BodyManifestEngine, ContinuityInput, ContinuityManager,
                    HomeostasisVitalsEngine,
                };
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("manifest");
                match action {
                    "manifest" => {
                        let m = BodyManifestEngine::build(&self.storage);
                        Ok(serde_json::to_string_pretty(&m)?)
                    }
                    "vitals" => {
                        let v = HomeostasisVitalsEngine::assess(&self.storage);
                        Ok(serde_json::to_string_pretty(&v)?)
                    }
                    "envelope" => {
                        if let Some(chk_act) = args.get("check_action").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                            let target = args.get("target").and_then(|v| v.as_str());
                            let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(true);
                            let dec = AutonomyEnvelope::evaluate(chk_act, target, dry_run);
                            Ok(serde_json::to_string_pretty(&dec)?)
                        } else {
                            Ok(serde_json::to_string_pretty(&serde_json::json!({
                                "matrix": AutonomyEnvelope::policy_matrix(),
                            }))?)
                        }
                    }
                    "handoff_save" => {
                        let goal = args
                            .get("goal_summary")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if goal.is_empty() {
                            bail!("action=handoff_save 必须提供 goal_summary");
                        }
                        let parse_vec = |k: &str| -> Vec<String> {
                            args.get(k)
                                .and_then(|v| v.as_array())
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                        .collect()
                                })
                                .unwrap_or_default()
                        };
                        let current_ident = crate::body::agent_identity::current();
                        let from_brain = args
                            .get("from_brain")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| {
                                current_ident
                                    .as_ref()
                                    .map(|id| id.agent_id.trim().to_string())
                                    .filter(|s| !s.is_empty())
                            })
                            .unwrap_or_else(|| "mcp-brain".to_string());
                        let session_id = args
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| {
                                current_ident
                                    .as_ref()
                                    .map(|id| id.session_id.trim().to_string())
                                    .filter(|s| !s.is_empty())
                            })
                            .unwrap_or_else(|| "mcp-live".to_string());
                        let base_model_id = args.get("base_model_id").and_then(|v| v.as_str());
                        let fw_snap_id = args.get("fast_weight_snapshot_id").and_then(|v| v.as_str());
                        let workspace_root = args
                            .get("workspace_root")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| {
                                std::env::current_dir()
                                    .ok()
                                    .map(|p| p.to_string_lossy().to_string())
                            });
                        let cp = ContinuityManager::save_capsule_with_fast_weight(
                            &self.storage,
                            ContinuityInput {
                                from_brain,
                                session_id,
                                goal_summary: goal.to_string(),
                                active_files: parse_vec("active_files"),
                                active_locks: Vec::new(),
                                verified_facts: parse_vec("verified_facts"),
                                open_blockers: parse_vec("open_blockers"),
                                next_step_hint: args
                                    .get("next_step_hint")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                token_budget: Some(300),
                                workspace_root,
                            },
                            crate::config::Config::load_effective_or_default()
                                .build_tx_memory_provider(self.storage.clone())
                                .ok()
                                .and_then(|p| p.current_tx_epoch().ok())
                                .unwrap_or(0),
                            base_model_id,
                            fw_snap_id,
                        )?;
                        Ok(serde_json::to_string_pretty(&cp)?)
                    }
                    "handoff_resume" => {
                        let current_ident = crate::body::agent_identity::current();
                        let by_brain = args
                            .get("from_brain")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .or_else(|| {
                                current_ident
                                    .as_ref()
                                    .map(|id| id.agent_id.trim().to_string())
                                    .filter(|s| !s.is_empty())
                            })
                            .unwrap_or_else(|| "mcp-brain".to_string());
                        let cid = args.get("checkpoint_id").and_then(|v| v.as_str());
                        let target_model = args.get("base_model_id").and_then(|v| v.as_str());
                        let outcome = ContinuityManager::resume_for_brain(
                            &self.storage,
                            &by_brain,
                            cid,
                            target_model,
                        )?;
                        if let Some(ref o) = outcome {
                            Ok(serde_json::to_string_pretty(&serde_json::json!({
                                "resumed": true,
                                "checkpoint": &o.checkpoint,
                                "attach_mode": &o.attach_mode,
                                "reason": &o.reason,
                                "brief_snippet": &o.brief_snippet,
                            }))?)
                        } else {
                            let hint = ContinuityManager::inspect_latest_resumed_hint(&self.storage, cid)?;
                            let reason = if let Some(ref last) = hint {
                                format!(
                                    "当前暂无活跃待接力胶囊；最近胶囊 `{}` 已于 {} 被 `{}` 接力消费 (请确认无并发重复接力，或先执行 handoff_save)",
                                    last.checkpoint_id,
                                    last.resumed_at.as_deref().unwrap_or("unknown"),
                                    last.resumed_by_brain.as_deref().unwrap_or("unknown")
                                )
                            } else {
                                "当前暂无活跃待接力胶囊，且无历史接力记录。".to_string()
                            };
                            Ok(serde_json::to_string_pretty(&serde_json::json!({
                                "resumed": false,
                                "checkpoint": null,
                                "attach_mode": null,
                                "reason": reason,
                                "brief_snippet": null,
                                "already_resumed_by": hint.as_ref().and_then(|c| c.resumed_by_brain.clone()),
                                "last_resumed_checkpoint_id": hint.as_ref().map(|c| c.checkpoint_id.clone()),
                                "last_resumed_at": hint.as_ref().and_then(|c| c.resumed_at.clone()),
                            }))?)
                        }
                    }
                    "heal" => {
                        let rep = HomeostasisVitalsEngine::run_l1_autonomic_heal(&self.storage)?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "locks" => {
                        use crate::coordination::{
                            CoordinationEngine, LockRequest, LockScope, ResourceType,
                        };
                        let lock_action = args
                            .get("lock_action")
                            .or_else(|| args.get("op"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("list");
                        let engine = CoordinationEngine::new(self.storage.provider().clone());
                        let ambient = crate::body::agent_identity::current();
                        let ambient_agent = ambient.as_ref().map(|i| i.agent_id.as_str());
                        let ambient_session = ambient
                            .as_ref()
                            .map(|i| i.session_id.as_str())
                            .filter(|s| !s.is_empty());
                        match lock_action {
                            "list" => {
                                let rt_opt = args
                                    .get("resource_type")
                                    .and_then(|v| v.as_str())
                                    .map(ResourceType::from_str_loose);
                                let list = engine.list_active_locks(rt_opt.as_ref())?;
                                let enriched: Vec<serde_json::Value> = list
                                    .into_iter()
                                    .map(|lock| {
                                        let (remaining_seconds, expiring_soon, renew_hint) =
                                            crate::coordination::CoordinationEngine::annotate_lock_expiry(&lock);
                                        let mut item = serde_json::to_value(&lock).unwrap_or_default();
                                        if let Some(obj) = item.as_object_mut() {
                                            if let Some(rem) = remaining_seconds {
                                                obj.insert(
                                                    "remaining_seconds".to_string(),
                                                    serde_json::json!(rem),
                                                );
                                            }
                                            obj.insert(
                                                "expiring_soon".to_string(),
                                                serde_json::json!(expiring_soon),
                                            );
                                            if let Some(hint) = renew_hint {
                                                obj.insert(
                                                    "renew_hint".to_string(),
                                                    serde_json::json!(hint),
                                                );
                                            }
                                        }
                                        item
                                    })
                                    .collect();
                                Ok(serde_json::to_string_pretty(&enriched)?)
                            }
                            "check" => {
                                let rt_str = args
                                    .get("resource_type")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("file");
                                let res_id = args
                                    .get("resource_id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim();
                                if res_id.is_empty() {
                                    bail!("action=locks lock_action=check 需要提供 resource_id");
                                }
                                let rt = ResourceType::from_str_loose(rt_str);
                                let info = if matches!(rt, ResourceType::File | ResourceType::Directory) {
                                    engine.check_path_lock(res_id)?
                                } else {
                                    engine.check_resource(&rt, res_id)?
                                };
                                Ok(serde_json::to_string_pretty(&info)?)
                            }
                            "acquire" => {
                                let rt_str = args
                                    .get("resource_type")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("custom");
                                let res_id = args
                                    .get("resource_id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim();
                                if res_id.is_empty() {
                                    bail!("action=locks lock_action=acquire 需要提供 resource_id");
                                }
                                let scope_str = args
                                    .get("scope")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("exclusive");
                                let holder = args
                                    .get("holder_agent")
                                    .and_then(|v| v.as_str())
                                    .or(ambient_agent)
                                    .unwrap_or("current-agent");
                                let ttl = args
                                    .get("ttl_seconds")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(300);
                                let session_override = args
                                    .get("session_id")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty());
                                let mut meta = args.get("metadata").cloned();
                                if let Some(sid) = session_override.or(ambient_session) {
                                    let mut obj = match meta {
                                        Some(serde_json::Value::Object(m)) => m,
                                        _ => serde_json::Map::new(),
                                    };
                                    obj.entry("session_id".to_string())
                                        .or_insert_with(|| serde_json::Value::String(sid.to_string()));
                                    meta = Some(serde_json::Value::Object(obj));
                                }
                                let req = LockRequest {
                                    resource_type: ResourceType::from_str_loose(rt_str),
                                    resource_id: res_id.to_string(),
                                    scope: LockScope::from_str_loose(scope_str),
                                    holder_agent: holder.to_string(),
                                    holder_pid: args
                                        .get("holder_pid")
                                        .and_then(|v| v.as_u64())
                                        .map(|p| p as u32),
                                    ttl_seconds: ttl,
                                    metadata: meta,
                                };
                                let res = engine.try_acquire(&req)?;
                                Ok(serde_json::to_string_pretty(&res)?)
                            }
                            "release" => {
                                let lock_id = args.get("lock_id").and_then(|v| v.as_str());
                                let resource_type =
                                    args.get("resource_type").and_then(|v| v.as_str());
                                let resource_id = args.get("resource_id").and_then(|v| v.as_str());
                                let holder = args
                                    .get("holder_agent")
                                    .or_else(|| args.get("agent_id"))
                                    .and_then(|v| v.as_str())
                                    .or(ambient_agent)
                                    .or(Some("current-agent"));
                                let caller_session = args
                                    .get("session_id")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .or(ambient_session);
                                let force = args
                                    .get("force")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                let fencing_token =
                                    args.get("fencing_token").and_then(|v| v.as_u64());
                                let (resolved_id, released) = engine.release_flexible_with_session(
                                    lock_id,
                                    resource_type,
                                    resource_id,
                                    holder,
                                    caller_session,
                                    force,
                                    fencing_token,
                                )?;
                                Ok(serde_json::to_string_pretty(&serde_json::json!({
                                    "lock_id": resolved_id.unwrap_or_default(),
                                    "resource_type": resource_type,
                                    "resource_id": resource_id,
                                    "released": released,
                                    "force": force,
                                }))?)
                            }
                            "renew" => {
                                let lock_id = args.get("lock_id").and_then(|v| v.as_str());
                                let resource_type =
                                    args.get("resource_type").and_then(|v| v.as_str());
                                let resource_id = args.get("resource_id").and_then(|v| v.as_str());
                                let holder = args
                                    .get("holder_agent")
                                    .or_else(|| args.get("agent_id"))
                                    .and_then(|v| v.as_str())
                                    .or(ambient_agent)
                                    .or(Some("current-agent"));
                                let caller_session = args
                                    .get("session_id")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .or(ambient_session);
                                let ttl = args
                                    .get("ttl_seconds")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(300);
                                let outcome = engine.renew_flexible_with_session(
                                    lock_id,
                                    resource_type,
                                    resource_id,
                                    holder,
                                    caller_session,
                                    ttl,
                                )?;
                                Ok(serde_json::to_string_pretty(&outcome)?)
                            }
                            other => bail!("未知 locks 子操作: {}（可选 list/acquire/renew/release/check）", other),
                        }
                    }
                    "peers" => {
                        let cfg = crate::config::Config::load_or_default(None).unwrap_or_default();
                        let client = crate::mesh::MeshClient::new(&cfg.mesh, cfg.web.auth_token.clone());
                        let peers = client.query_peer_body_manifests();
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "configured_peers": client.peers(),
                            "results": peers,
                        }))?)
                    }
                    "memory_trust_update" => {
                        let memory_id = args.get("memory_id").and_then(|v| v.as_str()).unwrap_or("").trim();
                        let trust_level = args.get("trust_level").and_then(|v| v.as_str()).unwrap_or("").trim();
                        if memory_id.is_empty() || trust_level.is_empty() {
                            bail!("action=memory_trust_update 必须提供 memory_id 与 trust_level");
                        }
                        let contradiction_refs = args.get("contradiction_refs").and_then(|v| v.as_array()).map(|items| {
                            items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect::<Vec<_>>()
                        });
                        let manager = crate::memory::MemoryManager::new(self.storage.clone());
                        let updated = manager.update_trust(memory_id, trust_level, contradiction_refs.clone())?;
                        crate::audit::AuditLogger::record_best_effort(
                            &self.storage,
                            crate::audit::AuditEventInput::in_agent("mcp", "state", "memory_trust_update")
                                .with_target("memory_id", memory_id)
                                .with_outcome("success")
                                .with_delta(serde_json::json!({
                                    "memory_id": memory_id,
                                    "trust_level": updated.trust_level,
                                    "contradiction_refs": updated.contradiction_refs,
                                })),
                        );
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "updated": true,
                            "memory": updated,
                        }))?)
                    }
                    "memory_quarantine" => {
                        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                        let query = args.get("query").and_then(|v| v.as_str());
                        let manager = crate::memory::MemoryManager::new(self.storage.clone());
                        let items = manager.list_quarantined(limit, query)?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "count": items.len(),
                            "items": items,
                        }))?)
                    }
                    "audit_pending_intents" => {
                        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                        let pending = crate::storage::canonical::pending_audit_intents(
                            self.storage.provider().as_ref(),
                            limit,
                        )?;
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "count": pending.len(),
                            "intents": pending,
                        }))?)
                    }
                    "runtime_mode" => {
                        let mode_arg = args.get("mode").and_then(|v| v.as_str());
                        let primary_arg = args.get("shadow_primary").and_then(|v| v.as_str());
                        let profile_arg = args.get("mcp_profile").and_then(|v| v.as_str());
                        if mode_arg.is_some() || primary_arg.is_some() || profile_arg.is_some() {
                            let cur = crate::config::Config::load_effective_or_default();
                            let next_mode = match mode_arg {
                                Some(m) => crate::config::RuntimeMode::parse_str(m)
                                    .ok_or_else(|| anyhow::anyhow!("未知 mode: {}", m))?,
                                None => crate::config::RuntimeMode::parse_str(&cur.runtime.mode)
                                    .unwrap_or(crate::config::RuntimeMode::BodyOnly),
                            };
                            let next_profile = match profile_arg {
                                Some(p) => Some(
                                    crate::config::McpToolProfile::parse_str(p)
                                        .ok_or_else(|| anyhow::anyhow!("未知 mcp_profile: {}", p))?,
                                ),
                                None => None,
                            };
                            let (cfg_path, updated) = crate::config::Config::update_runtime_mode(
                                None,
                                next_mode,
                                primary_arg,
                                next_profile,
                            )?;
                            let mut payload = crate::body::ShadowAbEngine::build_runtime_status(&updated);
                            if let Some(obj) = payload.as_object_mut() {
                                obj.insert("config_path".to_string(), serde_json::json!(cfg_path.to_string_lossy()));
                            }
                            Ok(serde_json::to_string_pretty(&payload)?)
                        } else {
                            let cur = crate::config::Config::load_effective_or_default();
                            Ok(serde_json::to_string_pretty(
                                &crate::body::ShadowAbEngine::build_runtime_status(&cur),
                            )?)
                        }
                    }
                    "ab_report" => {
                        let cur = crate::config::Config::load_effective_or_default();
                        let window = args.get("window").and_then(|v| v.as_str()).unwrap_or("7d");
                        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(200) as usize;
                        let rep = crate::body::ShadowAbEngine::build_ab_report(
                            &self.storage,
                            &cur,
                            window,
                            limit,
                        )?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "ab_compare" => {
                        let query = args
                            .get("query")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| anyhow::anyhow!("action=ab_compare 必须提供 query"))?;
                        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
                        let cur = crate::config::Config::load_effective_or_default();
                        let opts = crate::body::AbCompareOptions {
                            scope_path: args.get("scope_path").and_then(|v| v.as_str()).map(str::to_string),
                            hybrid: args.get("hybrid").and_then(|v| v.as_bool()).unwrap_or(true),
                            fuzzy: args.get("fuzzy").and_then(|v| v.as_bool()).unwrap_or(true),
                            use_fuzzy_index: args
                                .get("use_fuzzy_index")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(cur.knowledge_graph.db_fuzzy_index),
                            ..Default::default()
                        };
                        let rep = crate::body::ShadowAbEngine::compare_asset_search_detailed(
                            &self.storage,
                            &cur,
                            query,
                            limit,
                            &opts,
                            "mcp-ab",
                        )?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "perf_snapshot" => {
                        let label = args.get("label").and_then(|v| v.as_str());
                        let set_baseline = args
                            .get("set_baseline")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let snap = crate::body::BodyPerfEngine::capture_snapshot(
                            &self.storage,
                            label,
                            set_baseline,
                        )?;
                        Ok(serde_json::to_string_pretty(&snap)?)
                    }
                    "perf_report" | "perf_awr" => {
                        if let Some(rid) = args
                            .get("report_id")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                        {
                            let rep = crate::body::BodyPerfEngine::load_perf_report(
                                self.storage.provider().as_ref(),
                                rid,
                            )
                            .ok_or_else(|| anyhow::anyhow!("未找到历史性能体检报告: {}", rid))?;
                            return Ok(serde_json::to_string_pretty(&rep)?);
                        }
                        let snap_a = args.get("snap_a").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
                        let snap_b = args.get("snap_b").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
                        let vs_baseline = args
                            .get("vs_baseline")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true);
                        let rep = crate::body::BodyPerfEngine::generate_perf_report(
                            &self.storage,
                            snap_a,
                            snap_b,
                            vs_baseline,
                        )?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "perf_snapshots" => {
                        let (snapshots, baseline) =
                            crate::body::BodyPerfEngine::list_snapshots_meta(self.storage.provider().as_ref());
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "baseline": baseline,
                            "snapshots": snapshots,
                            "count": snapshots.len(),
                        }))?)
                    }
                    "perf_reports" => {
                        let reports =
                            crate::body::BodyPerfEngine::list_perf_reports_meta(self.storage.provider().as_ref());
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "reports": reports,
                            "count": reports.len(),
                        }))?)
                    }
                    "perf_delete" => {
                        let kind = args
                            .get("target_kind")
                            .or_else(|| args.get("kind"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("auto");
                        let target_id = args
                            .get("target_id")
                            .or_else(|| args.get("id"))
                            .or_else(|| args.get("report_id"))
                            .or_else(|| args.get("snapshot_id"))
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| anyhow::anyhow!("perf_delete 需要提供 target_id (或 report_id / snapshot_id)"))?;
                        let res = crate::body::BodyPerfEngine::delete_perf_artifact(
                            &self.storage,
                            kind,
                            target_id,
                        )?;
                        Ok(serde_json::to_string_pretty(&res)?)
                    }
                    "perf_tune" => {
                        let rep = crate::body::BodyPerfEngine::run_l1_auto_tune(&self.storage)?;
                        Ok(serde_json::to_string_pretty(&rep)?)
                    }
                    "metrics" => {
                        let fmt = args
                            .get("format")
                            .and_then(|v| v.as_str())
                            .unwrap_or("prometheus");
                        if fmt.eq_ignore_ascii_case("json") {
                            let val = crate::body::flagship_metrics_json_value(
                                self.storage.provider().as_ref(),
                                0.0,
                            );
                            Ok(serde_json::to_string_pretty(&val)?)
                        } else {
                            let text = crate::body::render_flagship_prometheus_metrics(
                                self.storage.provider().as_ref(),
                                0.0,
                            );
                            Ok(serde_json::to_string_pretty(&serde_json::json!({
                                "format": "prometheus",
                                "content_type": "text/plain; version=0.0.4; charset=utf-8",
                                "metrics_text": text,
                            }))?)
                        }
                    }
                    // Phase 87: Active Session Live View
                    "sessions" => {
                        let ttl_secs = args
                            .get("ttl_secs")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(60);
                        let limit = args
                            .get("limit")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(50) as usize;
                        let sessions = crate::web::sessions::build_active_sessions(
                            self.storage.provider().as_ref(),
                            ttl_secs,
                            limit,
                        );
                        let count = sessions.len();
                        Ok(serde_json::to_string_pretty(&serde_json::json!({
                            "active_sessions": sessions,
                            "count": count,
                            "ttl_secs": ttl_secs,
                        }))?)
                    }
                    "tool_stats" | "statements" => {
                        let window_secs = args
                            .get("window_secs")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(3600);
                        let top_n = args
                            .get("top_n")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(10) as usize;
                        let buckets = args
                            .get("buckets")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(8) as usize;
                        let sort_by = args
                            .get("sort_by")
                            .and_then(|v| v.as_str())
                            .unwrap_or("p95");
                        let report = crate::web::sessions::build_statements_report(
                            self.storage.provider().as_ref(),
                            window_secs,
                            top_n,
                            buckets,
                            sort_by,
                        );
                        Ok(serde_json::to_string_pretty(&report)?)
                    }
                    // Phase 89: 会话维度 Top-N 排行 + 实时洞察 + 健康分
                    "dashboard" => {
                        let ttl_secs = args
                            .get("ttl_secs")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(60);
                        let limit = args
                            .get("limit")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(50) as usize;
                        let top_n = args
                            .get("top_n")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(5) as usize;
                        let report = crate::web::session_insights::build_session_dashboard(
                            self.storage.provider().as_ref(),
                            ttl_secs,
                            limit,
                            top_n,
                        );
                        Ok(serde_json::to_string_pretty(&report)?)
                    }
                    _ => bail!("未知 body_state action: {}", action),
                }
            }

            _ => bail!("Unknown tool: {}", name),
        }
    }
}
