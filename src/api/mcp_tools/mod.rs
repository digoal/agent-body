use serde_json::Value;
use anyhow::{bail, Context, Result};
use crate::storage::Storage;


mod body_handlers;
mod core_handlers;
mod infra_handlers;
#[derive(Clone)]
pub struct McpToolRegistry {
    storage: Storage,
    profile: crate::config::McpToolProfile,
    policy: crate::body::PolicyConfig,
}

impl McpToolRegistry {
    pub fn new(storage: Storage) -> Self {
        Self::with_profile(storage, crate::config::McpToolProfile::Full)
    }

    pub fn with_profile(storage: Storage, profile: crate::config::McpToolProfile) -> Self {
        let policy = crate::config::Config::load_effective_or_default().policy;
        Self::with_policy(storage, profile, policy)
    }

    pub fn with_policy(
        storage: Storage,
        profile: crate::config::McpToolProfile,
        policy: crate::body::PolicyConfig,
    ) -> Self {
        Self {
            storage,
            profile,
            policy,
        }
    }

    /// 列出所有按当前 Profile 暴露的 MCP 工具及其标准 JSON Schema
    pub fn list_tools(&self) -> Vec<Value> {
        crate::api::mcp_schemas::tool_schemas_for_profile(self.profile)
    }

    /// 执行具体工具调用（带策略裁决、L2/L3 规范预写审计与双域自动记账）
    pub fn call_tool(&self, name: &str, args: Value) -> Result<String> {
        if !crate::api::mcp_schemas::tool_allowed_in_profile(self.profile, name) {
            bail!(
                "Tool '{}' is not available in MCP profile '{}'",
                name,
                self.profile.as_str()
            );
        }
        if name == "body_state" {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("manifest");
            if !crate::api::mcp_schemas::body_state_action_allowed_in_profile(self.profile, action) {
                let required_hint = if crate::api::mcp_schemas::body_state_action_allowed_in_profile(
                    crate::config::McpToolProfile::Dev,
                    action,
                ) {
                    "switch to 'dev', 'ops' or 'full'"
                } else {
                    "switch to 'ops' or 'full'"
                };
                bail!(
                    "body_state action '{}' is not available in MCP profile '{}' ({})",
                    action,
                    self.profile.as_str(),
                    required_hint
                );
            }
        }

        let target_id = extract_mcp_target_id(&args);
        let (decision, approved_by) = self.enforce_policy(name, &args, &target_id)?;
        let is_high_risk_write = crate::body::classify_mcp_action(name, &args)
            .map(|(_, _, dry_run)| !dry_run)
            .unwrap_or(false)
            && decision.level.rank() >= crate::body::AutonomyLevel::L2Supervised.rank();

        let args_preview = args.clone();
        if is_high_risk_write {
            return self.call_tool_with_write_ahead_audit(
                name,
                &args,
                &args_preview,
                &target_id,
                &decision,
                approved_by.as_deref(),
            );
        }

        let t0 = std::time::Instant::now();
        let res = self.dispatch_tool(name, &args);
        let elapsed_us = t0.elapsed().as_micros() as i64;
        if let Ok(ref out) = res {
            crate::benchmark::ledger::EffectivenessLedger::record_mcp_call(
                self.storage.provider().as_ref(),
                name,
                out,
                elapsed_us,
            );
        }
        if name != "body_benchmark" && name != "body_demo_scenario" {
            let outcome = if res.is_ok() { "success" } else { "failed" };
            let (out_bytes, est_tokens) = measure_output(&res);
            crate::audit::AuditLogger::record_best_effort(
                &self.storage,
                crate::audit::AuditEventInput::in_agent("mcp", "tool_call", name)
                    .with_target("mcp_arg", target_id)
                    .with_outcome(outcome)
                    .with_elapsed_us(elapsed_us)
                    .with_delta(serde_json::json!({
                        "args": args_preview,
                        "ok": res.is_ok(),
                        "error": res.as_ref().err().map(|e| e.to_string()),
                        "out_bytes": out_bytes,
                        "est_tokens": est_tokens,
                    })),
            );
        }
        res
    }

    fn call_tool_with_write_ahead_audit(
        &self,
        name: &str,
        args: &Value,
        args_preview: &Value,
        target_id: &str,
        decision: &crate::body::EnvelopeDecision,
        approved_by: Option<&str>,
    ) -> Result<String> {
        let trace_id = uuid::Uuid::new_v4().to_string();
        let mut envelope = agent_body_sdk::ActionEnvelope::new(
            trace_id.clone(),
            format!("mcp:{}:{}", name, decision.action),
        )
        .with_policy(agent_body_sdk::PolicyDecision::Allow)
        .with_autonomy(
            to_sdk_autonomy_level(decision.level),
            agent_body_sdk::AopccMode::PessimisticLock,
        );
        if let Some(id) = crate::body::agent_identity::current() {
            envelope = envelope.with_caller(agent_body_sdk::CallerIdentity {
                caller_id: id.agent_id,
                auth_method: "mcp".to_string(),
                is_loopback: true,
                ..Default::default()
            });
        }

        let intent_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("mcp", "tool_call", name)
                .with_trace(&trace_id)
                .with_target("mcp_arg", target_id)
                .with_outcome("intent")
                .with_action(envelope.clone())
                .with_delta(serde_json::json!({
                    "action": decision.action,
                    "autonomy_level": decision.level_code,
                    "approved_by": approved_by,
                    "args": args_preview,
                })),
        );
        crate::storage::canonical::record_audit_intent(
            self.storage.provider().as_ref(),
            &intent_rec,
            &envelope,
        )
        .context("L2/L3 预写审计 intent 失败，已物理阻断执行")?;

