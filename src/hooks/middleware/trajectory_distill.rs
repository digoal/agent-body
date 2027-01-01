//! 前缀轨迹守卫、响应蒸馏与双域审计中间件（RFC 24 / v1.4 B2）
//!
//! - `TrajectoryGuardMiddleware` (`Pre`): 按滑动窗口 `K` 执行 AgentSpec 风格 `Trigger -> Predicate -> Enforcement` 阻断。
//! - `DistillPostMiddleware` (`Post`): Fail-Open 确定性输出蒸馏，降低上游超长工具输出对上下文窗口的污染。
//! - `DualAuditMiddleware` (`Observe`): 零阻断写入 `IN_AGENT`（及阻断态 `OUT_OF_AGENT`）规范审计流。

use std::sync::{Arc, Mutex};

use agent_body_sdk::{sha256_hex, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use serde_json::{json, Value};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::body::pdp_engine::PolicyFallback;
use crate::body::trajectory_guard::TrajectoryGuard;
use crate::hooks::bus::{
    BusContext, BusInvocation, BusVerdict, MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};
use crate::hooks::distill::{distill_output, DistillKind};
use crate::storage::Storage;

/// `Pre` 阶段：前缀轨迹守卫中间件
pub struct TrajectoryGuardMiddleware {
    guard: TrajectoryGuard,
    history: Arc<Mutex<Vec<KernelEventRecord>>>,
    max_history: usize,
}

impl TrajectoryGuardMiddleware {
    pub fn new(guard: TrajectoryGuard) -> Self {
        let max_history = guard.window().saturating_mul(2).max(64);
        Self {
            guard,
            history: Arc::new(Mutex::new(Vec::new())),
            max_history,
        }
    }

    /// 显式压入一条内核轨迹事件（供上游成功/预览或测试注入）
    pub fn record_event(&self, event: KernelEventRecord) {
        let mut buf = self.history.lock().unwrap_or_else(|e| e.into_inner());
        buf.push(event);
        if buf.len() > self.max_history {
            let drain = buf.len() - self.max_history;
            buf.drain(0..drain);
        }
    }

    /// 将一次总线调用结局记入轨迹窗口（默认不信任调用方传入的 `dry_run` 声明）
    pub fn record_outcome(&self, inv: &BusInvocation, denied: bool) {
        self.record_outcome_with_dry_run_support(inv, denied, false);
    }

    /// 将一次总线调用结局记入轨迹窗口；仅当工具元数据显式支持 `dry_run` 且参数为 `true` 时记为 `dry_run`
    pub fn record_outcome_with_dry_run_support(
        &self,
        inv: &BusInvocation,
        denied: bool,
        tool_supports_dry_run: bool,
    ) {
        let args = inv.payload.get("arguments").unwrap_or(&inv.payload);
        let eff_target = Self::effective_target(inv);
        let dry_run = !denied
            && tool_supports_dry_run
            && args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let event_type = if denied {
            "gateway.tool_denied"
        } else if dry_run {
            "gateway.tool_dry_run"
        } else {
            "gateway.tool_allowed"
        };
        let mut action = inv.envelope.clone();
        if denied {
            action.policy = agent_body_sdk::PolicyDecision::Deny {
                reason: "blocked by gateway guard".to_string(),
            };
        }
        let payload = json!({
            "target": eff_target,
            "tool": inv.target,
            "session_id": inv.identity.session_id,
            "dry_run": dry_run,
            "denied": denied,
            "is_error": denied,
        });
        let digest = sha256_hex(payload.to_string().as_bytes());
        let event = KernelEventRecord {
            schema_version: KERNEL_EVENT_SCHEMA_VERSION,
            event_id: format!("gw-evt-{}", uuid::Uuid::new_v4().simple()),
            stream: "gateway".to_string(),
            event_type: event_type.to_string(),
            source_ext: "body.mcp_gateway".to_string(),
            entity_id: Some(eff_target),
            occurred_at: chrono::Utc::now().to_rfc3339(),
            payload,
            evidence_sha256: digest,
            action: Some(action),
        };
        self.record_event(event);
    }

    pub(crate) fn effective_target(inv: &BusInvocation) -> String {
        const RESOURCE_KEYS: &[&str] = &[
            "path",
            "file",
            "file_path",
            "target",
            "resource_id",
            "resource",
            "database",
            "table",
            "key",
            "id",
        ];
        if let Some(args) = inv.payload.get("arguments").and_then(|v| v.as_object()) {
            for key in RESOURCE_KEYS {
                if let Some(val) = args.get(*key).and_then(|v| v.as_str()) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        return format!("{}::{}", inv.target, trimmed);
                    }
                }
            }
        }
        inv.target.clone()
    }

    fn extract_tool_action(inv: &BusInvocation) -> String {
        if let Some((_, tool)) = inv.target.split_once("__") {
            return tool.to_string();
        }
        inv.target.clone()
    }

    fn extract_arg_action(inv: &BusInvocation) -> Option<String> {
        let act = inv
            .payload
            .get("arguments")
            .and_then(|a| a.get("action"))
            .and_then(|v| v.as_str())?;
        let t = act.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    }
}

