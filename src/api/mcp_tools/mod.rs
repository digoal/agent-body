use serde_json::Value;
use anyhow::{bail, Context, Result};
use crate::storage::Storage;


mod awaken_handlers;
mod body_handlers;
mod body_state_handlers;
mod core_handlers;
mod infra_handlers;
mod memory_gov_handlers;
mod workforce_handlers;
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

    /// 列出当前 MCP 注册表生效的工具暴露档位。
    pub fn profile(&self) -> crate::config::McpToolProfile {
        self.profile
    }

    pub(crate) fn storage(&self) -> &Storage {
        &self.storage
    }

    /// 列出所有按当前 Profile 暴露的 MCP 工具及其标准 JSON Schema
    pub fn list_tools(&self) -> Vec<Value> {
        crate::api::mcp_schemas::tool_schemas_for_profile(self.profile)
    }

    /// 列出按当前 Profile 暴露的 MCP 工具；`defer_loading` 缺省时对 `dev`/`ops`/`full` 自动标记非 core10 工具。
    pub fn list_tools_with_options(&self, defer_loading: Option<bool>) -> Vec<Value> {
        let should_defer = defer_loading.unwrap_or(matches!(
            self.profile,
            crate::config::McpToolProfile::Dev
                | crate::config::McpToolProfile::Ops
                | crate::config::McpToolProfile::Full
        ));
        crate::api::mcp_schemas::tool_schemas_with_defer_loading(self.profile, should_defer)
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
        if name == "body_state" || crate::api::mcp_schemas::is_body_state_domain_tool(name) {
            let is_domain_tool = crate::api::mcp_schemas::is_body_state_domain_tool(name);
            let action = match args.get("action") {
                Some(Value::String(s)) if !s.trim().is_empty() => s.trim(),
                Some(_) => {
                    bail!(
                        "Invalid required string parameter 'action' for tool '{}'",
                        name
                    );
                }
                None if is_domain_tool => {
                    bail!(
                        "Missing required string parameter 'action' for tool '{}'",
                        name
                    );
                }
                None if args.as_object().map(|m| m.is_empty()).unwrap_or(true) => {
                    bail!("缺少必填参数 action（tool='{}'）", name);
                }
                None => resolve_body_state_action(&args),
            };
            if !crate::api::mcp_schemas::is_known_body_state_action(action) {
                let valid = if let Some(domain_actions) =
                    crate::api::mcp_schemas::domain_tool_actions(name)
                {
                    domain_actions
                        .iter()
                        .copied()
                        .filter(|a| {
                            crate::api::mcp_schemas::body_state_action_allowed_in_profile(
                                self.profile,
                                a,
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                } else {
                    match self.profile {
                        crate::config::McpToolProfile::Core => {
                            crate::api::mcp_schemas::CORE_BODY_STATE_ACTIONS.join(", ")
                        }
                        crate::config::McpToolProfile::Dev => {
                            crate::api::mcp_schemas::DEV_BODY_STATE_ACTIONS.join(", ")
                        }
                        crate::config::McpToolProfile::Ops | crate::config::McpToolProfile::Full => {
                            crate::api::mcp_schemas::ALL_BODY_STATE_ACTIONS.join(", ")
                        }
                    }
                };
                bail!(
                    "Unknown {} action '{}' (valid actions for profile '{}': {})",
                    name,
                    action,
                    self.profile.as_str(),
                    valid
                );
            }
            if let Some(domain_actions) = crate::api::mcp_schemas::domain_tool_actions(name) {
                if !domain_actions.contains(&action) {
                    let owner =
                        crate::api::mcp_schemas::domain_tool_for_body_state_action(action);
                    bail!(
                        "Action '{}' belongs to '{}', not '{}'",
                        action,
                        owner,
                        name
                    );
                }
            }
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
                    "{} action '{}' is not available in MCP profile '{}' ({})",
                    name,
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
        .or_else(|| args.get("checkpoint_id"))
        .or_else(|| args.get("capsule_id"))
        .or_else(|| args.get("handoff_id"))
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

pub(crate) fn resolve_body_state_action(args: &Value) -> &str {
    args.get("action")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if args.get("lock_action").or_else(|| args.get("op")).is_some() {
                "locks"
            } else {
                "manifest"
            }
        })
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

pub(super) fn inject_lock_session_metadata(
    meta: Option<serde_json::Value>,
    session_override: Option<&str>,
    ambient_session: Option<&str>,
) -> Option<serde_json::Value> {
    if session_override.is_none() && ambient_session.is_none() {
        return meta;
    }
    let mut obj = match meta {
        Some(serde_json::Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    if let Some(sid) = session_override.or(ambient_session) {
        obj.entry("session_id".to_string())
            .or_insert_with(|| serde_json::Value::String(sid.to_string()));
        if session_override.is_none() && sid.starts_with("mcp-") {
            obj.insert("mcp_synthetic".to_string(), serde_json::Value::Bool(true));
        }
    }
    Some(serde_json::Value::Object(obj))
}

pub(super) fn effective_caller_session<'a>(
    session_override: Option<&'a str>,
    ambient_session: Option<&'a str>,
) -> Option<&'a str> {
    session_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| ambient_session.filter(|s| !s.starts_with("mcp-")))
}

pub(super) fn handle_body_state_locks(
    storage: &crate::storage::Storage,
    args: &Value,
) -> Result<String> {
    use crate::coordination::{CoordinationEngine, LockRequest, LockScope, ResourceType};
    let lock_action = args
        .get("lock_action")
        .or_else(|| args.get("op"))
        .and_then(|v| v.as_str())
        .unwrap_or("list");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let ambient = crate::body::agent_identity::current();
    let ambient_agent = ambient.as_ref().map(|i| i.agent_id.as_str());
    let ambient_session = ambient
        .as_ref()
        .map(|i| i.session_id.as_str())
        .filter(|s| !s.is_empty());
    match lock_action {
        "list" => {
            let rt_opt = args
                .get("resource_type")
                .and_then(|v| v.as_str())
                .map(ResourceType::from_str_loose);
            let list = engine.list_active_locks(rt_opt.as_ref())?;
            let mut enriched: Vec<serde_json::Value> = list
                .into_iter()
                .map(|lock| {
                    let (remaining_seconds, expiring_soon, renew_hint) =
                        CoordinationEngine::annotate_lock_expiry(&lock);
                    let mut item = serde_json::to_value(&lock).unwrap_or_default();
                    if let Some(obj) = item.as_object_mut() {
                        if let Some(rem) = remaining_seconds {
                            obj.insert("remaining_seconds".to_string(), serde_json::json!(rem));
                        }
                        obj.insert("expiring_soon".to_string(), serde_json::json!(expiring_soon));
                        if let Some(hint) = renew_hint {
                            obj.insert("renew_hint".to_string(), serde_json::json!(hint));
                        }
                    }
                    item
                })
                .collect();
            let mut seen_ids: std::collections::HashSet<String> = enriched
                .iter()
                .filter_map(|v| v.get("lock_id").and_then(|s| s.as_str()).map(str::to_string))
                .collect();
            for exp in engine.list_recent_expired_locks(900, rt_opt.as_ref())? {
                if seen_ids.insert(exp.lock_id.clone()) {
                    enriched.push(serde_json::json!({
                        "lock_id": exp.lock_id,
                        "resource_type": exp.resource_type,
                        "resource_id": exp.resource_id,
                        "holder_agent": exp.holder_agent,
                        "holder_session": exp.holder_session,
                        "expires_at": exp.expired_at,
                        "expired_seconds_ago": exp.expired_seconds_ago,
                        "expired": true,
                        "status": "expired",
                    }));
                }
            }
            Ok(serde_json::to_string_pretty(&enriched)?)
        }
        "check" => {
            let rt_str = args
                .get("resource_type")
                .and_then(|v| v.as_str())
                .unwrap_or("file");
            let res_id = args
                .get("resource_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if res_id.is_empty() {
                bail!("action=locks lock_action=check 需要提供 resource_id");
            }
            let rt = ResourceType::from_str_loose(rt_str);
            let info = if matches!(rt, ResourceType::File | ResourceType::Directory) {
                engine.check_path_lock(res_id)?
            } else {
                engine.check_resource(&rt, res_id)?
            };
            Ok(serde_json::to_string_pretty(&info)?)
        }
        "acquire" => {
            let rt_str = args
                .get("resource_type")
                .and_then(|v| v.as_str())
                .unwrap_or("custom");
            let res_id = args
                .get("resource_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if res_id.is_empty() {
                bail!("action=locks lock_action=acquire 需要提供 resource_id");
            }
            let scope_str = args
                .get("scope")
                .and_then(|v| v.as_str())
                .unwrap_or("exclusive");
            let holder = args
                .get("holder_agent")
                .or_else(|| args.get("agent_id"))
                .and_then(|v| v.as_str())
                .or(ambient_agent)
                .unwrap_or("current-agent");
            let ttl = args
                .get("ttl_seconds")
                .and_then(|v| v.as_u64())
                .unwrap_or(300);
            let session_override = args
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let meta = inject_lock_session_metadata(
                args.get("metadata").cloned(),
                session_override,
                ambient_session,
            );
            let req = LockRequest {
                resource_type: ResourceType::from_str_loose(rt_str),
                resource_id: res_id.to_string(),
                scope: LockScope::from_str_loose(scope_str),
                holder_agent: holder.to_string(),
                holder_pid: args
                    .get("holder_pid")
                    .and_then(|v| v.as_u64())
                    .map(|p| p as u32),
                ttl_seconds: ttl,
                metadata: meta,
            };
            Ok(serde_json::to_string_pretty(&engine.try_acquire(&req)?.into_local_timestamps())?)
        }
        "release" => {
            let lock_id = args.get("lock_id").and_then(|v| v.as_str());
            let resource_type = args.get("resource_type").and_then(|v| v.as_str());
            let resource_id = args.get("resource_id").and_then(|v| v.as_str());
            let holder = args
                .get("holder_agent")
                .or_else(|| args.get("agent_id"))
                .and_then(|v| v.as_str())
                .or(ambient_agent)
                .or(Some("current-agent"));
            let caller_session = args
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| ambient_session.filter(|s| !s.starts_with("mcp-")));
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            let fencing_token = args.get("fencing_token").and_then(|v| v.as_u64());
            let (resolved_id, released) = engine.release_flexible_with_session(
                lock_id,
                resource_type,
                resource_id,
                holder,
                caller_session,
                force,
                fencing_token,
            )?;
            Ok(serde_json::to_string_pretty(&serde_json::json!({
                "lock_id": resolved_id.unwrap_or_default(),
                "resource_type": resource_type,
                "resource_id": resource_id,
                "released": released,
                "force": force,
            }))?)
        }
        "renew" => {
            let lock_id = args.get("lock_id").and_then(|v| v.as_str());
            let resource_type = args.get("resource_type").and_then(|v| v.as_str());
            let resource_id = args.get("resource_id").and_then(|v| v.as_str());
            let holder = args
                .get("holder_agent")
                .or_else(|| args.get("agent_id"))
                .and_then(|v| v.as_str())
                .or(ambient_agent)
                .or(Some("current-agent"));
            let caller_session = args
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| ambient_session.filter(|s| !s.starts_with("mcp-")));
            let ttl = args
                .get("ttl_seconds")
                .and_then(|v| v.as_u64())
                .unwrap_or(300);
            let outcome = engine.renew_flexible_with_session(
                lock_id,
                resource_type,
                resource_id,
                holder,
                caller_session,
                ttl,
            )?;
            Ok(serde_json::to_string_pretty(&outcome)?)
        }
        other => bail!("未知 locks 子操作: {}（可选 list/acquire/renew/release/check）", other),
    }
}

pub(super) fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

pub(super) fn arg_str_trimmed<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    arg_str(args, key).map(str::trim).filter(|s| !s.is_empty())
}

pub(super) fn arg_str_any<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| arg_str(args, k))
}

pub(super) fn arg_str_any_trimmed<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| arg_str_trimmed(args, k))
}

pub(super) fn arg_u64(args: &Value, key: &str, default: u64) -> u64 {
    args.get(key).and_then(|v| v.as_u64()).unwrap_or(default)
}

pub(super) fn arg_usize(args: &Value, key: &str, default: usize) -> usize {
    arg_u64(args, key, default as u64) as usize
}

pub(super) fn arg_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
}

pub(super) fn arg_f32_opt(args: &Value, key: &str) -> Option<f32> {
    args.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}

pub(super) fn pretty_json<T: serde::Serialize>(val: &T) -> Result<String> {
    Ok(serde_json::to_string_pretty(val)?)
}
