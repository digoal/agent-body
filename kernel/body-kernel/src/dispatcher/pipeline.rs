//! `KernelDispatcher` 全链路 Hook 执行流水线与 CLI 参数解析辅助

use std::sync::Arc;
use std::time::Instant;

use agent_body_sdk::{
    derive_aopcc_mode, AccessOp, AccessVerdict, ActionEnvelope, AopccMode, AuditEnvelope, AuthVerdict,
    AutonomyLevel, CallerIdentity, ClientAuthContext, FieldPathContext, FunctionCallInfo,
    GuardVerdict, KernelServices, ObjectAccessContext, ObservabilityProvider, PolicyDecision,
    ProcRoutine, ProcVolatility, RedactDirection, RedactVerdict, RowFilterPredicate, TableAmRoutine,
};
use anyhow::Context;
use chrono::Utc;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{DispatchError, DispatchSuccess};
use crate::hook_chain::HookChain;
use crate::observability::KernelObservability;
use crate::wait_events::{KernelWaitEventId, KernelWaitRegistry};

fn record_proc_outcome(
    obs: Option<&Arc<KernelObservability>>,
    trace_id: &str,
    proc_name: &str,
    caller_id: &str,
    outcome: &str,
    op_start: Instant,
    detail: Option<String>,
) {
    if let Some(o) = obs {
        o.record_outcome(
            trace_id,
            "proc",
            proc_name,
            caller_id,
            outcome,
            op_start.elapsed().as_micros() as u64,
            detail,
        );
    }
}