impl ReflexMiddleware for TrajectoryGuardMiddleware {
    fn name(&self) -> &'static str {
        "trajectory_guard"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Pre
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let tool_action = Self::extract_tool_action(inv);
        let arg_action = Self::extract_arg_action(inv);
        let eff_target = Self::effective_target(inv);
        let tool_supports_dry_run = ctx
            .metadata
            .get("tool_supports_dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let caller_dry_run = inv
            .payload
            .get("arguments")
            .and_then(|a| a.get("dry_run"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let current_sid = inv.identity.session_id.trim();
        let events: Vec<KernelEventRecord> = self
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|ev| {
                if current_sid.is_empty() {
                    return true;
                }
                match ev.payload.get("session_id").and_then(|v| v.as_str()).map(str::trim) {
                    Some(sid) if !sid.is_empty() => sid == current_sid,
                    _ => true,
                }
            })
            .cloned()
            .collect();
        let eval = if tool_supports_dry_run && caller_dry_run {
            self.guard
                .evaluate(&format!("{tool_action}_dry_run"), &eff_target, &events)
        } else {
            let mut primary = self.guard.evaluate(&tool_action, &eff_target, &events);
            if let Some(ref aa) = arg_action {
                if aa != &tool_action {
                    let arg_eval = self.guard.evaluate(aa, &eff_target, &events);
                    if !arg_eval.allowed {
                        let take_arg = match (&primary.fallback, &arg_eval.fallback) {
                            (None, Some(_)) => true,
                            (Some(cur), Some(cand)) => cand.severity() > cur.severity(),
                            _ => primary.allowed,
                        };
                        if take_arg {
                            primary = arg_eval;
                        }
                    }
                }
            }
            primary
        };
        ctx.metadata
            .insert("trajectory_allowed".to_string(), json!(eval.allowed));
        ctx.metadata.insert(
            "trajectory_events_inspected".to_string(),
            json!(eval.events_inspected),
        );
        if eval.allowed {
            return MiddlewareOutcome::Continue;
        }
        let (code, reason, recovery_hint) = match eval.fallback {
            Some(PolicyFallback::DenyWithPrescription {
                code,
                reason,
                prescription,
                safe_alternative,
            }) => (
                code,
                reason,
                format!("{prescription} Safe alternative: {safe_alternative}"),
            ),
            Some(PolicyFallback::EscalateConfirm {
                code,
                reason,
                approval_scope,
            }) => (
                code,
                reason,
                format!("Requires explicit human confirmation for scope `{approval_scope}`."),
            ),
            Some(PolicyFallback::DenyTerminate { code, reason }) => (
                code,
                reason,
                "Repeated denials triggered anti-probing lockout; inspect recent policy violations before retrying.".to_string(),
            ),
            None => (
                "TRAJECTORY_DENY".to_string(),
                format!("Trajectory guard blocked `{}`", inv.target),
                "Run a dry_run or backup checkpoint before retrying.".to_string(),
            ),
        };
        MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
            code,
            reason,
            recovery_hint,
        })
    }
}

