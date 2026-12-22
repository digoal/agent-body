//! MCP Gateway 聚合代理服务端 (`agent-body mcp --gateway` · RFC 24 / v1.4 B2)
//!
//! 职责：
//! - 聚合 `agent-body` 原生工具与 `[gateway.upstreams]` 第三方 MCP（`<upstream>__<tool>` 命名空间）；
//! - 上游 `tools/list` 强制经由 M3 供应链投毒扫描与 SHA-256 `CapabilityPin`（`fail_closed`）；
//! - 上游 `tools/call` 强制经由脑体神经总线（`Pre`: PDP/IFC/Trajectory -> 上游 RPC -> `Post`: IFC 脱敏/Distill -> `Observe`: 双域审计）；
//! - 支持 `minimal`（10 核心前门 + 上游 `defer_loading` + 错误即导航）与 `full`（43 原生全量）两档认知面。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::api::mcp::{JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpServer};
pub use crate::api::mcp_gateway_transport::{StdioUpstreamClient, UpstreamTransport};
use crate::api::mcp_schemas::tool_allowed_in_profile;
use crate::body::envelope::AutonomyLevel;
use crate::body::ifc_vault::BoundarySecretVault;
use crate::body::pdp_engine::{PolicyEngine, PolicyMode};
use crate::body::trajectory_guard::{TrajectoryGuard, DEFAULT_TRAJECTORY_WINDOW};
use crate::body::AgentIdentity;
use crate::config::{Config, GatewayConfig, GatewayUpstreamConfig, McpToolProfile};
use crate::hooks::bus::{
    BrainConnector, BusContext, BusInvocation, BusPrimitive, BusVerdict, MiddlewareOutcome,
    ReflexMiddleware,
};
use crate::hooks::connectors::{
    evaluate_upstream_supply_chain, gateway_default_pdp_engine, namespace_tool_name,
    split_namespaced_tool, McpGatewayConnector, UpstreamSupplyChainOutcome, GATEWAY_PDP_NAMESPACE,
};
use crate::hooks::middleware::{
    AuditObservation, CapabilityAuditMiddleware, DistillPostMiddleware, DualAuditMiddleware,
    IfcGuardMiddleware, IfcOutputScrubMiddleware, PdpGuardMiddleware, TrajectoryGuardMiddleware,
};
use crate::storage::Storage;

/// MCP Gateway 认知面暴露档位
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayProfile {
    Minimal,
    Full,
}

impl GatewayProfile {
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "minimal" | "core" => Some(Self::Minimal),
            "full" | "all" => Some(Self::Full),
            _ => None,
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Full => "full",
        }
    }
}

const DEFAULT_UPSTREAM_ADMISSION_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct CachedUpstreamAdmission {
    outcome: UpstreamSupplyChainOutcome,
    tools: Vec<Value>,
    fetched_at: Instant,
    pin_policy: String,
    trusted_sha256: String,
}

#[derive(Clone)]
struct ManagedUpstream {
    cfg: GatewayUpstreamConfig,
    transport: Arc<dyn UpstreamTransport>,
    cached: Arc<Mutex<Option<CachedUpstreamAdmission>>>,
}

/// MCP Gateway 聚合代理服务端
#[derive(Clone)]
pub struct McpGatewayServer {
    native: McpServer,
    storage: Storage,
    gateway_cfg: GatewayConfig,
    profile: GatewayProfile,
    identity_cfg: crate::body::IdentityConfig,
    client_name: Arc<Mutex<String>>,
    session_id: String,
    pdp_engine: Arc<dyn PolicyEngine>,
    admin_frozen: bool,
    max_autonomy: AutonomyLevel,
    admission_cache_ttl: Duration,
    vault: Arc<BoundarySecretVault>,
    trajectory: Arc<TrajectoryGuardMiddleware>,
    audit_sink: Arc<Mutex<Vec<AuditObservation>>>,
    upstreams: Arc<BTreeMap<String, ManagedUpstream>>,
}

