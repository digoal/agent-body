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
use crate::ecosystem::gene_pack::GenePackManifest;
use crate::ecosystem::gene_pack_tx::RealityTransactionEngine;
use crate::hooks::bus::{BrainConnector, BusContext, BusVerdict};
use crate::hooks::connectors::{
    evaluate_upstream_supply_chain, gateway_default_pdp_engine, namespace_tool_name,
    split_namespaced_tool, McpGatewayConnector, UpstreamSupplyChainOutcome,
};
use crate::hooks::middleware::{AuditObservation, TrajectoryGuardMiddleware};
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
pub(super) struct CachedUpstreamAdmission {
    pub(super) outcome: UpstreamSupplyChainOutcome,
    pub(super) tools: Vec<Value>,
    fetched_at: Instant,
    pin_policy: String,
    trusted_sha256: String,
}

#[derive(Clone)]
pub(super) struct ManagedUpstream {
    pub(super) cfg: GatewayUpstreamConfig,
    pub(super) transport: Arc<dyn UpstreamTransport>,
    pub(super) cached: Arc<Mutex<Option<CachedUpstreamAdmission>>>,
}

/// MCP Gateway 聚合代理服务端
#[derive(Clone)]
pub struct McpGatewayServer {
    pub(super) native: McpServer,
    pub(super) storage: Storage,
    pub(super) host_cfg: Config,
    pub(super) gateway_cfg: GatewayConfig,
    profile: GatewayProfile,
    identity_cfg: crate::body::IdentityConfig,
    client_name: Arc<Mutex<String>>,
    pub(super) session_id: String,
    pub(super) pdp_engine: Arc<dyn PolicyEngine>,
    pub(super) admin_frozen: bool,
    pub(super) max_autonomy: AutonomyLevel,
    admission_cache_ttl: Duration,
    pub(super) vault: Arc<BoundarySecretVault>,
    pub(super) trajectory: Arc<TrajectoryGuardMiddleware>,
    pub(super) reality_tx: Arc<RealityTransactionEngine>,
    pub(super) audit_sink: Arc<Mutex<Vec<AuditObservation>>>,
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
        let mut loaded_packs = Vec::with_capacity(cfg.gateway.gene_pack_paths.len());
        for raw_path in &cfg.gateway.gene_pack_paths {
            let expanded = expand_tilde_path(raw_path.trim());
            loaded_packs.push(GenePackManifest::from_path(&expanded)?);
        }
        let reality_tx = Arc::new(RealityTransactionEngine::new(loaded_packs)?);
        let upstreams = cfg
            .gateway
            .upstreams
            .iter()
            .map(|up| {
                let transport: Arc<dyn UpstreamTransport> = Arc::new(
                    StdioUpstreamClient::new_with_timeout(up.clone(), cfg.gateway.timeout_ms),
                );
                (up.clone(), transport)
            })
            .collect();
        let mode = PolicyMode::parse_str(&cfg.policy.mode).unwrap_or(PolicyMode::Enforce);
        let max_autonomy =
            AutonomyLevel::parse_str(&cfg.policy.max_autonomy).unwrap_or(AutonomyLevel::L2Supervised);
        let trajectory_window = cfg.policy.trajectory_window.clamp(1, 500);
        let effective_native = match gateway_profile {
            GatewayProfile::Minimal => McpToolProfile::Core,
            GatewayProfile::Full => native_profile,
        };
        let host_cfg = cfg.clone();
        Ok(Self::build_server(
            storage,
            host_cfg,
            cfg.gateway,
            effective_native,
            gateway_profile,
            cfg.identity,
            mode,
            cfg.policy.admin_frozen,
            max_autonomy,
            trajectory_window,
            reality_tx,
            upstreams,
        ))
    }

    /// 使用自定义上游传输构造 Gateway（供集成测试与本地回环微基准复用）
    pub fn with_custom_upstreams(
        storage: Storage,
        gateway_cfg: GatewayConfig,
        gateway_profile: GatewayProfile,
        upstreams: Vec<(GatewayUpstreamConfig, Arc<dyn UpstreamTransport>)>,
    ) -> Self {
        let native_profile = match gateway_profile {
            GatewayProfile::Minimal => McpToolProfile::Core,
            GatewayProfile::Full => McpToolProfile::Full,
        };
        Self::build_server(
            storage,
            Config::default(),
            gateway_cfg,
            native_profile,
            gateway_profile,
            crate::body::IdentityConfig::default(),
            PolicyMode::Enforce,
            false,
            AutonomyLevel::L2Supervised,
            DEFAULT_TRAJECTORY_WINDOW,
            Arc::new(RealityTransactionEngine::default()),
            upstreams,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_server(
        storage: Storage,
        host_cfg: Config,
        gateway_cfg: GatewayConfig,
        native_profile: McpToolProfile,
        gateway_profile: GatewayProfile,
        identity_cfg: crate::body::IdentityConfig,
        policy_mode: PolicyMode,
        admin_frozen: bool,
        max_autonomy: AutonomyLevel,
        trajectory_window: usize,
        reality_tx: Arc<RealityTransactionEngine>,
        upstreams: Vec<(GatewayUpstreamConfig, Arc<dyn UpstreamTransport>)>,
    ) -> Self {
        let mut map = BTreeMap::new();
        for (cfg, transport) in upstreams {
            map.insert(
                cfg.name.clone(),
                ManagedUpstream {
                    cfg,
                    transport,
                    cached: Arc::new(Mutex::new(None)),
                },
            );
        }
        let upstream_names: Vec<String> = map.keys().cloned().collect();
        let pdp_engine: Arc<dyn PolicyEngine> =
            gateway_default_pdp_engine(&upstream_names, policy_mode);
        let mut vault = BoundarySecretVault::new();
        for binding_cfg in &gateway_cfg.secret_bindings {
            if let Err(e) = vault.register(crate::body::ifc_vault::SecretBinding::from_env(
                binding_cfg.key.trim(),
                binding_cfg.allowed_domains.clone(),
                binding_cfg.allowed_headers.clone(),
                binding_cfg.env_var.trim(),
            )) {
                eprintln!(
                    "[Gateway][IFC][WARN] 跳过无效 secret_binding '{}': {}",
                    binding_cfg.key, e
                );
            }
        }
        Self {
            native: McpServer::with_profile(storage.clone(), native_profile),
            storage,
            host_cfg,
            gateway_cfg,
            profile: gateway_profile,
            identity_cfg,
            client_name: Arc::new(Mutex::new(String::new())),
            session_id: format!("mcp-gw-{}-{}", std::process::id(), short_rand_id()),
            pdp_engine,
            admin_frozen,
            max_autonomy,
            admission_cache_ttl: DEFAULT_UPSTREAM_ADMISSION_CACHE_TTL,
            vault: Arc::new(vault),
            trajectory: Arc::new(TrajectoryGuardMiddleware::new(TrajectoryGuard::new(
                trajectory_window,
            ))),
            reality_tx,
            audit_sink: Arc::new(Mutex::new(Vec::new())),
            upstreams: Arc::new(map),
        }
    }

    pub fn with_gene_packs(mut self, packs: Vec<GenePackManifest>) -> Result<Self> {
        self.reality_tx = Arc::new(RealityTransactionEngine::new(packs)?);
        Ok(self)
    }

    pub fn with_host_config(mut self, host_cfg: Config) -> Self {
        self.host_cfg = host_cfg;
        self
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn reality_engine(&self) -> &RealityTransactionEngine {
        &self.reality_tx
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

    pub(super) fn current_identity(&self) -> (String, AgentIdentity) {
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

    pub(super) fn ensure_upstream_admission(&self, managed: &ManagedUpstream) -> CachedUpstreamAdmission {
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

    /// 处理单行 JSON-RPC 2.0 MCP Gateway 请求
    pub fn handle_message(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                return serde_json::to_string(&jsonrpc_err(None, -32700, format!("Parse error: {e}")))
                    .ok();
            }
        };
        let id = req.id.clone()?;
        if req.jsonrpc != "2.0" {
            let msg = format!("Invalid Request: unsupported jsonrpc version '{}'", req.jsonrpc);
            return serde_json::to_string(&jsonrpc_err(Some(id), -32600, msg)).ok();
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
                jsonrpc_ok(
                    id,
                    json!({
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
                    }),
                )
            }
            "notifications/initialized" | "ping" => jsonrpc_ok(id, json!({})),
            "resources/list" => jsonrpc_ok(id, json!({ "resources": [] })),
            "prompts/list" => jsonrpc_ok(id, json!({ "prompts": [] })),
            "tools/list" => jsonrpc_ok(id, self.handle_tools_list(req.params.as_ref())),
            "tools/call" => {
                let params = req.params.unwrap_or(Value::Null);
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
                if tool_name.is_empty() {
                    let deny = gateway_deny_payload(
                        "GATEWAY_INVALID_TOOL_NAME",
                        "Tool name must be non-empty.",
                        "Call `tools/list` to inspect available tool names.",
                        None,
                    );
                    return jsonrpc_ok_str(id, deny);
                }
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if self.admin_frozen {
                    let t0 = Instant::now();
                    let (upstream_label, inv) = match split_namespaced_tool(tool_name) {
                        Some((up, inner)) => {
                            let (cid, ident) = self.current_identity();
                            let conn = McpGatewayConnector::new(cid, ident);
                            let decoded = conn
                                .decode(&json!({ "upstream": up, "tool": inner, "arguments": &args }))
                                .unwrap_or_else(|_| self.build_native_invocation(tool_name, &args).1);
                            (up.to_string(), decoded)
                        }
                        None => ("native".to_string(), self.build_native_invocation(tool_name, &args).1),
                    };
                    let mut ctx = BusContext::new("mcp_gateway_call");
                    ctx.metadata.insert("upstream".to_string(), json!(upstream_label));
                    let reason = format!("policy.admin_frozen=true unconditionally blocks tool call `{tool_name}`.");
                    let recovery = "Clear `[policy].admin_frozen = false` only via authorized host configuration change.";
                    let verdict = BusVerdict::Deny {
                        code: "ADMIN_FROZEN".to_string(),
                        reason: reason.clone(),
                        recovery_hint: recovery.to_string(),
                    };
                    self.trajectory.record_outcome(&inv, true);
                    self.record_observe(&mut ctx, &inv, Some(&verdict), Some("admin_frozen"), t0);
                    return jsonrpc_ok_str(id, gateway_deny_payload("ADMIN_FROZEN", &reason, recovery, None));
                }

                if let Some((upstream, inner_tool)) = split_namespaced_tool(tool_name) {
                    if let Some(managed) = self.upstreams.get(upstream) {
                        let result = self.handle_upstream_call(managed, inner_tool, args);
                        return jsonrpc_ok_str(id, result);
                    }
                    let reason = format!("Upstream `{upstream}` is not registered in [gateway.upstreams].");
                    let recovery = format!("Add [[gateway.upstreams]] with name=\"{upstream}\" and a valid trusted_sha256.");
                    return jsonrpc_ok_str(id, gateway_deny_payload("UNKNOWN_UPSTREAM", &reason, &recovery, None));
                }

                // 原生工具：minimal 模式下非 core 工具返回“错误即导航”
                if self.profile == GatewayProfile::Minimal
                    && !tool_allowed_in_profile(McpToolProfile::Core, tool_name)
                {
                    let reason = format!("Native tool `{tool_name}` is hidden under gateway profile `minimal` to reduce cognitive entropy.");
                    let recovery = "Prefer `body_brief` / `body_state` front-door tools, or restart with `agent-body mcp --gateway --gateway-profile full`.";
                    return jsonrpc_ok_str(
                        id,
                        gateway_deny_payload(
                            "MINIMAL_PROFILE_DEFERRED",
                            &reason,
                            recovery,
                            Some("Use `body_brief` / `body_state`, or pass `--gateway-profile full`."),
                        ),
                    );
                }

                return self.handle_native_call(id, trimmed, tool_name, args);
            }
            _ => jsonrpc_err(Some(id), -32601, format!("Method not found: {}", req.method)),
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

fn jsonrpc_ok(id: Value, result: Value) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id: Some(id),
        result: Some(result),
        error: None,
    }
}

pub(super) fn jsonrpc_ok_str(id: Value, result: Value) -> Option<String> {
    serde_json::to_string(&jsonrpc_ok(id, result)).ok()
}

fn jsonrpc_err(id: Option<Value>, code: i32, message: String) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: None,
        error: Some(JsonRpcError {
            code,
            message,
            data: None,
        }),
    }
}

fn gateway_deny_payload(
    code: &str,
    reason: &str,
    recovery: &str,
    extra_recovery_hint: Option<&str>,
) -> Value {
    let mut verdict = json!({ "decision": "deny", "code": code });
    if let (Some(hint), Some(obj)) = (extra_recovery_hint, verdict.as_object_mut()) {
        obj.insert("recovery_hint".to_string(), Value::String(hint.to_string()));
    }
    json!({
        "content": [{
            "type": "text",
            "text": format!("[GATEWAY_DENY] code={code}\nReason: {reason}\nRecovery: {recovery}"),
        }],
        "isError": true,
        "gatewayVerdict": verdict,
    })
}

fn short_rand_id() -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    raw.get(..8).unwrap_or(&raw).to_string()
}

fn expand_tilde_path(raw: &str) -> std::path::PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return std::path::PathBuf::from(home).join(rest);
        }
    }
    std::path::PathBuf::from(raw)
}

