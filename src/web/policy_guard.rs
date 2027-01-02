//! HTTP state-changing classification and PDP policy enforcement for WebServer.

use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

fn is_truthy_query(req: &HttpRequest, key: &str) -> bool {
    req.query_params
        .get(key)
        .map(|v| {
            let t = v.trim().to_ascii_lowercase();
            matches!(t.as_str(), "true" | "1" | "yes")
        })
        .unwrap_or(false)
}

/// 判断 HTTP 请求是否会产生状态变更（需要 Bearer Token 与 JSON Content-Type 保护）。
pub(crate) fn is_state_changing_request(req: &HttpRequest) -> bool {
    matches!(req.method, Method::Post | Method::Put | Method::Delete)
        || req.path == "/api/v1/env/gc"
        || (req.path == "/api/v1/links/mermaid" && is_truthy_query(req, "discover_semantic"))
        || (req.method == Method::Get
            && req.path == "/api/v1/ecosystem/artifacts"
            && is_truthy_query(req, "sync"))
}

/// 提取路径段（仅匹配单段非空 ID），避免误匹配其他路由。
fn extract_single_segment<'a>(path: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(prefix)?.strip_suffix(suffix)?;
    if !rest.is_empty() && !rest.contains('/') {
        Some(rest)
    } else {
        None
    }
}

/// 统一执行 HTTP 路由级 PDP 策略评估（含 L3 禁区拦截与 L2 一次性审批令牌校验）。
pub(crate) fn enforce_http_policy(
    req: &HttpRequest,
    storage: &dyn crate::storage::spi::StorageProvider,
) -> Option<HttpResponse> {
    let policy = crate::config::Config::load_effective_or_default().policy;
    enforce_http_policy_with_policy(req, storage, &policy)
}

