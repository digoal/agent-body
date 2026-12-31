use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Value};

use crate::api::mcp_gateway::{jsonrpc_ok_str, ManagedUpstream, McpGatewayServer};
use crate::ecosystem::gene_pack_tx::{
    strip_ephemeral_auth_fields, RealityPreDecision, RealityTransactionEngine, RealityTxRequest,
};
use crate::ecosystem::graph_projector::GatewayGraphProjector;
use crate::hooks::bus::{
    BrainConnector, BusContext, BusInvocation, BusPrimitive, BusVerdict, MiddlewareOutcome,
    ReflexMiddleware,
};
use crate::hooks::connectors::{McpGatewayConnector, GATEWAY_PDP_NAMESPACE};
use crate::hooks::change_window::{evaluate_change_window_and_record, ChangeWindowAction};
use crate::hooks::idempotency_guard::{
    acquire_in_flight_lock, is_mutating_tool, record_execution_outcome,
    record_execution_outcome_with_summary_at, IdempotencyCheckInput, IdempotencyDecision,
};
use crate::hooks::temporal_policy::{
    default_policy_state_dir, evaluate_and_record_temporal_policy, load_policy_state,
};
use crate::hooks::middleware::{
    CapabilityAuditMiddleware, DualAuditMiddleware, IfcGuardMiddleware, PdpGuardMiddleware,
};

impl McpGatewayServer {
    fn run_pre_middlewares(
        &self,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        connector: &McpGatewayConnector,
        t0: Instant,
    ) -> Option<Value> {
        let pdp_mw = PdpGuardMiddleware::new(Arc::clone(&self.pdp_engine))
            .with_namespace(GATEWAY_PDP_NAMESPACE)
            .with_admin_frozen(self.admin_frozen)
            .with_default_autonomy(self.max_autonomy);
        let ifc_mw = IfcGuardMiddleware::new(Arc::clone(&self.vault));
        let pre_mws: [&dyn ReflexMiddleware; 3] = [&pdp_mw, &ifc_mw, self.trajectory.as_ref()];
        for mw in pre_mws {
            match mw.handle(ctx, inv) {
                MiddlewareOutcome::Continue => {}
                MiddlewareOutcome::Annotate(note) if !note.trim().is_empty() => {
                    ctx.annotations.push(note);
                }
                MiddlewareOutcome::Annotate(_) => {}
                MiddlewareOutcome::ShortCircuit(verdict) => {
                    return Some(self.short_circuit_deny(ctx, inv, connector, verdict, mw.name(), t0));
                }
            }
        }
        None
    }

