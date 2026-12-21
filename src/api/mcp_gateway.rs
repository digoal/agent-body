//! MCP Gateway 聚合代理服务端 (`agent-body mcp --gateway` · RFC 24 / v1.4 B2)
//!
//! 职责：
//! - 聚合 `agent-body` 原生工具与 `[gateway.upstreams]` 第三方 MCP（`<upstream>__<tool>` 命名空间）；
//! - 上游 `tools/list` 强制经由 M3 供应链投毒扫描与 SHA-256 `CapabilityPin`（`fail_closed`）；
//! - 上游 `tools/call` 强制经由脑体神经总线（`Pre`: PDP/IFC/Trajectory -> 上游 RPC -> `Post`: IFC 脱敏/Distill -> `Observe`: 双域审计）；
//! - 支持 `minimal`（10 核心前门 + 上游 `defer_loading` + 错误即导航）与 `full`（43 原生全量）两档认知面。

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader as StdBufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::api::mcp::{JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpServer};
use crate::api::mcp_schemas::tool_allowed_in_profile;
use crate::body::ifc_vault::BoundarySecretVault;
use crate::body::pdp_engine::{PolicyEngine, PolicyMode};
use crate::body::trajectory_guard::{TrajectoryGuard, DEFAULT_TRAJECTORY_WINDOW};
use crate::body::AgentIdentity;
use crate::config::{Config, GatewayConfig, GatewayUpstreamConfig, McpToolProfile};
use crate::hooks::bus::{
    BrainConnector, BusContext, BusVerdict, MiddlewareOutcome, ReflexMiddleware,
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

/// 上游 MCP 传输抽象（支持真实 stdio 子进程与内存回环测试/基准实现）
pub trait UpstreamTransport: Send + Sync {
    fn list_tools(&self) -> Result<Vec<Value>>;
    fn call_tool(&self, tool_name: &str, arguments: Value) -> Result<Value>;
}

struct StdioProcessState {
    child: Child,
    stdin: ChildStdin,
    stdout: StdBufReader<ChildStdout>,
    initialized: bool,
}

impl Drop for StdioProcessState {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            if err.kind() != std::io::ErrorKind::InvalidInput {
                eprintln!("[Gateway][WARN] failed to terminate upstream child: {err}");
            }
        }
        if let Err(err) = self.child.wait() {
            eprintln!("[Gateway][WARN] failed to reap upstream child: {err}");
        }
    }
}

/// 基于单行 JSON-RPC 2.0 stdio 的持久化上游 MCP 子进程客户端
pub struct StdioUpstreamClient {
    cfg: GatewayUpstreamConfig,
    state: Mutex<Option<StdioProcessState>>,
    next_id: AtomicU64,
}

impl StdioUpstreamClient {
    pub fn new(cfg: GatewayUpstreamConfig) -> Self {
        Self {
            cfg,
            state: Mutex::new(None),
            next_id: AtomicU64::new(1),
        }
    }

    fn send_json_rpc_locked(
        proc_state: &mut StdioProcessState,
        id: u64,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&req)?;
        proc_state.stdin.write_all(line.as_bytes())?;
        proc_state.stdin.write_all(b"\n")?;
        proc_state.stdin.flush()?;

        loop {
            let mut resp_line = String::new();
            let read_n = proc_state.stdout.read_line(&mut resp_line)?;
            if read_n == 0 {
                bail!("upstream MCP closed stdout unexpectedly while waiting for '{method}'");
            }
            let trimmed = resp_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(trimmed)
                .with_context(|| format!("invalid JSON-RPC response from upstream: {trimmed}"))?;
            if val.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue;
            }
            if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
                bail!("upstream MCP error for '{method}': {err}");
            }
            return Ok(val.get("result").cloned().unwrap_or_else(|| json!({})));
        }
    }

    fn ensure_started<'a>(
        &self,
        guard: &'a mut Option<StdioProcessState>,
    ) -> Result<&'a mut StdioProcessState> {
        if guard.is_none() {
            let mut cmd = Command::new(&self.cfg.command);
            cmd.args(&self.cfg.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            for (k, v) in &self.cfg.env {
                cmd.env(k, v);
            }
            let mut child = cmd.spawn().with_context(|| {
                format!(
                    "failed to spawn upstream MCP '{}' ({})",
                    self.cfg.name, self.cfg.command
                )
            })?;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| anyhow::anyhow!("upstream '{}' missing stdin pipe", self.cfg.name))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| anyhow::anyhow!("upstream '{}' missing stdout pipe", self.cfg.name))?;
            *guard = Some(StdioProcessState {
                child,
                stdin,
                stdout: StdBufReader::new(stdout),
                initialized: false,
            });
        }
        let proc_state = guard
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("upstream '{}' failed to initialize", self.cfg.name))?;
        if !proc_state.initialized {
            let init_id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let _init_res = Self::send_json_rpc_locked(
                proc_state,
                init_id,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {
                        "name": "agent-body-gateway",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
            )?;
            let notif = json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
            });
            let notif_line = serde_json::to_string(&notif)?;
            proc_state.stdin.write_all(notif_line.as_bytes())?;
            proc_state.stdin.write_all(b"\n")?;
            proc_state.stdin.flush()?;
            proc_state.initialized = true;
        }
        Ok(proc_state)
    }
}

impl UpstreamTransport for StdioUpstreamClient {
    fn list_tools(&self) -> Result<Vec<Value>> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let proc_state = self.ensure_started(&mut guard)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let result = Self::send_json_rpc_locked(proc_state, id, "tools/list", json!({}))?;
        Ok(result
            .get("tools")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }

