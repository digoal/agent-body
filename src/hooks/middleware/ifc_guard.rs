//! 双标签 IFC 污点守卫与输出凭据脱敏中间件（`ifc_guard` / `ifc_output_scrub` · RFC 24 / v1.4 B2）
//!
//! - `Pre`: 拦截出站参数中的明文凭据、`secret_ref://` 越域/越头句柄、以及违背双标签信息流格策略的数据流（Fail-Closed）。
//! - `Post`: 确定性擦除上游工具返回文本中的已注册明文凭据（替换为 `secret_ref://REDACTED`）。

use std::sync::Arc;

use serde_json::{json, Value};

use crate::body::ifc_vault::{
    evaluate_information_flow, BoundarySecretVault, Confidentiality, FlowDecision, Integrity,
    SinkPolicy, TaintLabel, SECRET_REF_PREFIX,
};
use crate::hooks::bus::{
    BusContext, BusInvocation, BusVerdict, MiddlewareOutcome, MiddlewarePhase, ReflexMiddleware,
};

/// `Pre` 阶段：IFC 双标签信息流与 `secret_ref://` Vault 出站守卫
pub struct IfcGuardMiddleware {
    vault: Arc<BoundarySecretVault>,
}

impl IfcGuardMiddleware {
    pub fn new(vault: Arc<BoundarySecretVault>) -> Self {
        Self { vault }
    }

    fn extract_args(payload: &Value) -> &Value {
        if let Some(args) = payload.get("arguments") {
            return args;
        }
        if let Some(args) = payload.get("toolCall").and_then(|tc| tc.get("args")) {
            return args;
        }
        payload
    }

    fn extract_domain(args: &Value) -> Option<String> {
        for key in ["domain", "host", "target_domain"] {
            if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        for key in ["url", "endpoint", "target_url"] {
            if let Some(raw) = args.get(key).and_then(|v| v.as_str()) {
                if let Ok(parsed) = reqwest::Url::parse(raw.trim()) {
                    if let Some(host) = parsed.host_str() {
                        return Some(host.to_string());
                    }
                }
            }
        }
        None
    }

    fn extract_header(args: &Value) -> Option<String> {
        for key in ["header", "target_header", "auth_header"] {
            if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        None
    }

    fn find_secret_refs(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(s) => {
                if let Some(idx) = s.find(SECRET_REF_PREFIX) {
                    let tail = &s[idx..];
                    let handle: String = tail
                        .chars()
                        .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | ',' | ')' | ']'))
                        .collect();
                    if handle != "secret_ref://REDACTED" && handle.len() > SECRET_REF_PREFIX.len() {
                        out.push(handle);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    Self::find_secret_refs(item, out);
                }
            }
            Value::Object(map) => {
                for v in map.values() {
                    Self::find_secret_refs(v, out);
                }
            }
            _ => {}
        }
    }

    fn infer_sink_policy(target: &str, args: &Value) -> SinkPolicy {
        if let Some(explicit) = args.get("_ifc_sink").and_then(|v| v.as_str()) {
            return match explicit.trim().to_ascii_lowercase().as_str() {
                "public_egress" => SinkPolicy::public_egress(),
                "l3_execution" => SinkPolicy::l3_execution(),
                "internal_log" => SinkPolicy::internal_log(),
                _ => SinkPolicy::l2_execution(),
            };
        }
        let lower_target = target.to_ascii_lowercase();
        let lower_args = args.to_string().to_ascii_lowercase();
        let is_egress = ["url", "http://", "https://", "curl", "fetch", "egress", "send", "webhook"]
            .iter()
            .any(|k| lower_target.contains(k) || lower_args.contains(k));
        if is_egress {
            SinkPolicy::public_egress()
        } else {
            SinkPolicy::l2_execution()
        }
    }

    fn extract_taint_label(args: &Value) -> Option<TaintLabel> {
        let obj = args.get("_ifc_taint")?.as_object()?;
        let conf = match obj
            .get("confidentiality")
            .and_then(|v| v.as_str())
            .unwrap_or("public")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "secret" => Confidentiality::Secret,
            "internal" => Confidentiality::Internal,
            _ => Confidentiality::Public,
        };
        let integrity = match obj
            .get("integrity")
            .and_then(|v| v.as_str())
            .unwrap_or("trusted_user")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "untrusted_external" | "untrusted" => Integrity::UntrustedExternal,
            "trusted_system" | "system" => Integrity::TrustedSystem,
            _ => Integrity::TrustedUser,
        };
        let origin = obj
            .get("origin")
            .and_then(|v| v.as_str())
            .unwrap_or("gateway_arg")
            .to_string();
        Some(TaintLabel {
            confidentiality: conf,
            integrity,
            origin,
        })
    }
}

