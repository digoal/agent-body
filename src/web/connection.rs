use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::broadcast;

use crate::storage::Storage;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};
use crate::web::oidc::{record_oidc_auth_metric, OidcVerifier, VerifiedPrincipal};
use crate::web::policy_guard::is_state_changing_request;
use crate::web::server::{
    check_write_or_sensitive_auth, constant_time_eq, forbidden_json, WebServer,
};

async fn write_response(stream: &mut TcpStream, resp: &HttpResponse) -> std::io::Result<()> {
    stream.write_all(&resp.to_bytes()).await?;
    stream.flush().await
}

/// 处理单次 TCP 连接
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_connection(
    mut stream: TcpStream,
    storage: Storage,
    start_time: Instant,
    event_tx: broadcast::Sender<String>,
    auth_token: Option<String>,
    enforce_token_for_writes: bool,
    bound_port: Option<u16>,
    oidc_verifier: Option<Arc<OidcVerifier>>,
    im_gateway_config: Arc<crate::config::ImGatewayConfig>,
    ha_coordinator: Option<Arc<crate::mesh::ha::HaCoordinator>>,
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
                    write_response(&mut stream, &resp).await?;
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
            write_response(&mut stream, &resp).await?;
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
                StatusCode(413, "Payload Too Large"),
                &serde_json::json!({
                    "code": 413,
                    "error": "Payload Too Large",
                    "message": format!("Request body {} bytes exceeds limit {} bytes", content_len, max_body_limit),
                }),
            );
            write_response(&mut stream, &resp).await?;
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
            write_response(&mut stream, &resp).await?;
            return Ok(());
        }
    }

    let req = match HttpRequest::parse(&raw) {
        Ok(r) => r,
        Err(e) => {
            let resp = HttpResponse::bad_request(&format!("Invalid HTTP request: {}", e));
            write_response(&mut stream, &resp).await?;
            return Ok(());
        }
    };

    let origin_hdr = req.headers.get("origin").cloned();
    let host_hdr = req.headers.get("host").cloned();

    // 防御 DNS rebinding：校验 Host 头属于允许的主机与绑定端口
    if !crate::web::http::is_allowed_host_for_server(
        host_hdr.as_deref(),
        bound_port,
        enforce_token_for_writes,
    ) {
        write_response(&mut stream, &forbidden_json("Untrusted Host")).await?;
        return Ok(());
    }

    // 统一在 OPTIONS / SSE / REST 之前校验 Origin，防止跨端口 CSRF 与未授权跨域探针
    if let Some(origin) = origin_hdr.as_deref() {
        if !crate::web::http::is_trusted_origin_for_server(
            origin,
            host_hdr.as_deref(),
            bound_port,
            enforce_token_for_writes,
        ) {
            write_response(&mut stream, &forbidden_json("Untrusted Origin")).await?;
            return Ok(());
        }
    }

    // 处理 CORS OPTIONS preflight
    if req.method == Method::Options {
        let mut resp = HttpResponse::new(StatusCode::NO_CONTENT);
        resp.apply_cors_for_trusted_origin(
            origin_hdr.as_deref(),
            host_hdr.as_deref(),
            bound_port,
            enforce_token_for_writes,
        );
        write_response(&mut stream, &resp).await?;
        return Ok(());
    }

    // 处理 SSE 实时流；非回环暴露时先执行与 REST 统一的鉴权。
    if req.method == Method::Get && matches!(req.path.as_str(), "/api/v1/stream" | "/api/v1/sessions/stream") {
        if let Some(mut resp) = check_write_or_sensitive_auth(&req, &auth_token, enforce_token_for_writes) {
            resp.apply_cors_for_trusted_origin(
                origin_hdr.as_deref(),
                host_hdr.as_deref(),
                bound_port,
                enforce_token_for_writes,
            );
            write_response(&mut stream, &resp).await?;
            return Ok(());
        }
    }
    if req.method == Method::Get && req.path == "/api/v1/stream" {
        return handle_sse_stream(
            stream,
            event_tx,
            origin_hdr.as_deref(),
            host_hdr.as_deref(),
            bound_port,
            enforce_token_for_writes,
        )
        .await;
    }
    // Phase 87: 活跃会话 SSE 实时流
    if req.method == Method::Get && req.path == "/api/v1/sessions/stream" {
        let st = storage.provider().clone();
        return crate::web::session_api::handle_sessions_stream(
            stream,
            &req,
            st,
            origin_hdr.as_deref(),
            bound_port,
            enforce_token_for_writes,
        )
        .await;
    }

    // RFC 38 Wave 3: HA 健康探针（公开只读，免鉴权；真实探测底层存储存活状态）
    if req.method == Method::Get && matches!(req.path.as_str(), "/healthz" | "/readyz") {
        let st_probe = storage.clone();
        let probe_res = tokio::task::spawn_blocking(move || st_probe.health_probe())
            .await
            .map_err(|e| anyhow::anyhow!("health probe task failed: {e}"))
            .and_then(|r| r);
        let mut resp = match probe_res {
            Err(e) => {
                let (role, fencing_epoch) = if let Some(ha) = ha_coordinator.as_ref() {
                    let snap = ha.status_snapshot();
                    (snap.role.as_str(), snap.fencing_epoch)
                } else {
                    ("standalone", 0)
                };
                let mut r = HttpResponse::json(
                    StatusCode(503, "Service Unavailable"),
                    &serde_json::json!({
                        "status": "unhealthy",
                        "ready": false,
                        "storage": "error",
                        "error": e.to_string(),
                        "role": role,
                        "fencing_epoch": fencing_epoch,
                    }),
                );
                if let Some(ha) = ha_coordinator.as_ref() {
                    ha.apply_cluster_headers(&mut r);
                }
                r
            }
            Ok(()) => {
                if let Some(ha) = ha_coordinator.as_ref() {
                    if req.path == "/healthz" {
                        ha.handle_healthz()
                    } else {
                        ha.handle_readyz(&req)
                    }
                } else {
                    HttpResponse::json(
                        StatusCode::OK,
                        &serde_json::json!({
                            "status": "ok",
                            "ready": true,
                            "storage": "ok",
                            "role": "standalone",
                            "fencing_epoch": 0,
                        }),
                    )
                }
            }
        };
        resp.apply_cors_for_trusted_origin(
            origin_hdr.as_deref(),
            host_hdr.as_deref(),
            bound_port,
            enforce_token_for_writes,
        );
        write_response(&mut stream, &resp).await?;
        return Ok(());
    }

    // 异步 OIDC/SSO 预检（在 spawn_blocking 之前完成，避免阻塞 Tokio worker）
    let is_whoami = req.method == Method::Get && req.path == "/api/v1/auth/whoami";
    let is_public_read = req.method == Method::Get
        && (matches!(
            req.path.as_str(),
            "/" | "/index.html" | "/favicon.ico" | "/api/v1/health" | "/healthz" | "/readyz"
        ) || req.path.starts_with("/assets/"));
    let is_mesh = req.path.starts_with("/api/v1/mesh/");
    let uses_envelope_auth = matches!(
        req.path.as_str(),
        "/api/v1/mesh/dialogue" | "/api/v1/mesh/transfer"
    );
    let uses_federated_auth = is_mesh && crate::mesh::federation::has_federated_token_header(&req);
    let is_im_callback = req.method == Method::Post
        && crate::web::im_gateway::is_im_callback_path(&req.path);
    let is_protected = is_whoami
        || is_state_changing_request(&req)
        || (enforce_token_for_writes
            && req.method == Method::Get
            && !is_public_read
            && (req.path.starts_with("/api/") || req.path == "/metrics"));

    let mut verified_principal: Option<VerifiedPrincipal> = None;
    if let Some(verifier) = oidc_verifier.as_ref() {
        if verifier.is_enabled()
            && is_protected
            && !uses_envelope_auth
            && !uses_federated_auth
            && !is_im_callback
        {
            let bearer = req
                .headers
                .get("authorization")
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match bearer {
                Some(tok) => match verifier.verify_bearer_token(tok).await {
                    Ok(principal) => {
                        record_oidc_auth_metric(&principal.method, "ok");
                        verified_principal = Some(principal);
                    }
                    Err(err_msg) => {
                        let static_ok = verifier.allow_static_token_fallback()
                            && auth_token
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|expected| constant_time_eq(tok, expected))
                                .unwrap_or(false);
                        if static_ok {
                            record_oidc_auth_metric("static", "ok");
                        } else {
                            record_oidc_auth_metric("none", "unauthorized");
                            let mut resp = crate::web::api::WebResponse::error(
                                StatusCode::UNAUTHORIZED,
                                &format!("Unauthorized: OIDC authentication failed ({err_msg})"),
                            );
                            resp.apply_cors_for_trusted_origin(
                                origin_hdr.as_deref(),
                                host_hdr.as_deref(),
                                bound_port,
                                enforce_token_for_writes,
                            );
                            write_response(&mut stream, &resp).await?;
                            return Ok(());
                        }
                    }
                },
                None => {
                    record_oidc_auth_metric("none", "unauthorized");
                    let mut resp = crate::web::api::WebResponse::error(
                        StatusCode::UNAUTHORIZED,
                        "Unauthorized: missing Bearer token",
                    );
                    resp.apply_cors_for_trusted_origin(
                        origin_hdr.as_deref(),
                        host_hdr.as_deref(),
                        bound_port,
                        enforce_token_for_writes,
                    );
                    write_response(&mut stream, &resp).await?;
                    return Ok(());
                }
            }
        }
    }

    // 异步 IM 审批卡片出站派发（避免在 spawn_blocking 内阻塞 Tokio reqwest 客户端）
    let require_auth = enforce_token_for_writes || is_state_changing_request(&req);
    // RFC 38 Wave 3: 集群状态与主动 step-down 端点
    if req.method == Method::Get && req.path == "/api/v1/cluster/status" {
        if enforce_token_for_writes && verified_principal.is_none() {
            if let Some(mut resp) = check_write_or_sensitive_auth(&req, &auth_token, true) {
                resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
                write_response(&mut stream, &resp).await?;
                return Ok(());
            }
        }
        let mut resp = match ha_coordinator.as_ref() {
            Some(ha) => ha.handle_cluster_status(),
            None => HttpResponse::json(
                StatusCode::OK,
                &serde_json::json!({"role": "standalone", "fencing_epoch": 0, "backend": "standalone"}),
            ),
        };
        resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
        write_response(&mut stream, &resp).await?;
        return Ok(());
    }
    if req.method == Method::Post && req.path == "/api/v1/cluster/step-down" {
        if verified_principal.is_none() {
            if let Some(mut resp) = check_write_or_sensitive_auth(&req, &auth_token, require_auth) {
                resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
                write_response(&mut stream, &resp).await?;
                return Ok(());
            }
        }
        let mut resp = match ha_coordinator.as_ref() {
            Some(ha) => ha.handle_cluster_step_down(),
            None => HttpResponse::json(StatusCode::OK, &serde_json::json!({"role": "standalone", "fencing_epoch": 0})),
        };
        resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
        write_response(&mut stream, &resp).await?;
        return Ok(());
    }
    // RFC 38 Wave 3: 写请求 HA 护栏（Follower 转发/拒绝，Stale Leader fencing 409）
    if let Some(ha) = ha_coordinator.as_ref() {
        if ha.is_enabled() && crate::mesh::ha::HaCoordinator::should_guard_write(&req) {
            if verified_principal.is_none() {
                if let Some(mut resp) = check_write_or_sensitive_auth(&req, &auth_token, require_auth) {
                    ha.apply_cluster_headers(&mut resp);
                    resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
                    write_response(&mut stream, &resp).await?;
                    return Ok(());
                }
            }
            let snap = ha.status_snapshot();
            match snap.role {
                crate::mesh::ha::ClusterRole::Follower => {
                    let mut resp = if ha.config().standby_write_policy.eq_ignore_ascii_case("reject")
                        || snap.leader_url.trim().is_empty()
                    {
                        crate::mesh::ha::record_write_forward_metric("rejected");
                        let mut r = crate::web::api::WebResponse::error(
                            StatusCode(503, "Service Unavailable"),
                            "Standby node rejects write requests",
                        );
                        ha.apply_cluster_headers(&mut r);
                        r
                    } else {
                        ha.forward_write_request(&req, &snap.leader_url, &snap.leader_id).await
                    };
                    resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
                    write_response(&mut stream, &resp).await?;
                    return Ok(());
                }
                crate::mesh::ha::ClusterRole::Leader => {
                    if let Err(current_epoch) = ha.verify_leader_fence() {
                        let mut resp = HttpResponse::json(
                            StatusCode(409, "Conflict"),
                            &serde_json::json!({
                                "code": 409,
                                "error": "StaleLeaderFenced",
                                "message": "Leader lease lost or fenced by newer epoch",
                                "fenced_epoch": snap.fencing_epoch,
                                "current_epoch": current_epoch,
                            }),
                        );
                        ha.apply_cluster_headers(&mut resp);
                        resp.apply_cors_for_trusted_origin(origin_hdr.as_deref(), host_hdr.as_deref(), bound_port, enforce_token_for_writes);
                        write_response(&mut stream, &resp).await?;
                        return Ok(());
                    }
                }
                crate::mesh::ha::ClusterRole::Standalone => {}
            }
        }
    }
    if req.method == Method::Post && req.path == "/api/v1/connectors/im/dispatch" {
        if verified_principal.is_none() {
            if let Some(mut resp) = check_write_or_sensitive_auth(&req, &auth_token, require_auth) {
                resp.apply_cors_for_trusted_origin(
                    origin_hdr.as_deref(),
                    host_hdr.as_deref(),
                    bound_port,
                    enforce_token_for_writes,
                );
                write_response(&mut stream, &resp).await?;
                return Ok(());
            }
        }
        let mut resp = crate::web::im_gateway::handle_im_dispatch_http(
            &req,
            storage.provider().clone(),
            im_gateway_config.as_ref(),
            verified_principal.as_ref(),
        )
        .await;
        resp.apply_cors_for_trusted_origin(
            origin_hdr.as_deref(),
            host_hdr.as_deref(),
            bound_port,
            enforce_token_for_writes,
        );
        write_response(&mut stream, &resp).await?;
        return Ok(());
    }

    // 统一路由分发 (在 spawn_blocking 中执行，避免阻塞 Tokio worker 并兼容同步预检/DB调用)
    let is_demo_run = req.method == Method::Post && req.path == "/api/v1/demo/run";
    let is_bench_run = req.method == Method::Post && req.path == "/api/v1/benchmark/run";
    let demo_path = req.path.clone();
    let im_cfg_for_route = im_gateway_config.clone();
    let oidc_enabled = oidc_verifier.as_ref().is_some_and(|v| v.is_enabled());
    let mut resp = tokio::task::spawn_blocking(move || {
        WebServer::route_request_storage_with_policy_and_port_and_principal_and_im(
            &req,
            storage,
            &start_time,
            &auth_token,
            require_auth,
            bound_port,
            verified_principal,
            im_cfg_for_route.as_ref(),
            oidc_enabled,
        )
    })
    .await?;
    if let Some(ha) = ha_coordinator.as_ref() {
        ha.apply_cluster_headers(&mut resp);
    }
    resp.apply_cors_for_trusted_origin(
        origin_hdr.as_deref(),
        host_hdr.as_deref(),
        bound_port,
        enforce_token_for_writes,
    );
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
    write_response(&mut stream, &resp).await?;
    Ok(())
}

/// 处理 SSE 长连接推流
async fn handle_sse_stream(
    mut stream: TcpStream,
    event_tx: broadcast::Sender<String>,
    origin: Option<&str>,
    host: Option<&str>,
    bound_port: Option<u16>,
    non_loopback: bool,
) -> anyhow::Result<()> {
    let cors_line = match origin.map(str::trim).filter(|s| {
        crate::web::http::is_trusted_origin_for_server(s, host, bound_port, non_loopback)
    }) {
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
