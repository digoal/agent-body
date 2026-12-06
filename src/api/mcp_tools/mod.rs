use serde_json::Value;
use anyhow::{bail, Result};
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


    /// 执行具体工具调用（带生产效能存证与双域审计自动记账）
    pub fn call_tool(&self, name: &str, args: Value) -> Result<String> {
        let t0 = std::time::Instant::now();
        let args_preview = args.clone();
        let res = self.call_tool_inner(name, args);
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
            let target_id = args_preview
                .get("path")
                .or_else(|| args_preview.get("id"))
                .or_else(|| args_preview.get("query"))
                .or_else(|| args_preview.get("resource_id"))
                .or_else(|| args_preview.get("port"))
                .map(|v| v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()))
                .unwrap_or_default();
            // Phase 90 补链：把输出字节与 token 估算写入审计事件，
            // 否则下游（Web 活跃会话 / Eagle 效能画像）永远拿不到真实消耗口径。
            let (out_bytes, est_tokens) = match res.as_ref() {
                Ok(out) => (
                    out.len() as u64,
                    crate::benchmark::provenance::estimate_tokens(out).max(0) as u64,
                ),
                Err(_) => (0u64, 0u64),
            };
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

    fn call_tool_inner(&self, name: &str, args: Value) -> Result<String> {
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
                bail!(
                    "body_state action '{}' is not available in MCP profile '{}' (switch to 'ops' or 'full')",
                    action,
                    self.profile.as_str()
                );
            }
        }
        self.enforce_policy(name, &args)?;
        if let Some(res) = self.call_core_tool(name, &args) {
            return res;
        }
        if let Some(res) = self.call_infra_tool(name, &args) {
            return res;
        }
        if let Some(res) = self.call_body_tool(name, &args) {
            return res;
        }
        bail!("Unknown tool: {}", name)
    }

    fn enforce_policy(&self, name: &str, args: &Value) -> Result<()> {
        let pdp = crate::body::PolicyDecisionPoint::from_config(&self.policy)?;
        let decision = pdp.evaluate_mcp(name, args);
        if !decision.allowed {
            bail!(
                "policy decision denied for '{}': {}",
                name,
                decision.reason
            );
        }
        Ok(())
    }
}
