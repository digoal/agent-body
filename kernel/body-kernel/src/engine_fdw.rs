//! 微内核通用 FDW 外部探针托管执行流水线（全链路鉴权 / RLS / 重写 / 脱敏 / 审计 / 观测）

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use agent_body_sdk::{
    AccessOp, AccessVerdict, ActionEnvelope, AuditEnvelope, AuthVerdict, CallerIdentity,
    ClientAuthContext, EvidenceTuple, FdwRoutine, FdwSourceHealth, FieldPathContext,
    ObjectAccessContext, PlanRewriteVerdict, PolicyDecision, ProbeContext, RedactDirection,
    RedactVerdict,
};
use anyhow::{anyhow, bail};
use chrono::Utc;
use uuid::Uuid;

use crate::hook_chain::{intersect_rls, HookChain};
use crate::observability::KernelObservability;
use crate::wait_events::{KernelWaitEventId, KernelWaitRegistry};

/// 校验 FDW 健康度与运行时前提
pub(crate) fn explain_fdw_inner(
    fdws: &BTreeMap<String, Arc<dyn FdwRoutine>>,
    fdw_id: &str,
    ctx: &ProbeContext,
    waits: &KernelWaitRegistry,
) -> anyhow::Result<FdwSourceHealth> {
    let fdw = fdws
        .get(fdw_id)
        .ok_or_else(|| anyhow!("未找到已注册的 FDW '{fdw_id}'"))?;
    let _guard = waits.enter(KernelWaitEventId::FdwProbe);
    Ok(fdw.explain_source(ctx))
}

#[allow(clippy::too_many_arguments)]
fn record_fdw_obs(
    obs: Option<&Arc<KernelObservability>>,
    trace_id: &str,
    fdw_id: &str,
    caller_id: &str,
    outcome: &str,
    started: Instant,
    detail: Option<String>,
) {
    if let Some(o) = obs {
        o.record_outcome(
            trace_id,
            "fdw",
            fdw_id,
            caller_id,
            outcome,
            started.elapsed().as_micros() as u64,
            detail,
        );
    }
}