pub(crate) fn execute_proc_pipeline(
    routine: &dyn ProcRoutine,
    args: serde_json::Value,
    auth_ctx: &ClientAuthContext,
    hooks: &HookChain,
    table_am: &Arc<dyn TableAmRoutine>,
    waits: &KernelWaitRegistry,
    obs: Option<&Arc<KernelObservability>>,
) -> Result<DispatchSuccess, DispatchError> {
    let spec = routine.spec();
    let trace_id = Uuid::new_v4().to_string();
    let aopcc_mode = derive_aopcc_mode(spec.volatility, spec.autonomy_level);
    let mut action = ActionEnvelope::new(trace_id.clone(), spec.proc_name)
        .with_autonomy(spec.autonomy_level, aopcc_mode);
    let op_start = Instant::now();
    let _in_flight = obs.map(|o| o.enter_op(&trace_id, "proc", spec.proc_name, "pending"));

    let caller = match run_auth_gate(auth_ctx, hooks, waits) {
        Ok(c) => c,
        Err(err) => {
            let reason = err.message();
            let anon = CallerIdentity::default();
            action = action.with_policy(PolicyDecision::Deny {
                reason: reason.clone(),
            });
            emit_kernel_audit(
                hooks,
                waits,
                KernelAuditInput {
                    trace_id: &trace_id,
                    caller: &anon,
                    operation: "proc_exec",
                    target: spec.proc_name,
                    outcome: "auth_denied",
                    delta: Some(serde_json::json!({ "status": err.status_code(), "reason": reason })),
                    sha256: "",
                    action: Some(&action),
                },
            );
            record_proc_outcome(
                obs,
                &trace_id,
                spec.proc_name,
                &anon.caller_id,
                "auth_denied",
                op_start,
                Some(reason),
            );
            return Err(err);
        }
    };
    action = action.with_caller(caller.clone());

    let audit_required = matches!(
        spec.autonomy_level,
        AutonomyLevel::L2Supervised | AutonomyLevel::L3Forbidden
    );
    let op = if spec.autonomy_level == AutonomyLevel::L0Observe
        && spec.volatility != ProcVolatility::Volatile
    {
        AccessOp::Read
    } else {
        AccessOp::Exec
    };
    let rls_filter = match run_object_access_gate(
        &caller,
        op,
        "proc",
        Some(spec.proc_name),
        hooks,
        waits,
    ) {
        Ok(rls) => rls,
        Err(err) => {
            let reason = err.message();
            action = action.with_policy(PolicyDecision::Deny {
                reason: reason.clone(),
            });
            emit_kernel_audit(
                hooks,
                waits,
                KernelAuditInput {
                    trace_id: &trace_id,
                    caller: &caller,
                    operation: "proc_exec",
                    target: spec.proc_name,
                    outcome: "access_denied",
                    delta: Some(serde_json::json!({ "reason": reason })),
                    sha256: "",
                    action: Some(&action),
                },
            );
            record_proc_outcome(
                obs,
                &trace_id,
                spec.proc_name,
                &caller.caller_id,
                "access_denied",
                op_start,
                Some(reason),
            );
            return Err(err);
        }
    };
    if rls_filter.is_some() && op != AccessOp::Read {
        let reason = "RLS-constrained access cannot be enforced for Exec/Write proc calls".to_string();
        action = action.with_policy(PolicyDecision::Deny {
            reason: reason.clone(),
        });
        emit_kernel_audit(
            hooks,
            waits,
            KernelAuditInput {
                trace_id: &trace_id,
                caller: &caller,
                operation: "proc_exec",
                target: spec.proc_name,
                outcome: "access_denied",
                delta: Some(serde_json::json!({ "reason": reason })),
                sha256: "",
                action: Some(&action),
            },
        );
        record_proc_outcome(
            obs,
            &trace_id,
            spec.proc_name,
            &caller.caller_id,
            "access_denied",
            op_start,
            Some(reason.clone()),
        );
        return Err(DispatchError::Forbidden { reason });
    }

    if aopcc_mode == AopccMode::Denied {
        let reason = format!(
            "proc '{}' blocked by AOPCC ({:?}, {:?})",
            spec.proc_name, spec.volatility, spec.autonomy_level
        );
        action = action.with_policy(PolicyDecision::Deny {
            reason: reason.clone(),
        });
        emit_kernel_audit(
            hooks,
            waits,
            KernelAuditInput {
                trace_id: &trace_id,
                caller: &caller,
                operation: "proc_exec",
                target: spec.proc_name,
                outcome: "aopcc_denied",
                delta: Some(serde_json::json!({ "reason": reason })),
                sha256: "",
                action: Some(&action),
            },
        );
        record_proc_outcome(
            obs,
            &trace_id,
            spec.proc_name,
            &caller.caller_id,
            "aopcc_denied",
            op_start,
            Some(reason.clone()),
        );
        return Err(DispatchError::Forbidden { reason });
    }

    {
        let _guard = waits.enter(KernelWaitEventId::HookDispatch);
        match hooks.run_executor_start(&spec, &args, &caller) {
            GuardVerdict::Proceed => {}
            GuardVerdict::Block { reason } => {
                action = action.with_policy(PolicyDecision::Deny {
                    reason: reason.clone(),
                });
                emit_kernel_audit(
                    hooks,
                    waits,
                    KernelAuditInput {
                        trace_id: &trace_id,
                        caller: &caller,
                        operation: "proc_exec",
                        target: spec.proc_name,
                        outcome: "guard_blocked",
                        delta: Some(serde_json::json!({ "reason": reason })),
                        sha256: "",
                        action: Some(&action),
                    },
                );
                record_proc_outcome(
                    obs,
                    &trace_id,
                    spec.proc_name,
                    &caller.caller_id,
                    "guard_blocked",
                    op_start,
                    Some(reason.clone()),
                );
                return Err(DispatchError::Forbidden { reason });
            }
            GuardVerdict::RequireConfirm { prompt } => {
                action = action.with_policy(PolicyDecision::RequireConfirm {
                    prompt: prompt.clone(),
                });
                emit_kernel_audit(
                    hooks,
                    waits,
                    KernelAuditInput {
                        trace_id: &trace_id,
                        caller: &caller,
                        operation: "proc_exec",
                        target: spec.proc_name,
                        outcome: "require_confirm",
                        delta: Some(serde_json::json!({ "prompt": prompt })),
                        sha256: "",
                        action: Some(&action),
                    },
                );
                record_proc_outcome(
                    obs,
                    &trace_id,
                    spec.proc_name,
                    &caller.caller_id,
                    "denied",
                    op_start,
                    Some(prompt.clone()),
                );
                return Err(DispatchError::RequireConfirm { prompt });
            }
        }
    }

    action = action.with_policy(PolicyDecision::Allow);
    let args_digest = sha256_json(&args);
    let fcinfo = FunctionCallInfo {
        proc_name: spec.proc_name.to_string(),
        args,
        caller: caller.clone(),
        trace_id: trace_id.clone(),
        action: Some(action.clone()),
    };
    let mut services = KernelServices::new(caller.clone(), trace_id.clone(), Arc::clone(table_am))
        .with_action(action.clone());
    if let Some(rls) = rls_filter {
        services = services.with_rls_filter(rls);
    }
    if let Some(o) = obs {
        let provider: Arc<dyn ObservabilityProvider> = Arc::clone(o) as Arc<dyn ObservabilityProvider>;
        services = services.with_observability(provider);
    }

    if audit_required {
        try_emit_kernel_audit(
            hooks,
            waits,
            KernelAuditInput {
                trace_id: &trace_id,
                caller: &caller,
                operation: "proc_exec",
                target: spec.proc_name,
                outcome: "intent",
                delta: Some(serde_json::json!({ "args_sha256": args_digest })),
                sha256: "",
                action: Some(&action),
            },
        )
        .map_err(|reason| DispatchError::ExecutionFailed {
            message: format!("durable audit intent failed: {reason}"),
            recovery: None,
            hook_errors: vec![reason],
        })?;
    }

    match routine.invoke(fcinfo, &services) {
        Ok(mut output) => {
            let path_ctx = FieldPathContext {
                entity_type: format!("proc:{}", spec.proc_name),
                field_path: "result".to_string(),
                direction: RedactDirection::Outbound,
            };
            let redact_verdict = {
                let _guard = waits.enter(KernelWaitEventId::HookDispatch);
                hooks.run_tuple_redact(&mut output, &path_ctx, &caller)
            };
            if let RedactVerdict::Blocked { reason } = redact_verdict {
                emit_kernel_audit(
                    hooks,
                    waits,
                    KernelAuditInput {
                        trace_id: &trace_id,
                        caller: &caller,
                        operation: "proc_exec",
                        target: spec.proc_name,
                        outcome: "redact_blocked",
                        delta: Some(serde_json::json!({ "reason": reason })),
                        sha256: "",
                        action: Some(&action),
                    },
                );
                record_proc_outcome(
                    obs,
                    &trace_id,
                    spec.proc_name,
                    &caller.caller_id,
                    "redact_blocked",
                    op_start,
                    Some(reason.clone()),
                );
                return Err(DispatchError::Forbidden { reason });
            }
            let digest = sha256_json(&output);
            if let Err(reason) = try_emit_kernel_audit(
                hooks,
                waits,
                KernelAuditInput {
                    trace_id: &trace_id,
                    caller: &caller,
                    operation: "proc_exec",
                    target: spec.proc_name,
                    outcome: "ok",
                    delta: None,
                    sha256: &digest,
                    action: Some(&action),
                },
            ) {
                if audit_required {
                    return Err(DispatchError::ExecutionFailed {
                        message: format!("durable audit completion failed: {reason}"),
                        recovery: None,
                        hook_errors: vec![reason],
                    });
                }
                eprintln!("[Audit][WARN] {reason}");
            }
            record_proc_outcome(obs, &trace_id, spec.proc_name, &caller.caller_id, "ok", op_start, None);
            Ok(DispatchSuccess {
                proc_name: spec.proc_name.to_string(),
                trace_id,
                aopcc_mode,
                data: output,
            })
        }
        Err(err) => {
            let err_msg = err.to_string();
            let (recovery, hook_errors) = {
                let _guard = waits.enter(KernelWaitEventId::HookDispatch);
                hooks.run_executor_end(&spec, &err_msg, &services)
            };
            emit_kernel_audit(
                hooks,
                waits,
                KernelAuditInput {
                    trace_id: &trace_id,
                    caller: &caller,
                    operation: "proc_exec",
                    target: spec.proc_name,
                    outcome: "error",
                    delta: Some(serde_json::json!({"error": err_msg, "recovery": recovery})),
                    sha256: "",
                    action: Some(&action),
                },
            );
            record_proc_outcome(
                obs,
                &trace_id,
                spec.proc_name,
                &caller.caller_id,
                "error",
                op_start,
                Some(err_msg.clone()),
            );
            Err(DispatchError::ExecutionFailed {
                message: err_msg,
                recovery: recovery.map(Box::new),
                hook_errors,
            })
        }
    }
}