impl McpGatewayServer {
    /// 从有效 `Config` 构造生产 MCP Gateway（上游默认使用带超时自动重启的 `StdioUpstreamClient`）
    pub fn from_config(
        storage: Storage,
        cfg: Config,
        native_profile: McpToolProfile,
        gateway_profile: GatewayProfile,
    ) -> Result<Self> {
        cfg.gateway.validate()?;
        let mut map = BTreeMap::new();
        for up in &cfg.gateway.upstreams {
            let transport: Arc<dyn UpstreamTransport> = Arc::new(
                StdioUpstreamClient::new_with_timeout(up.clone(), cfg.gateway.timeout_ms),
            );
            map.insert(
                up.name.clone(),
                ManagedUpstream {
                    cfg: up.clone(),
                    transport,
                    cached: Arc::new(Mutex::new(None)),
                },
            );
        }
        let mode = PolicyMode::parse_str(&cfg.policy.mode).unwrap_or(PolicyMode::Enforce);
        let max_autonomy =
            AutonomyLevel::parse_str(&cfg.policy.max_autonomy).unwrap_or(AutonomyLevel::L2Supervised);
        let trajectory_window = cfg.policy.trajectory_window.clamp(1, 500);
        let upstream_names: Vec<String> = map.keys().cloned().collect();
        let pdp_engine: Arc<dyn PolicyEngine> = gateway_default_pdp_engine(&upstream_names, mode);
        let effective_native = match gateway_profile {
            GatewayProfile::Minimal => McpToolProfile::Core,
            GatewayProfile::Full => native_profile,
        };
        Ok(Self {
            native: McpServer::with_profile(storage.clone(), effective_native),
            storage,
            gateway_cfg: cfg.gateway,
            profile: gateway_profile,
            identity_cfg: cfg.identity,
            client_name: Arc::new(Mutex::new(String::new())),
            session_id: format!("mcp-gw-{}-{}", std::process::id(), short_rand_id()),
            pdp_engine,
            admin_frozen: cfg.policy.admin_frozen,
            max_autonomy,
            admission_cache_ttl: DEFAULT_UPSTREAM_ADMISSION_CACHE_TTL,
            vault: Arc::new(BoundarySecretVault::new()),
            trajectory: Arc::new(TrajectoryGuardMiddleware::new(TrajectoryGuard::new(
                trajectory_window,
            ))),
            audit_sink: Arc::new(Mutex::new(Vec::new())),
            upstreams: Arc::new(map),
        })
    }

    /// 使用自定义上游传输构造 Gateway（供集成测试与本地回环微基准复用）
    pub fn with_custom_upstreams(
        storage: Storage,
        gateway_cfg: GatewayConfig,
        gateway_profile: GatewayProfile,
        upstreams: Vec<(GatewayUpstreamConfig, Arc<dyn UpstreamTransport>)>,
    ) -> Self {
        let mut map = BTreeMap::new();
        let mut names = Vec::with_capacity(upstreams.len());
        for (up_cfg, transport) in upstreams {
            names.push(up_cfg.name.clone());
            map.insert(
                up_cfg.name.clone(),
                ManagedUpstream {
                    cfg: up_cfg,
                    transport,
                    cached: Arc::new(Mutex::new(None)),
                },
            );
        }
        let native_profile = match gateway_profile {
            GatewayProfile::Minimal => McpToolProfile::Core,
            GatewayProfile::Full => McpToolProfile::Full,
        };
        let pdp_engine: Arc<dyn PolicyEngine> =
            gateway_default_pdp_engine(&names, PolicyMode::Enforce);
        Self {
            native: McpServer::with_profile(storage.clone(), native_profile),
            storage,
            gateway_cfg,
            profile: gateway_profile,
            identity_cfg: crate::body::IdentityConfig::default(),
            client_name: Arc::new(Mutex::new(String::new())),
            session_id: format!("mcp-gw-{}-{}", std::process::id(), short_rand_id()),
            pdp_engine,
            admin_frozen: false,
            max_autonomy: AutonomyLevel::L2Supervised,
            admission_cache_ttl: DEFAULT_UPSTREAM_ADMISSION_CACHE_TTL,
            vault: Arc::new(BoundarySecretVault::new()),
            trajectory: Arc::new(TrajectoryGuardMiddleware::new(TrajectoryGuard::new(
                DEFAULT_TRAJECTORY_WINDOW,
            ))),
            audit_sink: Arc::new(Mutex::new(Vec::new())),
            upstreams: Arc::new(map),
        }
    }

