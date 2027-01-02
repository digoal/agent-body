//! Hooks Bridge 工具拦截与回写辅助函数 (`bridge_tool_helpers`)
//!
//! 自 `bridge_tool.rs` 拆分，保持单文件生产代码卫生规约（零外部行为变化）。

use serde_json::{json, Value};

use crate::api::hooks::AgentHookEngine;
use crate::config::Config;
use crate::hooks::bridge::extract_step_idx;
use crate::hooks::bridge_clients::BridgeClient;
use crate::hooks::bridge_helpers::{
    append_rx_cache, extract_failure_text, extract_payload_exit_code, extract_tool_file_path,
    is_benign_search_no_match, parse_explicit_text_exit_code,
};
use crate::hooks::{
    apply_watermark_to_policy, ReadLedgerStore, TokenGuardDecision, TokenGuardEngine,
    TokenGuardPolicy, WatermarkStore,
};
use crate::storage::Storage;

pub(super) fn extract_payload_model(payload: &Value) -> Option<&str> {
    payload
        .get("model")
        .or_else(|| payload.get("metadata").and_then(|m| m.get("model")))
        .or_else(|| payload.get("payload").and_then(|p| p.get("model")))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn extract_cmd_line(args: &Value) -> &str {
    args.get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

pub(super) fn extract_session_id(payload: &Value) -> &str {
    payload
        .get("conversationId")
        .or_else(|| payload.get("sessionId"))
        .or_else(|| payload.get("session_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

pub(super) fn decision_allow(overwrite: Option<Value>) -> Value {
    match overwrite {
        Some(ow) => json!({ "decision": "allow", "overwrite": ow }),
        None => json!({ "decision": "allow" }),
    }
}

pub(super) fn decision_deny(reason: impl Into<String>) -> Value {
    json!({ "decision": "deny", "reason": reason.into() })
}

pub(super) fn decision_ask(reason: impl Into<String>) -> Value {
    json!({ "decision": "ask", "reason": reason.into() })
}

pub(super) fn is_write_tool(lower: &str) -> bool {
    matches!(
        lower,
        "write_file"
            | "edit_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "apply_patch"
    )
}

pub(super) fn is_shell_tool(lower: &str) -> bool {
    matches!(
        lower,
        "run_command" | "bash" | "shell" | "exec" | "execute_command"
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check_mutating_reflex_decision(
    cfg: &Config,
    storage: &Storage,
    payload: &Value,
    sid: &str,
    lower: &str,
    args: &Value,
    cwd: Option<&str>,
    client: &str,
    employee_ref: Option<&str>,
) -> Option<Value> {
    use crate::hooks::reflex_bus::{check_mutating_reflex_for_bridge_with_employee, ReflexDecision};
    match check_mutating_reflex_for_bridge_with_employee(
        cfg,
        storage,
        sid,
        lower,
        args,
        cwd,
        client,
        employee_ref,
    ) {
        ReflexDecision::Allow => None,
        ReflexDecision::Warn(msg) => {
            append_rx_cache(payload, &msg);
            None
        }
        ReflexDecision::Block { reason, .. } => Some(decision_deny(reason)),
    }
}

pub(super) fn check_budget_guard(cfg: &Config, _payload: &Value, sid: &str) -> Option<Value> {
    let d = crate::hooks::budget_guard::check_budget(cfg, &cfg.runtime.budget_guard_config(), sid);
    match d.level {
        crate::hooks::budget_guard::BudgetLevel::Ask => d.message.map(decision_ask),
        _ => None, // Warn 统一由 PostToolUse 节流写入 rx_cache
    }
}

pub(super) fn record_guardrails_post_success(
    cfg: &Config,
    payload: &Value,
    sid: &str,
    mapped_lower: &str,
    args: &Value,
) {
    let hints = crate::hooks::reflex_bus::collect_guardrails_post_success_hints(
        cfg,
        sid,
        mapped_lower,
        extract_tool_file_path(args),
        extract_cmd_line(args),
        is_write_tool(mapped_lower),
        is_shell_tool(mapped_lower),
    );
    for msg in hints {
        append_rx_cache(payload, &msg);
    }
}

pub(super) fn record_guardrails_post_failure(
    cfg: &Config,
    payload: &Value,
    sid: &str,
    mapped_lower: &str,
    args: &Value,
    err_text: &str,
) {
    let hints = crate::hooks::reflex_bus::collect_guardrails_post_failure_hints(
        cfg,
        sid,
        mapped_lower,
        extract_cmd_line(args),
        is_shell_tool(mapped_lower),
        err_text,
    );
    for msg in hints {
        append_rx_cache(payload, &msg);
    }
}

pub(super) fn deny_non_object_args() -> Value {
    decision_deny("[agent-body 阻断] 工具 args 非对象格式，已按 fail-closed 拦截")
}

pub(super) fn deny_sensitive_path(path: &str, desc: &str, is_read: bool) -> Value {
    let reason = if is_read {
        format!(
            "[agent-body 阻断] 🛑 [CRITICAL · 安全红线] 检测到敏感凭据读取目标 `{}` ({})；禁止直接读取私钥或凭据原文。",
            path, desc
        )
    } else {
        format!(
            "[agent-body 阻断] 🛑 [CRITICAL · 安全红线] 检测到高危系统/凭据写入目标 `{}` ({})；禁止直接修改。",
            path, desc
        )
    };
    decision_deny(reason)
}

pub(super) fn map_token_guard_fast(
    client: BridgeClient,
    tname: &str,
    args: &Value,
    policy: &TokenGuardPolicy,
) -> Option<Value> {
    match TokenGuardEngine::evaluate(tname, args, policy) {
        TokenGuardDecision::Pass => Some(decision_allow(None)),
        TokenGuardDecision::Overwrite {
            overwrite,
            suggestion,
            mechanism,
            estimated_saved_bytes,
            ..
        } => {
            crate::hooks::telemetry_sink::record_token_guard_best_effort(
                client.as_str(),
                tname,
                mechanism,
                estimated_saved_bytes,
                "rewritten",
                &suggestion,
            );
            Some(decision_allow(Some(overwrite)))
        }
        TokenGuardDecision::Deny { .. } => None,
    }
}

pub(super) fn resolve_effective_policy(
    payload: &Value,
    cfg: &Config,
    watermark_store: &WatermarkStore,
) -> TokenGuardPolicy {
    let base_policy = TokenGuardPolicy::from_config(cfg);
    let conv_id = payload
        .get("conversationId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let transcript_path = payload.get("transcriptPath").and_then(|v| v.as_str());
    let wm = watermark_store.evaluate(conv_id, transcript_path, &base_policy);
    if let Some(ref hint) = wm.transition_hint {
        append_rx_cache(payload, hint);
    }
    apply_watermark_to_policy(&base_policy, wm.tier)
}

pub(super) fn handle_post_tool_with_storage(
    cfg: &Config,
    payload: &Value,
    storage: &Storage,
) -> Value {
    handle_post_tool_with_storage_and_ledger(cfg, payload, storage, &ReadLedgerStore::default_host())
}

pub(super) fn handle_post_tool_with_storage_and_ledger(
    cfg: &Config,
    payload: &Value,
    storage: &Storage,
    ledger_store: &ReadLedgerStore,
) -> Value {
    let tc = payload.get("toolCall").cloned().unwrap_or_else(|| json!({}));
    let tname = tc.get("name").and_then(|v| v.as_str()).unwrap_or("run_command");
    let raw_args = tc.get("args").cloned().unwrap_or_else(|| json!({}));

    let conv_id = extract_session_id(payload);
    let cwd = payload.get("cwd").and_then(|v| v.as_str());
    let step_idx = extract_step_idx(payload);

    if let Some(err_text) = extract_failure_text(payload) {
        let mapped_lower = crate::hooks::bridge_clients::map_tool_name(tname)
            .trim()
            .to_ascii_lowercase();
        if matches!(
            mapped_lower.as_str(),
            "run_command" | "bash" | "shell" | "exec" | "execute_command"
        ) {
            let cmd = extract_cmd_line(&raw_args);
            let exit_code = extract_payload_exit_code(payload)
                .or_else(|| parse_explicit_text_exit_code(&err_text));
            if is_benign_search_no_match(cmd, exit_code, &err_text) {
                return json!({});
            }
        }
        let file_path = extract_tool_file_path(&raw_args);
        record_guardrails_post_failure(cfg, payload, conv_id, &mapped_lower, &raw_args, &err_text);
        let mut body_args = serde_json::Map::new();
        if let Some(cmd) = raw_args
            .get("CommandLine")
            .or_else(|| raw_args.get("command"))
            .and_then(|v| v.as_str())
        {
            if !cmd.is_empty() {
                body_args.insert("command".to_string(), json!(cmd));
            }
        }
        if !file_path.is_empty() {
            body_args.insert("path".to_string(), json!(file_path));
        }
        let body_args_val = Value::Object(body_args);
        let rx = crate::hooks::OptimisticFailureDiagnoser::diagnose(
            storage,
            tname,
            &body_args_val,
            &err_text,
        );
        let diag_code = rx.as_ref().map(|r| r.failure_kind.as_str());
        crate::hooks::failure_taxonomy::record_classified_failure_with_storage(
            storage,
            "bridge_tool",
            tname,
            diag_code,
            &err_text,
        );
        if !file_path.is_empty()
            && matches!(
                mapped_lower.as_str(),
                "read_file"
                    | "view_file"
                    | "read"
                    | "edit_file"
                    | "write_file"
                    | "replace_file_content"
                    | "multi_replace_file_content"
            )
        {
            ledger_store.invalidate_path(conv_id, file_path, cwd, step_idx);
        }
        if matches!(
            mapped_lower.as_str(),
            "run_command" | "bash" | "shell" | "exec" | "execute_command"
        ) {
            let cmd = extract_cmd_line(&raw_args);
            crate::hooks::cognitive_loop::record_command_failure(cfg, conv_id, cmd, &err_text);
        }
        if let Some(rx) = rx {
            let mode_str = crate::hooks::ConcurrencyPolicyClassifier::classify(tname, &body_args_val)
                .mode
                .as_str();
            crate::hooks::prescription::handle_bridge_aopcc_failure(
                storage,
                conv_id,
                &mapped_lower,
                tname,
                mode_str,
                &rx,
            );
            crate::hooks::prescription::mark_prescription_pending(
                cfg,
                conv_id,
                &rx.failure_kind,
                &mapped_lower,
            );
        } else {
            let engine = AgentHookEngine::new(storage.clone());
            drop(engine.post_tool_call_with_error(tname, &body_args_val, false, Some(&err_text)));
        }
        return json!({});
    }

    let mapped_lower = crate::hooks::bridge_clients::map_tool_name(tname)
        .trim()
        .to_ascii_lowercase();
    if matches!(
        mapped_lower.as_str(),
        "write_file"
            | "edit_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "apply_patch"
    ) {
        let fpath = extract_tool_file_path(&raw_args);
        if !fpath.is_empty() {
            crate::hooks::cognitive_loop::note_file_edited_for_pending_failures(
                cfg, conv_id, fpath,
            );
        }
    } else if matches!(
        mapped_lower.as_str(),
        "run_command" | "bash" | "shell" | "exec" | "execute_command"
    ) {
        let cmd = extract_cmd_line(&raw_args);
        if crate::hooks::cognitive_loop::distill_resolved_failure(cfg, storage, conv_id, cmd, cwd)
            .is_some()
        {
            // Error->Fix 经验记忆已自动写入 active 存储
        }
    }

    let _reports = crate::hooks::write_through::handle_post_tool_write_through(
        tname,
        &raw_args,
        conv_id,
        cwd,
        step_idx,
        storage,
        ledger_store,
    );
    let _captured =
        crate::session::ephemeral_ledger::capture_from_post_tool(tname, &raw_args, conv_id, cwd);
    let tool_out = crate::hooks::session_taint::extract_tool_response_text(payload);
    crate::hooks::session_taint::observe_post_tool_taint_with_output(
        cfg,
        conv_id,
        &mapped_lower,
        &raw_args,
        cwd,
        tool_out.as_deref(),
    );
    crate::hooks::prescription::handle_bridge_aopcc_success(storage, conv_id, &mapped_lower, tname);
    record_guardrails_post_success(cfg, payload, conv_id, &mapped_lower, &raw_args);
    json!({})
}