    pub(super) fn handle_upstream_call(
        &self,
        managed: &ManagedUpstream,
        tool_name: &str,
        arguments: Value,
    ) -> Value {
        let t0 = Instant::now();
        let (client_id, identity) = self.current_identity();
        let connector = McpGatewayConnector::new(client_id, identity);
        let decode_input = json!({
            "upstream": managed.cfg.name,
            "tool": tool_name,
            "arguments": arguments,
        });
        let inv = match connector.decode(&decode_input) {
            Ok(i) => i,
            Err(err) => {
                return connector
                    .encode(&BusVerdict::Deny {
                        code: "GATEWAY_DECODE_ERROR".to_string(),
                        reason: err.to_string(),
                        recovery_hint: "Ensure `name` uses `<upstream>__<tool>` and valid JSON arguments.".to_string(),
                    })
                    .unwrap_or_else(|_| json!({ "isError": true, "content": [{ "type": "text", "text": err.to_string() }] }));
            }
        };

        let mut ctx = BusContext::new("mcp_gateway_call");
        ctx.metadata.insert("upstream".to_string(), json!(managed.cfg.name));

        // 1. 供应链准入 Fail-Closed 门禁
        let admission = self.ensure_upstream_admission(managed);
        if !admission.outcome.admitted {
            let verdict = BusVerdict::Deny {
                code: "SUPPLY_CHAIN_QUARANTINED".to_string(),
                reason: admission.outcome.reason,
                recovery_hint: admission.outcome.recovery_hint,
            };
            return self.short_circuit_deny(&mut ctx, &inv, &connector, verdict, "supply_chain", t0);
        }

        // 仅信任已钉扎且通过准入的工具名及 inputSchema 中显式声明为 boolean 的 dry_run 参数
        let Some(tool_entry) = admission
            .tools
            .iter()
            .find(|t| t.get("name").and_then(|v| v.as_str()) == Some(tool_name))
        else {
            let verdict = BusVerdict::Deny {
                code: "UPSTREAM_TOOL_UNADMITTED".to_string(),
                reason: format!(
                    "Tool `{tool_name}` on upstream `{}` is not in the admitted/pinned tools/list.",
                    managed.cfg.name
                ),
                recovery_hint: "Re-pin the upstream capability digest after reviewing the updated tools/list.".to_string(),
            };
            return self.short_circuit_deny(&mut ctx, &inv, &connector, verdict, "supply_chain", t0);
        };
        let tool_supports_dry_run = match tool_entry
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .and_then(|p| p.get("dry_run"))
            .and_then(|d| d.get("type"))
        {
            Some(Value::String(ty)) => ty == "boolean",
            Some(Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some("boolean")),
            _ => false,
        };
        if tool_supports_dry_run {
            ctx.metadata.insert("tool_supports_dry_run".to_string(), json!(true));
        }

        // 2. Pre 阶段：PDP -> IFC -> TrajectoryGuard（任一 ShortCircuit 立即阻断）
        if let Some(deny) = self.run_pre_middlewares(&mut ctx, &inv, &connector, t0) {
            return deny;
        }

        let caller_scope = if !inv.identity.agent_id.trim().is_empty() {
            inv.identity.agent_id.clone()
        } else {
            inv.identity.client.clone()
        };
        let brain_client = inv.identity.client.clone();

        // 2.2. Wave 5 (RFC 30 REQ-1 / REQ-2): 时序单调最小权限与变更冻结窗口守卫（默认关闭，按需启用）
        if self.host_cfg.runtime.temporal_policy_enabled {
            let policy_dir = default_policy_state_dir(&self.host_cfg);
            if let Some(state) = load_policy_state(&policy_dir, &self.session_id) {
                let cap = format!("{}:{}", managed.cfg.name, tool_name);
                let eval = evaluate_and_record_temporal_policy(
                    &self.storage,
                    &state,
                    &cap,
                    &brain_client,
                    chrono::Utc::now(),
                );
                if !eval.decision.is_allowed() {
                    let verdict = BusVerdict::Deny {
                        code: "TEMPORAL_POLICY_DENIED".to_string(),
                        reason: eval.reason,
                        recovery_hint: "Session capability scope or temporal window forbids this call.".to_string(),
                    };
                    return self.short_circuit_deny(
                        &mut ctx,
                        &inv,
                        &connector,
                        verdict,
                        "temporal_policy_guard",
                        t0,
                    );
                }
            }
        }
        if !self.host_cfg.runtime.change_freeze_windows.is_empty()
            && is_mutating_tool(tool_name, &arguments)
        {
            let qtool = format!("{}__{}", managed.cfg.name, tool_name);
            let win_dec = evaluate_change_window_and_record(
                &self.storage,
                &self.host_cfg.runtime.change_freeze_windows,
                &qtool,
                &brain_client,
                chrono::Utc::now(),
            );
            match win_dec.action {
                ChangeWindowAction::Block => {
                    let verdict = BusVerdict::Deny {
                        code: "CHANGE_WINDOW_FROZEN".to_string(),
                        reason: win_dec.reason,
                        recovery_hint: "Retry outside the configured change freeze window or enqueue a HITL approval request.".to_string(),
                    };
                    return self.short_circuit_deny(
                        &mut ctx,
                        &inv,
                        &connector,
                        verdict,
                        "change_window_guard",
                        t0,
                    );
                }
                ChangeWindowAction::Warn => {
                    ctx.annotations.push(format!("change_window_warn={}", win_dec.reason));
                }
                ChangeWindowAction::Allow => {}
            }
        }
        if is_mutating_tool(tool_name, &arguments) {
            let qtool = format!("{}__{}", managed.cfg.name, tool_name);
            let lease_gate = crate::body::employee_lease::check_bound_employee_lease_gate(
                &self.storage,
                Some(inv.identity.agent_id.as_str()),
                &qtool,
                true,
            );
            if let crate::body::employee_lease::EmployeeLeaseGateOutcome::Deny {
                code,
                reason,
                ..
            } = lease_gate
            {
                let verdict = BusVerdict::Deny {
                    code: code.to_string(),
                    reason,
                    recovery_hint: "Grant or renew an active L1_AUTONOMIC/L2_SUPERVISED employee lease before invoking mutating tools.".to_string(),
                };
                return self.short_circuit_deny(
                    &mut ctx,
                    &inv,
                    &connector,
                    verdict,
                    "employee_lease_gate",
                    t0,
                );
            }
        }

        // 2.25. RFC 27 现实与行动代数 Pre-Flight（R0 只读直通 / R1 预演证据 / R2 Saga 补偿计划 / R3 载荷绑定审批与污点熔断）
        let session_tainted =
            RealityTransactionEngine::is_session_tainted(&self.host_cfg, &self.session_id);
        let ticket_ref_owned = arguments
            .get("ticket_ref")
            .and_then(Value::as_str)
            .map(str::to_string);
        let tx_req = RealityTxRequest {
            session_id: &self.session_id,
            upstream: &managed.cfg.name,
            tool_name,
            arguments: &arguments,
            agent_id: &inv.identity.agent_id,
            brain_client: &brain_client,
            session_tainted,
            ticket_ref: ticket_ref_owned.as_deref(),
        };
        let mut is_stage_only = false;
        let reality_pre_opt = if !self.reality_tx.is_empty() {
            let decision = self.reality_tx.evaluate_pre(&self.storage, &tx_req);
            match &decision {
                RealityPreDecision::Block {
                    pack_id,
                    rule_id,
                    tier,
                    code,
                    reason,
                    prescription,
                } => {
                    let verdict = BusVerdict::Deny {
                        code: code.clone(),
                        reason: format!("[GenePack:{pack_id}/{rule_id}][{}] {reason}", tier.as_str()),
                        recovery_hint: prescription.clone(),
                    };
                    return self.short_circuit_deny(
                        &mut ctx,
                        &inv,
                        &connector,
                        verdict,
                        "reality_tx_guard",
                        t0,
                    );
                }
                RealityPreDecision::Allow {
                    tier,
                    matched_pack_id,
                    matched_rule_id,
                    is_stage_only: stage_flag,
                    staged_target,
                    saga_plan,
                    consumed_approval_hash,
                } => {
                    is_stage_only = *stage_flag;
                    if let (Some(pid), Some(rid)) = (matched_pack_id, matched_rule_id) {
                        ctx.annotations
                            .push(format!("gene_pack={pid}/{rid} tier={}", tier.as_str()));
                    }
                    if *stage_flag {
                        ctx.annotations.push(format!(
                            "reality_stage_recorded={}",
                            staged_target.as_deref().unwrap_or("default")
                        ));
                    }
                    if let Some(plan) = saga_plan {
                        ctx.annotations
                            .push(format!("reality_saga_id={}", plan.saga_id));
                    }
                    if let Some(tok_hash) = consumed_approval_hash {
                        ctx.annotations.push(format!(
                            "reality_r3_approval_bound={}",
                            &tok_hash[..12.min(tok_hash.len())]
                        ));
                    }
                }
            }
            Some(decision)
        } else {
            None
        };

        // 剥离一次性带外审批令牌，绝不将 approval_token 转发给第三方上游 MCP 进程
        let forward_args = strip_ephemeral_auth_fields(&arguments);

        // 2.5. 幂等去重守卫：仅对潜在写副作用工具查重，只读/readOnlyHint/dry_run/R1 预演零开销豁免
        let tool_is_readonly_hint = tool_entry
            .get("annotations")
            .and_then(|a| a.get("readOnlyHint"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let idem_args = (!is_stage_only
            && !tool_is_readonly_hint
            && is_mutating_tool(tool_name, &forward_args))
        .then(|| forward_args.clone());
        if let Some(ref guarded_args) = idem_args {
            let idem_in = IdempotencyCheckInput::new(
                &managed.cfg.name,
                tool_name,
                guarded_args,
                &caller_scope,
            )
            .with_brain_client(&brain_client);
            if let IdempotencyDecision::Block {
                code,
                reason,
                retry_after_secs,
                fingerprint,
                ..
            } = acquire_in_flight_lock(&self.storage, &idem_in)
            {
                let verdict = BusVerdict::Deny {
                    code,
                    reason,
                    recovery_hint: format!(
                        "Duplicate mutating call suppressed within idempotency window; retry after {retry_after_secs}s or supply a new idempotency_key (fp={}).",
                        &fingerprint[..12.min(fingerprint.len())]
                    ),
                };
                return self.short_circuit_deny(
                    &mut ctx,
                    &inv,
                    &connector,
                    verdict,
                    "idempotency_guard",
                    t0,
                );
            }
        }

        // 3. 转发上游 MCP tools/call
        let mut upstream_result = match managed.transport.call_tool(tool_name, forward_args) {
            Ok(val) => val,
            Err(err) => {
                if let Some(ref guarded_args) = idem_args {
                    let idem_in = IdempotencyCheckInput::new(
                        &managed.cfg.name,
                        tool_name,
                        guarded_args,
                        &caller_scope,
                    )
                    .with_brain_client(&brain_client);
                    if let Err(idem_err) = record_execution_outcome(&self.storage, &idem_in, false)
                    {
                        eprintln!(
                            "[IdempotencyGuard][WARN] 记录失败重试状态异常: {}",
                            idem_err
                        );
                    }
                }
                let verdict = BusVerdict::Deny {
                    code: "UPSTREAM_RPC_ERROR".to_string(),
                    reason: format!("Upstream `{}` call to `{}` failed: {}", managed.cfg.name, tool_name, err),
                    recovery_hint: "Check upstream MCP process health and tool arguments.".to_string(),
                };
                return self.short_circuit_deny(&mut ctx, &inv, &connector, verdict, "upstream_rpc", t0);
            }
        };

        // 3.5. RFC 27 Post-Flight：Reality FDW 图谱投影 + OutcomeVerifier 后置断言与 WorkOrderReceipt 回执锚定
        let mut is_err = upstream_result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !self.reality_tx.is_empty() {
            if !is_err {
                match GatewayGraphProjector::project_response(
                    self.reality_tx.packs(),
                    &self.storage,
                    &managed.cfg.name,
                    tool_name,
                    &upstream_result,
                    &brain_client,
                ) {
                    Ok(proj) if proj.nodes_upserted > 0 || proj.edges_upserted > 0 => {
                        ctx.annotations.push(format!(
                            "reality_fdw_projected=nodes:{},edges:{}",
                            proj.nodes_upserted, proj.edges_upserted
                        ));
                    }
                    Ok(_) => {}
                    Err(err) => {
                        eprintln!("[RealityFDW][WARN] 图谱投影异常: {}", err);
                    }
                }
            }
            if let Some(ref pre_decision) = reality_pre_opt {
                let raw_text = extract_mcp_result_text(&upstream_result).unwrap_or_default();
                let post = self.reality_tx.verify_post_outcome(
                    &self.storage,
                    &tx_req,
                    pre_decision,
                    &raw_text,
                    is_err,
                );
                if !post.verified {
                    is_err = true;
                    if let Some(obj) = upstream_result.as_object_mut() {
                        obj.insert("isError".to_string(), json!(true));
                    }
                    if !post.violations.is_empty() {
                        ctx.annotations.push(format!(
                            "reality_outcome_violation={}",
                            post.violations.join(" | ")
                        ));
                    }
                }
                if let Some(ref receipt) = post.work_receipt {
                    ctx.annotations
                        .push(format!("work_receipt_id={}", receipt.receipt_id));
                    if let Some(obj) = upstream_result.as_object_mut() {
                        obj.insert("workReceiptId".to_string(), json!(receipt.receipt_id));
                        obj.insert(
                            "workReceiptSha256".to_string(),
                            json!(receipt.body_sha256),
                        );
                    }
                }
            }
        }

        // 4. Post 阶段：逐项执行 IFC 输出凭据擦除 -> Fail-Open 输出蒸馏（保留多段 content 数组）
        if let Some(ref guarded_args) = idem_args {
            let idem_in = IdempotencyCheckInput::new(
                &managed.cfg.name,
                tool_name,
                guarded_args,
                &caller_scope,
            )
            .with_brain_client(&brain_client);
            let summary = (!is_err)
                .then(|| extract_mcp_result_text(&upstream_result))
                .flatten();
            if let Err(idem_err) = record_execution_outcome_with_summary_at(
                &self.storage,
                &idem_in,
                !is_err,
                summary.as_deref(),
                chrono::Utc::now().timestamp(),
            ) {
                eprintln!("[IdempotencyGuard][WARN] 提交幂等锁状态异常: {}", idem_err);
            }
        }
        let qualified_tool = format!("{}__{}", managed.cfg.name, tool_name);
        self.apply_post_middlewares_to_result(
            &mut upstream_result,
            &mut ctx,
            &inv,
            is_err,
            Some((&self.host_cfg, &self.session_id, &qualified_tool)),
        );
        attach_gateway_annotations(&mut upstream_result, &ctx);

        // 5. Observe 阶段：记录轨迹 + 双域规范审计（上游返回 isError=true 计入失败/阻断轨迹）
        self.finalize_call(
            &mut ctx,
            &inv,
            is_err,
            "UPSTREAM_TOOL_ERROR",
            "upstream_tool_error",
            extract_mcp_result_text(&upstream_result)
                .unwrap_or_else(|| format!("Upstream `{}` returned isError=true", managed.cfg.name)),
            "Inspect upstream tool output and arguments.",
            t0,
        );
        upstream_result
    }

    pub(super) fn build_native_invocation(&self, tool_name: &str, arguments: &Value) -> (McpGatewayConnector, BusInvocation) {
        let (client_id, identity) = self.current_identity();
        let connector = McpGatewayConnector::new(client_id, identity.clone());
        let trace_id = format!("gw-{}", uuid::Uuid::new_v4().simple());
        let payload = json!({
            "upstream": "native",
            "tool": tool_name,
            "arguments": arguments,
            "toolCall": { "name": tool_name, "args": arguments }
        });
        let inv = BusInvocation::new(
            trace_id,
            format!("mcp_gateway:native:{tool_name}"),
            identity,
            connector.capability_profile(),
            BusPrimitive::Guard,
            tool_name.to_string(),
            payload,
        );
        (connector, inv)
    }

    fn apply_post_middlewares_to_result(
        &self,
        result: &mut Value,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        is_err: bool,
        prompt_guard: Option<(&crate::config::Config, &str, &str)>,
    ) {
        crate::api::mcp_gateway_post::apply_post_middlewares_to_result(
            crate::api::mcp_gateway_post::PostMiddlewareConfig {
                vault: &self.vault,
                distill_max_lines: self.gateway_cfg.distill_max_lines,
                distill_max_bytes: self.gateway_cfg.distill_max_bytes,
                prompt_guard,
            },
            result,
            ctx,
            inv,
            is_err,
        );
    }

    pub(super) fn handle_native_call(
        &self,
        id: Value,
        trimmed: &str,
        tool_name: &str,
        args: Value,
    ) -> Option<String> {
        let t0 = Instant::now();
        let (connector, inv) = self.build_native_invocation(tool_name, &args);
        let mut ctx = BusContext::new("mcp_gateway_call");
        ctx.metadata.insert("upstream".to_string(), json!("native"));

        if let Some(deny) = self.run_pre_middlewares(&mut ctx, &inv, &connector, t0) {
            return jsonrpc_ok_str(id, deny);
        }
        let raw_resp = self.native.handle_message(trimmed)?;
        let Ok(mut resp_val) = serde_json::from_str::<Value>(&raw_resp) else {
            self.record_observe(&mut ctx, &inv, None, None, t0);
            return Some(raw_resp);
        };
        let mut is_err = false;
        if let Some(result_val) = resp_val.get_mut("result") {
            is_err = result_val.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
            self.apply_post_middlewares_to_result(result_val, &mut ctx, &inv, is_err, None);
            attach_gateway_annotations(result_val, &ctx);
        } else if resp_val.get("error").is_some_and(|e| !e.is_null()) {
            is_err = true;
        }
        let err_reason = resp_val
            .get("result")
            .and_then(extract_mcp_result_text)
            .unwrap_or_else(|| format!("Native tool `{tool_name}` returned error"));
        self.finalize_call(
            &mut ctx,
            &inv,
            is_err,
            "NATIVE_TOOL_ERROR",
            "native_tool_error",
            err_reason,
            "Inspect tool arguments and host state.",
            t0,
        );
        serde_json::to_string(&resp_val).ok().or(Some(raw_resp))
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_call(
        &self,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        is_err: bool,
        err_code: &str,
        err_stage: &str,
        err_reason: String,
        recovery_hint: &str,
        t0: Instant,
    ) {
        let supports_dry_run = ctx.metadata.get("tool_supports_dry_run").and_then(Value::as_bool).unwrap_or(false);
        let is_schema_or_param_error = matches!(
            err_code.to_ascii_uppercase().as_str(),
            "INVALID_PARAMS" | "SCHEMA_INVALID" | "MISSING_ARGS"
        );
        self.trajectory
            .record_outcome_with_dry_run_support(inv, is_err && !is_schema_or_param_error, supports_dry_run);
        if is_err {
            crate::hooks::failure_taxonomy::record_classified_failure_with_storage(&self.storage, &inv.identity.client, &inv.target, Some(err_code), &err_reason);
            let kind = if is_schema_or_param_error {
                "dx_contract_ambiguity"
            } else {
                "self_fault"
            };
            crate::feedback::issue_flywheel::record_friction_signal_with_storage_best_effort(
                &self.storage,
                kind,
                "mcp_gateway",
                &inv.target,
                err_stage,
                &err_reason,
            );
        }
        let verdict = is_err.then(|| BusVerdict::Deny {
            code: err_code.to_string(),
            reason: err_reason,
            recovery_hint: recovery_hint.to_string(),
        });
        self.record_observe(ctx, inv, verdict.as_ref(), is_err.then_some(err_stage), t0);
    }

    fn short_circuit_deny(
        &self,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        connector: &McpGatewayConnector,
        verdict: BusVerdict,
        stage: &str,
        t0: Instant,
    ) -> Value {
        if stage != "idempotency_guard" {
            self.trajectory.record_outcome(inv, verdict.is_deny());
        }
        self.record_observe(ctx, inv, Some(&verdict), Some(stage), t0);
        connector.encode(&verdict).unwrap_or_else(|_| json!({ "isError": true }))
    }

    pub(super) fn record_observe(
        &self,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        verdict: Option<&BusVerdict>,
        short_circuited_by: Option<&str>,
        t0: Instant,
    ) {
        let elapsed_us = t0.elapsed().as_micros() as i64;
        ctx.metadata.insert("elapsed_us".to_string(), json!(elapsed_us));
        if let Some(sc) = short_circuited_by {
            ctx.metadata.insert("short_circuited_by".to_string(), json!(sc));
        }
        if let Some(BusVerdict::Deny { code, reason, .. }) = verdict {
            ctx.metadata.insert("verdict_denied".to_string(), json!(true));
            ctx.metadata.insert("deny_code".to_string(), json!(code));
            ctx.metadata.insert("deny_reason".to_string(), json!(reason));
        } else {
            ctx.metadata.insert("verdict_denied".to_string(), json!(false));
        }
        let dual_audit = DualAuditMiddleware::new(self.storage.clone());
        let cap_audit = CapabilityAuditMiddleware::with_sink(Arc::clone(&self.audit_sink));
        let _dual_outcome = dual_audit.handle(ctx, inv);
        let _cap_outcome = cap_audit.handle(ctx, inv);
    }

}

fn attach_gateway_annotations(result: &mut Value, ctx: &BusContext) {
    if ctx.annotations.is_empty() {
        return;
    }
    let Some(obj) = result.as_object_mut() else {
        return;
    };
    obj.insert("gatewayAnnotations".to_string(), json!(ctx.annotations));
    let prefix = ctx.annotations.join("\n");
    if let Some(arr) = obj.get_mut("content").and_then(Value::as_array_mut) {
        if let Some(first_text) = arr.iter_mut().find(|item| {
            item.get("type").and_then(Value::as_str) == Some("text")
                && item.get("text").and_then(Value::as_str).is_some()
        }) {
            if let Some(existing) = first_text.get("text").and_then(Value::as_str) {
                if !existing.starts_with(&prefix) {
                    let combined = format!("{prefix}\n\n{existing}");
                    if let Some(item_obj) = first_text.as_object_mut() {
                        item_obj.insert("text".to_string(), Value::String(combined));
                    }
                }
            }
        }
    }
}


fn extract_mcp_result_text(result: &Value) -> Option<String> {
    if let Some(arr) = result.get("content").and_then(|v| v.as_array()) {
        let texts: Vec<&str> = arr
            .iter()
            .filter_map(|item| {
                if item.get("type").and_then(|v| v.as_str()) == Some("text") {
                    item.get("text").and_then(|v| v.as_str())
                } else {
                    None
                }
            })
            .collect();
        if !texts.is_empty() {
            return Some(texts.join("\n"));
        }
    }
    None
}