/// `Post` 阶段：Fail-Open 确定性输出蒸馏中间件
pub struct DistillPostMiddleware {
    max_lines: usize,
    max_bytes: usize,
}

impl DistillPostMiddleware {
    pub fn new(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            max_lines: max_lines.max(12),
            max_bytes: max_bytes.max(512),
        }
    }
}

impl ReflexMiddleware for DistillPostMiddleware {
    fn name(&self) -> &'static str {
        "distill_post"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Post
    }

    fn handle(&self, ctx: &mut BusContext, _inv: &BusInvocation) -> MiddlewareOutcome {
        let Some(raw_text) = ctx
            .metadata
            .get("response_text")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
        else {
            return MiddlewareOutcome::Continue;
        };
        let exit_code = ctx
            .metadata
            .get("exit_code")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let out = distill_output(
            &raw_text,
            DistillKind::Auto,
            exit_code,
            self.max_lines,
            self.max_bytes,
        );
        if out.distilled {
            let mut distilled_text = out.text;
            if let Some(full_path) = Self::persist_redacted_full_log(&raw_text) {
                let path_str = full_path.to_string_lossy().to_string();
                distilled_text.push_str(&format!(
                    "\n[agent-body gateway-distill: {}B -> {}B | full: {}]",
                    out.raw_bytes, out.out_bytes, path_str
                ));
                ctx.metadata
                    .insert("distill_full_path".to_string(), Value::String(path_str));
            }
            ctx.metadata
                .insert("response_text".to_string(), Value::String(distilled_text));
            ctx.metadata.insert("distilled".to_string(), json!(true));
            ctx.metadata
                .insert("distill_raw_bytes".to_string(), json!(out.raw_bytes));
            ctx.metadata
                .insert("distill_out_bytes".to_string(), json!(out.out_bytes));
        }
        MiddlewareOutcome::Continue
    }
}

impl DistillPostMiddleware {
    fn persist_redacted_full_log(raw_text: &str) -> Option<std::path::PathBuf> {
        use sha2::{Digest, Sha256};
        let cfg = crate::config::Config::load_effective_or_default();
        let dir = cfg.data_dir.join("tmp").join("distill");
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let redacted = crate::scanner::SecretRedactor::redact_preserving_newlines(raw_text);
        let ts = chrono::Utc::now().timestamp_millis();
        let digest = Sha256::digest(redacted.as_bytes());
        let short_hash = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3]
        );
        let path = dir.join(format!("gw_distill_{ts}_{short_hash}.log"));
        if std::fs::write(&path, redacted.as_bytes()).is_err() {
            return None;
        }
        Some(path)
    }
}

/// `Observe` 阶段：双域规范审计中间件（放行写 `IN_AGENT`；安全阻断同步写 `OUT_OF_AGENT`）
pub struct DualAuditMiddleware {
    storage: Storage,
}

impl DualAuditMiddleware {
    pub fn new(storage: Storage) -> Self {
        Self { storage }
    }
}

impl ReflexMiddleware for DualAuditMiddleware {
    fn name(&self) -> &'static str {
        "dual_audit"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Observe
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let denied = ctx
            .metadata
            .get("verdict_denied")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let deny_code = ctx
            .metadata
            .get("deny_code")
            .and_then(|v| v.as_str())
            .unwrap_or("GATEWAY_DENY");
        let deny_reason = ctx
            .metadata
            .get("deny_reason")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let elapsed_us = ctx
            .metadata
            .get("elapsed_us")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let upstream = ctx
            .metadata
            .get("upstream")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        let outcome = if denied { "blocked" } else { "success" };