pub(crate) fn run_auth_gate(
    auth_ctx: &ClientAuthContext,
    hooks: &HookChain,
    waits: &KernelWaitRegistry,
) -> Result<CallerIdentity, DispatchError> {
    let _guard = waits.enter(KernelWaitEventId::HookDispatch);
    match hooks.run_client_auth(auth_ctx) {
        AuthVerdict::Allow(identity) => Ok(identity),
        AuthVerdict::Deny { status_code, reason } => {
            Err(DispatchError::AuthDenied { status_code, reason })
        }
        AuthVerdict::Next => Err(DispatchError::AuthDenied {
            status_code: 401,
            reason: "no ClientAuthHook allowed request".to_string(),
        }),
    }
}

pub(crate) fn run_object_access_gate(
    caller: &CallerIdentity,
    op: AccessOp,
    entity_type: &str,
    proc_name: Option<&str>,
    hooks: &HookChain,
    waits: &KernelWaitRegistry,
) -> Result<Option<RowFilterPredicate>, DispatchError> {
    let _guard = waits.enter(KernelWaitEventId::HookDispatch);
    let ctx = ObjectAccessContext {
        caller: caller.clone(),
        op,
        entity_type: entity_type.to_string(),
        proc_name: proc_name.map(str::to_string),
    };
    match hooks.run_object_access(&ctx) {
        AccessVerdict::Allow => Ok(None),
        AccessVerdict::AllowWithRls(predicate) => Ok(Some(predicate)),
        AccessVerdict::Deny { reason } => Err(DispatchError::Forbidden { reason }),
    }
}