impl ReflexMiddleware for IfcGuardMiddleware {
    fn name(&self) -> &'static str {
        "ifc_guard"
    }

    fn phase(&self) -> MiddlewarePhase {
        MiddlewarePhase::Pre
    }

    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome {
        let args = Self::extract_args(&inv.payload);

        // 1. 禁止已登记明文凭据出现在出站参数中（Fail-Closed）
        let serialized = serde_json::to_string(&inv.payload).unwrap_or_default();
        if self.vault.scrub_context_payload(&serialized) != serialized {
            ctx.metadata
                .insert("ifc_blocked".to_string(), json!("plaintext_secret"));
            return MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
                code: "IFC_SECRET_EGRESS_BLOCKED".to_string(),
                reason: format!(
                    "Plaintext secret detected in outbound arguments for `{}`",
                    inv.target
                ),
                recovery_hint: "Replace plaintext secrets with opaque `secret_ref://<key>` handles bound to an allowlisted domain and header.".to_string(),
            });
        }

        // 2. 若参数引用 `secret_ref://<key>`，强制核验域名与请求头白名单（零 DNS）
        let mut refs = Vec::new();
        Self::find_secret_refs(args, &mut refs);
        if !refs.is_empty() {
            let domain = Self::extract_domain(args).unwrap_or_default();
            let header = Self::extract_header(args).unwrap_or_else(|| "authorization".to_string());
            for secret_ref in refs {
                if let Err(err) = self.vault.resolve_for_egress(&secret_ref, &domain, &header) {
                    ctx.metadata
                        .insert("ifc_blocked".to_string(), json!("vault_egress_denied"));
                    return MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
                        code: "IFC_VAULT_EGRESS_DENIED".to_string(),
                        reason: format!("Vault egress check failed for `{}`: {}", inv.target, err),
                        recovery_hint: "Ensure the `secret_ref://<key>` handle exists and both target `domain`/`url` and `header` match its strict allowlist.".to_string(),
                    });
                }
            }
        }

        // 3. 双标签 IFC 格裁决（秘密性违反不可被 confirmed 覆盖）
        if let Some(source_label) = Self::extract_taint_label(args) {
            let sink = Self::infer_sink_policy(&inv.target, args);
            let confirmed = args
                .get("_ifc_confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match evaluate_information_flow(&source_label, &sink, confirmed) {
                FlowDecision::Allow => {
                    ctx.metadata
                        .insert("ifc_allowed".to_string(), json!(true));
                }
                FlowDecision::RequireConfirm { reason } => {
                    ctx.metadata
                        .insert("ifc_blocked".to_string(), json!("integrity_confirm"));
                    return MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
                        code: "IFC_CONFIRM_REQUIRED".to_string(),
                        reason,
                        recovery_hint: "Sanitize untrusted input or re-invoke with explicit human confirmation (`_ifc_confirmed: true`).".to_string(),
                    });
                }
                FlowDecision::Deny { code, reason } => {
                    ctx.metadata
                        .insert("ifc_blocked".to_string(), json!(code.clone()));
                    return MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
                        code,
                        reason,
                        recovery_hint: "Remove secret/tainted data from public egress or route through an authorized internal sink.".to_string(),
                    });
                }
            }
        }

        MiddlewareOutcome::Continue
    }
}

/// `Post` 阶段：出站响应凭据擦除中间件（将已注册明文密钥替换为 `secret_ref://REDACTED`）
pub struct IfcOutputScrubMiddleware {
    vault: Arc<BoundarySecretVault>,
}

impl IfcOutputScrubMiddleware {
    pub fn new(vault: Arc<BoundarySecretVault>) -> Self {
        Self { vault }
    }
}

impl ReflexMiddleware for IfcOutputScrubMiddleware {
    fn name(&self) -> &'static str {
        "ifc_output_scrub"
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
        let scrubbed = self.vault.scrub_context_payload(&raw_text);
        if scrubbed != raw_text {
            ctx.metadata
                .insert("response_text".to_string(), Value::String(scrubbed));
            ctx.metadata
                .insert("ifc_scrubbed".to_string(), json!(true));
            return MiddlewareOutcome::Annotate(
                "[IFC] Redacted registered secret material from upstream response.".to_string(),
            );
        }
        MiddlewareOutcome::Continue
    }
}