        let t0 = std::time::Instant::now();
        let res = self.dispatch_tool(name, args);
        let elapsed_us = t0.elapsed().as_micros() as i64;
        if let Ok(ref out) = res {
            crate::benchmark::ledger::EffectivenessLedger::record_mcp_call(
                self.storage.provider().as_ref(),
                name,
                out,
                elapsed_us,
            );
        }

        let outcome = if res.is_ok() { "success" } else { "failed" };
        let (out_bytes, est_tokens) = measure_output(&res);
        let completion_rec = crate::audit::AuditLogger::build_sanitized_record(
            crate::audit::AuditEventInput::in_agent("mcp", "tool_call", name)
                .with_trace(&trace_id)
                .with_target("mcp_arg", target_id)
                .with_outcome(outcome)
                .with_elapsed_us(elapsed_us)
                .with_action(envelope.clone())
                .with_delta(serde_json::json!({
                    "action": decision.action,
                    "autonomy_level": decision.level_code,
                    "approved_by": approved_by,
                    "ok": res.is_ok(),
                    "error": res.as_ref().err().map(|e| e.to_string()),
                    "out_bytes": out_bytes,
                    "est_tokens": est_tokens,
                })),
        );
        let outbox_path = crate::storage::canonical::default_audit_outbox_path();
        if let Err(err) = crate::storage::canonical::record_audit_completion_with_outbox(
            self.storage.provider().as_ref(),
            &completion_rec,
            &envelope,
            &outbox_path,
        ) {
            eprintln!("[Audit][WARN] 规范审计 completion 及 outbox 均写入失败: {}", err);
        }
        if let Err(err) = self.storage.insert_audit_event(&completion_rec) {
            eprintln!("[Audit][WARN] 写入 completion 审计事件失败: {}", err);
        }
        crate::audit::chain::append_best_effort(&completion_rec);
        res
    }

    fn dispatch_tool(&self, name: &str, args: &Value) -> Result<String> {
        if let Some(res) = self.call_core_tool(name, args) {
            return res;
        }
        if let Some(res) = self.call_infra_tool(name, args) {
            return res;
        }
        if let Some(res) = self.call_body_tool(name, args) {
            return res;
        }
        bail!("Unknown tool: {}", name)
    }

    fn enforce_policy(
        &self,
        name: &str,
        args: &Value,
        target_id: &str,
    ) -> Result<(crate::body::EnvelopeDecision, Option<String>)> {
        let pdp = crate::body::PolicyDecisionPoint::from_config(&self.policy)?;
        let (decision, approved_by) =
            pdp.evaluate_mcp_with_store(name, args, Some(self.storage.provider().as_ref()));
        if !decision.allowed {
            crate::audit::AuditLogger::record_best_effort(
                &self.storage,
                crate::audit::AuditEventInput::in_agent("mcp", "policy", name)
                    .with_target("mcp_arg", target_id)
                    .with_outcome("blocked")
                    .with_delta(serde_json::json!({
                        "action": decision.action,
                        "level": decision.level_code,
                        "reason": decision.reason,
                    })),
            );
            bail!(
                "policy decision denied for '{}': {}",
                name,
                decision.reason
            );
        }
        Ok((decision, approved_by))
    }
}

fn extract_mcp_target_id(args: &Value) -> String {
    args.get("path")
        .or_else(|| args.get("file_path"))
        .or_else(|| args.get("source_file"))
        .or_else(|| args.get("id"))
        .or_else(|| args.get("memory_id"))
        .or_else(|| args.get("candidate_id"))
        .or_else(|| args.get("supersedes_id"))
        .or_else(|| args.get("retire_id"))
        .or_else(|| args.get("history_id"))
        .or_else(|| args.get("query"))
        .or_else(|| args.get("resource_id"))
        .or_else(|| args.get("port"))
        .or_else(|| args.get("peer"))
        .map(|v| v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()))
        .unwrap_or_default()
}

pub(super) fn parse_optional_expected_version(args: &Value) -> Result<Option<u32>> {
    match args.get("expected_version") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let raw = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("expected_version 必须为正整数 (>= 1)"))?;
            let ver = u32::try_from(raw)
                .map_err(|_| anyhow::anyhow!("expected_version 超出 u32 范围: {}", raw))?;
            if ver == 0 {
                bail!("expected_version 必须 >= 1");
            }
            Ok(Some(ver))
        }
    }
}

fn measure_output(res: &Result<String>) -> (u64, u64) {
    match res.as_ref() {
        Ok(out) => (
            out.len() as u64,
            crate::benchmark::provenance::estimate_tokens(out).max(0) as u64,
        ),
        Err(_) => (0u64, 0u64),
    }
}

fn to_sdk_autonomy_level(level: crate::body::AutonomyLevel) -> agent_body_sdk::AutonomyLevel {
    match level {
        crate::body::AutonomyLevel::L0Observe => agent_body_sdk::AutonomyLevel::L0Observe,
        crate::body::AutonomyLevel::L1Autonomic => agent_body_sdk::AutonomyLevel::L1Autonomic,
        crate::body::AutonomyLevel::L2Supervised => agent_body_sdk::AutonomyLevel::L2Supervised,
        crate::body::AutonomyLevel::L3Forbidden => agent_body_sdk::AutonomyLevel::L3Forbidden,
    }
}