/// 使用显式策略配置执行 HTTP 路由级 PDP 评估（便于单测与注入）。
pub(crate) fn enforce_http_policy_with_policy(
    req: &HttpRequest,
    storage: &dyn crate::storage::spi::StorageProvider,
    policy: &crate::body::PolicyConfig,
) -> Option<HttpResponse> {
    if req.method == Method::Get
        && req.path == "/api/v1/env/gc"
        && is_truthy_query(req, "apply")
    {
        let mut resp = HttpResponse::json(
            StatusCode::METHOD_NOT_ALLOWED,
            &serde_json::json!({
                "code": 405,
                "error": "Method Not Allowed",
                "message": "GET /api/v1/env/gc is strictly read-only; use POST /api/v1/env/gc to apply cleanup",
            }),
        );
        resp.headers.insert("Allow".to_string(), "POST".to_string());
        return Some(resp);
    }

    let body_json: Option<serde_json::Value> = if req.body.is_empty() {
        None
    } else {
        serde_json::from_slice(&req.body).ok()
    };
    let apply_in_query = is_truthy_query(req, "apply");
    let apply_in_body = body_json
        .as_ref()
        .and_then(|v| v.get("apply"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let dry_run_in_body = body_json
        .as_ref()
        .and_then(|v| v.get("dry_run"))
        .and_then(|v| v.as_bool());
    let dry_run_in_query = req
        .query_params
        .get("dry_run")
        .map(|v| v.trim().to_ascii_lowercase())
        .and_then(|s| match s.as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        });
    let apply_requested = apply_in_query || apply_in_body;
    let non_dry_run_requested =
        apply_requested || dry_run_in_body == Some(false) || dry_run_in_query == Some(false);

    // 优先返回任一候选键中命中的 L3 禁区目标，防止多字段影子覆盖绕过
    let pick_str = |keys: &[&str]| -> Option<String> {
        let lookup = |key: &str| -> Option<String> {
            if let Some(s) = body_json
                .as_ref()
                .and_then(|v| v.get(key))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(s.to_string());
            }
            req.query_params
                .get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        for key in keys {
            if let Some(val) = lookup(key) {
                if crate::body::AutonomyEnvelope::is_forbidden_target(&val).is_some() {
                    return Some(val);
                }
            }
        }
        for key in keys {
            if let Some(val) = lookup(key) {
                return Some(val);
            }
        }
        None
    };

    let mut actions: Vec<(&'static str, Option<String>)> = Vec::new();
    match (req.method.clone(), req.path.as_str()) {
        (Method::Post, "/api/v1/assets/register") => {
            actions.push(("asset_register", pick_str(&["path", "file_path", "target"])));
        }
        (Method::Post, "/api/v1/assets/scan") => {
            actions.push(("asset_scan", pick_str(&["path", "file_path", "target"])));
        }
        (Method::Post, "/api/v1/session/close") => {
            let clean_temp = body_json
                .as_ref()
                .and_then(|v| v.get("clean_temp"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let dry_run = body_json
                .as_ref()
                .and_then(|v| v.get("dry_run"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if clean_temp && !dry_run {
                actions.push((
                    "session_close_clean",
                    pick_str(&["path", "target", "session_id"]),
                ));
            }
        }
        (Method::Post, "/api/v1/body/issues/mark") => {
            actions.push(("issue_mark", pick_str(&["fingerprint", "target"])));
        }
        (Method::Post, "/api/v1/body/issues/submit") => {
            let confirm = body_json
                .as_ref()
                .and_then(|v| v.get("confirm"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let act = if confirm {
                "issue_submit_confirm"
            } else {
                "issue_submit_preview"
            };
            actions.push((act, pick_str(&["fingerprint", "target"])));
        }
        (Method::Post, "/api/v1/body/heal") => {
            actions.push(("homeostasis_heal", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/body/awaken/pulse") => {
            actions.push(("awaken_pulse", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/body/awaken/run") => {
            actions.push(("awaken_run", pick_str(&["driver_id", "impulse_id", "target"])));
        }
        (Method::Post, "/api/v1/body/awaken/settle") => {
            actions.push(("awaken_settle", pick_str(&["impulse_id", "driver_id", "target"])));
        }
        (Method::Post, "/api/v1/body/handoff") => {
            actions.push(("handoff_save", pick_str(&["target", "path", "from_brain"])));
        }
        (Method::Post, "/api/v1/body/resume") => {
            actions.push((
                "handoff_resume",
                pick_str(&["capsule_id", "handoff_id", "checkpoint_id", "id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/body/perf/snapshot") => {
            actions.push(("perf_snapshot", pick_str(&["label", "target", "path"])));
        }
        (Method::Post, "/api/v1/body/perf/report") => {
            actions.push(("perf_report", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/body/perf/awr") => {
            actions.push(("perf_awr", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/body/perf/tune") => {
            actions.push(("perf_tune", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/body/evolution/snapshot") => {
            actions.push(("evolution_snapshot", pick_str(&["window", "target", "path"])));
        }
        (Method::Post, "/api/v1/body/evolution/collect") => {
            actions.push(("evolution_collect_update", pick_str(&["mode", "target"])));
        }
        (Method::Post, "/api/v1/body/evolution/export") => {
            actions.push(("evolution_export", pick_str(&["out_dir", "window", "target"])));
        }
        (Method::Post, "/api/v1/body/ab-compare") => {
            actions.push(("ab_compare", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/body/runtime-mode") => {
            actions.push((
                "runtime_mode_update",
                pick_str(&["mode", "mcp_profile", "target"]),
            ));
        }
        (Method::Post, "/api/v1/env/gc") if apply_requested => {
            actions.push(("env_gc", pick_str(&["tmp_dir", "path", "target"])));
        }
        (Method::Post, "/api/v1/links/repair") if apply_requested => {
            actions.push((
                "link_repair_apply",
                pick_str(&["path", "file_path", "target", "root"]),
            ));
        }
        (Method::Post | Method::Delete, "/api/v1/body/perf/delete") => {
            actions.push((
                "perf_delete",
                pick_str(&["target_id", "id", "report_id", "snapshot_id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/memories/audit") => {
            if let Some(rid) = pick_str(&["retire_id"]) {
                actions.push(("memory_retire", Some(rid)));
            }
            if let Some(aid) = pick_str(&["archive_id"]) {
                actions.push(("duplicate_memory_archive", Some(aid)));
            }
            if let Some(tk) = pick_str(&["tombstone_fact_key"]) {
                actions.push(("memory_tombstone", Some(tk)));
            }
            if let Some(sa) = pick_str(&["sleep_action"]) {
                if matches!(sa.to_ascii_lowercase().as_str(), "run" | "pause" | "resume") {
                    actions.push(("sleep_compaction", pick_str(&["target", "path"])));
                }
            }
            if let Some(fw) = pick_str(&["fast_weight_action"]) {
                match fw.to_ascii_lowercase().as_str() {
                    "compact" => {
                        actions.push(("fast_weight_compaction", pick_str(&["target", "path"])))
                    }
                    "unlearn" => {
                        actions.push(("selective_unlearn", pick_str(&["target", "path"])))
                    }
                    "rollback" => {
                        actions.push(("fast_weight_rollback", pick_str(&["target", "path"])))
                    }
                    _ => {}
                }
            }
        }
        (Method::Post, "/api/v1/ecosystem/artifacts/sync") => {
            actions.push(("artifacts_sync", None));
        }
        (Method::Get, "/api/v1/ecosystem/artifacts") if is_truthy_query(req, "sync") => {
            actions.push(("artifacts_sync", None));
        }
        (Method::Post, "/api/v1/links/mermaid")
            if is_truthy_query(req, "discover_semantic")
                || body_json
                    .as_ref()
                    .and_then(|v| v.get("discover_semantic"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false) =>
        {
            actions.push(("fact_edge_upsert", None));
        }
        (Method::Get, "/api/v1/links/mermaid") if is_truthy_query(req, "discover_semantic") => {
            actions.push(("fact_edge_upsert", None));
        }
        (Method::Post, "/api/v1/ecosystem/promote") => {
            actions.push((
                "artifact_promote_canonical",
                pick_str(&["artifact_id", "id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/feedback/anti-entropy/repair") if non_dry_run_requested => {
            actions.push(("anti_entropy_repair", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/hooks/read-ledger/cross-session/prune") => {
            actions.push(("cross_session_digest_prune", pick_str(&["path", "target"])));
        }
        (Method::Post, "/api/v1/memories/override") => {
            actions.push((
                "memory_override",
                pick_str(&["winner_id", "memory_id", "existing_id", "new_id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/memories/boost") => {
            actions.push(("memory_boost", pick_str(&["memory_id", "id", "target"])));
        }
        (Method::Post, "/api/v1/memories/downweight") => {
            actions.push(("memory_downweight", pick_str(&["memory_id", "id", "target"])));
        }
        (Method::Post, "/api/v1/memories/govern") => {
            let apply_requested = body_json
                .as_ref()
                .and_then(|v| v.get("apply"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || is_truthy_query(req, "apply");
            if apply_requested {
                actions.push(("memory_govern", pick_str(&["target", "memory_id", "id"])));
            }
        }
        (Method::Post, "/api/v1/facts/manual/asset") => {
            actions.push(("fact_asset_upsert", pick_str(&["path", "file_path", "target"])));
        }
        (Method::Post, "/api/v1/assets/segments") => {
            actions.push((
                "fact_segment_upsert",
                pick_str(&["asset_path", "path", "target"]),
            ));
        }
        (Method::Delete, "/api/v1/assets/segments") => {
            actions.push((
                "fact_segment_delete",
                pick_str(&["asset_path", "path", "segment_id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/facts/nodes") => {
            actions.push(("fact_node_upsert", pick_str(&["path", "id", "name", "target"])));
        }
        (Method::Delete, "/api/v1/facts/nodes") => {
            actions.push(("fact_node_delete", pick_str(&["node_id", "id", "target"])));
        }
        (Method::Post, "/api/v1/facts/edges") => {
            actions.push((
                "fact_edge_upsert",
                pick_str(&["source_id", "target_id", "target"]),
            ));
        }
        (Method::Delete, "/api/v1/facts/edges") => {
            actions.push((
                "fact_edge_delete",
                pick_str(&["source_id", "target_id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/facts/edges/feedback") => {
            actions.push((
                "fact_edge_feedback",
                pick_str(&[
                    "source_id",
                    "target_id",
                    "relation",
                    "pre_state",
                    "intervention",
                    "post_state",
                    "target",
                ]),
            ));
        }
        (Method::Post, "/api/v1/skills/vault/park") => {
            actions.push((
                "skill_vault_park",
                pick_str(&["skill_name", "skill", "name", "vault_root", "path", "target"]),
            ));
        }
        (Method::Post, "/api/v1/skills/vault/restore") => {
            actions.push((
                "skill_vault_restore",
                pick_str(&["skill_name", "skill", "name", "vault_root", "target"]),
            ));
        }
        (Method::Post, "/api/v1/skills/wake") => {
            actions.push((
                "skill_wake",
                pick_str(&["skill_name", "skill", "name", "vault_root", "target_dir", "target"]),
            ));
        }
        (Method::Post, "/api/v1/skills/unstage") => {
            actions.push((
                "skill_unstage",
                pick_str(&["skill_name", "skill", "name", "vault_root", "target_dir", "target"]),
            ));
        }
        (Method::Post, "/api/v1/memories/add") => {
            actions.push((
                "memory_add",
                pick_str(&["source_file", "path", "file_path", "fact_key", "target"]),
            ));
        }
        (Method::Post, "/api/v1/locks/acquire") => {
            actions.push(("lock_acquire", pick_str(&["resource_id", "path", "target"])));
        }
        (Method::Post, "/api/v1/locks/wait") => {
            actions.push(("lock_acquire", pick_str(&["resource_id", "path", "target"])));
        }
        (Method::Post, "/api/v1/locks/release") => {
            let force = body_json
                .as_ref()
                .and_then(|v| v.get("force"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            // force=true 留给 locks_api::handle_lock_release_with_policy 独占校验，避免双次消耗一次性 approval_token
            if !force {
                actions.push((
                    "lock_release",
                    pick_str(&["resource_id", "lock_id", "path", "target"]),
                ));
            }
        }
        (Method::Post, "/api/v1/mesh/locks/acquire") => {
            actions.push((
                "lock_acquire",
                pick_str(&["resource_id", "path", "target", "peer"]),
            ));
        }
        (Method::Post, "/api/v1/mesh/locks/renew") => {
            // 复用 src/body/policy.rs 中 `acquire | renew => lock_acquire` 的既有 PDP 动作分类
            actions.push((
                "lock_acquire",
                pick_str(&["resource_id", "lock_id", "path", "target", "peer"]),
            ));
        }
        (Method::Post, "/api/v1/mesh/locks/release") => {
            actions.push((
                "lock_release",
                pick_str(&["resource_id", "lock_id", "path", "target", "peer"]),
            ));
        }
        (Method::Post, "/api/v1/demo/run") => {
            actions.push(("demo_run", pick_str(&["scenario", "target", "path"])));
        }
        (Method::Post, "/api/v1/demo/reset") => {
            actions.push(("demo_reset", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/benchmark/run") => {
            actions.push((
                "benchmark_run",
                pick_str(&["scenario", "suite", "target", "path"]),
            ));
        }
        (Method::Post, "/api/v1/benchmark/reset") => {
            actions.push(("benchmark_reset", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/audit/evolve") => {
            actions.push(("audit_evolve", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/audit/export") => {
            actions.push(("audit_export", pick_str(&["path", "output", "out", "target"])));
        }
        (Method::Post, "/api/v1/analytics/export") => {
            actions.push((
                "analytics_export",
                pick_str(&["path", "output", "out", "target"]),
            ));
        }
        (Method::Post, "/api/v1/audit/outbox/flush") => {
            actions.push(("audit_outbox_flush", pick_str(&["target", "path"])));
        }
        (Method::Post, "/api/v1/policy/approve") => {
            actions.push(("policy_approve", pick_str(&["action", "target", "path"])));
        }
        (Method::Post, "/api/v1/feedback") => {
            actions.push((
                "feedback_mutate",
                pick_str(&["target", "id", "task_id", "path"]),
            ));
        }
        (Method::Post, "/api/v1/hooks/pre") => {
            // 不把 file_path 作为 envelope target，避免干扰 hooks/pre 对禁区路径的自身判定
            actions.push(("hook_pre", pick_str(&["target"])));
        }
        (Method::Post, "/api/v1/hooks/post") => {
            actions.push(("hook_post", pick_str(&["target"])));
        }
        (Method::Post, "/api/v1/placement/suggest") => {
            actions.push(("placement_suggest", pick_str(&["path", "file_path", "target"])));
        }
        (Method::Post, "/api/v1/ecosystem/check-create") => {
            actions.push(("artifact_check_create", pick_str(&["name", "path", "target"])));
        }
        (Method::Post, "/api/v1/body/employees") => {
            actions.push((
                "emp_register",
                pick_str(&["target", "path", "tenant", "role_family", "display_name"]),
            ));
        }
        (Method::Post, "/api/v1/body/employees/fleet/sweep") => {
            actions.push(("emp_report_sweep", pick_str(&["target", "path", "tenant"])));
        }
        (Method::Post, "/api/v1/scan-policies") => {
            actions.push((
                "scan_policy_upsert",
                pick_str(&["path_pattern", "id", "path", "target"]),
            ));
        }
        (Method::Delete, "/api/v1/scan-policies") => {
            actions.push((
                "scan_policy_delete",
                pick_str(&["path_pattern", "id", "path", "target"]),
            ));
        }
        (Method::Post, "/api/v1/body/roles") => {
            let tgt = pick_str(&["pack_dir", "target", "path"])
                .filter(|v| crate::body::AutonomyEnvelope::is_forbidden_target(v).is_some())
                .or_else(|| pick_str(&["role_id"]));
            actions.push(("role_init", tgt));
        }
        (Method::Post, path) => {
            if let Some(session_id) = extract_single_segment(path, "/api/v1/sessions/", "/reclaim")
            {
                // 仅非 dry_run（显式 apply=true 或 dry_run=false）触发 L2 拦截；
                // 矛盾参数 {"apply": true, "dry_run": true} 交给 handler 返回 400。
                let contradictory = apply_in_body && dry_run_in_body == Some(true);
                if non_dry_run_requested && !contradictory {
                    let tgt = pick_str(&["note_dir", "target"])
                        .or_else(|| Some(session_id.to_string()));
                    actions.push(("session_reclaim", tgt));
                }
            } else if extract_single_segment(path, "/api/v1/sessions/", "/resources").is_some() {
                actions.push(("session_register_resource", pick_str(&["path", "target"])));
            } else if let Some(mem_id) =
                extract_single_segment(path, "/api/v1/memories/", "/demote")
            {
                let decoded = urlencoding::decode(mem_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| mem_id.to_string());
                actions.push(("memory_demote", Some(decoded)));
            } else if let Some(role_id) =
                extract_single_segment(path, "/api/v1/body/roles/", "/switch")
            {
                let decoded = urlencoding::decode(role_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| role_id.to_string());
                actions.push(("role_switch", Some(decoded)));
            } else if let Some(role_id) =
                extract_single_segment(path, "/api/v1/body/roles/", "/recall-xray")
            {
                let decoded = urlencoding::decode(role_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| role_id.to_string());
                actions.push(("role_recall_xray", Some(decoded)));
            } else if let Some(role_id) =
                extract_single_segment(path, "/api/v1/body/roles/", "/graph")
            {
                let decoded = urlencoding::decode(role_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| role_id.to_string());
                actions.push(("role_graph_curate", Some(decoded)));
            } else if let Some((action, role_id)) = [
                ("/assets", "role_asset_upsert"),
                ("/ingest", "role_ingest"),
                ("/exam", "role_exam"),
                ("/promote", "role_promote"),
                ("/revoke-blueprint", "role_blueprint_revoke"),
                ("/diff", "role_diff"),
                ("/gap-promote", "role_gap_promote"),
                ("/export", "role_export"),
                ("/clone", "role_clone"),
                ("/exam-cases", "role_exam_case_upsert"),
            ]
            .into_iter()
            .find_map(|(suffix, act)| {
                extract_single_segment(path, "/api/v1/body/roles/", suffix)
                    .map(|seg| (act, seg))
            }) {
                let decoded = urlencoding::decode(role_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| role_id.to_string());
                let tgt = pick_str(&["pack_dir", "target_dir", "template_dir", "out_dir", "target", "path"])
                    .filter(|v| crate::body::AutonomyEnvelope::is_forbidden_target(v).is_some())
                    .or(Some(decoded));
                actions.push((action, tgt));
            } else if let Some(plugin_id) =
                extract_single_segment(path, "/api/v1/body/fde-plugins/", "/run")
            {
                let decoded = urlencoding::decode(plugin_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| plugin_id.to_string());
                let tgt = pick_str(&["plugins_dir", "apply_pack_dir", "target", "path"])
                    .filter(|v| crate::body::AutonomyEnvelope::is_forbidden_target(v).is_some())
                    .or(Some(decoded));
                actions.push(("role_plugin_run", tgt));
            } else if let Some((action, emp_id)) = [
                ("/bind-brain", "emp_bind_brain"),
                ("/switch-role", "emp_switch_role"),
                ("/lifecycle", "emp_lifecycle"),
                ("/bind-alias", "emp_bind_alias"),
                ("/okr/checkin", "emp_okr_checkin"),
                ("/okr", "emp_okr_set"),
                ("/hitl-propose", "emp_hitl_propose"),
                ("/reports", "emp_report_generate"),
                ("/shadow/graduate", "emp_shadow_graduate"),
                ("/shadow", "emp_shadow_record"),
                ("/leases/revoke", "emp_lease_revoke"),
                ("/leases", "emp_lease_grant"),
                ("/shift/dispatch", "emp_shift_dispatch"),
                ("/shift/complete", "emp_shift_complete"),
                ("/reviews/self", "emp_review_self"),
                ("/reviews/peer", "emp_review_peer"),
                ("/reviews/manager", "emp_review_manager"),
                ("/reviews", "emp_review_open"),
                ("/self-retro", "emp_retro_commit"),
                ("/pip/close", "emp_lifecycle"),
                ("/pip", "emp_lifecycle"),
            ]
            .into_iter()
            .find_map(|(suffix, act)| {
                extract_single_segment(path, "/api/v1/body/employees/", suffix)
                    .map(|seg| (act, seg))
            }) {
                let decoded = urlencoding::decode(emp_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| emp_id.to_string());
                let tgt = pick_str(&["target", "path"])
                    .filter(|v| crate::body::AutonomyEnvelope::is_forbidden_target(v).is_some())
                    .or(Some(decoded));
                actions.push((action, tgt));
            } else if let Some(mem_id) =
                extract_single_segment(path, "/api/v1/memories/", "/restore")
            {
                let decoded = urlencoding::decode(mem_id)
                    .map(|s| s.into_owned())
                    .unwrap_or_else(|_| mem_id.to_string());
                actions.push(("memory_restore", Some(decoded)));
            }
        }
        _ => {}
    }
    if actions.is_empty() {
        return None;
    }

    let approval_token = req
        .headers
        .get("x-approval-token")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            body_json
                .as_ref()
                .and_then(|v| v.get("approval_token"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
        });

    let pdp = match crate::body::PolicyDecisionPoint::from_config(policy) {
        Ok(pdp) => pdp,
        Err(err) => {
            return Some(HttpResponse::json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({
                    "code": 403,
                    "error": "Forbidden",
                    "message": format!("invalid policy configuration: {err}"),
                    "requires_approval_token": false,
                }),
            ));
        }
    };
    for (action, target) in actions {
        let decision = pdp
            .evaluate_with_approval_token(
                action,
                target.as_deref(),
                false,
                approval_token,
                Some(storage),
            )
            .0;
        if !decision.allowed {
            return Some(HttpResponse::json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({
                    "code": 403,
                    "error": "Forbidden",
                    "message": decision.reason,
                    "requires_approval_token": decision.requires_confirmation,
                }),
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::PolicyConfig;
    use crate::storage::Storage;
    use std::collections::HashMap;

    fn make_req(method: Method, path: &str, body: serde_json::Value) -> HttpRequest {
        HttpRequest {
            method,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers: HashMap::new(),
            body: serde_json::to_vec(&body).expect("serialize body"),
        }
    }

    #[test]
    fn nine_write_routes_fail_closed_under_restricted_policies() {
        let storage = Storage::open_in_memory().expect("in memory storage");
        let provider = storage.provider().as_ref();
        let routes = vec![
            (Method::Post, "/api/v1/memories/add", serde_json::json!({"content": "hi", "source_file": "/tmp/a.md"})),
            (Method::Post, "/api/v1/locks/acquire", serde_json::json!({"resource_id": "port:8080"})),
            (Method::Post, "/api/v1/locks/wait", serde_json::json!({"resource_id": "port:8080"})),
            (Method::Post, "/api/v1/locks/release", serde_json::json!({"resource_id": "port:8080", "force": false})),
            (Method::Post, "/api/v1/mesh/locks/acquire", serde_json::json!({"resource_id": "port:9090"})),
            (Method::Post, "/api/v1/mesh/locks/renew", serde_json::json!({"resource_id": "port:9090", "additional_seconds": 60})),
            (Method::Post, "/api/v1/mesh/locks/release", serde_json::json!({"resource_id": "port:9090"})),
            (Method::Post, "/api/v1/demo/reset", serde_json::json!({})),
            (Method::Post, "/api/v1/benchmark/reset", serde_json::json!({})),
            (Method::Post, "/api/v1/audit/evolve", serde_json::json!({})),
            (Method::Post, "/api/v1/audit/export", serde_json::json!({"path": "/tmp/a.json"})),
            (Method::Post, "/api/v1/analytics/export", serde_json::json!({"path": "/tmp/b.json"})),
            (Method::Post, "/api/v1/audit/outbox/flush", serde_json::json!({})),
            (Method::Post, "/api/v1/policy/approve", serde_json::json!({"action": "lock_release"})),
            (Method::Post, "/api/v1/feedback", serde_json::json!({"task_id": "t1", "rating": 1})),
            (Method::Post, "/api/v1/hooks/pre", serde_json::json!({"tool_name": "read_file", "file_path": "/tmp/x"})),
            (Method::Post, "/api/v1/hooks/post", serde_json::json!({"tool_name": "read_file"})),
            (Method::Post, "/api/v1/hooks/read-ledger/cross-session/prune", serde_json::json!({})),
            (Method::Post, "/api/v1/demo/run", serde_json::json!({"scenario": "basic"})),
            (Method::Post, "/api/v1/benchmark/run", serde_json::json!({"suite": "basic"})),
            (Method::Post, "/api/v1/scan-policies", serde_json::json!({"path_pattern": "/tmp/demo"})),
            (Method::Delete, "/api/v1/scan-policies", serde_json::json!({"path_pattern": "/tmp/demo"})),
            (Method::Post, "/api/v1/body/roles", serde_json::json!({"role_id": "pg-dba"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/assets", serde_json::json!({"kind": "corpus", "source_id": "s1"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/ingest", serde_json::json!({})),
            (Method::Post, "/api/v1/body/roles/pg-dba/exam", serde_json::json!({})),
            (Method::Post, "/api/v1/body/roles/pg-dba/promote", serde_json::json!({"approver": "fde-lead"})),
        ];

        let mut observe_blocked = routes.clone();
        observe_blocked.push((Method::Post, "/api/v1/placement/suggest", serde_json::json!({"path": "/tmp/x"})));
        observe_blocked.push((Method::Post, "/api/v1/ecosystem/check-create", serde_json::json!({"name": "demo"})));

        let allow_only_brief = PolicyConfig {
            allowed_actions: vec!["brief".to_string()],
            ..Default::default()
        };
        for (method, path, body) in &observe_blocked {
            let req = make_req(method.clone(), path, body.clone());
            let resp = enforce_http_policy_with_policy(&req, provider, &allow_only_brief)
                .expect("restricted allowed_actions must block");
            assert_eq!(resp.status, StatusCode::FORBIDDEN, "{method:?} {path} should be 403");
        }

        let observe_only = PolicyConfig {
            max_autonomy: "L0_OBSERVE".to_string(),
            ..Default::default()
        };
        for (method, path, body) in &routes {
            let req = make_req(method.clone(), path, body.clone());
            let resp = enforce_http_policy_with_policy(&req, provider, &observe_only)
                .expect("L0_OBSERVE must block");
            assert_eq!(resp.status, StatusCode::FORBIDDEN, "{method:?} {path} should be 403");
        }
        // L0_OBSERVE 仍应放行两项只读评估接口
        for (method, path, body) in [
            (Method::Post, "/api/v1/placement/suggest", serde_json::json!({"path": "/tmp/x"})),
            (Method::Post, "/api/v1/ecosystem/check-create", serde_json::json!({"name": "demo"})),
        ] {
            let req = make_req(method, path, body);
            assert!(
                enforce_http_policy_with_policy(&req, provider, &observe_only).is_none(),
                "L0_OBSERVE should allow {path}"
            );
        }
    }

    #[test]
    fn default_policy_allows_safe_payloads_blocks_l3_and_delegates_force_release() {
        let storage = Storage::open_in_memory().expect("in memory storage");
        let provider = storage.provider().as_ref();
        let default_policy = PolicyConfig::default();

        let safe_routes = vec![
            (Method::Post, "/api/v1/memories/add", serde_json::json!({"source_file": "/tmp/note.md"})),
            (Method::Post, "/api/v1/locks/acquire", serde_json::json!({"resource_id": "port:8080"})),
            (Method::Post, "/api/v1/locks/wait", serde_json::json!({"resource_id": "port:8080"})),
            (Method::Post, "/api/v1/locks/release", serde_json::json!({"resource_id": "port:8080", "force": false})),
            (Method::Post, "/api/v1/mesh/locks/acquire", serde_json::json!({"resource_id": "port:9090"})),
            (Method::Post, "/api/v1/mesh/locks/renew", serde_json::json!({"resource_id": "port:9090", "additional_seconds": 60})),
            (Method::Post, "/api/v1/mesh/locks/release", serde_json::json!({"resource_id": "port:9090"})),
            (Method::Post, "/api/v1/demo/reset", serde_json::json!({})),
            (Method::Post, "/api/v1/benchmark/reset", serde_json::json!({})),
            (Method::Post, "/api/v1/audit/evolve", serde_json::json!({})),
            (Method::Post, "/api/v1/scan-policies", serde_json::json!({"path_pattern": "/tmp/demo"})),
            (Method::Delete, "/api/v1/scan-policies", serde_json::json!({"path_pattern": "/tmp/demo"})),
            (Method::Post, "/api/v1/body/roles", serde_json::json!({"role_id": "pg-dba"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/assets", serde_json::json!({"kind": "corpus", "source_id": "s1"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/ingest", serde_json::json!({})),
            (Method::Post, "/api/v1/body/roles/pg-dba/exam", serde_json::json!({})),
            (Method::Post, "/api/v1/body/roles/pg-dba/promote", serde_json::json!({"approver": "fde-lead"})),
        ];
        for (method, path, body) in &safe_routes {
            let req = make_req(method.clone(), path, body.clone());
            assert!(
                enforce_http_policy_with_policy(&req, provider, &default_policy).is_none(),
                "{method:?} {path} should be allowed by default policy"
            );
        }

        // L3 禁区目标拦截
        let l3_routes = vec![
            (Method::Post, "/api/v1/memories/add", serde_json::json!({"source_file": "~/.ssh/id_rsa"})),
            (Method::Post, "/api/v1/locks/acquire", serde_json::json!({"resource_id": "/etc/shadow"})),
            (Method::Post, "/api/v1/locks/wait", serde_json::json!({"path": "~/.ssh/id_rsa"})),
            (Method::Post, "/api/v1/locks/release", serde_json::json!({"path": "/etc/shadow", "force": false})),
            (Method::Post, "/api/v1/mesh/locks/acquire", serde_json::json!({"resource_id": "~/.ssh/id_rsa"})),
            (Method::Post, "/api/v1/mesh/locks/renew", serde_json::json!({"resource_id": "~/.ssh/id_rsa"})),
            (Method::Post, "/api/v1/mesh/locks/release", serde_json::json!({"resource_id": "/etc/shadow"})),
            (Method::Post, "/api/v1/scan-policies", serde_json::json!({"path_pattern": "/etc/shadow"})),
            (Method::Delete, "/api/v1/scan-policies", serde_json::json!({"path_pattern": "~/.ssh/id_rsa"})),
            (Method::Post, "/api/v1/body/employees", serde_json::json!({"target": "/etc/shadow", "tenant": "acme", "role_family": "dba", "display_name": "x"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/lifecycle", serde_json::json!({"target": "/etc/shadow", "reason": "probe"})),
            (Method::Post, "/api/v1/body/employees/fleet/sweep", serde_json::json!({"target": "/etc/shadow", "cadence": "daily"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/hitl-propose", serde_json::json!({"target": "/etc/shadow"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/shadow", serde_json::json!({"target": "/etc/shadow", "case_ref": "c1", "proposed_action": "noop"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/shadow/graduate", serde_json::json!({"target": "/etc/shadow"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/leases", serde_json::json!({"target": "/etc/shadow", "tier": "L1_AUTONOMIC", "ttl_secs": 3600})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/leases/revoke", serde_json::json!({"target": "/etc/shadow", "reason": "probe"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/reviews", serde_json::json!({"target": "/etc/shadow", "period": "2026-12"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/reviews/self", serde_json::json!({"target": "/etc/shadow", "period": "2026-12", "proposed_grade": "A"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/reviews/peer", serde_json::json!({"target": "/etc/shadow", "period": "2026-12", "reviewer_id": "peer-1"})),
            (Method::Post, "/api/v1/body/employees/deid:acme:dba:001/reviews/manager", serde_json::json!({"target": "/etc/shadow", "period": "2026-12", "manager_id": "mgr-1", "final_grade": "B"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/revoke-blueprint", serde_json::json!({"pack_dir": "/etc/shadow", "dry_run": true})),
            (Method::Post, "/api/v1/body/roles", serde_json::json!({"role_id": "x", "pack_dir": "/etc/shadow"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/assets", serde_json::json!({"pack_dir": "/etc/shadow"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/ingest", serde_json::json!({"pack_dir": "/etc/shadow"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/exam", serde_json::json!({"pack_dir": "/etc/shadow"})),
            (Method::Post, "/api/v1/body/roles/pg-dba/promote", serde_json::json!({"pack_dir": "/etc/shadow"})),
        ];
        for (method, path, body) in &l3_routes {
            let req = make_req(method.clone(), path, body.clone());
            let resp = enforce_http_policy_with_policy(&req, provider, &default_policy)
                .expect("L3 forbidden target must be blocked");
            assert_eq!(resp.status, StatusCode::FORBIDDEN, "{method:?} {path} L3 target should be 403");
        }

        // force=true 的 lock_release 必须交给 locks_api 处理，避免双次消耗 approval_token
        let force_req = make_req(
            Method::Post,
            "/api/v1/locks/release",
            serde_json::json!({"resource_id": "port:8080", "force": true}),
        );
        assert!(enforce_http_policy_with_policy(&force_req, provider, &default_policy).is_none());
    }
}
