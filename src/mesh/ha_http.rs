//! HA 控制面 HTTP 写转发与健康/集群端点处理器（从 `mesh/ha.rs` 拆分）。

use std::sync::Arc;

use crate::mesh::ha::{
    record_write_forward_metric, sanitize_url, ClusterRole, HaCoordinator,
    HEADER_CLUSTER_ROLE, HEADER_FENCING_EPOCH, HEADER_FORWARDED_TO, HEADER_HA_FORWARDED,
};
use crate::storage::StorageProvider;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

impl HaCoordinator {
    pub fn should_guard_write(req: &HttpRequest) -> bool {
        if !matches!(req.method, Method::Post | Method::Put | Method::Delete) {
            return false;
        }
        if req.path == "/api/v1/cluster/step-down" {
            return false;
        }
        if req.path.starts_with("/api/v1/connectors/im/callback/") {
            return false;
        }
        if Self::is_already_forwarded(req) {
            return false;
        }
        true
    }

    pub fn is_already_forwarded(req: &HttpRequest) -> bool {
        req.headers
            .get(&HEADER_HA_FORWARDED.to_ascii_lowercase())
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
    }

    pub fn apply_cluster_headers(&self, resp: &mut HttpResponse) {
        if !self.config.enabled {
            return;
        }
        let snap = self.status_snapshot();
        resp.headers
            .insert(HEADER_CLUSTER_ROLE.to_string(), snap.role.as_str().to_string());
        resp.headers
            .insert(HEADER_FENCING_EPOCH.to_string(), snap.fencing_epoch.to_string());
    }

    /// 透明转发写请求至 Leader 节点
    pub async fn forward_write_request(
        &self,
        req: &HttpRequest,
        leader_url: &str,
        leader_id: &str,
    ) -> HttpResponse {
        let base = match sanitize_url(leader_url) {
            Ok(u) => u,
            Err(e) => {
                record_write_forward_metric("failed");
                return WebResponse::error(
                    StatusCode(502, "Bad Gateway"),
                    &format!("HA forward failed: invalid leader_url ({e})"),
                );
            }
        };
        let mut target = format!("{base}{}", req.path);
        if !req.query_params.is_empty() {
            let qs: Vec<String> = req
                .query_params
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        urlencoding::encode(k),
                        urlencoding::encode(v)
                    )
                })
                .collect();
            target.push('?');
            target.push_str(&qs.join("&"));
        }

        let method = match req.method {
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Delete => reqwest::Method::DELETE,
            _ => reqwest::Method::POST,
        };
        let mut builder = self
            .http_client
            .request(method, &target)
            .header(HEADER_HA_FORWARDED, "1");
        if let Some(auth) = req.headers.get("authorization") {
            builder = builder.header("authorization", auth);
        }
        if let Some(ct) = req.headers.get("content-type") {
            builder = builder.header("content-type", ct);
        } else if !req.body.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        if !req.body.is_empty() {
            builder = builder.body(req.body.clone());
        }

        match builder.send().await {
            Ok(upstream) => {
                let code = upstream.status().as_u16();
                let reason = upstream.status().canonical_reason().unwrap_or("OK");
                let ct = upstream
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/json")
                    .to_string();
                let body = upstream.bytes().await.unwrap_or_default().to_vec();
                record_write_forward_metric("forwarded");
                let mut resp = HttpResponse::new(StatusCode(code, reason));
                resp.body = body;
                resp.headers.insert("Content-Type".to_string(), ct);
                resp.headers
                    .insert(HEADER_FORWARDED_TO.to_string(), leader_id.to_string());
                self.apply_cluster_headers(&mut resp);
                resp
            }
            Err(e) => {
                record_write_forward_metric("failed");
                let mut resp = WebResponse::error(
                    StatusCode(502, "Bad Gateway"),
                    &format!("HA forward to leader {leader_id} failed: {e}"),
                );
                self.apply_cluster_headers(&mut resp);
                resp
            }
        }
    }

    // ─────────────────────────── 内置探针与管理路由 ───────────────────────────

    pub fn handle_healthz(&self) -> HttpResponse {
        let snap = self.status_snapshot();
        let mut resp = HttpResponse::json(
            StatusCode::OK,
            &serde_json::json!({
                "status": "ok",
                "storage": "ok",
                "role": snap.role.as_str(),
                "fencing_epoch": snap.fencing_epoch,
            }),
        );
        self.apply_cluster_headers(&mut resp);
        resp
    }

    pub fn handle_readyz(&self, req: &HttpRequest) -> HttpResponse {
        let snap = self.status_snapshot();
        let wants_leader = req
            .query_params
            .get("role")
            .map(|r| r.eq_ignore_ascii_case("leader"))
            .unwrap_or(false);
        let ready = !wants_leader || matches!(snap.role, ClusterRole::Leader | ClusterRole::Standalone);
        let status = if ready {
            StatusCode::OK
        } else {
            StatusCode(503, "Service Unavailable")
        };
        let mut resp = HttpResponse::json(
            status,
            &serde_json::json!({
                "ready": ready,
                "storage": "ok",
                "role": snap.role.as_str(),
                "fencing_epoch": snap.fencing_epoch,
                "leader_id": snap.leader_id,
            }),
        );
        self.apply_cluster_headers(&mut resp);
        resp
    }

    pub fn handle_cluster_status(&self) -> HttpResponse {
        let snap = self.status_snapshot();
        let mut resp = HttpResponse::json(StatusCode::OK, &snap);
        self.apply_cluster_headers(&mut resp);
        resp
    }

    pub fn handle_cluster_step_down(&self) -> HttpResponse {
        match self.step_down() {
            Ok(snap) => {
                let mut resp = HttpResponse::json(StatusCode::OK, &snap);
                self.apply_cluster_headers(&mut resp);
                resp
            }
            Err(e) => {
                let mut resp = WebResponse::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("step-down failed: {e}"),
                );
                self.apply_cluster_headers(&mut resp);
                resp
            }
        }
    }
}