    pub fn with_admin_frozen(mut self, frozen: bool) -> Self {
        self.admin_frozen = frozen;
        self
    }

    pub fn with_max_autonomy(mut self, level: AutonomyLevel) -> Self {
        self.max_autonomy = level;
        self
    }

    pub fn with_pdp_engine(mut self, engine: Arc<dyn PolicyEngine>) -> Self {
        self.pdp_engine = engine;
        self
    }

    pub fn with_secret_vault(mut self, vault: Arc<BoundarySecretVault>) -> Self {
        self.vault = vault;
        self
    }

    pub fn with_trajectory_guard(mut self, guard: TrajectoryGuard) -> Self {
        self.trajectory = Arc::new(TrajectoryGuardMiddleware::new(guard));
        self
    }

    pub fn with_admission_cache_ttl(mut self, ttl: Duration) -> Self {
        self.admission_cache_ttl = ttl;
        self
    }

    /// 主动失效指定上游（或全部上游）的供应链准入缓存
    pub fn invalidate_upstream_admission_cache(&self, upstream: Option<&str>) {
        for (name, managed) in self.upstreams.iter() {
            if upstream.is_none_or(|target| target == name) {
                *managed.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
    }

    pub fn audit_observations(&self) -> Vec<AuditObservation> {
        self.audit_sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn profile(&self) -> GatewayProfile {
        self.profile
    }

    fn current_identity(&self) -> (String, AgentIdentity) {
        let client = self
            .client_name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let normalized_client = if client.trim().is_empty() {
            "mcp".to_string()
        } else {
            client
                .parse::<crate::hooks::BridgeClient>()
                .map(|c| c.as_str().to_string())
                .unwrap_or(client)
        };
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let identity = crate::body::agent_identity::resolve_local(
            &self.identity_cfg,
            &normalized_client,
            &cwd,
            &self.session_id,
        );
        (normalized_client, identity)
    }

    fn ensure_upstream_admission(&self, managed: &ManagedUpstream) -> CachedUpstreamAdmission {
        if let Some(existing) = managed
            .cached
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            let still_fresh = existing.fetched_at.elapsed() < self.admission_cache_ttl;
            let same_policy = existing.pin_policy == self.gateway_cfg.pin_policy
                && existing.trusted_sha256 == managed.cfg.trusted_sha256;
            if still_fresh && same_policy {
                return existing;
            }
        }
        let fetched = match managed.transport.list_tools() {
            Ok(tools) => tools,
            Err(err) => {
                let outcome = UpstreamSupplyChainOutcome {
                    upstream: managed.cfg.name.clone(),
                    admitted: false,
                    digest_sha256: String::new(),
                    reason: format!("upstream tools/list failed (fail-closed): {err}"),
                    recovery_hint: format!(
                        "Verify upstream `{}` command/args are executable and speak MCP JSON-RPC 2.0.",
                        managed.cfg.name
                    ),
                    warnings: Vec::new(),
                    findings_count: 0,
                };
                return CachedUpstreamAdmission {
                    outcome,
                    tools: Vec::new(),
                    fetched_at: Instant::now(),
                    pin_policy: self.gateway_cfg.pin_policy.clone(),
                    trusted_sha256: managed.cfg.trusted_sha256.clone(),
                };
            }
        };
        let outcome = evaluate_upstream_supply_chain(
            &self.storage,
            &managed.cfg,
            &fetched,
            &self.gateway_cfg.pin_policy,
        );
        let entry = CachedUpstreamAdmission {
            outcome,
            tools: fetched,
            fetched_at: Instant::now(),
            pin_policy: self.gateway_cfg.pin_policy.clone(),
            trusted_sha256: managed.cfg.trusted_sha256.clone(),
        };
        *managed.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some(entry.clone());
        entry
    }

    fn handle_tools_list(&self, params: Option<&Value>) -> Value {
        let defer_param = params
            .and_then(|p| p.get("defer_loading"))
            .and_then(|v| v.as_bool());
        let native_req = json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "tools/list",
            "params": {
                "defer_loading": defer_param.unwrap_or(self.profile == GatewayProfile::Minimal),
            }
        });
        let mut combined: Vec<Value> = self
            .native
            .handle_message(&native_req.to_string())
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["result"]["tools"].as_array().cloned())
            .unwrap_or_default();

