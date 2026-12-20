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
        (Method::Post, "/api/v1/body/heal") => {
            actions.push(("homeostasis_heal", pick_str(&["target", "path"])));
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
        (Method::Get, "/api/v1/ecosystem/artifacts") if is_truthy_query(req, "sync") => {
            actions.push(("artifacts_sync", None));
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
        (Method::Post, "/api/v1/memories/override") => {
            actions.push((
                "memory_override",
                pick_str(&["winner_id", "memory_id", "existing_id", "new_id", "target"]),
            ));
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

    let policy = crate::config::Config::load_effective_or_default().policy;
    let pdp = match crate::body::PolicyDecisionPoint::from_config(&policy) {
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
