use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;

use crate::body::obs_log::{emit_obs_log, is_json_log_mode, resolve_trace_context};
use crate::storage::StorageProvider;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};
use crate::web::api;
use crate::web::assets;
use crate::web::audit_api;
use crate::web::parity_api;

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
fn constant_time_eq(a: &str, b: &str) -> bool {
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

fn is_state_changing_request(req: &HttpRequest) -> bool {
    matches!(req.method, Method::Post | Method::Put | Method::Delete)
        || req.path == "/api/v1/env/gc"
        || (req.path == "/api/v1/links/mermaid"
            && req
                .query_params
                .get("discover_semantic")
                .map(|s| s == "true" || s == "1")
                .unwrap_or(false))
}

fn enforce_http_policy(
    req: &HttpRequest,
    storage: &dyn crate::storage::spi::StorageProvider,
) -> Option<HttpResponse> {
    if req.method == Method::Get
        && req.path == "/api/v1/env/gc"
        && req
            .query_params
            .get("apply")
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false)
    {
        let mut resp = HttpResponse::json(
            StatusCode::METHOD_NOT_ALLOWED,
            &serde_json::json!({
                "code": 405,
                "error": "Method Not Allowed",
                "message": "GET /api/v1/env/gc is strictly read-only; use POST /api/v1/env/gc to apply cleanup",
            }),
        );
        resp.headers.insert("Allow".to_string(), "POST".to_string());
        return Some(resp);
    }

    let body_json: Option<serde_json::Value> = if req.body.is_empty() {
        None
    } else {
        serde_json::from_slice(&req.body).ok()
    };
    let apply_in_query = req
        .query_params
        .get("apply")
        .map(|v| {
            let t = v.trim();
            t == "true" || t == "1"
        })
        .unwrap_or(false);
    let apply_in_body = body_json
        .as_ref()
        .and_then(|v| v.get("apply"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let apply_requested = apply_in_query || apply_in_body;

    let pick_str = |keys: &[&str]| -> Option<String> {
        for key in keys {
            if let Some(s) = body_json
                .as_ref()
                .and_then(|v| v.get(*key))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(s.to_string());
            }
            if let Some(s) = req
                .query_params
                .get(*key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                return Some(s.to_string());
            }
        }
        None
    };

    let mut actions: Vec<(&'static str, Option<String>)> = Vec::new();
    match (req.method.clone(), req.path.as_str()) {
        (Method::Post, "/api/v1/body/runtime-mode") => {
            actions.push(("runtime_mode_update", pick_str(&["mode", "mcp_profile", "target"])));
        }
        (Method::Post, "/api/v1/env/gc") if apply_requested => {
            actions.push(("env_gc", pick_str(&["tmp_dir", "path", "target"])));
        }
        (Method::Post, "/api/v1/links/repair") if apply_requested => {
            actions.push(("link_repair_apply", pick_str(&["path", "file_path", "target", "root"])));
        }
        (Method::Post | Method::Delete, "/api/v1/body/perf/delete") => {
            actions.push((
                "perf_delete",
                pick_str(&["target_id", "id", "report_id", "snapshot_id", "target"]),
            ));
        }
        (Method::Post, "/api/v1/memories/audit") => {
            if let Some(rid) = pick_str(&["retire_id"]) {
                actions.push(("memory_retire", Some(rid)));
            }
            if let Some(aid) = pick_str(&["archive_id"]) {
                actions.push(("duplicate_memory_archive", Some(aid)));
            }
            if let Some(tk) = pick_str(&["tombstone_fact_key"]) {
                actions.push(("memory_tombstone", Some(tk)));
            }
            if let Some(sa) = pick_str(&["sleep_action"]) {
                if matches!(sa.to_ascii_lowercase().as_str(), "run" | "pause" | "resume") {
                    actions.push(("sleep_compaction", pick_str(&["target", "path"])));
                }
            }
            if let Some(fw) = pick_str(&["fast_weight_action"]) {
                match fw.to_ascii_lowercase().as_str() {
                    "compact" => actions.push(("fast_weight_compaction", pick_str(&["target", "path"]))),
                    "unlearn" => actions.push(("selective_unlearn", pick_str(&["target", "path"]))),
                    "rollback" => actions.push(("fast_weight_rollback", pick_str(&["target", "path"]))),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    if actions.is_empty() {
        return None;
    }

    let approval_token = req
        .headers
        .get("x-approval-token")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            body_json
                .as_ref()
                .and_then(|v| v.get("approval_token"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
        });

    let policy = crate::config::Config::load_effective_or_default().policy;
    let pdp = match crate::body::PolicyDecisionPoint::from_config(&policy) {
        Ok(pdp) => pdp,
        Err(err) => {
            return Some(HttpResponse::json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({
                    "code": 403,
                    "error": "Forbidden",
                    "message": format!("invalid policy configuration: {err}"),
                    "requires_approval_token": false,
                }),
            ));
        }
    };
    for (action, target) in actions {
        let decision = pdp
            .evaluate_with_approval_token(action, target.as_deref(), false, approval_token, Some(storage))
            .0;
        if !decision.allowed {
            return Some(HttpResponse::json(
                StatusCode::FORBIDDEN,
                &serde_json::json!({
                    "code": 403,
                    "error": "Forbidden",
                    "message": decision.reason,
                    "requires_approval_token": decision.requires_confirmation,
                }),
            ));
        }
    }
    None
}

/// 统一校验写端点与敏感端点的 Bearer Token 鉴权
fn check_write_or_sensitive_auth(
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
            let auth_header = req.headers.get("authorization").cloned().unwrap_or_default();
            let token = auth_header.strip_prefix("Bearer ").unwrap_or(&auth_header);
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
    storage: Arc<dyn StorageProvider>,
    start_time: Instant,
    event_tx: broadcast::Sender<String>,
}

impl WebServer {
    pub fn new(config: WebConfig, storage: Arc<dyn StorageProvider>) -> Self {
        let (event_tx, _) = broadcast::channel(128);
        Self {
            config,
            storage,
            start_time: Instant::now(),
            event_tx,
        }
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
        let addr = listener
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_else(|_| format!("{}:{}", self.config.host, self.config.port));

        println!("╭────────────────────────────────────────────────────────────╮");
        println!("│  🌐 Agent Body Web Dashboard                       │");
        println!("│  URL: http://{:<45} │", addr);
        println!("╰────────────────────────────────────────────────────────────╯");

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

        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let storage = storage.clone();
                    let event_tx = event_tx.clone();
                    let auth_token = auth_token.clone();
                    tokio::spawn(async move {
                        if let Err(e) = Self::handle_connection(
                            stream,
                            storage,
                            start_time,
                            event_tx,
                            auth_token,
                            non_loopback,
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

    /// 处理单次 TCP 连接
    async fn handle_connection(
        mut stream: TcpStream,
        storage: Arc<dyn StorageProvider>,
        start_time: Instant,
        event_tx: broadcast::Sender<String>,
        auth_token: Option<String>,
        enforce_token_for_writes: bool,
    ) -> anyhow::Result<()> {
        const MAX_HEADER_BYTES: usize = 32 * 1024;
        let mut buffer = [0u8; 4096];
        let mut raw: Vec<u8> = Vec::with_capacity(4096);

        // 循环读取直到发现完整 HTTP Header 结束标记 `\r\n\r\n`（兼容分包头与 <= 32KB 大请求头）
        let mut header_end_opt = None;
        loop {
            let timeout_dur = if raw.is_empty() {
                std::time::Duration::from_millis(2000)
            } else {
                std::time::Duration::from_millis(500)
            };
            match tokio::time::timeout(timeout_dur, stream.read(&mut buffer)).await {
                Ok(Ok(0)) => {
                    if raw.is_empty() {
                        return Ok(());
                    }
                    break;
                }
                Ok(Ok(n)) => {
                    raw.extend_from_slice(&buffer[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end_opt = Some((pos, 4));
                        break;
                    }
                    if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
                        header_end_opt = Some((pos, 2));
                        break;
                    }
                    if raw.len() > MAX_HEADER_BYTES {
                        let resp = HttpResponse::bad_request("Request headers exceed 32KB limit");
                        stream.write_all(&resp.to_bytes()).await?;
                        stream.flush().await?;
                        return Ok(());
                    }
                }
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => break,
            }
        }

        // 若请求体分包到达 (如 reqwest 先发头后发体)，按 Content-Length 补读剩余请求体
        // 安全边界: 仅 /api/v1/mesh/transfer 放宽至 15MB (承载 10MB + Base64 信封)，其余一律限制 64KB 防 DoS
        if let Some((header_end, delim_len)) = header_end_opt {
            if header_end > MAX_HEADER_BYTES {
                let resp = HttpResponse::bad_request("Request headers exceed 32KB limit");
                stream.write_all(&resp.to_bytes()).await?;
                stream.flush().await?;
                return Ok(());
            }
            let header_text = String::from_utf8_lossy(&raw[..header_end]).to_lowercase();
            let is_mesh_transfer = header_text.starts_with("post /api/v1/mesh/transfer");
            let max_body_limit = if is_mesh_transfer { 15 * 1024 * 1024 } else { 65536 };
            let content_len = header_text
                .lines()
                .find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            if content_len > max_body_limit {
                let resp = HttpResponse::json(
                    crate::web::http::StatusCode(413, "Payload Too Large"),
                    &serde_json::json!({
                        "code": 413,
                        "error": "Payload Too Large",
                        "message": format!("Request body {} bytes exceeds limit {} bytes", content_len, max_body_limit),
                    }),
                );
                stream.write_all(&resp.to_bytes()).await?;
                stream.flush().await?;
                return Ok(());
            }
            let body_start = header_end + delim_len;
            while raw.len() < body_start + content_len {
                match tokio::time::timeout(std::time::Duration::from_millis(500), stream.read(&mut buffer)).await {
                    Ok(Ok(0)) | Err(_) => break,
                    Ok(Ok(n)) => raw.extend_from_slice(&buffer[..n]),
                    Ok(Err(e)) => return Err(e.into()),
                }
            }
            if raw.len() < body_start + content_len {
                let resp = HttpResponse::bad_request("Truncated HTTP request body");
                stream.write_all(&resp.to_bytes()).await?;
                stream.flush().await?;
                return Ok(());
            }
        }

        let req = match HttpRequest::parse(&raw) {
            Ok(r) => r,
            Err(e) => {
                let resp = HttpResponse::bad_request(&format!("Invalid HTTP request: {}", e));
                stream.write_all(&resp.to_bytes()).await?;
                stream.flush().await?;
                return Ok(());
            }
        };

        let origin_hdr = req.headers.get("origin").cloned();

        // 处理 CORS OPTIONS preflight
        if req.method == Method::Options {
            let mut resp = HttpResponse::new(StatusCode::NO_CONTENT);
            resp.apply_cors_for_origin(origin_hdr.as_deref());
            stream.write_all(&resp.to_bytes()).await?;
            stream.flush().await?;
            return Ok(());
        }

        // 处理 SSE 实时流；非回环暴露时先执行与 REST 统一的鉴权。
        if req.method == Method::Get && matches!(req.path.as_str(), "/api/v1/stream" | "/api/v1/sessions/stream") {
            if let Some(origin) = origin_hdr.as_deref() {
                let host = req.headers.get("host").map(String::as_str);
                if !crate::web::http::is_trusted_origin(origin, host) {
                    let resp = HttpResponse::json(
                        StatusCode::FORBIDDEN,
                        &serde_json::json!({
                            "code": 403,
                            "error": "Forbidden",
                            "message": "Untrusted Origin"
                        }),
                    );
                    stream.write_all(&resp.to_bytes()).await?;
                    stream.flush().await?;
                    return Ok(());
                }
            }
            if let Some(mut resp) = check_write_or_sensitive_auth(&req, &auth_token, enforce_token_for_writes) {
                resp.apply_cors_for_origin(origin_hdr.as_deref());
                stream.write_all(&resp.to_bytes()).await?;
                stream.flush().await?;
                return Ok(());
            }
        }
        if req.method == Method::Get && req.path == "/api/v1/stream" {
            return Self::handle_sse_stream(stream, event_tx, origin_hdr.as_deref()).await;
        }
        // Phase 87: 活跃会话 SSE 实时流
        if req.method == Method::Get && req.path == "/api/v1/sessions/stream" {
            let st = storage.clone();
            return crate::web::session_api::handle_sessions_stream(
                stream,
                &req,
                st,
                origin_hdr.as_deref(),
            )
            .await;
        }

        // 统一路由分发 (在 spawn_blocking 中执行，避免阻塞 Tokio worker 并兼容同步预检/DB调用)
        let is_demo_run = req.method == Method::Post && req.path == "/api/v1/demo/run";
        let is_bench_run = req.method == Method::Post && req.path == "/api/v1/benchmark/run";
        let demo_path = req.path.clone();
        let require_auth = enforce_token_for_writes || is_state_changing_request(&req);
        let mut resp = tokio::task::spawn_blocking(move || {
            Self::route_request_arc_with_policy(
                &req,
                storage,
                &start_time,
                &auth_token,
                require_auth,
            )
        })
        .await?;
        resp.apply_cors_for_origin(origin_hdr.as_deref());
        if (is_demo_run || is_bench_run) && resp.status == StatusCode::OK {
            let payload = serde_json::json!({
                "type": if is_bench_run { "benchmark_run" } else { "demo_run" },
                "path": demo_path,
                "timestamp": chrono::Utc::now().to_rfc3339(),
            })
            .to_string();
            if event_tx.receiver_count() > 0 && event_tx.send(payload).is_err() {
                eprintln!("[Web][WARN] SSE benchmark/demo 事件广播失败");
            }
        }
        stream.write_all(&resp.to_bytes()).await?;
        stream.flush().await?;
        Ok(())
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
        if req.method == Method::Head {
            let mut get_req = req.clone();
            get_req.method = Method::Get;
            let mut resp = Self::route_request_arc_with_policy(
                &get_req,
                storage,
                start_time,
                auth_token,
                enforce_token_for_writes,
            );
            resp.body.clear();
            return resp;
        }
        if let Some(origin) = req.headers.get("origin") {
            let host = req.headers.get("host").map(String::as_str);
            if !crate::web::http::is_trusted_origin(origin, host) {
                return HttpResponse::json(
                    StatusCode::FORBIDDEN,
                    &serde_json::json!({
                        "code": 403,
                        "error": "Forbidden",
                        "message": "Untrusted Origin"
                    }),
                );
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
        let audit_storage = if should_audit { Some(storage.clone()) } else { None };

        // /api/v1/mesh/dialogue 与 /api/v1/mesh/transfer 内置 MeshEnvelope v1.0 HMAC-SHA256 零信任签名校验
        let uses_envelope_auth = matches!(
            req.path.as_str(),
            "/api/v1/mesh/dialogue" | "/api/v1/mesh/transfer"
        );
        if !uses_envelope_auth {
            if let Some(mut err_resp) =
                check_write_or_sensitive_auth(req, auth_token, enforce_token_for_writes)
            {
                if should_audit {
                    let st = crate::storage::Storage::new(storage.clone());
                    crate::audit::AuditLogger::record_best_effort(
                        &st,
                        crate::audit::AuditEventInput::in_agent(
                            if is_mesh { "mesh" } else { "web" },
                            if is_mesh { "mesh_collab" } else { "web_api" },
                            format!("{} {}", req.method.as_str(), req.path),
                        )
                        .with_target("endpoint", req.path.clone())
                        .with_outcome("blocked")
                        .with_elapsed_us(t0.elapsed().as_micros() as i64)
                        .with_delta(serde_json::json!({
                            "status": err_resp.status.0,
                            "trace_id": trace_id,
                            "traceparent": traceparent,
                        })),
                    );
                }
                err_resp.headers.insert("X-Trace-Id".to_string(), trace_id.clone());
                err_resp.headers.insert("traceparent".to_string(), traceparent.clone());
                if is_json_log_mode() {
                    emit_obs_log(
                        "WARN",
                        "web",
                        Some(&trace_id),
                        &format!("{} {} -> {}", req.method.as_str(), req.path, err_resp.status.0),
                        Some(t0.elapsed().as_micros() as u64),
                        None,
                    );
                }
                return err_resp;
            }
        }
        if is_state_changing_request(req) && !req.body.is_empty() {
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
                return HttpResponse::json(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    &serde_json::json!({
                        "code": 415,
                        "error": "Unsupported Media Type",
                        "message": "State-changing requests with a body require application/json"
                    }),
                );
            }
        }
        if let Some(mut response) = enforce_http_policy(req, storage.as_ref()) {
            if let Some(st_arc) = audit_storage.clone() {
                let st = crate::storage::Storage::new(st_arc);
                crate::audit::AuditLogger::record_best_effort(
                    &st,
                    crate::audit::AuditEventInput::in_agent(
                        if is_mesh { "mesh" } else { "web" },
                        if is_mesh { "mesh_collab" } else { "web_api" },
                        format!("{} {}", req.method.as_str(), req.path),
                    )
                    .with_target("endpoint", req.path.clone())
                    .with_outcome("blocked")
                    .with_elapsed_us(t0.elapsed().as_micros() as i64)
                    .with_delta(serde_json::json!({
                        "status": response.status.0,
                        "trace_id": trace_id,
                        "traceparent": traceparent,
                        "policy": "denied",
                    })),
                );
            }
            response.headers.insert("X-Trace-Id".to_string(), trace_id);
            response.headers.insert("traceparent".to_string(), traceparent);
            return response;
        }
        let mut resp = match (req.method.clone(), req.path.as_str()) {
            (Method::Get, "/api/v1/brief") => parity_api::handle_brief(req, storage),
            (Method::Post, "/api/v1/placement/suggest") => parity_api::handle_placement_suggest(req, storage),
            (Method::Get, "/api/v1/placement/learn") => parity_api::handle_placement_learn(req, storage),
            (Method::Get, "/api/v1/assets/search") => parity_api::handle_assets_search(req, storage.as_ref()),
            (Method::Get, "/api/v1/assets/segments") => parity_api::handle_assets_segments(req, storage.as_ref()),
            (Method::Post, "/api/v1/assets/register") => parity_api::handle_assets_register(req, storage.as_ref()),
            (Method::Post, "/api/v1/assets/scan") => parity_api::handle_assets_scan(req, storage),
            (Method::Get, "/api/v1/facts/port-check") => parity_api::handle_facts_port_check(req),
            (Method::Get, "/api/v1/facts/query") => parity_api::handle_facts_query(req),
            (Method::Get, "/api/v1/links/audit") => parity_api::handle_links_audit(storage),
            (Method::Post, "/api/v1/links/repair") => parity_api::handle_links_repair(storage),
            (Method::Get, "/api/v1/links/mermaid") => parity_api::handle_links_mermaid(req, storage),
            (Method::Get, "/api/v1/links/codegraph") => parity_api::handle_links_codegraph(req),
            (Method::Post, "/api/v1/hooks/pre") => parity_api::handle_hooks_pre(req, storage),
            (Method::Post, "/api/v1/hooks/post") => parity_api::handle_hooks_post(req, storage),
            (Method::Get, "/api/v1/hooks/generate") => parity_api::handle_hooks_generate(req),
            (Method::Get, "/api/v1/analytics/heatmap") => parity_api::handle_analytics_heatmap(req, storage),
            (Method::Get, "/api/v1/analytics/trend") => parity_api::handle_analytics_trend(req, storage),
            (Method::Post, "/api/v1/analytics/export") => parity_api::handle_analytics_export(req, storage),
            (Method::Post, "/api/v1/memories/add") => parity_api::handle_memories_add(req, storage),
            (Method::Get, "/api/v1/memories/search") => parity_api::handle_memories_search(req, storage),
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
            (Method::Get, "/api/v1/feedback") => parity_api::handle_feedback_list(),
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
            (Method::Get, "/api/v1/audit/agent-trace") => audit_api::handle_audit_agent_trace(req),
            (Method::Get, "/api/v1/audit/chain/verify") => audit_api::handle_audit_chain_verify(),
            (Method::Post, "/api/v1/policy/approve") => {
                audit_api::handle_policy_approve(req, storage.as_ref(), auth_token)
            }
            (Method::Post, "/api/v1/audit/outbox/flush") => {
                audit_api::handle_audit_outbox_flush(req, storage.as_ref())
            }
            (Method::Get, "/api/v1/hooks/token-audit") => audit_api::handle_hooks_token_audit(req),
            (Method::Get, "/api/v1/hooks/replay-bench") => audit_api::handle_hooks_replay_bench(req),
            (Method::Get, "/api/v1/scan-policies") => parity_api::handle_scan_policies_list(storage),
            (Method::Post, "/api/v1/scan-policies") => parity_api::handle_scan_policies_upsert(req, storage),
            (Method::Delete, "/api/v1/scan-policies") => parity_api::handle_scan_policies_delete(req, storage),
            (Method::Post, "/api/v1/mesh/locks/acquire") => crate::mesh::handle_mesh_lock_acquire(req, storage, auth_token),
            (Method::Get, "/metrics") | (Method::Get, "/api/v1/metrics") => {
                let text = crate::body::perf::render_flagship_prometheus_metrics(
                    storage.as_ref(),
                    start_time.elapsed().as_secs_f64(),
                );
                HttpResponse::prometheus(&text)
            }
            (Method::Post, p) if p.starts_with("/api/v1/memories/") => {
                parity_api::try_route_memory_action(req, storage.clone())
                    .unwrap_or_else(|| Self::route_request(req, storage.as_ref(), start_time, auth_token))
            }
            (_, p) if p.starts_with("/api/v1/skills/") => {
                parity_api::try_route_skill_vault(req, auth_token)
                    .unwrap_or_else(|| Self::route_request(req, storage.as_ref(), start_time, auth_token))
            }
            (_, p) if p.starts_with("/api/v1/ecosystem/") => {
                parity_api::try_route_ecosystem_artifacts(req, storage.clone(), auth_token)
                    .unwrap_or_else(|| Self::route_request(req, storage.as_ref(), start_time, auth_token))
            }
            (_, p) if p.starts_with("/api/v1/sessions/") => {
                parity_api::try_route_session_resources(req, auth_token)
                    .unwrap_or_else(|| Self::route_request(req, storage.as_ref(), start_time, auth_token))
            }
            _ => Self::route_request(req, storage.as_ref(), start_time, auth_token),
        };
        let elapsed_us = t0.elapsed().as_micros() as u64;
        if let Some(st_arc) = audit_storage {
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
            let st = crate::storage::Storage::new(st_arc);
            crate::audit::AuditLogger::record_best_effort(
                &st,
                crate::audit::AuditEventInput::in_agent(
                    if is_mesh { "mesh" } else { "web" },
                    if is_mesh { "mesh_collab" } else { "web_api" },
                    format!("{} {}", req.method.as_str(), req.path),
                )
                .with_target("endpoint", req.path.clone())
                .with_outcome(outcome)
                .with_elapsed_us(elapsed_us as i64)
                .with_delta(serde_json::json!({
                    "status": status_code,
                    "trace_id": trace_id,
                    "traceparent": traceparent,
                })),
            );
        }
        resp.headers.insert("X-Trace-Id".to_string(), trace_id.clone());
        resp.headers.insert("traceparent".to_string(), traceparent);
        if is_json_log_mode() {
            let lvl = if resp.status.0 >= 500 {
                "ERROR"
            } else if resp.status.0 >= 400 {
                "WARN"
            } else {
                "INFO"
            };
            emit_obs_log(
                lvl,
                "web",
                Some(&trace_id),
                &format!("{} {} -> {}", req.method.as_str(), req.path, resp.status.0),
                Some(elapsed_us),
                None,
            );
        }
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

    /// 处理 SSE 长连接推流
    async fn handle_sse_stream(
        mut stream: TcpStream,
        event_tx: broadcast::Sender<String>,
        origin: Option<&str>,
    ) -> anyhow::Result<()> {
        let cors_line = match origin.map(str::trim).filter(|s| crate::web::http::is_loopback_origin(s)) {
            Some(orig) => format!("Access-Control-Allow-Origin: {}\r\nVary: Origin\r\n", orig),
            None => "Vary: Origin\r\n".to_string(),
        };
        let headers = format!(
            "HTTP/1.1 200 OK\r\n\
Content-Type: text/event-stream\r\n\
Cache-Control: no-cache\r\n\
Connection: keep-alive\r\n\
X-Accel-Buffering: no\r\n\
{}\r\n",
            cors_line
        );

        stream.write_all(headers.as_bytes()).await?;
        stream.flush().await?;

        // 先发送连接成功欢迎消息
        let welcome = format!("data: {}\n\n", serde_json::json!({
            "type": "welcome",
            "message": "Connected to Agent Body Event Stream",
            "timestamp": chrono::Utc::now().to_rfc3339()
        }));
        stream.write_all(welcome.as_bytes()).await?;
        stream.flush().await?;

        let mut rx = event_tx.subscribe();
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(15));
        // 跳过首次立即触发的 tick，避免刚发完 welcome 又立即发空心跳
        interval.tick().await;

        loop {
            tokio::select! {
                // 监听广播事件（显式处理 Lagged/Closed，避免分支被 refutable pattern 静默禁用）
                recv_res = rx.recv() => {
                    match recv_res {
                        Ok(msg) => {
                            let sse_line = format!("data: {}\n\n", msg);
                            if stream.write_all(sse_line.as_bytes()).await.is_err() {
                                break;
                            }
                            if stream.flush().await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                // 定时保活心跳
                _ = interval.tick() => {
                    let ping = ": keepalive-ping\n\n";
                    if stream.write_all(ping.as_bytes()).await.is_err() {
                        break;
                    }
                    if stream.flush().await.is_err() {
                        break;
                    }
                }
            }
        }

        Ok(())
    }

}