        let should_defer_upstream = defer_param.unwrap_or(self.profile == GatewayProfile::Minimal);
        for managed in self.upstreams.values() {
            let entry = self.ensure_upstream_admission(managed);
            if !entry.outcome.admitted {
                continue;
            }
            for raw_tool in &entry.tools {
                let Some(orig_name) = raw_tool.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let mut tool = raw_tool.clone();
                if let Some(obj) = tool.as_object_mut() {
                    obj.insert(
                        "name".to_string(),
                        Value::String(namespace_tool_name(&managed.cfg.name, orig_name)),
                    );
                    obj.insert(
                        "x-gateway-upstream".to_string(),
                        Value::String(managed.cfg.name.clone()),
                    );
                    if should_defer_upstream {
                        obj.insert("defer_loading".to_string(), Value::Bool(true));
                    }
                }
                combined.push(tool);
            }
        }
        json!({ "tools": combined })
    }

    fn run_pre_middlewares(
        &self,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        connector: &McpGatewayConnector,
        dual_audit: &DualAuditMiddleware,
        cap_audit: &CapabilityAuditMiddleware,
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
                    self.trajectory.record_outcome(inv, verdict.is_deny());
                    self.record_observe(ctx, inv, dual_audit, cap_audit, Some(&verdict), Some(mw.name()), t0);
                    return Some(connector.encode(&verdict).unwrap_or_else(|_| json!({ "isError": true })));
                }
            }
        }
        None
    }

    fn handle_upstream_call(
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
        ctx.metadata
            .insert("upstream".to_string(), json!(managed.cfg.name));

        let dual_audit = DualAuditMiddleware::new(self.storage.clone());
        let cap_audit = CapabilityAuditMiddleware::with_sink(Arc::clone(&self.audit_sink));

        // 1. 供应链准入 Fail-Closed 门禁
        let admission = self.ensure_upstream_admission(managed);
        if !admission.outcome.admitted {
            let verdict = BusVerdict::Deny {
                code: "SUPPLY_CHAIN_QUARANTINED".to_string(),
                reason: admission.outcome.reason,
                recovery_hint: admission.outcome.recovery_hint,
            };
            self.trajectory.record_outcome(&inv, true);
            self.record_observe(
                &mut ctx,
                &inv,
                &dual_audit,
                &cap_audit,
                Some(&verdict),
                Some("supply_chain"),
                t0,
            );
            return connector.encode(&verdict).unwrap_or_else(|_| json!({ "isError": true }));
        }

        // 仅信任已钉扎且通过准入的 inputSchema 中显式声明为 boolean 的 dry_run 参数
        let tool_supports_dry_run = admission.tools.iter().any(|t| {
            t.get("name").and_then(|v| v.as_str()) == Some(tool_name)
                && match t
                    .get("inputSchema")
                    .and_then(|s| s.get("properties"))
                    .and_then(|p| p.get("dry_run"))
                    .and_then(|d| d.get("type"))
                {
                    Some(Value::String(ty)) => ty == "boolean",
                    Some(Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some("boolean")),
                    _ => false,
                }
        });
        if tool_supports_dry_run {
            ctx.metadata
                .insert("tool_supports_dry_run".to_string(), json!(true));
        }

        // 2. Pre 阶段：PDP -> IFC -> TrajectoryGuard（任一 ShortCircuit 立即阻断）
        if let Some(deny) = self.run_pre_middlewares(&mut ctx, &inv, &connector, &dual_audit, &cap_audit, t0) {
            return deny;
        }

        // 3. 转发上游 MCP tools/call
        let mut upstream_result = match managed.transport.call_tool(tool_name, arguments) {
            Ok(val) => val,
            Err(err) => {
                let verdict = BusVerdict::Deny {
                    code: "UPSTREAM_RPC_ERROR".to_string(),
                    reason: format!(
                        "Upstream `{}` call to `{}` failed: {}",
                        managed.cfg.name, tool_name, err
                    ),
                    recovery_hint: "Check upstream MCP process health and tool arguments.".to_string(),
                };
                self.trajectory.record_outcome(&inv, true);
                self.record_observe(
                    &mut ctx,
                    &inv,
                    &dual_audit,
                    &cap_audit,
                    Some(&verdict),
                    Some("upstream_rpc"),
                    t0,
                );
                return connector.encode(&verdict).unwrap_or_else(|_| json!({ "isError": true }));
            }
        };

        // 4. Post 阶段：逐项执行 IFC 输出凭据擦除 -> Fail-Open 输出蒸馏（保留多段 content 数组）
        let is_err = upstream_result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.apply_post_middlewares_to_result(&mut upstream_result, &mut ctx, &inv, is_err);
        if !ctx.annotations.is_empty() {
            if let Some(obj) = upstream_result.as_object_mut() {
                obj.insert("gatewayAnnotations".to_string(), json!(ctx.annotations));
            }
        }

        // 5. Observe 阶段：记录轨迹 + 双域规范审计（上游返回 isError=true 计入失败/阻断轨迹）
        self.trajectory.record_outcome(&inv, is_err);
        let upstream_err_verdict = if is_err {
            Some(BusVerdict::Deny {
                code: "UPSTREAM_TOOL_ERROR".to_string(),
                reason: extract_mcp_result_text(&upstream_result)
                    .unwrap_or_else(|| format!("Upstream `{}` returned isError=true", managed.cfg.name)),
                recovery_hint: "Inspect upstream tool output and arguments.".to_string(),
            })
        } else {
            None
        };
        self.record_observe(
            &mut ctx,
            &inv,
            &dual_audit,
            &cap_audit,
            upstream_err_verdict.as_ref(),
            if is_err { Some("upstream_tool_error") } else { None },
            t0,
        );
        upstream_result
    }

    fn build_native_invocation(&self, tool_name: &str, arguments: &Value) -> (McpGatewayConnector, BusInvocation) {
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
    ) {
        ctx.metadata
            .insert("exit_code".to_string(), json!(if is_err { 1 } else { 0 }));
        let scrub_mw = IfcOutputScrubMiddleware::new(Arc::clone(&self.vault));
        let distill_mw = DistillPostMiddleware::new(
            self.gateway_cfg.distill_max_lines,
            self.gateway_cfg.distill_max_bytes,
        );
        let post_mws: [&dyn ReflexMiddleware; 2] = [&scrub_mw, &distill_mw];
        if let Some(arr) = result.get_mut("content").and_then(|v| v.as_array_mut()) {
            for item in arr.iter_mut() {
                if item.get("type").and_then(|v| v.as_str()) != Some("text") {
                    continue;
                }
                let Some(raw_text) = item.get("text").and_then(|v| v.as_str()).map(str::to_string) else {
                    continue;
                };
                ctx.metadata
                    .insert("response_text".to_string(), Value::String(raw_text));
                for mw in post_mws {
                    if let MiddlewareOutcome::Annotate(note) = mw.handle(ctx, inv) {
                        if !note.trim().is_empty() && !ctx.annotations.contains(&note) {
                            ctx.annotations.push(note);
                        }
                    }
                }
                if let Some(processed) = ctx.metadata.get("response_text").and_then(|v| v.as_str()) {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("text".to_string(), Value::String(processed.to_string()));
                    }
                }
            }
        }
    }

    fn handle_native_call(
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
        let dual_audit = DualAuditMiddleware::new(self.storage.clone());
        let cap_audit = CapabilityAuditMiddleware::with_sink(Arc::clone(&self.audit_sink));

        if let Some(deny) = self.run_pre_middlewares(&mut ctx, &inv, &connector, &dual_audit, &cap_audit, t0) {
            return serde_json::to_string(&JsonRpcResponse { jsonrpc: "2.0".into(), id: Some(id), result: Some(deny), error: None }).ok();
        }
        let raw_resp = self.native.handle_message(trimmed)?;
        let Ok(mut resp_val) = serde_json::from_str::<Value>(&raw_resp) else {
            self.record_observe(&mut ctx, &inv, &dual_audit, &cap_audit, None, None, t0);
            return Some(raw_resp);
        };
        let mut is_err = false;
        if let Some(result_val) = resp_val.get_mut("result") {
            is_err = result_val.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
            self.apply_post_middlewares_to_result(result_val, &mut ctx, &inv, is_err);
            if !ctx.annotations.is_empty() {
                if let Some(obj) = result_val.as_object_mut() {
                    obj.insert("gatewayAnnotations".to_string(), json!(ctx.annotations));
                }
            }
        } else if resp_val.get("error").is_some_and(|e| !e.is_null()) {
            is_err = true;
        }
        self.trajectory.record_outcome(&inv, is_err);
        let err_verdict = is_err.then(|| BusVerdict::Deny {
            code: "NATIVE_TOOL_ERROR".to_string(),
            reason: resp_val.get("result").and_then(extract_mcp_result_text).unwrap_or_else(|| format!("Native tool `{tool_name}` returned error")),
            recovery_hint: "Inspect tool arguments and host state.".to_string(),
        });
        let sc = is_err.then_some("native_tool_error");
        self.record_observe(&mut ctx, &inv, &dual_audit, &cap_audit, err_verdict.as_ref(), sc, t0);
        serde_json::to_string(&resp_val).ok().or(Some(raw_resp))
    }

    #[allow(clippy::too_many_arguments)]
    fn record_observe(
        &self,
        ctx: &mut BusContext,
        inv: &crate::hooks::bus::BusInvocation,
        dual_audit: &DualAuditMiddleware,
        cap_audit: &CapabilityAuditMiddleware,
        verdict: Option<&BusVerdict>,
        short_circuited_by: Option<&str>,
        t0: Instant,
    ) {
        let elapsed_us = t0.elapsed().as_micros() as i64;
        ctx.metadata
            .insert("elapsed_us".to_string(), json!(elapsed_us));
        if let Some(sc) = short_circuited_by {
            ctx.metadata
                .insert("short_circuited_by".to_string(), json!(sc));
        }
        if let Some(BusVerdict::Deny { code, reason, .. }) = verdict {
            ctx.metadata
                .insert("verdict_denied".to_string(), json!(true));
            ctx.metadata
                .insert("deny_code".to_string(), json!(code));
            ctx.metadata
                .insert("deny_reason".to_string(), json!(reason));
        } else {
            ctx.metadata
                .insert("verdict_denied".to_string(), json!(false));
        }
        let _dual_outcome = dual_audit.handle(ctx, inv);
        let _cap_outcome = cap_audit.handle(ctx, inv);
    }

    /// 处理单行 JSON-RPC 2.0 MCP Gateway 请求
    pub fn handle_message(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err_resp = JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: None,
                    result: None,
                    error: Some(JsonRpcError {
                        code: -32700,
                        message: format!("Parse error: {e}"),
                        data: None,
                    }),
                };
                return serde_json::to_string(&err_resp).ok();
            }
        };
        let id = req.id.clone()?;
        if req.jsonrpc != "2.0" {
            let err_resp = JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: None,
                error: Some(JsonRpcError {
                    code: -32600,
                    message: format!(
                        "Invalid Request: unsupported jsonrpc version '{}'",
                        req.jsonrpc
                    ),
                    data: None,
                }),
            };
            return serde_json::to_string(&err_resp).ok();
        }

        let resp = match req.method.as_str() {
            "initialize" => {
                if let Some(name) = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("clientInfo"))
                    .and_then(|c| c.get("name"))
                    .and_then(|n| n.as_str())
                {
                    *self.client_name.lock().unwrap_or_else(|e| e.into_inner()) = name.to_string();
                }
                let _native_init = self.native.handle_message(trimmed);
                JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: Some(json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": {
                            "tools": { "listChanged": false },
                            "gateway": {
                                "profile": self.profile.as_str(),
                                "pin_policy": self.gateway_cfg.pin_policy,
                                "upstreams": self.upstreams.len(),
                            }
                        },
                        "serverInfo": {
                            "name": "agent-body-gateway",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    })),
                    error: None,
                }
            }
            "notifications/initialized" | "ping" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: Some(json!({})),
                error: None,
            },
            "resources/list" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: Some(json!({ "resources": [] })),
                error: None,
            },
            "prompts/list" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: Some(json!({ "prompts": [] })),
                error: None,
            },
            "tools/list" => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: Some(self.handle_tools_list(req.params.as_ref())),
                error: None,
            },
            "tools/call" => {
                let params = req.params.unwrap_or(Value::Null);
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
                if tool_name.is_empty() {
                    let deny = json!({
                        "content": [{
                            "type": "text",
                            "text": "[GATEWAY_DENY] code=GATEWAY_INVALID_TOOL_NAME\nReason: Tool name must be non-empty.\nRecovery: Call `tools/list` to inspect available tool names."
                        }],
                        "isError": true,
                        "gatewayVerdict": {
                            "decision": "deny",
                            "code": "GATEWAY_INVALID_TOOL_NAME",
                        }
                    });
                    return serde_json::to_string(&JsonRpcResponse {
                        jsonrpc: "2.0".to_string(),
                        id: Some(id),
                        result: Some(deny),
                        error: None,
                    })
                    .ok();
                }
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if self.admin_frozen {
                    let t0 = Instant::now();
                    let (upstream_label, inv) = match split_namespaced_tool(tool_name) {
                        Some((up, inner)) => {
                            let (cid, ident) = self.current_identity();
                            let conn = McpGatewayConnector::new(cid, ident.clone());
                            let decoded = conn
                                .decode(&json!({ "upstream": up, "tool": inner, "arguments": &args }))
                                .unwrap_or_else(|_| self.build_native_invocation(tool_name, &args).1);
                            (up.to_string(), decoded)
                        }
                        None => ("native".to_string(), self.build_native_invocation(tool_name, &args).1),
                    };
                    let mut ctx = BusContext::new("mcp_gateway_call");
                    ctx.metadata.insert("upstream".to_string(), json!(upstream_label));
                    let verdict = BusVerdict::Deny {
                        code: "ADMIN_FROZEN".to_string(),
                        reason: format!("policy.admin_frozen=true unconditionally blocks tool call `{tool_name}`."),
                        recovery_hint: "Clear `[policy].admin_frozen = false` only via authorized host configuration change.".to_string(),
                    };
                    let dual_audit = DualAuditMiddleware::new(self.storage.clone());
                    let cap_audit = CapabilityAuditMiddleware::with_sink(Arc::clone(&self.audit_sink));
                    self.trajectory.record_outcome(&inv, true);
                    self.record_observe(&mut ctx, &inv, &dual_audit, &cap_audit, Some(&verdict), Some("admin_frozen"), t0);
                    let deny = json!({
                        "content": [{
                            "type": "text",
                            "text": format!("[GATEWAY_DENY] code=ADMIN_FROZEN\nReason: policy.admin_frozen=true unconditionally blocks tool call `{tool_name}`.\nRecovery: Clear `[policy].admin_frozen = false` only via authorized host configuration change.")
                        }],
                        "isError": true,
                        "gatewayVerdict": {
                            "decision": "deny",
                            "code": "ADMIN_FROZEN",
                        }
                    });
                    return serde_json::to_string(&JsonRpcResponse {
                        jsonrpc: "2.0".to_string(),
                        id: Some(id),
                        result: Some(deny),
                        error: None,
                    })
                    .ok();
                }

                if let Some((upstream, inner_tool)) = split_namespaced_tool(tool_name) {
                    if let Some(managed) = self.upstreams.get(upstream) {
                        let result = self.handle_upstream_call(managed, inner_tool, args);
                        return serde_json::to_string(&JsonRpcResponse {
                            jsonrpc: "2.0".to_string(),
                            id: Some(id),
                            result: Some(result),
                            error: None,
                        })
                        .ok();
                    }
                    let deny = json!({
                        "content": [{
                            "type": "text",
                            "text": format!(
                                "[GATEWAY_DENY] code=UNKNOWN_UPSTREAM\nReason: Upstream `{upstream}` is not registered in [gateway.upstreams].\nRecovery: Add [[gateway.upstreams]] with name=\"{upstream}\" and a valid trusted_sha256."
                            )
                        }],
                        "isError": true,
                        "gatewayVerdict": {
                            "decision": "deny",
                            "code": "UNKNOWN_UPSTREAM",
                        }
                    });
                    return serde_json::to_string(&JsonRpcResponse {
                        jsonrpc: "2.0".to_string(),
                        id: Some(id),
                        result: Some(deny),
                        error: None,
                    })
                    .ok();
                }

                // 原生工具：minimal 模式下非 core 工具返回“错误即导航”
                if self.profile == GatewayProfile::Minimal
                    && !tool_allowed_in_profile(McpToolProfile::Core, tool_name)
                {
                    let hint = format!(
                        "[GATEWAY_DENY] code=MINIMAL_PROFILE_DEFERRED\nReason: Native tool `{tool_name}` is hidden under gateway profile `minimal` to reduce cognitive entropy.\nRecovery: Prefer `body_brief` / `body_state` front-door tools, or restart with `agent-body mcp --gateway --gateway-profile full`."
                    );
                    return serde_json::to_string(&JsonRpcResponse {
                        jsonrpc: "2.0".to_string(),
                        id: Some(id),
                        result: Some(json!({
                            "content": [{ "type": "text", "text": hint }],
                            "isError": true,
                            "gatewayVerdict": {
                                "decision": "deny",
                                "code": "MINIMAL_PROFILE_DEFERRED",
                                "recovery_hint": "Use `body_brief` / `body_state`, or pass `--gateway-profile full`.",
                            }
                        })),
                        error: None,
                    })
                    .ok();
                }

                return self.handle_native_call(id, trimmed, tool_name, args);
            }
            _ => JsonRpcResponse {
                jsonrpc: "2.0".to_string(),
                id: Some(id),
                result: None,
                error: Some(JsonRpcError {
                    code: -32601,
                    message: format!("Method not found: {}", req.method),
                    data: None,
                }),
            },
        };
        serde_json::to_string(&resp).ok()
    }

    /// 异步 stdio 聚合代理服务循环
    pub async fn run_stdio(&self) -> Result<()> {
        let stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let reader = BufReader::new(stdin);
        let mut lines = reader.lines();

        while let Some(line) = lines.next_line().await? {
            let srv = self.clone();
            let resp_opt = tokio::task::spawn_blocking(move || srv.handle_message(&line))
                .await
                .map_err(|e| anyhow::anyhow!("MCP Gateway worker task failed: {e}"))?;
            if let Some(resp_str) = resp_opt {
                stdout.write_all(resp_str.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
            }
        }
        Ok(())
    }
}

fn short_rand_id() -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    raw.get(..8).unwrap_or(&raw).to_string()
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