pub(crate) struct KernelAuditInput<'a> {
    pub trace_id: &'a str,
    pub caller: &'a CallerIdentity,
    pub operation: &'a str,
    pub target: &'a str,
    pub outcome: &'a str,
    pub delta: Option<serde_json::Value>,
    pub sha256: &'a str,
    pub action: Option<&'a ActionEnvelope>,
}

pub(crate) fn emit_kernel_audit(
    hooks: &HookChain,
    waits: &KernelWaitRegistry,
    input: KernelAuditInput<'_>,
) {
    if let Err(err) = try_emit_kernel_audit(hooks, waits, input) {
        eprintln!("[Audit][WARN] {err}");
    }
}

pub(crate) fn try_emit_kernel_audit(
    hooks: &HookChain,
    waits: &KernelWaitRegistry,
    input: KernelAuditInput<'_>,
) -> Result<(), String> {
    let _guard = waits.enter(KernelWaitEventId::AuditEmit);
    hooks
        .run_emit_audit(&AuditEnvelope {
            trace_id: input.trace_id.to_string(),
            caller: input.caller.clone(),
            domain: "IN_AGENT".to_string(),
            operation: input.operation.to_string(),
            target: input.target.to_string(),
            outcome: input.outcome.to_string(),
            before_after_delta: input.delta,
            evidence_sha256: input.sha256.to_string(),
            recorded_at: Utc::now().to_rfc3339(),
            action: input.action.cloned(),
        })
        .map_err(|errs| errs.join("; "))
}