        let delta = json!({
            "upstream": upstream,
            "target": inv.target,
            "enforcement_tier": inv.capabilities.enforcement_tier().as_str(),
            "denied": denied,
            "deny_code": if denied { Some(deny_code) } else { None },
            "deny_reason": if denied { Some(deny_reason) } else { None },
            "ifc_scrubbed": ctx.metadata.get("ifc_scrubbed").and_then(|v| v.as_bool()).unwrap_or(false),
            "distilled": ctx.metadata.get("distilled").and_then(|v| v.as_bool()).unwrap_or(false),
            "distill_raw_bytes": ctx.metadata.get("distill_raw_bytes"),
            "distill_out_bytes": ctx.metadata.get("distill_out_bytes"),
            "short_circuited_by": ctx.metadata.get("short_circuited_by"),
        });

        let mut in_env = inv.envelope.clone();
        if denied {
            in_env.policy = agent_body_sdk::PolicyDecision::Deny {
                reason: format!("{deny_code}: {deny_reason}"),
            };
        }
        AuditLogger::record_best_effort(
            &self.storage,
            AuditEventInput::in_agent("mcp_gateway", "tool_call", &inv.target)
                .with_trace(&inv.envelope.trace_id)
                .with_target("mcp_gateway_tool", &inv.target)
                .with_outcome(outcome)
                .with_elapsed_us(elapsed_us)
                .with_action(in_env.clone())
                .with_delta(delta.clone()),
        );

        if denied {
            AuditLogger::record_best_effort(
                &self.storage,
                AuditEventInput::out_of_agent(
                    "mcp_gateway_guard",
                    "security",
                    "gateway",
                    deny_code,
                )
                .with_trace(&inv.envelope.trace_id)
                .with_target("mcp_gateway_tool", &inv.target)
                .with_outcome("blocked")
                .with_elapsed_us(elapsed_us)
                .with_action(in_env)
                .with_delta(delta),
            );
        }

        MiddlewareOutcome::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::agent_identity::AgentIdentity;
    use crate::hooks::bus::{BusPrimitive, ClientCapabilityProfile};

    fn make_inv(session_id: &str, target: &str) -> BusInvocation {
        let mut ident = AgentIdentity::anonymous();
        ident.session_id = session_id.to_string();
        BusInvocation::new(
            "tr-test",
            "bus.invoke",
            ident,
            ClientCapabilityProfile::default(),
            BusPrimitive::Guard,
            target,
            json!({ "arguments": {} }),
        )
    }

    #[test]
    fn schema_errors_and_other_sessions_do_not_trigger_lockout() {
        let mw = TrajectoryGuardMiddleware::new(TrajectoryGuard::new(10));

        // 1. 3 次 schema/param 错误不得计入 DENY_BURST_LOCKOUT
        for idx in 0..3 {
            let payload = json!({
                "session_id": "sess-a",
                "error_code": "INVALID_PARAMS",
                "error_kind": "schema",
            });
            mw.record_event(KernelEventRecord {
                schema_version: KERNEL_EVENT_SCHEMA_VERSION,
                event_id: format!("schema-err-{idx}"),
                stream: "gateway".to_string(),
                event_type: "gateway.tool_denied".to_string(),
                source_ext: "body.mcp_gateway".to_string(),
                entity_id: Some("tool_x".to_string()),
                occurred_at: chrono::Utc::now().to_rfc3339(),
                evidence_sha256: sha256_hex(payload.to_string().as_bytes()),
                payload,
                action: None,
            });
        }
        let mut ctx = BusContext::new("test");
        let inv_a = make_inv("sess-a", "safe_read");
        assert!(matches!(mw.handle(&mut ctx, &inv_a), MiddlewareOutcome::Continue));

        // 2. sess-a 连续 3 次真实 deny 后锁定 sess-a，但不得影响 sess-b
        for _ in 0..3 {
            mw.record_outcome(&inv_a, true);
        }
        assert!(matches!(mw.handle(&mut ctx, &inv_a), MiddlewareOutcome::ShortCircuit(_)));
        let inv_b = make_inv("sess-b", "safe_read");
        assert!(matches!(mw.handle(&mut ctx, &inv_b), MiddlewareOutcome::Continue));
    }
}
