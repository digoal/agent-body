//! MCP `body_state` 主分发处理器（状态、连续性交接、自愈、记忆治理、性能体检、实时视图与技能金库）。

use std::path::PathBuf;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{
    arg_bool, arg_str, arg_str_any, arg_str_any_trimmed, arg_str_trimmed, arg_u64, arg_usize,
    pretty_json, McpToolRegistry,
};

fn resolve_vault_root(args: &Value) -> PathBuf {
    arg_str(args, "vault_root")
        .map(PathBuf::from)
        .unwrap_or_else(crate::ecosystem::skill_vault::default_vault_root)
}

fn resolve_handoff_actor(
    args: &Value,
    arg_key: &str,
    ident: Option<&crate::body::AgentIdentity>,
    from_ident: impl FnOnce(&crate::body::AgentIdentity) -> &str,
    fallback: &str,
) -> String {
    arg_str_trimmed(args, arg_key)
        .map(str::to_string)
        .or_else(|| {
            ident
                .map(from_ident)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| fallback.to_string())
}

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

impl McpToolRegistry {
    pub(super) fn handle_body_state(&self, args: &Value) -> Result<String> {
        use crate::body::{
            AutonomyEnvelope, BodyManifestEngine, ContinuityInput, ContinuityManager,
            HomeostasisVitalsEngine,
        };
        let action = super::resolve_body_state_action(args);
        match action {
            "manifest" => pretty_json(&BodyManifestEngine::build(&self.storage)),
            "vitals" => pretty_json(&HomeostasisVitalsEngine::assess(&self.storage)),
            "envelope" => {
                if let Some(chk_act) = arg_str_trimmed(args, "check_action") {
                    let target = arg_str(args, "target");
                    let dry_run = arg_bool(args, "dry_run", true);
                    pretty_json(&AutonomyEnvelope::evaluate(chk_act, target, dry_run))
                } else {
                    pretty_json(&json!({ "matrix": AutonomyEnvelope::policy_matrix() }))
                }
            }
            "handoff_save" => {
                let Some(goal) = arg_str_any_trimmed(args, &["goal_summary", "goal"]) else {
                    bail!("action=handoff_save 必须提供 goal_summary（或别名 goal）");
                };
                let current_ident = crate::body::agent_identity::current();
                let from_brain = resolve_handoff_actor(
                    args,
                    "from_brain",
                    current_ident.as_ref(),
                    |id| &id.agent_id,
                    "mcp-brain",
                );
                let session_id = resolve_handoff_actor(
                    args,
                    "session_id",
                    current_ident.as_ref(),
                    |id| &id.session_id,
                    "mcp-live",
                );
                let workspace_root = arg_str_any_trimmed(args, &["workspace_root", "workspace"])
                    .map(str::to_string)
                    .or_else(|| {
                        std::env::current_dir()
                            .ok()
                            .map(|p| p.to_string_lossy().to_string())
                    });
                let tx_epoch = crate::config::Config::load_effective_or_default()
                    .build_tx_memory_provider(self.storage.clone())
                    .ok()
                    .and_then(|p| p.current_tx_epoch().ok())
                    .unwrap_or(0);
                let cp = ContinuityManager::save_capsule_with_fast_weight(
                    &self.storage,
                    ContinuityInput {
                        from_brain,
                        session_id,
                        goal_summary: goal.to_string(),
                        active_files: parse_str_vec(args, "active_files"),
                        active_locks: Vec::new(),
                        verified_facts: parse_str_vec(args, "verified_facts"),
                        open_blockers: parse_str_vec(args, "open_blockers"),
                        next_step_hint: arg_str(args, "next_step_hint").unwrap_or("").to_string(),
                        token_budget: Some(300),
                        workspace_root,
                    },
                    tx_epoch,
                    arg_str(args, "base_model_id"),
                    arg_str(args, "fast_weight_snapshot_id"),
                )?;
                pretty_json(&cp)
            }
            "handoff_resume" => {
                let current_ident = crate::body::agent_identity::current();
                let by_brain = resolve_handoff_actor(
                    args,
                    "from_brain",
                    current_ident.as_ref(),
                    |id| &id.agent_id,
                    "mcp-brain",
                );
                let cid = arg_str(args, "checkpoint_id");
                let target_model = arg_str(args, "base_model_id");
                let explicit_ws = arg_str_any(args, &["workspace_root", "workspace"]);
                let effective_ws = if cid.map(str::trim).is_some_and(|s| !s.is_empty()) {
                    explicit_ws.and_then(ContinuityManager::resolve_workspace_root)
                } else {
                    explicit_ws
                        .and_then(ContinuityManager::resolve_workspace_root)
                        .or_else(ContinuityManager::default_workspace_root)
                };
                let outcome = ContinuityManager::resume_for_brain_in_workspace(
                    &self.storage,
                    &by_brain,
                    cid,
                    target_model,
                    effective_ws.as_deref(),
                )?;
                if let Some(ref o) = outcome {
                    pretty_json(&json!({
                        "resumed": true,
                        "checkpoint": &o.checkpoint,
                        "attach_mode": &o.attach_mode,
                        "reason": &o.reason,
                        "brief_snippet": &o.brief_snippet,
                    }))
                } else {
                    let miss = ContinuityManager::build_resume_miss_payload(
                        &self.storage,
                        cid,
                        effective_ws.as_deref(),
                    )?;
                    pretty_json(&miss)
                }
            }
            "heal" => pretty_json(&HomeostasisVitalsEngine::run_l1_autonomic_heal(
                &self.storage,
            )?),
            "locks" => super::handle_body_state_locks(&self.storage, args),
            "peers" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let client = crate::mesh::MeshClient::new(&cfg.mesh, cfg.web.auth_token.clone());
                let peers = client.query_peer_body_manifests();
                pretty_json(&json!({
                    "configured_peers": client.peers(),
                    "results": peers,
                }))
            }
            "memory_trust_update" => {
                let memory_id = arg_str_trimmed(args, "memory_id").unwrap_or("");
                let trust_level = arg_str_trimmed(args, "trust_level").unwrap_or("");
                if memory_id.is_empty() || trust_level.is_empty() {
                    bail!("action=memory_trust_update 必须提供 memory_id 与 trust_level");
                }
                let contradiction_refs = args
                    .get("contradiction_refs")
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect::<Vec<_>>()
                    });
                let manager = crate::memory::MemoryManager::new(self.storage.clone());
                let updated =
                    manager.update_trust(memory_id, trust_level, contradiction_refs.clone())?;
                crate::audit::AuditLogger::record_best_effort(
                    &self.storage,
                    crate::audit::AuditEventInput::in_agent("mcp", "state", "memory_trust_update")
                        .with_target("memory_id", memory_id)
                        .with_outcome("success")
                        .with_delta(json!({
                            "memory_id": memory_id,
                            "trust_level": updated.trust_level,
                            "contradiction_refs": updated.contradiction_refs,
                        })),
                );
                pretty_json(&json!({ "updated": true, "memory": updated }))
            }
            "memory_quarantine" => {
                let limit = arg_usize(args, "limit", 50);
                let query = arg_str(args, "query");
                let manager = crate::memory::MemoryManager::new(self.storage.clone());
                let items = manager.list_quarantined(limit, query)?;
                pretty_json(&json!({ "count": items.len(), "items": items }))
            }
            "memory_demote" => {
                let Some(memory_id) = arg_str_trimmed(args, "memory_id") else {
                    bail!("action=memory_demote 必须提供 memory_id");
                };
                let reason = arg_str(args, "reason").unwrap_or("mcp_demote");
                let hard = arg_bool(args, "hard", false);
                let res = crate::memory::MemoryDemoteEngine::demote_memory(
                    &self.storage,
                    memory_id,
                    reason,
                    hard,
                    "mcp",
                )?;
                pretty_json(&json!({
                    "demoted": true,
                    "circuit_broken": res.circuit_broken,
                    "memory": res.memory,
                }))
            }
            "memory_restore" => {
                let Some(memory_id) = arg_str_trimmed(args, "memory_id") else {
                    bail!("action=memory_restore 必须提供 memory_id");
                };
                let trust_level = arg_str(args, "trust_level");
                let mut restored = crate::memory::MemoryDemoteEngine::restore_memory(
                    &self.storage,
                    memory_id,
                    trust_level,
                    "mcp",
                )?;
                restored.embedding.clear();
                pretty_json(&json!({ "restored": true, "memory": restored }))
            }
            "memory_demoted" => {
                let limit = arg_usize(args, "limit", 50);
                let items = crate::memory::MemoryDemoteEngine::list_demoted(&self.storage, limit)?;
                pretty_json(&json!({ "count": items.len(), "items": items }))
            }
            "audit_pending_intents" => {
                let limit = arg_usize(args, "limit", 50);
                let pending = crate::storage::canonical::pending_audit_intents(
                    self.storage.provider().as_ref(),
                    limit,
                )?;
                pretty_json(&json!({ "count": pending.len(), "intents": pending }))
            }
            "runtime_mode" | "runtime_status" => {
                let mode_arg = arg_str(args, "mode");
                let primary_arg = arg_str(args, "shadow_primary");
                let profile_arg = arg_str(args, "mcp_profile");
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
                        obj.insert(
                            "config_path".to_string(),
                            json!(cfg_path.to_string_lossy()),
                        );
                    }
                    pretty_json(&payload)
                } else {
                    let cur = crate::config::Config::load_effective_or_default();
                    pretty_json(&crate::body::ShadowAbEngine::build_runtime_status(&cur))
                }
            }
            "ab_report" => {
                let cur = crate::config::Config::load_effective_or_default();
                let window = arg_str(args, "window").unwrap_or("7d");
                let limit = arg_usize(args, "limit", 200);
                pretty_json(&crate::body::ShadowAbEngine::build_ab_report(
                    &self.storage,
                    &cur,
                    window,
                    limit,
                )?)
            }
            "ab_compare" => {
                let query = arg_str_trimmed(args, "query")
                    .ok_or_else(|| anyhow::anyhow!("action=ab_compare 必须提供 query"))?;
                let limit = arg_usize(args, "limit", 10);
                let cur = crate::config::Config::load_effective_or_default();
                let opts = crate::body::AbCompareOptions {
                    scope_path: arg_str(args, "scope_path").map(str::to_string),
                    hybrid: arg_bool(args, "hybrid", true),
                    fuzzy: arg_bool(args, "fuzzy", true),
                    use_fuzzy_index: arg_bool(
                        args,
                        "use_fuzzy_index",
                        cur.knowledge_graph.db_fuzzy_index,
                    ),
                    auto_heal: arg_bool(args, "auto_heal", false),
                    ..Default::default()
                };
                pretty_json(&crate::body::ShadowAbEngine::compare_asset_search_detailed(
                    &self.storage,
                    &cur,
                    query,
                    limit,
                    &opts,
                    "mcp-ab",
                )?)
            }
            "perf_snapshot" => {
                let snap = crate::body::BodyPerfEngine::capture_snapshot(
                    &self.storage,
                    arg_str(args, "label"),
                    arg_bool(args, "set_baseline", false),
                )?;
                pretty_json(&snap)
            }
            "perf_report" | "perf_awr" => {
                if let Some(rid) = arg_str_trimmed(args, "report_id") {
                    let rep = crate::body::BodyPerfEngine::load_perf_report(
                        self.storage.provider().as_ref(),
                        rid,
                    )
                    .ok_or_else(|| anyhow::anyhow!("未找到历史性能体检报告: {}", rid))?;
                    return pretty_json(&rep);
                }
                let rep = crate::body::BodyPerfEngine::generate_perf_report(
                    &self.storage,
                    arg_str_trimmed(args, "snap_a"),
                    arg_str_trimmed(args, "snap_b"),
                    arg_bool(args, "vs_baseline", true),
                )?;
                pretty_json(&rep)
            }
            "perf_snapshots" => {
                let (snapshots, baseline) =
                    crate::body::BodyPerfEngine::list_snapshots_meta(self.storage.provider().as_ref());
                pretty_json(&json!({
                    "baseline": baseline,
                    "snapshots": snapshots,
                    "count": snapshots.len(),
                }))
            }
            "perf_reports" => {
                let reports = crate::body::BodyPerfEngine::list_perf_reports_meta(
                    self.storage.provider().as_ref(),
                );
                pretty_json(&json!({ "reports": reports, "count": reports.len() }))
            }
            "perf_delete" | "delete_snapshot" | "delete_perf_report" | "delete_awr_report" => {
                let default_kind = match action {
                    "delete_snapshot" => "snapshot",
                    "delete_perf_report" | "delete_awr_report" => "report",
                    _ => "auto",
                };
                let kind = arg_str_any(args, &["target_kind", "kind"]).unwrap_or(default_kind);
                let target_id =
                    arg_str_any(args, &["target_id", "id", "report_id", "snapshot_id"])
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "perf_delete 需要提供 target_id (或 report_id / snapshot_id)"
                            )
                        })?;
                pretty_json(&crate::body::BodyPerfEngine::delete_perf_artifact(
                    &self.storage,
                    kind,
                    target_id,
                )?)
            }
            "perf_tune" => pretty_json(&crate::body::BodyPerfEngine::run_l1_auto_tune(
                &self.storage,
            )?),
            "metrics" => {
                let fmt = arg_str(args, "format").unwrap_or("prometheus");
                if fmt.eq_ignore_ascii_case("json") {
                    pretty_json(&crate::body::flagship_metrics_json_value(
                        self.storage.provider().as_ref(),
                        0.0,
                    ))
                } else {
                    let text = crate::body::render_flagship_prometheus_metrics(
                        self.storage.provider().as_ref(),
                        0.0,
                    );
                    pretty_json(&json!({
                        "format": "prometheus",
                        "content_type": "text/plain; version=0.0.4; charset=utf-8",
                        "metrics_text": text,
                    }))
                }
            }
            // Phase 87: Active Session Live View
            "sessions" => {
                let ttl_secs = arg_u64(args, "ttl_secs", 60);
                let limit = arg_usize(args, "limit", 50);
                let sessions = crate::web::sessions::build_active_sessions(
                    self.storage.provider().as_ref(),
                    ttl_secs,
                    limit,
                );
                pretty_json(&json!({
                    "active_sessions": sessions,
                    "count": sessions.len(),
                    "ttl_secs": ttl_secs,
                }))
            }
            "tool_stats" | "statements" => {
                let report = crate::web::sessions::build_statements_report(
                    self.storage.provider().as_ref(),
                    arg_u64(args, "window_secs", 3600),
                    arg_usize(args, "top_n", 10),
                    arg_usize(args, "buckets", 8),
                    arg_str(args, "sort_by").unwrap_or("p95"),
                );
                pretty_json(&report)
            }
            // Phase 89: 会话维度 Top-N 排行 + 实时洞察 + 健康分
            "dashboard" => {
                let report = crate::web::session_insights::build_session_dashboard(
                    self.storage.provider().as_ref(),
                    arg_u64(args, "ttl_secs", 60),
                    arg_usize(args, "limit", 50),
                    arg_usize(args, "top_n", 5),
                );
                pretty_json(&report)
            }
            "asset_segments" => {
                let path = arg_str_any_trimmed(args, &["path", "target"])
                    .ok_or_else(|| anyhow::anyhow!("asset_segments 需要非空 path 参数"))?;
                let segments = self.storage.list_asset_segments(path, arg_usize(args, "limit", 50))?;
                pretty_json(&json!({
                    "path": path,
                    "count": segments.len(),
                    "segments": segments,
                }))
            }
            "skill_audit" => {
                let vault_root = resolve_vault_root(args);
                let native_dirs = crate::ecosystem::skill_vault::default_native_skill_dirs();
                pretty_json(&crate::ecosystem::skill_vault::audit_context_leak(
                    &native_dirs,
                    &vault_root,
                )?)
            }
            "skill_vault_park" => {
                let skill = arg_str_any(args, &["skill_name", "path", "target"])
                    .ok_or_else(|| anyhow::anyhow!("skill_vault_park 需要 skill_name 或 path"))?;
                let vault_root = resolve_vault_root(args);
                let native_dirs = crate::ecosystem::skill_vault::default_native_skill_dirs();
                pretty_json(&crate::ecosystem::skill_vault::park_skill(
                    skill,
                    &native_dirs,
                    &vault_root,
                )?)
            }
            "skill_vault_restore" => {
                let skill = arg_str_any(args, &["skill_name", "target"])
                    .ok_or_else(|| anyhow::anyhow!("skill_vault_restore 需要 skill_name"))?;
                let vault_root = resolve_vault_root(args);
                pretty_json(&crate::ecosystem::skill_vault::restore_skill(
                    skill,
                    &vault_root,
                )?)
            }
            "skill_wake" => {
                let skill = arg_str_any(args, &["skill_name", "target"])
                    .ok_or_else(|| anyhow::anyhow!("skill_wake 需要 skill_name"))?;
                let mode_raw = arg_str_any(args, &["wake_mode", "mode"]).unwrap_or("inject");
                let mode = crate::ecosystem::skill_vault::WakeMode::parse_str(mode_raw)?;
                let target_dir = arg_str(args, "target_dir").map(PathBuf::from);
                let ttl_secs = args
                    .get("ttl_secs")
                    .or_else(|| args.get("ttl_seconds"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(crate::ecosystem::skill_vault::DEFAULT_STAGE_TTL_SECS);
                let vault_root = resolve_vault_root(args);
                let wake_dir = crate::ecosystem::skill_vault::default_wake_dir();
                pretty_json(&crate::ecosystem::skill_vault::wake_skill(
                    skill,
                    mode,
                    arg_str(args, "conv_id"),
                    arg_str(args, "session_id"),
                    target_dir.as_deref(),
                    ttl_secs,
                    &vault_root,
                    &wake_dir,
                )?)
            }
            "skill_unstage" => {
                let skill = arg_str_any(args, &["skill_name", "target"]).unwrap_or("all");
                let vault_root = resolve_vault_root(args);
                pretty_json(&crate::ecosystem::skill_vault::unstage_skill(
                    skill,
                    &vault_root,
                )?)
            }
            "artifacts_sync"
            | "artifacts_collisions"
            | "artifact_check_create"
            | "artifact_promote_canonical" => {
                crate::ecosystem::governance::dispatch_body_state_artifact_action(
                    &self.storage,
                    action,
                    args,
                )
            }
            "session_resources" | "session_register_resource" | "session_reclaim" => {
                crate::session::ephemeral_ledger::dispatch_body_state_ephemeral_action(action, args)
            }
            "anti_entropy_report" | "anti_entropy_repair" => {
                crate::feedback::anti_entropy_ops::dispatch_body_state_anti_entropy_action(
                    &self.storage,
                    action,
                    args,
                )
            }
            "evolution_obs" | "evolution_snapshot" => {
                crate::feedback::product_evolution_ops::dispatch_body_state_evolution_action(
                    &self.storage,
                    action,
                    args,
                )
            }
            "fact_asset_upsert"
            | "fact_segment_upsert"
            | "fact_segment_delete"
            | "fact_node_upsert"
            | "fact_node_delete"
            | "fact_nodes_list"
            | "fact_edge_upsert"
            | "fact_edge_delete"
            | "fact_edge_feedback"
            | "fact_edges_list" => {
                crate::fact::manual_entry::dispatch_body_state_fact_manual_action(
                    &self.storage,
                    action,
                    args,
                )
            }
            "memory_conflicts" | "memory_override" => {
                crate::memory::override_engine::dispatch_body_state_memory_override_action(
                    &self.storage,
                    action,
                    args,
                )
            }
            "memory_detail"
            | "memory_quality"
            | "memory_boost"
            | "memory_downweight"
            | "memory_govern" => {
                super::memory_gov_handlers::dispatch_body_state_memory_governance(
                    &self.storage,
                    action,
                    args,
                )
            }
            "sovereign_ledger" => {
                crate::hooks::dispatch_body_state_sovereign_ledger(&self.storage, args)
            }
            "undo_list" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let res = crate::hooks::undo_checkpoint::list_snapshots(
                    &cfg,
                    arg_str(args, "session_id"),
                    arg_str_any(args, &["path", "target"]),
                    arg_usize(args, "limit", 20),
                )?;
                pretty_json(&res)
            }
            "undo_rollback" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let dry_run = arg_bool(args, "dry_run", true);
                let res = if let Some(group_id) = arg_str_trimmed(args, "group_id") {
                    crate::hooks::undo_checkpoint::rollback_group(&cfg, group_id, dry_run)?
                } else if let Some(snapshot_id) =
                    arg_str_any_trimmed(args, &["snapshot_id", "target_id", "checkpoint_id", "target"])
                {
                    crate::hooks::undo_checkpoint::rollback_snapshot(&cfg, snapshot_id, dry_run)?
                } else {
                    bail!("action=undo_rollback 必须提供 snapshot_id 或 group_id");
                };
                pretty_json(&res)
            }
            "preflight_edit" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let Some(path) = arg_str_any_trimmed(args, &["path", "target"]) else {
                    bail!("action=preflight_edit 必须提供 path（或别名 target）");
                };
                let cwd = std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string());
                let res = crate::hooks::preflight_edit::run_preflight_edit(
                    &cfg,
                    &self.storage,
                    path,
                    cwd.as_deref(),
                    arg_str(args, "session_id"),
                    arg_usize(args, "limit", 2),
                )?;
                pretty_json(&res)
            }
            "taint_status" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let res = crate::hooks::session_taint::inspect_taint_status(
                    &cfg,
                    arg_str(args, "session_id"),
                )?;
                pretty_json(&res)
            }
            "taint_clear" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let Some(session_id) = arg_str_any_trimmed(args, &["session_id", "target"]) else {
                    bail!("action=taint_clear 必须提供 session_id");
                };
                let res = crate::hooks::session_taint::clear_session_taint(&cfg, session_id)?;
                pretty_json(&res)
            }
            "task_claim" => {
                let Some(task_id) = arg_str_any_trimmed(args, &["task_id", "target"]) else {
                    bail!("action=task_claim 必须提供 task_id");
                };
                let Some(agent_id) = arg_str_any_trimmed(args, &["agent_id", "holder_agent"]) else {
                    bail!("action=task_claim 必须提供 agent_id");
                };
                let token = arg_u64(args, "fencing_token", 1);
                let reg = crate::coordination::task_claim::AtomicTaskClaimRegistry::open_persistent(
                    std::sync::Arc::new(self.storage.clone()),
                )?;
                let claim = reg.claim(task_id, agent_id, token)?;
                pretty_json(&claim)
            }
            "task_release" => {
                let Some(task_id) = arg_str_any_trimmed(args, &["task_id", "target"]) else {
                    bail!("action=task_release 必须提供 task_id");
                };
                let Some(agent_id) = arg_str_any_trimmed(args, &["agent_id", "holder_agent"]) else {
                    bail!("action=task_release 必须提供 agent_id");
                };
                let token = arg_u64(args, "fencing_token", 1);
                let reg = crate::coordination::task_claim::AtomicTaskClaimRegistry::open_persistent(
                    std::sync::Arc::new(self.storage.clone()),
                )?;
                let released = reg.release(task_id, agent_id, token)?;
                pretty_json(&released)
            }
            "task_list" => {
                let reg = crate::coordination::task_claim::AtomicTaskClaimRegistry::open_persistent(
                    std::sync::Arc::new(self.storage.clone()),
                )?;
                let active = reg.list_active();
                pretty_json(&json!({ "count": active.len(), "tasks": active }))
            }
            "feature_scorecard" => {
                let window = arg_str_trimmed(args, "window").unwrap_or("7d");
                let history = arg_usize(args, "history", 10).clamp(1, 100);
                let report =
                    crate::feedback::product_evolution::ProductEvolutionEngine::evaluate(
                        &self.storage,
                        window,
                        history,
                    );
                pretty_json(&json!({
                    "window": report.window,
                    "generated_at": report.generated_at,
                    "verdict_counts": crate::feedback::feature_scorecard::FeatureVerdictCounts::from_scorecards(&report.feature_scorecards),
                    "feature_scorecards": report.feature_scorecards,
                    "failure_taxonomy_summary": report.failure_taxonomy_summary,
                    "slow_drift_alerts": report.slow_drift_alerts,
                }))
            }
            "work_receipt_generate" => {
                let session_id = arg_str_trimmed(args, "session_id").unwrap_or("mcp-session").to_string();
                let ticket_ref = arg_str_trimmed(args, "ticket_ref").map(str::to_string);
                let agent_id = arg_str_any_trimmed(args, &["agent_id", "holder_agent"]).map(str::to_string);
                let modified_files = args
                    .get("modified_files")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let receipt = crate::body::work_receipt::generate_work_receipt(
                    &self.storage,
                    &crate::body::work_receipt::GenerateWorkReceiptInput {
                        session_id,
                        ticket_ref,
                        agent_id,
                        modified_files,
                        brain_client: Some("mcp".to_string()),
                        generated_at: None,
                    },
                )?;
                pretty_json(&receipt)
            }
            "work_receipt_verify" => {
                let Some(receipt_id) = arg_str_any_trimmed(args, &["receipt_id", "target_id", "target"]) else {
                    bail!("action=work_receipt_verify 必须提供 receipt_id");
                };
                let res = crate::body::work_receipt::verify_work_receipt(&self.storage, receipt_id)?;
                pretty_json(&res)
            }
            "work_receipt_list" => {
                let limit = arg_usize(args, "limit", 20).clamp(1, 200);
                let receipts = crate::body::work_receipt::list_work_receipts(&self.storage, limit);
                pretty_json(&json!({ "count": receipts.len(), "receipts": receipts }))
            }
            "idempotency_list" => {
                let limit = arg_usize(args, "limit", 20).clamp(1, 200);
                let records = crate::hooks::idempotency_guard::list_recent_records(&self.storage, limit);
                pretty_json(&json!({ "count": records.len(), "records": records }))
            }
            "task_renew" => {
                let Some(task_id) = arg_str_any_trimmed(args, &["task_id", "target"]) else {
                    bail!("action=task_renew 必须提供 task_id");
                };
                let Some(agent_id) = arg_str_any_trimmed(args, &["agent_id", "holder_agent"]) else {
                    bail!("action=task_renew 必须提供 agent_id");
                };
                let token = arg_u64(args, "fencing_token", 1);
                let ttl_secs = arg_u64(args, "ttl_secs", 300);
                let reg = crate::coordination::task_claim::AtomicTaskClaimRegistry::open_persistent(
                    std::sync::Arc::new(self.storage.clone()),
                )?;
                let claim = reg.renew_with_ttl(task_id, agent_id, token, ttl_secs)?;
                pretty_json(&claim)
            }
            "task_delegate" => {
                let Some(parent_agent) = arg_str_any_trimmed(args, &["agent_id", "holder_agent"]) else {
                    bail!("action=task_delegate 必须提供 agent_id (parent_agent)");
                };
                let Some(child_agent) = arg_str_trimmed(args, "child_agent") else {
                    bail!("action=task_delegate 必须提供 child_agent");
                };
                let allowed_tools = args
                    .get("allowed_tools")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let allowed_paths = args
                    .get("allowed_paths")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let contract = crate::coordination::delegation::issue_delegation(
                    &self.storage,
                    &crate::coordination::delegation::DelegationIssueRequest {
                        parent_contract_id: arg_str_trimmed(args, "parent_contract_id").map(str::to_string),
                        parent_agent: parent_agent.to_string(),
                        child_agent: child_agent.to_string(),
                        allowed_tools,
                        allowed_paths,
                        acceptance_criteria: arg_str_trimmed(args, "acceptance_criteria").unwrap_or("").to_string(),
                        ttl_secs: arg_u64(args, "ttl_secs", 300),
                    },
                    "mcp",
                )?;
                pretty_json(&contract)
            }
            "approval_request" => {
                let explicit_action = arg_str_any_trimmed(
                    args,
                    &["check_action", "request_action", "approval_action", "name"],
                );
                let (target_action, target_ref) = if let Some(act) = explicit_action {
                    (act, arg_str_any_trimmed(args, &["target", "ticket_ref"]))
                } else if let Some(legacy_act) = arg_str_trimmed(args, "target") {
                    (legacy_act, arg_str_trimmed(args, "ticket_ref"))
                } else {
                    bail!("action=approval_request 必须提供 check_action (或兼容字段 target) 作为待审批动作名");
                };
                let requested_by = arg_str_any_trimmed(args, &["requested_by", "agent_id"]).unwrap_or("mcp-agent");
                let req = crate::body::approval::request_approval(
                    self.storage.provider().as_ref(),
                    &crate::body::approval::ApprovalQueueInput {
                        action: target_action.to_string(),
                        target: target_ref.map(str::to_string),
                        requested_by: requested_by.to_string(),
                        reason: arg_str_trimmed(args, "reason").unwrap_or("").to_string(),
                        payload_sha256: arg_str_trimmed(args, "payload_sha256").map(str::to_string),
                        ttl_secs: arg_u64(args, "ttl_secs", 300) as i64,
                    },
                )?;
                pretty_json(&req)
            }
            "approval_pending" => {
                let items = crate::body::approval::list_pending_approvals(self.storage.provider().as_ref());
                pretty_json(&json!({ "count": items.len(), "requests": items }))
            }
            "approval_decide" => {
                let Some(request_id) = arg_str_any_trimmed(args, &["request_id", "target"]) else {
                    bail!("action=approval_decide 必须提供 request_id");
                };
                let decision_raw = arg_str_trimmed(args, "decision").unwrap_or("approved");
                let decision = match decision_raw.to_ascii_lowercase().as_str() {
                    "approved" | "approve" => crate::body::approval::ApprovalRequestStatus::Approved,
                    "rejected" | "reject" => crate::body::approval::ApprovalRequestStatus::Rejected,
                    "revoked" | "revoke" => crate::body::approval::ApprovalRequestStatus::Revoked,
                    other => bail!("无效审批裁决: {other}"),
                };
                if decision == crate::body::approval::ApprovalRequestStatus::Approved {
                    bail!(
                        "职责分离(SoD)阻断: MCP 工具面属于 Agent 执行信道，禁止通过 MCP 直接放行 HITL 审批 (decision=approved)。请由人类审批人通过受控 CLI (`agent-body body approval-decide`) 或鉴权 Web 控制台 (`POST /api/v1/body/approvals/decide`) 裁决；MCP 仅允许查询或撤回/拒绝 (`revoked`/`rejected`)。"
                    );
                }
                let decided_by = arg_str_trimmed(args, "decided_by").unwrap_or("mcp-agent");
                let req = crate::body::approval::decide_approval(
                    self.storage.provider().as_ref(),
                    request_id,
                    decision,
                    decided_by,
                    arg_str_any_trimmed(args, &["note", "reason"]),
                )?;
                pretty_json(&req)
            }
            "saga_list" => {
                let sagas = crate::ecosystem::saga_lifecycle::list_sagas(
                    &self.storage,
                    arg_str_trimmed(args, "session_id"),
                );
                pretty_json(&json!({ "count": sagas.len(), "sagas": sagas }))
            }
            "saga_compensate" => {
                let Some(saga_id) = arg_str_any_trimmed(args, &["saga_id", "target"]) else {
                    bail!("action=saga_compensate 必须提供 saga_id");
                };
                let res = crate::ecosystem::saga_lifecycle::execute_registered_saga_compensation(
                    &self.storage,
                    saga_id,
                    "mcp",
                )?;
                pretty_json(&res)
            }
            "change_window_status" => {
                let cfg = crate::config::Config::load_effective_or_default();
                let custom: Vec<String> = args
                    .get("freeze_windows")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let specs = if custom.is_empty() {
                    &cfg.runtime.change_freeze_windows
                } else {
                    &custom
                };
                let parsed = crate::hooks::change_window::parse_freeze_windows(specs);
                let decision = crate::hooks::change_window::evaluate_change_window_at(
                    &parsed,
                    chrono::Utc::now(),
                );
                pretty_json(&json!({
                    "configured_windows": specs,
                    "parsed_count": parsed.len(),
                    "decision": decision,
                }))
            }
            other => {
                if let Some(res) = super::awaken_handlers::dispatch_awaken_action(
                    &self.storage,
                    other,
                    args,
                ) {
                    res
                } else if let Some(res) = super::workforce_handlers::dispatch_workforce_action(
                    &self.storage,
                    other,
                    args,
                ) {
                    res
                } else {
                    bail!("未知 body_state action: {}", other)
                }
            }
        }
    }
}