pub(crate) fn parse_cli_tail_args(tail: &[String]) -> anyhow::Result<serde_json::Value> {
    if tail.len() == 1 && tail[0].trim_start().starts_with('{') {
        return serde_json::from_str(&tail[0]).context("解析 CLI JSON 参数失败");
    }
    let mut map = serde_json::Map::new();
    let mut i = 0usize;
    while i < tail.len() {
        let tok = &tail[i];
        if let Some(flag) = tok.strip_prefix("--") {
            if let Some((k, v)) = flag.split_once('=') {
                map.insert(k.replace('-', "_"), parse_scalar_json(v));
                i += 1;
            } else if i + 1 < tail.len() && !tail[i + 1].starts_with("--") {
                map.insert(flag.replace('-', "_"), parse_scalar_json(&tail[i + 1]));
                i += 2;
            } else {
                map.insert(flag.replace('-', "_"), serde_json::Value::Bool(true));
                i += 1;
            }
        } else {
            anyhow::bail!("未识别的 CLI 参数 '{tok}'，请使用 --key value 或 JSON 对象");
        }
    }
    Ok(serde_json::Value::Object(map))
}

fn parse_scalar_json(raw: &str) -> serde_json::Value {
    if raw == "true" {
        serde_json::Value::Bool(true)
    } else if raw == "false" {
        serde_json::Value::Bool(false)
    } else if let Ok(n) = raw.parse::<i64>() {
        serde_json::Value::Number(n.into())
    } else {
        serde_json::Value::String(raw.to_string())
    }
}

pub(crate) fn query_catalog_extensions(
    catalog_conn: Option<&std::sync::Mutex<Connection>>,
) -> Vec<serde_json::Value> {
    let Some(mutex) = catalog_conn else {
        return Vec::new();
    };
    let Ok(conn) = mutex.lock() else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT ext_id, version, kind, state, table_prefix FROM body_cat_extension ORDER BY ext_id ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok(serde_json::json!({
            "ext_id": r.get::<_, String>(0)?,
            "version": r.get::<_, String>(1)?,
            "kind": r.get::<_, String>(2)?,
            "state": r.get::<_, String>(3)?,
            "table_prefix": r.get::<_, String>(4)?,
        }))
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

fn sha256_json(val: &serde_json::Value) -> String {
    let serialized = serde_json::to_string(val).unwrap_or_default();
    let digest = Sha256::digest(serialized.as_bytes());
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{HookRegistration, ObjectAccessHook};

    struct TenantRlsHook;

    impl ObjectAccessHook for TenantRlsHook {
        fn hook_id(&self) -> &'static str {
            "test-tenant-rls"
        }

        fn authorize(&self, _ctx: &ObjectAccessContext) -> anyhow::Result<AccessVerdict> {
            Ok(AccessVerdict::AllowWithRls(RowFilterPredicate {
                tenant_id: Some("tenant-a".to_string()),
                ..Default::default()
            }))
        }
    }

    #[test]
    fn object_access_gate_returns_rls_predicate() {
        let mut hooks = HookChain::new();
        hooks.register(HookRegistration::ObjectAccess(Arc::new(TenantRlsHook)));
        let caller = CallerIdentity::default();
        let waits = KernelWaitRegistry::new();
        let rls = run_object_access_gate(
            &caller,
            AccessOp::Read,
            "proc",
            Some("test_proc"),
            &hooks,
            &waits,
        )
        .expect("access gate")
        .expect("rls predicate");
        assert_eq!(rls.tenant_id.as_deref(), Some("tenant-a"));
    }
}