fn sanitize_endpoint_token(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    without_scheme
        .split('/')
        .next()
        .unwrap_or(without_scheme)
        .trim()
        .to_string()
}

/// 若配置了 `ha.enabled == true`，从 `MeshConfig`、可选监听端点提示与默认主机名构建 `HaCoordinator`
pub fn build_ha_coordinator_with_endpoint(
    mesh: &crate::config::MeshConfig,
    bind_hint: Option<&str>,
    storage: Arc<dyn StorageProvider>,
) -> Arc<HaCoordinator> {
    let node_id = mesh
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let host = sysinfo::System::host_name().unwrap_or_else(|| "unknown-node".to_string());
            if mesh.ha.enabled {
                let ep = Some(sanitize_endpoint_token(mesh.ha.advertise_url.as_str()))
                    .filter(|s| !s.is_empty() && !s.ends_with(":0"))
                    .or_else(|| {
                        bind_hint
                            .map(sanitize_endpoint_token)
                            .filter(|s| !s.is_empty() && !s.ends_with(":0"))
                    });
                match ep {
                    Some(endpoint) => format!("{host}@{endpoint}"),
                    None => format!("{host}-pid{}", std::process::id()),
                }
            } else {
                host
            }
        });
    Arc::new(HaCoordinator::new(mesh.ha.clone(), node_id, storage))
}

/// 若配置了 `ha.enabled == true`，从 `MeshConfig` 与默认主机名构建 `HaCoordinator`
pub fn build_ha_coordinator(
    mesh: &crate::config::MeshConfig,
    storage: Arc<dyn StorageProvider>,
) -> Arc<HaCoordinator> {
    build_ha_coordinator_with_endpoint(mesh, None, storage)
}