/// 托管执行 FDW 扫描：`ClientAuth` -> `ObjectAccess(RLS)` -> `PlannerRewrite` -> `FdwScan` -> `TupleRedact` -> `EmitAudit`
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_fdw_inner(
    fdws: &BTreeMap<String, Arc<dyn FdwRoutine>>,
    hooks: &HookChain,
    waits: &KernelWaitRegistry,
    obs: Option<&Arc<KernelObservability>>,
    fdw_id: &str,
    target: Option<&str>,
    ctx: &mut ProbeContext,
    auth_ctx: &ClientAuthContext,
) -> anyhow::Result<Vec<EvidenceTuple>> {
    let trace_id = Uuid::new_v4().to_string();
    let mut action = ActionEnvelope::new(trace_id.clone(), fdw_id);
    let started = Instant::now();
    let _in_flight = obs.map(|o| o.enter_op(&trace_id, "fdw", fdw_id, "pending"));

    let fdw = match fdws.get(fdw_id) {
        Some(f) => f,
        None => {
            let msg = format!("未找到已注册的 FDW '{fdw_id}'");
            record_fdw_obs(obs, &trace_id, fdw_id, "anonymous", "error", started, Some(msg.clone()));
            bail!("{msg}");
        }
    };

    let caller = match hooks.run_client_auth(auth_ctx) {
        AuthVerdict::Allow(id) => id,
        AuthVerdict::Next => {
            action = action.with_policy(PolicyDecision::Deny {
                reason: "no auth hook allowed".to_string(),
            });
            emit_fdw_audit(
                hooks,
                waits,
                &trace_id,
                &CallerIdentity::default(),
                fdw_id,
                "auth_denied",
                serde_json::json!({"status": 401, "reason": "no auth hook allowed"}),
                "",
                &action,
            );
            record_fdw_obs(
                obs,
                &trace_id,
                fdw_id,
                "anonymous",
                "auth_denied",
                started,
                Some("401 no auth hook allowed".to_string()),
            );
            bail!("AUTH_DENIED (401): no auth hook allowed")
        }
        AuthVerdict::Deny { status_code, reason } => {
            action = action.with_policy(PolicyDecision::Deny {
                reason: reason.clone(),
            });
            emit_fdw_audit(
                hooks,
                waits,
                &trace_id,
                &CallerIdentity::default(),
                fdw_id,
                "auth_denied",
                serde_json::json!({"status": status_code, "reason": reason}),
                "",
                &action,
            );
            record_fdw_obs(
                obs,
                &trace_id,
                fdw_id,
                "anonymous",
                "auth_denied",
                started,
                Some(format!("{status_code}: {reason}")),
            );
            bail!("AUTH_DENIED ({status_code}): {reason}")
        }
    };
    action = action.with_caller(caller.clone());
    ctx.caller = caller.clone();
    ctx.action = Some(action.clone());

    let supported = fdw.supported_types();
    let entity_types: Vec<&str> = if supported.is_empty() {
        vec!["entity:fdw"]
    } else {
        supported.to_vec()
    };
    for entity_type in &entity_types {
        match hooks.run_object_access(&ObjectAccessContext {
            caller: caller.clone(),
            op: AccessOp::Read,
            entity_type: (*entity_type).to_string(),
            proc_name: Some(fdw_id.to_string()),
        }) {
            AccessVerdict::Allow => {}
            AccessVerdict::AllowWithRls(pred) => {
                ctx.rls_filter = Some(match ctx.rls_filter.take() {
                    None => pred,
                    Some(existing) => intersect_rls(existing, pred),
                });
            }
            AccessVerdict::Deny { reason } => {
                action = action.with_policy(PolicyDecision::Deny {
                    reason: reason.clone(),
                });
                emit_fdw_audit(
                    hooks,
                    waits,
                    &trace_id,
                    &caller,
                    fdw_id,
                    "denied",
                    serde_json::json!({"reason": reason, "entity_type": entity_type}),
                    "",
                    &action,
                );
                record_fdw_obs(
                    obs,
                    &trace_id,
                    fdw_id,
                    &caller.caller_id,
                    "denied",
                    started,
                    Some(reason.clone()),
                );
                bail!("ACCESS_DENIED: {reason}");
            }
        }
    }

    // 剥离调用方直接传入的不可信 host_label:*，仅保留内核注册的 PlannerRewriteHook 注入的可信标签
    ctx.params.retain(|k, _| !k.starts_with("host_label:"));
    if let PlanRewriteVerdict::Reject { reason } = hooks.run_planner_rewrite_probe(ctx) {
        action = action.with_policy(PolicyDecision::Deny {
            reason: reason.clone(),
        });
        emit_fdw_audit(
            hooks,
            waits,
            &trace_id,
            &caller,
            fdw_id,
            "rejected",
            serde_json::json!({"reason": reason}),
            "",
            &action,
        );
        record_fdw_obs(
            obs,
            &trace_id,
            fdw_id,
            &caller.caller_id,
            "rejected",
            started,
            Some(reason.clone()),
        );
        bail!("PLAN_REJECTED: {reason}");
    }
    let trusted_host_labels: std::collections::BTreeMap<String, String> = ctx
        .params
        .iter()
        .filter_map(|(k, v)| k.strip_prefix("host_label:").map(|lk| (lk.to_string(), v.clone())))
        .collect();
    action = action.with_policy(PolicyDecision::Allow);
    ctx.action = Some(action.clone());

    let raw_tuples = {
        let _guard = waits.enter(KernelWaitEventId::FdwProbe);
        let scan_res: anyhow::Result<Vec<EvidenceTuple>> = (|| {
            let mut scan_state = fdw.begin_scan(target, ctx)?;
            let mut collected = Vec::new();
            loop {
                let batch = scan_state.iterate_scan(128)?;
                if batch.is_empty() {
                    break;
                }
                let batch_len = batch.len();
                collected.extend(batch);
                if batch_len < 128 {
                    break;
                }
            }
            scan_state.end_scan()?;
            Ok(collected)
        })();
        match scan_res {
            Ok(collected) => collected,
            Err(err) => {
                let msg = err.to_string();
                let outcome = if msg.contains("超时") || msg.to_ascii_lowercase().contains("timeout") {
                    "timeout"
                } else {
                    "error"
                };
                emit_fdw_audit(
                    hooks,
                    waits,
                    &trace_id,
                    &caller,
                    fdw_id,
                    outcome,
                    serde_json::json!({"target": target, "error": msg}),
                    "",
                    &action,
                );
                record_fdw_obs(obs, &trace_id, fdw_id, &caller.caller_id, outcome, started, Some(msg));
                return Err(err);
            }
        }
    };

    let mut out = Vec::with_capacity(raw_tuples.len());
    for mut tuple in raw_tuples {
        // 仅注入由内核注册的可信 PlannerRewriteHook 产出的 host_label:* 标签
        if !trusted_host_labels.is_empty() {
            let mut labeled = false;
            for (k, v) in &trusted_host_labels {
                if let std::collections::btree_map::Entry::Vacant(e) = tuple.host_labels.entry(k.clone()) {
                    e.insert(v.clone());
                    labeled = true;
                }
            }
            if labeled {
                tuple = tuple.with_computed_sha256();
            }
        }
        // 若元组返回的 entity_type 未在前置 supported_types 中校验过，补充执行对象访问控制
        let mut per_tuple_rls = None;
        if !entity_types.contains(&tuple.entity_type.as_str()) {
            match hooks.run_object_access(&ObjectAccessContext {
                caller: caller.clone(),
                op: AccessOp::Read,
                entity_type: tuple.entity_type.clone(),
                proc_name: Some(fdw_id.to_string()),
            }) {
                AccessVerdict::Allow => {}
                AccessVerdict::AllowWithRls(pred) => {
                    per_tuple_rls = Some(pred);
                }
                AccessVerdict::Deny { reason } => {
                    action = action.with_policy(PolicyDecision::Deny {
                        reason: reason.clone(),
                    });
                    emit_fdw_audit(
                        hooks,
                        waits,
                        &trace_id,
                        &caller,
                        fdw_id,
                        "denied",
                        serde_json::json!({"reason": reason, "entity_type": tuple.entity_type}),
                        "",
                        &action,
                    );
                    record_fdw_obs(
                        obs,
                        &trace_id,
                        fdw_id,
                        &caller.caller_id,
                        "denied",
                        started,
                        Some(reason.clone()),
                    );
                    bail!("ACCESS_DENIED: {reason}");
                }
            }
        }

        let path_ctx = FieldPathContext {
            entity_type: tuple.entity_type.clone(),
            field_path: "payload".to_string(),
            direction: RedactDirection::Outbound,
        };
        match hooks.run_tuple_redact(&mut tuple.payload, &path_ctx, &caller) {
            RedactVerdict::Unchanged => {
                if tuple.evidence_sha256.is_empty() {
                    tuple.evidence_sha256 = tuple.compute_sha256();
                }
            }
            RedactVerdict::Redacted => {
                tuple.redacted = true;
                tuple.evidence_sha256 = tuple.compute_sha256();
            }
            RedactVerdict::Blocked { reason } => {
                action = action.with_policy(PolicyDecision::Deny {
                    reason: reason.clone(),
                });
                emit_fdw_audit(
                    hooks,
                    waits,
                    &trace_id,
                    &caller,
                    fdw_id,
                    "blocked",
                    serde_json::json!({"reason": reason, "entity_id": tuple.entity_id}),
                    "",
                    &action,
                );
                record_fdw_obs(
                    obs,
                    &trace_id,
                    fdw_id,
                    &caller.caller_id,
                    "blocked",
                    started,
                    Some(reason.clone()),
                );
                bail!("REDACT_BLOCKED: {reason}");
            }
        }

        if let Some(ref rls) = per_tuple_rls {
            if !rls.matches_tuple(&tuple) {
                continue;
            }
        }
        if let Some(ref rls) = ctx.rls_filter {
            if !rls.matches_tuple(&tuple) {
                continue;
            }
        }
        out.push(tuple);
    }

    let first_sha = out
        .first()
        .map(|t| t.evidence_sha256.as_str())
        .unwrap_or("");
    action = action.with_policy(PolicyDecision::Allow);
    emit_fdw_audit(
        hooks,
        waits,
        &trace_id,
        &caller,
        fdw_id,
        "ok",
        serde_json::json!({
            "target": target,
            "returned": out.len(),
        }),
        first_sha,
        &action,
    );
    record_fdw_obs(obs, &trace_id, fdw_id, &caller.caller_id, "ok", started, None);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn emit_fdw_audit(
    hooks: &HookChain,
    waits: &KernelWaitRegistry,
    trace_id: &str,
    caller: &CallerIdentity,
    fdw_id: &str,
    outcome: &str,
    delta: serde_json::Value,
    evidence_sha256: &str,
    action: &ActionEnvelope,
) {
    let _guard = waits.enter(KernelWaitEventId::AuditEmit);
    let _errs = hooks.run_emit_audit(&AuditEnvelope {
        trace_id: trace_id.to_string(),
        caller: caller.clone(),
        domain: "IN_AGENT".to_string(),
        operation: "fdw_scan".to_string(),
        target: fdw_id.to_string(),
        outcome: outcome.to_string(),
        before_after_delta: Some(delta),
        evidence_sha256: evidence_sha256.to_string(),
        recorded_at: Utc::now().to_rfc3339(),
        action: Some(action.clone()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_body_sdk::{
        ClientAuthHook, FdwScanState, HookRegistration, ObjectAccessHook, RowFilterPredicate,
        TransportKind,
    };

    struct DummyScanState {
        tuples: Vec<EvidenceTuple>,
        done: bool,
    }

    impl FdwScanState for DummyScanState {
        fn iterate_scan(&mut self, _batch_size: usize) -> anyhow::Result<Vec<EvidenceTuple>> {
            if self.done {
                return Ok(Vec::new());
            }
            self.done = true;
            Ok(std::mem::take(&mut self.tuples))
        }

        fn end_scan(&mut self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    struct MultiTypeFdw {
        types: &'static [&'static str],
        tuples: Vec<EvidenceTuple>,
    }

    impl FdwRoutine for MultiTypeFdw {
        fn fdw_id(&self) -> &'static str {
            "fdw:test_p0_19"
        }

        fn supported_types(&self) -> &'static [&'static str] {
            self.types
        }

        fn explain_source(&self, _ctx: &ProbeContext) -> FdwSourceHealth {
            FdwSourceHealth {
                healthy: true,
                degraded_reason: None,
                missing_deps: vec![],
            }
        }

        fn begin_scan(
            &self,
            _target: Option<&str>,
            _ctx: &ProbeContext,
        ) -> anyhow::Result<Box<dyn FdwScanState>> {
            Ok(Box::new(DummyScanState {
                tuples: self.tuples.clone(),
                done: false,
            }))
        }

        fn poll_drift(
            &self,
            _cursor: Option<&str>,
            _ctx: &ProbeContext,
        ) -> anyhow::Result<(Vec<EvidenceTuple>, Option<String>)> {
            Ok((vec![], None))
        }
    }

    struct DenySecretAndRlsHook;

    impl ObjectAccessHook for DenySecretAndRlsHook {
        fn hook_id(&self) -> &'static str {
            "hook:test_p0_19"
        }

        fn authorize(&self, ctx: &ObjectAccessContext) -> anyhow::Result<AccessVerdict> {
            if ctx.entity_type == "entity:secret" {
                return Ok(AccessVerdict::Deny {
                    reason: "secret entity denied".to_string(),
                });
            }
            Ok(AccessVerdict::AllowWithRls(RowFilterPredicate {
                env: Some("prod".to_string()),
                ..Default::default()
            }))
        }
    }

    struct AllowAllAuth;

    impl ClientAuthHook for AllowAllAuth {
        fn hook_id(&self) -> &'static str {
            "auth:test_allow"
        }

        fn authenticate(&self, _ctx: &ClientAuthContext) -> anyhow::Result<AuthVerdict> {
            Ok(AuthVerdict::Allow(CallerIdentity::default()))
        }
    }

    #[test]
    fn test_p0_19_fdw_blocks_host_label_spoofing_and_checks_all_supported_types() {
        let mut hooks = HookChain::new();
        hooks.register(HookRegistration::ClientAuth(Arc::new(AllowAllAuth)));
        hooks.register(HookRegistration::ObjectAccess(Arc::new(DenySecretAndRlsHook)));

        let waits = KernelWaitRegistry::new();
        let auth_ctx = ClientAuthContext {
            transport: TransportKind::Cli,
            cert: None,
            bearer_token: None,
            method: "cli".to_string(),
            path: "fdw".to_string(),
            is_loopback: true,
            is_read_only: true,
        };

        // 1. supported_types 第 2 个是受限类型 entity:secret，必须被拒绝（不可仅检查 first()）
        let mut fdws1: BTreeMap<String, Arc<dyn FdwRoutine>> = BTreeMap::new();
        fdws1.insert(
            "fdw:test_p0_19".to_string(),
            Arc::new(MultiTypeFdw {
                types: &["entity:public", "entity:secret"],
                tuples: vec![],
            }),
        );
        let mut ctx1 = ProbeContext::default();
        let err = scan_fdw_inner(
            &fdws1,
            &hooks,
            &waits,
            None,
            "fdw:test_p0_19",
            Some("t"),
            &mut ctx1,
            &auth_ctx,
        )
        .expect_err("second supported_type entity:secret must be denied");
        assert!(err.to_string().contains("ACCESS_DENIED"), "unexpected err: {}", err);

        // 2. 调用方在 ctx.params 伪造 host_label:env=prod 不得绕过 RLS 过滤
        let tuple = EvidenceTuple {
            evidence_id: "ev-1".to_string(),
            host_id: "host-a".to_string(),
            host_labels: BTreeMap::new(),
            entity_type: "entity:public".to_string(),
            entity_id: "e1".to_string(),
            source_ext: "ext:demo".to_string(),
            evidence_tier: "L1_EXPLICIT".to_string(),
            collected_at: "2026-12-18T00:00:00Z".to_string(),
            ttl_sec: 30,
            payload: serde_json::json!({}),
            redacted: false,
            evidence_sha256: String::new(),
        };
        let mut fdws2: BTreeMap<String, Arc<dyn FdwRoutine>> = BTreeMap::new();
        fdws2.insert(
            "fdw:test_p0_19".to_string(),
            Arc::new(MultiTypeFdw {
                types: &["entity:public"],
                tuples: vec![tuple],
            }),
        );
        let mut ctx2 = ProbeContext::default();
        ctx2.params.insert("host_label:env".to_string(), "prod".to_string());
        let rows = scan_fdw_inner(
            &fdws2,
            &hooks,
            &waits,
            None,
            "fdw:test_p0_19",
            Some("t"),
            &mut ctx2,
            &auth_ctx,
        )
        .expect("probe should succeed and filter out unlabelled tuple");
        assert!(
            rows.is_empty(),
            "spoofed host_label:env=prod from ctx.params must NOT satisfy RLS"
        );
    }

    struct TrustedEnvLabelHook;

    impl agent_body_sdk::PlannerRewriteHook for TrustedEnvLabelHook {
        fn hook_id(&self) -> &'static str {
            "hook:test_trusted_labels"
        }

        fn priority(&self) -> i32 {
            10
        }

        fn fail_policy(&self) -> agent_body_sdk::FailPolicy {
            agent_body_sdk::FailPolicy::FailClosed
        }

        fn rewrite_search_plan(
            &self,
            _plan: &mut agent_body_sdk::SearchPlan,
            _caller: &CallerIdentity,
        ) -> anyhow::Result<PlanRewriteVerdict> {
            Ok(PlanRewriteVerdict::Proceed)
        }

        fn rewrite_probe_context(
            &self,
            ctx: &mut ProbeContext,
        ) -> anyhow::Result<PlanRewriteVerdict> {
            ctx.params
                .insert("host_label:env".to_string(), "prod".to_string());
            Ok(PlanRewriteVerdict::Modified)
        }
    }

    #[test]
    fn test_fdw_stamps_trusted_planner_rewrite_host_labels_for_rls() {
        let mut hooks = HookChain::new();
        hooks.register(HookRegistration::ClientAuth(Arc::new(AllowAllAuth)));
        hooks.register(HookRegistration::ObjectAccess(Arc::new(DenySecretAndRlsHook)));
        hooks.register(HookRegistration::PlannerRewrite(Arc::new(
            TrustedEnvLabelHook,
        )));

        let waits = KernelWaitRegistry::new();
        let auth_ctx = ClientAuthContext {
            transport: TransportKind::Cli,
            cert: None,
            bearer_token: None,
            method: "cli".to_string(),
            path: "fdw".to_string(),
            is_loopback: true,
            is_read_only: true,
        };

        let tuple = EvidenceTuple {
            evidence_id: "ev-trusted-1".to_string(),
            host_id: "host-a".to_string(),
            host_labels: BTreeMap::new(),
            entity_type: "entity:public".to_string(),
            entity_id: "e1".to_string(),
            source_ext: "ext:demo".to_string(),
            evidence_tier: "L1_EXPLICIT".to_string(),
            collected_at: "2026-12-18T00:00:00Z".to_string(),
            ttl_sec: 30,
            payload: serde_json::json!({}),
            redacted: false,
            evidence_sha256: String::new(),
        };
        let mut fdws: BTreeMap<String, Arc<dyn FdwRoutine>> = BTreeMap::new();
        fdws.insert(
            "fdw:test_trusted".to_string(),
            Arc::new(MultiTypeFdw {
                types: &["entity:public"],
                tuples: vec![tuple],
            }),
        );
        let mut ctx = ProbeContext::default();
        // 调用方尝试伪造额外标签，必须在前置剥离
        ctx.params
            .insert("host_label:tenant_id".to_string(), "evil".to_string());
        let rows = scan_fdw_inner(
            &fdws,
            &hooks,
            &waits,
            None,
            "fdw:test_trusted",
            Some("t"),
            &mut ctx,
            &auth_ctx,
        )
        .expect("trusted planner hook labels should pass RLS");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].host_labels.get("env").map(String::as_str), Some("prod"));
        assert!(!rows[0].host_labels.contains_key("tenant_id"));
    }
}
