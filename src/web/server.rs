use std::sync::Arc;
use std::time::Instant;
use tokio::net::TcpListener;
use tokio::sync::broadcast;

use crate::body::obs_log::{emit_obs_log, is_json_log_mode, resolve_trace_context};
use crate::storage::{Storage, StorageProvider};
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};
use crate::web::api;
use crate::web::assets;
use crate::web::audit_api;
use crate::web::parity_api;
use crate::web::policy_guard::{enforce_http_policy, is_state_changing_request};

/// Web 服务器配置
#[derive(Debug, Clone)]
pub struct WebConfig {
    pub host: String,
    pub port: u16,
    pub auth_token: Option<String>,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8765,
            auth_token: None,
        }
    }
}

impl WebConfig {
    /// 判断是否绑定在非回环地址（如 0.0.0.0 或局域网 IP）
    pub fn is_non_loopback(&self) -> bool {
        !matches!(self.host.trim(), "127.0.0.1" | "localhost" | "::1")
    }
}

/// 恒定时间字节比较，降低 Bearer Token 时序侧信道风险
pub(super) fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 统一生成 403 Forbidden JSON 响应
pub(super) fn forbidden_json(message: &str) -> HttpResponse {
    HttpResponse::error_json(StatusCode::FORBIDDEN, message)
}

#[allow(clippy::too_many_arguments)]
fn record_web_audit(
    storage_facade: &Storage,
    is_mesh: bool,
    req: &HttpRequest,
    outcome: &str,
    elapsed_us: i64,
    status_code: u16,
    trace_id: &str,
    traceparent: &str,
    policy_denied: bool,
) {
    let mut delta = serde_json::json!({
        "status": status_code,
        "trace_id": trace_id,
        "traceparent": traceparent,
    });
    if policy_denied {
        delta["policy"] = serde_json::Value::String("denied".to_string());
    }
    crate::audit::AuditLogger::record_best_effort(
        storage_facade,
        crate::audit::AuditEventInput::in_agent(
            if is_mesh { "mesh" } else { "web" },
            if is_mesh { "mesh_collab" } else { "web_api" },
            format!("{} {}", req.method.as_str(), req.path),
        )
        .with_target("endpoint", req.path.clone())
        .with_outcome(outcome)
        .with_elapsed_us(elapsed_us)
        .with_delta(delta),
    );
}

fn emit_web_obs_log(req: &HttpRequest, status_code: u16, trace_id: &str, elapsed_us: u64) {
    if !is_json_log_mode() {
        return;
    }
    let lvl = if status_code >= 500 {
        "ERROR"
    } else if status_code >= 400 {
        "WARN"
    } else {
        "INFO"
    };
    emit_obs_log(
        lvl,
        "web",
        Some(trace_id),
        &format!("{} {} -> {}", req.method.as_str(), req.path, status_code),
        Some(elapsed_us),
        None,
    );
}

/// 严格解析 `Authorization: Bearer <token>` 请求头（大小写不敏感 scheme，拒绝裸 token）。
pub(super) fn extract_bearer_token(auth_header: &str) -> Option<&str> {
    let (scheme, rest) = auth_header.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    (!token.is_empty()).then_some(token)
}

/// 统一校验写端点与敏感端点的 Bearer Token 鉴权
pub(super) fn check_write_or_sensitive_auth(
    req: &HttpRequest,
    auth_token: &Option<String>,
    require_token_if_empty: bool,
) -> Option<HttpResponse> {
    let is_public_read = req.method == Method::Get
        && (matches!(req.path.as_str(), "/" | "/index.html" | "/favicon.ico" | "/api/v1/health")
            || req.path.starts_with("/assets/"));
    let is_non_loopback_read = require_token_if_empty
        && req.method == Method::Get
        && !is_public_read
        && (req.path.starts_with("/api/") || req.path == "/metrics");
    let is_protected = is_state_changing_request(req) || is_non_loopback_read;
    if !is_protected {
        return None;
    }

    match auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(expected) => {
            let auth_header = req.headers.get("authorization").map(String::as_str).unwrap_or("");
            let Some(token) = extract_bearer_token(auth_header) else {
                return Some(crate::web::api::WebResponse::error(
                    StatusCode::UNAUTHORIZED,
                    "Unauthorized: invalid or missing Bearer auth_token",
                ));
            };
            if !constant_time_eq(token, expected) {
                return Some(crate::web::api::WebResponse::error(
                    StatusCode::UNAUTHORIZED,
                    "Unauthorized: invalid or missing Bearer auth_token",
                ));
            }
            None
        }
        None if require_token_if_empty => Some(crate::web::api::WebResponse::error(
            StatusCode::FORBIDDEN,
            "Forbidden: write and sensitive endpoints require [web].auth_token",
        )),
        None => None,
    }
}