    fn call_tool(&self, tool_name: &str, arguments: Value) -> Result<Value> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let proc_state = self.ensure_started(&mut guard)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        Self::send_json_rpc_locked(
            proc_state,
            id,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments,
            }),
        )
    }
}

#[derive(Clone)]
struct CachedUpstreamAdmission {
    outcome: UpstreamSupplyChainOutcome,
    tools: Vec<Value>,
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
    vault: Arc<BoundarySecretVault>,
    trajectory: Arc<TrajectoryGuardMiddleware>,
    audit_sink: Arc<Mutex<Vec<AuditObservation>>>,
    upstreams: Arc<BTreeMap<String, ManagedUpstream>>,
}

impl McpGatewayServer {
    /// 从有效 `Config` 构造生产 MCP Gateway（上游默认使用 `StdioUpstreamClient`）
    pub fn from_config(
        storage: Storage,
        cfg: Config,
        native_profile: McpToolProfile,
        gateway_profile: GatewayProfile,
    ) -> Result<Self> {
        cfg.gateway.validate()?;
        let mut map = BTreeMap::new();
        for up in &cfg.gateway.upstreams {
            let transport: Arc<dyn UpstreamTransport> = Arc::new(StdioUpstreamClient::new(up.clone()));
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
            vault: Arc::new(BoundarySecretVault::new()),
            trajectory: Arc::new(TrajectoryGuardMiddleware::new(TrajectoryGuard::new(
                DEFAULT_TRAJECTORY_WINDOW,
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
            vault: Arc::new(BoundarySecretVault::new()),
            trajectory: Arc::new(TrajectoryGuardMiddleware::new(TrajectoryGuard::new(
                DEFAULT_TRAJECTORY_WINDOW,
            ))),
            audit_sink: Arc::new(Mutex::new(Vec::new())),
            upstreams: Arc::new(map),
        }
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
            return existing;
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

        // 2. Pre 阶段：PDP -> IFC -> TrajectoryGuard（任一 ShortCircuit 立即阻断）
        let pdp_mw = PdpGuardMiddleware::new(Arc::clone(&self.pdp_engine))
            .with_namespace(GATEWAY_PDP_NAMESPACE);
        let ifc_mw = IfcGuardMiddleware::new(Arc::clone(&self.vault));
        let pre_mws: [&dyn ReflexMiddleware; 3] = [&pdp_mw, &ifc_mw, self.trajectory.as_ref()];
        for mw in pre_mws {
            match mw.handle(&mut ctx, &inv) {
                MiddlewareOutcome::Continue => {}
                MiddlewareOutcome::Annotate(note) => {
                    if !note.trim().is_empty() {
                        ctx.annotations.push(note);
                    }
                }
                MiddlewareOutcome::ShortCircuit(verdict) => {
                    let denied = verdict.is_deny();
                    self.trajectory.record_outcome(&inv, denied);
                    self.record_observe(
                        &mut ctx,
                        &inv,
                        &dual_audit,
                        &cap_audit,
                        Some(&verdict),
                        Some(mw.name()),
                        t0,
                    );
                    return connector.encode(&verdict).unwrap_or_else(|_| json!({ "isError": true }));
                }
            }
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

        // 4. Post 阶段：IFC 输出凭据擦除 -> Fail-Open 输出蒸馏
        if let Some(raw_text) = extract_mcp_result_text(&upstream_result) {
            let is_err = upstream_result
                .get("isError")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            ctx.metadata
                .insert("response_text".to_string(), Value::String(raw_text));
            ctx.metadata
                .insert("exit_code".to_string(), json!(if is_err { 1 } else { 0 }));
            let scrub_mw = IfcOutputScrubMiddleware::new(Arc::clone(&self.vault));
            let distill_mw = DistillPostMiddleware::new(
                self.gateway_cfg.distill_max_lines,
                self.gateway_cfg.distill_max_bytes,
            );
            let post_mws: [&dyn ReflexMiddleware; 2] = [&scrub_mw, &distill_mw];
            for mw in post_mws {
                if let MiddlewareOutcome::Annotate(note) = mw.handle(&mut ctx, &inv) {
                    if !note.trim().is_empty() {
                        ctx.annotations.push(note);
                    }
                }
            }
            if let Some(processed) = ctx.metadata.get("response_text").and_then(|v| v.as_str()) {
                replace_mcp_result_text(&mut upstream_result, processed);
            }
        }
        if !ctx.annotations.is_empty() {
            if let Some(obj) = upstream_result.as_object_mut() {
                obj.insert("gatewayAnnotations".to_string(), json!(ctx.annotations));
            }
        }

        // 5. Observe 阶段：记录轨迹 + 双域规范审计
        self.trajectory.record_outcome(&inv, false);
        self.record_observe(&mut ctx, &inv, &dual_audit, &cap_audit, None, None, t0);
        upstream_result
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
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));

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

                return self.native.handle_message(trimmed);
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

fn replace_mcp_result_text(result: &mut Value, new_text: &str) {
    if let Some(arr) = result.get_mut("content").and_then(|v| v.as_array_mut()) {
        if let Some(first_text) = arr
            .iter_mut()
            .find(|item| item.get("type").and_then(|v| v.as_str()) == Some("text"))
        {
            if let Some(obj) = first_text.as_object_mut() {
                obj.insert("text".to_string(), Value::String(new_text.to_string()));
                arr.retain(|item| {
                    item.get("type").and_then(|v| v.as_str()) != Some("text")
                        || item.get("text").and_then(|v| v.as_str()) == Some(new_text)
                });
            }
        }
    }
}