/// Web 服务器实例
pub struct WebServer {
    config: WebConfig,
    storage: Storage,
    start_time: Instant,
    event_tx: broadcast::Sender<String>,
    oidc_verifier: Option<Arc<crate::web::oidc::OidcVerifier>>,
    im_gateway_config: Arc<crate::config::ImGatewayConfig>,
    ha_coordinator: Option<Arc<crate::mesh::ha::HaCoordinator>>,
}

impl WebServer {
    pub fn new(config: WebConfig, storage: Arc<dyn StorageProvider>) -> Self {
        Self::from_storage(config, Storage::new(storage))
    }

    /// 持有完整 `Storage` 门面的构造函数（保留 SQLite 专有能力如 6 维抗熵增巡检）
    pub fn from_storage(config: WebConfig, storage: Storage) -> Self {
        let (event_tx, _) = broadcast::channel(128);
        Self {
            config,
            storage,
            start_time: Instant::now(),
            event_tx,
            oidc_verifier: None,
            im_gateway_config: Arc::new(crate::config::ImGatewayConfig::default()),
            ha_coordinator: None,
        }
    }

    /// 启用/配置外部 OIDC/SSO 验证器（仅在 `oidc.enabled == true` 时激活）
    pub fn with_oidc(mut self, oidc: crate::config::OidcConfig) -> Self {
        if oidc.enabled {
            self.oidc_verifier = Some(Arc::new(crate::web::oidc::OidcVerifier::new(oidc)));
        } else {
            self.oidc_verifier = None;
        }
        self
    }

    /// 启用/配置双向 IM 审批网关（飞书 / 钉钉 / Slack）
    pub fn with_im_gateway(mut self, im_gateway: crate::config::ImGatewayConfig) -> Self {
        self.im_gateway_config = Arc::new(im_gateway);
        self
    }

    /// 启用/配置多节点 HA 控制面租约协调器 (RFC 38 Wave 3)
    pub fn with_ha(mut self, ha: Arc<crate::mesh::ha::HaCoordinator>) -> Self {
        self.ha_coordinator = Some(ha);
        self
    }

    /// 获取事件广播发送器
    pub fn event_broadcaster(&self) -> broadcast::Sender<String> {
        self.event_tx.clone()
    }

    /// 广播事件给所有 SSE 客户端
    pub fn broadcast_event(&self, event: &str) {
        if self.event_tx.receiver_count() > 0 && self.event_tx.send(event.to_string()).is_err() {
            eprintln!("[Web][WARN] SSE 广播投递失败");
        }
    }

    /// 启动 HTTP 服务主循环
    pub async fn run(&self) -> anyhow::Result<()> {
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let listener = TcpListener::bind(&addr).await?;
        self.run_with_listener(listener).await
    }

    /// 基于已绑定的 `TcpListener` 启动 HTTP 服务主循环（消除随机端口探测到重新绑定之间的竞争窗口）
    pub async fn run_with_listener(&self, listener: TcpListener) -> anyhow::Result<()> {
        let bound_port = listener.local_addr().ok().map(|a| a.port());
        let addr = listener
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_else(|_| format!("{}:{}", self.config.host, self.config.port));

        if crate::body::obs_log::is_json_log_mode() {
            emit_obs_log(
                "INFO",
                "web",
                None,
                &format!("Agent Body Web Dashboard listening on http://{addr}"),
                None,
                None,
            );
        } else {
            println!("╭────────────────────────────────────────────────────────────╮");
            println!("│  🌐 Agent Body Web Dashboard                       │");
            println!("│  URL: http://{:<45} │", addr);
            println!("╰────────────────────────────────────────────────────────────╯");
        }

        let non_loopback = self.config.is_non_loopback();
        let has_token = self
            .config
            .auth_token
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !has_token {
            let warn_msg = if non_loopback {
                format!(
                    "服务绑定在非回环地址 `{}` 且未配置 [web].auth_token / AGENT_BODY_WEB_TOKEN；所有 API 读/写端点、SSE 与 /metrics 将强制返回 403 Forbidden（静态首页仍可访问）。",
                    self.config.host
                )
            } else {
                format!(
                    "服务绑定在 `{}` 且未配置 [web].auth_token；所有写端点与 /api/v1/env/gc 将强制返回 403 Forbidden（回环只读端点免鉴权）。",
                    self.config.host
                )
            };
            emit_obs_log("WARN", "web", None, &warn_msg, None, None);
        }

        let storage = self.storage.clone();
        let start_time = self.start_time;
        let event_tx = self.event_tx.clone();
        let auth_token = self.config.auth_token.clone();
        let oidc_verifier = self.oidc_verifier.clone();
        let im_gateway_config = self.im_gateway_config.clone();
        let ha_coordinator = self.ha_coordinator.clone();
        let _ha_shutdown = if let Some(ha) = ha_coordinator.as_ref() {
            if ha.is_enabled() {
                let ha_init = Arc::clone(ha);
                if let Ok(Err(e)) = tokio::task::spawn_blocking(move || ha_init.tick_election()).await {
                    eprintln!("[HA][WARN] initial tick_election failed: {e}");
                }
                Some(ha.spawn_heartbeat())
            } else {
                None
            }
        } else {
            None
        };

        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let storage = storage.clone();
                    let event_tx = event_tx.clone();
                    let auth_token = auth_token.clone();
                    let oidc_verifier = oidc_verifier.clone();
                    let im_gateway_config = im_gateway_config.clone();
                    let ha_coordinator = ha_coordinator.clone();
                    tokio::spawn(async move {
                        if let Err(e) = super::connection::handle_connection(
                            stream,
                            storage,
                            start_time,
                            event_tx,
                            auth_token,
                            non_loopback,
                            bound_port,
                            oidc_verifier,
                            im_gateway_config,
                            ha_coordinator,
                        )
                        .await
                        {
                            eprintln!("[Web] Connection error: {}", e);
                        }
                    });
                }
                Err(e) => {
                    eprintln!("[Web] Accept failed: {}", e);
                }
            }
        }
    }

    /// 持有 Arc<dyn StorageProvider> 的完整路由分发（默认本机回环策略）
    pub fn route_request_arc(
        req: &HttpRequest,
        storage: Arc<dyn StorageProvider>,
        start_time: &Instant,
        auth_token: &Option<String>,
    ) -> HttpResponse {
        Self::route_request_arc_with_policy(req, storage, start_time, auth_token, false)
    }

    /// 持有 Arc<dyn StorageProvider> 的完整路由分发（支持非回环强制鉴权策略）
    pub fn route_request_arc_with_policy(
        req: &HttpRequest,
        storage: Arc<dyn StorageProvider>,
        start_time: &Instant,
        auth_token: &Option<String>,
        enforce_token_for_writes: bool,
    ) -> HttpResponse {
        Self::route_request_storage_with_policy(req, Storage::new(storage), start_time, auth_token, enforce_token_for_writes)
    }

    /// 持有完整 `Storage` 门面的路由分发（支持 SQLite 专有 6 维抗熵增与非回环强制鉴权）
    pub fn route_request_storage_with_policy(
        req: &HttpRequest,
        storage: Storage,
        start_time: &Instant,
        auth_token: &Option<String>,
        enforce_token_for_writes: bool,
    ) -> HttpResponse {
        Self::route_request_storage_with_policy_and_port(
            req,
            storage,
            start_time,
            auth_token,
            enforce_token_for_writes,
            None,
        )
    }

    /// 持有完整 `Storage` 门面的路由分发（带绑定端口，用于 DNS rebinding 与跨端口 CSRF 防护）
    pub fn route_request_storage_with_policy_and_port(
        req: &HttpRequest,
        storage: Storage,
        start_time: &Instant,
        auth_token: &Option<String>,
        enforce_token_for_writes: bool,
        bound_port: Option<u16>,
    ) -> HttpResponse {
        Self::route_request_storage_with_policy_and_port_and_principal(
            req,
            storage,
            start_time,
            auth_token,
            enforce_token_for_writes,
            bound_port,
            None,
        )
    }

    /// 持有完整 `Storage` 门面与可选已验 OIDC 主体的路由分发
    #[allow(clippy::too_many_arguments)]
    pub(super) fn route_request_storage_with_policy_and_port_and_principal(
        req: &HttpRequest,
        storage: Storage,
        start_time: &Instant,
        auth_token: &Option<String>,
        enforce_token_for_writes: bool,
        bound_port: Option<u16>,
        verified_principal: Option<crate::web::oidc::VerifiedPrincipal>,
    ) -> HttpResponse {
        Self::route_request_storage_with_policy_and_port_and_principal_and_im(
            req,
            storage,
            start_time,
            auth_token,
            enforce_token_for_writes,
            bound_port,
            verified_principal,
            &crate::config::ImGatewayConfig::default(),
            false,
        )
    }

    /// 持有完整 `Storage` 门面、可选已验 OIDC 主体与 IM 网关配置的路由分发
    #[allow(clippy::too_many_arguments)]
    pub(super) fn route_request_storage_with_policy_and_port_and_principal_and_im(
        req: &HttpRequest,
        storage: Storage,
        start_time: &Instant,
        auth_token: &Option<String>,
        enforce_token_for_writes: bool,
        bound_port: Option<u16>,
        verified_principal: Option<crate::web::oidc::VerifiedPrincipal>,
        im_gateway_config: &crate::config::ImGatewayConfig,
        oidc_enabled: bool,
    ) -> HttpResponse {
        if req.method == Method::Head {
            let mut get_req = req.clone();
            get_req.method = Method::Get;
            let mut resp = Self::route_request_storage_with_policy_and_port_and_principal_and_im(
                &get_req,
                storage,
                start_time,
                auth_token,
                enforce_token_for_writes,
                bound_port,
                verified_principal,
                im_gateway_config,
                oidc_enabled,
            );
            resp.body.clear();
            return resp;
        }
        let static_token_opt: Option<String> = if verified_principal.is_some() {
            None
        } else {
            auth_token.clone()
        };
        let auth_token = &static_token_opt;
        let storage_facade = storage;
        let storage = storage_facade.provider().clone();
        let host_hdr = req.headers.get("host").map(String::as_str);
        if !crate::web::http::is_allowed_host_for_server(
            host_hdr,
            bound_port,
            enforce_token_for_writes,
        ) {
            return forbidden_json("Untrusted Host");
        }
        if let Some(origin) = req.headers.get("origin") {
            if !crate::web::http::is_trusted_origin_for_server(
                origin,
                host_hdr,
                bound_port,
                enforce_token_for_writes,
            ) {
                return forbidden_json("Untrusted Origin");
            }
        }
        let _identity_scope = crate::body::enter_identity_scope(crate::body::agent_identity::web_identity());
        let t0 = Instant::now();
        let (trace_id, traceparent) = resolve_trace_context(
            req.headers.get("traceparent").map(String::as_str),
            req.headers.get("x-trace-id").map(String::as_str),
        );
        let should_audit = matches!(req.method, Method::Post | Method::Put | Method::Delete)
            || req.path == "/api/v1/env/gc"
            || req.path == "/api/v1/links/repair"
            || req.path.starts_with("/api/v1/mesh/");
        let is_mesh = req.path.starts_with("/api/v1/mesh/");

        // /api/v1/mesh/dialogue 与 /api/v1/mesh/transfer 内置 MeshEnvelope v1.0 HMAC-SHA256 零信任签名校验；
        // 携带 X-Body-Federated-Token 的 /api/v1/mesh/* 请求交由各 handler 执行 fail-closed Ed25519 双轨鉴权。
        let uses_envelope_auth = matches!(
            req.path.as_str(),
            "/api/v1/mesh/dialogue" | "/api/v1/mesh/transfer"
        );
        let uses_federated_auth = is_mesh && crate::mesh::federation::has_federated_token_header(req);
        let im_callback_channel = if req.method == Method::Post {
            crate::web::im_gateway::channel_from_callback_path(&req.path)
        } else {
            None
        };
        let is_im_callback = im_callback_channel.is_some();
        if verified_principal.is_none() && !uses_envelope_auth && !uses_federated_auth && !is_im_callback {
            if let Some(mut err_resp) =
                check_write_or_sensitive_auth(req, auth_token, enforce_token_for_writes)
            {
                let elapsed_us = t0.elapsed().as_micros() as u64;
                if should_audit {
                    record_web_audit(
                        &storage_facade,
                        is_mesh,
                        req,
                        "blocked",
                        elapsed_us as i64,
                        err_resp.status.0,
                        &trace_id,
                        &traceparent,
                        false,
                    );
                }
                err_resp.headers.insert("X-Trace-Id".to_string(), trace_id.clone());
                err_resp.headers.insert("traceparent".to_string(), traceparent.clone());
                emit_web_obs_log(req, err_resp.status.0, &trace_id, elapsed_us);
                return err_resp;
            }
        }
        if is_state_changing_request(req) && !req.body.is_empty() && !is_im_callback {
            let is_json = req
                .headers
                .get("content-type")
                .and_then(|v| v.split(';').next())
                .map(|v| {
                    let mime = v.trim().to_ascii_lowercase();
                    mime == "application/json" || mime.ends_with("+json")
                })
                .unwrap_or(false);
            if !is_json {
                let mut resp = HttpResponse::error_json(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "State-changing requests with a body require application/json",
                );
                resp.headers.insert("X-Trace-Id".to_string(), trace_id);
                resp.headers.insert("traceparent".to_string(), traceparent);
                return resp;
            }
        }
        if let Some(mut response) = enforce_http_policy(req, storage.as_ref()) {
            if should_audit {
                record_web_audit(
                    &storage_facade,
                    is_mesh,
                    req,
                    "blocked",
                    t0.elapsed().as_micros() as i64,
                    response.status.0,
                    &trace_id,
                    &traceparent,
                    true,
                );
            }
            response.headers.insert("X-Trace-Id".to_string(), trace_id);
            response.headers.insert("traceparent".to_string(), traceparent);
            return response;
        }
        let mut resp = if let Some(ch) = im_callback_channel {
            crate::web::im_gateway::handle_im_callback(req, storage.as_ref(), im_gateway_config, ch)
        } else {
            match (req.method.clone(), req.path.as_str()) {
            (Method::Get, "/api/v1/auth/whoami") => {
                if let Some(principal) = verified_principal.as_ref() {
                    api::WebResponse::success(serde_json::json!({
                        "sub": principal.sub,
                        "email": principal.email,
                        "groups": principal.groups,
                        "role": principal.role.as_str(),
                        "method": principal.method,
                        "effective_actor": principal.effective_actor(),
                    }))
                } else if let Some(expected) =
                    auth_token.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    let auth_header = req.headers.get("authorization").cloned().unwrap_or_default();
                    let tok = auth_header.strip_prefix("Bearer ").unwrap_or(&auth_header);
                    if constant_time_eq(tok, expected) {
                        api::WebResponse::success(serde_json::json!({
                            "sub": "static-token",
                            "email": "",
                            "groups": [],
                            "role": "admin",
                            "method": "static",
                            "effective_actor": "static-token",
                        }))
                    } else {
                        api::WebResponse::error(
                            StatusCode::UNAUTHORIZED,
                            "Unauthorized: invalid or missing Bearer token",
                        )
                    }
                } else {
                    api::WebResponse::error(
                        StatusCode::UNAUTHORIZED,
                        "Unauthorized: authentication required",
                    )
                }
            }
            (Method::Get, "/api/v1/status") => api::handle_health(storage.as_ref(), start_time),
            (Method::Get, "/api/v1/env") => api::handle_overview_with_storage(&storage_facade),
            (Method::Get, "/api/v1/overview") => api::handle_overview_with_storage(&storage_facade),
            (Method::Get, "/api/v1/brief") => parity_api::handle_brief(req, storage),
            (Method::Post, "/api/v1/placement/suggest") => parity_api::handle_placement_suggest(req, storage),
            (Method::Get, "/api/v1/placement/learn") => parity_api::handle_placement_learn(req, storage),
            (Method::Get, "/api/v1/assets/search") | (Method::Get, "/api/v1/asset/search") => {
                parity_api::handle_assets_search(req, storage.as_ref())
            }
            (Method::Get, "/api/v1/assets/segments") => parity_api::handle_assets_segments(req, storage.as_ref()),
            (Method::Post, "/api/v1/assets/register") => parity_api::handle_assets_register(req, storage.as_ref()),
            (Method::Post, "/api/v1/assets/scan") | (Method::Post, "/api/v1/asset/scan") => {
                parity_api::handle_assets_scan(req, storage)
            }
            (Method::Get, "/api/v1/facts/port-check") => parity_api::handle_facts_port_check(req),
            (Method::Get, "/api/v1/facts/query") => parity_api::handle_facts_query(req),
            (Method::Get, "/api/v1/links/audit") => parity_api::handle_links_audit(storage),
            (Method::Post, "/api/v1/links/repair") => parity_api::handle_links_repair(req, storage),
            (Method::Get, "/api/v1/links/mermaid") => parity_api::handle_links_mermaid(req, storage),
            (Method::Post, "/api/v1/links/mermaid") => parity_api::handle_links_mermaid(req, storage),
            (Method::Get, "/api/v1/links/codegraph") => parity_api::handle_links_codegraph(req),
            (Method::Post, "/api/v1/hooks/pre") => parity_api::handle_hooks_pre(req, storage),
            (Method::Post, "/api/v1/hooks/post") => parity_api::handle_hooks_post(req, storage),
            (Method::Get, "/api/v1/hooks/generate") => parity_api::handle_hooks_generate(req),
            (Method::Get, "/api/v1/analytics/heatmap") => parity_api::handle_analytics_heatmap(req, storage),
            (Method::Get, "/api/v1/analytics/trend") => parity_api::handle_analytics_trend(req, storage),
            (Method::Post, "/api/v1/analytics/export") => parity_api::handle_analytics_export(req, storage),
            (Method::Post, "/api/v1/memories/add") | (Method::Post, "/api/v1/memory") => {
                parity_api::handle_memories_add(req, storage)
            }
            (Method::Get, "/api/v1/memories/search") | (Method::Get, "/api/v1/memory/search") => {
                parity_api::handle_memories_search(req, storage)
            }
            (Method::Get, "/api/v1/memories/audit") => parity_api::handle_memories_audit(req, storage),
            (Method::Post, "/api/v1/memories/audit") => parity_api::handle_memories_audit_action(req, storage),
            (Method::Get, "/api/v1/memories/demoted") => parity_api::handle_memories_demoted(req, storage),
            (Method::Get, "/api/v1/env/gc") => parity_api::handle_env_gc(req),
            (Method::Post, "/api/v1/env/gc") => parity_api::handle_env_gc_post(req, storage),
            (Method::Post, "/api/v1/session/close") => parity_api::handle_session_close(req, storage),
            (Method::Post, "/api/v1/locks/acquire") => parity_api::handle_locks_acquire(req, storage, auth_token),
            (Method::Post, "/api/v1/locks/wait") => parity_api::handle_locks_wait(req, storage, auth_token),
            (Method::Get, "/api/v1/ecosystem/service-check") => parity_api::handle_service_check(req, storage),
            (Method::Get, "/api/v1/mesh/query") => parity_api::handle_mesh_query(req, storage.as_ref()),
            (Method::Get, "/api/v1/parity/matrix") => parity_api::handle_parity_matrix(storage),
            (Method::Get, "/api/v1/demo/scenarios") => parity_api::handle_demo_scenarios(),
            (Method::Post, "/api/v1/demo/run") => parity_api::handle_demo_run(req, storage),
            (Method::Post, "/api/v1/demo/reset") => parity_api::handle_demo_reset(storage.as_ref()),
            (Method::Get, "/api/v1/demo/roi") => parity_api::handle_demo_roi(storage.as_ref()),
            (Method::Get, "/api/v1/benchmark/workloads") => parity_api::handle_benchmark_workloads(),
            (Method::Post, "/api/v1/benchmark/run") => parity_api::handle_benchmark_run(req, storage),
            (Method::Get, "/api/v1/benchmark/report") => parity_api::handle_benchmark_report(req, storage.as_ref()),
            (Method::Get, "/api/v1/benchmark/ledger") => parity_api::handle_benchmark_ledger(req, storage.as_ref()),
            (Method::Get, "/api/v1/benchmark/compare") => parity_api::handle_benchmark_compare(req, storage.as_ref()),
            (Method::Get, "/api/v1/benchmark/competitors") => parity_api::handle_benchmark_competitors(req, storage),
            (Method::Post, "/api/v1/benchmark/reset") => parity_api::handle_benchmark_reset(storage.as_ref()),
            (Method::Get, "/api/v1/feedback") => parity_api::handle_feedback_list(storage.clone()),
            (Method::Post, "/api/v1/feedback") => parity_api::handle_feedback_post(req, storage.clone()),
            (Method::Get, "/api/v1/audit/events") => parity_api::handle_audit_query(req, storage.clone()),
            (Method::Get, "/api/v1/audit/summary") => parity_api::handle_audit_summary(req, storage.clone()),
            (Method::Post, "/api/v1/audit/evolve") => parity_api::handle_audit_evolve(req, storage.clone()),
            (Method::Post, "/api/v1/audit/export") => parity_api::handle_audit_export(req, storage.clone()),
            (Method::Get, "/api/v1/body/manifest") => parity_api::handle_body_manifest(storage.clone()),
            (Method::Get, "/api/v1/body/vitals") => parity_api::handle_body_vitals(storage.clone()),
            (Method::Get, "/api/v1/body/envelope") => parity_api::handle_body_envelope(req),
            (Method::Get, "/api/v1/body/checkpoints") => parity_api::handle_body_checkpoints(req, storage.clone()),
            (Method::Get, "/api/v1/body/peers") => parity_api::handle_body_peers(),
            (Method::Get, "/api/v1/body/branches") => {
                parity_api::handle_body_branches_storage(&storage_facade)
            }
            (Method::Post, "/api/v1/body/handoff") => parity_api::handle_body_handoff(req, storage.clone()),
            (Method::Post, "/api/v1/body/resume") => parity_api::handle_body_resume(req, storage.clone()),
            (Method::Post, "/api/v1/body/heal") => parity_api::handle_body_heal(storage.clone()),
            (Method::Post, "/api/v1/body/perf/snapshot") => parity_api::handle_body_perf_snapshot(req, storage.clone()),
            (Method::Get, "/api/v1/body/perf/report") | (Method::Get, "/api/v1/body/perf/awr") => {
                parity_api::handle_body_perf_report(req, storage.clone())
            }
            (Method::Post, "/api/v1/body/perf/report") | (Method::Post, "/api/v1/body/perf/awr") => {
                parity_api::handle_body_perf_report_post(req, storage.clone())
            }
            (Method::Post, "/api/v1/body/perf/delete") => parity_api::handle_body_perf_delete(req, storage.clone()),
            (Method::Delete, "/api/v1/body/perf/delete") => parity_api::handle_body_perf_delete(req, storage.clone()),
            (Method::Post, "/api/v1/body/perf/tune") => parity_api::handle_body_perf_tune(storage.clone()),
            (Method::Get, "/api/v1/body/runtime-mode") => parity_api::handle_body_runtime_mode_get(),
            (Method::Post, "/api/v1/body/runtime-mode") => parity_api::handle_body_runtime_mode_post(req, storage.clone()),
            (Method::Get, "/api/v1/body/ab-report") => parity_api::handle_body_ab_report(req, storage.clone()),
            (Method::Post, "/api/v1/body/ab-compare") => parity_api::handle_body_ab_compare(req, storage.clone()),
            (Method::Get, "/api/v1/body/evolution") => parity_api::handle_body_evolution(req, storage.clone()),
            (Method::Post, "/api/v1/body/evolution/snapshot") => parity_api::handle_body_evolution_snapshot(req, storage.clone()),
            (Method::Get, "/api/v1/body/undo") => parity_api::handle_body_undo(req),
            (Method::Get, "/api/v1/body/taint") => parity_api::handle_body_taint(req),
            (Method::Get, "/api/v1/body/tasks") => parity_api::handle_body_tasks(storage.clone()),
            (Method::Get, "/api/v1/body/approvals/pending") => {
                parity_api::handle_body_approvals_pending(storage.clone())
            }
            (Method::Post, "/api/v1/body/approvals/request") => {
                parity_api::handle_body_approvals_request(req, storage.clone(), auth_token)
            }
            (Method::Post, "/api/v1/body/approvals/decide") => {
                parity_api::handle_body_approvals_decide(
                    req,
                    storage.clone(),
                    auth_token,
                    verified_principal.as_ref(),
                    oidc_enabled,
                )
            }
            (Method::Get, "/api/v1/body/sagas") => {
                parity_api::handle_body_sagas(req, storage.clone())
            }
            (Method::Get, "/api/v1/body/change-window") => {
                parity_api::handle_body_change_window(req)
            }
            (Method::Get, "/api/v1/body/delegations") => {
                parity_api::handle_body_delegations(storage.clone())
            }
            (Method::Get, "/api/v1/body/feature-scorecard") => parity_api::handle_body_feature_scorecard(req, storage.clone()),
            (Method::Get, "/api/v1/body/receipts") => parity_api::handle_body_receipts(req, storage.clone()),
            (Method::Get, "/api/v1/body/idempotency") => parity_api::handle_body_idempotency(req, storage.clone()),
            (Method::Get, "/api/v1/body/sovereign-ledger") => audit_api::handle_body_sovereign_ledger(req, storage.clone()),
            (Method::Get, "/api/v1/audit/agent-trace") => audit_api::handle_audit_agent_trace(req),
            (Method::Get, "/api/v1/audit/chain/verify") => {
                audit_api::handle_audit_chain_verify(req, storage.clone())
            }
            (Method::Post, "/api/v1/policy/approve") => {
                audit_api::handle_policy_approve(req, storage.as_ref(), auth_token)
            }
            (Method::Post, "/api/v1/audit/outbox/flush") => {
                audit_api::handle_audit_outbox_flush(req, storage.as_ref())
            }
            (Method::Get, "/api/v1/hooks/token-audit") => audit_api::handle_hooks_token_audit(req),
            (Method::Get, "/api/v1/hooks/replay-bench") => audit_api::handle_hooks_replay_bench(req),
            (Method::Get, "/api/v1/hooks/read-ledger/cross-session") => {
                audit_api::handle_hooks_cross_session_digests(req)
            }
            (Method::Post, "/api/v1/hooks/read-ledger/cross-session/prune") => {
                audit_api::handle_hooks_cross_session_digests_prune(req, auth_token)
            }
            (Method::Get, "/api/v1/scan-policies") => parity_api::handle_scan_policies_list(storage),
            (Method::Post, "/api/v1/scan-policies") => parity_api::handle_scan_policies_upsert(req, storage),
            (Method::Delete, "/api/v1/scan-policies") => parity_api::handle_scan_policies_delete(req, storage),
            (Method::Post, "/api/v1/mesh/locks/acquire") => crate::mesh::handle_mesh_lock_acquire(req, storage, auth_token),
            (Method::Post, "/api/v1/mesh/locks/renew") => crate::mesh::http_leases::handle_mesh_lock_renew(req, storage, auth_token),
            (Method::Post, "/api/v1/mesh/locks/release") => crate::mesh::http_leases::handle_mesh_lock_release(req, storage, auth_token),
            (Method::Get, "/metrics") | (Method::Get, "/api/v1/metrics") => {
                let text = crate::body::perf::render_flagship_prometheus_metrics(
                    storage.as_ref(),
                    start_time.elapsed().as_secs_f64(),
                );
                HttpResponse::prometheus(&text)
            }
            _ => parity_api::try_route_prefixed(req, &storage_facade, auth_token)
                .unwrap_or_else(|| Self::route_request(req, storage.as_ref(), start_time, auth_token)),
            }
        };
        let elapsed_us = t0.elapsed().as_micros() as u64;
        if should_audit {
            let status_code = resp.status.0;
            let outcome = if status_code == 401 || status_code == 403 {
                "blocked"
            } else if status_code >= 500 {
                "failed"
            } else if status_code >= 400 {
                "warn"
            } else {
                "success"
            };
            record_web_audit(
                &storage_facade,
                is_mesh,
                req,
                outcome,
                elapsed_us as i64,
                status_code,
                &trace_id,
                &traceparent,
                false,
            );
        }
        resp.headers.insert("X-Trace-Id".to_string(), trace_id.clone());
        resp.headers.insert("traceparent".to_string(), traceparent);
        emit_web_obs_log(req, resp.status.0, &trace_id, elapsed_us);
        resp
    }

    /// 统一路由分发逻辑
    pub fn route_request(
        req: &HttpRequest,
        storage: &dyn StorageProvider,
        start_time: &Instant,
        auth_token: &Option<String>,
    ) -> HttpResponse {
        if req.method == Method::Head {
            let mut get_req = req.clone();
            get_req.method = Method::Get;
            let mut resp = Self::route_request(&get_req, storage, start_time, auth_token);
            resp.body.clear();
            return resp;
        }
        // 静态资源分发
        if req.method == Method::Get {
            match req.path.as_str() {
                "/" | "/index.html" => return assets::serve_index(),
                "/app.css" => return assets::serve_css(),
                "/app.js" => return assets::serve_js(),
                "/theme-init.js" => return assets::serve_theme_init_js(),
                "/deck" => return assets::serve_deck(),
                "/presentation" => return assets::serve_presentation(),
                _ => {}
            }
        }

        // RESTful API 路由
        match (req.method.clone(), req.path.as_str()) {
            (Method::Get, "/api/v1/health") => api::handle_health(storage, start_time),
            (Method::Get, "/api/v1/overview") => api::handle_overview(storage),
            (Method::Get, "/api/v1/facts") => api::handle_facts(storage),
            (Method::Get, "/api/v1/ecosystem") => api::handle_ecosystem(req, storage),
            (Method::Get, "/api/v1/ecosystem/route") => api::handle_ecosystem_route(req, storage),
            (Method::Get, "/api/v1/governance") => api::handle_governance(req, storage),
            (Method::Get, "/api/v1/mesh/status") => api::handle_mesh_status(storage),
            (Method::Get, "/api/v1/topology") => crate::web::topology::handle_topology(storage),
            (Method::Get, "/api/v1/topology/impact") => crate::web::topology::handle_topology_impact(req, storage),
            (Method::Get, "/api/v1/locks") => crate::web::locks_api::handle_locks_list(storage),
            (Method::Get, "/api/v1/locks/history") => crate::web::locks_api::handle_locks_history(storage),
            (Method::Get, "/api/v1/locks/wait-queue") => crate::web::locks_api::handle_locks_wait_queue(storage),
            (Method::Get, "/api/v1/locks/deadlocks") => crate::web::locks_api::handle_locks_deadlocks(storage),
            (Method::Post, "/api/v1/locks/release") => crate::web::locks_api::handle_lock_release(req, storage, auth_token),
            (Method::Get, "/api/v1/mesh/ping") => crate::mesh::handle_mesh_ping(req, auth_token),
            (Method::Get, "/api/v1/mesh/facts") => crate::mesh::handle_mesh_facts(req, auth_token),
            (Method::Get, "/api/v1/mesh/body_manifest") => crate::mesh::handle_mesh_body_manifest(req, storage, auth_token),
            (Method::Get, "/api/v1/mesh/locks") => crate::mesh::handle_mesh_locks(req, storage, auth_token),
            (Method::Get, "/api/v1/mesh/graph") => crate::mesh::handle_mesh_graph(req, storage, auth_token),
            (Method::Post, "/api/v1/mesh/dialogue") => crate::mesh::handle_mesh_dialogue_http(req, storage, auth_token),
            (Method::Post, "/api/v1/mesh/transfer") => crate::mesh::handle_mesh_transfer_http(req, storage, auth_token),
            // Phase 87: Active Session Live View
            (Method::Get, "/api/v1/sessions/active") => crate::web::session_api::handle_sessions_active(req, storage),
            // Phase 88: 工具耗时画像 Top-N & 跨 Agent P95 趋势
            (Method::Get, "/api/v1/sessions/tool-stats") | (Method::Get, "/api/v1/sessions/statements") => {
                crate::web::session_api::handle_sessions_tool_stats(req, storage)
            }
            // Phase 89: 会话维度 Top-N 排行 + 实时洞察 + 健康分
            (Method::Get, "/api/v1/sessions/dashboard") => crate::web::session_api::handle_sessions_dashboard(req, storage),
            _ => HttpResponse::not_found(&format!("Endpoint not found: {} {}", req.method.as_str(), req.path)),
        }
    }
}
